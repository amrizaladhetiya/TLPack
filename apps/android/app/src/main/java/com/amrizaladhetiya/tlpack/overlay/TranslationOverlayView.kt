package com.amrizaladhetiya.tlpack.overlay

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.os.Build
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.util.DisplayMetrics
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import com.amrizaladhetiya.tlpack.core.BoundingBox
import com.amrizaladhetiya.tlpack.core.LayoutRect
import com.amrizaladhetiya.tlpack.core.OverlayLayoutEngine
import com.amrizaladhetiya.tlpack.core.TranslatedBlock
import kotlin.math.max
import kotlin.math.min

/**
 * Full-screen transparent overlay view rendering solid dark rounded translation cards directly
 * over original screen text coordinates.
 *
 * - Uses true physical display bounds (`currentWindowMetrics.bounds` on API 30+, `getRealMetrics`
 *   on API 26–29) so 3-button navigation bars and status bars never introduce vertical drift.
 * - Scales font size, padding, and corner radius dynamically from each scanned block's OCR line
 *   height while clamping glitchy single-line OCR height spikes against the page median.
 * - Enforces both vertical headroom (`computeSafeMaxBottoms`) and horizontal neighbor bounds
 *   (`computeSafeHorizontalBounds`) so cards never overlap neighboring columns or paragraphs.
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
    private val maxShiftPx = 4.5f * density

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        // Use maximum opacity (~98-100%) so underlying English text stays cleanly masked even on
        // bright white PDF pages and when OEM compositors apply touch-through window dimming.
        color = if (touchThrough) {
            Color.argb(255, 13, 17, 23)
        } else {
            Color.argb(248, 13, 17, 23)
        }
    }

    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 0.85f * density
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
            canvas.drawRoundRect(tempRectF, card.cornerRadius, card.cornerRadius, bgPaint)
            canvas.drawRoundRect(tempRectF, card.cornerRadius, card.cornerRadius, borderPaint)

            val textY = card.rect.y + ((card.rect.h - card.layout.height) * 0.5f)
                .coerceAtLeast(card.padY * 0.35f)
            canvas.save()
            canvas.clipRect(
                card.rect.x + card.padX * 0.3f,
                card.rect.y + card.padY * 0.2f,
                card.rect.right - card.padX * 0.3f,
                card.rect.bottom - card.padY * 0.2f,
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

    private fun realDisplaySize(): Pair<Float, Float> {
        val wm = context.getSystemService(Context.WINDOW_SERVICE) as WindowManager
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val b = wm.currentWindowMetrics.bounds
            b.width().toFloat() to b.height().toFloat()
        } else {
            val dm = DisplayMetrics()
            @Suppress("DEPRECATION")
            wm.defaultDisplay.getRealMetrics(dm)
            dm.widthPixels.toFloat() to dm.heightPixels.toFloat()
        }
    }

    private fun prepareCards(
        canvasW: Float,
        canvasH: Float,
        offsetX: Float,
        offsetY: Float,
    ) {
        val (realW, realH) = realDisplaySize()
        val displayW = max(realW, canvasW + offsetX).coerceAtLeast(1f)
        val displayH = max(realH, canvasH + offsetY).coerceAtLeast(1f)
        val scaleX = if (captureWidth > 0) displayW / captureWidth.toFloat() else 1f
        val scaleY = if (captureHeight > 0) displayH / captureHeight.toFloat() else 1f

        val nonEmpty = rawBlocks.filter { it.translatedText.trim().isNotEmpty() }
        if (nonEmpty.isEmpty()) {
            preparedCards = emptyList()
            return
        }

        val projectedBounds = nonEmpty.map { item ->
            val orig = item.original.bounds
            val left = (orig.x * scaleX - offsetX).coerceIn(0f, canvasW)
            val top = (orig.y * scaleY - offsetY).coerceIn(0f, canvasH)
            val right = ((orig.x + orig.width) * scaleX - offsetX).coerceIn(left, canvasW)
            val bottom = ((orig.y + orig.height) * scaleY - offsetY).coerceIn(top, canvasH)
            BoundingBox(left, top, (right - left).coerceAtLeast(1f), (bottom - top).coerceAtLeast(1f))
        }

        val allScaledLineHeights = nonEmpty.flatMap { item ->
            item.original.lines.map { it.bounds.height * scaleY }
        }
        val pageMedianLineH = OverlayLayoutEngine.representativeLineHeight(allScaledLineHeights, 24f)

        val safeMaxBottoms = OverlayLayoutEngine.computeSafeMaxBottoms(
            blocks = projectedBounds,
            canvasHeight = canvasH,
            minGapPx = minGapPx,
        )
        val safeHorizBounds = OverlayLayoutEngine.computeSafeHorizontalBounds(
            blocks = projectedBounds,
            canvasWidth = canvasW,
            minGapPx = minGapPx,
        )

        val cards = ArrayList<PreparedCard>(nonEmpty.size)
        val rects = ArrayList<LayoutRect>(nonEmpty.size)

        for (idx in nonEmpty.indices) {
            val item = nonEmpty[idx]
            val text = item.translatedText.trim()
            val proj = projectedBounds[idx]
            val safeMaxBottom = safeMaxBottoms[idx]
            val safeHoriz = safeHorizBounds[idx]

            val scaledLineHeights = item.original.lines.map { it.bounds.height * scaleY }
            val rawAvgLineH = OverlayLayoutEngine.representativeLineHeight(scaledLineHeights, proj.height)
            val wordCount = item.original.text.trim().split(Regex("\\s+")).count { it.isNotEmpty() }
            val avgLineH = OverlayLayoutEngine.clampOutlierLineHeight(
                blockAvgLineH = rawAvgLineH,
                pageMedianLineH = pageMedianLineH,
                lineCount = item.original.lines.size,
                wordCount = wordCount,
            )
            val prop = OverlayLayoutEngine.computeProportionalMetrics(avgLineH, density)

            val padX = prop.padX
            val padY = prop.padY

            val maxAvailW = (safeHoriz.maxRight - safeHoriz.minLeft).coerceAtLeast(proj.width)
            val minBoxW = max(proj.width, avgLineH * 1.4f).coerceAtMost(maxAvailW)
            val minBoxH = max(proj.height, avgLineH + padY * 2f).coerceAtMost(canvasH)

            var boxW = max(proj.width + padX * 2f, minBoxW).coerceAtMost(maxAvailW)
            var boxH = max(proj.height + padY * 2f, minBoxH).coerceAtMost(canvasH)
            var boxX = (proj.left - padX).coerceIn(
                safeHoriz.minLeft,
                (safeHoriz.maxRight - boxW).coerceAtLeast(safeHoriz.minLeft),
            )
            var boxY = (proj.top - padY).coerceIn(0f, (canvasH - boxH).coerceAtLeast(0f))

            // Guarantee 100% coverage of the original OCR bounding box.
            if (boxX > proj.left) {
                boxW = (boxW + (boxX - proj.left)).coerceAtMost(canvasW - proj.left)
                boxX = proj.left
            }
            if (boxX + boxW < proj.right) {
                boxW = (proj.right - boxX).coerceAtMost(canvasW - boxX)
            }
            if (boxY > proj.top) {
                boxH = (boxH + (boxY - proj.top)).coerceAtMost(canvasH - proj.top)
                boxY = proj.top
            }
            if (boxY + boxH < proj.bottom) {
                boxH = (proj.bottom - boxY).coerceAtMost(canvasH - boxY)
            }

            // Strictly cap boxH so top/bottom padding NEVER encroaches into the next block below.
            val maxAllowedBoxH = max(proj.height, safeMaxBottom - boxY).coerceAtMost(canvasH - boxY)
            if (boxH > maxAllowedBoxH) {
                boxH = maxAllowedBoxH
            }

            val alignment = if (item.original.lines.size >= 2 || proj.width > canvasW * 0.55f) {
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

            // 2. If a narrow single-line heading/button overflows, gently widen horizontally ONLY
            // within its safe neighbor-free corridor (`safeHoriz`).
            if (fitted.height > innerH + 1f && item.original.lines.size <= 1 && boxW < maxAvailW) {
                val targetW = min(max(boxW * 1.28f, proj.width + 24f * density), min(maxAvailW, canvasW * 0.88f))
                if (targetW > boxW + 2f) {
                    val centerX = boxX + boxW * 0.5f
                    boxW = targetW
                    boxX = (centerX - boxW * 0.5f).coerceIn(
                        safeHoriz.minLeft,
                        (safeHoriz.maxRight - boxW).coerceAtLeast(safeHoriz.minLeft),
                    )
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
            }

            // 3. If still taller than boxH, grow vertically ONLY inside the safe gap before the
            // next block below, then shrink toward absoluteFloorFontPx so paragraphs stay crisp.
            if (fitted.height > innerH + 1f) {
                val safeInnerH = (maxAllowedBoxH - padY * 2f).coerceAtLeast(innerH)
                if (fitted.height <= safeInnerH + 1f) {
                    boxH = (fitted.height + padY * 2f).coerceAtMost(maxAllowedBoxH)
                } else {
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
