//! Ogretme modu: uzaktaki kisi ekranda isaret eder, halka ve cizgi cizer; hicbir yere basamaz.
//! Cizim her tiklamayi alttaki pencereye geciren bir katmandadir ve birkac saniyede silinir.
//! Katman yayina girmez: isaretler ayrica gonderilir, her izleyen kendi ekraninda cizer (gecikme olmaz,
//! yalnizca tek pencere gosterilirken de gorunur).
use crate::capture::Monitor;
use std::{sync::mpsc, time::{Duration, Instant}};
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*},
    core::w,
};

/// Mesajdaki tur.
pub const MOVE: u8 = 0;
pub const DOWN: u8 = 1;
pub const DRAG: u8 = 2;
pub const UP: u8 = 3;
pub const CLEAR: u8 = 4;

const STAY: Duration = Duration::from_secs(4);
const POINTER: Duration = Duration::from_secs(3);
/// Karsi taraf guvenilmez: cizim sayisi ve boyu sinirli.
const MAX_PTS: usize = 400;
const MAX_LINES: usize = 12;
const MAX_WHO: usize = 12;
/// Saydam sayilan renk.
const KEY: COLORREF = COLORREF(0x00030201);
/// COLORREF: 0x00BBGGRR
const COLORS: [u32; 6] = [0x0000C8FF, 0x00FF9A3C, 0x0078E05A, 0x00C86EFF, 0x00F0DC46, 0x005A6EFF];

#[derive(Clone, Debug)]
pub struct Mark { pub who: u64, pub name: String, pub kind: u8, pub x: u16, pub y: u16, pub mon: Monitor }

struct Line { pts: Vec<POINT>, last: Instant, done: bool }

struct Person { who: u64, name: String, at: Option<(POINT, Instant)>, lines: Vec<Line> }

#[derive(Default)]
pub struct Board { people: Vec<Person>, mon: Option<Monitor> }

/// Izleyen tarafta cizimin sanal boyu; goruntuye oranlanir.
const VIRTUAL: Monitor = Monitor { x: 0, y: 0, w: 1920, h: 1080, handle: 0, id: 0 };

impl Board {
    /// Izleyenin kendi ekraninda cizmesi icin.
    pub fn put(&mut self, who: u64, name: &str, kind: u8, x: u16, y: u16) {
        self.add(Mark { who, name: name.into(), kind, x, y, mon: VIRTUAL }, Instant::now());
    }

    #[cfg(feature = "onizleme")]
    pub fn idle(&self) -> bool {
        self.people.is_empty()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    pub fn clear(&mut self) {
        self.people.clear();
    }

    /// true: cizilecek bir sey var, yeniden cizim gerekir. `own`: kendi imlecim gosterilmez, zaten farem orada.
    pub fn paint(&mut self, paint: &eframe::egui::Painter, r: eframe::egui::Rect, own: u64) -> bool {
        use eframe::egui::{Align2, Color32, CornerRadius, FontId, Rect, Shape, Stroke, pos2, vec2};
        self.sweep(Instant::now());
        let k = (r.width() / VIRTUAL.w as f32, r.height() / VIRTUAL.h as f32);
        let to = |p: &POINT| pos2(r.left() + p.x as f32 * k.0, r.top() + p.y as f32 * k.1);
        let z = (r.height() / 1080.0).clamp(0.6, 2.0);
        let dark = Color32::from_rgb(18, 22, 32);
        for p in &self.people {
            let c = COLORS[(p.who % COLORS.len() as u64) as usize];
            let color = Color32::from_rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8);
            for l in &p.lines {
                for s in [Stroke::new(8.0 * z, dark), Stroke::new(4.5 * z, color)] {
                    if is_ring(l, 96) {
                        paint.circle_stroke(to(&l.pts[0]), 25.0 * z, s);
                        continue;
                    }
                    paint.add(Shape::line(l.pts.iter().map(to).collect(), s));
                    if let (Some([a, b]), Some(e)) = (wings(&l.pts, 96), l.pts.last()) {
                        paint.add(Shape::line(vec![to(&a), to(e), to(&b)], s));
                    }
                }
            }
            let Some((at, _)) = p.at.filter(|_| p.who != own) else { continue };
            let at = to(&at);
            paint.add(Shape::convex_polygon(vec![at, at + vec2(0.0, 19.0), at + vec2(5.0, 14.0), at + vec2(13.0, 13.0)], color, Stroke::new(1.5, dark)));
            let g = paint.layout_no_wrap(p.name.clone(), FontId::proportional(13.0), dark);
            let tag = Rect::from_min_size(at + vec2(13.0, 18.0), g.size() + vec2(12.0, 6.0));
            paint.rect_filled(tag, CornerRadius::same(6), color);
            paint.text(tag.center(), Align2::CENTER_CENTER, &p.name, FontId::proportional(13.0), dark);
        }
        !self.people.is_empty()
    }

    fn add(&mut self, m: Mark, now: Instant) {
        if self.mon != Some(m.mon) {
            self.people.clear(); // baska ekrana gecildi
            self.mon = Some(m.mon);
        }
        let f = |v: u16, s: i32| (v as i64 * (s as i64 - 1).max(0) / 65535) as i32;
        let at = POINT { x: f(m.x, m.mon.w), y: f(m.y, m.mon.h) };
        let i = match self.people.iter().position(|p| p.who == m.who) {
            Some(i) => i,
            None if self.people.len() >= MAX_WHO || m.kind == CLEAR => return,
            None => {
                self.people.push(Person { who: m.who, name: m.name, at: None, lines: vec![] });
                self.people.len() - 1
            }
        };
        let p = &mut self.people[i];
        match m.kind {
            CLEAR => {
                self.people.remove(i);
                return;
            }
            DOWN => {
                if p.lines.len() >= MAX_LINES {
                    p.lines.remove(0);
                }
                p.lines.push(Line { pts: vec![at], last: now, done: false });
            }
            DRAG | UP => if let Some(l) = p.lines.last_mut().filter(|l| !l.done) {
                if l.pts.len() < MAX_PTS && l.pts.last() != Some(&at) {
                    l.pts.push(at);
                }
                (l.last, l.done) = (now, m.kind == UP);
            },
            MOVE => {}
            _ => return,
        }
        p.at = Some((at, now));
    }

    /// Suresi dolanlari siler. true: bir sey silindi.
    fn sweep(&mut self, now: Instant) -> bool {
        let mut cut = false;
        for p in &mut self.people {
            let n = p.lines.len();
            p.lines.retain(|l| now.duration_since(l.last) < STAY);
            let gone = p.at.take_if(|a| now.duration_since(a.1) >= POINTER).is_some();
            cut |= gone || n != p.lines.len();
        }
        self.people.retain(|p| p.at.is_some() || !p.lines.is_empty());
        cut
    }

    fn area(&self, k: i32) -> Option<RECT> {
        let mut r: Option<RECT> = None;
        let mut grow = |p: POINT, l: i32, t: i32, ri: i32, b: i32| {
            let n = RECT { left: p.x - l, top: p.y - t, right: p.x + ri, bottom: p.y + b };
            r = Some(r.map_or(n, |r| union(r, n)));
        };
        for p in &self.people {
            p.at.iter().for_each(|a| grow(a.0, 6 * k / 96, 6 * k / 96, 240 * k / 96, 60 * k / 96));
            p.lines.iter().flat_map(|l| &l.pts).for_each(|q| grow(*q, 44 * k / 96, 44 * k / 96, 44 * k / 96, 44 * k / 96));
        }
        r
    }
}

fn union(a: RECT, b: RECT) -> RECT {
    RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

/// Neredeyse yerinde kalan cizgi bir tiklamadir: halka cizilir.
fn is_ring(l: &Line, k: i32) -> bool {
    let a = l.pts[0];
    l.pts.iter().all(|p| (p.x - a.x).abs() <= 10 * k / 96 && (p.y - a.y).abs() <= 10 * k / 96)
}

/// Cizginin ucundaki okun iki kanadi.
fn wings(pts: &[POINT], k: i32) -> Option<[POINT; 2]> {
    let end = *pts.last()?;
    let far = 24 * k / 96;
    let from = pts.iter().rev().find(|p| (p.x - end.x).pow(2) + (p.y - end.y).pow(2) >= far * far)?;
    let a = ((from.y - end.y) as f32).atan2((from.x - end.x) as f32);
    Some([-0.5f32, 0.5].map(|d| POINT { x: end.x + ((a + d).cos() * far as f32) as i32, y: end.y + ((a + d).sin() * far as f32) as i32 }))
}

/// Cizim is parcacigi. Birakilinca ekrandaki her sey silinir.
#[derive(Clone)]
pub struct Pointer(mpsc::SyncSender<Mark>);

/// Testler kullanicinin ekranina cizmez, yalnizca sayar: (kim, tur) listesi.
#[cfg(test)]
pub static MARKS: std::sync::Mutex<Vec<(String, u8)>> = std::sync::Mutex::new(Vec::new());

impl Pointer {
    #[cfg(test)]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel::<Mark>(256);
        std::thread::spawn(move || rx.iter().for_each(|m| MARKS.lock().unwrap().push((m.name, m.kind))));
        Self(tx)
    }

    #[cfg(test)]
    fn real() -> Self {
        let (tx, rx) = mpsc::sync_channel(256);
        std::thread::spawn(move || run(rx));
        Self(tx)
    }

    #[cfg(not(test))]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel(256);
        std::thread::spawn(move || run(rx));
        Self(tx)
    }

    pub fn mark(&self, m: Mark) {
        let _ = self.0.try_send(m); // yetisemiyorsa bir hareket eksik kalir
    }
}

fn run(rx: mpsc::Receiver<Mark>) {
    let mut b = Board::default();
    // Isaret yokken pencere de yoktur: oyuna hic yuk binmez.
    while let Ok(m) = rx.recv() {
        b.add(m, Instant::now());
        let Some(mon) = b.mon else { continue };
        let Some(mut l) = Layer::new(mon) else { continue };
        loop {
            let mut dirty = false;
            match rx.recv_timeout(Duration::from_millis(16)) {
                Ok(m) => {
                    b.add(m, Instant::now());
                    while let Ok(m) = rx.try_recv() {
                        b.add(m, Instant::now());
                    }
                    dirty = true;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
            dirty |= b.sweep(Instant::now());
            l.pump();
            if b.people.is_empty() || b.mon != Some(l.mon) {
                break;
            }
            if dirty || l.last.is_none() {
                l.draw(&b);
                std::thread::sleep(Duration::from_millis(12)); // en fazla ~60 cizim/sn
            }
        }
    }
}

static VEIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

struct Layer { h: HWND, mon: Monitor, k: i32, font: HFONT, last: Option<RECT> }

unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(h, m, a, b),
        }
    }
}

impl Layer {
    fn new(mon: Monitor) -> Option<Self> {
        unsafe {
            let i = GetModuleHandleW(None).ok()?;
            let class = w!("CemoDeskIsaret");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: i.into(), lpszClassName: class, hbrBackground: CreateSolidBrush(KEY), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT, class, w!(""), WS_POPUP,
                mon.x, mon.y, mon.w, mon.h, None, None, Some(i.into()), None).ok()?;
            let k = (mon.h * 96 / 1080).clamp(96, 240); // cizim ekranla birlikte buyur
            let font = CreateFontW(-15 * k / 96, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"));
            let l = Self { h, mon, k, font, last: None };
            SetLayeredWindowAttributes(h, KEY, 0, LWA_COLORKEY).ok()?;
            if !cfg!(test) || VEIL.load(std::sync::atomic::Ordering::SeqCst) {
                // Eski Windows'ta olmazsa isaret yayinda da gorunur, zarari yok. Siyah gosteren WDA_MONITOR kullanilmaz.
                let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            }
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let dc = GetDC(Some(h));
            let b = CreateSolidBrush(KEY);
            FillRect(dc, &RECT { left: 0, top: 0, right: mon.w, bottom: mon.h }, b);
            let _ = DeleteObject(b.into());
            ReleaseDC(Some(h), dc);
            Some(l)
        }
    }

    fn pump(&self) {
        unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, Some(self.h), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        }
    }

    fn draw(&mut self, b: &Board) {
        let now = b.area(self.k);
        let Some(r) = (match (self.last, now) { (Some(a), Some(b)) => Some(union(a, b)), (a, b) => a.or(b) }) else { return };
        self.last = now.or(Some(RECT::default()));
        let r = RECT { left: r.left.max(0), top: r.top.max(0), right: r.right.min(self.mon.w), bottom: r.bottom.min(self.mon.h) };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            let dc = GetDC(Some(self.h));
            let mem = CreateCompatibleDC(Some(dc));
            let bmp = CreateCompatibleBitmap(dc, w, h);
            let old = SelectObject(mem, bmp.into());
            let _ = SetViewportOrgEx(mem, -r.left, -r.top, None);
            let bg = CreateSolidBrush(KEY);
            FillRect(mem, &r, bg);
            let _ = DeleteObject(bg.into());
            for p in &b.people {
                self.person(mem, p);
            }
            let _ = SetViewportOrgEx(mem, 0, 0, None);
            let _ = BitBlt(dc, r.left, r.top, w, h, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            ReleaseDC(Some(self.h), dc);
        }
    }

    unsafe fn person(&self, dc: HDC, p: &Person) {
        let px = |v: i32| v * self.k / 96;
        let color = COLORREF(COLORS[(p.who % COLORS.len() as u64) as usize]);
        let dark = COLORREF(0x00201612);
        unsafe {
            let with = |width: i32, c: COLORREF, f: &dyn Fn()| {
                let pen = CreatePen(PS_SOLID, width, c);
                let old = SelectObject(dc, pen.into());
                let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                f();
                SelectObject(dc, brush);
                SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
            };
            for l in &p.lines {
                let a = l.pts[0];
                let ring = is_ring(l, self.k);
                let wings = wings(&l.pts, self.k);
                let shape = || {
                    if ring {
                        let _ = Ellipse(dc, a.x - px(26), a.y - px(26), a.x + px(26), a.y + px(26));
                        return;
                    }
                    let _ = Polyline(dc, &l.pts);
                    if let (Some([u, v]), Some(e)) = (wings, l.pts.last()) {
                        let _ = Polyline(dc, &[u, *e, v]);
                    }
                };
                with(px(9), dark, &shape);
                with(px(5), color, &shape);
            }
            let Some((at, _)) = p.at else { return };
            // Imlec
            let q = [(0, 0), (0, 21), (6, 16), (15, 15)].map(|(x, y)| POINT { x: at.x + px(x), y: at.y + px(y) });
            let (pen, brush) = (CreatePen(PS_SOLID, px(2), dark), CreateSolidBrush(color));
            let (o1, o2) = (SelectObject(dc, pen.into()), SelectObject(dc, brush.into()));
            let _ = Polygon(dc, &q);
            // Kimin gosterdigi
            let of = SelectObject(dc, self.font.into());
            let mut t: Vec<u16> = p.name.encode_utf16().collect();
            let mut s = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &t, &mut s);
            let mut r = RECT { left: at.x + px(16), top: at.y + px(22), right: at.x + px(16) + s.cx.min(px(190)) + px(16), bottom: at.y + px(48) };
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, px(10), px(10));
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, dark);
            (r.left, r.right) = (r.left + px(8), r.right - px(6));
            DrawTextW(dc, &mut t, &mut r, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            SelectObject(dc, of);
            SelectObject(dc, o1);
            SelectObject(dc, o2);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(brush.into());
        }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.h);
            let _ = DeleteObject(self.font.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon() -> Monitor { Monitor { x: 0, y: 0, w: 1920, h: 1080, handle: 0, id: 1 } }
    fn mark(who: u64, kind: u8, x: u16) -> Mark { Mark { who, name: "Deneme".into(), kind, x, y: 30000, mon: mon() } }

    #[test]
    fn marks_are_bounded_and_fade() {
        let (mut b, t) = (Board::default(), Instant::now());
        for w in 0..50 {
            for _ in 0..30 {
                b.add(mark(w, DOWN, 0), t);
                for i in 0..900u16 {
                    b.add(mark(w, DRAG, i * 60), t);
                }
                b.add(mark(w, UP, 9), t);
            }
        }
        assert_eq!(b.people.len(), MAX_WHO);
        assert!(b.people.iter().all(|p| p.lines.len() <= MAX_LINES && p.lines.iter().all(|l| l.pts.len() <= MAX_PTS)));
        b.add(mark(1, CLEAR, 0), t);
        assert!(!b.people.iter().any(|p| p.who == 1));
        assert!(!b.sweep(t + Duration::from_secs(1)));
        assert!(b.sweep(t + Duration::from_secs(5)) && b.people.is_empty() && b.area(96).is_none());
        // Baslamamis cizgi ve bilinmeyen tur cizim uretmez.
        b.add(mark(1, DRAG, 5), t);
        b.add(mark(1, 200, 5), t);
        assert!(b.people[0].lines.is_empty());
        b.add(Mark { mon: Monitor { id: 2, ..mon() }, ..mark(2, MOVE, 5) }, t);
        assert!(b.people.len() == 1 && b.people[0].who == 2, "eski ekranin cizimi kalmaz");
    }

    #[test]
    fn click_is_ring_drag_is_arrow() {
        let line = |p: &[(i32, i32)]| Line { pts: p.iter().map(|p| POINT { x: p.0, y: p.1 }).collect(), last: Instant::now(), done: true };
        assert!(is_ring(&line(&[(5, 5), (9, 8)]), 96) && !is_ring(&line(&[(5, 5), (90, 8)]), 96));
        let l = line(&[(0, 0), (100, 0)]);
        let [a, b] = wings(&l.pts, 96).unwrap();
        assert!(a.x < 100 && b.x < 100 && a.y * b.y < 0);
        assert!(wings(&line(&[(0, 0), (1, 0)]).pts, 96).is_none());
    }

    /// Ekranda iki saniye bir halka ve ok gosterir: gorunmeli, tiklamayi almamali, sonra kaybolmali.
    #[test]
    #[ignore]
    fn layer_shows_and_lets_clicks_through() {
        crate::dpi_aware();
        let m = crate::capture::monitors()[0];
        let own = || unsafe {
            let h = FindWindowW(w!("CemoDeskIsaret"), None).unwrap_or_default();
            (h, WindowFromPoint(POINT { x: m.x + m.w / 2, y: m.y + m.h / 2 }))
        };
        let seen = || {
            let mut c = crate::capture::Capturer::new(m, (m.w as usize, m.h as usize)).unwrap();
            let t = Instant::now();
            while t.elapsed().as_millis() < 400 { let _ = c.grab(40); }
            c.pixels().unwrap().chunks(4).filter(|p| p[0] == 0x00 && p[1] == 0xC8 && p[2] == 0xFF).count()
        };
        let before = seen();
        let count = |veil: bool| {
            VEIL.store(veil, std::sync::atomic::Ordering::SeqCst);
            let p = Pointer::real();
            let go = |kind, x, y| p.mark(Mark { who: 0, name: "Claude testi".into(), kind, x, y, mon: m });
            for (kind, x, y) in [(DOWN, 32768, 32768), (UP, 32768, 32768), (DOWN, 20000, 20000), (DRAG, 26000, 24000), (UP, 30000, 26000)] {
                go(kind, x, y);
            }
            std::thread::sleep(Duration::from_millis(300));
            let (h, under) = own();
            assert!(!h.is_invalid() && under != h, "katman tiklamayi yakaliyor");
            let n = seen();
            go(CLEAR, 0, 0);
            std::thread::sleep(Duration::from_millis(300));
            assert!(own().0.is_invalid(), "katman kapanmadi");
            n
        };
        let (shown, veiled) = (count(false), count(true));
        println!("isaret noktasi: once {before}, gorunurken {shown}, yayindan gizliyken {veiled}");
        assert!(shown > before + 1000 && veiled < before + 200);
    }
}
