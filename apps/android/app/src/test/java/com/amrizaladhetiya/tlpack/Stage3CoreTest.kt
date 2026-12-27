package com.amrizaladhetiya.tlpack

import com.amrizaladhetiya.tlpack.core.AutoMangaConfig
import com.amrizaladhetiya.tlpack.core.AutoMangaWatch
import com.amrizaladhetiya.tlpack.core.BoundingBox
import com.amrizaladhetiya.tlpack.core.CropRect
import com.amrizaladhetiya.tlpack.core.DismissZoneGeometry
import com.amrizaladhetiya.tlpack.core.GrayscaleThumbnail
import com.amrizaladhetiya.tlpack.core.LayoutRect
import com.amrizaladhetiya.tlpack.core.MangaAction
import com.amrizaladhetiya.tlpack.core.OcrLine
import com.amrizaladhetiya.tlpack.core.RegionGeometry
import com.amrizaladhetiya.tlpack.core.argbPixelsToGrayscale
import com.amrizaladhetiya.tlpack.core.mapRectsToThumbRegions
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class Stage3CoreTest {

    private fun syntheticThumb(w: Int, h: Int, base: Int): GrayscaleThumbnail =
        GrayscaleThumbnail(w, h, ByteArray(w * h) { base.toByte() })

    private fun fillRect(
        thumb: GrayscaleThumbnail,
        x0: Int,
        y0: Int,
        x1: Int,
        y1: Int,
        value: Int,
    ) {
        val bx1 = x1.coerceAtMost(thumb.width - 1)
        val by1 = y1.coerceAtMost(thumb.height - 1)
        for (y in y0.coerceAtLeast(0)..by1) {
            val row = y * thumb.width
            for (x in x0.coerceAtLeast(0)..bx1) {
                thumb.pixels[row + x] = value.toByte()
            }
        }
    }

    @Test
    fun argbPixelsToGrayscaleMatchesBt601Luminance() {
        val argb = intArrayOf(
            0xFFFF0000.toInt(), // pure red -> (77*255)>>8 = 76
            0xFF00FF00.toInt(), // pure green -> (150*255)>>8 = 149
            0xFF0000FF.toInt(), // pure blue -> (29*255)>>8 = 28
            0xFFFFFFFF.toInt(), // white -> 255
        )
        val thumb = argbPixelsToGrayscale(argb, 2, 2)
        assertNotNull(thumb)
        assertEquals(76, thumb!!.pixels[0].toInt() and 0xFF)
        assertEquals(149, thumb.pixels[1].toInt() and 0xFF)
        assertEquals(28, thumb.pixels[2].toInt() and 0xFF)
        assertEquals(255, thumb.pixels[3].toInt() and 0xFF)
    }

    @Test
    fun autoMangaTriggersOnceAfterSettleAndAdoptsOverlayWithoutSelfHide() {
        val watch = AutoMangaWatch(
            AutoMangaConfig(settleMs = 500L, edgeMarginRows = 4),
        )

        val page1 = syntheticThumb(60, 100, 220)
        // Draw manga panel content in center
        fillRect(page1, 6, 15, 52, 80, 180)

        // Tick 1: initial baseline -> NONE
        assertEquals(MangaAction.NONE, watch.onFrame(page1.copy(), 0L))
        // Tick 2: still settling (< 500ms) -> NONE
        assertEquals(MangaAction.NONE, watch.onFrame(page1.copy(), 300L))
        // Tick 3: settled (>= 500ms) -> TRIGGER_SCAN
        assertEquals(MangaAction.TRIGGER_SCAN, watch.onFrame(page1.copy(), 600L))

        // Overlay becomes visible over a dialogue card at (10, 20, 40x16)
        val cardRegions = mapRectsToThumbRegions(
            rects = listOf(LayoutRect(100f, 200f, 400f, 160f, 200f)),
            screenWidth = 600,
            screenHeight = 1000,
            thumbWidth = 60,
            thumbHeight = 100,
        )
        watch.setExcludedRegions(cardRegions)
        watch.markOverlayVisible(true)

        // Next captured frame now contains our dark overlay box inside cardRegions
        val page1WithOverlay = page1.copy()
        fillRect(page1WithOverlay, 10, 20, 50, 36, 15)

        // Post-show baseline must be adopted cleanly without triggering HIDE_OVERLAY!
        assertEquals(MangaAction.NONE, watch.onFrame(page1WithOverlay.copy(), 1200L))
        // Subsequent static frames remain rock-solid
        assertEquals(MangaAction.NONE, watch.onFrame(page1WithOverlay.copy(), 1800L))

        // User scrolls to a completely different page -> immediate HIDE_OVERLAY
        val page2 = syntheticThumb(60, 100, 35)
        fillRect(page2, 5, 12, 54, 88, 240)
        assertEquals(MangaAction.HIDE_OVERLAY, watch.onFrame(page2.copy(), 2400L))

        // Settles on page 2 -> triggers a fresh scan
        assertEquals(MangaAction.TRIGGER_SCAN, watch.onFrame(page2.copy(), 3000L))
    }

    @Test
    fun autoMangaIgnoresStatusBarClockChangesAndSingleTickDimVeil() {
        val watch = AutoMangaWatch(
            AutoMangaConfig(settleMs = 500L, edgeMarginRows = 6),
        )

        val page = syntheticThumb(60, 100, 210)
        fillRect(page, 10, 20, 50, 80, 40) // real contrast

        assertEquals(MangaAction.NONE, watch.onFrame(page.copy(), 0L))
        assertEquals(MangaAction.TRIGGER_SCAN, watch.onFrame(page.copy(), 600L))
        watch.markOverlayVisible(true)
        assertEquals(MangaAction.NONE, watch.onFrame(page.copy(), 1200L))

        // Status bar top rows (0..5) flip completely -> must be ignored!
        val statusBarChanged = page.copy()
        fillRect(statusBarChanged, 0, 0, 59, 5, 10)
        assertEquals(MangaAction.NONE, watch.onFrame(statusBarChanged, 1800L))

        // 1-frame uniform 50% darken flash (e.g. screenshot veil) -> guarded on first tick!
        val dimmed = GrayscaleThumbnail(
            width = page.width,
            height = page.height,
            pixels = ByteArray(page.pixels.size) { i ->
                (((page.pixels[i].toInt() and 0xFF) * 140) / 256).toByte()
            },
        )
        assertEquals(MangaAction.NONE, watch.onFrame(dimmed, 2400L))
    }

    @Test
    fun regionGeometryNormalizesReverseDragAndOffsetsCroppedOcrLines() {
        // Dragged bottom-right -> top-left on 1080×2400 display
        val crop = RegionGeometry.normalizeSelectionToBitmapCrop(
            startX = 900f,
            startY = 1800f,
            endX = 100f,
            endY = 1400f,
            overlayOffsetX = 0,
            overlayOffsetY = 0,
            displayWidth = 1080,
            displayHeight = 2400,
            bitmapWidth = 1080,
            bitmapHeight = 2400,
        )
        assertEquals(CropRect(x = 100, y = 1400, width = 800, height = 400), crop)

        // Accidental tiny tap returns null
        val tooSmall = RegionGeometry.normalizeSelectionToBitmapCrop(
            startX = 200f,
            startY = 200f,
            endX = 215f,
            endY = 210f,
            overlayOffsetX = 0,
            overlayOffsetY = 0,
            displayWidth = 1080,
            displayHeight = 2400,
            bitmapWidth = 1080,
            bitmapHeight = 2400,
        )
        assertNull(tooSmall)

        // Cropped OCR lines map back accurately to full screen
        val croppedLines = listOf(
            OcrLine("Press Start", BoundingBox(20f, 30f, 200f, 40f)),
        )
        val fullScreen = RegionGeometry.offsetLinesFromCrop(croppedLines, crop!!)
        assertEquals(120f, fullScreen[0].bounds.x, 0.01f)
        assertEquals(1430f, fullScreen[0].bounds.y, 0.01f)
    }

    @Test
    fun regionGeometryExcludesBubbleHitWhileKeepingDialogueNearby() {
        val bubble = LayoutRect(x = 920f, y = 800f, w = 150f, h = 150f, originalY = 800f)
        val bubbleText = BoundingBox(x = 955f, y = 845f, width = 80f, height = 60f)
        val normalText = BoundingBox(x = 120f, y = 845f, width = 500f, height = 60f)

        assertTrue(RegionGeometry.isInsideExcludedRect(bubbleText, bubble))
        assertFalse(RegionGeometry.isInsideExcludedRect(normalText, bubble))
    }

    @Test
    fun autoMangaCatchesModestScrollDuringInFlightScanAndHidesStaleOverlay() {
        val watch = AutoMangaWatch(
            AutoMangaConfig(settleMs = 500L, edgeMarginRows = 4),
        )

        val pageBefore = syntheticThumb(60, 100, 235)
        fillRect(pageBefore, 6, 20, 54, 30, 30)
        fillRect(pageBefore, 6, 48, 54, 58, 30)
        fillRect(pageBefore, 6, 72, 54, 82, 30)

        assertEquals(MangaAction.NONE, watch.onFrame(pageBefore.copy(), 0L))
        assertEquals(MangaAction.TRIGGER_SCAN, watch.onFrame(pageBefore.copy(), 600L))
        watch.markOverlayVisible(true)

        // Page scrolled up by ~8px while OCR+Translate was in flight (~8% uncovered pixels changed)
        val pageScrolledSlightly = syntheticThumb(60, 100, 235)
        fillRect(pageScrolledSlightly, 6, 12, 54, 22, 30)
        fillRect(pageScrolledSlightly, 6, 40, 54, 50, 30)
        fillRect(pageScrolledSlightly, 6, 64, 54, 74, 30)

        // Must immediately return HIDE_OVERLAY rather than locking in misaligned boxes!
        assertEquals(MangaAction.HIDE_OVERLAY, watch.onFrame(pageScrolledSlightly, 860L))
    }

    @Test
    fun dismissZoneCentersHorizontallyAtBottomInBothPortraitAndLandscape() {
        val density = 3.0f

        // Portrait phone (1080x2400)
        val portrait = DismissZoneGeometry.compute(1080, 2400, density)
        assertEquals(540f, portrait.centerX, 0.1f)
        assertTrue(portrait.centerY in 2050f..2250f)
        assertTrue(portrait.captureRadiusPx >= 220f)
        assertTrue(portrait.isInsideCaptureZone(540f, portrait.centerY))
        assertTrue(portrait.isInsideCaptureZone(540f + 180f, portrait.centerY))
        assertFalse(portrait.isInsideCaptureZone(120f, 500f))

        // Landscape game (2400x1080) — dead-center bottom with compact clearance
        val landscape = DismissZoneGeometry.compute(2400, 1080, density)
        assertEquals(1200f, landscape.centerX, 0.1f)
        assertTrue(landscape.centerY in 860f..980f)
        assertTrue(landscape.isInsideCaptureZone(1200f, landscape.centerY))
        assertTrue(landscape.isInsideCaptureZone(1200f - 150f, landscape.centerY))
        assertFalse(landscape.isInsideCaptureZone(200f, 300f))
    }
}
