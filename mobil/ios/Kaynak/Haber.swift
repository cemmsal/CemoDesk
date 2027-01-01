import UserNotifications

/// Alta atilinca "5 dakika icinde don" bildirimi; sure dolunca ayni bildirimin yerine "Bağlantı kapandı" gelir.
enum Haber {
    private static let no = "arka"
    private static var m: UNUserNotificationCenter { .current() }

    /// Ilk izlemede bir kez sorulur; iPhone ikinci kez zaten sormaz.
    static func izin() { m.requestAuthorization(options: [.alert, .sound]) { _, _ in } }

    static func bekliyor(_ kim: String, _ dk: Int, _ alta: Date) {
        let simdi = UNMutableNotificationContent(), son = UNMutableNotificationContent()
        simdi.title = kim.isEmpty ? "Bağlantın açık" : "\(kim) ekranına bağlısın"
        simdi.body = "\(dk) dakika içinde dönmezsen kapanır. Dönmek için dokun."
        son.title = "Bağlantı kapandı"
        son.body = kim.isEmpty ? "Pilin ve internetin boşa gitmesin diye bitirdim." : "\(kim) ekranını izlemen süre dolunca bitti."
        m.add(UNNotificationRequest(identifier: no, content: simdi, trigger: nil)) { _ in
            // Ekrana donus bu arada olduysa ya da yeni bir bekleyis basladiysa ikincisi kurulmaz.
            Task { @MainActor in
                guard Uyg.bu.alta == alta else { if Uyg.bu.alta == nil { sil() }; return }
                // Ayni kimlik: zamani gelince ilkinin yerine gecer.
                let kalan = max(1, Double(dk) * 60 + alta.timeIntervalSinceNow)
                try? await m.add(UNNotificationRequest(identifier: no, content: son, trigger: UNTimeIntervalNotificationTrigger(timeInterval: kalan, repeats: false)))
                // Eklenirken donulduyse kapanis bildirimi geride kalmasin.
                if Uyg.bu.alta == nil { sil() }
            }
        }
    }

    static func sil() {
        m.removePendingNotificationRequests(withIdentifiers: [no])
        m.removeDeliveredNotifications(withIdentifiers: [no])
    }
}
