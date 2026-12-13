package com.luna.luna

import android.media.*
import android.os.Handler
import android.os.Looper
import io.flutter.plugin.common.MethodChannel
import kotlin.math.max

/** One response, streamed mono 24 kHz PCM. Drain acknowledges audible frames, not network EOF. */
internal class LunaCallOutput(speed: Float) {
    private val handler = Handler(Looper.getMainLooper())
    private val queue = ArrayDeque<ByteArray>()
    private var offset = 0
    private var bytes = 0
    private var drain: MethodChannel.Result? = null
    private val track = AudioTrack.Builder()
        .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
        .setAudioFormat(AudioFormat.Builder().setSampleRate(24000).setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
        .setBufferSizeInBytes(max(9600, 2 * AudioTrack.getMinBufferSize(24000, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)))
        .setTransferMode(AudioTrack.MODE_STREAM).build()
    init {
        try {
            if (speed != 1f) track.playbackParams = PlaybackParams().setPitch(1f).setSpeed(speed)
            track.play()
        } catch (e: Exception) { track.release(); throw e }
    }
    private val pump = object : Runnable {
        override fun run() {
            while (queue.isNotEmpty()) {
                val data = queue.first()
                val count = track.write(data, offset, data.size - offset, AudioTrack.WRITE_NON_BLOCKING)
                if (count < 0) { failed = true; break }
                offset += count
                if (offset != data.size) { handler.postDelayed(this, 10); return }
                queue.removeFirst(); offset = 0
            }
            val result = drain ?: return
            if (!failed && track.playbackHeadPosition < bytes / 2) { handler.postDelayed(this, 15); return }
            drain = null
            result.success(!failed && bytes > 0)
        }
    }
    private var failed = false
    fun write(data: ByteArray) {
        check(!failed && drain == null && data.size % 2 == 0 && bytes + data.size <= 8 * 1024 * 1024)
        if (data.isEmpty()) return
        bytes += data.size
        queue.addLast(data)
        if (queue.size == 1) pump.run()
    }
    fun finish(result: MethodChannel.Result) {
        check(drain == null)
        // AudioTrack does not begin rendering below its start threshold.
        if (!failed && bytes > 0 && bytes < track.bufferSizeInFrames * 2) {
            write(ByteArray(track.bufferSizeInFrames * 2 - bytes))
        }
        drain = result
        handler.removeCallbacks(pump)
        pump.run()
    }
    fun stop(): Int {
        handler.removeCallbacks(pump)
        val ms = track.playbackHeadPosition / 24
        track.pause(); track.flush(); track.release()
        drain?.success(false); drain = null
        return ms
    }
}
