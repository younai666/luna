package com.luna.luna

import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.core.content.ContextCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.Data
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

internal object LunaDetachedTaskCoordinator {
    private const val TAG = "LunaDetachedTasks"
    private val executions = ConcurrentHashMap<String, CompletableFuture<Outcome>>()
    private val suppressed = ConcurrentHashMap.newKeySet<String>()
    val submissionExecutor = Executors.newSingleThreadExecutor()

    enum class Outcome { FINISHED, FAILED, RETRY }

    fun hasActiveTasks(): Boolean = executions.isNotEmpty()

    fun recoverPersistedJobs(context: Context) {
        LunaDetachedJobFiles.pruneStaging(context)
        for (jobId in LunaDetachedJobFiles.persistedIds(context)) {
            try {
                when (LunaNativeBridge.getDetachedJobStatus(context, jobId)?.getString("status")) {
                    "canceled", "failed", "completed" -> if (!executions.containsKey(jobId)) {
                        LunaDetachedJobFiles.discard(context, jobId)
                    }
                    else -> enqueueRecovery(context, jobId)
                }
            } catch (error: Exception) {
                Log.e(TAG, "Could not restore job $jobId", error)
            }
        }
    }

    fun submitDetachedJob(context: Context, jobId: String, payload: ByteArray): Map<String, Any?> {
        val registration = registerPayload(context, jobId, payload)
        if (jobId in suppressed) {
            LunaNativeBridge.stopDetachedJob(context, jobId, "")
            if (!executions.containsKey(jobId)) LunaDetachedJobFiles.discard(context, jobId)
            val canceled = LunaNativeBridge.getDetachedJobStatus(context, jobId) ?: registration
            return jsonStatusToMap(canceled)
        }
        if (registration.getString("status") == "running") {
            try {
                // Wait for WorkManager's durable enqueue before acknowledging the turn.
                enqueueRecovery(context, jobId)
            } catch (error: Exception) {
                persistFailure(context, jobId, registration, error.message ?: "Could not enqueue recovery.")
                throw error
            }
            val intent = Intent(context, LunaForegroundTaskService::class.java)
                .putExtra(LunaForegroundTaskService.EXTRA_JOB_ID, jobId)
            try {
                ContextCompat.startForegroundService(context, intent)
            } catch (error: IllegalStateException) {
                Log.i(TAG, "Foreground service unavailable; WorkManager owns $jobId", error)
            } catch (error: SecurityException) {
                Log.w(TAG, "Foreground service denied; WorkManager owns $jobId", error)
            } catch (error: IllegalArgumentException) {
                Log.w(TAG, "Foreground service rejected; WorkManager owns $jobId", error)
            }
        } else if (!executions.containsKey(jobId)) {
            LunaDetachedJobFiles.discard(context, jobId)
        }
        return jsonStatusToMap(registration)
    }

    fun submitQuickReply(
        context: Context, cardId: String, displayName: String, avatarPath: String?, userText: String
    ) {
        val jobId = "qr_" + UUID.randomUUID()
        val payload = quickReplyPayload(cardId, userText)
        submitDetachedJob(context, jobId, payload)
        LunaNotificationManager.recordQuickReplyUserMessage(context, cardId, displayName, avatarPath, userText)
    }

    fun quickReplyPayload(cardId: String, userText: String): ByteArray {
        val now = System.currentTimeMillis()
        return JSONObject().apply {
            put("kind", "quick_reply")
            put("card_id", cardId)
            put("user_text", userText)
            put("user_sent_at_ms", now)
            put("local_offset_minutes", LunaNativeBridge.localOffsetMinutes(now))
        }.toString().toByteArray()
    }

    private fun registerPayload(context: Context, jobId: String, payload: ByteArray): JSONObject {
        LunaDetachedJobFiles.writeIfAbsent(context, jobId, payload)
        try {
            val prepared = LunaNativeBridge.registerDetachedJob(context, jobId)
            val status = checkNotNull(LunaNativeBridge.getDetachedJobStatus(context, jobId))
            status.put("ready_to_type_ms", prepared.opt("ready_to_type_ms"))
            return status
        } catch (error: Exception) {
            // Invalid payloads cannot be replayed. Retain an existing duplicate's
            // payload if it is already owned by an executing service or worker.
            if (!executions.containsKey(jobId)) LunaDetachedJobFiles.discard(context, jobId)
            throw error
        }
    }

    fun getJobStatusMap(context: Context, jobId: String): Map<String, Any?>? =
        LunaNativeBridge.getDetachedJobStatus(context, jobId)?.let(::jsonStatusToMap)

    fun suppressDelivery(jobId: String) {
        suppressed.add(jobId)
    }

    fun cancel(context: Context, jobId: String) {
        try {
            LunaNativeBridge.stopDetachedJob(context, jobId, "")
            val active = executions[jobId]
            if (active == null) {
                LunaDetachedJobFiles.discard(context, jobId)
                suppressed.remove(jobId)
            } else {
                active.whenComplete { _, _ -> suppressed.remove(jobId) }
            }
        } catch (error: Exception) {
            val active = executions[jobId]
            if (active == null) {
                suppressed.remove(jobId)
            } else {
                active.whenComplete { _, _ -> suppressed.remove(jobId) }
            }
            throw error
        }
    }

    fun executeOnce(
        context: Context,
        jobId: String,
        legacyPayload: (() -> ByteArray?)? = null,
        lastAttempt: Boolean = false
    ): CompletableFuture<Outcome> {
        val completion = CompletableFuture<Outcome>()
        val owner = executions.putIfAbsent(jobId, completion)
        if (owner != null) return owner

        var registration: JSONObject? = null
        fun finish(outcome: Outcome) {
            completion.complete(outcome)
            executions.remove(jobId, completion)
        }

        try {
            registration = LunaNativeBridge.getDetachedJobStatus(context, jobId)
            if ((registration == null || registration?.optText("status") == "running") &&
                legacyPayload != null && !LunaDetachedJobFiles.exists(context, jobId)) {
                legacyPayload()?.let { registration = registerPayload(context, jobId, it) }
            }
            if (registration == null && LunaDetachedJobFiles.exists(context, jobId)) {
                val ready = LunaNativeBridge.registerDetachedJob(context, jobId)
                registration = checkNotNull(LunaNativeBridge.getDetachedJobStatus(context, jobId))
                    .put("ready_to_type_ms", ready.opt("ready_to_type_ms"))
            }

            val snapshot = registration
            if (jobId in suppressed || snapshot?.optText("status") == "canceled") {
                if (jobId in suppressed && snapshot != null) LunaNativeBridge.stopDetachedJob(context, jobId, "")
                LunaDetachedJobFiles.discard(context, jobId)
                finish(Outcome.FINISHED)
                return completion
            }
            if (snapshot == null) {
                Log.e(TAG, "Detached job $jobId has no persisted payload or receipt")
                finish(Outcome.FAILED)
                return completion
            }
            val priorStatus = snapshot.getString("status")
            if (priorStatus == "failed" || priorStatus == "completed" || priorStatus == "canceled") {
                LunaDetachedJobFiles.discard(context, jobId)
                finish(if (priorStatus == "failed") Outcome.FAILED else Outcome.FINISHED)
                return completion
            }
            if (jobId in suppressed) {
                LunaNativeBridge.stopDetachedJob(context, jobId, "")
                LunaDetachedJobFiles.discard(context, jobId)
                finish(Outcome.FINISHED)
                return completion
            }
            val response = LunaNativeBridge.executeDetachedJob(context, jobId)
            when {
                jobId in suppressed || response.optText("status") == "canceled" -> {
                    LunaDetachedJobFiles.discard(context, jobId)
                    finish(Outcome.FINISHED)
                }
                response.optText("status") == "in_flight" -> finish(Outcome.RETRY)
                !response.getBoolean("ok") -> {
                    persistFailure(context, jobId, snapshot, response.getString("error_message"))
                    finish(Outcome.FAILED)
                }
                else -> {
                    if (jobId !in suppressed) emitStatus(jobId, snapshot, "completed")
                    val cardId = response.optText("card_id")
                    response.optNullableLong("next_wake_epoch_ms")?.let {
                        LunaProactiveScheduler.scheduleRoleWake(context, cardId, it)
                    }
                    val delivery = if (cardId.isNotEmpty()) {
                        LunaNotificationManager.deliverRoleBubbles(
                            context, cardId, response.getString("display_name"),
                            response.optText("avatar_path"), response
                        ) { jobId !in suppressed }
                    } else {
                        CompletableFuture.completedFuture(Unit)
                    }
                    delivery.whenComplete { _, error ->
                        if (error != null) Log.e(TAG, "Notification delivery failed for $jobId", error)
                        LunaDetachedJobFiles.discard(context, jobId)
                        finish(Outcome.FINISHED)
                    }
                }
            }
        } catch (locked: LunaVaultLockedException) {
            if (lastAttempt) {
                finish(failExecution(context, jobId, registration, "后台任务等待解锁超时", lastAttempt))
            } else {
                Log.i(TAG, "Vault locked; deferring $jobId")
                finish(Outcome.RETRY)
            }
        } catch (error: Exception) {
            Log.e(TAG, "Detached job $jobId failed", error)
            finish(failExecution(context, jobId, registration, error.message ?: "Background execution failed.", lastAttempt))
        }
        return completion
    }

    private fun failExecution(
        context: Context, jobId: String, snapshot: JSONObject?, error: String, lastAttempt: Boolean
    ): Outcome = try {
        persistFailure(context, jobId, snapshot, error)
        Outcome.FAILED
    } catch (storageError: Exception) {
        Log.e(TAG, "Could not record failure for $jobId", storageError)
        if (lastAttempt) Outcome.FAILED else Outcome.RETRY
    }

    private fun persistFailure(context: Context, jobId: String, snapshot: JSONObject?, error: String) {
        LunaNativeBridge.stopDetachedJob(context, jobId, error)
        LunaDetachedJobFiles.discard(context, jobId)
        if (snapshot != null && jobId !in suppressed) emitStatus(jobId, snapshot, "failed", error)
    }

    private fun emitStatus(jobId: String, snapshot: JSONObject, status: String, error: String? = null) {
        LunaForegroundState.emitDetachedJobUpdated(
            mapOf(
                "jobId" to jobId, "cardId" to snapshot.optText("card_id"),
                "kind" to snapshot.getString("kind"), "status" to status,
                "ok" to (status == "completed"), "error" to error
            )
        )
    }

    private fun enqueueRecovery(context: Context, jobId: String) {
        val request = OneTimeWorkRequestBuilder<LunaDetachedTaskWorker>()
            .setInputData(Data.Builder().putString(LunaDetachedTaskWorker.KEY_JOB_ID, jobId).build())
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setInitialDelay(8, TimeUnit.SECONDS)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 15, TimeUnit.SECONDS)
            .build()
        WorkManager.getInstance(context)
            .enqueueUniqueWork("luna_job_" + jobId, ExistingWorkPolicy.KEEP, request).result.get()
    }

    private fun jsonStatusToMap(obj: JSONObject): Map<String, Any?> = mapOf(
        "jobId" to obj.getString("job_id"),
        "kind" to obj.getString("kind"),
        "cardId" to obj.optText("card_id"),
        "conversationId" to obj.optText("conversation_id"),
        "replyTurnId" to obj.optText("reply_turn_id").takeIf { it.isNotBlank() },
        "status" to obj.getString("status"),
        "errorMessage" to obj.optText("error_message").takeIf { it.isNotBlank() },
        "createdAtMs" to obj.getLong("created_at_ms"),
        "updatedAtMs" to obj.getLong("updated_at_ms"),
        "readyToTypeMs" to obj.optNullableLong("ready_to_type_ms")
    )

    fun extractStringArray(array: JSONArray?): List<String> = buildList {
        if (array != null) {
            for (index in 0 until array.length()) {
                val item = array.getString(index)
                if (item.isNotBlank()) add(item)
            }
        }
    }
}
