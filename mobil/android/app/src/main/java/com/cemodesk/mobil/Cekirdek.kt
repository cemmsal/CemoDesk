package com.cemodesk.mobil

import android.content.Context
import java.nio.ByteBuffer

/** Rust cekirdegi (mobil/cekirdek). Baglanti, onay ve sifre kurallari PC programiyla ayni koddur. */
object Cekirdek {
    init { System.loadLibrary("cemo_cekirdek") }

    const val BITIR = 0
    const val YENI_COZUCU = 1
    const val DURAKLAT = 2
    const val SURDUR = 3
    const val EKRAN = 4
    const val KALITE = 5
    const val AG_DEGISTI = 6
    const val SES = 7
    const val DUZEY = 8
    const val CEVAP = 9

    external fun hazirla(ctx: Context)
    external fun yeniAnahtar(): ByteArray?
    external fun kur(anahtar: ByteArray, takma: String, cihaz: String): Boolean
    external fun baglan(hedef: String, sifre: String, nesil: Int): Boolean
    external fun durum(surum: Long, ms: Int): String
    external fun kare(tampon: ByteBuffer, ms: Int): Long
    external fun ses(tampon: ByteBuffer): Boolean
    external fun cozuldu(seq: Long): Boolean
    external fun imlec(): Long
    external fun olcum(): String
    external fun yaz(s: String)
    external fun emir(n: Int, deger: Int)
}
