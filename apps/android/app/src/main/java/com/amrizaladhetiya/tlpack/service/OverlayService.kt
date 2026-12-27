package com.amrizaladhetiya.tlpack.service

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.view.animation.DecelerateInterpolator
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import com.amrizaladhetiya.tlpack.MainActivity
import com.amrizaladhetiya.tlpack.R
import com.amrizaladhetiya.tlpack.capture.ProjectionConsentActivity
import com.amrizaladhetiya.tlpack.capture.ScreenCapturer
import com.amrizaladhetiya.tlpack.core.AutoMangaConfig
import com.amrizaladhetiya.tlpack.core.AutoMangaWatch
import com.amrizaladhetiya.tlpack.core.CropRect
import com.amrizaladhetiya.tlpack.core.GrayscaleThumbnail
import com.amrizaladhetiya.tlpack.core.LayoutRect
import com.amrizaladhetiya.tlpack.core.MangaAction
import com.amrizaladhetiya.tlpack.core.RegionGeometry
import com.amrizaladhetiya.tlpack.core.TextBlockMerger
import com.amrizaladhetiya.tlpack.core.TranslatedBlock
import com.amrizaladhetiya.tlpack.core.argbPixelsToGrayscale
import com.amrizaladhetiya.tlpack.core.mapRectsToThumbRegions
import com.amrizaladhetiya.tlpack.core.shouldTranslateText
import com.amrizaladhetiya.tlpack.data.TlpackPrefs
import com.amrizaladhetiya.tlpack.model.computeSnapEdgeX
import com.amrizaladhetiya.tlpack.ocr.MlKitOcrEngine
import com.amrizaladhetiya.tlpack.overlay.DismissTargetOverlayView
import com.amrizaladhetiya.tlpack.overlay.RegionSelectOverlayView
import com.amrizaladhetiya.tlpack.overlay.TranslationOverlayView
import com.amrizaladhetiya.tlpack.translate.TranslationEngine
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Lightweight Foreground Service hosting:
 * - Edge-snapping TLPack Floating Bubble (1-tap full scan, long-press quick menu, drag to move)
 * - Dual-backend screen capture: pop-up-free Android 11+ Accessibility Screenshot when enabled,
 *   with seamless fallback to Android 14/15-compliant single-frame `MediaProjection`
 * - Offline Google ML Kit OCR + Kotlin core NLP/Slang/Game naturalizer + 3 free engines
 * - Full-screen Manual Overlay, Region Select (Scan Area), and touch-through Auto Manga Mode
 */
class OverlayService : Service() {
    private enum class BubbleMode {
        READY,
        SCANNING,
        OVERLAY_SHOWN,
    }

    private lateinit var windowManager: WindowManager
    private lateinit var prefs: TlpackPrefs
    private lateinit var screenCapturer: ScreenCapturer
    private lateinit var ocrEngine: MlKitOcrEngine
    private lateinit var translateExecutor: ExecutorService

    private var bubbleView: View? = null
    private var bubbleContainer: View? = null
    private var bubbleLogo: ImageView? = null
    private var bubbleClose: ImageView? = null
    private var bubbleProgress: ProgressBar? = null
    private var bubbleParams: WindowManager.LayoutParams? = null

    private var translationOverlay: TranslationOverlayView? = null
    private var regionSelectOverlay: RegionSelectOverlayView? = null
    private var dismissTargetOverlay: DismissTargetOverlayView? = null
    private var quickMenuBackdrop: View? = null
    private var nudgePixelView: View? = null
    private var nudgeFlip: Boolean = false

    private var bubbleMode: BubbleMode = BubbleMode.READY
    private var isAutoMangaEnabled: Boolean = false
    private var isScanInFlight: Boolean = false
    private var isAutoCaptureInFlight: Boolean = false
    private val autoMangaWatch = AutoMangaWatch(AutoMangaConfig())
    private var lastAutoThumbW: Int = AUTO_THUMB_WIDTH
    private var lastAutoThumbH: Int = AUTO_THUMB_WIDTH * 2

    private var snapAnimator: ValueAnimator? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    private val idleFadeRunnable = Runnable {
        if (bubbleMode != BubbleMode.READY) return@Runnable
        bubbleView?.let { view ->
            if (view.isAttachedToWindow) {
                view.animate()
                    .alpha(IDLE_ALPHA)
                    .setDuration(IDLE_FADE_DURATION_MS)
                    .start()
            }
        }
    }
    private val autoMangaPollRunnable = Runnable { runAutoMangaTick() }

    private var edgeMarginPx: Int = 0
    private var bubbleSizePx: Int = 0
    private var isDestroyed: Boolean = false

    override fun onCreate() {
        super.onCreate()
        windowManager = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        prefs = TlpackPrefs(this)
        ocrEngine = MlKitOcrEngine()
        translateExecutor = Executors.newSingleThreadExecutor()
        screenCapturer = ScreenCapturer(
            onProjectionRevoked = {
                mainHandler.post {
                    OverlayServiceState.setHasCaptureConsent(false)
                    if (isAutoMangaEnabled) {
                        disableAutoMangaInternal(showToast = false)
                    }
                    dismissTranslationOverlay()
                    if (!isDestroyed && OverlayServiceState.isRunning) {
                        startOrUpdateForeground(includeMediaProjection = false)
                    }
                }
            },
        )

        val density = resources.displayMetrics.density
        edgeMarginPx = (8 * density).toInt()
        bubbleSizePx = (56 * density).toInt()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopSelf()
                return START_NOT_STICKY
            }

            ACTION_PROJECTION_DENIED -> {
                isScanInFlight = false
                if (bubbleMode == BubbleMode.SCANNING) {
                    setBubbleMode(BubbleMode.READY)
                }
                return START_STICKY
            }

            ACTION_PROJECTION_GRANTED -> {
                handleProjectionGranted(intent)
                return START_STICKY
            }

            ACTION_SET_AUTO_MANGA -> {
                val enable = intent.getBooleanExtra(EXTRA_ENABLE_AUTO_MANGA, false)
                if (!ensureBubbleStarted()) return START_NOT_STICKY
                if (enable) {
                    enableAutoMangaFlow()
                } else {
                    disableAutoMangaInternal(showToast = true)
                }
                return START_STICKY
            }

            ACTION_START_REGION_SELECT -> {
                if (!ensureBubbleStarted()) return START_NOT_STICKY
                startRegionSelectFlow()
                return START_STICKY
            }
        }

        if (!ensureBubbleStarted()) return START_NOT_STICKY
        return START_STICKY
    }

    private fun ensureBubbleStarted(): Boolean {
        startOrUpdateForeground(includeMediaProjection = screenCapturer.hasActiveProjection)

        if (!Settings.canDrawOverlays(this)) {
            Toast.makeText(this, getString(R.string.msg_overlay_required), Toast.LENGTH_LONG).show()
            stopSelf()
            return false
        }

        if (bubbleView == null) {
            attachFloatingBubble()
        }
        OverlayServiceState.setRunning(true)
        return true
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        dismissQuickMenu()
        dismissRegionSelectOverlay()
        dismissTargetOverlay?.hideZone()
        dismissTargetOverlay?.invalidate()
        if (translationOverlay != null) {
            dismissTranslationOverlay(keepAutoMode = isAutoMangaEnabled)
        }
        if (isAutoMangaEnabled) {
            autoMangaWatch.reset()
        }

        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        if (!view.isAttachedToWindow) return

        val (screenW, screenH) = currentScreenSize()
        params.x = if (prefs.bubbleSnapRight) {
            (screenW - bubbleSizePx - edgeMarginPx).coerceAtLeast(edgeMarginPx)
        } else {
            edgeMarginPx
        }
        params.y = computeClampedY((screenH * prefs.bubbleYRatio).toInt(), screenH)
        windowManager.updateViewLayout(view, params)
    }

    override fun onDestroy() {
        isDestroyed = true
        mainHandler.removeCallbacksAndMessages(null)
        snapAnimator?.cancel()
        snapAnimator = null
        isAutoMangaEnabled = false
        autoMangaWatch.reset()
        dismissQuickMenu()
        dismissRegionSelectOverlay()
        dismissTranslationOverlay()
        detachDismissTarget()
        detachNudgePixel()
        detachFloatingBubble()
        screenCapturer.release()
        ocrEngine.close()
        translateExecutor.shutdownNow()
        OverlayServiceState.setRunning(false)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun hasAnyCaptureReady(): Boolean = screenCapturer.hasActiveProjection

    private fun captureFrameInternal(onCaptured: (Bitmap?) -> Unit) {
        val (screenW, screenH) = currentScreenSize()
        val densityDpi = resources.displayMetrics.densityDpi
        screenCapturer.captureSingleFrame(
            width = screenW,
            height = screenH,
            densityDpi = densityDpi,
            onStaticScreenNudge = { triggerStaticCompositorNudge() },
            onCaptured = onCaptured,
        )
    }

    /**
     * Nudges Android SurfaceFlinger with a 1×1 practically-invisible pixel change when capturing
     * a 100% static page (e.g., idle PDF viewer) so `VirtualDisplay` always receives a fresh
     * frame within 1 vsync instead of waiting for user touch/animation.
     */
    private fun triggerStaticCompositorNudge() {
        if (isDestroyed || !Settings.canDrawOverlays(this)) return
        val pixel = nudgePixelView ?: View(this).also { v ->
            val lp = WindowManager.LayoutParams(
                1,
                1,
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                    WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                PixelFormat.TRANSLUCENT,
            ).apply {
                gravity = Gravity.TOP or Gravity.START
                x = 0
                y = 0
            }
            runCatching {
                windowManager.addView(v, lp)
                nudgePixelView = v
            }
        }
        nudgeFlip = !nudgeFlip
        pixel.setBackgroundColor(if (nudgeFlip) 0x01000000 else 0x02000000)
        pixel.invalidate()
    }

    private fun detachNudgePixel() {
        val v = nudgePixelView ?: return
        nudgePixelView = null
        runCatching {
            if (v.isAttachedToWindow) {
                windowManager.removeView(v)
            }
        }
    }

    private fun handleProjectionGranted(intent: Intent) {
        val resultCode = intent.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
        val resultData: Intent? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(EXTRA_RESULT_DATA, Intent::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(EXTRA_RESULT_DATA)
        }
        val postAction = intent.getStringExtra(EXTRA_POST_GRANT_ACTION)
            ?: ProjectionConsentActivity.ACTION_SCAN_FULL

        if (resultCode != Activity.RESULT_OK || resultData == null) {
            setBubbleMode(BubbleMode.READY)
            return
        }

        if (!Settings.canDrawOverlays(this)) {
            stopSelf()
            return
        }

        // Android 14/15 mandatory sequence: promote FGS BEFORE calling getMediaProjection.
        startOrUpdateForeground(includeMediaProjection = true)

        val mgr = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        val projection = runCatching { mgr.getMediaProjection(resultCode, resultData) }.getOrNull()
        if (projection == null) {
            OverlayServiceState.setHasCaptureConsent(false)
            Toast.makeText(this, getString(R.string.msg_capture_failed), Toast.LENGTH_SHORT).show()
            setBubbleMode(BubbleMode.READY)
            return
        }

        screenCapturer.attachProjection(projection)
        OverlayServiceState.setHasCaptureConsent(true)

        if (bubbleView == null) {
            attachFloatingBubble()
        }
        OverlayServiceState.setRunning(true)

        when (postAction) {
            ProjectionConsentActivity.ACTION_SCAN_FULL -> {
                mainHandler.postDelayed({
                    if (!isDestroyed) startManualFullScanPipeline()
                }, 220L)
            }

            ProjectionConsentActivity.ACTION_REGION_SELECT -> {
                mainHandler.postDelayed({
                    if (!isDestroyed) startRegionSelectFlow()
                }, 180L)
            }

            ProjectionConsentActivity.ACTION_AUTO_MANGA -> {
                mainHandler.postDelayed({
                    if (!isDestroyed) enableAutoMangaFlow()
                }, 220L)
            }
        }
    }

    private fun onBubbleTapped(view: View) {
        view.animate()
            .scaleX(0.90f)
            .scaleY(0.90f)
            .setDuration(75L)
            .withEndAction {
                view.animate()
                    .scaleX(1f)
                    .scaleY(1f)
                    .setDuration(110L)
                    .start()
            }
            .start()

        if (quickMenuBackdrop != null) {
            dismissQuickMenu()
            return
        }

        if (isAutoMangaEnabled) {
            disableAutoMangaInternal(showToast = true)
            return
        }

        when (bubbleMode) {
            BubbleMode.OVERLAY_SHOWN -> {
                dismissTranslationOverlay()
            }

            BubbleMode.SCANNING -> {
                // Ignore duplicate taps while OCR/translate is already running.
            }

            BubbleMode.READY -> {
                if (!hasAnyCaptureReady()) {
                    ProjectionConsentActivity.launch(this, ProjectionConsentActivity.ACTION_SCAN_FULL)
                } else {
                    startManualFullScanPipeline()
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Manual Full-Screen Scan
    // -------------------------------------------------------------------------

    private fun startManualFullScanPipeline() {
        if (isDestroyed || isScanInFlight) return
        if (!hasAnyCaptureReady()) {
            ProjectionConsentActivity.launch(this, ProjectionConsentActivity.ACTION_SCAN_FULL)
            return
        }

        dismissQuickMenu()
        dismissRegionSelectOverlay()
        dismissTranslationOverlay()
        isScanInFlight = true
        setBubbleMode(BubbleMode.SCANNING)

        // Hide Floating Bubble briefly (~75 ms) so captured frame is 100% clean.
        bubbleView?.visibility = View.INVISIBLE

        mainHandler.postDelayed({
            if (isDestroyed) return@postDelayed
            captureFrameInternal { bitmap ->
                if (isDestroyed) {
                    bitmap?.recycle()
                    return@captureFrameInternal
                }

                bubbleView?.visibility = View.VISIBLE
                bubbleView?.alpha = 1f

                if (bitmap == null) {
                    isScanInFlight = false
                    setBubbleMode(BubbleMode.READY)
                    Toast.makeText(this, getString(R.string.msg_capture_failed), Toast.LENGTH_SHORT)
                        .show()
                    return@captureFrameInternal
                }

                runOcrAndTranslate(
                    bitmap = bitmap,
                    fullCapWidth = bitmap.width,
                    fullCapHeight = bitmap.height,
                    cropOffset = null,
                    fromAutoManga = false,
                )
            }
        }, BUBBLE_HIDE_CAPTURE_DELAY_MS)
    }

    // -------------------------------------------------------------------------
    // Region Select (Scan Area)
    // -------------------------------------------------------------------------

    private fun startRegionSelectFlow() {
        if (isDestroyed || isScanInFlight) return
        dismissQuickMenu()

        if (!hasAnyCaptureReady()) {
            ProjectionConsentActivity.launch(this, ProjectionConsentActivity.ACTION_REGION_SELECT)
            return
        }

        if (isAutoMangaEnabled) {
            disableAutoMangaInternal(showToast = false)
        }
        dismissTranslationOverlay()
        dismissRegionSelectOverlay()

        bubbleView?.visibility = View.INVISIBLE

        val selector = RegionSelectOverlayView(
            context = this,
            onRegionSelected = { sx, sy, ex, ey, offX, offY ->
                dismissRegionSelectOverlay()
                captureAndTranslateRegion(sx, sy, ex, ey, offX, offY)
            },
            onCancelled = {
                dismissRegionSelectOverlay()
                bubbleView?.visibility = View.VISIBLE
                setBubbleMode(BubbleMode.READY)
            },
        )

        val params = fullScreenOverlayParams(touchThrough = false)
        windowManager.addView(selector, params)
        regionSelectOverlay = selector
    }

    private fun captureAndTranslateRegion(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        overlayOffsetX: Int,
        overlayOffsetY: Int,
    ) {
        if (isDestroyed || isScanInFlight) return
        isScanInFlight = true
        bubbleView?.visibility = View.INVISIBLE

        mainHandler.postDelayed({
            if (isDestroyed) return@postDelayed
            captureFrameInternal { fullBitmap ->
                if (isDestroyed) {
                    fullBitmap?.recycle()
                    return@captureFrameInternal
                }

                bubbleView?.visibility = View.VISIBLE
                bubbleView?.alpha = 1f

                if (fullBitmap == null) {
                    isScanInFlight = false
                    setBubbleMode(BubbleMode.READY)
                    Toast.makeText(this, getString(R.string.msg_capture_failed), Toast.LENGTH_SHORT)
                        .show()
                    return@captureFrameInternal
                }

                val (displayW, displayH) = currentScreenSize()
                val fullW = fullBitmap.width
                val fullH = fullBitmap.height
                val crop = RegionGeometry.normalizeSelectionToBitmapCrop(
                    startX = startX,
                    startY = startY,
                    endX = endX,
                    endY = endY,
                    overlayOffsetX = overlayOffsetX,
                    overlayOffsetY = overlayOffsetY,
                    displayWidth = displayW,
                    displayHeight = displayH,
                    bitmapWidth = fullW,
                    bitmapHeight = fullH,
                )

                if (crop == null) {
                    fullBitmap.recycle()
                    isScanInFlight = false
                    setBubbleMode(BubbleMode.READY)
                    Toast.makeText(this, getString(R.string.msg_region_too_small), Toast.LENGTH_SHORT)
                        .show()
                    return@captureFrameInternal
                }

                val cropped = runCatching {
                    Bitmap.createBitmap(fullBitmap, crop.x, crop.y, crop.width, crop.height)
                }.getOrNull()
                fullBitmap.recycle()

                if (cropped == null) {
                    isScanInFlight = false
                    setBubbleMode(BubbleMode.READY)
                    Toast.makeText(this, getString(R.string.msg_capture_failed), Toast.LENGTH_SHORT)
                        .show()
                    return@captureFrameInternal
                }

                setBubbleMode(BubbleMode.SCANNING)
                runOcrAndTranslate(
                    bitmap = cropped,
                    fullCapWidth = fullW,
                    fullCapHeight = fullH,
                    cropOffset = crop,
                    fromAutoManga = false,
                )
            }
        }, BUBBLE_HIDE_CAPTURE_DELAY_MS)
    }

    private fun dismissRegionSelectOverlay() {
        val view = regionSelectOverlay ?: return
        regionSelectOverlay = null
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
            }
        }
    }

    // -------------------------------------------------------------------------
    // Auto Manga Mode (Lightweight Downscaled Diff + Touch-Through Overlay)
    // -------------------------------------------------------------------------

    private fun enableAutoMangaFlow() {
        if (isDestroyed) return
        dismissQuickMenu()
        dismissRegionSelectOverlay()

        if (!hasAnyCaptureReady()) {
            ProjectionConsentActivity.launch(this, ProjectionConsentActivity.ACTION_AUTO_MANGA)
            return
        }

        if (isAutoMangaEnabled) return
        isAutoMangaEnabled = true
        autoMangaWatch.reset()
        dismissTranslationOverlay(keepAutoMode = true)
        OverlayServiceState.setAutoMangaEnabled(true)
        updateBubbleAppearance()
        startOrUpdateForeground(includeMediaProjection = screenCapturer.hasActiveProjection)
        Toast.makeText(this, getString(R.string.msg_auto_manga_on), Toast.LENGTH_SHORT).show()
        scheduleAutoMangaTick(180L)
    }

    private fun disableAutoMangaInternal(showToast: Boolean) {
        val wasEnabled = isAutoMangaEnabled
        isAutoMangaEnabled = false
        mainHandler.removeCallbacks(autoMangaPollRunnable)
        autoMangaWatch.reset()
        dismissTranslationOverlay(keepAutoMode = false)
        OverlayServiceState.setAutoMangaEnabled(false)
        updateBubbleAppearance()
        if (!isDestroyed && OverlayServiceState.isRunning) {
            startOrUpdateForeground(includeMediaProjection = screenCapturer.hasActiveProjection)
        }
        if (wasEnabled && showToast) {
            Toast.makeText(this, getString(R.string.msg_auto_manga_off), Toast.LENGTH_SHORT).show()
        }
    }

    private fun autoMangaPollIntervalMs(): Long = AUTO_POLL_INTERVAL_PROJECTION_MS

    private fun scheduleAutoMangaTick(delayMs: Long = autoMangaPollIntervalMs()) {
        mainHandler.removeCallbacks(autoMangaPollRunnable)
        if (!isDestroyed && isAutoMangaEnabled) {
            mainHandler.postDelayed(autoMangaPollRunnable, delayMs)
        }
    }

    private fun runAutoMangaTick() {
        if (isDestroyed || !isAutoMangaEnabled) return
        if (!hasAnyCaptureReady()) {
            disableAutoMangaInternal(showToast = false)
            return
        }
        if (isAutoCaptureInFlight || isScanInFlight ||
            regionSelectOverlay != null || quickMenuBackdrop != null
        ) {
            scheduleAutoMangaTick()
            return
        }

        isAutoCaptureInFlight = true
        captureFrameInternal { bitmap ->
            isAutoCaptureInFlight = false
            if (isDestroyed || !isAutoMangaEnabled) {
                bitmap?.recycle()
                return@captureFrameInternal
            }
            if (bitmap == null) {
                scheduleAutoMangaTick()
                return@captureFrameInternal
            }

            val thumb = downsampleBitmapToThumbnail(bitmap)
            if (thumb == null) {
                bitmap.recycle()
                scheduleAutoMangaTick()
                return@captureFrameInternal
            }

            lastAutoThumbW = thumb.width
            lastAutoThumbH = thumb.height

            val action = autoMangaWatch.onFrame(thumb, SystemClock.elapsedRealtime())
            when (action) {
                MangaAction.NONE -> {
                    bitmap.recycle()
                    scheduleAutoMangaTick()
                }

                MangaAction.HIDE_OVERLAY -> {
                    bitmap.recycle()
                    dismissTranslationOverlay(keepAutoMode = true)
                    scheduleAutoMangaTick(420L)
                }

                MangaAction.TRIGGER_SCAN -> {
                    isScanInFlight = true
                    setBubbleMode(BubbleMode.SCANNING)
                    runOcrAndTranslate(
                        bitmap = bitmap,
                        fullCapWidth = bitmap.width,
                        fullCapHeight = bitmap.height,
                        cropOffset = null,
                        fromAutoManga = true,
                    )
                }
            }
        }
    }

    private fun downsampleBitmapToThumbnail(bitmap: Bitmap): GrayscaleThumbnail? {
        val bw = bitmap.width
        val bh = bitmap.height
        if (bw <= 0 || bh <= 0) return null
        val targetW = min(AUTO_THUMB_WIDTH, bw).coerceAtLeast(1)
        val targetH = max(1, (bh.toLong() * targetW.toLong() / bw.toLong()).toInt())
        val scaled = if (bw == targetW && bh == targetH) {
            bitmap
        } else {
            runCatching { Bitmap.createScaledBitmap(bitmap, targetW, targetH, false) }.getOrNull()
                ?: return null
        }
        return try {
            val pixels = IntArray(targetW * targetH)
            scaled.getPixels(pixels, 0, targetW, 0, 0, targetW, targetH)
            argbPixelsToGrayscale(pixels, targetW, targetH)
        } finally {
            if (scaled !== bitmap && !scaled.isRecycled) {
                scaled.recycle()
            }
        }
    }

    // -------------------------------------------------------------------------
    // OCR + Translation Pipeline (Shared by Manual, Region Select & Auto Manga)
    // -------------------------------------------------------------------------

    private fun runOcrAndTranslate(
        bitmap: Bitmap,
        fullCapWidth: Int,
        fullCapHeight: Int,
        cropOffset: CropRect?,
        fromAutoManga: Boolean,
    ) {
        val bubbleRectInCapture = if (fromAutoManga) bubbleRectInBitmapCoords(fullCapWidth, fullCapHeight) else null

        ocrEngine.recognizeLines(
            bitmap = bitmap,
            onSuccess = { rawLines ->
                if (isDestroyed) {
                    isScanInFlight = false
                    return@recognizeLines
                }

                val positionedLines = if (cropOffset != null) {
                    RegionGeometry.offsetLinesFromCrop(rawLines, cropOffset)
                } else {
                    rawLines
                }

                val cleanedLines = if (bubbleRectInCapture != null) {
                    positionedLines.filterNot { line ->
                        RegionGeometry.isInsideExcludedRect(line.bounds, bubbleRectInCapture)
                    }
                } else {
                    positionedLines
                }

                val merged = TextBlockMerger.mergeLinesIntoBlocks(cleanedLines)
                val translatable = merged.filter { block ->
                    shouldTranslateText(block.text, block.bounds, fullCapHeight.toFloat())
                }

                if (translatable.isEmpty()) {
                    isScanInFlight = false
                    setBubbleMode(BubbleMode.READY)
                    if (fromAutoManga) {
                        autoMangaWatch.markOverlayVisible(false)
                        scheduleAutoMangaTick()
                    } else {
                        Toast.makeText(
                            this,
                            getString(R.string.msg_no_english_text),
                            Toast.LENGTH_SHORT,
                        ).show()
                    }
                    return@recognizeLines
                }

                val provider = prefs.provider
                val apiKey = prefs.getApiKey(provider)
                val tone = prefs.tone

                translateExecutor.execute {
                    val result = TranslationEngine.translateBlocks(
                        blocks = translatable,
                        provider = provider,
                        apiKey = apiKey,
                        tone = tone,
                        targetLang = "id",
                    )

                    mainHandler.post {
                        isScanInFlight = false
                        if (isDestroyed) return@post

                        if (fromAutoManga && !isAutoMangaEnabled) {
                            setBubbleMode(BubbleMode.READY)
                            return@post
                        }

                        if (result.blocks.isEmpty()) {
                            setBubbleMode(BubbleMode.READY)
                            if (fromAutoManga) {
                                autoMangaWatch.markOverlayVisible(false)
                                scheduleAutoMangaTick()
                            } else {
                                val msg = if (result.skippedIndonesian > 0) {
                                    getString(R.string.msg_already_indonesian)
                                } else {
                                    getString(R.string.msg_no_english_text)
                                }
                                Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
                            }
                        } else {
                            showTranslationOverlay(
                                blocks = result.blocks,
                                capWidth = fullCapWidth,
                                capHeight = fullCapHeight,
                                touchThrough = fromAutoManga,
                            )
                            if (fromAutoManga) {
                                autoMangaWatch.markOverlayVisible(true)
                                // Verify rapidly (~260ms) that the user didn't nudge/scroll while
                                // OCR+Translate was in flight; otherwise immediately re-align.
                                scheduleAutoMangaTick(260L)
                            }
                        }
                    }
                }
            },
            onError = { err ->
                isScanInFlight = false
                if (isDestroyed) return@recognizeLines
                setBubbleMode(BubbleMode.READY)
                if (fromAutoManga) {
                    autoMangaWatch.markOverlayVisible(false)
                    scheduleAutoMangaTick()
                } else {
                    Toast.makeText(
                        this,
                        getString(R.string.msg_ocr_error, err.message ?: "unknown"),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            },
        )
    }

    private fun showTranslationOverlay(
        blocks: List<TranslatedBlock>,
        capWidth: Int,
        capHeight: Int,
        touchThrough: Boolean,
    ) {
        dismissTranslationOverlay(keepAutoMode = touchThrough)

        val overlayView = TranslationOverlayView(
            context = this,
            touchThrough = touchThrough,
            onCardsLaidOut = if (touchThrough) {
                { cardRects, screenW, screenH ->
                    val combined = ArrayList<LayoutRect>(cardRects.size + 1)
                    combined.addAll(cardRects)
                    currentBubbleScreenRect()?.let { combined.add(it) }
                    val thumbRegions = mapRectsToThumbRegions(
                        rects = combined,
                        screenWidth = screenW,
                        screenHeight = screenH,
                        thumbWidth = lastAutoThumbW,
                        thumbHeight = lastAutoThumbH,
                    )
                    autoMangaWatch.setExcludedRegions(thumbRegions)
                }
            } else {
                null
            },
            onDismissRequested = {
                dismissTranslationOverlay()
            },
        )
        overlayView.setTranslations(blocks, capWidth, capHeight)

        windowManager.addView(overlayView, fullScreenOverlayParams(touchThrough = touchThrough))
        translationOverlay = overlayView

        bringBubbleToFront()
        setBubbleMode(if (touchThrough) BubbleMode.READY else BubbleMode.OVERLAY_SHOWN)
    }

    private fun dismissTranslationOverlay(keepAutoMode: Boolean = false) {
        val overlay = translationOverlay ?: return
        translationOverlay = null
        runCatching {
            if (overlay.isAttachedToWindow) {
                windowManager.removeView(overlay)
            }
        }
        if (keepAutoMode) {
            autoMangaWatch.markOverlayVisible(false)
        }
        if (bubbleMode == BubbleMode.OVERLAY_SHOWN) {
            setBubbleMode(BubbleMode.READY)
        }
    }

    // -------------------------------------------------------------------------
    // Long-Press Quick Menu Pill beside Floating Bubble
    // -------------------------------------------------------------------------

    @SuppressLint("InflateParams")
    private fun showQuickMenu() {
        if (isDestroyed || quickMenuBackdrop != null) return
        val bParams = bubbleParams ?: return

        val (screenW, screenH) = currentScreenSize()
        val density = resources.displayMetrics.density
        val menuWidthPx = (188 * density).toInt()
        val estMenuHeightPx = (224 * density).toInt()
        val gapPx = (10 * density).toInt()

        val backdrop = FrameLayout(this).apply {
            setBackgroundColor(0x00000000)
            setOnClickListener { dismissQuickMenu() }
        }

        val menuCard = LayoutInflater.from(this).inflate(R.layout.view_bubble_menu, backdrop, false)
        val btnRegion = menuCard.findViewById<TextView>(R.id.btnQuickRegion)
        val btnAutoManga = menuCard.findViewById<TextView>(R.id.btnQuickAutoManga)
        val btnDashboard = menuCard.findViewById<TextView>(R.id.btnQuickDashboard)
        val btnStop = menuCard.findViewById<TextView>(R.id.btnQuickStop)

        if (isAutoMangaEnabled) {
            btnAutoManga.text = getString(R.string.quick_menu_auto_on)
            btnAutoManga.setTextColor(ContextCompat.getColor(this, R.color.status_active_text))
            btnAutoManga.setBackgroundResource(R.drawable.bg_option_selected)
        } else {
            btnAutoManga.text = getString(R.string.quick_menu_auto_off)
            btnAutoManga.setTextColor(ContextCompat.getColor(this, R.color.text_primary))
            btnAutoManga.setBackgroundResource(R.drawable.bg_option_unselected)
        }

        btnRegion.setOnClickListener {
            dismissQuickMenu()
            startRegionSelectFlow()
        }
        btnAutoManga.setOnClickListener {
            dismissQuickMenu()
            if (isAutoMangaEnabled) {
                disableAutoMangaInternal(showToast = true)
            } else {
                enableAutoMangaFlow()
            }
        }
        btnDashboard.setOnClickListener {
            dismissQuickMenu()
            val intent = Intent(this, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            }
            startActivity(intent)
        }
        btnStop.setOnClickListener {
            dismissQuickMenu()
            stopSelf()
        }

        val onRightHalf = (bParams.x + bubbleSizePx / 2) >= screenW / 2
        val menuX = if (onRightHalf) {
            (bParams.x - menuWidthPx - gapPx).coerceAtLeast(edgeMarginPx)
        } else {
            (bParams.x + bubbleSizePx + gapPx)
                .coerceAtMost((screenW - menuWidthPx - edgeMarginPx).coerceAtLeast(edgeMarginPx))
        }
        val menuY = (bParams.y - estMenuHeightPx / 3).coerceIn(
            (32 * density).toInt(),
            (screenH - estMenuHeightPx - (32 * density).toInt()).coerceAtLeast((32 * density).toInt()),
        )

        val cardLp = FrameLayout.LayoutParams(
            menuWidthPx,
            FrameLayout.LayoutParams.WRAP_CONTENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            leftMargin = menuX
            topMargin = menuY
        }
        backdrop.addView(menuCard, cardLp)

        windowManager.addView(backdrop, fullScreenOverlayParams(touchThrough = false))
        quickMenuBackdrop = backdrop
        bringBubbleToFront()
    }

    private fun dismissQuickMenu() {
        val view = quickMenuBackdrop ?: return
        quickMenuBackdrop = null
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
            }
        }
    }

    // -------------------------------------------------------------------------
    // Floating Bubble Lifecycle & Touch Handling
    // -------------------------------------------------------------------------

    private fun bringBubbleToFront() {
        val dismiss = dismissTargetOverlay
        if (dismiss != null) {
            runCatching {
                if (dismiss.isAttachedToWindow) {
                    windowManager.removeView(dismiss)
                }
                windowManager.addView(dismiss, fullScreenOverlayParams(touchThrough = true))
            }
        }
        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
            }
            windowManager.addView(view, params)
        }
    }

    private fun updateBubbleAppearance() {
        bubbleContainer?.setBackgroundResource(
            if (isAutoMangaEnabled) {
                R.drawable.bg_floating_bubble_auto
            } else {
                R.drawable.bg_floating_bubble
            },
        )
    }

    private fun setBubbleMode(mode: BubbleMode) {
        bubbleMode = mode
        bubbleView?.visibility = View.VISIBLE
        updateBubbleAppearance()
        when (mode) {
            BubbleMode.READY -> {
                bubbleLogo?.visibility = View.VISIBLE
                bubbleClose?.visibility = View.GONE
                bubbleProgress?.visibility = View.GONE
                scheduleIdleFade()
            }

            BubbleMode.SCANNING -> {
                mainHandler.removeCallbacks(idleFadeRunnable)
                bubbleView?.alpha = 1f
                bubbleLogo?.visibility = View.GONE
                bubbleClose?.visibility = View.GONE
                bubbleProgress?.visibility = View.VISIBLE
            }

            BubbleMode.OVERLAY_SHOWN -> {
                mainHandler.removeCallbacks(idleFadeRunnable)
                bubbleView?.alpha = 1f
                bubbleLogo?.visibility = View.GONE
                bubbleClose?.visibility = View.VISIBLE
                bubbleProgress?.visibility = View.GONE
            }
        }
    }

    @SuppressLint("ClickableViewAccessibility", "InflateParams")
    private fun attachFloatingBubble() {
        attachDismissTarget()

        val view = LayoutInflater.from(this).inflate(R.layout.view_floating_bubble, null)
        bubbleContainer = view.findViewById(R.id.bubbleContainer)
        bubbleLogo = view.findViewById(R.id.imgBubbleLogo)
        bubbleClose = view.findViewById(R.id.imgBubbleClose)
        bubbleProgress = view.findViewById(R.id.progressBubbleScan)

        val (screenW, screenH) = currentScreenSize()
        val initialX = if (prefs.bubbleSnapRight) {
            (screenW - bubbleSizePx - edgeMarginPx).coerceAtLeast(edgeMarginPx)
        } else {
            edgeMarginPx
        }
        val initialY = computeClampedY((screenH * prefs.bubbleYRatio).toInt(), screenH)

        val params = WindowManager.LayoutParams(
            bubbleSizePx,
            bubbleSizePx,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = initialX
            y = initialY
        }

        val touchSlop = ViewConfiguration.get(this).scaledTouchSlop
        var downRawX = 0f
        var downRawY = 0f
        var startX = 0
        var startY = 0
        var wmOffsetX = 0
        var wmOffsetY = 0
        var isDragging = false
        var inDismissZone = false
        var longPressTriggered = false
        val bubbleLoc = IntArray(2)

        val longPressRunnable = Runnable {
            if (!isDestroyed && !isDragging && bubbleMode != BubbleMode.SCANNING) {
                longPressTriggered = true
                view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                showQuickMenu()
            }
        }

        view.setOnTouchListener { v, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    mainHandler.removeCallbacks(idleFadeRunnable)
                    mainHandler.removeCallbacks(longPressRunnable)
                    snapAnimator?.cancel()
                    v.animate().alpha(1f).setDuration(120L).start()
                    downRawX = event.rawX
                    downRawY = event.rawY
                    startX = params.x
                    startY = params.y
                    if (v.isAttachedToWindow) {
                        v.getLocationOnScreen(bubbleLoc)
                        wmOffsetX = bubbleLoc[0] - params.x
                        wmOffsetY = bubbleLoc[1] - params.y
                    } else {
                        wmOffsetX = 0
                        wmOffsetY = 0
                    }
                    isDragging = false
                    inDismissZone = false
                    longPressTriggered = false
                    mainHandler.postDelayed(longPressRunnable, LONG_PRESS_TIMEOUT_MS)
                    true
                }

                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - downRawX
                    val dy = event.rawY - downRawY
                    if (!isDragging && (abs(dx) > touchSlop || abs(dy) > touchSlop)) {
                        isDragging = true
                        mainHandler.removeCallbacks(longPressRunnable)
                        dismissQuickMenu()
                        dismissTargetOverlay?.showZone()
                    }
                    if (isDragging && v.isAttachedToWindow) {
                        val (curW, curH) = currentScreenSize()
                        val rawX = (startX + dx.toInt()).coerceIn(
                            edgeMarginPx,
                            (curW - bubbleSizePx - edgeMarginPx).coerceAtLeast(edgeMarginPx),
                        )
                        val rawY = (startY + dy.toInt()).coerceIn(
                            (12 * resources.displayMetrics.density).toInt(),
                            (curH - bubbleSizePx).coerceAtLeast(0),
                        )

                        val dismiss = dismissTargetOverlay
                        val metrics = dismiss?.currentScreenMetrics(curW, curH)
                        val rawCenterScreenX = rawX + wmOffsetX + bubbleSizePx * 0.5f
                        val rawCenterScreenY = rawY + wmOffsetY + bubbleSizePx * 0.5f
                        val nowInDismiss = metrics != null && (
                            metrics.isInsideCaptureZone(rawCenterScreenX, rawCenterScreenY) ||
                                metrics.isInsideCaptureZone(event.rawX, event.rawY)
                            )

                        if (nowInDismiss != inDismissZone) {
                            inDismissZone = nowInDismiss
                            dismiss?.setHoveredState(nowInDismiss)
                            if (nowInDismiss) {
                                v.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                            }
                        }

                        if (nowInDismiss && metrics != null) {
                            // Magnetic snap cleanly onto the bottom-center X circle.
                            params.x = (metrics.centerX - bubbleSizePx * 0.5f - wmOffsetX).toInt()
                            params.y = (metrics.centerY - bubbleSizePx * 0.5f - wmOffsetY).toInt()
                        } else {
                            params.x = rawX
                            params.y = computeClampedY(rawY, curH)
                        }
                        windowManager.updateViewLayout(v, params)
                    }
                    true
                }

                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    mainHandler.removeCallbacks(longPressRunnable)
                    val shouldCloseApp = event.actionMasked == MotionEvent.ACTION_UP &&
                        isDragging && inDismissZone
                    inDismissZone = false

                    if (shouldCloseApp) {
                        dismissTargetOverlay?.visibility = View.GONE
                        Toast.makeText(this, getString(R.string.msg_tlpack_closed), Toast.LENGTH_SHORT)
                            .show()
                        stopSelf()
                        return@setOnTouchListener true
                    }

                    dismissTargetOverlay?.hideZone()

                    if (longPressTriggered) {
                        // Quick menu already opened on long press.
                    } else if (isDragging) {
                        val (curW, curH) = currentScreenSize()
                        params.y = computeClampedY(params.y, curH)
                        val targetX = computeSnapEdgeX(
                            currentX = params.x,
                            bubbleWidth = bubbleSizePx,
                            screenWidth = curW,
                            edgeMarginPx = edgeMarginPx,
                        )
                        prefs.bubbleSnapRight = targetX > edgeMarginPx
                        prefs.bubbleYRatio =
                            (params.y.toFloat() / curH.coerceAtLeast(1)).coerceIn(0.05f, 0.85f)
                        animateSnapToX(v, params, targetX)
                    } else if (event.actionMasked == MotionEvent.ACTION_UP) {
                        onBubbleTapped(v)
                    }
                    scheduleIdleFade()
                    true
                }

                else -> false
            }
        }

        windowManager.addView(view, params)
        bubbleView = view
        bubbleParams = params
        setBubbleMode(BubbleMode.READY)
    }

    private fun attachDismissTarget() {
        if (dismissTargetOverlay != null) return
        val overlay = DismissTargetOverlayView(this).apply {
            visibility = View.GONE
        }
        windowManager.addView(overlay, fullScreenOverlayParams(touchThrough = true))
        dismissTargetOverlay = overlay
    }

    private fun detachDismissTarget() {
        val view = dismissTargetOverlay ?: return
        dismissTargetOverlay = null
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
            }
        }
    }

    private fun detachFloatingBubble() {
        val view = bubbleView ?: return
        bubbleView = null
        bubbleContainer = null
        bubbleLogo = null
        bubbleClose = null
        bubbleProgress = null
        bubbleParams = null
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
            }
        }
    }

    private fun currentBubbleScreenRect(): LayoutRect? {
        val view = bubbleView ?: return null
        if (!view.isAttachedToWindow) return null
        val loc = IntArray(2)
        view.getLocationOnScreen(loc)
        val w = view.width.takeIf { it > 0 } ?: bubbleSizePx
        val h = view.height.takeIf { it > 0 } ?: bubbleSizePx
        return LayoutRect(
            x = loc[0].toFloat(),
            y = loc[1].toFloat(),
            w = w.toFloat(),
            h = h.toFloat(),
            originalY = loc[1].toFloat(),
        )
    }

    private fun bubbleRectInBitmapCoords(capWidth: Int, capHeight: Int): LayoutRect? {
        val screenRect = currentBubbleScreenRect() ?: return null
        val (displayW, displayH) = currentScreenSize()
        if (displayW <= 0 || displayH <= 0) return null
        val sx = capWidth.toFloat() / displayW.toFloat()
        val sy = capHeight.toFloat() / displayH.toFloat()
        val pad = 6f
        return LayoutRect(
            x = screenRect.x * sx - pad,
            y = screenRect.y * sy - pad,
            w = screenRect.w * sx + pad * 2f,
            h = screenRect.h * sy + pad * 2f,
            originalY = screenRect.y * sy - pad,
        )
    }

    private fun fullScreenOverlayParams(touchThrough: Boolean): WindowManager.LayoutParams {
        var flags = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
            WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
            WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
        if (touchThrough) {
            flags = flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        }
        return WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            flags,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
    }

    private fun animateSnapToX(view: View, params: WindowManager.LayoutParams, targetX: Int) {
        val fromX = params.x
        if (fromX == targetX) return

        snapAnimator?.cancel()
        snapAnimator = ValueAnimator.ofInt(fromX, targetX).apply {
            duration = SNAP_ANIM_DURATION_MS
            interpolator = DecelerateInterpolator()
            addUpdateListener { anim ->
                if (!view.isAttachedToWindow) {
                    anim.cancel()
                    return@addUpdateListener
                }
                params.x = anim.animatedValue as Int
                windowManager.updateViewLayout(view, params)
            }
            start()
        }
    }

    private fun scheduleIdleFade() {
        mainHandler.removeCallbacks(idleFadeRunnable)
        if (bubbleMode == BubbleMode.READY) {
            mainHandler.postDelayed(idleFadeRunnable, IDLE_DIM_DELAY_MS)
        }
    }

    private fun computeClampedY(desiredY: Int, screenHeight: Int): Int {
        val minY = (24 * resources.displayMetrics.density).toInt()
        val maxY = (screenHeight - bubbleSizePx - (36 * resources.displayMetrics.density).toInt())
            .coerceAtLeast(minY)
        return desiredY.coerceIn(minY, maxY)
    }

    private fun currentScreenSize(): Pair<Int, Int> {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = windowManager.currentWindowMetrics.bounds
            bounds.width() to bounds.height()
        } else {
            val metrics = resources.displayMetrics
            metrics.widthPixels to metrics.heightPixels
        }
    }

    private fun startOrUpdateForeground(includeMediaProjection: Boolean) {
        ensureNotificationChannel()
        val notification = buildPersistentNotification(includeMediaProjection)
        val fgsType = when {
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> {
                if (includeMediaProjection) {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE or
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
                } else {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
                }
            }

            Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q -> {
                if (includeMediaProjection) {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
                } else {
                    0
                }
            }

            else -> 0
        }
        ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, fgsType)
    }

    private fun ensureNotificationChannel() {
        val manager = getSystemService(NotificationManager::class.java)
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.notif_channel_name),
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = getString(R.string.notif_channel_desc)
            setShowBadge(false)
            enableVibration(false)
            setSound(null, null)
        }
        manager.createNotificationChannel(channel)
    }

    private fun buildPersistentNotification(projectionActive: Boolean): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val openPendingIntent = PendingIntent.getActivity(
            this,
            REQ_OPEN_DASHBOARD,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val stopIntent = Intent(this, OverlayService::class.java).apply {
            action = ACTION_STOP
        }
        val stopPendingIntent = PendingIntent.getService(
            this,
            REQ_STOP_SERVICE,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val contentText = when {
            isAutoMangaEnabled -> getString(R.string.notif_text_auto_manga)
            projectionActive -> getString(R.string.notif_text_ready)
            else -> getString(R.string.notif_text)
        }

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_tlpack)
            .setContentTitle(getString(R.string.notif_title))
            .setContentText(contentText)
            .setContentIntent(openPendingIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .addAction(0, getString(R.string.notif_action_stop), stopPendingIntent)
            .build()
    }

    companion object {
        const val ACTION_START = "com.amrizaladhetiya.tlpack.action.START"
        const val ACTION_STOP = "com.amrizaladhetiya.tlpack.action.STOP"
        const val ACTION_PROJECTION_GRANTED = "com.amrizaladhetiya.tlpack.action.PROJECTION_GRANTED"
        const val ACTION_PROJECTION_DENIED = "com.amrizaladhetiya.tlpack.action.PROJECTION_DENIED"
        const val ACTION_SET_AUTO_MANGA = "com.amrizaladhetiya.tlpack.action.SET_AUTO_MANGA"
        const val ACTION_START_REGION_SELECT = "com.amrizaladhetiya.tlpack.action.START_REGION_SELECT"

        private const val EXTRA_RESULT_CODE = "extra_result_code"
        private const val EXTRA_RESULT_DATA = "extra_result_data"
        private const val EXTRA_POST_GRANT_ACTION = "extra_post_grant_action"
        private const val EXTRA_ENABLE_AUTO_MANGA = "extra_enable_auto_manga"

        private const val CHANNEL_ID = "tlpack_overlay_service"
        private const val NOTIFICATION_ID = 1001
        private const val REQ_OPEN_DASHBOARD = 100
        private const val REQ_STOP_SERVICE = 101
        private const val IDLE_DIM_DELAY_MS = 2_500L
        private const val IDLE_FADE_DURATION_MS = 220L
        private const val SNAP_ANIM_DURATION_MS = 220L
        private const val BUBBLE_HIDE_CAPTURE_DELAY_MS = 75L
        private const val LONG_PRESS_TIMEOUT_MS = 420L
        private const val AUTO_POLL_INTERVAL_PROJECTION_MS = 650L
        private const val AUTO_THUMB_WIDTH = 120
        private const val IDLE_ALPHA = 0.55f

        fun start(context: Context) {
            dispatchServiceIntent(context, Intent(context, OverlayService::class.java).apply {
                action = ACTION_START
            })
        }

        fun stop(context: Context) {
            val intent = Intent(context, OverlayService::class.java).apply {
                action = ACTION_STOP
            }
            context.stopService(intent)
        }

        fun setAutoManga(context: Context, enabled: Boolean) {
            dispatchServiceIntent(context, Intent(context, OverlayService::class.java).apply {
                action = ACTION_SET_AUTO_MANGA
                putExtra(EXTRA_ENABLE_AUTO_MANGA, enabled)
            })
        }

        fun startRegionSelect(context: Context) {
            dispatchServiceIntent(context, Intent(context, OverlayService::class.java).apply {
                action = ACTION_START_REGION_SELECT
            })
        }

        fun notifyProjectionGranted(
            context: Context,
            resultCode: Int,
            data: Intent,
            postGrantAction: String,
        ) {
            dispatchServiceIntent(context, Intent(context, OverlayService::class.java).apply {
                action = ACTION_PROJECTION_GRANTED
                putExtra(EXTRA_RESULT_CODE, resultCode)
                putExtra(EXTRA_RESULT_DATA, data)
                putExtra(EXTRA_POST_GRANT_ACTION, postGrantAction)
            })
        }

        fun notifyProjectionDenied(context: Context) {
            val intent = Intent(context, OverlayService::class.java).apply {
                action = ACTION_PROJECTION_DENIED
            }
            runCatching { context.startService(intent) }
        }

        private fun dispatchServiceIntent(context: Context, intent: Intent) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }
    }
}
