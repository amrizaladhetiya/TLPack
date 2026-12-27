package com.amrizaladhetiya.tlpack.capture

import android.accessibilityservice.AccessibilityService
import android.content.Intent
import android.graphics.Bitmap
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Display
import android.view.accessibility.AccessibilityEvent
import androidx.annotation.RequiresApi
import com.amrizaladhetiya.tlpack.service.OverlayServiceState
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * Optional, privacy-respecting Accessibility Service for Android 11+ (API 30+) that enables
 * pop-up-free single-frame screenshots via [AccessibilityService.takeScreenshot].
 *
 * - `canRetrieveWindowContent="false"` — never inspects passwords, text inputs, or app view trees.
 * - Zero background polling or CPU overhead when idle (`onAccessibilityEvent` is a no-op).
 * - Automatically converts the returned [android.hardware.HardwareBuffer] into a software
 *   `ARGB_8888` [Bitmap] compatible with ML Kit OCR and grayscale Auto Manga diffing, then closes
 *   the hardware buffer immediately.
 */
class TlpackCaptureAccessibilityService : AccessibilityService() {

    private val mainHandler = Handler(Looper.getMainLooper())
    private val captureExecutor: ExecutorService = Executors.newSingleThreadExecutor()

    @Volatile
    private var lastCaptureAttemptMs: Long = 0L

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        OverlayServiceState.setAccessibilityConnected(true)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // Intentionally empty: we never read window content or keystrokes (0% idle CPU).
    }

    override fun onInterrupt() {
        // Nothing to interrupt.
    }

    override fun onUnbind(intent: Intent?): Boolean {
        if (instance === this) {
            instance = null
        }
        OverlayServiceState.setAccessibilityConnected(false)
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        if (instance === this) {
            instance = null
        }
        OverlayServiceState.setAccessibilityConnected(false)
        mainHandler.removeCallbacksAndMessages(null)
        captureExecutor.shutdownNow()
        super.onDestroy()
    }

    /**
     * Captures a single software `ARGB_8888` [Bitmap] without any MediaProjection consent pop-up.
     * Respects Android 11+'s 1000 ms screenshot rate limit cleanly.
     */
    fun captureSingleFrame(onCaptured: (Bitmap?) -> Unit) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            mainHandler.post { onCaptured(null) }
            return
        }

        val now = SystemClock.elapsedRealtime()
        val elapsed = now - lastCaptureAttemptMs
        if (elapsed in 0 until MIN_INTERVAL_MS) {
            val waitMs = MIN_INTERVAL_MS - elapsed
            mainHandler.postDelayed({
                if (instance === this) {
                    performTakeScreenshotApi30(onCaptured)
                } else {
                    onCaptured(null)
                }
            }, waitMs)
        } else {
            performTakeScreenshotApi30(onCaptured)
        }
    }

    @RequiresApi(Build.VERSION_CODES.R)
    private fun performTakeScreenshotApi30(onCaptured: (Bitmap?) -> Unit) {
        lastCaptureAttemptMs = SystemClock.elapsedRealtime()
        try {
            takeScreenshot(
                Display.DEFAULT_DISPLAY,
                captureExecutor,
                object : TakeScreenshotCallback {
                    override fun onSuccess(screenshot: ScreenshotResult) {
                        var softwareBitmap: Bitmap? = null
                        val hwBuffer = screenshot.hardwareBuffer
                        try {
                            val hwBitmap = Bitmap.wrapHardwareBuffer(hwBuffer, screenshot.colorSpace)
                            if (hwBitmap != null) {
                                try {
                                    softwareBitmap = hwBitmap.copy(Bitmap.Config.ARGB_8888, false)
                                } finally {
                                    hwBitmap.recycle()
                                }
                            }
                        } catch (_: Throwable) {
                            softwareBitmap = null
                        } finally {
                            runCatching { hwBuffer.close() }
                        }
                        mainHandler.post { onCaptured(softwareBitmap) }
                    }

                    override fun onFailure(errorCode: Int) {
                        mainHandler.post { onCaptured(null) }
                    }
                },
            )
        } catch (_: Throwable) {
            mainHandler.post { onCaptured(null) }
        }
    }

    companion object {
        private const val MIN_INTERVAL_MS = 1_060L

        @Volatile
        private var instance: TlpackCaptureAccessibilityService? = null

        fun isSupported(): Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R

        fun isConnected(): Boolean = isSupported() && instance != null

        fun captureIfConnected(onCaptured: (Bitmap?) -> Unit): Boolean {
            val svc = instance ?: return false
            if (!isSupported()) return false
            svc.captureSingleFrame(onCaptured)
            return true
        }
    }
}
