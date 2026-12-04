package com.luna.luna

import android.app.Activity
import io.flutter.plugin.common.MethodChannel
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

internal class LunaChannelTasks(private val activity: Activity) {
    val vaultExecutor: ExecutorService = Executors.newSingleThreadExecutor()
    val mediaExecutor: ExecutorService = Executors.newSingleThreadExecutor()

    @Volatile
    var isActivityDestroyed = false

    fun close() {
        vaultExecutor.shutdownNow()
        mediaExecutor.shutdownNow()
    }

    fun executeIo(executor: ExecutorService, operation: () -> Unit) {
        if (!isActivityDestroyed && !executor.isShutdown) {
            executor.execute {
                if (!isActivityDestroyed) operation()
            }
        }
    }

    fun postSuccess(result: MethodChannel.Result, value: Any?) {
        activity.runOnUiThread {
            if (!isActivityDestroyed && !activity.isFinishing) result.success(value)
        }
    }

    fun postError(result: MethodChannel.Result, code: String, message: String) {
        activity.runOnUiThread {
            if (!isActivityDestroyed && !activity.isFinishing) result.error(code, message, null)
        }
    }

}
