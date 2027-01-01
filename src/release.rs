//! Imzali surum bilgisi. Program ile imza araci ayni kodu kullanir.
//! Dosya: ilk satir Ed25519 imzasi (hex), kalani imzalanan JSON. Tek dosya oldugu icin imza ile bilgi ayrisamaz.
#![allow(dead_code)] // iki programin her biri bir yarisini kullanir
use anyhow::{Context, Result, anyhow, bail, ensure};
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const REPO: &str = "https://github.com/cemmsal/CemoDesk";
pub const INFO: &str = "guncelleme.txt";
pub const EXE: &str = "CemoDesk.exe";
pub const MAX_INFO: usize = 64 * 1024;
/// Imzali boyut ne derse desin bundan buyugu indirilmez.
pub const MAX_EXE: u64 = 200 * 1024 * 1024;
/// Anahtar baska bir is icin atilmis bir imzayla kandirilamasin.
const DOMAIN: &[u8] = b"CemoDesk guncelleme v1\n";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Info {
    pub version: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub notes: String,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim();
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    let mut o = [0; N];
    for (i, o) in o.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(o)
}

pub fn sha(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

/// Yalnizca "1.2.3"; adreste kullanildigi icin baska hicbir sey kabul edilmez.
pub fn parts(v: &str) -> Option<[u32; 3]> {
    let mut o = [0; 3];
    let mut it = v.split('.');
    for o in &mut o {
        let p = it.next()?;
        if p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *o = p.parse().ok()?;
    }
    it.next().is_none().then_some(o)
}

impl Info {
    pub fn of(version: &str, notes: &str, exe: &[u8]) -> Self {
        Self { version: version.into(), size: exe.len() as u64, sha256: sha(exe), notes: notes.trim().into() }
    }

    pub fn fits(&self, exe: &[u8]) -> bool {
        exe.len() as u64 == self.size && sha(exe) == self.sha256
    }

    pub fn newer_than(&self, v: &str) -> bool {
        matches!((parts(&self.version), parts(v)), (Some(a), Some(b)) if a > b)
    }
}

pub fn pack(key: &SecretKey, i: &Info) -> Result<Vec<u8>> {
    let json = serde_json::to_vec_pretty(i)?;
    let mut o = hex(&key.sign(&[DOMAIN, &json].concat()).to_bytes()).into_bytes();
    o.push(b'\n');
    o.extend(json);
    Ok(o)
}

/// Once imza, sonra icerik: imzasiz veri hic ayristirilmaz.
pub fn open(b: &[u8], key: &PublicKey) -> Result<Info> {
    ensure!(b.len() <= MAX_INFO, "sürüm bilgisi çok büyük");
    let n = b.iter().position(|&c| c == b'\n').context("sürüm bilgisi bozuk")?;
    let sig = std::str::from_utf8(&b[..n]).ok().and_then(unhex::<64>).context("sürüm bilgisi bozuk")?;
    let json = &b[n + 1..];
    key.verify(&[DOMAIN, json].concat(), &Signature::from_bytes(&sig)).map_err(|_| anyhow!("imza tutmuyor"))?;
    let i: Info = serde_json::from_slice(json)?;
    ensure!(parts(&i.version).is_some() && unhex::<32>(&i.sha256).is_some() && i.size > 0 && i.size <= MAX_EXE, "sürüm bilgisi geçersiz");
    Ok(i)
}

/// Parolayla sifreli yayin anahtari dosyasi.
#[derive(Serialize, Deserialize)]
pub struct Locked { salt: String, data: String, public: String }

/// 32 baytlik anahtar, her dosyada farkli tuzla turetilen 32 baytla karistirilir; bir kez kullanilir.
fn mask(pass: &str, salt: &[u8]) -> Result<[u8; 32]> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let p = Params::new(256 * 1024, 4, 1, Some(32)).map_err(|e| anyhow!("{e}"))?;
    let mut o = [0; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, p).hash_password_into(pass.as_bytes(), salt, &mut o).map_err(|e| anyhow!("{e}"))?;
    Ok(o)
}

impl Locked {
    pub fn new(key: &SecretKey, pass: &str) -> Result<Self> {
        let salt: [u8; 16] = rand::random();
        let m = mask(pass, &salt)?;
        let k = key.to_bytes();
        Ok(Self { salt: hex(&salt), data: hex(&std::array::from_fn::<u8, 32, _>(|i| k[i] ^ m[i])), public: hex(key.public().as_bytes()) })
    }

    pub fn open(&self, pass: &str) -> Result<SecretKey> {
        let (Some(salt), Some(d)) = (unhex::<16>(&self.salt), unhex::<32>(&self.data)) else { bail!("anahtar dosyası bozuk") };
        let m = mask(pass, &salt)?;
        let k = SecretKey::from_bytes(&std::array::from_fn(|i| d[i] ^ m[i]));
        ensure!(hex(k.public().as_bytes()) == self.public, "Parola yanlış.");
        Ok(k)
    }

    pub fn public(&self) -> &str {
        &self.public
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_untouched_info_opens() {
        let (k, other) = (SecretKey::generate(), SecretKey::generate());
        let i = Info::of("0.13.1", " Notlar ğ \n", b"exe");
        let b = pack(&k, &i).unwrap();
        assert_eq!(open(&b, &k.public()).unwrap(), i);
        assert!(open(&b, &other.public()).is_err(), "yabanci imza");
        for n in [0, 5, 127, 128, 129, 150, b.len() - 1] {
            let mut c = b.clone();
            c[n] ^= 1;
            assert!(open(&c, &k.public()).is_err(), "bozuk bayt {n}");
        }
        assert!(open(b"", &k.public()).is_err() && open(&b[..90], &k.public()).is_err());
        // Ayni anahtarla ama baska amacla atilmis imza.
        let json = &b[129..];
        let mut c = hex(&k.sign(json).to_bytes()).into_bytes();
        c.push(b'\n');
        c.extend(json);
        assert!(open(&c, &k.public()).is_err(), "alan ayrimi");
        // Imzali olsa da adreste oyun oynayan surum.
        let bad = Info { version: "../../x".into(), ..i.clone() };
        assert!(open(&pack(&k, &bad).unwrap(), &k.public()).is_err());
        assert!(i.fits(b"exe") && !i.fits(b"exf") && !i.fits(b"exe "));
    }

    #[test]
    fn versions_only_go_up() {
        let i = |v: &str| Info::of(v, "", b"x");
        assert!(i("0.13.1").newer_than("0.13.0") && i("0.100.0").newer_than("0.99.9") && i("1.0.0").newer_than("0.99.9"));
        assert!(!i("0.13.0").newer_than("0.13.0") && !i("0.12.9").newer_than("0.13.0"));
        for v in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1..3", "-1.2.3", "1.2.3/..", "9999999.0.0"] {
            assert!(parts(v).is_none(), "{v}");
        }
    }

    #[test]
    fn key_file_needs_the_password() {
        let k = SecretKey::generate();
        let l = Locked::new(&k, "uzun bir parola").unwrap();
        assert_eq!(l.open("uzun bir parola").unwrap().to_bytes(), k.to_bytes());
        assert!(l.open("uzun bir parolA").is_err());
        assert!(!serde_json::to_string(&l).unwrap().contains(&hex(&k.to_bytes())));
    }
}
