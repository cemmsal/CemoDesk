import SwiftUI

final class Temsilci: NSObject, UIApplicationDelegate {
    /// Tam ekran dugmesi yatayda tutar, izleme bitince yine telefon karar verir.
    static var yonler = UIInterfaceOrientationMask.allButUpsideDown
    func application(_ a: UIApplication, supportedInterfaceOrientationsFor w: UIWindow?) -> UIInterfaceOrientationMask { Self.yonler }

    @MainActor static func yon(_ m: UIInterfaceOrientationMask) {
        yonler = m
        guard let s = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
        s.keyWindow?.rootViewController?.setNeedsUpdateOfSupportedInterfaceOrientations()
        if m != .allButUpsideDown { s.requestGeometryUpdate(.iOS(interfaceOrientations: m)) }
    }
}

@main struct CemoDeskApp: App {
    @UIApplicationDelegateAdaptor(Temsilci.self) private var t
    @StateObject private var u = Uyg.bu
    @Environment(\.scenePhase) private var faz
    init() { Uyg.bu.baslat() }
    var body: some Scene {
        WindowGroup { Kok().environmentObject(u).preferredColorScheme(u.tema == 0 ? nil : u.tema == 1 ? .light : .dark) }
            .onChange(of: faz) { f in
                if f == .background { u.arkada() } else if f == .active { u.onde() }
            }
    }
}

struct Kok: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.colorScheme) private var tema
    var body: some View {
        let r = tema == .dark ? Renk.koyu : Renk.acik
        ZStack {
            r.zemin.ignoresSafeArea()
            if u.izliyor { Izle() }
            else if u.takma.isEmpty { AdSor() }
            else if u.d.asama == "ariyor" || u.d.asama == "onay" { Bekle(onay: u.d.asama == "onay") }
            else if u.kapandi { Sonuc(simge: "clock", baslik: "Bağlantı kapandı", neden: (u.sure == 0 ? "Uygulamadan çıktın." : "CemoDesk \(u.sure) dakika arka planda kaldı.") + " Pilin ve internetin boşa gitmesin diye bağlantıyı bitirdim.", dugme: "Yeniden bağlan") }
            else if u.d.asama == "bitti" { Sonuc(simge: "exclamationmark.circle", baslik: "Bağlantı yok", neden: u.d.neden, dugme: "Yeniden dene") }
            else { Sekmeler() }
        }
        .environment(\.renk, r).foregroundStyle(r.yazi)
        .onChange(of: u.izliyor) { i in
            UIApplication.shared.isIdleTimerDisabled = i
            if !i { Temsilci.yon(.allButUpsideDown) }
        }
    }
}

private struct AdSor: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var ad = ""
    private var temiz: String { ad.trimmingCharacters(in: .whitespaces) }
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Adın ne olsun?").font(.title.bold())
            Text("Bir arkadaşına bağlanmak istediğinde onun ekranında bu ad görünür.").foregroundStyle(r.soluk)
            TextField("Takma adın", text: $ad).textContentType(.nickname).submitLabel(.done).frame(minHeight: 36).modifier(Alan())
            Dugme(ad: "Devam", acik: !temiz.isEmpty) { u.takmaYaz(temiz) }
        }
        .padding(28).frame(maxWidth: 480)
    }
}

private struct Sekmeler: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                switch u.sekme { case 0: Arkadaslar(); case 1: Numara(); default: Ayarlar() }
            }
            .padding(.horizontal, 20).padding(.top, 22).padding(.bottom, 16).frame(maxWidth: 560).frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .safeAreaInset(edge: .bottom) {
            HStack(spacing: 4) {
                ForEach(Array([("person", "Arkadaşlar"), ("number", "Numara"), ("slider.horizontal.3", "Ayarlar")].enumerated()), id: \.offset) { i, s in
                    Button { u.sekme = i } label: {
                        VStack(spacing: 3) { Image(systemName: s.0).font(.system(size: 19)).frame(height: 22); Text(s.1).font(.caption.weight(.semibold)).lineLimit(1) }
                            .foregroundStyle(u.sekme == i ? r.yazi : r.soluk).frame(maxWidth: .infinity).padding(.vertical, 7)
                            .background(u.sekme == i ? r.yumusak : .clear, in: Capsule())
                    }
                    .buttonStyle(Basma()).accessibilityAddTraits(u.sekme == i ? .isSelected : [])
                }
            }
            .padding(6).background(r.kart, in: Capsule()).overlay { Capsule().strokeBorder(r.cizgi) }.frame(maxWidth: 420).padding(.horizontal, 20).padding(.vertical, 6)
        }
    }
}

private struct Arkadaslar: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var duzenle = false
    private func izin(_ a: Arkadas) -> String { a.sifre.isEmpty ? "Onayı gerekebilir" : "Şifren kayıtlı" }
    var body: some View {
        Text("Kimi izleyelim?").font(.title.bold())
        if !u.d.hazir { Text("İnternete bağlanıyor...").font(.subheadline).foregroundStyle(r.soluk) }
        if let ilk = u.arkadaslar.first {
            Kart(kose: 28, ic: .init(top: 20, leading: 20, bottom: 20, trailing: 20), ara: 18) {
                HStack(spacing: 14) {
                    Harf(ad: ilk.ad, boy: 64)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Son izlediğin").font(.footnote).foregroundStyle(r.soluk)
                        Text(ilk.ad).font(.title2.bold()).lineLimit(1)
                        Text(izin(ilk)).font(.subheadline).foregroundStyle(r.soluk)
                    }
                }
                Dugme(ad: "Ekranını izle", simge: "eye") { u.izle(ilk.id, ilk.sifre, ilk.ad) }
            }
            if u.arkadaslar.count > 1 {
                Text("Diğer arkadaşların").font(.headline)
                Kart(ic: .init(top: 4, leading: 14, bottom: 4, trailing: 14)) {
                    ForEach(u.arkadaslar.dropFirst()) { a in
                        if a != u.arkadaslar[1] { r.cizgi.frame(height: 1) }
                        HStack(spacing: 12) {
                            Harf(ad: a.ad, boy: 44)
                            VStack(alignment: .leading) { Text(a.ad).fontWeight(.semibold).lineLimit(1); Text(izin(a)).font(.footnote).foregroundStyle(r.soluk) }
                            Spacer(minLength: 0)
                            Dugme(ad: "İzle", tur: .yumusak, boy: 46, genis: false) { u.izle(a.id, a.sifre, a.ad) }.accessibilityLabel("\(a.ad) ekranını izle")
                        }
                        .frame(minHeight: 70)
                    }
                }
            }
            if duzenle {
                Kart(ara: 4) {
                    Text("Kimi listeden çıkaralım?").fontWeight(.semibold)
                    ForEach(u.arkadaslar) { a in
                        HStack { Text(a.ad).lineLimit(1); Spacer(); Dugme(ad: "Çıkar", tur: .cerceve, boy: 44, genis: false) { u.sil(a); if u.arkadaslar.isEmpty { duzenle = false } } }.frame(minHeight: 56)
                    }
                    Dugme(ad: "Tamam", tur: .yumusak, boy: 48) { duzenle = false }
                }
            } else { Dugme(ad: "Listeyi düzenle", tur: .bos, boy: 46) { duzenle = true } }
        } else {
            Kart(kose: 28, ic: .init(top: 20, leading: 20, bottom: 20, trailing: 20), ara: 14) {
                Text("Henüz kimse yok").font(.title3.bold())
                Text("Arkadaşının bilgisayarında yazan 9 haneli numarayla bağlan. Sonra burada tek dokunuşla açılır.").font(.subheadline).foregroundStyle(r.soluk)
                Dugme(ad: "Numarayla bağlan", simge: "number") { u.sekme = 1 }
            }
        }
    }
}

private struct Numara: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var n = ""
    @State private var sifreli = false
    @State private var sifre = ""
    @State private var uyari = false
    @FocusState private var odak: Bool
    var body: some View {
        Text("Numarayla bağlan").font(.title.bold())
        VStack(spacing: 12) {
            Text("Arkadaşının ya da odanın numarası").font(.subheadline).foregroundStyle(r.soluk).frame(maxWidth: .infinity, alignment: .leading)
            TextField("123456789", text: $n).keyboardType(.numberPad).focused($odak).font(.system(size: 30, weight: .semibold)).multilineTextAlignment(.center).frame(minHeight: 48).modifier(Alan(yuvarlak: false)).accessibilityLabel("Numara")
                .onChange(of: n) { y in let t = String(y.filter { $0.isASCII && $0.isNumber }.prefix(9)); if t != y { n = t }; uyari = false }
            Dugme(ad: "Kopyaladığım numarayı yapıştır", tur: .yumusak, boy: 48) {
                let p = UIPasteboard.general.string ?? ""
                if let m = p.range(of: #"(?<!\d)\d{3}[ -]?\d{3}[ -]?\d{3}(?!\d)"#, options: .regularExpression) { n = String(p[m].filter(\.isNumber)) } else { uyari = true }
            }
            if uyari { Text("Kopyaladığın yazıda 9 haneli numara yok.").font(.subheadline).foregroundStyle(r.uyari) }
            if sifreli { TextField("Sana verdiği şifre", text: $sifre).textInputAutocapitalization(.never).autocorrectionDisabled().multilineTextAlignment(.center).frame(minHeight: 32).modifier(Alan(yuvarlak: false)) }
            Dugme(ad: "Bağlan", acik: n.count == 9) { odak = false; u.izle(n, sifreli ? sifre.trimmingCharacters(in: .whitespaces) : "", "") }
            Dugme(ad: sifreli ? "Şifresiz bağlan" : "Şifre de verdiyse ekle", tur: .bos, boy: 46) { sifreli.toggle(); sifre = "" }
        }
        Kart(ic: .init(top: 6, leading: 16, bottom: 6, trailing: 16)) {
            bilgi("lock", "Karşı taraf onaylar", "Kabul edene kadar ekranı göremezsin.")
            bilgi("person.2", "Oda numarası da buraya", "Odada aynı ekranı birlikte izlersiniz.")
        }
    }
    private func bilgi(_ s: String, _ a: String, _ b: String) -> some View {
        HStack(spacing: 14) {
            Image(systemName: s).foregroundStyle(r.simge).frame(width: 42, height: 42).background(r.yumusak, in: Circle())
            VStack(alignment: .leading) { Text(a).fontWeight(.semibold); Text(b).font(.subheadline).foregroundStyle(r.soluk) }
        }
        .padding(.vertical, 12)
    }
}

private struct Ayarlar: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var ad = ""
    var body: some View {
        Text("Ayarlar").font(.title.bold())
        Kart(ara: 10) {
            Text("Arka planda kalınca kapat").fontWeight(.semibold)
            Text(u.sure == 0 ? "Uygulamadan çıkınca bağlantı o an biter." : "Görüntü hemen durur. \(u.sure) dakika içinde dönersen sürer, sonra bağlantı kapanır.").font(.subheadline).foregroundStyle(r.soluk)
            Secim(l: [("Hemen", 0), ("1 dk", 1), ("5 dk", 5)], deger: $u.sure)
        }
        Kart(ic: .init(top: 12, leading: 16, bottom: 12, trailing: 16)) {
            Toggle(isOn: $u.tasarruf) { VStack(alignment: .leading) { Text("Mobil internette tasarruf"); Text("Wi-Fi yokken daha az internet harcar").font(.footnote).foregroundStyle(r.soluk) } }.tint(r.mavi)
        }
        Kart(ara: 10) {
            Text("Görünüm").fontWeight(.semibold)
            Secim(l: [("Telefona uy", 0), ("Açık", 1), ("Koyu", 2)], deger: $u.tema)
        }
        Kart(ara: 10) {
            Text("Takma adın").fontWeight(.semibold)
            TextField("Takma adın", text: $ad).frame(minHeight: 30).modifier(Alan()).onAppear { ad = u.takma }
                .onChange(of: ad) { y in let t = y.trimmingCharacters(in: .whitespaces); if !t.isEmpty, t != u.takma { u.takmaYaz(t) } }
        }
        Text("Sürüm \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "") deneme").font(.footnote).foregroundStyle(r.soluk).frame(maxWidth: .infinity)
    }
}

private struct Bekle: View {
    var onay: Bool
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        Orta {
            ZStack {
                Circle().fill(r.kart).overlay { Circle().strokeBorder(r.cizgi) }.frame(width: 168, height: 168)
                Circle().fill(r.yumusak).frame(width: 132, height: 132)
                if u.kime.isEmpty { Image(systemName: "person").font(.system(size: 56)).foregroundStyle(r.simge) } else { Harf(ad: u.kime, boy: 96) }
            }
            Text(onay ? "Onay bekleniyor" : "Bağlanıyor").font(.title.bold())
            Text(onay ? "\(u.kime.isEmpty ? "Arkadaşın" : u.kime) kabul ettiği an ekranı burada görünür." : "Bu birkaç saniye sürer.").foregroundStyle(r.soluk)
            Label("Bağlantı uçtan uca şifreli", systemImage: "lock").font(.subheadline).foregroundStyle(r.soluk)
        } alt: { Dugme(ad: "Vazgeç", tur: .cerceve) { u.bitir() } }
    }
}

private struct Sonuc: View {
    var simge, baslik, neden, dugme: String
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        Orta {
            Image(systemName: simge).font(.system(size: 48)).foregroundStyle(r.simge).frame(width: 112, height: 112).background(r.kart, in: Circle()).overlay { Circle().strokeBorder(r.cizgi) }
            Text(baslik).font(.title.bold())
            Text(neden).foregroundStyle(r.soluk)
        } alt: {
            Dugme(ad: dugme) { u.yeniden() }
            Dugme(ad: "Ana ekran", tur: .yumusak) { u.bitir() }
        }
    }
}

private struct Orta<A: View, B: View>: View {
    @ViewBuilder var ust: A
    @ViewBuilder var alt: B
    var body: some View {
        GeometryReader { g in
            ScrollView {
                VStack(spacing: 10) {
                    Spacer(minLength: 0)
                    VStack(spacing: 18) { ust }.multilineTextAlignment(.center)
                    Spacer(minLength: 24)
                    alt
                }
                .padding(.horizontal, 28).padding(.vertical, 20).frame(maxWidth: 480, minHeight: g.size.height).frame(maxWidth: .infinity)
            }
        }
    }
}
