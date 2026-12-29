package hu.nrt.epgviewer.bridge

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.charset.StandardCharsets

private const val MAX_SAF_READ_BYTES = 25 * 1024 * 1024L
private const val SHARE_EXPORT_RETENTION_MS = 60 * 60 * 1000L

class SafFileHandler {
    fun createSaveIntent(fileName: String, mimeType: String): Intent {
        return Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mimeType.ifBlank { "application/octet-stream" }
            putExtra(Intent.EXTRA_TITLE, sanitizeFileName(fileName))
        }
    }

    fun writeBytesToUri(activity: Activity, uri: Uri, bytes: ByteArray) {
        val stream = activity.contentResolver.openOutputStream(uri, "w")
            ?: activity.contentResolver.openOutputStream(uri, "wt")
            ?: throw IllegalStateException("Nem sikerült megnyitni a célfájlt írásra.")
        stream.use { out ->
            out.write(bytes)
            out.flush()
        }
    }

    fun writeTextToUri(activity: Activity, uri: Uri, content: String) {
        writeBytesToUri(activity, uri, content.toByteArray(StandardCharsets.UTF_8))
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

    fun readBytesFromUri(activity: Activity, uri: Uri): Pair<ByteArray, String?> {
        val reportedSize = queryFileSize(activity, uri)
        if (reportedSize != null && reportedSize > MAX_SAF_READ_BYTES) {
            throw IllegalStateException("ERR_SAF_FILE_TOO_LARGE")
        }

        val bytes = activity.contentResolver.openInputStream(uri)?.use { input ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(16 * 1024)
            var total = 0L
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                total += n.toLong()
                if (total > MAX_SAF_READ_BYTES) {
                    throw IllegalStateException("ERR_SAF_FILE_TOO_LARGE")
                }
                out.write(buf, 0, n)
            }
            out.toByteArray()
        } ?: throw IllegalStateException("Nem sikerült megnyitni a kiválasztott fájlt.")

        val name = queryDisplayName(activity, uri)
        return Pair(bytes, name)
    }

    fun readTextFromUri(activity: Activity, uri: Uri): Pair<String, String?> {
        val (bytes, name) = readBytesFromUri(activity, uri)
        val content = String(bytes, StandardCharsets.UTF_8)
        return Pair(content, name)
    }

    fun cleanupExportsDir(activity: Activity, maxAgeMs: Long) {
        val exportDir = File(activity.cacheDir, "exports")
        if (!exportDir.exists() || !exportDir.isDirectory) return
        val cutoff = System.currentTimeMillis() - maxAgeMs
        exportDir.listFiles()?.forEach { f ->
            if (f.isFile && (maxAgeMs <= 0L || f.lastModified() < cutoff)) {
                runCatching { f.delete() }
            }
        }
    }

    fun shareBinaryFile(activity: Activity, fileName: String, mimeType: String, bytes: ByteArray) {
        // Only prune exports older than 1 hour so active Intent.ACTION_SEND FileProvider shares are never broken.
        cleanupExportsDir(activity, SHARE_EXPORT_RETENTION_MS)
        val safeName = sanitizeFileName(fileName)
        val exportDir = File(activity.cacheDir, "exports").apply { mkdirs() }
        val targetFile = File(exportDir, safeName)
        targetFile.writeBytes(bytes)

        val uri = FileProvider.getUriForFile(
            activity,
            "${activity.packageName}.fileprovider",
            targetFile
        )

        val shareIntent = Intent(Intent.ACTION_SEND).apply {
            type = mimeType.ifBlank { "application/octet-stream" }
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_SUBJECT, safeName)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val chooser = Intent.createChooser(shareIntent, null)
        activity.runOnUiThread {
            activity.startActivity(chooser)
        }
    }

    fun shareTextFile(activity: Activity, fileName: String, mimeType: String, content: String) {
        shareBinaryFile(
            activity,
            fileName,
            mimeType.ifBlank { "text/plain" },
            content.toByteArray(StandardCharsets.UTF_8)
        )
    }

    private fun queryFileSize(activity: Activity, uri: Uri): Long? {
        return try {
            activity.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)
                ?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val idx = cursor.getColumnIndex(OpenableColumns.SIZE)
                        if (idx >= 0 && !cursor.isNull(idx)) cursor.getLong(idx) else null
                    } else null
                }
        } catch (_: Exception) {
            null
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
