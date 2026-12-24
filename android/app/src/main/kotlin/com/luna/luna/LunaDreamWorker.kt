package com.luna.luna

import android.content.Context
import android.util.Log
import androidx.work.*
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/** One deferred automatic reflection, not a periodic scan or a new model budget. */
internal class LunaDreamWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    companion object {
        private const val TAG = "LunaDream"
        private const val CARD = "card_id"
        private val running = AtomicBoolean()

        fun enabled(context: Context) = LunaRoleRegistry.isEnhancedKeepaliveEnabled(context) &&
            LunaBatteryOptimizationHelper.isIgnoringBatteryOptimizations(context)

        fun cancel(context: Context) {
            WorkManager.getInstance(context).cancelAllWorkByTag(TAG)
        }

        fun schedule(context: Context, cardId: String): Boolean {
            val plan = LunaNativeBridge.dream(context, cardId, execute = false)
            // No qualifying notes: nothing to wake up for. Local cleanup stays in Flutter.
            if (plan.isNull("delay_ms")) return true
            val delay = plan.getLong("delay_ms")
            if (delay == 0L || !enabled(context)) return false
            val work = OneTimeWorkRequest.Builder(LunaDreamWorker::class.java)
                .addTag(TAG)
                .setInputData(Data.Builder().putString(CARD, cardId).build())
                .setInitialDelay(delay, TimeUnit.MILLISECONDS)
                .setConstraints(Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .setRequiresBatteryNotLow(true).build())
                .setBackoffCriteria(BackoffPolicy.LINEAR, 15, TimeUnit.MINUTES)
                .build()
            WorkManager.getInstance(context)
                .enqueueUniqueWork("$TAG:$cardId", ExistingWorkPolicy.KEEP, work).result.get()
            return true
        }
    }

    override fun doWork(): Result {
        val card = inputData.getString(CARD) ?: return Result.failure()
        val context = applicationContext
        if (!enabled(context)) return Result.success()
        if (!LunaVaultAccess.isUserUnlocked(context) || LunaForegroundState.isAppInForeground ||
            LunaCallService.onReady != null || LunaDetachedTaskCoordinator.hasActiveTasks() ||
            !running.compareAndSet(false, true)) return Result.retry()
        return try {
            if (!isStopped) LunaNativeBridge.dream(context, card, execute = true)
            Result.success()
        } catch (_: LunaVaultLockedException) {
            Result.retry()
        } catch (error: Exception) {
            // Do not replay an ambiguous, potentially billed provider failure or log raw payloads.
            Log.w(TAG, "Deferred consolidation failed: ${error.javaClass.simpleName}")
            Result.failure()
        } finally {
            running.set(false)
        }
    }
}
