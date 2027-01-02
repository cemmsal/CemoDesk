import SwiftUI

extension Color {
    init(hex: UInt32) { self.init(.sRGB, red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255) }
}

/// Renkler PC programindakilerle ayni (src/look.rs).
struct Renk: Equatable {
    var zemin, kart, alan, cizgi, yazi, soluk, mavi, simge, yumusak, iyi, uyari, kotu, kirmizi, kapali: Color
    static let koyu = Renk(zemin: .init(hex: 0x10141C), kart: .init(hex: 0x1A202C), alan: .init(hex: 0x111620), cizgi: .init(hex: 0x333E52), yazi: .init(hex: 0xF1F5F9), soluk: .init(hex: 0xA7B4C9), mavi: .init(hex: 0x2563EB), simge: .init(hex: 0x93C5FD), yumusak: .init(hex: 0x2A3447), iyi: .init(hex: 0x4ADE9A), uyari: .init(hex: 0xFBBF50), kotu: .init(hex: 0xFF858B), kirmizi: .init(hex: 0xC92D3B), kapali: .init(hex: 0x54627C))
    static let acik = Renk(zemin: .init(hex: 0xF3F6FA), kart: .white, alan: .init(hex: 0xF1F4F9), cizgi: .init(hex: 0xD5DDE8), yazi: .init(hex: 0x172033), soluk: .init(hex: 0x526076), mavi: .init(hex: 0x1D58D1), simge: .init(hex: 0x1D4EB4), yumusak: .init(hex: 0xE9EEF6), iyi: .init(hex: 0x117445), uyari: .init(hex: 0x925305), kotu: .init(hex: 0xB91C29), kirmizi: .init(hex: 0xC22331), kapali: .init(hex: 0x96A3B7))
}

private struct RenkAnahtari: EnvironmentKey { static let defaultValue = Renk.koyu }
extension EnvironmentValues { var renk: Renk { get { self[RenkAnahtari.self] } set { self[RenkAnahtari.self] = newValue } } }

/// Basinca hafifce sonen, kenarina kadar dokunulabilen dugme.
struct Basma: ButtonStyle {
    func makeBody(configuration c: Configuration) -> some View { c.label.contentShape(Rectangle()).opacity(c.isPressed ? 0.7 : 1) }
}

struct Dugme: View {
    enum Tur { case ana, yumusak, bos, cerceve, kirmizi }
    var ad: String
    var tur = Tur.ana
    var simge: String?
    var boy: CGFloat = 56
    var genis = true
    var acik = true
    var bas: () -> Void
    @Environment(\.renk) private var r

    private var renkler: (Color, Color) {
        if !acik { return (r.yumusak, r.soluk) }
        switch tur {
        case .ana: return (r.mavi, .white)
        case .yumusak: return (r.yumusak, r.yazi)
        case .bos: return (.clear, r.simge)
        case .cerceve: return (.clear, r.kotu)
        case .kirmizi: return (r.kirmizi, .white)
        }
    }

    var body: some View {
        let (z, y) = renkler
        Button(action: bas) {
            HStack(spacing: 9) {
                if let simge { Image(systemName: simge) }
                Text(ad).multilineTextAlignment(.center)
            }
            .font(boy > 50 ? .headline : .subheadline.weight(.semibold)).foregroundStyle(y)
            .padding(.horizontal, 20).padding(.vertical, 8).frame(maxWidth: genis ? .infinity : nil, minHeight: boy)
            .background(z, in: Capsule())
            .overlay { if tur == .cerceve { Capsule().strokeBorder(r.kotu) } }
        }
        .buttonStyle(Basma()).disabled(!acik)
    }
}

struct Yuvarlak<I: View>: View {
    var ad: String
    var zemin: Color
    var boy: CGFloat = 50
    var bas: () -> Void
    @ViewBuilder var ic: I
    var body: some View {
        Button(action: bas) { ic.foregroundStyle(.white).frame(width: boy, height: boy).background(zemin, in: Circle()) }
            .buttonStyle(Basma()).accessibilityLabel(ad)
    }
}

struct Kart<I: View>: View {
    var kose: CGFloat = 22
    var ic: EdgeInsets = .init(top: 16, leading: 16, bottom: 16, trailing: 16)
    var ara: CGFloat = 0
    @ViewBuilder var icerik: I
    @Environment(\.renk) private var r
    var body: some View {
        let s = RoundedRectangle(cornerRadius: kose, style: .continuous)
        VStack(alignment: .leading, spacing: ara) { icerik }.padding(ic).frame(maxWidth: .infinity, alignment: .leading)
            .background(r.kart, in: s).overlay { s.strokeBorder(r.cizgi) }
    }
}

private func kisiSayi(_ ad: String) -> Int { ad.utf16.reduce(0) { $0 + Int($1) } }
private func kisiRenk(_ ad: String) -> Color { let l: [UInt32] = [0xB04A26, 0x0F766E, 0xA23FB8, 0x2F6FB0, 0x8A5A00, 0xB03060]; return Color(hex: l[kisiSayi(ad) % l.count]) }
private func basHarf(_ ad: String) -> String { ad.prefix(1).uppercased(with: Locale(identifier: "tr")) }

private struct Tepe: Shape {
    var y: CGFloat
    var x: CGFloat
    func path(in k: CGRect) -> Path {
        func n(_ a: CGFloat, _ b: CGFloat) -> CGPoint { CGPoint(x: k.width * a, y: k.height * b) }
        var p = Path()
        p.move(to: n(0, y + 0.12))
        p.addCurve(to: n(x + 0.15, y), control1: n(x - 0.2, y - 0.1), control2: n(x, y - 0.12))
        p.addCurve(to: n(1, y + 0.02), control1: n(x + 0.3, y + 0.12), control2: n(0.9, y - 0.06))
        p.addLine(to: n(1, 1)); p.addLine(to: n(0, 1)); p.closeSubpath()
        return p
    }
}

/// Kisinin kapagi: kendi renginde tepeler ve bas harfi. Gercek ekranin resmi bilerek saklanmaz.
struct Kapak: View {
    var ad: String
    var body: some View {
        let t = CGFloat(kisiSayi(ad) % 5) / 10
        ZStack {
            kisiRenk(ad)
            LinearGradient(colors: [.white.opacity(0.22), .clear], startPoint: .top, endPoint: .bottom)
            GeometryReader { g in Circle().fill(.white.opacity(0.16)).frame(width: g.size.width * 0.26).position(x: g.size.width * (0.2 + t * 0.3), y: g.size.height * 0.24) }
            Tepe(y: 0.66, x: 0.3 + t).fill(.black.opacity(0.12))
            Tepe(y: 0.82, x: 0.6 - t).fill(.black.opacity(0.16))
            Text(basHarf(ad)).font(.system(size: 34, weight: .bold)).foregroundStyle(.white)
        }
        .accessibilityHidden(true)
    }
}

struct Harf: View {
    var ad: String
    var boy: CGFloat
    var body: some View {
        Text(basHarf(ad)).font(.system(size: boy * 0.44, weight: .semibold)).foregroundStyle(.white)
            .frame(width: boy, height: boy).background(kisiRenk(ad), in: Circle()).accessibilityHidden(true)
    }
}

struct Alan: ViewModifier {
    var yuvarlak = true
    @Environment(\.renk) private var r
    func body(content: Content) -> some View {
        let s = RoundedRectangle(cornerRadius: yuvarlak ? 26 : 18, style: .continuous)
        content.foregroundStyle(r.yazi).tint(r.mavi).padding(.horizontal, 18).padding(.vertical, 10).background(r.alan, in: s).overlay { s.strokeBorder(r.cizgi) }
    }
}

struct Secim: View {
    var l: [(String, Int)]
    var simge: [String] = []
    @Binding var deger: Int
    @Environment(\.renk) private var r
    var body: some View {
        HStack(spacing: 4) {
            ForEach(Array(l.enumerated()), id: \.element.1) { i, s in
                let (ad, v) = s
                Button { deger = v } label: {
                    HStack(spacing: 7) { if i < simge.count { Image(systemName: simge[i]).accessibilityHidden(true) }; Text(ad) }.font(.subheadline.weight(.semibold)).lineLimit(1).minimumScaleFactor(0.8).foregroundStyle(v == deger ? .white : r.soluk)
                        .frame(maxWidth: .infinity, minHeight: 44).background(v == deger ? r.mavi : .clear, in: Capsule())
                }
                .buttonStyle(Basma()).accessibilityAddTraits(v == deger ? .isSelected : [])
            }
        }
        .padding(4).background(r.alan, in: Capsule())
    }
}
