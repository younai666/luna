package com.luna.luna

import android.content.ComponentCallbacks2
import android.content.Intent
import android.os.Build
import android.os.Bundle
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.android.FlutterView
import io.flutter.embedding.engine.FlutterEngine

class MainActivity : FlutterActivity() {
    private val tasks = LunaChannelTasks(this)
    private val media = LunaMediaBridge(this, tasks)
    private val vault = LunaVaultBridge(this, tasks, media)
    private val updates = LunaUpdateBridge(this, tasks)

    private var providerVpnObserver: ProviderVpnObserver? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            // Flutter paints focus on its controls. The Android view spans the entire screen.
            findViewById<FlutterView>(FLUTTER_VIEW_ID)?.defaultFocusHighlightEnabled = false
        }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        if (providerVpnObserver == null) {
            providerVpnObserver = ProviderVpnObserver(applicationContext)
        }
        updates.configure(flutterEngine)
        media.configure(flutterEngine)
        vault.configure(flutterEngine)
    }

    override fun onStart() {
        super.onStart()
        // Silent, zero-jank background cache hygiene on launch/foreground.
        media.scheduleSilentCacheMaintenance(vault::pruneTemporaryFiles)
    }

    override fun onStop() {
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
        providerVpnObserver?.close()
        providerVpnObserver = null
        tasks.isActivityDestroyed = true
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
        media.onRequestPermissionsResult(requestCode, grantResults)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == LunaUpdateBridge.REQ_UPDATE_PERMISSION) {
            updates.onActivityResult()
        } else {
            media.onActivityResult(requestCode, resultCode, data)
        }
    }
}
