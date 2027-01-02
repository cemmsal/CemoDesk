#![windows_subsystem = "windows"]
#[cfg(test)]
mod attack;
mod audio;
mod cam;
mod capture;
mod clean;
mod clip;
mod code;
mod codec;
mod dec;
mod hw;
mod fast;
mod guard;
mod gpu;
mod rec;
mod guide;
mod history;
mod input;
mod jitter;
mod keys;
mod point;
mod look;
mod net;
mod notice;
mod perm;
mod proto;
mod raise;
mod rate;
mod release;
mod room;
mod safe;
mod sys;
mod tray;
mod boot;
mod bulk;
mod near;
mod uac;
mod update;
mod voice;
mod window;

use eframe::egui::{self, Align2, Color32, Event, FontId, PointerButton, Rect, Sense, Stroke, pos2, vec2};
use iroh::{Endpoint, SecretKey};
use net::{Decision, Shared};
use perm::{Known, Mode, Perm, Rec};
use look::{Kind, ikon};
use proto::ToHost;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::*, System::Threading::CreateMutexW, UI::{HiDpi::*, WindowsAndMessaging::*}},
    core::{HSTRING, w},
};

pub fn dpi_aware() {
    #[cfg(test)]
    sys::harden(); // denemeler de ayni kisitla calissin
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Arka plana inmeden, gercekten kapatir.
fn quit(ctx: &egui::Context) {
    tray::quitting();
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    ctx.request_repaint();
}

fn message(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("CemoDesk"), MB_OK | MB_ICONERROR);
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Contact {
    name: String,
    id: String,
    /// Onaysiz baglanma sifresi (DPAPI ile sifreli).
    #[serde(default)]
    pass: Option<String>,
    /// O bana baglandiginda ne yapabilir.
    #[serde(default)]
    perm: Perm,
    /// O bana baglanirken kullanacagi ozel sifre (DPAPI ile sifreli).
    #[serde(default)]
    own: Option<String>,
    /// Kendine verdigi ad listedekinden farkliysa. Listedeki ad kendiliginden degismez, bu yalnizca onerilir.
    #[serde(default)]
    says: Option<String>,
    /// Favoriler sekmesinde gorunur; izinlerle ilgisi yoktur.
    #[serde(default)]
    fav: bool,
}

/// Bu kadar arkadastan sonra arama kutusu cikar.
const SEARCH_FROM: usize = 8;

/// Listede gorunecekler, son baglanilandan baslar. Arama her iki sekmede de herkese bakar.
fn listed<'a>(all: &'a [Contact], find: &str, favs: bool) -> Vec<&'a Contact> {
    let find = proto::plain(find);
    all.iter().filter(|c| if find.is_empty() { c.fav || !favs } else { proto::plain(&c.name).contains(&find) }).collect()
}

/// Listedeki kisiye senin verdigin ad. Parantezdeki PC adi kalir: kim oldugu hep belli olsun.
fn renamed(now: &str, nick: &str, used: &[String]) -> String {
    let pc = now[proto::nick_of(now).len()..].trim_start_matches(" (").trim_end_matches(')');
    proto::unique_name(&proto::full_name(nick, pc), used)
}

#[derive(Serialize, Deserialize, Default)]
struct Config {
    key: String,
    name: String,
    contacts: Vec<Contact>,
    #[serde(default)]
    unattended: Option<String>,
    /// Acilinca yonetici izni istenmesin.
    #[serde(default)]
    plain: bool,
    #[serde(default)]
    show_prompts: bool,
    /// Mesaj gelince ses calmasin.
    #[serde(default)]
    quiet_chat: bool,
    /// Biri baglaninca ve ayrilinca ses calmasin.
    #[serde(default)]
    quiet_link: bool,
    /// Biri baglanmak ya da izin istediginde ses calmasin.
    #[serde(default)]
    quiet_ask: bool,
    /// Arkadaslar birbirini cevrimici gorsun; kapaliyken ne sorulur ne cevap verilir.
    #[serde(default)]
    near: bool,
    /// Arkadas listesi: 0 tumu, 1 favoriler.
    #[serde(default)]
    tab: u8,
    /// Baglanti cubugu hep acik kalsin.
    #[serde(default)]
    pin_bar: bool,
    /// 0: Windows'a uy, 1: acik, 2: koyu.
    #[serde(default)]
    theme: u8,
    /// Son 1 dakika hazir tutulsun; hangi ekran (Monitor::id, 0: ilk).
    #[serde(default)]
    rec: bool,
    #[serde(default)]
    rec_screen: u64,
    /// Oda acarken son secilen sure, dakika (0: hic secilmedi).
    #[serde(default)]
    room_life: u16,
    /// Odadakiler son 1 dakikayi kaydedebilsin.
    #[serde(default)]
    room_rec: bool,
    /// Duydugum sesin kisilmasi, yuzde: 0 tam ses, 100 sessiz. Eski ayarda yoktur, o zaman tam ses.
    #[serde(default)]
    softer: u8,
    /// Sesli konusma: mikrofonun kimligi (bos: Windows'un sectigi), basinca konus tusu (0: acik mikrofon),
    /// arkadaslarin sesinin kisilmasi (yuzde).
    #[serde(default)]
    mic: String,
    /// Sesin cikacagi cihaz (bos: Windows'un sectigi).
    #[serde(default)]
    out: String,
    /// Kameranin kimligi (bos: ilk kamera); kutular 0: kucuk, 1: buyuk, 2: gizli.
    #[serde(default)]
    cam: String,
    #[serde(default)]
    cam_view: u8,
    /// Odada yalnizca ekran: kisiler ve alttaki cubuk gizli.
    #[serde(default)]
    room_wide: bool,
    #[serde(default)]
    mic_key: u16,
    /// Mikrofon: yankiyi silme ve gurultu azaltma kapali mi, kisinin sectigi esik (0: kendiliginden),
    /// konusurken arkadaslarin sesi kisilsin mi?
    #[serde(default)]
    echo_off: bool,
    #[serde(default)]
    noise_off: bool,
    #[serde(default)]
    mic_gate: u8,
    #[serde(default)]
    duck: bool,
    #[serde(default)]
    voice_softer: u8,
    /// Ilk acilis: karsilama penceresi gosterilir.
    #[serde(default)]
    first: bool,
    /// X'e basinca arka planda kaldigi bir kez soylendi.
    #[serde(default)]
    tray_told: bool,
}

fn config_path() -> PathBuf {
    #[cfg(any(test, feature = "onizleme"))]
    if let Some(d) = std::env::var_os("CEMOTEX_DIR") {
        return PathBuf::from(d).join("ayarlar.json");
    }
    appdata().join("CemoDesk").join("ayarlar.json")
}

fn appdata() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
}

/// Programin eski adi Cemotex'ti. Kimlik ve arkadaslar yeni klasore kopyalanir, eskisi yedek kalir.
/// Kopyalanamazsa hata verilir: sessizce yeni kimlik acilirsa arkadaslar bu PC'yi taniyamaz.
fn bring_old_settings(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<()> {
    let main = "ayarlar.json";
    if new.join(main).exists() || !old.join(main).exists() {
        return Ok(());
    }
    std::fs::create_dir_all(new)?;
    if old.join("gecmis.jsonl").exists() {
        std::fs::copy(old.join("gecmis.jsonl"), new.join("gecmis.jsonl"))?;
    }
    // En son ve tek hamlede: yarim kalirsa bir dahaki acilista yeniden denenir.
    std::fs::copy(old.join(main), new.join("ayarlar.tmp"))?;
    std::fs::rename(new.join("ayarlar.tmp"), new.join(main))
}

impl Config {
    fn known(&self) -> std::collections::HashMap<String, Known> {
        self.contacts.iter().map(|c| (c.id.clone(), Known {
            name: c.name.clone(),
            perm: c.perm,
            // Cozulemeyen kayit "sifre yok" sayilmaz, o zaman genel sifre gecerli olurdu. Bos sifre hicbir denemeyle eslesmez.
            pass: c.own.as_deref().map(|p| sys::unprotect(p).unwrap_or_default()),
        })).collect()
    }
    fn load() -> anyhow::Result<(Self, SecretKey)> {
        if std::env::var_os("CEMOTEX_DIR").is_none() {
            bring_old_settings(&appdata().join("Cemotex"), &appdata().join("CemoDesk"))?;
        }
        let p = config_path();
        let mut c: Config = match std::fs::read(&p) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config {
                name: std::env::var("USERNAME").unwrap_or_default(), first: true, ..Default::default()
            },
            Err(e) => return Err(e.into()),
        };
        if c.key.is_empty() {
            c.key = SecretKey::generate().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
        }
        let plain = sys::unprotect(&c.key)?;
        let key: SecretKey = plain.parse().map_err(|_| anyhow::anyhow!("anahtar bozuk"))?;
        if plain == c.key {
            c.key = sys::protect(&plain)?; // ilk acilis ya da eski surumun duz metni
            c.save()?;
        }
        Ok((c, key))
    }
    fn save(&self) -> anyhow::Result<()> {
        let p = config_path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }
}

// ---- Klavye: pencere mesajlarindan tus kodu alinir; Alt+Tab gibi kisayollar icin bkz. keys.rs ----
static KEYS_ON: AtomicBool = AtomicBool::new(false);
static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
/// (gonderim, pano, ortak pano acik mi)
type Remote = (tokio::sync::mpsc::UnboundedSender<ToHost>, Arc<clip::Clip>, bool);
static KEY_TX: Mutex<Option<Remote>> = Mutex::new(None);

/// Yonetici olarak acikken Windows, Gezgin'den suruklenen dosyayi egui'nin yontemiyle (OLE) vermez; eski ileti yoluyla gelir.
static DROPPED: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());

fn take_drops(h: HWND) {
    use windows::Win32::UI::{Shell::DragAcceptFiles, WindowsAndMessaging::{ChangeWindowMessageFilterEx, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES}};
    const WM_COPYGLOBALDATA: u32 = 0x49;
    unsafe {
        DragAcceptFiles(h, true);
        for m in [WM_DROPFILES, WM_COPYDATA, WM_COPYGLOBALDATA] {
            let _ = ChangeWindowMessageFilterEx(h, m, MSGFLT_ALLOW, None);
        }
    }
}

/// Yalnizca yollar alinir; hazirlanan dosyalar yine kullanici "Gönder" deyince gider.
fn dropped(h: windows::Win32::UI::Shell::HDROP) {
    use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW};
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let n = DragQueryFileW(h, u32::MAX, None).min(4 * bulk::MAX_AT_ONCE as u32);
        let list = (0..n).filter_map(|i| {
            let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
            let l = DragQueryFileW(h, i, Some(&mut b)) as usize;
            (l > 0).then(|| std::path::PathBuf::from(std::ffi::OsString::from_wide(&b[..l])))
        }).collect::<Vec<_>>();
        DragFinish(h);
        let mut d = DROPPED.lock().unwrap_or_else(|e| e.into_inner());
        d.extend(list);
        d.truncate(4 * bulk::MAX_AT_ONCE);
    }
}

/// Uzak ekran onde ve kontrol bizde mi?
pub fn keys_on() -> bool {
    KEYS_ON.load(SeqCst)
}

/// Arkadas listesi ekranda mi? Cevrimici sorusu yalnizca o zaman sorulur.
pub static LISTED: AtomicBool = AtomicBool::new(true);
/// Ondeki sekmenin numarasi; 0: kapatilabilir bir sekme onde degil (odam acik).
static FRONT: AtomicUsize = AtomicUsize::new(0);
/// Pencerenin X'i ya da "Bağlantıyı kes": bu sekme kapansin. Numara tasir, arada sekme degisirse baskasi kapanmaz.
static SHUT_TAB: AtomicUsize = AtomicUsize::new(0);
/// Bu ekranda basilan tuslar. Baska yerde basilip basili tutulan tusun tekrari (ör. sekme degisirken Delete) karsiya gitmez.
static DOWN: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// Tus olayi karsiya gitsin mi? `again`: Windows'un basili tutulan tus icin urettigi tekrar.
fn fresh_key(down: &mut Vec<u16>, vk: u16, press: bool, again: bool) -> bool {
    let had = down.iter().position(|k| *k == vk);
    match (press, had) {
        (false, i) => _ = i.map(|i| down.swap_remove(i)),
        // Shift, Ctrl, Alt basiliyken goruntuye tiklanabilir.
        (true, None) if again && !matches!(vk, 0x10..=0x12) => return false,
        (true, None) => down.push(vk),
        _ => {}
    }
    true
}

/// Her sekme goruntu icin bellek tutar.
const MAX_TABS: usize = 8;

/// Ctrl+V / Shift+Insert: metin tustan once gitsin.
fn paste_first(vk: u16) {
    let held = |k: i32| unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(k) } < 0;
    if (vk == 0x56 && held(0x11)) || (vk == 0x2D && held(0x10)) {
        let r = KEY_TX.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some((tx, c, on)) = r && on && let Some(t) = c.for_paste() {
            let _ = tx.send(ToHost::Clip(t));
        }
    }
}

pub fn to_remote(m: ToHost) {
    if let Some(t) = KEY_TX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = t.0.send(m);
    }
}

#[cfg(test)]
pub fn test_remote(tx: Option<tokio::sync::mpsc::UnboundedSender<ToHost>>) {
    KEYS_ON.store(tx.is_some(), SeqCst);
    *KEY_TX.lock().unwrap() = tx.map(|t| (t, Arc::new(clip::Clip::new(&Default::default())), false));
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if tray::main_message(h, msg) {
        return LRESULT(0);
    }
    if msg == WM_DROPFILES {
        dropped(windows::Win32::UI::Shell::HDROP(wp.0 as *mut _));
        unsafe { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, false); }
        return LRESULT(0);
    }
    if KEYS_ON.load(SeqCst) {
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                if msg == WM_KEYDOWN && (lp.0 >> 30) & 1 == 0 {
                    paste_first(wp.0 as u16);
                }
                let (ext, down) = (lp.0 >> 24 & 1 == 1, matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN));
                if !fresh_key(&mut DOWN.lock().unwrap_or_else(|e| e.into_inner()), wp.0 as u16, down, (lp.0 >> 30) & 1 == 1) {
                    return LRESULT(0);
                }
                // Alt ile gelen tus "sistem" tusudur; Ctrl ya da AltGr de basiliysa degildir.
                keys::send(wp.0 as u16, ((lp.0 >> 16) & 0xff) as u16, ext, down, msg == WM_SYSKEYDOWN && (lp.0 >> 29) & 1 == 1);
                if wp.0 == 0x12 && !ext {
                    keys::seen_alt(down);
                } else if wp.0 == 9 && down {
                    keys::plain_tab();
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                keys::left();
                to_remote(ToHost::ReleaseAll);
                keys::forget();
                DOWN.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            _ => {}
        }
    }
    unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(OLD_PROC.load(SeqCst)), h, msg, wp, lp) }
}

/// Ekran secme penceresi: her ekranin kucuk resmiyle.
#[derive(Clone, Copy, PartialEq)]
enum PickFor { Open, Change, Share }

struct Picker {
    why: PickFor,
    /// Pencere yayindan gizlenemedi: kullanici bilerek devam etsin.
    warn: bool,
    /// Secilen pencere gosterilemedi.
    bad: bool,
    mons: Vec<capture::Monitor>,
    shots: Arc<Mutex<Vec<Option<egui::ColorImage>>>>,
    tex: Vec<Option<egui::TextureHandle>>,
    /// Tek basina gosterilebilecek pencereler, ne zaman bakildi.
    wins: (Vec<window::Win>, Instant),
}

impl Picker {
    fn new(why: PickFor, ctx: &egui::Context) -> Self {
        let mons = capture::monitors();
        let shots = Arc::new(Mutex::new(vec![None; mons.len()]));
        let (ms, out, ctx) = (mons.clone(), shots.clone(), ctx.clone());
        std::thread::spawn(move || for (i, m) in ms.into_iter().enumerate() {
            let Ok(mut c) = capture::Capturer::new(m, (420, 260)) else { continue };
            // Ilk kareler bos ya da simsiyah gelebilir.
            for _ in 0..12 {
                if c.grab(60).is_err() || c.pixels().is_ok_and(|p| p.chunks_exact(4).any(|p| p[..3] != [0; 3])) {
                    break;
                }
            }
            let (w, h) = (c.w, c.h);
            if c.has() && let Ok(p) = c.pixels() {
                let px = p.chunks_exact(4).map(|p| Color32::from_rgb(p[2], p[1], p[0])).collect();
                out.lock().unwrap()[i] = Some(egui::ColorImage::new([w, h], px));
                ctx.request_repaint();
            }
        });
        Self { why, warn: false, bad: false, wins: (window::list(), Instant::now()), tex: mons.iter().map(|_| None).collect(), mons, shots }
    }
}

const FILE_OLD: &str = "Arkadaşının CemoDesk'i eski. Dosya göndermek için 0.16 ya da yenisine güncellemeli.";

/// "Basinca konus" icin secilebilen tuslar (Windows tus kodu).
const TALK_KEYS: [(u16, &str); 4] = [(0xA3, "Sağ Ctrl"), (0x05, "Fare yan tuşu 1"), (0x06, "Fare yan tuşu 2"), (0x77, "F8")];

/// Arkadaslarin sesi neden gelmiyor?
fn sound_trouble() -> Option<&'static str> {
    match audio::OUT_STATE.load(SeqCst) {
        1 => Some("Seçtiğin ses cihazı takılı değil, ses susuyor. Tak ya da \"Ses ve mikrofon\"dan başkasını seç."),
        2 => Some("Ses cihazı açılamadı. \"Ses ve mikrofon\"dan başkasını seç."),
        _ => None,
    }
}

/// Ses cihazi secme kutusu. Secilen cihaz cikarildiysa secim korunur, o an ne oldugu soylenir.
fn sound_choice(ui: &mut egui::Ui, id: &str, want: &mut String, list: &[audio::Device], ready: bool, gone_text: &str) -> bool {
    const AUTO: &str = "Windows'un seçtiği";
    let was = want.clone();
    let gone = ready && !want.is_empty() && !list.iter().any(|d| d.0 == *want);
    let name = list.iter().find(|d| d.0 == *want).map_or(if gone { "Seçtiğin cihaz takılı değil" } else if want.is_empty() { AUTO } else { "Seçtiğin cihaz" }, |d| &d.1);
    egui::ComboBox::from_id_salt(id).width(ui.available_width() - 8.0).selected_text(short(name, 46)).show_ui(ui, |ui| {
        ui.selectable_value(want, String::new(), AUTO);
        for (id, name) in list {
            ui.selectable_value(want, id.clone(), short(name, 60));
        }
    });
    if gone {
        ui.label(look::dim(format!("{gone_text} Takınca geri gelir ya da başkasını seç.")).color(look::WARN()));
    }
    *want != was
}

/// Arkadaslarin konusma sesi. true: kaydedilmeli.
fn talk_volume(ui: &mut egui::Ui, cfg: &mut Config, w: f32) -> bool {
    let mut v = 100 - cfg.voice_softer.min(100);
    ui.spacing_mut().slider_width = w;
    let r = ui.add(egui::Slider::new(&mut v, 0..=100).show_value(false).trailing_fill(true)).on_hover_text(format!("Konuşma sesi: %{v}\nYalnızca senin duyduğun değişir."));
    if r.changed() {
        cfg.voice_softer = 100 - v;
        voice::VOLUME.store(v, SeqCst);
    }
    r.drag_stopped() || r.changed() && !r.dragged()
}

impl Config {
    /// Konusma ayarlarini calisan kisma bildirir.
    fn voice(&self) {
        *cam::DEVICE.lock().unwrap_or_else(|e| e.into_inner()) = self.cam.clone();
        cam::HIDE.store(self.cam_view >= 2, SeqCst);
        *voice::DEVICE.lock().unwrap_or_else(|e| e.into_inner()) = self.mic.clone();
        audio::choose(&self.out);
        voice::KEY.store(if TALK_KEYS.iter().any(|k| k.0 == self.mic_key) { self.mic_key } else { 0 }, SeqCst);
        clean::ECHO.store(!self.echo_off, SeqCst);
        clean::NOISE.store(!self.noise_off, SeqCst);
        voice::GATE.store(self.mic_gate.min(90), SeqCst);
        voice::DUCK.store(self.duck, SeqCst);
        voice::VOLUME.store(100 - self.voice_softer.min(100), SeqCst);
    }
}

/// Gonderilecek dosyalar; `items` diske bakilinca dolar.
struct Draft { desk: Arc<bulk::Desk>, items: Arc<std::sync::OnceLock<Vec<bulk::Item>>>, many: bool }

struct App {
    /// Gonderilmeden once onay bekleyen dosyalar ve secme penceresinden gelenler.
    draft: Option<Draft>,
    chosen: Arc<Mutex<Option<(Arc<bulk::Desk>, Vec<std::path::PathBuf>)>>>,
    choosing: Arc<AtomicBool>,
    /// Windows ile acilsin mi (kayit defterinden, ayarlar acilinca okunur).
    boot: bool,
    /// Mikrofon penceresi acikken: takili mikrofonlar, son bakis ve deneme.
    mics: Option<(Arc<Mutex<audio::Devices>>, Instant, Option<voice::Probe>)>,
    mic_list: (Arc<Mutex<audio::Devices>>, Option<Instant>),
    cam_list: (Arc<Mutex<Option<Vec<audio::Device>>>>, Option<Instant>),
    /// Kamerayi acmadan once: yalnizca benim gordugum onizleme ve hangi odanin kamerasi.
    cam_try: Option<(Arc<cam::Camera>, Arc<cam::Camera>)>,
    upd: Arc<update::Update>,
    /// Bu acilis bir guncellemenin sonu.
    fresh: bool,
    /// "Yönetici olarak açık değil" karti kapatildi.
    plain_ok: bool,
    picker: Option<Picker>,
    /// Ondeki sekme, arkadakiler (soldan saga) ve ondekinin sirasi.
    t: Tab,
    rest: Vec<Tab>,
    at: usize,
    /// Ondeki sekme, pencerenin X'i icin.
    facing: Arc<Mutex<Arc<Shared>>>,
    /// Sekmenin degistigi cizim.
    turned: u64,
    /// Arkadaki sekmeden gelip haber verilmis dosya istekleri.
    told: Vec<(usize, u64)>,
    /// Arkada kapanan baglantinin nedeni, kisa sure gorunur.
    gone: Option<(String, Instant)>,
    /// Bu bilgisayar: numaram, bana baglanan, odam. Izledigim ekranlar sekmelerde.
    sh: Arc<Shared>,
    rt: tokio::runtime::Runtime,
    ep: Arc<Mutex<Option<Endpoint>>>,
    cfg: Config,
    /// Arkadas aramasi.
    find: String,
    /// Elle sifre yaziliyor.
    typing: Option<String>,
    /// Arkadasin bana verdigi sifre (Yetkiler penceresinde): ilk hali ve yazilan.
    theirs: Option<(String, String)>,
    /// O sifre okunur mu gosterilsin?
    peek: bool,
    /// Onaylarken "Arkadas listeme ekle" secilen istek; sonraki istege gecmez.
    keep: Option<Instant>,
    settings: bool,
    note: Option<String>,
    painted: Option<egui::Theme>,
    /// Izinsiz bir ekranin en son acik oldugu an.
    foreign: Option<Instant>,
    repaint_title: Option<()>,
    /// Biri bana bagliyken; izlerken yazilan sohbet sekmededir.
    host_chat: ChatBox,
    /// Baglanti gecmisi penceresi.
    history: bool,
    /// CemoDesk penceresi yayindan gizlendi mi.
    veiled: bool,
    /// Yetkiler penceresinde yazilan yeni ad.
    rename: Option<String>,
    /// Yetkileri duzenlenen kisi.
    edit: Option<String>,
    confirm_delete: bool,
    copied: Option<Instant>,
    logo: egui::TextureHandle,
    full: bool,
    /// Alt+Tab ve Windows tusu karsiya mi gitsin; grab yalnizca uzak ekran ondeyken dolu.
    far_keys: bool,
    grab: Option<keys::Grab>,
}

/// Bir sekme: bos (ana ekran) ya da bir arkadasin ekrani. Baglantiya ait her sey buradadir, sekmeler birbirine karismaz.
struct Tab {
    /// Yasadigi surece degismez; sira degisse de arayuzdeki kimligi budur.
    uid: usize,
    sh: Arc<Shared>,
    /// Kendi odam bu sekmede.
    own: bool,
    /// One yeni geldi: taze goruntu gelene kadar eski goruntuye tiklanamaz.
    stale: Option<Instant>,
    /// Baglanirken gorunen ad ve biliniyorsa kimlik.
    title: String,
    id: Option<String>,
    /// Arkadayken goruntusu durdurulan baglanti.
    slept: Option<usize>,
    /// Durdurmayi bilmeyen eski surumde kalite dusurulmustu: one gelince yeniden bildirilir.
    eased: bool,
    /// Oda sahibi, ekranini gosteren uyeyi pencere boyu izliyor.
    big: bool,
    /// Oda yayininin nesli: degisince eski goruntu silinir.
    era: Option<u8>,
    /// Kamera goruntuleri: (kimin, kacinci kare).
    faces: std::collections::HashMap<u8, (egui::TextureHandle, usize)>,
    /// Bu odada onizlemeyi gordum, dugme artik dogrudan acar.
    cam_known: std::sync::Weak<cam::Camera>,
    code: String,
    pass: String,
    /// Sifre kutusu yalnizca istenince gorunur.
    /// Baglanma kartindaki sifre acik yazilsin mi.
    show_pass: bool,
    chat: ChatBox,
    /// Yeniden baglaninca secili ekran ve kalite tekrar bildirilir.
    last_conn: usize,
    /// Kullanicinin ses secimi; None: dogrudan baglantida acik, yavas yolda kapali.
    sound: Option<bool>,
    sound_sent: bool,
    tex: Option<egui::TextureHandle>,
    held: Vec<PointerButton>,
    monitor: u8,
    /// Gorunen karenin ekrani ve secilenle ne zamandir uyusmadigi.
    shown: u8,
    apart: Option<Instant>,
    quality: u8,
    /// Fare iznim olsa da yalnizca izliyorum; kalite otomatikse yayin kalitesi istenir.
    watch: bool,
    /// Karsi tarafa en son bildirilen kalite.
    quality_sent: u8,
    /// Ogretme modu acik mi, su an cizgi cekiliyor mu.
    pointing: bool,
    drawing: bool,
    stats: (Instant, usize, usize, String),
    bar: Bar,
}

impl Tab {
    fn new(sh: Arc<Shared>) -> Self {
        static N: AtomicUsize = AtomicUsize::new(1);
        Self {
            uid: N.fetch_add(1, SeqCst), sh, own: false, stale: None, title: String::new(), id: None, slept: None, eased: false, big: false, era: None, faces: Default::default(), cam_known: Default::default(),
            code: String::new(), pass: String::new(), show_pass: false, chat: ChatBox { open: cfg!(feature = "onizleme") && std::env::var("CEMOTEX_SOHBETSIZ").is_err(), ..Default::default() },
            last_conn: 0, sound: None, sound_sent: false, tex: None, held: vec![], monitor: 0, shown: 0, apart: None, quality: 0, watch: false, quality_sent: 0,
            pointing: false, drawing: false, stats: (Instant::now(), 0, 0, String::new()), bar: Bar::new(),
        }
    }

    /// Birine bagli ya da baglaniyor.
    fn live(&self) -> bool {
        let s = self.sh.lock();
        s.view.is_some() || s.connecting.is_some()
    }

    fn desk(&self) -> Option<Arc<bulk::Desk>> {
        self.sh.lock().view.as_ref().and_then(|v| v.desk.clone())
    }

    fn mute(&self) -> bool {
        if let Some(w) = &self.sh.lock().view && let Some(v) = w.voice.as_ref().filter(|v| v.mic()) {
            v.set_mic(false);
            let _ = w.tx.send(ToHost::Mic(false));
            return true;
        }
        false
    }

    /// Arkadaki sekme goruntu almaz, baglantisi acik kalir; one gelince kaldigi yerden surer.
    fn rest(&mut self, on: bool) {
        let s = self.sh.lock();
        let Some(v) = &s.view else { return };
        let id = v.conn.stable_id();
        // Son 1 dakikasi hazir tutuluyorsa goruntu akmali.
        let on = on && !self.sh.reel.on();
        if on == (self.slept == Some(id)) {
            return;
        }
        self.slept = on.then_some(id);
        if v.caps & proto::CAP_PAUSE != 0 {
            let _ = v.tx.send(ToHost::Pause(on));
        } else if on && v.room.is_none() {
            let _ = v.tx.send(ToHost::Quality(3));
        } else {
            self.eased = true;
        }
    }

    fn face(&self) -> look::TabFace<'_> {
        let s = self.sh.lock();
        let mut f = look::TabFace { icon: None, name: "", id: self.id.as_deref().unwrap_or(&self.title), busy: false, marks: vec![], unread: 0, hint: String::new(), closes: true };
        if let Some(v) = &s.view {
            let seen = if self.chat.conn == v.conn.stable_id() { self.chat.seen } else { 0 };
            f.unread = v.talk.total.saturating_sub(seen);
            f.icon = v.room.is_some().then_some(ikon::GROUP);
            if v.voice.as_ref().is_some_and(|v| v.mic()) { f.marks.push((ikon::MIC, look::OK())) }
            if v.cam.as_ref().is_some_and(|c| c.on()) { f.marks.push((ikon::VIDEOCAM, look::OK())) }
            if v.room.as_ref().is_some_and(|r| r.present.is_some()) { f.marks.push((ikon::SCREEN_SHARE, look::WARN())) }
            if v.desk.as_ref().is_some_and(|d| d.st().offer.as_ref().is_some_and(|o| o.open())) { f.marks.insert(0, (ikon::ATTACH_FILE, look::WARN())) }
            f.hint = match f.marks.first() {
                Some((ikon::ATTACH_FILE, _)) => "Sana dosya göndermek istiyor".into(),
                Some((ikon::MIC, _)) => "Mikrofonun burada açık".into(),
                Some((ikon::VIDEOCAM, _)) => "Kameran burada açık".into(),
                Some(_) => "Ekranını burada gösteriyorsun".into(),
                None if self.sh.front() => "Şu an bu ekrandasın".into(),
                None => "Bağlantı açık. Görüntü, sen bu sekmeye gelince devam eder.".into(),
            };
        } else if s.connecting.is_some() {
            f.busy = s.who.is_none();
            f.icon = s.who.is_some().then_some(ikon::WARNING);
            f.hint = if s.who.is_some() { "Şifren gönderilmeden önce sana bir soru var".into() } else { s.view_msg.clone().unwrap_or_default() };
        } else {
            f.icon = Some(if self.own { ikon::MEETING_ROOM } else { ikon::COMPUTER });
            f.closes = !self.own;
        }
        f
    }
}

enum Act { Go(usize), Shut(usize), Plus }

/// Karsi bilgisayarda calisan kisayollar: (simge, ad, aciklama, tuslar). Tus: (sanal kod, tarama kodu, ek tus).
/// Harflerin tarama kodu 0: F klavyede de ayni harfe basilsin.
type Combo = (&'static str, &'static str, &'static str, &'static [(u16, u16, bool)]);
const FAR: [Combo; 7] = [
    (ikon::SWAP_HORIZ, "Pencere değiştir", "Alt + Tab: son kullanılan iki pencere arasında geçer.", &[(0x12, 0x38, false), (0x09, 0x0F, false)]),
    (ikon::SELECT_WINDOW, "Açık pencereler", "Windows + Tab: hepsini gösterir, istediğine tıkla.", &[(0x5B, 0x5B, true), (0x09, 0x0F, false)]),
    (ikon::GRID_VIEW, "Başlat menüsü", "Windows tuşu", &[(0x5B, 0x5B, true)]),
    (ikon::DESKTOP_WINDOWS, "Masaüstünü göster", "Windows + D", &[(0x5B, 0x5B, true), (0x44, 0, false)]),
    (ikon::FOLDER_OPEN, "Dosya Gezgini", "Windows + E", &[(0x5B, 0x5B, true), (0x45, 0, false)]),
    (ikon::MONITORING, "Görev Yöneticisi", "Ctrl + Alt + Del yerine bunu kullan: o tuşları Windows yalnızca kendi bilgisayarında çalıştırır.", &[(0x11, 0x1D, false), (0x10, 0x2A, false), (0x1B, 0x01, false)]),
    (ikon::KEYBOARD, "Ekran klavyesi", "Windows + Ctrl + O: aynı düğme hem açar hem kapatır. Tuşlarına tıklamak için karşıdaki CemoDesk yönetici olarak açık olmalı.", &[(0x5B, 0x5B, true), (0x11, 0x1D, false), (0x4F, 0, false)]),
];

/// Once hepsi sirayla basilir, sonra tersten birakilir.
fn strokes(keys: &[(u16, u16, bool)]) -> Vec<ToHost> {
    let key = |k: &(u16, u16, bool), down| ToHost::Key { vk: k.0, scan: k.1, ext: k.2, down };
    keys.iter().map(|k| key(k, true)).chain(keys.iter().rev().map(|k| key(k, false))).collect()
}

/// Kosede duran kucuk sohbet: yazilan, acik mi, gorulen satir sayisi, son satirin zamani.
#[derive(Default)]
struct ChatBox { draft: String, open: bool, seen: usize, new: Option<(usize, Instant)>, conn: usize }

impl ChatBox {
    /// Baska baglantiya gecildi: eski yazi ve sayilar kalmasin.
    fn fresh(&mut self, conn: usize) {
        if self.conn != conn {
            *self = Self { conn, open: self.open, ..Default::default() };
        }
    }

    /// Donen yazi gonderilir. `corner`: sol ya da sag alt kose.
    /// `quiet`: sohbet dugmesi baska yerde, kapaliyken yalnizca yeni mesaj gorunur.
    fn show(&mut self, ctx: &egui::Context, id: &str, corner: egui::Pos2, left: bool, quiet: bool, talk: &net::Talk, empty: &str) -> Option<String> {
        if self.new.map_or(0, |n| n.0) != talk.total {
            self.new = Some((talk.total, Instant::now()));
        }
        if self.open {
            self.seen = talk.total;
        }
        let mut said = None;
        let (pivot, side) = if left { (Align2::LEFT_BOTTOM, egui::Align::Min) } else { (Align2::RIGHT_BOTTOM, egui::Align::Max) };
        egui::Area::new(egui::Id::unique(id)).order(egui::Order::Foreground).pivot(pivot)
            .fixed_pos(corner + vec2(if left { 12.0 } else { -12.0 }, -12.0)).movable(false).show(ctx, |ui| {
            if self.open {
                egui::Frame::new().fill(look::CARD().gamma_multiply(0.94)).stroke(Stroke::new(1.0, look::LINE())).corner_radius(18).inner_margin(12).show(ui, |ui| {
                    ui.set_width(270.0);
                    ui.horizontal(|ui| {
                        ui.label(look::ico(ikon::CHAT, 19.0).color(look::ICON()));
                        ui.label(look::strong("Sohbet", 15.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if look::round(ui, ikon::CLOSE, false, true, "Sohbeti küçült").clicked() {
                                self.open = false;
                            }
                        });
                    });
                    said = look::chat(ui, &talk.lines, &mut self.draft, 150.0, empty);
                });
                return;
            }
            ui.with_layout(egui::Layout::top_down(side), |ui| {
                let fresh = self.new.is_some_and(|n| n.1.elapsed() < Duration::from_secs(6));
                if fresh && talk.total > self.seen && let Some((from, text, _)) = talk.lines.last() {
                    egui::Frame::new().fill(look::CARD().gamma_multiply(0.94)).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
                        ui.set_max_width(270.0);
                        ui.label(look::txt(if from.is_empty() { text.clone() } else { format!("{from}: {text}") }, 14.0));
                    });
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                let n = self.unread(talk);
                if !quiet && ui.add(egui::Button::new((look::ico(ikon::CHAT, 20.0), if n > 0 { format!("Sohbet ({n})") } else { "Sohbet".into() })).corner_radius(19).min_size(vec2(0.0, 38.0))).clicked() {
                    self.open = true;
                }
            });
        });
        said
    }
}

impl ChatBox {
    fn unread(&self, talk: &net::Talk) -> usize {
        talk.total.saturating_sub(self.seen)
    }
    /// Yerinde duran sohbet: goruntunun ustunu kapatmaz.
    fn dock(&mut self, ui: &mut egui::Ui, at: Rect, talk: &net::Talk, empty: &str) -> Option<String> {
        (self.new, self.seen) = (Some((talk.total, Instant::now())), talk.total);
        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
            egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(18).inner_margin(12).show(ui, |ui| {
                ui.set_width(at.width() - 26.0);
                look::title(ui, ikon::CHAT, "Sohbet", 15.0);
                look::chat(ui, &talk.lines, &mut self.draft, (at.height() - 136.0).max(40.0), empty)
            }).inner
        }).inner
    }
}

/// Odada pencerenin bolunmesi: goruntu, kisi kutulari ve sohbet; altta cubuga yer kalir. Hicbiri otekini ortmez.
struct Seats { pic: Rect, tiles: Rect, chat: Option<Rect>, side: bool }

impl Seats {
    const BAR: f32 = 66.0;
    /// `n`: kisi sayisi, `big`: kutular buyuk.
    fn of(all: Rect, n: usize, chat: bool, big: bool) -> Self {
        let rest = all.with_max_y((all.bottom() - Self::BAR).max(all.top() + 200.0)).shrink(8.0);
        let (col, row) = match (chat, big) { (true, _) => (300.0, 96.0), (_, true) => (300.0, 160.0), _ => (184.0, 96.0) };
        let wide = |w: f32, h: f32| w.min(h * 16.0 / 9.0);
        // Goruntu hangisinde buyuk kaliyorsa kutular oraya; sohbet aciksa ve sigiyorsa yana.
        let side = if chat { rest.width() - col > 460.0 } else { rest.width() - col > 300.0 && wide(rest.width() - col - 8.0, rest.height()) >= wide(rest.width(), rest.height() - row - 8.0) };
        if !side {
            let y = rest.bottom() - row;
            let (top, tiles) = (rest.with_max_y(y - 8.0), rest.with_min_y(y));
            // Uzun pencerede goruntunun altinda bosluk kalir, sohbet oraya girer. Kucuk pencerede yuzen kutu acilir.
            let free = (top.height() - top.width() * 9.0 / 16.0 - 8.0).min(340.0);
            if chat && free >= 190.0 {
                let y = top.bottom() - free;
                return Self { pic: top.with_max_y(y - 8.0), tiles, chat: Some(top.with_min_y(y)), side };
            }
            return Self { pic: top, tiles, chat: None, side };
        }
        let x = rest.right() - col;
        let (pic, panel) = (rest.with_max_x(x - 8.0), rest.with_min_x(x));
        if !chat {
            return Self { pic, tiles: panel, chat: None, side };
        }
        let y = panel.top() + (n.div_ceil(2) as f32 * 90.0).min(panel.height() * 0.5);
        Self { pic, tiles: panel.with_max_y(y - 8.0), chat: Some(panel.with_min_y(y)), side }
    }
}

fn float_at(id: &str, x: f32, y: f32) -> egui::Area {
    egui::Area::new(egui::Id::unique(id)).order(egui::Order::Foreground).pivot(Align2::CENTER_TOP).fixed_pos(pos2(x, y)).movable(false)
}

/// Bir karenin karsidaki ekrandan benim ekranima yolculugu, ms.
struct Lag { make: u32, net: u32, wait: u32, open: u32 }

impl Lag {
    fn of(c: proto::Cost, rtt: u32, dec: u32) -> Option<Self> {
        // `trip` gidis, bekleme, cozme ve onayin donusunu icerir.
        (c.trip > 0).then(|| Self { make: u32::from(c.cap) + u32::from(c.enc), net: rtt.div_ceil(2), wait: u32::from(c.trip).saturating_sub(rtt + dec), open: dec })
    }
    fn total(&self) -> u32 {
        self.make + self.net + self.wait + self.open
    }
    fn text(&self) -> String {
        let parts = [(self.make, "karşı bilgisayar hazırlıyor"), (self.net, "internette yolda"), (self.wait, "sırada bekliyor"), (self.open, "senin bilgisayarın açıyor")];
        let most = parts.iter().map(|p| p.0).max().unwrap_or(0);
        let mut t = format!("Görüntü sana yaklaşık {} ms gecikmeyle geliyor:", self.total());
        for (ms, what) in parts {
            t += &format!("\n{ms} ms {what}{}", if ms == most && most > 0 { "  (en çok bu)" } else { "" });
        }
        t
    }
}

/// Ustteki baglanti cubugu: fare tepeye gelince acilir, uzaklasinca kapanir.
struct Bar { until: Instant, near: Option<Instant>, rect: Option<Rect> }

impl Bar {
    fn new() -> Self {
        Self { until: Instant::now() + Duration::from_secs(5), near: None, rect: None }
    }
    /// `busy`: fare tusu basili (karsida bir sey surukleniyor), `keep`: cubugun bir menusu acik.
    fn open(&mut self, now: Instant, area: Rect, p: Option<egui::Pos2>, busy: bool, keep: bool) -> bool {
        let inside = p.is_some_and(|p| self.rect.is_some_and(|r| r.expand(14.0).contains(p)));
        // Yalnizca orta bolum: karsidaki pencerelerin kapatma dugmesine giderken acilmasin.
        let top = !busy && p.is_some_and(|p| area.contains(p) && p.y < area.top() + 5.0 && (p.x - area.center().x).abs() < area.width() * 0.2);
        self.near = if top { self.near.or(Some(now)) } else { None };
        if inside || keep || self.near.is_some_and(|t| now.duration_since(t) >= Duration::from_millis(200)) {
            self.until = self.until.max(now + Duration::from_millis(700));
        }
        now < self.until
    }
}

/// Kendi ekranimin son 1 dakikasini biriktirmeye baslar; oyundayken kisayolla da kaydedilir.
fn record_own(sh: &Arc<Shared>, screen: u64) {
    let me = sh.clone();
    sh.rec.start(screen, move || keep(&me, &me.rec));
}

/// Birikeni dosyaya yazar; oyundayken ekrana bakilamadigi icin sonuc sesle de bildirilir.
fn keep(sh: &Arc<Shared>, reel: &rec::Reel) {
    let sh = sh.clone();
    reel.save(rec::root(), move |ok| {
        #[cfg(not(any(test, feature = "onizleme")))]
        sys::chime(if ok { "SystemNotification" } else { "SystemHand" });
        let _ = ok;
        sh.repaint();
    });
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, cfg: Config, key: SecretKey) -> anyhow::Result<Self> {
        if let Ok(h) = cc.window_handle() && let RawWindowHandle::Win32(h) = h.as_raw() {
            unsafe {
                let h = HWND(h.hwnd.get() as *mut _);
                keys::WINDOW.store(h.0 as isize, SeqCst);
                OLD_PROC.store(GetWindowLongPtrW(h, GWLP_WNDPROC), SeqCst);
                SetWindowLongPtrW(h, GWLP_WNDPROC, wndproc as *const () as isize);
                if sys::elevated() {
                    take_drops(h);
                }
            }
        }
        look::setup(&cc.egui_ctx);
        look::prefer(&cc.egui_ctx, cfg.theme);
        look::follow(&cc.egui_ctx);
        gpu::warm();
        rec::tidy();
        let sh = Arc::new(Shared::default());
        let _ = sh.ctx.set(cc.egui_ctx.clone());
        let _ = sh.log.set(history::Log::open(config_path().with_file_name("gecmis.jsonl")));
        {
            let mut s = sh.lock();
            s.code = code::new_code();
            s.known = cfg.known();
            s.show_prompts = cfg.show_prompts;
            sys::PLING.store(!cfg.quiet_chat, SeqCst);
            sys::LINK_TONE.store(!cfg.quiet_link, SeqCst);
            sys::ASK_TONE.store(!cfg.quiet_ask, SeqCst);
            s.unattended = cfg.unattended.as_deref().and_then(|p| sys::unprotect(p).ok());
            s.my_name = proto::full_name(&cfg.name, sys::pc_name());
        }
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build()?;
        let upd = update::Update::new();
        // Pencere acildi ve bir sure ayakta kaldi: yedege artik gerek yok.
        rt.spawn(async {
            tokio::time::sleep(Duration::from_secs(if cfg!(feature = "onizleme") { 2 } else { 20 })).await;
            tokio::task::spawn_blocking(|| update::tidy(std::env::args().any(|a| a == "--guncellendi")));
        });
        let t = Tab::new(sh.tab());
        let facing = Arc::new(Mutex::new(t.sh.clone()));
        {
            let (sh2, facing) = (sh.clone(), facing.clone());
            tray::start(&key.public().to_z32(), move || {
                let f = facing.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let mut s = f.lock();
                let busy = s.view.is_some() || s.connecting.is_some();
                // Baska sekmede biri varken X yalnizca ondeki sekmeyi kapatir; pencere son sekmeden sonra gizlenir.
                let id = FRONT.load(SeqCst);
                if f.watches() > busy as usize && id != 0 {
                    drop(s);
                    SHUT_TAB.store(id, SeqCst);
                    f.repaint();
                    return false;
                }
                if let Some(v) = &s.view {
                    // Birinin ekranindayken X o baglantiyi kapatir, ana ekrana doner.
                    v.conn.close(0u8.into(), b"kesildi");
                    return false;
                }
                if let Some(h) = s.connecting.take() {
                    h.abort();
                    (s.view_msg, s.who) = (None, None);
                }
                drop(s);
                let mut s = sh2.lock();
                if let Some(r) = s.pending.take().and_then(|mut p| p.reply.take()) {
                    let _ = r.send(Decision::Reject);
                }
                drop(s);
                sh2.repaint();
                true
            });
        }
        #[cfg(feature = "onizleme")]
        let key_id = key.public().to_z32();
        audio::VOLUME.store(100 - cfg.softer.min(100), SeqCst);
        cfg.voice();
        if upd.on() && (!cfg!(feature = "onizleme") || std::env::var("CEMOTEX_ADRES").is_ok()) {
            let sh = sh.clone();
            rt.spawn(upd.clone().watch(move || sh.repaint()));
        }
        let ep = Arc::new(Mutex::new(None));
        {
            let (sh, ep) = (sh.clone(), ep.clone());
            rt.spawn(async move {
                match net::bind(key).await {
                    Ok(e) => {
                        *ep.lock().unwrap() = Some(e.clone());
                        net::serve(sh, e).await;
                    }
                    Err(e) => {
                        sh.lock().error = Some(format!("Ağ açılamadı: {e:#}"));
                        sh.repaint();
                    }
                }
            });
        }
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_DEMO").as_deref() == Ok("onay") {
            sh.lock().pending = Some(net::Pending { by_code: true, asks: true, since: Instant::now(), name: "Mert".into(), id: SecretKey::generate().public(), reply: Some(tokio::sync::oneshot::channel().0) });
        }
        // Yalnizca onizleme derlemesi: ekran goruntusu almak icin.
        #[cfg(feature = "onizleme")]
        let demo_edit = {
            let _ = std::fs::write(config_path().with_file_name("kimlik.txt"), cfg.known().len().to_string() + " " + &key_id);
            (std::env::var("CEMOTEX_DEMO").as_deref() == Ok("yetki")).then(|| cfg.contacts[0].id.clone())
        };
        #[cfg(not(feature = "onizleme"))]
        let demo_edit = None;
        sh.near.set(cfg.near);
        if !cfg!(feature = "onizleme") {
            boot::mend();
        }
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_CEVRIMICI").is_ok() {
            cfg.contacts.iter().step_by(2).for_each(|c| sh.near.sample(&c.id));
        }
        std::thread::spawn(bulk::sweep);
        if std::env::args().any(|a| a == boot::HIDDEN) {
            tray::start_hidden();
        }
        Ok(Self { draft: None, chosen: Default::default(), choosing: Default::default(), boot: boot::on(), mic_list: Default::default(), cam_list: Default::default(), cam_try: None, mics: (cfg!(feature = "onizleme") && std::env::var("CEMOTEX_DEMO").as_deref() == Ok("mikrofon")).then(App::look_for_mics), upd, fresh: std::env::args().any(|a| a == "--guncellendi"), plain_ok: false, picker: None, t, rest: vec![], at: 0, facing, gone: None, told: vec![], turned: 0, sh, rt, ep, cfg, find: std::env::var("CEMOTEX_ARA").ok().filter(|_| cfg!(feature = "onizleme")).unwrap_or_default(), typing: None, theirs: None, peek: false, rename: std::env::var("CEMOTEX_YENIAD").ok().filter(|_| cfg!(feature = "onizleme")), keep: None, settings: cfg!(feature = "onizleme") && std::env::var("CEMOTEX_DEMO").as_deref() == Ok("ayar"), note: None, painted: None, foreign: None, repaint_title: None, host_chat: ChatBox { open: cfg!(feature = "onizleme") && std::env::var("CEMOTEX_SOHBETSIZ").is_err(), ..Default::default() }, history: cfg!(feature = "onizleme") && std::env::var("CEMOTEX_DEMO").as_deref() == Ok("gecmis"), veiled: false, edit: demo_edit, confirm_delete: false, copied: None, logo: look::logo_texture(&cc.egui_ctx), full: false, far_keys: true, grab: None })
    }

    fn connect(&mut self, target: net::Target, password: String) {
        let id = match &target { net::Target::Known(id) => Some(id.to_z32()), _ => None };
        // Bu kisi baska bir sekmede zaten acik: ikinci baglanti ilkini koparirdi.
        let open = self.tabs().position(|t| id.is_some() && t.id == id && t.live());
        if let Some(i) = open {
            if let Some(c) = self.sh.ctx.get().cloned() {
                self.go(i, &c);
            }
            return;
        }
        if self.t.live() || self.t.own {
            return; // acik bir baglantinin ustune yenisi kurulmaz
        }
        let Some(ep) = self.ep.lock().unwrap().clone() else { return };
        // Kapanis denetimi ile sayim ayni kilit altinda: guncelleme tam bu sirada baslayamaz.
        let (live, name, known) = {
            let s = self.sh.lock();
            if s.closing {
                return;
            }
            (self.sh.watch(), s.my_name.clone(), s.known.clone())
        };
        self.t.pass.clear();
        self.t.chat.draft.clear();
        self.t.show_pass = false;
        // Her baglanti kendi durumuyla baslar: vazgecilen oncekinin gec biten isi bunu silemez.
        self.t.sh = self.sh.tab();
        *self.facing.lock().unwrap_or_else(|e| e.into_inner()) = self.t.sh.clone();
        self.t.title = match &target {
            net::Target::Code(c) => code::pretty(c),
            _ => self.cfg.contacts.iter().find(|c| Some(&c.id) == id.as_ref()).map_or(String::new(), |c| c.name.clone()),
        };
        self.t.id = id;
        (self.t.monitor, self.t.quality, self.t.sound, self.t.watch) = (0, 0, None, false);
        self.t.tex = None;
        let sh = self.t.sh.clone();
        let mut s = self.t.sh.lock();
        (s.my_name, s.known) = (name, known);
        s.view_msg = Some("Aranıyor...".into());
        s.connecting = Some(self.rt.spawn(async move {
            let _live = live;
            net::view(sh, ep, target, password).await;
        }).abort_handle());
    }

    fn set_unattended(&mut self, p: Option<String>) {
        self.typing = None;
        match p.as_deref().map(sys::protect).transpose() {
            Ok(p) => self.cfg.unattended = p,
            Err(e) => {
                self.note = Some(format!("Şifre kaydedilemedi: {e}"));
                return;
            }
        }
        let mut s = self.sh.lock();
        s.unattended = p;
        s.guess = Default::default();
        drop(s);
        self.save();
    }

    fn save(&mut self) {
        let known = self.cfg.known();
        self.tabs().for_each(|t| t.sh.lock().known = known.clone());
        self.sh.set_known(known);
        // Kaydedilene kadar gorunur kalir: kapatilan sifre yeniden acilista geri gelebilir.
        self.note = self.cfg.save().err().map(|e| format!("Ayarlar kaydedilemedi, program yeniden açılınca eski hâli geçerli olur: {e}"));
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        #[cfg(feature = "onizleme")]
        {
            let idle = self.sh.lock().online && { let s = self.t.sh.lock(); s.connecting.is_none() && s.view_msg.is_none() };
            let demo = std::env::var("CEMOTEX_DEMO").unwrap_or_default();
            let file = std::env::temp_dir().join("cemotex-onizleme-oda.txt");
            if demo == "oda" && idle && self.sh.lock().room.is_none() && let Some(r) = room::open(&self.sh) {
                std::fs::write(&file, r.code()).unwrap();
                self.rt.spawn(room::run(self.sh.clone(), r));
            }
            if demo == "oda" && let Some(r) = self.sh.lock().room.clone() {
                if let Some(a) = r.asking().first().filter(|a| a.2 > Duration::from_secs(9)) {
                    r.allow(&self.sh, a.1, true);
                }
                if let Some(w) = r.waiting().first().filter(|w| w.2 > Duration::from_secs(4)) {
                    r.answer(w.1, true);
                }
                if r.members().is_empty() && let Some(w) = r.waiting().first() {
                    r.answer(w.1, true);
                    r.say("Zeynep", "hoş geldin 👋 birazdan başlıyoruz");
                }
            }
            if demo == "rehber" && self.sh.guide.who().is_empty() {
                self.sh.guide.start("Mert (pc)");
                self.sh.guide.said("Önce buraya bas.");
                self.sh.guide.step(capture::monitors()[0], vec![(30000, 30000)], std::env::temp_dir().join("cemodesk-rehber-onizleme"));
            }
            if demo == "rehber" && self.sh.guide.count() == 1 {
                self.sh.guide.stop();
            }
            if demo == "guncelle" && idle && !self.fresh && let update::State::Ready(i) = self.upd.state() {
                self.install(i);
            }
            if demo == "sec" && idle && self.picker.is_none() {
                self.picker = Some(Picker::new(PickFor::Open, ui.ctx()));
            }
            if demo == "odaya" && idle {
                self.connect(net::Target::Code(std::fs::read_to_string(&file).unwrap()), String::new());
            }
            let n = self.tabs().filter(|t| t.live()).count();
            if demo == "sekme" && idle && n < 2 {
                let id = iroh::EndpointId::from_z32(&self.cfg.contacts[n].id).unwrap();
                self.connect(net::Target::Known(id), String::new());
            }
            if demo == "baglan" && idle {
                let id = iroh::EndpointId::from_z32(&self.cfg.contacts[0].id).unwrap();
                self.connect(net::Target::Known(id), String::new());
            }
        }
        let (online, err) = { let s = self.sh.lock(); (s.online, s.error.is_some()) };
        ui.horizontal(|ui| {
            look::logo(ui, &self.logo, 42.0);
            ui.label(look::strong("CemoDesk", 25.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if look::btn(ui, Kind::Soft, ikon::SETTINGS, "Ayarlar").clicked() {
                    (self.settings, self.typing, self.boot) = (true, None, boot::on());
                }
                match (err, online) {
                    (true, _) => look::status(ui, "Bağlantı yok", look::BAD()),
                    (_, true) => look::status(ui, "Hazır", look::OK()),
                    _ => look::status(ui, "Hazırlanıyor", look::WARN()),
                }
            });
        });
        ui.add_space(14.0);
        let open = self.sh.lock().room.clone();
        if let Some(room) = open.as_ref().filter(|_| self.t.own) {
            self.room_screen(ui, room);
            return;
        }
        if !self.sh.guide.on() && let Some(page) = self.sh.guide.page() {
            look::card(ui, 0.0, |ui| ui.horizontal(|ui| {
                ui.label(look::ico(ikon::DRAW, 22.0).color(look::OK()));
                ui.label(look::strong(format!("Rehberin hazır: {} sana {} adım gösterdi", proto::nick_of(&self.sh.guide.who()), self.sh.guide.count()), 15.0));
                if look::btn(ui, Kind::Main, "", "Rehberi aç").on_hover_text("Resimler klasöründe, CemoDesk içinde durur.").clicked() {
                    guide::open(&page);
                }
                if look::round(ui, ikon::CLOSE, false, true, "Bu yazıyı kapat, rehber silinmez").clicked() {
                    self.sh.guide.forget();
                }
            }));
            ui.add_space(6.0);
        }
        self.update_card(ui);
        self.admin_card(ui);
        // Iki ana is yan yana; dar pencerede kartlar alt alta.
        if ui.available_width() > 700.0 {
            ui.columns(2, |c| {
                self.connect_card(&mut c[0], 232.0);
                c[0].add_space(4.0);
                self.friends_card(&mut c[0]);
                // Odam baska sekmede acikken bire bir baglanti alinmaz: numaram yerine odama donus durur.
                if open.is_some() {
                    return self.room_back(&mut c[1], 232.0);
                }
                self.share_card(&mut c[1], 232.0);
                c[1].add_space(4.0);
                self.room_card(&mut c[1]);
            });
        } else {
            self.connect_card(ui, 0.0);
            ui.add_space(6.0);
            if open.is_some() {
                self.room_back(ui, 0.0);
                ui.add_space(6.0);
                return self.friends_card(ui);
            }
            self.share_card(ui, 0.0);
            ui.add_space(6.0);
            self.friends_card(ui);
            ui.add_space(6.0);
            self.room_card(ui);
        }
        if let Some(n) = &self.note {
            ui.add_space(6.0);
            ui.colored_label(look::WARN(), n);
        }
    }

    fn room_back(&mut self, ui: &mut egui::Ui, h: f32) {
        let mut back = false;
        look::card(ui, h, |ui| {
            look::title(ui, ikon::MEETING_ROOM, "Odan açık", 19.0);
            ui.label(look::dim("Sen başka bir arkadaşına bağlanırken odan açık kalır. Odadakiler bu pencereyi görmez."));
            ui.add_space(6.0);
            back = look::wide(ui, "Odana dön", Kind::Main, true).clicked();
        });
        let at = self.tabs().position(|t| t.own);
        if back && let Some(i) = at {
            let c = ui.ctx().clone();
            self.go(i, &c);
        }
    }

    fn connect_card(&mut self, ui: &mut egui::Ui, h: f32) {
        let ready = self.sh.lock().id.is_some();
        let (busy, msg) = { let s = self.t.sh.lock(); (s.connecting.is_some(), s.view_msg.clone()) };
        look::card(ui, h, |ui| {
            look::title(ui, ikon::LOGIN, "Arkadaşının ekranına bağlan", 19.0);
            if busy {
                ui.add_space(50.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Spinner::new().size(38.0).color(look::ACCENT()));
                    ui.add_space(12.0);
                    ui.label(look::strong(msg.unwrap_or_default(), 16.0));
                    ui.add_space(14.0);
                    if ui.button("Vazgeç").clicked() {
                        let mut s = self.t.sh.lock();
                        if let Some(h) = s.connecting.take() {
                            h.abort();
                        }
                        s.view = None;
                        s.view_msg = None;
                        s.who = None;
                    }
                });
                return;
            }
            ui.label(look::dim("Sana gönderdiği numarayı yaz ya da yapıştır."));
            ui.add_space(4.0);
            let r = ui.add(egui::TextEdit::singleline(&mut self.t.code).hint_text(egui::RichText::new("123 456 789").size(26.0).color(look::DIM()))
                .font(FontId::new(26.0, look::bold())).margin(egui::Margin::symmetric(14, 9)).desired_width(f32::INFINITY));
            let num = code::parse(&self.t.code);
            if r.changed() && let Some(d) = &num {
                self.t.code = code::pretty(d);
            }
            let mut enter = r.lost_focus();
            enter |= look::secret(ui, &mut self.t.pass, &mut self.t.show_pass, "Şifre (isteğe bağlı)").lost_focus();
            enter &= ui.input(|i| i.key_pressed(egui::Key::Enter));
            let click = look::wide(ui, "Bağlan", Kind::Main, ready && num.is_some()).clicked();
            if (click || enter) && ready && let Some(d) = num.clone() {
                self.connect(net::Target::Code(d), self.t.pass.trim().to_string());
            }
            if let Some(m) = msg {
                let wrong = m.starts_with("Şifre yanlış");
                ui.colored_label(look::BAD(), m);
                if wrong {
                    ui.label(look::dim("Arkadaşın değiştirmiş olabilir. Yenisini, arkadaşının yanındaki ayar simgesine basıp yazabilirsin."));
                }
            } else if !ready {
                ui.label(look::dim("Hazırlanıyor. Uzun sürerse internet bağlantını kontrol et."));
            } else if !self.t.code.trim().is_empty() && num.is_none() {
                ui.label(look::dim("Numara 9 haneli olmalı."));
            } else {
                ui.label(look::dim("Şifren varsa onay beklemeden bağlanırsın."));
            }
        });
    }

    fn friends_card(&mut self, ui: &mut egui::Ui) {
        let ready = self.sh.lock().id.is_some() && self.t.sh.lock().connecting.is_none();
        let open: Vec<String> = self.rest.iter().filter(|t| t.live()).filter_map(|t| t.id.clone()).collect();
        look::card(ui, 0.0, |ui| {
            ui.label(look::strong("Arkadaşların", 17.0));
            if self.cfg.contacts.is_empty() {
                ui.label(look::dim("Bağlandığın kişiler burada görünür. Sonraki sefer numara yazmadan tek tıkla bağlanırsın."));
                return;
            }
            let (mut edit, mut call, mut star) = (None, None, None);
            let many = self.cfg.contacts.len() >= SEARCH_FROM;
            if many {
                let keys = ui.input_mut(|i| (i.consume_key(egui::Modifiers::CTRL, egui::Key::F), i.key_pressed(egui::Key::Escape)));
                let r = look::field(ui, &mut self.find, "Arkadaş ara", ui.available_width());
                if self.find.is_empty() {
                    ui.painter().text(r.rect.right_center() - vec2(20.0, 0.0), egui::Align2::CENTER_CENTER, ikon::SEARCH, egui::FontId::new(20.0, egui::FontFamily::Name("ikon".into())), look::DIM());
                }
                if keys.0 {
                    r.request_focus();
                }
                if keys.1 && r.lost_focus() {
                    self.find.clear();
                }
                ui.add_space(2.0);
            } else {
                self.find.clear();
            }
            let tabs = self.cfg.contacts.len() > 1;
            if tabs && self.find.trim().is_empty() && look::segment(ui, &mut self.cfg.tab, &[(ikon::HISTORY, "Tümü"), (ikon::STAR, "Favoriler")]) {
                self.save();
            }
            let list = listed(&self.cfg.contacts, &self.find, tabs && self.cfg.tab == 1);
            if list.is_empty() {
                ui.label(look::dim(if self.find.trim().is_empty() { "Henüz favorin yok. Tümü'nde bir arkadaşının yanındaki yıldıza bas, burada görünsün.".into() } else { format!("\"{}\" adında arkadaşın yok.", self.find.trim()) }));
            }
            ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
            egui::ScrollArea::vertical().id_salt("arkadaslar").max_height(340.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, c) in list.into_iter().enumerate() {
                    // Satirlar arasi ince cizgi, isimle ayni hizadan baslar.
                    ui.add_space(8.0);
                    if i > 0 {
                        let r = ui.max_rect();
                        ui.painter().hline(r.left() + 70.0..=r.right(), ui.cursor().top(), Stroke::new(1.0, look::LINE()));
                        ui.add_space(8.0);
                    }
                    // Sira degisirken basilan dugme baska kisiye gecmesin.
                    ui.push_id(&c.id, |ui| ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let hint = if c.fav { "Favorilerden çıkar" } else { "Favorilere ekle\nFavoriler sekmesinde görünür, yetkileri değişmez." };
                        let face = look::ico(ikon::STAR, 19.0).color(if c.fav { look::WARN() } else { look::LINE() });
                        if ui.add(egui::Button::new(face).frame(false).min_size(vec2(22.0, 32.0))).on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            star = Some(c.id.clone());
                        }
                        let face = ui.scope(|ui| look::avatar(ui, &c.name, &c.id, 36.0)).response.rect;
                        if self.sh.near.is(&c.id) {
                            look::online(ui, face);
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            // Sagdaki iki dugmeye yer kalsin; sigmayan yazi "..." olur, ustune gelince tamami gorunur.
                            ui.set_max_width((ui.available_width() - 166.0).max(56.0));
                            ui.add(egui::Label::new(look::strong(&c.name, 15.0)).truncate());
                            let color = match c.perm.mode { Mode::Ask => look::DIM(), Mode::Auto => look::WARN(), Mode::Block => look::BAD() };
                            ui.add(egui::Label::new(look::dim(c.perm.summary(c.own.is_some())).size(12.5).color(color)).truncate()).on_hover_text("Sana bağlandığında geçerli olan izinler");
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if look::round(ui, ikon::TUNE, false, true, "Adı ve yetkileri\nAdını değiştir, sana bağlandığında ne yapabileceğini seç.").clicked() {
                                edit = Some(c.id.clone());
                            }
                            // Baska sekmede acik olan kisiye ikinci kez baglanilmaz, o sekme one gelir.
                            let there = open.contains(&c.id);
                            let (kind, icon, what) = if there { (Kind::Soft, ikon::SWAP_HORIZ, "Sekmeye geç") } else { (Kind::Main, ikon::COMPUTER, "Bağlan") };
                            if ui.add_enabled_ui(ready || there, |ui| look::btn(ui, kind, icon, what)).inner.clicked() {
                                // Baska baglanti icin yazilmis sifre bu kisiye gonderilmez.
                                let p = c.pass.as_deref().and_then(|p| sys::unprotect(p).ok()).unwrap_or_default();
                                call = iroh::EndpointId::from_z32(&c.id).ok().map(|i| (i, p));
                            }
                        });
                    }));
                }
            });
            if let Some(c) = star.and_then(|id: String| self.cfg.contacts.iter_mut().find(|c| c.id == id)) {
                c.fav = !c.fav;
                self.save();
            }
            if let Some((id, p)) = call {
                self.connect(net::Target::Known(id), p);
            }
            if edit.is_some() {
                (self.edit, self.confirm_delete, self.typing, self.theirs, self.rename) = (edit, false, None, None, None);
            }
        });
    }

    /// Sifreyi gosterir; kopyala, yenile, kendin yaz. Some: yeni sifre.
    fn password_box(ui: &mut egui::Ui, now: &str, typing: &mut Option<String>, min: usize) -> Option<String> {
        let mut new = None;
        if let Some(t) = typing {
            let r = look::field(ui, t, "Yeni şifre", f32::INFINITY);
            let ok = code::chosen_password(t, min);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.label(look::dim(format!("En az {min} karakter. Başka yerde kullandığın bir şifreyi yazma.")));
            let mut done = false;
            ui.horizontal(|ui| {
                let click = ui.add_enabled_ui(ok.is_some(), |ui| look::btn(ui, Kind::Main, "", "Kaydet")).inner.clicked();
                if (click || enter) && ok.is_some() {
                    (new, done) = (ok, true);
                }
                done |= ui.button("Vazgeç").clicked();
            });
            if done {
                *typing = None;
            }
            return new;
        }
        ui.add(egui::Label::new(look::strong(now, if now.chars().count() > 14 { 17.0 } else { 23.0 })).wrap());
        ui.horizontal(|ui| {
            if ui.button("Kopyala").clicked() {
                ui.ctx().copy_text(now.into());
            }
            if ui.button("Yenile").on_hover_text("Rastgele yeni şifre. Eskisi artık çalışmaz").clicked() {
                new = Some(code::new_password());
            }
            if ui.button("Kendin belirle").clicked() {
                *typing = Some(String::new());
            }
        });
        new
    }

    /// Bir arkadasin yetkileri: yalnizca o bu PC'ye baglandiginda gecerlidir.
    fn perm_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.edit.clone() else { return };
        let Some(i) = self.cfg.contacts.iter().position(|c| c.id == id) else { self.edit = None; return };
        // Baglanan kisi fareyle kendi yetkisini artiramasin.
        let (guest, seen) = { let s = self.sh.lock(); (s.host.is_some(), s.host.is_some() || s.room.is_some()) };
        let own = self.cfg.contacts[i].own.as_deref().and_then(|p| sys::unprotect(p).ok());
        let had = self.cfg.contacts[i].own.is_some();
        // None: dokunulmadi.
        let mut set_own = None::<Option<String>>;
        let (name, old) = (self.cfg.contacts[i].name.clone(), self.cfg.contacts[i].perm);
        let mut p = old;
        let (mut close, mut delete) = (false, false);
        let mut new_name = None::<String>;
        let m = egui::Modal::new(egui::Id::unique("yetki")).frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(22).inner_margin(22)).show(ui.ctx(), |ui| {
            let area = ui.ctx().content_rect().size();
            // Genis pencerede iki sutun; sigmazsa ortasi kayar, "Tamam" hep gorunur.
            let wide = area.x >= 760.0;
            ui.set_width(if wide { 680.0 } else { (area.x - 60.0).min(390.0) });
            ui.horizontal(|ui| {
                look::avatar(ui, &name, &id, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal(|ui| {
                        ui.set_max_width(ui.available_width() - 36.0);
                        ui.add(egui::Label::new(look::strong(&name, 19.0)).truncate());
                        if self.rename.is_none() && !guest && look::pencil(ui, "Adını değiştir").clicked() {
                            self.rename = Some(proto::nick_of(&name).into());
                        }
                    });
                    ui.label(look::dim("Sana bağlandığında ne olsun?"));
                });
            });
            // Baglanan kisi fareyle adlari degistirip birini baskasi gibi gosteremesin.
            if guest {
                self.rename = None;
            }
            if let Some(t) = &mut self.rename {
                ui.add_space(4.0);
                let r = look::field(ui, t, "Ona ne diyorsun?", f32::INFINITY);
                let ok = !proto::clean_nick(t).is_empty();
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut stop = false;
                ui.horizontal(|ui| {
                    let click = ui.add_enabled_ui(ok, |ui| look::btn(ui, Kind::Main, "", "Kaydet")).inner.clicked();
                    if ok && (click || enter) {
                        new_name = Some(t.clone());
                    }
                    stop = ui.button("Vazgeç").clicked();
                    ui.label(look::dim("Yalnızca senin listende değişir."));
                });
                if stop || new_name.is_some() {
                    self.rename = None;
                }
            } else if let Some(s) = self.cfg.contacts[i].says.clone().filter(|_| !guest) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(look::dim(format!("Kendine artık \"{}\" diyor.", proto::nick_of(&s))));
                    if ui.button("Bu adı kullan").clicked() {
                        new_name = Some(proto::nick_of(&s).into());
                    }
                });
            }
            ui.add_space(4.0);
            let mut part = |ui: &mut egui::Ui, right: bool| {
                if !right {
                    if look::choice(ui, p.mode == Mode::Ask, true, "Her seferinde sor", "Ekranında onay penceresi çıkar.", look::ACCENT()) { p.mode = Mode::Ask }
                    if p.mode == Mode::Ask {
                        ui.indent("ozel-sifre", |ui| {
                            let mut on = had;
                            if ui.add_enabled(!seen || on, look::toggle(&mut on, "Özel şifresiyle sormadan girebilsin")).on_disabled_hover_text("Biri bağlıyken ya da oda açıkken açılamaz").changed() {
                                set_own = Some(on.then(code::new_password));
                            } else if had && seen {
                                ui.label(look::dim("Biri ekranını görebilirken şifre gizlenir."));
                            } else if had {
                                if let Some(n) = Self::password_box(ui, own.as_deref().unwrap_or("Okunamadı, yenile"), &mut self.typing, code::MIN_OWN) {
                                    set_own = Some(Some(n));
                                }
                                ui.label(look::dim(format!("Yalnızca {name} kullanabilir, başka bilgisayarda çalışmaz. Genel şifren bu kişide geçmez.")));
                            } else if self.cfg.unattended.is_some() {
                                ui.label(look::dim("Genel şifren açık: onu bilirse yine sormadan girebilir.").color(look::WARN()));
                            }
                        });
                    }
                    if look::choice(ui, p.mode == Mode::Auto, !guest || old.mode == Mode::Auto, "Otomatik kabul et", "Sana sorulmadan bağlanır, başında olmasan bile.", look::WARN()) { p.mode = Mode::Auto }
                    if look::choice(ui, p.mode == Mode::Block, true, "Engelle", "Numaranı ve şifreni bilse de bağlanamaz.", look::BAD()) { p.mode = Mode::Block }
                    return;
                }
                if p.mode != Mode::Block {
                    ui.label(look::dim("Ekranını görür. Ayrıca şunları yapabilir:"));
                    ui.add_enabled(!guest || old.control, look::toggle(&mut p.control, "Fare ve klavyemi kullanabilir"));
                    ui.add_enabled(p.control && (!guest || old.clip), look::toggle(&mut p.clip, "Kopyala-yapıştır ortak olsun"));
                    ui.add_enabled(!guest || old.sound, look::toggle(&mut p.sound, "Bilgisayarımın sesini duyabilir")).on_hover_text("Bilgisayarından çıkan her ses gider: oyun, müzik, sesli sohbet");
                    ui.add_space(2.0);
                    ui.label(look::dim("Ekranımı videoya kaydetmek isterse:"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (r, t) in [(Rec::Ask, "Bana sor"), (Rec::Allow, "İzin ver"), (Rec::Never, "İzin verme")] {
                            if ui.add_enabled_ui(!guest || r <= old.record, |ui| look::pick(ui, p.record == r, t)).inner.clicked() { p.record = r }
                        }
                    });
                }
                if p.mode == Mode::Auto {
                    ui.label(look::dim(if p.control { "CemoDesk açıkken istediği an bilgisayarını kullanabilir. Sadece çok güvendiğin kişi için seç." } else { "CemoDesk açıkken istediği an ekranını görebilir." }).color(look::WARN()));
                }
                if guest {
                    ui.label(look::dim("Şu an biri bağlı. Yetkileri sadece kısabilirsin.").color(look::WARN()));
                }
                if !seen {
                    ui.add_space(4.0);
                    let pass = &self.cfg.contacts[i].pass;
                    let (_, t) = self.theirs.get_or_insert_with(|| {
                        let t = pass.as_deref().and_then(|p| sys::unprotect(p).ok()).unwrap_or_default();
                        (t.clone(), t)
                    });
                    ui.separator();
                    ui.label(look::strong("Sen ona bağlanırken", 15.0));
                    look::secret(ui, t, &mut self.peek, "Sana verdiği şifre (isteğe bağlı)");
                    ui.label(look::dim("Yazarsan ona sorulmadan bağlanırsın. Boş bırakırsan ekranında onay penceresi çıkar."));
                }
            };
            // Devami varsa kaydirma cubugu hep gorunur.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
            egui::ScrollArea::vertical().max_height((area.y - 210.0).max(120.0)).show(ui, |ui| {
                if wide {
                    let gap = ui.spacing().item_spacing.x;
                    ui.spacing_mut().item_spacing.x = 20.0;
                    ui.columns(2, |c| {
                        for (n, ui) in c.iter_mut().enumerate() {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.vertical(|ui| part(ui, n == 1));
                        }
                    });
                } else {
                    part(ui, false);
                    ui.add_space(4.0);
                    part(ui, true);
                }
            });
            ui.add_space(6.0);
            if look::wide(ui, "Tamam", Kind::Main, true).clicked() { close = true }
            ui.vertical_centered(|ui| {
                let t = if self.confirm_delete { look::dim("Verdiğin yetkiler ve özel şifresi de silinir. Silmek için bir kez daha bas").color(look::BAD()) } else { look::dim("Arkadaşı listeden sil") };
                if ui.add(egui::Button::new(t).frame(false)).clicked() {
                    delete = self.confirm_delete;
                    self.confirm_delete = true;
                }
            });
        });
        if let Some(n) = set_own {
            self.typing = None;
            // Sifrelenip kaydedilemezse eskisi kalir.
            match n.as_deref().map(sys::protect).transpose() {
                Ok(n) => { self.cfg.contacts[i].own = n; self.save() }
                Err(e) => self.note = Some(format!("Şifre kaydedilemedi: {e}")),
            }
        }
        if let Some(n) = new_name {
            let used: Vec<String> = self.cfg.contacts.iter().filter(|c| c.id != id).map(|c| c.name.clone()).collect();
            let c = &mut self.cfg.contacts[i];
            c.name = renamed(&c.name, &n, &used);
            c.says = c.says.take().filter(|s| !proto::same_nick(s, &c.name));
            self.save();
        }
        if p != old {
            self.cfg.contacts[i].perm = p;
            self.save();
        }
        let closing = close || m.should_close();
        // Yalnizca "Tamam" kaydeder; disari tiklamak yarim yazilani atar.
        if close && !delete && let Some((was, t)) = self.theirs.take() && was != t {
            match Some(t.trim()).filter(|t| !t.is_empty()).map(sys::protect).transpose() {
                Ok(p) => { self.cfg.contacts[i].pass = p; self.save() }
                Err(e) => self.note = Some(format!("Şifre kaydedilemedi: {e}")),
            }
        }
        if delete {
            self.cfg.contacts.remove(i);
            self.save();
        }
        if closing || delete {
            (self.edit, self.typing, self.theirs, self.rename, self.peek) = (None, None, None, None, false);
        }
    }

    fn share_card(&mut self, ui: &mut egui::Ui, h: f32) {
        let (num, num_ready, err) = { let s = self.sh.lock(); (code::pretty(&s.code), s.code_ready, s.error.clone()) };
        let mut off = false;
        look::card(ui, h, |ui| {
            look::title(ui, ikon::SCREEN_SHARE, "Kendi ekranını göster", 19.0);
            ui.label(look::dim(if self.cfg.unattended.is_some() { "Bu numarayı arkadaşına gönder." } else { "Bu numarayı arkadaşına gönder. Bağlanırken sana sorulur." }));
            ui.add_space(4.0);
            if let Some(e) = err {
                ui.colored_label(look::BAD(), e);
                return;
            }
            egui::Frame::new().fill(look::FIELD()).corner_radius(16).inner_margin(egui::Margin::symmetric(14, 16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    let color = if num_ready { look::TEXT() } else { look::LINE() };
                    ui.label(look::strong(&num, 38.0).color(color));
                });
            });
            let copied = self.copied.is_some_and(|t| t.elapsed().as_secs() < 3);
            let (label, fill) = match (num_ready, copied) {
                (false, _) => ("Numara hazırlanıyor...", Kind::Main),
                (_, true) => ("Kopyalandı", Kind::Good),
                _ => ("Numarayı kopyala", Kind::Main),
            };
            if look::wide_ico(ui, if copied { ikon::CHECK } else { ikon::CONTENT_COPY }, label, fill, num_ready).clicked() {
                ui.ctx().copy_text(num);
                self.copied = Some(Instant::now());
            }
            if copied {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            if ui.add(egui::Button::new((look::ico(ikon::REFRESH, 16.0).color(look::DIM()), look::dim("Numarayı değiştir"))).frame(false)).on_hover_text("Eski numara artık çalışmaz").clicked() {
                self.sh.renew_code();
            }
            let wait = self.sh.lock().ticket.as_ref().and_then(|t| Some((t.name.clone()?, t.until.checked_duration_since(Instant::now())?, t.until)));
            if let Some((who, left, until)) = wait {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                egui::Frame::new().fill(look::FIELD()).corner_radius(14).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if look::btn(ui, Kind::Soft, "", "Vazgeç").on_hover_text("Bekleme. Geri gelirse yeniden sana sorulur.").clicked() {
                            self.sh.lock().ticket.take_if(|t| t.until == until);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(look::txt(format!("{} telefonunda başka uygulamaya geçti. {}:{:02} içinde sormadan dönebilir.", proto::nick_of(&who), left.as_secs() / 60, left.as_secs() % 60), 13.5)).wrap());
                        });
                    });
                }));
            }
            if self.cfg.unattended.is_some() {
                egui::Frame::new().fill(look::WARN_BOX()).corner_radius(14).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        off = look::btn(ui, Kind::Soft, "", "Kapat").clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(look::txt("Şifreni bilen, sana sorulmadan bilgisayarını kullanabilir.", 13.5).color(look::WARN())).wrap());
                        });
                    });
                }));
            }
        });
        if off {
            self.set_unattended(None);
        }
    }

    /// Son 1 dakikayi kaydet.
    fn record_card(&mut self, ui: &mut egui::Ui) {
        let l = self.sh.rec.look();
        look::card(ui, 0.0, |ui| {
            let mut on = self.cfg.rec;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let t = if on { "Açık" } else { "Kapalı" };
                    if ui.add(look::toggle(&mut on, t)).changed() {
                        self.cfg.rec = on;
                        if on { record_own(&self.sh, self.cfg.rec_screen) } else { self.sh.rec.stop() }
                        self.save();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| look::title(ui, ikon::SCREEN_RECORD, "Son 1 dakikam", 17.0));
                });
            });
            ui.label(look::dim(if on {
                "Güzel bir an olunca Kaydet'e bas. Oyunda: Ctrl + Alt + R. Ekranında ve hoparlöründe ne varsa videoya girer. Oda kapanınca durur."
            } else {
                "Kendi ekranın için. Açık tut, güzel bir an olunca sonradan kaydet. 200-300 MB bellek kullanır, sen kaydetmeden diske yazılmaz."
            }));
            if !on {
                return;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(500));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let label = match (l.saving, l.seconds) {
                    (true, _) => "Kaydediliyor...".into(),
                    _ if l.paused => "Duraklatıldı".into(),
                    (_, n @ 0..60) => format!("Kaydet ({n} sn birikti)"),
                    _ => "Son 1 dakikayı kaydet".into(),
                };
                if ui.add_enabled_ui(!l.saving && l.seconds > 0, |ui| look::btn(ui, Kind::Main, ikon::SAVE, &label)).inner.clicked() {
                    keep(&self.sh, &self.sh.rec);
                }
                let mons = capture::monitors();
                if mons.len() > 1 {
                    let now = mons.iter().position(|m| m.id == self.cfg.rec_screen).unwrap_or(0);
                    for (i, m) in mons.iter().enumerate() {
                        if look::pick(ui, i == now, format!("Ekran {}", i + 1)).clicked() && i != now {
                            self.cfg.rec_screen = m.id;
                            record_own(&self.sh, m.id);
                            self.save();
                        }
                    }
                }
                if l.saved.is_some() && look::btn(ui, Kind::Soft, ikon::FOLDER_OPEN, "Klasörü aç").clicked() {
                    guide::open(&rec::root());
                }
            });
            if l.no_key {
                ui.label(look::dim("Ctrl + Alt + R'yi başka bir program kullanıyor, buradaki düğmeyle kaydet.").color(look::WARN()));
            }
            if let Some(e) = l.error {
                ui.label(look::dim(e).color(look::WARN()));
            } else if let Some((p, _)) = l.saved {
                ui.label(look::dim(format!("Kaydedildi: {}", p.file_name().unwrap_or_default().to_string_lossy())).color(look::OK()));
            }
        });
    }

    /// Menudeki kayit satiri: izin varsa biriktirmeye baslar, yoksa ister.
    fn record_row(&self, ui: &mut egui::Ui, allowed: bool) {
        if self.t.sh.reel.look().on && allowed {
            return; // dugmesi cubukta
        }
        let waiting = !allowed && self.t.sh.lock().view.as_ref().is_some_and(|v| v.asked == net::Asked::Waiting);
        let (label, hint) = match (waiting, allowed) {
            (true, _) => ("Kayıt izni bekleniyor...", "Arkadaşının izin vermesi bekleniyor"),
            (_, true) => ("Son 1 dakikayı hazır tut", "Biriktirmeye başlar. Sonra istediğin an son 1 dakikayı kaydedersin."),
            _ => ("Kayıt için izin iste", "Ekranının son 1 dakikasını kaydetmek için arkadaşından izin ister."),
        };
        if look::menu_do(ui, ikon::SCREEN_RECORD, label, false, !waiting, hint) {
            // Izin tam bu sirada verilmis olabilir: guncel duruma bakilir.
            let ask = self.t.sh.lock().view.as_mut().filter(|v| !v.record).map(|v| { v.asked = net::Asked::Waiting; v.tx.send(ToHost::AskRecord) });
            if ask.is_none() {
                self.t.sh.reel_start();
            }
            ui.close();
        }
    }

    /// Izledigim arkadasin son 1 dakikasi; yalnizca biriktirirken cubukta durur.
    fn record_button(&mut self, ui: &mut egui::Ui, allowed: bool) {
        let reel = &self.t.sh.reel;
        let l = reel.look();
        if !l.on || !allowed {
            return;
        }
        if look::dock(ui, ikon::SCREEN_RECORD, true, true, "Hazır tutmayı bırak, biriken silinir").clicked() {
            reel.stop();
            return;
        }
        let done = l.saved.as_ref().is_some_and(|s| s.1.elapsed() < Duration::from_secs(4));
        let (icon, label) = match (l.saving, done) {
            (true, _) => (ikon::SAVE, "Kaydediliyor...".to_string()),
            (_, true) => (ikon::CHECK, "Kaydedildi".into()),
            _ => (ikon::SAVE, format!("Kaydet ({} sn)", l.seconds)),
        };
        let r = ui.add_enabled_ui(!l.saving && l.seconds > 0, |ui| look::btn(ui, if done { Kind::Good } else { Kind::Main }, icon, &label)).inner;
        if r.on_hover_text(l.error.unwrap_or("Videolar klasöründe, CemoDesk içine kaydedilir. Ses, sen duyuyorsan kaydolur.".into())).clicked() {
            keep(&self.t.sh, reel);
        }
        if l.saved.is_some() && look::dock(ui, ikon::FOLDER_OPEN, false, true, "Videoların klasörünü aç").clicked() {
            guide::open(&rec::root());
        }
    }

    fn room_card(&mut self, ui: &mut egui::Ui) {
        let (may, note) = { let s = self.sh.lock(); (s.online && !s.host_busy, s.room_note.clone()) };
        let may = may && self.t.sh.lock().connecting.is_none();
        look::card(ui, 0.0, |ui| {
            look::title(ui, ikon::GROUP, "Grupla izleyin", 17.0);
            ui.label(look::dim("Oda aç, numarasını gruba at. Gelenleri sen onaylarsın, ekranını birlikte izlerler. Süresini sen seçersin, dolunca kendiliğinden silinir."));
            ui.add_space(4.0);
            if look::wide_ico(ui, ikon::MEETING_ROOM, "Oda aç", Kind::Soft, may).clicked() {
                self.picker = Some(Picker::new(PickFor::Open, ui.ctx()));
            }
            if let Some(n) = note {
                ui.colored_label(look::WARN(), n);
            }
        });
    }

    /// CemoDesk penceresini yakalamadan gizler ya da geri acar. false: olmadi, her cizimde yeniden denenir.
    fn veil(&mut self, on: bool) -> bool {
        if on != self.veiled && (cfg!(feature = "onizleme") || sys::hide_from_capture(HWND(keys::WINDOW.load(SeqCst) as *mut _), on)) {
            self.veiled = on;
        }
        self.veiled == on
    }

    fn life(&self) -> u16 {
        if room::LIVES.contains(&self.cfg.room_life) { self.cfg.room_life } else { room::LIFE }
    }

    /// Oda acilirken: ne kadar sursun, kim kaydedebilsin.
    fn room_rules(ui: &mut egui::Ui, cfg: &mut Config, life: u16) {
        look::title(ui, ikon::SCHEDULE, "Ne kadar açık kalsın?", 16.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for m in room::LIVES {
                if look::pick(ui, life == m, room::span(m)).clicked() {
                    cfg.room_life = m;
                }
            }
        });
        ui.label(look::dim("Bitmeden 5 dakika önce haber verilir, istersen uzatırsın."));
        ui.add_space(6.0);
        look::title(ui, ikon::SCREEN_RECORD, "Son 1 dakikayı kaydetme", 16.0);
        ui.add(look::toggle(&mut cfg.room_rec, "Odadakiler kaydedebilsin")).on_hover_text("Ekranının ve paylaştığın sesin son 1 dakikasını kendi bilgisayarlarına video olarak kaydedebilirler.");
        ui.label(look::dim(if cfg.room_rec { "Herkese açık. Oda içinden istediğin an kapatabilirsin." } else { "Kapalıyken kaydetmek isteyen senden izin ister." }));
        ui.add(look::toggle(&mut cfg.rec, "Ben de kendi ekranımı kaydedebileyim")).on_hover_text("Oda açıkken son 1 dakika hazır tutulur, 200-300 MB bellek kullanır. Kaydet'e basmadan diske yazılmaz. Oyunda: Ctrl + Alt + R");
        ui.add_space(8.0);
    }

    fn open_room(&mut self, screen: Option<u64>, ctx: &egui::Context) {
        if screen.is_none() && !self.veil(true) {
            self.picker = Some(Picker { warn: true, ..Picker::new(PickFor::Open, ctx) });
            return;
        }
        if let Some(r) = room::open(&self.sh) {
            if let Some(id) = screen {
                r.pick(id);
                if !window::is_window(id) {
                    self.cfg.rec_screen = id;
                }
            }
            r.set_life(self.life());
            r.rec_all.store(self.cfg.room_rec, SeqCst);
            self.save();
            if self.cfg.rec && !cfg!(feature = "onizleme") {
                record_own(&self.sh, self.cfg.rec_screen);
            }
            (self.copied, self.t.big) = (None, false);
            self.t.chat.draft.clear();
            self.rt.spawn(room::run(self.sh.clone(), r));
        }
    }

    fn picker_dialog(&mut self, ui: &mut egui::Ui) {
        let life = self.life();
        let Some(p) = &mut self.picker else { return };
        for (t, s) in p.tex.iter_mut().zip(p.shots.lock().unwrap().iter_mut()) {
            if let Some(img) = s.take() {
                *t = Some(ui.ctx().load_texture("onizleme", img, egui::TextureOptions::LINEAR));
            }
        }
        // Pencere acikken ekran takilip cikarilirsa resimler artik dogru degildir.
        let same = p.mons.iter().map(|m| m.id).eq(capture::monitors().iter().map(|m| m.id));
        if !same {
            *p = Picker { warn: p.warn, ..Picker::new(p.why, ui.ctx()) };
        }
        if p.wins.1.elapsed() > Duration::from_secs(2) {
            p.wins = (window::list(), Instant::now());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let (title, text) = match p.why {
            PickFor::Open => ("Oda aç", "Ayarlarını yap, sonra göstereceğini seç: oda hemen açılır."),
            PickFor::Change => ("Odaya ne göstereceksin?", "Seçtiğin an odaya o gider."),
            PickFor::Share => ("Odaya ekranını göster", "Göstereceğini seç. Oda sahibi izin verince herkes onu görür, istediğin an bitirirsin."),
        };
        let mut chosen = None;
        let m = egui::Modal::new(egui::Id::unique("ekran-sec")).frame(look::dialog()).show(ui.ctx(), |ui| {
            let n = p.mons.len().clamp(1, 8);
            let (cols, w) = (n.min(2), 250.0);
            ui.set_width((w + 8.0) * cols.max(2) as f32);
            look::title(ui, ikon::SCREEN_SHARE, title, 20.0);
            ui.label(look::dim(text));
            ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
            let tall = (ui.ctx().content_rect().height() - 190.0).max(160.0);
            egui::ScrollArea::vertical().id_salt("oda-ac").max_height(tall).show(ui, |ui| {
            if matches!(p.why, PickFor::Open) {
                ui.add_space(6.0);
                Self::room_rules(ui, &mut self.cfg, life);
                look::title(ui, ikon::SCREEN_SHARE, "Ne göstereceksin?", 18.0);
                ui.label(look::dim("Odadakiler yalnızca seçtiğini görür. Sonra değiştirebilirsin."));
            }
            if p.bad {
                ui.label(look::dim("O pencere gösterilemiyor. Başka bir pencere ya da tüm ekranını seç.").color(look::WARN()));
            }
            if p.warn {
                ui.label(look::dim("Dikkat: CemoDesk penceresi gizlenemedi. Seçtiğin ekrandaysa numara, isimler ve sohbet de görünür. Yine de devam etmek için ekranı seç.").color(look::WARN()));
            }
            ui.add_space(8.0);
            if !p.wins.0.is_empty() {
                look::title(ui, ikon::WEB_ASSET, "Sadece bir pencere", 16.0);
                ui.label(look::dim("Örneğin yalnızca oyunun. Bildirimlerin ve diğer pencerelerin görünmez."));
                let full = (w + 8.0) * cols.max(2) as f32;
                egui::ScrollArea::vertical().id_salt("pencereler").max_height(174.0).max_width(full).show(ui, |ui| for x in &p.wins.0 {
                    let (r, resp) = ui.allocate_exact_size(vec2(full - 14.0, 38.0), Sense::click());
                    let hot = resp.hovered() || resp.has_focus();
                    ui.painter().rect(r, 9.0, if hot { look::SOFT() } else { look::FIELD() }, Stroke::new(1.0, if hot { look::ACCENT() } else { look::LINE() }), egui::StrokeKind::Inside);
                    let mid = r.center().y;
                    ui.painter().text(pos2(r.left() + 12.0, mid), Align2::LEFT_CENTER, ikon::WEB_ASSET, look::ico_font(18.0), look::ICON());
                    let app = ui.painter().text(pos2(r.right() - 12.0, mid), Align2::RIGHT_CENTER, short(&x.app, 18), FontId::proportional(13.0), look::DIM());
                    ui.painter().with_clip_rect(r.with_max_x(app.left() - 10.0)).text(pos2(r.left() + 40.0, mid), Align2::LEFT_CENTER, short(&x.title, 46), FontId::proportional(14.5), look::TEXT());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {}", x.title, x.app)));
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        chosen = Some(x.id);
                    }
                });
            }
            ui.add_space(8.0);
            look::title(ui, ikon::DESKTOP_WINDOWS, "Tüm ekranım", 16.0);
            ui.label(look::dim("Bildirimler ve açtığın diğer pencereler de görünür."));
            egui::Grid::new("ekranlar").spacing(vec2(8.0, 10.0)).show(ui, |ui| for (i, (mon, tex)) in p.mons.iter().zip(&p.tex).take(8).enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(w, 176.0), Sense::click());
                let edge = if resp.hovered() || resp.has_focus() { look::ACCENT() } else { look::LINE() };
                ui.painter().rect(r, 10.0, look::FIELD(), Stroke::new(2.0, edge), egui::StrokeKind::Inside);
                let pic = Rect::from_min_max(r.min + vec2(8.0, 8.0), r.max - vec2(8.0, 34.0));
                match tex {
                    Some(t) => {
                        let s = t.resolution_vec2();
                        let k = (pic.width() / s.x).min(pic.height() / s.y);
                        ui.painter().image(t.id(), Rect::from_center_size(pic.center(), s * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => { ui.painter().text(pic.center(), Align2::CENTER_CENTER, ikon::DESKTOP_WINDOWS, look::ico_font(40.0), look::DIM()); }
                }
                ui.painter().text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, format!("Ekran {}  ({} x {})", i + 1, mon.w, mon.h), FontId::proportional(14.0), look::TEXT());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Ekran {}", i + 1)));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    chosen = Some(mon.id);
                }
                if i % 2 == 1 {
                    ui.end_row();
                }
            });
            });
            ui.add_space(6.0);
            ui.button("Vazgeç").clicked()
        });
        let (why, warned) = (p.why, p.warn);
        if m.inner || m.should_close() || chosen.is_some() {
            self.picker = None;
        }
        let Some(id) = chosen else { return };
        if !window::hold(id) {
            // Kapandi ya da Windows bu pencereyi vermiyor.
            self.picker = Some(Picker { bad: true, ..Picker::new(why, ui.ctx()) });
            return;
        }
        // Once pencere gizlenir, sonra yayin istenir: hizli onayda sohbet ve isimler yayina girmesin.
        if !self.veil(true) && !warned {
            self.picker = Some(Picker { warn: true, ..Picker::new(why, ui.ctx()) });
            return;
        }
        match why {
            PickFor::Open => self.open_room(Some(id), ui.ctx()),
            PickFor::Change => {
                let r = self.sh.lock().room.clone();
                if let Some(r) = r {
                    r.pick(id);
                }
            }
            PickFor::Share => {
                let wish = room::Wish::new(id);
                if let Some(v) = self.t.sh.lock().view.as_mut() && let Some(r) = v.room.as_mut() && r.present.is_none() {
                    (r.wish, r.told) = (Some(wish), None);
                    let _ = v.tx.send(ToHost::Ask { n: wish.n, on: true });
                }
            }
        }
    }

    /// Oda sahibinin, ekranini gosteren uyeyi izledigi alan.
    fn stage(&mut self, ui: &mut egui::Ui, room: &Arc<room::Room>, name: &str, dark: bool, size: egui::Vec2) {
        if dark {
            self.t.tex = None;
            self.sh.frame.lock().unwrap().take();
        } else if let Some(f) = self.sh.frame.lock().unwrap().take_if(|f| Some(f.mon) == self.t.era) {
            match &mut self.t.tex {
                Some(t) => t.set(look::scene(f.img), egui::TextureOptions::LINEAR),
                None => self.t.tex = Some(ui.ctx().load_texture("ekran", look::scene(f.img), egui::TextureOptions::LINEAR)),
            }
        }
        let (area, resp) = ui.allocate_exact_size(size, Sense::click());
        ui.painter().rect_filled(area, 8.0, Color32::BLACK);
        let Some(t) = &self.t.tex else {
            let t = if dark { format!("{name} ekranını kararttı, birazdan döner") } else { "Görüntü bekleniyor...".into() };
            ui.painter().text(area.center(), Align2::CENTER_CENTER, t, FontId::proportional(17.0), Color32::GRAY);
            return;
        };
        let s = t.resolution_vec2();
        let r = Rect::from_center_size(area.center(), s * (area.width() / s.x).min(area.height() / s.y));
        ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if let Some(c) = room.stage_cursor() {
            draw_cursor(ui.painter(), r, c);
        }
        if self.t.pointing {
            let me = proto::full_name(&self.cfg.name, sys::pc_name());
            let hover = resp.hovered() && ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| r.contains(p));
            let sh = self.sh.clone();
            point_input(ui, r, hover, |_| !resp.contains_pointer(), &mut self.t.drawing, |k, x, y| {
                room.point(&sh, None, &me, k, (x, y));
                sh.marks.lock().unwrap().put(0, &me, k, x, y);
            });
        } else if resp.double_clicked() {
            self.t.big = !self.t.big;
        }
        if self.sh.marks.lock().unwrap().paint(&ui.painter().with_clip_rect(r), r, 0) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    fn stage_bar(&mut self, ui: &mut egui::Ui, room: &Arc<room::Room>, name: &str) {
        ui.horizontal_wrapped(|ui| {
            look::title(ui, ikon::SCREEN_SHARE, &format!("{name} ekranını gösteriyor"), 17.0);
            if look::dock(ui, if self.t.big { ikon::FULLSCREEN_EXIT } else { ikon::FULLSCREEN }, self.t.big, true, if self.t.big { "Küçült" } else { "Büyüt (görüntüye çift tıklamak da olur)" }).clicked() {
                self.t.big = !self.t.big;
            }
            if look::dock(ui, ikon::DRAW, self.t.pointing, true, if self.t.pointing { "İşaretlemeyi bitir" } else { "İşaret et\nTıkla, halka çiz. Sürükle, ok çiz. Sağ tık siler.\nHiçbir yere basılmaz." }).clicked() {
                (self.t.pointing, self.t.drawing) = (!self.t.pointing, false);
            }
            if look::btn(ui, Kind::Outline, ikon::STOP_SCREEN_SHARE, "Göstermesini bitir").clicked() {
                room.end_stage(None);
            }
        });
    }

    /// Oda acikken ana ekranin yerine gecer.
    fn room_screen(&mut self, ui: &mut egui::Ui, room: &Arc<room::Room>) {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        if !self.veiled && !cfg!(feature = "onizleme") {
            ui.label(look::dim("Dikkat: CemoDesk penceresi yayında görünebilir. Numara ve sohbet görünmesin istersen pencereyi küçült.").color(look::WARN()));
        }
        self.room_door(ui, room);
        if let Some((name, _, dark)) = room.presenter() {
            look::card(ui, 0.0, |ui| {
                self.stage_bar(ui, room, &name);
                let w = ui.available_width();
                self.stage(ui, room, &name, dark, vec2(w, (w * 9.0 / 16.0).min(420.0)));
            });
            ui.add_space(6.0);
        } else {
            (self.t.tex, self.t.big) = (None, false);
            (self.t.pointing, self.t.drawing) = (false, false);
            self.sh.frame.lock().unwrap().take();
        }
        if ui.available_width() > 700.0 {
            ui.columns(2, |c| {
                self.room_number(&mut c[0], room);
                c[0].add_space(4.0);
                self.room_options(&mut c[0], room);
                c[0].add_space(4.0);
                self.record_card(&mut c[0]);
                Self::room_people(&mut c[1], room);
                c[1].add_space(4.0);
                self.room_voice(&mut c[1], room);
                c[1].add_space(4.0);
                self.room_cams(&mut c[1], room);
                c[1].add_space(4.0);
                self.room_chat(&mut c[1], room);
            });
        } else {
            self.room_number(ui, room);
            ui.add_space(6.0);
            Self::room_people(ui, room);
            ui.add_space(6.0);
            self.room_voice(ui, room);
            ui.add_space(6.0);
            self.room_cams(ui, room);
            ui.add_space(6.0);
            self.room_chat(ui, room);
            ui.add_space(6.0);
            self.room_options(ui, room);
            ui.add_space(6.0);
            self.record_card(ui);
        }
        look::moods(ui.ctx(), ui.ctx().content_rect().shrink2(vec2(8.0, 66.0)), true, &room.moods());
        ui.add_space(70.0); // cubugun altinda bir sey kalmasin
        self.owner_bar(ui, room);
    }

    /// Girmek ve ekranini gostermek isteyenler: en ustte, gozden kacmasin.
    fn room_door(&self, ui: &mut egui::Ui, room: &room::Room) {
        for (name, id, since, seen) in room.waiting() {
            let (mut t, mut bad) = Self::vouch(&self.cfg.contacts, &id.to_z32(), &name).unwrap_or((match seen {
                room::Seen::Back => "Az önce odadaydı, geri dönmek istiyor.",
                room::Seen::Twin => "",
                room::Seen::New => "Takma adını kendisi yazdı. Beklemiyorsan reddet.",
            }.into(), false));
            if seen == room::Seen::Twin {
                t = format!("Dikkat: Bu odada aynı takma adlı başka biri daha var. {t}").trim_end().into();
                bad = true;
            }
            if let Some(yes) = Self::knock(ui, &name, &id, since, "girmek istiyor", (&t, bad), "Kabul et") {
                room.answer(id, yes);
            }
        }
        for (name, id, since) in room.rec_asking() {
            let t = "Oda açık olduğu sürece ekranının ve paylaştığın sesin son 1 dakikasını kaydedebilir.";
            if let Some(yes) = Self::knock(ui, &name, &id, since, "kaydetmek için izin istiyor", (t, false), "İzin ver") {
                room.allow_rec(id, yes);
            }
        }
        for (name, id, since) in room.asking() {
            let t = match room.presenter() {
                Some(p) => format!("İzin verirsen {} bitirir, herkes yeni ekranı görür.", p.0),
                None => "İzin verirsen senin ekranın kararır, herkes onu görür.".into(),
            };
            if let Some(yes) = Self::knock(ui, &name, &id, since, "ekranını göstermek istiyor", (&t, false), "İzin ver") {
                room.allow(&self.sh, id, yes);
            }
        }
    }

    fn knock(ui: &mut egui::Ui, name: &str, id: &iroh::EndpointId, since: Duration, what: &str, (note, bad): (&str, bool), yes: &str) -> Option<bool> {
        let mut answer = None;
        egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.5, look::WARN())).corner_radius(20).inner_margin(egui::Margin::symmetric(18, 12)).show(ui, |ui| {
            ui.horizontal(|ui| {
                look::avatar(ui, name, &id.to_z32(), 36.0);
                // Uzun yazi dugmelerin altina tasmasin.
                let w = (ui.available_width() - 210.0).max(160.0);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(look::strong(format!("{name} {what}"), 16.0)).wrap());
                    ui.add(egui::Label::new(if bad { look::dim(note).color(look::WARN()) } else { look::dim(note) }).wrap());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if look::btn(ui, Kind::Outline, "", "Reddet").clicked() {
                        answer = Some(false);
                    }
                    // Pencere tam tiklarken acilirsa yanlislikla kabul edilmesin.
                    let armed = since > Duration::from_millis(900);
                    if !armed {
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                    if ui.add_enabled_ui(armed, |ui| look::btn(ui, Kind::Main, "", yes)).inner.clicked() {
                        answer = Some(true);
                    }
                });
            });
        });
        ui.add_space(6.0);
        answer
    }

    fn room_chat(&mut self, ui: &mut egui::Ui, room: &room::Room) {
        look::card(ui, 0.0, |ui| {
            look::title(ui, ikon::CHAT, "Sohbet", 17.0);
            if let Some(t) = look::chat(ui, &room.lines(), &mut self.t.chat.draft, 130.0, "Yazılanlar oda kapanınca silinir.") {
                room.say(&proto::full_name(&self.cfg.name, sys::pc_name()), &t);
            }
        });
    }

    /// Sure bitmek uzere ya da doldu: uzatma dugmeleri.
    fn room_time(ui: &mut egui::Ui, room: &room::Room) {
        if !room.may_extend() {
            return;
        }
        egui::Frame::new().fill(look::WARN_BOX()).corner_radius(16).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match room.over() {
                Some(s) => {
                    ui.label(look::strong("Süre doldu. Devam edelim mi?", 16.0).color(look::WARN()));
                    ui.label(look::dim(format!("Yayın durdu, odadakiler seni bekliyor. {s} saniye içinde uzatmazsan oda silinir.")));
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                None => { ui.label(look::strong("Oda birazdan kapanacak. Ne kadar uzatayım?", 15.0).color(look::WARN())); }
            }
            ui.horizontal_wrapped(|ui| for m in [15, 30, 60] {
                if look::btn(ui, if m == 30 { Kind::Main } else { Kind::Soft }, ikon::MORE_TIME, &format!("+{}", room::span(m))).clicked() {
                    room.extend(m);
                }
            });
        });
        ui.add_space(4.0);
    }

    fn room_number(&mut self, ui: &mut egui::Ui, room: &room::Room) {
        look::card(ui, 0.0, |ui| {
            let left = room.left().as_secs().div_ceil(60);
            ui.horizontal(|ui| {
                ui.label(look::ico(ikon::MEETING_ROOM, 23.0).color(look::ICON()));
                ui.label(look::strong("Odan açık", 19.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let c = if room.may_extend() { look::WARN() } else { look::DIM() };
                    ui.label(look::dim(match left { 0 => "Süre doldu".into(), 1..100 => format!("{left} dk kaldı"), _ => format!("{} sa {} dk kaldı", left / 60, left % 60) }).color(c)).on_hover_text("Son 5 dakikada uzatabilirsin. Süre dolunca yayın durur, uzatmazsan oda 1 dakika sonra silinir.");
                    ui.label(look::ico(ikon::SCHEDULE, 17.0).color(c));
                });
            });
            ui.label(look::dim("Numarayı grubuna at. Girmek isteyen önce sana sorulur, bilgisayarını kullanamaz."));
            Self::room_time(ui, room);
            ui.add_space(4.0);
            let ready = room.ready.load(SeqCst);
            egui::Frame::new().fill(look::FIELD()).corner_radius(16).inner_margin(egui::Margin::symmetric(14, 16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| ui.label(look::strong(code::pretty(&room.code()), 38.0).color(if ready { look::TEXT() } else { look::LINE() })));
            });
            let copied = self.copied.is_some_and(|t| t.elapsed().as_secs() < 3);
            let (label, fill) = match (ready, copied) {
                (false, _) => ("Oda hazırlanıyor...", Kind::Main),
                (_, true) => ("Kopyalandı", Kind::Good),
                _ => ("Numarayı kopyala", Kind::Main),
            };
            if look::wide_ico(ui, if copied { ikon::CHECK } else { ikon::CONTENT_COPY }, label, fill, ready).clicked() {
                ui.ctx().copy_text(code::pretty(&room.code()));
                self.copied = Some(Instant::now());
            }
        });
    }

    /// Oda sahibinin alttaki cubugu: kaydirinca da elinin altinda kalir.
    fn owner_bar(&mut self, ui: &mut egui::Ui, room: &Arc<room::Room>) {
        let area = ui.ctx().content_rect();
        let shadow = egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: Color32::from_black_alpha(70) };
        // Orta katman: soru pencereleri ustunde kalir.
        egui::Area::new(egui::Id::unique("oda-cubugu")).order(egui::Order::Middle).pivot(Align2::CENTER_BOTTOM).fixed_pos(pos2(area.center().x, area.bottom() - 12.0)).movable(false).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(26).shadow(shadow).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if let Some(c) = room.cam() {
                    if !c.on() && room.cams_on() >= cam::MAX_ON {
                        look::round(ui, ikon::VIDEOCAM_OFF, false, false, "Aynı anda en fazla 6 kamera açılabilir.");
                    } else {
                        self.cam_button(ui, &c.clone(), false);
                    }
                }
                if let Some(v) = room.voice() {
                    let (i, hint) = Self::mic_hint(&v, false);
                    let (mic, pick) = look::split(ui, i, v.mic(), true, &hint, "Mikrofon seç");
                    if mic.clicked() {
                        v.set_mic(!v.mic());
                    }
                    self.mic_menu(&pick);
                }
                look::gap(ui);
                let (off, can) = (room.hidden(), room.presenter().is_none() && room.over().is_none());
                if look::dock(ui, if off { ikon::VISIBILITY_OFF } else { ikon::VISIBILITY }, off, can, if off { "Ekranımı yeniden göster" } else { "Ekranı karart\nOdadakiler bekler, ekranını görmez ve sesini duymaz." }).clicked() {
                    room.toggle_hide();
                }
                let on = room.sound.load(SeqCst);
                if look::dock(ui, if on { ikon::VOLUME_UP } else { ikon::VOLUME_OFF }, on, true, if on { "Bilgisayarımın sesini kapat" } else { "Bilgisayarımın sesini paylaş\nOyun, müzik, sesli sohbet: çıkan her ses gider." }).clicked() {
                    room.sound.store(!on, SeqCst);
                }
                Self::react_buttons(ui, None, true, &|k| room.my_mood(k));
                ui.add_space(4.0);
                let end = if area.width() < 480.0 { look::hang_up(ui, "Odayı kapat\nHerkes çıkar, numara bir daha çalışmaz") } else { look::btn(ui, Kind::Danger, ikon::CALL_END, "Odayı kapat").on_hover_text("Herkes çıkar, numara bir daha çalışmaz") };
                if end.clicked() {
                    room.close();
                }
            }));
        });
    }

    fn room_people(ui: &mut egui::Ui, room: &Arc<room::Room>) {
        let (all, by) = (room.members(), room.presenter().map(|p| p.1));
        look::card(ui, 0.0, |ui| {
            look::title(ui, ikon::GROUP, &format!("Odadakiler ({}/{})", all.len(), room::MAX_MEMBERS), 17.0);
            if all.is_empty() {
                ui.label(look::dim("Henüz kimse yok. Biri girene kadar ekranın yayınlanmaz."));
            }
            for (id, name, left) in room.away() {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                ui.horizontal(|ui| {
                    look::avatar(ui, &name, &id.to_z32(), 32.0);
                    let w = ui.available_width() - 38.0 - ui.spacing().item_spacing.x;
                    ui.vertical(|ui| {
                        ui.set_width(w.max(60.0));
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(look::strong(&name, 15.0)).truncate());
                        ui.add(egui::Label::new(look::dim(format!("Telefonunda başka uygulamada, {}:{:02} bekleniyor", left.as_secs() / 60, left.as_secs() % 60)).size(12.5)).truncate());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if look::round(ui, ikon::CLOSE, false, true, "Bekleme. Dönmek isterse yeniden sana sorulur.").clicked() {
                            room.stop_waiting(id);
                        }
                    });
                });
            }
            for m in &all {
                ui.horizontal(|ui| {
                    look::avatar(ui, &m.name, &m.id.to_z32(), 32.0);
                    // Uzun yazi sagdaki dugmelerin altina tasmasin.
                    let cam = m.cam.load(SeqCst) || room.cam_barred(m.id);
                    let w = ui.available_width() - (38.0 + ui.spacing().item_spacing.x) * if cam { 4.0 } else { 3.0 };
                    ui.vertical(|ui| {
                        ui.set_width(w.max(60.0));
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(look::strong(&m.name, 15.0)).truncate());
                        let (t, c) = match net::link_info(&m.conn) {
                            _ if by == Some(m.id) => ("Ekranını gösteriyor".to_string(), look::ACCENT()),
                            Some((false, _)) => ("Yavaş yol, küçük görüntü".to_string(), look::WARN()),
                            _ if m.low.load(SeqCst) && !(cfg!(feature = "onizleme") && std::env::var("CEMOTEX_SOHBETSIZ").is_ok()) => ("İnterneti yavaş, küçük görüntü".to_string(), look::WARN()),
                            Some((_, ms)) => (format!("İzliyor, {ms} ms"), look::OK()),
                            None => ("Bağlanıyor".to_string(), look::DIM()),
                        };
                        if m.hand.load(SeqCst) {
                            let b = egui::Button::new((look::ico(ikon::FRONT_HAND, 15.0).color(look::WARN()), look::dim("El kaldırdı").size(12.5).color(look::WARN()))).frame(false).min_size(vec2(0.0, 20.0));
                            if ui.add(b).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Söz verdiysen elini indirmek için bas.").clicked() {
                                room.lower(m);
                            }
                            return;
                        }
                        ui.add(egui::Label::new(look::dim(t).size(12.5).color(c)).truncate());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if look::round(ui, ikon::PERSON_REMOVE, false, true, "Odadan çıkar. Bu odaya bir daha giremez.").clicked() {
                            room.kick(m.id);
                        }
                        let (all, one) = (room.rec_all.load(SeqCst), m.rec.load(SeqCst));
                        let barred = m.no_rec.load(SeqCst);
                        let may = !all && !barred && m.caps & proto::CAP_ASK != 0;
                        let hint = match (may, one) {
                            _ if barred => "Yetkiler'de bu kişi için kayıt kapalı.",
                            (false, _) if all => "Odadaki herkes kaydedebilir. Aşağıdaki anahtardan kapatabilirsin.",
                            (false, _) => "Kaydetmesi için CemoDesk'ini güncellemesi gerek.",
                            (_, true) => "Son 1 dakikayı kaydedebiliyor. İzni geri al.",
                            _ => "Son 1 dakikayı kaydetmesine izin ver.",
                        };
                        if look::round(ui, ikon::SCREEN_RECORD, (one || all) && !barred, may, hint).clicked() {
                            room.set_rec(m, !one);
                        }
                        let (can, gag, on) = (m.caps & proto::CAP_VOICE != 0, room.gagged(m.id), m.mic.load(SeqCst));
                        let hush = room.voice().is_some_and(|v| v.hushed(m.tag));
                        let hint = match (can, gag, hush, on) {
                            (false, ..) => "Konuşması için CemoDesk'ini güncellemesi gerek.",
                            (_, true, ..) => "Herkes için susturdun\nSeçenekler için bas.",
                            (_, _, true, _) => "Kendin için susturdun\nSeçenekler için bas.",
                            (.., true) => "Mikrofonu açık\nKendin ya da herkes için sustur.",
                            _ => "Mikrofonu kapalı\nKendin ya da herkes için sustur.",
                        };
                        let b = look::round(ui, if hush && !gag { ikon::VOLUME_OFF } else if on { ikon::MIC } else { ikon::MIC_OFF }, room.voice().is_some_and(|v| v.talking(m.tag)), can, hint);
                        #[cfg(feature = "onizleme")]
                        if std::env::var("CEMOTEX_SUSTUR").is_ok() {
                            egui::Popup::open_id(&b.ctx, egui::Id::unique(("sustur", m.tag)));
                        }
                        egui::Popup::menu(&b).id(egui::Id::unique(("sustur", m.tag))).gap(6.0)
                            .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).inner_margin(12)).show(|ui| {
                            ui.set_width(236.0);
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.add(egui::Label::new(look::strong(&m.name, 15.0)).truncate());
                            if let Some(v) = room.voice() && look::menu_do(ui, if hush { ikon::VOLUME_UP } else { ikon::VOLUME_OFF }, if hush { "Kendim için aç" } else { "Kendim için sustur" }, false, true, "Yalnızca senin duyduğun değişir, ona söylenmez.") {
                                v.hush(m.tag, !hush);
                            }
                            if look::menu_do(ui, if gag { ikon::MIC } else { ikon::MIC_OFF }, if gag { "Konuşmasına izin ver" } else { "Herkes için sustur" }, false, true, if gag { "Mikrofonunu yeniden açabilir, kendiliğinden açılmaz." } else { "Kimse duymaz. Sen izin verene kadar mikrofonunu açamaz." }) {
                                room.gag(m, !gag);
                            }
                        });
                        let (on, bar) = (m.cam.load(SeqCst), room.cam_barred(m.id));
                        if (on || bar) && look::round(ui, if on { ikon::VIDEOCAM } else { ikon::VIDEOCAM_OFF }, on, true, if bar { "Kamerası kapalı. Yeniden açmasına izin ver." } else { "Kamerası açık. Herkes için kapat, sen izin verene kadar açamaz." }).clicked() {
                            room.bar_cam(m, !bar);
                        }
                    });
                });
            }
            let mut locked = room.locked.load(SeqCst);
            ui.add_space(4.0);
            if ui.add(look::toggle(&mut locked, "Yeni kimse giremesin")).changed() {
                room.locked.store(locked, SeqCst);
            }
            let mut on = room.rec_all.load(SeqCst);
            if ui.add(look::toggle(&mut on, "Herkes son 1 dakikayı kaydedebilsin")).on_hover_text("Ekranının ve paylaştığın sesin son 1 dakikasını kendi bilgisayarlarına kaydedebilirler. Kapalıyken izin isterler.").changed() {
                room.set_rec_all(on);
            }
        });
    }

    fn room_options(&mut self, ui: &mut egui::Ui, room: &room::Room) {
        look::card(ui, 0.0, |ui| {
            look::title(ui, ikon::TUNE, "Senin ekranın", 17.0);
            let (off, other) = (room.hidden(), room.presenter());
            let over = room.over().is_some();
            let (i, t, c) = if off { (ikon::VISIBILITY, "Ekranımı yeniden göster", Kind::Main) } else { (ikon::VISIBILITY_OFF, "Ekranı karart, beklesinler", Kind::Soft) };
            if look::wide_ico(ui, i, t, c, other.is_none() && !over).clicked() {
                room.toggle_hide();
            }
            ui.label(match (&other, off) {
                (Some(p), _) => look::dim(format!("Şu an {} gösteriyor, senin ekranını kimse görmüyor. O bitirince de sen açana kadar karanlık kalır.", p.0)),
                _ if over => look::dim("Süre dolduğu için yayın durdu. Uzatınca kaldığı yerden devam eder.").color(look::WARN()),
                (_, true) => look::dim("Karartıldı: kimse ekranını görmüyor, sesi duymuyor.").color(look::WARN()),
                _ => look::dim("Şifre yazarken ya da ara verince bas. Oyunda: Ctrl+Alt+G"),
            });
            ui.add_space(4.0);
            let ms = capture::monitors();
            let one = window::is_window(room.source());
            let what = match room.screen(&ms) {
                Some(s) if one => window::title(s.id).map(|t| format!("Sadece \"{}\" görünüyor", short(&t, 34))),
                Some(s) => ms.iter().position(|m| m.id == s.id).map(|i| if ms.len() > 1 { format!("Ekran {} görünüyor", i + 1) } else { "Tüm ekranın görünüyor".into() }),
                None => None,
            };
            if other.is_none() && !off {
                ui.label(match &what {
                    Some(t) => look::dim(t),
                    None if one => look::dim("O pencere kapandı, yayın durdu. Ne göstereceğini seç.").color(look::WARN()),
                    None => look::dim("Ekran takıldı ya da çıkarıldı, yayın durdu. Ne göstereceğini seç.").color(look::WARN()),
                });
            }
            if ui.button((look::ico(if one { ikon::WEB_ASSET } else { ikon::DESKTOP_WINDOWS }, 18.0), "Gösterdiğimi değiştir")).clicked() {
                self.picker = Some(Picker::new(PickFor::Change, ui.ctx()));
            }
            ui.horizontal_wrapped(|ui| for (i, t) in ["Otomatik", "Net (1080p)", "Akıcı (720p)"].iter().enumerate() {
                if look::pick(ui, room.quality.load(SeqCst) == i as u8, *t).clicked() {
                    room.quality.store(i as u8, SeqCst);
                }
            });
            let mut on = room.sound.load(SeqCst);
            if ui.add(look::toggle(&mut on, "Bilgisayarımdaki tüm sesleri paylaş")).on_hover_text("Bilgisayarından çıkan her ses gider: oyun, müzik, sesli sohbet").changed() {
                room.sound.store(on, SeqCst);
            }
            if on && one {
                ui.label(look::dim("Diğer uygulamaların sesi de duyulur.").color(look::WARN()));
            }
            let mut on = room.points.load(SeqCst);
            if ui.add(look::toggle(&mut on, "Odadakiler ekranımda işaret edebilsin")).on_hover_text("Halka ve ok çizebilirler, hiçbir yere basamazlar. Çizilenler birkaç saniyede silinir.").changed() {
                room.points.store(on, SeqCst);
                if !on {
                    room.wipe();
                }
            }
            let (k, bps) = (room.members().iter().filter(|m| !m.low.load(SeqCst)).count(), room.bps.load(SeqCst) as f32 / 1e6);
            if k > 0 && bps > 0.0 {
                ui.label(look::dim(format!("Yükleme en fazla {:.0} Mbit/sn ({k} kişi x {bps:.1})", bps * k as f32)))
                    .on_hover_text("Herkese ayrı kopya gider. İnternetin yetmezse kalite kendiliğinden düşer.");
            }
        });
    }

    /// Ilk acilista bir kez: adini sor, nasil calistigini uc satirda anlat.
    fn welcome_dialog(&mut self, ui: &mut egui::Ui) {
        if !self.cfg.first || self.sh.lock().pending.is_some() {
            return;
        }
        egui::Modal::new(egui::Id::unique("hosgeldin")).frame(look::dialog()).show(ui.ctx(), |ui| {
            ui.set_width(350.0);
            ui.vertical_centered(|ui| {
                look::logo(ui, &self.logo, 60.0);
                ui.label(look::strong("CemoDesk'e hoş geldin", 21.0));
            });
            ui.add_space(6.0);
            for (n, t) in ["Ekranını göstermek için numaranı arkadaşına gönder.", "Onun ekranını görmek için numarasını yaz.", "Kimse sen izin vermeden bağlanamaz."].iter().enumerate() {
                look::step(ui, n + 1, t);
            }
            ui.add_space(6.0);
            ui.label(look::strong("Takma adın ne olsun?", 15.0));
            let r = look::field(ui, &mut self.cfg.name, "Takma adın", f32::INFINITY);
            Self::shown_name(ui, &self.cfg.name);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let named = !proto::clean_nick(&self.cfg.name).is_empty();
            if (look::wide(ui, "Başla", Kind::Main, named).clicked() || enter) && named {
                self.cfg.first = false;
                self.save_name();
            }
        });
    }

    fn shown_name(ui: &mut egui::Ui, nick: &str) {
        ui.label(look::dim(format!("Seni böyle görürler: {}", proto::full_name(nick, sys::pc_name()))))
            .on_hover_text("Parantez içindeki PC adını Windows verir, buradan değiştirilemez.");
    }

    /// Isme degil bilgisayarin anahtarina bakar. (yazi, uyari mi)
    fn vouch(contacts: &[Contact], id: &str, name: &str) -> Option<(String, bool)> {
        if let Some(c) = contacts.iter().find(|c| c.id == id) {
            return Some((format!("Arkadaş listendeki {}, aynı bilgisayar.", c.name), false));
        }
        contacts.iter().find(|c| proto::same_nick(&c.name, name))
            .map(|c| (format!("Dikkat: Listendeki {} değil, başka bir bilgisayar. Emin değilsen reddet.", c.name), true))
    }

    fn save_name(&mut self) {
        self.cfg.name = proto::clean_nick(&self.cfg.name);
        let name = proto::full_name(&self.cfg.name, sys::pc_name());
        self.tabs().for_each(|t| t.sh.lock().my_name = name.clone());
        self.sh.lock().my_name = name;
        self.save();
    }

    /// Guncellerken kesilecek bir sey var mi?
    fn busy(sh: &Shared) -> bool {
        let s = sh.lock();
        Self::taken(sh, &s)
    }

    fn taken(sh: &Shared, s: &net::State) -> bool {
        s.host_busy || s.host.is_some() || s.room.is_some() || s.pending.is_some() || sh.watches() > 0
    }

    fn install(&self, i: release::Info) {
        let (a, b) = (self.sh.clone(), self.sh.clone());
        self.rt.spawn(self.upd.clone().install(i, move |on| {
            let mut s = a.lock();
            let free = !on || !Self::taken(&a, &s);
            if free {
                s.closing = on;
            }
            free
        }, move || b.repaint()));
    }

    fn update_card(&mut self, ui: &mut egui::Ui) {
        use update::State;
        let state = self.upd.state();
        if self.fresh {
            look::card(ui, 0.0, |ui| ui.horizontal(|ui| {
                ui.label(look::ico(ikon::CHECK, 24.0).color(look::OK()));
                ui.label(look::strong(format!("CemoDesk {} sürümüne güncellendi", update::VERSION), 15.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.fresh = !look::dock(ui, ikon::CLOSE, false, true, "Kapat").clicked();
                });
            }));
            ui.add_space(6.0);
        }
        let (i, load, why) = match &state {
            State::Ready(i) => (i, None, None),
            State::Loading(i, p) => (i, Some(*p), None),
            State::Failed(i, e) => (i, None, Some(e)),
            _ => return,
        };
        if self.upd.hidden.load(SeqCst) {
            return;
        }
        look::card(ui, 0.0, |ui| {
            ui.horizontal(|ui| {
                ui.label(look::ico(ikon::SYSTEM_UPDATE_ALT, 26.0).color(look::ICON()));
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if load.is_none() {
                        if look::dock(ui, ikon::CLOSE, false, true, "Sonra hatırlat").clicked() {
                            self.upd.hidden.store(true, SeqCst);
                        }
                        let busy = Self::busy(&self.sh);
                        let label = if why.is_some() { "Yeniden dene" } else { "Güncelle" };
                        let r = ui.add_enabled_ui(!busy, |ui| look::btn(ui, Kind::Main, "", label)).inner
                            .on_disabled_hover_text("Bağlantı ya da oda sürerken güncellenmez.")
                            .on_hover_text("İndirir, imzasını doğrular ve CemoDesk'i yeniden açar. Ayarların ve arkadaşların kalır.");
                        if r.clicked() {
                            self.install(i.clone());
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(look::strong(format!("Yeni sürüm hazır: {}", i.version), 15.5));
                        match (load, why) {
                            (Some(100), _) => { ui.label(look::dim("Doğrulanıyor, CemoDesk birazdan yeniden açılacak...")); }
                            (Some(p), _) => {
                                ui.label(look::dim(format!("İndiriliyor: %{p}")));
                                ui.add(egui::ProgressBar::new(p as f32 / 100.0).desired_height(6.0).desired_width(ui.available_width().min(360.0)).fill(look::ACCENT()));
                            }
                            (_, Some(e)) => { ui.add(egui::Label::new(look::dim(e).color(look::WARN())).wrap()); }
                            _ => {
                                let n: String = i.notes.chars().take(300).collect();
                                ui.add(egui::Label::new(look::dim(if n.is_empty() { "Şu an kullandığın: ".to_string() + update::VERSION } else { n })).wrap());
                            }
                        }
                    }));
                });
            });
        });
        ui.add_space(6.0);
    }

    /// Normal acildi: "Hayır" denmis ya da Windows ile baslamis.
    fn admin_card(&mut self, ui: &mut egui::Ui) {
        let demo = cfg!(feature = "onizleme");
        if self.plain_ok || self.cfg.plain || !raise::able() || demo && std::env::var("CEMOTEX_NORMAL").is_err() || self.updating() {
            return;
        }
        const TITLE: &str = "Yönetici olarak açık değil";
        const WHY: &str = "Yönetici olarak açılmış oyun ve programlarda arkadaşın fareni ve klavyeni kullanamaz.";
        let busy = Self::busy(&self.sh);
        let (mut close, mut open) = (false, false);
        let mut go = |ui: &mut egui::Ui, kind: Kind, wide: f32| {
            let r = ui.add_enabled_ui(!busy, |ui| {
                ui.set_min_width(wide);
                look::btn(ui, kind, "", "Yönetici olarak aç")
            }).inner;
            open = r.on_disabled_hover_text("Bağlantı ya da oda sürerken yeniden açılmaz.").clicked();
        };
        look::card(ui, 0.0, |ui| {
            let narrow = ui.available_width() < 560.0;
            ui.horizontal(|ui| {
                ui.label(look::ico(ikon::ADMIN_PANEL_SETTINGS, 26.0).color(look::ICON()));
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = look::dock(ui, ikon::CLOSE, false, true, "Böyle kalsın").clicked();
                    if !narrow {
                        go(ui, Kind::Main, 0.0);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(look::strong(TITLE, 15.5));
                        if !narrow {
                            ui.add(egui::Label::new(look::dim(WHY)).wrap());
                        }
                    }));
                });
            });
            if narrow {
                ui.add(egui::Label::new(look::dim(WHY)).wrap());
                ui.add_space(4.0);
                go(ui, Kind::Main, 0.0);
            }
        });
        self.plain_ok = close;
        if open && raise::go("") {
            quit(ui.ctx());
        }
        ui.add_space(6.0);
    }

    fn updating(&self) -> bool {
        matches!(self.upd.state(), update::State::Loading(..) | update::State::Restart)
    }

    fn look_for_mics() -> (Arc<Mutex<audio::Devices>>, Instant, Option<voice::Probe>) {
        let all = Arc::<Mutex<audio::Devices>>::default();
        Self::fill_mics(all.clone());
        (all, Instant::now(), None)
    }
    /// Odadaki mikrofonumu kapatir.
    fn mute(&self) {
        if let Some(v) = self.sh.lock().room.as_ref().and_then(|r| r.voice()) {
            v.set_mic(false);
        }
        self.tabs().for_each(|t| _ = t.mute());
    }

    /// Mikrofon dugmesinin yanindaki ok: aygit secimi, konusma sekli, ayarlar.
    fn mic_menu(&mut self, at: &egui::Response) {
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_MIKMENU").is_ok() {
            egui::Popup::open_id(&at.ctx, egui::Id::unique("mikrofon-menu"));
        }
        egui::Popup::menu(at).id(egui::Id::unique("mikrofon-menu")).gap(12.0)
            .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).inner_margin(14)).show(|ui| {
            ui.set_width(290.0);
            if self.mic_list.1.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                self.mic_list.1 = Some(Instant::now()); // yeni takilan kulaklik da gorunsun
                Self::fill_mics(self.mic_list.0.clone());
            }
            ui.ctx().request_repaint_after(Duration::from_millis(300));
            let list = self.mic_list.0.lock().unwrap().clone();
            let (mut mic, mut out, mut key) = (self.cfg.mic.clone(), self.cfg.out.clone(), self.cfg.mic_key);
            let tall = (ui.ctx().content_rect().height() - 190.0).max(160.0);
            ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
            egui::ScrollArea::vertical().max_height(tall).show(ui, |ui| {
            ui.label(look::strong("Mikrofon", 15.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            if look::menu_row(ui, mic.is_empty(), "Windows'un seçtiği") {
                mic.clear();
            }
            for (id, name) in &list.mics {
                if look::menu_row(ui, mic == *id, &short(name, 36)) {
                    mic = id.clone();
                }
            }
            ui.separator();
            ui.label(look::strong("Sesi nereden duyayım?", 15.0));
            if look::menu_row(ui, out.is_empty(), "Windows'un seçtiği") {
                out.clear();
            }
            for (id, name) in &list.outs {
                if look::menu_row(ui, out == *id, &short(name, 36)) {
                    out = id.clone();
                }
            }
            });
            ui.separator();
            if look::menu_row(ui, key == 0, "Konuşunca gönder") {
                key = 0;
            }
            if look::menu_row(ui, key != 0, "Yalnızca tuşa basınca gönder") && key == 0 {
                key = TALK_KEYS[0].0;
            }
            ui.separator();
            if look::menu_row(ui, false, "Dene ve ayarla...") {
                self.mics = Some(Self::look_for_mics());
            }
            if (&mic, &out, key) != (&self.cfg.mic, &self.cfg.out, self.cfg.mic_key) {
                (self.cfg.mic, self.cfg.out, self.cfg.mic_key) = (mic, out, key);
                self.cfg.voice();
                self.save();
            }
        });
    }

    /// Kamera dugmesi ve yanindaki ok.
    fn cam_button(&mut self, ui: &mut egui::Ui, c: &Arc<cam::Camera>, barred: bool) {
        let broken = *cam::BROKEN.lock().unwrap_or_else(|e| e.into_inner());
        let known = self.t.cam_known.upgrade().is_some_and(|k| Arc::ptr_eq(&k, c)) && broken.is_none();
        let (i, hint) = match (c.on(), barred, broken) {
            (_, true, _) => (ikon::VIDEOCAM_OFF, "Oda sahibi kameranı kapattı".to_string()),
            (true, ..) => (ikon::VIDEOCAM, "Kamerayı kapat\nOdadakiler seni görüyor.".into()),
            (_, _, Some(e)) => (ikon::VIDEOCAM_OFF, format!("Kamerayı aç\n{e}")),
            _ => (ikon::VIDEOCAM_OFF, if known { "Kamerayı aç\nOdadakiler seni görür." } else { "Kamerayı aç\nÖnce yalnızca sen görürsün." }.into()),
        };
        let (b, pick) = look::split(ui, i, c.on(), !barred, &hint, "Kamera seç");
        if b.clicked() {
            if c.on() {
                c.set(false);
            } else if known {
                self.open_cam(c);
            } else {
                self.try_cam(c);
            }
        }
        self.cam_menu(&pick, c, barred);
    }

    fn open_cam(&self, c: &Arc<cam::Camera>) {
        // Oda sahibiysem sinir burada denetlenir; uyeyi oda sahibi denetler.
        let room = self.sh.lock().room.clone().filter(|r| r.cam().is_some_and(|k| Arc::ptr_eq(k, c)));
        match room {
            Some(r) => if !r.open_cam() { *cam::BROKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some("Aynı anda en fazla 6 kamera açılabilir. Biri kapatınca yeniden dene.") },
            None => c.set(true),
        }
    }

    fn try_cam(&mut self, c: &Arc<cam::Camera>) {
        c.set(false); // ayni kamera iki yerde birden acilamaz
        let sh = self.sh.clone();
        self.cam_try = Some((cam::Camera::preview(move || sh.repaint()), c.clone()));
        #[cfg(feature = "onizleme")]
        if let Some((p, _)) = &self.cam_try { cam::act(p, 1) }
    }

    /// Takili kameralar. None: henuz bakiliyor.
    fn cameras(&mut self) -> Option<Vec<audio::Device>> {
        if self.cam_list.1.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.cam_list.1 = Some(Instant::now());
            let to = self.cam_list.0.clone();
            std::thread::spawn(move || if let Ok(l) = cam::devices() { *to.lock().unwrap() = Some(l) });
        }
        self.cam_list.0.lock().unwrap().clone()
    }

    fn cam_menu(&mut self, at: &egui::Response, c: &Arc<cam::Camera>, barred: bool) {
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_KAMMENU").is_ok() {
            egui::Popup::open_id(&at.ctx, egui::Id::unique("kamera-menu"));
        }
        egui::Popup::menu(at).id(egui::Id::unique("kamera-menu")).gap(12.0)
            .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).inner_margin(14)).show(|ui| {
            ui.set_width(290.0);
            ui.ctx().request_repaint_after(Duration::from_millis(300));
            let list = self.cameras();
            let (mut pick, mut view) = (self.cfg.cam.clone(), self.cfg.cam_view.min(2));
            ui.label(look::strong("Kamera", 15.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            match &list {
                None => { ui.label(look::dim("Bakılıyor...")); }
                Some(l) if l.is_empty() => { ui.label(look::dim("Takılı kamera bulunamadı.")); }
                Some(l) => for (i, (id, name)) in l.iter().enumerate() {
                    let on = pick == *id || i == 0 && pick.is_empty();
                    if look::menu_row(ui, on, &short(name, 36)) {
                        pick = id.clone();
                    }
                }
            }
            ui.separator();
            ui.label(look::strong("Arkadaşlarının kamerası", 15.0));
            for (i, t) in ["Küçük", "Büyük", "Gizle (internet harcamaz)"].iter().enumerate() {
                if look::menu_row(ui, view == i as u8, t) {
                    view = i as u8;
                }
            }
            if !barred {
                ui.separator();
                if look::menu_row(ui, false, "Önce kendime göster...") {
                    self.try_cam(c);
                }
            }
            if (&pick, view) != (&self.cfg.cam, self.cfg.cam_view) {
                let other = pick != self.cfg.cam;
                let on = c.on();
                if other {
                    c.set(false); // yeni kamera once yalnizca bana gorunur
                    self.t.cam_known = Default::default();
                }
                (self.cfg.cam, self.cfg.cam_view) = (pick, view);
                self.cfg.voice();
                self.save();
                if other && on && !barred {
                    self.try_cam(c);
                }
            }
        });
    }

    /// Sifre yazarak numaradan baglanirken: dogru kisi mi?
    fn who_dialog(&mut self, ui: &mut egui::Ui) {
        let mut s = self.t.sh.lock();
        let Some(w) = s.who.as_mut().filter(|w| w.reply.is_some()) else { return };
        let name = w.name.clone().unwrap_or_else(|| "Adı görünmeyen bilgisayar".into());
        let id = w.id.to_z32();
        let friend = self.cfg.contacts.iter().find(|c| c.id == id);
        let other = self.cfg.contacts.iter().find(|c| proto::same_nick(&c.name, &name));
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("dogru-mu")).frame(look::dialog()).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            ui.vertical_centered(|ui| {
                look::avatar(ui, &name, &w.id.to_z32(), 60.0);
                ui.label(look::strong(&name, 21.0));
                ui.label(if w.room { "odasına bağlanıyorsun, doğru mu?" } else { "bilgisayarına bağlanıyorsun, doğru mu?" });
                ui.add_space(4.0);
                ui.label(match other {
                    _ if let Some(c) = friend => look::dim(format!("Arkadaş listendeki {}, aynı bilgisayar. Yazdığın şifre ona aitse devam et.", c.name)),
                    Some(c) => look::dim(format!("Dikkat: Listendeki {} değil, başka bir bilgisayar. Emin değilsen vazgeç.", c.name)).color(look::WARN()),
                    None if w.name.is_none() => look::dim("Karşı tarafın adı alınamadı, CemoDesk sürümü eski olabilir. Numaranın doğru olduğundan emin ol."),
                    None => look::dim("Yazdığın şifre henüz gönderilmedi. Beklediğin kişi değilse numarayı yanlış yazmış olabilirsin."),
                });
            });
            ui.add_space(8.0);
            let armed = w.since.elapsed() > Duration::from_millis(900);
            if !armed {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            if look::wide_ico(ui, ikon::LOGIN, "Evet, bağlan", Kind::Main, armed).clicked() { answer = Some(true) }
            if look::wide(ui, "Vazgeç", Kind::Outline, true).clicked() { answer = Some(false) }
        });
        if let Some(a) = answer && let Some(r) = w.reply.take() {
            let _ = r.send(a);
        }
    }

    /// Kamerayi acmadan once: kendini gor, kamerani sec, sonra ac.
    fn cam_dialog(&mut self, ui: &mut egui::Ui) {
        let Some((p, real)) = self.cam_try.clone() else { return };
        // Oda bu sirada kapandiysa pencere de kapanir.
        if real.over() {
            p.close();
            self.cam_try = None;
            return;
        }
        let list = self.cameras();
        ui.ctx().request_repaint_after(Duration::from_millis(300));
        let shown = p.shown();
        let id = shown.as_ref().map(|s| s.2.clone()).unwrap_or_default();
        let tex = self.face_tex(ui.ctx(), 255, shown.map(|s| (s.0, s.1)));
        let broken = *cam::BROKEN.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        let m = egui::Modal::new(egui::Id::unique("kamera")).frame(look::dialog()).show(ui.ctx(), |ui| {
            let w = (ui.ctx().content_rect().width() - 60.0).min(400.0);
            ui.set_width(w);
            look::title(ui, ikon::VIDEOCAM, "Kameranı aç", 21.0);
            look::cam_box(ui, vec2(w, (w * 9.0 / 16.0).min((ui.ctx().content_rect().height() - 250.0).max(110.0))), tex, "Önizleme", true, false, true);
            if let Some(e) = broken {
                ui.label(look::dim(e).color(look::BAD()));
            } else {
                ui.label(look::dim("Şu an yalnızca sen görüyorsun. Açınca odadaki herkes görür. Kameran kaydedilmez."));
            }
            if let Some(l) = list.as_ref().filter(|l| !l.is_empty()) {
                let used = if self.cfg.cam.is_empty() { id.clone() } else { self.cfg.cam.clone() };
                let name = l.iter().find(|d| d.0 == used).map_or("Kamera seç", |d| &d.1);
                egui::ComboBox::from_id_salt("kamera-sec").width(w - 8.0).selected_text(short(name, 46)).show_ui(ui, |ui| for (id, name) in l {
                    changed |= ui.selectable_value(&mut self.cfg.cam, id.clone(), short(name, 60)).changed();
                });
            }
            ui.add_space(4.0);
            let go = if broken.is_some() { look::wide(ui, "Yeniden dene", Kind::Main, true) } else { look::wide_ico(ui, ikon::VIDEOCAM, "Kameramı aç", Kind::Main, tex.is_some()) }.clicked();
            (go, look::wide(ui, "Vazgeç", Kind::Soft, true).clicked())
        });
        let (go, no) = m.inner;
        if changed {
            self.cfg.voice();
            self.save();
            p.set(false); // eski kameranin goruntusuyle onay verilmesin
            p.set(true);
            return;
        }
        if go && broken.is_some() {
            p.set(true);
        } else if go {
            // Gordugum kamera hangisiyse o yayinlanir.
            if self.cfg.cam != id && !id.is_empty() {
                self.cfg.cam = id;
                self.cfg.voice();
                self.save();
            }
            p.close();
            self.t.cam_known = Arc::downgrade(&real);
            self.open_cam(&real);
            #[cfg(feature = "onizleme")]
            cam::act(&real, 1);
        } else if !no && !m.should_close() {
            return;
        }
        if broken.is_none() || !go {
            p.close();
            self.cam_try = None;
            self.t.faces.remove(&255);
        }
    }

    fn face_tex(&mut self, ctx: &egui::Context, tag: u8, img: Option<(cam::Face, usize)>) -> Option<egui::TextureId> {
        let Some((img, n)) = img else { self.t.faces.remove(&tag); return None };
        let t = match self.t.faces.entry(tag) {
            std::collections::hash_map::Entry::Occupied(e) => {
                let t = e.into_mut();
                if t.1 != n {
                    (t.0.set(img, egui::TextureOptions::LINEAR), t.1 = n);
                }
                t
            }
            std::collections::hash_map::Entry::Vacant(e) => e.insert((ctx.load_texture(format!("kamera-{tag}"), img, egui::TextureOptions::LINEAR), n)),
        };
        Some(t.0.id())
    }

    /// Kamerasi acik olanlar, ben en sonda. `list`: (sayi, ad, bitler), `you`: benim sayim.
    fn cam_tiles(&mut self, ui: &mut egui::Ui, c: &Arc<cam::Camera>, v: Option<&Arc<voice::Voice>>, list: &[(u8, String, u8)], you: u8, w: f32) {
        let size = vec2(w, w * 9.0 / 16.0);
        let on: Vec<_> = list.iter().filter(|l| l.0 != you && l.2 & proto::CAM_ON != 0).collect();
        self.t.faces.retain(|t, _| *t == 255 || *t == you || on.iter().any(|l| l.0 == *t));
        for (tag, name, bits) in on {
            let s = c.face(*tag);
            let late = s.as_ref().is_some_and(|s| s.at.elapsed() > Duration::from_secs(5));
            let tex = self.face_tex(ui.ctx(), *tag, s.map(|s| (s.img, s.n)));
            look::cam_box(ui, size, tex, name, false, v.is_some_and(|v| v.talking(*tag)), bits & proto::MIC_ON != 0)
                .on_hover_text(if late { format!("{name}\nİnterneti yavaş, görüntü gecikiyor.") } else { name.clone() });
        }
        if c.on() {
            let tex = self.face_tex(ui.ctx(), you, c.mine());
            look::cam_box(ui, size, tex, "Sen", true, v.is_some_and(|v| v.live()), v.is_some_and(|v| v.mic())).on_hover_text("Odadakiler seni görüyor.\nKendini aynadaki gibi görürsün, onlar düz görür.");
        }
    }

    /// Ses surucusu yavas olabilir, pencere beklemesin.
    fn fill_mics(to: Arc<Mutex<audio::Devices>>) {
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_SESSIZ").is_ok() {
            let all = |l: [&str; 3]| l.iter().map(|n| (n.to_string(), n.to_string())).collect();
            *to.lock().unwrap() = audio::Devices { mics: all(["Kulaklık (USB Ses)", "Mikrofon Dizisi", "Web Kamerası"]), outs: all(["Kulaklık (USB Ses)", "Hoparlör", "Monitör (HDMI)"]), mics_ready: true, outs_ready: true };
            return;
        }
        std::thread::spawn(move || {
            hw::com();
            let l = audio::devices();
            *to.lock().unwrap() = l;
        });
    }

    fn mic_dialog(&mut self, ui: &mut egui::Ui) {
        let Some((list, seen, probe)) = &mut self.mics else { return };
        if seen.elapsed() > Duration::from_secs(3) {
            *seen = Instant::now(); // yeni takilan mikrofon gorunsun
            Self::fill_mics(list.clone());
        }
        ui.ctx().request_repaint_after(Duration::from_millis(if probe.is_some() { 50 } else { 1000 }));
        let list = list.lock().unwrap().clone();
        let (cfg, mut changed) = (&mut self.cfg, false);
        let m = egui::Modal::new(egui::Id::unique("mikrofon")).frame(look::dialog()).show(ui.ctx(), |ui| {
            let area = ui.ctx().content_rect().size();
            ui.set_width((area.x - 60.0).min(400.0));
            look::title(ui, ikon::HEADSET_MIC, "Ses ve mikrofon", 21.0);
            ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
            egui::ScrollArea::vertical().max_height((area.y - 170.0).max(120.0)).show(ui, |ui| {
                ui.label(look::dim("Mikrofon odalarda konuşmak için. Her odada kapalı başlar, yalnızca sen açabilirsin."));
                ui.add_space(6.0);
                ui.label(look::strong("Mikrofonun", 15.0));
                changed |= sound_choice(ui, "mikrofon-sec", &mut cfg.mic, &list.mics, list.mics_ready, "Mikrofonun susuyor, başka mikrofona geçilmez.");
                if list.mics_ready && list.mics.is_empty() {
                    ui.label(look::dim("Takılı mikrofon bulunamadı. Kulaklığını takınca burada görünür.").color(look::WARN()));
                }
                ui.horizontal(|ui| {
                    let on = probe.is_some();
                    if look::btn(ui, if on { Kind::Soft } else { Kind::Main }, ikon::MIC, if on { "Denemeyi bitir" } else { "Mikrofonu dene" }).clicked() {
                        *probe = (!on).then(voice::Probe::start);
                    }
                    let v = voice::LEVEL.load(SeqCst) as f32 / 1000.0;
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 5.0, look::FIELD());
                    if on {
                        let c = if voice::OPEN.load(SeqCst) { look::OK() } else { look::SWITCH_OFF() };
                        ui.painter().rect_filled(egui::Rect::from_min_size(r.min, vec2(r.width() * v, r.height())), 5.0, c);
                    }
                    if cfg.mic_gate > 0 && cfg.mic_key == 0 {
                        let x = r.left() + r.width() * cfg.mic_gate as f32 / 100.0;
                        ui.painter().vline(x, r.y_range().expand(4.0), Stroke::new(2.0, look::TEXT()));
                    }
                });
                if voice::BROKEN.load(SeqCst) {
                    ui.label(look::dim("Mikrofon açılamadı. Windows Ayarları > Gizlilik > Mikrofon'da \"masaüstü uygulamaları\" izninin açık olduğuna bak.").color(look::BAD()));
                } else if probe.is_some() {
                    ui.label(look::dim(if cfg.mic_key == 0 { "Konuşunca çubuk yeşil olmalı, susunca ya da tuşlara basınca gri. Ses hiçbir yere gönderilmez, odadaki mikrofonun da kapandı." } else { "Tuşuna basılı tutup konuş, çubuk yeşil olmalı. Ses hiçbir yere gönderilmez, odadaki mikrofonun da kapandı." }));
                }
                ui.add_space(8.0);
                ui.label(look::strong("Nasıl konuşayım?", 15.0));
                let mut way = u8::from(cfg.mic_key != 0);
                let pick = ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() - 8.0); // kaydirma cubuguna degmesin, diger satirlarla ayni hizada bitsin
                    look::segment(ui, &mut way, &[(ikon::MIC, "Mikrofon açık"), ("", "Tuşa basınca")])
                });
                if pick.inner {
                    cfg.mic_key = if way == 1 { TALK_KEYS[0].0 } else { 0 };
                    changed = true;
                }
                if way == 1 {
                    ui.horizontal_wrapped(|ui| for (k, t) in TALK_KEYS {
                        changed |= ui.selectable_value(&mut cfg.mic_key, k, t).changed();
                    });
                    ui.label(look::dim("Oyundayken de çalışır: tuşu basılı tuttuğun sürece duyulursun. Oyun yönetici olarak açıksa CemoDesk de yönetici olarak açık olmalı."));
                } else {
                    ui.label(look::dim("Konuşunca kendiliğinden gönderir, susunca göndermez. Evde ses varsa \"Tuşa basınca\" daha iyi."));
                    let mut own = cfg.mic_gate > 0;
                    if ui.add(look::toggle(&mut own, "Hassasiyeti kendim ayarlayayım")).on_hover_text("Kapalıyken CemoDesk konuşmayı kendisi ayırt eder.").changed() {
                        cfg.mic_gate = if own { 15 } else { 0 };
                        changed = true;
                    }
                    if own {
                        ui.spacing_mut().slider_width = ui.available_width() - 20.0;
                        let r = ui.add(egui::Slider::new(&mut cfg.mic_gate, 2..=90).show_value(false).trailing_fill(true)).on_hover_text("Sağa çektikçe daha yüksek sesle konuşman gerekir.");
                        if r.changed() {
                            voice::GATE.store(cfg.mic_gate, SeqCst);
                        }
                        changed |= r.drag_stopped() || r.changed() && !r.dragged();
                        ui.label(look::dim("\"Mikrofonu dene\"ye basıp konuş: sesin yukarıdaki çizgiyi geçince gider."));
                    }
                }
                ui.add_space(8.0);
                ui.label(look::strong("Sesini temizle", 15.0));
                let mut on = !cfg.echo_off;
                if ui.add(look::toggle(&mut on, "Yankıyı önle")).on_hover_text("Hoparlörden dinlerken arkadaşların kendi sesini geri duymaz.\nHoparlörden mikrofonuna giren oyun ve müzik sesini de azaltır.").changed() {
                    cfg.echo_off = !on;
                    changed = true;
                }
                let mut on = !cfg.noise_off;
                if ui.add(look::toggle(&mut on, "Klavye ve arka plan sesini azalt")).on_hover_text("Tuş, fan ve uğultu sesi azalır. Karşıya müzik çalacaksan kapat.").changed() {
                    cfg.noise_off = !on;
                    changed = true;
                }
                changed |= ui.add(look::toggle(&mut cfg.duck, "Ben konuşurken arkadaşlarımın sesi kısılsın")).on_hover_text("Yankı yine de duyuluyorsa aç.").changed();
                ui.label(look::dim("Kendi sesini geri duyuyorsan yankı karşıdadır: bu ayar arkadaşında açık olmalı."));
                ui.add_space(8.0);
                ui.label(look::strong("Sesi nereden duyayım?", 15.0));
                changed |= sound_choice(ui, "cikis-sec", &mut cfg.out, &list.outs, list.outs_ready, "Ses başka yerden çıkmasın diye susuyor.");
                if look::btn(ui, Kind::Soft, ikon::VOLUME_UP, "Sesi dene").on_hover_text("Seçtiğin cihazdan kısa bir melodi çalar.").clicked() {
                    audio::choose(&cfg.out);
                    audio::try_out();
                }
                if audio::TRY_FAILED.load(SeqCst) && (!list.outs_ready || cfg.out.is_empty() || list.outs.iter().any(|d| d.0 == cfg.out)) {
                    ui.label(look::dim("Ses bu cihazdan çalınamadı. Başka bir cihaz seç.").color(look::BAD()));
                }
                ui.label(look::dim("Arkadaşlarının konuşması ve izlediğin bilgisayarın sesi buradan gelir. Diğer programların değişmez."));
                ui.add_space(6.0);
                ui.label(look::strong("Arkadaşlarının konuşma sesi", 15.0));
                changed |= talk_volume(ui, cfg, 220.0);
            });
            ui.add_space(6.0);
            look::wide(ui, "Tamam", Kind::Main, true).clicked()
        });
        let close = m.inner || m.should_close();
        if self.mics.as_ref().is_some_and(|m| m.2.is_some()) {
            self.mute(); // deneme odaya gitmez, bitince de kendiliginden acilmaz
        }
        if changed {
            self.cfg.voice();
            self.save();
        }
        if close {
            self.mics = None;
        }
    }

    /// Mikrofon dugmesi: acik mi, konusuyor muyum?
    fn mic_hint(v: &voice::Voice, gag: bool) -> (&'static str, String) {
        let key = TALK_KEYS.iter().find(|k| k.0 == voice::KEY.load(SeqCst)).map(|k| k.1);
        match (v.mic(), gag) {
            (_, true) => (ikon::MIC_OFF, "Oda sahibi konuşmanı kapattı".into()),
            (false, _) => (ikon::MIC_OFF, "Mikrofonu aç\nOdadakiler sesini duyar.".into()),
            _ if voice::BROKEN.load(SeqCst) => (ikon::MIC, "Mikrofon açılamadı\n\"Ses ve mikrofon\" ayarına bak.".into()),
            (_, _) => (ikon::MIC, key.map_or("Mikrofonu kapat\nKonuşunca odadakiler duyar.".into(), |k| format!("Mikrofonu kapat\n{k} basılıyken odadakiler duyar."))),
        }
    }

    /// Oda sahibinin ekranindaki kameralar.
    fn room_cams(&mut self, ui: &mut egui::Ui, room: &room::Room) {
        let Some(c) = room.cam().cloned() else { return };
        let see = self.cfg.cam_view < 2;
        c.set_see(see);
        let n = room.cams_on();
        if n == 0 || !see && !c.on() {
            return;
        }
        look::card(ui, 0.0, |ui| {
            look::title(ui, ikon::VIDEOCAM, "Kameralar", 17.0);
            let full = ui.available_width();
            let cols = if self.cfg.cam_view == 1 { 1.0 } else { (full / 150.0).floor().clamp(1.0, 3.0) };
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let w = ((full - 8.0 * (cols - 1.0)) / cols).floor() - 1.0;
            let list = if see { room.faces() } else { vec![] };
            ui.horizontal_wrapped(|ui| self.cam_tiles(ui, &c, room.voice(), &list, 0, w));
        });
        ui.add_space(4.0);
    }

    /// Oda sahibinin konusma dugmeleri.
    fn room_voice(&mut self, ui: &mut egui::Ui, room: &room::Room) {
        let Some(v) = room.voice() else { return };
        look::card(ui, 0.0, |ui| {
            look::title(ui, ikon::HEADSET_MIC, "Konuşma", 17.0);
            let on = v.mic();
            let (text, c) = if !on { ("Mikrofonun kapalı. Konuşmak için alttaki mikrofona bas.", look::DIM()) } else if v.live() { ("Konuşuyorsun, odadakiler duyuyor.", look::OK()) } else if self.cfg.mic_key != 0 { ("Mikrofonun hazır. Konuşurken tuşunu basılı tut.", look::DIM()) } else { ("Mikrofonun açık, konuşman yeterli.", look::DIM()) };
            ui.label(look::dim(text).color(c));
            if let Some(e) = *cam::BROKEN.lock().unwrap_or_else(|e| e.into_inner()) && self.cam_try.is_none() {
                ui.label(look::dim(e).color(look::BAD()));
            }
            if on && voice::BROKEN.load(SeqCst) {
                ui.label(look::dim("Mikrofon açılamadı, yanındaki oktan başka bir mikrofon seç.").color(look::BAD()));
            }
            if !room.members().is_empty() && let Some(t) = sound_trouble() {
                ui.label(look::dim(t).color(look::WARN()));
            }
            ui.horizontal(|ui| {
                ui.label(look::dim("Arkadaşların"));
                if talk_volume(ui, &mut self.cfg, 130.0) {
                    self.cfg.voice();
                    self.save();
                }
            });
        });
    }

    /// Izleyenin cubugundaki konusma dugmeleri: mikrofonum ve konusanlar listesi.
    /// `list`: konusanlar listesi de dursun (kisi kutulari gorunmuyorken).
    fn talk_buttons(&mut self, ui: &mut egui::Ui, r: &net::RoomView, v: &Arc<voice::Voice>, list: bool, tx: &tokio::sync::mpsc::UnboundedSender<ToHost>) {
        let gag = r.voices.iter().any(|l| l.0 == r.you && l.2 & proto::MIC_GAG != 0);
        let cam = self.t.sh.lock().view.as_ref().and_then(|v| v.cam.clone());
        if let Some(c) = cam {
            self.cam_button(ui, &c, r.voices.iter().any(|l| l.0 == r.you && l.2 & proto::CAM_GAG != 0));
        }
        let (i, hint) = Self::mic_hint(v, gag);
        let (mic, pick) = look::split(ui, i, v.mic(), !gag, &hint, "Mikrofon seç");
        if mic.clicked() {
            v.set_mic(!v.mic());
            let _ = tx.send(ToHost::Mic(v.mic()));
        }
        self.mic_menu(&pick);
        if !list {
            return;
        }
        let some = r.voices.iter().any(|l| v.talking(l.0));
        let who = look::dock(ui, ikon::HEADSET_MIC, some, true, "Konuşanlar\nSesini ayarla, birini kendin için sustur.");
        egui::Popup::menu(&who).id(egui::Id::unique("konusanlar")).gap(12.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).inner_margin(14)).show(|ui| {
            ui.set_width(300.0);
            ui.label(look::strong("Sesli konuşma", 15.0));
            for (tag, name, bits) in &r.voices {
                let me = *tag == r.you;
                let (hush, on) = (v.hushed(*tag), bits & proto::MIC_ON != 0);
                ui.horizontal(|ui| {
                    let live = if me { v.live() } else { v.talking(*tag) };
                    ui.label(look::ico(if on { ikon::MIC } else { ikon::MIC_OFF }, 18.0).color(if live { look::OK() } else { look::DIM() }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !me {
                            if look::dock(ui, if hush { ikon::VOLUME_OFF } else { ikon::VOLUME_UP }, hush, true, if hush { "Yeniden duy" } else { "Kendim için sustur\nYalnızca sen duymazsın, ona söylenmez." }).clicked() {
                                v.hush(*tag, !hush);
                            }
                            if on && look::dock(ui, ikon::MIC_OFF, false, true, "Mikrofonunu kapat\nArkada ses varsa kullan. Herkes için kapanır, kimin kapattığı sohbette yazar. Kendisi yeniden açabilir.").clicked() {
                                let _ = tx.send(ToHost::Hush(*tag));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(if me { format!("{name} (sen)") } else { name.clone() }).truncate()));
                    });
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(look::dim("Arkadaşların"));
                if talk_volume(ui, &mut self.cfg, 150.0) {
                    self.cfg.voice();
                    self.save();
                }
            });
            if ui.button((look::ico(ikon::SETTINGS, 18.0), "Ses ve mikrofon ayarları")).clicked() {
                self.mics = Some(Self::look_for_mics());
            }
        });
    }

    /// El kaldirma ve tepkiler. `hand`: elim kalkik mi; None: oda sahibiyim. `both`: el icin ayri dugmeye yer var.
    fn react_buttons(ui: &mut egui::Ui, hand: Option<bool>, both: bool, send: &dyn Fn(u8)) {
        let hint = |up: bool| if up { "Elini indir" } else { "El kaldır\nSöz istediğini herkes görür, oda sahibine ses gider." };
        if both && let Some(up) = hand && look::dock(ui, ikon::FRONT_HAND, up, true, hint(up)).clicked() {
            send(u8::from(!up));
        }
        let b = look::dock(ui, ikon::ADD_REACTION, !both && hand == Some(true), true, if both || hand.is_none() { "Tepki ver\nOdadakiler kısa süre görür." } else { "El kaldır ya da tepki ver" });
        egui::Popup::menu(&b).id(egui::Id::unique("tepki")).gap(12.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(26).inner_margin(6)).show(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.horizontal(|ui| for k in 0..look::MOOD.len() {
                if look::mood(ui, k).clicked() {
                    send(k as u8 + 2);
                }
            });
            if !both && let Some(up) = hand && look::menu_do(ui, ikon::FRONT_HAND, if up { "Elini indir" } else { "El kaldır" }, up, true, hint(up)) {
                send(u8::from(!up));
                ui.close();
            }
        });
    }

    /// Odadakilerin kutulari: kamerasi ya da bas harfi, mikrofonu, kalkik eli. Basinca o kisinin secenekleri acilir.
    fn room_seats(&mut self, ui: &mut egui::Ui, r: &net::RoomView, s: &Seats, tx: &tokio::sync::mpsc::UnboundedSender<ToHost>) {
        let (cam, talk) = self.t.sh.lock().view.as_ref().map(|v| (v.cam.clone(), v.voice.clone())).unwrap_or_default();
        let see = self.cfg.cam_view < 2;
        if let Some(c) = &cam {
            c.set_see(see);
        }
        if r.voices.iter().any(|l| l.2 & proto::MIC_ON != 0) {
            ui.ctx().request_repaint_after(Duration::from_millis(150)); // konusanin cercevesi gecikmesin
        }
        // Ben en sonda. Telefonlar ve eski surumler konusma listesinde yoktur, onlar da gorunsun.
        let mut list: Vec<(Option<u8>, String, u8)> = r.voices.iter().filter(|l| l.0 != r.you).map(|l| (Some(l.0), l.1.clone(), l.2)).collect();
        list.extend(r.names.iter().filter(|n| !r.voices.iter().any(|l| l.1 == **n)).map(|n| (None, n.clone(), 0)));
        list.extend(r.voices.iter().find(|l| l.0 == r.you).map(|l| (Some(l.0), l.1.clone(), l.2)));
        let shown = |t: Option<u8>, bits: u8| if t == Some(r.you) { cam.as_ref().is_some_and(|c| c.on()) } else { see && cam.is_some() && bits & proto::CAM_ON != 0 };
        self.t.faces.retain(|t, _| *t == 255 || list.iter().any(|l| l.0 == Some(*t) && shown(l.0, l.2)));
        let (n, gap, at) = (list.len().max(1) as f32, 8.0, s.tiles);
        let (size, pad) = if s.side {
            let cols = if at.width() > 250.0 && self.cfg.cam_view != 1 { 2.0 } else { 1.0 };
            let w = ((at.width() - gap * (cols - 1.0)) / cols).floor() - 1.0;
            (vec2(w, (w * 9.0 / 16.0).max(82.0).floor()), 0.0)
        } else {
            let w = (at.height() * 16.0 / 9.0).min((at.width() - gap * (n - 1.0)) / n).max(112.0).floor();
            (vec2(w, at.height()), ((at.width() - w * n - gap * (n - 1.0)) / 2.0).max(0.0))
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
            ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
            egui::ScrollArea::new([!s.side, s.side]).id_salt("kisiler").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                let mut each = |ui: &mut egui::Ui| for (tag, name, bits) in &list {
                    let (me, on) = (*tag == Some(r.you), shown(*tag, *bits));
                    let got = cam.as_ref().filter(|_| on).and_then(|c| if me { c.mine() } else { c.face((*tag)?).map(|f| (f.img, f.n)) });
                    let tex = tag.filter(|_| on).and_then(|t| self.face_tex(ui.ctx(), t, got));
                    let v = talk.as_ref().zip(*tag);
                    let mic = v.map(|v| if me { v.0.mic() } else { bits & proto::MIC_ON != 0 });
                    let hushed = v.is_some_and(|(v, t)| !me && v.hushed(t));
                    let res = look::seat(ui, size, &look::Seat { name: if me { "Sen" } else { name }, who: name, cam: on, tex, mirror: me, talking: v.is_some_and(|(v, t)| if me { v.live() } else { v.talking(t) }), mic, hand: bits & proto::HAND != 0 });
                    if me {
                        res.on_hover_text(if on { "Odadakiler seni görüyor.\nKendini aynadaki gibi görürsün, onlar düz görür." } else { "Kameran kapalı, odadakiler adını görür." });
                        continue;
                    }
                    let Some((v, t)) = v else {
                        res.on_hover_text(format!("{name}\nTelefondan ya da eski sürümle bağlı, sesli konuşmaya katılamaz."));
                        continue;
                    };
                    egui::Popup::menu(&res).id(egui::Id::unique(("kisi", t))).gap(6.0)
                        .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).inner_margin(12)).show(|ui| {
                        ui.set_width(236.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.add(egui::Label::new(look::strong(name, 15.0)).truncate());
                        if look::menu_do(ui, if hushed { ikon::VOLUME_UP } else { ikon::VOLUME_OFF }, if hushed { "Yeniden duy" } else { "Kendim için sustur" }, false, true, "Yalnızca senin duyduğun değişir, ona söylenmez.") {
                            v.hush(t, !hushed);
                        }
                        if bits & proto::MIC_ON != 0 && look::menu_do(ui, ikon::MIC_OFF, "Mikrofonunu kapat", false, true, "Arkada ses varsa kullan. Herkes için kapanır, kimin kapattığı sohbette yazar. Kendisi yeniden açabilir.") {
                            let _ = tx.send(ToHost::Hush(t));
                        }
                    });
                    res.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if hushed { format!("{name}\nOnu kendin için susturdun.") } else { format!("{name}\nSeçenekler için bas.") });
                };
                if s.side {
                    ui.horizontal_wrapped(each);
                } else {
                    ui.horizontal(|ui| {
                        ui.add_space(pad);
                        each(ui);
                    });
                }
            });
        });
    }

    /// Ayarlar'in sag ustu: yeni surume bakma dugmesi.
    fn update_button(&mut self, ui: &mut egui::Ui) {
        use update::State;
        if !self.upd.on() {
            return;
        }
        let (busy, hint) = match self.upd.state() {
            State::Checking => (true, "Yeni sürüme bakılıyor"),
            State::Loading(..) | State::Restart => (true, "Güncelleniyor"),
            State::Ready(_) | State::Failed(..) => (false, "Yeni sürüm hazır, ana ekrandan güncelle"),
            _ => (false, "Yeni sürüm var mı?"),
        };
        if busy {
            ui.allocate_ui(vec2(38.0, 38.0), |ui| ui.centered_and_justified(|ui| ui.add(egui::Spinner::new().size(20.0).color(look::ACCENT())))).response.on_hover_text(hint);
            return;
        }
        let ready = matches!(self.upd.state(), State::Ready(_) | State::Failed(..));
        if look::round(ui, ikon::SYSTEM_UPDATE_ALT, ready, true, hint).clicked() {
            self.upd.hidden.store(false, SeqCst);
            if ready {
                self.settings = false; // kart ana ekranda
            } else {
                let (u, sh) = (self.upd.clone(), self.sh.clone());
                self.rt.spawn(async move { u.check(true, || sh.repaint()).await });
            }
        }
    }

    /// Ayarlar'in en altinda, ortada.
    fn version_row(&self, ui: &mut egui::Ui) {
        use update::State;
        let (t, c) = match self.upd.state() {
            State::Latest => (" · en güncel sürüm", look::OK()),
            State::Ready(_) | State::Failed(..) => (" · yenisi hazır", look::ICON()),
            _ => ("", look::DIM()),
        };
        ui.vertical_centered(|ui| {
            ui.label(look::dim(format!("CemoDesk {}{t}", update::VERSION)).size(12.5).color(c));
            if let State::Unknown(Some(e)) = self.upd.state() {
                ui.label(look::dim(e).size(12.5).color(look::WARN()));
            }
        });
    }

    fn settings_dialog(&mut self, ui: &mut egui::Ui) {
        if !self.settings {
            return;
        }
        let m = egui::Modal::new(egui::Id::unique("ayarlar")).frame(look::dialog()).show(ui.ctx(), |ui| {
            let area = ui.ctx().content_rect().size();
            ui.set_width((area.x - 60.0).min(370.0));
            // Baslik ve dugme ayni orta cizgide, dugme alttaki kutularla ayni sag kenarda.
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(look::ico(ikon::SETTINGS, 25.0).color(look::ICON()));
                ui.label(look::strong("Ayarlar", 21.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.update_button(ui));
            });
            ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
            egui::ScrollArea::vertical().max_height((area.y - 196.0).max(120.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(42.0);
                    ui.label(look::dim("Takma adın"));
                    if look::field(ui, &mut self.cfg.name, "Takma adın", 170.0).lost_focus() {
                        self.save_name();
                    }
                });
                Self::shown_name(ui, &self.cfg.name);
                ui.add_space(4.0);
                ui.label(look::dim("Görünüm"));
                if look::segment(ui, &mut self.cfg.theme, &[(ikon::COMPUTER, "Windows'a uy"), (ikon::LIGHT_MODE, "Açık"), (ikon::DARK_MODE, "Koyu")]) {
                    look::prefer(ui.ctx(), self.cfg.theme);
                    self.save();
                }
                ui.add_space(4.0);
                ui.label(look::dim("Sesler"));
                let c = &mut self.cfg;
                let mut changed = false;
                for (quiet, on, tone, text) in [
                    (&mut c.quiet_chat, &sys::PLING, sys::Tone::Message, "Mesaj gelince"),
                    (&mut c.quiet_link, &sys::LINK_TONE, sys::Tone::Join, "Biri bağlanınca ve ayrılınca"),
                    (&mut c.quiet_ask, &sys::ASK_TONE, sys::Tone::Knock, "Biri bağlanmak ya da izin istediğinde"),
                ] {
                    let mut ring = !*quiet;
                    if ui.add(look::toggle(&mut ring, text)).changed() {
                        (*quiet, changed) = (!ring, true);
                        on.store(ring, SeqCst);
                        if ring {
                            sys::play(tone); // acinca nasil duyuldugu belli olsun
                        }
                    }
                }
                if changed {
                    self.save();
                }
                ui.add_space(4.0);
                ui.label(look::dim("Açılış ve görünürlük"));
                if ui.add(look::toggle(&mut self.boot, "Windows açılınca başlasın")).on_hover_text("Pencere açılmaz, saatin yanındaki simgede bekler. Arkadaşların sen elle açmadan bağlanmak isteyebilir, yine sana sorulur.").changed() {
                    if !boot::set(self.boot) {
                        self.note = Some("Windows açılış ayarı değiştirilemedi.".into());
                    }
                    self.boot = boot::on();
                }
                if raise::offered() {
                    let mut on = !self.cfg.plain;
                    if ui.add(look::toggle(&mut on, "Yönetici olarak açılsın")).on_hover_text("Yönetici olarak açılmış oyun ve programlarda arkadaşın ancak böyle fareni ve klavyeni kullanabilir.\nWindows açılışta izin sorarsa \"Evet\" de. \"Hayır\" dersen CemoDesk normal açılır.\nWindows ile kendiliğinden başlarken izin sorulması gerekiyorsa normal başlar.").changed() {
                        self.cfg.plain = !on;
                        self.save();
                    }
                }
                if ui.add(look::toggle(&mut self.cfg.near, "Arkadaşlarımla çevrimiçi görünelim")).on_hover_text("İkinizde de açıksa ve birbirinizin listesindeyseniz adının yanında yeşil nokta çıkar.\nYalnızca CemoDesk'in açık olduğu görünür, IP adresin gitmez. Kapalıyken sen de onları göremezsin.").changed() {
                    self.sh.near.set(self.cfg.near);
                    self.save();
                }
                ui.add_space(4.0);
                // Ekran birine gorunurken sifre yazilmaz.
                let guest = { let s = self.sh.lock(); s.host.is_some() || s.room.is_some() };
                let mut on = self.cfg.unattended.is_some();
                if ui.add_enabled(!guest || on, look::toggle(&mut on, "Genel şifreyle onaysız bağlanılsın")).on_disabled_hover_text("Biri bağlıyken ya da oda açıkken açılamaz").changed() {
                    self.set_unattended(on.then(code::new_password));
                }
                if on && guest {
                    ui.label(look::dim("Biri ekranını görebilirken şifre gizlenir."));
                } else if on {
                    let p = self.sh.lock().unattended.clone().unwrap_or_default();
                    if let Some(n) = Self::password_box(ui, &p, &mut self.typing, code::MIN_SHARED) {
                        self.set_unattended(Some(n));
                    }
                    ui.label(look::dim("Bu şifreyi bilen herkes, sana sorulmadan ekranını görür ve bilgisayarını kullanır.").color(look::WARN()));
                }
                ui.label(look::dim("Tek bir arkadaşına ayrı şifre vermek için listede yanındaki ayar simgesine bas."));
                ui.add_space(4.0);
                if sys::elevated() {
                    ui.label(look::dim("Yönetici olarak açık: kontrol izni verdiğin kişi yönetici pencerelerini de kullanabilir."));
                    let may = !guest || self.cfg.show_prompts;
                    if ui.add_enabled(may, look::toggle(&mut self.cfg.show_prompts, "Windows izin pencerelerini de göster"))
                        .on_hover_text("Bağlantı süresince izin penceresi karanlık ekran yerine masaüstünde çıkar, görüntü donmaz.\nBu sırada Windows'un bir koruması azalır, bağlantı bitince eski hâline döner.\nSonraki bağlantıda geçerli olur.")
                        .changed() {
                        self.sh.lock().show_prompts = self.cfg.show_prompts;
                        self.save();
                    }
                } else if raise::able() {
                    let free = !Self::busy(&self.sh) && !self.updating();
                    if ui.add_enabled(free, egui::Button::new((look::ico(ikon::ADMIN_PANEL_SETTINGS, 18.0), "Yönetici olarak yeniden aç"))).on_disabled_hover_text("Bağlantı, oda ya da güncelleme sürerken yeniden açılmaz.").clicked() && raise::go("") {
                        quit(ui.ctx());
                    }
                    ui.label(look::dim("Arkadaşın oyunda ya da bir programda fareyi kullanamıyorsa buna bas."));
                } else {
                    ui.label(look::dim("Bu Windows hesabı yönetici değil: yönetici olarak açılmış programlar uzaktan kullanılamaz."));
                }
                ui.add_space(4.0);
                if ui.button((look::ico(ikon::HEADSET_MIC, 18.0), "Ses ve mikrofon")).clicked() {
                    (self.mics, self.settings) = (Some(Self::look_for_mics()), false);
                }
                if ui.button((look::ico(ikon::HISTORY, 18.0), "Bağlantı geçmişi")).clicked() {
                    (self.history, self.settings) = (true, false);
                }
            });
            ui.add_space(6.0);
            if let Some(n) = &self.note {
                ui.colored_label(look::BAD(), n);
            }
            let ok = look::wide(ui, "Tamam", Kind::Main, true).clicked();
            ui.add_space(2.0);
            self.version_row(ui);
            ok
        });
        if m.inner || m.should_close() {
            (self.settings, self.typing) = (false, None);
        }
    }

    /// Birisi bu PC'ye baglanmak istiyor / bagli.
    fn host_panels(&mut self, ui: &mut egui::Ui) {
        let mut send = None;
        let mut s = self.sh.lock();
        if let Some(h) = &s.host {
            egui::Panel::top("ev").show_separator_line(false).frame(egui::Frame::new().fill(look::BG()).inner_margin(egui::Margin { left: 14, right: 14, top: 12, bottom: 4 })).show(ui, |ui| {
                let shadow = egui::Shadow { offset: [0, 3], blur: 14, spread: 0, color: Color32::from_black_alpha(50) };
                egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(26).shadow(shadow).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let never = s.known.get(&h.id.to_z32()).is_some_and(|k| k.perm.record == Rec::Never);
                    let c = h.control.load(SeqCst);
                    let g = &self.sh.guide;
                    let mut one = |ui: &mut egui::Ui, i: u8| {
                        let flip = |b: &std::sync::atomic::AtomicBool| b.store(!b.load(SeqCst), SeqCst);
                        match i {
                            0 => if look::tile(ui, ikon::MOUSE, "Kontrol", c, true, if c { "Fare ve klavyeni kullanabiliyor. Kapatmak için bas." } else { "Fare ve klavyeni kullanamıyor. İzin vermek için bas." }) {
                                h.set_control(!c); // gorunen neyse onun tersi
                            },
                            1 => if look::tile(ui, ikon::CONTENT_PASTE, "Pano", h.share_clip.load(SeqCst), true, "Ortak pano: birinizin kopyaladığını diğeriniz yapıştırabilir.") {
                                flip(&h.share_clip);
                            },
                            2 => {
                                let on = h.sound.load(SeqCst);
                                if look::tile(ui, if on { ikon::VOLUME_UP } else { ikon::VOLUME_OFF }, "Ses", on, true, if on { "Bilgisayarından çıkan her sesi duyuyor: oyun, müzik, sesli sohbet.\nKapatmak için bas." } else { "Bilgisayarının sesi gitmiyor. Paylaşmak için bas.\nÇıkan her ses gider: oyun, müzik, sesli sohbet." }) {
                                    flip(&h.sound);
                                }
                            }
                            3 => if look::tile(ui, ikon::SCREEN_RECORD, "Kayıt", h.record.load(SeqCst), !never, if never { "Yetkiler'de bu kişi için \"İzin verme\" seçili." } else { "Kaydedebilsin\nEkranının ve paylaştığın sesin son 1 dakikasını kendi bilgisayarına video olarak kaydedebilir.\nBu izin bağlantıyla biter. Kalıcı izin arkadaşının Yetkiler'inde." }) {
                                flip(&h.record);
                            },
                            5 => if look::tile(ui, ikon::ATTACH_FILE, "Dosya", false, h.desk.able, if h.desk.able { "Dosya gönder\nDosyayı buraya sürükleyip bırakabilirsin. Arkadaşına sorulur." } else { FILE_OLD }) {
                                send = Some(h.desk.clone());
                            },
                            _ => {
                                let (on, n) = (g.on(), g.count());
                                let t = if on { format!("{n}/{} adım", guide::MAX_STEPS) } else { "Rehber".into() };
                                if look::tile(ui, ikon::MENU_BOOK, &t, on, true, "Resimli rehber\nArkadaşın \"İşaret et\" ile bir yeri her işaret ettiğinde o anki ekranın resmini kaydeder.\nSonunda resimli bir rehberin olur. Yalnızca senin bilgisayarında durur.") {
                                    if on { g.stop() } else { g.start(&h.name) }
                                }
                            }
                        }
                    };
                    let slim = ui.available_width() < 730.0;
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 50.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if look::btn(ui, Kind::Danger, ikon::CALL_END, "Bağlantıyı kes").on_hover_text("Oyunda: Ctrl + Alt + K").clicked() {
                            h.cut();
                        }
                        if !slim {
                            ui.add_space(8.0);
                            (0..6).rev().for_each(|i| one(ui, i));
                            ui.add_space(8.0);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            look::avatar(ui, &h.name, &h.id.to_z32(), 40.0);
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.add_space(5.0);
                                ui.add(egui::Label::new(look::strong(&h.name, 15.5)).truncate());
                                ui.add(egui::Label::new(look::txt(if c { "Bilgisayarını kullanabiliyor" } else { "Ekranını izliyor" }, 12.5).color(if c { look::BAD() } else { look::DIM() })).truncate());
                            });
                        });
                    });
                    if slim {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(((ui.available_width() - 6.0 * 66.0 - 20.0) / 2.0).max(0.0));
                            (0..6).for_each(|i| one(ui, i));
                        });
                    }
                });
            });
        }
        // Ayni anda iki istek varsa once kontrol sorulur; pencereler ust uste binmez.
        let asked = s.host.as_ref().and_then(|h| h.ask_control.pending().map(|t| (h, t, true)).or_else(|| h.ask.pending().map(|t| (h, t, false))));
        if let Some((h, since, control)) = asked {
            let (what, note, icon, yes) = if control {
                ("fare ve klavyeni kullanmak istiyor", "İzin verirsen bilgisayarını senin gibi kullanabilir. Üstteki Kontrol simgesinden istediğin an geri alırsın.", ikon::MOUSE, "İzin ver")
            } else {
                ("ekranını kaydetmek istiyor", "Bağlı olduğu sürece ekranının ve paylaştığın sesin son 1 dakikasını kendi bilgisayarına video olarak kaydedebilir.", ikon::SCREEN_RECORD, "Bu bağlantıda izin ver")
            };
            let id = if control { "kontrol-izni" } else { "kayit-izni" };
            egui::Modal::new(egui::Id::unique(id)).frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(22).inner_margin(24)).show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                ui.vertical_centered(|ui| {
                    look::avatar(ui, &h.name, &h.id.to_z32(), 60.0);
                    ui.label(look::strong(&h.name, 21.0));
                    ui.label(what);
                    ui.add_space(4.0);
                    ui.label(look::dim(note));
                });
                ui.add_space(8.0);
                // Pencere tam tiklarken acilirsa yanlislikla izin verilmesin.
                let armed = since.elapsed() > Duration::from_millis(900);
                ui.ctx().request_repaint_after(Duration::from_millis(if armed { 1000 } else { 100 }));
                let mut answer = None;
                if look::wide_ico(ui, icon, yes, Kind::Main, armed).clicked() { answer = Some(true) }
                if look::wide(ui, "İzin verme", Kind::Outline, true).clicked() { answer = Some(false) }
                if let Some(y) = answer {
                    if control { h.answer_control(y) } else { h.answer(y) }
                }
            });
        }
        let mut decision = None;
        if let Some(p) = s.pending.as_ref().filter(|p| p.reply.is_some()) {
            let id = p.id.to_z32();
            egui::Modal::new(egui::Id::unique("onay")).frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(22).inner_margin(24)).show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                ui.vertical_centered(|ui| {
                    look::avatar(ui, &p.name, &id, 60.0);
                    ui.label(look::strong(&p.name, 21.0));
                    ui.label("bilgisayarına bağlanmak istiyor");
                    ui.add_space(4.0);
                    let (t, bad) = Self::vouch(&self.cfg.contacts, &id, &p.name).unwrap_or(("İlk kez bağlanıyor. Takma adını kendisi yazdı, beklemiyorsan reddet.".into(), true));
                    ui.label(if bad { look::dim(t).color(look::WARN()) } else { look::dim(t) });
                });
                ui.add_space(8.0);
                // Pencere tam tiklarken acilirsa yanlislikla izin verilmesin.
                let armed = p.since.elapsed() > Duration::from_millis(900);
                if !armed {
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                let may = s.known.get(&id).is_none_or(|k| k.perm.control);
                if look::wide_ico(ui, ikon::VISIBILITY, "Sadece görsün", Kind::Main, armed).clicked() { decision = Some(Decision::ViewOnly) }
                if may && look::wide_ico(ui, ikon::MOUSE, "Görsün ve kontrol etsin", Kind::Soft, armed).clicked() { decision = Some(Decision::Control) }
                if may {
                    ui.label(look::dim(if p.asks { "Kontrol: fare ve klavyeni kullanır. \"Sadece görsün\" dersen sonradan izin isteyebilir, yine sana sorulur." } else { "Kontrol: fare ve klavyeni kullanır. Eski sürüm kullandığı için sonradan izin isteyemez." }));
                }
                if !may {
                    ui.label(look::dim("Bu kişinin fare ve klavye yetkisi kapalı."));
                }
                if look::wide(ui, "Reddet", Kind::Outline, true).clicked() { decision = Some(Decision::Reject) }
                if !s.known.contains_key(&id) {
                    ui.add_space(2.0);
                    let mut on = self.keep == Some(p.since);
                    let t = ui.add(look::toggle(&mut on, "Kabul edersem arkadaş listeme ekle"));
                    if t.changed() {
                        self.keep = on.then_some(p.since);
                    }
                    t.on_hover_text("Sonra numara yazmadan bağlanmak isteyebilir, yine sana sorulur. Ona özel şifre ve izin de verebilirsin.");
                }
            });
        }
        let mut add = None;
        if let (Some(d), Some(p)) = (decision, s.pending.as_mut()) && let Some(r) = p.reply.take() {
            let id = p.id.to_z32();
            let keep = self.keep.take() == Some(p.since);
            if r.send(d).is_ok() && d != Decision::Reject && keep && !self.cfg.contacts.iter().any(|c| c.id == id) {
                add = Some((p.name.clone(), id));
            }
        }
        drop(s);
        if let Some(d) = send {
            self.choose_files(d, ui.ctx());
        }
        if let Some((name, id)) = add {
            let used: Vec<String> = self.cfg.contacts.iter().map(|c| c.name.clone()).collect();
            self.cfg.contacts.push(Contact { name: proto::unique_name(&name, &used), id, pass: None, perm: Perm::default(), own: None, says: None, fav: false });
            self.save();
        }
    }

    /// Dosya secme penceresi; sonucu `files` alir.
    fn choose_files(&self, d: Arc<bulk::Desk>, ctx: &egui::Context) {
        if self.choosing.swap(true, SeqCst) {
            return;
        }
        let (out, on, ctx) = (self.chosen.clone(), self.choosing.clone(), ctx.clone());
        std::thread::spawn(move || {
            let v = bulk::choose();
            if !v.is_empty() {
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some((d, v));
            }
            on.store(false, SeqCst);
            ctx.request_repaint();
        });
    }

    /// Dosya alisverisi: surukle birak, gondermeden once onay, gelen istek, ilerleme ve sonuc.
    fn files(&mut self, ui: &mut egui::Ui) {
        let (host, other) = {
            let s = self.sh.lock();
            let other = self.draft.is_some() || s.pending.is_some() || s.host.as_ref().is_some_and(|h| h.ask.pending().is_some() || h.ask_control.pending().is_some());
            (s.host.as_ref().map(|h| h.desk.clone()), other)
        };
        let view = self.t.desk();
        let behind: Vec<_> = self.rest.iter().filter_map(Tab::desk).collect();
        let c = self.chosen.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(c) = c {
            self.prepare(c.0, c.1, ui.ctx());
        }
        let now = view.clone().or_else(|| host.clone()).filter(|d| d.able);
        let (over, mut dropped) = ui.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>()));
        dropped.append(&mut DROPPED.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(d) = &now {
            if !dropped.is_empty() {
                self.prepare(d.clone(), dropped, ui.ctx());
            }
            if over {
                let (r, p) = (ui.ctx().content_rect(), ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("birak"))));
                p.rect_filled(r, 0.0, look::BG().gamma_multiply(0.85));
                p.text(r.center() - vec2(0.0, 34.0), Align2::CENTER_CENTER, ikon::ATTACH_FILE, look::ico_font(46.0), look::ICON());
                p.text(r.center() + vec2(0.0, 16.0), Align2::CENTER_CENTER, format!("Bırak, {} için hazırlansın", proto::nick_of(&d.who)), FontId::proportional(20.0), look::TEXT());
            }
        }
        #[cfg(feature = "onizleme")]
        if let Some(d) = &now && let Ok(x) = std::env::var("CEMOTEX_DOSYA") {
            let p = |n: &str| std::env::temp_dir().join("cemodesk-onizleme").join(n);
            let first = ui.data_mut(|m| !std::mem::replace(m.get_temp_mut_or_default::<bool>(egui::Id::unique("dosya-demo")), true));
            if first && x == "sec" {
                self.prepare(d.clone(), ["tatil fotoğrafları.zip", "düğün albümü.pdf", "kurulum.exe"].map(p).into(), ui.ctx());
            } else if first && x == "yolla" {
                self.rt.spawn(d.clone().send(["tatil fotoğrafları.zip", "düğün albümü.pdf"].map(p).into()));
            } else if x == "al" && let Some(n) = { let s = d.st(); s.offer.as_ref().map(|o| o.no) } {
                d.answer(n, true);
            }
        }
        // Baglanti bittiyse bekleyen onay da biter.
        let live = |d: &Arc<bulk::Desk>| [&view, &host].into_iter().flatten().chain(&behind).any(|x| x.conn() == d.conn());
        self.draft.take_if(|d| !live(&d.desk));
        let low = self.files_here(ui);
        let mut asked = false; // ayni anda tek soru
        for (d, is_host) in [(&view, false), (&host, true)].into_iter().filter_map(|(d, h)| d.as_ref().map(|d| (d, h))) {
            asked = asked || self.file_offer(ui, d, other || asked);
            // Kendi ekranim birine gorunurken iki kutu ust uste binmesin.
            let up = low + if is_host && view.is_some() { 150.0 } else { 0.0 };
            self.file_state(ui, d, up);
        }
        // Arkadaki sekmeden gelen dosya ondeki ekranla ugrasirken araya girmez: haber verilir, sekmesine gecince sorulur.
        self.told.retain(|n| behind.iter().any(|d| d.conn() == n.0));
        for d in &behind {
            let new = d.st().offer.as_ref().filter(|o| o.open()).map(|o| (d.conn(), o.no));
            if let Some(n) = new.filter(|n| !self.told.contains(n)) {
                self.told.push(n);
                self.gone = Some((format!("{} sana dosya göndermek istiyor. Cevaplamak için sekmesine geç.", proto::nick_of(&d.who)), Instant::now()));
            }
        }
        let Some(Draft { desk: d, items, many }) = &self.draft else { return };
        let (mut go, mut no) = (false, false);
        let r = egui::Modal::new(egui::Id::unique("dosya-gonder")).frame(look::dialog()).show(ui.ctx(), |ui| {
            ui.set_width(360.0);
            look::title(ui, ikon::ATTACH_FILE, &format!("{} için gönder", proto::nick_of(&d.who)), 20.0);
            ui.add_space(4.0);
            let list = items.get().map_or(&[][..], |v| v);
            let good = list.iter().filter(|i| i.bad.is_none()).count();
            if items.get().is_none() {
                ui.label(look::dim("Dosyalara bakılıyor..."));
            }
            egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| for i in list {
                ui.add(egui::Label::new(look::strong(&i.name, 14.5)).truncate());
                ui.label(look::dim(i.bad.clone().unwrap_or_else(|| bulk::size_text(i.size))).size(12.5).color(if i.bad.is_none() { look::DIM() } else { look::WARN() }));
                ui.add_space(3.0);
            });
            if *many {
                ui.label(look::dim(format!("Bir seferde en fazla {} dosya gider.", bulk::MAX_AT_ONCE)).color(look::WARN()));
            }
            ui.label(look::dim("Arkadaşına sorulur, kabul ederse iner."));
            ui.add_space(6.0);
            go = look::wide_ico(ui, ikon::SEND, "Gönder", Kind::Main, good > 0).clicked();
            no = look::wide(ui, "Vazgeç", Kind::Outline, true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        ui.ctx().move_to_top(r.response.layer_id); // sohbet penceresi dugmelerin ustune binmesin
        if go && let Some(d) = self.draft.take() {
            // Yalnizca ekranda "gider" diye gosterilenler.
            let list = d.items.get().into_iter().flatten().filter(|i| i.bad.is_none()).map(|i| i.path.clone()).collect();
            self.rt.spawn(d.desk.send(list));
        } else if no {
            self.draft = None;
        }
    }

    fn prepare(&mut self, desk: Arc<bulk::Desk>, list: Vec<std::path::PathBuf>, ctx: &egui::Context) {
        let (items, many) = (Arc::new(std::sync::OnceLock::new()), list.len() > bulk::MAX_AT_ONCE);
        let (out, ctx) = (items.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = out.set(bulk::inspect(list));
            ctx.request_repaint();
        });
        self.draft = Some(Draft { desk, items, many });
    }

    /// Karsidan gelen dosya istegi. true: ekranda.
    fn file_offer(&self, ui: &mut egui::Ui, d: &Arc<bulk::Desk>, wait: bool) -> bool {
        if wait {
            return false; // once baglanti ya da izin sorusu cevaplansin
        }
        let Some((no, name, size, kind, since, seen)) = d.st().offer.as_mut().filter(|o| o.open()).map(|o| (o.no, o.name.clone(), o.size, o.kind, o.since, o.seen())) else { return false };
        let left = bulk::ASK_SECS.saturating_sub(since.elapsed().as_secs());
        let armed = seen >= bulk::ARM;
        ui.ctx().request_repaint_after(Duration::from_millis(if armed { 1000 } else { 100 }));
        let r = egui::Modal::new(egui::Id::unique(("dosya-al", d.conn(), no))).frame(look::dialog()).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            ui.vertical_centered(|ui| {
                ui.label(look::ico(ikon::ATTACH_FILE, 40.0).color(look::ICON()));
                ui.label(format!("{} sana dosya göndermek istiyor", d.who));
                ui.add_space(4.0);
                ui.add(egui::Label::new(look::strong(&name, 17.0)).wrap());
                ui.label(bulk::size_text(size));
                ui.add_space(4.0);
                ui.label(look::dim("İndirilenler > CemoDesk klasörüne iner, kendiliğinden açılmaz. Beklemiyorsan alma."));
                if kind == bulk::Kind::Odd {
                    ui.label(look::dim("Bu dosya türünü tanımıyorum. Ne olduğunu arkadaşına sor.").color(look::WARN()));
                }
            });
            ui.add_space(8.0);
            // Pencere tam tiklarken acilirsa yanlislikla kabul edilmesin.
            if look::wide_ico(ui, ikon::SAVE, "Al", Kind::Main, armed).clicked() { d.answer(no, true) }
            if look::wide(ui, &format!("Alma ({left})"), Kind::Outline, true).clicked() { d.answer(no, false) }
        });
        ui.ctx().move_to_top(r.response.layer_id); // sohbet penceresi dugmelerin ustune binmesin
        true
    }

    /// Sol altta: inen dosyalar. Uyarisi olan, kullanici kapatana kadar durur; baglanti bitse de gorunur.
    /// Donen sayi, ustune konacak kartin ne kadar yukari cikacagi.
    fn files_here(&self, ui: &mut egui::Ui) -> f32 {
        let list: Vec<bulk::Told> = {
            let mut v = self.sh.files.lock().unwrap_or_else(|e| e.into_inner());
            v.retain(|t| t.warn.is_some() || t.at.elapsed() < Duration::from_secs(30));
            v.iter().rev().take(3).cloned().collect()
        };
        if list.is_empty() {
            return 0.0;
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let r = egui::Area::new(egui::Id::unique("dosya-indi")).order(egui::Order::Foreground).pivot(Align2::LEFT_BOTTOM).fixed_pos(ui.ctx().content_rect().left_bottom() + vec2(14.0, -14.0)).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(18).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(270.0);
                for t in &list {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if look::round(ui, ikon::CLOSE, false, true, "Kapat").clicked() {
                                self.sh.files.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.at != t.at);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(look::txt(&t.text, 14.0).color(look::OK())).truncate()));
                        });
                    });
                    if let Some(w) = &t.warn {
                        ui.horizontal_top(|ui| {
                            ui.label(look::ico(ikon::WARNING, 18.0).color(look::WARN()));
                            ui.add(egui::Label::new(look::dim(w).color(look::WARN())).wrap());
                        });
                    }
                }
                if let Some(f) = list.iter().find_map(|t| t.folder.as_ref()) && look::btn(ui, Kind::Soft, ikon::FOLDER_OPEN, "Klasörü aç").clicked() {
                    guide::open(f);
                }
            });
        });
        r.response.rect.height() + 8.0
    }

    /// Sol altta: giden ve gelen dosya, son sonuc.
    fn file_state(&self, ui: &mut egui::Ui, d: &Arc<bulk::Desk>, up: f32) {
        let (inn, out, told, more) = {
            let mut s = d.st();
            s.told.take_if(|t| t.at.elapsed() > Duration::from_secs(8));
            (s.inn.clone(), s.out.clone(), s.told.clone(), s.wait)
        };
        if inn.is_none() && out.is_none() && told.is_none() {
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        egui::Area::new(egui::Id::unique(("dosya-durum", d.conn()))).order(egui::Order::Foreground).pivot(Align2::LEFT_BOTTOM).fixed_pos(ui.ctx().content_rect().left_bottom() + vec2(14.0, -14.0 - up)).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(18).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(270.0);
                for (j, down) in [(inn, true), (out, false)].into_iter().filter_map(|(j, d)| j.map(|j| (j, d))) {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if look::round(ui, ikon::CLOSE, false, !j.sealed(), "Durdur").clicked() {
                                j.cancel();
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(look::strong(&j.name, 14.0)).truncate()));
                        });
                    });
                    if j.going.load(SeqCst) {
                        ui.add(egui::ProgressBar::new(j.part()).desired_height(6.0).corner_radius(3).fill(look::ACCENT()));
                        let t = if j.sealed() { if down { "Denetleniyor..." } else { "Arkadaşında denetleniyor..." }.into() } else { format!("{} · %{:.0}, {}", if down { "İniyor" } else { "Gidiyor" }, j.part() * 100.0, bulk::size_text(j.size)) };
                        ui.label(look::dim(t).size(12.5));
                    } else {
                        ui.label(look::dim(if down { "Başlıyor..." } else { "Arkadaşının kabul etmesi bekleniyor" }).size(12.5));
                    }
                }
                if more > 0 {
                    ui.label(look::dim(format!("Sırada {more} dosya daha var")).size(12.5));
                }
                if let Some(t) = told {
                    ui.add(egui::Label::new(look::txt(&t.text, 14.0).color(if t.good { look::OK() } else { look::WARN() })).wrap());
                }
            });
        });
    }

    /// Biri bana bagliyken sohbet. Ayni anda baska birini izliyorsam sola gecer.
    fn hosting_chat(&mut self, ui: &mut egui::Ui) {
        let Some((conn, talk, say)) = self.sh.lock().host.as_ref().map(|h| (h.conn.stable_id(), h.talk.lock().unwrap_or_else(|e| e.into_inner()).clone(), h.say.clone())) else { return };
        self.host_chat.fresh(conn);
        let (area, left) = (ui.ctx().content_rect(), self.t.sh.lock().view.is_some());
        let at = if left { area.left_bottom() } else { area.right_bottom() };
        if let Some(t) = self.host_chat.show(ui.ctx(), "ev-sohbet", at, left, false, &talk, "Yazılanlar bağlantı bitince silinir.") {
            let _ = say.send((true, t));
        }
    }

    /// Kim, ne zaman, hangi izinle baglandi.
    fn history_dialog(&mut self, ui: &mut egui::Ui) {
        if !self.history {
            return;
        }
        let Some(log) = self.sh.log.get() else { return };
        let m = egui::Modal::new(egui::Id::unique("gecmis")).frame(look::dialog()).show(ui.ctx(), |ui| {
            ui.set_width(430.0);
            look::title(ui, ikon::HISTORY, "Bağlantı geçmişi", 21.0);
            ui.label(look::dim("Kim bağlandı, odaya kim girdi, hangi izni aldı. Yalnızca bu bilgisayarda durur, son 1000 kayıt tutulur. Sohbet yazılmaz."));
            ui.add_space(4.0);
            let lines = log.lines();
            egui::ScrollArea::vertical().max_height(330.0).auto_shrink([false, true]).show(ui, |ui| {
                if lines.is_empty() {
                    ui.label("Henüz bağlantı yok.");
                }
                for l in &lines {
                    ui.horizontal(|ui| {
                        look::avatar(ui, &l.who, &l.id, 30.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.horizontal(|ui| {
                                ui.label(look::strong(&l.who, 14.5));
                                ui.label(look::dim(&l.at).size(12.5));
                            });
                            ui.label(look::txt(&l.what, 13.5));
                        });
                    });
                    ui.add_space(5.0);
                }
            });
            ui.add_space(8.0);
            if !lines.is_empty() && look::wide_ico(ui, ikon::CONTENT_COPY, "Metin olarak kopyala", Kind::Soft, true).on_hover_text("Saklamak ya da birine göndermek için bir yere yapıştırabilirsin.").clicked() {
                ui.ctx().copy_text(log.text());
            }
            if !lines.is_empty() && look::wide(ui, "Geçmişi temizle", Kind::Soft, true).clicked() && let Err(e) = log.clear() {
                self.note = Some(format!("Geçmiş silinemedi: {e}"));
            }
            look::wide(ui, "Kapat", Kind::Main, true).clicked()
        });
        if m.inner || m.should_close() {
            self.history = false;
        }
    }

    /// Uyenin "ben de gostereyim" dugmesi.
    fn share_button(&mut self, ui: &mut egui::Ui, v: &net::RoomView) {
        let (icon, label, fill) = match (&v.present, v.wish) {
            (Some(_), _) => (ikon::STOP_SCREEN_SHARE, "Göstermeyi bitir", Kind::Danger),
            (_, Some(_)) => (ikon::SCHEDULE, "İzin bekleniyor, vazgeç", Kind::Soft),
            _ => (ikon::SCREEN_SHARE, "Ekranımı göster", Kind::Main),
        };
        let idle = v.present.is_none() && v.wish.is_none();
        if !(if idle { look::dock(ui, icon, false, true, "Ekranımı göster\nOda sahibi izin verirse odadakiler senin ekranını görür.") } else { look::btn(ui, fill, icon, label) }).clicked() {
            return;
        }
        if let Some(p) = &v.present {
            p.room.close();
        } else if let Some(w) = v.wish {
            if let Some(s) = self.t.sh.lock().view.as_mut() && let Some(r) = s.room.as_mut() {
                if r.wish.take_if(|x| x.n == w.n).is_some() {
                    let _ = s.tx.send(ToHost::Ask { n: w.n, on: false });
                } else if let Some(p) = r.present.as_ref().filter(|p| p.n == w.n) {
                    p.room.close(); // tam tiklarken izin geldi
                }
            }
        } else {
            self.picker = Some(Picker::new(PickFor::Share, ui.ctx()));
        }
    }

    /// Kendi ekranini gosterirken izleme alaninin yerine gecer.
    fn presenting(&mut self, ui: &mut egui::Ui, area: Rect, p: &room::Present) {
        let off = p.room.hidden();
        // Acik sohbet kutusu yaziyi ortmesin.
        let area = if self.t.chat.open && area.width() > 700.0 && (self.full || self.cfg.room_wide) { area.with_max_x(area.right() - 310.0) } else { area };
        let r = Rect::from_center_size(area.center(), vec2(area.width().min(460.0), 210.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| ui.vertical_centered(|ui| {
            ui.label(look::ico(if off { ikon::VISIBILITY_OFF } else { ikon::SCREEN_SHARE }, 46.0).color(if off { look::WARN() } else { look::OK() }));
            ui.label(look::strong(if off { "Ekranın karartıldı" } else { "Ekranını odaya gösteriyorsun" }, 20.0));
            ui.label(look::dim(match window::title(p.room.source()) {
                _ if off => "Kimse ekranını görmüyor.".into(),
                Some(t) => format!("Yalnızca \"{}\" penceresi görünüyor.", short(&t, 34)),
                None => "Bu pencere onlara görünmez. Diğer pencerelerin ve bildirimlerin görünür.".to_string(),
            }));
            if !self.veiled && !cfg!(feature = "onizleme") {
                ui.label(look::dim("Dikkat: CemoDesk penceresi yayında görünebilir, küçültmen iyi olur.").color(look::WARN()));
            }
            ui.add_space(8.0);
            let (i, t, c) = if off { (ikon::VISIBILITY, "Yeniden göster", Kind::Main) } else { (ikon::VISIBILITY_OFF, "Ekranı karart, beklesinler", Kind::Soft) };
            if look::wide_ico(ui, i, t, c, true).clicked() {
                p.room.toggle_hide();
            }
            ui.label(look::dim("Oyunda: Ctrl+Alt+G karartır, Ctrl+Alt+K bitirir."));
        }));
        ui.ctx().request_repaint_after(Duration::from_millis(300));
    }

    /// Butun sekmeler, soldan saga.
    fn tabs(&self) -> impl Iterator<Item = &Tab> {
        let (a, b) = self.rest.split_at(self.at.min(self.rest.len()));
        a.iter().chain([&self.t]).chain(b)
    }

    /// Ondeki sekmeden ayrilirken: basili tus, ses ve isaret orada kalmasin. Baglanti acik kalir.
    fn leave(&mut self) {
        // Gormedigim sekmede mikrofonum ve kameram acik kalmasin.
        let (mut on, mut cams) = (self.t.mute(), vec![]);
        if let Some(v) = self.t.sh.lock().view.as_mut() {
            cams.extend(v.cam.clone());
            // Ekranimi gosterme istegim de duser: izin ben yokken gelirse ekranim acilmaz.
            if let Some(w) = v.room.as_mut().and_then(|r| r.wish.take()) {
                let _ = v.tx.send(ToHost::Ask { n: w.n, on: false });
            }
        }
        if let Some(r) = self.sh.lock().room.as_ref().filter(|_| self.t.own) {
            cams.extend(r.cam().cloned());
            if let Some(v) = r.voice().filter(|v| v.mic()) {
                v.set_mic(false);
                on = true;
            }
        }
        for c in cams {
            on |= c.on();
            c.set(false);
            c.set_see(false); // arkadayken baskalarinin kamerasi da gonderilmesin
        }
        if on {
            self.gone = Some(("Sekme değiştirdin, mikrofonun ve kameran kapandı. Dönünce yeniden açabilirsin.".into(), Instant::now()));
        }
        let tx = self.t.sh.lock().view.as_ref().map(|v| v.tx.clone());
        if let Some(tx) = tx {
            self.release(&tx);
            if std::mem::take(&mut self.t.sound_sent) {
                let _ = tx.send(ToHost::Sound(false));
            }
            if self.t.pointing {
                let _ = tx.send(ToHost::Point { kind: point::CLEAR, x: 0, y: 0 });
            }
        }
        KEYS_ON.store(false, SeqCst);
        self.grab = None;
        *KEY_TX.lock().unwrap_or_else(|e| e.into_inner()) = None;
        (self.t.pointing, self.t.drawing) = (false, false);
        self.t.sh.marks.lock().unwrap().clear();
        self.t.sh.hear.store(false, SeqCst);
        self.t.sh.set_front(false);
        *self.t.sh.used.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // Yarim kalan secim baska baglantiya uygulanmasin.
        self.picker.take_if(|p| p.why == PickFor::Share);
        self.cam_try = None;
    }

    /// Yeni one gelen.
    fn arrive(&mut self, ctx: &egui::Context) {
        *self.t.sh.frame.lock().unwrap() = None;
        self.t.stale = None;
        self.turned = ctx.cumulative_pass_nr();
        self.front_id();
        self.t.sh.set_front(true);
        *self.facing.lock().unwrap_or_else(|e| e.into_inner()) = self.t.sh.clone();
        self.t.rest(false);
        self.mind_reel(); // izin vermeyenin goruntusu tek kare bile kaydima girmesin
        if let Some(v) = &self.t.sh.lock().view {
            self.t.stale = Some(Instant::now());
            let _ = v.tx.send(ToHost::Refresh); // ekran hic degismemis olsa da taze goruntu gelsin
        }
        egui::Popup::close_all(ctx);
        // Yazi kutusu secili kalirsa tuslar oteki sohbete giderdi.
        ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
        ctx.request_repaint();
    }

    /// Kendi kaydim su an dursun mu?
    fn mind_reel(&mut self) -> bool {
        // Arkadaki sekmeden yalnizca odanin konusmasi duyulur; goruntusu de sesi de gelmeyen kaydimi durdurmaz.
        let silent = self.tabs().any(|t| t.sh.lock().view.as_ref().is_some_and(|v| !v.record && (v.room.is_some() || t.sh.front())));
        let room = self.sh.lock().room.clone();
        if silent || room.is_some_and(|r| r.presenter().is_some()) {
            self.foreign = Some(Instant::now());
        }
        // Son goruntusu ekrandan ve sesi hoparlorden silinene kadar biraz daha beklenir.
        let wait = self.foreign.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        self.sh.rec.pause(wait);
        wait
    }

    fn front_id(&self) {
        FRONT.store(if self.t.own { 0 } else { self.t.uid }, SeqCst);
    }

    fn go(&mut self, i: usize, ctx: &egui::Context) {
        if i == self.at || i > self.rest.len() {
            return;
        }
        self.leave();
        let new = self.rest.remove(if i > self.at { i - 1 } else { i });
        let old = std::mem::replace(&mut self.t, new);
        self.rest.insert(if i < self.at { self.at - 1 } else { self.at }, old);
        self.at = i;
        self.arrive(ctx);
    }

    /// Bos sekme: ana ekran. Zaten varsa o one gelir.
    fn plus(&mut self, ctx: &egui::Context) {
        let blank = self.tabs().position(|t| !t.live() && !t.own);
        if let Some(i) = blank {
            return self.go(i, ctx);
        }
        if self.rest.len() + 1 >= MAX_TABS {
            self.gone = Some((format!("Aynı anda en fazla {MAX_TABS} sekme açılabilir. Birini kapat."), Instant::now()));
            return;
        }
        self.leave();
        let old = std::mem::replace(&mut self.t, Tab::new(self.sh.tab()));
        self.rest.insert(self.at, old);
        self.at = self.rest.len();
        self.arrive(ctx);
    }

    /// Sekmeyi baglantisiyla birlikte kapatir.
    fn shut(&mut self, i: usize, ctx: &egui::Context) {
        let end = |t: &Tab| {
            t.sh.over.store(true, SeqCst);
            let mut s = t.sh.lock();
            if let Some(v) = &s.view {
                v.conn.close(0u8.into(), b"kesildi");
            } else if let Some(h) = s.connecting.take() {
                h.abort();
            }
        };
        if i != self.at {
            let j = if i > self.at { i - 1 } else { i };
            if j < self.rest.len() {
                end(&self.rest.remove(j));
                self.at -= (i < self.at) as usize;
            }
            return;
        }
        self.leave();
        end(&self.t);
        // Once sagdaki, yoksa soldaki one gelir.
        self.t = if self.rest.is_empty() { Tab::new(self.sh.tab()) } else {
            self.at = self.at.min(self.rest.len() - 1);
            self.rest.remove(self.at)
        };
        self.arrive(ctx);
    }

    fn act(&mut self, a: Act, ctx: &egui::Context) {
        match a { Act::Go(i) => self.go(i, ctx), Act::Shut(i) => self.shut(i, ctx), Act::Plus => self.plus(ctx) }
    }

    /// Arkadakilerin goruntusu durur; mikrofonum ve kameram ayni anda tek yere gider. Pencere kucukken de calisir.
    fn settle(&mut self) {
        self.rest.iter_mut().for_each(|t| t.rest(true));
        self.t.rest(false);
        let own = { let s = self.sh.lock(); s.room.as_ref().map(|r| (r.voice().cloned(), r.cam().cloned())) };
        let part = |t: &Tab| t.sh.lock().view.as_ref().map(|v| (v.voice.clone(), v.cam.clone()));
        let (mut mic, mut cam) = (false, false);
        // Ondeki kazanir, sonra kendi odam.
        let all = [(part(&self.t), Some(&self.t)), (own, None)].into_iter().chain(self.rest.iter().map(|t| (part(t), Some(t))));
        for ((v, c), t) in all.filter_map(|(p, t)| Some((p?, t))) {
            if let Some(v) = v.filter(|v| v.mic()) && std::mem::replace(&mut mic, true) {
                match t { Some(t) => _ = t.mute(), None => v.set_mic(false) }
            }
            if let Some(c) = c.filter(|c| c.on()) && std::mem::replace(&mut cam, true) {
                c.set(false);
            }
        }
    }

    /// Arkada biten baglantinin sekmesi kapanir, nedeni kisa bir sure yazar. En fazla bir bos sekme kalir.
    fn tidy(&mut self, ctx: &egui::Context) {
        let id = SHUT_TAB.swap(0, SeqCst);
        let hit = self.tabs().position(|t| t.uid == id && !t.own);
        if let Some(i) = hit {
            self.shut(i, ctx);
        }
        // Kendi odamin tek bir sekmesi vardir ve oda acikken kapanmaz.
        if self.sh.lock().room.is_none() {
            self.rest.iter_mut().chain([&mut self.t]).for_each(|t| t.own = false);
        } else if !self.tabs().any(|t| t.own) {
            if !self.t.live() {
                self.t.own = true;
            } else if let Some(t) = self.rest.iter_mut().find(|t| !t.live()) {
                t.own = true;
            } else {
                let mut t = Tab::new(self.sh.tab());
                t.sh.behind.store(true, SeqCst);
                t.own = true;
                self.rest.push(t);
            }
        }
        self.front_id();
        if !self.t.live() {
            self.t.title.clear();
        }
        let mut i = 0;
        while i < self.rest.len() {
            let t = &mut self.rest[i];
            if t.live() || t.own {
                i += 1;
                continue;
            }
            let (name, msg) = (std::mem::take(&mut t.title), t.sh.lock().view_msg.take());
            if let Some(m) = msg.filter(|_| !name.is_empty()) {
                self.gone = Some((format!("{name}: {m}"), Instant::now()));
            }
            // Yarim birakilmis numara ya da sifre beklesin.
            if name.is_empty() && !(t.code.trim().is_empty() && t.pass.is_empty()) {
                i += 1;
                continue;
            }
            self.rest.remove(i);
            self.at -= (i < self.at) as usize;
        }
    }

    fn gone_note(&mut self, ui: &mut egui::Ui) {
        self.gone.take_if(|g| g.1.elapsed() > Duration::from_secs(7));
        let Some((t, _)) = &self.gone else { return };
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let area = ui.ctx().content_rect();
        egui::Area::new(egui::Id::unique("sekme-bitti")).order(egui::Order::Tooltip).pivot(Align2::CENTER_TOP).interactable(false).fixed_pos(pos2(area.center().x, area.top() + 54.0)).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(look::WARN_BOX()).corner_radius(14).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.set_max_width((area.width() - 60.0).min(560.0));
                ui.label(look::txt(t, 14.0).color(look::WARN()));
            });
        });
    }

    /// Sekmeler, en az bir baglanti varken pencerenin en ustunde durur.
    fn tab_strip(&self, ui: &mut egui::Ui) -> Option<Act> {
        if self.rest.is_empty() && self.t.sh.lock().view.is_none() && !self.t.own {
            return None;
        }
        egui::Panel::top("sekmeler").show_separator_line(false).frame(egui::Frame::new().fill(look::BG()).inner_margin(egui::Margin::symmetric(10, 6))).show(ui, |ui| {
            let w = ui.available_width();
            self.tab_row(ui, w, false)
        }).inner
    }

    fn tab_row(&self, ui: &mut egui::Ui, width: f32, snug: bool) -> Option<Act> {
        let mut act = None;
        // Baska ekrandayken odama girmek, gostermek ya da kaydetmek isteyenler sekmede sayiyla gorunur.
        let asks = self.sh.lock().room.as_ref().map(|r| r.waiting().len() + r.asking().len() + r.rec_asking().len());
        let n = self.rest.len() + 1;
        // Ana ekrandayken gereksiz: yeni sekme zaten bu.
        let more = self.t.live() || self.t.own;
        // "+" her zaman sigar; sekmeler yer azaldikca daralir, ad kisalir, en sonunda yana kayar.
        let room = width - if more { 46.0 } else { 0.0 };
        let w = (room / n as f32 - 6.0).clamp(72.0, if snug { 170.0 } else { 210.0 });
        let (now, just) = (self.at, ui.ctx().cumulative_pass_nr().saturating_sub(self.turned) <= 2);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.style_mut().always_scroll_the_only_direction = true;
            egui::ScrollArea::horizontal().id_salt("sekme-sira").max_width(room).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| ui.horizontal(|ui| for (i, t) in self.tabs().enumerate() {
                let mut f = t.face();
                let name = match t.sh.lock().view.as_ref() {
                    Some(v) if v.room.is_some() => format!("{} odası", proto::nick_of(&v.name)),
                    Some(v) => proto::nick_of(&v.name).to_string(),
                    None if !f.busy && f.icon != Some(ikon::WARNING) => if t.own { "Odan".into() } else { "Yeni bağlantı".into() },
                    None if t.title.is_empty() => "Bağlanıyor".into(),
                    None => proto::nick_of(&t.title).to_string(),
                };
                f.name = &name;
                if let Some(n) = asks.filter(|n| *n > 0 && t.own) {
                    (f.unread, f.hint) = (n, "Odanda cevabını bekleyen var".into());
                }
                if i == self.at {
                    f.unread = 0;
                }
                f.hint = if f.hint.is_empty() { name.clone() } else { format!("{name}\n{}", f.hint) };
                let r = ui.push_id(t.uid, |ui| look::tab(ui, i == now, w, &f));
                if i == now && just {
                    ui.scroll_to_rect(r.response.rect, None);
                }
                match r.inner {
                    (_, true) => act = Some(Act::Shut(i)),
                    (true, _) if i != now => act = Some(Act::Go(i)),
                    _ => {}
                }
            }));
            if more && look::plus(ui, width - (w + 6.0) * n as f32 >= 150.0, true, "Başka bir arkadaşına da bağlan. Açık bağlantıların kopmaz.") {
                act = Some(Act::Plus);
            }
        });
        act
    }

    /// Klavyedeki kisayol bu bilgisayarda kalsa da karsida calisan dugmeler.
    fn far_menu(&mut self, ui: &mut egui::Ui, tx: &tokio::sync::mpsc::UnboundedSender<ToHost>) {
        let hint = "Eylemler\nKarşıda pencere değiştir, masaüstünü göster, Görev Yöneticisi'ni aç.";
        let at = if ui.ctx().content_rect().width() > 820.0 { look::btn(ui, Kind::Soft, ikon::KEYBOARD, "Eylemler").on_hover_text(hint) } else { look::dock(ui, ikon::KEYBOARD, false, true, hint) };
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_TUSLAR").is_ok() {
            egui::Popup::open_id(ui.ctx(), egui::Id::unique("karsi-tuslar"));
        }
        egui::Popup::menu(&at).id(egui::Id::unique("karsi-tuslar")).gap(12.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).inner_margin(14)).show(|ui| {
            ui.set_width(270.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(look::strong("Eylemler", 15.0));
            ui.label(look::dim("Karşı bilgisayarda çalışır."));
            ui.add_space(4.0);
            for (icon, name, hint, keys) in FAR {
                if look::menu_do(ui, icon, name, false, true, hint) {
                    strokes(keys).into_iter().for_each(|m| _ = tx.send(m));
                    ui.close();
                }
            }
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.separator();
            ui.add(look::toggle(&mut self.far_keys, "Alt+Tab karşıda çalışsın")).on_hover_text("Açıkken klavyendeki Alt+Tab ve Windows tuşu karşı bilgisayara gider. Kendi pencerelerine dönmek için kapat ya da görev çubuğuna tıkla.");
            let (icon, text, c) = match keys::last() {
                _ if !self.far_keys => (ikon::KEYBOARD, "Alt+Tab şu an senin bilgisayarında çalışır.", look::DIM()),
                keys::FAR => (ikon::CHECK, "Son Alt+Tab karşıya gitti.", look::OK()),
                keys::HERE => (ikon::WARNING, "Son Alt+Tab bu bilgisayarda kaldı. Onun yerine Alt + Page Up'a bas.", look::WARN()),
                _ => (ikon::KEYBOARD, "Alt+Tab çalışmazsa Alt + Page Up'a bas, aynı işi görür.", look::DIM()),
            };
            ui.horizontal_top(|ui| {
                ui.label(look::ico(icon, 17.0).color(c));
                ui.add(egui::Label::new(look::txt(text, 13.0).color(c)).wrap());
            });
        });
    }

    /// Cubugun solu: kime bagliyim, durum tek satirda.
    fn who(&self, ui: &mut egui::Ui, name: &str, conn: &iroh::endpoint::Connection, load: proto::Cost, room: Option<&net::RoomView>, control: bool) {
        let (color, label, why) = health(net::link_info(conn), load, self.t.sh.dec_ms.load(SeqCst));
        let (waiting, wants) = self.t.sh.lock().view.as_ref().map_or((false, false), |v| (v.asked == net::Asked::Waiting, v.want == net::Asked::Waiting));
        let speed = self.t.stats.3.split(',').next().unwrap_or_default();
        #[cfg(feature = "onizleme")]
        let speed = if std::env::var("CEMOTEX_SOHBETSIZ").is_ok() { "Bağlantı iyi" } else { speed };
        let (line, tint) = match room {
            _ if wants => ("Kontrol izni bekleniyor...".into(), look::WARN()),
            _ if waiting => ("Kayıt izni bekleniyor...".into(), look::WARN()),
            Some(r) if r.hidden && r.left == 0 => ("Süre doldu".into(), look::WARN()),
            _ if self.t.pointing => ("Tıkla: halka, sürükle: ok".into(), look::OK()),
            _ if color != look::OK() => (label.to_string(), color),
            Some(r) => (r.by.as_ref().map_or(format!("{} kişi, {} dk kaldı", r.names.len(), r.left), |b| format!("{b} gösteriyor")), look::DIM()),
            _ if !control => (format!("{speed} · izliyorsun"), look::DIM()),
            _ => (speed.to_string(), look::DIM()),
        };
        let r = ui.allocate_ui_with_layout(vec2(168.0, 38.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_size(vec2(168.0, 38.0));
            ui.spacing_mut().item_spacing = vec2(5.0, 0.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.add(egui::Label::new(look::strong(if room.is_some() { format!("{name} odası") } else { name.to_string() }, 14.5)).truncate());
            });
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                let (r, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, color);
                ui.add(egui::Label::new(look::txt(line, 12.0).color(tint)).truncate());
            });
        }).response;
        let names = room.map_or(String::new(), |r| format!("\n\nOdadakiler:\n{}", r.names.join("\n")));
        r.on_hover_text(format!("{label}\n{why}\n{}{names}", self.t.stats.3));
    }

    /// Duydugum sesin duzeyi: yalnizca bu bilgisayarda, karsidakinin sesi degismez.
    fn volume(&mut self, ui: &mut egui::Ui, w: f32) {
        let mut v = 100 - self.cfg.softer.min(100);
        ui.spacing_mut().slider_width = w;
        let r = ui.add(egui::Slider::new(&mut v, 0..=100).show_value(false).trailing_fill(true)).on_hover_text(format!("Ses düzeyi: %{v}\nYalnızca senin duyduğun değişir."));
        if r.changed() {
            self.cfg.softer = 100 - v;
            audio::VOLUME.store(v, SeqCst);
        }
        // Surukleme boyunca diske yazilmaz.
        if r.drag_stopped() || r.changed() && !r.dragged() {
            self.save();
        }
    }

    /// Tuslar ve fare artik karsiya gitmez; karsida basili kalan birakilir.
    /// Once kanca biter, sonra birakilir: arada gelen bir tus karsida basili kalamaz.
    fn release(&mut self, tx: &tokio::sync::mpsc::UnboundedSender<ToHost>) {
        self.grab = None;
        self.t.held.clear();
        if KEYS_ON.swap(false, SeqCst) {
            let _ = tx.send(ToHost::ReleaseAll);
        }
        keys::forget();
        DOWN.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn viewer(&mut self, ui: &mut egui::Ui) {
        let Some((name, conn, tx, control, monitors, cursor, clip, blocked, load, may_hear, clip_on)) = self.t.sh.lock().view.as_ref()
            .map(|v| (v.name.clone(), v.conn.clone(), v.tx.clone(), v.control, v.monitors, v.cursor, v.clip.clone(), v.blocked, v.load, v.sound, v.clip_on)) else { return };
        let (may_record, caps) = self.t.sh.lock().view.as_ref().map_or((false, 0), |v| (v.record, v.caps));
        let desk = self.t.sh.lock().view.as_ref().and_then(|v| v.desk.clone());
        let (room, talk) = self.t.sh.lock().view.as_ref().map(|v| (v.room.clone(), v.talk.clone())).unwrap_or_default();
        if self.t.last_conn != conn.stable_id() {
            self.t.last_conn = conn.stable_id();
            self.t.sound_sent = false;
            (self.t.pointing, self.t.drawing) = (false, false);
            self.t.sh.marks.lock().unwrap().clear();
            self.t.tex = None; // onceki oturumun goruntusu gorunmesin
            self.t.chat.fresh(conn.stable_id());
            self.t.bar = Bar::new();
            if self.t.monitor != 0 {
                let _ = tx.send(ToHost::Monitor(self.t.monitor));
            }
            self.t.quality_sent = 0;
        }
        if std::mem::take(&mut self.t.eased) {
            self.t.quality_sent = u8::MAX;
        }
        let (may_control, control) = (control, control && !self.t.watch);
        // Yalnizca izleyen, secim yapmadiysa en iyi goruntuyu alir.
        let q = if self.t.quality == 0 && !control { net::WATCH } else { self.t.quality };
        if room.is_none() && q != self.t.quality_sent {
            self.t.quality_sent = q;
            let _ = tx.send(ToHost::Quality(q));
        }
        let hear = may_hear && self.t.sound.unwrap_or(net::link_info(&conn).is_some_and(|l| l.0));
        if hear != self.t.sound_sent {
            self.t.sound_sent = hear;
            self.t.sh.hear.store(hear, SeqCst);
            let _ = tx.send(ToHost::Sound(hear));
        }
        if self.t.stats.0.elapsed() > Duration::from_secs(1) {
            let (f, b) = (self.t.sh.frames.load(SeqCst), self.t.sh.bytes.load(SeqCst));
            let t = self.t.stats.0.elapsed().as_secs_f32();
            let link = net::link_info(&conn).map(|(d, ms)| {
                let lag = Lag::of(load, ms as u32, self.t.sh.dec_ms.load(SeqCst)).map_or(String::new(), |l| format!(", gecikme ~{} ms", l.total()));
                format!("ping {ms} ms{lag}{}", if d { "" } else { ", aktarmalı" })
            }).unwrap_or_default();
            let txt = format!("{:.0} kare/sn, {:.1} Mbit/sn, {link}", (f - self.t.stats.1.min(f)) as f32 / t, (b - self.t.stats.2.min(b)) as f32 * 8.0 / t / 1e6);
            self.t.stats = (Instant::now(), f, b, txt);
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        let area = ui.available_rect_before_wrap();
        let mouse = ui.input(|i| i.pointer.latest_pos());
        let open = self.t.bar.open(Instant::now(), area, mouse, !self.t.held.is_empty(), egui::Popup::is_any_open(ui.ctx()) && self.t.bar.rect.is_some());
        if open {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if self.t.bar.near.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        let wide = (area.width() - 24.0).clamp(200.0, 980.0);
        let float = |id: &str, y: f32| float_at(id, area.center().x, y);
        // Odada pencere goruntusu: kisiler, sohbet ve cubuk ekranin yaninda durur. Tam ekranda yalnizca goruntu kalir.
        let seats = room.as_ref().filter(|_| !self.full && !self.cfg.room_wide).map(|r| Seats::of(area, r.names.len() + 1, self.t.chat.open, self.cfg.cam_view == 1));
        let show = open || self.cfg.pin_bar || self.t.tex.is_none() || seats.is_some();
        let unread = self.t.chat.unread(&talk);
        // Tam ekranda sekmeler de cubukla birlikte gelir.
        let mut act = None;
        let tabs = (show && self.full).then(|| float("sekmeler-ust", area.top() + 8.0).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(look::CARD().gamma_multiply(0.95)).stroke(Stroke::new(1.0, look::LINE())).corner_radius(22).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
                act = self.tab_row(ui, wide.min(760.0), true);
            });
        }).response.rect);
        let at = if seats.is_some() {
            float_at("arac-alt", area.center().x, area.bottom() - 8.0).pivot(Align2::CENTER_BOTTOM)
        } else {
            float("arac", tabs.map_or(area.top() + 10.0, |r| r.bottom() + 6.0))
        };
        self.t.bar.rect = show.then(|| at.show(ui.ctx(), |ui| {
            let shadow = egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: Color32::from_black_alpha(70) };
            egui::Frame::new().fill(look::CARD().gamma_multiply(0.95)).stroke(Stroke::new(1.0, look::LINE())).corner_radius(26).shadow(shadow).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let narrow = area.width() < 620.0;
                // Odada dugme cok: dar pencerede yazi ve ender kullanilanlar menuye girer.
                let tight = narrow || room.is_some() && area.width() < 800.0;
                if !tight {
                    self.who(ui, &name, &conn, load, room.as_ref(), control);
                }
                if monitors > 1 && let Some(i) = look::mini(ui, self.t.monitor, monitors) {
                    self.t.monitor = i;
                    let _ = tx.send(ToHost::Monitor(i));
                }
                if !tight || monitors > 1 {
                    look::gap(ui);
                }
                let talk = self.t.sh.lock().view.as_ref().and_then(|v| v.voice.clone());
                if let (Some(r), Some(v)) = (&room, talk) {
                    self.talk_buttons(ui, r, &v, seats.is_none(), &tx);
                }
                if let Some(v) = &room {
                    self.share_button(ui, v);
                    if caps & proto::CAP_REACT != 0 {
                        let up = v.voices.iter().any(|l| l.0 == v.you && l.2 & proto::HAND != 0);
                        Self::react_buttons(ui, Some(up), !narrow, &|k| { let _ = tx.send(ToHost::React(k)); });
                    }
                    if seats.is_some() {
                        let b = look::dock(ui, ikon::CHAT, self.t.chat.open, true, if self.t.chat.open { "Sohbeti kapat" } else { "Sohbet" });
                        look::badge(ui, b.rect, unread);
                        if b.clicked() {
                            self.t.chat.open = !self.t.chat.open;
                        }
                    }
                }
                if room.is_none() && !may_control && caps & proto::CAP_ASK != 0 {
                    let wait = self.t.sh.lock().view.as_ref().is_some_and(|v| v.want == net::Asked::Waiting);
                    let hint = if wait { "Arkadaşının izin vermesi bekleniyor" } else { "Kontrol iste\nFare ve klavyeni onun bilgisayarında kullanmak için izin ister." };
                    let clicked = if area.width() > 820.0 && !wait { look::btn(ui, Kind::Soft, ikon::MOUSE, "Kontrol iste").on_hover_text(hint).clicked() } else { look::dock(ui, ikon::MOUSE, false, !wait, hint).clicked() };
                    if clicked && let Some(v) = self.t.sh.lock().view.as_mut().filter(|v| !v.control) {
                        v.want = net::Asked::Waiting;
                        let _ = v.tx.send(ToHost::AskControl);
                        self.t.watch = false;
                    }
                }
                if may_control {
                    let hint = if self.t.watch { "Kontrole dön\nFare ve klavyen yeniden karşıda çalışır." } else { "Sadece izle\nYayın gibi: görüntü en iyi kalitede gelir, fare ve klavyen karşıya gitmez." };
                    if look::dock(ui, ikon::VISIBILITY, self.t.watch, true, hint).clicked() {
                        self.t.watch = !self.t.watch;
                        self.release(&tx);
                    }
                }
                let hint = match (may_hear, hear) {
                    (false, _) if room.is_some() => "Oda sahibi sesini paylaşmıyor.",
                    (false, _) => "Arkadaşın ses izni vermemiş. Kendi CemoDesk'inde Ses simgesini açabilir.",
                    (_, true) => "Sesi kapat",
                    _ => "Sesi aç",
                };
                let small = narrow && room.is_some();
                if !small && look::dock(ui, if hear { ikon::VOLUME_UP } else { ikon::VOLUME_OFF }, hear, may_hear, hint).clicked() {
                    self.t.sound = Some(!hear);
                }
                if control {
                    self.far_menu(ui, &tx);
                }
                let may_rec = room.as_ref().is_none_or(|r| r.present.is_none() && caps & proto::CAP_ASK != 0);
                if may_rec {
                    self.record_button(ui, may_record);
                }
                let may_point = room.as_ref().is_none_or(|r| r.present.is_none());
                let mut point = false;
                if may_point && self.t.pointing {
                    point = look::dock(ui, ikon::DRAW, true, true, "İşaretlemeyi bitir").clicked();
                }
                let people = (if self.cfg.room_wide { "Kişileri göster" } else { "Yalnızca ekranı göster" }, if self.cfg.room_wide { "Odadakiler ve çubuk ekranın yanında durur." } else { "Odadakiler gizlenir, ekran büyür. Çubuk, fareyi tepeye götürünce gelir." });
                let (mut flip, mut wider) = (false, false);
                if room.is_some() && !self.full && !small {
                    wider = look::dock(ui, ikon::GROUP, seats.is_some(), true, &format!("{}\n{}", people.0, people.1)).clicked();
                }
                if !small {
                    flip = look::dock(ui, if self.full { ikon::FULLSCREEN_EXIT } else { ikon::FULLSCREEN }, false, true, if self.full { "Tam ekrandan çık" } else { "Tam ekran" }).clicked();
                }
                let more = look::more(ui, false, "Diğerleri");
                #[cfg(feature = "onizleme")]
                if std::env::var("CEMOTEX_MENU").is_ok() {
                    egui::Popup::open_id(ui.ctx(), egui::Id::unique("diger-ayarlar"));
                }
                egui::Popup::menu(&more).id(egui::Id::unique("diger-ayarlar")).gap(12.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .frame(egui::Frame::new().fill(look::CARD()).stroke(Stroke::new(1.0, look::LINE())).corner_radius(16).shadow(shadow).inner_margin(14)).show(|ui| {
                    ui.set_width(262.0);
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::thin();
                    // Kucuk pencerede alttaki satirlar da erisilebilir kalsin.
                    let tall = (area.height() - if seats.is_some() { 120.0 } else { 90.0 }).max(140.0);
                    egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if let Some(d) = &desk && look::menu_do(ui, ikon::ATTACH_FILE, "Dosya gönder", false, d.able, if d.able { "Dosyayı görüntünün üstüne sürükleyip bırakabilirsin. Arkadaşına sorulur." } else { FILE_OLD }) {
                        self.choose_files(d.clone(), ui.ctx());
                        ui.close();
                    }
                    if may_point && look::menu_do(ui, ikon::DRAW, if self.t.pointing { "İşaretlemeyi bitir" } else { "Ekranda işaret et" }, self.t.pointing, true, "Tıkla, halka çiz. Sürükle, ok çiz. Sağ tık siler.\nArkadaşın ekranında görür, hiçbir yere basılmaz.") {
                        point = true;
                        ui.close();
                    }
                    if may_rec {
                        self.record_row(ui, may_record);
                    }
                    if small {
                        if look::menu_do(ui, if hear { ikon::VOLUME_UP } else { ikon::VOLUME_OFF }, if hear { "Bilgisayar sesini kapat" } else { "Bilgisayar sesini aç" }, hear, may_hear, hint) {
                            self.t.sound = Some(!hear);
                        }
                        flip |= look::menu_do(ui, if self.full { ikon::FULLSCREEN_EXIT } else { ikon::FULLSCREEN }, if self.full { "Tam ekrandan çık" } else { "Tam ekran" }, false, true, "");
                        wider |= !self.full && look::menu_do(ui, ikon::GROUP, people.0, false, true, people.1);
                    }
                    if look::menu_do(ui, ikon::HEADSET_MIC, "Ses ve mikrofon", false, true, "Sesin hangi cihazdan geleceğini seç.") {
                        self.mics = Some(Self::look_for_mics());
                        ui.close();
                    }
                    ui.separator();
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if room.is_none() {
                        ui.label(look::strong("Görüntü", 15.0));
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let names = [if control { "Otomatik" } else { "Yayın (en iyi)" }, "Net (1080p)", "Akıcı (720p)", "En akıcı (540p)"];
                        for (i, t) in names.iter().enumerate() {
                            if look::menu_row(ui, self.t.quality == i as u8, t) {
                                self.t.quality = i as u8;
                            }
                        }
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        ui.label(look::ico(ikon::VOLUME_UP, 18.0).color(look::ICON()));
                        ui.label("Ses düzeyi");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.volume(ui, 120.0));
                    });
                    if room.is_some() {
                        ui.horizontal(|ui| {
                            ui.label(look::ico(ikon::HEADSET_MIC, 18.0).color(look::ICON()));
                            ui.label("Arkadaşların");
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if talk_volume(ui, &mut self.cfg, 120.0) {
                                self.cfg.voice();
                                self.save();
                            });
                        });
                    }
                    if seats.is_none() && ui.add(look::toggle(&mut self.cfg.pin_bar, "Bu çubuk hep açık kalsın")).changed() {
                        self.save();
                    }
                    #[cfg(feature = "onizleme")]
                    if std::env::var("CEMOTEX_SOHBETSIZ").is_ok() {
                        return;
                    }
                    ui.separator();
                    ui.label(look::dim(&self.t.stats.3));
                    });
                });
                if flip {
                    self.full = !self.full;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.full));
                }
                if wider {
                    self.cfg.room_wide = !self.cfg.room_wide;
                    self.t.bar = Bar::new(); // gizlenirken cubugun nereye gittigi gorunsun
                    self.save();
                }
                if point {
                    (self.t.pointing, self.t.drawing) = (!self.t.pointing, false);
                    if !self.t.pointing {
                        let _ = tx.send(ToHost::Point { kind: point::CLEAR, x: 0, y: 0 });
                        self.t.sh.marks.lock().unwrap().put(MY_MARK, "", point::CLEAR, 0, 0);
                    }
                }
                ui.add_space(4.0);
                if look::hang_up(ui, if room.is_some() { "Odadan çık" } else { "Bağlantıyı kes" }).clicked() {
                    // Baska sekme aciksa oraya gecilir.
                    if self.rest.iter().any(Tab::live) { SHUT_TAB.store(self.t.uid, SeqCst) } else { conn.close(0u8.into(), b"kesildi") }
                }
            }));
        }).response.rect.union(tabs.unwrap_or(Rect::NOTHING)));
        if let Some(a) = act {
            return self.act(a, ui.ctx());
        }
        let whole = area;
        let area = seats.as_ref().map_or(area, |s| s.pic);
        let float = |id: &str, y: f32| float_at(id, area.center().x, y);
        let warn = match blocked {
            2 => Some("Karşıda Windows izin penceresi ya da kilit ekranı açık. Arkadaşın onaylayınca görüntü devam eder."),
            1 if control => Some("Öndeki pencere yönetici olarak açık, fare ve klavyen orada çalışmaz. Arkadaşın CemoDesk'te \"Yönetici olarak yeniden aç\"a bassın."),
            3 if control => Some("Önde CemoDesk'in kendi penceresi var. Güvenlik için ona uzaktan basılamaz, başka bir pencereye tıkla."),
            _ if self.t.sh.lock().view.as_ref().is_some_and(|v| matches!(v.asked, net::Asked::Refused(t) if t.elapsed() < Duration::from_secs(5))) => Some("Kayıt izni verilmedi."),
            _ if self.t.sh.lock().view.as_ref().is_some_and(|v| matches!(v.want, net::Asked::Refused(t) if t.elapsed() < Duration::from_secs(5))) => Some("Fare ve klavye izni verilmedi."),
            _ if desk.as_ref().is_some_and(|d| d.pic.0.load(SeqCst) == bulk::PIC_GOING) => Some("Kopyaladığın resim karşıya gidiyor..."),
            _ if desk.as_ref().is_some_and(|d| d.pic.0.load(SeqCst) == bulk::PIC_THERE && d.pic.1.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < Duration::from_secs(3))) => Some("Resim hazır, karşıda yapıştırabilirsin."),
            _ if (hear || room.as_ref().is_some_and(|r| r.voices.len() > 1)) && sound_trouble().is_some() => sound_trouble(),
            _ => room.as_ref().and_then(|r| r.told).filter(|t| t.1.elapsed() < Duration::from_secs(5)).map(|t| t.0),
        };
        // Uyari cubuk gizliyken de gorunur.
        // Menu acikken altinda kalan satirlari ortmesin: menu kapaninca yine gorunur.
        if let Some(t) = warn.filter(|_| !egui::Popup::is_any_open(ui.ctx())) {
            float("uyari", self.t.bar.rect.filter(|_| seats.is_none()).map_or(area.top() + 14.0, |r| r.bottom() + 6.0)).interactable(false).show(ui.ctx(), |ui| {
                egui::Frame::new().fill(look::WARN_BOX()).corner_radius(14).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
                    ui.set_max_width(wide - 24.0);
                    ui.label(look::txt(t, 14.0).color(look::WARN()));
                });
            });
        }

        #[cfg(feature = "onizleme")]
        if room.is_none() && std::env::var("CEMOTEX_SOHBETSIZ").is_err() && self.t.chat.new.is_none_or(|n| n.0 < 2) && self.t.chat.draft.is_empty() {
            self.t.chat.draft = " ".into();
            let _ = tx.send(ToHost::Chat("selam, ses ayarına bakıyorum".into()));
            let _ = tx.send(ToHost::Chat("şimdi oldu mu? 🎧👍".into()));
        }
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_KAYIT").is_ok() && !may_record && self.t.sh.lock().view.as_mut().is_some_and(|v| v.asked == net::Asked::No && { v.asked = net::Asked::Waiting; true }) {
            let _ = tx.send(ToHost::AskRecord);
        }
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_ISARET").is_ok() {
            self.t.pointing = true;
            let mut m = self.t.sh.marks.lock().unwrap();
            if m.idle() {
                for (who, name, kind, x, y) in [(MY_MARK, "", 1, 20000, 26000), (MY_MARK, "", 2, 26000, 22000), (MY_MARK, "", 3, 33000, 30000), (1, "Mert (pc)", 1, 48000, 20000), (1, "Mert (pc)", 3, 48000, 20000)] {
                    m.put(who, name, kind, x, y);
                }
            }
        }
        #[cfg(feature = "onizleme")]
        if let (Some(r), Ok(el)) = (room.as_ref().filter(|_| caps & proto::CAP_REACT != 0), std::env::var("CEMOTEX_EL")) {
            static NEXT: Mutex<Option<(Instant, u8)>> = Mutex::new(None);
            let mut n = NEXT.lock().unwrap();
            if !r.voices.is_empty() && n.is_none_or(|n| n.0.elapsed() > Duration::from_millis(if n.1 == 1 { 300 } else { 4300 })) {
                let k = n.map_or(0, |n| n.1);
                let _ = tx.send(ToHost::React(if k == 0 && el == "1" { 1 } else { 2 + (k + el.len() as u8) % 4 }));
                *n = Some((Instant::now(), k.wrapping_add(1)));
                self.t.chat.open |= std::env::var("CEMOTEX_ACIK").is_ok();
            }
        }
        // Kameralar sagda, baska yere suruklenebilir.
        let (cam, mic) = self.t.sh.lock().view.as_ref().map(|v| (v.cam.clone(), v.voice.clone())).unwrap_or_default();
        if let (Some(r), Some(s)) = (&room, &seats) {
            ui.painter().rect_filled(whole, 0.0, look::BG());
            self.room_seats(ui, r, s, &tx);
        } else if let (Some(r), Some(c)) = (&room, cam) {
            let see = self.cfg.cam_view < 2;
            c.set_see(see);
            let list = if see { r.voices.clone() } else { vec![] };
            let n = list.iter().filter(|l| l.0 != r.you && l.2 & proto::CAM_ON != 0).count() + c.on() as usize;
            if n > 0 {
                // Hepsi sohbet kutusunun ustunde kalacak kadar kuculur.
                let w = if self.cfg.cam_view == 1 { 300.0 } else { 176.0f32 }.min(area.width() * 0.4).min((area.height() - 150.0).max(80.0) / n as f32 * 16.0 / 9.0 - 8.0).max(96.0);
                egui::Area::new(egui::Id::unique("kameralar")).order(egui::Order::Middle).pivot(Align2::RIGHT_TOP).default_pos(area.right_top() + vec2(-12.0, 70.0))
                    .movable(true).constrain_to(area).show(ui.ctx(), |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    self.cam_tiles(ui, &c, mic.as_ref(), &list, r.you, w);
                });
            }
        }
        let empty = if room.is_some() { "Yazılanlar oda kapanınca silinir." } else { "Yazılanlar bağlantı bitince silinir." };
        // Acik bir pencerenin onune gecmesin.
        let said = match seats.as_ref().and_then(|s| s.chat) {
            Some(at) => self.t.chat.dock(ui, at, &talk, empty),
            None if self.cam_try.is_none() && self.mics.is_none() => self.t.chat.show(ui.ctx(), &format!("sohbet{}", self.t.uid), area.right_bottom(), false, seats.is_some(), &talk, empty),
            None => None,
        };
        if let Some(r) = &room {
            look::moods(ui.ctx(), area, false, &r.moods);
        }
        if let Some(t) = said {
            let _ = tx.send(ToHost::Chat(t));
        }

        // Oda sahibi ekranini gizledi: yoldaki son kareler de gosterilmez.
        let mine = room.as_ref().and_then(|r| r.present.clone());
        if let Some(p) = &mine {
            self.t.tex = None;
            self.t.sh.frame.lock().unwrap().take();
            ui.painter().rect_filled(area, 0.0, look::BG());
            self.release(&tx);
            self.presenting(ui, area, p);
            return;
        }
        let hidden = room.as_ref().is_some_and(|r| r.hidden);
        if hidden {
            self.t.tex = None;
            self.t.sh.frame.lock().unwrap().take();
        } else if let Some(f) = self.t.sh.frame.lock().unwrap().take_if(|f| room.is_none() || Some(f.mon) == self.t.era) {
            // Odada kare numarasi yayinin neslidir; nesli tutmayan kare bekletilir, haberi birazdan gelir.
            self.t.shown = if room.is_some() { self.t.monitor } else { f.mon };
            let img = look::scene(f.img);
            match &mut self.t.tex {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.t.tex = Some(ui.ctx().load_texture("ekran", img, egui::TextureOptions::LINEAR)),
            }
            self.t.stale = None;
        }
        // Kisiler gorunurken bosluklar pencerenin renginde kalir, siyah serit olmaz.
        let calm = seats.is_some();
        if !calm || self.t.tex.is_none() {
            ui.painter().rect_filled(area, if calm { 14.0 } else { 0.0 }, Color32::BLACK);
        }
        if self.t.tex.is_none() {
            self.release(&tx); // goruntu yokken korlemesine tiklanmasin, basili tus kalmasin
        }
        let Some(tex) = &self.t.tex else {
            ui.painter().text(area.center(), Align2::CENTER_CENTER, if hidden && room.as_ref().is_some_and(|r| r.left == 0) { "Odanın süresi doldu. Oda sahibinin uzatması bekleniyor...".into() } else if hidden { format!("{} ekranını kararttı, birazdan döner", room.as_ref().and_then(|r| r.by.clone()).unwrap_or(name)) } else { "Görüntü bekleniyor...".into() }, FontId::proportional(18.0), Color32::GRAY);
            return;
        };
        let size = tex.resolution_vec2();
        let k = (area.width() / size.x).min(area.height() / size.y);
        let r = Rect::from_center_size(area.center(), size * k);
        ui.allocate_rect(r, Sense::click_and_drag());
        ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if self.t.bar.rect.is_none() {
            // Cubugun yerini hatirlatan ince cizgi.
            let c = pos2(area.center().x, area.top() + 2.5);
            ui.painter().rect_filled(Rect::from_center_size(c, vec2(64.0, 3.0)), 2.0, Color32::from_white_alpha(90));
        }

        let focused = ui.input(|i| i.focused);
        let modal = self.sh.lock().pending.is_some() || self.edit.is_some() || self.mics.is_some() || self.cam_try.is_some() || self.draft.is_some() || desk.iter().cloned().chain(self.sh.lock().host.as_ref().map(|h| h.desk.clone())).any(|d| d.st().offer.as_ref().is_some_and(|o| o.open()));
        // Ekran degisirken eski goruntuye tiklamak yeni ekrana gitmesin.
        let same = self.t.shown == self.t.monitor;
        if same {
            self.t.apart = None;
        } else if self.t.apart.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
            self.t.monitor = self.t.shown; // secilen ekran cikarilmis: karsi taraf baskasini gosteriyor
        } else {
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(150));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, "Ekran değiştiriliyor...", FontId::proportional(18.0), Color32::WHITE);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if same && self.t.stale.is_some_and(|t| t.elapsed() > Duration::from_millis(400)) {
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(150));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, "Görüntü yenileniyor...", FontId::proportional(18.0), Color32::WHITE);
        } else if self.t.stale.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        // Sekmeyi degistiren tiklama ve eski goruntuye yapilan, one gelen bilgisayara gitmesin.
        let settled = self.t.stale.is_none() && self.turned != ui.ctx().cumulative_pass_nr();
        // Sohbete yazarken tuslar ve tiklamalar karsiya gitmez; goruntuye tiklayinca kontrol geri gelir.
        let on = control && !self.t.watch && focused && !modal && same && settled && !self.t.pointing && !ui.ctx().text_edit_focused();
        // Once nereye gidecegi, sonra izin: aradaki tus eski baglantiya gitmesin.
        *KEY_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some((tx.clone(), clip, clip_on));
        KEYS_ON.fetch_or(on, SeqCst);
        if !on {
            self.release(&tx);
        } else {
            *self.t.sh.used.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            if keys::missed() {
                self.gone = Some(("Alt+Tab bu bilgisayarda kaldı. Karşıda pencere değiştirmek için Alt + Page Up'a bas ya da üstteki Eylemler'i aç.".into(), Instant::now()));
            }
            if !self.far_keys {
                // Yakalanmis tus basiliyken kapatildi: birakilisi gelmeyecek.
                if self.grab.is_some() {
                    self.release(&tx);
                    KEYS_ON.store(true, SeqCst); // normal tuslar kesintisiz gitsin
                }
            } else if self.grab.is_none() {
                self.grab = keys::Grab::new();
                if self.grab.is_none() {
                    self.far_keys = false;
                    self.gone = Some(("Alt+Tab ve Windows tuşu şu an karşıya gönderilemiyor. Onun yerine Alt + Page Up'a bas ya da üstteki Eylemler'i aç.".into(), Instant::now()));
                }
            }
        }

        let norm = |p: egui::Pos2| ToHost::MouseMove {
            x: (((p.x - r.left()) / r.width()).clamp(0.0, 1.0) * 65535.0) as u16,
            y: (((p.y - r.top()) / r.height()).clamp(0.0, 1.0) * 65535.0) as u16,
        };
        // Cubuga, sohbete ya da acik listeye yapilan tiklama karsiya gitmesin.
        let over = |p: egui::Pos2| self.t.bar.rect.is_some_and(|b| b.contains(p)) || egui::Popup::is_any_open(ui.ctx()) || floats_over(ui.ctx(), p);
        let bar = mouse.is_some_and(over);
        let hover = mouse.is_some_and(|p| r.contains(p)) && !bar;
        if self.t.pointing && focused && !modal && same && settled {
            point_input(ui, r, hover, over, &mut self.t.drawing, |kind, x, y| {
                let _ = tx.send(ToHost::Point { kind, x, y });
                self.t.sh.marks.lock().unwrap().put(MY_MARK, "", kind, x, y);
            });
        }
        if on {
            let events = ui.input(|i| i.events.clone());
            let mut moved = None;
            for e in events {
                match e {
                    Event::PointerMoved(p) if hover || !self.t.held.is_empty() => moved = Some(p),
                    Event::PointerButton { pos, button, pressed, .. } => {
                        let was = self.t.held.contains(&button);
                        if (pressed && r.contains(pos) && !over(pos)) || (!pressed && was) {
                            moved = None;
                            let _ = tx.send(norm(pos));
                            let _ = tx.send(ToHost::Button { button: button as u8, down: pressed });
                            self.t.held.retain(|b| *b != button);
                            if pressed {
                                self.t.held.push(button);
                            }
                        }
                    }
                    Event::MouseWheel { unit, delta, .. } if hover => {
                        let f = if unit == egui::MouseWheelUnit::Point { 2.4 } else { 120.0 };
                        let c = |v: f32| (v * f).clamp(-2400.0, 2400.0) as i16;
                        let _ = tx.send(ToHost::Wheel { dx: -c(delta.x), dy: c(delta.y) });
                    }
                    _ => {}
                }
            }
            if let Some(p) = moved {
                let _ = tx.send(norm(p));
            }
        }
        if same && self.t.sh.marks.lock().unwrap().paint(&ui.painter().with_clip_rect(r), r, MY_MARK) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        // Kontrol bizdeyken kendi imlecimiz yeterli; degilse karsinin imlecini ciz.
        if let Some((x, y)) = cursor.filter(|_| !(on && hover)) {
            draw_cursor(ui.painter(), r, (x, y));
        }
    }
}

/// Kendi cizdiklerimin numarasi (rengi icin).
const MY_MARK: u64 = 5;

/// Ogretme modu: fare yalnizca isaret olarak gider (bkz. point.rs).
fn point_input(ui: &egui::Ui, r: Rect, hover: bool, over: impl Fn(egui::Pos2) -> bool, drawing: &mut bool, mut send: impl FnMut(u8, u16, u16)) {
    if hover || *drawing {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let mut go = |kind, p: egui::Pos2| {
        let f = |v: f32| (v.clamp(0.0, 1.0) * 65535.0) as u16;
        send(kind, f((p.x - r.left()) / r.width()), f((p.y - r.top()) / r.height()));
    };
    let mut moved = None;
    for e in ui.input(|i| i.events.clone()) {
        match e {
            Event::PointerMoved(p) if hover || *drawing => moved = Some(p),
            Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } if (pressed && r.contains(pos) && !over(pos)) || (!pressed && *drawing) => {
                moved = None;
                *drawing = pressed;
                go(if pressed { point::DOWN } else { point::UP }, pos);
            }
            Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, .. } if r.contains(pos) && !over(pos) => go(point::CLEAR, pos),
            _ => {}
        }
    }
    if let Some(p) = moved {
        go(if *drawing { point::DRAG } else { point::MOVE }, p);
    }
}

/// Uzun pencere adlari kutuyu tasirmasin.
fn short(s: &str, max: usize) -> String {
    // Yazi tipinde olmayan simgeler kutu gibi cikar.
    let t: String = s.chars().filter(|c| c.is_alphanumeric() || c.is_ascii() && !c.is_control() || "–—…·•’‘“”«»™©®°".contains(*c)).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= max { t } else { format!("{}…", t.chars().take(max - 1).collect::<String>().trim_end()) }
}

/// Goruntunun ustunde duran bir kutu (sohbet, cubuk) bu noktada mi?
fn floats_over(ctx: &egui::Context, p: egui::Pos2) -> bool {
    ctx.layer_id_at(p).is_some_and(|l| l.order != egui::Order::Background)
}

fn draw_cursor(paint: &egui::Painter, r: Rect, (x, y): (u16, u16)) {
    let p = r.min + vec2(x as f32 / 65535.0 * r.width(), y as f32 / 65535.0 * r.height());
    let pts = vec![p, p + vec2(0.0, 16.0), p + vec2(4.5, 12.0), p + vec2(11.0, 11.5)];
    paint.add(egui::Shape::convex_polygon(pts, Color32::WHITE, Stroke::new(1.5, Color32::BLACK)));
}

/// "Neden yavas?" sorusunun kisa cevabi. link: (dogrudan mi, ms), load: (ekran karti mi, ms).
fn health(link: Option<(bool, u128)>, load: proto::Cost, dec: u32) -> (Color32, &'static str, String) {
    #[cfg(feature = "onizleme")]
    if std::env::var("CEMOTEX_SOHBETSIZ").is_ok() {
        return (look::OK(), "Bağlantı iyi", String::new()); // gorunmeyen pencere yavas cizer, olcum gercek degil
    }
    let (direct, ms) = link.unwrap_or((true, 0));
    let lag = Lag::of(load, ms as u32, dec);
    let (c, label, why) = if !direct {
        (look::BAD(), "Yavaş yol", "İki bilgisayar doğrudan buluşamadı, görüntü ücretsiz ortak sunucudan geçiyor. Birinizin başka bir internete geçmesi düzeltebilir.".into())
    } else if load.enc > 40 {
        (look::WARN(), "Karşı bilgisayar yoğun", "\"Akıcı (720p)\" seç ya da orada açık programları azalt.".into())
    } else if dec > 25 {
        (look::WARN(), "Senin bilgisayarın yoğun", "\"Akıcı (720p)\" seç ya da açık programlarını azalt.".into())
    } else if ms > 150 {
        (look::WARN(), "Gecikme yüksek", "İkinizden birinin interneti yoğun ya da Wi-Fi zayıf olabilir.".into())
    } else if lag.as_ref().is_some_and(|l| l.wait > 80) {
        (look::WARN(), "İnternet doluyor", "Görüntü yolda sıra bekliyor. Kalite kendiliğinden düşer, istersen \"Akıcı (720p)\" seç.".into())
    } else {
        (look::OK(), "Bağlantı iyi", format!("Doğrudan bağlısınız. Görüntüyü karşının {} hazırlıyor. Ekranda bir şey değişmiyorsa kare sayısı kendiliğinden düşer.", if load.hw { "ekran kartı" } else { "işlemcisi" }))
    };
    (c, label, lag.map_or(why.clone(), |l| format!("{why}\n\n{}", l.text())))
}

/// Onceki karenin ekran kartinda bitmesini bekler. NVIDIA surucusu, kart yetismeden cizilen karelerin bellegini
/// geri vermiyor: fare pencerede gezerken saniyede 6 MB buyuyordu. Kuyruk olmayinca goruntu de gecikmez.
fn drawn(gl: &eframe::glow::Context) {
    use eframe::glow::{self, HasContext};
    let v = gl.version();
    unsafe {
        if v.major > 3 || v.major == 3 && (v.minor >= 2 || v.is_embedded) {
            if let Ok(f) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) {
                gl.client_wait_sync(f, glow::SYNC_FLUSH_COMMANDS_BIT, 100_000_000);
                gl.delete_sync(f);
            }
        } else {
            gl.finish();
        }
    }
}

impl eframe::App for App {
    /// Pencere kucultulmusken de calisir.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // Normal acik kalmisti (or. Windows ile baslamis), kullanici exe'ye tikladi: simdi PC'nin basinda, izin sorulabilir.
        if tray::CLICKED.swap(false, SeqCst) && !self.plain_ok && !self.updating() && !Self::busy(&self.sh) && raise::again(self.cfg.plain) {
            quit(ctx);
        }
        #[cfg(feature = "onizleme")]
        if let Ok(n) = std::env::var("CEMOTEX_KIM") {
            let mut s = self.t.sh.lock();
            if s.who.is_none() {
                let (reply, rx) = tokio::sync::oneshot::channel();
                std::mem::forget(rx);
                s.who = Some(net::Who { id: iroh::SecretKey::generate().public(), name: (!n.trim().is_empty()).then_some(n), room: false, since: Instant::now(), reply: Some(reply) });
            }
        }
        #[cfg(feature = "onizleme")]
        if let Ok(n) = std::env::var("CEMOTEX_BEKLE") {
            self.sh.lock().ticket.get_or_insert_with(|| net::Ticket::sample(n));
        }
        // Onizleme: gercek kamera yerine cizilmis goruntu (sayi: hangi renk; "once": acmadan onceki pencere).
        #[cfg(feature = "onizleme")]
        if let Ok(k) = std::env::var("CEMOTEX_KAM") {
            let own = self.sh.lock().room.as_ref().and_then(|r| r.cam().cloned());
            let c = own.or_else(|| self.t.sh.lock().view.as_ref().and_then(|v| v.cam.clone()));
            if let Some(c) = c && !c.on() && self.cam_try.is_none() {
                match k.parse() {
                    Ok(k) => { c.set(true); cam::act(&c, k) }
                    Err(_) => self.try_cam(&c),
                }
            }
        }
        // Onizleme: pencere gorunmeden kendi resmini dosyaya yazar (en, boy, RGBA).
        #[cfg(feature = "onizleme")]
        if let Ok(file) = std::env::var("CEMOTEX_RESIM") {
            static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            // Komut her gonderilisinde pencereyi yeniden cizdirir: saniyede bir yeter, yoksa hiz olcumu sasar.
            static SENT: Mutex<Option<Instant>> = Mutex::new(None);
            let due = SENT.lock().unwrap().is_none_or(|t| t.elapsed() > Duration::from_secs(1));
            ctx.request_repaint_after(Duration::from_millis(1100));
            if std::env::var("CEMOTEX_HIZLI").is_ok() {
                ctx.request_repaint(); // en kotu durum: pencere durmadan cizilir
            }
            if START.get_or_init(Instant::now).elapsed() < Duration::from_secs(std::env::var("CEMOTEX_RESIM_SN").ok().and_then(|s| s.parse().ok()).unwrap_or(6)) {
                if due {
                    *SENT.lock().unwrap() = Some(Instant::now());
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                }
            } else if !DONE.swap(true, SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |i| {
                    let mut b = vec![];
                    i.resolution().iter().for_each(|n| b.extend((*n as u32).to_le_bytes()));
                    i.pixels().iter().for_each(|p| b.extend(p.to_array()));
                    let _ = std::fs::write(file, b);
                })));
            }
        }
        // Yeni surum acildi, bu kopyanin kapanmasini bekliyor. Pencere gizliyken de olmali.
        if self.upd.state() == update::State::Restart {
            quit(ctx);
        }
        if tray::hidden() && !self.cfg.tray_told {
            self.cfg.tray_told = true;
            self.save();
            tray::tell();
        }
        // Izin vermemis birinin ekrani acikken kendi kaydim da durur: goruntusu ve sesi videoma girmesin.
        self.settle();
        let wait = self.mind_reel();
        // Kendi kaydim odayla baslar, odayla biter.
        if self.sh.rec.on() && self.sh.lock().room.is_none() {
            self.sh.rec.stop();
        }
        if wait {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, fr: &mut eframe::Frame) {
        if let Some(gl) = fr.gl() {
            drawn(gl);
        }
        look::follow(ui.ctx());
        let theme = ui.ctx().theme();
        if self.painted != Some(theme) {
            // Pencere yeni temayi ancak bir sonraki karede alir.
            match self.repaint_title.take() {
                None => { self.repaint_title = Some(()); ui.ctx().request_repaint() }
                Some(()) => { self.painted = Some(theme); sys::repaint_title(HWND(keys::WINDOW.load(SeqCst) as *mut _)) }
            }
        }
        let new: Vec<_> = self.rest.iter_mut().chain([&mut self.t]).filter_map(|t| {
            let c = t.sh.lock().connected_to.take()?;
            t.id = Some(c.1.clone());
            Some(c)
        }).collect();
        for (name, id, pass) in new {
            let old = self.cfg.contacts.iter().position(|c| c.id == id).map(|i| self.cfg.contacts.remove(i));
            let used: Vec<String> = self.cfg.contacts.iter().map(|c| c.name.clone()).collect();
            let mut c = match old {
                // Ayni kisi: PC adi eklenmis olabilir. Takma adini degistirdiyse senin bildigin ad kalir.
                Some(c) if proto::same_nick(&c.name, &name) && !c.name.contains('(') => Contact { name: proto::unique_name(&name, &used), ..c },
                Some(c) => Contact { says: (!proto::same_nick(&c.name, &name)).then_some(name), ..c },
                None => Contact { name: proto::unique_name(&name, &used), id, pass: None, perm: Perm::default(), own: None, says: None, fav: false },
            };
            if let Some(p) = pass.and_then(|p| sys::protect(&p).ok()) {
                c.pass = Some(p);
            }
            self.cfg.contacts.insert(0, c);
            self.save();
        }
        // Oda acikken CemoDesk penceresi yayinda gorunmez: numara, isimler, sohbet ve sifre disari cikmaz.
        // Ekranini gostermek isteyen uyede de ayni: izin gelmeden once gizlenir.
        let shares = |v: &net::ViewSession| v.room.as_ref().is_some_and(|r| r.wish.is_some() || r.present.is_some());
        let veil = self.sh.lock().room.is_some() || self.tabs().any(|t| t.sh.lock().view.as_ref().is_some_and(shares));
        // Sifre gorunen pencere ne karsidakinin ekraninda ne de videoda cikar.
        let secret = (self.settings && self.cfg.unattended.is_some()) || self.typing.is_some() || self.theirs.as_ref().is_some_and(|t| !t.1.is_empty())
            || self.t.show_pass || !self.t.pass.is_empty() || self.peek || self.edit.as_ref().is_some_and(|e| self.cfg.contacts.iter().any(|c| &c.id == e && c.own.is_some()));
        self.veil(veil || secret);
        self.tidy(ui.ctx());
        if !self.full && let Some(a) = self.tab_strip(ui) {
            self.act(a, ui.ctx());
        }
        // Onizleme: sekmeler arasinda gercek bir tur, her adimin sonucu hata ciktisina yazilir.
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_TUR").is_ok() {
            static STEP: Mutex<(usize, Option<Instant>)> = Mutex::new((0, None));
            let mut s = STEP.lock().unwrap();
            if self.t.tex.is_some() && !self.rest.is_empty() && s.1.is_none() && s.0 < 14 {
                s.1 = Some(Instant::now());
            }
            if s.1.is_some_and(|t| t.elapsed() > Duration::from_millis(2500)) {
                let l: Vec<_> = self.tabs().map(|t| format!("{}{}{} {} kare {}", if t.sh.front() { "*" } else { "" }, if t.title.is_empty() { "bos" } else { &t.title }, if t.own { " (odam)" } else if t.live() { "" } else if t.code.is_empty() { " (kapali)" } else { " (yarim numara)" }, t.sh.frames.swap(0, SeqCst), if t.slept.is_some() { "durdu" } else { "" })).collect();
                eprintln!("adim {}: sira {} {l:?} izlenen {} not {:?}", s.0, self.at, self.sh.watches(), self.gone.as_ref().map(|g| &g.0));
                let c = ui.ctx().clone();
                match s.0 {
                    0 => self.go(0, &c),
                    1 => self.go(1, &c),
                    2 => self.plus(&c),
                    3 => self.go(0, &c),
                    4 => self.plus(&c),
                    5 => self.shut(0, &c),
                    6 => self.go(0, &c),
                    7 => self.shut(0, &c),
                    // Kendi odam acikken baska birine baglanma formu acilabilmeli, yarim numara silinmemeli.
                    8 => self.plus(&c),
                    9 => if let Some(r) = room::open(&self.sh) { self.rt.spawn(room::run(self.sh.clone(), r)); },
                    10 => self.plus(&c),
                    11 => { self.t.code = "123".into(); let i = self.tabs().position(|t| t.own).unwrap(); self.go(i, &c) }
                    12 => { let r = self.sh.lock().room.clone(); if let Some(r) = r { r.close() } }
                    _ => {}
                }
                *s = (s.0 + 1, Some(Instant::now()));
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        // Onizleme: kendi odam ve cok sayida sekme.
        #[cfg(feature = "onizleme")]
        if let Some(n) = std::env::var("CEMOTEX_ODAM").ok().and_then(|n| n.parse::<usize>().ok()) && self.rest.is_empty() && self.sh.lock().online && let Some(r) = room::open(&self.sh) {
            self.rt.spawn(room::run(self.sh.clone(), r));
            self.t.own = true;
            for _ in 1..n {
                let mut t = Tab::new(self.sh.tab());
                t.sh.behind.store(true, SeqCst);
                t.code = "1".into();
                self.rest.push(t);
            }
            self.plus(ui.ctx());
            self.t.code.clear();
        }
        #[cfg(feature = "onizleme")]
        if let Some(n) = std::env::var("CEMOTEX_SEKME").ok().and_then(|n| n.parse::<usize>().ok()) && self.rest.len() + 1 < n && self.t.tex.is_some() {
            self.plus(ui.ctx());
        }
        self.gone_note(ui);
        self.host_panels(ui);
        self.hosting_chat(ui);
        self.files(ui);
        self.perm_dialog(ui);
        self.picker_dialog(ui);
        let viewing = self.t.sh.lock().view.is_some();
        LISTED.store(!viewing && !self.t.own, SeqCst);
        let room = self.sh.lock().room.clone().filter(|_| !viewing && self.t.own);
        // Baskasi gostermeye baslayinca oncekinin son goruntusu kalmasin.
        let era = room.as_ref().map(|r| r.era()).or_else(|| self.t.sh.lock().view.as_ref().and_then(|v| v.room.as_ref().map(|r| r.epoch)));
        if era != self.t.era {
            (self.t.era, self.t.tex) = (era, None);
        }
        let big = room.filter(|_| self.t.big).and_then(|r| r.presenter().map(|p| (r, p)));
        if let Some((room, (name, _, dark))) = big {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(look::BG()).inner_margin(10)).show(ui, |ui| {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
                self.room_door(ui, &room);
                self.stage_bar(ui, &room, &name);
                let left = ui.available_size();
                self.stage(ui, &room, &name, dark, left);
            });
            return;
        }
        #[cfg(feature = "onizleme")]
        if std::env::var("CEMOTEX_SUN").is_ok() && let Some(v) = self.t.sh.lock().view.as_mut() && let Some(r) = v.room.as_mut()
            && r.present.is_none() && r.wish.is_none() && r.names.len() > 1 {
            let w = room::Wish::new(capture::monitors()[0].id);
            r.wish = Some(w);
            let _ = v.tx.send(ToHost::Ask { n: w.n, on: true });
        }
        if !viewing {
            self.settings_dialog(ui);
            self.history_dialog(ui);
            self.welcome_dialog(ui);
        }
        self.mic_dialog(ui); // izlerken de acilir
        self.cam_dialog(ui);
        self.who_dialog(ui);
        if !viewing && self.picker.as_ref().is_some_and(|p| p.why == PickFor::Share) {
            self.picker = None;
        }
        if viewing {
            ui.push_id(self.t.uid, |ui| self.viewer(ui));
        } else {
            KEYS_ON.store(false, SeqCst);
            self.grab = None;
            self.t.bar.rect = None;
            *KEY_TX.lock().unwrap_or_else(|e| e.into_inner()) = None;
            // Oda sahibi, ekranini gosteren uyeyi bu ekranda izler.
            if self.sh.lock().room.is_none() {
                self.t.tex = None;
            }
            self.t.held.clear();
            if std::mem::take(&mut self.full) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            egui::CentralPanel::default().frame(egui::Frame::new().fill(look::BG()).inner_margin(22)).show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| ui.push_id(self.t.uid, |ui| self.home(ui))));
        }
    }
}

// Program kapanirken odadakiler beklemede kalmasin.
impl Drop for App {
    fn drop(&mut self) {
        let room = self.sh.lock().room.clone();
        if let Some(r) = room {
            r.close();
            let t = Instant::now();
            while self.sh.lock().room.is_some() && t.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// Yonetici olarak ya da Gezgin'den acilan kopyaya ortam degiskenleri gecmez: deneme ayarlari exe'nin yanindaki dosyadan okunur.
#[cfg(feature = "onizleme")]
fn trial_settings() {
    let Some(t) = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.with_file_name("onizleme.env")).ok()) else { return };
    for (k, v) in t.lines().filter_map(|l| l.split_once('=')) {
        unsafe { std::env::set_var(k.trim(), v.trim()); }
    }
    let Ok(log) = std::env::var("CEMOTEX_ACILIS") else { return };
    let say = move |what: String| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(f, "{} {what}", std::process::id());
        }
    };
    say(format!("acildi yonetici={} {}", sys::elevated(), std::env::args().skip(1).collect::<Vec<_>>().join(" ")));
    // Yonetici kopya disaridan kapatilamaz, kendisi kapanir.
    std::thread::spawn(move || {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_secs(4));
            say(format!("calisiyor {} sn", t.elapsed().as_secs()));
        }
        tray::remove();
        std::process::exit(0);
    });
}

fn main() {
    sys::harden();
    // Guncelleyici yeni exe'yi once boyle dener: acilabiliyor mu? Hicbir seye dokunmadan cikar.
    if std::env::args().nth(1).as_deref() == Some("--dene") {
        std::process::exit(update::ALIVE);
    }
    #[cfg(feature = "onizleme")]
    trial_settings();
    if !raise::same_user(std::env::args()) {
        std::process::exit(raise::STRANGER);
    }
    let (cfg, key) = match Config::load() {
        Ok(c) => c,
        Err(e) => return message(&format!("Ayarlar okunamadı: {e:#}\n{}", config_path().display())),
    };
    raise::took_over();
    // Ayni kimlikle iki kopya acilirsa baglantilar karisir. Ad eski kaldi: Cemotex 0.9 ile de ayni anda acilmasin.
    let one = HSTRING::from(format!("Cemotex-{}", key.public().to_z32()));
    // Yeniden acilis: eski kopyanin kapanmasini bekle. Gezgin'den acilan kopyaya secenek verilemez, o da biraz bekler.
    let until = Instant::now() + Duration::from_secs(if std::env::args().any(|a| a == "--bekle") { 30 } else { 3 });
    let id = key.public().to_z32();
    // Windows ile acilista zaten calisan kopya varsa penceresine dokunulmaz.
    let boot = std::env::args().any(|a| a == boot::HIDDEN);
    if boot && tray::running(&id) {
        return;
    }
    // Zaten aciksa (arka planda da olabilir) onun penceresi one gelir.
    let again = std::env::args().any(|a| a == "--bekle");
    if !again && !boot && tray::wake(&id, true) {
        return;
    }
    if raise::now(cfg.plain, boot) {
        return;
    }
    let _one = loop {
        let (m, e) = unsafe { (CreateMutexW(None, true, &one), GetLastError()) };
        let left = until.saturating_duration_since(Instant::now());
        match m {
            Ok(m) if e != ERROR_ALREADY_EXISTS => break Some(m),
            Ok(m) => {
                let r = unsafe { windows::Win32::System::Threading::WaitForSingleObject(m, left.as_millis() as u32) };
                break (r == WAIT_OBJECT_0 || r == WAIT_ABANDONED).then_some(m);
            }
            // Yonetici olarak acik kopyanin kilidine normal kopya erisemez: o da "acik" demektir.
            Err(_) if left.is_zero() => break None,
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    };
    let taken = _one.is_none();
    if taken {
        if tray::wake(&id, !again && !boot) {
            return;
        }
        return message("CemoDesk zaten açık.");
    }
    // Onceki oturum yarida kapandiysa Windows'un izin ekrani ayarini geri al.
    if !uac::recover() {
        message("Son bağlantı yarıda kapandığı için Windows izin ekranı ayarı geri alınamadı.\nCemoDesk'i bir kez yönetici olarak aç, kendiliğinden düzelir.");
    }
    // Oyun islemciyi doldururken goruntu ve girdi gecikmesin.
    unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    let mut opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("CemoDesk").with_icon(look::icon()).with_inner_size([880.0, 720.0]).with_min_inner_size([420.0, 480.0]),
        ..Default::default()
    };
    #[cfg(feature = "onizleme")]
    {
        // Kullanicinin ekraninda belirmesin.
        if std::env::var("CEMOTEX_DAR").is_ok() {
            opt.viewport = opt.viewport.clone().with_inner_size([440.0, 860.0]);
        }
        opt.viewport = opt.viewport.clone().with_position(if std::env::var("CEMOTEX_SESSIZ").is_ok() { [-4000.0, 100.0] } else { [300.0, 100.0] }).with_window_level(egui::WindowLevel::AlwaysOnBottom).with_active(false).with_taskbar(false);
    }
    if boot {
        opt.viewport = opt.viewport.clone().with_active(false);
    }
    if sys::elevated() {
        opt.viewport = opt.viewport.clone().with_drag_and_drop(false); // bkz. take_drops
    }
    opt.event_loop_builder = Some(Box::new(|b| {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        b.with_msg_hook(|m| guard::drops(unsafe { &*m.cast::<MSG>() }));
    }));
    // Pencerede yirtilma olmaz (Windows birlestirir); bir ekran yenilemesi kadar gecikme kazanilir.
    opt.glow_options.vsync = false;
    let r = eframe::run_native("CemoDesk", opt, Box::new(|cc| Ok(Box::new(App::new(cc, cfg, key)?))));
    tray::remove();
    if let Err(e) = r {
        message(&format!("Pencere açılamadı: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oteki sekmede basilip basili tutulan tus yeni ekrana gitmez; yeniden basilinca gider.
    /// Alt + Page Up, kanca hic calismasa da pencereden gecip karsida Alt + Tab olur.
    #[test]
    fn friend_is_renamed_but_pc_name_stays() {
        let used = ["Banu (ofis)".to_string()];
        assert_eq!(renamed("Ali (ev)", "  Ali Abi ", &used), "Ali Abi (ev)");
        assert_eq!(renamed("Ali", "Veli", &used), "Veli");
        assert_eq!(renamed("Ali (ev)", "Banu (ofis)", &used), "Banu ofis (ev)", "PC adi taklit edilemez");
        assert_eq!(renamed("Ali (ofis)", "banu", &used), "banu 2 (ofis)", "ayni ad iki kisiye verilemez");
    }

    /// Odada goruntu, kisiler, sohbet ve cubuk hicbir pencere boyunda ust uste binmez.
    #[test]
    fn room_parts_never_overlap() {
        for (w, h) in [(420.0, 480.0), (440.0, 860.0), (880.0, 680.0), (1100.0, 700.0), (1280.0, 680.0), (1920.0, 1000.0), (2560.0, 1400.0)] {
            let all = Rect::from_min_size(pos2(0.0, 40.0), vec2(w, h));
            for (chat, big, n) in [(false, false, 1), (false, true, 4), (true, false, 2), (true, true, 11)] {
                let s = Seats::of(all, n, chat, big);
                let bar = Rect::from_min_max(pos2(0.0, all.bottom() - Seats::BAR), all.max);
                let parts: Vec<Rect> = [Some(s.pic), Some(s.tiles), s.chat, Some(bar)].into_iter().flatten().collect();
                for (i, a) in parts.iter().enumerate() {
                    assert!(all.contains_rect(*a) && a.width() > 90.0 && a.height() > 60.0, "{w}x{h} {chat} {big}: {a:?}");
                    for b in &parts[i + 1..] {
                        let x = a.intersect(*b);
                        assert!(x.width() <= 0.0 || x.height() <= 0.0, "{w}x{h} {chat} {big}: {a:?} {b:?}");
                    }
                }
                assert!(s.chat.is_none() || chat);
            }
        }
        // Sohbet yana, goruntunun altina, sigmiyorsa yuzen kutuya: (en, boy, yerinde mi, yanda mi).
        for (w, h, fixed, side) in [(420.0, 480.0, false, false), (440.0, 860.0, true, false), (700.0, 640.0, false, false), (700.0, 900.0, true, false), (880.0, 680.0, true, true), (1920.0, 1000.0, true, true)] {
            let s = Seats::of(Rect::from_min_size(pos2(0.0, 40.0), vec2(w, h)), 3, true, false);
            assert_eq!((s.chat.is_some(), s.side), (fixed, side), "{w}x{h}");
        }
    }

    #[test]
    fn alt_page_up_needs_no_hook() {
        use super::*;
        let _one = keys::ONE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        test_remote(Some(tx));
        let key = |msg, vk: usize, scan: isize, ext: bool, alt: bool, up: bool| unsafe {
            wndproc(HWND::default(), msg, WPARAM(vk), LPARAM(scan << 16 | (ext as isize) << 24 | (alt as isize) << 29 | if up { 3 << 30 } else { 0 }));
        };
        key(WM_SYSKEYDOWN, 0x12, 0x38, false, true, false);
        for _ in 0..2 {
            key(WM_SYSKEYDOWN, 0x21, 0x49, true, true, false);
            key(WM_SYSKEYUP, 0x21, 0x49, true, true, true);
        }
        key(WM_KEYUP, 0x12, 0x38, false, false, true);
        key(WM_KEYDOWN, 0x21, 0x49, true, false, false);
        key(WM_KEYUP, 0x21, 0x49, true, false, true);
        test_remote(None);
        let got: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|m| if let ToHost::Key { vk, ext, down, .. } = m { Some((vk, ext, down)) } else { None }).collect();
        let tab = [(9, false, true), (9, false, false)];
        assert_eq!(got, [&[(0x12, false, true)][..], &tab, &tab, &[(0x12, false, false), (0x21, true, true), (0x21, true, false)]].concat());
    }

    #[test]
    fn held_key_stays_with_its_tab() {
        let mut d = vec![];
        assert!(super::fresh_key(&mut d, 0x2E, true, false) && super::fresh_key(&mut d, 0x2E, true, true));
        d.clear(); // sekme degisti
        assert!(!super::fresh_key(&mut d, 0x2E, true, true) && !super::fresh_key(&mut d, 0x2E, true, true));
        assert!(super::fresh_key(&mut d, 0x2E, false, true) && super::fresh_key(&mut d, 0x2E, true, false));
        assert!(super::fresh_key(&mut d, 0x11, true, true), "Ctrl basiliyken goruntuye tiklanir");
    }

    #[test]
    fn favourites_and_turkish_search() {
        let c = |name: &str, fav| Contact { name: name.into(), id: name.into(), pass: None, perm: Perm::default(), own: None, says: None, fav };
        let all = [c("Işıl", false), c("Mert", true), c("İbrahim", false), c("Çağrı", true)];
        let of = |f: &str, favs| listed(&all, f, favs).iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        let names = |f: &str| of(f, false);
        assert_eq!(names(""), ["Işıl", "Mert", "İbrahim", "Çağrı"]);
        assert_eq!(of("", true), ["Mert", "Çağrı"]);
        assert_eq!(of("isil", true), ["Işıl"]);
        assert_eq!(names(" ISIL"), ["Işıl"]);
        assert_eq!(names("ibra"), ["İbrahim"]);
        assert_eq!(names("cagri"), ["Çağrı"]);
        assert!(names("yok").is_empty());
        // Eski ayar dosyasinda yildiz yoktur.
        assert!(!serde_json::from_str::<Contact>(r#"{"name":"a","id":"b"}"#).unwrap().fav);
    }

    /// Fare izniyle bagliyken sohbete yazilan karsi bilgisayara gitmesin.
    #[test]
    fn typing_in_chat_stays_here() {
        let ctx = egui::Context::default();
        look::setup(&ctx);
        let mut chat = ChatBox { open: true, ..Default::default() };
        let corner = pos2(1000.0, 700.0);
        let mut frame = |events: Vec<Event>| {
            let mut said = None;
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0))), events, ..Default::default() };
            let _ = ctx.run_ui(raw, |ui| {
                ui.allocate_rect(ui.max_rect(), Sense::click_and_drag());
                said = chat.show(ui.ctx(), "sohbet", corner, false, false, &Default::default(), "");
            });
            said
        };
        let click = |p| vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }];
        (0..3).for_each(|_| { frame(vec![]); });
        let (field, picture) = (pos2(780.0, 655.0), pos2(200.0, 200.0));
        assert!(floats_over(&ctx, field) && !floats_over(&ctx, picture));
        assert!(!ctx.text_edit_focused());
        frame(click(field));
        frame(vec![]);
        assert!(ctx.text_edit_focused(), "yazi alani tiklamayi almadi");
        frame(vec![Event::Text("selam".into())]);
        let enter = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let said = [frame(vec![enter(true)]), frame(vec![enter(false)])];
        assert!(said.iter().flatten().any(|t| t == "selam"), "{said:?}");
        frame(click(picture));
        frame(vec![]);
        assert!(!ctx.text_edit_focused(), "goruntuye tiklayinca kontrol donmedi");
    }

    /// Secilebilen her emoji Windows'un yazi tipinden renkli cizilir; yazi ve rakam etkilenmez.
    #[test]
    fn emojis_are_in_colour() {
        let ctx = egui::Context::default();
        look::setup(&ctx);
        let _ = ctx.run_ui(Default::default(), |ui| {
            let glyphs = |t: &str| ui.painter().layout_no_wrap(t.into(), egui::FontId::proportional(20.0), Color32::WHITE).rows.iter().flat_map(|r| r.row.glyphs.clone()).collect::<Vec<_>>();
            for e in look::EMOJI {
                let g = glyphs(e);
                assert!(g.iter().any(|g| g.is_color && !g.uv_rect.is_nothing()), "{e} renksiz ya da yok");
            }
            assert!(glyphs("Ağaç 123 #*").iter().all(|g| !g.is_color));
        });
    }

    /// Emoji imlecin oldugu yere girer, secili yazinin yerini alir; sonra yazilan onun arkasindan surer.
    #[test]
    fn emoji_lands_at_the_cursor() {
        use egui::text::{CCursor, CCursorRange};
        let ctx = egui::Context::default();
        let id = egui::Id::unique("taslak");
        let mut d = String::from("çok güzel");
        look::put_at_cursor(&ctx, id, &mut d, "🎉");
        assert_eq!(d, "çok güzel🎉");
        let at = |a, b| {
            let mut st = egui::text_edit::TextEditState::default();
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
            st.store(&ctx, id);
        };
        at(3, 3);
        look::put_at_cursor(&ctx, id, &mut d, "👍");
        look::put_at_cursor(&ctx, id, &mut d, "👍");
        assert_eq!(d, "çok👍👍 güzel🎉");
        at(5, 0);
        look::put_at_cursor(&ctx, id, &mut d, "😀");
        assert_eq!(d, "😀 güzel🎉");
        // Kutu temizlendikten sonra eski imlec tasmaz; sinir asilmaz.
        d.clear();
        at(50, 90);
        look::put_at_cursor(&ctx, id, &mut d, "✅");
        assert_eq!(d, "✅");
        d = "a".repeat(proto::MAX_CHAT);
        look::put_at_cursor(&ctx, id, &mut d, "✅");
        assert_eq!(d.chars().count(), proto::MAX_CHAT);
        // Dolu mesajda secili yerin yerine girer.
        at(0, 5);
        look::put_at_cursor(&ctx, id, &mut d, "✅");
        assert!(d.starts_with("✅a") && d.chars().count() == proto::MAX_CHAT - 4);
    }

    #[test]
    fn old_settings_come_along_once() {
        let d = std::env::temp_dir().join(format!("cemodesk-tasima-{}", std::process::id()));
        let (old, new) = (d.join("eski"), d.join("yeni"));
        std::fs::create_dir_all(&old).unwrap();
        bring_old_settings(&old, &new).unwrap();
        assert!(!new.exists(), "eski ayar yoksa dokunulmaz");
        std::fs::write(old.join("ayarlar.json"), "bir").unwrap();
        std::fs::write(old.join("gecmis.jsonl"), "g").unwrap();
        bring_old_settings(&old, &new).unwrap();
        let read = |p: &std::path::Path| std::fs::read_to_string(p.join("ayarlar.json")).unwrap();
        assert!(read(&new) == "bir" && read(&old) == "bir" && new.join("gecmis.jsonl").exists());
        std::fs::write(old.join("ayarlar.json"), "iki").unwrap();
        bring_old_settings(&old, &new).unwrap();
        assert_eq!(read(&new), "bir", "yeni ayarin ustune yazilmaz");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn lag_adds_up() {
        let c = proto::Cost { hw: true, cap: 3, enc: 9, trip: 60 };
        let l = Lag::of(c, 30, 7).unwrap();
        assert_eq!((l.make, l.net, l.wait, l.open, l.total()), (12, 15, 23, 7, 57));
        assert!(l.text().contains("23 ms sırada bekliyor  (en çok bu)"));
        assert_eq!(Lag::of(proto::Cost { trip: 5, ..c }, 30, 7).unwrap().wait, 0);
        assert!(Lag::of(Default::default(), 30, 7).is_none());
    }

    #[test]
    fn bar_opens_at_the_top_only() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
        let (t0, ms) = (Instant::now() + Duration::from_secs(9), Duration::from_millis);
        let mut b = Bar::new();
        assert!(!b.open(t0, area, Some(pos2(500.0, 300.0)), false, false));
        // Gecerken acilmaz, bekleyince acilir.
        assert!(!b.open(t0, area, Some(pos2(500.0, 1.0)), false, false));
        assert!(b.open(t0 + ms(250), area, Some(pos2(500.0, 1.0)), false, false));
        b.rect = Some(Rect::from_min_max(pos2(100.0, 0.0), pos2(900.0, 80.0)));
        assert!(b.open(t0 + ms(5000), area, Some(pos2(300.0, 60.0)), false, false));
        assert!(!b.open(t0 + ms(6000), area, Some(pos2(300.0, 400.0)), false, false));
        // Kose ve surukleme sirasinda acilmaz.
        for (x, busy) in [(990.0, false), (500.0, true)] {
            let mut b = Bar::new();
            b.open(t0, area, Some(pos2(x, 1.0)), busy, false);
            assert!(!b.open(t0 + ms(900), area, Some(pos2(x, 1.0)), busy, false));
        }
    }
}
