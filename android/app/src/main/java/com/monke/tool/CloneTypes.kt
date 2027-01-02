package com.monke.tool

import java.security.PrivateKey
import java.security.cert.X509Certificate
import java.util.SortedMap

/**
 * What the parts of the Client Cloner share. It is the phone's version of the
 * AppCloner project (`clone.py`, `folders.py`, `icon/`) and must make the same
 * clones. Everything but the icon and the page is plain JVM code, so it can be
 * checked on the PC.
 */
internal class CloneError(message: String) : Exception(message)

/** The original Roblox app. */
internal const val ROBLOX = "com.roblox.client"

/** Options by their name in clones.json: folder, floating, regular, label, package, keep_icon, target_sdk. */
internal typealias CloneOptions = Map<String, Any>

/** clones.json: what holds for every clone, and per clone number (1 = A) what differs. */
internal data class CloneSet(val defaults: CloneOptions, val clones: SortedMap<Int, CloneOptions>)

/** Everything about one clone. */
internal data class CloneJob(
    val number: Int,
    val label: String,
    val pkg: String,
    /** File name without ".apk", safe everywhere. */
    val file: String,
    /** The executor's folder, null for the shared one. */
    val folder: String?,
    /** The folder is meant for this clone only. */
    val own: Boolean,
    val floating: Boolean,
    val regular: Boolean,
    val keepIcon: Boolean,
    val targetSdk: Int?,
    val headless: Boolean = false,
)

/** The cloner's own files, from assets/cloner. */
internal class CloneParts(
    val floatDex: ByteArray,
    val key: PrivateKey,
    val cert: X509Certificate,
    val headlessDex: ByteArray = byteArrayOf(),
    val headlessLibrary: ByteArray = byteArrayOf(),
    val supportedEngines: Set<String> = emptySet(),
    val loginDex: ByteArray = byteArrayOf(),
)

/** Makes the icon files of clone [number]: file name to PNG. Empty when this version keeps its icon elsewhere. */
internal fun interface CloneIcons {
    fun replacements(names: List<String>, read: (String) -> ByteArray, number: Int): Map<String, ByteArray>
}
