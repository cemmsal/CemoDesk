package com.cemodesk.mobil

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors

data class Satir(val kim: String, val yazi: String, val ben: Boolean)

data class Durum(
    val surum: Long = -1, val nesil: Int = 0, val hazir: Boolean = false, val asama: String = "bos", val neden: String = "", val ad: String = "", val kimlik: String = "",
    val oda: Boolean = false, val ekranlar: Int = 1, val ekran: Int = 0, val gizli: Boolean = false, val odadakiler: List<String> = emptyList(),
    val kalanDk: Int = 0, val sohbet: List<Satir> = emptyList(),
)

data class Olcum(val kare: Int = 0, val ms: Int = 0, val mbit: Float = 0f, val toplamMb: Int = 0, val dogrudan: Boolean = true)

/** Ekranlarin okudugu tek yer. Cekirdege giden her sey tek siradan gecer, arayuz beklemez. */
object Uyg {
    lateinit var kasa: Kasa
    private val sira = Executors.newSingleThreadExecutor()
    private val el by lazy { Handler(Looper.getMainLooper()) }
    private var ag: ConnectivityManager? = null

    var d by mutableStateOf(Durum())
    var olcum by mutableStateOf(Olcum())
    var arkadaslar by mutableStateOf(emptyList<Arkadas>())
    /** Su an izlenen ya da aranan kisi: ad listemdeki addir. */
    var kime by mutableStateOf("")
    var kapandi by mutableStateOf(false)
    var sekme by mutableIntStateOf(0)
    var takma by mutableStateOf("")
    /** 0 telefona uy, 1 acik, 2 koyu. */
    var tema by mutableIntStateOf(0)
    /** Arkadas listesi: 0 tumu, 1 favoriler. */
    var liste by mutableIntStateOf(0)
    /** Arka planda kac dakika sonra kapansin. */
    var sure by mutableIntStateOf(5)
    var tasarruf by mutableStateOf(true)
    /** PC'nin kalite sayisi: 4 en iyi, 2 720p, 3 540p. */
    var kalite by mutableIntStateOf(4)

    private var hedef = ""
    private var sifre = ""
    private var alta = 0L
    /// Her baglanti ve bitirmede artar; eskisinden kalan haber yenisine karismaz.
    private var nesil = 0
    private var kaliteElle = false
    private var pahali = false

    val cihaz: String get() = Build.MODEL ?: "telefon"

    fun baslat(ctx: Context) {
        if (::kasa.isInitialized) return
        kasa = Kasa(ctx.applicationContext)
        takma = kasa.takma
        tema = kasa.sayi("tema", 0); liste = kasa.sayi("liste", 0); sure = kasa.sayi("sure", 5); tasarruf = kasa.sayi("tasarruf", 1) == 1
        ag = ctx.getSystemService(ConnectivityManager::class.java)
        arkadaslar = kasa.arkadaslar()
        sira.execute { Cekirdek.hazirla(ctx.applicationContext); Cekirdek.kur(kasa.kimlik(), kasa.takma, cihaz) }
        ag?.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(n: android.net.Network) = emir(Cekirdek.AG_DEGISTI)
            override fun onCapabilitiesChanged(n: android.net.Network, c: NetworkCapabilities) { el.post { agTuru(!c.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) } }
        })
    }

    fun emir(n: Int, v: Int = 0) { sira.execute { Cekirdek.emir(n, v) } }

    fun takmaYaz(s: String) {
        takma = s.take(24); kasa.takma = takma
        val t = takma
        sira.execute { Cekirdek.kur(ByteArray(0), t, cihaz) }
    }

    fun ayarla(k: String, v: Int) {
        when (k) { "tema" -> tema = v; "liste" -> liste = v; "sure" -> sure = v; "tasarruf" -> tasarruf = v == 1 }
        kasa.sayiYaz(k, v)
    }

    fun izle(h: String, s: String, ad: String) {
        hedef = h; sifre = s; kime = ad; kapandi = false
        d = Durum(surum = d.surum, hazir = d.hazir, asama = "ariyor")
        pahali = ag?.isActiveNetworkMetered == true
        kaliteElle = false
        kalite = if (tasarruf && pahali) 3 else 4
        val q = kalite
        val n = ++nesil
        sira.execute { Cekirdek.emir(Cekirdek.KALITE, q); if (!Cekirdek.baglan(h, s, n)) el.post { if (n == nesil) d = d.copy(asama = "bitti", neden = "Numara 9 haneli olmalı.") } }
    }

    fun yeniden() = izle(hedef, sifre, kime)

    /// Izlerken Wi-Fi'dan mobil internete gecildi ya da dondu; elle secilen kaliteye dokunulmaz.
    private fun agTuru(p: Boolean) {
        if (p == pahali) return
        pahali = p
        if (tasarruf && bagli && !kaliteElle) { kalite = if (p) 3 else 4; emir(Cekirdek.KALITE, kalite) }
    }

    fun bitir() { nesil++; kapandi = false; d = d.copy(asama = "bos"); emir(Cekirdek.BITIR) }

    fun kaliteSec(q: Int) { kaliteElle = true; kalite = q; emir(Cekirdek.KALITE, q) }

    fun yaz(s: String) { sira.execute { Cekirdek.yaz(s) } }

    fun yildiz(a: Arkadas) { arkadaslar = arkadaslar.map { if (it.id == a.id) it.copy(favori = !it.favori) else it }; val l = arkadaslar; sira.execute { kasa.arkadaslar(l) } }
    fun sil(a: Arkadas) { arkadaslar = arkadaslar.filter { it.id != a.id }; val l = arkadaslar; sira.execute { kasa.arkadaslar(l) } }

    private val bagli get() = d.asama in listOf("ariyor", "onay", "izliyor", "kopuk")

    private val zaman = Runnable { if (alta != 0L && bagli) { nesil++; emir(Cekirdek.BITIR); d = d.copy(asama = "bos"); kapandi = true } }

    fun arkada() {
        if (!bagli) return
        alta = SystemClock.elapsedRealtime()
        emir(Cekirdek.DURAKLAT)
        el.postDelayed(zaman, sure * 60_000L)
    }

    fun onde() {
        el.removeCallbacks(zaman)
        val gecti = alta != 0L && SystemClock.elapsedRealtime() - alta >= sure * 60_000L
        if (gecti && bagli) zaman.run()
        alta = 0
        emir(Cekirdek.SURDUR)
    }

    /** Arka is parcaciginda: cekirdegin durumu degistikce ekrana tasir. */
    fun dinle(surum: Long): Long {
        val j = Cekirdek.durum(surum, 1000)
        if (j.isEmpty()) { Thread.sleep(50); return surum }
        val o = JSONObject(j)
        if (o.getLong("surum") == surum) return surum
        val y = Durum(
            o.getLong("surum"), o.getInt("nesil"), o.getBoolean("hazir"), o.getString("asama"), o.getString("neden"), o.getString("ad"), o.getString("kimlik"),
            o.getBoolean("oda"), o.getInt("ekranlar"), o.getInt("ekran"), o.getBoolean("gizli"), o.getJSONArray("odadakiler").let { a -> List(a.length()) { a.getString(it) } },
            o.getInt("kalan_dk"), o.getJSONArray("sohbet").let { a: JSONArray -> List(a.length()) { i -> a.getJSONObject(i).let { Satir(it.getString("kim"), it.getString("yazi"), it.getBoolean("ben")) } } },
        )
        el.post { yeni(y) }
        return y.surum
    }

    private fun yeni(y: Durum) {
        if (y.nesil != nesil) { d = d.copy(surum = y.surum, hazir = y.hazir); return }
        val once = d.asama
        d = y
        if (y.asama == "izliyor" && once != "izliyor") {
            if (y.oda) { kime = y.ad; return }
            val eski = arkadaslar.find { it.id == y.kimlik }
            // Ad degisse de listemdeki kalir: taniyan anahtardir, ad degil.
            val a = Arkadas(y.kimlik, eski?.ad ?: y.ad.substringBefore(" ("), sifre.ifEmpty { eski?.sifre ?: "" }, System.currentTimeMillis(), eski?.favori == true)
            kime = a.ad
            arkadaslar = listOf(a) + arkadaslar.filter { it.id != a.id }
            val l = arkadaslar
            sira.execute { kasa.arkadaslar(l) }
        }
    }

    private var onceKare = 0
    private var onceBayt = 0L
    private var onceAn = 0L

    /** Saniyede bir. */
    fun olc() {
        val o = JSONObject(Cekirdek.olcum())
        val (k, b, t) = Triple(o.optInt("kare"), o.optLong("bayt"), SystemClock.elapsedRealtime())
        val sn = (t - onceAn).coerceAtLeast(1) / 1000f
        val y = Olcum(((k - onceKare) / sn + .5f).toInt().coerceAtLeast(0), o.optInt("hazirlama") + o.optInt("yol"), (b - onceBayt) * 8 / sn / 1e6f, (b shr 20).toInt(), o.optBoolean("dogrudan"))
        onceKare = k; onceBayt = b; onceAn = t
        el.post { olcum = y }
    }
}
