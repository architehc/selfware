import Foundation
import UIKit
import XCTest

/// Physical iOS / iPadOS Long-Horizon & Failure-Atomicity Mobile Acceptance Gate XCUITest Suite (`Wave 44`).
///
/// Executes across TWO genuine iOS OS process launches (`appPhase1.terminate()` real `SIGKILL` ->
/// `appPhase2.launch()`) on real Apple Silicon hardware, asserting:
///   - Phase 1 (`lh_gate_phase1_passed`): 100% forbidden trust-boundary rejection, explicit model switch
///     consent & role policy, offline->online continuity, and committed-unacked guarded mutation WAL on flash.
///   - Real OS process death (`appPhase1.terminate()`).
///   - Phase 2 (`lh_gate_all_passed`): automatic startup reconciliation agreeing across checkpoint, durable
///     `op_generation`, and disk SHA-256; stale-completion rejection; continuity survival; sustained multi-cycle
///     soak with `phys_footprint` OLS slope, Jetsam/thermal/low-power/lifecycle transitions, responsive lock-free
///     cancellation, VoiceOver accessibility labels, and scoped offline evidence.
final class MobileLongHorizonAcceptanceGateUITests: XCTestCase {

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

    func testPhysicalMobileLongHorizonAcceptanceGateAcrossRealProcessDeath() throws {
        let runId = String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(10)).lowercased()

        // Launch #1: Gates 1-2 + Omni partial-mutation commit (`interrupt_before_ack = true`)
        let appPhase1 = XCUIApplication()
        appPhase1.launchArguments = [
            "--selfware-long-horizon-gate",
            "--selfware-lh-phase=1",
            "--selfware-lh-run-id=\(runId)",
        ]
        appPhase1.launch()

        let phase1Passed = appPhase1.staticTexts["lh_gate_phase1_passed"]
        let phase1Failed = appPhase1.staticTexts["lh_gate_failed"]
        let d1 = Date().addingTimeInterval(90.0)
        while Date() < d1 {
            if phase1Passed.exists || phase1Failed.exists { break }
            Thread.sleep(forTimeInterval: 0.4)
        }
        attachMilestoneScreenshot(named: "lh_gate_ios_phase1_pre_sigkill")
        XCTAssertFalse(phase1Failed.exists, "iOS Long-Horizon Gate Phase 1 failed before OS SIGKILL")
        XCTAssertTrue(phase1Passed.exists, "Timed out waiting for lh_gate_phase1_passed")

        // Real OS process death (`SIGKILL`) before final response ack!
        appPhase1.terminate()
        Thread.sleep(forTimeInterval: 1.0)

        // Launch #2: Post-SIGKILL reconciliation + stale-completion fence + multi-cycle soak + cancel + a11y
        let appPhase2 = XCUIApplication()
        appPhase2.launchArguments = [
            "--selfware-long-horizon-gate",
            "--selfware-lh-phase=2",
            "--selfware-lh-run-id=\(runId)",
        ]
        appPhase2.launch()

        let allPassed = appPhase2.staticTexts["lh_gate_all_passed"]
        let phase2Failed = appPhase2.staticTexts["lh_gate_failed"]
        let d2 = Date().addingTimeInterval(120.0)
        while Date() < d2 {
            if allPassed.exists || phase2Failed.exists { break }
            Thread.sleep(forTimeInterval: 0.4)
        }
        attachMilestoneScreenshot(named: "lh_gate_ios_phase2_certified")
        XCTAssertFalse(phase2Failed.exists, "iOS Long-Horizon Gate Phase 2 failed after real OS process death")
        XCTAssertTrue(allPassed.exists, "Expected lh_gate_all_passed on physical iOS device")
        XCTAssertFalse(allPassed.label.isEmpty, "Accessibility label must be non-empty on verified status badge")
        if let rawReceipt = allPassed.value as? String, !rawReceipt.isEmpty {
            let chunkSize = 600
            let chars = Array(rawReceipt)
            let total = max(1, (chars.count + chunkSize - 1) / chunkSize)
            for i in 0..<total {
                let start = i * chunkSize
                let end = min(chars.count, (i + 1) * chunkSize)
                let piece = String(chars[start..<end])
                print("SELFWARE_LONG_HORIZON_GATE_CHUNK:\(i)/\(total):\(piece)")
            }
        }
    }
}
