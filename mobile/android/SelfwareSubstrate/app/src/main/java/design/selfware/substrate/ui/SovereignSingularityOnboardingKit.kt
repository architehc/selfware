package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.DeviceProbeReport
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.OsSocketTrafficStatsInspector
import design.selfware.substrate.bridge.OsSocketWitnessSnapshot
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.WorkspaceListReport
import design.selfware.substrate.bridge.WorkspacePqChainVerificationModel
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.Locale
import kotlin.math.max
import kotlin.math.min

// MARK: - 1. SingularityRank (Lv.1..Lv.7) & SovereigntyMilestones Pure Derivation (1:1 iOS Parity)

/**
 * Seven progressive Self-Singularity sovereignty & builder-agency ranks (1:1 parity with iOS `SingularityRank`).
 *
 * Honest Status Invariant (AGENTS.md Rule 3):
 * Ranks 5–7 (`FULL_SILICON_NAVIGATOR`, `HARDWARE_SKILL_ALCHEMIST`, `DEFINING_SELF_SINGULARITY`) and
 * a green 100% Privacy Shield MUST NEVER be derived or displayed when `unconsentedEgressBytes > 0`
 * or `unboxedQuarantinedModel == true` (breach cap: `privacyScore <= 40`, `rank.level <= 3`).
 *
 * Zero Streak-Decay Invariant:
 * Idle days (`idleDaysSinceLastSession`) NEVER reduce `privacyScore`, `capabilityScore`, or `SingularityRank`.
 */
enum class SingularityRank(
    val level: Int,
    val wireId: String,
    val shortTitle: String,
    val ceremonialMotto: String,
    val surfaceHex: String,
    val inkHex: String,
    val mutedHex: String,
    val accentHex: String,
    val ceremonialSealPalette: FoxWaxSealPalette
) {
    AWAKENED_GUEST(
        level = 1,
        wireId = "awakened_guest",
        shortTitle = "Awakened Guest",
        ceremonialMotto = "Local silicon awakened; ready to seal your 0 B cloud bubble.",
        surfaceHex = "#0B101B",
        inkHex = "#F1F5F9",
        mutedHex = "#A8B8CD",
        accentHex = "#60A5FA",
        ceremonialSealPalette = FoxWaxSealPalette.CRIMSON_CLASSIC
    ),
    BUBBLE_KEEPER(
        level = 2,
        wireId = "bubble_keeper",
        shortTitle = "Bubble Keeper",
        ceremonialMotto = "Zero-egress airlock active; every prompt stays inside your device.",
        surfaceHex = "#08141A",
        inkHex = "#ECFEFF",
        mutedHex = "#A5D8E6",
        accentHex = "#38BDF8",
        ceremonialSealPalette = FoxWaxSealPalette.CRIMSON_CLASSIC
    ),
    SOVEREIGN_KEYHOLDER(
        level = 3,
        wireId = "sovereign_keyholder",
        shortTitle = "Sovereign Keyholder",
        ceremonialMotto = "Post-quantum swpoh1 identity sealed in hardware enclave.",
        surfaceHex = "#071612",
        inkHex = "#ECFDF5",
        mutedHex = "#A7D8C9",
        accentHex = "#34D399",
        ceremonialSealPalette = FoxWaxSealPalette.EMERALD_VAULT
    ),
    INTERFACE_SCULPTOR(
        level = 4,
        wireId = "interface_sculptor",
        shortTitle = "Interface Sculptor",
        ceremonialMotto = "Personal micro-apps spoken and sculpted live offline.",
        surfaceHex = "#141008",
        inkHex = "#FEFCE8",
        mutedHex = "#DFCE9D",
        accentHex = "#FBBF24",
        ceremonialSealPalette = FoxWaxSealPalette.AMBER_STUDIO
    ),
    FULL_SILICON_NAVIGATOR(
        level = 5,
        wireId = "full_silicon_navigator",
        shortTitle = "Full-Silicon Navigator",
        ceremonialMotto = "10-axis verified local neural runtime cruising with 4-bit DH2 KV.",
        surfaceHex = "#0B1320",
        inkHex = "#EFF6FF",
        mutedHex = "#ADC9EA",
        accentHex = "#60A5FA",
        ceremonialSealPalette = FoxWaxSealPalette.EMERALD_VAULT
    ),
    HARDWARE_SKILL_ALCHEMIST(
        level = 6,
        wireId = "hardware_skill_alchemist",
        shortTitle = "Hardware & Skill Alchemist",
        ceremonialMotto = "Peripherals, burnable personas, and encrypted LoRA skills composed.",
        surfaceHex = "#160F08",
        inkHex = "#FFFBEB",
        mutedHex = "#E2C69E",
        accentHex = "#F59E0B",
        ceremonialSealPalette = FoxWaxSealPalette.AMBER_STUDIO
    ),
    DEFINING_SELF_SINGULARITY(
        level = 7,
        wireId = "defining_self_singularity",
        shortTitle = "Defining Self-Singularity",
        ceremonialMotto = "100% private, test-gated local intelligence — calm, sovereign, yours.",
        surfaceHex = "#061510",
        inkHex = "#FFFFFF",
        mutedHex = "#B7E4D4",
        accentHex = "#6EE7B7",
        ceremonialSealPalette = FoxWaxSealPalette.OBSIDIAN_AAA
    );

    val displayName: String get() = "Lv.$level · $shortTitle"

    val surfaceColor: Color get() = Color(HexColor.parseArgb(surfaceHex, HexColor.COBALT_ARGB))
    val inkColor: Color get() = Color(HexColor.parseArgb(inkHex, HexColor.COBALT_ARGB))
    val mutedColor: Color get() = Color(HexColor.parseArgb(mutedHex, HexColor.COBALT_ARGB))
    val accentColor: Color get() = Color(HexColor.parseArgb(accentHex, HexColor.COBALT_ARGB))

    companion object {
        fun fromWireId(raw: String?): SingularityRank? {
            val key = raw?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return null
            return entries.firstOrNull { it.wireId == key }
        }

        fun derive(milestones: SovereigntyMilestones): SingularityRank {
            val p = milestones.privacyScore
            val c = milestones.capabilityScore

            val uncapped = when {
                p >= 95 && c >= 90 && milestones.selfEvolutionCycleVerified -> DEFINING_SELF_SINGULARITY
                p >= 80 && c >= 72 -> HARDWARE_SKILL_ALCHEMIST
                p >= 65 && c >= 52 -> FULL_SILICON_NAVIGATOR
                p >= 45 && c >= 30 -> INTERFACE_SCULPTOR
                p >= 40 || (milestones.zeroCloudBubbleSealed && milestones.pqIdentitySealed) -> SOVEREIGN_KEYHOLDER
                p >= 20 || milestones.zeroCloudBubbleSealed -> BUBBLE_KEEPER
                else -> AWAKENED_GUEST
            }

            return if (milestones.hasHonestBreach && uncapped.level > SovereigntyMilestones.HONEST_BREACH_MAX_RANK.level) {
                SovereigntyMilestones.HONEST_BREACH_MAX_RANK
            } else {
                uncapped
            }
        }
    }
}

@Immutable
data class SovereigntyMilestones(
    val zeroCloudBubbleSealed: Boolean = false,
    val pqIdentitySealed: Boolean = false,
    val burnablePersonaActive: Boolean = false,
    val passkeyVaultBound: Boolean = false,
    val modelDoctorTenAxisVerified: Boolean = false,
    val loraVaultEncrypted: Boolean = false,
    val firstMicroAppSpoken: Boolean = false,
    val liveUiSculptedCount: Int = 0,
    val fullSiliconRuntimeVerified: Boolean = false,
    val hardwarePeripheralsLinkedCount: Int = 0,
    val activeLoraSkillsCount: Int = 0,
    val selfEvolutionCycleVerified: Boolean = false,
    val unconsentedEgressBytes: Int = 0,
    val unboxedQuarantinedModel: Boolean = false,
    val idleDaysSinceLastSession: Int = 0,
    val hasVerifiedZeroEgressReceipt: Boolean = false,
    val verifiedQuestReceipts: Set<UnlockQuestKind> = emptySet()
) {
    val sanitizedEgressBytes: Int get() = max(0, unconsentedEgressBytes)
    val sanitizedIdleDays: Int get() = max(0, idleDaysSinceLastSession)
    val sanitizedLiveUiSculptedCount: Int get() = max(0, liveUiSculptedCount)
    val sanitizedHardwarePeripheralsCount: Int get() = max(0, hardwarePeripheralsLinkedCount)
    val sanitizedActiveLoraSkillsCount: Int get() = max(0, activeLoraSkillsCount)

    val hasHonestBreach: Boolean
        get() = sanitizedEgressBytes > 0 || unboxedQuarantinedModel

    val rawPrivacyScore: Int
        get() {
            var pts = 0
            if (zeroCloudBubbleSealed) pts += 25
            if (pqIdentitySealed) pts += 20
            if (burnablePersonaActive) pts += 15
            if (passkeyVaultBound) pts += 15
            if (modelDoctorTenAxisVerified) pts += 15
            if (loraVaultEncrypted) pts += 10
            return pts.coerceIn(0, 100)
        }

    /** Honest Privacy Shield score (`0..100`), capped `<= 40` on breach and invariant to idle days. */
    val privacyScore: Int
        get() = if (hasHonestBreach) min(HONEST_BREACH_PRIVACY_CAP, rawPrivacyScore) else rawPrivacyScore

    /** Builder Agency capability score (`0..100`), strictly invariant to idle days (zero streak decay). */
    val capabilityScore: Int
        get() {
            var pts = 0
            if (firstMicroAppSpoken) pts += 18
            pts += min(4, sanitizedLiveUiSculptedCount) * 4
            if (fullSiliconRuntimeVerified) pts += 18
            pts += min(2, sanitizedHardwarePeripheralsCount) * 8
            pts += min(4, sanitizedActiveLoraSkillsCount) * 4
            if (selfEvolutionCycleVerified) pts += 16
            return pts.coerceIn(0, 100)
        }

    /**
     * Green 100% Privacy Shield is earned ONLY when `privacyScore == 100`, `hasHonestBreach == false`,
     * AND live domain receipts exist for both the 0 B ledger and every privacy shield quest (`AGENTS.md` Rule 3).
     */
    val isGreenPrivacyShieldEarned: Boolean
        get() = !hasHonestBreach &&
            privacyScore == 100 &&
            hasVerifiedZeroEgressReceipt &&
            verifiedQuestReceipts.containsAll(REQUIRED_PRIVACY_SHIELD_QUESTS)

    val derivedRank: SingularityRank
        get() = SingularityRank.derive(this)

    fun withIdleDays(days: Int): SovereigntyMilestones = copy(idleDaysSinceLastSession = max(0, days))

    fun applyingQuest(
        kind: UnlockQuestKind,
        receiptVerified: Boolean = false
    ): SovereigntyMilestones {
        val nextReceipts = if (receiptVerified) {
            buildSet {
                addAll(verifiedQuestReceipts)
                add(kind)
                if (kind == UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE) {
                    add(UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE)
                }
            }
        } else {
            verifiedQuestReceipts
        }
        val nextZeroEgressVerified = when {
            receiptVerified && (kind == UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE || kind == UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE) -> true
            else -> hasVerifiedZeroEgressReceipt
        }
        return SovereigntyMilestones(
            zeroCloudBubbleSealed = zeroCloudBubbleSealed || kind == UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE || kind == UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE,
            pqIdentitySealed = pqIdentitySealed || kind == UnlockQuestKind.STAMP_PQ_FOX_SEAL,
            burnablePersonaActive = burnablePersonaActive || kind == UnlockQuestKind.ACTIVATE_BURNABLE_PERSONA,
            passkeyVaultBound = passkeyVaultBound || kind == UnlockQuestKind.BIND_ENCLAVE_PASSKEY,
            modelDoctorTenAxisVerified = modelDoctorTenAxisVerified || kind == UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            loraVaultEncrypted = loraVaultEncrypted || kind == UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT,
            firstMicroAppSpoken = firstMicroAppSpoken || kind == UnlockQuestKind.SPEAK_FIRST_MICRO_APP,
            liveUiSculptedCount = if (kind == UnlockQuestKind.SCULPT_LIVE_INTERFACE) min(4, sanitizedLiveUiSculptedCount + 2) else sanitizedLiveUiSculptedCount,
            fullSiliconRuntimeVerified = fullSiliconRuntimeVerified || kind == UnlockQuestKind.UNLOCK_FULL_SILICON_RUNTIME,
            hardwarePeripheralsLinkedCount = if (kind == UnlockQuestKind.LINK_HARDWARE_PERIPHERAL) min(2, sanitizedHardwarePeripheralsCount + 1) else sanitizedHardwarePeripheralsCount,
            activeLoraSkillsCount = if (kind == UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT) max(sanitizedActiveLoraSkillsCount, 4) else sanitizedActiveLoraSkillsCount,
            selfEvolutionCycleVerified = selfEvolutionCycleVerified || kind == UnlockQuestKind.RUN_SELF_EVOLUTION_GATE,
            unconsentedEgressBytes = if (kind == UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE) 0 else sanitizedEgressBytes,
            unboxedQuarantinedModel = if (kind == UnlockQuestKind.CONTAIN_QUARANTINED_MODEL) false else unboxedQuarantinedModel,
            idleDaysSinceLastSession = sanitizedIdleDays,
            hasVerifiedZeroEgressReceipt = nextZeroEgressVerified,
            verifiedQuestReceipts = nextReceipts
        )
    }

    companion object {
        const val HONEST_BREACH_PRIVACY_CAP: Int = 40
        val HONEST_BREACH_MAX_RANK: SingularityRank = SingularityRank.SOVEREIGN_KEYHOLDER

        val REQUIRED_PRIVACY_SHIELD_QUESTS: Set<UnlockQuestKind> = setOf(
            UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
            UnlockQuestKind.STAMP_PQ_FOX_SEAL,
            UnlockQuestKind.ACTIVATE_BURNABLE_PERSONA,
            UnlockQuestKind.BIND_ENCLAVE_PASSKEY,
            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
            UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT
        )

        const val BREACH_SURFACE_HEX: String = "#1A090F"
        const val BREACH_INK_HEX: String = "#FFF1F2"
        const val BREACH_MUTED_HEX: String = "#E7B5C0"
        const val BREACH_ACCENT_HEX: String = "#FB7185"
    }
}

// MARK: - 2. First-Breath 60-Second Calm Onboarding (3 Cards + 1-Tap Skip & Undo)

enum class FirstBreathOnboardingStep(
    val stepNumber: Int,
    val wireId: String,
    val estimatedSeconds: Int,
    val title: String,
    val calmSubtitle: String,
    val primaryActionLabel: String,
    val proofBadgeLabel: String
) {
    SEAL_YOUR_BUBBLE(
        stepNumber = 1,
        wireId = "seal_your_bubble",
        estimatedSeconds = 20,
        title = "1. Seal Your Bubble · 0 B Cloud",
        calmSubtitle = "Lock outbound WAN traffic to 0 B so every note, voice breath, and draft stays strictly on your silicon.",
        primaryActionLabel = "Seal 0 B Bubble",
        proofBadgeLabel = "0 B CLOUD · 20s"
    ),
    SPEAK_YOUR_FIRST_APP(
        stepNumber = 2,
        wireId = "speak_your_first_app",
        estimatedSeconds = 20,
        title = "2. Speak Your First App",
        calmSubtitle = "Describe a personal micro-app in one calm sentence and watch local FunctionGemma sculpt it offline.",
        primaryActionLabel = "Speak First App",
        proofBadgeLabel = "LOCAL APP · 20s"
    ),
    STAMP_YOUR_FOX_WAX_SEAL(
        stepNumber = 3,
        wireId = "stamp_your_fox_wax_seal",
        estimatedSeconds = 20,
        title = "3. Stamp Your Fox Wax Seal",
        calmSubtitle = "Mint your post-quantum swpoh1 ML-DSA-65 identity stamp inside hardware enclave with zero cloud accounts.",
        primaryActionLabel = "Stamp Fox Wax Seal",
        proofBadgeLabel = "swpoh1 · 20s"
    );

    companion object {
        const val TOTAL_ESTIMATED_SECONDS: Int = 60
    }
}

enum class FirstBreathStepOutcome(val wireId: String) {
    PENDING("pending"),
    COMPLETED("completed"),
    SKIPPED("skipped");
}

/**
 * Real non-error health/persistence/artifact receipt required before a First-Breath onboarding step
 * may advance to [FirstBreathStepOutcome.COMPLETED] / `"Verified"` (`AGENTS.md` Rules 3 & 4).
 */
@Immutable
data class FirstBreathStepEvidenceReceipt(
    val step: FirstBreathOnboardingStep,
    val verified: Boolean,
    val receiptId: String,
    val evidenceKind: String,
    val errorDetail: String? = null
) {
    fun isValidFor(targetStep: FirstBreathOnboardingStep): Boolean =
        step == targetStep &&
            verified &&
            receiptId.isNotBlank() &&
            !receiptId.trim().lowercase(Locale.US).startsWith("preset_") &&
            evidenceKind.isNotBlank() &&
            errorDetail.isNullOrBlank()
}

object FirstBreathEvidenceEvaluator {
    /**
     * Honest receipt summary for `UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR` (`Task 3`, `AGENTS.md` Rule 3):
     * - `"10/10 Axes Verified"` strictly when all 10 axes passed live measurement.
     * - `"8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"` when 8/10 passed and only A4/A5 remain `UNCHECKED`.
     * - `null` (fail-closed) when `!hasLiveProbeReceipt`, `doctorRunCount <= 0`, `failedAxisCount > 0`, or `checkedAxisCount < 8`.
     */
    fun modelDoctorVerificationReceiptSummary(report: SovereignModelDoctorReport?): String? =
        report?.honestVerificationReceiptSummary

    suspend fun verifyLiveStepEvidenceAsync(
        step: FirstBreathOnboardingStep,
        client: SelfwareSubstrateClient?,
        airGapHardLock: Boolean,
        ledgerMeasuredFromCore: Boolean = false,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): FirstBreathStepEvidenceReceipt = withContext(ioDispatcher) {
        verifyLiveStepEvidence(
            step = step,
            client = client,
            airGapHardLock = airGapHardLock,
            ledgerMeasuredFromCore = ledgerMeasuredFromCore
        )
    }

    fun verifyLiveStepEvidence(
        step: FirstBreathOnboardingStep,
        client: SelfwareSubstrateClient?,
        airGapHardLock: Boolean,
        ledgerMeasuredFromCore: Boolean = false
    ): FirstBreathStepEvidenceReceipt {
        if (client == null) {
            return FirstBreathStepEvidenceReceipt(
                step = step,
                verified = false,
                receiptId = "",
                evidenceKind = "missing_jni_client",
                errorDetail = "Native JNI runtime client unavailable; cannot verify ${step.wireId}"
            )
        }
        return when (step) {
            FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE -> runCatching {
                val ledger = client.recordOsTrafficStatsWitness(airGapHardLock = airGapHardLock)
                val postLockDelta = client.currentPostLockUidTxDelta()
                val measuredOk = ledgerMeasuredFromCore &&
                    ledger.cloudBytesMeasured &&
                    ledger.securityStatus == LedgerSecurityStatus.MEASURED &&
                    !ledger.isTelemetrySchemaOrBridgeBlocked &&
                    ledger.isAuthoritativeMeasuredZeroCloud &&
                    ledger.airGapLocked &&
                    airGapHardLock &&
                    postLockDelta == 0L
                if (!measuredOk) {
                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                        site = "FirstBreathEvidenceEvaluator.sealYourBubble.unmeasured",
                        error = null,
                        note = "ledgerMeasuredFromCore=$ledgerMeasuredFromCore cloudBytesMeasured=${ledger.cloudBytesMeasured} status=${ledger.securityStatus} posture=${ledger.osSocketPosture} airGapLocked=${ledger.airGapLocked} hardLock=$airGapHardLock postLockDelta=$postLockDelta"
                    )
                    FirstBreathStepEvidenceReceipt(
                        step = step,
                        verified = false,
                        receiptId = "",
                        evidenceKind = "health_ledger_receipt",
                        errorDetail = "Air-Gap 0 B native ledger receipt is not active or unmeasured"
                    )
                } else {
                    FirstBreathStepEvidenceReceipt(
                        step = step,
                        verified = true,
                        receiptId = "jni_ledger:cloud=0B:lan=${ledger.lanBytesSent}B",
                        evidenceKind = "health_ledger_receipt"
                    )
                }
            }.getOrElse { err ->
                if (err is IllegalStateException && err.message?.startsWith("ANR guard (Y2):") == true) {
                    throw err
                }
                design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                    "FirstBreathEvidenceEvaluator.sealYourBubble.recordWitness",
                    err
                )
                FirstBreathStepEvidenceReceipt(
                    step = step,
                    verified = false,
                    receiptId = "",
                    evidenceKind = "health_ledger_receipt",
                    errorDetail = err.message ?: "JNI ledger read failed"
                )
            }

            FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP -> runCatching {
                val apps = client.listMicroApps()
                val firstApp = apps.firstOrNull { it.appId.isNotBlank() }
                if (firstApp == null) {
                    FirstBreathStepEvidenceReceipt(
                        step = step,
                        verified = false,
                        receiptId = "",
                        evidenceKind = "artifact_persistence_receipt",
                        errorDetail = "No synthesized micro-app artifact persisted in local vault yet"
                    )
                } else {
                    FirstBreathStepEvidenceReceipt(
                        step = step,
                        verified = true,
                        receiptId = "micro_app_artifact:${firstApp.appId}",
                        evidenceKind = "artifact_persistence_receipt"
                    )
                }
            }.getOrElse { err ->
                design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                    "FirstBreathEvidenceEvaluator.speakYourFirstApp",
                    err
                )
                FirstBreathStepEvidenceReceipt(
                    step = step,
                    verified = false,
                    receiptId = "",
                    evidenceKind = "artifact_persistence_receipt",
                    errorDetail = err.message ?: "JNI micro-app query failed"
                )
            }

            FirstBreathOnboardingStep.STAMP_YOUR_FOX_WAX_SEAL -> runCatching {
                val obj = client.getOrCreatePqIdentity()
                val ok = obj.optBoolean("ok", false)
                val fp = obj.optString(
                    "fingerprint_sha256",
                    obj.optString("fingerprintSha256", obj.optString("key_id", ""))
                ).trim()
                if (!ok || fp.length < 16) {
                    FirstBreathStepEvidenceReceipt(
                        step = step,
                        verified = false,
                        receiptId = "",
                        evidenceKind = "pq_identity_persistence_receipt",
                        errorDetail = obj.optString("error", "Post-quantum swpoh1 identity receipt missing ok=true or valid fingerprint")
                    )
                } else {
                    FirstBreathStepEvidenceReceipt(
                        step = step,
                        verified = true,
                        receiptId = "swpoh1_pq_seal:${fp.take(16)}",
                        evidenceKind = "pq_identity_persistence_receipt"
                    )
                }
            }.getOrElse { err ->
                design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                    "FirstBreathEvidenceEvaluator.stampYourFoxWaxSeal",
                    err
                )
                FirstBreathStepEvidenceReceipt(
                    step = step,
                    verified = false,
                    receiptId = "",
                    evidenceKind = "pq_identity_persistence_receipt",
                    errorDetail = err.message ?: "JNI PQ identity query failed"
                )
            }
        }
    }
}

@Immutable
data class FirstBreathHistorySnapshot(
    val outcomes: Map<FirstBreathOnboardingStep, FirstBreathStepOutcome>,
    val activeStep: FirstBreathOnboardingStep,
    val verifiedReceipts: Map<FirstBreathOnboardingStep, FirstBreathStepEvidenceReceipt> = emptyMap(),
    val lastEvidenceRejection: String? = null
)

/**
 * Pure immutable state machine for the 3-card First-Breath flow with deterministic 1-tap `Skip`, `Undo`,
 * and strict non-error evidence receipt gating on step completion.
 */
@Immutable
data class FirstBreathOnboardingState(
    val outcomes: Map<FirstBreathOnboardingStep, FirstBreathStepOutcome> = defaultOutcomes(),
    val activeStep: FirstBreathOnboardingStep = FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
    val history: List<FirstBreathHistorySnapshot> = emptyList(),
    val verifiedReceipts: Map<FirstBreathOnboardingStep, FirstBreathStepEvidenceReceipt> = emptyMap(),
    val lastEvidenceRejection: String? = null
) {
    val canUndo: Boolean get() = history.isNotEmpty()

    val completedCount: Int
        get() = FirstBreathOnboardingStep.entries.count { isStepVerifiedCompleted(it) }

    val skippedCount: Int
        get() = FirstBreathOnboardingStep.entries.count { outcomes[it] == FirstBreathStepOutcome.SKIPPED }

    val isFlowFinished: Boolean
        get() = FirstBreathOnboardingStep.entries.all { step ->
            isStepVerifiedCompleted(step) || outcomes[step] == FirstBreathStepOutcome.SKIPPED
        }

    fun isStepVerifiedCompleted(step: FirstBreathOnboardingStep): Boolean =
        outcomes[step] == FirstBreathStepOutcome.COMPLETED &&
            verifiedReceipts[step]?.isValidFor(step) == true

    fun outcomeFor(step: FirstBreathOnboardingStep): FirstBreathStepOutcome {
        val raw = outcomes[step] ?: FirstBreathStepOutcome.PENDING
        return if (raw == FirstBreathStepOutcome.COMPLETED && !isStepVerifiedCompleted(step)) {
            FirstBreathStepOutcome.PENDING
        } else {
            raw
        }
    }

    /**
     * Advances [activeStep] to [FirstBreathStepOutcome.COMPLETED] STRICTLY when [receipt] is a valid
     * non-error health/persistence/artifact receipt for [activeStep]. Without a valid receipt, holds
     * [activeStep] in [FirstBreathStepOutcome.PENDING] and records [lastEvidenceRejection].
     */
    fun completingCurrentStep(receipt: FirstBreathStepEvidenceReceipt? = null): FirstBreathOnboardingState {
        if (isFlowFinished) return this
        val snapshot = FirstBreathHistorySnapshot(
            outcomes = outcomes,
            activeStep = activeStep,
            verifiedReceipts = verifiedReceipts,
            lastEvidenceRejection = lastEvidenceRejection
        )
        if (receipt == null || !receipt.isValidFor(activeStep)) {
            val detail = receipt?.errorDetail?.takeIf { it.isNotBlank() }
                ?: "Real non-error health/persistence/artifact receipt required before advancing to Verified"
            return FirstBreathOnboardingState(
                outcomes = outcomes,
                activeStep = activeStep,
                history = history + snapshot,
                verifiedReceipts = verifiedReceipts,
                lastEvidenceRejection = "UNVERIFIED[missing_${activeStep.wireId}_receipt] · $detail"
            )
        }
        val updatedOutcomes = linkedMapOf<FirstBreathOnboardingStep, FirstBreathStepOutcome>().apply {
            FirstBreathOnboardingStep.entries.forEach { put(it, outcomeFor(it)) }
            put(activeStep, FirstBreathStepOutcome.COMPLETED)
        }
        val updatedReceipts = LinkedHashMap(verifiedReceipts).apply {
            put(activeStep, receipt)
        }
        val nextStep = FirstBreathOnboardingStep.entries.firstOrNull {
            updatedOutcomes[it] == FirstBreathStepOutcome.PENDING
        } ?: activeStep
        return FirstBreathOnboardingState(
            outcomes = updatedOutcomes,
            activeStep = nextStep,
            history = history + snapshot,
            verifiedReceipts = updatedReceipts,
            lastEvidenceRejection = null
        )
    }

    fun skippingCurrentStep(): FirstBreathOnboardingState {
        if (isFlowFinished) return this
        val snapshot = FirstBreathHistorySnapshot(
            outcomes = outcomes,
            activeStep = activeStep,
            verifiedReceipts = verifiedReceipts,
            lastEvidenceRejection = lastEvidenceRejection
        )
        val updated = linkedMapOf<FirstBreathOnboardingStep, FirstBreathStepOutcome>().apply {
            FirstBreathOnboardingStep.entries.forEach { put(it, outcomeFor(it)) }
            put(activeStep, FirstBreathStepOutcome.SKIPPED)
        }
        val nextStep = FirstBreathOnboardingStep.entries.firstOrNull {
            updated[it] == FirstBreathStepOutcome.PENDING
        } ?: activeStep
        return FirstBreathOnboardingState(
            outcomes = updated,
            activeStep = nextStep,
            history = history + snapshot,
            verifiedReceipts = verifiedReceipts,
            lastEvidenceRejection = null
        )
    }

    fun undoingLastAction(): FirstBreathOnboardingState {
        val previous = history.lastOrNull() ?: return this
        return FirstBreathOnboardingState(
            outcomes = previous.outcomes,
            activeStep = previous.activeStep,
            history = history.dropLast(1),
            verifiedReceipts = previous.verifiedReceipts,
            lastEvidenceRejection = previous.lastEvidenceRejection
        )
    }

    fun applyingTo(base: SovereigntyMilestones): SovereigntyMilestones {
        val step1Verified = isStepVerifiedCompleted(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE)
        val step2Verified = isStepVerifiedCompleted(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP)
        val step3Verified = isStepVerifiedCompleted(FirstBreathOnboardingStep.STAMP_YOUR_FOX_WAX_SEAL)
        val nextReceipts = buildSet {
            addAll(base.verifiedQuestReceipts)
            if (step1Verified) add(UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE)
            if (step2Verified) add(UnlockQuestKind.SPEAK_FIRST_MICRO_APP)
            if (step3Verified) add(UnlockQuestKind.STAMP_PQ_FOX_SEAL)
        }
        return base.copy(
            zeroCloudBubbleSealed = base.zeroCloudBubbleSealed || step1Verified,
            firstMicroAppSpoken = base.firstMicroAppSpoken || step2Verified,
            pqIdentitySealed = base.pqIdentitySealed || step3Verified,
            hasVerifiedZeroEgressReceipt = base.hasVerifiedZeroEgressReceipt || step1Verified,
            verifiedQuestReceipts = nextReceipts
        )
    }

    companion object {
        private fun defaultOutcomes(): Map<FirstBreathOnboardingStep, FirstBreathStepOutcome> =
            FirstBreathOnboardingStep.entries.associateWith { FirstBreathStepOutcome.PENDING }

        val initial: FirstBreathOnboardingState = FirstBreathOnboardingState()
    }
}

// MARK: - 3. Lv.7 Defining Self-Singularity 3-Pillar Telemetry (Capability Unlocks, Compute Speed, Latent Mechanistic)

enum class AchievedCapabilityUnlock(val wireId: String, val shortLabel: String) {
    ZERO_CLOUD_AIRLOCK("zero_cloud_airlock", "0 B Cloud Airlock"),
    POST_QUANTUM_IDENTITY("post_quantum_identity", "swpoh1 PQ Seal"),
    SPOKEN_MICRO_APP("spoken_micro_app", "Spoken Micro-App"),
    LIVE_UI_SCULPTING("live_ui_sculpting", "Live UI Sculptor"),
    FULL_SILICON_RUNTIME("full_silicon_runtime", "Full-Silicon GGUF"),
    PERIPHERAL_HARDWARE_LINK("peripheral_hardware_link", "Hardware Lab Link"),
    ORTHOGONAL_LORA_VAULT("orthogonal_lora_vault", "100-LoRA Skill Vault"),
    SELF_EVOLUTION_LOOP("self_evolution_loop", "Self-Evolution Gate");

    fun isAchievedIn(milestones: SovereigntyMilestones): Boolean = when (this) {
        ZERO_CLOUD_AIRLOCK -> milestones.zeroCloudBubbleSealed && milestones.sanitizedEgressBytes == 0
        POST_QUANTUM_IDENTITY -> milestones.pqIdentitySealed
        SPOKEN_MICRO_APP -> milestones.firstMicroAppSpoken
        LIVE_UI_SCULPTING -> milestones.sanitizedLiveUiSculptedCount >= 2
        FULL_SILICON_RUNTIME -> milestones.fullSiliconRuntimeVerified && !milestones.unboxedQuarantinedModel
        PERIPHERAL_HARDWARE_LINK -> milestones.sanitizedHardwarePeripheralsCount >= 1
        ORTHOGONAL_LORA_VAULT -> milestones.loraVaultEncrypted && milestones.sanitizedActiveLoraSkillsCount >= 2
        SELF_EVOLUTION_LOOP -> milestones.selfEvolutionCycleVerified && !milestones.hasHonestBreach
    }

    companion object {
        fun verifiedUnlocks(milestones: SovereigntyMilestones): List<AchievedCapabilityUnlock> =
            entries.filter { it.isAchievedIn(milestones) }
    }
}

enum class SiliconComputePlane(val wireId: String, val shortCode: String) {
    CPU_SIMD("cpu_simd", "CPU·SIMD"),
    GPU_SHADER("gpu_shader", "GPU·ALU"),
    NEURAL_ACCELERATOR("neural_accelerator", "NPU·ANE"),
    UNIFIED_MEMORY_FABRIC("unified_memory_fabric", "UMA·DH2");
}

/** Pillar 2: Compute & Speed of Compute (`tok/s`, `TTFT ms`, 4-plane silicon amplification). */
@Immutable
data class ComputeVelocityTelemetry(
    val decodeTokensPerSec: Double,
    val ttftMilliseconds: Double,
    val activePlanes: List<SiliconComputePlane>,
    val amplificationFactor: Double
) {
    val sanitizedDecodeTokPerSec: Double
        get() = if (decodeTokensPerSec.isFinite()) max(0.0, decodeTokensPerSec) else 0.0
    val sanitizedTtftMs: Double
        get() = if (ttftMilliseconds.isFinite()) max(0.0, ttftMilliseconds) else 0.0
    val normalizedPlanes: List<SiliconComputePlane>
        get() = SiliconComputePlane.entries.filter { activePlanes.contains(it) }
    val sanitizedAmplification: Double
        get() = if (amplificationFactor.isFinite()) max(1.0, amplificationFactor) else 1.0

    val activePlaneCount: Int get() = normalizedPlanes.size
    val isFourPlaneAmplified: Boolean get() = activePlaneCount == SiliconComputePlane.entries.size

    val velocitySummary: String
        get() = String.format(
            Locale.US,
            "%.1f tok/s · %.1f ms TTFT · %d/4 Planes (%.1fx)",
            sanitizedDecodeTokPerSec,
            sanitizedTtftMs,
            activePlaneCount,
            sanitizedAmplification
        )
}

/** Pillar 3: Multidimensional Latent-Space Mechanistic Compute (`L=1..4` recurrent latent convergence + orthogonal LoRA subspaces). */
@Immutable
data class LatentMechanisticTelemetry(
    val recurrentLoopDepth: Int,
    val maxRecurrentLoops: Int = 4,
    val latentConvergenceResidual: Double,
    val activeOrthogonalLoraSubspaces: Int,
    val maxPairwiseCosineOverlap: Double,
    val latentRankSummary: String = "d=2048 · r=16×4"
) {
    val clampedMaxLoops: Int get() = maxRecurrentLoops.coerceIn(1, 4)
    val clampedLoopDepth: Int get() = recurrentLoopDepth.coerceIn(1, clampedMaxLoops)
    val sanitizedResidual: Double
        get() = if (latentConvergenceResidual.isFinite()) max(0.0, latentConvergenceResidual) else 1.0
    val clampedLoraSubspaces: Int get() = activeOrthogonalLoraSubspaces.coerceIn(0, 100)
    val sanitizedCosineOverlap: Double
        get() = if (maxPairwiseCosineOverlap.isFinite()) maxPairwiseCosineOverlap.coerceIn(0.0, 1.0) else 1.0

    val isLatentConverged: Boolean
        get() = sanitizedResidual <= CONVERGENCE_THRESHOLD

    val isOrthogonalSubspaceVerified: Boolean
        get() = clampedLoraSubspaces > 0 && sanitizedCosineOverlap <= ORTHOGONALITY_MAX_COSINE_THRESHOLD

    val mechanisticSummary: String
        get() {
            val convTag = if (isLatentConverged) "Converged" else "Iterating"
            return String.format(
                Locale.US,
                "L=%d/%d %s (Δ=%.3f) · %d LoRA Subspaces (cos<=%.3f)",
                clampedLoopDepth,
                clampedMaxLoops,
                convTag,
                sanitizedResidual,
                clampedLoraSubspaces,
                sanitizedCosineOverlap
            )
        }

    companion object {
        const val CONVERGENCE_THRESHOLD: Double = 0.05
        const val ORTHOGONALITY_MAX_COSINE_THRESHOLD: Double = 0.05
    }
}

// MARK: - 4. Tap-to-Verify Cryptographic Proof Pills (1:1 iOS Parity)

enum class SovereignCryptoProofDomain(
    val wireId: String,
    val pillLabel: String,
    val cryptographicSpec: String
) {
    ZERO_BYTE_LEDGER("zero_byte_ledger", "0 B Ledger", "RFC1918 Airlock · 0 B WAN Receipt"),
    PQ_DSA_ATTESTATION("swpoh1_ml_dsa_65", "swpoh1 ML-DSA-65", "FIPS 204 ML-DSA-65 Post-Quantum Seal"),
    BURNABLE_PERSONA("l3_burnable", "L3_BURNABLE", "L3_BURNABLE Compartmentalized Persona"),
    SOVEREIGN_PASSKEY("swpass_v1", "swpass-v1", "swpass-v1 Hardware Enclave Binding"),
    HUNDRED_LORA_VAULT("lora_100_vault", "100-LoRA Vault", "ChaCha20-Poly1305 100-LoRA Enclave");
}

enum class CryptoProofStatus(val wireId: String, val shortBadge: String) {
    VERIFIED("verified", "VERIFIED"),
    UNMEASURED("unmeasured", "UNMEASURED · NOT PROBED"),
    PENDING_SETUP("pending_setup", "UNSEALED"),
    BREACH_BLOCKED("breach_blocked", "BREACH");
}

@Immutable
data class CryptoProofReceipt(
    val domain: SovereignCryptoProofDomain,
    val status: CryptoProofStatus,
    val witnessToken: String,
    val plainExplanation: String
) {
    val id: String get() = domain.wireId

    companion object {
        fun evaluate(domain: SovereignCryptoProofDomain, milestones: SovereigntyMilestones): CryptoProofReceipt = when (domain) {
            SovereignCryptoProofDomain.ZERO_BYTE_LEDGER -> {
                if (milestones.sanitizedEgressBytes > 0) {
                    CryptoProofReceipt(
                        domain = domain,
                        status = CryptoProofStatus.BREACH_BLOCKED,
                        witnessToken = "${milestones.sanitizedEgressBytes} B WAN EGRESS",
                        plainExplanation = "Outbound bytes detected (${milestones.sanitizedEgressBytes} B); green 100% Privacy Shield withheld until 0 B bubble is re-sealed."
                    )
                } else if (milestones.zeroCloudBubbleSealed && milestones.hasVerifiedZeroEgressReceipt) {
                    CryptoProofReceipt(
                        domain = domain,
                        status = CryptoProofStatus.VERIFIED,
                        witnessToken = "0 B WAN · measured_ledger",
                        plainExplanation = "Verified 0 B outbound cloud traffic from live native ledger receipt; all inference and storage remain inside your local bubble."
                    )
                } else if (milestones.zeroCloudBubbleSealed) {
                    CryptoProofReceipt(
                        domain = domain,
                        status = CryptoProofStatus.UNMEASURED,
                        witnessToken = "UNMEASURED · NOT PROBED",
                        plainExplanation = "UNMEASURED · NOT PROBED — 0 B bubble target configured without a live native PrivacyLedger receipt."
                    )
                } else {
                    CryptoProofReceipt(
                        domain = domain,
                        status = CryptoProofStatus.PENDING_SETUP,
                        witnessToken = "UNMEASURED · NOT PROBED",
                        plainExplanation = "UNMEASURED · NOT PROBED — seal your 0 B Cloud Bubble to record a live native zero-egress receipt."
                    )
                }
            }
            SovereignCryptoProofDomain.PQ_DSA_ATTESTATION -> when {
                milestones.pqIdentitySealed && UnlockQuestKind.STAMP_PQ_FOX_SEAL in milestones.verifiedQuestReceipts ->
                    CryptoProofReceipt(domain, CryptoProofStatus.VERIFIED, "swpoh1:mldsa65:verified", "Post-quantum ML-DSA-65 Fox Wax Seal stamped and persisted locally with zero remote authority.")
                milestones.pqIdentitySealed ->
                    CryptoProofReceipt(domain, CryptoProofStatus.UNMEASURED, "UNMEASURED · NOT PROBED", "UNMEASURED · NOT PROBED — swpoh1 seal previewed without a live enclave persistence receipt.")
                else ->
                    CryptoProofReceipt(domain, CryptoProofStatus.PENDING_SETUP, "swpoh1:unstamped", "Stamp your Fox Wax Seal whenever ready to mint a local ML-DSA-65 attestation key.")
            }
            SovereignCryptoProofDomain.BURNABLE_PERSONA -> when {
                milestones.burnablePersonaActive && UnlockQuestKind.ACTIVATE_BURNABLE_PERSONA in milestones.verifiedQuestReceipts ->
                    CryptoProofReceipt(domain, CryptoProofStatus.VERIFIED, "L3_BURNABLE:verified", "Ephemeral L3_BURNABLE persona boundary verified active; context rotates cleanly on demand.")
                milestones.burnablePersonaActive ->
                    CryptoProofReceipt(domain, CryptoProofStatus.UNMEASURED, "UNMEASURED · NOT PROBED", "UNMEASURED · NOT PROBED — L3_BURNABLE persona previewed without a live persona runtime receipt.")
                else ->
                    CryptoProofReceipt(domain, CryptoProofStatus.PENDING_SETUP, "L3_BURNABLE:standby", "Enable L3_BURNABLE persona isolation to separate sensitive experiments from daily workspaces.")
            }
            SovereignCryptoProofDomain.SOVEREIGN_PASSKEY -> when {
                milestones.passkeyVaultBound && UnlockQuestKind.BIND_ENCLAVE_PASSKEY in milestones.verifiedQuestReceipts ->
                    CryptoProofReceipt(domain, CryptoProofStatus.VERIFIED, "swpass-v1:enclave_verified", "Hardware-backed swpass-v1 passkey verified bound to local biometric enclave.")
                milestones.passkeyVaultBound ->
                    CryptoProofReceipt(domain, CryptoProofStatus.UNMEASURED, "UNMEASURED · NOT PROBED", "UNMEASURED · NOT PROBED — swpass-v1 passkey previewed without a live hardware keystore receipt.")
                else ->
                    CryptoProofReceipt(domain, CryptoProofStatus.PENDING_SETUP, "swpass-v1:unbound", "Bind a local swpass-v1 hardware passkey to protect private vaults without passwords.")
            }
            SovereignCryptoProofDomain.HUNDRED_LORA_VAULT -> when {
                milestones.unboxedQuarantinedModel ->
                    CryptoProofReceipt(domain, CryptoProofStatus.BREACH_BLOCKED, "QUARANTINE UNBOXED", "An unverified model is outside Warden Sandbox; contain it to restore vault safety.")
                milestones.loraVaultEncrypted && UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT in milestones.verifiedQuestReceipts ->
                    CryptoProofReceipt(domain, CryptoProofStatus.VERIFIED, "100-LoRA:${milestones.sanitizedActiveLoraSkillsCount} verified", "Encrypted 100-LoRA skill vault verified sealed at rest with orthogonal subspace isolation.")
                milestones.loraVaultEncrypted ->
                    CryptoProofReceipt(domain, CryptoProofStatus.UNMEASURED, "UNMEASURED · NOT PROBED", "UNMEASURED · NOT PROBED — 100-LoRA vault previewed without a live encrypted adapter receipt.")
                else ->
                    CryptoProofReceipt(domain, CryptoProofStatus.PENDING_SETUP, "100-LoRA:unsealed", "Encrypt your local 100-LoRA Vault to compose personal skill adapters privately.")
            }
        }
    }
}

// MARK: - 5. Next-Best-Unlock Recommender (Strictly 1..3 Quests, <= 280 Chars, Plain Non-Blaming Guidance)

enum class UnlockQuestKind(val wireId: String) {
    CONTAIN_QUARANTINED_MODEL("contain_quarantined_model"),
    RESEAL_ZERO_EGRESS_BUBBLE("reseal_zero_egress_bubble"),
    SEAL_FIRST_CLOUD_BUBBLE("seal_first_cloud_bubble"),
    SPEAK_FIRST_MICRO_APP("speak_first_micro_app"),
    STAMP_PQ_FOX_SEAL("stamp_pq_fox_seal"),
    VERIFY_TEN_AXIS_DOCTOR("verify_ten_axis_doctor"),
    SCULPT_LIVE_INTERFACE("sculpt_live_interface"),
    BIND_ENCLAVE_PASSKEY("bind_enclave_passkey"),
    ACTIVATE_BURNABLE_PERSONA("activate_burnable_persona"),
    UNLOCK_FULL_SILICON_RUNTIME("unlock_full_silicon_runtime"),
    LINK_HARDWARE_PERIPHERAL("link_hardware_peripheral"),
    ENCRYPT_HUNDRED_LORA_VAULT("encrypt_hundred_lora_vault"),
    RUN_SELF_EVOLUTION_GATE("run_self_evolution_gate"),
    STEWARDSHIP_SNAPSHOT("stewardship_snapshot");
}

@Immutable
data class NextBestUnlockQuest(
    val kind: UnlockQuestKind,
    val title: String,
    val rawGuidanceText: String,
    val axisBadge: String,
    val pointsGainLabel: String,
    val ctaTitle: String
) {
    val id: String get() = kind.wireId
    val guidanceText: String get() = rawGuidanceText.take(MAX_GUIDANCE_CHARS)

    companion object {
        const val MAX_GUIDANCE_CHARS: Int = 280
    }
}

object NextBestUnlockRecommender {
    /** Recommends strictly `1..3` progressive-disclosure quests (`<= 280` chars each, calm & non-blaming). */
    fun recommend(milestones: SovereigntyMilestones): List<NextBestUnlockQuest> {
        val quests = mutableListOf<NextBestUnlockQuest>()

        if (milestones.unboxedQuarantinedModel) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.CONTAIN_QUARANTINED_MODEL,
                title = "Place Model in Warden Sandbox",
                rawGuidanceText = "Move the unverified model back into read-only Warden Sandbox so local drafts stay safe and your rank ceiling lifts cleanly.",
                axisBadge = "SAFE RECOVERY",
                pointsGainLabel = "Lift Lv.3 Cap",
                ctaTitle = "Contain in Warden"
            )
        }
        if (milestones.sanitizedEgressBytes > 0) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE,
                title = "Re-Seal 0 B Cloud Airlock",
                rawGuidanceText = "Pause outbound network traffic and lock the 0 B Cloud Bubble so every future session runs privately on your device.",
                axisBadge = "SAFE RECOVERY",
                pointsGainLabel = "Restore 0 B",
                ctaTitle = "Re-Seal 0 B Bubble"
            )
        }
        if (!milestones.zeroCloudBubbleSealed && milestones.sanitizedEgressBytes == 0) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                title = "Seal Your 0 B Cloud Bubble",
                rawGuidanceText = "Engage the local zero-egress airlock so prompts, voice notes, and micro-apps stay 100% on your silicon.",
                axisBadge = "PRIVACY SHIELD",
                pointsGainLabel = "+25 Privacy",
                ctaTitle = "Seal 0 B Bubble"
            )
        }
        if (!milestones.firstMicroAppSpoken && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.SPEAK_FIRST_MICRO_APP,
                title = "Speak Your First Micro-App",
                rawGuidanceText = "Say one plain sentence to generate a personal tool offline — no coding or cloud login needed.",
                axisBadge = "BUILDER AGENCY",
                pointsGainLabel = "+18 Agency",
                ctaTitle = "Speak First App"
            )
        }
        if (!milestones.pqIdentitySealed && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.STAMP_PQ_FOX_SEAL,
                title = "Stamp Your Fox Wax Seal",
                rawGuidanceText = "Mint a local post-quantum swpoh1 ML-DSA-65 attestation key inside your device enclave in one tap.",
                axisBadge = "PRIVACY SHIELD",
                pointsGainLabel = "+20 Privacy",
                ctaTitle = "Stamp Fox Seal"
            )
        }
        if (!milestones.modelDoctorTenAxisVerified && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR,
                title = "Run 15s Local Model Doctor",
                rawGuidanceText = "Verify >=8/10 local GGUF magic/SHA-256, DH2 KV, airlock, and thermal axes via JNI (A4/A5 stay Unchecked until live weights load).",
                axisBadge = "PRIVACY SHIELD",
                pointsGainLabel = "+15 Privacy",
                ctaTitle = "Verify 10 Axes"
            )
        }
        if (milestones.sanitizedLiveUiSculptedCount < 4 && quests.size < 3) {
            val delta = min(16, (4 - milestones.sanitizedLiveUiSculptedCount) * 4)
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.SCULPT_LIVE_INTERFACE,
                title = "Sculpt a Live UI Surface",
                rawGuidanceText = "Restyle any card, palette, or layout live on screen; every change is reversible anytime.",
                axisBadge = "BUILDER AGENCY",
                pointsGainLabel = "+$delta Agency",
                ctaTitle = "Sculpt Live UI"
            )
        }
        if (!milestones.passkeyVaultBound && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.BIND_ENCLAVE_PASSKEY,
                title = "Bind swpass-v1 Enclave Passkey",
                rawGuidanceText = "Protect private workspaces with your local biometric enclave instead of memorized passwords.",
                axisBadge = "PRIVACY SHIELD",
                pointsGainLabel = "+15 Privacy",
                ctaTitle = "Bind swpass-v1"
            )
        }
        if (!milestones.burnablePersonaActive && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.ACTIVATE_BURNABLE_PERSONA,
                title = "Enable L3_BURNABLE Persona",
                rawGuidanceText = "Spin up a clean compartmentalized persona space that you can rotate or archive in one tap.",
                axisBadge = "PRIVACY SHIELD",
                pointsGainLabel = "+15 Privacy",
                ctaTitle = "Enable L3_BURNABLE"
            )
        }
        if (!milestones.fullSiliconRuntimeVerified && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.UNLOCK_FULL_SILICON_RUNTIME,
                title = "Activate Full-Silicon Runtime",
                rawGuidanceText = "Enable 4-plane local acceleration with DH2 4-bit KV caching for smooth offline reasoning.",
                axisBadge = "BUILDER AGENCY",
                pointsGainLabel = "+18 Agency",
                ctaTitle = "Activate 4-Plane"
            )
        }
        if ((!milestones.loraVaultEncrypted || milestones.sanitizedActiveLoraSkillsCount < 4) && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT,
                title = "Seal 100-LoRA Skill Subspace",
                rawGuidanceText = "Encrypt your personal 100-LoRA skill vault and compose orthogonal local adapters without interference.",
                axisBadge = "DUAL SOVEREIGNTY",
                pointsGainLabel = "+LoRA Vault",
                ctaTitle = "Seal LoRA Vault"
            )
        }
        if (milestones.sanitizedHardwarePeripheralsCount < 2 && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.LINK_HARDWARE_PERIPHERAL,
                title = "Link a Local Sensor or LAN Peer",
                rawGuidanceText = "Connect an offline sensor, Bluetooth tool, or paired RFC-1918 LAN Ed25519 + Hardware-Attested Pairing desktop node whenever useful.",
                axisBadge = "BUILDER AGENCY",
                pointsGainLabel = "+8 Agency",
                ctaTitle = "Link Hardware"
            )
        }
        if (!milestones.selfEvolutionCycleVerified && quests.size < 3) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.RUN_SELF_EVOLUTION_GATE,
                title = "Complete Test-Gated Self-Evolution",
                rawGuidanceText = "Let your local agent synthesize and test-verify a custom skill upgrade strictly inside your sandbox.",
                axisBadge = "SELF-SINGULARITY",
                pointsGainLabel = "+16 Agency",
                ctaTitle = "Verify Evolution"
            )
        }
        if (quests.isEmpty()) {
            quests += NextBestUnlockQuest(
                kind = UnlockQuestKind.STEWARDSHIP_SNAPSHOT,
                title = "Archive Signed swpoh1 Snapshot",
                rawGuidanceText = "Your Lv.7 Self-Singularity vault is 100% private with zero streak decay — export an offline backup anytime at your own pace.",
                axisBadge = "STEWARDSHIP",
                pointsGainLabel = "100/100 Kept",
                ctaTitle = "Verify Snapshot"
            )
        }
        return quests.take(3)
    }
}

// MARK: - 6. Grounded Journey Presets & Ceremonial FoxWaxSealView (1:1 iOS Parity)

@Immutable
data class SovereignJourneyPreset(
    val presetId: String,
    val label: String,
    val milestones: SovereigntyMilestones,
    val onboardingState: FirstBreathOnboardingState,
    val computeTelemetry: ComputeVelocityTelemetry,
    val latentTelemetry: LatentMechanisticTelemetry
) {
    companion object {
        val freshAwakenedGuest = SovereignJourneyPreset(
            presetId = "fresh_awakened_guest",
            label = "Lv.1 Guest",
            milestones = SovereigntyMilestones(),
            onboardingState = FirstBreathOnboardingState.initial,
            computeTelemetry = ComputeVelocityTelemetry(
                decodeTokensPerSec = 28.4,
                ttftMilliseconds = 62.0,
                activePlanes = listOf(SiliconComputePlane.CPU_SIMD),
                amplificationFactor = 1.0
            ),
            latentTelemetry = LatentMechanisticTelemetry(
                recurrentLoopDepth = 1,
                maxRecurrentLoops = 4,
                latentConvergenceResidual = 0.084,
                activeOrthogonalLoraSubspaces = 0,
                maxPairwiseCosineOverlap = 0.0,
                latentRankSummary = "d=1024 · Tier-0 Baseline"
            )
        )

        val sealedKeyholder = SovereignJourneyPreset(
            presetId = "sealed_keyholder",
            label = "Lv.3 Keyholder",
            milestones = SovereigntyMilestones(
                zeroCloudBubbleSealed = true,
                pqIdentitySealed = true,
                firstMicroAppSpoken = true
            ),
            onboardingState = FirstBreathOnboardingState.initial,
            computeTelemetry = ComputeVelocityTelemetry(
                decodeTokensPerSec = 39.2,
                ttftMilliseconds = 44.5,
                activePlanes = listOf(SiliconComputePlane.CPU_SIMD, SiliconComputePlane.UNIFIED_MEMORY_FABRIC),
                amplificationFactor = 1.9
            ),
            latentTelemetry = LatentMechanisticTelemetry(
                recurrentLoopDepth = 2,
                maxRecurrentLoops = 4,
                latentConvergenceResidual = 0.038,
                activeOrthogonalLoraSubspaces = 1,
                maxPairwiseCosineOverlap = 0.012,
                latentRankSummary = "d=1536 · r=8×2"
            )
        )

        val fullSiliconNavigator = SovereignJourneyPreset(
            presetId = "full_silicon_navigator",
            label = "Lv.5 Navigator",
            milestones = SovereigntyMilestones(
                zeroCloudBubbleSealed = true,
                pqIdentitySealed = true,
                passkeyVaultBound = true,
                modelDoctorTenAxisVerified = true,
                firstMicroAppSpoken = true,
                liveUiSculptedCount = 3,
                fullSiliconRuntimeVerified = true,
                activeLoraSkillsCount = 2
            ),
            onboardingState = FirstBreathOnboardingState.initial,
            computeTelemetry = ComputeVelocityTelemetry(
                decodeTokensPerSec = 46.8,
                ttftMilliseconds = 36.1,
                activePlanes = listOf(
                    SiliconComputePlane.CPU_SIMD,
                    SiliconComputePlane.GPU_SHADER,
                    SiliconComputePlane.UNIFIED_MEMORY_FABRIC
                ),
                amplificationFactor = 2.9
            ),
            latentTelemetry = LatentMechanisticTelemetry(
                recurrentLoopDepth = 3,
                maxRecurrentLoops = 4,
                latentConvergenceResidual = 0.022,
                activeOrthogonalLoraSubspaces = 4,
                maxPairwiseCosineOverlap = 0.019,
                latentRankSummary = "d=2048 · r=16×3"
            )
        )

        val breachCappedQuarantine = SovereignJourneyPreset(
            presetId = "breach_capped_quarantine",
            label = "Breach Cap <=Lv.3",
            milestones = SovereigntyMilestones(
                zeroCloudBubbleSealed = true,
                pqIdentitySealed = true,
                burnablePersonaActive = true,
                passkeyVaultBound = true,
                modelDoctorTenAxisVerified = true,
                loraVaultEncrypted = true,
                firstMicroAppSpoken = true,
                liveUiSculptedCount = 4,
                fullSiliconRuntimeVerified = true,
                hardwarePeripheralsLinkedCount = 2,
                activeLoraSkillsCount = 4,
                selfEvolutionCycleVerified = true,
                unconsentedEgressBytes = 128,
                unboxedQuarantinedModel = true
            ),
            onboardingState = FirstBreathOnboardingState.initial,
            computeTelemetry = ComputeVelocityTelemetry(
                decodeTokensPerSec = 19.5,
                ttftMilliseconds = 88.0,
                activePlanes = listOf(SiliconComputePlane.CPU_SIMD),
                amplificationFactor = 1.0
            ),
            latentTelemetry = LatentMechanisticTelemetry(
                recurrentLoopDepth = 1,
                maxRecurrentLoops = 2,
                latentConvergenceResidual = 0.091,
                activeOrthogonalLoraSubspaces = 0,
                maxPairwiseCosineOverlap = 0.140,
                latentRankSummary = "Clamped · Breach Containment"
            )
        )

        val selfSingularityMaster = SovereignJourneyPreset(
            presetId = "self_singularity_master",
            label = "Lv.7 Self-Singularity",
            milestones = SovereigntyMilestones(
                zeroCloudBubbleSealed = true,
                pqIdentitySealed = true,
                burnablePersonaActive = true,
                passkeyVaultBound = true,
                modelDoctorTenAxisVerified = true,
                loraVaultEncrypted = true,
                firstMicroAppSpoken = true,
                liveUiSculptedCount = 4,
                fullSiliconRuntimeVerified = true,
                hardwarePeripheralsLinkedCount = 2,
                activeLoraSkillsCount = 4,
                selfEvolutionCycleVerified = true,
                unconsentedEgressBytes = 0,
                unboxedQuarantinedModel = false,
                idleDaysSinceLastSession = 42
            ),
            onboardingState = FirstBreathOnboardingState.initial,
            computeTelemetry = ComputeVelocityTelemetry(
                decodeTokensPerSec = 54.8,
                ttftMilliseconds = 29.4,
                activePlanes = SiliconComputePlane.entries,
                amplificationFactor = 3.8
            ),
            latentTelemetry = LatentMechanisticTelemetry(
                recurrentLoopDepth = 4,
                maxRecurrentLoops = 4,
                latentConvergenceResidual = 0.011,
                activeOrthogonalLoraSubspaces = 12,
                maxPairwiseCosineOverlap = 0.007,
                latentRankSummary = "d=2048 · r=16×4 Orthogonal"
            )
        )

        val builtInPresets: List<SovereignJourneyPreset> = listOf(
            freshAwakenedGuest,
            sealedKeyholder,
            fullSiliconNavigator,
            breachCappedQuarantine,
            selfSingularityMaster
        )
    }
}

fun resolveCeremonialFoxSealState(milestones: SovereigntyMilestones): FoxWaxSealState = when {
    milestones.hasHonestBreach -> FoxWaxSealState.REFUSAL_BLOCKED
    milestones.pqIdentitySealed && UnlockQuestKind.STAMP_PQ_FOX_SEAL in milestones.verifiedQuestReceipts ->
        FoxWaxSealState.SEALED_VERIFIED
    else -> FoxWaxSealState.IDLE_BREATHING
}

fun resolveCeremonialFoxSealPalette(milestones: SovereigntyMilestones): FoxWaxSealPalette =
    if (milestones.hasHonestBreach) FoxWaxSealPalette.CRIMSON_CLASSIC else milestones.derivedRank.ceremonialSealPalette

/** Ceremonial rank emblem integrating [FoxWaxSealStamp] with honest breach-lock refusal semantics. */
@Composable
fun FoxWaxSealView(
    milestones: SovereigntyMilestones,
    size: Dp = 60.dp,
    reduceMotion: Boolean = false,
    onStamp: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val sealState = resolveCeremonialFoxSealState(milestones)
    val sealPalette = resolveCeremonialFoxSealPalette(milestones)
    val rank = milestones.derivedRank
    val labelColor = if (milestones.hasHonestBreach) {
        Color(HexColor.parseArgb(SovereigntyMilestones.BREACH_ACCENT_HEX, HexColor.COBALT_ARGB))
    } else {
        rank.accentColor
    }

    Column(
        modifier = modifier
            .semantics(mergeDescendants = true) {
                contentDescription = "Ceremonial Fox Wax Seal, ${rank.displayName}, ${sealState.accessibilitySummary}"
            }
            .testTag("singularity_fox_wax_seal_badge"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        FoxWaxSealStamp(
            state = sealState,
            palette = sealPalette,
            size = size,
            reduceMotion = reduceMotion,
            onStamp = onStamp
        )
        Text(
            text = if (milestones.hasHonestBreach) "LV.${rank.level} CAP" else "LV.${rank.level}",
            color = labelColor,
            fontSize = 10.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace
        )
    }
}

/**
 * WCAG 1.4.11 (`>= 3.0:1` non-text contrast) resolved ring progress and unfilled track colors
 * across both Light (`SelfwarePalette.Light`) and Dark (`SelfwarePalette.Dark`) surfaces (`P2`).
 */
@Immutable
data class DualRingResolvedColors(
    val outerProgress: Color,
    val outerTrack: Color,
    val innerProgress: Color,
    val innerTrack: Color
)

fun resolveDualRingColors(
    milestones: SovereigntyMilestones,
    palette: SelfwarePalette
): DualRingResolvedColors = if (palette.isDark) {
    val outerProgress = when {
        milestones.hasHonestBreach -> Color(HexColor.parseArgb(SovereigntyMilestones.BREACH_ACCENT_HEX, HexColor.COBALT_ARGB))
        milestones.isGreenPrivacyShieldEarned -> Color(HexColor.parseArgb("#34D399", HexColor.COBALT_ARGB))
        else -> Color(HexColor.parseArgb("#60A5FA", HexColor.COBALT_ARGB))
    }
    val outerTrack = when {
        milestones.hasHonestBreach -> Color(0xFFB8566A)
        milestones.isGreenPrivacyShieldEarned -> Color(0xFF2E8B6A)
        else -> Color(0xFF4A78BD)
    }
    DualRingResolvedColors(
        outerProgress = outerProgress,
        outerTrack = outerTrack,
        innerProgress = Color(HexColor.parseArgb("#FBBF24", HexColor.COBALT_ARGB)),
        innerTrack = Color(0xFF9E7719)
    )
} else {
    val outerProgress = when {
        milestones.hasHonestBreach -> Color(0xFFBE123C)
        milestones.isGreenPrivacyShieldEarned -> Color(0xFF047857)
        else -> Color(0xFF1D4ED8)
    }
    val outerTrack = when {
        milestones.hasHonestBreach -> Color(0xFF9E4B61)
        milestones.isGreenPrivacyShieldEarned -> Color(0xFF3E7A65)
        else -> Color(0xFF5B7399)
    }
    DualRingResolvedColors(
        outerProgress = outerProgress,
        outerTrack = outerTrack,
        innerProgress = Color(0xFF92400E),
        innerTrack = Color(0xFF8F6838)
    )
}

/**
 * Resolves WCAG 1.4.11 (`>= 3.0:1`) border color and WCAG AA (`>= 4.5:1`) label color for
 * enabled and disabled `"Undo"` / secondary outlined controls (`P2`).
 */
fun resolveOnboardingUndoBorderColor(palette: SelfwarePalette, enabled: Boolean): Color =
    if (enabled) palette.accent else Color(0xFF64748B)

fun resolveOnboardingUndoLabelColor(palette: SelfwarePalette, enabled: Boolean): Color =
    if (enabled) palette.textPrimary else palette.textMuted

/**
 * Subtle non-clipping, non-clickable horizontal rail scroll affordance cue (`P4`) displayed when
 * `ScrollState.canScrollForward` is true on compact `360dp` phones.
 */
@Composable
internal fun HorizontalRailScrollCueBadge(
    backgroundColor: Color,
    testTag: String,
    modifier: Modifier = Modifier
) {
    Box(
        modifier = modifier
            .background(
                Brush.horizontalGradient(
                    colors = listOf(
                        Color.Transparent,
                        backgroundColor.copy(alpha = 0.92f),
                        backgroundColor
                    )
                )
            )
            .padding(start = 12.dp, end = 8.dp, top = 6.dp, bottom = 6.dp)
            .semantics { contentDescription = "More options available by scrolling right" }
            .testTag(testTag),
        contentAlignment = Alignment.CenterEnd
    ) {
        Text(
            text = "→",
            color = SelfwareColors.TextPrimary,
            fontSize = 12.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
            softWrap = false,
            modifier = Modifier
                .clip(CircleShape)
                .background(SelfwareColors.Panel)
                .border(1.2.dp, SelfwareColors.StatusNeutral, CircleShape)
                .padding(horizontal = 7.dp, vertical = 2.dp)
        )
    }
}

/** Alias preserving compatibility with `SovereignDualRingMeter` references. */
@Composable
fun SovereignDualRingMeter(
    milestones: SovereigntyMilestones,
    modifier: Modifier = Modifier
) {
    DualRingSovereigntyMeter(milestones = milestones, modifier = modifier)
}

/** Dual concentric ring meter rendering **Privacy Shield (`0–100`) × Builder Agency (`0–100`)**. */
@Composable
fun DualRingSovereigntyMeter(
    milestones: SovereigntyMilestones,
    modifier: Modifier = Modifier
) {
    val ringColors = resolveDualRingColors(
        milestones = milestones,
        palette = LocalSelfwarePalette.current
    )

    Row(
        modifier = modifier
            .semantics(mergeDescendants = true) {
                liveRegion = LiveRegionMode.Polite
                contentDescription = "Dual Sovereignty Meter. Privacy Shield ${milestones.privacyScore} of 100. Builder Agency ${milestones.capabilityScore} of 100."
            }
            .testTag("singularity_dual_ring_meter"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        Canvas(modifier = Modifier.size(88.dp)) {
            val minDim = min(size.width, size.height)
            val outerStroke = Stroke(width = 7.5.dp.toPx(), cap = StrokeCap.Round)
            val innerStroke = Stroke(width = 6.5.dp.toPx(), cap = StrokeCap.Round)

            fun drawRing(
                radiusRatio: Float,
                fraction: Float,
                trackColor: Color,
                progressColor: Color,
                stroke: Stroke
            ) {
                val r = minDim * radiusRatio
                val topLeft = Offset((size.width - r * 2f) * 0.5f, (size.height - r * 2f) * 0.5f)
                val arcSize = Size(r * 2f, r * 2f)
                val clamped = fraction.coerceIn(0f, 1f)
                drawArc(
                    color = trackColor,
                    startAngle = -90f,
                    sweepAngle = 360f,
                    useCenter = false,
                    topLeft = topLeft,
                    size = arcSize,
                    style = stroke
                )
                if (clamped > 0f) {
                    drawArc(
                        color = progressColor,
                        startAngle = -90f,
                        sweepAngle = 360f * clamped,
                        useCenter = false,
                        topLeft = topLeft,
                        size = arcSize,
                        style = stroke
                    )
                }
            }

            drawRing(
                radiusRatio = 0.43f,
                fraction = milestones.privacyScore / 100f,
                trackColor = ringColors.outerTrack,
                progressColor = ringColors.outerProgress,
                stroke = outerStroke
            )
            drawRing(
                radiusRatio = 0.29f,
                fraction = milestones.capabilityScore / 100f,
                trackColor = ringColors.innerTrack,
                progressColor = ringColors.innerProgress,
                stroke = innerStroke
            )
        }

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Box(modifier = Modifier.size(8.dp).clip(CircleShape).background(ringColors.outerProgress))
                Text(
                    text = ltrToken("Privacy Shield: ${milestones.privacyScore}/100"),
                    color = SelfwareColors.TextPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace
                )
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Box(modifier = Modifier.size(8.dp).clip(CircleShape).background(ringColors.innerProgress))
                Text(
                    text = ltrToken("Builder Agency: ${milestones.capabilityScore}/100"),
                    color = SelfwareColors.TextPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFamily = FontFamily.Monospace
                )
            }
            Text(
                text = ltrToken(
                    if (milestones.hasHonestBreach) "Honest Breach Cap: <=40 Privacy · <=Lv.3"
                    else "Zero Streak Decay · ${milestones.sanitizedIdleDays}d Idle Safe"
                ),
                color = if (milestones.hasHonestBreach) HonestStatusLevel.BLOCKED.textColor() else SelfwareColors.TextSecondary,
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace
            )
        }
    }
}

// MARK: - 7. Per-Quest Domain Evidence Evaluator & Honest Session State (`§4.3`, `Mobile P2 #1`)

@Immutable
data class QuestEvidenceReceipt(
    val quest: UnlockQuestKind,
    val verified: Boolean,
    val receiptId: String,
    val domainEvidenceKind: String,
    val errorDetail: String? = null,
    val receiptSummary: String? = null
)

/**
 * Domain-specific runtime evidence interface so every one of the 14 [UnlockQuestKind] variants
 * checks its own dedicated artifact/persistence/ledger receipt without any `probeDevice()` catch-all.
 */
interface OnboardingRuntimeEvidenceSource {
    val airGapHardLock: Boolean
    val ledgerMeasuredFromCore: Boolean
    fun readPrivacyLedger(): PrivacyLedger?
    fun readDeviceProbe(): DeviceProbeReport?
    fun readModelCompatibility(): ModelCompatibilityReport?
    fun readMicroApps(): List<MicroAppBundle>
    fun readPqIdentityReceipt(): JSONObject?
    fun readModelDoctorReport(): SovereignModelDoctorReport?
    fun readUserPrefs(): JSONObject?
    fun readPeripheralAudit(): JSONObject?
    fun readWorkspaces(): WorkspaceListReport?
    fun verifyWorkspacePqChain(workspaceId: String): WorkspacePqChainVerificationModel?
    fun readStewardshipBackupReceipt(): JSONObject?

    companion object {
        fun fromClient(
            client: SelfwareSubstrateClient?,
            airGapHardLock: Boolean,
            ledgerMeasuredFromCore: Boolean = false,
            modelDoctorReport: SovereignModelDoctorReport? = null,
            modelsDir: File? = client?.modelsDir,
            uidTxBytesProvider: () -> Long = SovereignModelDoctorReport.defaultUidTxBytesProvider
        ): OnboardingRuntimeEvidenceSource? {
            if (client == null) return null
            return object : OnboardingRuntimeEvidenceSource {
                private val memoLock = Any()
                private var ledgerWitnessedOnce: Boolean = false
                private var cachedLedgerSnapshot: PrivacyLedger? = null
                private var doctorProbedOnce: Boolean = false
                private var cachedDoctorSnapshot: SovereignModelDoctorReport? = null

                override val airGapHardLock: Boolean = airGapHardLock
                override val ledgerMeasuredFromCore: Boolean = ledgerMeasuredFromCore
                override fun readPrivacyLedger(): PrivacyLedger? = synchronized(memoLock) {
                    if (ledgerWitnessedOnce) {
                        return@synchronized cachedLedgerSnapshot
                    }
                    val resolved = runCatching {
                        if (uidTxBytesProvider === SovereignModelDoctorReport.defaultUidTxBytesProvider) {
                            client.recordOsTrafficStatsWitness(airGapHardLock = airGapHardLock)
                        } else {
                            val tx = runCatching { uidTxBytesProvider() }.getOrElse { err ->
                                design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                                    "OnboardingRuntimeEvidenceSource.uidTxBytesProvider",
                                    err
                                )
                                -1L
                            }
                            // U2: TX-only provider marks RX unmeasured (-1L, rxMeasured=false) rather than fabricating RX=0
                            val snap = OsSocketWitnessSnapshot.txOnly(tx)
                            client.recordOsTrafficStatsWitness(
                                airGapHardLock = airGapHardLock,
                                inspector = OsSocketTrafficStatsInspector { snap }
                            )
                        }
                    }.getOrElse { err ->
                        if (err is IllegalStateException && err.message?.startsWith("ANR guard (Y2):") == true) {
                            throw err
                        }
                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                            "OnboardingRuntimeEvidenceSource.readPrivacyLedger",
                            err
                        )
                        runCatching { client.privacyLedger() }.onFailure { fallbackErr ->
                            design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                                "OnboardingRuntimeEvidenceSource.privacyLedgerFallback",
                                fallbackErr
                            )
                        }.getOrNull()
                    }
                    cachedLedgerSnapshot = resolved
                    ledgerWitnessedOnce = true
                    resolved
                }
                override fun readDeviceProbe(): DeviceProbeReport? =
                    runCatching { client.probeDevice() }.getOrNull()
                override fun readModelCompatibility(): ModelCompatibilityReport? =
                    runCatching { client.evaluateModelCompatibility() }.getOrNull()
                override fun readMicroApps(): List<MicroAppBundle> =
                    runCatching { client.listMicroApps() }.getOrDefault(emptyList())
                override fun readPqIdentityReceipt(): JSONObject? =
                    runCatching { client.getOrCreatePqIdentity() }.getOrNull()
                override fun readModelDoctorReport(): SovereignModelDoctorReport? = synchronized(memoLock) {
                    if (doctorProbedOnce) {
                        return@synchronized cachedDoctorSnapshot
                    }
                    val resolved = modelDoctorReport ?: runCatching {
                        SovereignModelDoctorReport.probeFromLiveJniRuntime(
                            priorReport = SovereignModelDoctorReport.functionGemma270mV5_1,
                            client = client,
                            airGapHardLock = airGapHardLock,
                            modelsDir = modelsDir,
                            uidTxBytesProvider = uidTxBytesProvider
                        )
                    }.getOrNull()
                    cachedDoctorSnapshot = resolved
                    doctorProbedOnce = true
                    resolved
                }
                override fun readUserPrefs(): JSONObject? =
                    runCatching { client.userPrefsJson("{\"action\":\"get\"}") }.getOrNull()
                override fun readPeripheralAudit(): JSONObject? =
                    runCatching { client.peripheralAuditJson() }.getOrNull()
                override fun readWorkspaces(): WorkspaceListReport? =
                    runCatching { client.listWorkspaces() }.getOrNull()
                override fun verifyWorkspacePqChain(workspaceId: String): WorkspacePqChainVerificationModel? =
                    runCatching { client.verifyWorkspacePqChain(workspaceId) }.getOrNull()
                override fun readStewardshipBackupReceipt(): JSONObject? =
                    runCatching {
                        client.userPrefsJson("{\"action\":\"get\"}")?.optJSONObject("last_verified_backup_receipt")
                    }.getOrNull()
            }
        }
    }
}

object QuestEvidenceEvaluator {
    private val confirmedFourBitKv = setOf(
        KvPrecision.Q4_0,
        KvPrecision.ROTATED_Q4_0,
        KvPrecision.ROTATED_Q4K2V,
        KvPrecision.TURBOQUANT_K3V2,
        KvPrecision.ROTATED_Q2_0,
        KvPrecision.GSQ_Q4_0
    )

    fun isQuestVerified(
        kind: UnlockQuestKind,
        source: OnboardingRuntimeEvidenceSource?
    ): Boolean = evaluateQuestEvidence(kind, source).verified

    /**
     * Exhaustive per-[UnlockQuestKind] domain evidence verification (`Mobile P2 #1`).
     * NEVER uses an `else -> probeDevice().isSuccess` catch-all; every quest fails closed (`verified = false`)
     * until its own specific domain artifact/receipt has been produced.
     */
    fun evaluateQuestEvidence(
        kind: UnlockQuestKind,
        source: OnboardingRuntimeEvidenceSource?
    ): QuestEvidenceReceipt {
        if (source == null) {
            return QuestEvidenceReceipt(
                quest = kind,
                verified = false,
                receiptId = "",
                domainEvidenceKind = "missing_evidence_source",
                errorDetail = "Native runtime evidence source unavailable for ${kind.wireId}"
            )
        }
        return when (kind) {
            UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
            UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE -> {
                val ledger = source.readPrivacyLedger()
                val ok = ledger != null &&
                    source.ledgerMeasuredFromCore &&
                    ledger.securityStatus == LedgerSecurityStatus.MEASURED &&
                    !ledger.isTelemetrySchemaOrBridgeBlocked &&
                    ledger.isAuthoritativeMeasuredZeroCloud &&
                    ledger.airGapLocked &&
                    source.airGapHardLock
                if (ok) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "jni_ledger:cloud=0B:lan=${ledger!!.lanBytesSent}B",
                        domainEvidenceKind = "zero_egress_ledger_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "zero_egress_ledger_receipt",
                        errorDetail = "Measured 0 B Air-Gap PrivacyLedger receipt not active"
                    )
                }
            }

            UnlockQuestKind.SPEAK_FIRST_MICRO_APP -> {
                val firstApp = source.readMicroApps().firstOrNull { it.appId.isNotBlank() && it.version >= 1 }
                if (firstApp != null) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "micro_app:${firstApp.appId}:v${firstApp.version}",
                        domainEvidenceKind = "micro_app_persistence_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "micro_app_persistence_receipt",
                        errorDetail = "No synthesized micro-app artifact persisted in vault"
                    )
                }
            }

            UnlockQuestKind.STAMP_PQ_FOX_SEAL -> {
                val pq = source.readPqIdentityReceipt()
                val ok = pq?.optBoolean("ok", false) == true
                val fp = pq?.optString(
                    "fingerprint_sha256",
                    pq.optString("fingerprintSha256", pq.optString("dsa_public_key_hex", ""))
                )?.trim().orEmpty()
                if (ok && fp.length >= 16) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "swpoh1_mldsa65:${fp.take(16)}",
                        domainEvidenceKind = "pq_identity_persistence_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "pq_identity_persistence_receipt",
                        errorDetail = "No verified swpoh1 ML-DSA-65 identity receipt persisted"
                    )
                }
            }

            UnlockQuestKind.CONTAIN_QUARANTINED_MODEL -> {
                val report = source.readModelDoctorReport()
                val prefs = source.readUserPrefs()
                val containedViaDoctor = report != null &&
                    !report.derivedBadge.isExecutionBlocked &&
                    report.isWardenSandboxForced
                val containedViaPrefs = prefs?.optBoolean("ok", false) == true &&
                    (prefs.optBoolean("warden_sandbox_locked", false) ||
                        prefs.optBoolean("quarantined_model_contained", false))
                if (containedViaDoctor || containedViaPrefs) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = if (containedViaDoctor) {
                            "warden_sandbox:${report?.profileId}"
                        } else {
                            "warden_sandbox:prefs_locked"
                        },
                        domainEvidenceKind = "warden_containment_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "warden_containment_receipt",
                        errorDetail = "Warden Sandbox containment receipt not recorded"
                    )
                }
            }

            UnlockQuestKind.VERIFY_TEN_AXIS_DOCTOR -> {
                val report = source.readModelDoctorReport()
                val summary = FirstBreathEvidenceEvaluator.modelDoctorVerificationReceiptSummary(report)
                val totalAxes = ModelDoctorAxis.entries.size
                val uncheckedAxes = report?.normalizedAxes
                    ?.filter { it.status == ModelDoctorAxisStatus.UNCHECKED }
                    ?.map { it.axis }
                    .orEmpty()
                val allowedUncheckedExactA4A5 = uncheckedAxes.isEmpty() || (
                    report?.checkedAxisCount == 8 &&
                        report.passedAxisCount == 8 &&
                        uncheckedAxes.toSet() == setOf(
                            ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE,
                            ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE
                        )
                    )
                val ok = report != null &&
                    summary != null &&
                    report.hasLiveProbeReceipt &&
                    report.doctorRunCount > 0 &&
                    !report.hasQuarantineRisk &&
                    report.failedAxisCount == 0 &&
                    report.passedAxisCount == report.checkedAxisCount &&
                    (report.checkedAxisCount == totalAxes || (report.checkedAxisCount == 8 && allowedUncheckedExactA4A5))
                if (ok) {
                    val uncheckedCodes = uncheckedAxes.map { it.axisNumberCode }
                    val axisReceiptSuffix = if (uncheckedCodes.isEmpty() && report.passedAxisCount == totalAxes) {
                        "passed=${totalAxes}_of_$totalAxes"
                    } else {
                        "passed=${report.passedAxisCount}_of_${totalAxes}_unchecked=${uncheckedCodes.joinToString("_")}"
                    }
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "doctor_10_axis:${report.profileId}:run#${report.doctorRunCount}:$axisReceiptSuffix",
                        domainEvidenceKind = "ten_axis_model_doctor_receipt",
                        receiptSummary = summary
                    )
                } else {
                    val detail = when {
                        report == null || !report.hasLiveProbeReceipt || report.doctorRunCount <= 0 ->
                            "Live Model Doctor probe receipt not recorded"
                        report.failedAxisCount > 0 || report.hasQuarantineRisk ->
                            "Model Doctor recorded ${report.failedAxisCount} failed axis/quarantine blocker(s)"
                        report.checkedAxisCount < 8 ->
                            "Requires >= 8/10 verified Model Doctor axes (found ${report.checkedAxisCount}/10 checked)"
                        report.passedAxisCount != report.checkedAxisCount ->
                            "Requires every checked Model Doctor axis to pass (${report.passedAxisCount}/${report.checkedAxisCount} passed)"
                        report.checkedAxisCount == 9 && uncheckedAxes.all {
                            it == ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE ||
                                it == ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE
                        } ->
                            "Incomplete 9/10 Model Doctor run: behavioral A4 and sleeper A5 probes must both pass together for 10/10 (or both remain unchecked prior to GGUF load for 8/10; found unchecked=${uncheckedAxes.joinToString("/") { it.axisNumberCode }})"
                        else ->
                            "Model Doctor requires exact 10/10 passing axes or pre-model 8/10 with only exact A4/A5 unchecked (found ${report.checkedAxisCount}/10 checked, unchecked=${uncheckedAxes.joinToString("/") { it.axisNumberCode }})"
                    }
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "ten_axis_model_doctor_receipt",
                        errorDetail = detail
                    )
                }
            }

            UnlockQuestKind.SCULPT_LIVE_INTERFACE -> {
                val apps = source.readMicroApps()
                val persistedRevisions = apps.sumOf { app ->
                    max(0, app.version - 1).coerceAtLeast(app.previousVersions.size)
                }
                val prefs = source.readUserPrefs()
                val sculptReceipts = if (prefs?.optBoolean("ok", false) == true) {
                    prefs.optInt("live_ui_sculpt_receipts_count", 0)
                } else {
                    0
                }
                val totalSculpts = max(persistedRevisions, sculptReceipts)
                if (totalSculpts >= 2) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "live_ui_sculpt:revisions=$totalSculpts",
                        domainEvidenceKind = "ui_sculpt_persistence_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "ui_sculpt_persistence_receipt",
                        errorDetail = "Requires >= 2 persisted UI sculpt revisions (found $totalSculpts)"
                    )
                }
            }

            UnlockQuestKind.BIND_ENCLAVE_PASSKEY -> {
                val prefs = source.readUserPrefs()
                val ok = prefs?.optBoolean("ok", false) == true &&
                    prefs.optBoolean("swpass_v1_bound", false) &&
                    prefs.optString("swpass_v1_key_alias", "").trim().isNotEmpty()
                if (ok && prefs != null) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "swpass_v1:${prefs.optString("swpass_v1_key_alias").trim()}",
                        domainEvidenceKind = "enclave_passkey_binding_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "enclave_passkey_binding_receipt",
                        errorDetail = "No hardware enclave swpass-v1 passkey binding receipt found"
                    )
                }
            }

            UnlockQuestKind.ACTIVATE_BURNABLE_PERSONA -> {
                val prefs = source.readUserPrefs()
                val tier = prefs?.optString("active_persona_tier", "")?.trim().orEmpty()
                val personaId = prefs?.optString("active_persona_id", "")?.trim().orEmpty()
                val ok = prefs?.optBoolean("ok", false) == true &&
                    (prefs.optBoolean("l3_burnable_persona_active", false) ||
                        tier.equals("L3_BURNABLE", ignoreCase = true))
                if (ok) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "l3_burnable:${personaId.ifEmpty { "ephemeral" }}",
                        domainEvidenceKind = "burnable_persona_isolation_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "burnable_persona_isolation_receipt",
                        errorDetail = "No active L3_BURNABLE compartmentalized persona receipt found"
                    )
                }
            }

            UnlockQuestKind.UNLOCK_FULL_SILICON_RUNTIME -> {
                val probe = source.readDeviceProbe()
                val ledger = source.readPrivacyLedger()
                val loadedVerifiedModel = ledger?.activeModels?.firstOrNull { it.sha256Verified && it.loaded }
                val kvFourBit = ledger != null && !ledger.isTelemetrySchemaOrBridgeBlocked && ledger.kvPrecision in confirmedFourBitKv
                if (probe?.ok == true && loadedVerifiedModel != null && kvFourBit) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "full_silicon:${loadedVerifiedModel.id}:kv=${ledger?.kvPrecision?.name}",
                        domainEvidenceKind = "full_silicon_loaded_model_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "full_silicon_loaded_model_receipt",
                        errorDetail = "Requires loaded SHA-256-verified GGUF model with confirmed <=4-bit DH2 KV cache"
                    )
                }
            }

            UnlockQuestKind.LINK_HARDWARE_PERIPHERAL -> {
                val audit = source.readPeripheralAudit()
                val grantsLen = audit?.optJSONArray("grants")?.length() ?: 0
                val grantCount = max(grantsLen, audit?.optInt("authorized_grants_count", 0) ?: 0)
                val lanNodes = audit?.optInt("paired_lan_nodes_count", 0) ?: 0
                val ok = audit?.optBoolean("ok", false) == true && (grantCount >= 1 || lanNodes >= 1)
                if (ok) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "peripheral_audit:grants=$grantCount:lan=$lanNodes",
                        domainEvidenceKind = "peripheral_or_lan_link_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "peripheral_or_lan_link_receipt",
                        errorDetail = "No authorized hardware peripheral grant or attested paired LAN node found"
                    )
                }
            }

            UnlockQuestKind.ENCRYPT_HUNDRED_LORA_VAULT -> {
                val ledger = source.readPrivacyLedger()
                val prefs = source.readUserPrefs()
                val adapterCount = prefs?.optInt("verified_lora_adapters_count", 0) ?: 0
                val ok = ledger?.vaultEncrypted == true &&
                    !ledger.isTelemetrySchemaOrBridgeBlocked &&
                    prefs?.optBoolean("ok", false) == true &&
                    prefs.optBoolean("lora_vault_encrypted", false) &&
                    adapterCount >= 2
                if (ok) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "lora_100_vault:adapters=$adapterCount",
                        domainEvidenceKind = "encrypted_lora_vault_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "encrypted_lora_vault_receipt",
                        errorDetail = "Encrypted 100-LoRA vault receipt (>=2 verified orthogonal adapters) not found"
                    )
                }
            }

            UnlockQuestKind.RUN_SELF_EVOLUTION_GATE -> {
                val wsReport = source.readWorkspaces()
                val prefs = source.readUserPrefs()
                val testsPassed = prefs?.optBoolean("ok", false) == true &&
                    prefs.optBoolean("self_evolution_tests_passed", false)
                val targetWsId = wsReport?.takeIf { it.ok }?.let { report ->
                    report.activeWorkspaceId?.takeIf { it.isNotBlank() }
                        ?: report.workspaces.firstOrNull()?.workspaceId
                }
                val chain = targetWsId?.let { source.verifyWorkspacePqChain(it) }
                val chainVerified = chain != null &&
                    chain.valid &&
                    chain.pqSignedCommits >= 1 &&
                    chain.commitsChecked >= 1 &&
                    chain.error.isNullOrBlank()
                if (testsPassed && chainVerified && chain != null) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "self_evolve:${chain.workspaceId}:pq_commits=${chain.pqSignedCommits}",
                        domainEvidenceKind = "self_evolution_pq_commit_and_test_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "self_evolution_pq_commit_and_test_receipt",
                        errorDetail = "Requires >=1 ML-DSA-65 signed workspace commit AND passing test-gate receipt"
                    )
                }
            }

            UnlockQuestKind.STEWARDSHIP_SNAPSHOT -> {
                val snap = source.readStewardshipBackupReceipt()
                val sha = snap?.optString("snapshot_sha256", snap.optString("backup_sha256", ""))?.trim().orEmpty()
                val ok = snap?.optBoolean("ok", false) == true &&
                    snap.optBoolean("signature_verified", false) &&
                    sha.length >= 16
                if (ok) {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = true,
                        receiptId = "swbk1_snapshot:${sha.take(16)}",
                        domainEvidenceKind = "signed_backup_snapshot_receipt"
                    )
                } else {
                    QuestEvidenceReceipt(
                        quest = kind,
                        verified = false,
                        receiptId = "",
                        domainEvidenceKind = "signed_backup_snapshot_receipt",
                        errorDetail = "No verified signed offline swbk1/swpoh1 backup snapshot receipt exported"
                    )
                }
            }
        }
    }
}

/**
 * Pure session state reducer for [SovereignSingularityJourneySheet] enforcing `§4.3` & `Mobile P2 #1`:
 * preset selection previews target rank/telemetry labels (`"UNMEASURED · NOT PROBED"`) WITHOUT installing
 * completed First-Breath onboarding steps, completed quests, or verified cryptographic proofs.
 */
@Immutable
data class SingularityJourneySessionState(
    val activePresetId: String,
    val verifiedBaseMilestones: SovereigntyMilestones,
    val onboardingState: FirstBreathOnboardingState,
    val activeMilestones: SovereigntyMilestones,
    val computeTelemetry: ComputeVelocityTelemetry,
    val latentTelemetry: LatentMechanisticTelemetry,
    val presetPreviewNotice: String? = null
) {
    fun selectingPreset(preset: SovereignJourneyPreset): SingularityJourneySessionState {
        val hasVerifiedBacking = preset.milestones.hasVerifiedZeroEgressReceipt ||
            preset.milestones.verifiedQuestReceipts.isNotEmpty()
        val nextBase = if (hasVerifiedBacking) {
            preset.milestones
        } else {
            verifiedBaseMilestones.copy(
                unconsentedEgressBytes = preset.milestones.sanitizedEgressBytes,
                unboxedQuarantinedModel = preset.milestones.unboxedQuarantinedModel
            )
        }
        val nextOnboarding = if (preset.onboardingState.completedCount > 0) {
            preset.onboardingState
        } else {
            onboardingState
        }
        val previewNotice = if (preset.presetId == SovereignJourneyPreset.freshAwakenedGuest.presetId || hasVerifiedBacking) {
            null
        } else {
            "UNMEASURED · NOT PROBED — Preset '${preset.label}' previews target telemetry only; complete steps with live receipts to earn unlocks."
        }
        return copy(
            activePresetId = preset.presetId,
            verifiedBaseMilestones = nextBase,
            onboardingState = nextOnboarding,
            activeMilestones = nextOnboarding.applyingTo(nextBase),
            computeTelemetry = preset.computeTelemetry,
            latentTelemetry = preset.latentTelemetry,
            presetPreviewNotice = previewNotice
        )
    }

    companion object {
        fun fromInitialPreset(initialPreset: SovereignJourneyPreset): SingularityJourneySessionState {
            val hasVerifiedBacking = initialPreset.milestones.hasVerifiedZeroEgressReceipt ||
                initialPreset.milestones.verifiedQuestReceipts.isNotEmpty()
            val cleanBase = if (hasVerifiedBacking) {
                initialPreset.milestones
            } else {
                SovereigntyMilestones(
                    unconsentedEgressBytes = initialPreset.milestones.sanitizedEgressBytes,
                    unboxedQuarantinedModel = initialPreset.milestones.unboxedQuarantinedModel,
                    idleDaysSinceLastSession = initialPreset.milestones.sanitizedIdleDays
                )
            }
            val cleanOnboarding = if (initialPreset.onboardingState.completedCount > 0) {
                initialPreset.onboardingState
            } else {
                FirstBreathOnboardingState.initial
            }
            val notice = if (initialPreset.presetId == SovereignJourneyPreset.freshAwakenedGuest.presetId || hasVerifiedBacking) {
                null
            } else {
                "UNMEASURED · NOT PROBED — Preset '${initialPreset.label}' previews target telemetry only; complete steps with live receipts to earn unlocks."
            }
            return SingularityJourneySessionState(
                activePresetId = initialPreset.presetId,
                verifiedBaseMilestones = cleanBase,
                onboardingState = cleanOnboarding,
                activeMilestones = cleanOnboarding.applyingTo(cleanBase),
                computeTelemetry = initialPreset.computeTelemetry,
                latentTelemetry = initialPreset.latentTelemetry,
                presetPreviewNotice = notice
            )
        }
    }
}

// MARK: - 8. Native Jetpack Compose Sheet (`SovereignSingularityJourneySheet`, 1:1 iOS Parity)

@Composable
fun SovereignSingularityJourneySheet(
    initialPreset: SovereignJourneyPreset = SovereignJourneyPreset.freshAwakenedGuest,
    availablePresets: List<SovereignJourneyPreset> = SovereignJourneyPreset.builtInPresets,
    client: SelfwareSubstrateClient? = null,
    airGapHardLock: Boolean,
    ledgerMeasuredFromCore: Boolean = false,
    evidenceVerifier: ((FirstBreathOnboardingStep) -> FirstBreathStepEvidenceReceipt?)? = null,
    questEvidenceVerifier: ((UnlockQuestKind) -> Boolean)? = null,
    questReceiptEvaluator: ((UnlockQuestKind) -> QuestEvidenceReceipt)? = null,
    reduceMotion: Boolean = false,
    onMilestonesChanged: ((SovereigntyMilestones) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val presets = remember(availablePresets) {
        availablePresets.ifEmpty { SovereignJourneyPreset.builtInPresets }
    }
    val haptic = LocalHapticFeedback.current
    val coroutineScope = rememberCoroutineScope()

    var session by remember(initialPreset) {
        mutableStateOf(SingularityJourneySessionState.fromInitialPreset(initialPreset))
    }
    var selectedProofDomain by remember { mutableStateOf(SovereignCryptoProofDomain.ZERO_BYTE_LEDGER) }
    var lastQuestGateNotice by remember(initialPreset) { mutableStateOf<String?>(null) }
    var isQuestCheckInFlight by remember(initialPreset) { mutableStateOf(false) }

    suspend fun resolveStepReceiptAsync(step: FirstBreathOnboardingStep): FirstBreathStepEvidenceReceipt? =
        withContext(Dispatchers.IO) {
            if (evidenceVerifier != null) {
                evidenceVerifier.invoke(step)
            } else {
                FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                    step = step,
                    client = client,
                    airGapHardLock = airGapHardLock,
                    ledgerMeasuredFromCore = ledgerMeasuredFromCore
                )
            }
        }

    // V3: Single-pass quest evaluation per tap so `readPrivacyLedger` -> `recordOsTrafficStatsWitness`
    // (and live Model Doctor probing) runs at most ONCE per quest-apply tap.
    suspend fun resolveQuestReceiptAsync(kind: UnlockQuestKind): Pair<QuestEvidenceReceipt?, Boolean> =
        withContext(Dispatchers.IO) {
            if (questReceiptEvaluator != null) {
                val receipt = questReceiptEvaluator.invoke(kind)
                return@withContext receipt to receipt.verified
            }
            if (questEvidenceVerifier != null) {
                return@withContext null to questEvidenceVerifier.invoke(kind)
            }
            if (evidenceVerifier != null) {
                when (kind) {
                    UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                    UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE ->
                        return@withContext null to (
                            evidenceVerifier.invoke(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE)
                                ?.isValidFor(FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE) == true
                            )
                    UnlockQuestKind.SPEAK_FIRST_MICRO_APP ->
                        return@withContext null to (
                            evidenceVerifier.invoke(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP)
                                ?.isValidFor(FirstBreathOnboardingStep.SPEAK_YOUR_FIRST_APP) == true
                            )
                    UnlockQuestKind.STAMP_PQ_FOX_SEAL ->
                        return@withContext null to (
                            evidenceVerifier.invoke(FirstBreathOnboardingStep.STAMP_YOUR_FOX_WAX_SEAL)
                                ?.isValidFor(FirstBreathOnboardingStep.STAMP_YOUR_FOX_WAX_SEAL) == true
                            )
                    else -> Unit
                }
            }
            val runtimeSource = OnboardingRuntimeEvidenceSource.fromClient(
                client = client,
                airGapHardLock = airGapHardLock,
                ledgerMeasuredFromCore = ledgerMeasuredFromCore
            )
            val receipt = QuestEvidenceEvaluator.evaluateQuestEvidence(kind, runtimeSource)
            receipt to receipt.verified
        }

    val activeMilestones = session.activeMilestones
    val onboardingState = session.onboardingState
    val computeTelemetry = session.computeTelemetry
    val latentTelemetry = session.latentTelemetry
    val rank = activeMilestones.derivedRank

    val presetScrollState = rememberScrollState()

    Surface(
        color = SelfwareColors.Canvas,
        contentColor = SelfwareColors.TextPrimary,
        modifier = modifier.fillMaxSize()
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .testTag("singularity_journey_sheet")
        ) {
            // Header bar
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.Panel)
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Self-Singularity & Privacy Journey",
                        color = SelfwareColors.TextPrimary,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken("${rank.displayName} · Privacy ${activeMilestones.privacyScore}/100 · Agency ${activeMilestones.capabilityScore}/100"),
                        color = SelfwareColors.TextSecondary,
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                HonestStatusBadge(
                    label = when {
                        activeMilestones.hasHonestBreach -> "BREACH CAP <=LV.3"
                        activeMilestones.isGreenPrivacyShieldEarned -> "100% SHIELD"
                        else -> "LV.${rank.level}"
                    },
                    level = when {
                        activeMilestones.hasHonestBreach -> HonestStatusLevel.BLOCKED
                        activeMilestones.isGreenPrivacyShieldEarned -> HonestStatusLevel.VERIFIED
                        else -> HonestStatusLevel.INFO
                    }
                )
                if (onClose != null) {
                    val doneInk = accessibleAccentInk(
                        accent = SelfwareColors.Accent,
                        background = SelfwareColors.Panel,
                        isDark = SelfwareColors.IsDark
                    )
                    TextButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("singularity_journey_close_button")
                    ) {
                        Text(text = "Done", fontWeight = FontWeight.SemiBold, color = doneInk)
                    }
                }
            }

            HorizontalDivider(color = SelfwareColors.Hairline)

            // Preset selector strip with P4 horizontal scroll affordance cue
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt)
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(presetScrollState)
                        .padding(
                            start = 16.dp,
                            end = if (presetScrollState.canScrollForward) 44.dp else 16.dp,
                            top = 8.dp,
                            bottom = 8.dp
                        ),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    presets.forEach { preset ->
                        val selected = preset.presetId == session.activePresetId
                        FilterChip(
                            selected = selected,
                            onClick = {
                                session = session.selectingPreset(preset)
                                lastQuestGateNotice = session.presetPreviewNotice
                            },
                            label = {
                                Text(
                                    text = preset.label,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            },
                            colors = FilterChipDefaults.filterChipColors(
                                containerColor = SelfwareColors.Panel,
                                labelColor = SelfwareColors.TextPrimary,
                                selectedContainerColor = SelfwareColors.Accent,
                                selectedLabelColor = contrastContentColor(SelfwareColors.Accent)
                            ),
                            modifier = Modifier
                                .heightIn(min = 48.dp)
                                .testTag("singularity_preset_${preset.presetId}")
                        )
                    }
                }
                if (presetScrollState.canScrollForward) {
                    HorizontalRailScrollCueBadge(
                        backgroundColor = SelfwareColors.PanelAlt,
                        testTag = "singularity_preset_scroll_cue",
                        modifier = Modifier.align(Alignment.CenterEnd)
                    )
                }
            }

            HorizontalDivider(color = SelfwareColors.Hairline)

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
                horizontalAlignment = Alignment.CenterHorizontally
            ) {
                Column(
                    modifier = Modifier
                        .widthIn(max = 720.dp)
                        .fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(16.dp)
                ) {
                    CeremonialRankHeroCard(
                        milestones = activeMilestones,
                        rank = rank,
                        reduceMotion = reduceMotion,
                        onStamp = {
                            if (isQuestCheckInFlight) return@CeremonialRankHeroCard
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            isQuestCheckInFlight = true
                            coroutineScope.launch {
                                try {
                                    val (_, verified) = resolveQuestReceiptAsync(UnlockQuestKind.STAMP_PQ_FOX_SEAL)
                                    if (verified) {
                                        lastQuestGateNotice = null
                                        val nextBase = session.activeMilestones.applyingQuest(
                                            UnlockQuestKind.STAMP_PQ_FOX_SEAL,
                                            receiptVerified = true
                                        )
                                        val nextActive = session.onboardingState.applyingTo(nextBase)
                                        session = session.copy(
                                            verifiedBaseMilestones = nextBase,
                                            activeMilestones = nextActive
                                        )
                                        onMilestonesChanged?.invoke(nextActive)
                                    } else {
                                        lastQuestGateNotice =
                                            "UNVERIFIED · Real swpoh1 ML-DSA-65 persistence receipt required before sealing Fox Wax Seal."
                                    }
                                } finally {
                                    isQuestCheckInFlight = false
                                }
                            }
                        }
                    )
                    FirstBreathOnboardingCard(
                        onboardingState = onboardingState,
                        onCompleteStep = {
                            if (isQuestCheckInFlight) return@FirstBreathOnboardingCard
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            val targetStep = onboardingState.activeStep
                            isQuestCheckInFlight = true
                            coroutineScope.launch {
                                try {
                                    val receipt = resolveStepReceiptAsync(targetStep)
                                    val nextOnboarding = session.onboardingState.completingCurrentStep(receipt)
                                    val nextActive = nextOnboarding.applyingTo(session.verifiedBaseMilestones)
                                    session = session.copy(
                                        onboardingState = nextOnboarding,
                                        activeMilestones = nextActive
                                    )
                                    onMilestonesChanged?.invoke(nextActive)
                                } finally {
                                    isQuestCheckInFlight = false
                                }
                            }
                        },
                        onSkipStep = {
                            val nextOnboarding = onboardingState.skippingCurrentStep()
                            val nextActive = nextOnboarding.applyingTo(session.verifiedBaseMilestones)
                            session = session.copy(
                                onboardingState = nextOnboarding,
                                activeMilestones = nextActive
                            )
                            onMilestonesChanged?.invoke(nextActive)
                        },
                        onUndo = {
                            val nextOnboarding = onboardingState.undoingLastAction()
                            val nextActive = nextOnboarding.applyingTo(session.verifiedBaseMilestones)
                            session = session.copy(
                                onboardingState = nextOnboarding,
                                activeMilestones = nextActive
                            )
                            onMilestonesChanged?.invoke(nextActive)
                        }
                    )
                    DefiningSelfSingularityThreePillarDeck(
                        milestones = activeMilestones,
                        rank = rank,
                        computeTelemetry = computeTelemetry,
                        latentTelemetry = latentTelemetry
                    )
                    CryptoProofPillsCard(
                        milestones = activeMilestones,
                        selectedDomain = selectedProofDomain,
                        onSelectDomain = { selectedProofDomain = it }
                    )
                    val activeGateNotice = lastQuestGateNotice ?: session.presetPreviewNotice
                    if (activeGateNotice != null) {
                        Text(
                            text = ltrToken(activeGateNotice),
                            color = HonestStatusLevel.PARTIAL.textColor(),
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.testTag("singularity_quest_evidence_gate_notice")
                        )
                    }
                    NextBestUnlockQuestsSection(
                        milestones = activeMilestones,
                        onApplyQuest = { kind ->
                            if (isQuestCheckInFlight) return@NextBestUnlockQuestsSection
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            isQuestCheckInFlight = true
                            coroutineScope.launch {
                                try {
                                    val (runtimeReceipt, verified) = resolveQuestReceiptAsync(kind)
                                    if (verified) {
                                        lastQuestGateNotice = runtimeReceipt?.receiptSummary
                                        val nextBase = session.activeMilestones.applyingQuest(
                                            kind,
                                            receiptVerified = true
                                        )
                                        val nextActive = session.onboardingState.applyingTo(nextBase)
                                        session = session.copy(
                                            verifiedBaseMilestones = nextBase,
                                            activeMilestones = nextActive
                                        )
                                        onMilestonesChanged?.invoke(nextActive)
                                    } else {
                                        lastQuestGateNotice =
                                            runtimeReceipt?.errorDetail?.let { "UNVERIFIED · $it." }
                                                ?: "UNVERIFIED · Missing non-error domain receipt for ${kind.name}."
                                    }
                                } finally {
                                    isQuestCheckInFlight = false
                                }
                            }
                        }
                    )
                }
            }
        }
    }
}

@Composable
private fun CeremonialRankHeroCard(
    milestones: SovereigntyMilestones,
    rank: SingularityRank,
    reduceMotion: Boolean,
    onStamp: () -> Unit
) {
    val breached = milestones.hasHonestBreach
    val bg = if (breached) Color(HexColor.parseArgb(SovereigntyMilestones.BREACH_SURFACE_HEX, HexColor.COBALT_ARGB)) else rank.surfaceColor
    val ink = if (breached) Color(HexColor.parseArgb(SovereigntyMilestones.BREACH_INK_HEX, HexColor.COBALT_ARGB)) else rank.inkColor
    val muted = if (breached) Color(HexColor.parseArgb(SovereigntyMilestones.BREACH_MUTED_HEX, HexColor.COBALT_ARGB)) else rank.mutedColor
    val accent = if (breached) Color(HexColor.parseArgb(SovereigntyMilestones.BREACH_ACCENT_HEX, HexColor.COBALT_ARGB)) else rank.accentColor
    val shape = RoundedCornerShape(18.dp)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(bg)
            .border(1.4.dp, accent.copy(alpha = 0.48f), shape)
            .padding(16.dp)
            .testTag("singularity_rank_hero_${rank.wireId}"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            FoxWaxSealView(milestones = milestones, size = 60.dp, reduceMotion = reduceMotion, onStamp = onStamp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = rank.displayName,
                    color = ink,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = if (breached) "Privacy Shield capped <= 40 & Rank <= Lv.3 until egress/sandbox recovery." else rank.ceremonialMotto,
                    color = muted,
                    fontSize = 12.sp,
                    lineHeight = 16.sp
                )
            }
        }
        DualRingSovereigntyMeter(
            milestones = milestones,
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(14.dp))
                .background(SelfwareColors.Panel.copy(alpha = 0.92f))
                .padding(12.dp)
        )
    }
}

@Composable
private fun FirstBreathOnboardingCard(
    onboardingState: FirstBreathOnboardingState,
    onCompleteStep: () -> Unit,
    onSkipStep: () -> Unit,
    onUndo: () -> Unit
) {
    val step = onboardingState.activeStep
    val shape = RoundedCornerShape(16.dp)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(SelfwareColors.Panel)
            .border(1.dp, SelfwareColors.Hairline, shape)
            .padding(14.dp)
            .testTag("singularity_first_breath_card"),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "First-Breath 60s Calm Setup",
                color = SelfwareColors.TextPrimary,
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.semantics { heading() }
            )
            HonestStatusBadge(
                label = when {
                    onboardingState.isFlowFinished -> "${onboardingState.completedCount}/3 DONE"
                    onboardingState.lastEvidenceRejection != null -> "UNVERIFIED · RECEIPT REQUIRED"
                    else -> step.proofBadgeLabel
                },
                level = when {
                    onboardingState.completedCount == 3 -> HonestStatusLevel.VERIFIED
                    onboardingState.lastEvidenceRejection != null -> HonestStatusLevel.PARTIAL
                    else -> HonestStatusLevel.INFO
                }
            )
        }

        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FirstBreathOnboardingStep.entries.forEach { item ->
                val outcome = onboardingState.outcomeFor(item)
                val fill = when {
                    outcome == FirstBreathStepOutcome.COMPLETED -> SelfwareColors.StatusVerified
                    outcome == FirstBreathStepOutcome.SKIPPED -> SelfwareColors.StatusPartial.copy(alpha = 0.45f)
                    item == step && !onboardingState.isFlowFinished -> SelfwareColors.Accent
                    else -> SelfwareColors.Hairline
                }
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(6.dp)
                        .clip(RoundedCornerShape(4.dp))
                        .background(fill)
                )
            }
        }

        if (onboardingState.isFlowFinished) {
            Text(
                text = "Calm setup complete (${onboardingState.completedCount} sealed, ${onboardingState.skippedCount} skipped). You can undo any step in one tap.",
                color = SelfwareColors.TextSecondary,
                fontSize = 12.sp
            )
        } else {
            Text(text = step.title, color = SelfwareColors.TextPrimary, fontSize = 14.sp, fontWeight = FontWeight.Bold)
            Text(text = ltrToken(step.calmSubtitle), color = SelfwareColors.TextSecondary, fontSize = 12.sp, lineHeight = 16.sp)
        }

        if (onboardingState.lastEvidenceRejection != null) {
            Text(
                text = ltrToken(onboardingState.lastEvidenceRejection),
                color = HonestStatusLevel.PARTIAL.textColor(),
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.testTag("singularity_onboarding_evidence_gate_notice")
            )
        }

        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (!onboardingState.isFlowFinished) {
                Button(
                    onClick = onCompleteStep,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.StatusVerified,
                        contentColor = contrastContentColor(SelfwareColors.StatusVerified)
                    ),
                    shape = RoundedCornerShape(10.dp),
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp)
                        .testTag("singularity_onboarding_complete_btn")
                ) {
                    Text(text = step.primaryActionLabel, fontSize = 12.sp, fontWeight = FontWeight.Bold)
                }
                OutlinedButton(
                    onClick = onSkipStep,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.2.dp, SelfwareColors.StatusNeutral),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = SelfwareColors.PanelAlt,
                        contentColor = SelfwareColors.TextPrimary
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .testTag("singularity_onboarding_skip_btn")
                ) {
                    Text(text = "Skip", fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = SelfwareColors.TextPrimary)
                }
            }
            val palette = LocalSelfwarePalette.current
            val undoBorderColor = resolveOnboardingUndoBorderColor(palette, onboardingState.canUndo)
            val undoLabelColor = resolveOnboardingUndoLabelColor(palette, onboardingState.canUndo)
            OutlinedButton(
                onClick = onUndo,
                enabled = onboardingState.canUndo,
                shape = RoundedCornerShape(10.dp),
                border = BorderStroke(1.2.dp, undoBorderColor),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = SelfwareColors.PanelAlt,
                    contentColor = undoLabelColor,
                    disabledContainerColor = SelfwareColors.PanelAlt,
                    disabledContentColor = undoLabelColor
                ),
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .testTag("singularity_onboarding_undo_btn")
            ) {
                Text(text = "Undo", fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = undoLabelColor)
            }
        }
    }
}

@Composable
private fun DefiningSelfSingularityThreePillarDeck(
    milestones: SovereigntyMilestones,
    rank: SingularityRank,
    computeTelemetry: ComputeVelocityTelemetry,
    latentTelemetry: LatentMechanisticTelemetry
) {
    val achieved = AchievedCapabilityUnlock.verifiedUnlocks(milestones)
    val crownVerified = rank == SingularityRank.DEFINING_SELF_SINGULARITY &&
        milestones.isGreenPrivacyShieldEarned &&
        !milestones.hasHonestBreach &&
        computeTelemetry.isFourPlaneAmplified &&
        latentTelemetry.isLatentConverged &&
        latentTelemetry.isOrthogonalSubspaceVerified
    val shape = RoundedCornerShape(16.dp)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(SelfwareColors.Panel)
            .border(1.dp, SelfwareColors.Hairline, shape)
            .padding(14.dp)
            .testTag("singularity_mechanistic_compute_card"),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "Defining Self-Singularity · 3-Pillar Compute",
                color = SelfwareColors.TextPrimary,
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.semantics { heading() }
            )
            HonestStatusBadge(
                label = if (crownVerified) "LV.7 VERIFIED" else "${achieved.size}/8 UNLOCKS",
                level = when {
                    milestones.hasHonestBreach -> HonestStatusLevel.BLOCKED
                    crownVerified -> HonestStatusLevel.VERIFIED
                    else -> HonestStatusLevel.INFO
                }
            )
        }

        val unlockSummary = if (achieved.isEmpty()) "Ready to unlock" else achieved.joinToString(" · ") { it.shortLabel }
        PillarRowCard(
            tagId = "singularity_pillar_capability_unlocks",
            title = "1. Verified Achieved Capability Unlocks",
            metricLine = "${achieved.size}/${AchievedCapabilityUnlock.entries.size} Verified · $unlockSummary"
        )
        PillarRowCard(
            tagId = "singularity_pillar_compute_speed",
            title = "2. Compute & Speed of Compute (4-Plane Silicon)",
            metricLine = "${computeTelemetry.velocitySummary} · [${computeTelemetry.normalizedPlanes.joinToString(" + ") { it.shortCode }}]"
        )
        PillarRowCard(
            tagId = "singularity_pillar_latent_mechanistic",
            title = "3. Multidimensional Latent-Space Mechanistic Compute",
            metricLine = "${latentTelemetry.mechanisticSummary} · ${latentTelemetry.latentRankSummary}"
        )
    }
}

@Composable
private fun PillarRowCard(tagId: String, title: String, metricLine: String) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(SelfwareColors.PanelAlt)
            .padding(10.dp)
            .semantics(mergeDescendants = true) { contentDescription = "$title. $metricLine" }
            .testTag(tagId),
        verticalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        Text(text = title, color = SelfwareColors.TextPrimary, fontSize = 12.sp, fontWeight = FontWeight.Bold)
        Text(
            text = ltrToken(metricLine),
            color = SelfwareColors.TextSecondary,
            fontSize = 11.sp,
            fontFamily = FontFamily.Monospace,
            lineHeight = 15.sp
        )
    }
}

@Composable
private fun CryptoProofPillsCard(
    milestones: SovereigntyMilestones,
    selectedDomain: SovereignCryptoProofDomain,
    onSelectDomain: (SovereignCryptoProofDomain) -> Unit
) {
    val receipt = CryptoProofReceipt.evaluate(selectedDomain, milestones)
    val shape = RoundedCornerShape(16.dp)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(SelfwareColors.Panel)
            .border(1.dp, SelfwareColors.Hairline, shape)
            .padding(14.dp)
            .testTag("singularity_crypto_proofs_card"),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Text(
            text = "Tap-to-Verify Cryptographic Proofs",
            color = SelfwareColors.TextPrimary,
            fontSize = 14.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.semantics { heading() }
        )

        val proofScrollState = rememberScrollState()
        Box(modifier = Modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(proofScrollState)
                    .padding(end = if (proofScrollState.canScrollForward) 40.dp else 0.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                SovereignCryptoProofDomain.entries.forEach { domain ->
                    val r = CryptoProofReceipt.evaluate(domain, milestones)
                    val isSelected = domain == selectedDomain
                    val tint = when (r.status) {
                        CryptoProofStatus.VERIFIED -> SelfwareColors.StatusVerified
                        CryptoProofStatus.BREACH_BLOCKED -> SelfwareColors.StatusBlocked
                        CryptoProofStatus.UNMEASURED,
                        CryptoProofStatus.PENDING_SETUP -> SelfwareColors.Accent
                    }
                    Row(
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(CircleShape)
                            .background(if (isSelected) tint.copy(alpha = 0.16f) else SelfwareColors.PanelAlt)
                            .border(if (isSelected) 1.4.dp else 1.dp, if (isSelected) tint else SelfwareColors.StatusNeutral, CircleShape)
                            .clickable { onSelectDomain(domain) }
                            .padding(horizontal = 12.dp, vertical = 10.dp)
                            .semantics(mergeDescendants = true) {
                                role = Role.Button
                                contentDescription = "${domain.pillLabel}, ${r.status.shortBadge}"
                            }
                            .testTag("singularity_proof_pill_${domain.wireId}"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Box(modifier = Modifier.size(7.dp).clip(CircleShape).background(tint))
                        Text(
                            text = ltrToken(domain.pillLabel),
                            color = SelfwareColors.TextPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            fontFamily = FontFamily.Monospace
                        )
                    }
                }
            }
            if (proofScrollState.canScrollForward) {
                HorizontalRailScrollCueBadge(
                    backgroundColor = SelfwareColors.Panel,
                    testTag = "singularity_proof_scroll_cue",
                    modifier = Modifier.align(Alignment.CenterEnd)
                )
            }
        }
        CryptoProofInspectorPanel(receipt = receipt)
    }
}

@Composable
private fun CryptoProofInspectorPanel(receipt: CryptoProofReceipt) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(SelfwareColors.PanelAlt)
            .padding(10.dp)
            .semantics(mergeDescendants = true) {
                contentDescription = "${receipt.domain.cryptographicSpec}, ${receipt.status.shortBadge}. Witness: ${receipt.witnessToken}. ${receipt.plainExplanation}"
            }
            .testTag("singularity_proof_inspector"),
        verticalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = receipt.domain.cryptographicSpec,
                color = SelfwareColors.TextPrimary,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold
            )
            HonestStatusBadge(
                label = receipt.status.shortBadge,
                level = honestLevelForCryptoStatus(receipt.status)
            )
        }
        Text(
            text = ltrToken("Witness: ${receipt.witnessToken}"),
            color = HonestStatusLevel.INFO.textColor(),
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace
        )
        Text(
            text = ltrToken(receipt.plainExplanation),
            color = SelfwareColors.TextSecondary,
            fontSize = 11.sp,
            lineHeight = 15.sp
        )
    }
}

@Composable
private fun NextBestUnlockQuestsSection(
    milestones: SovereigntyMilestones,
    onApplyQuest: (UnlockQuestKind) -> Unit
) {
    val quests = remember(milestones) { NextBestUnlockRecommender.recommend(milestones) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("singularity_next_unlocks_section"),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "Next-Best Unlocks (${quests.size} Calm Steps)",
                color = SelfwareColors.TextPrimary,
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.semantics { heading() }
            )
            Text(
                text = "1..3 Progressive",
                color = SelfwareColors.TextSecondary,
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace
            )
        }

        quests.forEach { quest ->
            val shape = RoundedCornerShape(14.dp)
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(shape)
                    .background(SelfwareColors.Panel)
                    .border(1.dp, SelfwareColors.Hairline, shape)
                    .padding(12.dp)
                    .testTag("singularity_quest_card_${quest.id}"),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = quest.axisBadge,
                        color = HonestStatusLevel.INFO.textColor(),
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace
                    )
                    Text(
                        text = quest.pointsGainLabel,
                        color = HonestStatusLevel.VERIFIED.textColor(),
                        fontSize = 10.sp,
                        fontWeight = FontWeight.SemiBold,
                        fontFamily = FontFamily.Monospace
                    )
                }
                Text(
                    text = quest.title,
                    color = SelfwareColors.TextPrimary,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Bold
                )
                Text(
                    text = ltrToken(quest.guidanceText),
                    color = SelfwareColors.TextSecondary,
                    fontSize = 12.sp,
                    lineHeight = 16.sp
                )
                OutlinedButton(
                    onClick = { onApplyQuest(quest.kind) },
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.1.dp, SelfwareColors.Accent.copy(alpha = 0.45f)),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = SelfwareColors.PanelAlt,
                        contentColor = SelfwareColors.TextPrimary
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("singularity_quest_action_${quest.id}")
                ) {
                    Text(text = quest.ctaTitle, fontSize = 12.sp, fontWeight = FontWeight.Bold)
                }
            }
        }
    }
}

private fun honestLevelForCryptoStatus(status: CryptoProofStatus): HonestStatusLevel = when (status) {
    CryptoProofStatus.VERIFIED -> HonestStatusLevel.VERIFIED
    CryptoProofStatus.UNMEASURED,
    CryptoProofStatus.PENDING_SETUP -> HonestStatusLevel.INFO
    CryptoProofStatus.BREACH_BLOCKED -> HonestStatusLevel.BLOCKED
}
