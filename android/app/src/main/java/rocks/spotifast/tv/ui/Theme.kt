package rocks.spotifast.tv.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import rocks.spotifast.tv.Prefs
import rocks.spotifast.tv.core.Core

@Immutable
data class Palette(
    val name: String,
    val background: Color,
    val surface: Color,
    val raised: Color,
    val text: Color,
    val muted: Color,
    val accent: Color,
) {
    val onAccent get() = if (accent.luminance() > .3f) Color.Black else Color.White
}

private fun scheme(name: String, vararg rgb: Long): Palette {
    val (background, surface, raised, text, muted) = rgb.map { Color(it or 0xFF000000) }
    return Palette(name, background, surface, raised, text, muted, Color(rgb[5] or 0xFF000000))
}

/** Colour schemes by setting value, each from its project's own published palette. */
val SCHEMES = linkedMapOf(
    "spotifast" to scheme("Spotifast", 0x121212, 0x1E1E1E, 0x2E2E2E, 0xFFFFFF, 0xB3B3B3, 0x1ED760),
    "black" to scheme("Pure black", 0x000000, 0x121212, 0x242424, 0xFFFFFF, 0xA8A8A8, 0x1ED760),
    "mocha" to scheme("Catppuccin Mocha", 0x1E1E2E, 0x28283A, 0x45475A, 0xCDD6F4, 0xA6ADC8, 0xCBA6F7),
    "dracula" to scheme("Dracula", 0x282A36, 0x343746, 0x44475A, 0xF8F8F2, 0xBFC3D9, 0xBD93F9),
    "nord" to scheme("Nord", 0x2E3440, 0x3B4252, 0x4C566A, 0xECEFF4, 0xC8CFDB, 0x88C0D0),
    "gruvbox" to scheme("Gruvbox", 0x282828, 0x3C3836, 0x504945, 0xEBDBB2, 0xBDAE93, 0xFABD2F),
    "rosepine" to scheme("Rosé Pine", 0x191724, 0x26233A, 0x403D52, 0xE0DEF4, 0xA9A5C2, 0xEBBCBA),
    "tokyo" to scheme("Tokyo Night", 0x1A1B26, 0x24283B, 0x3B4261, 0xC0CAF5, 0xA9B1D6, 0x7AA2F7),
    "everforest" to scheme("Everforest", 0x2D353B, 0x3D484D, 0x4F585E, 0xD3C6AA, 0xA6B0A0, 0xA7C080),
    "solarized" to scheme("Solarized Dark", 0x002B36, 0x073642, 0x1A4B58, 0xEEE8D5, 0x9FB0B0, 0x2AA198),
    "ocean" to scheme("Ocean", 0x0F111A, 0x191D2E, 0x2A3050, 0xFFFFFF, 0xA8B0CC, 0xFF4151),
    "synth" to scheme("Synthwave", 0x1F1533, 0x2E2150, 0x483579, 0xFDF7FF, 0xBFAEDF, 0xFF7EDB),
)

val ACCENTS = linkedMapOf(
    "green" to Color(0xFF1ED760), "blue" to Color(0xFF4CA6FF), "teal" to Color(0xFF2DD4BF),
    "purple" to Color(0xFFB18CFF), "pink" to Color(0xFFFF7AB8), "red" to Color(0xFFFF5C5C),
    "orange" to Color(0xFFFF9F43), "yellow" to Color(0xFFFFD43B), "white" to Color(0xFFF2F2F2),
)

val LocalPalette = staticCompositionLocalOf { SCHEMES.getValue("spotifast") }

/** The playing cover's colour, or null without one. */
@Composable
fun coverTint(url: String?): Color? {
    var tint by remember { mutableStateOf<Color?>(null) }
    LaunchedEffect(url) {
        val hsv = url?.let { Covers.tint(it) }
        tint = hsv?.let { Color.hsv(it[0].coerceIn(0f, 360f), it[1].coerceIn(0f, 1f), it[2].coerceIn(0f, 1f)) }
    }
    return tint
}

/** A cover colour made light enough to read as an accent on a dark screen. */
fun readable(color: Color): Color {
    var found = color
    repeat(12) {
        if (found.luminance() >= .32f) return found
        found = Color(
            red = found.red + (1 - found.red) * .12f,
            green = found.green + (1 - found.green) * .12f,
            blue = found.blue + (1 - found.blue) * .12f,
        )
    }
    return found
}

@Composable
fun currentPalette(): Palette {
    val base = SCHEMES[Prefs.theme] ?: SCHEMES.getValue("spotifast")
    val playing = if (Prefs.accent == "cover") coverTint(Core.player.track?.image) else null
    val wanted = when (Prefs.accent) {
        "theme" -> base.accent
        "cover" -> playing?.let(::readable) ?: base.accent
        else -> ACCENTS[Prefs.accent] ?: base.accent
    }
    val accent by animateColorAsState(wanted, tween(if (Prefs.animations) 600 else 0), label = "accent")
    return base.copy(accent = accent)
}

/** Sizes that settings change, in the 960 by 540 dp every TV is laid out as. */
object Sizes {
    val side: Dp get() = when (Prefs.margin) { "none" -> 24.dp; "wide" -> 64.dp; else -> 44.dp }
    val top: Dp get() = when (Prefs.margin) { "none" -> 14.dp; "wide" -> 36.dp; else -> 24.dp }
    val card: Dp get() = when (Prefs.cardSize) { "small" -> 104.dp; "large" -> 164.dp; else -> 130.dp }
    val textScale: Float get() = scaleOf(Prefs.textSize)

    fun scaleOf(size: String) = when (size) { "small" -> .88f; "large" -> 1.16f; "huge" -> 1.34f; else -> 1f }

    fun corner(size: Dp): Shape = when (Prefs.corners) {
        "square" -> RoundedCornerShape(0.dp)
        "round" -> RoundedCornerShape(size / 8)
        "circle" -> CircleShape
        else -> RoundedCornerShape(4.dp)
    }

    /** Corners for buttons and rows, which stay readable when covers are circles. */
    val panel: Shape get() = when (Prefs.corners) {
        "square" -> RoundedCornerShape(0.dp)
        "round", "circle" -> RoundedCornerShape(12.dp)
        else -> RoundedCornerShape(5.dp)
    }
}
