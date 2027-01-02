import Foundation
import Security

enum Emir: Int32 { case bitir = 0, yeniCozucu, duraklat, surdur, ekran, kalite, agDegisti, ses, duzey, cevap, kontrolIste, dugme = 12, teker, tus, tut, kisayol, kopyala, kontrolde, tusTut }

/// Rust cekirdegi (mobil/cekirdek). Bekletebilen cagrilar tek siradan gecer, arayuz durmaz.
enum Cekirdek {
    static let sira = DispatchQueue(label: "cekirdek", qos: .userInitiated)

    static func al(_ p: UnsafeMutablePointer<CChar>?) -> Data {
        guard let p else { return Data() }
        defer { cemo_birak(p) }
        return Data(bytes: p, count: strlen(p))
    }

    /// Fare ve tuslar sira beklemez.
    static func hemen(_ n: Emir, _ v: Int = 0) { iz("\(n):\(v)"); cemo_emir(n.rawValue, Int32(clamping: v)) }
    static func emir(_ n: Emir, _ v: Int = 0) { iz("\(n):\(v)"); sira.async { cemo_emir(n.rawValue, Int32(clamping: v)) } }
    static func metin(_ s: String) { iz("metin:\(s)"); cemo_metin(s) }
    static func yapistir(_ s: String) { iz("yapistir:\(s.count)"); cemo_yapistir(s) }

    /// Arayuz denemesi (Dene/Dokunus.swift) cekirdege ne gittigini buradan okur; yayinlanan uygulamada yoktur.
    static func iz(_ s: @autoclosure () -> String) {
        #if DEBUG
        if Izci.acik { let s = s(); DispatchQueue.main.async { Izci.bu.son = String((Izci.bu.son + " " + s).suffix(900)) } }
        #endif
    }
}

#if DEBUG
final class Izci: ObservableObject {
    static let bu = Izci()
    static let acik = ["CEMO_IZ", "CEMO_EKRAN"].allSatisfy { ProcessInfo.processInfo.environment[$0] != nil }
    @Published fileprivate(set) var son = "iz"
}
#endif

struct Arkadas: Codable, Identifiable, Equatable {
    var id: String; var ad: String; var sifre: String; var son: Date
    /// Eski kayitlarda yoktur, o yuzden bos olabilir.
    var favori: Bool? = nil
    var yildizli: Bool { favori == true }
}

/// Kimlik ve sifreler iPhone'un anahtar zincirinde durur, baska telefona tasinmaz.
enum Kasa {
    private static func sorgu(_ k: String) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: "com.cemodesk.mobil", kSecAttrAccount: k]
    }

    static func al(_ k: String) -> (Data?, OSStatus) {
        var s = sorgu(k); s[kSecReturnData] = true
        var r: CFTypeRef?
        let d = SecItemCopyMatching(s as CFDictionary, &r)
        return (r as? Data, d)
    }

    /// Donen: gercekten yazildi mi. Telefon kilitliyken yazilamaz.
    @discardableResult static func koy(_ k: String, _ v: Data) -> Bool {
        let yeni: [CFString: Any] = [kSecValueData: v, kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
        var d = SecItemUpdate(sorgu(k) as CFDictionary, yeni as CFDictionary)
        if d == errSecItemNotFound { d = SecItemAdd(sorgu(k).merging(yeni) { $1 } as CFDictionary, nil) }
        return d == errSecSuccess
    }

    /// Karsi taraf seni bu anahtardan tanir. Yalnizca hic yoksa uretilip kaydedilir; okunamadiysa eskisi ezilmez.
    static func kimlik() -> [UInt8] {
        let (v, d) = al("kimlik")
        if let v, v.count == 32 { return [UInt8](v) }
        var k = [UInt8](repeating: 0, count: 32)
        cemo_yeni_anahtar(&k)
        if d == errSecItemNotFound || d == errSecSuccess { koy("kimlik", Data(k)) }
        return k
    }

    /// nil: su an okunamadi. Bos liste sanilip eskisinin ustune yazilmamali.
    static func arkadaslar() -> [Arkadas]? {
        let (v, d) = al("arkadaslar")
        if d == errSecItemNotFound { return [] }
        guard d == errSecSuccess, let v else { return nil }
        if let l = try? JSONDecoder().decode([Arkadas].self, from: v) { return l }
        return koy("arkadaslar-bozuk", v) ? [] : nil // eskisi silinmesin; liste bastan baslar
    }
    static func arkadaslar(_ l: [Arkadas]) -> Bool { (try? JSONEncoder().encode(l)).map { koy("arkadaslar", $0) } ?? false }
}
