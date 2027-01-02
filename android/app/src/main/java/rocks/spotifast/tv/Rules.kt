package rocks.spotifast.tv

import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import rocks.spotifast.tv.core.AudioOut
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.CoreError
import rocks.spotifast.tv.core.Item
import rocks.spotifast.tv.core.Player

/** Whether a song skipped this often is one the listener does not want. */
fun disliked(plays: Int, skips: Int) = skips >= 3 && skips > plays * 2

/** Why [song] must not play, or null when it may. */
fun refusal(
    song: Item,
    trash: Set<String>,
    skipExplicit: Boolean,
    skipDisliked: Boolean,
    habit: Pair<Int, Int>,
): String? = when {
    song.uri in trash || song.artists.any { it.uri in trash } -> "in the trash bin"
    skipExplicit && song.explicit -> "explicit"
    skipDisliked && disliked(habit.first, habit.second) -> "often skipped"
    else -> null
}

/**
 * Playback helpers modelled on popular Spicetify extensions: trash bin, skip
 * explicit, skip stats, sleep timer and loop section. They watch the player
 * and steer it with its ordinary controls.
 */
object Rules {
    /** When the sleep timer ends, in elapsed time; 0 is off. */
    var sleepAt by mutableStateOf(0L)
        private set
    var sleepAfterSong by mutableStateOf(false)
        private set
    /** The looped section of the playing song, in milliseconds. */
    var loopFrom by mutableStateOf<Int?>(null)
        private set
    var loopTo by mutableStateOf<Int?>(null)
        private set

    private var sleeping: Job? = null
    private var looping: Job? = null
    private var checked = -1L
    /** Skips made here in a row, so a list of nothing but refused songs ends. */
    private var refused = 0
    private const val MOST_REFUSED = 30
    private const val FADE_STEPS = 40

    fun start() {
        Core.watchers += ::changed
    }

    private fun changed(before: Player, now: Player) {
        val song = now.track ?: return
        if (now.sequence == checked && before.track?.uri == song.uri) return
        val first = checked == -1L
        checked = now.sequence
        clearLoop()
        if (!first) before.track?.let { learn(it, before.position) }
        if (sleepAfterSong && !first) {
            stopForSleep()
            return
        }
        Core.scope.launch { judge(song) }
    }

    private suspend fun judge(song: Item) {
        val full = try {
            Core.details(song.uri) ?: song
        } catch (_: CoreError) {
            song
        }
        // Another song may have started while the details were read.
        if (Core.player.track?.uri != song.uri) return
        val why = refusal(full, Prefs.trash.keys, Prefs.skipExplicit, Prefs.skipDisliked, habit(song.uri))
        if (why == null) {
            refused = 0
            return
        }
        if (++refused > MOST_REFUSED) {
            refused = 0
            Core.setPlaying(false)
            Core.notice = "Nothing here passes your skip rules."
            return
        }
        Core.notice = "Skipped ${song.title}: $why"
        Core.next()
    }

    // ---- skip stats -----------------------------------------------------------

    fun habit(uri: String): Pair<Int, Int> {
        val parts = Prefs.habits[uri]?.split(',') ?: return 0 to 0
        return (parts[0].toIntOrNull() ?: 0) to (parts.getOrNull(1)?.toIntOrNull() ?: 0)
    }

    private fun learn(song: Item, position: Int) {
        if (song.durationMs <= 0 || refused > 0) return
        val (plays, skips) = habit(song.uri)
        val heard = position.toFloat() / song.durationMs
        val next = when {
            heard > 0.5f -> "${plays + 1},$skips"
            heard < 0.3f -> "$plays,${skips + 1}"
            else -> return
        }
        // The newest few hundred are enough, and keep the file small.
        val kept = (Prefs.habits - song.uri).entries.toList().takeLast(499)
        Prefs.habits = kept.associate { it.key to it.value } + (song.uri to next)
    }

    // ---- trash bin ------------------------------------------------------------

    fun trash(uri: String, name: String) {
        Prefs.trash += uri to name
        Core.notice = "$name won't play on this TV. Undo it in Settings."
        val playing = Core.player.track ?: return
        if (playing.uri == uri || playing.artists.any { it.uri == uri }) Core.next()
    }

    fun restore(uri: String) {
        Prefs.trash -= uri
    }

    // ---- sleep timer ----------------------------------------------------------

    fun sleepIn(minutes: Int) {
        cancelSleep()
        sleepAt = SystemClock.elapsedRealtime() + minutes * 60_000L
        sleeping = Core.scope.launch {
            delay(minutes * 60_000L - 10_000)
            try {
                for (step in FADE_STEPS downTo 1) {
                    AudioOut.setGain(step / FADE_STEPS.toFloat())
                    delay(10_000L / FADE_STEPS)
                }
                stopForSleep()
                delay(500)
            } finally {
                AudioOut.setGain(1f)
            }
        }
    }

    fun sleepAfterThisSong() {
        cancelSleep()
        sleepAfterSong = true
    }

    fun cancelSleep() {
        sleeping?.cancel()
        sleeping = null
        sleepAt = 0
        sleepAfterSong = false
    }

    private fun stopForSleep() {
        sleepAt = 0
        sleepAfterSong = false
        Core.setPlaying(false)
    }

    // ---- loop section ---------------------------------------------------------

    /** Marks the start, then the end, then clears the loop. */
    fun markLoop() {
        val position = Core.player.position
        val from = loopFrom
        when {
            from == null -> {
                loopFrom = position
                Core.notice = "Loop starts here. Press again to set the end."
            }
            loopTo == null && position > from + 1000 -> {
                loopTo = position
                Core.seek(from)
                looping = Core.scope.launch {
                    while (true) {
                        delay(100)
                        if (Core.player.playing && Core.player.position >= position) Core.seek(from)
                    }
                }
            }
            else -> clearLoop()
        }
    }

    fun clearLoop() {
        looping?.cancel()
        looping = null
        loopFrom = null
        loopTo = null
    }
}
