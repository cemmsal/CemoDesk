package com.cemodesk.mobil

import androidx.compose.ui.test.click
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import com.github.takahirom.roborazzi.captureRoboImage
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Cekirdege dokunmadan her ekrani cizer. Adlar uydurmadir. */
abstract class Taban {
    @get:Rule val c = createComposeRule()

    protected val kisiler = listOf("Mert", "Deniz", "Ali", "Zeynep").mapIndexed { i, a -> Arkadas("$i", a, if (i == 0) "x" else "", 0) }
    protected val cok = listOf("Mert", "Deniz", "Ali", "Zeynep", "Işıl", "İbrahim", "Çağrı", "Gökçe", "Umut", "Selin", "Barış", "Ece").mapIndexed { i, a -> Arkadas("$i", a, if (i == 0) "x" else "", 0, a == "Ali" || a == "Selin") }
    protected val sohbet = listOf(Satir("Mert (evpc)", "Görüntü geliyor mu?", false, 1_798_900_320), Satir("Deniz (telefon)", "Evet, çok net 👍", true, 1_798_900_380), Satir("Mert (evpc)", "Birazdan başlıyorum", false, 1_798_900_500))
    protected val izliyor = Durum(1, 0, true, "izliyor", ad = "Mert (evpc)", ekranlar = 2, ses = true, sohbet = sohbet)

    protected val giden = mutableListOf<String>()
    protected var son = floatArrayOf()
    protected val sende = izliyor.copy(kontrol = true, istenir = true, yazar = true, pano = true)
    protected fun bas(ad: String) { c.onNodeWithContentDescription(ad).performTouchInput { click() }; ilerle() }
    protected fun basYazi(s: String) { c.onNodeWithText(s).performTouchInput { click() }; ilerle() }
    protected fun ilerle() = repeat(2) { c.runOnUiThread { androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications() }; c.mainClock.advanceTimeBy(300) }

    protected fun cek(ad: String, d: Durum = Durum(1, 0, true), tema: Int = 2, sekme: Int = 0, l: List<Arkadas> = kisiler, takma: String = "Deniz", kapandi: Boolean = false, yatay: Boolean = false, liste: Int = 0, kontrolde: Boolean = false, dokunarak: Boolean = false, kutu: Boolean = false, once: () -> Unit = {}) {
        if (yatay) RuntimeEnvironment.setQualifiers("w844dp-h390dp-land-xhdpi")
        Uyg.d = d; Uyg.tema = tema; Uyg.liste = liste; Uyg.sekme = sekme; Uyg.arkadaslar = l; Uyg.takma = takma; Uyg.kapandi = kapandi; Uyg.kime = "Mert"
        Uyg.olcum = Olcum(58, 41, 9.4f, 212)
        Uyg.kontrolde = kontrolde; Uyg.soyle(""); Uyg.rehber = true; Uyg.ipucu = true; Uyg.yuzey = if (dokunarak) 0 else 1; Uyg.kutu = kutu
        giden.clear()
        Uyg.imlec = { (30000L shl 16) or 26000L }
        Uyg.komut = { n, v -> giden += "$n:$v" }; Uyg.metin = { giden += "metin:$it" }; Uyg.yapistir = { giden += "yapistir:$it" }
        Uyg.dokun = { f, t, _, x, y, sx, sy, en, _, yakin, _ -> giden += "dokun:$f:$t:%.2f:%.2f:$yakin".format(java.util.Locale.ROOT, sx, sy); son = floatArrayOf(x, y, en); 0 }
        c.mainClock.autoAdvance = false
        c.setContent { Uygulama(null) }
        c.mainClock.advanceTimeBy(600)
        once()
        repeat(3) { c.runOnUiThread { androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications() }; c.mainClock.advanceTimeBy(300) }
        // Acilan pencere ayri bir koktur, en son acilani cizilir.
        c.onAllNodes(isRoot()).let { it[it.fetchSemanticsNodes().size - 1] }.captureRoboImage("build/ekran/$ad.png")
    }

    protected fun dokun(ad: String) { c.onNodeWithContentDescription(ad).performTouchInput { down(center.copy(y = height * .22f)); up() } }

    protected fun dokunOrta(s: String) { c.onNodeWithText(s).performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick) }
}

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-port-xhdpi")
class EkranResmi : Taban() {
    @Test fun ana() = cek("1-ana")
    @Test fun anaAcik() = cek("2-ana-acik", tema = 1)
    @Test fun tek() = cek("1b-tek", l = listOf(Arkadas("0", "Mert", "", 0, true)))
    @Test fun menu() { cek("3f-menu", l = cok.take(4)) { c.onNodeWithContentDescription("Deniz için seçenekler").performTouchInput { click() } }; c.onNodeWithText("Listeden çıkar").assertExists() }
    @Test fun sesYok() { cek("14c-ses-yok", izliyor.copy(ses = false)) { dokunOrta("Ses yok") }; c.onNodeWithText("Oradaki CemoDesk", substring = true).assertExists() }
    @Test fun bos() = cek("3-bos", l = emptyList())
    @Test fun cokKisi() = cek("3b-cok", l = cok)
    @Test fun favoriler() = cek("3d-favori", l = cok, liste = 1)
    @Test fun favoriYok() = cek("3e-favori-yok", l = cok.take(3).map { it.copy(favori = false) }, liste = 1)
    @Test fun kaydir() = cek("3c-kaydir", l = cok.take(5), tema = 1) { c.onNodeWithContentDescription("Deniz ekranını izle").performTouchInput { down(center); moveBy(androidx.compose.ui.geometry.Offset(-120f, 0f)); moveBy(androidx.compose.ui.geometry.Offset(-200f, 0f)); up() } }
    @Test fun arama() { for (a in listOf("ISIL", "ışıl", " isil ")) org.junit.Assert.assertEquals(sade("Işıl"), sade(a)); org.junit.Assert.assertEquals("cagri", sade("ÇAĞRI")); org.junit.Assert.assertEquals("ibrahim", sade("İbrahim")) }
    @Test fun numara() = cek("4-numara", sekme = 1)
    /** Sifre yazilirken noktadir, goze basinca gorunur. */
    @Test fun sifre() = cek("4b-sifre", sekme = 1) {
        val k = c.onNodeWithContentDescription("Şifre (isteğe bağlı)")
        val yazan = { k.fetchSemanticsNode().config[androidx.compose.ui.semantics.SemanticsProperties.EditableText].text }
        k.performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.SetText) { it(androidx.compose.ui.text.AnnotatedString("gizli1")) }; ilerle()
        org.junit.Assert.assertEquals("••••••", yazan())
        bas("Şifreyi göster"); org.junit.Assert.assertEquals("gizli1", yazan())
        bas("Şifreyi gizle"); org.junit.Assert.assertEquals("••••••", yazan())
    }
    @Test fun ayar() = cek("5-ayar", sekme = 2)
    @Test fun ad() = cek("6-ad", takma = "")
    @Test fun onay() = cek("7-onay", Durum(1, 0, true, "onay"))
    @Test fun soru() = cek("7b-soru", Durum(1, 0, true, "soru", ad = "Ece (evpc)"), tema = 1)
    @Test fun soruBenzer() = cek("7c-soru-benzer", Durum(1, 0, true, "soru", ad = "Mert (evpc)"))
    @Test fun soruAdsiz() = cek("7d-soru-adsiz", Durum(1, 0, true, "soru"))
    @Test fun panel() = cek("14-panel", izliyor) { dokunOrta("Ayar") }
    @Test fun panelOda() = cek("14b-panel-oda", izliyor.copy(oda = true, odadakiler = listOf("Mert (evpc)", "Deniz (telefon)", "Ali (pc)"), ses = false, kalanDk = 42), tema = 1) { dokunOrta("Ayar") }
    @Test fun kapandi() = cek("8-kapandi", kapandi = true)
    @Test fun dikey() = cek("9-dikey", izliyor)
    @Test fun dikeyAcik() = cek("10-dikey-acik", izliyor, tema = 1)
    @Test fun yatay() = cek("11-yatay", izliyor, yatay = true)
    @Test fun dikeyGizli() = cek("12-dikey-gizli", izliyor) { dokun("Menüleri göster ya da gizle") }
    @Test fun kopuk() = cek("13-kopuk", izliyor.copy(asama = "kopuk"))
    @Test fun sagaCek() = cek("3g-saga", l = cok.take(4)) { c.onNodeWithContentDescription("Deniz ekranını izle").performTouchInput { down(center); moveBy(androidx.compose.ui.geometry.Offset(60f, 0f)); moveBy(androidx.compose.ui.geometry.Offset(100f, 0f)) } }
}

/** Kontrol ekranlari: resim ve dokununca ne gonderildigi. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-port-xhdpi")
class KontrolResmi : Taban() {
    private val ekran get() = c.onNodeWithContentDescription("Bilgisayarın ekranı")

    /** Goruntu tam sigar, kalan yerin tamami fare yuzeyidir: siyah alana dokunmak da sayilir. */
    @Test fun kontrolTam() {
        cek("20-kontrol", sende, kontrolde = true)
        c.onNodeWithText("Gezdir").assertExists()
        ekran.performTouchInput { click(androidx.compose.ui.geometry.Offset(width * .5f, height * .95f)) }
        org.junit.Assert.assertTrue("$giden", giden.size == 2 && giden.all { it.startsWith("dokun:true") && it.endsWith(":false") })
        org.junit.Assert.assertEquals(390f, son[2], .5f)
        val b = ekran.fetchSemanticsNode().size
        org.junit.Assert.assertTrue("$b", b.width == 780 && b.height > 1100)
        // Hareketleri anlatan yazi okunacak kadar durur, sonra bir daha cikmaz.
        ilerle(); org.junit.Assert.assertTrue(Uyg.rehber)
        c.mainClock.advanceTimeBy(6200); ilerle()
        org.junit.Assert.assertFalse(Uyg.rehber)
        c.onNodeWithText("Gezdir").assertDoesNotExist()
    }
    /** Yazi zaten acikken de yeniden istenebilir: goruntu sigar, sure bastan baslar. */
    @Test fun hareketleriGoster() {
        cek("20e-yeniden", sende, kontrolde = true) { bas("Görüntüyü büyüt"); ekran.performTouchInput { click(center) } }
        c.mainClock.advanceTimeBy(4000); basYazi("Eylemler")
        c.onNodeWithText("Hareketleri göster").performScrollTo().performClick(); ilerle()
        c.onNodeWithContentDescription("Görüntüyü büyüt").assertExists(); c.onNodeWithText("Gezdir").assertExists()
        c.mainClock.advanceTimeBy(7000); ilerle()
        org.junit.Assert.assertTrue(Uyg.rehber)
    }
    @Test fun kontrolKutu() { cek("20b-kutu", sende, kontrolde = true, kutu = true) { bas("Sağ tık"); c.onNodeWithContentDescription("Fare yüzeyi").performTouchInput { click() } }; org.junit.Assert.assertEquals(listOf("12:3", "12:2"), giden.take(2)); org.junit.Assert.assertTrue("$giden", giden.any { it.startsWith("dokun:true:0") } && giden.any { it.startsWith("dokun:true:2") }) }
    @Test fun kontrolAcik() = cek("21-kontrol-acik", sende.copy(tutulan = 1), tema = 1, kontrolde = true)
    /** Ekranin ortasina dokunmak bilgisayarin ortasina gider; buyutunce de. */
    @Test fun kontrolDokun() {
        cek("22-dokun", sende, kontrolde = true, dokunarak = true) { c.onNodeWithContentDescription("Bilgisayarın ekranı").performTouchInput { click(androidx.compose.ui.geometry.Offset(width * .25f, height * .5f)) } }
        // Siyah alan da cekirdege gider; orada tiklamadigi el.rs testinde.
        ekran.performTouchInput { click(androidx.compose.ui.geometry.Offset(width * .25f, height * .97f)) }
        org.junit.Assert.assertEquals(listOf("dokun:false:0:0.25:0.50:false", "dokun:false:2:0.25:0.50:false"), giden.take(2))
    }
    @Test fun kontrolBuyuk() {
        cek("23-buyuk", sende, kontrolde = true, dokunarak = true) { bas("Görüntüyü büyüt"); giden.clear(); c.onNodeWithContentDescription("Bilgisayarın ekranı").performTouchInput { click(center) } }
        org.junit.Assert.assertTrue("$giden", giden.size == 2 && giden[0].endsWith(":true"))
    }
    @Test fun klavye() { cek("24-klavye", sende.copy(tutulan = 1), kontrolde = true) { basYazi("Klavye") }; bas("Esc"); org.junit.Assert.assertEquals("$giden", listOf("19:260", "19:4"), giden.filter { it.startsWith("19") }) }
    @Test fun klavyeEski() { cek("24b-klavye-eski", sende.copy(yazar = false), kontrolde = true) { basYazi("Klavye") }; c.onNodeWithText("güncellemek", substring = true).assertExists() }
    @Test fun kisayol() { cek("25-kisayol", sende, kontrolde = true) { basYazi("Klavye"); bas("Kısayollar") }; c.onNodeWithText("PC'dekini yapıştır").assertExists(); basYazi("Kopyala"); org.junit.Assert.assertTrue("$giden", "16:3" in giden) }
    @Test fun tuslar() { cek("26-tuslar", sende, tema = 1, kontrolde = true) { basYazi("Tuşlar") }; bas("F5"); bas("Home"); basYazi("Ctrl"); org.junit.Assert.assertEquals(listOf("19:278", "19:22", "19:269", "19:13", "15:0"), giden) }
    /** Basili tutulan ok art arda basilmaz: bir kez iner, parmak kalkinca bir kez kalkar. */
    @Test fun basiliOk() {
        cek("26b-ok", sende, kontrolde = true) { basYazi("Tuşlar") }; giden.clear()
        c.onNodeWithContentDescription("Sağ ok").performTouchInput { down(center) }; repeat(5) { ilerle() }
        org.junit.Assert.assertEquals(listOf("19:267"), giden)
        c.onNodeWithContentDescription("Sağ ok").performTouchInput { up() }; ilerle()
        org.junit.Assert.assertEquals(listOf("19:267", "19:11"), giden)
        // Ekran okuyucu parmak degil eylem yollar: bir kez basip birakir.
        giden.clear(); c.onNodeWithContentDescription("Sağ ok").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        org.junit.Assert.assertEquals(listOf("${Cekirdek.TUS}:11"), giden)
    }
    @Test fun eylemler() { cek("27-eylemler", sende, kontrolde = true) { basYazi("Eylemler") }; basYazi("Görev Yöneticisi"); basYazi("Eylemler"); basYazi("Ekran klavyesi"); org.junit.Assert.assertEquals(listOf("16:1", "16:8"), giden) }
    @Test fun yapistir() {
        RuntimeEnvironment.getApplication().getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText("", "toplantı saat 15.00'te\r\nsalon 2"))
        cek("28-yapistir", sende.copy(pano = false), kontrolde = true) { basYazi("Eylemler"); basYazi("Telefondan yapıştır") }
        org.junit.Assert.assertEquals(emptyList<String>(), giden)
        basYazi("Yaz"); org.junit.Assert.assertEquals(listOf("yapistir:toplantı saat 15.00'te\nsalon 2"), giden)
    }
    /** Baska uygulamada kopyalayip donunce yapistirma klavyenin ustunde bir dokunusluktur; once ne yazilacagi gosterilir. */
    @Test fun tazeKopya() {
        RuntimeEnvironment.getApplication().getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText("", "123 456"))
        cek("25b-taze", sende, kontrolde = true) { Uyg.taze = true; basYazi("Klavye") }
        basYazi("Telefondan yapıştır"); org.junit.Assert.assertFalse(Uyg.taze)
        basYazi("Yaz"); org.junit.Assert.assertEquals(listOf("yapistir:123 456"), giden)
    }
    @Test fun izinBekliyor() = cek("29-izin", izliyor.copy(istenir = true, istek = "bekliyor"), kontrolde = true)
    @Test fun izinRet() { cek("30-ret", izliyor.copy(istenir = true, istek = "ret"), tema = 1, kontrolde = true); basYazi("Yeniden iste"); org.junit.Assert.assertEquals(listOf("18:1", "10:0"), giden) }
    @Test fun kontrolYatay() = cek("31-yatay", sende, kontrolde = true, dokunarak = true, yatay = true)
    @Test fun yatayTuslar() = cek("32-yatay-tuslar", sende.copy(engel = 1), kontrolde = true, yatay = true) { basYazi("Tuşlar") }
    @Test fun yatayKlavye() = cek("33-yatay-klavye", sende, kontrolde = true, yatay = true) { basYazi("Klavye") }
    @Test fun yatayEylem() = cek("34-yatay-eylem", sende, kontrolde = true, yatay = true) { basYazi("Eylemler") }
    /** Karartilan ekranin hicbir yeri gorunmez: perde goruntunun penceresini butunuyle orter. */
    @Test fun karartinca() {
        cek("20d-karartti", sende.copy(gizli = true), kontrolde = true)
        fun yer(n: androidx.compose.ui.test.SemanticsNodeInteraction) = n.fetchSemanticsNode().boundsInRoot
        val (p, e) = yer(c.onNodeWithTag("perde")) to yer(ekran)
        org.junit.Assert.assertTrue("$p $e", p.left <= e.left && p.top <= e.top && p.right >= e.right && p.bottom >= e.bottom)
    }
    @Test fun yatayYuzey() = cek("31b-yatay-yuzey", sende, kontrolde = true, yatay = true)
    @Test fun kutuKlavye() = cek("24c-kutu-klavye", sende, kontrolde = true, kutu = true) { basYazi("Klavye") }
    @Test fun kontrolBasili() = cek("20c-basili", sende.copy(tutulan = 5), tema = 1, kontrolde = true) { bas("Görüntüyü büyüt") }
    @Test fun kutuAyari() { cek("27b-eylem-kutu", sende, kontrolde = true) { basYazi("Eylemler") }; basYazi("Fare kutusu ve tık düğmeleri"); org.junit.Assert.assertTrue(Uyg.kutu); c.onNodeWithContentDescription("Sağ tık").assertExists() }
    @Test fun yatayIzin() = cek("35-yatay-izin", izliyor.copy(istenir = true, istek = "bekliyor"), kontrolde = true, yatay = true)
    @Test @Config(qualifiers = "w360dp-h640dp-port-xhdpi") fun kucukTelefon() = cek("36-kucuk", sende, kontrolde = true)
    @Test @Config(qualifiers = "w360dp-h640dp-port-xhdpi", fontScale = 1.3f) fun buyukYazi() = cek("37-buyuk-yazi", sende, kontrolde = true) { basYazi("Eylemler") }

    /** Oneri veren klavye kelimeyi bastan yazar: yalnizca degisen harfler gider, emoji bolunmez. */
    @Test fun klavyeFarki() {
        org.junit.Assert.assertEquals(0 to "a", fark("merhab", "merhaba")); org.junit.Assert.assertEquals(2 to "ğı", fark("dagi", "dağı")); org.junit.Assert.assertEquals(1 to "😁", fark("😀", "😁")); org.junit.Assert.assertEquals(3 to "", fark("abc", ""))
        giden.clear(); Uyg.komut = { n, v -> giden += "$n:$v" }; Uyg.metin = { giden += it }
        val b = Girdi(RuntimeEnvironment.getApplication()).onCreateInputConnection(android.view.inputmethod.EditorInfo())
        b.setComposingText("se", 1); b.setComposingText("sel", 1); b.commitText("selam", 1); b.commitText(" ", 1); b.deleteSurroundingText(1, 0); b.performEditorAction(0)
        org.junit.Assert.assertEquals(listOf("se", "l", "am", " ", "14:7", "14:6"), giden)
    }

    /** Emoji tek Geri ile silinir; dokununca yarim kelime kapanir; gercek klavyede Shift + ok ve Ctrl + Shift + Z birlikte gider. */
    @Test fun klavyeBirlikte() {
        giden.clear(); Uyg.komut = { n, v -> giden += "$n:$v" }; Uyg.metin = { giden += it }
        val b = Girdi(RuntimeEnvironment.getApplication()).onCreateInputConnection(android.view.inputmethod.EditorInfo())
        b.setComposingText("a😀", 1); b.deleteSurroundingText(2, 0); b.setComposingText("ab", 1)
        org.junit.Assert.assertEquals(listOf("a😀", "14:7", "b"), giden)
        giden.clear(); Girdi.kes(); b.setComposingText("c", 1)
        org.junit.Assert.assertEquals(listOf("c"), giden)
        giden.clear()
        val k = { kod: Int, mod: Int -> b.sendKeyEvent(android.view.KeyEvent(0, 0, 0, kod, 0, mod)) }
        k(android.view.KeyEvent.KEYCODE_DPAD_LEFT, android.view.KeyEvent.META_SHIFT_ON or android.view.KeyEvent.META_SHIFT_LEFT_ON)
        k(android.view.KeyEvent.KEYCODE_Z, android.view.KeyEvent.META_CTRL_ON or android.view.KeyEvent.META_CTRL_LEFT_ON or android.view.KeyEvent.META_SHIFT_ON or android.view.KeyEvent.META_SHIFT_LEFT_ON)
        k(android.view.KeyEvent.KEYCODE_F4, android.view.KeyEvent.META_ALT_ON or android.view.KeyEvent.META_ALT_LEFT_ON)
        org.junit.Assert.assertEquals(listOf("14:${9 or (2 shl 8)}", "14:${'Z'.code or (3 shl 8)}", "14:${21 or (4 shl 8)}"), giden)
    }
}
