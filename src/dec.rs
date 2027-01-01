//! H.264 acma: once Windows'un cok cekirdekli cozucusu, olmazsa OpenH264.
//! Goruntu NV12 tutulur; ekran rengine yalnizca gosterilecek kare cevrilir.
use crate::{capture::{MAX_H, MAX_W}, hw};
use anyhow::{Result, anyhow, bail};
use eframe::egui::{Color32, ColorImage};
use openh264::{decoder::Decoder, formats::YUVSource};
use std::{mem::ManuallyDrop, sync::{Arc, Mutex, atomic::{AtomicU8, AtomicUsize, Ordering::SeqCst}}, time::{Duration, Instant}};
use windows::{
    Win32::{Foundation::HMODULE, Graphics::{Direct3D::*, Direct3D11::*, Dxgi::IDXGIDevice}, Media::MediaFoundation::*, System::Com::*},
    core::Interface,
};

/// Testte: cozucu hangi adimda (takilmayi bulmak icin).
#[cfg(test)]
pub static STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Testte: bu oturumun cozucusu takilmis gibi davranir.
#[cfg(test)]
pub static FREEZE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
fn step(_n: usize) {
    #[cfg(test)]
    STEP.store(_n, std::sync::atomic::Ordering::SeqCst);
}

#[derive(Default)]
struct Pic { w: usize, h: usize, y: Vec<u8>, c: Vec<u8> }

impl Pic {
    fn size(&mut self, w: usize, h: usize) -> Result<()> {
        if w < 2 || h < 2 || w > MAX_W || h > MAX_H || w % 2 + h % 2 != 0 {
            bail!("beklenmeyen goruntu boyutu");
        }
        (self.w, self.h) = (w, h);
        self.y.resize(w * h, 0);
        self.c.resize(w * h / 2, 0);
        Ok(())
    }

    /// `out`: tam w * h piksel.
    fn pixels(&self, out: &mut [Color32]) {
        let (w, h) = (self.w, self.h);
        // Kamera gibi kucuk goruntude is parcacigi acmak, isin kendisinden pahali.
        if w * h <= 640 * 480 {
            let (o, y, c) = (out, &self.y[..], &self.c[..]);
            return hw::fast!(to_rgb(o: &mut [Color32], y: &[u8], c: &[u8], w: usize));
        }
        let rows = (h / 2).div_ceil(4) * 2;
        std::thread::scope(|s| {
            for ((o, y), c) in out.chunks_mut(rows * w).zip(self.y.chunks(rows * w)).zip(self.c.chunks(rows / 2 * w)) {
                s.spawn(move || hw::fast!(to_rgb(o: &mut [Color32], y: &[u8], c: &[u8], w: usize)));
            }
        });
    }
}

#[cfg(test)]
pub fn nv12_pixels(d: &[u8], w: usize, h: usize) -> Vec<Color32> {
    let mut out = vec![Color32::BLACK; w * h];
    Pic { w, h, y: d[..w * h].to_vec(), c: d[w * h..].to_vec() }.pixels(&mut out);
    out
}

/// BT.601 sinirli aralik: sikistirma tarafiyla ayni.
#[inline(always)]
fn to_rgb(out: &mut [Color32], y: &[u8], c: &[u8], w: usize) {
    let (mut dr, mut dg, mut db) = (vec![0i32; w], vec![0i32; w], vec![0i32; w]);
    for ((o, y), c) in out.chunks_mut(2 * w).zip(y.chunks(2 * w)).zip(c.chunks_exact(w)) {
        // Renk farki iki satirda ortak: bir kez hesaplanir.
        for (((r, g), b), c) in dr.chunks_exact_mut(2).zip(dg.chunks_exact_mut(2)).zip(db.chunks_exact_mut(2)).zip(c.chunks_exact(2)) {
            let (u, v) = (c[0] as i32 - 128, c[1] as i32 - 128);
            (r[0], g[0], b[0]) = (409 * v + 128, 128 - 100 * u - 208 * v, 516 * u + 128);
            (r[1], g[1], b[1]) = (r[0], g[0], b[0]);
        }
        for (o, y) in o.chunks_exact_mut(w).zip(y.chunks_exact(w)) {
            for ((((o, y), r), g), b) in o.iter_mut().zip(y).zip(&dr).zip(&dg).zip(&db) {
                let l = 298 * (*y as i32 - 16);
                let f = |d: i32| ((l + d) >> 8).clamp(0, 255) as u8;
                *o = Color32::from_rgb(f(*r), f(*g), f(*b));
            }
        }
    }
}

/// Ekran karti: cozulen goruntu dokuda durur, okunabilir bir kopyaya alinir.
struct Gpu { dev: ID3D11Device, ctx: ID3D11DeviceContext, _mgr: IMFDXGIDeviceManager, staging: Option<(u32, u32, ID3D11Texture2D)> }

impl Gpu {
    fn new() -> Result<Self> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
            let (dev, ctx) = (dev.ok_or_else(|| anyhow!("d3d"))?, ctx.ok_or_else(|| anyhow!("d3d"))?);
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            if let Ok(d) = dev.cast::<IDXGIDevice>() {
                let _ = d.SetGPUThreadPriority(7);
            }
            let (mut token, mut mgr) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
            let mgr = mgr.ok_or_else(|| anyhow!("d3d yoneticisi"))?;
            mgr.ResetDevice(&dev, token)?;
            Ok(Self { dev, ctx, _mgr: mgr, staging: None })
        }
    }

    /// `f(bellek, satir adimi, yukseklik)`
    fn read(&mut self, b: &IMFMediaBuffer, f: impl FnOnce(&[u8], usize, usize) -> Result<()>) -> Result<()> {
        unsafe {
            let b: IMFDXGIBuffer = b.cast()?;
            let mut p = std::ptr::null_mut();
            b.GetResource(&ID3D11Texture2D::IID, &mut p)?;
            let tex = ID3D11Texture2D::from_raw(p);
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            if !matches!(&self.staging, Some((w, h, _)) if (*w, *h) == (d.Width, d.Height)) {
                let s = D3D11_TEXTURE2D_DESC {
                    MipLevels: 1, ArraySize: 1, Usage: D3D11_USAGE_STAGING, BindFlags: 0, MiscFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..d
                };
                let mut t = None;
                self.dev.CreateTexture2D(&s, None, Some(&mut t))?;
                self.staging = Some((d.Width, d.Height, t.ok_or_else(|| anyhow!("doku"))?));
            }
            let st = &self.staging.as_ref().ok_or_else(|| anyhow!("doku"))?.2;
            step(4);
            self.ctx.CopySubresourceRegion(st, 0, 0, 0, 0, &tex, b.GetSubresourceIndex()?, None);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            step(5);
            self.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let (pitch, h) = (m.RowPitch as usize, d.Height as usize);
            let r = f(std::slice::from_raw_parts(m.pData as *const u8, pitch * h * 3 / 2), pitch, h);
            step(6);
            self.ctx.Unmap(st, 0);
            r
        }
    }
}

struct MfDec {
    mft: IMFTransform,
    gpu: Option<Gpu>,
    /// (satir adimi, bellekteki yukseklik, sol, ust, genislik, yukseklik)
    shape: Option<(usize, usize, usize, usize, usize, usize)>,
    n: i64,
}

impl MfDec {
    fn new(gpu: bool) -> Result<Self> {
        if !hw::mf() {
            bail!("Media Foundation acilmadi");
        }
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(a) = mft.GetAttributes() {
                let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            // Bu ayar olmadan cozucu kareleri biriktirir.
            let api: ICodecAPI = mft.cast()?;
            api.SetValue(&CODECAPI_AVLowLatencyMode, &hw::var(1, true)).or_else(|_| api.SetValue(&CODECAPI_AVLowLatencyMode, &hw::var(1, false)))?;
            let gpu = if gpu {
                let g = Gpu::new()?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, g._mgr.as_raw() as usize)?;
                Some(g)
            } else {
                None
            };
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            mft.SetInputType(0, &t, 0)?;
            let mut d = Self { mft, gpu, shape: None, n: 0 };
            d.output_type()?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(d)
        }
    }

    fn output_type(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0)?;
                self.shape = t.GetUINT64(&MF_MT_FRAME_SIZE).ok().map(|s| {
                    let (w, h) = ((s >> 32) as usize, s as u32 as usize);
                    let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).ok().map(|v| v as i32).filter(|v| *v > 0).map_or(w, |v| v as usize);
                    // 1080 satir bellekte 1088 tutulur; gorunen bolum ayrica yazar.
                    let mut b = [0u8; size_of::<MFVideoArea>()];
                    match t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut b, None) {
                        Ok(()) => {
                            let a: MFVideoArea = std::ptr::read_unaligned(b.as_ptr().cast());
                            (stride, h, a.OffsetX.value.max(0) as usize & !1, a.OffsetY.value.max(0) as usize & !1, a.Area.cx.max(0) as usize, a.Area.cy.max(0) as usize)
                        }
                        Err(_) => (stride, h, 0, 0, w, h),
                    }
                });
                return Ok(());
            }
        }
        bail!("NV12 yok")
    }

    fn push(&mut self, data: &[u8], pic: &mut Pic) -> Result<bool> {
        unsafe {
            let b = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            b.Unlock()?;
            b.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(self.n * 166_667)?;
            s.SetSampleDuration(166_667)?;
            self.n += 1;
            step(1);
            self.mft.ProcessInput(0, &s, 0)?;
        }
        let mut got = false;
        // Bozuk akista cozucu "boyut degisti" deyip durabilir; tek paketten bu kadar cikti olmaz.
        for _ in 0..64 {
            if !self.pull(pic, &mut got)? {
                return Ok(got);
            }
        }
        bail!("cozucu dongude kaldi")
    }

    /// true: baska cikti olabilir.
    fn pull(&mut self, pic: &mut Pic, got: &mut bool) -> Result<bool> {
        unsafe {
            let info = self.mft.GetOutputStreamInfo(0)?;
            let own = if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(16))?)?;
                Some(s)
            } else {
                None
            };
            let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(own), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
            let mut st = 0;
            step(2);
            let r = self.mft.ProcessOutput(0, &mut b, &mut st);
            let s = ManuallyDrop::take(&mut b[0].pSample);
            drop(ManuallyDrop::take(&mut b[0].pEvents));
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(false),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    step(3);
                    self.output_type()?;
                    return Ok(true);
                }
                Err(e) => return Err(e.into()),
            }
            let (stride, fh, x, y, w, h) = self.shape.ok_or_else(|| anyhow!("boyut yok"))?;
            pic.size(w, h)?;
            let s = s.ok_or_else(|| anyhow!("bos cikti"))?;
            let mut copy = |d: &[u8], stride: usize, fh: usize| -> Result<()> {
                if x + w > stride || y + h > fh || stride * fh * 3 / 2 > d.len() {
                    bail!("goruntu bellegi kisa");
                }
                for (r, line) in pic.y.chunks_exact_mut(w).enumerate() {
                    line.copy_from_slice(&d[(y + r) * stride + x..][..w]);
                }
                for (r, line) in pic.c.chunks_exact_mut(w).enumerate() {
                    line.copy_from_slice(&d[(fh + y / 2 + r) * stride + x..][..w]);
                }
                Ok(())
            };
            match &mut self.gpu {
                Some(g) if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0 => g.read(&s.GetBufferByIndex(0)?, copy)?,
                _ => {
                    let m = s.ConvertToContiguousBuffer()?;
                    let (mut p, mut n) = (std::ptr::null_mut(), 0);
                    m.Lock(&mut p, None, Some(&mut n))?;
                    let r = copy(std::slice::from_raw_parts(p, n as usize), stride, fh);
                    m.Unlock()?;
                    r?;
                }
            }
            *got = true;
            Ok(true)
        }
    }
}

/// Suren cozmeler. Bozuk goruntu Windows'un ya da surucunun cozucusunu sonsuza dek bekletebiliyor (NVIDIA'da goruldu).
/// O is parcacigi kurtarilamaz: oturum yenilenir ve takilan cozucuye program kapanana kadar bir daha guvenilmez.
struct Work { n: usize, who: usize, gpu: bool, first: bool, ticks: u32, hung: bool, told: bool }
static BUSY: Mutex<Vec<Work>> = Mutex::new(Vec::new());
/// 0 hepsi, 1 ekran karti yok, 2 yalnizca OpenH264.
static AVOID: AtomicU8 = AtomicU8::new(0);
const HUNG: u32 = 5;
/// Acilis ve ilk cagri yavas PC'de surucuyu de yukler.
const HUNG_FIRST: u32 = 15;

fn busy() -> std::sync::MutexGuard<'static, Vec<Work>> {
    BUSY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Baglanti numaralariyla cakismayan, her gosterime ozel cozucu kimligi.
pub fn fresh_id() -> usize {
    static N: AtomicUsize = AtomicUsize::new(0);
    usize::MAX - N.fetch_add(1, SeqCst)
}

struct Busy(usize);
impl Busy {
    fn new(who: usize, gpu: bool, first: bool) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        static GUARD: std::sync::Once = std::sync::Once::new();
        GUARD.call_once(|| {
            std::thread::spawn(guard);
        });
        let n = N.fetch_add(1, SeqCst);
        busy().push(Work { n, who, gpu, first, ticks: 0, hung: false, told: false });
        Self(n)
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        let mut b = busy();
        if let Some(i) = b.iter().position(|x| x.n == self.0) {
            b.swap_remove(i);
        }
    }
}

/// Oturum bitmis olsa da takilani bulur ki ayni cozucuye yeniden guvenilmesin. Sureyi kendi adimiyla sayar:
/// iki adim arasi uzunsa bilgisayar uyumustur, sayim bastan baslar.
fn guard() {
    let mut last = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let slept = last.elapsed() > Duration::from_secs(3);
        last = Instant::now();
        tick(&mut busy(), slept);
    }
}
fn tick(all: &mut [Work], slept: bool) {
    for w in all.iter_mut().filter(|w| !w.hung) {
        w.ticks = if slept { 0 } else { w.ticks + 1 };
        if w.ticks > if w.first { HUNG_FIRST } else { HUNG } {
            w.hung = true;
            AVOID.fetch_max(if w.gpu { 1 } else { 2 }, SeqCst);
        }
    }
}
/// `who` icin calisan cozucu takildi mi? Her takilma bir kez bildirilir.
pub fn hung(who: usize) -> bool {
    busy().iter_mut().find(|w| w.who == who && w.hung && !w.told).is_some_and(|w| { w.told = true; true })
}

enum Kind { Mf(MfDec), Soft(Decoder) }

pub struct Dec {
    kind: Kind,
    pic: Pic,
    /// Art arda goruntu cikmayan paket sayisi.
    dry: u32,
    who: usize,
}

impl Dec {
    /// Sirayla: ekran karti, Windows'un islemci cozucusu, OpenH264.
    /// `who`: hangi oturumun cozucusu (bkz. `hung`).
    pub fn open(who: usize) -> Result<Self> {
        let mf = |gpu: bool| {
            if AVOID.load(SeqCst) > u8::from(!gpu) {
                bail!("takilmisti");
            }
            let _busy = Busy::new(who, gpu, true);
            Self::mf(gpu)
        };
        let mut d = mf(true).or_else(|_| mf(false)).or_else(|_| Self::soft())?;
        d.who = who;
        Ok(d)
    }

    #[cfg(test)]
    pub fn new() -> Result<Self> {
        Self::open(0)
    }

    pub fn mf(gpu: bool) -> Result<Self> {
        Ok(Self { kind: Kind::Mf(MfDec::new(gpu)?), pic: Pic::default(), dry: 0, who: 0 })
    }

    pub fn soft() -> Result<Self> {
        Ok(Self { kind: Kind::Soft(Decoder::new()?), pic: Pic::default(), dry: 0, who: 0 })
    }

    /// true: yeni goruntu hazir. Hata: karsidan tam kare istenmeli.
    pub fn push(&mut self, data: &[u8]) -> Result<bool> {
        if data.is_empty() {
            return Ok(false);
        }
        let r = match &mut self.kind {
            Kind::Mf(d) => {
                let _busy = Busy::new(self.who, d.gpu.is_some(), d.n == 0);
                #[cfg(test)]
                while FREEZE.load(SeqCst) == self.who && self.who != 0 {
                    std::thread::sleep(Duration::from_millis(50));
                }
                d.push(data, &mut self.pic)
            }
            Kind::Soft(d) => {
                let Some(img) = d.decode(data)? else { return Ok(false) };
                let ((w, h), (ys, us, vs)) = (img.dimensions(), img.strides());
                self.pic.size(w, h)?;
                for (o, i) in self.pic.y.chunks_exact_mut(w).zip(img.y().chunks(ys)) {
                    o.copy_from_slice(&i[..w]);
                }
                for ((o, u), v) in self.pic.c.chunks_exact_mut(w).zip(img.u().chunks(us)).zip(img.v().chunks(vs)) {
                    for ((o, u), v) in o.chunks_exact_mut(2).zip(u).zip(v) {
                        (o[0], o[1]) = (*u, *v);
                    }
                }
                return Ok(true);
            }
        };
        self.dry = if matches!(r, Ok(true)) { 0 } else { self.dry + 1 };
        if self.dry >= 10 {
            // Bu cozucu akisi acamiyor: bir alttakiyle bastan.
            let next = matches!(&self.kind, Kind::Mf(m) if m.gpu.is_some()).then(|| Self::mf(false).ok()).flatten();
            *self = next.map_or_else(Self::soft, Ok)?;
            bail!("cozucu degisti");
        }
        r
    }

    pub fn size(&self) -> [usize; 2] {
        [self.pic.w, self.pic.h]
    }

    #[cfg(test)]
    pub fn pixels(&self) -> Vec<Color32> {
        let mut out = vec![Color32::BLACK; self.pic.w * self.pic.h];
        self.pic.pixels(&mut out);
        out
    }

    /// `old`: ekrandan cikmis goruntulerin bellegi yeniden kullanilir; her karede 8 MB acmak pahali.
    pub fn image(&self, old: &mut Vec<Arc<ColorImage>>) -> Arc<ColorImage> {
        old.retain(|a| a.resolution() == self.size());
        let free = old.iter_mut().position(|a| Arc::get_mut(a).is_some());
        let mut a = free.map_or_else(|| Arc::new(ColorImage::filled(self.size(), Color32::BLACK)), |i| old.swap_remove(i));
        if let Some(i) = Arc::get_mut(&mut a) {
            self.pic.pixels(i.pixels_mut());
        }
        if old.len() < 4 {
            old.push(a.clone());
        }
        a
    }

    #[cfg(test)]
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<(usize, usize, Vec<u8>)>> {
        Ok(self.push(data)?.then(|| (self.pic.w, self.pic.h, self.pixels().iter().flat_map(|c| c.to_array()).collect())))
    }

    #[cfg(test)]
    pub fn kind(&self) -> &'static str {
        match &self.kind {
            Kind::Mf(m) if m.gpu.is_some() => "ekran karti",
            Kind::Mf(_) => "windows",
            Kind::Soft(_) => "openh264",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sleeping_pc_is_not_a_hang() {
        let mk = |first| Work { n: 0, who: 1, gpu: false, first, ticks: 0, hung: false, told: false };
        let was = AVOID.load(SeqCst);
        let mut w = [mk(false), mk(true)];
        for _ in 0..4 { tick(&mut w, false); }
        tick(&mut w, true); // uyudu, uyandi
        for _ in 0..HUNG { tick(&mut w, false); }
        assert!(!w[0].hung && !w[1].hung);
        tick(&mut w, false);
        assert!(w[0].hung && !w[1].hung, "ilk cagriya daha uzun sure");
        for _ in 0..HUNG_FIRST { tick(&mut w, false); }
        assert!(w[1].hung);
        AVOID.store(was, SeqCst);
    }
}
