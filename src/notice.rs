//! Biri bagliyken her pencerenin ustunde duran serit: "X ekranini goruyor | Baglantiyi kes".
//! Birkac saniye sonra tamamen gizlenir; fare ekranin ust kenarinin ortasina gidince geri gelir.
//! Biri baglaninca, yetki degisince ve mesaj gelince kendiliginden gorunur.
//! Ana pencere kucultulmus olsa da gorunur; ayri bir is parcaciginda yasar.
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}, mpsc};
use crate::look;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW},
        UI::{HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

struct Data {
    /// Kim bagli; oda acikken degisir.
    label: Arc<Mutex<String>>,
    name: std::cell::RefCell<String>,
    button: &'static str,
    control: Arc<AtomicBool>,
    shown: std::cell::Cell<bool>,
    hotkey: bool,
    cut: Box<dyn Fn() + Send>,
    /// Oda seridi: yazi oldugu gibi gosterilir, ikinci kisayol ekrani gizler.
    hide: Option<Box<dyn Fn() + Send>>,
    hide_key: bool,
    said: Said,
    /// Su an gosterilen mesaj.
    saying: std::cell::RefCell<Option<String>>,
    scale: i32,
    /// Oda seridi: Windows, yari saydam pencereyi yayindan gizlemez; bu yuzden normal penceredir.
    solid: bool,
    /// Yayindan gizlenebildi. Gizlenemediyse isim yazilmaz.
    veiled: std::cell::Cell<bool>,
    font: HFONT,
    small: HFONT,
    open: std::cell::Cell<bool>,
    /// Bu ana kadar acik kalir.
    until: std::cell::Cell<Instant>,
    turn: std::cell::Cell<u32>,
    /// Gizliyken fare kac olcumdur tepede: gecerken degmek seridi acmasin.
    near: std::cell::Cell<u8>,
}

/// Seritte kisa sure gorunecek yazi: karsidan gelen mesaj.
pub type Said = Arc<Mutex<Option<String>>>;

pub struct Notice(isize, bool);

const W: i32 = 480;
const H: i32 = 52;
const BTN: i32 = 138;
/// Kirmizi dugmenin seridin kenarina uzakligi ve seridin ekranin tepesine uzakligi.
const PAD: i32 = 7;
const TOP: i32 = 8;
/// Yumusak kenar icin once bu kadar kat buyuk cizilir, sonra kucultulur.
const FINE: i32 = 3;
const OPEN_FOR: Duration = Duration::from_secs(5);

impl Notice {
    /// Sesli uyarir ve seridi acar. `cut`: kes dugmesine basilinca.
    pub fn show(name: &str, control: Arc<AtomicBool>, said: Said, cut: impl Fn() + Send + 'static) -> Self {
        // Onizlemede kullanicinin ekraninda serit belirmesin, ses calmasin.
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_SESSIZ").is_ok() {
            return Self(0, true);
        }
        unsafe {
            let _ = MessageBeep(MB_ICONEXCLAMATION);
        }
        Self::open(Arc::new(Mutex::new(name.to_string())), "Bağlantıyı kes", control, Box::new(cut), None, said)
    }

    /// Oda seridi: sesleri oda kendisi calar.
    #[cfg_attr(any(test, feature = "onizleme"), allow(dead_code))]
    pub fn room(label: Arc<Mutex<String>>, button: &'static str, close: impl Fn() + Send + 'static, hide: impl Fn() + Send + 'static) -> Self {
        Self::open(label, button, Arc::new(AtomicBool::new(false)), Box::new(close), Some(Box::new(hide)), Said::default())
    }

    fn open(label: Arc<Mutex<String>>, button: &'static str, control: Arc<AtomicBool>, cut: Box<dyn Fn() + Send>, hide: Option<Box<dyn Fn() + Send>>, said: Said) -> Self {
        let (tx, rx) = mpsc::channel();
        let room = hide.is_some();
        std::thread::spawn(move || unsafe { run(label, button, control, cut, hide, said, tx) });
        Self(rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or(0), !room)
    }
}

impl Drop for Notice {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.0 as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                if self.1 {
                    let _ = MessageBeep(MB_ICONASTERISK);
                }
            }
        }
    }
}

unsafe fn run(label: Arc<Mutex<String>>, button: &'static str, control: Arc<AtomicBool>, cut: Box<dyn Fn() + Send>, hide: Option<Box<dyn Fn() + Send>>, said: Said, tx: mpsc::Sender<isize>) {
    unsafe {
        let Ok(m) = GetModuleHandleW(None) else { return };
        let class = w!("CemotexSerit");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc), hInstance: m.into(), lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default()
        };
        RegisterClassW(&wc); // ikinci baglantida zaten kayitlidir
        let k = GetDpiForSystem() as i32;
        let (cw, ch) = (W * k / 96, H * k / 96);
        let font = CreateFontW(-15 * FINE * k / 96, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"));
        let small = CreateFontW(-12 * FINE * k / 96, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"));
        // Tam ekran oyunda serit gorunmese de calisan kisayol.
        let hotkey = RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x4B).is_ok();
        let hide_key = hide.is_some() && RegisterHotKey(None, 2, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x47).is_ok();
        let room = hide.is_some();
        let shown = std::cell::Cell::new(control.load(SeqCst));
        let name = label.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let data = Box::into_raw(Box::new(Data { name: name.into(), label, button, control, shown, hotkey, cut, hide, hide_key, said, saying: None.into(), scale: k, solid: room, veiled: false.into(), font, small, open: true.into(), until: (Instant::now() + OPEN_FOR).into(), turn: 0.into(), near: 0.into() }));
        let x = (GetSystemMetrics(SM_CXSCREEN) - cw) / 2;
        let h = CreateWindowExW(if room { WINDOW_EX_STYLE(0) } else { WS_EX_LAYERED } | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, w!("CemoDesk bağlantısı"), WS_POPUP,
            x, TOP * k / 96, cw, ch, None, None, Some(m.into()), Some(data as *const _));
        let Ok(h) = h else {
            drop(Box::from_raw(data));
            return;
        };
        if room {
            (*data).veiled.set(crate::sys::hide_from_capture(h, true)); // isimler yayinda gorunmesin
            let _ = SetWindowRgn(h, Some(CreateRoundRectRgn(0, 0, cw + 1, ch + 1, ch, ch)), false);
        }
        draw(h, &*data);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        SetTimer(Some(h), 1, 100, None);
        if tx.send(h.0 as isize).is_err() {
            let _ = DestroyWindow(h);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // Kisayol mesaji pencereye degil is parcacigina gelir.
            if msg.message == WM_HOTKEY {
                match (msg.wParam.0, &(*data).hide) {
                    (2, Some(f)) => f(),
                    _ => ((*data).cut)(),
                }
            }
            DispatchMessageW(&msg);
        }
        if hotkey {
            let _ = UnregisterHotKey(None, 1);
        }
        if hide_key {
            let _ = UnregisterHotKey(None, 2);
        }
        let d = Box::from_raw(data);
        let _ = DeleteObject(d.font.into());
        let _ = DeleteObject(d.small.into());
    }
}

/// Gizli serit fareyle acilir mi: ust kenarin seridin duracagi parcasi.
fn at_top(p: POINT, screen: i32, half: i32) -> bool {
    (0..=2).contains(&p.y) && (p.x - screen / 2).abs() <= half
}

#[cfg(test)]
static FAKE: Mutex<Option<(i32, i32)>> = Mutex::new(None);

fn cursor() -> Option<POINT> {
    #[cfg(test)]
    return FAKE.lock().unwrap().map(|(x, y)| POINT { x, y });
    #[cfg(not(test))]
    {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }.ok().map(|_| p)
    }
}

/// Seridi cizer: hap bicimi, yumusak kenar, programin temasindaki renkler.
unsafe fn draw(h: HWND, d: &Data) {
    unsafe {
        let (w, t) = (W * d.scale / 96, H * d.scale / 96);
        let px = |v: i32| v * d.scale * FINE / 96;
        let bgr = |c: eframe::egui::Color32| COLORREF(u32::from_le_bytes([c.r(), c.g(), c.b(), 0]));
        let bmp = |w: i32, h: i32| {
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok().filter(|_| !bits.is_null()).map(|b| (b, bits as *mut u8))
        };
        let (bw, bh) = (w * FINE, t * FINE);
        let Some((big, src)) = bmp(bw, bh) else { return };
        let Some((small, dst)) = bmp(w, t) else {
            let _ = DeleteObject(big.into());
            return;
        };
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, big.into());
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let shape = |c: COLORREF, f: &dyn Fn()| {
            let b = CreateSolidBrush(c);
            let o = SelectObject(dc, b.into());
            f();
            SelectObject(dc, o);
            let _ = DeleteObject(b.into());
        };
        let line = |s: &str, l: i32, t: i32, r: i32, b: i32, how: DRAW_TEXT_FORMAT| {
            let mut s: Vec<u16> = s.encode_utf16().collect();
            DrawTextW(dc, &mut s, &mut RECT { left: px(l), top: px(t), right: px(r), bottom: px(b) }, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | how);
        };
        shape(bgr(look::CARD()), &|| { let _ = Rectangle(dc, 0, 0, bw + 1, bh + 1); });
        shape(bgr(look::DANGER()), &|| {
            let _ = RoundRect(dc, px(W - BTN - PAD), px(PAD), px(W - PAD), px(H - PAD), px(H - 2 * PAD), px(H - 2 * PAD));
            let _ = Ellipse(dc, px(20), px(21), px(30), px(31));
        });
        SetBkMode(dc, TRANSPARENT);
        let font = SelectObject(dc, d.font.into());
        SetTextColor(dc, bgr(look::TEXT()));
        let what = if d.shown.get() { "bilgisayarını kullanabiliyor" } else { "ekranını izliyor" };
        let text = if let Some(t) = &*d.saying.borrow() { t.clone() } else if d.solid { if d.veiled.get() { d.name.borrow().clone() } else { "Oda açık".into() } } else { format!("{} {what}", d.name.borrow()) };
        let end = W - BTN - PAD - 10;
        line(&text, 42, if d.hotkey { 7 } else { 0 }, end, if d.hotkey { 29 } else { H }, DT_END_ELLIPSIS);
        if d.hotkey {
            SelectObject(dc, d.small.into());
            SetTextColor(dc, bgr(look::DIM()));
            line(if d.hide_key && text.starts_with(crate::room::OVER) { "Uzat: Ctrl+Alt+G    Kapat: Ctrl+Alt+K" } else if d.hide_key { "Kapat: Ctrl+Alt+K    Karart: Ctrl+Alt+G" } else { "Acil kesme: Ctrl + Alt + K" }, 42, 27, end, H - 7, DT_END_ELLIPSIS);
            SelectObject(dc, d.font.into());
        }
        SetTextColor(dc, COLORREF(0x00FFFFFF));
        line(d.button, W - BTN - PAD, PAD, W - PAD, H - PAD, DT_CENTER);
        SelectObject(dc, font);
        SelectObject(dc, pen);
        let _ = GdiFlush();
        // Kucultme; dis kenar ve ince cerceve uzakliktan hesaplanir.
        let src = std::slice::from_raw_parts(src, (bw * bh * 4) as usize);
        let out = std::slice::from_raw_parts_mut(dst, (w * t * 4) as usize);
        let edge = look::LINE();
        let edge = [edge.b() as f32, edge.g() as f32, edge.r() as f32];
        let rad = t as f32 / 2.0;
        for y in 0..t {
            for x in 0..w {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (rad - cx).max(cx - (w as f32 - rad)).max(0.0);
                let depth = rad - (dx * dx + (cy - rad) * (cy - rad)).sqrt();
                let a = if d.solid { 1.0 } else { (depth + 0.5).clamp(0.0, 1.0) };
                let rim = (1.5 - depth).clamp(0.0, 1.0);
                let o = ((y * w + x) * 4) as usize;
                for (c, edge) in edge.iter().enumerate() {
                    let mut sum = 0u32;
                    for sy in 0..FINE {
                        for sx in 0..FINE {
                            sum += src[(((y * FINE + sy) * bw + x * FINE + sx) * 4) as usize + c] as u32;
                        }
                    }
                    let v = sum as f32 / (FINE * FINE) as f32;
                    out[o + c] = ((v + (edge - v) * rim) * a).round() as u8;
                }
                out[o + 3] = (a * 255.0).round() as u8;
            }
        }
        SelectObject(dc, small.into());
        if d.solid {
            let to = GetDC(Some(h));
            let _ = BitBlt(to, 0, 0, w, t, Some(dc), 0, 0, SRCCOPY);
            ReleaseDC(Some(h), to);
        } else {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = UpdateLayeredWindow(h, None, None, Some(&SIZE { cx: w, cy: t }), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(big.into());
        let _ = DeleteObject(small.into());
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let c = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(h, GWLP_USERDATA, c.lpCreateParams as isize);
        }
        let d = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Data;
        if d.is_null() {
            return DefWindowProcW(h, msg, wp, lp);
        }
        let d = &*d;
        let px = |v: i32| v * d.scale / 96;
        match msg {
            WM_PAINT if d.solid => {
                let _ = ValidateRect(Some(h), None);
                draw(h, d);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if d.open.get() && (lp.0 & 0xffff) as i32 >= px(W - BTN - PAD) {
                    (d.cut)();
                }
                LRESULT(0)
            }
            // Sonradan one gecen "her zaman ustte" pencerelerin altinda kalmasin.
            WM_TIMER => {
                let c = d.control.load(SeqCst);
                let now = Instant::now();
                let name = d.label.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let renamed = d.name.replace(name.clone()) != name;
                if d.shown.replace(c) != c || renamed {
                    d.saying.replace(None);
                    d.until.set(now + OPEN_FOR); // yetki degisti: acikca goster
                    draw(h, d);
                }
                if let Some(t) = d.said.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    d.saying.replace(Some(t));
                    d.until.set(now + OPEN_FOR);
                    draw(h, d);
                }
                let (p, mut r) = (cursor(), RECT::default());
                if d.open.get() {
                    if let Some(p) = p && GetWindowRect(h, &mut r).is_ok() && p.x >= r.left && p.x < r.right && p.y < r.bottom {
                        d.until.set(d.until.get().max(now + Duration::from_millis(1200)));
                    }
                } else {
                    d.near.set(if p.is_some_and(|p| at_top(p, GetSystemMetrics(SM_CXSCREEN), px(W / 2))) { d.near.get() + 1 } else { 0 });
                    if d.near.get() >= 2 {
                        d.near.set(0);
                        d.until.set(now + Duration::from_millis(1500));
                    }
                }
                let open = now < d.until.get();
                if d.open.replace(open) != open {
                    if !open {
                        d.saying.replace(None);
                    }
                    if open {
                        draw(h, d);
                    }
                    let _ = ShowWindow(h, if open { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
                if !open {
                    return LRESULT(0); // oyunun ustunde hicbir sey durmaz
                }
                d.turn.set(d.turn.get().wrapping_add(1));
                if d.turn.get() % 5 != 0 {
                    return LRESULT(0);
                }
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Seridi 3 saniye gosterir; acilip kapandigini dogrular.
    #[test]
    #[ignore]
    fn strip_opens_and_closes() {
        use super::*;
        crate::dpi_aware();
        let (on, hit) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let (hit2, said) = (hit.clone(), Said::default());
        let n = Notice::show("Claude testi:", on, said.clone(), move || hit2.store(true, SeqCst));
        let h = HWND(n.0 as *mut _);
        assert!(n.0 != 0 && unsafe { IsWindow(Some(h)) }.as_bool());
        // Klavyeye dokunmadan, Windows'un kisayol mesajinin aynisi.
        unsafe { PostThreadMessageW(GetWindowThreadProcessId(h, None), WM_HOTKEY, WPARAM(1), LPARAM(0)).unwrap() };
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(hit.load(SeqCst), "kisayol kesmedi");
        let seen = || unsafe { IsWindowVisible(h) }.as_bool();
        let fake = |p| { *FAKE.lock().unwrap() = p; std::thread::sleep(Duration::from_millis(600)) };
        let mid = unsafe { GetSystemMetrics(SM_CXSCREEN) } / 2;
        assert!(seen());
        std::thread::sleep(OPEN_FOR);
        assert!(!seen(), "serit gizlenmedi");
        fake(Some((mid, 200)));
        assert!(!seen(), "fare ortadayken acildi");
        fake(Some((mid, 0)));
        assert!(seen(), "fare tepedeyken acilmadi");
        fake(Some((mid, 30)));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(seen(), "fare ustundeyken kapandi");
        fake(None);
        std::thread::sleep(Duration::from_millis(1200));
        assert!(!seen(), "fare gidince gizlenmedi");
        *said.lock().unwrap() = Some("merhaba".into());
        std::thread::sleep(Duration::from_millis(400));
        assert!(seen(), "mesaj gelince gorunmedi");
        drop(n);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!unsafe { IsWindow(Some(h)) }.as_bool());
    }

    /// Oda seridinde isimler var: yayinda gorunmemeli.
    #[test]
    #[ignore]
    fn room_strip_is_not_captured() {
        use super::*;
        use crate::capture::{Capturer, monitors};
        crate::dpi_aware();
        let n = Notice::room(Arc::new(Mutex::new("Claude testi".into())), "Odayı kapat", || {}, || {});
        let h = HWND(n.0 as *mut _);
        assert!(n.0 != 0);
        let red = look::DANGER();
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r).unwrap() };
        let see = || {
            let mon = monitors()[0];
            let mut c = Capturer::new(mon, (mon.w as usize, mon.h as usize)).unwrap();
            let t = Instant::now();
            while t.elapsed().as_millis() < 700 {
                let _ = c.grab(50);
            }
            let p = c.pixels().unwrap();
            (r.top..r.bottom).flat_map(|y| (r.left..r.right).map(move |x| ((y * mon.w as i32 + x) * 4) as usize))
                .filter(|&i| p[i] == red.b() && p[i + 1] == red.g() && p[i + 2] == red.r()).count()
        };
        let veiled = see();
        assert!(crate::sys::hide_from_capture(h, false));
        let open = see();
        println!("kirmizi nokta: gizli {veiled}, acik {open}");
        assert!(veiled == 0 && open > 1500);
    }
}
