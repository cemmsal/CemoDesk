package com.cemodesk.mobil

import android.content.pm.ActivityInfo
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class Ana : ComponentActivity() {
    private val izin = registerForActivityResult(ActivityResultContracts.RequestPermission()) { }

    /** Ilk izlemede bir kez sorulur: alta atinca cikan bildirim icin. */
    fun bildirimIzni() {
        if (Haber.izinVar(this) || Uyg.kasa.sayi("bildirim", 0) == 1) return
        Uyg.kasa.sayiYaz("bildirim", 1)
        if (android.os.Build.VERSION.SDK_INT >= 33) izin.launch(android.Manifest.permission.POST_NOTIFICATIONS)
    }

    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        Uyg.baslat(this)
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch(Dispatchers.IO) { var s = -1L; while (isActive) s = Uyg.dinle(s) }
                launch { val s = Ses(applicationContext).apply { start() }; try { awaitCancellation() } finally { s.dur = true; s.interrupt(); withContext(NonCancellable + Dispatchers.IO) { s.join(1000) } } }
                launch(Dispatchers.IO) { while (isActive) { if (Uyg.d.asama == "izliyor") Uyg.olc(); delay(1000) } }
            }
        }
        setContent { Uygulama(this) }
    }

    /** Son uygulamalar ekranindaki resimde arkadasinin ekrani ve mesajlar kalmasin; kendi aldigin ekran resmine karismaz. */
    override fun onPause() {
        super.onPause()
        if (android.os.Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(!Uyg.izliyor)
        else if (Uyg.izliyor) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    override fun onResume() {
        super.onResume()
        if (android.os.Build.VERSION.SDK_INT < 33) window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    override fun onStart() { super.onStart(); Uyg.onde() }

    override fun onWindowFocusChanged(hasFocus: Boolean) { super.onWindowFocusChanged(hasFocus); if (hasFocus) Uyg.panoBak() }

    override fun onStop() { super.onStop(); if (isFinishing) Uyg.bitir() else Uyg.arkada() }

    /** Izlerken ekran sonmez; menuler gizliyken telefonun cubuklari da gizlenir. */
    fun ekran(izliyor: Boolean, tam: Boolean) {
        if (android.os.Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(!izliyor)
        if (izliyor) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        WindowCompat.getInsetsController(window, window.decorView).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (tam) hide(WindowInsetsCompat.Type.systemBars()) else show(WindowInsetsCompat.Type.systemBars())
        }
    }

    fun simgeler(acik: Boolean) = WindowCompat.getInsetsController(window, window.decorView).run { isAppearanceLightStatusBars = acik; isAppearanceLightNavigationBars = acik }

    fun yon(yatay: Boolean?) {
        requestedOrientation = when (yatay) {
            true -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            false -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
            null -> ActivityInfo.SCREEN_ORIENTATION_FULL_USER
        }
    }
}
