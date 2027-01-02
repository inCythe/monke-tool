package com.monke.tool

import android.content.Context
import android.net.Uri
import android.os.Bundle
import java.io.File
import org.json.JSONObject

/** Invoked by the native login transaction while monitor launch workers are paused. */
internal object CookieLogin {
    @android.annotation.SuppressLint("StaticFieldLeak") private lateinit var app: Context
    fun initialize(ctx: Context) { app = ctx.applicationContext }

    private fun ensureProvider(pkg: String) {
        if (app.packageManager.resolveContentProvider("$pkg.monke.login", 0) != null) return
        val info = app.packageManager.getApplicationInfo(pkg, 0)
        check(info.splitSourceDirs.isNullOrEmpty()) { "Cookie login requires a full Monke clone APK" }
        val directory = File(app.cacheDir, "login-support").apply { mkdirs() }
        val copied = File(directory, "base.apk")
        val output = File(directory, "login.apk")
        try {
            val original = File(info.sourceDir)
            val source = if (original.canRead()) original else copied.also {
                val error = Native.fetchApk(info.sourceDir, it.path)
                check(error.isEmpty()) { "Could not read this client APK" }
            }
            val parts = loadCloneParts { app.assets.open("cloner/$it") }
            buildLoginSupport(source, output, parts)
            val error = Native.installClone(output.path, pkg)
            check(error.isEmpty()) { error }
            check(app.packageManager.resolveContentProvider("$pkg.monke.login", 0) != null) { "Login support was not installed" }
        } finally { copied.delete(); output.delete(); directory.delete() }
    }

    /** The session never enters shell commands, filenames, preferences or Monke's logs. */
    @JvmStatic fun perform(pkg: String, cookie: String, identity: String): String = try {
        ensureProvider(pkg)
        val closed = Native.closeClient(pkg)
        check(closed.isEmpty()) { closed }
        val user = JSONObject(identity)
        val provider = app.contentResolver.acquireUnstableContentProviderClient(Uri.parse("content://$pkg.monke.login"))
            ?: error("Client login service unavailable")
        try {
            val answer = provider.call("login", null, Bundle().apply {
                putString("cookie", cookie); putLong("id", user.getLong("id"))
                putString("name", user.getString("name")); putString("displayName", user.getString("displayName"))
            })
            check(answer?.getBoolean("saved") == true) { answer?.getString("error") ?: "Client did not confirm saving the session" }
        } finally {
            provider.close()
            // Stop the provider even after a timeout; discard cached identity and callbacks.
            val stopped = Native.closeClient(pkg)
            check(stopped.isEmpty()) { "Login storage may have changed; close this client before retrying" }
        }
        ""
    } catch (e: Exception) {
        // Only locally generated errors; provider never includes session values.
        when (e) {
            is CloneError -> e.message ?: "This client does not support cookie login"
            is IllegalStateException -> e.message ?: "Client login could not finish"
            else -> "Client login support could not be prepared"
        }
    }
}
