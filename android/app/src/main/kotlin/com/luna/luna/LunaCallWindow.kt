@file:Suppress("DEPRECATION")
package com.luna.luna

import android.app.Activity
import android.app.KeyguardManager
import android.content.*
import android.content.res.Configuration
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.*
import android.provider.Settings
import android.view.*
import android.view.WindowManager.LayoutParams
import android.widget.*
import androidx.core.content.ContextCompat
import kotlin.math.hypot
import kotlin.math.roundToInt

/** Attached only while the user is in another app. Audio never depends on overlay access. */
internal class LunaCallWindow(private val owner: Activity, private val name: String) {
    private val started = SystemClock.elapsedRealtime()
    private val wm = owner.getSystemService(WindowManager::class.java)
    private val size = dp(82)
    private var tile: View? = null
    private var icon: ImageView? = null
    private var asking = false
    private var blocked = false
    private var watching = false
    private val params = LayoutParams(size, size,
        if (Build.VERSION.SDK_INT >= 26) LayoutParams.TYPE_APPLICATION_OVERLAY else LayoutParams.TYPE_PHONE,
        LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_NOT_TOUCH_MODAL, PixelFormat.TRANSLUCENT
    ).apply {
        gravity = Gravity.TOP or Gravity.LEFT
        x = (owner.resources.displayMetrics.widthPixels - size - dp(12)).coerceAtLeast(0)
        y = dp(72)
        title = "LunaCall"
    }
    var avatar: Bitmap? = null
        set(value) { field = value; icon?.setImageBitmap(value) }
    val allowed get() = Settings.canDrawOverlays(owner) && !blocked
    private fun dp(n: Int) = (owner.resources.displayMetrics.density * n).roundToInt()
    private fun hint(text: String) = Toast.makeText(owner, text, Toast.LENGTH_LONG).show()

    // Use exported system actions, not private settings activities that move between ROM versions.
    private fun permissionHint(): String = when (Build.MANUFACTURER.lowercase()) {
        "huawei", "honor" -> "请在权限管理中选择 Luna，允许悬浮窗"
        "xiaomi", "redmi", "poco" -> "请选择 Luna，允许显示悬浮窗，也可在应用权限中查找"
        "oppo", "oneplus", "realme", "vivo", "iqoo" -> "请选择 Luna，允许悬浮窗，也可在设置中搜索「悬浮窗」"
        "samsung" -> "请选择 Luna，允许显示在其他应用上层或出现在顶部"
        else -> "请选择 Luna，允许显示在其他应用上层"
    }

    fun request() {
        val uri = Uri.fromParts("package", owner.packageName, null)
        val overlay = Settings.ACTION_MANAGE_OVERLAY_PERMISSION
        val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, uri)
        val intents = buildList {
            if (blocked) add(details)
            if (Build.VERSION.SDK_INT < 30) add(Intent(overlay, uri))
            add(Intent(overlay))
            if (!blocked) add(details)
        }
        for (intent in intents) {
            try {
                owner.startActivity(intent)
                asking = true
                if (intent.data == null || intent == details) hint(permissionHint())
                return
            } catch (_: ActivityNotFoundException) { continue }
              catch (_: SecurityException) { continue }
        }
        throw ActivityNotFoundException(overlay)
    }

    // Settings activities don't reliably return a result code. Check actual access on resume.
    fun resume(): Boolean {
        hide()
        if (asking) {
            asking = false
            blocked = false
            if (!allowed) hint("未开启系统小窗，仍可从通知栏返回通话")
        }
        return allowed
    }

    private val screen = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == Intent.ACTION_SCREEN_OFF) detach() else show()
        }
    }
    fun show() {
        if (asking || !allowed || tile != null || LunaForegroundState.isAppInForeground) return
        if (!watching) {
            ContextCompat.registerReceiver(owner, screen, IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_OFF); addAction(Intent.ACTION_SCREEN_ON); addAction(Intent.ACTION_USER_PRESENT)
            }, ContextCompat.RECEIVER_NOT_EXPORTED)
            watching = true
        }
        if (owner.getSystemService(KeyguardManager::class.java).isKeyguardLocked ||
            !owner.getSystemService(PowerManager::class.java).isInteractive) return
        val night = owner.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        val ink = if (night) Color.WHITE else Color.rgb(36, 36, 40)
        val root = LinearLayout(owner).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            background = GradientDrawable().apply {
                cornerRadius = dp(25).toFloat()
                setColor(if (night) Color.rgb(42, 42, 46) else Color.rgb(250, 249, 252))
                setStroke(1, if (night) 0x40FFFFFF else 0x19000000)
            }
            contentDescription = "返回语音通话"
            setOnClickListener {
                try { owner.startActivity(LunaCallService.openIntent(owner)) }
                catch (_: SecurityException) { hint("请从通知栏返回通话") }
            }
        }
        val portrait = FrameLayout(owner)
        portrait.addView(TextView(owner).apply {
            text = name.ifBlank { "L" }.let { it.substring(0, it.offsetByCodePoints(0, 1)) }
            gravity = Gravity.CENTER; textSize = 19f; setTextColor(ink)
            background = GradientDrawable().apply { cornerRadius = dp(17).toFloat(); setColor(0x338797EA) }
        })
        icon = ImageView(owner).apply { setImageBitmap(avatar); portrait.addView(this) }
        root.addView(portrait, dp(44), dp(44))
        val clock = Chronometer(owner).apply {
            base = started; setTextColor(ink); gravity = Gravity.CENTER
            setTextSize(android.util.TypedValue.COMPLEX_UNIT_DIP, 12f)
            setTypeface(Typeface.DEFAULT, Typeface.BOLD); fontFeatureSettings = "tnum"
            setOnChronometerTickListener { if (it.text.length == 7) it.text = "0${it.text}" }
        }
        root.addView(clock, size, dp(20))
        drag(root)
        try {
            wm.addView(root, params)
            tile = root
            clock.start()
        } catch (_: WindowManager.BadTokenException) { denied() }
          catch (_: SecurityException) { denied() }
    }
    private fun denied() {
        blocked = true
        hide()
        hint(permissionHint())
    }
    private fun drag(view: View) {
        val slop = ViewConfiguration.get(owner).scaledTouchSlop
        var downX = 0f; var downY = 0f; var x = 0; var y = 0; var moving = false
        view.setOnTouchListener { v, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = event.rawX; downY = event.rawY; x = params.x; y = params.y; moving = false
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - downX; val dy = event.rawY - downY
                    if (moving || hypot(dx, dy) > slop) {
                        moving = true
                        val metrics = owner.resources.displayMetrics
                        params.x = (x + dx).roundToInt().coerceIn(0, (metrics.widthPixels - size).coerceAtLeast(0))
                        params.y = (y + dy).roundToInt().coerceIn(0, (metrics.heightPixels - size).coerceAtLeast(0))
                        if (tile === v) {
                            try { wm.updateViewLayout(v, params) } catch (_: IllegalArgumentException) {}
                        }
                    }
                }
                MotionEvent.ACTION_UP -> if (!moving) v.performClick()
            }
            true
        }
    }
    private fun detach() {
        tile?.let { wm.removeViewImmediate(it) }
        tile = null; icon = null
    }
    fun hide() {
        detach()
        if (watching) { owner.unregisterReceiver(screen); watching = false }
    }
    fun close() { hide(); avatar = null }
}
