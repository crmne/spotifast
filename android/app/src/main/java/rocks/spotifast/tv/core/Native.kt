package rocks.spotifast.tv.core

import android.util.Log

/** The Rust core. Requests are answered through [onReply] on its threads. */
object Native {
    init {
        System.loadLibrary("spotifast_android")
    }

    @JvmStatic external fun start(files: String, cache: String, config: String): Boolean
    @JvmStatic external fun request(id: Long, method: String, args: String)
    @JvmStatic external fun spectrum(bars: FloatArray): Boolean

    @JvmStatic fun onReply(id: Long, ok: Boolean, body: String) = Core.reply(id, ok, body)
    @JvmStatic fun onEvent(json: String) = Core.event(json)

    @JvmStatic fun secretSave(name: String, value: ByteArray) = attempt("save") { Vault.save(name, value) } != null
    @JvmStatic fun secretLoad(name: String): ByteArray? = attempt("load") { Vault.load(name) }
    @JvmStatic fun secretDelete(name: String) {
        attempt("delete") { Vault.delete(name) }
    }

    @JvmStatic fun audioWrite(samples: ShortArray) = AudioOut.write(samples)
    @JvmStatic fun audioPlay() = AudioOut.play()
    @JvmStatic fun audioPause() = AudioOut.pause()
    @JvmStatic fun audioFlush() = AudioOut.flush()

    private fun <T> attempt(what: String, block: () -> T): T? = try {
        block()
    } catch (error: Exception) {
        // The exception's own text may quote what was being stored.
        Log.w("spotifast", "credential $what failed: ${error.javaClass.simpleName}")
        null
    }
}
