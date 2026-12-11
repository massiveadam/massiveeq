package io.github.massiveadam.massiveeq.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class SafeFileNameTest {
    @Test
    fun keepsNamesSyncAccepts() {
        assertEquals("IR 48k (L).wav", safeFileName("IR 48k (L).wav"))
        assertEquals("room_v2-final,b+c.wav", safeFileName("room_v2-final,b+c.wav"))
    }

    @Test
    fun dropsPathsHiddenPrefixesAndOtherCharacters() {
        assertEquals("ir.wav", safeFileName("../../ir.wav"))
        assertEquals("ir.wav", safeFileName("C:\\Users\\me\\ir.wav"))
        assertEquals("hidden.wav", safeFileName(".hidden.wav"))
        assertEquals("Salle .wav", safeFileName("Salle é.wav"))
        assertEquals("room1.wav", safeFileName("room[1].wav"))
    }

    @Test
    fun fallsBackWhenNothingIsLeft() {
        assertEquals("impulse.wav", safeFileName("日本"))
        assertEquals("impulse.wav", safeFileName("..."))
    }
}
