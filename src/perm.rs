//! Arkadas basina yetki. Isme ya da numaraya degil, cihazin degismeyen kimligine baglidir.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Her baglantida ekranda onay sorulur.
    #[default]
    Ask,
    /// Sorulmadan kabul edilir. Yalnizca bu PC'nin sahibi acar.
    Auto,
    Block,
}

/// Ekranimin videosunu kaydedebilir mi? Sirasi: soldan saga daha cok izin.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Debug, Default)]
pub enum Rec {
    Never,
    /// Kaydetmek isteyince bana sorulur, izin o baglantiyla biter.
    #[default]
    Ask,
    Allow,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct Perm {
    pub mode: Mode,
    pub control: bool,
    pub clip: bool,
    pub sound: bool,
    pub record: Rec,
}

impl Default for Perm {
    fn default() -> Self {
        Self { mode: Mode::Ask, control: true, clip: true, sound: false, record: Rec::Ask }
    }
}

impl Perm {
    /// `own`: bu kisinin ozel sifresi var.
    pub fn summary(&self, own: bool) -> String {
        let mut t = match self.mode {
            Mode::Block => return "Engelli".into(),
            Mode::Ask if own => "Özel şifreli".to_string(),
            Mode::Ask => "Sorulur".to_string(),
            Mode::Auto => "Otomatik".to_string(),
        };
        if !self.control {
            t += " · sadece izler";
        }
        t
    }
}

#[derive(Clone, Default)]
pub struct Known {
    pub name: String,
    pub perm: Perm,
    /// Sorulmadan girebilecegi ozel sifre. Varsa genel sifre bu kiside gecmez.
    pub pass: Option<String>,
}

/// Bir oturumda verilen izinler.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Grant { pub control: bool, pub clip: bool, pub sound: bool, pub record: bool }

impl Grant {
    pub fn of(p: Perm) -> Self {
        Self { control: p.control, clip: p.clip, sound: p.sound, record: p.record == Rec::Allow }
    }
    pub fn cap(self, p: Perm) -> Self {
        Self { control: self.control && p.control, clip: self.clip && p.clip, sound: self.sound && p.sound, record: self.record && p.record != Rec::Never }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_settings_and_caps() {
        // Eski surumun ayarinda yetki yok: sorulur, ses kapali.
        let p: Perm = serde_json::from_str("{}").unwrap();
        assert_eq!((p.mode, p.control, p.clip, p.sound, p.record), (Mode::Ask, true, true, false, Rec::Ask));
        // Sorulacaksa kendiliginden verilmez; verilmis tek seferlik izni yalnizca "asla" geri alir.
        for (r, own, kept) in [(Rec::Never, false, false), (Rec::Ask, false, true), (Rec::Allow, true, true)] {
            let p = Perm { record: r, ..p };
            assert_eq!((Grant::of(p).record, Grant { record: true, ..Grant::of(p) }.cap(p).record), (own, kept));
        }
        for i in 0..64u8 {
            let b = |n: u8| i >> n & 1 == 1;
            let g = Grant { control: b(0), clip: b(1), sound: b(2), record: false };
            let p = Perm { mode: Mode::Ask, control: b(3), clip: b(4), sound: b(5), record: Rec::Ask };
            let c = g.cap(p);
            assert_eq!((c.control, c.clip, c.sound), (b(0) && b(3), b(1) && b(4), b(2) && b(5)));
        }
    }
}
