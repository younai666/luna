package com.luna.luna

import android.app.ForegroundServiceStartNotAllowedException
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import androidx.core.content.ContextCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.Data
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.WorkManager
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

internal object LunaDetachedTaskCoordinator {
    private const val TAG = "LunaDetachedTasks"
    private const val MAX_IN_MEMORY_STATUS = 64

    private val activeCount = AtomicInteger(0)
    private val localStatuses = ConcurrentHashMap<String, JSONObject>()

    fun hasActiveTasks(): Boolean = activeCount.get() > 0

    fun incrementActive(): Int = activeCount.incrementAndGet()

    fun decrementActive(): Int = activeCount.updateAndGet { current ->
        if (current > 0) current - 1 else 0
    }

    fun submitDetachedJob(context: Context, rawJobJson: String): Map<String, Any?> {
        val appContext = context.applicationContext
        val parsed = JSONObject(rawJobJson)
        val jobId = parsed.optText("job_id").ifBlank {
            UUID.randomUUID().toString().also { parsed.put("job_id", it) }
        }
        val kind = parsed.optText("kind", "chat_reply").ifBlank { "chat_reply" }
        val cardId = parsed.optText("card_id")
        val conversationId = parsed.optText("conversation_id")
        val replyTurnId = parsed.optText("reply_turn_id")
        val nowMs = System.currentTimeMillis()

        val runningSnapshot = JSONObject().apply {
            put("job_id", jobId)
            put("kind", kind)
            put("card_id", cardId)
            put("conversation_id", conversationId)
            if (replyTurnId.isNotBlank()) put("reply_turn_id", replyTurnId)
            put("status", "running")
            put("created_at_ms", nowMs)
            put("updated_at_ms", nowMs)
        }
        recordStatus(jobId, runningSnapshot)

        val normalizedJson = parsed.toString()
        val intent = Intent(appContext, LunaForegroundTaskService::class.java).apply {
            action = LunaForegroundTaskService.ACTION_RUN_DETACHED_JOB
            putExtra(LunaForegroundTaskService.EXTRA_JOB_ID, jobId)
            putExtra(LunaForegroundTaskService.EXTRA_JOB_JSON, normalizedJson)
        }
        if (!tryStartForegroundTaskService(appContext, intent)) {
            enqueueFallbackJobWorker(appContext, jobId, normalizedJson)
        }

        return mapOf(
            "jobId" to jobId,
            "cardId" to cardId,
            "kind" to kind,
            "status" to "running"
        )
    }

    fun submitQuickReply(
        context: Context,
        cardId: String,
        displayName: String,
        avatarPath: String?,
        userText: String
    ) {
        if (cardId.isBlank() || userText.isBlank()) return
        val appContext = context.applicationContext
        val jobId = "qr_${UUID.randomUUID()}"
        val nowMs = System.currentTimeMillis()

        LunaNotificationManager.recordQuickReplyUserMessage(
            context = appContext,
            cardId = cardId,
            displayName = displayName,
            avatarPath = avatarPath,
            userText = userText
        )

        recordStatus(
            jobId,
            JSONObject().apply {
                put("job_id", jobId)
                put("kind", "quick_reply")
                put("card_id", cardId)
                put("status", "running")
                put("created_at_ms", nowMs)
                put("updated_at_ms", nowMs)
            }
        )

        val intent = Intent(appContext, LunaForegroundTaskService::class.java).apply {
            action = LunaForegroundTaskService.ACTION_RUN_QUICK_REPLY
            putExtra(LunaForegroundTaskService.EXTRA_JOB_ID, jobId)
            putExtra(LunaForegroundTaskService.EXTRA_CARD_ID, cardId)
            putExtra(LunaForegroundTaskService.EXTRA_DISPLAY_NAME, displayName)
            if (!avatarPath.isNullOrBlank()) {
                putExtra(LunaForegroundTaskService.EXTRA_AVATAR_PATH, avatarPath)
            }
            putExtra(LunaForegroundTaskService.EXTRA_USER_TEXT, userText)
        }
        if (!tryStartForegroundTaskService(appContext, intent)) {
            enqueueFallbackQuickReplyWorker(
                appContext,
                jobId = jobId,
                cardId = cardId,
                displayName = displayName,
                avatarPath = avatarPath,
                userText = userText
            )
        }
    }

    fun getJobStatusMap(context: Context, jobId: String): Map<String, Any?>? {
        if (jobId.isBlank()) return null
        val nativeStatus = try {
            LunaNativeBridge.getDetachedJobStatus(context.applicationContext, jobId)
        } catch (_: Throwable) {
            null
        }
        val merged = nativeStatus ?: localStatuses[jobId] ?: return null
        return jsonStatusToMap(merged)
    }

    fun listActiveJobs(context: Context): List<Map<String, Any?>> {
        val active = mutableListOf<Map<String, Any?>>()
        val seen = HashSet<String>()
        for ((jobId, snapshot) in localStatuses) {
            if (snapshot.optString("status") == "running") {
                val refreshed = getJobStatusMap(context, jobId) ?: jsonStatusToMap(snapshot)
                if (refreshed["status"] == "running" && seen.add(jobId)) {
                    active.add(refreshed)
                }
            }
        }
        return active
    }

    /**
     * Executes a detached chat/image job synchronously on the caller's background thread.
     * Returns `true` if finished (ok or permanent failure), `false` if Keystore/Direct Boot
     * is locked and caller should retry via WorkManager.
     */
    fun executeDetachedJobBlocking(context: Context, jobId: String, jobJson: String): Boolean {
        val appContext = context.applicationContext
        val parsedReq = try {
            JSONObject(jobJson)
        } catch (_: Throwable) {
            JSONObject()
        }
        val fallbackCardId = parsedReq.optText("card_id")
        val fallbackKind = parsedReq.optText("kind", "chat_reply")
        val fallbackConvId = parsedReq.optText("conversation_id")

        return try {
            val response = LunaNativeBridge.executeDetachedJob(appContext, jobJson)
            handleExecutionResponse(
                context = appContext,
                jobId = jobId,
                fallbackKind = fallbackKind,
                fallbackCardId = fallbackCardId,
                fallbackConversationId = fallbackConvId,
                fallbackDisplayName = "",
                fallbackAvatarPath = null,
                response = response
            )
            true
        } catch (locked: LunaVaultLockedException) {
            Log.i(TAG, "Vault locked (Direct Boot); deferring detached job $jobId", locked)
            false
        } catch (t: Throwable) {
            Log.e(TAG, "Detached job $jobId failed", t)
            markFailed(
                jobId = jobId,
                kind = fallbackKind,
                cardId = fallbackCardId,
                conversationId = fallbackConvId,
                errorMessage = t.message ?: "Background execution failed."
            )
            true
        }
    }

    fun executeQuickReplyBlocking(
        context: Context,
        jobId: String,
        cardId: String,
        displayName: String,
        avatarPath: String?,
        userText: String
    ): Boolean {
        val appContext = context.applicationContext
        return try {
            val response = LunaNativeBridge.executeQuickReply(
                context = appContext,
                cardId = cardId,
                userText = userText
            )
            handleExecutionResponse(
                context = appContext,
                jobId = jobId,
                fallbackKind = "quick_reply",
                fallbackCardId = cardId,
                fallbackConversationId = "",
                fallbackDisplayName = displayName,
                fallbackAvatarPath = avatarPath,
                response = response
            )
            true
        } catch (locked: LunaVaultLockedException) {
            Log.i(TAG, "Vault locked (Direct Boot); deferring quick reply $jobId", locked)
            false
        } catch (t: Throwable) {
            Log.e(TAG, "Quick reply $jobId failed", t)
            markFailed(
                jobId = jobId,
                kind = "quick_reply",
                cardId = cardId,
                conversationId = "",
                errorMessage = t.message ?: "Quick reply failed."
            )
            true
        }
    }

    private fun handleExecutionResponse(
        context: Context,
        jobId: String,
        fallbackKind: String,
        fallbackCardId: String,
        fallbackConversationId: String,
        fallbackDisplayName: String,
        fallbackAvatarPath: String?,
        response: JSONObject
    ) {
        val ok = response.optBoolean("ok", false)
        val cardId = response.optText("card_id", fallbackCardId).ifBlank { fallbackCardId }
        val resolvedJobId = response.optText("job_id", jobId).ifBlank { jobId }
        val eventId = response.optText("event_id").takeIf { it.isNotBlank() }
        val displayName = response.optText("display_name", fallbackDisplayName)
            .ifBlank { fallbackDisplayName.ifBlank { "Luna" } }
        val avatarPath = response.optText("avatar_path").ifBlank { fallbackAvatarPath }
        val errorMessage = response.optText("error_message").takeIf { it.isNotBlank() }
        val nowMs = System.currentTimeMillis()

        val status = if (ok) "completed" else "failed"
        val snapshot = JSONObject().apply {
            put("job_id", resolvedJobId)
            put("kind", fallbackKind)
            put("card_id", cardId)
            if (fallbackConversationId.isNotBlank()) put("conversation_id", fallbackConversationId)
            if (eventId != null) put("event_id", eventId)
            put("status", status)
            if (errorMessage != null) put("error_message", errorMessage)
            put("updated_at_ms", nowMs)
        }
        recordStatus(resolvedJobId, snapshot)
        if (resolvedJobId != jobId) recordStatus(jobId, snapshot)

        LunaForegroundState.emitDetachedJobUpdated(
            mapOf(
                "jobId" to resolvedJobId,
                "cardId" to cardId,
                "kind" to fallbackKind,
                "eventId" to eventId,
                "status" to status,
                "ok" to ok,
                "error" to errorMessage
            )
        )

        if (ok && cardId.isNotBlank() && !LunaForegroundState.isViewingRole(cardId)) {
            val bubbles = extractStringArray(response.optJSONArray("bubbles")).toMutableList()
            val hasImage = response.optText("generated_image_path").isNotBlank()
            val postImageBubbles = extractStringArray(response.optJSONArray("post_image_bubbles"))
            if (hasImage) {
                bubbles.add("[图片]")
            }
            bubbles.addAll(postImageBubbles)
            LunaNotificationManager.deliverRoleBubbles(
                context = context,
                cardId = cardId,
                displayName = displayName,
                avatarPath = avatarPath,
                bubbles = bubbles,
                hasImage = hasImage,
                alertFirst = true
            )
        }

        val nextWake = response.optNullableLong("next_wake_epoch_ms")
        if (nextWake != null && cardId.isNotBlank()) {
            LunaProactiveScheduler.scheduleRoleWake(context, cardId, nextWake)
        }
    }

    private fun markFailed(
        jobId: String,
        kind: String,
        cardId: String,
        conversationId: String,
        errorMessage: String
    ) {
        val nowMs = System.currentTimeMillis()
        recordStatus(
            jobId,
            JSONObject().apply {
                put("job_id", jobId)
                put("kind", kind)
                put("card_id", cardId)
                if (conversationId.isNotBlank()) put("conversation_id", conversationId)
                put("status", "failed")
                put("error_message", errorMessage)
                put("updated_at_ms", nowMs)
            }
        )
        LunaForegroundState.emitDetachedJobUpdated(
            mapOf(
                "jobId" to jobId,
                "cardId" to cardId,
                "kind" to kind,
                "status" to "failed",
                "ok" to false,
                "error" to errorMessage
            )
        )
    }

    private fun tryStartForegroundTaskService(context: Context, intent: Intent): Boolean {
        return try {
            ContextCompat.startForegroundService(context, intent)
            true
        } catch (e: Exception) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                e is ForegroundServiceStartNotAllowedException
            ) {
                Log.w(TAG, "ForegroundService start disallowed; falling back to WorkManager", e)
            } else {
                Log.w(TAG, "Unable to start foreground service; falling back to WorkManager", e)
            }
            false
        }
    }

    private fun enqueueFallbackJobWorker(context: Context, jobId: String, jobJson: String) {
        val input = Data.Builder()
            .putString(LunaDetachedTaskWorker.KEY_MODE, LunaDetachedTaskWorker.MODE_DETACHED_JOB)
            .putString(LunaDetachedTaskWorker.KEY_JOB_ID, jobId)
            .putString(LunaDetachedTaskWorker.KEY_JOB_JSON, jobJson)
            .build()
        val request = OneTimeWorkRequestBuilder<LunaDetachedTaskWorker>()
            .setInputData(input)
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build()
            )
            .setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15, TimeUnit.SECONDS)
            .build()
        WorkManager.getInstance(context)
            .enqueueUniqueWork("luna_job_$jobId", ExistingWorkPolicy.KEEP, request)
    }

    private fun enqueueFallbackQuickReplyWorker(
        context: Context,
        jobId: String,
        cardId: String,
        displayName: String,
        avatarPath: String?,
        userText: String
    ) {
        val input = Data.Builder()
            .putString(LunaDetachedTaskWorker.KEY_MODE, LunaDetachedTaskWorker.MODE_QUICK_REPLY)
            .putString(LunaDetachedTaskWorker.KEY_JOB_ID, jobId)
            .putString(LunaDetachedTaskWorker.KEY_CARD_ID, cardId)
            .putString(LunaDetachedTaskWorker.KEY_DISPLAY_NAME, displayName)
            .putString(LunaDetachedTaskWorker.KEY_AVATAR_PATH, avatarPath)
            .putString(LunaDetachedTaskWorker.KEY_USER_TEXT, userText)
            .build()
        val request = OneTimeWorkRequestBuilder<LunaDetachedTaskWorker>()
            .setInputData(input)
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build()
            )
            .setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15, TimeUnit.SECONDS)
            .build()
        WorkManager.getInstance(context)
            .enqueueUniqueWork("luna_job_$jobId", ExistingWorkPolicy.KEEP, request)
    }

    private fun recordStatus(jobId: String, snapshot: JSONObject) {
        if (localStatuses.size >= MAX_IN_MEMORY_STATUS) {
            val completedKey = localStatuses.entries
                .firstOrNull { it.value.optString("status") != "running" }
                ?.key
            if (completedKey != null) localStatuses.remove(completedKey)
        }
        localStatuses[jobId] = snapshot
    }

    private fun jsonStatusToMap(obj: JSONObject): Map<String, Any?> = mapOf(
        "jobId" to obj.optText("job_id"),
        "kind" to obj.optText("kind"),
        "cardId" to obj.optText("card_id"),
        "conversationId" to obj.optText("conversation_id"),
        "replyTurnId" to obj.optText("reply_turn_id").takeIf { it.isNotBlank() },
        "status" to obj.optText("status", "running"),
        "errorMessage" to obj.optText("error_message").takeIf { it.isNotBlank() },
        "createdAtMs" to obj.optLong("created_at_ms", 0L),
        "updatedAtMs" to obj.optLong("updated_at_ms", 0L)
    )

    fun extractStringArray(array: JSONArray?): List<String> {
        if (array == null) return emptyList()
        val list = ArrayList<String>(array.length())
        for (i in 0 until array.length()) {
            val item = array.optString(i, "")
            if (item.isNotBlank()) list.add(item)
        }
        return list
    }
}
