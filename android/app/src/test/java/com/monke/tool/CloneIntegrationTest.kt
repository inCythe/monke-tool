package com.monke.tool

import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.security.MessageDigest
import java.util.Base64
import java.util.zip.ZipFile

/** Optional local fixture test: MONKE_TEST_APK points to a supplied original APK. */
class CloneIntegrationTest {
    private val png = Base64.getDecoder().decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aY1cAAAAASUVORK5CYII=")
    private fun digest(z: ZipFile, name: String): String = z.getInputStream(z.getEntry(name)).use { input ->
        val md = MessageDigest.getInstance("SHA-256"); val buffer = ByteArray(65536)
        while (true) { val n = input.read(buffer); if (n < 0) break; md.update(buffer, 0, n) }
        md.digest().joinToString("") { "%02x".format(it) }
    }
    @Test fun loginSupportUpgradePreservesExistingClonePayloads() {
        val source = System.getenv("MONKE_TEST_CLONE_APK")?.let(::File)
        assumeTrue("Needs a supplied compatible clone APK", source?.isFile == true)
        val parts = loadCloneParts { File("src/main/assets/cloner", it).inputStream() }
        val directory = Files.createTempDirectory("monke-login-support-test-").toFile()
        try {
            val output = File(directory, "upgraded.apk")
            val previous = System.getenv("MONKE_TEST_PREVIOUS_MONKE_APK")?.let(::File)
            if (previous?.isFile == true) {
                val oldDex = ZipFile(previous).use { it.getInputStream(it.getEntry("assets/cloner/login.dex")).readBytes() }
                val legacy = File(directory, "legacy.apk")
                val legacyParts = loadCloneParts { name ->
                    if (name == "login.dex") oldDex.inputStream() else File("src/main/assets/cloner", name).inputStream()
                }
                buildLoginSupport(source!!, legacy, legacyParts)
                buildLoginSupport(legacy, output, parts)
                ZipFile(output).use { after ->
                    val dex = after.entries().asSequence().filter { it.name.matches(Regex("classes[0-9]*\\.dex")) }.map { after.getInputStream(it).readBytes() }.toList()
                    assertEquals(1, dex.count { it.contentEquals(parts.loginDex) })
                    assertEquals(0, dex.count { it.contentEquals(oldDex) })
                }
            } else buildLoginSupport(source!!, output, parts)
            ZipFile(source).use { before -> ZipFile(output).use { after ->
                for (entry in before.entries()) if (entry.name != "AndroidManifest.xml" && !entry.name.startsWith("META-INF/"))
                    assertEquals("Existing clone payload changed: ${entry.name}", digest(before, entry.name), digest(after, entry.name))
                assertEquals(readApkInfo(before.getInputStream(before.getEntry("AndroidManifest.xml")).readBytes()).pkg,
                    readApkInfo(after.getInputStream(after.getEntry("AndroidManifest.xml")).readBytes()).pkg)
            } }
            assertTrue(sourceHasTestKey(output))
            // Reinstalling known login support replaces its DEX rather than adding
            // a duplicate provider/class. This is the path used by 0.15.4 upgrades.
            val again = File(directory, "upgraded-again.apk")
            buildLoginSupport(output, again, parts)
            ZipFile(output).use { before -> ZipFile(again).use { after ->
                assertEquals(before.entries().asSequence().map { it.name }.toSet(), after.entries().asSequence().map { it.name }.toSet())
                for (entry in before.entries()) if (!entry.name.startsWith("META-INF/"))
                    assertEquals("Repeat login upgrade changed ${entry.name}", digest(before, entry.name), digest(after, entry.name))
            } }
        } finally { directory.deleteRecursively() }
    }
    @Test fun originalContentSurvivesHeadlessAndFloatingCloneWithNewIcon() {
        val src = System.getenv("MONKE_TEST_APK")?.let(::File)
        assumeTrue("Needs a supplied original APK", src?.isFile == true)
        val assets = File("src/main/assets/cloner")
        val parts = loadCloneParts { File(assets, it).inputStream() }
        val folder = Files.createTempDirectory("monke-clone-test-").toFile()
        try {
            val out = File(folder, "clone.apk")
            val job = jobOf(1, mapOf("package" to "astral.testclone", "headless" to true, "floating" to true))
            val icons = CloneIcons { _, _, _ -> mapOf("res/drawable/monke_clone_icon_1.png" to png) }
            buildClone(src!!, out, job, parts, icons, { _, _ -> }, { false })
            ZipFile(src).use { before -> ZipFile(out).use { after ->
                assertEquals(job.pkg, readApkInfo(after.getInputStream(after.getEntry("AndroidManifest.xml")).readBytes()).pkg)
                assertArrayEquals(png, after.getInputStream(after.getEntry("res/drawable/monke_clone_icon_1.png")).readBytes())
                assertNotNull(after.getEntry("lib/arm64-v8a/libmonke_visual_jobs.so"))
                for (entry in before.entries()) if (entry.name.endsWith(".dex") || entry.name.startsWith("assets/") || entry.name.startsWith("lib/"))
                    assertEquals("Original content changed: ${entry.name}", digest(before, entry.name), digest(after, entry.name))
                val added = after.entries().asSequence().filter { it.name.matches(Regex("classes[0-9]*\\.dex")) }.count() -
                    before.entries().asSequence().filter { it.name.matches(Regex("classes[0-9]*\\.dex")) }.count()
                assertEquals(3, added)
            } }
            val sdk = System.getenv("ANDROID_HOME") ?: "C:/Users/inCythe/Android/Sdk"
            val aapt = File(sdk, "build-tools/35.0.0/aapt2.exe")
            assumeTrue("aapt2 not installed", aapt.isFile)
            for (what in listOf("badging", "resources")) {
                val process = ProcessBuilder(aapt.path, "dump", what, out.path).redirectErrorStream(true).start()
                val text = process.inputStream.bufferedReader().readText()
                assertEquals(text.takeLast(3000), 0, process.waitFor())
                if (what == "resources") assertTrue(text.contains("drawable/monke_clone_icon"))
                else {
                    assertTrue(text.contains("astral.testclone"))
                    assertTrue("Icon does not resolve: $text", text.contains("res/drawable/monke_clone_icon_1.png"))
                }
            }
        } finally { folder.deleteRecursively() }
    }
}
