//! Bilgisayar sesi: WASAPI loopback -> Opus -> (ag) -> tampon -> hoparlor. 48 kHz stereo, 20 ms.
use anyhow::{Result, anyhow};
use iroh::EndpointId;
use opusic_c::*;
use std::{
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::PROPERTYKEY, Media::Audio::*, System::{Com::{StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0}, *}, Variant::VT_BLOB}},
    core::{GUID, Interface, PCWSTR, Ref, implement},
};

pub use crate::jitter::*;
/// Duydugum sesin duzeyi, yuzde. Kayda etkisi yoktur.
pub static VOLUME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(100);

/// Sesin cikacagi cihazin Windows kimligi; bos: Windows'un varsayilani.
pub static OUT: Mutex<String> = Mutex::new(String::new());
fn out() -> String {
    OUT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Calmaya calisirken: 0 sorun yok, 1 secilen cihaz takili degil, 2 cihaz acilamadi.
pub static OUT_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
const GONE: &str = "secilen cihaz takili degil";

/// Ayarlardan gelen secim. Degisince onceki cihazin uyarilari silinir.
pub fn choose(id: &str) {
    let mut o = OUT.lock().unwrap_or_else(|e| e.into_inner());
    if *o != id {
        *o = id.into();
        OUT_STATE.store(0, SeqCst);
        TRY_FAILED.store(false, SeqCst);
    }
}

/// Sonucu yazar; bu arada baska cihaz secildiyse eskisinin sonucu sayilmaz.
fn told(want: &str, tell: impl FnOnce()) {
    let o = OUT.lock().unwrap_or_else(|e| e.into_inner());
    if *o == want {
        tell();
    }
}

/// Calmaya baslayamadi. Calarken kesilirse yazilmaz: yeniden acilirken anlasilir.
fn failed(want: &str, e: &anyhow::Error) {
    told(want, || OUT_STATE.store(if e.to_string() == GONE { 1 } else { 2 }, SeqCst));
}

/// Birinin bilgisayarinin sesi en son ne zaman calindi? Hoparlorde bekleyen parca da sayilsin diye.
static PLAYED: Mutex<Option<Instant>> = Mutex::new(None);
fn played_lately() -> bool {
    PLAYED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < Duration::from_millis(500))
}

/// Sesi su an burada calinan kisiler: iki taraf birbirine bagliysa sesi ona geri gonderilmez.
static PLAYING: Mutex<Vec<EndpointId>> = Mutex::new(Vec::new());

pub fn playing(id: EndpointId) -> bool {
    PLAYING.lock().unwrap_or_else(|e| e.into_inner()).contains(&id)
}

/// 48 kHz 16 bit.
fn format(ch: u16) -> WAVEFORMATEX {
    WAVEFORMATEX { wFormatTag: 1, nChannels: ch, nSamplesPerSec: 48000, nAvgBytesPerSec: 96_000 * ch as u32, nBlockAlign: 2 * ch, wBitsPerSample: 16, cbSize: 0 }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(std::sync::mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// Bilgisayarin sesi, CemoDesk'inki haric (Windows 10 2004 ve sonrasi).
fn others() -> Result<IAudioClient> {
    unsafe {
        let mut p = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: std::process::id(), ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE } },
        };
        let blob = BLOB { cbSize: size_of_val(&p) as u32, pBlobData: &mut p as *mut _ as *mut u8 };
        let inner = PROPVARIANT_0_0 { vt: VT_BLOB, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: PROPVARIANT_0_0_0 { blob } };
        // Birakilirken yigindaki adresi bosaltmaya calismasin.
        let v = std::mem::ManuallyDrop::new(PROPVARIANT { Anonymous: PROPVARIANT_0 { Anonymous: std::mem::ManuallyDrop::new(inner) } });
        let (tx, rx) = std::sync::mpsc::channel();
        let done: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*v), &done)?;
        rx.recv_timeout(Duration::from_secs(3))?;
        let (mut hr, mut got) = (windows::core::HRESULT(0), None);
        op.GetActivateResult(&mut hr, &mut got)?;
        hr.ok()?;
        let c: IAudioClient = got.ok_or_else(|| anyhow!("ses acilamadi"))?.cast()?;
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &format(2), None)?;
        Ok(c)
    }
}

/// Son deger: CemoDesk'in kendi sesi haric mi? Degilse arkadaslarin konusmasi da yakalanir.
/// `want`: calarken secilen cihaz; yakalarken hep Windows'un varsayilani.
fn open(loopback: bool, want: &str) -> Result<(IAudioClient, String, bool)> {
    unsafe {
        if loopback {
            if let Ok(c) = others() {
                return Ok((c, default_id()?, true));
            }
        }
        let d = pick(if loopback { "" } else { want }, eRender, eConsole)?;
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = format(2);
        let fl = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY | if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, fl, 1_000_000, 0, &f, None)?;
        Ok((c, id_of(&d)?, false))
    }
}

fn default_id() -> Result<String> {
    id_of(&pick("", eRender, eConsole)?)
}

/// Secilen cihaz; secim yoksa Windows'un varsayilani. Secilen takili degilse baskasina gecilmez:
/// kulaklik cikinca konusma hoparlorden duyulmasin, odayi dizustunun mikrofonu dinlemesin.
fn pick(want: &str, kind: EDataFlow, role: ERole) -> Result<IMMDevice> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        if !want.is_empty() {
            let wide: Vec<u16> = want.encode_utf16().chain([0]).collect();
            // Kimlik mikrofona aitse hoparlor diye acilmaz.
            let d = match e.GetDevice(PCWSTR(wide.as_ptr())) {
                // Bulunamadi ya da gecersiz kimlik; baska hata "cikarildi" demek degildir.
                Err(e) if matches!(e.code().0 as u32, 0x8007_0490 | 0x8007_0057) => return Err(anyhow!(GONE)),
                d => d?,
            };
            anyhow::ensure!(d.GetState()? == DEVICE_STATE_ACTIVE && d.cast::<IMMEndpoint>()?.GetDataFlow()? == kind, GONE);
            return Ok(d);
        }
        Ok(e.GetDefaultAudioEndpoint(kind, role)?)
    }
}

/// Calarken: secim ya da Windows'un varsayilani degisti mi, secilen cihaz cikti mi?
struct Same { want: String, id: String, at: Instant }
impl Same {
    fn chosen(&self) -> bool {
        out() == self.want
    }

    fn ok(&mut self) -> Result<bool> {
        if !self.chosen() {
            return Ok(false);
        }
        if self.at.elapsed() > Duration::from_secs(2) {
            self.at = Instant::now();
            return Ok(id_of(&pick(&self.want, eRender, eConsole)?)? == self.id);
        }
        Ok(true)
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

/// (kimlik, ad)
pub type Device = (String, String);

/// Takili ses cihazlari.
#[derive(Clone, Default)]
pub struct Devices {
    pub mics: Vec<Device>,
    pub outs: Vec<Device>,
    /// Liste okundu; bos ya da eksikse gercekten oyledir.
    pub mics_ready: bool,
    pub outs_ready: bool,
}
/// Birinin okunamamasi digerini etkilemez.
pub fn devices() -> Devices {
    let (m, o) = (list(eCapture), list(eRender));
    let all = |l: &Result<(Vec<Device>, bool)>| l.as_ref().is_ok_and(|l| l.1);
    Devices { mics_ready: all(&m), outs_ready: all(&o), mics: m.unwrap_or_default().0, outs: o.unwrap_or_default().0 }
}

/// Ikinci deger: hepsi okunabildi.
fn list(kind: EDataFlow) -> Result<(Vec<Device>, bool)> {
    /// PKEY_Device_FriendlyName
    const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let all = e.EnumAudioEndpoints(kind, DEVICE_STATE_ACTIVE)?;
        let n = all.GetCount()?;
        let l: Vec<Device> = (0..n).filter_map(|i| {
            let d = all.Item(i).ok()?;
            let name = d.OpenPropertyStore(STGM_READ).and_then(|p| p.GetValue(&NAME)).map_or("Adı okunamayan cihaz".into(), |n| n.to_string());
            Some((id_of(&d).ok()?, name))
        }).collect();
        let whole = l.len() == n as usize;
        Ok((l, whole))
    }
}

/// `want`: secili mikrofon; bos: Windows'un varsayilani.
fn open_mic(want: &str) -> Result<(IAudioClient, String)> {
    unsafe {
        let d = pick(want, eCapture, eCommunications)?;
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        // Ses surucusunun varsa kendi yanki ve gurultu onlemesi calissin.
        if let Ok(c) = c.cast::<IAudioClient2>() {
            let _ = c.SetClientProperties(&AudioClientProperties { cbSize: size_of::<AudioClientProperties>() as u32, eCategory: AudioCategory_Communications, ..Default::default() });
        }
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &format(1), None)?;
        Ok((c, id_of(&d)?))
    }
}

/// `on` surdukce mikrofonu tek kanal verir. Secim ya da Windows'un varsayilani degisirse yeniden acar.
pub fn microphone(on: &impl Fn() -> bool, mut out: impl FnMut(&[u16]) -> Result<()>) -> Result<()> {
    let want = || crate::voice::DEVICE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    while on() {
        let was = want();
        let (c, id) = open_mic(&was)?;
        let check = std::cell::Cell::new(Instant::now());
        pump(&c, 1, &|| {
            if check.get().elapsed() > Duration::from_secs(2) {
                check.set(Instant::now());
                if pick(&was, eCapture, eCommunications).and_then(|d| id_of(&d)).ok().as_ref() != Some(&id) {
                    return false;
                }
            }
            on() && want() == was
        }, |d| out(d).map(|_| false))?;
    }
    Ok(())
}

/// Secilen hoparlorden su an cikan her sey, CemoDesk'inki dahil, tek kanal. Yalnizca yankiyi silmek icindir.
/// Secim ya da Windows'un varsayilani degisince biter.
pub fn speaker(on: &impl Fn() -> bool, mut out: impl FnMut(&[u16])) -> Result<()> {
    let want = self::out();
    let d = pick(&want, eRender, eConsole)?;
    let same = std::cell::RefCell::new(Same { want, id: id_of(&d)?, at: Instant::now() });
    unsafe {
        let fl = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, fl | AUDCLNT_STREAMFLAGS_LOOPBACK, 1_000_000, 0, &format(1), None)?;
        // Hicbir program ses calmiyorken Windows bu yoldan hic veri vermez ve zamanlama kayar: sessizlik calinir.
        let still: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        still.Initialize(AUDCLNT_SHAREMODE_SHARED, fl, 1_000_000, 0, &format(1), None)?;
        let (ren, size) = (still.GetService::<IAudioRenderClient>()?, still.GetBufferSize()?);
        let fill = || -> Result<()> {
            let n = size - still.GetCurrentPadding()?;
            if n > 0 {
                ren.GetBuffer(n)?;
                ren.ReleaseBuffer(n, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            }
            Ok(())
        };
        fill()?;
        still.Start()?;
        let r = pump(&c, 1, &|| on() && fill().is_ok() && same.borrow_mut().ok().unwrap_or(false), |d| {
            out(d);
            Ok(false)
        });
        let _ = still.Stop();
        r.map(|_| ())
    }
}

/// Karisimi hoparlore verir. `fill` false donerse o an sessizdir.
pub fn render(on: &impl Fn() -> bool, fill: impl FnMut(&mut [u16]) -> bool) -> Result<()> {
    let (want, began) = (out(), std::cell::Cell::new(false));
    let r = render_to(&want, on, || {
        began.set(true);
        told(&want, || OUT_STATE.store(0, SeqCst));
    }, fill);
    if let (Err(e), false) = (&r, began.get()) {
        failed(&want, e);
    }
    r
}

fn render_to(want: &str, on: &impl Fn() -> bool, began: impl FnOnce(), mut fill: impl FnMut(&mut [u16]) -> bool) -> Result<()> {
    let (c, id, _) = open(false, want)?;
    let mut same = Same { want: want.into(), id, at: Instant::now() };
    unsafe {
        let ren: IAudioRenderClient = c.GetService()?;
        c.Start()?;
        began();
        while on() {
            // Secim her parcadan once sorulur: eski cihaza yeni ses yazilmaz.
            while same.chosen() && c.GetCurrentPadding()? < 2 * FRAME as u32 {
                let mut pcm = [0u16; FRAME * 2];
                if !fill(&mut pcm) {
                    break;
                }
                let p = ren.GetBuffer(FRAME as u32)?;
                std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, FRAME * 4);
                ren.ReleaseBuffer(FRAME as u32, 0)?;
            }
            if !same.ok()? {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = c.Stop();
    }
    Ok(())
}

/// "Sesi dene": secilen cihazdan kisa, yumusak uc nota. Ust uste basilinca birikmez.
pub fn try_out() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    static TURN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    #[cfg(feature = "onizleme")]
    if std::env::var("CEMOTEX_SESSIZ").is_ok() {
        return;
    }
    TURN.fetch_add(1, SeqCst);
    if BUSY.swap(true, SeqCst) {
        return; // calan, yeni istegi gorup bastan baslar
    }
    std::thread::spawn(|| {
        crate::hw::com();
        loop {
            let turn = TURN.load(SeqCst);
            // Sure ilk nota yazilinca baslar: kablosuz kulakligin acilmasi uzun surebilir.
            let (want, began, mut i) = (out(), std::cell::Cell::new(None::<Instant>), 0usize);
            told(&want, || TRY_FAILED.store(false, SeqCst));
            let open = std::cell::Cell::new(None::<Instant>);
            let r = render_to(&want, &|| {
                let t = open.get().unwrap_or_else(Instant::now);
                open.set(Some(t));
                // Cihaz acildi ama hic ses almiyorsa bes saniyede birakilir.
                TURN.load(SeqCst) == turn && began.get().map_or(t.elapsed() < Duration::from_secs(5), |b| b.elapsed() < Duration::from_millis(1100))
            }, || (), |o| {
                began.set(began.get().or(Some(Instant::now())));
                o.chunks_exact_mut(2).for_each(|o| { o.fill(note(i) as u16); i += 1; });
                true
            });
            if TURN.load(SeqCst) == turn {
                told(&want, || TRY_FAILED.store(r.is_err() || began.get().is_none(), SeqCst));
                BUSY.store(false, SeqCst);
                if TURN.load(SeqCst) == turn || BUSY.swap(true, SeqCst) {
                    return;
                }
            }
        }
    });
}
pub static TRY_FAILED: AtomicBool = AtomicBool::new(false);

fn note(i: usize) -> i16 {
    let (n, t) = (i / 12000, (i % 12000) as f32 / 48000.0);
    let Some(hz) = [392.0, 523.25, 659.25].get(n) else { return 0 };
    ((t * hz * std::f32::consts::TAU).sin() * (t * 200.0).min(1.0) * (-t * 9.0).exp() * 7000.0) as i16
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
/// Kendi sesimiz ayrilamiyorsa arkadaslar konusurken ya da birinin bilgisayari dinlenirken sessizlik verilir:
/// birinin sesi digerinin yayinina ya da kayda girmez.
fn raw(stop: &AtomicBool, on: &impl Fn() -> bool, mut out: impl FnMut(&[u16]) -> Result<bool>) -> Result<bool> {
    let (c, id, alone) = open(true, "")?;
    let check = std::cell::Cell::new(Instant::now());
    pump(&c, 2, &|| {
        if check.get().elapsed() > Duration::from_secs(2) {
            check.set(Instant::now());
            if default_id().ok().as_ref() != Some(&id) {
                return false;
            }
        }
        !stop.load(SeqCst) && on()
    }, |d| if alone || !crate::voice::audible() && !played_lately() { out(d) } else { out(&vec![0; d.len()]) })
}

fn pump(c: &IAudioClient, ch: usize, on: &impl Fn() -> bool, mut out: impl FnMut(&[u16]) -> Result<bool>) -> Result<bool> {
    unsafe {
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut pcm: Vec<u16> = vec![];
        'all: while on() {
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut fl) = (std::ptr::null_mut(), 0, 0);
                cap.GetBuffer(&mut p, &mut n, &mut fl, None, None)?;
                let len = n as usize * ch;
                // Windows'un tamponu hemen birakilir; sikistirma ve bekleme sesi kesmesin.
                pcm.clear();
                if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                    pcm.resize(len, 0);
                } else {
                    pcm.extend_from_slice(std::slice::from_raw_parts(p as *const u16, len));
                }
                cap.ReleaseBuffer(n)?;
                // Kapatildiktan sonra elde kalan parca da islenmez. `on` bir kez "bitti" derse yeniden sorulmaz.
                if !on() {
                    break 'all;
                }
                if out(&pcm)? {
                    return Ok(true);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = c.Stop();
    }
    Ok(false)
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
        let (want, began) = (out(), std::cell::Cell::new(false));
        if let (Err(e), false) = (play_once(stop, jit, from, hear, &tap, &want, &began), began.get()) {
            failed(&want, &e);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn play_once(stop: &AtomicBool, jit: &Mutex<Jitter>, from: EndpointId, hear: &AtomicBool, tap: &impl Fn(&[u16]), want: &str, began: &std::cell::Cell<bool>) -> Result<()> {
    let op = |e: ErrorCode| anyhow!("opus: {}", e.message());
    let mut dec = Decoder::new(Channels::Stereo, SampleRate::Hz48000).map_err(op)?;
    let (c, id, _) = open(false, want)?;
    let mut same = Same { want: want.into(), id, at: Instant::now() };
    unsafe {
        let (size, ren): (u32, IAudioRenderClient) = (c.GetBufferSize()?, c.GetService()?);
        c.Start()?;
        began.set(true);
        told(want, || OUT_STATE.store(0, SeqCst));
        let mut busy = None;
        let mut level = gain(VOLUME.load(SeqCst));
        let mut heard = Instant::now();
        while !stop.load(SeqCst) {
            if !hear.load(SeqCst) {
                *jit.lock().unwrap_or_else(|e| e.into_inner()) = Jitter::default();
                busy = None;
            }
            // Hoparlorde en fazla ~40 ms bekletilir.
            while same.chosen() && c.GetCurrentPadding()? < 2 * FRAME as u32 && size as usize >= 3 * FRAME {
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
                let to = gain(VOLUME.load(SeqCst));
                fade(&mut pcm, level, to);
                level = to;
                heard = Instant::now();
                busy.get_or_insert_with(|| Mark::new(from));
                *PLAYED.lock().unwrap_or_else(|e| e.into_inner()) = Some(heard);
                let p = ren.GetBuffer(FRAME as u32)?;
                std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, FRAME * 4);
                ren.ReleaseBuffer(FRAME as u32, 0)?;
            }
            if heard.elapsed() > Duration::from_millis(500) {
                busy = None;
            }
            if !same.ok()? {
                break;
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
    /// Yayina CemoDesk'in kendi sesi karismaz, mikrofonlar listelenir. 19 kHz'lik cok kisik ses calinir, duyulmaz.
    #[test]
    #[ignore]
    fn own_sound_is_left_out() {
        crate::hw::com();
        let l = devices();
        println!("  {} mikrofon, {} cikis", l.mics.len(), l.outs.len());
        // Acilabiliyor mu: kayit baslatilmaz.
        println!("  mikrofon acilisi: {:?}", open_mic("").map(|_| "tamam"));
        let stop = AtomicBool::new(false);
        let power = |c: IAudioClient| {
            let (t, mut n, mut re, mut im) = (Instant::now(), 0usize, 0f64, 0f64);
            pump(&c, 2, &|| t.elapsed() < Duration::from_secs(2), |d| {
                for s in d.iter().step_by(2) {
                    let (a, v) = (n as f64 * 19000.0 * std::f64::consts::TAU / 48000.0, *s as i16 as f64);
                    (re, im, n) = (re + v * a.cos(), im + v * a.sin(), n + 1);
                }
                Ok(false)
            }).unwrap();
            println!("  {n} ornek");
            (re * re + im * im).sqrt() / n.max(1) as f64
        };
        std::thread::scope(|s| {
            s.spawn(|| {
                crate::hw::com();
                let mut i = 0usize;
                render(&|| !stop.load(SeqCst), |out| {
                    out.chunks_exact_mut(2).for_each(|o| { o.fill(((i as f32 * 19000.0 * std::f32::consts::TAU / 48000.0).sin() * 120.0) as i16 as u16); i = (i + 1) % 48000; });
                    true
                }).unwrap();
            });
            std::thread::sleep(Duration::from_millis(400));
            let without = others().map(power);
            let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap() };
            let c: IAudioClient = unsafe { e.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap() };
            unsafe { c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &format(2), None).unwrap() };
            let with = power(c);
            stop.store(true, SeqCst);
            println!("  kendi sesimiz: eski yolda {with:.2}, yeni yolda {without:?}");
            assert!(with > 1.0, "deneme sesi yakalanmadi, test bir sey gostermiyor");
            assert!(without.unwrap() < with / 20.0);
        });
    }

    /// Yankiyi silmek icin hoparlorden cikan ses surekli okunur: hicbir sey calmasa da saniyede 48000 ornek gelir.
    #[test]
    #[ignore]
    fn speaker_is_heard_without_gaps() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        let (on, n) = (AtomicBool::new(true), AtomicUsize::new(0));
        std::thread::scope(|s| {
            s.spawn(|| { crate::hw::com(); super::speaker(&|| on.load(SeqCst), |d: &[u16]| { n.fetch_add(d.len(), SeqCst); }).unwrap() });
            std::thread::sleep(Duration::from_millis(1500));
            let (a, t) = (n.load(SeqCst), Instant::now());
            std::thread::sleep(Duration::from_secs(4));
            let r = (n.load(SeqCst) - a) as f32 / t.elapsed().as_secs_f32();
            on.store(false, SeqCst);
            println!("saniyede {r:.0} ornek");
            assert!((47000.0..49000.0).contains(&r));
        });
    }

    /// Ses secilen cihazdan cikar, calarken degisince digerine gecer, cihaz yoksa hicbir yerden cikmaz. Duyulmaz (19 kHz, cok kisik).
    #[test]
    #[ignore]
    fn sound_goes_to_the_chosen_device() {
        crate::hw::com();
        let l = devices().outs;
        println!("  {} cikis", l.len());
        let power = |id: &str| {
            let c: IAudioClient = unsafe { pick(id, eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap() };
            unsafe { c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &format(2), None).unwrap() };
            let (t, mut n, mut re, mut im) = (Instant::now(), 0usize, 0f64, 0f64);
            pump(&c, 2, &|| t.elapsed() < Duration::from_millis(900), |d| {
                for s in d.iter().step_by(2) {
                    let (a, v) = (n as f64 * 19000.0 * std::f64::consts::TAU / 48000.0, *s as i16 as f64);
                    (re, im, n) = (re + v * a.cos(), im + v * a.sin(), n + 1);
                }
                Ok(false)
            }).unwrap();
            (re * re + im * im).sqrt() / n.max(1) as f64
        };
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                crate::hw::com();
                let mut i = 0usize;
                while !stop.load(SeqCst) {
                    let _ = render(&|| !stop.load(SeqCst), |o| {
                        o.chunks_exact_mut(2).for_each(|o| { o.fill(((i as f32 * 19000.0 * std::f32::consts::TAU / 48000.0).sin() * 120.0) as i16 as u16); i = (i + 1) % 48000; });
                        true
                    });
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            let mut bad = vec![];
            for want in l.iter().map(|d| d.0.clone()).chain(["{yok}".into(), devices().mics.first().map_or("{yok2}".into(), |m| m.0.clone())]) {
                choose(&want);
                std::thread::sleep(Duration::from_millis(500));
                let at = l.iter().position(|d| d.0 == want);
                let told = OUT_STATE.load(SeqCst);
                if told != u8::from(at.is_none()) {
                    bad.push(format!("durum {told}: {want}"));
                }
                let heard: Vec<f64> = l.iter().map(|d| power(&d.0)).collect();
                println!("  {heard:.2?}");
                for (i, p) in heard.iter().enumerate() {
                    // 1'den kucugu baska programlarin sesi olabilir; bizimki en az 50.
                    if (Some(i) == at) != (*p > 10.0) {
                        bad.push(format!("{} {p:.2}", l[i].1));
                    }
                }
            }
            choose("");
            stop.store(true, SeqCst);
            assert!(bad.is_empty(), "{bad:?}");
        });
    }

    #[test]
    fn test_tone_is_gentle_and_ends() {
        let t: Vec<i16> = (0..52800).map(note).collect();
        assert!(t.iter().all(|s| s.unsigned_abs() <= 7000) && t[36000..].iter().all(|s| *s == 0) && t[..36000].iter().any(|s| *s > 3000));
        assert!(t.windows(2).all(|w| (w[0] as i32 - w[1] as i32).abs() < 900), "ses citirdar");
    }

    #[test]
    fn volume_is_smooth_and_silent_at_zero() {
        let loud = vec![20000i16 as u16; FRAME * 2];
        let (mut a, mut b, mut c) = (loud.clone(), loud.clone(), loud.clone());
        fade(&mut a, 1.0, 1.0);
        fade(&mut b, gain(0), gain(0));
        fade(&mut c, gain(100), gain(0));
        assert!(a == loud && b.iter().all(|s| *s == 0) && gain(50) == 0.25);
        let c: Vec<i32> = c.iter().step_by(2).map(|s| *s as i16 as i32).collect();
        assert!(c[0] == 20000 && c[FRAME - 1] < 50 && c.windows(2).all(|w| (w[0] - w[1]).abs() < 40), "ses atladi");
        let mut low = vec![-20000i16 as u16; 4];
        fade(&mut low, 0.5, 0.5);
        assert_eq!(low[0] as i16, -10000);
    }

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
        let (c, ..) = open(false, "").unwrap();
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
