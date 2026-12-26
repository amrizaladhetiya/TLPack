package com.amrizaladhetiya.tlpack

import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone
import com.amrizaladhetiya.tlpack.model.computeSnapEdgeX
import com.amrizaladhetiya.tlpack.model.maskApiKey
import com.amrizaladhetiya.tlpack.model.sanitizeClipboardApiKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TlpackConfigTest {
    @Test
    fun parsesToneAndProviderPresetsWithSafeDefaults() {
        assertEquals(TranslationTone.CASUAL, TranslationTone.fromKey(null))
        assertEquals(TranslationTone.CASUAL, TranslationTone.fromKey("santai"))
        assertEquals(TranslationTone.POLISHED, TranslationTone.fromKey("Rapi"))
        assertEquals(TranslationTone.POLISHED, TranslationTone.fromKey("artikel"))

        assertEquals(AiProviderPreset.INSTANT, AiProviderPreset.fromKey("unknown"))
        assertEquals(AiProviderPreset.GROQ, AiProviderPreset.fromKey("groq"))
        assertEquals(AiProviderPreset.GEMINI, AiProviderPreset.fromKey("AI-Gemini"))
    }

    @Test
    fun masksAndSanitizesApiKeys() {
        assertEquals("", maskApiKey(""))
        assertEquals("••••••••", maskApiKey("short"))
        assertEquals("gsk_••••wxyz", maskApiKey("gsk_abcd1234wxyz"))

        assertEquals("gsk_abcd1234wxyz", sanitizeClipboardApiKey("  gsk_abcd1234wxyz\r\n "))
        assertNull(sanitizeClipboardApiKey(""))
        assertNull(sanitizeClipboardApiKey("too_short"))
        assertNull(sanitizeClipboardApiKey("has space inside key 123456"))
    }

    @Test
    fun snapsBubbleToNearestHorizontalEdge() {
        val screenW = 1080
        val bubbleW = 168
        val margin = 24

        // Left half snaps to left margin.
        assertEquals(margin, computeSnapEdgeX(100, bubbleW, screenW, margin))
        // Right half snaps to right edge minus bubble width and margin.
        assertEquals(screenW - bubbleW - margin, computeSnapEdgeX(600, bubbleW, screenW, margin))
    }
}
