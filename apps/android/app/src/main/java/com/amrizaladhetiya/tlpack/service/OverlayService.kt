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
import android.provider.Settings
import android.view.Gravity
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.view.animation.DecelerateInterpolator
import android.widget.ImageView
import android.widget.ProgressBar
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import com.amrizaladhetiya.tlpack.MainActivity
import com.amrizaladhetiya.tlpack.R
import com.amrizaladhetiya.tlpack.capture.ProjectionConsentActivity
import com.amrizaladhetiya.tlpack.capture.ScreenCapturer
import com.amrizaladhetiya.tlpack.core.TextBlockMerger
import com.amrizaladhetiya.tlpack.core.TranslatedBlock
import com.amrizaladhetiya.tlpack.core.shouldTranslateText
import com.amrizaladhetiya.tlpack.data.TlpackPrefs
import com.amrizaladhetiya.tlpack.model.computeSnapEdgeX
import com.amrizaladhetiya.tlpack.ocr.MlKitOcrEngine
import com.amrizaladhetiya.tlpack.overlay.TranslationOverlayView
import com.amrizaladhetiya.tlpack.translate.TranslationEngine
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.abs

/**
 * Lightweight Foreground Service hosting the TLPack Floating Bubble, single-frame `MediaProjection`
 * screen capture (Android 14/15 compliant), offline ML Kit OCR, 3 free translation engines, and
 * the full-screen click-outside-to-dismiss [TranslationOverlayView].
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
    private var bubbleLogo: ImageView? = null
    private var bubbleClose: ImageView? = null
    private var bubbleProgress: ProgressBar? = null
    private var bubbleParams: WindowManager.LayoutParams? = null
    private var translationOverlay: TranslationOverlayView? = null

    private var bubbleMode: BubbleMode = BubbleMode.READY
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
                    dismissTranslationOverlay()
                    if (!isDestroyed && OverlayServiceState.isRunning) {
                        // Downgrade back to specialUse FGS gracefully when OS stops screen capture.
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
                if (bubbleMode == BubbleMode.SCANNING) {
                    setBubbleMode(BubbleMode.READY)
                }
                return START_STICKY
            }

            ACTION_PROJECTION_GRANTED -> {
                handleProjectionGranted(intent)
                return START_STICKY
            }
        }

        // Initial start: NEVER include FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION before user consent!
        startOrUpdateForeground(includeMediaProjection = screenCapturer.hasActiveProjection)

        if (!Settings.canDrawOverlays(this)) {
            Toast.makeText(this, getString(R.string.msg_overlay_required), Toast.LENGTH_LONG).show()
            stopSelf()
            return START_NOT_STICKY
        }

        if (bubbleView == null) {
            attachFloatingBubble()
        }
        OverlayServiceState.setRunning(true)
        return START_STICKY
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Dismiss stale portrait/landscape overlay immediately on screen rotation.
        if (translationOverlay != null) {
            dismissTranslationOverlay()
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
        dismissTranslationOverlay()
        detachFloatingBubble()
        screenCapturer.release()
        ocrEngine.close()
        translateExecutor.shutdownNow()
        OverlayServiceState.setRunning(false)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun handleProjectionGranted(intent: Intent) {
        val resultCode = intent.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
        val resultData: Intent? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(EXTRA_RESULT_DATA, Intent::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(EXTRA_RESULT_DATA)
        }
        val triggerScan = intent.getBooleanExtra(EXTRA_TRIGGER_SCAN, true)

        if (resultCode != Activity.RESULT_OK || resultData == null) {
            setBubbleMode(BubbleMode.READY)
            return
        }

        if (!Settings.canDrawOverlays(this)) {
            stopSelf()
            return
        }

        // Android 14/15 mandatory sequence:
        // 1. Promote foreground service to include mediaProjection BEFORE calling getMediaProjection.
        startOrUpdateForeground(includeMediaProjection = true)

        // 2. Acquire MediaProjection and immediately register MediaProjection.Callback.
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

        if (triggerScan) {
            // Brief settle delay so the translucent consent dialog finishes closing cleanly.
            mainHandler.postDelayed({
                if (!isDestroyed) startScreenScanPipeline()
            }, 220L)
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

        when (bubbleMode) {
            BubbleMode.OVERLAY_SHOWN -> {
                dismissTranslationOverlay()
            }

            BubbleMode.SCANNING -> {
                // Ignore duplicate taps while OCR/translate is already running.
            }

            BubbleMode.READY -> {
                if (!screenCapturer.hasActiveProjection) {
                    ProjectionConsentActivity.launch(this, triggerScanAfterGrant = true)
                } else {
                    startScreenScanPipeline()
                }
            }
        }
    }

    private fun startScreenScanPipeline() {
        if (isDestroyed || bubbleMode == BubbleMode.SCANNING) return
        if (!screenCapturer.hasActiveProjection) {
            ProjectionConsentActivity.launch(this, triggerScanAfterGrant = true)
            return
        }

        dismissTranslationOverlay()
        setBubbleMode(BubbleMode.SCANNING)

        // Hide the Floating Bubble briefly (~75 ms) so the captured screen frame is 100% clean.
        bubbleView?.visibility = View.INVISIBLE

        mainHandler.postDelayed({
            if (isDestroyed) return@postDelayed
            val (screenW, screenH) = currentScreenSize()
            val densityDpi = resources.displayMetrics.densityDpi

            screenCapturer.captureSingleFrame(screenW, screenH, densityDpi) { bitmap ->
                if (isDestroyed) {
                    bitmap?.recycle()
                    return@captureSingleFrame
                }

                // Restore bubble immediately with spinning "Scanning..." indicator.
                bubbleView?.visibility = View.VISIBLE
                bubbleView?.alpha = 1f

                if (bitmap == null) {
                    setBubbleMode(BubbleMode.READY)
                    Toast.makeText(this, getString(R.string.msg_capture_failed), Toast.LENGTH_SHORT)
                        .show()
                    return@captureSingleFrame
                }

                runOcrAndTranslate(bitmap, bitmap.width, bitmap.height)
            }
        }, BUBBLE_HIDE_CAPTURE_DELAY_MS)
    }

    private fun runOcrAndTranslate(bitmap: Bitmap, capWidth: Int, capHeight: Int) {
        ocrEngine.recognizeLines(
            bitmap = bitmap,
            onSuccess = { lines ->
                if (isDestroyed) return@recognizeLines
                val merged = TextBlockMerger.mergeLinesIntoBlocks(lines)
                val translatable = merged.filter { block ->
                    shouldTranslateText(block.text, block.bounds, capHeight.toFloat())
                }

                if (translatable.isEmpty()) {
                    setBubbleMode(BubbleMode.READY)
                    Toast.makeText(this, getString(R.string.msg_no_english_text), Toast.LENGTH_SHORT)
                        .show()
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
                        if (isDestroyed) return@post
                        if (result.blocks.isEmpty()) {
                            setBubbleMode(BubbleMode.READY)
                            val msg = if (result.skippedIndonesian > 0) {
                                getString(R.string.msg_already_indonesian)
                            } else {
                                getString(R.string.msg_no_english_text)
                            }
                            Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
                        } else {
                            showTranslationOverlay(result.blocks, capWidth, capHeight)
                        }
                    }
                }
            },
            onError = { err ->
                if (isDestroyed) return@recognizeLines
                setBubbleMode(BubbleMode.READY)
                Toast.makeText(
                    this,
                    getString(R.string.msg_ocr_error, err.message ?: "unknown"),
                    Toast.LENGTH_SHORT,
                ).show()
            },
        )
    }

    private fun showTranslationOverlay(
        blocks: List<TranslatedBlock>,
        capWidth: Int,
        capHeight: Int,
    ) {
        dismissTranslationOverlay()

        val overlayView = TranslationOverlayView(this) {
            dismissTranslationOverlay()
        }
        overlayView.setTranslations(blocks, capWidth, capHeight)

        val params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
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

        windowManager.addView(overlayView, params)
        translationOverlay = overlayView

        // Ensure the Floating Bubble stays ABOVE the translation overlay so user can tap X anytime.
        bringBubbleToFront()
        setBubbleMode(BubbleMode.OVERLAY_SHOWN)
    }

    private fun dismissTranslationOverlay() {
        val overlay = translationOverlay ?: return
        translationOverlay = null
        runCatching {
            if (overlay.isAttachedToWindow) {
                windowManager.removeView(overlay)
            }
        }
        if (bubbleMode == BubbleMode.OVERLAY_SHOWN) {
            setBubbleMode(BubbleMode.READY)
        }
    }

    private fun bringBubbleToFront() {
        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
            }
            windowManager.addView(view, params)
        }
    }

    private fun setBubbleMode(mode: BubbleMode) {
        bubbleMode = mode
        bubbleView?.visibility = View.VISIBLE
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
        val view = LayoutInflater.from(this).inflate(R.layout.view_floating_bubble, null)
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
        var isDragging = false

        view.setOnTouchListener { v, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    mainHandler.removeCallbacks(idleFadeRunnable)
                    snapAnimator?.cancel()
                    v.animate().alpha(1f).setDuration(120L).start()
                    downRawX = event.rawX
                    downRawY = event.rawY
                    startX = params.x
                    startY = params.y
                    isDragging = false
                    true
                }

                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - downRawX
                    val dy = event.rawY - downRawY
                    if (!isDragging && (abs(dx) > touchSlop || abs(dy) > touchSlop)) {
                        isDragging = true
                    }
                    if (isDragging && v.isAttachedToWindow) {
                        val (curW, curH) = currentScreenSize()
                        params.x = (startX + dx.toInt()).coerceIn(
                            edgeMarginPx,
                            (curW - bubbleSizePx - edgeMarginPx).coerceAtLeast(edgeMarginPx),
                        )
                        params.y = computeClampedY(startY + dy.toInt(), curH)
                        windowManager.updateViewLayout(v, params)
                    }
                    true
                }

                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (isDragging) {
                        val (curW, curH) = currentScreenSize()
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

    private fun detachFloatingBubble() {
        val view = bubbleView ?: return
        bubbleView = null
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

    private fun buildPersistentNotification(captureReady: Boolean): Notification {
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

        val contentText = if (captureReady) {
            getString(R.string.notif_text_ready)
        } else {
            getString(R.string.notif_text)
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

        private const val EXTRA_RESULT_CODE = "extra_result_code"
        private const val EXTRA_RESULT_DATA = "extra_result_data"
        private const val EXTRA_TRIGGER_SCAN = "extra_trigger_scan"

        private const val CHANNEL_ID = "tlpack_overlay_service"
        private const val NOTIFICATION_ID = 1001
        private const val REQ_OPEN_DASHBOARD = 100
        private const val REQ_STOP_SERVICE = 101
        private const val IDLE_DIM_DELAY_MS = 2_500L
        private const val IDLE_FADE_DURATION_MS = 220L
        private const val SNAP_ANIM_DURATION_MS = 220L
        private const val BUBBLE_HIDE_CAPTURE_DELAY_MS = 75L
        private const val IDLE_ALPHA = 0.55f

        fun start(context: Context) {
            val intent = Intent(context, OverlayService::class.java).apply {
                action = ACTION_START
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun stop(context: Context) {
            val intent = Intent(context, OverlayService::class.java).apply {
                action = ACTION_STOP
            }
            context.stopService(intent)
        }

        fun notifyProjectionGranted(
            context: Context,
            resultCode: Int,
            data: Intent,
            triggerScan: Boolean,
        ) {
            val intent = Intent(context, OverlayService::class.java).apply {
                action = ACTION_PROJECTION_GRANTED
                putExtra(EXTRA_RESULT_CODE, resultCode)
                putExtra(EXTRA_RESULT_DATA, data)
                putExtra(EXTRA_TRIGGER_SCAN, triggerScan)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun notifyProjectionDenied(context: Context) {
            val intent = Intent(context, OverlayService::class.java).apply {
                action = ACTION_PROJECTION_DENIED
            }
            runCatching { context.startService(intent) }
        }
    }
}
