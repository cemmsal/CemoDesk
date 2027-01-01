package com.cemodesk.mobil

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
fun Uygulama(ana: Ana?) {
    val r = renkSec(Uyg.tema)
    CompositionLocalProvider(LocalRenk provides r) {
        val a = Uyg.d.asama
        val izliyor = a == "izliyor" || a == "kopuk"
        LaunchedEffect(izliyor, r.acik) {
            if (!izliyor) { ana?.ekran(false, false); ana?.yon(null) }
            ana?.simgeler(r.acik && !izliyor)
        }
        Box(Modifier.fillMaxSize().background(r.zemin)) {
            when {
                izliyor -> Izle(ana)
                Uyg.takma.isBlank() -> AdSor()
                a == "ariyor" || a == "onay" -> Bekle(a == "onay")
                Uyg.kapandi -> Sonuc(Simge.saat, "Bağlantı kapandı", (if (Uyg.sure == 0) "Uygulamadan çıktın." else "CemoDesk ${Uyg.sure} dakika arka planda kaldı.") + " Pilin ve internetin boşa gitmesin diye bağlantıyı bitirdim.", "Yeniden bağlan")
                a == "bitti" -> Sonuc(Simge.uyari, "Bağlantı yok", Uyg.d.neden, "Yeniden dene")
                else -> Sekmeler()
            }
        }
    }
}

@Composable
private fun AdSor() {
    var ad by rememberSaveable { mutableStateOf("") }
    Column(Modifier.fillMaxSize().safeDrawingPadding().imePadding().padding(28.dp), Arrangement.spacedBy(16.dp, Alignment.CenterVertically)) {
        Baslik("Adın ne olsun?")
        Yazi("Bir arkadaşına bağlanmak istediğinde onun ekranında bu ad görünür.", renk = LocalRenk.current.soluk)
        Alan(ad, { ad = it.take(24) }, "Takma adın", Modifier.fillMaxWidth(), yukseklik = 58.dp)
        Dugme("Devam", Modifier.fillMaxWidth(), acik = ad.isNotBlank()) { Uyg.takmaYaz(ad.trim()) }
    }
}

@Composable
private fun Sekmeler() {
    BackHandler(Uyg.sekme != 0) { Uyg.sekme = 0 }
    Box(Modifier.fillMaxSize().safeDrawingPadding()) {
        Column(Modifier.align(Alignment.TopCenter).widthIn(max = 560.dp).fillMaxSize().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, top = 22.dp, bottom = 110.dp), Arrangement.spacedBy(18.dp)) {
            when (Uyg.sekme) { 0 -> Arkadaslar(); 1 -> Numara(); else -> Ayarlar() }
        }
        val r = LocalRenk.current
        Row(Modifier.align(Alignment.BottomCenter).padding(horizontal = 20.dp, vertical = 12.dp).widthIn(max = 420.dp).fillMaxWidth().clip(CircleShape).background(r.kart).border(1.dp, r.cizgi, CircleShape).padding(6.dp), Arrangement.spacedBy(4.dp)) {
            listOf(Simge.kisi to "Arkadaşlar", Simge.numara to "Numara", Simge.ayar to "Ayarlar").forEachIndexed { i, (s, ad) ->
                val sec = Uyg.sekme == i
                Column(Modifier.weight(1f).clip(CircleShape).background(if (sec) r.yumusak else Color.Transparent).clickable(role = Role.Tab) { Uyg.sekme = i }.padding(vertical = 7.dp), Arrangement.spacedBy(2.dp), Alignment.CenterHorizontally) {
                    Ikon(s, renk = if (sec) r.yazi else r.soluk)
                    Yazi(ad, boy = 12.sp, renk = if (sec) r.yazi else r.soluk, kalin = FontWeight.SemiBold, satir = 1)
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.Arkadaslar() {
    val r = LocalRenk.current
    val l = Uyg.arkadaslar
    var silinecek by remember { mutableStateOf<Arkadas?>(null) }
    Baslik("Kimi izleyelim?")
    if (!Uyg.d.hazir) Yazi("İnternete bağlanıyor...", boy = 14.sp, renk = r.soluk)
    if (l.isEmpty()) {
        Kart(kose = 28.dp, ara = 14.dp, ic = androidx.compose.foundation.layout.PaddingValues(20.dp)) {
            Yazi("Henüz kimse yok", boy = 20.sp, kalin = FontWeight.Bold)
            Yazi("Arkadaşının bilgisayarında yazan 9 haneli numarayla bağlan. Sonra burada tek dokunuşla açılır.", boy = 15.sp, renk = r.soluk)
            Dugme("Numarayla bağlan", Modifier.fillMaxWidth(), ikon = Simge.numara) { Uyg.sekme = 1 }
        }
        return
    }
    val ilk = l[0]
    Kart(kose = 28.dp, ara = 18.dp, ic = androidx.compose.foundation.layout.PaddingValues(20.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Harf(ilk.ad, 64.dp)
            Column(Modifier.weight(1f)) {
                Yazi("Son izlediğin", boy = 13.sp, renk = r.soluk)
                Yazi(ilk.ad, boy = 22.sp, kalin = FontWeight.Bold, satir = 1)
                Yazi(izin(ilk), boy = 14.sp, renk = r.soluk)
            }
        }
        Dugme("Ekranını izle", Modifier.fillMaxWidth(), ikon = Simge.goz) { Uyg.izle(ilk.id, ilk.sifre, ilk.ad) }
    }
    if (l.size > 1) {
        Yazi("Diğer arkadaşların", boy = 17.sp, kalin = FontWeight.SemiBold)
        Kart(ic = androidx.compose.foundation.layout.PaddingValues(horizontal = 14.dp, vertical = 4.dp)) {
            l.drop(1).forEachIndexed { i, a ->
                if (i > 0) Cizgi()
                Row(Modifier.heightIn(min = 70.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Harf(a.ad, 44.dp)
                    Column(Modifier.weight(1f)) { Yazi(a.ad, kalin = FontWeight.SemiBold, satir = 1); Yazi(izin(a), boy = 13.sp, renk = r.soluk) }
                    Dugme("İzle", Modifier.semantics { contentDescription = "${a.ad} ekranını izle" }, r.yumusak, r.yazi, boy = 48.dp) { Uyg.izle(a.id, a.sifre, a.ad) }
                }
            }
        }
    }
    val s = silinecek
    if (s == null) Dugme("Listeyi düzenle", Modifier.align(Alignment.CenterHorizontally), Color.Transparent, r.simge, boy = 46.dp) { silinecek = ilk }
    else Kart(ara = 4.dp) {
        Yazi("Kimi listeden çıkaralım?", kalin = FontWeight.SemiBold)
        l.forEach { a ->
            Row(Modifier.heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                Yazi(a.ad, Modifier.weight(1f), satir = 1)
                Dugme("Çıkar", zemin = Color.Transparent, renk = r.kotu, cerceve = r.kotu, boy = 44.dp) { Uyg.sil(a); if (Uyg.arkadaslar.isEmpty()) silinecek = null }
            }
        }
        Dugme("Tamam", Modifier.fillMaxWidth(), r.yumusak, r.yazi, boy = 48.dp) { silinecek = null }
    }
}

private fun izin(a: Arkadas) = if (a.sifre.isNotEmpty()) "Şifren kayıtlı" else "Onayı gerekebilir"

@Composable
fun Cizgi() = Box(Modifier.fillMaxWidth().height(1.dp).background(LocalRenk.current.cizgi))

@Composable
private fun Numara() {
    val r = LocalRenk.current
    val ctx = LocalContext.current
    var n by rememberSaveable { mutableStateOf("") }
    var sifreli by rememberSaveable { mutableStateOf(false) }
    var sifre by rememberSaveable { mutableStateOf("") }
    var uyari by remember { mutableStateOf(false) }
    val koy = { s: String -> n = s.filter(Char::isDigit).take(9); uyari = false }
    Baslik("Numarayla bağlan")
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Yazi("Arkadaşının ya da odanın numarası", boy = 15.sp, renk = r.soluk)
        Alan(n, koy, "123456789", Modifier.fillMaxWidth(), 30.sp, 68.dp, true, KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Done))
        Dugme("Kopyaladığım numarayı yapıştır", Modifier.fillMaxWidth(), r.yumusak, r.yazi, boy = 48.dp) {
            val p = ctx.getSystemService(android.content.ClipboardManager::class.java)?.primaryClip?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty()
            val m = Regex("""(?<!\d)\d{3}[ -]?\d{3}[ -]?\d{3}(?!\d)""").find(p)
            if (m != null) koy(m.value) else uyari = true
        }
        if (uyari) Yazi("Kopyaladığın yazıda 9 haneli numara yok.", Modifier.fillMaxWidth(), 14.sp, r.uyari, orta = true)
        if (sifreli) Alan(sifre, { sifre = it.take(64) }, "Sana verdiği şifre", Modifier.fillMaxWidth(), orta = true, tus = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false))
        Dugme("Bağlan", Modifier.fillMaxWidth(), acik = n.length == 9) { Uyg.izle(n, if (sifreli) sifre.trim() else "", ""); n = ""; sifre = "" }
        Dugme(if (sifreli) "Şifresiz bağlan" else "Şifre de verdiyse ekle", Modifier.fillMaxWidth(), Color.Transparent, r.simge, boy = 46.dp) { sifreli = !sifreli; sifre = "" }
    }
    Kart(ic = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 6.dp)) {
        Bilgi(Simge.kilit, "Karşı taraf onaylar", "Kabul edene kadar ekranı göremezsin.")
        Bilgi(Simge.grup, "Oda numarası da buraya", "Odada aynı ekranı birlikte izlersiniz.")
    }
}

@Composable
private fun Bilgi(s: String, a: String, b: String) {
    val r = LocalRenk.current
    Row(Modifier.padding(vertical = 12.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
        Box(Modifier.size(42.dp).clip(CircleShape).background(r.yumusak), Alignment.Center) { Ikon(s, renk = r.simge) }
        Column { Yazi(a, kalin = FontWeight.SemiBold); Yazi(b, boy = 14.sp, renk = r.soluk) }
    }
}

@Composable
fun Secim(l: List<Pair<String, Int>>, deger: Int, sec: (Int) -> Unit) {
    val r = LocalRenk.current
    Row(Modifier.fillMaxWidth().clip(CircleShape).background(r.alan).padding(4.dp), Arrangement.spacedBy(4.dp)) {
        l.forEach { (ad, v) ->
            val on = v == deger
            Box(Modifier.weight(1f).heightIn(min = 44.dp).clip(CircleShape).background(if (on) r.mavi else Color.Transparent).clickable(role = Role.RadioButton) { sec(v) }, Alignment.Center) {
                Yazi(ad, boy = 14.sp, renk = if (on) Color.White else r.soluk, kalin = FontWeight.SemiBold, satir = 1)
            }
        }
    }
}

@Composable
private fun Ayarlar() {
    val r = LocalRenk.current
    Baslik("Ayarlar")
    Kart(ara = 10.dp) {
        Yazi("Arka planda kalınca kapat", kalin = FontWeight.SemiBold)
        Yazi(if (Uyg.sure == 0) "Uygulamadan çıkınca bağlantı o an biter." else "Görüntü hemen durur. ${Uyg.sure} dakika içinde dönersen sürer, sonra bağlantı kapanır.", boy = 14.sp, renk = r.soluk)
        Secim(listOf("Hemen" to 0, "1 dk" to 1, "5 dk" to 5), Uyg.sure) { Uyg.ayarla("sure", it) }
    }
    Kart(ic = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 8.dp)) {
        Row(Modifier.fillMaxWidth().clickable(role = Role.Switch) { Uyg.ayarla("tasarruf", if (Uyg.tasarruf) 0 else 1) }.heightIn(min = 56.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) { Yazi("Mobil internette tasarruf"); Yazi("Wi-Fi yokken daha az internet harcar", boy = 13.sp, renk = r.soluk) }
            Box(Modifier.size(50.dp, 30.dp).clip(CircleShape).background(if (Uyg.tasarruf) r.mavi else r.kapali).padding(3.dp), if (Uyg.tasarruf) Alignment.CenterEnd else Alignment.CenterStart) { Box(Modifier.size(24.dp).clip(CircleShape).background(Color.White)) }
        }
    }
    Kart(ara = 10.dp) {
        Yazi("Görünüm", kalin = FontWeight.SemiBold)
        Secim(listOf("Telefona uy" to 0, "Açık" to 1, "Koyu" to 2), Uyg.tema) { Uyg.ayarla("tema", it) }
    }
    var ad by remember { mutableStateOf(Uyg.takma) }
    Kart(ara = 10.dp) {
        Yazi("Takma adın", kalin = FontWeight.SemiBold)
        Alan(ad, { ad = it.take(24); if (it.isNotBlank()) Uyg.takmaYaz(it.trim()) }, "Takma adın", Modifier.fillMaxWidth(), yukseklik = 50.dp)
    }
    Yazi("Sürüm 0.1.0 deneme", Modifier.fillMaxWidth(), 13.sp, r.soluk, orta = true)
}

@Composable
private fun Bekle(onay: Boolean) {
    val r = LocalRenk.current
    BackHandler { Uyg.bitir() }
    Orta({ Dugme("Vazgeç", Modifier.fillMaxWidth(), Color.Transparent, r.kotu, cerceve = r.kotu) { Uyg.bitir() } }) {
        Box(Modifier.size(168.dp).clip(CircleShape).background(r.kart).border(1.dp, r.cizgi, CircleShape), Alignment.Center) {
            Box(Modifier.size(132.dp).clip(CircleShape).background(r.yumusak), Alignment.Center) {
                if (Uyg.kime.isEmpty()) Ikon(Simge.kisi, 64.dp, r.simge) else Harf(Uyg.kime, 96.dp)
            }
        }
        Baslik(if (onay) "Onay bekleniyor" else "Bağlanıyor", orta = true)
        val kim = Uyg.kime.ifEmpty { "Arkadaşın" }
        Yazi(if (onay) "$kim kabul ettiği an ekranı burada görünür." else "Bu birkaç saniye sürer.", renk = r.soluk, orta = true)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) { Ikon(Simge.kilit, 18.dp, r.soluk); Yazi("Bağlantı uçtan uca şifreli", boy = 14.sp, renk = r.soluk) }
    }
}

@Composable
private fun Sonuc(ikon: String, baslik: String, neden: String, dugme: String) {
    val r = LocalRenk.current
    BackHandler { Uyg.bitir() }
    Orta({
        Dugme(dugme, Modifier.fillMaxWidth()) { Uyg.yeniden() }
        Dugme("Ana ekran", Modifier.fillMaxWidth(), r.yumusak, r.yazi) { Uyg.bitir() }
    }) {
        Box(Modifier.size(112.dp).clip(CircleShape).background(r.kart).border(1.dp, r.cizgi, CircleShape), Alignment.Center) { Ikon(ikon, 52.dp, r.simge) }
        Baslik(baslik, orta = true)
        Yazi(neden, renk = r.soluk, orta = true)
    }
}

@Composable
private fun Orta(alt: @Composable ColumnScope.() -> Unit, ust: @Composable ColumnScope.() -> Unit) =
    Box(Modifier.fillMaxSize().safeDrawingPadding(), Alignment.TopCenter) {
        Column(Modifier.widthIn(max = 480.dp).fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 28.dp, vertical = 20.dp), Arrangement.SpaceBetween, Alignment.CenterHorizontally) {
            Spacer(Modifier.height(1.dp))
            Column(Modifier.padding(vertical = 24.dp), Arrangement.spacedBy(18.dp), Alignment.CenterHorizontally, ust)
            Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), content = alt)
        }
    }
