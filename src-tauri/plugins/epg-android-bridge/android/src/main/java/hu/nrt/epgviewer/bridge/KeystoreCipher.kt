package hu.nrt.epgviewer.bridge

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class KeystoreCipher {
    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "epg_viewer_master_key_v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val VERSION_BYTE: Byte = 0x01
        private const val IV_LEN = 12
        private const val TAG_BITS = 128
    }

    @Synchronized
    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = ks.getEntry(KEY_ALIAS, null) as? KeyStore.SecretKeyEntry
        if (existing != null) {
            return existing.secretKey
        }

        val keyGenerator = KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES,
            ANDROID_KEYSTORE
        )
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        keyGenerator.init(spec)
        return keyGenerator.generateKey()
    }

    fun encrypt(plainB64: String): String {
        val plainBytes = Base64.decode(plainB64, Base64.DEFAULT)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        require(iv != null && iv.size == IV_LEN) { "Invalid GCM IV length" }
        val ciphertext = cipher.doFinal(plainBytes)

        val out = ByteArray(1 + IV_LEN + ciphertext.size)
        out[0] = VERSION_BYTE
        System.arraycopy(iv, 0, out, 1, IV_LEN)
        System.arraycopy(ciphertext, 0, out, 1 + IV_LEN, ciphertext.size)
        return Base64.encodeToString(out, Base64.NO_WRAP)
    }

    fun decrypt(blobB64: String): String {
        val raw = Base64.decode(blobB64, Base64.DEFAULT)
        require(raw.size > 1 + IV_LEN) { "Encrypted blob is too short" }
        require(raw[0] == VERSION_BYTE) { "Unsupported Keystore blob version: ${raw[0]}" }

        val iv = raw.copyOfRange(1, 1 + IV_LEN)
        val ciphertext = raw.copyOfRange(1 + IV_LEN, raw.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(TAG_BITS, iv))
        val plainBytes = cipher.doFinal(ciphertext)
        return Base64.encodeToString(plainBytes, Base64.NO_WRAP)
    }
}
