//! Cekirdegi telefonsuz dener: izle <numara ya da kimlik> <sifre> <saniye>
use cemo_cekirdek::{el::{Olay, Tur}, izle::*};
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

/// Fare, tus ve yazi; her satirdan sonra deneyen PC'ye ulasan olaylari sayar.
fn kontrol(i: &Izleyici) {
    i.kontrolde(true);
    let bekle = |s: &str| { println!("{s}"); std::io::stdin().read_line(&mut String::new()).unwrap(); };
    let hepsi = || {
        i.fare(32768, 32768);
        i.dugme(0, true);
        i.dugme(0, false);
        i.teker(0, -120);
        i.metin("Şğ1");
        i.bas(4, 0);
        i.kisayol(3);
        i.tut(0);
        i.metin("a");
        i.metin("a");
    };
    hepsi(); // izin yok: hicbiri cikmamali
    bekle("IZINSIZ");
    i.kontrol_iste();
    bekle("ISTENDI");
    let d = i.durum(u64::MAX, Duration::ZERO);
    assert!(d.contains("\"kontrol\":true") && d.contains("\"yazar\":true"), "{d}");
    hepsi();
    bekle("YOLLANDI");
    // Parmakla: cift dokunup surukle. Sonra bilgisayardan kopyala, telefondan yapistir.
    let el = |tur, x, t| { i.dokun(Olay { yuzey: true, tur, no: 1, x, y: 50.0, sx: 0.0, sy: 0.0, en: 400.0, boy: 200.0, yakin: false, t }); };
    for (tur, x, t) in [(Tur::Indi, 50., 0), (Tur::Kalkti, 50., 50), (Tur::Indi, 50., 200), (Tur::Gezdi, 70., 220), (Tur::Gezdi, 90., 240), (Tur::Kalkti, 90., 260)] { el(tur, x, t) }
    i.kopyala();
    bekle("SURUKLENDI");
    let t = Instant::now();
    while !i.durum(u64::MAX, Duration::ZERO).contains("\"pano_no\":1") { assert!(t.elapsed() < Duration::from_secs(5), "pano gelmedi"); std::thread::sleep(Duration::from_millis(20)) }
    assert_eq!((i.pano_al(), i.pano_al()), ("karşıdan".into(), String::new()));
    i.yapistir("telefondan\nçok satır");
    bekle("YAPISTI");
    i.dugme(0, true);
    i.duraklat(Some(300));
    hepsi(); // alta atilinca da cikmaz
    bekle("ALTTA");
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
    let (mut asama, mut kacan) = (String::new(), 0);
    while ilk.is_none_or(|i: Instant| i.elapsed() < sure) {
        ses += i.ses(&mut tampon) as u32;
        let d = i.durum(u64::MAX, Duration::ZERO);
        let yeni = d.split("\"asama\":\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or_default();
        if yeni != asama { println!("{:?} {yeni}", t.elapsed()); asama = yeni.into() }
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
                if std::env::var("CEMO_KONTROL").is_ok() {
                    return kontrol(&i);
                }
                if std::env::var("CEMO_UYKU").is_ok() {
                    return uyku(&i);
                }
            }
            n += 1;
            tam += k as u32;
            // Kare elimizdeyken baglanti koparsa sonucu sayilmaz; bu ancak kopusta olabilir.
            kacan += !i.cozuldu(seq) as u32;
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
    println!("sayilmayan kare {kacan}");
    assert!(n > 0, "goruntu gelmedi");
    assert!(kacan <= 1, "sayilmayan kare: {kacan}");
    // Ekran hareketliyken de: 5 dakikada en cok 1-2 MB.
    assert!(durakladi < 40_000, "arka planda internet harcandi: {durakladi}");
    println!("TAMAM");
}
