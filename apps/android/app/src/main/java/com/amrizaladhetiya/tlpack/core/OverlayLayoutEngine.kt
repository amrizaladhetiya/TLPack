package com.amrizaladhetiya.tlpack.core

import kotlin.math.max
import kotlin.math.min

/**
 * Mutable rectangle used during overlay box layout and strict vertical collision resolution.
 */
data class LayoutRect(
    var x: Float,
    var y: Float,
    var w: Float,
    var h: Float,
    val originalY: Float = y,
) {
    val right: Float get() = x + w
    val bottom: Float get() = y + h
}

/**
 * Safe horizontal `[minLeft, maxRight]` bounds available to a block without colliding into
 * horizontally adjacent sibling blocks on the same visual row.
 */
data class HorizontalBounds(
    val minLeft: Float,
    val maxRight: Float,
)

/**
 * Proportional typography and card chrome metrics derived directly from the scanned OCR line height.
 */
data class ProportionalBoxMetrics(
    val minFontPx: Float,
    val maxFontPx: Float,
    val absoluteFloorFontPx: Float,
    val padX: Float,
    val padY: Float,
    val cornerRadius: Float,
)

/**
 * Pure-Kotlin layout math for Android [com.amrizaladhetiya.tlpack.overlay.TranslationOverlayView]:
 * - Scales font size, padding, and corner radius directly from each block's scanned `avgLineHeightPx`
 *   while capping glitchy single-line OCR height spikes on long prose sentences against the page's
 *   median line height.
 * - Computes safe vertical headroom AND safe horizontal bounds so no block ever overlaps a
 *   sibling heading, column, or paragraph.
 */
object OverlayLayoutEngine {
    /**
     * Computes representative line height (median, resistant to single tall/short OCR glitches).
     */
    fun representativeLineHeight(lineHeights: List<Float>, fallbackBlockHeight: Float): Float {
        val valid = lineHeights.filter { it > 1f }.sorted()
        if (valid.isEmpty()) return fallbackBlockHeight.coerceAtLeast(8f)
        val mid = valid.size / 2
        return if (valid.size % 2 == 1) {
            valid[mid]
        } else {
            (valid[mid - 1] + valid[mid]) * 0.5f
        }
    }

    /**
     * Guards against occasional ML Kit bounding-box height spikes on a single long prose line
     * (e.g., slightly skewed PDF line reported 2.5× taller than the rest of the page). Short
     * headings/labels (`<= 5` words) retain their natural large height.
     */
    fun clampOutlierLineHeight(
        blockAvgLineH: Float,
        pageMedianLineH: Float,
        lineCount: Int,
        wordCount: Int,
    ): Float {
        if (pageMedianLineH <= 1f) return blockAvgLineH
        // Long multi-word sentences in a single OCR box should not suddenly become giant poster
        // typography when the rest of the page uses small body font.
        if (lineCount <= 1 && wordCount >= 6 && blockAvgLineH > pageMedianLineH * 1.55f) {
            return pageMedianLineH * 1.25f
        }
        return blockAvgLineH
    }

    /**
     * Computes proportional font bounds and padding strictly tied to the scanned text size.
     */
    fun computeProportionalMetrics(
        avgLineHeightPx: Float,
        density: Float,
    ): ProportionalBoxMetrics {
        val d = density.coerceAtLeast(1f)
        val lineH = avgLineHeightPx.coerceAtLeast(6f * d * 0.5f)

        val maxFont = (lineH * 0.84f).coerceIn(4.8f * d, 32f * d)
        val minFont = min(lineH * 0.58f, 9.0f * d)
            .coerceIn(4.2f * d, maxFont)
        val floorFont = min(minFont, max(3.6f * d, lineH * 0.46f))

        val padX = (lineH * 0.26f).coerceIn(2.0f * d, 8.5f * d)
        val padY = (lineH * 0.13f).coerceIn(1.0f * d, 5.0f * d)
        val cornerRadius = (lineH * 0.24f).coerceIn(2.5f * d, 8.0f * d)

        return ProportionalBoxMetrics(
            minFontPx = minFont,
            maxFontPx = maxFont,
            absoluteFloorFontPx = floorFont,
            padX = padX,
            padY = padY,
            cornerRadius = cornerRadius,
        )
    }

    /**
     * Computes the maximum safe bottom Y each original block may expand to without covering
     * a distinct horizontally-overlapping block directly below it.
     */
    fun computeSafeMaxBottoms(
        blocks: List<BoundingBox>,
        canvasHeight: Float,
        minGapPx: Float,
    ): FloatArray {
        val maxBottoms = FloatArray(blocks.size) { canvasHeight }
        for (i in blocks.indices) {
            val cur = blocks[i]
            var limit = canvasHeight
            for (j in blocks.indices) {
                if (i == j) continue
                val other = blocks[j]
                if (other.top <= cur.top + cur.height * 0.35f) continue
                val overlap = min(cur.right, other.right) - max(cur.left, other.left)
                val minW = min(cur.width, other.width).coerceAtLeast(1f)
                if (overlap <= minW * 0.10f) continue
                val candidateLimit = (other.top - minGapPx).coerceAtLeast(cur.bottom)
                if (candidateLimit < limit) {
                    limit = candidateLimit
                }
            }
            maxBottoms[i] = limit
        }
        return maxBottoms
    }

    /**
     * Computes safe horizontal expansion limits `[minLeft, maxRight]` so widening a narrow
     * 1-line translation card never covers an adjacent block on the same visual row.
     */
    fun computeSafeHorizontalBounds(
        blocks: List<BoundingBox>,
        canvasWidth: Float,
        minGapPx: Float,
    ): Array<HorizontalBounds> {
        return Array(blocks.size) { i ->
            val cur = blocks[i]
            var minLeft = 0f
            var maxRight = canvasWidth
            for (j in blocks.indices) {
                if (i == j) continue
                val other = blocks[j]
                val vOverlap = cur.verticalOverlap(other)
                val minH = min(cur.height, other.height).coerceAtLeast(1f)
                if (vOverlap <= minH * 0.20f) continue

                if (other.right <= cur.left + minGapPx) {
                    minLeft = max(minLeft, (other.right + minGapPx).coerceAtMost(cur.left))
                } else if (other.left >= cur.right - minGapPx) {
                    maxRight = min(maxRight, (other.left - minGapPx).coerceAtLeast(cur.right))
                }
            }
            HorizontalBounds(minLeft = minLeft, maxRight = maxRight)
        }
    }

    /**
     * Resolves minor vertical overlaps between translated overlay boxes while enforcing a strict
     * maximum shift (`maxShiftPx`) so a shifted box NEVER causes a domino cascade covering
     * unrelated lines below.
     */
    fun resolveVerticalCollisions(
        rects: MutableList<LayoutRect>,
        canvasHeight: Float,
        minGapPx: Float,
        maxShiftPx: Float,
    ) {
        if (rects.size <= 1) return

        rects.sortWith(compareBy<LayoutRect> { it.y }.thenBy { it.x })

        for (i in 1 until rects.size) {
            val current = rects[i]
            val maxAllowedY = min(
                current.originalY + maxShiftPx,
                (canvasHeight - current.h).coerceAtLeast(0f),
            )
            var targetY = current.y

            for (j in 0 until i) {
                val above = rects[j]
                val horizOverlap = min(current.right, above.right) - max(current.x, above.x)
                val minW = min(current.w, above.w).coerceAtLeast(1f)
                if (horizOverlap <= minW * 0.12f) continue

                val desiredTop = above.bottom + minGapPx
                if (targetY < desiredTop && desiredTop <= maxAllowedY) {
                    targetY = desiredTop
                }
            }

            current.y = targetY.coerceIn(0f, (canvasHeight - current.h).coerceAtLeast(0f))
        }
    }
}
