package app.palantiri.palantiri

import android.content.Context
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
