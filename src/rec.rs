//! "Son 1 dakikayi kaydet": sikistirilmis goruntu ve ses yalnizca bellekte doner, eskisi silinir.
//! Diske ancak dugmeye ya da Ctrl+Alt+R'ye basilinca yazilir (Videolar\CemoDesk, MP4).
//! Kendi ekranim: ekran kartinin video birimiyle ayrica yakalanir. Arkadasin ekrani: gelen yayin
//! oldugu gibi saklanir ve yalnizca o izin verdiyse (bkz. net.rs ToViewer::Record).
use crate::{capture, codec, hw};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Media::MediaFoundation::*, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}},
    core::{GUID, HSTRING},
};

/// Saklanan sure, mikrosaniye.
const KEEP: u64 = 60_000_000;
/// Tam kare hic gelmese de bundan uzun birikmez.
const LIMIT: u64 = 75_000_000;
/// Bozuk ya da asiri yogun akista bellek sinirsiz buyumesin.
const MAX_BYTES: usize = 400 << 20;
/// Sesin baslangici bundan az kayiyorsa bitisik sayilir (Windows paketleri duzensiz verir).
const JOIN: u64 = 80_000;

/// Kare basina kayit masrafi: minicik karelerle bellek doldurulamasin.
const EXTRA: usize = 64;

struct Pic { at: u64, key: bool, data: Arc<[u8]> }

#[derive(Default)]
struct Ring {
    on: bool,
    /// Kimin goruntusu: baska bir oturumun geciken karesi ya da sesi karismaz.
    owner: usize,
    /// Arkadasin goruntusu: durdurulunca yazilmakta olan dosya da iptal olur.
    guest: bool,
    /// Her baslatma ve durdurmada artar.
    turn: u64,
    paused: bool,
    no_key: bool,
    header: Vec<u8>,
    size: [usize; 2],
    hd: bool,
    pics: VecDeque<Pic>,
    /// 48 kHz, stereo, 16 bit.
    pcm: VecDeque<(u64, Arc<[u8]>)>,
    next: u64,
    bytes: usize,
    began: Option<Instant>,
    saving: bool,
    saved: Option<(PathBuf, Instant)>,
    error: Option<String>,
}

impl Ring {
    fn wipe(&mut self) {
        self.pics.clear();
        self.pcm.clear();
        self.header.clear();
        (self.bytes, self.next) = (0, 0);
    }
    fn picture(&mut self, at: u64, size: [usize; 2], data: &[u8]) {
        if size != self.size {
            // Bir videoda tek cozunurluk olur.
            self.wipe();
            self.size = size;
        }
        let (head, idr, any) = header(data);
        let key = idr && head.is_some();
        if (idr || any) && !key {
            // Ayar bilgisi degisti ama baslangic noktasi degil: eskisiyle uyumsuz, yeni tam kare beklenir.
            return self.wipe();
        }
        if let (true, Some(h)) = (key, head) && h != self.header {
            // Dosyada tek ayar bilgisi olur; kodlayici yeniden acildiysa eskisiyle karismaz.
            self.wipe();
            self.header = h;
        }
        if data.is_empty() || self.pics.is_empty() && !key {
            return;
        }
        let at = self.pics.back().map_or(at, |p| at.max(p.at + 1000));
        self.bytes += data.len() + EXTRA;
        self.pics.push_back(Pic { at, key, data: data.into() });
        // Tam kareyle baslayan ilk parca, ancak sonrakinden itibaren de 1 dakika doluyorsa atilir.
        while let Some(n) = self.pics.iter().skip(1).position(|p| p.key).map(|n| n + 1) {
            if self.pics[n].at + KEEP > at && self.bytes < MAX_BYTES {
                break;
            }
            self.bytes -= self.pics.drain(..n).map(|p| p.data.len() + EXTRA).sum::<usize>();
        }
        if self.bytes > MAX_BYTES || self.pics.front().is_some_and(|p| p.at + LIMIT < at) {
            self.wipe(); // tek parca siniri asti
        }
        let from = self.pics.front().map_or(at, |p| p.at);
        while self.pcm.front().is_some_and(|(t, d)| t + micros(d.len()) < from) {
            self.pcm.pop_front();
        }
    }
    fn sound(&mut self, end: u64, pcm: &[u16]) {
        if pcm.len() < 2 {
            return;
        }
        let len = micros(pcm.len() * 2);
        let start = end.saturating_sub(len);
        let at = if start.abs_diff(self.next) < JOIN { self.next } else { start.max(self.next) };
        self.next = at + len;
        self.pcm.push_back((at, pcm.iter().flat_map(|s| s.to_le_bytes()).collect()));
        while self.pcm.len() > 20_000 || self.pcm.front().is_some_and(|(t, _)| t + KEEP + 20_000_000 < at) {
            self.pcm.pop_front();
        }
    }
    fn seconds(&self) -> u32 {
        match (self.pics.front(), self.pics.back()) {
            // Ekran durduysa yeni kare gelmez ama sure ilerler.
            (Some(a), Some(b)) => (self.began.map_or(0, |t| t.elapsed().as_micros() as u64).max(b.at + 1) - a.at).div_ceil(1_000_000).min(60) as u32,
            _ => 0,
        }
    }
}

fn micros(bytes: usize) -> u64 {
    bytes as u64 / 4 * 1_000_000 / 48_000
}

pub struct Look { pub on: bool, pub seconds: u32, pub saving: bool, pub saved: Option<(PathBuf, Instant)>, pub error: Option<String>, pub paused: bool, pub no_key: bool }

#[derive(Default, Clone)]
pub struct Reel { ring: Arc<Mutex<Ring>>, stop: Arc<Mutex<Option<Arc<AtomicBool>>>> }

impl Reel {
    fn ring(&self) -> std::sync::MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn on(&self) -> bool {
        self.ring().on
    }
    pub fn look(&self) -> Look {
        let r = self.ring();
        Look { on: r.on, seconds: r.seconds(), saving: r.saving, saved: r.saved.clone(), error: r.error.clone(), paused: r.paused, no_key: r.no_key }
    }
    /// Biriktirmeye baslar; goruntuyu ve sesi `owner` verir. `guest`: arkadasin goruntusu.
    pub fn listen(&self, owner: usize, guest: bool) {
        let mut r = self.ring();
        r.wipe();
        r.turn += 1;
        (r.on, r.began, r.error, r.owner, r.guest) = (true, Some(Instant::now()), None, owner, guest);
        if guest {
            (r.saving, r.saved) = (false, None);
        }
    }
    /// Birikenler hemen silinir.
    pub fn stop(&self) {
        if let Some(s) = self.stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
            s.store(true, SeqCst);
        }
        let mut r = self.ring();
        r.wipe();
        r.turn += 1;
        r.on = false;
        if r.guest {
            r.saving = false; // yazan is parcacigi dosyayi siler, duruma dokunmaz
        }
    }
    /// Kayit izni vermemis birinin ekrani acikken kendi kaydim da durur: goruntusu ve sesi videoya girmesin.
    pub fn pause(&self, on: bool) {
        let mut r = self.ring();
        if r.paused != on {
            r.paused = on;
            r.wipe();
        }
    }
    pub fn picture(&self, owner: usize, size: [usize; 2], data: &[u8]) {
        let mut r = self.ring();
        if let (true, Some(t)) = (r.on && !r.paused && r.owner == owner, r.began) {
            r.picture(t.elapsed().as_micros() as u64, size, data);
        }
    }
    pub fn sound(&self, owner: usize, pcm: &[u16]) {
        let mut r = self.ring();
        if let (true, Some(t)) = (r.on && !r.paused && r.owner == owner, r.began) {
            r.sound(t.elapsed().as_micros() as u64, pcm);
        }
    }

    /// Birikeni arka planda dosyaya yazar. `done(oldu mu)` is parcaciginda cagrilir.
    pub fn save(&self, dir: PathBuf, done: impl FnOnce(bool) + Send + 'static) {
        let (pics, pcm, size, hd, end, turn, guest) = {
            let mut r = self.ring();
            if r.saving || !r.on {
                return;
            }
            if r.seconds() == 0 {
                r.error = Some("Henüz kaydedilecek görüntü yok, birkaç saniye bekle.".into());
                drop(r);
                return done(false);
            }
            (r.saving, r.error) = (true, None);
            let pics: Vec<_> = r.pics.iter().map(|p| (p.at, p.key, p.data.clone())).collect();
            (pics, r.pcm.iter().cloned().collect::<Vec<_>>(), r.size, r.hd, r.began.map_or(0, |t| t.elapsed().as_micros() as u64), r.turn, r.guest)
        };
        let me = self.clone();
        std::thread::spawn(move || {
            let part = write(&dir, &pics, &pcm, end, size, hd);
            let mut r = me.ring();
            if guest && r.turn != turn {
                // Yazarken izin kalkti ya da baglanti bitti: dosya hic ortaya cikmaz.
                drop(r);
                if let Ok(p) = part {
                    erase(&p);
                }
                return done(false);
            }
            let res = part.and_then(|p| publish(&dir, &p));
            let ok = res.is_ok();
            r.saving = false;
            match res {
                Ok(p) => r.saved = Some((p, Instant::now())),
                Err(e) => r.error = Some(format!("Video kaydedilemedi: {e:#}")),
            }
            drop(r);
            done(ok);
        });
    }

    /// Kendi ekranim. `key`: Ctrl+Alt+R'ye basildi.
    pub fn start(&self, screen: u64, key: impl Fn() + Send + 'static) {
        self.stop();
        static OWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let own = OWN.fetch_add(1, SeqCst);
        self.listen(own, false);
        let stop = Arc::new(AtomicBool::new(false));
        *self.stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
        let (me, s) = (self.clone(), stop.clone());
        std::thread::spawn(move || {
            while !s.load(SeqCst) {
                let r = film(&me, own, screen, &s);
                if let (Err(e), false) = (&r, s.load(SeqCst)) {
                    // Kilit, cozunurluk degisimi ya da surucu yenilenmesi: yeniden denenir.
                    me.ring().error = Some(format!("Ekran şu an alınamıyor: {e:#}"));
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        let (me, s) = (self.clone(), stop.clone());
        std::thread::spawn(move || crate::audio::listen(&s, |pcm| me.sound(own, pcm)));
        let keys = self.clone();
        std::thread::spawn(move || unsafe {
            let (mut ok, mut m) = (false, MSG::default());
            while !stop.load(SeqCst) {
                if !ok {
                    // Ekran degisince eski is parcacigi kisayolu birkac ms sonra birakir; baska program da birakabilir.
                    ok = RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x52).is_ok();
                    let mut r = keys.ring();
                    r.no_key = !ok && r.began.is_some_and(|t| t.elapsed() > Duration::from_secs(2));
                }
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_HOTKEY {
                        key();
                    }
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            let _ = UnregisterHotKey(None, 1);
        });
    }
}

/// Bir ekrani yakalayip sikistirir; ekran degisirse hata verip yeniden acilir.
fn film(me: &Reel, own: usize, screen: u64, stop: &AtomicBool) -> Result<()> {
    let mons = capture::monitors();
    let mon = *mons.iter().find(|m| m.id == screen).or(mons.first()).ok_or_else(|| anyhow!("ekran yok"))?;
    let mut c = capture::Capturer::new(mon, (2560, 1600))?;
    let (mut enc, mut fps) = {
        // 1080p60 icin yaklasik 24 Mbit/sn.
        let bps = ((c.w * c.h) as f64 * 60.0 * 0.193).clamp(10e6, 40e6) as u32;
        match codec::AnyEnc::open(&c, bps, 60.0) {
            Ok(e) => (e, 60.0f32),
            Err(_) => {
                // Eski ekran karti: islemci, oyunu yormayacak boyda.
                c = capture::Capturer::new(mon, (1280, 800))?;
                (codec::AnyEnc::Soft(codec::Enc::new(8_000_000, 30.0, true)?), 30.0)
            }
        }
    };
    let hd = enc.hd();
    let (mut last, mut keyed, mut paused) = (Instant::now(), None::<Instant>, false);
    while !stop.load(SeqCst) {
        let t = Instant::now();
        if me.ring().paused {
            paused = true;
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        if paused {
            return Ok(()); // kodlayicida ve kartta kalan eski goruntu atilsin, bastan acilir
        }
        let new = c.grab(30)?;
        // Duran ekranda da saniyede iki kare: videonun suresi ve sonu dogru kalsin.
        if c.has() && (new || last.elapsed() > Duration::from_millis(500)) {
            last = Instant::now();
            if keyed.is_none_or(|k| k.elapsed() > Duration::from_secs(2)) {
                keyed = Some(last);
                enc.keyframe();
            }
            let mut d = Some(match enc.encode_shot(&mut c) {
                Ok(d) => d,
                Err(e) if enc.is_hw() && fps > 30.0 => {
                    fps = 30.0; // bir kez daha dene, sonra yeniden ac
                    eprintln!("kayit: {e:#}");
                    continue;
                }
                Err(e) => return Err(e),
            });
            while let Some(x) = d {
                {
                    let mut r = me.ring();
                    if r.owner != own {
                        return Ok(());
                    }
                    (r.hd, r.error) = (hd, r.error.take().filter(|e| !e.starts_with("Ekran şu an")));
                }
                me.picture(own, [c.w, c.h], &x);
                d = enc.more();
            }
        }
        std::thread::sleep(Duration::from_secs_f32(1.0 / fps).saturating_sub(t.elapsed()));
    }
    Ok(())
}

/// Videolar klasorunde CemoDesk.
pub fn root() -> PathBuf {
    crate::guide::known(&windows::Win32::UI::Shell::FOLDERID_Videos).join("CemoDesk")
}

/// (ayar parcalari: SPS ve PPS, ikisi de varsa; tam kare mi; herhangi bir ayar parcasi var mi). Ilk goruntu diliminde durur.
pub(crate) fn header(d: &[u8]) -> (Option<Vec<u8>>, bool, bool) {
    let mut at = d.windows(3).enumerate().filter(|(_, w)| *w == [0, 0, 1]).map(|(i, _)| i).peekable();
    let (mut out, mut seen) = (vec![], (false, false));
    while let Some(i) = at.next() {
        let Some(k) = d.get(i + 3).map(|b| b & 31) else { break };
        if (1..=5).contains(&k) {
            return (Some(out).filter(|_| seen == (true, true)), k == 5, seen.0 || seen.1);
        }
        if k == 7 || k == 8 {
            seen = (seen.0 | (k == 7), seen.1 | (k == 8));
            let nal = &d[i..at.peek().copied().unwrap_or(d.len())];
            out.push(0);
            // Dort baytlik baslangicin ilk sifiri onceki parcaya ait gorunur.
            out.extend_from_slice(nal.strip_suffix(&[0]).unwrap_or(nal));
        }
    }
    (None, false, seen.0 || seen.1)
}

fn kind(major: &GUID, sub: &GUID, n: &[(&GUID, u32)]) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        for (k, v) in n {
            t.SetUINT32(*k, *v)?;
        }
        Ok(t)
    }
}

fn sample(d: &[u8], at: u64, len: u64, key: bool) -> Result<IMFSample> {
    unsafe {
        let b = MFCreateMemoryBuffer(d.len() as u32)?;
        let mut p = std::ptr::null_mut();
        b.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len());
        b.Unlock()?;
        b.SetCurrentLength(d.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&b)?;
        s.SetSampleTime(at as i64 * 10)?;
        s.SetSampleDuration(len as i64 * 10)?;
        if key {
            s.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
        }
        Ok(s)
    }
}

type Shot = (u64, bool, Arc<[u8]>);

/// Goruntu yeniden sikistirilmaz, oldugu gibi yazilir. Ses AAC olur. Yarim dosyanin yolunu verir.
pub(crate) fn write(dir: &Path, pics: &[Shot], pcm: &[(u64, Arc<[u8]>)], end: u64, size: [usize; 2], hd: bool) -> Result<PathBuf> {
    if !hw::mf() {
        bail!("Media Foundation açılmadı");
    }
    std::fs::create_dir_all(dir).context("klasör açılamadı")?;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let part = dir.join(format!("kayit-{}-{}.yarim.mp4", std::process::id(), N.fetch_add(1, SeqCst)));
    let r = mux(&part, pics, pcm, end, size, hd);
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r.map(|_| part)
}

/// Virus tarayicisi dosyayi kisa sure tutabilir.
fn erase(p: &Path) {
    for _ in 0..20 {
        if std::fs::remove_file(p).is_ok() || !p.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Acilista: program yazarken kapandiysa kalan yarim dosyalarimiz.
pub fn tidy() {
    std::thread::spawn(|| for f in std::fs::read_dir(root()).into_iter().flatten().flatten() {
        let n = f.file_name().to_string_lossy().into_owned();
        if let Some(m) = n.strip_prefix("kayit-").and_then(|m| m.strip_suffix(".yarim.mp4")) && m.chars().all(|c| c.is_ascii_digit() || c == '-') {
            let _ = std::fs::remove_file(f.path());
        }
    });
}

/// Biten dosyaya tarihli adini verir; ayni dakikadaki kayitlar birbirinin ustune yazmaz.
fn publish(dir: &Path, part: &Path) -> Result<PathBuf> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let name = crate::history::stamp().replace(':', ".");
    let path = (1..).map(|n| dir.join(if n == 1 { format!("{name}.mp4") } else { format!("{name} ({n}).mp4") })).find(|p| !p.exists()).ok_or_else(|| anyhow!("ad yok"))?;
    if let Err(e) = std::fs::rename(part, &path) {
        let _ = std::fs::remove_file(part);
        return Err(e.into());
    }
    Ok(path)
}

fn mux(path: &Path, pics: &[Shot], pcm: &[(u64, Arc<[u8]>)], end: u64, size: [usize; 2], hd: bool) -> Result<()> {
    let (Some(first), Some(last)) = (pics.first(), pics.last()) else { bail!("görüntü yok") };
    // Ekran durduysa son goruntu, ses surdukce ekranda kalir.
    let (from, to) = (first.0, end.max(last.0 + 33_000).min(first.0 + LIMIT + 5_000_000));
    if to <= last.0 {
        bail!("süre");
    }
    unsafe {
        let mut at = None;
        MFCreateAttributes(&mut at, 2)?;
        let at = at.ok_or_else(|| anyhow!("ayar"))?;
        at.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        at.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let w = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &at).context("dosya açılamadı")?;
        let v = kind(&MFMediaType_Video, &MFVideoFormat_H264, &[
            (&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32),
            (&MF_MT_AVG_BITRATE, (pics.iter().map(|p| p.2.len() as u64).sum::<u64>() * 8_000_000 / (to - from).max(1)) as u32),
            (&MF_MT_YUV_MATRIX, if hd { MFVideoTransferMatrix_BT709.0 } else { MFVideoTransferMatrix_BT601.0 } as u32),
        ])?;
        v.SetUINT64(&MF_MT_FRAME_SIZE, (size[0] as u64) << 32 | size[1] as u64)?;
        v.SetUINT64(&MF_MT_FRAME_RATE, 60 << 32 | 1)?;
        v.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        v.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &header(&first.2).0.ok_or_else(|| anyhow!("ayar bilgisi yok"))?)?;
        let vs = w.AddStream(&v).context("görüntü")?;
        w.SetInputMediaType(vs, &v, None).context("görüntü türü")?;
        let sound = track(pcm, from, to);
        let mut au = None;
        if let Some(s) = &sound {
            let n = [(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16), (&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000), (&MF_MT_AUDIO_NUM_CHANNELS, 2)];
            let o = kind(&MFMediaType_Audio, &MFAudioFormat_AAC, &n)?;
            o.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
            let i = kind(&MFMediaType_Audio, &MFAudioFormat_PCM, &n)?;
            i.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            i.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000)?;
            i.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            let a = w.AddStream(&o).context("ses")?;
            w.SetInputMediaType(a, &i, None).context("ses türü")?;
            // 100 ms'lik parcalar.
            au = Some((a, s.chunks(19_200).enumerate().peekable()));
        }
        w.BeginWriting()?;
        for (n, p) in pics.iter().enumerate() {
            let t = p.0 - from;
            let len = pics.get(n + 1).map_or(to, |q| q.0) - p.0;
            w.WriteSample(vs, &sample(&p.2, t, len, p.1)?)?;
            // Ses goruntuyle birlikte ilerler, dosyada yan yana durur.
            if let Some((a, it)) = &mut au {
                while let Some((k, d)) = it.next_if(|(k, _)| *k as u64 * 100_000 <= t + len) {
                    w.WriteSample(*a, &sample(d, k as u64 * 100_000, micros(d.len()), true)?)?;
                }
            }
        }
        w.Finalize().context("dosya tamamlanamadı")?;
    }
    Ok(())
}

/// Parcalari zaman cizgisine dizer; ses calmayan yerler sessizlik olur. Hic ses yoksa None.
fn track(pcm: &[(u64, Arc<[u8]>)], from: u64, to: u64) -> Option<Vec<u8>> {
    if pcm.is_empty() {
        return None;
    }
    let spot = |t: u64| (t * 48 / 1000) as usize * 4;
    let mut out = vec![0u8; spot(to - from)];
    let mut any = false;
    for (at, d) in pcm {
        let (skip, put) = if *at < from { (spot(from - at), 0) } else { (0, spot(at - from)) };
        if skip < d.len() && put < out.len() {
            let n = (d.len() - skip).min(out.len() - put);
            out[put..put + n].copy_from_slice(&d[skip..skip + n]);
            any = true;
        }
    }
    any.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (sure sn, [goruntu, ses] ornek sayisi, en, boy, ilk karenin rengi)
    fn read_back(p: &Path) -> (f64, [usize; 2], [u32; 2]) {
        unsafe {
            assert!(hw::mf());
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(p.as_os_str()), None).unwrap();
            let (mut n, mut end, mut size) = ([0; 2], 0i64, [0; 2]);
            for s in 0..2u32 {
                let Ok(t) = r.GetNativeMediaType(s, 0) else { continue };
                let video = t.GetMajorType().unwrap() == MFMediaType_Video;
                if video {
                    let v = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap();
                    size = [(v >> 32) as u32, v as u32];
                }
                loop {
                    let (mut fl, mut at, mut sm) = (0, 0, None);
                    r.ReadSample(s, 0, None, Some(&mut fl), Some(&mut at), Some(&mut sm)).unwrap();
                    if let Some(x) = sm {
                        n[!video as usize] += 1;
                        end = end.max(at + x.GetSampleDuration().unwrap_or(0));
                    }
                    if fl & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { break }
                }
            }
            (end as f64 / 1e7, n, size)
        }
    }

    /// 75 sn'lik akistan son 1 dakika kalir, dosya acilir, goruntu ve ses tamdir.
    #[test]
    fn last_minute_becomes_a_file() {
        let (w, h) = (320, 180);
        let mut e = codec::Enc::new(1_000_000, 10.0, true).unwrap();
        let r = Reel::default();
        r.picture(7, [w, h], &[1, 2, 3]);
        assert!(r.ring().pics.is_empty(), "kapaliyken birikti");
        r.listen(7, false);
        for i in 0..750u64 {
            if i % 20 == 0 { e.keyframe() }
            let img: Vec<u8> = (0..w * h).flat_map(|p| [(p % w) as u8, (i * 3) as u8, (p / w) as u8, 255]).collect();
            let d = e.encode(&img, w, h).unwrap();
            let mut g = r.ring();
            g.picture(i * 100_000, [w, h], &d);
            // 20.-40. saniyeler arasi hic ses calmiyor.
            if !(200..400).contains(&i) { g.sound(i * 100_000 + 100_000, &[(i * 40) as u16; 9600]) }
        }
        {
            let g = r.ring();
            let long = g.pics.back().unwrap().at - g.pics.front().unwrap().at;
            assert!((KEEP..KEEP + 2_100_000).contains(&long), "{long}");
            assert!(g.pics[0].key && g.bytes == g.pics.iter().map(|p| p.data.len() + EXTRA).sum::<usize>());
        }
        let dir = std::env::temp_dir().join(format!("cemodesk-kayit-{}", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..2 {
            let tx = tx.clone();
            r.save(dir.clone(), move |ok| tx.send(ok).unwrap());
            assert!(rx.recv_timeout(Duration::from_secs(20)).unwrap(), "{:?}", r.look().error);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "ikinci kayit birincinin ustune yazdi ya da yarim dosya kaldi");
        let (sec, n, size) = read_back(&r.look().saved.unwrap().0);
        println!("dosya: {sec:.1} sn, {n:?} ornek, {size:?}");
        assert!((59.5..63.0).contains(&sec) && n[0] >= 600 && n[1] > 2000 && size == [w as u32, h as u32]);
        // Baska oturumun karesi girmez; izinsiz birini izlerken durur ve biriken silinir.
        let n = r.ring().pics.len();
        r.picture(8, [w, h], &[0; 9]);
        r.sound(8, &[1; 960]);
        assert!(r.ring().pics.len() == n);
        r.pause(true);
        r.sound(7, &[1; 960]);
        assert!(r.look().seconds == 0 && r.ring().pcm.is_empty() && r.look().paused);
        r.pause(false);
        // Tam kare gelmeyen akis sinirsiz birikmez.
        let key = { e.keyframe(); e.encode(&vec![9; w * h * 4], w, h).unwrap() };
        let small = [0, 0, 0, 1, 0x41, 9];
        r.ring().picture(0, [w, h], &key);
        for i in 1..90_000u64 { r.ring().picture(i * 10_000, [w, h], &small) }
        assert!(r.ring().pics.len() < 7600);
        // Arkadasin goruntusu: yazarken izin kalkarsa dosya ortaya cikmaz.
        r.listen(9, true);
        for i in 0..60 { r.ring().picture(i * 33_000, [w, h], if i == 0 { &key } else { &small }) }
        let had = std::fs::read_dir(&dir).unwrap().count();
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let hold = r.ring();
            drop(hold);
            r.save(dir.clone(), move |ok| tx.send(ok).unwrap());
            r.stop();
        }
        assert!(!rx.recv_timeout(Duration::from_secs(20)).unwrap());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), had, "izin kalkinca dosya kaldi");
        r.listen(7, false);
        r.ring().picture(0, [w, h], &key);
        // Cozunurluk degisince eski goruntu karismaz; kapatinca bellek bosalir.
        r.picture(7, [w + 2, h], &[0]);
        assert!(r.ring().pics.is_empty());
        r.stop();
        assert!(!r.on() && r.ring().pcm.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Gercek ekran: her ekrandan 6 sn. Dosya hemen silinir.
    #[test]
    #[ignore]
    fn own_screens_are_recorded() {
        crate::dpi_aware();
        let dir = std::env::temp_dir().join(format!("cemodesk-ekran-{}", std::process::id()));
        for (n, m) in capture::monitors().iter().enumerate() {
            let r = Reel::default();
            r.start(m.id, || ());
            std::thread::sleep(Duration::from_secs(9));
            let (tx, rx) = std::sync::mpsc::channel();
            let t = Instant::now();
            r.save(dir.clone(), move |ok| tx.send(ok).unwrap());
            assert!(rx.recv_timeout(Duration::from_secs(20)).unwrap(), "{:?}", r.look().error);
            let took = t.elapsed();
            let f = r.look().saved.unwrap().0;
            let mb = std::fs::metadata(&f).unwrap().len() as f64 / 1e6;
            let (sec, k, size) = read_back(&f);
            r.stop();
            println!("ekran {}: {sec:.1} sn, {size:?}, {:.0} kare/sn, {} ses parcasi, {mb:.1} MB ({:.0} Mbit/sn), {:.1} sn'de yazildi, renk 709: {}", n + 1, k[0] as f64 / sec, k[1], mb * 8.0 / sec, took.as_secs_f64(), r.ring().hd);
            assert!(sec > 4.0 && k[0] > 5);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
