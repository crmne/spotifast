package rocks.spotifast.tv.ui

import android.view.KeyEvent
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusRestorer
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import rocks.spotifast.tv.BuildConfig
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.Rules
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.each
import kotlin.reflect.KMutableProperty0

private val SECTIONS = linkedMapOf(
    "look" to ("Look" to Icons.Sparkles),
    "home" to ("Home" to Icons.House),
    "player" to ("Now playing" to Icons.Disc),
    "playback" to ("Playback" to Icons.Play),
    "sound" to ("Sound" to Icons.Sliders),
    "skip" to ("Skip rules" to Icons.SkipForward),
    "account" to ("Account" to Icons.User),
)

private val EQ_BANDS = listOf("60", "170", "310", "600", "1k", "3k", "6k", "12k", "14k", "16k")

@Composable
fun SettingsScreen(route: Route.Settings) {
    var section by rememberSaveable { mutableStateOf(route.section) }
    val palette = LocalPalette.current
    Row(Modifier.fillMaxSize().padding(start = Sizes.side, end = Sizes.side, top = 10.dp), Arrangement.spacedBy(28.dp)) {
        // Left returns to the open section, not to whichever is nearest.
        Column(Modifier.width(196.dp).fillMaxHeight().focusRestorer().focusGroup(), Arrangement.spacedBy(4.dp)) {
            for ((id, look) in SECTIONS) {
                var focused by remember { mutableStateOf(false) }
                val open = id == section
                Row(
                    Modifier
                        .fillMaxWidth()
                        // The page follows the focus, so nothing needs opening.
                        .remote("section:$id", first = open, onFocus = { focused = it; if (it) section = id }) {}
                        .clip(Sizes.panel)
                        .background(if (focused) palette.text else if (open) palette.raised else Color.Transparent)
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    Arrangement.spacedBy(12.dp),
                    Alignment.CenterVertically,
                ) {
                    val ink = if (focused) palette.background else palette.text
                    Glyph(look.second, 17.dp, ink)
                    Label(look.first, size = 15.sp, color = ink, weight = FontWeight.SemiBold)
                }
            }
        }
        key(section) {
            LazyColumn(
                Modifier.weight(1f).fillMaxHeight().focusGroup(),
                contentPadding = PaddingValues(bottom = 60.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                when (section) {
                    "look" -> look()
                    "home" -> home()
                    "player" -> player()
                    "playback" -> playback()
                    "sound" -> sound()
                    "skip" -> skip()
                    "account" -> account()
                }
            }
        }
    }
}

@Composable
private fun SettingRow(
    name: String,
    detail: String?,
    value: String? = null,
    on: Boolean? = null,
    swatch: Color? = null,
    onKey: (KeyEvent) -> Boolean = { false },
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    Row(
        Modifier
            .fillMaxWidth()
            .remote("set:$name", onFocus = { focused = it }, onKey = onKey, onClick = onClick)
            .semantics { if (on != null) stateDescription = if (on) "On" else "Off" }
            .highlight(focused, Sizes.panel, 1.01f)
            .clip(Sizes.panel)
            .background(if (focused) palette.raised else palette.surface)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        Arrangement.spacedBy(14.dp),
        Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Label(name, size = 15.sp, weight = FontWeight.SemiBold)
            if (detail != null) Label(detail, size = 12.sp, color = palette.muted, lines = 2)
        }
        if (swatch != null) Box(Modifier.size(14.dp).clip(CircleShape).background(swatch))
        if (value != null) Label(value, size = 14.sp, color = palette.muted)
        if (on != null) {
            Box(
                Modifier.size(40.dp, 22.dp).clip(CircleShape).background(if (on) palette.accent else palette.muted.copy(alpha = .4f)),
                if (on) Alignment.CenterEnd else Alignment.CenterStart,
            ) {
                Box(Modifier.padding(3.dp).size(16.dp).clip(CircleShape).background(if (on) palette.onAccent else palette.text))
            }
        }
    }
}

private fun LazyListScope.heading(text: String) = item(key = "h:$text") {
    Label(text, Modifier.padding(start = 4.dp, top = 12.dp, bottom = 4.dp), 13.sp, LocalPalette.current.muted, FontWeight.Bold)
}

private fun LazyListScope.toggle(
    name: String, detail: String?, setting: KMutableProperty0<Boolean>, onChange: () -> Unit = {},
) = item(key = name) {
    SettingRow(name, detail, on = setting.get()) {
        setting.set(!setting.get())
        onChange()
    }
}

/** A setting with a list of values; with [preview], the focused one shows at once. */
private fun LazyListScope.choice(
    name: String,
    detail: String?,
    setting: KMutableProperty0<String>,
    options: List<Pair<String, String>>,
    preview: Boolean = false,
    swatch: @Composable () -> Color? = { null },
    onChange: () -> Unit = {},
) = item(key = name) {
    val value = setting.get()
    SettingRow(name, detail, options.firstOrNull { it.first == value }?.second ?: value, swatch = swatch()) {
        val before = setting.get()
        // Left without choosing, a previewed look goes back.
        if (preview) previewed = { setting.set(before) }
        Nav.show(
            Overlay.Choice(name, options, value, if (preview) setting::set else null) {
                previewed = null
                setting.set(it)
                onChange()
            },
        )
    }
}

/** Undoes a look that is only being tried out. */
private var previewed: (() -> Unit)? = null

@Composable
fun PreviewGuard() {
    val open = Nav.overlay
    LaunchedEffect(open) {
        if (open == null) {
            previewed?.invoke()
            previewed = null
        }
    }
}

private fun LazyListScope.action(name: String, detail: String?, value: String? = null, act: () -> Unit) =
    item(key = name) { SettingRow(name, detail, value, onClick = act) }

private val SIZES = listOf("small" to "Small", "medium" to "Medium", "large" to "Large", "huge" to "Extra large")
private val BACKDROPS = listOf(
    "art" to "Cover art", "blur" to "Blurred cover", "gradient" to "Cover colour", "flat" to "Plain",
)

private fun LazyListScope.look() {
    choice(
        "Theme", "Twelve colour schemes. Move through the list to try them.", Prefs::theme,
        SCHEMES.map { (id, scheme) -> id to scheme.name }, preview = true,
        swatch = { SCHEMES[Prefs.theme]?.accent },
    )
    choice(
        "Accent colour", "Buttons, progress and the playing song", Prefs::accent,
        listOf("theme" to "From the theme", "cover" to "From the playing cover") +
            ACCENTS.keys.map { it to it.replaceFirstChar(Char::uppercase) },
        preview = true, swatch = { LocalPalette.current.accent },
    )
    choice("Background", "Behind Home and pages", Prefs::backdrop, BACKDROPS, preview = true)
    choice("Navigation", "Where Home, Search and Your Library sit", Prefs::navigation, listOf("top" to "Along the top", "side" to "Down the side"))
    choice(
        "Cover shape", null, Prefs::corners,
        listOf("square" to "Square", "soft" to "Soft corners", "round" to "Rounded", "circle" to "Circles"), preview = true,
    )
    choice("Cover size", "On Home, in search and in your library", Prefs::cardSize, SIZES.take(3), preview = true)
    choice("Text size", null, Prefs::textSize, SIZES, preview = true)
    choice(
        "Screen margin", "Widen it if your TV cuts off the edges", Prefs::margin,
        listOf("none" to "Narrow", "normal" to "Normal", "wide" to "Wide"), preview = true,
    )
    toggle("Clock", "In the corner of every screen", Prefs::clock)
    toggle("Animations", "Turn off if moving around feels slow", Prefs::animations)
    action("Reset everything", "Looks, rules and playback go back to how they came. You stay signed in.") {
        Nav.show(
            Overlay.Choice("Reset all settings?", listOf("no" to "Keep my settings", "yes" to "Reset everything"), "no") {
                if (it == "yes") {
                    Prefs.reset()
                    Core.configure()
                    Core.run { Core.sendEq() }
                }
            },
        )
    }
}

private fun LazyListScope.home() {
    choice("Start on", null, Prefs::startPage, listOf("home" to "Home", "library" to "Your Library", "search" to "Search"))
    toggle("Large title", "Names the focused item at the top", Prefs::hero)
    toggle("Shortcuts", "Liked Songs and your first seven playlists", Prefs::shortcuts)
    heading("Rows")
    for ((id, name) in HOME_ROWS) {
        item(key = id) {
            val shown = id !in Prefs.hiddenRows
            SettingRow(name, null, on = shown) {
                Prefs.hiddenRows = if (shown) Prefs.hiddenRows + id else Prefs.hiddenRows - id
            }
        }
    }
}

private fun LazyListScope.player() {
    choice(
        "Layout", "How the playing song is shown", Prefs::layout,
        listOf("classic" to "Classic", "cover" to "Big cover", "vinyl" to "Turning record", "minimal" to "Clock and title"),
    )
    choice("Player background", null, Prefs::playerBackdrop, BACKDROPS + ("black" to "Black"))
    choice(
        "Visualizer", "Moves with the music", Prefs::visualizer,
        listOf("off" to "Off", "bars" to "Bars", "mirror" to "Mirrored bars", "wave" to "Wave"),
    )
    toggle("Hide controls", "After six seconds; any arrow brings them back", Prefs::hideControls)
    toggle("Open when a song starts", "Otherwise you stay where you were", Prefs::openPlayer)
    heading("Resting screen")
    choice(
        "Show the player after", "While music plays and the remote is idle", Prefs::ambientMinutes,
        listOf("0" to "Never", "1" to "1 minute", "3" to "3 minutes", "5" to "5 minutes", "10" to "10 minutes"),
    )
    toggle("Dim when resting", "Easier on the eyes at night", Prefs::ambientDim)
    heading("Lyrics")
    choice("Lyrics size", null, Prefs::lyricsSize, SIZES)
    item(key = "Lyrics timing") {
        Slider("Lyrics timing", Prefs.lyricsOffset / 100, -30..30, { if (it == 0) "On time" else "%+.1f s".format(it / 10f) }) {
            Prefs.lyricsOffset = it * 100
        }
    }
}

private fun LazyListScope.playback() {
    val apply = { Core.configure(); Unit }
    choice(
        "Quality", "Changing it interrupts the song for a moment", Prefs::bitrate,
        listOf("320" to "Very high (320 kbps)", "160" to "High (160 kbps)", "96" to "Normal (96 kbps)"), onChange = apply,
    )
    toggle("Even out loudness", "Quiet and loud songs play at a similar level", Prefs::normalise, apply)
    toggle("Gapless", "No silence between an album's songs", Prefs::gapless, apply)
    toggle("Autoplay", "Similar songs when your music ends", Prefs::autoplay, apply)
    toggle("True shuffle", "Every song equally likely, once each, instead of Spotify's own shuffle", Prefs::trueShuffle)
    choice(
        "Rewind and fast-forward keys", null, Prefs::seekKeys,
        listOf("seek" to "Move 10 seconds", "skip" to "Change song"),
    )
    choice(
        "Keep played songs", "Saves data when you hear them again", Prefs::cacheMb,
        listOf("0" to "Off", "256" to "Up to 256 MB", "512" to "Up to 512 MB", "1024" to "Up to 1 GB"), onChange = apply,
    )
    action("Sleep timer", "Fades out and pauses", when {
        Rules.sleepAfterSong -> "After this song"
        Rules.sleepAt > 0 -> "On"
        else -> "Off"
    }) { sleepMenu() }
    action("Clear covers", "Pictures load again when they are needed") {
        Covers.clear()
        Core.notice = "Covers cleared"
    }
}

private fun LazyListScope.sound() {
    val apply = { Core.run { Core.sendEq() }; Unit }
    toggle("Equalizer", "Ten bands, applied in the app", Prefs::eqOn, apply)
    action("Preset", null, Prefs.eqPreset) {
        Core.run {
            val presets = (Core.ask("eqPresets") as JSONArray).each { json ->
                json.getString("name") to json.getJSONArray("bands").let { bands -> List(10) { bands.getDouble(it) } }
            }
            Nav.show(
                Overlay.Choice("Preset", presets.map { it.first to it.first }, Prefs.eqPreset) { name ->
                    Prefs.eqPreset = name
                    Prefs.eqBands = presets.first { it.first == name }.second
                    Prefs.eqOn = true
                    apply()
                },
            )
        }
    }
    toggle("Mono", "Both channels from every speaker", Prefs::mono, apply)
    heading("Bands: left and right change the focused one")
    EQ_BANDS.forEachIndexed { index, band ->
        item(key = "band$index") {
            Slider("$band Hz", Prefs.eqBands[index].toInt(), -12..12, { "%+d dB".format(it) }) { value ->
                Prefs.eqBands = Prefs.eqBands.toMutableList().also { it[index] = value.toDouble() }
                Prefs.eqPreset = "Custom"
                Prefs.eqOn = true
                apply()
            }
        }
    }
}

/** A value that left and right change. */
@Composable
private fun Slider(name: String, value: Int, range: IntRange, show: (Int) -> String, onChange: (Int) -> Unit) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    Row(
        Modifier
            .fillMaxWidth()
            .remote(
                "slide:$name", onFocus = { focused = it },
                onKey = {
                    val way = when (it.keyCode) {
                        KeyEvent.KEYCODE_DPAD_LEFT -> -1
                        KeyEvent.KEYCODE_DPAD_RIGHT -> 1
                        else -> 0
                    }
                    val next = (value + way).coerceIn(range)
                    if (way != 0 && it.action == KeyEvent.ACTION_DOWN && next != value) onChange(next)
                    way != 0
                },
            ) { onChange(0) }
            .semantics { stateDescription = show(value) }
            .highlight(focused, Sizes.panel, 1.01f)
            .clip(Sizes.panel)
            .background(if (focused) palette.raised else palette.surface)
            .padding(horizontal = 16.dp, vertical = 9.dp),
        Arrangement.spacedBy(14.dp),
        Alignment.CenterVertically,
    ) {
        Label(name, Modifier.width(110.dp), 14.sp, weight = FontWeight.SemiBold)
        Box(Modifier.weight(1f).height(5.dp).clip(CircleShape).background(palette.muted.copy(alpha = .3f))) {
            val share = (value - range.first) / (range.last - range.first).toFloat()
            Box(Modifier.fillMaxHeight().fillMaxWidth(share).background(palette.accent))
        }
        Label(show(value), Modifier.width(66.dp), 13.sp, palette.muted)
    }
}

private fun LazyListScope.skip() {
    toggle("Skip explicit songs", null, Prefs::skipExplicit)
    toggle("Skip songs you keep skipping", "Three early skips, and more than twice as many skips as plays", Prefs::skipDisliked)
    action("Forget my skips", "${Prefs.habits.size} songs remembered on this TV") { Prefs.habits = emptyMap() }
    heading("Trash bin: never played on this TV")
    if (Prefs.trash.isEmpty()) {
        item(key = "empty") {
            Label(
                "Empty. Hold OK on a song or artist and choose “Never play”.",
                Modifier.padding(4.dp), 14.sp, LocalPalette.current.muted,
            )
        }
    }
    for ((uri, name) in Prefs.trash) {
        item(key = uri) {
            SettingRow(name, if (uri.startsWith("spotify:artist:")) "Artist" else "Song", "Take out") { Rules.restore(uri) }
        }
    }
}

private fun LazyListScope.account() {
    val session = Core.session
    item(key = "who") {
        Label(
            when {
                session.demo -> "Demo: made-up music, no account"
                session.connected -> "Connected as ${session.name}"
                else -> session.error ?: "Connecting to Spotify…"
            },
            Modifier.padding(4.dp), 15.sp, weight = FontWeight.SemiBold, lines = 2,
        )
    }
    action(
        "Client ID", if (session.web) "Search and Home recommendations are on" else "Turns on search and Home recommendations",
        if (session.web) "Change" else "Add",
    ) { Nav.push(Route.Setup) }
    if (session.web && !session.demo) action("Remove the Client ID", null) { Core.run { Core.ask("signOutWeb") } }
    action("Sign out of this TV", "Removes your Spotify sign-in from this device") {
        Nav.show(
            Overlay.Choice("Sign out?", listOf("no" to "Stay signed in", "yes" to "Sign out"), "no") {
                if (it == "yes") {
                    Core.run {
                        Core.ask("signOut")
                        forget()
                        Nav.tab(Route.Home)
                    }
                }
            },
        )
    }
    item(key = "about") {
        Label(
            "Spotifast for TV ${BuildConfig.VERSION_NAME}. An independent, MIT-licensed client, not affiliated with Spotify.",
            Modifier.padding(4.dp), 12.sp, LocalPalette.current.muted, lines = 3,
        )
    }
}
