package com.luna.luna

import android.content.Context
import android.os.PowerManager
import androidx.work.Worker
import androidx.work.WorkerParameters

/**
 * WorkManager fallback / Direct-Boot retry worker for detached chat replies,
 * image generation, and RemoteInput quick-replies. Executes Rust directly via JNI
 * without cold-starting a Flutter engine.
 */
internal class LunaDetachedTaskWorker(
    appContext: Context,
    params: WorkerParameters
) : Worker(appContext, params) {
    companion object {
        const val KEY_MODE = "mode"
        const val MODE_DETACHED_JOB = "detached_job"
        const val MODE_QUICK_REPLY = "quick_reply"

        const val KEY_JOB_ID = "job_id"
        const val KEY_JOB_JSON = "job_json"
        const val KEY_CARD_ID = "card_id"
        const val KEY_DISPLAY_NAME = "display_name"
        const val KEY_AVATAR_PATH = "avatar_path"
        const val KEY_USER_TEXT = "user_text"

        private const val WAKELOCK_TIMEOUT_MS = 180_000L
    }

    override fun doWork(): Result {
        if (!LunaVaultAccess.isUserUnlocked(applicationContext)) {
            return Result.retry()
        }

        val mode = inputData.getString(KEY_MODE) ?: return Result.failure()
        val jobId = inputData.getString(KEY_JOB_ID) ?: return Result.failure()

        val pm = applicationContext.getSystemService(PowerManager::class.java)
        val wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "luna:detached_worker")
        wakeLock?.setReferenceCounted(false)
        wakeLock?.acquire(WAKELOCK_TIMEOUT_MS)

        LunaDetachedTaskCoordinator.incrementActive()
        return try {
            val completed = when (mode) {
                MODE_DETACHED_JOB -> {
                    val jobJson = inputData.getString(KEY_JOB_JSON) ?: return Result.failure()
                    LunaDetachedTaskCoordinator.executeDetachedJobBlocking(
                        applicationContext,
                        jobId,
                        jobJson
                    )
                }

                MODE_QUICK_REPLY -> {
                    val cardId = inputData.getString(KEY_CARD_ID) ?: return Result.failure()
                    val displayName = inputData.getString(KEY_DISPLAY_NAME).orEmpty()
                    val avatarPath = inputData.getString(KEY_AVATAR_PATH)
                    val userText = inputData.getString(KEY_USER_TEXT) ?: return Result.failure()
                    LunaDetachedTaskCoordinator.executeQuickReplyBlocking(
                        applicationContext,
                        jobId,
                        cardId,
                        displayName,
                        avatarPath,
                        userText
                    )
                }

                else -> true
            }
            if (completed) Result.success() else Result.retry()
        } finally {
            LunaDetachedTaskCoordinator.decrementActive()
            try {
                if (wakeLock?.isHeld == true) wakeLock.release()
            } catch (_: Throwable) {
                // Ignore.
            }
        }
    }
}
