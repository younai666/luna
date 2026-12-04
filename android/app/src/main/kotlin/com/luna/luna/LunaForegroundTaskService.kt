package com.luna.luna

import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.Data
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/**
 * Android 14+ compliant `shortService` ForegroundService holding a bounded Partial WakeLock
 * while user replies, image generation, or notification quick-replies execute via Rust JNI.
 * Completely decoupled from MainActivity / FlutterEngine lifecycle (`stopWithTask="false"`).
 */
internal class LunaForegroundTaskService : Service() {
    companion object {
        private const val TAG = "LunaForegroundService"
        const val ACTION_RUN_DETACHED_JOB = "com.luna.luna.ACTION_RUN_DETACHED_JOB"
        const val ACTION_RUN_QUICK_REPLY = "com.luna.luna.ACTION_RUN_QUICK_REPLY"

        const val EXTRA_JOB_ID = "job_id"
        const val EXTRA_JOB_JSON = "job_json"
        const val EXTRA_CARD_ID = "card_id"
        const val EXTRA_DISPLAY_NAME = "display_name"
        const val EXTRA_AVATAR_PATH = "avatar_path"
        const val EXTRA_USER_TEXT = "user_text"

        private const val WAKELOCK_TAG = "luna:detached_short_service"
        private const val WAKELOCK_TIMEOUT_MS = 175_000L
    }

    private val serviceLock = Any()
    private var wakeLock: PowerManager.WakeLock? = null
    private val inFlightTasks = ConcurrentHashMap<String, Intent>()
    private var latestStartId: Int = 0

    @Volatile
    private var timedOut = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        synchronized(serviceLock) {
            latestStartId = startId
            timedOut = false
        }
        val notification = LunaNotificationManager.buildForegroundTaskNotification(
            this,
            "正在处理消息回复..."
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ServiceCompat.startForeground(
                this,
                LunaNotificationManager.FOREGROUND_TASK_NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE
            )
        } else {
            startForeground(LunaNotificationManager.FOREGROUND_TASK_NOTIFICATION_ID, notification)
        }

        val jobId = intent?.getStringExtra(EXTRA_JOB_ID)
        if (intent == null || jobId.isNullOrBlank()) {
            synchronized(serviceLock) {
                if (inFlightTasks.isEmpty()) {
                    releaseWakeLockLocked()
                    finishAndStopLocked(latestStartId)
                }
            }
            return START_NOT_STICKY
        }

        synchronized(serviceLock) {
            acquireBoundedWakeLockLocked()
            inFlightTasks[jobId] = Intent(intent)
            LunaDetachedTaskCoordinator.incrementActive()
        }

        LunaNativeBridge.boundedDispatcher.execute {
            try {
                val shouldRetryInWorkManager = when (intent.action) {
                    ACTION_RUN_DETACHED_JOB -> {
                        val jobJson = intent.getStringExtra(EXTRA_JOB_JSON)
                        if (jobJson.isNullOrBlank()) {
                            false
                        } else {
                            !LunaDetachedTaskCoordinator.executeDetachedJobBlocking(
                                applicationContext,
                                jobId,
                                jobJson
                            )
                        }
                    }

                    ACTION_RUN_QUICK_REPLY -> {
                        val cardId = intent.getStringExtra(EXTRA_CARD_ID).orEmpty()
                        val displayName = intent.getStringExtra(EXTRA_DISPLAY_NAME).orEmpty()
                        val avatarPath = intent.getStringExtra(EXTRA_AVATAR_PATH)
                        val userText = intent.getStringExtra(EXTRA_USER_TEXT).orEmpty()
                        !LunaDetachedTaskCoordinator.executeQuickReplyBlocking(
                            applicationContext,
                            jobId,
                            cardId,
                            displayName,
                            avatarPath,
                            userText
                        )
                    }

                    else -> false
                }

                if (shouldRetryInWorkManager) {
                    scheduleRetryWorker(jobId, intent)
                }
            } finally {
                synchronized(serviceLock) {
                    inFlightTasks.remove(jobId)
                    LunaDetachedTaskCoordinator.decrementActive()
                    if (inFlightTasks.isEmpty() || timedOut) {
                        releaseWakeLockLocked()
                        finishAndStopLocked(latestStartId)
                    }
                }
            }
        }

        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Intentionally do NOT stopSelf(): user replies & image generation must continue
        // uninterrupted when the user swipes the app from Recents.
        super.onTaskRemoved(rootIntent)
    }

    override fun onTimeout(startId: Int) {
        handleShortServiceTimeout(startId)
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        handleShortServiceTimeout(startId)
    }

    override fun onDestroy() {
        synchronized(serviceLock) {
            releaseWakeLockLocked()
        }
        super.onDestroy()
    }

    private fun handleShortServiceTimeout(startId: Int) {
        synchronized(serviceLock) {
            timedOut = true
            Log.w(TAG, "shortService approached OS 3-minute limit; gracefully stopping foreground state")
            for ((jobId, intent) in inFlightTasks) {
                scheduleRetryWorker(jobId, intent)
            }
            inFlightTasks.clear()
            releaseWakeLockLocked()
            finishAndStopLocked(maxOf(startId, latestStartId))
        }
    }

    private fun scheduleRetryWorker(jobId: String, intent: Intent) {
        val dataBuilder = Data.Builder().putString(LunaDetachedTaskWorker.KEY_JOB_ID, jobId)
        when (intent.action) {
            ACTION_RUN_DETACHED_JOB -> {
                dataBuilder
                    .putString(
                        LunaDetachedTaskWorker.KEY_MODE,
                        LunaDetachedTaskWorker.MODE_DETACHED_JOB
                    )
                    .putString(
                        LunaDetachedTaskWorker.KEY_JOB_JSON,
                        intent.getStringExtra(EXTRA_JOB_JSON)
                    )
            }

            ACTION_RUN_QUICK_REPLY -> {
                dataBuilder
                    .putString(
                        LunaDetachedTaskWorker.KEY_MODE,
                        LunaDetachedTaskWorker.MODE_QUICK_REPLY
                    )
                    .putString(
                        LunaDetachedTaskWorker.KEY_CARD_ID,
                        intent.getStringExtra(EXTRA_CARD_ID)
                    )
                    .putString(
                        LunaDetachedTaskWorker.KEY_DISPLAY_NAME,
                        intent.getStringExtra(EXTRA_DISPLAY_NAME)
                    )
                    .putString(
                        LunaDetachedTaskWorker.KEY_AVATAR_PATH,
                        intent.getStringExtra(EXTRA_AVATAR_PATH)
                    )
                    .putString(
                        LunaDetachedTaskWorker.KEY_USER_TEXT,
                        intent.getStringExtra(EXTRA_USER_TEXT)
                    )
            }

            else -> return
        }
        val request = OneTimeWorkRequestBuilder<LunaDetachedTaskWorker>()
            .setInputData(dataBuilder.build())
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build()
            )
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15, TimeUnit.SECONDS)
            .build()
        WorkManager.getInstance(applicationContext)
            .enqueueUniqueWork("luna_job_$jobId", ExistingWorkPolicy.KEEP, request)
    }

    private fun acquireBoundedWakeLockLocked() {
        val pm = getSystemService(PowerManager::class.java) ?: return
        val lock = wakeLock ?: pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKELOCK_TAG).apply {
            setReferenceCounted(false)
            wakeLock = this
        }
        lock.acquire(WAKELOCK_TIMEOUT_MS)
    }

    private fun releaseWakeLockLocked() {
        try {
            wakeLock?.let {
                if (it.isHeld) it.release()
            }
        } catch (_: Throwable) {
            // Already released by timeout.
        }
    }

    private fun finishAndStopLocked(startId: Int) {
        try {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        } catch (_: Throwable) {
            // Ignore.
        }
        stopSelf(startId)
    }
}
