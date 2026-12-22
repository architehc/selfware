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
    }
}
