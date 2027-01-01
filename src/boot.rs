//! Windows acilinca baslama. Yalnizca bu kullanicinin "Run" kaydi kullanilir: yonetici izni istemez,
//! Gorev Yoneticisi > Baslangic'ta gorunur ve oradan da kapatilabilir.
use std::path::{Path, PathBuf};
use windows::{
    Win32::{Foundation::*, System::Registry::*},
    core::{HSTRING, PCWSTR, w},
};

/// Bu secenekle acilan kopya pencere gostermez, saatin yaninda baslar.
pub const HIDDEN: &str = "--gizli";
const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Gorev Yoneticisi kapattiginda buraya yazar; ilk bayt tekse kapali demektir.
const OFF: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const NAME: PCWSTR = w!("CemoDesk");

fn line(exe: &Path) -> String {
    format!("\"{}\" {HIDDEN}", exe.display())
}

/// Kayitli program yolu.
fn saved(run: PCWSTR) -> Option<PathBuf> {
    let (mut b, mut n) = ([0u16; 1024], 2048u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, run, NAME, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
    if r != ERROR_SUCCESS {
        return None;
    }
    let s = String::from_utf16_lossy(&b[..(n as usize / 2).min(b.len())]);
    s.trim_end_matches('\0').strip_prefix('"')?.split('"').next().map(PathBuf::from)
}

fn blocked(off: PCWSTR) -> bool {
    let (mut b, mut n) = ([0u8; 64], 64u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, off, NAME, RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
    r == ERROR_SUCCESS && n > 0 && b[0] & 1 == 1
}

fn write(run: PCWSTR, off: PCWSTR, exe: Option<&Path>) -> bool {
    unsafe {
        let gone = |k: PCWSTR| matches!(RegDeleteKeyValueW(HKEY_CURRENT_USER, k, NAME), ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND);
        let Some(exe) = exe else { return gone(run) };
        let v = HSTRING::from(line(exe));
        // Windows bundan uzun acilis satirini calistirmaz.
        if v.len() > 259 {
            return false;
        }
        let bytes = (v.len() + 1) * 2;
        // Kullanici burada acikca istedi: Gorev Yoneticisi'ndeki eski "kapali" isareti de kalkar.
        RegSetKeyValueW(HKEY_CURRENT_USER, run, NAME, REG_SZ.0, Some(PCWSTR(v.as_ptr()).0.cast()), bytes as u32) == ERROR_SUCCESS && gone(off)
    }
}

pub fn on() -> bool {
    saved(RUN).is_some() && !blocked(OFF)
}

pub fn set(on: bool) -> bool {
    match (on, std::env::current_exe()) {
        (false, _) => write(RUN, OFF, None),
        (true, Ok(e)) => write(RUN, OFF, Some(&e)),
        _ => false,
    }
}

/// Program baska klasore tasindiysa kayit yeni yerini gostersin. Eski dosya duruyorsa ya da diski takili degilse dokunulmaz:
/// deneme icin acilan ikinci kopya, asil kopyanin yerine gecmesin.
pub fn mend() {
    if let (Some(old), Ok(now)) = (saved(RUN), std::env::current_exe()) && old != now && matches!(old.try_exists(), Ok(false)) && old.ancestors().last().is_some_and(Path::exists) && !blocked(OFF) {
        write(RUN, OFF, Some(&now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gercek baslangic listesine dokunmadan, gecici anahtarlarla.
    #[test]
    fn writes_and_removes_its_own_entry() {
        let (run, off) = (w!(r"Software\CemotexTest\Run"), w!(r"Software\CemotexTest\Off"));
        let exe = Path::new(r"C:\Örnek klasör\CemoDesk.exe");
        assert!(saved(run).is_none());
        assert!(write(run, off, Some(exe)));
        assert_eq!(saved(run).as_deref(), Some(exe));
        assert!(!blocked(off));
        let b = [3u8, 0, 0, 0];
        assert!(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, off, NAME, REG_BINARY.0, Some(b.as_ptr().cast()), 4) } == ERROR_SUCCESS);
        assert!(blocked(off), "Gorev Yoneticisi'nden kapatilan acik gorunmemeli");
        assert!(write(run, off, Some(exe)) && !blocked(off));
        assert!(write(run, off, None) && saved(run).is_none() && write(run, off, None));
        unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\CemotexTest\Run")); let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\CemotexTest\Off")); }
    }
}
