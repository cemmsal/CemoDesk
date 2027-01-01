use super::*;
use crate::net::tests::{peer, until};
use crate::{net::{Decision, Target, view}, perm::{Known, Perm, Mode}};

#[test]
fn names_cannot_escape_or_hide() {
    for (a, b) in [
        ("tatil.zip", "tatil.zip"), ("../../a.txt", "a.txt"), (r"C:\Windows\x.txt", "x.txt"), ("a/b\\c.png", "c.png"), ("x.txt:gizli", "x.txt_gizli"),
        ("foto\u{202e}gpj.exe", "fotogpj.exe"), ("rapor.pdf   ", "rapor.pdf"), ("rapor.pdf ...", "rapor.pdf"), ("a        .exe", "a.exe"), ("CON", "_CON"), ("con.txt", "_con.txt"),
        ("COM1.txt", "_COM1.txt"), ("lpt³", "_lpt³"), ("NUL .txt", "_NUL.txt"), ("a\u{0}b\r\n.txt", "ab.txt"), (".gitignore", ".gitignore"), ("ğüşiöç İ 🙂.jpg", "ğüşiöç İ 🙂.jpg"),
    ] {
        assert_eq!(safe_name(a).as_deref(), Some(b), "{a:?}");
    }
    for a in ["", ".", "..", "/", "a/", " . . ", "\u{200b}", "..\\.."] {
        assert_eq!(safe_name(a), None, "{a:?}");
    }
    let long = safe_name(&format!("{}.jpg", "ş🙂".repeat(300))).unwrap();
    assert!(long.encode_utf16().count() <= 121 && long.ends_with(".jpg"));
    // Rastgele adlar: sonuc her zaman tek bir dosya adidir ve ikinci temizlikte degismez.
    let bits = ["..", "/", "\\", ":", "CON", "a", ".", " ", "\u{202e}", "exe", "ş", "\0", "|", "COM1", "🙂", "\u{3164}"];
    for _ in 0..200_000 {
        let s: String = (0..rand::random::<u8>() % 9).map(|_| bits[rand::random::<u8>() as usize % bits.len()]).collect();
        if let Some(n) = safe_name(&s) {
            assert!(Path::new(&n).components().count() == 1 && Path::new(&n).file_name().is_some_and(|f| f == n.as_str()) && !n.contains([':', '/', '\\', '\0']) && !n.ends_with(['.', ' ']), "{s:?} -> {n:?}");
            assert_eq!(safe_name(&n).as_deref(), Some(n.as_str()), "{s:?}");
        }
    }
}

#[test]
fn programs_are_never_taken() {
    for n in ["a.exe", "A.EXE", "a.pdf.exe", "a.scr", "a.lnk", "a.bat", "a.ps1", "a.js", "a.hta", "a.iso", "a.docm", "a.exe ", "a.exe.", "a. exe", "desktop.ini", "x.url", "a.library-ms", "a.jar", "a.msi", "a.dll", "a.reg", "a.ahk", "a.vba"] {
        assert_eq!(kind(&safe_name(n).unwrap()), Kind::Bad, "{n}");
    }
    for n in ["a.jpg", "b.PDF", "c.zip", "d.mp4", "e.docx", "f.lrcat"] { assert_eq!(kind(n), Kind::Known, "{n}"); }
    for n in ["a", "a.xyz", "a.html", "a.tbl", ".exe2"] { assert_eq!(kind(n), Kind::Odd, "{n}"); }
    // Iki listede birden olan tur olmasin.
    assert!(KNOWN.split_whitespace().all(|k| !BAD.split_whitespace().any(|b| b == k)));
}

/// Yalnizca icindekiler listesi olan en kucuk zip.
fn zip(names: &[&str]) -> Vec<u8> {
    let mut d = vec![];
    for n in names {
        d.extend(b"PK\x01\x02");
        d.extend([0; 24]);
        d.extend((n.len() as u16).to_le_bytes());
        d.extend([0; 16]);
        d.extend(n.as_bytes());
    }
    let size = d.len() as u32;
    d.extend(b"PK\x05\x06\0\0\0\0\0\0");
    d.extend((names.len() as u16).to_le_bytes());
    d.extend(size.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d.extend([0, 0]);
    d
}

fn scratch(name: &str, b: &[u8]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cemodesk-dene-giden-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(name), b).unwrap();
    d.join(name)
}

#[test]
fn programs_inside_archives_are_noticed() {
    let see = |b: &[u8]| { let p = scratch(&format!("{:x}.bin", rand::random::<u64>()), b); let r = peek(&mut File::open(&p).unwrap()).unwrap_or(Pack::Unseen); let _ = std::fs::remove_file(p); r };
    assert_eq!(see(&zip(&["a.jpg", "b/c.txt", "klasor/"])), Pack::Clean);
    assert_eq!(see(&zip(&["a.jpg", "b/kur.exe"])), Pack::Has("kur.exe".into()));
    assert_eq!(see(&zip(&["a.jpg", "ic.zip"])), Pack::Unseen);
    assert_eq!(see(b"zip degil"), Pack::Unseen);
    assert_eq!(see(b""), Pack::Unseen);
    let good = zip(&["a.jpg", "b/kur.exe"]);
    for i in 0..good.len() {
        let _ = see(&good[..i]);
        let mut c = good.clone();
        c[i] = 0xff;
        see(&c);
    }
}

/// Durdur ile bitis ayni ana gelirse yalnizca biri kazanir.
#[test]
fn stop_and_finish_cannot_both_win() {
    for _ in 0..3000 {
        let j = Job::new("a".into(), 1);
        let (a, b) = (j.clone(), j.clone());
        let t = std::thread::spawn(move || a.cancel());
        let sealed = b.seal().is_ok();
        t.join().unwrap();
        assert_eq!(sealed, j.sealed());
        assert_eq!(!sealed, j.state.load(SeqCst) == 1);
    }
}

#[test]
fn file_makes_room_for_the_picture() {
    let (t0, mut t) = (Instant::now(), Tempo::new());
    let run = |t: &mut Tempo, from: u32, n: u32, ms: u128| (from..from + n).for_each(|i| { t.sent = (t.bps * 0.3) as usize; t.step(t0 + Duration::from_millis(300 * i as u64 + 300), Some((true, ms))) });
    run(&mut t, 0, 20, 10);
    let fast = t.bps;
    assert!(fast > 6e6, "bos yolda hizlanmali: {fast}");
    run(&mut t, 20, 20, 130);
    assert!(t.bps < fast / 10.0, "gecikme artinca yavaslamali: {}", t.bps);
}

/// Soruyu ekranda yeterince durmus sayip kabul eder.
fn yes(d: &Desk) {
    let no = { let mut s = d.st(); let Some(o) = s.offer.as_mut() else { return }; o.shown = Instant::now().checked_sub(ARM); o.no };
    d.answer(no, true);
}

fn exe() -> Vec<u8> {
    let mut b = vec![0u8; 200];
    b[..2].copy_from_slice(b"MZ");
    b[60] = 128;
    b[128..132].copy_from_slice(b"PE\0\0");
    b
}

fn files(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// Gercek bir oturumda dosya ve resim: iki yonde, izinle, izinsiz, yarida ve kotu niyetli gonderenle.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn files_and_pictures() {
    crate::dpi_aware();
    let (h, he) = peer("Ev", false).await;
    let (v, ve) = peer("Misafir", false).await;
    h.lock().known.insert(ve.id().to_z32(), Known { name: "Misafir".into(), perm: Perm { mode: Mode::Auto, ..Default::default() }, pass: None });
    *h.auto.lock().unwrap() = Some(Decision::Control);
    let t = tokio::spawn(view(v.clone(), ve.clone(), Target::Known(he.id()), String::new()));
    until("goruntu", || v.frames.load(SeqCst) > 0).await;
    let (hd, vd) = (h.lock().host.as_ref().unwrap().desk.clone(), v.lock().view.as_ref().unwrap().desk.clone().unwrap());
    assert!(hd.able && vd.able);
    let dir = folder();
    let _ = std::fs::remove_dir_all(&dir);
    let big: Vec<u8> = (0..30_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let p = scratch("büyük dosya.bin", &big);

    // Kabul edilmeden diske hicbir sey yazilmaz.
    let s = tokio::spawn(vd.clone().send(vec![p.clone()]));
    until("soru", || hd.st().offer.is_some()).await;
    { let s = hd.st(); let o = s.offer.as_ref().unwrap(); assert_eq!((o.name.as_str(), o.size, o.kind), ("büyük dosya.bin", 30_000_000, Kind::Odd)); }
    assert!(files(&dir).is_empty());
    // Ekranda yeterince durmadan ya da baska bir istegin numarasiyla kabul edilemez.
    let no = hd.st().offer.as_ref().unwrap().no;
    hd.answer(no, true);
    hd.answer(no + 1, true);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(hd.st().offer.as_ref().unwrap().open() && hd.st().inn.is_none() && files(&dir).is_empty());
    let f0 = v.frames.load(SeqCst);
    let t0 = Instant::now();
    yes(&hd);
    s.await.unwrap();
    println!("30 MB: {:?}, bu sirada {} kare", t0.elapsed(), v.frames.load(SeqCst) - f0);
    assert!(vd.st().told.as_ref().unwrap().good, "{}", vd.st().told.as_ref().unwrap().text);
    assert_eq!(files(&dir), ["büyük dosya.bin"]);
    assert!(std::fs::read(dir.join("büyük dosya.bin")).unwrap() == big, "icerik bozuldu");
    let zone = std::fs::read_to_string(dir.join("büyük dosya.bin:Zone.Identifier")).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");

    // Ayni ad: ustune yazilmaz. Ters yonde de calisir (test ayni klasoru kullanir).
    let small = scratch("büyük dosya.bin", b"kucuk");
    let s = tokio::spawn(hd.clone().send(vec![small, scratch("bos.txt", b""), scratch("icinde program.zip", &zip(&["kur.exe"]))]));
    for _ in 0..3 {
        until("ters yonde soru", || vd.st().offer.is_some()).await;
        yes(&vd);
        until("cevaplandi", || vd.st().offer.is_none() && vd.st().inn.is_none() && hd.st().out.is_none()).await;
    }
    s.await.unwrap();
    assert_eq!(files(&dir), ["bos.txt", "büyük dosya (2).bin", "büyük dosya.bin", "icinde program.zip"]);
    assert!(std::fs::read(dir.join("büyük dosya.bin")).unwrap().len() == 30_000_000);
    let w = v.files.lock().unwrap().last().unwrap().warn.clone().unwrap();
    assert!(w.contains("kur.exe"), "{w}");

    // Uyari, sonraki dosya inince kaybolmaz; olagan sonuclar birikmez.
    assert_eq!(v.files.lock().unwrap().len(), 1);
    let s = tokio::spawn(hd.clone().send(vec![scratch("son.txt", b"x")]));
    until("uyaridan sonra", || vd.st().offer.is_some()).await;
    yes(&vd);
    s.await.unwrap();
    { let g = v.files.lock().unwrap(); assert!(g.len() == 2 && g[0].warn.is_some()); }

    // Gonderen kendi tarafinda da program gondermez.
    vd.clone().send(vec![scratch("kur.exe", b"MZ"), std::env::temp_dir()]).await;
    assert!(hd.st().offer.is_none() && !vd.st().told.as_ref().unwrap().good);
    let seen = inspect(vec![scratch("foto.jpg", &exe()), scratch("not.txt", b"MZ ile baslayan yazi"), std::env::temp_dir(), PathBuf::from("yok.txt"), scratch("a.lnk", b"x")]);
    assert_eq!(seen.iter().map(|i| i.bad.is_none()).collect::<Vec<_>>(), [false, true, false, false, false]);

    // Alan durdurur: yarim dosya kalmaz.
    let before = files(&dir);
    let huge = scratch("dev.mp4", &vec![7; 400_000_000]);
    let s = tokio::spawn(vd.clone().send(vec![huge.clone()]));
    until("soru 2", || hd.st().offer.is_some()).await;
    yes(&hd);
    until("iniyor", || hd.st().inn.as_ref().is_some_and(|j| j.done.load(SeqCst) > 0)).await;
    assert_eq!(files(&dir).len(), before.len() + 1);
    hd.st().inn.as_ref().unwrap().cancel();
    s.await.unwrap();
    until("silindi", || files(&dir) == before).await;
    // Gonderen vazgecer.
    let s = tokio::spawn(vd.clone().send(vec![huge.clone()]));
    until("soru 3", || hd.st().offer.is_some()).await;
    yes(&hd);
    until("iniyor 2", || hd.st().inn.as_ref().is_some_and(|j| j.done.load(SeqCst) > 0)).await;
    vd.st().out.as_ref().unwrap().cancel();
    s.await.unwrap();
    until("silindi 2", || files(&dir) == before && hd.st().inn.is_none()).await;
    let _ = std::fs::remove_file(huge);

    // Kurala uymayan gonderen: ham akislar.
    let conn = v.lock().view.as_ref().unwrap().conn.clone();
    let raw = async |name: &str, size: u64, body: &[u8], yes: bool| {
        let (mut tx, mut rx) = conn.open_bi().await.unwrap();
        send(&mut tx, &Head::File { name: name.into(), size }).await.unwrap();
        let mut b = [0u8; 1];
        let asked = tokio::select! { r = rx.read_exact(&mut b) => { r.unwrap(); false } _ = async { while hd.st().offer.is_none() { tokio::time::sleep(Duration::from_millis(5)).await } } => true };
        if !asked { return b[0]; }
        if yes { self::yes(&hd) } else { let n = hd.st().offer.as_ref().unwrap().no; hd.answer(n, false) };
        rx.read_exact(&mut b).await.unwrap();
        if b[0] != GO { return b[0]; }
        let _ = tx.write_all(body).await;
        let _ = tx.finish();
        rx.read_exact(&mut b).await.unwrap();
        b[0]
    };
    for n in ["virus.exe", "foto.jpg.scr", "..\\..\\a.lnk", "", "..", "desktop.ini"] {
        assert_eq!(raw(n, 2, b"MZ", true).await, KIND, "{n}");
    }
    assert_eq!(raw("a.txt", MAX_FILE + 1, b"", true).await, KIND);
    assert_eq!(raw("a.txt", 5, b"cok daha uzun", true).await, STOPPED, "soylenenden uzun");
    assert_eq!(raw("a.txt", 50, b"kisa", true).await, STOPPED, "eksik");
    assert_eq!(raw("foto.jpg", 200, &exe(), true).await, STOPPED, "adi degismis program");
    assert_eq!(files(&dir), before);
    assert_eq!(raw("..\\..\\..\\kacak.txt", 2, b"ok", true).await, DONE);
    assert!(files(&dir).contains(&"kacak.txt".to_string()));
    // Ayni anda ikinci istek, ilk sorunun yerine gecemez.
    let (mut a, _ar) = conn.open_bi().await.unwrap();
    send(&mut a, &Head::File { name: "ilk.txt".into(), size: 1 }).await.unwrap();
    until("ilk soru", || hd.st().offer.is_some()).await;
    let (mut b, mut br) = conn.open_bi().await.unwrap();
    send(&mut b, &Head::File { name: "ikinci.txt".into(), size: 1 }).await.unwrap();
    let mut c = [0u8; 1];
    br.read_exact(&mut c).await.unwrap();
    assert!(c[0] == BUSY && hd.st().offer.as_ref().unwrap().name == "ilk.txt");
    // Sorarken vazgecen: pencere kapanir, sonradan basilan "Al" bir sey yapmaz.
    a.reset(0u8.into()).unwrap();
    until("soru kapandi", || hd.st().offer.is_none()).await;
    yes(&hd);
    // Israr eden susturulur; kabul sayaci sifirladigi icin vazgecilen bir, reddedilen uc.
    for _ in 1..PATIENCE { assert_eq!(raw("israr.txt", 1, b"x", false).await, NO); }
    assert_eq!(raw("israr.txt", 1, b"x", true).await, MUTED);
    assert!(hd.st().offer.is_none());

    // Pano resmi: izinle gecer, izinsiz gecmez, bozuk veri yazilmaz.
    let (hc, vc) = (h.lock().host.as_ref().unwrap().clip.clone(), v.lock().view.as_ref().unwrap().clip.clone());
    let pic = |n: u8| Pic::new(640, 360, (0..640 * 360 * 3).map(|i| (i % 251) as u8 ^ n).collect());
    let copy = |c: &Clip, p: Pic| { *c.fake_pic.lock().unwrap() = Some(p); let mut f = c.fake.lock().unwrap(); *f = (f.0 + 1, String::new()); };
    let has = |c: &Clip, p: Pic| c.fake_pic.lock().unwrap().as_ref() == Some(&p);
    until("pano acik", || v.lock().view.as_ref().unwrap().clip_on).await;
    vd.clone().show(pic(1)).await;
    assert!(has(&hc, pic(1)) && vd.pic.0.load(SeqCst) == PIC_THERE);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(vc.fake_pic.lock().unwrap().is_none(), "resim geri yankilandi");
    // Ters yon: uzaktan tiklayip kopyalanan resim.
    let tx = v.lock().view.as_ref().unwrap().tx.clone();
    tx.send(ToHost::Key { vk: 0x2C, scan: 0x37, ext: true, down: true }).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    copy(&hc, pic(2));
    until("resim geldi", || has(&vc, pic(2))).await;
    tokio::time::sleep(Duration::from_millis(2000)).await;
    copy(&hc, pic(3));
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(has(&vc, pic(2)), "ev sahibinin kendi resmi sizdi");
    let junk = async |b: &[u8], len: u32| {
        let (mut tx, mut rx) = conn.open_bi().await.unwrap();
        send(&mut tx, &Head::Image { len }).await.unwrap();
        let _ = tx.write_all(b).await;
        let _ = tx.finish();
        let mut c = [9u8; 1];
        rx.read_exact(&mut c).await.unwrap();
        c[0]
    };
    let good = pic(4).pack().unwrap();
    assert_eq!(junk(b"resim degil", 11).await, NO);
    assert_eq!(junk(&good[..good.len() / 2], good.len() as u32 / 2).await, NO);
    assert_eq!(junk(&good, 10).await, NO);
    assert_eq!(junk(b"", u32::MAX).await, NO);
    // Resim yoldayken kopyalanan yazi daha yenidir, ustune yazilmaz.
    {
        let (mut tx, mut rx) = conn.open_bi().await.unwrap();
        send(&mut tx, &Head::Image { len: good.len() as u32 }).await.unwrap();
        tx.write_all(&good[..1000]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        { let mut f = hc.fake.lock().unwrap(); *f = (f.0 + 1, "yeni yazi".into()); }
        tx.write_all(&good[1000..]).await.unwrap();
        tx.finish().unwrap();
        let mut c = [9u8; 1];
        rx.read_exact(&mut c).await.unwrap();
        assert!(c[0] == NO && hc.fake.lock().unwrap().1 == "yeni yazi");
    }
    h.lock().host.as_ref().unwrap().share_clip.store(false, SeqCst);
    assert_eq!(junk(&good, good.len() as u32).await, NO, "izinsiz resim yazildi");
    assert!(has(&hc, pic(3)));
    // Akis yagmuru oturumu bozmaz, bellek sismez.
    let mut keep = vec![];
    for _ in 0..90 { if let Ok(Ok((mut tx, rx))) = timeout(Duration::from_millis(300), conn.open_bi()).await { let _ = tx.write_all(&[255, 255, 255, 127]).await; keep.push((tx, rx)); } }
    let f = v.frames.load(SeqCst);
    tx.send(ToHost::Refresh).unwrap();
    until("goruntu suruyor", || v.frames.load(SeqCst) > f).await;
    drop(keep);
    // Art arda kopyalananlardan yalnizca sonuncusu kalir.
    h.lock().host.as_ref().unwrap().share_clip.store(true, SeqCst);
    until("pano geri acildi", || v.lock().view.as_ref().unwrap().clip_on).await;
    let many: Vec<_> = (10..16).map(|i| tokio::spawn(vd.clone().show(pic(i)))).collect();
    tokio::time::sleep(Duration::from_millis(50)).await;
    vd.clone().show(pic(20)).await;
    for m in many { m.await.unwrap(); }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(has(&hc, pic(20)), "eski resim yenisinin yerine gecti");
    // Baglanti bitince bekleyen her sey silinir.
    let s = tokio::spawn(hd.clone().send(vec![p.clone()]));
    until("son soru", || vd.st().offer.is_some()).await;
    h.lock().host.as_ref().unwrap().cut();
    timeout(Duration::from_secs(9), t).await.unwrap().unwrap();
    until("temiz", || vd.st().offer.is_none() && hd.st().out.is_none()).await;
    s.await.unwrap();
    assert!(v.files.lock().unwrap().iter().any(|t| t.warn.is_some()), "baglanti bitince uyari kayboldu");
    assert!(files(&dir).iter().all(|f| !f.starts_with(PART)), "gecici klasor kaldi");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}
