package design.selfware.substrate.bridge

import androidx.compose.runtime.Immutable
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.UUID

// MARK: - v4.4 Voice Clarification & Biometric Confirmation Models

/**
 * Structured payload emitted by Rust `ask_clarification` (`sw_mobile_voice_command_with_context`),
 * covering both lightweight 1-tap disambiguation (`<= 4` options) and fail-closed critical
 * biometric confirmation gates (`destructive_confirm`, `pq_wallet_confirm`, `pq_identity_confirm`).
 */
@Immutable
data class VoiceClarificationPayload(
    val domain: String,
    val question: String,
    val options: List<String>,
    val riskLevel: String = "low",
    val requiresBiometric: Boolean = false,
    val dismissible: Boolean = true,
    val confirmationNonce: String,
    val pendingTool: String? = null,
    val pendingTarget: String? = null
) {
    /**
     * Fail-closed gate: critical, destructive, wallet, and identity clarifications ALWAYS require
     * native hardware biometric approval before any side effect can execute.
     */
    val isBiometricGated: Boolean
        get() {
            val d = domain.trim().lowercase(Locale.US)
            val r = riskLevel.trim().lowercase(Locale.US)
            return requiresBiometric ||
                d == "destructive_confirm" ||
                d == "pq_wallet_confirm" ||
                d == "pq_identity_confirm" ||
                r == "critical"
        }

    /** Clamped `<= 4` non-empty display options. */
    val clampedOptions: List<String>
        get() = options.map { it.trim() }.filter { it.isNotEmpty() }.take(4)
}

// MARK: - Post-Quantum Identity, Recovery & Wallet Payloads

/**
 * Typed mirror of Rust `pq_identity::PqDeviceIdentityPublic` (`ML-KEM-768` + `ML-DSA-65`).
 * Contains strictly non-secret public key metadata and sovereign DID (`did:swpq1:...`).
 */
@Immutable
data class PqDeviceIdentityPublic(
    val version: Int = 2,
    val kemAlgorithm: String = "ML-KEM-768",
    val sigAlgorithm: String = "ML-DSA-65",
    val aeadAlgorithm: String = "AES-256-GCM",
    val recoveryFingerprintHex: String,
    val didSwpq1: String? = null,
    val kemPublicKeySha256: String,
    val dsaPublicKeySha256: String,
    val kemPublicKeyHex: String = "",
    val dsaPublicKeyHex: String = "",
    val kemPublicKeyBytes: Int = 1184,
    val dsaPublicKeyBytes: Int = 1952,
    val cloudBytesSent: Long = 0L
) {
    /** Non-secret sovereign DID derived strictly from `recoveryFingerprintHex`. */
    val resolvedDid: String
        get() = didSwpq1?.takeIf { it.isNotBlank() } ?: "did:swpq1:$recoveryFingerprintHex"
}

/** Exported BIP-350 Bech32m `swpq1...` offline recovery key payload (`0 B` cloud egress). */
@Immutable
data class PqRecoveryKeyExport(
    val ok: Boolean,
    val recoveryKeySwpq1: String,
    val recoveryFingerprintHex: String,
    val kemPublicKeySha256: String,
    val dsaPublicKeySha256: String,
    val egressCloudBytes: Long = 0L
)

/** Receipt returned by 1-tap cryptographic shred (`sw_mobile_pq_shred_identity_json`). */
@Immutable
data class PqKeyShredReceipt(
    val ok: Boolean,
    val identityFilesShredded: Int,
    val ramZeroized: Boolean,
    val requiresPlatformKeyDelete: Boolean,
    val cloudBytesSent: Long = 0L,
    val dualCustodyNotice: String
)

/**
 * Structured payload emitted by Rust `pq_identity_wallet` (`prepare_only: true`,
 * `autonomous_signing_allowed: false` hard safety invariant).
 */
@Immutable
data class PqIdentityWalletPayload(
    val op: String,
    val prepareOnly: Boolean = true,
    val autonomousSigningAllowed: Boolean = false,
    val requiresBiometricHsm: Boolean = false,
    val chain: String? = null,
    val asset: String? = null,
    val amount: String? = null,
    val recipient: String? = null,
    val signingMode: String = "auto_best_hsm",
    val subIdentityLabel: String? = null,
    val discloseClaims: String? = null,
    val confirmationNonce: String? = null,
    val deviceGroupId: String? = null,
    val pqIdentity: PqDeviceIdentityPublic? = null,
    val cloudEgressBytes: Long = 0L
) {
    val isPrepareOperation: Boolean
        get() = requiresBiometricHsm || op in setOf(
            "prepare_transfer",
            "prepare_attestation",
            "prepare_credential_presentation",
            "cold_sign_qr",
            "pair_lan_did"
        )
}

/**
 * Structured payload emitted by Rust `manage_vault_security` (burnable sessions, DLP airlock,
 * recovery kit ceremony, travel border mode, or vault shred confirmation).
 */
@Immutable
data class VaultSecurityPayload(
    val op: String,
    val scope: String = "confidant",
    val status: String = "security_status_ok",
    val requiresBiometricHsm: Boolean = false,
    val flagSecureSheet: Boolean = false,
    val kitFormat: String? = null,
    val confirmationNonce: String? = null,
    val burnableActive: Boolean? = null,
    val pqIdentity: PqDeviceIdentityPublic? = null,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

// MARK: - Bounded Multi-Step Chain Execution & Atomic Rollback Models

/** Single step telemetry inside `dispatch_chained_voice_calls` (`1..=3` bounded steps). */
@Immutable
data class ChainStepOutcome(
    val stepIndex: Int,
    val ok: Boolean,
    val tool: String,
    val status: String = if (ok) "ok" else "failed",
    val fastPath: Boolean = false,
    val appId: String? = null,
    val workspaceId: String? = null,
    val substitutedPlaceholders: List<String> = emptyList(),
    val appliedChanges: List<String> = emptyList(),
    val newVersion: Int? = null,
    val errorCode: String? = null,
    val elapsedMs: Double? = null,
    val clarification: VoiceClarificationPayload? = null
)

/** Atomic pre-chain rollback target emitted alongside `rollback_snapshot_id`. */
@Immutable
data class ChainRollbackTarget(
    val kind: String,
    val workspaceId: String? = null,
    val targetRef: String? = null,
    val appId: String? = null,
    val targetVersion: Long? = null,
    val createdInChain: Boolean = false
)

/** UI lifecycle state for a chain's 1-tap atomic rollback button. */
@Immutable
sealed interface ChainRollbackState {
    data object Available : ChainRollbackState
    data object RollingBack : ChainRollbackState
    data class RolledBack(val summary: String) : ChainRollbackState
    data class Failed(val message: String) : ChainRollbackState
}

/** Bounded multi-step (`1..=3`) chain dispatch outcome returned by `sw_mobile_voice_command_with_context`. */
@Immutable
data class ChainedVoiceDispatchResult(
    val ok: Boolean,
    val tools: List<String>,
    val steps: List<ChainStepOutcome>,
    val pausedForClarification: Boolean = false,
    val lastAppId: String? = null,
    val lastWsId: String? = null,
    val rollbackSnapshotId: String? = null,
    val canRollback: Boolean = rollbackSnapshotId != null,
    val rollbackTargets: List<ChainRollbackTarget> = emptyList(),
    val spokenReply: String = "",
    val inferenceMode: InferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
    val cloudEgressBytes: Long = 0L,
    val rollbackState: ChainRollbackState = ChainRollbackState.Available
)

// MARK: - Biometric Proof, GF(256) Shamir & PQ Workspace Chain Verification Models

/**
 * Hardware-bound biometric approval proof matching Rust `pq_identity::BiometricApprovalProof`
 * (`pq_identity.rs:865-876`).
 */
@Immutable
data class BiometricApprovalProofModel(
    val challengeNonce: String,
    val intentSha256: String,
    val hsmPosture: String,
    val attestationPayload: String,
    val verifiedAtUnix: Long
) {
    /** Serializes to the exact snake_case wire schema expected by `sw_mobile_confirm_biometric_intent_json`. */
    fun toJson(): JSONObject = JSONObject().apply {
        put("challenge_nonce", challengeNonce)
        put("intent_sha256", intentSha256)
        put("hsm_posture", hsmPosture)
        put("attestation_payload", attestationPayload)
        put("verified_at_unix", verifiedAtUnix)
    }

    fun toJsonString(): String = toJson().toString()
}

/** Output of splitting a 256-bit `R_pq` root into M-of-N `swpqs1...` Bech32m shares. */
@Immutable
data class ShamirRecoveryKitModel(
    val thresholdM: Int,
    val totalN: Int,
    val recoveryFingerprintHex: String,
    val sharesBech32m: List<String>,
    val cloudEgressBytes: Long = 0L
)

/**
 * Non-secret metadata returned by stateless `sw_mobile_pq_decode_shamir_share_json`.
 * Never contains secret `share_y` polynomial bytes.
 */
@Immutable
data class ShamirShareMetadataModel(
    val version: Int = 1,
    val thresholdM: Int,
    val totalN: Int,
    val shareIndex: Int,
    val rootFpPrefixHex: String
) {
    val stableId: String
        get() = "${rootFpPrefixHex}_${shareIndex}_of_${totalN}"
}

/** Cryptographic verification report for a workspace's `ML-DSA-65` commit chain. */
@Immutable
data class WorkspacePqChainVerificationModel(
    val workspaceId: String,
    val branch: String = "main",
    val commitsChecked: Int = 0,
    val pqSignedCommits: Int = 0,
    val valid: Boolean = false,
    val error: String? = null,
    val cloudEgressBytes: Long = 0L
)

// MARK: - Deterministic JSON Parsers

object V44SubstrateJsonParser {

    fun parseVoiceClarificationPayload(rawJson: String): VoiceClarificationPayload =
        parseVoiceClarificationPayload(JSONObject(rawJson))

    fun parseVoiceClarificationPayload(obj: JSONObject): VoiceClarificationPayload {
        val domain = obj.optString("domain", "missing_param")
        val question = obj.optString("question", "Please choose how to proceed.")
        val options = obj.optJSONArray("options").toCleanStringList().ifEmpty {
            obj.optNullable("options_csv")
                ?.split(",")
                ?.map { it.trim() }
                ?.filter { it.isNotEmpty() }
                .orEmpty()
        }.take(4)

        val gatedDomain = domain in setOf("destructive_confirm", "pq_wallet_confirm", "pq_identity_confirm")
        val rawRisk = obj.optNullable("risk_level") ?: obj.optNullable("riskLevel") ?: "low"
        val riskLevel = if (gatedDomain) "critical" else rawRisk
        val requiresBio = gatedDomain ||
            obj.optBoolean("requires_biometric", obj.optBoolean("requiresBiometric", false)) ||
            riskLevel.equals("critical", ignoreCase = true)
        val dismissible = if (requiresBio) false else obj.optBoolean("dismissible", true)
        val nonce = obj.optNullable("confirmation_nonce")
            ?: obj.optNullable("confirmationNonce")
            ?: "swconf_${UUID.randomUUID().toString().replace("-", "").take(16)}"

        return VoiceClarificationPayload(
            domain = domain,
            question = question,
            options = options,
            riskLevel = riskLevel,
            requiresBiometric = requiresBio,
            dismissible = dismissible,
            confirmationNonce = nonce,
            pendingTool = obj.optNullable("pending_tool") ?: obj.optNullable("pendingTool"),
            pendingTarget = obj.optNullable("pending_target") ?: obj.optNullable("pendingTarget")
        )
    }

    fun parsePqDeviceIdentityPublic(rawJson: String): PqDeviceIdentityPublic {
        val root = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val target = root.optJSONObject("identity") ?: root
        return parsePqDeviceIdentityPublic(target)
    }

    fun parsePqDeviceIdentityPublic(obj: JSONObject): PqDeviceIdentityPublic =
        PqDeviceIdentityPublic(
            version = obj.optInt("version", 2),
            kemAlgorithm = obj.optString("kem_algorithm", "ML-KEM-768"),
            sigAlgorithm = obj.optString("sig_algorithm", "ML-DSA-65"),
            aeadAlgorithm = obj.optString("aead_algorithm", "AES-256-GCM"),
            recoveryFingerprintHex = obj.optString("recovery_fingerprint_hex", ""),
            didSwpq1 = obj.optNullable("did_swpq1"),
            kemPublicKeySha256 = obj.optString("kem_public_key_sha256", ""),
            dsaPublicKeySha256 = obj.optString("dsa_public_key_sha256", ""),
            kemPublicKeyHex = obj.optString("kem_public_key_hex", ""),
            dsaPublicKeyHex = obj.optString("dsa_public_key_hex", ""),
            kemPublicKeyBytes = obj.optInt("kem_public_key_bytes", 1184),
            dsaPublicKeyBytes = obj.optInt("dsa_public_key_bytes", 1952),
            cloudBytesSent = obj.optLong("cloud_bytes_sent", obj.optLong("cloud_egress_bytes", 0L))
        )

    fun parsePqRecoveryKeyExport(rawJson: String): PqRecoveryKeyExport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return PqRecoveryKeyExport(
            ok = obj.optBoolean("ok", false),
            recoveryKeySwpq1 = obj.optString("recovery_key_swpq1", ""),
            recoveryFingerprintHex = obj.optString("recovery_fingerprint_hex", ""),
            kemPublicKeySha256 = obj.optString("kem_public_key_sha256", ""),
            dsaPublicKeySha256 = obj.optString("dsa_public_key_sha256", ""),
            egressCloudBytes = obj.optLong("egress_cloud_bytes", obj.optLong("cloud_egress_bytes", 0L))
        )
    }

    fun parsePqKeyShredReceipt(rawJson: String): PqKeyShredReceipt {
        val root = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val obj = root.optJSONObject("receipt") ?: root
        return PqKeyShredReceipt(
            ok = obj.optBoolean("ok", root.optBoolean("ok", false)),
            identityFilesShredded = obj.optInt("identity_files_shredded", 0),
            ramZeroized = obj.optBoolean("ram_zeroized", false),
            requiresPlatformKeyDelete = obj.optBoolean("requires_platform_key_delete", true),
            cloudBytesSent = obj.optLong("cloud_bytes_sent", 0L),
            dualCustodyNotice = obj.optString("dual_custody_notice", "")
        )
    }

    fun parsePqIdentityWalletPayload(rawJson: String): PqIdentityWalletPayload =
        parsePqIdentityWalletPayload(SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson))

    fun parsePqIdentityWalletPayload(obj: JSONObject): PqIdentityWalletPayload =
        PqIdentityWalletPayload(
            op = obj.optString("op", "identity_summary"),
            prepareOnly = obj.optBoolean("prepare_only", obj.optBoolean("prepareOnly", true)),
            autonomousSigningAllowed = obj.optBoolean(
                "autonomous_signing_allowed",
                obj.optBoolean("autonomousSigningAllowed", false)
            ),
            requiresBiometricHsm = obj.optBoolean(
                "requires_biometric_hsm",
                obj.optBoolean("requiresBiometricHsm", false)
            ),
            chain = obj.optNullable("chain"),
            asset = obj.optNullable("asset"),
            amount = obj.optNullable("amount"),
            recipient = obj.optNullable("recipient"),
            signingMode = obj.optNullable("signing_mode")
                ?: obj.optNullable("signingMode")
                ?: "auto_best_hsm",
            subIdentityLabel = obj.optNullable("sub_identity_label") ?: obj.optNullable("subIdentityLabel"),
            discloseClaims = obj.optNullable("disclose_claims") ?: obj.optNullable("discloseClaims"),
            confirmationNonce = obj.optNullable("confirmation_nonce") ?: obj.optNullable("confirmationNonce"),
            deviceGroupId = obj.optNullable("device_group_id") ?: obj.optNullable("deviceGroupId"),
            pqIdentity = (obj.optJSONObject("pq_identity") ?: obj.optJSONObject("pqIdentity"))
                ?.let { parsePqDeviceIdentityPublic(it) },
            cloudEgressBytes = obj.optLong(
                "cloud_egress_bytes",
                obj.optLong("egress_cloud_bytes", 0L)
            )
        )

    fun parseVaultSecurityPayload(rawJson: String): VaultSecurityPayload =
        parseVaultSecurityPayload(SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson))

    fun parseVaultSecurityPayload(obj: JSONObject): VaultSecurityPayload {
        val burnable = when {
            obj.has("burnable_active") && !obj.isNull("burnable_active") -> obj.optBoolean("burnable_active")
            obj.has("burnableActive") && !obj.isNull("burnableActive") -> obj.optBoolean("burnableActive")
            else -> null
        }
        return VaultSecurityPayload(
            op = obj.optString("op", "security_status"),
            scope = obj.optString("scope", "confidant"),
            status = obj.optString("status", "security_status_ok"),
            requiresBiometricHsm = obj.optBoolean(
                "requires_biometric_hsm",
                obj.optBoolean("requiresBiometricHsm", false)
            ),
            flagSecureSheet = obj.optBoolean(
                "flag_secure_sheet",
                obj.optBoolean("flagSecureSheet", false)
            ),
            kitFormat = obj.optNullable("kit_format") ?: obj.optNullable("kitFormat"),
            confirmationNonce = obj.optNullable("confirmation_nonce") ?: obj.optNullable("confirmationNonce"),
            burnableActive = burnable,
            pqIdentity = (obj.optJSONObject("pq_identity") ?: obj.optJSONObject("pqIdentity"))
                ?.let { parsePqDeviceIdentityPublic(it) },
            cloudEgressBytes = obj.optLong(
                "cloud_egress_bytes",
                obj.optLong("egress_cloud_bytes", 0L)
            ),
            error = obj.optNullable("error")
        )
    }

    fun parseChainStepOutcome(obj: JSONObject, fallbackIndex: Int = 0): ChainStepOutcome {
        val tool = obj.optString("tool", "")
        val ok = obj.optBoolean("ok", false)
        val clarObj = obj.optJSONObject("clarification")
            ?: if (tool == "ask_clarification") obj.optJSONObject("substrate_result") else null
        val clarification = clarObj?.let { parseVoiceClarificationPayload(it) }
        val status = obj.optNullable("status") ?: when {
            clarification != null -> "paused_clarification"
            ok -> "ok"
            else -> "failed"
        }
        val newVersion = when {
            obj.has("new_version") && !obj.isNull("new_version") -> obj.optInt("new_version")
            obj.has("newVersion") && !obj.isNull("newVersion") -> obj.optInt("newVersion")
            else -> null
        }
        val elapsedMs = when {
            obj.has("elapsed_ms") && !obj.isNull("elapsed_ms") -> obj.optDouble("elapsed_ms")
            obj.has("elapsedMs") && !obj.isNull("elapsedMs") -> obj.optDouble("elapsedMs")
            else -> null
        }
        val stepIndex = when {
            obj.has("step_index") && !obj.isNull("step_index") -> obj.optInt("step_index")
            obj.has("stepIndex") && !obj.isNull("stepIndex") -> obj.optInt("stepIndex")
            else -> fallbackIndex
        }
        return ChainStepOutcome(
            stepIndex = stepIndex,
            ok = ok,
            tool = tool,
            status = status,
            fastPath = obj.optBoolean("fast_path", obj.optBoolean("fastPath", false)),
            appId = obj.optNullable("resolved_app_id")
                ?: obj.optNullable("app_id")
                ?: obj.optNullable("appId"),
            workspaceId = obj.optNullable("resolved_ws_id")
                ?: obj.optNullable("workspace_id")
                ?: obj.optNullable("workspaceId"),
            substitutedPlaceholders = (obj.optJSONArray("substituted_placeholders")
                ?: obj.optJSONArray("substitutedPlaceholders")).toCleanStringList(),
            appliedChanges = (obj.optJSONArray("applied_changes")
                ?: obj.optJSONArray("appliedChanges")).toCleanStringList(),
            newVersion = newVersion,
            errorCode = obj.optNullable("error_code") ?: obj.optNullable("errorCode"),
            elapsedMs = elapsedMs?.takeIf { it.isFinite() },
            clarification = clarification
        )
    }

    fun parseChainRollbackTarget(obj: JSONObject): ChainRollbackTarget {
        val targetVersion = when {
            obj.has("target_version") && !obj.isNull("target_version") -> obj.optLong("target_version")
            obj.has("targetVersion") && !obj.isNull("targetVersion") -> obj.optLong("targetVersion")
            else -> null
        }
        return ChainRollbackTarget(
            kind = obj.optString("kind", "micro_app_version"),
            workspaceId = obj.optNullable("workspace_id") ?: obj.optNullable("workspaceId"),
            targetRef = obj.optNullable("target_ref") ?: obj.optNullable("targetRef"),
            appId = obj.optNullable("app_id") ?: obj.optNullable("appId"),
            targetVersion = targetVersion,
            createdInChain = obj.optBoolean("created_in_chain", obj.optBoolean("createdInChain", false))
        )
    }

    fun parseChainedVoiceDispatchResult(rawJson: String): ChainedVoiceDispatchResult =
        parseChainedVoiceDispatchResult(SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson))

    fun parseChainedVoiceDispatchResult(obj: JSONObject): ChainedVoiceDispatchResult {
        val stepsArr = obj.optJSONArray("chain_steps") ?: obj.optJSONArray("steps") ?: JSONArray()
        val steps = buildList(stepsArr.length()) {
            for (i in 0 until stepsArr.length()) {
                stepsArr.optJSONObject(i)?.let { add(parseChainStepOutcome(it, fallbackIndex = i)) }
            }
        }
        val targetsArr = obj.optJSONArray("rollback_targets")
            ?: obj.optJSONArray("rollbackTargets")
            ?: JSONArray()
        val targets = buildList(targetsArr.length()) {
            for (i in 0 until targetsArr.length()) {
                targetsArr.optJSONObject(i)?.let { add(parseChainRollbackTarget(it)) }
            }
        }
        val snapId = obj.optNullable("rollback_snapshot_id") ?: obj.optNullable("rollbackSnapshotId")
        val canRollback = obj.optBoolean(
            "can_rollback",
            obj.optBoolean("canRollback", snapId != null || targets.isNotEmpty())
        )
        return ChainedVoiceDispatchResult(
            ok = obj.optBoolean("ok", false),
            tools = obj.optJSONArray("tools").toCleanStringList(),
            steps = steps,
            pausedForClarification = obj.optBoolean(
                "paused_for_clarification",
                obj.optBoolean("pausedForClarification", false)
            ),
            lastAppId = obj.optNullable("last_app_id") ?: obj.optNullable("lastAppId"),
            lastWsId = obj.optNullable("last_ws_id") ?: obj.optNullable("lastWsId"),
            rollbackSnapshotId = snapId,
            canRollback = canRollback,
            rollbackTargets = targets,
            spokenReply = obj.optNullable("spoken_reply") ?: obj.optString("spokenReply", ""),
            inferenceMode = InferenceMode.fromWire(
                obj.optNullable("inference_mode") ?: obj.optNullable("inferenceMode")
            ),
            cloudEgressBytes = obj.optLong(
                "cloud_egress_bytes",
                obj.optLong("egress_cloud_bytes", 0L)
            ),
            rollbackState = ChainRollbackState.Available
        )
    }

    fun parseBiometricApprovalProof(rawJson: String): BiometricApprovalProofModel =
        parseBiometricApprovalProof(SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson))

    fun parseBiometricApprovalProof(obj: JSONObject): BiometricApprovalProofModel =
        BiometricApprovalProofModel(
            challengeNonce = obj.optNullable("challenge_nonce") ?: obj.optString("challengeNonce", ""),
            intentSha256 = obj.optNullable("intent_sha256") ?: obj.optString("intentSha256", ""),
            hsmPosture = obj.optNullable("hsm_posture") ?: obj.optString("hsmPosture", "unknown"),
            attestationPayload = obj.optNullable("attestation_payload")
                ?: obj.optString("attestationPayload", ""),
            verifiedAtUnix = obj.optLong("verified_at_unix", obj.optLong("verifiedAtUnix", 0L))
        )

    fun parseShamirRecoveryKit(rawJson: String): ShamirRecoveryKitModel {
        val root = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val obj = root.optJSONObject("kit") ?: root
        return ShamirRecoveryKitModel(
            thresholdM = obj.optInt("threshold_m", obj.optInt("thresholdM", 2)),
            totalN = obj.optInt("total_n", obj.optInt("totalN", 3)),
            recoveryFingerprintHex = obj.optNullable("recovery_fingerprint_hex")
                ?: obj.optString("recoveryFingerprintHex", ""),
            sharesBech32m = (obj.optJSONArray("shares_bech32m")
                ?: obj.optJSONArray("sharesBech32m")).toCleanStringList(),
            cloudEgressBytes = root.optLong(
                "cloud_egress_bytes",
                root.optLong("egress_cloud_bytes", obj.optLong("cloud_egress_bytes", 0L))
            )
        )
    }

    fun parseShamirShareMetadata(rawJson: String): ShamirShareMetadataModel {
        val root = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val obj = root.optJSONObject("share") ?: root
        return ShamirShareMetadataModel(
            version = obj.optInt("version", 1),
            thresholdM = obj.optInt("threshold_m", obj.optInt("thresholdM", 2)),
            totalN = obj.optInt("total_n", obj.optInt("totalN", 3)),
            shareIndex = obj.optInt("share_index", obj.optInt("shareIndex", 1)),
            rootFpPrefixHex = obj.optNullable("root_fp_prefix_hex")
                ?: obj.optString("rootFpPrefixHex", "")
        )
    }

    fun parseWorkspacePqChainVerification(rawJson: String): WorkspacePqChainVerificationModel {
        val root = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val obj = root.optJSONObject("verification") ?: root
        return WorkspacePqChainVerificationModel(
            workspaceId = obj.optNullable("workspace_id") ?: obj.optString("workspaceId", ""),
            branch = obj.optString("branch", "main"),
            commitsChecked = obj.optInt("commits_checked", obj.optInt("commitsChecked", 0)),
            pqSignedCommits = obj.optInt("pq_signed_commits", obj.optInt("pqSignedCommits", 0)),
            valid = obj.optBoolean("valid", root.optBoolean("valid", false)),
            error = root.optNullable("error") ?: obj.optNullable("error"),
            cloudEgressBytes = root.optLong(
                "cloud_egress_bytes",
                root.optLong("egress_cloud_bytes", 0L)
            )
        )
    }

    private fun JSONObject.optNullable(key: String): String? {
        if (!has(key) || isNull(key)) return null
        val raw = optString(key, "")
        return raw.takeIf { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }
    }

    private fun JSONArray?.toCleanStringList(): List<String> {
        if (this == null) return emptyList()
        return buildList(length()) {
            for (i in 0 until length()) {
                val raw = optString(i, "").trim()
                if (raw.isNotEmpty() && !raw.equals("null", ignoreCase = true)) {
                    add(raw)
                }
            }
        }
    }
}
