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
import com.amrizaladhetiya.tlpack.core.BoundingBox
import com.amrizaladhetiya.tlpack.core.LayoutRect
import com.amrizaladhetiya.tlpack.core.OverlayLayoutEngine
import com.amrizaladhetiya.tlpack.core.TranslatedBlock
import kotlin.math.max
import kotlin.math.min

/**
 * Full-screen transparent overlay view rendering high-opacity (~93%) rounded dark translation
 * cards directly over original screen text coordinates.
 *
 * Font size, padding, and corner radius scale dynamically from each scanned block's OCR line
 * height (`avgLineH`), keeping dense zoomed-out PDFs/articles neat without overlapping adjacent
 * paragraphs while rendering large manga bubbles and game headings big and legible.
 */
@SuppressLint("ViewConstructor")
class TranslationOverlayView(
    context: Context,
    private val touchThrough: Boolean = false,
    private val onCardsLaidOut: ((screenCardRects: List<LayoutRect>, screenW: Int, screenH: Int) -> Unit)? = null,
    private val onDismissRequested: () -> Unit,
) : View(context) {

    private data class PreparedCard(
        val rect: LayoutRect,
        val layout: StaticLayout,
        val padX: Float,
        val padY: Float,
        val cornerRadius: Float,
    )

    private val density = resources.displayMetrics.density
    private val minGapPx = 2.5f * density
    private val maxShiftPx = 5.0f * density

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        // ~93.3% opacity dark slate (#EE0D1117) so underlying original text never bleeds through.
        color = Color.argb(238, 13, 17, 23)
    }

    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 0.9f * density
        color = Color.argb(90, 56, 189, 248)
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
            canvas.drawRoundRect(tempRectF, card.cornerRadius, card.cornerRadius, bgPaint)
            canvas.drawRoundRect(tempRectF, card.cornerRadius, card.cornerRadius, borderPaint)

            val textY = card.rect.y + ((card.rect.h - card.layout.height) * 0.5f)
                .coerceAtLeast(card.padY * 0.4f)
            canvas.save()
            // Clip cleanly to the rounded box inner area so glyphs never spill onto neighboring text.
            canvas.clipRect(
                card.rect.x + card.padX * 0.35f,
                card.rect.y + card.padY * 0.25f,
                card.rect.right - card.padX * 0.35f,
                card.rect.bottom - card.padY * 0.25f,
            )
            canvas.translate(card.rect.x + card.padX, textY)
            card.layout.draw(canvas)
            canvas.restore()
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (touchThrough) return false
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
        val metrics = resources.displayMetrics
        val displayW = max(canvasW + offsetX, metrics.widthPixels.toFloat())
        val displayH = max(canvasH + offsetY, metrics.heightPixels.toFloat())
        val scaleX = if (captureWidth > 0) displayW / captureWidth.toFloat() else 1f
        val scaleY = if (captureHeight > 0) displayH / captureHeight.toFloat() else 1f

        val nonEmpty = rawBlocks.filter { it.translatedText.trim().isNotEmpty() }
        if (nonEmpty.isEmpty()) {
            preparedCards = emptyList()
            return
        }

        // Project all original bounding boxes into canvas coordinates first so we know the safe
        // vertical clearance above neighboring headings/paragraphs below each block.
        val projectedBounds = nonEmpty.map { item ->
            val orig = item.original.bounds
            val left = (orig.x * scaleX - offsetX).coerceIn(0f, canvasW)
            val top = (orig.y * scaleY - offsetY).coerceIn(0f, canvasH)
            val right = ((orig.x + orig.width) * scaleX - offsetX).coerceIn(left, canvasW)
            val bottom = ((orig.y + orig.height) * scaleY - offsetY).coerceIn(top, canvasH)
            BoundingBox(left, top, (right - left).coerceAtLeast(1f), (bottom - top).coerceAtLeast(1f))
        }
        val safeMaxBottoms = OverlayLayoutEngine.computeSafeMaxBottoms(
            blocks = projectedBounds,
            canvasHeight = canvasH,
            minGapPx = minGapPx,
        )

        val cards = ArrayList<PreparedCard>(nonEmpty.size)
        val rects = ArrayList<LayoutRect>(nonEmpty.size)

        for (idx in nonEmpty.indices) {
            val item = nonEmpty[idx]
            val text = item.translatedText.trim()
            val proj = projectedBounds[idx]
            val safeMaxBottom = safeMaxBottoms[idx]

            val scaledLineHeights = item.original.lines.map { it.bounds.height * scaleY }
            val avgLineH = OverlayLayoutEngine.representativeLineHeight(scaledLineHeights, proj.height)
            val prop = OverlayLayoutEngine.computeProportionalMetrics(avgLineH, density)

            val padX = prop.padX
            val padY = prop.padY

            val minBoxW = max(proj.width, avgLineH * 1.4f).coerceAtMost(canvasW)
            val minBoxH = max(proj.height, avgLineH + padY * 2f).coerceAtMost(canvasH)

            var boxW = max(proj.width + padX * 2f, minBoxW).coerceAtMost(canvasW)
            var boxH = max(proj.height + padY * 2f, minBoxH).coerceAtMost(canvasH)
            var boxX = (proj.left - padX).coerceIn(0f, (canvasW - boxW).coerceAtLeast(0f))
            var boxY = (proj.top - padY).coerceIn(0f, (canvasH - boxH).coerceAtLeast(0f))

            // Guarantee 100% coverage of the original OCR bounding box.
            if (boxX > proj.left) {
                boxW = (boxW + (boxX - proj.left)).coerceAtMost(canvasW)
                boxX = proj.left
            }
            if (boxX + boxW < proj.right) {
                boxW = (proj.right - boxX).coerceAtMost(canvasW - boxX)
            }
            if (boxY > proj.top) {
                boxH = (boxH + (boxY - proj.top)).coerceAtMost(canvasH)
                boxY = proj.top
            }
            if (boxY + boxH < proj.bottom) {
                boxH = (proj.bottom - boxY).coerceAtMost(canvasH - boxY)
            }

            // Never let top/bottom padding alone encroach into the next block below.
            val maxAllowedBoxH = max(proj.height + padY, safeMaxBottom - boxY).coerceAtMost(canvasH - boxY)
            if (boxH > maxAllowedBoxH) {
                boxH = max(proj.height, maxAllowedBoxH)
            }

            val alignment = if (item.original.lines.size >= 2 && proj.width > proj.height * 1.8f) {
                Layout.Alignment.ALIGN_NORMAL
            } else {
                Layout.Alignment.ALIGN_CENTER
            }

            var innerW = (boxW - padX * 2f).coerceAtLeast(16f * density)
            var innerH = (boxH - padY * 2f).coerceAtLeast(avgLineH * 0.85f)

            // 1. Fit cleanly using proportional font size matching the scanned text.
            var fitted = fitStaticLayout(
                text = text,
                alignment = alignment,
                innerWidth = innerW,
                innerHeight = innerH,
                minFontPx = prop.minFontPx,
                maxFontPx = prop.maxFontPx,
            )

            // 2. If a narrow single-line heading/button overflows, gently widen horizontally first
            // rather than expanding vertically into the paragraph below.
            if (fitted.height > innerH + 1f && item.original.lines.size <= 1 && boxW < canvasW * 0.90f) {
                val expandedW = min(max(boxW * 1.32f, proj.width + 28f * density), canvasW * 0.90f)
                val centerX = boxX + boxW * 0.5f
                boxW = expandedW
                boxX = (centerX - boxW * 0.5f).coerceIn(0f, (canvasW - boxW).coerceAtLeast(0f))
                innerW = (boxW - padX * 2f).coerceAtLeast(16f * density)
                fitted = fitStaticLayout(
                    text = text,
                    alignment = alignment,
                    innerWidth = innerW,
                    innerHeight = innerH,
                    minFontPx = prop.minFontPx,
                    maxFontPx = prop.maxFontPx,
                )
            }

            // 3. If still slightly taller than boxH, allow controlled vertical growth ONLY within
            // the safe gap before the next block below, then shrink gently toward floorFont if needed.
            if (fitted.height > innerH + 1f) {
                val safeInnerH = (maxAllowedBoxH - padY * 2f).coerceAtLeast(innerH)
                if (fitted.height <= safeInnerH + 1f) {
                    boxH = (fitted.height + padY * 2f).coerceAtMost(maxAllowedBoxH)
                } else {
                    // Use the full safe height and allow shrinking down to absoluteFloorFontPx so
                    // dense paragraphs stay completely separate without overlapping!
                    boxH = max(boxH, maxAllowedBoxH)
                    innerH = (boxH - padY * 2f).coerceAtLeast(avgLineH * 0.85f)
                    fitted = fitStaticLayout(
                        text = text,
                        alignment = alignment,
                        innerWidth = innerW,
                        innerHeight = innerH,
                        minFontPx = prop.absoluteFloorFontPx,
                        maxFontPx = prop.minFontPx,
                    )
                }
            }

            val rect = LayoutRect(x = boxX, y = boxY, w = boxW, h = boxH, originalY = boxY)
            rects.add(rect)
            cards.add(
                PreparedCard(
                    rect = rect,
                    layout = fitted,
                    padX = padX,
                    padY = padY,
                    cornerRadius = prop.cornerRadius,
                ),
            )
        }

        // Strict vertical collision resolution with small cap (~5 dp) for final polish.
        OverlayLayoutEngine.resolveVerticalCollisions(
            rects = rects,
            canvasHeight = canvasH,
            minGapPx = minGapPx,
            maxShiftPx = maxShiftPx,
        )

        preparedCards = cards
        onCardsLaidOut?.let { callback ->
            val screenRects = cards.map { c ->
                LayoutRect(
                    x = c.rect.x + offsetX,
                    y = c.rect.y + offsetY,
                    w = c.rect.w,
                    h = c.rect.h,
                    originalY = c.rect.originalY + offsetY,
                )
            }
            callback(screenRects, displayW.toInt().coerceAtLeast(1), displayH.toInt().coerceAtLeast(1))
        }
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
        val safeMin = minFontPx.coerceAtLeast(3.2f * density)
        val safeMax = max(safeMin, maxFontPx)
        var lo = safeMin
        var hi = safeMax
        var bestLayout = buildLayout(text, alignment, widthInt, safeMin)

        repeat(8) {
            val mid = (lo + hi) * 0.5f
            val candidate = buildLayout(text, alignment, widthInt, mid)
            if (candidate.height <= innerHeight + 1.5f) {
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
            .setLineSpacing(0f, 1.04f)
            .build()
    }
}
