package rocks.spotifast.tv.ui

import android.os.SystemClock
import android.view.KeyEvent
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.Rules
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.CoreError
import rocks.spotifast.tv.core.Item
import rocks.spotifast.tv.core.Lyrics
import rocks.spotifast.tv.core.Native
import rocks.spotifast.tv.core.QueueRow

private const val HIDE_AFTER_MS = 6_000L
/** How long the lyrics take from one line to the next. */
private const val MOVE_MS = 420

/** The playing position, moved on a few times a second. */
@Composable
fun position(every: Long = 250): Int {
    var now by remember { mutableIntStateOf(Core.player.position) }
    LaunchedEffect(Core.player) {
        while (true) {
            now = Core.player.position
            if (!Core.player.playing) break
            delay(every)
        }
    }
    return now
}

@Composable
fun PlayerScreen() {
    val player = Core.player
    val track = player.track
    if (track == null) {
        Message("Nothing is playing", "Choose something here, or pick this TV in Spotify on your phone.", "Back to Home") {
            Nav.back()
        }
        return
    }
    // Names the album and artists, which the engine's own state leaves out.
    var details by remember { mutableStateOf<Item?>(null) }
    LaunchedEffect(track.uri) { details = try { Core.details(track.uri) } catch (_: CoreError) { null } }
    val song = details?.takeIf { it.uri == track.uri } ?: track
    var panel by rememberSaveable { mutableStateOf("") }
    var awake by remember { mutableStateOf(!Nav.ambient) }
    var touched by remember { mutableLongStateOf(SystemClock.elapsedRealtime()) }
    val hides = Prefs.hideControls || Nav.ambient
    LaunchedEffect(touched, player.playing, hides, panel, Nav.overlay) {
        if (!hides || !player.playing || panel == "queue" || Nav.overlay != null) {
            awake = true
            return@LaunchedEffect
        }
        delay(HIDE_AFTER_MS)
        awake = false
    }
    // While the controls are away the screen itself holds the focus, so the
    // next press still arrives somewhere.
    val resting = remember { FocusRequester() }
    val focus = LocalFocus.current
    LaunchedEffect(awake) {
        if (awake) {
            focus.restore()
        } else {
            val last = focus.last
            resting.requestFocus()
            focus.last = last
        }
    }
    val dim by animateFloatAsState(if (Prefs.ambientDim && !awake) .62f else 0f, tween(900), label = "dim")
    Box(
        Modifier.fillMaxSize().onPreviewKeyEvent {
            val event = it.nativeKeyEvent
            val navigates = event.keyCode in KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_CENTER ||
                event.keyCode == KeyEvent.KEYCODE_ENTER
            touched = SystemClock.elapsedRealtime()
            Nav.ambient = false
            // The press that brings the controls back does nothing else.
            val wakes = !awake && navigates
            if (wakes && event.action == KeyEvent.ACTION_UP) awake = true
            wakes
        }.focusRequester(resting).focusable(!awake),
    ) {
        PlayerBackdrop(track)
        Drift(!awake) {
            when {
                panel == "lyrics" -> LyricsView(song, awake)
                Prefs.layout == "cover" || Prefs.layout == "vinyl" -> BigCover(song, awake)
                Prefs.layout == "minimal" -> Minimal(song, awake)
                else -> Classic(song, awake)
            }
            if (Prefs.clock || (!awake && Prefs.layout != "minimal")) {
                Box(Modifier.align(Alignment.TopEnd).padding(top = Sizes.top, end = Sizes.side)) { Clock(20) }
            }
        }
        if (awake) Controls(song, panel) { panel = if (panel == it) "" else it }
        if (panel == "queue") QueuePanel(track) { panel = "" }
        if (dim > 0f) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = dim)))
    }
}

/** Moves a resting picture slowly, so nothing burns into an OLED screen. */
@Composable
private fun Drift(on: Boolean, content: @Composable BoxScope.() -> Unit) {
    var step by remember { mutableIntStateOf(0) }
    LaunchedEffect(on) {
        step = 0
        while (on) {
            delay(45_000)
            step++
        }
    }
    val spec = if (Prefs.animations) tween<Dp>(3_000) else snap()
    val x by animateDpAsState(listOf(0, 9, 14, 5, -6, -12, -4)[step % 7].dp, spec, label = "x")
    val y by animateDpAsState(listOf(0, -6, 4, 9, 5, -4, -9)[step % 7].dp, spec, label = "y")
    Box(Modifier.fillMaxSize().offset(x, y), content = content)
}

@Composable
private fun PlayerBackdrop(track: Item) {
    val palette = LocalPalette.current
    Box(Modifier.fillMaxSize().background(palette.background)) {
        when (Prefs.playerBackdrop) {
            "art" -> {
                val bitmap = rememberCover(track.imageLarge ?: track.image, 640.dp) ?: return@Box
                Image(remember(bitmap) { bitmap.asImageBitmap() }, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
                Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = .45f)))
                Box(Modifier.fillMaxSize().background(Brush.verticalGradient(.3f to Color.Transparent, 1f to Color.Black.copy(alpha = .9f))))
            }
            "blur" -> Blurred(track, .45f)
            "gradient" -> coverTint(track.image)?.let { tint ->
                Box(
                    Modifier.fillMaxSize().background(
                        Brush.verticalGradient(listOf(lerp(Color.Black, tint, .65f), palette.background)),
                    ),
                )
            }
            "black" -> Box(Modifier.fillMaxSize().background(Color.Black))
        }
    }
}

/** Room the controls take at the bottom, given back while they are hidden. */
@Composable
private fun bottomRoom(awake: Boolean): Dp {
    val room by animateDpAsState(
        if (awake) 112.dp + Sizes.top else Sizes.top + 8.dp,
        if (Prefs.animations) tween(350) else snap(), label = "room",
    )
    return room
}

@Composable
private fun Classic(song: Item, awake: Boolean) {
    Column(
        Modifier.fillMaxSize().padding(start = Sizes.side, end = Sizes.side, bottom = bottomRoom(awake)),
        Arrangement.Bottom,
    ) {
        Visualizer(Modifier.fillMaxWidth().height(90.dp).padding(bottom = 16.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(20.dp), verticalAlignment = Alignment.CenterVertically) {
            Cover(song, 96.dp, large = true)
            Names(song, 36)
        }
        if (!awake) Slim(Modifier.padding(top = 14.dp))
    }
}

@Composable
private fun Names(song: Item, size: Int, align: TextAlign = TextAlign.Start) = Column(
    horizontalAlignment = if (align == TextAlign.Center) Alignment.CenterHorizontally else Alignment.Start,
) {
    Label(song.title, size = size.sp, weight = FontWeight.Bold, lines = 2, align = align)
    Spacer(Modifier.height(4.dp))
    Label(song.subtitle, size = 17.sp, color = LocalPalette.current.muted, align = align)
    Loop()
}

@Composable
private fun Loop() {
    val from = Rules.loopFrom ?: return
    val to = Rules.loopTo
    Label(
        if (to == null) "Loop from ${time(from)}…" else "Looping ${time(from)} to ${time(to)}",
        Modifier.padding(top = 4.dp), 12.sp, LocalPalette.current.accent, FontWeight.SemiBold,
    )
}

@Composable
private fun BigCover(song: Item, awake: Boolean) {
    Row(
        Modifier.fillMaxSize().padding(start = Sizes.side + 20.dp, end = Sizes.side + 20.dp, top = Sizes.top, bottom = bottomRoom(awake)),
        Arrangement.spacedBy(44.dp),
        Alignment.CenterVertically,
    ) {
        if (Prefs.layout == "vinyl") Vinyl(song, 320.dp) else Cover(song, 320.dp, large = true)
        Column(Modifier.weight(1f)) {
            Names(song, 38)
            song.album?.name?.takeIf { it.isNotEmpty() }?.let {
                Label(it, Modifier.padding(top = 4.dp), 14.sp, LocalPalette.current.muted)
            }
            Visualizer(Modifier.fillMaxWidth().height(90.dp).padding(top = 20.dp))
            if (!awake) Slim(Modifier.padding(top = 18.dp))
        }
    }
}

/** The cover as the label of a record, turning while the song plays. */
@Composable
private fun Vinyl(song: Item, size: Dp) {
    val turning = Core.player.playing && Prefs.animations
    val angle = if (turning) {
        rememberInfiniteTransition(label = "vinyl").animateFloat(
            0f, 360f, infiniteRepeatable(tween(9_000, easing = LinearEasing), RepeatMode.Restart), label = "angle",
        )
    } else {
        null
    }
    Box(Modifier.size(size).graphicsLayer { rotationZ = angle?.value ?: 0f }, Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val radius = this.size.minDimension / 2
            drawCircle(Color(0xFF0B0B0B))
            for (groove in 0..9) drawCircle(Color.White.copy(alpha = .05f), radius * (.66f + groove * .033f), style = Stroke(1.5f))
            drawArc(Color.White.copy(alpha = .06f), 20f, 34f, true)
            drawArc(Color.White.copy(alpha = .06f), 200f, 34f, true)
        }
        Cover(song, size * .6f, large = true, shape = CircleShape)
        Box(Modifier.size(size * .05f).clip(CircleShape).background(Color(0xFF0B0B0B)))
    }
}

@Composable
private fun Minimal(song: Item, awake: Boolean) {
    Column(
        Modifier.fillMaxSize().padding(start = Sizes.side * 2, end = Sizes.side * 2, top = Sizes.top, bottom = bottomRoom(awake)),
        Arrangement.Center,
        Alignment.CenterHorizontally,
    ) {
        Clock(64)
        Spacer(Modifier.height(26.dp))
        Names(song, 26, TextAlign.Center)
        Visualizer(Modifier.fillMaxWidth(.6f).height(80.dp).padding(top = 22.dp))
    }
}

/** A thin line of progress for when the controls are away. */
@Composable
private fun Slim(modifier: Modifier) {
    val length = Core.player.track?.durationMs?.coerceAtLeast(1) ?: return
    val done = position(1_000) / length.toFloat()
    val palette = LocalPalette.current
    Box(modifier.fillMaxWidth().height(3.dp).clip(CircleShape).background(palette.text.copy(alpha = .2f))) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(done.coerceIn(0f, 1f)).background(palette.text.copy(alpha = .8f)))
    }
}

@Composable
private fun Controls(song: Item, panel: String, onPanel: (String) -> Unit) {
    val player = Core.player
    var saved by remember(song.uri) { mutableStateOf(false) }
    LaunchedEffect(song.uri) { saved = try { Core.isSaved(song.uri) } catch (_: CoreError) { false } }
    Column(
        Modifier.fillMaxSize().padding(start = Sizes.side, end = Sizes.side, bottom = Sizes.top),
        Arrangement.Bottom,
    ) {
        Progress()
        Spacer(Modifier.height(10.dp))
        Box(Modifier.fillMaxWidth().height(52.dp)) {
            Row(Modifier.align(Alignment.CenterStart).focusGroup(), Arrangement.spacedBy(6.dp)) {
                IconButton(if (saved) Icons.HeartFilled else Icons.Heart, "Like", on = saved) {
                    saved = !saved
                    val wanted = saved
                    Core.run {
                        try {
                            Core.save(song.uri, wanted)
                        } catch (error: CoreError) {
                            saved = !wanted
                            throw error
                        }
                    }
                }
                IconButton(Icons.More, "More") { Nav.show(Overlay.Menu(song)) }
            }
            Row(
                Modifier
                    .align(Alignment.Center)
                    .clip(RoundedCornerShape(12.dp))
                    .background(Color.Black.copy(alpha = .45f))
                    .padding(horizontal = 14.dp, vertical = 5.dp)
                    .focusGroup(),
                Arrangement.spacedBy(9.dp),
                Alignment.CenterVertically,
            ) {
                IconButton(Icons.Shuffle, "Shuffle", on = player.shuffle) { Core.setShuffle(!player.shuffle) }
                IconButton(Icons.SkipBack, "Previous") { Core.previous() }
                IconButton(
                    if (player.playing) Icons.Pause else Icons.Play, if (player.playing) "Pause" else "Play",
                    size = 42.dp, first = true, filled = true,
                ) { Core.toggle() }
                IconButton(Icons.SkipForward, "Next") { Core.next() }
                IconButton(
                    if (player.repeat == "track") Icons.RepeatOne else Icons.Repeat, "Repeat", on = player.repeat != "off",
                ) { Core.cycleRepeat() }
            }
            Row(Modifier.align(Alignment.CenterEnd).focusGroup(), Arrangement.spacedBy(6.dp)) {
                IconButton(Icons.ListMusic, "Queue", on = panel == "queue") { onPanel("queue") }
                IconButton(Icons.Mic, "Lyrics", on = panel == "lyrics") { onPanel("lyrics") }
                IconButton(Icons.Timer, "Sleep timer", on = Rules.sleepAt > 0 || Rules.sleepAfterSong) { sleepMenu() }
                IconButton(Icons.Section, "Loop a section", on = Rules.loopFrom != null) { Rules.markLoop() }
                IconButton(Icons.Moon, "Dim when resting", on = Prefs.ambientDim) {
                    Prefs.ambientDim = !Prefs.ambientDim
                    Core.notice = if (Prefs.ambientDim) "The screen dims when the controls hide" else "Dimming is off"
                }
            }
        }
    }
    if (player.loading) {
        // A long wait is Spotify's, and it passes: better said than guessed at.
        var throttled by remember { mutableStateOf(false) }
        LaunchedEffect(song.uri) {
            throttled = false
            while (true) {
                delay(2_000)
                throttled = try { Core.throttled() } catch (_: CoreError) { false }
            }
        }
        Row(
            Modifier.fillMaxSize().padding(top = Sizes.top, start = Sizes.side),
            Arrangement.spacedBy(14.dp), Alignment.Top,
        ) {
            Busy(Modifier.height(18.dp))
            if (throttled) Label("Spotify is slowing down song changes. This one starts in a few seconds.", size = 13.sp)
        }
    }
}

fun sleepMenu() {
    val left = (Rules.sleepAt - SystemClock.elapsedRealtime()) / 60_000
    val running = Rules.sleepAt > 0 || Rules.sleepAfterSong
    Nav.show(
        Overlay.Choice(
            if (Rules.sleepAt > 0) "Sleep timer: ${left + 1} min left" else "Sleep timer",
            buildList {
                if (running) add("off" to "Turn off")
                add("song" to "After this song")
                for (minutes in listOf(5, 15, 30, 45, 60, 90, 120)) add("$minutes" to "$minutes minutes")
            },
            if (Rules.sleepAfterSong) "song" else "",
        ) {
            when (it) {
                "off" -> Rules.cancelSleep()
                "song" -> Rules.sleepAfterThisSong()
                else -> Rules.sleepIn(it.toInt())
            }
        },
    )
}

/** The seek bar: left and right move ten seconds, faster while held. */
@Composable
private fun Progress() {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    val length = (Core.player.track?.durationMs ?: 0).coerceAtLeast(1)
    val at = position()
    Column {
        Box(
            Modifier
                .fillMaxWidth()
                .remote(
                    "progress",
                    onFocus = { focused = it },
                    onKey = {
                        val way = when (it.keyCode) {
                            KeyEvent.KEYCODE_DPAD_LEFT -> -1
                            KeyEvent.KEYCODE_DPAD_RIGHT -> 1
                            else -> 0
                        }
                        // Repeats come twenty times a second; every fourth seeks.
                        if (way != 0 && it.action == KeyEvent.ACTION_DOWN && it.repeatCount % 4 == 0) {
                            Core.seekBy(way * if (it.repeatCount > 20) 30_000 else 10_000)
                        }
                        way != 0
                    },
                ) { Core.toggle() }
                .padding(vertical = 6.dp),
        ) {
            Canvas(Modifier.fillMaxWidth().height(if (focused) 8.dp else 4.dp)) {
                val middle = size.height / 2
                val done = size.width * (at / length.toFloat()).coerceIn(0f, 1f)
                fun line(from: Float, to: Float, color: Color) =
                    drawLine(color, Offset(from, middle), Offset(to, middle), size.height, StrokeCap.Round)
                line(0f, size.width, palette.text.copy(alpha = .22f))
                line(0f, done, if (focused) palette.accent else palette.text)
                val from = Rules.loopFrom
                if (from != null) {
                    line(size.width * from / length, size.width * (Rules.loopTo ?: at) / length, palette.accent)
                }
                if (focused) drawCircle(palette.text, size.height, Offset(done, middle))
            }
        }
        Row {
            Label(time(at), size = 12.sp, color = palette.muted)
            Spacer(Modifier.weight(1f))
            Label(time(length), size = 12.sp, color = palette.muted)
        }
    }
}

@Composable
private fun QueuePanel(track: Item, onClose: () -> Unit) {
    var rows by remember { mutableStateOf<List<QueueRow>?>(null) }
    var removed by remember { mutableStateOf(false) }
    val focus = LocalFocus.current
    LaunchedEffect(Core.queueVersion, track.uri) {
        // Connect reports one change in several steps.
        if (rows != null) delay(300)
        rows = try { Core.queue() } catch (_: CoreError) { rows ?: emptyList() }
        // On to the song that moved up into the removed one's place.
        if (removed) focus.restore()
        removed = false
    }
    Box(Modifier.fillMaxSize(), Alignment.TopEnd) {
        Column(
            Modifier
                .fillMaxHeight()
                .width(344.dp)
                // Above the controls, which stay in reach.
                .padding(bottom = 118.dp)
                .background(Color.Black.copy(alpha = .72f))
                .padding(start = 18.dp, end = Sizes.side * .5f, top = Sizes.top)
                .focusGroup(),
        ) {
            Label("Now playing", size = 14.sp, weight = FontWeight.Bold)
            Row(Modifier.padding(12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Cover(track, 38.dp)
                Column {
                    Label(track.title, size = 15.sp, color = LocalPalette.current.accent, weight = FontWeight.Medium)
                    Label(track.subtitle, size = 12.sp, color = LocalPalette.current.muted)
                }
            }
            Label("Next up", size = 14.sp, weight = FontWeight.Bold)
            val next = rows
            when {
                next == null -> Busy()
                next.isEmpty() -> Label("The queue is empty.", Modifier.padding(top = 12.dp), 13.sp, LocalPalette.current.muted)
                else -> LazyColumn {
                    itemsIndexed(next, key = { index, row -> "$index:${row.item.uri}" }) { index, row ->
                        SongRow(
                            row.item, "queue:$index", onLong = {
                                Nav.show(
                                    Overlay.Choice(
                                        row.item.title,
                                        listOf("remove" to "Remove from the queue", "menu" to "More…"), "",
                                    ) {
                                        if (it == "remove") {
                                            removed = true
                                            Core.unqueue(row)
                                        } else {
                                            Nav.show(Overlay.Menu(row.item))
                                        }
                                    },
                                )
                            },
                        ) {
                            Core.play(null, next.drop(index).map { it.item })
                            onClose()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun LyricsView(song: Item, awake: Boolean) {
    val loaded = load("lyrics:${song.uri}") {
        Core.lyrics(song) ?: Lyrics(emptyList(), synced = false, instrumental = false, source = "")
    }
    val lyrics = loaded.value
    Column(Modifier.fillMaxSize().padding(start = Sizes.side, end = Sizes.side, top = Sizes.top)) {
        Row(Modifier.height(48.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Cover(song, 48.dp)
            Column(Modifier.width(560.dp)) {
                Label(song.title, size = 17.sp, weight = FontWeight.Bold)
                Label(song.subtitle, size = 13.sp, color = LocalPalette.current.muted)
            }
        }
        Box(Modifier.weight(1f).padding(top = 10.dp, bottom = bottomRoom(awake))) {
            when {
                loaded.error != null -> Message("The lyrics didn't load", loaded.error)
                lyrics == null -> Busy()
                lyrics.instrumental -> Message("This one is instrumental")
                lyrics.lines.isEmpty() -> Message("No lyrics for this song")
                else -> LyricLines(lyrics)
            }
        }
    }
}

/**
 * Follows the song on the display's own frame clock, so a line changes on the
 * frame it is sung and every move is drawn at the screen's full rate. The
 * clock is read only to find the line: between changes nothing recomposes,
 * and brightness and size are applied while drawing, without a new layout.
 */
@Composable
private fun LyricLines(lyrics: Lyrics) {
    val list = rememberLazyListState()
    val palette = LocalPalette.current
    val size = (25 * Sizes.scaleOf(Prefs.lyricsSize)).sp
    val clock = remember { mutableIntStateOf(Core.player.position + Prefs.lyricsOffset) }
    LaunchedEffect(Unit) {
        while (true) withFrameNanos { clock.intValue = Core.player.position + Prefs.lyricsOffset }
    }
    val line by remember(lyrics) { derivedStateOf { lyrics.lineAt(clock.intValue) } }
    LaunchedEffect(line, lyrics) {
        if (!lyrics.synced || line < 0) return@LaunchedEffect
        // The sung line rests a little above the middle.
        val view = list.layoutInfo
        val shown = view.visibleItemsInfo.firstOrNull { it.index == line }
        val rest = view.viewportSize.height * .36f
        if (shown != null && Prefs.animations) {
            list.animateScrollBy(shown.offset + shown.size / 2f - rest, tween(MOVE_MS, easing = FastOutSlowInEasing))
        } else {
            list.scrollToItem(line, -rest.toInt())
        }
    }
    if (!lyrics.synced) {
        // Without times, the words move with the song as a whole.
        val guess by remember(lyrics) {
            derivedStateOf {
                val length = (Core.player.track?.durationMs ?: 1).coerceAtLeast(1)
                (lyrics.lines.size.toLong() * clock.intValue / length).toInt() - 3
            }
        }
        LaunchedEffect(guess) { if (guess >= 0) list.animateScrollToItem(guess.coerceAtMost(lyrics.lines.lastIndex)) }
    }
    LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(top = 20.dp, bottom = 220.dp), userScrollEnabled = false) {
        itemsIndexed(lyrics.lines) { index, words ->
            val sung = !lyrics.synced || index == line
            val move = if (Prefs.animations) tween<Float>(MOVE_MS, easing = FastOutSlowInEasing) else snap()
            val light = animateFloatAsState(if (sung) 1f else if (index < line) .5f else .3f, move, label = "light")
            val scale = animateFloatAsState(if (sung && lyrics.synced) 1.07f else 1f, move, label = "scale")
            Label(
                words.text,
                Modifier
                    .fillMaxWidth(.86f)
                    .padding(vertical = 7.dp)
                    .graphicsLayer {
                        alpha = light.value
                        scaleX = scale.value
                        scaleY = scale.value
                        transformOrigin = TransformOrigin(0f, .5f)
                    },
                size, palette.text, FontWeight.Bold, lines = 3,
            )
        }
        item { Label("Lyrics from ${lyrics.source}", Modifier.padding(top = 16.dp), 12.sp, palette.muted) }
    }
}

/** The sound as bars, mirrored bars or a wave, from the core's own analyser. */
@Composable
private fun Visualizer(modifier: Modifier) {
    val mode = Prefs.visualizer
    if (mode == "off") return
    val bars = remember { FloatArray(75) }
    var frame by remember { mutableIntStateOf(0) }
    LaunchedEffect(Core.player.playing) {
        // Thirty pictures a second is smooth enough and spares a stick's GPU.
        while (Native.spectrum(bars) || Core.player.playing) {
            frame++
            delay(33)
        }
        bars.fill(0f)
        frame++
    }
    val accent = LocalPalette.current.accent
    Canvas(modifier) {
        if (frame < 0) return@Canvas
        val count = 50
        val step = size.width / count
        // The top third holds little but hiss.
        fun level(index: Int) = bars[index].coerceIn(0f, 1f)
        if (mode == "wave") {
            val path = Path().apply {
                moveTo(0f, size.height)
                for (index in 0 until count) {
                    val x = step * index
                    val y = size.height * (1 - level(index) * .95f)
                    val before = size.height * (1 - level((index - 1).coerceAtLeast(0)) * .95f)
                    if (index == 0) lineTo(x, y) else quadraticTo(x - step, before, x - step / 2, (before + y) / 2)
                }
                lineTo(size.width, size.height)
                close()
            }
            drawPath(path, Brush.verticalGradient(listOf(accent, accent.copy(alpha = .1f))))
            return@Canvas
        }
        for (index in 0 until count) {
            val height = (size.height * level(index)).coerceAtLeast(2f)
            val top = if (mode == "mirror") (size.height - height) / 2 else size.height - height
            drawRect(accent, Offset(step * index, top), Size(step * .66f, height))
        }
    }
}
