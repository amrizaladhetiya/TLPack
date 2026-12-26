package com.amrizaladhetiya.tlpack.service

import java.util.concurrent.CopyOnWriteArraySet

/**
 * Process-local observable running state for [OverlayService] so [com.amrizaladhetiya.tlpack.MainActivity]
 * stays instantly synchronized when the user stops the bubble from the persistent notification.
 */
object OverlayServiceState {
    @Volatile
    var isRunning: Boolean = false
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
        for (listener in listeners) {
            listener(running)
        }
    }
}
