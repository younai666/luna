package com.luna.luna

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.io.path.createTempDirectory

class LunaRestoreTest {
    private val required = listOf(
        "luna_config/memory.sqlite3",
        "luna_config/luna_state_v1.json",
        "luna_core/private_chat.sqlite3",
    )

    private fun seed(root: File, value: String) {
        for (path in required) {
            val file = File(root, path)
            file.parentFile!!.mkdirs()
            file.writeText(value)
        }
    }

    private fun move(from: File, to: File, name: String) {
        assertTrue(File(from, name).renameTo(File(to, name)))
    }

    private fun verifyPhase(phase: String) {
        val scratch = createTempDirectory("luna-restore-$phase-").toFile()
        try {
            val base = File(scratch, phase)
            val live = File(base, "files")
            val pending = File(base, "no_backup/luna-pending")
            val previous = File(pending, "previous")
            seed(live, "old")
            seed(pending, "new")
            File(live, "luna_chat_media").mkdir()
            File(live, "luna_chat_media/old").writeText("original")
            File(live, "other").writeText("untouched")

            if (phase == "invalid") assertTrue(File(pending, required.last()).delete())
            if (phase != "normal" && phase != "invalid") {
                assertTrue(previous.mkdir())
                move(live, previous, "luna_config")
                if (phase != "saving") {
                    move(live, previous, "luna_core")
                    move(live, previous, "luna_chat_media")
                    if (phase == "restoring") {
                        move(previous, live, "luna_config")
                    } else {
                        assertTrue(File(pending, "installing").createNewFile())
                        move(pending, live, "luna_config")
                    }
                    if (phase != "installing") assertTrue(File(pending, "rollback").createNewFile())
                }
            }

            LunaRestore.install(live, pending)
            val failed = phase in listOf("invalid", "rollback", "restoring")
            assertEquals(failed, File(base, "no_backup/luna-restore-failed").isFile)
            assertFalse(pending.exists())
            assertTrue(File(base, "no_backup/luna-transfer").isDirectory)
            assertEquals("untouched", File(live, "other").readText())
            assertEquals(failed, File(live, "luna_chat_media/old").isFile)
            val expected = if (failed) "old" else "new"
            for (name in required) assertEquals(expected, File(live, name).readText())
        } finally {
            scratch.deleteRecursively()
        }
    }

    @Test fun normal() = verifyPhase("normal")
    @Test fun invalid() = verifyPhase("invalid")
    @Test fun saving() = verifyPhase("saving")
    @Test fun installing() = verifyPhase("installing")
    @Test fun rollback() = verifyPhase("rollback")
    @Test fun restoring() = verifyPhase("restoring")
}
