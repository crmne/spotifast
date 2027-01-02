package rocks.spotifast.tv.core

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.util.Log

/**
 * The speaker end of the core's audio path. Writing waits for room on the
 * player's own thread; the other calls come from any thread, and the lock is
 * never held across a write that waits.
 */
object AudioOut {
    private const val RATE = 44_100
    /** What the visualizer assumes lies between it and the speaker. */
    private const val BUFFER_MS = 200
    private var track: AudioTrack? = null
    private var playing = false
    private var gain = 1f

    private fun open(): AudioTrack {
        val format = AudioFormat.Builder()
            .setSampleRate(RATE)
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .build()
        val least = AudioTrack.getMinBufferSize(
            RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT,
        )
        return AudioTrack(
            AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build(),
            format,
            maxOf(least * 2, RATE * 4 * BUFFER_MS / 1000),
            AudioTrack.MODE_STREAM,
            android.media.AudioManager.AUDIO_SESSION_ID_GENERATE,
        ).also {
            it.setVolume(gain)
            if (playing) it.play()
        }
    }

    @Synchronized
    private fun current(): AudioTrack? {
        track?.let { return it }
        return try {
            open().takeIf { it.state == AudioTrack.STATE_INITIALIZED }?.also { track = it }
        } catch (error: RuntimeException) {
            Log.w("spotifast", "audio output did not open", error)
            null
        }
    }

    @Synchronized
    private fun drop(dead: AudioTrack) {
        if (track === dead) track = null
        dead.release()
    }

    /** False when the output cannot be opened again either. */
    fun write(samples: ShortArray): Boolean {
        var from = 0
        var failures = 0
        while (from < samples.size) {
            val output = current() ?: return false
            val written = try {
                output.write(samples, from, samples.size - from)
            } catch (_: IllegalStateException) {
                AudioTrack.ERROR_DEAD_OBJECT
            }
            if (written > 0) {
                from += written
                failures = 0
                continue
            }
            // Zero: paused or flushed under us, so what is left is stale.
            if (written == 0) return true
            // HDMI unplugged, a receiver switched formats: open a new one.
            drop(output)
            if (++failures > 3) return false
            Thread.sleep(50L * failures)
        }
        return true
    }

    @Synchronized
    fun play() {
        playing = true
        act { it.play() }
    }

    @Synchronized
    fun pause() {
        playing = false
        act { it.pause() }
    }

    @Synchronized
    fun flush() = act {
        it.pause()
        it.flush()
        if (playing) it.play()
    }

    /** Loudness for the sleep timer's fade and for speech over the music. */
    @Synchronized
    fun setGain(value: Float) {
        gain = value
        act { it.setVolume(value) }
    }

    private fun act(block: (AudioTrack) -> Unit) {
        try {
            track?.let(block)
        } catch (error: IllegalStateException) {
            Log.w("spotifast", "audio output refused", error)
        }
    }
}
