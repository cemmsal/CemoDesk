//! Uzaktaki kisi, fare izni varken CemoDesk'in kendi dugmelerine (Kabul et, Yetkiler, Ayarlar) basamaz.
//! Windows her girdinin gercek aygittan mi, bir programdan mi geldigini soyler; biri bagliyken
//! programdan gelenler CemoDesk penceresine ulasmadan atilir.
//! Sinir: PC'nin tamamini kullanabilen biri baska programlarla yine zarar verebilir. Asil koruma fare iznidir.
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering::SeqCst}};
use std::time::{Duration, Instant};
use windows::Win32::UI::{Input::*, WindowsAndMessaging::MSG};

static ACTIVE: AtomicUsize = AtomicUsize::new(0);
/// Baglanti biterken yolda kalan tiklamalar da sayilsin.
static UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Yasadigi surece bu PC'ye biri bagli.
pub struct Remote;

impl Remote {
    pub fn new() -> Self {
        ACTIVE.fetch_add(1, SeqCst);
        Self
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        *UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + Duration::from_secs(2));
        ACTIVE.fetch_sub(1, SeqCst);
    }
}

fn active() -> bool {
    ACTIVE.load(SeqCst) > 0 || UNTIL.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t > Instant::now())
}

/// Tus, tiklama, tekerlek ve dokunma. Fare hareketi ile baslik cubugu (tasi, kucult) serbest.
fn matters(msg: u32) -> bool {
    matches!(msg, 0x100..=0x109 | 0x201..=0x20E | 0x240 | 0x241..=0x257)
}

/// Okunan son iletinin kaynagi gercek bir aygit mi?
pub fn from_device() -> bool {
    let mut s = INPUT_MESSAGE_SOURCE::default();
    unsafe { GetCurrentInputMessageSource(&mut s) }.is_ok() && matches!(s.originId, IMO_HARDWARE | IMO_SYSTEM)
}

/// Pencere dongusu her iletide sorar. true: ileti atilir.
pub fn drops(m: &MSG) -> bool {
    matters(m.message) && active() && !from_device()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}}, core::w};

    #[test]
    fn only_clicks_and_keys() {
        for m in [WM_KEYDOWN, WM_CHAR, WM_SYSKEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_XBUTTONDOWN, WM_MOUSEWHEEL, WM_POINTERDOWN, WM_TOUCH] {
            assert!(matters(m), "{m:x}");
        }
        for m in [WM_MOUSEMOVE, WM_PAINT, WM_TIMER, WM_NCLBUTTONDOWN, WM_CLOSE, WM_SIZE] {
            assert!(!matters(m), "{m:x}");
        }
    }

    /// Gercek SendInput tiklamasi: imlecin altinda cok kisa sure kucuk bir pencere acilir, imlec oynamaz.
    #[test]
    #[ignore]
    fn injected_click_is_dropped() {
        unsafe extern "system" fn p(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        unsafe {
            crate::dpi_aware();
            let i = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(p), hInstance: i.into(), lpszClassName: w!("CemotexGirdiTesti"), ..Default::default() });
            let mut at = POINT::default();
            GetCursorPos(&mut at).unwrap();
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("CemotexGirdiTesti"), w!(""), WS_POPUP, at.x - 60, at.y - 60, 120, 120, None, None, Some(i.into()), None).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let click = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
            let run = |what: &str, act: &dyn Fn()| {
                let (t, mut got) = (Instant::now(), vec![]);
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
                act();
                while t.elapsed() < Duration::from_millis(400) && got.len() < 2 {
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        if matches!(m.message, WM_LBUTTONDOWN | WM_LBUTTONUP) {
                            got.push(drops(&m));
                        }
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                println!("{what}: {got:?}");
                got
            };
            // Tiklama yalnizca bizim pencereye gidebilir; ustte baska bir sey varsa hic tiklanmaz.
            let mine = || { let mut p = POINT::default(); GetCursorPos(&mut p).is_ok() && WindowFromPoint(p) == h };
            let send = || { assert!(mine(), "test penceresi imlecin altinda degil, tiklanmadi"); SendInput(&[click(MOUSEEVENTF_LEFTDOWN), click(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32); };
            let post = || { let _ = PostMessageW(Some(h), WM_LBUTTONDOWN, WPARAM(1), LPARAM(0)); let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(0)); };
            let free = run("kimse bagli degil", &send);
            let r = Remote::new();
            let (a, b) = (run("bagliyken SendInput", &send), run("bagliyken PostMessage", &post));
            drop(r);
            let _ = DestroyWindow(h);
            assert_eq!(free, [false, false], "bagli kimse yokken engellenmemeli");
            assert_eq!((a, b), (vec![true, true], vec![true, true]));
        }
    }
}
