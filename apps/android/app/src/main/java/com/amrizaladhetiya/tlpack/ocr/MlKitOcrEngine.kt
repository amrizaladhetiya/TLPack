package com.amrizaladhetiya.tlpack.ocr

import android.graphics.Bitmap
import com.amrizaladhetiya.tlpack.core.BoundingBox
import com.amrizaladhetiya.tlpack.core.OcrLine
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.TextRecognizer
import com.google.mlkit.vision.text.latin.TextRecognizerOptions

/**
 * Offline on-device Latin OCR engine powered by bundled Google ML Kit Text Recognition v2.
 */
class MlKitOcrEngine {
    private val recognizer: TextRecognizer =
        TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)

    /**
     * Extracts screen-space [OcrLine] items from [bitmap] and unconditionally recycles [bitmap]
     * upon completion to keep Android RAM footprint minimal.
     */
    fun recognizeLines(
        bitmap: Bitmap,
        onSuccess: (List<OcrLine>) -> Unit,
        onError: (Exception) -> Unit,
    ) {
        val inputImage = InputImage.fromBitmap(bitmap, 0)
        recognizer.process(inputImage)
            .addOnSuccessListener { visionText ->
                val lines = mutableListOf<OcrLine>()
                for (block in visionText.textBlocks) {
                    for (line in block.lines) {
                        val rect = line.boundingBox ?: continue
                        val text = line.text.trim()
                        if (text.isEmpty() || rect.width() <= 0 || rect.height() <= 0) continue
                        lines.add(
                            OcrLine(
                                text = text,
                                bounds = BoundingBox(
                                    x = rect.left.toFloat(),
                                    y = rect.top.toFloat(),
                                    width = rect.width().toFloat(),
                                    height = rect.height().toFloat(),
                                ),
                            ),
                        )
                    }
                }
                onSuccess(lines)
            }
            .addOnFailureListener { exc ->
                onError(exc)
            }
            .addOnCompleteListener {
                if (!bitmap.isRecycled) {
                    bitmap.recycle()
                }
            }
    }

    fun close() {
        runCatching { recognizer.close() }
    }
}
