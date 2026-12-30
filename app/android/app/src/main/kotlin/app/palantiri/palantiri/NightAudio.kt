package app.palantiri.palantiri

import android.content.Context
import android.os.Handler
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.Renderer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.video.MediaCodecVideoRenderer
import androidx.media3.exoplayer.video.VideoRendererEventListener
import java.nio.ByteBuffer
import java.util.ArrayList

/** Night mode inside Android's own player (Google TV). */
class NightProcessor : BaseAudioProcessor() {
    /** Set from the app's thread, read by the player's. */
    @Volatile var on = false
    private var sound: NightSound? = null

    override fun onConfigure(inputAudioFormat: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat {
        if (inputAudioFormat.encoding != C.ENCODING_PCM_16BIT) return AudioProcessor.AudioFormat.NOT_SET
        return inputAudioFormat
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val out = replaceOutputBuffer(inputBuffer.remaining())
        sound?.process(inputBuffer, out, on)
        out.flip()
    }

    override fun onFlush() {
        val f = inputAudioFormat
        sound = if (f == AudioProcessor.AudioFormat.NOT_SET) null else NightSound(f.channelCount, f.sampleRate)
    }

    override fun onReset() { sound = null }
}

/** ExoPlayer's usual parts, with [night] in the sound's way out. */
class NightRenderers(context: Context, private val night: NightProcessor) : DefaultRenderersFactory(context) {
    override fun buildAudioSink(context: Context, enableFloatOutput: Boolean, enableAudioTrackPlaybackParams: Boolean): AudioSink =
        DefaultAudioSink.Builder(context)
            .setEnableFloatOutput(enableFloatOutput)
            .setEnableAudioTrackPlaybackParams(enableAudioTrackPlaybackParams)
            .setAudioProcessors(arrayOf(night))
            .build()

    override fun buildVideoRenderers(
        context: Context,
        extensionRendererMode: Int,
        mediaCodecSelector: MediaCodecSelector,
        enableDecoderFallback: Boolean,
        eventHandler: Handler,
        eventListener: VideoRendererEventListener,
        allowedVideoJoiningTimeMs: Long,
        out: ArrayList<Renderer>,
    ) {
        out.add(ScreenRenderer(
            MediaCodecVideoRenderer.Builder(context)
                .setCodecAdapterFactory(codecAdapterFactory)
                .setMediaCodecSelector(mediaCodecSelector)
                .setAllowedJoiningTimeMs(allowedVideoJoiningTimeMs)
                .setEnableDecoderFallback(enableDecoderFallback)
                .setEventHandler(eventHandler)
                .setEventListener(eventListener)
                .setMaxDroppedFramesToNotify(MAX_DROPPED_VIDEO_FRAME_COUNT_TO_NOTIFY)
        ))
    }
}

/**
 * The decoder starts only when there is a picture on the screen to draw in,
 * and starts anew when that changes. Otherwise a film loaded ahead on its page
 * would start it on a pretend screen and be moved to the real one at Play, and
 * the TV may then not notice that the film is in Dolby Vision. It also keeps
 * the decoder's memory free until the film plays.
 */
private class ScreenRenderer(builder: MediaCodecVideoRenderer.Builder) : MediaCodecVideoRenderer(builder) {
    override fun codecNeedsSetOutputSurfaceWorkaround(name: String): Boolean = true
    override fun shouldUseDetachedSurface(codecInfo: androidx.media3.exoplayer.mediacodec.MediaCodecInfo): Boolean = false
}
