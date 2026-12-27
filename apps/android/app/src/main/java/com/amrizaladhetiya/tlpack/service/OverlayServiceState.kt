package com.amrizaladhetiya.tlpack.service

import java.util.concurrent.CopyOnWriteArraySet

/**
 * Process-local observable state for [OverlayService] so [com.amrizaladhetiya.tlpack.MainActivity]
 * stays synchronized with both bubble running state and active `MediaProjection` capture consent.
 */
object OverlayServiceState {
    @Volatile
    var isRunning: Boolean = false
        private set

    @Volatile
    var hasCaptureConsent: Boolean = false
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
        }
        notifyListeners()
    }

    internal fun setHasCaptureConsent(granted: Boolean) {
        hasCaptureConsent = granted
        notifyListeners()
    }

    private fun notifyListeners() {
        val running = isRunning
        for (listener in listeners) {
            listener(running)
        }
    }
}
