package hu.nrt.epgviewer.bridge

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import java.io.File

class ApkInstaller {
    fun canRequestPackageInstalls(activity: Activity): Boolean {
        return activity.packageManager.canRequestPackageInstalls()
    }

    fun openUnknownSourcesSettings(activity: Activity) {
        val intent = Intent(
            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
            Uri.parse("package:${activity.packageName}")
        ).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        activity.runOnUiThread {
            activity.startActivity(intent)
        }
    }

    fun installApk(activity: Activity, filePath: String) {
        val rawFile = File(filePath.trim())
        val updatesCacheFile = File(File(activity.cacheDir, "updates"), rawFile.name)
        val apkFile = when {
            updatesCacheFile.exists() && updatesCacheFile.isFile -> updatesCacheFile
            rawFile.exists() && rawFile.isFile -> rawFile
            else -> throw IllegalStateException("A letöltött APK fájl nem található: ${rawFile.name}")
        }

        val uri = FileProvider.getUriForFile(
            activity,
            "${activity.packageName}.fileprovider",
            apkFile
        )

        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }

        activity.runOnUiThread {
            activity.startActivity(intent)
        }
    }
}
