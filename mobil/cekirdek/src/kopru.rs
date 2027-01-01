//! Android ve iOS koprulerinin ortak kismi.
use crate::izle::Izleyici;
use std::sync::OnceLock;

pub static IZ: OnceLock<Izleyici> = OnceLock::new();

/// Ilk cagrida kurar, sonrakilerde yalnizca adi degistirir.
pub fn kur(anahtar: &[u8], takma: &str, cihaz: &str) -> bool {
    if let Some(i) = IZ.get() {
        i.ad_degis(takma, cihaz);
        return true;
    }
    let Ok(k) = <[u8; 32]>::try_from(anahtar) else { return false };
    Izleyici::new(k, takma, cihaz).is_ok_and(|i| IZ.set(i).is_ok())
}

/// Kareyi cozucunun tamponuna yazar. Donen: sira << 24 | uzunluk; -1 kare yok; -2 tampona sigmadi.
///
/// # Safety
/// `p` en az `n` bayt olmali ve bu cagri boyunca yalnizca bizim olmali.
pub unsafe fn kare(p: *mut u8, n: usize, ms: i32) -> i64 {
    let Some(i) = IZ.get().filter(|_| !p.is_null()) else { return -1 };
    i.kare(std::time::Duration::from_millis(ms.clamp(0, 1000) as u64), |seq, d| {
        if d.len() > n || d.len() >= 1 << 24 {
            return -2;
        }
        unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len()) };
        (seq as i64) << 24 | d.len() as i64
    }).unwrap_or(-1)
}

/// Ses parcacigi cagirir: stereo 48 kHz, `kare` ornek cifti. Sessizse 0 doldurup false doner.
///
/// # Safety
/// `p` en az `kare * 2` sayi almali ve bu cagri boyunca yalnizca bizim olmali.
pub unsafe fn ses(p: *mut i16, kare: usize) -> bool {
    if p.is_null() || kare > 48_000 {
        return false;
    }
    let out = unsafe { std::slice::from_raw_parts_mut(p, kare * 2) };
    match IZ.get() {
        Some(i) => i.ses(out),
        None => { out.fill(0); false }
    }
}

/// 0 bitir, 1 yeni cozucu, 2 duraklat (deger: kac saniye beklensin), 3 surdur, 4 ekran sec, 5 kalite, 6 ag degisti,
/// 7 ses acik mi, 8 ses duzeyi, 9 evet, dogru kisi (deger: sorunun nesli; hayir icin 0 bitir).
pub fn emir(n: i32, deger: i32) {
    let Some(i) = IZ.get() else { return };
    match n {
        0 => i.bitir(),
        1 => i.yeni_cozucu(),
        2 => i.duraklat(Some(deger.clamp(0, 3600) as u16)),
        3 => i.duraklat(None),
        4 => i.ekran_sec(deger.clamp(0, 7) as u8),
        5 => i.kalite(deger.clamp(0, 4) as u8),
        6 => i.ag_degisti(),
        7 => i.ses_ac(deger != 0),
        8 => i.ses_duzeyi(deger.clamp(0, 100) as u8),
        9 => i.cevapla(deger as u32, true),
        _ => {}
    }
}
