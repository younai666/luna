package com.luna.luna

import android.content.Context
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.nio.charset.StandardCharsets
import java.util.Arrays
import java.util.TimeZone
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * Direct JNI bridge into `librust_lib_luna.so` for headless background execution
 * (detached chat replies, image generation, proactive ticks, RemoteInput quick replies,
 * and boot schedule recovery) without starting a Flutter engine.
 */
internal object LunaNativeBridge {
    private const val TAG = "LunaNativeBridge"
    private val libraryLoaded = AtomicBoolean(false)
    private val dispatcherIndex = AtomicInteger(0)

    /**
     * Thread-safe bounded concurrency executor for background Rust invocations.
     * Limits parallel wakes (e.g. same-second multi-role alarms) to 3 workers while
     * allowing independent roles to progress concurrently.
     */
    val boundedDispatcher: ExecutorService = Executors.newFixedThreadPool(3) { runnable ->
        Thread(runnable, "luna-native-${dispatcherIndex.incrementAndGet()}").apply {
            isDaemon = true
        }
    }

    fun ensureLoaded() {
        if (libraryLoaded.get()) return
        synchronized(this) {
            if (!libraryLoaded.get()) {
                System.loadLibrary("rust_lib_luna")
                libraryLoaded.set(true)
            }
        }
    }

    private external fun nativeExecuteDetachedJob(
        storageDir: ByteArray,
        textVaultJson: ByteArray,
        imageVaultJson: ByteArray,
        jobId: ByteArray
    ): ByteArray

    private external fun nativeDream(
        storageDir: ByteArray,
        cardId: ByteArray,
        textVaultJson: ByteArray?,
        nowMs: Long,
        localOffsetMinutes: Int
    ): ByteArray

    // A null vault is a local planning request, never a provider call.
    fun dream(context: Context, cardId: String, execute: Boolean): JSONObject {
        ensureLoaded()
        val text = if (execute) LunaVaultAccess.loadVaultPayloadJsonBytes(context, "text") else null
        return try {
            val now = System.currentTimeMillis()
            val result = parseJsonObject(nativeDream(
                context.filesDir.path.toByteArray(), cardId.toByteArray(), text, now, localOffsetMinutes(now)
            ))
            check(result.getBoolean("ok")) { "Memory reflection failed" }
            result
        } finally {
            text?.fill(0)
        }
    }

    private external fun nativeExecuteProactiveTick(
        storageDir: ByteArray,
        textVaultJson: ByteArray,
        imageVaultJson: ByteArray,
        cardId: ByteArray,
        nowMs: Long,
        localOffsetMinutes: Int
    ): ByteArray

    private external fun nativeRegisterDetachedJob(storageDir: ByteArray, jobId: ByteArray): ByteArray

    private external fun nativeExecuteGroupProactiveTick(
        storageDir: ByteArray,
        textVaultJson: ByteArray,
        imageVaultJson: ByteArray,
        groupId: ByteArray,
        waveId: ByteArray,
        nowMs: Long,
        localOffsetMinutes: Int
    ): ByteArray

    private external fun nativeLoadGroupProactiveSchedule(
        storageDir: ByteArray,
        groupId: ByteArray,
        nowMs: Long,
        localOffsetMinutes: Int
    ): ByteArray

    private external fun nativeStopDetachedJob(storageDir: ByteArray, jobId: ByteArray, error: ByteArray): ByteArray

    private external fun nativeListProactiveSchedules(
        storageDir: ByteArray,
        nowMs: Long,
        localOffsetMinutes: Int
    ): ByteArray

    private external fun nativeGetDetachedJobStatus(
        storageDir: ByteArray,
        jobId: ByteArray
    ): ByteArray

    private external fun nativeFinalizeInboxMedia(
        storageDir: ByteArray,
        eventId: ByteArray,
        finalPath: ByteArray
    ): ByteArray

    fun localOffsetMinutes(nowMs: Long = System.currentTimeMillis()): Int =
        TimeZone.getDefault().getOffset(nowMs) / 60_000

    fun executeDetachedJob(context: Context, jobId: String): JSONObject {
        val result = withVaultAndNative(context) { storageDirBytes, textBytes, imageBytes ->
            nativeExecuteDetachedJob(storageDirBytes, textBytes, imageBytes, jobId.toByteArray())
        }
        return finalizeGeneratedSpriteIfNeeded(context, result)
    }

    fun executeProactiveTick(
        context: Context,
        cardId: String,
        nowMs: Long = System.currentTimeMillis()
    ): JSONObject {
        val offset = localOffsetMinutes(nowMs)
        return withVaultAndNative(context) { storageDirBytes, textBytes, imageBytes ->
            nativeExecuteProactiveTick(
                storageDirBytes,
                textBytes,
                imageBytes,
                cardId.toByteArray(StandardCharsets.UTF_8),
                nowMs,
                offset
            )
        }
    }

    fun registerDetachedJob(context: Context, jobId: String): JSONObject {
        ensureLoaded()
        val result = parseJsonObject(nativeRegisterDetachedJob(context.filesDir.path.toByteArray(), jobId.toByteArray()))
        check(result.getBoolean("ok")) { result.getString("error_message") }
        return result
    }

    fun executeGroupProactiveTick(context: Context, groupId: String, waveId: String): JSONObject {
        val nowMs = System.currentTimeMillis()
        return withVaultAndNative(context) { storageDir, textVault, imageVault ->
            nativeExecuteGroupProactiveTick(
                storageDir, textVault, imageVault, groupId.toByteArray(), waveId.toByteArray(),
                nowMs, localOffsetMinutes(nowMs)
            )
        }
    }

    fun loadGroupProactiveSchedule(context: Context, groupId: String): JSONObject {
        ensureLoaded()
        val nowMs = System.currentTimeMillis()
        return parseJsonObject(nativeLoadGroupProactiveSchedule(
            context.filesDir.absolutePath.toByteArray(), groupId.toByteArray(),
            nowMs, localOffsetMinutes(nowMs)
        ))
    }

    fun stopDetachedJob(context: Context, jobId: String, error: String) {
        ensureLoaded()
        val result = parseJsonObject(nativeStopDetachedJob(context.filesDir.path.toByteArray(), jobId.toByteArray(), error.toByteArray()))
        check(result.getBoolean("ok")) { result.getString("error_message") }
    }

    fun listProactiveSchedules(
        context: Context,
        nowMs: Long = System.currentTimeMillis()
    ): JSONObject {
        ensureLoaded()
        val storageDirBytes = context.filesDir.absolutePath.toByteArray(StandardCharsets.UTF_8)
        val raw = nativeListProactiveSchedules(storageDirBytes, nowMs, localOffsetMinutes(nowMs))
        return parseJsonObject(raw)
    }

    fun getDetachedJobStatus(context: Context, jobId: String): JSONObject? {
        ensureLoaded()
        val storageDirBytes = context.filesDir.absolutePath.toByteArray(StandardCharsets.UTF_8)
        val raw = nativeGetDetachedJobStatus(
            storageDirBytes,
            jobId.toByteArray(StandardCharsets.UTF_8)
        )
        if (raw.isEmpty()) return null
        val parsed = parseJsonObject(raw)
        check(parsed.getBoolean("ok")) { parsed.getString("error_message") }
        return if (parsed.getBoolean("found")) parsed else null
    }

    fun finalizeInboxMedia(context: Context, eventId: String, finalPath: String): JSONObject {
        ensureLoaded()
        val storageDirBytes = context.filesDir.absolutePath.toByteArray(StandardCharsets.UTF_8)
        val raw = nativeFinalizeInboxMedia(
            storageDirBytes,
            eventId.toByteArray(StandardCharsets.UTF_8),
            finalPath.toByteArray(StandardCharsets.UTF_8)
        )
        return parseJsonObject(raw)
    }

    private inline fun withVaultAndNative(
        context: Context,
        call: (storageDirBytes: ByteArray, textBytes: ByteArray, imageBytes: ByteArray) -> ByteArray
    ): JSONObject {
        ensureLoaded()
        ProviderVpnObserver.syncVpnStateOnce(context)
        val storageDirBytes = context.filesDir.absolutePath.toByteArray(StandardCharsets.UTF_8)
        var textBytes = ByteArray(0)
        var imageBytes = ByteArray(0)
        return try {
            textBytes = LunaVaultAccess.loadVaultPayloadJsonBytes(context, "text")
            imageBytes = LunaVaultAccess.loadVaultPayloadJsonBytes(context, "image")
            val responseBytes = call(storageDirBytes, textBytes, imageBytes)
            parseJsonObject(responseBytes)
        } finally {
            Arrays.fill(textBytes, 0.toByte())
            Arrays.fill(imageBytes, 0.toByte())
        }
    }

    private fun finalizeGeneratedSpriteIfNeeded(
        context: Context,
        result: JSONObject
    ): JSONObject {
        if (!result.optBoolean("ok", false)) return result
        if (!result.optBoolean("generated_image_is_sprite_sheet", false)) return result
        val spritePath = result.optText("generated_image_path")
        val eventId = result.optText("event_id")
        if (spritePath.isBlank() || eventId.isBlank()) return result
        val spriteFile = File(spritePath)
        if (!spriteFile.isFile) return result

        return try {
            val dir = spriteFile.parentFile ?: return result
            val gifFile = File(dir, "luna_gif_${System.currentTimeMillis()}.gif")
            val tmpFile = File.createTempFile("luna_gif_", ".tmp", dir)
            try {
                val sprite = LunaGifEncoder.decodeGifSprite(spriteFile)
                try {
                    tmpFile.outputStream().buffered().use { out ->
                        LunaGifEncoder.encodeSpriteSheetToAnimatedGif(
                            sprite,
                            delayCentiseconds = 26,
                            out = out
                        )
                    }
                } finally {
                    sprite.recycle()
                }
                if (!tmpFile.renameTo(gifFile)) {
                    throw IllegalStateException("Failed to commit animated GIF.")
                }
            } finally {
                tmpFile.delete()
            }
            try {
                val finalizeResp = finalizeInboxMedia(context, eventId, gifFile.absolutePath)
                check(finalizeResp.getBoolean("ok")) { finalizeResp.optText("error_message", "Inbox event disappeared.") }
            } catch (error: Exception) {
                gifFile.delete()
                throw error
            }
            result.put("generated_image_path", gifFile.absolutePath)
            result.put("generated_image_mime", "image/gif")
            result.put("generated_image_is_sprite_sheet", false)
            result
        } catch (t: Exception) {
            Log.w(TAG, "Sprite-to-GIF conversion failed; keeping raw generated image", t)
            result
        }
    }

    private fun parseJsonObject(bytes: ByteArray): JSONObject {
        if (bytes.isEmpty()) return JSONObject()
        val text = String(bytes, StandardCharsets.UTF_8)
        return JSONObject(text)
    }
}

internal fun JSONObject.optText(key: String, fallback: String = ""): String =
    if (isNull(key)) fallback else optString(key, fallback)

internal fun JSONObject.optNullableLong(key: String): Long? =
    if (isNull(key)) null else optLong(key, -1L).takeIf { it > 0L }
