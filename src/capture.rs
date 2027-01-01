//! Ekran yakalama: once DXGI Desktop Duplication, olmazsa GDI.
use crate::gpu::{Gpu, Shot};
use anyhow::{Result, anyhow, bail};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dxgi::Common::*, Dxgi::*, Gdi::*},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, Interface},
};

pub const MAX_W: usize = 1920;
pub const MAX_H: usize = 1200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub handle: isize,
    /// Fiziksel ekranin kimligi: sira, konum ya da cozunurluk degisse de ayni kalir.
    pub id: u64,
}

impl Monitor {
    /// Yakalama surebilir mi? Pencerenin yer degistirmesi yakalamayi bozmaz.
    pub fn same_source(&self, o: &Self) -> bool {
        self == o || crate::window::is_window(self.id) && (self.id, self.w, self.h, self.handle) == (o.id, o.w, o.h, o.handle)
    }
}

/// Birincil ekran her zaman ilk sirada.
pub fn monitors() -> Vec<Monitor> {
    list(2000)
}

/// Kimlikler o an Windows'a sorulur: yayin baslarken kullanilir.
pub fn monitors_now() -> Vec<Monitor> {
    list(0)
}

fn list(max_ms: u128) -> Vec<Monitor> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, r: *mut RECT, p: LPARAM) -> BOOL {
        unsafe {
            let (v, r) = (&mut *(p.0 as *mut Vec<Monitor>), *r);
            v.push(Monitor { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, handle: m.0 as isize, id: 0 });
        }
        true.into()
    }
    let mut v: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&raw mut v as isize));
    }
    v.sort_by_key(|m| ((m.x, m.y) != (0, 0), m.x, m.y));
    // Kimlik sorgusu pahali, bu islev saniyede onlarca kez cagrilir.
    static SEEN: std::sync::Mutex<Option<(std::time::Instant, Vec<Monitor>, Vec<u64>)>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.as_ref().is_some_and(|s| s.1 == v && s.0.elapsed().as_millis() < max_ms) {
        *seen = Some((std::time::Instant::now(), v.clone(), v.iter().map(device_id).collect()));
    }
    if let Some(s) = &*seen {
        v.iter_mut().zip(&s.2).for_each(|(m, id)| m.id = *id);
    }
    v
}

fn device_id(m: &Monitor) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    unsafe {
        let mut i = MONITORINFOEXW::default();
        i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let _ = GetMonitorInfoW(HMONITOR(m.handle as *mut _), &mut i.monitorInfo);
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if EnumDisplayDevicesW(windows::core::PCWSTR(i.szDevice.as_ptr()), 0, &mut d, EDD_GET_DEVICE_INTERFACE_NAME).as_bool() && d.DeviceID[0] != 0 {
            d.DeviceID.hash(&mut h);
        } else {
            // Kimlik yoksa herhangi bir degisiklik baska ekran sayilir.
            (i.szDevice, m.handle, m.x, m.y, m.w, m.h).hash(&mut h);
        }
    }
    (h.finish() & !crate::window::BIT).max(1)
}

pub fn cursor_in(m: &Monitor) -> Option<(u16, u16)> {
    if crate::window::is_window(m.id) && !crate::window::cursor_over(m.id) {
        return None;
    }
    let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut c).ok()? };
    let (x, y) = (c.ptScreenPos.x - m.x, c.ptScreenPos.y - m.y);
    if c.flags.0 & CURSOR_SHOWING.0 == 0 || x < 0 || y < 0 || x >= m.w || y >= m.h {
        return None;
    }
    let f = |a: i32, s: i32| (a as i64 * 65535 / (s as i64 - 1).max(1)) as u16;
    Some((f(x, m.w), f(y, m.h)))
}

struct Dxgi { dup: IDXGIOutputDuplication, shot: Shot, first: bool, work: std::time::Duration }

impl Dxgi {
    fn new(m: &Monitor) -> Result<Self> {
        unsafe {
            let (gpu, o) = Gpu::for_monitor(m)?;
            if o.GetDesc()?.Rotation.0 > DXGI_MODE_ROTATION_IDENTITY.0 {
                bail!("donuk ekran");
            }
            let dup = o.cast::<IDXGIOutput1>()?.DuplicateOutput(&gpu.dev)?;
            Ok(Self { dup, shot: Shot::new(gpu, m.w as usize, m.h as usize)?, first: true, work: Default::default() })
        }
    }

    /// Kare kartin icinde kopyalanir, bellege inmez.
    fn grab(&mut self, ms: u32) -> Result<bool> {
        unsafe {
            let (mut info, mut res) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            if let Err(e) = self.dup.AcquireNextFrame(ms, &mut info, &mut res) {
                if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                    return Ok(false);
                }
                return Err(e.into());
            }
            let t = std::time::Instant::now();
            #[cfg(test)]
            UPDATES.fetch_add(info.AccumulatedFrames as u64, std::sync::atomic::Ordering::SeqCst);
            let r = (|| -> Result<bool> {
                if info.LastPresentTime == 0 && !self.first {
                    return Ok(false); // yalnizca fare oynadi
                }
                self.shot.put(&res.ok_or_else(|| anyhow!("kare yok"))?.cast()?);
                self.first = false;
                Ok(true)
            })();
            let _ = self.dup.ReleaseFrame();
            self.work = t.elapsed();
            r
        }
    }
}

struct GdiCap {
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

impl GdiCap {
    fn new(m: &Monitor) -> Result<Self> {
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: m.w, biHeight: -m.h, biPlanes: 1, biBitCount: 32, ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            match CreateDIBSection(Some(screen), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) => Ok(Self { screen, mem, old: SelectObject(mem, bmp.into()), bmp, bits: bits as *mut u8 }),
                Err(e) => {
                    let _ = DeleteDC(mem);
                    ReleaseDC(None, screen);
                    Err(e.into())
                }
            }
        }
    }
    fn grab(&mut self, m: &Monitor, out: &mut Vec<u8>) -> Result<bool> {
        unsafe {
            BitBlt(self.mem, 0, 0, m.w, m.h, Some(self.screen), m.x, m.y, SRCCOPY)?;
            let _ = GdiFlush();
            let s = std::slice::from_raw_parts(self.bits, (m.w * m.h * 4) as usize);
            if out.as_slice() == s {
                return Ok(false);
            }
            out.clear();
            out.extend_from_slice(s);
            Ok(true)
        }
    }
}

impl Drop for GdiCap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

enum Backend {
    Dxgi(Dxgi),
    Gdi(GdiCap),
    Window(crate::window::Wgc),
}

pub struct Capturer {
    pub mon: Monitor,
    backend: Backend,
    raw: Vec<u8>,
    pub w: usize,
    pub h: usize,
    /// Bellekteki kopya; `stale` ise karttaki daha yeni.
    bgra: Vec<u8>,
    stale: bool,
    got: bool,
    /// Son yeni goruntuyu almak ne kadar surdu (beklemek haric).
    pub work: std::time::Duration,
}

/// Testte: yakalama kac kez bastan kuruldu.
#[cfg(test)]
pub static OPENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Capturer {
    pub fn new(mon: Monitor, (mw, mh): (usize, usize)) -> Result<Self> {
        #[cfg(test)]
        OPENED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if mon.w < 16 || mon.h < 16 {
            bail!("ekran yok");
        }
        let mut size = (mon.w as usize, mon.h as usize);
        let backend = if crate::window::is_window(mon.id) {
            // Olmazsa hata: tum ekrana dusulmez.
            let c = crate::window::Wgc::new(&mon)?;
            size = (c.size.Width as usize, c.size.Height as usize); // pencere cercevesiyle birkac nokta farkli olabilir
            Backend::Window(c)
        } else {
            match Dxgi::new(&mon) {
                Ok(d) => Backend::Dxgi(d),
                Err(_) => Backend::Gdi(GdiCap::new(&mon)?),
            }
        };
        let (w, h) = fit(size.0, size.1, mw, mh);
        Ok(Self { mon, backend, raw: Vec::new(), w, h, bgra: Vec::new(), stale: false, got: false, work: Default::default() })
    }

    #[cfg(test)]
    pub fn kind(&self) -> &'static str {
        match self.backend {
            Backend::Dxgi(_) => "DXGI",
            Backend::Gdi(_) => "GDI",
            Backend::Window(_) => "pencere",
        }
    }

    /// En az bir kare alindi mi?
    pub fn has(&self) -> bool {
        self.got
    }
    pub fn shot(&self) -> Option<&Shot> {
        match &self.backend {
            Backend::Dxgi(d) => Some(&d.shot),
            Backend::Window(w) => Some(&w.shot),
            Backend::Gdi(_) => None,
        }
    }
    /// Son karenin `w` x `h` BGRA hali. Karttan okumak birkac ms surer, yalnizca gerekince cagrilir.
    pub fn pixels(&mut self) -> Result<&Vec<u8>> {
        if self.stale {
            let (dst, w, h) = (&mut self.bgra, self.w, self.h);
            let shot = match &mut self.backend {
                Backend::Dxgi(d) => &mut d.shot,
                Backend::Window(c) => &mut c.shot,
                Backend::Gdi(_) => bail!("kart yok"),
            };
            shot.read(|src, pitch, sw, sh| scale(src, pitch, sw, sh, dst, w, h))?;
            self.stale = false;
        }
        Ok(&self.bgra)
    }

    /// true: yeni goruntu var.
    pub fn grab(&mut self, ms: u32) -> Result<bool> {
        let new = match &mut self.backend {
            Backend::Dxgi(d) => d.grab(ms)?,
            Backend::Window(c) => c.grab(ms)?,
            Backend::Gdi(g) => {
                let n = g.grab(&self.mon, &mut self.raw)?;
                if n {
                    scale(&self.raw, self.mon.w as usize * 4, self.mon.w as usize, self.mon.h as usize, &mut self.bgra, self.w, self.h);
                    self.got = true;
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(ms.min(30) as u64));
                }
                return Ok(n);
            }
        };
        if new {
            self.work = match &self.backend { Backend::Dxgi(d) => d.work, Backend::Window(c) => c.work, _ => self.work };
            (self.stale, self.got) = (true, true);
        }
        Ok(new)
    }
}

/// Oran korunarak en fazla mw x mh; H.264 icin cift sayi.
pub fn fit(w: usize, h: usize, mw: usize, mh: usize) -> (usize, usize) {
    let s = (mw as f64 / w as f64).min(mh as f64 / h as f64).min(1.0);
    let f = |a: usize| ((a as f64 * s).round() as usize & !1).max(2);
    (f(w), f(h))
}

/// `pitch`: kaynakta iki satir arasi bayt.
pub fn scale(src: &[u8], pitch: usize, sw: usize, sh: usize, dst: &mut Vec<u8>, w: usize, h: usize) {
    dst.resize(w * h * 4, 0);
    if sw - w <= 1 && sh - h <= 1 {
        for y in 0..h {
            dst[y * w * 4..][..w * 4].copy_from_slice(&src[y * pitch..][..w * 4]);
        }
        return;
    }
    // Iki yonlu ara deger, 8 bit kesir.
    let xs: Vec<(usize, u32)> = (0..w).map(|x| {
        let f = (((2 * x + 1) * sw * 256 / (2 * w)).saturating_sub(128)).min((sw - 2) * 256 + 255);
        (f / 256 * 4, (f % 256) as u32)
    }).collect();
    let threads = 4;
    let rows = h.div_ceil(threads);
    std::thread::scope(|s| {
        for (ci, chunk) in dst.chunks_mut(rows * w * 4).enumerate() {
            let (xs, first) = (xs.as_slice(), ci * rows);
            s.spawn(move || crate::hw::fast!(scale_rows(chunk: &mut [u8], xs: &[(usize, u32)], first: usize, src: &[u8], pitch: usize, sw: usize, sh: usize, w: usize, h: usize)));
        }
    });
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn scale_rows(chunk: &mut [u8], xs: &[(usize, u32)], first: usize, src: &[u8], pitch: usize, sw: usize, sh: usize, w: usize, h: usize) {
    for (r, line) in chunk.chunks_exact_mut(w * 4).enumerate() {
        let y = first + r;
        let f = (((2 * y + 1) * sh * 256 / (2 * h)).saturating_sub(128)).min((sh - 2) * 256 + 255);
        let (a, fy) = (&src[f / 256 * pitch..][..sw * 4], (f % 256) as u32);
        let b = &src[(f / 256 + 1) * pitch..][..sw * 4];
        for (p, &(x, fx)) in line.chunks_exact_mut(4).zip(xs) {
            let (a, b) = (&a[x..x + 8], &b[x..x + 8]);
            for c in 0..3 {
                let t = a[c] as u32 * (256 - fx) + a[4 + c] as u32 * fx;
                let u = b[c] as u32 * (256 - fx) + b[4 + c] as u32 * fx;
                p[c] = ((t * (256 - fy) + u * fy) >> 16) as u8;
            }
            p[3] = 255;
        }
    }
}

#[cfg(test)]
pub static UPDATES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
mod tests {
    /// Ekran kac kez yenileniyor, yalniz yakalama ve yakalama + sikistirma kacina yetisiyor?
    #[test]
    #[ignore]
    fn source_rate() {
        use std::{sync::atomic::Ordering::SeqCst, time::{Duration, Instant}};
        crate::dpi_aware();
        for (i, m) in super::monitors().iter().enumerate() {
            for encode in [false, true] {
                let mut c = super::Capturer::new(*m, (1920, 1200)).unwrap();
                while !c.grab(200).unwrap() {}
                let mut e = encode.then(|| crate::codec::AnyEnc::open(&c, 12_000_000, 60.0).unwrap());
                super::UPDATES.store(0, SeqCst);
                let (t, mut n, mut wait, mut enc) = (Instant::now(), 0, vec![], vec![]);
                while t.elapsed() < Duration::from_secs(5) {
                    let a = Instant::now();
                    if !c.grab(50).unwrap() {
                        continue;
                    }
                    n += 1;
                    wait.push(a.elapsed().as_secs_f32() * 1000.0);
                    if let Some(e) = e.as_mut() {
                        let a = Instant::now();
                        e.encode_shot(&mut c).unwrap();
                        while e.more().is_some() {}
                        enc.push(a.elapsed().as_secs_f32() * 1000.0);
                    }
                }
                let at = |v: &mut Vec<f32>, k: f32| { v.sort_by(f32::total_cmp); v.get(((v.len().max(1) - 1) as f32 * k) as usize).copied().unwrap_or(0.0) };
                println!("  ekran {} {}x{} sikistirma {encode}: yenilenme {:.1}/sn, alinan {:.1}/sn, bekleme orta {:.1} %95 {:.1} ms, sikistirma orta {:.1} %95 {:.1} ms", i + 1, m.w, m.h, super::UPDATES.load(SeqCst) as f32 / 5.0, n as f32 / 5.0, at(&mut wait, 0.5), at(&mut wait, 0.95), at(&mut enc, 0.5), at(&mut enc, 0.95));
            }
        }
    }

    use super::*;
    use std::time::Instant;

    #[test]
    fn sizes() {
        assert_eq!(fit(1920, 1080, MAX_W, MAX_H), (1920, 1080));
        assert_eq!(fit(2560, 1440, MAX_W, MAX_H), (1920, 1080));
        assert_eq!(fit(1366, 768, MAX_W, MAX_H), (1366, 768));
        let (w, h) = fit(3440, 1440, MAX_W, MAX_H);
        assert!(w <= MAX_W && w % 2 == 0 && h % 2 == 0);
    }

    #[test]
    fn scaling_keeps_flat_colour() {
        let src: Vec<u8> = [10, 200, 90, 255].repeat(2560 * 1440);
        let mut d = Vec::new();
        let t = Instant::now();
        scale(&src, 2560 * 4, 2560, 1440, &mut d, 1920, 1080);
        println!("1440p kucultme {:?}", t.elapsed());
        assert!(d.chunks(4).all(|p| p == [10, 200, 90, 255]));
    }

    /// Kartin satirlari dolguludur: dolgu goruntuye karismamali, satirlar kaymamali.
    #[test]
    fn padded_rows() {
        let (w, h, pitch) = (64, 32, 64 * 4 + 48);
        let mut src = vec![255u8; pitch * (h - 1) + w * 4];
        for y in 0..h {
            src[y * pitch..][..w * 4].fill(y as u8 * 4);
        }
        let mut d = Vec::new();
        scale(&src, pitch, w, h, &mut d, w, h);
        assert!((0..h).all(|y| d[y * w * 4..][..w * 4].iter().all(|b| *b == y as u8 * 4)));
        scale(&src, pitch, w, h, &mut d, w / 2, h / 2);
        assert!((0..h / 2).all(|y| d[y * w * 2..][..w * 2].chunks(4).all(|p| p[..3].iter().all(|b| b.abs_diff(y as u8 * 8 + 2) <= 1))));
    }

    /// Gercek ekranlari okur; goruntu hicbir yere kaydedilmez.
    #[test]
    #[ignore]
    fn real_monitors() {
        crate::dpi_aware();
        let ms = monitors();
        assert!(!ms.is_empty());
        for m in ms {
            let mut c = Capturer::new(m, (MAX_W, MAX_H)).unwrap();
            let t = Instant::now();
            let (mut n, mut ok) = (0, false);
            while t.elapsed().as_secs() < 3 {
                if c.grab(100).unwrap() {
                    n += 1;
                    ok |= c.pixels().unwrap().chunks(4).any(|p| p[..3] != [0, 0, 0]);
                }
            }
            println!("{m:?} {} {}x{} {n} kare / 3 sn, dolu goruntu: {ok}", c.kind(), c.w, c.h);
            assert!(n > 0);
        }
    }
}
