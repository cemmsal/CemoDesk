//! Sesli konusma: mikrofon -> Opus (tek kanal, 20 ms) -> oda sahibi -> digerleri. Herkes karistirmayi kendi yapar.
//! Mikrofon her odada kapali baslar; yalnizca kisinin kendisi acabilir. Konusma hicbir yere kaydedilmez.
use crate::audio::{self, Jitter, Piece};
use anyhow::{Result, anyhow};
use opusic_c::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard, Weak, atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering::SeqCst}},
    time::{Duration, Instant},
};

/// Bilgisayar sesi paketinden bu bitle ayrilir: [sira | MARK][konusan (yalnizca oda sahibinden gelende)][Opus].
pub const MARK: u32 = 1 << 31;
/// Bir konusma paketinin en buyuk hali, 24 kbit/sn'nin cok ustu.
pub const MAX: usize = 400;
pub const FRAME: usize = 960;
/// Aksi halde cok sayida sahte konusan bellek ve islemci yer.
const MAX_VOICES: usize = 12;

/// Secilen mikrofonun Windows kimligi; bos: Windows'un varsayilani.
pub static DEVICE: Mutex<String> = Mutex::new(String::new());
/// 0: acik mikrofon, digerleri bu tusa basinca konusur.
pub static KEY: AtomicU16 = AtomicU16::new(0);
/// Hoparlorden dinliyor: baskasi konusurken mikrofon ancak belirgin sesle acilir.
pub static SPEAKERS: AtomicBool = AtomicBool::new(false);
/// Arkadaslarin sesi, yuzde.
pub static VOLUME: AtomicU8 = AtomicU8::new(100);
/// Mikrofonun son duzeyi (0..1000) ve son hatasi.
pub static LEVEL: AtomicU32 = AtomicU32::new(0);
pub static BROKEN: AtomicBool = AtomicBool::new(false);
/// "Mikrofonu dene" acik: bu sirada hicbir ses odaya gitmez.
static TRYING: AtomicU32 = AtomicU32::new(0);
/// Su an calinan konusmanin duzeyi; yanki esigi icin.
static FAR: Mutex<(f32, Option<Instant>)> = Mutex::new((0.0, None));

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn op(e: ErrorCode) -> anyhow::Error {
    anyhow!("opus: {}", e.message())
}

/// Hoparlorden su an arkadaslarin sesi cikiyor mu?
pub fn audible() -> bool {
    guard(&FAR).1.is_some_and(|t| t.elapsed() < Duration::from_millis(400))
}

fn rms(pcm: &[i16]) -> f32 {
    (pcm.iter().map(|s| (*s as f32).powi(2)).sum::<f32>() / pcm.len().max(1) as f32).sqrt()
}

/// Sessizlikte paket gitmez. Kelimenin basi kesilmesin diye acilmadan onceki iki parca da yollanir.
struct Gate {
    floor: f32,
    until: Option<Instant>,
    before: VecDeque<Vec<i16>>,
}
impl Gate {
    fn new() -> Self {
        Self { floor: 60.0, until: None, before: VecDeque::new() }
    }
    /// Gonderilecek parcalar. `key`: tusla konusuyorsa tus basili mi.
    fn take(&mut self, pcm: Vec<i16>, key: Option<bool>, far: f32, now: Instant) -> Vec<Vec<i16>> {
        // Tusla konusurken sure payi yoktur: tus birakildigi an ses kesilir.
        if let Some(pressed) = key {
            self.until = None;
            self.before.clear();
            return if pressed { vec![pcm] } else { vec![] };
        }
        let v = rms(&pcm);
        // Ortam gurultusu: inerken hemen, cikarken yavas ogrenilir.
        self.floor = if v < self.floor { self.floor * 0.9 + v * 0.1 } else { (self.floor * 1.004 + 0.02).min(900.0) };
        if v > (self.floor * 3.0).max(140.0).max(far * 0.6) {
            self.until = Some(now + Duration::from_millis(450));
        }
        if self.until.is_some_and(|t| t > now) {
            let mut all: Vec<_> = self.before.drain(..).collect();
            all.push(pcm);
            return all;
        }
        self.until = None;
        self.before.push_back(pcm);
        if self.before.len() > 2 {
            self.before.pop_front();
        }
        vec![]
    }
}

struct Mic {
    enc: Encoder,
    gate: Gate,
    pcm: Vec<i16>,
    seq: u32,
    key: Option<bool>,
}
impl Mic {
    fn new(seq: u32) -> Result<Self> {
        let mut enc = Encoder::new(Channels::Mono, SampleRate::Hz48000, Application::Voip).map_err(op)?;
        enc.set_bitrate(Bitrate::Value(28_000)).map_err(op)?;
        Ok(Self { enc, gate: Gate::new(), pcm: vec![], seq, key: None })
    }
    /// `d`: 48 kHz tek kanal. Cikan paketler gonderilmeye hazirdir.
    fn feed(&mut self, d: &[u16], key: Option<bool>, far: f32) -> Result<Vec<Vec<u8>>> {
        // Tus basilmadan ya da konusma sekli degismeden onceki yarim parca gonderilmez.
        if std::mem::replace(&mut self.key, key) != key {
            self.pcm.clear();
            self.gate.before.clear();
            self.gate.until = None;
        }
        self.pcm.extend(d.iter().map(|s| *s as i16));
        let mut out = vec![];
        while self.pcm.len() >= FRAME {
            let one: Vec<i16> = self.pcm.drain(..FRAME).collect();
            let v = rms(&one);
            // Insan sesi 500-8000 arasidir; karekok olcer cubugu dogal hissettirir.
            LEVEL.store(((v / 8000.0).min(1.0).sqrt() * 1000.0) as u32, SeqCst);
            let send = self.gate.take(one, key, far, Instant::now());
            // Susulan sure de sayilir ki karsi taraf boslugu kayip sanmasin.
            let base = self.seq.wrapping_sub(send.len().saturating_sub(1) as u32);
            for (i, p) in send.iter().enumerate() {
                let raw: Vec<u16> = p.iter().map(|s| *s as u16).collect();
                let mut b = vec![0u8; MAX];
                let n = self.enc.encode_to_slice(&raw, &mut b[4..]).map_err(op)?;
                b.truncate(n + 4);
                b[..4].copy_from_slice(&((base.wrapping_add(i as u32) & !MARK) | MARK).to_le_bytes());
                out.push(b);
            }
            self.seq = self.seq.wrapping_add(1) & !MARK;
        }
        Ok(out)
    }
}

struct Source {
    jit: Jitter,
    dec: Decoder,
    last: Instant,
}

/// Bir odadaki sesli konusma.
pub struct Voice {
    mic: AtomicBool,
    /// Her acip kapatmada artar: kapatilmadan once alinmis ses, yeniden acilinca da gonderilmez.
    turn: AtomicU32,
    last: Mutex<Option<Instant>>,
    from: Mutex<HashMap<u8, Source>>,
    /// Yalnizca benim duymadiklarim.
    hush: Mutex<HashSet<u8>>,
    me: Weak<Voice>,
    started: (AtomicBool, AtomicBool),
    shut: AtomicBool,
    out: Box<dyn Fn(Vec<u8>) + Send + Sync>,
}

impl Voice {
    /// `out`: mikrofonumdan cikan paket; `mic` acikken baska bir is parcaciginda cagrilir.
    pub fn new(out: impl Fn(Vec<u8>) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new_cyclic(|me| Self { mic: false.into(), turn: 0.into(), last: Default::default(), from: Default::default(), hush: Default::default(), me: me.clone(), started: (false.into(), false.into()), shut: false.into(), out: Box::new(out) })
    }
    pub fn mic(&self) -> bool {
        self.mic.load(SeqCst)
    }
    /// Oda bitti: mikrofon ve hoparlor birakilir, yeniden acilamaz.
    pub fn close(&self) {
        self.shut.store(true, SeqCst);
        self.mic.store(false, SeqCst);
        self.turn.fetch_add(1, SeqCst);
    }
    fn on(&self) -> bool {
        !self.shut.load(SeqCst)
    }
    pub fn set_mic(&self, on: bool) {
        let on = on && self.on();
        if self.mic.swap(on, SeqCst) != on {
            self.turn.fetch_add(1, SeqCst);
        }
        if on && cfg!(not(test)) && !self.started.0.swap(true, SeqCst) {
            let me = self.me.clone();
            std::thread::spawn(move || speak(&me));
        }
    }
    /// Mikrofonum su an ses gonderiyor mu?
    pub fn live(&self) -> bool {
        self.mic() && guard(&self.last).is_some_and(|t| t.elapsed() < Duration::from_millis(250))
    }
    pub fn talking(&self, tag: u8) -> bool {
        guard(&self.from).get(&tag).is_some_and(|s| s.last.elapsed() < Duration::from_millis(250))
    }
    pub fn hushed(&self, tag: u8) -> bool {
        guard(&self.hush).contains(&tag)
    }
    pub fn hush(&self, tag: u8, on: bool) {
        let mut h = guard(&self.hush);
        if on { h.insert(tag); } else { h.remove(&tag); }
    }
    /// Odadan cikanin kaydi silinir.
    pub fn keep(&self, tags: &[u8]) {
        guard(&self.from).retain(|t, _| tags.contains(t));
    }
    /// Agdan gelen konusma. `d`: yalnizca Opus.
    pub fn heard(&self, tag: u8, seq: u32, d: &[u8]) {
        let mut all = guard(&self.from);
        if d.is_empty() || d.len() > MAX || !all.contains_key(&tag) && all.len() >= MAX_VOICES {
            return;
        }
        let s = match all.entry(tag) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Ok(dec) = Decoder::new(Channels::Mono, SampleRate::Hz48000) else { return };
                e.insert(Source { jit: Jitter::default(), dec, last: Instant::now() })
            }
        };
        s.last = Instant::now();
        s.jit.push(seq & !MARK, d.to_vec());
        drop(all);
        if cfg!(not(test)) && !self.started.1.swap(true, SeqCst) {
            let me = self.me.clone();
            std::thread::spawn(move || listen(&me));
        }
    }
    /// Siradaki 20 ms'nin karisimi. None: kimse konusmuyor.
    pub(crate) fn mix(&self, far: &mut f32) -> Option<[i16; FRAME]> {
        let (mut sum, mut any) = ([0i32; FRAME], false);
        let mut all = guard(&self.from);
        let hush = guard(&self.hush).clone();
        for (tag, s) in all.iter_mut() {
            let mut pcm = [0u16; FRAME];
            let r = match s.jit.pop() {
                Piece::Wait => continue,
                Piece::Data(d) => s.dec.decode_to_slice(&d, &mut pcm, false),
                Piece::Lost => s.dec.decode_to_slice(&[], &mut pcm, false),
            };
            // Susturulan da cozulur: geri acilinca ses ciziktirmesin.
            if matches!(r, Ok(FRAME)) && !hush.contains(tag) {
                any = true;
                sum.iter_mut().zip(pcm).for_each(|(a, b)| *a += b as i16 as i32);
            }
        }
        drop(all);
        let k = audio::gain(VOLUME.load(SeqCst));
        let out = sum.map(|s| (s as f32 * k).clamp(-32768.0, 32767.0) as i16);
        *far = if any { rms(&out).max(*far * 0.9) } else { *far * 0.9 };
        any.then_some(out)
    }
}

fn speak(me: &Weak<Voice>) {
    crate::hw::com();
    // Saatten baslar: cikip hemen giren kisinin paketleri "gec kaldi" diye atilmaz.
    let mut seq = (std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() / 20) as u32 & !MARK;
    while let Some(v) = me.upgrade().filter(|v| v.on()) {
        let turn = v.turn.load(SeqCst);
        if v.mic() && TRYING.load(SeqCst) == 0 {
            let on = || v.mic() && v.on() && v.turn.load(SeqCst) == turn && TRYING.load(SeqCst) == 0;
            let r = Mic::new(seq).and_then(|mut m| {
                let r = audio::microphone(&on, |d| {
                    BROKEN.store(false, SeqCst); // ses geliyor: eski uyari kalmasin
                    let key = match KEY.load(SeqCst) { 0 => None, k => Some(crate::sys::pressed(k)) };
                    let far = if SPEAKERS.load(SeqCst) && audible() { guard(&FAR).0 } else { 0.0 };
                    for p in m.feed(d, key, far)? {
                        if !on() {
                            return Ok(());
                        }
                        *guard(&v.last) = Some(Instant::now());
                        (v.out)(p);
                    }
                    Ok(())
                });
                seq = m.seq;
                r
            });
            BROKEN.store(r.is_err(), SeqCst);
            LEVEL.store(0, SeqCst);
            if r.is_err() {
                std::thread::sleep(Duration::from_millis(300)); // cihaz takili degilken bosuna yorulmasin
            }
        }
        drop(v);
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn listen(me: &Weak<Voice>) {
    crate::hw::com();
    while let Some(v) = me.upgrade().filter(|v| v.on()) {
        let mut far = 0.0;
        let r = audio::render(&|| v.on(), |out| {
            let Some(pcm) = v.mix(&mut far) else { return false };
            *guard(&FAR) = (far, Some(Instant::now()));
            out.chunks_exact_mut(2).zip(pcm).for_each(|(o, s)| o.fill(s as u16));
            true
        });
        drop(v);
        std::thread::sleep(Duration::from_millis(if r.is_err() { 360 } else { 60 }));
    }
}

/// Ayarlar'daki "Mikrofonu dene": yalnizca duzeyi olcer, hicbir yere gondermez.
pub struct Probe(Arc<AtomicBool>);
impl Probe {
    pub fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        TRYING.fetch_add(1, SeqCst);
        std::thread::spawn(move || {
            crate::hw::com();
            let mut m = Mic::new(0);
            // Mikrofon cikarilip takilirsa ya da baskasi secilirse deneme surer.
            while !s.load(SeqCst) {
                let r = audio::microphone(&|| !s.load(SeqCst), |d| {
                    BROKEN.store(false, SeqCst);
                    if let Ok(m) = &mut m { m.feed(d, Some(false), 0.0)?; }
                    Ok(())
                });
                BROKEN.store(r.is_err(), SeqCst);
                LEVEL.store(0, SeqCst);
                if r.is_err() {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        });
        Self(stop)
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
        TRYING.fetch_sub(1, SeqCst);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tone(len: usize, amp: f32, hz: f32) -> Vec<u16> {
        (0..len).map(|i| ((i as f32 * hz * std::f32::consts::TAU / 48000.0).sin() * amp) as i16 as u16).collect()
    }

    #[test]
    fn quiet_room_sends_nothing_and_words_start_whole() {
        let mut m = Mic::new(0).unwrap();
        assert!(m.feed(&tone(FRAME * 50, 40.0, 200.0), None, 0.0).unwrap().is_empty(), "sessizlik gonderildi");
        let out = m.feed(&tone(FRAME * 10, 6000.0, 200.0), None, 0.0).unwrap();
        let seq: Vec<u32> = out.iter().map(|p| u32::from_le_bytes(p[..4].try_into().unwrap()) & !MARK).collect();
        assert_eq!(seq, (48..60).collect::<Vec<_>>(), "basi kesildi ya da sira bozuk");
        assert!(out.iter().all(|p| p.len() <= MAX && p[3] & 0x80 != 0));
        // Tusla konusma: basili degilken bagirsa da gitmez.
        let mut m = Mic::new(0).unwrap();
        assert!(m.feed(&tone(FRAME * 10, 20000.0, 200.0), Some(false), 0.0).unwrap().is_empty());
        assert_eq!(m.feed(&tone(FRAME * 10, 20.0, 200.0), Some(true), 0.0).unwrap().len(), 10);
        // Tus birakilinca ses o an kesilir; yarim kalan parca sonraki basista da gitmez.
        assert!(m.feed(&tone(FRAME / 2, 9000.0, 200.0), Some(true), 0.0).unwrap().is_empty());
        assert!(m.feed(&tone(FRAME, 20000.0, 200.0), Some(false), 0.0).unwrap().is_empty());
        assert!(m.pcm.is_empty());
        assert!(m.feed(&tone(FRAME / 2, 9000.0, 200.0), Some(true), 0.0).unwrap().is_empty());
        // Hoparlorden gelen arkadas sesi geri gonderilmez, ustune konusulunca gider.
        let mut m = Mic::new(0).unwrap();
        assert!(m.feed(&tone(FRAME * 10, 2000.0, 200.0), None, 4000.0).unwrap().is_empty());
        assert!(!m.feed(&tone(FRAME * 10, 9000.0, 200.0), None, 4000.0).unwrap().is_empty());
    }

    #[test]
    fn mixes_people_and_hushes_one() {
        let v = Voice::new(|_| {});
        let turn = std::cell::Cell::new(0);
        let say = |tag: u8, amp: f32| {
            turn.set(turn.get() + 10_000);
            let mut m = Mic::new(turn.get()).unwrap();
            for p in m.feed(&tone(FRAME * 8, amp, 300.0), Some(true), 0.0).unwrap() {
                v.heard(tag, u32::from_le_bytes(p[..4].try_into().unwrap()), &p[4..]);
            }
        };
        let level = || { let mut far = 0.0; (0..8).filter_map(|_| v.mix(&mut far)).map(|p| rms(&p)).fold(0.0, f32::max) };
        say(1, 4000.0);
        assert!(v.talking(1) && !v.talking(2));
        let one = level();
        say(1, 4000.0);
        say(2, 4000.0);
        let two = level();
        assert!(one > 1500.0 && two > one * 1.3, "{one} {two}");
        v.hush(1, true);
        v.hush(2, true);
        say(1, 4000.0);
        say(2, 4000.0);
        assert_eq!(level(), 0.0, "susturulan duyuldu");
        // Cok sayida sahte konusan ve bozuk paket zarar vermez.
        for t in 0..=255 { v.heard(t, 7, &[0xff; 50]); }
        assert!(guard(&v.from).len() <= MAX_VOICES);
        v.heard(1, 9, &[0; MAX + 1]);
        level();
        v.keep(&[1]);
        assert_eq!(guard(&v.from).len(), 1);
    }
}
