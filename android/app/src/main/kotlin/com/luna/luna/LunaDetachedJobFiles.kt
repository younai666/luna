package com.luna.luna

import android.content.Context
import android.util.AtomicFile
import android.util.Log
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

internal object LunaDetachedJobFiles {
    private val validId = Regex("[A-Za-z0-9_-]{1,100}")

    private fun root(context: Context) = File(context.filesDir, "luna_detached_jobs")

    private fun payload(context: Context, jobId: String): AtomicFile {
        require(validId.matches(jobId)) { "Invalid detached job ID." }
        return AtomicFile(File(root(context), "$jobId.json"))
    }

    fun exists(context: Context, jobId: String): Boolean = payload(context, jobId).baseFile.isFile

    fun persistedIds(context: Context): List<String> = root(context).listFiles().orEmpty()
        .filter { it.isFile && it.extension == "json" }
        .map { it.nameWithoutExtension }
        .filter(validId::matches)

    fun mediaDirectory(context: Context, jobId: String): File {
        require(validId.matches(jobId)) { "Invalid detached job ID." }
        return File(root(context), jobId)
    }

    @Synchronized
    fun writeIfAbsent(context: Context, jobId: String, bytes: ByteArray) {
        val file = payload(context, jobId)
        if (file.baseFile.isFile) return
        val output = file.startWrite()
        try {
            output.write(bytes)
            file.finishWrite(output)
        } catch (error: IOException) {
            file.failWrite(output)
            throw error
        }
    }

    @Synchronized
    fun discard(context: Context, jobId: String) {
        payload(context, jobId).delete()
        discardUnsubmittedMedia(context, jobId)
    }

    @Synchronized
    fun discardUnsubmittedMedia(context: Context, jobId: String) {
        if (payload(context, jobId).baseFile.exists()) return
        val directory = mediaDirectory(context, jobId)
        if (!directory.deleteRecursively()) {
            Log.w("LunaDetachedTasks", "Could not remove detached media for $jobId")
        }
    }

    @Synchronized
    fun pruneStaging(context: Context) {
        val cutoff = System.currentTimeMillis() - TimeUnit.DAYS.toMillis(1)
        root(context).listFiles()?.forEach { file ->
            if (file.lastModified() < cutoff) {
                if (file.isDirectory && validId.matches(file.name)) {
                    discardUnsubmittedMedia(context, file.name)
                } else if (file.name.endsWith(".json.new")) {
                    file.delete()
                }
            }
        }
    }
}
