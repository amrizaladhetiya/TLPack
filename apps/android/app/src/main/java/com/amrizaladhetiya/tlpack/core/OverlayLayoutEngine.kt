package com.amrizaladhetiya.tlpack.core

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
 * Resolves minor vertical overlaps between translated overlay boxes while enforcing a strict
 * maximum shift (`maxShiftPx`, typically ~7 dp) so a shifted box NEVER causes a domino cascade
 * covering unrelated lines below (ported from Windows `apps/win-overlay/src/renderer.rs`).
 */
object OverlayLayoutEngine {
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
                val horizOverlap = min(current.right, above.right) - maxOf(current.x, above.x)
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
