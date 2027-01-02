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
                assertEquals(2, added)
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
