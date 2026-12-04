package com.luna.luna

import android.content.Context
import androidx.work.Worker
import androidx.work.WorkerParameters

internal class LunaBootResyncWorker(
    appContext: Context,
    params: WorkerParameters
) : Worker(appContext, params) {
    override fun doWork(): Result {
        if (!LunaVaultAccess.isUserUnlocked(applicationContext)) {
            return Result.retry()
        }
        return if (LunaProactiveScheduler.syncAllSchedulesFromRust(applicationContext)) {
            Result.success()
        } else {
            Result.retry()
        }
    }
}
