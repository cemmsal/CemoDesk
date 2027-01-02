//! Kendi programimiza saldiri: bozuk veri, bozuk goruntu ve kurallara uymayan istemci.
//! Yalnizca testte derlenir; hep bu bilgisayardaki test kopyasina karsi calisir, sunucu yagmura tutulmaz.
use crate::{code, dec, fast, net::*, proto::*, room, safe, voice};
use iroh::{Endpoint, EndpointId, SecretKey};
use std::{
    sync::{Arc, atomic::{AtomicUsize, Ordering::SeqCst}},
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

/// Tekrarlanabilir rastgelelik: hata cikarsa ayni tohumla yeniden uretilir.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn to(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let n = self.to(max + 1);
        (0..n).map(|_| self.next() as u8).collect()
    }
    /// Gecerli bir veriyi bozar: bit cevirme, kesme, araya ekleme, tekrar, uc degerler.
    fn spoil(&mut self, b: &mut Vec<u8>) {
        for _ in 0..1 + self.to(6) {
            let at = self.to(b.len());
            match self.to(6) {
                0 if !b.is_empty() => b[at] ^= 1 << self.to(8),
                1 if !b.is_empty() => b[at] = [0, 1, 0x7f, 0x80, 0xff][self.to(5)],
                2 => b.truncate(at),
                3 => { let x = self.bytes(12); b.splice(at..at, x); }
                4 if !b.is_empty() => { let n = (at + self.to(40)).min(b.len()); let x = b[at..n].to_vec(); b.extend(x); }
                _ => { let n = (at + self.to(9)).min(b.len()); for v in &mut b[at..n] { *v = 0xff; } }
            }
        }
    }
}

fn samples(d: &mut Dice) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let id = SecretKey::generate().public();
    let long = "é\u{202e}\u{200d}😀".repeat(1 + d.to(300));
    let h = [
        ToHost::Hello { name: long.clone(), code: "123456789".into(), password: "x".into(), resume: false, fast: id },
        ToHost::MouseMove { x: 65535, y: 0 }, ToHost::Key { vk: 65, scan: 30, ext: true, down: true }, ToHost::Wheel { dx: i16::MIN, dy: i16::MAX },
        ToHost::Clip(long.clone()), ToHost::Chat(long.clone()), ToHost::Ask { n: u32::MAX, on: true }, ToHost::Stage { cursor: Some((1, 2)), hidden: true, era: 9 },
        ToHost::Point { kind: 255, x: 3, y: 4 }, ToHost::Hush(0), ToHost::Text(long.clone()),
    ];
    let v = [
        ToViewer::Rejected(long.clone()), ToViewer::Go(iroh::EndpointAddr::new(id)), ToViewer::Accepted { name: long.clone(), control: true, sound: true, clip: true, monitors: 255 },
        ToViewer::Room { names: vec![long.clone(); 20], left: 1, hidden: false, by: Some(long.clone()), epoch: 3 }, ToViewer::Chat { from: long.clone(), text: long.clone() },
        ToViewer::Voices { you: 1, list: vec![(1, long.clone(), 255); 30] }, ToViewer::Point { who: 1, name: long, kind: 7, x: 1, y: 1 }, ToViewer::Want { bps: u32::MAX, low: true },
    ];
    (h.iter().map(|m| postcard::to_stdvec(m).unwrap()).collect(), v.iter().map(|m| postcard::to_stdvec(m).unwrap()).collect())
}

/// Disaridan gelen her veri turu bozulup verilir: program ne cokmeli ne de siniri asan bir sey uretmeli.
/// `CEMO_SURE` (sn) ile uzun da calistirilir; tasma denetimi acik derleme daha siki sinar.
#[test]
fn junk_cannot_break_parsers() {
    let secs = std::env::var("CEMO_SURE").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
    let seed = std::env::var("CEMO_TOHUM").ok().and_then(|s| s.parse().ok()).unwrap_or(0x9e37_79b9_7f4a_7c15u64);
    let count = AtomicUsize::new(0);
    let hp = crate::capture::monitors();
    std::thread::scope(|s| for t in 0..4u64 {
        let (count, hp) = (&count, &hp);
        s.spawn(move || {
            let (mut d, until) = (Dice(seed.wrapping_mul(t * 2 + 1) | 1), Instant::now() + Duration::from_secs(secs));
            let (mut to_host, mut to_viewer) = samples(&mut d);
            let ear = voice::Voice::new(|_| {});
            let key = SecretKey::generate();
            let (mut jit, mut inj, mut far) = (crate::audio::Jitter::default(), crate::input::Injector::default(), 0.0);
            let mut board = crate::point::Board::default();
            while Instant::now() < until {
                for _ in 0..50 {
                    let (i, j) = (d.to(to_host.len()), d.to(to_viewer.len()));
                    let (mut a, mut b) = (to_host[i].clone(), to_viewer[j].clone());
                    d.spoil(&mut a);
                    d.spoil(&mut b);
                    if let Ok((m, _)) = split_caps::<ToHost>(&a) {
                        if let ToHost::Hello { name, code: c, .. } = &m {
                            assert!(clean_name(name).chars().count() <= 48, "ad uzun");
                            if let Some(c) = code::parse(c) { code::pretty(&c); }
                        }
                        for m2 in hp { inj.apply(&m, m2); }
                    }
                    match split_caps::<ToViewer>(&b) {
                        Ok((ToViewer::Go(x), _)) => { safe::clean(x); }
                        Ok((ToViewer::Chat { from, text }, _)) => {
                            let t = clean_text(&text);
                            assert!(t.chars().count() <= MAX_CHAT && !t.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')));
                            clean_name(&from);
                        }
                        Ok((ToViewer::Point { who, name, kind, x, y }, _)) => board.put(who, &clean_name(&name), kind, x, y),
                        _ => {}
                    }
                    let raw = d.bytes(200);
                    let s = String::from_utf8_lossy(&raw);
                    let _ = (clean_name(&s), clean_text(&s), code::parse(&s), code::chosen_password(&s, 6));
                    crate::hw::nal_kinds(&raw);
                    crate::rec::header(&raw);
                    // Kamera: cozucuye gitmeden once denetlenir. Ust bilgisi bozulmus gercek kareye benzeyenler.
                    crate::cam::fair(&raw);
                    let mut c = vec![0, 0, 0, 1, 0x67, 66, 0xc0, 30];
                    c.extend_from_slice(&raw[..raw.len().min(40)]);
                    crate::cam::fair(&c);
                    assert!(crate::release::open(&raw, &key.public()).is_err());
                    // Sira numaralari bilerek uclarda ve sicramali.
                    let n = match d.to(4) { 0 => u32::MAX - d.to(20) as u32, 1 => d.to(20) as u32, 2 => d.next() as u32, _ => 1000 + d.to(30) as u32 };
                    jit.push(n, vec![]);
                    jit.pop();
                    ear.heard(d.to(256) as u8, n, &raw);
                    count.fetch_add(1, SeqCst);
                }
                ear.mix(&mut far);
                if d.to(40) == 0 { (to_host, to_viewer) = samples(&mut d); }
            }
            inj.release_all();
        });
    });
    println!("{} tur bozuk veri", count.load(SeqCst));
}

/// Baska programin bozdugu gunluk dosyasi da acilabilmeli.
#[test]
fn junk_log_file_opens() {
    let mut d = Dice(77);
    let p = std::env::temp_dir().join(format!("cemodesk-bozuk-{}.jsonl", std::process::id()));
    for _ in 0..30 {
        let mut b = b"{\"at\":\"1\",\"who\":\"a\",\"id\":\"b\",\"what\":\"c\"}\n".repeat(20);
        d.spoil(&mut b);
        b.extend(d.bytes(300));
        std::fs::write(&p, &b).unwrap();
        let l = crate::history::Log::open(p.clone());
        l.add("x", "y", "z".into());
        assert!(l.lines().iter().any(|l| l.what == "z"));
    }
    let _ = std::fs::remove_file(&p);
}

/// Gecerli goruntu bozulup uc cozucuye de verilir. Cozucu Windows'un ve OpenH264'un C kodu: cokerse test sureci olur.
/// `CEMO_COZUCU`: 0 ekran karti, 1 windows, 2 openh264 (ayri sureclerde ayni anda calistirmak icin).
#[test]
#[ignore]
fn broken_video_cannot_crash() {
    let which: usize = std::env::var("CEMO_COZUCU").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
    let (mut good, mut d) = (vec![], Dice(0x1234_5678_9abc | (which as u64) << 50));
    for (w, h) in [(640, 360), (320, 180)] {
        let mut e = crate::codec::Enc::new(2_000_000, 30.0, true).unwrap();
        for n in 0..25usize {
            let px: Vec<u8> = (0..w * h).flat_map(|i| [(i * 7 + n * 31) as u8, (i / w + n * 5) as u8, (i % w) as u8, 255]).collect();
            good.push(e.encode(&px, w, h).unwrap());
        }
    }
    good.retain(|g| !g.is_empty());
    let good = Arc::new(good);
    let (t, seen) = (Instant::now(), Arc::new([const { AtomicUsize::new(0) }; 4])); // kare, goruntu, en yavas ms, tur
    // Takilan is parcacigi durdurulamaz: birakilir, yerine gercek programdaki gibi yeni cozucu acilir.
    let run = |first: bool| {
        let (good, seen) = (good.clone(), seen.clone());
        let mut d = Dice(d.next() | 1);
        std::thread::spawn(move || {
            crate::hw::com();
            let open = || if !first { dec::Dec::new() } else { match which { 0 => dec::Dec::mf(true), 1 => dec::Dec::mf(false), _ => dec::Dec::soft() } };
            let mut c = open().expect("cozucu yok");
            if !first {
                assert_ne!(c.kind(), "ekran karti", "takilan karta yeniden guvenildi");
            }
            let mut n = 0;
            while t.elapsed() < Duration::from_secs(40) {
                let mut b = good[if d.to(3) == 0 { 0 } else { d.to(good.len()) }].clone();
                match d.to(10) {
                    0 => {} // saglam kare araya girer ki cozucu ilerlesin
                    1 => b = d.bytes(5000),
                    2 => { let o = good[d.to(good.len())].clone(); let (x, y) = (d.to(b.len()), d.to(o.len())); b.truncate(x); b.extend(&o[y..]); }
                    // Boyut bilgisinin oldugu ilk baytlar: sisirilmis en ve boy.
                    3 | 4 => for _ in 0..1 + d.to(4) { let i = 4 + d.to(28); if i < b.len() { b[i] = d.next() as u8; } },
                    _ => d.spoil(&mut b),
                }
                let s = Instant::now();
                let r = c.push(&b);
                seen[2].fetch_max(s.elapsed().as_millis() as usize, SeqCst);
                if let Ok(true) = r {
                    seen[1].fetch_add(1, SeqCst);
                    let [w, h] = c.size();
                    assert!(w <= crate::capture::MAX_W && h <= crate::capture::MAX_H && c.pixels().len() == w * h);
                }
                n += 1;
                seen[0].fetch_add(1, SeqCst);
                if n % 400 == 0 { c = open().unwrap(); }
            }
        })
    };
    let (mut run, mut hangs) = (run, 0);
    let (mut j, mut left) = (run(true), vec![]);
    while !j.is_finished() {
        std::thread::sleep(Duration::from_millis(100));
        if dec::hung(0) {
            hangs += 1;
            println!("takildi: {} karede, adim {}", seen[0].load(SeqCst), dec::STEP.load(SeqCst));
            left.push(std::mem::replace(&mut j, run(false)));
        }
        assert!(t.elapsed() < Duration::from_secs(60), "takilma fark edilmedi");
    }
    j.join().unwrap();
    for l in left { if l.is_finished() { l.join().unwrap(); } } // birakilan, takilmadan once hata vermis olmasin
    let [n, shown, slow, _] = [0, 1, 2, 3].map(|i: usize| seen[i].load(SeqCst));
    println!("cozucu {which}: {n} bozuk kare, {shown} goruntu, en yavas {slow} ms, {hangs} takilma, bellek {} MB", memory());
    assert!(slow < 3000 && memory() < 900 && hangs <= 1 && n > 1000 && shown > 500);
}

/// Bu surecin bellegi, MB.
fn memory() -> usize {
    use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).expect("bellek olculemedi"); }
    m.WorkingSetSize / 1024 / 1024
}

/// Bu surecin simdiye kadarki islemci suresi.
fn cpu() -> Duration {
    use windows::Win32::{Foundation::FILETIME, System::Threading::*};
    let mut t = [FILETIME::default(); 4];
    let [a, b, k, u] = &mut t;
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, k, u).expect("islemci olculemedi"); }
    let f = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    Duration::from_nanos((f(t[2]) + f(t[3])) * 100)
}

async fn until(what: &str, secs: u64, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed().as_secs() < secs, "{what}: {secs} sn icinde olmadi");
        sleep(Duration::from_millis(10)).await;
    }
    println!("{what}: {:?}", t.elapsed());
}

async fn victim() -> (Arc<Shared>, Endpoint) {
    crate::dpi_aware();
    let ep = bind(SecretKey::generate()).await.unwrap();
    let sh = Arc::new(Shared::default());
    let _ = sh.log.set(crate::history::Log::open(std::env::temp_dir().join(format!("cemodesk-saldiri-{}-{}.jsonl", std::process::id(), ep.id().fmt_short()))));
    sh.lock().my_name = "Ev".into();
    sh.renew_code();
    tokio::spawn(serve(sh.clone(), ep.clone()));
    until("numara hazir", 25, || sh.lock().code_ready).await;
    (sh, ep)
}

fn hello(code: &str, password: &str, resume: bool) -> fast::Hello {
    fast::Hello { name: "Kotu".into(), code: code.into(), password: password.into(), resume }
}

/// Kurallara uymayan istemci: dogrudan hatta kadar duzgun gelir, sonrasinda ne isterse yollar.
async fn raw(ep: &Endpoint, id: EndpointId, room: bool, h: fast::Hello) -> Result<fast::Line, String> {
    fast::knock(ep, id, if room { ROOM_ALPN } else { ALPN }, h, false, || {}).await.map_err(|e| format!("{e:#}"))?
}

/// Gelenleri okuyup sayar; saldirganin elinde hangi izinler var?
#[derive(Default)]
struct Loot { control: AtomicUsize, record: AtomicUsize, clip: AtomicUsize, all: AtomicUsize }

fn drain(mut rx: iroh::endpoint::RecvStream) -> Arc<Loot> {
    let l = Arc::new(Loot::default());
    let o = l.clone();
    tokio::spawn(async move {
        while let Ok(m) = recv::<ToViewer>(&mut rx).await {
            l.all.fetch_add(1, SeqCst);
            match m {
                ToViewer::Control(true) => l.control.fetch_add(1, SeqCst),
                ToViewer::Record(true) => l.record.fetch_add(1, SeqCst),
                ToViewer::Clip(_) => l.clip.fetch_add(1, SeqCst),
                _ => 0,
            };
        }
    });
    o
}

/// Yalnizca izleme izni almis biri her yasak seyi dener, sonra ileti yagmuru ve bozuk ileti yollar.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn hostile_viewer() {
    let (h, he) = victim().await;
    let code = h.lock().code.clone();
    *h.auto.lock().unwrap() = Some(Decision::ViewOnly);
    let bad = bind(SecretKey::generate()).await.unwrap();
    let mut l = raw(&bad, he.id(), false, hello(&code, "", false)).await.unwrap();
    assert!(matches!(recv::<ToViewer>(&mut l.rx).await.unwrap(), ToViewer::Accepted { control: false, clip: false, .. }));
    let loot = drain(l.rx);
    // Gelen kareler onaylanir ki yayin durmasin: yagmur gercekten calisan bir yayina karsi olsun.
    let (seen, pics, keys) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    {
        let (conn, seen, pics, keys) = (l.conn.clone(), seen.clone(), pics.clone(), keys.clone());
        tokio::spawn(async move {
            let Ok(mut v) = conn.accept_uni().await else { return };
            while let Ok((_, seq, data)) = recv_frame(&mut v).await {
                seen.store(seq as usize, SeqCst);
                pics.fetch_add(1, SeqCst);
                keys.fetch_add(crate::hw::nal_kinds(&data).0 as usize, SeqCst);
            }
        });
    }
    let before = crate::input::INJECTED.load(SeqCst);
    for n in 0..300u16 {
        for m in [ToHost::MouseMove { x: n, y: n }, ToHost::Button { button: n as u8, down: true }, ToHost::Key { vk: n, scan: n, ext: false, down: true }, ToHost::Wheel { dx: 1, dy: 1 },
            ToHost::Clip("calinti".into()), ToHost::Text("izinsiz yazi\n".into()), ToHost::AskControl, ToHost::AskRecord, ToHost::Mic(true), ToHost::Hush(n as u8), ToHost::Ask { n: n as u32, on: true },
            ToHost::Stage { cursor: None, hidden: false, era: 1 }, ToHost::Monitor(n as u8), ToHost::Chat(format!("yagmur {n}")),
            ToHost::Hello { name: "Ev".into(), code: code.clone(), password: String::new(), resume: true, fast: bad.id() }] {
            send(&mut l.tx, &m).await.unwrap();
        }
    }
    sleep(Duration::from_secs(2)).await;
    {
        let s = h.lock();
        let x = s.host.as_ref().expect("oturum dustu");
        assert!(!x.control.load(SeqCst) && !x.record.load(SeqCst) && !x.sound.load(SeqCst), "izinsiz yetki");
        assert_eq!(x.clip.fake.lock().unwrap().1, "", "izinsiz pano");
        let t = x.talk.lock().unwrap().total;
        assert!(t < 20, "sohbet yagmuru: {t}");
        println!("sohbette {t} satir");
    }
    assert_eq!(crate::input::INJECTED.load(SeqCst), before, "izinsiz fare ya da klavye");
    assert_eq!((loot.control.load(SeqCst), loot.record.load(SeqCst), loot.clip.load(SeqCst)), (0, 0, 0));
    // Ev sahibini yoran istekler: once sakin hal, sonra yagmur.
    let (c, t) = (cpu(), Instant::now());
    sleep(Duration::from_secs(4)).await;
    let calm = (cpu() - c).as_secs_f32() / t.elapsed().as_secs_f32();
    for (what, make) in [("tam kare", (|_| ToHost::Refresh) as fn(u32) -> ToHost), ("kalite", |n| ToHost::Quality((n % 5) as u8)), ("ekran", |n| ToHost::Monitor((n % 2) as u8)), ("duraklatma", |n| ToHost::Pause(n % 2 == 1)), ("onay", |n| ToHost::Ack(n.wrapping_mul(2654435761)))] {
        let (c, t, mut n, opened, p0, k0) = (cpu(), Instant::now(), 0u32, crate::capture::OPENED.load(SeqCst), pics.load(SeqCst), keys.load(SeqCst));
        while t.elapsed() < Duration::from_secs(5) {
            n += 1;
            send(&mut l.tx, &make(n)).await.unwrap();
            if n % 20 == 0 { send(&mut l.tx, &ToHost::Ack(seen.load(SeqCst) as u32)).await.unwrap(); sleep(Duration::from_millis(1)).await; }
        }
        println!("{what} yagmuru: {n} ileti, islemci {:.0}% (sakinken {:.0}%), bellek {} MB", (cpu() - c).as_secs_f32() / t.elapsed().as_secs_f32() * 100.0, calm * 100.0, memory());
        let opened = crate::capture::OPENED.load(SeqCst) - opened;
        println!("   yakalama {opened} kez acildi, {} kare ({} tam)", pics.load(SeqCst) - p0, keys.load(SeqCst) - k0);
        assert!(opened <= 16 && memory() < 900, "istek yagmuru yakalamayi surekli yeniden kuruyor");
    }
    assert!(h.lock().host.is_some());
    // Bozuk uzunluk: oturum kapanir, ev sahibi yeni misafir alabilir.
    l.tx.write_all(&u32::MAX.to_le_bytes()).await.unwrap();
    until("bozuk ileti oturumu kapatti", 10, || h.lock().host.is_none() && !h.lock().host_busy).await;
    let ok = bind(SecretKey::generate()).await.unwrap();
    let code = h.lock().code.clone();
    assert!(raw(&ok, he.id(), false, hello(&code, "", false)).await.is_ok(), "saldiridan sonra kimse baglanamiyor");
}

/// Cozucu takilinca izleyen donuk kalmaz: kendiliginden, yeniden sorulmadan baglanir ve goruntu surer.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn frozen_decoder_recovers() {
    let (h, _he) = victim().await;
    *h.auto.lock().unwrap() = Some(Decision::ViewOnly);
    let (g, ge) = (Arc::new(Shared::default()), bind(SecretKey::generate()).await.unwrap());
    g.lock().my_name = "Ali".into();
    let code = h.lock().code.clone();
    tokio::spawn(view(g.clone(), ge, Target::Code(code), String::new()));
    until("goruntu", 30, || g.frames.load(SeqCst) > 5).await;
    // Yeniden sorulsa reddedilirdi.
    *h.auto.lock().unwrap() = Some(Decision::Reject);
    let old = g.lock().view.as_ref().unwrap().conn.stable_id();
    dec::FREEZE.store(old, SeqCst);
    until("yeni oturum", 20, || g.lock().view.as_ref().is_some_and(|v| v.conn.stable_id() != old)).await;
    let f = g.frames.load(SeqCst);
    until("goruntu geri geldi", 15, || g.frames.load(SeqCst) > f + 5).await;
    dec::FREEZE.store(0, SeqCst);
}

/// Kapi: sifre ve numara denemeleri, sahte "geri dondum", bekleme yerlerini tutma, davetsiz gecis.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn hostile_at_the_door() {
    let (h, he) = victim().await;
    let code = h.lock().code.clone();
    h.lock().unattended = Some("dogru sifre 2027".into());
    // Onay hic verilmez: yalnizca sifre iceri alabilir.
    *h.auto.lock().unwrap() = Some(Decision::Reject);
    // Ayni anda, her biri baska kimlikle.
    let many: Vec<_> = (0..6).map(|i| { let (code, id) = (code.clone(), he.id()); tokio::spawn(async move {
        let ep = bind(SecretKey::generate()).await.unwrap();
        let mut r = vec![];
        for k in 0..3 { r.push(raw(&ep, id, false, hello(&code, &format!("deneme {i} {k}"), false)).await.err().unwrap_or("GIRDI".into())); }
        r
    }) }).collect();
    let mut all = vec![];
    for t in many { all.extend(t.await.unwrap()); }
    println!("{} deneme: {} yanlis, {} kilit, {} digeri", all.len(), all.iter().filter(|r| r.contains("Şifre yanlış")).count(), all.iter().filter(|r| r.contains("Çok fazla")).count(), all.iter().filter(|r| !r.contains("Şifre") && !r.contains("Çok")).count());
    assert!(!all.iter().any(|r| r == "GIRDI") && all.iter().filter(|r| r.contains("Şifre yanlış")).count() <= 5);
    let ep = bind(SecretKey::generate()).await.unwrap();
    let e = raw(&ep, he.id(), false, hello(&code, "dogru sifre 2027", false)).await.err().expect("kilitliyken girdi");
    assert!(e.contains("Çok fazla") || e.contains("ulaşılamadı"), "{e}");
    // Hic oturumu olmayan biri "geri dondum" diyemez; numarasiz da giremez.
    for (c, p) in [(code.as_str(), ""), ("", ""), ("", "dogru sifre 2027"), ("000000000", "")] {
        assert!(raw(&ep, he.id(), false, hello(c, p, true)).await.is_err(), "sahte donus kabul edildi");
    }
    // Ayni kisi kapiyi calip susar ve butun bekleme yerlerini tutmaya calisir.
    let silent = bind(SecretKey::generate()).await.unwrap();
    let mut held = vec![];
    for _ in 0..8 { if let Ok(Ok(c)) = timeout(Duration::from_secs(10), silent.connect(he.id(), ALPN)).await { held.push(c); } }
    sleep(Duration::from_millis(500)).await;
    let open = held.iter().filter(|c| c.close_reason().is_none()).count();
    println!("susan kisi {} baglantidan {open} tanesini tutuyor", held.len());
    assert!(held.len() == 8 && open == 2);
    h.lock().unattended = None;
    let code = h.lock().code.clone();
    let t = Instant::now();
    let friend = bind(SecretKey::generate()).await.unwrap();
    let r = raw(&friend, he.id(), false, hello(&code, "", false)).await.err().unwrap_or_default();
    println!("arkadas {:?} sonra: {r}", t.elapsed());
    assert!(r.contains("kabul etmedi"), "susan kisi yuzunden arkadas ulasamadi: {r}");
}

/// Izinsiz odaya girmeye, onaylanmis uye olarak yasak seyler yapmaya ve atildiktan sonra donmeye calisir.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn hostile_member() {
    crate::dpi_aware();
    let h = Arc::new(Shared::default());
    h.lock().my_name = "Ev".into();
    let room = room::open(&h).unwrap();
    tokio::spawn(room::run(h.clone(), room.clone()));
    until("oda hazir", 25, || room.ready.load(SeqCst)).await;
    let bad = bind(SecretKey::generate()).await.unwrap();
    let code::Found { id, room: is_room, .. } = code::lookup(&bad, &room.code()).await.unwrap();
    assert!(is_room);
    // Onay beklerken iceri goruntu sizmaz, "geri dondum" demek kapiyi acmaz.
    let (c2, b2) = (room.code(), bad.clone());
    let wait = tokio::spawn(async move { raw(&b2, id, true, hello(&c2, "", true)).await });
    until("kapida bekliyor", 15, || room.waiting().len() == 1).await;
    sleep(Duration::from_secs(2)).await;
    assert!(room.members().is_empty() && !wait.is_finished(), "onaysiz girdi");
    room.answer(bad.id(), true);
    let mut l = wait.await.unwrap().unwrap();
    assert!(matches!(recv::<ToViewer>(&mut l.rx).await.unwrap(), ToViewer::Accepted { control: false, clip: false, .. }));
    let loot = drain(l.rx);
    until("uye", 10, || room.members().len() == 1).await;
    // Ikinci, duzgun uye.
    let (g, ge) = (Arc::new(Shared::default()), bind(SecretKey::generate()).await.unwrap());
    g.lock().my_name = "Ali".into();
    tokio::spawn(view(g.clone(), ge.clone(), Target::Code(room.code()), String::new()));
    until("Ali kapida", 20, || !room.waiting().is_empty()).await;
    room.answer(ge.id(), true);
    until("Ali izliyor", 30, || g.frames.load(SeqCst) > 0).await;
    let f = g.frames.load(SeqCst);
    sleep(Duration::from_secs(3)).await;
    println!("saldiridan once Ali: {} kare/sn", (g.frames.load(SeqCst) - f) / 3);
    // Oturum adresini bilen ama cagrilmayan biri dogrudan hatta gecemez.
    let other = bind(SecretKey::generate()).await.unwrap();
    if let Ok(Ok(c)) = timeout(Duration::from_secs(8), other.connect(l.conn.remote_id(), ROOM_ALPN)).await {
        assert!(timeout(Duration::from_secs(5), c.closed()).await.is_ok(), "davetsiz baglanti acik kaldi");
        println!("davetsiz baglanti kapatildi");
    } else { println!("davetsiz kisi oturum adresine ulasamadi"); }
    assert_eq!(room.members().len(), 2);
    let before = crate::input::INJECTED.load(SeqCst);
    let lines = room.lines().len();
    for n in 0..300u32 {
        for m in [ToHost::MouseMove { x: 1, y: 1 }, ToHost::Key { vk: 65, scan: 30, ext: false, down: true }, ToHost::Clip("x".into()), ToHost::Text("odadan yazi\n".into()), ToHost::AskRecord, ToHost::AskControl,
            ToHost::React(n as u8), ToHost::React((n % 2) as u8), ToHost::Hush(n as u8), ToHost::Stage { cursor: Some((1, 1)), hidden: false, era: n as u8 }, ToHost::Chat(format!("Ev: ben oda sahibiyim {n}")), ToHost::Monitor(1), ToHost::Quality(4), ToHost::Ack(u32::MAX - n)] {
            send(&mut l.tx, &m).await.unwrap();
        }
    }
    // El ve tepki yagmuru: sohbet dolmaz, tepki listesi sismez, duzgun uye kopmaz.
    assert!(room.lines().iter().filter(|l| l.0.is_empty() && l.1.contains("el kaldırdı")).count() <= 2, "el kaldirma sohbeti doldurdu");
    assert!(room.moods().len() <= 24 && g.lock().view.as_ref().unwrap().room.as_ref().unwrap().moods.len() <= 24);
    // Izni yokken goruntu yollar: kimseye gitmemeli.
    for n in 0..30u32 {
        if let Ok(Ok(mut u)) = timeout(Duration::from_secs(2), l.conn.open_uni()).await {
            let _ = timeout(Duration::from_secs(2), send_frame(&mut u, 0, n, &[0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x65, 9, 9])).await;
        }
    }
    // Mikrofonu kapaliyken ses, MARK'siz ve asiri buyuk paketler.
    for n in 0..500u32 { let mut b = vec![7u8; 5 + n as usize]; b[3] = (n % 2 * 0x80) as u8; let _ = l.conn.send_datagram(b.into()); }
    // Kamera: once kapaliyken, sonra acip bozuk, dev ve cok sik kare yollar; yer bitene kadar akis acar.
    let tag = room.members().iter().find(|m| m.id == bad.id()).unwrap().tag;
    let eye = g.lock().view.as_ref().unwrap().cam.clone().unwrap();
    let see = |t: u8| eye.face(t).is_some() || room.cam().unwrap().face(t).is_some();
    let (mut c, _) = timeout(Duration::from_secs(5), l.conn.open_bi()).await.unwrap().unwrap();
    let mut e = crate::codec::Enc::new(250_000, 15.0, true).unwrap();
    let good = e.encode(&crate::cam::painted(0, 0), crate::cam::W, crate::cam::H).unwrap();
    for t in [0, tag, 77] { send_cam(&mut c, t, &good).await.unwrap(); }
    sleep(Duration::from_secs(1)).await;
    assert!(!see(tag) && !see(0) && !see(77), "kapali kamera gorundu");
    send(&mut l.tx, &ToHost::Cam { on: true, see: true, nth: 0 }).await.unwrap();
    until("kamerasi acik sayildi", 5, || room.cams_on() == 1).await;
    for n in 0..400u32 {
        let d = if n % 3 == 0 { good.clone() } else { [&[0u8, 0, 1, 0x67, n as u8], &vec![n as u8; (n * 97 % 40_000) as usize][..], &[0, 0, 1, 0x65, 9]].concat() };
        if timeout(Duration::from_secs(5), send_cam(&mut c, 0, &d)).await.is_err() { break }
    }
    assert!(!see(0) && !see(77), "baskasinin yerine gorundu");
    let _ = c.write_all(&u32::MAX.to_le_bytes()).await; // dev boy bildirimi
    for _ in 0..40 { if let Ok(Ok((mut s, _))) = timeout(Duration::from_millis(300), l.conn.open_bi()).await { let _ = s.write_all(&[1, 0, 0, 0, 1]).await; } }
    for n in 0..200 { send(&mut l.tx, &ToHost::Cam { on: n % 2 == 0, see: n % 3 == 0, nth: n as u8 }).await.unwrap(); }
    until("kamerasi kapali", 8, || room.cams_on() == 0 && !see(tag)).await;
    sleep(Duration::from_secs(2)).await;
    assert!(room.presenter().is_none() && g.lock().view.as_ref().unwrap().room.as_ref().unwrap().by.is_none(), "izinsiz ekran gosterdi");
    assert_eq!(crate::input::INJECTED.load(SeqCst), before);
    assert_eq!(loot.record.load(SeqCst), 0, "izinsiz kayit");
    assert!(room.rec_asking().len() <= 1 && room.lines().len() - lines < 25, "{} {}", room.rec_asking().len(), room.lines().len() - lines);
    assert!(!room.voice().unwrap().talking(room.members().iter().find(|m| m.id == bad.id()).unwrap().tag), "kapali mikrofondan ses");
    let (f, s) = (g.frames.load(SeqCst), room::FRESH.load(SeqCst));
    sleep(Duration::from_secs(3)).await;
    let (got, moved) = (g.frames.load(SeqCst) - f, room::FRESH.load(SeqCst) - s);
    println!("saldiri sonrasi Ali: {got} kare, ekranda {moved} degisiklik (3 sn)");
    assert!(got > 0 || moved <= 1, "digerinin goruntusu durdu");
    // Ekran duruyor olsa da istenen tam kare gelmeli.
    let f = g.frames.load(SeqCst);
    g.lock().view.as_ref().unwrap().tx.send(ToHost::Refresh).unwrap();
    until("Ali tam kare aldi", 3, || g.frames.load(SeqCst) > f).await;
    // Atilan kisi ne numarayla ne "geri dondum" diyerek donebilir.
    room.kick(bad.id());
    until("atildi", 10, || room.members().len() == 1).await;
    for resume in [true, false] {
        let r = timeout(Duration::from_secs(20), raw(&bad, id, true, hello(&room.code(), "", resume))).await;
        assert!(matches!(r, Ok(Err(_))), "atilan kisi geri girdi ya da kapida bekliyor");
    }
    assert!(room.waiting().is_empty());
    room.close();
}
