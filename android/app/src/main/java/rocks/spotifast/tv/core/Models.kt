package rocks.spotifast.tv.core

import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject

data class Link(val name: String, val uri: String)

/** One song, album, artist or list, as the Rust core's `items.rs` sends it. */
data class Item(
    val kind: String,
    val uri: String,
    val title: String,
    val subtitle: String = "",
    val image: String? = null,
    val imageLarge: String? = null,
    val durationMs: Int = 0,
    val explicit: Boolean = false,
    val playable: Boolean = true,
    val artists: List<Link> = emptyList(),
    val album: Link? = null,
    val count: Int = 0,
    val queued: Boolean = false,
) {
    val isSong get() = kind == "track" || kind == "episode"
}

data class Shelf(val id: String, val items: List<Item>)

data class Page(
    val items: List<Item>,
    val total: Int,
    val next: Int?,
    val uri: String? = null,
    val header: Item? = null,
    val description: String? = null,
    val shelves: List<Shelf> = emptyList(),
)

data class QueueRow(val index: Int, val item: Item)

data class LyricLine(val at: Int?, val text: String)

data class Lyrics(val lines: List<LyricLine>, val synced: Boolean, val instrumental: Boolean, val source: String) {
    /** The line being sung at [position], or -1 before the first. */
    fun lineAt(position: Int): Int =
        if (synced) lines.indexOfLast { (it.at ?: Int.MAX_VALUE) <= position } else -1
}

data class Session(
    val loaded: Boolean = false,
    val paired: Boolean = false,
    val connected: Boolean = false,
    val web: Boolean = false,
    val name: String = "",
    val error: String? = null,
    val demo: Boolean = false,
)

data class Player(
    val track: Item? = null,
    val playing: Boolean = false,
    val loading: Boolean = false,
    val positionMs: Int = 0,
    val at: Long = 0,
    val shuffle: Boolean = false,
    val repeat: String = "off",
    val error: String? = null,
    val sequence: Long = 0,
) {
    fun positionAt(now: Long): Int {
        val moved = if (playing && !loading) (now - at).coerceAtLeast(0).toInt() else 0
        return (positionMs + moved).coerceIn(0, track?.durationMs?.takeIf { it > 0 } ?: Int.MAX_VALUE)
    }

    val position get() = positionAt(SystemClock.elapsedRealtime())
}

fun JSONObject.text(name: String): String? = if (isNull(name)) null else optString(name)

fun <T> JSONArray?.each(read: (JSONObject) -> T): List<T> =
    if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }.map(read)

private fun link(json: JSONObject) = Link(json.optString("name"), json.optString("uri"))

fun item(json: JSONObject) = Item(
    kind = json.optString("kind"),
    uri = json.optString("uri"),
    title = json.optString("title"),
    subtitle = json.optString("subtitle"),
    image = json.text("image"),
    imageLarge = json.text("imageLarge"),
    durationMs = json.optInt("durationMs"),
    explicit = json.optBoolean("explicit"),
    playable = json.optBoolean("playable", true),
    artists = json.optJSONArray("artists").each(::link),
    album = json.optJSONObject("album")?.let(::link),
    count = json.optInt("count"),
    queued = json.optBoolean("queued"),
)

fun shelf(json: JSONObject) = Shelf(json.optString("id"), json.optJSONArray("items").each(::item))

fun page(json: JSONObject) = Page(
    items = json.optJSONArray("items").each(::item),
    total = json.optInt("total"),
    next = if (json.isNull("next")) null else json.optInt("next"),
    uri = json.text("uri"),
    header = json.optJSONObject("header")?.let(::item),
    description = json.text("description"),
    shelves = json.optJSONArray("shelves").each(::shelf).filter { it.items.isNotEmpty() },
)

fun lyrics(json: JSONObject) = Lyrics(
    lines = json.optJSONArray("lines").each {
        LyricLine(if (it.isNull("at")) null else it.optInt("at"), it.optString("text"))
    },
    synced = json.optBoolean("synced"),
    instrumental = json.optBoolean("instrumental"),
    source = json.optString("source"),
)
