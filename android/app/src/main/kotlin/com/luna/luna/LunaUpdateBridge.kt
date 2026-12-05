package com.luna.luna

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import androidx.core.net.toUri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.zip.ZipFile

internal class LunaUpdateBridge(private val activity: Activity, private val tasks: LunaChannelTasks) {
    companion object {
        const val REQ_UPDATE_PERMISSION = 4105
        private const val GITHUB_UPDATE_PACKAGE = "com.luna.luna.beta"
        private const val UPDATE_DIR = "luna-updates"
        private val updateApkName = Regex(
            """Luna-(\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?)-(arm64-v8a|armeabi-v7a|x86_64)\.apk"""
        )
    }

    private var pendingUpdatePermission: Pair<String, MethodChannel.Result>? = null

    @Suppress("DEPRECATION")
    fun configure(flutterEngine: FlutterEngine) {
        val repo = "https://github.com/younai666/luna"
        val updateDir = File(activity.cacheDir, UPDATE_DIR)
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger, "com.luna.luna/update"
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "appInfo" -> {
                    val info = activity.packageManager.getPackageInfo(activity.packageName, 0)
                    result.success(mapOf(
                        "version" to info.versionName.orEmpty(),
                        "abis" to Build.SUPPORTED_ABIS.toList(),
                        "canUpgradeFromGithub" to (activity.packageName == GITHUB_UPDATE_PACKAGE),
                        "cacheDir" to updateDir.absolutePath
                    ))
                }
                "openRepo" -> {
                    val destination = if (call.arguments == true) "$repo/releases" else repo
                    try {
                        activity.startActivity(Intent(Intent.ACTION_VIEW, destination.toUri()))
                        result.success(null)
                    } catch (_: ActivityNotFoundException) {
                        result.error("NO_BROWSER", "No browser available.", null)
                    }
                }
                "installUpdate" -> {
                    val name = call.arguments as? String
                    if (name == null || pendingUpdatePermission != null) {
                        result.error("INSTALL", "Invalid update request.", null)
                    } else {
                        installUpdate(name, result)
                    }
                }
                else -> result.notImplemented()
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun installUpdate(
        name: String,
        result: MethodChannel.Result,
        requestPermission: Boolean = true
    ) {
        val match = updateApkName.matchEntire(name)
        if (activity.packageName != GITHUB_UPDATE_PACKAGE || match == null) {
            result.success("incompatible")
            return
        }
        val (version, abi) = match.destructured
        val apk = File(File(activity.cacheDir, UPDATE_DIR), name)
        tasks.executeIo(tasks.mediaExecutor) {
            try {
                if (!apk.isFile) {
                    tasks.postSuccess(result, "missing")
                    return@executeIo
                }
                if (!canReplaceInstalledApk(apk, version, abi)) {
                    tasks.postSuccess(result, "incompatible")
                    return@executeIo
                }
                activity.runOnUiThread {
                    if (tasks.isActivityDestroyed) return@runOnUiThread
                    try {
                        if (Build.VERSION.SDK_INT >= 26 && !activity.packageManager.canRequestPackageInstalls()) {
                            if (!requestPermission) {
                                result.success("permissionDenied")
                                return@runOnUiThread
                            }
                            pendingUpdatePermission = name to result
                            activity.startActivityForResult(
                                Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, "package:${activity.packageName}".toUri()),
                                REQ_UPDATE_PERMISSION
                            )
                        } else {
                            val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.updates", apk)
                            activity.startActivity(Intent(Intent.ACTION_VIEW).apply {
                                setDataAndType(uri, "application/vnd.android.package-archive")
                                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                            })
                            result.success("opened")
                        }
                    } catch (_: Exception) {
                        pendingUpdatePermission = null
                        result.error("INSTALL", "Cannot open Android installer.", null)
                    }
                }
            } catch (_: Exception) {
                tasks.postError(result, "INSTALL", "Cannot inspect update package.")
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun canReplaceInstalledApk(apk: File, version: String, abi: String): Boolean {
        if (abi !in Build.SUPPORTED_ABIS) return false
        val flags = if (Build.VERSION.SDK_INT >= 28) {
            PackageManager.GET_SIGNING_CERTIFICATES
        } else PackageManager.GET_SIGNATURES
        val installed = activity.packageManager.getPackageInfo(activity.packageName, flags)
        val candidate = activity.packageManager.getPackageArchiveInfo(apk.absolutePath, flags) ?: return false
        if (candidate.packageName != activity.packageName || candidate.versionName != version ||
            candidate.applicationInfo?.let { it.minSdkVersion <= Build.VERSION.SDK_INT } != true
        ) return false
        val newer = if (Build.VERSION.SDK_INT >= 28) {
            candidate.longVersionCode > installed.longVersionCode
        } else candidate.versionCode > installed.versionCode
        val installedSigners = apkSigners(installed)
        if (!newer || installedSigners.isEmpty() || apkSigners(candidate) != installedSigners) return false
        return ZipFile(apk).use { zip ->
            listOf("libapp.so", "libflutter.so", "librust_lib_luna.so").all { library ->
                zip.getEntry("lib/$abi/$library")?.let { it.size > 0 } == true
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun apkSigners(info: PackageInfo): Set<android.content.pm.Signature> =
        if (Build.VERSION.SDK_INT >= 28) {
            info.signingInfo?.apkContentsSigners?.toSet().orEmpty()
        } else info.signatures?.toSet().orEmpty()


    fun onActivityResult() {
        val (name, callback) = pendingUpdatePermission ?: return
        pendingUpdatePermission = null
        // The settings activity need not return RESULT_OK when the user grants access.
        installUpdate(name, callback, requestPermission = false)
    }

    fun close() {
        pendingUpdatePermission?.let { (_, callback) ->
            pendingUpdatePermission = null
            callback.error("INSTALL", "Install request was interrupted.", null)
        }
    }
}
