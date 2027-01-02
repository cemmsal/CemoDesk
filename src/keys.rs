//! Alt+Tab, Windows tusu, Ctrl+Esc: Windows bunlari pencereye vermez, once kendisi kullanir.
//! Uzak ekran ondeyken (ve yalnizca o sirada) yakalanip karsiya gonderilir. Hicbir tus kaydedilmez.
use crate::proto::ToHost;
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering::SeqCst}};
use windows::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
};

/// CemoDesk penceresi: baska pencere ondeyken hicbir tusa dokunulmaz.
pub static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Basilisi yakalanan tuslar; bu PC onlari hic gormedi, birakilisi da gormemeli.
static HELD: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// Sol Alt pencere yolundan karsiya gitti (yakalanamadan): ardindan gelen Tab yine karsiya gitmeli.
static ALT_FAR: AtomicBool = AtomicBool::new(false);
/// Yakalama acikken sol Alt pencere yolundan geldi. Bu ana kadar odak giderse sebebi Alt+Tab olabilir.
static ALT_TILL: Mutex<Option<Instant>> = Mutex::new(None);
/// Son Alt+Tab nereye gitti?
static LAST: AtomicU8 = AtomicU8::new(0);
pub const FAR: u8 = 1;
pub const HERE: u8 = 2;
/// Alt+Tab bu bilgisayarda kaldi, kullaniciya henuz soylenmedi.
static MISSED: AtomicBool = AtomicBool::new(false);
/// Page Up karsida ne olarak basili? 0: basili degil, 1: kendisi, 2: Tab. Birakilana kadar degismez.
static PAGE: AtomicU8 = AtomicU8::new(0);
/// Calisan kancanin is parcacigi.
static HOOKED: AtomicU32 = AtomicU32::new(0);
/// Kancayi bastan kur.
const AGAIN: u32 = WM_APP + 1;

/// Tus karsiya mi gitsin? `local`: bu PC tusu zaten basili biliyor, birakilisini da o gormeli.
/// `alt`: sol Alt bu PC'de basili, yani kacirildi; pencere degistiren tus yine de burada kalmasin.
fn take(held: &mut Vec<u32>, vk: u32, down: bool, ctrl: bool, alt: bool, local: bool) -> bool {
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
    let yes = lead(vk) || held.iter().any(|k| lead(*k)) || (vk == 0x1B && ctrl) || (alt && matches!(vk, 0x09 | 0x1B));
    if yes {
        held.push(vk);
    }
    yes
}

/// Alt + Page Up karsida Alt + Tab olur (Windows'un uzak masaustundeki gibi). Windows bu tusu kendine ayirmaz:
/// Alt+Tab yakalanamasa da pencereye gelir. Donen: gonderilecek tus; None: hicbir sey gitmesin.
fn page(held: &AtomicU8, vk: u16, ext: bool, down: bool, alt: bool) -> Option<bool> {
    if vk != 0x21 || !ext {
        return Some(false);
    }
    if !down {
        return Some(held.swap(0, SeqCst) == 2);
    }
    let was = held.load(SeqCst);
    if was == 2 && !alt {
        return None; // Alt birakildi, tus hala basili: karsiya bos yere Tab yazilmasin
    }
    let tab = was == 2 || was == 0 && alt;
    held.store(if tab { 2 } else { 1 }, SeqCst);
    Some(tab)
}

/// Tusu karsiya yollar. `alt`: yalnizca Alt basili (Ctrl ya da Windows tusu degil).
pub fn send(vk: u16, scan: u16, ext: bool, down: bool, alt: bool) {
    match page(&PAGE, vk, ext, down, alt) {
        Some(true) => crate::to_remote(ToHost::Key { vk: 9, scan: 0x0F, ext: false, down }),
        Some(false) => crate::to_remote(ToHost::Key { vk, scan, ext, down }),
        None => {}
    }
}

/// Pencere arka plana dustu. Yakalama acikken Alt+Tab yuzundense Windows tusu bize hic vermemis demektir.
pub fn left() {
    let alt = ALT_TILL.lock().unwrap_or_else(|e| e.into_inner()).take().is_some_and(|t| Instant::now() < t);
    if HOOKED.load(SeqCst) != 0 && alt && unsafe { GetAsyncKeyState(9) } != 0 {
        LAST.store(HERE, SeqCst);
        MISSED.store(true, SeqCst);
    }
}

/// Tab pencereye siradan bir tus gibi geldi: Windows onu Alt+Tab saymadi.
pub fn plain_tab() {
    unsafe { GetAsyncKeyState(9) }; // "basilmisti" izi silinsin
    *ALT_TILL.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn last() -> u8 {
    LAST.load(SeqCst)
}

/// Bir kez soylenir.
pub fn missed() -> bool {
    MISSED.swap(false, SeqCst)
}

unsafe extern "system" fn hook(n: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if n == HC_ACTION as i32 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let ours = crate::keys_on() && unsafe { GetForegroundWindow() }.0 as isize == WINDOW.load(SeqCst);
        let is = |v: u32| unsafe { GetAsyncKeyState(v as i32) } < 0;
        // AltGr sol Ctrl'yi de basili gosterir; AltGr+Tab bu PC'de de pencere degistirmez.
        let alt = is(0xA4) && !is(0xA5);
        let (took, only_alt) = {
            let mut h = HELD.lock().unwrap_or_else(|e| e.into_inner());
            let took = (ours || !down) && take(&mut h, k.vkCode, down, is(0x11), alt, is(k.vkCode));
            (took, (alt || h.contains(&0xA4)) && !is(0x11) && !h.iter().any(|k| matches!(k, 0x5B | 0x5C)))
        };
        if took {
            if down && alt && !ALT_FAR.swap(true, SeqCst) {
                crate::to_remote(ToHost::Key { vk: 0xA4, scan: 0x38, ext: false, down: true }); // Alt henuz gitmediyse Tab'dan once
            }
            if down && k.vkCode == 9 && only_alt {
                LAST.store(FAR, SeqCst);
            }
            send(k.vkCode as u16, (k.scanCode & 0xff) as u16, k.flags.contains(LLKHF_EXTENDED), down, only_alt);
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, n, wp, lp) }
}

/// Pencereye gelen sol Alt. Yakalama aciksa buraya hic gelmemeliydi: araya baska bir program girmis ya da
/// Windows yavas kaldigi icin kancayi birakmis demektir, hemen bastan kurulur.
pub fn seen_alt(down: bool) {
    // Hizli Alt+Tab'da pencere, Alt birakildiktan hemen sonra degisir.
    let till = Instant::now() + if down { Duration::from_secs(60) } else { Duration::from_millis(700) };
    let mut t = ALT_TILL.lock().unwrap_or_else(|e| e.into_inner());
    if down || t.is_some() {
        *t = Some(till);
    }
    drop(t);
    if !ALT_FAR.swap(down, SeqCst) && down {
        unsafe { _ = PostThreadMessageW(HOOKED.load(SeqCst), AGAIN, WPARAM(0), LPARAM(0)) }
    }
}

/// Karsida basili birakilan tuslar birakildi.
pub fn forget() {
    ALT_FAR.store(false, SeqCst);
    PAGE.store(0, SeqCst);
}

/// Yasadigi surece kisayollar yakalanir. Ayri is parcacigi: goruntu cizimi klavyeyi bekletmesin.
pub struct Grab(u32, Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Grab {
    pub fn new() -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let end = Arc::new(AtomicBool::new(false));
        let over = end.clone();
        let t = std::thread::spawn(move || unsafe {
            HELD.lock().unwrap_or_else(|e| e.into_inner()).clear();
            ALT_FAR.store(false, SeqCst); // PAGE kalir: basili Page Up pencere yolundan, basildigi gibi birakilir
            // Bilgisayar doluyken gec kalan kancayi Windows sessizce birakir.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let mut m = MSG::default();
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // mesaj kuyrugu olussun
            let set = || GetModuleHandleW(None).and_then(|i| SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(i.into()), 0));
            // Son kurulan kanca tusu ilk gorur ve birakilmis kanca ancak bastan kurularak fark edilir: saniyede bir yenilenir.
            // Kapanisin bir saniyeyi gecmemesi de buna bagli: saat kurulamazsa kanca da kurulmaz.
            let timer = SetTimer(None, 0, 1000, None);
            let h = if timer == 0 { Err(windows::core::Error::from_thread()) } else { set() };
            let me = GetCurrentThreadId();
            let _ = tx.send(h.is_ok().then_some(me));
            if let Ok(mut h) = h {
                HOOKED.store(me, SeqCst);
                while GetMessageW(&mut m, None, 0, 0).0 > 0 && !over.load(SeqCst) {
                    if matches!(m.message, WM_TIMER | AGAIN) && let Ok(new) = set() {
                        let _ = UnhookWindowsHookEx(std::mem::replace(&mut h, new));
                    }
                }
                let _ = KillTimer(None, timer);
                let _ = UnhookWindowsHookEx(h);
                let _ = HOOKED.compare_exchange(me, 0, SeqCst, SeqCst);
            }
        });
        rx.recv().ok().flatten().map(|id| Grab(id, end, Some(t)))
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        // Mesaj ulasmasa da kanca bir saniye icinde kendisi biter; iki kanca ust uste kalmaz.
        self.1.store(true, SeqCst);
        unsafe { _ = PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) }
        if let Some(t) = self.2.take() {
            let _ = t.join();
        }
    }
}

/// Ortak durumu kullanan testler sirayla calissin.
#[cfg(test)]
pub static ONE_TEST: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    const ALT: u32 = 0xA4;
    const TAB: u32 = 9;

    #[test]
    fn alt_tab_goes_far_and_plain_keys_stay() {
        let mut h = Vec::new();
        assert!(!take(&mut h, TAB, true, false, false, false) && !take(&mut h, TAB, false, false, false, false));
        assert!(take(&mut h, ALT, true, false, false, false));
        for _ in 0..3 {
            assert!(take(&mut h, TAB, true, false, false, false) && take(&mut h, TAB, false, false, false, false));
        }
        // Alt once birakilsa da Tab'in tekrari ve birakilisi yakalanir.
        assert!(take(&mut h, TAB, true, false, false, false) && take(&mut h, ALT, false, false, false, false) && take(&mut h, TAB, true, false, false, false) && take(&mut h, TAB, false, false, false, false));
        assert!(h.is_empty() && !take(&mut h, 0x41, true, false, false, false));
    }

    #[test]
    fn locally_held_keys_are_left_alone() {
        let mut h = Vec::new();
        // Pencereye Alt+Tab ile gelindi: Alt bu PC'de basili, tekrari da birakilisi da burada kalir.
        assert!(!take(&mut h, ALT, true, false, false, true) && !take(&mut h, ALT, false, false, false, true));
        // Ctrl, AltGr yakalanmaz; Ctrl+Esc ve Windows+E yakalanir.
        assert!(!take(&mut h, 0xA2, true, false, false, false) && !take(&mut h, 0xA5, true, true, false, false));
        assert!(!take(&mut h, 0x1B, true, false, false, false) && take(&mut h, 0x1B, true, true, false, false) && take(&mut h, 0x1B, false, false, false, false));
        assert!(take(&mut h, 0x5B, true, false, false, false) && take(&mut h, 0x45, true, false, false, false));
    }

    #[test]
    fn tab_is_still_caught_after_a_missed_alt() {
        let mut h = Vec::new();
        // Alt kacirildi, bu PC basili biliyor: Tab ve Esc yine karsiya, Alt'in birakilisi bu PC'ye, harf normal yoldan.
        assert!(take(&mut h, TAB, true, false, true, false) && take(&mut h, TAB, false, false, true, false));
        assert!(take(&mut h, 0x1B, true, false, true, false) && take(&mut h, 0x1B, false, false, true, false));
        assert!(!take(&mut h, 0x46, true, false, true, false) && !take(&mut h, ALT, false, false, true, true) && h.is_empty());
    }

    #[test]
    fn page_up_becomes_tab_only_with_alt() {
        let h = AtomicU8::new(0);
        assert_eq!(page(&h, 0x21, true, true, false), Some(false), "tek basina Page Up kendisi gider");
        assert_eq!(page(&h, 0x21, true, false, false), Some(false));
        // Alt basiliyken Tab olur; Alt once birakilsa da birakilisi Tab'in birakilisidir, arada Tab yazilmaz.
        assert_eq!((page(&h, 0x21, true, true, true), page(&h, 0x21, true, true, true)), (Some(true), Some(true)));
        assert_eq!((page(&h, 0x21, true, true, false), page(&h, 0x21, true, false, false)), (None, Some(true)));
        assert_eq!(page(&h, 0x21, true, false, true), Some(false), "durum temizlendi");
        // Page Up basiliyken Alt'a basildi: birakilana kadar Page Up kalir, karsida takilmaz.
        assert_eq!((page(&h, 0x21, true, true, false), page(&h, 0x21, true, true, true), page(&h, 0x21, true, false, true)), (Some(false), Some(false), Some(false)));
        // Sayi takimindaki 9 (Alt + sayi ile harf yazma) ve baska tuslar degismez.
        assert_eq!((page(&h, 0x21, false, true, true), page(&h, 0x41, true, true, true)), (Some(false), Some(false)));
    }

    #[test]
    fn hook_starts_and_stops() {
        let _one = ONE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..3 {
            let t = std::time::Instant::now();
            drop(Grab::new().expect("kanca kurulamadi"));
            assert!(t.elapsed().as_secs() < 2);
        }
    }

    /// Gercek Alt+Tab: yakalanmazsa bu PC'de pencere degisir. Pencere acmaz, ondeki pencereyi bizimki sayar.
    #[test]
    #[ignore]
    fn real_alt_tab_is_caught() {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let front = unsafe { GetForegroundWindow() };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::test_remote(Some(tx));
        WINDOW.store(front.0 as isize, SeqCst);
        let g = Grab::new().expect("kanca kurulamadi");
        std::thread::sleep(std::time::Duration::from_millis(2300)); // bu arada iki kez yenilendi
        let hit = |vk: u16, up: bool| {
            let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() };
            unsafe { SendInput(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }], size_of::<INPUT>() as i32) };
            std::thread::sleep(std::time::Duration::from_millis(40));
        };
        for (vk, up) in [(0xA4, false), (9, false), (9, true), (0xA4, true)] { hit(vk, up) }
        let n = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        drop(g);
        crate::test_remote(None);
        println!("karsiya giden: {n:?}");
        assert_eq!(unsafe { GetForegroundWindow() }, front, "pencere degisti");
        assert_eq!(n.len(), 4, "tuslar yakalanmadi");
    }
}
