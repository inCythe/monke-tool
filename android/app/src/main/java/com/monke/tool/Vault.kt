package com.monke.tool

import android.app.Application
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.KeyStore
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.PBEKeySpec
import javax.crypto.spec.SecretKeySpec
import org.json.JSONObject

class MonkeApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Vault.ctx = this
    }
}

/** Encrypts a key with another one. Pure Java, so it is tested on the PC. */
internal object Wrap {
    /** OWASP asks for 600,000; half of it, since cloud phones are slow and busy. Saved with each password, so it can go up. */
    const val ROUNDS = 300_000
    private fun text(b: ByteArray) = Base64.getEncoder().encodeToString(b)
    private fun bytes(s: String): ByteArray = Base64.getDecoder().decode(s)

    fun close(key: ByteArray, with: SecretKey): String {
        // The cipher chooses the nonce: Android's key store allows nothing else.
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, with) }
        return text(c.iv) + ":" + text(c.doFinal(key))
    }

    /** Throws when [with] is another key or the text was changed. */
    fun open(closed: String, with: SecretKey): ByteArray {
        val (iv, data) = closed.split(":").map(::bytes)
        return Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, with, GCMParameterSpec(128, iv)) }.doFinal(data)
    }

    private fun ofPassword(password: String, salt: ByteArray, rounds: Int): SecretKey {
        val spec = PBEKeySpec(password.toCharArray(), salt, rounds, 256)
        try {
            return SecretKeySpec(SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(spec).encoded, "AES")
        } finally {
            spec.clearPassword()
        }
    }

    fun closeWithPassword(key: ByteArray, password: String, rounds: Int = ROUNDS): JSONObject {
        val salt = ByteArray(16).also(SecureRandom()::nextBytes)
        return JSONObject().put("salt", text(salt)).put("rounds", rounds).put("key", close(key, ofPassword(password, salt, rounds)))
    }

    /** Null for a wrong password. */
    fun openWithPassword(o: JSONObject, password: String): ByteArray? = runCatching {
        open(o.getString("key"), ofPassword(password, bytes(o.getString("salt")), o.getInt("rounds").coerceIn(1, 5_000_000)))
    }.getOrNull()
}

/**
 * The key that saved logins and the webhook URL are encrypted with (`vault.rs`).
 *
 * `files/vault.json` holds it twice at most: `phone`, encrypted by Android's key store, which only
 * Monke on this phone can use, and `password`, encrypted with the master password. With "ask after
 * every restart" there is no `phone`, so nobody can read anything before the password was typed;
 * monitoring goes on without Discord until then.
 */
internal object Vault {
    @Volatile
    var ctx: Context? = null
    private const val ALIAS = "monke_vault"
    private var key: ByteArray? = null
    private var opened = false
    private var tries = 0

    /** Monke shows only the password page. */
    var asks by mutableStateOf(false)
        private set
    var hasPassword by mutableStateOf(false)
        private set
    /** Saved things are encrypted, or would be. */
    var ready by mutableStateOf(false)
        private set
    /** Ask for the password whenever Monke's process is new, not only its page. */
    var strict by mutableStateOf(false)
        private set
    var whenLeft by mutableStateOf(false)
        private set
    /** Why the key can't be had, "" if all is well. */
    var problem by mutableStateOf("")
        private set

    private val file get() = File(ctx!!.filesDir, "vault.json")
    private fun read(): JSONObject? = file.takeIf { it.exists() }?.let { JSONObject(it.readText()) }

    private fun write(o: JSONObject) {
        val tmp = File(file.path + ".tmp")
        tmp.outputStream().use { it.write(o.toString().toByteArray()); it.fd.sync() }
        Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
    }

    private fun phoneKey(make: Boolean): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        check(make) { "the phone no longer has Monke's key" }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build(),
            )
        }.generateKey()
    }

    /** Right after a restart of the phone its key store may not answer yet. */
    private fun <T> patiently(what: () -> T): T {
        var last: Throwable? = null
        repeat(3) {
            if (it > 0) Thread.sleep(300)
            runCatching(what).onSuccess { r -> return r }.onFailure { e -> last = e }
        }
        throw last!!
    }

    /** Closed by the phone and opened again, so it is known to work before anything depends on it. */
    private fun closedByPhone(k: ByteArray): String = patiently {
        val closed = Wrap.close(k, phoneKey(make = true))
        check(Wrap.open(closed, phoneKey(make = false)).contentEquals(k)) { "the phone's key store does not work" }
        closed
    }

    private fun use(k: ByteArray) {
        key = k
        ready = Native.unlock(k)
    }

    /** Once per process, before the engine reads anything. Never throws. */
    fun open() {
        if (opened || ctx == null) return
        opened = true
        runCatching {
            val o = read() ?: return@runCatching askPhone()
            hasPassword = o.has("password")
            strict = hasPassword && !o.has("phone")
            whenLeft = o.optBoolean("when_left")
            asks = hasPassword
            if (o.has("phone")) askPhone() else if (!hasPassword) problem = "its file is damaged"
        }.onFailure { problem = it.message ?: it.javaClass.simpleName }
    }

    /**
     * The key store can answer late after a restart of the phone, or not at all. Monke waits 3 s
     * for it and starts without the key then; it is asked again for ten minutes.
     */
    private fun askPhone() {
        val first = CountDownLatch(1)
        Thread {
            for (i in 0 until 60) {
                val done = tryPhone()
                first.countDown()
                if (done) break
                Thread.sleep(10_000)
            }
        }.apply { isDaemon = true }.start()
        first.await(3, TimeUnit.SECONDS)
    }

    /** True when there is nothing left to try. The key store is asked without the lock: if it hangs, the password still works. */
    private fun tryPhone(): Boolean {
        if (key != null) return true
        return runCatching {
            val old = read()?.let { it.optString("phone").ifEmpty { return true } }
            val k = if (old == null) ByteArray(32).also(SecureRandom()::nextBytes) else patiently { Wrap.open(old, phoneKey(make = false)) }
            val closed = old ?: closedByPhone(k)
            synchronized(this) {
                // A password or a reset may have come first.
                if (key != null || read()?.optString("phone") != old) return key != null
                if (old == null) write(JSONObject().put("phone", closed))
                use(k)
                problem = ""
            }
        }.onFailure { problem = it.message ?: it.javaClass.simpleName }.isSuccess
    }

    /** "" or why not. Slow on purpose. */
    @Synchronized
    fun unlock(password: String): String {
        val o = runCatching { read() }.getOrNull()?.optJSONObject("password") ?: return "There is no password on this phone"
        if (tries > 2) Thread.sleep(minOf(30, 1 shl minOf(tries - 2, 5)) * 1000L)
        val k = Wrap.openWithPassword(o, password)
        if (k == null) {
            tries++
            return "Wrong password"
        }
        tries = 0
        if (key == null) {
            use(k)
            // The phone lost its own copy: it gets a new one, when its key store answers.
            if (!strict) Thread {
                runCatching {
                    val closed = closedByPhone(k)
                    synchronized(this) { if (!strict && key === k) write(read()!!.put("phone", closed)) }
                    problem = ""
                }
            }.apply { isDaemon = true }.start()
        }
        asks = false
        return ""
    }

    private fun wrong(password: String) = hasPassword && Wrap.openWithPassword(read()!!.getJSONObject("password"), password) == null

    /** Sets the password or changes it from [old]. */
    @Synchronized
    fun setPassword(old: String, new: String): String = said {
        if (wrong(old)) return "The current password is wrong"
        if (new.length < 6) return "Use at least 6 characters"
        val k = key
        if (k == null) {
            // This phone's key store does not work, so only the password can hold the key.
            if (file.exists()) return "Monke’s key is missing: $problem"
            val made = ByteArray(32).also(SecureRandom()::nextBytes)
            write(JSONObject().put("password", Wrap.closeWithPassword(made, new)))
            use(made)
            strict = true
        } else write((read() ?: JSONObject()).put("password", Wrap.closeWithPassword(k, new)))
        hasPassword = true
    }

    @Synchronized
    fun removePassword(old: String): String = said {
        if (wrong(old)) return "The current password is wrong"
        val o = read()!!
        if (!o.has("phone")) o.put("phone", closedByPhone(key!!))
        o.remove("password")
        o.remove("when_left")
        write(o)
        hasPassword = false
        strict = false
        whenLeft = false
    }

    @Synchronized
    fun askAlways(on: Boolean): String = said {
        val o = read()!!
        if (on) o.remove("phone") else o.put("phone", closedByPhone(key!!))
        write(o)
        strict = on
    }

    @Synchronized
    fun askWhenLeft(on: Boolean): String = said {
        write(read()!!.put("when_left", on))
        whenLeft = on
    }

    private inline fun said(what: () -> Unit): String = runCatching(what).exceptionOrNull()?.let { it.message ?: it.javaClass.simpleName }.orEmpty()

    fun lock() {
        if (hasPassword) asks = true
    }

    fun left() {
        if (whenLeft) lock()
    }

    /** Without the password: what was encrypted is deleted, and there is a new key. */
    fun reset(): String = said {
        synchronized(this) { forget().let { if (it.isNotEmpty()) return it } }
        askPhone()
        asks = false
    }

    private fun forget(): String = said {
        Native.dropSealed().let { if (it.isNotEmpty()) return it }
        check(!file.exists() || file.delete()) { "vault.json could not be deleted" }
        runCatching { KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(ALIAS) }
        key = null
        ready = false
        hasPassword = false
        strict = false
        whenLeft = false
        tries = 0
        problem = ""
    }

    /** For a key that seemed lost: the old one if the phone gives it after all, else a new one. */
    fun startAnew(): String {
        if (file.exists()) askPhone()
        return if (key != null) "" else reset()
    }

    /** There is no key yet, so a master password can make one. */
    val none get() = !file.exists()
}
