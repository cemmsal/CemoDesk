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
const FILES: u32 = 15; // CF_HDROP
const DIB: u32 = 8;
/// Pano resminin en buyuk hali, piksel (8K ekran goruntusu sigar).
const MAX_PIXELS: usize = 34_000_000;

/// Kopyalanan resim: ustten asagi, RGB.
#[derive(Clone, PartialEq)]
pub struct Pic { w: u32, h: u32, rgb: Vec<u8> }

impl Pic {
    #[cfg(test)]
    pub fn new(w: u32, h: u32, rgb: Vec<u8>) -> Self {
        assert_eq!(rgb.len(), (w * h * 3) as usize);
        Self { w, h, rgb }
    }

    pub fn pack(&self) -> anyhow::Result<Vec<u8>> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, self.w, self.h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        let mut w = e.write_header()?;
        w.write_image_data(&self.rgb)?;
        w.finish()?;
        Ok(out)
    }

    /// Karsidan gelen resim: boyutu, acilmadan once denetlenir ("sikistirilmis bomba").
    pub fn unpack(b: &[u8]) -> anyhow::Result<Self> {
        let mut d = png::Decoder::new_with_limits(std::io::Cursor::new(b), png::Limits { bytes: MAX_PIXELS * 4 });
        d.ignore_checksums(false);
        let mut r = d.read_info()?;
        let (w, h) = (r.info().width, r.info().height);
        let n = (w as usize).saturating_mul(h as usize);
        if w == 0 || h == 0 || w > 32_767 || h > 32_767 || n > MAX_PIXELS || r.output_color_type() != (png::ColorType::Rgb, png::BitDepth::Eight) {
            anyhow::bail!("gecersiz resim");
        }
        let mut rgb = vec![0; n * 3];
        if r.output_buffer_size() != Some(rgb.len()) {
            anyhow::bail!("gecersiz resim");
        }
        r.next_frame(&mut rgb)?;
        Ok(Self { w, h, rgb })
    }

    /// Windows'un bekledigi hal: baslik + alttan yukari BGR, satirlar 4'e tamamlanir.
    fn dib(&self) -> Vec<u8> {
        let (row, line) = (self.w as usize * 3, (self.w as usize * 3 + 3) & !3);
        let mut b = Vec::with_capacity(40 + line * self.h as usize);
        for v in [40u32, self.w, self.h, 1 | 24 << 16, 0, (line * self.h as usize) as u32, 0, 0, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        for r in self.rgb.chunks_exact(row).rev() {
            r.chunks_exact(3).for_each(|p| b.extend([p[2], p[1], p[0]]));
            b.resize(b.len() + line - row, 0);
        }
        b
    }
}

fn sys_pic() -> Option<Pic> {
    use windows::Win32::Graphics::Gdi::*;
    let _o = Open::new()?;
    unsafe {
        // Yazi ya da dosya da varsa resim onun yedegidir (tablo, Word): gonderilmez.
        if private() || IsClipboardFormatAvailable(TEXT).is_ok() || IsClipboardFormatAvailable(FILES).is_ok() || IsClipboardFormatAvailable(DIB).is_err() {
            return None;
        }
        // Bicim cevirisini Windows yapar.
        let h = HBITMAP(GetClipboardData(2).ok()?.0);
        let mut m = BITMAP::default();
        if GetObjectW(h.into(), size_of::<BITMAP>() as i32, Some((&raw mut m).cast())) == 0 || m.bmWidth <= 0 || m.bmHeight <= 0 || m.bmWidth as usize * m.bmHeight as usize > MAX_PIXELS {
            return None;
        }
        let (w, hh) = (m.bmWidth as usize, m.bmHeight as usize);
        let mut b = vec![0u8; w * hh * 4];
        let mut i = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w as i32, biHeight: -(hh as i32), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let dc = GetDC(None);
        let n = GetDIBits(dc, h, 0, hh as u32, Some(b.as_mut_ptr().cast()), &mut i, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        (n as usize == hh).then(|| Pic { w: w as u32, h: hh as u32, rgb: b.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect() })
    }
}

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
    let u: Vec<u8> = s.encode_utf16().filter(|c| *c != 0).chain([0]).flat_map(|c| c.to_le_bytes()).collect();
    store(TEXT, &u, ok)
}

fn store(format: u32, u: &[u8], ok: &impl Fn() -> bool) -> bool {
    let Some(_o) = Open::new() else { return false };
    // Pano beklenirken oturum bitmis ya da izin kalkmis olabilir.
    if !ok() {
        return false;
    }
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
        let _ = GlobalUnlock(g);
        if EmptyClipboard().is_err() || SetClipboardData(format, Some(HANDLE(g.0))).is_err() {
            let _ = GlobalFree(Some(g)); // basarida sahibi Windows olur
            return false;
        }
    }
    true
}

/// Bir oturumun pano durumu. Karsidan gelen metin geri yankilanmaz.
/// Uzaktan son yazilan pano icerigi; butun baglantilar paylasir. Birinden gelen, digerine kendiliginden gitmez.
pub type Pasted = std::sync::Arc<std::sync::Mutex<u32>>;

pub struct Clip {
    seen: AtomicU32,
    pasted: Pasted,
    /// Son kopyalama karsida yapildi: Ctrl+V bizim eski metnimizi gondermesin.
    remote_newer: std::sync::atomic::AtomicBool,
    /// Son gonderilen ya da alinan metin.
    last: std::sync::Mutex<Option<String>>,
    #[cfg(test)]
    pub fake: std::sync::Mutex<(u32, String)>,
    #[cfg(test)]
    pub fake_pic: std::sync::Mutex<Option<Pic>>,
}

/// Yeni kopyalanan sey.
pub enum News { Text(String), Pic(Pic) }

impl Clip {
    /// Oturumdan once panoda olan sey kendiliginden gonderilmez.
    pub fn new(pasted: &Pasted) -> Self {
        let c = Self {
            pasted: pasted.clone(),
            seen: AtomicU32::new(0),
            remote_newer: Default::default(),
            last: Default::default(),
            #[cfg(test)]
            fake: Default::default(),
            #[cfg(test)]
            fake_pic: Default::default(),
        };
        c.seen.store(c.seq(), SeqCst);
        c
    }

    #[cfg(not(test))]
    pub(crate) fn seq(&self) -> u32 {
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

    #[cfg(not(test))]
    fn get_pic(&self) -> Option<Pic> {
        sys_pic()
    }
    #[cfg(not(test))]
    fn put_pic(&self, p: Pic, ok: &impl Fn() -> bool) -> bool {
        store(DIB, &p.dib(), ok)
    }
    #[cfg(test)]
    fn get_pic(&self) -> Option<Pic> {
        self.fake_pic.lock().unwrap().clone()
    }
    #[cfg(test)]
    fn put_pic(&self, p: Pic, ok: &impl Fn() -> bool) -> bool {
        if !ok() {
            return false;
        }
        let mut f = self.fake.lock().unwrap();
        *f = (f.0 + 1, String::new());
        *self.fake_pic.lock().unwrap() = Some(p);
        true
    }

    // Testler kullanicinin panosuna dokunmasin.
    #[cfg(test)]
    pub(crate) fn seq(&self) -> u32 {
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

    /// Son bakistan beri kopyalanan yeni metin ya da resim. `allowed` degilse degisiklik gorulmus sayilir.
    /// `pics`: karsi taraf resim alabiliyor.
    pub fn changed(&self, allowed: bool, pics: bool) -> Option<News> {
        if !self.touched() || !allowed {
            return None;
        }
        self.news(pics)
    }

    /// `touched` true dondukten sonra panodaki yeni sey.
    pub fn news(&self, pics: bool) -> Option<News> {
        // Okurken baska bir baglantidan pano yazilamaz; az once yazildiysa o icerik gonderilmez.
        let p = self.pasted.lock().unwrap_or_else(|e| e.into_inner());
        if *p != 0 && *p == self.seq() {
            return None;
        }
        self.fresh(self.get(true)).map(News::Text).or_else(|| pics.then(|| self.get_pic()).flatten().map(News::Pic))
    }

    /// Pano, bizim yazmamiz disinda degisti mi?
    pub fn touched(&self) -> bool {
        let p = self.pasted.lock().unwrap_or_else(|e| e.into_inner());
        let n = self.seq();
        let t = self.seen.swap(n, SeqCst) != n && *p != n;
        if t {
            self.remote_newer.store(false, SeqCst);
        }
        t
    }

    pub fn remote_changed(&self) {
        self.remote_newer.store(true, SeqCst);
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
        let mut p = self.pasted.lock().unwrap_or_else(|e| e.into_inner());
        let done = self.put(&s, &ok);
        if done {
            *p = self.seq();
            self.seen.store(*p, SeqCst);
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        }
        done
    }

    /// Yazildiysa panonun yeni sira numarasi.
    pub fn receive_pic(&self, p: Pic, ok: impl Fn() -> bool) -> Option<u32> {
        let mut n = self.pasted.lock().unwrap_or_else(|e| e.into_inner());
        let done = self.put_pic(p, &ok);
        if done {
            *n = self.seq();
            self.seen.store(*n, SeqCst);
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = None; // ayni yazi yeniden kopyalanirsa gitsin
            self.remote_changed();
        }
        done.then_some(*n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(n: Option<News>) -> Option<String> {
        n.map(|n| match n { News::Text(t) => t, News::Pic(p) => format!("resim {}x{}", p.w, p.h) })
    }

    fn sample(w: u32, h: u32) -> Pic {
        Pic::new(w, h, (0..w * h * 3).map(|i| (i * 7 % 251) as u8).collect())
    }

    /// Ayni bilgisayarda iki baglanti: birinden gelen pano digerine gitmez, kullanicinin kendi kopyasi ikisine de gider.
    #[test]
    fn one_friend_does_not_get_the_others_clipboard() {
        let p = Pasted::default();
        let (a, b) = (Clip::new(&p), Clip::new(&p));
        assert!(a.receive("gizli".into(), || true));
        *b.fake.lock().unwrap() = a.fake.lock().unwrap().clone();
        assert!(b.changed(true, true).is_none());
        assert!(a.receive_pic(sample(2, 2), || true).is_some());
        *b.fake.lock().unwrap() = a.fake.lock().unwrap().clone();
        *b.fake_pic.lock().unwrap() = Some(sample(2, 2));
        assert!(b.changed(true, true).is_none());
        for c in [&a, &b] { *c.fake.lock().unwrap() = (77, "benim".into()); }
        assert_eq!(text(a.changed(true, true)).as_deref(), Some("benim"));
        assert_eq!(text(b.changed(true, true)).as_deref(), Some("benim"));
    }

    #[test]
    fn pictures_survive_the_trip_and_bombs_do_not() {
        let p = sample(33, 7);
        let b = p.pack().unwrap();
        assert!(Pic::unpack(&b).unwrap() == p);
        for i in 0..b.len() {
            // Yalnizca sondaki bitis isareti eksikse resim tamdir.
            assert!(Pic::unpack(&b[..i]).is_ok_and(|q| q == p) || Pic::unpack(&b[..i]).is_err(), "yarim resim kabul edildi: {i}");
            let mut c = b.clone();
            c[i] ^= 0x5a;
            let _ = Pic::unpack(&c); // cokmemeli
        }
        // Baslikta dev olcu yazan kucuk dosya: bellek ayrilmadan geri cevrilir.
        for (w, h) in [(60_000u32, 60_000u32), (32_000, 32_000), (1, 40_000)] {
            let mut out = vec![];
            png::Encoder::new(&mut out, w, h).write_header().unwrap();
            assert!(Pic::unpack(&out).is_err());
        }
        // Renk turu baska: Windows'a verilecek veri hic olusmaz.
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, 2, 2);
        e.set_color(png::ColorType::Grayscale);
        e.write_header().unwrap().write_image_data(&[0; 4]).unwrap();
        assert!(Pic::unpack(&out).is_err());
    }

    #[test]
    fn no_echo_and_no_old_content() {
        let c = Clip::new(&Default::default());
        assert_eq!(text(c.changed(true, true)), None);
        c.receive("merhaba".into(), || true);
        assert_eq!(text(c.changed(true, true)), None, "gelen metin geri gitmemeli");
        c.remote_changed();
        assert_eq!(c.for_paste(), None, "karsida kopyalanan (or. dosya) ezilmemeli");
        c.put("benim", &|| true);
        assert_eq!(c.for_paste().as_deref(), Some("benim"));
        assert_eq!(c.for_paste().as_deref(), Some("benim"), "her yapistirmada gitmeli");
        c.put("gizli", &|| true);
        assert_eq!(text(c.changed(false, true)), None);
        assert_eq!(text(c.changed(true, true)), None, "izinsizken kopyalanan sonradan gitmemeli");
        c.put("yeni", &|| true);
        assert_eq!(text(c.changed(true, true)).as_deref(), Some("yeni"));
        c.put(&"x".repeat(MAX_TEXT + 1), &|| true);
        assert_eq!(text(c.changed(true, true)), None);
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
            // Resim: Windows panosundan ayni pikseller geri gelir.
            for p in [sample(33, 7), sample(1920, 1080)] {
                assert!(store(DIB, &p.dib(), &|| true));
                assert!(sys_get(true).is_none());
                assert!(sys_pic().unwrap() == p, "resim bozuldu");
            }
            assert!(sys_set("yazi", &|| true) && sys_pic().is_none());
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
