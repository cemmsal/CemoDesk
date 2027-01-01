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

/// "482 915 307", "482-915-307" ya da duz yazim kabul edilir.
pub fn parse(s: &str) -> Option<String> {
    if s.chars().any(|c| !c.is_ascii_digit() && !c.is_whitespace() && c != '-') {
        return None;
    }
    let d: String = s.chars().filter(char::is_ascii_digit).collect();
    (d.len() == 9).then_some(d)
}

pub fn pretty(d: &str) -> String {
    format!("{} {} {}", &d[..3], &d[3..6], &d[6..])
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
/// Gorev iptal edilince numara gecersiz olur.
pub async fn publish(code: String, me: EndpointId, room: bool, ready: impl FnOnce()) -> Result<()> {
    let ep = crate::safe::base().secret_key(key(&code).await?).alpns(vec![ALPN.to_vec()]).clear_ip_transports().bind().await?; // numarayi deneyen adresimizi gormesin
    ep.online().await;
    ready();
    let (slots, lobby) = (std::sync::Arc::new(tokio::sync::Semaphore::new(32)), crate::safe::Lobby::default());
    while let Some(inc) = ep.accept().await {
        let Ok(slot) = slots.clone().try_acquire_owned() else { inc.refuse(); continue };
        let lobby = lobby.clone();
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
                c.closed().await;
                Ok::<_, anyhow::Error>(())
            }).await;
        });
    }
    Ok(())
}

pub async fn connect(ep: &Endpoint, code: &str) -> Result<Connection> {
    Ok(ep.connect(key(code).await?.public(), ALPN).await?)
}

/// (kimlik, oda mi)
pub async fn lookup(ep: &Endpoint, code: &str) -> Result<(EndpointId, bool)> {
    let ask = async {
        let c = connect(ep, code).await?;
        let mut s = c.accept_uni().await?;
        let b = s.read_to_end(33).await?;
        let id: [u8; 32] = b.get(..32).context("eksik kimlik")?.try_into()?;
        c.close(0u8.into(), b"");
        Ok::<_, anyhow::Error>((EndpointId::from_bytes(&id)?, b.len() > 32))
    };
    timeout(Duration::from_secs(20), ask).await.ok().and_then(|r| r.ok())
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
        assert_eq!(parse("48291530"), None);
        assert_eq!(parse("482915307a"), None);
    }
}
