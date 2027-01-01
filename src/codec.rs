//! H.264 sikistirma / acma.
use crate::capture::Capturer;
use anyhow::{Result, anyhow};
use openh264::{OpenH264API, encoder::*, formats::*};

pub const FPS: f32 = 30.0;
pub const RELAY_FPS: f32 = 8.0;
pub const MIN_BPS: u32 = 120_000;
pub const MAX_BPS: u32 = 10_000_000;
pub const START_BPS: u32 = 4_000_000;
/// Ortak aktarma sunucusu yaklasik 300 kbit/sn veriyor (relay_speed testi, 31.12.2026).
pub const RELAY_BPS: u32 = 220_000;
pub const RELAY_MAX_BPS: u32 = 260_000;

pub struct Enc {
    enc: Encoder,
    yuv: Option<(usize, usize, YUVBuffer)>,
    bps: u32,
    start: std::time::Instant,
}

impl Enc {
    /// `motion`: oyun/video. Ekran modu yaziyi net tutar ama yogun harekette kare atlar
    /// (compare_game: 1080p'de 4 kare/sn'ye karsi 22).
    pub fn new(bps: u32, fps: f32, motion: bool) -> Result<Self> {
        Self::with(bps, fps, if motion { UsageType::CameraVideoRealTime } else { UsageType::ScreenContentRealTime })
    }

    fn with(bps: u32, fps: f32, usage: UsageType) -> Result<Self> {
        let cfg = EncoderConfig::new()
            .usage_type(usage)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(bps))
            .max_frame_rate(FrameRate::from_hz(fps))
            .complexity(Complexity::Low)
            .adaptive_quantization(false)
            .background_detection(false)
            // Bit hizi siniri ancak kare atlama acikken tutar; atlanan kare bos doner.
            .skip_frames(true);
        Ok(Self { enc: Encoder::with_api_config(OpenH264API::from_source(), cfg)?, yuv: None, bps, start: std::time::Instant::now() })
    }

    /// `bgra` sikisik (stride = w*4), w ve h cift olmali.
    pub fn encode(&mut self, bgra: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
        if !matches!(&self.yuv, Some((a, b, _)) if (*a, *b) == (w, h)) {
            self.yuv = Some((w, h, YUVBuffer::new(w, h)));
        }
        let yuv = &mut self.yuv.as_mut().ok_or_else(|| anyhow!("yuv"))?.2;
        yuv.read_rgb8(BgraSliceU8::new(bgra, (w, h)));
        let mut out = Vec::new();
        let ts = self.start.elapsed().as_millis() as u64;
        self.enc.encode_at(yuv, openh264::Timestamp::from_millis(ts))?.write_vec(&mut out);
        Ok(out)
    }

    pub fn keyframe(&mut self) {
        self.enc.force_intra_frame();
    }

    pub fn bitrate(&self) -> u32 {
        self.bps
    }

    pub fn set_bitrate(&mut self, bps: u32) {
        let bps = bps.clamp(MIN_BPS, MAX_BPS);
        if bps == self.bps {
            return;
        }
        self.bps = bps;
        use openh264_sys2 as sys;
        let mut info = sys::SBitrateInfo { iLayer: sys::SPATIAL_LAYER_ALL, iBitrate: bps as i32 };
        // Once ust sinir, sonra hedef: hedef ust siniri gecemez. Azaltirken sira ters.
        unsafe {
            let raw = self.enc.raw_api();
            let p = (&raw mut info).cast();
            raw.set_option(sys::ENCODER_OPTION_MAX_BITRATE, p);
            raw.set_option(sys::ENCODER_OPTION_BITRATE, p);
            raw.set_option(sys::ENCODER_OPTION_MAX_BITRATE, p);
        }
    }
}

/// Ekran karti varsa onunla, yoksa islemciyle sikistirir.
pub enum AnyEnc {
    Soft(Enc),
    Hw { enc: crate::hw::HwEnc, route: Option<crate::gpu::Route>, bps: u32, applied: u32 },
}

pub const HW_MAX_BPS: u32 = 16_000_000;
/// Yayin modu: yalnizca izleyen birine.
pub const WATCH_MAX_BPS: u32 = 30_000_000;

impl AnyEnc {
    #[cfg(test)]
    pub fn hw(w: usize, h: usize, bps: u32, fps: f32) -> Result<Self> {
        Ok(Self::Hw { enc: crate::hw::HwEnc::new(w, h, bps, fps as u32)?, route: None, bps, applied: bps })
    }
    /// Bu yakalamaya en uygun ekran karti kodlayicisi (bkz. gpu::open).
    pub fn open(c: &Capturer, bps: u32, fps: f32) -> Result<Self> {
        let (enc, route) = match c.shot() {
            Some(s) => crate::gpu::open(s, c.w, c.h, bps, fps as u32)?,
            None => (crate::hw::HwEnc::new(c.w, c.h, bps, fps as u32)?, None),
        };
        Ok(Self::Hw { enc, route, bps, applied: bps })
    }
    /// Son yakalanan kareyi sikistirir; mumkunse kare karttan cikmaz.
    pub fn encode_shot(&mut self, c: &mut Capturer) -> Result<Vec<u8>> {
        if let (Self::Hw { enc, route: Some(r), .. }, Some(s)) = (&mut *self, c.shot()) {
            return r.encode(enc, s);
        }
        let (w, h) = (c.w, c.h);
        self.encode(c.pixels()?, w, h)
    }
    /// Dosyaya yazilacak video icin BT.709 renk. false: bu yol yalnizca BT.601 veriyor.
    pub fn hd(&self) -> bool {
        if let Self::Hw { route: Some(r), .. } = self {
            r.hd();
            return true;
        }
        false
    }
    pub fn is_hw(&self) -> bool {
        matches!(self, Self::Hw { .. })
    }
    pub fn encode(&mut self, bgra: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
        match self {
            Self::Soft(e) => e.encode(bgra, w, h),
            Self::Hw { enc, .. } => enc.encode(bgra),
        }
    }
    /// `encode` ile ayni anda gelen, sirasi bozulmadan gonderilecek diger kareler.
    pub fn more(&mut self) -> Option<Vec<u8>> {
        match self {
            Self::Soft(_) => None,
            Self::Hw { enc, .. } => enc.more(),
        }
    }
    pub fn keyframe(&mut self) {
        match self {
            Self::Soft(e) => e.keyframe(),
            Self::Hw { enc, .. } => enc.keyframe(),
        }
    }
    pub fn bitrate(&self) -> u32 {
        match self {
            Self::Soft(e) => e.bitrate(),
            Self::Hw { bps, .. } => *bps,
        }
    }
    /// false: surucu calisirken degistiremiyor ve fark buyudu, kodlayici yeniden acilmali.
    pub fn set_bitrate(&mut self, v: u32) -> bool {
        match self {
            Self::Soft(e) => e.set_bitrate(v),
            Self::Hw { enc, bps, applied, .. } => {
                *bps = v.clamp(MIN_BPS, WATCH_MAX_BPS);
                if *bps == *applied {
                    return true;
                }
                if !enc.set_bitrate(*bps) {
                    let k = *bps as f32 / *applied as f32;
                    return (0.7..1.5).contains(&k);
                }
                *applied = *bps;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dec::Dec;
    use std::time::Instant;

    fn picture(w: usize, h: usize, t: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let p = &mut v[(y * w + x) * 4..][..4];
                let text = ((x + t * 4) / 3 * 7 + y / 5 * 13) % 11 < 3 && y > h / 3;
                p.copy_from_slice(&if text { [20, 20, 20, 255] } else { [(x * 200 / w) as u8, 120, (y * 200 / h) as u8, 255] });
            }
        }
        v
    }

    /// iPhone uygulamasinin cozucu denemesi icin ornek kareler: [uzunluk u32][kare]... CEMO_KLIP = yazilacak dosya.
    #[test]
    #[ignore]
    fn write_sample_clip() {
        let (w, h) = (640, 360);
        let (mut e, mut out) = (Enc::new(1_500_000, 30.0, true).unwrap(), Vec::new());
        for t in 0..40 {
            let b = e.encode(&picture(w, h, t), w, h).unwrap();
            if !b.is_empty() {
                out.extend((b.len() as u32).to_le_bytes());
                out.extend(b);
            }
            std::thread::sleep(std::time::Duration::from_millis(33));
        }
        std::fs::write(std::env::var("CEMO_KLIP").unwrap(), out).unwrap();
    }

    #[test]
    fn roundtrip_1080p() {
        let (w, h) = (1920, 1080);
        let (mut e, mut d) = (Enc::new(START_BPS, FPS, false).unwrap(), Dec::new().unwrap());
        let (mut te, mut td, mut bytes) = (0.0, 0.0, 0);
        let n = 60;
        let mut last = None;
        for t in 0..n {
            let p = picture(w, h, t.min(40));
            let a = Instant::now();
            let b = e.encode(&p, w, h).unwrap();
            te += a.elapsed().as_secs_f64();
            bytes += b.len();
            let a = Instant::now();
            if let Some(o) = d.decode(&b).unwrap() {
                last = Some((o, p));
            }
            td += a.elapsed().as_secs_f64();
        }
        let ((ow, oh, o), p) = last.expect("kare cozulemedi");
        assert_eq!((ow, oh), (w, h));
        // Renk sirasi ve goruntu dogru mu: ust (duz) bolumde ortalama fark kucuk olmali.
        let m = w * h / 4;
        let err: u64 = (0..m).map(|i| {
            let (a, b) = (&o[i * 4..], &p[i * 4..]);
            (a[0].abs_diff(b[2]) as u64) + (a[1].abs_diff(b[1]) as u64) + (a[2].abs_diff(b[0]) as u64)
        }).sum::<u64>() / (m as u64 * 3);
        println!("sikistirma {:.1} ms, acma {:.1} ms, {} KB/kare, hata {err}", te * 1e3 / n as f64, td * 1e3 / n as f64, bytes / n / 1024);
        assert!(err < 12, "renk hatasi {err}");
    }

    /// Sikismasi zor goruntu (video/oyun gibi).
    fn noisy(w: usize, h: usize, seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2654435761) | 1;
        let mut v = vec![255u8; w * h * 4];
        for p in v.chunks_mut(4) {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            p[..3].copy_from_slice(&[(x as u8) / 3, ((x >> 8) as u8) / 3, ((x >> 16) as u8) / 3]);
        }
        v
    }

    #[test]
    fn bitrate_change_takes_effect() {
        let mut e = Enc::new(START_BPS, FPS, false).unwrap();
        let mut run = |bps| {
            e.set_bitrate(bps);
            // Hiz denetimi gercek zamani kullanir: kareler 30/sn verilir.
            (0..75).map(|t| {
                let a = Instant::now();
                let n = e.encode(&noisy(640, 360, t), 640, 360).unwrap().len();
                std::thread::sleep(std::time::Duration::from_millis(33).saturating_sub(a.elapsed()));
                n
            }).skip(45).sum::<usize>() * 8
        };
        let (hi, lo) = (run(8_000_000), run(800_000));
        println!("son 1 sn: yuksek {} kbit, dusuk {} kbit", hi / 1000, lo / 1000);
        assert!(lo * 2 < hi);
    }

    /// Oyun benzeri: dokulu bir dunyada surekli kayan kamera.
    #[test]
    #[ignore]
    fn compare_game() {
        fn run(w: usize, h: usize, bps: u32, u: UsageType) -> String {
            let (tw, th) = (w + 1024, h + 512);
            let small = noisy(tw / 8 + 2, th / 8 + 2, 9);
            let sw = tw / 8 + 2;
            let world: Vec<u8> = (0..tw * th).flat_map(|i| {
                let (x, y) = (i % tw, i / tw);
                let (fx, fy) = (x % 8, y % 8);
                let at = |dx: usize, dy: usize, c: usize| small[((y / 8 + dy) * sw + x / 8 + dx) * 4 + c] as usize;
                let m = |c: usize| (((at(0, 0, c) * (8 - fx) + at(1, 0, c) * fx) * (8 - fy) + (at(0, 1, c) * (8 - fx) + at(1, 1, c) * fx) * fy) / 64 * 2) as u8;
                [m(0), m(1), m(2), 255]
            }).collect();
            let (mut e, n) = (Enc::with(bps, 30.0, u).unwrap(), 150);
            let (mut sent, mut bytes, mut ms) = (0, 0, 0.0);
            for t in 0..n {
                let a = Instant::now();
                let (ox, oy) = (t * 5, t * 2);
                let mut p = vec![0u8; w * h * 4];
                for y in 0..h {
                    p[y * w * 4..][..w * 4].copy_from_slice(&world[((y + oy) * tw + ox) * 4..][..w * 4]);
                }
                let b = Instant::now();
                let l = e.encode(&p, w, h).unwrap().len();
                ms += b.elapsed().as_secs_f64() * 1e3;
                sent += (l > 0) as usize;
                bytes += l;
                std::thread::sleep(std::time::Duration::from_millis(33).saturating_sub(a.elapsed()));
            }
            format!("{w}x{h} {:.0} Mbit {u:?}: {:.0} kare/sn, {:.1} Mbit/sn, {:.0} ms/kare", bps as f64 / 1e6, sent as f64 / 5.0, bytes as f64 * 8.0 / 5e6, ms / n as f64)
        }
        use UsageType::{CameraVideoRealTime as C, ScreenContentRealTime as S};
        let hs: Vec<_> = [(1920, 1080, 4_000_000, S), (1920, 1080, 4_000_000, C), (1280, 720, 4_000_000, S), (1280, 720, 4_000_000, C)]
            .into_iter().map(|(w, h, b, u)| std::thread::spawn(move || run(w, h, b, u))).collect();
        for h in hs {
            println!("{}", h.join().unwrap());
        }
    }

    fn psnr(rgba: &[u8], bgra: &[u8]) -> f64 {
        let e: u64 = rgba.chunks_exact(4).zip(bgra.chunks_exact(4)).map(|(a, b)| (0..3).map(|c| (a[c].abs_diff(b[2 - c]) as u64).pow(2)).sum::<u64>()).sum();
        10.0 * (255.0f64.powi(2) / (e as f64 / (rgba.len() / 4 * 3) as f64).max(0.01)).log10()
    }

    /// Duran masaustu: iki yontem ayni kosulda ne kadar netlesiyor, renkler kayiyor mu?
    #[test]
    #[ignore]
    fn still_quality() {
        let (w, h) = (1920, 1080);
        let still = picture(w, h, 0);
        for hw in [true, false] {
            let mut e = if hw { AnyEnc::hw(w, h, START_BPS, FPS).unwrap() } else { AnyEnc::Soft(Enc::new(START_BPS, FPS, false).unwrap()) };
            let (mut d, mut o, mut line) = (Dec::new().unwrap(), None, String::new());
            for t in 0..40 {
                let a = Instant::now();
                let b = e.encode(&still, w, h).unwrap();
                o = if b.is_empty() { o } else { d.decode(&b).unwrap().or(o) };
                if [0, 3, 10, 20, 39].contains(&t) {
                    line += &format!(" {}:{:.1}", t + 1, o.as_ref().map_or(0.0, |o| psnr(&o.2, &still)));
                }
                std::thread::sleep(std::time::Duration::from_millis(33).saturating_sub(a.elapsed()));
            }
            let o = o.unwrap().2;
            // Ustteki duz renkli bolumde ortalama kayma (R, G, B).
            let n = w * (h / 4);
            let bias: Vec<i64> = (0..3).map(|c| (0..n).map(|i| o[i * 4 + c] as i64 - still[i * 4 + 2 - c] as i64).sum::<i64>() / n as i64).collect();
            println!("ekran karti {hw}: kare:dB{line}, renk kaymasi {bias:?}");
            assert!(bias.iter().all(|b| b.abs() <= 3), "renkler kaydi");
        }
    }

    /// Ekran karti ile islemci: hiz, bit hizi, netlik. Ayrica hiz degisimi ve tam kare istegi.
    #[test]
    #[ignore]
    fn hardware_encoder() {
        for (w, h, fps) in [(1280, 720, 60.0f32), (1920, 1080, 30.0)] {
            let world = noisy((w + 1200) / 4, (h + 600) / 4, 3);
            let sw = (w + 1200) / 4;
            // Oyun gibi: iri dokulu, surekli kayan sahne.
            let scene = |t: usize| -> Vec<u8> {
                (0..h).flat_map(|y| { let world = &world; (0..w).flat_map(move |x| {
                    let i = (((y + t * 2) % (h + 500)) / 4 * sw + ((x + t * 5) % (w + 1100)) / 4) * 4;
                    [world[i], world[i + 1], world[i + 2], 255]
                }) }).collect()
            };
            let frames: Vec<_> = (0..40).map(scene).collect();
            for hw in [true, false] {
                let mut e = if hw { AnyEnc::hw(w, h, 6_000_000, fps).unwrap() } else { AnyEnc::Soft(Enc::new(6_000_000, fps, true).unwrap()) };
                let mut d = Dec::new().unwrap();
                let (mut ms, mut bytes, mut sent, mut dms, mut q) = (vec![], 0, 0, 0.0, 0.0);
                let n = 120;
                let t0 = Instant::now();
                for t in 0..n {
                    let k = t % 78;
                    let f = &frames[if k < 40 { k } else { 78 - k }];
                    let a = Instant::now();
                    let b = e.encode(f, w, h).unwrap();
                    ms.push(a.elapsed().as_secs_f64() * 1e3);
                    bytes += b.len();
                    sent += usize::from(!b.is_empty());
                    let a = Instant::now();
                    if let Some((_, _, o)) = d.decode(&b).unwrap() {
                        dms += a.elapsed().as_secs_f64() * 1e3;
                        if t > n - 5 {
                            q = psnr(&o, f);
                        }
                    }
                    let due = std::time::Duration::from_secs_f32((t + 1) as f32 / fps);
                    std::thread::sleep(due.saturating_sub(t0.elapsed()));
                }
                let sec = t0.elapsed().as_secs_f64();
                ms.sort_by(f64::total_cmp);
                let who = match &e { AnyEnc::Hw { enc, .. } => enc.name.clone(), _ => "islemci".into() };
                println!("{w}x{h} {who}: {:.0} kare/sn, {:.1} Mbit/sn, sikistirma {:.1} ms (en kotu %5 {:.1}), acma {:.1} ms, netlik {q:.1} dB",
                    sent as f64 / sec, bytes as f64 * 8e-6 / sec, ms[n / 2], ms[n * 95 / 100], dms / n as f64);
                if hw {
                    assert_eq!(sent, n);
                    // Hiz dusurme ise yariyor mu, istenen tam kare tek basina aciliyor mu?
                    let ok = e.set_bitrate(1_500_000);
                    let t0 = Instant::now();
                    let mut late = 0;
                    for t in 0..60 {
                        let l = e.encode(&frames[t % 40], w, h).unwrap().len();
                        late += if t >= 30 { l } else { 0 };
                        std::thread::sleep(std::time::Duration::from_secs_f32((t + 1) as f32 / fps).saturating_sub(t0.elapsed()));
                    }
                    println!("  1.5 Mbit istendi (surucu kabul: {ok}): {:.1} Mbit/sn", late as f64 * 8e-6 / (30.0 / fps as f64));
                    e.keyframe();
                    let b = e.encode(&frames[0], w, h).unwrap();
                    assert!(Dec::new().unwrap().decode(&b).unwrap().is_some(), "tam kare tek basina acilmadi");
                    // Duran masaustu: netlesmeli, renkler dogru olmali.
                    let still = picture(w, h, 0);
                    let mut o = None;
                    let mut d = Dec::new().unwrap();
                    e.set_bitrate(4_000_000);
                    e.keyframe();
                    for _ in 0..12 {
                        o = d.decode(&e.encode(&still, w, h).unwrap()).unwrap().or(o);
                    }
                    println!("  duran yazi netligi {:.1} dB", psnr(&o.unwrap().2, &still));
                }
            }
        }
    }

    #[test]
    fn garbage_does_not_crash() {
        let mut d = Dec::new().unwrap();
        for i in 0..50u8 {
            let junk: Vec<u8> = [0, 0, 0, 1].into_iter().chain((0..400u32).map(|x| (x * 31 + i as u32 * 77) as u8)).collect();
            let _ = d.decode(&junk);
        }
    }

    /// Cozucu kac kare geriden geliyor ve her adim kac ms? Her kare duz ama farkli parlaklikta.
    #[test]
    #[ignore]
    fn stage_times() {
        for (w, h) in [(1280, 720), (1920, 1080)] {
            for hw in [true, false] {
                let mut e = if hw {
                    match AnyEnc::hw(w, h, 8_000_000, 60.0) { Ok(e) => e, Err(x) => { println!("kart yok: {x:#}"); continue } }
                } else {
                    AnyEnc::Soft(Enc::new(8_000_000, 60.0, true).unwrap())
                };
                let mut d = Dec::new().unwrap();
                let (mut te, mut td, mut late, mut none, mut got) = (0.0, 0.0, 0i64, 0, 0);
                let level = |t: usize| 40 + (t % 18) * 10;
                for t in 0..90 {
                    // Ust yari parlakligi kare numarasini tasir, alt yari hareketli goruntu.
                    let mut p = picture(w, h, t);
                    p[..w * h * 2].fill(level(t) as u8);
                    let a = Instant::now();
                    let b = e.encode(&p, w, h).unwrap();
                    te += a.elapsed().as_secs_f64();
                    let a = Instant::now();
                    let o = d.decode(&b).unwrap();
                    td += a.elapsed().as_secs_f64();
                    match o {
                        Some((_, _, o)) => {
                            let v = o[(h / 8 * w + w / 2) * 4] as i64;
                            let n = (0..18).min_by_key(|k| (level(*k) as i64 - v).abs()).unwrap() as i64;
                            late += (t as i64 % 18 - n).rem_euclid(18);
                            got += 1;
                        }
                        None => none += 1,
                    }
                }
                println!("{w}x{h} {}: sikistirma {:.1} ms, cozme+renk {:.1} ms, ortalama {:.2} kare geride, bos {none}",
                    if hw { "kart" } else { "islemci" }, te * 1e3 / 90.0, td * 1e3 / 90.0, late as f64 / got.max(1) as f64);
            }
        }
    }

    /// Iki cozucu ayni akista, sirayla: hangisi hizli?
    #[test]
    #[ignore]
    fn decoder_race() {
        for (w, h) in [(1280, 720), (1920, 1080)] {
            let mut e = AnyEnc::hw(w, h, 8_000_000, 60.0).unwrap();
            let pics: Vec<_> = (0..12).map(|t| picture(w, h, t * 3)).collect();
            let packets: Vec<_> = (0..72).map(|t| e.encode(&pics[t % 12], w, h).unwrap()).collect();
            let mut two = [Dec::mf(true).unwrap(), Dec::mf(false).unwrap(), Dec::soft().unwrap()];
            let (mut nv, mut conv) = (vec![], vec![]);
            for p in pics.iter().cycle().take(40) {
                let a = Instant::now();
                crate::hw::to_nv12(p, w, h, &mut nv);
                conv.push(a.elapsed().as_secs_f64() * 1e3);
            }
            let (mut push, mut rgb, mut old) = ([vec![], vec![], vec![]], vec![], vec![]);
            for b in &packets {
                for (k, d) in two.iter_mut().enumerate() {
                    let a = Instant::now();
                    assert!(d.push(b).unwrap());
                    push[k].push(a.elapsed().as_secs_f64() * 1e3);
                }
                let a = Instant::now();
                std::hint::black_box(two[0].image(&mut old));
                rgb.push(a.elapsed().as_secs_f64() * 1e3);
            }
            assert_eq!(two[0].kind(), "ekran karti");
            let a = two[2].pixels();
            for d in &two[..2] {
                assert!(a == d.pixels(), "{} farkli goruntu veriyor", d.kind());
            }
            let mid = |v: &mut Vec<f64>| { v.sort_by(f64::total_cmp); (v[v.len() / 2], v[v.len() * 9 / 10]) };
            let [g, m, s] = &mut push;
            println!("{w}x{h}: kart {:.1?}, windows {:.1?}, openh264 {:.1?}, renk {:.1?}, gonderen renk {:.1?} ms (orta, en kotu %10)", mid(g), mid(m), mid(s), mid(&mut rgb), mid(&mut conv));
        }
    }
}
