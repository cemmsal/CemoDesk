package com.cemodesk.mobil

import androidx.compose.foundation.layout.height
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.setProgress
import kotlin.math.roundToInt
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsIgnoringVisibility
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay

private val Gecis = tween<Dp>(250)

@Composable
fun Izle(ana: Ana?) {
    // Kontrolde ekranin tamami fare yuzeyidir: goruntunun cevresi, acik gorunumde de koyudur.
    val dolu = Uyg.kontrolde && !Uyg.d.oda && Uyg.d.kontrol && !Uyg.kutu
    CompositionLocalProvider(LocalRenk provides if (dolu) Koyu else LocalRenk.current) { Ekran(ana, dolu) }
}

/** Goruntu tek bir yuzeydedir; telefon donse de menuler gizlense de yalnizca yeri degisir. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Ekran(ana: Ana?, dolu: Boolean) = BoxWithConstraints(Modifier.fillMaxSize().background(Color.Black)) {
    val r = LocalRenk.current
    val (en, boy) = maxWidth to maxHeight
    val yatay = en > boy
    var menu by rememberSaveable { mutableStateOf(true) }
    var panel by remember { mutableStateOf(false) }
    var soru by remember { mutableStateOf(false) }
    var sohbet by rememberSaveable { mutableStateOf(true) }
    var dokunma by remember { mutableLongStateOf(0) }
    var oran by remember { mutableFloatStateOf(16f / 9) }
    val g = remember { Gorus() }
    val k = remember { Kumanda() }
    // Kontrol ekrani ayni goruntu yuzeyini kullanir: gecerken goruntu kesilmez.
    val kontrol = Uyg.kontrolde && !Uyg.d.oda
    val sende = kontrol && Uyg.d.kontrol
    val klavye = sende && k.alt == "klavye"

    LaunchedEffect(menu, yatay, kontrol, dolu) { ana?.ekran(true, yatay || !menu || dolu); if (kontrol) menu = true; if (!yatay && menu) g.sifirla() }
    LaunchedEffect(sende) { if (!sende) while (k.geri()) { } }
    val yuzey = Uyg.yuzey == 1
    // Hareketleri anlatan yazi: okunsun diye ilk dokunustan sonra biraz daha durur.
    var dokunuldu by remember { mutableStateOf(false) }
    LaunchedEffect(Uyg.rehber, Uyg.goster) { if (Uyg.rehber) { dokunuldu = false; if (dolu) g.sifirla() } }
    LaunchedEffect(dokunuldu) { if (dokunuldu && Uyg.rehber) { delay(6000); Uyg.ayarla("rehber", 0) } }
    // Yatayda menuler dokunulmazsa 4 saniyede kendiliginden gizlenir.
    LaunchedEffect(menu, yatay, panel, soru, dokunma, kontrol) { if (menu && yatay && !panel && !soru && !kontrol) { delay(4000); menu = false } }
    BackHandler { when { panel -> panel = false; soru -> soru = false; k.geri() -> {}; kontrol && !yatay -> Uyg.izlemeyeDon(); yatay -> ana?.yon(false); else -> soru = true } }

    val ust = WindowInsets.statusBarsIgnoringVisibility.asPaddingValues().calculateTopPadding()
    val nav = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
    val ime = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
    val (solk, kesik) = WindowInsets.displayCutout.asPaddingValues().let { it.calculateLeftPadding(LayoutDirection.Ltr) to it.calculateRightPadding(LayoutDirection.Ltr) }
    val bas = if (dolu) 56.dp else BAS
    // Ekranin tamami fare yuzeyiyken pencere, ust satirla menu arasindaki butun yerdir; goruntu ortasinda tam durur, buyuyunce doldurur.
    val tum = !yatay && dolu && k.alt != "tuslar"
    val altta = !yatay && (menu || kontrol)
    // Yatay kontrolde sagda dugmeler, altta tuslar durur; goruntu kalan yere sigar. Klavyeyle birlikte enine dolar, imleci izler.
    val dar = yatay && sende
    val px = if (dar) solk else 0.dp
    val pen = if (!dar) en else en - solk - kesik - if (klavye) 0.dp else RAF
    val kalan = boy - ust - bas
    // Dik duran monitorde goruntu, altindaki menulere yer birakir.
    val peh = if (!dar) (if (tum) (kalan - if (klavye) maxOf(ime, nav) + SERIT else nav + CUBUK).coerceAtLeast(60.dp) else if (altta) minOf(en / oran, kalan / 2) else boy) else if (klavye) (boy - ime - SERIT).coerceAtLeast(60.dp) else if (k.alt == "tuslar") boy - SERIT else boy
    val (gw, gh) = if ((dar && klavye) || pen / peh <= oran) pen to pen / oran else peh * oran to peh
    SideEffect { g.yerles(pen.value, peh.value, gw.value, gh.value) }
    // Yaziya yer yoksa kisaca ustte soylenir.
    val yersiz = dolu && Uyg.rehber && k.alt.isEmpty() && (yatay || (peh - gh) / 2 < ANLAT)
    LaunchedEffect(yersiz, Uyg.goster) { if (yersiz) Uyg.soyle(if (yuzey) "Parmağını gezdir, fare oynar. Dokun, tıklar." else "Dokunduğun yere tıklar.", 4000) }
    // Pencere kuculunce (klavye) imlec goruntunun disinda kalmasin.
    LaunchedEffect(peh, sende) { if (sende) imlecYeri(Uyg.imlec())?.let { g.izle(it.first, it.second) } }
    if (altta) Box(Modifier.fillMaxSize().background(r.zemin))
    val gy by animateDpAsState(if (altta) ust + bas else 0.dp, Gecis, label = "y")

    // Goruntu
    val (w, h) = gw * g.buyut to gh * g.buyut
    Box(Modifier.offset(px, gy).size(pen, peh).clipToBounds()) {
        // Pencereden buyuk olabilir: olcusu pencereyle sinirlanmaz.
        Box(Modifier.offset((pen - w) / 2 + g.x.dp, (peh - h) / 2 + g.y.dp).wrapContentSize(Alignment.TopStart, unbounded = true).size(w, h)) {
            if (ana != null) Yuzey { a, b -> ana.runOnUiThread { oran = a.toFloat() / b } } else Box(Modifier.fillMaxSize().background(Brush.linearGradient(listOf(Color(0xFF6A568F), Color(0xFF2F5D8C)))))
            if (!Uyg.d.oda) Imlec(Modifier.fillMaxSize(), if (sende) 1.35f else 1f) { x, y -> if (sende && (klavye || yuzey)) g.izle(x, y) }
        }
        val bos = (peh - gh) / 2
        val anlat by animateFloatAsState(if (dolu && !yatay && Uyg.rehber && k.alt.isEmpty() && g.buyut == 1f && bos >= ANLAT) 1f else 0f, tween(250), label = "anlat")
        if (anlat > 0f) Hareketler(Modifier.align(Alignment.BottomCenter).height(bos).alpha(anlat))
        // Kenardan baslayan hareket de farenindir, Android'in geri hareketi sayilmaz.
        if (sende) Box(Modifier.fillMaxSize().systemGestureExclusion().semantics { contentDescription = "Bilgisayarın ekranı" }.el(yuzey, g) { if (dolu) dokunuldu = true })
        if (kontrol) Bilgi()
    }
    if (!kontrol) Box(Modifier.fillMaxSize().semantics { contentDescription = "Menüleri göster ya da gizle" }
        .pointerInput(yatay, altta) {
            detectTapGestures(onDoubleTap = { if (!altta) { if (g.buyut > 1f) g.sifirla() else g.yakinlas(2f) } }) { menu = !menu; dokunma++ }
        }
        .pointerInput(altta) {
            if (!altta) detectTransformGestures { o, p, z, _ -> g.kaydir(z, p.x / density, p.y / density, o.x / density, o.y / density) }
        })
    val durum = when { Uyg.d.asama == "kopuk" -> "Yeniden bağlanıyor"; Uyg.d.gizli -> "Ekranını kararttı"; else -> null }
    if (durum != null) Box(Modifier.offset(px, if (altta) gy else 0.dp).size(pen, peh).semantics { testTag = "perde" }.background(Color(if (Uyg.d.gizli) 0xFF0B0F16 else 0xC8080B12)), Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Yazi(durum, boy = 17.sp, renk = Color.White, kalin = FontWeight.SemiBold)
            Yazi(if (Uyg.d.gizli) "Birazdan döner" else "Bir şey yapman gerekmiyor", boy = 14.sp, renk = Color(0xFFD5DDE8))
        }
    }

    // Karsi taraf paylasmiyorsa dugme bir sey degistiremez: nedenini gosteren panel acilir.
    val ses = { dokunma++; if (!Uyg.d.ses || Uyg.duzey == 0) panel = true else Uyg.sesAc(!Uyg.sesAcik) }

    // Ust menu yukari, alt menu asagi kayar.
    val yk by animateDpAsState(if (menu) 0.dp else -(ust + 110.dp), Gecis, label = "ust")
    val ak by animateDpAsState(if (menu) 0.dp else boy, tween(if (menu) 250 else 350), label = "alt")
    if (yatay && kontrol) {
        if (!sende) IstekSeridi(Modifier.align(Alignment.BottomCenter).padding(16.dp))
        else {
            if (!klavye) Raf(k, Modifier.padding(end = kesik)) { ana?.yon(false) }
            if (k.alt.isNotEmpty()) Serit(k, Modifier.align(Alignment.BottomStart).padding(bottom = if (klavye) ime else 0.dp, start = solk, end = if (klavye) kesik else RAF + kesik), uzun = true)
        }
    } else if (yatay) {
        if (yk > -(ust + 110.dp)) Row(Modifier.align(Alignment.TopCenter).offset(y = yk).padding(top = 14.dp).hap().padding(start = 20.dp), Arrangement.spacedBy(22.dp), Alignment.CenterVertically) {
            Column { Yazi(Uyg.kime, Modifier.widthIn(max = 220.dp), boy = 16.sp, renk = Color.White, kalin = FontWeight.SemiBold, satir = 1); Baglanti(Color(0xFFA7B4C9)) }
            Dugme("Bitir", zemin = Koyu.kirmizi, boy = 48.dp) { soru = true }
        }
        if (ak < boy) Column(Modifier.align(Alignment.BottomCenter).offset(y = ak).padding(bottom = 16.dp), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
            val son = Uyg.d.sohbet.lastOrNull()
            if (sohbet && son != null) Yazi(if (son.ben || son.kim.isEmpty()) son.yazi else "${son.kim.substringBefore(" (")}: ${son.yazi}", Modifier.widthIn(max = 420.dp).clip(CircleShape).background(Color(0xDC10141C)).padding(horizontal = 14.dp, vertical = 8.dp), 14.sp, Color.White, satir = 2)
            Row(Modifier.hap(), Arrangement.spacedBy(8.dp)) {
                if (!Uyg.d.oda) Yuvarlak("Bilgisayarı kontrol et", Koyu.yumusak, bas = { Uyg.kontrolEt() }) { Ikon(Simge.imlec, renk = Color.White) }
                if (Uyg.d.ekranlar > 1) Yuvarlak("Monitör değiştir", Koyu.yumusak, bas = { dokunma++; Uyg.emir(Cekirdek.EKRAN, (Uyg.d.ekran + 1) % Uyg.d.ekranlar) }) { Yazi("${Uyg.d.ekran + 1}", boy = 18.sp, renk = Color.White, kalin = FontWeight.Bold) }
                Yuvarlak("Sohbet", if (sohbet) Koyu.mavi else Koyu.yumusak, bas = { dokunma++; sohbet = !sohbet }) { Ikon(Simge.mesaj, renk = Color.White) }
                Yuvarlak(if (!Uyg.d.ses) "Ses paylaşılmıyor" else if (Uyg.sesVar) "Sesi kapat" else "Sesi aç", Koyu.yumusak, bas = ses) { Ikon(if (Uyg.sesVar) Simge.ses else Simge.sessiz, renk = Color.White) }
                Yuvarlak("Görüntü ve ses", Koyu.yumusak, bas = { panel = true }) { Ikon(Simge.kalite, renk = Color.White) }
                Yuvarlak("Dikey görünüme dön", Koyu.yumusak, bas = { ana?.yon(false) }) { Ikon(Simge.kucuk, renk = Color.White) }
            }
        }
    } else {
        val yakin = @Composable { b: Dp -> Yuvarlak(if (g.buyut > 1f) "Görüntüyü sığdır" else "Görüntüyü büyüt", r.yumusak, b, { if (g.buyut > 1f) g.sifirla() else { g.yakinlas((peh / gh).coerceIn(2f, 3f)); imlecYeri(Uyg.imlec())?.let { g.izle(it.first, it.second) } } }) { Ikon(if (g.buyut > 1f) Simge.sigdir else Simge.buyut) } }
        if (dolu) Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 12.dp, top = ust + 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Row(Modifier.weight(1f), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Box(Modifier.size(8.dp).clip(CircleShape).background(baglanti(r).first))
                Yazi(Uyg.kime, Modifier.weight(1f, false), 16.sp, kalin = FontWeight.SemiBold, satir = 1)
                val t = tutulanlar()
                if (t.isNotEmpty()) Yazi("$t basılı", Modifier.clip(CircleShape).background(r.mavi).padding(horizontal = 10.dp, vertical = 3.dp), 13.sp, Color.White, FontWeight.SemiBold, satir = 1)
            }
            yakin(44.dp)
            Dugme("Bitir", zemin = r.kirmizi, boy = 44.dp) { soru = true }
        } else Row(Modifier.fillMaxWidth().offset(y = yk).padding(start = 16.dp, end = 16.dp, top = ust + 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Harf(Uyg.kime.ifEmpty { "?" }, 40.dp)
            Column(Modifier.weight(1f)) { Yazi(Uyg.kime, boy = 17.sp, kalin = FontWeight.SemiBold, satir = 1); if (kontrol && Uyg.d.asama != "kopuk") Yazi(kontrolDurumu(), boy = 13.sp, renk = if (sende) r.iyi else r.soluk, satir = 1) else Baglanti(r.soluk) }
            if (sende) yakin(46.dp)
            Dugme("Bitir", zemin = r.kirmizi, boy = 46.dp) { if (kontrol) soru = true else Uyg.bitir() }
        }
        if (kontrol) Column(Modifier.fillMaxSize().padding(top = ust + bas + peh)) {
            if (sende) KontrolAlti(k, g)
            else Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 24.dp, vertical = 28.dp), Arrangement.spacedBy(14.dp)) { Istek() }
        } else if (ak < boy) Column(Modifier.fillMaxSize().offset(y = ak).padding(top = ust + BAS + peh).imePadding().navigationBarsPadding().padding(16.dp), Arrangement.spacedBy(12.dp)) {
            Sohbet(Modifier.weight(1f))
            Kart(kose = 28.dp, ic = PaddingValues(horizontal = 6.dp, vertical = 10.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (!Uyg.d.oda) Arac("Kontrol", { Uyg.kontrolEt() }, Modifier.weight(1f)) { Ikon(Simge.imlec) }
                    if (Uyg.d.ekranlar > 1) Arac("Monitör", { Uyg.emir(Cekirdek.EKRAN, (Uyg.d.ekran + 1) % Uyg.d.ekranlar) }, Modifier.weight(1f)) { Yazi("${Uyg.d.ekran + 1}", boy = 18.sp, kalin = FontWeight.Bold) }
                    Arac(if (!Uyg.d.ses) "Ses yok" else if (Uyg.sesVar) "Ses" else "Ses kapalı", ses, Modifier.weight(1f)) { Ikon(if (Uyg.sesVar) Simge.ses else Simge.sessiz) }
                    Arac("Ayar", { panel = true }, Modifier.weight(1f)) { Ikon(Simge.kalite) }
                    Arac("Tam ekran", { ana?.yon(true) }, Modifier.weight(1f)) { Ikon(Simge.tam) }
                }
            }
        }
    }
    if (sende) { KontrolPencereleri(k, yatay); KlavyeBagi(k) }
    if (panel) Kalite { panel = false }
    if (soru) Soru(kontrol) { soru = false }
}

/** Dikeyde ust satirin boyu. */
private val BAS = 66.dp
/** Hareketleri anlatan yazinin sigdigi en az yer. */
private val ANLAT = 120.dp
/** Klavyenin ustundeki tus seridinin boyu. */
private val SERIT = 56.dp

/** Cekirdegin verdigi imlec yeri, ekranin 0..1'i. */
private fun imlecYeri(k: Long) = if (k < 0) null else (k shr 16) / 65535f to (k and 0xffff) / 65535f

@Composable
private fun Modifier.hap() = clip(CircleShape).background(Koyu.kart).border(1.dp, Koyu.cizgi, CircleShape).padding(6.dp)

/** Baglantinin hali: noktanin rengi ve yazisi. */
private fun baglanti(r: Renk): Pair<Color, String> {
    val o = Uyg.olcum
    return when {
        Uyg.d.asama == "kopuk" -> r.uyari to "Bağlantı koptu"
        !o.dogrudan -> r.uyari to "Yavaş yol"
        Uyg.d.oda && Uyg.d.kalanDk > 0 -> r.iyi to "Oda, ${Uyg.d.kalanDk} dk kaldı"
        else -> r.iyi to "Bağlantı iyi"
    }
}

@Composable
private fun Baglanti(renk: Color) {
    val (n, s) = baglanti(LocalRenk.current)
    Row(horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) { Box(Modifier.size(8.dp).clip(CircleShape).background(n)); Yazi(s, boy = 13.sp, renk = renk, satir = 1) }
}

@Composable
fun Arac(ad: String, bas: () -> Unit, m: Modifier, secili: Boolean = false, satir: Int = 1, ic: @Composable () -> Unit) {
    val r = LocalRenk.current
    Column(m.clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = bas).padding(vertical = 2.dp), Arrangement.spacedBy(5.dp), Alignment.CenterHorizontally) {
        Box(Modifier.size(56.dp, 44.dp).clip(CircleShape).background(if (secili) r.mavi else r.yumusak), Alignment.Center) { ic() }
        // Cok buyuk yazi ayarinda kelime ortadan bolunmesin.
        val y = LocalDensity.current
        CompositionLocalProvider(LocalDensity provides Density(y.density, y.fontScale.coerceAtMost(1.1f))) { Yazi(ad, if (satir > 1) Modifier.padding(horizontal = 6.dp) else Modifier, 12.sp, satir = satir, orta = true) }
    }
}

@Composable
private fun Sohbet(m: Modifier) {
    val r = LocalRenk.current
    val y = Uyg.taslak
    // Kopukken yazilan kaybolmasin: kutuda kalir, baglanti donunce gonderilir.
    val acik = Uyg.d.asama == "izliyor"
    val gonder = { if (acik && y.isNotBlank()) { Uyg.yaz(y.trim()); Uyg.taslak = "" } }
    Column(m, Arrangement.spacedBy(10.dp)) {
        Yazi(if (Uyg.d.oda) "Sohbeti odadaki ${Uyg.d.odadakiler.size} kişi görür" else "Sohbeti yalnızca ikiniz görürsünüz", Modifier.fillMaxWidth(), 13.sp, r.soluk, orta = true, satir = 1)
        LazyColumn(Modifier.weight(1f).fillMaxWidth(), reverseLayout = true, verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.Bottom)) {
            val l = Uyg.d.sohbet.asReversed()
            itemsIndexed(l) { i, s ->
                Column(Modifier.fillMaxWidth(), horizontalAlignment = when { s.ben -> Alignment.End; s.kim.isEmpty() -> Alignment.CenterHorizontally; else -> Alignment.Start }) {
                    // Ters listede ayri durursa mesajin altina duserdi.
                    if (l.getOrNull(i + 1)?.gun != s.gun) Yazi(s.gun, Modifier.fillMaxWidth().padding(vertical = 6.dp), 12.sp, r.soluk, orta = true)
                    if (Uyg.d.oda && !s.ben && s.kim.isNotEmpty()) Yazi(s.kim, Modifier.padding(start = 12.dp, bottom = 2.dp), 12.sp, r.soluk)
                    Row(Modifier.widthIn(max = 280.dp).clip(RoundedCornerShape(18.dp)).background(if (s.ben) r.mavi else if (s.kim.isEmpty()) Color.Transparent else r.yumusak).padding(horizontal = 14.dp, vertical = 9.dp).semantics(mergeDescendants = true) { }, Arrangement.spacedBy(8.dp)) {
                        Yazi(s.yazi, Modifier.weight(1f, false).alignBy(LastBaseline), 15.sp, if (s.ben) Color.White else if (s.kim.isEmpty()) r.soluk else r.yazi)
                        Yazi(s.saat, Modifier.alignBy(LastBaseline), 11.sp, if (s.ben) Color.White.copy(alpha = .85f) else r.soluk, satir = 1)
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Alan(y, { Uyg.taslak = it.take(300) }, "Mesaj yaz", Modifier.weight(1f), 16.sp, 48.dp, tus = KeyboardOptions(imeAction = ImeAction.Send), islem = KeyboardActions(onSend = { gonder() }))
            Yuvarlak(if (acik) "Gönder" else "Bağlantı bekleniyor", if (acik) r.mavi else r.soluk, 48.dp, { gonder() }) { Ikon(Simge.gonder, 20.dp, Color.White) }
        }
    }
}

@Composable
private fun Surgu(deger: Int, m: Modifier, sec: (Int) -> Unit) {
    val r = LocalRenk.current
    val son by rememberUpdatedState(sec)
    Canvas(m.height(48.dp).semantics {
        contentDescription = "Ses düzeyi"
        progressBarRangeInfo = ProgressBarRangeInfo(deger.toFloat(), 0f..100f)
        setProgress { son(it.roundToInt()); true }
    }.pointerInput(Unit) {
        val yer = { x: Float -> son(((x - 12.dp.toPx()) / (size.width - 24.dp.toPx()) * 100).roundToInt().coerceIn(0, 100)) }
        awaitEachGesture {
            val p = awaitFirstDown(); p.consume(); yer(p.position.x)
            drag(p.id) { it.consume(); yer(it.position.x) }
        }
    }) {
        val (k, y) = 12.dp.toPx() to size.height / 2
        val x = k + (size.width - 2 * k) * deger / 100
        drawLine(r.yumusak, Offset(k, y), Offset(size.width - k, y), 6.dp.toPx(), StrokeCap.Round)
        if (deger > 0) drawLine(r.mavi, Offset(k, y), Offset(x, y), 6.dp.toPx(), StrokeCap.Round)
        drawCircle(r.mavi, k, Offset(x, y))
        drawCircle(Color.White, k * .45f, Offset(x, y))
    }
}

@Composable
private fun BoxScope.Kalite(kapat: () -> Unit) {
    val r = LocalRenk.current
    Box(Modifier.fillMaxSize().background(Color(0x66000000)).pointerInput(Unit) { detectTapGestures { kapat() } })
    val s = RoundedCornerShape(topStart = 30.dp, topEnd = 30.dp)
    Column(Modifier.align(Alignment.BottomCenter).widthIn(max = 520.dp).fillMaxWidth().clip(s).background(r.kart).border(1.dp, r.cizgi, s).pointerInput(Unit) { detectTapGestures { } }.navigationBarsPadding().padding(start = 20.dp, end = 20.dp, top = 18.dp, bottom = 18.dp)) {
        Yazi(if (Uyg.d.oda) "Ses" else "Görüntü ve ses", boy = 20.sp, kalin = FontWeight.Bold)
        Row(Modifier.fillMaxWidth().heightIn(min = 62.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Ikon(if (Uyg.sesVar) Simge.ses else Simge.sessiz)
            if (Uyg.d.ses) Surgu(if (Uyg.sesAcik) Uyg.duzey else 0, Modifier.weight(1f)) { Uyg.sesDuzeyi(it) }
            else Yazi(if (Uyg.d.oda) "Oda sahibi bilgisayarının sesini paylaşmıyor." else "Bilgisayarın sesi paylaşılmıyor. Oradaki CemoDesk'te üstteki Ses'e basılınca gelir.", Modifier.weight(1f), 15.sp, r.soluk)
        }
        // Odada kaliteyi oda sahibinin bilgisayari ayarlar.
        if (!Uyg.d.oda) listOf(Triple(4, "Otomatik", "En iyisi, internetine göre kendisi ayarlar"), Triple(2, "Akıcı", "720p, önce kare hızı"), Triple(3, "Tasarruf", "540p, daha az internet harcar")).forEach { (v, a, n) ->
            Cizgi()
            Row(Modifier.fillMaxWidth().clickable(role = Role.RadioButton) { Uyg.kaliteSec(v); kapat() }.heightIn(min = 62.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) { Yazi(a, kalin = FontWeight.SemiBold); Yazi(n, boy = 13.sp, renk = r.soluk) }
                Box(Modifier.size(24.dp).clip(CircleShape).border(if (Uyg.kalite == v) 8.dp else 2.dp, if (Uyg.kalite == v) r.mavi else r.kapali, CircleShape))
            }
        }
        val o = Uyg.olcum
        Yazi("Şu an ${o.kare} kare/sn, ${o.ms} ms gecikme, %.1f Mbit".format(java.util.Locale.forLanguageTag("tr"), o.mbit) + "\nAçıldığından beri ${o.toplamMb} MB", Modifier.padding(top = 6.dp).fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(r.alan).padding(12.dp), 13.sp, r.soluk)
    }
}

@Composable
private fun BoxScope.Soru(kontrol: Boolean, kapat: () -> Unit) {
    val r = LocalRenk.current
    Box(Modifier.fillMaxSize().background(Color(0x80000000)).pointerInput(Unit) { detectTapGestures { kapat() } })
    Kart(Modifier.align(Alignment.Center).widthIn(max = 320.dp), 26.dp, PaddingValues(20.dp), 16.dp) {
        Yazi(if (kontrol) "Bağlantı bitsin mi?" else "İzlemeyi bitir?", Modifier.fillMaxWidth(), 18.sp, kalin = FontWeight.SemiBold, orta = true)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Dugme("Devam et", Modifier.weight(1f), r.yumusak, r.yazi, boy = 50.dp) { kapat() }
            Dugme("Bitir", Modifier.weight(1f), r.kirmizi, boy = 50.dp) { kapat(); Uyg.bitir() }
        }
    }
}

@Composable
private fun Yuzey(boyut: (Int, Int) -> Unit) = AndroidView(modifier = Modifier.fillMaxSize(), factory = { c ->
    SurfaceView(c).apply {
        holder.addCallback(object : SurfaceHolder.Callback {
            var z: Cozucu? = null
            override fun surfaceCreated(h: SurfaceHolder) { z = Cozucu(h.surface, boyut) }
            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, b: Int) {}
            override fun surfaceDestroyed(h: SurfaceHolder) { z?.bitir(); z = null }
        })
    }
})

/** Karsinin imleci goruntuye gomulu gelmez, burada cizilir: ekran durgunken bile akici kayar. */
@Composable
private fun Imlec(m: Modifier, buyuk: Float, oynadi: (Float, Float) -> Unit) {
    var k by remember { mutableLongStateOf(-1) }
    val son by rememberUpdatedState(oynadi)
    LaunchedEffect(Unit) { while (true) withFrameNanos { val y = Uyg.imlec(); if (y != k) { k = y; imlecYeri(y)?.let { son(it.first, it.second) } } } }
    val p = remember { Path().apply { moveTo(0f, 0f); lineTo(0f, 17f); lineTo(4f, 13.2f); lineTo(6.6f, 19f); lineTo(9f, 18f); lineTo(6.4f, 12.3f); lineTo(12f, 12f); close() } }
    Canvas(m) {
        imlecYeri(k)?.let { translate(it.first * size.width, it.second * size.height) {
            // Parmakla kullanirken kucuk ekranda kolay gorulsun.
            scale(buyuk, buyuk, Offset.Zero) { drawPath(p, Color.White); drawPath(p, Color.Black, style = Stroke(1.2f)) }
        } }
    }
}
