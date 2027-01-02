//! Adim rehberi: ogretilen kisi isterse, gosterilen her yer resimli bir adim olarak kendi bilgisayarina kaydedilir.
//! Kapali baslar, yalnizca bilgisayarin sahibi acar; karsi tarafa hicbir sey gonderilmez.
use crate::capture::{Capturer, Monitor};
use anyhow::Result;
use std::{fs, path::{Path, PathBuf}, sync::{Arc, Mutex}};

pub const MAX_STEPS: usize = 40;

struct Step { file: String, w: usize, h: usize, line: Vec<(u16, u16)>, text: String }

#[derive(Default)]
struct St { no: u64, on: bool, dir: Option<PathBuf>, who: String, steps: Vec<Step>, text: Vec<String>, busy: bool }

#[derive(Default, Clone)]
pub struct Guide(Arc<Mutex<St>>);

impl Guide {
    fn st(&self) -> std::sync::MutexGuard<'_, St> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn on(&self) -> bool {
        self.st().on
    }
    pub fn count(&self) -> usize {
        self.st().steps.len()
    }
    /// Her acilista yeni bir rehber baslar.
    pub fn start(&self, who: &str) {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let no = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self.st() = St { no, on: true, who: who.into(), ..Default::default() };
    }
    pub fn who(&self) -> String {
        self.st().who.clone()
    }
    pub fn stop(&self) {
        self.st().on = false;
    }
    pub fn forget(&self) {
        *self.st() = St::default();
    }
    /// Gosterenin yazdigi mesaj bir sonraki adimin aciklamasi olur.
    pub fn said(&self, t: &str) {
        let mut s = self.st();
        if s.on && s.text.len() < 5 {
            s.text.push(t.into());
        }
    }
    pub fn page(&self) -> Option<PathBuf> {
        let s = self.st();
        s.dir.as_ref().filter(|_| !s.steps.is_empty()).map(|d| d.join("rehber.html"))
    }

    /// Bir isaret bitti: o anki ekran resmi alinir. Beklemeden doner.
    pub fn step(&self, mon: Monitor, line: Vec<(u16, u16)>, root: PathBuf) {
        let no = {
            let mut s = self.st();
            // Art arda cizilenler tek adim sayilir.
            if !s.on || s.busy || s.steps.len() >= MAX_STEPS || line.is_empty() {
                return;
            }
            s.busy = true;
            s.no
        };
        let g = self.clone();
        std::thread::spawn(move || {
            let shot = shoot(mon);
            let mut s = g.st();
            if s.no != no {
                return; // resim alinirken baska rehbere gecildi: eskinin resmi yenisine yazilmaz
            }
            s.busy = false;
            let Ok((w, h, px)) = shot else { return };
            if !s.on {
                return; // bu sirada kapatildi: resim kaydedilmez
            }
            if let Err(e) = s.add(w, h, &px, line, &root) {
                eprintln!("rehber: {e:#}");
            }
        });
    }
}

fn shoot(mon: Monitor) -> Result<(usize, usize, Vec<u8>)> {
    let mut c = Capturer::new(mon, (1280, 800))?;
    for _ in 0..12 {
        if c.grab(60)? && c.pixels()?.chunks_exact(4).any(|p| p[..3] != [0; 3]) {
            break;
        }
    }
    anyhow::ensure!(c.has(), "goruntu yok");
    Ok((c.w, c.h, c.pixels()?.clone()))
}

impl St {
    fn add(&mut self, w: usize, h: usize, bgra: &[u8], line: Vec<(u16, u16)>, root: &Path) -> Result<()> {
        let dir = match &self.dir {
            Some(d) => d.clone(),
            None => {
                let d = fresh(root, &crate::history::stamp(), crate::proto::nick_of(&self.who))?;
                self.dir = Some(d.clone());
                d
            }
        };
        let file = format!("{}.png", self.steps.len() + 1);
        let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let mut e = png::Encoder::new(std::io::BufWriter::new(fs::File::create(dir.join(&file))?), w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()?.write_image_data(&rgb)?;
        let text = std::mem::take(&mut self.text).join(" ");
        self.steps.push(Step { file, w, h, line, text });
        fs::write(dir.join("rehber.html"), self.html())?;
        Ok(())
    }

    fn html(&self) -> String {
        let mut o = format!("<!DOCTYPE html><html lang=\"tr\"><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src 'self' file:; style-src 'unsafe-inline'\"><title>Rehber</title><style>\
            body{{font:17px/1.5 'Segoe UI',sans-serif;max-width:980px;margin:32px auto;padding:0 16px;color:#1b2230}}\
            h1{{font-size:26px}}section{{margin:34px 0;break-inside:avoid}}b{{color:#2f6bff}}\
            .r{{position:relative;margin-top:8px}}img,svg{{display:block;width:100%}}img{{border-radius:10px;border:1px solid #ccd}}svg{{position:absolute;inset:0;height:100%}}\
            </style><h1>{} gösterdi</h1><p>{} adım</p>", esc(&self.who), self.steps.len());
        for (i, s) in self.steps.iter().enumerate() {
            let (w, h) = (s.w as f32, s.h as f32);
            let p: Vec<(f32, f32)> = s.line.iter().map(|p| (p.0 as f32 / 65535.0 * w, p.1 as f32 / 65535.0 * h)).collect();
            let a = p[0];
            let ring = p.iter().all(|q| (q.0 - a.0).abs() < 8.0 && (q.1 - a.1).abs() < 8.0);
            let shape = if ring {
                format!("<circle cx=\"{:.0}\" cy=\"{:.0}\" r=\"24\"/>", a.0, a.1)
            } else {
                let pts: String = p.iter().map(|q| format!("{:.0},{:.0} ", q.0, q.1)).collect();
                format!("<polyline points=\"{pts}\" marker-end=\"url(#ok)\"/>")
            };
            let text = if s.text.is_empty() { if ring { "Buraya bas." } else { "Okun gösterdiği yere bak." }.to_string() } else { esc(&s.text) };
            o += &format!("<section><b>{}. adım</b> {text}<div class=\"r\"><img src=\"{}\" alt=\"\"><svg viewBox=\"0 0 {w} {h}\" fill=\"none\" stroke=\"#ff8c00\" stroke-width=\"6\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\
                <defs><marker id=\"ok\" viewBox=\"0 0 10 10\" refX=\"6\" refY=\"5\" markerWidth=\"5\" markerHeight=\"5\" orient=\"auto\"><path d=\"M1 1L8 5L1 9\" stroke-width=\"2\"/></marker></defs>{shape}</svg></div></section>", i + 1, s.file);
        }
        o + "</html>"
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Ayni dakikada ikinci rehber oncekinin ustune yazmasin.
fn fresh(root: &Path, stamp: &str, who: &str) -> Result<PathBuf> {
    fs::create_dir_all(root)?;
    let base = format!("{stamp} {who}").replace([':', '/', '\\'], ".");
    let base = base.trim_end_matches(['.', ' ']);
    for i in 1..100 {
        let d = root.join(if i == 1 { base.to_string() } else { format!("{base} {i}") });
        match fs::create_dir(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("klasor acilamadi")
}

/// Baglanti nasil biterse bitsin kayit kapanir: sonraki kisi habersiz kaydedilmesin.
pub struct Off<'a>(pub &'a Guide);
impl Drop for Off<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Resimler klasorunde CemoDesk.
pub fn root() -> PathBuf {
    known(&windows::Win32::UI::Shell::FOLDERID_Pictures).join("CemoDesk")
}

/// Windows'un bilinen klasorlerinden biri; bulunamazsa gecici klasor.
pub fn known(id: &windows::core::GUID) -> PathBuf {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    unsafe {
        SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast()));
            s
        }).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
    }
}

/// Tarayicida ya da Gezgin'de acar. Acilan program yonetici yetkisi almaz.
pub fn open(p: &Path) {
    if crate::sys::elevated() {
        crate::sys::open_as_user(p);
        return;
    }
    use windows::{Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}, core::{HSTRING, w}};
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(p.as_os_str()), None, None, SW_SHOWNORMAL) };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps_become_a_page() {
        let root = std::env::temp_dir().join(format!("cemodesk-rehber-{}", std::process::id()));
        let g = Guide::default();
        g.said("kapaliyken yazilan");
        assert!(!g.on() && g.page().is_none());
        g.start("Mert (pc)");
        g.said("Önce <b>Ayarlar</b> & sonra");
        let px = vec![200u8; 64 * 40 * 4];
        g.st().add(64, 40, &px, vec![(100, 100)], &root).unwrap();
        g.st().add(64, 40, &px, vec![(0, 0), (60000, 60000)], &root).unwrap();
        let page = g.page().unwrap();
        let h = fs::read_to_string(&page).unwrap();
        assert!(h.contains("Önce &lt;b&gt;Ayarlar&lt;/b&gt; &amp; sonra") && !h.contains("kapaliyken") && h.contains("<circle") && h.contains("<polyline") && h.contains("2 adım"));
        assert!(page.with_file_name("2.png").metadata().unwrap().len() > 50);
        let first = page.parent().unwrap().to_path_buf();
        g.start("Mert (pc)");
        g.st().add(64, 40, &px, vec![(1, 1)], &root).unwrap();
        assert_ne!(g.page().unwrap().parent().unwrap(), first, "eski rehberin ustune yazildi");
        fs::remove_dir_all(root).unwrap();
    }
}
