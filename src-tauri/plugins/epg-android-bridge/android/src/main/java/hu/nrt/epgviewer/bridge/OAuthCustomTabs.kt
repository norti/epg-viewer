package hu.nrt.epgviewer.bridge

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.browser.customtabs.CustomTabColorSchemeParams
import androidx.browser.customtabs.CustomTabsIntent
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject

class OAuthCustomTabs {
    private val lock = Any()
    private val mainHandler = Handler(Looper.getMainLooper())
    private var oauthInFlight = false
    private var expectedScheme: String? = null
    private var pendingInvoke: Invoke? = null
    private var bufferedResult: JSObject? = null
    private var cancelRunnable: Runnable? = null

    fun openCustomTab(activity: Activity, authUrl: String, redirectScheme: String): Boolean {
        synchronized(lock) {
            clearPendingTimerLocked()
            pendingInvoke?.let { old ->
                old.resolve(JSObject().apply { put("status", "cancelled") })
                pendingInvoke = null
            }
            oauthInFlight = true
            expectedScheme = redirectScheme.trim().lowercase()
            bufferedResult = null
        }

        val uri = Uri.parse(authUrl)
        return try {
            activity.runOnUiThread {
                try {
                    val darkParams = CustomTabColorSchemeParams.Builder()
                        .setToolbarColor(Color.parseColor("#181920"))
                        .build()
                    val customTabsIntent = CustomTabsIntent.Builder()
                        .setColorScheme(CustomTabsIntent.COLOR_SCHEME_DARK)
                        .setDefaultColorSchemeParams(darkParams)
                        .setShowTitle(true)
                        .build()
                    customTabsIntent.launchUrl(activity, uri)
                } catch (_: Exception) {
                    try {
                        val fallbackIntent = Intent(Intent.ACTION_VIEW, uri).apply {
                            addCategory(Intent.CATEGORY_BROWSABLE)
                        }
                        activity.startActivity(fallbackIntent)
                    } catch (_: Exception) {
                        synchronized(lock) {
                            oauthInFlight = false
                            deliverResultLocked(JSObject().apply { put("status", "cancelled") })
                        }
                    }
                }
            }
            true
        } catch (_: Exception) {
            synchronized(lock) {
                oauthInFlight = false
            }
            false
        }
    }

    fun awaitCallback(invoke: Invoke) {
        synchronized(lock) {
            val buffered = bufferedResult
            if (buffered != null) {
                bufferedResult = null
                invoke.resolve(buffered)
                return
            }
            pendingInvoke?.let { old ->
                old.resolve(JSObject().apply { put("status", "cancelled") })
            }
            pendingInvoke = invoke
        }
    }

    fun handleNewIntent(intent: Intent?) {
        if (intent == null || intent.action != Intent.ACTION_VIEW) return
        val uri = intent.data ?: return
        val scheme = uri.scheme?.lowercase() ?: return

        synchronized(lock) {
            val expected = expectedScheme ?: return
            if (scheme != expected) return

            clearPendingTimerLocked()
            oauthInFlight = false
            expectedScheme = null

            val payload = JSObject().apply {
                put("status", "callback")
                put("url", uri.toString())
            }
            deliverResultLocked(payload)
        }
    }

    fun handleResume() {
        synchronized(lock) {
            if (!oauthInFlight) return
            clearPendingTimerLocked()
            val r = Runnable {
                synchronized(lock) {
                    if (!oauthInFlight) return@synchronized
                    oauthInFlight = false
                    expectedScheme = null
                    deliverResultLocked(JSObject().apply { put("status", "cancelled") })
                }
            }
            cancelRunnable = r
            mainHandler.postDelayed(r, 1200L)
        }
    }

    fun cancel() {
        synchronized(lock) {
            clearPendingTimerLocked()
            oauthInFlight = false
            expectedScheme = null
            deliverResultLocked(JSObject().apply { put("status", "cancelled") })
        }
    }

    private fun clearPendingTimerLocked() {
        cancelRunnable?.let { mainHandler.removeCallbacks(it) }
        cancelRunnable = null
    }

    private fun deliverResultLocked(payload: JSObject) {
        val invoke = pendingInvoke
        if (invoke != null) {
            pendingInvoke = null
            invoke.resolve(payload)
        } else {
            bufferedResult = payload
        }
    }
}
