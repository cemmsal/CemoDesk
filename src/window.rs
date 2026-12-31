//! Yalnizca secilen pencereyi gostermek: Windows'un kendi pencere yakalamasi (Windows.Graphics.Capture).
//! Goruntu masaustunden degil pencereden alinir; ustune gelen bildirim ya da baska pencere yayina girmez.
//! Pencerenin icine hicbir sey eklenmez. Pencere kapaninca yayin durur, ekrana gecilmez.
use crate::{capture::Monitor, gpu::{Gpu, Shot}};
use anyhow::{Result, anyhow, bail};
use std::{collections::HashMap, sync::Mutex, time::{Duration, Instant}};
use windows::{
    Graphics::{Capture::*, DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat}},
    Win32::{
        Foundation::*,
        Graphics::{Direct3D11::ID3D11Texture2D, Dwm::*, Dxgi::IDXGIDevice},
        System::{Threading::*, WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop}},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, Interface, PWSTR},
};

/// Kaynak numarasinda bu bit varsa pencere, yoksa ekrandir.
pub const BIT: u64 = 1 << 63;

pub fn is_window(id: u64) -> bool {
    id & BIT != 0
}

#[derive(Clone, Debug, PartialEq)]
pub struct Win { pub id: u64, pub title: String, pub app: String }

/// `item`: listelenirken alinir ve paylasim boyunca saklanir; Windows ayni tutamaci baska pencereye verse de o yakalanmaz.
struct Seen { hwnd: isize, pid: u32, title: String, last: Monitor, item: GraphicsCaptureItem }

static SEEN: Mutex<Option<HashMap<u64, Seen>>> = Mutex::new(None);

fn pid_of(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}

/// Golge haric, ekranda gorunen dikdortgen.
fn rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).ok()? };
    (r.right - r.left >= 64 && r.bottom - r.top >= 64).then_some(r)
}

fn app_of(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut b, mut n) = ([0u16; 512], 512u32);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok { return String::new() }
        let s = String::from_utf16_lossy(&b[..n as usize]);
        let f = s.rsplit('\\').next().unwrap_or("");
        f.strip_suffix(".exe").or(f.strip_suffix(".EXE")).unwrap_or(f).to_string()
    }
}

/// Gosterilebilecek pencereler, ondeki once.
pub fn list() -> Vec<Win> {
    unsafe extern "system" fn cb(h: HWND, p: LPARAM) -> BOOL {
        unsafe { (*(p.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    let me = std::process::id();
    let mut out = vec![];
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let map = seen.get_or_insert_default();
    map.retain(|_, s| alive(s));
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&raw mut all as isize));
        for h in all {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            // Kendi pencerelerimiz en basta elenir: adini sormak o pencerenin is parcacigini bekletir, kilitlenebilir.
            if pid_of(h) == me || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                continue;
            }
            let mut hid = 0u32;
            if DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut hid).cast(), 4).is_ok() && hid != 0 {
                continue; // baska masaustunde ya da askida
            }
            let (pid, Some(r)) = (pid_of(h), rect(h)) else { continue };
            let mut b = [0u16; 200];
            let n = GetWindowTextW(h, &mut b) as usize;
            let title = String::from_utf16_lossy(&b[..n]).trim().to_string();
            if title.is_empty() || GetShellWindow() == h {
                continue;
            }
            let last = Monitor { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, handle: h.0 as isize, id: 0 };
            // Windows'un vermedigi pencere hic sunulmaz.
            let known = map.iter().find(|(_, s)| (s.hwnd, s.pid) == (h.0 as isize, pid)).map(|(id, _)| *id);
            let id = known.unwrap_or_else(|| {
                // Kapanan pencerenin numarasi bir daha kullanilmaz.
                static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                BIT | N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            });
            if known.is_none() {
                let Ok(item) = pin(h) else { continue };
                map.insert(id, Seen { hwnd: h.0 as isize, pid, title: String::new(), last, item });
            }
            let Some(s) = map.get_mut(&id) else { continue };
            (s.title, s.last) = (title.clone(), Monitor { id, ..last });
            out.push(Win { id, title, app: app_of(pid) });
        }
    }
    out
}

fn alive(s: &Seen) -> bool {
    let h = HWND(s.hwnd as *mut _);
    unsafe { IsWindow(Some(h)) }.as_bool() && pid_of(h) == s.pid
}

/// Pencerenin su anki yeri. None: kapandi; bu numara bir daha gecerli olmaz.
/// Kucultulmusken son yeri doner (bkz. `resting`).
pub fn place(id: u64) -> Option<Monitor> {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let map = seen.as_mut()?;
    if !map.get(&id).is_some_and(alive) {
        map.remove(&id);
        return None;
    }
    let s = map.get_mut(&id)?;
    let h = HWND(s.hwnd as *mut _);
    if !unsafe { IsIconic(h) }.as_bool() && let Some(r) = rect(h) {
        (s.last.x, s.last.y, s.last.w, s.last.h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
    }
    Some(s.last)
}

/// Pencere kucultulmus: yeni goruntu gelmez, izleyene donmus kare yerine karanlik gosterilir.
pub fn resting(id: u64) -> bool {
    place(id).is_some_and(|m| unsafe { IsIconic(HWND(m.handle as *mut _)) }.as_bool())
}

/// Nesne pencere is parcaciginda (STA) alinirsa ona bagli kalir ve yakalama onu kullanamaz.
/// Bu yuzden hep ayri bir is parcaciginda (MTA) alinir; MTA program boyunca acik tutulur.
fn pin(h: HWND) -> Result<GraphicsCaptureItem> {
    static KEEP: std::sync::Once = std::sync::Once::new();
    KEEP.call_once(|| {
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
    });
    let raw = h.0 as isize;
    std::thread::spawn(move || -> Result<GraphicsCaptureItem> {
        Ok(unsafe { windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(HWND(raw as *mut _))? })
    }).join().map_err(|_| anyhow!("pencere"))?
}

fn item(id: u64) -> Result<GraphicsCaptureItem> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.as_ref().and_then(|m| m.get(&id)).filter(|s| alive(s)).map(|s| s.item.clone()).ok_or_else(|| anyhow!("pencere kapandi"))
}

/// Secilen hala acik mi?
pub fn hold(id: u64) -> bool {
    !is_window(id) || item(id).is_ok()
}

pub fn title(id: u64) -> Option<String> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&id).map(|s| s.title.clone())
}

/// Imlec bu pencerenin ustunde mi (baska pencere araya girmisse hayir)?
pub fn cursor_over(id: u64) -> bool {
    let Some(m) = place(id) else { return false };
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).is_ok() && GetAncestor(WindowFromPoint(p), GA_ROOT).0 as isize == m.handle }
}

pub struct Wgc {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pub shot: Shot,
    /// Boyu ogrenmek icin alinan ilk kare; duran pencerede ikincisi gelmeyebilir.
    first: Option<Direct3D11CaptureFrame>,
    pub size: windows::Graphics::SizeInt32,
    pub work: Duration,
}

impl Wgc {
    pub fn new(m: &Monitor) -> Result<Self> {
        unsafe {
            let gpu = Gpu::main()?;
            let dx: IDXGIDevice = gpu.dev.cast()?;
            let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dx)?.cast()?;
            let item = item(m.id)?;
            // Bildirilen boy eski ya da farkli olabilir (buyutulmus pencere, cerceve): dogrusu ilk karede yazar.
            let mut size = item.Size()?;
            for _ in 0..3 {
                if size.Width < 16 || size.Height < 16 {
                    bail!("pencere bos");
                }
                let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
                let session = pool.CreateCaptureSession(&item)?;
                // Imlec ayrica gonderilir. Eski Windows'ta bu secenekler yoktur; cerceve orada sari kalir.
                let _ = session.SetIsCursorCaptureEnabled(false);
                let _ = session.SetIsBorderRequired(false);
                session.StartCapture()?;
                let shot = Shot::new(gpu.clone(), size.Width as usize, size.Height as usize)?;
                let mut me = Self { pool, session, shot, first: None, size, work: Duration::ZERO };
                me.first = me.next(500)?;
                match me.first.as_ref().map(|f| f.ContentSize()).transpose()? {
                    Some(real) if real != size => size = real,
                    _ => return Ok(me),
                }
            }
            bail!("pencerenin boyu degisiyor")
        }
    }

    /// En yeni kare; `ms` icinde gelmezse None.
    fn next(&self, ms: u32) -> Result<Option<Direct3D11CaptureFrame>> {
        let until = Instant::now() + Duration::from_millis(ms as u64);
        let mut last = None;
        loop {
            loop {
                match self.pool.TryGetNextFrame() {
                    Ok(f) => last = Some(f),
                    Err(e) if e.code().is_ok() => break, // kuyruk bos
                    Err(e) => return Err(e.into()),
                }
            }
            if last.is_some() || Instant::now() >= until {
                return Ok(last);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Kare kartin icinde kopyalanir, bellege inmez.
    pub fn grab(&mut self, ms: u32) -> Result<bool> {
        let last = match self.first.take() {
            Some(f) => Some(f),
            None => self.next(ms)?,
        };
        let Some(f) = last else { return Ok(false) };
        let t = Instant::now();
        if f.ContentSize()? != self.size {
            bail!("pencerenin boyu degisti");
        }
        let tex: ID3D11Texture2D = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        self.shot.put(&tex);
        let _ = f.Close();
        self.work = t.elapsed();
        Ok(true)
    }
}

impl Drop for Wgc {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{Win32::{Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW}, core::w};

    #[test]
    fn unknown_window_is_never_a_screen() {
        assert!(place(BIT | 5).is_none() && place(5).is_none() && !cursor_over(BIT | 5));
        assert!(crate::capture::monitors().iter().all(|m| !is_window(m.id)));
        assert!(list().iter().all(|w| is_window(w.id) && !w.title.is_empty()));
    }

    /// CEMO_PENCERE ile programi verilen acik pencereyi uc saniye okur (yalnizca goruntu).
    #[test]
    #[ignore]
    fn named_window() {
        crate::dpi_aware();
        let want = std::env::var("CEMO_PENCERE").unwrap_or_default().to_lowercase();
        let Some(x) = list().into_iter().find(|x| x.app.to_lowercase() == want) else { return println!("pencere {want} acik degil") };
        let m = place(x.id).unwrap();
        let mut c = match crate::capture::Capturer::new(m, (1920, 1200)) { Ok(c) => c, Err(e) => return println!("pencere {want} alinamadi: {e}") };
        let (t, mut n, mut ms) = (Instant::now(), 0, 0);
        while t.elapsed().as_secs() < 3 {
            if c.grab(30).unwrap() { n += 1; ms += c.work.as_millis(); }
        }
        let lit = c.pixels().unwrap().chunks(4).filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30).count();
        println!("pencere {want} {}x{}: {} kare/sn, kare basi {} ms, dolu %{}", m.w, m.h, n / 3, ms / n.max(1), lit * 100 / (c.w * c.h));
    }

    unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, a, b) }
    }

    /// Pembe pencerenin ustune yesil pencere konur: yayinda yalnizca pembe gorunmeli. Kapaninca kaynak yok olur.
    #[test]
    #[ignore]
    fn only_the_window_is_shown() {
        crate::dpi_aware();
        unsafe {
            let i = GetModuleHandleW(None).unwrap();
            let make = |class, c: u32, x, y, w, h| {
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: i.into(), lpszClassName: class, hbrBackground: CreateSolidBrush(COLORREF(c)), ..Default::default() });
                let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_APPWINDOW, class, w!("Claude testi"), WS_OVERLAPPEDWINDOW, x, y, w, h, None, None, Some(i.into()), None).unwrap();
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = UpdateWindow(h);
                h
            };
            let a = make(w!("CemoDeskPembe"), 0x00B400FF, 60, 60, 400, 260);
            let b = make(w!("CemoDeskYesil"), 0x0000DC00, 120, 100, 400, 260);
            let r = rect(a).unwrap();
            let id = BIT | 77;
            let m = Monitor { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, handle: a.0 as isize, id };
            // Programda listeyi pencere is parcacigi (STA) acar, yakalama baska is parcaciginda calisir.
            let raw = a.0 as isize;
            let pump = || {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&msg); }
            };
            let job = std::thread::spawn(move || {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                let t = Instant::now();
                let n = list().len();
                println!("liste: {n} pencere, {} ms", t.elapsed().as_millis());
                // Yeni acilan pencereyi Windows hemen vermez.
                let t = Instant::now();
                loop {
                    match pin(HWND(raw as *mut _)) {
                        Ok(i) => {
                            println!("pencere {} ms sonra verildi", t.elapsed().as_millis());
                            return i;
                        }
                        Err(e) => assert!(t.elapsed().as_secs() < 3, "pencere verilmedi: {e}"),
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            });
            while !job.is_finished() {
                pump();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let item = job.join().unwrap();
            SEEN.lock().unwrap().get_or_insert_default().insert(id, Seen { hwnd: a.0 as isize, pid: std::process::id(), title: "x".into(), last: m, item });
            let mut c = crate::capture::Capturer::new(place(id).unwrap(), (1920, 1200)).unwrap();
            let t = Instant::now();
            let mut got = false;
            while t.elapsed().as_millis() < 1500 && !got {
                pump();
                got = c.grab(50).unwrap();
            }
            let mut n = |f: &dyn Fn(&[u8]) -> bool| c.pixels().unwrap().chunks(4).filter(|p| f(p)).count();
            let (pink, green) = (n(&|p| p[0] > 150 && p[2] > 220), n(&|p| p[1] > 180 && p[0] < 60));
            println!("pencere {}x{}: pembe {pink}, yesil {green}, {} ms", c.w, c.h, c.work.as_millis());
            let clean = got && pink > c.w * c.h * 3 / 4 && green == 0;
            // Buyutulunce eski yakalama biter, yenisi dogru boyla baslar.
            SetWindowPos(a, None, 60, 60, 620, 380, SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
            let t = Instant::now();
            while t.elapsed().as_millis() < 1500 && c.grab(30).is_ok() { pump(); }
            assert!(c.grab(30).is_err() || t.elapsed().as_millis() < 1500, "buyume fark edilmedi");
            let old = (c.w, c.h);
            let (t, mut again) = (Instant::now(), false);
            while t.elapsed().as_millis() < 2000 && !again {
                pump();
                if let Ok(n) = crate::capture::Capturer::new(place(id).unwrap(), (1920, 1200)) { c = n; again = c.grab(50).unwrap_or(false); }
            }
            println!("buyudu: {old:?} -> {:?}, {} ms", (c.w, c.h), t.elapsed().as_millis());
            assert!(again && c.w > old.0 && c.h > old.1);
            // Kucultulunce karartilir, buyutulunce doner.
            let m = place(id).unwrap();
            assert!(!resting(id));
            let _ = ShowWindow(a, SW_SHOWMINNOACTIVE);
            assert!(resting(id) && place(id) == Some(m), "kucultulmus pencere");
            let _ = DestroyWindow(b);
            let _ = DestroyWindow(a);
            assert!(clean, "baska pencere gorundu");
            assert!(place(id).is_none(), "kapanan pencere hala kaynak");
        }
    }
}
