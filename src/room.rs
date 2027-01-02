//! Oda: tek kullanimlik numarayla gelen, oda sahibinin onayladigi kisiler onun ekranini izler.
//! Odanin suresini sahibi secer; son bes dakikada ve sure dolunca bir dakika icinde uzatabilir.
//! Sure dolunca goruntu ve ses hemen durur, uzatilmazsa oda silinir. Sohbet yalnizca bellektedir.
//! Oda kendi gecici kimligiyle acilir; kapaninca numara, kimlik ve uyeler silinir, kimse kisilere eklenmez.
//! Ekran bir kez yakalanir ve bir kez sikistirilir; ayni paket herkese gider. Interneti yetismeyen uye
//! ikinci, kucuk goruntuye gecer ki digerleri yavaslamasin.
use crate::{cam::{self, Camera}, capture, code, codec::{self, AnyEnc, Enc}, hw::nal_kinds, net::*, perm::{Mode, Perm, Rec}, proto::*, rate::Rate, voice::{self, Voice}};
use anyhow::{Result, anyhow, bail};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::{Connection, RecvStream, SendStream}};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use tokio::{sync::{mpsc, oneshot}, time::timeout};

pub const MAX_MEMBERS: usize = 10;
pub const MAX_LINES: usize = 200;
/// Oda acarken secilebilen sureler, dakika.
pub const LIVES: [u16; 6] = [15, 30, 60, 120, 240, 480];
pub const LIFE: u16 = 60;
/// Sure dolunca uzatma bu kadar beklenir.
const WAIT: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 60 });
/// Seritten ve kisayoldan uzatma, dakika.
const QUICK: u16 = 30;
pub const OVER: &str = "Süre doldu";
/// Uzatma dugmesi bu kadar kala cikar.
const LAST: Duration = Duration::from_secs(300);
/// Interneti kopan bu sure icinde onaysiz doner; kendisi cikan yeniden onaya duser.
const GRACE: Duration = Duration::from_secs(50);
/// Izleyenin kuyrugu 16 karelik; bu kadari yoldaysa o uyeye kare gonderilmez.
const HARD: u32 = 14;
/// Tum uyelere giden toplam yukleme siniri.
const UPLOAD: u32 = 40_000_000;
const TICK: Duration = Duration::from_millis(400);

fn mins(m: u16) -> Duration {
    Duration::from_secs(m as u64 * 60)
}

/// "30 dk", "2 saat"
pub fn span(m: u16) -> String {
    if m < 60 { format!("{m} dk") } else { format!("{} saat", m / 60) }
}

/// (kare, hangi nesilde alindi)
type Packet = (Arc<Vec<u8>>, u32);

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Uye buyuk goruntuden kucuge ne zaman iner, ne zaman geri cikar.
struct Fit { low: bool, bad: u32, good: u32, wait: u32 }

impl Fit {
    fn new() -> Self {
        Self { low: false, bad: 0, good: 0, wait: 50 }
    }
    /// `k`: hiz ayarinin onerisi, `alone`: digerleri rahat ya da hiz zaten dipte. true: katman degisti.
    fn tick(&mut self, k: f32, relay: bool, alone: bool) -> bool {
        let was = self.low;
        if relay {
            (self.low, self.good) = (true, 0);
        } else if self.low {
            self.good = if k >= 1.0 { self.good + 1 } else { 0 };
            if self.good >= self.wait {
                // Yine yetismezse bir sonraki deneme iki kat gec.
                *self = Self { wait: (self.wait * 2).min(1500), ..Self::new() };
            }
        } else {
            self.bad = if k < 1.0 { self.bad + 1 } else { self.bad.saturating_sub(1) };
            if self.bad >= 8 && alone {
                (self.low, self.good) = (true, 0);
            }
        }
        was != self.low
    }
}

pub struct Member {
    pub name: String,
    pub id: EndpointId,
    pub conn: Connection,
    /// Kucuk goruntude mi (yavas internet)?
    pub low: AtomicBool,
    fit: Mutex<Fit>,
    rate: Mutex<Rate>,
    flow: Flow,
    /// Gonderilen son kare ve kanalda bekleyen kare sayisi.
    seq: AtomicU32,
    queued: AtomicU32,
    /// Tam kare gelene kadar baska kare gonderilmez.
    need: AtomicBool,
    hears: AtomicBool,
    /// Telefonu arka planda: koparsa bu ana kadar beklenir.
    away: Mutex<Option<Instant>>,
    since: Instant,
    /// Oda sahibi bu kisiye kendi ekranini kaydetme izni verdi.
    pub rec: AtomicBool,
    /// Yetkiler'de "kaydetmesine izin verme" secili: toplu izin de gecmez.
    pub no_rec: AtomicBool,
    /// Surumunun bildikleri (bkz. proto::CAP_ASK).
    pub caps: u8,
    /// Sesli konusmadaki sayisi ve mikrofonu.
    pub tag: u8,
    pub mic: AtomicBool,
    /// Soz istiyor.
    pub hand: AtomicBool,
    /// Kamerasi acik mi, digerlerinin kameralarini goruyor mu?
    pub cam: AtomicBool,
    sees: AtomicBool,
    /// Her acip kapatmada artar.
    cam_turn: AtomicU32,
    cam_gen: AtomicU8,
    /// Giden kamera kareleri: (kimin, kare). Dolarsa o kamera, tam kare gelene kadar atlanir.
    cams: mpsc::Sender<(u8, u32, Arc<Vec<u8>>)>,
    cam_ok: Mutex<HashSet<u8>>,
    tx: mpsc::Sender<Packet>,
    back: Back,
}

impl Member {
    /// true: durum degisti.
    fn set_cam(&self, on: bool) -> bool {
        let changed = self.cam.swap(on, SeqCst) != on;
        if changed {
            // Sayi butun uyelerde ortaktir: kopup donen kisi eski karelerle karismaz.
            static NEXT: AtomicU32 = AtomicU32::new(1);
            self.cam_turn.store(NEXT.fetch_add(1, SeqCst), SeqCst);
        }
        changed
    }
    fn out(&self) -> u32 {
        self.queued.load(SeqCst) + self.seq.load(SeqCst).saturating_sub(self.flow.acked())
    }
    fn waits_key(&self) -> bool {
        self.need.load(SeqCst) && self.out() < 3 && !self.flow.away()
    }
    fn full(&self, fps: f32) -> bool {
        !self.flow.away() && self.out() >= in_flight(false, guard(&self.rate).base(), fps).min(10)
    }
    fn deliver(&self, data: &Arc<Vec<u8>>, key: bool, epoch: u32) {
        if self.flow.away() {
            return;
        }
        if self.need.load(SeqCst) {
            if !key || self.out() >= 3 {
                return;
            }
            // Gonderimden once: bu sirada gelen yeni istek silinmesin.
            self.need.store(false, SeqCst);
        } else if self.out() >= HARD {
            self.need.store(true, SeqCst);
            return;
        }
        self.queued.fetch_add(1, SeqCst);
        if self.tx.try_send((data.clone(), epoch)).is_err() {
            self.queued.fetch_sub(1, SeqCst);
            self.need.store(true, SeqCst);
        }
    }
    /// Kanaldan alinan kareye sira verir. None: beklerken ekran karartildi ya da gosteren degisti, atilir.
    fn next(&self, now: bool) -> Option<u32> {
        let n = now.then(|| {
            let n = self.seq.fetch_add(1, SeqCst) + 1;
            self.flow.sending(n);
            n
        });
        self.queued.fetch_sub(1, SeqCst);
        if n.is_none() {
            self.need.store(true, SeqCst);
        }
        n
    }
}

/// Kapida bekleyen.
pub struct Waiting {
    pub name: String,
    pub id: EndpointId,
    pub since: Instant,
    conn: usize,
    pub seen: Seen,
    reply: Option<oneshot::Sender<bool>>,
}

/// Kapidakinin bu odadaki gecmisi.
#[derive(Clone, Copy, PartialEq)]
pub enum Seen { New, Back, Twin }

/// Ses ve seritte gosterilecek olay.
#[derive(Clone, Copy, PartialEq)]
enum Ev { Ask, In, Out, Warn, Hand, Quiet }

/// Oda sahibi yerine ekranini gosteren uye.
/// Uyeye giden emirler. Sinirli: okumayan ya da asiri kare yollayan uye bellegi sisiremez, baglantisi kesilir.
#[derive(Clone)]
struct Back { tx: mpsc::Sender<ToViewer>, conn: Connection }

/// Tepki: kim, tur, ne zaman, ekranda kacinci sutunda.
pub type Mood = (String, u8, Instant, u8);

/// Tepkiyi kisa listeye ekler; eskiyenler ve fazlasi duser.
pub fn put_mood(l: &mut Vec<Mood>, name: &str, kind: u8) {
    let col = l.last().map_or(0, |m| (m.3 + 1) % 3);
    l.retain(|m| m.2.elapsed() < MOOD_FOR);
    if l.len() >= 24 {
        l.remove(0);
    }
    l.push((name.to_string(), kind, Instant::now(), col));
}

impl Back {
    fn send(&self, m: ToViewer) -> bool {
        let ok = self.tx.try_send(m).is_ok();
        if !ok {
            self.conn.close(LOST.into(), b"yavas");
        }
        ok
    }
    /// Onemsiz haber: kuyruk doluysa dusurulur, kimsenin baglantisi bu yuzden kopmaz.
    fn hint(&self, m: ToViewer) {
        let _ = self.tx.try_send(m);
    }
}

struct Stage {
    /// Gosterenin karartma nesli.
    era: u8,
    n: u32,
    sh: Arc<Shared>,
    id: EndpointId,
    conn: usize,
    name: String,
    cursor: Option<(u16, u16)>,
    hidden: bool,
    back: Back,
    /// Oda sahibinin kendi izledigi goruntu.
    show: std::sync::mpsc::SyncSender<Video>,
    show_need: bool,
    alive: Arc<AtomicBool>,
    /// Cozucusunun kimligi (bkz. dec::hung).
    dec: usize,
}

/// Ekranini gostermek isteyen uye.
struct Asking { n: u32, conn: usize, id: EndpointId, name: String, since: Instant }

pub struct Room {
    /// Acilirken baskasinda cikarsa degisir.
    code: Mutex<String>,
    pub ready: AtomicBool,
    pub locked: AtomicBool,
    pub sound: AtomicBool,
    /// Secilen fiziksel ekranin kimligi (capture::Monitor::id). O ekran yoksa baskasi yayinlanmaz.
    screen: AtomicU64,
    /// 0 otomatik, 1 net 1080p, 2 akici 720p.
    pub quality: AtomicU8,
    /// Su an kisi basina bit hizi.
    pub bps: AtomicU32,
    load: (AtomicBool, AtomicU32, AtomicU32),
    members: Mutex<Vec<Arc<Member>>>,
    banned: Mutex<HashSet<EndpointId>>,
    /// Baglantisi kopan uyeler: su ana kadar onaysiz donebilir.
    /// Sormadan donebilecekler: ne zamana kadar, telefonu arka plandaysa adi.
    grace: Mutex<HashMap<EndpointId, (Instant, Option<String>)>>,
    /// Bu odada kime hangi isim verildi. Cikan kisinin adi baskasina gecmez.
    names: Mutex<HashMap<EndpointId, String>>,
    denied: Mutex<HashMap<EndpointId, u8>>,
    waiting: Mutex<Vec<Waiting>>,
    /// Kapida biri varken durur; kim once gelip gittiginden bagimsiz. Hep `waiting` kilitliyken degisir.
    ring: Mutex<Option<crate::sys::Ring>>,
    ends: Mutex<Instant>,
    /// Sure doldu, uzatma bekleniyor. Yalnizca `ends` kilitliyken degisir.
    over: AtomicBool,
    /// Ekrani sure dolunca biz gizledik: uzatilinca yeniden acilir.
    shut: AtomicBool,
    /// Odadaki herkes oda sahibinin ekranini kaydedebilir.
    pub rec_all: AtomicBool,
    rec_asks: Mutex<Vec<Asking>>,
    /// Gunluk icin; oda sahibinin kapali odasi programi acik tutmasin diye zayif.
    home: std::sync::OnceLock<std::sync::Weak<Shared>>,
    rec_quiet: Mutex<HashMap<EndpointId, Instant>>,
    /// Oda sahibinin sesli konusmasi ve adi; oda calisinca kurulur.
    voice: std::sync::OnceLock<(Arc<Voice>, String)>,
    /// Cikip giren kisinin sayisi degismez: susturulan susturulmus kalir.
    tags: Mutex<HashMap<EndpointId, u8>>,
    /// Oda sahibinin konusmasini kapattigi kisiler.
    gagged: Mutex<HashSet<EndpointId>>,
    /// Kamerasini kapattigi kisiler.
    no_cam: Mutex<HashSet<EndpointId>>,
    cam_gate: Mutex<()>,
    cam: std::sync::OnceLock<Arc<Camera>>,
    /// Bu odada kisiye verilen ya da geri alinan kayit izni; kopup donunce de gecerlidir.
    recs: Mutex<HashMap<EndpointId, bool>>,
    /// Yetki okuma + uygulama butundur: iceri giren kisi, o anda geri alinan izni tasimasin. Diger kilitlerden once alinir.
    perm_gate: Mutex<()>,
    expired: AtomicBool,
    /// Ekran gizli: hicbir goruntu, imlec ve ses gitmez.
    /// Tek sayi: gizli. Her degisimde artar ki arada alinan kare de fark edilsin.
    veil: AtomicU32,
    /// Karartma, acma ve gosteren degisince artar. Eski nesilden kalan kare kuyrukta olsa da gonderilmez.
    epoch: AtomicU32,
    moods: Mutex<Vec<Mood>>,
    /// (toplam satir, son satirlar)
    chat: Mutex<(usize, VecDeque<crate::net::Said>)>,
    /// Kareler yalnizca bu kilit altinda dagitilir: iki kaynagin goruntusu karismaz.
    stage: Mutex<Option<Stage>>,
    /// Uyeler ekranda isaret edebilsin mi; cizim yalnizca isaret varken yasar.
    pub points: AtomicBool,
    marks: Mutex<Option<crate::point::Pointer>>,
    asking: Mutex<Vec<Asking>>,
    /// Reddedilen istek: bu ana kadar yenisi dinlenmez.
    quiet: Mutex<HashMap<EndpointId, Instant>>,
    /// Kendi ekranini gosteren uyenin tarafi (tek alici: oda sahibi).
    #[cfg_attr(any(test, feature = "onizleme"), allow(dead_code))]
    solo: bool,
    cap: AtomicU32,
    stop: AtomicBool,
    closed: tokio::sync::Notify,
    #[cfg_attr(any(test, feature = "onizleme"), allow(dead_code))]
    strip: Mutex<Option<crate::notice::Notice>>,
    #[cfg_attr(any(test, feature = "onizleme"), allow(dead_code))]
    label: Arc<Mutex<String>>,
}

impl Room {
    fn new() -> Self {
        Self {
            code: code::new_code().into(), ready: false.into(), locked: false.into(), sound: false.into(), screen: capture::monitors().first().map_or(0, |m| m.id).into(), quality: 0.into(), bps: 0.into(),
            load: (false.into(), 0.into(), 0.into()), members: Default::default(), banned: Default::default(), grace: Default::default(), names: Default::default(), denied: Default::default(), waiting: Default::default(), ring: Default::default(),
            ends: Mutex::new(Instant::now() + mins(LIFE)), over: false.into(), shut: false.into(), rec_all: false.into(), rec_asks: Default::default(), home: Default::default(), rec_quiet: Default::default(), voice: Default::default(), tags: Default::default(), gagged: Default::default(), no_cam: Default::default(), cam_gate: Default::default(), cam: Default::default(), recs: Default::default(), perm_gate: Default::default(), expired: false.into(), veil: 0.into(), epoch: 0.into(), chat: Default::default(), stop: false.into(),
            stage: Default::default(), points: true.into(), marks: Default::default(), moods: Default::default(), asking: Default::default(), quiet: Default::default(), solo: false, cap: u32::MAX.into(),
            closed: Default::default(), strip: Default::default(), label: Default::default(),
        }
    }
    pub fn code(&self) -> String {
        guard(&self.code).clone()
    }
    pub fn members(&self) -> Vec<Arc<Member>> {
        guard(&self.members).clone()
    }
    /// Bundan sonra bu gosterilir. Yoldaki ve kuyruktaki eski kareler eski nesilde kalir, gonderilmez.
    pub fn pick(&self, id: u64) {
        let _s = guard(&self.stage);
        if self.screen.swap(id, SeqCst) != id {
            self.epoch.fetch_add(1, SeqCst);
            self.all_need();
            self.wipe();
        }
    }
    /// Izleyenler su an karanlik gorur: bilerek karartildi ya da gosterilen pencere kapandi / kucultuldu.
    pub fn dark(&self) -> bool {
        let id = self.source();
        self.hidden() || crate::window::is_window(id) && (crate::window::resting(id) || crate::window::place(id).is_none())
    }
    /// Gosterilen pencere kapandi: yenisi secilmeli.
    pub fn lost(&self) -> bool {
        crate::window::is_window(self.source()) && crate::window::place(self.source()).is_none()
    }
    /// Gosterilen: ekran ya da tek pencere (window::is_window).
    pub fn source(&self) -> u64 {
        self.screen.load(SeqCst)
    }
    /// Secilen ekran; cikarildiysa None, yeniden secilmesi gerekir.
    pub fn screen(&self, ms: &[capture::Monitor]) -> Option<capture::Monitor> {
        let id = self.screen.load(SeqCst);
        if crate::window::is_window(id) {
            return crate::window::place(id);
        }
        ms.iter().find(|m| m.id == id).copied()
    }
    pub fn left(&self) -> Duration {
        guard(&self.ends).saturating_duration_since(Instant::now())
    }
    /// Oda acilirken secilen sure, dakika.
    pub fn set_life(&self, m: u16) {
        *guard(&self.ends) = Instant::now() + mins(m.clamp(LIVES[0], LIVES[5]));
    }
    pub fn may_extend(&self) -> bool {
        self.left() <= LAST
    }
    /// Sure doldu: odanin silinmesine kalan saniye.
    pub fn over(&self) -> Option<u64> {
        let left = WAIT.saturating_sub(guard(&self.ends).elapsed());
        self.over.load(SeqCst).then(|| left.as_millis().div_ceil(1000) as u64)
    }
    pub fn extend(&self, m: u16) {
        // Tek kilit altinda: silinen oda geri gelmesin.
        let ok = {
            let (mut ends, now) = (guard(&self.ends), Instant::now());
            let ok = !self.expired.load(SeqCst) && ends.saturating_duration_since(now) <= LAST;
            if ok {
                *ends = (*ends).max(now) + mins(m);
                self.over.store(false, SeqCst);
                if self.shut.swap(false, SeqCst) {
                    self.hide(false);
                }
            }
            ok
        };
        if ok {
            self.say("", &format!("Oda {} uzatıldı.", span(m)));
        }
    }
    /// Saat: sure dolunca yayin durur. true: uzatma suresi de bitti, oda silinecek.
    fn tick(&self) -> bool {
        let first = {
            let ends = guard(&self.ends);
            let late = Instant::now().checked_duration_since(*ends);
            match late {
                None => return false,
                Some(l) if l >= WAIT => {
                    self.expired.store(true, SeqCst);
                    return true;
                }
                _ => {}
            }
            let first = !self.over.swap(true, SeqCst);
            if first {
                self.shut.store(!self.hidden(), SeqCst);
                self.hide(true);
            }
            first
        };
        if first {
            self.end_stage(None); // gosteren varsa o da biter
            self.mute_all();
            self.say("", "Odanın süresi doldu. Oda sahibi uzatmazsa 1 dakika içinde kapanacak.");
        }
        false
    }
    /// Isaretleri bu bilgisayarin gosterilen ekranina cizer.
    pub fn mark(&self, who: u64, name: &str, kind: u8, (x, y): (u16, u16)) {
        if !self.points.load(SeqCst) || self.dark() || self.stop.load(SeqCst) {
            return;
        }
        if let Some(mon) = self.screen(&capture::monitors()) {
            guard(&self.marks).get_or_insert_with(crate::point::Pointer::new).mark(crate::point::Mark { who, name: name.into(), kind, x, y, mon });
        }
    }
    pub fn wipe(&self) {
        *guard(&self.marks) = None;
    }
    /// Odadan gelen isaret: gosterenin ekranina cizilir, izleyenler kendi goruntusunun ustunde gorur.
    /// `from` bos: oda sahibi.
    pub fn point(&self, sh: &Shared, from: Option<EndpointId>, name: &str, kind: u8, (x, y): (u16, u16)) {
        if !self.points.load(SeqCst) && from.is_some() {
            return;
        }
        let who = from.as_ref().map_or(0, who_no);
        let stage = self.presenter();
        if stage.as_ref().map_or(self.dark(), |s| s.2 || Some(s.1) == from) {
            return;
        }
        for m in self.members().iter().filter(|m| Some(m.id) != from) {
            // Kuyruk dolmaya baslarsa isaret atilir: kimsenin baglantisi bu yuzden kesilmesin.
            if m.back.tx.capacity() > 128 {
                let _ = m.back.tx.try_send(ToViewer::Point { who, name: name.into(), kind, x, y });
            }
        }
        match (from, stage) {
            (Some(_), Some(_)) => {
                sh.marks.lock().unwrap().put(who, name, kind, x, y);
                sh.repaint();
            }
            (Some(_), None) => self.mark(who, name, kind, (x, y)),
            _ => {}
        }
    }
    /// Ekrana konacak karelerin nesli.
    pub fn era(&self) -> u8 {
        self.epoch.load(SeqCst) as u8
    }
    pub fn hidden(&self) -> bool {
        self.veil.load(SeqCst) % 2 == 1
    }
    pub fn hide(&self, on: bool) {
        if !on && self.over.load(SeqCst) {
            return; // suresi dolan oda uzatilmadan yayin yapmaz
        }
        if self.veil.try_update(SeqCst, SeqCst, |v| ((v % 2 == 1) != on).then_some(v + 1)).is_ok() {
            self.epoch.fetch_add(1, SeqCst);
            self.wipe();
        }
    }
    /// Serit dugmesi ve oyundaki kisayol: sure dolduysa uzatir, yoksa karartir ya da acar.
    #[cfg_attr(any(test, feature = "onizleme"), allow(dead_code))]
    fn quick_key(&self) {
        if self.over().is_some() { self.extend(QUICK) } else { self.toggle_hide() }
    }
    /// Dugme ve kisayol. Baskasi gosterirken oda sahibinin ekrani zaten kapali, oyle de kalir.
    pub fn toggle_hide(&self) {
        let s = guard(&self.stage);
        if s.is_none() {
            self.hide(!self.hidden());
        }
    }
    /// Ekranini gosteren uye, su an karartmis mi.
    pub fn presenter(&self) -> Option<(String, EndpointId, bool)> {
        guard(&self.stage).as_ref().map(|s| (s.name.clone(), s.id, s.hidden))
    }
    pub fn stage_cursor(&self) -> Option<(u16, u16)> {
        guard(&self.stage).as_ref().and_then(|s| s.cursor.filter(|_| !s.hidden))
    }
    pub fn asking(&self) -> Vec<(String, EndpointId, Duration)> {
        guard(&self.asking).iter().map(|a| (a.name.clone(), a.id, a.since.elapsed())).collect()
    }
    pub fn rec_asking(&self) -> Vec<(String, EndpointId, Duration)> {
        guard(&self.rec_asks).iter().map(|a| (a.name.clone(), a.id, a.since.elapsed())).collect()
    }
    /// Kayit istegine cevap.
    pub fn allow_rec(&self, id: EndpointId, yes: bool) {
        // Denetim ve izin tek adim: o anda Yetkiler'den kapatilan izin geri acilamaz.
        let _gate = guard(&self.perm_gate);
        let Some(a) = self.drop_rec_ask(|a| a.id == id) else { return };
        let Some(m) = self.members().into_iter().find(|m| m.conn.stable_id() == a.conn) else { return };
        // Bekledigi sirada suresi dolan ya da Yetkiler'den kapatilan istek kabul edilemez.
        if yes && a.since.elapsed() < crate::net::ASK_FOR && !m.no_rec.load(SeqCst) {
            self.put_rec(&m, true);
        } else {
            guard(&self.rec_quiet).insert(id, Instant::now() + Duration::from_secs(20));
            m.back.send(ToViewer::RecordNo);
        }
    }
    fn drop_rec_ask(&self, f: impl Fn(&Asking) -> bool) -> Option<Asking> {
        let mut a = guard(&self.rec_asks);
        a.iter().position(f).map(|i| a.remove(i))
    }
    /// Oda sahibinin gunlugune yazar (bkz. history.rs).
    fn note(&self, who: &str, id: EndpointId, what: &str) {
        if let Some(sh) = self.home.get().and_then(|h| h.upgrade()) {
            sh.note(who, &id.to_z32(), format!("Oda {}: {what}", code::pretty(&self.code())));
        }
    }
    pub fn voice(&self) -> Option<&Arc<Voice>> {
        self.voice.get().map(|v| &v.0)
    }
    pub fn gagged(&self, id: EndpointId) -> bool {
        guard(&self.gagged).contains(&id)
    }
    /// Kisinin konusmasini herkes icin kapatir / yeniden izin verir. Mikrofonunu yalnizca kendisi acar.
    pub fn gag(&self, m: &Member, on: bool) {
        let changed = { let mut g = guard(&self.gagged); if on { g.insert(m.id) } else { g.remove(&m.id) } };
        if on && changed {
            m.mic.store(false, SeqCst);
            m.back.send(ToViewer::MicOff { by: String::new() });
        }
        if changed {
            self.note(&m.name, m.id, if on { "mikrofonunu kapattın" } else { "yeniden konuşmasına izin verdin" });
        }
    }
    /// Uyelerden biri `tag`in mikrofonunu kapatti. Herkes kimin yaptigini gorur.
    /// Sure doldu: kimsenin mikrofonu acik kalmaz. Uzatilinca herkes kendisi yeniden acar.
    fn mute_all(&self) {
        if let Some(v) = self.voice() {
            v.set_mic(false);
        }
        for m in self.members().iter().filter(|m| m.mic.swap(false, SeqCst)) {
            m.back.send(ToViewer::MicOff { by: "Oda".into() });
        }
        if let Some(c) = self.cam() {
            c.set(false);
        }
        for m in self.members().iter().filter(|m| m.set_cam(false)) {
            m.back.send(ToViewer::CamOff(2));
        }
    }
    /// Ekrandaki kamera kutulari icin.
    pub fn faces(&self) -> Vec<(u8, String, u8)> {
        self.voices()
    }
    pub fn cam(&self) -> Option<&Arc<Camera>> {
        self.cam.get()
    }
    pub fn cam_barred(&self, id: EndpointId) -> bool {
        guard(&self.no_cam).contains(&id)
    }
    /// Kisinin kamerasini herkes icin kapatir / yeniden izin verir. Kamerasini yalnizca kendisi acar.
    pub fn bar_cam(&self, m: &Member, on: bool) {
        let changed = { let mut g = guard(&self.no_cam); if on { g.insert(m.id) } else { g.remove(&m.id) } };
        if on && changed {
            m.set_cam(false);
            m.back.send(ToViewer::CamOff(0));
        }
        if changed {
            self.note(&m.name, m.id, if on { "kamerasını kapattın" } else { "yeniden kamera açmasına izin verdin" });
        }
    }
    /// Acik kamera sayisi.
    pub fn cams_on(&self) -> usize {
        self.cam().is_some_and(|c| c.on()) as usize + self.members().iter().filter(|m| m.cam.load(SeqCst)).count()
    }
    /// Kamera acik ve hala ayni acilis mi? None: kapali.
    fn cam_turn(&self, tag: u8) -> Option<u32> {
        if !self.open_talk() {
            return None;
        }
        if tag == 0 {
            return self.cam().filter(|c| c.on()).map(|c| c.turn());
        }
        self.members().iter().find(|m| m.tag == tag && m.cam.load(SeqCst)).map(|m| m.cam_turn.load(SeqCst))
    }
    /// Oda sahibinin kamerasi da ayni sinira uyar. false: yer yok.
    pub fn open_cam(&self) -> bool {
        let _gate = guard(&self.cam_gate);
        let Some(c) = self.cam().filter(|c| c.on() || self.cams_on() < cam::MAX_ON && self.open_talk()) else { return false };
        c.set(true);
        true
    }
    /// Evdeki yukleme hizi sinirli: cok kisi ve cok kamerada her biri biraz kuculur, ekran yayini etkilenmez.
    fn cam_bps(&self) -> u32 {
        let see = self.members().iter().filter(|m| m.caps & CAP_CAM != 0 && m.sees.load(SeqCst)).count();
        (5_000_000 / (self.cams_on() * see).max(1) as u32).clamp(codec::MIN_BPS, cam::BPS)
    }
    /// Kamera karesini sahibi disindaki herkese yollar.
    fn cam_spread(&self, tag: u8, turn: u32, data: Vec<u8>, key: bool) {
        if self.cam_turn(tag) != Some(turn) {
            return;
        }
        let data = Arc::new(data);
        for m in self.members().iter().filter(|m| m.tag != tag && m.caps & CAP_CAM != 0 && m.sees.load(SeqCst)) {
            let mut ok = guard(&m.cam_ok);
            // Interneti yavas olana yalnizca tam kareler: iki saniyede bir fotograf gibi, ekran yayinina yer kalir.
            let slow = m.low.load(SeqCst);
            if !key && (slow || !ok.contains(&tag)) {
                ok.remove(&tag);
                continue;
            }
            if m.cams.try_send((tag, turn, data.clone())).is_ok() { ok.insert(tag); } else { ok.remove(&tag); }
        }
    }
    /// Konusma su an dagitilabilir mi?
    fn open_talk(&self) -> bool {
        !self.stop.load(SeqCst) && !self.over.load(SeqCst)
    }
    fn hush(&self, by: &Member, tag: u8) {
        let who = if tag == 0 {
            let Some((v, name)) = self.voice.get().filter(|v| v.0.mic()) else { return };
            v.set_mic(false);
            name.clone()
        } else {
            let Some(m) = self.members().into_iter().find(|m| m.tag == tag && m.conn.stable_id() != by.conn.stable_id()) else { return };
            if !m.mic.swap(false, SeqCst) {
                return;
            }
            m.back.send(ToViewer::MicOff { by: by.name.clone() });
            m.name.clone()
        };
        self.say("", &format!("{}, {who} kişisinin mikrofonunu kapattı", by.name));
        self.note(&by.name, by.id, &format!("{who} kişisinin mikrofonunu kapattı"));
    }
    fn tag(&self, id: EndpointId) -> u8 {
        let mut t = guard(&self.tags);
        if let Some(n) = t.get(&id) {
            return *n;
        }
        let here: HashSet<u8> = guard(&self.members).iter().map(|m| m.tag).collect();
        let free = |n: &u8| !here.contains(n);
        let n = (1..=255).filter(free).find(|n| !t.values().any(|v| v == n)).or_else(|| (1..=255).find(free)).unwrap_or(255);
        t.retain(|_, v| *v != n);
        t.insert(id, n);
        n
    }
    /// Sesli konusma listesi: yalnizca konusmayi bilen surumler.
    fn voices(&self) -> Vec<(u8, String, u8)> {
        let cam = self.cam().is_some_and(|c| c.on());
        let me = self.voice.get().map(|(v, n)| (0, n.clone(), if v.mic() { MIC_ON } else { 0 } | if cam { CAM_ON } else { 0 }));
        me.into_iter().chain(self.members().iter().filter(|m| m.caps & CAP_VOICE != 0)
            .map(|m| (m.tag, m.name.clone(), if m.mic.load(SeqCst) { MIC_ON } else { 0 } | if self.gagged(m.id) { MIC_GAG } else { 0 }
                | if m.cam.load(SeqCst) { CAM_ON } else { 0 } | if self.cam_barred(m.id) { CAM_GAG } else { 0 }
                | if m.hand.load(SeqCst) { HAND } else { 0 }))).collect()
    }
    /// Tepkiyi herkese (gonderene de) yollar. Kim oldugunu oda soyler, gonderen secemez. `tag` 0: oda sahibi.
    fn mood(&self, tag: u8, name: &str, kind: u8) {
        if !(2..=MOODS).contains(&kind) || !self.open_talk() {
            return;
        }
        put_mood(&mut guard(&self.moods), name, kind);
        for m in self.members().iter().filter(|m| m.caps & CAP_REACT != 0) {
            m.back.hint(ToViewer::React { who: tag, kind });
        }
    }
    /// Oda sahibinin tepkisi.
    pub fn my_mood(&self, kind: u8) {
        self.mood(0, "Sen", kind);
    }
    pub fn moods(&self) -> Vec<Mood> {
        guard(&self.moods).clone()
    }
    /// Oda sahibi birinin elini indirir (soz verdi).
    pub fn lower(self: &Arc<Self>, m: &Member) {
        if m.hand.swap(false, SeqCst) && let Some(sh) = self.home.get().and_then(|h| h.upgrade()) {
            self.changed(&sh, Ev::Quiet);
        }
    }
    /// Konusma paketini konusan disindaki herkese yollar. `d`: [sira | MARK][Opus]
    fn spread(&self, tag: u8, d: &[u8]) {
        if !self.open_talk() {
            return;
        }
        let b: bytes::Bytes = [&d[..4], &[tag], &d[4..]].concat().into();
        for m in self.members().iter().filter(|m| m.tag != tag && m.caps & CAP_VOICE != 0) {
            let _ = m.conn.send_datagram(b.clone());
        }
    }
    /// Kayit iznini verir ya da geri alir. Odadaki herkes bilir.
    pub fn set_rec(&self, m: &Member, on: bool) {
        let _gate = guard(&self.perm_gate);
        self.put_rec(m, on);
    }
    /// `perm_gate` kilitliyken cagrilir.
    fn put_rec(&self, m: &Member, on: bool) {
        guard(&self.recs).insert(m.id, on);
        // Bu arada yeniden baglandiysa yeni kaydi da degissin.
        self.members().iter().filter(|x| x.id == m.id && !std::ptr::eq(&***x, m)).for_each(|x| x.rec.store(on, SeqCst));
        if m.rec.swap(on, SeqCst) != on {
            self.note(&m.name, m.id, if on { "son 1 dakikayı kaydetme izni verdin" } else { "kayıt iznini geri aldın" });
            self.say("", &format!("{} {}", m.name, if on { "son 1 dakikayı kaydedebilir" } else { "artık kaydedemez" }));
        }
    }
    pub fn set_rec_all(&self, on: bool) {
        let _gate = guard(&self.perm_gate);
        if self.rec_all.swap(on, SeqCst) != on {
            if !on {
                let mut r = guard(&self.recs);
                r.values_mut().for_each(|v| *v = false);
                r.extend(guard(&self.grace).keys().map(|id| (*id, false)));
                for m in self.members() {
                    m.rec.store(false, SeqCst);
                    r.insert(m.id, false);
                }
            }
            self.say("", if on { "Odadakiler son 1 dakikayı kaydedebilir." } else { "Kayıt izni kapatıldı." });
        }
    }
    /// Yetkiler oda acikken degisti: kisma icerdekilere ve kopup donecek olanlara da hemen uygulanir.
    pub fn set_perms(&self, old: &HashMap<String, Perm>, now: &HashMap<String, Perm>) {
        let _gate = guard(&self.perm_gate);
        let of = |id: &EndpointId| { let id = id.to_z32(); (old.get(&id).copied(), now.get(&id).copied()) };
        for (id, on) in guard(&self.recs).iter_mut() {
            let (o, n) = of(id);
            *on &= o == n || !narrowed(o, n);
        }
        for m in self.members() {
            let (o, n) = of(&m.id);
            self.set_perm(&m, o, n);
        }
    }
    /// Engellenen cikarilir, kisilan kayit izni geri alinir.
    /// `perm_gate` kilitliyken cagrilir.
    fn set_perm(&self, m: &Member, old: Option<Perm>, now: Option<Perm>) {
        if old == now {
            return;
        }
        if now.is_some_and(|p| p.mode == Mode::Block) {
            return self.kick(m.id);
        }
        let never = now.is_some_and(|p| p.record == Rec::Never);
        m.no_rec.store(never, SeqCst);
        if narrowed(old, now) {
            self.put_rec(m, false);
        }
        if never && self.drop_rec_ask(|a| a.id == m.id).is_some() {
            m.back.send(ToViewer::RecordNo);
        }
    }
    /// Ekran gosterme istegine cevap.
    pub fn allow(&self, sh: &Arc<Shared>, id: EndpointId, yes: bool) {
        let (show, frames) = std::sync::mpsc::sync_channel::<Video>(8);
        let dec = crate::dec::fresh_id();
        let alive = Arc::new(AtomicBool::new(true));
        // Istegin alinmasi ve gosterimin baslamasi tek kilit altinda: vazgecme ve kopma araya giremez.
        // Kopan uyeyi gone() once listeden siler, sonra gosterimi bitirir.
        let mut s = guard(&self.stage);
        if self.over.load(SeqCst) {
            return; // once oda uzatilmali, istek bekler
        }
        let ask = { let mut a = guard(&self.asking); let i = a.iter().position(|a| a.id == id); i.map(|i| a.remove(i)) };
        let Some(Asking { n, conn, .. }) = ask else { return };
        let Some(m) = self.members().into_iter().find(|m| m.conn.stable_id() == conn).filter(|_| !self.stop.load(SeqCst)) else { return };
        if !yes {
            guard(&self.quiet).insert(id, Instant::now() + Duration::from_secs(20));
            m.back.send(ToViewer::Present { n, on: false });
            return;
        }
        // Oda sahibinin ekrani simdi kapanir ve is bitince de kendiliginden acilmaz.
        self.hide(true);
        self.epoch.fetch_add(1, SeqCst);
        self.all_need();
        let old = s.replace(Stage {
            era: 0, n, sh: sh.clone(), id, conn, name: m.name.clone(), cursor: None, hidden: false,
            back: m.back.clone(), show, show_need: true, alive: alive.clone(), dec,
        });
        drop(s);
        if let Some(o) = old {
            self.retire(o);
        }
        self.note(&m.name, id, "ekranını göstermesine izin verdin");
        let (sh, back) = (sh.clone(), m.back.clone());
        std::thread::spawn(move || decode(&sh, dec, &frames, &alive, |_| back.send(ToViewer::Key(0)), |_| true));
        self.say("", &format!("{} ekranını gösteriyor", m.name));
        m.back.send(ToViewer::Present { n, on: true });
    }
    fn retire(&self, o: Stage) {
        {
            // Kare kilidi altinda: biten gosterimin son karesi sonrakinin adiyla gorunmesin.
            let mut f = o.sh.frame.lock().unwrap();
            o.alive.store(false, SeqCst);
            *f = None;
        }
        o.back.send(ToViewer::Present { n: o.n, on: false });
        self.say("", &format!("{} ekran göstermeyi bitirdi", o.name));
    }
    /// Gosterimi bitirir. `only`: yalnizca bu baglanti (ve verildiyse bu istek) gosteriyorsa.
    pub fn end_stage(&self, only: Option<(usize, Option<u32>)>) -> bool {
        let mut s = guard(&self.stage);
        if s.as_ref().is_none_or(|s| only.is_some_and(|(c, n)| c != s.conn || n.is_some_and(|n| n != s.n))) {
            return false;
        }
        let old = s.take();
        self.hide(true);
        self.epoch.fetch_add(1, SeqCst);
        self.all_need();
        drop(s);
        if let Some(o) = old {
            self.retire(o);
        }
        true
    }
    /// Gosterilen ekranin cozucusu takildiysa yalnizca o gosterimi bitirir.
    fn stuck(&self) -> bool {
        let it = guard(&self.stage).as_ref().map(|s| (s.dec, s.conn, s.n));
        it.is_some_and(|(d, conn, n)| crate::dec::hung(d) && self.end_stage(Some((conn, Some(n)))))
    }
    fn all_need(&self) {
        guard(&self.members).iter().for_each(|m| m.need.store(true, SeqCst));
    }
    /// Gosterenden gelen kareyi digerlerine ve oda sahibinin ekranina dagitir. false: artik o gostermiyor.
    fn forward(&self, conn: usize, (tag, seq, data): Video) -> bool {
        let (era, seq) = ((seq >> 24) as u8, seq & 0xff_ffff);
        let (layer, key) = (tag & 1, nal_kinds(&data).0);
        let own = if layer == 0 { data.clone() } else { vec![] };
        let data = Arc::new(data);
        let mut s = guard(&self.stage);
        let Some(s) = s.as_mut().filter(|s| s.conn == conn && tag >> 1 == (s.n & 127) as u8) else { return false };
        s.back.send(ToViewer::Took { layer, seq });
        if s.hidden || era != s.era {
            return true; // karartmadan once yola cikmis kareler
        }
        let epoch = self.epoch.load(SeqCst);
        for m in guard(&self.members).iter().filter(|m| m.id != s.id && m.low.load(SeqCst) == (layer == 1)) {
            m.deliver(&data, key, epoch);
        }
        if layer == 0 && !(s.show_need && !key) {
            s.show_need = s.show.try_send((epoch as u8, seq, own)).is_err();
            if s.show_need {
                s.back.send(ToViewer::Key(0));
            }
        }
        true
    }

    /// (isim, kimlik, ne zamandir bekliyor, gecmisi)
    pub fn waiting(&self) -> Vec<(String, EndpointId, Duration, Seen)> {
        guard(&self.waiting).iter().map(|w| (w.name.clone(), w.id, w.since.elapsed(), w.seen)).collect()
    }
    pub fn answer(&self, id: EndpointId, yes: bool) {
        if let Some(r) = guard(&self.waiting).iter_mut().find(|w| w.id == id).and_then(|w| w.reply.take()) {
            let _ = r.send(yes);
        }
    }
    /// `from` bos: odanin kendi bildirimi.
    pub fn say(&self, from: &str, text: &str) {
        let text = clean_text(text);
        if text.is_empty() {
            return;
        }
        let mut c = guard(&self.chat);
        if self.stop.load(SeqCst) {
            return; // kapanan odanin sohbeti yeniden dolmasin
        }
        c.0 += 1;
        c.1.push_back((from.to_string(), text, crate::history::At::now()));
        if c.1.len() > MAX_LINES {
            c.1.pop_front();
        }
    }
    pub fn lines(&self) -> Vec<crate::net::Said> {
        guard(&self.chat).1.iter().cloned().collect()
    }
    /// `next`ten sonra yazilanlar.
    fn news(&self, next: &mut usize) -> Vec<crate::net::Said> {
        let c = guard(&self.chat);
        let n = c.0.saturating_sub(*next).min(c.1.len());
        *next = c.0;
        c.1.iter().skip(c.1.len() - n).cloned().collect()
    }
    pub fn close(&self) {
        self.stop.store(true, SeqCst);
        self.wipe();
        self.closed.notify_one();
    }
    /// Uyeyi cikarir; bu oda boyunca geri giremez.
    pub fn kick(&self, id: EndpointId) {
        guard(&self.banned).insert(id);
        for m in self.members().iter().filter(|m| m.id == id) {
            m.conn.close(0u8.into(), KICKED);
        }
    }

    /// Telefonunda baska uygulamaya gecip kopanlar ve kalan sureleri.
    pub fn away(&self) -> Vec<(EndpointId, String, Duration)> {
        let here: Vec<_> = self.members().iter().map(|m| m.id).collect();
        let mut v: Vec<_> = guard(&self.grace).iter().filter(|g| !here.contains(g.0)).filter_map(|(id, (t, n))| Some((*id, n.clone()?, t.checked_duration_since(Instant::now())?))).collect();
        v.sort_by(|a, b| a.1.cmp(&b.1));
        v
    }
    /// Beklenmesin: donmek isterse yeniden numarayla girer ve sorulur.
    pub fn stop_waiting(&self, id: EndpointId) {
        guard(&self.grace).remove(&id);
    }

    /// Kapidaki kontrol. true: kopan uye geri donuyor, onay gerekmez.
    fn check(&self, all: &[Arc<Member>], id: EndpointId, code: &str, resume: bool, approved: bool) -> std::result::Result<bool, &'static str> {
        let back = resume && (all.iter().any(|m| m.id == id) || guard(&self.grace).get(&id).is_some_and(|t| t.0 > Instant::now()));
        if self.stop.load(SeqCst) {
            Err("Oda kapandı.")
        } else if guard(&self.banned).contains(&id) {
            Err("Bu odadan çıkarıldın.")
        } else if back || approved {
            if all.iter().filter(|m| m.id != id).count() >= MAX_MEMBERS { Err("Oda dolu.") } else { Ok(back) }
        } else if code != self.code() {
            Err(if resume { "Odadan ayrılmıştın. Numarayla yeniden gir." } else { "Oda numarası yanlış." })
        } else if self.locked.load(SeqCst) {
            Err("Oda kilitli, yeni kimse alınmıyor.")
        } else if all.len() >= MAX_MEMBERS {
            Err("Oda dolu.")
        } else {
            Ok(false)
        }
    }

    /// Isim kimlige baglidir: ayni bilgisayar ayni ismi alir, benzer isimle gelen baskasi ayirt edilir.
    fn title(&self, id: EndpointId, name: &str, host: &str, others: Vec<String>) -> (String, Seen) {
        let names = guard(&self.names);
        if let Some(n) = names.get(&id) {
            return (n.clone(), Seen::Back);
        }
        let mut used = others;
        used.push(host.into());
        used.extend(names.values().cloned());
        let twin = used.iter().any(|u| crate::proto::same_nick(u, name));
        (crate::proto::unique_name(name, &used), if twin { Seen::Twin } else { Seen::New })
    }

    /// Oda sahibine sorar.
    async fn ask(self: &Arc<Self>, sh: &Shared, conn: &Connection, name: &str, host: &str) -> std::result::Result<(), &'static str> {
        let (id, me) = (conn.remote_id(), conn.stable_id());
        let (reply, answer) = oneshot::channel();
        {
            let mut w = guard(&self.waiting);
            w.retain(|w| w.id != id);
            if w.len() >= 6 {
                return Err("Kapıda çok kişi bekliyor. Biraz sonra yeniden dene.");
            }
            let (name, seen) = self.title(id, name, host, w.iter().map(|w| w.name.clone()).collect());
            w.push(Waiting { name, seen, id, since: Instant::now(), conn: me, reply: Some(reply) });
            // Kapida zaten bekleyen varken yeniden calma: ust uste istekle rahatsiz edilmesin.
            guard(&self.ring).get_or_insert_with(crate::sys::Ring::new);
        }
        self.changed(sh, Ev::Quiet);
        sh.nudge();
        let r = tokio::select! {
            r = timeout(Duration::from_secs(APPROVAL_SECS), answer) => r.ok().and_then(|r| r.ok()),
            _ = conn.closed() => None,
        };
        {
            let mut w = guard(&self.waiting);
            w.retain(|w| w.conn != me);
            if w.is_empty() {
                *guard(&self.ring) = None;
            }
        }
        self.changed(sh, Ev::Quiet);
        match r {
            Some(true) => Ok(()),
            Some(false) => {
                // Bir kez yanlislikla reddedilmis olabilir; ikincisinde oda boyunca kapali.
                let n = { let mut d = guard(&self.denied); let n = d.entry(id).or_default(); *n += 1; *n };
                if n >= 2 {
                    guard(&self.banned).insert(id);
                }
                Err("Oda sahibi kabul etmedi.")
            }
            None => Err("Oda sahibi yanıt vermedi."),
        }
    }

    /// Kontrol ve kayit tek kilit altinda: cikarilan kisi araya giremez, son yere iki kisi alinmaz.
    fn join(&self, mut me: Member, host: &str, code: &str, resume: bool, approved: bool) -> std::result::Result<Arc<Member>, &'static str> {
        let mut all = guard(&self.members);
        if !self.check(&all, me.id, code, resume, approved)? && !approved {
            return Err("Oda sahibinin onayı gerekiyor.");
        }
        // Ayni kisi geri geldi: eski baglantisi olu.
        for o in all.iter().filter(|m| m.id == me.id) {
            o.conn.close(LOST.into(), b"yeniden");
        }
        all.retain(|m| m.id != me.id);
        me.name = self.title(me.id, &me.name, host, vec![]).0;
        guard(&self.names).insert(me.id, me.name.clone());
        let me = Arc::new(me);
        all.push(me.clone());
        guard(&self.grace).remove(&me.id);
        Ok(me)
    }

    /// Uye baglantisi bitti. `cut`: internet koptu, kisa sure onaysiz donebilir.
    fn gone(&self, conn: &Connection, cut: bool) -> bool {
        let m = {
            let mut all = guard(&self.members);
            all.iter().position(|m| m.conn.stable_id() == conn.stable_id()).map(|i| all.remove(i))
        };
        // Ayni kisi yeni baglantiyla donmus olsa bile eski baglantinin istegi ve gosterimi biter.
        guard(&self.asking).retain(|a| a.conn != conn.stable_id());
        guard(&self.rec_asks).retain(|a| a.conn != conn.stable_id());
        self.end_stage(Some((conn.stable_id(), None)));
        let Some(m) = m else { return false };
        if let Some(v) = self.voice() {
            v.keep(&self.members().iter().map(|m| m.tag).collect::<Vec<_>>());
        }
        let kicked = guard(&self.banned).contains(&m.id);
        if cut && !kicked {
            let (now, far) = (Instant::now(), guard(&m.away).filter(|t| *t > Instant::now()));
            guard(&self.grace).insert(m.id, (far.unwrap_or(now).max(now + GRACE), far.map(|_| m.name.clone())));
        }
        let what = if kicked { "çıkarıldı" } else if cut { "bağlantısı koptu" } else { "çıktı" };
        if !self.stop.load(SeqCst) {
            self.say("", &format!("{} {what}", m.name));
        }
        self.note(&m.name, m.id, &format!("{what} ({} kaldı)", crate::history::lasted(m.since.elapsed())));
        true
    }

    /// Biri girdi ya da cikti. Serit ayri is parcaciginda acilir: pencere beklerken ag durmasin.
    fn changed(self: &Arc<Self>, sh: &Shared, ev: Ev) {
        #[cfg(not(any(test, feature = "onizleme")))]
        {
            let r = self.clone();
            std::thread::spawn(move || r.show_strip(ev));
        }
        let _ = ev;
        sh.repaint();
    }

    #[cfg(not(any(test, feature = "onizleme")))]
    fn show_strip(self: &Arc<Self>, ev: Ev) {
        let mut s = guard(&self.strip);
        // Sayilar kilit altinda okunur: hangi is parcacigi sona kalirsa kalsin son durum gorunur.
        let (n, ask, left) = (self.members().len(), self.waiting().first().map(|w| w.0.clone()), self.left());
        let rec = self.rec_asking().into_iter().next();
        let mut t = match ask {
            _ if self.solo && self.hidden() => "Ekranın karartıldı".to_string(),
            _ if self.solo => "Ekranını odaya gösteriyorsun".to_string(),
            Some(name) => format!("{name} girmek istiyor"),
            None if self.over().is_some() => format!("{OVER}, oda {} sn sonra silinecek", self.over().unwrap_or(0)),
            None => match (self.asking().first(), self.presenter()) {
                (Some(a), _) => format!("{} ekranını göstermek istiyor", a.0),
                _ if let Some(a) = &rec => format!("{} kayıt izni istiyor", a.0),
                (_, Some(p)) => format!("{} gösteriyor, odada {n} kişi", p.0),
                _ if self.hidden() => format!("Ekranın karartıldı, odada {n} kişi"),
                _ if self.lost() => "Gösterdiğin pencere kapandı, yenisini seç".to_string(),
                _ if let Some(m) = self.members().iter().find(|m| m.hand.load(SeqCst)) => format!("{} el kaldırdı", m.name),
                _ => format!("{n} kişi izliyor"),
            },
        };
        if left <= LAST && !left.is_zero() && !self.solo {
            t += &format!(", {} dk kaldı", left.as_secs().div_ceil(60));
        }
        let asked = !guard(&self.waiting).is_empty();
        *guard(&self.label) = t;
        if self.stop.load(SeqCst) || (n == 0 && !asked && left > LAST && !self.solo) {
            *s = None;
        } else if s.is_none() {
            let (a, b) = (Arc::downgrade(self), Arc::downgrade(self));
            *s = Some(crate::notice::Notice::room(self.label.clone(), if self.solo { "Göstermeyi bitir" } else { "Odayı kapat" },
                move || if let Some(r) = a.upgrade() { r.close() },
                move || if let Some(r) = b.upgrade() { r.quick_key() }));
        }
        drop(s);
        match ev {
            Ev::Ask => crate::sys::play(crate::sys::Tone::Ask),
            // Surenin azaldigi sohbete de yazilir.
            Ev::Warn | Ev::Hand => crate::sys::play(crate::sys::Tone::Message),
            Ev::In => crate::sys::play(crate::sys::Tone::Join),
            Ev::Out => crate::sys::play(crate::sys::Tone::Leave),
            Ev::Quiet => {}
        }
    }
}

/// Oda acilabilir mi? Birebir baglanti surerken acilmaz.
pub fn open(sh: &Shared) -> Option<Arc<Room>> {
    let mut s = sh.lock();
    if s.host_busy || s.room.is_some() {
        return None;
    }
    let r = Arc::new(Room::new());
    (s.host_busy, s.room, s.room_note) = (true, Some(r.clone()), None);
    Some(r)
}

/// Oda kapanana kadar surer.
pub async fn run(sh: Arc<Shared>, room: Arc<Room>) {
    let _ = room.home.set(Arc::downgrade(&sh));
    let _ = room.voice.set((Voice::new({
        let r = Arc::downgrade(&room);
        move |p| if let Some(r) = r.upgrade() { r.spread(0, &p) }
    }), clean_name(&sh.lock().my_name)));
    let _quiet = room.voice().cloned().map(Closing);
    let _ = room.cam.set(Camera::new({
        let r = Arc::downgrade(&room);
        move |o| {
            if let (cam::Out::Frame(d, key, turn), Some(r)) = (o, r.upgrade()) {
                r.cam_spread(0, turn, d, key);
            }
            true
        }
    }, { let sh = Arc::downgrade(&sh); move || if let Some(s) = sh.upgrade() { s.repaint() } }));
    let _cam = room.cam().cloned().map(cam::Closing);
    let mut note = None;
    // Kapidakiler yalnizca ortak sunucudan gorur; onaylanan dogrudan hatta gecer (bkz. fast.rs).
    let made = async {
        let ep = crate::fast::door(SecretKey::generate(), ROOM_ALPN).await?;
        Ok::<_, anyhow::Error>((ep, Arc::new(crate::fast::Fast::new(ROOM_ALPN, sh.relays()).await?)))
    };
    match made.await {
        Ok((ep, fast)) => {
            {
                let (r, sh) = (room.clone(), sh.clone());
                std::thread::spawn(move || if let Err(e) = stream(&r) {
                    sh.lock().room_note = Some(format!("Ekran görüntüsü alınamadı: {e}"));
                    r.close();
                });
            }
            #[cfg(not(test))]
            {
                let r = room.clone();
                std::thread::spawn(move || crate::audio::capture(&r.stop,
                    || r.sound.load(SeqCst) && !r.hidden() && guard(&r.members).iter().any(|m| m.hears.load(SeqCst)),
                    |p| {
                        let p: bytes::Bytes = p.into();
                        // Kilit gonderim boyunca tutulmaz; paket hazirlanirken gizlendiyse hic gitmez.
                        for m in r.members().iter().filter(|m| m.hears.load(SeqCst)) {
                            if r.sound.load(SeqCst) && !r.hidden() && !r.stop.load(SeqCst) {
                                let _ = m.conn.send_datagram(p.clone());
                            }
                        }
                        true
                    }));
            }
            // Suresi dolan oda kendiliginden kapanir.
            let clock = async {
                let (mut minute, mut hidden, mut warned, mut was_over) = (u64::MAX, (false, false, 0), false, false);
                loop {
                    if room.tick() {
                        return;
                    }
                    if let Some(c) = room.cam() {
                        c.keep(&room.members().iter().filter(|m| m.cam.load(SeqCst)).map(|m| m.tag).collect::<Vec<_>>());
                        c.rate(room.cam_bps());
                    }
                    if room.stuck() {
                        room.say("", "Görüntü açılamadı, gösterim bitirildi");
                    }
                    let (left, over) = (room.left(), room.over());
                    let last = left <= LAST;
                    let now = if let Some(s) = over { 1000 + s } else if last { left.as_secs().div_ceil(60) } else { u64::MAX };
                    if over.is_some() && !std::mem::replace(&mut was_over, over.is_some()) {
                        room.changed(&sh, Ev::Ask);
                        sh.nudge();
                    } else if last && !warned {
                        room.say("", "Odanın kapanmasına 5 dakika kaldı.");
                        room.changed(&sh, Ev::Warn);
                    } else if now != minute || hidden != (room.hidden() || room.lost(), room.presenter().is_some(), room.asking().len() + room.rec_asking().len()) {
                        room.changed(&sh, Ev::Quiet);
                    }
                    was_over = over.is_some();
                    (minute, hidden, warned) = (now, (room.hidden() || room.lost(), room.presenter().is_some(), room.asking().len() + room.rec_asking().len()), last);
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            };
            tokio::select! { _ = serve(&sh, &room, &ep, &fast) => {}, _ = room.closed.notified() => {}, _ = clock => {} }
            let why = if room.expired.load(SeqCst) {
                note = Some("Odanın süresi doldu ve silindi. İstersen yenisini aç.".into());
                EXPIRED
            } else {
                CLOSED
            };
            room.stop.store(true, SeqCst);
            room.end_stage(None);
            for m in std::mem::take(&mut *guard(&room.members)) {
                m.conn.close(0u8.into(), why);
            }
            guard(&room.waiting).clear();
            *guard(&room.ring) = None;
            *guard(&room.chat) = Default::default();
            room.changed(&sh, Ev::Quiet);
            // Kapanis haberi uyelere ulassin.
            let _ = tokio::join!(fast.close(), timeout(Duration::from_secs(3), ep.close()));
        }
        Err(e) => note = Some(format!("Oda açılamadı: {e:#}")),
    }
    let mut s = sh.lock();
    (s.room, s.host_busy) = (None, false);
    if note.is_some() {
        s.room_note = note;
    }
    drop(s);
    sh.repaint();
}

async fn serve(sh: &Arc<Shared>, room: &Arc<Room>, ep: &Endpoint, fast: &Arc<crate::fast::Fast>) {
    let publish = async {
        loop {
            let ready = || {
                room.ready.store(true, SeqCst);
                sh.repaint();
            };
            let code = room.code();
            if code::taken(&code, ep.id()).await {
                *guard(&room.code) = code::new_code();
                continue;
            }
            let _ = code::publish(code, ep.id(), true, || sh.lock().my_name.clone(), ready).await;
            room.ready.store(false, SeqCst);
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    };
    let accept = async {
        // Henuz girmemis baglantilar sinirli; girenler yeri bosaltir.
        let (slots, lobby) = (Arc::new(tokio::sync::Semaphore::new(32)), crate::safe::Lobby::default());
        while let Some(inc) = ep.accept().await {
            let Ok(slot) = slots.clone().try_acquire_owned() else { inc.refuse(); continue };
            let (sh, room, fast, lobby) = (sh.clone(), room.clone(), fast.clone(), lobby.clone());
            tokio::spawn(async move {
                if let Ok(Ok(door)) = timeout(Duration::from_secs(10), async { inc.await }).await {
                    let seat = lobby.sit(&door);
                    let come = enter(&sh, &room, &fast, &door, seat).await;
                    door.close(0u8.into(), b"bitti");
                    let Ok(Some(come)) = come else { return };
                    let conn = come.conn.clone();
                    let _ = member(&sh, &room, come, slot).await;
                    let cut = lost(why_closed(&conn).await.as_ref());
                    if room.gone(&conn, cut) {
                        room.changed(&sh, Ev::Out);
                    }
                    if conn.close_reason().is_none() {
                        conn.close(LOST.into(), b"koptu");
                    }
                }
            });
        }
    };
    tokio::join!(publish, accept);
}

/// Kayit izni daraldi mi?
fn narrowed(old: Option<Perm>, now: Option<Perm>) -> bool {
    let rec = |p: Option<Perm>| p.map(|p| p.record).unwrap_or_default();
    rec(now) < rec(old) || now.is_some_and(|p| p.record == Rec::Never)
}

/// Onaylanip dogrudan hatta gecmis kisi.
struct Come { conn: Connection, tx: SendStream, rx: RecvStream, id: EndpointId, name: String, my: String, code: String, resume: bool, back: bool, caps: u8 }

/// Kapida: denetim, onay, tasinma. None: geri cevrildi.
async fn enter(sh: &Arc<Shared>, room: &Arc<Room>, fast: &crate::fast::Fast, door: &Connection, seat: crate::safe::Seat) -> Result<Option<Come>> {
    let (mut tx, mut rx) = timeout(Duration::from_secs(10), door.accept_bi()).await??;
    let ToHost::Hello { name, code, resume, fast: theirs, .. } = timeout(Duration::from_secs(10), recv_max(&mut rx, MAX_HELLO)).await?? else {
        bail!("beklenmeyen mesaj");
    };
    let id = door.remote_id();
    let my = clean_name(&sh.lock().my_name);
    // Listendeki biri baska ad yazsa da oda onu senin bildigin adla gorur.
    let name = { let (s, n) = (sh.lock(), clean_name(&name)); s.known.get(&id.to_z32()).filter(|k| !same_nick(&k.name, &n)).map_or(n, |k| clean_name(&k.name)) };
    if sh.lock().known.get(&id.to_z32()).is_some_and(|k| k.perm.mode == Mode::Block) {
        return reject(&mut tx, door, "Karşı taraf bağlantını kabul etmiyor.").await.map(|_| None);
    }
    let first = { let all = room.members(); room.check(&all, id, &code, resume, false) };
    let back = match first {
        Ok(b) => b,
        Err(why) => return reject(&mut tx, door, why).await.map(|_| None),
    };
    drop(seat); // numarayi biliyor: artik oda sahibi karar verir
    if !back && let Err(why) = room.ask(sh, door, &name, &my).await {
        return reject(&mut tx, door, if room.stop.load(SeqCst) { "Oda kapandı." } else { why }).await.map(|_| None);
    }
    let (conn, tx, rx, caps) = fast.invite(door, &mut tx, theirs).await?;
    Ok(Some(Come { caps, conn, tx, rx, id, name, my, code, resume, back }))
}

async fn member(sh: &Arc<Shared>, room: &Arc<Room>, come: Come, slot: tokio::sync::OwnedSemaphorePermit) -> Result<()> {
    let Come { caps, conn, mut tx, mut rx, id, name, my, code, resume, back } = come;
    let conn = &conn;
    let mut snd = room.sound.load(SeqCst);
    let (ftx, mut frx) = mpsc::channel::<Packet>(HARD as usize);
    let (order, mut orders) = mpsc::channel::<ToViewer>(256);
    let (cams, mut cam_rx) = mpsc::channel(24);
    let perm_now = || sh.lock().known.get(&id.to_z32()).map(|k| k.perm);
    let tag = room.tag(id);
    // Yetki okunmasi ile listeye girme arasinda izin degisemez; sonrasini `set_perms` uygular.
    let gate = guard(&room.perm_gate);
    let (perm, never) = { let p = perm_now(); (p, p.is_some_and(|p| p.record == Rec::Never)) };
    let barred = perm.is_some_and(|p| p.mode == Mode::Block);
    let me = Member {
        rec: (!never && guard(&room.recs).get(&id).copied().unwrap_or(perm.is_some_and(|p| p.record == Rec::Allow))).into(), no_rec: never.into(), caps, tag, mic: false.into(), hand: false.into(), cam: false.into(), cam_turn: 0.into(), cam_gen: 0.into(), sees: false.into(), cams, cam_ok: Default::default(), since: Instant::now(),
        name, id, conn: conn.clone(), low: false.into(), fit: Mutex::new(Fit::new()), rate: Mutex::new(Rate::new(Instant::now())),
        flow: Flow::default(), seq: 0.into(), queued: 0.into(), need: true.into(), hears: false.into(), away: None.into(), tx: ftx, back: Back { tx: order, conn: conn.clone() },
    };
    let me = if barred { Err("Karşı taraf bağlantını kabul etmiyor.") } else { room.join(me, &my, &code, resume, !back) };
    drop(gate);
    let me = match me {
        Ok(m) => m,
        Err(why) => return reject(&mut tx, conn, why).await,
    };
    // Yeni gelen, kendinden once yazilanlari gormez.
    let mut next = guard(&room.chat).0;
    room.say("", &format!("{} {}", me.name, if back { "geri döndü" } else { "girdi" }));
    room.note(&me.name, id, if back { "geri döndü" } else { "onayınla girdi" });
    timeout(Duration::from_secs(10), send_caps(&mut tx, &ToViewer::Accepted { name: my, control: false, sound: snd, clip: false, monitors: 1 })).await??;
    drop(slot);
    room.changed(sh, Ev::In);

    let video = async {
        let mut v = timeout(STALL, conn.open_uni()).await??;
        v.set_priority(-1)?;
        while let Some((data, epoch)) = frx.recv().await {
            let Some(seq) = me.next(epoch == room.epoch.load(SeqCst)) else { continue };
            timeout(STALL, send_frame(&mut v, epoch as u8, seq, &data)).await??;
        }
        Ok::<_, anyhow::Error>(())
    };
    // Kayit iznini yalnizca `status` soyler: siraya girmis eski bir "evet" geri alinmis izni acamaz.
    let tell_rec = AtomicBool::new(false);
    let status = async {
        let (mut cur, mut info, mut load, mut turn, mut rec, mut talk, mut kbps) = (None, None, Cost::default(), 0u32, false, vec![], (cam::BPS / 1000) as u16);
        loop {
            if crate::net::overslept(&me.away) {
                conn.close(0u8.into(), b"bitti");
                return Ok(());
            }
            // Gosteren baskasiysa kayit izni gecmez: o izin vermedi.
            let other = room.presenter().is_some();
            let now = caps & CAP_ASK != 0 && !other && !me.no_rec.load(SeqCst) && (me.rec.load(SeqCst) || room.rec_all.load(SeqCst));
            if now != rec || tell_rec.swap(false, SeqCst) {
                rec = now;
                send(&mut tx, &ToViewer::Record(rec)).await?;
            }
            let mine = conn.stable_id();
            if rec {
                room.drop_rec_ask(|a| a.conn == mine);
            } else if room.drop_rec_ask(|a| a.conn == mine && (other || a.since.elapsed() > crate::net::ASK_FOR)).is_some() {
                send(&mut tx, &ToViewer::RecordNo).await?;
            }
            if caps & CAP_VOICE != 0 && turn % 5 == 0 {
                let mut now = room.voices();
                if caps & CAP_CAM == 0 {
                    now.iter_mut().for_each(|l| l.2 &= !(CAM_ON | CAM_GAG));
                }
                if caps & CAP_REACT == 0 {
                    now.iter_mut().for_each(|l| l.2 &= !HAND);
                }
                if now != talk {
                    talk = now;
                    send(&mut tx, &ToViewer::Voices { you: me.tag, list: talk.clone() }).await?;
                }
            }
            let era = room.era(); // once nesil, sonra durum
            let stage = guard(&room.stage).as_ref().map(|s| (s.id, s.name.clone(), s.hidden, s.cursor));
            let p = match &stage {
                Some(s) => s.3.filter(|_| s.0 != id && !s.2),
                None => room.screen(&capture::monitors()).as_ref().and_then(capture::cursor_in).filter(|_| !room.dark()),
            };
            if p != cur && !me.flow.away() {
                cur = p;
                send(&mut tx, &ToViewer::Cursor(p)).await?;
            }
            for (from, text, _) in room.news(&mut next) {
                send(&mut tx, &ToViewer::Chat { from, text }).await?;
            }
            let (hidden, by) = stage.map_or((room.dark(), None), |s| (s.2, Some(s.1)));
            if turn % 10 == 0 || matches!(&info, Some(ToViewer::Room { hidden: h, by: b, epoch: e, .. }) if *h != hidden || *b != by || *e != era) {
                let now = ToViewer::Room { names: room.members().iter().map(|m| m.name.clone()).collect(), left: room.left().as_secs().div_ceil(60) as u16, hidden, by, epoch: era };
                if info.as_ref() != Some(&now) {
                    send(&mut tx, &now).await?;
                    info = Some(now);
                }
            }
            if turn % 10 == 0 {
                let s = room.sound.load(SeqCst);
                if s != snd {
                    snd = s;
                    send(&mut tx, &ToViewer::Sound(s)).await?;
                }
                let f = |a: &AtomicU32| a.load(SeqCst).min(9999) as u16;
                let l = Cost { hw: room.load.0.load(SeqCst), enc: f(&room.load.1), cap: f(&room.load.2), trip: me.flow.delay().min(9999) as u16 };
                let k = (room.cam_bps() / 1000) as u16;
                if turn % 30 == 0 && me.cam.load(SeqCst) && k != kbps {
                    kbps = k;
                    send(&mut tx, &ToViewer::CamRate(k)).await?;
                }
                if turn % 30 == 0 && l != load {
                    load = l;
                    send(&mut tx, &ToViewer::Load(l)).await?;
                }
            }
            turn += 1;
            // Gosterene giden onaylar beklemesin: hiz ayari gecikmeyi onlardan olcer.
            let pause = tokio::time::sleep(Duration::from_millis(33));
            tokio::pin!(pause);
            loop {
                tokio::select! {
                    _ = &mut pause => break,
                    Some(m) = orders.recv() => timeout(STALL, send(&mut tx, &m)).await??,
                }
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Ekranini gosterirse goruntusu buradan gelir; izin verilmemisse okunmaz.
    let stage_in = async {
        let mut jobs = tokio::task::JoinSet::new();
        loop {
            let mut v = conn.accept_uni().await?;
            while jobs.try_join_next().is_some() {}
            if jobs.len() >= 4 {
                continue;
            }
            let (room, me) = (room.clone(), conn.stable_id());
            jobs.spawn(async move {
                while let Ok(f) = recv_frame(&mut v).await {
                    if !room.forward(me, f) {
                        return;
                    }
                }
            });
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Uyeden yalnizca bunlar dinlenir: fare, klavye ve pano mesajlari odada yok sayilir.
    let reader = async {
        let (mut pace, mut quick) = (Pace::new(), Pace::quick());
        let mut raised = None::<Instant>;
        loop {
            match recv_max::<ToHost>(&mut rx, MAX_HELLO).await? {
                ToHost::Ack(n) => me.flow.ack(n),
                ToHost::Refresh => me.need.store(true, SeqCst),
                ToHost::Sound(b) => me.hears.store(b, SeqCst),
                ToHost::Chat(t) => {
                    if pace.ok() {
                        room.say(&me.name, &t);
                        crate::sys::play(crate::sys::Tone::Message);
                        sh.repaint();
                    }
                }
                ToHost::Point { kind, x, y } => if quick.ok() {
                    room.point(sh, Some(id), &me.name, kind, (x, y));
                },
                ToHost::Ask { n, on: true } => {
                    let quiet = guard(&room.quiet).get(&id).is_some_and(|t| *t > Instant::now());
                    let mine = room.presenter().is_some_and(|p| p.1 == id);
                    if quiet || mine {
                        if quiet {
                            me.back.send(ToViewer::Present { n, on: false });
                        }
                        continue;
                    }
                    {
                        let mut a = guard(&room.asking);
                        let c = conn.stable_id();
                        if a.iter().any(|a| a.conn == c) {
                            continue;
                        }
                        a.retain(|a| a.id != id);
                        a.push(Asking { n, conn: c, id, name: me.name.clone(), since: Instant::now() });
                    }
                    room.changed(sh, Ev::Ask);
                    sh.nudge();
                }
                ToHost::Mic(on) => {
                    let gag = room.gagged(id);
                    let ok = !gag && room.open_talk();
                    me.mic.store(on && ok, SeqCst);
                    // Tam bu sirada sure dolmus ya da sahibi kapatmis olabilir; son soz onlarindir.
                    let ok = ok && if !room.gagged(id) && room.open_talk() { true } else { me.mic.store(false, SeqCst); false };
                    if on && !ok && pace.ok() {
                        me.back.send(ToViewer::MicOff { by: if gag { String::new() } else { "Oda".into() } });
                    }
                    sh.repaint();
                }
                ToHost::Away(n) => {
                    crate::net::nap(&me.away, &me.flow, n);
                    me.need.store(true, SeqCst); // arada kare kacirdi, tam kareden baslar
                }
                ToHost::Pause(on) => {
                    if me.flow.set_away(on) {
                        me.need.store(true, SeqCst);
                    }
                }
                ToHost::React(_) if caps & CAP_REACT == 0 => {}
                ToHost::React(0) => room.lower(&me),
                ToHost::React(1) => if pace.ok() && room.open_talk() && !me.hand.swap(true, SeqCst) {
                    // Indirip kaldirarak ust uste ses caldirilamasin, sohbet dolmasin.
                    let new = raised.is_none_or(|t| t.elapsed() > Duration::from_secs(15));
                    if new {
                        raised = Some(Instant::now());
                        room.say("", &format!("{} el kaldırdı", me.name));
                    }
                    room.changed(sh, if new { Ev::Hand } else { Ev::Quiet });
                },
                ToHost::React(k) => if pace.ok() {
                    room.mood(me.tag, &me.name, k);
                    sh.repaint();
                },
                ToHost::Cam { .. } if caps & CAP_CAM == 0 => {}
                ToHost::Cam { on, see, nth } => {
                    if me.sees.swap(see, SeqCst) != see {
                        guard(&me.cam_ok).clear();
                    }
                    if on == me.cam.load(SeqCst) && (!on || nth == me.cam_gen.load(SeqCst)) {
                        continue;
                    }
                    me.set_cam(false); // kapatip acmis: bastan
                    me.cam_gen.store(nth, SeqCst);
                    let mut why = None;
                    if on {
                        // Yer sayimi ile acma butundur: iki kisi ayni anda son yere giremez.
                        let _gate = guard(&room.cam_gate);
                        why = if room.cam_barred(id) { Some(0) } else if !room.open_talk() { Some(2) } else if room.cams_on() >= cam::MAX_ON { Some(1) } else { None };
                        me.set_cam(why.is_none());
                        // Tam bu sirada yasaklanmis ya da sure dolmus olabilir; son soz onlarindir.
                        if why.is_none() && (room.cam_barred(id) || !room.open_talk()) {
                            me.set_cam(false);
                            why = Some(2);
                        }
                    } else {
                        me.set_cam(false);
                    }
                    if pace.ok() {
                        if why.is_none() {
                            room.note(&me.name, id, if on { "kamerasını açtı" } else { "kamerasını kapattı" });
                        }
                    }
                    if let Some(w) = why {
                        me.back.send(ToViewer::CamOff(w));
                    }
                    sh.repaint();
                }
                ToHost::Hush(tag) => if pace.ok() {
                    room.hush(&me, tag);
                    sh.repaint();
                },
                ToHost::AskRecord => {
                    let quiet = guard(&room.rec_quiet).get(&id).is_some_and(|t| *t > Instant::now());
                    if me.no_rec.load(SeqCst) || room.presenter().is_some() {
                        me.back.send(ToViewer::RecordNo);
                    } else if me.rec.load(SeqCst) || room.rec_all.load(SeqCst) {
                        tell_rec.store(true, SeqCst);
                    } else if quiet {
                        me.back.send(ToViewer::RecordNo);
                    } else {
                        {
                            let (mut a, c) = (guard(&room.rec_asks), conn.stable_id());
                            if a.iter().any(|a| a.conn == c) {
                                continue;
                            }
                            a.push(Asking { n: 0, conn: c, id, name: me.name.clone(), since: Instant::now() });
                        }
                        guard(&room.rec_quiet).insert(id, Instant::now() + Duration::from_secs(10));
                        room.changed(sh, Ev::Ask);
                        sh.nudge();
                    }
                }
                ToHost::Ask { n, on: false } => {
                    {
                        // Isteyip vazgecerek ust uste ses caldirilamasin.
                        let mut a = guard(&room.asking);
                        if a.iter().any(|a| a.conn == conn.stable_id() && a.n == n) {
                            a.retain(|a| a.id != id);
                            guard(&room.quiet).insert(id, Instant::now() + Duration::from_secs(5));
                        }
                    }
                    room.end_stage(Some((conn.stable_id(), Some(n))));
                    sh.repaint();
                }
                ToHost::Stage { cursor, hidden, era } => {
                    if let Some(s) = guard(&room.stage).as_mut().filter(|s| s.conn == conn.stable_id()) {
                        if s.hidden != hidden || s.era != era {
                            (s.hidden, s.era, s.show_need) = (hidden, era, true);
                            room.epoch.fetch_add(1, SeqCst);
                            room.all_need();
                            s.back.send(ToViewer::Key(0));
                        }
                        s.cursor = cursor;
                    }
                }
                _ => {}
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Konusmasi once buraya gelir, izni varsa dagitilir.
    let ears = async {
        let mut pace = Pace::voice();
        loop {
            let d = conn.read_datagram().await?;
            if d.len() < 5 || d.len() > voice::MAX || d[3] & 0x80 == 0 || !pace.ok() || !me.mic.load(SeqCst) || room.gagged(id) || !room.open_talk() {
                continue;
            }
            room.spread(me.tag, &d);
            if let Some(v) = room.voice() {
                v.heard(me.tag, u32::from_le_bytes(d[..4].try_into()?), &d[4..]);
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    // Digerlerinin kameralari: ekran yayinindan sonra gelir. Kapatilanin siradaki kareleri gonderilmez.
    let cam_out = async {
        let mut to = None;
        while let Some((tag, turn, d)) = cam_rx.recv().await {
            let live = || me.sees.load(SeqCst) && room.cam_turn(tag) == Some(turn);
            if !live() {
                guard(&me.cam_ok).remove(&tag);
            } else if !push_cam(&mut to, conn, tag, &d, live).await {
                // Akis bastan acilacak: herkes tam kareden baslar.
                let mut ok = guard(&me.cam_ok);
                while cam_rx.try_recv().is_ok() {}
                ok.clear();
            }
        }
        std::future::pending::<Result<()>>().await
    };
    // Onun kamerasi. Izinsiz, cok sik ya da cok buyuk kareler dagitilmaz.
    let cam_in = async {
        if caps & CAP_CAM == 0 {
            return std::future::pending::<Result<()>>().await;
        }
        let (mut pace, mut left, mut at) = (Pace::cam(), 200_000.0f32, Instant::now());
        loop {
            let (_, mut s) = conn.accept_bi().await?;
            let mut whole = None;
            if let Some(c) = room.cam() {
                c.restart(me.tag);
            }
            while let Ok((nth, d)) = recv_cam(&mut s).await {
                left = (left + at.elapsed().as_secs_f32() * 70_000.0).min(200_000.0);
                at = Instant::now();
                let key = nal_kinds(&d).0;
                let turn = room.cam_turn(me.tag).filter(|_| nth == me.cam_gen.load(SeqCst));
                if turn.is_none() || !pace.ok() || d.len() as f32 > left || whole != turn && !key || !cam::fair(&d) {
                    whole = None; // aradan kare eksildi, sonrakiler cozulemez
                    continue;
                }
                whole = turn;
                left -= d.len() as f32;
                if let Some(c) = room.cam() {
                    c.seen(me.tag, d.clone());
                }
                room.cam_spread(me.tag, turn.unwrap_or(0), d, key);
            }
        }
    };
    tokio::select! { r = video => r, r = status => r, r = reader => r, r = ears => r, r = stage_in => r, r = cam_out => r, r = cam_in => r, _ = conn.closed() => Ok(()) }
}

/// Uyelerin hizina bakar, yetismeyeni kucuk goruntuye alir. Ortak hiz icin carpan doner.
/// `first`: oda tam boydayken biri ilk kez yetisemezse kucuk goruntuye dusurulmez, true yazilir ve oda 720p'ye iner.
fn tune(all: &[&Arc<Member>], bps: u32, fixed: bool, mut first: Option<&mut bool>) -> Option<f32> {
    let now = Instant::now();
    let ks: Vec<_> = all.iter().filter(|m| m.flow.delay() > 0)
        .map(|m| { let r = is_relay(&m.conn); (m, r, guard(&m.rate).tick(now, m.flow.delay(), r)) }).collect();
    let mut high: Vec<f32> = ks.iter().filter(|k| !k.0.low.load(SeqCst)).map(|k| k.2).collect();
    high.sort_by(f32::total_cmp);
    let fine = high.iter().any(|k| *k >= 1.0);
    // Gosterenin iki katmani kisi degildir, birbirine donusmez.
    for (m, relay, k) in ks.iter().filter(|_| !fixed) {
        let mut f = guard(&m.fit);
        if f.tick(*k, *relay, fine || bps <= 1_200_000) {
            if f.low && !relay && f.wait == Fit::new().wait && let Some(x) = first.as_deref_mut() {
                (f.low, f.bad, *x) = (false, 0, true);
                continue;
            }
            m.need.store(true, SeqCst);
            m.low.store(f.low, SeqCst);
        }
    }
    high.get(high.len() / 2).copied()
}

fn drop_stalled(room: &Room, all: &[Arc<Member>]) {
    for m in all.iter().filter(|m| m.flow.oldest().is_some_and(|t| t > STALL)) {
        guard(&room.grace).insert(m.id, (Instant::now() + GRACE, None));
        m.conn.close(LOST.into(), b"yanit yok");
    }
}

/// Uyenin kendi ekranini odaya gostermesi. Goruntu oda sahibine gider, o dagitir:
/// uyeler birbirinin adresini gormez, oda sahibi istedigi an keser.
pub struct Present {
    pub n: u32,
    pub room: Arc<Room>,
    layers: [Arc<Member>; 2],
}

/// Uyenin gostermek icin sectigi ekran ve istegin numarasi.
#[derive(Clone, Copy)]
pub struct Wish {
    pub n: u32,
    /// Fiziksel ekranin kimligi: onay gelene kadar cikarilirsa baska ekran acilmaz.
    pub screen: u64,
}

impl Wish {
    pub fn new(screen: u64) -> Self {
        static N: AtomicU32 = AtomicU32::new(1);
        Self { n: N.fetch_add(1, SeqCst), screen }
    }
    pub fn stale(&self) -> bool {
        if crate::window::is_window(self.screen) {
            return crate::window::place(self.screen).is_none();
        }
        !capture::monitors_now().iter().any(|m| m.id == self.screen)
    }
}

pub type Layers = [mpsc::Receiver<Packet>; 2];

impl Present {
    pub fn start(sh: &Shared, conn: &Connection, w: Wish) -> (Arc<Self>, Layers) {
        let room = Arc::new(Room { solo: true, ..Room::new() });
        room.pick(w.screen);
        let layer = |low: bool| {
            let (tx, rx) = mpsc::channel(HARD as usize);
            let m = Member {
                name: String::new(), id: conn.remote_id(), conn: conn.clone(), low: low.into(), fit: Mutex::new(Fit::new()), rate: Mutex::new(Rate::new(Instant::now())),
                flow: Flow::default(), seq: 0.into(), queued: 0.into(), need: true.into(), hears: false.into(), away: None.into(), rec: false.into(), no_rec: true.into(), caps: 0, tag: 0, mic: false.into(), hand: false.into(), cam: false.into(), cam_turn: 0.into(), cam_gen: 0.into(), sees: false.into(), cams: mpsc::channel(1).0, cam_ok: Default::default(), since: Instant::now(), tx, back: Back { tx: mpsc::channel(1).0, conn: conn.clone() },
            };
            (Arc::new(m), rx)
        };
        let ((a, ra), (b, rb)) = (layer(false), layer(true));
        guard(&room.members).push(a.clone());
        let r = room.clone();
        std::thread::spawn(move || {
            let _ = stream(&r);
            r.close();
        });
        room.changed(sh, Ev::Quiet);
        (Arc::new(Self { n: w.n, room, layers: [a, b] }), [ra, rb])
    }
    pub fn over(&self) -> bool {
        self.room.stop.load(SeqCst)
    }
    pub fn end(&self, sh: &Shared) {
        self.room.close();
        guard(&self.room.members).clear();
        self.room.changed(sh, Ev::Quiet);
    }
    pub fn took(&self, layer: u8, seq: u32) {
        if let Some(m) = self.layers.get(layer as usize) {
            m.flow.ack(seq);
        }
    }
    pub fn key(&self, layer: u8) {
        if let Some(m) = self.layers.get(layer as usize) {
            m.need.store(true, SeqCst);
        }
    }
    pub fn want(&self, bps: u32, low: bool) {
        self.room.cap.store(bps.max(codec::MIN_BPS), SeqCst);
        let mut all = guard(&self.room.members);
        if !self.over() && low != (all.len() > 1) {
            self.layers[1].need.store(true, SeqCst);
            all.truncate(1);
            if low {
                all.push(self.layers[1].clone());
            }
        }
    }

    /// Bitene kadar kareleri ve imleci oda sahibine gonderir.
    pub async fn pump(&self, sh: &Shared, conn: &Connection, [a, b]: Layers, out: &mpsc::UnboundedSender<ToHost>) {
        let send_layer = async |layer: u8, mut q: mpsc::Receiver<Packet>| {
            let mut v = None;
            let tag = ((self.n & 127) as u8) << 1 | layer;
            while let Some((data, epoch)) = q.recv().await {
                if self.over() {
                    break; // bittikten sonra siradakiler de gitmez
                }
                let Some(seq) = self.layers[layer as usize].next(epoch == self.room.epoch.load(SeqCst)) else { continue };
                if v.is_none() {
                    let s = timeout(STALL, conn.open_uni()).await??;
                    s.set_priority(-1)?;
                    v = Some(s);
                }
                timeout(STALL, send_frame(v.as_mut().unwrap(), tag, (epoch & 0xff) << 24 | seq & 0xff_ffff, &data)).await??;
            }
            Ok::<_, anyhow::Error>(())
        };
        let watch = async {
            let (mut last, mut hid) = (None, false);
            while !self.over() && !self.room.lost() {
                let era = self.room.era(); // once nesil, sonra durum
                let hidden = self.room.dark();
                let cursor = self.room.screen(&capture::monitors()).as_ref().and_then(capture::cursor_in).filter(|_| !hidden);
                if last != Some((cursor, hidden, era)) {
                    last = Some((cursor, hidden, era));
                    let _ = out.send(ToHost::Stage { cursor, hidden, era });
                }
                if hid != hidden {
                    hid = hidden;
                    self.room.changed(sh, Ev::Quiet);
                }
                tokio::time::sleep(Duration::from_millis(33)).await;
            }
        };
        tokio::select! { _ = send_layer(0, a) => {}, _ = send_layer(1, b) => {}, _ = watch => {} }
        self.end(sh);
        let _ = out.send(ToHost::Ask { n: self.n, on: false });
    }
}

/// Deneme: karelerin suresi nereye gidiyor (us): bekletme, yakalama, sikistirma, kare sayisi, bos tur.
#[cfg(test)]
static SPENT: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];
#[cfg(test)]
fn spent(i: usize, d: Duration) {
    SPENT[i].fetch_add(d.as_micros() as u64, SeqCst);
}

/// Ekranda gercekten degisen kareler: test, duran ekranla donan goruntuyu boyle ayirir.
#[cfg(test)]
pub static FRESH: AtomicU32 = AtomicU32::new(0);

/// Yakala, sikistir, dagit.
fn stream(room: &Room) -> Result<()> {
    let (mut cap, mut hi, mut lo) = (None::<capture::Capturer>, None::<AnyEnc>, None::<(Enc, usize, usize, bool)>);
    let (mut hw_ok, mut slow, mut fps, mut settle) = (true, false, codec::FPS, 0u32);
    let (mut motion, mut load, mut small, mut beat) = (Motion::new(), Load::new(), vec![], Beat::new());
    // Yayin: ekran karti varsa hareketli goruntu de tam boydur; hat dar gelirse 720p'ye inilir, acilinca geri cikilir.
    let (mut lean, mut lean_at, mut hold_off) = (false, Instant::now(), 12);
    let (mut set, mut seen) = ((0, u8::MAX, false), None);
    let long_ago = Instant::now() - Duration::from_secs(5);
    let mut last_look = Instant::now();
    let (mut stage_of, mut want) = (None::<usize>, codec::START_BPS);
    let (mut last_rate, mut last_key, mut last_lo, mut last_lo_key, mut waiting) = (Instant::now(), long_ago, long_ago, long_ago, None::<Instant>);
    while !room.stop.load(SeqCst) {
        let start = Instant::now();
        // Uygulamasi arka planda olan telefona goruntu hazirlanmaz; donunce tam kareden baslar.
        let all: Vec<_> = room.members().into_iter().filter(|m| !m.flow.away()).collect();
        if all.is_empty() {
            // Kimse yokken ekran yakalanmaz: acik unutulan oda PC'yi yormaz.
            (cap, hi, lo) = (None, None, None);
            room.bps.store(0, SeqCst);
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let stage = guard(&room.stage).as_ref().map(|s| (s.conn, s.id, s.back.clone()));
        if let Some((conn, id, back)) = stage {
            // Baska biri gosteriyor: burada hicbir sey yakalanmaz, yalnizca onun hizi yonetilir.
            (cap, hi, lo) = (None, None, None);
            if stage_of != Some(conn) {
                (stage_of, want) = (Some(conn), codec::START_BPS);
            }
            drop_stalled(room, &all);
            let (lows, highs): (Vec<_>, Vec<_>) = all.iter().filter(|m| m.id != id).partition(|m| m.low.load(SeqCst));
            if highs.iter().any(|m| m.waits_key()) && last_key.elapsed() > Duration::from_millis(300) {
                last_key = Instant::now();
                back.send(ToViewer::Key(0));
            }
            if lows.iter().any(|m| m.waits_key()) && last_lo_key.elapsed() > Duration::from_millis(600) {
                last_lo_key = Instant::now();
                back.send(ToViewer::Key(1));
            }
            if last_rate.elapsed() > TICK {
                last_rate = Instant::now();
                let others: Vec<_> = lows.iter().chain(&highs).copied().collect();
                // Dagitimla ayni kilit: katman degisirken eski katmanin karesi araya girmesin.
                let k = { let _s = guard(&room.stage); tune(&others, want, false, None).unwrap_or(1.0) };
                if highs.is_empty() {
                    want = codec::HW_MAX_BPS / 2; // buyuk goruntuyu yalnizca oda sahibi izliyor
                }
                want = ((want as f32 * k) as u32).clamp(300_000, codec::HW_MAX_BPS.min(UPLOAD / others.len().max(1) as u32));
                room.bps.store(want, SeqCst);
                back.send(ToViewer::Want { bps: want, low: others.iter().any(|m| m.low.load(SeqCst)) });
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        stage_of = None;
        let epoch = room.epoch.load(SeqCst); // once nesil, sonra durum okunur
        if room.dark() {
            // Yeniden gosterilince herkes tam kareyle baslar.
            cap = None;
            for m in &all {
                m.need.store(true, SeqCst);
            }
            std::thread::sleep(Duration::from_millis(30));
            continue;
        }
        if last_look.elapsed() > Duration::from_millis(100) {
            last_look = Instant::now();
            // Cikarildi, cozunurlugu ya da yeri degisti.
            if cap.is_some() && !matches!((room.screen(&capture::monitors()), seen), (Some(a), Some(b)) if a.same_source(&b)) {
                cap = None;
            }
        }
        drop_stalled(room, &all);
        motion.tick(start, hi.as_ref().is_some_and(|e| e.is_hw()));
        let now = (room.screen.load(SeqCst), if room.solo && is_relay(&all[0].conn) { 2 } else { room.quality.load(SeqCst) }, motion.on);
        if now != set {
            if now.0 != set.0 {
                lo = None;
            }
            (set, cap) = (now, None);
        }
        let (lows, highs): (Vec<_>, Vec<_>) = all.iter().partition(|m| m.low.load(SeqCst));
        if cap.is_none() {
            let ms = capture::monitors_now();
            let size = if set.1 == 2 || (set.1 == 0 && motion.on && (!hw_ok || slow || lean)) { (1280, 800) } else { (1920, 1200) };
            seen = room.screen(&ms).filter(|m| m.id == set.0);
            match seen.ok_or_else(|| anyhow!("ekran yok")).and_then(|m| capture::Capturer::new(m, size)) {
                Ok(c) => cap = Some(c),
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(500)); // kilit ya da izin ekrani
                    continue;
                }
            }
            let bps = hi.take().map_or((UPLOAD / 3 / all.len() as u32).clamp(1_500_000, codec::START_BPS), |e| e.bitrate()).min(room.cap.load(SeqCst));
            room.bps.store(bps, SeqCst);
        }
        let Some(c) = cap.as_mut() else { continue };
        if highs.is_empty() {
            hi = None;
        } else if hi.is_none() {
            let bps = room.bps.load(SeqCst).max(codec::MIN_BPS);
            fps = codec::FPS;
            if hw_ok {
                let f = if c.w <= 1280 || !slow { 60.0 } else { codec::FPS };
                match AnyEnc::open(c, bps, f) {
                    Ok(e) => (hi, fps) = (Some(e), f),
                    Err(_) => hw_ok = false,
                }
            }
            if hi.is_none() {
                hi = Some(AnyEnc::Soft(Enc::new(bps.min(codec::MAX_BPS), fps, motion.on || set.1 == 2)?));
            }
            load = Load::new();
        }
        // Cogunluk doluysa bekle. Tek kisi doluysa digerleri beklemez, o kare atlar.
        let hold = highs.iter().filter(|m| m.full(fps)).count() * 2 > highs.len();
        if hold {
            waiting.get_or_insert(start);
            // Kucuk goruntudekiler buyuktekileri beklemez.
            if lows.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
        }
        let blocked = if hold { Duration::ZERO } else { waiting.take().map_or(Duration::ZERO, |t| t.elapsed()) };
        #[cfg(test)]
        let t_grab = Instant::now();
        let got = c.grab(50);
        #[cfg(test)]
        {
            FRESH.fetch_add(matches!(got, Ok(true)) as u32, SeqCst);
            spent(0, blocked);
            spent(1, t_grab.elapsed());
            spent(if matches!(got, Ok(true)) { 3 } else { 4 }, Duration::from_micros(1));
        }
        let fresh = match got {
            Ok(true) => { settle = 20; true }
            Ok(false) if !c.has() => continue,
            Ok(false) if settle > 0 => { settle -= !hold as u32; false }
            Ok(false) if all.iter().any(|m| m.waits_key()) => false,
            Ok(false) => continue,
            Err(_) => {
                cap = None;
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if room.epoch.load(SeqCst) != epoch {
            // Kare alinirken gizlendi (belki geri de acildi): icindeki goruntu tamamen atilir.
            cap = None;
            all.iter().for_each(|m| m.need.store(true, SeqCst));
            continue;
        }
        if let Some(enc) = hi.as_mut().filter(|_| !hold) {
            if highs.iter().any(|m| m.waits_key()) && last_key.elapsed() > Duration::from_millis(300) {
                last_key = Instant::now();
                enc.keyframe();
            }
            let t = Instant::now();
            let data = match enc.encode_shot(c) {
                Ok(d) => d,
                Err(_) if enc.is_hw() => {
                    (hw_ok, hi, cap) = (false, None, None);
                    continue;
                }
                Err(e) => return Err(e),
            };
            #[cfg(test)]
            spent(2, t.elapsed());
            smooth(&room.load.1, t.elapsed().as_millis());
            room.load.0.store(enc.is_hw(), SeqCst);
            if fresh {
                smooth(&room.load.2, c.work.as_millis());
                motion.frame(data.is_empty());
                if load.frame(t.elapsed(), blocked) && enc.is_hw() && c.w > 1280 && !slow {
                    (slow, cap) = (true, None);
                    continue;
                }
            }
            let mut next = Some(data).filter(|d| !d.is_empty());
            while let Some(d) = next {
                let (key, d) = (nal_kinds(&d).0, Arc::new(d));
                let s = guard(&room.stage);
                // Sikistirma sirasinda karartildiysa bu kare de gitmez.
                if s.is_none() && room.epoch.load(SeqCst) == epoch {
                    highs.iter().for_each(|m| m.deliver(&d, key, epoch));
                }
                drop(s);
                next = enc.more();
            }
        }
        let relay = lows.iter().any(|m| is_relay(&m.conn));
        let low_fps = if relay { codec::RELAY_FPS } else { 12.0 };
        if lows.is_empty() {
            lo = None;
        } else if last_lo.elapsed().as_secs_f32() >= 0.95 / low_fps {
            last_lo = Instant::now();
            let (w, h) = capture::fit(c.w, c.h, 960, 600);
            if !matches!(&lo, Some((_, a, b, r)) if (*a, *b, *r) == (w, h, relay)) {
                lo = Some((Enc::new(if relay { codec::RELAY_BPS } else { 700_000 }, low_fps, true)?, w, h, relay));
            }
            if let Some((enc, ..)) = lo.as_mut() {
                let (cw, ch) = (c.w, c.h);
                match c.pixels() {
                    Ok(p) => capture::scale(p, cw * 4, cw, ch, &mut small, w, h),
                    Err(_) => {
                        cap = None;
                        continue;
                    }
                }
                if lows.iter().any(|m| m.waits_key()) && last_lo_key.elapsed() > Duration::from_millis(600) {
                    last_lo_key = Instant::now();
                    enc.keyframe();
                }
                let d = Arc::new(enc.encode(&small, w, h)?);
                if !d.is_empty() {
                    let key = nal_kinds(&d).0;
                    let s = guard(&room.stage);
                    if s.is_none() && room.epoch.load(SeqCst) == epoch {
                        lows.iter().for_each(|m| m.deliver(&d, key, epoch));
                    }
                }
            }
        }
        if last_rate.elapsed() > TICK {
            last_rate = Instant::now();
            let bps = hi.as_ref().map_or(0, |e| e.bitrate());
            let full = set.1 == 0 && motion.on && !lean && !slow && c.w > 1280 && hi.as_ref().is_some_and(|e| e.is_hw());
            let mut soften = false;
            let k = {
                // Tam bu sirada baskasi gostermeye basladiysa hizini o dal yonetir.
                let s = guard(&room.stage);
                if s.is_some() {
                    continue;
                }
                tune(&all.iter().collect::<Vec<_>>(), bps, room.solo, full.then_some(&mut soften))
            };
            if soften {
                (lean, lean_at, cap) = (true, Instant::now(), None);
                continue;
            }
            if let (Some(enc), Some(k)) = (hi.as_mut(), k) {
                let max = (UPLOAD / all.len() as u32).min(if enc.is_hw() { codec::WATCH_MAX_BPS } else { codec::MAX_BPS }).min(room.cap.load(SeqCst));
                if (k != 1.0 || bps > max) && !enc.set_bitrate(((bps as f32 * k) as u32).min(max)) {
                    cap = None;
                }
                let b = enc.bitrate();
                room.bps.store(b, SeqCst);
                let turn = if lean { b > 7_500_000.min(max / 10 * 9) } else { b < 3_500_000.min(max / 10 * 9) };
                if set.1 == 0 && motion.on && enc.is_hw() && !slow && turn && lean_at.elapsed() > Duration::from_secs(hold_off) {
                    if lean {
                        hold_off = (hold_off * 2).min(120);
                    }
                    (lean, lean_at, cap) = (!lean, Instant::now(), None);
                }
            }
        }
        beat.wait(if hi.is_some() { fps } else { low_fps });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::endpoint::RecvStream;

    #[test]
    fn names_follow_the_computer() {
        let (r, a, b) = (Room::new(), SecretKey::generate().public(), SecretKey::generate().public());
        assert!(r.title(a, "Ali (pc)", "Ev (ev)", vec![]) == ("Ali (pc)".into(), Seen::New));
        guard(&r.names).insert(a, "Ali (pc)".into());
        // Ali ciktiktan sonra da adi onundur; geri donunce baska ad yazsa bile ayni adla gorunur.
        assert!(r.title(b, "Ali (pc)", "Ev (ev)", vec![]) == ("Ali 2 (pc)".into(), Seen::Twin));
        assert!(r.title(b, "AIi (baska)", "Ev (ev)", vec![]) == ("AIi (baska)".into(), Seen::Twin));
        assert!(r.title(b, "Ev (ev)", "Ev (ev)", vec![]) == ("Ev 2 (ev)".into(), Seen::Twin));
        assert!(r.title(a, "Ev (ev)", "Ev (ev)", vec![]) == ("Ali (pc)".into(), Seen::Back));
    }

    #[test]
    fn slow_member_steps_down_and_tries_again() {
        let mut f = Fit::new();
        // Herkes yavaslarken kimse dusurulmez, ortak hiz iner.
        assert!((0..30).all(|_| !f.tick(0.85, false, false)));
        let mut f = Fit::new();
        assert_eq!((1..).find(|_| f.tick(0.85, false, true)), Some(8));
        assert!(f.low);
        assert_eq!((1..).find(|_| f.tick(1.06, false, true)), Some(50));
        assert!(!f.low && f.wait == 100);
        assert!(f.tick(1.06, true, false) && f.low && (0..200).all(|_| !f.tick(1.06, true, false)));
    }

    async fn peer(name: &str) -> (Arc<Shared>, Endpoint) {
        let sh = Arc::new(Shared::default());
        sh.lock().my_name = name.into();
        (sh, bind(SecretKey::generate()).await.unwrap())
    }

    async fn until(what: &str, secs: u64, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed().as_secs() < secs, "{what}: {secs} sn icinde olmadi");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        println!("{what}: {:?}", t.elapsed());
    }

    /// Kapiya geleni kabul eden oda sahibi.
    fn doorman(room: &Arc<Room>) {
        let r = Arc::downgrade(room);
        tokio::spawn(async move {
            while let Some(r) = r.upgrade() {
                r.waiting().iter().for_each(|w| r.answer(w.1, true));
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
    }

    impl Room {
        fn member_seq(&self, n: &str) -> u32 {
            self.members().iter().find(|m| m.name == n).map_or(0, |m| m.seq.load(SeqCst))
        }
    }

    /// Kareleri `lag` bekleyerek onaylayan uye: yavas internet gibi.
    async fn slow_guest(code: String, lag: Duration) {
        let ep = bind(SecretKey::generate()).await.unwrap();
        let code::Found { id, room, .. } = code::lookup(&ep, &code).await.unwrap();
        assert!(room);
        let h = crate::fast::Hello { name: "Yavas".into(), code, password: String::new(), resume: false };
        let crate::fast::Line { conn: c, mut tx, mut rx, ep: _ep } = crate::fast::knock(&ep, id, ROOM_ALPN, h, false, || {}).await.unwrap().unwrap();
        assert!(matches!(recv::<ToViewer>(&mut rx).await.unwrap(), ToViewer::Accepted { control: false, clip: false, .. }));
        let (atx, mut arx) = mpsc::unbounded_channel::<(Instant, u32)>();
        tokio::spawn(async move { while recv::<ToViewer>(&mut rx).await.is_ok() {} });
        tokio::spawn(async move {
            while let Some((t, n)) = arx.recv().await {
                tokio::time::sleep((t + lag).saturating_duration_since(Instant::now())).await;
                if send(&mut tx, &ToHost::Ack(n)).await.is_err() { return }
            }
        });
        let mut v: RecvStream = c.accept_uni().await.unwrap();
        let mut first = None;
        while let Ok((_, seq, _)) = recv_frame(&mut v).await {
            let quick = first.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(1500);
            // Ilk 1.5 sn hizli onaylanir ki bos yolun gecikmesi ogrenilsin (kare sayisi yetmez: 60 karede cok kisa surer).
            let _ = atx.send((if quick { Instant::now() - lag } else { Instant::now() }, seq));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_full_story() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        assert!(open(&h).is_none() && h.lock().host_busy);
        let run = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let code = room.code();
        let mut guests = vec![];
        for n in ["Ali", "Banu", "Can"] {
            let (sh, ep) = peer(n).await;
            let t = tokio::spawn(view(sh.clone(), ep.clone(), Target::Code(code.clone()), String::new()));
            guests.push((sh, ep, t));
        }
        until("herkes goruyor", 30, || guests.iter().all(|g| g.0.frames.load(SeqCst) > 0)).await;
        until("uye listesi", 5, || guests.iter().all(|g| g.0.lock().view.as_ref().is_some_and(|v| v.room.as_ref().is_some_and(|r| r.names.len() == 3)))).await;
        // Kimse kisilere eklenmez, izleyen kontrol alamaz.
        assert!(h.lock().connected_to.is_none() && guests.iter().all(|g| g.0.lock().connected_to.is_none()));
        assert!(guests.iter().all(|g| !g.0.lock().view.as_ref().unwrap().control));

        let slow = tokio::spawn(slow_guest(code.clone(), Duration::from_millis(400)));
        until("yavas uye kucuk goruntude", 30, || room.members().iter().any(|m| m.name == "Yavas" && m.low.load(SeqCst))).await;
        assert!(room.members().iter().all(|m| m.name == "Yavas" || !m.low.load(SeqCst)), "hizli uye de dustu");
        let count = || guests.iter().map(|g| g.0.frames.load(SeqCst)).collect::<Vec<_>>();
        let a = count();
        tokio::time::sleep(Duration::from_secs(5)).await;
        let rate: Vec<_> = count().iter().zip(&a).map(|(b, a)| (b - a) / 5).collect();
        println!("yavas uye varken digerleri: {rate:?} kare/sn, kisi basi {:.1} Mbit, sikistirma {} ms", room.bps.load(SeqCst) as f32 / 1e6, room.load.1.load(SeqCst));
        assert!(rate.iter().max().unwrap() - rate.iter().min().unwrap() <= 6, "uyeler esit degil: {rate:?}");

        // Cikarilan geri giremez; kilitli odaya yeni kimse giremez.
        let ali = guests[0].1.id();
        room.kick(ali);
        let msg = |g: &Shared| g.lock().view_msg.clone().unwrap_or_default();
        until("cikarildi", 5, || msg(&guests[0].0) == "Odadan çıkarıldın.").await;
        view(guests[0].0.clone(), guests[0].1.clone(), Target::Code(code.clone()), String::new()).await;
        assert_eq!(msg(&guests[0].0), "Bu odadan çıkarıldın.");
        room.locked.store(true, SeqCst);
        let (late, lep) = peer("Gec").await;
        view(late.clone(), lep.clone(), Target::Code(code.clone()), String::new()).await;
        assert_eq!(msg(&late), "Oda kilitli, yeni kimse alınmıyor.");
        assert_eq!(late.frames.load(SeqCst), 0);

        room.close();
        until("oda kapandi", 5, || guests[1..].iter().all(|g| msg(&g.0) == "Oda kapandı.")).await;
        timeout(Duration::from_secs(5), run).await.expect("oda gorevi bitmedi").unwrap();
        assert!(h.lock().room.is_none() && !h.lock().host_busy && room.members().is_empty());
        view(late.clone(), lep, Target::Code(code), String::new()).await;
        assert!(msg(&late).starts_with("Bu numara bulunamadı"), "{}", msg(&late));
        slow.abort();
    }

    /// Onay, yeniden onay, kopunca donus, sohbet, ekran gizleme ve sure.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_door_chat_and_clock() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        let task = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        let (g, ep) = peer("ev").await; // oda sahibiyle ayni isim
        let enter = || tokio::spawn(view(g.clone(), ep.clone(), Target::Code(room.code()), String::new()));
        let asks = || room.waiting().len() == 1;
        let sees = || g.lock().view.is_some();

        // Red: goruntu yok, isim ayirt edilir.
        let t = enter();
        until("kapida", 25, asks).await;
        assert_eq!(room.waiting()[0].0, "ev 2");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(room.members().is_empty() && !sees(), "onaysiz girdi");
        room.answer(ep.id(), false);
        t.await.unwrap();
        assert_eq!(g.lock().view_msg.as_deref(), Some("Oda sahibi kabul etmedi."));

        // Kabul, sohbet iki yonde.
        let t = enter();
        until("yeniden kapida", 25, asks).await;
        room.answer(ep.id(), true);
        until("goruntu", 15, || g.frames.load(SeqCst) > 0).await;
        room.say("Ev", "merhaba");
        let tx = || g.lock().view.as_ref().unwrap().tx.clone();
        for i in 0..20 {
            tx().send(ToHost::Chat(format!("satir {i}"))).unwrap();
        }
        let lines = || g.lock().view.as_ref().map(|v| v.talk.lines.to_vec()).unwrap_or_default();
        until("sohbet", 5, || lines().iter().any(|l| (l.0.as_str(), l.1.as_str()) == ("ev 2", "satir 0")) && lines().iter().any(|l| l.0 == "Ev")).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let n = room.lines().iter().filter(|l| l.0 == "ev 2").count();
        assert!((5..=7).contains(&n), "sohbet siniri tutmadi: {n}");

        // Gizliyken tek kare gitmez, gosterince surer.
        room.hide(true);
        until("gizli", 3, || g.lock().view.as_ref().unwrap().room.as_ref().unwrap().hidden).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let a = room.members()[0].seq.load(SeqCst);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(room.members()[0].seq.load(SeqCst), a, "gizliyken kare gitti");
        assert!(g.lock().view.as_ref().unwrap().cursor.is_none());
        // Hizli gizle-goster iki degisim sayilir; ayni duruma basmak sayilmaz.
        let v = room.veil.load(SeqCst);
        room.hide(true);
        assert_eq!(room.veil.load(SeqCst), v);
        room.hide(false);
        room.hide(true);
        room.hide(false);
        assert!(room.veil.load(SeqCst) == v + 3 && !room.hidden());
        until("yeniden gorunur", 5, || room.members()[0].flow.acked() > a).await;

        // Kopan onaysiz doner.
        let old = room.members()[0].conn.clone();
        old.close(LOST.into(), b"deneme");
        guard(&room.grace).insert(ep.id(), (Instant::now() + GRACE, None));
        until("koptu", 5, || room.members().iter().all(|m| m.conn.stable_id() != old.stable_id())).await;
        until("onaysiz dondu", 20, || room.members().len() == 1 && sees()).await;
        assert!(room.waiting().is_empty());

        // Kendisi cikan yeniden onaya duser.
        let c = g.lock().view.as_ref().unwrap().conn.clone();
        c.close(0u8.into(), b"kesildi");
        t.await.unwrap();
        until("cikti", 5, || room.members().is_empty()).await;
        no_free_return(&room, &ep).await;

        // Uzatma yalnizca son bes dakikada; suresi dolunca oda silinir.
        let before = room.left();
        room.extend(60);
        assert!(room.left() <= before);
        *guard(&room.ends) = Instant::now() + Duration::from_secs(200);
        room.extend(60);
        assert!(room.left() > Duration::from_secs(3700));
        let t = enter();
        until("son giris", 25, asks).await;
        room.answer(ep.id(), true);
        until("icerde", 10, sees).await;
        *guard(&room.ends) = Instant::now() + Duration::from_secs(1);
        timeout(Duration::from_secs(12), task).await.expect("suresi doldu ama kapanmadi").unwrap();
        t.await.unwrap();
        assert_eq!(g.lock().view_msg.as_deref(), Some("Odanın süresi doldu."));
        assert!(h.lock().room.is_none() && h.lock().room_note.is_some() && room.lines().is_empty());
    }

    /// Sure dolunca yayin durur, uzatinca surer. Kayit izni kisi kisi ve toplu; baskasinin ekrani kaydedilmez.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_time_and_recording() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        room.set_life(15);
        assert!((890..=900).contains(&room.left().as_secs()) && !room.may_extend());
        let task = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let (g, ep) = peer("Ali").await;
        let t = tokio::spawn(view(g.clone(), ep.clone(), Target::Code(room.code()), String::new()));
        until("goruyor", 30, || g.frames.load(SeqCst) > 0).await;
        let state = || { let s = g.lock(); let v = s.view.as_ref().unwrap(); (v.record, v.asked, v.room.as_ref().unwrap().left, v.room.as_ref().unwrap().hidden) };
        let id = ep.id();

        // Kayit: istek, ret, ust uste istek, izin, geri alma.
        let ask = || { let mut s = g.lock(); let v = s.view.as_mut().unwrap(); v.asked = Asked::Waiting; v.tx.send(ToHost::AskRecord).unwrap() };
        let waits = || room.rec_asking().len() == 1;
        g.reel_start();
        assert!(!g.reel.on(), "izinsiz kayit");
        ask();
        until("kayit istegi", 5, waits).await;
        room.allow_rec(id, false);
        until("ret", 5, || matches!(state().1, Asked::Refused(_))).await;
        ask();
        until("sessiz ret", 5, || matches!(state().1, Asked::Refused(_))).await;
        assert!(!waits());
        guard(&room.rec_quiet).clear();
        ask();
        until("yeniden istek", 5, waits).await;
        room.allow_rec(id, true);
        until("kayit basladi", 5, || state().0 && g.reel.on()).await;
        until("goruntu birikti", 10, || g.reel.look().seconds >= 1).await;
        room.set_rec(&room.members()[0], false);
        until("geri alindi, silindi", 5, || !state().0 && !g.reel.on() && g.reel.look().seconds == 0).await;
        room.set_rec_all(true);
        until("herkese acik", 5, || state().0).await;

        // Ekranini baskasi gosterirken oda sahibinin izni gecmez.
        let (b, be) = peer("Banu").await;
        tokio::spawn(seen(b.clone(), be.clone(), room.code()));
        until("Banu goruyor", 30, || b.frames.load(SeqCst) > 0).await;
        g.reel_start();
        assert!(g.reel.on());
        {
            let mut s = b.lock();
            let v = s.view.as_mut().unwrap();
            let w = Wish::new(capture::monitors()[0].id);
            v.tx.send(ToHost::Ask { n: w.n, on: true }).unwrap();
            v.room.as_mut().unwrap().wish = Some(w);
        }
        until("Banu istiyor", 5, || !room.asking().is_empty()).await;
        room.allow(&h, be.id(), true);
        until("Banu gosteriyor, kayit durdu", 10, || !state().0 && !g.reel.on()).await;
        ask();
        until("o sirada istek geri", 5, || matches!(state().1, Asked::Refused(_))).await;
        assert!(!waits());
        room.end_stage(None);
        room.hide(false);

        // Sure doldu: goruntu durur, gosterme istegi ve acma dugmesi ise yaramaz.
        until("yeniden goruyor", 10, || !state().3).await;
        *guard(&room.ends) = Instant::now();
        until("sure doldu", 5, || room.over().is_some() && state().3 && state().2 == 0).await;
        room.toggle_hide();
        assert!(room.hidden(), "suresi dolan oda yayin yapti");
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (n, m) = (g.frames.load(SeqCst), room.members().into_iter().find(|m| m.id == id).unwrap());
        let seq = m.seq.load(SeqCst);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!((g.frames.load(SeqCst), m.seq.load(SeqCst)), (n, seq), "sure dolunca kare gitti");
        room.extend(30);
        assert!(room.over().is_none() && !room.hidden() && (1790..=1800).contains(&room.left().as_secs()));
        until("uzatinca goruntu dondu", 10, || m.flow.acked() > seq && !state().3).await;
        // Kendisi karartmissa uzatinca acilmaz.
        room.hide(true);
        *guard(&room.ends) = Instant::now();
        until("yine doldu", 5, || room.over().is_some()).await;
        room.extend(15);
        assert!(room.hidden(), "sahibinin karartmasi acildi");
        *guard(&room.ends) = Instant::now();
        timeout(Duration::from_secs(12), task).await.expect("uzatilmayan oda kapanmadi").unwrap();
        t.await.unwrap();
        room.extend(60);
        assert!(h.lock().room.is_none() && g.lock().view_msg.as_deref() == Some("Odanın süresi doldu."));
    }

    /// Gercek baglantiyla kameralar: kapali baslar, herkese gider, kapatilan aninda durur, yavas olana fotograf gider.
    /// Gercek kamera acilmaz, cizilmis kareler yollanir.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_cameras() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        let task = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let (a, ae) = peer("Ali").await;
        let (b, be) = peer("Banu").await;
        for (s, e) in [(&a, &ae), (&b, &be)] {
            tokio::spawn(seen(s.clone(), e.clone(), room.code()));
        }
        let list = |s: &Arc<Shared>| s.lock().view.as_ref().and_then(|v| v.room.as_ref().map(|r| (r.you, r.voices.clone()))).unwrap_or_default();
        until("liste", 30, || list(&a).1.len() == 3 && list(&b).1.len() == 3).await;
        let cam = |s: &Arc<Shared>| s.lock().view.as_ref().unwrap().cam.clone().unwrap();
        let (ca, cb, ch) = (cam(&a), cam(&b), room.cam().unwrap().clone());
        let (ta, tb) = (list(&a).0, list(&b).0);
        let bits = |s: &Arc<Shared>, t: u8| list(s).1.iter().find(|l| l.0 == t).map_or(0, |l| l.2);
        let m = |t: u8| room.members().into_iter().find(|m| m.tag == t).unwrap();
        assert!(!ca.on() && !cb.on() && !ch.on() && room.cams_on() == 0);
        // Ali acar: Banu ve oda sahibi gorur, kendine donmez.
        ca.set(true);
        cam::act(&ca, 0);
        until("Banu Ali'yi goruyor", 8, || cb.face(ta).is_some()).await;
        until("oda sahibi Ali'yi goruyor", 8, || ch.face(ta).is_some()).await;
        assert!(ca.face(ta).is_none() && bits(&b, ta) & CAM_ON != 0);
        let n = async |c: &Arc<Camera>, t: u8| { let (mut k, mut last, at) = (0, 0, Instant::now()); while at.elapsed().as_millis() < 3000 { if let Some(s) = c.face(t) && s.n != last { (k, last) = (k + 1, s.n); } tokio::time::sleep(Duration::from_millis(4)).await; } k as f32 / 3.0 };
        let fps = n(&cb, ta).await;
        println!("Banu'da Ali: {fps:.1} kare/sn");
        assert!(fps > 8.0);
        // Oda sahibi de acar; ekran yayini surer.
        ch.set(true);
        cam::act(&ch, 2);
        until("uyeler oda sahibini goruyor", 8, || ca.face(0).is_some() && cb.face(0).is_some()).await;
        let f = b.frames.load(SeqCst);
        tokio::time::sleep(Duration::from_secs(1)).await;
        println!("bir saniyede kendiliginden {} ekran karesi", b.frames.load(SeqCst) - f);
        // Ekranda hicbir sey degismiyorsa kare gitmez; yayinin surdugu istenen tam kareyle anlasilir.
        let f = b.frames.load(SeqCst);
        b.lock().view.as_ref().unwrap().tx.send(ToHost::Refresh).unwrap();
        until("ekran yayini suruyor", 5, || b.frames.load(SeqCst) > f).await;
        // Banu gizler: ona hic gonderilmez, yeniden acinca gelir.
        cb.set_see(false);
        until("gizleme ulasti", 5, || !m(tb).sees.load(SeqCst)).await;
        assert!(cb.face(ta).is_none() && !guard(&m(tb).cam_ok).contains(&ta));
        cb.set_see(true);
        until("yeniden goruyor", 8, || cb.face(ta).is_some() && cb.face(0).is_some()).await;
        // Yavas internet: yalnizca tam kareler.
        m(tb).low.store(true, SeqCst);
        let slow = n(&cb, ta).await;
        println!("yavas uyede: {slow:.1} kare/sn");
        // Oda sahibi kapatir: goruntu hemen kalkar, yeniden acamaz; izin gelince acar.
        room.bar_cam(&m(ta), true);
        until("Ali'nin kamerasi kapandi", 5, || !ca.on() && cb.face(ta).is_none() && ch.face(ta).is_none()).await;
        ca.set(true);
        cam::act(&ca, 0);
        until("yasakliyken acilmadi", 5, || !ca.on()).await;
        assert!(bits(&b, ta) & CAM_ON == 0 && bits(&b, ta) & CAM_GAG != 0 && cb.face(ta).is_none());
        room.bar_cam(&m(ta), false);
        until("izin geri geldi", 5, || bits(&a, ta) & CAM_GAG == 0).await;
        ca.set(true);
        cam::act(&ca, 0);
        until("yeniden acti", 8, || cb.face(ta).is_some()).await;
        // Hizli kapat-ac: yeni acilis sayilir, goruntu yine gelir.
        let old = m(ta).cam_turn.load(SeqCst);
        for _ in 0..5 { ca.set(false); ca.set(true); }
        cam::act(&ca, 0);
        until("yeni acilis", 5, || m(ta).cam.load(SeqCst) && m(ta).cam_turn.load(SeqCst) != old && m(ta).cam_gen.load(SeqCst) == ca.turn() as u8).await;
        let seen = cb.face(ta).map_or(0, |s| s.n);
        until("kapat-ac sonrasi goruntu", 8, || cb.face(ta).is_some_and(|s| s.n > seen + 5)).await;
        // Sinir: dolu odada yeni kamera acilmaz.
        let fill = || {
            let o = m(tb);
            let x = Arc::new(Member { cam: true.into(), tx: mpsc::channel(1).0, cams: mpsc::channel(1).0, back: o.back.clone(), name: "x".into(), id: o.id, conn: o.conn.clone(), low: false.into(), fit: Mutex::new(Fit::new()), rate: Mutex::new(Rate::new(Instant::now())), flow: Flow::default(), seq: 0.into(), queued: 0.into(), need: true.into(), hears: false.into(), away: None.into(), rec: false.into(), no_rec: true.into(), caps: 0, tag: 200, mic: false.into(), hand: false.into(), sees: false.into(), cam_turn: 0.into(), cam_gen: 0.into(), cam_ok: Default::default(), since: Instant::now() });
            guard(&room.members).push(x);
        };
        while room.cams_on() < cam::MAX_ON { fill(); }
        cb.set(true);
        until("dolu: acilmadi", 5, || !cb.on()).await;
        guard(&room.members).retain(|m| m.tag < 200);
        // Oda bitince herkesin kamerasi birakilir.
        room.close();
        until("kapandi", 8, || !ca.on() && !ch.on() && a.lock().view.is_none()).await;
        ca.set(true);
        assert!(!ca.on());
        let _ = task.await;
    }

    /// Konusma oda sahibinden gecer: kapali mikrofon, susturulan ve kurala uymayan paket dagitilmaz.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_hands_and_moods() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        let task = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let ((a, ae), (b, be)) = (peer("Ali").await, peer("Banu").await);
        for (s, e) in [(&a, &ae), (&b, &be)] {
            tokio::spawn(view(s.clone(), e.clone(), Target::Code(room.code()), String::new()));
        }
        let list = |s: &Arc<Shared>| s.lock().view.as_ref().and_then(|v| v.room.as_ref().map(|r| (r.you, r.voices.clone()))).unwrap_or_default();
        until("liste", 30, || list(&a).1.len() == 3 && list(&b).1.len() == 3).await;
        let ta = list(&a).0;
        let up = |s: &Arc<Shared>| list(s).1.iter().any(|l| l.0 == ta && l.2 & HAND != 0);
        let send = |s: &Arc<Shared>, k: u8| s.lock().view.as_ref().unwrap().tx.send(ToHost::React(k)).unwrap();
        let said = || room.lines().iter().filter(|l| l.0.is_empty() && l.1 == "Ali el kaldırdı").count();
        let me = || room.members().into_iter().find(|m| m.tag == ta).unwrap();
        // El: herkes ve kendisi gorur, sohbete bir kez yazilir; yalnizca kendisi ya da oda sahibi indirir.
        send(&a, 1);
        until("el kalkti", 5, || up(&a) && up(&b) && me().hand.load(SeqCst)).await;
        send(&b, 0);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(up(&a) && up(&b) && said() == 1, "baskasi indirdi");
        send(&a, 0);
        until("indirdi", 5, || !up(&a) && !up(&b)).await;
        send(&a, 1);
        until("yeniden", 5, || up(&b)).await;
        assert_eq!(said(), 1, "ust uste ses caldi");
        room.lower(&me());
        until("oda sahibi indirdi", 5, || !up(&a) && !up(&b)).await;
        // Tepki: kim oldugunu oda soyler; gecersizi dagitilmaz, hizi sinirli.
        let moods = |s: &Arc<Shared>| s.lock().view.as_ref().unwrap().room.as_ref().unwrap().moods.clone();
        tokio::time::sleep(Duration::from_secs(4)).await;
        send(&a, 3);
        until("tepki", 5, || moods(&b).iter().any(|m| m.0 == "Ali" && m.1 == 3) && moods(&a).iter().any(|m| m.0 == "Sen") && room.moods().iter().any(|m| m.0 == "Ali")).await;
        room.my_mood(5);
        until("oda sahibinin tepkisi", 5, || moods(&a).iter().any(|m| m.0 == "Ev" && m.1 == 5)).await;
        assert_eq!(room.moods().last().map(|m| (m.0.clone(), m.1)), Some(("Sen".into(), 5)));
        for k in [MOODS + 1, 99, 255] {
            send(&a, k);
        }
        tokio::time::sleep(Duration::from_secs(4)).await; // sinir yeniden dolsun
        for _ in 0..40 {
            send(&a, 2);
        }
        tokio::time::sleep(Duration::from_millis(900)).await;
        let got = moods(&b);
        let n = got.iter().filter(|m| m.1 == 2).count();
        assert!(got.iter().all(|m| (2..=MOODS).contains(&m.1)) && (3..=6).contains(&n), "tepki siniri tutmadi: {n}");
        // Kotu niyetli oda sahibi: benim vermedigim tepkiyi bana "Sen" diye gosteremez, olmayan birini de.
        tokio::time::sleep(Duration::from_secs(4)).await;
        let tb = list(&b).0;
        let m = room.members().into_iter().find(|m| m.tag == tb).unwrap();
        for who in [tb, 200] {
            m.back.hint(ToViewer::React { who, kind: 4 });
        }
        // Gercekten bir tepki verdim, ama o baska turde geri geldi.
        b.lock().view.as_mut().unwrap().room.as_mut().unwrap().sent.push((2, Instant::now()));
        m.back.hint(ToViewer::React { who: tb, kind: 4 });
        m.back.hint(ToViewer::React { who: ta, kind: 5 });
        until("gercegi geldi", 5, || moods(&b).iter().any(|m| m.0 == "Ali" && m.1 == 5)).await;
        assert!(!moods(&b).iter().any(|m| m.1 == 4), "uydurma tepki gosterildi");
        // Sel gibi tepki de sinirlanir.
        for _ in 0..200 {
            m.back.hint(ToViewer::React { who: ta, kind: 2 });
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(moods(&b).len() <= 24 && b.lock().view.is_some());
        tokio::time::sleep(Duration::from_secs(4)).await;
        // Sure dolunca tepki dagitilmaz.
        *guard(&room.ends) = Instant::now();
        until("sure doldu", 5, || room.over().is_some()).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        send(&b, 4);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!moods(&a).iter().any(|m| m.1 == 4) && !room.moods().iter().any(|m| m.1 == 4));
        room.close();
        task.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_talk() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        let task = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let (a, ae) = peer("Ali").await;
        let (b, be) = peer("Banu").await;
        for (s, e) in [(&a, &ae), (&b, &be)] {
            tokio::spawn(view(s.clone(), e.clone(), Target::Code(room.code()), String::new()));
        }
        let list = |s: &Arc<Shared>| s.lock().view.as_ref().and_then(|v| v.room.as_ref().map(|r| (r.you, r.voices.clone()))).unwrap_or_default();
        until("liste", 30, || list(&a).1.len() == 3 && list(&b).1.len() == 3).await;
        let voice = |s: &Arc<Shared>| s.lock().view.as_ref().unwrap().voice.clone().unwrap();
        let (va, vb, vh) = (voice(&a), voice(&b), room.voice().unwrap().clone());
        let (ta, tb) = (list(&a).0, list(&b).0);
        assert!(ta != 0 && tb != 0 && ta != tb && list(&b).1[0].1 == "Ev");
        let bits = |s: &Arc<Shared>, t: u8| list(s).1.iter().find(|l| l.0 == t).map(|l| l.2);
        let mic = |s: &Arc<Shared>, on: bool| { voice(s).set_mic(on); s.lock().view.as_ref().unwrap().tx.send(ToHost::Mic(on)).unwrap() };
        // Gercek mikrofon acilmaz: paketler elle yollanir.
        let speak = |s: &Arc<Shared>, len: usize| { let mut d = vec![1u8; len]; d[3] = 0x80; let _ = s.lock().view.as_ref().unwrap().conn.send_datagram(d.into()); };
        let hears = async |v: &Arc<Voice>, t: u8, from: &Arc<Shared>, len: usize| {
            tokio::time::sleep(Duration::from_millis(400)).await; // onceki ses unutulsun
            for _ in 0..10 { speak(from, len); tokio::time::sleep(Duration::from_millis(20)).await; }
            v.talking(t)
        };
        assert!(!hears(&vb, ta, &a, 60).await && !vh.talking(ta), "mikrofonu kapaliyken duyuldu");
        mic(&a, true);
        until("Ali mikrofonu acti", 5, || bits(&b, ta) == Some(MIC_ON) && room.members().iter().any(|m| m.tag == ta && m.mic.load(SeqCst))).await;
        assert!(hears(&vb, ta, &a, 60).await && vh.talking(ta) && !va.talking(ta), "duyulmadi ya da kendine dondu");
        assert!(!hears(&vb, ta, &a, voice::MAX + 1).await, "buyuk paket dagitildi");
        // Banu, Ali'nin mikrofonunu kapatir; Ali yeniden acabilir.
        b.lock().view.as_ref().unwrap().tx.send(ToHost::Hush(ta)).unwrap();
        until("Ali'nin mikrofonu kapandi", 5, || !va.mic() && bits(&b, ta) == Some(0)).await;
        assert!(room.lines().iter().any(|l| l.0.is_empty() && l.1.contains("Banu, Ali kişisinin mikrofonunu kapattı")));
        assert!(!hears(&vb, ta, &a, 60).await);
        mic(&a, true);
        until("yeniden acti", 5, || bits(&b, ta) == Some(MIC_ON)).await;
        // Oda sahibi kapatirsa acamaz; cikip girse de surer.
        let m = || room.members().into_iter().find(|m| m.tag == ta);
        room.gag(&m().unwrap(), true);
        until("oda sahibi kapatti", 5, || !va.mic() && bits(&a, ta) == Some(MIC_GAG)).await;
        mic(&a, true);
        assert!(!hears(&vb, ta, &a, 60).await && bits(&b, ta) == Some(MIC_GAG), "susturulan konustu");
        room.gag(&m().unwrap(), false);
        until("izin geri geldi", 5, || bits(&a, ta) == Some(0)).await;
        // Oda sahibinin sesi herkese; biri onun mikrofonunu da kapatabilir.
        vh.set_mic(true);
        until("oda sahibi acti", 5, || bits(&a, 0) == Some(MIC_ON)).await;
        room.spread(0, &[1, 0, 0, 0x80, 7, 7, 7]);
        until("herkes duydu", 3, || va.talking(0) && vb.talking(0)).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        b.lock().view.as_ref().unwrap().tx.send(ToHost::Hush(0)).unwrap();
        until("oda sahibininki kapandi", 5, || !vh.mic()).await;
        // Mikrofonu kapatilmis birininki acilmis olsa bile kendiliginden kapanir.
        room.gag(&m().unwrap(), true);
        until("yeniden susturuldu", 5, || bits(&a, ta) == Some(MIC_GAG)).await;
        mic(&a, true);
        until("acik kalmadi", 5, || !va.mic()).await;
        room.gag(&m().unwrap(), false);
        // Sure dolunca kimsenin mikrofonu acik kalmaz, ses dagitilmaz, acilamaz.
        mic(&a, true);
        vh.set_mic(true);
        until("ikisi de acik", 5, || bits(&b, ta) == Some(MIC_ON) && bits(&b, 0) == Some(MIC_ON)).await;
        *guard(&room.ends) = Instant::now();
        until("sure dolunca sustu", 5, || room.over().is_some() && !vh.mic() && !va.mic()).await;
        mic(&a, true);
        until("sure dolmusken acilamadi", 5, || !va.mic()).await;
        assert!(!hears(&vb, ta, &a, 60).await, "sure dolunca ses gitti");
        room.spread(0, &[9, 0, 0, 0x80, 7, 7, 7]);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!vb.talking(0));
        room.extend(QUICK);
        until("uzatildi", 5, || room.over().is_none()).await;
        assert!(!vh.mic() && !va.mic(), "uzatinca mikrofon kendiliginden acildi");
        // Yetkiler oda acikken kapatilirsa kayit izni hemen kalkar, geri verilemez; engellenen cikarilir.
        let rec = |s: &Arc<Shared>| s.lock().view.as_ref().is_some_and(|v| v.record);
        let id = m().unwrap().id.to_z32();
        room.set_rec(&m().unwrap(), true);
        until("kayit izni geldi", 5, || rec(&a)).await;
        let perm = |mode, record| HashMap::from([(id.clone(), Perm { mode, record, ..Default::default() })]);
        let (none, never, block) = (HashMap::new(), perm(Mode::Ask, Rec::Never), perm(Mode::Block, Rec::Never));
        room.set_perms(&none, &never);
        until("kayit izni kalkti", 5, || !rec(&a)).await;
        room.set_rec_all(true);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(rec(&b) && !rec(&a), "kapali kisi herkes izniyle kaydedebildi");
        // Kopup donecek birinin izni de yokken geri alinir.
        let away = SecretKey::generate().public();
        guard(&room.recs).insert(away, true);
        let p = |record| HashMap::from([(away.to_z32(), Perm { record, ..Default::default() })]);
        room.set_perms(&p(Rec::Allow), &p(Rec::Ask));
        assert_eq!(guard(&room.recs).get(&away), Some(&false));
        room.set_perms(&never, &block);
        until("engellenen cikti", 5, || m().is_none()).await;
        room.close();
        timeout(Duration::from_secs(10), task).await.unwrap().unwrap();
        vh.set_mic(true);
        assert!(!vh.mic(), "oda bitince mikrofon acilabildi");
        until("izleyen de birakti", 5, || { va.set_mic(true); !va.mic() }).await;
    }

    /// Tek izleyicide akicilik: kare/sn, kareler arasi bosluk (en kotu %5), boy ve hiz. Ekranda hareket olmali.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_smoothness() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let (g, ep) = peer("Ali").await;
        tokio::spawn(view(g.clone(), ep.clone(), Target::Code(room.code()), String::new()));
        until("goruyor", 30, || g.frames.load(SeqCst) > 0).await;
        tokio::time::sleep(Duration::from_secs(12)).await;
        // Once kamerasiz, sonra iki kamera acikken (cizilmis goruntu, kamera acilmaz).
        for cams in [false, true] {
            if cams {
                let c = g.lock().view.as_ref().unwrap().cam.clone().unwrap();
                let o = room.cam().unwrap().clone();
                c.set(true);
                assert!(room.open_cam());
                cam::act(&c, 0);
                cam::act(&o, 1);
                let (c2, o2) = (c.clone(), o.clone());
                // Pencere acikmis gibi goruntulere bakilir.
                std::thread::spawn(move || while c2.on() { (c2.face(0), o2.face(1)); std::thread::sleep(Duration::from_millis(30)) });
                until("kameralar", 8, || c.face(0).is_some()).await;
            }
            println!("{}", if cams { "iki kamera acik:" } else { "kamerasiz:" });
            SPENT.iter().chain([&capture::UPDATES]).for_each(|a| a.store(0, SeqCst));
            let (g2, r2) = (g.clone(), room.clone());
            let (gaps, mb, sent) = tokio::task::spawn_blocking(move || {
                let (t, b, sent) = (Instant::now(), g2.bytes.load(SeqCst), r2.members()[0].seq.load(SeqCst));
                let (mut n, mut last, mut gaps) = (g2.frames.load(SeqCst), Instant::now(), vec![]);
                while t.elapsed() < Duration::from_secs(8) {
                    let now = g2.frames.load(SeqCst);
                    if now != n {
                        gaps.push(last.elapsed().as_secs_f32() * 1000.0);
                        (n, last) = (now, Instant::now());
                    }
                    std::thread::sleep(Duration::from_micros(300));
                }
                (gaps, (g2.bytes.load(SeqCst) - b) as f32 * 8.0 / 8e6, (r2.members()[0].seq.load(SeqCst) - sent) as f32 / 8.0)
            }).await.unwrap();
            let sp: Vec<f64> = SPENT.iter().map(|a| a.load(SeqCst) as f64).collect();
            println!("  ekran {:.1}/sn yenilendi", capture::UPDATES.load(SeqCst) as f32 / 8.0);
            println!("  kare basina: bekletme {:.1} ms, yakalama {:.1} ms, sikistirma {:.1} ms; {} yeni, {} bos tur", sp[0] / sp[3] / 1e3, sp[1] / sp[3] / 1e3, sp[2] / sp[3] / 1e3, sp[3], sp[4]);
            let mut s = gaps.clone();
            s.sort_by(f32::total_cmp);
            let at = |k: f32| s[((s.len() - 1) as f32 * k) as usize];
            let size = g.frame.lock().unwrap().as_ref().map(|f| f.img.resolution());
            println!("  {:.1} kare/sn, bosluk orta {:.1} ms, %95 {:.1} ms, %99 {:.1} ms, {mb:.1} Mbit/sn, {size:?}, gonderilen {sent:.1}/sn, sikistirma {} ms, gecikme {} ms, cozme {} ms", gaps.len() as f32 / 8.0, at(0.5), at(0.95), at(0.99), room.load.1.load(SeqCst), room.members()[0].flow.delay(), g.dec_ms.load(SeqCst));
        }
        room.close();
    }

    /// Ayrilmis biri "kopmustum" diyerek onaysiz giremez.
    async fn no_free_return(room: &Arc<Room>, ep: &Endpoint) {
        let id = code::lookup(ep, &room.code()).await.unwrap().id;
        let h = crate::fast::Hello { name: "ev".into(), code: String::new(), password: String::new(), resume: true };
        assert!(crate::fast::knock(ep, id, ROOM_ALPN, h, false, || {}).await.unwrap().is_err());
        assert!(room.members().is_empty());
    }

    /// Uye ekranini gosterir: izin, dagitim, karartma, kesme, reddetme, kopma.
    /// Odaya girer; baglanti biterse kullanicinin gorecegi nedeni yazar.
    async fn seen(s: Arc<Shared>, e: Endpoint, code: String) {
        let t = Instant::now();
        view(s.clone(), e, Target::Code(code), String::new()).await;
        let (name, msg) = { let s = s.lock(); (s.my_name.clone(), s.view_msg.clone()) };
        println!("  {name} ayrildi, {:?} sonra: {msg:?}", t.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_member_presents() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        let run = tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let (a, ae) = peer("Ali").await;
        let (b, be) = peer("Banu").await;
        for (s, e) in [(&a, &ae), (&b, &be)] {
            tokio::spawn(seen(s.clone(), e.clone(), room.code()));
        }
        until("ikisi de goruyor", 30, || a.frames.load(SeqCst) > 0 && b.frames.load(SeqCst) > 0).await;
        let first = capture::monitors()[0].id;
        let ask = |s: &Shared, wish: bool| {
            let mut s = s.lock();
            let v = s.view.as_mut().unwrap();
            let w = Wish::new(first);
            if wish {
                v.room.as_mut().unwrap().wish = Some(w);
            }
            v.tx.send(ToHost::Ask { n: w.n, on: true }).unwrap();
        };
        let look = |s: &Shared| s.lock().view.as_ref().and_then(|v| v.room.as_ref().map(|r| (r.by.clone(), r.hidden, r.present.is_some(), r.told.map(|t| t.0)))).unwrap_or_default();
        let from = |s: &Shared, n: &str| look(s).0.as_deref() == Some(n);
        let fresh = async |what: &str, who: &[&Arc<Shared>]| {
            who.iter().for_each(|s| s.frames.store(0, SeqCst));
            until(what, 8, || who.iter().all(|s| s.frames.load(SeqCst) > 0)).await;
        };

        // Isaret: once oda sahibinin ekranina; kapaliyken ya da ekran karanlikken hic cizilmez.
        let marks = || crate::point::MARKS.lock().unwrap().iter().map(|m| m.0.clone()).collect::<Vec<_>>();
        let point = |s: &Shared| s.lock().view.as_ref().unwrap().tx.send(ToHost::Point { kind: crate::point::DOWN, x: 9, y: 9 }).unwrap();
        point(&b);
        until("Banu isaret etti", 5, || marks() == ["Banu"]).await;
        room.points.store(false, SeqCst);
        point(&b);
        tokio::time::sleep(Duration::from_millis(400)).await;
        room.points.store(true, SeqCst);
        room.hide(true);
        point(&b);
        tokio::time::sleep(Duration::from_millis(400)).await;
        room.hide(false);
        assert_eq!(marks().len(), 1, "izin yokken isaret cizildi");

        // Kaynak degisince eski nesil biter: yoldaki kare gitmez. Olmayan pencere secilirse ekran acilmaz.
        let e = room.epoch.load(SeqCst);
        room.pick(crate::window::BIT | 0xffff_ffff);
        assert!(room.epoch.load(SeqCst) == e + 1 && room.dark() && room.lost());
        until("izleyen karanlik gorur", 5, || look(&b).1).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let n = b.frames.load(SeqCst);
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(b.frames.load(SeqCst), n, "kapanmis pencere yerine ekran gitti");
        room.pick(first);
        fresh("ekran yeniden secildi", &[&a, &b]).await;

        // Program istemeden izin gelirse ekran acilmaz.
        ask(&b, false);
        until("istek geldi", 5, || room.asking().len() == 1).await;
        assert!(!room.hidden() && room.presenter().is_none());
        room.allow(&h, be.id(), true);
        until("istemeyen acmadi", 5, || room.presenter().is_none()).await;
        assert!(!look(&b).2 && room.hidden(), "oda sahibinin ekrani kendiliginden acildi");
        room.hide(false);

        // Vazgecilen istegin gec gelen onayi yeni istegi baslatmaz; duzen degistiyse de ekran acilmaz.
        ask(&b, true);
        until("Banu istedi", 5, || room.asking().len() == 1).await;
        b.lock().view.as_mut().unwrap().room.as_mut().unwrap().wish = Some(Wish::new(first));
        room.allow(&h, be.id(), true);
        until("eski onay sayilmadi", 5, || room.presenter().is_none()).await;
        assert!(!look(&b).2 && b.lock().view.as_ref().unwrap().room.as_ref().unwrap().wish.is_some());
        ask(&b, true);
        until("Banu yeniden istedi", 5, || room.asking().len() == 1).await;
        b.lock().view.as_mut().unwrap().room.as_mut().unwrap().wish.as_mut().unwrap().screen ^= 1; // secilen ekran cikarildi
        room.allow(&h, be.id(), true);
        until("duzen degismis", 5, || room.presenter().is_none() && look(&b).3.is_some_and(|t| t.starts_with("Ekran düzeni"))).await;
        assert!(!look(&b).2);
        room.hide(false);

        ask(&a, true);
        until("Ali istedi", 5, || room.asking().len() == 1).await;
        room.allow(&h, ae.id(), true);
        until("Ali gosteriyor", 5, || look(&a).2 && from(&b, "Ali")).await;
        assert!(room.hidden() && room.asking().is_empty());
        fresh("Banu ve oda sahibi goruyor", &[&b, &h]).await;
        a.marks.lock().unwrap().clear(); // gostermeden once izlerken gelen isaret
        // Oda sahibinin ekrani karanlik: isaret artik Ali'nin ekranina gider. Ali kendine isaret etmez.
        point(&b);
        room.point(&h, None, "Ev", crate::point::MOVE, (1, 1));
        point(&a);
        until("isaret Ali'ye gitti", 5, || marks().len() == 3).await;
        until("izleyenler kendi ekraninda cizer", 5, || !h.marks.lock().unwrap().is_empty() && !b.marks.lock().unwrap().is_empty()).await;
        assert!(a.marks.lock().unwrap().is_empty(), "gosteren isareti iki kez gorur");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!((marks().len(), marks()[1..].iter().filter(|m| *m == "Ev").count()), (3, 1));
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (x, y, z) = (a.frames.load(SeqCst), b.frames.load(SeqCst), h.frames.load(SeqCst));
        tokio::time::sleep(Duration::from_secs(4)).await;
        // Karartmadan once yola cikip gec ulasan kare gosterilmez.
        {
            let c = guard(&room.stage).as_ref().map(|s| (s.conn, s.n, s.era)).unwrap();
            let (e, n) = (room.member_seq("Banu"), ((c.1 & 127) as u8) << 1);
            assert!(room.forward(c.0, (n, (c.2.wrapping_sub(1) as u32) << 24 | 9, vec![0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x65])));
            assert!(!room.forward(c.0, (n ^ 2, 9, vec![])) && room.member_seq("Banu") <= e + 2);
        }
        println!("devredilen yayin: Banu {} kare/sn, oda sahibi {} kare/sn, {:.1} Mbit", (b.frames.load(SeqCst) - y) / 4, (h.frames.load(SeqCst) - z) / 4, room.bps.load(SeqCst) as f32 / 1e6);
        assert_eq!(a.frames.load(SeqCst), x, "gosteren kendi goruntusunu aliyor");

        // Yavas uye kucuk katmani alir, digeri etkilenmez.
        let slow = tokio::spawn(slow_guest(room.code(), Duration::from_millis(400)));
        let small = || room.members().iter().find(|m| m.name == "Yavas" && m.low.load(SeqCst)).map(|m| m.seq.load(SeqCst));
        until("yavas uye kucukte", 30, || small().is_some()).await;
        let s0 = small().unwrap();
        until("kucuk goruntu geliyor", 8, || small().is_some_and(|s| s > s0 + 1)).await;
        fresh("Banu hala goruyor", &[&b]).await;
        slow.abort();

        // Gosteren karartir: kimseye kare gitmez; acinca surer.
        let show = a.lock().view.as_ref().unwrap().room.as_ref().unwrap().present.clone().unwrap();
        show.room.toggle_hide();
        until("Ali karartti", 5, || look(&b).1 && room.presenter().is_some_and(|p| p.2)).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        let (y, z) = (b.frames.load(SeqCst), h.frames.load(SeqCst));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(b.frames.load(SeqCst) == y && h.frames.load(SeqCst) == z, "karartilmisken kare gitti");
        show.room.toggle_hide();
        fresh("Ali yeniden acti", &[&b, &h]).await;
        // Kuyruk doluyken art arda karartip acmak goruntuyu kalici dondurmaz.
        for i in 0..40 {
            show.room.toggle_hide();
            tokio::time::sleep(Duration::from_millis(15 + i % 7 * 9)).await;
        }
        assert!(!show.room.hidden());
        fresh("ac kapadan sonra", &[&b, &h]).await;

        // Oda sahibi gosterim surerken kisayola bassa da kendi ekrani acilmaz.
        room.toggle_hide();
        assert!(room.hidden());
        assert!(room.end_stage(None));
        until("oda sahibi bitirdi", 5, || !look(&a).2 && look(&b).0.is_none() && look(&b).1).await;
        assert!(show.over() && room.hidden(), "oda sahibinin ekrani habersiz acildi");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let y = b.frames.load(SeqCst);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(b.frames.load(SeqCst), y);
        room.toggle_hide();
        fresh("oda sahibi yeniden gosteriyor", &[&a, &b]).await;
        for i in 0..40 {
            room.toggle_hide();
            tokio::time::sleep(Duration::from_millis(15 + i % 7 * 9)).await;
        }
        assert!(!room.hidden());
        fresh("oda sahibi ac kapadan sonra", &[&a, &b]).await;

        // Red; ardindan hemen gelen istek oda sahibini rahatsiz etmez.
        ask(&a, true);
        until("yeniden istedi", 5, || room.asking().len() == 1).await;
        room.allow(&h, ae.id(), false);
        until("reddedildi", 5, || look(&a).3 == Some("Oda sahibi şu an izin vermedi.") && !look(&a).2).await;
        ask(&a, true);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(room.asking().is_empty() && !room.hidden() && room.presenter().is_none());

        // Gosterirken baglantisi kopar: gosterim biter, kimsenin ekrani kendiliginden acilmaz.
        ask(&b, true);
        until("Banu istedi", 5, || room.asking().len() == 1).await;
        room.allow(&h, be.id(), true);
        fresh("Banu gosteriyor", &[&a, &h]).await;
        let (show, conn) = { let s = b.lock(); let v = s.view.as_ref().unwrap(); (v.room.as_ref().unwrap().present.clone().unwrap(), v.conn.clone()) };
        conn.close(0u8.into(), b"cikti");
        until("Banu koptu", 5, || room.presenter().is_none() && show.over()).await;
        assert!(room.hidden() && room.members().iter().all(|m| m.name != "Banu"));
        room.close();
        timeout(Duration::from_secs(5), run).await.expect("oda gorevi bitmedi").unwrap();
    }

    /// Ekran gizliyken giren, uzun sure goruntu gelmese de odada kalir.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_joined_while_hidden() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        room.hide(true);
        let (g, ep) = peer("Ali").await;
        tokio::spawn(view(g.clone(), ep, Target::Code(room.code()), String::new()));
        until("icerde", 25, || room.members().len() == 1).await;
        let id = room.members()[0].conn.stable_id();
        tokio::time::sleep(STALL + Duration::from_secs(3)).await;
        assert!(room.members().first().is_some_and(|m| m.conn.stable_id() == id) && g.frames.load(SeqCst) == 0);
        room.hide(false);
        until("goruntu geldi", 5, || g.frames.load(SeqCst) > 0).await;
        // Arka plandaki telefon: koparsa 5 dakika beklenir, istedigi daha uzun olsa da.
        let (m, t) = (room.members()[0].clone(), g.lock().view.as_ref().unwrap().tx.clone());
        t.send(ToHost::Away(u16::MAX)).unwrap();
        until("arka planda", 15, || guard(&m.away).is_some()).await;
        // Bu sirada goruntu gitmez, takilmis da sayilmaz; one gelince hemen baslar.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let n = g.frames.load(SeqCst);
        m.deliver(&Arc::new(vec![0; 9]), true, room.epoch.load(SeqCst));
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(g.frames.load(SeqCst) == n && m.flow.oldest().is_none() && !m.waits_key() && !m.full(60.0));
        t.send(ToHost::Away(0)).unwrap();
        until("one gelince goruntu", 5, || g.frames.load(SeqCst) > n).await;
        assert!(m.flow.delay() < 1500, "uyku gecikme sayildi: {}", m.flow.delay());
        // Baska sekmedeki bilgisayar: goruntu durur, suresiz bekler, donunce tam kareden baslar.
        t.send(ToHost::Pause(true)).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let n = g.frames.load(SeqCst);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(g.frames.load(SeqCst) == n && guard(&m.away).is_none() && room.members().len() == 1);
        t.send(ToHost::Pause(false)).unwrap();
        until("sekmeye donunce goruntu", 5, || g.frames.load(SeqCst) > n).await;
        t.send(ToHost::Away(u16::MAX)).unwrap();
        until("yine arka planda", 5, || guard(&m.away).is_some()).await;
        assert!(room.gone(&m.conn, true));
        assert!(guard(&room.grace).get(&m.id).is_some_and(|t| (290..=300).contains(&(t.0 - Instant::now()).as_secs())));
        assert_eq!(room.away().iter().map(|a| a.1.clone()).collect::<Vec<_>>(), [m.name.clone()]);
        room.stop_waiting(m.id);
        assert!(room.away().is_empty() && room.check(&[], m.id, "", true, false).is_err());
        room.close();
    }

    /// Buyuk goruntudeki tek kisi tamamen takilsa da kucuk goruntudekiler izlemeye devam eder;
    /// ekran sayisi degisince baska ekran kendiliginden yayinlanmaz.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_stuck_member() {
        crate::dpi_aware();
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        tokio::spawn(slow_guest(room.code(), Duration::ZERO));
        until("ilk uye", 20, || room.members().first().is_some_and(|m| m.flow.acked() > 5)).await;
        let low = room.members()[0].clone();
        guard(&low.fit).low = true;
        low.need.store(true, SeqCst);
        low.low.store(true, SeqCst);
        tokio::spawn(slow_guest(room.code(), Duration::from_secs(3600)));
        until("ikinci uye takildi", 30, || room.members().iter().any(|m| m.id != low.id && m.full(60.0))).await;
        let a = low.flow.acked();
        tokio::time::sleep(Duration::from_secs(4)).await;
        let n = low.flow.acked() - a;
        println!("biri takiliyken digeri 4 sn'de {n} kare aldi");
        assert!(n >= 15 && low.low.load(SeqCst));

        room.pick(1); // secilen ekran cikarildi
        tokio::time::sleep(Duration::from_secs(1)).await;
        let a = low.flow.acked();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(low.flow.acked(), a, "ekran sayisi degisti ama yayin surdu");
        room.pick(capture::monitors()[0].id);
        until("yeniden secilince surdu", 5, || low.flow.acked() > a + 3).await;
        room.close();
    }

    /// Kisi sayisi odayi acani ne kadar yoruyor? Konuklar goruntuyu cozmez, yalnizca alir.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn room_cost() {
        crate::dpi_aware();
        let cpu = || unsafe {
            use windows::Win32::{Foundation::FILETIME, System::Threading::*};
            let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap();
            let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
            f(k) + f(u)
        };
        let (h, _he) = peer("Ev").await;
        let room = open(&h).unwrap();
        room.quality.store(2, SeqCst);
        tokio::spawn(run(h.clone(), room.clone()));
        until("oda hazir", 25, || room.ready.load(SeqCst)).await;
        doorman(&room);
        let c0 = cpu();
        tokio::time::sleep(Duration::from_secs(3)).await;
        println!("bos oda: islemci %{:.1} (tek cekirdek)", (cpu() - c0) / 3.0 * 100.0);
        for n in [1, 4, 8] {
            while room.members().len() < n {
                let before = room.members().len();
                let want = n - before;
                for _ in 0..want { tokio::spawn(slow_guest(room.code(), Duration::ZERO)); }
                until("girdiler", 20, || room.members().len() == n).await;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            let sum = || room.members().iter().map(|m| m.flow.acked()).collect::<Vec<_>>();
            let (a, c0, t) = (sum(), cpu(), Instant::now());
            tokio::time::sleep(Duration::from_secs(5)).await;
            let (sec, b) = (t.elapsed().as_secs_f64(), sum());
            let fps: Vec<_> = a.iter().zip(&b).map(|(a, b)| ((b - a) as f64 / sec).round()).collect();
            println!("{n} kisi: {fps:?} kare/sn, sikistirma {} ms, kart {}, kisi basi {:.1} Mbit, islemci %{:.0} (tek cekirdek), kucukte {}",
                room.load.1.load(SeqCst), room.load.0.load(SeqCst), room.bps.load(SeqCst) as f64 / 1e6, (cpu() - c0) / sec * 100.0,
                room.members().iter().filter(|m| m.low.load(SeqCst)).count());
        }
        room.close();
    }
}
