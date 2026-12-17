package org.llmman.mrmanatee

import android.Manifest
import android.app.SearchManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.MediaStore
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * What only Android can do for the Rust program: open YouTube Music and ask
 * for the microphone. The Rust side calls these from its own threads.
 */
class Host(private val activity: MainActivity) {
    @Volatile
    private var answer: CountDownLatch? = null

    @Volatile
    private var granted = false

    /** Returns "" when the request was handed over, else a reason. */
    fun launch(actionJson: String): String {
        val action = JSONObject(actionJson)
        var result = ""
        val done = CountDownLatch(1)
        activity.runOnUiThread {
            result = try {
                when (action.getString("kind")) {
                    "open_url" -> openUrl(action.getString("url"))
                    "android_play_from_search" -> playFromSearch(action)
                    else -> ""
                }
            } catch (e: Exception) {
                e.message ?: "could not open YouTube Music"
            }
            done.countDown()
        }
        done.await(10, TimeUnit.SECONDS)
        return result
    }

    private fun openUrl(url: String): String = try {
        activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
        ""
    } catch (e: ActivityNotFoundException) {
        "no app or browser can open $url"
    }

    /**
     * The documented play-from-search intent, addressed to the YouTube Music
     * app. When that app is not installed, the same search opens on the web.
     */
    private fun playFromSearch(a: JSONObject): String {
        val intent = Intent(MediaStore.INTENT_ACTION_MEDIA_PLAY_FROM_SEARCH).apply {
            setPackage(a.getString("package"))
            putExtra(MediaStore.EXTRA_MEDIA_FOCUS, focusType(a.getString("media_focus")))
            putExtra(SearchManager.QUERY, a.getString("query"))
            a.optString("artist").takeIf { it.isNotEmpty() }?.let { putExtra(MediaStore.EXTRA_MEDIA_ARTIST, it) }
            a.optString("album").takeIf { it.isNotEmpty() }?.let { putExtra(MediaStore.EXTRA_MEDIA_ALBUM, it) }
            a.optString("title").takeIf { it.isNotEmpty() }?.let { putExtra(MediaStore.EXTRA_MEDIA_TITLE, it) }
            a.optString("playlist").takeIf { it.isNotEmpty() }?.let { putExtra("android.intent.extra.playlist", it) }
        }
        return try {
            activity.startActivity(intent)
            ""
        } catch (e: ActivityNotFoundException) {
            openUrl(a.getString("fallback_url"))
        }
    }

    @Suppress("DEPRECATION")
    private fun focusType(focus: String): String = when (focus) {
        "artist" -> MediaStore.Audio.Artists.ENTRY_CONTENT_TYPE
        "album" -> MediaStore.Audio.Albums.ENTRY_CONTENT_TYPE
        "playlist" -> MediaStore.Audio.Playlists.ENTRY_CONTENT_TYPE
        "song" -> "vnd.android.cursor.item/audio"
        else -> "vnd.android.cursor.item/*"
    }

    /** True once the microphone may be used; asks the user if needed and waits. */
    fun requestMicrophone(): Boolean {
        if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            return true
        }
        val latch = CountDownLatch(1)
        answer = latch
        activity.runOnUiThread {
            activity.requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), MainActivity.MIC_REQUEST)
        }
        latch.await(60, TimeUnit.SECONDS)
        return granted
    }

    fun onPermissionResult(ok: Boolean) {
        granted = ok
        answer?.countDown()
    }
}
