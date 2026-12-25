package org.playfish.tv

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.webkit.JavascriptInterface
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread

/**
 * Playfish on Android TV: Playfish's web app, full screen, in the TV layout. The first time (and
 * from Preferences → "Change Playfish's address"), it asks where Playfish is.
 *
 * The page talks to the app through window.PlayfishTV (changeServer, keepAwake), and the app hands
 * the remote's Back to the page (window.playfishBack()), which closes a dialog, leaves the player's
 * controls or goes back a page, and says when it's at Home (the app then closes).
 */
class MainActivity : Activity() {
    private var web: WebView? = null
    private val prefs by lazy { getSharedPreferences("playfish", Context.MODE_PRIVATE) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val address = prefs.getString(ADDRESS, null)
        if (address == null) showSetup(null) else showPlayfish(address)
    }

    // ---------------------------------------------------------------- where Playfish is

    private fun showSetup(message: String?) {
        web?.destroy()
        web = null
        setContentView(R.layout.setup)
        val field = findViewById<EditText>(R.id.address)
        val button = findViewById<Button>(R.id.connect)
        val note = findViewById<TextView>(R.id.message)
        field.setText(prefs.getString(ADDRESS, "http://"))
        field.setSelection(field.text.length)
        note.text = message ?: ""
        val connect = {
            val url = normalise(field.text.toString())
            button.isEnabled = false
            note.text = getString(R.string.checking)
            thread {
                val problem = check(url)
                runOnUiThread {
                    button.isEnabled = true
                    if (problem == null) {
                        prefs.edit().putString(ADDRESS, url).apply()
                        showPlayfish(url)
                    } else {
                        note.text = problem
                    }
                }
            }
        }
        button.setOnClickListener { connect() }
        field.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_GO || action == EditorInfo.IME_ACTION_DONE) {
                connect(); true
            } else false
        }
        field.requestFocus()
    }

    /** "192.168.1.10:7980" → "http://192.168.1.10:7980". */
    private fun normalise(input: String): String {
        var s = input.trim().trimEnd('/')
        if (!s.startsWith("http://") && !s.startsWith("https://")) s = "http://$s"
        return s
    }

    /** Null when Playfish answers at `url`; else what's wrong, to show. */
    private fun check(url: String): String? = try {
        val c = URL("$url/api/status").openConnection() as HttpURLConnection
        c.connectTimeout = 6000
        c.readTimeout = 6000
        val body = c.inputStream.bufferedReader().use { it.readText() }
        if (body.contains("\"configured\"")) null else getString(R.string.not_playfish, url)
    } catch (e: Exception) {
        getString(R.string.unreachable, url, e.message ?: e.javaClass.simpleName)
    }

    // ---------------------------------------------------------------- Playfish

    @SuppressLint("SetJavaScriptEnabled")
    private fun showPlayfish(address: String) {
        val w = WebView(this)
        web = w
        w.setBackgroundColor(Color.parseColor("#0c1218"))
        w.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            databaseEnabled = true
            mediaPlaybackRequiresUserGesture = false
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            // Playfish turns on its TV layout for this.
            userAgentString = "$userAgentString PlayfishTV/${BuildConfig_VERSION}"
        }
        w.addJavascriptInterface(Bridge(), "PlayfishTV")
        w.webChromeClient = WebChromeClient()
        w.webViewClient = object : WebViewClient() {
            // Links to Playfish stay in the app; others (e.g. "Watch on YouTube") open elsewhere.
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val target = request.url
                if (target.host == Uri.parse(address).host) return false
                return try {
                    startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, target)); true
                } catch (e: Exception) {
                    true
                }
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) showError(address, error.description?.toString() ?: "")
            }
        }
        w.isFocusable = true
        w.isFocusableInTouchMode = true
        setContentView(w)
        w.requestFocus()
        w.loadUrl(address)
    }

    private fun showError(address: String, why: String) {
        web?.destroy()
        web = null
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = android.view.Gravity.CENTER
            setBackgroundColor(Color.parseColor("#0c1218"))
            setPadding(48, 48, 48, 48)
        }
        fun text(s: String, size: Float, color: String) = TextView(this).apply {
            this.text = s
            textSize = size
            setTextColor(Color.parseColor(color))
            gravity = android.view.Gravity.CENTER
            setPadding(0, 8, 0, 8)
        }
        box.addView(text(getString(R.string.error_title), 30f, "#e8eef2"))
        box.addView(text("$address\n$why", 18f, "#8a9aa6"))
        val retry = Button(this).apply { text = getString(R.string.retry); setOnClickListener { showPlayfish(address) } }
        val change = Button(this).apply { text = getString(R.string.change_server); setOnClickListener { showSetup(null) } }
        box.addView(retry)
        box.addView(change)
        setContentView(box)
        retry.requestFocus()
    }

    /** What the page may ask of the app. */
    inner class Bridge {
        @JavascriptInterface
        fun changeServer() = runOnUiThread { showSetup(null) }

        /** Keeps the screen on while a video plays (and lets it sleep otherwise). */
        @JavascriptInterface
        fun keepAwake(on: Boolean) = runOnUiThread {
            if (on) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    // ---------------------------------------------------------------- the remote

    @Deprecated("Back is handed to the page")
    override fun onBackPressed() {
        val w = web
        if (w == null) {
            @Suppress("DEPRECATION")
            super.onBackPressed()
            return
        }
        // The page decides: false means it's at Home, so the app closes.
        w.evaluateJavascript("(window.playfishBack ? window.playfishBack() : (history.length > 1 ? (history.back(), true) : false))") { handled ->
            if (handled != "true") finish()
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        // Back reaches onBackPressed; everything else (arrows, OK, media keys) goes to the page.
        if (event.keyCode == KeyEvent.KEYCODE_BACK && event.action == KeyEvent.ACTION_UP && web != null) {
            @Suppress("DEPRECATION")
            onBackPressed()
            return true
        }
        if (event.keyCode == KeyEvent.KEYCODE_BACK && web != null) return true
        return super.dispatchKeyEvent(event)
    }

    override fun onPause() {
        super.onPause()
        web?.onPause()
    }

    override fun onResume() {
        super.onResume()
        web?.onResume()
    }

    override fun onDestroy() {
        web?.destroy()
        super.onDestroy()
    }

    companion object {
        private const val ADDRESS = "address"
        private const val BuildConfig_VERSION = "0.1.0"
    }
}
