package com.cemodesk.mobil

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.graphics.vector.toPath
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Renkler PC programindakilerle ayni (src/look.rs). */
class Renk(val zemin: Color, val kart: Color, val alan: Color, val cizgi: Color, val yazi: Color, val soluk: Color, val mavi: Color, val simge: Color, val yumusak: Color, val iyi: Color, val uyari: Color, val kotu: Color, val kirmizi: Color, val kapali: Color, val acik: Boolean)

val Koyu = Renk(Color(0xFF10141C), Color(0xFF1A202C), Color(0xFF111620), Color(0xFF333E52), Color(0xFFF1F5F9), Color(0xFFA7B4C9), Color(0xFF2563EB), Color(0xFF93C5FD), Color(0xFF2A3447), Color(0xFF4ADE9A), Color(0xFFFBBF50), Color(0xFFFF858B), Color(0xFFC92D3B), Color(0xFF54627C), false)
val Acik = Renk(Color(0xFFF3F6FA), Color.White, Color(0xFFF1F4F9), Color(0xFFD5DDE8), Color(0xFF172033), Color(0xFF526076), Color(0xFF1D58D1), Color(0xFF1D4EB4), Color(0xFFE9EEF6), Color(0xFF117445), Color(0xFF925305), Color(0xFFB91C29), Color(0xFFC22331), Color(0xFF96A3B7), true)
val LocalRenk = staticCompositionLocalOf { Koyu }

@Composable
fun renkSec(tema: Int) = if (tema == 1 || tema == 0 && !isSystemInDarkTheme()) Acik else Koyu

private val kisiRenk = listOf(0xFFB04A26, 0xFF0F766E, 0xFFA23FB8, 0xFF2F6FB0, 0xFF8A5A00, 0xFFB03060).map { Color(it) }

private fun daire(x: Float, y: Float, r: Float) = "M${x - r},${y}a$r,$r 0 1,0 ${2 * r},0a$r,$r 0 1,0 ${-2 * r},0"

object Simge {
    val kisi = daire(12f, 8f, 3.8f) + "M4.5,20c0,-4 3.3,-6.3 7.5,-6.3s7.5,2.3 7.5,6.3"
    val numara = "M9,4L7.5,20M16.5,4L15,20M4.5,9h16M3.5,15h16"
    val ayar = "M4,7h9M17,7h3M4,17h3M11,17h9" + daire(15f, 7f, 2.2f) + daire(9f, 17f, 2.2f)
    val goz = "M2.5,12S6,5.5 12,5.5S21.5,12 21.5,12S18,18.5 12,18.5S2.5,12 2.5,12Z" + daire(12f, 12f, 3f)
    val gozKapali = goz + "M4.5,4.5l15,15"
    val kalite = "M4,18V13M9.3,18V9.5M14.7,18V6.5M20,18V4"
    val mesaj = "M4,5.5h16v11H9.5L5.5,20v-3.5H4Z"
    val tam = "M4,9V4h5M20,9V4h-5M4,15v5h5M20,15v5h-5"
    val kucuk = "M9,4v5H4M15,4v5h5M9,20v-5H4M15,20v-5h5"
    val gonder = "M4,12L20,4.5L15.5,20L11.7,13.700Z"
    val ses = "M4,9.500h3.500L12,5.500v13l-4.500,-4H4ZM15.500,9a4.200,4.200 0 0,1 0,6M18,6.500a7.800,7.800 0 0,1 0,11"
    val sessiz = "M4,9.500h3.500L12,5.500v13l-4.500,-4H4ZM15.500,9.500l5,5M20.500,9.500l-5,5"
    val saat = daire(12f, 12f, 8.5f) + "M12,7.5V12l3,2"
    val kilit = "M7.5,10.5h9a2.5,2.5 0 0,1 2.5,2.5v4.5a2.5,2.500 0 0,1 -2.5,2.5h-9a2.5,2.5 0 0,1 -2.5,-2.5v-4.5a2.5,2.5 0 0,1 2.5,-2.5ZM8,10.5V8a4,4 0 0,1 8,0v2.5"
    val grup = daire(9f, 8f, 3.2f) + "M3,19c0,-3.2 2.6,-5.2 6,-5.2s6,2 6,5.2M16,5.2a3.2,3.2 0 0,1 0,5.8M17.5,14.2c2.2,.6 3.7,2.3 3.7,4.8"
    val uyari = daire(12f, 12f, 8.5f) + "M12,7.5v5.5M12,16.3v.1"
    val yildiz = "M12,3.5l2.6,5.4l5.9,.8l-4.3,4.1l1,5.900L12,16.900l-5.200,2.800l1,-5.900l-4.300,-4.100l5.900,-.8Z"
    val ara = daire(10.5f, 10.5f, 6f) + "M15,15l5,5"
    val gecmis = "M4.5,12a7.700,7.700 0 1,0 2.300,-5.500L4.500,8.800M4.500,4.500v4.300h4.300M12.200,8v4.400l3,1.800"
    val nokta = daire(12f, 5f, .7f) + daire(12f, 12f, .7f) + daire(12f, 19f, .7f)
    val cop = "M5,7h14M10,7V4.500h4V7M7,7l.8,12.500h8.4L17,7"
    val imlec = "M6 3.500l12.500 8-5.700 1.200L10 18.500Z"
    val klavye = "M5 6h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2ZM7 10h.01M10.300 10h.01M13.700 10h.01M17 10h.01M8 14h8"
    val tuslar = "M6 4h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM15 4h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2h-3a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM6 13h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2ZM15 13h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2h-3a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2Z"
    val eylem = "M13 3 5.500 13.500H11L10 21l8-11h-5.500Z"
    val yapistir = "M9 5H7a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2M9 3.500h6v3H9ZM12 10v6M9 13h6"
    val kopyala = "M10 8h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2ZM16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"
    val kes = "M6 4.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5ZM6 14.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5ZM8.200 8.400 20 17M8.200 15.600 20 7"
    val gerial = "M8 4.500 4 8.500l4 4M4 8.500h10a5.500 5.500 0 0 1 0 11h-3"
    val yinele = "M16 4.500l4 4-4 4M20 8.500H10a5.500 5.500 0 0 0 0 11h3"
    val gorev = "M3 12h4l3-7 4 14 3-7h4"
    val masaustu = "M5 4.500h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2ZM9 20h6M12 16.500V20"
    val degistir = "M5.500 4h7a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM8.500 16v1.500a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2V11a2 2 0 0 0-2-2H18"
    val casagi = "M6 9.500l6 6 6-6"
    val cyukari = "M6 14.500l6-6 6 6"
    val okYukari = "M12,19V5M6,11l6,-6l6,6"
    val okAsagi = "M12,5v14M6,13l6,6l6,-6"
    val okSol = "M19,12H5M11,6l-6,6l6,6"
    val okSag = "M5,12h14M13,6l6,6l-6,6"
    private val buyutec = daire(10.5f, 10.5f, 6f) + "M15,15l5,5M8,10.5h5"
    val sigdir = buyutec
    val buyut = buyutec + "M10.5,8v5"
    val tikla = daire(12f, 12f, 2.5f) + daire(12f, 12f, 7.5f)
    val surukle = "M8,12h9M13.5,8l4,4l-4,4M5,8v8"
    val basiliTut = daire(12f, 12f, 2.5f) + "M12,3.5v2M12,18.5v2M3.5,12h2M18.5,12h2"
    val kaydir = "M8.5,19V5M5.5,8l3,-3l3,3M15.5,5v14M12.5,16l3,3l3,-3"
    val parmakAc = "M14,10l6,-6M20,9V4h-5M10,14l-6,6M4,15v5h5"
}

@Composable
fun Ikon(yol: String, boy: Dp = 22.dp, renk: Color = LocalRenk.current.yazi, dolu: Boolean = false) {
    val p = remember(yol) { addPathNodes(yol).toPath() }
    Canvas(Modifier.size(boy)) {
        val o = size.width / 24f
        scale(o, o, androidx.compose.ui.geometry.Offset.Zero) { if (dolu) drawPath(p, renk); drawPath(p, renk, style = Stroke(1.9f, cap = StrokeCap.Round, join = StrokeJoin.Round)) }
    }
}

@Composable
fun Yazi(s: String, m: Modifier = Modifier, boy: TextUnit = 16.sp, renk: Color = LocalRenk.current.yazi, kalin: FontWeight = FontWeight.Normal, orta: Boolean = false, satir: Int = Int.MAX_VALUE) =
    BasicText(s, m, TextStyle(color = renk, fontSize = boy, fontWeight = kalin, lineHeight = boy * 1.35f, textAlign = if (orta) TextAlign.Center else TextAlign.Start), maxLines = satir, overflow = TextOverflow.Ellipsis)

@Composable
fun Baslik(s: String, m: Modifier = Modifier, orta: Boolean = false) = Yazi(s, m.semantics { }, 28.sp, kalin = FontWeight.Bold, orta = orta)

@Composable
fun Dugme(s: String, m: Modifier = Modifier, zemin: Color = LocalRenk.current.mavi, renk: Color = Color.White, acik: Boolean = true, cerceve: Color? = null, ikon: String? = null, boy: Dp = 56.dp, bas: () -> Unit) {
    val r = LocalRenk.current
    val (z, y) = if (acik) zemin to renk else r.yumusak to r.soluk
    Row(
        m.heightIn(min = boy).clip(CircleShape).background(z).then(if (cerceve != null) Modifier.border(BorderStroke(1.dp, cerceve), CircleShape) else Modifier)
            .clickable(acik, role = Role.Button, onClick = bas).padding(horizontal = 20.dp),
        Arrangement.Center, Alignment.CenterVertically,
    ) {
        if (ikon != null) { Ikon(ikon, renk = y); Box(Modifier.size(9.dp)) }
        Yazi(s, boy = if (boy > 50.dp) 17.sp else 15.sp, renk = y, kalin = FontWeight.SemiBold, orta = true)
    }
}

@Composable
fun Yuvarlak(ad: String, zemin: Color, boy: Dp = 50.dp, bas: () -> Unit, ic: @Composable () -> Unit) =
    Box(Modifier.size(boy).clip(CircleShape).background(zemin).clickable(role = Role.Button, onClick = bas).semantics { contentDescription = ad }, Alignment.Center) { ic() }

@Composable
fun Anahtar(ad: String, ne: String, acik: Boolean, bas: () -> Unit) {
    val r = LocalRenk.current
    Row(Modifier.fillMaxWidth().clickable(role = Role.Switch, onClick = bas).semantics { toggleableState = ToggleableState(acik) }.heightIn(min = 56.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) { Yazi(ad); Yazi(ne, boy = 13.sp, renk = r.soluk) }
        Box(Modifier.size(50.dp, 30.dp).clip(CircleShape).background(if (acik) r.mavi else r.kapali).padding(3.dp), if (acik) Alignment.CenterEnd else Alignment.CenterStart) { Box(Modifier.size(24.dp).clip(CircleShape).background(Color.White)) }
    }
}

@Composable
fun Kart(m: Modifier = Modifier, kose: Dp = 22.dp, ic: PaddingValues = PaddingValues(16.dp), ara: Dp = 0.dp, icerik: @Composable ColumnScope.() -> Unit) {
    val r = LocalRenk.current
    val s = RoundedCornerShape(kose)
    Column(m.fillMaxWidth().clip(s).background(r.kart).border(1.dp, r.cizgi, s).padding(ic), Arrangement.spacedBy(ara), content = icerik)
}

private fun renkOf(ad: String) = kisiRenk[(ad.sumOf { it.code }).mod(kisiRenk.size)]
private fun bas(ad: String) = ad.take(1).uppercase(java.util.Locale.forLanguageTag("tr"))

/** Kisinin kapagi: kendi renginde tepeler ve bas harfi. Gercek ekranin resmi bilerek saklanmaz. */
@Composable
fun Kapak(ad: String, m: Modifier = Modifier) {
    val k = renkOf(ad); val n = ad.sumOf { it.code }
    Box(m.background(androidx.compose.ui.graphics.Brush.verticalGradient(listOf(androidx.compose.ui.graphics.lerp(k, Color.White, .22f), k))), Alignment.Center) {
        Canvas(Modifier.matchParentSize()) {
            val (w, h) = size.width to size.height; val t = (n % 5) / 10f
            fun tepe(y: Float, x: Float, a: Float) = drawPath(androidx.compose.ui.graphics.Path().apply {
                moveTo(0f, h * (y + .12f)); cubicTo(w * (x - .2f), h * (y - .1f), w * x, h * (y - .12f), w * (x + .15f), h * y); cubicTo(w * (x + .3f), h * (y + .12f), w * .9f, h * (y - .06f), w, h * (y + .02f)); lineTo(w, h); lineTo(0f, h); close()
            }, Color.Black.copy(alpha = a))
            drawCircle(Color.White.copy(alpha = .16f), w * .13f, androidx.compose.ui.geometry.Offset(w * (.2f + t * .3f), h * .24f))
            tepe(.66f, .3f + t, .12f); tepe(.82f, .6f - t, .16f)
        }
        Yazi(bas(ad), boy = 34.sp, renk = Color.White, kalin = FontWeight.Bold)
    }
}

@Composable
fun Harf(ad: String, boy: Dp) =
    Box(Modifier.size(boy).clip(CircleShape).background(renkOf(ad)), Alignment.Center) {
        Yazi(bas(ad), boy = (boy.value * .44f).sp, renk = Color.White, kalin = FontWeight.SemiBold)
    }

@Composable
fun Alan(deger: String, yaz: (String) -> Unit, ornek: String, m: Modifier = Modifier, boy: TextUnit = 17.sp, yukseklik: Dp = 52.dp, orta: Boolean = false, tus: KeyboardOptions = KeyboardOptions.Default, islem: KeyboardActions = KeyboardActions.Default, gizli: Boolean = false, kenar: Dp = 18.dp) {
    val r = LocalRenk.current
    val s = RoundedCornerShape(if (orta) 18.dp else 26.dp)
    val st = TextStyle(color = r.yazi, fontSize = boy, fontWeight = if (boy > 20.sp) FontWeight.SemiBold else FontWeight.Normal, textAlign = if (orta) TextAlign.Center else TextAlign.Start)
    BasicTextField(deger, yaz, m.semantics { contentDescription = ornek }, textStyle = st, singleLine = true, keyboardOptions = tus, keyboardActions = islem, visualTransformation = if (gizli) PasswordVisualTransformation() else VisualTransformation.None, cursorBrush = SolidColor(r.mavi)) { ic ->
        Box(Modifier.heightIn(min = yukseklik).clip(s).background(r.alan).border(1.dp, r.cizgi, s).padding(horizontal = kenar, vertical = 10.dp), if (orta) Alignment.Center else Alignment.CenterStart) {
            if (deger.isEmpty()) BasicText(ornek, Modifier.fillMaxWidth(), st.copy(color = r.soluk.copy(alpha = .75f)))
            ic()
        }
    }
}
