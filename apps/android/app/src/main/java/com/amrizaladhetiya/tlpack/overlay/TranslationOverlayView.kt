package com.amrizaladhetiya.tlpack.overlay

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.view.MotionEvent
import android.view.View
import com.amrizaladhetiya.tlpack.core.LayoutRect
import com.amrizaladhetiya.tlpack.core.OverlayLayoutEngine
import com.amrizaladhetiya.tlpack.core.TranslatedBlock
import kotlin.math.max
import kotlin.math.min

/**
 * Full-screen transparent overlay view rendering high-opacity (~93%) rounded dark translation
 * cards directly over original screen text coordinates.
 *
 * Compensates for OEM status-bar / display-cutout window offsets using `getLocationOnScreen`,
 * auto-fits crisp white typography via [StaticLayout], resolves minor vertical collisions with a
 * strict max shift cap (~7 dp), and dismisses immediately when the user taps outside the cards.
 */
@SuppressLint("ViewConstructor")
class TranslationOverlayView(
    context: Context,
    private val onDismissRequested: () -> Unit,
) : View(context) {

    private data class PreparedCard(
        val rect: LayoutRect,
        val layout: StaticLayout,
        val padX: Float,
        val padY: Float,
    )

    private val density = resources.displayMetrics.density
    private val cornerRadius = 8f * density
    private val padX = 8f * density
    private val padY = 5f * density
    private val minGapPx = 4f * density
    private val maxShiftPx = 7f * density

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        // ~93.3% opacity dark slate (#EE0D1117) so underlying original text never bleeds through.
        color = Color.argb(238, 13, 17, 23)
    }

    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1f * density
        color = Color.argb(95, 56, 189, 248)
    }

    private val baseTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(248, 250, 252)
        isSubpixelText = true
    }

    private var rawBlocks: List<TranslatedBlock> = emptyList()
    private var captureWidth: Int = 0
    private var captureHeight: Int = 0
    private var preparedCards: List<PreparedCard> = emptyList()
    private var lastLayoutWidth: Int = 0
    private var lastLayoutHeight: Int = 0
    private var lastOffsetX: Int = Int.MIN_VALUE
    private var lastOffsetY: Int = Int.MIN_VALUE

    private val tempRectF = RectF()
    private val screenLoc = IntArray(2)

    fun setTranslations(
        blocks: List<TranslatedBlock>,
        capturedBitmapWidth: Int,
        capturedBitmapHeight: Int,
    ) {
        rawBlocks = blocks
        captureWidth = capturedBitmapWidth.coerceAtLeast(1)
        captureHeight = capturedBitmapHeight.coerceAtLeast(1)
        preparedCards = emptyList()
        lastLayoutWidth = 0
        lastLayoutHeight = 0
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (rawBlocks.isEmpty() || width <= 0 || height <= 0) return

        getLocationOnScreen(screenLoc)
        val offsetX = screenLoc[0]
        val offsetY = screenLoc[1]

        if (preparedCards.isEmpty() ||
            lastLayoutWidth != width ||
            lastLayoutHeight != height ||
            lastOffsetX != offsetX ||
            lastOffsetY != offsetY
        ) {
            prepareCards(width.toFloat(), height.toFloat(), offsetX.toFloat(), offsetY.toFloat())
            lastLayoutWidth = width
            lastLayoutHeight = height
            lastOffsetX = offsetX
            lastOffsetY = offsetY
        }

        for (card in preparedCards) {
            tempRectF.set(card.rect.x, card.rect.y, card.rect.right, card.rect.bottom)
            canvas.drawRoundRect(tempRectF, cornerRadius, cornerRadius, bgPaint)
            canvas.drawRoundRect(tempRectF, cornerRadius, cornerRadius, borderPaint)

            val textY = card.rect.y + ((card.rect.h - card.layout.height) * 0.5f).coerceAtLeast(card.padY * 0.5f)
            canvas.save()
            canvas.translate(card.rect.x + card.padX, textY)
            card.layout.draw(canvas)
            canvas.restore()
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            val tx = event.x
            val ty = event.y
            val tappedInsideCard = preparedCards.any { card ->
                tx >= card.rect.x && tx <= card.rect.right &&
                    ty >= card.rect.y && ty <= card.rect.bottom
            }
            if (!tappedInsideCard) {
                onDismissRequested()
            }
            return true
        }
        return super.onTouchEvent(event)
    }

    private fun prepareCards(
        canvasW: Float,
        canvasH: Float,
        offsetX: Float,
        offsetY: Float,
    ) {
        // Compute full-display scaling if capture dimensions differ slightly from display size.
        val metrics = resources.displayMetrics
        val displayW = max(canvasW + offsetX, metrics.widthPixels.toFloat())
        val displayH = max(canvasH + offsetY, metrics.heightPixels.toFloat())
        val scaleX = if (captureWidth > 0) displayW / captureWidth.toFloat() else 1f
        val scaleY = if (captureHeight > 0) displayH / captureHeight.toFloat() else 1f

        val cards = ArrayList<PreparedCard>(rawBlocks.size)
        val rects = ArrayList<LayoutRect>(rawBlocks.size)

        for (item in rawBlocks) {
            val text = item.translatedText.trim()
            if (text.isEmpty()) continue

            val orig = item.original.bounds
            val bx = orig.x * scaleX - offsetX
            val by = orig.y * scaleY - offsetY
            val bw = orig.width * scaleX
            val bh = orig.height * scaleY

            val origLeft = bx.coerceIn(0f, canvasW)
            val origTop = by.coerceIn(0f, canvasH)
            val origRight = (bx + bw).coerceIn(0f, canvasW)
            val origBottom = (by + bh).coerceIn(0f, canvasH)
            val origW = (origRight - origLeft).coerceAtLeast(0f)
            val origH = (origBottom - origTop).coerceAtLeast(0f)

            val minBoxW = max(48f * density, origW).coerceAtMost(canvasW)
            val minBoxH = max(24f * density, origH).coerceAtMost(canvasH)

            var boxW = max(bw + padX * 2f, minBoxW).coerceAtMost(canvasW)
            var boxH = max(bh + padY * 2f, minBoxH).coerceAtMost(canvasH)
            var boxX = (bx - padX).coerceIn(0f, (canvasW - boxW).coerceAtLeast(0f))
            var boxY = (by - padY).coerceIn(0f, (canvasH - boxH).coerceAtLeast(0f))

            // Guarantee 100% coverage over the original OCR bounding box.
            if (boxX > origLeft) {
                boxW = (boxW + (boxX - origLeft)).coerceAtMost(canvasW)
                boxX = origLeft
            }
            if (boxX + boxW < origRight) {
                boxW = (origRight - boxX).coerceAtMost(canvasW - boxX)
            }
            if (boxY > origTop) {
                boxH = (boxH + (boxY - origTop)).coerceAtMost(canvasH)
                boxY = origTop
            }
            if (boxY + boxH < origBottom) {
                boxH = (origBottom - boxY).coerceAtMost(canvasH - boxY)
            }

            val avgLineH = if (item.original.lines.isEmpty()) {
                bh
            } else {
                item.original.lines.sumOf { (it.bounds.height * scaleY).toDouble() }.toFloat() /
                    item.original.lines.size
            }

            val minFontPx = 10.5f * density
            val maxFontPx = (avgLineH * 0.85f).coerceIn(minFontPx, 28f * density)
            val alignment = if (item.original.lines.size >= 2 && bw > bh * 2.0f) {
                Layout.Alignment.ALIGN_NORMAL
            } else {
                Layout.Alignment.ALIGN_CENTER
            }

            var innerW = (boxW - padX * 2f).coerceAtLeast(24f * density)
            var innerH = (boxH - padY * 2f).coerceAtLeast(16f * density)
            var fitted = fitStaticLayout(text, alignment, innerW, innerH, minFontPx, maxFontPx)

            // Gently widen narrow single-line labels if needed so Indonesian text stays legible.
            if (fitted.height > innerH && boxW < canvasW * 0.92f) {
                val expandedW = min(max(boxW * 1.35f, 160f * density), canvasW * 0.92f)
                val centerX = boxX + boxW * 0.5f
                boxW = expandedW
                boxX = (centerX - boxW * 0.5f).coerceIn(0f, (canvasW - boxW).coerceAtLeast(0f))
                innerW = (boxW - padX * 2f).coerceAtLeast(24f * density)
                fitted = fitStaticLayout(text, alignment, innerW, innerH, minFontPx, maxFontPx)
            }

            // Grow vertically only as needed to keep all wrapped text readable inside the card.
            if (fitted.height > innerH) {
                val neededH = (fitted.height + padY * 2f).coerceAtMost(canvasH)
                boxH = max(boxH, neededH)
                boxY = boxY.coerceIn(0f, (canvasH - boxH).coerceAtLeast(0f))
            }

            val rect = LayoutRect(x = boxX, y = boxY, w = boxW, h = boxH, originalY = boxY)
            rects.add(rect)
            cards.add(PreparedCard(rect = rect, layout = fitted, padX = padX, padY = padY))
        }

        // Strict vertical collision resolution (capped at ~7 dp so boxes never domino-cascade).
        OverlayLayoutEngine.resolveVerticalCollisions(
            rects = rects,
            canvasHeight = canvasH,
            minGapPx = minGapPx,
            maxShiftPx = maxShiftPx,
        )

        preparedCards = cards
    }

    private fun fitStaticLayout(
        text: String,
        alignment: Layout.Alignment,
        innerWidth: Float,
        innerHeight: Float,
        minFontPx: Float,
        maxFontPx: Float,
    ): StaticLayout {
        val widthInt = innerWidth.toInt().coerceAtLeast(16)
        var lo = minFontPx
        var hi = max(minFontPx, maxFontPx)
        var bestLayout = buildLayout(text, alignment, widthInt, minFontPx)

        // Binary search the largest font size that fits cleanly inside innerHeight.
        repeat(7) {
            val mid = (lo + hi) * 0.5f
            val candidate = buildLayout(text, alignment, widthInt, mid)
            if (candidate.height <= innerHeight + 2f) {
                bestLayout = candidate
                lo = mid
            } else {
                hi = mid
            }
        }
        return bestLayout
    }

    private fun buildLayout(
        text: String,
        alignment: Layout.Alignment,
        widthPx: Int,
        fontSizePx: Float,
    ): StaticLayout {
        val paint = TextPaint(baseTextPaint).apply {
            textSize = fontSizePx
        }
        return StaticLayout.Builder
            .obtain(text, 0, text.length, paint, widthPx)
            .setAlignment(alignment)
            .setIncludePad(false)
            .setLineSpacing(1.5f * density, 1.05f)
            .build()
    }
}
