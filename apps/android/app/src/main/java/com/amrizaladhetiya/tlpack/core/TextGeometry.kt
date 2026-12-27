package com.amrizaladhetiya.tlpack.core

import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Platform-agnostic screen pixel bounding box matching `crates/core/src/geometry.rs`.
 */
data class BoundingBox(
    val x: Float,
    val y: Float,
    val width: Float,
    val height: Float,
) {
    val left: Float get() = x
    val top: Float get() = y
    val right: Float get() = x + width
    val bottom: Float get() = y + height
    val centerX: Float get() = x + width * 0.5f
    val centerY: Float get() = y + height * 0.5f
    val isValid: Boolean get() = width > 0f && height > 0f

    fun union(other: BoundingBox): BoundingBox {
        val l = min(left, other.left)
        val t = min(top, other.top)
        val r = max(right, other.right)
        val b = max(bottom, other.bottom)
        return BoundingBox(l, t, r - l, b - t)
    }

    fun horizontalOverlap(other: BoundingBox): Float =
        (min(right, other.right) - max(left, other.left)).coerceAtLeast(0f)
}

/**
 * Single recognized OCR line with screen-space coordinates.
 */
data class OcrLine(
    val text: String,
    val bounds: BoundingBox,
)

/**
 * Merged paragraph or speech-bubble block ready for filtering and translation.
 */
data class TextBlock(
    val text: String,
    val bounds: BoundingBox,
    val lines: List<OcrLine>,
)

/**
 * Pair of original OCR block and its final Indonesian translation ready for overlay rendering.
 */
data class TranslatedBlock(
    val original: TextBlock,
    val translatedText: String,
)

/**
 * Merges raw ML Kit OCR lines into cohesive English sentences, paragraphs, and manga speech
 * bubbles (rejoining line-wrap hyphens cleanly without merging distant side-by-side bubbles).
 */
object TextBlockMerger {
    fun mergeLinesIntoBlocks(lines: List<OcrLine>): List<TextBlock> {
        val valid = lines
            .map { OcrLine(normalizeCacheText(it.text), it.bounds) }
            .filter { it.text.isNotEmpty() && it.bounds.isValid }
        if (valid.isEmpty()) return emptyList()

        val sorted = valid.sortedWith(compareBy<OcrLine> { it.bounds.top }.thenBy { it.bounds.left })

        class MutableCluster(first: OcrLine) {
            val items = mutableListOf(first)
            var bounds: BoundingBox = first.bounds
            var lastLine: OcrLine = first
            var sumHeight: Float = first.bounds.height

            val avgHeight: Float get() = sumHeight / items.size

            fun add(line: OcrLine) {
                items.add(line)
                bounds = bounds.union(line.bounds)
                lastLine = line
                sumHeight += line.bounds.height
            }
        }

        val clusters = mutableListOf<MutableCluster>()

        for (line in sorted) {
            var bestCluster: MutableCluster? = null
            var bestScore = Float.MAX_VALUE

            for (cluster in clusters) {
                if (canAppendToCluster(cluster.lastLine, cluster.bounds, cluster.avgHeight, line)) {
                    val vGap = (line.bounds.top - cluster.lastLine.bounds.bottom).coerceAtLeast(0f)
                    val dx = abs(line.bounds.centerX - cluster.lastLine.bounds.centerX)
                    val score = vGap * 2.5f + dx * 0.25f
                    if (score < bestScore) {
                        bestScore = score
                        bestCluster = cluster
                    }
                }
            }

            if (bestCluster != null) {
                bestCluster.add(line)
            } else {
                clusters.add(MutableCluster(line))
            }
        }

        return clusters
            .map { cluster ->
                val ordered = cluster.items.sortedWith(
                    compareBy<OcrLine> { it.bounds.top }.thenBy { it.bounds.left },
                )
                TextBlock(
                    text = joinEnglishLines(ordered.map { it.text }),
                    bounds = cluster.bounds,
                    lines = ordered,
                )
            }
            .sortedWith(compareBy<TextBlock> { it.bounds.top }.thenBy { it.bounds.left })
    }

    private fun canAppendToCluster(
        prevLine: OcrLine,
        clusterBounds: BoundingBox,
        avgHeight: Float,
        nextLine: OcrLine,
    ): Boolean {
        val h1 = avgHeight.coerceAtLeast(1f)
        val h2 = nextLine.bounds.height.coerceAtLeast(1f)
        val heightRatio = max(h1, h2) / min(h1, h2)
        if (heightRatio > 1.85f) return false

        val refHeight = max(prevLine.bounds.height, h2)
        val verticalGap = nextLine.bounds.top - prevLine.bounds.bottom
        // Reject lines on the exact same horizontal row (side-by-side columns/bubbles)
        // or lines separated by a wide paragraph break.
        if (verticalGap < -refHeight * 0.45f || verticalGap > refHeight * 0.90f) {
            return false
        }

        val overlap = prevLine.bounds.horizontalOverlap(nextLine.bounds)
        val clusterOverlap = clusterBounds.horizontalOverlap(nextLine.bounds)
        val minWidth = min(prevLine.bounds.width, nextLine.bounds.width).coerceAtLeast(1f)
        val overlapRatio = max(overlap, clusterOverlap) / minWidth

        val leftAligned = abs(nextLine.bounds.left - clusterBounds.left) <= refHeight * 1.4f
        val centerAligned = abs(nextLine.bounds.centerX - clusterBounds.centerX) <= refHeight * 2.2f

        // Do not merge disjoint side-by-side speech bubbles with horizontal separation.
        val horizontalGap = max(
            nextLine.bounds.left - clusterBounds.right,
            clusterBounds.left - nextLine.bounds.right,
        )
        if (horizontalGap > refHeight * 0.6f) return false

        return overlapRatio >= 0.25f || leftAligned || centerAligned
    }

    /**
     * Joins consecutive English OCR lines cleanly, stitching words broken by a trailing `-`
     * (e.g. `"replen-"` + `"ish your life"` -> `"replenish your life"`).
     */
    fun joinEnglishLines(lines: List<String>): String {
        if (lines.isEmpty()) return ""
        val sb = StringBuilder()

        for (raw in lines) {
            val part = raw.trim()
            if (part.isEmpty()) continue
            if (sb.isEmpty()) {
                sb.append(part)
                continue
            }

            val lastChar = sb[sb.length - 1]
            val prevBeforeDash = if (sb.length >= 2) sb[sb.length - 2] else ' '
            val firstNext = part[0]

            if (lastChar == '-' && prevBeforeDash.isLetter() && firstNext.isLowerCase()) {
                // Rejoin broken word across line break: "replen-" + "ish" -> "replenish".
                sb.setLength(sb.length - 1)
                sb.append(part)
            } else {
                sb.append(' ')
                sb.append(part)
            }
        }

        return cleanupPunctuationSpacing(sb.toString())
    }
}
