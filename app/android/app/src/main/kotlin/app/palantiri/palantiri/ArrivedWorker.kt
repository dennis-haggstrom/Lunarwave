package app.palantiri.palantiri

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit

/**
 * Asks the server every 15 minutes or so (Android decides exactly when)
 * whether something this person asked for has arrived, and tells them
 * with a notification, also while the app is closed. No Google services:
 * the phone asks the Palantíri server itself.
 */
class ArrivedWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val prefs = applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val server = prefs.getString("server", null) ?: return Result.success()
        val token = prefs.getString("token", null) ?: return Result.success()
        return try {
            val conn = URL("$server/api/requests/arrived").openConnection() as HttpURLConnection
            conn.connectTimeout = 15000
            conn.readTimeout = 20000
            conn.setRequestProperty("Authorization", "Bearer $token")
            if (conn.responseCode == 401) {
                // Signed out on the server: stop asking.
                stop(applicationContext)
                return Result.success()
            }
            if (conn.responseCode != 200) return Result.retry()
            val list = JSONArray(conn.inputStream.bufferedReader().readText())
            val told = (prefs.getString("told", "") ?: "").split(",").filter { it.isNotEmpty() }.toMutableList()
            for (i in 0 until list.length()) {
                val r = list.getJSONObject(i)
                val id = r.getLong("id").toString()
                if (id in told) continue
                val title = r.optString("title", "Your request")
                val year = if (r.isNull("year")) "" else " (${r.getInt("year")})"
                val show = r.optString("kind") == "show" || r.optString("kind") == "tv"
                notify(applicationContext, id.toInt(), "$title$year is here",
                    if (show) "The show you asked for is ready to watch." else "The film you asked for is ready to watch.")
                told.add(id)
            }
            prefs.edit().putString("told", told.takeLast(300).joinToString(",")).apply()
            checkAlerts(server, token)
            checkEpisodes(server, token)
            Result.success()
        } catch (_: Exception) {
            Result.retry()
        }
    }

    /**
     * Keepers only: problems on the server (disk nearly full, backup
     * failed, Radarr/Sonarr not answering, conversions failing). Others get
     * a 403 and nothing happens.
     */
    private fun checkAlerts(server: String, token: String) {
        val prefs = applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val last = prefs.getLong("alert", -1L)
        try {
            val url = if (last < 0) "$server/api/alerts" else "$server/api/alerts?after=$last"
            val conn = URL(url).openConnection() as HttpURLConnection
            conn.connectTimeout = 15000
            conn.readTimeout = 20000
            conn.setRequestProperty("Authorization", "Bearer $token")
            if (conn.responseCode != 200) return
            val list = JSONArray(conn.inputStream.bufferedReader().readText())
            var newest = last
            for (i in 0 until list.length()) {
                val a = list.getJSONObject(i)
                val id = a.getLong("id")
                if (id > newest) newest = id
                // The first time only learns where the log is; old alerts stay quiet.
                if (last >= 0) notify(applicationContext, (id % 100000).toInt() + 500000, "Palantíri server", a.optString("text"), ALERTS)
            }
            if (last < 0 && list.length() == 0) newest = 0
            if (newest != last) prefs.edit().putLong("alert", newest).apply()
        } catch (_: Exception) { }
    }

    /** New episodes of shows this person follows (the show page's Follow). */
    private fun checkEpisodes(server: String, token: String) {
        val prefs = applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val last = prefs.getLong("episode", -1L)
        try {
            val url = if (last < 0) "$server/api/episodes/new" else "$server/api/episodes/new?after=$last"
            val conn = URL(url).openConnection() as HttpURLConnection
            conn.connectTimeout = 15000
            conn.readTimeout = 20000
            conn.setRequestProperty("Authorization", "Bearer $token")
            if (conn.responseCode != 200) return
            val body = JSONObject(conn.inputStream.bufferedReader().readText())
            val items = body.optJSONArray("items") ?: JSONArray()
            // Several of one show at once (a whole season): one notice.
            val byShow = LinkedHashMap<Long, MutableList<JSONObject>>()
            for (i in 0 until items.length()) {
                val e = items.getJSONObject(i)
                byShow.getOrPut(e.getLong("show_id")) { mutableListOf() }.add(e)
            }
            for ((show, eps) in byShow) {
                val first = eps.first()
                val name = first.optString("show_title", "A show you follow")
                val text = if (eps.size == 1) {
                    val t = if (first.isNull("title")) "" else " · ${first.optString("title")}"
                    "S${first.getInt("season")} E${first.getInt("episode")}$t is ready to watch."
                } else "${eps.size} new episodes are ready to watch."
                notify(applicationContext, (show % 100000).toInt() + 700000, "New episode of $name", text, EPISODES)
            }
            prefs.edit().putLong("episode", body.optLong("last", last)).apply()
        } catch (_: Exception) { }
    }

    companion object {
        private const val EPISODES = "episodes"
        private const val ALERTS = "alerts"
        const val PREFS = "palantiri_arrivals"
        private const val WORK = "palantiri-arrivals"
        private const val CHANNEL = "arrivals"

        fun start(context: Context, server: String, token: String) {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            prefs.edit().putString("server", server.trimEnd('/')).putString("token", token).apply()
            val work = PeriodicWorkRequestBuilder<ArrivedWorker>(15, TimeUnit.MINUTES)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.UPDATE, work)
        }

        fun stop(context: Context) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().remove("token").apply()
            WorkManager.getInstance(context).cancelUniqueWork(WORK)
        }

        /** Requests the app has already shown: the phone won't tell about them again. */
        fun alreadyTold(context: Context, ids: List<String>) {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val told = (prefs.getString("told", "") ?: "").split(",").filter { it.isNotEmpty() }.toMutableList()
            for (id in ids) if (id !in told) told.add(id)
            prefs.edit().putString("told", told.takeLast(300).joinToString(",")).apply()
        }

        private fun notify(context: Context, id: Int, title: String, text: String, channel: String = CHANNEL) {
            if (Build.VERSION.SDK_INT >= 33 &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return
            val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            if (Build.VERSION.SDK_INT >= 26 && nm.getNotificationChannel(channel) == null) {
                val name = when (channel) { ALERTS -> "Server problems (Keepers)"; EPISODES -> "New episodes of shows you follow"; else -> "Requests that arrived" }
                nm.createNotificationChannel(NotificationChannel(channel, name, NotificationManager.IMPORTANCE_DEFAULT))
            }
            val open = context.packageManager.getLaunchIntentForPackage(context.packageName)
                ?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            val pending = PendingIntent.getActivity(context, id, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val n = NotificationCompat.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_stat_palantiri)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                .setContentIntent(pending)
                .setAutoCancel(true)
                .build()
            try { NotificationManagerCompat.from(context).notify(1000 + id, n) } catch (_: SecurityException) { }
        }
    }
}
