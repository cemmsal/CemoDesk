//! Kamera: kucuk H.264 goruntu (384x216, 15 kare/sn) -> oda sahibi -> digerleri. Islemciyi yormaz, ekran yayinindan sonra gelir.
//! Her odada kapali baslar; yalnizca kisinin kendisi acabilir. Hicbir yere kaydedilmez. Kapaninca aygit birakilir, isigi soner.
use crate::{codec::Enc, dec::Dec, hw::{self, nal_kinds}, proto::MAX_CAM};
use anyhow::{Context, Result, anyhow, bail};
use eframe::egui::{Color32, ColorImage};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock, Weak, atomic::{AtomicBool, AtomicU32, Ordering::SeqCst}, mpsc},
    time::{Duration, Instant},
};
use windows::{Win32::{Media::MediaFoundation::*, System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize}}, core::{GUID, Interface, PWSTR}};

pub const W: usize = 384;
pub const H: usize = 216;
pub const FPS: u32 = 15;
pub const BPS: u32 = 250_000;
/// Bir odada ayni anda acik kamera.
pub const MAX_ON: usize = 6;
/// Yeni gelen ya da kare kaciran en gec bu surede goruntuye kavusur.
const KEY: Duration = Duration::from_secs(2);
/// Goruntulere bu suredir bakilmiyorsa (pencere kucuk, oyun acik) cozulmez.
const UNSEEN: Duration = Duration::from_millis(2500);
/// Daha buyugunu yollayan kurala uymuyordur.
const LIMIT: [usize; 2] = [640, 480];

/// Secilen kameranin Windows kimligi; bos: ilk kamera.
pub static DEVICE: Mutex<String> = Mutex::new(String::new());
/// Kutular gizli secili: yeni odada da bastan istenmez.
pub static HIDE: AtomicBool = AtomicBool::new(false);
/// Kamera neden acilamadi?
pub static BROKEN: Mutex<Option<&'static str>> = Mutex::new(None);

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub type Face = Arc<ColorImage>;

pub enum Out {
    /// (H.264, tam kare mi, `turn`). Cevap false: gitmedi, siradaki tam kare olmali.
    Frame(Vec<u8>, bool, u32),
    /// Kameram acildi/kapandi, digerlerini goruyor muyum.
    State { on: bool, see: bool, turn: u32 },
}

/// Bir odadaki kameralar: benimki ve gelenler.
pub struct Camera {
    on: AtomicBool,
    /// Her acip kapatmada artar: kapatilmadan once alinmis kare gonderilmez.
    turn: AtomicU32,
    busy: AtomicBool,
    shut: AtomicBool,
    /// Acma, kapama ve odanin bitisi birbirine karismaz: biten odada kamera yeniden acilamaz.
    gate: Mutex<()>,
    say: Mutex<()>,
    /// Siradaki kare tam olsun.
    whole: AtomicBool,
    /// Gercekte acilan kamera; once kendine bakan, baska kamerayi yayinlamasin.
    used: Mutex<String>,
    /// Bu acilista secili olan kamera.
    with: Mutex<String>,
    /// Digerlerinin kameralarini goster.
    see: AtomicBool,
    /// Yalnizca onizleme: sikistirilmaz, gonderilmez.
    probe: bool,
    bps: AtomicU32,
    mine: Mutex<Option<(Face, usize, String)>>,
    faces: Mutex<HashMap<u8, Seen>>,
    /// Zinciri saglam gelenler; digerlerinde tam kare beklenir.
    ok: Mutex<HashMap<u8, u32>>,
    chain: AtomicU32,
    looked: Mutex<Instant>,
    inbox: OnceLock<mpsc::SyncSender<(u8, u32, Vec<u8>)>>,
    me: Weak<Camera>,
    out: Box<dyn Fn(Out) -> bool + Send + Sync>,
    wake: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub struct Seen { pub img: Face, pub n: usize, pub at: Instant }

impl Camera {
    pub fn new(out: impl Fn(Out) -> bool + Send + Sync + 'static, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Self::make(false, Box::new(out), Box::new(wake))
    }
    /// Yalnizca bu pencerede gorunen deneme.
    pub fn preview(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let c = Self::make(true, Box::new(|_| true), Box::new(wake));
        c.set(true);
        c
    }
    fn make(probe: bool, out: Box<dyn Fn(Out) -> bool + Send + Sync>, wake: Box<dyn Fn() + Send + Sync>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            on: false.into(), turn: 0.into(), busy: false.into(), shut: false.into(), gate: Default::default(), say: Default::default(), whole: false.into(), used: Default::default(), with: Default::default(), chain: 0.into(), see: (!HIDE.load(SeqCst)).into(), probe, bps: BPS.into(), mine: Default::default(),
            faces: Default::default(), ok: Default::default(), looked: Mutex::new(Instant::now()), inbox: OnceLock::new(), me: me.clone(), out, wake,
        })
    }
    pub fn on(&self) -> bool {
        self.on.load(SeqCst)
    }
    pub fn sees(&self) -> bool {
        self.see.load(SeqCst)
    }
    pub fn set(&self, on: bool) {
        self.turn_to(on, None, None);
    }
    /// Yalnizca bu acilis hala suruyorsa kapatir: eski cekim, yeniden acilan kamerayi kapatamaz.
    fn end(&self, turn: u32, why: Option<&'static str>) -> bool {
        self.turn_to(false, Some(turn), why)
    }
    /// Hata yazisi ve kamera secimi acilisla ayni kilitte degisir: ikisi de baska acilisa karisamaz.
    fn turn_to(&self, on: bool, only: Option<u32>, why: Option<&'static str>) -> bool {
        {
            let _g = guard(&self.gate);
            let on = on && !self.shut.load(SeqCst);
            if only.is_some_and(|t| t != self.turn()) || self.on.swap(on, SeqCst) == on {
                return false;
            }
            self.turn.fetch_add(1, SeqCst);
            if on {
                *guard(&BROKEN) = None;
                *guard(&self.with) = guard(&DEVICE).clone();
            } else if why.is_some() {
                *guard(&BROKEN) = why;
            }
        }
        if !on {
            *guard(&self.mine) = None;
        }
        self.tell();
        if on && cfg!(not(any(test, feature = "onizleme"))) && !self.busy.swap(true, SeqCst) {
            let me = self.me.clone();
            std::thread::spawn(move || film(&me));
        }
        (self.wake)();
        true
    }
    /// Gizleyince karsidan istenmez de: internet ve islemci harcamaz.
    pub fn set_see(&self, see: bool) {
        if self.see.swap(see, SeqCst) != see {
            self.forget();
            self.tell();
        }
    }
    /// Zincirler koptu (akis yeniden acildi ya da gizlendi): herkes tam kareden baslar. Kilit sirasi: ok, faces.
    pub fn forget(&self) {
        let mut ok = guard(&self.ok);
        ok.clear();
        if !self.sees() {
            guard(&self.faces).clear();
        }
    }
    pub fn whole(&self) {
        self.whole.store(true, SeqCst);
    }
    pub fn turn(&self) -> u32 {
        self.turn.load(SeqCst)
    }
    /// Hala ayni acilis mi? Kapatip acan kisinin eski kareleri gecersizdir.
    pub fn is(&self, turn: u32) -> bool {
        self.on() && self.turn() == turn
    }
    pub fn over(&self) -> bool {
        self.shut.load(SeqCst)
    }
    /// Onizleme: goruntu ile onu ceken kamera birlikte okunur, onay baska kameraya gitmez.
    pub fn shown(&self) -> Option<(Face, usize, String)> {
        guard(&self.mine).clone()
    }
    pub fn tell(&self) {
        // Ayni anda iki haber ters sirada gitmesin.
        let _one = guard(&self.say);
        let s = { let _g = guard(&self.gate); Out::State { on: self.on(), see: self.sees(), turn: self.turn() } };
        (self.out)(s);
    }
    /// Oda bitti: kamera birakilir, yeniden acilamaz.
    pub fn close(&self) {
        {
            let _g = guard(&self.gate);
            self.shut.store(true, SeqCst);
            self.on.store(false, SeqCst);
            self.turn.fetch_add(1, SeqCst);
        }
        *guard(&self.mine) = None;
        let mut ok = guard(&self.ok);
        ok.clear();
        guard(&self.faces).clear();
    }
    pub fn rate(&self, bps: u32) {
        self.bps.store(bps.clamp(crate::codec::MIN_BPS, BPS), SeqCst);
    }
    pub fn mine(&self) -> Option<(Face, usize)> {
        self.shown().map(|m| (m.0, m.1))
    }
    /// Cizim sirasinda cagrilir; cagrilmadigi surece gelenler cozulmez.
    pub fn face(&self, tag: u8) -> Option<Seen> {
        *guard(&self.looked) = Instant::now();
        guard(&self.faces).get(&tag).cloned()
    }
    /// Kamerasi kapananin son goruntusu ekranda kalmaz.
    pub fn keep(&self, tags: &[u8]) {
        let mut ok = guard(&self.ok);
        ok.retain(|t, _| tags.contains(t));
        guard(&self.faces).retain(|t, _| tags.contains(t));
    }
    /// Onun akisi bastan basladi.
    pub fn restart(&self, tag: u8) {
        self.lost(tag);
    }
    fn lost(&self, tag: u8) {
        guard(&self.ok).remove(&tag);
    }
    /// Agdan gelen kare.
    pub fn seen(&self, tag: u8, data: Vec<u8>) {
        if self.shut.load(SeqCst) || self.probe || !fair(&data) {
            return;
        }
        if !self.sees() || guard(&self.looked).elapsed() > UNSEEN {
            return self.lost(tag);
        }
        let mut ok = guard(&self.ok);
        if !self.sees() || self.over() {
            return; // tam bu sirada gizlendi
        }
        let chain = match ok.get(&tag) {
            Some(c) => *c,
            None if !nal_kinds(&data).0 || ok.len() > crate::room::MAX_MEMBERS => return,
            None => self.chain.fetch_add(1, SeqCst) + 1,
        };
        let tx = self.inbox.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel(24);
            let me = self.me.clone();
            std::thread::spawn(move || open_faces(&me, &rx));
            tx
        });
        if tx.try_send((tag, chain, data)).is_ok() { ok.insert(tag, chain); } else { ok.remove(&tag); }
    }
    /// Kameradan gelen kare (BGRA, W x H).
    fn shot(&self, turn: u32, bgra: &[u8], enc: &mut Option<(Enc, Instant)>, n: usize) -> Result<bool> {
        let live = || self.is(turn);
        if !live() {
            return Ok(false);
        }
        let px = bgra.chunks_exact(4).map(|p| Color32::from_rgb(p[2], p[1], p[0])).collect();
        {
            let id = guard(&self.used).clone();
            let mut m = guard(&self.mine);
            if !live() {
                return Ok(false);
            }
            *m = Some((Arc::new(ColorImage::new([W, H], px)), n, id));
        }
        (self.wake)();
        if self.probe {
            return Ok(true);
        }
        if enc.is_none() {
            *enc = Some((Enc::new(BPS, FPS as f32, true)?, Instant::now()));
        }
        let Some((e, key)) = enc.as_mut() else { return Ok(true) };
        e.set_bitrate(self.bps.load(SeqCst));
        // Acildigi haber yoldayken gidenler alinmaz; ilk saniyede sik tam kare ki goruntu hemen gelsin.
        let every = if n < 20 { Duration::from_millis(300) } else { KEY };
        if self.whole.swap(false, SeqCst) || key.elapsed() > every {
            *key = Instant::now();
            e.keyframe();
        }
        let d = e.encode(bgra, W, H)?;
        if d.is_empty() || d.len() > MAX_CAM {
            if !d.is_empty() { e.keyframe(); }
            return Ok(true);
        }
        let k = nal_kinds(&d).0;
        // Sikistirirken kapatildiysa bu kare hic cikmaz.
        if live() && !(self.out)(Out::Frame(d, k, turn)) {
            e.keyframe();
        }
        Ok(true)
    }
}

fn open_faces(me: &Weak<Camera>, rx: &mpsc::Receiver<(u8, u32, Vec<u8>)>) {
    let (mut decs, mut old, mut n) = (HashMap::<u8, (u32, Dec)>::new(), vec![], 0);
    while let Ok((tag, chain, data)) = rx.recv() {
        let Some(c) = me.upgrade() else { return };
        {
            // Kopan, gizlenen ya da kapanan kameranin kuyruktaki kareleri ve cozucusu atilir.
            let ok = guard(&c.ok);
            decs.retain(|t, d| ok.get(t) == Some(&d.0));
            if ok.get(&tag) != Some(&chain) {
                continue;
            }
        }
        let (_, d) = match decs.entry(tag) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => match Dec::soft() { Ok(d) => e.insert((chain, d)), Err(_) => continue },
        };
        match d.push(&data) {
            Ok(true) if d.size()[0] <= LIMIT[0] && d.size()[1] <= LIMIT[1] => {
                n += 1;
                let img = d.image(&mut old);
                // `keep` bu sirada kaldirdiysa geri konmaz.
                let ok = guard(&c.ok);
                if ok.get(&tag) == Some(&chain) {
                    guard(&c.faces).insert(tag, Seen { img, n, at: Instant::now() });
                }
                drop(ok);
                (c.wake)();
            }
            Ok(false) => {}
            _ => {
                // Bu arada yeni zincir basladiysa ona dokunulmaz.
                let mut ok = guard(&c.ok);
                if ok.get(&tag) == Some(&chain) {
                    ok.remove(&tag);
                }
                decs.remove(&tag);
            }
        }
    }
}

/// Yalnizca bizim kodlayicimizin urettigi sade bicim ve kucuk boy: cozucu, boyunu gormeden hic calistirilmaz.
pub fn fair(d: &[u8]) -> bool {
    if d.is_empty() || d.len() > MAX_CAM {
        return false;
    }
    let mut any = false;
    for i in 0..d.len().saturating_sub(3) {
        if d[i..i + 3] == [0, 0, 1] {
            any = true;
            match d[i + 3] & 31 {
                1 | 5 | 6 | 8 | 9 => {}
                7 if sps(&d[i + 4..]).is_some_and(|(w, h)| w <= LIMIT[0] && h <= LIMIT[1]) => {}
                _ => return false,
            }
        }
    }
    any
}

/// Goruntu boyu; taban profil (66), tam kareli (taramasiz) bicim disindakiler ve bozuk olanlar None.
fn sps(d: &[u8]) -> Option<(usize, usize)> {
    let (mut b, mut zeros) = (Vec::with_capacity(48), 0);
    for x in d.iter().take(64) {
        match *x {
            3 if zeros >= 2 => zeros = 0, // araya konan koruma bayti
            0 | 1 if zeros >= 2 => break, // siradaki parca
            0 => { zeros += 1; b.push(0) }
            x => { zeros = 0; b.push(x) }
        }
    }
    if *b.first()? != 66 {
        return None;
    }
    let mut r = Bits(&b, 24);
    r.ue()?; // kimlik
    r.ue()?; // kare sayaci
    match r.ue()? {
        0 => { r.ue()?; }
        2 => {}
        _ => return None,
    }
    if r.ue()? > 4 {
        return None; // cok sayida baslangic karesi bellek yer
    }
    r.bit()?; // bosluk izni
    let (w, h) = (r.ue()?, r.ue()?);
    // Taramali bicimde gercek yukseklik iki katidir; bizde yok, kabul edilmez.
    (r.bit()? == 1).then_some(((w as usize + 1) * 16, (h as usize + 1) * 16))
}
struct Bits<'a>(&'a [u8], usize);
impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let v = self.0.get(self.1 / 8)? >> (7 - self.1 % 8) & 1;
        self.1 += 1;
        Some(v as u32)
    }
    fn ue(&mut self) -> Option<u32> {
        let mut z = 0;
        while self.bit()? == 0 {
            z += 1;
            if z > 20 {
                return None;
            }
        }
        let mut v = 1;
        for _ in 0..z {
            v = v << 1 | self.bit()?;
        }
        Some(v - 1)
    }
}

const GONE: &str = "Seçtiğin kamera takılı değil. Yanındaki oktan başka bir kamera seç.";
const HELD: &str = "Kamera açılamadı. Başka bir program kullanıyor olabilir, onu kapatıp yeniden dene.";
const DENIED: &str = "Windows kameraya izin vermiyor. Ayarlar > Gizlilik > Kamera'da \"masaüstü uygulamaları\" izninin açık olduğuna bak.";
const NONE: &str = "Takılı kamera bulunamadı.";

fn film(me: &Weak<Camera>) {
    let (mut tries, mut last) = (0, 0);
    loop {
        let Some(c) = me.upgrade() else { return };
        if !c.on() {
            c.busy.store(false, SeqCst);
            if !c.on() || c.busy.swap(true, SeqCst) {
                return;
            }
        }
        let (want, turn) = {
            let _g = guard(&c.gate);
            (if c.probe { guard(&DEVICE).clone() } else { guard(&c.with).clone() }, c.turn())
        };
        if turn != last {
            (tries, last) = (0, turn);
        }
        // Acilistan sonra baska kamera secildi: yayin ona gecmez, once onizlenir.
        if *guard(&DEVICE) != want {
            if !c.probe {
                c.end(turn, None);
            }
            continue;
        }
        drop(c);
        let (mut enc, mut n) = (None, 0);
        let live = || me.upgrade().is_some_and(|c| c.is(turn)) && *guard(&DEVICE) == want;
        let r = shoot(&want, &live, |id| if let Some(c) = me.upgrade() { *guard(&c.used) = id }, |bgra| {
            n += 1;
            let Some(c) = me.upgrade().filter(|_| live()) else { return Ok(false) };
            c.shot(turn, bgra, &mut enc, n)
        });
        let Some(c) = me.upgrade() else { return };
        if n > 3 * FPS as usize { // bir sure gercekten calistiysa
            tries = 0;
        }
        let Err(e) = r else { continue };
        if !live() {
            continue;
        }
        let code = e.downcast_ref::<windows::core::Error>().map_or(0, |e| e.code().0 as u32);
        // Az once birakilan kamera (onizleme, baska program) hemen acilmayabilir.
        tries += 1;
        if tries < 8 && code != 0x8007_0005 && !e.is::<Missing>() {
            *guard(&c.mine) = None;
            drop(c);
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        tries = 0;
        c.end(turn, Some(if let Some(m) = e.downcast_ref::<Missing>() { m.0 } else if code == 0x8007_0005 { DENIED } else { HELD }));
    }
}

#[derive(Debug)]
struct Missing(&'static str);
impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(self.0) }
}
impl std::error::Error for Missing {}

fn attrs(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    a.ok_or_else(|| anyhow!("ayar"))
}

fn text(a: &IMFActivate, key: &GUID) -> Result<String> {
    let (mut p, mut n) = (PWSTR::null(), 0);
    unsafe {
        a.GetAllocatedString(key, &mut p, &mut n)?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as _));
        Ok(s?)
    }
}

fn found() -> Result<Vec<IMFActivate>> {
    if !hw::mf() {
        bail!("Media Foundation açılmadı");
    }
    let a = attrs(1)?;
    unsafe {
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&a, &mut p, &mut n)?;
        if p.is_null() {
            return Ok(vec![]);
        }
        let v = (0..n as usize).filter_map(|i| (*p.add(i)).take()).collect();
        CoTaskMemFree(Some(p as _));
        Ok(v)
    }
}

/// Takili kameralar: (kimlik, ad). Hicbiri acilmaz, isigi yanmaz.
pub fn devices() -> Result<Vec<(String, String)>> {
    Ok(found()?.iter().filter_map(|a| Some((text(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK).ok()?, text(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).ok()?))).collect())
}

/// Ne olursa olsun aygit birakilir.
struct Source(IMFActivate, IMFMediaSource);
/// Media Foundation kaynagi her is parcacigindan kapatilabilir.
struct Remote<'a>(&'a IMFMediaSource);
unsafe impl Send for Remote<'_> {}
impl Remote<'_> {
    fn stop(&self) -> bool {
        unsafe { self.0.Shutdown() }.is_ok()
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            let _ = self.1.Shutdown();
            let _ = self.0.ShutdownObject();
        }
    }
}

/// `live` bitince aygit, surucu kare beklerken takilmis olsa da kapatilir.
fn shoot(want: &str, live: &(impl Fn() -> bool + Sync), used: impl Fn(String), each: impl FnMut(&[u8]) -> Result<bool>) -> Result<()> {
    let mut all = found()?;
    if all.is_empty() {
        return Err(Missing(NONE).into());
    }
    let id = |a: &IMFActivate| text(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
    // Secilen kamera yoksa baskasi acilmaz: kisi neyin gorundugunu bilmeli.
    let i = if want.is_empty() { 0 } else { all.iter().position(|a| id(a).is_ok_and(|s| s == want)).ok_or(Missing(GONE))? };
    let a = all.swap_remove(i);
    used(id(&a)?);
    unsafe {
        let m: IMFMediaSource = a.ActivateObject()?;
        let s = Source(a, m);
        let r = MFCreateSourceReaderFromMediaSource(&s.1, &reader_attrs()?)?;
        let (done, far) = (AtomicBool::new(false), Remote(&s.1));
        std::thread::scope(|t| {
            t.spawn(|| {
                let far = far;
                let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                while !done.load(SeqCst) && (live() || !far.stop()) {
                    std::thread::sleep(Duration::from_millis(60));
                }
                if com { CoUninitialize() }
            });
            let r = read(&r, FPS, live, each);
            done.store(true, SeqCst);
            r
        })
    }
}

fn reader_attrs() -> Result<IMFAttributes> {
    let a = attrs(1)?;
    unsafe { a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)? };
    Ok(a)
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

fn pair(t: &IMFMediaType, k: &GUID) -> (u32, u32) {
    unsafe { t.GetUINT64(k) }.map_or((0, 0), |v| ((v >> 32) as u32, v as u32))
}

/// 640x360'a en yakin, 15 kareyi tutan, acmasi kolay bicim. Kucuk olan daha az yorar.
fn cost(w: u32, h: u32, fps: f32, packed: bool) -> f32 {
    let px = (w as f32 * h as f32 / (640.0 * 360.0)).max(0.01);
    let shape = ((w as f32 / h.max(1) as f32) / (16.0 / 9.0)).ln().abs();
    px.ln().abs() + shape + if px < 0.35 { 3.0 } else { 0.0 } + if fps + 0.5 < FPS as f32 { 2.0 } else { 0.0 } + if packed { 0.4 } else { 0.0 }
}

/// `fps`: saniyede en fazla bu kadar kare verilir.
fn read(r: &IMFSourceReader, fps: u32, live: &impl Fn() -> bool, mut each: impl FnMut(&[u8]) -> Result<bool>) -> Result<()> {
    unsafe {
        let mut best: Option<(f32, IMFMediaType)> = None;
        for i in 0..300 {
            let Ok(t) = r.GetNativeMediaType(VIDEO, i) else { break };
            let ((w, h), (a, b)) = (pair(&t, &MF_MT_FRAME_SIZE), pair(&t, &MF_MT_FRAME_RATE));
            let raw = t.GetGUID(&MF_MT_SUBTYPE).is_ok_and(|g| g == MFVideoFormat_NV12 || g == MFVideoFormat_YUY2);
            let c = cost(w, h, a as f32 / b.max(1) as f32, !raw);
            if best.as_ref().is_none_or(|b| c < b.0) {
                best = Some((c, t));
            }
        }
        let native = best.context("kamera biçimi yok")?.1;
        r.cast::<IMFSourceReaderEx>()?.SetNativeMediaType(VIDEO, &native)?;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        r.SetCurrentMediaType(VIDEO, None, &t)?;
        let size = || -> Result<(usize, usize)> {
            let (w, h) = pair(&r.GetCurrentMediaType(VIDEO)?, &MF_MT_FRAME_SIZE);
            if w < 16 || h < 16 || w > 8192 || h > 8192 {
                bail!("beklenmeyen kamera boyutu");
            }
            Ok((w as usize, h as usize))
        };
        let (mut dim, mut out, mut due, mut quiet) = (size()?, vec![0u8; W * H * 4], 0i64, 0);
        while live() {
            let (mut flags, mut at, mut s) = (0, 0, None);
            r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut at), Some(&mut s))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                bail!("kamera durdu");
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                dim = size()?;
            }
            let Some(s) = s else {
                quiet += 1;
                if quiet > 200 {
                    bail!("kamera kare vermiyor");
                }
                continue;
            };
            quiet = 0;
            // Zaman damgasi geri giderse (aygit sifirlandi) bastan.
            if at < due && due - at < 10_000_000 {
                continue;
            }
            due = at + 10_000_000 / fps as i64 * 9 / 10;
            let b = s.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            b.Lock(&mut p, None, Some(&mut n))?;
            let ok = !p.is_null() && shrink(std::slice::from_raw_parts(p, n as usize), dim.0, dim.1, &mut out);
            b.Unlock()?;
            if !ok {
                bail!("beklenmeyen kamera karesi");
            }
            if !each(&out)? {
                break;
            }
        }
        Ok(())
    }
}

/// NV12 kareyi ortasindan 16:9 kirpip W x H BGRA'ya kucultur.
fn shrink(d: &[u8], w: usize, h: usize, out: &mut [u8]) -> bool {
    if d.len() < w * h + w * h.div_ceil(2) {
        return false;
    }
    let (cw, ch) = if w * H > h * W { (h * W / H, h) } else { (w, w * H / W) };
    let (x0, y0) = ((w - cw) / 2, (h - ch) / 2);
    let (y, c) = d.split_at(w * h);
    for (oy, row) in out.chunks_exact_mut(W * 4).enumerate() {
        let (a, b) = (y0 + oy * ch / H, y0 + (oy * 2 + 1) * ch / (H * 2));
        for (ox, o) in row.chunks_exact_mut(4).enumerate() {
            let (l, r) = (x0 + ox * cw / W, x0 + (ox * 2 + 1) * cw / (W * 2));
            let lum = (y[a * w + l] as i32 + y[a * w + r] as i32 + y[b * w + l] as i32 + y[b * w + r] as i32 + 2) / 4;
            let k = a / 2 * w + l / 2 * 2;
            let (Some(u), Some(v)) = (c.get(k), c.get(k + 1)) else { return false };
            let (e, u, v) = (298 * (lum - 16) + 128, *u as i32 - 128, *v as i32 - 128);
            let f = |x: i32| (x >> 8).clamp(0, 255) as u8;
            o.copy_from_slice(&[f(e + 516 * u), f(e - 100 * u - 208 * v), f(e + 409 * v), 255]);
        }
    }
    true
}

/// Oda nasil biterse bitsin kamera birakilir.
pub struct Closing(pub Arc<Camera>);
impl Drop for Closing {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Deneme kareleri: gercek kamera hic acilmaz.
#[cfg(any(test, feature = "onizleme"))]
pub fn painted(k: usize, t: usize) -> Vec<u8> {
    let (r, g, b) = [(70, 120, 200), (200, 120, 70), (80, 160, 110), (150, 90, 170)][k % 4];
    (0..W * H).flat_map(|i| {
        let (x, y) = ((i % W) as f32 - W as f32 / 2.0 - (t as f32 / 9.0).sin() * 14.0, (i / W) as f32);
        let head = x * x + (y - 92.0).powi(2) < 46.0f32.powi(2);
        let body = (x / 92.0).powi(2) + ((y - 222.0) / 78.0).powi(2) < 1.0;
        if head { [150, 190, 230, 255] } else if body { [b, g, r, 255] } else { let s = (y / 3.0) as u8; [b / 3 + s, g / 3 + s, r / 3 + s, 255] }
    }).collect()
}

/// Denemede: kamera yerine cizilmis kare yollar.
#[cfg(any(test, feature = "onizleme"))]
pub fn act(c: &Arc<Camera>, k: usize) {
    let (me, turn) = (Arc::downgrade(c), c.turn());
    std::thread::spawn(move || {
        let (mut enc, mut n) = (None, 0);
        while let Some(c) = me.upgrade() {
            n += 1;
            if !c.shot(turn, &painted(k, n), &mut enc, n).unwrap_or(false) { return }
            drop(c);
            std::thread::sleep(Duration::from_millis(66));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_crops_and_keeps_colour() {
        // 4:3 kirmizi; kenarlari (kirpilacak ust ve alt serit) siyah.
        let (w, h) = (640usize, 480usize);
        let mut d: Vec<u8> = (0..w * h).map(|i| if (60..420).contains(&(i / w)) { 82 } else { 16 }).collect();
        d.extend((0..w * h / 4).flat_map(|_| [90, 240]));
        let mut out = vec![0; W * H * 4];
        assert!(shrink(&d, w, h, &mut out));
        for p in out.chunks(4) { assert!(p[2] > 240 && p[0] < 15 && p[1] < 15, "{p:?}"); }
        // Dar, genis, tek sayili ve eksik kareler cokertmez.
        for (w, h) in [(16usize, 16usize), (17, 33), (1920, 16), (33, 2000), (1280, 721)] {
            assert!(shrink(&vec![128; w * h + w * h.div_ceil(2)], w, h, &mut out));
            assert!(!shrink(&vec![128; w * h], w, h, &mut out));
        }
    }

    #[test]
    fn picks_a_light_format() {
        let all = [(1920, 1080, 30.0, true), (1280, 720, 30.0, true), (640, 480, 30.0, false), (640, 360, 30.0, false), (160, 120, 30.0, false), (640, 360, 5.0, false)];
        let pick = |v: &[(u32, u32, f32, bool)]| v.iter().copied().min_by(|a, b| cost(a.0, a.1, a.2, a.3).total_cmp(&cost(b.0, b.1, b.2, b.3))).unwrap();
        assert_eq!(pick(&all), all[3]);
        assert_eq!(pick(&[all[0], all[1], all[4]]), all[1]);
        assert_eq!(pick(&[all[2], all[4], all[5]]), all[2]);
    }

    /// Windows'un okuma yolu, kamera yerine dosyayla: bicim secimi, cevirme, kare hizi siniri.
    #[test]
    fn reader_path_works_without_a_camera() {
        let (w, h) = (640, 360);
        let mut e = Enc::new(1_500_000, 30.0, true).unwrap();
        let img: Vec<u8> = (0..w * h).flat_map(|_| [30, 60, 200, 255]).collect();
        let pics: Vec<(u64, bool, Arc<[u8]>)> = (0..60u64).filter_map(|i| {
            if i % 15 == 0 { e.keyframe(); }
            let d = e.encode(&img, w, h).unwrap();
            (!d.is_empty()).then(|| (i * 33_333, nal_kinds(&d).0, d.into()))
        }).collect();
        let dir = std::env::temp_dir().join(format!("cemodesk-kamera-{}", std::process::id()));
        let p = crate::rec::write(&dir, &pics, &[], 2_000_000, [w, h], false).unwrap();
        let mut n = 0;
        let r = unsafe { MFCreateSourceReaderFromURL(&windows::core::HSTRING::from(p.as_os_str()), &reader_attrs().unwrap()).unwrap() };
        let end = read(&r, FPS, &|| true, |b| {
            let q = &b[(H / 2 * W + W / 2) * 4..][..4];
            assert!(q[0].abs_diff(30) < 12 && q[1].abs_diff(60) < 12 && q[2].abs_diff(200) < 12, "{q:?}");
            n += 1;
            Ok(true)
        });
        drop(r);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(end.unwrap_err().to_string().contains("durdu"));
        println!("2 sn'de {n} kare");
        assert!((18..=34).contains(&n), "{n}");
    }

    fn wait(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() { assert!(t.elapsed().as_secs() < 8, "{what}"); std::thread::sleep(Duration::from_millis(10)); }
    }

    /// Kapali kameradan kare cikmaz; bozuk ya da dev goruntu cozucuyu durdurmaz; bakilmayan cozulmez.
    #[test]
    fn only_wanted_pictures_pass() {
        let got = Arc::new(Mutex::new(vec![]));
        let g = got.clone();
        let a = Camera::new(move |o| { if let Out::Frame(d, k, _) = o { guard(&g).push((d, k)); } true }, || ());
        let b = Camera::new(|_| true, || ());
        let (mut enc, turn) = (None, a.turn.load(SeqCst));
        assert!(!a.shot(turn, &painted(0, 0), &mut enc, 1).unwrap() && a.mine().is_none());
        a.set(true);
        let turn = a.turn.load(SeqCst);
        for t in 0..20 { assert!(a.shot(turn, &painted(0, t), &mut enc, t).unwrap()); std::thread::sleep(Duration::from_millis(20)); }
        a.set(false);
        assert!(!a.shot(turn, &painted(0, 9), &mut enc, 9).unwrap() && a.mine().is_none());
        a.set(true);
        assert!(!a.shot(turn, &painted(0, 9), &mut enc, 9).unwrap(), "kapatilmadan onceki kare gitti");
        // Eski acilisin hatasi yenisini kapatmaz, yazisi da gorunmez.
        assert!(!a.end(turn, Some(HELD)) && a.on() && guard(&BROKEN).is_none());
        assert!(a.end(a.turn(), Some(HELD)) && !a.on() && *guard(&BROKEN) == Some(HELD));
        a.set(true);
        assert!(guard(&BROKEN).is_none());
        let got = std::mem::take(&mut *guard(&got));
        assert!(got.len() > 5 && got[0].1 && got.iter().all(|f| f.0.len() <= MAX_CAM));
        // Tam kare gelmeden baslamaz.
        b.seen(3, got[1].0.clone());
        assert!(!guard(&b.ok).contains_key(&3));
        for f in &got { b.seen(3, f.0.clone()); std::thread::sleep(Duration::from_millis(5)); }
        wait("yuz gorundu", || b.face(3).is_some_and(|s| s.img.resolution() == [W, H]));
        b.seen(4, [&[0u8, 0, 0, 1, 0x67][..], &[0xff; 40], &[0, 0, 1, 0x65], &[0x55; 900]].concat());
        let (w, h) = (1280, 720);
        b.seen(5, Enc::new(2_000_000, 15.0, true).unwrap().encode(&vec![90; w * h * 4], w, h).unwrap());
        wait("bozuklar birakildi", || { let o = guard(&b.ok); !o.contains_key(&4) && !o.contains_key(&5) });
        assert!(b.face(4).is_none() && b.face(5).is_none());
        let n = b.face(3).unwrap().n;
        b.seen(3, got[0].0.clone());
        wait("cozucu calisiyor", || b.face(3).unwrap().n > n);
        b.keep(&[4]);
        assert!(b.face(3).is_none());
        *guard(&b.looked) = Instant::now() - Duration::from_secs(5);
        b.seen(3, got[0].0.clone());
        assert!(!guard(&b.ok).contains_key(&3), "bakilmayan cozuldu");
        b.close();
        b.set(true);
        assert!(!b.on() && b.over());
        assert!(got.iter().all(|f| fair(&f.0)) && sps(&got[0].0[got[0].0.windows(4).position(|w| w == [0, 0, 1, 0x67]).unwrap() + 4..]) == Some((W, 224)));
        for (w, h) in [(656, 480), (640, 496), (1920, 1088)] {
            let d = Enc::new(2_000_000, 15.0, true).unwrap().encode(&vec![90; w * h * 4], w, h).unwrap();
            assert!(!fair(&d), "{w}x{h}");
        }
        for bad in [&[][..], &[0, 0, 1], &[0, 0, 1, 7], &[0, 0, 1, 0x67, 66, 0, 30, 0, 0, 0, 0, 0, 0, 0], &[0, 0, 1, 15, 66, 0, 30, 0xff], &[9; 50]] { assert!(!fair(bad), "{bad:?}"); }
    }

    /// Kameralar yalnizca listelenir, acilmaz.
    #[test]
    fn devices_are_listed_without_opening() {
        println!("{} kamera", devices().unwrap().len());
    }
}
