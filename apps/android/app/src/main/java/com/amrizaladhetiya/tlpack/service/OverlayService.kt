package com.amrizaladhetiya.tlpack.service

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.PixelFormat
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
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import com.amrizaladhetiya.tlpack.MainActivity
import com.amrizaladhetiya.tlpack.R
import com.amrizaladhetiya.tlpack.data.TlpackPrefs
import com.amrizaladhetiya.tlpack.model.computeSnapEdgeX
import kotlin.math.abs

/**
 * Lightweight Foreground Service hosting the draggable TLPack Floating Bubble.
 *
 * Stage 1 behavior:
 * - Persistent low-importance notification with quick "Matikan" action button.
 * - Smooth free dragging across the screen with automatic edge-snap (left/right) and idle fade.
 * - Tap shows `"TLPack siap scan!"` toast (Stage 2 will hook MediaProjection + ML Kit OCR here).
 */
class OverlayService : Service() {
    private lateinit var windowManager: WindowManager
    private lateinit var prefs: TlpackPrefs

    private var bubbleView: View? = null
    private var layoutParams: WindowManager.LayoutParams? = null
    private var snapAnimator: ValueAnimator? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    private val idleFadeRunnable = Runnable {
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

    override fun onCreate() {
        super.onCreate()
        windowManager = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        prefs = TlpackPrefs(this)
        val density = resources.displayMetrics.density
        edgeMarginPx = (8 * density).toInt()
        bubbleSizePx = (56 * density).toInt()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopSelf()
            return START_NOT_STICKY
        }

        ensureNotificationChannel()
        val notification = buildPersistentNotification()
        val fgsType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
        } else {
            0
        }
        ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, fgsType)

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
        val view = bubbleView ?: return
        val params = layoutParams ?: return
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
        mainHandler.removeCallbacksAndMessages(null)
        snapAnimator?.cancel()
        snapAnimator = null
        detachFloatingBubble()
        OverlayServiceState.setRunning(false)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    @SuppressLint("ClickableViewAccessibility", "InflateParams")
    private fun attachFloatingBubble() {
        val view = LayoutInflater.from(this).inflate(R.layout.view_floating_bubble, null)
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
                        prefs.bubbleYRatio = (params.y.toFloat() / curH.coerceAtLeast(1)).coerceIn(0.05f, 0.85f)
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
        layoutParams = params
        scheduleIdleFade()
    }

    private fun detachFloatingBubble() {
        val view = bubbleView ?: return
        bubbleView = null
        layoutParams = null
        runCatching {
            if (view.isAttachedToWindow) {
                windowManager.removeView(view)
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
        Toast.makeText(this, getString(R.string.bubble_ready_toast), Toast.LENGTH_SHORT).show()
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
        mainHandler.postDelayed(idleFadeRunnable, IDLE_DIM_DELAY_MS)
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

    private fun buildPersistentNotification(): Notification {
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

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_tlpack)
            .setContentTitle(getString(R.string.notif_title))
            .setContentText(getString(R.string.notif_text))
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

        private const val CHANNEL_ID = "tlpack_overlay_service"
        private const val NOTIFICATION_ID = 1001
        private const val REQ_OPEN_DASHBOARD = 100
        private const val REQ_STOP_SERVICE = 101
        private const val IDLE_DIM_DELAY_MS = 2500L
        private const val IDLE_FADE_DURATION_MS = 220L
        private const val SNAP_ANIM_DURATION_MS = 220L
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
    }
}
