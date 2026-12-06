package com.luna.luna

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.app.RemoteInput

internal class LunaNotificationReplyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        if (intent?.action != LunaNotificationManager.ACTION_QUICK_REPLY) return
        val cardId = intent.getStringExtra(LunaNotificationManager.EXTRA_CARD_ID)
        if (cardId.isNullOrBlank()) return

        val remoteInputBundle = RemoteInput.getResultsFromIntent(intent) ?: return
        val replyText = remoteInputBundle
            .getCharSequence(LunaNotificationManager.KEY_QUICK_REPLY_TEXT)
            ?.toString()
            ?.trim()
            .orEmpty()
        if (replyText.isEmpty()) return

        val displayName = intent.getStringExtra(LunaNotificationManager.EXTRA_DISPLAY_NAME).orEmpty()
        val avatarPath = intent.getStringExtra(LunaNotificationManager.EXTRA_AVATAR_PATH)

        val pending = goAsync()
        LunaDetachedTaskCoordinator.submissionExecutor.execute {
            try {
                LunaDetachedTaskCoordinator.submitQuickReply(
                    context.applicationContext, cardId, displayName, avatarPath, replyText
                )
            } catch (error: Exception) {
                Log.e("LunaQuickReply", "Could not submit notification reply", error)
            } finally {
                pending.finish()
            }
        }
    }
}
