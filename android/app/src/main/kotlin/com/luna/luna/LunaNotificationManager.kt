package com.luna.luna

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import androidx.core.graphics.createBitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Shader
import androidx.core.net.toUri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.LruCache
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.content.ContextCompat
import androidx.core.graphics.drawable.IconCompat
import org.json.JSONObject
import java.io.File
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap

internal object LunaNotificationManager {
    const val CHANNEL_MESSAGES = "luna_messages"
    const val CHANNEL_BACKGROUND_TASK = "luna_background_task"
    const val CHANNEL_KEEPALIVE = "luna_keepalive"

    const val FOREGROUND_TASK_NOTIFICATION_ID = 9001
    const val KEEPALIVE_NOTIFICATION_ID = 9002

    const val ACTION_QUICK_REPLY = "com.luna.luna.ACTION_QUICK_REPLY"
    const val EXTRA_CARD_ID = "luna_card_id"
    const val EXTRA_DISPLAY_NAME = "luna_display_name"
    const val EXTRA_AVATAR_PATH = "luna_avatar_path"
    const val EXTRA_DEEP_LINK_CARD_ID = "luna_deep_link_card_id"
    const val EXTRA_DEEP_LINK_GROUP_ID = "luna_deep_link_group_id"
    const val KEY_QUICK_REPLY_TEXT = "luna_quick_reply_text"

    private const val GROUP_NOTIFICATION_ID = 1 // Always posted with a group-specific tag.
    private const val ACTION_OPEN_GROUP = "com.luna.luna.ACTION_OPEN_GROUP"
    private const val EXTRA_WAVE_ID = "luna_group_wave_id"
    private const val EXTRA_MESSAGE_ID = "luna_group_message_id"
    private const val MAX_STAGED_MESSAGES = 10
    private const val AVATAR_SIZE_PX = 128

    private val deliveryHandler = Handler(Looper.getMainLooper())
    private val activeDeliveries = mutableMapOf<String, CompletableFuture<Unit>>()
    private val roleDeliveryCutoffs = LruCache<String, Long>(48)
    private val clearedGroupThrough = LruCache<String, Long>(48)

    private val roleMessages =
        ConcurrentHashMap<String, MutableList<NotificationCompat.MessagingStyle.Message>>()

    private val avatarCache = object : LruCache<String, Bitmap>(12) {}

    fun ensureChannels(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return

        val messageChannel = NotificationChannel(
            CHANNEL_MESSAGES,
            "AI 消息",
            NotificationManager.IMPORTANCE_HIGH
        ).apply {
            description = "来自 Luna 角色的回复与主动消息"
            enableVibration(true)
            setShowBadge(true)
        }

        val taskChannel = NotificationChannel(
            CHANNEL_BACKGROUND_TASK,
            "后台生成",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "保持 AI 回复与生图在后台稳定完成"
            setShowBadge(false)
            setSound(null, null)
            enableVibration(false)
        }

        val keepaliveChannel = NotificationChannel(
            CHANNEL_KEEPALIVE,
            "后台保活",
            NotificationManager.IMPORTANCE_MIN
        ).apply {
            description = "可选的后台调度保活通知"
            setShowBadge(false)
            setSound(null, null)
            enableVibration(false)
        }

        manager.createNotificationChannel(messageChannel)
        manager.createNotificationChannel(taskChannel)
        manager.createNotificationChannel(keepaliveChannel)
    }

    fun hasNotificationPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return NotificationManagerCompat.from(context).areNotificationsEnabled()
        }
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS
        ) == PackageManager.PERMISSION_GRANTED &&
            NotificationManagerCompat.from(context).areNotificationsEnabled()
    }

    fun buildForegroundTaskNotification(context: Context, subtitle: String): Notification {
        ensureChannels(context)
        val launchIntent = context.packageManager.getLaunchIntentForPackage(context.packageName)
            ?.apply {
                addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            }
        val contentIntent = launchIntent?.let {
            PendingIntent.getActivity(
                context,
                FOREGROUND_TASK_NOTIFICATION_ID,
                it,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
        }
        return NotificationCompat.Builder(context, CHANNEL_BACKGROUND_TASK)
            .setSmallIcon(R.drawable.ic_luna_notification)
            .setContentTitle("Luna")
            .setContentText(subtitle)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .apply { if (contentIntent != null) setContentIntent(contentIntent) }
            .build()
    }

    fun buildKeepaliveNotification(context: Context): Notification {
        ensureChannels(context)
        val launchIntent = context.packageManager.getLaunchIntentForPackage(context.packageName)
            ?.apply {
                addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            }
        val contentIntent = launchIntent?.let {
            PendingIntent.getActivity(
                context,
                KEEPALIVE_NOTIFICATION_ID,
                it,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
        }
        return NotificationCompat.Builder(context, CHANNEL_KEEPALIVE)
            .setSmallIcon(R.drawable.ic_luna_notification)
            .setContentTitle("Luna 后台守护")
            .setContentText("已开启增强保活，仅按独立计划唤醒角色")
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .apply { if (contentIntent != null) setContentIntent(contentIntent) }
            .build()
    }

    fun clearRoleNotification(context: Context, cardId: String) {
        if (cardId.isBlank()) return
        roleMessages.remove(cardId)
        val notifId = LunaRoleRegistry.getOrAssignRoleIntId(context, cardId)
        try {
            NotificationManagerCompat.from(context).cancel(notifId)
        } catch (_: SecurityException) {
            // Ignore.
        }
    }

    private fun groupTag(groupId: String) = "luna_group:$groupId"

    // Group notification state is read or cleared on the main thread.
    fun clearGroupNotification(context: Context, groupId: String) {
        clearedGroupThrough.put(groupId, System.currentTimeMillis())
        NotificationManagerCompat.from(context).cancel(groupTag(groupId), GROUP_NOTIFICATION_ID)
    }

    fun deliverGroupMessage(
        context: Context,
        groupId: String,
        response: JSONObject
    ): CompletableFuture<Unit> {
        val delivered = CompletableFuture<Unit>()
        if (!hasNotificationPermission(context) ||
            (LunaForegroundState.isAppInForeground && LunaForegroundState.activeGroupId == groupId)
        ) {
            delivered.complete(Unit)
            return delivered
        }
        val sender = try {
            buildRolePerson(
                response.getString("sender_card_id"),
                response.optText("sender_name", "群友"),
                response.optText("sender_avatar_path"),
            )
        } catch (error: Exception) {
            delivered.completeExceptionally(error)
            return delivered
        }
        deliveryHandler.post {
            try {
                postGroupMessage(context, groupId, response, sender)
                delivered.complete(Unit)
            } catch (error: SecurityException) {
                // POST_NOTIFICATIONS can be revoked between check and post.
                delivered.complete(Unit)
            } catch (error: Exception) {
                delivered.completeExceptionally(error)
            }
        }
        return delivered
    }

    private fun postGroupMessage(
        context: Context,
        groupId: String,
        response: JSONObject,
        sender: Person
    ) {
        if (!hasNotificationPermission(context) ||
            (LunaForegroundState.isAppInForeground && LunaForegroundState.activeGroupId == groupId)
        ) return
        val sentAt = response.optNullableLong("sent_at_ms") ?: return
        if (sentAt <= (clearedGroupThrough.get(groupId) ?: 0L)) return
        val messageId = response.getString("message_id")
        val waveId = response.getString("wave_id")
        val tag = groupTag(groupId)
        val title = response.optText("group_name", "群聊")
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val previous = manager.activeNotifications.firstOrNull {
            it.tag == tag && it.id == GROUP_NOTIFICATION_ID
        }?.notification
        val sameWave = previous?.extras?.getString(EXTRA_WAVE_ID) == waveId
        val history = previous?.let {
            NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(it)?.messages
        }.orEmpty()
        if (history.any { it.extras.getString(EXTRA_MESSAGE_ID) == messageId }) return

        val user = Person.Builder()
            .setKey("luna_user")
            .setName(response.optText("effective_user_name", "我"))
            .build()
        val message = NotificationCompat.MessagingStyle.Message(response.getString("text"), sentAt, sender)
        message.extras.putString(EXTRA_MESSAGE_ID, messageId)
        val style = NotificationCompat.MessagingStyle(user)
            .setGroupConversation(true)
            .setConversationTitle(title)
        history.takeLast(MAX_STAGED_MESSAGES - 1).forEach { style.addMessage(it) }
        style.addMessage(message)

        val intent = Intent(context, MainActivity::class.java).apply {
            // Android delivers the extra to MainActivity. Avoid Flutter's
            // built-in URI router also opening a second route on cold start.
            action = "$ACTION_OPEN_GROUP.$groupId"
            putExtra(EXTRA_DEEP_LINK_GROUP_ID, groupId)
            addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        val tap = PendingIntent.getActivity(
            context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        ensureChannels(context)
        val notification = NotificationCompat.Builder(context, CHANNEL_MESSAGES)
            .setSmallIcon(R.drawable.ic_luna_notification)
            .setStyle(style)
            .setContentIntent(tap)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setOnlyAlertOnce(sameWave)
            .setSilent(!sameWave && response.optInt("wave_message_index") > 0)
            .addExtras(Bundle().apply { putString(EXTRA_WAVE_ID, waveId) })
            .build()
        NotificationManagerCompat.from(context).notify(tag, GROUP_NOTIFICATION_ID, notification)
    }

    fun recordQuickReplyUserMessage(
        context: Context,
        cardId: String,
        displayName: String,
        avatarPath: String?,
        userText: String
    ) {
        if (cardId.isBlank() || userText.isBlank()) return
        val userPerson = Person.Builder()
            .setName("我")
            .setKey("luna_user")
            .build()
        val msg = NotificationCompat.MessagingStyle.Message(
            userText,
            System.currentTimeMillis(),
            userPerson
        )
        appendMessage(cardId, msg)
        postMessagingNotification(
            context = context,
            cardId = cardId,
            displayName = displayName,
            avatarPath = avatarPath,
            silentUpdate = true
        )
    }

    private data class TimedBubble(val text: String, val deliverAtMs: Long)

    fun trimRoleDelivery(eventId: String, keepThroughMs: Long) {
        // A foreground interruption can race registration of the notification timer.
        roleDeliveryCutoffs.put(eventId, keepThroughMs)
    }

    /**
     * The SQLite event and this notification share the same absolute times.
     * Recheck UI ownership at each deadline, including after a return to Home.
     */
    fun deliverRoleBubbles(
        context: Context,
        cardId: String,
        displayName: String,
        avatarPath: String?,
        response: JSONObject,
        shouldDeliver: () -> Boolean = { true }
    ): CompletableFuture<Unit> {
        val times = response.optJSONArray("delivery_timing")
        if (times == null || times.length() == 0 || !hasNotificationPermission(context)) {
            return CompletableFuture.completedFuture(Unit)
        }
        val texts = buildList {
            addAll(LunaDetachedTaskCoordinator.extractStringArray(response.optJSONArray("bubbles")))
            if (response.optText("generated_image_path").isNotBlank()) add("[图片]")
            if (response.optJSONObject("sticker") != null) add("[表情包]")
            addAll(LunaDetachedTaskCoordinator.extractStringArray(response.optJSONArray("post_image_bubbles")))
        }.iterator()
        val catchUpCutoff = if (response.optBoolean("resumed")) System.currentTimeMillis() else 0L
        val bubbles = buildList {
            for (index in 0 until times.length()) {
                val timing = times.getJSONObject(index)
                // An AI draft that will be recalled should not survive in a
                // system notification or Android notification history.
                if (timing.isNull("recall_until_ms")) {
                    val text = texts.next()
                    val due = timing.getLong("deliver_at_ms")
                    if (due > catchUpCutoff) add(TimedBubble(text, due))
                }
            }
        }
        if (bubbles.isEmpty()) return CompletableFuture.completedFuture(Unit)
        val eventId = response.getString("event_id")
        val role = buildRolePerson(cardId, displayName, avatarPath)
        val completed = CompletableFuture<Unit>()
        deliveryHandler.post {
            val existing = activeDeliveries[eventId]
            if (existing != null) {
                existing.whenComplete { _, error ->
                    if (error == null) completed.complete(Unit)
                    else completed.completeExceptionally(error)
                }
                return@post
            }
            activeDeliveries[eventId] = completed
            var alerted = false
            fun next(index: Int) {
                val bubble = bubbles.getOrNull(index)
                val cutoff = roleDeliveryCutoffs.get(eventId)
                if (bubble == null || !shouldDeliver() || (cutoff != null && bubble.deliverAtMs > cutoff)) {
                    activeDeliveries.remove(eventId)
                    completed.complete(Unit)
                    return
                }
                val delay = bubble.deliverAtMs - System.currentTimeMillis()
                if (delay > 0L) {
                    deliveryHandler.postDelayed({ next(index) }, delay)
                    return
                }
                if (!LunaForegroundState.isAppInForeground) {
                    appendMessage(cardId, NotificationCompat.MessagingStyle.Message(
                        bubble.text, bubble.deliverAtMs, role
                    ))
                    postMessagingNotification(context, cardId, displayName, avatarPath, alerted)
                    alerted = true
                }
                next(index + 1)
            }
            next(0)
        }
        return completed
    }

    private fun appendMessage(
        cardId: String,
        message: NotificationCompat.MessagingStyle.Message
    ) {
        val list = roleMessages.computeIfAbsent(cardId) { mutableListOf() }
        synchronized(list) {
            list.add(message)
            while (list.size > MAX_STAGED_MESSAGES) {
                list.removeAt(0)
            }
        }
    }

    private fun postMessagingNotification(
        context: Context,
        cardId: String,
        displayName: String,
        avatarPath: String?,
        silentUpdate: Boolean
    ) {
        if (!hasNotificationPermission(context)) return
        ensureChannels(context)

        val safeName = displayName.ifBlank { "Luna" }
        val userPerson = Person.Builder()
            .setName("我")
            .setKey("luna_user")
            .build()
        val style = NotificationCompat.MessagingStyle(userPerson)
            .setConversationTitle(safeName)
            .setGroupConversation(false)

        val list = roleMessages[cardId]
        val snapshot = if (list != null) {
            synchronized(list) { list.toList() }
        } else {
            emptyList()
        }
        if (snapshot.isEmpty()) return
        for (item in snapshot) {
            style.addMessage(item)
        }

        val notifId = LunaRoleRegistry.getOrAssignRoleIntId(context, cardId)
        val tapIntent = Intent(context, MainActivity::class.java).apply {
            action = Intent.ACTION_VIEW
            data = "luna://chat/$cardId".toUri()
            putExtra(EXTRA_DEEP_LINK_CARD_ID, cardId)
            addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        val tapPendingIntent = PendingIntent.getActivity(
            context,
            notifId,
            tapIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val remoteInput = RemoteInput.Builder(KEY_QUICK_REPLY_TEXT)
            .setLabel("回复 $safeName...")
            .build()
        val replyIntent = Intent(context, LunaNotificationReplyReceiver::class.java).apply {
            action = ACTION_QUICK_REPLY
            data = "luna://quick-reply/$cardId".toUri()
            putExtra(EXTRA_CARD_ID, cardId)
            putExtra(EXTRA_DISPLAY_NAME, safeName)
            if (!avatarPath.isNullOrBlank()) {
                putExtra(EXTRA_AVATAR_PATH, avatarPath)
            }
        }
        val replyFlags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
        } else {
            PendingIntent.FLAG_UPDATE_CURRENT
        }
        val replyPendingIntent = PendingIntent.getBroadcast(
            context,
            notifId,
            replyIntent,
            replyFlags
        )
        val replyAction = NotificationCompat.Action.Builder(
            R.drawable.ic_luna_reply,
            "回复",
            replyPendingIntent
        )
            .addRemoteInput(remoteInput)
            .setAllowGeneratedReplies(true)
            .setShowsUserInterface(false)
            .build()

        val builder = NotificationCompat.Builder(context, CHANNEL_MESSAGES)
            .setSmallIcon(R.drawable.ic_luna_notification)
            .setStyle(style)
            .setContentIntent(tapPendingIntent)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setOnlyAlertOnce(silentUpdate)
            .setSilent(silentUpdate)
            .addAction(replyAction)

        try {
            NotificationManagerCompat.from(context).notify(notifId, builder.build())
        } catch (_: SecurityException) {
            // POST_NOTIFICATIONS revoked concurrently.
        }
    }

    private fun buildRolePerson(cardId: String, displayName: String, avatarPath: String?): Person {
        val builder = Person.Builder()
            .setName(displayName.ifBlank { "Luna" })
            .setKey(cardId)
        loadCircularAvatar(avatarPath)?.let { bmp ->
            builder.setIcon(IconCompat.createWithBitmap(bmp))
        }
        return builder.build()
    }

    internal fun loadCircularAvatar(avatarPath: String?): Bitmap? {
        if (avatarPath.isNullOrBlank()) return null
        val file = File(avatarPath)
        if (!file.isFile) return null
        val cacheKey = "${file.absolutePath}:${file.lastModified()}"
        avatarCache.get(cacheKey)?.let { cached ->
            if (!cached.isRecycled) return cached
        }

        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(file.absolutePath, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null

            var sampleSize = 1
            val minSide = minOf(bounds.outWidth, bounds.outHeight)
            while (minSide / (sampleSize * 2) >= AVATAR_SIZE_PX) {
                sampleSize *= 2
            }
            val decodeOpts = BitmapFactory.Options().apply {
                inSampleSize = sampleSize
                inPreferredConfig = Bitmap.Config.ARGB_8888
            }
            val rawDecoded = BitmapFactory.decodeFile(file.absolutePath, decodeOpts) ?: return null
            val decoded = LunaImageExif.applyOrientation(rawDecoded, LunaImageExif.readOrientation(file))
            val circular = try {
                toCircularBitmap(decoded, AVATAR_SIZE_PX)
            } finally {
                if (!decoded.isRecycled) decoded.recycle()
            }
            avatarCache.put(cacheKey, circular)
            circular
        } catch (_: Throwable) {
            null
        }
    }

    private fun toCircularBitmap(source: Bitmap, sizePx: Int): Bitmap {
        val output = createBitmap(sizePx, sizePx)
        val canvas = Canvas(output)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        val shader = BitmapShader(source, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP)

        val scale = maxOf(
            sizePx.toFloat() / source.width.toFloat(),
            sizePx.toFloat() / source.height.toFloat()
        )
        val dx = (sizePx - source.width * scale) * 0.5f
        val dy = (sizePx - source.height * scale) * 0.5f
        val matrix = Matrix().apply {
            setScale(scale, scale)
            postTranslate(dx, dy)
        }
        shader.setLocalMatrix(matrix)
        paint.shader = shader

        val radius = sizePx * 0.5f
        canvas.drawCircle(radius, radius, radius, paint)
        return output
    }
}
