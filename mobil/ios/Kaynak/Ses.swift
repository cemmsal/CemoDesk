import AVFoundation

/// Bilgisayarin sesini calar. Muzik calan baska uygulamayi susturmaz; kulaklik cikinca ses kapanir.
final class Hoparlor: @unchecked Sendable {
    static let bu = Hoparlor()
    private let sira = DispatchQueue(label: "ses", qos: .userInitiated)
    private var motor: AVAudioEngine?
    private var istenen = false
    /// Basarisiz acilistan sonraki tek deneme.
    private var tekrar: DispatchWorkItem?

    private init() {
        let n = NotificationCenter.default
        n.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: nil) { [self] b in
            // Telefon gorusmesi bitti: izleme suruyorsa ses geri gelir.
            if b.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt == AVAudioSession.InterruptionType.ended.rawValue { yenile() }
        }
        n.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: nil) { b in
            if b.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue {
                Task { @MainActor in if Uyg.bu.izliyor { Uyg.bu.sesAcik = false } }
            }
        }
        n.addObserver(forName: .AVAudioEngineConfigurationChange, object: nil, queue: nil) { [self] _ in yenile() }
        n.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: nil) { [self] _ in yenile() }
    }

    func ac(_ b: Bool) { sira.async { [self] in
        if b { istenen = true; if motor == nil { kur() } } else if istenen { istenen = false; kapat() }
    } }
    private func yenile() { sira.async { [self] in if istenen { kapat(false); kur() } } }

    private func kapat(_ oturum: Bool = true) {
        tekrar?.cancel(); tekrar = nil
        motor?.stop(); motor = nil
        if oturum { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
    }

    private func kur() {
        tekrar?.cancel(); tekrar = nil
        let o = AVAudioSession.sharedInstance()
        guard let ham = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 48_000, channels: 2, interleaved: true),
              let duz = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2) else { return }
        let m = AVAudioEngine()
        let k = AVAudioSourceNode(format: ham) { sessiz, _, n, liste in
            guard let p = UnsafeMutableAudioBufferListPointer(liste).first?.mData else { return noErr }
            if !cemo_ses(p.assumingMemoryBound(to: Int16.self), Int32(n)) { sessiz.pointee = true }
            return noErr
        }
        do {
            try o.setCategory(.playback, mode: .moviePlayback, options: .mixWithOthers)
            try o.setPreferredSampleRate(48_000)
            try o.setPreferredIOBufferDuration(0.01)
            try o.setActive(true)
            m.attach(k)
            m.connect(k, to: m.mainMixerNode, format: duz)
            try m.start()
            motor = m
        } catch {
            NSLog("CEMO ses acilamadi: %@", "\(error)")
            // Gecici olabilir (gorusme suruyor): biraz sonra yeniden denenir.
            let t = DispatchWorkItem { [self] in if istenen, motor == nil { kur() } }
            tekrar = t
            sira.asyncAfter(deadline: .now() + 2, execute: t)
        }
    }
}
