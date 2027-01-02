//! Android ve iOS koprulerinin ortak kismi.
use crate::{el::{Olay, Tur}, izle::Izleyici};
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
    if p.is_null() || !p.is_aligned() || kare > 48_000 {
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
/// Kontrol: 10 iste, 11 fare konumu (x << 16 | y), 12 dugme (no << 1 | basili), 13 teker (dx << 16 | dy), 14 tus bas birak (birlikte basilan Ctrl, Shift, Alt: bit 8, 9, 10),
/// 15 Ctrl / Shift / Alt tut, 16 kisayol (Alt+Tab, gorev yoneticisi, masaustu, kopyala, yapistir, kes, geri al, yinele, ekran klavyesi).
/// 17 telefona kopyala, 18 kontrol ekrani acik mi, 19 tusu basili tut ya da birak (bit 8: basili).
/// Tus sirasi: Ctrl Shift Alt Win Esc Tab Enter Geri Delete Sol Yukari Sag Asagi Home End PgUp PgDn PrtSc F1..F12 Insert CapsLock.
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
        10 => i.kontrol_iste(),
        11 => i.fare((deger as u32 >> 16) as u16, deger as u16),
        12 => i.dugme((deger >> 1).clamp(0, 2) as u8, deger & 1 == 1),
        13 => i.teker((deger >> 16) as i16, deger as i16),
        14 => i.bas(deger as u8, (deger >> 8) as u8 & 7),
        15 => i.tut(deger.clamp(0, 255) as u8),
        16 => i.kisayol(deger.clamp(0, 255) as u8),
        17 => i.kopyala(),
        18 => i.kontrolde(deger != 0),
        19 => i.tus_tut(deger as u8, deger >> 8 & 1 == 1),
        _ => {}
    }
}

/// Ham dokunus. `tur`: 0 indi, 1 gezdi, 2 kalkti, digerleri iptal; `t` ms.
/// Donen: 0 goruntu oldugu gibi kalsin; degilse buyume orani (4096 = 1) << 32 | yatay kayma << 16 | dikey kayma (dp * 16, isaretli 16 bit).
#[allow(clippy::too_many_arguments)]
pub fn dokun(yuzey: bool, tur: i32, no: i32, x: f32, y: f32, sx: f32, sy: f32, en: f32, boy: f32, yakin: bool, t: i64) -> i64 {
    let tur = match tur { 0 => Tur::Indi, 1 => Tur::Gezdi, 2 => Tur::Kalkti, _ => Tur::Iptal };
    let Some(b) = IZ.get().and_then(|i| i.dokun(Olay { yuzey, tur, no, x, y, sx, sy, en, boy, yakin, t })) else { return 0 };
    let k = |v: f32| (v * 16.0).round().clamp(-32000.0, 32000.0) as i16 as u16 as i64;
    ((b.oran * 4096.0) as i64) << 32 | k(b.dx) << 16 | k(b.dy)
}
