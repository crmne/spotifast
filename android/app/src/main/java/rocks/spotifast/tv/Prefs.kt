package rocks.spotifast.tv

import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import android.provider.Settings
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import org.json.JSONArray
import org.json.JSONObject
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty

/** Every setting, kept in SharedPreferences and read by the interface as Compose state. */
object Prefs {
    private lateinit var store: SharedPreferences
    private val all = mutableListOf<Setting<*>>()
    private lateinit var defaultName: String

    class Setting<T>(
        private val default: () -> T,
        private val read: SharedPreferences.(String) -> T,
        private val write: SharedPreferences.Editor.(String, T) -> Unit,
    ) : ReadWriteProperty<Prefs, T> {
        private var state: MutableState<T>? = null
        private var key = ""

        operator fun provideDelegate(owner: Prefs, property: KProperty<*>) = apply {
            key = property.name
            all += this
        }

        private fun state() = state
            ?: mutableStateOf(if (store.contains(key)) store.read(key) else default()).also { state = it }

        override fun getValue(thisRef: Prefs, property: KProperty<*>): T = state().value

        override fun setValue(thisRef: Prefs, property: KProperty<*>, value: T) {
            state().value = value
            store.edit().apply { write(key, value) }.apply()
        }

        fun reset() {
            store.edit().remove(key).apply()
            state?.value = default()
        }
    }

    private fun flag(default: Boolean) =
        Setting({ default }, { getBoolean(it, default) }, { key, value -> putBoolean(key, value) })

    private fun choice(default: String) =
        Setting({ default }, { getString(it, default)!! }, { key, value -> putString(key, value) })

    private fun number(default: Int) =
        Setting({ default }, { getInt(it, default) }, { key, value -> putInt(key, value) })

    fun open(context: Context) {
        store = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
        val device = Settings.Global.getString(context.contentResolver, "device_name") ?: Build.MODEL
        defaultName = "Spotifast ($device)"
    }

    // Look
    var theme by choice("spotifast")
    var accent by choice("theme")
    var backdrop by choice("art")
    var navigation by choice("top")
    var corners by choice("soft")
    var cardSize by choice("medium")
    var textSize by choice("medium")
    var margin by choice("normal")
    var animations by flag(true)
    var clock by flag(false)

    // Home
    var startPage by choice("home")
    var hero by flag(true)
    var shortcuts by flag(true)
    var hiddenRows by Setting(
        { emptySet<String>() },
        { getStringSet(it, emptySet())!!.toSet() },
        { key, value -> putStringSet(key, value) },
    )

    // Now playing
    var layout by choice("classic")
    var playerBackdrop by choice("art")
    var visualizer by choice("off")
    var lyricsSize by choice("medium")
    var lyricsOffset by number(0)
    var hideControls by flag(true)
    var openPlayer by flag(true)
    var ambientMinutes by choice("3")
    var ambientDim by flag(false)

    // Playback
    var bitrate by choice("320")
    var normalise by flag(true)
    var gapless by flag(true)
    var autoplay by flag(true)
    var trueShuffle by flag(true)
    var skipExplicit by flag(false)
    var skipDisliked by flag(false)
    var seekKeys by choice("seek")
    var cacheMb by choice("256")

    // Sound
    var eqOn by flag(false)
    var eqPreset by choice("Flat")
    var mono by flag(false)
    var eqBands by Setting(
        { List(10) { 0.0 } },
        { key -> JSONArray(getString(key, "[]")).let { json -> List(10) { json.optDouble(it, 0.0) } } },
        { key, value -> putString(key, JSONArray(value).toString()) },
    )

    // Kept by the app rather than chosen on the settings page
    var deviceName by Setting({ defaultName }, { getString(it, defaultName)!! }, { key, value -> putString(key, value) })

    /** Songs and artists never to play here, by URI, with the name to show. */
    var trash by Setting({ emptyMap<String, String>() }, { names(getString(it, "{}")!!) }, { key, value ->
        putString(key, JSONObject(value).toString())
    })

    /** Plays and early skips by song, as "plays,skips". */
    var habits by Setting({ emptyMap<String, String>() }, { names(getString(it, "{}")!!) }, { key, value ->
        putString(key, JSONObject(value).toString())
    })
    var recentSearches by Setting(
        { emptyList<String>() },
        { key -> JSONArray(getString(key, "[]")).let { json -> List(json.length()) { json.getString(it) } } },
        { key, value -> putString(key, JSONArray(value).toString()) },
    )

    private fun names(json: String) = JSONObject(json).let { found ->
        found.keys().asSequence().associateWith { found.getString(it) }
    }

    /** Starts a demo from "name=value,…" on top of the defaults. Debug builds only. */
    fun stage(look: String) = store.edit().clear().apply {
        for (pair in look.split(',').filter { '=' in it }) {
            val (key, value) = pair.split('=', limit = 2)
            value.toBooleanStrictOrNull()?.let { putBoolean(key, it) } ?: putString(key, value)
        }
    }.commit()

    fun reset() = all.forEach { it.reset() }
}
