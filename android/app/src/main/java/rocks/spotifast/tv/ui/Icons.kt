package rocks.spotifast.tv.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/** Lucide icons (ISC, see assets/icons/LICENSE.txt), as the desktop app uses. */
object Icons {
    val ArrowRight by lazy { icon("ArrowRight", false, "M5 12h14 m12 5 7 7-7 7") }
    val AudioLines by lazy { icon("AudioLines", false, "M2 10v3 M6 6v11 M10 3v18 M14 8v7 M18 5v13 M22 10v3") }
    val CirclePlus by lazy { icon("CirclePlus", false, "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0z M8 12h8 M12 8v8") }
    val Disc by lazy { icon("Disc", false, "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0z M6 12c0-1.7.7-3.2 1.8-4.2 M10 12a2 2 0 1 0 4 0a2 2 0 1 0 -4 0z M18 12c0 1.7-.7 3.2-1.8 4.2") }
    val EyeOff by lazy { icon("EyeOff", false, "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49 M14.084 14.158a3 3 0 0 1-4.242-4.242 M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143 m2 2 20 20") }
    val Heart by lazy { icon("Heart", false, "M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5") }
    val HeartFilled by lazy { icon("HeartFilled", true, "M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5") }
    val House by lazy { icon("House", false, "M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8 M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z") }
    val Library by lazy { icon("Library", false, "m16 6 4 14 M12 6v14 M8 8v12 M4 4v16") }
    val ListMusic by lazy { icon("ListMusic", false, "M16 5H3 M11 12H3 M11 19H3 M21 16V5 M15 16a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z") }
    val ListPlus by lazy { icon("ListPlus", false, "M16 5H3 M11 12H3 M16 19H3 M18 9v6 M21 12h-6") }
    val ListStart by lazy { icon("ListStart", false, "M3 5h6 M3 12h13 M3 19h13 m16 8-3-3 3-3 M21 19V7a2 2 0 0 0-2-2h-6") }
    val Music by lazy { icon("Music", false, "M9 18V5l12-2v13 M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z M15 16a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z") }
    val Pause by lazy { icon("Pause", true, "M15 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1 -1 1h-3a1 1 0 0 1 -1 -1v-16a1 1 0 0 1 1 -1z M6 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1 -1 1h-3a1 1 0 0 1 -1 -1v-16a1 1 0 0 1 1 -1z") }
    val Play by lazy { icon("Play", true, "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z") }
    val Radio by lazy { icon("Radio", false, "M16.247 7.761a6 6 0 0 1 0 8.478 M19.075 4.933a10 10 0 0 1 0 14.134 M4.925 19.067a10 10 0 0 1 0-14.134 M7.753 16.239a6 6 0 0 1 0-8.478 M10 12a2 2 0 1 0 4 0a2 2 0 1 0 -4 0z") }
    val RepeatOne by lazy { icon("RepeatOne", false, "m17 2 4 4-4 4 M3 11v-1a4 4 0 0 1 4-4h14 m7 22-4-4 4-4 M21 13v1a4 4 0 0 1-4 4H3 M11 10h1v4") }
    val Repeat by lazy { icon("Repeat", false, "m17 2 4 4-4 4 M3 11v-1a4 4 0 0 1 4-4h14 m7 22-4-4 4-4 M21 13v1a4 4 0 0 1-4 4H3") }
    val Shuffle by lazy { icon("Shuffle", false, "m18 14 4 4-4 4 m18 2 4 4-4 4 M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22 M2 6h1.972a4 4 0 0 1 3.6 2.2 M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45") }
    val SkipBack by lazy { icon("SkipBack", true, "M17.971 4.285A2 2 0 0 1 21 6v12a2 2 0 0 1-3.029 1.715l-9.997-5.998a2 2 0 0 1-.003-3.432z M3 20V4") }
    val SkipForward by lazy { icon("SkipForward", true, "M21 4v16 M6.029 4.285A2 2 0 0 0 3 6v12a2 2 0 0 0 3.029 1.715l9.997-5.998a2 2 0 0 0 .003-3.432z") }
    val Sparkles by lazy { icon("Sparkles", false, "M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z M20 2v4 M22 4h-4 M2 20a2 2 0 1 0 4 0a2 2 0 1 0 -4 0z") }
    val Speaker by lazy { icon("Speaker", false, "M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-16a2 2 0 0 1 2 -2z M12 6h.01 M8 14a4 4 0 1 0 8 0a4 4 0 1 0 -8 0z M12 14h.01") }
    val Tv by lazy { icon("Tv", false, "m17 2-5 5-5-5 M4 7h16a2 2 0 0 1 2 2v11a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-11a2 2 0 0 1 2 -2z") }
    val Zap by lazy { icon("Zap", false, "M15.914 4a1.5 1.5 0 00-2.474-1.561l-9 9A1.5 1.5 0 005.5 14h4.002a.5.5 0 01.471.666L8.086 20a1.5 1.5 0 002.475 1.56l9-9A1.5 1.5 0 0018.5 10h-3.997a.5.5 0 01-.472-.667z") }
    val Search by lazy { icon("Search", false, "M3 11a8 8 0 1 0 16 0a8 8 0 1 0 -16 0z M21 21l-4.34-4.34") }
    val Moon by lazy { icon("Moon", false, "M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401") }
    val Mic by lazy { icon("Mic", false, "M12 19v3M19 10v2a7 7 0 0 1-14 0v-2M12 2a3 3 0 0 1 3 3v7a3 3 0 0 1-6 0V5a3 3 0 0 1 3-3z") }
    val Check by lazy { icon("Check", false, "M20 6L9 17l-5-5") }
    val Close by lazy { icon("Close", false, "M18 6L6 18M6 6l12 12") }
    val User by lazy { icon("User", false, "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2M8 7a4 4 0 1 0 8 0a4 4 0 1 0 -8 0z") }
    val Trash by lazy { icon("Trash", false, "M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2") }
    val Sliders by lazy { icon("Sliders", false, "M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3M14 2v4M8 10v4M16 18v4") }
    val Timer by lazy { icon("Timer", false, "M10 2h4M12 14l3-3M4 14a8 8 0 1 0 16 0a8 8 0 1 0 -16 0z") }
    val Backspace by lazy { icon("Backspace", false, "M10 5a2 2 0 0 0-1.344.519l-6.328 5.74a1 1 0 0 0 0 1.481l6.328 5.741A2 2 0 0 0 10 19h10a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2zM12 9l6 6M18 9l-6 6") }
    val More by lazy { icon("More", true, "M4.4 12a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0z M11.4 12a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0z M18.4 12a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0z") }
    val Section by lazy { icon("Section", false, "M8 4H4v16h4M16 4h4v16h-4M9 12h6") }
    val Rewind by lazy { icon("Rewind", false, "M11 19l-9-7 9-7zM22 19l-9-7 9-7z") }

    private fun icon(name: String, filled: Boolean, path: String): ImageVector {
        val ink = SolidColor(Color.White)
        return ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f)
            .addPath(
                pathData = addPathNodes(path),
                fill = if (filled) ink else null,
                stroke = ink,
                strokeLineWidth = 2f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            )
            .build()
    }
}
