//! GitHub'daki yeni surumu bulur; kullanici isterse indirir, dogrular, dener ve yerine koyar.
//! Kendiliginden hicbir sey kurulmaz. Dogrulanmamis dosya hicbir zaman calistirilmaz. Yonetici olarak acikken de boyledir:
//! dogrulanan dosya calisana kadar kilitli tutulur, normal yetkili bir program yerine baskasini koyamaz.
use crate::release::{self, Info};
use anyhow::{Context, Result, bail, ensure};
use iroh::PublicKey;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicU8, AtomicU64, Ordering::SeqCst}},
    time::{Duration, Instant},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Deneme calistirmasinin cikis kodu: exe bu PC'de acilabiliyor demektir.
pub const ALIVE: i32 = 42;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Henuz bakilmadi ya da bakilamadi (elle bakildiysa nedeni yazar).
    Unknown(Option<String>),
    Checking,
    Latest,
    Ready(Info),
    Loading(Info, u8),
    Failed(Info, String),
    /// Yeni kopya acildi, bu kopya kapanmali.
    Restart,
}

pub struct Update {
    state: Mutex<State>,
    http: OnceLock<reqwest::Client>,
    /// Her denetim ve kurulumda artar: geciken eski sonuc yenisini ezmesin.
    turn: AtomicU64,
    /// Kullanici karti kapatti: bir sonraki acilisa kadar gosterilmez.
    pub hidden: std::sync::atomic::AtomicBool,
}

/// 0: bilinmiyor, 1: son surumdeyiz, 2: yenisi var. Surumler uyusmayinca kimin guncelleyecegini soylemek icin.
static STAND: AtomicU8 = AtomicU8::new(0);

/// GitHub indirmeyi kendi dosya sunucusuna yonlendirir; baska yere gidilmez.
fn ours(u: &reqwest::Url) -> bool {
    u.scheme() == "https" && u.port().is_none() && u.host_str().is_some_and(|h| h == "github.com" || h.ends_with(".githubusercontent.com"))
}

pub fn mismatch() -> &'static str {
    match STAND.load(SeqCst) {
        1 => "Arkadaşın eski sürüm kullanıyor. Bağlanabilmeniz için onun CemoDesk'i güncellemesi gerekiyor.",
        2 => "Senin sürümün eski. Ana ekrandaki \"Güncelle\"ye bas, sonra yeniden bağlan.",
        _ => "Sürümleriniz farklı. İkiniz de CemoDesk'in son sürümünü kullanmalısınız.",
    }
}

fn key() -> Option<PublicKey> {
    #[cfg(feature = "onizleme")]
    if let Ok(k) = std::env::var("CEMOTEX_YAYIN") {
        return PublicKey::from_bytes(&release::unhex(&k)?).ok();
    }
    PublicKey::from_bytes(&release::unhex(include_str!("../assets/yayin.pub"))?).ok()
}

fn version() -> String {
    #[cfg(feature = "onizleme")]
    if let Ok(v) = std::env::var("CEMOTEX_SURUM") {
        return v;
    }
    VERSION.into()
}

/// Indirme adreslerinin koku; onizlemede yerel deneme sunucusu olabilir.
fn base() -> String {
    #[cfg(feature = "onizleme")]
    if let Ok(b) = std::env::var("CEMOTEX_ADRES") {
        return b;
    }
    format!("{}/releases", release::REPO)
}

impl Update {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { state: Mutex::new(State::Unknown(None)), http: OnceLock::new(), turn: AtomicU64::new(0), hidden: false.into() })
    }

    pub fn on(&self) -> bool {
        key().is_some()
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, s: State) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    fn http(&self) -> Result<&reqwest::Client> {
        if let Some(c) = self.http.get() {
            return Ok(c);
        }
        #[allow(deprecated)] // iroh da ring kullaniyor, ikinci bir kitaplik eklenmesin
        let _ = rustls::crypto::ring::default_provider().install_default(); // zaten kuruluysa kalir
        let c = reqwest::Client::builder().https_only(!cfg!(any(test, feature = "onizleme"))).user_agent("CemoDesk")
            .redirect(reqwest::redirect::Policy::custom(|a| if a.previous().len() < 5 && ours(a.url()) { a.follow() } else { a.error("beklenmeyen adres") }))
            .connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(20 * 60)).build()?;
        Ok(self.http.get_or_init(|| c))
    }

    /// En cok `max` bayt okur; fazlasi gelirse birakir.
    async fn get(&self, url: &str, max: u64, mut step: impl FnMut(u64)) -> Result<Vec<u8>> {
        let mut r = self.http()?.get(url).send().await?.error_for_status()?;
        ensure!(r.content_length().is_none_or(|n| n <= max), "dosya beklenenden büyük");
        let mut b = Vec::new();
        while let Some(c) = r.chunk().await? {
            ensure!((b.len() + c.len()) as u64 <= max, "dosya beklenenden büyük");
            b.extend_from_slice(&c);
            step(b.len() as u64);
        }
        Ok(b)
    }

    async fn look(&self, base: &str, key: &PublicKey) -> Result<Info> {
        release::open(&self.get(&format!("{base}/latest/download/{}", release::INFO), release::MAX_INFO as u64, |_| {}).await?, key)
    }

    /// `asked`: kullanici dugmeye basti, hata da soylensin.
    pub async fn check(&self, asked: bool, repaint: impl Fn()) {
        let Some(key) = key() else { return };
        let turn = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*s, State::Checking | State::Loading(..) | State::Restart) {
                return;
            }
            if asked || !matches!(*s, State::Ready(_) | State::Failed(..)) {
                *s = State::Checking;
            }
            self.turn.fetch_add(1, SeqCst) + 1
        };
        repaint();
        let r = self.look(&base(), &key).await;
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.turn.load(SeqCst) != turn {
            return; // bu arada "Guncelle"ye basildi ya da yeniden bakildi
        }
        *s = match r {
            Ok(i) if i.newer_than(&version()) => {
                STAND.store(2, SeqCst);
                State::Ready(i)
            }
            Ok(_) => {
                STAND.store(1, SeqCst);
                State::Latest
            }
            Err(_) if !asked && matches!(*s, State::Ready(_) | State::Failed(..)) => return,
            Err(e) => State::Unknown(asked.then(|| if e.is::<reqwest::Error>() { "Şu an bakılamadı. İnternetini kontrol edip yeniden dene.".into() } else { format!("Sürüm bilgisi doğrulanamadı: {e}") })),
        };
        drop(s);
        repaint();
    }

    pub async fn watch(self: Arc<Self>, repaint: impl Fn()) {
        tokio::time::sleep(Duration::from_secs(2)).await;
        loop {
            self.check(false, &repaint).await;
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    }

    /// "Guncelle"ye basildi. `i`: ekranda gorunen surum. `claim(true)`: kimse bagli degilse yeni baglantilari
    /// kapatir ve true doner; `claim(false)` yeniden acar.
    pub async fn install(self: Arc<Self>, i: Info, claim: impl Fn(bool) -> bool, repaint: impl Fn()) {
        {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            match &*s {
                State::Ready(x) | State::Failed(x, _) if *x == i => *s = State::Loading(i.clone(), 0),
                _ => return, // ekranda gordugu surum artik bu degil
            }
            self.turn.fetch_add(1, SeqCst);
        }
        repaint();
        let r = async {
            let exe = std::env::current_exe()?;
            let url = format!("{}/download/v{}/{}", base(), i.version, release::EXE);
            let mut last = 0;
            let b = self.get(&url, i.size, |n| {
                let p = (n * 100 / i.size) as u8;
                if p != last {
                    last = p;
                    self.set(State::Loading(i.clone(), p));
                    repaint();
                }
            }).await.map_err(|e| if e.is::<reqwest::Error>() { anyhow::anyhow!("İndirme yarıda kaldı. Yeniden dene.") } else { e })?;
            ensure!(i.fits(&b), "İnen dosya imzalı sürümle aynı değil, kurulmadı.");
            let want = i.clone();
            let ready = tokio::task::spawn_blocking(move || Ready::put(&exe, &b, &want, try_out)).await??;
            ensure!(claim(true), "Biri bağlandığı için güncelleme bekletildi. Bağlantı bitince yeniden bas.");
            tokio::task::spawn_blocking(move || ready.swap(|p| {
                std::process::Command::new(p).args(["--bekle", "--guncellendi"]).spawn().map(drop)
            })).await?
        }.await;
        self.set(match r {
            Ok(()) => State::Restart,
            Err(e) => {
                claim(false);
                State::Failed(i, e.to_string())
            }
        });
        repaint();
    }
}

/// Kullanicinin kendi yedegiyle karismayacak adlar: yalnizca bunlar silinir.
const NEW: &str = "cemodesk-inen";
const OLD: &str = "cemodesk-onceki";

/// `CemoDesk.exe` yaninda `CemoDesk.<tag>.exe`. Kullanici exe'nin adini degistirmis olabilir.
fn beside(exe: &Path, tag: &str) -> PathBuf {
    exe.with_file_name(format!("{}.{tag}.exe", exe.file_stem().unwrap_or_default().to_string_lossy()))
}

/// Diske yazilmis, dogrulanmis ve denenmis yeni surum. Tutamac acik kaldikca dosyaya kimse yazamaz.
#[derive(Debug)]
struct Ready { exe: PathBuf, new: PathBuf, held: Option<File> }

impl Drop for Ready {
    fn drop(&mut self) {
        if self.held.take().is_some() {
            let _ = fs::remove_file(&self.new); // kullanilmadi
        }
    }
}

impl Ready {
    fn put(exe: &Path, bytes: &[u8], want: &Info, try_out: impl Fn(&Path) -> Result<()>) -> Result<Self> {
        const DENIED: &str = "CemoDesk'in bulunduğu klasöre yazılamıyor. CemoDesk.exe'yi masaüstüne taşıyıp yeniden dene.";
        let new = beside(exe, NEW);
        let _ = fs::remove_file(&new);
        let mut f = OpenOptions::new().write(true).create_new(true).open(&new).context(DENIED)?;
        let wrote = f.write_all(bytes).and_then(|_| f.sync_all());
        drop(f);
        if let Err(e) = wrote {
            let _ = fs::remove_file(&new);
            bail!("Yeni sürüm diske yazılamadı: {e}");
        }
        // Biz tuttukca kimse yazamaz, silemez, adini degistiremez: denenen ve acilan dosya dogrulanan dosyadir.
        const GENERIC_READ_DELETE: u32 = 0x8000_0000 | 0x0001_0000;
        const SHARE_READ: u32 = 1;
        let mut f = again(|| OpenOptions::new().access_mode(GENERIC_READ_DELETE).share_mode(SHARE_READ).open(&new)).context("Yeni sürüm açılamadı. Antivirüsün engellemiş olabilir.")?;
        // Klasor yolunda baglanti (junction) varsa baska yere cevrilebilirdi: bundan sonra dosyanin gercek yolu kullanilir.
        // Dosya acik oldukca o yoldaki hicbir klasor degistirilemez.
        let (mut exe, mut new) = (exe.to_path_buf(), new);
        if let Some(p) = real_path(&f) {
            (exe, new) = (p.with_file_name(exe.file_name().unwrap_or_default()), p);
        } else if crate::sys::elevated() {
            drop(f);
            let _ = fs::remove_file(&new);
            bail!("CemoDesk bu klasörde güvenle güncellenemiyor. CemoDesk.exe'yi masaüstüne taşıyıp yeniden dene.");
        }
        // Yazma ile kilitleme arasinda degistirilmis olabilir: calisacak olan diskteki dosyadir, o dogrulanir.
        let mut b = Vec::with_capacity(bytes.len());
        f.rewind()?;
        (&mut f).take(want.size + 1).read_to_end(&mut b)?;
        let r = Self { exe, new, held: Some(f) };
        ensure!(want.fits(&b), "Diskteki dosya imzalı sürümle aynı değil, kurulmadı.");
        try_out(&r.new)?;
        Ok(r)
    }

    /// Tutamac birakilmadan ad degistirir.
    fn move_to(&self, to: &Path) -> std::io::Result<()> {
        use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
        use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
        let f = self.held.as_ref().ok_or(std::io::ErrorKind::NotFound)?;
        let name: Vec<u16> = to.as_os_str().encode_wide().collect();
        let at = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
        let size = at + (name.len() + 1) * 2;
        let mut b = vec![0u64; size.div_ceil(8) + 1]; // hizali ve sonu sifir
        unsafe {
            let p = b.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            (*p).FileNameLength = (name.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(name.as_ptr(), p.cast::<u8>().add(at).cast::<u16>(), name.len());
            SetFileInformationByHandle(HANDLE(f.as_raw_handle()), FileRenameInfo, p.cast(), size as u32)?;
        }
        Ok(())
    }

    /// Eskisi yedege alinir, yenisi yerine gecer ve acilir. Herhangi bir adim olmazsa eskisi geri konur.
    fn swap(mut self, start: impl Fn(&Path) -> std::io::Result<()>) -> Result<()> {
        let old = beside(&self.exe, OLD);
        let _ = fs::remove_file(&old);
        again(|| fs::rename(&self.exe, &old)).context("Eski sürüm yerinden alınamadı. Yeniden dene.")?;
        if let Err(e) = again(|| self.move_to(&self.exe)) {
            again(|| fs::rename(&old, &self.exe)).with_context(|| format!("Güncelleme yarım kaldı. Eski sürüm şu adla duruyor: {}", old.display()))?;
            bail!("Yeni sürüm yerine konamadı: {e}");
        }
        if let Err(e) = start(&self.exe) {
            if again(|| self.move_to(&self.new)).is_err() {
                self.held = None; // tutamac acikken ustune eskisi konamaz
            }
            again(|| fs::rename(&old, &self.exe)).with_context(|| format!("Güncelleme yarım kaldı. Eski sürüm şu adla duruyor: {}", old.display()))?;
            bail!("Yeni sürüm açılamadı: {e}");
        }
        self.held = None;
        Ok(())
    }
}

/// Baglantilari cozulmus yol. Ag klasorunde ve cok uzun yolda yoktur: yonetici olarak orada guncellenmez.
fn real_path(f: &File) -> Option<PathBuf> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::{FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW}};
    let mut b = [0u16; 512];
    let n = unsafe { GetFinalPathNameByHandleW(HANDLE(f.as_raw_handle()), &mut b, FILE_NAME_NORMALIZED) } as usize;
    let s = String::from_utf16(b.get(..n).filter(|b| !b.is_empty())?).ok()?;
    s.strip_prefix(r"\\?\").filter(|p| p.as_bytes().get(1) == Some(&b':') && p.encode_utf16().count() < 250).map(PathBuf::from)
}

/// Antivirus yeni dosyayi kisa sure tutabilir.
fn again<T>(f: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..20 {
        if let Ok(v) = f() {
            return Ok(v);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    f()
}

/// Yeni exe'yi pencere acmadan calistirir: bu PC'de hic baslamiyorsa eskisine dokunulmaz.
fn try_out(p: &Path) -> Result<()> {
    const FAIL: &str = "Yeni sürüm bu bilgisayarda açılamadı, eskisi yerinde kaldı.";
    let mut c = std::process::Command::new(p).arg("--dene").spawn().context(FAIL)?;
    let t = Instant::now();
    loop {
        if let Some(s) = c.try_wait()? {
            ensure!(s.code() == Some(ALIVE), FAIL);
            return Ok(());
        }
        if t.elapsed() > Duration::from_secs(30) {
            let _ = c.kill();
            let _ = c.wait();
            bail!(FAIL);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Program bir sure sorunsuz calisinca cagrilir. Guncellemeden sonraki ilk acilista yedek durur, ikincisinde silinir.
pub fn tidy(fresh: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = fs::remove_file(beside(&exe, NEW));
    if !fresh {
        let _ = fs::remove_file(beside(&exe, OLD));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn place(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cemodesk-guncelleme-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("Benim Cemo.exe"), "eski").unwrap();
        d
    }
    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn swap_keeps_a_working_exe_whatever_happens() {
        let d = place("degis");
        let exe = d.join("Benim Cemo.exe");
        let read = || fs::read_to_string(&exe).unwrap();
        let i = Info::of("9.0.0", "", b"yeni");
        let ok = |_: &Path| Ok(());
        // Yanlis icerik, bu PC'de acilmayan surum, vazgecme, baslatilamama: eskisi kalir, artik kalmaz.
        assert!(Ready::put(&exe, b"yenI", &i, ok).is_err());
        assert!(Ready::put(&exe, b"yeni", &i, |_| bail!("acilmadi")).is_err());
        drop(Ready::put(&exe, b"yeni", &i, ok).unwrap());
        assert_eq!((read().as_str(), names(&d)), ("eski", vec!["Benim Cemo.exe".to_string()]));
        let r = Ready::put(&exe, b"yeni", &i, ok).unwrap();
        assert!(fs::write(&r.new, "virus").is_err(), "dogrulanan dosya degistirilebildi");
        assert!(fs::rename(&r.new, d.join("x")).is_err(), "dogrulanan dosyanin yerine baskasi konabildi");
        assert!(r.swap(|_| Err(std::io::Error::other("yok"))).is_err());
        assert_eq!((read().as_str(), names(&d)), ("eski", vec!["Benim Cemo.exe".to_string()]));
        // Yenisi geri cekilemese bile (adi kapilmis) eskisi yerine doner.
        let new = beside(&exe, NEW);
        let r = Ready::put(&exe, b"yeni", &i, ok).unwrap();
        assert!(r.swap(|_| { fs::write(&new, "engel")?; Err(std::io::Error::other("yok")) }).is_err());
        assert_eq!(read(), "eski");
        fs::remove_file(&new).unwrap();
        assert_eq!(names(&d), ["Benim Cemo.exe"]);
        // Eski exe calisirken (acik tutamac, silinemez) de degisir.
        let run = OpenOptions::new().read(true).share_mode(1 | 4).open(&exe).unwrap();
        Ready::put(&exe, b"yeni", &i, ok).unwrap().swap(|p| { assert_eq!(p, exe); Ok(()) }).unwrap();
        assert_eq!((read().as_str(), names(&d)), ("yeni", vec!["Benim Cemo.cemodesk-onceki.exe".to_string(), "Benim Cemo.exe".into()]));
        drop(run);
        fs::remove_dir_all(d).unwrap();
    }

    /// Dogrulamadan sonra klasor yolu baska yere cevrilse de calisan, dogrulanan dosyadir.
    #[test]
    fn redirected_folder_changes_nothing() {
        let d = place("yonlendir");
        let (real, bad, way) = (d.join("gercek"), d.join("sahte"), d.join("yol"));
        for x in [&real, &bad] {
            fs::create_dir(x).unwrap();
            fs::write(x.join("Benim Cemo.exe"), "eski").unwrap();
        }
        let link = |to: &Path| {
            let _ = fs::remove_dir(&way);
            assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&way).arg(to).stdout(std::process::Stdio::null()).status().unwrap().success());
        };
        link(&real);
        let i = Info::of("9.0.0", "", b"yeni");
        let r = Ready::put(&way.join("Benim Cemo.exe"), b"yeni", &i, |p| {
            link(&bad);
            fs::write(bad.join(p.file_name().unwrap()), "virus").unwrap();
            assert_eq!(fs::read_to_string(p).unwrap(), "yeni");
            Ok(())
        }).unwrap();
        assert!(fs::rename(&real, d.join("x")).is_err(), "acik dosyanin klasoru tasinabildi");
        r.swap(|p| { assert_eq!(fs::read_to_string(p)?, "yeni"); Ok(()) }).unwrap();
        assert_eq!(fs::read_to_string(real.join("Benim Cemo.exe")).unwrap(), "yeni");
        assert_eq!(fs::read_to_string(bad.join("Benim Cemo.exe")).unwrap(), "eski");
        fs::remove_dir(&way).unwrap();
        fs::remove_dir_all(d).unwrap();
    }

    /// Dosya kilitliyken de calistirilabilmeli: hem deneme hem son acilis.
    #[test]
    fn locked_file_still_runs() {
        let d = place("calis");
        let b = fs::read("C:/Windows/System32/where.exe").unwrap();
        let run = |p: &Path| std::process::Command::new(p).arg("/?").stdout(std::process::Stdio::null()).status();
        let r = Ready::put(&d.join("Benim Cemo.exe"), &b, &Info::of("9.0.0", "", &b), |p| Ok(run(p).map(drop)?)).unwrap();
        r.swap(|p| run(p).map(drop)).unwrap();
        fs::remove_dir_all(d).unwrap();
    }

    /// Yerel sunucu: `files` disindaki her adrese 404.
    async fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let mut b = vec![0; 4096];
                let n = c.read(&mut b).await.unwrap();
                let path = String::from_utf8_lossy(&b[..n]).split(' ').nth(1).unwrap().to_string();
                let (code, body) = files.iter().find(|f| f.0 == path).map_or(("404 Not Found", &[][..]), |f| ("200 OK", &f.1));
                let _ = c.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await;
                let _ = c.write_all(body).await;
            }
        });
        at
    }

    #[tokio::test]
    async fn server_can_not_push_foreign_files() {
        let (k, thief) = (SecretKey::generate(), SecretKey::generate());
        let i = Info::of("9.0.0", "", b"exe");
        let info = |k| format!("/latest/download/{}", release::INFO).to_string().pipe(|p| vec![(p, release::pack(k, &i).unwrap())]);
        let u = Update::new();
        assert_eq!(u.look(&serve(info(&k)).await, &k.public()).await.unwrap(), i);
        assert!(u.look(&serve(info(&thief)).await, &k.public()).await.is_err(), "calinmis hesap");
        assert!(u.look(&serve(vec![]).await, &k.public()).await.unwrap_err().is::<reqwest::Error>());
        let big = serve(vec![("/x".into(), vec![0; 5000])]).await;
        assert!(u.get(&format!("{big}/x"), 4999, |_| {}).await.is_err());
        assert_eq!(u.get(&format!("{big}/x"), 5000, |_| {}).await.unwrap().len(), 5000);
    }

    trait Pipe: Sized {
        fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T { f(self) }
    }
    impl Pipe for String {}

    /// Uctan uca deneme icin tek kullanimlik anahtarla imzali sahte yayin hazirlar (scratchpad betigi cagirir).
    #[test]
    #[ignore]
    fn make_trial_release() {
        let d = PathBuf::from(std::env::var("CEMOTEX_DENEME").unwrap());
        let k = SecretKey::generate();
        let exe = fs::read(d.join(release::EXE)).unwrap();
        fs::write(d.join(release::INFO), release::pack(&k, &Info::of(VERSION, "Üstteki çubuk yenilendi, oda daha akıcı.", &exe)).unwrap()).unwrap();
        fs::write(d.join("anahtar.txt"), release::hex(k.public().as_bytes())).unwrap();
    }

    /// Gercek GitHub'a gercek https: sertifika denetimi calisiyor, olmayan dosya 404.
    #[tokio::test]
    #[ignore]
    async fn github_answers_over_https() {
        let u = Update::new();
        let b = u.get("https://github.com/robots.txt", 1 << 20, |_| {}).await.unwrap();
        assert!(!b.is_empty());
        let e = u.look("https://github.com/n0-computer/iroh/releases", &SecretKey::generate().public()).await.unwrap_err();
        println!("{e:#}");
        assert_eq!(e.downcast_ref::<reqwest::Error>().and_then(|e| e.status()).map(|s| s.as_u16()), Some(404));
        assert!(u.get("https://expired.badssl.com/", 1 << 20, |_| {}).await.is_err(), "gecersiz sertifika kabul edildi");
    }
}
