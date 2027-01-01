package com.cemodesk.mobil

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Process
import android.view.Surface
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** H.264'u telefonun video cipinde acar ve dogrudan ekrana verir. Biri besler, biri gosterir; ikisi birbirini beklemez. */
class Cozucu(private val yuzey: Surface, private val boyut: (Int, Int) -> Unit) {
    @Volatile private var dur = false
    private val ana = thread(name = "cozucu") {
        var hata = 0
        while (!dur) {
            val t = System.nanoTime()
            runCatching { oturum() }
            if (System.nanoTime() - t > 5_000_000_000) hata = 0
            if (!dur) Thread.sleep(minOf(200L * ++hata, 2000L))
        }
    }

    fun bitir() { dur = true; ana.join(1500) }

    private fun oturum() {
        val c = MediaCodec.createDecoderByType("video/avc")
        var besle: Thread? = null
        val bozuk = AtomicBoolean()
        try {
            val yetenek = c.codecInfo.getCapabilitiesForType("video/avc")
            val f = MediaFormat.createVideoFormat("video/avc", 1920, 1080).apply {
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 4 shl 20)
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                // PC rengi boyle sikistirir; yazmazsak telefon tonlari yanlis tahmin eder.
                setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT601_NTSC)
                setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
                setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
                if (yetenek.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_AdaptivePlayback)) {
                    setInteger(MediaFormat.KEY_MAX_WIDTH, 1920); setInteger(MediaFormat.KEY_MAX_HEIGHT, 1088)
                }
                if (Build.VERSION.SDK_INT >= 30 && yetenek.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)) {
                    setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
            }
            c.configure(f, yuzey, null, 0)
            c.start()
            Cekirdek.emir(Cekirdek.YENI_COZUCU, 0)
            besle = thread(name = "besleyici") {
                Process.setThreadPriority(Process.THREAD_PRIORITY_DISPLAY)
                runCatching {
                    while (!dur && !bozuk.get()) {
                        val i = c.dequeueInputBuffer(100_000)
                        if (i < 0) continue
                        val b = c.getInputBuffer(i)!!
                        var r = -1L
                        while (r == -1L && !dur && !bozuk.get()) r = Cekirdek.kare(b, 100)
                        if (r >= 0) c.queueInputBuffer(i, 0, (r and 0xffffff).toInt(), (r shr 24) * 1000, 0)
                        else { c.queueInputBuffer(i, 0, 0, 0, 0); if (r == -2L) Cekirdek.emir(Cekirdek.YENI_COZUCU, 0) }
                    }
                }.onFailure { bozuk.set(true) }
            }
            Process.setThreadPriority(Process.THREAD_PRIORITY_DISPLAY)
            val b = MediaCodec.BufferInfo()
            while (!dur && !bozuk.get()) {
                var i = c.dequeueOutputBuffer(b, 50_000)
                if (i == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) bicim(c.outputFormat)
                if (i < 0) continue
                var goster = Cekirdek.cozuldu(b.presentationTimeUs / 1000)
                // Birikmisse yalnizca en yenisi gosterilir: gecikme buyumez.
                while (true) {
                    val y = c.dequeueOutputBuffer(b, 0)
                    if (y == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) { bicim(c.outputFormat); continue }
                    if (y < 0) break
                    c.releaseOutputBuffer(i, false)
                    i = y
                    goster = Cekirdek.cozuldu(b.presentationTimeUs / 1000)
                }
                c.releaseOutputBuffer(i, goster)
            }
        } finally {
            // Besleyici tamponu birakmadan cozucu kapatilmaz; en gec 0,2 saniyede cikar.
            bozuk.set(true)
            besle?.join()
            runCatching { c.stop() }
            c.release()
        }
    }

    private fun bicim(o: MediaFormat) {
        val kes = o.containsKey("crop-right") && o.containsKey("crop-bottom")
        val w = if (kes) o.getInteger("crop-right") - o.getInteger("crop-left") + 1 else o.getInteger(MediaFormat.KEY_WIDTH)
        val h = if (kes) o.getInteger("crop-bottom") - o.getInteger("crop-top") + 1 else o.getInteger(MediaFormat.KEY_HEIGHT)
        if (w > 0 && h > 0) boyut(w, h)
    }
}
