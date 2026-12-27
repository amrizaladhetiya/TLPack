package com.amrizaladhetiya.tlpack.service

import java.util.concurrent.CopyOnWriteArraySet

/**
 * Process-local observable state for [OverlayService] and
 * [com.amrizaladhetiya.tlpack.capture.TlpackCaptureAccessibilityService] so
 * [com.amrizaladhetiya.tlpack.MainActivity] stays synchronized in real time.
 */
object OverlayServiceState {
    @Volatile
    var isRunning: Boolean = false
        private set

    @Volatile
    var hasCaptureConsent: Boolean = false
        private set

    @Volatile
    var isAutoMangaEnabled: Boolean = false
        private set

    @Volatile
    var isAccessibilityConnected: Boolean = false
        private set

    private val listeners = CopyOnWriteArraySet<(Boolean) -> Unit>()

    fun addListener(listener: (Boolean) -> Unit) {
        listeners.add(listener)
    }

    fun removeListener(listener: (Boolean) -> Unit) {
        listeners.remove(listener)
    }

    internal fun setRunning(running: Boolean) {
        isRunning = running
        if (!running) {
            hasCaptureConsent = false
            isAutoMangaEnabled = false
        }
        notifyListeners()
    }

    internal fun setHasCaptureConsent(granted: Boolean) {
        hasCaptureConsent = granted
        notifyListeners()
    }

    internal fun setAutoMangaEnabled(enabled: Boolean) {
        isAutoMangaEnabled = enabled
        notifyListeners()
    }

    fun setAccessibilityConnected(connected: Boolean) {
        isAccessibilityConnected = connected
        notifyListeners()
    }

    private fun notifyListeners() {
        val running = isRunning
        for (listener in listeners) {
            listener(running)
        }
    }
}
