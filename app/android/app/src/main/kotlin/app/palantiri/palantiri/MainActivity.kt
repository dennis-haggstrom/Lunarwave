package app.palantiri.palantiri

import android.app.UiModeManager
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.provider.Settings
import android.speech.RecognizerIntent
import androidx.core.content.FileProvider
import com.google.android.gms.cast.TextTrackStyle
import com.google.android.gms.cast.framework.CastContext
import java.io.File
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.media.MediaCodecList
import android.os.Build
import android.app.PictureInPictureParams
import android.util.Rational
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.android.TransparencyMode
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    /** Subtitles on the TV being cast to: with a dark edge, as [SubLook] says. */
    private fun styleCastSubtitles() {
        val client = CastContext.getSharedInstance(this).sessionManager.currentCastSession?.remoteMediaClient ?: return
        if (!client.hasMediaSession()) return
        client.setTextTrackStyle(TextTrackStyle().apply {
            foregroundColor = SubLook.color
            backgroundColor = SubLook.back
            fontScale = SubLook.scale
            windowType = TextTrackStyle.WINDOW_TYPE_NONE
            edgeType = TextTrackStyle.EDGE_TYPE_OUTLINE
            edgeColor = Color.BLACK
        })
    }

    /**
     * Why the app stopped since the last time this was told: the newest
     * crash, freeze (ANR) or other stop that someone noticed, with Android's
     * description and the start of the trace. "exitTold" marks it as told.
     */
    private fun lastExit(): Map<String, String>? {
        if (Build.VERSION.SDK_INT < 30) return null
        return try {
            val am = getSystemService(Context.ACTIVITY_SERVICE) as android.app.ActivityManager
            val told = exits().getLong("told", 0L)
            val new = am.getHistoricalProcessExitReasons(packageName, 0, 16).filter { it.timestamp > told }
            // Not only the very last one: a crash is often followed by an
            // ordinary stop.
            val info = new.firstOrNull { problem(it) != null }
            if (info == null) {
                new.firstOrNull()?.let { told(it.timestamp) }
                return null
            }
            val reason = problem(info)!!
            var trace = ""
            try {
                info.traceInputStream?.use { st ->
                    // An ANR trace lists every thread; what matters is the
                    // main thread (what kept it from taking the key).
                    val all = st.readBytes().toString(Charsets.UTF_8)
                    val main = Regex("(?s)\n\"main\".*?\n\n").find(all)?.value?.trim()
                    trace = if (main != null) main.take(5000) else all.take(5000)
                }
            } catch (_: Exception) {}
            mapOf(
                "reason" to reason,
                "description" to (info.description ?: ""),
                "pss_mb" to (info.pss / 1024).toString(),
                "rss_mb" to (info.rss / 1024).toString(),
                "at" to info.timestamp.toString(),
                "told" to new.first().timestamp.toString(),
                "trace" to trace,
                "device" to "${Build.MANUFACTURER} ${Build.MODEL} (${Build.DEVICE})",
            )
        } catch (_: Exception) { null }
    }

    private fun exits() = getSharedPreferences("palantiri_exits", Context.MODE_PRIVATE)
    private fun told(at: Long) = exits().edit().putLong("told", at).apply()

    /**
     * What to call this stop, or null when it is nothing: closing the app,
     * swiping it away, or Android clearing out an app nobody is using.
     */
    @android.annotation.TargetApi(30)
    private fun problem(i: android.app.ApplicationExitInfo): String? {
        when (i.reason) {
            android.app.ApplicationExitInfo.REASON_CRASH -> return "crash"
            android.app.ApplicationExitInfo.REASON_CRASH_NATIVE -> return "native crash"
            android.app.ApplicationExitInfo.REASON_ANR -> return "froze (ANR)"
            android.app.ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> return "failed to start"
            android.app.ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> return "too much CPU or memory"
            android.app.ApplicationExitInfo.REASON_USER_REQUESTED,
            android.app.ApplicationExitInfo.REASON_USER_STOPPED,
            android.app.ApplicationExitInfo.REASON_PERMISSION_CHANGE,
            // Newer names: frozen, changed and updated.
            14, 15, 16 -> return null
        }
        val used = i.importance <= android.app.ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE
        val swiped = Regex("remove task|swipe|recent", RegexOption.IGNORE_CASE).containsMatchIn(i.description ?: "")
        if (!used || swiped) return null
        return when (i.reason) {
            android.app.ApplicationExitInfo.REASON_LOW_MEMORY -> "out of memory"
            android.app.ApplicationExitInfo.REASON_EXIT_SELF -> if (i.status == 0) null else "stopped while in use (status ${i.status})"
            android.app.ApplicationExitInfo.REASON_SIGNALED -> "stopped while in use (signal ${i.status})"
            else -> "stopped while in use (reason ${i.reason})"
        }
    }

    /** Voice search: Android's own "speak now" screen, which needs no microphone permission from us. */
    private fun speech() = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_WEB_SEARCH)
        .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)

    private var heard: MethodChannel.Result? = null

    private fun listen(prompt: String?, result: MethodChannel.Result) {
        heard?.success(null)
        heard = result
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(speech().putExtra(RecognizerIntent.EXTRA_PROMPT, prompt), LISTEN)
        } catch (_: Exception) {
            heard = null
            result.error("listen", "This device has no voice typing", null)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == LISTEN) {
            val text = if (resultCode == RESULT_OK)
                data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull() else null
            heard?.success(text)
            heard = null
            return
        }
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
    }

    private val LISTEN = 41

    private var channel: MethodChannel? = null
    private var exo: ExoEngine? = null

    /**
     * Google TV (not the Chromecast 4K, which gets converted streams): the
     * Lunarwave player uses Android's own player (ExoEngine), whose picture
     * sits behind the app, so the app's surface is see-through.
     */
    private val exoTv: Boolean by lazy {
        val ui = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
        val pm = packageManager
        val tv = ui.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION ||
            pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK) ||
            pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
        tv && Build.DEVICE != "sabrina"
    }

    /** Pressed on the TV's home screen while the app was in the background. */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
    }

    override fun getTransparencyMode(): TransparencyMode =
        if (exoTv) TransparencyMode.transparent else TransparencyMode.opaque
    /** True while a film plays on a phone: leaving the app shrinks it into a small window. */
    private var pipReady = false

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        if (exoTv) exo = ExoEngine(this, flutterEngine.dartExecutor.binaryMessenger)
        val ch = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "palantiri/device")
        channel = ch
        ch.setMethodCallHandler { call, result ->
            when (call.method) {
                "pipReady" -> { setPipReady(call.argument<Boolean>("ready") == true); result.success(null) }
                "pipNow" -> result.success(enterPip())
                "lastExit" -> result.success(lastExit())
                "exitTold" -> { call.argument<String>("at")?.toLongOrNull()?.let { told(it) }; result.success(null) }
                "watchRequests" -> {
                    ArrivedWorker.start(this, call.argument<String>("server")!!, call.argument<String>("token")!!, call.argument<String>("lang") ?: "en")
                    result.success(null)
                }
                "stopRequests" -> { ArrivedWorker.stop(this); result.success(null) }
                "download" -> result.success(startDownload(
                    call.argument<String>("url")!!, call.argument<String>("title")!!, call.argument<String>("name")!!))
                "downloads" -> result.success(downloadStates(call.argument<List<Number>>("ids") ?: emptyList()))
                "removeDownload" -> {
                    val dm = getSystemService(Context.DOWNLOAD_SERVICE) as android.app.DownloadManager
                    dm.remove(call.argument<Number>("id")!!.toLong())
                    result.success(null)
                }
                "freeSpace" -> result.success((getExternalFilesDir(null) ?: filesDir).usableSpace)
                "toldRequests" -> {
                    ArrivedWorker.alreadyTold(this, call.argument<List<String>>("ids") ?: emptyList())
                    result.success(null)
                }
                "askNotifications" -> {
                    if (Build.VERSION.SDK_INT >= 33 &&
                        checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                        requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 7)
                    }
                    result.success(null)
                }
                "fingerCan" -> result.success(PinFinger.can(this))
                "fingerHas" -> result.success(PinFinger.has(this, call.argument<String>("who")!!))
                "fingerForget" -> { PinFinger.forget(this, call.argument<String>("who")!!); result.success(null) }
                "fingerSave" -> PinFinger.save(this, call.argument<String>("who")!!, call.argument<String>("pin")!!,
                    call.argument<String>("title")!!, call.argument<String>("cancel")!!) { result.success(it) }
                "fingerRead" -> PinFinger.read(this, call.argument<String>("who")!!,
                    call.argument<String>("title")!!, call.argument<String>("cancel")!!) { result.success(it) }
                "canListen" -> result.success(speech().resolveActivity(packageManager) != null)
                "listen" -> listen(call.argument<String>("prompt"), result)
                "subLook" -> {
                    SubLook.scale = (call.argument<Number>("scale") ?: 1).toFloat()
                    SubLook.color = (call.argument<Number>("color") ?: Color.WHITE).toInt()
                    SubLook.back = (call.argument<Number>("back") ?: 0).toInt()
                    exo?.restyle()
                    try { styleCastSubtitles() } catch (_: Exception) {}
                    result.success(null)
                }
                "castSubtitles" -> {
                    // Without a cast session (or Google's services) there is nothing to style.
                    try { styleCastSubtitles() } catch (_: Exception) {}
                    result.success(null)
                }
                "tvHome" -> {
                    @Suppress("UNCHECKED_CAST")
                    val items = call.arguments as? List<Map<String, Any?>> ?: emptyList()
                    // Off the screen's own thread; a box without that row just has none.
                    if (exoTv || Build.DEVICE == "sabrina") Thread { try { TvHome.show(applicationContext, items) } catch (_: Exception) {} }.start()
                    result.success(null)
                }
                "opened" -> {
                    // Once: turning back to the app later shouldn't play it again.
                    val what = TvHome.opened(intent)
                    if (what != null) intent = Intent(this, MainActivity::class.java)
                    result.success(what)
                }
                "capabilities" -> result.success(capabilities())
                "playHdr" -> {
                    // The answer comes when the HDR player closes.
                    HdrPlayerActivity.onProgress = { pos, len, end ->
                        runOnUiThread { channel?.invokeMethod("hdrProgress", mapOf("pos" to pos, "len" to len, "ended" to end)) }
                    }
                    HdrPlayerActivity.onDone = { pos, len, end ->
                        HdrPlayerActivity.onDone = null
                        HdrPlayerActivity.onProgress = null
                        runOnUiThread { result.success(mapOf("pos" to pos, "len" to len, "ended" to end)) }
                    }
                    val i = Intent(this, HdrPlayerActivity::class.java)
                        .putExtra("url", call.argument<String>("url"))
                        .putExtra("title", call.argument<String>("title"))
                        .putExtra("startMs", (call.argument<Number>("startMs") ?: 0).toLong())
                        .putExtra("subLang", call.argument<String>("subLang"))
                        .putExtra("subUrls", (call.argument<List<String>>("subUrls") ?: emptyList()).toTypedArray())
                        .putExtra("subLangs", (call.argument<List<String>>("subLangs") ?: emptyList()).toTypedArray())
                        .putExtra("subDefault", (call.argument<Number>("subDefault") ?: -1).toInt())
                        .putExtra("subFormats", (call.argument<List<String>>("subFormats") ?: emptyList()).toTypedArray())
                        .putExtra("night", call.argument<Boolean>("night") == true)
                        .putExtra("copyUrl", call.argument<String>("copyUrl"))
                        .putExtra("lengthMs", (call.argument<Number>("lengthMs") ?: 0).toLong())
                    startActivity(i)
                }
                "cacheDir" -> result.success(cacheDir.absolutePath)
                "updating" -> result.success(UpdateWorker.state(this))
                "installWhenAway" -> { UpdateWorker.ready(this, call.argument<String>("path")); result.success(null) }
                "install" -> result.success(install(call.argument<String>("path")!!))
                else -> result.notImplemented()
            }
        }
    }

    /**
     * Offline downloads go through Android's own download manager: it keeps
     * going with the app closed, resumes after a dropped connection and
     * shows its progress in the notifications. Files land in the app's own
     * folder (no storage permission; removed with the app).
     */
    private fun startDownload(url: String, title: String, name: String): Long {
        val dm = getSystemService(Context.DOWNLOAD_SERVICE) as android.app.DownloadManager
        val req = android.app.DownloadManager.Request(Uri.parse(url))
            .setTitle(title)
            .setDescription("Lunarwave")
            .setNotificationVisibility(android.app.DownloadManager.Request.VISIBILITY_VISIBLE)
            .setDestinationInExternalFilesDir(this, android.os.Environment.DIRECTORY_MOVIES, name)
            .setAllowedOverMetered(true)
            .setAllowedOverRoaming(false)
        return dm.enqueue(req)
    }

    private fun downloadStates(ids: List<Number>): List<Map<String, Any?>> {
        if (ids.isEmpty()) return emptyList()
        val dm = getSystemService(Context.DOWNLOAD_SERVICE) as android.app.DownloadManager
        val q = android.app.DownloadManager.Query().setFilterById(*ids.map { it.toLong() }.toLongArray())
        val out = mutableListOf<Map<String, Any?>>()
        dm.query(q)?.use { c ->
            while (c.moveToNext()) {
                val status = when (c.getInt(c.getColumnIndexOrThrow(android.app.DownloadManager.COLUMN_STATUS))) {
                    android.app.DownloadManager.STATUS_SUCCESSFUL -> "done"
                    android.app.DownloadManager.STATUS_FAILED -> "failed"
                    android.app.DownloadManager.STATUS_PAUSED -> "paused"
                    android.app.DownloadManager.STATUS_PENDING -> "waiting"
                    else -> "running"
                }
                val uri = c.getString(c.getColumnIndexOrThrow(android.app.DownloadManager.COLUMN_LOCAL_URI))
                out.add(mapOf(
                    "id" to c.getLong(c.getColumnIndexOrThrow(android.app.DownloadManager.COLUMN_ID)),
                    "status" to status,
                    "bytes" to c.getLong(c.getColumnIndexOrThrow(android.app.DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR)),
                    "total" to c.getLong(c.getColumnIndexOrThrow(android.app.DownloadManager.COLUMN_TOTAL_SIZE_BYTES)),
                    "path" to uri?.let { Uri.parse(it).path },
                ))
            }
        }
        return out
    }

    override fun onStart() {
        super.onStart()
        UpdateWorker.opened(this)
    }

    override fun onStop() {
        super.onStop()
        UpdateWorker.left(this)
    }

    private fun pipSupported(): Boolean =
        Build.VERSION.SDK_INT >= 26 && packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)

    private fun pipParams(): PictureInPictureParams? {
        if (Build.VERSION.SDK_INT < 26) return null
        val b = PictureInPictureParams.Builder().setAspectRatio(Rational(16, 9))
        if (Build.VERSION.SDK_INT >= 31) {
            b.setAutoEnterEnabled(pipReady)
            b.setSeamlessResizeEnabled(true)
        }
        return b.build()
    }

    private fun setPipReady(ready: Boolean) {
        pipReady = ready
        if (pipSupported()) {
            try { setPictureInPictureParams(pipParams()!!) } catch (_: Exception) { }
        }
    }

    private fun enterPip(): Boolean {
        if (!pipSupported()) return false
        return try { enterPictureInPictureMode(pipParams()!!) } catch (_: Exception) { false }
    }

    // Before Android 12 the window doesn't shrink on its own: do it when
    // the person presses Home while a film plays.
    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (pipReady && Build.VERSION.SDK_INT in 26..30) enterPip()
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        channel?.invokeMethod("pip", isInPictureInPictureMode)
        // Swiping the small window away stops the activity: stop the film too.
        if (!isInPictureInPictureMode && lifecycle.currentState == androidx.lifecycle.Lifecycle.State.CREATED) {
            channel?.invokeMethod("pipClosed", null)
        }
    }

    /**
     * Hands a downloaded APK to Android's installer. The first time, Android
     * wants Lunarwave to be allowed to install apps: then its settings page
     * opens instead and this answers "permission".
     */
    private fun install(path: String): String {
        if (Build.VERSION.SDK_INT >= 26 && !packageManager.canRequestPackageInstalls()) {
            val i = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            try { startActivity(i) } catch (_: Exception) { }
            return "permission"
        }
        val uri = FileProvider.getUriForFile(this, "$packageName.updates", File(path))
        val i = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, "application/vnd.android.package-archive")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        startActivity(i)
        return "started"
    }

    /** What this phone or TV can do: AV1 in hardware, how many speakers, TV or not. */
    private fun capabilities(): Map<String, Any> {
        val codecs = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
        // Chromecast with Google TV 4K ("sabrina", 2020): its Amlogic chip
        // lists an AV1 decoder, but 4K AV1 stutters and drops sound there.
        val av1 = Build.DEVICE != "sabrina" && codecs.any { info ->
            !info.isEncoder &&
                info.supportedTypes.any { it.equals("video/av01", ignoreCase = true) } &&
                (if (Build.VERSION.SDK_INT >= 29) info.isHardwareAccelerated
                 else !info.name.startsWith("OMX.google.") && !info.name.startsWith("c2.android."))
        }
        val audio = getSystemService(Context.AUDIO_SERVICE) as AudioManager
        var channels = 2
        for (d in audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS)) {
            val out = d.type == AudioDeviceInfo.TYPE_HDMI || d.type == AudioDeviceInfo.TYPE_HDMI_ARC ||
                (Build.VERSION.SDK_INT >= 28 && d.type == AudioDeviceInfo.TYPE_HDMI_EARC)
            if (out) channels = maxOf(channels, d.channelCounts.maxOrNull() ?: 2)
        }
        // Dolby Digital Plus: played here, or handed on to the TV or receiver.
        val dolby = try {
            codecs.any { info -> !info.isEncoder && info.supportedTypes.any { it.equals("audio/eac3", ignoreCase = true) } } ||
                androidx.media3.exoplayer.audio.AudioCapabilities
                    .getCapabilities(this, androidx.media3.common.AudioAttributes.DEFAULT, null)
                    .supportsEncoding(androidx.media3.common.C.ENCODING_E_AC3)
        } catch (_: Throwable) { true }
        val ui = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
        val pm = packageManager
        val tv = ui.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION ||
            pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK) ||
            pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION) ||
            !pm.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN)
        // The screen (TV over HDMI) takes HDR10: HDR films go to the
        // HDR player so the TV switches mode.
        val hdr = try {
            @Suppress("DEPRECATION")
            val types = windowManager.defaultDisplay.hdrCapabilities?.supportedHdrTypes ?: IntArray(0)
            types.contains(android.view.Display.HdrCapabilities.HDR_TYPE_HDR10)
        } catch (_: Throwable) { false }
        return mapOf("av1" to av1, "channels" to channels, "tv" to tv, "hdr" to hdr, "dolby" to dolby, "exo" to exoTv, "model" to "${Build.MANUFACTURER} ${Build.MODEL}", "name" to ownName())
    }

    /// What its owner called it under Settings ("Dennis's Pixel"), or nothing.
    private fun ownName(): String = try {
        if (Build.VERSION.SDK_INT >= 25) android.provider.Settings.Global.getString(contentResolver, android.provider.Settings.Global.DEVICE_NAME) ?: "" else ""
    } catch (_: Throwable) { "" }
}
