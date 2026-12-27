// apps/playfish-androidtv/app/src/main/java/org/playfish/tv/MainActivity.kt
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Android TV app: Playfish's web app full screen (libfish's TV shell), with Watch Next and search.

package org.playfish.tv

import android.app.SearchManager
import android.content.ContentValues
import android.content.Intent
import android.media.tv.TvContract
import android.os.Build
import android.webkit.JavascriptInterface
import java.net.URLEncoder
import org.json.JSONArray
import org.playfish.tvshell.ShellActivity
import kotlin.concurrent.thread

/**
 * Playfish on Android TV: libfish's TV shell (the web app full screen, its address asked the first
 * time, the remote's Back handed to the page, updates from GitHub), and what only Playfish has.
 *
 * On the TV's home screen: what someone is partway through (and their next episodes) is listed in
 * the system's Watch Next ("Continue watching" on Google TV), from what Home hands over
 * (window.PlayfishTV.watchNext); picking one opens Playfish there (the "path" extra). Voice search
 * ("search for … on Playfish") opens Playfish's search.
 */
class MainActivity : ShellActivity() {
    override val app = App(
        name = "Playfish",
        bridge = "PlayfishTV",
        prefs = "playfish",
        checkPath = "/api/status",
        checkMarker = "\"configured\"",
        example = "http://192.168.1.10:7980",
        versionName = BuildConfig.VERSION_NAME,
        versionCode = BuildConfig.VERSION_CODE,
        updateRepo = BuildConfig.UPDATE_REPO,
        releaseTag = "playfish-tv-",
    )

    /** Not while something plays (no update question over a film). */
    override fun busy() = web?.url?.contains("/play/") == true

    /** A page ("path"), or a voice search. */
    override fun pathOf(intent: Intent?): String? {
        super.pathOf(intent)?.let { return it }
        if (intent?.action == Intent.ACTION_SEARCH || intent?.action == "com.google.android.gms.actions.SEARCH_ACTION") {
            val q = intent.getStringExtra(SearchManager.QUERY)?.trim().orEmpty()
            if (q.isNotEmpty()) return "/search?q=" + URLEncoder.encode(q, "UTF-8").replace("+", "%20")
        }
        return null
    }

    override fun bridge(): Bridge = PlayfishBridge()

    /** The shell's bridge, and Playfish's own. */
    inner class PlayfishBridge : Bridge() {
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
            val open = Intent(this, MainActivity::class.java).putExtra(ShellActivity.PATH, it.getString("path")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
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

    companion object {
        // TvContract's values for Watch Next (the framework keeps them on an interface Kotlin
        // can't reach through WatchNextPrograms).
        private const val TYPE_MOVIE = 0
        private const val TYPE_TV_EPISODE = 3
        private const val WATCH_NEXT_TYPE_CONTINUE = 0
        private const val WATCH_NEXT_TYPE_NEXT = 1
        private const val ASPECT_RATIO_16_9 = 0
    }
}
