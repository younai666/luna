package com.luna.luna

import android.annotation.SuppressLint
import android.media.*
import android.media.audiofx.AcousticEchoCanceler
import android.os.Handler
import android.os.Looper
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder.LITTLE_ENDIAN
import kotlin.concurrent.thread
import kotlin.math.*

/** 20 ms mono frames. Keep the beginning of each utterance, not the entire call. */
internal class LunaRecorder(private val call: Boolean, private val liveRate: Int, private val emit: (String, Any?) -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var running = true
    @Volatile var muted = false
    @Volatile private var finish: ((ByteArray?) -> Unit)? = null
    private val pcm = ByteArrayOutputStream()
    private val lead = ArrayDeque<ByteArray>()
    private var speaking = false
    private var quiet = 0
    private var loud = 0
    private var floor = 140.0
    private var frames = 0

    @SuppressLint("MissingPermission")
    fun start() {
        val rate = if (liveRate > 0) liveRate else 16000
        val size = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        require(size > 0)
        val input = AudioRecord(if (call) MediaRecorder.AudioSource.VOICE_COMMUNICATION else MediaRecorder.AudioSource.MIC,
            rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, max(size * 2, 3200))
        var echo: AcousticEchoCanceler? = null
        try {
            if (call && AcousticEchoCanceler.isAvailable()) {
                echo = AcousticEchoCanceler.create(input.audioSessionId)
                echo?.enabled = true
            }
            input.startRecording()
            check(input.recordingState == AudioRecord.RECORDSTATE_RECORDING)
        } catch (e: Exception) {
            echo?.release(); input.release(); throw e
        }
        thread(name = "LunaMicrophone") {
            val frame = ByteArray(rate / 25)
            var failed = false
            try {
                while (running) {
                    val n = input.read(frame, 0, frame.size)
                    check(n > 0)
                    if (muted) { reset(); continue }
                    if (liveRate > 0) {
                        pcm.write(frame, 0, n)
                        if (pcm.size() >= rate / 10) { event("mic", pcm.toByteArray()); pcm.reset() }
                    } else if (n == frame.size) consume(frame)
                    if (!call && frames >= 3000) break
                }
            } catch (_: Exception) { failed = true }
            finally {
                input.release(); echo?.release()
                val bytes = if (!failed && !call && pcm.size() >= 9600) wav() else null
                main.post {
                    if (running) emit(if (failed) "recordError" else "limit", bytes)
                    else finish?.invoke(bytes)
                }
            }
        }
    }

    fun stop(done: ((ByteArray?) -> Unit)? = null) { finish = done; running = false }
    private fun event(name: String, data: Any? = null) = main.post { if (running && !muted) emit(name, data) }
    private fun reset() {
        lead.clear(); pcm.reset(); speaking = false; quiet = 0; loud = 0
    }
    private fun consume(frame: ByteArray) {
        val samples = ByteBuffer.wrap(frame).order(LITTLE_ENDIAN).asShortBuffer()
        var energy = 0.0
        while (samples.hasRemaining()) { val s = samples.get().toDouble(); energy += s * s }
        val rms = sqrt(energy / 320)
        frames++
        if (!call) {
            pcm.write(frame)
            if (frames % 3 == 0) event("level", sqrt(rms / 8000).coerceAtMost(1.0))
            return
        }
        val sound = rms > max(300.0, floor * (if (speaking) 1.7 else 3.0))
        if (!speaking) {
            lead.addLast(frame.copyOf())
            if (lead.size > 14) lead.removeFirst()
            if (!sound) floor = floor * .96 + rms * .04
            loud = if (sound) loud + 1 else 0
            if (loud < 4) return
            speaking = true
            lead.forEach { pcm.write(it) }; lead.clear()
            event("candidate")
        } else {
            pcm.write(frame)
            // Brief acknowledgements can be recognized without stopping the other speaker.
            if (sound && ++loud == 18) event("speech")
            quiet = if (sound) 0 else quiet + 1
            if (quiet >= 32 || pcm.size() >= 32000 * 35) {
                event(if (loud < 18) "brief" else "utterance", wav()); reset()
            }
        }
    }
    private fun wav(): ByteArray = ByteBuffer.allocate(44 + pcm.size()).order(LITTLE_ENDIAN).apply {
        put("RIFF".toByteArray()); putInt(36 + pcm.size()); put("WAVEfmt ".toByteArray())
        putInt(16); putShort(1); putShort(1); putInt(16000); putInt(32000); putShort(2); putShort(16)
        put("data".toByteArray()); putInt(pcm.size()); put(pcm.toByteArray())
    }.array()
}
