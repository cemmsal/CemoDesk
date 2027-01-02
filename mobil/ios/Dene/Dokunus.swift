import XCTest

/// Simulatorde gercek dokunuslar. Uygulama ornek ekranla acilir (CEMO_EKRAN): cekirdek calismaz, aga cikilmaz, adlar uydurmadir.
/// Cekirdege gidecek emirler gorunmeyen "iz" yazisindan okunur (CEMO_IZ).
final class Dokunus: XCTestCase {
    private let u = XCUIApplication()

    override func setUp() {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    // MARK: yardimcilar

    private func ac(_ ekran: String, _ ek: [String: String] = [:]) {
        let klip = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("deneme/klip.bin").path
        u.launchEnvironment = ["CEMO_EKRAN": ekran, "CEMO_IZ": "1", "CEMO_KLIP": klip].merging(ek) { $1 }
        u.launch()
    }
    /// Simgenin adi dugmenin adindan once okunabilir: sonuna bakilir.
    private func d(_ ad: String) -> XCUIElement { u.buttons.matching(NSPredicate(format: "label ENDSWITH %@", ad)).firstMatch }
    private func her(_ ad: String) -> XCUIElement { u.descendants(matching: .any).matching(NSPredicate(format: "label == %@", ad)).firstMatch }
    private func yazi(_ s: String) -> XCUIElement { u.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", s)).firstMatch }
    private func gor(_ e: XCUIElement, _ ne: String = "", satir: UInt = #line) { XCTAssertTrue(e.waitForExistence(timeout: 12), "gorunmedi: \(ne) \(e)", line: satir) }
    private func git(_ e: XCUIElement, satir: UInt = #line) {
        let s = Date()
        while e.exists, Date().timeIntervalSince(s) < 8 { RunLoop.current.run(until: Date() + 0.2) }
        XCTAssertFalse(e.exists, "hala gorunuyor: \(e)", line: satir)
    }
    private func olsun(_ ne: @autoclosure () -> String, satir: UInt = #line, _ k: () -> Bool) {
        let s = Date()
        while !k(), Date().timeIntervalSince(s) < 8 { RunLoop.current.run(until: Date() + 0.2) }
        XCTAssertTrue(k(), ne(), line: satir)
    }
    private func bas(_ ad: String, satir: UInt = #line) { let e = d(ad); gor(e, ad, satir: satir); e.tap() }
    /// iOS 26 soruyu balonda acar, "Vazgec" koymaz: disina dokununca kapanir. Eskisinde dugme vardir.
    private func disinaDokun() {
        if d("Vazgeç").exists { d("Vazgeç").tap() } else { u.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.1)).tap() }
    }
    private var iz: String { u.staticTexts["iz"].label }
    /// Emirler tam eslesir: "tus:6" ararken "tus:65" sayilmaz. Arada bosluk varsa o sirayla art arda gitmis olmali.
    private func izde(_ s: String, satir: UInt = #line) { olsun("cekirdege gitmedi: \(s), giden: \(iz)", satir: satir) { " \(iz) ".contains(" \(s) ") } }
    private func emirler(_ bas: String...) -> [String] { iz.split(separator: " ").map(String.init).filter { e in bas.contains { e.hasPrefix($0) } } }

    // MARK: ana ekran

    func testSekmelerVeAyarlar() {
        ac("ana")
        gor(yazi("Kimi izleyelim?"))
        bas("Ayarlar")
        bas("1 dk")
        gor(yazi("1 dakika içinde dönersen"))
        u.swipeUp()
        bas("Açık")
        olsun("acik gorunum secilmedi") { d("Açık").isSelected && !d("Koyu").isSelected }
        bas("Numara")
        gor(yazi("Numarayla bağlan"))
        bas("Arkadaşlar")
        gor(yazi("Kimi izleyelim?"))
    }

    func testIlkAcilistaAdSorulur() {
        ac("ad")
        let a = u.textFields["Takma adın"]
        gor(a)
        XCTAssertFalse(d("Devam").isEnabled)
        a.tap(); a.typeText("Deneme")
        bas("Devam")
        gor(yazi("Kimi izleyelim?"))
    }

    func testFavori() {
        ac("ana")
        bas("Mert favorilere ekle")
        gor(d("Mert favorilerden çıkar"))
        bas("Favoriler")
        gor(d("Mert ekranını izle"))
        XCTAssertFalse(d("Zeynep ekranını izle").exists)
        bas("Mert favorilerden çıkar")
        git(d("Mert ekranını izle"))
        bas("Tümü")
        gor(d("Mert favorilere ekle"))
    }

    func testKaydirma() {
        ac("ana")
        let m = d("Mert ekranını izle")
        gor(m)
        m.swipeLeft()
        bas("Çıkar")
        gor(d("Listeden çıkar"))
        disinaDokun()
        git(d("Listeden çıkar"))
        gor(m)
        m.swipeLeft()
        bas("Çıkar")
        bas("Listeden çıkar")
        git(m)
        let z = d("Zeynep ekranını izle")
        z.swipeRight()
        if d("Favori yap").waitForExistence(timeout: 2) { d("Favori yap").tap() }
        gor(d("Zeynep favorilerden çıkar"))
    }

    func testArama() {
        ac("ana", ["CEMO_KISI": "12"])
        let a = u.textFields["Arkadaş ara"]
        gor(a)
        a.tap(); a.typeText("isil")
        gor(d("Işıl ekranını izle"))
        git(d("Mert ekranını izle"))
        bas("Aramayı temizle")
        gor(d("Mert ekranını izle"))
    }

    // MARK: baglanma

    func testNumaraVeSifre() {
        ac("numara")
        let n = u.textFields["Numara"], b = u.buttons["Bağlan"]
        gor(n)
        XCTAssertFalse(b.isEnabled)
        n.tap(); n.typeText("12345678")
        XCTAssertFalse(b.isEnabled, "8 haneyle baglanilabiliyor")
        n.typeText("9")
        olsun("9 haneyle baglanilamiyor") { b.isEnabled }
        n.typeText("01")
        gor(yazi("en fazla 10 hane"))
        XCTAssertFalse(b.isEnabled)
        n.typeText(XCUIKeyboardKey.delete.rawValue + XCUIKeyboardKey.delete.rawValue)
        olsun("silince duzelmedi") { b.isEnabled }
        // Sifre kutusu hep aciktir ve bos birakilabilir.
        let s = u.secureTextFields["Şifre (isteğe bağlı)"]
        gor(s)
        s.tap(); s.typeText("gizli1")
        XCTAssertNotEqual(s.value as? String, "gizli1", "sifre acik gorunuyor")
        bas("Şifreyi göster")
        let a = u.textFields["Şifre (isteğe bağlı)"]
        gor(a)
        XCTAssertEqual(a.value as? String, "gizli1")
        bas("Şifreyi gizle")
        gor(s)
        XCTAssertTrue(b.isEnabled)
        b.tap()
        gor(yazi("Bağlantı yok"))
        bas("Ana ekran")
        gor(d("Arkadaşlar"))
    }

    func testBeklerkenVazgec() {
        ac("onay")
        gor(yazi("Onay bekleniyor"))
        bas("Vazgeç")
        gor(yazi("Kimi izleyelim?"))
    }

    /// Numara baskasininsa sifre gitmeden vazgecilir; "Evet" cekirdege tek cevap gonderir.
    func testKisiSorusu() {
        ac("benzer")
        gor(yazi("aynı adı kullanan başka biri"))
        bas("Vazgeç")
        gor(yazi("Kimi izleyelim?"))
        // "bitir" gittiyse ondan once gidecek bir cevap da yazilmis olurdu.
        izde("bitir:0")
        XCTAssertEqual(emirler("cevap"), [], iz)
        ac("soru")
        bas("Evet, bağlan")
        olsun("cevap gitmedi: \(iz)") { !emirler("cevap").isEmpty }
        RunLoop.current.run(until: Date() + 1)
        XCTAssertEqual(emirler("cevap", "bitir").count, 1, iz)
    }

    // MARK: izleme

    func testIzlemeVeTamEkran() {
        ac("izle")
        let m = u.textFields["Mesaj yaz"]
        gor(m)
        bas("Ayar")
        bas("önce kare hızı")
        izde("kalite:2")
        bas("Monitör")
        izde("ekran:1")
        bas("Tam ekran")
        gor(d("Dikey görünüme dön"))
        olsun("yatay olmadi") { u.frame.width > u.frame.height }
        let alan = her("Menüleri göster ya da gizle")
        alan.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        olsun("menuler gizlenmedi") { !d("Dikey görünüme dön").isHittable }
        alan.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        olsun("menuler geri gelmedi") { d("Dikey görünüme dön").isHittable }
        bas("Dikey görünüme dön")
        gor(d("Tam ekran"))
        m.tap(); m.typeText("merhaba")
        bas("Gönder")
        olsun("gonderilen mesaj kutuda kaldi") { (m.value as? String ?? "") == "Mesaj yaz" || (m.value as? String ?? "").isEmpty }
    }

    // MARK: kontrol

    /// Ozel tus: bir kez basilir, parmak kalkinca bir kez birakilir.
    private func tusaBas(_ ad: String, _ n: Int, sure: TimeInterval = 0, satir: UInt = #line) {
        let e = d(ad)
        gor(e, ad, satir: satir)
        if sure > 0 { e.press(forDuration: sure) } else { e.tap() }
        izde("tusTut:\(n + 256) tusTut:\(n)", satir: satir)
    }

    func testKontrolMenusu() {
        ac("kontrol")
        gor(d("Klavye"))
        bas("Tuşlar")
        tusaBas("Enter", 6)
        tusaBas("F5", 22)
        // Oka basili tutmak art arda basmak degildir: karakter takilmadan yurur.
        let once = emirler("tus").count
        tusaBas("Sağ ok", 11, sure: 1.5)
        XCTAssertEqual(emirler("tus").count, once + 2, iz)
        bas("Ctrl")
        izde("tut:0")
        bas("Tuşları kapat")
        bas("Eylemler")
        bas("Görev Yöneticisi")
        izde("kisayol:1")
        bas("Eylemler")
        bas("Masaüstünü göster")
        izde("kisayol:2")
        bas("Eylemler")
        bas("Ekran klavyesi")
        izde("kisayol:8")
        bas("Eylemler")
        bas("Monitör 2")
        izde("ekran:1")
        disinaDokun()
        bas("Bitir")
        bas("Devam et")
        gor(d("Klavye"))
        bas("Bitir")
        u.alerts.buttons["Bitir"].tap()
        izde("bitir:0")
        gor(yazi("Kimi izleyelim?"))
    }

    func testFareYuzeyi() {
        ac("kontrol")
        let e = her("Bilgisayarın ekranı")
        gor(e)
        // Her hareket cekirdege ulasmali ve inen her parmak kalkmali, yoksa fare dugmesi karsida basili kalir.
        var parmak = 0
        for (ad, n, yap) in [("dokunma", 1, { e.tap() }), ("kaydirma", 1, { e.swipeLeft() }), ("basili tutma", 1, { e.press(forDuration: 1) }), ("iki parmak", 2, { e.pinch(withScale: 2, velocity: 2) })] as [(String, Int, () -> Void)] {
            yap()
            parmak += n
            olsun("\(ad): \(parmak) parmak beklenirken giden \(iz)") { emirler("dokun0").count == parmak && emirler("dokun2").count == parmak }
        }
        XCTAssertEqual(emirler("dokun3"), [], iz)
        gor(d("Klavye"))
    }

    func testFareDugmeleri() {
        ac("kontrol", ["CEMO_ALT": "kutu"])
        let s = her("Sol tık")
        gor(s)
        s.tap()
        izde("dugme:1 dugme:0")
        her("Sağ tık").tap()
        izde("dugme:3 dugme:2")
        bas("Aşağı kaydır")
        izde("teker:65416")
    }

    func testKlavyeVeYapistir() {
        ac("kontrol")
        bas("Klavye")
        gor(d("Kısayollar"))
        u.typeText("Selam\n")
        izde("metin:S"); izde("metin:m"); izde("tus:6")
        XCTAssertFalse(d("Telefondan yapıştır").exists, "yeni yazi kopyalanmadan dugme cikti")
        bas("Kısayollar")
        let tel = d("Telefondan yapıştır"), pc = u.buttons.matching(NSPredicate(format: "label CONTAINS %@", "PC'dekini yapıştır")).firstMatch
        gor(tel); gor(pc)
        XCTAssertLessThan(tel.frame.minY, pc.frame.minY, "telefondaki once gelmeli")
        pc.tap()
        izde("kisayol:4")
        // Baska uygulamada kopyalayip donunce dugme kendiliginden cikar.
        XCUIDevice.shared.press(.home)
        UIPasteboard.general.string = "toplanti saat 15"
        RunLoop.current.run(until: Date() + 1)
        u.activate()
        if !d("Kısayollar").waitForExistence(timeout: 4) { bas("Klavye") }
        bas("Telefondan yapıştır")
        // iPhone'un kendi izin sorusu.
        let izin = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons.matching(NSPredicate(format: "label IN %@", ["Allow Paste", "Yapıştırmaya İzin Ver"])).firstMatch
        if izin.waitForExistence(timeout: 4) { izin.tap() }
        gor(u.alerts["Bilgisayara yazılsın mı?"])
        gor(yazi("toplanti saat 15"))
        u.alerts.buttons["Yaz"].tap()
        izde("yapistir:16")
    }

    func testYatayKontrol() {
        ac("kontrol")
        gor(d("Klavye"))
        XCUIDevice.shared.orientation = .landscapeLeft
        gor(d("Dikey"))
        for ad in ["Fare", "Klavye", "Tuşlar", "Eylemler", "Dikey"] {
            XCTAssertTrue(d(ad).isHittable, "\(ad) dugmesine basilamiyor")
            XCTAssertTrue(u.frame.contains(d(ad).frame), "\(ad) ekrandan tasiyor")
        }
        bas("Tuşlar")
        tusaBas("Esc", 4)
        bas("Dikey")
        olsun("dikeye donmedi") { u.frame.height > u.frame.width }
        bas("Tuşları kapat")
        gor(d("Klavye"))
    }

    func testIzinYoksa() {
        ac("kontrol", ["CEMO_ALT": "ret"])
        gor(yazi("İzin verilmedi"))
        elSurulemez()
        bas("Yeniden iste")
        gor(yazi("Kontrol izni istendi"))
        izde("kontrolIste:0")
        elSurulemez()
        XCTAssertEqual(emirler("kontrolIste").count, 1, iz)
        bas("Yalnızca izle")
        gor(u.textFields["Mesaj yaz"])
    }

    /// Karsi taraf izin vermeden ekrana dokunmak bilgisayara hicbir fare, tus ya da yazi gondermez.
    private func elSurulemez(satir: UInt = #line) {
        XCTAssertFalse(her("Bilgisayarın ekranı").exists, "izin yokken dokunma yuzeyi acik", line: satir)
        for ad in ["Klavye", "Tuşlar", "Eylemler", "Sol tık", "Telefondan yapıştır"] { XCTAssertFalse(d(ad).exists, "izin yokken \(ad) acik", line: satir) }
        let orta = u.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
        for _ in 0..<2 { orta.tap(); RunLoop.current.run(until: Date() + 0.7) }
        XCTAssertEqual(emirler("dokun", "dugme", "teker", "tus", "tut", "kisayol", "kopyala", "metin", "yapistir"), [], iz, line: satir)
    }

    /// Yazilar dugmelere ve satirlara sigiyor mu ("sad..." gibi kesilme olmasin).
    /// Apple'in "yazi buyutulurse kesilebilir" uyarisi yalnizca not edilir: o an kesik olan bir sey yoktur.
    func testYaziKesilmiyor() throws {
        var bulgu: [String] = []
        for e in ["ana", "bos", "numara", "ayar", "ad", "onay", "soru", "kapandi", "izle", "kontrol"] {
            ac(e)
            RunLoop.current.run(until: Date() + 1)
            try u.performAccessibilityAudit(for: .textClipped) { s in
                let ad = s.element?.label ?? "?"
                if s.detailedDescription.contains("at larger Dynamic Type") { print("CEMO not \(e): \(ad)"); return true }
                bulgu.append("\(e): \(ad) | \(s.element.map { "\($0.frame)" } ?? "-") | \(s.detailedDescription)")
                let r = XCTAttachment(screenshot: s.element?.screenshot() ?? self.u.screenshot())
                r.name = "kesik-\(e)-\(ad)"; r.lifetime = .keepAlways
                self.add(r)
                return true
            }
        }
        for b in bulgu { print("CEMO kesik", b) }
        XCTAssertTrue(bulgu.isEmpty, "kesilen yazilar:\n" + bulgu.joined(separator: "\n"))
    }
}
