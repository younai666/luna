package com.luna.luna

import android.content.ComponentCallbacks2
import android.content.Intent
import android.os.Build
import android.os.Bundle
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.android.FlutterView
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    companion object {
        private const val THEME_CHANNEL = "com.luna.luna/theme"
    }

    private val tasks = LunaChannelTasks(this)
    private val voice = LunaVoiceBridge(this, tasks)
    private val backup = LunaBackupBridge(this, tasks)
    private val media = LunaMediaBridge(this, tasks)
    private val vault = LunaVaultBridge(this, tasks, media)
    private val updates = LunaUpdateBridge(this, tasks)
    private val background = LunaBackgroundBridge(this, tasks)

    private var providerVpnObserver: ProviderVpnObserver? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            // Flutter paints focus on its controls. The Android view spans the entire screen.
            findViewById<FlutterView>(FLUTTER_VIEW_ID)?.defaultFocusHighlightEnabled = false
        }
        if (java.io.File(noBackupFilesDir, "luna-restore-failed").delete()) {
            android.widget.Toast.makeText(this, "恢复未完成，已保留原数据", android.widget.Toast.LENGTH_LONG).show()
        }
        LunaNotificationManager.ensureChannels(applicationContext)
        handleLaunchIntent(intent, isWarmLaunch = false)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleLaunchIntent(intent, isWarmLaunch = true)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        if (providerVpnObserver == null) {
            providerVpnObserver = ProviderVpnObserver(applicationContext)
        }
        updates.configure(flutterEngine)
        voice.configure(flutterEngine)
        media.configure(flutterEngine)
        backup.configure(flutterEngine)
        vault.configure(flutterEngine)
        background.configure(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, THEME_CHANNEL)
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "getSystemAccentColor" -> {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                            result.success(
                                resources.getColor(android.R.color.system_accent1_500, theme)
                            )
                        } else {
                            result.success(null)
                        }
                    }
                    else -> result.notImplemented()
                }
            }
    }

    override fun onStart() {
        super.onStart()
        LunaForegroundState.isAppInForeground = true
        voice.hideWindow()
        // Silent, zero-jank background cache hygiene on launch/foreground.
        media.scheduleSilentCacheMaintenance(vault::pruneTemporaryFiles)
    }

    override fun onResume() {
        super.onResume()
        LunaForegroundState.isAppInForeground = true
        voice.foreground()
        LunaForegroundState.activeRoleCardId?.let { activeId ->
            LunaNotificationManager.clearRoleNotification(this, activeId)
        }
        LunaForegroundState.activeGroupId?.let { groupId ->
            LunaNotificationManager.clearGroupNotification(this, groupId)
        }
    }

    override fun onStop() {
        LunaForegroundState.isAppInForeground = false
        voice.background()
        super.onStop()
        // Reclaim stale temporary images/tmp artifacts silently when backgrounded.
        media.scheduleSilentCacheMaintenance(vault::pruneTemporaryFiles)
    }

    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
        // FlutterActivity forwards the signal to the renderer and Dart image cache.
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) {
            media.scheduleSilentCacheMaintenance(vault::pruneTemporaryFiles)
        }
    }

    override fun onDestroy() {
        LunaForegroundState.isAppInForeground = false
        LunaForegroundState.activeGroupId = null
        providerVpnObserver?.close()
        providerVpnObserver = null
        tasks.isActivityDestroyed = true
        voice.close()
        background.close()
        media.interruptPicker()
        updates.close()
        media.interruptExports()
        tasks.close()
        super.onDestroy()
    }

    override fun onRequestPermissionsResult(
        requestCode: Int, permissions: Array<out String>, grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (voice.permissions(requestCode)) return
        if (requestCode == LunaBackgroundBridge.REQ_NOTIFICATION_PERMISSION) {
            background.onRequestPermissionsResult(requestCode, grantResults)
        } else {
            media.onRequestPermissionsResult(requestCode, grantResults)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        when (requestCode) {
            LunaUpdateBridge.REQ_UPDATE_PERMISSION -> updates.onActivityResult()
            LunaBackgroundBridge.REQ_BATTERY_PERMISSION -> background.onBatteryPermissionResult()
            LunaBackupBridge.OPEN, LunaBackupBridge.CREATE -> backup.onResult(requestCode, resultCode, data)
            else -> media.onActivityResult(requestCode, resultCode, data)
        }
    }

    private fun handleLaunchIntent(intent: Intent?, isWarmLaunch: Boolean) {
        if (intent?.action == LunaCallService.OPEN) {
            voice.expand()
            setIntent(Intent(Intent.ACTION_MAIN))
            return
        }
        if (intent != null && media.acceptShareIntent(intent)) {
            // The bridge owns the URI references until the destination is chosen.
            // Consuming the activity intent prevents opening the picker again on recreation.
            setIntent(Intent(Intent.ACTION_MAIN))
            return
        }
        val groupId = intent?.getStringExtra(LunaNotificationManager.EXTRA_DEEP_LINK_GROUP_ID)
            ?: intent?.data?.takeIf { it.scheme == "luna" && it.host == "group" }?.lastPathSegment
        if (!groupId.isNullOrBlank()) {
            LunaNotificationManager.clearGroupNotification(this, groupId)
            LunaForegroundState.setPendingGroupDeepLink(groupId)
            setIntent(Intent(Intent.ACTION_MAIN))
            return
        }
        val cardId = extractDeepLinkCardId(intent) ?: return
        LunaNotificationManager.clearRoleNotification(this, cardId)
        if (isWarmLaunch) {
            LunaForegroundState.notifyDeepLinkToFlutter(cardId)
        } else {
            LunaForegroundState.setPendingDeepLink(cardId)
        }
    }

    private fun extractDeepLinkCardId(intent: Intent?): String? {
        if (intent == null) return null
        val fromExtra = intent.getStringExtra(LunaNotificationManager.EXTRA_DEEP_LINK_CARD_ID)
        if (!fromExtra.isNullOrBlank()) return fromExtra
        val uri = intent.data ?: return null
        if (uri.scheme == "luna" && uri.host == "chat") {
            return uri.lastPathSegment?.takeIf { it.isNotBlank() }
        }
        return null
    }
}
