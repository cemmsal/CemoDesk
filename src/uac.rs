//! Windows izin (UAC) penceresi normalde ayri, korumali masaustunde cikar ve yakalanamaz: goruntu donar.
//! Ev sahibi acikca isterse, yalnizca baglanti suresince normal masaustunde gosterilir.
//! Program yarida kapanirsa ayar bir sonraki yonetici acilisinda geri alinir.
use windows::{
    Win32::{Foundation::*, System::Registry::*},
    core::{PCWSTR, w},
};

const POLICY: PCWSTR = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
const NAME: PCWSTR = w!("PromptOnSecureDesktop");
const MARK_KEY: PCWSTR = w!(r"SOFTWARE\Cemotex");
const MARK: PCWSTR = w!("IzinEkraniDegisti");

#[derive(Clone, Copy)]
struct Place(HKEY, PCWSTR, PCWSTR);
const REAL: Place = Place(HKEY_LOCAL_MACHINE, POLICY, MARK_KEY);

/// Ok(None): kayit yok. Err: okunamadi (yok sanilmasin).
fn read(h: HKEY, k: PCWSTR, n: PCWSTR) -> Result<Option<u32>, WIN32_ERROR> {
    let (mut v, mut l) = (0u32, 4u32);
    match unsafe { RegGetValueW(h, k, n, RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut l)) } {
        ERROR_SUCCESS => Ok(Some(v)),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        e => Err(e),
    }
}

fn write(h: HKEY, k: PCWSTR, n: PCWSTR, v: u32) -> bool {
    unsafe { RegSetKeyValueW(h, k, n, REG_DWORD.0, Some((&raw const v).cast()), 4) == ERROR_SUCCESS }
}

impl Place {
    fn open(self) -> bool {
        // Zaten kapaliysa (kullanicinin kendi tercihi) dokunma. Once isaret, sonra degisiklik.
        // Isaret 1: deger vardi, 2: hic yoktu.
        let Ok(v) = read(self.0, self.1, NAME) else { return false };
        v != Some(0) && write(self.0, self.2, MARK, if v.is_some() { 1 } else { 2 }) && write(self.0, self.1, NAME, 0)
    }
    fn restore(self) -> bool {
        let back = match read(self.0, self.2, MARK) {
            Ok(None) => return true,
            Ok(Some(2)) => matches!(unsafe { RegDeleteKeyValueW(self.0, self.1, NAME) }, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND),
            Ok(Some(_)) => write(self.0, self.1, NAME, 1),
            Err(_) => return false,
        };
        back && unsafe { RegDeleteKeyValueW(self.0, self.2, MARK) == ERROR_SUCCESS }
    }
}

/// Yasadigi surece izin pencereleri normal masaustunde cikar.
pub struct Visible(());

impl Visible {
    pub fn start() -> Option<Self> {
        REAL.open().then_some(Self(()))
    }
}

impl Drop for Visible {
    fn drop(&mut self) {
        // Isaret, geri alma basarana kadar durur; olmazsa sonraki acilista yeniden denenir ve soylenir.
        for _ in 0..5 {
            if REAL.restore() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// Onceki oturumdan kalan degisikligi geri al. false: kaldi ama yetki yok.
pub fn recover() -> bool {
    REAL.restore()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Gercek ayara dokunmadan, kullanicinin kendi alanindaki gecici anahtarlarla.
    #[test]
    fn changes_and_restores() {
        let p = Place(HKEY_CURRENT_USER, w!(r"Software\CemotexTest\Policy"), w!(r"Software\CemotexTest\Mark"));
        assert!(p.restore(), "isaret yoksa bir sey yapma");
        assert!(p.open());
        assert_eq!(read(p.0, p.1, NAME), Ok(Some(0)));
        assert!(p.restore());
        assert_eq!(read(p.0, p.1, NAME), Ok(None), "hic yoksa yine olmasin");
        write(p.0, p.1, NAME, 1);
        assert!(p.open() && p.restore());
        assert_eq!((read(p.0, p.1, NAME), read(p.0, p.2, MARK)), (Ok(Some(1)), Ok(None)));
        // Kullanici zaten kapatmissa ne degisir ne "geri alinir".
        write(p.0, p.1, NAME, 0);
        assert!(!p.open() && p.restore());
        assert_eq!(read(p.0, p.1, NAME), Ok(Some(0)));
        unsafe { let _ = RegDeleteTreeW(p.0, w!(r"Software\CemotexTest")); }
    }
}
