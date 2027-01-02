package com.monke.tool

import android.content.Context
import android.net.Uri
import android.os.Bundle
import java.io.File

/** Invoked by the native login transaction while monitor launch workers are paused. */
internal object CookieLogin {
    @android.annotation.SuppressLint("StaticFieldLeak") private lateinit var app: Context
    fun initialize(ctx: Context) { app = ctx.applicationContext }

    private fun hasProvider(pkg: String): Boolean {
        val provider = app.packageManager.resolveContentProvider("$pkg.monke.login", 0) ?: return false
        check(provider.packageName == pkg && provider.name == "astral.login.CookieControl") {
            "Another app owns this client's login authority"
        }
        return runCatching {
            app.contentResolver.acquireUnstableContentProviderClient(Uri.parse("content://$pkg.monke.login"))?.use {
                it.call("support", null, null)?.getInt("protocol", 0) ?: 0
            }?.let { it >= 2 } ?: false
        }.getOrDefault(false)
    }

    private fun ensureProvider(pkg: String) {
        if (hasProvider(pkg)) return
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
            check(hasProvider(pkg)) { "Login support was not installed" }
        } finally { copied.delete(); output.delete(); directory.delete() }
    }

    /** The session never enters shell commands, filenames, preferences or Monke's logs. */
    @JvmStatic fun perform(pkg: String, cookie: String): String = try {
        ensureProvider(pkg)
        val closed = Native.closeClient(pkg)
        check(closed.isEmpty()) { closed }
        val provider = app.contentResolver.acquireUnstableContentProviderClient(Uri.parse("content://$pkg.monke.login"))
            ?: error("Client login service unavailable")
        try {
            val answer = provider.call("login", null, Bundle().apply {
                putString("cookie", cookie)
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
