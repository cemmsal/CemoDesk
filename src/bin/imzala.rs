//! Yayin araci; yalnizca gelistiricinin bilgisayarinda calisir, dagitilmaz.
#[path = "../release.rs"]
mod release;

use anyhow::{Context, Result, bail, ensure};
use iroh::{PublicKey, SecretKey};
use std::{fs, io::Write, path::Path};

fn ask(what: &str) -> Result<String> {
    use windows::Win32::System::Console::*;
    print!("{what}: ");
    std::io::stdout().flush()?;
    let mut s = String::new();
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE)?;
        let mut m = CONSOLE_MODE(0);
        // Parola yalnizca gercek konsoldan, ekranda gorunmeden okunur.
        GetConsoleMode(h, &mut m).context("Bu aracı bir konsol penceresinde çalıştır.")?;
        SetConsoleMode(h, m & !ENABLE_ECHO_INPUT)?;
        let r = std::io::stdin().read_line(&mut s);
        let _ = SetConsoleMode(h, m);
        r?;
    }
    println!();
    Ok(s.trim_end_matches(['\r', '\n']).to_string())
}

fn new_key(file: &Path, public: &Path) -> Result<()> {
    ensure!(!file.exists(), "Anahtar zaten var, üstüne yazılmadı: {}", file.display());
    println!("Yazarken parola ekranda görünmez, bu normaldir.");
    let p = ask("Yeni yayın parolası (en az 12 karakter)")?;
    ensure!(p.chars().count() >= 12, "Parola çok kısa.");
    ensure!(ask("Aynı parolayı bir daha yaz")? == p, "Parolalar aynı değil.");
    let k = SecretKey::generate();
    let l = release::Locked::new(&k, &p)?;
    if let Some(d) = file.parent() {
        fs::create_dir_all(d)?;
    }
    fs::OpenOptions::new().write(true).create_new(true).open(file)?.write_all(&serde_json::to_vec_pretty(&l)?)?;
    let back: release::Locked = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(back.open(&p)?.to_bytes() == k.to_bytes(), "anahtar geri okunamadı");
    fs::write(public, format!("{}\n", l.public()))?;
    println!("Anahtar hazır: {}", file.display());
    Ok(())
}

fn sign(file: &Path, public: &Path, version: &str, exe: &Path, notes: &Path, out: &Path) -> Result<()> {
    ensure!(release::parts(version).is_some(), "sürüm 1.2.3 biçiminde olmalı");
    let l: release::Locked = serde_json::from_slice(&fs::read(file).context("anahtar dosyası okunamadı")?)?;
    ensure!(l.public() == fs::read_to_string(public)?.trim(), "anahtar, programın içindekiyle aynı değil");
    let i = release::Info::of(version, &fs::read_to_string(notes)?, &fs::read(exe)?);
    let k = l.open(&ask("Yayın parolası")?)?;
    fs::write(out, release::pack(&k, &i)?)?;
    println!("İmzalandı: {version}, {} bayt", i.size);
    Ok(())
}

fn check(public: &Path, info: &Path, exe: &Path) -> Result<()> {
    let k = PublicKey::from_bytes(&release::unhex(&fs::read_to_string(public)?).context("açık anahtar bozuk")?)?;
    let i = release::open(&fs::read(info)?, &k)?;
    ensure!(i.fits(&fs::read(exe)?), "exe imzalı sürümle aynı değil");
    println!("Doğru: {} imzası ve dosyası tutuyor", i.version);
    Ok(())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let p = Path::new;
    let r = match a[..] {
        ["anahtar", file, public] => new_key(p(file), p(public)),
        ["imza", file, public, version, exe, notes, out] => sign(p(file), p(public), version, p(exe), p(notes), p(out)),
        ["kontrol", public, info, exe] => check(p(public), p(info), p(exe)),
        _ => (|| bail!("kullanım: imzala anahtar|imza|kontrol ..."))(),
    };
    if let Err(e) = r {
        eprintln!("HATA: {e:#}");
        std::process::exit(1);
    }
}
