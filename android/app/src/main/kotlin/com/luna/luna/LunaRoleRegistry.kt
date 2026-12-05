package com.luna.luna

import android.content.Context
import androidx.core.content.edit

/**
 * Persists stable, collision-free integer IDs per character `card_id` so every role
 * owns a unique notification ID and unique AlarmManager PendingIntent request code.
 */
internal object LunaRoleRegistry {
    private const val PREFS_NAME = "luna_background_prefs"
    private const val KEY_NEXT_ROLE_ID = "next_role_int_id"
    private const val PREFIX_ROLE_ID = "role_int_id_"
    private const val KEY_ENHANCED_KEEPALIVE = "enhanced_keepalive_enabled"
    private const val BASE_ROLE_ID = 10_000

    private val lock = Any()

    fun getOrAssignRoleIntId(context: Context, cardId: String): Int {
        synchronized(lock) {
            val prefs = context.applicationContext
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val key = "$PREFIX_ROLE_ID$cardId"
            val existing = prefs.getInt(key, -1)
            if (existing >= BASE_ROLE_ID) return existing
            val next = (prefs.getInt(KEY_NEXT_ROLE_ID, BASE_ROLE_ID)).coerceAtLeast(BASE_ROLE_ID)
            prefs.edit {
                putInt(key, next)
                putInt(KEY_NEXT_ROLE_ID, next + 1)
            }
            return next
        }
    }

    fun isEnhancedKeepaliveEnabled(context: Context): Boolean {
        val prefs = context.applicationContext
            .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        return prefs.getBoolean(KEY_ENHANCED_KEEPALIVE, false)
    }

    fun setEnhancedKeepaliveEnabled(context: Context, enabled: Boolean) {
        val prefs = context.applicationContext
            .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        prefs.edit { putBoolean(KEY_ENHANCED_KEEPALIVE, enabled) }
    }
}
