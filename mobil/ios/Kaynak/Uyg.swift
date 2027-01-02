import Network
import SwiftUI
import UniformTypeIdentifiers

struct Satir: Decodable, Hashable {
    var kim: String
    var yazi: String
    var ben: Bool
    /// Geldigi an, 1970'ten beri saniye.
    var an = 0
    private static let tr = Locale(identifier: "tr_TR")
    private var tarih: Date { Date(timeIntervalSince1970: TimeInterval(an)) }
    var saat: String { tarih.formatted(.dateTime.hour(.twoDigits(amPM: .omitted)).minute(.twoDigits).locale(Self.tr)) }
    var gun: String { tarih.formatted(.dateTime.day().month(.wide).year().locale(Self.tr)) }
}

struct Durum: Decodable {
    var surum: UInt64 = .max
    var nesil: UInt32 = 0
    var hazir = false
    var asama = "bos"
    var neden = ""
    var ad = ""
    var kimlik = ""
    var oda = false
    var ekranlar = 1
    var ekran = 0
    var gizli = false
    var ses = false
    var odadakiler: [String] = []
    var kalan_dk = 0
    var sohbet: [Satir] = []
    var kontrol = false
    var istenir = false
    var istek = ""
    var yazar = false
    var tutulan = 0
    var pano = false
    var pano_no = 0
    var titre = 0
    var engel = 0
}

private struct Ham: Decodable { var kare = 0; var bayt: Int64 = 0; var hazirlama = 0; var yol = 0; var dogrudan = true }
struct Olcum { var kare = 0; var ms = 0; var mbit = 0.0; var toplamMb = 0; var dogrudan = true }

/// Ekranlarin okudugu tek yer.
@MainActor final class Uyg: ObservableObject {
    static let bu = Uyg()

    @Published var d = Durum() { didSet { if d.asama != oldValue.asama || d.ses != oldValue.ses { sesAyar() } } }
    @Published var olcum = Olcum()
    @Published var arkadaslar: [Arkadas] = []
    /// Izlenen ya da aranan kisi; listemdeki adiyla.
    @Published var kime = ""
    @Published var kapandi = false
    @Published var sekme = 0
    /// PC'nin kalite sayisi: 4 en iyi, 2 720p, 3 540p.
    @Published var kalite = 4
    /// Bilgisayarin sesi: acik mi, yuzde kac.
    @Published var sesAcik = UserDefaults.standard.object(forKey: "ses") as? Bool ?? true { didSet { UserDefaults.standard.set(sesAcik, forKey: "ses"); Cekirdek.emir(.ses, sesAcik ? 1 : 0); sesAyar() } }
    @Published var duzey = UserDefaults.standard.object(forKey: "duzey") as? Int ?? 100 { didSet { UserDefaults.standard.set(duzey, forKey: "duzey"); Cekirdek.emir(.duzey, duzey); if !sesAcik, duzey > 0 { sesAcik = true } else { sesAyar() } } }
    @AppStorage("takma") var takma = ""
    /// 0 telefona uy, 1 acik, 2 koyu.
    @AppStorage("tema") var tema = 0
    /// Arka planda kac dakika sonra kapansin.
    @AppStorage("sure") var sure = 5
    /// Arkadas listesi: 0 tumu, 1 favoriler.
    @AppStorage("liste") var liste = 0
    @AppStorage("tasarruf") var tasarruf = true
    /// Baska uygulamada yeni bir yazi kopyalanip donuldu: klavyenin ustunde hemen gorunsun.
    @Published var taze = false
    private var panoSayi = UIPasteboard.general.changeCount
    /// Kontrol ekrani acik mi; ustte kisa sure gorunen bilgi.
    @Published fileprivate(set) var kontrolde = false
    @Published private(set) var bilgi = ""
    /// 1: ekranin tamami fare yuzeyidir, 0: dokunulan yere tiklar.
    @AppStorage("yuzey") var yuzey = 1
    /// Dikeyde goruntunun altinda ayri fare kutusu ve tik dugmeleri dursun mu.
    @AppStorage("kutu") var kutu = false
    /// Hareketleri anlatan yazi gorunsun mu.
    @AppStorage("rehber") var rehber = true
    /// Her "Hareketleri goster"de artar: yazi zaten acikken de bastan baslasin.
    @Published var goster = 0
    /// Arkadasi cekince ne olacagini anlatan satir; ilk cekisten sonra cikmaz.
    @AppStorage("ipucu") var ipucu = true

    private(set) var deneme = false
    private var hedef = ""
    private var sifre = ""
    private(set) var alta: Date?
    private var izin = UIBackgroundTaskIdentifier.invalid
    private let ag = NWPathMonitor()
    private var pahali = false
    /// Her baglanti ve bitirmede artar; eskisinden kalan haber yenisine karismaz.
    private var nesil: UInt32 = 0
    private var kaliteElle = false
    private var onayli: UInt32 = .max
    private var onceki = (kare: 0, bayt: Int64(0), an: Date())

    var bagli: Bool { ["ariyor", "soru", "onay", "izliyor", "kopuk"].contains(d.asama) }
    var izliyor: Bool { d.asama == "izliyor" || d.asama == "kopuk" }

    func baslat() {
        #if DEBUG
        // Once isaretlenir: ornek ekran kurulurken ses acilmasin.
        deneme = ProcessInfo.processInfo.environment["CEMO_EKRAN"] != nil
        if Ornek.kur(self) { return }
        #endif
        oku()
        let (t, c) = (takma, UIDevice.current.model)
        Cekirdek.sira.async { let k = Kasa.kimlik(); _ = cemo_kur(k, t, c) }
        Cekirdek.emir(.ses, sesAcik ? 1 : 0); Cekirdek.emir(.duzey, duzey)
        ag.pathUpdateHandler = { p in
            Cekirdek.emir(.agDegisti)
            Task { @MainActor in Uyg.bu.agTuru(p.isExpensive) }
        }
        ag.start(queue: .global(qos: .utility))
        Thread.detachNewThread {
            var s = UInt64.max
            while true {
                guard let y = try? JSONDecoder().decode(Durum.self, from: Cekirdek.al(cemo_durum(s, 1000))) else { Thread.sleep(forTimeInterval: 0.05); continue }
                if y.surum == s { continue }
                s = y.surum
                DispatchQueue.main.async { Uyg.bu.yeni(y) }
            }
        }
        Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in Task { @MainActor in Uyg.bu.olc() } }
    }

    func takmaYaz(_ s: String) {
        takma = String(s.prefix(24))
        let t = takma, c = UIDevice.current.model
        Cekirdek.sira.async { _ = cemo_kur(nil, t, c) }
    }

    func izle(_ h: String, _ s: String, _ ad: String) {
        (hedef, sifre, kime, kapandi, kontrolde, bilgi) = (h, s, ad, false, false, "")
        d = Durum(surum: d.surum, hazir: d.hazir, asama: "ariyor")
        kalite = tasarruf && pahali ? 3 : 4
        kaliteElle = false
        nesil += 1
        let q = kalite, n = nesil
        Cekirdek.sira.async {
            cemo_emir(Emir.kalite.rawValue, Int32(q))
            if !cemo_baglan(h, s, n) { DispatchQueue.main.async { if Uyg.bu.nesil == n { Uyg.bu.d.asama = "bitti"; Uyg.bu.d.neden = "Numara eksik ya da yanlış." } } }
        }
    }

    func yeniden() { izle(hedef, sifre, kime) }
    /// Izlerken Wi-Fi'dan mobil internete gecildi ya da dondu; elle secilen kaliteye dokunulmaz.
    private func agTuru(_ p: Bool) {
        if p == pahali { return }
        pahali = p
        if tasarruf, bagli, !kaliteElle { kalite = p ? 3 : 4; Cekirdek.emir(.kalite, kalite) }
    }

    var sesVar: Bool { sesAcik && d.ses && duzey > 0 }
    private func sesAyar() { if !deneme { Hoparlor.bu.ac(izliyor && sesVar && alta == nil) } }

    /// "Bu kisi mi?" sorusunun cevabi; sifre ancak "evet"ten sonra gider.
    func cevapla(_ evet: Bool) { if evet { let n = Int(d.nesil); d.asama = "ariyor"; Cekirdek.emir(.cevap, n) } else { bitir() } }

    func bitir() { nesil += 1; kapandi = false; d.asama = "bos"; Cekirdek.emir(.bitir) }

    // MARK: kontrol

    func kontrolEt() {
        kontrolde = true
        Cekirdek.hemen(.kontrolde, 1)
        if !d.kontrol, d.istenir, d.istek != "bekliyor" { d.istek = "bekliyor"; Cekirdek.hemen(.kontrolIste) }
    }
    func izlemeyeDon() { kontrolde = false; soyle(""); Cekirdek.hemen(.kontrolde, 0) }

    private var bilgiNo = 0
    func soyle(_ s: String, _ sn: Double = 2.2) {
        bilgi = s
        bilgiNo += 1
        let n = bilgiNo
        if !s.isEmpty { Task { try? await Task.sleep(nanoseconds: UInt64(sn * 1e9)); if bilgiNo == n { bilgi = "" } } }
    }

    /// Bilgisayarda secili yaziyi bu telefonun panosuna getirir.
    func telefonaKopyala() {
        if !d.pano { return soyle("Ortak pano kapalı. Bilgisayarda CemoDesk'ten açılabilir.", 4) }
        let n = d.pano_no
        Cekirdek.hemen(.kopyala)
        Task { try? await Task.sleep(nanoseconds: 2_500_000_000); if d.pano_no == n, kontrolde { soyle("Bilgisayarda seçili yazı bulunamadı", 3) } }
    }
    private func panoGeldi() {
        let s = String(decoding: Cekirdek.al(cemo_pano()), as: UTF8.self)
        guard !s.isEmpty, kontrolde else { return }
        // Yalnizca bu telefonda kalir, baska Apple cihazlarina gitmez.
        UIPasteboard.general.setItems([[UTType.utf8PlainText.identifier: s]], options: [.localOnly: true])
        (panoSayi, taze) = (UIPasteboard.general.changeCount, false)
        soyle("Seçili yazı telefonuna kopyalandı")
    }

    func kaliteSec(_ q: Int) { kaliteElle = true; kalite = q; Cekirdek.emir(.kalite, q) }
    func yaz(_ s: String) { Cekirdek.sira.async { cemo_yaz(s) } }
    private var okundu = false
    /// Gecici bir hatada liste okunamadiysa sonra yeniden denenir; okunana kadar eskisinin ustune yazilmaz.
    private func oku() {
        guard !okundu, !deneme, let l = Kasa.arkadaslar() else { return }
        okundu = true
        // Bu arada baglanilan kisinin eski adi, sifresi ve yildizi kaybolmasin.
        let yeni = arkadaslar.map { a -> Arkadas in
            guard let e = l.first(where: { $0.id == a.id }) else { return a }
            return Arkadas(id: a.id, ad: e.ad, sifre: a.sifre.isEmpty ? e.sifre : a.sifre, son: a.son, favori: a.yildizli || e.yildizli)
        }
        arkadaslar = yeni + l.filter { e in !yeni.contains { $0.id == e.id } }
    }
    /// Yazilamayan liste: uygulama one gelince yeniden denenir.
    private var bekleyen = false
    private func kaydet() {
        oku()
        bekleyen = true
        guard okundu else { return }
        let l = arkadaslar
        Cekirdek.sira.async { let oldu = Kasa.arkadaslar(l); Task { @MainActor in if oldu, Uyg.bu.arkadaslar == l { Uyg.bu.bekleyen = false } } }
    }

    func yildiz(_ a: Arkadas) {
        guard let i = arkadaslar.firstIndex(where: { $0.id == a.id }) else { return }
        arkadaslar[i].favori = !arkadaslar[i].yildizli
        kaydet()
    }
    func sil(_ a: Arkadas) { arkadaslar.removeAll { $0.id == a.id }; kaydet() }

    private func yeni(_ y: Durum) {
        if y.nesil != nesil { d.surum = y.surum; d.hazir = y.hazir; return }
        let once = d.asama
        // Yazilan sifre listemdeki bu kisinin (ad degil, anahtar ayni) kayitli sifresiyse sormaya gerek yok.
        if y.asama == "soru", arkadaslar.contains(where: { $0.id == y.kimlik && $0.sifre == sifre }) {
            var z = y; z.asama = "ariyor"; d = z
            if onayli != nesil { onayli = nesil; Cekirdek.emir(.cevap, Int(nesil)) }
            return
        }
        let (eskiPano, izinli, titre) = (d.pano_no, d.kontrol, d.titre)
        d = y
        if y.pano_no != eskiPano, y.pano_no > 0 { panoGeldi() }
        if y.titre != titre, y.titre > 0 { UIImpactFeedbackGenerator(style: .medium).impactOccurred() }
        if kontrolde, y.kontrol, !izinli { soyle("Kontrol artık sende") }
        if y.asama == "izliyor", once != "izliyor" { Haber.izin() }
        guard y.asama == "izliyor", once != "izliyor" else { return }
        if y.oda { kime = y.ad; return }
        oku()
        let eski = arkadaslar.first { $0.id == y.kimlik }
        // Ad degisse de listemdeki kalir: taniyan anahtardir, ad degil.
        let a = Arkadas(id: y.kimlik, ad: eski?.ad ?? (y.ad.components(separatedBy: " (").first ?? y.ad), sifre: sifre.isEmpty ? eski?.sifre ?? "" : sifre, son: Date(), favori: eski?.favori)
        kime = a.ad
        arkadaslar = [a] + arkadaslar.filter { $0.id != a.id }
        kaydet()
    }

    private func olc() {
        guard d.asama == "izliyor", let h = try? JSONDecoder().decode(Ham.self, from: Cekirdek.al(cemo_olcum())) else { return }
        let sn = max(Date().timeIntervalSince(onceki.an), 0.001)
        olcum = Olcum(kare: max(0, Int((Double(h.kare - onceki.kare) / sn).rounded())), ms: h.hazirlama + h.yol, mbit: Double(h.bayt - onceki.bayt) * 8 / sn / 1e6, toplamMb: Int(h.bayt >> 20), dogrudan: h.dogrudan)
        onceki = (h.kare, h.bayt, Date())
    }

    // MARK: arka plan

    func arkada() {
        guard bagli, !deneme, alta == nil else { return }
        let an = Date()
        alta = an
        if sure == 0 { return sonlandir() }
        Cekirdek.emir(.duraklat, sure * 60)
        sesAyar()
        Haber.bekliyor(kime, sure, an)
        // iPhone uygulamayi birazdan dondurur; o ana kadar baglanti acik kalsin.
        izin = UIApplication.shared.beginBackgroundTask { Task { @MainActor in Uyg.bu.izniBirak() } }
    }

    func onde() {
        izniBirak()
        // Yazinin kendisi okunmaz, yalnizca degisip degismedigine bakilir; iPhone bunun icin izin sormaz.
        if UIPasteboard.general.changeCount != panoSayi { panoSayi = UIPasteboard.general.changeCount; taze = UIPasteboard.general.hasStrings }
        if !deneme { Haber.sil() } // onceki calismadan kalan da silinir
        if bekleyen { kaydet() } else { oku() }
        guard let a = alta else { return }
        alta = nil
        // Cekirdek sureyi kendi doldurduysa durum "bitti"dir; ikisinde de ayni ekran cikar.
        if Date().timeIntervalSince(a) >= Double(sure) * 60 { if bagli || d.asama == "bitti" { sonlandir() } } else { Cekirdek.emir(.surdur); sesAyar() }
    }

    private func sonlandir() { nesil += 1; Cekirdek.emir(.bitir); Cekirdek.emir(.surdur); d.asama = "bos"; kapandi = true; alta = nil }
    private func izniBirak() { if izin != .invalid { UIApplication.shared.endBackgroundTask(izin); izin = .invalid } }
}

#if DEBUG
/// Ekran resimleri icin: simulator CEMO_EKRAN ile acilir, cekirdek calismaz. Adlar uydurmadir.
@MainActor enum Ornek {
    static func kur(_ u: Uyg) -> Bool {
        let o = ProcessInfo.processInfo.environment
        guard let e = o["CEMO_EKRAN"] else { return false }
        #if targetEnvironment(simulator)
        // Bir onceki denemede secilenler kalmasin.
        if let b = Bundle.main.bundleIdentifier { UserDefaults.standard.removePersistentDomain(forName: b) }
        #endif
        u.takma = e == "ad" ? "" : "Deniz"
        u.tema = o["CEMO_TEMA"].flatMap(Int.init) ?? 2
        u.kime = "Mert"
        u.olcum = Olcum(kare: 58, ms: 41, mbit: 9.4, toplamMb: 212)
        if e != "bos" {
            let cok = ["Mert", "Deniz", "Ali", "Zeynep", "Işıl", "İbrahim", "Çağrı", "Gökçe", "Umut", "Selin", "Barış", "Ece"]
            u.arkadaslar = cok.prefix(o["CEMO_KISI"].flatMap(Int.init) ?? 4).map { Arkadas(id: $0, ad: $0, sifre: $0 == "Mert" ? "x" : "", son: Date(), favori: ["Ali", "Selin"].contains($0)) }
        }
        u.liste = e == "favori" ? 1 : 0
        u.d = Durum(hazir: true)
        switch e {
        case "numara": u.sekme = 1
        case "ayar": u.sekme = 2
        case "onay": u.d.asama = "onay"
        case "soru": u.d.asama = "soru"; u.d.ad = "Ece (evpc)"; u.arkadaslar.removeAll { $0.ad == "Ece" }
        case "benzer": u.d.asama = "soru"; u.d.ad = "Mert (evpc)"
        case "kapandi": u.kapandi = true
        case "izle", "kopuk", "kontrol":
            u.d = Durum(hazir: true, asama: e == "kopuk" ? "kopuk" : "izliyor", ad: "Mert (evpc)", ekranlar: 2, ses: true,
                        sohbet: [Satir(kim: "Mert (evpc)", yazi: "Görüntü geliyor mu?", ben: false, an: 1_798_900_320), Satir(kim: "Deniz (iPhone)", yazi: "Evet, çok net 👍", ben: true, an: 1_798_900_380), Satir(kim: "Mert (evpc)", yazi: "Birazdan başlıyorum", ben: false, an: 1_798_900_500)])
            if e == "kontrol" {
                let alt = o["CEMO_ALT"] ?? ""
                (u.kontrolde, u.rehber, u.yuzey, u.kutu) = (true, true, alt == "dokun" ? 0 : 1, alt == "kutu")
                (u.d.istenir, u.d.yazar, u.d.pano) = (true, true, true)
                if alt == "istek" || alt == "ret" { u.d.istek = alt == "ret" ? "ret" : "bekliyor" } else { u.d.kontrol = true; u.d.tutulan = alt == "klavye" ? 1 : 0 }
            }
        default: break
        }
        return true
    }
}
#endif
