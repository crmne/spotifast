package rocks.spotifast.tv.core

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Spotify sign-ins, sealed with a key that never leaves the device's keystore. */
object Vault {
    private const val ALIAS = "spotifast-grants"
    private const val CIPHER = "AES/GCM/NoPadding"
    private const val IV_BYTES = 12
    private lateinit var directory: File

    fun open(context: Context) {
        directory = File(context.noBackupFilesDir, "grants").apply { mkdirs() }
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as SecretKey?)?.let { return it }
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(
                KeyGenParameterSpec.Builder(ALIAS, purposes)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build(),
            )
            generateKey()
        }
    }

    @Synchronized
    fun save(name: String, value: ByteArray) {
        val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.ENCRYPT_MODE, key()) }
        val sealed = cipher.iv + cipher.doFinal(value)
        val temporary = File(directory, "$name.new")
        temporary.outputStream().use {
            it.write(sealed)
            it.fd.sync()
        }
        check(temporary.renameTo(File(directory, name)))
    }

    @Synchronized
    fun load(name: String): ByteArray? {
        val file = File(directory, name).takeIf { it.exists() } ?: return null
        val sealed = file.readBytes()
        return Cipher.getInstance(CIPHER).run {
            init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, IV_BYTES))
            doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
        }
    }

    @Synchronized
    fun delete(name: String) {
        File(directory, name).delete()
    }
}
