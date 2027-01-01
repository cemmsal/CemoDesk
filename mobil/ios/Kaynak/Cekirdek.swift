import Foundation
import Security

enum Emir: Int32 { case bitir = 0, yeniCozucu, duraklat, surdur, ekran, kalite, agDegisti }

/// Rust cekirdegi (mobil/cekirdek). Bekletebilen cagrilar tek siradan gecer, arayuz durmaz.
enum Cekirdek {
    static let sira = DispatchQueue(label: "cekirdek", qos: .userInitiated)

    static func al(_ p: UnsafeMutablePointer<CChar>?) -> Data {
        guard let p else { return Data() }
        defer { cemo_birak(p) }
        return Data(bytes: p, count: strlen(p))
    }

    static func emir(_ n: Emir, _ v: Int = 0) { sira.async { cemo_emir(n.rawValue, Int32(v)) } }
}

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

    static func koy(_ k: String, _ v: Data) {
        let yeni: [CFString: Any] = [kSecValueData: v, kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
        if SecItemUpdate(sorgu(k) as CFDictionary, yeni as CFDictionary) == errSecItemNotFound {
            SecItemAdd(sorgu(k).merging(yeni) { $1 } as CFDictionary, nil)
        }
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

    static func arkadaslar() -> [Arkadas] { al("arkadaslar").0.flatMap { try? JSONDecoder().decode([Arkadas].self, from: $0) } ?? [] }
    static func arkadaslar(_ l: [Arkadas]) { if let d = try? JSONEncoder().encode(l) { koy("arkadaslar", d) } }
}
