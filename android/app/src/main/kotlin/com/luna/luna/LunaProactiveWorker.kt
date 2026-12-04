package com.luna.luna

import android.content.Context
import android.os.PowerManager
import android.util.Log
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.Callable

internal class LunaProactiveWorker(
    appContext: Context,
    params: WorkerParameters
) : Worker(appContext, params) {
    companion object {
        private const val TAG = "LunaProactiveWorker"
        const val KEY_CARD_ID = "card_id"
        private const val WAKELOCK_TIMEOUT_MS = 120_000L
    }

    override fun doWork(): Result {
        val cardId = inputData.getString(KEY_CARD_ID)
        if (cardId.isNullOrBlank()) return Result.failure()

        if (!LunaVaultAccess.isUserUnlocked(applicationContext)) {
            return Result.retry()
        }

        val pm = applicationContext.getSystemService(PowerManager::class.java)
        val wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "luna:proactive_$cardId")
        wakeLock?.setReferenceCounted(false)
        wakeLock?.acquire(WAKELOCK_TIMEOUT_MS)

        return try {
            val future = LunaNativeBridge.boundedDispatcher.submit(
                Callable {
                    LunaNativeBridge.executeProactiveTick(applicationContext, cardId)
                }
            )
            val response = future.get()
            val ok = response.optBoolean("ok", false)
            val action = response.optText("action", if (ok) "skip" else "error")

            if (action == "sent") {
                val eventId = response.optText("event_id").takeIf { it.isNotBlank() }
                val displayName = response.optText("display_name", "Luna").ifBlank { "Luna" }
                val avatarPath = response.optText("avatar_path").takeIf { it.isNotBlank() }
                val bubbles = LunaDetachedTaskCoordinator.extractStringArray(
                    response.optJSONArray("bubbles")
                )

                LunaForegroundState.emitDetachedJobUpdated(
                    mapOf(
                        "jobId" to "proactive_${eventId ?: System.currentTimeMillis()}",
                        "cardId" to cardId,
                        "kind" to "proactive",
                        "eventId" to eventId,
                        "status" to "completed",
                        "ok" to true
                    )
                )

                if (!LunaForegroundState.isViewingRole(cardId) && bubbles.isNotEmpty()) {
                    LunaNotificationManager.deliverRoleBubbles(
                        context = applicationContext,
                        cardId = cardId,
                        displayName = displayName,
                        avatarPath = avatarPath,
                        bubbles = bubbles,
                        hasImage = false,
                        alertFirst = true
                    )
                }
            }

            val nextWake = response.optNullableLong("next_wake_epoch_ms")
            if (nextWake != null) {
                LunaProactiveScheduler.scheduleRoleWake(applicationContext, cardId, nextWake)
            } else if (!response.optBoolean("enabled", true)) {
                LunaProactiveScheduler.cancelRoleSchedule(applicationContext, cardId)
            }

            if (!ok && action == "error") {
                val err = response.optText("error_message")
                Log.w(TAG, "Proactive tick returned error for $cardId: $err")
            }
            Result.success()
        } catch (locked: LunaVaultLockedException) {
            Log.i(TAG, "Vault locked (Direct Boot); deferring proactive tick for $cardId", locked)
            Result.retry()
        } catch (t: Throwable) {
            if (t.cause is LunaVaultLockedException) {
                Log.i(TAG, "Vault locked (Direct Boot); deferring proactive tick for $cardId", t.cause)
                return Result.retry()
            }
            Log.e(TAG, "Proactive tick failed for $cardId", t)
            Result.retry()
        } finally {
            try {
                if (wakeLock?.isHeld == true) wakeLock.release()
            } catch (_: Throwable) {
                // Ignore.
            }
        }
    }
}
