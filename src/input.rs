//! Uzaktan gelen fare/klavyeyi bu PC'de uygular. Yalnizca kontrol izni varken cagrilir.
use crate::{capture::Monitor, proto::ToHost};
use std::{collections::HashSet, sync::Mutex, time::{Duration, Instant}};
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

#[derive(Default)]
pub struct Injector {
    keys: HashSet<(u16, u16, bool)>,
    buttons: HashSet<u8>,
}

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
        true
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

/// Birakma olayi gercekten yerine ulasti mi? Yonetici penceresi ondeyken Windows sessizce yutar.
fn release(i: INPUT) -> bool {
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
        q.retain(|x| !release(x.2));
    }
    q.is_empty()
}

/// false: Windows basmayi almadi, tus basili sayilmaz.
fn send(id: Id, i: INPUT, down: bool) -> bool {
    let mut q = STUCK.lock().unwrap_or_else(|e| e.into_inner());
    q.retain(|x| x.0 != id);
    if down {
        return emit(i);
    }
    if !release(i) {
        q.push((id, Instant::now(), i));
    }
    true
}

impl Injector {
    pub fn apply(&mut self, m: &ToHost, mon: &Monitor) {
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
    fn mapping_covers_second_monitor() {
        let m = Monitor { x: -1920, y: 0, w: 1920, h: 1080, handle: 0, id: 0 };
        let v = (-1920, 0, 3840, 1080);
        assert!(to_virtual(&m, v, 0, 0).0 < 40);
        let (x, y) = to_virtual(&m, v, 65535, 65535);
        assert!((32700..32768).contains(&x), "{x}");
        assert!(y > 65400);
    }
}
