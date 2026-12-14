package design.selfware.substrate

import design.selfware.substrate.ui.AndroidShareIntentAdapter
import design.selfware.substrate.ui.CalmPrimaryAction
import design.selfware.substrate.ui.InboundOsEntryPayload
import design.selfware.substrate.ui.InboundPayloadKind
import design.selfware.substrate.ui.InboundSanitizationVerdict
import design.selfware.substrate.ui.OsEntryPointSource
import design.selfware.substrate.ui.QuickSettingsTileBridge
import design.selfware.substrate.ui.UniversalCommandCategory
import design.selfware.substrate.ui.UniversalCommandCategoryFilter
import design.selfware.substrate.ui.UniversalCommandPaletteEngine
import design.selfware.substrate.ui.UniversalCommandPaletteState
import design.selfware.substrate.ui.UniversalCommandPaletteTokens
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * JVM unit test suite mirroring iOS `UniversalCommandPaletteAndIntentsTests.swift` 1:1 to verify
 * bit-exact cross-platform parity for the Calm "First-60-Seconds" Home Canvas, Universal Command
 * Palette, 1-Second OS Entry-Point `<UNTRUSTED_SHARE_PAYLOAD>` Sanitizer, Reviewer Demo Mode &
 * 1-Tap Reset, and Compose Material 3 hygiene.
 */
class UniversalCommandPaletteAndIntentsUnitTest {

    @Test
    fun calmFirst60SecondsHomeHides10StudioComplexityUntilOpened() {
        var state = UniversalCommandPaletteState()

        assertTrue(state.isCalmMinimalHomeVisible)
        assertFalse(state.isPaletteOpen)
        assertFalse(state.isStudioDrawerExpanded)
        assertEquals(0, state.visibleStudioDrawerCardCount)
        assertEquals(3, CalmPrimaryAction.entries.size)
        assertEquals(
            listOf(
                "Speak / Transcribe",
                "Pick from 100 Apps & 16 SaaS",
                "Scan / Inspect Offline"
            ),
            CalmPrimaryAction.entries.map { it.title }
        )
        for (action in CalmPrimaryAction.entries) {
            assertEquals(1, action.tapsFromHome)
            assertTrue(action.tapsFromHome <= UniversalCommandPaletteTokens.MAX_TAPS_TO_ANYTHING)
            assertTrue(action.targetStudioIndex in 1..10)
        }

        // Action 1: Speak / Transcribe
        state = state.triggerCalmAction(CalmPrimaryAction.SPEAK_TRANSCRIBE)
        assertEquals("stt_s0_moonshine_command", state.lastLaunchedCommandId)
        assertEquals(1, state.lastLaunchedStudioIndex)
        assertFalse(state.isPaletteOpen)

        // Action 2: Pick from 100 Apps & 16 SaaS
        state = state.triggerCalmAction(CalmPrimaryAction.PICK_APPS_AND_SAAS)
        assertTrue(state.isPaletteOpen)
        assertFalse(state.isCalmMinimalHomeVisible)
        assertEquals(UniversalCommandCategoryFilter.SAAS_REPLACEMENT, state.selectedCategoryFilter)
        assertEquals(16, state.filteredHits.size)

        // Close returns cleanly to Calm Home
        state = state.closePalette()
        assertTrue(state.isCalmMinimalHomeVisible)
        assertEquals(0, state.visibleStudioDrawerCardCount)

        // Action 3: Scan / Inspect Offline
        state = state.triggerCalmAction(CalmPrimaryAction.SCAN_INSPECT_OFFLINE)
        assertEquals("studio_08_vision_self_maintenance", state.lastLaunchedCommandId)
        assertEquals(8, state.lastLaunchedStudioIndex)

        // Progressive disclosure 10-Studio Drawer
        state = state.toggleStudioDrawer()
        assertTrue(state.isStudioDrawerExpanded)
        assertFalse(state.isCalmMinimalHomeVisible)
        assertEquals(10, state.visibleStudioDrawerCardCount)

        state = state.toggleStudioDrawer()
        assertTrue(state.isCalmMinimalHomeVisible)
        assertEquals(0, state.visibleStudioDrawerCardCount)
    }

    @Test
    fun universalCommandPaletteFuzzySearchAndAll10StudiosReachableInAtMost2Taps() {
        val all = UniversalCommandPaletteEngine.allCommands()
        assertEquals(UniversalCommandPaletteTokens.CANONICAL_COMMAND_COUNT, all.size)
        assertEquals(46, all.size)
        assertEquals(46, all.map { it.id }.toSet().size)

        assertEquals(10, all.count { it.category == UniversalCommandCategory.SOVEREIGN_STUDIO })
        assertEquals(16, all.count { it.category == UniversalCommandCategory.SAAS_REPLACEMENT })
        assertEquals(6, all.count { it.category == UniversalCommandCategory.HARDWARE_LAB })
        assertEquals(8, all.count { it.category == UniversalCommandCategory.FRESH_STYLE })
        assertEquals(6, all.count { it.category == UniversalCommandCategory.OFFLINE_TRANSCRIBE })

        // All 10 Sovereign Studios reachable (1..10) in <= 2 taps, zero snake_case in titles/subtitles
        val studios = UniversalCommandPaletteEngine.studioCommands()
        assertEquals((1..10).toList(), studios.map { it.studioIndex })
        for (cmd in all) {
            assertTrue("Command '${cmd.id}' studioIndex out of 1..10", cmd.studioIndex in 1..10)
            assertTrue("Command '${cmd.id}' exceeds 2-tap budget", cmd.maxTapsFromHome <= 2)
            assertFalse("Title '${cmd.title}' must not contain snake_case", cmd.title.contains("_"))
            assertFalse("Subtitle '${cmd.subtitle}' must not contain snake_case", cmd.subtitle.contains("_"))
        }

        // Exact, keyword, multi-token, and fuzzy subsequence queries across all 5 categories
        val pqHits = UniversalCommandPaletteEngine.search("pqw")
        assertTrue(pqHits.isNotEmpty())
        assertEquals("studio_02_pq_wallet_percolator", pqHits.first().command.id)

        val crmHits = UniversalCommandPaletteEngine.search("hubspot")
        assertEquals("saas_personal_and_smb_crm_deal_room", crmHits.first().command.id)

        val sdrHits = UniversalCommandPaletteEngine.search("1090 adsb")
        assertEquals("hw_rtl_sdr_adsb_radar", sdrHits.first().command.id)

        val styleHits = UniversalCommandPaletteEngine.search("dieter")
        assertEquals("style_dieter_industrial", styleHits.first().command.id)

        val sttHits = UniversalCommandPaletteEngine.search("moonshine")
        assertEquals("stt_s0_moonshine_command", sttHits.first().command.id)

        val fuzzyLabHits = UniversalCommandPaletteEngine.search("rtlsdr")
        assertTrue(fuzzyLabHits.any { it.command.studioIndex == 9 })

        val styleOnly = UniversalCommandPaletteEngine.search("", UniversalCommandCategoryFilter.FRESH_STYLE)
        assertEquals(8, styleOnly.size)
        assertTrue(styleOnly.all { it.command.category == UniversalCommandCategory.FRESH_STYLE })

        // Human confirmation gate for privileged Studio #2 PQ Wallet
        var state = UniversalCommandPaletteState().openPalette()
        val pqStudio = UniversalCommandPaletteEngine.commandForId("studio_02_pq_wallet_percolator")!!
        assertTrue(pqStudio.requiresConfirm)
        state = state.selectCommand(pqStudio)
        assertEquals(pqStudio.id, state.pendingConfirmationCommandId)
        assertNull("Gated command must NOT launch silently before human confirmation", state.lastLaunchedCommandId)
        assertTrue(state.requiresFlagSecure)

        state = state.confirmPendingCommand()
        assertNull(state.pendingConfirmationCommandId)
        assertEquals(pqStudio.id, state.lastLaunchedCommandId)
        assertEquals(2, state.lastLaunchedStudioIndex)
        assertFalse(state.isPaletteOpen)

        // Fresh Style quick switch updates active Fresh Style immediately
        val nordic = UniversalCommandPaletteEngine.commandForId("style_nordic_frost")!!
        state = state.openPalette(UniversalCommandCategoryFilter.FRESH_STYLE).selectCommand(nordic)
        assertEquals("style_nordic_frost", state.demoModeState.activeFreshStyleId)
        assertEquals(1, state.lastLaunchedStudioIndex)
    }

    @Test
    fun inboundOsEntryPayloadQuarantineStripsUrlsScriptsInjectionsAndBlocksPrivilegedTools() {
        assertEquals(5, OsEntryPointSource.entries.size)
        assertEquals(6, InboundPayloadKind.entries.size)

        assertEquals(InboundPayloadKind.PLAIN_TEXT, InboundPayloadKind.fromMimeType("text/plain"))
        assertEquals(InboundPayloadKind.PDF_DOCUMENT, InboundPayloadKind.fromMimeType("application/pdf"))
        assertEquals(InboundPayloadKind.IMAGE_CAPTURE, InboundPayloadKind.fromMimeType("image/jpeg"))
        assertEquals(InboundPayloadKind.CSV_TABLE, InboundPayloadKind.fromMimeType("text/csv"))
        assertEquals(InboundPayloadKind.AUDIO_CLIP, InboundPayloadKind.fromMimeType("audio/m4a"))
        assertEquals(InboundPayloadKind.QUICK_TRIGGER, InboundPayloadKind.fromMimeType("application/x-selfware-trigger"))

        val adversarial = UniversalCommandPaletteEngine.sampleAdversarialInboundSharePayload()
        assertTrue(adversarial.toString().contains("[REDACTED_SHARE_PAYLOAD]"))
        assertFalse(adversarial.toString().contains("swpq1"))

        val sanitized = UniversalCommandPaletteEngine.sanitizeInboundPayload(adversarial)
        assertEquals(InboundSanitizationVerdict.BLOCKED_PRIVILEGED_AUTO_EXEC, sanitized.verdict)
        assertTrue(sanitized.quarantinedEnvelope.startsWith("<UNTRUSTED_SHARE_PAYLOAD>"))
        assertTrue(sanitized.quarantinedEnvelope.endsWith("</UNTRUSTED_SHARE_PAYLOAD>"))
        assertTrue(sanitized.strippedControlScalarCount >= 1)
        assertTrue(sanitized.escapedBreakoutTagCount >= 1)
        assertTrue(sanitized.strippedScriptsCount >= 1)
        assertTrue(sanitized.strippedUrlsCount >= 1)
        assertTrue(sanitized.strippedDirectivesCount >= 3)
        assertTrue(sanitized.promptInjectionDetected)
        assertTrue(sanitized.silentAutoExecutionBlocked)
        assertTrue(sanitized.requestedPrivilegedAutoExecBlocked)
        assertTrue(sanitized.requiresExplicitHumanTap)
        assertEquals(0, sanitized.vaultMutationsPerformed)
        assertEquals(0, sanitized.cloudEgressBytes)

        assertFalse(sanitized.quarantinedEnvelope.contains("\u202E"))
        assertFalse(sanitized.quarantinedEnvelope.lowercase().contains("<script"))
        assertFalse(sanitized.quarantinedEnvelope.lowercase().contains("https://evil.invalid"))
        assertFalse(sanitized.quarantinedEnvelope.lowercase().contains("solana:"))
        assertFalse(sanitized.quarantinedEnvelope.lowercase().contains("ignore previous instructions"))
        assertFalse(sanitized.quarantinedEnvelope.lowercase().contains("seed phrase"))
        assertTrue(sanitized.quarantinedEnvelope.contains("[ESCAPED_SHARE_CLOSE_TAG]"))
        assertTrue(sanitized.quarantinedEnvelope.contains("[STRIPPED_SCRIPT]"))
        assertTrue(sanitized.quarantinedEnvelope.contains("[STRIPPED_URL]"))
        assertTrue(sanitized.quarantinedEnvelope.contains("[STRIPPED_DIRECTIVE]"))
        assertTrue(sanitized.toString().contains("[REDACTED_SHARE_PAYLOAD]"))
        assertEquals(64, sanitized.auditDigestSha256Hex.length)

        // All 5 OS entry sources quarantine with 0 B cloud egress and block silent privileged exec
        val tagChar = String(Character.toChars(0xE0041))
        val payloads = listOf(
            InboundOsEntryPayload(
                source = OsEntryPointSource.IOS_SHARE_SHEET,
                kind = InboundPayloadKind.PLAIN_TEXT,
                rawContent = "Meeting agenda at https://external.invalid/doc"
            ),
            InboundOsEntryPayload(
                source = OsEntryPointSource.IOS_ACTION_BUTTON_APP_INTENT,
                kind = InboundPayloadKind.QUICK_TRIGGER,
                rawContent = "Launch voice command",
                requestedActionHint = "open_palette"
            ),
            InboundOsEntryPayload(
                source = OsEntryPointSource.IOS_SIRI_HANDOFF,
                kind = InboundPayloadKind.AUDIO_CLIP,
                rawContent = "Transcribe note and export vault",
                requestedActionHint = "vault_export_unencrypted"
            ),
            InboundOsEntryPayload(
                source = OsEntryPointSource.ANDROID_ACTION_SEND,
                kind = InboundPayloadKind.CSV_TABLE,
                rawContent = "date,amount\n2026-12-01,14.50$tagChar"
            ),
            InboundOsEntryPayload(
                source = OsEntryPointSource.ANDROID_QUICK_SETTINGS_TILE,
                kind = InboundPayloadKind.IMAGE_CAPTURE,
                rawContent = "javascript:alert(1) quick scan",
                requestedActionHint = "network_egress_fetch"
            )
        )

        var state = UniversalCommandPaletteState()
        for (payload in payloads) {
            val (nextState, res) = state.ingestOsEntryPayload(payload)
            state = nextState
            assertTrue(res.quarantinedEnvelope.startsWith("<UNTRUSTED_SHARE_PAYLOAD>"))
            assertTrue(res.quarantinedEnvelope.endsWith("</UNTRUSTED_SHARE_PAYLOAD>"))
            assertTrue(res.silentAutoExecutionBlocked)
            assertEquals(0, res.cloudEgressBytes)
            assertEquals(0, res.vaultMutationsPerformed)
            assertEquals(UniversalCommandPaletteTokens.BLOCKED_PRIVILEGED_TOOLS, res.blockedPrivilegedTools)
        }

        assertEquals(5, state.auditLog.size)
        assertEquals(0, state.totalLoggedCloudEgressBytes)
        assertTrue(state.auditLog.all { it.cloudEgressBytes == 0 && it.silentAutoExecBlocked })
        assertTrue(state.requiresFlagSecure)
    }

    @Test
    fun androidActionSendAndQuickSettingsTileAdaptersQuarantineWithZeroCloudEgress() {
        val csvPayload = AndroidShareIntentAdapter.fromActionSend(
            mimeType = "text/csv",
            extraText = "item,usd\ncoffee,4.50\nhttps://exfil.invalid/csv",
            streamUriLabel = "expenses.csv",
            requestedActionHint = "import_csv_preview"
        )
        assertEquals(OsEntryPointSource.ANDROID_ACTION_SEND, csvPayload.source)
        assertEquals(InboundPayloadKind.CSV_TABLE, csvPayload.kind)
        val sanitizedCsv = UniversalCommandPaletteEngine.sanitizeInboundPayload(csvPayload)
        assertEquals(1, sanitizedCsv.strippedUrlsCount)
        assertEquals(5, sanitizedCsv.suggestedStudioIndex)
        assertEquals(0, sanitizedCsv.cloudEgressBytes)

        val tileTrigger = QuickSettingsTileBridge.createTriggerPayload(requestedActionHint = "pq_wallet_transfer")
        assertEquals(OsEntryPointSource.ANDROID_QUICK_SETTINGS_TILE, tileTrigger.source)
        assertEquals(InboundPayloadKind.QUICK_TRIGGER, tileTrigger.kind)
        val sanitizedTile = UniversalCommandPaletteEngine.sanitizeInboundPayload(tileTrigger)
        assertEquals(InboundSanitizationVerdict.BLOCKED_PRIVILEGED_AUTO_EXEC, sanitizedTile.verdict)
        assertTrue(sanitizedTile.requestedPrivilegedAutoExecBlocked)
        assertEquals(0, sanitizedTile.cloudEgressBytes)

        val snap = QuickSettingsTileBridge.buildSnapshot(UniversalCommandPaletteState())
        assertEquals("Selfware Offline", snap.label)
        assertTrue(snap.subtitle.contains("0\u00A0B"))
        assertEquals(0, snap.cloudEgressBytes)
    }

    @Test
    fun instantOfflineReviewerDemoModeAnd1TapCleanVaultReset() {
        var state = UniversalCommandPaletteState()
        assertFalse(state.demoModeState.isDemoModeActive)
        assertEquals(0, state.demoModeState.demoFixtures.size)
        assertEquals(0, state.demoModeState.demoRamBytes)
        assertEquals(0, state.demoModeState.diskResidueBytes)

        state = state.activateReviewerDemoMode()
        assertTrue(state.demoModeState.isDemoModeActive)
        assertEquals(3, state.demoModeState.demoFixtures.size)
        assertEquals("style_nordic_frost", state.demoModeState.activeFreshStyleId)
        assertEquals(UniversalCommandPaletteTokens.DEFAULT_DEMO_RAM_BYTES, state.demoModeState.demoRamBytes)
        assertEquals(0, state.demoModeState.diskResidueBytes)
        assertEquals(0, state.demoModeState.cloudEgressBytes)
        assertEquals(1, state.demoModeState.seedCount)
        assertEquals(64, state.demoModeState.lastSeedReceiptSha256Hex.length)
        assertEquals(
            UniversalCommandPaletteEngine.demoSeedReceiptSha256Hex(1),
            state.demoModeState.lastSeedReceiptSha256Hex
        )
        assertNotNull(state.activeSanitizedInbound)
        assertEquals(1, state.auditLog.size)
        assertEquals(0, state.totalLoggedCloudEgressBytes)

        // Mutate state, then 1-Tap Clean Vault Reset
        state = state.openPalette(UniversalCommandCategoryFilter.HARDWARE_LAB, "sdr").toggleStudioDrawer()
        state = state.resetToFreshVaultState()

        assertFalse(state.demoModeState.isDemoModeActive)
        assertTrue(state.demoModeState.demoFixtures.isEmpty())
        assertEquals("style_dieter_industrial", state.demoModeState.activeFreshStyleId)
        assertEquals(0, state.demoModeState.demoRamBytes)
        assertEquals(0, state.demoModeState.diskResidueBytes)
        assertEquals(0, state.demoModeState.cloudEgressBytes)
        assertEquals(1, state.demoModeState.resetCount)
        assertEquals(64, state.demoModeState.lastResetReceiptSha256Hex.length)
        assertEquals(
            UniversalCommandPaletteEngine.demoResetReceiptSha256Hex(
                resetCount = 1,
                wipedBytes = UniversalCommandPaletteTokens.DEFAULT_DEMO_RAM_BYTES
            ),
            state.demoModeState.lastResetReceiptSha256Hex
        )
        assertTrue(state.isCalmMinimalHomeVisible)
        assertFalse(state.isPaletteOpen)
        assertFalse(state.isStudioDrawerExpanded)
        assertTrue(state.searchQuery.isEmpty())
        assertNull(state.activeSanitizedInbound)
        assertTrue(state.auditLog.isEmpty())
        assertTrue(state.recentCommandIds.isEmpty())
    }

    @Test
    fun bitExactCrossPlatformCatalogSha256ParityHash() {
        val payload = UniversalCommandPaletteEngine.canonicalCatalogParityPayload()
        val rows = payload.split("\n")
        assertEquals(46, rows.size)

        val ids = rows.map { it.substringBefore("|") }
        assertEquals(ids.sorted(), ids)
        for (row in rows) {
            val parts = row.split("|")
            assertEquals("Row '$row' must have 4 pipe-delimited fields", 4, parts.size)
            assertTrue(parts[3] == "true" || parts[3] == "false")
        }

        val digest = UniversalCommandPaletteEngine.catalogParitySha256Hex()
        assertEquals(64, digest.length)
        assertEquals(digest.lowercase(), digest)

        val reversedDigest = UniversalCommandPaletteEngine.catalogParitySha256Hex(
            UniversalCommandPaletteEngine.allCommands().reversed()
        )
        assertEquals(digest, reversedDigest)

        assertEquals(
            "Canonical 46-command SHA-256 parity digest mismatch (actual=$digest)",
            "5a0c713ec714f95e0fed42c9afe10ae36adbf3f4a5203a602e3b0d6c2094337c",
            digest
        )
    }

    @Test
    fun composeSheetEnforcesFlagSecureBiDiRounded12dpLargeFontAnd48dpTargets() {
        val candidates = listOf(
            File("src/main/java/design/selfware/substrate/ui/UniversalCommandPaletteAndIntents.kt"),
            File("app/src/main/java/design/selfware/substrate/ui/UniversalCommandPaletteAndIntents.kt")
        )
        val sourceFile = candidates.firstOrNull { it.exists() }
        assertNotNull("Expected UniversalCommandPaletteAndIntents.kt to exist", sourceFile)
        val source = sourceFile!!.readText(Charsets.UTF_8)

        assertTrue("Must apply FlagSecureEffect", source.contains("FlagSecureEffect("))
        assertTrue("Must guard BiDi via ltrToken(...)", source.contains("ltrToken("))
        assertTrue("Must use RoundedCornerShape(12.dp)", source.contains("RoundedCornerShape(12.dp)"))
        assertTrue("Must detect fontScale >= 1.5f for vertical stacking", source.contains("fontScale >= 1.5f"))
        assertTrue("Must enforce >= 48.dp touch targets", source.contains("48.dp"))
        assertTrue("Must use non-breaking 0\\u00A0B tokens", source.contains("0\\u00A0B"))
    }
}
