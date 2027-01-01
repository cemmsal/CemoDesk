package com.cemodesk.mobil

import org.junit.Assert.assertEquals
import org.junit.Test

/** Yapistirilan yazidan yalnizca tam bir numara alinir; uzun numaranin parcasi alinmaz. */
class NumaraDene {
    @Test fun yapistir() {
        val al = { s: String -> numaraBul(s) }
        for (s in listOf("123456789", "123 456 789", "Numaram 123-456-789.", "1 234 567 890", "no:123 456 789\nbekliyorum")) assertEquals(s, s.filter { it in '0'..'9' }, al(s))
        for (s in listOf("12345678901", "12 345 678 901", "12.345 678 901", "345 678 901 2", "123 456 78", "", "merhaba", "123 456 789.1")) assertEquals(s, null, al(s))
    }
}
