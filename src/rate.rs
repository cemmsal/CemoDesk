//! Bit hizi ayari: yolda kuyruk birikmeden once yavasla, bos yer varsa yavasca hizlan.
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(15);

pub struct Rate {
    /// Onceki ve suanki zaman diliminin en dusuk gecikmesi: yol degisirse eski olcu unutulur.
    low: [u32; 2],
    since: Instant,
    over: u8,
}

impl Rate {
    pub fn new(now: Instant) -> Self {
        Self { low: [u32::MAX; 2], since: now, over: 0 }
    }

    /// Bos yolun gecikmesi; henuz olculmediyse u32::MAX.
    pub fn base(&self) -> u32 {
        self.low[0].min(self.low[1])
    }

    /// `d`: son karenin gonderilip onaylanma suresi (ms). Bit hizi donen sayiyla carpilir.
    pub fn tick(&mut self, now: Instant, d: u32, relay: bool) -> f32 {
        if now.duration_since(self.since) > WINDOW {
            self.low = [self.low[1], u32::MAX];
            self.since = now;
        }
        self.low[1] = self.low[1].min(d);
        let extra = d - self.base();
        // Ortak sunucu dogasi geregi dalgali; dogrudan yolda kuyruk hissedilmeden bosaltilir.
        let (much, some, room) = if relay { (120, 120, 50) } else { (110, 45, 22) };
        if extra > much || d > 500 {
            self.over = 0;
            0.75
        } else if extra > some {
            self.over += 1; // tek sicrama Wi-Fi dalgalanmasi olabilir
            if self.over < 2 { 1.0 } else { 0.85 }
        } else {
            self.over = 0;
            if extra < room { 1.06 } else { 1.0 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dar bir hattin kuyrugu: (ortalama kuyruk ms, hattin kullanimi) son 20 saniyede.
    fn line(link: f32, rtt: u32, step: impl Fn(&mut Rate, Instant, u32, f32) -> f32) -> (f32, f32) {
        let t0 = Instant::now();
        let (mut r, mut bps, mut q, mut last) = (Rate::new(t0), 4_000_000f32, 0f32, 0);
        let (mut sum, mut used, mut n) = (0.0, 0.0, 0.0);
        for ms in (0..60_000u32).step_by(33) {
            q = (q - link * 0.033).max(0.0) + bps * 0.033;
            let d = rtt + (q / link * 1000.0) as u32;
            if ms - last >= 400 {
                last = ms;
                bps = (bps * step(&mut r, t0 + Duration::from_millis(ms as u64), d, bps)).clamp(120_000.0, 16_000_000.0);
            }
            if ms > 40_000 {
                sum += q / link * 1000.0;
                used += (bps / link).min(1.0);
                n += 1.0;
            }
        }
        (sum / n, used / n)
    }

    #[test]
    fn less_queue_than_before() {
        for (link, rtt) in [(3e6, 20), (6e6, 40), (12e6, 15)] {
            let new = line(link, rtt, |r, t, d, _| r.tick(t, d, false));
            let low = std::cell::Cell::new(u32::MAX);
            let old = line(link, rtt, |_, _, d, _| {
                low.set(low.get().min(d));
                if d > low.get() + 120 || d > 500 { 0.75 } else if d < low.get() + 50 { 1.07 } else { 1.0 }
            });
            println!("{:.0} Mbit: kuyruk {:.0} -> {:.0} ms, kullanim %{:.0} -> %{:.0}", link / 1e6, old.0, new.0, old.1 * 100.0, new.1 * 100.0);
            assert!(new.0 < old.0 && new.0 < 70.0 && new.1 > 0.7);
        }
    }

    #[test]
    fn slower_route_is_learned() {
        let t = Instant::now();
        let mut r = Rate::new(t);
        r.tick(t, 10, false);
        // Yol 10 ms'den 100 ms'ye cikti: bir sure sonra bu normal sayilir ve hiz artar.
        let last = (1..100).map(|i| r.tick(t + Duration::from_millis(400 * i), 100, false)).last().unwrap();
        assert!(last > 1.0 && r.base() == 100);
    }
}
