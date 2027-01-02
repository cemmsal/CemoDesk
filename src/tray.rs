//! Saatin yanindaki simge. Pencerenin X'i programi kapatmaz, buraya indirir; tamamen kapatmak icin simgeden "Çıkış".
//! Simge konulamadiysa (Gezgin calismiyor) X eskisi gibi kapatir: gorunmeden calisan program kalmasin.
use crate::keys::WINDOW;
use std::sync::{OnceLock, atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering::SeqCst}};
use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, w},
};

const CLASS: PCWSTR = w!("CemoDeskTepsi");
const CLICK: u32 = WM_APP + 1;
/// Ikinci kez acilan kopya "pencereni goster" der. Yanit 1: gosterildi, 0: kapaniyorum.
const WAKE: u32 = WM_APP + 2;
const OPEN: usize = 1;
const EXIT: usize = 2;

static QUIT: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
/// Program acikken exe'ye yeniden tiklandi.
pub static CLICKED: AtomicBool = AtomicBool::new(false);
static HOME: AtomicIsize = AtomicIsize::new(0);
/// Pencere en az bir kez gizlendi: ilk seferinde kullaniciya nereye gittigi soylenir.
pub static HID: AtomicBool = AtomicBool::new(false);
/// Pencereyi isteyen son olay (1: sessiz, 2: onay). Tam gizlenirken gelen istek kacmasin.
static ASKED: AtomicU8 = AtomicU8::new(0);
type Closing = Box<dyn Fn() -> bool + Send + Sync>;
static CLOSING: OnceLock<Closing> = OnceLock::new();

fn main_window() -> HWND {
    HWND(WINDOW.load(SeqCst) as *mut _)
}

fn title(key: &str) -> HSTRING {
    HSTRING::from(format!("CemoDesk-{key}"))
}

/// `closing`: X'e basilinca once cagrilir; false ise pencere acik kalir (once baglanti kesildi).
pub fn start(key: &str, closing: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = CLOSING.set(Box::new(closing));
    let title = title(key);
    std::thread::spawn(move || unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&c);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, &title, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None) else { return };
        // Yonetici olarak acikken de normal yetkili Gezgin ve ikinci kopya ulasabilsin.
        for m in [CLICK, WAKE, restarted()] {
            let _ = ChangeWindowMessageFilterEx(h, m, MSGFLT_ALLOW, None);
        }
        HOME.store(h.0 as isize, SeqCst);
        add(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    });
}

/// Gezgin cokup yeniden acilinca butun simgeler silinir ve bu ileti yayinlanir.
fn restarted() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// Ana pencerenin is parcaciginda "goster ve one getir".
fn show_message() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("CemoDeskGoster")) })
}

fn data(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() }
}

fn put(to: &mut [u16], s: &str) {
    let n = to.len() - 1;
    to.iter_mut().zip(s.encode_utf16().take(n)).for_each(|(a, b)| *a = b);
}

fn add(h: HWND) {
    unsafe {
        let mut d = data(h);
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = CLICK;
        if let Ok(i) = GetModuleHandleW(None)
            && let Ok(icon) = LoadImageW(Some(i.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED) {
            d.hIcon = HICON(icon.0);
        }
        put(&mut d.szTip, "CemoDesk açık");
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(h)); // eskisi duruyorsa yenisi eklenemez
        // Oturum yeni acilirken Gezgin gec yanit verebilir.
        for _ in 0..10 {
            if Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
                return READY.store(true, SeqCst);
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
}

/// Ilk gizlenmede: program kapanmadi, nerede oldugu.
pub fn tell() {
    let mut d = data(HWND(HOME.load(SeqCst) as *mut _));
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_USER;
    put(&mut d.szInfoTitle, "CemoDesk arka planda açık");
    put(&mut d.szInfo, "Arkadaşların sana bağlanabilsin diye çalışmaya devam ediyor. Tamamen kapatmak için saatin yanındaki simgeye sağ tıkla, \"Çıkış\"ı seç.");
    unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
}

pub fn remove() {
    if READY.swap(false, SeqCst) {
        unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(HWND(HOME.load(SeqCst) as *mut _))); }
    }
}

/// Bundan sonra kapatma gercekten kapatir.
pub fn quitting() {
    QUIT.store(true, SeqCst);
}

/// Ana pencerenin X'i. true: ileti yutuldu, program calismaya devam ediyor.
fn on_close() -> bool {
    if QUIT.load(SeqCst) || !READY.load(SeqCst) {
        return false;
    }
    if CLOSING.get().is_none_or(|f| f()) {
        ASKED.store(0, SeqCst);
        HID.store(true, SeqCst);
        unsafe { let _ = ShowWindow(main_window(), SW_HIDE); }
        match ASKED.load(SeqCst) {
            0 => {}
            n => surface(n == 1),
        }
    }
    true
}

pub fn hidden() -> bool {
    let h = main_window();
    !h.is_invalid() && HID.load(SeqCst) && unsafe { !IsWindowVisible(h).as_bool() }
}

/// Pencere ekranda mi (gizli ya da kucultulmus degil)?
pub fn showing() -> bool {
    let h = main_window();
    !h.is_invalid() && unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() }
}

/// Windows ile acilis: pencere hic gorunmeden saatin yanina iner. eframe ilk kareden sonra pencereyi
/// gosterir, bu yuzden o ana kadar ortulu tutulur.
pub fn start_hidden() {
    use windows::Win32::Graphics::Dwm::*;
    let cloak = |on: bool| unsafe {
        let v = windows::core::BOOL::from(on);
        let _ = DwmSetWindowAttribute(main_window(), DWMWA_CLOAK, (&raw const v).cast(), 4);
    };
    cloak(true);
    std::thread::spawn(move || {
        let until = |sec: u64, ok: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            while !ok() && t.elapsed().as_secs() < sec {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            ok()
        };
        let seen = || unsafe { IsWindowVisible(main_window()).as_bool() };
        // Simge konamazsa program gorunmeden calismasin: pencere normal acilir.
        if until(20, &seen) && until(60, &|| READY.load(SeqCst)) && ASKED.load(SeqCst) == 0 {
            HID.store(true, SeqCst);
            unsafe { let _ = ShowWindowAsync(main_window(), SW_HIDE); }
            until(5, &|| !seen());
            // Gizlenirken gelen istek kacmasin.
            match ASKED.load(SeqCst) {
                0 => {}
                n => surface(n == 1),
            }
        }
        cloak(false);
    });
}

/// Ayni kimlikle acik kopya var mi? Penceresine dokunmaz.
pub fn running(key: &str) -> bool {
    unsafe { FindWindowW(CLASS, &title(key)).is_ok() }
}

/// Kullanici istedi: pencere one gelir. false: pencereye ulasilamadi.
fn open() -> bool {
    unsafe { PostMessageW(Some(main_window()), show_message(), WPARAM(0), LPARAM(0)).is_ok() }
}

/// Ana pencerenin iletileri. true: ileti burada bitti.
pub fn main_message(h: HWND, m: u32) -> bool {
    if m == WM_CLOSE {
        return on_close();
    }
    if m < 0xC000 || m != show_message() {
        return false;
    }
    unsafe {
        let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(h);
    }
    true
}

/// Onay gerekiyor: gizliyse gorunur olur ama oyunun onune gecip klavyeyi almaz.
/// `quiet`: yalnizca gorev cubuguna doner.
pub fn surface(quiet: bool) {
    ASKED.fetch_max(if quiet { 1 } else { 2 }, SeqCst);
    if hidden() {
        unsafe { let _ = ShowWindowAsync(main_window(), if quiet { SW_SHOWMINNOACTIVE } else { SW_SHOWNOACTIVATE }); }
    }
}

/// Ayni kimlikle acik kopya varsa onun penceresini one getirir. `clicked`: kullanici exe'ye tikladi; kendiliginden
/// yeniden acilan kopya boyle demez, yoksa acik kopya durmadan yonetici izni isterdi.
pub fn wake(key: &str, clicked: bool) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(CLASS, &title(key)) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let mut r = 0;
        SendMessageTimeoutW(h, WAKE, WPARAM(clicked as usize), LPARAM(0), SMTO_ABORTIFHUNG, 2000, Some(&mut r));
        r == 1
    }
}

fn menu(h: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, OPEN, w!("CemoDesk'i aç"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, EXIT, w!("Çıkış"));
        let _ = SetMenuDefaultItem(m, OPEN as u32, 0);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // One gecmeyen pencerenin menusu disari tiklayinca kapanmaz.
        let _ = SetForegroundWindow(h);
        let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, None, h, None);
        let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        CLICK => match lp.0 as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => _ = open(),
            WM_RBUTTONUP => menu(h),
            _ => {}
        },
        WM_COMMAND if wp.0 & 0xffff == OPEN => _ = open(),
        // Bu pencere yok olursa simge de ikinci acilis da calismaz.
        WM_CLOSE => {}
        WM_COMMAND if wp.0 & 0xffff == EXIT => {
            quitting();
            unsafe { let _ = PostMessageW(Some(main_window()), WM_CLOSE, WPARAM(0), LPARAM(0)); }
        }
        WAKE => {
            if QUIT.load(SeqCst) {
                return LRESULT(0);
            }
            if wp.0 == 1 {
                CLICKED.store(true, SeqCst);
            }
            return LRESULT(open() as isize);
        }
        _ if m == restarted() || m == WM_TIMER => unsafe {
            READY.store(false, SeqCst);
            add(h);
            if READY.load(SeqCst) {
                let _ = KillTimer(Some(h), 1);
            } else {
                // Simge yokken gizli kalirsa kullanici programa ulasamaz.
                surface(true);
                SetTimer(Some(h), 1, 30_000, None);
            }
        },
        _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
    }
    LRESULT(0)
}
