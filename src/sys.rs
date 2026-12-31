//! Yonetici yetkisi ve Windows'un kullaniciya bagli sifrelemesi (DPAPI).
use anyhow::{Result, anyhow, bail};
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
