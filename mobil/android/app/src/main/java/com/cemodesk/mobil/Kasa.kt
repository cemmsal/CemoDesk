package com.cemodesk.mobil

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

data class Arkadas(val id: String, val ad: String, val sifre: String, val son: Long, val favori: Boolean = false)

/** Kimlik ve sifreler, telefonun guvenlik cipindeki bir anahtarla sifrelenmis durur. */
class Kasa(ctx: Context) {
    private val d = ctx.getSharedPreferences("kasa", Context.MODE_PRIVATE)

    private fun anahtar(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(AD, null) as? SecretKey)?.let { return it }
        val u = KeyGenParameterSpec.Builder(AD, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply { init(u) }.generateKey()
    }

    /** Donen: gercekten yazildi mi. Guvenlik cipi gecici olarak calismayabilir. */
    private fun koy(k: String, v: ByteArray): Boolean = runCatching {
        val c = Cipher.getInstance(MOD).apply { init(Cipher.ENCRYPT_MODE, anahtar()); updateAAD(k.toByteArray()) }
        d.edit().putString(k, Base64.encodeToString(c.iv + c.doFinal(v), Base64.NO_WRAP)).commit()
    }.getOrDefault(false)

    private fun oku(k: String): ByteArray? {
        val b = Base64.decode(d.getString(k, null) ?: return null, Base64.NO_WRAP)
        val c = Cipher.getInstance(MOD).apply { init(Cipher.DECRYPT_MODE, anahtar(), GCMParameterSpec(128, b, 0, 12)); updateAAD(k.toByteArray()) }
        return c.doFinal(b, 12, b.size - 12)
    }

    /** Telefonun kimligi: karsi taraf seni bundan tanir. Gecici bir okuma hatasinda eskisi ezilmez. */
    fun kimlik(): ByteArray {
        repeat(3) { i ->
            if (i > 0) Thread.sleep(200)
            val r = runCatching { oku("kimlik") }
            r.getOrNull()?.let { if (it.size == 32) return it }
            // Hic yok ya da bu telefonun anahtariyla acilmasi artik mumkun degil: yenisi, arkadaslar yeniden onaylar.
            if (r.isSuccess || r.exceptionOrNull() is javax.crypto.AEADBadTagException) return Cekirdek.yeniAnahtar()!!.also { koy("kimlik", it) }
        }
        return Cekirdek.yeniAnahtar()!!
    }

    /** null: su an okunamadi. Bos liste sanilip eskisinin ustune yazilmamali. */
    fun arkadaslar(): List<Arkadas>? = runCatching {
        val b = runCatching { oku("arkadaslar") }
        // Bu telefonun anahtariyla acilmasi artik mumkun degilse bastan baslanir.
        b.exceptionOrNull()?.let { return if (it is javax.crypto.AEADBadTagException) emptyList() else null }
        val a = JSONArray(String(b.getOrNull() ?: return emptyList()))
        List(a.length()) { i -> a.getJSONObject(i).let { Arkadas(it.getString("id"), it.getString("ad"), it.optString("sifre"), it.optLong("son"), it.optBoolean("favori")) } }
    }.getOrNull()

    fun arkadaslar(l: List<Arkadas>): Boolean {
        val a = JSONArray()
        l.forEach { a.put(JSONObject().put("id", it.id).put("ad", it.ad).put("sifre", it.sifre).put("son", it.son).put("favori", it.favori)) }
        return koy("arkadaslar", a.toString().toByteArray())
    }

    fun sayi(k: String, yoksa: Int) = d.getInt(k, yoksa)
    fun sayiYaz(k: String, v: Int) = d.edit().putInt(k, v).apply()
    var takma: String
        get() = d.getString("takma", "") ?: ""
        set(v) = d.edit().putString("takma", v).apply()

    private companion object { const val AD = "cemodesk"; const val MOD = "AES/GCM/NoPadding" }
}
