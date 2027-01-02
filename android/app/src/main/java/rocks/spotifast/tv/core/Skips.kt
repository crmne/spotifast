package rocks.spotifast.tv.core

/**
 * Spotify hands out a key for every song and refuses them for many seconds
 * after a burst of requests. So the first skip goes out at once, and those
 * that follow quickly are gathered and sent together when the presses stop:
 * only the song landed on is asked for.
 */
class Skips(private val now: () -> Long) {
    private var sentAt = Long.MIN_VALUE / 2
    private var pressedAt = Long.MIN_VALUE / 2
    /** Presses not sent yet. */
    var waiting = 0
        private set

    /** Notes a press. True when it should go out at once. */
    fun press(): Boolean {
        pressedAt = now()
        if (waiting == 0 && pressedAt - sentAt >= CALM_MS) {
            sentAt = pressedAt
            return true
        }
        waiting++
        return false
    }

    /** How long until the gathered presses may go out, or 0 when they may now. */
    fun settlesIn(): Long = (pressedAt + SETTLE_MS - now()).coerceAtLeast(0)

    fun take(): Int = waiting.also {
        waiting = 0
        sentAt = now()
    }

    companion object {
        /** Presses further apart than this are each sent at once. */
        const val CALM_MS = 1_500L
        const val SETTLE_MS = 400L
    }
}
