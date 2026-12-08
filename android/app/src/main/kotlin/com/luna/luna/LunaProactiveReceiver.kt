package com.luna.luna

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

internal class LunaProactiveReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        if (intent?.action == LunaProactiveScheduler.ACTION_GROUP_PROACTIVE_WAKE) {
            val groupId = intent.getStringExtra(LunaProactiveScheduler.EXTRA_GROUP_ID)
            if (!groupId.isNullOrBlank()) LunaProactiveScheduler.enqueueImmediateGroupWork(context, groupId)
            return
        }
        if (intent?.action != LunaProactiveScheduler.ACTION_PROACTIVE_WAKE) return
        val cardId = intent.getStringExtra(LunaProactiveScheduler.EXTRA_CARD_ID)
            ?: intent.data?.lastPathSegment
        if (cardId.isNullOrBlank()) return
        LunaProactiveScheduler.enqueueImmediateRoleWork(context.applicationContext, cardId)
    }
}
