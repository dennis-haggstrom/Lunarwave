package app.palantiri.palantiri

import android.content.Context
import android.media.AudioManager
import android.media.audiofx.DynamicsProcessing
import android.os.Build
import android.util.Log
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import java.nio.ByteBuffer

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
}

/**
 * Night mode for mpv on phones. The libmpv there has no compressor of its
 * own, so Android's does it, on an audio session that mpv plays into.
 */
class NightEffect(private val context: Context) {
    private var session = 0
    private var effect: DynamicsProcessing? = null

    /** Turns it on or off; the audio session, or null when it can't. */
    fun set(on: Boolean): Int? {
        if (Build.VERSION.SDK_INT < 28) return null
        if (!on) {
            effect?.release()
            effect = null
            return session
        }
        return try {
            if (session == 0) session = (context.getSystemService(Context.AUDIO_SERVICE) as AudioManager).generateAudioSessionId()
            if (session <= 0) { session = 0; return null }
            if (effect == null) effect = build(session)
            session
        } catch (e: Exception) {
            Log.w("Palantiri", "night mode", e)
            effect?.release()
            effect = null
            null
        }
    }

    private fun build(session: Int): DynamicsProcessing {
        val eq = DynamicsProcessing.Eq(true, true, 4)
        // Rumble down, the range that makes words clear up.
        listOf(140f to -6f, 1_400f to 0f, 5_000f to 3.5f, 20_000f to 0f).forEachIndexed { i, (upTo, db) ->
            eq.setBand(i, DynamicsProcessing.EqBand(true, upTo, db))
        }
        val mbc = DynamicsProcessing.Mbc(true, true, 1)
        // attack, release (ms), ratio, threshold, knee, gate, expander, gain before, gain after
        mbc.setBand(0, DynamicsProcessing.MbcBand(true, 20_000f, 8f, 280f, 4f, -33f, 6f, -90f, 1f, 0f, 7.6f))
        val limiter = DynamicsProcessing.Limiter(true, true, 0, 1f, 120f, 10f, -10f, 0f)
        val config = DynamicsProcessing.Config.Builder(DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION, 2, true, 4, true, 1, false, 0, true)
            .setPreEqAllChannelsTo(eq)
            .setMbcAllChannelsTo(mbc)
            .setLimiterAllChannelsTo(limiter)
            .build()
        return DynamicsProcessing(0, session, config).apply { enabled = true }
    }
}
