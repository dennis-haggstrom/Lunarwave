package app.palantiri.palantiri

import android.app.Activity
import android.content.Context
import android.content.DialogInterface
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.annotation.RequiresApi
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * A finger (or face) instead of typing the PIN. The PIN is kept on the phone,
 * locked with a key in Android's own key store that only opens when the phone
 * has recognised someone. The server still checks the PIN each time. When a
 * new finger is added to the phone, the key is gone and the PIN is asked for.
 */
object PinFinger {
    private const val STORE = "AndroidKeyStore"
    private const val PREFS = "pin_finger"

    private fun prefs(c: Context) = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    private fun alias(who: String) = "pin.$who"

    fun can(c: Context): Boolean {
        if (Build.VERSION.SDK_INT < 30) return false
        val m = c.getSystemService(BiometricManager::class.java) ?: return false
        return m.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS
    }

    fun has(c: Context, who: String) = prefs(c).contains(who)

    fun forget(c: Context, who: String) {
        prefs(c).edit().remove(who).apply()
        try { KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(alias(who)) } catch (_: Exception) {}
    }

    private fun newKey(who: String): SecretKey =
        KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).apply {
            init(
                KeyGenParameterSpec.Builder(alias(who), KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setUserAuthenticationRequired(true)
                    .setInvalidatedByBiometricEnrollment(true)
                    .build()
            )
        }.generateKey()

    private fun cipher() = Cipher.getInstance("AES/GCM/NoPadding")

    /** Keeps the PIN for next time. [done] gets whether it worked. */
    fun save(a: Activity, who: String, pin: String, title: String, cancel: String, done: (Boolean) -> Unit) {
        if (!can(a)) return done(false)
        val c = try {
            cipher().apply { init(Cipher.ENCRYPT_MODE, newKey(who)) }
        } catch (_: Exception) {
            return done(false)
        }
        ask(a, c, title, cancel) { open ->
            val kept = open != null && try {
                val b = open.doFinal(pin.toByteArray())
                val text = Base64.encodeToString(open.iv, Base64.NO_WRAP) + ":" + Base64.encodeToString(b, Base64.NO_WRAP)
                prefs(a).edit().putString(who, text).apply()
                true
            } catch (_: Exception) {
                false
            }
            if (!kept) forget(a, who)
            done(kept)
        }
    }

    /** The kept PIN, after a finger. Null: cancelled, or it can't be opened any more. */
    fun read(a: Activity, who: String, title: String, cancel: String, done: (String?) -> Unit) {
        val kept = prefs(a).getString(who, null)?.split(":")
        if (!can(a) || kept?.size != 2) return done(null)
        val c = try {
            val key = KeyStore.getInstance(STORE).apply { load(null) }.getKey(alias(who), null) as? SecretKey
                ?: throw KeyPermanentlyInvalidatedException()
            cipher().apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, Base64.decode(kept[0], Base64.NO_WRAP))) }
        } catch (_: Exception) {
            // Another finger was added since, or the key is gone.
            forget(a, who)
            return done(null)
        }
        ask(a, c, title, cancel) { open ->
            done(try { open?.doFinal(Base64.decode(kept[1], Base64.NO_WRAP))?.let { String(it) } } catch (_: Exception) { null })
        }
    }

    @RequiresApi(30)
    private fun prompt(a: Activity, c: Cipher, title: String, cancel: String, then: (Cipher?) -> Unit) {
        // Only the first answer counts: Flutter takes one.
        var told = false
        val once = { x: Cipher? -> if (!told) { told = true; then(x) } }
        BiometricPrompt.Builder(a)
            .setTitle(title)
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            .setNegativeButton(cancel, a.mainExecutor, DialogInterface.OnClickListener { _, _ -> once(null) })
            .build()
            .authenticate(
                BiometricPrompt.CryptoObject(c), CancellationSignal(), a.mainExecutor,
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) { once(result.cryptoObject?.cipher) }
                    override fun onAuthenticationError(code: Int, text: CharSequence?) { once(null) }
                },
            )
    }

    private fun ask(a: Activity, c: Cipher, title: String, cancel: String, then: (Cipher?) -> Unit) {
        if (Build.VERSION.SDK_INT < 30) return then(null)
        try { prompt(a, c, title, cancel, then) } catch (_: Exception) { then(null) }
    }
}
