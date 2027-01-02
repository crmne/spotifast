package rocks.spotifast.tv.ui

import android.view.KeyEvent
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.CoreError
import rocks.spotifast.tv.core.Item
import rocks.spotifast.tv.core.Page
import rocks.spotifast.tv.core.Shelf

private val LIBRARY = linkedMapOf("playlists" to "Playlists", "songs" to "Songs", "albums" to "Albums", "artists" to "Artists")

/** A list that reads its next page as the remote nears its end. */
class Paged(first: Page, private val read: suspend (Int) -> Page) {
    val items = mutableStateListOf<Item>().apply { addAll(first.items) }
    private var next = first.next
    private var busy = false

    suspend fun more() {
        val from = next ?: return
        if (busy) return
        busy = true
        try {
            val page = read(from)
            items += page.items
            next = page.next
        } catch (error: CoreError) {
            Core.notice = error.message
        } finally {
            busy = false
        }
    }
}

@Composable
fun LibraryScreen() {
    var kind by rememberSaveable { mutableStateOf("playlists") }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(horizontal = Sizes.side, vertical = 10.dp).focusGroup(), Arrangement.spacedBy(10.dp)) {
            for ((id, name) in LIBRARY) Pill(name, key = "kind:$id", first = id == kind, strong = id == kind) { kind = id }
        }
        val page = load("library:$kind") { Core.library(kind) }
        val value = page.value
        when {
            page.error != null -> Message("Your library didn't load", page.error, "Try again", onAction = page.retry)
            value == null -> if (Core.session.connected) Busy() else Message("Connecting to Spotify…", Core.session.error)
            value.items.isEmpty() -> Message("Nothing here yet", "What you save or follow on Spotify shows up here.")
            kind == "songs" -> Songs(value, value.uri, { Core.library("songs", it) })
            else -> Grid(value, kind) { Core.library(kind, it) }
        }
    }
}

@Composable
private fun Grid(page: Page, id: String, read: suspend (Int) -> Page) {
    val paged = remember(page) { Paged(page, read) }
    val cards = if (id == "playlists") listOf(LIKED) + paged.items else paged.items
    LazyVerticalGrid(
        GridCells.Adaptive(Sizes.card),
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = Sizes.side, end = Sizes.side, top = 8.dp, bottom = 40.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        itemsIndexed(cards, key = { index, item -> "$index:${item.uri}" }) { index, item ->
            if (index > cards.size - 12) LaunchedEffect(cards.size) { paged.more() }
            Card(item, "$id:${item.uri}", onLong = { Nav.show(Overlay.Menu(item)) }) { Nav.open(item) }
        }
    }
}

/** A list of songs with [top] above it. Choosing one plays on through the rest. */
@Composable
private fun Songs(
    page: Page,
    context: String?,
    read: suspend (Int) -> Page,
    covers: Boolean = true,
    shelves: List<Shelf> = emptyList(),
    top: (@Composable () -> Unit)? = null,
) {
    val paged = remember(page) { Paged(page, read) }
    val list = rememberLazyListState()
    val near by remember { derivedStateOf { (list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) > paged.items.size - 20 } }
    LaunchedEffect(near, paged.items.size) { if (near) paged.more() }
    LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(bottom = 40.dp)) {
        if (top != null) item(key = "top") { top() }
        itemsIndexed(paged.items, key = { index, item -> "$index:${item.uri}" }) { index, song ->
            Box(Modifier.padding(horizontal = Sizes.side - 12.dp)) {
                SongRow(
                    song, "song:$index:${song.uri}", index + 1,
                    playing = Core.player.track?.uri == song.uri, showCover = covers,
                    onLong = { Nav.show(Overlay.Menu(song, context)) },
                ) {
                    if (!song.playable) {
                        Core.notice = "Spotify can't play this song here."
                    } else {
                        // Without a context Spotify knows, the songs read so far play from here on.
                        if (context != null) Core.play(context, from = song) else Core.play(null, paged.items.drop(index))
                        Nav.playing()
                    }
                }
            }
        }
        for (shelf in shelves) {
            item(key = shelf.id) {
                CardRow(
                    when (shelf.id) { "albums" -> "Albums"; "singles" -> "Singles and EPs"; else -> "Fans also like" },
                    shelf.id, shelf.items, onLong = { Nav.show(Overlay.Menu(it)) }, onClick = Nav::open,
                )
            }
        }
    }
}

/** A playlist, album, artist, podcast or radio. */
@Composable
fun DetailScreen(entry: Entry, route: Route.Detail) {
    val liked = route.item.uri == LIKED.uri
    val page = load("open:${route.item.uri}:${route.radio}") {
        when {
            liked -> Core.library("songs")
            route.radio -> Core.radio(route.item.uri)
            else -> Core.open(route.item.uri)
        }
    }
    val value = page.value
    val item = value?.header?.let { found -> found.copy(image = found.image ?: route.item.image) } ?: route.item
    SideEffect { entry.backdrop = item }
    if (page.error != null) {
        Message("This didn't load", page.error, "Try again", onAction = page.retry)
        return
    }
    if (value == null) {
        Column { DetailHeader(item, route, null, null); Busy() }
        return
    }
    val context = when {
        liked -> value.uri
        // A radio's songs are read once, and an artist's popular ones are
        // not what Spotify plays for the artist.
        route.radio || item.kind == "artist" || item.kind == "show" -> null
        else -> item.uri
    }
    Songs(
        value, context,
        { offset -> if (liked) Core.library("songs", offset) else Core.open(route.item.uri, offset) },
        covers = item.kind != "album", shelves = value.shelves,
    ) { DetailHeader(item, route, value, context) }
}

@Composable
private fun DetailHeader(item: Item, route: Route.Detail, page: Page?, context: String?) {
    val palette = LocalPalette.current
    var saved by remember { mutableStateOf<Boolean?>(null) }
    val savable = item.kind in setOf("album", "artist")
    LaunchedEffect(item.uri) {
        if (savable) saved = try { Core.isSaved(item.uri) } catch (_: CoreError) { null }
    }
    Row(
        Modifier.padding(start = Sizes.side, end = Sizes.side, top = 18.dp, bottom = 16.dp),
        Arrangement.spacedBy(26.dp),
        Alignment.Bottom,
    ) {
        Cover(item, 160.dp, large = true)
        Column(Modifier.weight(1f)) {
            Label(if (route.radio) "Radio" else item.kind.replaceFirstChar { it.uppercase() }, size = 12.sp, color = palette.muted)
            Label(item.title, size = 34.sp, weight = FontWeight.Bold, lines = 2)
            Label(
                listOfNotNull(
                    item.subtitle.takeIf { it.isNotEmpty() && item.kind != "artist" },
                    page?.total?.takeIf { it > 0 && item.kind != "artist" }?.let { if (it == 1) "1 song" else "$it songs" },
                ).joinToString(" • "),
                size = 14.sp, color = palette.muted,
            )
            page?.description?.takeIf { it.isNotBlank() }?.let {
                Label(it.replace(Regex("<[^>]*>"), ""), size = 12.sp, color = palette.muted, lines = 2)
            }
            Spacer(Modifier.height(14.dp))
            if (page != null) {
                Row(Modifier.focusGroup(), Arrangement.spacedBy(10.dp)) {
                    // An artist plays as Spotify plays one; songs come from the list.
                    val whole = context ?: item.uri.takeIf { !route.radio && item.kind == "artist" }
                    Pill("Play", Icons.Play, first = true, strong = true) {
                        Core.play(whole, page.items)
                        Nav.playing()
                    }
                    if (item.kind != "show") {
                        Pill("Shuffle", Icons.Shuffle) {
                            Core.play(whole, page.items, shuffle = true)
                            Nav.playing()
                        }
                    }
                    if (!route.radio && item.kind != "show" && item.uri != LIKED.uri) {
                        Pill("Radio", Icons.Radio) { Nav.push(Route.Detail(item, radio = true)) }
                    }
                    saved?.let { on ->
                        val name = if (item.kind == "artist") (if (on) "Following" else "Follow") else (if (on) "Saved" else "Save")
                        Pill(name, if (on) Icons.HeartFilled else Icons.Heart, key = "save") {
                            saved = !on
                            Core.run {
                                try {
                                    Core.save(item.uri, !on)
                                } catch (error: CoreError) {
                                    saved = on
                                    throw error
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

private val KEYS = ("abcdefghijklmnopqrstuvwxyz0123456789").toList()

@Composable
private fun Key(text: String, first: Boolean = false, wide: Int = 1, icon: androidx.compose.ui.graphics.vector.ImageVector? = null, onClick: () -> Unit) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    Box(
        Modifier
            .size(36.dp * wide + 5.dp * (wide - 1), 34.dp)
            .remote("key:$text", first, { focused = it }, onClick = onClick)
            .clip(Sizes.panel)
            .background(if (focused) palette.text else palette.raised),
        Alignment.Center,
    ) {
        val ink = if (focused) palette.background else palette.text
        if (icon != null) Glyph(icon, 17.dp, ink) else Label(text, size = 15.sp, color = ink, weight = FontWeight.SemiBold)
    }
}

/** Letters on the left, results on the right, searched as they are typed. */
@Composable
fun SearchScreen() {
    if (!Core.session.web) {
        Message(
            "Search needs your Spotify Client ID",
            "Spotify only answers searches from a registered app. Adding yours takes about two minutes on your phone.",
            "Add a Client ID",
        ) { Nav.push(Route.Setup) }
        return
    }
    var query by rememberSaveable { mutableStateOf("") }
    var results by remember { mutableStateOf<List<Shelf>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(query) {
        error = null
        if (query.isBlank()) {
            results = null
            return@LaunchedEffect
        }
        delay(if (results == null) 250 else 550)
        try {
            results = Core.search(query.trim()).filter { it.items.isNotEmpty() }
        } catch (failed: CoreError) {
            error = failed.message
        }
    }
    fun chosen(item: Item) {
        Prefs.recentSearches = (listOf(query.trim()) + Prefs.recentSearches).distinct().take(8)
        Nav.open(item)
    }
    Row(
        Modifier.fillMaxSize().onPreviewKeyEvent {
            // A Bluetooth keyboard, or the phone app's.
            val event = it.nativeKeyEvent
            val typed = event.unicodeChar
            when {
                event.action != KeyEvent.ACTION_DOWN -> false
                event.keyCode == KeyEvent.KEYCODE_DEL -> { query = query.dropLast(1); true }
                event.keyCode != KeyEvent.KEYCODE_ENTER && typed >= 32 -> { query += typed.toChar(); true }
                else -> false
            }
        },
    ) {
        Column(Modifier.padding(start = Sizes.side, top = 10.dp).width(246.dp).focusGroup(), Arrangement.spacedBy(5.dp)) {
            Box(Modifier.fillMaxWidth().height(40.dp).background(LocalPalette.current.surface, Sizes.panel).padding(horizontal = 12.dp), Alignment.CenterStart) {
                if (query.isEmpty()) {
                    Label("Songs, artists, podcasts", color = LocalPalette.current.muted)
                } else {
                    // The end of a long search is the part being typed.
                    Label(query.takeLast(24) + "|", size = 16.sp, weight = FontWeight.SemiBold)
                }
            }
            Spacer(Modifier.height(4.dp))
            for (line in KEYS.chunked(6)) {
                Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    for (letter in line) Key("$letter", first = letter == 'a') { query += letter }
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                Key("Space", wide = 2) { if (query.isNotEmpty()) query += " " }
                Key("Delete", wide = 2, icon = Icons.Backspace) { query = query.dropLast(1) }
                Key("Clear", wide = 2) { query = "" }
            }
        }
        Box(Modifier.weight(1f)) {
            val found = results
            when {
                error != null -> Message("Search didn't work", error)
                query.isBlank() -> Recent { query = it }
                found == null -> Busy()
                found.isEmpty() -> Message("Nothing found for “$query”")
                else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 40.dp)) {
                    for (shelf in found) {
                        item(key = shelf.id) {
                            CardRow(
                                shelf.id.replaceFirstChar { it.uppercase() }.replace("Shows", "Podcasts"),
                                shelf.id, shelf.items, onLong = { Nav.show(Overlay.Menu(it)) }, onClick = ::chosen,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Recent(onPick: (String) -> Unit) {
    if (Prefs.recentSearches.isEmpty()) return
    Column(Modifier.padding(start = Sizes.side, top = 14.dp).focusGroup(), Arrangement.spacedBy(9.dp)) {
        Label("Recent searches", size = 17.sp, weight = FontWeight.Bold)
        for (text in Prefs.recentSearches) Pill(text, Icons.Search, key = "recent:$text") { onPick(text) }
    }
}
