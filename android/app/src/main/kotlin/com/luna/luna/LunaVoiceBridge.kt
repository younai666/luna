@file:Suppress("DEPRECATION")
package com.luna.luna

import android.Manifest.permission.*
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.media.*
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

internal class LunaVoiceBridge(private val owner: MainActivity, private val tasks: LunaChannelTasks) {
    private var window: LunaCallWindow? = null
    private lateinit var channel: MethodChannel
    private val manager by lazy { owner.getSystemService(AudioManager::class.java) }
    private val service get() = Intent(owner, LunaCallService::class.java)
    private var pending: MethodChannel.Result? = null
    private var starting: MethodChannel.Result? = null
    private var recorder: LunaRecorder? = null
    private var player: MediaPlayer? = null
    private var playback: MethodChannel.Result? = null
    private var output: LunaCallOutput? = null
    private var calling = false
    private var previousMode = 0
    private var previousSpeaker = false
    private val main = Handler(Looper.getMainLooper())
    private val callLimit = Runnable { end() }
    private val focus = AudioManager.OnAudioFocusChangeListener { change ->
        if (change < 0) {
            if (calling) end() else stopPlaying()
        }
    }
    private val progress = object : Runnable {
        override fun run() {
            val p = player ?: return
            if (p.duration > 0) channel.invokeMethod("progress", p.currentPosition.toDouble() / p.duration)
            main.postDelayed(this, 80)
        }
    }
    fun configure(engine: FlutterEngine) {
        channel = MethodChannel(engine.dartExecutor.binaryMessenger, "com.luna.luna/voice")
        channel.setMethodCallHandler { method, result ->
            try {
                when (method.method) {
                    "permission" -> {
                        check(pending == null)
                        val needed = mutableListOf(RECORD_AUDIO)
                        if (method.arguments == true && Build.VERSION.SDK_INT >= 33) needed.add(POST_NOTIFICATIONS)
                        val missing = needed.filter { owner.checkSelfPermission(it) != PERMISSION_GRANTED }
                        if (missing.isEmpty()) result.success(true) else {
                            pending = result; owner.requestPermissions(missing.toTypedArray(), 8716)
                        }
                    }
                    "record" -> { check(!calling && recorder == null && LunaForegroundState.isAppInForeground); stopPlaying(); startMic(); result.success(null) }
                    "finish" -> {
                        check(!calling)
                        val active = recorder; recorder = null
                        if (active != null) active.stop { result.success(it) } else result.success(null)
                    }
                    "requestOverlay" -> {
                        check(calling && LunaForegroundState.isAppInForeground)
                        checkNotNull(window).request()
                        result.success(null)
                    }
                    "call" -> {
                        check(!calling && recorder == null && LunaForegroundState.isAppInForeground)
                        val notifications = owner.getSystemService(NotificationManager::class.java)
                        if (!notifications.areNotificationsEnabled() || (Build.VERSION.SDK_INT >= 26 &&
                            notifications.getNotificationChannel(LunaCallService.CHANNEL)?.importance == NotificationManager.IMPORTANCE_NONE)) {
                            result.error("NOTIFICATIONS", "请开启 Luna 的语音通话通知", null)
                            return@setMethodCallHandler
                        }
                        stopPlaying(); starting = result
                        LunaCallService.onEnd = ::end
                        LunaCallService.onReady = {
                            previousMode = manager.mode; previousSpeaker = manager.isSpeakerphoneOn
                            check(manager.requestAudioFocus(focus, AudioManager.STREAM_VOICE_CALL, AudioManager.AUDIOFOCUS_GAIN_TRANSIENT) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED)
                            calling = true; manager.mode = AudioManager.MODE_IN_COMMUNICATION
                            speaker(false); startMic(method.argument<Int>("rate") ?: 0)
                            val tile = LunaCallWindow(owner, method.argument<String>("name").orEmpty())
                            window = tile
                            val path = method.argument<String>("avatar")
                            if (!path.isNullOrBlank()) tasks.executeIo(tasks.mediaExecutor) {
                                val icon = LunaNotificationManager.loadCircularAvatar(path)
                                if (icon != null) main.post { if (window === tile) tile.avatar = icon }
                            }
                            main.postDelayed(callLimit, 24L * 60 * 60 * 1000)
                            if (!LunaForegroundState.isAppInForeground) tile.show()
                            starting = null; result.success(tile.allowed)
                        }
                        ContextCompat.startForegroundService(owner, service)
                    }
                    "mute" -> { recorder?.muted = method.arguments == true; result.success(null) }
                    "speaker" -> { check(calling); speaker(method.arguments == true); result.success(null) }
                    "end" -> { end(); result.success(null) }
                    "play" -> play(method.argument<ByteArray>("wav")!!, method.argument<Double>("speed")!!.toFloat(), result)
                    "pcmStart" -> {
                        check(calling); stopPlaying()
                        output = LunaCallOutput((method.arguments as Double).toFloat()); result.success(null)
                    }
                    "pcm" -> { checkNotNull(output).write(method.arguments as ByteArray); result.success(null) }
                    "pcmDrain" -> checkNotNull(output).finish(result)
                    "pcmStop" -> { val ms = output?.stop(); output = null; result.success(ms ?: 0) }
                    "stop" -> { stopPlaying(); result.success(null) }
                    else -> result.notImplemented()
                }
            } catch (_: Exception) {
                if (method.method == "play" && playback === result) {
                    main.removeCallbacks(progress)
                    player?.release(); player = null
                    playback = null
                    if (!calling) manager.abandonAudioFocus(focus)
                }
                if (method.method == "call" && starting === result) { starting = null; end() }
                result.error("AUDIO", "音频设备不可用，请检查权限", null)
            }
        }
    }
    private fun startMic(liveRate: Int = 0) {
        recorder = LunaRecorder(calling, liveRate) { name, value ->
            if (name == "recordError" || name == "limit") recorder = null
            if (name == "recordError" && calling) end() else channel.invokeMethod(name, value)
        }.also { it.start() }
    }
    private fun speaker(enabled: Boolean) {
        if (Build.VERSION.SDK_INT >= 31) {
            if (!enabled) manager.clearCommunicationDevice() else {
                val device = manager.availableCommunicationDevices.firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER } ?: return
                check(manager.setCommunicationDevice(device))
            }
        } else manager.isSpeakerphoneOn = enabled
    }
    private fun play(bytes: ByteArray, speed: Float, result: MethodChannel.Result) {
        check(calling || (LunaForegroundState.isAppInForeground && recorder == null))
        stopPlaying()
        if (!calling) check(manager.requestAudioFocus(focus, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN_TRANSIENT) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED)
        val p = MediaPlayer(); player = p; playback = result
        p.setAudioAttributes(AudioAttributes.Builder().setUsage(if (calling) AudioAttributes.USAGE_VOICE_COMMUNICATION else AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
        p.setDataSource(object : MediaDataSource() {
            override fun getSize() = bytes.size.toLong()
            override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
                if (position !in 0 until getSize()) return -1
                val n = minOf(size, bytes.size - position.toInt())
                bytes.copyInto(buffer, offset, position.toInt(), position.toInt() + n); return n
            }
            override fun close() = Unit
        })
        p.setOnPreparedListener {
            if (p === player) try {
                if (speed != 1f) p.playbackParams = PlaybackParams().setPitch(1f).setSpeed(speed)
                p.start(); if (!calling) main.post(progress)
            } catch (_: Exception) { stopPlaying(error = true) }
        }
        p.setOnCompletionListener { if (p === player) stopPlaying(true) }
        p.setOnErrorListener { _, _, _ -> if (p === player) stopPlaying(error = true); true }
        p.prepareAsync()
    }
    private fun stopPlaying(finished: Boolean = false, error: Boolean = false) {
        output?.stop(); output = null
        main.removeCallbacks(progress)
        player?.release(); player = null
        if (error) playback?.error("PLAY", "无法播放语音", null) else playback?.success(finished)
        playback = null
        if (!calling) manager.abandonAudioFocus(focus)
    }
    private fun end() {
        main.removeCallbacks(callLimit)
        window?.close(); window = null
        LunaCallService.onEnd = null; LunaCallService.onReady = null
        starting?.error("CALL", "无法开始通话，请检查麦克风及通知权限", null); starting = null
        if (calling) {
            recorder?.stop(); recorder = null; stopPlaying()
            calling = false
            if (Build.VERSION.SDK_INT >= 31) manager.clearCommunicationDevice() else manager.isSpeakerphoneOn = previousSpeaker
            manager.mode = previousMode; manager.abandonAudioFocus(focus)
            channel.invokeMethod("ended", null)
        }
        owner.stopService(service)
    }
    fun permissions(code: Int): Boolean {
        if (code != 8716) return false
        pending?.success(owner.checkSelfPermission(RECORD_AUDIO) == PERMISSION_GRANTED); pending = null; return true
    }
    fun expand() { if (calling) channel.invokeMethod("expand", null) }
    fun hideWindow() { window?.hide() }
    fun foreground() {
        window?.let { channel.invokeMethod("overlay", it.resume()) }
    }
    fun background() {
        if (calling) { window?.show(); return }
        stopPlaying()
        recorder?.let { it.stop(); recorder = null; channel.invokeMethod("cancel", null) }
    }
    fun close() { end(); background(); pending?.success(false); pending = null }
}
