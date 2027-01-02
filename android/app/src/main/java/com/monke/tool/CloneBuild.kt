package com.monke.tool

import com.android.apksig.ApkSigner
import com.android.apksig.ApkVerifier
import com.android.apksig.DefaultApkSignerEngine
import com.android.apksig.apk.ApkUtils
import com.android.apksig.util.DataSink
import com.android.apksig.util.DataSinks
import com.android.apksig.util.DataSource
import com.android.apksig.util.DataSources
import com.android.apksig.util.RunnablesExecutor
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.spec.PKCS8EncodedKeySpec
import java.util.concurrent.CancellationException

/**
 * The public AOSP test certificate used by this cloner. Signing identity can
 * affect ANDROID_ID; an executor's own HWID algorithm is not assumed here.
 */
private const val CERT_SHA256 = "a40da80a59d170caa950cf15c18c454d47a39b26989d8b640ecd745ba71bf5dc"

private val PACKAGE = Regex("[A-Za-z][A-Za-z0-9_]*(\\.[A-Za-z][A-Za-z0-9_]*)+")

/** Reads the cloner's own files; [open] gets their names in assets/cloner. */
internal fun loadCloneParts(open: (String) -> InputStream): CloneParts {
    fun bytes(name: String) = open(name).use { it.readBytes() }
    return CloneParts(
        floatDex = bytes("floating.dex"),
        loginDex = bytes("login.dex"),
        headlessDex = bytes("headless.dex"),
        headlessLibrary = bytes("libmonke_visual_jobs.so"),
        supportedEngines = bytes("profiles.tsv").toString(Charsets.UTF_8).lineSequence()
            .filter { it.isNotBlank() && !it.startsWith("#") }.map { it.split(Regex("\\s+"))[0] }.toSet(),
        key = KeyFactory.getInstance("RSA").generatePrivate(PKCS8EncodedKeySpec(bytes("testkey.pk8"))),
        cert = bytes("testkey.x509.pem").inputStream().use {
            CertificateFactory.getInstance("X.509").generateCertificate(it) as X509Certificate
        },
    )
}

private fun sha256(c: X509Certificate) =
    MessageDigest.getInstance("SHA-256").digest(c.encoded).joinToString("") { "%02x".format(it) }

/** Reports what is read through it, so that signing and checking can show progress and be stopped. */
private class Watched(private val from: DataSource, private val step: (Long) -> Unit) : DataSource {
    override fun size() = from.size()
    override fun slice(offset: Long, size: Long) = Watched(from.slice(offset, size), step)

    override fun feed(offset: Long, size: Long, sink: DataSink) {
        var at = 0L
        while (at < size) {
            val n = minOf(size - at, 1L shl 20)
            step(n)
            from.feed(offset + at, n, sink)
            at += n
        }
    }

    override fun getByteBuffer(offset: Long, size: Int): ByteBuffer {
        step(size.toLong())
        return from.getByteBuffer(offset, size)
    }

    override fun copyTo(offset: Long, size: Int, dest: ByteBuffer) {
        step(size.toLong())
        from.copyTo(offset, size, dest)
    }
}

/** Counts bytes into a share of [total]. */
private class Meter(private val total: Long, private val progress: (Float) -> Unit, private val cancelled: () -> Boolean) {
    private var done = 0L

    fun step(n: Long) {
        if (cancelled()) throw CancellationException()
        done += n
        progress((done.toFloat() / total).coerceAtMost(1f))
    }
}

/**
 * Same as `apksigner sign --v4-signing-enabled false`: which schemes are used depends on the APK's minSdk.
 * With an engine of our own, because apksig's usual one works in several threads and waits forever when
 * one of them fails (a stop, a full memory, a read error).
 */
private fun sign(raw: File, done: File, parts: CloneParts, progress: (Float) -> Unit, cancelled: () -> Boolean) {
    // Read once to copy, then once each for the v2 and the v3 signature.
    val meter = Meter(raw.length() * 3, progress, cancelled)
    val minSdk = ApkZip(raw).use {
        ApkUtils.getMinSdkVersionFromBinaryAndroidManifest(ByteBuffer.wrap(it.read("AndroidManifest.xml")))
    }
    // The name ends up in META-INF, as the PC tool takes it from the key's file name.
    val signer = DefaultApkSignerEngine.SignerConfig.Builder("testkey", parts.key, listOf(parts.cert)).build()
    val engine = DefaultApkSignerEngine.Builder(listOf(signer), minSdk).build()
    engine.setExecutor(RunnablesExecutor.SINGLE_THREADED)
    RandomAccessFile(raw, "r").use { from ->
        RandomAccessFile(done, "rw").use { to ->
            to.setLength(0)
            ApkSigner.Builder(engine)
                .setInputApk(Watched(DataSources.asDataSource(from), meter::step))
                .setOutputApk(DataSinks.asDataSink(to), Watched(DataSources.asDataSource(to), meter::step))
                .build()
                .sign()
        }
    }
}

/** SHA-256 of the certificates the APK is signed with. A broken signature is an error. */
private fun certificates(apk: File, progress: (Float) -> Unit = {}, cancelled: () -> Boolean = { false }): Set<String> =
    RandomAccessFile(apk, "r").use { raf ->
        val meter = Meter(raf.length().coerceAtLeast(1), progress, cancelled)
        val r = ApkVerifier.Builder(Watched(DataSources.asDataSource(raf), meter::step)).build().verify()
        if (!r.isVerified) throw CloneError("the signature of ${apk.name} is not valid: ${r.allErrors.firstOrNull() ?: "unknown reason"}")
        r.signerCertificates.map(::sha256).toSet()
    }

/** Reports certificate equality, not a guarantee about an executor's device ID. */
internal fun sourceHasTestKey(apk: File): Boolean = readable { certificates(apk) == setOf(CERT_SHA256) }

/** Whatever a damaged APK or a full disk sets off becomes a [CloneError]. */
private fun <T> readable(work: () -> T): T = try {
    work()
} catch (e: CloneError) {
    throw e
} catch (e: CancellationException) {
    throw e
} catch (e: IOException) {
    throw CloneError("reading or writing failed: ${e.message ?: e}")
} catch (e: OutOfMemoryError) {
    throw CloneError("not enough memory")
} catch (e: Exception) {
    throw CloneError("this APK is damaged or not supported: ${e.message ?: e}")
}

/** Looks at the finished file, so that only a good APK gets the final name. */
private fun check(apk: File, pkg: String, progress: (Float) -> Unit, cancelled: () -> Boolean) {
    ApkZip(apk).use { z ->
        z.misaligned()?.let { throw CloneError("$it is not aligned in the clone") }
        val got = readApkInfo(z.read("AndroidManifest.xml")).pkg
        if (got != pkg) throw CloneError("the clone's package is $got, expected $pkg")
    }
    if (certificates(apk, progress, cancelled) != setOf(CERT_SHA256)) throw CloneError("the clone is signed with the wrong certificate")
}

/**
 * Makes the clone [job] of the APK [src] as [dst]. [progress] gets what is being done and the share of the whole
 * build. [cancelled] true ends it with a CancellationException. Only a checked APK gets the name
 * [dst]; an older file there stays until then.
 */
internal fun buildClone(
    src: File, dst: File, job: CloneJob, parts: CloneParts, icons: CloneIcons,
    progress: (step: String, share: Float) -> Unit, cancelled: () -> Boolean,
) {
    var stopped = false
    val stop = { if (cancelled()) stopped = true; stopped }
    val raw = File(dst.path + ".raw")
    val done = File(dst.path + ".part")
    try {
        readable {
            if (!PACKAGE.matches(job.pkg)) throw CloneError("not a valid package name: ${job.pkg}")
            if (src.canonicalFile == dst.canonicalFile) throw CloneError("the clone would overwrite the original")
            progress("Preparing", 0f)
            val replace = LinkedHashMap<String, ByteArray>()
            ApkZip(src).use { z ->
                if ("cloneSettings.json" in z.names) throw CloneError("This APK already contains App Cloner modifications. Choose the original Delta APK to avoid nesting clone runtimes.")
                if (job.headless) {
                    if (parts.headlessDex.isEmpty() || parts.headlessLibrary.isEmpty()) throw CloneError("Headless assets are missing")
                    val digest = java.util.zip.ZipFile(src).use { zip ->
                        val entry = zip.getEntry("lib/arm64-v8a/libroblox.so") ?: throw CloneError("Headless requires the ARM64 Roblox engine")
                        val md = MessageDigest.getInstance("SHA-256")
                        zip.getInputStream(entry).use { input ->
                            val buffer = ByteArray(65536)
                            while (true) {
                                if (stop()) throw CancellationException()
                                val n = input.read(buffer); if (n < 0) break; md.update(buffer, 0, n)
                            }
                        }
                        md.digest().joinToString("") { "%02x".format(it) }
                    }
                    if (digest !in parts.supportedEngines) throw CloneError("This engine has no verified headless profile. Disable Native headless or choose a supported original APK.")
                    if (z.names.any { it.startsWith("lib/") && it.endsWith("/libroblox.so") && it != "lib/arm64-v8a/libroblox.so" })
                        throw CloneError("Headless currently supports ARM64-only APKs")
                }
                val images = if (job.keepIcon) emptyMap() else icons.replacements(z.names, z::read, job.number)
                val manifest = z.read("AndroidManifest.xml")
                val old = readApkInfo(manifest).pkg
                if (old != ROBLOX) throw CloneError("Choose the original com.roblox.client APK instead of cloning an existing clone")
                val resources = patchResources(z.read("resources.arsc"), old, job.pkg)
                val icon = images.keys.singleOrNull()?.let { addCloneIconResource(resources, job.pkg, it) }
                replace["AndroidManifest.xml"] =
                    patchManifest(manifest, job.pkg, job.label, !job.regular, job.targetSdk, job.floating, images.isNotEmpty(), icon?.second, job.headless)
                replace["resources.arsc"] = icon?.first ?: resources
                var slot = 2
                fun nextDex(): String { while ("classes$slot.dex" in z.names || "classes$slot.dex" in replace) slot++; return "classes${slot++}.dex" }
                if (job.floating) nextDex() // reserved by writeApk for floating code
                replace[nextDex()] = parts.loginDex
                if (job.headless) {
                    replace[nextDex()] = parts.headlessDex
                    replace["lib/arm64-v8a/libmonke_visual_jobs.so"] = parts.headlessLibrary
                }
                replace.putAll(images)
                if (stop()) throw CancellationException()
                job.folder?.let { replace.putAll(folderReplacements(z.names, z::read, it)) }
                if (stop()) throw CancellationException()
            }
            if (stop()) throw CancellationException()
            dst.absoluteFile.parentFile?.mkdirs()
            val none = emptySet<String>()
            writeApk(
                src, raw, replace, none, none,
                if (job.floating) parts.floatDex else null, { progress("Copying", 0.05f + 0.3f * it) }, stop,
            )
            replace.clear()
            sign(raw, done, parts, { progress("Signing", 0.35f + 0.45f * it) }, stop)
            raw.delete()
            check(done, job.pkg, { progress("Checking", 0.8f + 0.2f * it) }, stop)
            if (stop()) throw CancellationException()
            Files.move(done.toPath(), dst.toPath(), StandardCopyOption.REPLACE_EXISTING)
            progress("Done", 1f)
        }
    } catch (e: Exception) {
        // apksig wraps some errors, so a stop may arrive as another one.
        throw if (stopped) CancellationException("cancelled") else e
    } finally {
        raw.delete()
        done.delete()
    }
}

/** Adds only the login bridge to a compatible installed clone; preserves all original entries. */
internal fun buildLoginSupport(src: File, dst: File, parts: CloneParts) {
    if (!sourceHasTestKey(src)) throw CloneError("Cookie login needs a Monke-built clone. This app uses a different signing certificate.")
    val raw = File(dst.path + ".raw")
    try {
        val pkg: String
        val replacement = LinkedHashMap<String, ByteArray>()
        ApkZip(src).use { z ->
            val manifest = z.read("AndroidManifest.xml")
            pkg = readApkInfo(manifest).pkg
            replacement["AndroidManifest.xml"] = addCookieManifest(manifest, pkg)
            fun dexHash(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
            val known = setOf("331fc4c0e02415a7a5f4fce4a596b7931f10fa11c919b9e5b4183ec70d3858b8", dexHash(parts.loginDex))
            if (hasCookieManifest(manifest, pkg)) {
                val existing = z.names.filter { it.matches(Regex("classes[0-9]*\\.dex")) }.filter { dexHash(z.read(it)) in known }
                if (existing.size != 1) throw CloneError("Unknown login provider version; rebuild this clone from the original APK")
                replacement[existing.single()] = parts.loginDex
            } else {
                var n = 2; while ("classes$n.dex" in z.names) n++
                replacement["classes$n.dex"] = parts.loginDex
            }
        }
        writeApk(src, raw, replacement, emptySet(), emptySet(), null, {}, { false })
        sign(raw, dst, parts, {}, { false })
        check(dst, pkg, {}, { false })
    } finally { raw.delete() }
}
