//! Gunluk: kim, ne zaman, hangi izinle baglandi; odada kim girdi, cikti, hangi izni aldi.
//! Yalnizca bu PC'de durur, kimseye gonderilmez. Sohbet ve konusma yazilmaz.
//! En yeni KEEP satir tutulur: dosya birkac yuz KB'yi gecmez.
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, io::Write, path::PathBuf, sync::Mutex, time::{Duration, Instant}};

const KEEP: usize = 1000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line { pub at: String, pub who: String, pub id: String, pub what: String }

/// (satirlar, son yazma, dosyadaki satir sayisi)
pub struct Log { path: PathBuf, st: Mutex<(VecDeque<Line>, Option<Instant>, usize)> }

pub fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}.{:02}.{} {:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute)
}

/// Sohbet satirinin geldigi an, bu bilgisayarin saatiyle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct At { day: (u16, u16, u16), min: u16 }
impl At {
    pub fn now() -> Self {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        Self { day: (t.wYear, t.wMonth, t.wDay), min: t.wHour * 60 + t.wMinute }
    }
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.min / 60, self.min % 60)
    }
    pub fn date(&self) -> String {
        const MONTH: [&str; 12] = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];
        let (y, m, d) = self.day;
        format!("{d} {} {y}", MONTH.get(usize::from(m).wrapping_sub(1)).unwrap_or(&""))
    }
    pub fn same_day(&self, o: &Self) -> bool {
        self.day == o.day
    }
    #[cfg(test)]
    pub fn of(day: (u16, u16, u16), h: u16, m: u16) -> Self {
        Self { day, min: h * 60 + m }
    }
}

/// Klasor adinda kullanilabilen, siralanan tarih.
pub fn stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}-{:02}-{:02} {:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

pub fn lasted(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} sn"),
        s @ 60..3600 => format!("{} dk", s / 60),
        s => format!("{} sa {} dk", s / 3600, s % 3600 / 60),
    }
}

/// Yer acarken kimin payindan alinacak: onaylanmamis yabancilarin denemeleri tek pay sayilir.
fn share(l: &Line) -> &str {
    if l.what.contains("istedi") || l.what.contains("denedi") { "kapi" } else { &l.id }
}

/// Siniri asinca en cok yer kaplayanin, once de tekrar eden satiri silinir:
/// biri gunlugu doldurup kendisinin ya da baskasinin izini sildiremez.
fn trim(v: &mut VecDeque<Line>) {
    use std::collections::HashMap;
    while v.len() > KEEP {
        let mut n = HashMap::<&str, usize>::new();
        v.iter().for_each(|l| *n.entry(share(l)).or_default() += 1);
        let i = match n.into_iter().max_by_key(|x| x.1) {
            Some((who, c)) if c > KEEP / 4 => {
                let mut same = HashMap::<&str, usize>::new();
                v.iter().filter(|l| share(l) == who).for_each(|l| *same.entry(l.what.as_str()).or_default() += 1);
                v.iter().position(|l| share(l) == who && same[l.what.as_str()] > 3).or_else(|| v.iter().position(|l| share(l) == who))
            }
            _ => None,
        };
        v.remove(i.unwrap_or(0));
    }
}

impl Log {
    pub fn open(path: PathBuf) -> Self {
        use std::io::{BufRead, BufReader, Read};
        let (mut v, mut n) = (VecDeque::new(), 0);
        if let Ok(f) = std::fs::File::open(&path) {
            // Dosya disaridan sisirilmis olsa da bellek sinirli kalir.
            for l in BufReader::new(f.take(4 << 20)).split(b'\n').map_while(Result::ok) {
                n += 1;
                // Yarim kalmis satir digerlerini goturmesin.
                if let Ok(l) = serde_json::from_slice::<Line>(&l) {
                    v.push_back(l);
                    trim(&mut v);
                }
            }
        }
        if n > KEEP {
            n = Self::rewrite(&path, &v);
        }
        Self { path, st: Mutex::new((v, None, n)) }
    }

    fn rewrite(path: &PathBuf, v: &VecDeque<Line>) -> usize {
        let all: String = v.iter().filter_map(|l| serde_json::to_string(l).ok()).map(|l| l + "\n").collect();
        let tmp = path.with_extension("tmp");
        match std::fs::write(&tmp, all).and_then(|_| std::fs::rename(&tmp, path)) {
            Ok(()) => v.len(),
            Err(_) => KEEP * 2 - 20, // az sonra yeniden denenir
        }
    }

    pub fn add(&self, who: &str, id: &str, what: String) {
        let mut s = self.st.lock().unwrap_or_else(|e| e.into_inner());
        // Ayni kisi ayni seyi ust uste denerse dosya sismesin.
        let again = s.0.back().is_some_and(|l| l.id == id && l.what == what) && s.1.is_some_and(|t| t.elapsed() < Duration::from_secs(60));
        s.1 = Some(Instant::now());
        if again {
            return;
        }
        let l = Line { at: now(), who: who.into(), id: id.into(), what };
        if let Ok(j) = serde_json::to_string(&l) {
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f| f.write_all((j + "\n").as_bytes()));
        }
        s.0.push_back(l);
        trim(&mut s.0);
        s.2 += 1;
        if s.2 > KEEP * 2 {
            s.2 = Self::rewrite(&self.path, &s.0);
        }
    }

    /// Kopyalanip saklanabilen duz metin, en eski en basta. Kimlik, ayni adli iki kisiyi ayirir.
    pub fn text(&self) -> String {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).0.iter()
            .map(|l| format!("{}  {} [{}]  {}\r\n", l.at, l.who, l.id.chars().take(8).collect::<String>(), l.what)).collect()
    }

    /// En yeni en basta.
    pub fn lines(&self) -> Vec<Line> {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).0.iter().rev().cloned().collect()
    }

    pub fn clear(&self) -> std::io::Result<()> {
        let mut s = self.st.lock().unwrap_or_else(|e| e.into_inner());
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        *s = Default::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_time_reads_well() {
        let a = At::of((2027, 1, 2), 9, 5);
        assert_eq!((a.clock(), a.date()), ("09:05".to_string(), "2 Ocak 2027".to_string()));
        assert!(a.same_day(&At::of((2027, 1, 2), 23, 59)) && !a.same_day(&At::of((2027, 1, 3), 9, 5)));
        assert!(!At::now().date().contains("  "));
    }

    #[test]
    fn flood_cannot_erase_traces() {
        let p = std::env::temp_dir().join(format!("cemodesk-sel-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let l = Log::open(p.clone());
        l.add("Ali", "a", "Bağlandı".into());
        l.add("Veli", "v", "Kontrol verildi".into());
        // Odadaki Veli acip kapatarak, disaridakiler her seferinde baska kimlikle deneyerek doldurmaya calisir.
        for i in 0..KEEP {
            l.add("Veli", "v", if i % 2 == 0 { "Mikrofonunu açtı" } else { "Mikrofonunu kapattı" }.into());
            l.add("X", &format!("x{i}"), "Bağlanmak istedi, vazgeçti".into());
        }
        let has = |l: &Log, w: &str| l.lines().iter().any(|x| x.what == w);
        assert!(has(&l, "Bağlandı") && has(&l, "Kontrol verildi") && l.lines().len() == KEEP);
        let l = Log::open(p.clone());
        assert!(has(&l, "Bağlandı") && has(&l, "Kontrol verildi") && l.lines().len() == KEEP);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn keeps_newest_and_survives_damage() {
        let p = std::env::temp_dir().join(format!("cemotex-gecmis-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let l = Log::open(p.clone());
        l.add("Mert", "a", "Sana bağlandı".into());
        l.add("Mert", "a", "Sana bağlandı".into());
        assert_eq!(l.lines().len(), 1, "tekrar yazilmaz");
        for i in 0..KEEP + 20 {
            l.add("Mert", "a", format!("{i}"));
        }
        for i in 0..KEEP * 2 {
            l.add("Mert", "b", format!("{i}"));
        }
        assert!(std::fs::read_to_string(&p).unwrap().lines().count() <= KEEP * 2, "dosya buyumeye devam etti");
        for i in 0..KEEP + 20 {
            l.add("Mert", "a", format!("{i}"));
        }
        std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(b"{\"at\":\"yarim").unwrap();
        let l = Log::open(p.clone());
        assert_eq!((l.lines().len(), l.lines()[0].what.clone()), (KEEP, (KEEP + 19).to_string()));
        assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), KEEP);
        l.clear().unwrap();
        assert!(l.lines().is_empty() && !p.exists() && Log::open(p).lines().is_empty());
        assert_eq!((lasted(Duration::from_secs(59)), lasted(Duration::from_secs(3700))), ("59 sn".into(), "1 sa 1 dk".into()));
    }
}
