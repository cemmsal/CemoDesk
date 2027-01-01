//! Gelen sesi siraya koyma ve ses duzeyi. PC ile telefon ayni dosyayi kullanir.
use std::collections::BTreeMap;

/// 48 kHz, 20 ms.
pub const FRAME: usize = 960;
/// Yuzde -> kazanc. Kulak ses duzeyini dogrusal duymaz; kare egrisi surguyu dogal hissettirir.
pub fn gain(percent: u8) -> f32 {
    let v = percent.min(100) as f32 / 100.0;
    v * v
}

/// Duzeyi paket boyunca yavasca degistirir ki surgu oynarken citirti olmasin.
pub fn fade(pcm: &mut [u16], from: f32, to: f32) {
    if from == 1.0 && to == 1.0 {
        return;
    }
    let n = (pcm.len() / 2).max(1) as f32;
    for (i, s) in pcm.iter_mut().enumerate() {
        let k = from + (to - from) * ((i / 2) as f32 / n);
        *s = (*s as i16 as f32 * k).round() as i16 as u16;
    }
}
/// Bir ses paketinin en buyuk hali (sira no + Opus).
pub const MAX_PACKET: usize = 1000;

/// Gelen paketleri siraya koyar; gec kalani atar, eksigi doldurur, birikeni kirpar.
#[derive(Default)]
pub struct Jitter {
    pub(crate) q: BTreeMap<u32, Vec<u8>>,
    next: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub enum Piece { Data(Vec<u8>), Lost, Wait }

impl Jitter {
    const START: usize = 3;
    pub const MAX: usize = 10;
    pub fn push(&mut self, seq: u32, data: Vec<u8>) {
        if let Some(n) = self.next {
            if seq < n && n - seq < 500 {
                return; // gec kaldi
            }
            if seq < n || seq - n > 500 {
                // Karsi taraf bastan basladi.
                self.q.clear();
                self.next = None;
            }
        }
        self.q.insert(seq, data);
        if self.q.len() > Self::MAX {
            while self.q.len() > Self::START {
                self.q.pop_first();
            }
            self.next = self.q.keys().next().copied();
        }
    }
    pub fn pop(&mut self) -> Piece {
        let Some(n) = self.next else {
            if self.q.len() < Self::START {
                return Piece::Wait;
            }
            self.next = self.q.keys().next().copied();
            return self.pop();
        };
        if let Some(d) = self.q.remove(&n) {
            self.next = Some(n.wrapping_add(1));
            return Piece::Data(d);
        }
        match self.q.keys().next() {
            // Kisa bosluk: kayip paket. Uzun bosluk: karsida sessizlik vardi.
            Some(k) if k - n <= 3 => {
                self.next = Some(n.wrapping_add(1));
                Piece::Lost
            }
            _ => {
                self.next = None;
                Piece::Wait
            }
        }
    }
}
