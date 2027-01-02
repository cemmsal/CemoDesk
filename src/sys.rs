//! Yonetici yetkisi ve Windows'un kullaniciya bagli sifrelemesi (DPAPI).
use anyhow::{Result, anyhow, bail};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Cryptography::*, *},
        System::Threading::*,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
    core::{HSTRING, w},
};

fn token_elevated(p: HANDLE) -> windows::core::Result<bool> {
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(p, TOKEN_QUERY, &mut t)?;
        let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0);
        let r = GetTokenInformation(t, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        let _ = CloseHandle(t);
        r.map(|_| e.TokenIsElevated != 0)
    }
}

/// Takma adin yaninda gorunen, CemoDesk'te degistirilemeyen ad: Windows kullanici adi.
pub fn pc_name() -> &'static str {
    static N: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    #[cfg(feature = "onizleme")]
    if let Ok(p) = std::env::var("CEMOTEX_PC") {
        return N.get_or_init(|| p);
    }
    N.get_or_init(|| unsafe {
        let (mut b, mut n) = ([0u16; 257], 257u32);
        let ok = windows::Win32::System::WindowsProgramming::GetUserNameW(Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n).is_ok();
        if ok { String::from_utf16_lossy(&b[..n.saturating_sub(1) as usize]) } else { "PC".into() }
    })
}

/// Program klasorune (or. Indirilenler) konmus sahte bir DLL yuklenmesin: Windows dosyalari yalnizca System32'den alinir.
/// Acilista baglananlar icin `_load_config_used` (DependentLoadFlags; 148 bayttan kisaysa Windows yok sayiyor), sonradan yuklenenler icin `harden`.
/// Windows'un kendi parcalarinin istedikleri icin manifestteki liste (build.rs).
#[repr(C, align(8))]
pub struct LoadConfig { size: u32, a: [u32; 5], b: [u64; 6], heap: u32, csd: u16, dependent: u16, c: [u64; 30] }
#[unsafe(no_mangle)]
#[used]
pub static _load_config_used: LoadConfig = LoadConfig { size: size_of::<LoadConfig>() as u32, a: [0; 5], b: [0; 6], heap: 0, csd: 0, dependent: 0x800, c: [0; 30] };

pub fn harden() {
    use windows::{Win32::System::LibraryLoader::*, core::w};
    unsafe {
        // Korunamiyorsa acilma: yanindaki sahte dosya calisabilirdi. Windows 10'da basarisiz olmaz.
        if SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS).is_err() {
            std::process::exit(3);
        }
        let _ = SetDllDirectoryW(w!("")); // calisma klasoru de aranmaz
    }
}

/// Tus su an basili mi (sesli konusmanin "basinca konus" tusu)?
pub fn pressed(vk: u16) -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) < 0 }
}

pub fn elevated() -> bool {
    static E: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *E.get_or_init(|| token_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false))
}

/// Yonetici olarak acildi ama ayni kullanicinin bir de normal yetkisi var. UAC kapaliysa boyle bir ayrim yoktur.
pub fn raised() -> bool {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return elevated();
        }
        let (mut e, mut n) = (TOKEN_ELEVATION_TYPE::default(), 0);
        let r = GetTokenInformation(t, TokenElevationType, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION_TYPE>() as u32, &mut n);
        let _ = CloseHandle(t);
        if r.is_ok() { e == TokenElevationTypeFull } else { elevated() }
    }
}

/// Normal yetkiyle yeniden acar (Gezgin uzerinden). true: bu kopya kapanmali.
pub fn restart_as_user() -> bool {
    let (Ok(exe), Some(win)) = (std::env::current_exe(), std::env::var_os("WINDIR")) else { return false };
    std::process::Command::new(std::path::Path::new(&win).join("explorer.exe")).arg(exe).spawn().is_ok()
}

/// UAC izin penceresi ya da kilit ekrani: Windows'un ayri, korumali masaustu.
pub fn secure_desktop() -> bool {
    use windows::Win32::System::StationsAndDesktops::*;
    unsafe {
        let Ok(d) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return true };
        let (mut name, mut n) = ([0u16; 64], 0);
        let r = GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, Some(name.as_mut_ptr().cast()), 128, Some(&mut n));
        let _ = CloseDesktop(d);
        let s = String::from_utf16_lossy(&name);
        r.is_ok() && !s.trim_end_matches('\0').eq_ignore_ascii_case("default")
    }
}

/// 0: girdi calisir, 1: yonetici penceresi onde, 2: korumali masaustu.
pub fn block_state() -> u8 {
    if secure_desktop() { 2 } else { input_blocked() as u8 }
}

#[cfg(test)]
pub static TASKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Gorev Yoneticisi'ni yonetici izni istemeden acar: kontrol izni olan kisi onu kullanabilsin.
/// Boyle acilinca yonetici yetkili programlari kapatamaz; CemoDesk yoneticiyse o da oyle acilir.
#[cfg(test)]
pub fn task_manager() {
    TASKS.fetch_add(1, SeqCst);
}
#[cfg(not(test))]
pub fn task_manager() {
    use std::time::{Duration, Instant};
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if l.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
        return; // tus basili tutulunca yeniden yeniden acilmasin
    }
    *l = Some(Instant::now());
    drop(l);
    std::thread::spawn(|| unsafe {
        let mut b = [0u16; 260];
        let n = GetSystemDirectoryW(Some(&mut b)) as usize;
        if n == 0 || n >= b.len() {
            return;
        }
        let dir = std::path::PathBuf::from(String::from_utf16_lossy(&b[..n]));
        let mut c = std::process::Command::new(dir.join("Taskmgr.exe"));
        if !elevated() {
            c.env("__COMPAT_LAYER", "RunAsInvoker");
        }
        if c.current_dir(&dir).spawn().is_err() {
            return;
        }
        // Oyunun ya da baska pencerenin arkasinda acilmasin.
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(100));
            let Ok(h) = FindWindowW(w!("TaskManagerWindow"), None) else { continue };
            if !IsWindowVisible(h).as_bool() {
                continue;
            }
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            // "Her zaman ustte" secilmisse oyle kalsin.
            if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                for z in [HWND_TOPMOST, HWND_NOTOPMOST] {
                    let _ = SetWindowPos(h, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            let _ = SetForegroundWindow(h);
            return;
        }
    });
}

/// Ondeki pencere yonetici yetkili ve biz degiliz: Windows fare/klavyemizi engeller.
pub fn input_blocked() -> bool {
    if elevated() {
        return false;
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let r = token_elevated(p);
        let _ = CloseHandle(p);
        match r {
            Ok(e) => e,
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

/// Onde CemoDesk'in kendi penceresi mi var? Uzaktaki kisi ona basamaz (bkz. guard.rs).
pub fn own_front() -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// Windows'un izin penceresini acar. true: yeni kopya basladi, bu kopya kapanmali.
pub fn restart_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let r = unsafe { ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), w!("--bekle"), None, SW_SHOWNORMAL) };
    r.0 as isize > 32
}

const TAG: &str = "dpapi:";

/// Yalnizca bu Windows kullanicisi geri acabilir.
pub fn protect(s: &str) -> Result<String> {
    Ok(format!("{TAG}{}", crypt(s.as_bytes(), true)?.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// Eski surumun duz metin ayarini da kabul eder.
pub fn unprotect(s: &str) -> Result<String> {
    let Some(h) = s.strip_prefix(TAG) else { return Ok(s.into()) };
    if h.len() % 2 != 0 || !h.is_ascii() {
        bail!("bozuk kayit");
    }
    let b = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16)).collect::<Result<Vec<_>, _>>()?;
    Ok(String::from_utf8(crypt(&b, false)?)?)
}

fn crypt(data: &[u8], enc: bool) -> Result<Vec<u8>> {
    let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut o = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if enc {
            CryptProtectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o)?;
        } else {
            CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o)?;
        }
        if o.pbData.is_null() {
            return Err(anyhow!("dpapi"));
        }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(o.pbData.cast())));
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Derleyici ya da baglayici degisince koruma sessizce kaybolmasin: calisan dosyanin basligi okunur.
    #[test]
    fn exe_loads_dlls_only_from_system() {
        let b = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let u = |o: usize, n: usize| (0..n).fold(0usize, |a, i| a | (b[o + i] as usize) << (8 * i));
        let pe = u(0x3c, 4);
        let opt = pe + 24;
        assert_eq!(u(opt, 2), 0x20b);
        let secs = opt + u(pe + 20, 2);
        let off = |rva: usize| (0..u(pe + 6, 2)).map(|i| secs + i * 40).find(|s| (u(s + 12, 4)..u(s + 12, 4) + u(s + 16, 4)).contains(&rva)).map(|s| rva - u(s + 12, 4) + u(s + 20, 4)).expect("baslik yok");
        let at = off(u(opt + 112 + 10 * 8, 4));
        assert!(u(at, 4) >= 148 && u(at + 78, 2) == 0x800, "boy {} bayrak {:x}", u(at, 4), u(at + 78, 2));
    }
    #[test]
    fn dpapi_roundtrip() {
        let p = protect("gizli ğ").unwrap();
        assert!(!p.contains("gizli"));
        assert_eq!(unprotect(&p).unwrap(), "gizli ğ");
        assert_eq!(unprotect("duz").unwrap(), "duz");
        assert!(unprotect("dpapi:00ff").is_err());
        println!("yonetici: {}, durum: {}", elevated(), block_state());
        assert!(!secure_desktop());
    }
}

/// Pencere ekran yakalamada hic gorunmesin (kendi yayinimiz dahil). Eski Windows'ta siyah gorunur.
pub fn hide_from_capture(h: windows::Win32::Foundation::HWND, on: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        if on {
            SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE).is_ok() || SetWindowDisplayAffinity(h, WDA_MONITOR).is_ok()
        } else {
            SetWindowDisplayAffinity(h, WDA_NONE).is_ok()
        }
    }
}

/// Baslik cubugu tema degisince ancak pencere one gelip gidince boyanir; hemen yenilenir.
pub fn repaint_title(h: windows::Win32::Foundation::HWND) {
    use windows::Win32::{Foundation::{LPARAM, WPARAM}, UI::WindowsAndMessaging::*};
    unsafe {
        let front = GetForegroundWindow() == h;
        for on in [!front, front] {
            DefWindowProcW(h, WM_NCACTIVATE, WPARAM(on as usize), LPARAM(0));
        }
    }
}

/// Mesaj sesi ve baglanti sesleri acik mi (Ayarlar).
pub static PLING: AtomicBool = AtomicBool::new(true);
pub static LINK_TONE: AtomicBool = AtomicBool::new(true);
pub static ASK_TONE: AtomicBool = AtomicBool::new(true);

/// CemoDesk'in kendi sesleri: programin icinde uretilir, hazir ses dosyasi kullanilmaz.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone { Message, Join, Leave, Knock, Ask }

impl Tone {
    /// (baslangic sn, Hz) notalari ve toplam sure.
    fn notes(self) -> (&'static [(f32, f32)], f32) {
        match self {
            Self::Message => (&[(0.0, 392.0), (0.11, 523.25)], 0.5),
            Self::Join => (&[(0.0, 329.63), (0.12, 440.0), (0.24, 587.33)], 0.7),
            Self::Leave => (&[(0.0, 440.0), (0.16, 293.66)], 0.65),
            // Kapi calar gibi iki esit nota, sonra daha tiz biri.
            Self::Knock => (&[(0.0, 523.25), (0.15, 523.25), (0.32, 698.46)], 0.8),
            // Soru gibi: yukselir, biraz iner.
            Self::Ask => (&[(0.0, 392.0), (0.14, 587.33), (0.28, 493.88)], 0.75),
        }
    }

    /// 16 bit mono WAV.
    fn wav(self) -> Vec<u8> {
        const RATE: u32 = 44_100;
        let (notes, long) = self.notes();
        let note = |t: f32, hz: f32| {
            if t < 0.0 { return 0.0 }
            let w = std::f32::consts::TAU * hz * t;
            // 6 ms'de yumusakca baslar (tik sesi olmaz), sonra soner.
            (t / 0.006).min(1.0) * (-t * 13.0).exp() * (w.sin() + 0.18 * (-t * 30.0).exp() * (2.0 * w).sin())
        };
        let n = (RATE as f32 * long) as usize;
        let pcm = (0..n).flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let end = ((n - i) as f32 / RATE as f32 / 0.03).min(1.0);
            ((notes.iter().map(|&(at, hz)| note(t - at, hz)).sum::<f32>() * 0.2 * end * 32767.0) as i16).to_le_bytes()
        }).collect::<Vec<u8>>();
        let mut w = Vec::with_capacity(44 + pcm.len());
        w.extend(b"RIFF");
        w.extend((36 + pcm.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend([1u16, 1].iter().flat_map(|v| v.to_le_bytes()));
        w.extend([RATE, RATE * 2].iter().flat_map(|v| v.to_le_bytes()));
        w.extend([2u16, 16].iter().flat_map(|v| v.to_le_bytes()));
        w.extend(b"data");
        w.extend((pcm.len() as u32).to_le_bytes());
        w.extend(pcm);
        w
    }
}

/// Sesi calar. Ayni ses ust uste gelince araya en az bu kadar girer: mesaj 1 sn, istek 5 sn.
pub fn play(tone: Tone) {
    use windows::{Win32::Media::Audio::*, core::PCWSTR};
    static WAV: [std::sync::OnceLock<Vec<u8>>; 5] = [const { std::sync::OnceLock::new() }; 5];
    static LAST: std::sync::Mutex<[Option<std::time::Instant>; 5]> = std::sync::Mutex::new([None; 5]);
    #[cfg(feature = "onizleme")]
    if std::env::var("CEMOTEX_SESSIZ").is_ok() {
        return;
    }
    let (on, gap) = match tone {
        Tone::Message => (&PLING, 1000),
        Tone::Join | Tone::Leave => (&LINK_TONE, 0),
        Tone::Knock | Tone::Ask => (&ASK_TONE, 5000),
    };
    if cfg!(test) || !on.load(SeqCst) {
        return;
    }
    {
        let mut all = LAST.lock().unwrap_or_else(|e| e.into_inner());
        // Windows ayni anda tek ses calar: daha onemsiz olan, calmakta olan istegi kesmesin.
        let asking = [Tone::Knock, Tone::Ask].iter().any(|t| all[*t as usize].is_some_and(|t| t.elapsed().as_millis() < 800));
        if asking && !matches!(tone, Tone::Knock | Tone::Ask) {
            return;
        }
        let last = &mut all[tone as usize];
        if last.is_some_and(|t| t.elapsed().as_millis() < gap) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    // SND_ASYNC bellegi calarken okur: WAV program boyunca yerinde durur.
    unsafe {
        let _ = PlaySoundW(PCWSTR(WAV[tone as usize].get_or_init(|| tone.wav()).as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

/// Kapida biri bekliyor: bir kez calar, 10 saniye sonra hala bekliyorsa bir kez daha.
pub struct Ring(std::sync::Arc<AtomicBool>);
impl Ring {
    pub fn new() -> Self {
        let gone = std::sync::Arc::new(AtomicBool::new(false));
        play(Tone::Knock);
        #[cfg(not(test))]
        {
            let gone = gone.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                if !gone.load(SeqCst) {
                    play(Tone::Knock);
                }
            });
        }
        Self(gone)
    }
}
impl Drop for Ring {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

/// Yasadigi surece biri bagli: baslarken ve biterken duyurur.
pub struct Bell;
impl Bell {
    pub fn new() -> Self {
        play(Tone::Join);
        Self
    }
}
impl Drop for Bell {
    fn drop(&mut self) {
        play(Tone::Leave);
    }
}

/// Windows'un kendi seslerinden biri (or. "DeviceConnect").
#[cfg_attr(any(test, feature = "onizleme"), allow(dead_code))]
pub fn chime(alias: &str) {
    #[cfg(feature = "onizleme")]
    if std::env::var("CEMOTEX_SESSIZ").is_ok() {
        return;
    }
    use windows::{Win32::Media::Audio::*, core::HSTRING};
    unsafe {
        let _ = PlaySoundW(&HSTRING::from(alias), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(test)]
mod veil_tests {
    use windows::{Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*}, core::w};

    unsafe extern "system" fn proc(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, a, b) }
    }

    /// Kucuk pembe bir pencere acar: once yayinda gorunmeli, gizlenince hic gorunmemeli.
    #[test]
    #[ignore]
    fn veiled_window_is_not_captured() {
        use crate::capture::{Capturer, monitors};
        crate::dpi_aware();
        unsafe {
            let m = GetModuleHandleW(None).unwrap();
            let class = w!("CemotexPerdeTesti");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: m.into(), lpszClassName: class, hbrBackground: CreateSolidBrush(COLORREF(0x00B400FF)), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, w!(""), WS_POPUP, 40, 40, 200, 120, None, None, Some(m.into()), None).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(h);
            let see = || {
                let mon = monitors()[0];
                let mut c = Capturer::new(mon, (mon.w as usize, mon.h as usize)).unwrap();
                let t = std::time::Instant::now();
                while t.elapsed().as_millis() < 700 {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    let _ = c.grab(50);
                }
                c.pixels().unwrap().chunks(4).filter(|p| p[0] == 0xB4 && p[1] == 0 && p[2] == 0xFF).count()
            };
            let open = see();
            assert!(super::hide_from_capture(h, true));
            let veiled = see();
            super::hide_from_capture(h, false);
            let back = see();
            let _ = DestroyWindow(h);
            println!("pembe nokta: acik {open}, gizli {veiled}, yeniden acik {back}");
            assert!(open > 20_000 && veiled == 0 && back > 20_000);
        }
    }
}

#[cfg(test)]
mod tone_tests {
    use super::*;

    /// Ses dosyasi gecerli, kirpilmiyor ve sessizlikle bitiyor.
    #[test]
    fn tones_are_clean() {
        for t in [Tone::Message, Tone::Join, Tone::Leave, Tone::Knock, Tone::Ask] {
            let w = t.wav();
            assert_eq!((&w[..4], &w[8..12], u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize), (&b"RIFF"[..], &b"WAVE"[..], w.len() - 44));
            let pcm: Vec<i16> = w[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let top = pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!((4000..16000).contains(&top), "{top}");
            assert!(pcm[0] == 0 && pcm.last().unwrap().abs() < 60);
        }
    }
}
