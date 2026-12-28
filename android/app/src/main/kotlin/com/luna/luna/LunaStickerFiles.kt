package com.luna.luna

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.content.Context
import android.os.Build
import android.system.Os
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.security.MessageDigest
import java.util.UUID
import kotlin.math.roundToInt

internal class LunaStickerFiles(private val context: Context, private val maxBytes: Long) {
    private data class Format(val mime: String, val extension: String, val animated: Boolean = false)
    private data class Dimensions(val width: Int, val height: Int)

    fun importPhotos(uris: List<Uri>, known: List<String>, remaining: Int, ai: Boolean): Map<String, Any> =
        stage(uris.map { uri ->
            { context.contentResolver.openInputStream(uri) ?: throw IOException("Image is unavailable.") }
        }, known, remaining, ai)

    fun savePhoto(file: File, known: List<String>, remaining: Int): Map<String, Any> =
        stage(listOf({ file.inputStream() }), known, remaining, ai = false)

    private fun stage(
        sources: List<() -> InputStream>,
        knownHashes: List<String>,
        remaining: Int,
        ai: Boolean,
    ): Map<String, Any> {
        val root = File(context.filesDir, "luna_stickers")
        val dir = (if (ai) File(root, "ai") else root).apply { mkdirs() }
        check(dir.isDirectory) { "Sticker directory is unavailable." }
        val known = knownHashes.toMutableSet()
        val items = mutableListOf<Map<String, Any>>()
        var unreadable = false
        // Stage one extra unique image so SQLite can report an actual overflow.
        try {
            for (open in sources) {
                val staged = try {
                    stageOne(dir, open, known)
                } catch (_: IOException) {
                    unreadable = true
                    continue
                } catch (_: SecurityException) {
                    unreadable = true
                    continue
                }
                if (staged != null) {
                    items.add(staged)
                    if (items.size > remaining) break
                }
            }
        } catch (error: Exception) {
            for (item in items) {
                File(item.getValue("path") as String).delete()
                File(item.getValue("thumbPath") as String).delete()
            }
            throw error
        }
        return mapOf("items" to items, "unreadable" to unreadable)
    }

    private fun stageOne(
        dir: File,
        open: () -> InputStream,
        known: MutableSet<String>
    ): Map<String, Any>? {
        val incoming = File.createTempFile("sticker_", ".import", dir)
        val id = UUID.randomUUID().toString()
        val thumb = File(dir, "$id.thumb.png")
        var original: File? = null
        var finished = false
        try {
            val digest = MessageDigest.getInstance("SHA-256")
            open().use { input ->
                FileOutputStream(incoming).use { out ->
                    var total = 0L
                    val buffer = ByteArray(32 * 1024)
                    while (true) {
                        val count = input.read(buffer)
                        if (count < 0) break
                        total += count
                        if (total > maxBytes) throw IOException("Image exceeds the file size limit.")
                        digest.update(buffer, 0, count)
                        out.write(buffer, 0, count)
                    }
                    out.fd.sync()
                }
            }
            val sha = digest.digest().joinToString("") { "%02x".format(it) }
            if (sha in known) return null
            val format = readFormat(incoming)
            val dimensions = writeThumbnail(incoming, thumb, format.animated)
            val image = File(dir, "$id.${format.extension}")
            original = image
            Os.rename(incoming.path, image.path)
            known.add(sha)
            finished = true
            return mapOf(
                "id" to id, "path" to image.absolutePath, "thumbPath" to thumb.absolutePath,
                "mimeType" to format.mime, "animated" to format.animated,
                "width" to dimensions.width, "height" to dimensions.height, "sha256" to sha
            )
        } finally {
            incoming.delete()
            if (!finished) {
                original?.delete()
                thumb.delete()
            }
        }
    }

    private fun readFormat(file: File): Format = RandomAccessFile(file, "r").use { input ->
        val header = ByteArray(32)
        val count = input.read(header)
        if (count < 12) throw IOException("Incomplete image header.")
        fun tag(offset: Int, length: Int) = String(header, offset, length, Charsets.US_ASCII)
        when {
            header.copyOf(8).contentEquals(byteArrayOf(-119, 80, 78, 71, 13, 10, 26, 10)) ->
                Format("image/png", "png")
            header[0].toInt() == -1 && header[1].toInt() == -40 && header[2].toInt() == -1 ->
                Format("image/jpeg", "jpg")
            tag(0, 6) in setOf("GIF87a", "GIF89a") -> Format("image/gif", "gif", hasMultipleGifFrames(input))
            tag(0, 4) == "RIFF" && tag(8, 4) == "WEBP" ->
                Format("image/webp", "webp", count > 20 && tag(12, 4) == "VP8X" && (header[20].toInt() and 2) != 0)
            tag(0, 2) == "BM" -> Format("image/bmp", "bmp")
            tag(4, 4) == "ftyp" && tag(8, 4) in setOf("avif", "avis") -> Format("image/avif", "avif")
            tag(4, 4) == "ftyp" && tag(8, 4) in setOf("mif1", "heic", "heix", "hevc", "hevx", "msf1") ->
                Format("image/heif", "heif")
            else -> throw IOException("Unsupported sticker image.")
        }
    }

    private fun hasMultipleGifFrames(input: RandomAccessFile): Boolean {
        fun skipColorTable(flags: Int) {
            if ((flags and 0x80) != 0) input.skipBytes(3 * (2 shl (flags and 7)))
        }
        fun skipBlocks() {
            while (true) {
                val size = input.readUnsignedByte()
                if (size == 0) return
                input.skipBytes(size)
            }
        }
        input.seek(10L)
        val flags = input.readUnsignedByte()
        input.skipBytes(2)
        skipColorTable(flags)
        var frames = 0
        while (true) {
            when (input.readUnsignedByte()) {
                0x2c -> {
                    if (++frames == 2) return true
                    input.skipBytes(8)
                    skipColorTable(input.readUnsignedByte())
                    input.readUnsignedByte() // LZW minimum code size.
                    skipBlocks()
                }
                0x21 -> {
                    input.readUnsignedByte() // Extension label.
                    skipBlocks()
                }
                0x3b -> return false
                else -> throw IOException("Invalid GIF block.")
            }
        }
    }

    private fun writeThumbnail(file: File, target: File, animated: Boolean): Dimensions {
        var width = 0
        var height = 0
        val edge = 384
        val bitmap = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                width = info.size.width
                height = info.size.height
                if (animated && maxOf(width, height) > 4096) throw IOException("Animated sticker is too large.")
                val scale = minOf(1.0, edge.toDouble() / maxOf(width, height))
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                decoder.setTargetSize((width * scale).roundToInt().coerceAtLeast(1), (height * scale).roundToInt().coerceAtLeast(1))
            }
        } else {
            val orientation = LunaImageExif.readOrientation(file)
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(file.path, bounds)
            val swap = LunaImageExif.swapsAxes(orientation)
            width = if (swap) bounds.outHeight else bounds.outWidth
            height = if (swap) bounds.outWidth else bounds.outHeight
            if (width <= 0 || height <= 0 || (animated && maxOf(width, height) > 4096)) {
                throw IOException("Unsupported sticker image dimensions.")
            }
            val options = BitmapFactory.Options().apply {
                inSampleSize = Integer.highestOneBit((maxOf(width, height) / edge).coerceAtLeast(1))
            }
            val raw = BitmapFactory.decodeFile(file.path, options)
                ?: throw IOException("Unable to decode sticker.")
            LunaImageExif.applyOrientation(raw, orientation)
        }
        try {
            FileOutputStream(target).use { output ->
                if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, output)) {
                    throw IOException("Unable to write sticker thumbnail.")
                }
                output.fd.sync()
            }
        } finally {
            bitmap.recycle()
        }
        return Dimensions(width, height)
    }
}
