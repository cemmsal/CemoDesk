//! Goruntuyu ekran kartindan cikarmadan: yakalanan doku -> kucultme ve NV12 (yine kartta) -> kodlayici.
use crate::{capture::Monitor, hw::HwEnc};
use anyhow::{Result, anyhow, bail};
use std::mem::ManuallyDrop;
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::{Common::*, *}},
        Media::MediaFoundation::*,
    },
    core::Interface,
};

/// Tek kart, tek aygit: yakalama, donusum ve kodlayici ayni aygiti kullanmali.
#[derive(Clone)]
pub struct Gpu { pub dev: ID3D11Device, pub ctx: ID3D11DeviceContext, pub mgr: IMFDXGIDeviceManager }

impl Gpu {
    /// `m` ekraninin bagli oldugu kart; laptopta iki ekran iki ayri kartta olabilir.
    pub fn for_monitor(m: &Monitor) -> Result<(Self, IDXGIOutput)> {
        unsafe {
            let f: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut ai = 0;
            while let Ok(a) = f.EnumAdapters1(ai) {
                ai += 1;
                let mut oi = 0;
                while let Ok(o) = a.EnumOutputs(oi) {
                    oi += 1;
                    if o.GetDesc()?.Monitor.0 as isize == m.handle {
                        return Ok((Self::on(Some(&a.cast()?))?, o));
                    }
                }
            }
        }
        bail!("ekran bulunamadi")
    }

    /// Birincil kart: pencere yakalama ekrana bagli degildir.
    pub fn main() -> Result<Self> {
        Self::on(None)
    }

    fn on(a: Option<&IDXGIAdapter>) -> Result<Self> {
        if !crate::hw::mf() {
            bail!("Media Foundation acilmadi");
        }
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            let kind = if a.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
            // Video destegi olmayan eski kartta yakalama yine calissin; donusum islemcide yapilir.
            for flags in [D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_BGRA_SUPPORT] {
                if D3D11CreateDevice(a, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).is_ok() {
                    break;
                }
            }
            let (dev, ctx) = (dev.ok_or_else(|| anyhow!("d3d"))?, ctx.ok_or_else(|| anyhow!("d3d"))?);
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            if let Ok(d) = dev.cast::<IDXGIDevice>() {
                let _ = d.SetGPUThreadPriority(7);
            }
            let (mut token, mut mgr) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
            let mgr = mgr.ok_or_else(|| anyhow!("d3d yoneticisi"))?;
            mgr.ResetDevice(&dev, token)?;
            Ok(Self { dev, ctx, mgr })
        }
    }

    /// Kartin kimligi.
    fn luid(&self) -> i64 {
        unsafe { self.dev.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()).and_then(|a| a.GetDesc()) }
            .map_or(0, |d| (d.AdapterLuid.HighPart as i64) << 32 | d.AdapterLuid.LowPart as i64)
    }

    pub fn texture(&self, w: usize, h: usize, format: DXGI_FORMAT, data: Option<&[u8]>) -> Result<ID3D11Texture2D> {
        let d = D3D11_TEXTURE2D_DESC {
            Width: w as u32, Height: h as u32, MipLevels: 1, ArraySize: 1, Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32 | if format == DXGI_FORMAT_NV12 { 0 } else { D3D11_BIND_SHADER_RESOURCE.0 as u32 }, ..Default::default()
        };
        if data.is_some_and(|x| x.len() < w * h * 4) {
            bail!("goruntu boyutu");
        }
        let init = data.map(|x| D3D11_SUBRESOURCE_DATA { pSysMem: x.as_ptr().cast(), SysMemPitch: w as u32 * 4, SysMemSlicePitch: 0 });
        let mut t = None;
        unsafe { self.dev.CreateTexture2D(&d, init.as_ref().map(|i| i as *const _), Some(&mut t))? };
        t.ok_or_else(|| anyhow!("doku"))
    }
}

/// BGRA dokuyu istenen boyda NV12 dokuya cevirir (BT.601 sinirli aralik: islemci yoluyla ayni renkler).
pub struct Conv {
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    kind: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    /// Kodlayici bir oncekini okurken digeri doldurulur.
    ring: Vec<Slot>,
    turn: usize,
    gpu: Gpu,
    to: (usize, usize),
}

/// `free`: dokuyu yalnizca biz tutarken basvuru sayisi.
struct Slot { tex: ID3D11Texture2D, view: ID3D11VideoProcessorOutputView, free: u32 }

/// Kodlayici ornegi birakana kadar dokuya fazladan basvuru kalir.
fn refs(t: &ID3D11Texture2D) -> u32 {
    unsafe {
        let p = t.as_raw();
        let v = *(p as *const *const windows::core::IUnknown_Vtbl);
        ((*v).AddRef)(p);
        ((*v).Release)(p)
    }
}

impl Conv {
    pub fn new(g: &Gpu, from: (usize, usize), to: (usize, usize)) -> Result<Self> {
        unsafe {
            let (vdev, vctx): (ID3D11VideoDevice, ID3D11VideoContext) = (g.dev.cast()?, g.ctx.cast()?);
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let kind = vdev.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: from.0 as u32, InputHeight: from.1 as u32,
                OutputFrameRate: rate, OutputWidth: to.0 as u32, OutputHeight: to.1 as u32, Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            })?;
            let vp = vdev.CreateVideoProcessor(&kind, 0)?;
            vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            // Surucunun "guzellestirmesi" kapali: renk ve netlik oldugu gibi kalsin.
            vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
            vctx.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 4 });
            let r = RECT { left: 0, top: 0, right: from.0 as i32, bottom: from.1 as i32 };
            vctx.VideoProcessorSetStreamSourceRect(&vp, 0, true, Some(&r));
            let mut me = Self { vdev, vctx, kind, vp, ring: vec![], turn: 0, gpu: g.clone(), to };
            for _ in 0..4 {
                me.grow()?;
            }
            Ok(me)
        }
    }

    fn grow(&mut self) -> Result<()> {
        let tex = self.gpu.texture(self.to.0, self.to.1, DXGI_FORMAT_NV12, None)?;
        let d = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut v = None;
        unsafe { self.vdev.CreateVideoProcessorOutputView(&tex, &self.kind, &d, Some(&mut v))? };
        let view = v.ok_or_else(|| anyhow!("doku"))?;
        let free = refs(&tex);
        self.ring.push(Slot { tex, view, free });
        Ok(())
    }

    /// Kodlayicinin artik okumadigi bir doku.
    fn slot(&mut self) -> Result<usize> {
        let n = self.ring.len();
        if let Some(i) = (1..=n).map(|k| (self.turn + k) % n).find(|i| refs(&self.ring[*i].tex) <= self.ring[*i].free) {
            return Ok(i);
        }
        if n >= 16 {
            return Ok((self.turn + 1) % n); // surucu fazladan basvuru tutuyor: en eskisi
        }
        self.grow()?;
        Ok(n)
    }

    /// Videoda oynaticilarin HD icin bekledigi renkler (BT.709).
    fn hd(&self) {
        unsafe { self.vctx.VideoProcessorSetOutputColorSpace(&self.vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 4 | 1 << 2 }) };
    }

    pub fn run(&mut self, src: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        unsafe {
            let d = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            let mut v = None;
            self.vdev.CreateVideoProcessorInputView(src, &self.kind, &d, Some(&mut v))?;
            self.turn = self.slot()?;
            let Slot { tex: t, view: out, .. } = &self.ring[self.turn];
            let mut s = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(v), ..Default::default() }];
            let r = self.vctx.VideoProcessorBlt(&self.vp, out, 0, &s);
            ManuallyDrop::drop(&mut s[0].pInputSurface);
            r?;
            Ok(t.clone())
        }
    }
}

/// Son yakalanan kare: kartta durur, bellege yalnizca istenirse okunur.
pub struct Shot { pub gpu: Gpu, tex: ID3D11Texture2D, w: usize, h: usize, st: Option<ID3D11Texture2D> }

impl Shot {
    pub fn new(gpu: Gpu, w: usize, h: usize) -> Result<Self> {
        let tex = gpu.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, None)?;
        Ok(Self { gpu, tex, w, h, st: None })
    }
    pub fn put(&self, t: &ID3D11Texture2D) {
        unsafe { self.gpu.ctx.CopyResource(&self.tex, t) };
    }
    /// `f(goruntu, satir adimi, en, boy)`
    pub fn read(&mut self, f: impl FnOnce(&[u8], usize, usize, usize)) -> Result<()> {
        unsafe {
            if self.st.is_none() {
                let d = D3D11_TEXTURE2D_DESC {
                    Width: self.w as u32, Height: self.h as u32, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
                };
                self.gpu.dev.CreateTexture2D(&d, None, Some(&mut self.st))?;
            }
            let st = self.st.as_ref().ok_or_else(|| anyhow!("doku"))?;
            self.gpu.ctx.CopyResource(st, &self.tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let pitch = m.RowPitch as usize;
            f(std::slice::from_raw_parts(m.pData as *const u8, pitch * (self.h - 1) + self.w * 4), pitch, self.w, self.h);
            self.gpu.ctx.Unmap(st, 0);
        }
        Ok(())
    }
}

/// Karenin kodlayiciya gidis yolu; kart basina bir kez olculur.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way { Same, Cross, Cpu }

static WAYS: std::sync::Mutex<Vec<(i64, Way)>> = std::sync::Mutex::new(vec![]);

/// Kartta donusum ve gerekiyorsa bellege okuma.
pub struct Route { conv: Conv, read: Option<Reader> }

impl Route {
    pub fn hd(&self) {
        self.conv.hd();
    }
    pub fn encode(&mut self, e: &mut HwEnc, s: &Shot) -> Result<Vec<u8>> {
        let nv = self.conv.run(&s.tex)?;
        match &self.read {
            Some(r) => e.encode_with(|o| r.read(&nv, o)),
            None => e.encode_tex(&nv),
        }
    }
}

/// Bu kare icin en hizli kodlayici. Ayni kart yavassa (or. Intel'e bagli ekran) goruntu orada kucultulur, digerinde sikistirilir.
pub fn open(s: &Shot, w: usize, h: usize, bps: u32, fps: u32) -> Result<(HwEnc, Option<Route>)> {
    let id = s.gpu.luid();
    let known = WAYS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == id).map(|x| x.1);
    let conv = || Conv::new(&s.gpu, (s.w, s.h), (w, h));
    let same = || -> Result<(HwEnc, Option<Route>)> { Ok((HwEnc::on(&s.gpu, w, h, bps, fps)?, Some(Route { conv: conv()?, read: None }))) };
    let cross = || -> Result<(HwEnc, Option<Route>)> {
        let route = Route { conv: conv()?, read: Some(Reader::new(&s.gpu, w, h)?) };
        Ok((HwEnc::new(w, h, bps, fps)?, Some(route)))
    };
    let (way, got) = match known {
        Some(Way::Same) => (Way::Same, same()),
        Some(Way::Cross) => (Way::Cross, cross()),
        Some(Way::Cpu) => (Way::Cpu, Err(anyhow!("islemci"))),
        None => match same() {
            Ok(a) if a.0.ms <= 10.0 => (Way::Same, Ok(a)),
            Ok(a) => match cross() {
                // Okuma payi olarak 4 ms.
                Ok(b) if b.0.name != a.0.name && b.0.ms + 4.0 < a.0.ms => (Way::Cross, Ok(b)),
                _ => (Way::Same, Ok(a)),
            },
            Err(_) => (Way::Cross, cross()),
        },
    };
    let (way, got) = match got {
        Ok(x) => (way, Ok(x)),
        Err(_) => (Way::Cpu, HwEnc::new(w, h, bps, fps).map(|e| (e, None))),
    };
    let mut ways = WAYS.lock().unwrap_or_else(|e| e.into_inner());
    ways.retain(|x| x.0 != id);
    ways.push((id, way));
    got
}

/// Program acilirken arka planda: her ekranin en hizli yolu bir kez olculur, ilk baglantida beklenmez.
pub fn warm() {
    std::thread::spawn(|| {
        for m in crate::capture::monitors() {
            let (w, h) = crate::capture::fit(m.w as usize, m.h as usize, 1920, 1080);
            if let Ok(s) = Gpu::for_monitor(&m).and_then(|(g, _)| Shot::new(g, m.w as usize, m.h as usize)) {
                let _ = open(&s, w, h, 8_000_000, 60);
            }
        }
    });
}

/// NV12 dokuyu bellege okur; ekran ile kodlayici ayri kartlardayken gerekir.
pub struct Reader { ctx: ID3D11DeviceContext, st: ID3D11Texture2D, w: usize, h: usize }

impl Reader {
    pub fn new(g: &Gpu, w: usize, h: usize) -> Result<Self> {
        let d = D3D11_TEXTURE2D_DESC {
            Width: w as u32, Height: h as u32, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
        };
        let mut t = None;
        unsafe { g.dev.CreateTexture2D(&d, None, Some(&mut t))? };
        Ok(Self { ctx: g.ctx.clone(), st: t.ok_or_else(|| anyhow!("doku"))?, w, h })
    }
    pub fn read(&self, t: &ID3D11Texture2D, out: &mut Vec<u8>) -> Result<()> {
        unsafe {
            self.ctx.CopyResource(&self.st, t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&self.st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let pitch = m.RowPitch as usize;
            let src = std::slice::from_raw_parts(m.pData as *const u8, pitch * (self.h * 3 / 2 - 1) + self.w);
            out.clear();
            for row in src.chunks(pitch).take(self.h * 3 / 2) {
                out.extend_from_slice(&row[..self.w]);
            }
            self.ctx.Unmap(&self.st, 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;
    use std::time::{Duration, Instant};

    fn cpu() -> f64 {
        use windows::Win32::{Foundation::FILETIME, System::Threading::*};
        let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap() };
        [k, u].iter().map(|f| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 * 1e-7).sum()
    }
    fn mid(v: &mut [f64]) -> (f64, f64) {
        v.sort_by(f64::total_cmp);
        if v.is_empty() { (0.0, 0.0) } else { (v[v.len() / 2], v[v.len() * 95 / 100]) }
    }

    /// Kartta ve islemcide cevrilen goruntunun renkleri ayni olmali.
    #[test]
    fn card_colours_match() {
        let Ok(g) = Gpu::main() else { return println!("kart yok") };
        let (w, h) = (640, 360);
        let img: Vec<u8> = (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x / 80 + y / 60) % 4 * 85) as u8, 255] }).collect();
        let t = g.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, Some(&img)).unwrap();
        let mut c = match Conv::new(&g, (w, h), (w, h)) { Ok(c) => c, Err(e) => return println!("donusum yok: {e}") };
        let (mut a, mut b) = (vec![], vec![]);
        Reader::new(&g, w, h).unwrap().read(&c.run(&t).unwrap(), &mut a).unwrap();
        crate::hw::to_nv12(&img, w, h, &mut b);
        let d = |r: std::ops::Range<usize>| a[r.clone()].iter().zip(&b[r.clone()]).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / r.len() as f64;
        let (y, c) = (d(0..w * h), d(w * h..a.len()));
        println!("renk farki: parlaklik {y:.2}, renk {c:.2}");
        assert!(y < 1.5 && c < 3.0, "renkler kaydi: {y:.2} {c:.2}");
    }

    /// Her ekranda secilen yol ve kare basina sure.
    #[test]
    #[ignore]
    fn gpu_path_gain() {
        crate::dpi_aware();
        for (n, m) in capture::monitors().iter().enumerate() {
            let mut c = capture::Capturer::new(*m, (1920, 1200)).unwrap();
            let t = Instant::now();
            let mut e = crate::codec::AnyEnc::open(&c, 12_000_000, 60.0).unwrap();
            let first = t.elapsed().as_millis();
            let t = Instant::now();
            drop(crate::codec::AnyEnc::open(&c, 12_000_000, 60.0).unwrap());
            let again = t.elapsed().as_millis();
            while !c.grab(100).unwrap() {}
            let (t, c0, mut enc, mut new) = (Instant::now(), cpu(), vec![], 0);
            let mut d = crate::dec::Dec::new().unwrap();
            let mut last = None;
            while t.elapsed() < Duration::from_secs(4) {
                let a = Instant::now();
                new += c.grab(8).unwrap() as usize;
                let b = Instant::now();
                let p = e.encode_shot(&mut c).unwrap();
                enc.push(b.elapsed().as_secs_f64() * 1e3);
                if d.push(&p).unwrap() { last = Some(d.pixels()); }
                std::thread::sleep(Duration::from_micros(16_600).saturating_sub(a.elapsed()));
            }
            let s = t.elapsed().as_secs_f64();
            let q = mid(&mut enc);
            let way = WAYS.lock().unwrap().last().copied();
            println!("ekran {}: {way:?}, acilis {first} / {again} ms, kare {:.1} ms (kotu {:.1}), {:.0} kare/sn ({:.0} yeni), islemci %{:.0} (cozme dahil)",
                n + 1, q.0, q.1, enc.len() as f64 / s, new as f64 / s, (cpu() - c0) / s * 100.0);
            // Cozulen goruntu ekrandakine benziyor mu?
            let (px, last) = (c.pixels().unwrap().clone(), last.expect("goruntu cozulemedi"));
            let diff = px.chunks_exact(4).zip(&last).map(|(a, b)| a[1].abs_diff(b.g()) as f64).sum::<f64>() / last.len() as f64;
            println!("   ekranla fark {diff:.1}");
            assert!(diff < 12.0);
        }
    }
}
