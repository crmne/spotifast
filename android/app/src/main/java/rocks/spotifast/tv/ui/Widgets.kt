package rocks.spotifast.tv.ui

import android.graphics.Bitmap
import android.view.KeyEvent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.focusRestorer
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.core.Item

/**
 * Remembers where the remote was on one screen, so coming back to it, or
 * closing a menu over it, lands on the same card.
 */
class FocusMemory {
    var last: String? = null
    /** Waiting for a control to take the focus. */
    var claim = true
    var round by mutableIntStateOf(0)
        private set

    fun restore() {
        claim = true
        round++
    }
}

val LocalFocus = staticCompositionLocalOf { FocusMemory() }

private val SELECT = setOf(
    KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER, KeyEvent.KEYCODE_BUTTON_A,
)

/**
 * A control for the remote: OK presses it, holding OK or the menu button
 * opens [onLong]. [key] names it within its screen; [first] takes the focus
 * when the screen opens.
 */
fun Modifier.remote(
    key: String,
    first: Boolean = false,
    onFocus: (Boolean) -> Unit = {},
    onLong: (() -> Unit)? = null,
    onKey: (KeyEvent) -> Boolean = { false },
    onClick: () -> Unit,
): Modifier = composed {
    val memory = LocalFocus.current
    val requester = remember { FocusRequester() }
    val click by rememberUpdatedState(onClick)
    val long by rememberUpdatedState(onLong)
    var pressed by remember { mutableStateOf(false) }
    LaunchedEffect(memory, memory.round, first) {
        if (memory.claim && (memory.last == key || (memory.last == null && first))) {
            // Lazy lists place a row a frame after composing it.
            withFrameNanos {}
            if (memory.claim && requester.requestFocus()) memory.claim = false
        }
    }
    focusRequester(requester)
        .onFocusChanged {
            if (it.isFocused) {
                memory.last = key
                memory.claim = false
            } else {
                pressed = false
            }
            onFocus(it.isFocused)
        }
        .onKeyEvent { compose ->
            val event = compose.nativeKeyEvent
            val down = event.action == KeyEvent.ACTION_DOWN
            when {
                onKey(event) -> true
                event.keyCode in SELECT && down -> {
                    if (event.repeatCount == 0) {
                        pressed = true
                    } else if (pressed && long != null && (event.isLongPress || event.eventTime - event.downTime > 450)) {
                        pressed = false
                        long?.invoke()
                    }
                    true
                }
                event.keyCode in SELECT -> {
                    // A press that began elsewhere, such as the one that
                    // opened this menu, is not a click here.
                    if (pressed) {
                        pressed = false
                        click()
                    }
                    true
                }
                event.keyCode == KeyEvent.KEYCODE_MENU && long != null -> {
                    if (!down) long?.invoke()
                    true
                }
                else -> false
            }
        }
        .focusable()
        .pointerInput(Unit) {
            detectTapGestures(onLongPress = { long?.invoke() }, onTap = { click() })
        }
        .semantics(mergeDescendants = true) {
            role = Role.Button
            onClick { click(); true }
            if (long != null) onLongClick { long?.invoke(); true }
        }
}

/** The white outline and slight growth of the focused control. */
@Composable
fun Modifier.highlight(focused: Boolean, shape: Shape, grow: Float = 1.04f): Modifier {
    val scale by animateFloatAsState(
        if (focused && Prefs.animations) grow else 1f,
        if (Prefs.animations) tween(120) else snap(),
        label = "focus",
    )
    return graphicsLayer { scaleX = scale; scaleY = scale }
        .then(if (focused) Modifier.border(2.5.dp, LocalPalette.current.text, shape) else Modifier)
}

@Composable
fun Label(
    text: String,
    modifier: Modifier = Modifier,
    size: TextUnit = 14.sp,
    color: Color = LocalPalette.current.text,
    weight: FontWeight = FontWeight.Normal,
    lines: Int = 1,
    align: TextAlign = TextAlign.Start,
) = BasicText(
    text,
    modifier,
    TextStyle(color = color, fontSize = size, fontWeight = weight, textAlign = align, lineHeight = size * 1.25f),
    maxLines = lines,
    overflow = TextOverflow.Ellipsis,
)

@Composable
fun Glyph(icon: ImageVector, size: Dp = 18.dp, tint: Color = LocalPalette.current.text, modifier: Modifier = Modifier) =
    Image(rememberVectorPainter(icon), null, modifier.size(size), colorFilter = ColorFilter.tint(tint))

/** Loads a cover, keeping the last one until the next arrives. */
@Composable
fun rememberCover(url: String?, size: Dp): Bitmap? {
    val pixels = with(LocalDensity.current) { size.roundToPx() }
    var bitmap by remember(url) { mutableStateOf(Covers.cached(url, pixels)) }
    LaunchedEffect(url, pixels) { if (bitmap == null && url != null) bitmap = Covers.load(url, pixels) }
    return bitmap
}

@Composable
fun Cover(item: Item?, size: Dp, modifier: Modifier = Modifier, large: Boolean = false, shape: Shape = coverShape(item, size)) {
    val palette = LocalPalette.current
    val bitmap = rememberCover(if (large) item?.imageLarge ?: item?.image else item?.image, size)
    Box(modifier.size(size).clip(shape).background(palette.raised), Alignment.Center) {
        if (bitmap != null) {
            Image(remember(bitmap) { bitmap.asImageBitmap() }, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        } else if (item?.uri?.endsWith(":collection") == true) {
            Box(Modifier.fillMaxSize().background(LIKED_COVER), Alignment.Center) { Glyph(Icons.HeartFilled, size / 2.6f, Color.White) }
        } else {
            Glyph(Icons.Music, size / 3, palette.muted)
        }
    }
}

private val LIKED_COVER = Brush.linearGradient(listOf(Color(0xFF4A2BD8), Color(0xFFA9DCCB)))

fun coverShape(item: Item?, size: Dp): Shape = if (item?.kind == "artist") CircleShape else Sizes.corner(size)

/** A cover with its name below, for rows and grids. */
@Composable
fun Card(
    item: Item,
    key: String,
    first: Boolean = false,
    size: Dp = Sizes.card,
    onFocus: () -> Unit = {},
    onLong: () -> Unit,
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    val centered = if (item.kind == "artist") TextAlign.Center else TextAlign.Start
    Column(
        Modifier.width(size).remote(key, first, { focused = it; if (it) onFocus() }, onLong, onClick = onClick),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Cover(item, size, Modifier.highlight(focused, coverShape(item, size)))
        Spacer(Modifier.height(2.dp))
        Label(item.title, Modifier.fillMaxWidth(), 13.sp, weight = FontWeight.SemiBold, align = centered)
        Label(item.subtitle, Modifier.fillMaxWidth(), 11.sp, palette.muted, align = centered)
    }
}

/** Scrolls so the focused control rests at [share] of the way in, with what comes next in view. */
@OptIn(ExperimentalFoundationApi::class)
class Pivot(private val share: Float) : BringIntoViewSpec {
    override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float): Float =
        offset - (containerSize * share).coerceAtMost((containerSize - size).coerceAtLeast(0f))
}

/** A titled row of cards that remembers its place while the focus is elsewhere. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun CardRow(
    title: String,
    id: String,
    items: List<Item>,
    firstRow: Boolean = false,
    onFocus: (Item) -> Unit = {},
    onLong: (Item) -> Unit,
    onClick: (Item) -> Unit,
) {
    Column(Modifier.padding(top = 14.dp)) {
        Label(title, Modifier.padding(horizontal = Sizes.side), 17.sp, weight = FontWeight.Bold)
        CompositionLocalProvider(LocalBringIntoViewSpec provides remember { Pivot(.3f) }) {
            LazyRow(
                Modifier.fillMaxWidth().focusRestorer().focusGroup(),
                contentPadding = PaddingValues(horizontal = Sizes.side, vertical = 9.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                itemsIndexed(items, key = { index, item -> "$index:${item.uri}" }) { index, item ->
                    Card(
                        item, "$id:$index:${item.uri}", firstRow && index == 0,
                        onFocus = { onFocus(item) }, onLong = { onLong(item) }, onClick = { onClick(item) },
                    )
                }
            }
        }
    }
}

/** A pill button. */
@Composable
fun Pill(
    text: String,
    icon: ImageVector? = null,
    key: String = text,
    first: Boolean = false,
    strong: Boolean = false,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    val ink = when {
        focused -> palette.background
        strong -> palette.onAccent
        else -> palette.text
    }
    Row(
        modifier
            .remote(key, first, { focused = it }, onClick = onClick)
            .clip(CircleShape)
            .background(if (focused) palette.text else if (strong) palette.accent else palette.raised)
            .padding(horizontal = 18.dp, vertical = 9.dp),
        Arrangement.spacedBy(8.dp),
        Alignment.CenterVertically,
    ) {
        if (icon != null) Glyph(icon, 16.dp, ink)
        Label(text, size = 14.sp, color = ink, weight = FontWeight.SemiBold)
    }
}

/** A round icon button, named for screen readers; [on] shows an active mode. */
@Composable
fun IconButton(
    icon: ImageVector,
    name: String,
    on: Boolean = false,
    size: Dp = 36.dp,
    first: Boolean = false,
    filled: Boolean = false,
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    Box(
        Modifier
            .remote(name, first, { focused = it }, onClick = onClick)
            .semantics { contentDescription = name }
            .highlight(focused, CircleShape, 1.1f)
            .size(size)
            .clip(CircleShape)
            .background(if (filled) palette.text else if (focused) palette.text.copy(alpha = .16f) else Color.Transparent),
        Alignment.Center,
    ) {
        Glyph(icon, size * .48f, if (filled) palette.background else if (on) palette.accent else palette.text)
        if (on) Box(Modifier.align(Alignment.BottomCenter).padding(bottom = 4.dp).size(3.dp).clip(CircleShape).background(palette.accent))
    }
}

/** One song in a list. */
@Composable
fun SongRow(
    item: Item,
    key: String,
    number: Int? = null,
    first: Boolean = false,
    playing: Boolean = false,
    showCover: Boolean = true,
    onLong: () -> Unit,
    onClick: () -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val palette = LocalPalette.current
    val faint = if (item.playable) 1f else .45f
    Row(
        Modifier
            .fillMaxWidth()
            .remote(key, first, { focused = it }, onLong, onClick = onClick)
            .highlight(focused, Sizes.panel, 1.01f)
            .clip(Sizes.panel)
            .background(if (focused) palette.raised else Color.Transparent)
            .graphicsLayer { alpha = faint }
            .padding(horizontal = 12.dp, vertical = 6.dp),
        Arrangement.spacedBy(12.dp),
        Alignment.CenterVertically,
    ) {
        if (number != null) {
            Box(Modifier.width(30.dp), Alignment.CenterEnd) {
                if (playing) Glyph(Icons.AudioLines, 16.dp, palette.accent) else Label("$number", size = 13.sp, color = palette.muted)
            }
        }
        if (showCover) Cover(item, 38.dp)
        Column(Modifier.weight(1f)) {
            Label(item.title, size = 15.sp, color = if (playing) palette.accent else palette.text, weight = FontWeight.Medium)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (item.explicit) {
                    Label(
                        "E", Modifier.background(palette.muted, Sizes.corner(8.dp)).padding(horizontal = 4.dp),
                        9.sp, palette.background, FontWeight.Bold,
                    )
                }
                Label(item.subtitle, size = 12.sp, color = palette.muted)
            }
        }
        if (focused) Label("Hold OK for more", size = 11.sp, color = palette.muted)
        if (item.durationMs > 0) Label(time(item.durationMs), size = 13.sp, color = palette.muted)
    }
}

fun time(ms: Int): String {
    val seconds = ms / 1000
    val hours = seconds / 3600
    return if (hours > 0) {
        "%d:%02d:%02d".format(hours, seconds / 60 % 60, seconds % 60)
    } else {
        "%d:%02d".format(seconds / 60, seconds % 60)
    }
}

/** Something to say in the middle of an otherwise empty screen. */
@Composable
fun Message(
    title: String,
    detail: String? = null,
    action: String? = null,
    modifier: Modifier = Modifier.fillMaxSize(),
    onAction: () -> Unit = {},
) = Column(modifier, Arrangement.Center, Alignment.CenterHorizontally) {
    Label(title, size = 20.sp, weight = FontWeight.Bold, lines = 2, align = TextAlign.Center)
    if (detail != null) {
        Spacer(Modifier.height(8.dp))
        Label(detail, Modifier.widthIn(max = 460.dp), 14.sp, LocalPalette.current.muted, lines = 5, align = TextAlign.Center)
    }
    if (action != null) {
        Spacer(Modifier.height(18.dp))
        Pill(action, first = true, strong = true, onClick = onAction)
    }
}

/** Three dots that breathe while something loads. */
@Composable
fun Busy(modifier: Modifier = Modifier.fillMaxSize()) = Box(modifier, Alignment.Center) {
    var shown by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) {
        while (true) {
            kotlinx.coroutines.delay(280)
            shown = (shown + 1) % 4
        }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        repeat(3) {
            val palette = LocalPalette.current
            Box(Modifier.size(9.dp).clip(CircleShape).background(if (it < shown) palette.accent else palette.raised))
        }
    }
}

@Composable
fun Centered(content: @Composable BoxScope.() -> Unit) = Box(Modifier.fillMaxSize(), Alignment.Center, content = content)
