package hu.nrt.epgviewer.bridge

import android.app.Activity
import android.content.Intent
import android.util.Base64
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

@InvokeArg
class PingArgs {
    var value: String? = null
}

@InvokeArg
class KeystoreEncryptArgs {
    var plainB64: String = ""
}

@InvokeArg
class KeystoreDecryptArgs {
    var blobB64: String = ""
}

@InvokeArg
class OpenOAuthArgs {
    var authUrl: String = ""
    var redirectScheme: String = ""
}

@InvokeArg
class SafSaveArgs {
    var fileName: String = "export.txt"
    var mimeType: String = "text/plain"
    var content: String = ""
}

@InvokeArg
class SafReadArgs {
    var mimeTypes: List<String>? = null
}

@InvokeArg
class ShareTextArgs {
    var fileName: String = "export.txt"
    var mimeType: String = "text/plain"
    var content: String = ""
}

@InvokeArg
class SafSaveBinaryArgs {
    var fileName: String = "export.bin"
    var mimeType: String = "application/octet-stream"
    var dataB64: String = ""
}

@InvokeArg
class ShareBinaryArgs {
    var fileName: String = "export.bin"
    var mimeType: String = "application/octet-stream"
    var dataB64: String = ""
}

@InvokeArg
class ConfigureSystemBarsArgs {
    var darkBgHex: String? = null
}

@InvokeArg
class WakeLockArgs {
    var enabled: Boolean = false
}

@InvokeArg
class InstallApkArgs {
    var filePath: String = ""
}

@TauriPlugin
class EpgAndroidBridgePlugin(private val activity: Activity) : Plugin(activity) {
    private val keystore = KeystoreCipher()
    private val oauth = OAuthCustomTabs()
    private val saf = SafFileHandler()
    private val systemUi = SystemUiHelper()
    private val apkInstaller = ApkInstaller()
    private val ioExecutor: ExecutorService = Executors.newSingleThreadExecutor()

    @Volatile
    private var webView: WebView? = null

    @Volatile
    private var pendingSafContent: String? = null

    @Volatile
    private var pendingSafBytes: ByteArray? = null

    override fun load(webView: WebView) {
        this.webView = webView
        systemUi.configureSystemBars(activity, "#181920")
        systemUi.installBackDispatcher(activity) { this.webView }
        ioExecutor.execute { saf.cleanupExportsDir(activity, 0L) }
    }

    override fun onNewIntent(intent: Intent) {
        oauth.handleNewIntent(intent)
    }

    override fun onResume(activity: AppCompatActivity) {
        oauth.handleResume()
    }

    override fun onDestroy(activity: AppCompatActivity) {
        oauth.cancel()
        systemUi.releaseWakeLock()
        saf.cleanupExportsDir(activity, 0L)
        ioExecutor.shutdownNow()
    }

    @Command
    fun ping(invoke: Invoke) {
        val args = invoke.parseArgs(PingArgs::class.java)
        val ret = JSObject()
        ret.put("value", args.value ?: "pong")
        invoke.resolve(ret)
    }

    @Command
    fun keystoreEncrypt(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(KeystoreEncryptArgs::class.java)
            val blobB64 = keystore.encrypt(args.plainB64)
            val ret = JSObject().apply { put("blobB64", blobB64) }
            invoke.resolve(ret)
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Keystore encrypt failed")
        }
    }

    @Command
    fun keystoreDecrypt(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(KeystoreDecryptArgs::class.java)
            val plainB64 = keystore.decrypt(args.blobB64)
            val ret = JSObject().apply { put("plainB64", plainB64) }
            invoke.resolve(ret)
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Keystore decrypt failed")
        }
    }

    @Command
    fun openOAuthCustomTab(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(OpenOAuthArgs::class.java)
            val opened = oauth.openCustomTab(activity, args.authUrl, args.redirectScheme)
            invoke.resolve(JSObject().apply { put("opened", opened) })
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Custom Tabs open failed")
        }
    }

    @Command
    fun awaitOAuthCallback(invoke: Invoke) {
        oauth.awaitCallback(invoke)
    }

    @Command
    fun cancelOAuth(invoke: Invoke) {
        oauth.cancel()
        invoke.resolve(JSObject().apply { put("cancelled", true) })
    }

    @Command
    fun safSaveTextFile(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SafSaveArgs::class.java)
            pendingSafContent = args.content
            val intent = saf.createSaveIntent(args.fileName, args.mimeType)
            startActivityForResult(invoke, intent, "onSafSaveResult")
        } catch (e: Exception) {
            pendingSafContent = null
            invoke.reject(e.message ?: "SAF save launch failed")
        }
    }

    @ActivityCallback
    fun onSafSaveResult(invoke: Invoke, result: ActivityResult) {
        val content = pendingSafContent
        pendingSafContent = null
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.resolve(JSObject().apply {
                put("saved", false)
                put("cancelled", true)
            })
            return
        }
        val uri = result.data?.data
        if (uri == null || content == null) {
            invoke.reject("Hiányzó cél URI vagy tartalom a mentéshez.")
            return
        }
        ioExecutor.execute {
            try {
                saf.writeTextToUri(activity, uri, content)
                invoke.resolve(JSObject().apply {
                    put("saved", true)
                    put("cancelled", false)
                })
            } catch (e: Exception) {
                invoke.reject(e.message ?: "SAF írási hiba")
            }
        }
    }

    @Command
    fun safReadTextFile(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SafReadArgs::class.java)
            val intent = saf.createOpenIntent(args.mimeTypes ?: emptyList())
            startActivityForResult(invoke, intent, "onSafOpenResult")
        } catch (e: Exception) {
            invoke.reject(e.message ?: "SAF open launch failed")
        }
    }

    @ActivityCallback
    fun onSafOpenResult(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.resolve(JSObject().apply {
                put("cancelled", true)
                put("content", null)
                put("name", null)
            })
            return
        }
        val uri = result.data?.data
        if (uri == null) {
            invoke.resolve(JSObject().apply {
                put("cancelled", true)
                put("content", null)
                put("name", null)
            })
            return
        }
        ioExecutor.execute {
            try {
                val (content, name) = saf.readTextFromUri(activity, uri)
                invoke.resolve(JSObject().apply {
                    put("cancelled", false)
                    put("content", content)
                    put("name", name)
                })
            } catch (e: Exception) {
                invoke.reject(e.message ?: "SAF olvasási hiba")
            }
        }
    }

    @Command
    fun shareTextFile(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(ShareTextArgs::class.java)
            saf.shareTextFile(activity, args.fileName, args.mimeType, args.content)
            invoke.resolve(JSObject().apply { put("shared", true) })
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Share sheet launch failed")
        }
    }

    @Command
    fun safSaveBinaryFile(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SafSaveBinaryArgs::class.java)
            val bytes = Base64.decode(args.dataB64.trim(), Base64.DEFAULT)
            pendingSafBytes = bytes
            val intent = saf.createSaveIntent(args.fileName, args.mimeType)
            startActivityForResult(invoke, intent, "onSafSaveBinaryResult")
        } catch (e: Exception) {
            pendingSafBytes = null
            invoke.reject(e.message ?: "SAF binary save launch failed")
        }
    }

    @ActivityCallback
    fun onSafSaveBinaryResult(invoke: Invoke, result: ActivityResult) {
        val bytes = pendingSafBytes
        pendingSafBytes = null
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.resolve(JSObject().apply {
                put("saved", false)
                put("cancelled", true)
            })
            return
        }
        val uri = result.data?.data
        if (uri == null || bytes == null) {
            invoke.reject("Hiányzó cél URI vagy tartalom a mentéshez.")
            return
        }
        ioExecutor.execute {
            try {
                saf.writeBytesToUri(activity, uri, bytes)
                invoke.resolve(JSObject().apply {
                    put("saved", true)
                    put("cancelled", false)
                })
            } catch (e: Exception) {
                invoke.reject(e.message ?: "SAF bináris írási hiba")
            }
        }
    }

    @Command
    fun safReadBinaryFile(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SafReadArgs::class.java)
            val intent = saf.createOpenIntent(args.mimeTypes ?: emptyList())
            startActivityForResult(invoke, intent, "onSafOpenBinaryResult")
        } catch (e: Exception) {
            invoke.reject(e.message ?: "SAF binary open launch failed")
        }
    }

    @ActivityCallback
    fun onSafOpenBinaryResult(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.resolve(JSObject().apply {
                put("cancelled", true)
                put("dataB64", null)
                put("name", null)
            })
            return
        }
        val uri = result.data?.data
        if (uri == null) {
            invoke.resolve(JSObject().apply {
                put("cancelled", true)
                put("dataB64", null)
                put("name", null)
            })
            return
        }
        ioExecutor.execute {
            try {
                val (bytes, name) = saf.readBytesFromUri(activity, uri)
                val dataB64 = Base64.encodeToString(bytes, Base64.NO_WRAP)
                invoke.resolve(JSObject().apply {
                    put("cancelled", false)
                    put("dataB64", dataB64)
                    put("name", name)
                })
            } catch (e: Exception) {
                invoke.reject(e.message ?: "SAF bináris olvasási hiba")
            }
        }
    }

    @Command
    fun shareBinaryFile(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(ShareBinaryArgs::class.java)
            val bytes = Base64.decode(args.dataB64.trim(), Base64.DEFAULT)
            saf.shareBinaryFile(activity, args.fileName, args.mimeType, bytes)
            invoke.resolve(JSObject().apply { put("shared", true) })
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Binary share sheet launch failed")
        }
    }

    @Command
    fun configureSystemBars(invoke: Invoke) {
        val args = invoke.parseArgs(ConfigureSystemBarsArgs::class.java)
        systemUi.configureSystemBars(activity, args.darkBgHex ?: "#181920")
        invoke.resolve(JSObject().apply { put("ok", true) })
    }

    @Command
    fun moveTaskToBack(invoke: Invoke) {
        systemUi.moveTaskToBack(activity)
        invoke.resolve(JSObject().apply { put("ok", true) })
    }

    @Command
    fun setSyncWakeLock(invoke: Invoke) {
        val args = invoke.parseArgs(WakeLockArgs::class.java)
        val active = systemUi.setSyncWakeLock(activity, args.enabled)
        invoke.resolve(JSObject().apply { put("active", active) })
    }

    @Command
    fun canRequestPackageInstalls(invoke: Invoke) {
        try {
            val canInstall = apkInstaller.canRequestPackageInstalls(activity)
            invoke.resolve(JSObject().apply { put("canInstall", canInstall) })
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Install permission check failed")
        }
    }

    @Command
    fun openUnknownSourcesSettings(invoke: Invoke) {
        try {
            apkInstaller.openUnknownSourcesSettings(activity)
            invoke.resolve(JSObject().apply { put("ok", true) })
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Failed to open install settings")
        }
    }

    @Command
    fun installApk(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(InstallApkArgs::class.java)
            apkInstaller.installApk(activity, args.filePath)
            invoke.resolve(JSObject().apply { put("launched", true) })
        } catch (e: Exception) {
            invoke.reject(e.message ?: "APK install launch failed")
        }
    }
}
