package com.amrizaladhetiya.tlpack.overlay

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.view.MotionEvent
import android.view.View
import com.amrizaladhetiya.tlpack.R
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Full-screen Region Select (Scan Area) overlay with a dark scrim, crisp cyan TLPack viewfinder
 * corner brackets, live box dimensions, and a bottom "Batal" pill.
 */
@SuppressLint("ViewConstructor")
class RegionSelectOverlayView(
    context: Context,
    private val onRegionSelected: (
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        overlayOffsetX: Int,
        overlayOffsetY: Int,
    ) -> Unit,
    private val onCancelled: () -> Unit,
) : View(context) {

    private val density = resources.displayMetrics.density
    private val minDragPx = 28f * density
    private val bracketLen = 18f * density
    private val hintText = context.getString(R.string.region_select_hint)
    private val cancelText = context.getString(R.string.region_select_cancel)

    private val scrimPaint = Paint().apply {
        style = Paint.Style.FILL
        color = Color.argb(148, 7, 10, 16)
    }

    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1.6f * density
        color = Color.rgb(14, 165, 233)
    }

    private val bracketPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 3.2f * density
        strokeCap = Paint.Cap.ROUND
        color = Color.rgb(56, 189, 248)
    }

    private val pillBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = Color.argb(232, 13, 17, 23)
    }

    private val pillBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1f * density
        color = Color.argb(130, 56, 189, 248)
    }

    private val cancelBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = Color.argb(235, 30, 41, 59)
    }

    private val cancelBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1f * density
        color = Color.argb(160, 239, 68, 68)
    }

    private val hintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(248, 250, 252)
        textSize = 13f * density
        textAlign = Paint.Align.CENTER
        isFakeBoldText = true
    }

    private val cancelTextPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(254, 202, 202)
        textSize = 13f * density
        textAlign = Paint.Align.CENTER
        isFakeBoldText = true
    }

    private var isDragging = false
    private var startX = 0f
    private var startY = 0f
    private var curX = 0f
    private var curY = 0f

    private val cancelBtnRect = RectF()
    private val hintPillRect = RectF()
    private val screenLoc = IntArray(2)

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val hasSelection = isDragging && (abs(curX - startX) > 4f || abs(curY - startY) > 4f)
        if (hasSelection) {
            val l = min(startX, curX).coerceIn(0f, w)
            val t = min(startY, curY).coerceIn(0f, h)
            val r = max(startX, curX).coerceIn(l, w)
            val b = max(startY, curY).coerceIn(t, h)

            // Draw 4 surrounding scrim rects so the selected region stays crystal clear.
            canvas.drawRect(0f, 0f, w, t, scrimPaint)
            canvas.drawRect(0f, b, w, h, scrimPaint)
            canvas.drawRect(0f, t, l, b, scrimPaint)
            canvas.drawRect(r, t, w, b, scrimPaint)

            // Selection frame + 4 TLPack viewfinder corner brackets.
            canvas.drawRect(l, t, r, b, borderPaint)
            val bl = min(bracketLen, min((r - l) * 0.35f, (b - t) * 0.35f))
            // Top-left
            canvas.drawLine(l, t, l + bl, t, bracketPaint)
            canvas.drawLine(l, t, l, t + bl, bracketPaint)
            // Top-right
            canvas.drawLine(r, t, r - bl, t, bracketPaint)
            canvas.drawLine(r, t, r, t + bl, bracketPaint)
            // Bottom-left
            canvas.drawLine(l, b, l + bl, b, bracketPaint)
            canvas.drawLine(l, b, l, b - bl, bracketPaint)
            // Bottom-right
            canvas.drawLine(r, b, r - bl, b, bracketPaint)
            canvas.drawLine(r, b, r, b - bl, bracketPaint)
        } else {
            canvas.drawRect(0f, 0f, w, h, scrimPaint)
        }

        // Top instruction banner.
        val pillPadX = 16f * density
        val pillH = 38f * density
        val hintW = (hintPaint.measureText(hintText) + pillPadX * 2f).coerceAtMost(w - 24f * density)
        val hintTop = 52f * density
        hintPillRect.set(
            (w - hintW) * 0.5f,
            hintTop,
            (w + hintW) * 0.5f,
            hintTop + pillH,
        )
        canvas.drawRoundRect(hintPillRect, pillH * 0.5f, pillH * 0.5f, pillBgPaint)
        canvas.drawRoundRect(hintPillRect, pillH * 0.5f, pillH * 0.5f, pillBorderPaint)
        val hintBaseline = hintPillRect.centerY() - (hintPaint.descent() + hintPaint.ascent()) * 0.5f
        canvas.drawText(hintText, hintPillRect.centerX(), hintBaseline, hintPaint)

        // Bottom "Batal" button.
        val cancelW = max(112f * density, cancelTextPaint.measureText(cancelText) + 36f * density)
        val cancelH = 42f * density
        val cancelBottom = h - 54f * density
        cancelBtnRect.set(
            (w - cancelW) * 0.5f,
            cancelBottom - cancelH,
            (w + cancelW) * 0.5f,
            cancelBottom,
        )
        canvas.drawRoundRect(cancelBtnRect, cancelH * 0.5f, cancelH * 0.5f, cancelBgPaint)
        canvas.drawRoundRect(cancelBtnRect, cancelH * 0.5f, cancelH * 0.5f, cancelBorderPaint)
        val cancelBaseline =
            cancelBtnRect.centerY() - (cancelTextPaint.descent() + cancelTextPaint.ascent()) * 0.5f
        canvas.drawText(cancelText, cancelBtnRect.centerX(), cancelBaseline, cancelTextPaint)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (cancelBtnRect.contains(event.x, event.y)) {
                    onCancelled()
                    return true
                }
                startX = event.x
                startY = event.y
                curX = event.x
                curY = event.y
                isDragging = true
                invalidate()
                return true
            }

            MotionEvent.ACTION_MOVE -> {
                if (isDragging) {
                    curX = event.x
                    curY = event.y
                    invalidate()
                }
                return true
            }

            MotionEvent.ACTION_UP -> {
                if (!isDragging) return true
                isDragging = false
                val dx = abs(event.x - startX)
                val dy = abs(event.y - startY)
                if (dx < minDragPx || dy < minDragPx) {
                    // Quick tap without dragging cancels Region Select effortlessly.
                    onCancelled()
                } else {
                    getLocationOnScreen(screenLoc)
                    onRegionSelected(
                        startX,
                        startY,
                        event.x,
                        event.y,
                        screenLoc[0],
                        screenLoc[1],
                    )
                }
                return true
            }

            MotionEvent.ACTION_CANCEL -> {
                isDragging = false
                onCancelled()
                return true
            }
        }
        return super.onTouchEvent(event)
    }
}
