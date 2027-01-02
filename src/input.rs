//! Uzaktan gelen fare/klavyeyi bu PC'de uygular. Yalnizca kontrol izni varken cagrilir.
use crate::{capture::Monitor, proto::ToHost};
use std::{collections::{HashMap, HashSet}, sync::Mutex, time::{Duration, Instant}};
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

#[derive(Default)]
pub struct Injector {
    keys: HashSet<(u16, u16, bool)>,
    buttons: HashSet<u8>,
    /// Her tusun son basildigi ya da birakildigi an.
    edge: HashMap<Id, Instant>,
}

/// Telefon tusa basip ayni anda birakir. Oyunlar klavyeye her karede bir bakar, bu kadar kisa basisi kacirir.
const HOLD: Duration = Duration::from_millis(40);
/// Ayni tusa yeniden basmadan once: arada birakildigi da gorulsun.
const GAP: Duration = Duration::from_millis(25);
/// Yapistirilan yazida iki harf arasi: 60 kare cizen oyun harfleri ayri karelerde gorur.
pub const STEP: Duration = Duration::from_millis(20);
/// Bundan uzun yazi tus tus degil, dogrudan harf olarak yazilir.
const TYPED: usize = 32;

/// (fare mi, vk ya da dugme, tarama kodu, ek tus)
type Id = (bool, u16, u16, bool);
/// Windows engelledigi icin birakilamayan tuslar; engel kalkinca yeniden denenir.
/// Tum oturumlar icin tek liste: ayni tusa yeniden basilirsa eski birakma iptal olur.
static STUCK: Mutex<Vec<(Id, Instant, INPUT)>> = Mutex::new(Vec::new());
/// Bundan eski kayit artik uygulanmaz: tusu bu arada PC'nin sahibi kullaniyor olabilir.
const STUCK_FOR: Duration = Duration::from_secs(60);

#[cfg(test)]
pub static INJECTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// false: Windows olayi almadi ya da onde yonetici penceresi var.
fn emit(i: INPUT) -> bool {
    // Testler kullanicinin faresini oynatmasin.
    #[cfg(test)]
    {
        let _ = i;
        INJECTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        !tests::REFUSE.get()
    }
    #[cfg(not(test))]
    unsafe {
        SendInput(&[i], size_of::<INPUT>() as i32) == 1
    }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, ..Default::default() } },
    }
}

/// Olay gercekten yerine ulasti mi? Yonetici penceresi ondeyken Windows sessizce yutar.
fn landed(i: INPUT) -> bool {
    emit(i) && (cfg!(test) || crate::sys::block_state() == 0)
}

/// Ekran ici 0..65535 konumu tum masaustunun 0..65535 konumuna cevirir.
pub fn to_virtual(m: &Monitor, v: (i32, i32, i32, i32), x: u16, y: u16) -> (i32, i32) {
    let px = m.x as i64 + x as i64 * (m.w as i64 - 1) / 65535;
    let py = m.y as i64 + y as i64 * (m.h as i64 - 1) / 65535;
    let f = |p: i64, o: i32, s: i32| (((p - o as i64) * 65536 + 32768) / (s.max(1) as i64)).clamp(0, 65535) as i32;
    (f(px, v.0, v.2), f(py, v.1, v.3))
}

/// Duzenli cagrilir: engel kalktiysa takili tuslari birak. true: bekleyen kalmadi.
pub fn retry() -> bool {
    let mut q = STUCK.lock().unwrap_or_else(|e| e.into_inner());
    q.retain(|x| x.1.elapsed() < STUCK_FOR);
    if !q.is_empty() && crate::sys::block_state() == 0 {
        q.retain(|x| !landed(x.2));
    }
    q.is_empty()
}

/// false: Windows basmayi almadi, tus basili sayilmaz.
fn send(id: Id, i: INPUT, down: bool) -> bool {
    let mut q = STUCK.lock().unwrap_or_else(|e| e.into_inner());
    if down && q.iter().any(|x| x.0 == id) {
        // Basma da yutulduysa tus hala eski basistan basilidir: bekleyen birakma unutulmaz.
        let ok = landed(i);
        if ok {
            q.retain(|x| x.0 != id);
        }
        return ok;
    }
    if down {
        return emit(i);
    }
    q.retain(|x| x.0 != id);
    if !landed(i) {
        q.push((id, Instant::now(), i));
    }
    true
}

/// Kisa yaziyi gercek tuslara cevirir: oyunlar ve bazi programlar yalnizca basilan tusu gorur, harf olarak geleni almaz.
/// Klavyede dogrudan karsiligi olmayan harfler metin olarak kalir.
/// Hizli yazan biri gibi bir tus kalkmadan sonrakine basilir: her tus HOLD kadar basili kalir ama yazi STEP hizinda akar.
pub fn typed(t: &str) -> Vec<ToHost> {
    let held = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
    // PC'nin basindaki kisi Ctrl ya da Shift'e basiyorsa harf kisayola donusmesin.
    if t.chars().count() > TYPED || [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(held) {
        return vec![ToHost::Text(t.into())];
    }
    let (caps, layout) = unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1 == 1, GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None))) };
    let mut out = vec![];
    let k = |(vk, scan): (u16, u16), down| ToHost::Key { vk, scan, ext: false, down };
    const SHIFT: (u16, u16) = (0x10, 0x2A);
    let (mut held, mut up) = (None::<(u16, u16)>, false);
    for c in t.chars() {
        let key = match c { '\n' => Some((0x0D, 0x1C, false)), '\t' => Some((0x09, 0x0F, false)), _ => (c == ' ' || c.is_alphanumeric() && !(caps && c.is_alphabetic())).then(|| {
            let mut u = [0; 2];
            let &mut [u] = c.encode_utf16(&mut u) else { return None };
            let k = unsafe { VkKeyScanExW(u, layout) };
            let (vk, shift) = (k as u16 & 0xFF, k >> 8);
            let scan = unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, Some(layout)) } as u16;
            (k != -1 && matches!(shift, 0 | 1) && scan != 0).then_some((vk, scan, shift == 1))
        }).flatten() };
        match key {
            Some((vk, scan, shift)) => {
                let key = (vk, scan);
                // Ayni harf ya da Shift degisimi: onceki once kalkar.
                if shift != up || held == Some(key) {
                    out.extend(held.take().map(|h| k(h, false)));
                }
                if shift != up {
                    out.push(k(SHIFT, shift));
                    up = shift;
                }
                out.push(k(key, true));
                out.extend(held.replace(key).map(|h| k(h, false)));
            }
            None => {
                out.extend(held.take().map(|h| k(h, false)));
                if std::mem::take(&mut up) {
                    out.push(k(SHIFT, false));
                }
                match out.last_mut() {
                    Some(ToHost::Text(t)) => t.push(c),
                    _ => out.push(ToHost::Text(c.into())),
                }
            }
        }
    }
    out.extend(held.map(|h| k(h, false)));
    out.extend(up.then(|| k(SHIFT, false)));
    out
}

/// Yazinin gittigi pencere.
pub fn target() -> isize {
    if cfg!(test) { 0 } else { unsafe { GetForegroundWindow() }.0 as isize }
}
/// Yazmaya baslanan pencere hala onde mi, PC'nin basindaki kisi kisayol tusuna basmiyor mu?
pub fn still(aim: isize) -> bool {
    cfg!(test) || aim != 0 && target() == aim && ![VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

impl Injector {
    fn id(m: &ToHost) -> Option<(Id, bool)> {
        match *m {
            ToHost::Key { vk, scan, ext, down } => Some(((false, if scan != 0 { 0 } else { vk }, scan, ext), down)),
            ToHost::Button { button, down } => Some(((true, button as u16, 0, false), down)),
            _ => None,
        }
    }

    fn on(&self, id: Id) -> bool {
        if id.0 { self.buttons.contains(&(id.1 as u8)) } else { self.keys.contains(&(id.1, id.2, id.3)) }
    }

    /// Bu olay ne kadar bekletilmeli? Gercek klavye ve farede neredeyse hep sifirdir.
    pub fn early(&self, m: &ToHost) -> Duration {
        let Some((id, down)) = Self::id(m) else { return Duration::ZERO };
        match self.edge.get(&id) {
            Some(t) if self.on(id) != down => (if down { GAP } else { HOLD }).saturating_sub(t.elapsed()),
            _ => Duration::ZERO,
        }
    }

    pub fn apply(&mut self, m: &ToHost, mon: &Monitor) {
        // Basili tusun yinelenmesi sayilmaz: uzun tutulan tus parmak kalkar kalkmaz birakilir.
        if let Some((id, down)) = Self::id(m) && self.on(id) != down {
            if self.edge.len() >= 64 {
                self.edge.retain(|_, t| t.elapsed() < HOLD);
            }
            if self.edge.len() < 256 {
                self.edge.insert(id, Instant::now());
            }
        }
        match *m {
            ToHost::MouseMove { x, y } => {
                let v = unsafe {
                    (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
                     GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
                };
                let (dx, dy) = to_virtual(mon, v, x, y);
                emit(mouse(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK));
            }
            ToHost::Button { button, down } => self.button(button, down),
            ToHost::Wheel { dx, dy } => {
                if dy != 0 {
                    emit(mouse(0, 0, dy as i32, MOUSEEVENTF_WHEEL));
                }
                if dx != 0 {
                    emit(mouse(0, 0, dx as i32, MOUSEEVENTF_HWHEEL));
                }
            }
            ToHost::Key { vk, scan, ext, down } => self.key(vk, scan, ext, down),
            ToHost::ReleaseAll => self.release_all(),
            ToHost::Text(ref t) => self.text(t),
            _ => {}
        }
    }

    /// Harfleri klavye duzeninden bagimsiz yazar. Satir sonu ve sekme gercek tustur, diger denetim karakterleri atilir.
    fn text(&mut self, t: &str) {
        for c in t.chars().take(crate::proto::MAX_TYPE) {
            let key = match c { '\n' => Some((0x0D, 0x1C)), '\t' => Some((0x09, 0x0F)), _ => None };
            if let Some((vk, scan)) = key {
                self.key(vk, scan, false, true);
                self.key(vk, scan, false, false);
            } else if !c.is_control() {
                for u in c.encode_utf16(&mut [0; 2]) {
                    for f in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
                        emit(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: *u, dwFlags: KEYEVENTF_UNICODE | f, ..Default::default() } } });
                    }
                }
            }
        }
    }

    fn button(&mut self, b: u8, down: bool) {
        let (d, u, data) = match b {
            0 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            1 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            2 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
            3 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
            4 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
            _ => return,
        };
        if !down && !self.buttons.remove(&b) {
            return;
        }
        if send((true, b as u16, 0, false), mouse(0, 0, data, if down { d } else { u }), down) && down {
            self.buttons.insert(b);
        }
    }

    fn key(&mut self, vk: u16, scan: u16, ext: bool, down: bool) {
        // Tarama kodu varken vk kullanilmaz; ayni tus iki kez izlenmesin.
        let vk = if scan != 0 { 0 } else { vk };
        if down {
            if self.keys.len() >= 64 {
                return;
            }
            // Ctrl+Shift+Esc: Windows, Gorev Yoneticisi'ni yonetici olarak acar ve uzaktaki fareyi ona sokmaz;
            // onde yonetici penceresi varken tuslari hic almaz. Kendimiz acinca ikisi de olmaz.
            if (scan, vk) == (1, 0) || (scan, vk) == (0, 0x1B) {
                let on = |v: &[u16], s: &[u16]| self.keys.iter().any(|k| if k.1 != 0 { s.contains(&k.1) } else { v.contains(&k.0) });
                if on(&[0x11, 0xA2, 0xA3], &[0x1D]) && on(&[0x10, 0xA0, 0xA1], &[0x2A, 0x36]) && !on(&[0x12, 0xA4, 0xA5, 0x5B, 0x5C], &[0x38, 0x5B, 0x5C]) {
                    crate::sys::task_manager();
                    return;
                }
            }
        } else if !self.keys.remove(&(vk, scan, ext)) {
            return;
        }
        let mut f = KEYBD_EVENT_FLAGS(0);
        if scan != 0 {
            f |= KEYEVENTF_SCANCODE;
        }
        if ext {
            f |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            f |= KEYEVENTF_KEYUP;
        }
        let i = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(if scan != 0 { 0 } else { vk }), wScan: scan, dwFlags: f, ..Default::default() } },
        };
        if send((false, vk, scan, ext), i, down) && down {
            self.keys.insert((vk, scan, ext));
        }
    }

    pub fn ctrl(&self) -> bool {
        self.keys.iter().any(|k| k.1 == 0x1D || (k.1 == 0 && k.0 == 0x11))
    }

    pub fn release_all(&mut self) {
        for (vk, s, e) in self.keys.clone() {
            self.key(vk, s, e, false);
        }
        for b in self.buttons.clone() {
            self.button(b, false);
        }
    }
}

// Baglanti nasil koparsa kopsun basili tus kalmasin.
impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
        if !retry() {
            // Oturum bitti ama yonetici penceresi hala onde: suresi dolana kadar dene.
            std::thread::spawn(|| while !retry() {
                std::thread::sleep(Duration::from_millis(250));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    thread_local! {
        /// Windows'un girdiyi almadigi an (yonetici penceresi onde).
        pub static REFUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Yonetici penceresi ondeyken birakilan, sonra yeniden basilan tus unutulmaz: engel kalkinca birakilir.
    #[test]
    fn refused_press_keeps_the_waiting_release() {
        let id = (false, 0, 0x4D, true);
        let waits = || STUCK.lock().unwrap().iter().filter(|x| x.0 == id).count();
        let mut j = Injector::default();
        j.key(0x27, 0x4D, true, true);
        REFUSE.set(true);
        j.key(0x27, 0x4D, true, false);
        assert_eq!(waits(), 1);
        j.key(0x27, 0x4D, true, true);
        assert!(waits() == 1 && !j.on(id));
        REFUSE.set(false);
        j.key(0x27, 0x4D, true, true);
        assert!(waits() == 0 && j.on(id));
        j.key(0x27, 0x4D, true, false);
        assert!(waits() == 0 && !j.on(id));
    }

    #[test]
    fn new_press_cancels_old_release() {
        let id = (false, 0, 0x1D, false);
        STUCK.lock().unwrap().push((id, Instant::now(), INPUT::default()));
        let mut j = Injector::default();
        j.key(0x11, 0x1D, false, true);
        assert!(j.ctrl() && !STUCK.lock().unwrap().iter().any(|x| x.0 == id));
        j.release_all();
        assert!(!j.ctrl());
    }

    #[test]
    fn task_manager_is_opened_not_typed() {
        let n = || crate::sys::TASKS.load(std::sync::atomic::Ordering::SeqCst);
        let was = n();
        // Once tarama kodlariyla (PC), sonra yalnizca sanal kodlarla.
        for k in [[(0x11, 0x1D), (0x10, 0x2A), (0x1B, 1)], [(0x11, 0), (0x10, 0), (0x1B, 0)]] {
            let mut j = Injector::default();
            k.iter().for_each(|k| j.key(k.0, k.1, false, true));
            assert_eq!(j.keys.len(), 2, "Esc ayrica yazildi");
            k.iter().rev().for_each(|k| j.key(k.0, k.1, false, false));
            assert!(j.keys.is_empty());
        }
        assert_eq!(n(), was + 2);
        // Yalnizca Ctrl+Esc ya da Esc siradan tustur.
        let mut j = Injector::default();
        j.key(0x1B, 1, false, true);
        j.key(0x1B, 1, false, false);
        j.key(0x11, 0x1D, false, true);
        j.key(0x1B, 1, false, true);
        assert!(j.keys.len() == 2 && n() == was + 2);
    }

    /// Telefonun "bas ve birak"i oyunun gorebilecegi kadar surer; gercek klavye hic bekletilmez.
    #[test]
    fn quick_taps_are_long_enough_to_be_seen() {
        let m = Monitor { x: 0, y: 0, w: 1920, h: 1080, handle: 0, id: 0 };
        for f in [|down| ToHost::Key { vk: 0x71, scan: 0x3C, ext: false, down }, |down| ToHost::Button { button: 0, down }] {
            let mut j = Injector::default();
            assert!(j.early(&f(true)).is_zero());
            j.apply(&f(true), &m);
            let w = j.early(&f(false));
            assert!(w > Duration::from_millis(25) && w <= HOLD, "{w:?}");
            assert!(j.early(&f(true)).is_zero(), "basili tutma tekrarlari beklemez");
            std::thread::sleep(HOLD);
            j.apply(&f(true), &m); // yineleme birakmayi geciktirmez
            assert!(j.early(&f(false)).is_zero());
            j.apply(&f(false), &m);
            assert!(!j.early(&f(true)).is_zero() && j.early(&ToHost::MouseMove { x: 0, y: 0 }).is_zero());
        }
    }

    #[test]
    fn short_text_becomes_real_keys() {
        let l = typed("12\n");
        let t = l.iter().map(|m| match m { ToHost::Key { vk, scan, down, .. } => format!("{vk:x}:{scan}{}", if *down { '+' } else { '-' }), ToHost::Text(t) => format!("{t:?}"), _ => unreachable!() }).collect::<Vec<_>>();
        // Kullanici o an Shift'e basiyorsa yazi oldugu gibi kalir.
        assert!(t == ["31:2+", "32:3+", "31:2-", "d:28+", "32:3-", "d:28-"] || t == ["\"12\\n\""], "{t:?}");
        assert!(matches!(&typed("€😀")[..], [ToHost::Text(t)] if t == "€😀"));
        assert!(matches!(&typed(&"1".repeat(TYPED + 1))[..], [ToHost::Text(_)]));
        // Basilan tuslardan yazi aynen cikar. Her tus bir kez basilir, bir kez birakilir; en cok iki harf ust uste biner.
        // (i harfinin tusu klavye duzenine gore degisir, o yuzden orneklerde yok.)
        for s in ["aab", "aAbB", "AB", "a😀b", "Elma 11!", "sElAm\n", "toplantu saat 15"] {
            let (mut on, mut back) = (HashSet::new(), String::new());
            for m in typed(s) {
                let (vk, scan, down) = match m { ToHost::Key { vk, scan, down, .. } => (vk, scan, down), ToHost::Text(t) => { assert!(on.is_empty(), "{s}"); back += &t; continue } _ => unreachable!() };
                assert!(if down { on.insert(scan) } else { on.remove(&scan) }, "{s}: {scan}");
                if down && scan != 0x2A {
                    let c = if vk == 0x0D { '\n' } else { vk as u8 as char };
                    back.push(if on.contains(&0x2A) { c } else { c.to_ascii_lowercase() });
                }
                assert!(on.iter().filter(|x| **x != 0x2A).count() <= 2);
            }
            assert!(on.is_empty() && back == s, "{s} -> {back}");
        }
        // Sira: sonraki harfe onceki kalkmadan basilir; ayni harf ve Shift degisimi onceki kalkinca.
        let seq = |s: &str| typed(s).iter().map(|m| match m { ToHost::Key { vk, down, .. } => format!("{}{}", if *vk == 0x10 { '^' } else { *vk as u8 as char }, if *down { '+' } else { '-' }), ToHost::Text(t) => format!("\"{t}"), _ => unreachable!() }).collect::<Vec<_>>().join(" ");
        for (s, want) in [("abc", "A+ B+ A- C+ B- C-"), ("aab", "A+ A- A+ B+ A- B-"), ("aA", "A+ A- ^+ A+ A- ^-"), ("AB", "^+ A+ B+ A- B- ^-")] {
            let t = seq(s);
            assert!(t == want || t == format!("\"{s}"), "{t}"); // Shift ya da CapsLock acikken oldugu gibi kalir
        }
        assert!(typed("").is_empty() || matches!(&typed("")[..], [ToHost::Text(_)]));
    }

    #[test]
    fn mapping_covers_second_monitor() {
        let m = Monitor { x: -1920, y: 0, w: 1920, h: 1080, handle: 0, id: 0 };
        let v = (-1920, 0, 3840, 1080);
        assert!(to_virtual(&m, v, 0, 0).0 < 40);
        let (x, y) = to_virtual(&m, v, 65535, 65535);
        assert!((32700..32768).contains(&x), "{x}");
        assert!(y > 65400);
    }
}
