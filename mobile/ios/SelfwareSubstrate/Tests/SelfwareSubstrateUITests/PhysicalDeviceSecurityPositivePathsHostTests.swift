import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class PhysicalDeviceSecurityPositivePathsHostTests: XCTestCase {

    /// Proves all 6 positive security paths execute cleanly across Phase 1 and Phase 2, while
    /// strictly labeling macOS/Simulator execution as `"evidence_tier": "host_evidence"`
    /// (never `"physical_device_certification"`, `AGENTS.md` Rule 3).
    func testTwoPhaseSixPositivePathsAndHostEvidenceLabeling() throws {
        let runId = String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(10)).lowercased()

        let phase1 = PhysicalDeviceSecurityPositivePathsView.executeHarness(
            arguments: [
                "--selfware-phys-pos6",
                "--selfware-phys-pos6-phase=1",
                "--selfware-phys-pos6-run-id=\(runId)",
            ]
        )
        XCTAssertTrue(
            phase1.passed,
            "Phase 1 (Paths 1–4) failed on host: \(phase1.rows.map { "\($0.0)=\($0.1):\($0.2)" }.joined(separator: " | "))"
        )
        XCTAssertEqual(phase1.badgeId, "phys_pos6_phase1_passed")

        let phase2 = PhysicalDeviceSecurityPositivePathsView.executeHarness(
            arguments: [
                "--selfware-phys-pos6",
                "--selfware-phys-pos6-phase=2",
                "--selfware-phys-pos6-run-id=\(runId)",
            ]
        )
        XCTAssertTrue(
            phase2.passed,
            "Phase 2 (Paths 5–6) failed on host: \(phase2.rows.map { "\($0.0)=\($0.1):\($0.2)" }.joined(separator: " | "))"
        )
        XCTAssertEqual(phase2.badgeId, "phys_pos6_all_passed")

        let jsonData = try XCTUnwrap(phase2.json.data(using: .utf8))
        let receipt = try XCTUnwrap(try JSONSerialization.jsonObject(with: jsonData) as? [String: Any])
        XCTAssertEqual(receipt["all_six_passed"] as? Bool, true)

        #if targetEnvironment(simulator) || os(macOS)
        // Host / Simulator MUST NEVER claim physical_device_certification!
        XCTAssertEqual(receipt["evidence_tier"] as? String, "host_evidence")
        #endif

        let paths = try XCTUnwrap(receipt["positive_paths"] as? [String: [String: Any]])
        for requiredPath in [
            "enrolled_root_attestation",
            "desktop_signed_approvals",
            "delayed_permission_cancellation",
            "crash_safe_rollback",
            "process_restart_recovery",
            "complete_erasure",
        ] {
            let entry = try XCTUnwrap(paths[requiredPath], "Missing positive path '\(requiredPath)'")
            XCTAssertEqual(entry["passed"] as? Bool, true, "Path '\(requiredPath)' failed: \(entry)")
        }
        XCTAssertEqual(receipt["all_verified"] as? Bool, true)
        XCTAssertEqual(receipt["skipped_unverified_checks_count"] as? Int, 0)
        XCTAssertEqual(receipt["has_unverified_release_skips"] as? Bool, false)
    }

    /// P2 (`AGENTS.md` Rule 3): Verifies Release-build compiled-out fault-injection status builders and
    /// aggregate summary calculation NEVER report `passed == true` or `verified == true` for unverified/skipped
    /// checks compiled out in Release builds.
    func testP2_ReleaseCompiledOutFaultInjectionNeverReportsPassedOrVerified() throws {
        let expectedStatus = PhysicalDeviceSecurityPositivePathsView.releaseFaultInjectionSkippedStatus
        XCTAssertEqual(expectedStatus, "skipped_unverified_release_fault_injection_unavailable")

        // 1. Phase-1 WAL fault injector compiled-out Release payload
        let p1 = PhysicalDeviceSecurityPositivePathsView.makeReleaseCompiledOutWalPhase1Payload()
        XCTAssertFalse(p1.result.passed, "Compiled-out Release WAL Phase 1 MUST NEVER report passed == true")
        XCTAssertFalse(p1.result.verified, "Compiled-out Release WAL Phase 1 MUST NEVER report verified == true")
        XCTAssertTrue(p1.result.skipped)
        XCTAssertTrue(p1.result.unverifiedInRelease)
        XCTAssertEqual(p1.result.status, expectedStatus)
        XCTAssertEqual(p1.extraMetrics["app_attest_wal_passed"] as? Bool, false)
        XCTAssertEqual(p1.extraMetrics["app_attest_wal_verified"] as? Bool, false)
        XCTAssertEqual(p1.extraMetrics["app_attest_wal_skipped"] as? Bool, true)
        XCTAssertEqual(p1.extraMetrics["app_attest_wal_unverified_in_release"] as? Bool, true)
        XCTAssertEqual(p1.extraMetrics["status"] as? String, expectedStatus)

        // 2. Phase-2 WAL crash-reconciliation compiled-out Release payload
        let p2 = PhysicalDeviceSecurityPositivePathsView.makeReleaseCompiledOutWalPhase2Payload()
        XCTAssertFalse(p2.result.passed, "Compiled-out Release WAL Phase 2 MUST NEVER report passed == true")
        XCTAssertFalse(p2.result.verified, "Compiled-out Release WAL Phase 2 MUST NEVER report verified == true")
        XCTAssertTrue(p2.result.skipped)
        XCTAssertTrue(p2.result.unverifiedInRelease)
        XCTAssertEqual(p2.result.status, expectedStatus)
        XCTAssertEqual(p2.extraMetrics["app_attest_wal_post_restart_crash_reconciled"] as? Bool, false)
        XCTAssertEqual(p2.extraMetrics["app_attest_wal_post_restart_verified"] as? Bool, false)
        XCTAssertEqual(p2.extraMetrics["app_attest_wal_post_restart_skipped"] as? Bool, true)
        XCTAssertEqual(p2.extraMetrics["app_attest_wal_post_restart_unverified_in_release"] as? Bool, true)
        XCTAssertEqual(p2.extraMetrics["status"] as? String, expectedStatus)

        // 3. WAL cleanup compiled-out Release payload
        let cleanup = PhysicalDeviceSecurityPositivePathsView.makeReleaseCompiledOutWalCleanupPayload()
        XCTAssertFalse(cleanup.passed, "Compiled-out Release WAL cleanup MUST NEVER report passed == true")
        XCTAssertFalse(cleanup.verified, "Compiled-out Release WAL cleanup MUST NEVER report verified == true")
        XCTAssertTrue(cleanup.skipped)
        XCTAssertTrue(cleanup.unverifiedInRelease)
        XCTAssertEqual(cleanup.status, expectedStatus)

        // 4. v0.9.26 validation matrix compiled-out Release payload
        let releaseMatrix = PhysicalDeviceSecurityPositivePathsView.makeReleaseCompiledOutV0926ValidationMatrixPayload()
        XCTAssertEqual(releaseMatrix["passed"] as? Bool, false, "Compiled-out Release v0.9.26 matrix MUST NEVER report passed == true")
        XCTAssertEqual(releaseMatrix["verified"] as? Bool, false, "Compiled-out Release v0.9.26 matrix MUST NEVER report verified == true")
        XCTAssertEqual(releaseMatrix["skipped"] as? Bool, true)
        XCTAssertEqual(releaseMatrix["unverified_in_release"] as? Bool, true)
        XCTAssertEqual(releaseMatrix["status"] as? String, expectedStatus)
        XCTAssertEqual(releaseMatrix["debug_matrix_compiled_out"] as? Bool, true)

        // 5. Aggregate pass/summary MUST NOT count skipped/unverified Release checks as passed!
        let allPassingPaths: [String: [String: Any]] = [
            "enrolled_root_attestation": ["passed": true, "verified": true, "skipped": false, "unverified_in_release": false],
            "desktop_signed_approvals": ["passed": true],
            "delayed_permission_cancellation": ["passed": true],
            "crash_safe_rollback": ["passed": true],
            "process_restart_recovery": ["passed": true, "verified": true, "skipped": false, "unverified_in_release": false],
            "complete_erasure": ["passed": true, "verified": true, "skipped": false, "unverified_in_release": false],
        ]
        let passingMatrix: [String: Any] = ["passed": true, "verified": true, "skipped": false, "unverified_in_release": false]

        let verifiedSummary = PhysicalDeviceSecurityPositivePathsView.aggregateHarnessPassSummary(
            positivePaths: allPassingPaths,
            v0926Matrix: passingMatrix,
            dayNightPassed: true
        )
        XCTAssertTrue(verifiedSummary.allSixPassed)
        XCTAssertTrue(verifiedSummary.allVerified)
        XCTAssertEqual(verifiedSummary.verifiedChecksCount, 7)
        XCTAssertEqual(verifiedSummary.skippedUnverifiedChecksCount, 0)
        XCTAssertEqual(verifiedSummary.failedChecksCount, 0)

        // Release matrix skipped -> aggregate MUST be false and record 1 skipped check!
        let releaseMatrixSummary = PhysicalDeviceSecurityPositivePathsView.aggregateHarnessPassSummary(
            positivePaths: allPassingPaths,
            v0926Matrix: releaseMatrix,
            dayNightPassed: true
        )
        XCTAssertFalse(releaseMatrixSummary.allSixPassed, "Skipped Release matrix MUST prevent allSixPassed == true")
        XCTAssertFalse(releaseMatrixSummary.allVerified)
        XCTAssertEqual(releaseMatrixSummary.verifiedChecksCount, 6)
        XCTAssertEqual(releaseMatrixSummary.skippedUnverifiedChecksCount, 1)

        // Release Phase-1 & Phase-2 WAL skipped merged into paths -> MUST count as skipped, NEVER passed!
        var releaseMergedPaths = allPassingPaths
        var p1Merged = releaseMergedPaths["enrolled_root_attestation"]!
        for (k, v) in p1.extraMetrics { p1Merged[k] = v }
        p1Merged["passed"] = false
        releaseMergedPaths["enrolled_root_attestation"] = p1Merged
        var p5Merged = releaseMergedPaths["process_restart_recovery"]!
        for (k, v) in p2.extraMetrics { p5Merged[k] = v }
        p5Merged["passed"] = false
        releaseMergedPaths["process_restart_recovery"] = p5Merged
        let releasePathsSummary = PhysicalDeviceSecurityPositivePathsView.aggregateHarnessPassSummary(
            positivePaths: releaseMergedPaths,
            v0926Matrix: releaseMatrix,
            dayNightPassed: true
        )
        XCTAssertFalse(releasePathsSummary.allSixPassed)
        XCTAssertEqual(releasePathsSummary.skippedUnverifiedChecksCount, 3)
        XCTAssertEqual(releasePathsSummary.verifiedChecksCount, 4)

        // Defense-in-depth: even a spoofed entry setting `passed: true` alongside `skipped: true` / `unverified_in_release: true` / `verified: false` MUST fail!
        let spoofedSkipEval = PhysicalDeviceSecurityPositivePathsView.evaluateCheckPassedStrictly([
            "passed": true,
            "skipped": true,
            "unverified_in_release": true,
        ])
        XCTAssertFalse(spoofedSkipEval.passed)
        XCTAssertTrue(spoofedSkipEval.skipped)

        let spoofedUnverifiedEval = PhysicalDeviceSecurityPositivePathsView.evaluateCheckPassedStrictly([
            "passed": true,
            "verified": false,
        ])
        XCTAssertFalse(spoofedUnverifiedEval.passed)
    }

    func testNewP2_RealDeviceQ8KvPostureHarnessRequiresSuccessOnEligibleDevicesAndTypedRefusalOnlyWhenConstrained() throws {
        let okResp = try JSONDecoder().decode(
            SetKvPrecisionResponse.self,
            from: Data(#"{"ok":true,"kv_precision":"Q8_0","kv_precision_cli":"q8_0","override_active":true,"compression_vs_f16":2.0,"compression_vs_f32":4.0,"cloud_egress_bytes":0}"#.utf8)
        )
        let nonThrowingFailResp = try JSONDecoder().decode(
            SetKvPrecisionResponse.self,
            from: Data(#"{"ok":false,"kv_precision":"TurboQuantK3V2","kv_precision_cli":"turboquant_k3v2","override_active":false,"compression_vs_f16":4.0,"compression_vs_f32":8.0,"cloud_egress_bytes":0}"#.utf8)
        )
        let incompatErr = SelfwareCoreError.backendError(
            "incompatible_kv_for_posture: KV precision 'Q8_0' is forbidden in constrained RAM/low-power posture"
        )
        let unmeasuredErr = SelfwareCoreError.backendError(
            "unmeasured_device_posture: cannot install cool kv precision 'Q8_0' while RAM or thermal posture is unmeasured"
        )

        // 1. Cool, unconstrained flagship MUST succeed on q8_0 — refusing it MUST FAIL!
        let flagship = RealDeviceQ8KvPostureSnapshot(
            ramMeasured: true,
            thermalMeasured: true,
            totalRamMb: 12_288,
            availableRamMb: 6_144,
            effectiveThermalCode: 0,
            lowPowerMode: false,
            memoryPressureActive: false
        )
        XCTAssertEqual(flagship.expectedQ8Outcome, .mustSucceed)
        let flagshipOk = RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
            posture: flagship,
            liveThermalLevel: .nominal,
            callResult: .success(okResp)
        )
        XCTAssertTrue(flagshipOk.ok)
        XCTAssertTrue(flagshipOk.detail.contains("4 modes switched cleanly"))

        let flagshipWrongRefusal = RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
            posture: flagship,
            liveThermalLevel: .nominal,
            callResult: .failure(incompatErr)
        )
        XCTAssertFalse(flagshipWrongRefusal.ok, "Eligible unconstrained flagship refusing q8_0 MUST fail the harness")
        XCTAssertTrue(flagshipWrongRefusal.detail.contains("refused on eligible unconstrained posture"))

        // Non-throwing ok=false MUST fail with accurate error text (NEVER '4 modes switched cleanly')!
        let nonThrowingFail = RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
            posture: flagship,
            liveThermalLevel: .nominal,
            callResult: .success(nonThrowingFailResp)
        )
        XCTAssertFalse(nonThrowingFail.ok)
        XCTAssertFalse(nonThrowingFail.detail.contains("4 modes switched cleanly"))
        XCTAssertTrue(nonThrowingFail.detail.contains("non-throwing ok=false"))

        // 2. Constrained total RAM (<= 6144 MiB), constrained avail RAM (< 3584 MiB), Serious thermal,
        //    low-power mode, and memory pressure MUST refuse with incompatible_kv_for_posture, and
        //    unexpectedly succeeding MUST fail!
        let constrainedCases: [RealDeviceQ8KvPostureSnapshot] = [
            RealDeviceQ8KvPostureSnapshot(ramMeasured: true, thermalMeasured: true, totalRamMb: 4_096, availableRamMb: 3_600, effectiveThermalCode: 0, lowPowerMode: false, memoryPressureActive: false),
            RealDeviceQ8KvPostureSnapshot(ramMeasured: true, thermalMeasured: true, totalRamMb: 8_192, availableRamMb: 2_500, effectiveThermalCode: 0, lowPowerMode: false, memoryPressureActive: false),
            RealDeviceQ8KvPostureSnapshot(ramMeasured: true, thermalMeasured: true, totalRamMb: 12_288, availableRamMb: 6_144, effectiveThermalCode: 2, lowPowerMode: false, memoryPressureActive: false),
            RealDeviceQ8KvPostureSnapshot(ramMeasured: true, thermalMeasured: true, totalRamMb: 12_288, availableRamMb: 6_144, effectiveThermalCode: 0, lowPowerMode: true, memoryPressureActive: false),
            RealDeviceQ8KvPostureSnapshot(ramMeasured: true, thermalMeasured: true, totalRamMb: 12_288, availableRamMb: 6_144, effectiveThermalCode: 0, lowPowerMode: false, memoryPressureActive: true),
        ]
        for posture in constrainedCases {
            XCTAssertEqual(posture.expectedQ8Outcome, .mustRefuseIncompatiblePosture)
            let typedRefusal = RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
                posture: posture,
                liveThermalLevel: .nominal,
                callResult: .failure(incompatErr)
            )
            XCTAssertTrue(typedRefusal.ok, "Typed incompatible_kv_for_posture must pass on constrained posture: \(posture)")
            let wrongSuccess = RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
                posture: posture,
                liveThermalLevel: .nominal,
                callResult: .success(okResp)
            )
            XCTAssertFalse(wrongSuccess.ok, "Unexpected q8_0 success on constrained posture MUST fail: \(posture)")
            let wrongNonThrowingFail = RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
                posture: posture,
                liveThermalLevel: .nominal,
                callResult: .success(nonThrowingFailResp)
            )
            XCTAssertFalse(wrongNonThrowingFail.ok)
            XCTAssertTrue(wrongNonThrowingFail.detail.contains("non-throwing ok=false"))
        }

        // 3. Unmeasured posture MUST refuse with unmeasured_device_posture (NOT incompatible_kv_for_posture)!
        let unmeasured = RealDeviceQ8KvPostureSnapshot(
            ramMeasured: false,
            thermalMeasured: true,
            totalRamMb: 12_288,
            availableRamMb: 6_144,
            effectiveThermalCode: 0,
            lowPowerMode: false,
            memoryPressureActive: false
        )
        XCTAssertEqual(unmeasured.expectedQ8Outcome, .mustRefuseUnmeasuredPosture)
        XCTAssertTrue(
            RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
                posture: unmeasured,
                liveThermalLevel: .nominal,
                callResult: .failure(unmeasuredErr)
            ).ok
        )
        XCTAssertFalse(
            RealDeviceToolExecutionView.evaluateQ8KvPostureOutcome(
                posture: unmeasured,
                liveThermalLevel: .nominal,
                callResult: .failure(incompatErr)
            ).ok
        )

        // 4. Probe JSON parser round-trip matches urgent_thermal_code + plan.notes memory pressure!
        let probeJson = #"{"profile":{"ram_measured":true,"thermal_measured":false,"total_ram_mb":12288,"available_ram_mb":6144,"low_power_mode":false,"thermal_state":"Nominal"},"urgent_thermal_code":0,"plan":{"notes":"steady"}}"#
        let parsed = RealDeviceQ8KvPostureSnapshot.fromProbeJson(probeJson)
        XCTAssertEqual(parsed.expectedQ8Outcome, .mustSucceed)
    }
}
