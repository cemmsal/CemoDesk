import SwiftUI

/// Goruntu tek bir yuzeydedir; telefon donse de menuler gizlense de yalnizca yeri degisir.
struct Izle: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var tema
    @State private var menu = ProcessInfo.processInfo.environment["CEMO_GIZLI"] == nil
    @State private var panel = false
    @State private var soru = false
    @State private var sohbet = true
    /// Yazilip henuz gonderilmemis mesaj: telefon cevrilince kaybolmasin.
    @State private var taslak = ""
    @State private var dokunma = 0
    @State private var oran: CGFloat = 16 / 9
    @State private var gorus = Gorus()
    @State private var ilk = Gorus()
    @StateObject private var ku = Kumanda()
    @State private var sonra: (() -> Void)?
    /// Hareketleri anlatan yazi: okunsun diye ilk dokunustan sonra biraz daha durur.
    @State private var dokunuldu = false
    @State private var klavyeBoyu: CGFloat = 0
    private var bas: CGFloat { dolu ? 56 : 66 }
    private var r: Renk { dolu ? .koyu : tema }

    private struct Bekleme: Equatable { var menu, yatay, panel, soru, kontrol: Bool; var dokunma: Int }

    /// Kontrol ekrani ayni goruntu yuzeyini kullanir: gecerken goruntu kesilmez.
    private var kontrol: Bool { u.kontrolde && !u.d.oda }
    private var sende: Bool { kontrol && u.d.kontrol }
    private var klavye: Bool { sende && ku.alt == .klavye }
    /// Kontrolde ekranin tamami fare yuzeyidir: goruntunun cevresi, acik gorunumde de koyudur.
    private var dolu: Bool { sende && !u.kutu }

    private struct Yer { var yatay = false, altta = false; var x: CGFloat = 0, y: CGFloat = 0; var p = Pencere() }

    private func yer(_ en: CGFloat, _ boy: CGFloat, _ k: EdgeInsets) -> Yer {
        var s = Yer(yatay: en > boy)
        s.altta = !s.yatay && (menu || kontrol)
        s.y = s.altta ? k.top + bas : 0
        // Yatay kontrolde sagda dugmeler, altta tuslar durur; goruntu kalan yere sigar. Klavyeyle birlikte enine dolar, imleci izler.
        if s.yatay, sende {
            s.x = k.leading
            s.p.en = max(en - k.leading - k.trailing - (klavye ? 0 : Raf.en), 1)
            s.p.boy = klavye ? max(boy - k.bottom - Serit.boy, 60) : ku.alt == .tuslar ? boy - k.bottom - Serit.boy : boy
            s.p.gw = klavye || s.p.en / s.p.boy <= oran ? s.p.en : s.p.boy * oran
            s.p.gh = s.p.gw / oran
        } else if s.altta, dolu, ku.alt != .tuslar {
            // Pencere, ust satirla menu arasindaki butun yerdir; goruntu ortasinda tam durur, buyuyunce doldurur.
            let alt = klavye ? k.bottom + Serit.boy : max(k.bottom, 12) + KontrolAlti.cubuk
            s.p = sigdir(en, max(boy - s.y - alt, 60))
        } else {
            // Dik duran monitorde goruntu, altindaki menulere yer birakir.
            s.p = sigdir(en, s.altta ? min(en / oran, (boy - s.y) / 2) : boy)
        }
        return s
    }

    private func klavyeyle(_ i: EdgeInsets) -> EdgeInsets {
        EdgeInsets(top: i.top, leading: i.leading, bottom: klavye ? max(i.bottom, klavyeBoyu) : i.bottom, trailing: i.trailing)
    }

    /// Goruntu pencereye kirpilmadan sigar.
    private func sigdir(_ en: CGFloat, _ boy: CGFloat) -> Pencere {
        let w = en / boy > oran ? boy * oran : en
        return Pencere(en: en, boy: boy, gw: w, gh: w / oran)
    }
    private static let anlatYeri: CGFloat = 120

    private func goruntu(_ s: Yer) -> some View {
        let g = gorus.sinirli(s.p), yuzey = u.yuzey == 1, bos = (s.p.boy - s.p.gh) / 2
        return ZStack {
            Goruntu(imlec: !u.d.oda, imlecBoyu: sende ? 1.35 : 1, oynadi: { x, y in
                guard sende, klavye || yuzey else { return }
                let y2 = gorus.izle(s.p, x, y)
                if y2 != gorus { gorus = y2 }
            }) { oran = $0.width / $0.height }
                .frame(width: s.p.gw * g.buyut, height: s.p.gh * g.buyut)
                .position(x: s.p.en / 2 + g.x, y: s.p.boy / 2 + g.y)
            if dolu, !s.yatay, u.rehber, ku.alt == .yok, g.buyut == 1, bos >= Self.anlatYeri {
                Hareketler().frame(height: bos).position(x: s.p.en / 2, y: s.p.boy - bos / 2).allowsHitTesting(false).transition(.opacity)
            }
            if sende { ElYuzeyi(yuzey: yuzey, p: s.p, g: $gorus, indi: { if dolu, !dokunuldu { dokunuldu = true } }).accessibilityLabel("Bilgisayarın ekranı") }
            if kontrol { Bilgi() }
        }
        .frame(width: s.p.en, height: s.p.boy).contentShape(Rectangle()).clipped().offset(x: s.x, y: s.y)
    }

    private func imlece(_ p: Pencere) {
        let k = cemo_imlec()
        if k >= 0 { gorus = gorus.izle(p, CGFloat(k >> 16) / 65535, CGFloat(k & 0xffff) / 65535) }
    }

    @ViewBuilder private func yatayKontrol(_ en: CGFloat, _ boy: CGFloat, _ k: EdgeInsets) -> some View {
        ZStack(alignment: .bottom) {
            Color.clear.allowsHitTesting(false)
            if !sende { IstekSeridi().padding(.horizontal, max(k.leading, 16)).padding(.bottom, max(k.bottom, 16)) } else {
                if !klavye { HStack { Spacer(); Raf(k: ku) }.padding(.trailing, k.trailing).frame(height: boy) }
                if ku.alt != .yok { Serit(k: ku, uzun: true).padding(.leading, k.leading).padding(.trailing, k.trailing + (klavye ? 0 : Raf.en)).padding(.bottom, k.bottom) }
            }
        }
        .frame(width: en, height: boy)
    }

    private func katmanlar(_ s: Yer, _ en: CGFloat, _ boy: CGFloat, _ k: EdgeInsets) -> some View {
        ZStack(alignment: .topLeading) {
            Color.black
            r.zemin.opacity(s.altta ? 1 : 0)
            goruntu(s)
            if !kontrol { dokunmaAlani(s.altta, s.p) }
            perde.frame(width: s.p.en, height: s.p.boy).offset(x: s.x, y: s.y).allowsHitTesting(false)
            if !s.yatay { dikeyMenu(en, boy, k, s.p) } else if kontrol { yatayKontrol(en, boy, k) } else { yatayMenu(en, boy, k) }
            Klavye(acik: klavye, kapandi: { if ku.alt == .klavye { ku.alt = .yok } }, ortulen: { if klavyeBoyu != $0 { klavyeBoyu = $0 } }).frame(width: 1, height: 1)
        }
        .frame(width: en, height: boy).clipped()
    }

    private var ekran: some View {
        GeometryReader { g in
            let i = g.safeAreaInsets, k = klavyeyle(i)
            let en = g.size.width + i.leading + i.trailing, boy = g.size.height + i.top + i.bottom
            let s = yer(en, boy, k), yatay = s.yatay, altta = s.altta
            katmanlar(s, en, boy, k).environment(\.renk, r).foregroundStyle(r.yazi).ignoresSafeArea()
            .animation(.easeOut(duration: 0.25), value: menu)
            .onChange(of: altta) { a in if a { sifirla() } }
            .onChange(of: kontrol) { a in if a { menu = true }; sifirla() }
            .onChange(of: sende) { a in if !a { ku.kapat() } }
            .onChange(of: dolu) { _ in sifirla() }
            .onChange(of: yatay) { _ in sifirla() }
            // Pencere kuculunce (klavye) imlec goruntunun disinda kalmasin.
            .onChange(of: s.p) { p in if sende { imlece(p) } }
            .onChange(of: u.goster) { _ in dokunuldu = false; sifirla() }
            // Hareketleri anlatan yaziya yer yoksa kisaca ustte soylenir.
            .onChange(of: yersiz(s) ? u.goster : -1) { a in if a >= 0 { anlat() } }
            .task(id: dokunuldu) {
                guard dokunuldu, u.rehber else { return }
                try? await Task.sleep(nanoseconds: 6_000_000_000)
                if !Task.isCancelled { withAnimation { u.rehber = false } }
            }
            .task(id: Bekleme(menu: menu, yatay: yatay, panel: panel, soru: soru, kontrol: kontrol, dokunma: dokunma)) {
                // Yatayda menuler dokunulmazsa 4 saniyede kendiliginden gizlenir.
                guard menu, yatay, !panel, !soru, !kontrol, !u.deneme else { return }
                try? await Task.sleep(nanoseconds: 4_000_000_000)
                if !Task.isCancelled { menu = false }
            }
            .statusBarHidden(yatay || !menu || dolu).persistentSystemOverlays(yatay || !menu || dolu ? .hidden : .automatic).defersSystemGestures(on: sende ? .all : [])
        }
    }

    var body: some View {
        ekran.onAppear {
            #if DEBUG
            if ProcessInfo.processInfo.environment["CEMO_YATAY"] != nil { Temsilci.yon(.landscape) }
            if ProcessInfo.processInfo.environment["CEMO_PANEL"] != nil { panel = true }
            switch ProcessInfo.processInfo.environment["CEMO_ALT"] {
            case "klavye":
                // Gercekte oldugu gibi: once telefon cevrilir, sonra klavye acilir.
                DispatchQueue.main.asyncAfter(deadline: .now() + (ProcessInfo.processInfo.environment["CEMO_YATAY"] != nil ? 2 : 0)) { ku.alt = .klavye }
            case "tuslar": ku.alt = .tuslar
            case "eylem": ku.eylem = true
            case "yapistir": ku.yazi = "toplantı saat 15.00'te\nsalon 2"
            default: break
            }
            #endif
        }
        .sheet(isPresented: $panel) { Kalite().environment(\.renk, tema).presentationDetents([.height(u.d.oda ? 220 : 440)]).presentationDragIndicator(.visible) }
        .sheet(isPresented: $ku.eylem, onDismiss: { sonra?(); sonra = nil }) { Eylemler(k: ku, sonra: $sonra).environment(\.renk, tema).presentationDetents([.height(610)]).presentationDragIndicator(.visible) }
        .alert("Bilgisayara yazılsın mı?", isPresented: Binding(get: { ku.yazi != nil }, set: { if !$0 { ku.yazi = nil } }), presenting: ku.yazi) { s in
            Button("Vazgeç", role: .cancel) {}
            Button("Yaz") { Cekirdek.yapistir(s) }
        } message: { Text(u.yapistirNotu($0)) }
        .alert(kontrol ? "Bağlantı bitsin mi?" : "İzlemeyi bitir?", isPresented: $soru) {
            Button("Devam et", role: .cancel) {}
            Button("Bitir", role: .destructive) { u.bitir() }
        }
    }

    private func anlat() { u.soyle(u.yuzey == 1 ? "Parmağını gezdir, fare oynar. Dokun, tıklar." : "Dokunduğun yere tıklar.", 4) }
    private func yersiz(_ s: Yer) -> Bool { dolu && u.rehber && ku.alt == .yok && (s.yatay || (s.p.boy - s.p.gh) / 2 < Self.anlatYeri) }

    private func sifirla() { gorus = Gorus(); ilk = gorus }

    private func dokunmaAlani(_ altta: Bool, _ p: Pencere) -> some View {
        Color.clear.contentShape(Rectangle())
            .onTapGesture(count: 2) { if !altta { let b: CGFloat = gorus.buyut > 1 ? 1 : 2; gorus = Gorus(buyut: b); ilk = gorus } }
            .onTapGesture { menu.toggle(); dokunma += 1 }
            .simultaneousGesture(MagnificationGesture().onChanged { if !altta { gorus.buyut = min(max(ilk.buyut * $0, 1), 5); gorus = gorus.sinirli(p) } }.onEnded { _ in ilk = gorus })
            .simultaneousGesture(DragGesture().onChanged { if !altta { gorus = Gorus(buyut: gorus.buyut, x: ilk.x + $0.translation.width, y: ilk.y + $0.translation.height).sinirli(p) } }.onEnded { _ in ilk = gorus })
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

    /// Karsi taraf paylasmiyorsa dugme bir sey degistiremez: nedenini gosteren panel acilir.
    private func ses() {
        dokunma += 1
        if !u.d.ses || u.duzey == 0 { panel = true } else { u.sesAcik.toggle() }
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
                        if !u.d.oda { Yuvarlak(ad: "Bilgisayarı kontrol et", zemin: Renk.koyu.yumusak, bas: { u.kontrolEt() }) { Image(systemName: "cursorarrow") } }
                        if u.d.ekranlar > 1 { Yuvarlak(ad: "Monitör değiştir", zemin: Renk.koyu.yumusak, bas: monitor) { Text("\(u.d.ekran + 1)").font(.headline) } }
                        Yuvarlak(ad: "Sohbet", zemin: sohbet ? Renk.koyu.mavi : Renk.koyu.yumusak, bas: { dokunma += 1; sohbet.toggle() }) { Image(systemName: "bubble.left") }
                        Yuvarlak(ad: !u.d.ses ? "Ses paylaşılmıyor" : u.sesVar ? "Sesi kapat" : "Sesi aç", zemin: Renk.koyu.yumusak, bas: ses) { Image(systemName: u.sesVar ? "speaker.wave.2" : "speaker.slash") }
                        Yuvarlak(ad: "Görüntü ve ses", zemin: Renk.koyu.yumusak, bas: { panel = true }) { Image(systemName: "chart.bar") }
                        Yuvarlak(ad: "Dikey görünüme dön", zemin: Renk.koyu.yumusak, bas: { Temsilci.yon(.portrait) }) { Image(systemName: "arrow.down.right.and.arrow.up.left") }
                    }
                }
            }
            .padding(.bottom, max(k.bottom, 16)).offset(y: menu ? 0 : 200)
        }
        .frame(width: en, height: boy)
    }

    private func dikeyMenu(_ en: CGFloat, _ boy: CGFloat, _ k: EdgeInsets, _ p: Pencere) -> some View {
        let gh = p.boy
        return ZStack(alignment: .top) {
            if dolu { ust(p).frame(height: bas).padding(.top, k.top) } else { HStack(spacing: 12) {
                Harf(ad: u.kime.isEmpty ? "?" : u.kime, boy: 40)
                VStack(alignment: .leading, spacing: 1) { Text(u.kime).font(.headline).lineLimit(1); if kontrol, u.d.asama != "kopuk" { Text(u.kontrolDurumu).font(.footnote).foregroundStyle(sende ? r.iyi : r.soluk).lineLimit(1) } else { Baglanti(renk: r.soluk) } }
                Spacer(minLength: 0)
                if sende { yakin(p, 46) }
                Dugme(ad: "Bitir", tur: .kirmizi, boy: 46, genis: false) { if kontrol { soru = true } else { u.bitir() } }
            }
            .padding(.horizontal, 16).frame(height: bas).padding(.top, k.top).offset(y: menu ? 0 : -(k.top + 110)) }
            if kontrol {
                Group { if sende { KontrolAlti(k: ku, p: p, g: $gorus, alt: k.bottom) } else { Istek() } }
                    .frame(width: en, height: max(boy - k.top - bas - gh, 0)).offset(y: k.top + bas + gh)
            } else { VStack(spacing: 12) {
                SohbetAlani(y: $taslak)
                Kart(kose: 28, ic: .init(top: 10, leading: 6, bottom: 10, trailing: 6)) {
                    HStack(spacing: 4) {
                        if !u.d.oda { arac("Kontrol", { u.kontrolEt() }) { Image(systemName: "cursorarrow") } }
                        if u.d.ekranlar > 1 { arac("Monitör", monitor) { Text("\(u.d.ekran + 1)").font(.headline) } }
                        arac(!u.d.ses ? "Ses yok" : u.sesVar ? "Ses" : "Ses kapalı", ses) { Image(systemName: u.sesVar ? "speaker.wave.2" : "speaker.slash") }
                        arac("Ayar", { panel = true }) { Image(systemName: "chart.bar") }
                        arac("Tam ekran", { Temsilci.yon(.landscape) }) { Image(systemName: "arrow.up.left.and.arrow.down.right") }
                    }
                }
            }
            .padding(.horizontal, 16).padding(.top, 12).padding(.bottom, max(k.bottom, 12))
            .frame(width: en, height: max(boy - k.top - bas - gh, 0)).offset(y: menu ? k.top + bas + gh : boy) }
        }
        .frame(width: en, height: boy, alignment: .top)
    }

    private func yakin(_ p: Pencere, _ boy: CGFloat) -> some View {
        let b = gorus.buyut > 1
        return Yuvarlak(ad: b ? "Görüntüyü sığdır" : "Görüntüyü büyüt", zemin: r.yumusak, boy: boy, bas: { if b { sifirla() } else { gorus.buyut = min(max(p.boy / p.gh, 2), 3); imlece(p) } }) {
            Image(systemName: b ? "minus.magnifyingglass" : "plus.magnifyingglass").foregroundColor(r.yazi)
        }
    }

    /// Ekranin tamami fare yuzeyiyken ust satir.
    private func ust(_ p: Pencere) -> some View {
        HStack(spacing: 8) {
            Circle().fill(u.d.asama == "kopuk" || !u.olcum.dogrudan ? r.uyari : r.iyi).frame(width: 8, height: 8).accessibilityHidden(true)
            Text(u.kime).font(.headline).foregroundStyle(r.yazi).lineLimit(1)
            if !u.basili.isEmpty { Text("\(u.basili) basılı").font(.footnote.weight(.semibold)).foregroundStyle(.white).lineLimit(1).padding(.horizontal, 10).padding(.vertical, 4).background(r.mavi, in: Capsule()) }
            Spacer(minLength: 0)
            yakin(p, 44)
            Dugme(ad: "Bitir", tur: .kirmizi, boy: 44, genis: false) { soru = true }
        }
        .padding(.leading, 18).padding(.trailing, 12)
    }

    private func arac<I: View>(_ ad: String, _ bas: @escaping () -> Void, @ViewBuilder _ i: () -> I) -> some View {
        Arac(ad: ad, bas: bas, ic: i)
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
                        VStack(spacing: 8) { ForEach(Array(u.d.sohbet.enumerated()), id: \.offset) { i, s in satir(s, yeniGun: i == 0 || u.d.sohbet[i - 1].gun != s.gun).id(i) } }.frame(maxWidth: .infinity, minHeight: g.size.height, alignment: .bottom)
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
    @ViewBuilder private func satir(_ s: Satir, yeniGun: Bool) -> some View {
        VStack(spacing: 8) {
            if yeniGun { Text(s.gun).font(.caption).foregroundStyle(r.soluk) }
            mesaj(s)
        }
    }
    private func mesaj(_ s: Satir) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            if u.d.oda, !s.ben, !s.kim.isEmpty { Text(s.kim).font(.caption).foregroundStyle(r.soluk).padding(.leading, 12) }
            HStack(alignment: .lastTextBaseline, spacing: 8) {
                Text(s.yazi).font(.subheadline).foregroundStyle(s.ben ? .white : s.kim.isEmpty ? r.soluk : r.yazi)
                Text(s.saat).font(.caption2).foregroundStyle(s.ben ? Color.white.opacity(0.85) : r.soluk).fixedSize()
            }
            .accessibilityElement(children: .combine)
            .padding(.horizontal, 14).padding(.vertical, 9)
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
                } else { Text(u.d.oda ? "Oda sahibi bilgisayarının sesini paylaşmıyor." : "Bilgisayarın sesi paylaşılmıyor. Oradaki CemoDesk'te üstteki Ses'e basılınca gelir.").font(.subheadline).foregroundStyle(r.soluk).fixedSize(horizontal: false, vertical: true) }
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
