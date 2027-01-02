package com.cemodesk.mobil

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

@Composable
fun Uygulama(ana: Ana?) {
    val r = renkSec(Uyg.tema)
    CompositionLocalProvider(LocalRenk provides r) {
        val a = Uyg.d.asama
        val izliyor = a == "izliyor" || a == "kopuk"
        LaunchedEffect(izliyor, r.acik) {
            if (izliyor) ana?.bildirimIzni()
            if (!izliyor) { ana?.ekran(false, false); ana?.yon(null) }
            ana?.simgeler(r.acik && !izliyor)
        }
        Box(Modifier.fillMaxSize().background(r.zemin)) {
            when {
                izliyor -> Izle(ana)
                Uyg.takma.isBlank() -> AdSor()
                a == "soru" -> KisiSor()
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

/** Buyuk/kucuk ve Turkce harf farki gozetilmeden arama ("ışık" ile "ISIK" aynidir). */
internal fun sade(s: String) = java.text.Normalizer.normalize(s.replace('ı', 'i').replace('İ', 'i'), java.text.Normalizer.Form.NFD)
    .replace(Regex("\\p{Mn}+"), "").lowercase(java.util.Locale.ROOT).trim()

@Composable
private fun ColumnScope.Arkadaslar() {
    val r = LocalRenk.current
    val hepsi = Uyg.arkadaslar
    var ara by rememberSaveable { mutableStateOf("") }
    var silinecek by remember { mutableStateOf<Arkadas?>(null) }
    var secilen by remember { mutableStateOf<String?>(null) }
    Baslik("Kimi izleyelim?")
    if (!Uyg.d.hazir) Yazi("İnternete bağlanıyor...", boy = 14.sp, renk = r.soluk)
    if (hepsi.isEmpty()) {
        Kart(kose = 28.dp, ara = 14.dp, ic = PaddingValues(20.dp)) {
            Yazi("Henüz kimse yok", boy = 20.sp, kalin = FontWeight.Bold)
            Yazi("Arkadaşının bilgisayarında yazan 9 haneli numarayla bağlan. Sonra burada tek dokunuşla açılır.", boy = 15.sp, renk = r.soluk)
            Dugme("Numarayla bağlan", Modifier.fillMaxWidth(), ikon = Simge.numara) { Uyg.sekme = 1 }
        }
        return
    }
    val cok = hepsi.size >= 8
    if (cok) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Ikon(Simge.ara, renk = r.soluk)
        Alan(ara, { ara = it.take(40) }, "Arkadaş ara", Modifier.weight(1f))
        if (ara.isNotEmpty()) Dugme("Temizle", zemin = r.yumusak, renk = r.yazi, boy = 48.dp) { ara = "" }
    }
    val aranan = if (cok) sade(ara) else ""
    val fav = aranan.isEmpty() && Uyg.liste == 1
    val l = if (aranan.isNotEmpty()) hepsi.filter { aranan in sade(it.ad) } else if (fav) hepsi.filter { it.favori } else hepsi
    if (aranan.isEmpty()) Secim(listOf("Tümü" to 0, "Favoriler" to 1), Uyg.liste, listOf(Simge.gecmis, Simge.yildiz)) { Uyg.ayarla("liste", it) }
    if (l.isEmpty()) Yazi(if (fav) "Henüz favorin yok. Tümü'nde bir arkadaşının yıldızına dokun, burada görünsün." else "\"${ara.trim()}\" adında arkadaşın yok.", renk = r.soluk)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        l.forEachIndexed { i, a -> key(a.id) { Kisi(a, i == 0 && !fav && aranan.isEmpty(), { silinecek = a }) { secilen = a.id } } }
    }
    // Ilk cekisten sonra bir daha cikmaz.
    if (Uyg.ipucu && l.isNotEmpty()) Yazi("Kartı sağa çek: favori olur. Sola çek: listeden çıkar.", Modifier.fillMaxWidth(), 14.sp, r.soluk, orta = true)

    hepsi.find { it.id == secilen }?.let { a ->
        Dialog({ secilen = null }) {
            Kart(kose = 28.dp, ara = 10.dp, ic = PaddingValues(20.dp)) {
                Row(Modifier.padding(bottom = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Harf(a.ad, 44.dp)
                    Column { Yazi(a.ad, boy = 19.sp, kalin = FontWeight.Bold, satir = 1); Yazi(izin(a), boy = 14.sp, renk = r.soluk) }
                }
                Dugme("Ekranını izle", Modifier.fillMaxWidth(), ikon = Simge.goz, boy = 52.dp) { secilen = null; Uyg.izle(a.id, a.sifre, a.ad) }
                Dugme(if (a.favori) "Favorilerden çıkar" else "Favorilere ekle", Modifier.fillMaxWidth(), r.yumusak, r.yazi, ikon = Simge.yildiz, boy = 50.dp) { secilen = null; Uyg.yildiz(a) }
                Dugme("Listeden çıkar", Modifier.fillMaxWidth(), Color.Transparent, r.kotu, ikon = Simge.cop, boy = 50.dp) { secilen = null; silinecek = a }
            }
        }
    }
    silinecek?.let { a ->
        Dialog({ silinecek = null }) {
            Kart(kose = 28.dp, ara = 14.dp, ic = PaddingValues(22.dp)) {
                Yazi("${a.ad} listeden çıkarılsın mı?", boy = 19.sp, kalin = FontWeight.Bold)
                Yazi((if (a.sifre.isEmpty()) "" else "Kayıtlı şifresi de bu telefondan silinir. ") + "Yeniden eklemek için numarasıyla bağlanman gerekir.", boy = 15.sp, renk = r.soluk)
                Dugme("Listeden çıkar", Modifier.fillMaxWidth(), Color.Transparent, r.kotu, cerceve = r.kotu, boy = 50.dp) { Uyg.sil(a); silinecek = null }
                Dugme("Vazgeç", Modifier.fillMaxWidth(), r.yumusak, r.yazi, boy = 50.dp) { silinecek = null }
            }
        }
    }
}

/** Solda kisinin kapagi, yaninda adi. Kartin her yeri izlemeyi baslatir; yildiz ve uc nokta ayri. */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun Kisi(a: Arkadas, son: Boolean, sil: () -> Unit, menu: () -> Unit) {
    val r = LocalRenk.current
    Kayan(a, sil) {
        Row(
            Modifier.fillMaxWidth().height(androidx.compose.foundation.layout.IntrinsicSize.Min)
                .combinedClickable(role = Role.Button, onLongClick = menu) { Uyg.izle(a.id, a.sifre, a.ad) }.semantics { contentDescription = "${a.ad} ekranını izle" },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.width(112.dp).heightIn(min = 108.dp).fillMaxHeight()) {
                Kapak(a.ad, Modifier.matchParentSize())
                Box(Modifier.align(Alignment.TopEnd)) { Yildiz(a) }
            }
            Column(Modifier.weight(1f).padding(start = 14.dp, top = 12.dp, bottom = 12.dp), Arrangement.spacedBy(2.dp)) {
                Yazi(a.ad, boy = 18.sp, kalin = FontWeight.Bold, satir = 1)
                Yazi(if (son) "Son izlediğin" else izin(a), boy = 13.sp, renk = r.soluk, satir = 1)
                Row(Modifier.padding(top = 5.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) { Ikon(Simge.goz, 18.dp, r.simge); Yazi("Ekranını izle", boy = 14.sp, renk = r.simge, kalin = FontWeight.SemiBold, satir = 1) }
            }
            Yuvarlak("${a.ad} için seçenekler", Color.Transparent, 48.dp, menu) { Ikon(Simge.nokta, renk = r.soluk, dolu = true) }
        }
    }
}

@Composable
private fun Yildiz(a: Arkadas) {
    Box(Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button) { Uyg.yildiz(a) }.semantics { contentDescription = if (a.favori) "${a.ad} favorilerden çıkar" else "${a.ad} favorilere ekle" }, Alignment.Center) {
        Ikon(Simge.yildiz, renk = if (a.favori) Color(0xFFFFD166) else Color.White, dolu = a.favori)
    }
}

/** Kaydiramayan icin: basili tutunca silme sorusu; TalkBack iki islemi de okur. */
private fun islem(a: Arkadas, sil: () -> Unit) = Modifier
    .pointerInput(a.id) { detectTapGestures(onLongPress = { sil() }) }
    .semantics {
        customActions = listOf(
            CustomAccessibilityAction(if (a.favori) "Favorilerden çıkar" else "Favorilere ekle") { Uyg.yildiz(a); true },
            CustomAccessibilityAction("Listeden çıkar") { sil(); true },
        )
    }

/** Sola cekince "Çıkar" dugmesi acik kalir, saga cekip birakinca yildiz degisir. */
@Composable
private fun Kayan(a: Arkadas, sil: () -> Unit, kose: Dp = 22.dp, icerik: @Composable () -> Unit) {
    val r = LocalRenk.current
    val s = RoundedCornerShape(kose)
    val kapsam = rememberCoroutineScope()
    val x = remember { Animatable(0f) }
    val en = with(LocalDensity.current) { 96.dp.toPx() }
    Box(Modifier.fillMaxWidth().clip(s)) {
        if (x.value < 0) Box(Modifier.matchParentSize().background(r.kirmizi), Alignment.CenterEnd) {
            Box(Modifier.width(96.dp).fillMaxHeight().clickable(role = Role.Button) { kapsam.launch { x.animateTo(0f) }; sil() }, Alignment.Center) { Yazi("Çıkar", renk = Color.White, kalin = FontWeight.SemiBold) }
        } else if (x.value > 0) Box(Modifier.matchParentSize().background(r.yumusak).padding(start = 22.dp), Alignment.CenterStart) { Column(horizontalAlignment = Alignment.CenterHorizontally) { Ikon(Simge.yildiz, renk = r.uyari, dolu = !a.favori); Yazi(if (a.favori) "Çıkar" else "Favori", boy = 13.sp, kalin = FontWeight.SemiBold) } }
        Box(
            Modifier.offset { IntOffset(x.value.roundToInt(), 0) }.clip(s).background(r.kart).border(1.dp, r.cizgi, s)
                .draggable(rememberDraggableState { d -> kapsam.launch { x.snapTo((x.value + d).coerceIn(-en, en)) } }, Orientation.Horizontal, onDragStopped = {
                    if (x.value > en * .7f) Uyg.yildiz(a)
                    if (Uyg.ipucu && kotlin.math.abs(x.value) > en / 2) Uyg.ayarla("ipucu", 0)
                    x.animateTo(if (x.value < -en / 2) -en else 0f)
                })
                .then(islem(a, sil)),
        ) { icerik() }
    }
}

private fun izin(a: Arkadas) = if (a.sifre.isNotEmpty()) "Şifren kayıtlı" else "Onayı gerekebilir"

@Composable
fun Cizgi() = Box(Modifier.fillMaxWidth().height(1.dp).background(LocalRenk.current.cizgi))

private val NUMARA = Regex("""(?<!\d)(?<!\d[ ./-])(?:\d[ -]?)?\d{3}[ -]?\d{3}[ -]?\d{3}(?![ ./-]?\d)""")
/** Yazinin icindeki numara. Daha uzun bir numaranin parcasi sayilmaz. */
internal fun numaraBul(s: String) = NUMARA.find(s)?.value?.filter { it in '0'..'9' }

@Composable
private fun Numara() {
    val r = LocalRenk.current
    val ctx = LocalContext.current
    var n by rememberSaveable { mutableStateOf("") }
    var sifre by remember { mutableStateOf("") }
    var acik by remember { mutableStateOf(false) }
    var uyari by remember { mutableStateOf(false) }
    val koy = { s: String -> n = s.filter { it in '0'..'9' }.take(14); uyari = false }
    Baslik("Numarayla bağlan")
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Yazi("Arkadaşının ya da odanın numarası", boy = 15.sp, renk = r.soluk)
        Alan(n, koy, "123456789", Modifier.fillMaxWidth(), 30.sp, 68.dp, true, KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Done))
        Dugme("Kopyaladığım numarayı yapıştır", Modifier.fillMaxWidth(), r.yumusak, r.yazi, boy = 48.dp) {
            val p = ctx.getSystemService(android.content.ClipboardManager::class.java)?.primaryClip?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty()
            val m = numaraBul(p)
            if (m != null) koy(m) else { n = ""; uyari = true }
        }
        if (n.length > 10) Yazi("Numara en fazla 10 hane olur.", Modifier.fillMaxWidth(), 14.sp, r.uyari, orta = true)
        if (uyari) Yazi("Kopyaladığın yazıda numara bulamadım.", Modifier.fillMaxWidth(), 14.sp, r.uyari, orta = true)
        Box(contentAlignment = Alignment.CenterEnd) {
            Alan(sifre, { sifre = it.take(64) }, "Şifre (isteğe bağlı)", Modifier.fillMaxWidth(), orta = true, tus = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false), gizli = !acik, kenar = 52.dp)
            Yuvarlak(if (acik) "Şifreyi gizle" else "Şifreyi göster", Color.Transparent, 48.dp, { acik = !acik }) { Ikon(if (acik) Simge.gozKapali else Simge.goz, 20.dp, r.soluk) }
        }
        Yazi("Arkadaşın şifre verdiyse yaz, onay beklemeden girersin.", Modifier.fillMaxWidth(), 13.sp, r.soluk, orta = true)
        Dugme("Bağlan", Modifier.fillMaxWidth(), acik = n.length in 9..10) { Uyg.izle(n, sifre.trim(), ""); n = ""; sifre = "" }
    }
    Kart(ic = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 6.dp)) {
        Bilgi(Simge.kilit, "Karşı taraf onaylar", "Şifre yazmadıysan, kabul edene kadar ekranı göremezsin.")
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
fun Secim(l: List<Pair<String, Int>>, deger: Int, ikon: List<String> = emptyList(), sec: (Int) -> Unit) {
    val r = LocalRenk.current
    Row(Modifier.fillMaxWidth().clip(CircleShape).background(r.alan).padding(4.dp), Arrangement.spacedBy(4.dp)) {
        l.forEachIndexed { i, (ad, v) ->
            val on = v == deger
            Row(Modifier.weight(1f).heightIn(min = 44.dp).clip(CircleShape).background(if (on) r.mavi else Color.Transparent).clickable(role = Role.RadioButton) { sec(v) }, Arrangement.spacedBy(7.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
                ikon.getOrNull(i)?.let { Ikon(it, 18.dp, if (on) Color.White else r.soluk) }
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
        Anahtar("Mobil internette tasarruf", "Wi-Fi yokken daha az internet harcar", Uyg.tasarruf) { Uyg.ayarla("tasarruf", if (Uyg.tasarruf) 0 else 1) }
    }
    Kart(ara = 10.dp) {
        Yazi("Kontrol ederken fare", kalin = FontWeight.SemiBold)
        FareAyari()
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
    val c = androidx.compose.ui.platform.LocalContext.current
    val surum = remember { runCatching { c.packageManager.getPackageInfo(c.packageName, 0).versionName }.getOrNull().orEmpty() }
    Yazi("Sürüm $surum deneme", Modifier.fillMaxWidth(), 13.sp, r.soluk, orta = true)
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
        val kim = Uyg.kime.ifEmpty { Uyg.d.ad.ifEmpty { "Arkadaşın" } }
        Yazi(if (onay) "$kim kabul ettiği an ekranı burada görünür." else "Bu birkaç saniye sürer.", renk = r.soluk, orta = true)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) { Ikon(Simge.kilit, 18.dp, r.soluk); Yazi("Bağlantı uçtan uca şifreli", boy = 14.sp, renk = r.soluk) }
    }
}

/** Numara yanlis yazildiysa sifre yabanciya gitmesin: once karsidakinin adi gosterilir. */
@Composable
private fun KisiSor() {
    val r = LocalRenk.current
    val ad = Uyg.d.ad
    val kisa = ad.substringBefore(" (")
    val tanidik = Uyg.arkadaslar.find { it.id == Uyg.d.kimlik }
    val benzer = tanidik == null && ad.isNotEmpty() && Uyg.arkadaslar.any { sade(it.ad) == sade(kisa) }
    BackHandler { Uyg.bitir() }
    Orta({
        Dugme("Evet, bağlan", Modifier.fillMaxWidth()) { Uyg.cevapla(true) }
        Dugme("Vazgeç", Modifier.fillMaxWidth(), r.yumusak, r.yazi) { Uyg.cevapla(false) }
    }) {
        if (ad.isEmpty()) Ikon(Simge.uyari, 64.dp, r.uyari) else Harf(kisa, 96.dp)
        Baslik(if (ad.isEmpty()) "Karşıdakinin adı alınamadı" else ad, orta = true)
        Yazi(if (ad.isEmpty()) "CemoDesk sürümü eski olabilir. Numaradan eminsen devam et, şifren o zaman gönderilir." else if (tanidik != null) "Arkadaş listendeki ${tanidik.ad}. Yazdığın şifre onun için kayıtlı olandan farklı. Doğru kişiyse gönderilir." else "Bu numara bu kişiye ait. Doğruysa şifren gönderilir.", renk = r.soluk, orta = true)
        if (benzer) Yazi("Dikkat: Listendeki $kisa değil, aynı adı kullanan başka biri.", renk = r.uyari, kalin = FontWeight.SemiBold, orta = true)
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
