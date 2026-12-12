package com.luna.luna

import java.io.File

/** Same-filesystem renames. Both phases can be resumed after any single rename.
 * A failed install rolls back before the application is allowed to open a DB. */
internal object LunaRestore {
    private val names = listOf("luna_config", "luna_core", "luna_avatars", "luna_backgrounds",
        "luna_stickers", "luna_chat_media", "luna_group_media", "luna_detached_jobs")

    private fun move(source: File, target: File) {
        if (source.exists()) check(!target.exists() && source.renameTo(target))
    }

    fun install(files: File, pending: File) {
        val old = File(pending, "previous")
        val installing = File(pending, "installing")
        val rollback = File(pending, "rollback")
        val finished = File(pending.parentFile, "luna-transfer")
        check(finished.deleteRecursively())
        if (!rollback.exists()) {
            try {
                if (!installing.exists()) {
                    check(File(pending, "luna_config/memory.sqlite3").isFile &&
                        File(pending, "luna_config/luna_state_v1.json").isFile &&
                        File(pending, "luna_core/private_chat.sqlite3").isFile)
                    check(old.isDirectory || old.mkdir())
                    for (name in names) move(File(files, name), File(old, name))
                    check(installing.createNewFile())
                }
                for (name in names) move(File(pending, name), File(files, name))
                move(pending, finished)
                return
            } catch (failure: IllegalStateException) {
                check(rollback.createNewFile())
            }
        }
        if (installing.exists()) {
            for (name in names) move(File(files, name), File(pending, name))
            check(installing.delete())
        }
        for (name in names) move(File(old, name), File(files, name))
        move(pending, finished)
        check(File(pending.parentFile, "luna-restore-failed").createNewFile() || File(pending.parentFile, "luna-restore-failed").isFile)
    }
}
