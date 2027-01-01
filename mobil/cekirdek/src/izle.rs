//! Izleme oturumu. Arayuz bunu sorar: durum (JSON), siradaki kare, imlecin yeri. Hicbir sey arayuzu bekletmez.
use crate::{code, fast::{self, Hello, Line}, proto::*};
use anyhow::{Context, Result, anyhow, bail};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::{Connection, ConnectionError}};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::timeout};

const STALL: Duration = Duration::from_secs(25);
/// Karsi taraf yanit beklemeden en fazla 14 kare yollar.
const QUEUE: usize = 18;
/// PC koptuktan sonra oturumu bu kadar acik tutar.
const RETRY: Duration = Duration::from_secs(30);
const MAX_LINES: usize = 200;
/// Yayin modu: yalnizca izleyene en iyi goruntu.
pub const WATCH: u8 = 4;

#[derive(Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Asama { #[default] Bos, Ariyor, Onay, Izliyor, Kopuk, Bitti }

#[derive(Serialize, Clone)]
pub struct Satir { pub kim: String, pub yazi: String, pub ben: bool }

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
    /// Alinan son kare; arka plandayken onayi bekletilir.
    son_gelen: AtomicU32,
    son_onay: AtomicU32,
    /// Goruntunun geldigi uc nokta; ag degisince ona da haber verilir.
    hat: Mutex<Option<Endpoint>>,
    kalite: AtomicU32,
}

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
    fn yolla(&self, m: ToHost) {
        if let Some(t) = &*kilit(&self.tx) {
            let _ = t.send(m);
        }
    }
}

pub struct Izleyici { rt: tokio::runtime::Runtime, ic: Arc<Ic>, ep: Arc<tokio::sync::OnceCell<Endpoint>>, ad: Mutex<String>, is: Mutex<Option<tokio::task::JoinHandle<()>>> }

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
        Ok(Self { rt, ic, ep, ad: Mutex::new(full_name(takma, cihaz)), is: Mutex::default() })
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
        self.bitir();
        self.ic.duraklat.store(false, SeqCst);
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
        !d.oda || (!d.gizli && mon as u32 == self.ic.nesil.load(SeqCst))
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

    /// Uygulama alta atildi: kareler onaylanmadigi icin PC neredeyse hic gondermez, baglanti acik kalir.
    pub fn duraklat(&self, evet: bool) {
        self.ic.duraklat.store(evet, SeqCst);
        if !evet {
            self.yeni_cozucu();
            self.ic.onayla(self.ic.son_gelen.load(SeqCst));
        }
    }

    pub fn ekran_sec(&self, n: u8) {
        self.ic.guncelle(|d| if n < d.ekranlar { d.ekran = n });
        self.ic.yolla(ToHost::Monitor(n));
    }

    pub fn kalite(&self, q: u8) {
        self.ic.kalite.store(q as u32 + 1, SeqCst);
        self.ic.yolla(ToHost::Quality(q));
    }

    pub fn yaz(&self, s: &str) {
        let s = clean_text(s);
        if !s.is_empty() {
            self.ic.yolla(ToHost::Chat(s)); // kendi yazim da karsidan doner, listeye o zaman girer
        }
    }

    /// -1: gorunmuyor; degilse x << 16 | y.
    pub fn imlec(&self) -> i64 {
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
        if koptu.is_none_or(|t| t.elapsed() > RETRY) {
            return "Bağlantı koptu ve yeniden kurulamadı.".into();
        }
        ic.guncelle(|d| d.asama = Asama::Kopuk);
        tokio::time::sleep(Duration::from_millis(700)).await;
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
        self.1.close(0u8.into(), b"kapatildi");
    }
}

async fn oturum(ic: &Arc<Ic>, ep: &Endpoint, hedef: &Hedef, ad: &str, sifre: &str, geri: bool) -> Result<Son> {
    let ((id, oda), numara) = match hedef {
        Hedef::Numara(c) => { let f = code::lookup(ep, c).await?; ((f.id, f.room), c.clone()) }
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
    let (isim, ses, ekranlar) = match timeout(Duration::from_secs(20), recv_max(&mut rx, MAX_HELLO)).await?? {
        ToViewer::Accepted { name, sound, monitors, .. } => (clean_name(&name), sound, monitors.clamp(1, 8)),
        ToViewer::Rejected(n) => return Ok(Son::Bitti(n.chars().take(200).collect())),
        _ => bail!("Beklenmeyen yanıt geldi."),
    };
    let (itx, mut irx) = mpsc::unbounded_channel();
    *kilit(&ic.tx) = Some(itx.clone());
    *kilit(&ic.hat) = Some(hat.0.clone());
    *kilit(&ic.masraf) = Cost::default();
    ic.son_gelen.store(0, SeqCst);
    ic.son_onay.store(0, SeqCst);
    ic.guncelle(|d| {
        (d.asama, d.ad, d.oda, d.ses, d.ekranlar, d.gizli) = (Asama::Izliyor, isim, oda, ses, ekranlar, false);
        d.kimlik = if oda { String::new() } else { id.to_z32() };
        d.ekran = if geri { d.ekran.min(ekranlar - 1) } else { 0 };
    });
    if !oda {
        // Telefon yalnizca izler: en iyi goruntu, kontrol hic istenmez.
        let q = ic.kalite.load(SeqCst);
        let _ = itx.send(ToHost::Quality(if q == 0 { WATCH } else { q as u8 - 1 }));
        let n = kilit(&ic.st).ekran;
        if n > 0 {
            let _ = itx.send(ToHost::Monitor(n));
        }
    }
    let basladi = Instant::now();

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
            if ic.duraklat.load(SeqCst) {
                kilit(&ic.kare).bekle = true;
                continue;
            }
            let mut k = kilit(&ic.kare);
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
        while let Some(m) = irx.recv().await {
            // Telefon karsida hicbir sey degistirmez; fare ve tus mesaji bu uygulamada hic uretilmez.
            if oda && matches!(m, ToHost::Monitor(_) | ToHost::Quality(_)) {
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
                ToViewer::Sound(b) => ic.guncelle(|d| d.ses = b),
                ToViewer::Monitors(n) => ic.guncelle(|d| {
                    d.ekranlar = n.clamp(1, 8);
                    d.ekran = d.ekran.min(d.ekranlar - 1);
                }),
                ToViewer::Chat { from, text } => {
                    let (kim, yazi) = (if from.is_empty() { from } else { clean_name(&from) }, clean_text(&text));
                    ic.guncelle(|d| satir(d, Satir { ben: !kim.is_empty() && if d.oda { kim == ad } else { kim != d.ad }, kim, yazi }));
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
    // Arka plandayken 5 saniyede bir onay: PC baglantiyi kopmus saymaz.
    let uyku = async {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if ic.duraklat.load(SeqCst) {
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
    let r = tokio::select! { r = goruntu => r, r = giden => r, r = gelen => r, r = yol => r, r = uyku => r, _ = conn.closed() => Ok(()) };
    // Kapanis nedeni akis hatasindan biraz sonra gelebilir.
    let _ = timeout(Duration::from_millis(300), conn.closed()).await;
    Ok(match conn.close_reason() {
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
}
