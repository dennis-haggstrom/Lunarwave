package app.palantiri.palantiri

import android.app.Activity
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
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

    /**
     * Sound-only conversion (the film's sound is DTS or TrueHD, which this
     * player can't play): the server streams from a point on, so a seek
     * asks for the stream again from the new point.
     */
    private var copyBase: String? = null
    private var offsetMs = 0L
    private var lengthMs = 0L
    private var pendingSeek = 0L
    private val doSeek = Runnable { restartAt(position() + pendingSeek); pendingSeek = 0 }

    private fun position(): Long = offsetMs + (player?.currentPosition ?: 0)
    private fun length(): Long = if (copyBase != null) lengthMs else (player?.duration ?: 0).coerceAtLeast(0)

    private fun copyItem(atMs: Long, base: MediaItem.Builder): MediaItem =
        base.setUri("$copyBase&start=${"%.2f".format(java.util.Locale.ROOT, atMs / 1000.0)}").build()

    private var itemBuilder: MediaItem.Builder? = null

    private fun restartAt(ms: Long) {
        val p = player ?: return
        val b = itemBuilder ?: return
        val at = ms.coerceIn(0, (lengthMs - 5_000).coerceAtLeast(0))
        offsetMs = at
        p.setMediaItem(copyItem(at, b), 0)
        p.prepare()
        p.playWhenReady = true
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (copyBase != null && event.action == KeyEvent.ACTION_DOWN) {
            val step = when (event.keyCode) {
                KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_MEDIA_REWIND -> -10_000L
                KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> 30_000L
                else -> 0L
            }
            if (step != 0L) {
                // Presses are added up and the stream restarts once they stop.
                pendingSeek += step
                handler.removeCallbacks(doSeek)
                handler.postDelayed(doSeek, 700)
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    private val tick = object : Runnable {
        override fun run() {
            player?.let { onProgress?.invoke(position(), length(), false) }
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
        val subDefault = intent.getIntExtra("subDefault", -1)
        val subFormats = intent.getStringArrayExtra("subFormats") ?: emptyArray()
        copyBase = intent.getStringExtra("copyUrl")
        lengthMs = intent.getLongExtra("lengthMs", 0)

        val view = PlayerView(this)
        view.keepScreenOn = true
        plainSubtitles(view)
        view.setShowSubtitleButton(true)
        view.setShowNextButton(false)
        view.setShowPreviousButton(false)
        setContentView(view)

        val night = NightProcessor()
        night.on = intent.getBooleanExtra("night", false)
        val renderers = NightRenderers(this, night)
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
                // The whole film in the wanted language goes before the film's
                // own track, which may be pictures.
                .setSelectionFlags(if (i == subDefault) C.SELECTION_FLAG_DEFAULT else 0)
                .build()
        }
        val builder = MediaItem.Builder()
            .setMediaMetadata(androidx.media3.common.MediaMetadata.Builder().setTitle(title).build())
            .setSubtitleConfigurations(subs)
        itemBuilder = builder
        val params = p.trackSelectionParameters.buildUpon()
        if (!subLang.isNullOrEmpty()) {
            params.setPreferredTextLanguage(subLang)
        } else {
            // Subtitles off (the subtitle button can still turn them on).
            params.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
        }
        p.trackSelectionParameters = params.build()
        if (copyBase != null) {
            offsetMs = start
            p.setMediaItem(copyItem(start, builder), 0)
        } else {
            p.setMediaItem(builder.setUri(url).build(), start)
        }
        p.addListener(object : Player.Listener {
            // Nothing here can start it again: back to the page, with the
            // place kept, instead of a black screen.
            override fun onPlayerError(error: androidx.media3.common.PlaybackException) {
                android.widget.Toast.makeText(this@HdrPlayerActivity, ArrivedWorker.say(this@HdrPlayerActivity, "This film stopped playing. Try again.", "Filmen slutade spela. Försök igen."), android.widget.Toast.LENGTH_LONG).show()
                finish()
            }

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
        onDone?.invoke(position(), length(), ended)
    }

    override fun onPause() {
        super.onPause()
        if (isFinishing) tell()
        player?.pause()
    }

    override fun onStart() {
        super.onStart()
        UpdateWorker.opened(this)
    }

    override fun onStop() {
        super.onStop()
        UpdateWorker.left(this)
    }

    override fun onDestroy() {
        handler.removeCallbacks(tick)
        handler.removeCallbacks(doSeek)
        tell()
        player?.release()
        player = null
        super.onDestroy()
    }
}
