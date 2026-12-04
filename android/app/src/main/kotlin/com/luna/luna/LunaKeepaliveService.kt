package com.luna.luna

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

/**
 * Optional user-enabled keepalive service (default OFF; zero background footprint when idle).
 * Only started from foreground or when battery-optimization exemption is active.
 */
internal class LunaKeepaliveService : Service() {
    companion object {
        private const val TAG = "LunaKeepaliveService"

        fun syncState(context: Context, fromForeground: Boolean) {
            val appContext = context.applicationContext
            val enabled = LunaRoleRegistry.isEnhancedKeepaliveEnabled(appContext)
            val intent = Intent(appContext, LunaKeepaliveService::class.java)
            if (!enabled) {
                appContext.stopService(intent)
                return
            }
            if (!fromForeground && !LunaBatteryOptimizationHelper.isIgnoringBatteryOptimizations(appContext)) {
                // Follow Android 14+ / ntfy rules: never attempt illegal background FGS start.
                return
            }
            try {
                ContextCompat.startForegroundService(appContext, intent)
            } catch (e: Exception) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                    e is ForegroundServiceStartNotAllowedException
                ) {
                    Log.w(TAG, "Keepalive FGS start not allowed without exemption", e)
                } else {
                    Log.w(TAG, "Unable to start keepalive service", e)
                }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!LunaRoleRegistry.isEnhancedKeepaliveEnabled(applicationContext)) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf(startId)
            return START_NOT_STICKY
        }

        val notification = LunaNotificationManager.buildKeepaliveNotification(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ServiceCompat.startForeground(
                this,
                LunaNotificationManager.KEEPALIVE_NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            )
        } else {
            startForeground(LunaNotificationManager.KEEPALIVE_NOTIFICATION_ID, notification)
        }
        return START_STICKY
    }
}
