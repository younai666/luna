package com.luna.luna

import android.os.Handler
import android.os.Looper
import io.flutter.plugin.common.MethodChannel
import java.util.concurrent.atomic.AtomicReference

/**
 * Tracks the visible app for notification ownership, the open role for
 * notification clearing, and callbacks to the attached Flutter engine.
 */
internal object LunaForegroundState {
    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    var isAppInForeground: Boolean = false

    @Volatile
    var activeRoleCardId: String? = null

    @Volatile
    var activeGroupId: String? = null

    private val pendingDeepLinkCardId = AtomicReference<String?>(null)
    private val pendingDeepLinkGroupId = AtomicReference<String?>(null)

    @Volatile
    private var backgroundChannel: MethodChannel? = null

    fun attachChannel(channel: MethodChannel?) {
        backgroundChannel = channel
    }

    fun setPendingDeepLink(cardId: String?) {
        if (!cardId.isNullOrBlank()) {
            pendingDeepLinkCardId.set(cardId)
        }
    }

    fun consumePendingDeepLink(): String? = pendingDeepLinkCardId.getAndSet(null)

    fun setPendingGroupDeepLink(groupId: String) {
        pendingDeepLinkGroupId.set(groupId)
        mainHandler.post {
            backgroundChannel?.invokeMethod("onGroupNotificationDeepLink", null)
        }
    }

    fun consumePendingGroupDeepLink(): String? = pendingDeepLinkGroupId.getAndSet(null)

    fun emitGroupProactiveUpdated(groupId: String) {
        mainHandler.post {
            backgroundChannel?.invokeMethod("onGroupProactiveUpdated", groupId)
        }
    }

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
