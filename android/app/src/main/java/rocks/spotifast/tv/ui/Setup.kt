package rocks.spotifast.tv.ui

import android.content.Context
import android.net.wifi.WifiManager
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.core.CoreError
import rocks.spotifast.tv.core.args

@Composable
private fun Steps(vararg steps: String) = Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
    steps.forEachIndexed { index, step ->
        Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            val palette = LocalPalette.current
            Box(Modifier.size(28.dp).clip(CircleShape).background(palette.accent), Alignment.Center) {
                Label("${index + 1}", size = 14.sp, color = palette.onAccent, weight = FontWeight.Bold)
            }
            Label(step, Modifier.padding(top = 2.dp), 17.sp, lines = 4)
        }
    }
}

/** The first screen: a QR code, or picking this TV in the phone's Spotify app. */
@Composable
fun PairingScreen() {
    var name by remember { mutableStateOf("") }
    var qr by remember { mutableStateOf<JSONObject?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    val failed = Core.session.error
    val context = LocalContext.current
    DisposableEffect(Unit) {
        // Without it, many TVs drop the phones' searches before the app sees them.
        val wifi = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        val lock = wifi.createMulticastLock("spotifast:pairing").apply { acquire() }
        onDispose {
            lock.release()
            Core.run { Core.ask("pairStop") }
        }
    }
    // A used, declined or expired code is replaced by itself.
    LaunchedEffect(attempt, Core.qrEnded, failed) {
        qr = null
        problem = null
        try {
            qr = Core.ask("qrStart") as JSONObject
        } catch (error: CoreError) {
            problem = error.message
        }
    }
    LaunchedEffect(attempt, failed) {
        // The QR code works without it, so a network that forbids this is no error.
        name = try {
            (Core.ask("pairStart") as JSONObject).optString("name")
        } catch (_: CoreError) {
            ""
        }
    }
    val palette = LocalPalette.current
    val code = qr
    Row(Modifier.fillMaxSize().padding(horizontal = 72.dp), Arrangement.spacedBy(56.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Label("Sign in to Spotify", size = 34.sp, weight = FontWeight.Bold)
            Label("Spotify Premium is required.", size = 15.sp, color = palette.muted)
            Spacer(Modifier.height(24.dp))
            Steps(
                "Scan the code with your phone.",
                "Approve this TV on the page that opens.",
            )
            if (name.isNotEmpty()) {
                Spacer(Modifier.height(20.dp))
                Label("Or use the Spotify app on the same Wi-Fi", size = 15.sp, weight = FontWeight.SemiBold)
                Label(
                    "Play something, tap the devices icon and choose “$name”.",
                    size = 14.sp, color = palette.muted, lines = 2,
                )
            }
            Spacer(Modifier.height(22.dp))
            when {
                failed != null || problem != null ->
                    Label(failed ?: problem.orEmpty(), color = palette.accent, weight = FontWeight.SemiBold, lines = 3)
                Core.pairing == "connecting" -> Label("Approved. Signing in…", color = palette.accent, weight = FontWeight.SemiBold)
                else -> Row(Modifier.height(20.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Busy(Modifier)
                    Label("Waiting for your phone", color = palette.muted)
                }
            }
            Spacer(Modifier.height(16.dp))
            Pill("New code", first = true) { attempt++ }
        }
        Column(Modifier.width(250.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            if (code == null) {
                Box(Modifier.size(230.dp).clip(RoundedCornerShape(10.dp)).background(palette.surface)) {
                    if (problem == null) Busy()
                }
            } else {
                Qr(code.getString("url"), 230.dp)
                Label("or open ${code.getString("address")}", size = 13.sp, color = palette.muted)
                Label("Code ${code.getString("code")}", size = 20.sp, weight = FontWeight.Bold)
            }
        }
    }
}

@Composable
private fun Qr(text: String, size: Dp) {
    var code by remember { mutableStateOf<Pair<Int, String>?>(null) }
    LaunchedEffect(text) {
        val json = Core.ask("qr", args("text" to text)) as JSONObject
        code = json.getInt("width") to json.getString("cells")
    }
    // Dark on light whatever the theme: phones expect it.
    Box(Modifier.size(size).clip(RoundedCornerShape(10.dp)).background(Color.White).padding(14.dp)) {
        val (width, cells) = code ?: return@Box
        Canvas(Modifier.fillMaxSize()) {
            val cell = this.size.width / width
            cells.forEachIndexed { index, dark ->
                if (dark == '1') {
                    drawRect(Color.Black, Offset(index % width * cell, index / width * cell), Size(cell + .6f, cell + .6f))
                }
            }
        }
    }
}

/** Adding a Client ID on the phone, through a page this TV serves. */
@Composable
fun SetupScreen() {
    var page by remember { mutableStateOf<JSONObject?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(attempt) {
        Core.setupDone = false
        problem = null
        try {
            page = Core.ask("setupStart") as JSONObject
        } catch (error: CoreError) {
            problem = error.message
        }
    }
    DisposableEffect(Unit) { onDispose { Core.run { Core.ask("setupStop") } } }
    val palette = LocalPalette.current
    val shown = page
    when {
        Core.setupDone -> Message("You're all set", "Search, Made for you and your listening history are ready.", "Done") { Nav.back() }
        problem != null -> Message("The setup page didn't open", problem, "Try again") { attempt++ }
        shown == null -> Busy()
        else -> Row(
            Modifier.fillMaxSize().padding(horizontal = 72.dp), Arrangement.spacedBy(56.dp), Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Label("Add your Client ID", size = 32.sp, weight = FontWeight.Bold)
                Label(
                    "It turns on search, Made for you and your listening history. Everything else works without it.",
                    size = 14.sp, color = palette.muted, lines = 3,
                )
                Spacer(Modifier.height(24.dp))
                Steps(
                    "Scan the code with a phone on the same Wi-Fi.",
                    "Follow the page: it shows how to make a free Spotify app and copy its Client ID.",
                    "Sign in there. This screen changes when it worked.",
                )
                Spacer(Modifier.height(22.dp))
                Pill("Back", first = true) { Nav.back() }
            }
            Column(Modifier.width(230.dp), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
                Qr(shown.getString("url"), 210.dp)
                Label("or open ${shown.getString("address")}", size = 13.sp, color = palette.muted)
                Label("Code ${shown.getString("code")}", size = 20.sp, weight = FontWeight.Bold)
            }
        }
    }
}
