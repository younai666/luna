package com.luna.luna

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings

internal object LunaBatteryOptimizationHelper {
    fun isIgnoringBatteryOptimizations(context: Context): Boolean = try {
        context.getSystemService(PowerManager::class.java)
            ?.isIgnoringBatteryOptimizations(context.packageName) == true
    } catch (_: RuntimeException) {
        false
    }

    @SuppressLint("BatteryLife")
    fun requestIgnoreBatteryOptimizations(activity: Activity, requestCode: Int): Boolean =
        openSettings(activity, Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, requestCode)

    fun openAppDetailsSettings(activity: Activity): Boolean =
        openSettings(activity, Settings.ACTION_APPLICATION_DETAILS_SETTINGS)

    @Suppress("DEPRECATION")
    private fun openSettings(activity: Activity, action: String, requestCode: Int? = null): Boolean =
        try {
            val intent = Intent(action, Uri.fromParts("package", activity.packageName, null))
            if (requestCode == null) {
                activity.startActivity(intent)
            } else {
                activity.startActivityForResult(intent, requestCode)
            }
            true
        } catch (_: RuntimeException) {
            false
        }
}
