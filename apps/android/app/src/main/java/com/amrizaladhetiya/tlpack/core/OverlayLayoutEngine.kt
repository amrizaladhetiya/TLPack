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
 *   so tiny zoomed-out PDF text stays compact without overlapping neighboring paragraphs, while
 *   large manga bubbles and game headings automatically render big and bold.
 * - Computes safe vertical headroom before each block touches the next block underneath.
 * - Enforces a strict maximum vertical shift cap to prevent domino overlap cascades.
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
     * Computes proportional font bounds and padding strictly tied to the scanned text size.
     */
    fun computeProportionalMetrics(
        avgLineHeightPx: Float,
        density: Float,
    ): ProportionalBoxMetrics {
        val d = density.coerceAtLeast(1f)
        val lineH = avgLineHeightPx.coerceAtLeast(6f * d * 0.5f)

        // Match scanned visual scale: ~84% of line box height is close to the original cap+descender size.
        val maxFont = (lineH * 0.84f).coerceIn(4.8f * d, 34f * d)
        // Normal shrink target allows Indonesian text (~15-25% longer than English) to wrap cleanly
        // inside the original footprint without blowing up small PDF lines.
        val minFont = min(lineH * 0.58f, 9.0f * d)
            .coerceIn(4.2f * d, maxFont)
        // Emergency floor used only when a box would otherwise collide into a neighboring block below.
        val floorFont = min(minFont, max(3.6f * d, lineH * 0.46f))

        val padX = (lineH * 0.28f).coerceIn(2.0f * d, 9.0f * d)
        val padY = (lineH * 0.14f).coerceIn(1.2f * d, 5.5f * d)
        val cornerRadius = (lineH * 0.24f).coerceIn(2.5f * d, 8.5f * d)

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
                // Only consider blocks that start below the top of `cur`.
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
