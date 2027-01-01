package com.cemodesk.mobil

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Process
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Bilgisayarin sesini calar. Bir sure ses gelmezse hoparlor birakilir, pil harcanmaz. */
class Ses(private val ctx: Context) : Thread("ses") {
    @Volatile var dur = false

    /** Kulaklik cikinca ses birden hoparlorden duyulmasin. */
    private val kulaklik = object : BroadcastReceiver() { override fun onReceive(c: Context, i: Intent) { Uyg.sesAc(false) } }

    override fun run() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        // 10 ms, stereo, 16 bit
        val t = ByteBuffer.allocateDirect(480 * 4).order(ByteOrder.nativeOrder())
        var cikis: AudioTrack? = null
        var sessiz = 0
        ctx.registerReceiver(kulaklik, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
        // Ekran hizla kapanip acilirsa eskisi bitmeden yenisi calmaya baslamaz.
        try { synchronized(TEK) {
            while (!dur) try {
                val var_ = Uyg.izliyor && Uyg.sesVar && Cekirdek.ses(t)
                if (!var_) {
                    if (cikis == null || ++sessiz > 200) { cikis?.release(); cikis = null; sleep(15); continue }
                    for (i in 0 until t.capacity() step 8) t.putLong(i, 0)
                } else sessiz = 0
                val c = cikis ?: ac().also { cikis = it }
                t.rewind()
                // Kulaklik takilip cikinca yol degisebilir; yeniden acilir.
                if (c.write(t, t.capacity(), AudioTrack.WRITE_BLOCKING) < 0) { c.release(); cikis = null; sleep(50) }
            } catch (e: RuntimeException) {
                // Gecici olabilir (baska uygulama sesi tutuyor): biraz sonra yeniden denenir.
                android.util.Log.w("CEMO", "ses acilamadi", e)
                cikis?.release(); cikis = null
                sleep(1000)
            }
        } } catch (_: InterruptedException) {
        } finally {
            cikis?.release()
            ctx.unregisterReceiver(kulaklik)
        }
    }

    private companion object { val TEK = Any() }

    private fun ac(): AudioTrack {
        val b = AudioFormat.Builder().setSampleRate(48_000).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build()
        val en = AudioTrack.getMinBufferSize(48_000, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT)
        return AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build())
            .setAudioFormat(b).setBufferSizeInBytes(maxOf(en, 480 * 4 * 4)).setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY).build()
            .also { try { it.play() } catch (e: RuntimeException) { it.release(); throw e } }
    }
}
