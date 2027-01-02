package com.monke.tool

import org.junit.Assert.*
import org.junit.Test

class ClientUiCoreTest {
    private val before = VisualSample(42, 1000, 100, 90, 20, 20)
    private val after = VisualSample(42, 3000, 130, 120, 50, 50)
    private fun report(a: VisualSample = after, b: VisualSample? = before, reduced: Boolean = true) =
        visualReport(b, a, true, reduced, true, false, 0)

    @Test fun sideCardsContainEveryActionAndAnInsetAtBothEnds() {
        for (pictures in listOf(true, false)) for (count in listOf(5, 7, 12)) {
            val button = if (pictures) 26 else 20
            val gap = if (pictures) 4 else 2
            assertTrue(cardMinimumHeight(count, true, pictures, false) >= count * button + (count - 1) * gap + 24)
        }
    }
    @Test fun bottomCardsAllowAThirdTextRowAndASecondIconRow() {
        assertTrue(cardMinimumHeight(7, false, true, false) >= 144 + 3 * 28 + 2 * 5)
        assertTrue(cardMinimumHeight(7, false, true, true) > cardMinimumHeight(6, false, true, true))
    }
    @Test fun runningClientsWorkWithoutMonitoringButDeadClientsAreNotTargeted() {
        assertEquals(mapOf("astral.A" to true), headlessTargets(setOf("astral.A"), emptySet(), null))
        assertEquals(mapOf("astral.A" to false), headlessTargets(setOf("astral.A"), emptySet(), "astral.A"))
        assertTrue(headlessTargets(emptySet(), setOf("stale.client"), null).isEmpty())
        assertEquals(mapOf("astral.A" to true), headlessTargets(null, setOf("astral.A"), null))
    }
    @Test fun activeRequiresNewPairedSkipsInsteadOfHistoricalTotals() {
        assertEquals(HeadlessPhase.Active, report().phase)
        assertEquals(HeadlessPhase.Waiting, report(after.copy(skippedDraw = 20)).phase)
        assertEquals(HeadlessPhase.Waiting, report(after.copy(skippedPrepare = 20)).phase)
        assertEquals(HeadlessPhase.Waiting, report(before.copy(at = 3000)).phase)
        assertEquals(HeadlessPhase.Waiting, report(reduced = false).phase)
    }
    @Test fun restartsMissingSamplesAndLongGapsCannotConfirmHeadless() {
        assertEquals(HeadlessPhase.Waiting, report(b = null).phase)
        assertEquals(HeadlessPhase.Waiting, report(after.copy(pid = 99)).phase)
        assertEquals(HeadlessPhase.Waiting, report(after.copy(at = 9000)).phase)
        assertEquals(HeadlessPhase.Waiting, report(after.copy(skippedPrepare = 131)).phase)
    }
    @Test fun initializationAndOpeningNeverShowActive() {
        assertEquals(HeadlessPhase.Starting, visualReport(before, after, true, false, false, false, 0).phase)
        assertEquals(HeadlessPhase.Normal, visualReport(before, after, false, false, true, false, 0).phase)
        assertEquals(HeadlessPhase.Unsupported, visualReport(before, after, true, true, true, true, 2).phase)
    }
    @Test fun staleUiCannotRetainTheGreenIndicator() {
        val active = report().copy(at = 1000)
        assertTrue(freshHeadless(active, 6999))
        assertFalse(freshHeadless(active, 7001))
        assertFalse(freshHeadless(active, 999))
    }
    @Test fun compatibilityWaitsForBothConfiguredTimeAndNormalCalls() {
        val warm = HeadlessWarmup(42, 1000, 100)
        val sample = VisualSample(42, 30_000, 320, 320, 100, 100) // 120 new normal prepares
        assertFalse(compatibleHeadlessReady(warm, sample, 30_999))
        assertTrue(compatibleHeadlessReady(warm, sample, 31_000))
        assertFalse(compatibleHeadlessReady(warm, sample.copy(prepare = 319), 31_000))
        assertFalse(compatibleHeadlessReady(warm, sample.copy(pid = 99), 31_000))
        assertTrue(compatibleHeadlessReady(warm, sample, 6000, delayMs = 5000, prepareCalls = 50))
        assertFalse(compatibleHeadlessReady(warm, sample.copy(skippedPrepare = 220), 31_000))
    }
}
