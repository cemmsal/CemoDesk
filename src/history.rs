//! Baglanti gecmisi: kim, ne zaman, hangi izinle. Yalnizca bu PC'de durur, kimseye gonderilmez.
//! Odalar yazilmaz: tek kullanimliktir, iz birakmaz.
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, io::Write, path::PathBuf, sync::Mutex, time::{Duration, Instant}};

const KEEP: usize = 300;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line { pub at: String, pub who: String, pub id: String, pub what: String }

/// (satirlar, son yazma, dosyadaki satir sayisi)
pub struct Log { path: PathBuf, st: Mutex<(VecDeque<Line>, Option<Instant>, usize)> }

pub fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}.{:02}.{} {:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute)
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
                    if v.len() > KEEP {
                        v.pop_front();
                    }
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
        let _ = std::fs::write(&tmp, all).and_then(|_| std::fs::rename(&tmp, path));
        v.len()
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
        if s.0.len() > KEEP {
            s.0.pop_front();
        }
        s.2 += 1;
        if s.2 > KEEP * 2 {
            s.2 = Self::rewrite(&self.path, &s.0);
        }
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
