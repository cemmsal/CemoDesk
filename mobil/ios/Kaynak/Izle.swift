import SwiftUI

/// Goruntu tek bir yuzeydedir; telefon donse de menuler gizlense de yalnizca yeri degisir.
struct Izle: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var menu = ProcessInfo.processInfo.environment["CEMO_GIZLI"] == nil
    @State private var panel = false
    @State private var soru = false
    @State private var sohbet = true
    /// Yazilip henuz gonderilmemis mesaj: telefon cevrilince kaybolmasin.
    @State private var taslak = ""
    @State private var dokunma = 0
    @State private var oran: CGFloat = 16 / 9
    @State private var buyut: CGFloat = 1
    @State private var ilkBuyut: CGFloat = 1
    @State private var kay = CGSize.zero
    @State private var ilkKay = CGSize.zero
    private let bas: CGFloat = 66

    private struct Bekleme: Equatable { var menu, yatay, panel, soru: Bool; var dokunma: Int }

    var body: some View {
        GeometryReader { g in
            let k = g.safeAreaInsets
            let en = g.size.width + k.leading + k.trailing, boy = g.size.height + k.top + k.bottom
            let yatay = en > boy
            let gw = en / boy > oran ? boy * oran : en, gh = gw / oran
            let altta = !yatay && menu
            let gy = altta ? k.top + bas : (boy - gh) / 2
            ZStack(alignment: .topLeading) {
                Color.black
                r.zemin.opacity(altta ? 1 : 0)
                Goruntu(imlec: !u.d.oda) { oran = $0.width / $0.height }
                    .frame(width: gw * buyut, height: gh * buyut)
                    .position(x: en / 2 + kay.width, y: gy + gh / 2 + kay.height)
                dokunmaAlani(altta, gw, gh)
                perde.frame(width: en, height: altta ? gh : boy).offset(y: altta ? gy : 0).allowsHitTesting(false)
                if yatay { yatayMenu(en, boy, k) } else { dikeyMenu(en, boy, k, gh) }
            }
            .frame(width: en, height: boy).clipped().ignoresSafeArea()
            .animation(.easeOut(duration: 0.25), value: menu)
            .onChange(of: altta) { a in if a { sifirla() } }
            .task(id: Bekleme(menu: menu, yatay: yatay, panel: panel, soru: soru, dokunma: dokunma)) {
                // Yatayda menuler dokunulmazsa 4 saniyede kendiliginden gizlenir.
                guard menu, yatay, !panel, !soru, !u.deneme else { return }
                try? await Task.sleep(nanoseconds: 4_000_000_000)
                if !Task.isCancelled { menu = false }
            }
            .statusBarHidden(yatay || !menu).persistentSystemOverlays(yatay || !menu ? .hidden : .automatic)
        }
        .onAppear {
            #if DEBUG
            if ProcessInfo.processInfo.environment["CEMO_YATAY"] != nil { Temsilci.yon(.landscape) }
            if ProcessInfo.processInfo.environment["CEMO_PANEL"] != nil { panel = true }
            #endif
        }
        .sheet(isPresented: $panel) { Kalite().environment(\.renk, r).presentationDetents([.height(u.d.oda ? 220 : 440)]).presentationDragIndicator(.visible) }
        .alert("İzlemeyi bitir?", isPresented: $soru) {
            Button("Devam et", role: .cancel) {}
            Button("Bitir", role: .destructive) { u.bitir() }
        }
    }

    private func sifirla() { buyut = 1; ilkBuyut = 1; kay = .zero; ilkKay = .zero }

    private func dokunmaAlani(_ altta: Bool, _ gw: CGFloat, _ gh: CGFloat) -> some View {
        func sinirla(_ s: CGSize) -> CGSize {
            let (mx, my) = (gw * (buyut - 1) / 2, gh * (buyut - 1) / 2)
            return CGSize(width: min(max(s.width, -mx), mx), height: min(max(s.height, -my), my))
        }
        return Color.clear.contentShape(Rectangle())
            .onTapGesture(count: 2) { if !altta { let b: CGFloat = buyut > 1 ? 1 : 2; sifirla(); buyut = b; ilkBuyut = b } }
            .onTapGesture { menu.toggle(); dokunma += 1 }
            .simultaneousGesture(MagnificationGesture().onChanged { if !altta { buyut = min(max(ilkBuyut * $0, 1), 5); kay = sinirla(kay) } }.onEnded { _ in ilkBuyut = buyut; ilkKay = kay })
            .simultaneousGesture(DragGesture().onChanged { if !altta { kay = sinirla(CGSize(width: ilkKay.width + $0.translation.width, height: ilkKay.height + $0.translation.height)) } }.onEnded { _ in ilkKay = kay })
            .accessibilityLabel("Menüleri göster ya da gizle").accessibilityAddTraits(.isButton)
    }

    @ViewBuilder private var perde: some View {
        if u.d.asama == "kopuk" || u.d.gizli {
            // Karartilmisken baglanti kopsa da altindaki son goruntu aralanmaz.
            let kara = u.d.gizli, kopuk = u.d.asama == "kopuk"
            ZStack {
                Color(hex: 0x080B12).opacity(kara ? 1 : 0.78)
                VStack(spacing: 3) {
                    Text(kopuk ? "Yeniden bağlanıyor" : "Ekranını kararttı").font(.headline)
                    Text(kara ? "Birazdan döner" : "Bir şey yapman gerekmiyor").font(.subheadline).opacity(0.85)
                }
                .foregroundStyle(.white)
            }
        }
    }

    private func hap<I: View>(@ViewBuilder _ i: () -> I) -> some View {
        i().padding(6).background(Renk.koyu.kart, in: Capsule()).overlay { Capsule().strokeBorder(Renk.koyu.cizgi) }
    }

    private func monitor() { dokunma += 1; Cekirdek.emir(.ekran, (u.d.ekran + 1) % max(u.d.ekranlar, 1)) }

    private func yatayMenu(_ en: CGFloat, _ boy: CGFloat, _ k: EdgeInsets) -> some View {
        VStack {
            hap {
                HStack(spacing: 22) {
                    VStack(alignment: .leading, spacing: 1) { Text(u.kime).font(.callout.weight(.semibold)).foregroundStyle(.white).lineLimit(1); Baglanti(renk: Renk.koyu.soluk) }.frame(maxWidth: 220, alignment: .leading).fixedSize()
                    Dugme(ad: "Bitir", tur: .kirmizi, boy: 48, genis: false) { soru = true }
                }
                .padding(.leading, 14)
            }
            .padding(.top, max(k.top, 14)).offset(y: menu ? 0 : -140)
            Spacer()
            VStack(spacing: 10) {
                if sohbet, let s = u.d.sohbet.last {
                    Text(s.ben || s.kim.isEmpty ? s.yazi : "\(s.kim.components(separatedBy: " (")[0]): \(s.yazi)").font(.subheadline).foregroundStyle(.white).lineLimit(2)
                        .padding(.horizontal, 14).padding(.vertical, 8).background(Renk.koyu.zemin.opacity(0.86), in: Capsule()).frame(maxWidth: 420)
                }
                hap {
                    HStack(spacing: 8) {
                        if u.d.ekranlar > 1 { Yuvarlak(ad: "Monitör değiştir", zemin: Renk.koyu.yumusak, bas: monitor) { Text("\(u.d.ekran + 1)").font(.headline) } }
                        Yuvarlak(ad: "Sohbet", zemin: sohbet ? Renk.koyu.mavi : Renk.koyu.yumusak, bas: { dokunma += 1; sohbet.toggle() }) { Image(systemName: "bubble.left") }
                        Yuvarlak(ad: u.sesAcik ? "Sesi kapat" : "Sesi aç", zemin: Renk.koyu.yumusak, bas: { dokunma += 1; u.sesAcik.toggle() }) { Image(systemName: u.sesVar ? "speaker.wave.2" : "speaker.slash") }
                        Yuvarlak(ad: "Görüntü ve ses", zemin: Renk.koyu.yumusak, bas: { panel = true }) { Image(systemName: "chart.bar") }
                        Yuvarlak(ad: "Dikey görünüme dön", zemin: Renk.koyu.yumusak, bas: { Temsilci.yon(.portrait) }) { Image(systemName: "arrow.down.right.and.arrow.up.left") }
                    }
                }
            }
            .padding(.bottom, max(k.bottom, 16)).offset(y: menu ? 0 : 200)
        }
        .frame(width: en, height: boy)
    }

    private func dikeyMenu(_ en: CGFloat, _ boy: CGFloat, _ k: EdgeInsets, _ gh: CGFloat) -> some View {
        ZStack(alignment: .top) {
            HStack(spacing: 12) {
                Harf(ad: u.kime.isEmpty ? "?" : u.kime, boy: 40)
                VStack(alignment: .leading, spacing: 1) { Text(u.kime).font(.headline).lineLimit(1); Baglanti(renk: r.soluk) }
                Spacer(minLength: 0)
                Dugme(ad: "Bitir", tur: .kirmizi, boy: 46, genis: false) { u.bitir() }
            }
            .padding(.horizontal, 16).frame(height: bas).padding(.top, k.top).offset(y: menu ? 0 : -(k.top + 110))
            VStack(spacing: 12) {
                SohbetAlani(y: $taslak)
                Kart(kose: 28, ic: .init(top: 10, leading: 6, bottom: 10, trailing: 6)) {
                    HStack(spacing: 4) {
                        if u.d.ekranlar > 1 { arac("Monitör", monitor) { Text("\(u.d.ekran + 1)").font(.headline) } }
                        arac(u.sesAcik ? "Ses" : "Ses kapalı", { u.sesAcik.toggle() }) { Image(systemName: u.sesVar ? "speaker.wave.2" : "speaker.slash") }
                        arac("Ayar", { panel = true }) { Image(systemName: "chart.bar") }
                        arac("Tam ekran", { Temsilci.yon(.landscape) }) { Image(systemName: "arrow.up.left.and.arrow.down.right") }
                    }
                }
            }
            .padding(.horizontal, 16).padding(.top, 12).padding(.bottom, max(k.bottom, 12))
            .frame(width: en, height: max(boy - k.top - bas - gh, 0)).offset(y: menu ? k.top + bas + gh : boy)
        }
        .frame(width: en, height: boy, alignment: .top)
    }

    private func arac<I: View>(_ ad: String, _ bas: @escaping () -> Void, @ViewBuilder _ i: () -> I) -> some View {
        Button(action: bas) {
            VStack(spacing: 5) { i().frame(width: 56, height: 44).background(r.yumusak, in: Capsule()); Text(ad).font(.footnote).lineLimit(1) }.frame(maxWidth: .infinity)
        }
        .buttonStyle(Basma())
    }
}

private struct Baglanti: View {
    var renk: Color
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    private var hal: (Color, String) {
        if u.d.asama == "kopuk" { return (r.uyari, "Bağlantı koptu") }
        if !u.olcum.dogrudan { return (r.uyari, "Yavaş yol") }
        return (r.iyi, u.d.oda && u.d.kalan_dk > 0 ? "Oda, \(u.d.kalan_dk) dk kaldı" : "Bağlantı iyi")
    }

    var body: some View {
        let (n, s) = hal
        HStack(spacing: 7) { Circle().fill(n).frame(width: 8, height: 8); Text(s).font(.footnote).foregroundStyle(renk).lineLimit(1) }
    }
}

private struct SohbetAlani: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @Binding var y: String
    /// Kopukken yazilan kaybolmasin: kutuda kalir, baglanti donunce gonderilir.
    private var acik: Bool { u.d.asama == "izliyor" }
    private func gonder() { guard acik else { return }; let t = y.trimmingCharacters(in: .whitespacesAndNewlines); if !t.isEmpty { u.yaz(String(t.prefix(300))); y = "" } }
    var body: some View {
        VStack(spacing: 10) {
            Text(u.d.oda ? "Sohbeti odadaki \(u.d.odadakiler.count) kişi görür" : "Sohbeti yalnızca ikiniz görürsünüz").font(.footnote).foregroundStyle(r.soluk).lineLimit(1)
            ScrollViewReader { p in
                GeometryReader { g in
                    ScrollView {
                        VStack(spacing: 8) { ForEach(Array(u.d.sohbet.enumerated()), id: \.offset) { i, s in satir(s).id(i) } }.frame(maxWidth: .infinity, minHeight: g.size.height, alignment: .bottom)
                    }
                    .scrollDismissesKeyboard(.interactively)
                    .onAppear { p.scrollTo(u.d.sohbet.count - 1, anchor: .bottom) }
                    .onChange(of: u.d.sohbet) { l in withAnimation { p.scrollTo(l.count - 1, anchor: .bottom) } }
                }
            }
            HStack(spacing: 8) {
                TextField("Mesaj yaz", text: $y).submitLabel(.send).onSubmit(gonder).frame(minHeight: 28).modifier(Alan())
                Yuvarlak(ad: acik ? "Gönder" : "Bağlantı bekleniyor", zemin: acik ? r.mavi : r.soluk, boy: 48, bas: gonder) { Image(systemName: "paperplane") }
            }
        }
    }
    private func satir(_ s: Satir) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            if u.d.oda, !s.ben, !s.kim.isEmpty { Text(s.kim).font(.caption).foregroundStyle(r.soluk).padding(.leading, 12) }
            Text(s.yazi).font(.subheadline).foregroundStyle(s.ben ? .white : s.kim.isEmpty ? r.soluk : r.yazi).padding(.horizontal, 14).padding(.vertical, 9)
                .background(s.ben ? r.mavi : s.kim.isEmpty ? .clear : r.yumusak, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .frame(maxWidth: 280, alignment: s.ben ? .trailing : .leading).frame(maxWidth: .infinity, alignment: s.ben ? .trailing : s.kim.isEmpty ? .center : .leading)
    }
}

private struct Kalite: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.dismiss) private var kapat
    @Environment(\.renk) private var r
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(u.d.oda ? "Ses" : "Görüntü ve ses").font(.title3.bold())
            HStack(spacing: 14) {
                Image(systemName: u.sesVar ? "speaker.wave.2" : "speaker.slash").frame(width: 28)
                if u.d.ses {
                    Slider(value: Binding(get: { Double(u.sesAcik ? u.duzey : 0) }, set: { u.duzey = Int($0.rounded()) }), in: 0...100).tint(r.mavi).accessibilityLabel("Ses düzeyi")
                } else { Text("\(u.kime.isEmpty ? "Arkadaşın" : u.kime) sesini paylaşmıyor").font(.subheadline).foregroundStyle(r.soluk) }
            }
            .frame(minHeight: 62)
            // Odada kaliteyi oda sahibinin bilgisayari ayarlar.
            if !u.d.oda { ForEach([(4, "Otomatik", "En iyisi, internetine göre kendisi ayarlar"), (2, "Akıcı", "720p, önce kare hızı"), (3, "Tasarruf", "540p, daha az internet harcar")], id: \.0) { v, a, n in
                r.cizgi.frame(height: 1)
                Button { u.kaliteSec(v); kapat() } label: {
                    HStack {
                        VStack(alignment: .leading) { Text(a).fontWeight(.semibold); Text(n).font(.footnote).foregroundStyle(r.soluk) }
                        Spacer()
                        Image(systemName: u.kalite == v ? "largecircle.fill.circle" : "circle").font(.title3).foregroundStyle(u.kalite == v ? r.mavi : r.kapali)
                    }
                    .frame(minHeight: 62)
                }
                .buttonStyle(Basma()).accessibilityAddTraits(u.kalite == v ? .isSelected : [])
            } }
            Text("Şu an \(u.olcum.kare) kare/sn, \(u.olcum.ms) ms gecikme, \(u.olcum.mbit.formatted(.number.precision(.fractionLength(1)).locale(Locale(identifier: "tr")))) Mbit\nAçıldığından beri \(u.olcum.toplamMb) MB")
                .font(.footnote).foregroundStyle(r.soluk).padding(12).frame(maxWidth: .infinity, alignment: .leading).background(r.alan, in: RoundedRectangle(cornerRadius: 16)).padding(.top, 8)
        }
        .foregroundStyle(r.yazi).padding(.horizontal, 20).padding(.top, 24).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top).background(r.kart)
    }
}
