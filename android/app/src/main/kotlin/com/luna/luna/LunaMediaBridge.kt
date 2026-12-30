package com.luna.luna

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import androidx.core.graphics.scale
import android.graphics.BitmapFactory
import android.graphics.BitmapRegionDecoder
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.system.Os
import android.util.Base64
import android.util.Base64InputStream
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import androidx.core.content.IntentCompat
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.io.IOException
import java.io.OutputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.charset.StandardCharsets
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger

internal class LunaMediaBridge(private val activity: Activity, private val tasks: LunaChannelTasks) {
    companion object {
        private const val MEDIA_CHANNEL = "com.luna.luna/media"
        private const val REQ_PICK_PHOTO = 4102
        private const val REQ_SAVE_PHOTO = 4103
        private const val REQ_EXPORT_LOG = 4104
        private const val REQ_CAPTURE_PHOTO = 4106
        private const val REQ_IMPORT_STICKERS = 4107
        private const val REQ_MEDIA_PERMISSION = 4108
        private const val REQ_IMPORT_CHARACTER_CARDS = 4109
        private const val REQ_EXPORT_CHARACTER_CARDS = 4110
        private const val MAX_CHARACTER_FILE_BYTES = 96 * 1024 * 1024
        private const val CHARACTER_INITIAL_SIZE = 128
        private const val PICKED_PHOTOS_DIR = "picked_photos"
        private const val VISION_SPOOL_DIR = "luna_vision_spool"
        private const val GEN_SPOOL_DIR = "luna_gen_spool"
        private const val CAMERA_DIR = "luna_camera"
        private const val BACKGROUNDS_DIR = "luna_backgrounds"
        private const val MAX_PHOTO_BYTES = 48L * 1024L * 1024L
        private const val MAX_CACHE_TOTAL_BYTES = 128L * 1024L * 1024L
        private const val MAX_CACHED_PHOTOS = 24
        private const val MAX_CACHE_AGE_MS = 24L * 60L * 60L * 1000L
        private const val SPOOL_MAX_TOTAL_BYTES = 64L * 1024L * 1024L
        private const val SPOOL_MAX_AGE_MS = 30L * 60L * 1000L
        private const val COPY_BUFFER_BYTES = 16 * 1024
        private const val VISION_MAX_LONG_EDGE_PX = 1536
        private const val VISION_RAW_PASSTHROUGH_BYTES = 1536L * 1024L
        private const val VISION_JPEG_QUALITY = 86
        private const val VISION_SLICE_OVERLAP_PX = 24
        private const val VISION_MAX_SLICES = 4

        private val backgroundLock = Any()
        private val controlCharacters = Regex("[\\p{Cntrl}]")
        private val invalidExtensionCharacters = Regex("[^a-z0-9]")
        private val invalidStemCharacters = Regex("[^A-Za-z0-9_-]")
        private val repeatedUnderscores = Regex("_+")

        private val ALLOWED_IMAGE_EXTENSIONS = setOf(
            "jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "bmp", "avif"
        )
    }

    private enum class Acquisition(val requestCode: Int) {
        PHOTO(REQ_PICK_PHOTO), CAMERA(REQ_CAPTURE_PHOTO), STICKERS(REQ_IMPORT_STICKERS)
    }

    private data class StickerOptions(val known: List<String>, val remaining: Int, val ai: Boolean)
    private data class SharedStickers(val id: Int, val uris: List<Uri>)
    private data class MediaRequest(
        val operation: Acquisition,
        val result: MethodChannel.Result,
        val stickers: StickerOptions? = null,
    )

    private var pendingMedia: MediaRequest? = null
    private var pendingCapture: Pair<File, Uri>? = null
    private var pendingPhotoSave: Pair<String, MethodChannel.Result>? = null
    private var pendingLogExport: Pair<ByteArray, MethodChannel.Result>? = null
    private var pendingCharacterImport: MethodChannel.Result? = null
    private var pendingCharacterExport: Pair<ByteArray, MethodChannel.Result>? = null

    private val fileSequence = AtomicInteger(0)
    private val stickerFiles = LunaStickerFiles(activity, MAX_PHOTO_BYTES)
    private var channel: MethodChannel? = null
    private val pendingShares = ArrayDeque<SharedStickers>()
    private var shareSequence = 0

    fun acceptShareIntent(intent: Intent): Boolean {
        val action = intent.action
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return false
        val uris = try {
            buildSet {
                val clips = intent.clipData
                if (clips != null) {
                    for (index in 0 until clips.itemCount) {
                        clips.getItemAt(index).uri?.takeIf { it.scheme == "content" }?.let(::add)
                    }
                }
                val extras = if (action == Intent.ACTION_SEND_MULTIPLE) {
                    IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
                } else {
                    listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
                }
                extras.filterIsInstance<Uri>().filterTo(this) { it.scheme == "content" }
            }.toList()
        } catch (_: RuntimeException) {
            emptyList()
        }
        pendingShares.addLast(SharedStickers(++shareSequence, uris))
        channel?.invokeMethod("sharedStickersAvailable", null)
        return true
    }

    fun configure(flutterEngine: FlutterEngine) {
        val mediaChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            MEDIA_CHANNEL
        )
        channel = mediaChannel
        mediaChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "pickPhoto" -> beginMedia(
                    MediaRequest(Acquisition.PHOTO, result),
                    requirePermission = call.argument<Boolean>("requireGalleryPermission") == true,
                )
                "capturePhoto" -> beginMedia(MediaRequest(Acquisition.CAMERA, result))
                "pendingSharedStickers" -> result.success(pendingShares.firstOrNull()?.id)
                "dismissSharedStickers" -> {
                    val id = call.argument<Int>("shareId")
                    pendingShares.removeAll { it.id == id }
                    result.success(null)
                }
                "importStickers", "savePhotoAsSticker", "importSharedStickers" -> {
                    val options = StickerOptions(
                        call.argument<List<String>>("knownSha256") ?: emptyList(),
                        (call.argument<Int>("remaining") ?: 0).coerceIn(0, 200),
                        call.argument<String>("scope") == "ai",
                    )
                    if (call.method == "importStickers") {
                        // ACTION_OPEN_DOCUMENT grants access only to selected URIs.
                        beginMedia(
                            MediaRequest(Acquisition.STICKERS, result, options),
                            requirePermission = false,
                        )
                    } else if (call.method == "importSharedStickers") {
                        val share = pendingShares.firstOrNull { it.id == call.argument<Int>("shareId") }
                        if (share == null || share.uris.isEmpty()) {
                            result.error("STICKER_IMPORT_FAILED", "No readable shared image.", null)
                        } else {
                            runStickerImport(result) {
                                stickerFiles.importPhotos(share.uris, options.known, options.remaining, options.ai)
                            }
                        }
                    } else {
                        val path = call.argument<String>("path")
                        if (path.isNullOrBlank()) {
                            result.error("INVALID_ARGS", "Missing photo path.", null)
                        } else {
                            runStickerImport(result) {
                                stickerFiles.savePhoto(resolveAllowedMediaFile(path), options.known, options.remaining)
                            }
                        }
                    }
                }
                "encodePhotoForVision", "encodePhotoSlicesForVision" -> {
                    val path = call.argument<String>("path")
                    val jobId = call.argument<String>("jobId")
                    if (path.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing photo path.", null)
                        return@setMethodCallHandler
                    }
                    tasks.executeIo(tasks.mediaExecutor) {
                        try {
                            val compact = call.argument<Boolean>("compactJpeg") == true
                            val preferFile = call.argument<Boolean>("preferFile") == true
                            val destination = when {
                                jobId != null -> LunaDetachedJobFiles.mediaDirectory(activity, jobId)
                                preferFile && !compact -> visionSpoolDirectory()
                                else -> null
                            }
                            val encoded = if (call.method == "encodePhotoForVision") {
                                encodePhotoForVision(path, destination, compact)
                            } else {
                                encodePhotoSlicesForVision(path, call.argument<Int>("count") ?: 0, destination)
                            }
                            tasks.postSuccess(result, encoded)
                        } catch (e: Exception) {
                            tasks.postError(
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
                        activity.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED
                    ) {
                        if (pendingPhotoSave != null) {
                            result.error("SAVE_PHOTO", "Another save is awaiting permission.", null)
                        } else {
                            pendingPhotoSave = path to result
                            activity.requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), REQ_SAVE_PHOTO)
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
                "pickCharacterCardFile" -> pickCharacterCardFile(result)
                "saveCharacterCardFile" -> saveCharacterCardFile(
                    requireNotNull(call.argument<String>("name")),
                    requireNotNull(call.argument<String>("mimeType")),
                    requireNotNull(call.argument<ByteArray>("bytes")),
                    result,
                )
                "prepareCharacterCardArtwork" -> {
                    val path = requireNotNull(call.argument<String>("path"))
                    val initial = requireNotNull(call.argument<String>("initial"))
                    tasks.executeIo(tasks.mediaExecutor) {
                        try {
                            tasks.postSuccess(result, prepareCharacterCardArtwork(path, initial))
                        } catch (_: IOException) {
                            tasks.postError(result, "CARD_AVATAR", "无法读取角色头像")
                        } catch (_: IllegalArgumentException) {
                            tasks.postError(result, "CARD_AVATAR", "角色头像文件无效")
                        } catch (_: SecurityException) {
                            tasks.postError(result, "CARD_AVATAR", "无法访问角色头像")
                        }
                    }
                }
                "saveGeneratedMedia" -> {
                    val filePath = call.argument<String>("filePath")
                    val b64 = call.argument<String>("base64")
                    val mime = call.argument<String>("mimeType") ?: "image/png"
                    val isSprite = call.argument<Boolean>("isSpriteSheetForGif") ?: false
                    if (filePath.isNullOrBlank() && b64.isNullOrBlank()) {
                        result.error("INVALID_ARGS", "Missing generated image payload.", null)
                        return@setMethodCallHandler
                    }
                    tasks.executeIo(tasks.mediaExecutor) {
                        try {
                            val saved = if (!filePath.isNullOrBlank()) {
                                saveGeneratedMediaFromFile(filePath, mime, isSprite)
                            } else {
                                saveGeneratedMediaFile(requireNotNull(b64), mime, isSprite)
                            }
                            tasks.postSuccess(
                                result,
                                mapOf(
                                    "path" to saved.first.absolutePath,
                                    "name" to saved.second
                                )
                            )
                        } catch (e: Exception) {
                            tasks.postError(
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
    }

    fun interruptPicker() {
        pendingMedia?.let { request ->
            pendingMedia = null
            request.result.success(null)
        }
        releaseCapture()?.delete()
        pendingCharacterImport?.success(null)
        pendingCharacterImport = null
    }

    fun interruptExports() {
        pendingPhotoSave?.let { (_, callback) ->
            pendingPhotoSave = null
            callback.error("SAVE_PHOTO", "Save request was interrupted.", null)
        }
        pendingLogExport?.let { (_, callback) ->
            pendingLogExport = null
            callback.error("EXPORT_LOG", "Export request was interrupted.", null)
        }
        pendingCharacterExport?.second?.success(null)
        pendingCharacterExport = null
    }

    fun persistBackgroundImage(sourcePath: String, slot: String): String =
        synchronized(backgroundLock) { persistBackgroundImageFile(sourcePath, slot).absolutePath }

    fun deleteBackgroundImage(slot: String, onlyPath: String?) {
        synchronized(backgroundLock) { deleteBackgroundImageSlot(slot, onlyPath) }
    }

    fun clearPickedPhotosCache(): Pair<Int, Long> {
        val dir = File(activity.cacheDir, PICKED_PHOTOS_DIR)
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
            val bgDir = File(activity.filesDir, BACKGROUNDS_DIR).apply { mkdirs() }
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
        File(activity.filesDir, BACKGROUNDS_DIR).listFiles()?.forEach { file ->
            if (file.isFile && file.extension == "img" && file.name.startsWith("${slot}_bg_") &&
                (onlyPath == null || file.absolutePath == onlyPath)) {
                Os.remove(file.path)
            }
        }
    }

    fun scheduleSilentCacheMaintenance(pruneVault: () -> Unit) {
        try {
            tasks.executeIo(tasks.mediaExecutor) {
                val photoDir = File(activity.cacheDir, PICKED_PHOTOS_DIR)
                if (photoDir.isDirectory) {
                    prunePickedPhotosCache(photoDir, keepFile = null)
                }
                val cutoff = System.currentTimeMillis() - MAX_CACHE_AGE_MS
                File(activity.cacheDir, CAMERA_DIR).listFiles()?.forEach { file ->
                    if (file.lastModified() < cutoff) file.delete()
                }
                // A recreated Activity may still have a writer for either directory.
                synchronized(backgroundLock) {
                    File(activity.filesDir, BACKGROUNDS_DIR).listFiles()?.forEach { file ->
                        if (file.extension == "tmp" && "_bg_" in file.name && file.isFile) {
                            file.delete()
                        }
                    }
                }
                pruneVault()
            }
        } catch (_: Exception) {
            // Best-effort silent maintenance.
        }
    }

    private fun beginMedia(request: MediaRequest, requirePermission: Boolean = true) {
        if (pendingMedia != null) {
            request.result.error("ALREADY_ACTIVE", "A media picker is already open.", null)
            return
        }
        pendingMedia = request
        val permissions = permissionsFor(request.operation)
        if (requirePermission && !hasMediaPermission(permissions)) {
            activity.requestPermissions(permissions, REQ_MEDIA_PERMISSION)
        } else {
            launchMedia(request.operation)
        }
    }

    private fun permissionsFor(operation: Acquisition): Array<String> = when {
        operation == Acquisition.CAMERA -> arrayOf(Manifest.permission.CAMERA)
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> arrayOf(
            Manifest.permission.READ_MEDIA_IMAGES,
            Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
        )
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> arrayOf(Manifest.permission.READ_MEDIA_IMAGES)
        else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
    }

    private fun hasMediaPermission(permissions: Array<String>): Boolean =
        permissions.any { activity.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    private fun launchMedia(operation: Acquisition) {
        try {
            when (operation) {
                Acquisition.PHOTO -> launchPhotoPicker()
                Acquisition.CAMERA -> launchCamera()
                Acquisition.STICKERS -> activity.startActivityForResult(
                    Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                        type = "image/*"
                        addCategory(Intent.CATEGORY_OPENABLE)
                        putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                    },
                    operation.requestCode,
                )
            }
        } catch (error: Exception) {
            releaseCapture()?.delete()
            failPendingMedia(
                if (operation == Acquisition.CAMERA) "CAMERA_UNAVAILABLE" else "PICKER_UNAVAILABLE",
                error.message ?: "Unable to open media activity.",
            )
        }
    }

    @Suppress("DEPRECATION")
    private fun launchCamera() {
        val dir = File(activity.cacheDir, CAMERA_DIR).apply { mkdirs() }
        val file = File.createTempFile("capture_", ".jpg", dir)
        val uri = try {
            FileProvider.getUriForFile(activity, "${activity.packageName}.updates", file)
        } catch (error: IllegalArgumentException) {
            file.delete()
            throw error
        }
        pendingCapture = file to uri
        activity.startActivityForResult(Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
            putExtra(MediaStore.EXTRA_OUTPUT, uri)
            clipData = ClipData.newRawUri("Luna camera", uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        }, REQ_CAPTURE_PHOTO)
    }

    private fun releaseCapture(): File? {
        val (file, uri) = pendingCapture ?: return null
        pendingCapture = null
        activity.revokeUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        return file
    }

    @Suppress("DEPRECATION")
    private fun launchPhotoPicker() {
        val primaryIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Intent(MediaStore.ACTION_PICK_IMAGES).apply {
                type = "image/*"
            }
        } else {
            createFallbackGetContentIntent()
        }

        try {
            activity.startActivityForResult(primaryIntent, REQ_PICK_PHOTO)
        } catch (e: ActivityNotFoundException) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) throw e
            activity.startActivityForResult(createFallbackGetContentIntent(), REQ_PICK_PHOTO)
        }
    }

    private fun createFallbackGetContentIntent(): Intent {
        return Intent(Intent.ACTION_GET_CONTENT).apply {
            type = "image/*"
            addCategory(Intent.CATEGORY_OPENABLE)
        }
    }

    private fun failPendingMedia(code: String, message: String) {
        val request = pendingMedia ?: return
        pendingMedia = null
        request.result.error(code, message, null)
    }

    fun onRequestPermissionsResult(requestCode: Int, grantResults: IntArray) {
        if (requestCode == REQ_MEDIA_PERMISSION) {
            val request = pendingMedia ?: return
            if (hasMediaPermission(permissionsFor(request.operation))) {
                launchMedia(request.operation)
            } else {
                val code = if (request.operation == Acquisition.CAMERA) {
                    "CAMERA_PERMISSION_DENIED"
                } else {
                    "GALLERY_PERMISSION_DENIED"
                }
                failPendingMedia(code, "Media permission denied.")
            }
            return
        }
        if (requestCode != REQ_SAVE_PHOTO) return
        val (path, callback) = pendingPhotoSave ?: return
        pendingPhotoSave = null
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            saveOriginalToGallery(path, callback)
        } else {
            callback.error("SAVE_PHOTO", "Gallery permission denied.", null)
        }
    }

    private fun resolveAllowedMediaFile(
        rawPath: String,
        cacheOnly: Boolean = false,
        allowAvatar: Boolean = false
    ): File {
        val file = File(rawPath).canonicalFile
        val picked = File(activity.cacheDir.canonicalFile, PICKED_PHOTOS_DIR)
        val inAllowedRoot = file.path.startsWith(picked.path + File.separator) ||
            (!cacheOnly && listOf("luna_chat_media", "luna_group_media").any { directory ->
                file.path.startsWith(File(activity.filesDir, directory).canonicalPath + File.separator)
            }) ||
            (allowAvatar && file.path.startsWith(
                File(activity.filesDir, "luna_avatars").canonicalPath + File.separator
            ))
        require(file.isFile && inAllowedRoot) {
            "Access denied for photo path."
        }
        return file
    }

    private fun saveOriginalToGallery(path: String, result: MethodChannel.Result) {
        tasks.executeIo(tasks.mediaExecutor) {
            try {
                val source = resolveAllowedMediaFile(path)
                val extension = source.extension.lowercase(Locale.ROOT)
                val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
                require(extension in ALLOWED_IMAGE_EXTENSIONS && mime?.startsWith("image/") == true)
                writeSharedFile(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI, source.name, mime,
                    "${Environment.DIRECTORY_PICTURES}/Luna"
                ) { out -> source.inputStream().buffered().use { it.copyTo(out) } }
                tasks.postSuccess(result, null)
            } catch (_: Exception) {
                tasks.postError(result, "SAVE_PHOTO", "Could not save original photo.")
            }
        }
    }

    private fun exportDiagnostics(data: ByteArray, result: MethodChannel.Result) {
        val filename = "Luna-logs-${System.currentTimeMillis()}.txt"
        if (Build.VERSION.SDK_INT >= 29) {
            tasks.executeIo(tasks.mediaExecutor) {
                try {
                    writeSharedFile(MediaStore.Downloads.EXTERNAL_CONTENT_URI, filename, "text/plain", Environment.DIRECTORY_DOWNLOADS) {
                        it.write(data)
                    }
                    tasks.postSuccess(result, "downloads")
                } catch (_: Exception) {
                    tasks.postError(result, "EXPORT_LOG", "Could not write diagnostics.")
                }
            }
        } else if (pendingLogExport != null) {
            result.error("EXPORT_LOG", "Another export is open.", null)
        } else {
            pendingLogExport = data to result
            try {
                activity.startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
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

    private fun pickCharacterCardFile(result: MethodChannel.Result) {
        check(pendingCharacterImport == null)
        pendingCharacterImport = result
        try {
            activity.startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
            }, REQ_IMPORT_CHARACTER_CARDS)
        } catch (_: ActivityNotFoundException) {
            pendingCharacterImport = null
            result.error("CARD_PICK", "设备没有可用的文件选择器", null)
        }
    }

    private fun saveCharacterCardFile(
        name: String, mimeType: String, bytes: ByteArray, result: MethodChannel.Result,
    ) {
        check(pendingCharacterExport == null)
        pendingCharacterExport = bytes to result
        try {
            activity.startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = mimeType
                putExtra(Intent.EXTRA_TITLE, name)
            }, REQ_EXPORT_CHARACTER_CARDS)
        } catch (_: ActivityNotFoundException) {
            pendingCharacterExport = null
            result.error("CARD_SAVE", "设备没有可用的文件保存面板", null)
        }
    }

    private fun copyCharacterCardToCache(uri: Uri): File {
        val resolver = activity.contentResolver
        var complete = false
        val file = File.createTempFile("luna_card_", ".import", activity.cacheDir)
        try {
            val input = resolver.openInputStream(uri) ?: throw IOException()
            input.use { source ->
                file.outputStream().use { output ->
                    val buffer = ByteArray(COPY_BUFFER_BYTES)
                    var total = 0
                    while (true) {
                        val size = source.read(buffer)
                        if (size == -1) break
                        total += size
                        require(total <= MAX_CHARACTER_FILE_BYTES)
                        output.write(buffer, 0, size)
                    }
                }
            }
            complete = true
            return file
        } finally {
            if (!complete) file.delete()
        }
    }

    private fun prepareCharacterCardArtwork(path: String, initial: String): ByteArray {
        if (path.isEmpty()) {
            val size = CHARACTER_INITIAL_SIZE
            val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
            try {
                val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    color = Color.WHITE
                    textAlign = Paint.Align.CENTER
                    textSize = 62f
                    typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
                }
                Canvas(bitmap).drawText(initial, size / 2f, (size - paint.ascent() - paint.descent()) / 2f, paint)
                val pixels = IntArray(size * size)
                bitmap.getPixels(pixels, 0, size, 0, 0, size, size)
                return ByteArray(pixels.size) { Color.alpha(pixels[it]).toByte() }
            } finally {
                bitmap.recycle()
            }
        }

        val root = File(activity.filesDir, "luna_avatars").canonicalFile
        val file = File(path).canonicalFile
        require(file.parentFile == root && file.isFile)
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, options)
        require(options.outWidth > 0 && options.outHeight > 0)
        val longest = maxOf(options.outWidth, options.outHeight)
        options.inJustDecodeBounds = false
        options.inSampleSize = if (longest <= 4096) 1 else 2 * Integer.highestOneBit((longest - 1) / 4096)
        val decoded = requireNotNull(BitmapFactory.decodeFile(file.absolutePath, options))
        val bitmap = LunaImageExif.applyOrientation(decoded, LunaImageExif.readOrientation(file))
        try {
            val output = ByteArrayOutputStream()
            if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, output)) throw IOException()
            return output.toByteArray()
        } finally {
            bitmap.recycle()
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
        val resolver = activity.contentResolver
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


    fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == REQ_IMPORT_CHARACTER_CARDS) {
            val callback = pendingCharacterImport ?: return
            pendingCharacterImport = null
            val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
            if (uri == null) {
                callback.success(null)
            } else {
                tasks.executeIo(tasks.mediaExecutor) {
                    try {
                        tasks.postSuccess(callback, copyCharacterCardToCache(uri).absolutePath)
                    } catch (_: IllegalArgumentException) {
                        tasks.postError(callback, "CARD_PICK", "角色卡文件超过 96 MiB")
                    } catch (_: SecurityException) {
                        tasks.postError(callback, "CARD_PICK", "无法访问所选角色卡文件")
                    } catch (_: IOException) {
                        tasks.postError(callback, "CARD_PICK", "无法读取所选角色卡文件")
                    }
                }
            }
            return
        }
        if (requestCode == REQ_EXPORT_CHARACTER_CARDS) {
            val (bytes, callback) = pendingCharacterExport ?: return
            pendingCharacterExport = null
            val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
            if (uri == null) {
                callback.success(null)
            } else {
                tasks.executeIo(tasks.mediaExecutor) {
                    try {
                        val output = activity.contentResolver.openOutputStream(uri) ?: throw IOException()
                        output.use { it.write(bytes) }
                        tasks.postSuccess(callback, true)
                    } catch (_: SecurityException) {
                        tasks.postError(callback, "CARD_SAVE", "无法访问角色卡保存位置")
                    } catch (_: IOException) {
                        tasks.postError(callback, "CARD_SAVE", "无法写入角色卡文件")
                    }
                }
            }
            return
        }
        if (requestCode == REQ_EXPORT_LOG) {
            val (bytes, callback) = pendingLogExport ?: return
            pendingLogExport = null
            val target = if (resultCode == Activity.RESULT_OK) data?.data else null
            if (target == null) {
                callback.success(null)
            } else {
                tasks.executeIo(tasks.mediaExecutor) {
                    try {
                        val out = activity.contentResolver.openOutputStream(target) ?: error("Could not open destination.")
                        out.use { it.write(bytes) }
                        tasks.postSuccess(callback, "document")
                    } catch (_: Exception) {
                        tasks.postError(callback, "EXPORT_LOG", "Could not write diagnostics.")
                    }
                }
            }
            return
        }
        val request = pendingMedia ?: return
        if (requestCode != request.operation.requestCode) return
        pendingMedia = null
        val captureUri = pendingCapture?.second
        val capture = if (request.operation == Acquisition.CAMERA) releaseCapture() else null
        if (resultCode != Activity.RESULT_OK) {
            capture?.delete()
            request.result.success(null)
            return
        }
        if (request.operation == Acquisition.STICKERS) {
            val uris = buildSet<Uri> {
                data?.data?.let { add(it) }
                data?.clipData?.let { clips ->
                    for (index in 0 until clips.itemCount) clips.getItemAt(index).uri?.let { add(it) }
                }
            }
            if (uris.isEmpty()) {
                request.result.success(null)
            } else {
                val options = checkNotNull(request.stickers)
                runStickerImport(request.result) {
                    stickerFiles.importPhotos(uris.toList(), options.known, options.remaining, options.ai)
                }
            }
            return
        }

        val uri = if (request.operation == Acquisition.CAMERA) captureUri else data?.data
        if (uri == null) {
            request.result.error("COPY_FAILED", "The selected photo is unavailable.", null)
            return
        }
        tasks.executeIo(tasks.mediaExecutor) {
            try {
                val (file, name) = copyUriToCache(uri)
                tasks.postSuccess(request.result, mapOf("path" to file.absolutePath, "name" to name))
            } catch (e: Exception) {
                tasks.postError(request.result, "COPY_FAILED", e.message ?: "Failed to import photo.")
            } finally {
                capture?.delete()
            }
        }
    }

    private fun runStickerImport(result: MethodChannel.Result, load: () -> Map<String, Any>) {
        tasks.executeIo(tasks.mediaExecutor) {
            try {
                tasks.postSuccess(result, load())
            } catch (error: Exception) {
                tasks.postError(result, "STICKER_IMPORT_FAILED", error.message ?: "Unable to import stickers.")
            }
        }
    }

    private fun copyUriToCache(uri: Uri): Pair<File, String> {
        val resolver = activity.contentResolver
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

        val dir = File(activity.cacheDir, PICKED_PHOTOS_DIR).apply { mkdirs() }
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
        val file = resolveAllowedMediaFile(rawPath, allowAvatar = true)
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

    private fun encodePhotoForVision(rawPath: String, destination: File?, compactJpeg: Boolean): Map<String, Any> {
        val file = resolveVisionPhoto(rawPath)
        val bounds = visionPhotoBounds(file)
        val orientation = LunaImageExif.readOrientation(file)
        val swap = LunaImageExif.swapsAxes(orientation)
        val uprightW = if (swap) bounds.outHeight else bounds.outWidth
        val uprightH = if (swap) bounds.outWidth else bounds.outHeight
        val longEdge = maxOf(uprightW, uprightH)
        val detectedMime = bounds.outMimeType?.lowercase(Locale.ROOT)
        val passthroughMime = when (detectedMime) {
            "image/png", "image/jpeg", "image/webp", "image/gif" -> detectedMime
            "image/jpg" -> "image/jpeg"
            else -> null
        }
        // Preserve crisp lossless pixels for moderately sized PNG/JPEG/WEBP/GIF
        // (e.g. screenshots with small text), otherwise resize + JPEG-compress.
        // Skip raw passthrough when EXIF requests rotation so VLMs see upright pixels.
        if (!compactJpeg && passthroughMime != null &&
            !LunaImageExif.needsTransform(orientation) &&
            file.length() <= VISION_RAW_PASSTHROUGH_BYTES &&
            longEdge <= VISION_MAX_LONG_EDGE_PX
        ) {
            return writeVisionPhoto(passthroughMime, destination) { output ->
                file.inputStream().use { it.copyTo(output) }
            }
        }

        val rawDecoded = BitmapFactory.decodeFile(file.absolutePath, visionDecodeOptions(longEdge))
            ?: throw IllegalStateException("Failed to decode image.")
        val decoded = LunaImageExif.applyOrientation(rawDecoded, orientation)
        if (compactJpeg) return encodeVisionJpeg(decoded, destination, compact = true)
        val encoded = encodeVisionJpeg(decoded, destination).toMutableMap()
        // Screenshots may be sliced. Leave animated and other formats on the
        // existing whole-image path.
        if (longEdge > VISION_MAX_LONG_EDGE_PX &&
            (detectedMime == "image/png" || detectedMime == "image/jpeg" || detectedMime == "image/jpg")
        ) {
            encoded["sliceWidth"] = uprightW
            encoded["sliceHeight"] = uprightH
        }
        return encoded
    }

    @Suppress("DEPRECATION") // The two-argument region decoder supports Android API 24–30.
    private fun encodePhotoSlicesForVision(
        rawPath: String, count: Int, destination: File?
    ): List<Map<String, Any>> {
        if (count !in 2..VISION_MAX_SLICES) return emptyList()
        val file = resolveVisionPhoto(rawPath)
        val orientation = LunaImageExif.readOrientation(file)
        val swap = LunaImageExif.swapsAxes(orientation)
        val decoder = BitmapRegionDecoder.newInstance(file.absolutePath, false)
        try {
            val rawW = decoder.width
            val rawH = decoder.height
            val uprightW = if (swap) rawH else rawW
            val uprightH = if (swap) rawW else rawH
            val vertical = uprightH >= uprightW
            val longEdge = maxOf(uprightW, uprightH)
            val shortEdge = minOf(uprightW, uprightH)
            val overlap = VISION_SLICE_OVERLAP_PX / 2
            return List(count) { index ->
                val start = (longEdge.toLong() * index / count).toInt() -
                    if (index == 0) 0 else overlap
                val end = (longEdge.toLong() * (index + 1) / count).toInt() +
                    if (index == count - 1) 0 else overlap
                val uprightRegion = if (vertical) Rect(0, start, shortEdge, end)
                    else Rect(start, 0, end, shortEdge)
                val rawRegion = LunaImageExif.toRawRegion(uprightRegion, rawW, rawH, orientation)
                val rawSlice = decoder.decodeRegion(
                    rawRegion, visionDecodeOptions(maxOf(rawRegion.width(), rawRegion.height()))
                ) ?: throw IllegalStateException("Failed to decode photo slice.")
                val decoded = LunaImageExif.applyOrientation(rawSlice, orientation)
                encodeVisionJpeg(decoded, destination)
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

    private fun encodeVisionJpeg(decoded: Bitmap, destination: File?, compact: Boolean = false): Map<String, Any> {
        var scaled: Bitmap = decoded
        try {
            val curLong = maxOf(decoded.width, decoded.height)
            val edge = if (compact) 960 else VISION_MAX_LONG_EDGE_PX
            if (curLong > edge) {
                val ratio = edge.toFloat() / curLong.toFloat()
                val targetW = (decoded.width * ratio).toInt().coerceAtLeast(1)
                val targetH = (decoded.height * ratio).toInt().coerceAtLeast(1)
                scaled = decoded.scale(targetW, targetH)
            }
            return writeVisionPhoto("image/jpeg", destination) { output ->
                // Qwen realtime accepts JPEG only, at most 256 KiB after base64.
                if (compact) {
                    val frame = ByteArrayOutputStream()
                    for (quality in intArrayOf(80, 60, 40, 25)) {
                        frame.reset()
                        check(scaled.compress(Bitmap.CompressFormat.JPEG, quality, frame))
                        if (frame.size() <= 192 * 1024) break
                    }
                    check(frame.size() <= 192 * 1024) { "Realtime image too large." }
                    frame.writeTo(output)
                } else {
                    check(scaled.compress(Bitmap.CompressFormat.JPEG, VISION_JPEG_QUALITY, output)) {
                        "Failed to compress photo."
                    }
                }
            }
        } finally {
            if (scaled !== decoded) scaled.recycle()
            decoded.recycle()
        }
    }

    private fun writeVisionPhoto(
        mime: String, destination: File?, write: (OutputStream) -> Unit
    ): Map<String, Any> {
        if (destination == null) {
            val output = object : ByteArrayOutputStream(64 * 1024) {
                fun toBase64(): String = Base64.encodeToString(buf, 0, count, Base64.NO_WRAP)
            }
            write(output)
            return mapOf("mimeType" to mime, "base64" to output.toBase64())
        }
        destination.mkdirs()
        val file = File.createTempFile("vision_", ".bin", destination)
        try {
            FileOutputStream(file).use { output ->
                write(output)
                output.fd.sync()
            }
        } catch (error: Exception) {
            file.delete()
            throw error
        }
        return mapOf("mimeType" to mime, "path" to file.absolutePath, "byteLength" to file.length())
    }

    private fun visionSpoolDirectory(): File {
        val dir = File(activity.filesDir, VISION_SPOOL_DIR).apply { mkdirs() }
        pruneSpoolDirectory(dir)
        return dir
    }

    private fun pruneSpoolDirectory(dir: File) {
        val files = dir.listFiles() ?: return
        val cutoffMs = System.currentTimeMillis() - SPOOL_MAX_AGE_MS
        val active = mutableListOf<File>()
        for (file in files) {
            if (!file.isFile || file.lastModified() < cutoffMs) {
                file.delete()
            } else {
                active.add(file)
            }
        }
        active.sortByDescending { it.lastModified() }
        var total = 0L
        for (file in active) {
            val size = file.length().coerceAtLeast(0L)
            if (total + size <= SPOOL_MAX_TOTAL_BYTES) {
                total += size
            } else {
                file.delete()
            }
        }
    }

    private fun saveGeneratedMediaFromFile(
        rawPath: String,
        mimeType: String,
        isSpriteSheetForGif: Boolean
    ): Pair<File, String> {
        val spoolRoot = File(activity.filesDir, GEN_SPOOL_DIR).canonicalFile
        val srcFile = File(rawPath).canonicalFile
        require(srcFile.isFile && srcFile.path.startsWith(spoolRoot.path + File.separator)) {
            "Access denied for generated media path."
        }
        val size = srcFile.length()
        require(size in 1L..MAX_PHOTO_BYTES) {
            "Generated media size out of allowed range."
        }
        return commitGeneratedMedia(srcFile, mimeType, isSpriteSheetForGif)
    }

    private fun saveGeneratedMediaFile(
        base64Data: String,
        mimeType: String,
        isSpriteSheetForGif: Boolean
    ): Pair<File, String> {
        val dir = File(activity.cacheDir, PICKED_PHOTOS_DIR).apply { mkdirs() }
        val decodedFile = File.createTempFile("luna_media_", ".tmp", dir)
        try {
            writeBase64Media(base64Data, decodedFile)
        } catch (error: Exception) {
            decodedFile.delete()
            throw error
        }
        return commitGeneratedMedia(decodedFile, mimeType, isSpriteSheetForGif)
    }

    private fun commitGeneratedMedia(
        decodedFile: File,
        mimeType: String,
        isSpriteSheetForGif: Boolean
    ): Pair<File, String> {
        val dir = File(activity.cacheDir, PICKED_PHOTOS_DIR).apply { mkdirs() }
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
        var committed = false
        try {
            if (isSprite) {
                val sprite = LunaGifEncoder.decodeGifSprite(decodedFile)
                try {
                    outFile.outputStream().buffered().use { out ->
                        LunaGifEncoder.encodeSpriteSheetToAnimatedGif(sprite, delayCentiseconds = 26, out = out)
                    }
                } finally {
                    sprite.recycle()
                }
            } else if (!decodedFile.renameTo(outFile)) {
                decodedFile.inputStream().buffered().use { input ->
                    outFile.outputStream().buffered().use { output ->
                        input.copyTo(output, COPY_BUFFER_BYTES)
                    }
                }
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
