package app.palantiri.palantiri

import android.app.UiModeManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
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
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var channel: MethodChannel? = null
    /** True while a film plays on a phone: leaving the app shrinks it into a small window. */
    private var pipReady = false

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val ch = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "palantiri/device")
        channel = ch
        ch.setMethodCallHandler { call, result ->
            when (call.method) {
                "pipReady" -> { setPipReady(call.argument<Boolean>("ready") == true); result.success(null) }
                "pipNow" -> result.success(enterPip())
                "watchRequests" -> {
                    ArrivedWorker.start(this, call.argument<String>("server")!!, call.argument<String>("token")!!)
                    result.success(null)
                }
                "stopRequests" -> { ArrivedWorker.stop(this); result.success(null) }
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
                "capabilities" -> result.success(capabilities())
                "cacheDir" -> result.success(cacheDir.absolutePath)
                "install" -> result.success(install(call.argument<String>("path")!!))
                else -> result.notImplemented()
            }
        }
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
     * wants Palantíri to be allowed to install apps: then its settings page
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
        val av1 = codecs.any { info ->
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
        val ui = getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
        val pm = packageManager
        val tv = ui.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION ||
            pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK) ||
            pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION) ||
            !pm.hasSystemFeature(PackageManager.FEATURE_TOUCHSCREEN)
        return mapOf("av1" to av1, "channels" to channels, "tv" to tv, "model" to "${Build.MANUFACTURER} ${Build.MODEL}")
    }
}
