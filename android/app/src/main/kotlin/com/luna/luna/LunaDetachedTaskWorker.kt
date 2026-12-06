package com.luna.luna

import android.content.Context
import android.os.PowerManager
import androidx.work.Worker
import androidx.work.WorkerParameters

/** Executes the persisted job or joins the service that already owns it. */
internal class LunaDetachedTaskWorker(appContext: Context, params: WorkerParameters) :
    Worker(appContext, params) {
    companion object {
        const val KEY_JOB_ID = "job_id"
        private const val MAX_ATTEMPTS = 6
        private const val WAKELOCK_TIMEOUT_MS = 180_000L
    }

    override fun doWork(): Result {
        val jobId = inputData.getString(KEY_JOB_ID) ?: return Result.failure()
        val lastAttempt = runAttemptCount + 1 >= MAX_ATTEMPTS
        val wakeLock = applicationContext.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "luna:detached_worker")
        wakeLock.setReferenceCounted(false)
        wakeLock.acquire(WAKELOCK_TIMEOUT_MS)
        return try {
            when (LunaDetachedTaskCoordinator.executeOnce(
                applicationContext, jobId, ::legacyPayload, lastAttempt
            ).get()) {
                LunaDetachedTaskCoordinator.Outcome.FINISHED -> Result.success()
                LunaDetachedTaskCoordinator.Outcome.FAILED -> Result.failure()
                LunaDetachedTaskCoordinator.Outcome.RETRY -> {
                    if (lastAttempt) Result.failure() else Result.retry()
                }
            }
        } finally {
            if (wakeLock.isHeld) wakeLock.release()
        }
    }

    // WorkManager may restore requests created by an older installed version.
    private fun legacyPayload(): ByteArray? {
        inputData.getString("job_json")?.let { return it.toByteArray() }
        if (inputData.getString("mode") != "quick_reply") return null
        val cardId = inputData.getString("card_id") ?: return null
        val text = inputData.getString("user_text") ?: return null
        return LunaDetachedTaskCoordinator.quickReplyPayload(cardId, text)
    }
}
