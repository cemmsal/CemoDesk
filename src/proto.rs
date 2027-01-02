//! Iki CemoDesk arasindaki mesajlar. Karsi taraf guvenilmez sayilir: her boyut sinirli.
use anyhow::{Result, bail};
use iroh::{EndpointAddr, EndpointId, endpoint::{RecvStream, SendStream}};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub const ALPN: &[u8] = b"cemotex/9";
pub const ROOM_ALPN: &[u8] = b"cemotex-oda/4";
/// Selamlasmanin sonuna eklenen "sunlari da biliyorum" isaretleri. Eski surumler bu bayti okumaz;
/// bilmedigi mesaj kimseye gonderilmez, boylece eski ve yeni surum birbirine baglanabilir.
pub const CAP_ASK: u8 = 1;
pub const CAP_VOICE: u8 = 2;
pub const CAP_CAM: u8 = 4;
pub const CAP_AWAY: u8 = 8;
/// Dosya ve pano resmi (bkz. bulk.rs).
pub const CAP_BULK: u8 = 16;
/// Telefon klavyesinden yazi (ToHost::Text).
pub const CAP_TEXT: u8 = 32;
/// Arkadaki sekmeye goruntu gonderilmez (ToHost::Pause).
pub const CAP_PAUSE: u8 = 64;
/// Odada el kaldirma ve tepkiler (React). Son bos bit buydu: yenisi icin ikinci bir bayt eklenir, eskiler okumaz.
pub const CAP_REACT: u8 = 128;
/// Tek iletide yazilabilecek harf.
pub const MAX_TYPE: usize = 256;
/// Arka plandaki telefon en fazla bu kadar beklenir, sn.
pub const MAX_AWAY: u16 = 300;
/// "Koptu, geri gel" kapanis kodu. Diger kodlar bilerek kesildi demektir.
pub const LOST: u32 = 77;
#[cfg(windows)]
pub const CAPS: u8 = CAP_ASK | CAP_VOICE | CAP_CAM | CAP_AWAY | CAP_BULK | CAP_TEXT | CAP_PAUSE | CAP_REACT;
#[cfg(not(windows))]
pub const CAPS: u8 = 0;
/// Odadan ayrilma nedenleri (baglanti kapanis metni).
pub const CLOSED: &[u8] = b"oda kapandi";
pub const KICKED: &[u8] = b"cikarildin";
pub const EXPIRED: &[u8] = b"sure doldu";
pub const MAX_CHAT: usize = 300;
/// Sesli konusma listesi: mikrofonu acik / oda sahibi konusmasini kapatti.
pub const MIC_ON: u8 = 1;
pub const MIC_GAG: u8 = 2;
/// Ayni listede kamera: acik, oda sahibi kapatti.
pub const CAM_ON: u8 = 4;
pub const CAM_GAG: u8 = 8;
/// Ayni listede: elini kaldirdi. (CAP_REACT)
pub const HAND: u8 = 16;
/// React: 0 elimi indir, 1 elimi kaldir, 2..=MOODS tepki.
pub const MOODS: u8 = 5;
/// Tepki bu kadar sure gorunur.
pub const MOOD_FOR: std::time::Duration = std::time::Duration::from_secs(4);
/// Bir kamera karesinin en buyuk hali.
pub const MAX_CAM: usize = 48 * 1024;
/// Tanisma mesaji: karsi taraf henuz onaylanmamis.
pub const MAX_HELLO: usize = 4096;
pub const MAX_MSG: usize = crate::clip::MAX_TEXT + 64;
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum ToHost {
    /// `code` bos ise: daha once onaylanmis kisi, kimliginden taninir.
    /// `password`: karsi taraf onaysiz baglanmayi actiysa 6 haneli sifre.
    /// `resume`: baglanti koptu, ayni oturuma donuluyor.
    /// `fast`: onaylanirsa dogrudan baglanacak uc noktam (bkz. fast.rs).
    Hello { name: String, code: String, password: String, resume: bool, fast: EndpointId },
    Ack(u32),
    Refresh,
    Monitor(u8),
    /// 0 otomatik, 1 net 1080p, 2 akici 720p, 3 en akici 540p, 4 yayin: yalnizca izleyene en iyi goruntu.
    Quality(u8),
    MouseMove { x: u16, y: u16 },
    Button { button: u8, down: bool },
    Wheel { dx: i16, dy: i16 },
    Key { vk: u16, scan: u16, ext: bool, down: bool },
    ReleaseAll,
    Clip(String),
    /// Izleyen karsinin sesini duymak istiyor mu?
    Sound(bool),
    /// Sohbet: odada ya da birebir baglantida.
    Chat(String),
    /// Odaya kendi ekranimi gostermek istiyorum / vazgectim, bitirdim. `n`: gec gelen cevap yeni istege sayilmasin.
    Ask { n: u32, on: bool },
    /// Gosteren kisinin imleci ve ekrani karartilmis mi.
    /// `era`: karartma nesli, karelerdekiyle ayni olmali.
    Stage { cursor: Option<(u16, u16)>, hidden: bool, era: u8 },
    /// Ogretme modu: yalnizca isaret, hicbir yere basmaz (bkz. point.rs).
    Point { kind: u8, x: u16, y: u16 },
    /// Goruntunu kaydedebilir miyim?
    AskRecord,
    /// Fare ve klavyeni kullanabilir miyim? (CAP_ASK)
    AskControl,
    /// Mikrofonum acik mi? Kapaliyken gelen konusma paketi atilir. (CAP_VOICE)
    Mic(bool),
    /// Odadaki birinin mikrofonunu kapat; kendisi yeniden acabilir. (CAP_VOICE)
    Hush(u8),
    /// Kameram acik mi, digerlerinin kameralarini goruyor muyum? (CAP_CAM)
    /// `nth`: kacinci acilis; kamera karelerinin etiketi de budur, eski acilisin yoldaki kareleri ayrilir.
    Cam { on: bool, see: bool, nth: u8 },
    /// Telefon uygulamasi arka plana gecti: baglanti koparsa bu kadar saniye sormadan donebileyim. 0: dondum. (CAP_AWAY)
    Away(u16),
    /// Telefon klavyesinden yazilan harfler: tus degil, harfin kendisi. Kontrol izni ister. (CAP_TEXT)
    Text(String),
    /// Baska bir sekmeye gectim: donene kadar goruntu gonderme, baglanti acik kalsin. (CAP_PAUSE)
    Pause(bool),
    /// Odada el kaldirma ve tepki, bkz. MOODS. (CAP_REACT)
    React(u8),
}

/// Bir karenin karsi taraftaki masrafi, ms.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct Cost {
    pub hw: bool,
    /// Ekrandan alma, sikistirma.
    pub cap: u16,
    pub enc: u16,
    /// Gonderilmesinden, izleyende cozulup onaylanmasina kadar.
    pub trip: u16,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum ToViewer {
    Rejected(String),
    /// Onaylandin: asil baglanti su adrese. Onaydan once hicbir adres gonderilmez.
    Go(EndpointAddr),
    Accepted { name: String, control: bool, sound: bool, clip: bool, monitors: u8 },
    Control(bool),
    /// Ses izni degisti.
    Sound(bool),
    /// Ortak pano su an acik mi? Kapaliyken izleyenin panosu hic okunmaz.
    ClipOn(bool),
    /// Ekran takildi / cikarildi: yeni sayi.
    Monitors(u8),
    /// Secili ekrana gore 0..65535; None = imlec baska ekranda ya da gizli.
    Cursor(Option<(u16, u16)>),
    Clip(String),
    /// Karsinin panosu degisti (icerik gonderilmeden): Ctrl+V onunkini kullansin.
    ClipNewer,
    /// Girdi neden calismiyor: bkz. sys::block_state.
    Blocked(u8),
    /// Goruntu hazirlama suresi: "neden yavas" sorusunun cevabi icin.
    Load(Cost),
    /// Odadakiler, kalan dakika, ekran su an gizli mi.
    /// `by`: oda sahibi yerine ekranini gosteren uye.
    /// `epoch`: gosterilecek karelerin nesli; baska nesilden kare ekrana konmaz.
    Room { names: Vec<String>, left: u16, hidden: bool, by: Option<String>, epoch: u8 },
    /// `from` bos: odanin kendi bildirimi.
    Chat { from: String, text: String },
    /// Ekran gosterme izni verildi / bitti.
    Present { n: u32, on: bool },
    /// Asagidakiler yalnizca gosterene: kare onayi, tam kare istegi, hiz siniri ve kucuk goruntu gerekli mi.
    Took { layer: u8, seq: u32 },
    Key(u8),
    Want { bps: u32, low: bool },
    /// Odadan biri gosterenin ekraninda isaret ediyor.
    Point { who: u64, name: String, kind: u8, x: u16, y: u16 },
    /// Goruntumu kaydedebilirsin / artik kaydedemezsin.
    Record(bool),
    /// Kayit istegi kabul edilmedi ya da yanit verilmedi.
    RecordNo,
    /// Kontrol istegi kabul edilmedi ya da yanit verilmedi. Yalnizca AskControl'e cevaptir.
    ControlNo,
    /// Sesli konusma: `you` benim sayim, (sayi, ad, MIC_* bitleri). 0: oda sahibi. (CAP_VOICE)
    Voices { you: u8, list: Vec<(u8, String, u8)> },
    /// Mikrofonun kapatildi. `by` bos ise oda sahibi konusmani kapatti, acamazsin. (CAP_VOICE)
    MicOff { by: String },
    /// Kameran kapatildi. 0: oda sahibi, 1: cok kamera acik, 2: oda durdu. (CAP_CAM)
    CamOff(u8),
    /// Kameranin bit hizi, kbit/sn. (CAP_CAM)
    CamRate(u16),
    /// Odadan biri (Voices'taki sayisi) tepki verdi, 2..=MOODS. (CAP_REACT)
    React { who: u8, kind: u8 },
}

pub async fn send<T: Serialize>(s: &mut SendStream, m: &T) -> Result<()> {
    put(s, postcard::to_stdvec(m)?).await
}

/// Mesajin sonuna CAPS eklenir.
pub async fn send_caps<T: Serialize>(s: &mut SendStream, m: &T) -> Result<()> {
    put(s, with_caps(m)?).await
}

fn with_caps<T: Serialize>(m: &T) -> Result<Vec<u8>> {
    let mut b = postcard::to_stdvec(m)?;
    b.push(CAPS);
    Ok(b)
}

async fn put(s: &mut SendStream, b: Vec<u8>) -> Result<()> {
    if b.len() > MAX_MSG {
        bail!("mesaj cok buyuk");
    }
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&b);
    // Karsi taraf okumuyorsa sonsuza dek bekleme.
    tokio::time::timeout(std::time::Duration::from_secs(25), s.write_all(&out)).await??;
    Ok(())
}

async fn read_block(s: &mut RecvStream, max: usize) -> Result<Vec<u8>> {
    const SOON: std::time::Duration = std::time::Duration::from_secs(25);
    let mut l = [0u8; 4];
    s.read_exact(&mut l[..1]).await?;
    tokio::time::timeout(SOON, s.read_exact(&mut l[1..])).await??;
    let n = u32::from_le_bytes(l) as usize;
    if n > max {
        bail!("gecersiz mesaj boyutu");
    }
    let mut b = vec![0u8; n];
    // Baslayan ileti makul surede bitmeli; ileti beklemek ise sinirsizdir (durgun ekran).
    tokio::time::timeout(SOON, s.read_exact(&mut b)).await??;
    Ok(b)
}

pub async fn recv<T: DeserializeOwned>(s: &mut RecvStream) -> Result<T> {
    recv_max(s, MAX_MSG).await
}

pub async fn recv_max<T: DeserializeOwned>(s: &mut RecvStream, max: usize) -> Result<T> {
    Ok(postcard::from_bytes(&read_block(s, max).await?)?)
}

/// Mesaj ve karsinin bildikleri (eski surumde 0).
pub async fn recv_caps<T: DeserializeOwned>(s: &mut RecvStream, max: usize) -> Result<(T, u8)> {
    split_caps(&read_block(s, max).await?)
}

pub(crate) fn split_caps<T: DeserializeOwned>(b: &[u8]) -> Result<(T, u8)> {
    let (m, rest) = postcard::take_from_bytes(b)?;
    Ok((m, rest.first().copied().unwrap_or(0)))
}

/// (hangi ekran, sira, H.264). Ekran numarasi, tiklamanin baska ekrana gitmesini onler.
pub type Video = (u8, u32, Vec<u8>);

pub async fn send_frame(s: &mut SendStream, mon: u8, seq: u32, data: &[u8]) -> Result<()> {
    s.write_all(&((data.len() + 5) as u32).to_le_bytes()).await?;
    s.write_all(&[mon]).await?;
    s.write_all(&seq.to_le_bytes()).await?;
    s.write_all(data).await?;
    Ok(())
}

/// Kamera karesi: kimin, H.264. Ekran yayinindan ayri, dusuk oncelikli iki yonlu akistan gider.
#[cfg(windows)]
pub async fn send_cam(s: &mut SendStream, tag: u8, data: &[u8]) -> Result<()> {
    s.write_all(&((data.len() + 1) as u32).to_le_bytes()).await?;
    s.write_all(&[tag]).await?;
    s.write_all(data).await?;
    Ok(())
}

/// Kamera akisina yazar. `live` bitince yazma yarida kesilir, akis sifirlanir: bekleyen baytlar gitmez.
/// Yavas ya da bozuk kamera akisi baglantiyi dusurmez. false: gitmedi, sonraki tam kare olmali.
#[cfg(windows)]
pub async fn push_cam(to: &mut Option<SendStream>, conn: &iroh::endpoint::Connection, tag: u8, data: &[u8], live: impl Fn() -> bool) -> bool {
    use std::time::Duration;
    let ok = tokio::select! {
        biased;
        _ = async { while live() { tokio::time::sleep(Duration::from_millis(15)).await } } => false,
        r = tokio::time::timeout(Duration::from_secs(6), async {
            if to.is_none() {
                let s = conn.open_bi().await?.0;
                s.set_priority(-2)?; // ekran yayinindan ve konusmadan sonra
                *to = Some(s);
            }
            match to.as_mut() { Some(s) => send_cam(s, tag, data).await, None => bail!("akis yok") }
        }) => matches!(r, Ok(Ok(()))),
    };
    if !ok && let Some(mut s) = to.take() {
        let _ = s.reset(0u8.into());
    }
    ok
}

#[cfg(windows)]
pub async fn recv_cam(s: &mut RecvStream) -> Result<(u8, Vec<u8>)> {
    let mut b = read_block(s, MAX_CAM + 1).await?;
    if b.len() < 2 {
        bail!("bos kare");
    }
    let d = b.split_off(1);
    Ok((b[0], d))
}

pub async fn recv_frame(s: &mut RecvStream) -> Result<Video> {
    let mut b = read_block(s, MAX_FRAME).await?;
    if b.len() < 5 {
        bail!("bozuk kare");
    }
    let (mon, seq) = (b[0], u32::from_le_bytes(b[1..5].try_into()?));
    b.drain(..5);
    Ok((mon, seq, b))
}

const MAX_NICK: usize = 24;
const MAX_PC: usize = 16;

/// Yalnizca Latin harfleri ve rakam: Kiril "А" ile "A" ya da gorunmez harflerle taklit yapilamaz.
fn letters(s: &str, max: usize) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | 'ə' | 'Ə') || (('\u{c0}'..='\u{17f}').contains(&c) && c.is_alphabetic());
    let t: String = s.chars().filter(|c| *c == ' ' || ok(*c)).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect::<String>().trim().to_string()
}

/// Kullanicinin yazdigi takma ad.
pub fn clean_nick(s: &str) -> String {
    letters(s, MAX_NICK)
}

/// "Takma ad (PC adi)". Parantezi yalnizca program koyar.
pub fn full_name(nick: &str, pc: &str) -> String {
    let (nick, pc) = (clean_nick(nick), letters(pc, MAX_PC));
    let nick = if nick.is_empty() { "isimsiz".into() } else { nick };
    if pc.is_empty() { nick } else { format!("{nick} ({pc})") }
}

/// Aramada kullanilan sade hal: buyuk/kucuk harf ve Turkce harf farki gozetilmez ("ışık" ile "ISIK" aynidir).
pub fn plain(s: &str) -> String {
    s.chars().flat_map(|c| match c {
        'İ' | 'I' | 'ı' => 'i',
        'Ş' | 'ş' => 's',
        'Ğ' | 'ğ' => 'g',
        'Ü' | 'ü' => 'u',
        'Ö' | 'ö' => 'o',
        'Ç' | 'ç' => 'c',
        c => c,
    }.to_lowercase()).collect::<String>().trim().to_string()
}

/// Karsidan gelen isim: izin verilmeyen her sey atilir, bicim yeniden kurulur.
pub fn clean_name(s: &str) -> String {
    let (nick, pc) = s.trim_end().strip_suffix(')').and_then(|s| s.rsplit_once('(')).unwrap_or((s, ""));
    full_name(nick, pc)
}

pub fn nick_of(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

/// Goze ayni gorunen isimler ayni anahtari verir: "Ali", "ALİ", "AIi", "A.l i".
fn look_key(s: &str) -> String {
    let mut k = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        k.push(match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' | 'æ' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' | 'ð' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ə' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' => 'h',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'l' | 'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' | '1' => 'i',
            'ĵ' => 'j',
            'ķ' | 'ĸ' => 'k',
            'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' | 'ŋ' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'œ' | '0' => 'o',
            'þ' => 'p',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ſ' | 'ß' => 's',
            'ţ' | 'ť' | 'ŧ' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ŵ' => 'w',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            c if c.is_ascii_alphanumeric() || c == '(' => c,
            _ => continue,
        });
    }
    k
}

/// Takma adlar birbirine benziyor mu (PC adina bakilmaz)?
pub fn same_nick(a: &str, b: &str) -> bool {
    look_key(nick_of(a)) == look_key(nick_of(b))
}

/// Ayni isim listede varsa takma ada numara ekler: "Ali 2 (pc)".
pub fn unique_name(name: &str, used: &[String]) -> String {
    let used: Vec<String> = used.iter().map(|u| look_key(u)).collect();
    let (nick, pc) = name.split_at(nick_of(name).len());
    // Programin kendi sesi ya da oda sahibi gibi gorunen adlar kullanilmaz.
    let nick = if ["cemodesk", "cemotex", "sistem", "odasahibi", "sen"].iter().any(|r| look_key(r) == look_key(nick)) { "Misafir" } else { nick };
    let mut n = format!("{nick}{pc}");
    for i in 2.. {
        if !used.contains(&look_key(&n)) {
            break;
        }
        n = format!("{} {i}{pc}", nick.chars().take(MAX_NICK - 4).collect::<String>().trim_end());
    }
    n
}

/// Sohbet yazisi: tek satir, gorunmez ve yazi yonunu ceviren karakterler yok.
pub fn clean_text(s: &str) -> String {
    let bad = |c: char| c.is_control() || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    s.chars().filter(|c| !bad(*c)).take(MAX_CHAT).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Eski surum sondaki bayti gormez, yeni surum eskinin eksigini "bilmiyor" sayar.
    #[test]
    fn old_and_new_understand_each_other() {
        let m = ToViewer::Accepted { name: "Ali".into(), control: true, sound: false, clip: true, monitors: 2 };
        assert_eq!(postcard::from_bytes::<ToViewer>(&with_caps(&m).unwrap()).unwrap(), m);
        assert_eq!(split_caps::<ToViewer>(&with_caps(&m).unwrap()).unwrap(), (m.clone(), CAPS));
        assert_eq!(split_caps::<ToViewer>(&postcard::to_stdvec(&m).unwrap()).unwrap(), (m, 0));
        // Eski mesajlarin sirasi degisirse eski surumler yanlis anlar.
        assert_eq!((postcard::to_stdvec(&ToHost::AskRecord).unwrap(), postcard::to_stdvec(&ToHost::AskControl).unwrap()), (vec![16], vec![17]));
        assert_eq!((postcard::to_stdvec(&ToViewer::RecordNo).unwrap(), postcard::to_stdvec(&ToViewer::ControlNo).unwrap()), (vec![20], vec![21]));
    }

    #[test]
    fn lookalikes_are_caught() {
        for x in ["ALİ (b)", "AIi", "Al1 (c)", "A.l-i", "âlı"] {
            assert!(same_nick("Ali (a)", &clean_name(x)), "{x}");
        }
        assert!(!same_nick("Ali (a)", "Veli (a)"));
        let used = ["Ali (a)".to_string(), "Ali 2 (a)".into()];
        assert_eq!(unique_name("AIi (a)", &used), "AIi 3 (a)");
        assert_eq!(unique_name("Ali (b)", &used), "Ali (b)");
        assert_eq!(unique_name("Oda Sahibi (x)", &used), "Misafir (x)");
        let long = "a".repeat(MAX_NICK);
        assert_eq!(clean_name(&unique_name(&long, &[long.clone()])), format!("{} 2", "a".repeat(MAX_NICK - 4)));
    }
    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("Çağrı\n\u{202e}x"), "Çağrıx");
        assert_eq!(clean_name("\n\t"), "isimsiz");
        assert_eq!(clean_name(&"a".repeat(500)).len(), MAX_NICK);
        assert_eq!(clean_name("Deniz (evpc)"), "Deniz (evpc)");
        assert_eq!(clean_name("Ali (pc) (evpc)"), "Ali pc (evpc)"); // sahte parantez takma adda kalmaz
        assert_eq!(clean_name("(evpc)"), "isimsiz (evpc)");
        assert_eq!(clean_name("А\u{3164}Ali"), "Ali"); // Kiril A ve gorunmez harf
        let long = clean_name(&format!("{} ({})", "b ".repeat(90), "c".repeat(90)));
        assert_eq!(clean_name(&long), long);
        assert_eq!(clean_text(" se\u{202e}lam\n "), "selam");
        assert_eq!(clean_text(&"a".repeat(900)).len(), MAX_CHAT);
    }
}
