package com.luna.luna

import android.app.*
import android.content.Intent
import android.os.Build
import android.os.PowerManager
import androidx.core.app.NotificationCompat

/** Started only from the visible call screen. Never restart a microphone after process death. */
class LunaCallService : Service() {
    companion object {
        const val CHANNEL = "luna_voice_call"
        const val OPEN = "com.luna.luna.OPEN_CALL"
        fun openIntent(context: android.content.Context) = Intent(context, MainActivity::class.java)
            .setAction(OPEN).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        const val END = "luna.endCall"
        @Volatile var onReady: (() -> Unit)? = null
        var onEnd: (() -> Unit)? = null
    }
    private var lock: PowerManager.WakeLock? = null
    override fun onBind(intent: Intent?) = null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == END || onReady == null) {
            onEnd?.invoke(); stopSelf(); return START_NOT_STICKY
        }
        val manager = getSystemService(NotificationManager::class.java)
        val immutable = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val open = PendingIntent.getActivity(this, 0, openIntent(this), immutable)
        val end = PendingIntent.getService(this, 1, Intent(this, LunaCallService::class.java).setAction(END), immutable)
        try {
            if (Build.VERSION.SDK_INT >= 26) {
                manager.createNotificationChannel(NotificationChannel(CHANNEL, "语音通话", NotificationManager.IMPORTANCE_LOW))
                check(manager.getNotificationChannel(CHANNEL).importance != NotificationManager.IMPORTANCE_NONE)
            }
            startForeground(51024, NotificationCompat.Builder(this, CHANNEL)
                .setContentTitle("语音通话中").setSmallIcon(R.drawable.ic_luna_notification)
                .setOngoing(true).setSilent(true).setUsesChronometer(true).setContentIntent(open)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(0, "挂断", end).build())
            lock = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Luna:Call").apply { acquire(24L * 60 * 60 * 1000L + 60_000L) }
            onReady?.invoke()
        } catch (_: Exception) { onEnd?.invoke(); stopSelf() }
        return START_NOT_STICKY
    }
    override fun onDestroy() {
        onEnd?.invoke()
        lock?.let { if (it.isHeld) it.release() }
        super.onDestroy()
    }
}
