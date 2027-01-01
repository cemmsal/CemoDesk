//! Dosya gonderme ve pano resmi: birebir baglantida, goruntuden ayri ve en dusuk oncelikli akislarda.
//! Gelen hicbir sey kendiliginden acilmaz. Dosya her seferinde sorulur, program turleri hic alinmaz,
//! "internetten geldi" isareti konur ve Windows'un virus denetiminden gecirilir.
use crate::{clip::{Clip, Pic}, net::{Shared, link_info}, proto::*, rate::Rate};
use anyhow::{Result, anyhow, bail};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::{
    fs::File, io::{Read, Seek, SeekFrom, Write}, path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use tokio::{sync::{Notify, oneshot}, task::spawn_blocking, time::timeout};

/// Tek dosyanin ve sikistirilmis pano resminin en buyuk hali.
pub const MAX_FILE: u64 = 8 * 1024 * 1024 * 1024;
const MAX_PIC: usize = 24 * 1024 * 1024;
pub const MAX_AT_ONCE: usize = 20;
/// Cevap bekleme suresi, sn. Gonderen biraz daha bekler.
pub const ASK_SECS: u64 = 60;
const BLOCK: usize = 256 * 1024;
/// Ust uste bu kadar alinmayan ya da vazgecilen istekten sonra bu baglantida bir daha sorulmaz.
const PATIENCE: u8 = 4;
/// Inen dosya once bu adla baslayan gecici bir klasorde durur.
const PART: &str = "yarim-";
/// Soru ekranda en az bu kadar durmadan kabul edilemez.
pub const ARM: Duration = Duration::from_millis(900);

const NO: u8 = 0;
const GO: u8 = 1;
const DONE: u8 = 2;
const STOPPED: u8 = 3;
const BUSY: u8 = 4;
const KIND: u8 = 5;
const SPACE: u8 = 6;
const MUTED: u8 = 7;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub(crate) enum Head { Image { len: u32 }, File { name: String, size: u64 } }

// ---- Ad ve tur ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Known, Odd, Bad }

/// Cift tiklaninca program calistiran, ayar degistiren ya da "internetten geldi" isaretini asan turler.
const BAD: &str = " ade adp ani app appcontent-ms application appref-ms appx appxbundle appinstaller asp aspx bas bat bgi cab cer chm class cmd cnt com cpl crt csh cur der desktop \
 deskthemepack diagcab diagcfg diagpkg dll docm dotm drv efi elf exe fon fxp gadget grp hlp hpj hta htc ht img inf ins iqy iso isp its jar jnlp js jse ksh lib library-ms lnk local mad maf mag mam \
 maq mar mas mat mau mav maw mcf mda mdb mde mdt mdw mdz mht mhtml msc msg msh msh1 msh1xml msh2 msh2xml mshxml msi msix msixbundle msp mst msu ocx odc ops osd oqy pcd pif pl plg potm \
 ppam ppsm pptm prf prg printerexport ps1 ps1xml ps2 ps2xml psc1 psc2 psd1 psm1 pst py pyc pyo pyw pyz pyzw rdp reg rqy scf scr sct search-ms searchconnector-ms settingcontent-ms sh shb shs \
 slk sldm sys theme themepack tmp udl url vb vbe vbp vbs vhd vhdx vsix vsmacros vsw vxd webpnp website wim wbk ws wsb wsc wsf wsh xbap xla xlam xll xlm xlsb xlsm xltm xnk xps xsl xslt vba ahk ahk2 au3 a3x kix rb rbw lua tcl php vbscript ps1xml psrc pssc cdxml xbap bash zsh command run apk dmg pkg deb rpm wsl wslx sln vcxproj csproj proj targets wll ecf drvx ";
const KNOWN: &str = " jpg jpeg png gif webp bmp tif tiff heic heif avif ico raw cr2 cr3 nef arw dng psd \
 mp4 mkv mov avi webm wmv m4v mp3 wav flac ogg opus m4a aac wma srt sub \
 pdf txt md csv log json xml docx xlsx pptx odt ods odp rtf epub \
 zip rar 7z gz tar ttf otf lrcat xmp ";

/// Son noktadan sonrasi, kucuk harf.
fn ext(name: &str) -> String {
    name.trim_end_matches(['.', ' ']).rsplit_once('.').map_or(String::new(), |e| e.1.trim().to_lowercase())
}

pub fn kind(name: &str) -> Kind {
    let e = ext(name);
    let low = name.to_lowercase();
    let has = |l: &str| !e.is_empty() && !e.contains(' ') && l.split_whitespace().any(|x| x == e);
    if has(BAD) || low == "desktop.ini" || low == "autorun.inf" {
        Kind::Bad
    } else if has(KNOWN) {
        Kind::Known
    } else {
        Kind::Odd
    }
}

/// Karsidan gelen ad yalnizca bir dosya adi olabilir: klasor, aygit adi, gizli harf ya da akis adi olamaz.
pub fn safe_name(s: &str) -> Option<String> {
    let s = s.rsplit(['/', '\\']).next()?;
    let hidden = |c: char| c.is_control() || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}');
    let s: String = s.chars().filter(|c| !hidden(*c)).map(|c| match c { '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_', c if c.is_whitespace() => ' ', c => c }).collect();
    let s = s.split(' ').filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    let s = s.trim_end_matches(['.', ' ']);
    if s.is_empty() {
        return None;
    }
    // Uzun adin ortasi kisalir; tur gorunur kalir.
    let (stem, e) = s.rsplit_once('.').map_or((s, String::new()), |(a, b)| (a, format!(".{b}")));
    let e = if e.chars().count() > 20 { String::new() } else { e };
    let mut short = if e.is_empty() && stem.len() < s.len() { s.to_string() } else { stem.to_string() };
    while short.encode_utf16().count() + e.encode_utf16().count() > 120 {
        short.pop();
    }
    let base = short.split('.').next().unwrap_or("").trim().to_uppercase();
    let port = |p: &str| base.strip_prefix(p).is_some_and(|r| r.chars().count() == 1 && r.chars().all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')));
    let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") || port("COM") || port("LPT");
    let out = format!("{}{}{e}", if device { "_" } else { "" }, short.trim_end_matches(' '));
    let out = out.trim_end_matches(['.', ' ']);
    (!out.is_empty()).then(|| out.to_string())
}

pub fn size_text(n: u64) -> String {
    let f = n as f64;
    let s = match n {
        0..1024 => return format!("{n} bayt"),
        1024..1_048_576 => format!("{:.0} KB", f / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", f / 1_048_576.0),
        _ => format!("{:.2} GB", f / 1_073_741_824.0),
    };
    s.replace('.', ",")
}

/// Adi ne olursa olsun Windows programi mi ("foto.jpg" adli exe)?
fn is_program(f: &mut File) -> std::io::Result<bool> {
    // None: dosya o kadar uzun degil. Okuma hatasi "program degil" sayilmaz.
    let mut read = |at: u64, n: usize| {
        let mut b = vec![0; n];
        match f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut b)) {
            Ok(()) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e),
        }
    };
    let Some(h) = read(0, 64)?.filter(|h| h.starts_with(b"MZ")) else { return Ok(false) };
    Ok(read(u32::from_le_bytes(h[60..].try_into().unwrap()) as u64, 2)?.is_some_and(|s| matches!(&s[..], b"PE" | b"NE" | b"LE" | b"LX")))
}

/// Arsivin icinde calistirilabilir dosya var mi? Yalnizca icindekiler listesi okunur, hicbir sey acilmaz.
#[derive(Debug, PartialEq)]
pub(crate) enum Pack { Clean, Has(String), Unseen }

fn peek(f: &mut File) -> std::io::Result<Pack> {
    let len = f.metadata()?.len();
    let tail = len.min(65_557);
    f.seek(SeekFrom::Start(len - tail))?;
    let mut b = vec![0; tail as usize];
    f.read_exact(&mut b)?;
    let Some(i) = (0..b.len().saturating_sub(21)).rev().find(|i| b[*i..].starts_with(b"PK\x05\x06")) else { return Ok(Pack::Unseen) };
    let n32 = |b: &[u8], i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let n16 = |b: &[u8], i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes(x.try_into().unwrap()) as usize);
    let (Some(count), Some(size), Some(at)) = (n16(&b, i + 10), n32(&b, i + 12), n32(&b, i + 16)) else { return Ok(Pack::Unseen) };
    if count == 0xffff || size > 8 << 20 || at as u64 + size as u64 > len {
        return Ok(Pack::Unseen);
    }
    f.seek(SeekFrom::Start(at as u64))?;
    let mut d = vec![0; size as usize];
    f.read_exact(&mut d)?;
    let (mut p, mut unseen) = (0, false);
    for _ in 0..count {
        let (true, Some(n), Some(x), Some(c)) = (d[p.min(d.len())..].starts_with(b"PK\x01\x02"), n16(&d, p + 28), n16(&d, p + 30), n16(&d, p + 32)) else { return Ok(Pack::Unseen) };
        let Some(name) = d.get(p + 46..p + 46 + n) else { return Ok(Pack::Unseen) };
        let name = String::from_utf8_lossy(name);
        let last = name.rsplit(['/', '\\']).next().unwrap_or("");
        if kind(last) == Kind::Bad {
            return Ok(Pack::Has(safe_name(last).unwrap_or_default()));
        }
        unseen |= matches!(ext(last).as_str(), "zip" | "rar" | "7z" | "gz" | "tar"); // ic ice arsiv
        p += 46 + n + x + c;
    }
    Ok(if unseen { Pack::Unseen } else { Pack::Clean })
}

fn look_inside(p: &Path) -> Option<String> {
    let r = match ext(&p.file_name()?.to_string_lossy()).as_str() {
        "zip" => File::open(p).and_then(|mut f| peek(&mut f)).unwrap_or(Pack::Unseen),
        "rar" | "7z" | "gz" | "tar" => Pack::Unseen,
        _ => return None,
    };
    match r {
        Pack::Clean => None,
        Pack::Has(n) => Some(format!("Dikkat: arşivin içinde program var ({n}). Beklemiyorsan açma.")),
        Pack::Unseen => Some("Arşivin içine bakılamadı. Açmadan önce arkadaşına ne olduğunu sor.".into()),
    }
}

// ---- Diskte ----

/// Yarida birakilan akis "bitti" sayilmasin: dusurulunce iptal edilir.
struct Cut(Option<SendStream>);
impl Drop for Cut {
    fn drop(&mut self) {
        if let Some(t) = &mut self.0 {
            let _ = t.reset(0u8.into());
        }
    }
}

/// Gecici klasor; is nasil biterse bitsin silinir.
struct Part(PathBuf);
impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wide(p: &Path) -> windows::core::HSTRING {
    windows::core::HSTRING::from(p.as_os_str())
}

fn free_space(dir: &Path) -> u64 {
    let mut n = 0;
    let r = unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&wide(dir), Some(&mut n), None, None) };
    if r.is_ok() { n } else { 0 }
}

/// Var olan dosyanin ustune asla yazmaz.
fn settle(part: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    use windows::Win32::Storage::FileSystem::*;
    let (stem, e) = name.rsplit_once('.').map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
    for i in 1..1000 {
        let to = dir.join(if i == 1 { name.to_string() } else { format!("{stem} ({i}){e}") });
        if unsafe { MoveFileExW(&wide(part), &wide(&to), MOVE_FILE_FLAGS(0)) }.is_ok() {
            return Ok(to);
        }
        if !to.exists() {
            break;
        }
    }
    bail!("dosya yerine konamadı")
}

/// Windows'un tarayicilar icin sundugu yol: isareti koyar ve virus programina denetletir. false: engellendi.
fn checked_by_windows(p: &Path) -> bool {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = (|| {
            let a: IAttachmentExecute = CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER).ok()?;
            a.SetLocalPath(&wide(p)).ok()?;
            a.SetSource(windows::core::w!("about:internet")).ok()?;
            Some(a.Save().is_ok())
        })();
        if com {
            CoUninitialize();
        }
        r.unwrap_or(false) && p.exists()
    }
}

// ---- Oturum ----

pub struct Job { pub name: String, pub size: u64, pub done: AtomicU64, pub going: AtomicBool, /** 0 suruyor, 1 durduruldu, 2 son asama: artik durdurulmaz, birazdan biter. */ state: AtomicU8, stop: Notify }
impl Job {
    fn new(name: String, size: u64) -> Arc<Self> {
        Arc::new(Self { name, size, done: Default::default(), going: Default::default(), state: Default::default(), stop: Notify::new() })
    }
    pub fn cancel(&self) {
        if self.state.compare_exchange(0, 1, SeqCst, SeqCst).is_ok() {
            self.stop.notify_one();
        }
    }
    /// Son asamaya gecer. Ya durdurulmustur ya da bundan sonra durdurulamaz: kullaniciya yanlis sonuc soylenmez.
    fn seal(&self) -> Result<()> {
        self.state.compare_exchange(0, 2, SeqCst, SeqCst).map(|_| ()).map_err(|_| anyhow!("Durduruldu."))
    }
    pub fn sealed(&self) -> bool {
        self.state.load(SeqCst) == 2
    }
    pub fn part(&self) -> f32 {
        if self.size == 0 { 1.0 } else { self.done.load(SeqCst) as f32 / self.size as f32 }
    }
}

pub struct Offer { pub no: u64, pub name: String, pub size: u64, pub kind: Kind, pub since: Instant, shown: Option<Instant>, reply: Option<oneshot::Sender<bool>> }
impl Offer {
    /// Ekranda ilk gorundugu andan beri gecen sure.
    pub fn seen(&mut self) -> Duration {
        self.shown.get_or_insert_with(Instant::now).elapsed()
    }
    pub fn open(&self) -> bool {
        self.reply.is_some()
    }
}

/// Gonderilmek istenen dosya; `bad` doluysa gitmez.
pub struct Item { pub path: PathBuf, pub name: String, pub size: u64, pub bad: Option<String> }

/// Diske bakar; ag surucusu bekletebilecegi icin arayuzde cagrilmaz.
pub fn inspect(list: Vec<PathBuf>) -> Vec<Item> {
    list.into_iter().take(MAX_AT_ONCE).map(|path| {
        let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let m = std::fs::metadata(&path).ok();
        let size = m.as_ref().map_or(0, |m| m.len());
        let bad = match &m {
            Some(m) if m.is_dir() => Some("Klasör gönderilemez, önce zip yap".into()),
            _ if kind(&name) == Kind::Bad => Some("Güvenlik için bu tür gönderilmez".into()),
            Some(_) if size > MAX_FILE => Some(format!("Çok büyük, en fazla {}", size_text(MAX_FILE))),
            Some(_) => match File::open(&path) {
                Ok(mut f) => match is_program(&mut f) {
                    Ok(false) => None,
                    Ok(true) => Some("Bu bir program, güvenlik için gönderilmez".into()),
                    Err(_) => Some("Dosya okunamadı".into()),
                },
                Err(_) => Some("Dosya açılamadı".into()),
            },
            None => Some("Dosya açılamadı".into()),
        };
        Item { path, name, size, bad }
    }).collect()
}

#[derive(Clone)]
pub struct Told { pub text: String, pub good: bool, pub at: Instant, pub folder: Option<PathBuf>, pub warn: Option<String> }

#[derive(Default)]
pub struct St { pub offer: Option<Offer>, pub inn: Option<Arc<Job>>, pub out: Option<Arc<Job>>, pub told: Option<Told>, next: u64, pub wait: usize, bad: u8 }

/// Pano resminin durumu: 0 yok, 1 gidiyor, 2 karsida.
pub const PIC_GOING: u8 = 1;
pub const PIC_THERE: u8 = 2;

type Allowed = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct Desk {
    conn: Connection,
    /// Karsinin surumu dosya ve resim alabiliyor.
    pub able: bool,
    pub who: String,
    id: String,
    sh: Arc<Shared>,
    clip: Arc<Clip>,
    clip_ok: Allowed,
    dir: PathBuf,
    st: Mutex<St>,
    pub pic: (AtomicU8, Mutex<Option<Instant>>),
    pic_turn: AtomicU64,
    /// Panoya bu baglantidan yazilan son resim.
    pic_seq: std::sync::atomic::AtomicU32,
    pic_in: tokio::sync::Mutex<()>,
    /// Ayni anda tek resim sikistirilir.
    pic_out: Arc<tokio::sync::Mutex<()>>,
    out_gate: tokio::sync::Mutex<()>,
}

fn folder() -> PathBuf {
    if cfg!(any(test, feature = "onizleme")) { std::env::temp_dir().join(format!("cemodesk-dene-{}", std::process::id())) } else { crate::guide::known(&windows::Win32::UI::Shell::FOLDERID_Downloads).join("CemoDesk") }
}

fn why(code: u8) -> &'static str {
    match code {
        BUSY => "Karşı tarafta başka bir dosya sırada. Biraz sonra yeniden dene.",
        KIND => "Karşı taraf bu türü kabul etmiyor.",
        SPACE => "Karşı tarafın diskinde yer yok.",
        MUTED => "Karşı taraf bu bağlantıda artık dosya almıyor.",
        STOPPED => "Dosya karşı tarafta engellendi ya da kaydedilemedi.",
        _ => "Karşı taraf dosyayı almadı.",
    }
}

impl Desk {
    pub fn new(sh: &Arc<Shared>, conn: &Connection, caps: u8, who: String, id: String, clip: Arc<Clip>, clip_ok: impl Fn() -> bool + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { conn: conn.clone(), able: caps & CAP_BULK != 0, who, id, sh: sh.clone(), clip, clip_ok: Arc::new(clip_ok), dir: folder(), st: Default::default(), pic: Default::default(), pic_turn: Default::default(), pic_seq: Default::default(), pic_in: Default::default(), pic_out: Default::default(), out_gate: Default::default() })
    }
    pub fn st(&self) -> MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn conn(&self) -> usize {
        self.conn.stable_id()
    }
    /// Yalnizca ekranda gorulen istege cevap verir: o sirada yerine baska dosya gelmis olabilir.
    pub fn answer(&self, no: u64, yes: bool) {
        let mut s = self.st();
        if let Some(o) = s.offer.as_mut().filter(|o| o.no == no) && (!yes || o.seen() >= ARM) && let Some(r) = o.reply.take() {
            let _ = r.send(yes);
        }
    }
    /// Panoda daha yeni bir sey var: giden resim birakilir.
    pub fn newer(&self) {
        self.pic_turn.fetch_add(1, SeqCst);
        self.pic.0.store(0, SeqCst);
    }
    pub(crate) fn tell(&self, text: impl Into<String>, good: bool) {
        self.st().told = Some(Told { text: text.into(), good, at: Instant::now(), folder: None, warn: None });
        self.sh.repaint();
    }

    // ---- Giden ----

    /// Sirayla gonderir; karsi taraf her birini ayri onaylar.
    pub async fn send(self: Arc<Self>, files: Vec<PathBuf>) {
        let n = files.len();
        {
            let mut s = self.st();
            if s.wait + n > MAX_AT_ONCE {
                drop(s);
                return self.tell("Sırada çok dosya var, önce onlar bitsin.", false);
            }
            s.wait += n;
        }
        let _turn = self.out_gate.lock().await;
        for p in files {
            self.st().wait -= 1;
            if self.conn.close_reason().is_some() {
                continue;
            }
            let name = p.file_name().and_then(|n| safe_name(&n.to_string_lossy())).unwrap_or_default();
            let r = self.push(&p, &name).await;
            self.st().out = None;
            match r {
                Ok(()) => {
                    self.sh.note(&self.who, &self.id, format!("Ona dosya gönderdin: {name}"));
                    self.tell(format!("{name} gönderildi"), true);
                }
                Err(e) => self.tell(format!("{name}: {e}"), false),
            }
            // Bir sonraki, oncekinin sonucu okunmadan ustune yazmasin.
            tokio::time::sleep(Duration::from_millis(if cfg!(test) { 20 } else { 700 })).await;
        }
    }

    async fn push(&self, path: &Path, name: &str) -> Result<()> {
        if !self.able {
            bail!("Arkadaşının CemoDesk'i dosya almayı bilmiyor, 0.16 ya da yenisi gerekir.");
        }
        if name.is_empty() || kind(name) == Kind::Bad {
            bail!("Güvenlik için program, betik ve kısayol dosyaları gönderilmez.");
        }
        let p = path.to_path_buf();
        let (file, size) = spawn_blocking(move || {
            let mut f = File::open(&p).map_err(|_| anyhow!("Dosya açılamadı. Klasörse önce zip yap."))?;
            let m = f.metadata()?;
            if !m.is_file() { bail!("Klasör gönderilemez, önce zip yap.") }
            if is_program(&mut f)? { bail!("Bu bir program, güvenlik için gönderilmez.") }
            f.rewind()?;
            Ok((f, m.len()))
        }).await??;
        if size > MAX_FILE {
            bail!("En fazla {} gönderilebilir.", size_text(MAX_FILE));
        }
        let job = Job::new(name.into(), size);
        self.st().out = Some(job.clone());
        self.sh.repaint();
        let open = async {
            let (mut tx, rx) = timeout(Duration::from_secs(15), self.conn.open_bi()).await.map_err(|_| anyhow!("Karşı taraf cevap vermiyor."))?.map_err(|_| anyhow!("Bağlantı bitti."))?;
            tx.set_priority(-3)?; // goruntu, ses ve kameradan sonra
            timeout(Duration::from_secs(15), send(&mut tx, &Head::File { name: job.name.clone(), size })).await.map_err(|_| anyhow!("Karşı taraf cevap vermiyor."))??;
            Ok::<_, anyhow::Error>((tx, rx))
        };
        let (mut tx, mut rx) = tokio::select! { r = open => r?, _ = job.stop.notified() => bail!("Vazgeçtin.") };
        let r = tokio::select! {
            r = self.pour(&mut tx, &mut rx, file, &job) => r,
            _ = job.stop.notified() => Err(anyhow!("Vazgeçtin.")),
        };
        if r.is_err() {
            let _ = tx.reset(0u8.into());
        }
        r
    }

    async fn pour(&self, tx: &mut SendStream, rx: &mut RecvStream, mut file: File, job: &Arc<Job>) -> Result<()> {
        let lost = |_| anyhow!("Gönderim yarıda kaldı.");
        let mut b = [0u8; 1];
        timeout(Duration::from_secs(ASK_SECS + 20), rx.read_exact(&mut b)).await.map_err(|_| anyhow!("Cevap gelmedi."))?.map_err(|_| anyhow!("Cevap gelmedi."))?;
        if b[0] != GO {
            bail!(why(b[0]));
        }
        job.going.store(true, SeqCst);
        self.sh.repaint();
        let (mut left, mut pace) = (job.size, Tempo::new());
        while left > 0 {
            let want = left.min(pace.block()) as usize;
            let (f, buf) = spawn_blocking(move || {
                let mut b = vec![0u8; want];
                file.read_exact(&mut b).map(|_| (file, b))
            }).await?.map_err(|_| anyhow!("Dosya okunurken değişti ya da kapandı."))?;
            file = f;
            // Karsi taraf durdurduysa nedenini soylemis olabilir.
            if timeout(Duration::from_secs(40), tx.write_all(&buf)).await.map_err(|_| anyhow!("Gönderim yarıda kaldı."))?.is_err() {
                let code = timeout(Duration::from_secs(2), rx.read_exact(&mut b)).await;
                bail!(if matches!(code, Ok(Ok(_))) { why(b[0]) } else { "Karşı taraf durdurdu." });
            }
            left -= want as u64;
            job.done.fetch_add(want as u64, SeqCst);
            self.sh.repaint();
            pace.wait(want, link_info(&self.conn)).await;
        }
        job.seal()?; // son baytlar gitti: bundan sonra karsi taraf dosyayi alir
        self.sh.repaint();
        tx.finish()?;
        timeout(Duration::from_secs(180), rx.read_exact(&mut b)).await.map_err(|_| anyhow!("Karşı taraf kaydettiğini bildirmedi."))?.map_err(lost)?;
        if b[0] != DONE {
            bail!(why(b[0]));
        }
        Ok(())
    }

    /// Kopyalanan resim. Yenisi gelirse eskisi birakilir.
    pub async fn show(self: Arc<Self>, pic: Pic) {
        let turn = self.pic_turn.fetch_add(1, SeqCst) + 1;
        let fresh = || self.pic_turn.load(SeqCst) == turn;
        self.picture(PIC_GOING);
        let work = async {
            let gate = self.pic_out.clone().lock_owned().await;
            if !(self.clip_ok)() {
                bail!("izin yok");
            }
            let b = spawn_blocking(move || { let _gate = gate; pic.pack() }).await??;
            if b.len() > MAX_PIC {
                bail!("büyük");
            }
            let (tx, mut rx) = self.conn.open_bi().await?;
            let mut hold = Cut(Some(tx));
            let tx = hold.0.as_mut().unwrap();
            tx.set_priority(-2)?;
            send(tx, &Head::Image { len: b.len() as u32 }).await?;
            let (mut pace, mut at) = (Tempo::new(), 0);
            while at < b.len() {
                // Izin yolda kapatilirsa kalani gitmez; yarim resim karsida yazilmaz.
                if !(self.clip_ok)() {
                    bail!("izin yok");
                }
                let n = (b.len() - at).min(pace.block() as usize);
                tx.write_all(&b[at..at + n]).await?;
                at += n;
                if at < b.len() {
                    pace.wait(n, link_info(&self.conn)).await;
                }
            }
            if !fresh() || !(self.clip_ok)() {
                bail!("eskidi");
            }
            tx.finish()?;
            hold.0 = None;
            let mut a = [0u8; 1];
            rx.read_exact(&mut a).await?;
            if a[0] != DONE { bail!("almadı") }
            Ok::<_, anyhow::Error>(())
        };
        let stale = async { while fresh() { tokio::time::sleep(Duration::from_millis(50)).await } };
        let r = tokio::select! { r = timeout(Duration::from_secs(600), work) => r.is_ok_and(|r| r.is_ok()), _ = stale => return };
        if fresh() {
            self.picture(if r { PIC_THERE } else { 0 });
        }
    }

    fn picture(&self, s: u8) {
        *self.pic.1.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        self.pic.0.store(s, SeqCst);
        self.sh.repaint();
    }

    // ---- Gelen ----

    /// Karsinin actigi akislari alir; baglantiyla birlikte biter.
    pub async fn run(self: Arc<Self>) -> Result<()> {
        if !self.able {
            return std::future::pending().await;
        }
        struct Gone(Arc<Desk>);
        impl Drop for Gone {
            fn drop(&mut self) {
                let mut s = self.0.st();
                s.offer = None;
                [s.inn.take(), s.out.take()].into_iter().flatten().for_each(|j| j.cancel());
            }
        }
        let _gone = Gone(self.clone());
        let mut set = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                s = self.conn.accept_bi() => {
                    let (mut tx, mut rx) = s?;
                    if set.len() >= 4 {
                        let _ = (tx.reset(0u8.into()), rx.stop(0u8.into()));
                        continue;
                    }
                    let me = self.clone();
                    set.spawn(async move { let _ = me.take(tx, rx).await; });
                }
                Some(_) = set.join_next(), if !set.is_empty() => {}
            }
        }
    }

    async fn take(&self, mut tx: SendStream, mut rx: RecvStream) -> Result<()> {
        match timeout(Duration::from_secs(10), recv_max::<Head>(&mut rx, MAX_HELLO)).await?? {
            Head::Image { len } => {
                let ok = self.take_pic(len as usize, &mut rx).await.is_ok();
                say(&mut tx, if ok { DONE } else { NO }).await
            }
            Head::File { name, size } => {
                let code = self.take_file(&name, size, &mut tx, &mut rx).await;
                let _ = rx.stop(0u8.into());
                say(&mut tx, code).await
            }
        }
    }

    async fn take_pic(&self, len: usize, rx: &mut RecvStream) -> Result<()> {
        // Resim yoldayken panoya baska sey girerse o daha yenidir; onceki resim bundan sayilmaz.
        let at = self.clip.seq();
        let _one = self.pic_in.lock().await;
        if len > MAX_PIC || !(self.clip_ok)() {
            bail!("izin yok");
        }
        // Bellek, soylenen boya gore degil gelen veriye gore buyur.
        let (mut b, mut part) = (vec![], vec![0u8; 64 * 1024]);
        let t0 = Instant::now();
        while let Some(n) = timeout(Duration::from_secs(30), rx.read(&mut part)).await?? {
            if t0.elapsed() > Duration::from_secs(600) {
                bail!("cok yavas");
            }
            if b.len() + n > len {
                bail!("fazla veri");
            }
            b.extend_from_slice(&part[..n]);
        }
        if b.len() != len {
            bail!("eksik");
        }
        let (clip, ok, mine) = (self.clip.clone(), self.clip_ok.clone(), self.pic_seq.load(SeqCst));
        let n = spawn_blocking(move || {
            let pic = Pic::unpack(&b)?;
            clip.receive_pic(pic, || ok() && [at, mine].contains(&clip.seq())).ok_or(anyhow!("pano yazılamadı"))
        }).await??;
        self.pic_seq.store(n, SeqCst);
        Ok(())
    }

    /// Donen sayi karsiya soylenir.
    async fn take_file(&self, name: &str, size: u64, tx: &mut SendStream, rx: &mut RecvStream) -> u8 {
        let Some(name) = safe_name(name) else { return KIND };
        let kind = kind(&name);
        if kind == Kind::Bad || size > MAX_FILE {
            return KIND;
        }
        let (ask, answer) = oneshot::channel();
        let no;
        {
            let mut s = self.st();
            if s.bad >= PATIENCE {
                return MUTED;
            }
            if s.offer.is_some() || s.inn.is_some() {
                return BUSY;
            }
            s.next += 1;
            no = s.next;
            s.offer = Some(Offer { no, name: name.clone(), size, kind, since: Instant::now(), shown: None, reply: Some(ask) });
        }
        crate::sys::play(crate::sys::Tone::Ask);
        self.sh.nudge();
        // Gonderen beklerken bir sey yollamaz: veri ya da kapanis vazgecme sayilir.
        let mut one = [0u8; 1];
        let yes = tokio::select! {
            a = answer => a.unwrap_or(false),
            _ = rx.read(&mut one) => false,
            _ = tokio::time::sleep(Duration::from_secs(ASK_SECS)) => false,
        };
        let job = Job::new(name.clone(), size);
        {
            // Istek, yerini ayni kilit altinda indirmeye birakir: araya baska dosya giremez.
            let mut s = self.st();
            s.offer.take_if(|o| o.no == no);
            if yes {
                s.inn = Some(job.clone());
            } else {
                s.bad += 1;
            }
        }
        self.sh.repaint();
        if !yes {
            return NO;
        }
        let r = tokio::select! {
            r = self.keep(&job, tx, rx) => r,
            _ = job.stop.notified() => Err(anyhow!("Durdurdun.")),
        };
        self.st().inn = None;
        match r {
            Ok(()) => {
                self.st().bad = 0;
                DONE
            }
            Err(e) => {
                let space = e.to_string().starts_with("Diskte");
                self.tell(format!("{name}: {e}"), false);
                if space { SPACE } else { STOPPED }
            }
        }
    }

    async fn keep(&self, job: &Arc<Job>, tx: &mut SendStream, rx: &mut RecvStream) -> Result<()> {
        let (dir, size) = (self.dir.clone(), job.size);
        let (mut file, part) = spawn_blocking(move || -> Result<_> {
            std::fs::create_dir_all(&dir).map_err(|_| anyhow!("İndirilenler klasörüne yazılamadı."))?;
            if free_space(&dir) < size.saturating_add(512 << 20) {
                bail!("Diskte yeterli yer yok.");
            }
            let p = dir.join(format!("{PART}{:016x}", rand::random::<u64>()));
            std::fs::create_dir(&p).map_err(|_| anyhow!("İndirilenler klasörüne yazılamadı."))?;
            let p = Part(p);
            let _ = unsafe { windows::Win32::Storage::FileSystem::SetFileAttributesW(&wide(&p.0), windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN) };
            let f = File::options().write(true).create_new(true).open(p.0.join(PART)).map_err(|_| anyhow!("İndirilenler klasörüne yazılamadı."))?;
            // Isaret ilk bayttan once konur: yarida da kalsa internetten gelmis sayilir.
            let mut zone = p.0.join(PART).into_os_string();
            zone.push(":Zone.Identifier");
            std::fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n").map_err(|_| anyhow!("Bu diske Windows'un güvenlik işareti konamıyor, alınmadı."))?;
            Ok((f, Arc::new(p)))
        }).await??;
        say(tx, GO).await?;
        job.going.store(true, SeqCst);
        let (mut got, mut buf) = (0u64, vec![0u8; BLOCK]);
        let (mut mark, mut room) = ((Instant::now(), 0u64), 0u64);
        loop {
            // Kucuk parcalar tek yazmada birlesir.
            let (mut n, mut end) = (0, false);
            while n < buf.len() && !end {
                match timeout(Duration::from_secs(45), rx.read(&mut buf[n..])).await.map_err(|_| anyhow!("Gönderim yarıda kaldı."))?.map_err(|_| anyhow!("Karşı taraf vazgeçti ya da bağlantı koptu."))? {
                    Some(k) => n += k,
                    None => end = true,
                }
                // Damla damla gonderip yeri surekli mesgul edemesin.
                if mark.0.elapsed() > Duration::from_secs(60) {
                    if got + (n as u64) < mark.1 + 64 * 1024 {
                        bail!("Gönderim çok yavaş, bırakıldı.");
                    }
                    mark = (Instant::now(), got + n as u64);
                }
            }
            got += n as u64;
            if got > size {
                bail!("Söylenenden büyük geldi, silindi.");
            }
            // Baska bir indirme ayni yeri dolduruyor olabilir.
            let look = got >= room;
            if look {
                room = got + (64 << 20);
            }
            // Gecici klasor, yazma bitip dosya kapanmadan silinmeye calisilmasin.
            let (dir, hold) = (self.dir.clone(), part.clone());
            (file, buf, _) = spawn_blocking(move || {
                if look && free_space(&dir) < 256 << 20 { bail!("Diskte yeterli yer yok.") }
                file.write_all(&buf[..n]).map(|_| (file, buf, hold)).map_err(|_| anyhow!("Diske yazılamadı."))
            }).await??;
            job.done.store(got, SeqCst);
            self.sh.repaint();
            if end {
                break;
            }
        }
        if got != size {
            bail!("Eksik geldi, silindi.");
        }
        job.seal()?;
        self.sh.repaint();
        let (dir, name) = (self.dir.clone(), job.name.clone());
        // Baglanti bu sirada koparsa dosya teslim edilmez.
        let here = Arc::new(());
        let alive = Arc::downgrade(&here);
        let (sh, who, id) = (self.sh.clone(), self.who.clone(), self.id.clone());
        let r = spawn_blocking(move || {
            drop(file);
            // Denetim, dosya asil klasore konmadan once ve gercek adiyla yapilir.
            let p = part.0.join(&name);
            std::fs::rename(part.0.join(PART), &p).map_err(|_| anyhow!("Dosya kaydedilemedi."))?;
            if File::open(&p).and_then(|mut f| is_program(&mut f)).map_err(|_| anyhow!("Dosya denetlenemedi, silindi."))? {
                bail!("Adı farklı ama bu bir program. Güvenlik için silindi.");
            }
            if !checked_by_windows(&p) {
                bail!("Windows denetiminden geçemedi, silindi.");
            }
            let warn = look_inside(&p);
            if alive.strong_count() == 0 {
                bail!("bağlantı bitti");
            }
            let to = settle(&p, &dir, &name)?;
            // Dosya artik yerinde: baglanti su an kopsa da kullanici haberini ve uyarisini gorur.
            sh.note(&who, &id, format!("Sana dosya gönderdi, aldın: {name}"));
            {
                let mut v = sh.files.lock().unwrap_or_else(|e| e.into_inner());
                v.retain(|t| t.warn.is_some());
                let shown = to.file_name().map_or(name, |n| n.to_string_lossy().into_owned());
                v.push(Told { text: format!("{shown} indi"), good: true, at: Instant::now(), folder: to.parent().map(Into::into), warn });
            }
            sh.repaint();
            Ok(())
        }).await?;
        drop(here);
        r
    }
}

async fn say(tx: &mut SendStream, code: u8) -> Result<()> {
    timeout(Duration::from_secs(10), tx.write_all(&[code])).await??;
    Ok(())
}

/// Program yarida kapandiysa kalan parcalar.
pub fn sweep() {
    let Ok(d) = std::fs::read_dir(folder()) else { return };
    for e in d.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.strip_prefix(PART).is_some_and(|x| x.len() == 16 && x.bytes().all(|b| b.is_ascii_hexdigit())) && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Dosya, goruntunun yolunu doldurmasin: gecikme artinca yavaslar, yol bossa hizlanir.
struct Tempo { young: bool, bps: f32, rate: Rate, since: Instant, sent: usize }
impl Tempo {
    fn new() -> Self {
        Self { young: true, bps: 1e6, rate: Rate::new(Instant::now()), since: Instant::now(), sent: 0 }
    }
    /// Yavas hatta kucuk parca: goruntunun onune uzun bir sira girmesin.
    fn block(&self) -> u64 {
        (self.bps as u64 / 16).clamp(16 * 1024, BLOCK as u64)
    }
    /// `bps` bayt/sn.
    fn step(&mut self, now: Instant, link: Option<(bool, u128)>) {
        let took = now.duration_since(self.since).as_secs_f32();
        if took < 0.25 {
            return;
        }
        let (direct, ms) = link.unwrap_or((false, 100));
        // Hat zaten bu hizi tasimiyorsa sinir bosuna buyumesin.
        let real = self.sent as f32 / took;
        let m = self.rate.tick(now, ms as u32, !direct);
        // Hat ilk kez zorlanana kadar cabuk hizlanir.
        self.young &= m >= 1.0;
        self.bps = (self.bps * if self.young && m > 1.0 { 1.5 } else { m }).min(real * 2.0 + 1e6).clamp(3e4, if direct { 2e8 } else { 1.5e6 });
        (self.since, self.sent) = (now, 0);
    }
    async fn wait(&mut self, n: usize, link: Option<(bool, u128)>) {
        self.sent += n;
        self.step(Instant::now(), link);
        tokio::time::sleep(Duration::from_secs_f32((n as f32 / self.bps).min(3.0))).await;
    }
}

/// Windows'un dosya secme penceresi; kendi is parcaciginda acilmali.
pub fn choose() -> Vec<PathBuf> {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = (|| {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT)?;
            d.SetTitle(windows::core::w!("Gönderilecek dosyaları seç"))?;
            d.Show(Some(windows::Win32::Foundation::HWND(crate::keys::WINDOW.load(SeqCst) as *mut _)))?;
            let l = d.GetResults()?;
            let mut v = vec![];
            for i in 0..l.GetCount()? {
                let p = l.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                v.push(PathBuf::from(p.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(p.0.cast()));
            }
            Ok::<_, windows::core::Error>(v)
        })();
        if com {
            CoUninitialize();
        }
        r.unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "bulk_test.rs"]
mod tests;
