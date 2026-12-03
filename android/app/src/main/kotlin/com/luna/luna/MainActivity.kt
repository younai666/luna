package com.luna.luna

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ComponentCallbacks2
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapRegionDecoder
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.MediaStore
import android.provider.Settings
import android.provider.OpenableColumns
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructStat
import android.util.Base64
import android.util.Base64InputStream
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.android.FlutterView
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.charset.StandardCharsets
import java.security.KeyStore
import java.security.KeyStoreException
import java.util.Arrays
import java.util.Locale
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger
import java.util.zip.ZipFile
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class MainActivity : FlutterActivity() {
    companion object {
        private const val MEDIA_CHANNEL = "com.luna.luna/media"
        private const val VAULT_CHANNEL = "com.luna.luna/vault"
        private const val REQ_PICK_PHOTO = 4102
        private const val REQ_SAVE_PHOTO = 4103
        private const val REQ_EXPORT_LOG = 4104
        private const val REQ_UPDATE_PERMISSION = 4105
        private const val GITHUB_UPDATE_PACKAGE = "com.luna.luna.beta"
        private const val UPDATE_DIR = "luna-updates"
        private val updateApkName = Regex(
            """Luna-(\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?)-(arm64-v8a|armeabi-v7a|x86_64)\.apk"""
        )
        private const val PICKED_PHOTOS_DIR = "picked_photos"
        private const val BACKGROUNDS_DIR = "luna_backgrounds"
        private const val MAX_PHOTO_BYTES = 48L * 1024L * 1024L
        private const val MAX_CACHE_TOTAL_BYTES = 128L * 1024L * 1024L
        private const val MAX_CACHED_PHOTOS = 24
        private const val MAX_CACHE_AGE_MS = 24L * 60L * 60L * 1000L
        private const val COPY_BUFFER_BYTES = 16 * 1024
        private const val VISION_MAX_LONG_EDGE_PX = 1536
        private const val VISION_RAW_PASSTHROUGH_BYTES = 1536L * 1024L
        private const val VISION_JPEG_QUALITY = 86
        private const val VISION_SLICE_OVERLAP_PX = 24
        private const val VISION_MAX_SLICES = 4
        private const val GIF_MAX_FRAME_SIDE_PX = 320
        private const val GIF_MAX_SPRITE_SIDE_PX = 1536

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
        private val backgroundLock = Any()
        private val controlCharacters = Regex("[\\p{Cntrl}]")
        private val invalidExtensionCharacters = Regex("[^a-z0-9]")
        private val invalidStemCharacters = Regex("[^A-Za-z0-9_-]")
        private val repeatedUnderscores = Regex("_+")

        private val ALLOWED_IMAGE_EXTENSIONS = setOf(
            "jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "bmp", "avif"
        )
    }

    private var pendingPhotoResult: MethodChannel.Result? = null
    private var pendingPhotoSave: Pair<String, MethodChannel.Result>? = null
    private var pendingLogExport: Pair<ByteArray, MethodChannel.Result>? = null
    private var pendingUpdatePermission: Pair<String, MethodChannel.Result>? = null
    private val vaultExecutor: ExecutorService = Executors.newSingleThreadExecutor()
    private val mediaExecutor: ExecutorService = Executors.newSingleThreadExecutor()
    private val fileSequence = AtomicInteger(0)

    @Volatile
    private var isActivityDestroyed = false

    @Suppress("DEPRECATION")
    private fun configureUpdateChannel(flutterEngine: FlutterEngine) {
        val repo = "https://github.com/younai666/luna"
        val updateDir = File(cacheDir, UPDATE_DIR)
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger, "com.luna.luna/update"
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "appInfo" -> {
                    val info = packageManager.getPackageInfo(packageName, 0)
                    result.success(mapOf(
                        "version" to info.versionName.orEmpty(),
                        "abis" to Build.SUPPORTED_ABIS.toList(),
                        "canUpgradeFromGithub" to (packageName == GITHUB_UPDATE_PACKAGE),
                        "cacheDir" to updateDir.absolutePath
                    ))
                }
                "openRepo" -> {
                    val destination = if (call.arguments == true) "$repo/releases" else repo
                    try {
                        startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(destination)))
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
        if (packageName != GITHUB_UPDATE_PACKAGE || match == null) {
            result.success("incompatible")
            return
        }
        val (version, abi) = match.destructured
        val apk = File(File(cacheDir, UPDATE_DIR), name)
        executeIo(mediaExecutor) {
            try {
                if (!apk.isFile) {
                    postSuccess(result, "missing")
                    return@executeIo
                }
                if (!canReplaceInstalledApk(apk, version, abi)) {
                    postSuccess(result, "incompatible")
                    return@executeIo
                }
                runOnUiThread {
                    if (isActivityDestroyed) return@runOnUiThread
                    try {
                        if (Build.VERSION.SDK_INT >= 26 && !packageManager.canRequestPackageInstalls()) {
                            if (!requestPermission) {
                                result.success("permissionDenied")
                                return@runOnUiThread
                            }
                            pendingUpdatePermission = name to result
                            startActivityForResult(
                                Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")),
                                REQ_UPDATE_PERMISSION
                            )
                        } else {
                            val uri = FileProvider.getUriForFile(this, "$packageName.updates", apk)
                            startActivity(Intent(Intent.ACTION_VIEW).apply {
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
                postError(result, "INSTALL", "Cannot inspect update package.")
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun canReplaceInstalledApk(apk: File, version: String, abi: String): Boolean {
        if (abi !in Build.SUPPORTED_ABIS) return false
        val flags = if (Build.VERSION.SDK_INT >= 28) {
            PackageManager.GET_SIGNING_CERTIFICATES
        } else PackageManager.GET_SIGNATURES
        val installed = packageManager.getPackageInfo(packageName, flags)
        val candidate = packageManager.getPackageArchiveInfo(apk.absolutePath, flags) ?: return false
        if (candidate.packageName != packageName || candidate.versionName != version ||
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
        configureUpdateChannel(flutterEngine)
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            MEDIA_CHANNEL
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "pickPhoto" -> {
                    if (pendingPhotoResult != null) {
                        result.error("ALREADY_ACTIVE", "Photo picker is already open.", null)
                        return@setMethodCallHandler
                    }
                    pendingPhotoResult = result
                    launchPhotoPicker()
                }
                "encodePhotoForVision", "encodePhotoSlicesForVision" -> {
                    val path = call.argument<String>("path")
                    if (path.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing photo path.", null)
                        return@setMethodCallHandler
                    }
                    executeIo(mediaExecutor) {
                        try {
                            val encoded = if (call.method == "encodePhotoForVision") {
                                encodePhotoForVision(path)
                            } else {
                                encodePhotoSlicesForVision(path, call.argument<Int>("count") ?: 0)
                            }
                            postSuccess(result, encoded)
                        } catch (e: Exception) {
                            postError(
                                result,
                                "ENCODE_FAILED",
                                e.message ?: "Failed to encode photo."
                            )
                        }
                    }
                }
                "saveOriginalToGallery" -> {
                    val path = call.argument<String>("path")
                    if (path.isNullOrBlank()) {
                        result.error("SAVE_PHOTO", "Missing original photo.", null)
                    } else if (Build.VERSION.SDK_INT < 29 &&
                        checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED
                    ) {
                        if (pendingPhotoSave != null) {
                            result.error("SAVE_PHOTO", "Another save is awaiting permission.", null)
                        } else {
                            pendingPhotoSave = path to result
                            requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), REQ_SAVE_PHOTO)
                        }
                    } else {
                        saveOriginalToGallery(path, result)
                    }
                }
                "exportDiagnostics" -> {
                    val text = call.arguments as? String
                    if (text.isNullOrBlank() || text.length > 64 * 1024) {
                        result.error("EXPORT_LOG", "Invalid diagnostic log.", null)
                    } else {
                        exportDiagnostics(text.toByteArray(StandardCharsets.UTF_8), result)
                    }
                }
                "saveGeneratedMedia" -> {
                    val b64 = call.argument<String>("base64")
                    val mime = call.argument<String>("mimeType") ?: "image/png"
                    val isSprite = call.argument<Boolean>("isSpriteSheetForGif") ?: false
                    if (b64.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing generated image base64.", null)
                        return@setMethodCallHandler
                    }
                    executeIo(mediaExecutor) {
                        try {
                            val saved = saveGeneratedMediaFile(b64, mime, isSprite)
                            postSuccess(
                                result,
                                mapOf(
                                    "path" to saved.first.absolutePath,
                                    "name" to saved.second
                                )
                            )
                        } catch (e: Exception) {
                            postError(
                                result,
                                "SAVE_MEDIA_FAILED",
                                e.message ?: "Failed to save generated media."
                            )
                        }
                    }
                }
                else -> result.notImplemented()
            }
        }

        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            VAULT_CHANNEL
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "getStorageDir" -> runChannelOperation(
                    result, "STORAGE_DIR_FAILED", "Failed to resolve storage directory."
                ) { filesDir.absolutePath }

                "loadAgreementVersion" -> runChannelOperation(
                    result, "AGREEMENT_READ_FAILED", "Failed to read agreement version."
                ) {
                    val file = File(vaultDirectory(), AGREEMENT_VERSION_FILE)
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
                    runChannelOperation(result, "CACHE_CLEAR_FAILED", "Failed to clear cache.", mediaExecutor) {
                        val (deletedCount, freedBytes) = clearPickedPhotosCache()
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
                    runChannelOperation(result, "BG_SAVE_FAILED", "Failed to save background.", mediaExecutor) {
                        synchronized(backgroundLock) {
                            persistBackgroundImageFile(sourcePath, slot).absolutePath
                        }
                    }
                }
                "clearBackgroundImage" -> {
                    val slot = call.argument<String>("slot")
                    if (slot != "chat" && slot != "settings") {
                        result.error("INVALID_ARGS", "Invalid background slot.", null)
                        return@setMethodCallHandler
                    }
                    val onlyPath = call.argument<String>("onlyPath")
                    runChannelOperation(result, "BG_CLEAR_FAILED", "Failed to clear background.", mediaExecutor) {
                        synchronized(backgroundLock) {
                            deleteBackgroundImageSlot(slot, onlyPath)
                            true
                        }
                    }
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun executeIo(executor: ExecutorService, operation: () -> Unit) {
        if (!isActivityDestroyed && !executor.isShutdown) {
            executor.execute {
                if (!isActivityDestroyed) operation()
            }
        }
    }

    private fun postSuccess(result: MethodChannel.Result, value: Any?) {
        runOnUiThread {
            if (!isActivityDestroyed && !isFinishing) result.success(value)
        }
    }

    private fun postError(result: MethodChannel.Result, code: String, message: String) {
        runOnUiThread {
            if (!isActivityDestroyed && !isFinishing) result.error(code, message, null)
        }
    }

    private fun runChannelOperation(
        result: MethodChannel.Result,
        errorCode: String,
        failureMessage: String,
        executor: ExecutorService = vaultExecutor,
        operation: () -> Any
    ) {
        executeIo(executor) {
            try {
                val value = if (executor === vaultExecutor) {
                    // Activity recreation can overlap workers that share vault files.
                    synchronized(vaultLock) {
                        if (isActivityDestroyed) return@executeIo
                        operation()
                    }
                } else {
                    operation()
                }
                postSuccess(result, value)
            } catch (_: AEADBadTagException) {
                postError(result, "VAULT_AUTH_FAILED", "API key ciphertext authentication failed.")
            } catch (_: KeyStoreException) {
                postError(result, "VAULT_KEYSTORE_FAILED", "Android Keystore is unavailable.")
            } catch (_: Exception) {
                postError(result, errorCode, failureMessage)
            }
        }
    }

    private fun vaultDirectory(): File =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) noBackupFilesDir else filesDir

    private fun saveAgreementVersion(version: Int) {
        val directory = vaultDirectory()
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
        vaultDirectory(),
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

    private fun clearPickedPhotosCache(): Pair<Int, Long> {
        val dir = File(cacheDir, PICKED_PHOTOS_DIR)
        val files = dir.listFiles() ?: return Pair(0, 0L)
        var count = 0
        var bytes = 0L
        for (f in files) {
            if (f.isFile) {
                val sz = f.length().coerceAtLeast(0L)
                if (f.delete()) {
                    count++
                    bytes += sz
                }
            }
        }
        return Pair(count, bytes)
    }

    private fun persistBackgroundImageFile(sourcePath: String, slot: String): File {
        val src = resolveAllowedMediaFile(sourcePath, cacheOnly = true)
        return src.inputStream().use { input ->
            require(input.channel.size() in 1..MAX_PHOTO_BYTES) { "Photo size out of allowed range." }
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFileDescriptor(input.fd, null, bounds)
            require(bounds.outWidth > 0 && bounds.outHeight > 0) {
                "Source file is not a valid image."
            }
            val bgDir = File(filesDir, BACKGROUNDS_DIR).apply { mkdirs() }
            val tmp = File.createTempFile("${slot}_bg_", ".tmp", bgDir)
            val dest = File(bgDir, "${tmp.nameWithoutExtension}.img")
            try {
                FileOutputStream(tmp).use { output ->
                    val buffer = ByteArray(COPY_BUFFER_BYTES)
                    var total = 0L
                    while (true) {
                        val count = input.read(buffer)
                        if (count < 0) break
                        total += count
                        require(total <= MAX_PHOTO_BYTES) { "Photo size out of allowed range." }
                        output.write(buffer, 0, count)
                    }
                    output.fd.sync()
                }
                Os.rename(tmp.path, dest.path)
            } finally {
                tmp.delete()
            }
            dest
        }
    }

    private fun deleteBackgroundImageSlot(slot: String, onlyPath: String?) {
        File(filesDir, BACKGROUNDS_DIR).listFiles()?.forEach { file ->
            if (file.isFile && file.extension == "img" && file.name.startsWith("${slot}_bg_") &&
                (onlyPath == null || file.absolutePath == onlyPath)) {
                Os.remove(file.path)
            }
        }
    }

    override fun onStart() {
        super.onStart()
        // Silent, zero-jank background cache hygiene on launch/foreground.
        scheduleSilentCacheMaintenance()
    }

    override fun onStop() {
        super.onStop()
        // Reclaim stale temporary images/tmp artifacts silently when backgrounded.
        scheduleSilentCacheMaintenance()
    }

    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
        // FlutterActivity forwards the signal to the renderer and Dart image cache.
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) {
            scheduleSilentCacheMaintenance()
        }
    }

    private fun scheduleSilentCacheMaintenance() {
        try {
            executeIo(mediaExecutor) {
                val photoDir = File(cacheDir, PICKED_PHOTOS_DIR)
                if (photoDir.isDirectory) {
                    prunePickedPhotosCache(photoDir, keepFile = null)
                }
                // A recreated Activity may still have a writer for either directory.
                synchronized(backgroundLock) {
                    File(filesDir, BACKGROUNDS_DIR).listFiles()?.forEach { file ->
                        if (file.extension == "tmp" && "_bg_" in file.name && file.isFile) {
                            file.delete()
                        }
                    }
                }
                synchronized(vaultLock) {
                    vaultDirectory().listFiles()?.forEach { file ->
                        val name = file.name
                        if (name.endsWith(".tmp") &&
                            (name.startsWith("$VAULT_FILE_NAME.") ||
                                name.startsWith("$VAULT_IMAGE_FILE_NAME.") ||
                                name.startsWith(AGREEMENT_VERSION_FILE))
                        ) {
                            if (file.isFile) file.delete()
                        }
                    }
                }
            }
        } catch (_: Exception) {
            // Best-effort silent maintenance.
        }
    }

    override fun onDestroy() {
        providerVpnObserver?.close()
        providerVpnObserver = null
        isActivityDestroyed = true
        pendingPhotoResult?.let { callback ->
            pendingPhotoResult = null
            callback.success(null)
        }
        pendingUpdatePermission?.let { (_, callback) ->
            pendingUpdatePermission = null
            callback.error("INSTALL", "Install request was interrupted.", null)
        }
        pendingPhotoSave?.let { (_, callback) ->
            pendingPhotoSave = null
            callback.error("SAVE_PHOTO", "Save request was interrupted.", null)
        }
        pendingLogExport?.let { (_, callback) ->
            pendingLogExport = null
            callback.error("EXPORT_LOG", "Export request was interrupted.", null)
        }
        vaultExecutor.shutdownNow()
        mediaExecutor.shutdownNow()
        super.onDestroy()
    }

    private fun launchPhotoPicker() {
        val primaryIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Intent(MediaStore.ACTION_PICK_IMAGES).apply {
                type = "image/*"
            }
        } else {
            createFallbackGetContentIntent()
        }

        try {
            @Suppress("DEPRECATION")
            startActivityForResult(primaryIntent, REQ_PICK_PHOTO)
        } catch (e: ActivityNotFoundException) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                try {
                    @Suppress("DEPRECATION")
                    startActivityForResult(createFallbackGetContentIntent(), REQ_PICK_PHOTO)
                    return
                } catch (fallbackErr: Exception) {
                    failPendingPhoto("PICKER_UNAVAILABLE", "No photo picker available.")
                    return
                }
            }
            failPendingPhoto("PICKER_UNAVAILABLE", "No photo picker available.")
        } catch (e: Exception) {
            failPendingPhoto("PICKER_UNAVAILABLE", "Unable to open photo picker.")
        }
    }

    private fun createFallbackGetContentIntent(): Intent {
        return Intent(Intent.ACTION_GET_CONTENT).apply {
            type = "image/*"
            addCategory(Intent.CATEGORY_OPENABLE)
        }
    }

    private fun failPendingPhoto(code: String, message: String) {
        val callback = pendingPhotoResult ?: return
        pendingPhotoResult = null
        callback.error(code, message, null)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_SAVE_PHOTO) return
        val (path, callback) = pendingPhotoSave ?: return
        pendingPhotoSave = null
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            saveOriginalToGallery(path, callback)
        } else {
            callback.error("SAVE_PHOTO", "Gallery permission denied.", null)
        }
    }

    private fun resolveAllowedMediaFile(rawPath: String, cacheOnly: Boolean = false): File {
        val file = File(rawPath).canonicalFile
        val picked = File(cacheDir.canonicalFile, PICKED_PHOTOS_DIR)
        val inAllowedRoot = file.path.startsWith(picked.path + File.separator) ||
            (!cacheOnly && file.path.startsWith(
                File(filesDir, "luna_chat_media").canonicalPath + File.separator
            ))
        require(file.isFile && inAllowedRoot) {
            "Access denied for photo path."
        }
        return file
    }

    private fun saveOriginalToGallery(path: String, result: MethodChannel.Result) {
        executeIo(mediaExecutor) {
            try {
                val source = resolveAllowedMediaFile(path)
                val extension = source.extension.lowercase(Locale.ROOT)
                val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                require(extension in ALLOWED_IMAGE_EXTENSIONS && mime?.startsWith("image/") == true)
                writeSharedFile(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI, source.name, mime,
                    "${Environment.DIRECTORY_PICTURES}/Luna"
                ) { out -> source.inputStream().buffered().use { it.copyTo(out) } }
                postSuccess(result, null)
            } catch (_: Exception) {
                postError(result, "SAVE_PHOTO", "Could not save original photo.")
            }
        }
    }

    private fun exportDiagnostics(data: ByteArray, result: MethodChannel.Result) {
        val filename = "Luna-logs-${System.currentTimeMillis()}.txt"
        if (Build.VERSION.SDK_INT >= 29) {
            executeIo(mediaExecutor) {
                try {
                    writeSharedFile(MediaStore.Downloads.EXTERNAL_CONTENT_URI, filename, "text/plain", Environment.DIRECTORY_DOWNLOADS) {
                        it.write(data)
                    }
                    postSuccess(result, "downloads")
                } catch (_: Exception) {
                    postError(result, "EXPORT_LOG", "Could not write diagnostics.")
                }
            }
        } else if (pendingLogExport != null) {
            result.error("EXPORT_LOG", "Another export is open.", null)
        } else {
            pendingLogExport = data to result
            try {
                startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = "text/plain"
                    putExtra(Intent.EXTRA_TITLE, filename)
                }, REQ_EXPORT_LOG)
            } catch (_: ActivityNotFoundException) {
                pendingLogExport = null
                result.error("EXPORT_LOG", "No file picker is available.", null)
            }
        }
    }

    private fun writeSharedFile(
        collection: Uri, filename: String, mime: String, directory: String,
        write: (OutputStream) -> Unit
    ) {
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, filename)
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            if (Build.VERSION.SDK_INT >= 29) {
                put(MediaStore.MediaColumns.RELATIVE_PATH, directory)
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
        }
        val resolver = contentResolver
        val uri = resolver.insert(collection, values) ?: error("Could not create media entry.")
        try {
            val output = resolver.openOutputStream(uri) ?: error("Could not open media entry.")
            output.use(write)
            if (Build.VERSION.SDK_INT >= 29) {
                values.clear()
                values.put(MediaStore.MediaColumns.IS_PENDING, 0)
                check(resolver.update(uri, values, null, null) == 1)
            }
        } catch (error: Exception) {
            resolver.delete(uri, null, null)
            throw error
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_UPDATE_PERMISSION) {
            val (name, callback) = pendingUpdatePermission ?: return
            pendingUpdatePermission = null
            // The settings activity need not return RESULT_OK when the user grants access.
            installUpdate(name, callback, requestPermission = false)
            return
        }
        if (requestCode == REQ_EXPORT_LOG) {
            val (bytes, callback) = pendingLogExport ?: return
            pendingLogExport = null
            val target = if (resultCode == Activity.RESULT_OK) data?.data else null
            if (target == null) {
                callback.success(null)
            } else {
                executeIo(mediaExecutor) {
                    try {
                        val out = contentResolver.openOutputStream(target) ?: error("Could not open destination.")
                        out.use { it.write(bytes) }
                        postSuccess(callback, "document")
                    } catch (_: Exception) {
                        postError(callback, "EXPORT_LOG", "Could not write diagnostics.")
                    }
                }
            }
            return
        }
        if (requestCode != REQ_PICK_PHOTO) return

        val callback = pendingPhotoResult ?: return
        pendingPhotoResult = null

        val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
        if (uri == null) {
            callback.success(null)
            return
        }

        executeIo(mediaExecutor) {
            try {
                val picked = copyUriToCache(uri)
                postSuccess(
                    callback,
                    mapOf(
                        "path" to picked.first.absolutePath,
                        "name" to picked.second
                    )
                )
            } catch (e: Exception) {
                postError(callback, "COPY_FAILED", e.message ?: "Failed to import photo.")
            }
        }
    }

    private fun copyUriToCache(uri: Uri): Pair<File, String> {
        val resolver = contentResolver
        val mime = resolver.getType(uri)?.lowercase(Locale.ROOT)
        if (mime != null && !mime.startsWith("image/") && mime != "application/octet-stream") {
            throw IllegalArgumentException("Selected item is not an image.")
        }

        var rawDisplayName: String? = null
        var declaredSize: Long = -1L

        resolver.query(
            uri,
            arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE),
            null,
            null,
            null
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (nameIdx >= 0) {
                    rawDisplayName = cursor.getString(nameIdx)
                }
                val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
                if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) {
                    declaredSize = cursor.getLong(sizeIdx)
                }
            }
        }

        if (declaredSize > MAX_PHOTO_BYTES) {
            throw IllegalStateException("Selected image exceeds 48 MiB limit.")
        }

        val sanitizedDisplayName = sanitizeDisplayName(rawDisplayName)
        val ext = resolveExtension(mime, sanitizedDisplayName)
        val finalDisplayName = sanitizedDisplayName ?: "photo_${System.currentTimeMillis()}.$ext"
        val safeStem = sanitizeFileStem(finalDisplayName)

        val dir = File(cacheDir, PICKED_PHOTOS_DIR).apply { mkdirs() }
        val uniqueName = "${System.currentTimeMillis()}_${fileSequence.incrementAndGet()}_${safeStem}.$ext"
        val outFile = File(dir, uniqueName)

        // Defense-in-depth against path traversal.
        val canonicalDir = dir.canonicalPath
        val canonicalOut = outFile.canonicalPath
        if (!canonicalOut.startsWith("$canonicalDir${File.separator}")) {
            throw SecurityException("Invalid output photo path.")
        }

        try {
            var totalBytes = 0L
            val buffer = ByteArray(COPY_BUFFER_BYTES)
            resolver.openInputStream(uri)?.use { input ->
                FileOutputStream(outFile).use { output ->
                    while (true) {
                        val read = input.read(buffer)
                        if (read < 0) break
                        totalBytes += read
                        if (totalBytes > MAX_PHOTO_BYTES) {
                            throw IllegalStateException("Selected image exceeds 48 MiB limit.")
                        }
                        output.write(buffer, 0, read)
                    }
                    output.flush()
                }
            } ?: throw IllegalStateException("Unable to open image stream.")

            if (totalBytes <= 0L) {
                throw IllegalStateException("Selected image is empty.")
            }

            // Validate image headers without allocating bitmap pixel memory.
            val bounds = BitmapFactory.Options().apply {
                inJustDecodeBounds = true
            }
            BitmapFactory.decodeFile(outFile.absolutePath, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) {
                throw IllegalStateException("Selected file is not a supported image.")
            }
        } catch (t: Throwable) {
            outFile.delete()
            throw t
        }

        prunePickedPhotosCache(dir, keepFile = outFile)
        return Pair(outFile, finalDisplayName)
    }

    private fun sanitizeDisplayName(raw: String?): String? {
        if (raw.isNullOrBlank()) return null
        val leaf = raw
            .substringAfterLast('/')
            .substringAfterLast('\\')
            .replace(controlCharacters, "")
            .trim()
            .trimStart('.')
        if (leaf.isEmpty() || leaf == "." || leaf == "..") return null
        return if (leaf.length > 80) leaf.take(80) else leaf
    }

    private fun resolveExtension(mime: String?, displayName: String?): String {
        if (mime != null) {
            val fromMime = MimeTypeMap.getSingleton()
                .getExtensionFromMimeType(mime)
                ?.lowercase(Locale.ROOT)
                ?.replace(invalidExtensionCharacters, "")
            if (!fromMime.isNullOrEmpty() && fromMime.length <= 8) {
                return fromMime
            }
        }
        val fromName = displayName
            ?.substringAfterLast('.', missingDelimiterValue = "")
            ?.lowercase(Locale.ROOT)
            ?.replace(invalidExtensionCharacters, "")
        if (!fromName.isNullOrEmpty() && ALLOWED_IMAGE_EXTENSIONS.contains(fromName)) {
            return fromName
        }
        return "jpg"
    }

    private fun sanitizeFileStem(displayName: String): String {
        val withoutExt = displayName.substringBeforeLast('.', displayName)
        val cleaned = withoutExt
            .replace(invalidStemCharacters, "_")
            .replace(repeatedUnderscores, "_")
            .trim('_', '-', '.')
        if (cleaned.isEmpty()) return "photo"
        return if (cleaned.length > 48) cleaned.take(48) else cleaned
    }

    private fun resolveVisionPhoto(rawPath: String): File {
        val file = resolveAllowedMediaFile(rawPath)
        val length = file.length()
        if (length <= 0L || length > MAX_PHOTO_BYTES) {
            throw IllegalArgumentException("Photo size out of allowed range.")
        }
        return file
    }

    private fun visionPhotoBounds(file: File): BitmapFactory.Options {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) {
            throw IllegalArgumentException("Unsupported or corrupted image file.")
        }
        return bounds
    }

    private fun encodePhotoForVision(rawPath: String): Map<String, Any> {
        val file = resolveVisionPhoto(rawPath)
        val bounds = visionPhotoBounds(file)
        val longEdge = maxOf(bounds.outWidth, bounds.outHeight)
        val detectedMime = bounds.outMimeType?.lowercase(Locale.ROOT)
        val passthroughMime = when (detectedMime) {
            "image/png", "image/jpeg", "image/webp", "image/gif" -> detectedMime
            "image/jpg" -> "image/jpeg"
            else -> null
        }
        // Preserve crisp lossless pixels for moderately sized PNG/JPEG/WEBP/GIF
        // (e.g. screenshots with small text), otherwise resize + JPEG-compress.
        if (passthroughMime != null &&
            file.length() <= VISION_RAW_PASSTHROUGH_BYTES &&
            longEdge <= VISION_MAX_LONG_EDGE_PX
        ) {
            val rawBytes = file.readBytes()
            val b64 = Base64.encodeToString(rawBytes, Base64.NO_WRAP)
            return mapOf("mimeType" to passthroughMime, "base64" to b64)
        }

        val decoded = BitmapFactory.decodeFile(file.absolutePath, visionDecodeOptions(longEdge))
            ?: throw IllegalStateException("Failed to decode image.")
        val encoded = mutableMapOf<String, Any>(
            "mimeType" to "image/jpeg", "base64" to encodeVisionJpeg(decoded)
        )
        // Screenshots may be sliced. Leave animated and other formats on the
        // existing whole-image path.
        if (longEdge > VISION_MAX_LONG_EDGE_PX &&
            (detectedMime == "image/png" || detectedMime == "image/jpeg" || detectedMime == "image/jpg")
        ) {
            encoded["sliceWidth"] = bounds.outWidth
            encoded["sliceHeight"] = bounds.outHeight
        }
        return encoded
    }

    @Suppress("DEPRECATION") // The two-argument region decoder supports Android API 24–30.
    private fun encodePhotoSlicesForVision(rawPath: String, count: Int): List<Map<String, String>> {
        if (count !in 2..VISION_MAX_SLICES) return emptyList()
        val file = resolveVisionPhoto(rawPath)
        val decoder = BitmapRegionDecoder.newInstance(file.absolutePath, false)
            ?: return emptyList()
        try {
            val vertical = decoder.height >= decoder.width
            val longEdge = maxOf(decoder.width, decoder.height)
            val shortEdge = minOf(decoder.width, decoder.height)
            val overlap = VISION_SLICE_OVERLAP_PX / 2
            return List(count) { index ->
                val start = (longEdge.toLong() * index / count).toInt() -
                    if (index == 0) 0 else overlap
                val end = (longEdge.toLong() * (index + 1) / count).toInt() +
                    if (index == count - 1) 0 else overlap
                val region = if (vertical) Rect(0, start, shortEdge, end)
                    else Rect(start, 0, end, shortEdge)
                val decoded = decoder.decodeRegion(
                    region, visionDecodeOptions(maxOf(region.width(), region.height()))
                ) ?: throw IllegalStateException("Failed to decode photo slice.")
                mapOf("mimeType" to "image/jpeg", "base64" to encodeVisionJpeg(decoded))
            }
        } finally {
            decoder.recycle()
        }
    }

    private fun visionDecodeOptions(longEdge: Int): BitmapFactory.Options {
        var sampleSize = 1
        while ((longEdge / (sampleSize * 2)) >= VISION_MAX_LONG_EDGE_PX) {
            sampleSize *= 2
        }
        return BitmapFactory.Options().apply {
            inSampleSize = sampleSize
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
    }

    private fun encodeVisionJpeg(decoded: Bitmap): String {
        var scaled: Bitmap = decoded
        try {
            val curLong = maxOf(decoded.width, decoded.height)
            if (curLong > VISION_MAX_LONG_EDGE_PX) {
                val ratio = VISION_MAX_LONG_EDGE_PX.toFloat() / curLong.toFloat()
                val targetW = (decoded.width * ratio).toInt().coerceAtLeast(1)
                val targetH = (decoded.height * ratio).toInt().coerceAtLeast(1)
                scaled = Bitmap.createScaledBitmap(decoded, targetW, targetH, true)
                if (scaled !== decoded) decoded.recycle()
            }
            val out = object : ByteArrayOutputStream(64 * 1024) {
                fun toBase64(): String = Base64.encodeToString(buf, 0, count, Base64.NO_WRAP)
            }
            scaled.compress(Bitmap.CompressFormat.JPEG, VISION_JPEG_QUALITY, out)
            return out.toBase64()
        } finally {
            if (scaled !== decoded && !scaled.isRecycled) {
                scaled.recycle()
            }
            if (!decoded.isRecycled) {
                decoded.recycle()
            }
        }
    }

    private fun saveGeneratedMediaFile(
        base64Data: String,
        mimeType: String,
        isSpriteSheetForGif: Boolean
    ): Pair<File, String> {
        val dir = File(cacheDir, PICKED_PHOTOS_DIR).apply { mkdirs() }
        val seq = fileSequence.incrementAndGet()
        val ts = System.currentTimeMillis()
        val cleanMime = mimeType.lowercase(Locale.ROOT)
        val isSprite = isSpriteSheetForGif && cleanMime != "image/gif"
        val ext = when (cleanMime) {
            "image/gif" -> "gif"
            "image/png" -> "png"
            "image/webp" -> "webp"
            else -> "jpg"
        }
        val fileName = if (isSprite) "luna_gif_${ts}_${seq}.gif" else "luna_img_${ts}_${seq}.$ext"
        val outFile = File(dir, fileName)
        val decodedFile = File.createTempFile("luna_media_", ".tmp", dir)
        var committed = false
        try {
            writeBase64Media(base64Data, decodedFile)
            if (isSprite) {
                val sprite = decodeGifSprite(decodedFile)
                try {
                    outFile.outputStream().buffered().use { out ->
                        encodeSpriteSheetToAnimatedGif(sprite, delayCentiseconds = 26, out = out)
                    }
                } finally {
                    sprite.recycle()
                }
            } else if (!decodedFile.renameTo(outFile)) {
                throw IllegalStateException("Failed to commit generated media.")
            }
            committed = true
        } finally {
            decodedFile.delete()
            if (!committed) outFile.delete()
        }
        prunePickedPhotosCache(dir, keepFile = outFile)
        return Pair(outFile, fileName)
    }

    private fun writeBase64Media(data: String, target: File) {
        val source = object : InputStream() {
            private var offset = 0

            override fun read(): Int = if (offset < data.length) data[offset++].code and 0xFF else -1

            override fun read(bytes: ByteArray, start: Int, count: Int): Int {
                if (count == 0) return 0
                if (offset >= data.length) return -1
                val length = minOf(count, data.length - offset)
                for (i in 0 until length) {
                    bytes[start + i] = data[offset + i].code.toByte()
                }
                offset += length
                return length
            }
        }
        Base64InputStream(source, Base64.DEFAULT).use { input ->
            target.outputStream().use { output ->
                val buffer = ByteArray(COPY_BUFFER_BYTES)
                var total = 0L
                while (true) {
                    val count = input.read(buffer)
                    if (count < 0) break
                    total += count
                    if (total > MAX_PHOTO_BYTES) {
                        throw IllegalArgumentException("Generated media exceeds 48 MiB limit.")
                    }
                    output.write(buffer, 0, count)
                }
                if (total == 0L) throw IllegalArgumentException("Generated media is empty.")
            }
        }
    }

    private fun decodeGifSprite(file: File): Bitmap {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        if (bounds.outWidth < 2 || bounds.outHeight < 2) {
            throw IllegalArgumentException("Invalid GIF sprite sheet dimensions.")
        }
        var sample = 1
        val longestSide = maxOf(bounds.outWidth, bounds.outHeight)
        while (longestSide / sample > GIF_MAX_SPRITE_SIDE_PX) {
            sample *= 2
        }
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        return BitmapFactory.decodeFile(file.absolutePath, options)
            ?: throw IllegalStateException("Failed to decode GIF sprite sheet.")
    }

    /**
     * Slices a 2x2 generated animation sprite sheet into 4 cleanly trimmed
     * frames and encodes a standards-compliant infinitely looping GIF89a.
     */
    private fun encodeSpriteSheetToAnimatedGif(
        sprite: Bitmap,
        delayCentiseconds: Int,
        out: OutputStream
    ) {
        val halfW = sprite.width / 2
        val halfH = sprite.height / 2
        require(halfW > 0 && halfH > 0) { "Invalid decoded GIF sprite sheet dimensions." }
        val trimX = (halfW * 0.03f).toInt().coerceAtMost(halfW / 8)
        val trimY = (halfH * 0.03f).toInt().coerceAtMost(halfH / 8)
        val cellW = halfW - trimX * 2
        val cellH = halfH - trimY * 2

        val scale = minOf(1.0f, GIF_MAX_FRAME_SIDE_PX.toFloat() / maxOf(cellW, cellH))
        val frameW = (cellW * scale).toInt().coerceAtLeast(16)
        val frameH = (cellH * scale).toInt().coerceAtLeast(16)

        val quadrants = arrayOf(
            Pair(trimX, trimY),
            Pair(halfW + trimX, trimY),
            Pair(trimX, halfH + trimY),
            Pair(halfW + trimX, halfH + trimY)
        )

        // GIF89a Header
        out.write("GIF89a".toByteArray(StandardCharsets.US_ASCII))
        writeLe16(out, frameW)
        writeLe16(out, frameH)
        // Global Color Table Flag (1) + Color Resolution (7) + Sort (0) + Size (7 -> 256 colors)
        out.write(0xF7)
        out.write(0x00) // Background color index
        out.write(0x00) // Pixel aspect ratio

        // 256-color fixed web/smooth palette: 6x6x6 RGB cube (0..215) + 40 grayscale levels (216..255)
        for (r in 0 until 6) {
            for (g in 0 until 6) {
                for (b in 0 until 6) {
                    out.write((r * 255) / 5)
                    out.write((g * 255) / 5)
                    out.write((b * 255) / 5)
                }
            }
        }
        for (i in 0 until 40) {
            val v = (i * 255) / 39
            out.write(v)
            out.write(v)
            out.write(v)
        }

        // NETSCAPE2.0 Infinite Loop Application Extension
        out.write(byteArrayOf(0x21, 0xFF.toByte(), 0x0B))
        out.write("NETSCAPE2.0".toByteArray(StandardCharsets.US_ASCII))
        out.write(byteArrayOf(0x03, 0x01, 0x00, 0x00, 0x00))

        val pixels = IntArray(frameW * frameH)
        val indices = ByteArray(frameW * frameH)
        val lzwTable = IntArray(8192)

        val frame = Bitmap.createBitmap(frameW, frameH, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(frame)
        val paint = Paint(Paint.FILTER_BITMAP_FLAG)
        val dest = Rect(0, 0, frameW, frameH)
        val src = Rect()
        try {
            for ((qx, qy) in quadrants) {
                src.set(qx, qy, qx + cellW, qy + cellH)
                frame.eraseColor(0)
                canvas.drawBitmap(sprite, src, dest, paint)
                frame.getPixels(pixels, 0, frameW, 0, 0, frameW, frameH)
                for (i in pixels.indices) {
                    val argb = pixels[i]
                    val r = (argb ushr 16) and 0xFF
                    val g = (argb ushr 8) and 0xFF
                    val b = argb and 0xFF
                    // Use high-resolution grayscale ramp for near-neutral pixels.
                    val spread = maxOf(r, maxOf(g, b)) - minOf(r, minOf(g, b))
                    indices[i] = if (spread <= 10) {
                        val luma = (r * 77 + g * 150 + b * 29) ushr 8
                        (216 + (luma * 39 + 127) / 255).toByte()
                    } else {
                        val ri = (r * 5 + 127) / 255
                        val gi = (g * 5 + 127) / 255
                        val bi = (b * 5 + 127) / 255
                        (ri * 36 + gi * 6 + bi).toByte()
                    }
                }
                // Graphic Control Extension
                out.write(byteArrayOf(0x21, 0xF9.toByte(), 0x04, 0x04))
                writeLe16(out, delayCentiseconds)
                out.write(0x00) // transparent index (unused)
                out.write(0x00) // block terminator

                // Image Descriptor
                out.write(0x2C)
                writeLe16(out, 0)
                writeLe16(out, 0)
                writeLe16(out, frameW)
                writeLe16(out, frameH)
                out.write(0x00) // no local color table

                // LZW Image Data (minCodeSize = 8)
                writeGifLzw8(out, indices, lzwTable)
            }
        } finally {
            frame.recycle()
        }

        out.write(0x3B) // GIF Trailer
    }

    private fun writeLe16(out: OutputStream, value: Int) {
        out.write(value and 0xFF)
        out.write((value ushr 8) and 0xFF)
    }

    private fun writeGifLzw8(out: OutputStream, indices: ByteArray, table: IntArray) {
        val minCodeSize = 8
        val clearCode = 256
        val eoiCode = 257
        out.write(minCodeSize)

        val subBlock = ByteArray(255)
        var subLen = 0
        var bitBuf = 0
        var bitCount = 0

        fun flushSubBlock() {
            if (subLen > 0) {
                out.write(subLen)
                out.write(subBlock, 0, subLen)
                subLen = 0
            }
        }

        fun emitCode(code: Int, width: Int) {
            bitBuf = bitBuf or (code shl bitCount)
            bitCount += width
            while (bitCount >= 8) {
                subBlock[subLen++] = (bitBuf and 0xFF).toByte()
                bitBuf = bitBuf ushr 8
                bitCount -= 8
                if (subLen == 255) flushSubBlock()
            }
        }

        // Each slot packs a 20-bit prefix/pixel key and its 12-bit code.
        // Dictionary codes start at 258, so zero marks an unused slot.
        val slotMask = table.size - 1
        var nextCode = eoiCode + 1
        var codeWidth = minCodeSize + 1

        fun resetDict() {
            table.fill(0)
            nextCode = eoiCode + 1
            codeWidth = minCodeSize + 1
        }

        resetDict()
        emitCode(clearCode, codeWidth)
        if (indices.isNotEmpty()) {
            var prefix = indices[0].toInt() and 0xFF
            for (i in 1 until indices.size) {
                val k = indices[i].toInt() and 0xFF
                val key = (prefix shl 8) or k
                var slot = (key * 2654435761L).toInt() ushr 19
                var entry = table[slot]
                while (entry != 0 && entry ushr 12 != key) {
                    slot = (slot + 1) and slotMask
                    entry = table[slot]
                }
                if (entry != 0) {
                    prefix = entry and 4095
                } else {
                    emitCode(prefix, codeWidth)
                    if (nextCode < 4096) {
                        table[slot] = (key shl 12) or nextCode++
                        if (nextCode > (1 shl codeWidth) && codeWidth < 12) {
                            codeWidth++
                        }
                    } else {
                        emitCode(clearCode, codeWidth)
                        resetDict()
                    }
                    prefix = k
                }
            }
            emitCode(prefix, codeWidth)
        }
        emitCode(eoiCode, codeWidth)
        if (bitCount > 0) {
            subBlock[subLen++] = (bitBuf and 0xFF).toByte()
        }
        flushSubBlock()
        out.write(0x00) // sub-block terminator
    }

    private fun prunePickedPhotosCache(dir: File, keepFile: File?) {
        val files = dir.listFiles() ?: return
        val cutoffMs = System.currentTimeMillis() - MAX_CACHE_AGE_MS
        val keepPath = keepFile?.absolutePath

        val activeFiles = mutableListOf<File>()
        for (file in files) {
            if (keepPath != null && file.absolutePath == keepPath) {
                activeFiles.add(file)
                continue
            }
            if (!file.isFile || file.lastModified() < cutoffMs) {
                file.delete()
            } else {
                activeFiles.add(file)
            }
        }

        // Sort newest-first; keep keepFile (if any) and prune oldest files past count or byte caps.
        activeFiles.sortByDescending { it.lastModified() }
        var keptCount = 0
        var keptBytes = 0L
        for (file in activeFiles) {
            val size = file.length().coerceAtLeast(0L)
            val isKeep = keepPath != null && file.absolutePath == keepPath
            if (isKeep || (keptCount < MAX_CACHED_PHOTOS && keptBytes + size <= MAX_CACHE_TOTAL_BYTES)) {
                keptCount++
                keptBytes += size
            } else {
                file.delete()
            }
        }
    }
}
