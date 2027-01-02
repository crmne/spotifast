package rocks.spotifast.tv.ui

import android.text.format.DateFormat
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.Rules
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.CoreError
import rocks.spotifast.tv.core.Item
import java.util.Date

private val TABS = listOf(
    Triple(Route.Home, "Home", Icons.House),
    Triple(Route.Search, "Search", Icons.Search),
    Triple(Route.Library, "Your Library", Icons.Library),
)

@Composable
fun Clock(size: Int = 14) {
    val context = LocalContext.current
    val now by produceState(Date()) {
        while (true) {
            value = Date()
            delay(60_000 - System.currentTimeMillis() % 60_000)
        }
    }
    Label(DateFormat.getTimeFormat(context).format(now), size = size.sp, weight = FontWeight.SemiBold)
}

/** What plays, on the left of the bar; opens the player. */
@Composable
private fun MiniPlayer(wide: Boolean) {
    val player = Core.player
    val track = player.track ?: return
    val palette = LocalPalette.current
    var focused by remember { mutableStateOf(false) }
    Row(
        Modifier
            .then(if (wide) Modifier.fillMaxWidth() else Modifier.width(212.dp))
            .remote("player", onFocus = { focused = it }, onLong = { Core.toggle() }) { Nav.push(Route.Player) }
            .highlight(focused, Sizes.panel)
            .clip(Sizes.panel)
            .background(palette.raised)
            .padding(end = 10.dp),
        Arrangement.spacedBy(9.dp),
        Alignment.CenterVertically,
    ) {
        Cover(track, 38.dp)
        Column(Modifier.weight(1f)) {
            Label(track.title, size = 12.sp, weight = FontWeight.SemiBold)
            Label(track.subtitle, size = 10.sp, color = palette.muted)
        }
        Glyph(if (player.playing) Icons.Pause else Icons.Play, 14.dp)
    }
}

@Composable
private fun Tab(route: Route, name: String, icon: ImageVector, wide: Boolean) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    val open = Nav.top.route == route
    val ink = when {
        focused -> palette.background
        open -> palette.text
        else -> palette.muted
    }
    Row(
        Modifier
            .then(if (wide) Modifier.fillMaxWidth() else Modifier)
            .remote("tab:$name", onFocus = { focused = it }) { Nav.tab(route) }
            .clip(CircleShape)
            .background(if (focused) palette.text else Color.Transparent)
            .padding(horizontal = 13.dp, vertical = 8.dp),
        Arrangement.spacedBy(8.dp),
        Alignment.CenterVertically,
    ) {
        Glyph(icon, 17.dp, ink)
        Label(name, size = 14.sp, color = ink, weight = if (open) FontWeight.Bold else FontWeight.Medium)
    }
}

@Composable
private fun Profile(wide: Boolean) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    val name = Core.session.name.ifEmpty { "Settings" }
    Row(
        Modifier
            .then(if (wide) Modifier.fillMaxWidth() else Modifier)
            .remote("profile", onFocus = { focused = it }) { Nav.tab(Route.Settings()) }
            .semantics { contentDescription = "Settings" }
            .highlight(focused, Sizes.panel)
            .clip(Sizes.panel)
            .background(palette.raised)
            .padding(horizontal = 12.dp, vertical = 9.dp),
        Arrangement.spacedBy(9.dp),
        Alignment.CenterVertically,
    ) {
        Glyph(Icons.Sliders, 16.dp)
        Label(name, Modifier.weight(1f, fill = false), 13.sp, weight = FontWeight.SemiBold)
    }
}

/** The bar along the top, as Spotify's own TV app has it. */
@Composable
fun TopBar(memory: FocusMemory) = CompositionLocalProvider(LocalFocus provides memory) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(start = Sizes.side, end = Sizes.side, top = Sizes.top, bottom = 8.dp)
            .height(40.dp)
            .focusGroup(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f)) { MiniPlayer(false) }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for ((route, name, icon) in TABS) Tab(route, name, icon, false)
        }
        Row(Modifier.weight(1f), Arrangement.spacedBy(14.dp, Alignment.End), Alignment.CenterVertically) {
            if (Prefs.clock) Clock()
            Profile(false)
        }
    }
}

/** The same controls down the left side. */
@Composable
fun SideBar(memory: FocusMemory) = CompositionLocalProvider(LocalFocus provides memory) {
    Column(
        Modifier
            .fillMaxHeight()
            .width(184.dp + Sizes.side / 2)
            .background(LocalPalette.current.surface.copy(alpha = .75f))
            .padding(start = Sizes.side / 2, end = 12.dp, top = Sizes.top, bottom = Sizes.top)
            .focusGroup(),
        Arrangement.spacedBy(8.dp),
    ) {
        if (Prefs.clock) Box(Modifier.padding(start = 13.dp)) { Clock(20) }
        for ((route, name, icon) in TABS) Tab(route, name, icon, true)
        Spacer(Modifier.weight(1f))
        MiniPlayer(true)
        Profile(true)
    }
}

/** A panel at the right edge that keeps the focus until it closes. */
@Composable
private fun SidePanel(content: @Composable () -> Unit) {
    val memory = remember { FocusMemory() }
    val palette = LocalPalette.current
    Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = .6f)), Alignment.CenterEnd) {
        CompositionLocalProvider(LocalFocus provides memory) {
            Column(
                Modifier
                    .focusProperties { onExit = { cancelFocusChange() } }
                    .focusGroup()
                    .fillMaxHeight()
                    .width(330.dp)
                    .background(palette.surface)
                    .padding(start = 22.dp, end = Sizes.side * .6f, top = Sizes.top, bottom = Sizes.top),
            ) { content() }
        }
    }
}

@Composable
private fun PanelRow(
    text: String,
    icon: ImageVector? = null,
    first: Boolean = false,
    swatch: Color? = null,
    onFocus: () -> Unit = {},
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    Row(
        Modifier
            .fillMaxWidth()
            .remote(text, first, { focused = it; if (it) onFocus() }, onClick = onClick)
            .clip(Sizes.panel)
            .background(if (focused) palette.text else Color.Transparent)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        Arrangement.spacedBy(12.dp),
        Alignment.CenterVertically,
    ) {
        val ink = if (focused) palette.background else palette.text
        if (icon != null) Glyph(icon, 17.dp, ink) else Spacer(Modifier.width(17.dp))
        Label(text, Modifier.weight(1f), 15.sp, ink, FontWeight.Medium)
        if (swatch != null) Box(Modifier.width(26.dp).height(14.dp).clip(CircleShape).background(swatch))
    }
}

@Composable
fun OverlayHost() {
    when (val overlay = Nav.overlay) {
        null -> Unit
        is Overlay.Menu -> SidePanel { ItemMenu(overlay) }
        is Overlay.Choice -> SidePanel {
            Label(overlay.title, Modifier.padding(start = 12.dp, bottom = 12.dp), 20.sp, weight = FontWeight.Bold)
            LazyColumn {
                itemsIndexed(overlay.options, key = { _, option -> option.first }) { index, (value, name) ->
                    val chosen = value == overlay.selected
                    PanelRow(
                        name, if (chosen) Icons.Check else null,
                        first = chosen || (index == 0 && overlay.options.none { it.first == overlay.selected }),
                        swatch = if (overlay.title == "Theme") SCHEMES[value]?.accent else ACCENTS[value],
                        onFocus = { overlay.onPreview?.invoke(value) },
                    ) {
                        overlay.onPick(value)
                        if (Nav.overlay === overlay) Nav.close()
                    }
                }
            }
        }
    }
}

/** Everything one song, album, artist or list can do. */
@Composable
private fun ItemMenu(overlay: Overlay.Menu) {
    val item = overlay.item
    var saved by remember { mutableStateOf<Boolean?>(null) }
    val savable = item.kind != "playlist" && item.kind != "show" && item.kind != "episode"
    LaunchedEffect(item.uri) {
        if (savable) {
            saved = try { Core.isSaved(item.uri) } catch (_: CoreError) { null }
        }
    }
    Row(Modifier.padding(start = 12.dp, bottom = 14.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Cover(item, 54.dp)
        Column {
            Label(item.title, size = 16.sp, weight = FontWeight.Bold, lines = 2)
            Label(item.subtitle, size = 12.sp, color = LocalPalette.current.muted)
        }
    }
    val rows = buildList<Triple<String, ImageVector, () -> Unit>> {
        fun row(name: String, icon: ImageVector, act: () -> Unit) = add(Triple(name, icon, { Nav.close(); act() }))
        row("Play", Icons.Play) { Core.play(item); Nav.playing() }
        if (!item.isSong) row("Shuffle", Icons.Shuffle) { Core.play(item, shuffle = true); Nav.playing() }
        if (item.isSong) row("Add to queue", Icons.ListPlus) { Core.enqueue(item) }
        when (saved) {
            true -> row(if (item.kind == "artist") "Unfollow" else "Remove from your library", Icons.HeartFilled) {
                Core.run { Core.save(item.uri, false); Core.notice = "Removed ${item.title}" }
            }
            false -> row(if (item.kind == "artist") "Follow" else "Save to your library", Icons.Heart) {
                Core.run { Core.save(item.uri, true); Core.notice = "Saved ${item.title}" }
            }
            null -> Unit
        }
        if (item.kind in setOf("track", "album", "artist", "playlist")) {
            row("Go to radio", Icons.Radio) { Nav.push(Route.Detail(item, radio = true)) }
        }
        item.album?.takeIf { it.uri.isNotEmpty() && it.uri != overlay.context }?.let { album ->
            row("Go to album", Icons.Disc) {
                Nav.push(Route.Detail(Item("album", album.uri, album.name, item.subtitle, item.image, item.imageLarge)))
            }
        }
        for (artist in item.artists.filter { it.uri.isNotEmpty() && it.uri != overlay.context }.take(3)) {
            row("Go to ${artist.name}", Icons.User) {
                Nav.push(Route.Detail(Item("artist", artist.uri, artist.name, "Artist")))
            }
        }
        if (item.kind == "track" || item.kind == "artist") {
            if (item.uri in Prefs.trash) {
                row("Take out of the trash bin", Icons.Trash) { Rules.restore(item.uri) }
            } else {
                row(if (item.kind == "track") "Never play this song" else "Never play this artist", Icons.Trash) {
                    Rules.trash(item.uri, item.title)
                }
            }
        }
    }
    LazyColumn(Modifier.heightIn(max = 430.dp)) {
        itemsIndexed(rows, key = { _, row -> row.first }) { index, (name, icon, act) ->
            PanelRow(name, icon, first = index == 0, onClick = act)
        }
    }
}

/** Short news at the bottom of the screen, gone by itself. */
@Composable
fun NoticeHost() {
    val notice = Core.notice ?: return
    val palette = LocalPalette.current
    LaunchedEffect(notice) {
        delay(3_500)
        if (Core.notice == notice) Core.notice = null
    }
    // Clear of the player's controls.
    val place = if (Nav.top.route == Route.Player) Alignment.TopCenter else Alignment.BottomCenter
    Box(Modifier.fillMaxSize().padding(vertical = 30.dp), place) {
        Label(
            notice,
            Modifier.clip(CircleShape).background(palette.text).padding(horizontal = 22.dp, vertical = 10.dp),
            14.sp, palette.background, FontWeight.SemiBold,
        )
    }
}
