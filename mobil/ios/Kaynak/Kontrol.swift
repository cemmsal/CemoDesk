import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Tuslarin cekirdekteki sirasi (kopru.rs).
enum Tus {
    static let ctrl = 0, shift = 1, alt = 2, win = 3, esc = 4, tab = 5, enter = 6, geri = 7, sil = 8
    static let sol = 9, yukari = 10, sag = 11, asagi = 12, home = 13, end = 14, pgUp = 15, pgDn = 16, prtSc = 17
    static let f1 = 18, insert = 30, caps = 31
}

/// Kontrol ekraninin gecici hali: hangi panel acik.
@MainActor final class Kumanda: ObservableObject {
    enum Alt { case yok, klavye, tuslar }
    @Published var alt = Alt.yok
    @Published var eylem = false
    /// Yapistirmadan once gosterilen yazi.
    @Published var yazi: String?
    func kapat() { alt = .yok; eylem = false; yazi = nil }
}

/// Goruntunun penceresi ve buyutulmemis boyu.
struct Pencere: Equatable { var en: CGFloat = 1, boy: CGFloat = 1, gw: CGFloat = 1, gh: CGFloat = 1 }

/// Goruntunun penceredeki yeri. Kayma (x, y) ortadan uzakliktir.
struct Gorus: Equatable {
    var buyut: CGFloat = 1
    var x: CGFloat = 0
    var y: CGFloat = 0

    func sinirli(_ p: Pencere) -> Gorus {
        let mx = max((p.gw * buyut - p.en) / 2, 0), my = max((p.gh * buyut - p.boy) / 2, 0)
        return Gorus(buyut: buyut, x: min(max(x, -mx), mx), y: min(max(y, -my), my))
    }
    /// `n` parmaklarin bir onceki ortasi: oradaki nokta (dx, dy) kadar tasinir.
    func kaydir(_ p: Pencere, oran: CGFloat, dx: CGFloat, dy: CGFloat, n: CGPoint) -> Gorus {
        let b = min(max(buyut * oran, 1), 5), o = b / buyut
        return Gorus(buyut: b, x: x * o + (n.x - p.en / 2) * (1 - o) + dx, y: y * o + (n.y - p.boy / 2) * (1 - o) + dy).sinirli(p)
    }
    /// Imlec (ekranin 0..1'i) pencerenin kenarina gelince goruntu arkasindan kayar.
    func izle(_ p: Pencere, _ ix: CGFloat, _ iy: CGFloat) -> Gorus {
        func kay(_ c: CGFloat, _ v: CGFloat, _ k: CGFloat) -> CGFloat { c < k ? k - c : c > v - k ? v - k - c : 0 }
        let w = p.gw * buyut, h = p.gh * buyut
        var g = self
        if w > p.en { g.x += kay(p.en / 2 + x - w / 2 + ix * w, p.en, p.en * 0.18) }
        if h > p.boy { g.y += kay(p.boy / 2 + y - h / 2 + iy * h, p.boy, p.boy * 0.22) }
        return g.sinirli(p)
    }
    func ekranda(_ p: Pencere, _ n: CGPoint) -> CGPoint {
        let w = p.gw * buyut, h = p.gh * buyut
        return CGPoint(x: (n.x - (p.en / 2 + x - w / 2)) / w, y: (n.y - (p.boy / 2 + y - h / 2)) / h)
    }
}

// MARK: dokunus

/// Ham dokunuslari cekirdege verir; tiklama, surukleme ve kaydirma kurallari oradadir (el.rs).
final class ElGorunumu: UIView {
    /// (tur, parmak, yer, ms) -> goruntu nasil kaysin.
    var ver: (Int32, Int32, CGPoint, Int64) -> Int64 = { _, _, _, _ in 0 }
    /// (oran, dx, dy, parmaklarin bir onceki ortasi)
    var uygula: (CGFloat, CGFloat, CGFloat, CGPoint) -> Void = { _, _, _, _ in }
    var yuzey = true
    private var nolar: [ObjectIdentifier: Int32] = [:]
    private static var sayac: Int32 = 0

    override init(frame: CGRect) { super.init(frame: frame); isMultipleTouchEnabled = true }
    required init?(coder: NSCoder) { return nil }

    private func ms(_ t: UITouch) -> Int64 { Int64(t.timestamp * 1000) }

    override func touchesBegan(_ l: Set<UITouch>, with e: UIEvent?) {
        for t in l {
            Self.sayac &+= 1
            nolar[ObjectIdentifier(t)] = Self.sayac
            _ = ver(0, Self.sayac, t.location(in: self), ms(t))
        }
    }
    override func touchesMoved(_ l: Set<UITouch>, with e: UIEvent?) {
        let hepsi = (e?.touches(for: self) ?? l).filter { $0.phase != .ended && $0.phase != .cancelled }.map { $0.location(in: self) }
        let n = CGFloat(max(hepsi.count, 1))
        let orta = CGPoint(x: hepsi.reduce(0) { $0 + $1.x } / n, y: hepsi.reduce(0) { $0 + $1.y } / n)
        // Iki parmagin hareketi birlikte uygulanir, yoksa buyutmenin ortasi kayar.
        var oran: CGFloat = 1, dx: CGFloat = 0, dy: CGFloat = 0
        for t in l {
            guard let no = nolar[ObjectIdentifier(t)] else { continue }
            let r = ver(1, no, t.location(in: self), ms(t))
            if r == 0 { continue }
            oran *= CGFloat(r >> 32) / 4096
            dx += CGFloat(Int16(truncatingIfNeeded: r >> 16)) / 16
            dy += CGFloat(Int16(truncatingIfNeeded: r)) / 16
        }
        if oran != 1 || dx != 0 || dy != 0 { uygula(oran, dx, dy, CGPoint(x: orta.x - dx, y: orta.y - dy)) }
    }
    override func touchesEnded(_ l: Set<UITouch>, with e: UIEvent?) {
        for t in l { if let no = nolar.removeValue(forKey: ObjectIdentifier(t)) { _ = ver(2, no, t.location(in: self), ms(t)) } }
    }
    override func touchesCancelled(_ l: Set<UITouch>, with e: UIEvent?) { iptal() }
    func iptal() { if !nolar.isEmpty { nolar = [:]; _ = ver(3, 0, .zero, 0) } }
}

struct ElYuzeyi: UIViewRepresentable {
    /// true: fare yuzeyi. false: dokunulan yere tiklar.
    var yuzey: Bool
    var p: Pencere
    @Binding var g: Gorus
    var indi: () -> Void = {}
    func makeUIView(context: Context) -> ElGorunumu { let v = ElGorunumu(); v.backgroundColor = .clear; return v }
    func updateUIView(_ v: ElGorunumu, context: Context) {
        let (yuzey, p, b, indi) = (self.yuzey, self.p, self.$g, self.indi)
        v.ver = { tur, no, n, t in
            if tur == 0 { indi() }
            if tur != 1 { Cekirdek.iz("dokun\(tur)") }
            let w = b.wrappedValue.sinirli(p), s = w.ekranda(p, n)
            return cemo_dokun(yuzey, tur, no, Float(n.x), Float(n.y), Float(s.x), Float(s.y), Float(p.gw * w.buyut), Float(p.gh * w.buyut), w.buyut > 1, t)
        }
        // Parmak ekrandayken kural degisirse o dokunus birakilir.
        if v.yuzey != yuzey { v.iptal(); v.yuzey = yuzey }
        v.uygula = { oran, dx, dy, n in b.wrappedValue = b.wrappedValue.kaydir(p, oran: oran, dx: dx, dy: dy, n: n) }
    }
    static func dismantleUIView(_ v: ElGorunumu, coordinator: ()) { v.iptal() }
}

// MARK: klavye

/// Telefonun klavyesini acan gorunmez alan: yazilan hicbir sey telefonda birikmez, dogrudan bilgisayara gider.
final class TusAlani: UIView, UIKeyInput {
    /// Klavye pencereyi alttan ne kadar ortuyor. SwiftUI yatayda klavyenin yerini bildirmiyor, bu yuzden ayrica olculur.
    var ortulen: (CGFloat) -> Void = { _ in }
    override init(frame: CGRect) {
        super.init(frame: frame)
        for n in [UIResponder.keyboardDidShowNotification, UIResponder.keyboardDidChangeFrameNotification, UIResponder.keyboardWillHideNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(klavyeOynadi), name: n, object: nil)
        }
    }
    required init?(coder: NSCoder) { fatalError("kullanilmaz") }
    @objc private func klavyeOynadi(_ n: Notification) {
        if n.name == UIResponder.keyboardWillHideNotification { return ortulen(0) }
        guard let w = window, let f = (n.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue)?.cgRectValue else { return }
        // Yalnizca pencerenin altina yaslanan klavye sayilir; yuzen klavyenin altinda yer vardir.
        let y = w.convert(f, from: w.screen.coordinateSpace), o = w.bounds.intersection(y)
        ortulen(o.isNull || y.maxY < w.bounds.maxY - 1 ? 0 : o.height)
        #if DEBUG
        NSLog("CEMO klavye %@ %@ pencere %@", n.name.rawValue, NSCoder.string(for: f), NSCoder.string(for: w.bounds))
        #endif
    }
    var kapandi: () -> Void = {}
    var hasText: Bool { true }
    // Oneri ve duzeltme kapali: yazdiklarin telefonun klavyesinde iz birakmasin.
    var autocorrectionType: UITextAutocorrectionType = .no
    var autocapitalizationType: UITextAutocapitalizationType = .none
    var spellCheckingType: UITextSpellCheckingType = .no
    var smartQuotesType: UITextSmartQuotesType = .no
    var smartDashesType: UITextSmartDashesType = .no
    var smartInsertDeleteType: UITextSmartInsertDeleteType = .no

    override var canBecomeFirstResponder: Bool { true }
    func insertText(_ s: String) {
        switch s {
        case "\n": Cekirdek.hemen(.tus, Tus.enter)
        case "\t": Cekirdek.hemen(.tus, Tus.tab)
        default: Cekirdek.metin(s)
        }
    }
    func deleteBackward() { Cekirdek.hemen(.tus, Tus.geri) }

    @discardableResult override func resignFirstResponder() -> Bool {
        let o = super.resignFirstResponder()
        if o { kapandi() }
        return o
    }

    /// Telefona bagli gercek klavye: oklar, Esc, F tuslari ve Ctrl + harf.
    override func pressesBegan(_ l: Set<UIPress>, with e: UIPressesEvent?) {
        let kalan = l.filter { p in p.key.map { !isle($0) } ?? true }
        if !kalan.isEmpty { super.pressesBegan(kalan, with: e) }
    }
    private func isle(_ k: UIKey) -> Bool {
        let t: [UIKeyboardHIDUsage: Int] = [
            .keyboardEscape: Tus.esc, .keyboardTab: Tus.tab, .keyboardDeleteForward: Tus.sil, .keyboardHome: Tus.home, .keyboardEnd: Tus.end, .keyboardPageUp: Tus.pgUp, .keyboardPageDown: Tus.pgDn,
            .keyboardLeftArrow: Tus.sol, .keyboardRightArrow: Tus.sag, .keyboardUpArrow: Tus.yukari, .keyboardDownArrow: Tus.asagi,
        ]
        let f = k.keyCode.rawValue - UIKeyboardHIDUsage.keyboardF1.rawValue
        // Birlikte basilan Ctrl, Shift, Alt tusla beraber gider.
        let b = k.modifierFlags, ctrl = b.contains(.control) || b.contains(.command)
        let ek = (ctrl ? 1 : 0) | (b.contains(.shift) ? 2 : 0) | (b.contains(.alternate) ? 4 : 0)
        var n: Int? = t[k.keyCode] ?? ((0..<12).contains(f) ? Tus.f1 + f : nil)
        // Yalniz basilan Geri ve Enter yazi yolundan gider: orada basili tutunca yinelenir.
        if ek != 0, k.keyCode == .keyboardDeleteOrBackspace { n = Tus.geri }
        if ek != 0, k.keyCode == .keyboardReturnOrEnter || k.keyCode == .keypadEnter { n = Tus.enter }
        if n == nil, ctrl, let h = k.charactersIgnoringModifiers.uppercased().utf8.first, (65...90).contains(h) || (48...57).contains(h) { n = Int(h) }
        guard let n else { return false }
        Cekirdek.hemen(.tus, n | ek << 8)
        return true
    }
}

struct Klavye: UIViewRepresentable {
    var acik: Bool
    var kapandi: () -> Void
    var ortulen: (CGFloat) -> Void
    func makeUIView(context: Context) -> TusAlani { TusAlani() }
    func updateUIView(_ v: TusAlani, context: Context) {
        (v.kapandi, v.ortulen) = (kapandi, ortulen)
        if acik == v.isFirstResponder { return }
        // Gorunum daha pencereye girmemis olabilir.
        DispatchQueue.main.async { if acik { v.becomeFirstResponder() } else { v.resignFirstResponder() } }
    }
    static func dismantleUIView(_ v: TusAlani, coordinator: ()) { v.kapandi = {}; v.ortulen = { _ in }; v.resignFirstResponder() }
}

// MARK: ortak parcalar

/// Ustunde simge, altinda adi olan dugme.
struct Arac<I: View>: View {
    var ad: String
    var secili = false
    var satir = 1
    var bas: () -> Void
    @ViewBuilder var ic: I
    @Environment(\.renk) private var r
    var body: some View {
        Button(action: bas) {
            VStack(spacing: 5) {
                ic.foregroundStyle(secili ? .white : r.yazi).frame(width: 56, height: 44).background(secili ? r.mavi : r.yumusak, in: Capsule())
                Text(ad).font(.footnote).lineLimit(satir).multilineTextAlignment(.center).minimumScaleFactor(0.7).dynamicTypeSize(...DynamicTypeSize.xLarge)
                if satir > 1 { Spacer(minLength: 0) }
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(Basma()).accessibilityAddTraits(secili ? .isSelected : [])
    }
}

/// Parmak kalkana kadar tus bilgisayarda basili durur; yinelemeyi cekirdek yapar.
private struct Basili<I: View>: View {
    var ad: String
    var n: Int
    @ViewBuilder var ic: I
    @State private var indi = false
    @State private var son = Date.distantPast

    private struct Stil: ButtonStyle {
        var degisti: (Bool) -> Void
        func makeBody(configuration c: Configuration) -> some View { c.label.contentShape(Rectangle()).opacity(c.isPressed ? 0.55 : 1).onChange(of: c.isPressed) { degisti($0) } }
    }
    private func bas(_ b: Bool) {
        if b == indi { return }
        (indi, son) = (b, Date())
        Cekirdek.hemen(.tusTut, n | (b ? 256 : 0))
    }
    var body: some View {
        // Kaydirilan alanda cok kisa dokunus basili gorunmeyebilir, VoiceOver da gostermez: ikisinde de tek basis gider.
        Button { if !indi, Date().timeIntervalSince(son) > 0.1 { Cekirdek.hemen(.tus, n) } } label: { ic }
            .buttonStyle(Stil { bas($0) })
            .accessibilityLabel(ad)
            // Basiliyken panel kapanirsa tus karsida kalmasin.
            .onDisappear { bas(false) }
    }
}

/// Basili tutunca yineler: kaydirma.
private struct Yinele<I: View>: View {
    var ad: String
    var bas: () -> Void
    @ViewBuilder var ic: I
    @State private var uzun = false
    @State private var is_: Task<Void, Never>?

    private struct Stil: ButtonStyle {
        var degisti: (Bool) -> Void
        func makeBody(configuration c: Configuration) -> some View { c.label.contentShape(Rectangle()).opacity(c.isPressed ? 0.55 : 1).onChange(of: c.isPressed) { degisti($0) } }
    }
    var body: some View {
        Button { if !uzun { bas() } } label: { ic }
            .buttonStyle(Stil { b in
                is_?.cancel()
                guard b else { return }
                uzun = false
                is_ = Task { @MainActor in
                    try? await Task.sleep(nanoseconds: 450_000_000)
                    while !Task.isCancelled { uzun = true; bas(); try? await Task.sleep(nanoseconds: 75_000_000) }
                }
            })
            .accessibilityLabel(ad).onDisappear { is_?.cancel() }
    }
}

/// Basildigi surece farenin dugmesi basili kalir: diger parmakla suruklenebilir.
private struct FareDugmesi: View {
    var ad: String
    var no: Int
    var dolu: Bool
    @Environment(\.renk) private var r
    @GestureState private var basili = false
    @State private var indi = false
    var body: some View {
        Text(ad).font(.headline).lineLimit(1).minimumScaleFactor(0.7).foregroundStyle(basili ? .white : r.yazi).padding(.horizontal, 8).frame(maxWidth: .infinity, minHeight: 56)
            .background(basili ? r.mavi : dolu ? r.yumusak : .clear, in: Capsule()).overlay { if !dolu { Capsule().strokeBorder(r.cizgi) } }.contentShape(Capsule())
            .gesture(DragGesture(minimumDistance: 0).updating($basili) { _, s, _ in s = true })
            .onChange(of: basili) { b in indi = b; Cekirdek.hemen(.dugme, no << 1 | (b ? 1 : 0)) }
            // Basiliyken baska panel acilirsa dugme karsida kalmasin.
            .onDisappear { if indi { indi = false; Cekirdek.hemen(.dugme, no << 1) } }
            .accessibilityAddTraits(.isButton).accessibilityAction { Cekirdek.hemen(.dugme, no << 1 | 1); Cekirdek.hemen(.dugme, no << 1) }
    }
}

private let tutulanlar = ["Ctrl", "Shift", "Alt"]

extension Uyg {
    var kontrolDurumu: String {
        if !d.kontrol { return d.istek == "bekliyor" ? "İzin bekleniyor" : "Yalnızca izliyorsun" }
        return basili.isEmpty ? "Kontrol sende" : "Kontrol sende, \(basili) basılı"
    }
    /// Basili tutulan tuslar: "Ctrl + Alt".
    var basili: String { tutulanlar.enumerated().filter { d.tutulan >> $0.offset & 1 == 1 }.map(\.element).joined(separator: " + ") }
    /// Girdi calismiyorsa nedeni; PC'deki uyarilarla ayni.
    fileprivate var engelYazisi: String {
        switch d.engel {
        case 1: return "Öndeki pencere yönetici olarak açık, buradan kullanılamaz. Bilgisayarda CemoDesk'i yönetici olarak açmak gerekir."
        case 2: return "Bilgisayarda Windows izin penceresi ya da kilit ekranı açık. Oradan onaylanınca devam eder."
        case 3: return "Önde CemoDesk'in kendi penceresi var. Güvenlik için uzaktan basılamaz."
        default: return ""
        }
    }
    /// Baslik, aciklama, yeniden istenebilir mi.
    fileprivate var istekYazisi: (String, String, Bool) {
        if d.istek == "bekliyor" { return ("Kontrol izni istendi", "\(kime) bilgisayarında kabul edince fareyi ve klavyeyi buradan kullanırsın. O zamana kadar izlemeye devam edersin.", false) }
        if d.istek == "ret" { return ("İzin verilmedi", "\(kime) şimdilik kabul etmedi ya da görmedi. İzlemeye devam edebilirsin.", true) }
        if !d.istenir { return ("Kontrol istenemiyor", "Bilgisayardaki CemoDesk eski. Güncellenince buradan kontrol edebilirsin.", false) }
        return ("Kontrol kapandı", "\(kime) kontrol iznini kapattı. İzlemeye devam edebilirsin.", true)
    }
    /// Yazi yazmak icin PC'nin yeni surumu gerekir; eskisinde bosuna klavye acilmaz.
    func klavyeAc(_ k: Kumanda) { if d.yazar { k.alt = .klavye } else { soyle("Yazı yazmak için bilgisayardaki CemoDesk'i güncellemek gerekiyor", 4) } }
    func yapistir(_ k: Kumanda) {
        guard UIPasteboard.general.hasStrings else { return soyle("Telefonda kopyalanmış yazı yok") }
        guard d.pano || d.yazar else { return soyle("Yapıştırmak için bilgisayardaki CemoDesk'i güncellemek gerekiyor", 4) }
        taze = false
        // iPhone burada kendi iznini sorar; verilmezse yazi bos gelir.
        let s = (UIPasteboard.general.string ?? "").replacingOccurrences(of: "\r\n", with: "\n")
        if !s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { k.yazi = s }
    }
    func yapistirNotu(_ s: String) -> String {
        let bas = s.count > 300 ? String(s.prefix(300)) + "…" : s
        var n = "Telefonda kopyaladığın yazı, bilgisayarda açık olan yere gider."
        if d.pano { if s.count > 300 { n += " Toplam \(s.count) karakter." } }
        else if s.count > 4000 { n += " Yalnızca ilk 4000 karakteri yazılır." }
        else if s.trimmingCharacters(in: .newlines).contains("\n") { n += " Satır sonlarında Enter'a basılır." }
        return "\"\(bas)\"\n\n\(n)"
    }
}

/// Goruntunun ustunde: kisa bilgi ya da neden calismadigi. Dokunusu engellemez.
struct Bilgi: View {
    @EnvironmentObject private var u: Uyg
    var body: some View {
        let s = u.bilgi.isEmpty && u.d.kontrol ? u.engelYazisi : u.bilgi
        VStack {
            if !s.isEmpty {
                Text(s).font(.footnote.weight(.semibold)).foregroundStyle(.white).multilineTextAlignment(.center).padding(.horizontal, 14).padding(.vertical, 8)
                    .background(Color(hex: 0x080B12).opacity(0.88), in: RoundedRectangle(cornerRadius: 18, style: .continuous)).frame(maxWidth: 420).padding(10)
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity).allowsHitTesting(false)
    }
}

private struct Kisayollar: View {
    var k: Kumanda
    private let l: [(String, String)] = [("Kopyala", "doc.on.doc"), ("PC'dekini yapıştır", "doc.on.clipboard"), ("Kes", "scissors"), ("Geri al", "arrow.uturn.backward"), ("Yinele", "arrow.uturn.forward")]
    var body: some View {
        // Once telefondaki: telefonda kopyalayip "Yapistir" diyen bunu bekler.
        Button { Uyg.bu.yapistir(k) } label: { Label("Telefondan yapıştır", systemImage: "iphone") }
        Divider()
        ForEach(Array(l.enumerated()), id: \.offset) { i, s in
            Button { Cekirdek.hemen(.kisayol, 3 + i); Uyg.bu.soyle(s.0) } label: { Label("\(s.0) (Ctrl \(["C", "V", "X", "Z", "Y"][i]))", systemImage: s.1) }
        }
    }
}

// MARK: tuslar

/// Basili tutulan tuslar mavi durur, sonraki tusla birakilir.
private struct TutTusu: View {
    var i: Int
    var k: Kumanda
    var genis = false
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        let on = u.d.tutulan >> i & 1 == 1
        let b = Button { Cekirdek.hemen(.tut, i) } label: {
            Text(tutulanlar[i]).font(.subheadline.weight(.semibold)).lineLimit(1).foregroundStyle(on ? .white : r.yazi).padding(.horizontal, genis ? 2 : 14).frame(maxWidth: genis ? .infinity : nil, minHeight: 44)
                .background(on ? r.mavi : r.yumusak, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(Basma()).accessibilityAddTraits(on ? .isSelected : [])
        if i == 0 { b.contextMenu { Kisayollar(k: k) } } else { b }
    }
}

private struct DuzTus: View {
    var ad: String
    var n: Int
    var simge: String?
    var genis = false
    var cerceve = false
    @Environment(\.renk) private var r
    var body: some View {
        let s = RoundedRectangle(cornerRadius: 14, style: .continuous)
        Basili(ad: ad, n: n) {
            Group { if let simge { Image(systemName: simge) } else { Text(ad).lineLimit(1).minimumScaleFactor(0.6) } }
                .font(.subheadline.weight(.semibold)).foregroundStyle(r.yazi).padding(.horizontal, genis ? 3 : 10).frame(minWidth: 44, maxWidth: genis ? .infinity : nil, minHeight: 44)
                .background(cerceve ? .clear : r.yumusak, in: s).overlay { if cerceve { s.strokeBorder(r.cizgi) } }
        }
    }
}

private struct TusAdi: Identifiable { var ad: String; var n: Int; var simge: String?; var id: Int { n } }
private let oklar = [TusAdi(ad: "Sol ok", n: Tus.sol, simge: "arrow.left"), TusAdi(ad: "Aşağı ok", n: Tus.asagi, simge: "arrow.down"), TusAdi(ad: "Yukarı ok", n: Tus.yukari, simge: "arrow.up"), TusAdi(ad: "Sağ ok", n: Tus.sag, simge: "arrow.right")]
private let genel = [TusAdi(ad: "Esc", n: Tus.esc), TusAdi(ad: "Tab", n: Tus.tab), TusAdi(ad: "Enter", n: Tus.enter), TusAdi(ad: "Geri sil", n: Tus.geri), TusAdi(ad: "Delete", n: Tus.sil), TusAdi(ad: "Insert", n: Tus.insert), TusAdi(ad: "CapsLock", n: Tus.caps), TusAdi(ad: "PrtSc", n: Tus.prtSc)]
private let gezinme = [TusAdi(ad: "Home", n: Tus.home), TusAdi(ad: "PgUp", n: Tus.pgUp), TusAdi(ad: "End", n: Tus.end), TusAdi(ad: "PgDn", n: Tus.pgDn)]
private let fler = (0..<12).map { TusAdi(ad: "F\($0 + 1)", n: Tus.f1 + $0) }

/// Klavyenin ustundeki tuslar. `uzun`: yatayda panel yerine hepsi buradadir.
struct Serit: View {
    @ObservedObject var k: Kumanda
    var uzun = false
    static let boy: CGFloat = 56
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        HStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    if u.taze {
                        Button { u.yapistir(k) } label: {
                            Label("Telefondan yapıştır", systemImage: "iphone").font(.subheadline.weight(.semibold)).lineLimit(1).foregroundStyle(.white).padding(.horizontal, 14).frame(minHeight: 44)
                                .background(r.mavi, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                        }
                        .buttonStyle(Basma())
                    }
                    Menu { Kisayollar(k: k) } label: {
                        Image(systemName: "bolt").font(.subheadline.weight(.semibold)).foregroundStyle(r.simge).frame(width: 44, height: 44).background(r.yumusak, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    }
                    .accessibilityLabel("Kısayollar")
                    ForEach(0..<3, id: \.self) { TutTusu(i: $0, k: k) }
                    DuzTus(ad: "Win", n: Tus.win)
                    ForEach(genel.prefix(2)) { DuzTus(ad: $0.ad, n: $0.n) }
                    ForEach(oklar) { DuzTus(ad: $0.ad, n: $0.n, simge: $0.simge) }
                    DuzTus(ad: "Delete", n: Tus.sil)
                    if uzun {
                        ForEach(genel.filter { ![Tus.esc, Tus.tab, Tus.sil].contains($0.n) } + gezinme) { DuzTus(ad: $0.ad, n: $0.n) }
                        ForEach(fler) { DuzTus(ad: $0.ad, n: $0.n, cerceve: true) }
                    }
                }
                .padding(.horizontal, 8)
            }
            if !uzun { Yuvarlak(ad: "Özel tuşlar", zemin: .clear, boy: 44, bas: { k.alt = .tuslar }) { Image(systemName: "square.grid.2x2").foregroundColor(r.yazi) } }
            Yuvarlak(ad: "Kapat", zemin: .clear, boy: 44, bas: { k.alt = .yok }) { Image(systemName: "chevron.down").foregroundColor(r.yazi) }
        }
        .frame(height: Self.boy).background(r.kart)
    }
}

private struct Tuslar: View {
    @ObservedObject var k: Kumanda
    var alt: CGFloat
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r

    private func sira(_ l: [TusAdi], cerceve: Bool = false) -> some View {
        HStack(spacing: 8) { ForEach(l) { DuzTus(ad: $0.ad, n: $0.n, simge: $0.simge, genis: true, cerceve: cerceve) } }
    }
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 0) {
                    Text("Özel tuşlar").font(.headline)
                    Spacer()
                    Yuvarlak(ad: "Klavyeye geç", zemin: .clear, boy: 46, bas: { u.klavyeAc(k) }) { Image(systemName: "keyboard").foregroundColor(r.yazi) }
                    Yuvarlak(ad: "Tuşları kapat", zemin: .clear, boy: 46, bas: { k.alt = .yok }) { Image(systemName: "chevron.down").foregroundColor(r.yazi) }
                }
                HStack(spacing: 8) { ForEach(0..<3, id: \.self) { TutTusu(i: $0, k: k, genis: true) }; DuzTus(ad: "Win", n: Tus.win, genis: true) }
                Text("Ctrl, Shift ve Alt sonraki tuşa kadar basılı kalır. Yeniden dokunursan bırakılır.").font(.footnote).foregroundStyle(r.soluk).fixedSize(horizontal: false, vertical: true)
                sira(Array(genel.prefix(4)))
                sira(Array(genel.suffix(4)))
                HStack(alignment: .top, spacing: 20) {
                    VStack(spacing: 8) { sira(Array(gezinme.prefix(2))); sira(Array(gezinme.suffix(2))) }
                    VStack(spacing: 8) {
                        HStack(spacing: 8) { Color.clear.frame(height: 44); DuzTus(ad: oklar[2].ad, n: oklar[2].n, simge: oklar[2].simge, genis: true); Color.clear.frame(height: 44) }
                        sira([oklar[0], oklar[1], oklar[3]])
                    }
                }
                sira(Array(fler.prefix(6)), cerceve: true)
                sira(Array(fler.suffix(6)), cerceve: true)
            }
            .padding(.horizontal, 16).padding(.top, 8).padding(.bottom, max(alt, 16))
        }
        .background(r.kart)
    }
}

// MARK: dikey

private struct FareYuzeyi: View {
    var p: Pencere
    @Binding var g: Gorus
    @Environment(\.renk) private var r
    var body: some View {
        let s = RoundedRectangle(cornerRadius: 26, style: .continuous)
        GeometryReader { q in
            VStack(spacing: 4) {
                Image(systemName: "cursorarrow").font(.title3).foregroundStyle(r.simge)
                if q.size.height >= 112 {
                    Text("Gezdir: fare oynar")
                    Text("Dokun: tıklar")
                    Text("Çift dokunup gezdir: sürükler")
                    if q.size.height >= 140 { Text("İki parmak: kaydırır") }
                }
            }
            .font(.subheadline).foregroundStyle(r.soluk).lineLimit(1).minimumScaleFactor(0.7).frame(maxWidth: .infinity, maxHeight: .infinity).accessibilityHidden(true)
        }
        .background(r.kart, in: s).overlay { s.strokeBorder(r.cizgi) }
        .overlay { ElYuzeyi(yuzey: true, p: p, g: $g).accessibilityLabel("Fare yüzeyi") }
    }
}

/// Ilk kullanimda goruntunun altindaki bos yerde durur, dokunusu engellemez; ilk dokunustan biraz sonra gider.
struct Hareketler: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    private let l: [(String, String, String)] = [
        ("Gezdir", "Fare oynar", "cursorarrow"), ("Dokun", "Tıklar", "hand.tap"), ("Basılı tut", "Sağ tıklar", "contextualmenu.and.cursorarrow"),
        ("Çift dokunup gezdir", "Sürükler", "hand.draw"), ("İki parmakla gezdir", "Sayfa kayar", "arrow.up.arrow.down"), ("İki parmağı aç", "Yakınlaşır", "arrow.up.left.and.arrow.down.right"),
    ]
    var body: some View {
        VStack(spacing: 5) {
            ForEach(Array(l.dropFirst(u.yuzey == 1 ? 0 : 1).enumerated()), id: \.offset) { _, h in
                HStack(spacing: 10) {
                    Image(systemName: h.2).foregroundStyle(r.simge).frame(width: 22)
                    Text(h.0).fontWeight(.semibold).foregroundStyle(r.yazi)
                    Spacer(minLength: 4)
                    Text(h.1).foregroundStyle(r.soluk)
                }
            }
        }
        .font(.subheadline).lineLimit(1).minimumScaleFactor(0.8).dynamicTypeSize(...DynamicTypeSize.large).frame(width: 300).accessibilityElement(children: .combine)
    }
}

/// Fareyi nasil kullanmak istedigi; hem Ayarlar'da hem baglantida Eylemler'de.
struct FareAyari: View {
    var kisa = false
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        Secim(l: [("Gezdirerek", 1), ("Dokunarak", 0)], deger: $u.yuzey)
        if !kisa {
            Text(u.yuzey == 1 ? "Ekranın tamamı fare yüzeyi olur. Parmağını nerede gezdirirsen gezdir, fare oynar." : "Bilgisayarın ekranında dokunduğun yere tıklar.")
                .font(.subheadline).foregroundStyle(r.soluk).fixedSize(horizontal: false, vertical: true)
        }
        Toggle(isOn: $u.kutu) { VStack(alignment: .leading) { Text("Fare kutusu ve tık düğmeleri"); Text("Telefon dikken görüntünün altında durur").font(.footnote).foregroundStyle(r.soluk) } }.tint(r.mavi)
    }
}

/// Dikeyde goruntunun altindaki her sey. Fare kutusu kapaliyken yalnizca menu: kalan yerin tamami goruntunun ve fare yuzeyinindir.
/// `alt`: klavyenin ya da ana ekran cizgisinin boyu.
struct KontrolAlti: View {
    @ObservedObject var k: Kumanda
    var p: Pencere
    @Binding var g: Gorus
    var alt: CGFloat
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    /// Alttaki menunun boyu, ustundeki bosluklariyla.
    static let cubuk: CGFloat = 100

    var body: some View {
        switch k.alt {
        case .klavye: klavye
        case .tuslar: Tuslar(k: k, alt: alt)
        case .yok: ana
        }
    }

    private var klavye: some View {
        VStack(spacing: 0) {
            GeometryReader { q in if u.kutu, q.size.height >= 80 { FareYuzeyi(p: p, g: $g).padding(.horizontal, 16).padding(.vertical, 10) } }
            Serit(k: k)
        }
        .padding(.bottom, alt)
    }

    private var ana: some View {
        VStack(spacing: 12) {
            if u.kutu { yuzey } else { Spacer(minLength: 0) }
            Kart(kose: 28, ic: .init(top: 10, leading: 6, bottom: 10, trailing: 6)) {
                HStack(spacing: 4) {
                    Arac(ad: "Kontrol", secili: true, bas: { u.izlemeyeDon() }) { Image(systemName: "cursorarrow") }
                    Arac(ad: "Klavye", bas: { u.klavyeAc(k) }) { Image(systemName: "keyboard") }
                    Arac(ad: "Tuşlar", bas: { k.alt = .tuslar }) { Image(systemName: "square.grid.2x2") }
                    Arac(ad: "Eylemler", bas: { k.eylem = true }) { Image(systemName: "bolt") }
                }
            }
        }
        .padding(.horizontal, 16).padding(.top, u.kutu ? 14 : 0).padding(.bottom, max(alt, 12))
    }

    private var yuzey: some View {
        VStack(spacing: 12) {
            HStack(spacing: 10) {
                FareYuzeyi(p: p, g: $g)
                VStack(spacing: 0) {
                    ForEach([("Yukarı kaydır", "chevron.up", 120), ("Aşağı kaydır", "chevron.down", -120)], id: \.0) { ad, s, v in
                        Yinele(ad: ad, bas: { Cekirdek.hemen(.teker, v & 0xffff) }) { Image(systemName: s).font(.headline).foregroundStyle(r.yazi).frame(maxWidth: .infinity, maxHeight: .infinity) }
                    }
                }
                .frame(width: 52).background(r.kart, in: Capsule()).overlay { Capsule().strokeBorder(r.cizgi) }
            }
            GeometryReader { q in
                HStack(spacing: 10) {
                    FareDugmesi(ad: "Sol tık", no: 0, dolu: true).frame(width: (q.size.width - 10) * 0.65)
                    FareDugmesi(ad: "Sağ tık", no: 1, dolu: false)
                }
            }
            .frame(height: 56)
        }
    }
}

// MARK: izin

/// Izin beklenirken, verilmeyince ya da geri alininca.
struct Istek: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        let (bas, ne, iste) = u.istekYazisi
        ScrollView {
            VStack(spacing: 14) {
                Image(systemName: "cursorarrow").font(.title).foregroundStyle(r.simge).frame(width: 72, height: 72).background(r.yumusak, in: Circle())
                Text(bas).font(.title2.bold()).multilineTextAlignment(.center)
                Text(ne).font(.subheadline).foregroundStyle(r.soluk).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                if iste { Dugme(ad: "Yeniden iste", boy: 52) { u.kontrolEt() } }
                Dugme(ad: "Yalnızca izle", tur: .yumusak, boy: 52) { u.izlemeyeDon() }
            }
            .padding(.horizontal, 24).padding(.vertical, 28)
        }
    }
}

/// Yatayda ayni bilgi, goruntuyu kapatmadan altta.
struct IstekSeridi: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        let (bas, ne, iste) = u.istekYazisi
        Kart(kose: 26, ic: .init(top: 14, leading: 18, bottom: 14, trailing: 14)) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) { Text(bas).font(.headline).lineLimit(1); Text(ne).font(.footnote).foregroundStyle(r.soluk).lineLimit(3) }
                Spacer(minLength: 8)
                if iste { Dugme(ad: "Yeniden iste", boy: 46, genis: false) { u.kontrolEt() } }
                Dugme(ad: "Yalnızca izle", tur: .yumusak, boy: 46, genis: false) { u.izlemeyeDon() }
            }
        }
        .foregroundStyle(r.yazi).frame(maxWidth: 640)
    }
}

// MARK: yatay

/// Yatayda sagdaki dugmeler; goruntunun yanindaki bos yerde durur.
struct Raf: View {
    @ObservedObject var k: Kumanda
    static let en: CGFloat = 76
    @EnvironmentObject private var u: Uyg
    var body: some View {
        VStack(spacing: 5) {
            oge("Fare", "cursorarrow", u.yuzey == 1) { u.yuzey = 1 - u.yuzey; u.soyle(u.yuzey == 1 ? "Parmağını gezdir, fare oynar" : "Dokunduğun yere tıklar") }
            oge("Klavye", "keyboard") { u.klavyeAc(k) }
            oge("Tuşlar", "square.grid.2x2", k.alt == .tuslar) { k.alt = k.alt == .tuslar ? .yok : .tuslar }
            oge("Eylemler", "bolt") { k.eylem = true }
            oge("Dikey", "arrow.down.right.and.arrow.up.left") { Temsilci.yon(.portrait) }
        }
        .frame(width: Self.en)
    }
    private func oge(_ ad: String, _ s: String, _ on: Bool = false, _ bas: @escaping () -> Void) -> some View {
        Button(action: bas) {
            VStack(spacing: 2) {
                Image(systemName: s).frame(width: 44, height: 44).background(on ? Renk.koyu.mavi : Renk.koyu.yumusak, in: Circle())
                Text(ad).font(.caption2).lineLimit(1)
            }
            .foregroundStyle(.white)
        }
        .buttonStyle(Basma()).accessibilityAddTraits(on ? .isSelected : []).dynamicTypeSize(...DynamicTypeSize.large)
    }
}

// MARK: eylemler

struct Eylemler: View {
    @ObservedObject var k: Kumanda
    /// Sayfa kapandiktan sonra yapilacak is: uyari, kapanan sayfanin ustune acilmaz.
    @Binding var sonra: (() -> Void)?
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r

    private func kisa(_ n: Int, _ s: String) { k.eylem = false; Cekirdek.hemen(.kisayol, n); u.soyle(s) }
    private func ses() {
        if !u.d.ses { k.eylem = false; u.soyle("Bilgisayarın sesi paylaşılmıyor. Orada üstteki Ses'e basılınca gelir.", 4) } else if u.duzey == 0 { u.duzey = 100 } else { u.sesAcik.toggle() }
    }
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("Eylemler").font(.title3.bold())
                Text("Bilgisayarda").font(.subheadline).foregroundStyle(r.soluk)
                HStack(alignment: .top, spacing: 4) {
                    Arac(ad: "Görev Yöneticisi", satir: 2, bas: { kisa(1, "Görev Yöneticisi") }) { Image(systemName: "waveform.path.ecg") }
                    Arac(ad: "Masaüstünü göster", satir: 2, bas: { kisa(2, "Masaüstü") }) { Image(systemName: "desktopcomputer") }
                    Arac(ad: "Pencere değiştir", satir: 2, bas: { kisa(0, "Alt + Tab") }) { Image(systemName: "rectangle.on.rectangle") }
                    Arac(ad: "Ekran klavyesi", satir: 2, bas: { kisa(8, "Ekran klavyesi: tekrar basınca kapanır") }) { Image(systemName: "keyboard") }
                }
                if u.d.ekranlar > 1 {
                    let n = min(u.d.ekranlar, 8)
                    Secim(l: (0..<n).map { (n < 4 ? "Monitör \($0 + 1)" : "\($0 + 1)", $0) }, deger: Binding(get: { u.d.ekran }, set: { Cekirdek.emir(.ekran, $0) }))
                }
                Text("Telefonla bilgisayar arasında").font(.subheadline).foregroundStyle(r.soluk)
                HStack(alignment: .top, spacing: 4) {
                    Arac(ad: "Telefondan yapıştır", satir: 2, bas: { sonra = { u.yapistir(k) }; k.eylem = false }) { Image(systemName: "doc.on.clipboard") }
                    Arac(ad: "Telefona kopyala", satir: 2, bas: { k.eylem = false; u.telefonaKopyala() }) { Image(systemName: "doc.on.doc") }
                    Arac(ad: !u.d.ses ? "Ses yok" : u.sesVar ? "Ses açık" : "Ses kapalı", secili: u.sesVar, satir: 2, bas: ses) { Image(systemName: u.sesVar ? "speaker.wave.2" : "speaker.slash") }
                    Arac(ad: "Sohbet", satir: 2, bas: { k.eylem = false; u.izlemeyeDon() }) { Image(systemName: "bubble.left") }
                }
                HStack {
                    Text("Fare").font(.subheadline).foregroundStyle(r.soluk)
                    Spacer()
                    if !u.kutu { Button("Hareketleri göster") { k.eylem = false; k.alt = .yok; u.rehber = true; u.goster += 1 }.font(.subheadline.weight(.semibold)).foregroundStyle(r.simge).frame(minHeight: 36) }
                }
                FareAyari(kisa: true)
                Dugme(ad: "Kontrolü bırak, izlemeye dön", tur: .yumusak, boy: 52) { k.eylem = false; u.izlemeyeDon() }
            }
            .padding(.horizontal, 20).padding(.top, 24).padding(.bottom, 16)
        }
        .foregroundStyle(r.yazi).background(r.kart)
    }
}
