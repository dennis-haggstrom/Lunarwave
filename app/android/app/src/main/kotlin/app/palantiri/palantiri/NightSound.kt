package app.palantiri.palantiri

import java.nio.ByteBuffer
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Night mode for 16-bit sound: voices up, effects and rumble down, then a
 * compressor that evens out what is left and a limiter that catches sudden
 * bangs. The same steps as the server's night_filter (media.rs) and the
 * computer app's graph (night_sound.dart): change all three.
 *
 * The number of channels stays the same, so it can be turned on and off
 * while a film plays (it fades over in a twentieth of a second). Channels
 * come in Android's order: FL FR FC LFE BL BR (SL SR).
 */
class NightSound(private val channels: Int, sampleRate: Int) {
    private val rate = sampleRate.toDouble()
    private val gains: FloatArray? = when (channels) {
        6 -> floatArrayOf(0.6f, 0.6f, 1.25f, 0.3f, 0.5f, 0.5f)
        8 -> floatArrayOf(0.6f, 0.6f, 1.25f, 0.3f, 0.5f, 0.5f, 0.5f, 0.5f)
        else -> null
    }
    private val filters = Array(channels) { arrayOf(highpass(60.0), lowShelf(140.0, -6.0), peak(2800.0, 0.9, 3.5)) }
    private val frame = FloatArray(channels)

    // Compressor (levels in dB) and limiter (plain numbers).
    private var power = 0.0
    private var gainDb = 0.0
    private var limit = 1.0
    private val powerK = coef(0.010)
    private val attackK = coef(0.008)
    private val releaseK = coef(0.280)
    private val limitK = coef(0.120)

    /** 0 = the film's own sound, 1 = night mode. */
    private var wet = 0f
    private val fade = (1.0 / (0.05 * rate)).toFloat()
    private var fresh = true

    private fun coef(secs: Double) = 1 - exp(-1 / (secs * rate))

    /** Changes every whole frame of [input] into [out]. */
    fun process(input: ByteBuffer, out: ByteBuffer, on: Boolean) {
        val goal = if (on) 1f else 0f
        // A film that starts with night mode on doesn't fade into it.
        if (fresh) {
            wet = goal
            fresh = false
        }
        while (input.remaining() >= channels * 2) {
            if (wet == 0f && goal == 0f) {
                for (c in 0 until channels) out.putShort(input.short)
                continue
            }
            for (c in 0 until channels) frame[c] = input.short / 32768f
            wet = if (goal > wet) minOf(goal, wet + fade) else max(goal, wet - fade)
            val dry = 1 - wet
            // Mix.
            val l = frame[0]
            val r = if (channels > 1) frame[1] else 0f
            val g = gains
            var energy = 0.0
            for (c in 0 until channels) {
                val x = when {
                    g != null -> frame[c] * g[c]
                    // What both sides share (the voices) stays, the rest goes down.
                    channels == 2 -> if (c == 0) 0.8f * l + 0.2f * r else 0.8f * r + 0.2f * l
                    else -> frame[c]
                }
                var y = x.toDouble()
                for (f in filters[c]) y = f.run(y)
                wetFrame[c] = y
                energy = max(energy, y * y)
            }
            // Compress: one gain for all channels, so nothing moves sideways.
            power += (energy - power) * powerK
            val target = -reduction(10 * log10(power + 1e-12))
            gainDb += (target - gainDb) * (if (target < gainDb) attackK else releaseK)
            val gain = 10.0.pow(gainDb / 20) * MAKEUP
            // Limit: down at once, back up slowly.
            val top = sqrt(energy) * gain
            val need = if (top > CEILING) CEILING / top else 1.0
            limit = if (need < limit) need else limit + (1 - limit) * limitK
            val all = gain * minOf(limit, need)
            for (c in 0 until channels) {
                val v = frame[c] * dry + (wetFrame[c] * all).toFloat() * wet
                out.putShort((v * 32767f).coerceIn(-32768f, 32767f).toInt().toShort())
            }
        }
    }

    private val wetFrame = DoubleArray(channels)

    /** After a jump: nothing of the old place is left. */
    fun reset() {
        power = 0.0
        gainDb = 0.0
        limit = 1.0
        fresh = true
        for (c in filters) for (f in c) f.clear()
    }

    private fun reduction(db: Double): Double {
        val over = db - THRESHOLD
        val r = 1 - 1 / RATIO
        return when {
            over <= -KNEE / 2 -> 0.0
            abs(over) < KNEE / 2 -> r * (over + KNEE / 2).pow(2) / (2 * KNEE)
            else -> r * over
        }
    }

    private class Biquad(private val b0: Double, private val b1: Double, private val b2: Double, private val a1: Double, private val a2: Double) {
        private var z1 = 0.0
        private var z2 = 0.0
        fun run(x: Double): Double {
            val y = b0 * x + z1
            z1 = b1 * x - a1 * y + z2
            z2 = b2 * x - a2 * y
            return y
        }
        fun clear() { z1 = 0.0; z2 = 0.0 }
    }

    private fun highpass(f: Double): Biquad {
        val w = 2 * PI * f / rate
        val al = sin(w) / (2 * 0.707)
        val c = cos(w)
        val a0 = 1 + al
        return Biquad((1 + c) / 2 / a0, -(1 + c) / a0, (1 + c) / 2 / a0, -2 * c / a0, (1 - al) / a0)
    }

    private fun peak(f: Double, q: Double, db: Double): Biquad {
        val a = 10.0.pow(db / 40)
        val w = 2 * PI * f / rate
        val al = sin(w) / (2 * q)
        val c = cos(w)
        val a0 = 1 + al / a
        return Biquad((1 + al * a) / a0, -2 * c / a0, (1 - al * a) / a0, -2 * c / a0, (1 - al / a) / a0)
    }

    private fun lowShelf(f: Double, db: Double): Biquad {
        val a = 10.0.pow(db / 40)
        val w = 2 * PI * f / rate
        val c = cos(w)
        val s = 2 * sqrt(a) * sin(w) / (2 * 0.707)
        val a0 = (a + 1) + (a - 1) * c + s
        return Biquad(
            a * ((a + 1) - (a - 1) * c + s) / a0,
            2 * a * ((a - 1) - (a + 1) * c) / a0,
            a * ((a + 1) - (a - 1) * c - s) / a0,
            -2 * ((a - 1) + (a + 1) * c) / a0,
            ((a + 1) + (a - 1) * c - s) / a0,
        )
    }

    private companion object {
        const val THRESHOLD = -33.0
        const val RATIO = 4.0
        const val KNEE = 6.0
        const val MAKEUP = 2.4
        const val CEILING = 0.35
    }
}
