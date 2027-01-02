package com.cemodesk.mobil

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import java.lang.ref.WeakReference

/** Tuslarin cekirdekteki sirasi (kopru.rs). */
object Tus {
    const val CTRL = 0; const val SHIFT = 1; const val ALT = 2; const val WIN = 3; const val ESC = 4; const val TAB = 5; const val ENTER = 6; const val GERI = 7; const val SIL = 8
    const val SOL = 9; const val YUKARI = 10; const val SAG = 11; const val ASAGI = 12; const val HOME = 13; const val END = 14; const val PGUP = 15; const val PGDN = 16; const val PRTSC = 17
    const val F1 = 18; const val INSERT = 30; const val CAPS = 31
}

/** Klavye onerisi yaziyi degistirince: kac harf silinip ne yazilacak. */
internal fun fark(eski: String, yeni: String): Pair<Int, String> {
    var n = eski.commonPrefixWith(yeni).length
    // Emoji ortadan bolunmesin.
    if (n > 0 && Character.isHighSurrogate(eski[n - 1])) n--
    return eski.codePointCount(n, eski.length) to yeni.substring(n)
}

/** Telefonun klavyesini acan gorunmez alan: yazilan hicbir sey telefonda birikmez, dogrudan bilgisayara gider. */
class Girdi(c: Context) : View(c) {
    /** Klavyenin henuz kesinlestirmedigi kelime; bilgisayara coktan yazildi. */
    private var bilesen = ""

    init { isFocusable = true; isFocusableInTouchMode = true }

    companion object {
        private var acik = WeakReference<Girdi>(null)
        /** Dokunus ya da ozel tus: bilgisayarda yazi baska yere gecmis olabilir, yarim kelime artik duzeltilmez. */
        fun kes() {
            val g = acik.get() ?: return
            if (g.bilesen.isEmpty()) return
            g.bilesen = ""
            (g.context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).restartInput(g)
        }
    }

    private fun yaz(yeni: String, bitti: Boolean) {
        val (sil, ek) = fark(bilesen, yeni)
        repeat(sil) { Uyg.komut(Cekirdek.TUS, Tus.GERI) }
        if (ek.isNotEmpty()) Uyg.metin(ek)
        bilesen = if (bitti) "" else yeni
    }

    private fun tus(e: KeyEvent): Boolean {
        val n = when (e.keyCode) {
            KeyEvent.KEYCODE_DEL -> Tus.GERI
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> Tus.ENTER
            KeyEvent.KEYCODE_TAB -> Tus.TAB
            KeyEvent.KEYCODE_ESCAPE -> Tus.ESC
            KeyEvent.KEYCODE_FORWARD_DEL -> Tus.SIL
            KeyEvent.KEYCODE_DPAD_LEFT -> Tus.SOL
            KeyEvent.KEYCODE_DPAD_UP -> Tus.YUKARI
            KeyEvent.KEYCODE_DPAD_RIGHT -> Tus.SAG
            KeyEvent.KEYCODE_DPAD_DOWN -> Tus.ASAGI
            KeyEvent.KEYCODE_MOVE_HOME -> Tus.HOME
            KeyEvent.KEYCODE_MOVE_END -> Tus.END
            KeyEvent.KEYCODE_PAGE_UP -> Tus.PGUP
            KeyEvent.KEYCODE_PAGE_DOWN -> Tus.PGDN
            KeyEvent.KEYCODE_INSERT -> Tus.INSERT
            in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 -> Tus.F1 + e.keyCode - KeyEvent.KEYCODE_F1
            else -> -1
        }
        val sol = if (e.metaState and KeyEvent.META_ALT_RIGHT_ON != 0) KeyEvent.META_ALT_LEFT_ON else KeyEvent.META_ALT_LEFT_ON or KeyEvent.META_ALT_ON
        val harf = e.getUnicodeChar(e.metaState and (KeyEvent.META_CTRL_MASK or sol).inv())
        if (n < 0 && (harf <= 0 || Character.isISOControl(harf))) return false
        if (e.action == KeyEvent.ACTION_DOWN) {
            bilesen = ""
            // Telefona bagli gercek klavye: birlikte basilan Ctrl, Shift, Alt tusla beraber gider.
            // Sag Alt (AltGr) harf yazdirir, kisayol degildir.
            val alt = e.metaState and KeyEvent.META_ALT_LEFT_ON != 0
            val ek = (if (e.isCtrlPressed) 1 else 0) or (if (e.isShiftPressed) 2 else 0) or (if (alt) 4 else 0)
            val b = harf.toChar().uppercaseChar()
            if (n >= 0) Uyg.komut(Cekirdek.TUS, n or (ek shl 8))
            else if (!e.isCtrlPressed && !alt) Uyg.metin(String(Character.toChars(harf)))
            else if (b in 'A'..'Z' || b in '0'..'9') Uyg.komut(Cekirdek.TUS, b.code or (ek shl 8))
        }
        return true
    }

    override fun onKeyDown(k: Int, e: KeyEvent) = tus(e) || super.onKeyDown(k, e)
    override fun onCheckIsTextEditor() = true
    override fun onCreateInputConnection(o: EditorInfo): InputConnection {
        // Oneri ve ogrenme kapali: yazdiklarin telefonun klavyesinde iz birakmasin.
        o.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        o.imeOptions = EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_ENTER_ACTION or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        bilesen = ""
        acik = WeakReference(this)
        return object : BaseInputConnection(this, false) {
            override fun setComposingText(t: CharSequence, y: Int): Boolean { yaz(t.toString(), false); return true }
            override fun commitText(t: CharSequence, y: Int): Boolean { yaz(t.toString(), true); return true }
            override fun finishComposingText(): Boolean { bilesen = ""; return true }
            override fun setComposingRegion(a: Int, b: Int) = true
            /** Klavye UTF-16 sayar, bilgisayarda bir emoji tek Geri'yle silinir. */
            override fun deleteSurroundingText(once: Int, sonra: Int): Boolean {
                val n = once.coerceAtLeast(0)
                val i = (bilesen.length - n).coerceAtLeast(0)
                return sil(n - (bilesen.length - i) + bilesen.codePointCount(i, bilesen.length), sonra, bilesen.substring(0, i))
            }
            override fun deleteSurroundingTextInCodePoints(once: Int, sonra: Int): Boolean {
                val n = once.coerceIn(0, bilesen.codePointCount(0, bilesen.length))
                return sil(once, sonra, bilesen.substring(0, bilesen.offsetByCodePoints(bilesen.length, -n)))
            }
            private fun sil(once: Int, sonra: Int, kalan: String): Boolean {
                bilesen = kalan
                repeat(once.coerceIn(0, 200)) { Uyg.komut(Cekirdek.TUS, Tus.GERI) }
                repeat(sonra.coerceIn(0, 200)) { Uyg.komut(Cekirdek.TUS, Tus.SIL) }
                return true
            }
            override fun performEditorAction(a: Int): Boolean { bilesen = ""; Uyg.komut(Cekirdek.TUS, Tus.ENTER); return true }
            override fun sendKeyEvent(e: KeyEvent) = tus(e) || super.sendKeyEvent(e)
        }
    }
}
