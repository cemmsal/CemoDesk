package com.cemodesk.mobil

import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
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
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-port-xhdpi")
class EkranResmi {
    @get:Rule val c = createComposeRule()

    private val kisiler = listOf("Mert", "Deniz", "Ali", "Zeynep").mapIndexed { i, a -> Arkadas("$i", a, if (i == 0) "x" else "", 0) }
    private val cok = listOf("Mert", "Deniz", "Ali", "Zeynep", "Işıl", "İbrahim", "Çağrı", "Gökçe", "Umut", "Selin", "Barış", "Ece").mapIndexed { i, a -> Arkadas("$i", a, if (i == 0) "x" else "", 0, a == "Ali" || a == "Selin") }
    private val sohbet = listOf(Satir("Mert (evpc)", "Görüntü geliyor mu?", false), Satir("Deniz (telefon)", "Evet, çok net", true), Satir("Mert (evpc)", "Birazdan başlıyorum", false))
    private val izliyor = Durum(1, 0, true, "izliyor", ad = "Mert (evpc)", ekranlar = 2, ses = true, sohbet = sohbet)

    private fun cek(ad: String, d: Durum = Durum(1, 0, true), tema: Int = 2, sekme: Int = 0, l: List<Arkadas> = kisiler, takma: String = "Deniz", kapandi: Boolean = false, yatay: Boolean = false, liste: Int = 0, once: () -> Unit = {}) {
        if (yatay) RuntimeEnvironment.setQualifiers("w844dp-h390dp-land-xhdpi")
        Uyg.d = d; Uyg.tema = tema; Uyg.liste = liste; Uyg.sekme = sekme; Uyg.arkadaslar = l; Uyg.takma = takma; Uyg.kapandi = kapandi; Uyg.kime = "Mert"
        Uyg.olcum = Olcum(58, 41, 9.4f, 212)
        c.mainClock.autoAdvance = false
        c.setContent { Uygulama(null) }
        c.mainClock.advanceTimeBy(600)
        once()
        repeat(3) { c.runOnUiThread { androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications() }; c.mainClock.advanceTimeBy(300) }
        c.onRoot().captureRoboImage("build/ekran/$ad.png")
    }

    private fun dokun(ad: String) { c.onNodeWithContentDescription(ad).performTouchInput { down(center.copy(y = height * .22f)); up() } }

    private fun dokunOrta(s: String) { c.onNodeWithText(s).performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick) }

    @Test fun ana() = cek("1-ana")
    @Test fun anaAcik() = cek("2-ana-acik", tema = 1)
    @Test fun bos() = cek("3-bos", l = emptyList())
    @Test fun cokKisi() = cek("3b-cok", l = cok)
    @Test fun favoriler() = cek("3d-favori", l = cok, liste = 1)
    @Test fun favoriYok() = cek("3e-favori-yok", l = cok.take(3).map { it.copy(favori = false) }, liste = 1)
    @Test fun kaydir() = cek("3c-kaydir", l = cok.take(5), tema = 1) { c.onNodeWithContentDescription("Deniz ekranını izle").performTouchInput { down(center); moveBy(androidx.compose.ui.geometry.Offset(-120f, 0f)); moveBy(androidx.compose.ui.geometry.Offset(-200f, 0f)); up() } }
    @Test fun arama() { for (a in listOf("ISIL", "ışıl", " isil ")) org.junit.Assert.assertEquals(sade("Işıl"), sade(a)); org.junit.Assert.assertEquals("cagri", sade("ÇAĞRI")); org.junit.Assert.assertEquals("ibrahim", sade("İbrahim")) }
    @Test fun numara() = cek("4-numara", sekme = 1)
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
}
