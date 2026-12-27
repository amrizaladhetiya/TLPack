package com.amrizaladhetiya.tlpack

import com.amrizaladhetiya.tlpack.model.TranslationTone
import com.amrizaladhetiya.tlpack.translate.GoogleFastTranslator
import com.amrizaladhetiya.tlpack.translate.LlmSmartTranslator
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TranslationParsersTest {
    @Test
    fun parsesGoogleSingleAndClients5ResponsesWithDetectedLanguage() {
        val gtx =
            """[[["Halo dunia! ","Hello world! ",null,null,10],["Apa kabar?","How are you?",null,null,10]],null,"en",null,null,null,1]"""
        val parsed = GoogleFastTranslator.parseGoogleSingleResponse(gtx)
        assertEquals("Halo dunia! Apa kabar?", parsed.text)
        assertEquals("en", parsed.detectedLang)
        assertFalse(GoogleFastTranslator.isDetectedTargetLanguage(parsed.detectedLang, "id"))

        val idSample =
            """[[["Teks ini sudah bahasa Indonesia.","Teks ini sudah bahasa Indonesia.",null,null,1]],null,"id"]"""
        val idParsed = GoogleFastTranslator.parseGoogleSingleResponse(idSample)
        assertTrue(GoogleFastTranslator.isDetectedTargetLanguage(idParsed.detectedLang, "id"))

        val clients5 =
            """[["Pos pemeriksaan mengisi kembali nyawa, mana, dan termos Anda.","en"]]"""
        val c5Parsed = GoogleFastTranslator.parseGoogleClients5Response(clients5)
        assertEquals("en", c5Parsed.detectedLang)
        assertTrue(c5Parsed.text.contains("Pos pemeriksaan"))
    }

    @Test
    fun buildsDistinctPromptsAndParsesLlmCompletionJsonArray() {
        val casualPrompt = LlmSmartTranslator.buildEnToIdSystemPrompt(TranslationTone.CASUAL)
        val polishedPrompt = LlmSmartTranslator.buildEnToIdSystemPrompt(TranslationTone.POLISHED)
        assertTrue(casualPrompt.contains("fansub manga"))
        assertTrue(casualPrompt.contains("out of your mind"))
        assertTrue(casualPrompt.contains("Cooldown"))
        assertTrue(polishedPrompt.contains("baku-komunikatif"))

        val llmResp = """
            {
              "choices": [
                {
                  "message": {
                    "content": "```json\n[\"Tunggu, kamu sudah gila?!\", \"\"]\n```"
                  }
                }
              ]
            }
        """.trimIndent()

        val items = LlmSmartTranslator.parseCompletionArray(llmResp, 2)
        assertEquals(listOf("Tunggu, kamu sudah gila?!", ""), items)
    }
}
