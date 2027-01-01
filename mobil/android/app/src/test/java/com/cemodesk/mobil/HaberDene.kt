package com.cemodesk.mobil

import android.Manifest
import android.app.AlarmManager
import android.app.Application
import android.app.NotificationManager
import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** Eski alarm ve eski dugme yeni bekleyise dokunamaz; donunce iz kalmaz. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class HaberDene {
    private val c: Application = RuntimeEnvironment.getApplication()
    private val alarm = shadowOf(c.getSystemService(AlarmManager::class.java))
    private val bildirim = shadowOf(c.getSystemService(NotificationManager::class.java))
    private fun olay(): Intent = shadowOf(alarm.scheduledAlarms.single().operation).savedIntent

    @Test fun eskiOlayGecersiz() {
        shadowOf(c).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        Haber.bekliyor(c, "Mert", 5)
        val eski = olay()
        assertTrue(Haber.gecerli(c, eski))
        assertEquals("Mert ekranına bağlısın", shadowOf(bildirim.allNotifications.single()).contentTitle)
        org.robolectric.shadows.ShadowSystemClock.advanceBy(java.time.Duration.ofSeconds(20))
        Haber.bekliyor(c, "Deniz", 5)
        val yeni = olay() // onceki alarm iptal edildi
        assertFalse(Haber.gecerli(c, eski))
        assertTrue(Haber.gecerli(c, yeni))

        Olay().onReceive(c, eski)
        assertEquals("Deniz ekranına bağlısın", shadowOf(bildirim.allNotifications.single()).contentTitle)
        Haber.sil(c)
        assertTrue(alarm.scheduledAlarms.isEmpty() && bildirim.allNotifications.isEmpty())
        Olay().onReceive(c, yeni)
        assertTrue("donulmusken kapandi dendi", bildirim.allNotifications.isEmpty())
    }

    @Test fun uygulamaOldurulduyse() {
        shadowOf(c).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        Haber.bekliyor(c, "Mert", 1)
        Olay().onReceive(c, olay())
        assertEquals("Bağlantı kapandı", shadowOf(bildirim.allNotifications.single()).contentTitle)
        assertTrue(alarm.scheduledAlarms.isEmpty())
    }

    @Test fun izinYoksa() {
        Haber.bekliyor(c, "Mert", 5)
        assertTrue(bildirim.allNotifications.isEmpty() && alarm.scheduledAlarms.size == 1)
        Haber.sil(c)
    }
}
