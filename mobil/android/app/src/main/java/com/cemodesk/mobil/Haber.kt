package com.cemodesk.mobil

import android.Manifest
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.SystemClock

/**
 * Alta atilinca "5 dakika icinde don" bildirimi, sure dolunca "Bağlantı kapandı".
 * Her bekleyisin son ani (telefon acildigindan beri, ms) ayni zamanda onun kimligidir: gec gelen eski alarm ya da
 * eski dugme yeni baglantiya dokunamaz. Kayit diskte durur, telefon uygulamayi oldurse de alarm dogru calisir.
 */
object Haber {
    private const val KANAL = "arka"
    private const val NO = 1
    const val KES = "com.cemodesk.mobil.KES"
    const val SON = "com.cemodesk.mobil.SON"

    fun izinVar(c: Context) = Build.VERSION.SDK_INT < 33 || c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun yon(c: Context) = c.getSystemService(NotificationManager::class.java)
    private fun alarm(c: Context) = c.getSystemService(AlarmManager::class.java)
    private fun kayit(c: Context) = c.getSharedPreferences("haber", Context.MODE_PRIVATE)
    private fun yayin(c: Context, is_: String, kim: String, son: Long) =
        PendingIntent.getBroadcast(c, 0, Intent(c, Olay::class.java).setAction(is_).setData(Uri.parse("cemodesk:$son")).putExtra("kim", kim).putExtra("son", son), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    /** Bu olay su anki bekleyise mi ait? */
    fun gecerli(c: Context, i: Intent) = i.getLongExtra("son", 0).let { it != 0L && it == kayit(c).getLong("son", 0) }

    private fun kur(c: Context, baslik: String, yazi: String): Notification.Builder {
        yon(c).createNotificationChannel(NotificationChannel(KANAL, "Arka planda izleme", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) })
        val ac = PendingIntent.getActivity(c, 0, Intent(c, Ana::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE)
        // Kilit ekraninda kimin izlendigi gorunmez.
        return Notification.Builder(c, KANAL).setSmallIcon(R.drawable.bildirim).setContentTitle(baslik).setContentText(yazi).setContentIntent(ac).setAutoCancel(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(Notification.Builder(c, KANAL).setSmallIcon(R.drawable.bildirim).setContentTitle("CemoDesk").build())
    }

    fun bekliyor(c: Context, kim: String, dk: Int) {
        sil(c)
        val ms = dk * 60_000L
        val son = SystemClock.elapsedRealtime() + ms
        kayit(c).edit().putLong("son", son).apply()
        alarm(c).setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, son, yayin(c, SON, kim, son))
        if (!izinVar(c)) return
        yon(c).notify(NO, kur(c, if (kim.isEmpty()) "Bağlantın açık" else "$kim ekranına bağlısın", "$dk dakika içinde dönmezsen kapanır. Dönmek için dokun.")
            .setWhen(System.currentTimeMillis() + ms).setShowWhen(true).setUsesChronometer(true).setChronometerCountDown(true)
            .addAction(Notification.Action.Builder(null, "Bağlantıyı kes", yayin(c, KES, kim, son)).build()).build())
    }

    fun bitti(c: Context, kim: String) {
        sil(c)
        if (izinVar(c)) yon(c).notify(NO, kur(c, "Bağlantı kapandı", if (kim.isEmpty()) "Pilin ve internetin boşa gitmesin diye bitirdim." else "$kim ekranını izlemen süre dolunca bitti.").build())
    }

    fun sil(c: Context) {
        val son = kayit(c).getLong("son", 0)
        if (son != 0L) { alarm(c).cancel(yayin(c, SON, "", son)); kayit(c).edit().remove("son").apply() }
        yon(c).cancel(NO)
    }
}

/** Yalnizca kendi bildirimimiz ve kendi alarmimiz cagirir (disariya kapali). */
class Olay : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        if (!Haber.gecerli(c, i)) return
        when (i.action) {
            Haber.KES -> { Uyg.arkadaKes(); Haber.sil(c) }
            // Telefon uygulamayi tamamen kapattiysa da bildirim dogruyu soylesin.
            Haber.SON -> { Uyg.sureDoldu(); Haber.bitti(c, i.getStringExtra("kim").orEmpty()) }
        }
    }
}
