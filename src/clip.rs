//! Ortak pano (yalnizca metin).
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{DataExchange::*, Memory::*},
    },
    core::w,
};

/// Bayt olarak ust sinir: yavas baglantida fare/klavye arkasinda beklemesin.
pub const MAX_TEXT: usize = 200 * 1024;
const TEXT: u32 = 13; // CF_UNICODETEXT

/// Panoyu acar; baska program tutuyorsa kisa sure dener. Kapsam bitince kapanir.
struct Open;
impl Open {
    fn new() -> Option<Self> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

unsafe fn bytes(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let g = HGLOBAL(GetClipboardData(format).ok()?.0);
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        // Siniri asan veri hic kopyalanmaz (UTF-16 en fazla iki kat yer tutar).
        let n = GlobalSize(g);
        let v = (n <= MAX_TEXT * 2 + 2).then(|| std::slice::from_raw_parts(p, n).to_vec());
        let _ = GlobalUnlock(g);
        v
    }
}

/// Parola yoneticilerinin "izlenmesin" diye isaretledigi icerik.
unsafe fn private() -> bool {
    unsafe {
        let has = |f: u32| f != 0 && IsClipboardFormatAvailable(f).is_ok();
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        has(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")))
            || has(RegisterClipboardFormatW(w!("Clipboard Viewer Ignore")))
            || (has(history) && bytes(history).is_some_and(|b| b.iter().take(4).all(|x| *x == 0)))
    }
}

fn sys_get(skip_private: bool) -> Option<String> {
    let _o = Open::new()?;
    unsafe {
        if skip_private && private() {
            return None;
        }
        let b = bytes(TEXT)?;
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        Some(String::from_utf16_lossy(&u))
    }
}

fn sys_set(s: &str, ok: &impl Fn() -> bool) -> bool {
    let u: Vec<u16> = s.encode_utf16().filter(|c| *c != 0).chain([0]).collect();
    let Some(_o) = Open::new() else { return false };
    // Pano beklenirken oturum bitmis ya da izin kalkmis olabilir.
    if !ok() {
        return false;
    }
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) else { return false };
        let p = GlobalLock(g) as *mut u16;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
        let _ = GlobalUnlock(g);
        if EmptyClipboard().is_err() || SetClipboardData(TEXT, Some(HANDLE(g.0))).is_err() {
            let _ = GlobalFree(Some(g)); // basarida sahibi Windows olur
            return false;
        }
    }
    true
}

/// Bir oturumun pano durumu. Karsidan gelen metin geri yankilanmaz.
pub struct Clip {
    seen: AtomicU32,
    /// Son kopyalama karsida yapildi: Ctrl+V bizim eski metnimizi gondermesin.
    remote_newer: std::sync::atomic::AtomicBool,
    /// Son gonderilen ya da alinan metin.
    last: std::sync::Mutex<Option<String>>,
    #[cfg(test)]
    pub fake: std::sync::Mutex<(u32, String)>,
}

impl Clip {
    /// Oturumdan once panoda olan sey kendiliginden gonderilmez.
    pub fn new() -> Self {
        let c = Self {
            seen: AtomicU32::new(0),
            remote_newer: Default::default(),
            last: Default::default(),
            #[cfg(test)]
            fake: Default::default(),
        };
        c.seen.store(c.seq(), SeqCst);
        c
    }

    #[cfg(not(test))]
    fn seq(&self) -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }
    #[cfg(not(test))]
    fn get(&self, skip_private: bool) -> Option<String> {
        sys_get(skip_private)
    }
    #[cfg(not(test))]
    fn put(&self, s: &str, ok: &impl Fn() -> bool) -> bool {
        sys_set(s, ok)
    }

    // Testler kullanicinin panosuna dokunmasin.
    #[cfg(test)]
    fn seq(&self) -> u32 {
        self.fake.lock().unwrap().0
    }
    #[cfg(test)]
    fn get(&self, _: bool) -> Option<String> {
        Some(self.fake.lock().unwrap().1.clone())
    }
    #[cfg(test)]
    fn put(&self, s: &str, ok: &impl Fn() -> bool) -> bool {
        if !ok() {
            return false;
        }
        let mut f = self.fake.lock().unwrap();
        *f = (f.0 + 1, s.into());
        true
    }

    fn fresh(&self, t: Option<String>) -> Option<String> {
        let t = t.filter(|t| !t.is_empty() && t.len() <= MAX_TEXT)?;
        let mut l = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if l.as_ref() == Some(&t) {
            return None;
        }
        *l = Some(t.clone());
        Some(t)
    }

    /// Son bakistan beri kopyalanan yeni metin. `allowed` degilse degisiklik gorulmus sayilir.
    pub fn changed(&self, allowed: bool) -> Option<String> {
        if !self.touched() || !allowed {
            return None;
        }
        self.fresh(self.get(true))
    }

    /// Pano, bizim yazmamiz disinda degisti mi?
    pub fn touched(&self) -> bool {
        let n = self.seq();
        let t = self.seen.swap(n, SeqCst) != n;
        if t {
            self.remote_newer.store(false, SeqCst);
        }
        t
    }

    pub fn remote_changed(&self) {
        self.remote_newer.store(true, SeqCst);
    }

    /// `touched` true dondukten sonra yeni metin.
    pub fn text(&self) -> Option<String> {
        self.fresh(self.get(true))
    }

    /// Kullanici acikca yapistiriyor. Son kopyalama bizdeyse her seferinde gonderilir:
    /// karsinin panosu arada degismis olabilir.
    pub fn for_paste(&self) -> Option<String> {
        self.touched();
        if self.remote_newer.load(SeqCst) {
            return None;
        }
        let t = self.get(false).filter(|t| !t.is_empty() && t.len() <= MAX_TEXT)?;
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(t.clone());
        Some(t)
    }

    /// `ok`: yazmadan hemen once son kez sorulur. false: pano degismedi.
    pub fn receive(&self, s: String, ok: impl Fn() -> bool) -> bool {
        if s.is_empty() || s.len() > MAX_TEXT {
            return false;
        }
        let done = self.put(&s, &ok);
        if done {
            self.seen.store(self.seq(), SeqCst);
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_echo_and_no_old_content() {
        let c = Clip::new();
        assert_eq!(c.changed(true), None);
        c.receive("merhaba".into(), || true);
        assert_eq!(c.changed(true), None, "gelen metin geri gitmemeli");
        c.remote_changed();
        assert_eq!(c.for_paste(), None, "karsida kopyalanan (or. dosya) ezilmemeli");
        c.put("benim", &|| true);
        assert_eq!(c.for_paste().as_deref(), Some("benim"));
        assert_eq!(c.for_paste().as_deref(), Some("benim"), "her yapistirmada gitmeli");
        c.put("gizli", &|| true);
        assert_eq!(c.changed(false), None);
        assert_eq!(c.changed(true), None, "izinsizken kopyalanan sonradan gitmemeli");
        c.put("yeni", &|| true);
        assert_eq!(c.changed(true).as_deref(), Some("yeni"));
        c.put(&"x".repeat(MAX_TEXT + 1), &|| true);
        assert_eq!(c.changed(true), None);
    }

    /// Gercek Windows panosu, ama ayri bir pencere istasyonunda: kullanicinin panosu etkilenmez.
    #[test]
    #[ignore]
    fn windows_clipboard_isolated() {
        use windows::Win32::System::StationsAndDesktops::*;
        let outside = unsafe { GetClipboardSequenceNumber() };
        unsafe {
            let old = GetProcessWindowStation().unwrap();
            let ws = CreateWindowStationW(None, 0, 0x37F, None).unwrap();
            SetProcessWindowStation(ws).unwrap();
            for t in ["Çağrı ğüşiöç İI 🙂\r\nikinci satır", "a", &"ş".repeat(90_000)] {
                assert!(sys_set(t, &|| true));
                assert_eq!(sys_get(true).as_deref(), Some(t));
            }
            assert!(sys_set(&"x".repeat(MAX_TEXT * 2), &|| true));
            assert_eq!(sys_get(true), None, "cok buyuk metin okunmamali");
            // Parola yoneticisi isareti
            assert!(sys_set("parola", &|| true));
            {
                let _o = Open::new().unwrap();
                let g = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4).unwrap();
                SetClipboardData(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), Some(HANDLE(g.0))).unwrap();
            }
            assert_eq!(sys_get(true), None);
            assert_eq!(sys_get(false).as_deref(), Some("parola"));
            SetProcessWindowStation(old).unwrap();
            let _ = CloseWindowStation(ws);
        }
        println!("kullanicinin panosu degisti mi: {}", unsafe { GetClipboardSequenceNumber() } != outside);
    }
}
