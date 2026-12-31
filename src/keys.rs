//! Alt+Tab, Windows tusu, Ctrl+Esc: Windows bunlari pencereye vermez, once kendisi kullanir.
//! Uzak ekran ondeyken (ve yalnizca o sirada) yakalanip karsiya gonderilir. Hicbir tus kaydedilmez.
use crate::proto::ToHost;
use std::sync::{Mutex, atomic::{AtomicIsize, Ordering::SeqCst}};
use windows::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
};

/// CemoDesk penceresi: baska pencere ondeyken hicbir tusa dokunulmaz.
pub static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Basilisi yakalanan tuslar; bu PC onlari hic gormedi, birakilisi da gormemeli.
static HELD: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Tus karsiya mi gitsin? `local`: bu PC tusu zaten basili biliyor, birakilisini da o gormeli.
fn take(held: &mut Vec<u32>, vk: u32, down: bool, ctrl: bool, local: bool) -> bool {
    let i = held.iter().position(|k| *k == vk);
    if !down {
        return i.map(|i| held.swap_remove(i)).is_some();
    }
    if i.is_some() {
        return true; // karsida basili: tekrari da oraya
    }
    // Shift, Ctrl ve AltGr normal yoldan gider (AltGr sahte bir Ctrl da uretir).
    if local || matches!(vk, 0x10..=0x12 | 0xA0..=0xA3 | 0xA5) {
        return false;
    }
    let lead = |k: u32| matches!(k, 0xA4 | 0x5B | 0x5C); // sol Alt, Windows tuslari
    // Alt/Windows basiliyken gelen her tus ayni yoldan gitsin ki sira bozulmasin.
    let yes = lead(vk) || held.iter().any(|k| lead(*k)) || (vk == 0x1B && ctrl);
    if yes {
        held.push(vk);
    }
    yes
}

unsafe extern "system" fn hook(n: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if n == HC_ACTION as i32 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let ours = crate::keys_on() && unsafe { GetForegroundWindow() }.0 as isize == WINDOW.load(SeqCst);
        let is = |v: u32| unsafe { GetAsyncKeyState(v as i32) } < 0;
        if (ours || !down) && take(&mut HELD.lock().unwrap_or_else(|e| e.into_inner()), k.vkCode, down, is(0x11), is(k.vkCode)) {
            crate::to_remote(ToHost::Key { vk: k.vkCode as u16, scan: (k.scanCode & 0xff) as u16, ext: k.flags.contains(LLKHF_EXTENDED), down });
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, n, wp, lp) }
}

/// Yasadigi surece kisayollar yakalanir. Ayri is parcacigi: goruntu cizimi klavyeyi bekletmesin.
pub struct Grab(u32, Option<std::thread::JoinHandle<()>>);

impl Grab {
    pub fn new() -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || unsafe {
            HELD.lock().unwrap_or_else(|e| e.into_inner()).clear();
            let mut m = MSG::default();
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // mesaj kuyrugu olussun
            let h = GetModuleHandleW(None).and_then(|i| SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(i.into()), 0));
            let _ = tx.send(h.is_ok().then(|| GetCurrentThreadId()));
            if let Ok(h) = h {
                while GetMessageW(&mut m, None, 0, 0).0 > 0 {}
                let _ = UnhookWindowsHookEx(h);
            }
        });
        rx.recv().ok().flatten().map(|id| Grab(id, Some(t)))
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        if unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok() && let Some(t) = self.1.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALT: u32 = 0xA4;
    const TAB: u32 = 9;

    #[test]
    fn alt_tab_goes_far_and_plain_keys_stay() {
        let mut h = Vec::new();
        assert!(!take(&mut h, TAB, true, false, false) && !take(&mut h, TAB, false, false, false));
        assert!(take(&mut h, ALT, true, false, false));
        for _ in 0..3 {
            assert!(take(&mut h, TAB, true, false, false) && take(&mut h, TAB, false, false, false));
        }
        // Alt once birakilsa da Tab'in tekrari ve birakilisi yakalanir.
        assert!(take(&mut h, TAB, true, false, false) && take(&mut h, ALT, false, false, false) && take(&mut h, TAB, true, false, false) && take(&mut h, TAB, false, false, false));
        assert!(h.is_empty() && !take(&mut h, 0x41, true, false, false));
    }

    #[test]
    fn locally_held_keys_are_left_alone() {
        let mut h = Vec::new();
        // Pencereye Alt+Tab ile gelindi: Alt bu PC'de basili, tekrari da birakilisi da burada kalir.
        assert!(!take(&mut h, ALT, true, false, true) && !take(&mut h, ALT, false, false, true));
        // Ctrl, AltGr yakalanmaz; Ctrl+Esc ve Windows+E yakalanir.
        assert!(!take(&mut h, 0xA2, true, false, false) && !take(&mut h, 0xA5, true, true, false));
        assert!(!take(&mut h, 0x1B, true, false, false) && take(&mut h, 0x1B, true, true, false) && take(&mut h, 0x1B, false, false, false));
        assert!(take(&mut h, 0x5B, true, false, false) && take(&mut h, 0x45, true, false, false));
    }

    #[test]
    fn hook_starts_and_stops() {
        for _ in 0..3 {
            let t = std::time::Instant::now();
            drop(Grab::new().expect("kanca kurulamadi"));
            assert!(t.elapsed().as_secs() < 2);
        }
    }
}
