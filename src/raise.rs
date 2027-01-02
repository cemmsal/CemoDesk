//! Yonetici olarak acilma. Windows, yonetici olarak acik oyun ve programlara normal yetkili bir programin faresini ve
//! tuslarini sokmaz; bu yuzden CemoDesk acilinca kendisi yonetici izni ister. "Hayır" denirse normal acilir.
//! Normal kopya, yonetici kopya ayni hesapla gercekten acildigini bildirmeden kapanmaz.
use std::sync::OnceLock;
use windows::{Win32::{Foundation::*, Security::*, System::Threading::*}, core::{HSTRING, w}};

/// Yonetici kopyaya gecer: `--devir=<eski surec>:<kullanici>`.
const FROM: &str = "--devir=";
/// Baska bir hesapla acildi: onun kimligi ve ayarlariyla calisilmaz.
pub const STRANGER: i32 = 43;

fn kind() -> TOKEN_ELEVATION_TYPE {
    static K: OnceLock<i32> = OnceLock::new();
    TOKEN_ELEVATION_TYPE(*K.get_or_init(|| unsafe {
        let (mut t, mut e, mut n) = (HANDLE::default(), TOKEN_ELEVATION_TYPE::default(), 0);
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return TokenElevationTypeDefault.0;
        }
        let r = GetTokenInformation(t, TokenElevationType, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION_TYPE>() as u32, &mut n);
        let _ = CloseHandle(t);
        if r.is_ok() { e.0 } else { TokenElevationTypeDefault.0 }
    }))
}

/// Normal acildi ama bu kullanici "Evet" diyerek yonetici olabilir. Yonetici olmayan hesapta Windows baska birinin
/// parolasini sorar ve program onun ayarlariyla acilirdi: orada hic istenmez.
pub fn able() -> bool {
    kind() == TokenElevationTypeLimited
}

/// Bu hesapta "yönetici olarak aç" secenegi anlamli mi?
pub fn offered() -> bool {
    kind() != TokenElevationTypeDefault
}

/// Windows bu PC'de izin sormadan yonetici yapiyor mu?
fn silent() -> bool {
    #[cfg(feature = "onizleme")]
    if std::env::var_os("CEMOTEX_SORAR").is_some() {
        return false;
    }
    use windows::{Win32::System::Registry::*, core::w};
    let (mut v, mut n) = (1u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System"), w!("ConsentPromptBehaviorAdmin"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)) };
    r == ERROR_SUCCESS && v == 0
}

/// `plain`: kullanici istemiyor. `boot`: Windows ile acildi; PC basinda kimse olmayabilir, izin sorusu cevapsiz
/// kalirsa program hic acilmazdi.
fn wanted(able: bool, plain: bool, boot: bool, silent: bool) -> bool {
    able && !plain && (!boot || silent)
}

/// Denemelerin ayar klasoru yonetici kopyaya gecmez: gercek ayarlarla acilmasin.
fn trial() -> bool {
    if cfg!(feature = "onizleme") { std::env::var_os("CEMOTEX_YONETICI").is_none() } else { cfg!(test) || std::env::var_os("CEMOTEX_DIR").is_some() }
}

/// Acilista cagrilir. true: yonetici kopya devraldi, bu kopya kapanmali.
pub fn now(plain: bool, boot: bool) -> bool {
    let keep = [crate::boot::HIDDEN, "--guncellendi"];
    !trial() && wanted(able(), plain, boot, silent()) && go(&std::env::args().skip(1).filter(|a| keep.contains(&a.as_str())).collect::<Vec<_>>().join(" "))
}

/// Acik kopya normal yetkili ve kullanici exe'ye yeniden tikladi.
pub fn again(plain: bool) -> bool {
    !trial() && wanted(able(), plain, false, false) && go("")
}

/// Windows kullanicisi (SID baytlari, onaltilik). Okunamazsa bos: o zaman devir olmaz.
fn user() -> String {
    unsafe {
        let (mut t, mut n) = (HANDLE::default(), 0);
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return String::new();
        }
        let mut b = [0u64; 32];
        let r = GetTokenInformation(t, TokenUser, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, &mut n);
        let _ = CloseHandle(t);
        if r.is_err() {
            return String::new();
        }
        let sid = (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        std::slice::from_raw_parts(sid.0.cast::<u8>(), GetLengthSid(sid) as usize).iter().map(|b| format!("{b:02x}")).collect()
    }
}

fn event(pid: u32) -> HSTRING {
    HSTRING::from(format!("CemoDesk-devir-{pid}"))
}

/// Windows'un izin penceresini acar. true: yonetici kopya ayni hesapla acildi ve ayarlarini okudu, bu kopya kapanmali.
/// `more`: ona gececek secenekler.
pub fn go(more: &str) -> bool {
    use windows::Win32::UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL};
    let (Ok(exe), me, pid) = (std::env::current_exe(), user(), std::process::id()) else { return false };
    #[cfg(feature = "onizleme")]
    let me = std::env::var("CEMOTEX_BASKASI").unwrap_or(me);
    unsafe {
        let Ok(ready) = CreateEventW(None, true, false, &event(pid)) else { return false };
        let (exe, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(format!("--bekle {FROM}{pid}:{me} {more}").trim_end()));
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI, lpVerb: w!("runas"),
            lpFile: windows::core::PCWSTR(exe.as_ptr()), lpParameters: windows::core::PCWSTR(args.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default()
        };
        // "Hayır" denirse hata doner.
        let ok = ShellExecuteExW(&mut i).is_ok() && !i.hProcess.is_invalid() && {
            // Haber gelmediyse acilamamistir ya da baska hesaptir: bu kopya surer. Gec kalan kopya kilidi alamaz, kendisi cikar.
            let r = WaitForMultipleObjects(&[ready, i.hProcess], false, 30_000);
            let _ = CloseHandle(i.hProcess);
            r == WAIT_OBJECT_0
        };
        let _ = CloseHandle(ready);
        ok
    }
}

/// Yonetici kopyanin ilk isi, ayarlara dokunmadan. false: baska hesapla acildi, hemen cikmali.
pub fn same_user(args: impl Iterator<Item = String>) -> bool {
    from(args).is_none_or(|(_, who)| !who.is_empty() && who == user())
}

/// Ayarlar okundu: eski kopya artik kapanabilir.
pub fn took_over() {
    if let Some((pid, _)) = from(std::env::args()) {
        unsafe {
            if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, &event(pid)) {
                let _ = SetEvent(e);
                let _ = CloseHandle(e);
            }
        }
    }
}

fn from(mut args: impl Iterator<Item = String>) -> Option<(u32, String)> {
    let a = args.find_map(|a| a.strip_prefix(FROM).map(str::to_string))?;
    let (pid, who) = a.split_once(':').unwrap_or(("0", ""));
    Some((pid.parse().unwrap_or(0), who.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_when_it_helps() {
        assert!(wanted(true, false, false, false), "tiklaninca yonetici olmali");
        assert!(!wanted(false, false, false, true), "zaten yonetici ya da yonetici olamaz: sonsuz dongu olmasin");
        assert!(!wanted(true, true, false, true), "kullanici kapatti");
        // Windows ile acilis: cevap bekleyen soru programi kapali birakmasin.
        assert!(!wanted(true, false, true, false));
        assert!(wanted(true, false, true, true));
    }

    /// Baska yonetici hesabinin parolasi girilirse onun kimligiyle calisilmaz.
    #[test]
    fn other_account_does_not_take_over() {
        let a = |s: &str| ["CemoDesk.exe".to_string(), "--bekle".into(), s.into()].into_iter();
        assert!(user().len() > 20 && user().starts_with("01"), "SID okunamadi");
        assert!(same_user(a("--gizli")) && same_user(a(&format!("--devir=12:{}", user()))));
        assert!(!same_user(a("--devir=12:0105")) && !same_user(a("--devir=12:")) && !same_user(a("--devir=")));
    }

    fn place() -> std::path::PathBuf {
        std::env::temp_dir().join("cemodesk-yonetici-dene")
    }

    /// Yonetici yarisi: normal yarinin actigi gizli, yonetici yetkili surec. Kendi penceresine birakilan dosyayi bekler,
    /// sonra Gezgin'e bir betik actirir. Virgullu ad bilerek.
    #[test]
    #[ignore]
    fn raised_side() {
        use windows::{Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*}, core::w};
        let d = place();
        std::fs::write(d.join("yetki.txt"), format!("{} {}", crate::sys::elevated(), able())).unwrap();
        unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if m == WM_DROPFILES {
                crate::dropped(windows::Win32::UI::Shell::HDROP(wp.0 as *mut _));
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(h, m, wp, lp) }
        }
        unsafe {
            let inst = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("CemoDeskBirakDene"), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("CemoDeskBirakDene"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).unwrap();
            crate::take_drops(h);
            let t = std::time::Instant::now();
            while crate::DROPPED.lock().unwrap().is_empty() && t.elapsed().as_secs() < 15 {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        std::fs::write(d.join("birakilan.txt"), format!("{:?}", crate::DROPPED.lock().unwrap())).unwrap();
        assert!(crate::sys::open_as_user(&d.join("a,b").join("kim.vbs")));
    }

    /// Yalnizca izin sormayan bir PC'de, elle: pencere gostermez.
    #[test]
    #[ignore]
    fn works_while_raised() {
        use std::{fs, time::{Duration, Instant}};
        use windows::{Win32::{System::Memory::*, UI::{Shell::*, WindowsAndMessaging::*}}, core::{HSTRING, w}};
        assert!(able() && silent(), "bu deneme izin penceresi acardi");
        let d = place();
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("a,b")).unwrap();
        // LocalService'in kayit bolumunu yalnizca yonetici okuyabilir.
        fs::write(d.join("a,b").join("kim.vbs"), "On Error Resume Next\r\nSet s=CreateObject(\"WScript.Shell\")\r\ns.RegRead \"HKEY_USERS\\S-1-5-19\\Environment\\TEMP\"\r\nr=\"yonetici\"\r\nIf Err.Number<>0 Then r=\"normal\"\r\nSet f=CreateObject(\"Scripting.FileSystemObject\")\r\nf.CreateTextFile(f.GetParentFolderName(WScript.ScriptFullName) & \"\\..\\acan.txt\").Write r\r\n").unwrap();
        let read = |n: &str| {
            let t = Instant::now();
            loop {
                match fs::read_to_string(d.join(n)) {
                    Ok(s) if !s.is_empty() => return s,
                    _ => assert!(t.elapsed() < Duration::from_secs(25), "{n} gelmedi"),
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let exe = HSTRING::from(std::env::current_exe().unwrap().as_os_str());
        let r = unsafe { ShellExecuteW(None, w!("runas"), &exe, w!("--ignored --exact raise::tests::raised_side"), None, SW_HIDE) };
        assert!(r.0 as isize > 32);
        assert_eq!(read("yetki.txt"), "true false");
        unsafe {
            let t = Instant::now();
            let h = loop {
                if let Ok(h) = FindWindowW(w!("CemoDeskBirakDene"), None) { break h }
                assert!(t.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(50));
            };
            std::thread::sleep(Duration::from_millis(300)); // suzgec kurulsun
            // Gezgin'in yaptigi: DROPFILES basligi ve cift sifirla biten ad listesi.
            let names: Vec<u16> = "C:\\deneme\\tatil ş.zip\0C:\\deneme\\b.pdf\0\0".encode_utf16().collect();
            let size = size_of::<DROPFILES>();
            let g = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size + names.len() * 2).unwrap();
            let p = GlobalLock(g).cast::<u8>();
            p.cast::<DROPFILES>().write_unaligned(DROPFILES { pFiles: size as u32, fWide: true.into(), ..Default::default() });
            std::ptr::copy_nonoverlapping(names.as_ptr().cast::<u8>(), p.add(size), names.len() * 2);
            let _ = GlobalUnlock(g);
            PostMessageW(Some(h), WM_DROPFILES, WPARAM(g.0 as usize), LPARAM(0)).unwrap();
        }
        assert_eq!(read("birakilan.txt"), r#"["C:\\deneme\\tatil ş.zip", "C:\\deneme\\b.pdf"]"#);
        assert_eq!(read("acan.txt"), "normal", "yonetici CemoDesk'ten acilan dosya yonetici yetkisi almamali");
        fs::remove_dir_all(&d).unwrap();
    }
}
