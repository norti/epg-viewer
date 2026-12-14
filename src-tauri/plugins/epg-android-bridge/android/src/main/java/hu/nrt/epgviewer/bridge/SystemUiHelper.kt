package hu.nrt.epgviewer.bridge

import android.app.Activity
import android.content.Context
import android.graphics.Color
import android.os.Build
import android.os.PowerManager
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.core.view.WindowInsetsControllerCompat

class SystemUiHelper {
    private var backCallbackInstalled = false
    private var wakeLock: PowerManager.WakeLock? = null
    private var activeWakeLockHolders = 0
    private val wakeLockMutex = Any()

    fun configureSystemBars(activity: Activity, darkBgHex: String) {
        val bgColor = try {
            Color.parseColor(darkBgHex)
        } catch (_: Exception) {
            Color.parseColor("#181920")
        }

        activity.runOnUiThread {
            val window = activity.window ?: return@runOnUiThread
            window.decorView.setBackgroundColor(bgColor)
            val controller = WindowInsetsControllerCompat(window, window.decorView)
            controller.isAppearanceLightStatusBars = false
            controller.isAppearanceLightNavigationBars = false
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                window.isNavigationBarContrastEnforced = false
            }
        }
    }

    fun installBackDispatcher(activity: Activity, getWebView: () -> WebView?) {
        if (backCallbackInstalled) return
        val componentActivity = activity as? ComponentActivity ?: return
        backCallbackInstalled = true

        activity.runOnUiThread {
            componentActivity.onBackPressedDispatcher.addCallback(
                componentActivity,
                object : OnBackPressedCallback(true) {
                    override fun handleOnBackPressed() {
                        val wv = getWebView()
                        if (wv == null) {
                            activity.moveTaskToBack(true)
                            return
                        }
                        val js = """
                            (function() {
                              if (typeof window.__epgHandleAndroidBack === 'function') {
                                return window.__epgHandleAndroidBack() ? 'handled' : 'exit';
                              }
                              window.dispatchEvent(new CustomEvent('android-back-pressed'));
                              return 'exit';
                            })()
                        """.trimIndent()
                        wv.evaluateJavascript(js) { result ->
                            if (result != "\"handled\"") {
                                activity.moveTaskToBack(true)
                            }
                        }
                    }
                }
            )
        }
    }

    fun moveTaskToBack(activity: Activity) {
        activity.runOnUiThread {
            activity.moveTaskToBack(true)
        }
    }

    fun setSyncWakeLock(activity: Activity, enabled: Boolean): Boolean {
        synchronized(wakeLockMutex) {
            if (enabled) {
                activeWakeLockHolders += 1
                if (wakeLock == null) {
                    val pm = activity.getSystemService(Context.POWER_SERVICE) as? PowerManager
                    wakeLock = pm?.newWakeLock(
                        PowerManager.PARTIAL_WAKE_LOCK,
                        "${activity.packageName}:SyncWakeLock"
                    )?.apply {
                        setReferenceCounted(false)
                    }
                }
                val wl = wakeLock
                wl?.acquire(15 * 60 * 1000L)
                return wl?.isHeld == true
            } else {
                activeWakeLockHolders = (activeWakeLockHolders - 1).coerceAtLeast(0)
                if (activeWakeLockHolders == 0) {
                    releaseWakeLockLocked()
                    return false
                }
                return wakeLock?.isHeld == true
            }
        }
    }

    fun releaseWakeLock() {
        synchronized(wakeLockMutex) {
            activeWakeLockHolders = 0
            releaseWakeLockLocked()
        }
    }

    private fun releaseWakeLockLocked() {
        val wl = wakeLock ?: return
        if (wl.isHeld) {
            try {
                wl.release()
            } catch (_: Exception) {
            }
        }
    }
}
