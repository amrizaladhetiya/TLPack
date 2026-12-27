package com.amrizaladhetiya.tlpack.core

import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min

/**
 * Compact 8-bit grayscale thumbnail (~30 KB for 120×267 phone screens) used by Auto Manga Mode
 * to detect scrolling and page turns with minimal CPU and memory overhead.
 */
class GrayscaleThumbnail(
    val width: Int,
    val height: Int,
    val pixels: ByteArray,
) {
    /**
     * Computes normalized luminance difference across the viewport while ignoring the top and
     * bottom [edgeMarginRows] (Android status bar, clock/battery, and gesture navigation bar).
     */
    fun diffViewport(
        other: GrayscaleThumbnail,
        pixelDeltaThreshold: Int,
        edgeMarginRows: Int,
    ): FrameDiffMetrics {
        if (width != other.width ||
            height != other.height ||
            pixels.size != other.pixels.size ||
            pixels.isEmpty()
        ) {
            return FrameDiffMetrics(meanAbsDiff = 1f, changedPixelRatio = 1f)
        }

        val margin = if (height > edgeMarginRows * 2) edgeMarginRows else 0
        val yStart = margin
        val yEnd = height - margin

        var totalDiff = 0L
        var changedCount = 0L
        var pixelCount = 0L

        for (y in yStart until yEnd) {
            val row = y * width
            for (x in 0 until width) {
                val idx = row + x
                val a = pixels[idx].toInt() and 0xFF
                val b = other.pixels[idx].toInt() and 0xFF
                val delta = abs(a - b)
                totalDiff += delta
                if (delta >= pixelDeltaThreshold) {
                    changedCount++
                }
                pixelCount++
            }
        }

        if (pixelCount == 0L) {
            return FrameDiffMetrics(0f, 0f)
        }
        val countF = pixelCount.toFloat()
        return FrameDiffMetrics(
            meanAbsDiff = totalDiff.toFloat() / (countF * 255f),
            changedPixelRatio = changedCount.toFloat() / countF,
        )
    }

    /**
     * Computes luminance difference across the viewport *excluding* [excludedRegions] (our own
     * translation overlay cards + Floating Bubble) and top/bottom [edgeMarginRows].
     */
    fun diffOutsideRegions(
        other: GrayscaleThumbnail,
        excludedRegions: List<ThumbRegion>,
        pixelDeltaThreshold: Int,
        edgeMarginRows: Int,
    ): Pair<FrameDiffMetrics, ThumbRegion?>? {
        if (width != other.width ||
            height != other.height ||
            pixels.size != other.pixels.size ||
            pixels.isEmpty()
        ) {
            return FrameDiffMetrics(1f, 1f) to ThumbRegion(0, 0, max(0, width - 1), max(0, height - 1))
        }

        val margin = if (height > edgeMarginRows * 2) edgeMarginRows else 0
        val yStart = margin
        val yEnd = height - margin

        val excluded = BooleanArray(pixels.size)
        val maxXLimit = (width - 1).coerceAtLeast(0)
        val maxYLimit = (height - 1).coerceAtLeast(0)
        for (region in excludedRegions) {
            val x0 = region.x0.coerceIn(0, maxXLimit)
            val y0 = region.y0.coerceIn(0, maxYLimit)
            val x1 = region.x1.coerceIn(0, maxXLimit)
            val y1 = region.y1.coerceIn(0, maxYLimit)
            if (x1 < x0 || y1 < y0) continue
            for (y in y0..y1) {
                val row = y * width
                for (x in x0..x1) {
                    excluded[row + x] = true
                }
            }
        }

        var totalDiff = 0L
        var changedCount = 0L
        var pixelCount = 0L
        var minX = Int.MAX_VALUE
        var minY = Int.MAX_VALUE
        var maxX = 0
        var maxY = 0

        for (y in yStart until yEnd) {
            val row = y * width
            for (x in 0 until width) {
                val idx = row + x
                if (excluded[idx]) continue
                val a = pixels[idx].toInt() and 0xFF
                val b = other.pixels[idx].toInt() and 0xFF
                val delta = abs(a - b)
                totalDiff += delta
                if (delta >= pixelDeltaThreshold) {
                    changedCount++
                    if (x < minX) minX = x
                    if (y < minY) minY = y
                    if (x > maxX) maxX = x
                    if (y > maxY) maxY = y
                }
                pixelCount++
            }
        }

        if (pixelCount == 0L) return null
        val countF = pixelCount.toFloat()
        val metrics = FrameDiffMetrics(
            meanAbsDiff = totalDiff.toFloat() / (countF * 255f),
            changedPixelRatio = changedCount.toFloat() / countF,
        )
        val bbox = if (changedCount > 0L) ThumbRegion(minX, minY, maxX, maxY) else null
        return metrics to bbox
    }

    /**
     * Computes luminance difference strictly inside [regions].
     */
    fun diffInRegions(
        other: GrayscaleThumbnail,
        regions: List<ThumbRegion>,
        pixelDeltaThreshold: Int,
    ): FrameDiffMetrics? {
        if (regions.isEmpty() ||
            width != other.width ||
            height != other.height ||
            pixels.size != other.pixels.size
        ) {
            return null
        }

        val visited = BooleanArray(pixels.size)
        val maxXLimit = (width - 1).coerceAtLeast(0)
        val maxYLimit = (height - 1).coerceAtLeast(0)
        var totalDiff = 0L
        var changedCount = 0L
        var pixelCount = 0L

        for (region in regions) {
            val x0 = region.x0.coerceIn(0, maxXLimit)
            val y0 = region.y0.coerceIn(0, maxYLimit)
            val x1 = region.x1.coerceIn(0, maxXLimit)
            val y1 = region.y1.coerceIn(0, maxYLimit)
            if (x1 < x0 || y1 < y0) continue
            for (y in y0..y1) {
                val row = y * width
                for (x in x0..x1) {
                    val idx = row + x
                    if (visited[idx]) continue
                    visited[idx] = true
                    val a = pixels[idx].toInt() and 0xFF
                    val b = other.pixels[idx].toInt() and 0xFF
                    val delta = abs(a - b)
                    totalDiff += delta
                    if (delta >= pixelDeltaThreshold) {
                        changedCount++
                    }
                    pixelCount++
                }
            }
        }

        if (pixelCount == 0L) return null
        val countF = pixelCount.toFloat()
        return FrameDiffMetrics(
            meanAbsDiff = totalDiff.toFloat() / (countF * 255f),
            changedPixelRatio = changedCount.toFloat() / countF,
        )
    }

    /**
     * Returns `true` when [other] looks like a uniform dark veil (e.g. screenshot flash, volume
     * dialog dim, or Android notification shade scrim) rather than real page scrolling.
     */
    fun isUniformDarken(
        other: GrayscaleThumbnail,
        pixelDeltaThreshold: Int,
        edgeMarginRows: Int,
    ): Boolean {
        if (width != other.width ||
            height != other.height ||
            pixels.size != other.pixels.size ||
            pixels.isEmpty()
        ) {
            return false
        }

        val margin = if (height > edgeMarginRows * 2) edgeMarginRows else 0
        val yStart = margin
        val yEnd = height - margin

        var darkerCount = 0L
        var brighterCount = 0L
        var totalCount = 0L
        var refMin = 255
        var refMax = 0
        var ratioSum = 0L
        var litCount = 0L

        for (y in yStart until yEnd) {
            val row = y * width
            for (x in 0 until width) {
                val idx = row + x
                val a = pixels[idx].toInt() and 0xFF
                val b = other.pixels[idx].toInt() and 0xFF
                totalCount++
                if (a < refMin) refMin = a
                if (a > refMax) refMax = a

                if (a >= b + pixelDeltaThreshold) {
                    darkerCount++
                } else if (b >= a + pixelDeltaThreshold) {
                    brighterCount++
                }

                if (a >= 64) {
                    ratioSum += (b.toLong() * 256L) / a.toLong()
                    litCount++
                }
            }
        }

        if (totalCount == 0L || litCount == 0L) return false
        if (refMax - refMin < 40) return false

        val darkerRatio = darkerCount.toFloat() / totalCount.toFloat()
        val brighterRatio = brighterCount.toFloat() / totalCount.toFloat()
        if (darkerRatio < 0.25f || brighterRatio > 0.025f) return false

        val meanRatio = (ratioSum / litCount).toInt()
        if (meanRatio !in 64..215) return false

        var consistentLit = 0L
        for (y in yStart until yEnd) {
            val row = y * width
            for (x in 0 until width) {
                val idx = row + x
                val a = pixels[idx].toInt() and 0xFF
                if (a >= 64) {
                    val b = other.pixels[idx].toInt() and 0xFF
                    val r = ((b * 256) / a)
                    if (abs(r - meanRatio) <= 32) {
                        consistentLit++
                    }
                }
            }
        }
        return (consistentLit.toFloat() / litCount.toFloat()) >= 0.80f
    }

    fun changedBounds(
        other: GrayscaleThumbnail,
        pixelDeltaThreshold: Int,
        edgeMarginRows: Int,
    ): ThumbRegion? {
        if (width != other.width ||
            height != other.height ||
            pixels.size != other.pixels.size
        ) {
            return ThumbRegion(0, 0, max(0, width - 1), max(0, height - 1))
        }
        val margin = if (height > edgeMarginRows * 2) edgeMarginRows else 0
        var minX = Int.MAX_VALUE
        var minY = Int.MAX_VALUE
        var maxX = 0
        var maxY = 0
        var any = false
        for (y in margin until (height - margin)) {
            val row = y * width
            for (x in 0 until width) {
                val idx = row + x
                val a = pixels[idx].toInt() and 0xFF
                val b = other.pixels[idx].toInt() and 0xFF
                if (abs(a - b) >= pixelDeltaThreshold) {
                    any = true
                    if (x < minX) minX = x
                    if (y < minY) minY = y
                    if (x > maxX) maxX = x
                    if (y > maxY) maxY = y
                }
            }
        }
        return if (any) ThumbRegion(minX, minY, maxX, maxY) else null
    }

    fun copy(): GrayscaleThumbnail = GrayscaleThumbnail(width, height, pixels.copyOf())
}

data class FrameDiffMetrics(
    val meanAbsDiff: Float,
    val changedPixelRatio: Float,
)

data class ThumbRegion(
    val x0: Int,
    val y0: Int,
    val x1: Int,
    val y1: Int,
)

/**
 * Converts an ARGB_8888 pixel array (typically already scaled down to ~120px wide) into a compact
 * 8-bit grayscale thumbnail using fixed-point BT.601 luminance (`0.299 R + 0.587 G + 0.114 B`).
 */
fun argbPixelsToGrayscale(
    argb: IntArray,
    width: Int,
    height: Int,
): GrayscaleThumbnail? {
    if (width <= 0 || height <= 0 || argb.size < width * height) return null
    val out = ByteArray(width * height)
    for (i in 0 until width * height) {
        val px = argb[i]
        val r = (px ushr 16) and 0xFF
        val g = (px ushr 8) and 0xFF
        val b = px and 0xFF
        val luma = (77 * r + 150 * g + 29 * b) ushr 8
        out[i] = luma.toByte()
    }
    return GrayscaleThumbnail(width, height, out)
}

/**
 * Maps screen-space rectangles into padded thumbnail-space [ThumbRegion] coordinates so Auto Manga
 * Mode ignores our own overlay cards & floating bubble when measuring scroll motion.
 */
fun mapRectsToThumbRegions(
    rects: List<LayoutRect>,
    screenWidth: Int,
    screenHeight: Int,
    thumbWidth: Int,
    thumbHeight: Int,
): List<ThumbRegion> {
    if (screenWidth <= 0 || screenHeight <= 0 || thumbWidth <= 0 || thumbHeight <= 0) {
        return emptyList()
    }
    val sx = thumbWidth.toFloat() / screenWidth.toFloat()
    val sy = thumbHeight.toFloat() / screenHeight.toFloat()
    val maxX = (thumbWidth - 1).coerceAtLeast(0)
    val maxY = (thumbHeight - 1).coerceAtLeast(0)

    return rects.mapNotNull { r ->
        if (r.w <= 0f || r.h <= 0f) return@mapNotNull null
        val x0 = (floor(r.x * sx).toInt() - 1).coerceIn(0, maxX)
        val y0 = (floor(r.y * sy).toInt() - 1).coerceIn(0, maxY)
        val x1 = (ceil(r.right * sx).toInt() + 1).coerceIn(0, maxX)
        val y1 = (ceil(r.bottom * sy).toInt() + 1).coerceIn(0, maxY)
        ThumbRegion(x0, y0, x1, y1)
    }
}

data class AutoMangaConfig(
    val settleMs: Long = 550L,
    val motionMeanThreshold: Float = 0.015f,
    val motionChangedRatio: Float = 0.055f,
    val strongChangedRatio: Float = 0.14f,
    val textRegionChangedRatio: Float = 0.08f,
    val pixelDeltaThreshold: Int = 22,
    /** Excludes Android top status bar (~4.5%) and bottom gesture bar (~4.5%). */
    val edgeMarginRows: Int = 10,
)

enum class MangaAction {
    NONE,
    HIDE_OVERLAY,
    TRIGGER_SCAN,
}

/**
 * Anti-flicker smart-debounce state machine for Android Auto Manga Mode, ported directly from
 * `crates/core/src/manga.rs` (TLPack Windows v1.0).
 *
 * Works seamlessly even though Android `MediaProjection` and `AccessibilityService.takeScreenshot`
 * capture our own overlay boxes:
 * - Adopts the first post-show composited frame (page + overlay cards) as steady-state baseline
 *   after verifying uncovered pixels outside [excludedRegions] did not scroll mid-scan.
 * - Detects scrolling across uncovered pixels outside our overlay cards + Floating Bubble, hiding
 *   immediately on real scrolls while ignoring uniform dark veils (screenshot/notification shade).
 */
class AutoMangaWatch(
    private val config: AutoMangaConfig = AutoMangaConfig(),
) {
    private var lastSeen: GrayscaleThumbnail? = null
    private var lastTranslated: GrayscaleThumbnail? = null
    private var excludedRegions: List<ThumbRegion> = emptyList()
    private var stableSinceMs: Long = 0L
    private var overlayVisible: Boolean = false
    private var awaitingPostShowBaseline: Boolean = false
    private var pendingHideTicks: Int = 0

    fun reset() {
        lastSeen = null
        lastTranslated = null
        excludedRegions = emptyList()
        stableSinceMs = 0L
        overlayVisible = false
        awaitingPostShowBaseline = false
        pendingHideTicks = 0
    }

    fun markOverlayVisible(visible: Boolean) {
        overlayVisible = visible
        awaitingPostShowBaseline = visible
        pendingHideTicks = 0
        if (!visible) {
            excludedRegions = emptyList()
        }
    }

    fun setExcludedRegions(regions: List<ThumbRegion>) {
        excludedRegions = regions
    }

    fun onFrame(frame: GrayscaleThumbnail, nowMs: Long): MangaAction {
        val prev = lastSeen
        if (prev == null) {
            lastSeen = frame
            stableSinceMs = nowMs
            return MangaAction.NONE
        }

        if (overlayVisible) {
            val reference = lastTranslated ?: prev

            // First tick right after showing the newly translated overlay: check whether the
            // uncovered background outside our overlay boxes scrolled while OCR/translate ran.
            if (awaitingPostShowBaseline) {
                awaitingPostShowBaseline = false
                val outside = reference.diffOutsideRegions(
                    other = frame,
                    excludedRegions = excludedRegions,
                    pixelDeltaThreshold = config.pixelDeltaThreshold,
                    edgeMarginRows = config.edgeMarginRows,
                )
                val checkMetrics = outside?.first ?: reference.diffViewport(
                    other = frame,
                    pixelDeltaThreshold = config.pixelDeltaThreshold,
                    edgeMarginRows = config.edgeMarginRows,
                )
                val uniformDim = reference.isUniformDarken(
                    other = frame,
                    pixelDeltaThreshold = config.pixelDeltaThreshold,
                    edgeMarginRows = config.edgeMarginRows,
                )
                // Even a modest scroll (~4.5% of uncovered pixels changing) during the ~0.6s
                // OCR+Translate round-trip means the newly painted overlay is now misaligned with
                // the scrolled page -> hide immediately and re-scan at the exact new position!
                val scrolledDuringScan = !uniformDim &&
                    checkMetrics.changedPixelRatio >= config.motionChangedRatio &&
                    checkMetrics.meanAbsDiff >= config.motionMeanThreshold * 0.85f

                if (scrolledDuringScan) {
                    lastSeen = frame
                    stableSinceMs = nowMs
                    overlayVisible = false
                    lastTranslated = null
                    excludedRegions = emptyList()
                    pendingHideTicks = 0
                    return MangaAction.HIDE_OVERLAY
                }

                // Adopt the composited (page + overlay) frame as our new steady baseline!
                lastTranslated = frame.copy()
                lastSeen = frame
                pendingHideTicks = 0
                return MangaAction.NONE
            }

            val fullMetrics = reference.diffViewport(
                other = frame,
                pixelDeltaThreshold = config.pixelDeltaThreshold,
                edgeMarginRows = config.edgeMarginRows,
            )
            val outside = reference.diffOutsideRegions(
                other = frame,
                excludedRegions = excludedRegions,
                pixelDeltaThreshold = config.pixelDeltaThreshold,
                edgeMarginRows = config.edgeMarginRows,
            )
            val effectiveMetrics = outside?.first ?: fullMetrics
            val effectiveBbox = outside?.second ?: reference.changedBounds(
                other = frame,
                pixelDeltaThreshold = config.pixelDeltaThreshold,
                edgeMarginRows = config.edgeMarginRows,
            )

            val uniformDim = reference.isUniformDarken(
                other = frame,
                pixelDeltaThreshold = config.pixelDeltaThreshold,
                edgeMarginRows = config.edgeMarginRows,
            )

            val strongPageTurn =
                effectiveMetrics.changedPixelRatio >= config.strongChangedRatio &&
                    effectiveMetrics.meanAbsDiff >= config.motionMeanThreshold

            val moderateMotion = isMeaningfulViewportChange(effectiveMetrics)

            val viewportH = max(1, frame.height - config.edgeMarginRows * 2).toFloat()
            val viewportW = max(1, frame.width).toFloat()
            val broadScrollSpan = effectiveBbox != null && (
                ((effectiveBbox.y1 - effectiveBbox.y0 + 1).toFloat() / viewportH) >= 0.40f ||
                    ((effectiveBbox.x1 - effectiveBbox.x0 + 1).toFloat() / viewportW) >= 0.55f
                )

            val textBlocksMoved = if (excludedRegions.isNotEmpty()) {
                val rm = reference.diffInRegions(frame, excludedRegions, config.pixelDeltaThreshold)
                rm != null && (
                    (moderateMotion && rm.changedPixelRatio >= config.textRegionChangedRatio) ||
                        (rm.changedPixelRatio >= 0.18f && rm.meanAbsDiff >= 0.030f)
                    )
            } else {
                false
            }

            val shouldHideNow = when {
                uniformDim -> {
                    pendingHideTicks++
                    pendingHideTicks >= 2
                }
                strongPageTurn || textBlocksMoved || (moderateMotion && broadScrollSpan) -> true
                moderateMotion && excludedRegions.isEmpty() -> {
                    pendingHideTicks++
                    pendingHideTicks >= 2
                }
                else -> {
                    pendingHideTicks = 0
                    false
                }
            }

            if (shouldHideNow) {
                lastSeen = frame
                stableSinceMs = nowMs
                overlayVisible = false
                awaitingPostShowBaseline = false
                lastTranslated = null
                excludedRegions = emptyList()
                pendingHideTicks = 0
                return MangaAction.HIDE_OVERLAY
            }

            lastSeen = frame
            return MangaAction.NONE
        }

        // Overlay is hidden: wait until viewport stops moving for >= settleMs, then scan once.
        val metrics = prev.diffViewport(
            other = frame,
            pixelDeltaThreshold = config.pixelDeltaThreshold,
            edgeMarginRows = config.edgeMarginRows,
        )

        if (isMeaningfulViewportChange(metrics)) {
            lastSeen = frame
            stableSinceMs = nowMs
            return MangaAction.NONE
        }

        if (nowMs - stableSinceMs < config.settleMs) {
            return MangaAction.NONE
        }

        val prevTranslated = lastTranslated
        val differsFromTranslated = if (prevTranslated == null) {
            true
        } else {
            val trMetrics = prevTranslated.diffViewport(
                other = frame,
                pixelDeltaThreshold = config.pixelDeltaThreshold,
                edgeMarginRows = config.edgeMarginRows,
            )
            isMeaningfulViewportChange(trMetrics)
        }

        return if (differsFromTranslated) {
            lastSeen = frame.copy()
            lastTranslated = frame
            pendingHideTicks = 0
            MangaAction.TRIGGER_SCAN
        } else {
            MangaAction.NONE
        }
    }

    private fun isMeaningfulViewportChange(m: FrameDiffMetrics): Boolean =
        (m.changedPixelRatio >= config.motionChangedRatio &&
            m.meanAbsDiff >= config.motionMeanThreshold) ||
            m.changedPixelRatio >= config.strongChangedRatio ||
            m.meanAbsDiff >= (config.motionMeanThreshold * 2.5f)
}
