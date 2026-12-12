package com.luna.luna

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File

// Install before content providers, background jobs or Flutter can open SQLite.
class LunaApplication : Application() {
    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(base)
        val vault = base.noBackupFilesDir
        val pending = File(vault, "luna-pending")
        if (pending.exists()) LunaRestore.install(base.filesDir, pending)
        File(vault, "luna-transfer").deleteRecursively()
    }
}

internal class LunaBackupBridge(private val activity: Activity, private val tasks: LunaChannelTasks) {
    companion object {
        const val OPEN = 4121
        const val CREATE = 4122
    }
    private val staging get() = File(activity.noBackupFilesDir, "luna-transfer")
    private var picker: MethodChannel.Result? = null

    @Suppress("DEPRECATION")
    fun configure(engine: FlutterEngine) {
        MethodChannel(engine.dartExecutor.binaryMessenger, "com.luna.luna/backup").setMethodCallHandler { call, result ->
            when (call.method) {
                "open", "create" -> {
                    if (picker != null) return@setMethodCallHandler result.error("busy", "正在选择文件", null)
                    val create = call.method == "create"
                    val intent = Intent(if (create) Intent.ACTION_CREATE_DOCUMENT else Intent.ACTION_OPEN_DOCUMENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = if (create) "application/octet-stream" else "*/*"
                        if (create) putExtra(Intent.EXTRA_TITLE, "Luna-${System.currentTimeMillis()}.luna")
                    }
                    try {
                        picker = result
                        activity.startActivityForResult(intent, if (create) CREATE else OPEN)
                    } catch (e: Exception) {
                        picker = null
                        result.error("picker", "无法打开文件选择器", null)
                    }
                }
                "discard" -> tasks.executeIo(tasks.mediaExecutor) {
                    if (staging.deleteRecursively()) tasks.postSuccess(result, null)
                    else tasks.postError(result, "cleanup", "未能清理临时文件")
                }
                "install" -> {
                    val ready = File(staging, "prepared")
                    val pending = File(activity.noBackupFilesDir, "luna-pending")
                    if (!ready.isDirectory || pending.exists() || !ready.renameTo(pending)) {
                        result.error("restore", "无法准备恢复", null)
                    } else {
                        // User has explicitly confirmed replacement and app exit.
                        activity.finishAndRemoveTask()
                        android.os.Process.killProcess(android.os.Process.myPid())
                    }
                }
                else -> result.notImplemented()
            }
        }
    }

    fun onResult(request: Int, code: Int, data: Intent?) {
        val result = picker ?: return
        picker = null
        val uri = data?.data
        if (code != Activity.RESULT_OK || uri == null) return result.success(false)
        tasks.executeIo(tasks.mediaExecutor) {
            try {
                val file = File(staging, "backup.luna")
                val resolver = activity.contentResolver
                if (request == OPEN) {
                    staging.mkdirs()
                    requireNotNull(resolver.openInputStream(uri)).use { input ->
                        file.outputStream().use { input.copyTo(it) }
                    }
                } else {
                    file.inputStream().use { input ->
                        requireNotNull(resolver.openOutputStream(uri, "wt")).use { input.copyTo(it) }
                    }
                }
                tasks.postSuccess(result, true)
            } catch (e: Exception) {
                tasks.postError(result, "io", "无法读写备份文件")
            }
        }
    }
}
