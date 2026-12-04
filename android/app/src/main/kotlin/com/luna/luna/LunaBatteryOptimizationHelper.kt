package com.luna.luna

import android.annotation.SuppressLint
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import java.util.Locale

internal object LunaBatteryOptimizationHelper {
    fun isIgnoringBatteryOptimizations(context: Context): Boolean {
        val pm = context.getSystemService(PowerManager::class.java) ?: return false
        return try {
            pm.isIgnoringBatteryOptimizations(context.packageName)
        } catch (_: Throwable) {
            false
        }
    }

    fun detectRomFamily(): String {
        val manufacturer = Build.MANUFACTURER.lowercase(Locale.ROOT)
        val brand = Build.BRAND.lowercase(Locale.ROOT)
        val combined = "$manufacturer $brand"
        return when {
            "xiaomi" in combined || "redmi" in combined || "poco" in combined ||
                hasSystemProperty("ro.miui.ui.version.name") -> "xiaomi"
            "huawei" in combined || "honor" in combined ||
                hasSystemProperty("ro.build.version.emui") ||
                hasSystemProperty("ro.build.version.magic") -> "huawei"
            "oppo" in combined || "realme" in combined || "oneplus" in combined ||
                hasSystemProperty("ro.build.version.oplusrom") ||
                hasSystemProperty("ro.build.version.colorosversion") -> "oppo"
            "vivo" in combined || "iqoo" in combined ||
                hasSystemProperty("ro.vivo.os.version") -> "vivo"
            "samsung" in combined -> "samsung"
            else -> "stock"
        }
    }

    fun getGuideInfo(context: Context): Map<String, Any> {
        val family = detectRomFamily()
        val ignoring = isIgnoringBatteryOptimizations(context)
        val hasOemScreen = resolveFirstLaunchableIntent(context, oemCandidateIntents(context, family)) != null
        return mapOf(
            "romFamily" to family,
            "manufacturer" to Build.MANUFACTURER,
            "brand" to Build.BRAND,
            "isIgnoringBattery" to ignoring,
            "hasOemAutostartScreen" to hasOemScreen
        )
    }

    @SuppressLint("BatteryLife")
    fun requestIgnoreBatteryOptimizations(context: Context): Boolean {
        val packageUri = Uri.parse("package:${context.packageName}")
        val requestIntent = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, packageUri)
        if (tryStartActivity(context, requestIntent)) return true
        val listIntent = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
        if (tryStartActivity(context, listIntent)) return true
        return openAppDetailsSettings(context)
    }

    fun openRomBatterySettings(context: Context): Boolean {
        val family = detectRomFamily()
        val oemIntent = resolveFirstLaunchableIntent(context, oemCandidateIntents(context, family))
        if (oemIntent != null && tryStartActivity(context, oemIntent)) {
            return true
        }
        return requestIgnoreBatteryOptimizations(context)
    }

    private fun oemCandidateIntents(context: Context, family: String): List<Intent> {
        val pkg = context.packageName
        val appLabel = context.applicationInfo.loadLabel(context.packageManager).toString()
        return when (family) {
            "xiaomi" -> listOf(
                Intent().setComponent(
                    ComponentName(
                        "com.miui.powerkeeper",
                        "com.miui.powerkeeper.ui.HiddenAppsConfigActivity"
                    )
                ).putExtra("package_name", pkg).putExtra("package_label", appLabel),
                Intent().setComponent(
                    ComponentName(
                        "com.miui.securitycenter",
                        "com.miui.permcenter.autostart.AutoStartManagementActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.miui.securitycenter",
                        "com.miui.securitycenter.ui.AutoStartManagementActivity"
                    )
                )
            )

            "huawei" -> listOf(
                Intent().setComponent(
                    ComponentName(
                        "com.huawei.systemmanager",
                        "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.huawei.systemmanager",
                        "com.huawei.systemmanager.optimize.process.ProtectActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.hihonor.systemmanager",
                        "com.hihonor.systemmanager.startupmgr.ui.StartupNormalAppListActivity"
                    )
                )
            )

            "oppo" -> listOf(
                Intent().setComponent(
                    ComponentName(
                        "com.coloros.safecenter",
                        "com.coloros.safecenter.permission.startup.StartupAppListActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.oplus.battery",
                        "com.oplus.powermanager.fuelgaue.PowerUsageModelActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.coloros.oppoguardelf",
                        "com.coloros.powermanager.fuelgaue.PowerUsageModelActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.oppo.safe",
                        "com.oppo.safe.permission.startup.StartupAppListActivity"
                    )
                )
            )

            "vivo" -> listOf(
                Intent().setComponent(
                    ComponentName(
                        "com.iqoo.secure",
                        "com.iqoo.secure.ui.phoneoptimize.BgStartUpManager"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.vivo.permissionmanager",
                        "com.vivo.permissionmanager.activity.BgStartUpManagerActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.iqoo.secure",
                        "com.iqoo.secure.ui.phoneoptimize.AddWhiteListActivity"
                    )
                )
            )

            "samsung" -> listOf(
                Intent().setComponent(
                    ComponentName(
                        "com.samsung.android.lool",
                        "com.samsung.android.sm.battery.ui.BatteryActivity"
                    )
                ),
                Intent().setComponent(
                    ComponentName(
                        "com.samsung.android.lool",
                        "com.samsung.android.sm.ui.battery.BatteryActivity"
                    )
                )
            )

            else -> emptyList()
        }
    }

    private fun resolveFirstLaunchableIntent(context: Context, candidates: List<Intent>): Intent? {
        val pm = context.packageManager
        for (intent in candidates) {
            val resolved = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.resolveActivity(intent, PackageManager.ResolveInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.resolveActivity(intent, 0)
            }
            if (resolved != null) return intent
        }
        return null
    }

    private fun openAppDetailsSettings(context: Context): Boolean {
        val intent = Intent(
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            Uri.parse("package:${context.packageName}")
        )
        return tryStartActivity(context, intent)
    }

    private fun tryStartActivity(context: Context, intent: Intent): Boolean {
        return try {
            if (context !is android.app.Activity) {
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(intent)
            true
        } catch (_: Throwable) {
            false
        }
    }

    @SuppressLint("PrivateApi")
    private fun hasSystemProperty(key: String): Boolean {
        return try {
            val clazz = Class.forName("android.os.SystemProperties")
            val get = clazz.getMethod("get", String::class.java)
            val value = get.invoke(null, key) as? String
            value != null && value.isNotBlank()
        } catch (_: Throwable) {
            false
        }
    }
}
