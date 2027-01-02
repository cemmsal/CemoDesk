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
    @Environment(\.scenePhase) private var faz
    @Environment(\.colorScheme) private var tema
    var body: some View {
        let r = tema == .dark ? Renk.koyu : Renk.acik
        ZStack {
            r.zemin.ignoresSafeArea()
            if u.izliyor { Izle() }
            else if u.takma.isEmpty { AdSor() }
            else if u.d.asama == "soru" { KisiSor() }
            else if u.d.asama == "ariyor" || u.d.asama == "onay" { Bekle(onay: u.d.asama == "onay") }
            else if u.kapandi { Sonuc(simge: "clock", baslik: "Bağlantı kapandı", neden: (u.sure == 0 ? "Uygulamadan çıktın." : "CemoDesk \(u.sure) dakika arka planda kaldı.") + " Pilin ve internetin boşa gitmesin diye bağlantıyı bitirdim.", dugme: "Yeniden bağlan") }
            else if u.d.asama == "bitti" { Sonuc(simge: "exclamationmark.circle", baslik: "Bağlantı yok", neden: u.d.neden, dugme: "Yeniden dene") }
            else { Sekmeler() }
        }
        // iPhone uygulama degistirme ekrani icin resim ceker: arkadasinin ekrani ve mesajlar orada kalmasin.
        .overlay { if u.izliyor, !u.deneme, faz != .active { Color(hex: 0x080B12).ignoresSafeArea() } }
        #if DEBUG
        .overlay(alignment: .topLeading) { if Izci.acik { IzYazisi() } }
        #endif
        .environment(\.renk, r).foregroundStyle(r.yazi)
        .onChange(of: u.izliyor) { i in
            UIApplication.shared.isIdleTimerDisabled = i
            if !i { Temsilci.yon(.allButUpsideDown) }
        }
    }
}

#if DEBUG
private struct IzYazisi: View {
    @ObservedObject private var i = Izci.bu
    var body: some View { Text(i.son).font(.system(size: 6)).lineLimit(1).frame(width: 40).foregroundStyle(.clear).allowsHitTesting(false).accessibilityIdentifier("iz") }
}
#endif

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
        Group {
            if u.sekme == 0 { Arkadaslar() } // kaydirarak silme icin kendi listesi var
            else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 18) { if u.sekme == 1 { Numara() } else { Ayarlar() } }
                        .padding(.horizontal, 20).padding(.top, 22).padding(.bottom, 16).frame(maxWidth: 560).frame(maxWidth: .infinity)
                }
                .scrollDismissesKeyboard(.interactively)
            }
        }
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

/// Buyuk/kucuk ve Turkce harf farki gozetilmeden arama ("ışık" ile "ISIK" aynidir).
private func sade(_ s: String) -> String {
    s.replacingOccurrences(of: "ı", with: "i").folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en")).trimmingCharacters(in: .whitespaces)
}

private struct Arkadaslar: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var ara = ""
    @State private var silinecek: Arkadas?
    private func izin(_ a: Arkadas) -> String { a.sifre.isEmpty ? "Onayı gerekebilir" : "Şifren kayıtlı" }
    private var aranan: String { sade(ara) }

    var body: some View {
        let hepsi = u.arkadaslar, cok = hepsi.count >= 8
        let ariyor = cok && !aranan.isEmpty
        let fav = !ariyor && u.liste == 1
        let l = ariyor ? hepsi.filter { sade($0.ad).contains(aranan) } : fav ? hepsi.filter(\.yildizli) : hepsi
        List {
            Group {
                Text("Kimi izleyelim?").font(.title.bold()).accessibilityAddTraits(.isHeader)
                if !u.d.hazir { Text("İnternete bağlanıyor...").font(.subheadline).foregroundStyle(r.soluk) }
                if cok { arama }
                if hepsi.isEmpty { bos } else if !ariyor { Secim(l: [("Tümü", 0), ("Favoriler", 1)], simge: ["clock.arrow.circlepath", "star"], deger: $u.liste) }
            }
            .modifier(Sade(ust: 7))
            if ariyor && l.isEmpty { Text("\"\(ara.trimmingCharacters(in: .whitespaces))\" adında arkadaşın yok.").foregroundStyle(r.soluk).modifier(Sade(ust: 10)) }
            if fav && l.isEmpty && !hepsi.isEmpty { Text("Henüz favorin yok. Tümü'nde bir arkadaşının yıldızına dokun, burada görünsün.").foregroundStyle(r.soluk).modifier(Sade(ust: 10)) }
            ForEach(l) { a in kisi(a, son: !ariyor && !fav && a.id == hepsi.first?.id).modifier(Sade(ust: 6)).modifier(islem(a)) }
            // Ilk cekisten sonra bir daha cikmaz.
            if u.ipucu, !l.isEmpty { Text("Kartı sağa çek: favori olur. Sola çek: listeden çıkar.").font(.subheadline).foregroundStyle(r.soluk).multilineTextAlignment(.center).frame(maxWidth: .infinity).modifier(Sade(ust: 8)) }
        }
        .listStyle(.plain).scrollContentBackground(.hidden).environment(\.defaultMinListRowHeight, 0)
        .scrollDismissesKeyboard(.immediately)
        .frame(maxWidth: 560).frame(maxWidth: .infinity)
        .confirmationDialog("\(silinecek?.ad ?? "") listeden çıkarılsın mı?", isPresented: Binding(get: { silinecek != nil }, set: { if !$0 { silinecek = nil } }), titleVisibility: .visible, presenting: silinecek) { a in
            Button("Listeden çıkar", role: .destructive) { withAnimation { u.sil(a) } }
            Button("Vazgeç", role: .cancel) {}
        } message: { a in
            Text(a.sifre.isEmpty ? "Yeniden eklemek için numarasıyla bağlanman gerekir." : "Kayıtlı şifresi de bu telefondan silinir. Yeniden eklemek için numarasıyla bağlanman gerekir.")
        }
    }

    private var arama: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass").foregroundStyle(r.soluk).accessibilityHidden(true)
            TextField("Arkadaş ara", text: $ara).autocorrectionDisabled().textInputAutocapitalization(.never).submitLabel(.search).frame(minHeight: 28)
            if !ara.isEmpty { Button { ara = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(r.soluk).frame(width: 32, height: 32) }.buttonStyle(.plain).accessibilityLabel("Aramayı temizle") }
        }
        .modifier(Alan())
    }

    private var bos: some View {
        Kart(kose: 28, ic: .init(top: 20, leading: 20, bottom: 20, trailing: 20), ara: 14) {
            Text("Henüz kimse yok").font(.title3.bold())
            Text("Arkadaşının bilgisayarında yazan 9 haneli numarayla bağlan. Sonra burada tek dokunuşla açılır.").font(.subheadline).foregroundStyle(r.soluk)
            Dugme(ad: "Numarayla bağlan", simge: "number") { u.sekme = 1 }
        }
    }

    /// Solda kisinin kapagi, yaninda adi. Kartin her yeri izlemeyi baslatir; yildiz ve uc nokta ayri.
    private func kisi(_ a: Arkadas, son: Bool) -> some View {
        let s = RoundedRectangle(cornerRadius: 22, style: .continuous)
        return HStack(spacing: 0) {
            Button { u.izle(a.id, a.sifre, a.ad) } label: {
                HStack(spacing: 14) {
                    Kapak(ad: a.ad).frame(width: 112)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(a.ad).font(.headline).lineLimit(1)
                        Text(son ? "Son izlediğin" : izin(a)).font(.footnote).foregroundStyle(r.soluk).lineLimit(1)
                        Label("Ekranını izle", systemImage: "eye").font(.subheadline.weight(.semibold)).foregroundStyle(r.simge).lineLimit(1).padding(.top, 5)
                    }
                    .padding(.vertical, 12)
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 108)
            }
            .buttonStyle(Basma()).accessibilityLabel("\(a.ad) ekranını izle")
            .overlay(alignment: .topLeading) { yildiz(a).padding(.leading, 68) }
            Menu { secenekler(a) } label: {
                Image(systemName: "ellipsis").rotationEffect(.degrees(90)).font(.system(size: 19, weight: .semibold)).foregroundStyle(r.soluk).frame(width: 48, height: 60).contentShape(Rectangle())
            }
            .accessibilityLabel("\(a.ad) için seçenekler")
        }
        .background(r.kart).clipShape(s).overlay { s.strokeBorder(r.cizgi) }
    }

    @ViewBuilder private func secenekler(_ a: Arkadas) -> some View {
        Button { u.izle(a.id, a.sifre, a.ad) } label: { Label("Ekranını izle", systemImage: "eye") }
        Button { withAnimation { u.yildiz(a) } } label: { Label(a.yildizli ? "Favorilerden çıkar" : "Favorilere ekle", systemImage: a.yildizli ? "star.slash" : "star") }
        Button(role: .destructive) { silinecek = a } label: { Label("Listeden çıkar", systemImage: "trash") }
    }

    private func yildiz(_ a: Arkadas) -> some View {
        Button { withAnimation { u.yildiz(a) } } label: {
            Image(systemName: a.yildizli ? "star.fill" : "star").font(.system(size: 19)).foregroundStyle(a.yildizli ? Color(hex: 0xFFD166) : .white).frame(width: 44, height: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(a.yildizli ? "\(a.ad) favorilerden çıkar" : "\(a.ad) favorilere ekle")
    }

    private func islem(_ a: Arkadas) -> Islem { Islem(a: a, sil: { silinecek = a }, yildiz: { withAnimation { u.yildiz(a) } }) }
}

/// Listenin kendi cizgisi, zemini ve boslugu yerine bizimki.
private struct Sade: ViewModifier {
    var ust: CGFloat = 0
    var alt: CGFloat? = nil
    func body(content: Content) -> some View {
        content.frame(maxWidth: .infinity, alignment: .leading).listRowInsets(.init(top: ust, leading: 20, bottom: alt ?? ust, trailing: 20)).listRowSeparator(.hidden).listRowBackground(Color.clear)
    }
}

/// Sola cekince "Çıkar", saga cekince yildiz. Kaydiramayan icin basili tutunca ayni islemler; VoiceOver da bunlari okur.
private struct Islem: ViewModifier {
    var a: Arkadas
    var sil: () -> Void
    var yildiz: () -> Void
    private var yazi: String { a.yildizli ? "Favoriden çıkar" : "Favori yap" }
    func body(content: Content) -> some View {
        content
            .swipeActions(edge: .trailing, allowsFullSwipe: false) { Button { Uyg.bu.ipucu = false; sil() } label: { Label("Çıkar", systemImage: "trash") }.tint(.red) }
            .swipeActions(edge: .leading, allowsFullSwipe: true) { Button { Uyg.bu.ipucu = false; yildiz() } label: { Label(yazi, systemImage: a.yildizli ? "star.slash" : "star.fill") }.tint(.orange) }
            .contextMenu {
                Button(action: yildiz) { Label(yazi, systemImage: a.yildizli ? "star.slash" : "star") }
                Button(role: .destructive, action: sil) { Label("Listeden çıkar", systemImage: "trash") }
            }
    }
}

/// Yazilan nokta olarak gorunur; goze basinca acilir.
private struct SifreKutusu: View {
    @Binding var s: String
    @State private var acik = false
    @FocusState private var odak: Bool
    @Environment(\.renk) private var r
    var body: some View {
        Group {
            if acik { TextField("Şifre (isteğe bağlı)", text: $s) } else { SecureField("Şifre (isteğe bağlı)", text: $s) }
        }
        .focused($odak).textInputAutocapitalization(.never).autocorrectionDisabled().multilineTextAlignment(.center).frame(minHeight: 32).padding(.horizontal, 34).modifier(Alan(yuvarlak: false))
        .overlay(alignment: .trailing) {
            Button {
                let yaziyor = odak
                acik.toggle()
                if yaziyor { DispatchQueue.main.async { odak = true } } // kutu degisti, klavye kapanmasin
            } label: { Image(systemName: acik ? "eye.slash" : "eye").foregroundStyle(r.soluk).frame(width: 48, height: 48).contentShape(Rectangle()) }
                .accessibilityLabel(acik ? "Şifreyi gizle" : "Şifreyi göster")
        }
    }
}

private struct Numara: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    @State private var n = ""
    @State private var sifre = ""
    @State private var uyari = false
    @FocusState private var odak: Bool
    var body: some View {
        Text("Numarayla bağlan").font(.title.bold())
        VStack(spacing: 12) {
            Text("Arkadaşının ya da odanın numarası").font(.subheadline).foregroundStyle(r.soluk).frame(maxWidth: .infinity, alignment: .leading)
            TextField("123456789", text: $n).keyboardType(.numberPad).focused($odak).font(.system(size: 30, weight: .semibold)).multilineTextAlignment(.center).frame(minHeight: 48).modifier(Alan(yuvarlak: false)).accessibilityLabel("Numara")
                .onChange(of: n) { y in let t = String(y.filter { $0.isASCII && $0.isNumber }.prefix(14)); if t != y { n = t }; if !t.isEmpty { uyari = false } }
            Dugme(ad: "Kopyaladığım numarayı yapıştır", tur: .yumusak, boy: 48) {
                let p = UIPasteboard.general.string ?? ""
                if let m = p.range(of: #"(?<!\d)(?<!\d[ ./-])(?:\d[ -]?)?\d{3}[ -]?\d{3}[ -]?\d{3}(?![ ./-]?\d)"#, options: .regularExpression) { n = String(p[m].filter(\.isNumber)) } else { n = ""; uyari = true }
            }
            if n.count > 10 { Text("Numara en fazla 10 hane olur.").font(.subheadline).foregroundStyle(r.uyari) }
            if uyari { Text("Kopyaladığın yazıda numara bulamadım.").font(.subheadline).foregroundStyle(r.uyari) }
            SifreKutusu(s: $sifre)
            Text("Arkadaşın şifre verdiyse yaz, onay beklemeden girersin.").font(.footnote).foregroundStyle(r.soluk).multilineTextAlignment(.center)
            Dugme(ad: "Bağlan", acik: (9...10).contains(n.count)) { odak = false; u.izle(n, sifre.trimmingCharacters(in: .whitespaces), "") }
        }
        Kart(ic: .init(top: 6, leading: 16, bottom: 6, trailing: 16)) {
            bilgi("lock", "Karşı taraf onaylar", "Şifre yazmadıysan, kabul edene kadar ekranı göremezsin.")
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
            Text("Kontrol ederken fare").fontWeight(.semibold)
            FareAyari()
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
            Text(onay ? "\(!u.kime.isEmpty ? u.kime : u.d.ad.isEmpty ? "Arkadaşın" : u.d.ad) kabul ettiği an ekranı burada görünür." : "Bu birkaç saniye sürer.").foregroundStyle(r.soluk)
            Label("Bağlantı uçtan uca şifreli", systemImage: "lock").font(.subheadline).foregroundStyle(r.soluk)
        } alt: { Dugme(ad: "Vazgeç", tur: .cerceve) { u.bitir() } }
    }
}

/// Numara yanlis yazildiysa sifre yabanciya gitmesin: once karsidakinin adi gosterilir.
private struct KisiSor: View {
    @EnvironmentObject private var u: Uyg
    @Environment(\.renk) private var r
    var body: some View {
        let ad = u.d.ad, kisa = ad.components(separatedBy: " (")[0]
        let tanidik = u.arkadaslar.first { $0.id == u.d.kimlik }
        Orta {
            if ad.isEmpty { Image(systemName: "exclamationmark.circle").font(.system(size: 64)).foregroundStyle(r.uyari) } else { Harf(ad: kisa, boy: 96) }
            Text(ad.isEmpty ? "Karşıdakinin adı alınamadı" : ad).font(.title.bold())
            Text(ad.isEmpty ? "CemoDesk sürümü eski olabilir. Numaradan eminsen devam et, şifren o zaman gönderilir." : tanidik.map { "Arkadaş listendeki \($0.ad). Yazdığın şifre onun için kayıtlı olandan farklı. Doğru kişiyse gönderilir." } ?? "Bu numara bu kişiye ait. Doğruysa şifren gönderilir.").foregroundStyle(r.soluk)
            if tanidik == nil, !ad.isEmpty, u.arkadaslar.contains(where: { sade($0.ad) == sade(kisa) }) {
                Text("Dikkat: Listendeki \(kisa) değil, aynı adı kullanan başka biri.").fontWeight(.semibold).foregroundStyle(r.uyari)
            }
        } alt: {
            Dugme(ad: "Evet, bağlan") { u.cevapla(true) }
            Dugme(ad: "Vazgeç", tur: .yumusak) { u.cevapla(false) }
        }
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
