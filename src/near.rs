//! Arkadas listesindeki yesil nokta. Iki taraf da bunu acmis ve birbirini listesine eklemisse gorunur.
//! Soru kapidan, yani yalnizca aktarma sunucusundan gecer: kimse bu yolla digerinin IP adresini ogrenemez.
//! Cevap tek bir kapanis kodudur; ad, numara ya da baska bilgi gitmez.
use crate::{net::{Shared, State}, perm::Mode};
use iroh::{Endpoint, EndpointId, endpoint::{Connection, ConnectionError}};
use std::{collections::HashMap, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}}, time::{Duration, Instant}};
use tokio::time::timeout;

pub const ALPN: &[u8] = b"cemotex-var/1";
const EVERY: Duration = Duration::from_secs(60);
/// Ayni kisi daha sik sorarsa cevap verilmez.
const GAP: Duration = Duration::from_secs(5);
/// Bu sureden eski bilgi gosterilmez.
const FRESH: Duration = Duration::from_secs(150);
const YES: u32 = 1;

#[derive(Default)]
pub struct Near {
    /// Kullanici acti mi? Kapaliyken ne sorulur ne cevap verilir.
    pub on: AtomicBool,
    /// Son olumlu cevap ve ust uste kac kez ulasilamadigi.
    seen: Mutex<HashMap<String, (Instant, u8)>>,
    /// Son cevap verdigim an; yalnizca listedekiler yazilir, bu yuzden buyumez.
    told: Mutex<HashMap<String, Instant>>,
    wake: tokio::sync::Notify,
    /// Ayar her degistiginde artar: eski taramanin kalani durur, gec gelen cevabi yazilmaz.
    turn: std::sync::atomic::AtomicU32,
}

impl Near {
    pub fn set(&self, on: bool) {
        self.on.store(on, SeqCst);
        self.turn.fetch_add(1, SeqCst);
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.wake.notify_one();
    }

    #[cfg(feature = "onizleme")]
    pub fn sample(&self, id: &str) {
        self.on.store(true, SeqCst);
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), (Instant::now(), 0));
    }

    pub fn is(&self, id: &str) -> bool {
        self.on.load(SeqCst) && self.seen.lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|s| s.0.elapsed() < FRESH)
    }

    /// true: liste degisti.
    fn heard(&self, id: &str, yes: Option<bool>) -> bool {
        let mut m = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if !self.on.load(SeqCst) {
            return false; // cevap gelirken kapatildi
        }
        match yes {
            Some(true) => m.insert(id.into(), (Instant::now(), 0)).is_none(),
            Some(false) => m.remove(id).is_some(),
            // Tek kayip paket yuzunden nokta yanip sonmesin.
            None => match m.get_mut(id) {
                Some(s) if s.1 == 0 => { s.1 = 1; false }
                Some(_) => m.remove(id).is_some(),
                None => false,
            },
        }
    }

    fn may_answer(&self, s: &State, id: &str) -> bool {
        if !self.on.load(SeqCst) || s.known.get(id).is_none_or(|k| k.perm.mode == Mode::Block) {
            return false;
        }
        let mut t = self.told.lock().unwrap_or_else(|e| e.into_inner());
        if t.get(id).is_some_and(|t| t.elapsed() < GAP) {
            return false;
        }
        t.retain(|k, _| s.known.contains_key(k));
        t.insert(id.into(), Instant::now());
        true
    }
}

/// Kapiya gelen soru. Kimlik sifreli baglantidan gelir, taklit edilemez.
pub async fn answer(sh: &Shared, conn: &Connection) {
    let yes = { let s = sh.lock(); sh.near.may_answer(&s, &conn.remote_id().to_z32()) };
    conn.close(if yes { YES } else { 0 }.into(), b"");
}

fn busy(s: &State) -> bool {
    s.view.is_some() || s.host.is_some() || s.room.is_some() || s.connecting.is_some()
}

/// None: ulasilamadi.
async fn ask(ep: &Endpoint, id: EndpointId) -> Option<bool> {
    let c = timeout(Duration::from_secs(8), ep.connect(id, ALPN)).await.ok()?.ok()?;
    match timeout(Duration::from_secs(5), c.closed()).await.ok()? {
        ConnectionError::ApplicationClosed(e) => Some(e.error_code == YES.into()),
        _ => None,
    }
}

/// Yalnizca arkadas listesi ekrandayken sorar: pencere gizliyken, biri bagliyken ya da oda acikken susar.
pub async fn watch(sh: Arc<Shared>, ep: Endpoint, showing: impl Fn() -> bool) {
    let mut last = None::<Instant>;
    loop {
        tokio::select! {
            _ = sh.near.wake.notified() => last = None,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
        if !sh.near.on.load(SeqCst) || !showing() || last.is_some_and(|t| t.elapsed() < EVERY) {
            continue;
        }
        let ids: Vec<EndpointId> = {
            let s = sh.lock();
            if !s.online || busy(&s) {
                continue;
            }
            s.known.iter().filter(|k| k.1.perm.mode != Mode::Block).filter_map(|k| EndpointId::from_z32(k.0).ok()).collect()
        };
        last = Some(Instant::now());
        // Ayni anda en fazla dort soru.
        let turn = sh.near.turn.load(SeqCst);
        let (ids, mut set) = (Arc::new(Mutex::new(ids)), tokio::task::JoinSet::new());
        for _ in 0..4 {
            let (ids, sh, ep) = (ids.clone(), sh.clone(), ep.clone());
            set.spawn(async move {
                loop {
                    let Some(id) = ids.lock().unwrap_or_else(|e| e.into_inner()).pop() else { return };
                    let z = id.to_z32();
                    // Bu arada kapatilmis, kisi silinmis ya da bir baglanti baslamis olabilir.
                    let fine = || sh.near.on.load(SeqCst) && sh.near.turn.load(SeqCst) == turn && { let s = sh.lock(); !busy(&s) && s.known.get(&z).is_some_and(|k| k.perm.mode != Mode::Block) };
                    if !fine() {
                        return;
                    }
                    let r = ask(&ep, id).await;
                    if fine() && sh.near.heard(&z, r) {
                        sh.repaint();
                    }
                }
            });
        }
        while set.join_next().await.is_some() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{net, perm::{Known, Perm}};
    use iroh::SecretKey;

    /// Nokta yalnizca iki taraf da actiysa ve birbirini tanıyorsa cikar; IP hicbir yonde gorunmez.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn online_only_when_mutual() {
        let sh = Arc::new(Shared::default());
        let ep = net::bind(SecretKey::generate()).await.unwrap();
        tokio::spawn(net::serve(sh.clone(), ep.clone()));
        let me = net::bind(SecretKey::generate()).await.unwrap();
        ep.online().await;
        me.online().await;
        let id = me.id().to_z32();
        let known = |m: Mode| { sh.lock().known.insert(id.clone(), Known { name: "M".into(), perm: Perm { mode: m, ..Default::default() }, pass: None }); };
        let free = || sh.near.told.lock().unwrap().clear();
        known(Mode::Ask);
        assert_eq!(ask(&me, ep.id()).await, Some(false), "kapaliyken cevap verdi");
        sh.near.set(true);
        assert_eq!(ask(&me, ep.id()).await, Some(true));
        assert_eq!(ask(&me, ep.id()).await, Some(false), "sik soruya cevap verdi");
        free();
        known(Mode::Block);
        assert_eq!(ask(&me, ep.id()).await, Some(false), "engelliye cevap verdi");
        sh.lock().known.clear();
        assert_eq!(ask(&me, ep.id()).await, Some(false), "tanimadigina cevap verdi");
        assert!(sh.near.told.lock().unwrap().is_empty());
        let t = Instant::now();
        assert_eq!(ask(&me, SecretKey::generate().public()).await, None);
        println!("kapali bilgisayar {:?}", t.elapsed());
        let c = me.connect(ep.id(), ALPN).await.unwrap();
        assert!(c.paths().iter().all(|p| !p.is_ip()), "adres goruldu");
        // Soru, asil kapiyi mesgul etmez.
        assert!(!sh.lock().host_busy && sh.lock().pending.is_none());
    }

    /// Bir sorunun internet ve islemci maliyeti (iki taraf birlikte).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn what_the_dot_costs() {
        use windows::Win32::{Foundation::FILETIME, System::Threading::*};
        let cpu = || unsafe {
            let (mut a, mut b, mut k, mut u) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
            GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap();
            (k.dwLowDateTime as u64 + u.dwLowDateTime as u64) as f64 / 1e4
        };
        let sh = Arc::new(Shared::default());
        sh.near.set(true);
        let ep = net::bind(SecretKey::generate()).await.unwrap();
        tokio::spawn(net::serve(sh.clone(), ep.clone()));
        let me = net::bind(SecretKey::generate()).await.unwrap();
        ep.online().await;
        me.online().await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let c0 = cpu();
        tokio::time::sleep(Duration::from_secs(8)).await;
        let idle = (cpu() - c0) / 8.0;
        let (c0, t0, mut bytes) = (cpu(), Instant::now(), 0);
        for _ in 0..20 {
            let c = me.connect(ep.id(), ALPN).await.unwrap();
            c.closed().await;
            let s = c.stats();
            bytes += s.udp_tx.bytes + s.udp_rx.bytes;
        }
        let used = cpu() - c0 - idle * t0.elapsed().as_secs_f64();
        println!("bir soru: {:.1} KB, {:.1} ms islemci, {:?}; bosta {idle:.1} ms/sn", bytes as f64 / 20.0 / 1024.0, used / 20.0, t0.elapsed() / 20);
    }

    #[test]
    fn one_lost_answer_is_forgiven() {
        let n = Near::default();
        assert!(!n.heard("a", Some(true)) && !n.is("a"), "kapaliyken yazilmamali");
        n.set(true);
        assert!(n.heard("a", Some(true)) && n.is("a"));
        assert!(!n.heard("a", None) && n.is("a"));
        assert!(n.heard("a", None) && !n.is("a"));
        assert!(n.heard("a", Some(true)) && n.heard("a", Some(false)) && !n.is("a"));
        n.heard("a", Some(true));
        n.set(false);
        assert!(!n.is("a"));
    }
}
