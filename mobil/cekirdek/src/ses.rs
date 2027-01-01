//! Bilgisayarin sesi: ag parcacigi `koy`ar, telefonun ses parcacigi `cek`er. Gelmeyen yer sessizlik olur.
use crate::jitter::*;
use opusic_c::{Channels, Decoder, SampleRate};
use std::sync::{Mutex, MutexGuard, atomic::{AtomicBool, AtomicU8, Ordering::SeqCst}};

struct Calan { dec: Option<Decoder>, pcm: [u16; FRAME * 2], yer: usize, duzey: f32 }

pub struct Hoparlor {
    jit: Mutex<Jitter>,
    calan: Mutex<Calan>,
    /// Kullanici sesi acik tutuyor; PC sesini paylasiyor; uygulama ekranda. Ucu birden gerekir.
    acik: AtomicBool,
    izinli: AtomicBool,
    onde: AtomicBool,
    duzey: AtomicU8,
}

fn cozucu() -> Option<Decoder> {
    Decoder::new(Channels::Stereo, SampleRate::Hz48000).ok()
}

/// Telefonun ses parcacigi uyutulmaz: ag parcacigi kilidi yalnizca bir an tutar, olmazsa bu sefer sessiz gecilir.
fn hemen<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    for _ in 0..200 {
        match m.try_lock() {
            Ok(g) => return Some(g),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(_) => std::hint::spin_loop(),
        }
    }
    None
}

fn kilit<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Default for Hoparlor {
    fn default() -> Self {
        Self { jit: Default::default(), calan: Mutex::new(Calan { dec: cozucu(), pcm: [0; FRAME * 2], yer: FRAME * 2, duzey: 1.0 }), acik: true.into(), izinli: false.into(), onde: true.into(), duzey: 100.into() }
    }
}

impl Hoparlor {
    /// Yeni baglanti ya da sustuktan sonra: eskiden kalan calinmaz.
    pub fn bosalt(&self) {
        let (dec, duzey) = (cozucu(), gain(self.duzey.load(SeqCst)));
        let mut c = kilit(&self.calan);
        *kilit(&self.jit) = Jitter::default();
        (c.dec, c.yer, c.duzey) = (dec, FRAME * 2, duzey);
    }
    pub fn calar(&self) -> bool {
        self.istenir() && self.izinli.load(SeqCst)
    }
    /// PC sesi gondersin mi? Izni PC bilir, o yuzden sorulmaz.
    pub fn istenir(&self) -> bool {
        self.acik.load(SeqCst) && self.onde.load(SeqCst) && self.duzey.load(SeqCst) > 0
    }
    /// Once isaret, sonra bosaltma: isaretten sonra koyulan olmaz, oncekiler silinir.
    pub fn ac(&self, b: bool) { self.acik.store(b, SeqCst); self.bosalt(); }
    /// Sifir, kapali demektir. Donen: acildi ya da kapandi, PC'ye soylenmeli.
    pub fn kis(&self, n: u8) -> bool {
        let n = n.min(100);
        let once = self.duzey.swap(n, SeqCst);
        let degisti = (once == 0) != (n == 0);
        if degisti {
            self.bosalt();
        }
        degisti
    }
    pub fn izin(&self, b: bool) { self.izinli.store(b, SeqCst); self.bosalt(); }
    pub fn one(&self, b: bool) { self.onde.store(b, SeqCst); self.bosalt(); }
    pub fn koy(&self, sira: u32, d: &[u8]) {
        let mut j = kilit(&self.jit);
        if self.calar() {
            j.push(sira, d.to_vec());
        }
    }
    /// Stereo 48 kHz. Donen: icinde ses var mi.
    pub fn cek(&self, out: &mut [i16]) -> bool {
        out.fill(0);
        let Some(mut c) = hemen(&self.calan) else { return false };
        let (mut n, mut var) = (0, false);
        while n < out.len() && self.calar() {
            if c.yer >= c.pcm.len() {
                let Some(mut j) = hemen(&self.jit) else { break };
                let p = match j.pop() {
                    Piece::Wait => break,
                    Piece::Data(d) => d,
                    Piece::Lost => vec![],
                };
                drop(j);
                let c = &mut *c;
                let tamam = c.dec.as_mut().is_some_and(|d| matches!(d.decode_to_slice(&p, &mut c.pcm, false), Ok(FRAME)));
                if !tamam {
                    c.pcm.fill(0);
                }
                let yeni = gain(self.duzey.load(SeqCst));
                fade(&mut c.pcm, c.duzey, yeni);
                (c.duzey, c.yer) = (yeni, 0);
            }
            let k = (out.len() - n).min(c.pcm.len() - c.yer);
            for (o, s) in out[n..n + k].iter_mut().zip(&c.pcm[c.yer..]) {
                *o = *s as i16;
            }
            (n, c.yer, var) = (n + k, c.yer + k, true);
        }
        var
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opusic_c::{Application, Encoder};

    /// PC'nin paketleri calinir; bozuk paket, kapatma ve kisma ses parcacigini durdurmaz.
    #[test]
    fn sound_plays_and_survives_junk() {
        let mut e = Encoder::new(Channels::Stereo, SampleRate::Hz48000, Application::Audio).unwrap();
        let mut t = 0f32;
        let mut paket = || {
            let pcm: Vec<u16> = (0..FRAME).flat_map(|_| { t += 1.0; let v = ((t * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 9000.0) as i16 as u16; [v, v] }).collect();
            let mut b = vec![0u8; MAX_PACKET];
            let n = e.encode_to_slice(&pcm, &mut b).unwrap();
            b.truncate(n);
            b
        };
        let h = Hoparlor::default();
        h.koy(0, &paket());
        assert!(kilit(&h.jit).q.is_empty(), "paylasilmayan ses alindi");
        h.izin(true);
        let mut o = [0i16; 2 * 441]; // telefonun istedigi boy 20 ms'in kati degil
        assert!(!h.cek(&mut o) && o.iter().all(|s| *s == 0));
        let guc = |o: &[i16]| o.iter().map(|s| (*s as f64).powi(2)).sum::<f64>().sqrt() / (o.len() as f64).sqrt();
        for i in 0..8 { h.koy(i, &paket()); }
        let mut son = 0.0;
        for _ in 0..12 { assert!(h.cek(&mut o)); son = guc(&o); }
        assert!((4000.0..9000.0).contains(&son), "{son}");
        assert!(!h.kis(1));
        for i in 8..16 { h.koy(i, &paket()); }
        while h.cek(&mut o) { son = guc(&o); }
        assert!(son < 200.0, "kisilmadi: {son}");
        assert!(!h.kis(100));
        for i in 16..30 { h.koy(i, &[255; 40]); h.koy(i + 1000, &[]); h.cek(&mut o); }
        // Arka plana gecince, PC kapatinca ya da susturunca elde kalan ses de calinmaz.
        for k in [Hoparlor::one, Hoparlor::izin, Hoparlor::ac] {
            k(&h, true);
            for i in 0..6 { h.koy(i, &paket()); }
            assert!(h.cek(&mut o));
            k(&h, false);
            h.koy(6, &paket());
            assert!(!h.cek(&mut o) && o.iter().all(|s| *s == 0) && kilit(&h.jit).q.is_empty());
            k(&h, true);
            assert!(!h.cek(&mut o));
        }
        // Duzey sifirken ses alinmaz, yukseltince birikmis eski ses calmaz.
        for i in 0..6 { h.koy(i, &paket()); }
        assert!(h.cek(&mut o) && h.kis(0) && !h.istenir());
        h.koy(6, &paket());
        assert!(!h.cek(&mut o) && o.iter().all(|s| *s == 0) && kilit(&h.jit).q.is_empty());
        assert!(h.kis(100) && h.istenir() && !h.cek(&mut o));
    }
}
