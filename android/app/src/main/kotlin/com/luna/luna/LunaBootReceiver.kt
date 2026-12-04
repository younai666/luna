package com.luna.luna

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager

internal class LunaBootReceiver : BroadcastReceiver() {
    companion object {
        private val ALLOWED_ACTIONS = setOf(
            Intent.ACTION_BOOT_COMPLETED,
            Intent.ACTION_MY_PACKAGE_REPLACED,
            Intent.ACTION_TIME_CHANGED,
            Intent.ACTION_TIMEZONE_CHANGED
        )
    }

    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        if (action !in ALLOWED_ACTIONS) return
        val appContext = context.applicationContext

        val resyncRequest = OneTimeWorkRequestBuilder<LunaBootResyncWorker>().build()
        WorkManager.getInstance(appContext)
            .enqueueUniqueWork("luna_boot_resync", ExistingWorkPolicy.REPLACE, resyncRequest)

        // Never start a ForegroundService from background unless keepalive is explicitly enabled
        // AND the app holds battery optimization exemption (Android 14+ / ntfy rule).
        if (LunaRoleRegistry.isEnhancedKeepaliveEnabled(appContext) &&
            LunaBatteryOptimizationHelper.isIgnoringBatteryOptimizations(appContext)
        ) {
            LunaKeepaliveService.syncState(appContext, fromForeground = false)
        }
    }
}
