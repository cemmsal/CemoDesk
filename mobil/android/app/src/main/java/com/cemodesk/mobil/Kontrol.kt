package com.cemodesk.mobil

import android.content.ClipboardManager
import android.content.Context
import android.view.HapticFeedbackConstants
import android.view.inputmethod.InputMethodManager
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToDownIgnoreConsumed
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChangedIgnoreConsumed
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay

/** Kontrol ekraninin gecici hali: hangi panel acik. */
class Kumanda {
    /** "", "klavye" ya da "tuslar". */
    var alt by mutableStateOf("")
    var eylem by mutableStateOf(false)
    var kisayol by mutableStateOf(false)
    /** Yapistirmadan once gosterilen yazi. */
    var yazi by mutableStateOf<String?>(null)

    /** Acik olan en ustteki paneli kapatir; hicbiri acik degilse false. */
    fun geri(): Boolean {
        when { yazi != null -> yazi = null; eylem -> eylem = false; kisayol -> kisayol = false; alt.isNotEmpty() -> alt = ""; else -> return false }
        return true
    }
}

/** Goruntunun penceresi ve icindeki yeri, dp. Kayma (x, y) goruntunun ortadan uzakligidir. */
class Gorus {
    private var vw = 1f; private var vh = 1f
    private var bw = 1f; private var bh = 1f
    var buyut by mutableFloatStateOf(1f)
        private set
    var x by mutableFloatStateOf(0f)
        private set
    var y by mutableFloatStateOf(0f)
        private set
    val w get() = bw * buyut
    val h get() = bh * buyut

    /** Pencere (vw, vh) ve goruntunun buyutulmemis boyu degisince. */
    fun yerles(vw: Float, vh: Float, bw: Float, bh: Float) {
        this.vw = vw.coerceAtLeast(1f); this.vh = vh.coerceAtLeast(1f); this.bw = bw.coerceAtLeast(1f); this.bh = bh.coerceAtLeast(1f)
        sigdir(w, h)
    }
    fun sifirla() { buyut = 1f; x = 0f; y = 0f }
    fun yakinlas(b: Float) { buyut = b; sigdir(w, h) }
    private fun sigdir(w: Float, h: Float) {
        val (mx, my) = ((w - vw) / 2).coerceAtLeast(0f) to ((h - vh) / 2).coerceAtLeast(0f)
        x = x.coerceIn(-mx, mx); y = y.coerceIn(-my, my)
    }
    /** (px, py) pencerede parmaklarin bir onceki ortasi: oradaki nokta (dx, dy) kadar tasinir. */
    fun kaydir(oran: Float, dx: Float, dy: Float, px: Float = vw / 2, py: Float = vh / 2) {
        val b = (buyut * oran).coerceIn(1f, 5f); val o = b / buyut
        x = x * o + (px - vw / 2) * (1 - o) + dx; y = y * o + (py - vh / 2) * (1 - o) + dy
        val (tw, th) = w * o to h * o
        buyut = b
        sigdir(tw, th)
    }
    /** Imlec (ekranin 0..1'i) pencerenin kenarina gelince goruntu arkasindan kayar. */
    fun izle(px: Float, py: Float) {
        val (kx, ky) = vw * .18f to vh * .22f
        val cx = vw / 2 + x - w / 2 + px * w; val cy = vh / 2 + y - h / 2 + py * h
        if (w > vw) x += if (cx < kx) kx - cx else if (cx > vw - kx) vw - kx - cx else 0f
        if (h > vh) y += if (cy < ky) ky - cy else if (cy > vh - ky) vh - ky - cy else 0f
        sigdir(w, h)
    }
    fun ekranda(px: Float, py: Float) = (px - (vw / 2 + x - w / 2)) / w to (py - (vh / 2 + y - h / 2)) / h
}

private fun komut(n: Int, v: Int = 0) { Girdi.kes(); Uyg.komut(n, v) }

/** Ham dokunuslari cekirdege verir; tiklama, surukleme ve kaydirma kurallari oradadir (el.rs). */
fun Modifier.el(yuzey: Boolean, g: Gorus, indi: () -> Unit = {}) = pointerInput(yuzey) {
    fun ver(tur: Int, no: Int, p: Offset, t: Long): Long {
        val (x, y) = p.x / density to p.y / density
        val (sx, sy) = g.ekranda(x, y)
        return Uyg.dokun(yuzey, tur, no, x, y, sx, sy, g.w, g.h, g.w > 1f && g.buyut > 1f, t)
    }
    var son = 0L
    try {
        awaitPointerEventScope {
            while (true) {
                val e = awaitPointerEvent(PointerEventPass.Main)
                // Iki parmagin hareketi birlikte uygulanir, yoksa buyutmenin ortasi kayar.
                var oran = 1f; var dx = 0f; var dy = 0f
                for (c in e.changes) {
                    son = c.uptimeMillis
                    // Sistem hareketi dokunusu elimizden alirsa tiklama sayilmaz.
                    val tur = when { c.changedToDownIgnoreConsumed() -> 0; c.changedToUpIgnoreConsumed() -> if (c.isConsumed) 3 else 2; c.positionChangedIgnoreConsumed() -> 1; else -> continue }
                    if (tur == 0) { Girdi.kes(); indi() }
                    val r = ver(tur, c.id.value.toInt(), c.position, c.uptimeMillis)
                    c.consume()
                    if (r != 0L) { oran *= (r shr 32) / 4096f; dx += (r shr 16).toShort() / 16f; dy += r.toShort() / 16f }
                }
                if (oran != 1f || dx != 0f || dy != 0f) {
                    val l = e.changes.filter { it.pressed }
                    val o = l.fold(Offset.Zero) { a, k -> a + k.position } / (l.size.coerceAtLeast(1) * density)
                    g.kaydir(oran, dx, dy, o.x - dx, o.y - dy)
                }
            }
        }
    } finally { ver(3, 0, Offset.Zero, son) }
}

/** Parmak kalkana kadar tus bilgisayarda basili durur; yinelemeyi cekirdek yapar. Kaydirmaya baslayan parmak tusa basmaz. */
@Composable
private fun Modifier.basiliTus(ad: String, n: Int): Modifier {
    val i = remember { MutableInteractionSource() }
    val basili by i.collectIsPressedAsState()
    LaunchedEffect(n) {
        var indi = false
        try {
            i.interactions.collect {
                when (it) {
                    is PressInteraction.Press -> if (!indi) { indi = true; komut(Cekirdek.TUS_TUT, n or 256) }
                    is PressInteraction.Release, is PressInteraction.Cancel -> if (indi) { indi = false; komut(Cekirdek.TUS_TUT, n) }
                }
            }
        } finally { if (indi) komut(Cekirdek.TUS_TUT, n) } // basiliyken panel kapanirsa tus karsida kalmasin
    }
    // Ekran okuyucunun eylemi once gelir: sonra gelseydi bos tiklama onu ezerdi.
    return clearAndSetSemantics { contentDescription = ad; role = Role.Button; onClick { komut(Cekirdek.TUS, n); true } }
        .clickable(i, null) {}.background(if (basili) Color(0x22808080) else Color.Transparent)
}

/** Basili tutunca yineler: kaydirma. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Modifier.yinele(ad: String, bas: () -> Unit): Modifier {
    val i = remember { MutableInteractionSource() }
    val basili by i.collectIsPressedAsState()
    var uzun by remember { mutableStateOf(false) }
    val son by rememberUpdatedState(bas)
    LaunchedEffect(basili, uzun) { if (!basili) uzun = false else if (uzun) while (true) { son(); delay(75) } }
    return combinedClickable(i, null, role = Role.Button, onLongClick = { uzun = true }, onClick = bas).background(if (basili) Color(0x22808080) else Color.Transparent).semantics { contentDescription = ad }
}

/** Basildigi surece farenin dugmesi basili kalir: diger parmakla suruklenebilir. */
@Composable
private fun RowScope.FareDugmesi(ad: String, no: Int, pay: Float, dolu: Boolean) {
    val r = LocalRenk.current
    var basili by remember { mutableStateOf(false) }
    Box(
        Modifier.weight(pay).height(56.dp).clip(CircleShape).background(if (basili) r.mavi else if (dolu) r.yumusak else Color.Transparent).then(if (dolu) Modifier else Modifier.border(1.dp, r.cizgi, CircleShape))
            .pointerInput(no) {
                detectTapGestures(onPress = {
                    basili = true; komut(Cekirdek.DUGME, no shl 1 or 1)
                    try { tryAwaitRelease() } finally { komut(Cekirdek.DUGME, no shl 1); basili = false }
                })
            }
            .clearAndSetSemantics { contentDescription = ad; role = Role.Button; onClick { komut(Cekirdek.DUGME, no shl 1 or 1); komut(Cekirdek.DUGME, no shl 1); true } },
        Alignment.Center,
    ) { Yazi(ad, boy = 16.sp, renk = if (basili) Color.White else r.yazi, kalin = FontWeight.SemiBold) }
}

private val TUTULAN = listOf("Ctrl", "Shift", "Alt")
/** Basili tutulan tuslarin adi: "Ctrl + Alt". */
fun tutulanlar() = TUTULAN.filterIndexed { i, _ -> Uyg.d.tutulan shr i and 1 == 1 }.joinToString(" + ")
fun kontrolDurumu(): String {
    val t = tutulanlar()
    return if (!Uyg.d.kontrol) (if (Uyg.d.istek == "bekliyor") "İzin bekleniyor" else "Yalnızca izliyorsun") else if (t.isEmpty()) "Kontrol sende" else "Kontrol sende, $t basılı"
}

/** Girdi calismiyorsa nedeni; PC'deki uyarilarla ayni. */
private fun engel() = when (Uyg.d.engel) {
    1 -> "Öndeki pencere yönetici olarak açık, buradan kullanılamaz. Bilgisayarda CemoDesk'i yönetici olarak açmak gerekir."
    2 -> "Bilgisayarda Windows izin penceresi ya da kilit ekranı açık. Oradan onaylanınca devam eder."
    3 -> "Önde CemoDesk'in kendi penceresi var. Güvenlik için uzaktan basılamaz."
    else -> null
}

/** Goruntunun ustunde: kisa bilgi ya da neden calismadigi. Dokunusu engellemez. */
@Composable
fun BoxScope.Bilgi() {
    val s = Uyg.bilgi.ifEmpty { if (Uyg.d.kontrol) engel() ?: "" else "" }
    if (s.isNotEmpty()) Yazi(s, Modifier.align(Alignment.TopCenter).padding(10.dp).widthIn(max = 420.dp).clip(RoundedCornerShape(18.dp)).background(Color(0xE0080B12)).padding(horizontal = 14.dp, vertical = 8.dp), 13.sp, Color.White, FontWeight.SemiBold, orta = true, satir = 4)
}

/** Dikeyde goruntunun altindaki her sey. Fare kutusu kapaliyken yalnizca menu: kalan yerin tamami goruntunun ve fare yuzeyinindir. */
@Composable
fun ColumnScope.KontrolAlti(k: Kumanda, g: Gorus) {
    if (k.alt == "klavye") {
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) { if (Uyg.kutu && maxHeight >= 70.dp) Yuzey(g, Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 10.dp)) }
        Serit(k, Modifier.windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars)))
        return
    }
    if (k.alt == "tuslar") return Tuslar(k, Modifier.weight(1f))
    val r = LocalRenk.current
    if (!Uyg.kutu) Spacer(Modifier.weight(1f)) else Column(Modifier.weight(1f).padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 6.dp), Arrangement.spacedBy(12.dp)) {
        Row(Modifier.weight(1f), Arrangement.spacedBy(10.dp)) {
            Yuzey(g, Modifier.weight(1f).fillMaxHeight())
            Column(Modifier.width(52.dp).fillMaxHeight().clip(CircleShape).background(r.kart).border(1.dp, r.cizgi, CircleShape)) {
                for ((ad, yol, v) in listOf(Triple("Yukarı kaydır", Simge.cyukari, 120), Triple("Aşağı kaydır", Simge.casagi, -120))) Box(Modifier.weight(1f).fillMaxWidth().yinele(ad) { komut(Cekirdek.TEKER, v and 0xffff) }, Alignment.Center) { Ikon(yol) }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) { FareDugmesi("Sol tık", 0, 13f, true); FareDugmesi("Sağ tık", 1, 7f, false) }
    }
    Column(Modifier.navigationBarsPadding().padding(start = 16.dp, end = 16.dp, top = 6.dp, bottom = 12.dp)) {
        Kart(kose = 28.dp, ic = PaddingValues(horizontal = 6.dp, vertical = 10.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Arac("Kontrol", { Uyg.izlemeyeDon() }, Modifier.weight(1f), secili = true) { Ikon(Simge.imlec, renk = Color.White) }
                Arac("Klavye", klavyeAc(k), Modifier.weight(1f)) { Ikon(Simge.klavye) }
                Arac("Tuşlar", { k.alt = "tuslar" }, Modifier.weight(1f)) { Ikon(Simge.tuslar) }
                Arac("Eylemler", { k.eylem = true }, Modifier.weight(1f)) { Ikon(Simge.eylem) }
            }
        }
    }
}

/** Alttaki menunun boyu, kenar bosluklariyla. */
val CUBUK = 110.dp

/** Ilk kullanimda goruntunun altindaki bos yerde durur, dokunusu engellemez; ilk dokunustan biraz sonra gider. */
@Composable
fun Hareketler(m: Modifier) {
    val r = LocalRenk.current
    val l = (if (Uyg.yuzey == 1) listOf(Triple("Gezdir", "Fare oynar", Simge.imlec)) else emptyList()) + listOf(
        Triple("Dokun", "Tıklar", Simge.tikla), Triple("Basılı tut", "Sağ tıklar", Simge.basiliTut), Triple("Çift dokunup gezdir", "Sürükler", Simge.surukle),
        Triple("İki parmakla gezdir", "Sayfa kayar", Simge.kaydir), Triple("İki parmağı aç", "Yakınlaşır", Simge.parmakAc),
    )
    val y = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(y.density, y.fontScale.coerceAtMost(1.15f))) {
        Column(m.width(290.dp), Arrangement.spacedBy(4.dp, Alignment.CenterVertically)) {
            for ((ad, ne, yol) in l) Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                Ikon(yol, 18.dp, r.simge); Yazi(ad, Modifier.weight(1f), 14.sp, kalin = FontWeight.SemiBold, satir = 1); Yazi(ne, boy = 14.sp, renk = r.soluk, satir = 1)
            }
        }
    }
}

/** Fareyi nasil kullanmak istedigi; hem Ayarlar'da hem baglantida Eylemler'de. */
@Composable
fun FareAyari(kisa: Boolean = false) {
    Secim(listOf("Gezdirerek" to 1, "Dokunarak" to 0), Uyg.yuzey) { Uyg.ayarla("yuzey", it) }
    if (!kisa) Yazi(if (Uyg.yuzey == 1) "Ekranın tamamı fare yüzeyi olur. Parmağını nerede gezdirirsen gezdir, fare oynar." else "Bilgisayarın ekranında dokunduğun yere tıklar.", boy = 14.sp, renk = LocalRenk.current.soluk)
    Anahtar("Fare kutusu ve tık düğmeleri", "Telefon dikken görüntünün altında durur", Uyg.kutu) { Uyg.ayarla("kutu", if (Uyg.kutu) 0 else 1) }
}

@Composable
private fun Yuzey(g: Gorus, m: Modifier) {
    val r = LocalRenk.current; val s = RoundedCornerShape(26.dp)
    BoxWithConstraints(m.clip(s).background(r.kart).border(1.dp, r.cizgi, s).el(true, g).semantics { contentDescription = "Fare yüzeyi" }, Alignment.Center) {
        val uzun = maxHeight >= 140.dp
        if (maxHeight >= 112.dp) Column(Modifier.clearAndSetSemantics { }, Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
            Ikon(Simge.imlec, 24.dp, r.simge)
            for (t in listOf("Gezdir: fare oynar", "Dokun: tıklar", "Çift dokunup gezdir: sürükler") + if (uzun) listOf("İki parmak: kaydırır") else emptyList()) Yazi(t, boy = 14.sp, renk = r.soluk)
        } else Ikon(Simge.imlec, 24.dp, r.simge)
    }
}

/** Yazi yazmak icin PC'nin yeni surumu gerekir; eskisinde bosuna klavye acilmaz. */
fun klavyeAc(k: Kumanda): () -> Unit = { k.eylem = false; if (Uyg.d.yazar) k.alt = "klavye" else Uyg.soyle("Yazı yazmak için bilgisayardaki CemoDesk'i güncellemek gerekiyor", 4000) }

@Composable
fun yapistirici(k: Kumanda): () -> Unit {
    val c = LocalContext.current
    return {
        k.eylem = false; Uyg.taze = false
        val s = runCatching { c.getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.coerceToText(c)?.toString() }.getOrNull().orEmpty().replace("\r\n", "\n")
        if (s.isBlank()) Uyg.soyle("Telefonda kopyalanmış yazı yok")
        else if (!Uyg.d.pano && !Uyg.d.yazar) Uyg.soyle("Yapıştırmak için bilgisayardaki CemoDesk'i güncellemek gerekiyor", 4000)
        else k.yazi = s
    }
}

/** Basili tutulan tuslar mavi durur, sonraki tusla birakilir. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun TutTusu(i: Int, k: Kumanda, m: Modifier) {
    val r = LocalRenk.current
    val on = Uyg.d.tutulan shr i and 1 == 1
    Box(
        m.height(44.dp).clip(RoundedCornerShape(14.dp)).background(if (on) r.mavi else r.yumusak)
            .combinedClickable(role = Role.Button, onLongClickLabel = if (i == 0) "Ctrl kısayolları" else null, onLongClick = if (i == 0) ({ k.kisayol = true }) else null) { komut(Cekirdek.TUT, i) }.semantics { selected = on }.padding(horizontal = 14.dp),
        Alignment.Center,
    ) { Yazi(TUTULAN[i], boy = 15.sp, renk = if (on) Color.White else r.yazi, kalin = FontWeight.SemiBold, satir = 1) }
}

@Composable
private fun DuzTus(ad: String, n: Int, m: Modifier, yol: String? = null, cerceve: Boolean = false) {
    val r = LocalRenk.current; val s = RoundedCornerShape(14.dp)
    Box(m.height(44.dp).clip(s).background(if (cerceve) Color.Transparent else r.yumusak).then(if (cerceve) Modifier.border(1.dp, r.cizgi, s) else Modifier).basiliTus(ad, n), Alignment.Center) {
        if (yol != null) Ikon(yol, 20.dp) else Yazi(ad, Modifier.padding(horizontal = 4.dp), 15.sp, kalin = FontWeight.SemiBold, satir = 1)
    }
}

private val OKLAR = listOf(Triple("Sol ok", Tus.SOL, Simge.okSol), Triple("Aşağı ok", Tus.ASAGI, Simge.okAsagi), Triple("Yukarı ok", Tus.YUKARI, Simge.okYukari), Triple("Sağ ok", Tus.SAG, Simge.okSag))
private val GENEL = listOf("Esc" to Tus.ESC, "Tab" to Tus.TAB, "Enter" to Tus.ENTER, "Geri sil" to Tus.GERI, "Delete" to Tus.SIL, "Insert" to Tus.INSERT, "CapsLock" to Tus.CAPS, "PrtSc" to Tus.PRTSC)

/** Klavyenin ustundeki tuslar. `uzun`: yatayda panel yerine hepsi buradadir. */
@Composable
fun Serit(k: Kumanda, m: Modifier = Modifier, uzun: Boolean = false) {
    val r = LocalRenk.current
    Row(m.fillMaxWidth().background(r.kart).padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp), Arrangement.spacedBy(6.dp)) {
            if (Uyg.taze) Box(Modifier.height(44.dp).clip(RoundedCornerShape(14.dp)).background(r.mavi).clickable(role = Role.Button, onClick = yapistirici(k)).padding(horizontal = 14.dp), Alignment.Center) { Yazi("Telefondan yapıştır", boy = 15.sp, renk = Color.White, kalin = FontWeight.SemiBold, satir = 1) }
            Box(Modifier.size(44.dp).clip(RoundedCornerShape(14.dp)).background(r.yumusak).clickable(role = Role.Button) { k.kisayol = true }.semantics { contentDescription = "Kısayollar" }, Alignment.Center) { Ikon(Simge.eylem, 20.dp, r.simge) }
            repeat(3) { TutTusu(it, k, Modifier) }
            val gen = Modifier.widthIn(min = 48.dp)
            DuzTus("Win", Tus.WIN, gen); DuzTus("Esc", Tus.ESC, gen); DuzTus("Tab", Tus.TAB, gen)
            OKLAR.forEach { (ad, n, yol) -> DuzTus(ad, n, Modifier.width(44.dp), yol) }
            DuzTus("Delete", Tus.SIL, gen)
            if (uzun) {
                (GENEL.filter { it.second !in listOf(Tus.ESC, Tus.TAB, Tus.SIL) } + listOf("Home" to Tus.HOME, "End" to Tus.END, "PgUp" to Tus.PGUP, "PgDn" to Tus.PGDN)).forEach { (ad, n) -> DuzTus(ad, n, gen) }
                repeat(12) { DuzTus("F${it + 1}", Tus.F1 + it, gen, cerceve = true) }
            }
        }
        if (!uzun) Yuvarlak("Özel tuşlar", Color.Transparent, 44.dp, { k.alt = "tuslar" }) { Ikon(Simge.tuslar) }
        Yuvarlak("Kapat", Color.Transparent, 44.dp, { k.alt = "" }) { Ikon(Simge.casagi) }
    }
}

@Composable
private fun Tuslar(k: Kumanda, m: Modifier) {
    val r = LocalRenk.current
    Column(m.fillMaxWidth().background(r.kart).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 16.dp), Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Yazi("Özel tuşlar", Modifier.weight(1f), 18.sp, kalin = FontWeight.Bold)
            Yuvarlak("Klavyeye geç", Color.Transparent, 46.dp, klavyeAc(k)) { Ikon(Simge.klavye) }
            Yuvarlak("Tuşları kapat", Color.Transparent, 46.dp, { k.alt = "" }) { Ikon(Simge.casagi, 24.dp) }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { repeat(3) { TutTusu(it, k, Modifier.weight(1f)) }; DuzTus("Win", Tus.WIN, Modifier.weight(1f)) }
        Yazi("Ctrl, Shift ve Alt sonraki tuşa kadar basılı kalır. Yeniden dokunursan bırakılır.", boy = 13.sp, renk = r.soluk)
        GENEL.chunked(4).forEach { l -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { l.forEach { (ad, n) -> DuzTus(ad, n, Modifier.weight(1f)) } } }
        Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp)) {
                listOf("Home" to Tus.HOME, "PgUp" to Tus.PGUP, "End" to Tus.END, "PgDn" to Tus.PGDN).chunked(2).forEach { l -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { l.forEach { (ad, n) -> DuzTus(ad, n, Modifier.weight(1f)) } } }
            }
            Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Spacer(Modifier.weight(1f)); OKLAR[2].let { DuzTus(it.first, it.second, Modifier.weight(1f), it.third) }; Spacer(Modifier.weight(1f)) }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { listOf(0, 1, 3).forEach { i -> OKLAR[i].let { DuzTus(it.first, it.second, Modifier.weight(1f), it.third) } } }
            }
        }
        (0..11).chunked(6).forEach { l -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { l.forEach { DuzTus("F${it + 1}", Tus.F1 + it, Modifier.weight(1f), cerceve = true) } } }
    }
}

/** Yatayda sagdaki dugmeler; goruntunun yanindaki bos yerde durur. */
@Composable
fun BoxScope.Raf(k: Kumanda, m: Modifier, don: () -> Unit) {
    Column(m.align(Alignment.CenterEnd).width(RAF), Arrangement.spacedBy(5.dp), Alignment.CenterHorizontally) {
        @Composable fun Oge(ad: String, yol: String, on: Boolean, bas: () -> Unit) = Column(Modifier.clip(RoundedCornerShape(16.dp)).clickable(role = Role.Button, onClick = bas).semantics { selected = on }.padding(horizontal = 4.dp, vertical = 2.dp), Arrangement.spacedBy(2.dp), Alignment.CenterHorizontally) {
            Box(Modifier.size(44.dp).clip(CircleShape).background(if (on) Koyu.mavi else Koyu.yumusak), Alignment.Center) { Ikon(yol, renk = Color.White) }
            Yazi(ad, boy = 11.sp, renk = Color.White, satir = 1)
        }
        Oge("Fare", Simge.imlec, Uyg.yuzey == 1) { Uyg.ayarla("yuzey", 1 - Uyg.yuzey); Uyg.soyle(if (Uyg.yuzey == 1) "Parmağını gezdir, fare oynar" else "Dokunduğun yere tıklar") }
        Oge("Klavye", Simge.klavye, false, klavyeAc(k))
        Oge("Tuşlar", Simge.tuslar, k.alt == "tuslar") { k.alt = if (k.alt == "tuslar") "" else "tuslar" }
        Oge("Eylemler", Simge.eylem, false) { k.eylem = true }
        Oge("Dikey", Simge.kucuk, false, don)
    }
}
val RAF = 76.dp

/** Baslik, aciklama, yeniden istenebilir mi. */
private fun istekYazisi() = when {
        Uyg.d.istek == "bekliyor" -> Triple("Kontrol izni istendi", "${Uyg.kime} bilgisayarında kabul edince fareyi ve klavyeyi buradan kullanırsın. O zamana kadar izlemeye devam edersin.", false)
        Uyg.d.istek == "ret" -> Triple("İzin verilmedi", "${Uyg.kime} şimdilik kabul etmedi ya da görmedi. İzlemeye devam edebilirsin.", true)
        !Uyg.d.istenir -> Triple("Kontrol istenemiyor", "Bilgisayardaki CemoDesk eski. Güncellenince buradan kontrol edebilirsin.", false)
        else -> Triple("Kontrol kapandı", "${Uyg.kime} kontrol iznini kapattı. İzlemeye devam edebilirsin.", true)
    }

/** Yatayda ayni bilgi, goruntuyu kapatmadan altta. */
@Composable
fun IstekSeridi(m: Modifier) {
    val r = LocalRenk.current
    val (bas, ne, iste) = istekYazisi()
    Kart(m.widthIn(max = 640.dp), 26.dp, PaddingValues(14.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) { Yazi(bas, kalin = FontWeight.Bold, satir = 1); Yazi(ne, boy = 13.sp, renk = r.soluk, satir = 3) }
            if (iste) Dugme("Yeniden iste", boy = 46.dp) { Uyg.kontrolEt() }
            Dugme("Yalnızca izle", zemin = r.yumusak, renk = r.yazi, boy = 46.dp) { Uyg.izlemeyeDon() }
        }
    }
}

/** Izin beklenirken, verilmeyince ya da geri alininca. */
@Composable
fun ColumnScope.Istek() {
    val r = LocalRenk.current
    val (bas, ne, iste) = istekYazisi()
    Box(Modifier.align(Alignment.CenterHorizontally).size(72.dp).clip(CircleShape).background(r.yumusak), Alignment.Center) { Ikon(Simge.imlec, 34.dp, r.simge) }
    Yazi(bas, Modifier.fillMaxWidth(), 22.sp, kalin = FontWeight.Bold, orta = true)
    Yazi(ne, Modifier.fillMaxWidth(), 15.sp, r.soluk, orta = true)
    if (iste) Dugme("Yeniden iste", Modifier.fillMaxWidth(), boy = 52.dp) { Uyg.kontrolEt() }
    Dugme("Yalnızca izle", Modifier.fillMaxWidth(), r.yumusak, r.yazi, boy = 52.dp) { Uyg.izlemeyeDon() }
}

@Composable
private fun Perde(kapat: () -> Unit) = Box(Modifier.fillMaxSize().background(Color(0x73080B12)).pointerInput(Unit) { detectTapGestures { kapat() } })

private val KISAYOLLAR = listOf(Triple("Kopyala", "C", Simge.kopyala), Triple("PC'dekini yapıştır", "V", Simge.yapistir), Triple("Kes", "X", Simge.kes), Triple("Geri al", "Z", Simge.gerial), Triple("Yinele", "Y", Simge.yinele))

/** Acilan pencereler; en ustte cizilir. */
@Composable
fun BoxScope.KontrolPencereleri(k: Kumanda, yatay: Boolean) {
    val r = LocalRenk.current
    if (k.kisayol) {
        Perde { k.kisayol = false }
        val s = RoundedCornerShape(24.dp)
        Column(Modifier.align(if (yatay) Alignment.Center else Alignment.BottomStart).imePadding().padding(start = 12.dp, bottom = if (yatay) 0.dp else 64.dp).width(248.dp).clip(s).background(r.kart).border(1.dp, r.cizgi, s).verticalScroll(rememberScrollState()).padding(8.dp)) {
            // Once telefondaki: telefonda kopyalayip "Yapistir" diyen bunu bekler.
            val telefondan = yapistirici(k)
            Row(Modifier.fillMaxWidth().height(46.dp).clip(RoundedCornerShape(16.dp)).clickable(role = Role.Button) { k.kisayol = false; telefondan() }.padding(horizontal = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Ikon(Simge.yapistir, 21.dp, r.simge); Yazi("Telefondan yapıştır", satir = 1)
            }
            Cizgi()
            KISAYOLLAR.forEachIndexed { i, (ad, h, yol) ->
                Row(Modifier.fillMaxWidth().height(46.dp).clip(RoundedCornerShape(16.dp)).clickable(role = Role.Button) { k.kisayol = false; komut(Cekirdek.KISAYOL, 3 + i); Uyg.soyle(ad) }.padding(horizontal = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Ikon(yol, 21.dp, r.simge); Yazi(ad, Modifier.weight(1f), satir = 1); Yazi("Ctrl $h", boy = 13.sp, renk = r.soluk)
                }
            }
        }
    }
    if (k.eylem) {
        Perde { k.eylem = false }
        val s = if (yatay) RoundedCornerShape(topStart = 30.dp, bottomStart = 30.dp) else RoundedCornerShape(topStart = 30.dp, topEnd = 30.dp)
        Column(
            Modifier.align(if (yatay) Alignment.CenterEnd else Alignment.BottomCenter).then(if (yatay) Modifier.width(400.dp).fillMaxHeight() else Modifier.fillMaxWidth()).clip(s).background(r.kart).border(1.dp, r.cizgi, s)
                .pointerInput(Unit) { detectTapGestures { } }.verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 20.dp, vertical = 18.dp),
            Arrangement.spacedBy(14.dp),
        ) {
            Yazi("Eylemler", boy = 20.sp, kalin = FontWeight.Bold)
            val kisa = { n: Int, s: String -> { k.eylem = false; komut(Cekirdek.KISAYOL, n); Uyg.soyle(s) } }
            Yazi("Bilgisayarda", boy = 14.sp, renk = r.soluk)
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Arac("Görev Yöneticisi", kisa(1, "Görev Yöneticisi"), Modifier.weight(1f), satir = 2) { Ikon(Simge.gorev) }
                Arac("Masaüstünü göster", kisa(2, "Masaüstü"), Modifier.weight(1f), satir = 2) { Ikon(Simge.masaustu) }
                Arac("Pencere değiştir", kisa(0, "Alt + Tab"), Modifier.weight(1f), satir = 2) { Ikon(Simge.degistir) }
                Arac("Ekran klavyesi", kisa(8, "Ekran klavyesi: tekrar basınca kapanır"), Modifier.weight(1f), satir = 2) { Ikon(Simge.klavye) }
            }
            if (Uyg.d.ekranlar > 1) {
                val n = Uyg.d.ekranlar.coerceAtMost(8)
                Secim(List(n) { (if (n < 4) "Monitör ${it + 1}" else "${it + 1}") to it }, Uyg.d.ekran) { Uyg.emir(Cekirdek.EKRAN, it) }
            }
            Yazi("Telefonla bilgisayar arasında", boy = 14.sp, renk = r.soluk)
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Arac("Telefondan yapıştır", yapistirici(k), Modifier.weight(1f), satir = 2) { Ikon(Simge.yapistir) }
                Arac("Telefona kopyala", { k.eylem = false; Uyg.telefonaKopyala() }, Modifier.weight(1f), satir = 2) { Ikon(Simge.kopyala) }
                Arac(if (!Uyg.d.ses) "Ses yok" else if (Uyg.sesVar) "Ses açık" else "Ses kapalı", { if (!Uyg.d.ses) { k.eylem = false; Uyg.soyle("Bilgisayarın sesi paylaşılmıyor. Orada üstteki Ses'e basılınca gelir.", 4000) } else if (Uyg.duzey == 0) Uyg.sesDuzeyi(100) else Uyg.sesAc(!Uyg.sesAcik) }, Modifier.weight(1f), Uyg.sesVar, 2) { Ikon(if (Uyg.sesVar) Simge.ses else Simge.sessiz, renk = if (Uyg.sesVar) Color.White else r.yazi) }
                Arac("Sohbet", { k.eylem = false; Uyg.izlemeyeDon() }, Modifier.weight(1f), satir = 2) { Ikon(Simge.mesaj) }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Yazi("Fare", Modifier.weight(1f), 14.sp, r.soluk)
                if (!yatay && !Uyg.kutu) Yazi("Hareketleri göster", Modifier.clip(CircleShape).clickable(role = Role.Button) { k.eylem = false; k.alt = ""; Uyg.ayarla("rehber", 1); Uyg.goster++ }.padding(horizontal = 12.dp, vertical = 10.dp), 14.sp, r.simge, FontWeight.SemiBold)
            }
            FareAyari(kisa = true)
            Dugme("Kontrolü bırak, izlemeye dön", Modifier.fillMaxWidth(), r.yumusak, r.yazi, boy = 52.dp) { k.eylem = false; Uyg.izlemeyeDon() }
        }
    }
    k.yazi?.let { s ->
        Perde { k.yazi = null }
        Kart(Modifier.align(Alignment.Center).imePadding().padding(20.dp).widthIn(max = 380.dp).verticalScroll(rememberScrollState()), 26.dp, PaddingValues(20.dp), 14.dp) {
            Yazi("Bilgisayara yazılsın mı?", boy = 18.sp, kalin = FontWeight.Bold)
            Yazi(if (s.length > 300) s.take(300) + "…" else s, Modifier.fillMaxWidth().heightIn(max = if (yatay) 90.dp else 180.dp).clip(RoundedCornerShape(16.dp)).background(r.alan).verticalScroll(rememberScrollState()).padding(12.dp), 15.sp)
            Yazi(
                "Telefonda kopyaladığın yazı, bilgisayarda açık olan yere gider." + when {
                    Uyg.d.pano -> if (s.length > 300) " Toplam ${s.length} karakter." else ""
                    s.length > 4000 -> " Yalnızca ilk 4000 karakteri yazılır."
                    '\n' in s.trimEnd() -> " Satır sonlarında Enter'a basılır."
                    else -> ""
                },
                boy = 14.sp, renk = r.soluk,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Dugme("Vazgeç", Modifier.weight(1f), r.yumusak, r.yazi, boy = 50.dp) { k.yazi = null }
                Dugme("Yaz", Modifier.weight(1f), boy = 50.dp) { k.yazi = null; Uyg.yapistir(s) }
            }
        }
    }
}

/** Telefonun klavyesini acar, kapatir; kullanici kendi kapatirsa ekran da ona uyar. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun KlavyeBagi(k: Kumanda) {
    val gor = WindowInsets.isImeVisible
    var alan by remember { mutableStateOf<Girdi?>(null) }
    var goruldu by remember { mutableStateOf(false) }
    AndroidView({ Girdi(it).also { g -> alan = g } }, Modifier.size(1.dp))
    val acik = k.alt == "klavye"
    LaunchedEffect(acik, alan) {
        val g = alan ?: return@LaunchedEffect
        val m = g.context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        if (acik) { g.requestFocus(); delay(60); m.showSoftInput(g, 0) } else if (g.hasFocus()) { m.hideSoftInputFromWindow(g.windowToken, 0); g.clearFocus() }
    }
    LaunchedEffect(acik, gor) { if (!acik) goruldu = false else if (gor) goruldu = true else if (goruldu) k.alt = "" }
    val v = LocalView.current
    val ilk = remember { Uyg.d.titre }
    LaunchedEffect(Uyg.d.titre) { if (Uyg.d.titre != ilk) v.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS) }
}
