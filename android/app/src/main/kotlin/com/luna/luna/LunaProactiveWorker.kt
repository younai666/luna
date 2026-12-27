package com.luna.luna

import android.content.Context
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.Callable
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

internal class LunaProactiveWorker(
    appContext: Context,
    params: WorkerParameters
) : Worker(appContext, params) {
    companion object {
        private const val TAG = "LunaProactiveWorker"
        const val KEY_CARD_ID = "card_id"
        const val KEY_GROUP_ID = "group_id"
        private const val WAKELOCK_TIMEOUT_MS = 120_000L
        private const val GROUP_WORK_BUDGET_MS = 105_000L
        private val runningGroups = ConcurrentHashMap.newKeySet<String>()

        fun isGroupRunning(groupId: String): Boolean = runningGroups.contains(groupId)
    }

    override fun doWork(): Result {
        val cardId = inputData.getString(KEY_CARD_ID)
        val groupId = inputData.getString(KEY_GROUP_ID)
        if (cardId.isNullOrBlank() == groupId.isNullOrBlank()) return Result.failure()

        if (!LunaVaultAccess.isUserUnlocked(applicationContext)) {
            return Result.retry()
        }
        if (groupId != null && groupId.isNotBlank()) return doGroupWork(groupId)
        return doRoleWork(checkNotNull(cardId))
    }

    private fun doRoleWork(cardId: String): Result {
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
            val response = try {
                future.get(WAKELOCK_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            } catch (timeout: java.util.concurrent.TimeoutException) {
                future.cancel(true)
                Log.w(TAG, "Proactive tick timed out for $cardId", timeout)
                return Result.retry()
            }
            val ok = response.optBoolean("ok", false)
            val action = response.optText("action", if (ok) "skip" else "error")

            if (action == "sent") {
                val eventId = response.optText("event_id").takeIf { it.isNotBlank() }
                val displayName = response.optText("display_name", "Luna").ifBlank { "Luna" }
                val avatarPath = response.optText("avatar_path").takeIf { it.isNotBlank() }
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

                LunaNotificationManager.deliverRoleBubbles(
                    applicationContext, cardId, displayName, avatarPath, response
                ).join()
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

    private fun doGroupWork(groupId: String): Result {
        if (!runningGroups.add(groupId)) return Result.retry()
        val context = applicationContext
        val pm = context.getSystemService(PowerManager::class.java)
        val wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "luna:group_proactive")
        val finishBy = SystemClock.elapsedRealtime() + GROUP_WORK_BUDGET_MS
        try {
            wakeLock?.setReferenceCounted(false)
            wakeLock?.acquire(WAKELOCK_TIMEOUT_MS)
            var waveId = ""
            var stepAt = 0L
            while (!isStopped) {
                val waitMs = (stepAt - System.currentTimeMillis()).coerceAtLeast(0)
                if (waitMs + SystemClock.elapsedRealtime() >= finishBy) break
                if (waitMs > 0) Thread.sleep(waitMs)
                if (isStopped) break
                val timeLeft = finishBy - SystemClock.elapsedRealtime()
                if (timeLeft <= 0) break
                val future = LunaNativeBridge.boundedDispatcher.submit(Callable {
                    LunaNativeBridge.executeGroupProactiveTick(context, groupId, waveId)
                })
                val response = try {
                    future.get(timeLeft, TimeUnit.MILLISECONDS)
                } finally {
                    if (!future.isDone) future.cancel(true)
                }
                if (!response.optBoolean("ok")) {
                    Log.w(TAG, "Group proactive tick failed for $groupId")
                    return Result.retry()
                }
                LunaForegroundState.emitGroupProactiveUpdated(groupId)
                if (response.optBoolean("notification_worthy")) {
                    LunaNotificationManager.deliverGroupMessage(context, groupId, response).join()
                }
                stepAt = response.optNullableLong("next_step_at_ms") ?: break
                waveId = response.optText("wave_id")
                if (waveId.isBlank()) break
            }
        } catch (error: InterruptedException) {
            Thread.currentThread().interrupt()
            return Result.retry()
        } catch (error: Exception) {
            Log.w(TAG, "Group proactive worker failed for $groupId", error)
            return Result.retry()
        } finally {
            if (wakeLock?.isHeld == true) wakeLock.release()
            runningGroups.remove(groupId)
        }
        return try {
            LunaProactiveScheduler.reconcileGroupSchedule(context, groupId)
            Result.success()
        } catch (error: Exception) {
            Log.w(TAG, "Group proactive reschedule failed for $groupId", error)
            Result.retry()
        }
    }
}
