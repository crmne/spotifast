package rocks.spotifast.tv

import android.os.Bundle
import android.os.SystemClock
import android.view.KeyEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import kotlinx.coroutines.delay
import rocks.spotifast.tv.core.Core
import rocks.spotifast.tv.ui.Backdrop
import rocks.spotifast.tv.ui.DetailScreen
import rocks.spotifast.tv.ui.FocusMemory
import rocks.spotifast.tv.ui.HomeScreen
import rocks.spotifast.tv.ui.LibraryScreen
import rocks.spotifast.tv.ui.LocalFocus
import rocks.spotifast.tv.ui.LocalPalette
import rocks.spotifast.tv.ui.Nav
import rocks.spotifast.tv.ui.NoticeHost
import rocks.spotifast.tv.ui.OverlayHost
import rocks.spotifast.tv.ui.PairingScreen
import rocks.spotifast.tv.ui.Pivot
import rocks.spotifast.tv.ui.PlayerScreen
import rocks.spotifast.tv.ui.PreviewGuard
import rocks.spotifast.tv.ui.Route
import rocks.spotifast.tv.ui.SearchScreen
import rocks.spotifast.tv.ui.SettingsScreen
import rocks.spotifast.tv.ui.SetupScreen
import rocks.spotifast.tv.ui.SideBar
import rocks.spotifast.tv.ui.Sizes
import rocks.spotifast.tv.ui.TopBar
import rocks.spotifast.tv.ui.currentPalette

class MainActivity : ComponentActivity() {
    private var usedAt by mutableLongStateOf(SystemClock.elapsedRealtime())

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        // Made-up music for looking at the interface, in debug builds only.
        val demo = BuildConfig.DEBUG && intent.getBooleanExtra("demo", false)
        if (demo && state == null) intent.getStringExtra("look")?.let(Prefs::stage)
        Core.start(applicationContext, demo)
        // Letters are typed on the app's own keys. Keeping the system keyboard
        // out spares every key press a detour through it, and some of them
        // swallow Back even while hidden.
        window.addFlags(WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM)
        setContent { Root() }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        usedAt = SystemClock.elapsedRealtime()
        return backKey(event) || mediaKey(event) || super.dispatchKeyEvent(event)
    }

    /** Goes back at once. Left to Compose, the first press only leaves the focused group of controls. */
    private fun backKey(event: KeyEvent): Boolean {
        if (event.keyCode != KeyEvent.KEYCODE_BACK) return false
        if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) onBackPressedDispatcher.onBackPressed()
        return true
    }

    /** The remote's playback keys work on every screen. */
    private fun mediaKey(event: KeyEvent): Boolean {
        val act: () -> Unit = when (event.keyCode) {
            KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, KeyEvent.KEYCODE_HEADSETHOOK -> Core::toggle
            KeyEvent.KEYCODE_MEDIA_PLAY -> ({ Core.setPlaying(true) })
            KeyEvent.KEYCODE_MEDIA_PAUSE, KeyEvent.KEYCODE_MEDIA_STOP -> ({ Core.setPlaying(false) })
            KeyEvent.KEYCODE_MEDIA_NEXT -> ({ Core.next() })
            KeyEvent.KEYCODE_MEDIA_PREVIOUS -> ({ Core.previous() })
            KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> ({ if (Prefs.seekKeys == "skip") Core.next() else Core.seekBy(10_000) })
            KeyEvent.KEYCODE_MEDIA_REWIND -> ({ if (Prefs.seekKeys == "skip") Core.previous() else Core.seekBy(-10_000) })
            else -> return false
        }
        if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) act()
        return true
    }

    @Composable
    private fun Root() = BoxWithConstraints(Modifier.fillMaxSize()) {
        // Every TV is laid out 960 dp wide, whatever density it claims.
        val density = Density(constraints.maxWidth / 960f, Sizes.textScale)
        CompositionLocalProvider(LocalDensity provides density, LocalPalette provides currentPalette()) {
            Interface()
        }
    }

    @OptIn(ExperimentalFoundationApi::class)
    @Composable
    private fun Interface() {
        val palette = LocalPalette.current
        val session = Core.session
        val entry = Nav.top
        val player = entry.route == Route.Player
        // Also while a phone is fetched to scan the code.
        val awake = (player && Core.player.playing) || (session.loaded && !session.paired)
        LaunchedEffect(awake) {
            val flag = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
            if (awake) window.addFlags(flag) else window.clearFlags(flag)
        }
        val minutes = Prefs.ambientMinutes.toLong()
        LaunchedEffect(usedAt, Core.player.playing, minutes, player) {
            if (minutes == 0L || !Core.player.playing || player) return@LaunchedEffect
            delay(minutes * 60_000)
            Nav.ambient = true
            Nav.push(Route.Player)
        }
        PreviewGuard()
        val pivot = remember { Pivot(.45f) }
        CompositionLocalProvider(LocalBringIntoViewSpec provides pivot) {
            Box(Modifier.fillMaxSize().background(palette.background)) {
                when {
                    !session.loaded -> Unit
                    !session.paired -> CompositionLocalProvider(LocalFocus provides remember { FocusMemory() }) { PairingScreen() }
                    else -> {
                        BackHandler(enabled = Nav.overlay != null || Nav.stack.size > 1 || entry.route != Route.Home) { Nav.back() }
                        Screens()
                        OverlayHost()
                    }
                }
                NoticeHost()
            }
        }
    }

    @Composable
    private fun Screens() {
        val states = rememberSaveableStateHolder()
        val entry = Nav.top
        val bar = remember { FocusMemory().apply { claim = false } }
        val content = @Composable {
            states.SaveableStateProvider(entry.id) {
                CompositionLocalProvider(LocalFocus provides entry.focus) {
                    Box(Modifier.fillMaxSize().focusGroup()) {
                        when (val route = entry.route) {
                            Route.Home -> HomeScreen(entry)
                            Route.Search -> SearchScreen()
                            Route.Library -> LibraryScreen()
                            Route.Player -> PlayerScreen()
                            Route.Setup -> SetupScreen()
                            Route.Pairing -> PairingScreen()
                            is Route.Settings -> SettingsScreen(route)
                            is Route.Detail -> DetailScreen(entry, route)
                        }
                    }
                }
            }
        }
        val bare = entry.route == Route.Player || entry.route == Route.Setup
        // Behind the bar too, so the picture reaches the top of the screen.
        if (!bare) Backdrop(entry.backdrop)
        when {
            bare -> content()
            Prefs.navigation == "side" -> Row {
                SideBar(bar)
                content()
            }
            else -> Column {
                TopBar(bar)
                content()
            }
        }
    }
}
