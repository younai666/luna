// Compile alongside LunaRestore.kt and run with an empty scratch directory.
package com.luna.luna

import java.io.File

private val required = listOf("luna_config/memory.sqlite3", "luna_config/luna_state_v1.json",
    "luna_core/private_chat.sqlite3")

private fun seed(root: File, value: String) {
    for (path in required) {
        val file = File(root, path)
        file.parentFile!!.mkdirs()
        file.writeText(value)
    }
}

fun main(args: Array<String>) {
    val scratch = File(args.single())
    check(scratch.mkdir())
    for (phase in listOf("normal", "invalid", "saving", "installing", "rollback", "restoring")) {
        val base = File(scratch, phase)
        val live = File(base, "files")
        val pending = File(base, "no_backup/luna-pending")
        val previous = File(pending, "previous")
        seed(live, "old")
        seed(pending, "new")
        File(live, "luna_chat_media").mkdir()
        File(live, "luna_chat_media/old").writeText("original")
        File(live, "other").writeText("untouched")
        fun move(from: File, to: File, name: String) {
            check(File(from, name).renameTo(File(to, name)))
        }
        if (phase == "invalid") check(File(pending, required.last()).delete())
        if (phase != "normal" && phase != "invalid") {
            check(previous.mkdir())
            move(live, previous, "luna_config")
            if (phase != "saving") {
                move(live, previous, "luna_core")
                move(live, previous, "luna_chat_media")
                if (phase == "restoring") {
                    move(previous, live, "luna_config")
                } else {
                    check(File(pending, "installing").createNewFile())
                    move(pending, live, "luna_config")
                }
                if (phase != "installing") check(File(pending, "rollback").createNewFile())
            }
        }
        LunaRestore.install(live, pending)
        val failed = phase in listOf("invalid", "rollback", "restoring")
        check(File(base, "no_backup/luna-restore-failed").isFile == failed)
        check(!pending.exists() && File(base, "no_backup/luna-transfer").isDirectory)
        check(File(live, "other").readText() == "untouched")
        check(File(live, "luna_chat_media/old").isFile == failed)
        for (name in required) check(File(live, name).readText() == if (failed) "old" else "new")
        println("$phase: OK")
    }
}
