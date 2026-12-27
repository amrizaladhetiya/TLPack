package com.amrizaladhetiya.tlpack.core

import kotlin.math.hypot

/**
 * Screen-space geometry for the bottom-center circular `X` drag-to-close target, adapting cleanly
 * between Portrait reading (manga/articles) and Landscape gaming.
 */
data class DismissZoneMetrics(
    val centerX: Float,
    val centerY: Float,
    val visualRadiusPx: Float,
    val captureRadiusPx: Float,
) {
    /**
     * Returns `true` when point `(px, py)` falls within the generous capture reach of the `X` zone.
     */
    fun isInsideCaptureZone(px: Float, py: Float): Boolean =
        hypot(px - centerX, py - centerY) <= captureRadiusPx
}

object DismissZoneGeometry {
    /**
     * Computes the bottom-center `X` target position and generous magnetic capture radius for the
     * current screen orientation (`width` × `height`).
     *
     * - Always horizontally centered (`width * 0.5f`) in both Portrait and Landscape.
     * - Uses a higher bottom clearance in Portrait (`~88 dp`) to sit cleanly above the 3-button
     *   navigation bar, and a compact bottom clearance in Landscape (`~54 dp`) so it stays neat
     *   at the bottom-center during landscape games.
     */
    fun compute(
        screenWidth: Int,
        screenHeight: Int,
        density: Float,
    ): DismissZoneMetrics {
        val d = density.coerceAtLeast(1f)
        val w = screenWidth.coerceAtLeast(1).toFloat()
        val h = screenHeight.coerceAtLeast(1).toFloat()
        val isLandscape = w > h

        val visualRadius = (if (isLandscape) 28f else 30f) * d
        val captureRadius = (if (isLandscape) 72f else 80f) * d
        val bottomMargin = (if (isLandscape) 54f else 88f) * d

        val centerX = w * 0.5f
        val centerY = (h - bottomMargin).coerceIn(visualRadius + 16f * d, h - visualRadius - 8f * d)

        return DismissZoneMetrics(
            centerX = centerX,
            centerY = centerY,
            visualRadiusPx = visualRadius,
            captureRadiusPx = captureRadius,
        )
    }
}
