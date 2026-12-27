package com.amrizaladhetiya.tlpack.capture

import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Battery-friendly single-frame `MediaProjection` capturer fully compliant with Android 14/15:
 * - Registers [MediaProjection.Callback] BEFORE `createVirtualDisplay()` (mandatory on API 34+).
 * - Reuses a single [VirtualDisplay] per projection session and calls `setSurface(null)` right
 *   after grabbing 1 frame so zero video frames are recorded while idle.
 * - Handles screen rotations cleanly via `virtualDisplay.resize(width, height, densityDpi)`.
 */
class ScreenCapturer(
    private val onProjectionRevoked: () -> Unit,
) {
    private val mainHandler = Handler(Looper.getMainLooper())
    private var captureThread: HandlerThread? = null
    private var captureHandler: Handler? = null

    private var mediaProjection: MediaProjection? = null
    private var virtualDisplay: VirtualDisplay? = null
    private var currentWidth: Int = 0
    private var currentHeight: Int = 0
    private var currentDpi: Int = 0

    private val projectionCallback = object : MediaProjection.Callback() {
        override fun onStop() {
            releaseProjectionOnly()
            onProjectionRevoked()
        }
    }

    val hasActiveProjection: Boolean
        get() = mediaProjection != null

    fun attachProjection(projection: MediaProjection) {
        releaseProjectionOnly()
        ensureCaptureThread()
        projection.registerCallback(projectionCallback, mainHandler)
        mediaProjection = projection
    }

    /**
     * Captures a single clean ARGB_8888 [Bitmap] of the current display and delivers it on the main
     * thread. Caller owns and must recycle the returned [Bitmap].
     */
    fun captureSingleFrame(
        width: Int,
        height: Int,
        densityDpi: Int,
        onStaticScreenNudge: (() -> Unit)? = null,
        onCaptured: (Bitmap?) -> Unit,
    ) {
        val projection = mediaProjection
        if (projection == null || width <= 0 || height <= 0) {
            mainHandler.post { onCaptured(null) }
            return
        }

        ensureCaptureThread()
        val workerHandler = captureHandler ?: run {
            mainHandler.post { onCaptured(null) }
            return
        }

        val delivered = AtomicBoolean(false)
        val reader = ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 2)

        fun finishCapture(bitmap: Bitmap?) {
            if (!delivered.compareAndSet(false, true)) {
                bitmap?.recycle()
                return
            }
            runCatching { reader.setOnImageAvailableListener(null, null) }
            runCatching { virtualDisplay?.setSurface(null) }
            runCatching { reader.close() }
            mainHandler.post { onCaptured(bitmap) }
        }

        val timeoutRunnable = Runnable { finishCapture(null) }
        val nudgeRunnable = Runnable {
            if (!delivered.get()) {
                mainHandler.post { onStaticScreenNudge?.invoke() }
            }
        }

        reader.setOnImageAvailableListener({ ir ->
            if (delivered.get()) return@setOnImageAvailableListener
            val image = runCatching { ir.acquireLatestImage() }.getOrNull() ?: return@setOnImageAvailableListener
            try {
                val plane = image.planes[0]
                val buffer = plane.buffer
                val pixelStride = plane.pixelStride
                val rowStride = plane.rowStride
                val rowPadding = rowStride - pixelStride * width
                val paddedWidth = width + (if (pixelStride > 0) rowPadding / pixelStride else 0)

                val paddedBitmap = Bitmap.createBitmap(paddedWidth, height, Bitmap.Config.ARGB_8888)
                paddedBitmap.copyPixelsFromBuffer(buffer)

                val finalBitmap = if (paddedWidth != width) {
                    val cropped = Bitmap.createBitmap(paddedBitmap, 0, 0, width, height)
                    paddedBitmap.recycle()
                    cropped
                } else {
                    paddedBitmap
                }

                workerHandler.removeCallbacks(nudgeRunnable)
                workerHandler.removeCallbacks(timeoutRunnable)
                finishCapture(finalBitmap)
            } catch (_: Throwable) {
                workerHandler.removeCallbacks(nudgeRunnable)
                workerHandler.removeCallbacks(timeoutRunnable)
                finishCapture(null)
            } finally {
                image.close()
            }
        }, workerHandler)

        try {
            val existingVd = virtualDisplay
            if (existingVd == null) {
                virtualDisplay = projection.createVirtualDisplay(
                    "TLPackCapture",
                    width,
                    height,
                    densityDpi,
                    DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                    reader.surface,
                    null,
                    workerHandler,
                )
                currentWidth = width
                currentHeight = height
                currentDpi = densityDpi
            } else {
                if (width != currentWidth || height != currentHeight || densityDpi != currentDpi) {
                    existingVd.resize(width, height, densityDpi)
                    currentWidth = width
                    currentHeight = height
                    currentDpi = densityDpi
                }
                existingVd.setSurface(reader.surface)
            }
            if (onStaticScreenNudge != null) {
                workerHandler.postDelayed(nudgeRunnable, STATIC_NUDGE_DELAY_MS)
            }
            workerHandler.postDelayed(timeoutRunnable, CAPTURE_TIMEOUT_MS)
        } catch (_: SecurityException) {
            workerHandler.removeCallbacks(nudgeRunnable)
            workerHandler.removeCallbacks(timeoutRunnable)
            finishCapture(null)
            releaseProjectionOnly()
            onProjectionRevoked()
        } catch (_: Throwable) {
            workerHandler.removeCallbacks(nudgeRunnable)
            workerHandler.removeCallbacks(timeoutRunnable)
            finishCapture(null)
        }
    }

    fun release() {
        releaseProjectionOnly()
        captureThread?.quitSafely()
        captureThread = null
        captureHandler = null
    }

    private fun releaseProjectionOnly() {
        runCatching { virtualDisplay?.setSurface(null) }
        runCatching { virtualDisplay?.release() }
        virtualDisplay = null
        currentWidth = 0
        currentHeight = 0
        currentDpi = 0

        val proj = mediaProjection
        mediaProjection = null
        if (proj != null) {
            runCatching { proj.unregisterCallback(projectionCallback) }
            runCatching { proj.stop() }
        }
    }

    private fun ensureCaptureThread() {
        if (captureThread == null) {
            val thread = HandlerThread("tlpack-capture").apply { start() }
            captureThread = thread
            captureHandler = Handler(thread.looper)
        }
    }

    companion object {
        private const val STATIC_NUDGE_DELAY_MS = 260L
        private const val CAPTURE_TIMEOUT_MS = 2_000L
    }
}
