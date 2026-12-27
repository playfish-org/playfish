// apps/playfish-androidtv/app/src/main/java/org/playfish/tv/MainActivity.kt
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Android TV app: Playfish's web app full screen, driven with the remote.

package org.playfish.tv

import android.annotation.SuppressLint
import android.app.Activity
import android.app.SearchManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.media.tv.TvContract
import android.os.Build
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
import java.net.URLEncoder
import org.json.JSONArray
import kotlin.concurrent.thread

/**
 * Playfish on Android TV: Playfish's web app, full screen, in the TV layout. The first time (and
 * from Preferences → "Change Playfish's address"), it asks where Playfish is.
 *
 * The page talks to the app through window.PlayfishTV (changeServer, keepAwake), and the app hands
 * the remote's Back to the page (window.playfishBack()), which closes a dialog, leaves the player's
 * controls or goes back a page, and says when it's at Home (the app then closes).
 *
 * On the TV's home screen: what someone is partway through (and their next episodes) is listed in
 * the system's Watch Next ("Continue watching" on Google TV), from what Home hands over
 * (window.PlayfishTV.watchNext); picking one opens Playfish there (the "path" extra). Voice search
 * ("search for … on Playfish") opens Playfish's search.
 */
class MainActivity : Activity() {
    private var web: WebView? = null
    private val prefs by lazy { getSharedPreferences("playfish", Context.MODE_PRIVATE) }
    /** Updates from GitHub (Updater.kt); not offered while something plays. */
    private val updater by lazy { Updater(this) { web?.url?.contains("/play/") == true } }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Chrome's developer tools may connect (for measuring) only when started over adb with
        // `am start -n org.playfish.tv/.MainActivity --ez debug true`: whoever can do that has the
        // TV already.
        if (intent?.getBooleanExtra("debug", false) == true) WebView.setWebContentsDebuggingEnabled(true)
        val address = prefs.getString(ADDRESS, null)
        if (address == null) showSetup(null) else showPlayfish(address, pathOf(intent))
    }

    /** Opened again while running (from the home screen's Continue watching, or voice search). */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val address = prefs.getString(ADDRESS, null) ?: return
        val path = pathOf(intent) ?: return
        val w = web
        if (w == null) showPlayfish(address, path) else w.loadUrl(address + path)
    }

    /** Where in Playfish an intent asks for: a page ("path"), or a search; null for Home. */
    private fun pathOf(intent: Intent?): String? {
        if (intent == null) return null
        intent.getStringExtra(PATH)?.takeIf { it.startsWith("/") }?.let { return it }
        if (intent.action == Intent.ACTION_SEARCH || intent.action == "com.google.android.gms.actions.SEARCH_ACTION") {
            val q = intent.getStringExtra(SearchManager.QUERY)?.trim().orEmpty()
            if (q.isNotEmpty()) return "/search?q=" + URLEncoder.encode(q, "UTF-8").replace("+", "%20")
        }
        return null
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
                        showPlayfish(url, null)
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
    private fun showPlayfish(address: String, path: String?) {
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
            userAgentString = "$userAgentString PlayfishTV/${BuildConfig.VERSION_NAME}"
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
        w.loadUrl(address + (path ?: ""))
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
        val retry = Button(this).apply { text = getString(R.string.retry); setOnClickListener { showPlayfish(address, null) } }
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

        /** This app's version ("0.3.0"), for Preferences. */
        @JavascriptInterface
        fun appVersion(): String = BuildConfig.VERSION_NAME

        /** Preferences → "Check for updates": looks now, and says what it found. */
        @JavascriptInterface
        fun checkForUpdate() = runOnUiThread { updater.check(quiet = false) }

        /** About → UPDATE: downloads the newest release and hands it to Android's installer. */
        @JavascriptInterface
        fun installUpdate() = runOnUiThread { updater.installNow() }

        /** Continue watching and Next up, for the TV's home screen (a JSON list, watchNext.ts). */
        @JavascriptInterface
        fun watchNext(items: String) {
            thread {
                try {
                    syncWatchNext(JSONArray(items))
                } catch (e: Exception) {
                    android.util.Log.w("Playfish", "Watch Next: ${e.message}")
                }
            }
        }
    }

    // ---------------------------------------------------------------- the TV's home screen

    /**
     * Makes the system's Watch Next list this app's entries exactly `items`: each kept by its id
     * ("movie:12"), updated in place, added or taken away. (The system only shows an app its own
     * entries.)
     */
    private fun syncWatchNext(items: JSONArray) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val uri = TvContract.WatchNextPrograms.CONTENT_URI
        val ours = mutableMapOf<String, Long>()
        contentResolver.query(uri, arrayOf("_id", "internal_provider_id"), null, null, null)?.use { c ->
            while (c.moveToNext()) c.getString(1)?.let { ours[it] = c.getLong(0) }
        }
        val wanted = mutableSetOf<String>()
        for (i in 0 until items.length()) {
            val it = items.getJSONObject(i)
            val id = it.getString("id")
            wanted.add(id)
            val open = Intent(this, MainActivity::class.java).putExtra(PATH, it.getString("path")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            val v = ContentValues().apply {
                put("type", if (it.getString("kind") == "movie") TYPE_MOVIE else TYPE_TV_EPISODE)
                put("watch_next_type", if (it.optBoolean("next")) WATCH_NEXT_TYPE_NEXT else WATCH_NEXT_TYPE_CONTINUE)
                put("last_engagement_time_utc_millis", it.getLong("updated"))
                put("title", it.getString("title"))
                put("episode_title", it.optString("subtitle"))
                put("short_description", it.optString("subtitle"))
                if (!it.isNull("image")) put("poster_art_uri", it.getString("image"))
                put("poster_art_aspect_ratio", ASPECT_RATIO_16_9)
                put("intent_uri", open.toUri(Intent.URI_INTENT_SCHEME))
                put("internal_provider_id", id)
                val duration = (it.optDouble("duration", 0.0) * 1000).toLong()
                if (duration > 0) {
                    put("duration_millis", duration)
                    put("last_playback_position_millis", (it.optDouble("position", 0.0) * 1000).toLong())
                }
            }
            val row = ours[id]
            if (row != null) contentResolver.update(TvContract.buildWatchNextProgramUri(row), v, null, null)
            else contentResolver.insert(uri, v)
        }
        for ((id, row) in ours) if (id !in wanted) contentResolver.delete(TvContract.buildWatchNextProgramUri(row), null, null)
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
        if (web != null) updater.daily()
    }

    override fun onDestroy() {
        updater.close()
        web?.destroy()
        super.onDestroy()
    }

    companion object {
        private const val ADDRESS = "address"
        private const val PATH = "path"

        // TvContract's values for Watch Next (the framework keeps them on an interface Kotlin
        // can't reach through WatchNextPrograms).
        private const val TYPE_MOVIE = 0
        private const val TYPE_TV_EPISODE = 3
        private const val WATCH_NEXT_TYPE_CONTINUE = 0
        private const val WATCH_NEXT_TYPE_NEXT = 1
        private const val ASPECT_RATIO_16_9 = 0
    }
}
