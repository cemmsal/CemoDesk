//! Bilgisayar sesi: WASAPI loopback -> Opus -> (ag) -> tampon -> hoparlor. 48 kHz stereo, 20 ms.
use anyhow::{Result, anyhow};
use iroh::EndpointId;
use opusic_c::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use windows::Win32::{Media::Audio::*, System::Com::*};

const FRAME: usize = 960;
/// Bir ses paketinin en buyuk hali (sira no + Opus).
pub const MAX_PACKET: usize = 1000;
/// Sesi su an burada calinan kisiler: iki taraf birbirine bagliysa sesi ona geri gonderilmez.
static PLAYING: Mutex<Vec<EndpointId>> = Mutex::new(Vec::new());

pub fn playing(id: EndpointId) -> bool {
    PLAYING.lock().unwrap_or_else(|e| e.into_inner()).contains(&id)
}

fn open(loopback: bool) -> Result<(IAudioClient, String)> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 192_000, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
        let fl = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY | if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, fl, 1_000_000, 0, &f, None)?;
        Ok((c, id_of(&d)?))
    }
}

fn default_id() -> Result<String> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        id_of(&e.GetDefaultAudioEndpoint(eRender, eConsole)?)
    }
}

fn id_of(d: &IMMDevice) -> Result<String> {
    unsafe {
        let p = d.GetId()?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(s?)
    }
}

/// `on` acikken bilgisayar sesini paket paket `out`a verir; `out` false donerse ya da `stop` olursa biter.
/// Hoparlor degisirse ya da takilirsa yeniden acar.
pub fn capture(stop: &AtomicBool, on: impl Fn() -> bool, mut out: impl FnMut(Vec<u8>) -> bool) {
    crate::hw::com();
    let mut seq = 0u32;
    while !stop.load(SeqCst) {
        if on() && matches!(session(stop, &on, &mut seq, &mut out), Ok(true)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn session(stop: &AtomicBool, on: &impl Fn() -> bool, seq: &mut u32, out: &mut impl FnMut(Vec<u8>) -> bool) -> Result<bool> {
    let op = |e: ErrorCode| anyhow!("opus: {}", e.message());
    let mut enc = Encoder::new(Channels::Stereo, SampleRate::Hz48000, Application::Audio).map_err(op)?;
    enc.set_bitrate(Bitrate::Value(64_000)).map_err(op)?;
    let mut pcm: Vec<u16> = Vec::new();
    raw(stop, on, |d| {
        pcm.extend_from_slice(d);
        while pcm.len() >= FRAME * 2 {
            if pcm[..FRAME * 2].iter().any(|s| *s != 0) {
                let mut b = vec![0u8; MAX_PACKET];
                let n = enc.encode_to_slice(&pcm[..FRAME * 2], &mut b[4..]).map_err(op)?;
                b.truncate(n + 4);
                b[..4].copy_from_slice(&seq.to_le_bytes());
                if !out(b) {
                    return Ok(true);
                }
            }
            *seq = seq.wrapping_add(1);
            pcm.drain(..FRAME * 2);
        }
        Ok(false)
    })
}

/// Bilgisayar sesini oldugu gibi verir (kayit icin); hoparlor degisirse yeniden acar.
pub fn listen(stop: &AtomicBool, mut out: impl FnMut(&[u16])) {
    crate::hw::com();
    while !stop.load(SeqCst) {
        let _ = raw(stop, &|| true, |d| {
            out(d);
            Ok(false)
        });
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// `out` true donerse biter (Ok(true)); hoparlor degisince ya da durdurulunca Ok(false).
fn raw(stop: &AtomicBool, on: &impl Fn() -> bool, mut out: impl FnMut(&[u16]) -> Result<bool>) -> Result<bool> {
    let (c, id) = open(true)?;
    unsafe {
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut pcm: Vec<u16> = vec![];
        let mut check = Instant::now();
        while !stop.load(SeqCst) && on() {
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut fl) = (std::ptr::null_mut(), 0, 0);
                cap.GetBuffer(&mut p, &mut n, &mut fl, None, None)?;
                let len = n as usize * 2;
                // Windows'un tamponu hemen birakilir; sikistirma ve bekleme sesi kesmesin.
                pcm.clear();
                if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                    pcm.resize(len, 0);
                } else {
                    pcm.extend_from_slice(std::slice::from_raw_parts(p as *const u16, len));
                }
                cap.ReleaseBuffer(n)?;
                if out(&pcm)? {
                    return Ok(true);
                }
                if stop.load(SeqCst) || !on() {
                    break;
                }
            }
            if check.elapsed() > Duration::from_secs(2) {
                check = Instant::now();
                if default_id()? != id {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = c.Stop();
    }
    Ok(false)
}

/// Gelen paketleri siraya koyar; gec kalani atar, eksigi doldurur, birikeni kirpar.
#[derive(Default)]
pub struct Jitter {
    q: BTreeMap<u32, Vec<u8>>,
    next: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub enum Piece { Data(Vec<u8>), Lost, Wait }

impl Jitter {
    const START: usize = 3;
    const MAX: usize = 10;
    pub fn push(&mut self, seq: u32, data: Vec<u8>) {
        if let Some(n) = self.next {
            if seq < n && n - seq < 500 {
                return; // gec kaldi
            }
            if seq < n || seq - n > 500 {
                // Karsi taraf bastan basladi.
                self.q.clear();
                self.next = None;
            }
        }
        self.q.insert(seq, data);
        if self.q.len() > Self::MAX {
            while self.q.len() > Self::START {
                self.q.pop_first();
            }
            self.next = self.q.keys().next().copied();
        }
    }
    pub fn pop(&mut self) -> Piece {
        let Some(n) = self.next else {
            if self.q.len() < Self::START {
                return Piece::Wait;
            }
            self.next = self.q.keys().next().copied();
            return self.pop();
        };
        if let Some(d) = self.q.remove(&n) {
            self.next = Some(n.wrapping_add(1));
            return Piece::Data(d);
        }
        match self.q.keys().next() {
            // Kisa bosluk: kayip paket. Uzun bosluk: karsida sessizlik vardi.
            Some(k) if k - n <= 3 => {
                self.next = Some(n.wrapping_add(1));
                Piece::Lost
            }
            _ => {
                self.next = None;
                Piece::Wait
            }
        }
    }
}

struct Mark(EndpointId);
impl Mark {
    fn new(id: EndpointId) -> Self {
        PLAYING.lock().unwrap_or_else(|e| e.into_inner()).push(id);
        Self(id)
    }
}
impl Drop for Mark {
    fn drop(&mut self) {
        let mut p = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = p.iter().position(|x| *x == self.0) {
            p.swap_remove(i);
        }
    }
}

/// Tampondaki sesi calar; `stop` olana kadar surer.
pub fn play(stop: &AtomicBool, jit: &Arc<Mutex<Jitter>>, from: EndpointId, hear: &AtomicBool, tap: impl Fn(&[u16])) {
    crate::hw::com();
    while !stop.load(SeqCst) {
        let _ = play_once(stop, jit, from, hear, &tap);
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn play_once(stop: &AtomicBool, jit: &Mutex<Jitter>, from: EndpointId, hear: &AtomicBool, tap: &impl Fn(&[u16])) -> Result<()> {
    let op = |e: ErrorCode| anyhow!("opus: {}", e.message());
    let mut dec = Decoder::new(Channels::Stereo, SampleRate::Hz48000).map_err(op)?;
    let (c, id) = open(false)?;
    unsafe {
        let (size, ren): (u32, IAudioRenderClient) = (c.GetBufferSize()?, c.GetService()?);
        c.Start()?;
        let mut busy = None;
        let (mut check, mut heard) = (Instant::now(), Instant::now());
        while !stop.load(SeqCst) {
            if !hear.load(SeqCst) {
                *jit.lock().unwrap_or_else(|e| e.into_inner()) = Jitter::default();
                busy = None;
            }
            // Hoparlorde en fazla ~40 ms bekletilir.
            while c.GetCurrentPadding()? < 2 * FRAME as u32 && size as usize >= 3 * FRAME {
                let mut pcm = [0u16; FRAME * 2];
                let piece = jit.lock().unwrap_or_else(|e| e.into_inner()).pop();
                let r = match piece {
                    Piece::Wait => break,
                    Piece::Data(d) => dec.decode_to_slice(&d, &mut pcm, false),
                    Piece::Lost => dec.decode_to_slice(&[], &mut pcm, false),
                };
                if r.is_err() {
                    pcm = [0; FRAME * 2];
                }
                tap(&pcm);
                heard = Instant::now();
                busy.get_or_insert_with(|| Mark::new(from));
                let p = ren.GetBuffer(FRAME as u32)?;
                std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, FRAME * 4);
                ren.ReleaseBuffer(FRAME as u32, 0)?;
            }
            if heard.elapsed() > Duration::from_millis(500) {
                busy = None;
            }
            if check.elapsed() > Duration::from_secs(2) {
                check = Instant::now();
                if default_id()? != id {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = c.Stop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jitter_orders_fills_and_trims() {
        let mut j = Jitter::default();
        for s in [5, 7, 6] {
            assert_eq!(j.pop(), Piece::Wait);
            j.push(s, vec![s as u8]);
        }
        assert_eq!((j.pop(), j.pop(), j.pop()), (Piece::Data(vec![5]), Piece::Data(vec![6]), Piece::Data(vec![7])));
        j.push(9, vec![9]);
        assert_eq!((j.pop(), j.pop()), (Piece::Lost, Piece::Data(vec![9])));
        j.push(4, vec![4]);
        assert_eq!(j.pop(), Piece::Wait, "gec kalan calinmaz");
        for s in 100..140 {
            j.push(s, vec![1]);
        }
        assert!(j.q.len() <= Jitter::MAX, "gecikme birikmez");
        j.push(u32::MAX - 1, vec![]);
        j.push(0, vec![2]);
        while j.pop() != Piece::Wait {}
    }

    #[test]
    fn opus_roundtrip() {
        let mut e = Encoder::new(Channels::Stereo, SampleRate::Hz48000, Application::Audio).unwrap();
        e.set_bitrate(Bitrate::Value(64_000)).unwrap();
        let mut d = Decoder::new(Channels::Stereo, SampleRate::Hz48000).unwrap();
        let (mut n, mut peak, mut bytes) = (0usize, 0i32, 0);
        for _ in 0..50 {
            let pcm: Vec<u16> = (0..FRAME).flat_map(|_| {
                n += 1;
                let v = ((n as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 9000.0) as i16 as u16;
                [v, v]
            }).collect();
            let (mut b, mut o) = ([0u8; MAX_PACKET], [0u16; FRAME * 2]);
            let l = e.encode_to_slice(&pcm, &mut b).unwrap();
            bytes += l;
            assert_eq!(d.decode_to_slice(&b[..l], &mut o, false).unwrap(), FRAME);
            peak = o.iter().map(|x| (*x as i16 as i32).abs()).max().unwrap();
        }
        println!("1 sn ses: {bytes} bayt");
        assert!((7000..11000).contains(&peak), "{peak}");
        // Bozuk paket cokertmez.
        let _ = d.decode_to_slice(&[255; 40], &mut [0u16; FRAME * 2], false);
    }

    /// Gercek hoparlorden duyulmayacak kadar kisik (-54 dB) bir ton calar; yakalama onu paketlemeli.
    #[test]
    #[ignore]
    fn sound_devices_loopback() {
        let stop = Arc::new(AtomicBool::new(false));
        let got = Arc::new(Mutex::new(Vec::new()));
        let t = {
            let (stop, got) = (stop.clone(), got.clone());
            std::thread::spawn(move || capture(&stop, || true, |p| { got.lock().unwrap().push(p); true }))
        };
        crate::hw::com();
        let (c, _) = open(false).unwrap();
        unsafe {
            let (size, r): (u32, IAudioRenderClient) = (c.GetBufferSize().unwrap(), c.GetService().unwrap());
            c.Start().unwrap();
            let (t0, mut n) = (Instant::now(), 0usize);
            while t0.elapsed() < Duration::from_secs(2) {
                let free = size - c.GetCurrentPadding().unwrap();
                let p = std::slice::from_raw_parts_mut(r.GetBuffer(free).unwrap() as *mut i16, free as usize * 2);
                for s in p.chunks_mut(2) {
                    s.fill(((n as f32 * 0.05).sin() * 65.0) as i16);
                    n += 1;
                }
                r.ReleaseBuffer(free, 0).unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            c.Stop().unwrap();
        }
        stop.store(true, SeqCst);
        t.join().unwrap();
        let got = got.lock().unwrap();
        println!("2 sn'de {} paket, ortalama {} bayt", got.len(), got.iter().map(Vec::len).sum::<usize>() / got.len().max(1));
        assert!(got.len() > 60 && got.iter().all(|p| p.len() <= MAX_PACKET));
    }
}
