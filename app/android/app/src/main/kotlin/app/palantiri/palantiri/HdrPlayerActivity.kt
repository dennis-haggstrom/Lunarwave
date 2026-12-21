package app.palantiri.palantiri

import android.app.Activity
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.Player
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView

/**
 * Plays an HDR film with Android's own video path (ExoPlayer on a
 * SurfaceView), so the TV switches into HDR10 / HLG mode. Flutter draws
 * into an SDR texture, which can't carry HDR to the screen, so the app's
 * own player hands HDR files over to this one on Google TV.
 *
 * The position goes back to the app every 10 seconds and when it closes.
 */
class HdrPlayerActivity : Activity() {
    companion object {
        /** Told (position ms, length ms, ended) while it plays and at the end. */
        var onProgress: ((Long, Long, Boolean) -> Unit)? = null
        var onDone: ((Long, Long, Boolean) -> Unit)? = null
    }

    private var player: ExoPlayer? = null
    private val handler = Handler(Looper.getMainLooper())
    private var ended = false
    private var told = false

    private val tick = object : Runnable {
        override fun run() {
            player?.let { onProgress?.invoke(it.currentPosition, it.duration.coerceAtLeast(0), false) }
            handler.postDelayed(this, 10_000)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val url = intent.getStringExtra("url") ?: return finish()
        val title = intent.getStringExtra("title") ?: ""
        val start = intent.getLongExtra("startMs", 0)
        val subLang = intent.getStringExtra("subLang")
        val subUrls = intent.getStringArrayExtra("subUrls") ?: emptyArray()
        val subLangs = intent.getStringArrayExtra("subLangs") ?: emptyArray()
        val subFormats = intent.getStringArrayExtra("subFormats") ?: emptyArray()

        val view = PlayerView(this)
        view.keepScreenOn = true
        view.setShowSubtitleButton(true)
        view.setShowNextButton(false)
        view.setShowPreviousButton(false)
        setContentView(view)

        val renderers = DefaultRenderersFactory(this)
            .setExtensionRendererMode(DefaultRenderersFactory.EXTENSION_RENDERER_MODE_OFF)
            .setEnableDecoderFallback(true)
        val p = ExoPlayer.Builder(this, renderers)
            .setSeekBackIncrementMs(10_000)
            .setSeekForwardIncrementMs(30_000)
            .build()
        player = p
        view.player = p
        view.requestFocus()

        val subs = subUrls.indices.mapNotNull { i ->
            val mime = when (subFormats.getOrNull(i)) {
                "srt" -> MimeTypes.APPLICATION_SUBRIP
                "vtt" -> MimeTypes.TEXT_VTT
                "ass", "ssa" -> MimeTypes.TEXT_SSA
                else -> null
            } ?: return@mapNotNull null
            MediaItem.SubtitleConfiguration.Builder(Uri.parse(subUrls[i]))
                .setMimeType(mime)
                .setLanguage(subLangs.getOrNull(i))
                .build()
        }
        val item = MediaItem.Builder()
            .setUri(url)
            .setMediaMetadata(androidx.media3.common.MediaMetadata.Builder().setTitle(title).build())
            .setSubtitleConfigurations(subs)
            .build()
        val params = p.trackSelectionParameters.buildUpon()
        if (!subLang.isNullOrEmpty()) {
            params.setPreferredTextLanguage(subLang)
        } else {
            // Subtitles off (the subtitle button can still turn them on).
            params.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
        }
        p.trackSelectionParameters = params.build()
        p.setMediaItem(item, start)
        p.addListener(object : Player.Listener {
            override fun onPlaybackStateChanged(state: Int) {
                if (state == Player.STATE_ENDED) {
                    ended = true
                    finish()
                }
            }
        })
        p.playWhenReady = true
        p.prepare()
        handler.postDelayed(tick, 10_000)
    }

    private fun tell() {
        if (told) return
        told = true
        val p = player ?: return
        onDone?.invoke(p.currentPosition, p.duration.coerceAtLeast(0), ended)
    }

    override fun onPause() {
        super.onPause()
        if (isFinishing) tell()
        player?.pause()
    }

    override fun onDestroy() {
        handler.removeCallbacks(tick)
        tell()
        player?.release()
        player = null
        super.onDestroy()
    }
}
