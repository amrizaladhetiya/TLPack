package com.amrizaladhetiya.tlpack

import com.amrizaladhetiya.tlpack.core.BATCH_DELIMITER_TOKEN
import com.amrizaladhetiya.tlpack.core.BoundingBox
import com.amrizaladhetiya.tlpack.core.DetectedBlockLanguage
import com.amrizaladhetiya.tlpack.core.LayoutRect
import com.amrizaladhetiya.tlpack.core.OcrLine
import com.amrizaladhetiya.tlpack.core.OverlayLayoutEngine
import com.amrizaladhetiya.tlpack.core.SlangNaturalizer
import com.amrizaladhetiya.tlpack.core.TextBlockMerger
import com.amrizaladhetiya.tlpack.core.TranslationCache
import com.amrizaladhetiya.tlpack.core.TranslationCacheKey
import com.amrizaladhetiya.tlpack.core.detectBlockLanguage
import com.amrizaladhetiya.tlpack.core.extractJsonArraySlice
import com.amrizaladhetiya.tlpack.core.isEffectivelyUnchanged
import com.amrizaladhetiya.tlpack.core.isHardwareOrStatusHud
import com.amrizaladhetiya.tlpack.core.packDelimitedBatches
import com.amrizaladhetiya.tlpack.core.preprocessOcrTextForTranslation
import com.amrizaladhetiya.tlpack.core.shouldTranslateText
import com.amrizaladhetiya.tlpack.core.splitDelimitedBatch
import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TlpackCoreTest {
    @Test
    fun mergesMultilineEnglishParagraphWithHyphenationAndSeparatesSideBySideBubbles() {
        val lines = listOf(
            // Bubble 1 (left) with broken hyphenated word
            OcrLine("Checkpoints replen-", BoundingBox(40f, 100f, 220f, 30f)),
            OcrLine("ish your life and flasks.", BoundingBox(42f, 138f, 240f, 30f)),
            // Bubble 2 (right, separate column)
            OcrLine("Watch out!", BoundingBox(520f, 105f, 140f, 30f)),
            OcrLine("Boss ahead!", BoundingBox(518f, 142f, 150f, 30f)),
        )

        val blocks = TextBlockMerger.mergeLinesIntoBlocks(lines)
        assertEquals(2, blocks.size)
        assertEquals("Checkpoints replenish your life and flasks.", blocks[0].text)
        assertEquals("Watch out! Boss ahead!", blocks[1].text)
    }

    @Test
    fun filtersGamingHudAndMobileStatusBarWhilePreservingRealDialogue() {
        val hudSamples = listOf(
            "16 MS",
            "60 FPS",
            "PING 42 MS",
            "MEM: 726 MB",
            "GPU 99% 72°C",
            "61 •C 2788MHz 16.8W FLAT",
            "FPS NIA NIA I GPU 0% 0 •C OMHz OV OW N/A O MHz I CPU 10% 56 •C 2545MHz 16.9W I FLAT MA NM",
            "12:34",
            "09:58 AM",
            "85%",
            "100%",
            "5G",
            "4G+",
            "LTE",
            "VoLTE",
            "12.4 KB/s",
        )
        for (sample in hudSamples) {
            assertTrue("Expected HUD filtered: $sample", isHardwareOrStatusHud(sample))
            assertFalse("Expected skipped: $sample", shouldTranslateText(sample))
        }

        // Status bar item at very top of 2400px phone screen is ignored.
        assertFalse(
            shouldTranslateText(
                "Telkomsel",
                bounds = BoundingBox(20f, 10f, 120f, 32f),
                screenHeight = 2400f,
            ),
        )

        val realDialogue = listOf(
            "Press E to interact",
            "A flat tire on the road",
            "Wait, are you out of your mind?!",
        )
        for (real in realDialogue) {
            assertFalse("False HUD filter on: $real", isHardwareOrStatusHud(real))
            assertTrue("Real text dropped: $real", shouldTranslateText(real))
        }
    }

    @Test
    fun autoSkipsIndonesianBlocksWhileKeepingEnglishRpgManaText() {
        assertEquals(
            DetectedBlockLanguage.INDONESIAN,
            detectBlockLanguage("Ini adalah teks bahasa Indonesia yang tidak boleh diterjemahkan ulang."),
        )
        assertEquals(
            DetectedBlockLanguage.INDONESIAN,
            detectBlockLanguage("Di mana kamu harus pergi sekarang?"),
        )
        assertEquals(
            DetectedBlockLanguage.INDONESIAN,
            detectBlockLanguage("Gila, ini beneran sudah jadi aplikasinya!"),
        )

        // English RPG text containing "mana" MUST stay English.
        assertEquals(
            DetectedBlockLanguage.ENGLISH,
            detectBlockLanguage("Checkpoints replenish your life, mana, and flasks."),
        )
        assertEquals(
            DetectedBlockLanguage.ENGLISH,
            detectBlockLanguage("YOU HAVE GAINED A PASSIVE POINT!"),
        )
    }

    @Test
    fun naturalizesEnglishSlangAndDifferentiatesCasualVsPolishedTone() {
        val pre1 = SlangNaturalizer.preprocessEnglishSlangAndIdioms(
            "Wait, are you out of your mind?! No way we're beating this boss without healing flasks.",
            TranslationTone.CASUAL,
        )
        assertTrue(pre1.contains("lost your mind"))
        assertTrue(pre1.contains("no chance we are"))
        assertTrue(pre1.contains("boss"))

        val pre2 = SlangNaturalizer.preprocessEnglishSlangAndIdioms(
            "TBH, my bad, bro, I messed up the timing. We're cooked. GG!",
            TranslationTone.CASUAL,
        )
        assertTrue(pre2.contains("Honestly"))
        assertTrue(pre2.contains("sorry, my fault"))
        assertTrue(pre2.contains("missed the timing"))
        assertTrue(pre2.contains("We are doomed"))
        assertTrue(pre2.contains("GG!"))

        val literalId =
            "Tunggu, apakah Anda kehilangan akal sehat?! Kami ditakdirkan melawan bos ini tanpa labu penyembuh. Saya mengacaukan pengaturan waktu dan waktu pendinginan keterampilan."

        val casual = SlangNaturalizer.naturalizeIndonesianWithTone(literalId, TranslationTone.CASUAL)
        assertTrue(casual.contains("apa kamu"))
        assertTrue(casual.contains("sudah gila"))
        assertTrue(casual.contains("Kita tamat"))
        assertTrue(casual.contains("boss ini"))
        assertTrue(casual.contains("flask penyembuh"))
        assertTrue(casual.contains("Aku"))
        assertTrue(casual.contains("timing"))
        assertTrue(casual.contains("cooldown skill"))

        val polished = SlangNaturalizer.naturalizeIndonesianWithTone(literalId, TranslationTone.POLISHED)
        assertTrue(polished.contains("Anda"))
        assertTrue(polished.contains("Saya"))
        assertTrue(polished.contains("Kita dalam bahaya besar"))
        assertTrue(polished.contains("boss ini"))
        assertTrue(polished.contains("cooldown skill"))

        assertEquals(
            "If you replenish your life, mana.",
            preprocessOcrTextForTranslation("Ifyou replen- ish your life , mana ."),
        )
        assertTrue(isEffectivelyUnchanged("CHECKPOINT", "checkpoint"))
        assertFalse(isEffectivelyUnchanged("Press start", "Tekan mulai"))
    }

    @Test
    fun lruCacheEvictsOldestAndIsolatesTonesAndProviders() {
        val cache = TranslationCache(maxCapacity = 2)
        val k1 = TranslationCacheKey(AiProviderPreset.INSTANT, TranslationTone.CASUAL, "en", "id", "Alpha")
        val k2 = TranslationCacheKey(AiProviderPreset.INSTANT, TranslationTone.POLISHED, "en", "id", "Alpha")
        val k3 = TranslationCacheKey(AiProviderPreset.GROQ, TranslationTone.CASUAL, "en", "id", "Alpha")

        cache.put(k1, "Alfa santai")
        cache.put(k2, "Alfa rapi")
        assertEquals(2, cache.size())
        // Touch k1 so k2 becomes least-recently-used.
        assertEquals("Alfa santai", cache.get(k1))

        cache.put(k3, "Alfa Groq")
        assertEquals(2, cache.size())
        assertEquals("Alfa santai", cache.get(k1))
        assertNull(cache.get(k2))
        assertEquals("Alfa Groq", cache.get(k3))

        assertEquals(2, cache.clear())
        assertEquals(0, cache.size())
    }

    @Test
    fun packsSplitsBatchesAndExtractsJsonArraySlices() {
        val inputs = listOf("Block one", "Block two", "Block three")
        val batches = packDelimitedBatches(inputs, maxChars = 900, maxItems = 10)
        assertEquals(1, batches.size)

        val fakeResp = "Blok satu\n$BATCH_DELIMITER_TOKEN\nBlok dua\n⟦ 987654 ⟧\nBlok tiga"
        val split = splitDelimitedBatch(fakeResp, 3)
        assertEquals(listOf("Blok satu", "Blok dua", "Blok tiga"), split)

        val fenced = "```json\n[\"Halo\", \"Dunia\"]\n```"
        assertEquals("[\"Halo\", \"Dunia\"]", extractJsonArraySlice(fenced))
    }

    @Test
    fun verticalCollisionResolverEnforcesStrictMaxShiftCap() {
        val rects = mutableListOf(
            LayoutRect(x = 20f, y = 100f, w = 300f, h = 60f, originalY = 100f),
            LayoutRect(x = 20f, y = 158f, w = 300f, h = 40f, originalY = 158f), // minor 2px overlap -> shifted cleanly
            LayoutRect(x = 20f, y = 120f, w = 300f, h = 40f, originalY = 120f), // huge overlap -> capped, no domino push
        )
        OverlayLayoutEngine.resolveVerticalCollisions(
            rects = rects,
            canvasHeight = 1920f,
            minGapPx = 4f,
            maxShiftPx = 14f,
        )
        for (r in rects) {
            assertTrue(
                "Box shifted too far from originalY: ${r.y - r.originalY}",
                r.y - r.originalY <= 14.01f,
            )
        }
    }

    @Test
    fun proportionalFontAndPaddingScaleWithScannedLineHeight() {
        val density = 3.0f

        // Tiny zoomed-out PDF text (~20px tall on 1080x2400 phone): must stay small & compact!
        val tiny = OverlayLayoutEngine.computeProportionalMetrics(20f, density)
        assertTrue("Tiny PDF maxFont too large: ${tiny.maxFontPx}", tiny.maxFontPx in 14f..18f)
        assertTrue("Tiny PDF minFont too large: ${tiny.minFontPx}", tiny.minFontPx <= 14f)
        assertTrue("Tiny PDF padY too large: ${tiny.padY}", tiny.padY <= 6f)

        // Medium manga/web article text (~45px tall): comfortable medium size.
        val medium = OverlayLayoutEngine.computeProportionalMetrics(45f, density)
        assertTrue(medium.maxFontPx > tiny.maxFontPx * 1.8f)
        assertTrue(medium.maxFontPx in 34f..42f)

        // Large game title / big heading (~90px tall): automatically scales big!
        val large = OverlayLayoutEngine.computeProportionalMetrics(90f, density)
        assertTrue(large.maxFontPx > medium.maxFontPx * 1.6f)

        // Safe max bottoms prevent paragraph 1 from overlapping heading 2 right below it.
        val blocks = listOf(
            BoundingBox(40f, 100f, 900f, 60f), // bottom = 160
            BoundingBox(200f, 185f, 400f, 24f), // top = 185 (25px gap)
        )
        val maxBottoms = OverlayLayoutEngine.computeSafeMaxBottoms(blocks, 2400f, minGapPx = 6f)
        assertEquals(179f, maxBottoms[0], 0.1f)
        assertEquals(2400f, maxBottoms[1], 0.1f)
    }

    @Test
    fun mergesSameRowItalicFragmentsWhileKeepingColumnsAndCenteredHeadingsSeparate() {
        val lines = listOf(
            // Centered narrow heading above a wide body paragraph
            OcrLine("Examples of Uncountable Nouns", BoundingBox(330f, 950f, 340f, 24f)),
            // ML Kit split one visual line around italicized "a courage" into 2 horizontal fragments
            OcrLine("Incorrect: This cliff is scary to climb. It's a good thing I", BoundingBox(120f, 990f, 480f, 24f)),
            OcrLine("have a courage. (Courage is not", BoundingBox(612f, 991f, 300f, 24f)),
            // Next wrapped line of the same paragraph
            OcrLine("something that can be divided, so do not place a before it.)", BoundingBox(120f, 1020f, 520f, 24f)),
            // Far-apart footer columns on the same horizontal row (must NOT merge!)
            OcrLine("Articles (a/an/the), Spring 2014.", BoundingBox(120f, 1140f, 280f, 22f)),
            OcrLine("1 of 4", BoundingBox(880f, 1141f, 60f, 22f)),
        )

        val blocks = TextBlockMerger.mergeLinesIntoBlocks(lines)
        assertEquals(4, blocks.size)
        assertEquals("Examples of Uncountable Nouns", blocks[0].text)
        assertEquals(
            "Incorrect: This cliff is scary to climb. It's a good thing I have a courage. (Courage is not something that can be divided, so do not place a before it.)",
            blocks[1].text,
        )
        assertEquals("Articles (a/an/the), Spring 2014.", blocks[2].text)
        assertEquals("1 of 4", blocks[3].text)
    }

    @Test
    fun clampsGlitchySingleLineHeightAndHorizontalExpansionNeighbors() {
        // Long prose line glitchily reported 68px tall on a 22px body page -> clamped!
        val clampedProse = OverlayLayoutEngine.clampOutlierLineHeight(
            blockAvgLineH = 68f,
            pageMedianLineH = 22f,
            lineCount = 1,
            wordCount = 8,
        )
        assertTrue("Expected prose outlier clamped, got $clampedProse", clampedProse <= 28f)

        // Genuine big short heading ("Boss Battle") stays large!
        val bigTitle = OverlayLayoutEngine.clampOutlierLineHeight(
            blockAvgLineH = 68f,
            pageMedianLineH = 22f,
            lineCount = 1,
            wordCount = 2,
        )
        assertEquals(68f, bigTitle, 0.01f)

        // Horizontal neighbors prevent widening into each other
        val rowBlocks = listOf(
            BoundingBox(100f, 500f, 250f, 26f), // right = 350
            BoundingBox(400f, 502f, 250f, 26f), // left = 400
        )
        val hBounds = OverlayLayoutEngine.computeSafeHorizontalBounds(rowBlocks, 1080f, minGapPx = 8f)
        assertEquals(392f, hBounds[0].maxRight, 0.1f)
        assertEquals(358f, hBounds[1].minLeft, 0.1f)
    }
}
