import CSelfwareMobileABI
import Darwin
import Foundation

// MARK: - P1-2: Full 146-Symbol C99 FFI Parity Extension (28 Remaining `sw_mobile_*` Exports)

/// Retains and dynamically resolves (`dlsym` + static `@convention(c)` archive retention) all 28
/// previously unbound `sw_mobile_*` C99 functions from `c_selfware_mobile.h`, completing 146/146
/// full C-ABI coverage on `SelfwareSubstrateClient` (`SelfwareCoreClient`).
///
/// Matches `SelfwareDynamicFfiSymbols` in `SelfwareCore.swift` while keeping the original 9-symbol
/// `SelfwareDynamicFfiSymbols.probedSymbolNames()` / `retainLinkedCAbiSymbols()` table invariant
/// for existing `ControlPlaneP0P1SecurityTests`.
public extension SelfwareDynamicFfiSymbols {
    /// `@convention(c)` signature for `char *sw_mobile_*(SwMobileHandle *handle, const char *json_utf8)`.
    typealias HandleJsonToCStringFn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?

    /// `@convention(c)` signature for `char *sw_mobile_*(const char *json_or_arg_utf8)`.
    typealias StatelessJsonToCStringFn = @convention(c) (
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?

    // MARK: 1. Workspace ZIP & Sovereign VFS (3 exports)
    private static let linkedPackageWorkspaceZipJsonFn: HandleJsonToCStringFn =
        sw_mobile_package_workspace_zip_json
    private static let linkedInspectWorkspaceZipJsonFn: StatelessJsonToCStringFn =
        sw_mobile_inspect_workspace_zip_json
    private static let linkedVfsRetrieveAndVerifyJsonFn: HandleJsonToCStringFn =
        sw_mobile_vfs_retrieve_and_verify_json

    // MARK: 2. Live UI Sculptor, 100 Archetypes & Stage 1-3 UI Validation Oracle (6 exports)
    private static let linkedAuditLayoutGuidelinesJsonFn: StatelessJsonToCStringFn =
        sw_mobile_audit_layout_guidelines_json
    private static let linkedListAppArchetypesJsonFn: StatelessJsonToCStringFn =
        sw_mobile_list_app_archetypes_json
    private static let linkedRecallAppArchetypeJsonFn: HandleJsonToCStringFn =
        sw_mobile_recall_app_archetype_json
    private static let linkedSculptUiSurfaceJsonFn: HandleJsonToCStringFn =
        sw_mobile_sculpt_ui_surface_json
    private static let linkedApplyOneClickSuggestionJsonFn: HandleJsonToCStringFn =
        sw_mobile_apply_one_click_suggestion_json
    private static let linkedValidateUiOracleJsonFn: StatelessJsonToCStringFn =
        sw_mobile_validate_ui_oracle_json

    // MARK: 3. 4-File Sovereign Markdown Context & Bubble-Safe Blueprint Export (2 exports)
    private static let linkedMarkdownContextRoundtripJsonFn: StatelessJsonToCStringFn =
        sw_mobile_markdown_context_roundtrip_json
    private static let linkedExportSanitizedBlueprintJsonFn: StatelessJsonToCStringFn =
        sw_mobile_export_sanitized_blueprint_json

    // MARK: 4. Frontier Top-5, Wave-5 Sensory Micro-Apps & SWPQP1 Multi-QR Verifier (11 exports)
    private static let linkedBleComovementScoreJsonFn: StatelessJsonToCStringFn =
        sw_mobile_ble_comovement_score_json
    private static let linkedReadonlyNfcCheckpointJsonFn: StatelessJsonToCStringFn =
        sw_mobile_readonly_nfc_checkpoint_json
    private static let linkedRollingShutterPwmJsonFn: StatelessJsonToCStringFn =
        sw_mobile_rolling_shutter_pwm_json
    private static let linkedLowRamSurvivalPlanJsonFn: StatelessJsonToCStringFn =
        sw_mobile_low_ram_survival_plan_json
    private static let linkedAcousticPomodoroMaskerJsonFn: StatelessJsonToCStringFn =
        sw_mobile_acoustic_pomodoro_masker_json
    private static let linkedSwpqp1QrRoundtripVerifyJsonFn: StatelessJsonToCStringFn =
        sw_mobile_swpqp1_qr_roundtrip_verify_json
    private static let linkedDarkPatternRoachtelShieldJsonFn: StatelessJsonToCStringFn =
        sw_mobile_dark_pattern_roachtel_shield_json
    private static let linkedUltrasonic48KhzBeaconShieldJsonFn: StatelessJsonToCStringFn =
        sw_mobile_ultrasonic_48khz_beacon_shield_json
    private static let linkedBaroMainsStormOutageKitJsonFn: StatelessJsonToCStringFn =
        sw_mobile_baro_mains_storm_outage_kit_json
    private static let linkedNonNfcTabletQrCareCheckinJsonFn: StatelessJsonToCStringFn =
        sw_mobile_non_nfc_tablet_qr_care_checkin_json
    private static let linkedImuMagBearingInspectorJsonFn: StatelessJsonToCStringFn =
        sw_mobile_imu_mag_bearing_inspector_json

    // MARK: 5. Endpoint Enablement, Local Stack Spawner, OpenRouter ZDR & Routing Matrix (6 exports)
    private static let linkedDiscoverAndProbeEndpointsJsonFn: StatelessJsonToCStringFn =
        sw_mobile_discover_and_probe_endpoints_json
    private static let linkedSpawnLocalInferenceStackJsonFn: StatelessJsonToCStringFn =
        sw_mobile_spawn_local_inference_stack_json
    private static let linkedConnectOpenRouterCatalogJsonFn: StatelessJsonToCStringFn =
        sw_mobile_connect_openrouter_catalog_json
    private static let linkedConfigureAndRegisterEndpointJsonFn: StatelessJsonToCStringFn =
        sw_mobile_configure_and_register_endpoint_json
    private static let linkedBindWorkloadRoutingMatrixJsonFn: StatelessJsonToCStringFn =
        sw_mobile_bind_workload_routing_matrix_json
    private static let linkedVerifyEndpointDoctorAndFailoverJsonFn: StatelessJsonToCStringFn =
        sw_mobile_verify_endpoint_doctor_and_failover_json

    /// Static symbol-reference retention table force-linking all 28 Wave-20 bound `sw_mobile_*` exports
    /// so `ld64` / `-dead_strip` never strips any export from `libselfware_mobile.a`.
    static let retainedWave20SymbolTable: [String: UnsafeRawPointer] = [
        "sw_mobile_package_workspace_zip_json": unsafeBitCast(linkedPackageWorkspaceZipJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_inspect_workspace_zip_json": unsafeBitCast(linkedInspectWorkspaceZipJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_vfs_retrieve_and_verify_json": unsafeBitCast(linkedVfsRetrieveAndVerifyJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_audit_layout_guidelines_json": unsafeBitCast(linkedAuditLayoutGuidelinesJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_list_app_archetypes_json": unsafeBitCast(linkedListAppArchetypesJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_recall_app_archetype_json": unsafeBitCast(linkedRecallAppArchetypeJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_sculpt_ui_surface_json": unsafeBitCast(linkedSculptUiSurfaceJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_apply_one_click_suggestion_json": unsafeBitCast(linkedApplyOneClickSuggestionJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_validate_ui_oracle_json": unsafeBitCast(linkedValidateUiOracleJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_markdown_context_roundtrip_json": unsafeBitCast(linkedMarkdownContextRoundtripJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_export_sanitized_blueprint_json": unsafeBitCast(linkedExportSanitizedBlueprintJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_ble_comovement_score_json": unsafeBitCast(linkedBleComovementScoreJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_readonly_nfc_checkpoint_json": unsafeBitCast(linkedReadonlyNfcCheckpointJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_rolling_shutter_pwm_json": unsafeBitCast(linkedRollingShutterPwmJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_low_ram_survival_plan_json": unsafeBitCast(linkedLowRamSurvivalPlanJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_acoustic_pomodoro_masker_json": unsafeBitCast(linkedAcousticPomodoroMaskerJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_swpqp1_qr_roundtrip_verify_json": unsafeBitCast(linkedSwpqp1QrRoundtripVerifyJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_dark_pattern_roachtel_shield_json": unsafeBitCast(linkedDarkPatternRoachtelShieldJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_ultrasonic_48khz_beacon_shield_json": unsafeBitCast(linkedUltrasonic48KhzBeaconShieldJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_baro_mains_storm_outage_kit_json": unsafeBitCast(linkedBaroMainsStormOutageKitJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_non_nfc_tablet_qr_care_checkin_json": unsafeBitCast(linkedNonNfcTabletQrCareCheckinJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_imu_mag_bearing_inspector_json": unsafeBitCast(linkedImuMagBearingInspectorJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_discover_and_probe_endpoints_json": unsafeBitCast(linkedDiscoverAndProbeEndpointsJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_spawn_local_inference_stack_json": unsafeBitCast(linkedSpawnLocalInferenceStackJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_connect_openrouter_catalog_json": unsafeBitCast(linkedConnectOpenRouterCatalogJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_configure_and_register_endpoint_json": unsafeBitCast(linkedConfigureAndRegisterEndpointJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_bind_workload_routing_matrix_json": unsafeBitCast(linkedBindWorkloadRoutingMatrixJsonFn, to: UnsafeRawPointer.self),
        "sw_mobile_verify_endpoint_doctor_and_failover_json": unsafeBitCast(linkedVerifyEndpointDoctorAndFailoverJsonFn, to: UnsafeRawPointer.self),
    ]

    @inline(never)
    @discardableResult
    static func retainWave20CAbiSymbols() -> Int {
        var xorAccumulator: UInt = 0
        for (_, ptr) in retainedWave20SymbolTable {
            xorAccumulator ^= UInt(bitPattern: ptr)
        }
        return xorAccumulator == 0 ? 0 : retainedWave20SymbolTable.count
    }

    private static func resolveHandleJsonFn(
        _ name: String,
        fallback: HandleJsonToCStringFn
    ) -> HandleJsonToCStringFn {
        _ = retainWave20CAbiSymbols()
        if let sym = lookupSymbol(name) {
            return unsafeBitCast(sym, to: HandleJsonToCStringFn.self)
        }
        return fallback
    }

    private static func resolveStatelessJsonFn(
        _ name: String,
        fallback: StatelessJsonToCStringFn
    ) -> StatelessJsonToCStringFn {
        _ = retainWave20CAbiSymbols()
        if let sym = lookupSymbol(name) {
            return unsafeBitCast(sym, to: StatelessJsonToCStringFn.self)
        }
        return fallback
    }

    // MARK: Dynamically Resolved Entrypoints (with Static C-ABI Fallback)

    static let packageWorkspaceZipJson: HandleJsonToCStringFn = resolveHandleJsonFn(
        "sw_mobile_package_workspace_zip_json",
        fallback: linkedPackageWorkspaceZipJsonFn
    )
    static let inspectWorkspaceZipJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_inspect_workspace_zip_json",
        fallback: linkedInspectWorkspaceZipJsonFn
    )
    static let vfsRetrieveAndVerifyJson: HandleJsonToCStringFn = resolveHandleJsonFn(
        "sw_mobile_vfs_retrieve_and_verify_json",
        fallback: linkedVfsRetrieveAndVerifyJsonFn
    )
    static let auditLayoutGuidelinesJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_audit_layout_guidelines_json",
        fallback: linkedAuditLayoutGuidelinesJsonFn
    )
    static let listAppArchetypesJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_list_app_archetypes_json",
        fallback: linkedListAppArchetypesJsonFn
    )
    static let recallAppArchetypeJson: HandleJsonToCStringFn = resolveHandleJsonFn(
        "sw_mobile_recall_app_archetype_json",
        fallback: linkedRecallAppArchetypeJsonFn
    )
    static let sculptUiSurfaceJson: HandleJsonToCStringFn = resolveHandleJsonFn(
        "sw_mobile_sculpt_ui_surface_json",
        fallback: linkedSculptUiSurfaceJsonFn
    )
    static let applyOneClickSuggestionJson: HandleJsonToCStringFn = resolveHandleJsonFn(
        "sw_mobile_apply_one_click_suggestion_json",
        fallback: linkedApplyOneClickSuggestionJsonFn
    )
    static let validateUiOracleJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_validate_ui_oracle_json",
        fallback: linkedValidateUiOracleJsonFn
    )
    static let markdownContextRoundtripJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_markdown_context_roundtrip_json",
        fallback: linkedMarkdownContextRoundtripJsonFn
    )
    static let exportSanitizedBlueprintJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_export_sanitized_blueprint_json",
        fallback: linkedExportSanitizedBlueprintJsonFn
    )
    static let bleComovementScoreJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_ble_comovement_score_json",
        fallback: linkedBleComovementScoreJsonFn
    )
    static let readonlyNfcCheckpointJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_readonly_nfc_checkpoint_json",
        fallback: linkedReadonlyNfcCheckpointJsonFn
    )
    static let rollingShutterPwmJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_rolling_shutter_pwm_json",
        fallback: linkedRollingShutterPwmJsonFn
    )
    static let lowRamSurvivalPlanJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_low_ram_survival_plan_json",
        fallback: linkedLowRamSurvivalPlanJsonFn
    )
    static let acousticPomodoroMaskerJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_acoustic_pomodoro_masker_json",
        fallback: linkedAcousticPomodoroMaskerJsonFn
    )
    static let swpqp1QrRoundtripVerifyJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_swpqp1_qr_roundtrip_verify_json",
        fallback: linkedSwpqp1QrRoundtripVerifyJsonFn
    )
    static let darkPatternRoachtelShieldJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_dark_pattern_roachtel_shield_json",
        fallback: linkedDarkPatternRoachtelShieldJsonFn
    )
    static let ultrasonic48KhzBeaconShieldJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_ultrasonic_48khz_beacon_shield_json",
        fallback: linkedUltrasonic48KhzBeaconShieldJsonFn
    )
    static let baroMainsStormOutageKitJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_baro_mains_storm_outage_kit_json",
        fallback: linkedBaroMainsStormOutageKitJsonFn
    )
    static let nonNfcTabletQrCareCheckinJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_non_nfc_tablet_qr_care_checkin_json",
        fallback: linkedNonNfcTabletQrCareCheckinJsonFn
    )
    static let imuMagBearingInspectorJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_imu_mag_bearing_inspector_json",
        fallback: linkedImuMagBearingInspectorJsonFn
    )
    static let discoverAndProbeEndpointsJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_discover_and_probe_endpoints_json",
        fallback: linkedDiscoverAndProbeEndpointsJsonFn
    )
    static let spawnLocalInferenceStackJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_spawn_local_inference_stack_json",
        fallback: linkedSpawnLocalInferenceStackJsonFn
    )
    static let connectOpenRouterCatalogJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_connect_openrouter_catalog_json",
        fallback: linkedConnectOpenRouterCatalogJsonFn
    )
    static let configureAndRegisterEndpointJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_configure_and_register_endpoint_json",
        fallback: linkedConfigureAndRegisterEndpointJsonFn
    )
    static let bindWorkloadRoutingMatrixJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_bind_workload_routing_matrix_json",
        fallback: linkedBindWorkloadRoutingMatrixJsonFn
    )
    static let verifyEndpointDoctorAndFailoverJson: StatelessJsonToCStringFn = resolveStatelessJsonFn(
        "sw_mobile_verify_endpoint_doctor_and_failover_json",
        fallback: linkedVerifyEndpointDoctorAndFailoverJsonFn
    )

    /// Reports resolution status across all 28 Wave-20 newly bound `sw_mobile_*` C99 exports (`P1-2`).
    static func probedWave20SymbolNames() -> [String: Bool] {
        _ = retainWave20CAbiSymbols()
        var out: [String: Bool] = [:]
        out.reserveCapacity(retainedWave20SymbolTable.count)
        for name in retainedWave20SymbolTable.keys {
            out[name] = (lookupSymbol(name) != nil) || (retainedWave20SymbolTable[name] != nil)
        }
        return out
    }

    /// Returns `true` iff all 28 Wave-20 `sw_mobile_*` C99 symbols are retained and resolved (`146/146` parity).
    static func verifyAllWave20SymbolsResolved() -> Bool {
        let retainedCount = retainWave20CAbiSymbols()
        let probed = probedWave20SymbolNames()
        return retainedCount == 28
            && probed.count == 28
            && probed.values.allSatisfy { $0 }
    }
}

// MARK: - SelfwareSubstrateClient (`SelfwareCoreClient`) Public Bindings for All 28 Remaining Exports

public extension SelfwareSubstrateClient {

    // MARK: Internal Helpers

    private static func callStatelessJson(
        _ operation: String,
        argument: String?,
        checkOk: Bool,
        fn: SelfwareDynamicFfiSymbols.StatelessJsonToCStringFn
    ) throws -> String {
        let raw = try invokeStatelessStringOperation(operation) {
            if let argument {
                return argument.withCString { ptr in fn(ptr) }
            }
            return fn(nil)
        }
        if checkOk {
            try checkStatelessFfiError(raw)
        }
        return raw
    }

    private static func callNullHandleJson(
        _ operation: String,
        requestJson: String,
        checkOk: Bool,
        fn: SelfwareDynamicFfiSymbols.HandleJsonToCStringFn
    ) throws -> String {
        let raw = try invokeStatelessStringOperation(operation) {
            requestJson.withCString { ptr in fn(nil, ptr) }
        }
        if checkOk {
            try checkStatelessFfiError(raw)
        }
        return raw
    }

    private func callHandleJson(
        _ operation: String,
        requestJson: String,
        ensureActiveVaultForWrite: Bool = false,
        checkOk: Bool,
        fn: SelfwareDynamicFfiSymbols.HandleJsonToCStringFn
    ) throws -> String {
        let raw = try invokeStringOperation(
            operation,
            ensureActiveVaultForWrite: ensureActiveVaultForWrite
        ) { h in
            requestJson.withCString { ptr in fn(h, ptr) }
        }
        if checkOk {
            try checkFfiError(raw)
        }
        return raw
    }

    // =========================================================================
    // 1. Workspace ZIP & Sovereign VFS (`3` C99 exports)
    // =========================================================================

    /// Package a local `WorkspaceScm` workspace into a DLP-scrubbed, `DENIED_PATHS`-excluded,
    /// optionally FIPS 204 `ML-DSA-65` signed `.zip` archive under `<vault_dir>/exports/` (`0 B` egress).
    /// Binds `sw_mobile_package_workspace_zip_json`.
    func packageWorkspaceZipJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callHandleJson(
            "sw_mobile_package_workspace_zip_json",
            requestJson: requestJson,
            ensureActiveVaultForWrite: true,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.packageWorkspaceZipJson
        )
    }

    func packageWorkspaceZipJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try packageWorkspaceZipJson(requestJson, checkOk: checkOk)
    }

    /// Safely inspect a `.zip` workspace archive Central Directory WITHOUT extracting
    /// (zip-bomb, traversal, symlink, executable guard + `ML-DSA-65` manifest verification; `0 B` egress).
    /// Binds `sw_mobile_inspect_workspace_zip_json`.
    static func inspectWorkspaceZipJson(_ zipPath: String, checkOk: Bool = true) throws -> String {
        try callStatelessJson(
            "sw_mobile_inspect_workspace_zip_json",
            argument: zipPath,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.inspectWorkspaceZipJson
        )
    }

    static func inspectWorkspaceZipJson(zipPath: String, checkOk: Bool = true) throws -> String {
        try inspectWorkspaceZipJson(zipPath, checkOk: checkOk)
    }

    func inspectWorkspaceZipJson(_ zipPath: String, checkOk: Bool = true) throws -> String {
        try Self.inspectWorkspaceZipJson(zipPath, checkOk: checkOk)
    }

    func inspectWorkspaceZipJson(zipPath: String, checkOk: Bool = true) throws -> String {
        try Self.inspectWorkspaceZipJson(zipPath, checkOk: checkOk)
    }

    /// Execute Sovereign VFS safe viewer classification (`classify_viewer`), BM25 + exact-field
    /// grounded retrieval (`search_grounded`), or post-generation citation/numeric verification
    /// (`verify_answer`) (`0 B` egress).
    /// Binds `sw_mobile_vfs_retrieve_and_verify_json`.
    func vfsRetrieveAndVerifyJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callHandleJson(
            "sw_mobile_vfs_retrieve_and_verify_json",
            requestJson: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.vfsRetrieveAndVerifyJson
        )
    }

    func vfsRetrieveAndVerifyJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try vfsRetrieveAndVerifyJson(requestJson, checkOk: checkOk)
    }

    // =========================================================================
    // 2. Live UI Sculptor, 100 Archetypes & UI Validation Oracle (`6` C99 exports)
    // =========================================================================

    /// Audit a declarative `MicroAppBundle` or live rendered viewport geometry snapshot against
    /// WCAG 2.1 contrast, Apple HIG (`>= 44pt`), Material 3 (`>= 48dp`), safe areas, non-overlap,
    /// destructive spacing, and text overflow guidelines (`0 B` egress).
    /// Binds `sw_mobile_audit_layout_guidelines_json`.
    static func auditLayoutGuidelinesJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callStatelessJson(
            "sw_mobile_audit_layout_guidelines_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.auditLayoutGuidelinesJson
        )
    }

    static func auditLayoutGuidelinesJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try auditLayoutGuidelinesJson(requestJson, checkOk: checkOk)
    }

    func auditLayoutGuidelinesJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.auditLayoutGuidelinesJson(requestJson, checkOk: checkOk)
    }

    func auditLayoutGuidelinesJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.auditLayoutGuidelinesJson(requestJson, checkOk: checkOk)
    }

    /// List all 100 canonical parametric app archetypes (or filter by one of the 10 families when
    /// `familyFilter` is non-nil/non-empty) with default OKLCH palettes, semantic slots, honest
    /// device capability bindings, and 4 directly executable 1-click next-step chips (`0 B` egress).
    /// Binds `sw_mobile_list_app_archetypes_json`.
    static func listAppArchetypesJson(
        familyFilter: String? = nil,
        checkOk: Bool = true
    ) throws -> String {
        let trimmed = familyFilter?.trimmingCharacters(in: .whitespacesAndNewlines)
        let effective = (trimmed?.isEmpty == false) ? trimmed : nil
        return try callStatelessJson(
            "sw_mobile_list_app_archetypes_json",
            argument: effective,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.listAppArchetypesJson
        )
    }

    func listAppArchetypesJson(
        familyFilter: String? = nil,
        checkOk: Bool = true
    ) throws -> String {
        try Self.listAppArchetypesJson(familyFilter: familyFilter, checkOk: checkOk)
    }

    /// Instantiate one of the 100 canonical parametric app archetypes with OKLCH WCAG-verified
    /// tokens, honest device-specific capability activation/degradation, Stage 1-3 UI oracle report,
    /// and 4 directly executable 1-click next-step suggestions (`0 B` egress).
    /// Binds `sw_mobile_recall_app_archetype_json` (vault-backed on active handle).
    func recallAppArchetypeJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callHandleJson(
            "sw_mobile_recall_app_archetype_json",
            requestJson: requestJson,
            ensureActiveVaultForWrite: true,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.recallAppArchetypeJson
        )
    }

    func recallAppArchetypeJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try recallAppArchetypeJson(requestJson, checkOk: checkOk)
    }

    /// Stateless (`handle == NULL`) recall of one of the 100 canonical parametric app archetypes (`0 B` egress).
    static func recallAppArchetypeStatelessJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callNullHandleJson(
            "sw_mobile_recall_app_archetype_json",
            requestJson: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.recallAppArchetypeJson
        )
    }

    /// Apply live `< 2 ms` deterministic semantic UI sculpting (`sculpt_ui_surface`) or direct
    /// 1-click suggestion execution (`suggestion` / `suggestion_index`: 1..=4) with closed-loop
    /// OKLCH WCAG solving, 1-tap Undo history, and 4 fresh contextual next-step chips (`0 B` egress).
    /// Binds `sw_mobile_sculpt_ui_surface_json`.
    func sculptUiSurfaceJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callHandleJson(
            "sw_mobile_sculpt_ui_surface_json",
            requestJson: requestJson,
            ensureActiveVaultForWrite: true,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.sculptUiSurfaceJson
        )
    }

    func sculptUiSurfaceJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try sculptUiSurfaceJson(requestJson, checkOk: checkOk)
    }

    /// Stateless (`handle == NULL`, inline `"bundle"`) UI surface sculpting (`0 B` egress).
    static func sculptUiSurfaceStatelessJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callNullHandleJson(
            "sw_mobile_sculpt_ui_surface_json",
            requestJson: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.sculptUiSurfaceJson
        )
    }

    /// Execute a pre-compiled 1-click `OneClickNextStepSuggestion` chip in `< 2 ms` with zero LLM
    /// round-trip, returning the updated bundle, WCAG-verified OKLCH tokens, Stage 1-3 UI oracle
    /// report, and 4 fresh follow-up suggestions (`0 B` egress).
    /// Binds `sw_mobile_apply_one_click_suggestion_json`.
    func applyOneClickSuggestionJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callHandleJson(
            "sw_mobile_apply_one_click_suggestion_json",
            requestJson: requestJson,
            ensureActiveVaultForWrite: true,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.applyOneClickSuggestionJson
        )
    }

    func applyOneClickSuggestionJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try applyOneClickSuggestionJson(requestJson, checkOk: checkOk)
    }

    /// Stateless (`handle == NULL`, inline `"bundle"` + `"suggestion"`) 1-click chip execution (`0 B` egress).
    static func applyOneClickSuggestionStatelessJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callNullHandleJson(
            "sw_mobile_apply_one_click_suggestion_json",
            requestJson: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.applyOneClickSuggestionJson
        )
    }

    /// Run the headless 5-viewport Stage 1-3 UI Validation Oracle (schema/security + all 4 WCAG 2.1
    /// themes + all 5 viewports incl. `fontScale=2.0` & RTL) on a `MicroAppBundle` or `archetype_id`
    /// (`0 B` egress).
    /// Binds `sw_mobile_validate_ui_oracle_json`.
    static func validateUiOracleJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callStatelessJson(
            "sw_mobile_validate_ui_oracle_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.validateUiOracleJson
        )
    }

    static func validateUiOracleJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try validateUiOracleJson(requestJson, checkOk: checkOk)
    }

    func validateUiOracleJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.validateUiOracleJson(requestJson, checkOk: checkOk)
    }

    func validateUiOracleJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.validateUiOracleJson(requestJson, checkOk: checkOk)
    }

    // =========================================================================
    // 3. 4-File Sovereign Markdown Context (`2` C99 exports)
    // =========================================================================

    /// Round-trip, verify, taint-partition, and canonicalize 4-File Sovereign Markdown Context
    /// documents (`INTENT.md`, `CANONICAL.md`, `CONTEXT.md`, `EVOLUTION_LOG.md`) and structured
    /// `CanonicalDataRecord` tables (`MC1`-`MC4`, `0 B` egress).
    /// Binds `sw_mobile_markdown_context_roundtrip_json`.
    static func markdownContextRoundtripJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_markdown_context_roundtrip_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.markdownContextRoundtripJson
        )
    }

    static func markdownContextRoundtripJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try markdownContextRoundtripJson(requestJson, checkOk: checkOk)
    }

    func markdownContextRoundtripJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.markdownContextRoundtripJson(requestJson, checkOk: checkOk)
    }

    func markdownContextRoundtripJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.markdownContextRoundtripJson(requestJson, checkOk: checkOk)
    }

    /// Export a Bubble-Safe sanitized blueprint (DLP/PII-scrubbed `INTENT.md` + bijective zero-egress
    /// `CANONICAL.md` + canonicalized demo seed), strictly stripping `CONTEXT.md`, `records.enc`,
    /// `EVOLUTION_LOG.md`, and untrusted OCR blocks (`MC4`, requires `explicit_user_consent: true`,
    /// `0 B` egress).
    /// Binds `sw_mobile_export_sanitized_blueprint_json`.
    static func exportSanitizedBlueprintJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_export_sanitized_blueprint_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.exportSanitizedBlueprintJson
        )
    }

    static func exportSanitizedBlueprintJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try exportSanitizedBlueprintJson(requestJson, checkOk: checkOk)
    }

    func exportSanitizedBlueprintJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.exportSanitizedBlueprintJson(requestJson, checkOk: checkOk)
    }

    func exportSanitizedBlueprintJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.exportSanitizedBlueprintJson(requestJson, checkOk: checkOk)
    }

    // =========================================================================
    // 4. Frontier Top-5, Wave-5 Sensory Micro-Apps & SWPQP1 QR (`11` C99 exports)
    // =========================================================================

    /// Evaluate passive BLE advertisement co-movement persistence (`S = 0.9720`, `tx_requested == true`
    /// fails closed, `<UNTRUSTED_BLE_ADV>` quarantine, `0 B` cloud egress).
    /// Binds `sw_mobile_ble_comovement_score_json`.
    static func bleComovementScoreJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callStatelessJson(
            "sw_mobile_ble_comovement_score_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.bleComovementScoreJson
        )
    }

    static func bleComovementScoreJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try bleComovementScoreJson(requestJson, checkOk: checkOk)
    }

    func bleComovementScoreJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.bleComovementScoreJson(requestJson, checkOk: checkOk)
    }

    func bleComovementScoreJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.bleComovementScoreJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate a strictly read-only NFC / optical-QR eyes-free habit checkpoint (`S = 0.9500`,
    /// `nfc_write_requested == true` fails closed, `<UNTRUSTED_NFC_NDEF>` quarantine, `0 B` cloud egress).
    /// Binds `sw_mobile_readonly_nfc_checkpoint_json`.
    static func readonlyNfcCheckpointJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_readonly_nfc_checkpoint_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.readonlyNfcCheckpointJson
        )
    }

    static func readonlyNfcCheckpointJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try readonlyNfcCheckpointJson(requestJson, checkOk: checkOk)
    }

    func readonlyNfcCheckpointJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.readonlyNfcCheckpointJson(requestJson, checkOk: checkOk)
    }

    func readonlyNfcCheckpointJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.readonlyNfcCheckpointJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate rolling-shutter row-luminance LED/OLED PWM flicker (`100..2400 Hz`) via exact DFT
    /// (`S = 0.9490`, strict Nyquist, IEEE 1789 comfort band, `0 B` persisted frames, `0 B` cloud egress).
    /// Binds `sw_mobile_rolling_shutter_pwm_json`.
    static func rollingShutterPwmJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callStatelessJson(
            "sw_mobile_rolling_shutter_pwm_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.rollingShutterPwmJson
        )
    }

    static func rollingShutterPwmJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try rollingShutterPwmJson(requestJson, checkOk: checkOk)
    }

    func rollingShutterPwmJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.rollingShutterPwmJson(requestJson, checkOk: checkOk)
    }

    func rollingShutterPwmJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.rollingShutterPwmJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate the hardware-honest `dg5`/`dg6` (`700..1799 MiB` available RAM) low-RAM survival plan
    /// (`S = 0.9430`, locks `turboquant_k3v2`, rejects wide KV fail-closed, `0 B` cloud egress).
    /// Binds `sw_mobile_low_ram_survival_plan_json`.
    static func lowRamSurvivalPlanJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try callStatelessJson(
            "sw_mobile_low_ram_survival_plan_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.lowRamSurvivalPlanJson
        )
    }

    static func lowRamSurvivalPlanJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try lowRamSurvivalPlanJson(requestJson, checkOk: checkOk)
    }

    func lowRamSurvivalPlanJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.lowRamSurvivalPlanJson(requestJson, checkOk: checkOk)
    }

    func lowRamSurvivalPlanJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.lowRamSurvivalPlanJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate zero-recording `300..3400 Hz` speech-band vs broadband dBA acoustic focus masking
    /// and forgiving ultradian Pomodoro break nudges (`S = 0.9405`, `persisted_pcm_bytes == 0`, `0 B` egress).
    /// Binds `sw_mobile_acoustic_pomodoro_masker_json`.
    static func acousticPomodoroMaskerJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_acoustic_pomodoro_masker_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.acousticPomodoroMaskerJson
        )
    }

    static func acousticPomodoroMaskerJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try acousticPomodoroMaskerJson(requestJson, checkOk: checkOk)
    }

    func acousticPomodoroMaskerJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.acousticPomodoroMaskerJson(requestJson, checkOk: checkOk)
    }

    func acousticPomodoroMaskerJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.acousticPomodoroMaskerJson(requestJson, checkOk: checkOk)
    }

    /// Encode and/or verify `SWQR1` multi-QR (`8..10` frames) `SWPQP1` post-quantum selective-disclosure
    /// proofs (`ML-DSA-65` + `0x00`/`0x01`/`0x02` salted Merkle) 100% offline (`0 B` network).
    /// Binds `sw_mobile_swpqp1_qr_roundtrip_verify_json`.
    static func swpqp1QrRoundtripVerifyJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_swpqp1_qr_roundtrip_verify_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.swpqp1QrRoundtripVerifyJson
        )
    }

    static func swpqp1QrRoundtripVerifyJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try swpqp1QrRoundtripVerifyJson(requestJson, checkOk: checkOk)
    }

    func swpqp1QrRoundtripVerifyJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.swpqp1QrRoundtripVerifyJson(requestJson, checkOk: checkOk)
    }

    func swpqp1QrRoundtripVerifyJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.swpqp1QrRoundtripVerifyJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate checkout/fine-print OCR inside `<UNTRUSTED_VISION_OCR>` (`tools_disabled: true`) for
    /// dark-pattern auto-renewal/roachtel traps (`#06`, `S = 0.9355`, `0 B` cloud egress).
    /// Binds `sw_mobile_dark_pattern_roachtel_shield_json`.
    static func darkPatternRoachtelShieldJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_dark_pattern_roachtel_shield_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.darkPatternRoachtelShieldJson
        )
    }

    static func darkPatternRoachtelShieldJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try darkPatternRoachtelShieldJson(requestJson, checkOk: checkOk)
    }

    func darkPatternRoachtelShieldJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.darkPatternRoachtelShieldJson(requestJson, checkOk: checkOk)
    }

    func darkPatternRoachtelShieldJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.darkPatternRoachtelShieldJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate `>= 44.1/48 kHz` audio for `18.0..22.0 kHz` cross-device beacons or DolphinAttack
    /// carriers (`16 kHz` fails closed with `UnobservableNyquistNeeds48k`; `#08`, `S = 0.9310`, `0 B` egress).
    /// Binds `sw_mobile_ultrasonic_48khz_beacon_shield_json`.
    static func ultrasonic48KhzBeaconShieldJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_ultrasonic_48khz_beacon_shield_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.ultrasonic48KhzBeaconShieldJson
        )
    }

    static func ultrasonic48KhzBeaconShieldJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try ultrasonic48KhzBeaconShieldJson(requestJson, checkOk: checkOk)
    }

    func ultrasonic48KhzBeaconShieldJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.ultrasonic48KhzBeaconShieldJson(requestJson, checkOk: checkOk)
    }

    func ultrasonic48KhzBeaconShieldJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.ultrasonic48KhzBeaconShieldJson(requestJson, checkOk: checkOk)
    }

    /// Fuse barometric `dP/dt` storm tendency with 3-axis magnetometer `50/60 Hz` AC mains-hum
    /// grid-dropout detection and offline shelter FTS5 query spec (`#09`, `S = 0.9195`, `0 B` egress).
    /// Binds `sw_mobile_baro_mains_storm_outage_kit_json`.
    static func baroMainsStormOutageKitJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_baro_mains_storm_outage_kit_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.baroMainsStormOutageKitJson
        )
    }

    static func baroMainsStormOutageKitJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try baroMainsStormOutageKitJson(requestJson, checkOk: checkOk)
    }

    func baroMainsStormOutageKitJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.baroMainsStormOutageKitJson(requestJson, checkOk: checkOk)
    }

    func baroMainsStormOutageKitJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.baroMainsStormOutageKitJson(requestJson, checkOk: checkOk)
    }

    /// Evaluate a hardware-honest caregiver check-in for non-NFC tablets (`dg1`, `dg4`, `dg5`, `dg10`),
    /// suppressing fake NFC prompts and quarantining `<UNTRUSTED_QR_PAYLOAD>` (`#10`, `S = 0.9190`, `0 B` egress).
    /// Binds `sw_mobile_non_nfc_tablet_qr_care_checkin_json`.
    static func nonNfcTabletQrCareCheckinJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_non_nfc_tablet_qr_care_checkin_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.nonNfcTabletQrCareCheckinJson
        )
    }

    static func nonNfcTabletQrCareCheckinJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try nonNfcTabletQrCareCheckinJson(requestJson, checkOk: checkOk)
    }

    func nonNfcTabletQrCareCheckinJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.nonNfcTabletQrCareCheckinJson(requestJson, checkOk: checkOk)
    }

    func nonNfcTabletQrCareCheckinJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.nonNfcTabletQrCareCheckinJson(requestJson, checkOk: checkOk)
    }

    /// Fuse 3-axis contact IMU crest factor, magnetic `50/60 Hz` line/slip frequency, and `16 kHz`
    /// acoustic FFT bearing harmonic ratio (`#11`, `S = 0.9165`, `0 B` cloud egress).
    /// Binds `sw_mobile_imu_mag_bearing_inspector_json`.
    static func imuMagBearingInspectorJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_imu_mag_bearing_inspector_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.imuMagBearingInspectorJson
        )
    }

    static func imuMagBearingInspectorJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try imuMagBearingInspectorJson(requestJson, checkOk: checkOk)
    }

    func imuMagBearingInspectorJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.imuMagBearingInspectorJson(requestJson, checkOk: checkOk)
    }

    func imuMagBearingInspectorJson(requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.imuMagBearingInspectorJson(requestJson, checkOk: checkOk)
    }

    // =========================================================================
    // 5. Endpoint Enablement, Local Stack & Workload Routing (`6` C99 exports)
    // =========================================================================

    /// Classify candidate endpoints into `SovereignLoopback`, `PrivateLanCompute`,
    /// `HuggingFaceProvider`, or `ExternalCloud`, enforcing `EE1` per-origin API-key isolation
    /// and spoofing/IMDS blocking (`0 B` cloud egress).
    /// Binds `sw_mobile_discover_and_probe_endpoints_json`.
    static func discoverAndProbeEndpointsJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_discover_and_probe_endpoints_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.discoverAndProbeEndpointsJson
        )
    }

    static func discoverAndProbeEndpointsJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try discoverAndProbeEndpointsJson(requestJson, checkOk: checkOk)
    }

    func discoverAndProbeEndpointsJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.discoverAndProbeEndpointsJson(requestJson, checkOk: checkOk)
    }

    func discoverAndProbeEndpointsJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.discoverAndProbeEndpointsJson(requestJson, checkOk: checkOk)
    }

    /// Plan and build a hardware-aware local inference stack command/config enforcing `EE3`:
    /// `127.0.0.1:<port>` loopback bind, RAM budget gate, 4-bit KV, and thermal downshift (`0 B` egress).
    /// Binds `sw_mobile_spawn_local_inference_stack_json`.
    static func spawnLocalInferenceStackJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_spawn_local_inference_stack_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.spawnLocalInferenceStackJson
        )
    }

    static func spawnLocalInferenceStackJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try spawnLocalInferenceStackJson(requestJson, checkOk: checkOk)
    }

    func spawnLocalInferenceStackJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.spawnLocalInferenceStackJson(requestJson, checkOk: checkOk)
    }

    func spawnLocalInferenceStackJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.spawnLocalInferenceStackJson(requestJson, checkOk: checkOk)
    }

    /// Connect and filter the OpenRouter Zero-Data-Retention (`data_collection == "deny"`) catalog,
    /// enforcing `EE2`: fails closed on `airgap_hard_lock` or missing user consent (`0 B` egress).
    /// Binds `sw_mobile_connect_openrouter_catalog_json`.
    static func connectOpenRouterCatalogJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_connect_openrouter_catalog_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.connectOpenRouterCatalogJson
        )
    }

    static func connectOpenRouterCatalogJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try connectOpenRouterCatalogJson(requestJson, checkOk: checkOk)
    }

    func connectOpenRouterCatalogJson(_ requestJson: String, checkOk: Bool = true) throws -> String {
        try Self.connectOpenRouterCatalogJson(requestJson, checkOk: checkOk)
    }

    func connectOpenRouterCatalogJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.connectOpenRouterCatalogJson(requestJson, checkOk: checkOk)
    }

    /// Generate a validated `[models.<alias>]` TOML snippet + vault endpoint profile enforcing `EE4`:
    /// fails closed on any plaintext secret in TOML and emits `swcfg_undo_<hash>` rollback token (`0 B` egress).
    /// Binds `sw_mobile_configure_and_register_endpoint_json`.
    static func configureAndRegisterEndpointJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_configure_and_register_endpoint_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.configureAndRegisterEndpointJson
        )
    }

    static func configureAndRegisterEndpointJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try configureAndRegisterEndpointJson(requestJson, checkOk: checkOk)
    }

    func configureAndRegisterEndpointJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.configureAndRegisterEndpointJson(requestJson, checkOk: checkOk)
    }

    func configureAndRegisterEndpointJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.configureAndRegisterEndpointJson(requestJson, checkOk: checkOk)
    }

    /// Bind verified endpoints across the 7 canonical workload slots (`router_270m`, `mechanical`,
    /// `edit`, `planning`, `synthesis`, `private_vault_l3`, `warden_verify`), enforcing `EE5`:
    /// rejects `ExternalCloud` on `private_vault_l3` or `warden_verify` (`0 B` egress).
    /// Binds `sw_mobile_bind_workload_routing_matrix_json`.
    static func bindWorkloadRoutingMatrixJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_bind_workload_routing_matrix_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.bindWorkloadRoutingMatrixJson
        )
    }

    static func bindWorkloadRoutingMatrixJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try bindWorkloadRoutingMatrixJson(requestJson, checkOk: checkOk)
    }

    func bindWorkloadRoutingMatrixJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.bindWorkloadRoutingMatrixJson(requestJson, checkOk: checkOk)
    }

    func bindWorkloadRoutingMatrixJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.bindWorkloadRoutingMatrixJson(requestJson, checkOk: checkOk)
    }

    /// Validate `llm-doctor` smoke telemetry, verify cycle-free ordered failover chains, and
    /// guarantee non-empty offline loopback termination (`EE6`, `0 B` cloud egress).
    /// Binds `sw_mobile_verify_endpoint_doctor_and_failover_json`.
    static func verifyEndpointDoctorAndFailoverJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try callStatelessJson(
            "sw_mobile_verify_endpoint_doctor_and_failover_json",
            argument: requestJson,
            checkOk: checkOk,
            fn: SelfwareDynamicFfiSymbols.verifyEndpointDoctorAndFailoverJson
        )
    }

    static func verifyEndpointDoctorAndFailoverJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try verifyEndpointDoctorAndFailoverJson(requestJson, checkOk: checkOk)
    }

    func verifyEndpointDoctorAndFailoverJson(
        _ requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.verifyEndpointDoctorAndFailoverJson(requestJson, checkOk: checkOk)
    }

    func verifyEndpointDoctorAndFailoverJson(
        requestJson: String,
        checkOk: Bool = true
    ) throws -> String {
        try Self.verifyEndpointDoctorAndFailoverJson(requestJson, checkOk: checkOk)
    }
}
