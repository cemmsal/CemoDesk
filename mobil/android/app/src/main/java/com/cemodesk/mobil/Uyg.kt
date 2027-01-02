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

/** `an`: geldigi an, 1970'ten beri saniye. */
data class Satir(val kim: String, val yazi: String, val ben: Boolean, val an: Long = 0) {
    private fun yaz(b: String) = java.text.SimpleDateFormat(b, java.util.Locale.forLanguageTag("tr-TR")).format(java.util.Date(an * 1000))
    val saat: String get() = yaz("HH:mm")
    val gun: String get() = yaz("d MMMM yyyy")
}

data class Durum(
    val surum: Long = -1, val nesil: Int = 0, val hazir: Boolean = false, val asama: String = "bos", val neden: String = "", val ad: String = "", val kimlik: String = "",
    val oda: Boolean = false, val ekranlar: Int = 1, val ekran: Int = 0, val gizli: Boolean = false, val ses: Boolean = false, val odadakiler: List<String> = emptyList(),
    val kalanDk: Int = 0, val sohbet: List<Satir> = emptyList(),
    val kontrol: Boolean = false, val istenir: Boolean = false, val istek: String = "", val yazar: Boolean = false, val tutulan: Int = 0, val pano: Boolean = false, val panoNo: Int = 0, val titre: Int = 0, val engel: Int = 0,
)

data class Olcum(val kare: Int = 0, val ms: Int = 0, val mbit: Float = 0f, val toplamMb: Int = 0, val dogrudan: Boolean = true)

/** Ekranlarin okudugu tek yer. Cekirdege giden her sey tek siradan gecer, arayuz beklemez. */
object Uyg {
    lateinit var kasa: Kasa
    private lateinit var ctx: Context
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
    /** Bilgisayarin sesi: acik mi, yuzde kac. */
    var sesAcik by mutableStateOf(true)
    var duzey by mutableIntStateOf(100)

    /** Kontrol ekrani acik mi; ustte kisa sure gorunen bilgi. */
    var kontrolde by mutableStateOf(false)
        internal set
    var bilgi by mutableStateOf("")
        private set
    /** 1: ekranin tamami fare yuzeyidir, 0: dokunulan yere tiklar. */
    var yuzey by mutableIntStateOf(1)
    /** Dikeyde goruntunun altinda ayri fare kutusu ve tik dugmeleri dursun mu. */
    var kutu by mutableStateOf(false)
    /** Hareketleri anlatan yazi gorunsun mu. */
    var rehber by mutableStateOf(true)
    /** Her "Hareketleri goster"de artar: yazi zaten acikken de bastan baslasin. */
    var goster by mutableIntStateOf(0)
    /** Baska uygulamada yeni bir yazi kopyalanip donuldu: klavyenin ustunde hemen gorunsun. */
    var taze by mutableStateOf(false)
    private var panoAni = -1L
    /** Arkadasi cekince ne olacagini anlatan satir; ilk cekisten sonra cikmaz. */
    var ipucu by mutableStateOf(true)

    /** Fare ve tuslar sira beklemez. Denemeler bunlari degistirip neyin gonderildigine bakar. */
    internal var komut: (Int, Int) -> Unit = { n, v -> Cekirdek.emir(n, v) }
    internal var metin: (String) -> Unit = { Cekirdek.metin(it) }
    internal var yapistir: (String) -> Unit = { Cekirdek.yapistir(it) }
    internal var dokun: (Boolean, Int, Int, Float, Float, Float, Float, Float, Float, Boolean, Long) -> Long = { f, tur, no, x, y, sx, sy, en, boy, yakin, t -> Cekirdek.dokun(f, tur, no, x, y, sx, sy, en, boy, yakin, t) }
    internal var imlec: () -> Long = { Cekirdek.imlec() }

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
        this.ctx = ctx.applicationContext
        takma = kasa.takma
        tema = kasa.sayi("tema", 0); liste = kasa.sayi("liste", 0); sure = kasa.sayi("sure", 5); tasarruf = kasa.sayi("tasarruf", 1) == 1
        sesAcik = kasa.sayi("ses", 1) == 1; duzey = kasa.sayi("duzey", 100)
        yuzey = kasa.sayi("yuzey", 1); kutu = kasa.sayi("kutu", 0) == 1; rehber = kasa.sayi("rehber", 1) == 1; ipucu = kasa.sayi("ipucu", 1) == 1
        ag = ctx.getSystemService(ConnectivityManager::class.java)
        oku()
        sira.execute { Cekirdek.hazirla(ctx.applicationContext); Cekirdek.kur(kasa.kimlik(), kasa.takma, cihaz) }
        emir(Cekirdek.SES, if (sesAcik) 1 else 0); emir(Cekirdek.DUZEY, duzey)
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
        when (k) { "tema" -> tema = v; "liste" -> liste = v; "sure" -> sure = v; "tasarruf" -> tasarruf = v == 1; "yuzey" -> yuzey = v; "kutu" -> kutu = v == 1; "rehber" -> rehber = v == 1; "ipucu" -> ipucu = v == 1 }
        if (::kasa.isInitialized) kasa.sayiYaz(k, v)
    }

    /** Yazilip henuz gonderilmemis mesaj: telefon cevrilince kaybolmasin. */
    var taslak by mutableStateOf("")

    fun izle(h: String, s: String, ad: String) {
        if (h != hedef) taslak = ""
        hedef = h; sifre = s; kime = ad; kapandi = false; kontrolde = false; bilgi = ""
        d = Durum(surum = d.surum, hazir = d.hazir, asama = "ariyor")
        pahali = ag?.isActiveNetworkMetered == true
        kaliteElle = false
        kalite = if (tasarruf && pahali) 3 else 4
        val q = kalite
        val n = ++nesil
        sira.execute { Cekirdek.emir(Cekirdek.KALITE, q); if (!Cekirdek.baglan(h, s, n)) el.post { if (n == nesil) d = d.copy(asama = "bitti", neden = "Numara eksik ya da yanlış.") } }
    }

    fun yeniden() = izle(hedef, sifre, kime)

    /// Izlerken Wi-Fi'dan mobil internete gecildi ya da dondu; elle secilen kaliteye dokunulmaz.
    private fun agTuru(p: Boolean) {
        if (p == pahali) return
        pahali = p
        if (tasarruf && bagli && !kaliteElle) { kalite = if (p) 3 else 4; emir(Cekirdek.KALITE, kalite) }
    }

    fun bitir() { nesil++; kapandi = false; d = d.copy(asama = "bos"); emir(Cekirdek.BITIR) }

    val sesVar get() = sesAcik && d.ses && duzey > 0
    fun sesAc(b: Boolean) { sesAcik = b; kasa.sayiYaz("ses", if (b) 1 else 0); emir(Cekirdek.SES, if (b) 1 else 0) }
    fun sesDuzeyi(v: Int) { duzey = v.coerceIn(0, 100); kasa.sayiYaz("duzey", duzey); emir(Cekirdek.DUZEY, duzey); if (!sesAcik && duzey > 0) sesAc(true) }

    /** "Bu kisi mi?" sorusunun cevabi; sifre ancak "evet"ten sonra gider. */
    fun cevapla(evet: Boolean) { if (evet) { val n = d.nesil; d = d.copy(asama = "ariyor"); emir(Cekirdek.CEVAP, n) } else bitir() }

    fun kontrolEt() {
        kontrolde = true
        komut(Cekirdek.KONTROLDE, 1)
        if (!d.kontrol && d.istenir && d.istek != "bekliyor") { d = d.copy(istek = "bekliyor"); komut(Cekirdek.KONTROL_ISTE, 0) }
    }
    fun izlemeyeDon() { kontrolde = false; soyle(""); komut(Cekirdek.KONTROLDE, 0) }

    private val sus = Runnable { bilgi = "" }
    fun soyle(s: String, ms: Long = 2200) { bilgi = s; el.removeCallbacks(sus); if (s.isNotEmpty()) el.postDelayed(sus, ms) }

    /** Bilgisayarda secili yaziyi bu telefonun panosuna getirir. */
    fun telefonaKopyala() {
        if (!d.pano) return soyle("Ortak pano kapalı. Bilgisayarda CemoDesk'ten açılabilir.", 4000)
        val n = d.panoNo
        komut(Cekirdek.KOPYALA, 0)
        el.postDelayed({ if (d.panoNo == n && kontrolde) soyle("Bilgisayarda seçili yazı bulunamadı", 3000) }, 2500)
    }
    /** Yazinin kendisi okunmaz, yalnizca ne zaman kopyalandigina bakilir. Pencere one gelince cagrilir. */
    fun panoBak() {
        val p = runCatching { ctx.getSystemService(android.content.ClipboardManager::class.java).primaryClipDescription }.getOrNull()
        if (p == null) { taze = false; panoAni = 0; return }
        if (p.timestamp == panoAni) return
        // Uygulama acilmadan once kopyalanan eskidir, onerilmez.
        taze = panoAni >= 0 && p.label != "CemoDesk" && (p.hasMimeType("text/*"))
        panoAni = p.timestamp
    }
    private fun panoGeldi() {
        val s = Cekirdek.panoAl()
        if (s.isEmpty() || !kontrolde) return
        runCatching { ctx.getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText("CemoDesk", s)) }
            .onSuccess { soyle("Seçili yazı telefonuna kopyalandı") }.onFailure { soyle("Yazı telefona sığmadı") }
    }

    fun kaliteSec(q: Int) { kaliteElle = true; kalite = q; emir(Cekirdek.KALITE, q) }

    fun yaz(s: String) { sira.execute { Cekirdek.yaz(s) } }

    private var okundu = false
    /** Gecici bir hatada liste okunamadiysa sonra yeniden denenir; okunana kadar eskisinin ustune yazilmaz. */
    private fun oku() {
        if (okundu) return
        val l = kasa.arkadaslar() ?: return
        okundu = true
        // Bu arada baglanilan kisinin eski adi, sifresi ve yildizi kaybolmasin.
        val yeni = arkadaslar.map { a -> l.find { it.id == a.id }?.let { a.copy(ad = it.ad, sifre = a.sifre.ifEmpty { it.sifre }, favori = a.favori || it.favori) } ?: a }
        arkadaslar = yeni + l.filter { e -> yeni.none { it.id == e.id } }
    }
    /** Yazilamayan liste: uygulama one gelince yeniden denenir. */
    @Volatile private var bekleyen = false
    private fun kaydet() {
        oku()
        bekleyen = true
        if (okundu) { val l = arkadaslar; sira.execute { bekleyen = !kasa.arkadaslar(l) } }
    }

    fun yildiz(a: Arkadas) { arkadaslar = arkadaslar.map { if (it.id == a.id) it.copy(favori = !it.favori) else it }; kaydet() }
    fun sil(a: Arkadas) { arkadaslar = arkadaslar.filter { it.id != a.id }; kaydet() }

    private val bagli get() = d.asama in listOf("ariyor", "soru", "onay", "izliyor", "kopuk")

    val izliyor get() = d.asama == "izliyor" || d.asama == "kopuk"

    private val zaman = Runnable { if (alta != 0L && SystemClock.elapsedRealtime() - alta >= sure * 60_000L) { sureDoldu(); if (sure > 0) Haber.bitti(ctx, kime) } }

    /** Alarm ya da zamanlayici: hangisi once gelirse. */
    fun sureDoldu() {
        el.removeCallbacks(zaman)
        if (alta == 0L) return
        alta = 0
        // Cekirdek sureyi kendi doldurduysa durum "bitti"dir; ikisinde de ayni ekran cikar.
        if (bagli || d.asama == "bitti") { nesil++; emir(Cekirdek.BITIR); d = d.copy(asama = "bos"); kapandi = true }
    }

    /** Bildirimdeki "Bağlantıyı kes". */
    fun arkadaKes() { el.removeCallbacks(zaman); if (alta != 0L) { alta = 0; if (bagli) bitir() } }

    fun arkada() {
        if (!bagli || alta != 0L) return
        alta = SystemClock.elapsedRealtime()
        el.removeCallbacks(zaman)
        if (sure == 0) return sureDoldu()
        emir(Cekirdek.DURAKLAT, sure * 60)
        Haber.bekliyor(ctx, kime, sure)
        el.postDelayed(zaman, sure * 60_000L)
    }

    fun onde() {
        el.removeCallbacks(zaman)
        Haber.sil(ctx)
        if (bekleyen) kaydet() else oku()
        if (alta != 0L && SystemClock.elapsedRealtime() - alta >= sure * 60_000L) sureDoldu()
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
            o.getBoolean("oda"), o.getInt("ekranlar"), o.getInt("ekran"), o.getBoolean("gizli"), o.getBoolean("ses"), o.getJSONArray("odadakiler").let { a -> List(a.length()) { a.getString(it) } },
            o.getInt("kalan_dk"), o.getJSONArray("sohbet").let { a: JSONArray -> List(a.length()) { i -> a.getJSONObject(i).let { Satir(it.getString("kim"), it.getString("yazi"), it.getBoolean("ben"), it.getLong("an")) } } },
            o.getBoolean("kontrol"), o.getBoolean("istenir"), o.getString("istek"), o.getBoolean("yazar"), o.getInt("tutulan"), o.getBoolean("pano"), o.getInt("pano_no"), o.getInt("titre"), o.getInt("engel"),
        )
        el.post { yeni(y) }
        return y.surum
    }

    private fun yeni(y: Durum) {
        if (y.nesil != nesil) { d = d.copy(surum = y.surum, hazir = y.hazir); return }
        val once = d.asama
        // Yazilan sifre listemdeki bu kisinin (ad degil, anahtar ayni) kayitli sifresiyse sormaya gerek yok.
        if (y.asama == "soru" && arkadaslar.any { it.id == y.kimlik && it.sifre == sifre }) { d = y.copy(asama = "ariyor"); if (onayli != nesil) { onayli = nesil; emir(Cekirdek.CEVAP, nesil) }; return }
        val (eskiPano, izin) = d.panoNo to d.kontrol
        d = y
        if (y.panoNo != eskiPano && y.panoNo > 0) panoGeldi()
        if (kontrolde && y.kontrol && !izin) soyle("Kontrol artık sende")
        if (y.asama == "izliyor" && once != "izliyor") {
            if (y.oda) { kime = y.ad; return }
            oku()
            val eski = arkadaslar.find { it.id == y.kimlik }
            // Ad degisse de listemdeki kalir: taniyan anahtardir, ad degil.
            val a = Arkadas(y.kimlik, eski?.ad ?: y.ad.substringBefore(" ("), sifre.ifEmpty { eski?.sifre ?: "" }, System.currentTimeMillis(), eski?.favori == true)
            kime = a.ad
            arkadaslar = listOf(a) + arkadaslar.filter { it.id != a.id }
            kaydet()
        }
    }

    private var onayli = -1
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
