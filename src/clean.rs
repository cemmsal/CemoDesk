//! Mikrofon sesini temizler: hoparlorden geri gelen sesi (yanki) ve arka plan gurultusunu cikarir.
//! Hepsi bu bilgisayarda olur. Hoparlorden dinlenen ses yalnizca cikarma islemi icindir; kaydedilmez, gonderilmez.
use nnnoiseless::DenoiseState;
use sonora::{AudioProcessing, Config, StreamConfig, config::{EchoCanceller, MaxProcessingRate, Pipeline}};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}},
    time::Duration,
};

/// 48 kHz, 10 ms.
pub const STEP: usize = 480;
pub static ECHO: AtomicBool = AtomicBool::new(true);
pub static NOISE: AtomicBool = AtomicBool::new(true);

/// Hoparlorden su an cikan her sey: arkadaslarin sesi, oyun, muzik. Mikrofon acikken calisir.
pub struct Speaker { ring: Arc<Mutex<VecDeque<i16>>>, stop: Arc<AtomicBool>, alive: Arc<AtomicBool> }

impl Speaker {
    pub fn start() -> Self {
        let s = Self { ring: Default::default(), stop: Default::default(), alive: Default::default() };
        let (ring, stop, alive) = (s.ring.clone(), s.stop.clone(), s.alive.clone());
        std::thread::spawn(move || {
            crate::hw::com();
            while !stop.load(SeqCst) {
                let _ = crate::audio::speaker(&|| !stop.load(SeqCst), |d| {
                    let mut r = ring.lock().unwrap_or_else(|e| e.into_inner());
                    r.extend(d.iter().map(|s| *s as i16));
                    // Mikrofon okunmuyorsa birikmesin: eskisi artik ise yaramaz.
                    let over = r.len().saturating_sub(STEP * 20);
                    r.drain(..over);
                    alive.store(true, SeqCst);
                });
                alive.store(false, SeqCst);
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        s
    }
    /// Hoparlor dinlenebiliyor mu? Degilse yanki silinemez.
    pub fn alive(&self) -> bool {
        self.alive.load(SeqCst)
    }
    pub fn take(&self) -> Vec<i16> {
        self.ring.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
    }
}
impl Drop for Speaker {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
    }
}

pub struct Cleaner { echo: Option<AudioProcessing>, noise: Option<Box<DenoiseState<'static>>>, far: VecDeque<f32>, late: Vec<f32>, quiet: u8 }

impl Cleaner {
    pub fn new(echo: bool, noise: bool) -> Self {
        let mut c = Self { echo: None, noise: None, far: VecDeque::new(), late: vec![0.0; STEP], quiet: 0 };
        c.set(echo, noise);
        c
    }
    /// Ayar konusurken de degisebilir; degismeyen parca ogrendigini unutmaz.
    pub fn set(&mut self, echo: bool, noise: bool) {
        if self.echo.is_some() != echo {
            self.far.clear();
            self.late.fill(0.0);
            self.echo = echo.then(|| {
                let c = Config {
                    pipeline: Pipeline { maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz, ..Default::default() },
                    // Kendi alcak ses filtresi kapali: kuyrugu, konusma tusundan onceki sesi 80 ms daha tasiyordu. Opus ayni isi yapiyor.
                    echo_canceller: Some(EchoCanceller { enforce_high_pass_filtering: false, ..Default::default() }),
                    ..Default::default()
                };
                AudioProcessing::builder().config(c).capture_config(StreamConfig::new(48000, 1)).render_config(StreamConfig::new(48000, 1)).build()
            });
        }
        if self.noise.is_some() != noise {
            self.noise = noise.then(DenoiseState::new);
        }
    }
    /// Elde bekleyen mikrofon sesini unutur: konusma tusuna basilmadan onceki ses gonderilmesin.
    pub fn forget(&mut self) {
        self.late.fill(0.0);
        self.quiet = 2;
        if self.noise.is_some() {
            self.noise = Some(DenoiseState::new());
        }
    }
    /// Hoparlorden cikan ses, mikrofondaki yankisindan once verilir.
    pub fn hear(&mut self, d: &[i16]) {
        if self.echo.is_some() {
            self.far.extend(d.iter().map(|s| *s as f32 / 32768.0));
            let over = self.far.len().saturating_sub(STEP * 20);
            self.far.drain(..over);
        }
    }
    /// `d`: mikrofondan 10 ms, yerinde temizlenir. `left`: bununla birlikte elde bekleyen parca sayisi;
    /// birikmis hoparlor sesi onlara esit dagitilir ki ikisinin arasi acilmasin.
    /// Donen: konusma olasiligi; gurultu temizligi kapaliysa bilinmez.
    pub fn run(&mut self, d: &mut [i16], left: usize) -> Option<f32> {
        if let Some(a) = &mut self.echo {
            let (mut out, mut none) = ([0f32; STEP], [0f32; STEP]);
            for _ in 0..(self.far.len() / STEP).div_ceil(left.max(1)) {
                let far: Vec<f32> = self.far.drain(..STEP).collect();
                let _ = a.process_render_f32(&[&far], &mut [&mut none]);
            }
            // Mikrofon 10 ms bekletilir: hoparlor sesi azicik gec okunsa bile yankisindan once gelmis olur.
            let near = std::mem::replace(&mut self.late, d.iter().map(|s| *s as f32 / 32768.0).collect());
            if a.process_capture_f32(&[&near], &mut [&mut out]).is_ok() {
                d.iter_mut().zip(out).for_each(|(d, s)| *d = (s * 32768.0).clamp(-32768.0, 32767.0) as i16);
            }
        }
        // Yanki silicinin icinde kalan son parcalar; gurultu temizleyiciye de girmez, yoksa orada surer.
        if self.quiet > 0 {
            self.quiet -= 1;
            d.fill(0);
        }
        let n = self.noise.as_mut()?;
        let (from, mut out) = (d.iter().map(|s| *s as f32).collect::<Vec<_>>(), [0f32; STEP]);
        let p = n.process_frame(&mut out, &from);
        d.iter_mut().zip(out).for_each(|(d, s)| *d = s.clamp(-32768.0, 32767.0) as i16);
        Some(p)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    struct Dice(u64);
    impl Dice {
        fn roll(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        }
    }
    /// Konusmaya benzeyen yapay ses: ses teli titresimi, iki rezonans, heceler ve susmalar.
    pub fn speech(len: usize, pitch: f32, seed: u64) -> Vec<f32> {
        let (mut r, mut ph, mut env, mut goal, mut f, mut form) = (Dice(seed), 0f32, 0f32, 0f32, pitch, 700f32);
        (0..len).map(|i| {
            if i % 7200 == 0 {
                goal = if r.roll() > -0.4 { 0.6 + 0.4 * r.roll() } else { 0.0 };
                f = pitch * (1.0 + 0.15 * r.roll());
                form = 900.0 + 400.0 * r.roll();
            }
            env += (goal - env) * 0.0008;
            ph += f / 48000.0;
            let s: f32 = (1..28).map(|h| {
                let hz = f * h as f32;
                let g = 1.0 / (1.0 + ((hz - form) / 300.0).powi(2)) + 0.4 / (1.0 + ((hz - 2300.0) / 500.0).powi(2)) + 0.02;
                g * (std::f32::consts::TAU * ph * h as f32).sin()
            }).sum();
            (s * 0.12 + 0.01 * r.roll()) * env * 32768.0
        }).collect()
    }
    /// Odadan gecmis hali: gecikme ve sonen yansimalar.
    pub fn echo(far: &[f32], ms: usize) -> Vec<f32> {
        let mut r = Dice(5);
        let path: Vec<(usize, f32)> = (0..40).map(|k| (ms * 48 + k * 97, 0.35 * (-(k as f32) / 10.0).exp() * if k == 0 { 1.0 } else { r.roll() })).collect();
        (0..far.len()).map(|i| path.iter().filter(|p| i >= p.0).map(|p| far[i - p.0] * p.1).sum()).collect()
    }
    pub fn pcm(v: &[f32]) -> Vec<i16> {
        v.iter().map(|s| s.clamp(-32768.0, 32767.0) as i16).collect()
    }
    fn db(d: &[i16]) -> f32 {
        10.0 * (d.iter().map(|s| (*s as f32).powi(2)).sum::<f32>() / d.len().max(1) as f32 + 0.01).log10()
    }

    #[test]
    fn echo_goes_and_own_voice_stays() {
        const S: usize = 48000;
        let far = speech(S * 12, 120.0, 11);
        let me: Vec<f32> = speech(S * 12, 210.0, 77).into_iter().enumerate().map(|(i, s)| if i > S * 8 { s } else { 0.0 }).collect();
        // Bluetooth hoparlor gibi gec duyulan ses de olsun.
        for ms in [0, 40, 220] {
            let mic = pcm(&echo(&far, ms).iter().zip(&me).map(|(a, b)| a + b).collect::<Vec<_>>());
            let (mut c, mut out, far) = (Cleaner::new(true, false), mic.clone(), pcm(&far));
            // Gercekte oldugu gibi duzensiz, ikiser ucer parca gelsin.
            let (mut at, mut heard, mut n) = (0, 0, 0);
            while at < out.len() {
                n += 1;
                let k = [1, 3, 2, 2][n % 4].min((out.len() - at) / STEP);
                let to = (at + k * STEP + [0, STEP][n % 2]).min(far.len());
                c.hear(&far[heard..to]);
                heard = to;
                for i in 0..k {
                    assert!(c.run(&mut out[at + i * STEP..][..STEP], k - i).is_none());
                }
                at += k * STEP;
            }
            let (before, after) = (db(&mic[S * 3..S * 8]), db(&out[S * 3..S * 8]));
            println!("{ms} ms: yanki {before:.0} -> {after:.0} dB");
            assert!(before - after > 25.0, "{ms} ms: yanki {before:.0} -> {after:.0} dB");
            let (said, kept) = (db(&pcm(&me)[S * 9..]), db(&out[S * 9..]));
            assert!((said - kept).abs() < 8.0, "{ms} ms: kendi sesim {said:.0} -> {kept:.0} dB");
        }
    }

    /// Gercek bir konusma kaydi (CEMO_WAV: 48 kHz, tek kanal, 16 bit) temizlikten sag cikmali: kelimeler kisilmaz, kapi acik kalir.
    #[test]
    #[ignore]
    fn recorded_speech_survives() {
        let b = std::fs::read(std::env::var("CEMO_WAV").unwrap()).unwrap();
        let raw: Vec<i16> = b[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let (mut c, mut d) = (Cleaner::new(true, true), raw.clone());
        d.truncate(raw.len() / STEP * STEP);
        let p: Vec<f32> = d.chunks_exact_mut(STEP).map(|d| { c.hear(&[0; STEP]); c.run(d, 1).unwrap() }).collect();
        // Konusulan parcalar: kaydin en yuksek parcasindan en fazla 25 dB asagisi.
        let top = raw.chunks_exact(STEP).map(db).fold(0.0, f32::max);
        let loud: Vec<usize> = (100..p.len() - 1).filter(|i| db(&raw[i * STEP..][..STEP]) > top - 25.0).collect();
        let lost: f32 = loud.iter().map(|i| db(&raw[i * STEP..][..STEP]) - db(&d[(i + 1) * STEP..][..STEP])).sum::<f32>() / loud.len() as f32;
        let open = loud.iter().filter(|i| p[**i + 1] > 0.5 || p[**i] > 0.5).count() as f32 / loud.len() as f32;
        println!("parca {} | ortalama kisilma {lost:.1} dB | konusma sayilan %{:.0}", loud.len(), open * 100.0);
        assert!(lost < 4.0 && open > 0.85);
    }

    #[test]
    fn steady_noise_is_lowered_and_settings_switch_live() {
        let mut r = Dice(3);
        let fan: Vec<f32> = (0..48000 * 3).map(|_| r.roll() * 900.0).collect();
        let (mut c, mut d) = (Cleaner::new(false, true), pcm(&fan));
        let p: Vec<f32> = d.chunks_exact_mut(STEP).map(|d| c.run(d, 1).unwrap()).collect();
        assert!(db(&pcm(&fan)[96000..]) - db(&d[96000..]) > 12.0, "gurultu azalmadi");
        assert!(p[150..].iter().all(|p| *p < 0.5), "gurultu konusma sanildi");
        c.set(true, false);
        c.hear(&[0; STEP * 40]);
        assert!(c.far.len() <= STEP * 20 && c.run(&mut [5; STEP], 1).is_none());
        c.set(false, false);
        let mut same = [1234; STEP];
        assert!(c.run(&mut same, 1).is_none() && same == [1234; STEP] && c.far.is_empty());
    }
}
