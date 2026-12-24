package design.selfware.substrate.bridge

import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/** Mapped agent / Micro-App tool descriptor returned inside `sw_mobile_get_interface_toggles_json`. */
data class InterfaceMappedTool(
    val toolName: String,
    val category: String = "",
    val requiresForeground: Boolean = true,
    val permissionKey: String = "none",
    val appBuilderHint: String = ""
)

/** Per-interface policy & capability state returned by `sw_mobile_get_interface_toggles_json`. */
data class InterfaceToggleEntry(
    val interfaceId: String,
    val displayName: String,
    val status: String,
    val userEnabled: Boolean,
    val granted: Boolean,
    val globallyDisabled: Boolean = false,
    val appDisabled: Boolean = false,
    val requiresForeground: Boolean = true,
    val isSensitive: Boolean = false,
    val platformRestriction: String? = null,
    val mappedTools: List<InterfaceMappedTool> = emptyList()
) {
    val mappedToolNames: List<String>
        get() = mappedTools.map { it.toolName }
}

/** Snapshot returned by `sw_mobile_get_interface_toggles_json`. */
data class InterfaceTogglesReport(
    val ok: Boolean,
    val appId: String? = null,
    val airgapVerified: Boolean = false,
    val privacyMode: String = "sovereign_device_only",
    val disabledInterfaces: List<String> = emptyList(),
    val interfaces: List<InterfaceToggleEntry> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

/** Result returned by `sw_mobile_set_interface_enabled`. */
data class InterfaceToggleUpdateResult(
    val ok: Boolean,
    val appId: String? = null,
    val interfaceId: String = "",
    val enabled: Boolean = true,
    val granted: Boolean = false,
    val disabledInterfaces: List<String> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

/** Device-specific endpoint prompt & capability counts returned by `sw_mobile_build_device_prompt_json`. */
data class DevicePromptPreview(
    val ok: Boolean,
    val appId: String? = null,
    val prompt: String = "",
    val deviceId: String = "",
    val platform: String = "android",
    val osType: String = "Android",
    val osVersion: String = "",
    val apiLevel: Int? = null,
    val deviceModel: String = "",
    val computeBackend: String = "unmeasured",
    val socOrPlatform: String? = null,
    val jetsamCeilingMb: Long? = null,
    val readyCount: Int = 0,
    val permissionRequiredCount: Int = 0,
    val unavailableCount: Int = 0,
    val disabledByUserCount: Int = 0,
    val restrictedByAirgapCount: Int = 0,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

/** Encrypted virtual workspace summary (`WorkspaceSummary` in `workspace_scm.rs`). */
data class WorkspaceInfo(
    val workspaceId: String,
    val description: String = "",
    val isActive: Boolean = false,
    val activeBranch: String = "main",
    val headCommit: String? = null,
    val branches: List<String> = listOf("main"),
    val fileCount: Int = 0,
    val dirty: Boolean = false,
    val linkedAppIds: List<String> = emptyList(),
    val createdAtUnix: Long = 0L,
    val updatedAtUnix: Long = 0L
)

data class WorkspaceMutationResult(
    val ok: Boolean,
    val activeWorkspaceId: String? = null,
    val workspace: WorkspaceInfo? = null,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceListReport(
    val ok: Boolean,
    val activeWorkspaceId: String? = null,
    val workspaces: List<WorkspaceInfo> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceFileEntry(
    val relPath: String,
    val path: String = relPath,
    val sha256: String = "",
    val sizeBytes: Long = 0L,
    val updatedAtUnix: Long = 0L
)

data class WorkspaceFileListReport(
    val ok: Boolean,
    val workspaceId: String = "",
    val files: List<WorkspaceFileEntry> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceFileContent(
    val ok: Boolean,
    val workspaceId: String = "",
    val relPath: String = "",
    val path: String = relPath,
    val contentUtf8: String = "",
    val sha256: String = "",
    val sizeBytes: Long = 0L,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceFileWriteResult(
    val ok: Boolean,
    val workspaceId: String = "",
    val file: WorkspaceFileEntry? = null,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceCommitResult(
    val ok: Boolean,
    val workspaceId: String = "",
    val commitHash: String = "",
    val parent: String? = null,
    val branch: String = "main",
    val fileCount: Int = 0,
    val microAppCheckpointCount: Int = 0,
    val message: String = "",
    val cloudEgressBytes: Long = 0L,
    val error: String? = null,
    val pqSigned: Boolean = false,
    val pqAlg: String? = null,
    val pqSignerFingerprintHex: String? = null
)

data class WorkspaceCommitEntry(
    val commitId: String,
    val parentCommitId: String? = null,
    val branch: String = "main",
    val sequence: Long = 0L,
    val message: String = "",
    val fileCount: Int = 0,
    val checkpointedApps: Int = 0,
    val createdAtUnix: Long = 0L,
    val pqSigned: Boolean = false,
    val pqAlg: String? = null,
    val pqSignerFingerprintHex: String? = null
) {
    val commitHash: String
        get() = commitId

    val shortHash: String
        get() = commitId.take(7)
}

data class WorkspaceLogReport(
    val ok: Boolean,
    val workspaceId: String = "",
    val branch: String = "main",
    val commits: List<WorkspaceCommitEntry> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceBranchResult(
    val ok: Boolean,
    val workspaceId: String = "",
    val branch: String = "main",
    val headCommit: String? = null,
    val fileCount: Int = 0,
    val workspace: WorkspaceInfo? = null,
    val opGeneration: Long = 0L,
    val recoveryPending: Boolean = false,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

data class WorkspaceRollbackResult(
    val ok: Boolean,
    val workspaceId: String = "",
    val branch: String = "main",
    val headCommit: String? = null,
    val fileCount: Int = 0,
    val restoredAppCount: Int = 0,
    val opGeneration: Long = 0L,
    val recoveryPending: Boolean = false,
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
) {
    val restoredCommitHash: String?
        get() = headCommit
}

/**
 * Structured completion receipt returned by `sw_mobile_recover_pending_rollbacks_json`.
 * Advances `opGeneration` on EVERY state-changing recovery attempt (including failures,
 * where `ok = false` and `recoveryPending = true`).
 */
data class WorkspaceRollbackRecoveryResult(
    val ok: Boolean,
    val recoveredWorkspaces: Int = 0,
    val recoveryPending: Boolean = false,
    val opGeneration: Long = 0L,
    val pendingChainSnapshots: List<String> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val errorCode: String? = null,
    val error: String? = null
)

/** Honest model compatibility status emitted by `sw_mobile_evaluate_model_compatibility_json`. */
enum class ModelCompatibilityStatus(val wireValue: String, val badgeLabel: String) {
    COMPATIBLE("compatible", "COMPATIBLE"),
    TIGHT("tight", "TIGHT"),
    INCOMPATIBLE("incompatible", "INCOMPATIBLE");

    companion object {
        fun fromWire(raw: String?): ModelCompatibilityStatus = when (raw?.trim()?.lowercase(Locale.US)) {
            "compatible" -> COMPATIBLE
            "tight" -> TIGHT
            else -> INCOMPATIBLE
        }
    }
}

/** MedGemma 2 E4B residency posture emitted by Rust `model_compatibility.rs` / `medical_templates.rs`. */
enum class MedGemmaResidencyTier(val wireValue: String, val displayLabel: String) {
    FULL_RESIDENT("FullResident", "Full Resident (12 GB+)"),
    SINGLE_RESIDENT_SWAP("SingleResidentSwap", "Single-Resident Swap (8 GB)"),
    UNSUPPORTED_INSUFFICIENT_RAM("UnsupportedInsufficientRam", "RAM Below 8 GB"),
    UNSUPPORTED_THERMAL_CRITICAL("UnsupportedThermalCritical", "Thermal Critical");

    companion object {
        fun fromWire(raw: String?): MedGemmaResidencyTier = when (raw?.trim()?.lowercase(Locale.US)) {
            "fullresident", "full_resident" -> FULL_RESIDENT
            "singleresidentswap", "single_resident_swap" -> SINGLE_RESIDENT_SWAP
            "unsupportedthermalcritical", "unsupported_thermal_critical" -> UNSUPPORTED_THERMAL_CRITICAL
            else -> UNSUPPORTED_INSUFFICIENT_RAM
        }
    }
}

data class DeviceCompatibilityMetrics(
    val platform: String,
    val totalRamMb: Long,
    val availableRamMb: Long? = null,
    val jetsamCeilingMb: Long? = null,
    val freeStorageMb: Long = 0L,
    val soc: String? = null,
    val accelerators: List<String> = emptyList(),
    val thermalState: String = "nominal",
    val medgemmaResidencyTier: MedGemmaResidencyTier = MedGemmaResidencyTier.UNSUPPORTED_INSUFFICIENT_RAM
)

data class ModelCompatibilityEntry(
    val modelId: String,
    val filename: String,
    val tier: String,
    val sizeBytes: Long,
    val estimatedRamMb: Long,
    val storageRequiredMb: Long,
    val status: ModelCompatibilityStatus,
    val reasons: List<String> = emptyList(),
    val cachedOnDisk: Boolean = false,
    val sha256Verified: Boolean = false
)

data class ModelCompatibilityReport(
    val ok: Boolean,
    val deviceMetrics: DeviceCompatibilityMetrics,
    val models: List<ModelCompatibilityEntry> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

/** Clinical model tier routing result (`sw_mobile_select_clinical_model_tier_json` and embedded in templates). */
data class ClinicalModelRoutingResult(
    val ok: Boolean = true,
    val modelTier: String = "4gb_fallback",
    val selectedTier: String = "4gb_fallback",
    val tierClass: String = "4gb_fallback",
    val selectedModelId: String = "",
    val selectedFilename: String = "",
    val selectedQuant: String = "",
    val fallbackTo4gbTier: Boolean = true,
    val medgemmaE4bSupported: Boolean = false,
    val medgemmaResidencyTier: MedGemmaResidencyTier = MedGemmaResidencyTier.UNSUPPORTED_INSUFFICIENT_RAM,
    val requiresSingleResidentSwap: Boolean = false,
    val allowMultimodalEncoders: Boolean = false,
    val multimodalSupported: Boolean = false,
    val mmprojFilename: String? = null,
    val recommendedContext: Int = 2048,
    val kvPrecision: String = "RotatedQ4_0",
    val reason: String = "",
    val haiDefDisclaimer: String = "",
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

/** Sovereign medical mini-app template descriptor matching `MedicalTemplateSpec` in `medical_templates.rs`. */
data class MedicalTemplateEntry(
    val templateId: String,
    val appId: String,
    val title: String,
    val description: String,
    val baseRamTier: String,
    val preferredModelTier: String,
    val layoutTemplate: String,
    val layoutLock: Boolean = false,
    val toddlerOrbLock: Boolean = false,
    val ephemeralBurnSupported: Boolean = false,
    val defaultBurnTtlSeconds: Long? = null,
    val webviewBlocked: Boolean = true,
    val qrUrlLaunchBlocked: Boolean = true,
    val smsBlocked: Boolean = false,
    val telDialerBlocked: Boolean = false,
    val blockedCapabilities: List<String> = emptyList(),
    val requiredPeripherals: List<String> = emptyList(),
    val deterministicMathEngine: String? = null,
    val haiDefDisclaimer: String = "",
    val installedInVault: Boolean = false,
    val effectiveModelTier: ClinicalModelRoutingResult? = null
) {
    /** Recommended voice/text synthesis instruction that matches `medical_templates.rs::synthesize_micro_app`. */
    val launchPrompt: String
        get() = when (templateId) {
            "clinical_lab_vault" -> "Create clinical lab vault $templateId"
            "polypharmacy_slate" -> "Create polypharmacy caregiver slate $templateId"
            "pediatric_fever_board" -> "Create pediatric fever nursery board $templateId"
            "cardiometabolic_vault" -> "Create cardiometabolic bloodwork vault $templateId"
            "elder_eob_scam_shield" -> "Create elder EOB scam shield $templateId"
            "burnable_confidant" -> "Create burnable confidant quiet room $templateId"
            else -> templateId
        }
}

data class MedicalTemplateListReport(
    val ok: Boolean,
    val templates: List<MedicalTemplateEntry> = emptyList(),
    val haiDefDisclaimer: String = "",
    val cloudEgressBytes: Long = 0L,
    val error: String? = null
)

/** Unified result wrapper for `sw_mobile_clinical_math_json`. */
data class ClinicalMathResult(
    val ok: Boolean,
    val op: String = "",
    val kind: String = "",
    val deterministicCompiledMath: Boolean = true,
    val educationalOnly: Boolean = true,
    val summary: String = "",
    val locked: Boolean = false,
    val lockoutRemainingMin: Long = 0L,
    val referenceRangeMg: Pair<Double, Double>? = null,
    val intervalMin: Long? = null,
    val blockingMed: String? = null,
    val requiredSpacingMin: Long? = null,
    val normalizedValue: Double? = null,
    val normalizedUnit: String? = null,
    val verdict: String? = null,
    val guidance: List<String> = emptyList(),
    val halFirewallStatus: String? = null,
    val burned: Boolean = false,
    val kvZeroized: Boolean = false,
    val postBurnKvTokens: Int? = null,
    val haiDefDisclaimer: String = "",
    val errorCode: String? = null,
    val error: String? = null,
    val cloudEgressBytes: Long = 0L,
    val rawJson: String = ""
)

object WorkspaceAndCompatibilityJsonParser {
    private val INTERFACE_DISPLAY_NAMES = mapOf(
        "audio_mic" to "Microphone (Local ASR)",
        "audio_speaker" to "Speaker (Offline TTS)",
        "haptics" to "Haptics Engine",
        "camera_optical" to "Optical Camera / Torch",
        "imu_motion" to "IMU Motion (Accel / Gyro)",
        "environment_sensors" to "Environment Sensors (Baro / Light)",
        "ble_gatt" to "Bluetooth LE (GATT)",
        "nfc_ndef" to "NFC Reader (NDEF)",
        "usb_host" to "USB Host (OTG)",
        "biometric_hsm" to "Biometric / Hardware HSM",
        "local_gnss" to "Local Satellite GNSS",
        "system_telemetry" to "System Telemetry & Storage"
    )

    fun interfaceDisplayName(interfaceId: String): String =
        INTERFACE_DISPLAY_NAMES[interfaceId]
            ?: interfaceId.split('_').joinToString(" ") { part ->
                part.replaceFirstChar { ch -> ch.titlecase(Locale.US) }
            }

    fun parseInterfaceTogglesReport(rawJson: String): InterfaceTogglesReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val arr = obj.optJSONArray("interfaces") ?: obj.optJSONArray("toggles") ?: JSONArray()
        val entries = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val ifaceId = item.optNullable("interface")
                    ?: item.optNullable("interface_id")
                    ?: continue
                val toolsArr = item.optJSONArray("mapped_tools") ?: JSONArray()
                val mappedTools = buildList(toolsArr.length()) {
                    for (j in 0 until toolsArr.length()) {
                        val toolObj = toolsArr.optJSONObject(j)
                        if (toolObj != null) {
                            val name = toolObj.optString("tool_name", "")
                            if (name.isNotBlank()) {
                                add(
                                    InterfaceMappedTool(
                                        toolName = name,
                                        category = toolObj.optString("category", ""),
                                        requiresForeground = toolObj.optBoolean("requires_foreground", true),
                                        permissionKey = toolObj.optString("permission_key", "none"),
                                        appBuilderHint = toolObj.optString("app_builder_hint", "")
                                    )
                                )
                            }
                        } else {
                            val fallbackName = toolsArr.optString(j, "")
                            if (fallbackName.isNotBlank()) {
                                add(InterfaceMappedTool(toolName = fallbackName))
                            }
                        }
                    }
                }
                add(
                    InterfaceToggleEntry(
                        interfaceId = ifaceId,
                        displayName = item.optNullable("display_name") ?: interfaceDisplayName(ifaceId),
                        status = item.optNullable("status")?.trim()?.takeIf { it.isNotEmpty() } ?: "unmeasured",
                        userEnabled = item.optBoolean("user_enabled", true),
                        granted = item.optBoolean("granted", false),
                        globallyDisabled = item.optBoolean("globally_disabled", false),
                        appDisabled = item.optBoolean("app_disabled", false),
                        requiresForeground = item.optBoolean("requires_foreground", true),
                        isSensitive = item.optBoolean("is_sensitive", false),
                        platformRestriction = item.optNullable("platform_restriction"),
                        mappedTools = mappedTools
                    )
                )
            }
        }
        return InterfaceTogglesReport(
            ok = obj.optBoolean("ok", false),
            appId = obj.optNullable("app_id"),
            airgapVerified = obj.optBoolean("airgap_verified", false),
            privacyMode = obj.optString("privacy_mode", "sovereign_device_only"),
            disabledInterfaces = obj.optJSONArray("disabled_interfaces").toStringList(),
            interfaces = entries,
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseInterfaceToggleUpdateResult(rawJson: String): InterfaceToggleUpdateResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return InterfaceToggleUpdateResult(
            ok = obj.optBoolean("ok", false),
            appId = obj.optNullable("app_id"),
            interfaceId = obj.optNullable("interface") ?: obj.optString("interface_id", ""),
            enabled = obj.optBoolean("enabled", true),
            granted = obj.optBoolean("granted", false),
            disabledInterfaces = obj.optJSONArray("disabled_interfaces").toStringList(),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseDevicePromptPreview(rawJson: String): DevicePromptPreview {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val apiLevel = if (obj.has("api_level") && !obj.isNull("api_level")) {
            obj.optInt("api_level")
        } else {
            null
        }
        val jetsam = if (obj.has("jetsam_ceiling_mb") && !obj.isNull("jetsam_ceiling_mb")) {
            obj.optLong("jetsam_ceiling_mb")
        } else {
            null
        }
        return DevicePromptPreview(
            ok = obj.optBoolean("ok", false),
            appId = obj.optNullable("app_id"),
            prompt = obj.optString("prompt", ""),
            deviceId = obj.optString("device_id", ""),
            platform = obj.optString("platform", "android"),
            osType = obj.optString("os_type", "Android"),
            osVersion = obj.optString("os_version", ""),
            apiLevel = apiLevel,
            deviceModel = obj.optString("device_model", ""),
            computeBackend = obj.optNullable("compute_backend")?.trim()?.takeIf { it.isNotEmpty() } ?: "unmeasured",
            socOrPlatform = obj.optNullable("soc_or_platform"),
            jetsamCeilingMb = jetsam,
            readyCount = obj.optInt("ready_count", 0),
            permissionRequiredCount = obj.optInt("permission_required_count", 0),
            unavailableCount = obj.optInt("unavailable_count", 0),
            disabledByUserCount = obj.optInt("disabled_by_user_count", 0),
            restrictedByAirgapCount = obj.optInt("restricted_by_airgap_count", 0),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceInfo(obj: JSONObject?): WorkspaceInfo? {
        if (obj == null) return null
        val id = obj.optString("workspace_id", "")
        if (id.isBlank()) return null
        val branches = obj.optJSONArray("branches").toStringList().ifEmpty {
            listOf(obj.optString("active_branch", "main"))
        }
        return WorkspaceInfo(
            workspaceId = id,
            description = obj.optString("description", ""),
            isActive = obj.optBoolean("is_active", false),
            activeBranch = obj.optString("active_branch", "main"),
            headCommit = obj.optNullable("head_commit"),
            branches = branches,
            fileCount = obj.optInt("file_count", 0),
            dirty = obj.optBoolean("dirty", false),
            linkedAppIds = obj.optJSONArray("linked_app_ids").toStringList(),
            createdAtUnix = obj.optLong("created_at_unix", 0L),
            updatedAtUnix = obj.optLong("updated_at_unix", 0L)
        )
    }

    fun parseWorkspaceMutationResult(rawJson: String): WorkspaceMutationResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return WorkspaceMutationResult(
            ok = obj.optBoolean("ok", false),
            activeWorkspaceId = obj.optNullable("active_workspace_id"),
            workspace = parseWorkspaceInfo(obj.optJSONObject("workspace")),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceListReport(rawJson: String): WorkspaceListReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val arr = obj.optJSONArray("workspaces") ?: JSONArray()
        val workspaces = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                parseWorkspaceInfo(arr.optJSONObject(i))?.let { add(it) }
            }
        }
        return WorkspaceListReport(
            ok = obj.optBoolean("ok", false),
            activeWorkspaceId = obj.optNullable("active_workspace_id"),
            workspaces = workspaces,
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    private fun parseWorkspaceFileEntry(obj: JSONObject): WorkspaceFileEntry {
        val relPath = obj.optNullable("rel_path") ?: obj.optString("path", "")
        return WorkspaceFileEntry(
            relPath = relPath,
            path = obj.optNullable("path") ?: relPath,
            sha256 = obj.optString("sha256", ""),
            sizeBytes = obj.optLong("size_bytes", 0L),
            updatedAtUnix = obj.optLong("updated_at_unix", 0L)
        )
    }

    fun parseWorkspaceFileListReport(rawJson: String): WorkspaceFileListReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val arr = obj.optJSONArray("files") ?: JSONArray()
        val files = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                arr.optJSONObject(i)?.let { add(parseWorkspaceFileEntry(it)) }
            }
        }
        return WorkspaceFileListReport(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            files = files,
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceFileWriteResult(rawJson: String): WorkspaceFileWriteResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        return WorkspaceFileWriteResult(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            file = obj.optJSONObject("file")?.let { parseWorkspaceFileEntry(it) },
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceFileContent(rawJson: String): WorkspaceFileContent {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val relPath = obj.optNullable("rel_path") ?: obj.optString("path", "")
        val content = if (obj.has("content_utf8") && !obj.isNull("content_utf8")) {
            obj.optString("content_utf8", "")
        } else {
            obj.optString("content", "")
        }
        return WorkspaceFileContent(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            relPath = relPath,
            path = obj.optNullable("path") ?: relPath,
            contentUtf8 = content,
            sha256 = obj.optString("sha256", ""),
            sizeBytes = obj.optLong("size_bytes", 0L),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceCommitResult(rawJson: String): WorkspaceCommitResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val hash = obj.optNullable("commit_hash") ?: obj.optString("commit_id", "")
        val parent = obj.optNullable("parent") ?: obj.optNullable("parent_commit_id")
        return WorkspaceCommitResult(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            commitHash = hash,
            parent = parent,
            branch = obj.optString("branch", "main"),
            fileCount = obj.optInt("file_count", 0),
            microAppCheckpointCount = obj.optInt("micro_app_checkpoint_count", 0),
            message = obj.optString("message", ""),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error"),
            pqSigned = obj.optBoolean("pq_signed", obj.optBoolean("pqSigned", false)),
            pqAlg = obj.optNullable("pq_alg") ?: obj.optNullable("pqAlg"),
            pqSignerFingerprintHex = obj.optNullable("pq_signer_fingerprint_hex")
                ?: obj.optNullable("pqSignerFingerprintHex")
        )
    }

    fun parseWorkspaceLogReport(rawJson: String): WorkspaceLogReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val arr = obj.optJSONArray("commits") ?: JSONArray()
        val commits = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val id = item.optNullable("commit_id") ?: item.optString("commit_hash", "")
                val parent = item.optNullable("parent_commit_id") ?: item.optNullable("parent")
                add(
                    WorkspaceCommitEntry(
                        commitId = id,
                        parentCommitId = parent,
                        branch = item.optString("branch", "main"),
                        sequence = item.optLong("sequence", 0L),
                        message = item.optString("message", ""),
                        fileCount = item.optInt("file_count", 0),
                        checkpointedApps = item.optInt("checkpointed_apps", 0),
                        createdAtUnix = item.optLong("created_at_unix", 0L),
                        pqSigned = item.optBoolean("pq_signed", item.optBoolean("pqSigned", false)),
                        pqAlg = item.optNullable("pq_alg") ?: item.optNullable("pqAlg"),
                        pqSignerFingerprintHex = item.optNullable("pq_signer_fingerprint_hex")
                            ?: item.optNullable("pqSignerFingerprintHex")
                    )
                )
            }
        }
        return WorkspaceLogReport(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            branch = obj.optString("branch", "main"),
            commits = commits,
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceBranchResult(rawJson: String): WorkspaceBranchResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val parsedOpGen = obj.optLong("op_generation", obj.optLong("opGeneration", 0L)).coerceAtLeast(0L)
        return WorkspaceBranchResult(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            branch = obj.optString("branch", "main"),
            headCommit = obj.optNullable("head_commit"),
            fileCount = obj.optInt("file_count", 0),
            workspace = parseWorkspaceInfo(obj.optJSONObject("workspace")),
            opGeneration = parsedOpGen,
            recoveryPending = obj.optBoolean("recovery_pending", obj.optBoolean("recoveryPending", false)),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceRollbackResult(rawJson: String): WorkspaceRollbackResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val headCommit = obj.optNullable("head_commit") ?: obj.optNullable("restored_commit_hash")
        val parsedOpGen = obj.optLong("op_generation", obj.optLong("opGeneration", 0L)).coerceAtLeast(0L)
        return WorkspaceRollbackResult(
            ok = obj.optBoolean("ok", false),
            workspaceId = obj.optString("workspace_id", ""),
            branch = obj.optString("branch", "main"),
            headCommit = headCommit,
            fileCount = obj.optInt("file_count", 0),
            restoredAppCount = obj.optInt("restored_app_count", 0),
            opGeneration = parsedOpGen,
            recoveryPending = obj.optBoolean("recovery_pending", obj.optBoolean("recoveryPending", false)),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseWorkspaceRollbackRecoveryResult(rawJson: String): WorkspaceRollbackRecoveryResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val parsedOpGen = obj.optLong("op_generation", obj.optLong("opGeneration", 0L)).coerceAtLeast(0L)
        return WorkspaceRollbackRecoveryResult(
            ok = obj.optBoolean("ok", false),
            recoveredWorkspaces = obj.optInt("recovered_workspaces", 0),
            recoveryPending = obj.optBoolean("recovery_pending", obj.optBoolean("recoveryPending", false)),
            opGeneration = parsedOpGen,
            pendingChainSnapshots = obj.optJSONArray("pending_chain_snapshots").toStringList(),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            errorCode = obj.optNullable("error_code"),
            error = obj.optNullable("error")
        )
    }

    fun parseModelCompatibilityReport(rawJson: String): ModelCompatibilityReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val dm = obj.optJSONObject("device_metrics") ?: JSONObject()
        val availRam = if (dm.has("available_ram_mb") && !dm.isNull("available_ram_mb")) {
            dm.optLong("available_ram_mb")
        } else {
            null
        }
        val jetsam = if (dm.has("jetsam_ceiling_mb") && !dm.isNull("jetsam_ceiling_mb")) {
            dm.optLong("jetsam_ceiling_mb")
        } else {
            null
        }
        val metrics = DeviceCompatibilityMetrics(
            platform = dm.optString("platform", "android"),
            totalRamMb = dm.optLong("total_ram_mb", 0L),
            availableRamMb = availRam,
            jetsamCeilingMb = jetsam,
            freeStorageMb = dm.optLong("free_storage_mb", 0L),
            soc = dm.optNullable("soc"),
            accelerators = dm.optJSONArray("accelerators").toStringList(),
            thermalState = dm.optString("thermal_state", "nominal"),
            medgemmaResidencyTier = MedGemmaResidencyTier.fromWire(dm.optNullable("medgemma_residency_tier"))
        )
        val arr = obj.optJSONArray("models") ?: JSONArray()
        val models = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                add(
                    ModelCompatibilityEntry(
                        modelId = item.optString("model_id", ""),
                        filename = item.optString("filename", ""),
                        tier = item.optString("tier", ""),
                        sizeBytes = item.optLong("size_bytes", 0L),
                        estimatedRamMb = item.optLong("estimated_ram_mb", 0L),
                        storageRequiredMb = item.optLong("storage_required_mb", 0L),
                        status = ModelCompatibilityStatus.fromWire(item.optNullable("status")),
                        reasons = item.optJSONArray("reasons").toStringList(),
                        cachedOnDisk = item.optBoolean("cached_on_disk", false),
                        sha256Verified = item.optBoolean("sha256_verified", false)
                    )
                )
            }
        }
        return ModelCompatibilityReport(
            ok = obj.optBoolean("ok", false),
            deviceMetrics = metrics,
            models = models,
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L),
            error = obj.optNullable("error")
        )
    }

    fun parseClinicalModelRoutingResult(obj: JSONObject): ClinicalModelRoutingResult {
        return ClinicalModelRoutingResult(
            ok = obj.optBoolean("ok", true),
            modelTier = obj.optString("model_tier", obj.optString("selected_tier", "4gb_fallback")),
            selectedTier = obj.optString("selected_tier", obj.optString("model_tier", "4gb_fallback")),
            tierClass = obj.optString("tier_class", "4gb_fallback"),
            selectedModelId = obj.optString("selected_model_id", ""),
            selectedFilename = obj.optString("selected_filename", ""),
            selectedQuant = obj.optString("selected_quant", ""),
            fallbackTo4gbTier = obj.optBoolean("fallback_to_4gb_tier", true),
            medgemmaE4bSupported = obj.optBoolean("medgemma_e4b_supported", false),
            medgemmaResidencyTier = MedGemmaResidencyTier.fromWire(obj.optNullable("medgemma_residency_tier")),
            requiresSingleResidentSwap = obj.optBoolean("requires_single_resident_swap", false),
            allowMultimodalEncoders = obj.optBoolean("allow_multimodal_encoders", false),
            multimodalSupported = obj.optBoolean("multimodal_supported", false),
            mmprojFilename = obj.optNullable("mmproj_filename"),
            recommendedContext = obj.optInt("recommended_context", 2048),
            kvPrecision = obj.optString("kv_precision", "TurboQuantK3V2"),
            reason = obj.optString("reason", ""),
            haiDefDisclaimer = obj.optString("hai_def_disclaimer", ""),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", obj.optLong("egress_cloud_bytes", 0L)),
            error = obj.optNullable("error")
        )
    }

    fun parseClinicalModelRoutingResult(rawJson: String): ClinicalModelRoutingResult =
        parseClinicalModelRoutingResult(SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson))

    fun parseMedicalTemplateListReport(rawJson: String): MedicalTemplateListReport {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val arr = obj.optJSONArray("templates") ?: JSONArray()
        val templates = buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val hal = item.optJSONObject("hal_firewall") ?: JSONObject()
                val ttl = if (item.has("default_burn_ttl_seconds") && !item.isNull("default_burn_ttl_seconds")) {
                    item.optLong("default_burn_ttl_seconds")
                } else {
                    null
                }
                val routingObj = item.optJSONObject("effective_model_tier")
                add(
                    MedicalTemplateEntry(
                        templateId = item.optString("template_id", ""),
                        appId = item.optString("app_id", ""),
                        title = item.optString("title", ""),
                        description = item.optString("description", ""),
                        baseRamTier = item.optString("base_ram_tier", "4gb"),
                        preferredModelTier = item.optString("preferred_model_tier", "tier2_builder_1gb"),
                        layoutTemplate = item.optString("layout_template", "focus_stage"),
                        layoutLock = item.optBoolean("layout_lock", false),
                        toddlerOrbLock = item.optBoolean("toddler_orb_lock", false),
                        ephemeralBurnSupported = item.optBoolean("ephemeral_burn_supported", false),
                        defaultBurnTtlSeconds = ttl,
                        webviewBlocked = hal.optBoolean("webview_blocked", true),
                        qrUrlLaunchBlocked = hal.optBoolean("qr_url_launch_blocked", true),
                        smsBlocked = hal.optBoolean("sms_blocked", false),
                        telDialerBlocked = hal.optBoolean("tel_dialer_blocked", false),
                        blockedCapabilities = item.optJSONArray("blocked_capabilities").toStringList(),
                        requiredPeripherals = item.optJSONArray("required_peripherals").toStringList(),
                        deterministicMathEngine = item.optNullable("deterministic_math_engine"),
                        haiDefDisclaimer = item.optString("hai_def_disclaimer", ""),
                        installedInVault = item.optBoolean("installed_in_vault", false),
                        effectiveModelTier = routingObj?.let { parseClinicalModelRoutingResult(it) }
                    )
                )
            }
        }
        return MedicalTemplateListReport(
            ok = obj.optBoolean("ok", false),
            templates = templates,
            haiDefDisclaimer = obj.optString("hai_def_disclaimer", ""),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", obj.optLong("egress_cloud_bytes", 0L)),
            error = obj.optNullable("error")
        )
    }

    fun parseClinicalMathResult(rawJson: String): ClinicalMathResult {
        val obj = SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(rawJson)
        val resultObj = obj.optJSONObject("result")
        val rangeArr = obj.optJSONArray("reference_range_mg")
        val rangePair = if (rangeArr != null && rangeArr.length() >= 2) {
            rangeArr.optDouble(0) to rangeArr.optDouble(1)
        } else {
            null
        }
        val summary = resultObj?.optNullable("summary")
            ?: obj.optNullable("summary")
            ?: obj.optNullable("reason")
            ?: obj.optNullable("verdict")
            ?: ""
        val intervalMin = if (obj.has("interval_min") && !obj.isNull("interval_min")) {
            obj.optLong("interval_min")
        } else {
            null
        }
        val reqSpacing = if (obj.has("required_spacing_min") && !obj.isNull("required_spacing_min")) {
            obj.optLong("required_spacing_min")
        } else {
            null
        }
        val normVal = if (obj.has("normalized_value") && !obj.isNull("normalized_value")) {
            obj.optDouble("normalized_value")
        } else {
            null
        }
        val postBurnKv = if (obj.has("post_burn_kv_tokens") && !obj.isNull("post_burn_kv_tokens")) {
            obj.optInt("post_burn_kv_tokens")
        } else {
            null
        }
        return ClinicalMathResult(
            ok = obj.optBoolean("ok", false),
            op = obj.optString("op", ""),
            kind = obj.optString("kind", ""),
            deterministicCompiledMath = obj.optBoolean("deterministic_compiled_math", true),
            educationalOnly = obj.optBoolean("educational_only", true),
            summary = summary,
            locked = obj.optBoolean("locked", false),
            lockoutRemainingMin = obj.optLong("lockout_remaining_min", 0L),
            referenceRangeMg = rangePair,
            intervalMin = intervalMin,
            blockingMed = obj.optNullable("blocking_med"),
            requiredSpacingMin = reqSpacing,
            normalizedValue = normVal,
            normalizedUnit = obj.optNullable("normalized_unit") ?: obj.optNullable("unit"),
            verdict = obj.optNullable("verdict"),
            guidance = obj.optJSONArray("guidance").toStringList(),
            halFirewallStatus = obj.optNullable("hal_firewall_status"),
            burned = obj.optBoolean("burned", false),
            kvZeroized = obj.optBoolean("kv_zeroized", false),
            postBurnKvTokens = postBurnKv,
            haiDefDisclaimer = obj.optString("hai_def_disclaimer", ""),
            errorCode = obj.optNullable("error_code"),
            error = obj.optNullable("error"),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", obj.optLong("egress_cloud_bytes", 0L)),
            rawJson = rawJson
        )
    }

    private fun JSONObject.optNullable(key: String): String? {
        if (!has(key) || isNull(key)) return null
        val raw = optString(key, "")
        return raw.takeIf { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }
    }

    private fun JSONArray?.toStringList(): List<String> {
        if (this == null) return emptyList()
        return buildList(length()) {
            for (i in 0 until length()) {
                val raw = optString(i, "")
                if (raw.isNotEmpty() && !raw.equals("null", ignoreCase = true)) {
                    add(raw)
                }
            }
        }
    }
}
