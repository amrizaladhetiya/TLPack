package com.amrizaladhetiya.tlpack.overlay

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.view.View
import android.view.animation.DecelerateInterpolator
import com.amrizaladhetiya.tlpack.R
import com.amrizaladhetiya.tlpack.core.DismissZoneGeometry
import com.amrizaladhetiya.tlpack.core.DismissZoneMetrics

/**
 * Full-screen touch-through (`FLAG_NOT_TOUCHABLE`) visual drop-target shown at the bottom-center
 * while dragging the Floating Bubble. Automatically adapts to both Portrait and Landscape layouts,
 * visualizes its generous capture halo, and glows/scales red when the bubble enters close range.
 */
@SuppressLint("ViewConstructor")
class DismissTargetOverlayView(context: Context) : View(context) {

    private val density = resources.displayMetrics.density
    private val labelText = context.getString(R.string.dismiss_zone_label)
    private val labelActiveText = context.getString(R.string.dismiss_zone_label_active)

    private val bottomGradientPaint = Paint().apply {
        style = Paint.Style.FILL
    }
    private val haloPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
    }
    private val haloBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1.4f * density
    }
    private val circleFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
    }
    private val circleBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.0f * density
    }
    private val crossPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.8f * density
        strokeCap = Paint.Cap.ROUND
        color = Color.WHITE
    }
    private val labelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = 11.5f * density
        textAlign = Paint.Align.CENTER
        isFakeBoldText = true
    }

    private var hoverProgress: Float = 0f
    private var hoverAnimator: ValueAnimator? = null
    private var isHovered: Boolean = false
    private var lastGradientHeight: Int = 0
    private val screenLoc = IntArray(2)

    fun showZone() {
        animate().cancel()
        setHoveredState(false, animateChange = false)
        if (visibility != VISIBLE) {
            alpha = 0f
            translationY = 28f * density
            visibility = VISIBLE
        }
        animate()
            .alpha(1f)
            .translationY(0f)
            .setDuration(150L)
            .setInterpolator(DecelerateInterpolator())
            .start()
    }

    fun hideZone() {
        animate().cancel()
        hoverAnimator?.cancel()
        isHovered = false
        hoverProgress = 0f
        if (visibility != VISIBLE) return
        animate()
            .alpha(0f)
            .translationY(24f * density)
            .setDuration(130L)
            .withEndAction {
                visibility = GONE
                alpha = 1f
                translationY = 0f
            }
            .start()
    }

    fun setHoveredState(hovered: Boolean, animateChange: Boolean = true) {
        if (isHovered == hovered && animateChange) return
        isHovered = hovered
        hoverAnimator?.cancel()
        val target = if (hovered) 1f else 0f
        if (!animateChange) {
            hoverProgress = target
            invalidate()
            return
        }
        hoverAnimator = ValueAnimator.ofFloat(hoverProgress, target).apply {
            duration = 130L
            interpolator = DecelerateInterpolator()
            addUpdateListener { anim ->
                hoverProgress = anim.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    /**
     * Returns the live [DismissZoneMetrics] in absolute screen coordinates so touch hit-testing
     * matches the drawn `X` target to the exact pixel in both Portrait and Landscape.
     */
    fun currentScreenMetrics(fallbackScreenW: Int, fallbackScreenH: Int): DismissZoneMetrics {
        val w = if (width > 0) width else fallbackScreenW
        val h = if (height > 0) height else fallbackScreenH
        val local = DismissZoneGeometry.compute(w, h, density)
        if (isAttachedToWindow && width > 0 && height > 0) {
            getLocationOnScreen(screenLoc)
            return local.copy(
                centerX = local.centerX + screenLoc[0],
                centerY = local.centerY + screenLoc[1],
            )
        }
        return local
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (width <= 0 || height <= 0) return

        val m = DismissZoneGeometry.compute(width, height, density)
        val p = hoverProgress.coerceIn(0f, 1f)

        // Subtle dark gradient along bottom edge so the X target stays legible over bright manga/games.
        val gradTop = (height - 190f * density).coerceAtLeast(0f)
        if (lastGradientHeight != height) {
            bottomGradientPaint.shader = LinearGradient(
                0f,
                gradTop,
                0f,
                height.toFloat(),
                Color.argb(0, 7, 10, 16),
                Color.argb(175, 7, 10, 16),
                Shader.TileMode.CLAMP,
            )
            lastGradientHeight = height
        }
        canvas.drawRect(0f, gradTop, width.toFloat(), height.toFloat(), bottomGradientPaint)

        // Outer capture reach halo so user clearly sees the magnetic drop zone.
        val haloRadius = m.captureRadiusPx * (0.86f + 0.08f * p)
        haloPaint.color = Color.argb((34 + (48 * p)).toInt(), 239, 68, 68)
        haloBorderPaint.color = Color.argb((72 + (115 * p)).toInt(), 248, 113, 113)
        canvas.drawCircle(m.centerX, m.centerY, haloRadius, haloPaint)
        canvas.drawCircle(m.centerX, m.centerY, haloRadius, haloBorderPaint)

        // Inner circular X target (dark slate -> vibrant red & scales up smoothly on hover).
        val circleRadius = m.visualRadiusPx * (1f + 0.18f * p)
        circleFillPaint.color = blendColor(
            Color.argb(232, 22, 27, 34),
            Color.argb(248, 220, 38, 38),
            p,
        )
        circleBorderPaint.color = blendColor(
            Color.argb(190, 248, 113, 113),
            Color.rgb(254, 202, 202),
            p,
        )
        canvas.drawCircle(m.centerX, m.centerY, circleRadius, circleFillPaint)
        canvas.drawCircle(m.centerX, m.centerY, circleRadius, circleBorderPaint)

        // Crisp X icon inside the circle.
        val arm = circleRadius * 0.34f
        canvas.drawLine(m.centerX - arm, m.centerY - arm, m.centerX + arm, m.centerY + arm, crossPaint)
        canvas.drawLine(m.centerX + arm, m.centerY - arm, m.centerX - arm, m.centerY + arm, crossPaint)

        // Compact helper text above the halo.
        labelPaint.color = if (p > 0.5f) Color.rgb(254, 202, 202) else Color.rgb(226, 232, 240)
        val textY = (m.centerY - haloRadius - 10f * density).coerceAtLeast(24f * density)
        canvas.drawText(if (p > 0.5f) labelActiveText else labelText, m.centerX, textY, labelPaint)
    }

    private fun blendColor(from: Int, to: Int, ratio: Float): Int {
        val inv = 1f - ratio
        val a = (Color.alpha(from) * inv + Color.alpha(to) * ratio).toInt().coerceIn(0, 255)
        val r = (Color.red(from) * inv + Color.red(to) * ratio).toInt().coerceIn(0, 255)
        val g = (Color.green(from) * inv + Color.green(to) * ratio).toInt().coerceIn(0, 255)
        val b = (Color.blue(from) * inv + Color.blue(to) * ratio).toInt().coerceIn(0, 255)
        return Color.argb(a, r, g, b)
    }
}
