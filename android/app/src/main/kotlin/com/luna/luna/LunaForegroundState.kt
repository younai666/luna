package com.luna.luna

import android.os.Handler
import android.os.Looper
import io.flutter.plugin.common.MethodChannel
import java.util.concurrent.atomic.AtomicReference

/**
 * Tracks whether the Flutter UI is currently in foreground, which role's chat
 * is actively open on screen (for notification suppression), pending deep-links,
 * and live event forwarding to the attached Flutter engine.
 */
internal object LunaForegroundState {
    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    var isAppInForeground: Boolean = false

    @Volatile
    var activeRoleCardId: String? = null

    private val pendingDeepLinkCardId = AtomicReference<String?>(null)

    @Volatile
    private var backgroundChannel: MethodChannel? = null

    fun attachChannel(channel: MethodChannel?) {
        backgroundChannel = channel
    }

    fun isViewingRole(cardId: String): Boolean =
        isAppInForeground && !cardId.isBlank() && activeRoleCardId == cardId

    fun setPendingDeepLink(cardId: String?) {
        if (!cardId.isNullOrBlank()) {
            pendingDeepLinkCardId.set(cardId)
        }
    }

    fun consumePendingDeepLink(): String? = pendingDeepLinkCardId.getAndSet(null)

    fun notifyDeepLinkToFlutter(cardId: String): Boolean {
        val channel = backgroundChannel
        if (channel == null) {
            setPendingDeepLink(cardId)
            return false
        }
        mainHandler.post {
            val activeChannel = backgroundChannel
            if (activeChannel != null) {
                try {
                    activeChannel.invokeMethod("onNotificationDeepLink", cardId)
                } catch (_: Throwable) {
                    setPendingDeepLink(cardId)
                }
            } else {
                setPendingDeepLink(cardId)
            }
        }
        return true
    }

    fun emitDetachedJobUpdated(payload: Map<String, Any?>) {
        val channel = backgroundChannel ?: return
        mainHandler.post {
            try {
                backgroundChannel?.invokeMethod("onDetachedJobUpdated", payload)
            } catch (_: Throwable) {
                // Flutter engine detached mid-dispatch; state remains durable in SQLite inbox.
            }
        }
    }
}
