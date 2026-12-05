package com.luna.luna

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import android.os.Build
import android.util.Log
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.Data
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import java.util.concurrent.TimeUnit

internal object LunaProactiveScheduler {
    private const val TAG = "LunaProactiveScheduler"
    const val ACTION_PROACTIVE_WAKE = "com.luna.luna.ACTION_PROACTIVE_WAKE"
    const val EXTRA_CARD_ID = "card_id"
    private const val MIN_SCHEDULE_LEAD_MS = 5_000L
    private const val WORK_BACKUP_GRACE_MS = 30_000L

    fun canScheduleExactAlarms(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
        val alarmManager = context.getSystemService(AlarmManager::class.java) ?: return false
        return try {
            alarmManager.canScheduleExactAlarms()
        } catch (_: Throwable) {
            false
        }
    }

    fun syncRoleSchedule(
        context: Context,
        cardId: String,
        enabled: Boolean,
        nextWakeEpochMs: Long?
    ) {
        if (cardId.isBlank()) return
        if (!enabled || nextWakeEpochMs == null || nextWakeEpochMs <= 0L) {
            cancelRoleSchedule(context, cardId)
        } else {
            scheduleRoleWake(context, cardId, nextWakeEpochMs)
        }
    }

    fun scheduleRoleWake(context: Context, cardId: String, wakeAtMs: Long) {
        if (cardId.isBlank() || wakeAtMs <= 0L) return
        val appContext = context.applicationContext
        val nowMs = System.currentTimeMillis()
        val triggerAtMs = maxOf(wakeAtMs, nowMs + MIN_SCHEDULE_LEAD_MS)

        val alarmManager = appContext.getSystemService(AlarmManager::class.java)
        val pendingIntent = buildAlarmPendingIntent(appContext, cardId, create = true)
        if (alarmManager != null && pendingIntent != null) {
            if (canScheduleExactAlarms(appContext)) {
                try {
                    alarmManager.setExactAndAllowWhileIdle(
                        AlarmManager.RTC_WAKEUP,
                        triggerAtMs,
                        pendingIntent
                    )
                } catch (_: SecurityException) {
                    alarmManager.setAndAllowWhileIdle(
                        AlarmManager.RTC_WAKEUP,
                        triggerAtMs,
                        pendingIntent
                    )
                }
            } else {
                alarmManager.setAndAllowWhileIdle(
                    AlarmManager.RTC_WAKEUP,
                    triggerAtMs,
                    pendingIntent
                )
            }
        }

        // Per-role unique WorkManager backup with NetworkType.CONNECTED constraint.
        val backupDelayMs = maxOf(0L, triggerAtMs - nowMs) + WORK_BACKUP_GRACE_MS
        val request = OneTimeWorkRequestBuilder<LunaProactiveWorker>()
            .setInputData(Data.Builder().putString(LunaProactiveWorker.KEY_CARD_ID, cardId).build())
            .setInitialDelay(backupDelayMs, TimeUnit.MILLISECONDS)
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build()
            )
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 1, TimeUnit.MINUTES)
            .build()
        WorkManager.getInstance(appContext)
            .enqueueUniqueWork("luna_proactive_role_$cardId", ExistingWorkPolicy.REPLACE, request)
    }

    fun cancelRoleSchedule(context: Context, cardId: String) {
        if (cardId.isBlank()) return
        val appContext = context.applicationContext
        val alarmManager = appContext.getSystemService(AlarmManager::class.java)
        val existing = buildAlarmPendingIntent(appContext, cardId, create = false)
        if (alarmManager != null && existing != null) {
            alarmManager.cancel(existing)
            existing.cancel()
        }
        val wm = WorkManager.getInstance(appContext)
        wm.cancelUniqueWork("luna_proactive_role_$cardId")
        wm.cancelUniqueWork("luna_proactive_exec_$cardId")
    }

    fun enqueueImmediateRoleWork(context: Context, cardId: String) {
        if (cardId.isBlank()) return
        val appContext = context.applicationContext
        val request = OneTimeWorkRequestBuilder<LunaProactiveWorker>()
            .setInputData(Data.Builder().putString(LunaProactiveWorker.KEY_CARD_ID, cardId).build())
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build()
            )
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 1, TimeUnit.MINUTES)
            .build()
        WorkManager.getInstance(appContext)
            .enqueueUniqueWork("luna_proactive_exec_$cardId", ExistingWorkPolicy.KEEP, request)
    }

    fun syncAllSchedulesFromRust(context: Context): Boolean {
        val appContext = context.applicationContext
        return try {
            val response = LunaNativeBridge.listProactiveSchedules(appContext)
            if (!response.optBoolean("ok", false)) return false
            val schedules = response.optJSONArray("schedules") ?: return true
            for (i in 0 until schedules.length()) {
                val entry = schedules.optJSONObject(i) ?: continue
                val cardId = entry.optText("card_id")
                if (cardId.isBlank()) continue
                val enabled = entry.optBoolean("enabled", false)
                val nextWake = entry.optNullableLong("next_wake_epoch_ms")
                syncRoleSchedule(appContext, cardId, enabled, nextWake)
            }
            true
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to sync proactive schedules from Rust", t)
            false
        }
    }

    private fun buildAlarmPendingIntent(
        context: Context,
        cardId: String,
        create: Boolean
    ): PendingIntent? {
        val requestCode = LunaRoleRegistry.getOrAssignRoleIntId(context, cardId)
        val intent = Intent(context, LunaProactiveReceiver::class.java).apply {
            action = ACTION_PROACTIVE_WAKE
            data = "luna://proactive/$cardId".toUri()
            putExtra(EXTRA_CARD_ID, cardId)
        }
        val flags = if (create) {
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        } else {
            PendingIntent.FLAG_NO_CREATE or PendingIntent.FLAG_IMMUTABLE
        }
        return PendingIntent.getBroadcast(context, requestCode, intent, flags)
    }
}
