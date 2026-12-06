package com.luna.luna

import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import androidx.core.app.ServiceCompat

internal class LunaForegroundTaskService : Service() {
    companion object {
        const val EXTRA_JOB_ID = "job_id"
        private const val WAKELOCK_TIMEOUT_MS = 175_000L
    }

    private val main = Handler(Looper.getMainLooper())
    private val inFlightTasks = mutableSetOf<String>()
    private var wakeLock: PowerManager.WakeLock? = null
    private var latestStartId = 0
    private var timedOut = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        latestStartId = startId
        val notification = LunaNotificationManager.buildForegroundTaskNotification(
            this, "正在处理消息回复..."
        )
        ServiceCompat.startForeground(
            this, LunaNotificationManager.FOREGROUND_TASK_NOTIFICATION_ID, notification,
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE
            } else {
                0
            }
        )

        val jobId = intent?.getStringExtra(EXTRA_JOB_ID)
        if (timedOut || jobId.isNullOrBlank()) {
            if (timedOut || inFlightTasks.isEmpty()) finishService()
        } else if (inFlightTasks.add(jobId)) {
            val lock = wakeLock ?: getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "luna:detached_short_service")
                .apply { setReferenceCounted(false); wakeLock = this }
            lock.acquire(WAKELOCK_TIMEOUT_MS)
            val context = applicationContext
            LunaNativeBridge.boundedDispatcher.execute {
                LunaDetachedTaskCoordinator.executeOnce(context, jobId).whenComplete { _, _ ->
                    main.post {
                        if (inFlightTasks.remove(jobId) && inFlightTasks.isEmpty() && !timedOut) {
                            finishService()
                        }
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    override fun onTimeout(startId: Int) = handleTimeout()

    override fun onTimeout(startId: Int, fgsType: Int) = handleTimeout()

    override fun onDestroy() {
        inFlightTasks.clear()
        releaseWakeLock()
        super.onDestroy()
    }

    private fun handleTimeout() {
        if (timedOut) return
        timedOut = true
        Log.i("LunaForegroundService", "shortService timed out; WorkManager recovery is already queued")
        // Release the service without clearing process-wide execution ownership.
        finishService()
    }

    private fun finishService() {
        releaseWakeLock()
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf(latestStartId)
    }

    private fun releaseWakeLock() {
        wakeLock?.let { if (it.isHeld) it.release() }
    }
}
