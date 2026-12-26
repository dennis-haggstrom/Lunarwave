package app.palantiri.palantiri

import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.media.tv.TvContract.WatchNextPrograms
import android.net.Uri
import android.os.Build

/**
 * "Continue watching" on the home screen of a Google TV: half-watched films
 * and next episodes, there before Lunarwave is even opened. Pressing one
 * opens the app, which plays it (see "opened" in MainActivity).
 *
 * The TV keeps one list for the whole box, so it shows whoever used the app
 * last. The app hands over the whole list each time Home is fetched.
 */
object TvHome {
    private const val SCHEME = "lunarwave"

    /** The columns it writes back need no more than these. */
    private val COLUMNS = arrayOf(
        WatchNextPrograms._ID,
        WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID,
        WatchNextPrograms.COLUMN_BROWSABLE,
        WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS,
        WatchNextPrograms.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS,
    )

    private class Row(val id: Long, val hidden: Boolean, val pos: Long, val at: Long)

    fun supported() = Build.VERSION.SDK_INT >= 26

    fun show(context: Context, items: List<Map<String, Any?>>) {
        if (!supported()) return
        val cr = context.contentResolver
        val old = HashMap<String, Row>()
        // Apps only see their own rows here.
        cr.query(WatchNextPrograms.CONTENT_URI, COLUMNS, null, null, null)?.use { c ->
            while (c.moveToNext()) {
                old[c.getString(1) ?: continue] = Row(c.getLong(0), c.getInt(2) == 0, c.getLong(3), c.getLong(4))
            }
        }
        val now = System.currentTimeMillis()
        items.forEachIndexed { i, m ->
            val key = m["key"] as String
            val pos = (m["pos"] as Number).toLong()
            val was = old.remove(key)
            // Taken off the row by hand: it stays off until it is watched further.
            if (was != null && was.hidden && was.pos == pos) return@forEachIndexed
            val v = values(context, m, pos)
            // Newest first: the app sends the last watched first. One that
            // hasn't moved keeps its place among the other apps' films.
            v.put(WatchNextPrograms.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS,
                if (was != null && was.pos == pos) was.at else now - i * 60_000L)
            if (was == null || was.hidden) {
                if (was != null) cr.delete(ContentUris.withAppendedId(WatchNextPrograms.CONTENT_URI, was.id), null, null)
                cr.insert(WatchNextPrograms.CONTENT_URI, v)
            } else {
                cr.update(ContentUris.withAppendedId(WatchNextPrograms.CONTENT_URI, was.id), v, null, null)
            }
        }
        for (r in old.values) cr.delete(ContentUris.withAppendedId(WatchNextPrograms.CONTENT_URI, r.id), null, null)
    }

    private fun values(context: Context, m: Map<String, Any?>, pos: Long) = ContentValues().apply {
        val episode = m["season"] != null
        put(WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID, m["key"] as String)
        put(WatchNextPrograms.COLUMN_TYPE, if (episode) WatchNextPrograms.TYPE_TV_EPISODE else WatchNextPrograms.TYPE_MOVIE)
        put(WatchNextPrograms.COLUMN_WATCH_NEXT_TYPE,
            if (pos > 0) WatchNextPrograms.WATCH_NEXT_TYPE_CONTINUE else WatchNextPrograms.WATCH_NEXT_TYPE_NEXT)
        put(WatchNextPrograms.COLUMN_TITLE, m["title"] as String)
        (m["story"] as String?)?.let { put(WatchNextPrograms.COLUMN_SHORT_DESCRIPTION, it.take(250)) }
        if (episode) {
            put(WatchNextPrograms.COLUMN_SEASON_DISPLAY_NUMBER, (m["season"] as Number).toString())
            put(WatchNextPrograms.COLUMN_EPISODE_DISPLAY_NUMBER, (m["episode"] as Number).toString())
            (m["name"] as String?)?.let { put(WatchNextPrograms.COLUMN_EPISODE_TITLE, it) }
        }
        (m["image"] as String?)?.let {
            put(WatchNextPrograms.COLUMN_POSTER_ART_URI, it)
            put(WatchNextPrograms.COLUMN_POSTER_ART_ASPECT_RATIO, WatchNextPrograms.ASPECT_RATIO_16_9)
        }
        put(WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS, pos)
        (m["length"] as Number?)?.toLong()?.takeIf { it > 0 }?.let { put(WatchNextPrograms.COLUMN_DURATION_MILLIS, it) }
        val open = Intent(Intent.ACTION_VIEW, Uri.parse("$SCHEME://play/${m["key"]}"), context, MainActivity::class.java)
        put(WatchNextPrograms.COLUMN_INTENT_URI, open.toUri(Intent.URI_INTENT_SCHEME))
    }

    /** "movie/12/3" (kind, id, person) when [intent] came from the row. */
    fun opened(intent: Intent?): String? {
        val u = intent?.data ?: return null
        return if (u.scheme == SCHEME && u.host == "play") u.path?.trim('/') else null
    }
}
