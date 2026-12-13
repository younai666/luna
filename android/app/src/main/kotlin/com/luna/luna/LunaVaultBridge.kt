package com.luna.luna

import android.app.Activity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.security.KeyStoreException
import java.util.concurrent.ExecutorService
import javax.crypto.AEADBadTagException

internal class LunaVaultBridge(
    private val activity: Activity,
    private val tasks: LunaChannelTasks,
    private val media: LunaMediaBridge
) {
    companion object {
        private const val VAULT_CHANNEL = "com.luna.luna/vault"
    }

    fun configure(flutterEngine: FlutterEngine) {
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            VAULT_CHANNEL
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "getStorageDir" -> runChannelOperation(
                    result, "STORAGE_DIR_FAILED", "Failed to resolve storage directory."
                ) { activity.filesDir.absolutePath }

                "loadAgreementVersion" -> runChannelOperation(
                    result, "AGREEMENT_READ_FAILED", "Failed to read agreement version."
                ) {
                    LunaVaultAccess.loadAgreementVersion(activity)
                }

                "saveAgreementVersion" -> {
                    val version = call.arguments as? Int
                    if (version == null || version <= 0) {
                        result.error("INVALID_ARGS", "Invalid agreement version.", null)
                        return@setMethodCallHandler
                    }
                    runChannelOperation(result, "AGREEMENT_WRITE_FAILED", "Failed to save agreement version.") {
                        LunaVaultAccess.saveAgreementVersion(activity, version)
                        true
                    }
                }

                "saveApiKeySet", "loadApiKeySet" -> {
                    val slot = call.argument<String>("slot") ?: "text"
                    if (slot != "text" && slot != "image" && slot != "voice") {
                        result.error("INVALID_ARGS", "Invalid API key slot.", null)
                        return@setMethodCallHandler
                    }
                    if (call.method == "saveApiKeySet") {
                        val secret = call.argument<String>("secret")
                        if (secret.isNullOrBlank()) {
                            result.error("INVALID_ARGS", "Missing key set.", null)
                            return@setMethodCallHandler
                        }
                        runChannelOperation(result, "VAULT_WRITE_FAILED", "Failed to secure API key.") {
                            LunaVaultAccess.saveSecretEncrypted(activity, secret, slot)
                            true
                        }
                    } else {
                        runChannelOperation(result, "VAULT_READ_FAILED", "Failed to unlock API key.") {
                            val entry = LunaVaultAccess.loadSecretDecrypted(activity, slot)
                            if (entry == null) emptyMap<String, Any>()
                            else mapOf("version" to entry.first.toInt(), "value" to entry.second)
                        }
                    }
                }

                "clearPhotoCache" -> {
                    runChannelOperation(result, "CACHE_CLEAR_FAILED", "Failed to clear cache.", tasks.mediaExecutor) {
                        val (deletedCount, freedBytes) = media.clearPickedPhotosCache()
                        mapOf("deletedCount" to deletedCount, "freedBytes" to freedBytes)
                    }
                }

                "persistBackgroundImage" -> {
                    val sourcePath = call.argument<String>("sourcePath")
                    val slot = call.argument<String>("slot")
                    if (sourcePath.isNullOrBlank() || (slot != "chat" && slot != "settings")) {
                        result.error("INVALID_ARGS", "Invalid background image arguments.", null)
                        return@setMethodCallHandler
                    }
                    runChannelOperation(result, "BG_SAVE_FAILED", "Failed to save background.", tasks.mediaExecutor) {
                        media.persistBackgroundImage(sourcePath, slot)
                    }
                }

                "clearBackgroundImage" -> {
                    val slot = call.argument<String>("slot")
                    if (slot != "chat" && slot != "settings") {
                        result.error("INVALID_ARGS", "Invalid background slot.", null)
                        return@setMethodCallHandler
                    }
                    val onlyPath = call.argument<String>("onlyPath")
                    runChannelOperation(result, "BG_CLEAR_FAILED", "Failed to clear background.", tasks.mediaExecutor) {
                        media.deleteBackgroundImage(slot, onlyPath)
                        true
                    }
                }

                else -> result.notImplemented()
            }
        }
    }

    private fun runChannelOperation(
        result: MethodChannel.Result,
        errorCode: String,
        failureMessage: String,
        executor: ExecutorService = tasks.vaultExecutor,
        operation: () -> Any
    ) {
        tasks.executeIo(executor) {
            try {
                val value = if (executor === tasks.vaultExecutor) {
                    synchronized(LunaVaultAccess.vaultLock) {
                        if (tasks.isActivityDestroyed) return@executeIo
                        operation()
                    }
                } else {
                    operation()
                }
                tasks.postSuccess(result, value)
            } catch (_: AEADBadTagException) {
                tasks.postError(result, "VAULT_AUTH_FAILED", "API key ciphertext authentication failed.")
            } catch (_: KeyStoreException) {
                tasks.postError(result, "VAULT_KEYSTORE_FAILED", "Android Keystore is unavailable.")
            } catch (_: LunaVaultLockedException) {
                tasks.postError(result, "VAULT_KEYSTORE_FAILED", "Android Keystore is locked.")
            } catch (_: Exception) {
                tasks.postError(result, errorCode, failureMessage)
            }
        }
    }

    fun pruneTemporaryFiles() {
        LunaVaultAccess.pruneTemporaryFiles(activity)
    }
}
