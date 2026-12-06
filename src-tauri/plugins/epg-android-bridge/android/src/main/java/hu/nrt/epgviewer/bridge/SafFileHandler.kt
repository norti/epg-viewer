package hu.nrt.epgviewer.bridge

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import java.io.File
import java.nio.charset.StandardCharsets

class SafFileHandler {
    fun createSaveIntent(fileName: String, mimeType: String): Intent {
        return Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mimeType.ifBlank { "application/octet-stream" }
            putExtra(Intent.EXTRA_TITLE, sanitizeFileName(fileName))
        }
    }

    fun writeTextToUri(activity: Activity, uri: Uri, content: String) {
        val stream = activity.contentResolver.openOutputStream(uri, "wt")
            ?: activity.contentResolver.openOutputStream(uri, "w")
            ?: throw IllegalStateException("Nem sikerült megnyitni a célfájlt írásra.")
        stream.use { out ->
            out.write(content.toByteArray(StandardCharsets.UTF_8))
            out.flush()
        }
    }

    fun createOpenIntent(mimeTypes: List<String>): Intent {
        val cleaned = mimeTypes.map { it.trim() }.filter { it.isNotEmpty() }
        return Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            when (cleaned.size) {
                0 -> type = "*/*"
                1 -> type = cleaned[0]
                else -> {
                    type = "*/*"
                    putExtra(Intent.EXTRA_MIME_TYPES, cleaned.toTypedArray())
                }
            }
        }
    }

    fun readTextFromUri(activity: Activity, uri: Uri): Pair<String, String?> {
        val content = activity.contentResolver.openInputStream(uri)?.use { input ->
            input.readBytes().toString(StandardCharsets.UTF_8)
        } ?: throw IllegalStateException("Nem sikerült megnyitni a kiválasztott fájlt.")

        val name = queryDisplayName(activity, uri)
        return Pair(content, name)
    }

    fun shareTextFile(activity: Activity, fileName: String, mimeType: String, content: String) {
        val safeName = sanitizeFileName(fileName)
        val exportDir = File(activity.cacheDir, "exports").apply { mkdirs() }
        val targetFile = File(exportDir, safeName)
        targetFile.writeText(content, StandardCharsets.UTF_8)

        val uri = FileProvider.getUriForFile(
            activity,
            "${activity.packageName}.fileprovider",
            targetFile
        )

        val shareIntent = Intent(Intent.ACTION_SEND).apply {
            type = mimeType.ifBlank { "text/plain" }
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_SUBJECT, safeName)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val chooser = Intent.createChooser(shareIntent, null)
        activity.runOnUiThread {
            activity.startActivity(chooser)
        }
    }

    private fun queryDisplayName(activity: Activity, uri: Uri): String? {
        return try {
            activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                ?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                        if (idx >= 0) cursor.getString(idx) else null
                    } else null
                }
        } catch (_: Exception) {
            null
        }
    }

    private fun sanitizeFileName(raw: String): String {
        val base = raw.trim().replace('/', '_').replace('\\', '_').replace("..", "_")
        return base.ifEmpty { "epg_export.txt" }
    }
}
