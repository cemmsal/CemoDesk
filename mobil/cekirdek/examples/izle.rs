//! Cekirdegi telefonsuz dener: izle <numara ya da kimlik> <sifre> <saniye>
use cemo_cekirdek::izle::*;
use std::time::{Duration, Instant};

/// Alta atilip dondurulma: deneyen bizi askiya alir, uyandirinca bir satir yazar.
fn uyku(i: &Izleyici) {
    i.duraklat(Some(300));
    std::thread::sleep(Duration::from_secs(1));
    println!("UYUDU");
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let t = Instant::now();
    while i.kare(Duration::ZERO, |_, _| ()).is_some() {}
    i.duraklat(None);
    while i.kare(Duration::from_millis(200), |_, d| tam_kare(d)) != Some(true) {
        let d = i.durum(u64::MAX, Duration::ZERO);
        assert!(t.elapsed() < Duration::from_secs(25) && !d.contains("\"bitti\""), "donemedi: {d}");
    }
    println!("DONDU {:?}", t.elapsed());
    std::thread::sleep(Duration::from_secs(2));
    i.bitir();
    std::thread::sleep(Duration::from_millis(500));
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let i = Izleyici::new(yeni_anahtar(), "Deneme", "telefon").unwrap();
    assert!(i.baglan(&a[0], &a[1], 1), "hedef yanlis");
    let (t, mut n, mut tam, mut ilk) = (Instant::now(), 0, 0, None);
    let sure = Duration::from_secs(a[2].parse().unwrap());
    let mut durakladi = 0u64;
    let (mut ses, mut tampon) = (0, [0i16; 960]);
    while ilk.is_none_or(|i: Instant| i.elapsed() < sure) {
        ses += i.ses(&mut tampon) as u32;
        if i.durum(u64::MAX, Duration::ZERO).contains("\"soru\"") {
            println!("SORU {}", i.durum(u64::MAX, Duration::ZERO));
            i.cevapla(1, a.get(3).is_none_or(|c| c != "hayir"));
        }
        if t.elapsed() > Duration::from_secs(40) && ilk.is_none() { break }
        if let Some((seq, k)) = i.kare(Duration::from_millis(200), |s, d| (s, tam_kare(d))) {
            if ilk.is_none() {
                println!("ilk kare {:?}", t.elapsed());
                assert!(k, "ilk kare tam degil");
                ilk = Some(Instant::now());
                i.yaz("selam");
                if std::env::var("CEMO_UYKU").is_ok() {
                    return uyku(&i);
                }
            }
            n += 1;
            tam += k as u32;
            assert!(i.cozuldu(seq));
        } else if i.durum(u64::MAX, Duration::ZERO).contains("\"bitti\"") { break }
    }
    let m = i.olcum();
    println!("ses parcasi {ses}");
    println!("kare {n} tam {tam} bayt {} hazirlama {} yol {} dogrudan {}", m.bayt, m.hazirlama, m.yol, m.dogrudan);
    if ilk.is_some() {
        i.duraklat(Some(300));
        std::thread::sleep(Duration::from_secs(1));
        let b = i.olcum().bayt;
        std::thread::sleep(Duration::from_secs(8));
        durakladi = i.olcum().bayt - b;
        i.duraklat(None);
        let d = i.kare(Duration::from_secs(5), |_, d| tam_kare(d));
        println!("arka planda 8 sn: {durakladi} bayt, donuste tam kare: {d:?}");
        assert_eq!(d, Some(true));
    }
    println!("{}", i.durum(u64::MAX, Duration::ZERO));
    i.bitir();
    std::thread::sleep(Duration::from_millis(500));
    assert!(n > 0, "goruntu gelmedi");
    assert!(durakladi * 20 < m.bayt + 1, "arka planda internet harcandi");
    println!("TAMAM");
}
