package rocks.spotifast.tv.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.CoreError
import rocks.spotifast.tv.core.Item

sealed interface Route {
    data object Home : Route
    data object Search : Route
    data object Library : Route
    data class Settings(val section: String = "look") : Route
    data object Player : Route
    data object Setup : Route
    data object Pairing : Route
    data class Detail(val item: Item, val radio: Boolean = false) : Route
}

class Entry(val id: Int, val route: Route) {
    val focus = FocusMemory()
    /** What the backdrop behind this screen shows. */
    var backdrop by mutableStateOf<Item?>(null)
}

/** What is open over the current screen. */
sealed interface Overlay {
    data class Menu(val item: Item, val context: String? = null) : Overlay
    data class Choice(
        val title: String,
        val options: List<Pair<String, String>>,
        val selected: String,
        /** Called as the focus moves, to show a look before it is chosen. */
        val onPreview: ((String) -> Unit)? = null,
        val onPick: (String) -> Unit,
    ) : Overlay
}

object Nav {
    private var ids = 0
    val stack = mutableStateListOf(Entry(ids++, start()))
    var overlay by mutableStateOf<Overlay?>(null)
        private set
    /** The player opened by itself after a while without the remote. */
    var ambient by mutableStateOf(false)
    val top get() = stack.last()

    private fun start() = when (Prefs.startPage) {
        "library" -> Route.Library
        "search" -> Route.Search
        else -> Route.Home
    }

    fun push(route: Route) {
        overlay = null
        if (top.route == route) return
        // The player and settings open once, however they are reached.
        if (route == Route.Player) stack.removeAll { it.route == Route.Player }
        stack += Entry(ids++, route)
    }

    /** Opens a page of the bar at the top. The focus stays in the bar. */
    fun tab(route: Route) {
        if (top.route == route) return
        val entry = Entry(ids++, route).apply { focus.claim = false }
        if (route == Route.Home) stack.clear() else stack.removeAll { it.route != Route.Home }
        stack += entry
    }

    fun back(): Boolean {
        ambient = false
        if (overlay != null) {
            close()
            return true
        }
        if (stack.size == 1) {
            if (top.route == Route.Home) return false
            stack[0] = Entry(ids++, Route.Home)
            return true
        }
        stack.removeAt(stack.lastIndex)
        top.focus.restore()
        return true
    }

    fun show(next: Overlay) {
        overlay = next
    }

    fun close() {
        overlay = null
        top.focus.restore()
    }

    fun open(item: Item) {
        if (item.isSong) {
            Core.play(item)
            playing()
        } else {
            push(Route.Detail(item))
        }
    }

    /** After a song is chosen: to the player, for those who want that. */
    fun playing() {
        if (Prefs.openPlayer) push(Route.Player)
    }
}

/** What a screen has read, or why it could not. */
data class Loaded<T>(val value: T? = null, val error: String? = null, val retry: () -> Unit = {})

/** Answers kept for the run, so Back shows a page at once. */
private val kept = object : LinkedHashMap<String, Pair<Long, Any>>(64, .75f, true) {
    override fun removeEldestEntry(eldest: Map.Entry<String, Pair<Long, Any>>) = size > 80
}
private const val FRESH_MS = 5 * 60_000L

fun forget() = kept.clear()

/** Reads [key] once, again when it is stale, the library changed or the connection came up. */
@Composable
fun <T : Any> load(key: String, block: suspend () -> T): Loaded<T> {
    var attempt by remember { mutableStateOf(0) }
    val full = "$key/${Core.session.connected}/${Core.session.web}/${Core.libraryVersion}"
    @Suppress("UNCHECKED_CAST")
    var state by remember(full) { mutableStateOf(Loaded(kept[full]?.second as T?)) }
    LaunchedEffect(full, attempt) {
        val at = kept[full]?.first
        if (at != null && System.currentTimeMillis() - at < FRESH_MS) return@LaunchedEffect
        try {
            val value = block()
            kept[full] = System.currentTimeMillis() to value
            state = Loaded(value)
        } catch (error: CoreError) {
            // A page already shown stays through a failed refresh.
            if (state.value == null) {
                state = Loaded(error = error.message) {
                    state = Loaded()
                    attempt++
                }
            }
        }
    }
    return state
}
