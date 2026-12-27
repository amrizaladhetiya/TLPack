package com.amrizaladhetiya.tlpack.core

import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Validated pixel sub-rectangle within a captured full-screen bitmap for Region Select OCR.
 */
data class CropRect(
    val x: Int,
    val y: Int,
    val width: Int,
    val height: Int,
)

/**
 * Pure-Kotlin coordinate math for Region Select (Scan Area) on Android.
 * Handles arbitrary drag direction, overlay window insets/offsets, display-to-bitmap scaling, and
 * remapping cropped OCR bounding boxes back into full-screen coordinates.
 */
object RegionGeometry {
    /**
     * Converts a user-dragged rectangle in overlay view coordinates into a safe, clamped
     * [CropRect] in captured bitmap pixel coordinates, or returns `null` if the selection is too
     * small (e.g. an accidental tap).
     */
    fun normalizeSelectionToBitmapCrop(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        overlayOffsetX: Int,
        overlayOffsetY: Int,
        displayWidth: Int,
        displayHeight: Int,
        bitmapWidth: Int,
        bitmapHeight: Int,
        minWidthPx: Int = 48,
        minHeightPx: Int = 36,
    ): CropRect? {
        if (displayWidth <= 0 || displayHeight <= 0 || bitmapWidth <= 0 || bitmapHeight <= 0) {
            return null
        }

        val leftScreen = min(startX, endX) + overlayOffsetX.toFloat()
        val topScreen = min(startY, endY) + overlayOffsetY.toFloat()
        val rightScreen = max(startX, endX) + overlayOffsetX.toFloat()
        val bottomScreen = max(startY, endY) + overlayOffsetY.toFloat()

        val scaleX = bitmapWidth.toFloat() / displayWidth.toFloat()
        val scaleY = bitmapHeight.toFloat() / displayHeight.toFloat()

        val bx0 = (leftScreen * scaleX).roundToInt().coerceIn(0, bitmapWidth - 1)
        val by0 = (topScreen * scaleY).roundToInt().coerceIn(0, bitmapHeight - 1)
        val bx1 = (rightScreen * scaleX).roundToInt().coerceIn(bx0, bitmapWidth)
        val by1 = (bottomScreen * scaleY).roundToInt().coerceIn(by0, bitmapHeight)

        val w = bx1 - bx0
        val h = by1 - by0
        if (w < minWidthPx || h < minHeightPx) return null

        return CropRect(x = bx0, y = by0, width = w, height = h)
    }

    /**
     * Shifts OCR lines extracted from a cropped sub-bitmap back into full-screen bitmap coordinates
     * so `TranslationOverlayView` paints cards at the exact original screen locations.
     */
    fun offsetLinesFromCrop(lines: List<OcrLine>, crop: CropRect): List<OcrLine> {
        if (crop.x == 0 && crop.y == 0) return lines
        val dx = crop.x.toFloat()
        val dy = crop.y.toFloat()
        return lines.map { line ->
            line.copy(
                bounds = line.bounds.copy(
                    x = line.bounds.x + dx,
                    y = line.bounds.y + dy,
                ),
            )
        }
    }

    /**
     * Returns `true` if the center of [bounds] falls inside the floating bubble screen rectangle,
     * allowing Auto Manga Mode to skip accidental OCR hits on the TLPack bubble itself without
     * flickering/hiding the bubble on every scan.
     */
    fun isInsideExcludedRect(bounds: BoundingBox, excluded: LayoutRect?): Boolean {
        if (excluded == null) return false
        val cx = bounds.x + bounds.width * 0.5f
        val cy = bounds.y + bounds.height * 0.5f
        return cx >= excluded.x && cx <= excluded.right && cy >= excluded.y && cy <= excluded.bottom
    }
}
