package com.monke.tool

import android.content.Context
import android.os.Build
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/** One ZIP with the Roblox logs of [clients] and Monke's own Activity. Not for the main thread. */
internal object RobloxLogs {
    /** Where it was saved. Throws with the reason. [activity] is only for when the file with all of it can't be had. */
    fun save(ctx: Context, clients: List<Client>, activity: List<LogLine>, version: String): String {
        val dir = File(ctx.cacheDir, "logs")
        dir.deleteRecursively()
        dir.mkdirs()
        try {
            val now = Date()
            val at = SimpleDateFormat("yyyy-MM-dd HH-mm-ss", Locale.US).format(now)
            val about = StringBuilder("Monke $version, Android ${Build.VERSION.RELEASE}, saved $at (${now.time / 1000})\n\n")
            val folders = clients.map { c ->
                val name = "${c.letter} ${c.pkg}"
                val said = Native.collectLogs(c.pkg, File(dir, name).path)
                val count = said.toIntOrNull() ?: 0
                about.append("$name: ${c.status}, ${if (said.startsWith("ERR ")) said.drop(4) else "$count logs"}\n")
                if (count > 0) name else null
            }.filterNotNull()
            if (folders.isEmpty()) error(if (clients.size == 1) "this client has no logs yet" else "no client has logs yet")
            val journal = File(dir, "activity.txt")
            val missing = Native.saveActivity(journal.path)
            about.append(if (missing.isEmpty()) "\nTimes in monke-activity.txt are UTC, as in Roblox's logs.\n" else "\nThe Activity file is missing, $missing. These are the lines of the Activity page.\n")
            val zip = File(dir, "logs.zip")
            ZipOutputStream(zip.outputStream().buffered()).use { z ->
                fun add(name: String, write: () -> Unit) {
                    z.putNextEntry(ZipEntry(name))
                    write()
                    z.closeEntry()
                }
                add("about.txt") { z.write(about.toString().toByteArray()) }
                add("monke-activity.txt") {
                    if (missing.isEmpty()) journal.inputStream().use { it.copyTo(z) }
                    else z.write(activity.joinToString("\n") { "${it.at}  ${it.level}  ${it.msg}" }.toByteArray())
                }
                folders.forEach { f ->
                    File(dir, f).listFiles().orEmpty().sortedBy { it.name }.forEach { log -> add("$f/${log.name}") { log.inputStream().use { it.copyTo(z) } } }
                }
            }
            val name = "$at ${if (clients.size == 1) folders[0] else "all clients"}"
            Native.saveLogs(zip.path, name).let { if (it.isNotEmpty()) error(it) }
            return "Download/Monke Logs/$name.zip"
        } finally {
            dir.deleteRecursively()
        }
    }
}
