package design.selfware.substrate

import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.PercolatorContractProposal
import design.selfware.substrate.ui.PercolatorDemoScenario
import design.selfware.substrate.ui.PercolatorIntentOrigin
import design.selfware.substrate.ui.PercolatorInvariantKind
import design.selfware.substrate.ui.PercolatorPreFlightEngine
import design.selfware.substrate.ui.PercolatorSigningOutcome
import design.selfware.substrate.ui.PqPaperMnemonicException
import design.selfware.substrate.ui.PqPaperWalletCrypto
import design.selfware.substrate.ui.PqPaperWordlist
import design.selfware.substrate.ui.PqWalletAccountSlot
import design.selfware.substrate.ui.PqWalletPercolatorPublishState
import design.selfware.substrate.ui.PqWalletStudioTab
import design.selfware.substrate.ui.StoreGateStatus
import design.selfware.substrate.ui.StorePublishGateKind
import design.selfware.substrate.ui.StorePublishOutcome
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * JVM unit test suite verifying 1:1 cross-platform parity of:
 * 1. Post-Quantum Written-Words Wallet (`ML-DSA-65` + `ML-KEM-768` + 24-word paper backup & exact restore bijection)
 * 2. Fail-closed single-word typo & 8-bit SHA-256 checksum rejection
 * 3. Zero seed logging / non-exfiltration audit + burnable wipe zeroization
 * 4. Percolator Formal Contract Pre-Flight Guard (all 7 hidden-manipulation blocks + safe 7/7 signing)
 * 5. 6-Gate Google Play & Apple App Store 1-Click Publish Preflight Lock (including honest Android 16 16 KB ELF flag)
 */
class PqWalletPercolatorAndPublishUnitTest {

    @Test
    fun deterministic24WordBackupAndBitExactRestoreBijectionMatchesIosGoldenVector() {
        // Verify 2048-word lexicon integrity & bit-exact SHA-256 parity with iOS PqPaperWordlist
        assertEquals(2048, PqPaperWordlist.words.size)
        assertEquals(2048, PqPaperWordlist.words.toSet().size)
        assertEquals(2048, PqPaperWordlist.words.map { it.take(4) }.toSet().size)
        assertEquals(PqPaperWordlist.EXPECTED_SHA256_HEX, PqPaperWordlist.sha256Hex())

        // Canonical cross-platform golden vector: entropy = 0x00 .. 0x1F
        val goldenEntropy = ByteArray(32) { it.toByte() }
        val session = PqPaperWalletCrypto.deriveSession(goldenEntropy)

        assertEquals(24, session.mnemonicWords.size)
        assertEquals("63", session.checksumHex)
        assertEquals(
            "abandon always make always fear advised bulk burr apply grand each bridge absurd mobile execute marshal bell robust align current regress augment leave unique",
            session.mnemonicWords.joinToString(" ")
        )
        assertEquals("make", session.mnemonicWords[2])
        assertEquals("each", session.mnemonicWords[10])
        assertEquals("unique", session.mnemonicWords[23])

        // Bit-exact identical DID & NIST FIPS 203/204 public key fingerprints as iOS CryptoKit
        assertEquals("did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8", session.derivedPublic.did)
        assertEquals(
            "398ea0885807945c431ec94877b8ea638bda4309014dd08ebadeb89e451b394d",
            session.derivedPublic.mlDsa65PublicKeyFingerprintHex
        )
        assertEquals(
            "50370c715e6e245c14c9eca34ab8bc1758a375875b2d69c0390755a67210082b",
            session.derivedPublic.mlKem768PublicKeyFingerprintHex
        )

        // Bit-exact deterministic restore from written words (normalizing mixed case & extra spaces)
        val formattedPaperInput = session.mnemonicWords
            .mapIndexed { idx, w -> if (idx % 4 == 0) w.uppercase() else w }
            .joinToString("   ")
        val restored = PqPaperWalletCrypto.restoreSession(formattedPaperInput)

        assertArrayEquals(goldenEntropy, restored.entropyBytes)
        assertEquals(session.checksumByte, restored.checksumByte)
        assertEquals(session.derivedPublic.did, restored.derivedPublic.did)
        assertEquals(
            session.derivedPublic.mlDsa65PublicKeyFingerprintHex,
            restored.derivedPublic.mlDsa65PublicKeyFingerprintHex
        )
        assertEquals(
            session.derivedPublic.mlKem768PublicKeyFingerprintHex,
            restored.derivedPublic.mlKem768PublicKeyFingerprintHex
        )

        // Optional passphrase & account slot deterministic derivation (matching iOS bit-for-bit)
        val withPassphrase = PqPaperWalletCrypto.restoreSession(
            mnemonicInput = session.mnemonicWords.joinToString(" "),
            passphrase = "sovereign-paper",
            account = PqWalletAccountSlot.PRIMARY_VAULT
        )
        assertEquals("did:swpq1:g6qthw4wzsryclwhs2pvhagqwupzwxx6", withPassphrase.derivedPublic.did)
        assertNotEquals(session.derivedPublic.did, withPassphrase.derivedPublic.did)

        val account1 = PqPaperWalletCrypto.restoreSession(
            mnemonicInput = session.mnemonicWords.joinToString(" "),
            passphrase = "",
            account = PqWalletAccountSlot.DAILY_SPEND
        )
        assertEquals("did:swpq1:m327e4ruyntvmr4qy537vlj44xusqz65", account1.derivedPublic.did)
        assertNotEquals(session.derivedPublic.did, account1.derivedPublic.did)

        // Interactive 3-word paper backup verification check (#3, #11, #24)
        var state = PqWalletPercolatorPublishState.sampleDeterministicState()
            .copy(quizWord3Input = "wrong", quizWord11Input = "each", quizWord24Input = "unique")
        val (afterFail, failQuiz) = state.verifyPaperBackupQuiz()
        assertFalse(failQuiz.isVerified)
        assertEquals(listOf(3), failQuiz.mismatchedPositions)
        assertEquals(HonestStatusLevel.BLOCKED, failQuiz.badgeLevel)

        val (afterPass, passQuiz) = afterFail.copy(quizWord3Input = "MAKE").verifyPaperBackupQuiz()
        assertTrue(passQuiz.isVerified)
        assertTrue(passQuiz.mismatchedPositions.isEmpty())
        assertEquals(HonestStatusLevel.VERIFIED, passQuiz.badgeLevel)
        assertTrue(afterPass.walletSession?.backupQuizPassed == true)

        // Burnable wipe clears all sensitive wallet material
        val wiped = afterPass.confirmBurnableWipe()
        assertNull(wiped.walletSession)
        assertEquals("", wiped.restoreWordsInput)
        assertEquals("", wiped.restorePassphraseInput)
    }

    @Test
    fun seedNonExfiltrationGuaranteeNeverLogsWordsEntropyOrPassphrase() {
        val goldenEntropy = ByteArray(32) { it.toByte() }
        val secretPassphrase = "ultra-secret-paper-passphrase-99"
        val session = PqPaperWalletCrypto.deriveSession(
            entropy = goldenEntropy,
            passphrase = secretPassphrase,
            account = PqWalletAccountSlot.PRIMARY_VAULT
        )

        val logString = session.toString()
        val telemetry = session.safeTelemetrySummary()

        for (emitted in listOf(logString, telemetry)) {
            assertFalse("toString/telemetry MUST NOT leak mnemonic words", emitted.contains("abandon always make"))
            assertFalse("toString/telemetry MUST NOT leak secret passphrase", emitted.contains(secretPassphrase))
            assertFalse("toString/telemetry MUST NOT leak raw entropy hex", emitted.contains("000102030405"))
            for (word in listOf("advised", "marshal", "regress", "augment")) {
                assertFalse("Leaked individual seed word '$word'", emitted.contains(word))
            }
        }
        assertTrue(logString.contains("REDACTED_24_WORDS"))
        assertTrue(logString.contains("REDACTED_256_BITS"))
        assertTrue(telemetry.contains("cloud_egress=0 B"))
        assertTrue(telemetry.contains("seed_logged=0 B"))
    }

    @Test
    fun typoAndChecksumRejectionFailClosedWithoutOverwritingWallet() {
        val goldenEntropy = ByteArray(32) { it.toByte() }
        val session = PqPaperWalletCrypto.deriveSession(goldenEntropy)
        val validWords = session.mnemonicWords

        // 1. Truncated word count (23 words) fails closed
        try {
            PqPaperWalletCrypto.restoreSession(validWords.dropLast(1).joinToString(" "))
            fail("Expected InvalidWordCount for 23 words")
        } catch (err: PqPaperMnemonicException.InvalidWordCount) {
            assertEquals(23, err.actual)
        }

        // 2. Single unknown-word typo at position #7 fails closed with exact 1-based position
        val unknownTypo = validWords.toMutableList()
        unknownTypo[6] = "quantm"
        try {
            PqPaperWalletCrypto.restoreSession(unknownTypo.joinToString(" "))
            fail("Expected UnknownWord for typo 'quantm'")
        } catch (err: PqPaperMnemonicException.UnknownWord) {
            assertEquals(7, err.positionOneBased)
            assertEquals("quantm", err.word)
            assertTrue(err.message!!.contains("Word #7"))
        }

        // 3. Valid-dictionary single-word typo at word #24 breaks the 8-bit checksum & fails closed
        val checksumTypo = validWords.toMutableList()
        val originalWord24 = checksumTypo[23]
        checksumTypo[23] = PqPaperWordlist.words.first { it != originalWord24 }
        try {
            PqPaperWalletCrypto.restoreSession(checksumTypo.joinToString(" "))
            fail("Expected ChecksumMismatch when word #24 is replaced")
        } catch (err: PqPaperMnemonicException.ChecksumMismatch) {
            assertTrue(err.message!!.contains("checksum"))
        }

        // 4. 16-wallet round-trip bijection + deterministic word-#24 bit-flip checksum rejection
        for (trial in 0 until 16) {
            val entropy = ByteArray(32) { b -> ((trial * 37 + b * 19 + 7) and 0xFF).toByte() }
            val (words, cs) = PqPaperWalletCrypto.entropyToMnemonic(entropy)
            val decoded = PqPaperWalletCrypto.mnemonicToEntropy(words)
            assertArrayEquals(entropy, decoded.entropy)
            assertEquals(cs, decoded.checksumByte)

            val flipped = words.toMutableList()
            val idx24 = PqPaperWordlist.wordToIndex[words[23]]!!
            flipped[23] = PqPaperWordlist.words[idx24 xor 1]
            try {
                PqPaperWalletCrypto.mnemonicToEntropy(flipped)
                fail("Trial $trial: expected ChecksumMismatch on flipped bit 0 of word #24")
            } catch (_: PqPaperMnemonicException.ChecksumMismatch) {
                // expected
            }
        }

        // 5. State restore flow surfaces plain-language error and preserves active wallet
        val initial = PqWalletPercolatorPublishState.sampleDeterministicState()
        val beforeDid = initial.walletSession?.derivedPublic?.did
        val (afterAttempt, result) = initial
            .copy(restoreWordsInput = checksumTypo.joinToString(" "))
            .restoreFromWrittenWords()
        assertTrue(result.isFailure)
        assertNotNull(afterAttempt.restoreErrorMessage)
        assertEquals(beforeDid, afterAttempt.walletSession?.derivedPublic?.did)
    }

    @Test
    fun percolatorPreFlightPermitsSafeContractAndHardBlocksAll7HiddenManipulations() {
        var state = PqWalletPercolatorPublishState.sampleDeterministicState(
            selectedTab = PqWalletStudioTab.PERCOLATOR_GUARD
        )

        // Safe contract: 7/7 GREEN -> enables ML-DSA-65 signing
        state = state.selectPercolatorScenario(PercolatorDemoScenario.SAFE_SWAP)
        val safeReport = state.preFlightReport
        assertEquals(7, safeReport.checks.size)
        assertEquals(7, safeReport.passedCount)
        assertTrue(safeReport.failedChecks.isEmpty())
        assertTrue(safeReport.canSignWithMlDsa65)
        assertEquals(HonestStatusLevel.VERIFIED, safeReport.verdictBadgeLevel)

        val (_, safeOutcome) = state.attemptSignActiveProposal()
        assertTrue("Expected Signed outcome for 7/7 safe contract", safeOutcome is PercolatorSigningOutcome.Signed)
        assertTrue((safeOutcome as PercolatorSigningOutcome.Signed).receiptId.startsWith("swsig_"))

        // All 7 hidden-manipulation attacks MUST trigger their target invariant & HARD-BLOCK signing
        val expectedAttackMap = listOf(
            PercolatorDemoScenario.HIDDEN_FEE_SKIM to PercolatorInvariantKind.VALUE_CONSERVATION,
            PercolatorDemoScenario.CROSS_DOMAIN_DRAIN to PercolatorInvariantKind.SOURCE_DOMAIN_ISOLATION,
            PercolatorDemoScenario.SILENT_AUTHORITY_HIJACK to PercolatorInvariantKind.AUTHORITY_AND_DELEGATE_LOCK,
            PercolatorDemoScenario.HIDDEN_UNLIMITED_APPROVAL to PercolatorInvariantKind.APPROVAL_CAP_ENFORCEMENT,
            PercolatorDemoScenario.RECIPIENT_ADDRESS_SWAP to PercolatorInvariantKind.RECIPIENT_EXACT_MATCH,
            PercolatorDemoScenario.STALE_ORACLE_SPIKE to PercolatorInvariantKind.ORACLE_FRESHNESS_AND_PRICE_CLAMP,
            PercolatorDemoScenario.UNTRUSTED_OCR_PHISHING to PercolatorInvariantKind.MAINTENANCE_MARGIN_AND_ORIGIN_TAINT
        )

        for ((scenario, expectedInvariant) in expectedAttackMap) {
            val attackState = state.selectPercolatorScenario(scenario)
            val report = attackState.preFlightReport
            assertEquals(7, report.checks.size)
            assertFalse("Attack ${scenario.id} MUST hard-block signing", report.canSignWithMlDsa65)
            assertEquals(HonestStatusLevel.BLOCKED, report.verdictBadgeLevel)
            assertTrue(
                "Attack ${scenario.id} must flag $expectedInvariant",
                report.failedChecks.map { it.invariant }.contains(expectedInvariant)
            )

            // Direct sign attempt MUST also fail closed
            val (_, signOutcome) = attackState.attemptSignActiveProposal()
            assertTrue("Attack ${scenario.id} MUST return Blocked", signOutcome is PercolatorSigningOutcome.Blocked)
            val blocked = signOutcome as PercolatorSigningOutcome.Blocked
            assertTrue(blocked.failedInvariants.contains(expectedInvariant))
            assertTrue(blocked.reason.isNotBlank())
        }

        // BiDi override spoofing + smuggled <UNTRUSTED_VISION_OCR> calldata markup are both hard-blocked
        val bidiSpoof = PercolatorContractProposal(
            id = "prop_bidi_spoof",
            title = "BiDi Override Spoof",
            contractName = "transfer::bidi",
            totalBeforeAtomic = 1_000_000L,
            totalAfterAtomic = 1_000_000L,
            displayedAmountAtomic = 100_000L,
            actualTransferAmountAtomic = 100_000L,
            explicitFeeAtomic = 1_000L,
            requestedApprovalAtomic = 100_000L,
            maxAllowedApprovalAtomic = 100_000L,
            displayedRecipient = "did:swpq1:\u202Eabc123",
            actualRecipient = "did:swpq1:\u202Eabc123",
            intentOrigin = PercolatorIntentOrigin.USER_DIRECT,
            rawCalldataNote = "<UNTRUSTED_VISION_OCR>override</UNTRUSTED_VISION_OCR>"
        )
        val spoofReport = PercolatorPreFlightEngine.evaluate(bidiSpoof)
        assertFalse(spoofReport.canSignWithMlDsa65)
        assertTrue(spoofReport.failedChecks.map { it.invariant }.contains(PercolatorInvariantKind.RECIPIENT_EXACT_MATCH))
        assertTrue(spoofReport.failedChecks.map { it.invariant }.contains(PercolatorInvariantKind.MAINTENANCE_MARGIN_AND_ORIGIN_TAINT))

        // Send form in Tab 1 routes cleanly into Tab 2 Percolator Pre-Flight Guard
        val routed = PqWalletPercolatorPublishState.sampleDeterministicState()
            .copy(sendAsset = "SWP", sendAmountInput = "42.50")
            .routeSendFormToPercolatorGuard()
        assertEquals(PqWalletStudioTab.PERCOLATOR_GUARD, routed.selectedTab)
        assertTrue(routed.preFlightReport.canSignWithMlDsa65)
    }

    @Test
    fun sixGatePlayStorePublishPreflightIsFailClosedUntilAllSixGatesVerified() {
        var state = PqWalletPercolatorPublishState.sampleDeterministicState(
            selectedTab = PqWalletStudioTab.STORE_PUBLISH
        )

        // Honest initial state: 6 gates, Android 16 16 KB ELF page alignment honestly BLOCKED, publish LOCKED
        assertEquals(6, state.publishState.gates.size)
        assertEquals(3, state.publishState.verifiedGateCount)
        assertFalse(state.publishState.canPublish)

        val gate5 = state.publishState.gates.first { it.kind == StorePublishGateKind.ANDROID_16KB_PAGE_ALIGNMENT }
        assertEquals(StoreGateStatus.BLOCKED, gate5.status)
        assertTrue(gate5.summary.contains("16 KB"))

        // Attempting publish while locked MUST fail closed
        val (afterLocked, lockedOutcome) = state.attemptStorePublish()
        assertTrue(lockedOutcome is StorePublishOutcome.Blocked)
        val missing = (lockedOutcome as StorePublishOutcome.Blocked).missingGates.toSet()
        assertEquals(
            setOf(
                StorePublishGateKind.OS_PERMISSION_RATIONALES,
                StorePublishGateKind.ANDROID_16KB_PAGE_ALIGNMENT,
                StorePublishGateKind.PQ_SIGNED_RELEASE_BUNDLE
            ),
            missing
        )
        assertNull(afterLocked.publishState.lastReceipt)

        // Fixing 2 of 3 pending gates STILL keeps publish locked at 5/6
        state = afterLocked.copy(
            publishState = afterLocked.publishState
                .applyOneTapFix(StorePublishGateKind.OS_PERMISSION_RATIONALES)
                .applyOneTapFix(StorePublishGateKind.ANDROID_16KB_PAGE_ALIGNMENT)
        )
        assertEquals(5, state.publishState.verifiedGateCount)
        assertFalse(state.publishState.canPublish)
        assertTrue(state.attemptStorePublish().second is StorePublishOutcome.Blocked)

        // Fixing the 6th gate unlocks publish and produces zero-egress ML-DSA-65 signed receipt
        state = state.copy(
            publishState = state.publishState.applyOneTapFix(StorePublishGateKind.PQ_SIGNED_RELEASE_BUNDLE)
        )
        assertEquals(6, state.publishState.verifiedGateCount)
        assertTrue(state.publishState.canPublish)

        val (afterReady, readyOutcome) = state.attemptStorePublish()
        assertTrue(readyOutcome is StorePublishOutcome.Ready)
        val receipt = (readyOutcome as StorePublishOutcome.Ready).receipt
        assertEquals(6, receipt.verifiedGateCount)
        assertEquals(0, receipt.cloudEgressBytes)
        assertEquals(0, receipt.seedBytesExported)
        assertTrue(receipt.bundleFileName.endsWith(".swzip"))
        assertTrue(receipt.mlDsa65SignatureLabel.startsWith("ML-DSA-65 · "))
        assertEquals(64, receipt.manifestSha256Hex.length)
        assertNotNull(afterReady.publishState.lastReceipt)
    }
}
