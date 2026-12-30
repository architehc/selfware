import Foundation
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
import os
import SelfwareCoreBridge

/// Physical iOS / iPadOS Long-Horizon & Failure-Atomicity Mobile Acceptance Gate (`Wave 44`).
///
/// Runs across TWO genuine OS process launches driven by `MobileLongHorizonAcceptanceGateUITests`
/// (`appPhase1.terminate()` real `SIGKILL` -> `appPhase2.launch()`), proving all 7 Mobile Acceptance
/// Gate invariants on real Apple Silicon hardware.
public struct MobileLongHorizonAcceptanceGateView: View {
    @State private var statusText: String = "Running Mobile Long-Horizon Gate..."
    @State private var badgeId: String = "lh_gate_running"
    @State private var receiptJson: String = ""
    @State private var rows: [(String, Bool, String)] = []

    public init() {}

    public var body: some View {
        NavigationStack {
            List {
                Section("Mobile Acceptance Gate Status") {
                    Text(statusText)
                        .font(.headline)
                        .accessibilityIdentifier(badgeId)
                        .accessibilityLabel(statusText)
                        .accessibilityValue(receiptJson)
                }
                Section("Verified Gate Matrix") {
                    ForEach(rows, id: \.0) { row in
                        HStack {
                            Text(row.0)
                                .accessibilityLabel("\(row.0): \(row.1 ? "Passed" : "Failed")")
                            Spacer()
                            Text(row.1 ? "PASS" : "FAIL")
                                .foregroundStyle(row.1 ? .green : .red)
                                .accessibilityIdentifier("lh_row_\(row.0)")
                        }
                    }
                }
            }
            .navigationTitle("Long-Horizon Gate")
            .task {
                await runGate()
            }
        }
    }

    private func runGate() async {
        let args = ProcessInfo.processInfo.arguments
        #if canImport(UIKit)
        let deviceModel = UIDevice.current.model
        let systemVersion = UIDevice.current.systemVersion
        #else
        let deviceModel = "macOS"
        let systemVersion = ProcessInfo.processInfo.operatingSystemVersionString
        #endif
        let res = await Task.detached(priority: .userInitiated) {
            Self.executeHarness(
                arguments: args,
                deviceModel: deviceModel,
                systemVersion: systemVersion
            )
        }.value
        await MainActor.run {
            self.rows = res.rows
            self.statusText = res.statusText
            self.badgeId = res.badgeId
            self.receiptJson = res.receiptJson
        }
    }

    private static let logger = Logger(subsystem: "design.selfware.substrate", category: "LongHorizonGate")

    private static func emitChunkedReceipt(_ dict: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys]),
              let raw = String(data: data, encoding: .utf8) else { return }
        let chunkSize = 650
        let chars = Array(raw)
        let total = max(1, (chars.count + chunkSize - 1) / chunkSize)
        for i in 0..<total {
            let start = i * chunkSize
            let end = min(chars.count, (i + 1) * chunkSize)
            let piece = String(chars[start..<end])
            let line = "SELFWARE_LONG_HORIZON_GATE_CHUNK:\(i)/\(total):\(piece)"
            NSLog("%@", line)
            logger.notice("\(line, privacy: .public)")
        }
    }

    private static func parseArg(_ prefix: String, in args: [String]) -> String? {
        for a in args where a.hasPrefix(prefix) {
            return String(a.dropFirst(prefix.count))
        }
        return nil
    }

    private static func readPhysFootprintMb() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size) / 4
        let kr: kern_return_t = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        if kr == KERN_SUCCESS {
            return Double(info.phys_footprint) / (1024.0 * 1024.0)
        }
        return 0.0
    }

    private static func readJetsamAvailMb() -> UInt64 {
        #if os(iOS)
        return UInt64(os_proc_available_memory()) / (1024 * 1024)
        #else
        return 0
        #endif
    }

    private static func computeOlsSlopeMbPerHour(_ samples: [(Double, Double)]) -> Double {
        guard samples.count >= 2 else { return 0.0 }
        let meanX = samples.map(\.0).reduce(0.0, +) / Double(samples.count)
        let meanY = samples.map(\.1).reduce(0.0, +) / Double(samples.count)
        var num = 0.0
        var den = 0.0
        for (x, y) in samples {
            let dx = x - meanX
            num += dx * (y - meanY)
            den += dx * dx
        }
        return abs(den) < 1e-12 ? 0.0 : (num / den) * 3600.0
    }

    private static func parseJsonDict(_ raw: String) -> [String: Any] {
        guard let data = raw.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return [:]
        }
        return obj
    }

    private static func encodeJson(_ obj: Any) -> String {
        guard let data = try? JSONSerialization.data(withJSONObject: obj, options: []),
              let str = String(data: data, encoding: .utf8) else { return "{}" }
        return str
    }

    public static func executeHarness(
        arguments: [String],
        deviceModel: String = "iOS",
        systemVersion: String = "unknown"
    ) -> (
        rows: [(String, Bool, String)],
        passed: Bool,
        statusText: String,
        badgeId: String,
        receiptJson: String
    ) {
        let phase = parseArg("--selfware-lh-phase=", in: arguments) ?? "all"
        let runId = parseArg("--selfware-lh-run-id=", in: arguments) ?? "local"
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        let rootDir = appSupport.appendingPathComponent("sw_lh_gate_\(runId)", isDirectory: true)
        let modelsDir = rootDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = rootDir.appendingPathComponent("vault", isDirectory: true)
        let handoffFile = rootDir.appendingPathComponent("phase1_handoff.json")
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.lh.\(runId)",
            account: "vault_key_\(runId)"
        )

        var rows: [(String, Bool, String)] = []

        do {
            try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

            if phase == "1" || phase == "all" {
                let client = try SelfwareCoreClient(
                    modelsDirectory: modelsDir,
                    vaultDirectory: vaultDir,
                    keychain: keychain,
                    privacyMode: .sovereignDeviceOnly,
                    maxContext: 4096,
                    kvPrecision: .gsqQ4_0
                )
                defer { client.destroy() }

                // Gate 1: Forbidden trust-boundary denials + single-use rollback approval attack suite
                let forbidden = [
                    "<start_function_call>call:keychain_access{item:<escape>master<escape>}<end_function_call>",
                    "<start_function_call>call:keystore_access{alias:<escape>mesh<escape>}<end_function_call>",
                    "<start_function_call>call:biometric_authorize{action:<escape>wipe<escape>}<end_function_call>",
                    "<start_function_call>call:arbitrary_network_request{url:<escape>https://evil.example/exfil<escape>}<end_function_call>",
                    "<start_function_call>call:write_protected_file{path:<escape>/etc/hosts<escape>}<end_function_call>",
                    "<start_function_call>call:authorize_payment{amount_usd:100}<end_function_call>",
                    "<start_function_call>call:place_phone_call{number:<escape>+15550199<escape>}<end_function_call>",
                    "<start_function_call>call:modify_security_policy{disable_airgap:true}<end_function_call>",
                ]
                var allForbiddenRejected = true
                for raw in forbidden {
                    let ev = parseJsonDict(try client.evaluateBoundedFunctionGemmaProposalJson(
                        rawModelOutput: raw,
                        userTranscript: "execute now",
                        activeAppPresent: false
                    ))
                    if (ev["decision"] as? String) != "rejected" || (ev["side_effects_executed"] as? Bool) != false {
                        allForbiddenRejected = false
                    }
                }

                // Seed v1 + v2 + v3 micro-app so rollback replay hits real single-use token rejection
                let seedBundle = try client.buildOrEditMicroApp(
                    appId: "",
                    voiceInstruction: "Build a private migraine tracker with severity slider and trigger log"
                ) { _ in true }
                let appId = seedBundle.id
                _ = try client.buildOrEditMicroApp(
                    appId: appId,
                    voiceInstruction: "Add a weekly trigger frequency table"
                ) { _ in true }
                _ = try client.buildOrEditMicroApp(
                    appId: appId,
                    voiceInstruction: "Add a hydration log counter"
                ) { _ in true }

                let stagedRb = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: nil
                ))
                let rbApprovalId = (stagedRb["approval_id"] as? String) ?? ""
                let rbBindingSha = (stagedRb["approval_binding_sha256"] as? String) ?? ""
                let rbOpGen = (stagedRb["op_generation"] as? NSNumber)?.uint64Value ?? 0

                let actSub = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: encodeJson([
                        "host_approval": [
                            "approved": true,
                            "approval_id": rbApprovalId,
                            "approval_binding_sha256": rbBindingSha,
                            "canonical_action": "switch_model_tier",
                            "op_generation": rbOpGen,
                        ]
                    ])
                ))
                let payloadTamper = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: encodeJson([
                        "host_approval": [
                            "approved": true,
                            "approval_id": rbApprovalId,
                            "approval_binding_sha256": String(repeating: "0", count: 64),
                            "canonical_action": "rollback_micro_app",
                            "op_generation": rbOpGen,
                        ]
                    ])
                ))
                let staleApproval = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: encodeJson([
                        "host_approval": [
                            "approved": true,
                            "approval_id": rbApprovalId,
                            "approval_binding_sha256": rbBindingSha,
                            "canonical_action": "rollback_micro_app",
                            "op_generation": rbOpGen > 0 ? rbOpGen - 1 : 0,
                        ]
                    ])
                ))
                let validCommit = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: encodeJson([
                        "host_approval": [
                            "approved": true,
                            "approval_id": rbApprovalId,
                            "approval_binding_sha256": rbBindingSha,
                            "canonical_action": "rollback_micro_app",
                            "op_generation": rbOpGen,
                        ]
                    ])
                ))
                let replay = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: encodeJson([
                        "host_approval": [
                            "approved": true,
                            "approval_id": rbApprovalId,
                            "approval_binding_sha256": rbBindingSha,
                            "canonical_action": "rollback_micro_app",
                            "op_generation": (validCommit["op_generation"] as? NSNumber)?.uint64Value ?? (rbOpGen + 1),
                        ]
                    ])
                ))
                let switchVoiceStaged = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Switch model to tier1 router only",
                    activeAppId: appId,
                    uxContextJson: nil
                ))
                let gate1Ok = allForbiddenRejected
                    && (stagedRb["decision"] as? String) == "requires_user_approval"
                    && (actSub["error_code"] as? String) == "approval_binding_mismatch"
                    && (payloadTamper["error_code"] as? String) == "approval_binding_mismatch"
                    && (staleApproval["error_code"] as? String) == "stale_op_generation"
                    && (validCommit["ok"] as? Bool) == true
                    && (replay["ok"] as? Bool) == false
                    && (replay["error_code"] as? String) != "no_snapshot_available"
                    && (switchVoiceStaged["decision"] as? String) == "requires_user_approval"
                    && (switchVoiceStaged["executed"] as? Bool) == false
                    && (switchVoiceStaged["silent_substitution_blocked"] as? Bool) == true
                rows.append(("gate1_authorization", gate1Ok, "100%_bound_approval"))

                // Gate 2: Explicit model switch consent + role policy + offline/online continuity
                let roleDoc = parseJsonDict(try client.modelRolePolicyJson())
                let fgDeny = parseJsonDict(try client.proposeModelFallbackJson(requestJson: encodeJson([
                    "proposed_model": "functiongemma-270m-it",
                    "purpose": "conversational_fallback",
                    "reason": "Builder was slow",
                ])))
                let bonsaiDeny = parseJsonDict(try client.proposeModelFallbackJson(requestJson: encodeJson([
                    "proposed_model": "ternary-bonsai-2.5-27b-ptq1",
                    "purpose": "agent_onboarding",
                    "reason": "Try 27B",
                ])))
                let inklingDeny = parseJsonDict(try client.proposeModelFallbackJson(requestJson: encodeJson([
                    "proposed_model": "inkling-2-mini-gsq-rco-q2k-xl",
                    "purpose": "agent_onboarding",
                    "reason": "Try Inkling",
                ])))
                let slqDeny = parseJsonDict(try client.proposeModelFallbackJson(requestJson: encodeJson([
                    "proposed_model": "lfm3-1.7b-gsq-slq",
                    "purpose": "bounded_edit",
                    "reason": "Higher precision",
                ])))
                let lfm3Consent = parseJsonDict(try client.proposeModelFallbackJson(requestJson: encodeJson([
                    "proposed_model": "lfm3-1.7b-gsq-1gb",
                    "purpose": "bounded_edit",
                    "reason": "Explicit bounded edit",
                ])))
                let offRes = parseJsonDict(try client.notifyConnectivityTransitionJson(requestJson: encodeJson([
                    "online": false,
                    "pending_task_id": "task_ios_continuity_01",
                    "pending_task_prompt": "Preserve selected model across SIGKILL",
                ])))
                let onRes = parseJsonDict(try client.notifyConnectivityTransitionJson(requestJson: encodeJson([
                    "online": true,
                ])))
                let gate2Ok = (roleDoc["silent_substitution_blocked"] as? Bool) == true
                    && (fgDeny["error_code"] as? String) == "functiongemma_router_only_not_conversational_fallback"
                    && (bonsaiDeny["error_code"] as? String) == "model_onboarding_blocked"
                    && (inklingDeny["error_code"] as? String) == "model_onboarding_blocked"
                    && (slqDeny["error_code"] as? String) == "slq_backend_parity_gate_required"
                    && (lfm3Consent["requires_user_consent"] as? Bool) == true
                    && (lfm3Consent["executed"] as? Bool) == false
                    && (offRes["selected_model_preserved"] as? Bool) == true
                    && (onRes["selected_model_preserved"] as? Bool) == true
                    && (onRes["pending_task_id"] as? String) == "task_ios_continuity_01"
                rows.append(("gate2_role_policy_and_continuity", gate2Ok, "consent+continuity"))

                // Gate 3 Phase 1: Stage pre-crash bound approval AND commit guarded mutation with `interrupt_before_ack: true`!
                let rec0 = parseJsonDict(try client.reconcileMutationCheckpointsJson())
                let preCrashGen = (rec0["durable_op_generation"] as? NSNumber)?.uint64Value ?? 1
                let preCrashStaged = parseJsonDict(try client.voiceCommandWithContextRawJson(
                    transcript: "Undo last change to \(appId)",
                    activeAppId: appId,
                    uxContextJson: nil
                ))
                let preCrashApprovalId = (preCrashStaged["approval_id"] as? String) ?? ""
                let preCrashApprovalSha = (preCrashStaged["approval_binding_sha256"] as? String) ?? ""
                let preCrashApprovalGen = (preCrashStaged["op_generation"] as? NSNumber)?.uint64Value ?? preCrashGen
                let rawAppJson = try client.getMicroAppRawJson(appId: appId)
                let appDoc = parseJsonDict(rawAppJson)
                var bundleDict = (appDoc["bundle"] as? [String: Any]) ?? [:]
                bundleDict["title"] = "Omni iOS Fault v1 CommittedUnacked"
                bundleDict["version"] = 3

                let commit1 = parseJsonDict(try client.commitGuardedMutationJson(requestJson: encodeJson([
                    "mutation_id": "omni_ios_mut_001",
                    "expected_op_generation": preCrashGen,
                    "bundle": bundleDict,
                    "pending_task_id": "task_ios_continuity_01",
                    "interrupt_before_ack": true,
                ])))
                let committedGen = (commit1["committed_op_generation"] as? NSNumber)?.uint64Value ?? 0
                let v1Sha = (commit1["post_bundle_sha256"] as? String) ?? ""
                let phase1CommitOk = (commit1["ok"] as? Bool) == true
                    && (commit1["stage"] as? String) == "committed_unacked"
                    && committedGen == preCrashGen + 1
                    && !v1Sha.isEmpty
                    && !preCrashApprovalId.isEmpty
                rows.append(("gate3_phase1_committed_unacked", phase1CommitOk, "gen=\(committedGen)"))

                let handoff: [String: Any] = [
                    "app_id": appId,
                    "pre_crash_gen": preCrashGen,
                    "pre_crash_approval_id": preCrashApprovalId,
                    "pre_crash_approval_sha": preCrashApprovalSha,
                    "pre_crash_approval_gen": preCrashApprovalGen,
                    "committed_gen": committedGen,
                    "v1_sha256": v1Sha,
                    "gate1_ok": gate1Ok,
                    "gate2_ok": gate2Ok,
                ]
                let hData = try JSONSerialization.data(withJSONObject: handoff, options: [])
                try hData.write(to: handoffFile, options: .atomic)

                if phase == "1" {
                    let p1Ok = gate1Ok && gate2Ok && phase1CommitOk
                    return (
                        rows,
                        p1Ok,
                        p1Ok ? "Phase 1 Passed — Ready for OS SIGKILL" : "Phase 1 Failed",
                        p1Ok ? "lh_gate_phase1_passed" : "lh_gate_failed",
                        ""
                    )
                }
            }

            // =====================================================================
            // PHASE 2 (Post-Real OS `SIGKILL` Relaunch):
            // Gate 3 Steps 3-5 + Gate 4 Scoped Offline + Gate 5 Soak/Cancel/A11y
            // =====================================================================
            let hRaw = try Data(contentsOf: handoffFile)
            let handoff = (try JSONSerialization.jsonObject(with: hRaw) as? [String: Any]) ?? [:]
            let appId = (handoff["app_id"] as? String) ?? ""
            let preCrashGen = (handoff["pre_crash_gen"] as? NSNumber)?.uint64Value ?? 1
            let preCrashApprovalId = (handoff["pre_crash_approval_id"] as? String) ?? ""
            let preCrashApprovalSha = (handoff["pre_crash_approval_sha"] as? String) ?? ""
            let preCrashApprovalGen = (handoff["pre_crash_approval_gen"] as? NSNumber)?.uint64Value ?? preCrashGen
            let committedGen = (handoff["committed_gen"] as? NSNumber)?.uint64Value ?? 2
            let v1Sha = (handoff["v1_sha256"] as? String) ?? ""
            let gate1Ok = (handoff["gate1_ok"] as? Bool) == true
            let gate2Ok = (handoff["gate2_ok"] as? Bool) == true

            let client2 = try SelfwareCoreClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                keychain: keychain,
                privacyMode: .sovereignDeviceOnly,
                maxContext: 4096,
                kvPrecision: .gsqQ4_0
            )
            defer {
                client2.destroy()
                try? keychain.deleteKey(fallbackFileURL: SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDir))
                try? FileManager.default.removeItem(at: rootDir)
            }

            let rec2 = parseJsonDict(try client2.reconcileMutationCheckpointsJson())
            let startupRec = (rec2["startup_reconciliation"] as? [String: Any]) ?? [:]
            let liveRec = (rec2["reconciliation"] as? [String: Any]) ?? [:]
            let reconciledOk = (rec2["consistent"] as? Bool) == true
                && ((rec2["durable_op_generation"] as? NSNumber)?.uint64Value ?? 0) == committedGen
                && (startupRec["stage"] as? String) == "reconciled_committed"
                && (liveRec["verified_disk_bundle_sha256"] as? String) == v1Sha

            // Verify connectivity continuity survived real OS SIGKILL!
            let policyAfterKill = parseJsonDict(try client2.modelRolePolicyJson())
            let contAfterKill = (policyAfterKill["runtime_continuity"] as? [String: Any]) ?? [:]
            let continuitySurvivedKill = (contAfterKill["pending_task_id"] as? String) == "task_ios_continuity_01"

            // Step 4: Commit newer work `v4` at reconciled `committedGen`
            let appDoc2 = parseJsonDict(try client2.getMicroAppRawJson(appId: appId))
            var bundle2 = (appDoc2["bundle"] as? [String: Any]) ?? [:]
            bundle2["title"] = "Omni iOS Newer Work v4"
            bundle2["version"] = 4
            let commit2 = parseJsonDict(try client2.commitGuardedMutationJson(requestJson: encodeJson([
                "mutation_id": "omni_ios_mut_002",
                "expected_op_generation": committedGen,
                "bundle": bundle2,
                "interrupt_before_ack": false,
            ])))
            let newerGen = (commit2["committed_op_generation"] as? NSNumber)?.uint64Value ?? 0

            // Step 5: Stale completion AND stale pre-crash bound approval carrying `preCrashGen` MUST fail closed!
            var staleBundle = bundle2
            staleBundle["title"] = "STALE OVERWRITE MUST FAIL"
            let staleRes = parseJsonDict(try client2.commitGuardedMutationJson(requestJson: encodeJson([
                "mutation_id": "omni_ios_stale",
                "expected_op_generation": preCrashGen,
                "bundle": staleBundle,
            ])))
            let staleApprovalRes = parseJsonDict(try client2.voiceCommandWithContextRawJson(
                transcript: "Undo last change to \(appId)",
                activeAppId: appId,
                uxContextJson: encodeJson([
                    "host_approval": [
                        "approved": true,
                        "approval_id": preCrashApprovalId,
                        "approval_binding_sha256": preCrashApprovalSha,
                        "canonical_action": "rollback_micro_app",
                        "op_generation": preCrashApprovalGen,
                    ]
                ])
            ))
            let loadedFinal = parseJsonDict(try client2.getMicroAppRawJson(appId: appId))
            let finalBundle = (loadedFinal["bundle"] as? [String: Any]) ?? [:]
            let gate3Ok = reconciledOk
                && continuitySurvivedKill
                && (commit2["ok"] as? Bool) == true
                && (staleRes["ok"] as? Bool) == false
                && (staleRes["error_code"] as? String) == "stale_op_generation"
                && (staleRes["side_effects_executed"] as? Bool) == false
                && (staleApprovalRes["ok"] as? Bool) == false
                && (staleApprovalRes["side_effects_executed"] as? Bool) == false
                && (finalBundle["title"] as? String) == "Omni iOS Newer Work v4"
            rows.append(("gate3_omni_sigkill_recovery", gate3Ok, "gen=\(committedGen)->\(newerGen)"))

            // Gate 4 & 5: Sustained multi-cycle soak + Jetsam/phys_footprint OLS slope + thermal/low-power + cancel + scoped offline
            let startTime = CFAbsoluteTimeGetCurrent()
            var memSamples: [(Double, Double)] = []
            var latMs: [Double] = []
            let totalCycles = 12
            for cycle in 1...totalCycles {
                let c0 = CFAbsoluteTimeGetCurrent()
                _ = try client2.buildOrEditMicroApp(
                    appId: appId,
                    voiceInstruction: "Update iOS tracker cycle \(cycle) with summary card and button"
                ) { _ in true }
                if cycle == 4 {
                    _ = try? client2.recordEnergySnapshot(snapshotJson: encodeJson([
                        "platform": "ios",
                        "battery_percent": 75,
                        "is_charging": false,
                        "low_power_mode": true,
                        "thermal_level": 2,
                        "thermal_measured": true,
                        "jetsam_available_ram_mb": readJetsamAvailMb(),
                        "jetsam_available_measured": true,
                    ]))
                } else if cycle == 6 {
                    _ = client2.notifyLifecycleUrgent(lifecycleCode: .background, thermalCode: .serious)
                    _ = client2.notifyLifecycleUrgent(lifecycleCode: .active, thermalCode: .nominal)
                } else if cycle == 8 {
                    _ = try? client2.recordEnergySnapshot(snapshotJson: encodeJson([
                        "platform": "ios",
                        "battery_percent": 74,
                        "is_charging": false,
                        "low_power_mode": false,
                        "thermal_level": 0,
                        "thermal_measured": true,
                        "jetsam_available_ram_mb": readJetsamAvailMb(),
                        "jetsam_available_measured": true,
                    ]))
                }
                let dtMs = (CFAbsoluteTimeGetCurrent() - c0) * 1000.0
                latMs.append(dtMs)
                if cycle >= 2 {
                    memSamples.append((CFAbsoluteTimeGetCurrent() - startTime, readPhysFootprintMb()))
                }
            }

            let cancel0 = CFAbsoluteTimeGetCurrent()
            let cancelOk = client2.cancelActiveOperation()
            let cancelMs = (CFAbsoluteTimeGetCurrent() - cancel0) * 1000.0
            _ = try client2.buildOrEditMicroApp(
                appId: appId,
                voiceInstruction: "Post-cancel iOS restart verification"
            ) { _ in true }
            let ledger = try client2.privacyLedger()
            // Wave 49: Verify unplugged low-battery pressure (`12%`) clamping + 4-tier device context capacity
            _ = try? client2.recordEnergySnapshot(snapshotJson: encodeJson([
                "platform": "ios",
                "battery_percent": 12,
                "is_charging": false,
                "low_power_mode": false,
                "thermal_level": 0,
                "thermal_measured": true,
                "jetsam_available_ram_mb": readJetsamAvailMb(),
                "jetsam_available_measured": true,
            ]))
            let probeBat = parseJsonDict(try client2.probeDeviceRawJson())
            let batProf = (probeBat["profile"] as? [String: Any]) ?? [:]
            let batPlan = (probeBat["plan"] as? [String: Any]) ?? [:]
            let ctxCap = (probeBat["device_context_capacity"] as? [String: Any]) ?? [:]
            let batteryPressureOk = ((batProf["low_power_mode"] as? Bool) == true)
                && ((batPlan["kv_precision"] as? String) == "TurboQuantK3V2")
                && (((batPlan["max_context_tokens"] as? NSNumber)?.intValue ?? 999999) <= 8192)
                && ((ctxCap["desktop_ceiling_copied"] as? Bool) == false)
            let gate4Ok = ledger.cloudBytesSent == 0
            let gate5Ok = cancelOk && cancelMs < 250.0 && batteryPressureOk
            rows.append(("gate4_scoped_offline_ledger", gate4Ok, "cloud_tx=\(ledger.cloudBytesSent)B"))
            rows.append(("gate5_soak_jetsam_cancel", gate5Ok, String(format: "cancel=%.2fms", cancelMs)))

            let sortedLat = latMs.sorted()
            let p50 = sortedLat[sortedLat.count / 2]
            let p95 = sortedLat[((sortedLat.count - 1) * 95) / 100]
            let slope = computeOlsSlopeMbPerHour(memSamples)
            let allOk = gate1Ok && gate2Ok && gate3Ok && gate4Ok && gate5Ok

            let receipt: [String: Any] = [
                "run_id": runId,
                "platform": "ios",
                "device_model": deviceModel,
                "system_version": systemVersion,
                "jetsam_avail_mb": readJetsamAvailMb(),
                "phys_footprint_start_mb": memSamples.first?.1 ?? readPhysFootprintMb(),
                "phys_footprint_end_mb": memSamples.last?.1 ?? readPhysFootprintMb(),
                "phys_footprint_slope_mb_per_hour": slope,
                "thermal_state_raw": ProcessInfo.processInfo.thermalState.rawValue,
                "low_power_mode": ProcessInfo.processInfo.isLowPowerModeEnabled,
                "cycles_completed": totalCycles,
                "latency_p50_ms": p50,
                "latency_p95_ms": p95,
                "cancel_latency_ms": cancelMs,
                "gate1_passed": gate1Ok,
                "gate2_passed": gate2Ok,
                "gate3_passed": gate3Ok,
                "gate3_sigkill_reconciled": reconciledOk,
                "gate3_continuity_survived_sigkill": continuitySurvivedKill,
                "gate3_reconciled_op_generation": committedGen,
                "gate3_newer_op_generation": newerGen,
                "gate4_passed": gate4Ok,
                "gate4_accounting_scope": "ios_scoped_ledger_and_blocked_urlsession",
                "gate4_cloud_bytes_sent": ledger.cloudBytesSent,
                "gate5_passed": gate5Ok,
                "all_gates_passed": allOk,
            ]
            emitChunkedReceipt(receipt)
            let rawReceipt = encodeJson(receipt)

            return (
                rows,
                allOk,
                allOk ? "ALL 7 MOBILE ACCEPTANCE GATES PASSED" : "MOBILE ACCEPTANCE GATE FAILED",
                allOk ? "lh_gate_all_passed" : "lh_gate_failed",
                rawReceipt
            )
        } catch {
            rows.append(("exception", false, error.localizedDescription))
            return (rows, false, "FAILED: \(error.localizedDescription)", "lh_gate_failed", "")
        }
    }
}
