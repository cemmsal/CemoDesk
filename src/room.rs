//! Oda: tek kullanimlik numarayla gelen, oda sahibinin onayladigi kisiler onun ekranini izler.
//! Oda bir saat yasar, son bes dakikada uzatilabilir. Sohbet yalnizca bellektedir.
//! Oda kendi gecici kimligiyle acilir; kapaninca numara, kimlik ve uyeler silinir, kimse kisilere eklenmez.
//! Ekran bir kez yakalanir ve bir kez sikistirilir; ayni paket herkese gider. Interneti yetismeyen uye
//! ikinci, kucuk goruntuye gecer ki digerleri yavaslamasin.
use crate::{capture, code, codec::{self, AnyEnc, Enc}, hw::nal_kinds, net::*, proto::*, rate::Rate};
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
const LIFE: Duration = Duration::from_secs(3600);
/// Uzatma dugmesi bu kadar kala cikar.
const LAST: Duration = Duration::from_secs(300);
/// Interneti kopan bu sure icinde onaysiz doner; kendisi cikan yeniden onaya duser.
const GRACE: Duration = Duration::from_secs(50);
/// Izleyenin kuyrugu 16 karelik; bu kadari yoldaysa o uyeye kare gonderilmez.
const HARD: u32 = 14;
/// Tum uyelere giden toplam yukleme siniri.
const UPLOAD: u32 = 40_000_000;
const TICK: Duration = Duration::from_millis(400);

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
    tx: mpsc::Sender<Packet>,
    back: Back,
}

impl Member {
    fn out(&self) -> u32 {
        self.queued.load(SeqCst) + self.seq.load(SeqCst).saturating_sub(self.flow.acked())
    }
    fn waits_key(&self) -> bool {
        self.need.load(SeqCst) && self.out() < 3
    }
    fn full(&self, fps: f32) -> bool {
        self.out() >= in_flight(false, guard(&self.rate).base(), fps).min(10)
    }
    fn deliver(&self, data: &Arc<Vec<u8>>, key: bool, epoch: u32) {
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
enum Ev { Ask, In, Out, Warn, Quiet }

/// Oda sahibi yerine ekranini gosteren uye.
/// Uyeye giden emirler. Sinirli: okumayan ya da asiri kare yollayan uye bellegi sisiremez, baglantisi kesilir.
#[derive(Clone)]
struct Back { tx: mpsc::Sender<ToViewer>, conn: Connection }

impl Back {
    fn send(&self, m: ToViewer) -> bool {
        let ok = self.tx.try_send(m).is_ok();
        if !ok {
            self.conn.close(LOST.into(), b"yavas");
        }
        ok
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
}

/// Ekranini gostermek isteyen uye.
struct Asking { n: u32, conn: usize, id: EndpointId, name: String, since: Instant }

pub struct Room {
    pub code: String,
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
    grace: Mutex<HashMap<EndpointId, Instant>>,
    /// Bu odada kime hangi isim verildi. Cikan kisinin adi baskasina gecmez.
    names: Mutex<HashMap<EndpointId, String>>,
    denied: Mutex<HashMap<EndpointId, u8>>,
    waiting: Mutex<Vec<Waiting>>,
    ends: Mutex<Instant>,
    expired: AtomicBool,
    /// Ekran gizli: hicbir goruntu, imlec ve ses gitmez.
    /// Tek sayi: gizli. Her degisimde artar ki arada alinan kare de fark edilsin.
    veil: AtomicU32,
    /// Karartma, acma ve gosteren degisince artar. Eski nesilden kalan kare kuyrukta olsa da gonderilmez.
    epoch: AtomicU32,
    /// (toplam satir, son satirlar)
    chat: Mutex<(usize, VecDeque<(String, String)>)>,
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
            code: code::new_code(), ready: false.into(), locked: false.into(), sound: false.into(), screen: capture::monitors().first().map_or(0, |m| m.id).into(), quality: 0.into(), bps: 0.into(),
            load: (false.into(), 0.into(), 0.into()), members: Default::default(), banned: Default::default(), grace: Default::default(), names: Default::default(), denied: Default::default(), waiting: Default::default(),
            ends: Mutex::new(Instant::now() + LIFE), expired: false.into(), veil: 0.into(), epoch: 0.into(), chat: Default::default(), stop: false.into(),
            stage: Default::default(), points: true.into(), marks: Default::default(), asking: Default::default(), quiet: Default::default(), solo: false, cap: u32::MAX.into(),
            closed: Default::default(), strip: Default::default(), label: Default::default(),
        }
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
    pub fn may_extend(&self) -> bool {
        self.left() <= LAST
    }
    pub fn extend(&self) {
        // Tek kilit altinda: suresi dolmus oda geri gelmesin.
        let ok = {
            let (mut ends, now) = (guard(&self.ends), Instant::now());
            let ok = *ends > now && *ends - now <= LAST;
            if ok {
                *ends += LIFE;
            }
            ok
        };
        if ok {
            self.say("", "Oda 1 saat uzatıldı.");
        }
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
        if self.veil.try_update(SeqCst, SeqCst, |v| ((v % 2 == 1) != on).then_some(v + 1)).is_ok() {
            self.epoch.fetch_add(1, SeqCst);
            self.wipe();
        }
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
    /// Ekran gosterme istegine cevap.
    pub fn allow(&self, sh: &Arc<Shared>, id: EndpointId, yes: bool) {
        let (show, frames) = std::sync::mpsc::sync_channel::<Video>(8);
        let alive = Arc::new(AtomicBool::new(true));
        // Istegin alinmasi ve gosterimin baslamasi tek kilit altinda: vazgecme ve kopma araya giremez.
        // Kopan uyeyi gone() once listeden siler, sonra gosterimi bitirir.
        let mut s = guard(&self.stage);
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
            back: m.back.clone(), show, show_need: true, alive: alive.clone(),
        });
        drop(s);
        if let Some(o) = old {
            self.retire(o);
        }
        let (sh, back) = (sh.clone(), m.back.clone());
        std::thread::spawn(move || decode(&sh, usize::MAX, &frames, &alive, |_| back.send(ToViewer::Key(0)), |_| true));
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
        c.1.push_back((from.to_string(), text));
        if c.1.len() > MAX_LINES {
            c.1.pop_front();
        }
    }
    pub fn lines(&self) -> Vec<(String, String)> {
        guard(&self.chat).1.iter().cloned().collect()
    }
    /// `next`ten sonra yazilanlar.
    fn news(&self, next: &mut usize) -> Vec<(String, String)> {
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

    /// Kapidaki kontrol. true: kopan uye geri donuyor, onay gerekmez.
    fn check(&self, all: &[Arc<Member>], id: EndpointId, code: &str, resume: bool, approved: bool) -> std::result::Result<bool, &'static str> {
        let back = resume && (all.iter().any(|m| m.id == id) || guard(&self.grace).get(&id).is_some_and(|t| *t > Instant::now()));
        if self.stop.load(SeqCst) {
            Err("Oda kapandı.")
        } else if guard(&self.banned).contains(&id) {
            Err("Bu odadan çıkarıldın.")
        } else if back || approved {
            if all.iter().filter(|m| m.id != id).count() >= MAX_MEMBERS { Err("Oda dolu.") } else { Ok(back) }
        } else if code != self.code {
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
        }
        self.changed(sh, Ev::Ask);
        sh.nudge();
        let r = tokio::select! {
            r = timeout(Duration::from_secs(APPROVAL_SECS), answer) => r.ok().and_then(|r| r.ok()),
            _ = conn.closed() => None,
        };
        guard(&self.waiting).retain(|w| w.conn != me);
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
        self.end_stage(Some((conn.stable_id(), None)));
        let Some(m) = m else { return false };
        let kicked = guard(&self.banned).contains(&m.id);
        if cut && !kicked {
            guard(&self.grace).insert(m.id, Instant::now() + GRACE);
        }
        if !self.stop.load(SeqCst) {
            self.say("", &format!("{} {}", m.name, if kicked { "çıkarıldı" } else if cut { "bağlantısı koptu" } else { "çıktı" }));
        }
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
        let mut t = match ask {
            _ if self.solo && self.hidden() => "Ekranın karartıldı".to_string(),
            _ if self.solo => "Ekranını odaya gösteriyorsun".to_string(),
            Some(name) => format!("{name} girmek istiyor"),
            None => match (self.asking().first(), self.presenter()) {
                (Some(a), _) => format!("{} ekranını göstermek istiyor", a.0),
                (_, Some(p)) => format!("{} gösteriyor, odada {n} kişi", p.0),
                _ if self.hidden() => format!("Ekranın karartıldı, odada {n} kişi"),
                _ if self.lost() => "Gösterdiğin pencere kapandı, yenisini seç".to_string(),
                _ => format!("{n} kişi izliyor"),
            },
        };
        if left <= LAST && !self.solo {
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
                move || if let Some(r) = b.upgrade() { r.toggle_hide() }));
        }
        drop(s);
        match ev {
            // Kapida zaten bekleyen varken yeniden calma: ust uste istekle rahatsiz edilmesin.
            Ev::Ask if self.waiting().len() > 1 => {}
            Ev::Ask | Ev::Warn => crate::sys::chime("SystemExclamation"),
            Ev::In => crate::sys::chime("DeviceConnect"),
            Ev::Out => crate::sys::chime("DeviceDisconnect"),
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
                let (mut minute, mut hidden, mut warned) = (u64::MAX, (false, false, 0), false);
                loop {
                    let left = room.left();
                    if left.is_zero() {
                        room.expired.store(true, SeqCst);
                        return;
                    }
                    let last = left <= LAST;
                    let now = if last { left.as_secs().div_ceil(60) } else { u64::MAX };
                    if last && !warned {
                        room.say("", "Odanın kapanmasına 5 dakika kaldı.");
                        room.changed(&sh, Ev::Warn);
                    } else if now != minute || hidden != (room.hidden() || room.lost(), room.presenter().is_some(), room.asking().len()) {
                        room.changed(&sh, Ev::Quiet);
                    }
                    (minute, hidden, warned) = (now, (room.hidden() || room.lost(), room.presenter().is_some(), room.asking().len()), last);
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
            let _ = code::publish(room.code.clone(), ep.id(), true, ready).await;
            room.ready.store(false, SeqCst);
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    };
    let accept = async {
        // Henuz girmemis baglantilar sinirli; girenler yeri bosaltir.
        let slots = Arc::new(tokio::sync::Semaphore::new(8));
        while let Some(inc) = ep.accept().await {
            let Ok(slot) = slots.clone().try_acquire_owned() else { inc.refuse(); continue };
            let (sh, room, fast) = (sh.clone(), room.clone(), fast.clone());
            tokio::spawn(async move {
                if let Ok(Ok(door)) = timeout(Duration::from_secs(15), async { inc.await }).await {
                    let come = enter(&sh, &room, &fast, &door).await;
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

/// Onaylanip dogrudan hatta gecmis kisi.
struct Come { conn: Connection, tx: SendStream, rx: RecvStream, id: EndpointId, name: String, my: String, code: String, resume: bool, back: bool }

/// Kapida: denetim, onay, tasinma. None: geri cevrildi.
async fn enter(sh: &Arc<Shared>, room: &Arc<Room>, fast: &crate::fast::Fast, door: &Connection) -> Result<Option<Come>> {
    let (mut tx, mut rx) = timeout(Duration::from_secs(10), door.accept_bi()).await??;
    let ToHost::Hello { name, code, resume, fast: theirs, .. } = timeout(Duration::from_secs(10), recv_max(&mut rx, MAX_HELLO)).await?? else {
        bail!("beklenmeyen mesaj");
    };
    let id = door.remote_id();
    let my = clean_name(&sh.lock().my_name);
    // Listendeki biri baska ad yazsa da oda onu senin bildigin adla gorur.
    let name = { let (s, n) = (sh.lock(), clean_name(&name)); s.known.get(&id.to_z32()).filter(|k| !same_nick(&k.name, &n)).map_or(n, |k| clean_name(&k.name)) };
    let first = { let all = room.members(); room.check(&all, id, &code, resume, false) };
    let back = match first {
        Ok(b) => b,
        Err(why) => return reject(&mut tx, door, why).await.map(|_| None),
    };
    if !back && let Err(why) = room.ask(sh, door, &name, &my).await {
        return reject(&mut tx, door, if room.stop.load(SeqCst) { "Oda kapandı." } else { why }).await.map(|_| None);
    }
    let (conn, tx, rx) = fast.invite(door, &mut tx, theirs).await?;
    Ok(Some(Come { conn, tx, rx, id, name, my, code, resume, back }))
}

async fn member(sh: &Arc<Shared>, room: &Arc<Room>, come: Come, slot: tokio::sync::OwnedSemaphorePermit) -> Result<()> {
    let Come { conn, mut tx, mut rx, id, name, my, code, resume, back } = come;
    let conn = &conn;
    let mut snd = room.sound.load(SeqCst);
    let (ftx, mut frx) = mpsc::channel::<Packet>(HARD as usize);
    let (order, mut orders) = mpsc::channel::<ToViewer>(256);
    let me = Member {
        name, id, conn: conn.clone(), low: false.into(), fit: Mutex::new(Fit::new()), rate: Mutex::new(Rate::new(Instant::now())),
        flow: Flow::default(), seq: 0.into(), queued: 0.into(), need: true.into(), hears: false.into(), tx: ftx, back: Back { tx: order, conn: conn.clone() },
    };
    let me = match room.join(me, &my, &code, resume, !back) {
        Ok(m) => m,
        Err(why) => return reject(&mut tx, conn, why).await,
    };
    // Yeni gelen, kendinden once yazilanlari gormez.
    let mut next = guard(&room.chat).0;
    room.say("", &format!("{} {}", me.name, if back { "geri döndü" } else { "girdi" }));
    timeout(Duration::from_secs(10), send(&mut tx, &ToViewer::Accepted { name: my, control: false, sound: snd, clip: false, monitors: 1 })).await??;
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
    let status = async {
        let (mut cur, mut info, mut load, mut turn) = (None, None, Cost::default(), 0u32);
        loop {
            let era = room.era(); // once nesil, sonra durum
            let stage = guard(&room.stage).as_ref().map(|s| (s.id, s.name.clone(), s.hidden, s.cursor));
            let p = match &stage {
                Some(s) => s.3.filter(|_| s.0 != id && !s.2),
                None => room.screen(&capture::monitors()).as_ref().and_then(capture::cursor_in).filter(|_| !room.dark()),
            };
            if p != cur {
                cur = p;
                send(&mut tx, &ToViewer::Cursor(p)).await?;
            }
            for (from, text) in room.news(&mut next) {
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
        loop {
            match recv_max::<ToHost>(&mut rx, MAX_HELLO).await? {
                ToHost::Ack(n) => me.flow.ack(n),
                ToHost::Refresh => me.need.store(true, SeqCst),
                ToHost::Sound(b) => me.hears.store(b, SeqCst),
                ToHost::Chat(t) => {
                    if pace.ok() {
                        room.say(&me.name, &t);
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
    tokio::select! { r = video => r, r = status => r, r = reader => r, r = stage_in => r, _ = conn.closed() => Ok(()) }
}

/// Uyelerin hizina bakar, yetismeyeni kucuk goruntuye alir. Ortak hiz icin carpan doner.
fn tune(all: &[&Arc<Member>], bps: u32, fixed: bool) -> Option<f32> {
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
            m.need.store(true, SeqCst);
            m.low.store(f.low, SeqCst);
        }
    }
    high.get(high.len() / 2).copied()
}

fn drop_stalled(room: &Room, all: &[Arc<Member>]) {
    for m in all.iter().filter(|m| m.flow.oldest().is_some_and(|t| t > STALL)) {
        guard(&room.grace).insert(m.id, Instant::now() + GRACE);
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
                flow: Flow::default(), seq: 0.into(), queued: 0.into(), need: true.into(), hears: false.into(), tx, back: Back { tx: mpsc::channel(1).0, conn: conn.clone() },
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

/// Yakala, sikistir, dagit.
fn stream(room: &Room) -> Result<()> {
    let (mut cap, mut hi, mut lo) = (None::<capture::Capturer>, None::<AnyEnc>, None::<(Enc, usize, usize, bool)>);
    let (mut hw_ok, mut slow, mut fps, mut settle) = (true, false, codec::FPS, 0u32);
    let (mut motion, mut load, mut small) = (Motion::new(), Load::new(), vec![]);
    let (mut set, mut seen) = ((0, u8::MAX, false), None);
    let long_ago = Instant::now() - Duration::from_secs(5);
    let mut last_look = Instant::now();
    let (mut stage_of, mut want) = (None::<usize>, codec::START_BPS);
    let (mut last_rate, mut last_key, mut last_lo, mut last_lo_key, mut waiting) = (Instant::now(), long_ago, long_ago, long_ago, None::<Instant>);
    while !room.stop.load(SeqCst) {
        let start = Instant::now();
        let all = room.members();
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
                let k = { let _s = guard(&room.stage); tune(&others, want, false).unwrap_or(1.0) };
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
            let size = if set.1 == 2 || (set.1 == 0 && motion.on) { (1280, 800) } else { (1920, 1200) };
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
        let fresh = match c.grab(50) {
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
                    (hw_ok, hi) = (false, None);
                    continue;
                }
                Err(e) => return Err(e),
            };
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
            let k = {
                // Tam bu sirada baskasi gostermeye basladiysa hizini o dal yonetir.
                let s = guard(&room.stage);
                if s.is_some() {
                    continue;
                }
                tune(&all.iter().collect::<Vec<_>>(), bps, room.solo)
            };
            if let (Some(enc), Some(k)) = (hi.as_mut(), k) {
                let max = (UPLOAD / all.len() as u32).min(if enc.is_hw() { codec::HW_MAX_BPS } else { codec::MAX_BPS }).min(room.cap.load(SeqCst));
                if (k != 1.0 || bps > max) && !enc.set_bitrate(((bps as f32 * k) as u32).min(max)) {
                    cap = None;
                }
                room.bps.store(enc.bitrate(), SeqCst);
            }
        }
        let pace = if hi.is_some() { fps } else { low_fps };
        std::thread::sleep(Duration::from_secs_f32(1.0 / pace).saturating_sub(start.elapsed()));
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
        let (id, room) = code::lookup(&ep, &code).await.unwrap();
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
        let code = room.code.clone();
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
        let enter = || tokio::spawn(view(g.clone(), ep.clone(), Target::Code(room.code.clone()), String::new()));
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
        until("sohbet", 5, || lines().iter().any(|l| l == &("ev 2".to_string(), "satir 0".to_string())) && lines().iter().any(|l| l.0 == "Ev")).await;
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
        guard(&room.grace).insert(ep.id(), Instant::now() + GRACE);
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
        room.extend();
        assert!(room.left() <= before);
        *guard(&room.ends) = Instant::now() + Duration::from_secs(200);
        room.extend();
        assert!(room.left() > Duration::from_secs(3700));
        let t = enter();
        until("son giris", 25, asks).await;
        room.answer(ep.id(), true);
        until("icerde", 10, sees).await;
        *guard(&room.ends) = Instant::now() + Duration::from_secs(1);
        timeout(Duration::from_secs(8), task).await.expect("suresi doldu ama kapanmadi").unwrap();
        t.await.unwrap();
        assert_eq!(g.lock().view_msg.as_deref(), Some("Odanın süresi doldu."));
        assert!(h.lock().room.is_none() && h.lock().room_note.is_some() && room.lines().is_empty());
    }

    /// Ayrilmis biri "kopmustum" diyerek onaysiz giremez.
    async fn no_free_return(room: &Arc<Room>, ep: &Endpoint) {
        let (id, _) = code::lookup(ep, &room.code).await.unwrap();
        let h = crate::fast::Hello { name: "ev".into(), code: String::new(), password: String::new(), resume: true };
        assert!(crate::fast::knock(ep, id, ROOM_ALPN, h, false, || {}).await.unwrap().is_err());
        assert!(room.members().is_empty());
    }

    /// Uye ekranini gosterir: izin, dagitim, karartma, kesme, reddetme, kopma.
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
            tokio::spawn(view(s.clone(), e.clone(), Target::Code(room.code.clone()), String::new()));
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
        let slow = tokio::spawn(slow_guest(room.code.clone(), Duration::from_millis(400)));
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
        tokio::spawn(view(g.clone(), ep, Target::Code(room.code.clone()), String::new()));
        until("icerde", 25, || room.members().len() == 1).await;
        let id = room.members()[0].conn.stable_id();
        tokio::time::sleep(STALL + Duration::from_secs(3)).await;
        assert!(room.members().first().is_some_and(|m| m.conn.stable_id() == id) && g.frames.load(SeqCst) == 0);
        room.hide(false);
        until("goruntu geldi", 5, || g.frames.load(SeqCst) > 0).await;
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
        tokio::spawn(slow_guest(room.code.clone(), Duration::ZERO));
        until("ilk uye", 20, || room.members().first().is_some_and(|m| m.flow.acked() > 5)).await;
        let low = room.members()[0].clone();
        guard(&low.fit).low = true;
        low.need.store(true, SeqCst);
        low.low.store(true, SeqCst);
        tokio::spawn(slow_guest(room.code.clone(), Duration::from_secs(3600)));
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
                for _ in 0..want { tokio::spawn(slow_guest(room.code.clone(), Duration::ZERO)); }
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
