package rocks.spotifast.tv.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.Item
import java.util.Calendar

val LIKED = Item("playlist", "spotify:collection", "Liked Songs", "Your songs")

/** Home's rows by id, in order; the settings page lists them too. */
val HOME_ROWS = linkedMapOf(
    "madeForYou" to "Made for you",
    "recent" to "Recently played",
    "topMixes" to "Your top mixes",
    "playlists" to "Your playlists",
    "albums" to "Your albums",
    "artists" to "Artists you follow",
    "topTracks" to "On repeat this month",
    "topArtists" to "Your top artists",
)

/** Rows that come from the Web API, which needs a Client ID. */
private val WEB_ROWS = setOf("madeForYou", "recent", "topMixes", "topTracks", "topArtists")

fun greeting(hour: Int) = when (hour) {
    in 5..11 -> "Good morning"
    in 12..17 -> "Good afternoon"
    else -> "Good evening"
}

/** Waits for the focus to rest before the picture behind it changes. */
@Composable
private fun settled(item: Item?): Item? {
    var shown by remember { mutableStateOf(item) }
    LaunchedEffect(item) {
        if (shown != null) delay(260)
        shown = item
    }
    return shown
}

/** The screen's backdrop: what the focused or open item looks like, faded into the theme. */
@Composable
fun Backdrop(item: Item?) {
    val palette = LocalPalette.current
    val shown = settled(item)
    Box(Modifier.fillMaxSize().background(palette.background)) {
        when (Prefs.backdrop) {
            "art" -> {
                val bitmap = rememberCover(shown?.imageLarge ?: shown?.image, 640.dp) ?: return@Box
                Image(
                    remember(bitmap) { bitmap.asImageBitmap() }, null,
                    Modifier
                        .align(Alignment.TopEnd)
                        .fillMaxWidth(.62f)
                        .height(360.dp)
                        .drawWithContent {
                            drawContent()
                            drawRect(Color.Black.copy(alpha = .25f))
                            drawRect(Brush.horizontalGradient(0f to palette.background, .6f to Color.Transparent))
                            drawRect(Brush.verticalGradient(.25f to Color.Transparent, 1f to palette.background))
                        },
                    contentScale = ContentScale.Crop,
                )
                Box(
                    Modifier.fillMaxWidth().height(90.dp)
                        .background(Brush.verticalGradient(listOf(palette.background.copy(alpha = .7f), Color.Transparent))),
                )
            }
            "gradient" -> {
                val tint = coverTint(shown?.image) ?: return@Box
                Box(
                    Modifier.fillMaxSize().background(
                        Brush.verticalGradient(0f to lerp(palette.background, tint, .5f), .75f to palette.background),
                    ),
                )
            }
            "blur" -> Blurred(shown, .62f)
        }
    }
}

@Composable
fun Blurred(item: Item?, shade: Float) {
    var bitmap by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    LaunchedEffect(item?.image) { item?.image?.let { url -> Covers.blurred(url)?.let { bitmap = it } } }
    val soft = bitmap ?: return
    Image(remember(soft) { soft.asImageBitmap() }, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
    Box(Modifier.fillMaxSize().background(LocalPalette.current.background.copy(alpha = shade)))
}

@Composable
private fun Shortcut(item: Item, first: Boolean, modifier: Modifier, onFocus: () -> Unit) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    Row(
        modifier
            .remote("short:${item.uri}", first, { focused = it; if (it) onFocus() }, { Nav.show(Overlay.Menu(item)) }) {
                Nav.open(item)
            }
            .highlight(focused, Sizes.panel, 1.03f)
            .clip(Sizes.panel)
            .background(palette.raised.copy(alpha = .92f)),
        Arrangement.spacedBy(11.dp),
        Alignment.CenterVertically,
    ) {
        Cover(item, 50.dp, shape = androidx.compose.ui.graphics.RectangleShape)
        Label(item.title, Modifier.weight(1f).padding(end = 10.dp), 13.sp, weight = FontWeight.Bold, lines = 2)
    }
}

@Composable
fun HomeScreen(entry: Entry) {
    var focused by remember { mutableStateOf<Item?>(null) }
    val session = Core.session
    val lists = load("library:playlists") { Core.library("playlists") }
    val rows = HOME_ROWS.keys
        .filter { it !in Prefs.hiddenRows && (session.web || it !in WEB_ROWS) }
        .map { id ->
            id to load("home:$id") {
                if (id in WEB_ROWS) Core.home(id) else if (id == "playlists") Core.library(id).items else Core.library(id).items
            }
        }
    val tiles = listOf(LIKED) + lists.value?.items.orEmpty().take(7)
    val behind = focused ?: lists.value?.items?.firstOrNull()
    SideEffect { entry.backdrop = behind }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 40.dp)) {
        item(key = "top") {
            Column(Modifier.padding(horizontal = Sizes.side)) {
                if (Prefs.hero) {
                    Column(Modifier.height(128.dp), Arrangement.Center) {
                        val item = focused
                        val hour = Calendar.getInstance().get(Calendar.HOUR_OF_DAY)
                        Label(item?.title ?: greeting(hour), Modifier.fillMaxWidth(.62f), 31.sp, weight = FontWeight.Bold)
                        Spacer(Modifier.height(5.dp))
                        Label(item?.let(::describe) ?: session.name, size = 14.sp, color = LocalPalette.current.muted)
                    }
                } else {
                    Spacer(Modifier.height(10.dp))
                }
                if (Prefs.shortcuts) {
                    Column(Modifier.focusGroup(), Arrangement.spacedBy(11.dp)) {
                        for (line in tiles.chunked(4)) {
                            Row(Modifier.height(50.dp), Arrangement.spacedBy(14.dp)) {
                                for (tile in line) {
                                    Shortcut(tile, tile === LIKED, Modifier.weight(1f).fillMaxHeight()) { focused = tile }
                                }
                                repeat(4 - line.size) { Spacer(Modifier.weight(1f)) }
                            }
                        }
                    }
                }
            }
        }
        val full = rows.filter { !it.second.value.isNullOrEmpty() }
        for ((id, loaded) in full) {
            item(key = id) {
                CardRow(
                    HOME_ROWS.getValue(id), id, loaded.value.orEmpty(),
                    firstRow = !Prefs.shortcuts && id == full.first().first,
                    onFocus = { focused = it },
                    onLong = { Nav.show(Overlay.Menu(it)) },
                    onClick = Nav::open,
                )
            }
        }
        item(key = "state") {
            val failed = (rows.map { it.second } + lists).firstOrNull { it.error != null }
            Column(Modifier.fillMaxWidth().padding(top = 26.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                when {
                    !session.connected -> Label(session.error ?: "Connecting to Spotify…", color = LocalPalette.current.muted)
                    failed != null -> {
                        Label(failed.error.orEmpty(), color = LocalPalette.current.muted, lines = 2)
                        Spacer(Modifier.height(10.dp))
                        Pill("Try again") { (rows.map { it.second } + lists).forEach { it.retry() } }
                    }
                    rows.any { it.second.value == null } -> Busy(Modifier.height(30.dp))
                    !session.web -> {
                        Label("Add a Client ID for search, Made for you and your listening history.", color = LocalPalette.current.muted)
                        Spacer(Modifier.height(10.dp))
                        Pill("Add a Client ID") { Nav.push(Route.Setup) }
                    }
                }
            }
        }
    }
}

fun describe(item: Item): String = listOfNotNull(
    item.subtitle.ifEmpty { null },
    when (item.kind) {
        "playlist" -> "Playlist"
        "album" -> "Album"
        "track" -> "Song"
        "show" -> "Podcast"
        else -> null
    },
    item.count.takeIf { it > 0 }?.let { if (it == 1) "1 song" else "$it songs" },
).joinToString(" • ")
