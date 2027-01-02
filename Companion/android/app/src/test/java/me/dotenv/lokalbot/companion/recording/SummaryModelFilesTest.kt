package me.dotenv.lokalbot.companion.recording

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class SummaryModelFilesTest {
    @get:Rule val root = TemporaryFolder()

    @Test
    fun countsOnlyTheSharedModelAndItsPartialDownloads() {
        val files = SummaryModelFiles(root.root)
        root.newFile("other.gguf").writeBytes(ByteArray(100))
        root.newFile("summary-notes.partial").writeBytes(ByteArray(20))
        assertEquals(0L, files.storageBytes())
        files.model.writeBytes(ByteArray(8))
        val pending = files.stagingFile().also { it.writeBytes(ByteArray(3)) }
        assertEquals(11L, files.storageBytes())
        assertTrue(pending.delete())
        assertEquals(8L, files.storageBytes())
        assertTrue(files.model.delete())
        assertEquals(0L, files.storageBytes())
    }

    @Test
    fun removesInterruptedDownloadsWithoutDeletingInstalledModelOrOtherFiles() {
        val files = SummaryModelFiles(root.root)
        files.model.writeText("installed")
        val download = files.stagingFile()
        val earlier = root.newFile("summary-1234.partial")
        val unrelated = root.newFile("recording123.partial")
        val similar = root.newFile("summary-notes.partial")
        files.clearInterruptedDownloads()
        assertFalse(download.exists())
        assertFalse(earlier.exists())
        assertTrue(unrelated.isFile)
        assertTrue(similar.isFile)
        assertEquals("installed", files.model.readText())
    }
}
