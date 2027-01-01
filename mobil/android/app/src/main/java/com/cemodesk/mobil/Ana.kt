package com.cemodesk.mobil

import android.content.pm.ActivityInfo
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class Ana : ComponentActivity() {
    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        Uyg.baslat(this)
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch(Dispatchers.IO) { var s = -1L; while (isActive) s = Uyg.dinle(s) }
                launch(Dispatchers.IO) { while (isActive) { if (Uyg.d.asama == "izliyor") Uyg.olc(); delay(1000) } }
            }
        }
        setContent { Uygulama(this) }
    }

    override fun onStart() { super.onStart(); Uyg.onde() }

    override fun onStop() { super.onStop(); if (isFinishing) Uyg.bitir() else Uyg.arkada() }

    /** Izlerken ekran sonmez; menuler gizliyken telefonun cubuklari da gizlenir. */
    fun ekran(izliyor: Boolean, tam: Boolean) {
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
