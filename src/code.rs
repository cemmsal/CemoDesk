//! 9 haneli baglanti numarasi, sunucu kiralamadan.
//!
//! Numaradan (yavas bir ozetle) gecici bir anahtar turetilir. Paylasan PC bu anahtarla bir
//! "bulma noktasi" acar; numarayi bilen ayni anahtari turetip oraya baglanir ve asil kimligi
//! ogrenir. Numara her aciliste ve istenince degisir; asil baglanti yine onay ister.
use anyhow::{Context, Result, anyhow};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::Connection};
use std::time::Duration;
use tokio::time::timeout;

const ALPN: &[u8] = b"cemotex-bul/1";

pub fn new_code() -> String {
    // Basta 0 olmasin: telefonda soylerken karismasin.
    rand::random_range(100_000_000..1_000_000_000u32).to_string()
}

/// Onaysiz baglanma sifresi: 6 hane.
/// Genel sifreyi herkes deneyebilir; kisiye ozel sifre yalnizca o kisinin bilgisayarindan gecer.
pub const MIN_SHARED: usize = 12;
pub const MIN_OWN: usize = 6;
const MAX_PASSWORD: usize = 64;

/// Elle yazilan sifre: bastaki ve sondaki bosluk sayilmaz.
pub fn chosen_password(s: &str, min: usize) -> Option<String> {
    let s = s.trim();
    let n = s.chars().count();
    let mut c = s.chars();
    let first = c.next();
    let same = c.all(|c| Some(c) == first);
    ((min..=MAX_PASSWORD).contains(&n) && !same && !s.chars().any(char::is_control)).then(|| s.to_string())
}

pub fn new_password() -> String {
    rand::random_range(100_000..1_000_000u32).to_string()
}

/// "482 915 307", "482-915-307" ya da duz yazim kabul edilir. Simdilik 9 hane uretilir; ileride 10 haneye
/// gecilirse eski kalanlar da baglanabilsin diye 10 hane simdiden taninir.
pub fn parse(s: &str) -> Option<String> {
    if s.chars().any(|c| !c.is_ascii_digit() && !c.is_whitespace() && c != '-') {
        return None;
    }
    let d: String = s.chars().filter(char::is_ascii_digit).collect();
    matches!(d.len(), 9 | 10).then_some(d)
}

pub fn pretty(d: &str) -> String {
    let (first, d) = d.split_at(d.len().saturating_sub(9));
    let d = format!("{} {} {}", &d[..3], &d[3..6], &d[6..]);
    if first.is_empty() { d } else { format!("{first} {d}") }
}

async fn key(code: &str) -> Result<SecretKey> {
    let code = code.to_string();
    tokio::task::spawn_blocking(move || {
        use argon2::{Algorithm, Argon2, Params, Version};
        let p = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| anyhow!("{e}"))?;
        let mut out = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, p)
            .hash_password_into(code.as_bytes(), b"cemotex-numara-v1", &mut out).map_err(|e| anyhow!("{e}"))?;
        Ok(SecretKey::from_bytes(&out))
    }).await?
}

/// Numarayi yayinlar. `room`: numara bir odaya ait.
/// Gorev iptal edilince numara gecersiz olur. `name`: numarayi yazan kisi dogru yere ulastigini gorsun.
pub async fn publish(code: String, me: EndpointId, room: bool, name: impl Fn() -> String, ready: impl FnOnce()) -> Result<()> {
    let ep = crate::safe::base().secret_key(key(&code).await?).alpns(vec![ALPN.to_vec()]).clear_ip_transports().bind().await?; // numarayi deneyen adresimizi gormesin
    ep.online().await;
    ready();
    let (slots, lobby) = (std::sync::Arc::new(tokio::sync::Semaphore::new(32)), crate::safe::Lobby::default());
    while let Some(inc) = ep.accept().await {
        let Ok(slot) = slots.clone().try_acquire_owned() else { inc.refuse(); continue };
        let (lobby, name) = (lobby.clone(), name());
        tokio::spawn(async move {
            let _slot = slot;
            let _ = timeout(Duration::from_secs(10), async {
                let c = inc.await?;
                let _seat = lobby.sit(&c);
                let mut s = c.open_uni().await?;
                s.write_all(me.as_bytes()).await?;
                if room {
                    s.write_all(b"o").await?;
                }
                s.finish()?;
                // Ayri akis: eski surumler yalnizca ilkini okur.
                let mut s = c.open_uni().await?;
                s.write_all(name.as_bytes()).await?;
                s.finish()?;
                c.closed().await;
                Ok::<_, anyhow::Error>(())
            }).await;
        });
    }
    Ok(())
}

#[cfg(test)]
pub async fn connect(ep: &Endpoint, code: &str) -> Result<Connection> {
    Ok(ep.connect(key(code).await?.public(), ALPN).await?)
}

/// `name`: karsinin kendi soyledigi ad. None: eski surum, soylemedi.
pub struct Found { pub id: EndpointId, pub room: bool, pub name: Option<String> }

/// Numaranin arkasindaki kimlik.
async fn holder(ep: &Endpoint, at: EndpointId) -> Result<(Connection, EndpointId, bool)> {
    let c = ep.connect(at, ALPN).await?;
    let mut s = c.accept_uni().await?;
    let b = s.read_to_end(33).await?;
    let id: [u8; 32] = b.get(..32).context("eksik kimlik")?.try_into()?;
    Ok((c, EndpointId::from_bytes(&id)?, b.len() > 32))
}

async fn ask(ep: &Endpoint, code: &str) -> Result<Found> {
    let (c, id, room) = holder(ep, key(code).await?.public()).await?;
    let name = timeout(Duration::from_millis(1200), async { c.accept_uni().await.ok()?.read_to_end(400).await.ok() }).await.ok().flatten()
        .map(|b| crate::proto::clean_name(&String::from_utf8_lossy(&b))).filter(|n| !n.is_empty());
    c.close(0u8.into(), b"");
    Ok(Found { id, room, name })
}

/// Numara su an baskasinda mi? Soran, tek kullanimlik bir kimliktir ve adresini gostermez.
pub async fn taken(code: &str, me: EndpointId) -> bool {
    let b = crate::safe::base().secret_key(SecretKey::generate()).clear_ip_transports().bind();
    let Ok(Ok(ep)) = timeout(Duration::from_secs(3), b).await else { return false };
    let mut used = false;
    if let Ok(k) = key(code).await {
        for _ in 0..2 {
            match timeout(Duration::from_secs(5), holder(&ep, k.public())).await {
                Ok(r) => { used = r.is_ok_and(|(_, id, _)| id != me); break }
                Err(_) => {} // belirsiz: yavas agda bir kez daha sor
            }
        }
    }
    tokio::spawn(async move { let _ = timeout(Duration::from_secs(3), ep.close()).await; });
    used
}

pub async fn lookup(ep: &Endpoint, code: &str) -> Result<Found> {
    // Bir anlik kopma "numara yok" sayilmasin: hemen donen hata iki kez daha denenir.
    let tries = async {
        for _ in 0..2 {
            if let Ok(f) = ask(ep, code).await {
                return Ok(f);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        ask(ep, code).await
    };
    timeout(Duration::from_secs(20), tries).await.ok().and_then(|r| r.ok())
        .context("Bu numara bulunamadı. Numarayı kontrol et, karşıda CemoDesk açık olmalı.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chosen_passwords() {
        assert_eq!(chosen_password("  şifre 123 ", MIN_OWN).as_deref(), Some("şifre 123"));
        assert!(chosen_password("çok uzun bir", MIN_SHARED).is_some());
        for s in ["", "abc", "aaaaaaaa", "abc\n123", "     a     "] {
            assert!(chosen_password(s, MIN_OWN).is_none(), "{s:?}");
        }
        assert!(chosen_password("knight123", MIN_SHARED).is_none());
        assert!(chosen_password(&"ab".repeat(33), MIN_OWN).is_none());
    }

    #[test]
    fn numbers() {
        for _ in 0..200 {
            let c = new_code();
            assert_eq!(parse(&pretty(&c)), Some(c));
        }
        assert_eq!(parse(" 482-915-307\n").as_deref(), Some("482915307"));
        assert_eq!(parse("4 829 153 071").map(|d| pretty(&d)).as_deref(), Some("4 829 153 071"));
        assert_eq!(parse("48291530710"), None);
        assert_eq!(parse("48291530"), None);
        assert_eq!(parse("482915307a"), None);
    }

    /// Numara "hazir" denir denmez arayan da bulur. Once bos mu diye bakilmis olmasi sonucu bozmaz.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn fresh_number_is_found() {
        let mut all = tokio::task::JoinSet::new();
        for i in 0..18 {
            all.spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500 * (i / 3) as u64)).await;
                let (code, me) = (new_code(), SecretKey::generate().public());
                let asked = i % 2 == 0;
                if asked {
                    assert!(!taken(&code, me).await);
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                let c = code.clone();
                let p = tokio::spawn(async move { publish(c, me, true, || "Deniz".into(), move || { let _ = tx.send(()); }).await });
                rx.await.unwrap();
                let ep = crate::safe::base().secret_key(SecretKey::generate()).bind().await.unwrap();
                let t = std::time::Instant::now();
                let once = ask(&ep, &code).await.map(|f| f.id == me).map_err(|e| format!("{e:#}"));
                let first = t.elapsed();
                let t = std::time::Instant::now();
                let found = lookup(&ep, &code).await.is_ok_and(|f| f.id == me);
                p.abort();
                (asked, once, first, found, t.elapsed())
            });
        }
        let all = all.join_all().await;
        for (asked, once, first, found, t) in &all {
            println!("  once soruldu {asked}: tek deneme {once:?} {first:.1?}, lookup {found} {t:.1?}");
        }
        assert!(all.iter().all(|x| x.3));
    }

    /// Iki bilgisayar ayni numarayi cekerse ikincisi fark eder; numarayi yazan karsinin adini gorur.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn number_is_never_shared() {
        let (code, me, other) = (new_code(), SecretKey::generate().public(), SecretKey::generate().public());
        let t = std::time::Instant::now();
        assert!(!taken(&code, me).await);
        println!("bos numara denetimi {:?}", t.elapsed());
        let (tx, rx) = tokio::sync::oneshot::channel();
        let c = code.clone();
        tokio::spawn(async move { publish(c, me, true, || "\u{202e}Deniz (evpc)".into(), move || { let _ = tx.send(()); }).await });
        rx.await.unwrap();
        let t = std::time::Instant::now();
        assert!(taken(&code, other).await);
        println!("dolu numara denetimi {:?}", t.elapsed());
        assert!(!taken(&code, me).await, "kendi numaram dolu sayilmaz");
        let ep = crate::safe::base().secret_key(SecretKey::generate()).bind().await.unwrap();
        let f = lookup(&ep, &code).await.unwrap();
        assert!(f.id == me && f.room && f.name.as_deref() == Some("Deniz (evpc)"), "{:?}", f.name);
        // Olmayan numara: uzun bekletmeden soylenir.
        let t = std::time::Instant::now();
        assert!(lookup(&ep, &new_code()).await.is_err());
        println!("olmayan numara {:?}", t.elapsed());
        assert!(t.elapsed() < Duration::from_secs(21));
    }
}
