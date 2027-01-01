//! IP adresini kapidaki kisiden gizler. Herkes once "kapi"ya gelir: bu baglanti yalnizca ortak
//! aktarma sunucusundan gecer, iki taraf birbirinin adresini goremez. Onaydan sonra oturum, yalnizca
//! o oturum icin acilmis yeni bir uc noktaya tasinir ve ancak orada dogrudan baglanti aranir.
use crate::{net::{APPROVAL_SECS, Shared, builder}, proto::*};
use anyhow::{Context, Result, anyhow, bail};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::{Connection, ConnectionError, RecvStream, SendStream}};
use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};
use tokio::{sync::oneshot, time::timeout};

/// Kapi: IP tasiyicisi hic yok, bu yuzden adres sizdiramaz.
pub async fn door(key: SecretKey, alpn: &[u8]) -> Result<Endpoint> {
    Ok(builder(key).alpns(vec![alpn.to_vec()]).clear_ip_transports().bind().await?)
}

/// Birakilinca duzgun kapanir (kapanis nedeni karsiya ulassin diye arka planda).
pub struct Own(pub Endpoint);

impl Drop for Own {
    fn drop(&mut self) {
        let ep = self.0.clone();
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(async move {
                // "Kesildi" haberi yolda kaybolursa yeniden gonderilebilsin.
                tokio::time::sleep(Duration::from_secs(2)).await;
                let _ = timeout(Duration::from_secs(5), ep.close()).await;
            });
        }
    }
}

type Expected = Arc<Mutex<HashMap<EndpointId, oneshot::Sender<Connection>>>>;

/// Onaylananlarin dogrudan baglandigi uc nokta. Kimligini yalnizca onaylanan ogrenir.
pub struct Fast { ep: Own, wait: Expected, accept: tokio::task::AbortHandle }

impl Drop for Fast {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl Fast {
    pub async fn new(alpn: &[u8], relay_only: bool) -> Result<Self> {
        let mut b = builder(SecretKey::generate()).alpns(vec![alpn.to_vec()]);
        if relay_only {
            b = b.clear_ip_transports();
        }
        let ep = b.bind().await?;
        let wait = Expected::default();
        let (e, w) = (ep.clone(), wait.clone());
        let accept = tokio::spawn(async move {
            let slots = Arc::new(tokio::sync::Semaphore::new(16));
            while let Some(inc) = e.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else { inc.refuse(); continue };
                let w = w.clone();
                tokio::spawn(async move {
                    let _slot = slot;
                    if let Ok(Ok(c)) = timeout(Duration::from_secs(15), async { inc.await }).await {
                        // Beklenmeyen kimse giremez; beklenen de yalnizca bir kez.
                        let to = w.lock().unwrap_or_else(|e| e.into_inner()).remove(&c.remote_id());
                        match to {
                            Some(t) => { let _ = t.send(c); }
                            None => c.close(0u8.into(), b"beklenmiyor"),
                        }
                    }
                });
            }
        }).abort_handle();
        Ok(Self { ep: Own(ep), wait, accept })
    }

    /// Hazir bekleyeni alir ve yerine yenisini acar: yeni uc noktanin sunucu secmesi 3 saniye surer.
    /// Her uc nokta tek oturumluk, eski bir misafir sonraki oturumda adresi buradan ogrenemez.
    pub async fn take(sh: &Arc<Shared>) -> Result<Self> {
        let ready = sh.spare.lock().unwrap_or_else(|e| e.into_inner()).take();
        Self::refill(sh);
        match ready {
            Some(f) => Ok(f),
            None => Self::new(ALPN, sh.relays()).await,
        }
    }

    pub fn refill(sh: &Arc<Shared>) {
        let sh = Arc::downgrade(sh);
        tokio::spawn(async move {
            let Some(relays) = sh.upgrade().map(|s| s.relays()) else { return };
            // Ag yoksa yedek olmaz; o zaman sirasi gelince acilir.
            if let Ok(f) = Self::new(ALPN, relays).await && let Some(sh) = sh.upgrade() {
                sh.spare.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(f);
            }
        });
    }

    /// Onaylanan kisiyi kapidan buraya alir.
    pub async fn invite(&self, door: &Connection, tx: &mut SendStream, theirs: EndpointId) -> Result<(Connection, SendStream, RecvStream, u8)> {
        let (a, b) = oneshot::channel();
        self.wait.lock().unwrap_or_else(|e| e.into_inner()).insert(theirs, a);
        let _ = timeout(Duration::from_secs(5), self.ep.0.online()).await;
        let go = async {
            send(tx, &ToViewer::Go(self.ep.0.addr())).await?;
            let c = b.await?;
            let (tx, mut rx) = c.accept_bi().await?;
            let (ToHost::Refresh, caps) = recv_caps(&mut rx, MAX_HELLO).await? else { bail!("beklenmeyen mesaj") };
            Ok::<_, anyhow::Error>((c, tx, rx, caps))
        };
        let r = tokio::select! {
            r = timeout(Duration::from_secs(30), go) => r.map_err(|_| anyhow!("tasinma zaman asimi")).and_then(|r| r),
            _ = left(door) => Err(anyhow!("vazgecildi")),
        };
        self.wait.lock().unwrap_or_else(|e| e.into_inner()).remove(&theirs);
        r
    }

    pub async fn close(&self) {
        let _ = timeout(Duration::from_secs(3), self.ep.0.close()).await;
    }
}

/// Kapidaki vazgecti. Tasinirken kapinin kapanmasi vazgecme sayilmaz.
async fn left(door: &Connection) {
    if matches!(door.closed().await, ConnectionError::ApplicationClosed(c) if c.reason == MOVED) {
        std::future::pending::<()>().await;
    }
}

const MOVED: &[u8] = b"tasindi";

/// Iptal edilse de kapi baglantisi kapanir.
struct Shut(Connection);
impl Drop for Shut {
    fn drop(&mut self) {
        self.0.close(0u8.into(), b"kapatildi");
    }
}

/// Kurulmus oturum hatti. `ep` hatla birlikte yasar.
pub struct Line { pub conn: Connection, pub tx: SendStream, pub rx: RecvStream, pub ep: Own }

pub struct Hello { pub name: String, pub code: String, pub password: String, pub resume: bool }

/// Karsida CemoDesk var ama bizim konustugumuz surumu tanimiyor.
fn other_version(e: &dyn std::error::Error) -> bool {
    let mut e = Some(e);
    while let Some(x) = e {
        if x.to_string().contains("known protocol") {
            return true;
        }
        e = x.source();
    }
    false
}

/// Kapiyi calar, onaylanirsa dogrudan hatta gecer. Ok(Err(neden)): karsi taraf geri cevirdi.
pub async fn knock(door_ep: &Endpoint, id: EndpointId, alpn: &[u8], h: Hello, relay_only: bool, waiting: impl FnOnce()) -> Result<std::result::Result<Line, String>> {
    const LOST: &str = "Karşı tarafa ulaşılamadı. Orada CemoDesk açık ve aynı sürüm olmalı.";
    let key = SecretKey::generate();
    let me = key.public();
    let mine = {
        let mut b = builder(key).alpns(vec![]);
        if relay_only {
            b = b.clear_ip_transports();
        }
        tokio::spawn(async move { b.bind().await.map(Own) })
    };
    #[cfg(test)]
    let t0 = std::time::Instant::now();
    let wait = Duration::from_secs(if h.resume { 10 } else { 30 });
    let door = Shut(match timeout(wait, door_ep.connect(id, alpn)).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) if other_version(&e) => return Ok(Err(crate::update::mismatch().into())),
        _ => bail!(LOST),
    });
    let (mut tx, mut rx) = timeout(Duration::from_secs(20), door.0.open_bi()).await.context(LOST)??;
    send_caps(&mut tx, &ToHost::Hello { name: h.name, code: h.code, password: h.password, resume: h.resume, fast: me }).await?;
    waiting();
    #[cfg(test)]
    println!("  kapi {:?}", t0.elapsed());
    let to = match timeout(Duration::from_secs(APPROVAL_SECS + 20), recv_max(&mut rx, MAX_HELLO)).await?? {
        ToViewer::Go(a) => a,
        ToViewer::Rejected(why) => return Ok(Err(crate::proto::clean_text(&why).chars().take(200).collect())),
        _ => bail!("beklenmeyen mesaj"),
    };
    #[cfg(test)]
    println!("  onay ve adres {:?}", t0.elapsed());
    let ep = mine.await??;
    let conn = timeout(Duration::from_secs(20), ep.0.connect(crate::safe::clean(to), alpn)).await.ok().and_then(|r| r.ok()).context("Onaylandı ama bağlantı kurulamadı. Yeniden dene.")?;
    let (mut tx, rx) = timeout(Duration::from_secs(20), conn.open_bi()).await.context(LOST)??;
    send_caps(&mut tx, &ToHost::Refresh).await?;
    door.0.close(0u8.into(), MOVED);
    #[cfg(test)]
    println!("  tasindi {:?}", t0.elapsed());
    Ok(Ok(Line { conn, tx, rx, ep }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Surumler uyusmayinca "ulasilamadi" degil, guncelleme gerektigi soylenir.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn other_version_is_recognised() {
        let host = door(SecretKey::generate(), b"cemotex/2").await.unwrap();
        host.online().await;
        let ep = host.clone();
        tokio::spawn(async move { while let Some(i) = ep.accept().await { let _ = i.await; } });
        let me = door(SecretKey::generate(), ALPN).await.unwrap();
        let h = Hello { name: "a".into(), code: String::new(), password: String::new(), resume: false };
        let r = knock(&me, host.id(), ALPN, h, false, || {}).await;
        let why = r.unwrap().err().unwrap();
        println!("{why}");
        assert!(why.contains("Sürümleriniz farklı"));
    }

    /// Kapiyi calan, dogrudan baglanabilen bir uc noktayla bile adresimizi ogrenemez.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn door_hides_address() {
        let host = door(SecretKey::generate(), ALPN).await.unwrap();
        host.online().await;
        assert!(host.addr().addrs.iter().all(|a| a.is_relay()), "{:?}", host.addr());
        let h = host.clone();
        tokio::spawn(async move { while let Some(i) = h.accept().await { tokio::spawn(async move { if let Ok(c) = i.await { c.closed().await; } }); } });
        let code = crate::code::new_code();
        let me = host.id();
        let (rtx, rrx) = oneshot::channel();
        let c2 = code.clone();
        tokio::spawn(async move { crate::code::publish(c2, me, false, String::new, move || { let _ = rtx.send(()); }).await });
        rrx.await.unwrap();
        // Saldirgan: IP'si acik, normal bir uc nokta.
        let spy = builder(SecretKey::generate()).bind().await.unwrap();
        spy.online().await;
        assert!(spy.addr().addrs.iter().any(|a| !a.is_relay()), "saldirganin IP'si acik olmali");
        let (a, b) = tokio::join!(spy.connect(host.id(), ALPN), crate::code::connect(&spy, &code));
        let (a, b) = (a.unwrap(), b.unwrap());
        for _ in 0..60 {
            for (n, c) in [("kapi", &a), ("numara", &b)] {
                assert!(c.paths().iter().all(|p| !p.is_ip()), "{n}: adres goruldu");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(a.close_reason().is_none());
        // Ayni saldirgan, adresi olan bir uc noktaya dogrudan ulasabiliyor: olcum gecerli.
        let open = Fast::new(ALPN, false).await.unwrap();
        open.ep.0.online().await;
        let (t, r) = oneshot::channel();
        open.wait.lock().unwrap().insert(spy.id(), t);
        let c = spy.connect(open.ep.0.addr(), ALPN).await.unwrap();
        let _keep = r.await.unwrap();
        let t = std::time::Instant::now();
        while !c.paths().iter().any(|p| p.is_ip()) {
            assert!(t.elapsed().as_secs() < 10, "karsilastirma baglantisi dogrudan kurulamadi");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Davetsiz biri dogrudan uc noktanin kimligini bilse de atilir.
        let c = spy.connect(open.ep.0.addr(), ALPN).await.unwrap();
        timeout(Duration::from_secs(5), c.closed()).await.unwrap();
    }
}
