package app.palantiri.palantiri

import android.app.Activity
import android.app.ActivityManager
import android.content.Context
import android.graphics.Color
import android.media.MediaCodecList
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.VideoSize
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DecoderReuseEvaluation
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.SeekParameters
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.extractor.DefaultExtractorsFactory
import androidx.media3.extractor.ts.DefaultTsPayloadReaderFactory
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.CaptionStyleCompat
import androidx.media3.ui.PlayerView
import androidx.media3.ui.SubtitleView
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/** How the person wants subtitles to look (sub_look.dart tells it). */
object SubLook {
    /** 1 is the ordinary size. */
    var scale = 1f
    var color = Color.WHITE
    /** Behind the letters: see-through unless they chose a shade or a box. */
    var back = Color.TRANSPARENT
}

/**
 * Subtitles with a dark edge, as [SubLook] says. Android's own default is a
 * black box behind every line.
 */
fun styleSubtitles(v: PlayerView) {
    v.subtitleView?.setStyle(
        CaptionStyleCompat(SubLook.color, SubLook.back, Color.TRANSPARENT, CaptionStyleCompat.EDGE_TYPE_OUTLINE, Color.BLACK, null)
    )
    v.subtitleView?.setFractionalTextSize(SubtitleView.DEFAULT_TEXT_SIZE_FRACTION * SubLook.scale)
}

/**
 * Android's own player (ExoPlayer) for the Lunarwave player on Google TV.
 *
 * The picture is drawn on a SurfaceView that sits behind the app (the app's
 * surface is see-through where the player page draws nothing), so Flutter
 * keeps all of the player's controls (skip intro, next episode, watch
 * together, chapters…) while Android decodes: HDR10 reaches the TV, and
 * odd picture sizes are cropped right. Subtitles are drawn by ExoPlayer
 * (text and Blu-ray pictures).
 *
 * Flutter talks to it on "palantiri/exo"; it reports on "palantiri/exo/events".
 */
class ExoEngine(private val activity: Activity, messenger: BinaryMessenger) : EventChannel.StreamHandler {
    private val handler = Handler(Looper.getMainLooper())
    private var player: ExoPlayer? = null
    private var view: PlayerView? = null
    private var sink: EventChannel.EventSink? = null
    private var builder: MediaItem.Builder? = null
    private var subs = mutableListOf<MediaItem.SubtitleConfiguration>()
    private var url: String? = null
    private val night = NightProcessor()
    private var rate = 1f
    /** The player that is open was made for a TV channel. */
    private var live = false

    init {
        MethodChannel(messenger, "palantiri/exo").setMethodCallHandler { call, result ->
            try {
                when (call.method) {
                    "open" -> {
                        open(
                            call.argument<String>("url")!!,
                            (call.argument<Number>("startMs") ?: 0).toLong(),
                            call.argument<Boolean>("play") ?: true,
                            call.argument<Boolean>("live") ?: false,
                            side(call),
                        )
                        result.success(null)
                    }
                    "prepare" -> {
                        prepare(call.argument<String>("url")!!, (call.argument<Number>("startMs") ?: 0).toLong(), side(call))
                        result.success(null)
                    }
                    "play" -> { player?.play(); result.success(null) }
                    "pause" -> { player?.pause(); result.success(null) }
                    "seek" -> {
                        // With some slack it lands on a key picture, with nothing to decode first.
                        val slackUs = (call.argument<Number>("slackMs") ?: 0).toLong() * 1000
                        player?.setSeekParameters(SeekParameters(slackUs, slackUs))
                        player?.seekTo((call.argument<Number>("ms") ?: 0).toLong())
                        result.success(null)
                    }
                    "volume" -> { player?.volume = ((call.argument<Number>("v") ?: 100).toFloat() / 100f).coerceIn(0f, 1f); result.success(null) }
                    "rate" -> {
                        rate = (call.argument<Number>("v") ?: 1).toFloat().coerceIn(0.5f, 3f)
                        player?.setPlaybackSpeed(rate)
                        result.success(null)
                    }
                    "night" -> { night.on = call.argument<Boolean>("on") == true; result.success(null) }
                    "audio" -> { select(C.TRACK_TYPE_AUDIO, call.argument<String>("id")); result.success(null) }
                    "text" -> { select(C.TRACK_TYPE_TEXT, call.argument<String>("id")); result.success(null) }
                    "addSub" -> {
                        addSub(call.argument<String>("url")!!, call.argument<String>("lang"), call.argument<String>("format"))
                        result.success(null)
                    }
                    "stop" -> { stop(); result.success(null) }
                    else -> result.notImplemented()
                }
            } catch (e: Exception) {
                result.error("exo", e.message, null)
            }
        }
        EventChannel(messenger, "palantiri/exo/events").setStreamHandler(this)
    }

    override fun onListen(arguments: Any?, events: EventChannel.EventSink?) { sink = events }
    override fun onCancel(arguments: Any?) { sink = null }

    private fun send(m: Map<String, Any?>) { sink?.success(m) }

    private fun ensure(): ExoPlayer {
        player?.let { return it }
        val renderers = NightRenderers(activity, night)
            .setExtensionRendererMode(DefaultRenderersFactory.EXTENSION_RENDERER_MODE_OFF)
            .setEnableDecoderFallback(true)
        // Starts as soon as half a second is here (instead of a whole one or
        // two). With memory to spare, what was just played is kept too, so a
        // short jump back doesn't have to ask the server again.
        val roomy = Runtime.getRuntime().maxMemory() >= 384L * 1024 * 1024
        // Many big TVs have only 2 or 3 GB for everything. Filling it up doesn't
        // just close the app: the whole TV stands still. So less is kept there.
        // What was just played counts too, so it has to stay well below the
        // whole, or there is no room left for what comes next.
        val tight = ActivityManager.MemoryInfo().let {
            (activity.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(it)
            it.totalMem < 3_500L * 1024 * 1024
        }
        val load = DefaultLoadControl.Builder()
            // A channel arrives no faster than it plays, so it needs more in
            // hand before it starts, or it stops at every hiccup.
            // Paused it goes on arriving, up to ten minutes or as much as the
            // memory holds.
            .setBufferDurationsMs(if (live) 600_000 else 50_000, if (live) 600_000 else 50_000, if (live) 1_500 else 500, if (live) 4_000 else 1_500)
            .apply {
                if (roomy) {
                    setBackBuffer(if (tight) 3_000 else 10_000, true)
                    setTargetBufferBytes((if (tight) 80 else 128) * 1024 * 1024)
                } else if (live) {
                    setTargetBufferBytes(48 * 1024 * 1024)
                }
            }
            .build()
        val p = ExoPlayer.Builder(activity, renderers).setLoadControl(load)
            .apply { if (live) setMediaSourceFactory(channelSources()) }
            .build()
        // Off: by default the player tells the TV the film's frame rate each time
        // it starts and takes it back each time it stops, so every pause and every
        // jump could have the TV switch its picture over in the middle of a film.
        p.videoChangeFrameRateStrategy = C.VIDEO_CHANGE_FRAME_RATE_STRATEGY_OFF
        val v = PlayerView(activity)
        v.useController = false
        styleSubtitles(v)
        v.resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
        v.setShutterBackgroundColor(Color.BLACK)
        v.setBackgroundColor(Color.BLACK)
        v.keepScreenOn = true
        v.isFocusable = false
        v.player = p
        // Behind the app's own (see-through) surface.
        val root = activity.findViewById<ViewGroup>(android.R.id.content)
        root.addView(v, 0, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        p.addListener(object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) { send(mapOf("playing" to p.playWhenReady)) }
            override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) { send(mapOf("playing" to playWhenReady)) }
            override fun onPlaybackStateChanged(state: Int) {
                send(mapOf(
                    "buffering" to (state == Player.STATE_BUFFERING),
                    "ended" to (state == Player.STATE_ENDED),
                ))
                tick()
            }
            override fun onTracksChanged(tracks: Tracks) {
                send(tracksOf(tracks))
                val sound = tracks.groups.filter { it.type == C.TRACK_TYPE_AUDIO }
                if (live && sound.isNotEmpty() && sound.none { it.isSupported }) send(mapOf("noSound" to url))
            }
            override fun onVideoSizeChanged(size: VideoSize) { send(mapOf("w" to size.width, "h" to size.height)) }
            override fun onPlayerError(error: PlaybackException) {
                send(mapOf("error" to listOfNotNull(error.errorCodeName, error.cause?.message ?: error.message).joinToString(": ")))
            }
        })
        p.addAnalyticsListener(object : AnalyticsListener {
            override fun onVideoDecoderInitialized(eventTime: AnalyticsListener.EventTime, decoderName: String, initializedTimestampMs: Long, initializationDurationMs: Long) {
                decoder = decoderName
                tellPicture()
            }
            override fun onVideoInputFormatChanged(eventTime: AnalyticsListener.EventTime, format: Format, decoderReuseEvaluation: DecoderReuseEvaluation?) {
                picture = format
                tellPicture()
            }
        })
        p.setPlaybackSpeed(rate)
        player = p
        view = v
        handler.post(ticker)
        return p
    }

    /**
     * Broadcast channels are joined in the middle, and many never send the
     * kind of key picture (IDR) the player otherwise waits for. The server
     * may also need a while before the provider answers.
     */
    private fun channelSources(): DefaultMediaSourceFactory {
        val http = DefaultHttpDataSource.Factory().setConnectTimeoutMs(15_000).setReadTimeoutMs(30_000)
        val formats = DefaultExtractorsFactory()
            .setTsExtractorFlags(DefaultTsPayloadReaderFactory.FLAG_ALLOW_NON_IDR_KEYFRAMES)
        return DefaultMediaSourceFactory(DefaultDataSource.Factory(activity, http), formats)
    }

    /** What the film's picture is, and the decoder that shows it. */
    private var picture: Format? = null
    private var decoder: String? = null

    /** Tells the app which decoder plays the film, and whether that one knows Dolby Vision. */
    private fun tellPicture() {
        val f = picture ?: return
        val name = decoder ?: return
        val knows = try {
            MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos.any { i ->
                i.name == name && i.supportedTypes.any { it.equals(MimeTypes.VIDEO_DOLBY_VISION, ignoreCase = true) }
            }
        } catch (_: Throwable) { true }
        send(mapOf("decoder" to name, "vision" to (f.sampleMimeType == MimeTypes.VIDEO_DOLBY_VISION), "visionOn" to knows))
    }

    /** Pictures shown so far, how long there has been no new one, and what was done about it. */
    private var shown = -1
    private var stillMs = 0L
    private var movingMs = 0L
    private var rescues = 0

    /**
     * The sound goes on but the picture stands still, or neither moves though
     * it says it plays: a TV's decoder can get stuck after a pause or a jump.
     * First it is emptied (a jump to where it is), then started anew.
     */
    private fun watchPicture() {
        val p = player ?: return
        val counters = p.videoDecoderCounters
        val left = p.duration - p.currentPosition
        // (With the app out of sight there is no picture to wait for.)
        val seen = view?.let { it.isShown && it.windowVisibility == View.VISIBLE } == true
        if (live || !seen || !p.isPlaying || counters == null || p.videoFormat == null || p.duration == C.TIME_UNSET || left < 15_000) {
            shown = -1
            stillMs = 0
            return
        }
        counters.ensureUpdated()
        val now = counters.renderedOutputBufferCount
        if (now != shown) {
            // Moving again for a minute: the next time counts from the start.
            movingMs += TICK_MS
            if (movingMs >= 60_000) rescues = 0
            shown = now
            stillMs = 0
            return
        }
        stillMs += TICK_MS
        if (stillMs < 2_500 || rescues >= 4) return
        stillMs = 0
        movingMs = 0
        rescues++
        val at = p.currentPosition
        send(mapOf("still" to at, "try" to rescues))
        // To the key picture before: a few seconds again rather than some missed.
        p.setSeekParameters(SeekParameters.PREVIOUS_SYNC)
        if (rescues % 2 == 1) {
            p.seekTo(at)
        } else {
            p.stop()
            p.seekTo(at)
            p.prepare()
        }
    }

    private val ticker = object : Runnable {
        override fun run() {
            tick()
            watchPicture()
            handler.postDelayed(this, TICK_MS)
        }
    }

    private fun tick() {
        val p = player ?: return
        send(mapOf(
            "pos" to p.currentPosition.coerceAtLeast(0),
            "dur" to (if (p.duration == C.TIME_UNSET) 0L else p.duration.coerceAtLeast(0)),
            "buf" to p.bufferedPosition.coerceAtLeast(0),
        ))
    }

    /** Where the film loaded by prepare() starts; null when none is. */
    private var preparedMs: Long? = null

    /** Loads a film paused, with no picture, so open() can play it at once. */
    private fun prepare(u: String, startMs: Long, side: MediaItem.SubtitleConfiguration?) {
        if (url == u && preparedMs == startMs) return
        open(u, startMs, false, side = side)
        view?.visibility = View.GONE
        preparedMs = startMs
    }

    private fun open(u: String, startMs: Long, play: Boolean, channel: Boolean = false, side: MediaItem.SubtitleConfiguration? = null) {
        // Films and channels need a player set up differently.
        if (player != null && live != channel) stop()
        live = channel
        val p = ensure()
        view?.visibility = View.VISIBLE
        val had = u == url && (side == null || subs.any { it.uri == side.uri })
        val ready = had && preparedMs == startMs && p.playerError == null && p.playbackState != Player.STATE_IDLE
        preparedMs = null
        if (ready) {
            p.playWhenReady = play
            return
        }
        if (u != url) {
            subs = mutableListOf()
            wantSide = null
            picture = null
            decoder = null
        }
        url = u
        if (side != null && !had) {
            subs.add(side)
            wantSide = side.uri.toString()
        }
        val b = MediaItem.Builder().setUri(Uri.parse(u)).setSubtitleConfigurations(subs)
        builder = b
        p.setMediaItem(b.build(), startMs)
        p.playWhenReady = play
        p.prepare()
    }

    /** A subtitle file from the server, added to what plays now and shown. */
    private fun addSub(u: String, lang: String?, format: String?) {
        val p = player ?: return
        val b = builder ?: return
        if (subs.none { it.uri.toString() == u }) {
            subs.add(sideFile(u, lang, format))
            val at = p.currentPosition
            val playing = p.playWhenReady
            p.setMediaItem(b.setSubtitleConfigurations(subs).build(), at)
            p.prepare()
            p.playWhenReady = playing
        } else {
            // The film has it already: picked at once, or it would wait for
            // the next change of tracks and undo what was chosen then.
            sideTrack(p.currentTracks, u)?.let {
                wantSide = null
                select(C.TRACK_TYPE_TEXT, it)
                return
            }
        }
        wantSide = u
    }

    /** Where the subtitle file [u] is among the tracks, as [select] wants it. */
    private fun sideTrack(t: Tracks, u: String): String? {
        t.groups.forEachIndexed { g, group ->
            for (i in 0 until group.length) if (group.getTrackFormat(i).id?.contains(u) == true) return "$g:$i"
        }
        return null
    }

    private fun sideFile(u: String, lang: String?, format: String?): MediaItem.SubtitleConfiguration {
        val mime = when (format?.lowercase()) {
            "vtt", "webvtt" -> MimeTypes.TEXT_VTT
            "ass", "ssa" -> MimeTypes.TEXT_SSA
            else -> MimeTypes.APPLICATION_SUBRIP
        }
        return MediaItem.SubtitleConfiguration.Builder(Uri.parse(u))
            .setMimeType(mime)
            .setLanguage(lang)
            .setId("side:$u")
            .setSelectionFlags(C.SELECTION_FLAG_DEFAULT)
            .build()
    }

    /** The subtitle file the app wants the film opened with, if any. */
    private fun side(call: MethodCall): MediaItem.SubtitleConfiguration? =
        call.argument<String>("sub")?.let { sideFile(it, call.argument<String>("subLang"), call.argument<String>("subFormat")) }

    /** Side file to pick once its track shows up (after the re-prepare). */
    private var wantSide: String? = null

    private fun tracksOf(t: Tracks): Map<String, Any?> {
        val audio = mutableListOf<Map<String, Any?>>()
        val text = mutableListOf<Map<String, Any?>>()
        var selAudio: String? = null
        var selText: String? = null
        t.groups.forEachIndexed { g, group ->
            for (i in 0 until group.length) {
                val f: Format = group.getTrackFormat(i)
                val id = "$g:$i"
                val m = mapOf(
                    "id" to id,
                    "lang" to f.language,
                    "title" to f.label,
                    "codec" to (f.codecs ?: f.sampleMimeType),
                    "channels" to (if (f.channelCount > 0) f.channelCount else null),
                    "side" to (f.id?.startsWith("side:") == true || f.id?.contains(":side:") == true),
                    "picture" to (f.sampleMimeType == MimeTypes.APPLICATION_PGS || f.sampleMimeType == MimeTypes.APPLICATION_VOBSUB || f.sampleMimeType == MimeTypes.APPLICATION_DVBSUBS),
                    "forced" to ((f.selectionFlags and C.SELECTION_FLAG_FORCED) != 0),
                )
                when (group.type) {
                    C.TRACK_TYPE_AUDIO -> { audio.add(m); if (group.isTrackSelected(i)) selAudio = id }
                    C.TRACK_TYPE_TEXT -> {
                        text.add(m)
                        if (group.isTrackSelected(i)) selText = id
                        val side = wantSide
                        if (side != null && f.id?.contains(side) == true) {
                            wantSide = null
                            handler.post { select(C.TRACK_TYPE_TEXT, id) }
                        }
                    }
                }
            }
        }
        return mapOf("audio" to audio, "text" to text, "selAudio" to selAudio, "selText" to selText)
    }

    /** "g:i" picks that track; null or "no" turns subtitles off. */
    private fun select(type: Int, id: String?) {
        val p = player ?: return
        val params = p.trackSelectionParameters.buildUpon()
        if (id == null || id == "no") {
            if (type == C.TRACK_TYPE_TEXT) params.setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
            p.trackSelectionParameters = params.build()
            return
        }
        val (g, i) = id.split(":").map { it.toInt() }
        val group = p.currentTracks.groups.getOrNull(g) ?: return
        params.setTrackTypeDisabled(type, false)
        params.setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, i))
        p.trackSelectionParameters = params.build()
    }

    /** The look was changed while a film may be open. */
    fun restyle() { view?.let { styleSubtitles(it) } }

    fun stop() {
        handler.removeCallbacks(ticker)
        player?.release()
        player = null
        view?.let { (it.parent as? ViewGroup)?.removeView(it) }
        view = null
        url = null
        preparedMs = null
        picture = null
        decoder = null
        shown = -1
        stillMs = 0
        rescues = 0
        subs = mutableListOf()
    }

    private companion object {
        const val TICK_MS = 250L
    }
}
