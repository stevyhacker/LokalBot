package me.dotenv.lokalbot.companion.recording

import java.io.File

internal class SummaryModelFiles(private val directory: File) {
    val model = File(directory, "Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf")

    fun stagingFile(): File = File.createTempFile("summary", ".partial", directory)

    fun clearInterruptedDownloads() {
        partials().forEach { it.delete() }
    }

    fun storageBytes(): Long = model.length() + partials().sumOf { it.length() }

    private fun partials(): List<File> {
        val pattern = Regex("""summary-?[0-9]+\.partial""")
        return directory.listFiles()?.filter { it.isFile && pattern.matches(it.name) }.orEmpty()
    }
}
