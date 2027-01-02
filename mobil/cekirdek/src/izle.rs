//! Izleme oturumu. Arayuz bunu sorar: durum (JSON), siradaki kare, imlecin yeri. Hicbir sey arayuzu bekletmez.
use crate::{code, el::{El, Is, Olay}, fast::{self, Hello, Line}, proto::*};
use anyhow::{Context, Result, anyhow, bail};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::{Connection, ConnectionError}};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use tokio::{sync::{Notify, mpsc, oneshot}, time::timeout};

const STALL: Duration = Duration::from_secs(25);
/// Karsi taraf yanit beklemeden en fazla 14 kare yollar.
const QUEUE: usize = 18;
/// PC koptuktan sonra oturumu bu kadar acik tutar.
const RETRY: Duration = Duration::from_secs(30);
const MAX_LINES: usize = 200;
/// Arka plandan donunce bu sure icinde hic veri gelmezse baglanti olmus sayilir: telefon uyurken saat de durur.
const DONUS: Duration = Duration::from_secs(3);
/// Imlecin yeri, son hareketimden bu kadar sonraya kadar bendekidir: karsidan donmesi beklenmez, gecikme gorunmez.
const YEREL: Duration = Duration::from_millis(700);
/// "Telefona kopyala" cevabi bu sure icinde gelmezse sonradan gelen pano alinmaz.
const PANO: Duration = Duration::from_millis(2500);
/// Basili tutulan tus gercek klavyedeki gibi once bekler, sonra birakilmadan yinelenir.
const YINELE: (Duration, Duration) = (Duration::from_millis(400), Duration::from_millis(40));
/// Yayin modu: yalnizca izleyene en iyi goruntu.
pub const WATCH: u8 = 4;

#[derive(Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Asama { #[default] Bos, Ariyor, /** Numaranin sahibi gosterildi, sifre henuz gitmedi. */ Soru, Onay, Izliyor, Kopuk, Bitti }

#[derive(Serialize, Clone)]
/// `an`: telefona geldigi an (1970'ten beri saniye); saatini arayuz kendi bolgesine gore yazar.
pub struct Satir { pub kim: String, pub yazi: String, pub ben: bool, pub an: u64 }

#[derive(Serialize, Clone, Default)]
pub struct Durum {
    pub surum: u64,
    /// `baglan`a verilen sayi: arayuz onceki baglantidan kalan haberi bundan ayirir.
    pub nesil: u32,
    /// Ag hazir: numara aranabilir.
    pub hazir: bool,
    pub asama: Asama,
    /// Bitti ise nedeni.
    pub neden: String,
    pub ad: String,
    /// Arkadas olarak kaydetmek icin; odada bos kalir.
    pub kimlik: String,
    pub oda: bool,
    pub ekranlar: u8,
    pub ekran: u8,
    pub ses: bool,
    /// Oda sahibi ekranini kararttI.
    pub gizli: bool,
    pub odadakiler: Vec<String>,
    pub kalan_dk: u16,
    /// Fare ve klavye iznim var mi; yoksa istenebilir mi; istegin sonucu: "", "bekliyor", "ret".
    pub kontrol: bool,
    pub istenir: bool,
    pub istek: &'static str,
    /// PC telefon klavyesini taniyor mu (CAP_TEXT)?
    pub yazar: bool,
    /// Sonraki tusa ya da tiklamaya eklenecek Ctrl, Shift, Alt (bit 0, 1, 2).
    pub tutulan: u8,
    /// Ortak pano acik mi; "Telefona kopyala"nin getirdigi yazinin sayisi.
    pub pano: bool,
    pub pano_no: u32,
    /// Basili tutma sag tik oldu: telefon titresin.
    pub titre: u32,
    /// Girdi neden calismiyor, sayilari PC'deki sys::block_state ile ayni.
    pub engel: u8,
    pub sohbet: Vec<Satir>,
}

#[derive(Serialize, Default)]
pub struct Olcum { pub kare: u32, pub bayt: u64, pub hazirlama: u32, pub yol: u32, pub dogrudan: bool }

#[derive(Clone)]
pub enum Hedef { Numara(String), Kisi(EndpointId), Oda(EndpointId) }

enum Son { Bitti(String), Koptu(Hedef, Duration) }

#[derive(Default)]
struct Kuyruk {
    q: VecDeque<Video>,
    bekle: bool,
    /// Cozucudeki kareler: (yerel no, PC'nin sirasi, ekran). Yerel no oturumlar arasinda da artar.
    yolda: VecDeque<(u32, u32, u8)>,
    no: u32,
}

#[derive(Default)]
pub struct Ic {
    st: Mutex<Durum>,
    degisti: Condvar,
    kare: Mutex<Kuyruk>,
    kare_var: Condvar,
    tx: Mutex<Option<mpsc::UnboundedSender<ToHost>>>,
    /// Ust bit: gorunur; sonra x ve y (0..65535).
    imlec: AtomicU64,
    nesil: AtomicU32,
    kareler: AtomicU32,
    bayt: AtomicU64,
    masraf: Mutex<Cost>,
    dogrudan: AtomicBool,
    duraklat: AtomicBool,
    /// Arka planda PC'nin beklemesi istenen sure, sn.
    beklet: AtomicU32,
    /// Son one gelis; kopmus baglantiyi yeniden kurma suresi bundan sayilir.
    donus: Mutex<Option<Instant>>,
    uyan: Notify,
    /// Sorulan "bu kisi mi?" ve hangi baglantiya ait oldugu (Durum::nesil).
    cevap: Mutex<Option<(u32, oneshot::Sender<bool>)>>,
    /// Arka planda kalma suresi ne zaman doluyor (duvar saati: telefon uyurken de ilerler).
    son_an: Mutex<Option<std::time::SystemTime>>,
    /// Gelen goruntu karesi; donuste eskisiyle karsilastirilir.
    kare_say: AtomicU32,
    donus_say: AtomicU32,
    hoparlor: crate::ses::Hoparlor,
    /// PC bu mesaji taniyor mu (CAP_AWAY)?
    bekler: AtomicBool,
    /// Alinan son kare; arka plandayken onayi bekletilir.
    son_gelen: AtomicU32,
    son_onay: AtomicU32,
    /// Goruntunun geldigi uc nokta; ag degisince ona da haber verilir.
    hat: Mutex<Option<Endpoint>>,
    kalite: AtomicU32,
    el: Mutex<El>,
    /// Son gonderdigim imlec yeri, 0..1.
    yerel: Mutex<Option<(f32, f32, Instant)>>,
    pano: Mutex<(Option<Instant>, String)>,
    /// Basili fare dugmeleri ve tuslar, her biriyle birlikte basilan Ctrl, Shift, Alt (kalkinca ayni tuslar birakilir) ve basisin sirasi.
    basili: Mutex<Vec<(Bas, u8, u32)>>,
    bas_say: AtomicU32,
    /// Kontrol ekrani acik.
    kontrolde: AtomicBool,
}

/// Parmak kalkana kadar karsida basili duran.
#[derive(Clone, Copy, PartialEq)]
enum Bas { Dugme(u8), Tus(u8) }

fn kilit<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tam kare mi (SPS ya da IDR tasiyor mu)? Cozucu ancak bundan baslayabilir.
pub fn tam_kare(d: &[u8]) -> bool {
    d.windows(4).any(|w| w[..3] == [0, 0, 1] && matches!(w[3] & 31, 5 | 7))
}

impl Ic {
    fn guncelle(&self, f: impl FnOnce(&mut Durum)) {
        let mut s = kilit(&self.st);
        f(&mut s);
        s.surum += 1;
        self.degisti.notify_all();
    }
    fn izinli(&self) -> bool {
        let d = kilit(&self.st);
        d.kontrol && d.asama == Asama::Izliyor && self.kontrolde.load(SeqCst) && !self.duraklat.load(SeqCst)
    }
    /// Karsidaki imlec, 0..1.
    fn uzak_imlec(&self) -> Option<(f32, f32)> {
        let v = self.imlec.load(SeqCst);
        (v >> 32 != 0).then(|| ((v >> 16 & 0xffff) as f32 / 65535.0, (v & 0xffff) as f32 / 65535.0))
    }
    fn git(&self, x: f32, y: f32) {
        if self.izinli() {
            let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
            *kilit(&self.yerel) = Some((x, y, Instant::now()));
            self.yolla(ToHost::MouseMove { x: (x * 65535.0).round() as u16, y: (y * 65535.0).round() as u16 });
        }
    }
    fn oynat(&self, dx: f32, dy: f32) {
        let y = *kilit(&self.yerel);
        let (x, y) = match y {
            Some((x, y, t)) if t.elapsed() < YEREL => (x, y),
            y => self.uzak_imlec().or(y.map(|y| (y.0, y.1))).unwrap_or((0.5, 0.5)),
        };
        self.git(x + dx, y + dy);
    }
    /// 0 sol, 1 sag, 2 orta.
    fn dugme(&self, button: u8, down: bool) {
        if button < 3 { self.bas(Bas::Dugme(button), down); }
    }
    /// Basar ya da birakir. Donen: yeni basisin sirasi.
    fn bas(&self, b: Bas, down: bool) -> Option<u32> {
        let m = match b { Bas::Dugme(button) => ToHost::Button { button, down }, Bas::Tus(n) => tus(n, down) };
        // Ctrl ile tiklama: dugmeden once basilir, birakinca birakilir. Otekilerin de tuttugu tusa dokunulmaz.
        let mut l = kilit(&self.basili);
        // Kilit altinda bakilir: `birak` ile yarisan basis listede kalmaz.
        if !self.izinli() { return None }
        let t = kilit(&self.st).tutulan;
        let t = match (down, l.iter().position(|x| x.0 == b)) { (true, None) => t, (false, Some(i)) => l.swap_remove(i).1, _ => return None };
        let t2 = t & !l.iter().fold(0, |a, x| a | x.1);
        let ek = (0..3).filter(|i| t2 >> i & 1 == 1).map(|i| tus(i, down)).collect::<Vec<_>>();
        // Kilit altinda yollanir: yineleme, birakmadan sonra tusa yeniden basamaz.
        if down {
            let no = self.bas_say.fetch_add(1, SeqCst);
            l.push((b, t, no));
            self.girdi(ek.into_iter().chain([m]));
            Some(no)
        } else {
            self.girdi([m].into_iter().chain(ek));
            drop(l);
            self.tutulan();
            None
        }
    }
    /// Ayni basis suruyorsa tusu yineler.
    fn yinele(&self, n: u8, no: u32) -> bool {
        let l = kilit(&self.basili);
        let var = l.iter().any(|x| x.0 == Bas::Tus(n) && x.2 == no) && self.izinli();
        if var { self.yolla(tus(n, true)) }
        var
    }
    fn uygula(&self, i: Is) {
        match i {
            Is::Oynat(x, y) => self.oynat(x, y),
            Is::Git(x, y) => self.git(x, y),
            Is::Dugme(n, b) => self.dugme(n, b),
            Is::Teker(dx, dy) => self.girdi([ToHost::Wheel { dx, dy }]),
            Is::Say(..) => {}
        }
    }
    /// Basili ne varsa biraktirir; yarim kalan hareket ve beklenen pano da unutulur.
    fn birak(&self) {
        let _ = kilit(&self.el).birak();
        *kilit(&self.pano) = (None, String::new());
        let mut l = kilit(&self.basili);
        l.clear();
        self.tutulan();
        self.yolla(ToHost::ReleaseAll);
    }
    /// Imlecin eski ekrandaki yeri yenisinde gecmez.
    fn ekran_degisti(&self) {
        self.birak();
        *kilit(&self.yerel) = None;
        self.imlec.store(0, SeqCst);
    }
    /// Kontrol ederken gecikme, yayin kalitesinden onemlidir.
    fn kalite_yolla(&self) {
        let q = match self.kalite.load(SeqCst) { 0 => WATCH, q => q as u8 - 1 };
        self.yolla(ToHost::Quality(if q == WATCH && self.kontrolde.load(SeqCst) { 0 } else { q }));
    }
    /// Fare ve tus yalnizca izin varken ve ekran ondeyken cikar; PC de kendi iznine ayrica bakar.
    fn girdi(&self, l: impl IntoIterator<Item = ToHost>) {
        if self.izinli() {
            l.into_iter().for_each(|m| self.yolla(m));
        }
    }
    /// Basili sayilan Ctrl, Shift, Alt'i alir ve siler.
    fn tutulan(&self) -> Vec<u8> {
        let t = kilit(&self.st).tutulan;
        if t != 0 {
            self.guncelle(|d| d.tutulan = 0);
        }
        (0..3).filter(|i| t >> i & 1 == 1).collect()
    }
    fn yolla(&self, m: ToHost) {
        if let Some(t) = &*kilit(&self.tx) {
            let _ = t.send(m);
        }
    }
}

/// (sanal tus, tarama kodu, ek tus). Sira iki uygulamada da ayni: kopru.rs.
const TUSLAR: [(u16, u16, bool); 32] = [
    (0x11, 0x1D, false), (0x10, 0x2A, false), (0x12, 0x38, false), (0x5B, 0x5B, true), (0x1B, 0x01, false), (0x09, 0x0F, false), (0x0D, 0x1C, false), (0x08, 0x0E, false), (0x2E, 0x53, true),
    (0x25, 0x4B, true), (0x26, 0x48, true), (0x27, 0x4D, true), (0x28, 0x50, true), (0x24, 0x47, true), (0x23, 0x4F, true), (0x21, 0x49, true), (0x22, 0x51, true), (0x2C, 0x37, true),
    (0x70, 0x3B, false), (0x71, 0x3C, false), (0x72, 0x3D, false), (0x73, 0x3E, false), (0x74, 0x3F, false), (0x75, 0x40, false), (0x76, 0x41, false), (0x77, 0x42, false), (0x78, 0x43, false), (0x79, 0x44, false), (0x7A, 0x57, false), (0x7B, 0x58, false),
    (0x2D, 0x52, true), (0x14, 0x3A, false),
];
/// Buyuk harf ve rakamlar kendi kodlariyla yazilir. Sira: kopru.rs.
const KISAYOL: [&[u8]; 9] = [&[2, 5], &[0, 1, 4], &[3, b'D'], &[0, b'C'], &[0, b'V'], &[0, b'X'], &[0, b'Z'], &[0, b'Y'], &[3, 0, b'O']];

/// Listedeki bir tus, buyuk harf ya da rakam.
fn gecerli(n: u8) -> bool {
    (n as usize) < TUSLAR.len() || n.is_ascii_uppercase() || n.is_ascii_digit()
}
fn tus(n: u8, down: bool) -> ToHost {
    let (vk, scan, ext) = TUSLAR.get(n as usize).copied().unwrap_or((n as u16, 0, false));
    ToHost::Key { vk, scan, ext, down }
}

pub struct Izleyici { rt: tokio::runtime::Runtime, ic: Arc<Ic>, ep: Arc<tokio::sync::OnceCell<Endpoint>>, ad: Mutex<String>, is: Mutex<Option<tokio::task::JoinHandle<()>>>, sira: Mutex<()> }

pub fn yeni_anahtar() -> [u8; 32] {
    SecretKey::generate().to_bytes()
}

impl Izleyici {
    pub fn new(anahtar: [u8; 32], takma: &str, cihaz: &str) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let (ic, ep) = (Arc::new(Ic::default()), Arc::new(tokio::sync::OnceCell::new()));
        let (ic2, ep2) = (ic.clone(), ep.clone());
        rt.spawn(async move {
            // Ag yokken acildiysa gelene kadar dener.
            loop {
                let key = SecretKey::from_bytes(&anahtar);
                match ep2.get_or_try_init(|| fast::door(key, ALPN)).await {
                    Ok(e) => { e.online().await; break }
                    Err(_) => tokio::time::sleep(Duration::from_secs(2)).await,
                }
            }
            ic2.guncelle(|d| d.hazir = true);
        });
        Ok(Self { rt, ic, ep, ad: Mutex::new(full_name(takma, cihaz)), is: Mutex::default(), sira: Mutex::default() })
    }

    pub fn ad_degis(&self, takma: &str, cihaz: &str) {
        *kilit(&self.ad) = full_name(takma, cihaz);
    }

    /// `hedef`: 9 haneli numara ya da kayitli kimlik. Yazim yanlissa false.
    pub fn baglan(&self, hedef: &str, sifre: &str, nesil: u32) -> bool {
        let h = match (code::parse(hedef), EndpointId::from_z32(hedef)) {
            (Some(c), _) => Hedef::Numara(c),
            (_, Ok(id)) => Hedef::Kisi(id),
            _ => return false,
        };
        let _sira = kilit(&self.sira); // iki cagri ust uste binerse iki oturum kalmasin
        self.bitir_is();
        self.ic.kontrolde.store(false, SeqCst);
        if self.ic.duraklat.swap(false, SeqCst) {
            self.ic.beklet.store(0, SeqCst);
            *kilit(&self.ic.son_an) = None;
            self.ic.hoparlor.one(true);
        }
        let (ic, ep, ad, sifre) = (self.ic.clone(), self.ep.clone(), kilit(&self.ad).clone(), sifre.to_string());
        ic.guncelle(|d| *d = Durum { surum: d.surum, nesil, hazir: d.hazir, asama: Asama::Ariyor, ..Default::default() });
        *kilit(&self.is) = Some(self.rt.spawn(async move {
            let t = Instant::now();
            let ep = loop {
                match ep.get() {
                    Some(e) => break e.clone(),
                    None if t.elapsed() > Duration::from_secs(20) => {
                        return ic.guncelle(|d| (d.asama, d.neden) = (Asama::Bitti, "İnternete bağlanılamadı.".into()));
                    }
                    None => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            };
            let neden = surdur(&ic, &ep, h, &ad, &sifre).await;
            ic.guncelle(|d| (d.asama, d.neden) = (Asama::Bitti, neden));
        }));
        true
    }

    /// Kullanici bitirdi.
    pub fn bitir(&self) {
        let _sira = kilit(&self.sira);
        self.bitir_is();
    }
    fn bitir_is(&self) {
        if let Some(j) = kilit(&self.is).take() {
            j.abort();
            let _ = self.rt.block_on(async { timeout(Duration::from_secs(1), j).await });
            self.ic.guncelle(|d| (d.asama, d.neden) = (Asama::Bos, String::new()));
        }
    }

    /// Durum `surum`den yeniyse hemen, degilse degisince ya da sure dolunca doner.
    pub fn durum(&self, surum: u64, bekle: Duration) -> String {
        let s = kilit(&self.ic.st);
        let (s, _) = self.ic.degisti.wait_timeout_while(s, bekle, |s| s.surum == surum).unwrap_or_else(|e| e.into_inner());
        serde_json::to_string(&*s).unwrap_or_default()
    }

    /// Siradaki kareyi `al`a verir. Cozucu yeni acildiysa tam kareye kadar gelenler atlanir.
    pub fn kare<R>(&self, bekle: Duration, al: impl FnOnce(u32, &[u8]) -> R) -> Option<R> {
        let son = Instant::now() + bekle;
        let mut k = kilit(&self.ic.kare);
        loop {
            while let Some((mon, seq, d)) = k.q.pop_front() {
                if k.bekle && !tam_kare(&d) {
                    self.ic.onayla(seq);
                    continue;
                }
                k.bekle = false;
                k.no = k.no.wrapping_add(1);
                let no = k.no;
                k.yolda.push_back((no, seq, mon));
                while k.yolda.len() > 64 {
                    k.yolda.pop_front();
                }
                drop(k);
                return Some(al(no, &d));
            }
            let kalan = son.checked_duration_since(Instant::now())?;
            k = self.ic.kare_var.wait_timeout(k, kalan).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Cozucu `no`yu bitirdi. Donen: ekrana konsun mu (odada eski nesil ve karartma gosterilmez).
    pub fn cozuldu(&self, no: u32) -> bool {
        let mut k = kilit(&self.ic.kare);
        // Eslesmeyen sonuc onceki cozucudendir ya da onceki baglantidandir: PC'ye onay gitmez.
        let Some(i) = k.yolda.iter().position(|y| y.0 == no) else { return false };
        let (_, seq, mon) = k.yolda[i];
        k.yolda.drain(..=i);
        drop(k);
        self.ic.onayla(seq);
        self.ic.kareler.fetch_add(1, SeqCst);
        let d = kilit(&self.ic.st);
        !self.ic.duraklat.load(SeqCst) && (!d.oda || (!d.gizli && mon as u32 == self.ic.nesil.load(SeqCst)))
    }

    /// Cozucu yeni acildi ya da bozuldu: tam kare iste.
    pub fn yeni_cozucu(&self) {
        let mut k = kilit(&self.ic.kare);
        k.bekle = true;
        // Eski cozucudekiler kayboldu; onaylanmazsa PC onlari bekler.
        let son = k.yolda.back().map(|y| y.1);
        k.yolda.clear();
        drop(k);
        if let Some(s) = son {
            self.ic.onayla(s);
        }
        self.ic.yolla(ToHost::Refresh);
    }

    /// Uygulama alta atildi: kareler onaylanmadigi icin PC neredeyse hic gondermez, ses durur.
    /// Telefon uygulamayi dondurup baglantiyi koparirsa PC `sn` saniye bekler. None: one gelindi.
    pub fn duraklat(&self, sn: Option<u16>) {
        let ic = &self.ic;
        if ic.duraklat.swap(sn.is_some(), SeqCst) == sn.is_some() {
            return;
        }
        ic.beklet.store(sn.unwrap_or(0).into(), SeqCst);
        if sn.is_some() {
            // Donunce eski goruntu bir an bile gorunmesin.
            let mut k = kilit(&ic.kare);
            k.q.clear();
            k.yolda.clear();
            k.bekle = true;
            drop(k);
            ic.birak(); // basili dugme karsida kalmasin, donuste eski dokunus tamamlanmasin
        }
        *kilit(&ic.son_an) = sn.map(|s| std::time::SystemTime::now() + Duration::from_secs(s.into()));
        ic.hoparlor.one(sn.is_none());
        ic.ses_iste();
        ic.haber();
        if sn.is_none() {
            ic.donus_say.store(ic.kare_say.load(SeqCst), SeqCst);
            *kilit(&ic.donus) = Some(Instant::now());
            self.yeni_cozucu();
            ic.onayla(ic.son_gelen.load(SeqCst));
            ic.uyan.notify_one();
        }
    }

    pub fn ses(&self, out: &mut [i16]) -> bool {
        self.ic.hoparlor.cek(out)
    }
    pub fn ses_ac(&self, evet: bool) {
        self.ic.hoparlor.ac(evet);
        self.ic.ses_iste();
    }
    pub fn ses_duzeyi(&self, n: u8) {
        if self.ic.hoparlor.kis(n) {
            self.ic.ses_iste();
        }
    }

    /// "Bu kisiye mi baglaniyorsun?" sorusunun cevabi.
    /// Baska baglantinin sorusuna ait gec kalmis cevap sayilmaz.
    pub fn cevapla(&self, nesil: u32, evet: bool) {
        if let Some((_, c)) = kilit(&self.ic.cevap).take_if(|c| c.0 == nesil) {
            let _ = c.send(evet);
        }
    }

    /// Secili ekrana gore 0..65535.
    pub fn fare(&self, x: u16, y: u16) {
        self.ic.git(x as f32 / 65535.0, y as f32 / 65535.0);
    }
    pub fn dugme(&self, button: u8, down: bool) {
        self.ic.dugme(button, down);
    }
    /// Ham dokunus (bkz. el.rs). Donen: telefondaki goruntu nasil buyusun ve kaysin.
    pub fn dokun(&self, o: Olay) -> Option<crate::el::Bak> {
        let mut e = kilit(&self.ic.el);
        if !self.ic.izinli() {
            let _ = e.birak();
            return None;
        }
        let (l, b) = e.olay(o);
        for i in l {
            if let Is::Say(n, ms) = i {
                let ic = self.ic.clone();
                self.rt.spawn(async move {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    let mut e = kilit(&ic.el);
                    if let Some(l) = e.uzun(n).filter(|_| ic.izinli()) {
                        l.into_iter().for_each(|i| ic.uygula(i));
                        ic.guncelle(|d| d.titre += 1);
                    }
                });
            }
            self.ic.uygula(i);
        }
        b
    }
    /// Kontrol ekrani acildi / kapandi.
    pub fn kontrolde(&self, b: bool) {
        if self.ic.kontrolde.swap(b, SeqCst) != b {
            if !b { self.ic.birak() }
            self.ic.kalite_yolla();
        }
    }
    /// Secili yaziyi bilgisayarda kopyalatir; gelince `pano_no` artar.
    pub fn kopyala(&self) {
        if !self.ic.izinli() || !kilit(&self.ic.st).pano { return }
        *kilit(&self.ic.pano) = (Some(Instant::now()), String::new());
        self.kisayol(3);
    }
    pub fn pano_al(&self) -> String {
        std::mem::take(&mut kilit(&self.ic.pano).1)
    }
    /// Telefondaki yazi: ortak pano aciksa oradan yapistirilir, degilse harf harf yazilir.
    /// Kod gibi kisa yazi her zaman yazilir: oyunlarin kutulari Ctrl+V'yi tanimaz.
    pub fn yapistir(&self, s: &str) {
        self.ic.tutulan();
        let (pano, yazar) = { let d = kilit(&self.ic.st); (d.pano, d.yazar) };
        if pano && !(yazar && s.chars().count() <= 32 && !s.contains('\n')) {
            let mut n = s.len().min(crate::clip::MAX_TEXT);
            while !s.is_char_boundary(n) { n -= 1 }
            self.ic.girdi([ToHost::Clip(s[..n].into())]);
            self.kisayol(4);
        } else {
            self.metin(s);
        }
    }
    pub fn teker(&self, dx: i16, dy: i16) {
        self.ic.girdi([ToHost::Wheel { dx, dy }]);
    }
    /// Ctrl, Shift ya da Alt'i sonraki tus icin tut / birak.
    pub fn tut(&self, n: u8) {
        if n < 3 && self.ic.izinli() { self.ic.guncelle(|d| d.tutulan ^= 1 << n) }
    }
    /// Bir tusa basip birakir; tutulanlar onunla birlikte basilir.
    /// `ek`: gercek klavyede birlikte basilan Ctrl, Shift, Alt (bit 0, 1, 2). `n` buyuk harf ya da rakam da olabilir.
    pub fn bas(&self, n: u8, ek: u8) {
        if gecerli(n) {
            let mut t = self.ic.tutulan();
            t.extend((0..3).filter(|i| ek >> i & 1 == 1 && !t.contains(i)).collect::<Vec<_>>());
            t.push(n);
            self.birlikte(&t);
        }
    }
    /// Tus parmak kalkana kadar karsida basili durur: oyunda kosmak, metinde ilerlemek gercek klavyedeki gibidir.
    pub fn tus_tut(&self, n: u8, down: bool) {
        if n < 3 || !gecerli(n) { return }
        let Some(no) = self.ic.bas(Bas::Tus(n), down) else { return };
        // Win, Esc, PrtSc ve CapsLock'un yinelenmesi ise yaramaz.
        if matches!(n, 3 | 4 | 17 | 31) { return }
        let ic = self.ic.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(YINELE.0).await;
            while ic.yinele(n, no) { tokio::time::sleep(YINELE.1).await }
        });
    }
    pub fn kisayol(&self, n: u8) {
        if let Some(l) = KISAYOL.get(n as usize) { self.birlikte(l) }
    }
    fn birlikte(&self, l: &[u8]) {
        // Suruklerken basili tutulan Ctrl, Shift, Alt'a ve parmagin tuttugu Win'e dokunulmaz: onlar birakilinca kalkacak.
        let b = kilit(&self.ic.basili);
        let m = b.iter().fold(0, |a, x| a | x.1);
        let son = l.len().saturating_sub(1);
        let l: Vec<u8> = l.iter().copied().enumerate().filter(|(i, n)| if *n < 3 { m >> n & 1 == 0 } else { *i == son || !b.iter().any(|x| x.0 == Bas::Tus(*n)) }).map(|x| x.1).collect();
        self.ic.girdi(l.iter().map(|n| tus(*n, true)).chain(l.iter().rev().map(|n| tus(*n, false))));
    }
    /// Klavyeden yazilan. Ctrl tutuluyorsa harf degil kisayoldur.
    pub fn metin(&self, s: &str) {
        let t = self.ic.tutulan();
        // Klavye bazen bir kelimeyi birden verir; o kisayol degildir, yazilir.
        if let (false, [c]) = (t.is_empty(), s.as_bytes()) && c.is_ascii_alphanumeric() {
            self.birlikte(&[&t[..], &[c.to_ascii_uppercase()]].concat());
        } else if kilit(&self.ic.st).yazar {
            let v: Vec<char> = s.chars().take(4000).collect();
            self.ic.girdi(v.chunks(MAX_TYPE).map(|p| ToHost::Text(p.iter().collect())));
        }
    }
    pub fn kontrol_iste(&self) {
        let d = kilit(&self.ic.st);
        if d.kontrol || !d.istenir || d.istek == "bekliyor" { return }
        drop(d);
        self.ic.guncelle(|d| d.istek = "bekliyor");
        self.ic.yolla(ToHost::AskControl);
    }

    pub fn ekran_sec(&self, n: u8) {
        self.ic.guncelle(|d| if n < d.ekranlar { d.ekran = n });
        self.ic.ekran_degisti();
        self.ic.yolla(ToHost::Monitor(n));
    }

    pub fn kalite(&self, q: u8) {
        self.ic.kalite.store(q as u32 + 1, SeqCst);
        self.ic.kalite_yolla();
    }

    pub fn yaz(&self, s: &str) {
        let s = clean_text(s);
        if !s.is_empty() {
            self.ic.yolla(ToHost::Chat(s)); // kendi yazim da karsidan doner, listeye o zaman girer
        }
    }

    /// -1: gorunmuyor; degilse x << 16 | y.
    pub fn imlec(&self) -> i64 {
        if let Some((x, y, _)) = kilit(&self.ic.yerel).filter(|y| y.2.elapsed() < YEREL) {
            return ((x * 65535.0).round() as i64) << 16 | (y * 65535.0).round() as i64;
        }
        let v = self.ic.imlec.load(SeqCst);
        if v >> 32 == 0 { -1 } else { (v & 0xffff_ffff) as i64 }
    }

    pub fn olcum(&self) -> Olcum {
        let c = *kilit(&self.ic.masraf);
        Olcum { kare: self.ic.kareler.load(SeqCst), bayt: self.ic.bayt.load(SeqCst), hazirlama: c.cap as u32 + c.enc as u32, yol: c.trip as u32, dogrudan: self.ic.dogrudan.load(SeqCst) }
    }

    /// Wi-Fi'dan mobil internete gecildi.
    pub fn ag_degisti(&self) {
        for e in self.ep.get().cloned().into_iter().chain(kilit(&self.ic.hat).clone()) {
            self.rt.spawn(async move { e.network_change().await });
        }
    }
}

impl Drop for Izleyici {
    fn drop(&mut self) {
        self.bitir();
    }
}

fn satir(d: &mut Durum, s: Satir) {
    d.sohbet.push(s);
    if d.sohbet.len() > MAX_LINES {
        d.sohbet.remove(0);
    }
}

impl Ic {
    fn ses_iste(&self) {
        self.yolla(ToHost::Sound(self.hoparlor.istenir()));
    }
    /// Arka plana gectigimizi ya da dondugumuzu soyler; eski PC bu mesaji tanimaz, ona gitmez.
    fn haber(&self) {
        if self.bekler.load(SeqCst) {
            self.yolla(ToHost::Away(self.beklet.load(SeqCst) as u16));
        }
    }
    fn onayla(&self, seq: u32) {
        // Arka planda onaylar bekletilir: PC birkac kareden sonra durur, internet harcanmaz (bkz. `uyku`).
        if !self.duraklat.load(SeqCst) {
            self.son_onay.store(seq, SeqCst);
            self.yolla(ToHost::Ack(seq));
        }
    }
}

/// Oturumu acik tutar: koparsa sormadan geri doner. Donen: bitme nedeni.
async fn surdur(ic: &Arc<Ic>, ep: &Endpoint, hedef: Hedef, ad: &str, sifre: &str) -> String {
    let (mut h, mut geri) = (hedef, false);
    let mut koptu = None::<Instant>;
    loop {
        match oturum(ic, ep, &h, ad, sifre, geri).await {
            Ok(Son::Bitti(n)) => return n,
            Ok(Son::Koptu(k, sure)) => {
                if sure > Duration::from_secs(3) || koptu.is_none() {
                    koptu = Some(Instant::now());
                }
                (h, geri) = (k, true);
            }
            Err(e) if !geri => return e.to_string(),
            Err(_) => {}
        }
        ic.guncelle(|d| d.asama = Asama::Kopuk);
        tokio::time::sleep(Duration::from_millis(700)).await;
        // Arka plandayken yeniden baglanilmaz: PC bekler, one gelince donulur. Ne zaman vazgecilecegini uygulama bilir.
        while ic.duraklat.load(SeqCst) {
            ic.uyan.notified().await;
        }
        koptu = koptu.max(*kilit(&ic.donus));
        if koptu.is_none_or(|t| t.elapsed() > RETRY) {
            return "Bağlantı koptu ve yeniden kurulamadı.".into();
        }
    }
}

/// Oturum nasil biterse bitsin (iptal dahil) izi silinir.
struct Kapat(Arc<Ic>, Connection);
impl Drop for Kapat {
    fn drop(&mut self) {
        *kilit(&self.0.tx) = None;
        *kilit(&self.0.hat) = None;
        let mut k = kilit(&self.0.kare);
        k.q.clear();
        k.yolda.clear();
        k.bekle = true;
        drop(k);
        self.0.imlec.store(0, SeqCst);
        *kilit(&self.0.yerel) = None;
        self.0.birak();
        self.0.hoparlor.izin(false);
        self.1.close(0u8.into(), b"kapatildi");
    }
}

async fn oturum(ic: &Arc<Ic>, ep: &Endpoint, hedef: &Hedef, ad: &str, sifre: &str, geri: bool) -> Result<Son> {
    let ((id, oda), numara) = match hedef {
        Hedef::Numara(c) => {
            let f = code::lookup(ep, c).await?;
            let isim = f.name.unwrap_or_default();
            if !sifre.is_empty() {
                // Sifre, kullanici karsidakinin adini onaylamadan gitmez.
                let (tx, rx) = oneshot::channel();
                let nesil = kilit(&ic.st).nesil;
                *kilit(&ic.cevap) = Some((nesil, tx));
                ic.guncelle(|d| (d.asama, d.oda, d.kimlik, d.ad) = (Asama::Soru, f.room, f.id.to_z32(), isim));
                if !matches!(timeout(Duration::from_secs(90), rx).await, Ok(Ok(true))) {
                    return Ok(Son::Bitti("Bağlanmadın, şifren gönderilmedi.".into()));
                }
            } else {
                ic.guncelle(|d| d.ad = isim);
            }
            ((f.id, f.room), c.clone())
        }
        Hedef::Kisi(id) => ((*id, false), String::new()),
        Hedef::Oda(id) => ((*id, true), String::new()),
    };
    let h = Hello { name: ad.into(), code: numara, password: sifre.into(), resume: geri };
    let l = fast::knock(ep, id, if oda { ROOM_ALPN } else { ALPN }, h, false, || if !geri {
        ic.guncelle(|d| (d.asama, d.oda) = (Asama::Onay, oda));
    }).await?;
    let Line { conn, mut tx, mut rx, ep: hat } = match l {
        Ok(l) => l,
        Err(neden) => return Ok(Son::Bitti(neden)),
    };
    let _kapat = Kapat(ic.clone(), conn.clone());
    let (isim, kontrol, ses, pano, ekranlar, yetenek) = match timeout(Duration::from_secs(20), recv_caps(&mut rx, MAX_HELLO)).await?? {
        (ToViewer::Accepted { name, control, sound, clip, monitors }, c) => (clean_name(&name), control && !oda, sound, clip && !oda, monitors.clamp(1, 8), c),
        (ToViewer::Rejected(n), _) => return Ok(Son::Bitti(n.chars().take(200).collect())),
        _ => bail!("Beklenmeyen yanıt geldi."),
    };
    let (itx, mut irx) = mpsc::unbounded_channel();
    *kilit(&ic.tx) = Some(itx.clone());
    *kilit(&ic.hat) = Some(hat.0.clone());
    *kilit(&ic.masraf) = Cost::default();
    ic.son_gelen.store(0, SeqCst);
    ic.son_onay.store(0, SeqCst);
    ic.guncelle(|d| {
        (d.asama, d.ad, d.oda, d.ses, d.ekranlar) = (Asama::Izliyor, isim, oda, ses, ekranlar);
        (d.kontrol, d.istenir, d.istek, d.yazar, d.tutulan) = (kontrol, !oda && yetenek & CAP_ASK != 0, "", yetenek & CAP_TEXT != 0, 0);
        (d.pano, d.engel) = (pano, 0);
        // Kopukken karartilmis olabilir: donuste odanin ilk haberi gelene kadar eski goruntu acilmaz.
        d.gizli = oda && geri;
        d.kimlik = if oda { String::new() } else { id.to_z32() };
        d.ekran = if geri { d.ekran.min(ekranlar - 1) } else { 0 };
    });
    if !oda {
        // Once izlenir: en iyi goruntu. Kontrol ancak ekrandaki dugmeyle istenir.
        ic.kalite_yolla();
        let n = kilit(&ic.st).ekran;
        if n > 0 {
            let _ = itx.send(ToHost::Monitor(n));
        }
    }
    ic.hoparlor.izin(ses);
    ic.bekler.store(yetenek & CAP_AWAY != 0, SeqCst);
    ic.ses_iste();
    if ic.duraklat.load(SeqCst) {
        ic.haber(); // baglanirken alta atildi
    }
    let (basladi, oldu, doldu) = (Instant::now(), AtomicBool::new(false), AtomicBool::new(false));

    let goruntu = async {
        let mut v = loop {
            match timeout(STALL, conn.accept_uni()).await {
                Ok(v) => break v?,
                // Oda sahibi ekranini karartmisken girildi.
                Err(_) if oda => {}
                Err(_) => bail!("Görüntü gelmedi."),
            }
        };
        loop {
            let f = recv_frame(&mut v).await?;
            ic.bayt.fetch_add(f.2.len() as u64, SeqCst);
            ic.son_gelen.store(f.1, SeqCst);
            ic.kare_say.fetch_add(1, SeqCst);
            if ic.duraklat.load(SeqCst) {
                kilit(&ic.kare).bekle = true;
                continue;
            }
            let mut k = kilit(&ic.kare);
            if ic.duraklat.load(SeqCst) {
                k.bekle = true; // tam bu sirada alta atildi
                continue;
            }
            if k.q.len() >= QUEUE {
                // Cozucu durdu (ekran yok): bastan, tam kareden baslanir.
                let son = k.q.back().map(|f| f.1);
                k.q.clear();
                k.bekle = true;
                drop(k);
                if let Some(s) = son {
                    ic.onayla(s);
                }
                ic.yolla(ToHost::Refresh);
                k = kilit(&ic.kare);
            }
            k.q.push_back(f);
            ic.kare_var.notify_one();
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let giden = async {
        let mut sonraki = None;
        while let Some(mut m) = match sonraki.take() { Some(m) => Some(m), None => irx.recv().await } {
            // Yavas internette fare konumlari birikmesin: arka arkaya gelenlerin yalnizca sonuncusu gider.
            while matches!(m, ToHost::MouseMove { .. }) && let Ok(n) = irx.try_recv() {
                if matches!(n, ToHost::MouseMove { .. }) { m = n } else { sonraki = Some(n); break }
            }
            if oda && matches!(m, ToHost::Monitor(_) | ToHost::Quality(_)) || matches!(m, ToHost::Away(_)) && yetenek & CAP_AWAY == 0 {
                continue;
            }
            timeout(STALL, send(&mut tx, &m)).await.context("Bağlantı yanıt vermiyor.")??;
        }
        Err(anyhow!("bitti"))
    };
    let gelen = async {
        loop {
            match recv::<ToViewer>(&mut rx).await? {
                ToViewer::Cursor(c) => ic.imlec.store(c.map_or(0, |(x, y)| 1 << 32 | (x as u64) << 16 | y as u64), SeqCst),
                ToViewer::Load(c) => *kilit(&ic.masraf) = c,
                ToViewer::Sound(b) => {
                    ic.hoparlor.izin(b);
                    ic.guncelle(|d| d.ses = b);
                }
                ToViewer::Control(b) => {
                    // Once izin kalkar, sonra birakilir: arada yeni bir basis cikmaz.
                    ic.guncelle(|d| (d.kontrol, d.istek) = (b && !oda, ""));
                    ic.birak();
                }
                ToViewer::ClipOn(b) => {
                    ic.guncelle(|d| d.pano = b && !oda);
                    if !b { *kilit(&ic.pano) = (None, String::new()) }
                }
                // Karsinin panosu yalnizca "Telefona kopyala"dan hemen sonra alinir, baska zaman atilir.
                ToViewer::Clip(t) => {
                    let acik = kilit(&ic.st).pano;
                    let mut p = kilit(&ic.pano);
                    if p.0.take_if(|a| a.elapsed() < PANO).is_some() && acik && !oda {
                        p.1 = t;
                        drop(p);
                        ic.guncelle(|d| d.pano_no += 1);
                    }
                }
                ToViewer::Blocked(n) => ic.guncelle(|d| d.engel = n),
                ToViewer::ControlNo => ic.guncelle(|d| d.istek = "ret"),
                ToViewer::Monitors(n) => {
                    let once = kilit(&ic.st).ekran;
                    ic.guncelle(|d| {
                        d.ekranlar = n.clamp(1, 8);
                        d.ekran = d.ekran.min(d.ekranlar - 1);
                    });
                    if kilit(&ic.st).ekran != once { ic.ekran_degisti() }
                }
                ToViewer::Chat { from, text } => {
                    let (kim, yazi) = (if from.is_empty() { from } else { clean_name(&from) }, clean_text(&text));
                    ic.guncelle(|d| satir(d, Satir { ben: !kim.is_empty() && if d.oda { kim == ad } else { kim != d.ad }, kim, yazi, an: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs()) }));
                }
                ToViewer::Room { names, left, hidden, epoch, .. } if oda => {
                    ic.nesil.store(epoch as u32, SeqCst);
                    let acildi = std::mem::replace(&mut kilit(&ic.st).gizli, hidden) && !hidden;
                    if acildi {
                        let _ = itx.send(ToHost::Refresh);
                    }
                    ic.guncelle(|d| (d.odadakiler, d.kalan_dk) = (names.iter().take(16).map(|n| clean_name(n)).collect(), left));
                }
                _ => {}
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let sesler = async {
        loop {
            let d = conn.read_datagram().await?;
            if d.len() < 5 || d.len() > crate::jitter::MAX_PACKET {
                continue;
            }
            let sira = u32::from_le_bytes(d[..4].try_into()?);
            ic.bayt.fetch_add(d.len() as u64, SeqCst);
            // Ust bit: odadaki birinin konusmasi, bu surum calmaz.
            if sira >> 31 == 0 && !ic.duraklat.load(SeqCst) {
                ic.hoparlor.koy(sira, &d[4..]);
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Telefon uyurken PC baglantiyi birakmis olabilir; biz bunu uykudayken sayamayiz. Donunce istenen kare gelmezse yeniden baglanilir.
    let canli = async {
        let mut gorulen = *kilit(&ic.donus);
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let d = *kilit(&ic.donus);
            if d == gorulen || ic.duraklat.load(SeqCst) {
                continue;
            }
            gorulen = d;
            tokio::time::sleep(DONUS).await;
            if *kilit(&ic.donus) == d && ic.kare_say.load(SeqCst) == ic.donus_say.load(SeqCst) && !kilit(&ic.st).gizli && !ic.duraklat.load(SeqCst) {
                oldu.store(true, SeqCst);
                bail!("Bağlantı uykuda kaldı.");
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Arka plandayken 5 saniyede bir onay: PC baglantiyi kopmus saymaz.
    let uyku = async {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if ic.duraklat.load(SeqCst) {
                if kilit(&ic.son_an).is_some_and(|t| std::time::SystemTime::now() >= t) {
                    doldu.store(true, SeqCst);
                    bail!("sure doldu");
                }
                // Her seferinde tek kare: hepsi onaylansa PC yeniden 14 kare yollardi.
                let n = ic.son_gelen.load(SeqCst).min(ic.son_onay.load(SeqCst).saturating_add(1));
                ic.son_onay.store(n, SeqCst);
                let _ = itx.send(ToHost::Ack(n));
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let yol = async {
        loop {
            ic.dogrudan.store(conn.paths().iter().any(|p| p.is_selected() && p.is_ip()), SeqCst);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let r = tokio::select! { r = goruntu => r, r = giden => r, r = gelen => r, r = yol => r, r = uyku => r, r = sesler => r, r = canli => r, _ = conn.closed() => Ok(()) };
    if doldu.load(SeqCst) {
        return Ok(Son::Bitti("Uygulama arka planda kaldığı için bağlantı kapandı.".into()));
    }
    if oldu.load(SeqCst) {
        conn.close(LOST.into(), b"koptu");
        return Ok(Son::Koptu(if oda { Hedef::Oda(id) } else { Hedef::Kisi(id) }, basladi.elapsed()));
    }
    // Kapanis nedeni akis hatasindan biraz sonra gelebilir.
    let _ = timeout(Duration::from_millis(300), conn.closed()).await;
    Ok(match conn.close_reason() {
        // PC yanit alamayinca boyle kapatir ve bekler: bitti degil, geri donulur.
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == LOST.into() => Son::Koptu(if oda { Hedef::Oda(id) } else { Hedef::Kisi(id) }, basladi.elapsed()),
        Some(ConnectionError::ApplicationClosed(c)) => Son::Bitti(match &c.reason[..] {
            CLOSED => "Oda kapandı.",
            EXPIRED => "Odanın süresi doldu.",
            KICKED => "Odadan çıkarıldın.",
            _ => "Karşı taraf bağlantıyı bitirdi.",
        }.into()),
        Some(_) => Son::Koptu(if oda { Hedef::Oda(id) } else { Hedef::Kisi(id) }, basladi.elapsed()),
        None => return Err(r.err().unwrap_or_else(|| anyhow!("Bağlantı kapandı."))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_frames() {
        assert!(tam_kare(&[0, 0, 0, 1, 0x67, 1]) && tam_kare(&[0, 0, 0, 1, 9, 16, 0, 0, 1, 0x65]));
        assert!(!tam_kare(&[0, 0, 0, 1, 0x41, 1, 2]) && !tam_kare(&[]));
    }
    #[test]
    fn bad_targets_are_refused() {
        let i = Izleyici::new(yeni_anahtar(), "Deniz", "telefon").unwrap();
        assert!(!i.baglan("12345", "", 1) && !i.baglan("abc", "", 1));
        assert!(i.durum(u64::MAX, Duration::ZERO).contains("\"asama\":\"bos\""));
    }

    /// Onceki cozucunun gec kalan sonucu yeni karelere dokunmaz.
    #[test]
    fn late_results_are_ignored() {
        let i = Izleyici::new(yeni_anahtar(), "a", "b").unwrap();
        let koy = |seq| kilit(&i.ic.kare).q.push_back((0, seq, vec![0, 0, 1, 0x65]));
        let al = || i.kare(Duration::ZERO, |no, _| no).unwrap();
        koy(500);
        let eski = al();
        i.yeni_cozucu();
        koy(1);
        koy(2);
        let (bir, iki) = (al(), al());
        assert!(!i.cozuldu(eski));
        assert_eq!(kilit(&i.ic.kare).yolda.len(), 2);
        assert!(i.cozuldu(bir) && i.cozuldu(iki) && !i.cozuldu(iki));
        assert_eq!(i.olcum().kare, 2);
    }

    fn kontrollu() -> (Ic, mpsc::UnboundedReceiver<ToHost>) {
        let (ic, (tx, rx)) = (Ic::default(), mpsc::unbounded_channel());
        *kilit(&ic.tx) = Some(tx);
        ic.kontrolde.store(true, SeqCst);
        ic.guncelle(|d| (d.asama, d.kontrol) = (Asama::Izliyor, true));
        (ic, rx)
    }
    fn gidenler(rx: &mut mpsc::UnboundedReceiver<ToHost>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok()).map(|m| match m {
            ToHost::Key { vk, down, .. } => format!("{vk:x}{}", if down { '+' } else { '-' }),
            ToHost::Button { button, down } => format!("d{button}{}", if down { '+' } else { '-' }),
            ToHost::ReleaseAll => "birak".into(),
            ToHost::MouseMove { .. } => "git".into(),
            _ => "?".into(),
        }).collect()
    }

    /// Dugme basiliyken Ctrl secimi degisse de Ctrl karsida basili kalmaz.
    #[test]
    fn modifier_is_released_with_its_button() {
        let (ic, mut rx) = kontrollu();
        ic.guncelle(|d| d.tutulan = 1);
        ic.dugme(0, true);
        ic.guncelle(|d| d.tutulan = 2);
        ic.dugme(0, false);
        assert_eq!(gidenler(&mut rx), ["11+", "d0+", "d0-", "11-"]);
        assert_eq!(kilit(&ic.st).tutulan, 0);
        // Ayni dugmeye ikinci basis sayilmaz; iki dugme Ctrl'yi paylasirsa son kalkan birakir.
        ic.guncelle(|d| d.tutulan = 1);
        ic.dugme(0, true);
        ic.dugme(0, true);
        ic.dugme(1, true);
        ic.dugme(0, false);
        ic.dugme(1, false);
        ic.dugme(1, false);
        assert_eq!(gidenler(&mut rx), ["11+", "d0+", "d1+", "d0-", "d1-", "11-"]);
    }

    /// Izin yokken, kontrol ekrani kapaliyken, kopukken ve arka planda hicbir girdi cikmaz.
    #[test]
    fn input_needs_permission_and_open_screen() {
        let (ic, mut rx) = kontrollu();
        let dene = |ic: &Ic| { ic.dugme(0, true); ic.dugme(0, false); ic.git(0.5, 0.5); };
        ic.kontrolde.store(false, SeqCst);
        dene(&ic);
        ic.kontrolde.store(true, SeqCst);
        ic.guncelle(|d| d.kontrol = false);
        dene(&ic);
        ic.guncelle(|d| (d.kontrol, d.asama) = (true, Asama::Kopuk));
        dene(&ic);
        ic.guncelle(|d| d.asama = Asama::Izliyor);
        ic.duraklat.store(true, SeqCst);
        dene(&ic);
        assert!(gidenler(&mut rx).is_empty());
        ic.duraklat.store(false, SeqCst);
        dene(&ic);
        assert_eq!(gidenler(&mut rx), ["d0+", "d0-", "git"]);
    }

    /// Suruklerken kullanilan kisayol, surukleme icin basili duran Ctrl'yi birakmaz. Izin yokken pano da beklenmez.
    #[test]
    fn shortcuts_respect_the_drag_and_permission() {
        let i = Izleyici::new(yeni_anahtar(), "Ali", "tel").unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        *kilit(&i.ic.tx) = Some(tx);
        i.ic.kontrolde.store(true, SeqCst);
        i.ic.guncelle(|d| (d.asama, d.kontrol, d.pano) = (Asama::Izliyor, true, true));
        i.tut(0);
        i.dugme(0, true);
        i.kisayol(3);
        i.dugme(0, false);
        assert_eq!(gidenler(&mut rx), ["11+", "d0+", "43+", "43-", "d0-", "11-"]);
        i.kopyala();
        assert!(kilit(&i.ic.pano).0.is_some());
        let _ = gidenler(&mut rx);
        // Alta atilinca kuyruk ve beklenen pano silinir, izin kalkinca hicbir sey tutulmaz.
        kilit(&i.ic.kare).q.push_back((0, 7, vec![0, 0, 1, 0x65]));
        i.duraklat(Some(300));
        assert!(kilit(&i.ic.kare).q.is_empty() && kilit(&i.ic.pano).0.is_none());
        i.duraklat(None);
        i.ic.guncelle(|d| d.kontrol = false);
        let _ = gidenler(&mut rx);
        i.kopyala();
        i.tut(1);
        assert!(kilit(&i.ic.pano).0.is_none() && kilit(&i.ic.st).tutulan == 0 && gidenler(&mut rx).is_empty());
    }

    /// Basili tutulan tus arada birakilmadan yinelenir, parmak kalkinca bir kez birakilir ve yineleme durur.
    #[test]
    fn held_key_stays_down_until_the_finger_lifts() {
        let i = Izleyici::new(yeni_anahtar(), "Ali", "tel").unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        *kilit(&i.ic.tx) = Some(tx);
        i.ic.kontrolde.store(true, SeqCst);
        i.ic.guncelle(|d| (d.asama, d.kontrol) = (Asama::Izliyor, true));
        // Kisa dokunus: bir basis, bir birakis; ikinci basis sayilmaz.
        i.tus_tut(9, true);
        i.tus_tut(9, true);
        i.tus_tut(9, false);
        i.tus_tut(9, false);
        assert_eq!(gidenler(&mut rx), ["25+", "25-"]);
        // Ayni tusa yeniden basilinca ilk dokunusun yinelemesi karismaz.
        let t0 = Instant::now();
        i.tus_tut(9, true);
        i.tus_tut(9, false);
        std::thread::sleep(YINELE.0 / 2);
        let t1 = Instant::now();
        i.tus_tut(9, true);
        std::thread::sleep((t0 + YINELE.0 + YINELE.1 * 2).saturating_duration_since(Instant::now()));
        let l = gidenler(&mut rx);
        assert!(t1.elapsed() >= YINELE.0 || l == ["25+", "25-", "25+"], "{l:?}");
        i.tus_tut(9, false);
        gidenler(&mut rx);
        // Win tutulurken kisayol Win'i birakmaz; Win+Ctrl+O yine tamamdir.
        i.tus_tut(3, true);
        i.kisayol(8);
        i.tus_tut(3, false);
        assert_eq!(gidenler(&mut rx), ["5b+", "11+", "4f+", "4f-", "11-", "5b-"]);
        // Ctrl ile uzun basis.
        i.tut(0);
        i.tus_tut(11, true);
        std::thread::sleep(YINELE.0 + YINELE.1 * 6);
        i.tus_tut(11, false);
        let l = gidenler(&mut rx);
        let n = l.len();
        assert!(n >= 6 && l[..2] == ["11+", "27+"] && l[n - 2..] == ["27-", "11-"] && l[2..n - 2].iter().all(|x| x == "27+"), "{l:?}");
        std::thread::sleep(YINELE.1 * 4);
        assert!(gidenler(&mut rx).is_empty() && kilit(&i.ic.st).tutulan == 0);
        // F tuslari da basili kalir; Win yinelenmez. Ekran kapaninca hepsi biter.
        i.tus_tut(3, true);
        i.tus_tut(12, true);
        i.tus_tut(1, true);
        i.tus_tut(200, true);
        assert_eq!(gidenler(&mut rx), ["5b+", "28+"]);
        i.kontrolde(false);
        std::thread::sleep(YINELE.0 + YINELE.1 * 3);
        assert_eq!(gidenler(&mut rx).iter().filter(|x| *x != "?").collect::<Vec<_>>(), ["birak"]);
        assert!(kilit(&i.ic.basili).is_empty());
    }

    /// Basis, kontrolun kapanmasiyla ayni ana gelse de tus karsida ya da listede kalmaz.
    #[test]
    fn press_racing_with_the_end_leaves_nothing_held() {
        let (ic, mut rx) = kontrollu();
        let (ic, b) = (Arc::new(ic), Arc::new(std::sync::Barrier::new(2)));
        const N: usize = 3000;
        let t = { let (ic, b) = (ic.clone(), b.clone()); std::thread::spawn(move || for _ in 0..N { b.wait(); ic.bas(Bas::Tus(9), true); b.wait(); }) };
        for _ in 0..N {
            ic.kontrolde.store(true, SeqCst);
            b.wait();
            ic.kontrolde.store(false, SeqCst);
            ic.birak();
            b.wait();
            assert!(kilit(&ic.basili).is_empty());
            let l = gidenler(&mut rx);
            assert!(l == ["birak"] || l == ["25+", "birak"], "{l:?}");
        }
        t.join().unwrap();
    }

    /// Birakinca beklenen pano da unutulur: sonraki baglantinin panosu telefona alinmaz.
    #[test]
    fn letting_go_forgets_the_awaited_copy() {
        let (ic, mut rx) = kontrollu();
        *kilit(&ic.pano) = (Some(Instant::now()), "eski".into());
        ic.birak();
        assert!(matches!(&*kilit(&ic.pano), (None, s) if s.is_empty()));
        assert_eq!(gidenler(&mut rx), ["birak"]);
    }
}
