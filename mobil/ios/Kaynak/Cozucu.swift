import AVFoundation
import SwiftUI
import VideoToolbox

/// H.264'u iPhone'un video cipinde acar. Her kare biter bitmez gosterilir, sira birikmez.
final class Cozucu: @unchecked Sendable {
    private let katman: AVSampleBufferDisplayLayer
    private let boyut: (CGSize) -> Void
    private let kilit = NSLock()
    private var durdu = false
    private var bozuk = false
    private var oturum: VTDecompressionSession?
    private var bicim: CMVideoFormatDescription?
    private var ps: [[UInt8]] = []

    init(_ k: AVSampleBufferDisplayLayer, boyut: @escaping (CGSize) -> Void) {
        katman = k
        self.boyut = boyut
        let t = Thread { [self] in calis() }
        t.qualityOfService = .userInteractive
        t.name = "cozucu"
        t.start()
    }

    func bitir() { kilit.withLock { durdu = true } }
    private var dur: Bool { kilit.withLock { durdu } }

    private func calis() {
        let n = 4 << 20
        let b = UnsafeMutablePointer<UInt8>.allocate(capacity: n)
        defer { b.deallocate(); kapat() }
        #if DEBUG
        if let p = ProcessInfo.processInfo.environment["CEMO_KLIP"] { return klip(p) }
        #endif
        cemo_emir(Emir.yeniCozucu.rawValue, 0)
        while !dur {
            let r = cemo_kare(b, n, 100)
            if kilit.withLock({ let x = bozuk; bozuk = false; return x }) || r == -2 {
                // Arka plandan donunce ya da bozuk karede: yeni cozucu, yeni tam kare.
                kapat()
                Thread.sleep(forTimeInterval: 0.1)
                cemo_emir(Emir.yeniCozucu.rawValue, 0)
                continue
            }
            if r >= 0 { coz(UnsafeBufferPointer(start: b, count: Int(r & 0xffffff)), UInt32(truncatingIfNeeded: r >> 24)) }
        }
    }

    private func kapat() {
        if let o = oturum { VTDecompressionSessionWaitForAsynchronousFrames(o); VTDecompressionSessionInvalidate(o) }
        oturum = nil; bicim = nil; ps = []
    }

    /// PC'nin akisi baslangic kodlariyla ayrilir, iPhone ise her parcanin basinda uzunluk ister.
    static func ayir(_ d: UnsafeBufferPointer<UInt8>) -> [Range<Int>] {
        var l: [Range<Int>] = []
        var (bas, i) = (-1, 0)
        func ekle(_ son: Int) {
            if bas < 0 { return }
            var s = son
            while s > bas, d[s - 1] == 0 { s -= 1 }
            if s > bas { l.append(bas..<s) }
        }
        while i + 2 < d.count {
            if d[i + 2] > 1 { i += 3 } else if d[i] == 0, d[i + 1] == 0, d[i + 2] == 1 { ekle(i); bas = i + 3; i += 3 } else { i += 1 }
        }
        ekle(d.count)
        return l
    }

    private func coz(_ d: UnsafeBufferPointer<UInt8>, _ seq: UInt32) {
        var veri: [UInt8] = []
        veri.reserveCapacity(d.count + 16)
        var yeni: [[UInt8]] = []
        for r in Self.ayir(d) {
            switch d[r.lowerBound] & 31 {
            case 7, 8: yeni.append(Array(d[r]))
            case 9: break
            default:
                withUnsafeBytes(of: UInt32(r.count).bigEndian) { veri.append(contentsOf: $0) }
                veri.append(contentsOf: d[r])
            }
        }
        if yeni.count >= 2, yeni != ps { ac(yeni) }
        if veri.isEmpty { _ = cemo_cozuldu(seq); return } // yalnizca ayar paketi
        guard let bicim, let oturum else { return boz() }
        var blok: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: veri.count, blockAllocator: nil, customBlockSource: nil, offsetToData: 0, dataLength: veri.count, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &blok) == noErr, let blok,
              CMBlockBufferReplaceDataBytes(with: veri, blockBuffer: blok, offsetIntoDestination: 0, dataLength: veri.count) == noErr else { return boz() }
        var zaman = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMTime(value: Int64(seq), timescale: 1000), decodeTimeStamp: .invalid)
        var (boy, ornek) = (veri.count, CMSampleBuffer?.none)
        guard CMSampleBufferCreateReady(allocator: nil, dataBuffer: blok, formatDescription: bicim, sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &zaman, sampleSizeEntryCount: 1, sampleSizeArray: &boy, sampleBufferOut: &ornek) == noErr, let ornek else { return boz() }
        let s = VTDecompressionSessionDecodeFrame(oturum, sampleBuffer: ornek, flags: [._EnableAsynchronousDecompression, ._1xRealTimePlayback], infoFlagsOut: nil) { [self] s, _, resim, _, _ in
            guard s == noErr, let resim else { return boz() }
            if cemo_cozuldu(seq) || deneme { goster(resim) }
        }
        if s != noErr { boz() }
    }

    private func boz() { kilit.withLock { bozuk = true } }

    private func ac(_ p: [[UInt8]]) {
        var b: CMVideoFormatDescription?
        let s = p[0].withUnsafeBufferPointer { a in p[1].withUnsafeBufferPointer { c in
            CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: nil, parameterSetCount: 2, parameterSetPointers: [a.baseAddress!, c.baseAddress!], parameterSetSizes: [a.count, c.count], nalUnitHeaderLength: 4, formatDescriptionOut: &b)
        } }
        guard s == noErr, let b else { return }
        if let o = oturum, !VTDecompressionSessionCanAcceptFormatDescription(o, formatDescription: b) { kapat() }
        if oturum == nil {
            let bicimi: [CFString: Any] = [kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary]
            guard VTDecompressionSessionCreate(allocator: nil, formatDescription: b, decoderSpecification: nil, imageBufferAttributes: bicimi as CFDictionary, outputCallback: nil, decompressionSessionOut: &self.oturum) == noErr, let o = self.oturum else { return }
            VTSessionSetProperty(o, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        }
        (bicim, ps) = (b, p)
        let g = CMVideoFormatDescriptionGetPresentationDimensions(b, usePixelAspectRatio: false, useCleanAperture: true)
        if g.width > 0, g.height > 0 { DispatchQueue.main.async { [boyut] in boyut(g) } }
    }

    private func goster(_ r: CVImageBuffer) {
        // PC rengi BT.601 ile sikistirir; yazmazsak iPhone tonlari yanlis tahmin eder.
        CVBufferSetAttachment(r, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4, .shouldPropagate)
        CVBufferSetAttachment(r, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2, .shouldPropagate)
        CVBufferSetAttachment(r, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_sRGB, .shouldPropagate)
        var (b, o) = (CMVideoFormatDescription?.none, CMSampleBuffer?.none)
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: r, formatDescriptionOut: &b) == noErr, let b else { return }
        var z = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()), decodeTimeStamp: .invalid)
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: r, formatDescription: b, sampleTiming: &z, sampleBufferOut: &o) == noErr, let o else { return }
        if let a = CMSampleBufferGetSampleAttachmentsArray(o, createIfNecessary: true) as NSArray? { (a.firstObject as? NSMutableDictionary)?.setObject(true, forKey: kCMSampleAttachmentKey_DisplayImmediately as NSString) }
        if katman.status == .failed || katman.requiresFlushToResumeDecoding { katman.flush() }
        katman.enqueue(o)
    }

    #if DEBUG
    private var deneme: Bool { ProcessInfo.processInfo.environment["CEMO_KLIP"] != nil }

    /// PC kodlayicisinin urettigi ornek kareler: [uzunluk u32][kare]...
    private func klip(_ yol: String) {
        guard let d = FileManager.default.contents(atPath: yol) else { return NSLog("CEMO klip yok") }
        let v = [UInt8](d)
        var (i, seq) = (0, UInt32(1))
        while i + 4 <= v.count, !dur {
            let n = Int(v[i]) | Int(v[i + 1]) << 8 | Int(v[i + 2]) << 16 | Int(v[i + 3]) << 24
            v[(i + 4)..<(i + 4 + n)].withUnsafeBufferPointer { coz($0, seq) }
            i += 4 + n; seq += 1
            Thread.sleep(forTimeInterval: 0.03)
        }
        NSLog("CEMO klip bitti kare=%u bozuk=%d", seq - 1, kilit.withLock { bozuk } ? 1 : 0)
        while !dur { Thread.sleep(forTimeInterval: 0.2) }
    }
    #else
    private var deneme: Bool { false }
    #endif
}

/// Goruntu ve ustunde karsinin imleci. Imlec goruntuye gomulu gelmez, burada ekran hizinda kayar.
final class GoruntuUI: UIView {
    override class var layerClass: AnyClass { AVSampleBufferDisplayLayer.self }
    private let imlec = CAShapeLayer()
    private var baglanti: CADisplayLink?
    private var cozucu: Cozucu?
    var imlecVar = true
    /// Parmakla kullanirken kucuk ekranda kolay gorulsun.
    var imlecBoyu: CGFloat = 1 {
        didSet { if imlecBoyu != oldValue { CATransaction.begin(); CATransaction.setDisableActions(true); imlec.setAffineTransform(CGAffineTransform(scaleX: imlecBoyu, y: imlecBoyu)); CATransaction.commit() } }
    }
    /// Imlec yer degistirince, ekranin 0..1'i.
    var oynadi: (CGFloat, CGFloat) -> Void = { _, _ in }
    private var son: Int64 = -1

    func baslat(_ boyut: @escaping (CGSize) -> Void) {
        guard let k = layer as? AVSampleBufferDisplayLayer else { return }
        k.videoGravity = .resize
        let p = UIBezierPath()
        p.move(to: .zero)
        for (x, y) in [(0, 17), (4, 13.2), (6.6, 19), (9, 18), (6.4, 12.3), (12, 12)] as [(CGFloat, CGFloat)] { p.addLine(to: CGPoint(x: x, y: y)) }
        p.close()
        imlec.path = p.cgPath
        imlec.fillColor = UIColor.white.cgColor
        imlec.strokeColor = UIColor.black.cgColor
        imlec.isHidden = true
        layer.addSublayer(imlec)
        cozucu = Cozucu(k, boyut: boyut)
        baglanti = CADisplayLink(target: self, selector: #selector(kay))
        baglanti?.add(to: .main, forMode: .common)
    }

    func bitir() { baglanti?.invalidate(); baglanti = nil; cozucu?.bitir(); cozucu = nil }

    @objc private func kay() {
        let k = imlecVar ? cemo_imlec() : -1
        if k != son { son = k; if k >= 0 { oynadi(CGFloat(k >> 16) / 65535, CGFloat(k & 0xffff) / 65535) } }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        imlec.isHidden = k < 0
        if k >= 0 { imlec.position = CGPoint(x: CGFloat(k >> 16) / 65535 * bounds.width, y: CGFloat(k & 0xffff) / 65535 * bounds.height) }
        CATransaction.commit()
    }
}

struct Goruntu: UIViewRepresentable {
    var imlec: Bool
    var imlecBoyu: CGFloat = 1
    var oynadi: (CGFloat, CGFloat) -> Void
    var boyut: (CGSize) -> Void
    func makeUIView(context: Context) -> GoruntuUI { let v = GoruntuUI(); v.baslat(boyut); return v }
    func updateUIView(_ v: GoruntuUI, context: Context) { v.imlecVar = imlec; v.imlecBoyu = imlecBoyu; v.oynadi = oynadi }
    static func dismantleUIView(_ v: GoruntuUI, coordinator: ()) { v.bitir() }
}
