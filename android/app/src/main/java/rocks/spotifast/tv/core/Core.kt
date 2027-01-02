package rocks.spotifast.tv.core

import android.content.Context
import android.os.SystemClock
import android.system.Os
import android.util.Log
import android.util.LruCache
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import rocks.spotifast.tv.Prefs
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

class CoreError(message: String) : Exception(message)

fun args(vararg pairs: Pair<String, Any?>) = JSONObject().apply {
    for ((name, value) in pairs) {
        put(name, if (value is Collection<*>) JSONArray(value) else value ?: JSONObject.NULL)
    }
}

/** What the interface knows of the Rust core. State is read and written on the main thread. */
object Core {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    var session by mutableStateOf(Session())
        private set
    var player by mutableStateOf(Player())
        private set
    /** Counts queue changes, for views that show it. */
    var queueVersion by mutableIntStateOf(0)
        private set
    /** Counts library changes made here, so lists read again. */
    var libraryVersion by mutableIntStateOf(0)
        private set
    var notice by mutableStateOf<String?>(null)
    var pairing by mutableStateOf("")
        private set
    /** Counts QR codes that ran out or were declined, so the screen shows a new one. */
    var qrEnded by mutableIntStateOf(0)
        private set
    var setupDone by mutableStateOf(false)
    /** Called on the main thread with the player before and after a change. */
    val watchers = mutableListOf<(Player, Player) -> Unit>()

    private val waiting = ConcurrentHashMap<Long, CompletableDeferred<String>>()
    private val ids = AtomicLong()
    private val seen = LruCache<String, Item>(1500)
    private var started = false

    fun start(context: Context, demo: Boolean) {
        if (started) return
        started = true
        Vault.open(context)
        useOwnTemporaryFiles(context)
        val config = config().put("demo", demo).toString()
        if (!Native.start(context.filesDir.path, context.cacheDir.path, config)) {
            notice = "Spotifast could not start on this device."
            return
        }
        run {
            session = session(ask("status") as JSONObject)
            sendEq()
            ask("hello")
        }
    }

    /**
     * The core streams each song through a temporary file. Android has no
     * folder for those that every process may use, and the default one only
     * lets the developer shell write.
     */
    private fun useOwnTemporaryFiles(context: Context) {
        val folder = File(context.cacheDir, "tmp")
        // What a run that was killed left behind.
        folder.deleteRecursively()
        folder.mkdirs()
        Os.setenv("TMPDIR", folder.path, true)
        Log.i("spotifast", "temporary files: writable=${folder.canWrite()} set=${Os.getenv("TMPDIR") == folder.path}")
    }

    private fun config() = args(
        "deviceName" to Prefs.deviceName,
        "bitrate" to Prefs.bitrate.toInt(),
        "normalisation" to Prefs.normalise,
        "gapless" to Prefs.gapless,
        "autoplay" to Prefs.autoplay,
        "cacheMb" to Prefs.cacheMb.toInt(),
        "demo" to session.demo,
    )

    fun configure() = run { ask("configure", config()) }

    suspend fun sendEq() {
        ask("eq", args("on" to Prefs.eqOn, "bands" to Prefs.eqBands, "mono" to Prefs.mono))
    }

    /** Runs [block], showing what went wrong as a notice. */
    fun run(block: suspend () -> Unit) = scope.launch {
        try {
            block()
        } catch (error: CoreError) {
            notice = error.message
        }
    }

    suspend fun ask(method: String, args: JSONObject = JSONObject()): Any? {
        val id = ids.incrementAndGet()
        val answer = CompletableDeferred<String>()
        waiting[id] = answer
        try {
            Native.request(id, method, args.toString())
            val body = withTimeoutOrNull(90_000) { answer.await() }
                ?: throw CoreError("Spotify took too long to answer. Try again.")
            return JSONTokener(body).nextValue().takeIf { it != JSONObject.NULL }
        } finally {
            waiting.remove(id)
        }
    }

    internal fun reply(id: Long, ok: Boolean, body: String) {
        val answer = waiting.remove(id) ?: return
        if (ok) answer.complete(body) else answer.completeExceptionally(CoreError(body))
    }

    internal fun event(json: String) {
        val event = JSONObject(json)
        scope.launch(Dispatchers.Main) {
            when (event.optString("type")) {
                "state" -> show(player(event.getJSONObject("data")))
                "session" -> session = session(event.getJSONObject("data"))
                "queue" -> {
                    queueVersion++
                    readUpcoming()
                }
                "notice" -> notice = event.optString("data")
                "pairing" -> pairing = event.optString("data")
                "qr" -> {
                    val why = event.optString("data")
                    if (why != "expired") notice = why
                    qrEnded++
                }
                "setup" -> {
                    val data = event.getJSONObject("data")
                    if (data.optBoolean("done")) setupDone = true
                    if (data.optBoolean("closed")) notice = "Too many wrong codes. Open the setup page again."
                }
            }
        }
    }

    private fun session(json: JSONObject) = Session(
        loaded = true,
        paired = json.optBoolean("paired"),
        connected = json.optBoolean("connected"),
        web = json.optBoolean("web"),
        name = json.text("webName") ?: json.text("username").orEmpty(),
        error = json.text("error"),
        demo = json.optBoolean("demo"),
    )

    private fun player(json: JSONObject) = Player(
        track = json.optJSONObject("track")?.let(::item)?.takeUnless { json.optBoolean("stopped") },
        playing = json.optBoolean("playing"),
        loading = json.optBoolean("loading"),
        positionMs = json.optInt("positionMs"),
        at = SystemClock.elapsedRealtime(),
        shuffle = json.optBoolean("shuffle"),
        repeat = json.optString("repeat", "off"),
        error = json.text("error"),
        sequence = json.optLong("trackSequence"),
    )

    /** The engine's own last state; [player] runs ahead of it while skipping. */
    private var engine = Player()

    private fun show(next: Player) {
        val before = engine
        engine = next
        val wanted = expected
        if (wanted != null && next.track?.uri != wanted && SystemClock.elapsedRealtime() < expectedUntil) {
            // Still on its way to the song already shown.
            player = player.copy(playing = next.playing || next.loading, shuffle = next.shuffle, repeat = next.repeat)
        } else {
            expected = null
            player = next
        }
        if (next.error != null && next.error != before.error) notice = next.error
        for (watcher in watchers.toList()) watcher(before, next)
    }

    /** Shows a control's result at once; the core's next state settles it. */
    private fun optimistic(change: (Player) -> Player) {
        player = change(player.copy(positionMs = player.position, at = SystemClock.elapsedRealtime()))
    }

    // ---- reads --------------------------------------------------------------

    private fun remember(items: List<Item>) = items.also { all ->
        for (item in all) if (item.isSong) seen.put(item.uri, item)
    }

    private suspend fun readPage(method: String, args: JSONObject) =
        page(ask(method, args) as JSONObject).also { remember(it.items) }

    suspend fun open(uri: String, offset: Int = 0) = readPage("open", args("uri" to uri, "offset" to offset))

    suspend fun library(kind: String, offset: Int = 0) =
        readPage("library", args("kind" to kind, "offset" to offset))

    suspend fun radio(uri: String) = readPage("radio", args("uri" to uri))

    suspend fun home(section: String) =
        remember((ask("home", args("section" to section)) as JSONArray).each(::item))

    suspend fun search(query: String): List<Shelf> =
        (ask("search", args("query" to query)) as JSONArray).each(::shelf).onEach { remember(it.items) }

    suspend fun queue(): List<QueueRow> =
        (ask("queue") as JSONObject).optJSONArray("rows").each {
            QueueRow(it.optInt("index"), item(it.getJSONObject("item")))
        }.also { rows -> remember(rows.map { it.item }) }

    suspend fun lyrics(track: Item): Lyrics? {
        val answer = ask(
            "lyrics",
            args(
                "uri" to track.uri, "title" to track.title, "artist" to track.subtitle,
                "album" to track.album?.name.orEmpty(), "durationMs" to track.durationMs,
            ),
        )
        return (answer as? JSONObject)?.let(::lyrics)
    }

    /** The full details of a playing song, whose engine state names no album or explicit mark. */
    suspend fun details(uri: String): Item? = seen[uri]
        ?: (ask("details", args("uris" to listOf(uri))) as JSONArray).each(::item)
            .firstOrNull()?.also { seen.put(uri, it) }

    suspend fun isSaved(uri: String): Boolean =
        (ask("saved", args("uris" to listOf(uri))) as JSONArray).optBoolean(0)

    suspend fun save(uri: String, saved: Boolean) {
        ask("save", args("uri" to uri, "saved" to saved))
        libraryVersion++
    }

    // ---- playback -----------------------------------------------------------

    /** Plays [context] from [from], or [songs] when there is no context Spotify knows. */
    fun play(context: String?, songs: List<Item> = emptyList(), from: Item? = null, shuffle: Boolean = false) = run {
        expected = null
        val own = shuffle && Prefs.trueShuffle && from == null
        ask(
            "play",
            args(
                "context" to context,
                "uris" to if (context == null) songs.filter { it.playable }.map { it.uri } else emptyList<String>(),
                "offsetUri" to from?.uri,
                "shuffle" to (shuffle || (from != null && player.shuffle)),
                "trueShuffle" to own,
            ),
        )
    }

    fun play(item: Item, shuffle: Boolean = false) =
        if (item.isSong) play(null, listOf(item)) else play(item.uri, shuffle = shuffle)

    fun playRadio(item: Item) = run {
        val page = radio(item.uri)
        play(null, page.items)
        notice = "Playing ${item.title} radio"
    }

    private fun command(name: String, value: Any? = null, index: Int = 0) =
        run { ask("command", args("name" to name, "value" to value, "index" to index)) }

    fun toggle() {
        if (player.track == null) return
        optimistic { it.copy(playing = !it.playing) }
        command("toggle")
    }

    fun setPlaying(on: Boolean) {
        if (player.playing != on) toggle()
    }

    private val skips = Skips(SystemClock::elapsedRealtime)
    private var gathering: Job? = null
    /** The songs after the engine's current one, to name the next at once. */
    private var upcoming = emptyList<Item>()
    private var skipped = 0
    private var expected: String? = null
    private var expectedUntil = 0L
    private var reading: Job? = null

    private fun readUpcoming() {
        if (reading?.isActive == true) return
        reading = scope.launch {
            // One change arrives in several steps.
            delay(400)
            try {
                val rows = queue().map { it.item }
                if (expected == null && skips.waiting == 0) {
                    upcoming = rows
                    skipped = 0
                }
            } catch (_: CoreError) {
                // The title then follows when the song loads, as before.
            }
        }
    }

    fun next() {
        // The song skipped to shows at once, before Spotify has it ready.
        val song = upcoming.getOrNull(skipped)
        skipped++
        expected = song?.uri
        if (song != null) {
            expectedUntil = SystemClock.elapsedRealtime() + 45_000
            player = player.copy(
                track = song, positionMs = 0, at = SystemClock.elapsedRealtime(), playing = true, loading = true,
            )
        }
        if (skips.press()) {
            command("next", 1)
            return
        }
        if (gathering?.isActive == true) return
        gathering = scope.launch {
            while (skips.settlesIn() > 0) delay(skips.settlesIn())
            command("next", skips.take())
        }
    }

    suspend fun throttled() = ask("throttled") == true

    fun previous() {
        expected = null
        command("previous")
    }

    fun seek(position: Int) {
        val end = (player.track?.durationMs ?: return).coerceAtLeast(1000) - 500
        val to = position.coerceIn(0, end)
        optimistic { it.copy(positionMs = to) }
        command("seek", to)
    }

    fun seekBy(delta: Int) = seek(player.position + delta)

    fun setShuffle(on: Boolean) {
        optimistic { it.copy(shuffle = on) }
        command("shuffle", on)
    }

    fun cycleRepeat() {
        val next = when (player.repeat) {
            "off" -> "context"
            "context" -> "track"
            else -> "off"
        }
        optimistic { it.copy(repeat = next) }
        command("repeat", next)
    }

    fun enqueue(item: Item) {
        command("enqueue", item.uri)
        notice = "Added ${item.title} to the queue"
    }

    fun unqueue(row: QueueRow) = command("unqueue", row.item.uri, row.index)
    fun clearQueue() = command("clearQueue")
}
