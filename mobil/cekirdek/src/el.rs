//! Parmak hareketini fareye cevirir. Iki telefon uygulamasi da ham dokunuslari buraya verir, kural tek yerdedir.
//! Fare yuzeyi: gezdir oynatir, dokun tiklar, cift dokunup gezdir surukler, iki parmakla dokun ya da basili tut sag tiklar.
//! Dokun: dokunulan yere tiklar, basili tut sag tiklar. Ikisinde de iki parmak kaydirir, iki parmagi ac yakinlastirir.

/// Bu kadar dp'den az kipirdama titremedir.
const TITREME: f32 = 8.0;
const CIFT_MS: i64 = 300;
const CIFT_DP: f32 = 32.0;
const TIK_MS: i64 = 350;
const UZUN_MS: u64 = 480;
/// Fare yuzeyinde parmak dururken dusunulebilir: sag tik daha gec gelir.
const UZUN_YUZEY_MS: u64 = 650;
/// Parmagin bu kadar dp'si tekerin bir tikidir.
const TIK_DP: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tur { Indi, Gezdi, Kalkti, Iptal }

/// `x`, `y`: dokunulan alanda dp. `sx`, `sy`: parmagin altindaki nokta, ekranin 0..1'i. `en`, `boy`: ekranin telefondaki boyu, dp.
#[derive(Clone, Copy, Debug)]
pub struct Olay { pub yuzey: bool, pub tur: Tur, pub no: i32, pub x: f32, pub y: f32, pub sx: f32, pub sy: f32, pub en: f32, pub boy: f32, pub yakin: bool, pub t: i64 }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Is {
    /// Ekranin 0..1'i kadar kaydir / oraya git.
    Oynat(f32, f32),
    Git(f32, f32),
    Dugme(u8, bool),
    Teker(i16, i16),
    /// Uzun basma sayaci: bu kadar ms sonra ayni sayiyla `uzun` cagrilir.
    Say(u32, u64),
}

/// Goruntuyu telefonda buyut ve kaydir (dp).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Bak { pub oran: f32, pub dx: f32, pub dy: f32 }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Mod { #[default] Bos, Tek, Iki, Kaydir, Buyut, Bitti }

#[derive(Default)]
pub struct El {
    parmak: Vec<(i32, f32, f32)>,
    mod_: Mod,
    /// Ilk parmagin indigi yer ve an.
    bas: (f32, f32, f32, f32, i64),
    /// Iki parmagin baslangictaki ortasi, araligi ve ani.
    iki: (f32, f32, f32, i64),
    kipirdadi: bool,
    /// Ikinci dokunus: gezdirilirse surukler.
    aday: bool,
    surukle: bool,
    uzun: bool,
    yuzey: bool,
    /// Dokunulan yere tiklarken ilk parmak goruntunun disina indi: tiklamaz ama iki parmakla hareket gecerlidir.
    disari: bool,
    /// Son tiklama: (an, x, y, sx, sy).
    tik: Option<(i64, f32, f32, f32, f32)>,
    teker: (f32, f32),
    son_t: i64,
    sayac: u32,
}

fn uzak(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl El {
    /// Iki parmagin ortasi ve araligi.
    fn orta(&self) -> (f32, f32, f32) {
        match self.parmak[..] {
            [a, b, ..] => ((a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0, uzak((a.1, a.2), (b.1, b.2)).max(1.0)),
            _ => (0.0, 0.0, 1.0),
        }
    }

    /// Ekran kapandi, izin bitti: basili dugme kalmasin.
    pub fn birak(&mut self) -> Option<Is> {
        let s = self.surukle;
        *self = Self { sayac: self.sayac.wrapping_add(1), ..Default::default() };
        s.then_some(Is::Dugme(0, false))
    }

    /// Basili tutma suresi doldu. None: bu arada kalkti, kaydi ya da baska bir dokunus basladi.
    pub fn uzun(&mut self, no: u32) -> Option<Vec<Is>> {
        if no != self.sayac || self.mod_ != Mod::Tek || self.kipirdadi || self.aday || self.uzun {
            return None;
        }
        self.uzun = true;
        self.tik = None;
        // Fare yuzeyinde parmagin yeri degil, imlecin yeri onemlidir.
        let git = (!self.yuzey).then_some(Is::Git(self.bas.2, self.bas.3));
        Some(git.into_iter().chain([Is::Dugme(1, true), Is::Dugme(1, false)]).collect())
    }

    pub fn olay(&mut self, o: Olay) -> (Vec<Is>, Option<Bak>) {
        let mut l = vec![];
        if o.tur == Tur::Iptal {
            return (self.birak().into_iter().collect(), None);
        }
        if ![o.x, o.y, o.sx, o.sy, o.en, o.boy].iter().all(|v| v.is_finite()) || o.en < 1.0 || o.boy < 1.0 {
            // Kalkan parmagin yeri bozuk gelse de basili dugme karsida kalmasin.
            if o.tur == Tur::Kalkti { l.extend(self.birak()) }
            return (l, None);
        }
        match o.tur {
            Tur::Indi => self.indi(o, &mut l),
            Tur::Gezdi => { let b = self.gezdi(o, &mut l); return (l, b) }
            _ => self.kalkti(o, &mut l),
        }
        (l, None)
    }

    fn indi(&mut self, o: Olay, l: &mut Vec<Is>) {
        if self.parmak.len() >= 8 || self.parmak.iter().any(|p| p.0 == o.no) {
            return;
        }
        self.parmak.push((o.no, o.x, o.y));
        match self.parmak.len() {
            1 => {
                // Kutuya yapilan tik, goruntudekinin ilk yarisi sayilmaz (ya da tersi): yerleri baska seyi anlatir.
                if o.yuzey != self.yuzey { self.tik = None }
                self.disari = !o.yuzey && !((0.0..=1.0).contains(&o.sx) && (0.0..=1.0).contains(&o.sy));
                self.aday = !self.disari && self.tik.is_some_and(|t| (0..=CIFT_MS).contains(&o.t.saturating_sub(t.0)) && (o.yuzey || uzak((o.x, o.y), (t.1, t.2)) < CIFT_DP));
                self.mod_ = Mod::Tek;
                self.bas = (o.x, o.y, o.sx, o.sy, o.t);
                (self.kipirdadi, self.uzun, self.yuzey, self.teker, self.son_t) = (false, false, o.yuzey, (0.0, 0.0), o.t);
                self.sayac = self.sayac.wrapping_add(1);
                if !self.aday && !self.disari { l.push(Is::Say(self.sayac, if o.yuzey { UZUN_YUZEY_MS } else { UZUN_MS })) }
            }
            // Suruklerken degen ikinci parmak isi bozmaz.
            2 if self.mod_ == Mod::Tek && !self.surukle && !self.uzun => {
                let (x, y, a) = self.orta();
                (self.iki, self.son_t) = ((x, y, a, o.t), o.t);
                self.mod_ = Mod::Iki;
                (self.tik, self.aday) = (None, false);
            }
            2 => {}
            _ => if matches!(self.mod_, Mod::Iki) { self.mod_ = Mod::Bitti },
        }
    }

    fn gezdi(&mut self, o: Olay, l: &mut Vec<Is>) -> Option<Bak> {
        // Iki parmak ayni anda oynarken haberleri arka arkaya gelir: karar, ikisinin de bilindigi onceki ana bakar.
        if o.t != self.son_t { self.sec(l) }
        let eski = self.orta();
        let i = self.parmak.iter().position(|p| p.0 == o.no)?;
        let (_, px, py) = std::mem::replace(&mut self.parmak[i], (o.no, o.x, o.y));
        match self.mod_ {
            // Sag tiktan sonra parmak kalkmadan imlec menuye gidebilir.
            Mod::Tek if i == 0 && (!self.uzun || self.yuzey) && (!self.disari || o.yakin) => {
                let (mut dx, mut dy) = (o.x - px, o.y - py);
                let dt = o.t.saturating_sub(self.son_t).max(1) as f32;
                self.son_t = o.t;
                if !self.kipirdadi {
                    if uzak((o.x, o.y), (self.bas.0, self.bas.1)) < TITREME {
                        return None;
                    }
                    self.kipirdadi = true;
                    // Esigi asana kadarki yol atlanir: imlec sicramaz.
                    (dx, dy) = (0.0, 0.0);
                    if self.aday {
                        // Pencere, ilk dokunulan yerden tutulur.
                        if let (false, Some(t)) = (self.yuzey, self.tik) { l.push(Is::Git(t.3, t.4)) }
                        l.push(Is::Dugme(0, true));
                        self.surukle = true;
                    }
                    self.tik = None;
                }
                if self.yuzey {
                    // Yavas gezdirince ince ayar, hizli gezdirince uzun yol. Goruntu kucukken ayni yol bilgisayarda daha uzundur: yavasi daha yavastir.
                    let hiz = (o.en / 640.0).clamp(0.6, 1.25) + 1.6 * ((dx.hypot(dy) / dt - 0.25) / 1.2).clamp(0.0, 1.0);
                    if (dx, dy) != (0.0, 0.0) { l.push(Is::Oynat(dx * hiz / o.en, dy * hiz / o.boy)) }
                } else if self.surukle || !o.yakin {
                    l.push(Is::Git(o.sx, o.sy));
                } else {
                    return Some(Bak { oran: 1.0, dx, dy });
                }
                None
            }
            Mod::Iki | Mod::Kaydir | Mod::Buyut if i < 2 => {
                self.son_t = o.t;
                if self.mod_ == Mod::Iki { return None }
                let (x, y, a) = self.orta();
                if self.mod_ == Mod::Buyut {
                    return Some(Bak { oran: (a / eski.2).clamp(0.5, 2.0), dx: x - eski.0, dy: y - eski.1 });
                }
                self.tekerle(x - eski.0, y - eski.1, l);
                None
            }
            _ => None,
        }
    }

    /// Iki parmak acilinca yakinlasir, birlikte gidince kaydirir.
    fn sec(&mut self, l: &mut Vec<Is>) {
        if self.mod_ != Mod::Iki { return }
        let (x, y, a) = self.orta();
        let (acildi, kaydi) = ((a - self.iki.2).abs(), uzak((x, y), (self.iki.0, self.iki.1)));
        if acildi > 24.0 && acildi > kaydi {
            self.mod_ = Mod::Buyut;
        } else if kaydi > 10.0 && kaydi >= acildi * 0.8 {
            self.mod_ = Mod::Kaydir;
            // Kayan, parmaklarin altindaki sayfadir.
            if !self.yuzey && !self.disari { l.push(Is::Git(self.bas.2, self.bas.3)) }
            // Karar verilene kadarki yol da sayilir: hizli bir hareket bosa gitmez.
            self.tekerle(x - self.iki.0, y - self.iki.1, l);
        }
    }

    fn tekerle(&mut self, dx: f32, dy: f32, l: &mut Vec<Is>) {
        let t = (self.teker.0 - dx, self.teker.1 + dy);
        let (nx, ny) = ((t.0 / TIK_DP).trunc().clamp(-20.0, 20.0), (t.1 / TIK_DP).trunc().clamp(-20.0, 20.0));
        self.teker = ((t.0 - nx * TIK_DP) % TIK_DP, (t.1 - ny * TIK_DP) % TIK_DP);
        if (nx, ny) != (0.0, 0.0) { l.push(Is::Teker(nx as i16 * 120, ny as i16 * 120)) }
    }

    fn kalkti(&mut self, o: Olay, l: &mut Vec<Is>) {
        self.sec(l);
        let (x, y, a) = self.orta();
        let durgun = (a - self.iki.2).abs() < 14.0 && uzak((x, y), (self.iki.0, self.iki.1)) <= 10.0;
        let Some(i) = self.parmak.iter().position(|p| p.0 == o.no) else { return };
        self.parmak.remove(i);
        match self.mod_ {
            Mod::Tek if i == 0 => {
                if self.surukle {
                    l.push(Is::Dugme(0, false));
                    self.tik = None;
                } else if !self.kipirdadi && !self.uzun && !self.disari && (0..TIK_MS).contains(&o.t.saturating_sub(self.bas.4)) {
                    // Cift tiklamanin ikisi de ayni noktaya gider, yoksa Windows iki ayri tik sayar.
                    let (sx, sy) = self.tik.filter(|_| self.aday).map_or((self.bas.2, self.bas.3), |t| (t.3, t.4));
                    if !self.yuzey { l.push(Is::Git(sx, sy)) }
                    l.extend([Is::Dugme(0, true), Is::Dugme(0, false)]);
                    self.tik = Some((o.t, self.bas.0, self.bas.1, sx, sy));
                } else {
                    self.tik = None;
                }
                (self.surukle, self.mod_) = (false, Mod::Bitti);
            }
            Mod::Iki => {
                // Iki parmak birlikte dokunup kalkinca sag tik. Once gezdirilmis ya da beklemis parmaga degen ikinci parmak sayilmaz.
                if self.yuzey && durgun && !self.kipirdadi && (0..TIK_MS).contains(&o.t.saturating_sub(self.iki.3)) && (0..TIK_MS + 150).contains(&o.t.saturating_sub(self.bas.4)) { l.extend([Is::Dugme(1, true), Is::Dugme(1, false)]) }
                self.mod_ = Mod::Bitti;
            }
            Mod::Kaydir | Mod::Buyut if i < 2 => self.mod_ = Mod::Bitti,
            _ => {}
        }
        if self.parmak.is_empty() { self.mod_ = Mod::Bos }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(yuzey: bool, tur: Tur, no: i32, x: f32, y: f32, t: i64) -> Olay {
        Olay { yuzey, tur, no, x, y, sx: x / 400.0, sy: y / 200.0, en: 400.0, boy: 200.0, yakin: false, t }
    }
    /// (parmak, tur, x, y, t) listesini oynatir; butun isleri toplar.
    fn oyna(e: &mut El, yuzey: bool, l: &[(i32, Tur, f32, f32, i64)]) -> Vec<Is> {
        l.iter().flat_map(|s| e.olay(o(yuzey, s.1, s.0, s.2, s.3, s.4)).0).filter(|i| !matches!(i, Is::Say(..))).collect()
    }
    use {Is::*, Tur::*};
    const SOL: [Is; 2] = [Dugme(0, true), Dugme(0, false)];
    const SAG: [Is; 2] = [Dugme(1, true), Dugme(1, false)];

    #[test]
    fn pad_taps_moves_and_drags() {
        let mut e = El::default();
        assert_eq!(oyna(&mut e, true, &[(1, Indi, 50., 50., 0), (1, Gezdi, 53., 51., 20), (1, Kalkti, 53., 51., 80)]), SOL);
        // Yalnizca gezdirmek tiklamaz; yavasken yaklasik bire bir.
        let l = oyna(&mut e, true, &[(1, Indi, 50., 50., 2000), (1, Gezdi, 60., 50., 2100), (1, Gezdi, 70., 50., 2200), (1, Kalkti, 70., 50., 2210)]);
        assert!(matches!(l[..], [Oynat(x, y)] if (x - 10. * 0.625 / 400.).abs() < 1e-4 && y == 0.), "{l:?}");
        // Cift dokunup gezdir: bas, oynat, birak.
        let l = oyna(&mut e, true, &[(1, Indi, 50., 50., 3000), (1, Kalkti, 50., 50., 3050), (1, Indi, 90., 90., 3200), (1, Gezdi, 110., 90., 3260), (1, Gezdi, 120., 90., 3300), (1, Kalkti, 120., 90., 3400)]);
        assert!(matches!(l[..], [Dugme(0, true), Dugme(0, false), Dugme(0, true), Oynat(..), Dugme(0, false)]), "{l:?}");
        // Gec gelen ikinci dokunus surukleme degildir.
        let l = oyna(&mut e, true, &[(1, Indi, 50., 50., 5000), (1, Kalkti, 50., 50., 5050), (1, Indi, 50., 50., 5900), (1, Gezdi, 80., 50., 5960), (1, Kalkti, 80., 50., 6000)]);
        assert_eq!(l, SOL);
    }

    #[test]
    fn two_fingers_scroll_or_right_click() {
        let mut e = El::default();
        assert_eq!(oyna(&mut e, true, &[(1, Indi, 50., 50., 0), (2, Indi, 90., 50., 20), (1, Kalkti, 50., 50., 90), (2, Kalkti, 90., 50., 95)]), SAG);
        let mut s = vec![(1, Indi, 50., 50., 1000), (2, Indi, 90., 50., 1010)];
        for i in 1..=12 { s.extend([(1, Gezdi, 50., 50. + 10. * i as f32, 1010 + 16 * i), (2, Gezdi, 90., 50. + 10. * i as f32, 1012 + 16 * i)]) }
        s.extend([(1, Kalkti, 50., 170., 1400), (2, Kalkti, 90., 170., 1410)]);
        let l = oyna(&mut e, true, &s);
        // Parmaklar asagi: sayfa da asagi gelir, teker yukari doner.
        let n: i32 = l.iter().map(|i| match i { Teker(0, y) if *y > 0 && y % 120 == 0 => *y as i32 / 120, x => panic!("{x:?}") }).sum();
        assert_eq!(n, 5);
        // Tek karelik hizli kaydirma da sayilir, sag tik sanilmaz.
        let l = oyna(&mut e, true, &[(1, Indi, 50., 50., 2000), (2, Indi, 90., 50., 2000), (1, Gezdi, 50., 110., 2016), (2, Gezdi, 90., 110., 2016), (1, Kalkti, 50., 110., 2030), (2, Kalkti, 90., 110., 2030)]);
        assert_eq!(l, [Teker(0, 240)]);
        // Ilk parmak kalkinca kalan parmak imleci oynatmaz.
        let l = oyna(&mut e, true, &[(1, Indi, 50., 50., 3000), (2, Indi, 90., 50., 3010), (1, Gezdi, 50., 90., 3030), (1, Kalkti, 50., 90., 3600), (2, Gezdi, 10., 10., 3700), (2, Kalkti, 10., 10., 3800)]);
        assert_eq!(l, []);
    }

    #[test]
    fn touch_clicks_where_it_lands() {
        let mut e = El::default();
        let l = oyna(&mut e, false, &[(1, Indi, 100., 100., 0), (1, Kalkti, 102., 100., 60), (1, Indi, 108., 104., 200), (1, Kalkti, 108., 104., 250)]);
        assert_eq!(l, [Git(0.25, 0.5), SOL[0], SOL[1], Git(0.25, 0.5), SOL[0], SOL[1]]);
        // Basili tut: sag tik, kalkinca ayrica sol tik yok.
        let (l, _) = e.olay(o(false, Indi, 1, 200., 100., 1000));
        let [Say(n, UZUN_MS)] = l[..] else { panic!("{l:?}") };
        assert_eq!(e.uzun(n), Some(vec![Git(0.5, 0.5), SAG[0], SAG[1]]));
        assert_eq!(e.uzun(n), None);
        assert_eq!(oyna(&mut e, false, &[(1, Kalkti, 200., 100., 1600)]), []);
        // Kalkan ya da kayan parmagin sayaci bosa duser.
        let (l, _) = e.olay(o(false, Indi, 1, 200., 100., 3000));
        let [Say(n, _)] = l[..] else { panic!("{l:?}") };
        e.olay(o(false, Kalkti, 1, 200., 100., 3050));
        assert_eq!(e.uzun(n), None);
    }

    /// Butun telefon fare yuzeyi: basili tutmak imlecin oldugu yere sag tiklar, parmak kalkmadan imlec menuye gidebilir.
    #[test]
    fn pad_holds_for_right_click_and_pinches() {
        let mut e = El::default();
        let (l, _) = e.olay(o(true, Indi, 1, 200., 100., 0));
        let [Say(n, UZUN_YUZEY_MS)] = l[..] else { panic!("{l:?}") };
        // Esigin altindaki titreme basili tutmayi bozmaz.
        assert_eq!(e.olay(o(true, Gezdi, 1, 203., 100., 300)).0, []);
        assert_eq!(e.uzun(n), Some(SAG.to_vec()));
        let l = oyna(&mut e, true, &[(1, Gezdi, 215., 100., 900), (1, Gezdi, 225., 100., 950), (1, Kalkti, 225., 100., 1000)]);
        assert!(matches!(l[..], [Oynat(x, 0.0)] if x > 0.0), "{l:?}");
        // Gezdiren parmak sonradan durursa sag tik olmaz; cift dokunup tutmak da suruklemeyi bekler.
        let (l, _) = e.olay(o(true, Indi, 1, 50., 50., 2000));
        let [Say(n, _)] = l[..] else { panic!("{l:?}") };
        e.olay(o(true, Gezdi, 1, 80., 50., 2050));
        assert_eq!(e.uzun(n), None);
        e.olay(o(true, Kalkti, 1, 80., 50., 2100));
        let (mut oran, mut is_) = (1.0, vec![]);
        for s in [(1, Indi, 150., 100., 3000), (2, Indi, 250., 100., 3010), (1, Gezdi, 125., 100., 3030), (2, Gezdi, 275., 100., 3030), (1, Gezdi, 100., 100., 3046), (2, Gezdi, 300., 100., 3046), (1, Kalkti, 100., 100., 3060), (2, Kalkti, 300., 100., 3060)] {
            let (l, b) = e.olay(o(true, s.1, s.0, s.2, s.3, s.4));
            is_.extend(l.into_iter().filter(|i| !matches!(i, Say(..))));
            if let Some(b) = b { oran *= b.oran }
        }
        assert!(is_.is_empty() && (oran - 200. / 150.).abs() < 1e-3, "{is_:?} {oran}");
        // Goruntu buyukken ayni parmak yolu ekranda daha uzundur, bilgisayarda ayni.
        let mut yol = |en: f32| { let mut t = |tur, x, t| e.olay(Olay { en, ..o(true, tur, 1, x, 50., t) }).0; t(Indi, 50., 9000); t(Gezdi, 60., 9100); let l = t(Gezdi, 70., 9200); t(Kalkti, 70., 9900); let [Oynat(x, _)] = l[..] else { panic!("{l:?}") }; x };
        assert!((yol(400.) - yol(760.)).abs() < 1e-5);
    }

    /// Yarim kalan yakinlastirma sag tik olmaz; parmak ekrandayken kural degisse de dokunus basladigi gibi biter.
    #[test]
    fn half_pinch_and_rule_change_do_not_click() {
        let mut e = El::default();
        let l = oyna(&mut e, true, &[(1, Indi, 150., 100., 0), (2, Indi, 250., 100., 10), (1, Gezdi, 139., 100., 40), (2, Gezdi, 261., 100., 40), (1, Kalkti, 139., 100., 80), (2, Kalkti, 261., 100., 90)]);
        assert_eq!(l, []);
        assert_eq!(oyna(&mut e, true, &[(1, Indi, 150., 100., 900), (2, Indi, 250., 100., 905), (1, Gezdi, 147., 100., 920), (1, Kalkti, 147., 100., 960), (2, Kalkti, 250., 100., 965)]), SAG);
        // Fare yuzeyinde inen parmak, arada "dokunarak" secilse de parmagin yerine gitmez.
        let mut l = e.olay(o(true, Indi, 1, 50., 50., 3000)).0;
        l.extend(e.olay(o(false, Kalkti, 1, 50., 50., 3060)).0);
        assert!(!l.iter().any(|i| matches!(i, Git(..))), "{l:?}");
    }

    /// Fare kutusuna yapilan tik, hemen ardindan goruntuye dokununca eski yere tiklatmaz.
    #[test]
    fn taps_on_box_and_picture_do_not_mix() {
        let mut e = El::default();
        assert_eq!(oyna(&mut e, true, &[(1, Indi, 300., 150., 0), (1, Kalkti, 300., 150., 50)]), SOL);
        // Yakin yere, 300 ms icinde: kendi yerine tiklar.
        assert_eq!(oyna(&mut e, false, &[(1, Indi, 306., 150., 150), (1, Kalkti, 306., 150., 200)]), [Git(0.765, 0.75), SOL[0], SOL[1]]);
        // Gezdirirken ya da beklerken degen ikinci parmak sag tik degildir.
        let l = oyna(&mut e, true, &[(1, Indi, 50., 100., 2000), (1, Gezdi, 70., 100., 2040), (1, Gezdi, 90., 100., 2080), (2, Indi, 200., 100., 2120), (2, Kalkti, 200., 100., 2180), (1, Kalkti, 90., 100., 2220)]);
        assert!(!l.iter().any(|i| matches!(i, Dugme(..))), "{l:?}");
        assert_eq!(oyna(&mut e, true, &[(1, Indi, 50., 100., 4000), (2, Indi, 200., 100., 4500), (2, Kalkti, 200., 100., 4560), (1, Kalkti, 50., 100., 4600)]), []);
    }

    /// Goruntunun cevresindeki bos yer: dokunmak tiklamaz, iki parmakla yine buyur ve kayar.
    #[test]
    fn empty_area_never_clicks_but_pinches() {
        let mut e = El::default();
        let dis = |tur, no, x: f32, t| Olay { sx: x / 400.0, sy: 1.6, ..o(false, tur, no, x, 320., t) };
        for t in [0, 200] { for (tur, ek) in [(Indi, 0), (Kalkti, 50)] { assert_eq!(e.olay(dis(tur, 1, 50., t + ek)), (vec![], None)) } }
        for (tur, x, t) in [(Indi, 50., 1000), (Gezdi, 90., 1050), (Gezdi, 120., 1100), (Kalkti, 120., 1150)] { assert_eq!(e.olay(dis(tur, 1, x, t)), (vec![], None)) }
        let mut oran = 1.0;
        for (tur, no, x, t) in [(Indi, 1, 150., 2000), (Indi, 2, 250., 2010), (Gezdi, 1, 125., 2030), (Gezdi, 2, 275., 2030), (Gezdi, 1, 100., 2046), (Gezdi, 2, 300., 2046), (Kalkti, 1, 100., 2060), (Kalkti, 2, 300., 2070)] {
            let (l, b) = e.olay(dis(tur, no, x, t));
            assert_eq!(l, []);
            if let Some(b) = b { oran *= b.oran }
        }
        assert!((oran - 200. / 150.).abs() < 1e-3, "{oran}");
        // Hemen ardindan goruntuye dokunmak bir kez tiklar.
        assert_eq!(oyna(&mut e, false, &[(1, Indi, 100., 100., 2200), (1, Kalkti, 100., 100., 2250)]), [Git(0.25, 0.5), SOL[0], SOL[1]]);
    }

    #[test]
    fn pinch_zooms_and_zoomed_finger_pans() {
        let mut e = El::default();
        let mut s = vec![(1, Indi, 150., 100., 0), (2, Indi, 250., 100., 10)];
        s.extend([(1, Gezdi, 130., 100., 30), (2, Gezdi, 270., 100., 31), (1, Gezdi, 120., 100., 50)]);
        let b: Vec<_> = s.iter().filter_map(|s| e.olay(o(false, s.1, s.0, s.2, s.3, s.4)).1).collect();
        assert!(matches!(b[..], [Bak { oran, .. }] if (oran - 150. / 140.).abs() < 1e-3), "{b:?}");
        assert_eq!(oyna(&mut e, false, &[(1, Kalkti, 120., 100., 60), (2, Kalkti, 270., 100., 70)]), []);
        // Hizli acis: iki parmagin haberi ayni ana ait, sirasi kaydirma sanilmaz.
        let s = [(1, Indi, 150., 100., 500), (2, Indi, 250., 100., 510), (1, Gezdi, 125., 100., 530), (2, Gezdi, 275., 100., 530), (1, Gezdi, 115., 100., 546), (2, Gezdi, 285., 100., 546), (1, Kalkti, 115., 100., 560), (2, Kalkti, 285., 100., 560)];
        let (mut oran, mut dx) = (1.0, 0.0);
        for s in s {
            let (l, b) = e.olay(o(false, s.1, s.0, s.2, s.3, s.4));
            assert!(l.iter().all(|i| matches!(i, Say(..))), "{l:?}");
            if let Some(b) = b { oran *= b.oran; dx += b.dx }
        }
        assert!((oran - 170. / 150.).abs() < 1e-3 && f32::abs(dx) < 1e-3, "{oran} {dx}");
        let mut z = |t, x, ms| { let mut v = o(false, t, 1, x, 100., ms); v.yakin = true; e.olay(v) };
        z(Indi, 100., 1000);
        z(Gezdi, 120., 1020);
        assert_eq!(z(Gezdi, 125., 1040), (vec![], Some(Bak { oran: 1.0, dx: 5.0, dy: 0.0 })));
        assert_eq!(z(Kalkti, 125., 1060).0, []);
    }

    /// Ne gelirse gelsin her basilan birakilir.
    #[test]
    fn nothing_stays_pressed() {
        use rand::{RngExt, SeedableRng, rngs::StdRng};
        let mut r = StdRng::seed_from_u64(7);
        for _ in 0..3000 {
            let (mut e, mut b, mut t) = (El::default(), [0i32; 3], 0);
            let yuzey = r.random_bool(0.5);
            let bak = |l: Vec<Is>, b: &mut [i32; 3]| for i in l { if let Dugme(n, d) = i { b[n as usize] += if d { 1 } else { -1 }; assert!((0..=1).contains(&b[n as usize])) } };
            for _ in 0..40 {
                t += r.random_range(0..200);
                let tur = [Indi, Indi, Gezdi, Gezdi, Gezdi, Gezdi, Kalkti, Kalkti, Iptal][r.random_range(0..9usize)];
                let (l, _) = e.olay(Olay { yakin: r.random_bool(0.3), ..o(yuzey, tur, r.random_range(0..4), r.random_range(0.0..400.), r.random_range(0.0..200.), t) });
                for i in &l { if let Say(n, _) = i { if r.random_bool(0.5) { let u = e.uzun(*n).unwrap_or_default(); bak(u, &mut b) } } }
                bak(l, &mut b);
            }
            bak(e.birak().into_iter().collect(), &mut b);
            assert_eq!(b, [0; 3]);
        }
    }

    /// Kalkan parmagin yeri bozuk gelirse suruklenen dugme yine birakilir.
    #[test]
    fn broken_lift_still_releases() {
        let mut e = El::default();
        let o = |tur, x: f32, t| Olay { yuzey: true, tur, no: 0, x, y: 50.0, sx: 0.5, sy: 0.5, en: 300.0, boy: 170.0, yakin: false, t };
        e.olay(o(Tur::Indi, 50.0, 0));
        e.olay(o(Tur::Kalkti, 50.0, 40));
        e.olay(o(Tur::Indi, 50.0, 120));
        let l = [70.0, 90.0].iter().enumerate().flat_map(|(i, x)| e.olay(o(Tur::Gezdi, *x, 140 + i as i64 * 16)).0).collect::<Vec<_>>();
        assert!(l.contains(&Is::Dugme(0, true)), "{l:?}");
        assert_eq!(e.olay(o(Tur::Kalkti, f32::NAN, 200)).0, [Is::Dugme(0, false)]);
        assert!(e.olay(o(Tur::Indi, 50.0, i64::MIN)).1.is_none() && e.olay(o(Tur::Kalkti, 50.0, i64::MAX)).1.is_none());
    }
}
