package com.luna.luna

import android.app.Activity
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructStat
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.charset.StandardCharsets
import java.security.KeyStore
import java.security.KeyStoreException
import java.util.Arrays
import java.util.concurrent.ExecutorService
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal class LunaVaultBridge(private val activity: Activity, private val tasks: LunaChannelTasks, private val media: LunaMediaBridge) {
    companion object {
        private const val VAULT_CHANNEL = "com.luna.luna/vault"
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val AGREEMENT_VERSION_FILE = "luna_agreement_version"
        private const val VAULT_KEY_ALIAS = "luna_api_key_master_v1"
        private const val VAULT_CIPHER_TRANSFORMATION = "AES/GCM/NoPadding"
        private const val VAULT_GCM_TAG_BITS = 128
        private const val VAULT_FILE_NAME = "luna_vault_api_key.bin"
        private const val VAULT_IMAGE_FILE_NAME = "luna_vault_image_api_key.bin"
        private const val VAULT_FORMAT_VERSION: Byte = 1
        private const val VAULT_KEY_SET_VERSION: Byte = 2
        private const val VAULT_BOUND_KEY_SET_VERSION: Byte = 3
        private const val MAX_KEY_SET_BYTES = 256 * 1024
        private val vaultLock = Any()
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
                    val file = File(activity.noBackupFilesDir, AGREEMENT_VERSION_FILE)
                    if (file.isFile) file.readText().toIntOrNull()?.coerceAtLeast(0) ?: 0 else 0
                }
                "saveAgreementVersion" -> {
                    val version = call.arguments as? Int
                    if (version == null || version <= 0) {
                        result.error("INVALID_ARGS", "Invalid agreement version.", null)
                        return@setMethodCallHandler
                    }
                    runChannelOperation(result, "AGREEMENT_WRITE_FAILED", "Failed to save agreement version.") {
                        saveAgreementVersion(version)
                        true
                    }
                }
                "saveApiKeySet", "loadApiKeySet" -> {
                    val slot = call.argument<String>("slot") ?: "text"
                    if (slot != "text" && slot != "image") {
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
                            saveSecretEncrypted(secret, slot)
                            true
                        }
                    } else {
                        runChannelOperation(result, "VAULT_READ_FAILED", "Failed to unlock API key.") {
                            val entry = loadSecretDecrypted(slot)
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
                    // Activity recreation can overlap workers that share vault files.
                    synchronized(vaultLock) {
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
            } catch (_: Exception) {
                tasks.postError(result, errorCode, failureMessage)
            }
        }
    }

    private fun saveAgreementVersion(version: Int) {
        val directory = activity.noBackupFilesDir
        val target = File(directory, AGREEMENT_VERSION_FILE)
        val temporary = File.createTempFile(AGREEMENT_VERSION_FILE, ".tmp", directory)
        try {
            FileOutputStream(temporary).use { output ->
                output.write(version.toString().toByteArray(StandardCharsets.UTF_8))
                output.fd.sync()
            }
            Os.rename(temporary.path, target.path)
        } finally {
            temporary.delete()
        }
    }

    private fun vaultFile(slot: String): File = File(
        activity.noBackupFilesDir,
        when (slot) {
            "text" -> VAULT_FILE_NAME
            "image" -> VAULT_IMAGE_FILE_NAME
            else -> throw IllegalArgumentException("Unknown API key slot.")
        }
    )

    private fun vaultFileStat(file: File): StructStat? {
        val stat = try {
            Os.lstat(file.path)
        } catch (e: ErrnoException) {
            if (e.errno == OsConstants.ENOENT) return null
            throw e
        }
        if (!OsConstants.S_ISREG(stat.st_mode)) throw IOException("Invalid vault file type.")
        return stat
    }

    private fun loadMasterKey(): SecretKey? {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        return keyStore.getKey(VAULT_KEY_ALIAS, null) as SecretKey?
    }

    private fun getOrCreateMasterKey(): SecretKey {
        loadMasterKey()?.let { return it }
        val keyGenerator = KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES,
            ANDROID_KEYSTORE
        )
        val spec = KeyGenParameterSpec.Builder(
            VAULT_KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .build()
        keyGenerator.init(spec)
        return keyGenerator.generateKey()
    }

    private fun saveSecretEncrypted(secret: String, slot: String) {
        val target = vaultFile(slot)
        val version = VAULT_BOUND_KEY_SET_VERSION
        val plainBytes = secret.toByteArray(StandardCharsets.UTF_8)
        if (plainBytes.size > MAX_KEY_SET_BYTES) {
            Arrays.fill(plainBytes, 0.toByte())
            throw IllegalArgumentException("API key set exceeds maximum allowed size.")
        }

        try {
            val cipher = Cipher.getInstance(VAULT_CIPHER_TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, getOrCreateMasterKey())
            cipher.updateAAD(byteArrayOf(version) + slot.toByteArray(StandardCharsets.US_ASCII))
            val iv = cipher.iv
            val cipherText = cipher.doFinal(plainBytes)

            val tmp = File.createTempFile("${target.name}.", ".tmp", target.parentFile)
            try {
                FileOutputStream(tmp).use { out ->
                    out.write(byteArrayOf(version, iv.size.toByte()))
                    out.write(iv)
                    out.write(cipherText)
                    out.flush()
                    out.fd.sync()
                }
                Os.rename(tmp.path, target.path)
            } finally {
                tmp.delete()
            }
        } finally {
            Arrays.fill(plainBytes, 0.toByte())
        }
    }

    private fun loadSecretDecrypted(slot: String): Pair<Byte, String>? {
        val file = vaultFile(slot)
        val stat = vaultFileStat(file) ?: return null
        if (stat.st_size > MAX_KEY_SET_BYTES + 2L + 255 + VAULT_GCM_TAG_BITS / 8) {
            throw IOException("Invalid vault file size.")
        }
        val blob = file.readBytes()
        if (blob.size < 2 || blob[0] !in VAULT_FORMAT_VERSION..VAULT_BOUND_KEY_SET_VERSION) {
            throw IOException("Invalid or unsupported vault format.")
        }
        val ivLen = blob[1].toInt() and 0xFF
        if (ivLen < 12 || blob.size <= 2 + ivLen + VAULT_GCM_TAG_BITS / 8) {
            throw IOException("Invalid vault ciphertext length.")
        }
        val ciphertextOffset = 2 + ivLen
        val masterKey = loadMasterKey() ?: throw KeyStoreException("Vault master key is missing.")
        val cipher = Cipher.getInstance(VAULT_CIPHER_TRANSFORMATION)
        cipher.init(
            Cipher.DECRYPT_MODE,
            masterKey,
            GCMParameterSpec(VAULT_GCM_TAG_BITS, blob, 2, ivLen)
        )
        when (val version = blob[0]) {
            VAULT_KEY_SET_VERSION -> cipher.updateAAD(byteArrayOf(version))
            VAULT_BOUND_KEY_SET_VERSION ->
                cipher.updateAAD(byteArrayOf(version) + slot.toByteArray(StandardCharsets.US_ASCII))
        }
        val plainBytes = cipher.doFinal(blob, ciphertextOffset, blob.size - ciphertextOffset)
        return try {
            Pair(blob[0], String(plainBytes, StandardCharsets.UTF_8))
        } finally {
            Arrays.fill(plainBytes, 0.toByte())
        }
    }


    fun pruneTemporaryFiles() {
        synchronized(vaultLock) {
            activity.noBackupFilesDir.listFiles()?.forEach { file ->
                val name = file.name
                if (name.endsWith(".tmp") &&
                    (name.startsWith("$VAULT_FILE_NAME.") ||
                        name.startsWith("$VAULT_IMAGE_FILE_NAME.") ||
                        name.startsWith(AGREEMENT_VERSION_FILE)) &&
                    file.isFile
                ) {
                    file.delete()
                }
            }
        }
    }
}
