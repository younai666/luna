package com.luna.luna

import android.content.Context
import android.os.UserManager
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructStat
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.charset.StandardCharsets
import java.security.KeyStore
import java.security.KeyStoreException
import java.security.ProviderException
import java.util.Arrays
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal class LunaVaultLockedException(message: String, cause: Throwable? = null) :
    IllegalStateException(message, cause)

/**
 * Process-wide thread-safe Android Keystore (AES-256-GCM) vault accessor usable
 * from both MainActivity MethodChannels and headless background Workers/Services.
 */
internal object LunaVaultAccess {
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val AGREEMENT_VERSION_FILE = "luna_agreement_version"
    private const val VAULT_KEY_ALIAS = "luna_api_key_master_v1"
    private const val VAULT_CIPHER_TRANSFORMATION = "AES/GCM/NoPadding"
    private const val VAULT_GCM_TAG_BITS = 128
    private const val VAULT_FILE_NAME = "luna_vault_api_key.bin"
    private const val VAULT_VOICE_FILE_NAME = "luna_vault_voice_api_key.bin"
    private const val VAULT_IMAGE_FILE_NAME = "luna_vault_image_api_key.bin"
    private const val VAULT_FORMAT_VERSION: Byte = 1
    private const val VAULT_KEY_SET_VERSION: Byte = 2
    private const val VAULT_BOUND_KEY_SET_VERSION: Byte = 3
    private const val MAX_KEY_SET_BYTES = 256 * 1024

    val vaultLock = Any()

    fun isUserUnlocked(context: Context): Boolean {
        val userManager = context.getSystemService(UserManager::class.java) ?: return true
        return try {
            userManager.isUserUnlocked
        } catch (_: Exception) {
            false
        }
    }

    fun loadAgreementVersion(context: Context): Int {
        val file = File(context.noBackupFilesDir, AGREEMENT_VERSION_FILE)
        return if (file.isFile) file.readText().toIntOrNull()?.coerceAtLeast(0) ?: 0 else 0
    }

    fun saveAgreementVersion(context: Context, version: Int) {
        val directory = context.noBackupFilesDir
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

    fun saveSecretEncrypted(context: Context, secret: String, slot: String) {
        synchronized(vaultLock) {
            val target = vaultFile(context, slot)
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
    }

    fun loadSecretDecrypted(context: Context, slot: String): Pair<Byte, String>? {
        synchronized(vaultLock) {
            val result = loadSecretDecryptedBytesLocked(context, slot) ?: return null
            val plainBytes = result.second
            return try {
                Pair(result.first, String(plainBytes, StandardCharsets.UTF_8))
            } finally {
                Arrays.fill(plainBytes, 0.toByte())
            }
        }
    }

    /**
     * Decrypts [slot] ("text" or "image") directly into a UTF-8 JSON byte array
     * `{"version":<int>,"value":"..."}` suitable for passing over JNI without
     * retaining plaintext Strings in memory. Caller MUST zeroize the returned
     * ByteArray in a `finally` block.
     *
     * Returns an empty `ByteArray(0)` if the slot has not been written yet.
     * Throws [LunaVaultLockedException] when the device is in Direct Boot / locked
     * or AndroidKeyStore is temporarily unavailable.
     */
    fun loadVaultPayloadJsonBytes(context: Context, slot: String): ByteArray {
        if (!isUserUnlocked(context)) {
            throw LunaVaultLockedException("Device is locked before first unlock (Direct Boot).")
        }
        synchronized(vaultLock) {
            val decrypted = try {
                loadSecretDecryptedBytesLocked(context, slot)
            } catch (e: KeyStoreException) {
                throw LunaVaultLockedException("Android Keystore unavailable.", e)
            } catch (e: ProviderException) {
                throw LunaVaultLockedException("Android Keystore provider unavailable.", e)
            } catch (e: IllegalStateException) {
                if (!isUserUnlocked(context)) {
                    throw LunaVaultLockedException("Device locked while accessing Keystore.", e)
                }
                throw e
            } ?: return ByteArray(0)

            val version = decrypted.first.toInt() and 0xFF
            val plainBytes = decrypted.second
            return try {
                buildVaultJsonBytes(version, plainBytes)
            } finally {
                Arrays.fill(plainBytes, 0.toByte())
            }
        }
    }

    fun pruneTemporaryFiles(context: Context) {
        synchronized(vaultLock) {
            context.noBackupFilesDir.listFiles()?.forEach { file ->
                val name = file.name
                if (name.endsWith(".tmp") &&
                    (name.startsWith("$VAULT_FILE_NAME.") ||
                        name.startsWith("$VAULT_VOICE_FILE_NAME.") ||
                        name.startsWith("$VAULT_IMAGE_FILE_NAME.") ||
                        name.startsWith(AGREEMENT_VERSION_FILE)) &&
                    file.isFile
                ) {
                    file.delete()
                }
            }
        }
    }

    private fun loadSecretDecryptedBytesLocked(context: Context, slot: String): Pair<Byte, ByteArray>? {
        val file = vaultFile(context, slot)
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
        return Pair(blob[0], plainBytes)
    }

    private fun buildVaultJsonBytes(version: Int, plainUtf8: ByteArray): ByteArray {
        val out = object : ByteArrayOutputStream(plainUtf8.size + 40) {
            fun zeroize() = buf.fill(0)
        }
        try {
            out.write("{\"version\":".toByteArray(StandardCharsets.US_ASCII))
            out.write(version.toString().toByteArray(StandardCharsets.US_ASCII))
            out.write(",\"value\":\"".toByteArray(StandardCharsets.US_ASCII))
            for (b in plainUtf8) {
                val code = b.toInt() and 0xFF
                when (code) {
                    0x22 -> out.write("\\\"".toByteArray(StandardCharsets.US_ASCII))
                    0x5C -> out.write("\\\\".toByteArray(StandardCharsets.US_ASCII))
                    0x08 -> out.write("\\b".toByteArray(StandardCharsets.US_ASCII))
                    0x0C -> out.write("\\f".toByteArray(StandardCharsets.US_ASCII))
                    0x0A -> out.write("\\n".toByteArray(StandardCharsets.US_ASCII))
                    0x0D -> out.write("\\r".toByteArray(StandardCharsets.US_ASCII))
                    0x09 -> out.write("\\t".toByteArray(StandardCharsets.US_ASCII))
                    in 0x00..0x1F -> {
                        val hex = String.format("\\u%04x", code)
                        out.write(hex.toByteArray(StandardCharsets.US_ASCII))
                    }
                    else -> out.write(code)
                }
            }
            out.write("\"}".toByteArray(StandardCharsets.US_ASCII))
            return out.toByteArray()
        } finally {
            out.zeroize()
        }
    }

    private fun vaultFile(context: Context, slot: String): File = File(
        context.noBackupFilesDir,
        when (slot) {
            "text" -> VAULT_FILE_NAME
            "voice" -> VAULT_VOICE_FILE_NAME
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
}
