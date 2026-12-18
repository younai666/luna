package com.luna.luna

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.net.toUri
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
        const val REQ_BATTERY_PERMISSION = 4202
    }

    private var channel: MethodChannel? = null
    private var pendingNotificationPermissionResult: MethodChannel.Result? = null
    private var pendingBatteryPermissionResult: MethodChannel.Result? = null

    fun configure(flutterEngine: FlutterEngine) {
        val methodChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            BACKGROUND_CHANNEL
        )
        channel = methodChannel
        LunaForegroundState.attachChannel(methodChannel)
        val appContext = activity.applicationContext
        LunaDetachedTaskCoordinator.submissionExecutor.execute {
            LunaDetachedTaskCoordinator.recoverPersistedJobs(appContext)
        }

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

                "trimRoleNotificationDelivery" -> {
                    val eventId = call.argument<String>("eventId")
                    val keepThrough = call.argument<Number>("keepThroughMs")?.toLong()
                    if (eventId.isNullOrBlank() || keepThrough == null) {
                        result.error("INVALID_ARGS", "Missing eventId or keepThroughMs.", null)
                        return@setMethodCallHandler
                    }
                    LunaNotificationManager.trimRoleDelivery(eventId, keepThrough)
                    result.success(null)
                }

                "consumeInitialDeepLink" -> {
                    result.success(LunaForegroundState.consumePendingDeepLink())
                }

                "setActiveForegroundGroup" -> {
                    val groupId = (call.arguments as? String)?.takeIf { it.isNotBlank() }
                    LunaForegroundState.activeGroupId = groupId
                    if (groupId != null) LunaNotificationManager.clearGroupNotification(activity, groupId)
                    result.success(null)
                }

                "clearGroupNotification" -> {
                    val groupId = call.arguments as? String
                    if (!groupId.isNullOrBlank()) LunaNotificationManager.clearGroupNotification(activity, groupId)
                    result.success(null)
                }

                "consumeGroupDeepLink" -> result.success(LunaForegroundState.consumePendingGroupDeepLink())

                "syncGroupProactiveSchedule" -> {
                    val groupId = call.arguments as? String
                    if (groupId.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing groupId.", null)
                        return@setMethodCallHandler
                    }
                    tasks.executeIo(tasks.vaultExecutor) {
                        try {
                            LunaProactiveScheduler.reconcileGroupSchedule(activity.applicationContext, groupId)
                            tasks.postSuccess(result, null)
                        } catch (error: Exception) {
                            tasks.postError(result, "GROUP_SCHEDULE_FAILED", "Unable to refresh group wake schedule.")
                        }
                    }
                }

                "submitDetachedJob" -> {
                    val jobId = call.argument<String>("jobId")
                    val payload = call.argument<ByteArray>("payload")
                    if (jobId.isNullOrBlank() || payload == null) {
                        result.error("INVALID_ARGS", "Missing detached job payload.", null)
                        return@setMethodCallHandler
                    }
                    val context = activity.applicationContext
                    LunaDetachedTaskCoordinator.submissionExecutor.execute {
                        try {
                            val submitted = LunaDetachedTaskCoordinator.submitDetachedJob(context, jobId, payload)
                            tasks.postSuccess(result, submitted)
                        } catch (e: Exception) {
                            tasks.postError(result, "JOB_SUBMIT_FAILED", e.message ?: "Failed to submit job.")
                        }
                    }
                }

                "cancelDetachedJob", "discardPreparedDetachedMedia" -> {
                    val jobId = call.arguments as? String
                    if (jobId.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing jobId.", null)
                        return@setMethodCallHandler
                    }
                    val context = activity.applicationContext
                    val cancel = call.method == "cancelDetachedJob"
                    if (cancel) LunaDetachedTaskCoordinator.suppressDelivery(jobId)
                    LunaDetachedTaskCoordinator.submissionExecutor.execute {
                        try {
                            if (cancel) LunaDetachedTaskCoordinator.cancel(context, jobId)
                            else LunaDetachedJobFiles.discardUnsubmittedMedia(context, jobId)
                            tasks.postSuccess(result, null)
                        } catch (error: Exception) {
                            tasks.postError(result, "JOB_CLEANUP_FAILED", error.message ?: "Job cleanup failed.")
                        }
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
                            val active = LunaDetachedTaskCoordinator.listActiveJobs()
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
                                    "package:${activity.packageName}".toUri()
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

                "openBatteryPermissionSettings" -> openBatteryPermissionSettings(result)

                "deferReflection" -> {
                    val cardId = call.arguments as String
                    if (!LunaDreamWorker.enabled(appContext)) {
                        result.success(false)
                        return@setMethodCallHandler
                    }
                    tasks.executeIo(LunaNativeBridge.boundedDispatcher) {
                        try {
                            tasks.postSuccess(result, LunaDreamWorker.schedule(appContext, cardId))
                        } catch (error: Exception) {
                            tasks.postError(result, "DREAM_SCHEDULE", error.toString())
                        }
                    }
                }

                "isEnhancedKeepaliveEnabled" -> {
                    result.success(LunaRoleRegistry.isEnhancedKeepaliveEnabled(activity))
                }

                "setEnhancedKeepaliveEnabled" -> {
                    val enabled = (call.arguments as? Boolean)
                        ?: call.argument<Boolean>("enabled")
                        ?: false
                    LunaRoleRegistry.setEnhancedKeepaliveEnabled(activity, enabled)
                    if (!enabled) LunaDreamWorker.cancel(appContext)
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

    private fun openBatteryPermissionSettings(result: MethodChannel.Result) {
        if (pendingBatteryPermissionResult != null) {
            result.success(true)
            return
        }
        if (!LunaBatteryOptimizationHelper.isIgnoringBatteryOptimizations(activity)) {
            pendingBatteryPermissionResult = result
            if (LunaBatteryOptimizationHelper.requestIgnoreBatteryOptimizations(activity, REQ_BATTERY_PERMISSION)) {
                return
            }
            pendingBatteryPermissionResult = null
        }
        result.success(LunaBatteryOptimizationHelper.openAppDetailsSettings(activity))
    }

    fun onBatteryPermissionResult() {
        val callback = pendingBatteryPermissionResult ?: return
        pendingBatteryPermissionResult = null
        // The system action does not return a reliable permission result code.
        val allowed = LunaBatteryOptimizationHelper.isIgnoringBatteryOptimizations(activity)
        callback.success(allowed || LunaBatteryOptimizationHelper.openAppDetailsSettings(activity))
    }

    fun close() {
        LunaForegroundState.attachChannel(null)
        channel?.setMethodCallHandler(null)
        channel = null
        pendingNotificationPermissionResult?.let { callback ->
            pendingNotificationPermissionResult = null
            callback.success(LunaNotificationManager.hasNotificationPermission(activity))
        }
        pendingBatteryPermissionResult?.success(false)
        pendingBatteryPermissionResult = null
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
                    "package:${activity.packageName}".toUri()
                )
            }
            activity.startActivity(intent)
            true
        } catch (_: Throwable) {
            false
        }
    }
}
