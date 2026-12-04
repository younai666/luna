package com.luna.luna

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.ActivityCompat
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

internal class LunaBackgroundBridge(
    private val activity: Activity,
    private val tasks: LunaChannelTasks
) {
    companion object {
        private const val BACKGROUND_CHANNEL = "com.luna.luna/background"
        const val REQ_NOTIFICATION_PERMISSION = 4201
    }

    private var channel: MethodChannel? = null
    private var pendingNotificationPermissionResult: MethodChannel.Result? = null

    fun configure(flutterEngine: FlutterEngine) {
        val methodChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            BACKGROUND_CHANNEL
        )
        channel = methodChannel
        LunaForegroundState.attachChannel(methodChannel)

        methodChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "setActiveForegroundRole" -> {
                    val cardId = call.arguments as? String
                        ?: call.argument<String>("cardId")
                    LunaForegroundState.activeRoleCardId = cardId?.takeIf { it.isNotBlank() }
                    val activeId = LunaForegroundState.activeRoleCardId
                    if (activeId != null) {
                        LunaNotificationManager.clearRoleNotification(activity, activeId)
                    }
                    result.success(true)
                }

                "clearRoleNotification" -> {
                    val cardId = (call.arguments as? String) ?: call.argument<String>("cardId")
                    if (!cardId.isNullOrBlank()) {
                        LunaNotificationManager.clearRoleNotification(activity, cardId)
                    }
                    result.success(true)
                }

                "consumeInitialDeepLink" -> {
                    result.success(LunaForegroundState.consumePendingDeepLink())
                }

                "submitDetachedJob" -> {
                    val jobJson = (call.arguments as? String) ?: call.argument<String>("jobJson")
                    if (jobJson.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing detached job JSON.", null)
                        return@setMethodCallHandler
                    }
                    try {
                        val submitted = LunaDetachedTaskCoordinator.submitDetachedJob(activity, jobJson)
                        result.success(submitted)
                    } catch (e: Exception) {
                        result.error("JOB_SUBMIT_FAILED", e.message ?: "Failed to submit job.", null)
                    }
                }

                "getDetachedJobStatus" -> {
                    val jobId = (call.arguments as? String) ?: call.argument<String>("jobId")
                    if (jobId.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing jobId.", null)
                        return@setMethodCallHandler
                    }
                    tasks.executeIo(tasks.vaultExecutor) {
                        try {
                            val status = LunaDetachedTaskCoordinator.getJobStatusMap(activity, jobId)
                            tasks.postSuccess(result, status)
                        } catch (e: Exception) {
                            tasks.postError(result, "JOB_STATUS_FAILED", e.message ?: "Failed to read job status.")
                        }
                    }
                }

                "listActiveDetachedJobs" -> {
                    tasks.executeIo(tasks.vaultExecutor) {
                        try {
                            val active = LunaDetachedTaskCoordinator.listActiveJobs(activity)
                            tasks.postSuccess(result, active)
                        } catch (e: Exception) {
                            tasks.postError(result, "JOB_LIST_FAILED", e.message ?: "Failed to list active jobs.")
                        }
                    }
                }

                "syncProactiveSchedule" -> {
                    val cardId = call.argument<String>("cardId")
                    val enabled = call.argument<Boolean>("enabled") ?: false
                    val nextWakeRaw = call.argument<Number>("nextWakeEpochMs")?.toLong()
                    if (cardId.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing cardId.", null)
                        return@setMethodCallHandler
                    }
                    LunaProactiveScheduler.syncRoleSchedule(activity, cardId, enabled, nextWakeRaw)
                    result.success(true)
                }

                "syncAllProactiveSchedules" -> {
                    tasks.executeIo(tasks.vaultExecutor) {
                        val ok = LunaProactiveScheduler.syncAllSchedulesFromRust(activity)
                        tasks.postSuccess(result, ok)
                    }
                }

                "getNotificationPermissionStatus" -> {
                    val granted = LunaNotificationManager.hasNotificationPermission(activity)
                    val canRequest = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !granted
                    val rationale = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        ActivityCompat.shouldShowRequestPermissionRationale(
                            activity,
                            Manifest.permission.POST_NOTIFICATIONS
                        )
                    } else {
                        false
                    }
                    result.success(
                        mapOf(
                            "granted" to granted,
                            "canRequest" to canRequest,
                            "shouldShowRationale" to rationale
                        )
                    )
                }

                "requestNotificationPermission" -> {
                    if (LunaNotificationManager.hasNotificationPermission(activity)) {
                        result.success(true)
                        return@setMethodCallHandler
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        if (pendingNotificationPermissionResult != null) {
                            result.error("PERMISSION_IN_FLIGHT", "Notification permission prompt already active.", null)
                            return@setMethodCallHandler
                        }
                        pendingNotificationPermissionResult = result
                        ActivityCompat.requestPermissions(
                            activity,
                            arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                            REQ_NOTIFICATION_PERMISSION
                        )
                    } else {
                        openAppNotificationSettings()
                        result.success(LunaNotificationManager.hasNotificationPermission(activity))
                    }
                }

                "openNotificationSettings" -> {
                    result.success(openAppNotificationSettings())
                }

                "getExactAlarmPermissionStatus" -> {
                    result.success(LunaProactiveScheduler.canScheduleExactAlarms(activity))
                }

                "openExactAlarmSettings" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                        val opened = try {
                            activity.startActivity(
                                Intent(
                                    Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM,
                                    Uri.parse("package:${activity.packageName}")
                                )
                            )
                            true
                        } catch (_: Throwable) {
                            false
                        }
                        result.success(opened)
                    } else {
                        result.success(true)
                    }
                }

                "isIgnoringBatteryOptimizations" -> {
                    result.success(LunaBatteryOptimizationHelper.isIgnoringBatteryOptimizations(activity))
                }

                "requestIgnoreBatteryOptimizations" -> {
                    result.success(LunaBatteryOptimizationHelper.requestIgnoreBatteryOptimizations(activity))
                }

                "getBatteryOptimizationGuideInfo" -> {
                    result.success(LunaBatteryOptimizationHelper.getGuideInfo(activity))
                }

                "openRomBatterySettings" -> {
                    result.success(LunaBatteryOptimizationHelper.openRomBatterySettings(activity))
                }

                "isEnhancedKeepaliveEnabled" -> {
                    result.success(LunaRoleRegistry.isEnhancedKeepaliveEnabled(activity))
                }

                "setEnhancedKeepaliveEnabled" -> {
                    val enabled = (call.arguments as? Boolean)
                        ?: call.argument<Boolean>("enabled")
                        ?: false
                    LunaRoleRegistry.setEnhancedKeepaliveEnabled(activity, enabled)
                    LunaKeepaliveService.syncState(activity, fromForeground = true)
                    result.success(true)
                }

                else -> result.notImplemented()
            }
        }
    }

    fun onRequestPermissionsResult(requestCode: Int, grantResults: IntArray) {
        if (requestCode != REQ_NOTIFICATION_PERMISSION) return
        val callback = pendingNotificationPermissionResult ?: return
        pendingNotificationPermissionResult = null
        val granted = grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED ||
            LunaNotificationManager.hasNotificationPermission(activity)
        callback.success(granted)
    }

    fun close() {
        LunaForegroundState.attachChannel(null)
        channel?.setMethodCallHandler(null)
        channel = null
        pendingNotificationPermissionResult?.let { callback ->
            pendingNotificationPermissionResult = null
            callback.success(LunaNotificationManager.hasNotificationPermission(activity))
        }
    }

    private fun openAppNotificationSettings(): Boolean {
        return try {
            val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                    putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                }
            } else {
                Intent(
                    Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.parse("package:${activity.packageName}")
                )
            }
            activity.startActivity(intent)
            true
        } catch (_: Throwable) {
            false
        }
    }
}
