// apps/playfish-androidtv/app/src/main/java/org/playfish/tv/Updater.kt
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Android TV app updates: finds newer releases on GitHub and hands the APK to the installer.

package org.playfish.tv

import android.app.Activity
import android.app.AlertDialog
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import org.json.JSONArray
import kotlin.concurrent.thread

/**
 * Updates from the app's public GitHub repository (BuildConfig.UPDATE_REPO): a release tagged
 * playfish-tv-<version> with an .apk attached, newer than this one. The web app looks at start-up
 * and asks (About and its start-up popup); its UPDATE calls installNow(), which looks again here
 * and downloads it and hands it to Android's installer.
 *
 * Android only installs an update signed with the same key as the app already installed, and the
 * download is checked to be this app at a higher version before it's offered to the installer.
 * The first time, Android asks for Playfish to be allowed to install apps (Settings), once.
 */
class Updater(private val activity: Activity, private val busy: () -> Boolean) {
    private val prefs = activity.getSharedPreferences("playfish", Context.MODE_PRIVATE)
    private val repo = BuildConfig.UPDATE_REPO
    /** Waiting for "Install unknown apps" to be allowed (Settings), to carry on when back. */
    private var waiting: Release? = null
    private var receiver: BroadcastReceiver? = null

    data class Release(val version: String, val code: Int, val apk: String, val size: Long, val notes: String)

    val enabled get() = repo.isNotEmpty()

    /**
     * At start and on coming back: carries on an update that was waiting for "Install unknown
     * apps" to be allowed. (Looking for updates at start-up is the web app's now: it asks with
     * its own popup, and remembers an update declined there; this app before 0.4.0 looked daily.)
     */
    fun daily() {
        val r = waiting ?: return
        waiting = null
        if (mayInstall()) download(r)
    }

    /** Looks now; `quiet`: say nothing unless there's an update (else also "up to date"/errors). */
    fun check(quiet: Boolean) {
        if (!enabled) {
            if (!quiet) say("Updates", "This build of Playfish doesn't look for updates.")
            return
        }
        thread {
            val found = try {
                newest()
            } catch (e: Exception) {
                if (!quiet) activity.runOnUiThread { say("Updates", "Couldn't look for updates: ${e.message ?: e.javaClass.simpleName}") }
                return@thread
            }
            activity.runOnUiThread {
                if (found != null && found.code > BuildConfig.VERSION_CODE) {
                    // (Not over a film: asked again the next time Playfish comes back.)
                    if (quiet && busy()) return@runOnUiThread
                    prefs.edit().putLong(CHECKED, System.currentTimeMillis()).apply()
                    offer(found)
                } else {
                    prefs.edit().putLong(CHECKED, System.currentTimeMillis()).apply()
                    if (!quiet) say("Updates", "Playfish is up to date (version ${BuildConfig.VERSION_NAME}).")
                }
            }
        }
    }

    /**
     * The web app's About → UPDATE: looks again (its own repository only, whatever the page saw)
     * and installs the newest release straight away (the About already asked), else says why not.
     */
    fun installNow() {
        if (!enabled) return say("Updates", "This build of Playfish doesn't look for updates.")
        thread {
            val found = try {
                newest()
            } catch (e: Exception) {
                activity.runOnUiThread { say("Updates", "Couldn't look for updates: ${e.message ?: e.javaClass.simpleName}") }
                return@thread
            }
            activity.runOnUiThread {
                prefs.edit().putLong(CHECKED, System.currentTimeMillis()).apply()
                if (found != null && found.code > BuildConfig.VERSION_CODE) install(found)
                else say("Updates", "Playfish is up to date (version ${BuildConfig.VERSION_NAME}).")
            }
        }
    }

    /** The newest Playfish TV release in the repository, or null. */
    private fun newest(): Release? {
        val c = URL("https://api.github.com/repos/$repo/releases?per_page=30").openConnection() as HttpURLConnection
        c.connectTimeout = 10000
        c.readTimeout = 15000
        c.setRequestProperty("Accept", "application/vnd.github+json")
        c.setRequestProperty("User-Agent", "Playfish-TV/${BuildConfig.VERSION_NAME}")
        if (c.responseCode != 200) throw Exception("GitHub answered ${c.responseCode}")
        val list = JSONArray(c.inputStream.bufferedReader().use { it.readText() })
        var best: Release? = null
        for (i in 0 until list.length()) {
            val r = list.getJSONObject(i)
            if (r.optBoolean("draft") || r.optBoolean("prerelease")) continue
            val version = r.optString("tag_name").removePrefix(TAG).takeIf { r.optString("tag_name").startsWith(TAG) } ?: continue
            val code = codeOf(version) ?: continue
            val assets = r.optJSONArray("assets") ?: continue
            for (j in 0 until assets.length()) {
                val a = assets.getJSONObject(j)
                if (!a.optString("name").endsWith(".apk")) continue
                if (best == null || code > best.code) best = Release(version, code, a.getString("browser_download_url"), a.optLong("size"), r.optString("body"))
                break
            }
        }
        return best
    }

    private fun offer(r: Release) {
        val notes = r.notes.trim().let { if (it.length > 700) it.take(700) + "…" else it }
        AlertDialog.Builder(activity)
            .setTitle("Playfish ${r.version} is available")
            .setMessage("You have version ${BuildConfig.VERSION_NAME}." + if (notes.isNotEmpty()) "\n\n$notes" else "")
            .setPositiveButton("Update") { _, _ -> install(r) }
            .setNegativeButton("Later", null)
            .show()
    }

    private fun mayInstall() = Build.VERSION.SDK_INT < Build.VERSION_CODES.O || activity.packageManager.canRequestPackageInstalls()

    private fun install(r: Release) {
        if (mayInstall()) return download(r)
        AlertDialog.Builder(activity)
            .setTitle("Allow Playfish to install its updates")
            .setMessage("Android asks for this once. On the next screen, turn on \"Allow from this source\", then press Back.")
            .setPositiveButton("Continue") { _, _ ->
                waiting = r
                try {
                    activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
                } catch (e: Exception) {
                    waiting = null
                    say("Updates", "Couldn't open that setting: turn on Settings → Apps → Special app access → Install unknown apps → Playfish.")
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun download(r: Release) {
        val bar = ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal).apply { max = 100 }
        val text = TextView(activity).apply { text = "Downloading Playfish ${r.version}…" }
        val box = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(60, 40, 60, 20)
            addView(text)
            addView(bar)
        }
        var cancelled = false
        val dialog = AlertDialog.Builder(activity).setTitle("Updating Playfish").setView(box).setCancelable(false)
            .setNegativeButton("Cancel") { _, _ -> cancelled = true }.show()
        thread {
            val file = File(activity.cacheDir, "playfish-update.apk")
            try {
                val c = URL(r.apk).openConnection() as HttpURLConnection
                c.connectTimeout = 10000
                c.readTimeout = 30000
                c.setRequestProperty("User-Agent", "Playfish-TV/${BuildConfig.VERSION_NAME}")
                val total = c.contentLengthLong.takeIf { it > 0 } ?: r.size
                c.inputStream.use { input ->
                    file.outputStream().use { out ->
                        val buf = ByteArray(64 * 1024)
                        var done = 0L
                        while (true) {
                            if (cancelled) return@thread
                            val n = input.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            done += n
                            if (total > 0) activity.runOnUiThread { bar.progress = (done * 100 / total).toInt() }
                        }
                    }
                }
                // This app, newer: anything else is refused before Android's installer sees it.
                val info = activity.packageManager.getPackageArchiveInfo(file.path, 0)
                @Suppress("DEPRECATION")
                val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info?.longVersionCode ?: 0 else (info?.versionCode ?: 0).toLong()
                if (info?.packageName != activity.packageName || code <= BuildConfig.VERSION_CODE) throw Exception("the download isn't a newer Playfish")
                activity.runOnUiThread {
                    dialog.dismiss()
                    hand(file)
                }
            } catch (e: Exception) {
                file.delete()
                activity.runOnUiThread {
                    dialog.dismiss()
                    if (!cancelled) say("Updates", "The update didn't download: ${e.message ?: e.javaClass.simpleName}")
                }
            }
        }
    }

    /** Gives the APK to Android's installer (it asks to confirm; then Playfish restarts new). */
    private fun hand(file: File) {
        val installer = activity.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply { setAppPackageName(activity.packageName) }
        val id = installer.createSession(params)
        installer.openSession(id).use { session ->
            session.openWrite("playfish", 0, file.length()).use { out ->
                file.inputStream().use { it.copyTo(out) }
                session.fsync(out)
            }
            listen()
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val done = PendingIntent.getBroadcast(activity, id, Intent(INSTALLED).setPackage(activity.packageName), flags)
            session.commit(done.intentSender)
        }
    }

    /** The installer's answer: show its confirmation, or say why it didn't install. */
    private fun listen() {
        if (receiver != null) return
        val r = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
                    PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                        @Suppress("DEPRECATION")
                        val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)
                        if (confirm != null) activity.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    }
                    PackageInstaller.STATUS_SUCCESS -> {}
                    PackageInstaller.STATUS_FAILURE_ABORTED -> {}
                    else -> say("Updates", "Android didn't install the update (${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: status}).")
                }
            }
        }
        receiver = r
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) activity.registerReceiver(r, IntentFilter(INSTALLED), Context.RECEIVER_NOT_EXPORTED)
        else activity.registerReceiver(r, IntentFilter(INSTALLED))
    }

    fun close() {
        receiver?.let { runCatching { activity.unregisterReceiver(it) } }
        receiver = null
    }

    private fun say(title: String, message: String) {
        if (activity.isFinishing) return
        AlertDialog.Builder(activity).setTitle(title).setMessage(message).setPositiveButton("OK", null).show()
    }

    companion object {
        private const val TAG = "playfish-tv-"
        private const val CHECKED = "updateChecked"
        private const val INSTALLED = "org.playfish.tv.UPDATE_INSTALLED"

        /** "0.3.0" → 300 (as build.gradle.kts makes versionCode); null if it isn't one. */
        fun codeOf(version: String): Int? {
            val p = version.split(".").map { it.toIntOrNull() ?: return null }
            if (p.size != 3) return null
            return p[0] * 10000 + p[1] * 100 + p[2]
        }
    }
}
