package com.monke.tool

import org.junit.Assert.*
import org.junit.Test

class ResourceCoreTest {
    @Test fun percentagesUseWholeDeviceCapacityAndHandleUnavailableDenominators() {
        assertEquals(12.5, resourceShare(1.0, 8.0)!!, 0.0001)
        assertEquals(6.25, resourceShare(512.0, 8192.0)!!, 0.0001)
        assertNull(resourceShare(null, 8.0))
        assertNull(resourceShare(1.0, 0.0))
        assertNull(resourceShare(Double.NaN, 8.0))
        assertEquals(100.0, resourceShare(9.0, 8.0)!!, 0.0001)
    }
    private fun stat(name: String = "worker ) name", start: Long = 42, user: Long = 100, system: Long = 50): String {
        val fields = MutableList(22) { "0" }
        fields[0] = "R"; fields[11] = "$user"; fields[12] = "$system"; fields[19] = "$start"; fields[21] = "123"
        return "27 ($name) " + fields.joinToString(" ")
    }
    @Test fun processNamesCanContainSpacesAndClosingParentheses() {
        assertEquals(ProcReading(27, 42, 150, 123), parseProcStat(27, stat()))
        assertNull(parseProcStat(27, "broken"))
    }
    @Test fun cpuUsesTicksAndWallTimeWithKernelFrequency() {
        val before = parseProcStat(27, stat())!!
        val after = parseProcStat(27, stat(user = 200))!!
        assertEquals(0.5, processCores(before, after, 2000, 100)!!, 0.0001)
        assertEquals(2.0, processCores(before, after, 500, 100)!!, 0.0001)
    }
    @Test fun restartPidReuseAndClockResetNeverInventCpuSpikes() {
        val before = parseProcStat(27, stat())!!
        assertNull(processCores(before, before.copy(start = 99), 2000, 100))
        assertNull(processCores(before, before.copy(pid = 28), 2000, 100))
        assertNull(processCores(before, before.copy(ticks = 1), 2000, 100))
        assertNull(processCores(before, before, 0, 100))
        assertNull(processCores(null, before, 2000, 100))
    }
    @Test fun guestTicksAreNotCountedTwice() {
        assertEquals(CpuReading(360, 90, 80), parseCpuStat("cpu 10 20 30 40 50 60 70 80 200 300\ncpu0 0 0 0 0"))
        assertEquals(50, cpuPercent(CpuReading(100, 40), CpuReading(200, 90)))
        assertNull(cpuPercent(CpuReading(100, 40), CpuReading(99, 40)))
    }
    @Test fun hostStealIsSeparateFromGuestCpuWork() {
        val before = CpuReading(100, 20, 10)
        val after = CpuReading(200, 40, 55)
        assertEquals(35, cpuPercent(before, after))
        assertEquals(45, cpuStealPercent(before, after))
        assertNull(cpuStealPercent(before, before))
    }
    @Test fun recentsMiniatureCannotReplaceFullPreviewCrop() {
        assertTrue(stablePreviewArea(Area(0, 0, 1280, 720), 1280, 720, false))
        assertTrue(stablePreviewArea(Area(0, 80, 1280, 800), 1280, 800, true))
        assertFalse(stablePreviewArea(Area(0, 0, 640, 360), 1280, 720, false))
        assertFalse(stablePreviewArea(Area(32, 18, 1248, 702), 1280, 720, false))
        assertFalse(stablePreviewArea(Area(40, 0, 1240, 400), 1280, 720, false))
        assertFalse(stablePreviewArea(Area(0, 0, 1281, 720), 1280, 720, false))
    }
    @Test fun headlessOptionsAndEmptyCloneListRoundTrip() {
        val set = readCloneSet("""{"defaults":{"headless":true},"clones":{"A":{},"B":{"headless":false}}}""")
        assertTrue(jobsOf(set)[0].headless); assertFalse(jobsOf(set)[1].headless)
        val empty = set.copy(clones = sortedMapOf())
        assertEquals(empty, readCloneSet(writeCloneSet(empty), empty = true))
        assertTrue(DEFAULT_CLONE_SET.defaults["floating"] != true)
    }
    @Test fun iconResourceAppendPreservesExistingStyledStrings() {
        fun buffer(b: ByteArray) = java.nio.ByteBuffer.wrap(b).order(java.nio.ByteOrder.LITTLE_ENDIAN)
        val pool = ByteArray(52)
        buffer(pool).apply {
            putShort(1).putShort(28).putInt(52).putInt(1).putInt(1).putInt(0x101).putInt(36).putInt(40)
            putInt(0).putInt(0).put(byteArrayOf(1, 1, 65, 0)).putInt(-1).putInt(-1).putInt(-1)
        }
        val original = ByteArray(64)
        buffer(original).putShort(2).putShort(12).putInt(64).putInt(0).put(pool)
        val (out, id) = addCloneIconResource(original, "astral.test", "res/drawable/monke_clone_icon_1.png")
        assertEquals(0x92010000.toInt(), id)
        val b = buffer(out)
        val start = b.getInt(12 + 20)
        val styles = b.getInt(12 + 24)
        assertEquals(2, b.getInt(12 + 8))
        assertEquals(1, b.getInt(12 + 12))
        assertEquals(0x100, b.getInt(12 + 16))
        assertEquals(0, b.getInt(12 + 36)) // original span offset after two string offsets
        assertArrayEquals(byteArrayOf(1, 1, 65, 0), out.copyOfRange(12 + start, 12 + start + 4))
        assertArrayEquals(pool.copyOfRange(40, 52), out.copyOfRange(12 + styles, 12 + styles + 12))
    }
}
