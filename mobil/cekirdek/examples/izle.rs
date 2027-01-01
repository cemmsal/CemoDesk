//! Cekirdegi telefonsuz dener: izle <numara ya da kimlik> <sifre> <saniye>
use cemo_cekirdek::izle::*;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let i = Izleyici::new(yeni_anahtar(), "Deneme", "telefon").unwrap();
    assert!(i.baglan(&a[0], &a[1], 1), "hedef yanlis");
    let (t, mut n, mut tam, mut ilk) = (Instant::now(), 0, 0, None);
    let sure = Duration::from_secs(a[2].parse().unwrap());
    let mut durakladi = 0u64;
    while ilk.is_none_or(|i: Instant| i.elapsed() < sure) {
        if t.elapsed() > Duration::from_secs(40) && ilk.is_none() { break }
        if let Some((seq, k)) = i.kare(Duration::from_millis(200), |s, d| (s, tam_kare(d))) {
            if ilk.is_none() {
                println!("ilk kare {:?}", t.elapsed());
                assert!(k, "ilk kare tam degil");
                ilk = Some(Instant::now());
                i.yaz("selam");
            }
            n += 1;
            tam += k as u32;
            assert!(i.cozuldu(seq));
        } else if i.durum(u64::MAX, Duration::ZERO).contains("\"bitti\"") { break }
    }
    let m = i.olcum();
    println!("kare {n} tam {tam} bayt {} hazirlama {} yol {} dogrudan {}", m.bayt, m.hazirlama, m.yol, m.dogrudan);
    if ilk.is_some() {
        i.duraklat(true);
        std::thread::sleep(Duration::from_secs(1));
        let b = i.olcum().bayt;
        std::thread::sleep(Duration::from_secs(8));
        durakladi = i.olcum().bayt - b;
        i.duraklat(false);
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
