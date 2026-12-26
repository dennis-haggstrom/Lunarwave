package app.palantiri.palantiri

import android.app.ActivityManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.ConnectivityManager
import android.os.Build
import android.util.Log
import androidx.work.BackoffPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * Installs a downloaded update a few minutes after someone left the app, so
 * nobody has to press anything. Android 12 and newer lets an app update
 * itself without asking. Installing stops the app, so never while it is on
 * the screen (the small window too) or casts.
 */
class UpdateWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val c = applicationContext
        val path = prefs(c).getString("path", null) ?: return Result.success()
        if (Build.VERSION.SDK_INT < 31) return Result.success()
        val pm = c.packageManager
        val apk = File(path)
        val new = pm.getPackageArchiveInfo(path, 0)
        // Installed by now (this runs once more after the update), or gone.
        if (new == null || new.packageName != c.packageName ||
            new.longVersionCode <= pm.getPackageInfo(c.packageName, 0).longVersionCode) {
            prefs(c).edit().remove("path").apply()
            apk.delete()
            return Result.success()
        }
        if (!pm.canRequestPackageInstalls()) return Result.success()
        if (inUse()) return Result.retry()
        val installer = pm.packageInstaller
        return try {
            // What an earlier try left.
            for (s in installer.mySessions) try { installer.abandonSession(s.sessionId) } catch (_: Exception) { }
            val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
            params.setAppPackageName(c.packageName)
            params.setSize(apk.length())
            params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            val id = installer.createSession(params)
            installer.openSession(id).use { session ->
                session.openWrite("app", 0, apk.length()).use { out ->
                    apk.inputStream().use { it.copyTo(out, 1 shl 16) }
                    session.fsync(out)
                }
                // Someone came back while it was copied.
                if (isStopped || inUse()) {
                    session.abandon()
                    return Result.retry()
                }
                // Android fills in how it went, so it has to be mutable.
                val answer = PendingIntent.getBroadcast(c, id, Intent(c, UpdateAnswer::class.java),
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                session.commit(answer.intentSender)
            }
            Result.success()
        } catch (e: Exception) {
            Log.w(TAG, "The update could not be installed", e)
            Result.success() // The next time the app is left.
        }
    }

    private fun inUse(): Boolean {
        if (visible > 0) return true
        // Casting keeps a notification with controls (a foreground service).
        val me = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(me)
        return me.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE
    }

    companion object {
        const val TAG = "LunarwaveUpdate"
        private const val WORK = "lunarwave-update"
        private const val MINUTES = 3L

        /** How many of the app's screens are showing. */
        @Volatile private var visible = 0

        private fun prefs(c: Context) = c.getSharedPreferences("lunarwave_update", Context.MODE_PRIVATE)

        fun state(c: Context): Map<String, Boolean> {
            val net = c.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
            return mapOf(
                "android12" to (Build.VERSION.SDK_INT >= 31),
                "allowed" to (Build.VERSION.SDK_INT < 26 || c.packageManager.canRequestPackageInstalls()),
                "metered" to net.isActiveNetworkMetered,
            )
        }

        /** An update has been downloaded to [path]; null: never mind. */
        fun ready(c: Context, path: String?) {
            prefs(c).edit().putString("path", path).apply()
            if (path == null) WorkManager.getInstance(c).cancelUniqueWork(WORK)
            else if (visible == 0) plan(c)
        }

        fun opened(c: Context) {
            visible++
            if (prefs(c).contains("path")) WorkManager.getInstance(c).cancelUniqueWork(WORK)
        }

        fun left(c: Context) {
            visible = maxOf(0, visible - 1)
            if (visible == 0 && prefs(c).contains("path")) plan(c)
        }

        private fun plan(c: Context) {
            val work = OneTimeWorkRequestBuilder<UpdateWorker>()
                .setInitialDelay(MINUTES, TimeUnit.MINUTES)
                .setBackoffCriteria(BackoffPolicy.LINEAR, 5, TimeUnit.MINUTES)
                .build()
            WorkManager.getInstance(c).enqueueUniqueWork(WORK, ExistingWorkPolicy.REPLACE, work)
        }
    }
}

/** How it went. When Android wants to ask after all, the app asks at its next start. */
class UpdateAnswer : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        Log.i(UpdateWorker.TAG, "status $status ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: ""}")
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
            try { context.packageManager.packageInstaller.abandonSession(id) } catch (_: Exception) { }
        }
    }
}
