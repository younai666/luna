package com.luna.luna

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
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
    const val ACTION_GROUP_PROACTIVE_WAKE = "com.luna.luna.ACTION_GROUP_PROACTIVE_WAKE"
    const val EXTRA_CARD_ID = "card_id"
    const val EXTRA_GROUP_ID = "group_id"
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

        buildAlarmPendingIntent(appContext, cardId, create = true)?.let {
            scheduleAlarm(appContext, triggerAtMs, it)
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

    private fun scheduleAlarm(context: Context, atMs: Long, intent: PendingIntent) {
        val manager = context.getSystemService(AlarmManager::class.java) ?: return
        if (canScheduleExactAlarms(context)) {
            try {
                manager.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, intent)
                return
            } catch (_: SecurityException) {
                // Exact alarm access changed since the permission check.
            }
        }
        manager.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, intent)
    }

    // Read the canonical schedule inside the monitor so a finishing worker
    // cannot overwrite a more recent read reset, switch change, or deletion.
    @Synchronized
    fun reconcileGroupSchedule(context: Context, groupId: String) {
        val state = LunaNativeBridge.loadGroupProactiveSchedule(context, groupId)
        check(state.optBoolean("ok")) { "Unable to read the group wake schedule" }
        if (!state.optBoolean("enabled")) {
            cancelGroupWake(context, groupId, cancelRunning = true)
        } else if (!LunaProactiveWorker.isGroupRunning(groupId)) {
            val atMs = state.optNullableLong("next_step_at_ms")
                ?: state.optNullableLong("next_wake_at_ms")
            if (atMs == null) cancelGroupWake(context, groupId)
            else scheduleGroupWake(context, groupId, atMs)
        }
    }

    fun scheduleGroupWake(context: Context, groupId: String, wakeAtMs: Long) {
        val app = context.applicationContext
        val now = System.currentTimeMillis()
        val atMs = maxOf(wakeAtMs, now + MIN_SCHEDULE_LEAD_MS)
        groupAlarm(app, groupId, create = true)?.let { scheduleAlarm(app, atMs, it) }
        enqueueGroupWork(app, groupId, "backup", atMs - now + WORK_BACKUP_GRACE_MS,
            ExistingWorkPolicy.REPLACE)
    }

    fun cancelGroupWake(context: Context, groupId: String, cancelRunning: Boolean = false) {
        val app = context.applicationContext
        groupAlarm(app, groupId, create = false)?.let { intent ->
            app.getSystemService(AlarmManager::class.java)?.cancel(intent)
            intent.cancel()
        }
        val work = WorkManager.getInstance(app)
        work.cancelUniqueWork("luna_proactive_group_backup_$groupId")
        if (cancelRunning) work.cancelUniqueWork("luna_proactive_group_exec_$groupId")
    }

    fun enqueueImmediateGroupWork(context: Context, groupId: String) {
        enqueueGroupWork(context.applicationContext, groupId, "exec", 0, ExistingWorkPolicy.KEEP)
    }

    private fun enqueueGroupWork(
        context: Context, groupId: String, queue: String, delayMs: Long, policy: ExistingWorkPolicy
    ) {
        val request = OneTimeWorkRequestBuilder<LunaProactiveWorker>()
            .setInputData(Data.Builder().putString(LunaProactiveWorker.KEY_GROUP_ID, groupId).build())
            .setInitialDelay(delayMs, TimeUnit.MILLISECONDS)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 1, TimeUnit.MINUTES)
            .build()
        WorkManager.getInstance(context)
            .enqueueUniqueWork("luna_proactive_group_${queue}_$groupId", policy, request)
    }

    fun syncAllSchedulesFromRust(context: Context): Boolean {
        val appContext = context.applicationContext
        return try {
            val response = LunaNativeBridge.listProactiveSchedules(appContext)
            if (!response.optBoolean("ok", false)) return false
            val schedules = response.optJSONArray("schedules")
            for (i in 0 until (schedules?.length() ?: 0)) {
                val entry = schedules?.optJSONObject(i) ?: continue
                val cardId = entry.optText("card_id")
                if (cardId.isBlank()) continue
                val enabled = entry.optBoolean("enabled", false)
                val nextWake = entry.optNullableLong("next_wake_epoch_ms")
                syncRoleSchedule(appContext, cardId, enabled, nextWake)
            }
            val groups = response.optJSONArray("group_schedules")
            for (i in 0 until (groups?.length() ?: 0)) {
                val groupId = groups?.optJSONObject(i)?.optText("group_id").orEmpty()
                if (groupId.isNotBlank()) reconcileGroupSchedule(appContext, groupId)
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

    private fun groupAlarm(context: Context, groupId: String, create: Boolean): PendingIntent? {
        val intent = Intent(context, LunaProactiveReceiver::class.java).apply {
            action = ACTION_GROUP_PROACTIVE_WAKE
            data = Uri.Builder().scheme("luna").authority("proactive-group").appendPath(groupId).build()
            putExtra(EXTRA_GROUP_ID, groupId)
        }
        val flag = if (create) PendingIntent.FLAG_UPDATE_CURRENT else PendingIntent.FLAG_NO_CREATE
        return PendingIntent.getBroadcast(context, 0, intent, flag or PendingIntent.FLAG_IMMUTABLE)
    }
}
