//! Baglanti kurma, parola + onay, goruntu ve girdi akisi.
use crate::{audio, bulk::Desk, cam::{self, Camera}, capture, clip::{Clip, News}, code, codec, dec, input::Injector, perm::*, proto::*, rate::Rate, voice::{self, Voice}};
use anyhow::{Context, Result, anyhow, bail};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::{Connection, ConnectionError, QuicTransportConfig}};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use tokio::{sync::{mpsc, oneshot}, task::AbortHandle, time::timeout};

pub const APPROVAL_SECS: u64 = 60;
const MAX_BAD: u32 = 5;
/// Yoldaki kare siniri gecikmeyle buyur: 97 ms'de 3 kare, saniyede ~23 kareyle sinirliyordu.
pub fn in_flight(relay: bool, base_ms: u32, fps: f32) -> u32 {
    if relay || base_ms == u32::MAX { 3 } else { (3 + (base_ms as f32 * fps / 1000.0) as u32).min(14) }
}

/// Kare temposu: gec kalan kare bir sonrakini kaydirmaz, boylece kareler esit aralikla cikar.
pub struct Beat(Instant);
impl Beat {
    pub fn new() -> Self {
        Self(Instant::now())
    }
    /// Siradaki kareye kadar beklenecek sure. Bir kareden cok geri kalindiysa arayi kapatmaya calismaz.
    fn next(&mut self, now: Instant, fps: f32) -> Duration {
        let p = Duration::from_secs_f32(1.0 / fps);
        self.0 += p;
        if self.0 + p < now || self.0 > now + p {
            self.0 = now;
        }
        self.0.saturating_duration_since(now)
    }
    pub fn wait(&mut self, fps: f32) {
        std::thread::sleep(self.next(Instant::now(), fps));
    }
}

/// Goruntu yogun hareketli mi? Bir saniyelik pencerelerle karar verir.
pub struct Motion { pub on: bool, start: Instant, new: u32, skipped: u32, calm: u32, hot: u32 }

impl Motion {
    pub fn new() -> Self {
        Self { on: false, start: Instant::now(), new: 0, skipped: 0, calm: 0, hot: 0 }
    }
    pub fn frame(&mut self, skipped: bool) {
        self.new += 1;
        self.skipped += skipped as u32;
    }
    /// true: mod degisti.
    pub fn tick(&mut self, now: Instant, hw: bool) -> bool {
        if now.duration_since(self.start) < Duration::from_secs(1) {
            return false;
        }
        let was = self.on;
        if !self.on {
            // Ekran karti kare atlamaz: uc saniye kesintisiz hareket, oyun ya da video demektir.
            self.hot = if self.new >= 20 { self.hot + 1 } else { 0 };
            self.on = if hw { self.hot >= 3 } else { self.new >= 8 && self.skipped * 5 >= self.new * 2 };
            self.calm = 0;
        } else {
            self.calm = if self.new < 6 { self.calm + 1 } else { 0 };
            self.on = self.calm < 3;
            self.hot = 0;
        }
        (self.start, self.new, self.skipped) = (now, 0, 0);
        was != self.on
    }
}
/// Onaysiz baglanma: bu kadar yanlis sifreden sonra kilitlenir, sure her seferinde ikiye katlanir.
const MAX_BAD_PASSWORD: u32 = 5;
const LOCK: Duration = Duration::from_secs(15 * 60);
/// Yazma/ilerleme bu kadar takilirsa oturum kapatilir.
pub const STALL: Duration = Duration::from_secs(25);

/// Kopan oturuma bu sure icinde sorulmadan donulebilir.
const RESUME: Duration = Duration::from_secs(30);
pub use crate::proto::LOST;

/// Arka plandaki telefonun en gec ne zamana kadar beklenecegi. 0: one dondu.
pub fn until(secs: u16) -> Option<Instant> {
    (secs > 0).then(|| Instant::now() + Duration::from_secs(secs.min(MAX_AWAY).into()))
}

/// Telefon arka plana gecti ya da dondu. Zaten arka plandaysa sure uzamaz.
pub fn nap(a: &Mutex<Option<Instant>>, flow: &Flow, secs: u16) {
    let mut a = a.lock().unwrap_or_else(|e| e.into_inner());
    if secs == 0 || a.is_none() { *a = until(secs) }
    flow.set_away(secs > 0);
}

/// Sure doldu ama telefon ne dondu ne ayrildi. Kendisi 5 sn'de bir baktigi icin biraz pay birakilir.
pub fn overslept(a: &Mutex<Option<Instant>>) -> bool {
    a.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t + Duration::from_secs(10) < Instant::now())
}

/// Baglanti bilerek mi kesildi, yoksa ag yuzunden mi koptu?
pub fn lost(why: Option<&ConnectionError>) -> bool {
    match why {
        Some(ConnectionError::ApplicationClosed(c)) => c.error_code == LOST.into(),
        Some(ConnectionError::LocallyClosed | ConnectionError::VersionMismatch) => false,
        _ => true,
    }
}

/// Akis bitince kapanis nedeni birkac ms sonra gelebilir.
pub async fn why_closed(conn: &Connection) -> Option<ConnectionError> {
    let _ = timeout(Duration::from_millis(500), conn.closed()).await;
    conn.close_reason()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Decision { Control, ViewOnly, Reject }

/// `asks`: karsidaki surum kontrolu baglandiktan sonra isteyebiliyor.
pub struct Pending { pub by_code: bool, pub asks: bool, pub since: Instant, pub name: String, pub id: EndpointId, pub reply: Option<oneshot::Sender<Decision>> }

/// (kimden, yazi, geldigi an); kimden bos ise bildirim.
pub type Said = (String, String, crate::history::At);

/// Bir sohbetin son satirlari.
#[derive(Clone, Default)]
pub struct Talk {
    pub lines: Arc<Vec<Said>>,
    /// Bugune kadar gelen satir sayisi.
    pub total: usize,
}

impl Talk {
    pub fn push(&mut self, from: String, text: String) {
        let c = Arc::make_mut(&mut self.lines);
        c.push((from, text, crate::history::At::now()));
        if c.len() > crate::room::MAX_LINES {
            c.remove(0);
        }
        self.total += 1;
    }
}

/// Art arda en fazla 5, sonra saniyede 1 satir.
pub struct Pace(f32, Instant, f32);
impl Pace {
    pub fn new() -> Self {
        Self(5.0, Instant::now(), 1.0)
    }
    /// Isaret hareketleri: saniyede en fazla 150.
    /// Konusma: saniyede 50 paket, en fazla 60.
    pub fn voice() -> Self {
        Self(5.0, Instant::now(), 60.0)
    }
    /// Kamera: saniyede 15 kare.
    pub fn cam() -> Self {
        Self(5.0, Instant::now(), 22.0)
    }
    /// Odadan gelen tepkiler: kalabalikta bile saniyede 20 yeter.
    pub fn moods() -> Self {
        Self(5.0, Instant::now(), 20.0)
    }
    pub fn quick() -> Self {
        Self(5.0, Instant::now(), 150.0)
    }
    pub fn ok(&mut self) -> bool {
        self.0 = (self.0 + self.1.elapsed().as_secs_f32() * self.2).min(5.0 * self.2.sqrt());
        self.1 = Instant::now();
        let ok = self.0 >= 1.0;
        self.0 -= f32::from(ok);
        ok
    }
}

/// Isaretin rengi ve sahibi icin kisa numara.
pub fn who_no(id: &EndpointId) -> u64 {
    id.as_bytes()[..8].iter().fold(0, |a, b| a << 8 | *b as u64)
}

/// Oturum nasil biterse bitsin gecmise yazilir.
struct Ended<'a> { sh: &'a Shared, who: String, id: String, what: &'static str, used: Arc<AtomicBool>, since: Instant }
impl Drop for Ended<'_> {
    fn drop(&mut self) {
        let used = if self.used.load(SeqCst) { " · fare ya da klavyeyi kullandı" } else { "" };
        self.sh.note(&self.who, &self.id, format!("{} · {}{used}", self.what, crate::history::lasted(self.since.elapsed())));
    }
}

pub struct HostSession {
    pub talk: Arc<Mutex<Talk>>,
    pub say: mpsc::UnboundedSender<(bool, String)>,
    pub name: String,
    pub id: EndpointId,
    pub conn: Connection,
    pub control: Arc<AtomicBool>,
    hold: Arc<Hold>,
    pub share_clip: Arc<AtomicBool>,
    pub sound: Arc<AtomicBool>,
    /// Ekranimi kaydedebilir. Kisiye "hep izin ver" denmediyse kapali baslar.
    pub record: Arc<AtomicBool>,
    pub ask: Arc<Ask>,
    /// Fare ve klavye istegi.
    pub ask_control: Arc<Ask>,
    /// Bilerek kesildi: yeniden baglanma hakki yok.
    pub ended: Arc<AtomicBool>,
    /// Dosya alisverisi.
    pub desk: Arc<Desk>,
    #[cfg(test)]
    pub clip: Arc<Clip>,
}

/// Izleyenin kayit ya da kontrol istegi. Bekleme ve cevap tek kilit altinda: suresi dolmus ya da
/// geri cekilmis istege sonradan izin verilemez.
#[derive(Default)]
pub struct Ask(Mutex<(Option<Instant>, Option<bool>)>);

/// Yanitlanmayan kayit ve kontrol istegi bu kadar bekler.
pub const ASK_FOR: Duration = Duration::from_secs(60);

impl Ask {
    fn st(&self) -> MutexGuard<'_, (Option<Instant>, Option<bool>)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn pending(&self) -> Option<Instant> {
        self.st().0
    }
    /// Bekleyen istegi bitirir. false: bekleyen yoktu, cevap gecersiz.
    fn finish(&self, yes: bool) -> bool {
        let mut s = self.st();
        // Suresi gecmis istege "evet" denemez.
        let Some(t) = s.0.take() else { return false };
        let late = t.elapsed() > ASK_FOR;
        s.1 = Some(yes && !late);
        !(yes && late)
    }
    /// Sormadan cevapla.
    fn reply(&self, yes: bool) {
        self.st().1 = Some(yes);
    }
    /// Gelen istek. `have`: izin zaten var, `never`: bu kisiye kapali. true: ev sahibine sorulacak.
    /// Ust uste istenirse ev sahibi rahatsiz edilmez, sessizce geri cevrilir.
    fn asked(&self, have: bool, never: bool, last: &mut Option<Instant>) -> bool {
        if have {
            self.reply(true);
        } else if never || last.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            self.reply(false);
        } else if self.pending().is_none() {
            *last = Some(Instant::now());
            self.st().0 = *last;
            return true;
        }
        false
    }
    /// Yanitlanmayan istek kendiliginden duser. true: simdi dustu.
    fn expire(&self) -> bool {
        self.pending().is_some_and(|t| t.elapsed() > ASK_FOR) && self.finish(false)
    }
}

/// Kayit ya da kontrol izni istedim: bekliyor ya da hayir denildi.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Asked { #[default] No, Waiting, Refused(Instant) }

/// Uygulanmayi bekleyen fare ve tuslar. Izin kapatilinca sirada ne varsa gecersizdir, hemen yeniden acilsa bile.
#[derive(Default)]
pub struct Hold {
    /// Izin her kapatildiginda artar; girdi, alindigi andaki sayiyla siraya girer.
    era: AtomicUsize,
    /// Sirada bekleyen "hepsini birak" sayisi: varken beklemeden ilerlenir.
    hurry: AtomicUsize,
    bell: tokio::sync::Notify,
}

impl HostSession {
    /// Kontrol izni yalnizca buradan kapatilir.
    pub fn set_control(&self, on: bool) {
        self.control.store(on, SeqCst);
        if !on {
            self.hold.era.fetch_add(1, SeqCst);
            self.hold.bell.notify_one();
        }
    }
    /// Kayit istegine cevap.
    pub fn answer(&self, yes: bool) {
        if self.ask.finish(yes) && yes {
            self.record.store(true, SeqCst);
        }
    }
    /// Fare ve klavye istegine cevap.
    pub fn answer_control(&self, yes: bool) {
        if self.ask_control.finish(yes) && yes {
            self.control.store(true, SeqCst);
        }
    }
    pub fn cut(&self) {
        cut(&self.conn, &self.control, &self.ended);
    }
}

fn cut(conn: &Connection, control: &AtomicBool, ended: &AtomicBool) {
    ended.store(true, SeqCst);
    control.store(false, SeqCst);
    conn.close(0u8.into(), b"kesildi");
}

/// Kopan oturumun geri donus hakki; kimlige bagli ve tek kullanimlik.
/// `name`: telefon arka plandayken koptuysa kim oldugu; ana ekranda gorunur, beklemek istemeyen vazgecer.
pub struct Ticket { id: EndpointId, grant: Grant, pub until: Instant, pub name: Option<String> }

#[cfg(feature = "onizleme")]
impl Ticket {
    pub fn sample(name: String) -> Self {
        Self { id: SecretKey::generate().public(), grant: Grant { control: false, clip: false, sound: false, record: false }, until: Instant::now() + Duration::from_secs(272), name: Some(name) }
    }
}

#[derive(Debug, PartialEq)]
enum Admit {
    Ask,
    /// Otomatik kabul ya da sifre.
    Enter(Grant),
    /// Kopan baglantisi gercekten bekleniyordu. Karsinin "yeniden baglaniyorum" demesi yetmez.
    Back(Grant),
}

pub struct ViewSession {
    pub name: String,
    pub conn: Connection,
    pub tx: mpsc::UnboundedSender<ToHost>,
    pub control: bool,
    /// Karsi taraf sesini duymama izin veriyor.
    pub sound: bool,
    /// Karsi taraf ekranini kaydetmeme izin veriyor.
    pub record: bool,
    pub asked: Asked,
    /// Fare ve klavye istegim.
    pub want: Asked,
    /// Karsinin bildigi yeni mesajlar (bkz. proto::CAP_ASK).
    pub caps: u8,
    pub clip_on: bool,
    pub monitors: u8,
    pub cursor: Option<(u16, u16)>,
    pub clip: Arc<Clip>,
    pub blocked: u8,
    pub load: Cost,
    pub talk: Talk,
    /// Odadaysak iceridekiler.
    pub room: Option<RoomView>,
    /// Odadaki sesli konusma; oda sahibinin surumu bilmiyorsa yoktur.
    pub voice: Option<Arc<Voice>>,
    /// Odadaki kameralar.
    pub cam: Option<Arc<Camera>>,
    /// Dosya alisverisi; odada yoktur.
    pub desk: Option<Arc<Desk>>,
}

/// Izleyenin gozunden oda.
#[derive(Clone, Default)]
pub struct RoomView {
    pub names: Vec<String>,
    pub left: u16,
    /// Oda sahibi ekranini gizledi.
    pub hidden: bool,
    /// Oda sahibi yerine ekranini gosteren.
    pub by: Option<String>,
    /// Gostermek icin sectigim ekran; bu bos ise izin gelse de ekranim acilmaz.
    pub wish: Option<crate::room::Wish>,
    pub present: Option<Arc<crate::room::Present>>,
    /// Istegin sonucu, kisa sure gosterilir.
    pub told: Option<(&'static str, Instant)>,
    /// Yalnizca bu nesilden kare gosterilir.
    pub epoch: u8,
    /// Sesli konusmada ben ve herkes: (sayi, ad, MIC_* bitleri).
    pub you: u8,
    pub voices: Vec<(u8, String, u8)>,
    pub moods: Vec<crate::room::Mood>,
    /// Gonderip henuz geri gelmemis tepkilerim: yalnizca bunlar, yalnizca ayni turde "Sen" diye gorunur.
    pub sent: Vec<(u8, Instant)>,
}

#[derive(Default)]
pub struct State {
    pub id: Option<EndpointId>,
    pub online: bool,
    pub error: Option<String>,
    pub my_name: String,
    pub code: String,
    pub code_ready: bool,
    /// Daha once onayla baglanilmis kimlikler: numara sorulmaz, onay yine sorulur.
    pub known: HashMap<String, Known>,
    pub ticket: Option<Ticket>,
    /// Bu PC'de acikca acildiysa onaysiz baglanma sifresi.
    pub unattended: Option<String>,
    /// Baglanti suresince UAC penceresi normal masaustunde ciksin (bkz. uac.rs).
    pub show_prompts: bool,
    /// Genel sifre icin yanlis denemeler; kisiye ozel sifrelerinki ayri tutulur ki biri digerini kilitlemesin.
    pub guess: Guess,
    pub own_guess: HashMap<String, Guess>,
    pub bad: u32,
    pub host_busy: bool,
    /// Guncelleme yerine konuyor: yeni baglanti alinmaz.
    pub closing: bool,
    pub room: Option<Arc<crate::room::Room>>,
    pub room_note: Option<String>,
    pub pending: Option<Pending>,
    pub host: Option<HostSession>,
    pub connecting: Option<AbortHandle>,
    pub view: Option<ViewSession>,
    pub view_msg: Option<String>,
    /// Numarayla bulunan kisi dogru mu? Cevaptan once sifre gonderilmez.
    pub who: Option<Who>,
    /// Basarili baglanti: arayuz kisilere ekler (isim, kimlik, kullanilan sifre).
    pub connected_to: Option<(String, String, Option<String>)>,
}

pub struct Who { pub id: EndpointId, pub name: Option<String>, pub room: bool, pub since: Instant, pub reply: Option<oneshot::Sender<bool>> }

pub struct Frame { pub mon: u8, pub img: Arc<eframe::egui::ColorImage> }

#[derive(Default)]
pub struct Shared {
    st: Mutex<State>,
    known_gate: Mutex<()>,
    code_changed: tokio::sync::Notify,
    pub frame: Mutex<Option<Frame>>,
    pub frames: AtomicUsize,
    pub bytes: AtomicUsize,
    pub sounds: AtomicUsize,
    /// Bu PC'de ses acik mi (kapaliyken gelen paket calinmaz).
    pub hear: AtomicBool,
    /// Bir kareyi cozup ekrana hazirlama suresi, ms.
    pub dec_ms: AtomicU32,
    /// Bana gosterilenlerin resimli rehberi (bkz. guide.rs).
    pub guide: crate::guide::Guide,
    /// Son 1 dakika: kendi ekranim ve (izin verdiyse) izledigim arkadasin ekrani (bkz. rec.rs).
    pub rec: Arc<crate::rec::Reel>,
    pub reel: crate::rec::Reel,
    /// Kaydedilebilecek karelerin nesli. Odada yalnizca oda sahibinin su anki yayini, birebirde hepsi.
    pub reel_era: AtomicU32,
    /// Izledigim goruntunun ustundeki isaretler (bkz. point.rs).
    pub marks: Mutex<crate::point::Board>,
    pub log: Arc<std::sync::OnceLock<crate::history::Log>>,
    /// Hangi arkadaslarim cevrimici (bkz. near.rs).
    pub near: crate::near::Near,
    pub pasted: crate::clip::Pasted,
    /// Inen dosyalar ve uyarilari; baglanti bitse de kullanici gorur.
    pub files: Arc<Mutex<Vec<crate::bulk::Told>>>,
    /// Sekmelerin bagli oldugu bilgisayarlar: ayni kisi iki sekmede acilirsa baglantilar birbirini koparir.
    peers: Arc<Mutex<Vec<EndpointId>>>,
    /// Acik ya da kurulmakta olan izleme baglantilari, butun sekmelerde.
    watching: Arc<AtomicUsize>,
    /// Bu sekme arkada: cizilmez, tus ve pano almaz.
    pub behind: AtomicBool,
    /// Sekme her one gelip gittiginde artar: arada baslayan is sonuclaninca hala gecerli mi?
    pub era: AtomicU32,
    /// Sekme kapatildi: tam o anda kopan baglanti gorunmeden yeniden kurulmasin.
    pub over: AtomicBool,
    /// Tuslarim en son ne zaman bu ekrana gidiyordu.
    pub used: Mutex<Option<Instant>>,
    /// Sonraki oturum icin hazir dogrudan uc nokta (bkz. fast.rs).
    pub spare: Mutex<Option<crate::fast::Fast>>,
    #[cfg(test)]
    pub relay_only: AtomicBool,
    pub ctx: std::sync::OnceLock<eframe::egui::Context>,
    #[cfg(test)]
    pub auto: Mutex<Option<Decision>>,
}

/// Yasadigi surece bir izleme baglantisi var sayilir.
pub struct Watching(Arc<AtomicUsize>);
impl Drop for Watching {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

struct Peer(Arc<Mutex<Vec<EndpointId>>>, EndpointId);
impl Peer {
    /// None: baska bir sekmede zaten acik.
    fn hold(all: &Arc<Mutex<Vec<EndpointId>>>, id: EndpointId) -> Option<Self> {
        let mut a = all.lock().unwrap_or_else(|e| e.into_inner());
        (!a.contains(&id)).then(|| {
            a.push(id);
            Self(all.clone(), id)
        })
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|i| *i != self.1);
    }
}

impl Shared {
    /// Yeni sekme: gecmis, inen dosyalar, pano ve kendi kaydim ortaktir; baglantiya ait her sey ayridir.
    pub fn tab(&self) -> Arc<Shared> {
        Arc::new(Shared {
            log: self.log.clone(), files: self.files.clone(), pasted: self.pasted.clone(), rec: self.rec.clone(), ctx: self.ctx.clone(),
            peers: self.peers.clone(), watching: self.watching.clone(),
            #[cfg(test)]
            relay_only: AtomicBool::new(self.relays()),
            ..Default::default()
        })
    }
    pub fn watch(&self) -> Watching {
        self.watching.fetch_add(1, SeqCst);
        Watching(self.watching.clone())
    }
    /// Herhangi bir sekmede birine bagli miyim (ya da baglaniyor muyum)?
    pub fn watches(&self) -> usize {
        self.watching.load(SeqCst)
    }
    pub fn set_front(&self, on: bool) {
        self.era.fetch_add(1, SeqCst);
        self.behind.store(!on, SeqCst);
    }
    pub fn front(&self) -> bool {
        !self.behind.load(SeqCst)
    }
    /// Karsidan gelen metin yalnizca o ekranla ugrasirken ya da hemen ardindan panoya yazilir:
    /// arkadaki sekme panomu degistiremez.
    pub fn clip_wanted(&self) -> bool {
        self.front() && (cfg!(test) || self.used.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < Duration::from_secs(4)))
    }
    /// Baglanti gecmisine yazar.
    pub fn note(&self, who: &str, id: &str, what: String) {
        if let Some(l) = self.log.get() {
            l.add(who, id, what);
        }
    }
    /// Izledigim arkadasin goruntusunu biriktirmeye baslar. Izin kilit altinda yeniden bakilir:
    /// tam o anda geri alinmis olabilir.
    pub fn reel_start(&self) {
        let s = self.lock();
        if let Some(v) = s.view.as_ref().filter(|v| v.record) {
            self.reel.listen(v.conn.stable_id(), true);
        }
    }
    pub fn relays(&self) -> bool {
        #[cfg(test)]
        return self.relay_only.load(SeqCst);
        #[cfg(not(test))]
        false
    }
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn renew_code(&self) {
        let mut s = self.lock();
        (s.code, s.code_ready, s.bad, s.ticket) = (code::new_code(), false, 0, None);
        // Eski numarayla gelen ve onay bekleyen istek de gecersiz.
        if s.pending.as_ref().is_some_and(|p| p.by_code) {
            s.pending = None;
        }
        self.code_changed.notify_one();
    }
    /// Kisi listesi ya da yetkiler degisti. Kisma, suren baglantida da hemen gecerli olur;
    /// artirma sonraki baglantiyi bekler.
    pub fn set_known(&self, new: HashMap<String, Known>) {
        // Iki degisiklik odaya ters sirada uygulanmasin.
        let _order = self.known_gate.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.lock();
        let old = std::mem::replace(&mut s.known, new);
        // Sifresi degisenin yanlis denemeleri unutulur.
        let State { known, own_guess, .. } = &mut *s;
        own_guess.retain(|id, _| known.get(id).is_some_and(|k| k.pass.is_some() && old.get(id).is_some_and(|o| o.pass == k.pass)));
        // None: silindi ya da engellendi. Some: kisilan izinler (false = artik yok).
        let change = |id: &EndpointId| {
            let id = id.to_z32();
            let (o, n) = (old.get(&id), s.known.get(&id));
            let cutoff = (o.is_some() && n.is_none()) || n.is_some_and(|n| n.perm.mode == Mode::Block);
            let (o, n) = (o.map(|k| k.perm).unwrap_or_default(), n.map(|k| k.perm).unwrap_or_default());
            (!cutoff).then_some(Perm { mode: Mode::Ask, control: n.control || !o.control, clip: n.clip || !o.clip, sound: n.sound || !o.sound, record: if n.record < o.record { Rec::Never } else { Rec::Allow } })
        };
        if let Some(h) = &s.host {
            match change(&h.id) {
                None => h.cut(),
                Some(p) => {
                    h.control.fetch_and(p.control, SeqCst);
                    h.share_clip.fetch_and(p.clip, SeqCst);
                    h.sound.fetch_and(p.sound, SeqCst);
                    h.record.fetch_and(p.record != Rec::Never, SeqCst);
                    if !p.control {
                        h.ask_control.finish(false);
                    }
                    if p.record == Rec::Never {
                        h.ask.finish(false); // bekleyen pencereden eski yetkiyle izin verilemesin
                    }
                }
            }
        }
        let gone = s.pending.as_ref().is_some_and(|p| change(&p.id).is_none());
        let ticket = s.ticket.as_ref().and_then(|t| change(&t.id).map(|p| Ticket { id: t.id, grant: t.grant.cap(p), until: t.until, name: t.name.clone() }));
        if gone {
            s.pending = None;
        }
        s.ticket = ticket;
        let room = s.room.clone();
        let now: HashMap<String, Perm> = s.known.iter().map(|(id, k)| (id.clone(), k.perm)).collect();
        drop(s);
        if let Some(r) = room {
            r.set_perms(&old.into_iter().map(|(id, k)| (id, k.perm)).collect(), &now);
        }
    }
    pub fn repaint(&self) {
        if let Some(c) = self.ctx.get() {
            c.request_repaint();
        }
    }
    /// Yeni kare icin tek cizim: `repaint` her cagriyi iki kez cizdirir.
    pub fn show(&self) {
        if let Some(c) = self.ctx.get() {
            c.request_repaint_after(Duration::from_nanos(1));
        }
    }
    /// Karsidan gelen kucuk haberler (fare yeri, sure, ses): art arda gelenler ve sonraki kare birlikte cizilir.
    pub fn soon(&self) {
        if let Some(c) = self.ctx.get() {
            c.request_repaint_after(Duration::from_millis(6));
        }
    }
    /// Gorev cubugu simgesi yanip soner; pencere one gecmez, oyun kuculmez.
    pub fn nudge(&self) {
        crate::tray::surface(true);
        use eframe::egui::{UserAttentionType, ViewportCommand as V};
        if let Some(c) = self.ctx.get() {
            c.send_viewport_cmd(V::RequestUserAttention(UserAttentionType::Critical));
            c.request_repaint();
        }
    }

    fn attention(&self) {
        crate::tray::surface(false);
        use eframe::egui::{UserAttentionType, ViewportCommand as V};
        if let Some(c) = self.ctx.get() {
            c.send_viewport_cmd(V::Minimized(false));
            c.send_viewport_cmd(V::RequestUserAttention(UserAttentionType::Critical));
            c.request_repaint();
        }
    }
}

pub async fn bind(key: SecretKey) -> Result<Endpoint> {
    let ep = crate::fast::door(key, ALPN).await?;
    ep.set_alpns(vec![ALPN.to_vec(), crate::near::ALPN.to_vec()]);
    Ok(ep)
}

pub fn builder(key: SecretKey) -> iroh::endpoint::Builder {
    // Kopma 10 saniyede anlasilsin ki yeniden baglanma gecikmesin.
    let t = QuicTransportConfig::builder()
        .max_idle_timeout(Duration::from_secs(10).try_into().ok())
        .keep_alive_interval(Duration::from_secs(3))
        .default_path_max_idle_timeout(Duration::from_secs(9))
        .default_path_keep_alive_interval(Duration::from_secs(3))
        .build();
    crate::safe::base().secret_key(key).alpns(vec![ALPN.to_vec()]).transport_config(t)
}

/// Bu PC'yi baglantilara acar; uc nokta kapanana kadar calisir.
pub async fn serve(sh: Arc<Shared>, ep: Endpoint) {
    // Yan gorevler bununla birlikte biter.
    let mut side = tokio::task::JoinSet::new();
    sh.lock().id = Some(ep.id());
    sh.repaint();
    {
        let (sh, ep) = (sh.clone(), ep.clone());
        side.spawn(async move {
            ep.online().await;
            sh.lock().online = true;
            sh.repaint();
            crate::fast::Fast::refill(&sh);
        });
    }
    {
        let (sh, me) = (sh.clone(), ep.id());
        side.spawn(async move {
            loop {
                let code = sh.lock().code.clone();
                if code::taken(&code, me).await {
                    let mut s = sh.lock();
                    if s.code == code {
                        s.code = code::new_code();
                    }
                    continue;
                }
                let ready = || {
                    let mut s = sh.lock();
                    s.code_ready = s.code == code;
                    drop(s);
                    sh.repaint();
                };
                tokio::select! {
                    _ = sh.code_changed.notified() => {}
                    // Ag hatasi: biraz bekleyip yeniden dene.
                    _ = async { let _ = code::publish(code.clone(), me, false, || sh.lock().my_name.clone(), ready).await; sh.lock().code_ready = false; sh.repaint(); tokio::time::sleep(Duration::from_secs(5)).await } => {}
                }
            }
        });
    }
    side.spawn(crate::near::watch(sh.clone(), ep.clone(), || crate::tray::showing() && crate::LISTED.load(SeqCst)));
    let (slots, lobby) = (Arc::new(tokio::sync::Semaphore::new(32)), crate::safe::Lobby::default());
    while let Some(inc) = ep.accept().await {
        // Baglanti yagmuru programi sisirmesin.
        let Ok(slot) = slots.clone().try_acquire_owned() else { inc.refuse(); continue };
        let (sh, lobby) = (sh.clone(), lobby.clone());
        tokio::spawn(async move {
            let _slot = slot;
            if let Ok(Ok(conn)) = timeout(Duration::from_secs(10), async { inc.await }).await {
                if conn.alpn() == crate::near::ALPN {
                    return crate::near::answer(&sh, &conn).await;
                }
                let seat = lobby.sit(&conn);
                let _ = host(&sh, &conn, seat).await;
                conn.close(0u8.into(), b"bitti");
            }
            sh.repaint();
        });
    }
}

struct BusyGuard<'a>(&'a Shared);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.host_busy = false;
        s.host = None;
        s.pending = None;
    }
}

pub async fn reject(tx: &mut iroh::endpoint::SendStream, conn: &Connection, why: &str) -> Result<()> {
    send(tx, &ToViewer::Rejected(why.into())).await?;
    let _ = tx.finish();
    // Mesaj ulassin diye karsi tarafin kapatmasini kisa sure bekle.
    let _ = timeout(Duration::from_secs(3), conn.closed()).await;
    Ok(())
}

/// `seat`: kabul edilene ya da sorulana kadar tutulan bekleme yeri.
async fn host(sh: &Arc<Shared>, door: &Connection, seat: crate::safe::Seat) -> Result<()> {
    let (mut tx, mut rx) = timeout(Duration::from_secs(10), door.accept_bi()).await??;
    let (ToHost::Hello { name, code, password, resume, fast: theirs }, caps) = timeout(Duration::from_secs(10), recv_caps(&mut rx, MAX_HELLO)).await?? else {
        bail!("beklenmeyen mesaj");
    };
    let (id, zid) = (door.remote_id(), door.remote_id().to_z32());
    if resume {
        // Ayni kisi geri geldi: eski baglanti olu, zaman asimini bekleme.
        let old = sh.lock().host.as_ref().filter(|h| h.id == id).map(|h| h.conn.clone());
        if let Some(o) = old {
            o.close(LOST.into(), b"yeniden");
            for _ in 0..100 {
                if !sh.lock().host_busy {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
    let mut name = clean_name(&name);
    let own_name = name.clone();
    let (saved, verdict, renew, general) = {
        let mut s = sh.lock();
        let saved = s.known.get(&zid).cloned();
        let v = s.admit(id, &code, &password, resume);
        (saved, v, s.bad >= MAX_BAD, s.unattended.clone())
    };
    if renew {
        sh.renew_code();
        sh.repaint();
    }
    // Taninan kisi ismini degistirip baskasi gibi gorunemesin.
    if let Some(k) = &saved && !crate::proto::same_nick(&k.name, &name) {
        name = k.name.clone();
    }
    let admit = match verdict {
        Ok(a) => a,
        Err(why) => {
            if why.starts_with("Şifre yanlış") {
                sh.note(&name, &zid, "Yanlış şifre denedi".into());
            }
            return reject(&mut tx, door, why).await;
        }
    };
    let _busy = BusyGuard(sh);
    drop(seat);
    // Karar beklenirken hazirlanir; kimligi ve adresi ancak onaydan sonra soylenir.
    let fast = { let sh = sh.clone(); tokio::spawn(async move { crate::fast::Fast::take(&sh).await }) };
    let how = match &admit {
        Admit::Ask => "sen onayladın",
        Admit::Back(_) => "yeniden bağlandı",
        Admit::Enter(_) if saved.as_ref().is_some_and(|k| k.perm.mode == Mode::Auto) => "otomatik kabul",
        Admit::Enter(_) if saved.as_ref().is_some_and(|k| k.pass.is_some()) => "özel şifresiyle",
        Admit::Enter(_) => "genel şifreyle",
    };

    // Sormadan girenin gerekcesi (otomatik kabul ya da sifre), oturum acilirken hala gecerli olmali.
    let unasked = matches!(admit, Admit::Enter(_));
    let mut grant = match admit {
        // Sorulmadan giren icin de ses calar ve ustte serit cikar.
        Admit::Enter(g) | Admit::Back(g) => g,
        Admit::Ask => {
            let (reply, answer) = oneshot::channel();
            {
                let mut s = sh.lock();
                s.pending = Some(Pending { by_code: !code.is_empty(), asks: caps & CAP_ASK != 0, since: Instant::now(), name: name.clone(), id, reply: Some(reply) });
                #[cfg(test)]
                if let (Some(d), Some(p)) = (*sh.auto.lock().unwrap(), s.pending.as_mut()) {
                    let _ = p.reply.take().unwrap().send(d);
                }
            }
            sh.attention();
            let _ring = crate::sys::Ring::new();
            let d = tokio::select! {
                r = timeout(Duration::from_secs(APPROVAL_SECS), answer) => r.ok().and_then(|r| r.ok()),
                _ = door.closed() => {
                    sh.note(&name, &zid, "Bağlanmak istedi, vazgeçti".into());
                    return Ok(());
                }
            };
            sh.lock().pending = None;
            sh.repaint();
            let Some(d) = d.filter(|d| *d != Decision::Reject) else {
                sh.note(&name, &zid, if d.is_some() { "Bağlanmak istedi, reddettin" } else { "Bağlanmak istedi, yanıt verilmedi" }.into());
                return reject(&mut tx, door, "Karşı taraf bağlantıyı kabul etmedi.").await;
            };
            let mut g = Grant::of(saved.as_ref().map(|k| k.perm).unwrap_or_default());
            g.control &= d == Decision::Control;
            g
        }
    };

    // Buradan sonrasi yeni, dogrudan hatta: kapi yalnizca ortak sunucudan gecer.
    let fast = fast.await??;
    let (conn, mut tx, mut rx, _) = fast.invite(door, &mut tx, theirs).await?;
    let conn = &conn;
    struct Bye<'a>(&'a Connection);
    impl Drop for Bye<'_> {
        fn drop(&mut self) {
            self.0.close(0u8.into(), b"bitti");
        }
    }
    let _bye = Bye(conn);

    let mons = capture::monitors();
    let my = clean_name(&sh.lock().my_name);
    let ended = Arc::new(AtomicBool::new(false));
    let (talk, (say, mut lines)) = (Arc::new(Mutex::new(Talk::default())), mpsc::unbounded_channel());
    let clip = Arc::new(Clip::new(&sh.pasted));
    let session = {
        // Onay beklerken yetki degismis olabilir; denetim ve kayit ayni kilit altinda.
        let mut s = sh.lock();
        let now = s.known.get(&zid).map(|k| k.perm);
        let moved = unasked && (s.unattended != general || s.known.get(&zid).map(|k| (k.perm.mode, &k.pass)) != saved.as_ref().map(|k| (k.perm.mode, &k.pass)));
        if moved || (saved.is_some() && now.is_none()) || now.is_some_and(|p| p.mode == Mode::Block) {
            None
        } else {
        if now != saved.as_ref().map(|k| k.perm) {
            let now = now.unwrap_or_default();
            grant = grant.cap(now);
            grant.record &= now.record == Rec::Allow;
        }
        let (control, hold) = (Arc::new(AtomicBool::new(grant.control)), Arc::new(Hold::default()));
        let share_clip = Arc::new(AtomicBool::new(grant.clip));
        let (record, ask, ask_control) = (Arc::new(AtomicBool::new(grant.record)), Arc::new(Ask::default()), Arc::new(Ask::default()));
        let sound = Arc::new(AtomicBool::new(grant.sound));
        let clip_ok = {
            let (a, b, end, c) = (control.clone(), share_clip.clone(), ended.clone(), conn.clone());
            move || a.load(SeqCst) && b.load(SeqCst) && !end.load(SeqCst) && c.close_reason().is_none()
        };
        let desk = Desk::new(sh, conn, caps, name.clone(), zid.clone(), clip.clone(), clip_ok.clone());
        s.host = Some(HostSession { desk: desk.clone(), talk: talk.clone(), say: say.clone(), name: name.clone(), id, conn: conn.clone(), control: control.clone(), hold: hold.clone(), share_clip: share_clip.clone(), sound: sound.clone(), record: record.clone(), ask: ask.clone(), ask_control: ask_control.clone(), ended: ended.clone(), #[cfg(test)] clip: clip.clone() });
        Some((control, hold, share_clip, sound, record, ask, ask_control, desk, clip_ok))
        }
    };
    let Some((control, hold, share_clip, sound, record, ask, ask_control, desk, clip_ok)) = session else {
        return reject(&mut tx, conn, "Karşı taraf bağlantını kabul etmiyor.").await;
    };
    sh.repaint();
    // Izleyiciye bildirilen deger: arada degisirse durum dongusu farki gorup gonderir.
    let told = grant.control;
    timeout(STALL, send_caps(&mut tx, &ToViewer::Accepted { name: my.clone(), control: told, sound: grant.sound, clip: grant.control && grant.clip, monitors: mons.len().min(8) as u8 })).await??;
    sh.lock().connected_to = Some((name.clone(), zid.clone(), None));
    sh.note(&name, &zid, format!("Sana bağlandı, {how} · {}", if told { "fare ve klavye izniyle" } else { "sadece izleme" }));
    let used = Arc::new(AtomicBool::new(false));
    let _log = Ended { sh, who: name.clone(), id: zid.clone(), what: "Ayrıldı", used: used.clone(), since: Instant::now() };
    let _remote = crate::guard::Remote::new();
    let _bell = crate::sys::Bell::new();
    let _guide = crate::guide::Off(&sh.guide);
    // Uzaktaki kisinin son islemi: panoya yalnizca onun kopyaladigi sey gonderilir.
    let last_input = Mutex::new(None::<Instant>);
    let said = crate::notice::Said::default();
    #[cfg(not(test))]
    let _notice = {
        let (c, on, end) = (conn.clone(), control.clone(), ended.clone());
        crate::notice::Notice::show(&name, control.clone(), said.clone(), move || cut(&c, &on, &end))
    };
    let prompts = sh.lock().show_prompts;
    let _prompts = if prompts { crate::uac::Visible::start() } else { None };
    let flow = Arc::new(Flow::default());
    flow.relay.store(!link_info(conn).is_some_and(|l| l.0), SeqCst);
    let _stop = StopGuard(flow.clone());
    let (ftx, mut frx) = mpsc::channel::<Video>(1);
    {
        let (flow, conn, ended) = (flow.clone(), conn.clone(), ended.clone());
        std::thread::spawn(move || {
            if let Err(e) = capture_loop(&flow, ftx) {
                ended.store(true, SeqCst);
                eprintln!("yakalama: {e:#}");
                conn.close(1u8.into(), "Ekran görüntüsü alınamadı.".as_bytes());
            }
        });
    }
    // Telefon arka plana gecerken soyledigi son tarih; baglanti daha sonra kopsa da uzamaz.
    let away = Arc::new(Mutex::new(None::<Instant>));
    // Ses yalnizca izin varsa ve izleyen isterse yakalanir.
    let want_sound = Arc::new(AtomicBool::new(false));
    {
        let (flow, conn, a, b) = (flow.clone(), conn.clone(), want_sound.clone(), sound.clone());
        // Bu kisinin sesi burada calarken ona geri gonderme: yanki olur.
        let on = move || a.load(SeqCst) && b.load(SeqCst) && (cfg!(test) || !audio::playing(id));
        // Paket kaybolabilir ya da sigmayabilir; ses icin onemli degil.
        let out = move |p: Vec<u8>| { let _ = conn.send_datagram(p.into()); conn.close_reason().is_none() };
        #[cfg(not(test))]
        std::thread::spawn(move || audio::capture(&flow.stop, on, out));
        #[cfg(test)]
        std::thread::spawn(move || {
            use opusic_c::{Application, Channels, Encoder, SampleRate};
            let (mut enc, mut n, mut last) = (Encoder::new(Channels::Stereo, SampleRate::Hz48000, Application::Audio).unwrap(), 0u32, None::<Instant>);
            while !flow.stop.load(SeqCst) {
                if on() {
                    let pcm: Vec<u16> = (0..960).flat_map(|i| { let v = (((n * 960 + i) as f32 * 0.0576).sin() * 9000.0) as i16 as u16; [v, v] }).collect();
                    let mut b = vec![0u8; audio::MAX_PACKET];
                    let k = enc.encode_to_slice(&pcm, &mut b[4..]).unwrap();
                    b.truncate(4 + k);
                    b[..4].copy_from_slice(&n.to_le_bytes());
                    n += 1;
                    last = Some(Instant::now());
                    out(b);
                }
                tests::SILENCE.fetch_max(last.map_or(0, |t| t.elapsed().as_millis() as u32), SeqCst);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }
    let video = async {
        let mut v = timeout(STALL, conn.open_uni()).await??;
        v.set_priority(-1)?;
        while let Some((mon, seq, data)) = frx.recv().await {
            flow.sending(seq);
            timeout(STALL, send_frame(&mut v, mon, seq, &data)).await??;
        }
        Ok::<_, anyhow::Error>(())
    };
    let status = async {
        let (mut c, mut cur, mut blocked, mut turn, mut load, mut snd) = (told, None, 0u8, 0u32, Cost::default(), grant.sound);
        let (mut rec, mut clip_on, mut screens) = (false, grant.control && grant.clip, mons.len().clamp(1, 8) as u8);
        loop {
            tokio::time::sleep(Duration::from_millis(33)).await;
            if let Some((direct, _)) = link_info(conn) {
                flow.relay.store(!direct, SeqCst);
            }
            if overslept(&away) {
                ended.store(true, SeqCst); // geri donusu beklenmez
                conn.close(0u8.into(), b"bitti");
                return Ok(());
            }
            let now = control.load(SeqCst);
            if now != c {
                c = now;
                ask_control.finish(c);
                sh.note(&name, &zid, if c { "Fare ve klavyeni kullanabiliyor" } else { "Fare ve klavye izni bitti" }.into());
                send(&mut tx, &ToViewer::Control(c)).await?;
            }
            if ask_control.expire() {
                sh.repaint();
            }
            let reply = ask_control.st().1.take();
            match reply {
                Some(false) if !c => send(&mut tx, &ToViewer::ControlNo).await?,
                Some(true) if c => send(&mut tx, &ToViewer::Control(true)).await?,
                _ => {}
            }
            let p = capture::monitors().get(flow.monitor.load(SeqCst) as usize).and_then(capture::cursor_in);
            if p != cur && !flow.away() {
                cur = p;
                send(&mut tx, &ToViewer::Cursor(p)).await?;
            }
            while let Ok((mine, text)) = lines.try_recv() {
                talk.lock().unwrap_or_else(|e| e.into_inner()).push(if mine { my.clone() } else { name.clone() }, text.clone());
                send(&mut tx, &ToViewer::Chat { from: if mine { my.clone() } else { own_name.clone() }, text }).await?;
                sh.repaint();
            }
            turn += 1;
            if turn % 10 == 0 {
                let b = match crate::sys::block_state() {
                    0 if control.load(SeqCst) && crate::sys::own_front() => 3,
                    b => b,
                };
                if b != blocked {
                    blocked = b;
                    send(&mut tx, &ToViewer::Blocked(b)).await?;
                }
            }
            let k = control.load(SeqCst) && share_clip.load(SeqCst);
            if k != clip_on {
                clip_on = k;
                send(&mut tx, &ToViewer::ClipOn(k)).await?;
            }
            let now = capture::monitors().len().clamp(1, 8) as u8;
            if turn % 10 == 0 && now != screens {
                screens = now;
                send(&mut tx, &ToViewer::Monitors(now)).await?;
            }
            let k = record.load(SeqCst);
            if k != rec {
                rec = k;
                ask.finish(k);
                sh.note(&name, &zid, if k { "Ekranını kaydedebiliyor" } else { "Kayıt izni bitti" }.into());
                send(&mut tx, &ToViewer::Record(k)).await?;
            }
            if ask.expire() {
                sh.repaint();
            }
            let reply = ask.st().1.take();
            match reply {
                Some(false) if !rec => send(&mut tx, &ToViewer::RecordNo).await?,
                // Izin zaten vardi ya da simdi verildi; ikinci kez soylemek zararsiz.
                Some(true) if rec => send(&mut tx, &ToViewer::Record(true)).await?,
                _ => {}
            }
            let s = sound.load(SeqCst);
            if s != snd {
                snd = s;
                sh.note(&name, &zid, if s { "Bilgisayar sesini duyabiliyor" } else { "Ses izni bitti" }.into());
                send(&mut tx, &ToViewer::Sound(s)).await?;
            }
            if turn % 30 == 0 && flow.cost() != load {
                load = flow.cost();
                send(&mut tx, &ToViewer::Load(load)).await?;
            }
            let recent = last_input.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
            let (c2, ok) = (clip.clone(), clip_ok.clone());
            let d = desk.clone();
            let m = tokio::task::spawn_blocking(move || {
                if !c2.touched() || !ok() {
                    return None;
                }
                d.newer();
                Some(match recent.then(|| c2.news(d.able)).flatten() {
                    Some(News::Text(t)) => ToViewer::Clip(t),
                    Some(News::Pic(p)) => { tokio::spawn(d.show(p)); ToViewer::ClipNewer }
                    _ => ToViewer::ClipNewer,
                })
            }).await?;
            if let Some(m) = m && clip_ok() {
                timeout(STALL, send(&mut tx, &m)).await??;
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Okuma ayri gorevde: select yarim kalmis bir mesaji yutmasin.
    let (mtx, mut mrx) = mpsc::channel::<ToHost>(256);
    let reader = async move {
        loop {
            let m = recv::<ToHost>(&mut rx).await?;
            if mtx.send(m).await.is_err() {
                return Ok::<_, anyhow::Error>(());
            }
        }
    };
    let (htx, mut hrx) = mpsc::channel::<(usize, Option<isize>, ToHost)>(256);
    let hands = async {
        let mut inj = Injector::default();
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        let (mut last, mut pasted) = (hold.era.load(SeqCst), None::<Instant>);
        loop {
            let m: Option<(usize, Option<isize>, ToHost)> = tokio::select! {
                m = hrx.recv() => Some(m.ok_or_else(|| anyhow!("bitti"))?),
                _ = hold.bell.notified() => None,
                _ = tick.tick() => None,
            };
            // Izin kaldirilinca basili tus kalmasin; kapatilip hemen acilsa da.
            if std::mem::replace(&mut last, hold.era.load(SeqCst)) != last || !control.load(SeqCst) {
                inj.release_all();
            }
            let Some((era, aim, m)) = m else {
                crate::input::retry();
                continue;
            };
            let stale = || !control.load(SeqCst) || hold.era.load(SeqCst) != era;
            let text = matches!(m, ToHost::Text(_));
            let list = match m {
                // Ekran ve izin durumuna bakilmaz.
                ToHost::ReleaseAll => {
                    hold.hurry.fetch_sub(1, SeqCst);
                    inj.release_all();
                    continue;
                }
                // Siradaki Ctrl+V'den once panoda olur, onceki Ctrl+V'den sonra degisir.
                ToHost::Clip(t) => {
                    // Programlar yapistirmayi biraz sonra yapar: onceki Ctrl+V eski metni alabilsin.
                    if let Some(t) = pasted.take() {
                        tokio::time::sleep(Duration::from_millis(150).saturating_sub(t.elapsed())).await;
                    }
                    let (c, ok) = (clip.clone(), clip_ok.clone());
                    let mut job = tokio::task::spawn_blocking(move || c.receive(t, ok));
                    loop {
                        tokio::select! {
                            r = &mut job => { let _ = r?; break }
                            _ = hold.bell.notified() => if stale() { inj.release_all() }, // pano mesgulken de tus basili kalmasin
                        }
                    }
                    continue;
                }
                _ if stale() => continue,
                ToHost::Text(t) => crate::input::typed(&t),
                m => vec![m],
            };
            let mut next = Instant::now();
            for m in list {
                let press = matches!(m, ToHost::Key { down: true, .. });
                // Sira uzadiysa ya da "hepsini birak" bekliyorsa oyalanilmaz.
                loop {
                    let wait = inj.early(&m).max(if text && press { next.saturating_duration_since(Instant::now()) } else { Duration::ZERO });
                    if wait.is_zero() || stale() || hold.hurry.load(SeqCst) > 0 || hrx.len() > 128 {
                        break;
                    }
                    tokio::select! { _ = tokio::time::sleep(wait) => {} _ = hold.bell.notified() => {} }
                }
                if press {
                    next = Instant::now() + crate::input::STEP;
                }
                // Yazarken izin kapandi ya da baska pencereye gecildi: kalani yazilmaz (sifre sohbete gitmesin).
                if stale() || aim.is_some_and(|a| matches!(m, ToHost::Key { down: true, .. } | ToHost::Text(_)) && !crate::input::still(a)) {
                    inj.release_all();
                    break;
                }
                if matches!(m, ToHost::Button { .. } | ToHost::Key { .. } | ToHost::Wheel { .. } | ToHost::Text(_)) {
                    used.store(true, SeqCst);
                }
                // Kopyalama olabilecek islemler: tiklama, PrintScreen ya da Ctrl+C / Ctrl+X / Ctrl+Insert.
                if matches!(m, ToHost::Button { .. } | ToHost::Key { vk: 0x2C, .. }) || matches!(m, ToHost::Key { vk: 0x43 | 0x58 | 0x2D, .. } if inj.ctrl()) {
                    *last_input.lock().unwrap() = Some(Instant::now());
                }
                if matches!(m, ToHost::Key { vk: 0x56, down: true, .. } if inj.ctrl()) || matches!(m, ToHost::Key { vk: 0x2D, down: true, .. }) {
                    pasted = Some(Instant::now());
                }
                match capture::monitors().get(flow.monitor.load(SeqCst) as usize) {
                    Some(mon) => inj.apply(&m, mon),
                    None => inj.release_all(), // gosterilen monitor cikarildi
                }
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let input = async {
        let mut pace = Pace::new();
        let (mut marks, mut quick, mut line, mut last_ask, mut last_want) = (None, Pace::quick(), vec![], None, None);
        loop {
            let m = mrx.recv().await.ok_or_else(|| anyhow!("bitti"))?;
            match m {
                ToHost::Ack(n) => flow.ack(n),
                ToHost::Refresh => flow.refresh.store(true, SeqCst),
                ToHost::Sound(b) => want_sound.store(b, SeqCst),
                ToHost::Away(n) => nap(&away, &flow, n),
                ToHost::Pause(on) => if flow.set_away(on) { flow.refresh.store(true, SeqCst) },
                ToHost::Quality(q) => flow.quality.store(q.min(WATCH), SeqCst),
                ToHost::Monitor(i) if (i as usize) < capture::monitors().len() => flow.monitor.store(i, SeqCst),
                ToHost::AskRecord => {
                    // Yetki ve istek ayni kilit altinda: bu arada kapatilan izin icin pencere acilamaz.
                    let new = { let s = sh.lock(); let never = s.known.get(&zid).is_some_and(|k| k.perm.record == Rec::Never); ask.asked(record.load(SeqCst), never, &mut last_ask) };
                    if new {
                        *said.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{name} kayıt izni istiyor"));
                        crate::sys::play(crate::sys::Tone::Ask);
                        sh.nudge();
                    }
                }
                ToHost::AskControl => {
                    let new = { let s = sh.lock(); let never = s.known.get(&zid).is_some_and(|k| !k.perm.control); ask_control.asked(control.load(SeqCst), never, &mut last_want) };
                    if new {
                        *said.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{name} kontrol istiyor"));
                        crate::sys::play(crate::sys::Tone::Ask);
                        sh.nudge();
                    }
                }
                ToHost::Chat(t) => {
                    let t = clean_text(&t);
                    if !t.is_empty() && pace.ok() {
                        sh.guide.said(&t);
                        if ask.pending().is_none() && ask_control.pending().is_none() { // kayit istegi mesajin altinda kalmasin
                            *said.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{name}: {t}"));
                        }
                        let _ = say.send((false, t));
                        crate::sys::play(crate::sys::Tone::Message);
                        sh.nudge();
                    }
                }
                // Fare izni gerekmez: hicbir yere basmaz, yalnizca cizilir.
                ToHost::Point { kind, x, y } => if quick.ok() && let Some(mon) = capture::monitors().get(flow.monitor.load(SeqCst) as usize) {
                    marks.get_or_insert_with(crate::point::Pointer::new).mark(crate::point::Mark { who: who_no(&id), name: name.clone(), kind, x, y, mon: *mon });
                    match kind {
                        crate::point::DOWN => line = vec![(x, y)],
                        crate::point::DRAG | crate::point::UP if !line.is_empty() && line.len() < 400 => line.push((x, y)),
                        _ => {}
                    }
                    if kind == crate::point::UP && sh.guide.on() {
                        sh.guide.step(*mon, std::mem::take(&mut line), crate::guide::root());
                        sh.nudge();
                    }
                },
                // Fare, tus ve pano ayri sirada: kisa bir basisin beklemesi goruntunun hesabini geciktirmesin.
                m => {
                    let era = hold.era.load(SeqCst);
                    let go = match m {
                        ToHost::ReleaseAll => {
                            hold.hurry.fetch_add(1, SeqCst);
                            hold.bell.notify_one();
                            true
                        }
                        ToHost::Clip(_) => true,
                        _ => control.load(SeqCst),
                    };
                    // Yapistirilan yazi, geldigi anda ondeki pencere icindir; tek tek yazilan harf ise hangi pencere ondeyse onundur.
                    let aim = matches!(&m, ToHost::Text(t) if t.chars().nth(1).is_some()).then(crate::input::target);
                    if go && htx.send((era, aim, m)).await.is_err() {
                        bail!("bitti");
                    }
                }
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let r = tokio::select! {
        r = video => r,
        r = status => r,
        r = reader => r,
        r = input => r,
        r = hands => r,
        r = desk.clone().run() => r,
        _ = conn.closed() => Ok(()),
    };
    let why = why_closed(conn).await;
    {
        let mut s = sh.lock();
        // Bilerek kesilmediyse (LocallyClosed burada: ayni kisi yeniden baglaniyor) geri donebilir.
        if !ended.load(SeqCst) && (lost(why.as_ref()) || matches!(why, Some(ConnectionError::LocallyClosed))) {
            let grant = Grant { control: control.load(SeqCst), clip: share_clip.load(SeqCst), sound: sound.load(SeqCst), record: record.load(SeqCst) };
            let (now, far) = (Instant::now(), away.lock().unwrap_or_else(|e| e.into_inner()).filter(|t| *t > Instant::now()));
            s.ticket = Some(Ticket { id, grant, until: far.unwrap_or(now).max(now + RESUME), name: far.map(|_| name.clone()) });
        }
    }
    if why.is_none() {
        conn.close(LOST.into(), b"koptu");
    }
    r
}

impl State {
    /// Gelen baglantiya ne yapilacak? Kimlik sifreli baglantidan gelir, taklit edilemez.
    fn admit(&mut self, id: EndpointId, code: &str, password: &str, resume: bool) -> std::result::Result<Admit, &'static str> {
        if self.closing {
            return Err("Karşı taraf CemoDesk'i güncelliyor. Bir dakika sonra yeniden dene.");
        }
        let saved = self.known.get(&id.to_z32()).map(|k| k.perm);
        let perm = saved.unwrap_or_default();
        if perm.mode == Mode::Block {
            return Err("Karşı taraf bağlantını kabul etmiyor.");
        }
        let ticket = self.ticket.take_if(|t| t.id == id).filter(|t| resume && t.until > Instant::now()).map(|t| t.grant);
        if ticket.is_none() && !(code.is_empty() && saved.is_some()) && code != self.code {
            self.bad += u32::from(!code.is_empty());
            return Err("Numara değişmiş. Arkadaşından yeni numarayı iste.");
        }
        if self.host_busy {
            return Err(if self.room.is_some() { "Karşı taraf şu an oda açmış. Ondan oda numarasını iste." } else { "Karşı taraf şu an başka bir bağlantıda." });
        }
        let back = ticket.is_some();
        let grant = if back {
            ticket
        } else if perm.mode == Mode::Auto || self.check_password(&id.to_z32(), password)? {
            Some(Grant::of(perm))
        } else if resume {
            return Err("Bağlantı koptu. Yeniden bağlanman gerekiyor.");
        } else {
            None
        };
        self.bad = 0;
        self.host_busy = true;
        Ok(grant.map_or(Admit::Ask, if back { Admit::Back } else { Admit::Enter }))
    }

    /// Ok(true): sifre dogru, sorma. Ok(false): sifre verilmedi ya da sifreyle giris kapali, normal onay.
    fn check_password(&mut self, id: &str, given: &str) -> std::result::Result<bool, &'static str> {
        if given.is_empty() {
            return Ok(false);
        }
        if let Some(own) = self.known.get(id).and_then(|k| k.pass.as_ref()) {
            return self.own_guess.entry(id.into()).or_default().check(given, own);
        }
        match &self.unattended {
            Some(p) => self.guess.check(given, p),
            None => Ok(false),
        }
    }
}

/// Art arda yanlis sifreler: 5 yanlista kilitlenir, her kilit oncekinin iki kati surer.
#[derive(Default)]
pub struct Guess { bad: u32, locks: u32, until: Option<Instant> }

impl Guess {
    fn check(&mut self, given: &str, right: &str) -> std::result::Result<bool, &'static str> {
        if self.until.is_some_and(|t| t > Instant::now()) {
            return Err("Çok fazla yanlış şifre denendi. Bir süre sonra dene ya da şifresiz bağlanıp onay iste.");
        }
        if given == right {
            *self = Self::default();
            return Ok(true);
        }
        self.bad += 1;
        if self.bad >= MAX_BAD_PASSWORD {
            self.until = Some(Instant::now() + LOCK * (1 << self.locks.min(7)));
            (self.bad, self.locks) = (0, self.locks + 1);
        }
        Err("Şifre yanlış.")
    }
}

/// Kac kare yolda, gecikme ne: bant genisligine uyum bununla yapilir.
#[derive(Default)]
pub struct Flow {
    stop: AtomicBool,
    refresh: AtomicBool,
    monitor: AtomicU8,
    relay: AtomicBool,
    quality: AtomicU8,
    acked: AtomicU32,
    sent: Mutex<VecDeque<(u32, Instant)>>,
    delay_ms: AtomicU32,
    cap_ms: AtomicU32,
    enc_ms: AtomicU32,
    hw: AtomicBool,
    /// Izleyen telefon arka planda: donene kadar goruntu hazirlanmaz ve gonderilmez.
    away: AtomicBool,
}

/// Ani sicramalari yumusatir.
pub fn smooth(a: &AtomicU32, ms: u128) {
    a.store((a.load(SeqCst) * 7 + ms.min(9999) as u32).div_ceil(8), SeqCst);
}

impl Flow {
    fn cost(&self) -> Cost {
        let f = |a: &AtomicU32| a.load(SeqCst).min(9999) as u16;
        Cost { hw: self.hw.load(SeqCst), cap: f(&self.cap_ms), enc: f(&self.enc_ms), trip: f(&self.delay_ms) }
    }
    pub fn acked(&self) -> u32 {
        self.acked.load(SeqCst)
    }
    pub fn delay(&self) -> u32 {
        self.delay_ms.load(SeqCst)
    }
    pub fn sending(&self, seq: u32) {
        self.sent.lock().unwrap().push_back((seq, Instant::now()));
    }
    /// Onay bekleyen en eski karenin yasi. Arka plandaki telefon onay vermez, takilmis sayilmaz.
    pub fn oldest(&self) -> Option<Duration> {
        let q = self.sent.lock().unwrap();
        if self.away() { None } else { q.front().map(|x| x.1.elapsed()) }
    }
    pub fn away(&self) -> bool {
        self.away.load(SeqCst)
    }
    /// true: uykudan simdi donuldu.
    pub fn set_away(&self, on: bool) -> bool {
        let mut q = self.sent.lock().unwrap();
        let back = self.away.swap(on, SeqCst) && !on;
        if back {
            // Uykuda gecen sure ag gecikmesi degildir.
            let now = Instant::now();
            q.iter_mut().for_each(|x| x.1 = now);
        }
        back
    }
    pub fn ack(&self, n: u32) {
        let mut q = self.sent.lock().unwrap();
        if !q.iter().any(|x| x.0 == n) {
            return; // gonderilmemis kareye onay
        }
        while let Some(&(s, t)) = q.front() {
            if s > n {
                break;
            }
            if s == n {
                if !self.away() { self.delay_ms.store(t.elapsed().as_millis() as u32, SeqCst) }
                self.acked.fetch_max(n, SeqCst);
            }
            q.pop_front();
        }
    }
}

/// Saniyede 60 kare bu iki PC'ye fazla mi geliyor?
/// `heavy`: son karar bu PC'nin sikistirmaya yetisememesinden.
pub struct Load { work: Duration, blocked: Duration, n: u32, since: Instant, bad: u32, pub heavy: bool }

impl Load {
    pub fn new() -> Self {
        Self { work: Duration::ZERO, blocked: Duration::ZERO, n: 0, since: Instant::now(), bad: 0, heavy: false }
    }
    /// `work`: sikistirma, `blocked`: karsi tarafi bekleme. true: iki saniyedir yetismiyor.
    pub fn frame(&mut self, work: Duration, blocked: Duration) -> bool {
        (self.work, self.blocked, self.n) = (self.work + work, self.blocked + blocked, self.n + 1);
        let t = self.since.elapsed();
        if t < Duration::from_secs(1) {
            return false;
        }
        let heavy = self.n >= 10 && self.work / self.n > Duration::from_millis(13);
        let over = heavy || self.n >= 10 && self.blocked * 10 > t * 3;
        *self = Self { heavy, bad: if over { self.bad + 1 } else { 0 }, ..Self::new() };
        self.bad >= 2
    }
}

pub struct Closing(pub Arc<Voice>);
impl Drop for Closing {
    fn drop(&mut self) {
        self.0.close();
    }
}
struct StopFlag(Arc<AtomicBool>);
impl Drop for StopFlag {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

struct StopGuard(Arc<Flow>);
impl Drop for StopGuard {
    fn drop(&mut self) {
        self.0.stop.store(true, SeqCst);
    }
}

/// Izleyenin kare kuyrugu; gonderen bundan cok kareyi yolda tutmaz.
const QUEUE: usize = 18;

/// `ToHost::Quality`: yalnizca izleyene en iyi goruntu.
pub const WATCH: u8 = 4;

fn most(quality: u8) -> u32 {
    if quality == WATCH { codec::WATCH_MAX_BPS } else { codec::HW_MAX_BPS }
}

fn capture_loop(flow: &Flow, tx: mpsc::Sender<Video>) -> Result<()> {
    let (mut enc, mut cap) = (None::<codec::AnyEnc>, None::<capture::Capturer>);
    // Ekran karti bir kez hata verirse bu oturumda islemciyle devam edilir.
    let (mut hw_ok, mut fps) = (true, codec::FPS);
    let (mut seq, mut cur, mut settle) = (0u32, u8::MAX, 0);
    let mut rate = Rate::new(Instant::now());
    // 1080p60 icin bu PC ya da karsi taraf yetismiyorsa oturum boyunca 30 kare.
    let (mut slow, mut load) = (false, Load::new());
    let mut relay = flow.relay.load(SeqCst);
    let mut last_rate = Instant::now();
    let (mut motion, mut beat) = (Motion::new(), Beat::new());
    let mut quality = 0u8;
    // Ekran ve kalite degisimi yakalamayi bastan kurar; ust uste istenirse yalnizca sonuncusu uygulanir.
    let mut switched = None::<Instant>;
    // Yayin modu: hat dar gelirse 720p60, acilinca yeniden tam boy. `boost`: ilk acilista yuksek basla.
    let (mut lean, mut lean_at, mut hold, mut boost) = (false, Instant::now(), 12, false);
    let (mut last_ok, mut waiting) = (Instant::now(), None::<Instant>);
    while !flow.stop.load(SeqCst) {
        if flow.away() {
            (waiting, last_ok) = (None, Instant::now());
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let start = Instant::now();
        let calm = switched.is_some_and(|t| start.duration_since(t) < Duration::from_millis(400));
        let want = if calm { cur } else { flow.monitor.load(SeqCst) };
        let r = flow.relay.load(SeqCst);
        let q = if calm { quality } else { flow.quality.load(SeqCst) };
        if want != cur || q != quality {
            switched = Some(start);
        }
        let hw = flow.hw.load(SeqCst);
        // Hareketin baslayip bitmesi yalnizca otomatikte boyu, islemcide sikistirma turunu degistirir.
        if motion.tick(start, hw) && (q == 0 || q == 1 && !hw) || q != quality {
            boost |= q == WATCH && quality != WATCH;
            quality = q;
            cap = None;
        }
        // Elle secilen akici modlarda hep video sikistirmasi.
        let video = motion.on || quality >= 2;
        if want != cur || r != relay {
            if r != relay {
                rate = Rate::new(start); // yol degisti, eski gecikme olcusu gecersiz
            }
            if r != relay {
                enc = None; // eski yolun hizi yenisi icin olcu degil
            }
            (cap, cur, relay) = (None, want, r);
        }
        let (Some(c), Some(enc)) = (cap.as_mut(), enc.as_mut()) else {
            // Cozunurluk degisimi / UAC ekrani sirasinda gecici olarak acilamayabilir.
            let ms = capture::monitors();
            if cur as usize >= ms.len() && !ms.is_empty() {
                // Secili ekran cikarildi: goruntu de girdi de ilk ekrana gecsin.
                flow.monitor.store(0, SeqCst);
                cur = 0;
            }
            match ms.get(cur as usize).or(ms.first()).ok_or_else(|| anyhow!("ekran yok")).and_then(|m| capture::Capturer::new(*m, match (relay, quality) {
                (true, _) | (_, 3) => (960, 600),
                (_, 2) => (1280, 800),
                (_, WATCH) if slow || lean => (1280, 800),
                (_, 0) if motion.on => (1280, 800),
                _ => (1920, 1200),
            })) {
                Ok(c) => {
                    let bps = enc.take().map_or(codec::START_BPS, |e| e.bitrate()).max(if std::mem::take(&mut boost) && !relay { 8_000_000 } else { 0 }).min(most(quality));
                    fps = if relay { codec::RELAY_FPS } else { codec::FPS };
                    if hw_ok && !relay {
                        let f = if c.w <= 1280 || !slow { 60.0 } else { codec::FPS };
                        match codec::AnyEnc::open(&c, bps, f) {
                            Ok(e) => (enc, fps) = (Some(e), f),
                            Err(e) => {
                                eprintln!("ekran karti kullanilamadi: {e:#}");
                                hw_ok = false;
                            }
                        }
                    }
                    if enc.is_none() {
                        enc = Some(codec::AnyEnc::Soft(codec::Enc::new(if relay { codec::RELAY_BPS } else { bps.min(codec::MAX_BPS) }, fps, video)?));
                    }
                    load = Load::new();
                    flow.hw.store(enc.as_ref().is_some_and(|e| e.is_hw()), SeqCst);
                    cap = Some(c);
                }
                Err(e) => {
                    // Kilit ya da UAC ekrani uzun surebilir.
                    if last_ok.elapsed() > Duration::from_secs(300) {
                        return Err(e);
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            continue;
        };
        if seq.saturating_sub(flow.acked.load(SeqCst)) >= (in_flight(relay, rate.base(), fps) + if quality == WATCH && !relay { 3 } else { 0 }).min(QUEUE as u32 - 2) {
            if waiting.get_or_insert_with(Instant::now).elapsed() > STALL {
                return Err(anyhow!("karsi taraf goruntu almiyor"));
            }
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let blocked = waiting.take().map_or(Duration::ZERO, |t| t.elapsed());
        let mut fresh = false;
        match c.grab(50) {
            Ok(true) => { fresh = true; settle = 10; last_ok = Instant::now() }
            // Ekran durunca son goruntu birkac kez daha gonderilip netlestirilir.
            Ok(false) if settle > 0 && c.has() => settle -= 1,
            Ok(false) if flow.refresh.load(SeqCst) && c.has() => {}
            Ok(false) => { last_ok = Instant::now(); continue }
            Err(e) => {
                if last_ok.elapsed() > Duration::from_secs(300) {
                    return Err(e);
                }
                cap = None;
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        }
        if flow.away() {
            continue; // yakalarken arka plana gecti; donunce tam kare istenir
        }
        if flow.refresh.swap(false, SeqCst) {
            enc.keyframe();
        }
        let t = Instant::now();
        let data = match enc.encode_shot(c) {
            Ok(d) => d,
            Err(e) if enc.is_hw() => {
                // Surucu sifirlandi ya da kart mesgul: ayni oturum islemciyle surer.
                eprintln!("ekran karti: {e:#}");
                (hw_ok, cap) = (false, None);
                continue;
            }
            Err(e) => return Err(e),
        };
        smooth(&flow.enc_ms, t.elapsed().as_millis());
        if fresh {
            smooth(&flow.cap_ms, c.work.as_millis());
            motion.frame(data.is_empty());
            if load.frame(t.elapsed(), blocked) && enc.is_hw() && c.w > 1280 && !slow {
                // Yayinda gecici ag darligi kalici sayilmaz: 720p'ye inilir, duzelince geri cikilir.
                if quality == WATCH && !load.heavy { (lean, lean_at) = (true, Instant::now()) } else { slow = true }
                cap = None;
            }
        }
        if data.is_empty() && enc.is_hw() {
            settle = settle.max(1); // son goruntu kartta takildi: cikana ya da hata sayilana kadar dene
        }
        let mut next = Some(data).filter(|d| !d.is_empty());
        while let Some(d) = next {
            seq += 1;
            if tx.blocking_send((cur, seq, d)).is_err() {
                return Ok(());
            }
            next = enc.more();
        }
        if last_rate.elapsed() > Duration::from_millis(400) {
            last_rate = Instant::now();
            let d = flow.delay_ms.load(SeqCst);
            if d > 0 {
                let max = if relay { codec::RELAY_MAX_BPS } else if enc.is_hw() { most(quality) } else { codec::MAX_BPS };
                let k = rate.tick(last_rate, d, relay);
                let kept = k == 1.0 || enc.set_bitrate(((enc.bitrate() as f32 * k) as u32).min(max));
                if !kept {
                    cap = None;
                }
                let b = enc.bitrate();
                if quality == WATCH && !relay && !slow && lean_at.elapsed() > Duration::from_secs(hold) && (if lean { b > 7_500_000 } else { b < 3_500_000 }) {
                    if lean {
                        hold = (hold * 2).min(120); // tekrar tekrar inip cikan hatta giderek daha seyrek denenir
                    }
                    (lean, lean_at, cap) = (!lean, Instant::now(), None);
                }
            }
        }
        beat.wait(fps);
    }
    Ok(())
}

pub enum Target {
    Code(String),
    Known(EndpointId),
    /// Kopan oda baglantisina donus.
    Room(EndpointId),
}

enum End {
    /// Bilerek bitti ya da reddedildi.
    Done(String),
    /// Oturum surerken ag koptu.
    Lost(Target, Duration),
}

pub async fn view(sh: Arc<Shared>, ep: Endpoint, mut target: Target, password: String) {
    let (mut lost_at, mut peer) = (None::<Instant>, None);
    let msg = loop {
        if sh.over.load(SeqCst) {
            break "Bağlantı kapandı.".into();
        }
        let r = view_inner(&sh, &ep, &target, &password, lost_at.is_some(), &mut peer).await;
        *sh.frame.lock().unwrap() = None;
        match r {
            Ok(End::Done(m)) => break m,
            Ok(End::Lost(back, lasted)) => {
                // Surekli kopan baglantida sonsuza dek donme: ancak bir sure ayakta kaldiysa sure yenilenir.
                if lost_at.is_none() || lasted > Duration::from_secs(10) {
                    lost_at = Some(Instant::now());
                }
                target = back;
            }
            Err(e) if lost_at.is_none() => break format!("{e}"),
            Err(_) => {}
        }
        let most = if matches!(target, Target::Room(_)) { Duration::from_secs(45) } else { RESUME };
        if lost_at.is_none_or(|t| t.elapsed() > most) {
            break "Bağlantı koptu, yeniden kurulamadı.".into();
        }
        {
            let mut s = sh.lock();
            s.view = None;
            s.view_msg = Some("Bağlantı koptu, yeniden bağlanılıyor...".into());
        }
        sh.repaint();
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let mut s = sh.lock();
    let was = s.view.is_some() || lost_at.is_some(); // hic baglanamadiysa kapanis sesi calmaz
    s.connecting = None;
    s.view = None;
    s.view_msg = Some(msg);
    drop(s);
    if was {
        crate::sys::play(crate::sys::Tone::Leave);
    }
    sh.repaint();
}

/// Shared::reel_era: her kare, hicbir kare.
pub const ANY_ERA: u32 = 0x1_0000;
pub const NO_ERA: u32 = 0x1_0001;

/// Kareleri cozup ekrana birakir; ayri is parcaciginda calisir. `refresh(ust uste hata)` ve `done(sira)` false donerse biter.
/// `who`: baglantinin kimligi, kayit baska oturumla karismasin.
pub fn decode(sh: &Shared, who: usize, frames: &std::sync::mpsc::Receiver<Video>, alive: &AtomicBool, refresh: impl Fn(u32) -> bool, done: impl Fn(u32) -> bool) {
    let Ok(mut dec) = dec::Dec::open(who) else { return };
    let (mut bad, mut next, mut shown, mut old) = (0, None, Instant::now(), vec![]);
    while let Some((mon, seq, data)) = next.take().or_else(|| frames.recv().ok()) {
        let began = Instant::now();
        let r = dec.push(&data);
        let era = sh.reel_era.load(SeqCst);
        if r.is_ok() && dec.size()[0] > 0 && alive.load(SeqCst) && (era == ANY_ERA || era == mon as u32) {
            sh.reel.picture(who, dec.size(), &data);
        }
        next = frames.try_recv().ok();
        match r {
            // Duraklatmayi bilmeyen eski surum arkadayken de gonderir: ekrana hazirlanmaz.
            Ok(true) if !sh.front() => bad = 0,
            // Yenisi coktan geldiyse eskisini ekrana hazirlamakla zaman kaybetme.
            Ok(true) if next.is_some() && shown.elapsed() < Duration::from_millis(50) => bad = 0,
            Ok(true) => {
                bad = 0;
                shown = Instant::now();
                let img = dec.image(&mut old);
                smooth(&sh.dec_ms, began.elapsed().as_millis());
                let mut f = sh.frame.lock().unwrap();
                if !alive.load(SeqCst) {
                    return; // eski oturumun karesi yenisinde gorunmesin
                }
                *f = Some(Frame { mon, img });
                drop(f);
                sh.frames.fetch_add(1, SeqCst);
                if sh.front() {
                    sh.show();
                }
            }
            Ok(false) => {}
            Err(_) => {
                bad += 1;
                if !refresh(bad) {
                    return;
                }
            }
        }
        if !done(seq) {
            return;
        }
    }
}

/// Numaranin sahibini gosterip sorar. Pencere kapanir ya da sure dolarsa hayir sayilir.
async fn sure(sh: &Arc<Shared>, id: EndpointId, name: Option<String>, room: bool) -> bool {
    struct Gone<'a>(&'a Shared);
    impl Drop for Gone<'_> {
        fn drop(&mut self) {
            self.0.lock().who = None;
            self.0.repaint();
        }
    }
    let (tx, rx) = oneshot::channel();
    sh.lock().who = Some(Who { id, name, room, since: Instant::now(), reply: Some(tx) });
    let _gone = Gone(sh);
    sh.repaint();
    matches!(timeout(Duration::from_secs(90), rx).await, Ok(Ok(true)))
}

async fn view_inner(sh: &Arc<Shared>, ep: &Endpoint, target: &Target, password: &str, resume: bool, peer: &mut Option<Peer>) -> Result<End> {
    let mut who = None;
    let ((id, room), code) = match target {
        Target::Code(c) => {
            let f = code::lookup(ep, c).await?;
            who = Some(f.name);
            ((f.id, f.room), c.clone())
        }
        Target::Known(id) => ((*id, false), String::new()),
        Target::Room(id) => ((*id, true), String::new()),
    };
    if id == ep.id() {
        return Ok(End::Done("Bu senin kendi numaran.".into()));
    }
    if peer.is_none() {
        *peer = Peer::hold(&sh.peers, id);
        if peer.is_none() {
            return Ok(End::Done("Bu bilgisayar başka bir sekmede zaten açık.".into()));
        }
    }
    let name = match who {
        // Yanlis yazilan ya da baskasina denk gelen numaraya sifre gitmesin; listemdeki baska bir arkadasa da.
        Some(name) if !password.is_empty() => {
            if !sure(sh, id, name.clone(), room).await {
                return Ok(End::Done("Bağlanmadın, şifren gönderilmedi.".into()));
            }
            name
        }
        n => n.flatten(),
    };
    let hello = crate::fast::Hello { name: clean_name(&sh.lock().my_name), code, password: password.into(), resume };
    let line = crate::fast::knock(ep, id, if room { ROOM_ALPN } else { ALPN }, hello, sh.relays(), || {
        if !resume {
            sh.lock().view_msg = Some(match &name {
                Some(n) if room => format!("{n} seni odasına alınca açılacak..."),
                Some(n) => format!("{n} kabul edince açılacak..."),
                None if room => "Oda sahibinin onayı bekleniyor...".into(),
                None => "Karşı tarafın onayı bekleniyor...".into(),
            });
        }
        sh.repaint();
    }).await?;
    let crate::fast::Line { conn, mut tx, mut rx, ep: _ep } = match line {
        Ok(l) => l,
        Err(why) => return Ok(End::Done(why)),
    };
    /// Nasil biterse bitsin (iptal dahil) bu oturumun izi silinir.
    struct Close<'a>(Connection, &'a Shared, Arc<AtomicBool>);
    impl Drop for Close<'_> {
        fn drop(&mut self) {
            let id = self.0.stable_id();
            let mut s = self.1.lock();
            let mut mine = None;
            if s.view.as_ref().is_some_and(|v| v.conn.stable_id() == id) {
                self.1.reel.stop(); // kayit izni baglantiyla biter
                mine = s.view.take().and_then(|v| v.room).and_then(|r| r.present);
            }
            drop(s);
            if let Some(p) = mine {
                p.end(self.1); // baglanti bitti: ekranim da kapanir
            }
            let mut f = self.1.frame.lock().unwrap();
            self.2.store(false, SeqCst);
            *f = None;
            drop(f);
            self.0.close(0u8.into(), b"kapatildi");
        }
    }
    let alive = Arc::new(AtomicBool::new(true));
    let _close = Close(conn.clone(), sh, alive.clone());
    let (name, control, sound, clip_on, monitors, caps) = match timeout(Duration::from_secs(20), recv_caps(&mut rx, MAX_HELLO)).await?? {
        (ToViewer::Accepted { name, control, sound, clip, monitors }, caps) => (clean_name(&name), control, sound, clip, monitors.min(8), caps),
        (ToViewer::Rejected(why), _) => return Ok(End::Done(clean_text(&why).chars().take(200).collect())),
        _ => bail!("beklenmeyen mesaj"),
    };
    // Oda yalnizca izlenir; karsi taraf aksini soylese de kontrol ve pano kapali kalir.
    let (control, clip_on) = (control && !room, clip_on && !room);
    let (itx, mut irx) = mpsc::unbounded_channel();
    let clip = Arc::new(Clip::new(&sh.pasted));
    sh.hear.store(false, SeqCst); // onceki oturumun ses tercihi buna gecmesin
    let voice = (room && caps & CAP_VOICE != 0).then(|| {
        let c = conn.clone();
        Voice::new(move |p| { let _ = c.send_datagram(p.into()); })
    });
    let (ctx, mut crx) = mpsc::channel::<(u32, Vec<u8>)>(8);
    let cam = (room && caps & CAP_CAM != 0).then(|| {
        let (i, sh) = (itx.clone(), sh.clone());
        Camera::new(move |o| match o {
            cam::Out::Frame(d, _, turn) => ctx.try_send((turn, d)).is_ok(),
            cam::Out::State { on, see, turn } => i.send(ToHost::Cam { on, see, nth: turn as u8 }).is_ok(),
        }, move || sh.repaint())
    });
    let _cam = cam.clone().map(cam::Closing);
    if let Some(c) = &cam {
        c.tell(); // kutulari gizleyene bastan gonderilmez
    }
    let desk;
    {
        let mut s = sh.lock();
        s.view_msg = None;
        // Listedeki kisi kendine baska birinin adini verse de senin bildigin adla gorunur.
        let says = name.clone();
        let name = match s.known.get(&id.to_z32()) {
            Some(k) if !room && !crate::proto::same_nick(&k.name, &name) => k.name.clone(),
            _ => name,
        };
        // Oda tek kullanimlik: kisilere eklenmez.
        if !room {
            s.connected_to = Some((says, id.to_z32(), Some(password.to_string()).filter(|p| !p.is_empty())));
        }
        // Sekme tam baglanirken kapatildi. Ayni kilit altinda: ya burada gorulur ya da kapatan bu baglantiyi bulur.
        if sh.over.load(SeqCst) {
            conn.close(0u8.into(), b"kesildi");
            return Ok(End::Done("Bağlantı kapandı.".into()));
        }
        sh.reel_era.store(if room { NO_ERA } else { ANY_ERA }, SeqCst);
        sh.rec.pause(true); // izin gelene kadar kendi kaydim da durur; arayuz yeniden acar
        desk = (!room).then(|| {
            let (sh2, c) = (sh.clone(), conn.stable_id());
            Desk::new(sh, &conn, caps, name.clone(), id.to_z32(), clip.clone(), move || sh2.clip_wanted() && sh2.lock().view.as_ref().is_some_and(|v| v.clip_on && v.conn.stable_id() == c && v.conn.close_reason().is_none()))
        });
        s.view = Some(ViewSession { desk: desk.clone(), voice: voice.clone(), cam: cam.clone(), name, conn: conn.clone(), tx: itx.clone(), control, sound, record: false, asked: Asked::No, want: Asked::No, caps, clip_on, monitors, cursor: None, clip: clip.clone(), blocked: 0, load: Cost::default(), talk: Talk::default(), room: room.then(RoomView::default) });
    }
    sh.dec_ms.store(0, SeqCst);
    let _log = {
        let who = sh.lock().view.as_ref().map_or(String::new(), |v| v.name.clone());
        sh.note(&who, &id.to_z32(), match (room, resume) { (true, true) => "Odasına yeniden girdin", (true, _) => "Odasına girdin", (_, true) => "Ona yeniden bağlandın", _ => "Ona bağlandın" }.into());
        Ended { sh, who, id: id.to_z32(), what: if room { "Odasından çıktın" } else { "Bağlantın bitti" }, used: Default::default(), since: Instant::now() }
    };
    let began = Instant::now();
    if !resume {
        crate::sys::play(crate::sys::Tone::Join);
    }
    sh.repaint();

    let (dtx, drx) = std::sync::mpsc::sync_channel::<Video>(QUEUE);
    {
        let (sh, itx, conn) = (sh.clone(), itx.clone(), conn.clone());
        std::thread::spawn(move || {
            decode(&sh, conn.stable_id(), &drx, &alive, |bad| {
                if bad > 60 {
                    conn.close(2u8.into(), b"goruntu cozulemedi");
                    return false;
                }
                let _ = itx.send(ToHost::Refresh);
                true
            }, |seq| itx.send(ToHost::Ack(seq)).is_ok());
        });
    }
    let (ptx, mut prx) = mpsc::unbounded_channel::<(Arc<crate::room::Present>, crate::room::Layers)>();
    let share = async {
        while let Some((p, layers)) = prx.recv().await {
            p.pump(sh, &conn, layers, &itx).await;
            let gone = p.room.lost();
            if let Some(r) = sh.lock().view.as_mut().and_then(|v| v.room.as_mut()) {
                r.present = None;
                if gone {
                    r.told = Some(("Gösterdiğin pencere kapandı, göstermen bitti.", Instant::now()));
                }
            }
            sh.repaint();
        }
        std::future::pending::<Result<()>>().await
    };
    let video = async {
        let mut v = loop {
            let era = sh.era.load(SeqCst);
            match timeout(STALL, conn.accept_uni()).await {
                Ok(v) => break v?,
                // Sekme bu arada one geldi: sure o andan baslar.
                Err(_) if era != sh.era.load(SeqCst) => {}
                // Oda sahibi ekranini gizlemisken girildi: ilk kare gosterilince gelir.
                Err(_) if sh.lock().view.as_ref().is_some_and(|v| v.room.as_ref().is_some_and(|r| r.hidden || r.by.is_some())) => {}
                // Arkadaki sekmede yeniden baglanildi, goruntuyu biz durdurduk.
                Err(_) if caps & CAP_PAUSE != 0 && !sh.front() => {}
                Err(_) => bail!("Görüntü gelmedi."),
            }
        };
        loop {
            let f = recv_frame(&mut v).await?;
            sh.bytes.fetch_add(f.2.len(), SeqCst);
            // Akis denetimi en fazla 14 kareye izin verir; dolduysa karsi taraf kurala uymuyordur.
            dtx.try_send(f).map_err(|_| anyhow!("görüntü akışı bozuk"))?;
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Pencere kapansa da mikrofon acik kalmasin.
    let _quiet = voice.clone().map(Closing);
    let out = async {
        while let Some(m) = irx.recv().await {
            if room && !matches!(m, ToHost::Ack(_) | ToHost::Refresh | ToHost::Sound(_) | ToHost::Chat(_) | ToHost::Ask { .. } | ToHost::Stage { .. } | ToHost::Point { .. } | ToHost::React(_) | ToHost::AskRecord | ToHost::Mic(_) | ToHost::Hush(_) | ToHost::Cam { .. } | ToHost::Away(_) | ToHost::Pause(_)) {
                continue;
            }
            // Izin siradayken kalktiysa pano hic gitmesin.
            if matches!(m, ToHost::Clip(_)) && !sh.lock().view.as_ref().is_some_and(|v| v.clip_on) {
                continue;
            }
            if let ToHost::React(k @ 2..) = m && let Some(r) = sh.lock().view.as_mut().and_then(|v| v.room.as_mut()) {
                if r.sent.len() >= 5 {
                    r.sent.remove(0);
                }
                r.sent.push((k, Instant::now()));
            }
            timeout(STALL, send(&mut tx, &m)).await.context("Bağlantı yanıt vermiyor.")??;
        }
        Ok::<_, anyhow::Error>(())
    };
    let status = async {
        let mut moods = Pace::moods();
        loop {
            let mut m = recv::<ToViewer>(&mut rx).await?;
            if let ToViewer::Clip(t) = &mut m {
                // Izin yokken pano degistirilemez.
                let (sh2, id) = (sh.clone(), conn.stable_id());
                // Yazmadan hemen once yeniden sorulur: bu arada baska sekmeye gecilmis olabilir.
                let ok = move || sh2.clip_wanted() && sh2.lock().view.as_ref().is_some_and(|v| v.clip_on && v.conn.stable_id() == id && v.conn.close_reason().is_none());
                if ok() {
                    let (c, t) = (clip.clone(), std::mem::take(t));
                    tokio::task::spawn_blocking(move || if c.receive(t, ok) { c.remote_changed() }).await?;
                }
                continue;
            }
            let mut s = sh.lock();
            let my = clean_name(&s.my_name);
            if let Some(v) = s.view.as_mut() {
                match m {
                    ToViewer::Control(c) => (v.control, v.want) = (c && !room, Asked::No),
                    ToViewer::Voices { you, list } => if let (Some(r), Some(t)) = (v.room.as_mut(), &v.voice) {
                        r.you = you;
                        // Konusmasi kapatilmis birinin mikrofonu bosuna acik kalmasin.
                        if t.mic() && list.iter().any(|l| l.0 == you && l.2 & crate::proto::MIC_GAG != 0) {
                            t.set_mic(false);
                        }
                        r.voices = list.into_iter().take(crate::room::MAX_MEMBERS + 1).map(|(t, n, b)| (t, clean_name(&n), b)).collect();
                        t.keep(&r.voices.iter().map(|l| l.0).collect::<Vec<_>>());
                        if let Some(c) = &v.cam {
                            if r.voices.iter().any(|l| l.0 == you && l.2 & crate::proto::CAM_GAG != 0) {
                                c.set(false);
                            }
                            c.keep(&r.voices.iter().filter(|l| l.0 != you && l.2 & crate::proto::CAM_ON != 0).map(|l| l.0).collect::<Vec<_>>());
                        }
                    },
                    ToViewer::MicOff { by } => if let (Some(r), Some(t)) = (v.room.as_mut(), &v.voice) {
                        if t.mic() {
                            t.set_mic(false);
                            let _ = itx.send(ToHost::Mic(false));
                        }
                        r.told = Some((if by.is_empty() { "Oda sahibi mikrofonunu kapattı, o açana kadar konuşamazsın." } else { "Mikrofonun kapatıldı. İstersen yeniden açabilirsin." }, Instant::now()));
                    },
                    ToViewer::CamOff(why) => if let (Some(r), Some(c)) = (v.room.as_mut(), &v.cam) {
                        c.set(false);
                        r.told = Some((match why {
                            0 => "Oda sahibi kameranı kapattı, o açana kadar açamazsın.",
                            1 => "Aynı anda en fazla 6 kamera açılabilir. Biri kapatınca yeniden dene.",
                            _ => "Kameran kapatıldı. İstersen yeniden açabilirsin.",
                        }, Instant::now()));
                    },
                    ToViewer::CamRate(k) => if let Some(c) = &v.cam { c.rate(k as u32 * 1000) },
                    ToViewer::React { who, kind } => if let Some(r) = v.room.as_mut().filter(|_| (2..=crate::proto::MOODS).contains(&kind) && moods.ok()) {
                        r.sent.retain(|s| s.1.elapsed() < Duration::from_secs(5));
                        let mine = if who == r.you { r.sent.iter().position(|s| s.0 == kind).map(|i| r.sent.remove(i)) } else { None };
                        let name = if who == r.you { mine.map(|_| "Sen".to_string()) } else { r.voices.iter().find(|l| l.0 == who).map(|l| l.1.clone()) };
                        if let Some(n) = name {
                            crate::room::put_mood(&mut r.moods, &n, kind);
                        }
                    },
                    ToViewer::ControlNo => v.want = Asked::Refused(Instant::now()),
                    ToViewer::Sound(b) => v.sound = b,
                    ToViewer::Record(b) => {
                        v.record = b;
                        let wanted = std::mem::take(&mut v.asked) == Asked::Waiting;
                        if v.record && wanted {
                            sh.reel.listen(v.conn.stable_id(), true); // izni zaten kaydetmek icin istemistim
                        }
                        if !v.record {
                            sh.reel.stop(); // izin kalkinca biriken goruntu hemen silinir
                            sh.rec.pause(true); // kendi kaydimda da kalmasin
                        }
                    }
                    ToViewer::RecordNo => v.asked = Asked::Refused(Instant::now()),
                    ToViewer::ClipOn(b) => {
                        v.clip_on = b && !room;
                        sh.era.fetch_add(1, SeqCst); // okunmakta olan pano onceki iznin panosudur, gitmez
                    }
                    ToViewer::Monitors(n) => v.monitors = n.clamp(1, 8),
                    ToViewer::Cursor(c) => v.cursor = c,
                    ToViewer::Blocked(b) => v.blocked = b,
                    ToViewer::Load(c) => v.load = c,
                    ToViewer::ClipNewer => clip.remote_changed(),
                    ToViewer::Room { names, left, hidden, by, epoch } => if let Some(r) = v.room.as_mut() {
                        if r.hidden && !hidden {
                            let _ = itx.send(ToHost::Refresh); // bu haberden once gelen kareler atildi
                        }
                        // Yalnizca oda sahibinin yayini kaydedilir: ekranini gosteren uye kayda izin vermis sayilmaz.
                        sh.reel_era.store(if by.is_none() && !hidden { epoch as u32 } else { NO_ERA }, SeqCst);
                        (r.by, r.epoch) = (by.map(|b| clean_name(&b)), epoch);
                        (r.names, r.left, r.hidden) = (names.iter().take(crate::room::MAX_MEMBERS).map(|n| clean_name(n)).collect(), left, hidden);
                    },
                    ToViewer::Present { n, on } => if let Some(r) = v.room.as_mut() {
                        let wish = r.wish.take_if(|w| w.n == n);
                        match (on, wish) {
                            (true, Some(w)) if r.present.is_none() && !w.stale() => {
                                let (p, layers) = crate::room::Present::start(sh, &conn, w);
                                (r.present, r.told) = (Some(p.clone()), None);
                                let _ = ptx.send((p, layers));
                            }
                            // Istemeden izin geldi, vazgecildi ya da ekran duzeni degisti: ekran acilmaz.
                            (true, w) => {
                                if w.is_some() {
                                    r.told = Some(("Ekran düzeni değişti. Göstereceğin ekranı yeniden seç.", Instant::now()));
                                }
                                let _ = itx.send(ToHost::Ask { n, on: false });
                            }
                            (false, Some(_)) => r.told = Some(("Oda sahibi şu an izin vermedi.", Instant::now())),
                            (false, None) => if let Some(p) = r.present.as_ref().filter(|p| p.n == n) {
                                p.room.close();
                                r.told = Some(("Ekran göstermen bitti.", Instant::now()));
                            },
                        }
                    },
                    ToViewer::Took { layer, seq } => if let Some(p) = v.room.as_ref().and_then(|r| r.present.as_ref()) { p.took(layer, seq) },
                    ToViewer::Key(l) => if let Some(p) = v.room.as_ref().and_then(|r| r.present.as_ref()) { p.key(l) },
                    ToViewer::Want { bps, low } => if let Some(p) = v.room.as_ref().and_then(|r| r.present.as_ref()) { p.want(bps, low) },
                    ToViewer::Point { who, name, kind, x, y } => match v.room.as_ref().and_then(|r| r.present.as_ref()) {
                        Some(p) => p.room.mark(who, &clean_name(&name), kind, (x, y)),
                        None => sh.marks.lock().unwrap().put(who, &clean_name(&name), kind, x, y),
                    },
                    ToViewer::Chat { from, text } => {
                        let from = if from.is_empty() { from } else { clean_name(&from) };
                        // Kendi yazdigim da karsidan doner: birebirde karsinin adiyla, odada benim adimla ayrilir.
                        let theirs = !from.is_empty() && if v.room.is_some() { from != my } else { from == v.name };
                        v.talk.push(from, clean_text(&text));
                        if theirs {
                            crate::sys::play(crate::sys::Tone::Message);
                        }
                    }
                    _ => {}
                }
            }
            drop(s);
            sh.soon();
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let sound = async {
        let stop = Arc::new(AtomicBool::new(false));
        let _stop = StopFlag(stop.clone());
        let jit = Arc::new(Mutex::new(audio::Jitter::default()));
        let mut started = false;
        loop {
            let d = conn.read_datagram().await?;
            if d.len() < 5 || d.len() > audio::MAX_PACKET {
                continue;
            }
            let seq = u32::from_le_bytes(d[..4].try_into()?);
            if seq & voice::MARK != 0 {
                if let Some(v) = &voice {
                    v.heard(d[4], seq, &d[5..]);
                }
                continue;
            }
            sh.sounds.fetch_add(1, SeqCst);
            if !cfg!(test) && !sh.hear.load(SeqCst) {
                *jit.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
                continue;
            }
            jit.lock().unwrap_or_else(|e| e.into_inner()).push(seq, d[4..].to_vec());
            if !started && cfg!(not(test)) {
                started = true;
                let (stop, jit, sh, who) = (stop.clone(), jit.clone(), sh.clone(), conn.stable_id());
                std::thread::spawn(move || audio::play(&stop, &jit, id, &sh.hear, |pcm| sh.reel.sound(who, pcm)));
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Kameram: ekran yayinindan ve konusmadan sonra gelir, yetismezse kare atlanir.
    let cam_out = async {
        let Some(c) = &cam else { return std::future::pending::<Result<()>>().await };
        let (mut to, mut last) = (None::<iroh::endpoint::SendStream>, 0);
        while let Some((turn, d)) = crx.recv().await {
            if turn != last && let Some(mut s) = to.take() {
                let _ = s.reset(0u8.into()); // kapatilip acildi: eskiden kalan yolda da silinsin
            }
            last = turn;
            if !push_cam(&mut to, &conn, turn as u8, &d, || c.is(turn)).await {
                while crx.try_recv().is_ok() {}
                c.whole(); // once kuyruk bosalir, yeni tam kare silinmesin
            }
        }
        std::future::pending().await
    };
    let cam_in = async {
        let Some(c) = &cam else { return std::future::pending::<Result<()>>().await };
        loop {
            let (_, mut s) = conn.accept_bi().await?;
            while let Ok((tag, d)) = recv_cam(&mut s).await {
                sh.bytes.fetch_add(d.len(), SeqCst);
                let on = sh.lock().view.as_ref().and_then(|v| v.room.as_ref()).is_some_and(|r| r.voices.iter().any(|l| l.0 == tag && l.0 != r.you && l.2 & crate::proto::CAM_ON != 0));
                if on {
                    c.seen(tag, d);
                }
            }
            c.forget(); // akis yeniden acilacak
        }
    };
    let keys = async {
        let mut asked = None::<Instant>;
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            // Kayit ancak tam kareden baslar ve ordan kesilir: acilinca hemen, sonra 8 sn'de bir istenir.
            if !sh.reel.on() {
                asked = None;
            } else if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(8)) {
                asked = Some(Instant::now());
                itx.send(ToHost::Refresh)?;
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let paste = async {
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let era = sh.era.load(SeqCst);
            let may = || sh.lock().view.as_ref().is_some_and(|v| v.clip_on) && sh.front();
            let on = may() && crate::keys_on();
            // Pencere ondeyken bakilir; arkadayken kopyalanan ancak Ctrl+V ile gider.
            let c = clip.clone();
            let pics = desk.as_ref().is_some_and(|d| d.able);
            let new = tokio::task::spawn_blocking(move || c.changed(on, pics)).await?.filter(|_| may() && era == sh.era.load(SeqCst));
            match (new, &desk) {
                (Some(News::Text(t)), d) => {
                    if let Some(d) = d { d.newer() }
                    itx.send(ToHost::Clip(t))?
                }
                (Some(News::Pic(p)), Some(d)) => _ = tokio::spawn(d.clone().show(p)),
                _ => {}
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let files = async {
        match &desk { Some(d) => d.clone().run().await, None => std::future::pending().await }
    };
    let stuck = async {
        while !dec::hung(conn.stable_id()) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let r = tokio::select! {
        // Goruntu cozucusu takildi: kopmus sayilir, baska cozucuyle kendiliginden yeniden baglanilir.
        _ = stuck => {
            conn.close(LOST.into(), b"cozucu takildi");
            return Ok(End::Lost(if room { Target::Room(id) } else { Target::Known(id) }, began.elapsed()));
        }
        r = paste => r, r = keys => r, r = sound => r, r = video => r, r = out => r, r = status => r, r = share => r, r = cam_out => r, r = cam_in => r, r = files => r, _ = conn.closed() => Ok(()),
    };
    match why_closed(&conn).await {
        w if lost(w.as_ref()) => Ok(End::Lost(if room { Target::Room(id) } else { Target::Known(id) }, began.elapsed())),
        Some(ConnectionError::ApplicationClosed(c)) if c.reason == CLOSED => Ok(End::Done("Oda kapandı.".into())),
        Some(ConnectionError::ApplicationClosed(c)) if c.reason == EXPIRED => Ok(End::Done("Odanın süresi doldu.".into())),
        Some(ConnectionError::ApplicationClosed(c)) if c.reason == KICKED => Ok(End::Done("Odadan çıkarıldın.".into())),
        _ => r.map(|_| End::Done("Bağlantı kapandı.".into())).or_else(|e| match conn.close_reason() {
            Some(_) => Ok(End::Done("Bağlantı kapandı.".into())),
            None => Err(e),
        }),
    }
}

pub fn is_relay(c: &Connection) -> bool {
    link_info(c).is_some_and(|l| !l.0)
}

/// (dogrudan mi, gecikme ms)
pub fn link_info(c: &Connection) -> Option<(bool, u128)> {
    c.paths().iter().find(|p| p.is_selected()).map(|p| (p.is_ip(), p.rtt().as_millis()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use iroh::endpoint::presets;
    use crate::input::INJECTED;

    fn sh_file() -> String {
        format!("{:x}", rand::random::<u64>())
    }

    pub(crate) async fn peer(name: &str, relay_only: bool) -> (Arc<Shared>, Endpoint) {
        let ep = bind(SecretKey::generate()).await.unwrap();
        let sh = Arc::new(Shared::default());
        sh.relay_only.store(relay_only, SeqCst);
        let p = std::env::temp_dir().join(format!("cemotex-test-{}.jsonl", sh_file()));
        let _ = sh.log.set(crate::history::Log::open(p));
        sh.lock().my_name = name.into();
        sh.renew_code();
        tokio::spawn(serve(sh.clone(), ep.clone()));
        timeout(Duration::from_secs(20), ep.online()).await.expect("aktarma sunucusuna ulasilamadi");
        (sh, ep)
    }

    /// Giden iki ses paketi arasindaki en uzun sure, ms.
    pub static SILENCE: AtomicU32 = AtomicU32::new(0);

    pub(crate) async fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            // Numara ortak sunucudan alinir, bos gunde de 6-8 sn surer.
            let most = if what == "numara hazir" { 25 } else { 10 };
            assert!(t.elapsed().as_secs() < most, "{what}: {most} sn icinde olmadi");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        println!("{what}: {:?}", t.elapsed());
    }

    /// Numarayla birlikte yazilan sifre, kisi karsidaki adi onaylamadan gonderilmez.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn number_asks_before_password() {
        crate::dpi_aware();
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        let until = async |what: &str, ok: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !ok() { assert!(t.elapsed().as_secs() < 30, "{what}"); tokio::time::sleep(Duration::from_millis(20)).await; }
        };
        until("numara", &|| h.lock().code_ready).await;
        h.lock().unattended = Some("uzun bir sifre 42".into());
        let (name, num) = { let s = h.lock(); (s.my_name.clone(), s.code.clone()) };
        let go = || tokio::spawn(view(v.clone(), ve.clone(), Target::Code(num.clone()), "uzun bir sifre 42".into()));
        let t = go();
        until("soru", &|| v.lock().who.is_some()).await;
        assert_eq!(v.lock().who.as_ref().unwrap().name.as_deref(), Some(name.as_str()));
        tokio::time::sleep(Duration::from_secs(1)).await;
        let quiet = || { let s = h.lock(); s.host.is_none() && s.pending.is_none() && !s.host_busy };
        assert!(quiet(), "onaydan once ulasti");
        let _ = v.lock().who.as_mut().unwrap().reply.take().unwrap().send(false);
        t.await.unwrap();
        assert!(quiet());
        { let s = v.lock(); assert!(s.view_msg.as_deref() == Some("Bağlanmadın, şifren gönderilmedi.") && s.who.is_none()); }
        // Listemdeki biri cikarsa da sorulur: sifre baska arkadas icin yazilmis olabilir.
        v.lock().known.insert(he.id().to_z32(), Known { name: "Ev".into(), perm: Perm::default(), pass: None });
        let t = go();
        until("ikinci soru", &|| v.lock().who.is_some()).await;
        let _ = v.lock().who.as_mut().unwrap().reply.take().unwrap().send(true);
        until("sifreyle baglandi", &|| v.lock().view.is_some() && h.lock().host.is_some()).await;
        assert!(v.lock().who.is_none());
        t.abort();
    }

    async fn session(relay_only: bool) {
        crate::dpi_aware();
        let (h, he) = peer("Ev", relay_only).await;
        let (v, ve) = peer("Misafir", relay_only).await;
        let t = Instant::now();
        while !h.lock().code_ready {
            assert!(t.elapsed().as_secs() < 20, "numara yayinlanamadi");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let num = h.lock().code.clone();
        println!("numara {:?} sonra hazir", t.elapsed());
        let run = |t: Target| timeout(Duration::from_secs(60), view(v.clone(), ve.clone(), t, String::new()));
        let go = |c: &str| run(Target::Code(c.into()));
        let msg = || v.lock().view_msg.clone().unwrap_or_default();

        // Tanimadigi biri asil kimligi bilse de numarasiz giremez.
        run(Target::Known(he.id())).await.unwrap();
        assert!(msg().starts_with("Numara değişmiş"), "{}", msg());

        *h.auto.lock().unwrap() = Some(Decision::Reject);
        go(&num).await.unwrap();
        assert_eq!(msg(), "Karşı taraf bağlantıyı kabul etmedi.");
        assert_eq!(v.frames.load(SeqCst), 0);

        // Sadece izleme: goruntu gelir, fare/klavye uygulanmaz.
        *h.auto.lock().unwrap() = Some(Decision::ViewOnly);
        let t = tokio::spawn(view(v.clone(), ve.clone(), Target::Code(num.clone()), String::new()));
        let t0 = Instant::now();
        while v.frames.load(SeqCst) == 0 {
            assert!(t0.elapsed().as_secs() < 30, "goruntu gelmedi: {:?}", v.lock().view_msg);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        println!("ilk goruntu {:?}", t0.elapsed());
        let tx = v.lock().view.as_ref().unwrap().tx.clone();
        let before = INJECTED.load(SeqCst);
        let key = |down| ToHost::Key { vk: 65, scan: 30, ext: false, down };
        tx.send(key(true)).unwrap();
        tx.send(ToHost::MouseMove { x: 9, y: 9 }).unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(INJECTED.load(SeqCst), before, "izinsiz girdi uygulandi");
        // Isaret icin fare izni gerekmez ve hicbir yere basmaz; yagmur gibi yagdirilamaz.
        for kind in [crate::point::DOWN, crate::point::DRAG, crate::point::UP] {
            tx.send(ToHost::Point { kind, x: 100, y: 100 }).unwrap();
        }
        let marks = || crate::point::MARKS.lock().unwrap().clone();
        until("isaret", || marks().len() == 3).await;
        assert!(marks().iter().all(|m| m.0.starts_with("Misafir")), "{:?}", marks());
        assert_eq!(INJECTED.load(SeqCst), before, "isaret tiklamaya donustu");
        (0..3000).for_each(|_| tx.send(ToHost::Point { kind: 0, x: 1, y: 1 }).unwrap());
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(marks().len() < 400, "isaret yagmuru: {}", marks().len());
        let (hc, vc) = (h.lock().host.as_ref().unwrap().clip.clone(), v.lock().view.as_ref().unwrap().clip.clone());
        let text = |c: &Clip| c.fake.lock().unwrap().1.clone();
        let copy = |c: &Clip, t: &str| { let mut f = c.fake.lock().unwrap(); *f = (f.0 + 1, t.into()); };
        tx.send(ToHost::Clip("izinsiz".into())).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(text(&hc), "", "izinsiz pano yazildi");

        // Ev sahibi kontrolu acar; sonra kapatinca basili tus birakilir.
        h.lock().host.as_ref().unwrap().set_control(true);
        until("izin bildirimi", || v.lock().view.as_ref().unwrap().control).await;
        tx.send(key(true)).unwrap();
        until("tus", || INJECTED.load(SeqCst) == before + 1).await;
        // Sohbet iki yonde; iki taraf da ayni iki satiri gorur.
        tx.send(ToHost::Chat(" merhaba\n".into())).unwrap();
        h.lock().host.as_ref().unwrap().say.send((true, "selam".into())).unwrap();
        let (a, b) = (|| h.lock().host.as_ref().unwrap().talk.lock().unwrap().lines.to_vec(), || v.lock().view.as_ref().unwrap().talk.lines.to_vec());
        until("sohbet", || a().len() == 2 && b().len() == 2).await;
        let mut l: Vec<_> = a().into_iter().map(|l| (l.0, l.1)).collect();
        l.sort();
        assert_eq!(l, [("Ev".to_string(), "selam".to_string()), ("Misafir".into(), "merhaba".into())]);
        (0..40).for_each(|_| tx.send(ToHost::Chat("yagmur".into())).unwrap());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!((3..=8).contains(&a().len()), "sohbet yagmuru: {}", a().len());
        // Ortak pano: yapistirma, geri kopyalama, ev sahibinin kendi kopyasi.
        copy(&vc, "Türkçe metin ğüş");
        tx.send(ToHost::Clip(vc.for_paste().unwrap())).unwrap();
        until("pano gitti", || text(&hc) == "Türkçe metin ğüş").await;
        // Duz tus kopyalama sayilmaz, Ctrl+C sayilir.
        tx.send(key(true)).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        copy(&hc, "ev sahibi kopyaladi");
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(text(&vc), "Türkçe metin ğüş");
        for (vk, scan, down) in [(0x11, 0x1D, true), (0x43, 0x2E, true), (0x43, 0x2E, false), (0x11, 0x1D, false)] {
            tx.send(ToHost::Key { vk, scan, ext: false, down }).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        copy(&hc, "uzaktan kopyalandi");
        until("pano geldi", || text(&vc) == "uzaktan kopyalandi").await;
        tokio::time::sleep(Duration::from_millis(2200)).await;
        copy(&hc, "ev sahibinin ozel metni");
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(text(&vc), "uzaktan kopyalandi", "ev sahibinin kendi kopyasi sizdi");
        let before = INJECTED.load(SeqCst) - 1;
        h.lock().host.as_ref().unwrap().set_control(false);
        until("tus birakma", || INJECTED.load(SeqCst) == before + 2).await;

        let (f0, b0) = (v.frames.load(SeqCst), v.bytes.load(SeqCst));
        tokio::time::sleep(Duration::from_secs(8)).await;
        let conn = v.lock().view.as_ref().unwrap().conn.clone();
        println!("8 sn: {} kare, {} KB, dogrudan/gecikme {:?}", v.frames.load(SeqCst) - f0, (v.bytes.load(SeqCst) - b0) / 1024, link_info(&conn));

        let cost = v.lock().view.as_ref().unwrap().load;
        println!("masraf {cost:?}, cozme {} ms", v.dec_ms.load(SeqCst));
        assert!(cost.trip > 0);
        // Ev sahibi keser: iki taraf da temizlenir.
        h.lock().host.as_ref().unwrap().cut();
        let cut = Instant::now();
        timeout(Duration::from_secs(9), t).await.unwrap().unwrap();
        println!("kesildi haberi {:?}: {}", cut.elapsed(), msg());
        assert_eq!(msg(), "Bağlantı kapandı.");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(v.lock().view.is_none() && h.lock().host.is_none() && !h.lock().host_busy);
        let log: Vec<String> = h.log.get().unwrap().lines().into_iter().rev().map(|l| l.what).collect();
        println!("gecmis: {log:?}");
        assert!(log[0] == "Bağlanmak istedi, reddettin" && log[1] == "Sana bağlandı, sen onayladın · sadece izleme" && log[2..4] == ["Fare ve klavyeni kullanabiliyor", "Fare ve klavye izni bitti"] && log[4].starts_with("Ayrıldı") && log[4].ends_with("kullandı"), "{log:?}");

        // Artik taniniyor: numara degisse de isimden baglanabilir, ama yine sorulur.
        h.lock().known.insert(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm::default(), pass: None });
        h.renew_code();
        *h.auto.lock().unwrap() = Some(Decision::Reject);
        run(Target::Known(he.id())).await.unwrap();
        assert_eq!(msg(), "Karşı taraf bağlantıyı kabul etmedi.");

        // Eski numara artik calismaz.
        go(&num).await.unwrap();
        assert!(msg().starts_with("Bu numara bulunamadı"), "{}", msg());
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn session_direct() {
        session(false).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn session_relay() {
        session(true).await;
    }

    #[test]
    fn beat_keeps_its_place() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut b = Beat(t);
        // 10 ms is, 50 kare: 10 ms bekle. 25 ms suren is sonrakini kaydirmaz.
        assert_eq!(b.next(t + ms(10), 50.0), ms(10));
        assert_eq!(b.next(t + ms(45), 50.0), ms(0));
        assert_eq!(b.next(t + ms(50), 50.0), ms(10));
        // Uzun duraksamadan sonra birikmis kare firlatmaz.
        assert_eq!(b.next(t + ms(500), 50.0), ms(0));
        assert_eq!(b.next(t + ms(510), 50.0), ms(10));
    }

    #[test]
    fn password_rules() {
        let mut s = State::default();
        assert_eq!(s.check_password("a", "123456"), Ok(false), "kapaliyken sifre ise yaramaz, onay sorulur");
        s.unattended = Some("654321".into());
        assert_eq!(s.check_password("a", ""), Ok(false));
        for _ in 0..MAX_BAD_PASSWORD {
            assert!(s.check_password("a", "111111").is_err());
        }
        assert!(s.check_password("a", "654321").is_err(), "kilitliyken dogru sifre de gecmez");
        s.guess.until = Some(Instant::now());
        assert_eq!(s.check_password("a", "654321"), Ok(true));
    }

    #[test]
    fn own_password_works_only_for_its_owner() {
        let ids = [(); 3].map(|_| SecretKey::generate().public());
        let k = |p: Option<&str>| Known { name: "K".into(), pass: p.map(Into::into), ..Default::default() };
        let sh = Shared::default();
        let set = |a: Option<&str>, b: Option<&str>| sh.set_known([(ids[0].to_z32(), k(a)), (ids[1].to_z32(), k(b))].into());
        sh.lock().code = "111222333".into();
        sh.lock().unattended = Some("genel sifre 12".into());
        set(Some("mert"), Some("zeynep"));
        let go = |i: usize, p: &str| { let mut s = sh.lock(); s.host_busy = false; s.admit(ids[i], "111222333", p, false) };
        let ok = || Ok(Admit::Enter(Grant::of(Perm::default())));
        assert_eq!((go(0, "mert"), go(1, "zeynep"), go(2, "genel sifre 12")), (ok(), ok(), ok()));
        // Baskasinin sifresi gecmez, ozel sifresi olan genel sifreyle giremez, sifresiz gelen sorulur.
        assert!(go(1, "mert").is_err() && go(2, "mert").is_err() && go(0, "genel sifre 12").is_err());
        assert_eq!(go(0, ""), Ok(Admit::Ask));
        // Birinin yanlis denemeleri yalnizca kendisini kilitler.
        for _ in 0..MAX_BAD_PASSWORD { assert!(go(0, "x").is_err()); }
        assert!(go(0, "mert").is_err());
        assert_eq!((go(1, "zeynep"), go(2, "genel sifre 12")), (ok(), ok()));
        // Okunamayan kayit (bos): hicbir sifre gecmez, sifresiz gelen sorulur.
        set(Some(""), Some("zeynep"));
        assert!(go(0, "genel sifre 12").is_err() && go(0, " ").is_err());
        assert_eq!(go(0, ""), Ok(Admit::Ask));
        // Yeni sifre: eskisi gecmez, kilit kalkar. Kaldirilinca genel sifre gecerli olur.
        set(Some("yeni"), Some("zeynep"));
        assert_eq!(go(0, "yeni"), ok());
        assert!(go(0, "mert").is_err());
        set(None, None);
        assert_eq!((go(0, "genel sifre 12"), go(1, "genel sifre 12")), (ok(), ok()));
    }

    #[test]
    fn motion_switches_and_returns() {
        let mut m = Motion::new();
        let mut t = m.start;
        let mut sec = |new: u32, skipped: u32| {
            (0..new).for_each(|i| m.frame(i < skipped));
            t += Duration::from_secs(1);
            m.tick(t, false);
            m.on
        };
        let mut k = Motion::new();
        let on: Vec<bool> = (1..5).map(|i| { (0..30).for_each(|_| k.frame(false)); k.tick(k.start + Duration::from_secs(1), true); let _ = i; k.on }).collect();
        assert_eq!(on, [false, false, true, true], "ekran karti: uc saniye hareket");
        assert!(!sec(30, 2), "yazi yazarken net mod kalir");
        assert!(sec(30, 25), "oyunda video modu");
        assert!(sec(30, 0) && sec(2, 0) && sec(2, 0));
        assert!(!sec(2, 0), "durulunca net mod");
        assert_eq!((in_flight(false, 97, 30.0), in_flight(true, 97, 8.0), in_flight(false, 5, 60.0), in_flight(false, 900, 60.0)), (5, 3, 3, 14));
    }

    #[test]
    fn bad_ack_is_ignored() {
        let f = Flow::default();
        f.sent.lock().unwrap().extend([(1, Instant::now()), (2, Instant::now())]);
        f.ack(99);
        assert_eq!((f.acked.load(SeqCst), f.sent.lock().unwrap().len()), (0, 2));
        f.ack(2);
        assert_eq!((f.acked.load(SeqCst), f.sent.lock().unwrap().len()), (2, 0));
    }

    #[test]
    fn who_gets_in() {
        let (id, other) = (SecretKey::generate().public(), SecretKey::generate().public());
        let new = || State { code: "111222333".into(), ..Default::default() };
        let with = |perm: Perm| { let mut s = new(); s.known.insert(id.to_z32(), Known { name: "K".into(), perm, pass: None }); s };
        // Tanimayan: numara sart, her zaman sorulur.
        assert!(new().admit(id, "", "", false).is_err() && new().admit(id, "999999999", "", false).is_err());
        assert_eq!(new().admit(id, "111222333", "", false), Ok(Admit::Ask));
        for i in 0..8u8 {
            let p = |mode| Perm { mode, control: i & 1 != 0, clip: i & 2 != 0, sound: i & 4 != 0, record: if i & 1 != 0 { Rec::Allow } else { Rec::Ask } };
            // Engelli: dogru numara ve sifre de ise yaramaz.
            let mut s = with(p(Mode::Block));
            s.unattended = Some("123456".into());
            assert!(s.admit(id, "", "", false).is_err() && s.admit(id, "111222333", "123456", false).is_err());
            assert_eq!(with(p(Mode::Ask)).admit(id, "", "", false), Ok(Admit::Ask));
            assert_eq!(with(p(Mode::Auto)).admit(id, "", "", false), Ok(Admit::Enter(Grant::of(p(Mode::Auto)))));
            // Baskasinin otomatik izni bana gecmez; kapali izin sifreyle de acilmaz.
            assert!(with(p(Mode::Auto)).admit(other, "", "", false).is_err());
            let mut s = with(p(Mode::Ask));
            s.unattended = Some("123456".into());
            assert_eq!(s.admit(id, "", "123456", false), Ok(Admit::Enter(Grant::of(p(Mode::Ask)))));
        }
        // Geri donus hakki: yalnizca o kimlik, suresi icinde, bir kez.
        let g = Grant { control: true, clip: false, sound: false, record: false };
        let t = |left: i64| Some(Ticket { id, grant: g, until: if left > 0 { Instant::now() + Duration::from_secs(9) } else { Instant::now() }, name: None });
        let mut s = State { ticket: t(1), ..new() };
        assert!(s.admit(other, "", "", true).is_err());
        assert_eq!(s.admit(id, "", "", true), Ok(Admit::Back(g)));
        s.host_busy = false;
        assert!(s.admit(id, "", "", true).is_err());
        assert!(State { ticket: t(0), ..new() }.admit(id, "", "", true).is_err());
        assert!(with(Perm::default()).admit(id, "", "", true).is_err(), "hak yoksa kopma sonrasi onay penceresi acilmaz");
        // Geri donus hakki yokken "yeniden baglaniyorum" demek bir sey kazandirmaz: asil yoldan girmis sayilir.
        let auto = Perm { mode: Mode::Auto, ..Default::default() };
        assert_eq!(with(auto).admit(id, "", "", true), Ok(Admit::Enter(Grant::of(auto))));
        let mut s = with(Perm::default());
        s.unattended = Some("123456".into());
        assert!(s.admit(id, "", "000000", true).is_err());
        assert_eq!(s.admit(id, "", "123456", true), Ok(Admit::Enter(Grant::of(Perm::default()))));
    }

    /// Yayin modu ve kaydin baglantiya etkisi. Birinci ekranda hareket (oyun, video) olmali.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn watch_mode_and_recording_cost() {
        crate::dpi_aware();
        let cpu = || unsafe {
            use windows::Win32::{Foundation::FILETIME, System::Threading::*};
            let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap();
            let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
            f(k) + f(u)
        };
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        h.set_known([(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm { mode: Mode::Auto, control: false, record: Rec::Allow, ..Default::default() }, pass: None })].into());
        let t = tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), String::new()));
        until("goruntu", || v.frames.load(SeqCst) > 0).await;
        until("kayit izni hazir", || v.lock().view.as_ref().is_some_and(|v| v.record)).await;
        let tx = v.lock().view.as_ref().unwrap().tx.clone();
        let screen = capture::monitors()[0].id;
        // Kayit sirayla acilip kapanir: ekrandaki hareketin degismesi kayit etkisi sanilmasin.
        for (what, warm) in [("otomatik", 2), ("yayin", 4), ("izleyen kaydediyor", 1), ("yayin", 1), ("izleyen kaydediyor", 1), ("yayin", 1), ("izleyen kaydediyor", 1), ("yayin", 1), ("ev sahibi kaydediyor", 3)] {
            match what {
                "yayin" => { tx.send(ToHost::Quality(WATCH)).unwrap(); v.reel.stop() }
                "izleyen kaydediyor" => v.reel_start(),
                "ev sahibi kaydediyor" => h.rec.start(screen, || {}),
                _ => {}
            }
            tokio::time::sleep(Duration::from_secs(warm)).await;
            let (f, b, c, t0) = (v.frames.load(SeqCst), v.bytes.load(SeqCst), cpu(), Instant::now());
            tokio::time::sleep(Duration::from_secs(4)).await;
            let s = t0.elapsed().as_secs_f64();
            let size = v.frame.lock().unwrap().as_ref().map(|f| f.img.resolution());
            println!("{what}: {:.0} kare/sn, {:.1} Mbit, {size:?}, iki taraf birlikte islemci %{:.0} (tek cekirdek), {:?}, cozme {} ms", (v.frames.load(SeqCst) - f) as f64 / s,
                (v.bytes.load(SeqCst) - b) as f64 * 8.0 / s / 1e6, (cpu() - c) / s * 100.0, v.lock().view.as_ref().unwrap().load, v.dec_ms.load(SeqCst));
        }
        t.abort();
    }

    /// Arka plandaki telefon: ust uste bildirmek sureyi uzatmaz, suresi dolan bekletilmez, donunce uyku gecikme sayilmaz.
    #[test]
    fn away_phone_cannot_stay_forever() {
        let (a, f) = (Mutex::new(None), Flow::default());
        nap(&a, &f, 60);
        let first = *a.lock().unwrap();
        nap(&a, &f, u16::MAX);
        assert!(*a.lock().unwrap() == first && f.away() && !overslept(&a));
        *a.lock().unwrap() = Some(Instant::now() - Duration::from_secs(5));
        assert!(!overslept(&a));
        *a.lock().unwrap() = Some(Instant::now() - Duration::from_secs(11));
        assert!(overslept(&a));
        f.sent.lock().unwrap().push_back((1, Instant::now() - Duration::from_secs(60)));
        assert!(f.oldest().is_none());
        nap(&a, &f, 0);
        assert!(!overslept(&a) && !f.away() && f.oldest().unwrap() < Duration::from_secs(1));
        f.ack(1);
        assert!(f.acked() == 1 && f.delay() < 1000);
    }

    #[test]
    fn ticket_follows_permission_changes() {
        let sh = Shared::default();
        let id = SecretKey::generate().public();
        let map = |p: Option<Perm>| p.map(|perm| (id.to_z32(), Known { name: "K".into(), perm, pass: None })).into_iter().collect::<HashMap<_, _>>();
        let all = Perm { mode: Mode::Auto, control: true, clip: true, sound: true, record: Rec::Ask };
        let grant = Grant { control: true, clip: true, sound: false, record: true };
        let reset = || { sh.set_known(map(Some(all))); sh.lock().ticket = Some(Ticket { id, grant, until: Instant::now() + RESUME, name: None }); };
        reset();
        sh.set_known(map(Some(all)));
        assert_eq!(sh.lock().ticket.as_ref().unwrap().grant, grant, "degisiklik yoksa ayni kalir");
        sh.set_known(map(Some(Perm { control: false, ..all })));
        assert!(!sh.lock().ticket.as_ref().unwrap().grant.control);
        sh.set_known(map(Some(all)));
        assert!(!sh.lock().ticket.as_ref().unwrap().grant.control, "artirma suren oturuma gecmez");
        reset();
        sh.set_known(map(Some(Perm { mode: Mode::Block, ..all })));
        assert!(sh.lock().ticket.is_none());
        reset();
        sh.set_known(map(None));
        assert!(sh.lock().ticket.is_none());
    }

    /// Kopunca kendiliginden donus, yetki kisma, engelleme.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn reconnect_and_permissions() {
        crate::dpi_aware();
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        let allow = |perm: Perm| h.set_known([(ve.id().to_z32(), Known { name: "Misafir".into(), perm, pass: None })].into());
        let auto = Perm { mode: Mode::Auto, ..Default::default() };
        let go = |v: &Arc<Shared>, resume_from: Option<()>| {
            let _ = resume_from;
            v.frames.store(0, SeqCst);
            tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), String::new()))
        };
        let conn = || h.lock().host.as_ref().map(|x| x.conn.stable_id());
        allow(auto);
        let t = go(&v, None);
        until("otomatik kabul", || v.frames.load(SeqCst) > 0).await;
        // Onay gerektirecek sekilde degistir: suren oturum bozulmaz, kopunca da geri donulur.
        allow(Perm::default());
        for who in ["ev sahibi", "izleyen"] {
            let old = conn();
            v.frames.store(0, SeqCst);
            let c = if who == "izleyen" { v.lock().view.as_ref().unwrap().conn.clone() } else { h.lock().host.as_ref().unwrap().conn.clone() };
            c.close(LOST.into(), b"deneme");
            drop(c);
            // Yerelde kapatan taraf "ben kestim" sayar; kopma karsi tarafta gorulur.
            if who == "izleyen" {
                until("izleyen kapatti", || v.lock().view.is_none()).await;
                break;
            }
            until("yeniden baglandi", || conn().is_some() && conn() != old && v.frames.load(SeqCst) > 0).await;
            assert!(h.lock().pending.is_none() && v.lock().view.as_ref().unwrap().control);
        }
        t.await.unwrap();
        // Eski baglanti sunucuda takili gorunurken ayni kisi donerse devralir.
        allow(auto);
        until("bosaldi", || !h.lock().host_busy).await;
        let t = go(&v, None);
        until("goruntu", || v.frames.load(SeqCst) > 0).await;
        let old = conn();
        let v2 = Arc::new(Shared::default());
        let r = {
            let (v2, ve, id) = (v2.clone(), ve.clone(), he.id());
            tokio::spawn(async move { let _ = view_inner(&v2, &ve, &Target::Known(id), "", true, &mut None).await; })
        };
        until("devraldi", || conn().is_some() && conn() != old).await;
        // Eskisi kapanmazsa o da geri donup yeniyi dusurur; gercekte iki PC ayni kimligi tasimaz.
        t.abort();
        until("devralan goruyor", || v2.frames.load(SeqCst) > 0).await;
        // Ses: izin yokken istense de gelmez; verilince gelir, geri alininca kesilir.
        let tx = v2.lock().view.as_ref().unwrap().tx.clone();
        tx.send(ToHost::Sound(true)).unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(v2.sounds.load(SeqCst), 0, "izinsiz ses gitti");
        h.lock().host.as_ref().unwrap().sound.store(true, SeqCst);
        until("ses geldi", || v2.sounds.load(SeqCst) > 5 && v2.lock().view.as_ref().unwrap().sound).await;
        allow(Perm { sound: true, ..auto });
        allow(auto);
        until("ses kesildi", || !v2.lock().view.as_ref().unwrap().sound).await;
        let n = v2.sounds.load(SeqCst);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(v2.sounds.load(SeqCst) <= n + 2);
        // Kayit izni: kapali baslar, acilinca goruntu birikir, kapatilinca biriken silinir.
        assert!(!v2.lock().view.as_ref().unwrap().record);
        h.lock().host.as_ref().unwrap().record.store(true, SeqCst);
        until("kayit izni geldi", || v2.lock().view.as_ref().unwrap().record).await;
        v2.reel_start();
        assert!(v2.reel.on());
        until("goruntu birikti", || v2.reel.look().seconds >= 1).await;
        h.lock().host.as_ref().unwrap().record.store(false, SeqCst);
        until("biriken silindi", || !v2.reel.on() && v2.reel.look().seconds == 0).await;
        v2.reel_start();
        assert!(!v2.reel.on(), "izinsiz kayit basladi");
        // Istek: ev sahibi reddeder, sonra kabul eder; kabul edilince kayit kendiliginden baslar.
        let asked = || v2.lock().view.as_ref().unwrap().asked;
        let answer = |yes| h.lock().host.as_ref().unwrap().answer(yes);
        let ask = || { v2.lock().view.as_mut().unwrap().asked = Asked::Waiting; tx.send(ToHost::AskRecord).unwrap() };
        let waits = || h.lock().host.as_ref().unwrap().ask.pending().is_some();
        ask();
        until("istek geldi", waits).await;
        answer(false);
        until("ret geldi", || matches!(asked(), Asked::Refused(_))).await;
        ask();
        until("ust uste istek geri cevrildi", || matches!(asked(), Asked::Refused(_))).await;
        assert!(!waits() && !v2.reel.on());
        tokio::time::sleep(Duration::from_secs(10)).await;
        ask();
        until("yeniden istek", waits).await;
        answer(true);
        until("kayit basladi", || v2.reel.on() && !waits()).await;
        // Istek beklerken "asla" secilirse acik kalan pencereden izin verilemez.
        tokio::time::sleep(Duration::from_secs(10)).await;
        h.lock().host.as_ref().unwrap().record.store(false, SeqCst);
        until("izin geri alindi", || !v2.reel.on()).await;
        ask();
        until("ucuncu istek", waits).await;
        allow(Perm { record: Rec::Never, ..auto });
        until("bekleyen istek dustu", || matches!(asked(), Asked::Refused(_))).await;
        answer(true);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!h.lock().host.as_ref().unwrap().record.load(SeqCst) && !v2.reel.on(), "gecersiz istege izin verildi");
        allow(auto);
        h.lock().host.as_ref().unwrap().record.store(true, SeqCst);
        until("izin var", || v2.lock().view.as_ref().unwrap().record).await;
        ask();
        until("izin varken istenince hemen baslar", || v2.reel.on() && asked() == Asked::No).await;
        // Kisiye "asla" denince suren kayit da biter, istek bana hic gelmez.
        allow(Perm { record: Rec::Never, ..auto });
        until("asla: kayit bitti", || !v2.reel.on()).await;
        ask();
        until("asla: geri cevrildi", || matches!(asked(), Asked::Refused(_))).await;
        assert!(!waits());
        // Kisma aninda, engelleme aninda.
        allow(Perm { control: false, ..auto });
        until("kontrol alindi", || v2.lock().view.as_ref().is_some_and(|v| !v.control)).await;
        allow(Perm { mode: Mode::Block, ..auto });
        until("engellenince kesildi", || h.lock().host.is_none() && v2.lock().view.is_none()).await;
        assert!(h.lock().ticket.is_none());
        let _ = r.await;
        go(&v, None).await.unwrap();
        assert_eq!(v.lock().view_msg.as_deref(), Some("Karşı taraf bağlantını kabul etmiyor."));
    }

    /// Otomatik kabulde "Baglan"dan ilk goruntuye kadar gecen sure.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn first_picture() {
        crate::dpi_aware();
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        h.lock().known.insert(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm { mode: Mode::Auto, ..Default::default() }, pass: None });
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_secs(6)).await;
            v.frames.store(0, SeqCst);
            let t0 = Instant::now();
            let t = tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), String::new()));
            until("ilk goruntu", || v.frames.load(SeqCst) > 0).await;
            let conn = v.lock().view.as_ref().unwrap().conn.clone();
            while !link_info(&conn).is_some_and(|l| l.0) && t0.elapsed().as_secs() < 10 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            println!("dogrudan yol {:?}", t0.elapsed());
            drop(conn);
            h.lock().host.as_ref().unwrap().cut();
            t.await.unwrap();
        }
    }

    /// Kimse onaylamadan: yalnizca acikken ve dogru sifreyle.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn unattended() {
        crate::dpi_aware();
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        h.lock().known.insert(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm::default(), pass: None });
        let go = |p: &str| tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), p.into()));
        let t = go("654321");
        until("kapaliyken onay soruldu", || h.lock().pending.is_some()).await;
        t.abort();
        until("istek iptal", || !h.lock().host_busy).await;
        h.lock().unattended = Some("654321".into());
        go("000000").await.unwrap();
        assert_eq!(v.lock().view_msg.as_deref(), Some("Şifre yanlış."));
        let t = go("654321");
        until("onaysiz goruntu", || v.frames.load(SeqCst) > 0).await;
        assert!(h.lock().pending.is_none() && h.lock().host.is_some());
        // Iptal: iki tarafta da iz kalmaz, eski kare sonradan gelmez.
        t.abort();
        until("temizlik", || h.lock().host.is_none() && v.lock().view.is_none()).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(v.frame.lock().unwrap().is_none());
    }

    /// Telefon cekirdegi (mobil/cekirdek) gercek bir oturumda: numarayla bulur, sifreyle girer, izler, yazar.
    /// Once orada `cargo build --release --example izle`; yolu CEMO_IZLE ile verilir.
    /// Sel gibi gelen tepkinin cogu islenmez; duran kisinin hakki yeniden dolar.
    #[test]
    fn mood_pace_holds() {
        let mut p = Pace::moods();
        let n = (0..500).filter(|_| p.ok()).count();
        assert!((5..=8).contains(&n), "{n}");
        p.1 = p.1.checked_sub(Duration::from_secs(10)).expect("bilgisayar yeni acildi");
        let n = (0..500).filter(|_| p.ok()).count();
        assert!((20..=25).contains(&n), "{n}");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn approval_picks_control() {
        crate::dpi_aware();
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        let known = |control| [(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm { control, ..Default::default() }, pass: None })].into();
        // (ilk soruda verilen yanit, Yetkiler'de kontrol acik mi, beklenen)
        for (d, perm, want) in [(Decision::Control, true, true), (Decision::ViewOnly, true, false), (Decision::Control, false, false)] {
            *h.auto.lock().unwrap() = Some(d);
            h.set_known(known(perm));
            let t = tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), String::new()));
            until("baglandi", || v.lock().view.is_some() && h.lock().host.is_some()).await;
            tokio::time::sleep(Duration::from_millis(400)).await;
            let (there, here) = (h.lock().host.as_ref().unwrap().control.load(SeqCst), v.lock().view.as_ref().unwrap().control);
            assert!(there == want && here == want, "{d:?} {perm}: {there} {here}");
            v.lock().view.as_ref().unwrap().conn.close(0u8.into(), b"kesildi");
            t.await.unwrap();
            until("ayrildi", || h.lock().host.is_none()).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn control_is_asked_for() {
        crate::dpi_aware();
        let (h, he) = peer("Ev", false).await;
        let (v, ve) = peer("Misafir", false).await;
        *h.auto.lock().unwrap() = Some(Decision::ViewOnly);
        h.set_known([(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm::default(), pass: None })].into());
        let t = tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), String::new()));
        until("baglandi", || v.lock().view.is_some() && h.lock().host.is_some()).await;
        let may = || h.lock().host.as_ref().unwrap().control.load(SeqCst);
        let (want, mine) = (|| v.lock().view.as_ref().unwrap().want, || v.lock().view.as_ref().unwrap().control);
        assert!(!may() && !mine() && v.lock().view.as_ref().unwrap().caps & CAP_ASK != 0);
        let ask = || { let mut s = v.lock(); let x = s.view.as_mut().unwrap(); x.want = Asked::Waiting; x.tx.send(ToHost::AskControl).unwrap() };
        let waits = || h.lock().host.as_ref().unwrap().ask_control.pending().is_some();
        let answer = |y| h.lock().host.as_ref().unwrap().answer_control(y);
        answer(true);
        assert!(!may(), "istek yokken izin verildi");
        ask();
        until("istek", waits).await;
        assert!(!may());
        answer(false);
        until("ret", || matches!(want(), Asked::Refused(_))).await;
        ask();
        until("ust uste istek sessizce geri", || matches!(want(), Asked::Refused(_))).await;
        assert!(!waits() && !may());
        tokio::time::sleep(Duration::from_secs(10)).await;
        ask();
        until("yeniden istek", waits).await;
        answer(true);
        until("kontrol geldi", || mine() && want() == Asked::No).await;
        // Kuyruktaki tuslar: izin kapatilip hemen acilsa bile eskiler uygulanmaz.
        let text = || v.lock().view.as_ref().unwrap().tx.send(ToHost::Text("1".repeat(32))).unwrap();
        let typed = || crate::input::INJECTED.load(SeqCst);
        for _ in 0..6 { text(); }
        until("yazmaya basladi", || typed() > 2).await;
        {
            let s = h.lock();
            let x = s.host.as_ref().unwrap();
            x.set_control(false);
            x.set_control(true);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        let n = typed();
        assert!(n < 64, "{n}");
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(typed(), n, "iptal edilen izinle yazmaya devam etti");
        // "Hepsini birak" gelince sira beklemeden biter: 3 x 32 harf normalde 6 sn surer.
        for _ in 0..3 { text(); }
        v.lock().view.as_ref().unwrap().tx.send(ToHost::ReleaseAll).unwrap();
        let t0 = Instant::now();
        until("hepsi yazildi", || typed() >= n + 3).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let all = typed() - n;
        assert!((all == 3 || all >= 3 * 64) && t0.elapsed() < Duration::from_secs(2), "{all} {:?}", t0.elapsed());
        // Geri alinir; sonra izin Yetkiler'den kapatilir, istek hic sorulmaz.
        h.lock().host.as_ref().unwrap().set_control(false);
        until("geri alindi", || !mine()).await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        h.set_known([(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm::default(), pass: None })].into());
        ask();
        until("bekleyen istek", waits).await;
        h.set_known([(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm { control: false, ..Default::default() }, pass: None })].into());
        until("yetki kalkinca istek dustu", || matches!(want(), Asked::Refused(_)) && !waits()).await;
        answer(true);
        assert!(!may(), "dusen istege izin verildi");
        tokio::time::sleep(Duration::from_secs(10)).await;
        ask();
        until("kapaliyken sorulmaz", || matches!(want(), Asked::Refused(_))).await;
        assert!(!waits());
        v.lock().view.as_ref().unwrap().conn.close(0u8.into(), b"kesildi");
        t.await.unwrap();
    }

    /// Sekmeler: ayni anda iki bilgisayar. Arkadaki goruntu almaz ama kopmaz, one gelince surer; biri kapaninca oteki etkilenmez.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn two_at_once() {
        crate::dpi_aware();
        let ((h1, e1), (h2, e2), (v, ve)) = tokio::join!(peer("Ali", false), peer("Banu", false), peer("Misafir", false));
        let auto = Perm { mode: Mode::Auto, clip: true, ..Default::default() };
        for h in [&h1, &h2] {
            h.set_known([(ve.id().to_z32(), Known { name: "Misafir".into(), perm: auto, pass: None })].into());
        }
        let (a, b) = (v.tab(), v.tab());
        let go = |t: &Arc<Shared>, id| {
            let (live, t, ep) = (v.watch(), t.clone(), ve.clone());
            tokio::spawn(async move { let _live = live; view(t, ep, Target::Known(id), String::new()).await })
        };
        let ta = go(&a, e1.id());
        until("ilk baglanti", || a.frames.load(SeqCst) > 0).await;
        let tb = go(&b, e2.id());
        until("ikinci baglanti", || b.frames.load(SeqCst) > 0).await;
        assert!(a.lock().view.is_some() && b.lock().view.is_some() && v.watches() == 2 && v.lock().view.is_none());
        // Ayni bilgisayar ikinci bir sekmede acilamaz, ilk baglanti da bozulmaz.
        let c = v.tab();
        go(&c, e1.id()).await.unwrap();
        assert!(c.lock().view_msg.as_deref().unwrap().contains("başka bir sekmede") && a.lock().view.is_some() && v.watches() == 2);

        // Ilk sekme arkaya gecer: kare gelmez, baglanti surer; ikincisi etkilenmez.
        let (ca, tx) = { let s = a.lock(); let w = s.view.as_ref().unwrap(); (w.conn.stable_id(), w.tx.clone()) };
        assert!(a.lock().view.as_ref().unwrap().caps & CAP_PAUSE != 0);
        a.set_front(false);
        tx.send(ToHost::Pause(true)).unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        let n = |s: &Shared| (s.frames.load(SeqCst), s.bytes.load(SeqCst));
        let (a0, b0) = (n(&a), n(&b));
        tokio::time::sleep(Duration::from_secs(12)).await; // baglanti kopma suresinden (10 sn) uzun
        let (a1, b1) = (n(&a), n(&b));
        println!("12 sn: arkadaki {} kare {} bayt, ondeki {} kare {} bayt", a1.0 - a0.0, a1.1 - a0.1, b1.0 - b0.0, b1.1 - b0.1);
        assert!(a1 == a0 && b1.0 > b0.0);
        assert!(a.lock().view.as_ref().is_some_and(|w| w.conn.stable_id() == ca) && h1.lock().host.is_some());
        // Arkadayken sohbet gelir; karsinin kopyaladigi metin panoma yazilmaz, ondekininki yazilabilir.
        h1.lock().host.as_ref().unwrap().say.send((true, "bakar misin".into())).unwrap();
        until("arkadaki sohbet", || a.lock().view.as_ref().unwrap().talk.total > 0).await;
        assert!(!a.clip_wanted() && b.clip_wanted());
        *a.used.lock().unwrap() = Some(Instant::now()); // az once kullanilmis olsa da
        assert!(!a.clip_wanted());
        // Tus yalnizca gonderildigi bilgisayara gider: fare izni birinde kapaliyken otekine dokunmaz.
        h2.lock().host.as_ref().unwrap().set_control(false);
        until("yalnizca ikincinin izni kalkti", || !b.lock().view.as_ref().unwrap().control).await;
        assert!(a.lock().view.as_ref().unwrap().control);

        // One gelince tam kareyle hemen surer, duraklama gecikme sayilmaz.
        a.set_front(true);
        let t = Instant::now();
        tx.send(ToHost::Pause(false)).unwrap();
        until("one gelince goruntu", || n(&a).0 > a1.0).await;
        println!("one gelen sekmenin ilk karesi: {} ms", t.elapsed().as_millis());
        assert!(t.elapsed() < Duration::from_secs(2));

        // Birini kapatinca oteki surer, kapanan bilgisayar yeniden acilabilir.
        b.lock().view.as_ref().unwrap().conn.close(0u8.into(), b"kesildi");
        tb.await.unwrap();
        assert!(v.watches() == 1 && a.lock().view.as_ref().unwrap().conn.stable_id() == ca);
        until("ikinci bilgisayar bosaldi", || !h2.lock().host_busy).await;
        let (d, n0) = (v.tab(), n(&a).0);
        let td = go(&d, e2.id());
        until("yeniden acildi", || d.frames.load(SeqCst) > 0).await;
        until("ilk sekme hala akiyor", || n(&a).0 > n0).await;
        // Sekme tam baglanti koparken kapatildi: arkada gorunmeden yeniden baglanilmaz.
        d.over.store(true, SeqCst);
        h2.lock().host.as_ref().unwrap().conn.close(LOST.into(), b"koptu");
        timeout(Duration::from_secs(4), td).await.expect("kapanan sekme yeniden baglaniyor").unwrap();
        assert!(d.lock().view.is_none() && v.watches() == 1);
        // Baglanti kurulurken kapatildi (arayuzun yaptigi sirayla): goruntu hic acik kalmaz.
        for ms in [5, 60, 250] {
            until("ikinci bilgisayar yine bosaldi", || !h2.lock().host_busy).await;
            let f = v.tab();
            let tf = go(&f, e2.id());
            tokio::time::sleep(Duration::from_millis(ms)).await;
            f.over.store(true, SeqCst);
            if let Some(w) = &f.lock().view { w.conn.close(0u8.into(), b"kesildi") }
            timeout(Duration::from_secs(8), tf).await.expect("kapanan sekme acik kaldi").unwrap();
            assert!(f.lock().view.is_none() && v.watches() == 1);
        }
        a.lock().view.as_ref().unwrap().conn.close(0u8.into(), b"kesildi");
        ta.await.unwrap();
        assert!(v.watches() == 0 && v.peers.lock().unwrap().is_empty());
    }

    /// Telefon cekirdegi gercek bir oturuma baglanir. CEMO_IZLE: derlenmis ornek programin yolu.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn phone_core_watches() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev", false).await;
        h.lock().unattended = Some("654321".into());
        until("numara hazir", || h.lock().code_ready).await;
        let (exe, num) = (std::env::var("CEMO_IZLE").unwrap(), h.lock().code.clone());
        let wrong = { let (e, n) = (exe.clone(), num.clone()); tokio::task::spawn_blocking(move || std::process::Command::new(e).args([&n, "111111", "1"]).output().unwrap()).await.unwrap() };
        assert!(String::from_utf8_lossy(&wrong.stdout).contains("Şifre yanlış"), "{}", String::from_utf8_lossy(&wrong.stdout));
        // Ada "hayir" denirse sifre hic gitmez.
        let no = { let (e, n) = (exe.clone(), num.clone()); tokio::task::spawn_blocking(move || std::process::Command::new(e).args([&n, "654321", "1", "hayir"]).output().unwrap()).await.unwrap() };
        let no = String::from_utf8_lossy(&no.stdout).into_owned();
        assert!(no.contains("SORU") && no.contains("Ev") && no.contains("şifren gönderilmedi"), "{no}");
        assert!(h.lock().host.is_none());
        let run = tokio::task::spawn_blocking(move || std::process::Command::new(exe).args([&num, "654321", "12"]).output().unwrap());
        until("telefon iceride", || h.lock().host.is_some()).await;
        h.lock().host.as_ref().unwrap().sound.store(true, SeqCst);
        until("telefonun yazisi geldi", || h.lock().host.as_ref().is_some_and(|x| x.talk.lock().unwrap().lines.iter().any(|l| l.1 == "selam"))).await;
        // PC yanit alamayinca "koptu" diye kapatir: telefon bitti sanmaz, sormadan doner.
        let old = h.lock().host.as_ref().unwrap().conn.clone();
        old.close(LOST.into(), b"deneme");
        let (t, back) = (Instant::now(), || h.lock().host.as_ref().is_some_and(|x| x.conn.stable_id() != old.stable_id()));
        while !back() && t.elapsed().as_secs() < 10 { tokio::time::sleep(Duration::from_millis(5)).await }
        if !back() {
            // Telefonun o sirada ne yaptigi gorunsun.
            let o = run.await.unwrap();
            panic!("telefon 10 sn icinde geri donmedi\n{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        }
        println!("telefon geri dondu: {:?}", t.elapsed());
        assert!(h.lock().pending.is_none());
        h.lock().host.as_ref().unwrap().sound.store(true, SeqCst);
        let o = run.await.unwrap();
        println!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success());
        assert!(!String::from_utf8_lossy(&o.stdout).contains("ses parcasi 0\n") && String::from_utf8_lossy(&o.stdout).contains("ses parcasi"), "telefona ses gelmedi");
        println!("en uzun sessizlik {} ms", SILENCE.load(SeqCst));
        assert!(SILENCE.load(SeqCst) > 8000, "arka planda ses gonderildi");
        until("ayrildi", || h.lock().host.is_none()).await;
    }

    /// Telefondan kontrol: izin yokken hicbir girdi uygulanmaz, istenir, verilince hepsi sayisi sayisina gelir.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn phone_controls() {
        use std::{io::{BufRead, Write}, process::{Command, Stdio}};
        use crate::input::INJECTED;
        crate::dpi_aware();
        let (h, _he) = peer("Ev", false).await;
        *h.auto.lock().unwrap() = Some(Decision::ViewOnly);
        until("numara hazir", || h.lock().code_ready).await;
        let num = h.lock().code.clone();
        let mut c = Command::new(std::env::var("CEMO_IZLE").unwrap()).args([&num, "", "1"]).env("CEMO_KONTROL", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (mut to, out) = (c.stdin.take().unwrap(), c.stdout.take().unwrap());
        let said = Arc::new(Mutex::new(String::new()));
        let s2 = said.clone();
        std::thread::spawn(move || for l in std::io::BufReader::new(out).lines().map_while(|l| l.ok()) { println!("  telefon: {l}"); *s2.lock().unwrap() += &l; });
        let has = |w: &str| said.lock().unwrap().contains(w);
        until("izinsiz denedi", || has("IZINSIZ")).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(INJECTED.load(SeqCst), 0, "izinsiz girdi uygulandi");
        to.write_all(b"\n").unwrap();
        until("istek geldi", || h.lock().host.as_ref().is_some_and(|x| x.ask_control.pending().is_some())).await;
        h.lock().host.as_ref().unwrap().answer_control(true);
        tokio::time::sleep(Duration::from_millis(700)).await;
        to.write_all(b"\n").unwrap();
        until("yolladi", || has("YOLLANDI")).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        // konum 1, tiklama 2, teker 1, uc harf 6, Esc 2, Ctrl+C 4, Ctrl+A 4, tek "a" 2; buyuk harf gercek tusla yazilirsa Shift 2
        let n = INJECTED.load(SeqCst);
        assert!(n == 22 || n == 24, "{n}");
        to.write_all(b"\n").unwrap();
        until("surukledi", || has("SURUKLENDI")).await;
        // tik 2, bas 1, oynat 1, birak 1, Ctrl+C 4
        until("surukleme geldi", || INJECTED.load(SeqCst) == n + 9).await;
        let clip = h.lock().host.as_ref().unwrap().clip.clone();
        *clip.fake.lock().unwrap() = (1, "karşıdan".into());
        to.write_all(b"\n").unwrap();
        until("pano gitti geldi", || has("YAPISTI")).await;
        until("yapistirdi", || INJECTED.load(SeqCst) == n + 13).await;
        assert_eq!(clip.fake.lock().unwrap().1, "telefondan\nçok satır");
        // Istemeden kopyalanan telefona alinmaz; bunu telefon tarafi denetler.
        to.write_all(b"\n").unwrap();
        until("alta atildi", || has("ALTTA")).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(INJECTED.load(SeqCst), n + 15, "basili dugme birakilmadi ya da arka plandan girdi geldi");
        to.write_all(b"\n").unwrap();
        until("ayrildi", || h.lock().host.is_none()).await;
        assert!(c.wait().unwrap().success());
    }

    /// Telefon uygulamayi dondurur, baglanti kopar: PC bekler ve sormadan geri alir. Bekleme birakilirsa almaz.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn phone_sleeps_and_returns() {
        use std::{io::{BufRead, Write}, os::windows::io::AsRawHandle, process::{Command, Stdio}};
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtSuspendProcess(h: *mut core::ffi::c_void) -> i32;
            fn NtResumeProcess(h: *mut core::ffi::c_void) -> i32;
        }
        crate::dpi_aware();
        let (h, _he) = peer("Ev", false).await;
        *h.auto.lock().unwrap() = Some(Decision::ViewOnly);
        until("numara hazir", || h.lock().code_ready).await;
        let num = h.lock().code.clone();
        let mut c = Command::new(std::env::var("CEMO_IZLE").unwrap()).args([&num, "", "1"]).env("CEMO_UYKU", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (mut to, out) = (c.stdin.take().unwrap(), c.stdout.take().unwrap());
        let said = Arc::new(Mutex::new(String::new()));
        let s2 = said.clone();
        std::thread::spawn(move || for l in std::io::BufReader::new(out).lines().map_while(|l| l.ok()) { println!("  telefon: {l}"); *s2.lock().unwrap() += &l; });
        until("uyudu", || said.lock().unwrap().contains("UYUDU")).await;
        *h.auto.lock().unwrap() = None;
        unsafe { NtSuspendProcess(c.as_raw_handle()) };
        tokio::time::sleep(Duration::from_secs(7)).await;
        until("PC koptugunu gordu", || h.lock().host.is_none() && h.lock().ticket.is_some()).await;
        {
            let s = h.lock();
            let t = s.ticket.as_ref().unwrap();
            let left = t.until - Instant::now();
            println!("bekleme {left:?}, {:?}", t.name);
            assert!(t.name.as_deref().is_some_and(|n| n.starts_with("Deneme")) && left > Duration::from_secs(280));
        }
        tokio::time::sleep(Duration::from_secs(31)).await; // eski bekleme suresi 30 sn'ydi
        unsafe { NtResumeProcess(c.as_raw_handle()) };
        to.write_all(b"\n").unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        until("dondu", || said.lock().unwrap().contains("DONDU")).await;
        assert!(h.lock().ticket.is_none() && h.lock().pending.is_none());
        until("bitti", || h.lock().host.is_none()).await;
        assert!(h.lock().ticket.is_none(), "bilerek biten baglanti beklenmez");
        let _ = c.wait();
    }

    /// Ortak aktarma sunucusunun ham hizi.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn relay_speed() {
        let mk = || Endpoint::builder(presets::N0).secret_key(SecretKey::generate()).alpns(vec![ALPN.to_vec()]).clear_ip_transports();
        let (a, b) = (mk().bind().await.unwrap(), mk().bind().await.unwrap());
        a.online().await;
        b.online().await;
        let id = a.id();
        let srv = tokio::spawn(async move {
            let c = a.accept().await.unwrap().await.unwrap();
            let mut s = c.open_uni().await.unwrap();
            let buf = vec![7u8; 16 * 1024];
            while s.write_all(&buf).await.is_ok() {}
        });
        let c = b.connect(id, ALPN).await.unwrap();
        let mut r = c.accept_uni().await.unwrap();
        let mut buf = vec![0u8; 16 * 1024];
        for sec in 1..=15 {
            let (t, mut n) = (Instant::now(), 0);
            while t.elapsed().as_secs() < 1 {
                if timeout(Duration::from_millis(1000).saturating_sub(t.elapsed()), r.read_exact(&mut buf)).await.is_ok() {
                    n += buf.len();
                }
            }
            println!("{sec}. sn: {} kbit, {:?}", n * 8 / 1000, link_info(&c));
        }
        c.close(0u8.into(), b"");
        let _ = srv.await;
    }
}
