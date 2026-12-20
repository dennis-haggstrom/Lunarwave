package app.palantiri.palantiri

import android.app.UiModeManager
import android.content.Context
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.media.MediaCodecList
import android.os.Build
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "palantiri/device").setMethodCallHandler { call, result ->
            when (call.method) {
                "capabilities" -> result.success(capabilities())
                else -> result.notImplemented()
            }
        }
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
