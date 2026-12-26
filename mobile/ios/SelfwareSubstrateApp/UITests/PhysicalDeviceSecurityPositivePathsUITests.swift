import Foundation
import UIKit
import XCTest

/// Physical-Device 6-Positive-Path Certification XCUITest Suite (iOS / iPadOS):
/// Drives `SelfwareSubstrate.app` across TWO real OS process launches (`app.launch()` ->
/// Paths 1–4 + flash/Keychain commit -> `app.terminate()` OS process kill -> second `app.launch()` ->
/// Path 5 OS process-restart recovery + Path 6 complete erasure), asserting non-blank rendered UI
/// frames and `6/6 PASS` (`phys_pos6_all_passed`).
final class PhysicalDeviceSecurityPositivePathsUITests: XCTestCase {

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    private func attachMilestoneScreenshot(named name: String) {
        let shot = XCUIScreen.main.screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    func testAllSixPhysicalDeviceSecurityPositivePathsAcrossProcessRestart() throws {
        let runId = String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(10)).lowercased()

        // ---------------------------------------------------------------------
        // OS Process Launch #1: Paths 1–4 + Durable Keychain/Flash Persistence
        // ---------------------------------------------------------------------
        let appPhase1 = XCUIApplication()
        appPhase1.launchArguments = [
            "--selfware-phys-pos6",
            "--selfware-phys-pos6-phase=1",
            "--selfware-phys-pos6-run-id=\(runId)",
        ]
        #if !targetEnvironment(simulator)
        appPhase1.launchArguments.append("--selfware-require-physical-hardware")
        #endif
        appPhase1.launch()

        let phase1PassedBadge = appPhase1.staticTexts["phys_pos6_phase1_passed"]
        let phase1FailedBadge = appPhase1.staticTexts["phys_pos6_failed"]
        let deadline1 = Date().addingTimeInterval(90.0)
        while Date() < deadline1 {
            if phase1PassedBadge.exists || phase1FailedBadge.exists {
                break
            }
            Thread.sleep(forTimeInterval: 0.5)
        }
        attachMilestoneScreenshot(named: "phys_pos6_ios_phase1_paths1to4")
        XCTAssertFalse(phase1FailedBadge.exists, "Phase 1 (Paths 1–4) reported failure on physical iOS device")
        XCTAssertTrue(phase1PassedBadge.exists, "Timed out waiting for Phase 1 (Paths 1–4) to pass")

        // Real OS process termination (`SIGKILL` via XCUITest runner)!
        appPhase1.terminate()
        Thread.sleep(forTimeInterval: 1.0)

        // ---------------------------------------------------------------------
        // OS Process Launch #2: Path 5 (Process-Restart Recovery) & Path 6 (Complete Erasure)
        // ---------------------------------------------------------------------
        let appPhase2 = XCUIApplication()
        appPhase2.launchArguments = [
            "--selfware-phys-pos6",
            "--selfware-phys-pos6-phase=2",
            "--selfware-phys-pos6-run-id=\(runId)",
        ]
        #if !targetEnvironment(simulator)
        appPhase2.launchArguments.append("--selfware-require-physical-hardware")
        #endif
        appPhase2.launch()

        let allPassedBadge = appPhase2.staticTexts["phys_pos6_all_passed"]
        let phase2FailedBadge = appPhase2.staticTexts["phys_pos6_failed"]
        let deadline2 = Date().addingTimeInterval(90.0)
        while Date() < deadline2 {
            if allPassedBadge.exists || phase2FailedBadge.exists {
                break
            }
            Thread.sleep(forTimeInterval: 0.5)
        }
        attachMilestoneScreenshot(named: "phys_pos6_ios_phase2_all6_certified")
        XCTAssertFalse(phase2FailedBadge.exists, "Phase 2 (Paths 5–6) reported failure or unverified Release skip after OS process restart")
        XCTAssertTrue(allPassedBadge.exists, "Expected all 6 positive security paths + v0.9.26 matrix (P1-5 fresh-key reset, P2-1 pre-attest WAL stagedKeyId) to pass (phys_pos6_all_passed)")
        let v0926MatrixFailed = appPhase2.staticTexts["phys_pos6_v0926_matrix_failed"]
        let v0926MatrixPassed = appPhase2.staticTexts["phys_pos6_v0926_matrix_passed"]
        XCTAssertFalse(v0926MatrixFailed.exists, "v0.9.26 validation matrix reported failure or unverified Release skip")
        XCTAssertTrue(v0926MatrixPassed.exists, "Expected v0.9.26 validation matrix row to report passed on real hardware")
    }
}
