import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class EndpointEnablementStudioTests: XCTestCase {

    func testEndpointRadarDiscoversAllSixTiersAndEnforcesEe1PerOriginCredentialIsolation() {
        var state = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 2_400)
        XCTAssertEqual(state.postureBadgeLabel, "AIR-GAP · 0 B CLOUD")
        XCTAssertEqual(state.domainLoraLabel, "lora-domain-endpoint-enablement (3.82 MB)")
        XCTAssertEqual(state.discoveredEndpoints.count, 6)
        XCTAssertTrue(state.ee1CredentialIsolationVerified)

        state = EndpointEnablementEvaluator.scanEndpoints(state)
        XCTAssertEqual(state.radarScanCount, 1)
        XCTAssertTrue(state.radarSummary.contains("Radar pass #1"))
        XCTAssertEqual(state.discoveredEndpoints.count, 6)

        let names = state.discoveredEndpoints.map(\.displayName)
        XCTAssertTrue(names.contains("In-Process Rust (:8787)"))
        XCTAssertTrue(names.contains("Ollama (:11434)"))
        XCTAssertTrue(names.contains("LM Studio (:1234)"))
        XCTAssertTrue(names.contains { $0.hasPrefix("llama-server / MLX") })
        XCTAssertTrue(names.contains("LAN Workstation mTLS (RFC1918)"))
        XCTAssertTrue(names.contains("OpenRouter ZDR (/api/v1)"))

        for ep in state.discoveredEndpoints {
            XCTAssertGreaterThanOrEqual(ep.contextLength, 8_192)
            XCTAssertTrue(ep.functionCalling)
            if ep.privacyTier == .tier3HybridZdr {
                XCTAssertEqual(ep.reachability, .blockedByAirGap)
                XCTAssertEqual(ep.latencyMs, 0.0, accuracy: 0.001)
            } else {
                XCTAssertGreaterThan(ep.latencyMs, 0.0)
            }
        }

        // EE1 negative check: duplicate origin or shared credential scope must fail isolation check
        let collidingScope = [
            state.discoveredEndpoints[0],
            DiscoveredEndpointRecord(
                endpointId: "colliding_ep",
                displayName: "Colliding Scope",
                originTuple: "http://127.0.0.1:9999",
                credentialScopeId: state.discoveredEndpoints[0].credentialScopeId,
                privacyTier: .tier1Loopback,
                contextLength: 8_192,
                functionCalling: true,
                latencyMs: 2.0,
                reachability: .ready
            ),
        ]
        XCTAssertFalse(EndpointEnablementEvaluator.verifyPerOriginCredentialIsolation(collidingScope))
    }

    func testLocalStackSpawnerEnforcesEe3LoopbackBindFourBitKvLockJetsamAdmissionAndHealthReady() {
        XCTAssertEqual(LocalInferenceRuntimeKind.allCases.count, 5)
        XCTAssertEqual(LocalInferenceModelKind.allCases.count, 4)

        var state = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 2_400)
        XCTAssertFalse(state.spawner.isRunning)
        XCTAssertTrue(state.spawner.kvFourBitLocked)

        // EE3 negative check: wildcard 0.0.0.0 or LAN bind must be rejected fail-closed
        XCTAssertFalse(EndpointEnablementEvaluator.isStrictLoopbackBind("0.0.0.0"))
        XCTAssertFalse(EndpointEnablementEvaluator.isStrictLoopbackBind("192.168.1.42"))
        XCTAssertTrue(EndpointEnablementEvaluator.isStrictLoopbackBind("127.0.0.1"))

        let refusedWildcard = EndpointEnablementEvaluator.spawnLocalStack(state, requestedBindHost: "0.0.0.0")
        XCTAssertEqual(refusedWildcard.spawner.healthState, .refusedBind)
        XCTAssertFalse(refusedWildcard.spawner.isRunning)
        XCTAssertTrue(refusedWildcard.spawner.summary.contains(EndpointEnablementConstants.loopbackWildcardRefusalCode))

        // Select MLX Server + Ouro-1.4B Looped: unverified spawn without a /health receipt MUST NOT reach READY
        state = EndpointEnablementEvaluator.selectRuntime(.mlxServer, on: state)
        state = EndpointEnablementEvaluator.selectModel(.ouro1_4bLooped, on: state)
        XCTAssertTrue(state.spawner.jetsamAdmissionFitsLocally)

        let unverifiedSpawn = EndpointEnablementEvaluator.spawnLocalStack(state)
        XCTAssertFalse(unverifiedSpawn.spawner.isRunning)
        XCTAssertEqual(unverifiedSpawn.spawner.healthState, .unverifiedNoReceipt)
        XCTAssertTrue(unverifiedSpawn.spawner.summary.contains("UNVERIFIED[missing_health_receipt]"))

        let errorReceiptSpawn = EndpointEnablementEvaluator.spawnLocalStack(
            state,
            healthReceipt: LocalStackHealthReceipt(
                verified: false,
                bindHost: "127.0.0.1",
                port: 8080,
                httpStatusCode: 503,
                measuredLatencyMs: 3.1,
                receiptSource: "loopback_health_probe",
                errorDetail: "Connection refused on 127.0.0.1:8080"
            )
        )
        XCTAssertFalse(errorReceiptSpawn.spawner.isRunning)
        XCTAssertEqual(errorReceiptSpawn.spawner.healthState, .unverifiedNoReceipt)

        // Verified non-error /health 200 receipt on 127.0.0.1:8080 advances to READY with measured latency
        let verifiedMlxReceipt = LocalStackHealthReceipt(
            verified: true,
            bindHost: "127.0.0.1",
            port: 8080,
            httpStatusCode: 200,
            measuredLatencyMs: 4.75,
            receiptSource: "loopback_http_health_200"
        )
        state = EndpointEnablementEvaluator.spawnLocalStack(state, healthReceipt: verifiedMlxReceipt)
        XCTAssertTrue(state.spawner.isRunning)
        XCTAssertEqual(state.spawner.healthState, .ready)
        XCTAssertEqual(state.spawner.bindHost, "127.0.0.1")
        XCTAssertTrue(state.spawner.kvFourBitLocked)
        XCTAssertEqual(state.spawner.bootLatencyMs, 4.75, accuracy: 0.001)
        XCTAssertEqual(state.spawner.activeHealthUrl, "http://127.0.0.1:8080/health")
        XCTAssertTrue(state.spawner.healthState.badgeLabel.contains("READY"))
        XCTAssertTrue(state.spawner.summary.contains("/health READY"))

        // Qwen4-35B-A3B GSQ-RCO --ple admission flagging on tight 1200 MB Jetsam budget
        var tightPhone = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 1_200)
        tightPhone = EndpointEnablementEvaluator.selectModel(.qwen4_35bA3bGsqRcoPle, on: tightPhone)
        XCTAssertFalse(tightPhone.spawner.jetsamAdmissionFitsLocally)
        XCTAssertTrue(tightPhone.spawner.jetsamMeterText.contains("--ple STREAM / LAN ADVISED"))

        // Stop stack -> clean drain
        state = EndpointEnablementEvaluator.stopLocalStack(state)
        XCTAssertFalse(state.spawner.isRunning)
        XCTAssertEqual(state.spawner.healthState, .stopped)
        XCTAssertTrue(state.spawner.healthState.badgeLabel.contains("STOPPED"))
    }

    func testOpenRouterSmartBrokerEnforcesEe2AirGapBlockAndHybridZdrZeroPlaintextKey() {
        var state = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 2_400)

        // 1. Air-Gap Hard Lock blocks OpenRouter with exact refusal code
        state = EndpointEnablementEvaluator.connectOpenRouter(state)
        XCTAssertEqual(state.openRouter.connectionStatus, .refusedAirGapBlocked)
        XCTAssertEqual(state.openRouter.statusBadgeLabel, "REFUSED[openrouter_airgap_blocked]")
        XCTAssertTrue(state.openRouter.summary.contains("REFUSED[openrouter_airgap_blocked]"))
        XCTAssertTrue(state.openRouter.connectedCatalogModels.isEmpty)
        XCTAssertEqual(state.openRouter.plaintextKeyPersistedBytes, 0)
        XCTAssertEqual(state.cloudEgressBytesInAirGap, 0)

        // 2. Toggle to Hybrid ZDR Airlock, then test disarming ZDR data_collection="deny" -> refused
        state = EndpointEnablementEvaluator.toggleAirGapPosture(state)
        XCTAssertFalse(state.airGapLocked)
        XCTAssertEqual(state.postureBadgeLabel, "HYBRID ZDR AIRLOCK")

        var missingZdrGate = state
        missingZdrGate.openRouter.zdrDataCollectionDeny = false
        missingZdrGate = EndpointEnablementEvaluator.connectOpenRouter(missingZdrGate)
        XCTAssertEqual(missingZdrGate.openRouter.connectionStatus, .refusedZdrGateIncomplete)
        XCTAssertEqual(missingZdrGate.openRouter.statusBadgeLabel, "REFUSED[openrouter_zdr_gate_incomplete]")

        var missingPiiGate = state
        missingPiiGate.openRouter.l3PiiRedactionArmed = false
        missingPiiGate = EndpointEnablementEvaluator.connectOpenRouter(missingPiiGate)
        XCTAssertEqual(missingPiiGate.openRouter.connectionStatus, .refusedZdrGateIncomplete)

        // 3. Connect with all 4 Hybrid ZDR Airlock gates armed -> tool-capable catalog + 0 B key persisted
        state = EndpointEnablementEvaluator.connectOpenRouter(state)
        XCTAssertEqual(state.openRouter.connectionStatus, .connectedZdr)
        XCTAssertEqual(state.openRouter.statusBadgeLabel, "CONNECTED · ZDR + 0 B KEY")
        XCTAssertEqual(state.openRouter.connectedCatalogModels.count, 3)
        XCTAssertEqual(state.openRouter.plaintextKeyPersistedBytes, 0)
        XCTAssertTrue(state.openRouter.summary.contains("data_collection=\"deny\""))
        XCTAssertTrue(state.openRouter.summary.contains("0 B plaintext key persisted"))

        // 4. Re-engaging Air-Gap Hard Lock immediately severs OpenRouter session
        state = EndpointEnablementEvaluator.toggleAirGapPosture(state)
        XCTAssertTrue(state.airGapLocked)
        XCTAssertEqual(state.openRouter.connectionStatus, .disconnectedAirGap)
        XCTAssertTrue(state.openRouter.connectedCatalogModels.isEmpty)
    }

    func testRoutingMatrixEnforcesEe4SwcfgUndoRollbackEe5VaultLocalLockAndEe6FourHopAcyclicFailover() {
        var state = EndpointEnablementStudioState(airGapLocked: false, jetsamBudgetMb: 2_400)
        state = EndpointEnablementEvaluator.connectOpenRouter(state)
        XCTAssertEqual(state.openRouter.connectionStatus, .connectedZdr)

        // EE5: Vault L3 / Warden MUST remain strictly local even when OpenRouter ZDR is connected
        let vaultAssignment = state.routing.assignments.first { $0.role == .vaultL3Warden }
        XCTAssertNotNil(vaultAssignment)
        XCTAssertEqual(vaultAssignment?.lockedLocalEe5, true)
        XCTAssertEqual(vaultAssignment?.privacyTier, .tier0InProcess)
        XCTAssertEqual(vaultAssignment?.endpointOrigin, "http://127.0.0.1:8787")

        // EE5 negative test: attempting to assign Tier-3 cloud/broker endpoint to Vault L3 / Warden fails closed
        let attempt = EndpointEnablementEvaluator.attemptAssignWorkloadRoute(
            role: .vaultL3Warden,
            tier: .tier3HybridZdr,
            modelAlias: "illegal_cloud_vault",
            modelDisplay: "Cloud Broker",
            endpointOrigin: "https://openrouter.ai/api/v1",
            on: state
        )
        XCTAssertFalse(attempt.accepted)
        XCTAssertEqual(attempt.refusalCode, EndpointEnablementConstants.vaultCloudRouteRefusalCode)

        // EE6: 4-hop acyclic failover chain validation
        XCTAssertEqual(state.routing.failoverChainHops.count, 4)
        XCTAssertTrue(state.routing.failoverIsAcyclic)
        let cyclicCheck = EndpointEnablementEvaluator.validateAcyclicFailoverChain([
            "OpenRouter ZDR (/api/v1)",
            "LAN Workstation mTLS (RFC1918)",
            "OpenRouter ZDR (/api/v1)",
        ])
        XCTAssertFalse(cyclicCheck.isValid)
        XCTAssertEqual(cyclicCheck.errorCode, EndpointEnablementConstants.cyclicFailoverRefusalCode)

        let overHopCheck = EndpointEnablementEvaluator.validateAcyclicFailoverChain(["h1", "h2", "h3", "h4", "h5"])
        XCTAssertFalse(overHopCheck.isValid)

        // EE4: Zero plaintext secrets in TOML + secret sanitizer + swcfg_undo_* rollback
        XCTAssertFalse(EndpointEnablementEvaluator.containsPlaintextSecret(state.routing.tomlPreview))
        XCTAssertTrue(state.routing.tomlPreview.contains("api_key_keychain = \"keychain://design.selfware.openrouter/api_key\""))
        XCTAssertTrue(state.routing.tomlPreview.contains("data_collection = \"deny\""))

        let leakedSample = "api_key = \"sk-or-v1-abcdef0123456789secret\""
        XCTAssertTrue(EndpointEnablementEvaluator.containsPlaintextSecret(leakedSample))
        let scrubbed = EndpointEnablementEvaluator.sanitizeTomlSecrets(leakedSample)
        XCTAssertFalse(EndpointEnablementEvaluator.containsPlaintextSecret(scrubbed))
        XCTAssertTrue(scrubbed.contains("keychain://"))

        let baselineToml = state.routing.tomlPreview
        XCTAssertFalse(state.routing.canUndo)

        state = EndpointEnablementEvaluator.registerInSelfwareToml(state)
        XCTAssertTrue(state.routing.canUndo)
        XCTAssertEqual(state.routing.undoDepth, 1)
        XCTAssertEqual(state.routing.lastUndoToken, "swcfg_undo_0001")
        XCTAssertTrue(state.routing.statusBadgeLabel.contains("swcfg_undo_0001"))

        state = EndpointEnablementEvaluator.selectModel(.functionGemma270mV5_1, on: state)
        state = EndpointEnablementEvaluator.spawnLocalStack(
            state,
            healthReceipt: LocalStackHealthReceipt(
                verified: true,
                bindHost: "127.0.0.1",
                port: state.spawner.selectedRuntime.defaultPort,
                httpStatusCode: 200,
                measuredLatencyMs: 2.1,
                receiptSource: "ffi_in_process_probe_and_ledger"
            )
        )
        state = EndpointEnablementEvaluator.registerInSelfwareToml(state)
        XCTAssertEqual(state.routing.undoDepth, 2)
        XCTAssertEqual(state.routing.lastUndoToken, "swcfg_undo_0002")

        // Roll back swcfg_undo_0002 then swcfg_undo_0001
        state = EndpointEnablementEvaluator.undoTomlRegistration(state)
        XCTAssertEqual(state.routing.undoDepth, 1)
        XCTAssertTrue(state.routing.statusBadgeLabel.contains("ROLLED BACK · swcfg_undo_0002"))

        state = EndpointEnablementEvaluator.undoTomlRegistration(state)
        XCTAssertFalse(state.routing.canUndo)
        XCTAssertEqual(state.routing.tomlPreview, baselineToml)
        XCTAssertTrue(state.routing.statusBadgeLabel.contains("ROLLED BACK · swcfg_undo_0001"))
    }

    func testP2VisualPolishDualRingUnfilledTracksAndDisabledUndoExceed3To1WcagContrastInLightAndDark() {
        let lightPanelAlt = SelfwarePalette.lightPanelAltHex.hex
        let lightPanel = SelfwarePalette.lightPanelHex.hex
        let darkPanelAlt = SelfwarePalette.darkPanelAltHex.hex
        let darkPanel = SelfwarePalette.darkPanelHex.hex

        // Light Mode >= 3.0:1 WCAG 1.4.11 non-text contrast checks (Dual-Ring 0/100 tracks + disabled Undo border & label)
        for lightBg in [lightPanelAlt, lightPanel] {
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.lightDualRingOuterTrackHex.hex,
                    backgroundHex: lightBg
                ),
                3.0,
                "Light outer Dual-Ring track failed >= 3.0:1 against \(lightBg)"
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.lightDualRingInnerTrackHex.hex,
                    backgroundHex: lightBg
                ),
                3.0,
                "Light inner Dual-Ring track failed >= 3.0:1 against \(lightBg)"
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.lightDisabledBorderHex.hex,
                    backgroundHex: lightBg
                ),
                3.0,
                "Light disabled Undo border failed >= 3.0:1 against \(lightBg)"
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.lightDisabledLabelHex.hex,
                    backgroundHex: lightBg
                ),
                3.0,
                "Light disabled Undo label failed >= 3.0:1 against \(lightBg)"
            )
        }

        // Dark Mode >= 3.0:1 WCAG 1.4.11 non-text contrast checks
        for darkBg in [darkPanelAlt, darkPanel] {
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.darkDualRingOuterTrackHex.hex,
                    backgroundHex: darkBg
                ),
                3.0,
                "Dark outer Dual-Ring track failed >= 3.0:1 against \(darkBg)"
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.darkDualRingInnerTrackHex.hex,
                    backgroundHex: darkBg
                ),
                3.0,
                "Dark inner Dual-Ring track failed >= 3.0:1 against \(darkBg)"
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.darkDisabledBorderHex.hex,
                    backgroundHex: darkBg
                ),
                3.0,
                "Dark disabled Undo border failed >= 3.0:1 against \(darkBg)"
            )
            XCTAssertGreaterThanOrEqual(
                FreshStylesMaterialKit.wcagContrastRatio(
                    foregroundHex: SelfwareVisualPolishTokens.darkDisabledLabelHex.hex,
                    backgroundHex: darkBg
                ),
                3.0,
                "Dark disabled Undo label failed >= 3.0:1 against \(darkBg)"
            )
        }
    }

    @MainActor
    func testStudioSheetViewModelAndAdaptiveBentoRenderFrom375ptIphone16eTo1024ptIpadAirWithZeroOverflow() throws {
        let vm = EndpointEnablementStudioViewModel(airGapHardLock: true)
        vm.scanEndpoints()
        XCTAssertEqual(vm.state.radarScanCount, 1)
        // Without a live FFI client or /health receipt, spawnStack holds in .unverifiedNoReceipt
        vm.spawnStack()
        XCTAssertFalse(vm.state.spawner.isRunning)
        XCTAssertEqual(vm.state.spawner.healthState, .unverifiedNoReceipt)
        // Supplying a real verified health receipt transitions spawner to .ready
        vm.spawnStack(
            explicitReceipt: LocalStackHealthReceipt(
                verified: true,
                bindHost: "127.0.0.1",
                port: vm.state.spawner.selectedRuntime.defaultPort,
                httpStatusCode: 200,
                measuredLatencyMs: 1.85,
                receiptSource: "ffi_in_process_probe_and_ledger"
            )
        )
        XCTAssertTrue(vm.state.spawner.isRunning)
        vm.connectOpenRouter()
        XCTAssertEqual(vm.state.openRouter.connectionStatus, .refusedAirGapBlocked)
        vm.toggleAirGap()
        vm.connectOpenRouter()
        XCTAssertEqual(vm.state.openRouter.connectionStatus, .connectedZdr)
        vm.registerToml()
        XCTAssertTrue(vm.state.routing.canUndo)
        vm.undoToml()
        XCTAssertFalse(vm.state.routing.canUndo)
        vm.verifyMultimodelMix()
        XCTAssertTrue(vm.state.multimodelMix.verified)

        // Render EndpointEnablementStudioSheet across 360pt, 375pt (iPhone 16e), 704pt (iPad .page sheet), and 1024pt (13" iPad Air)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            for widthPt in [360.0, 375.0, 704.0, 1024.0] {
                let view = EndpointEnablementStudioSheet(initialState: vm.state, airGapHardLock: vm.state.airGapLocked)
                    .selfwareAdaptivePageSheetSizing()
                    .environment(\.colorScheme, scheme)
                    .frame(width: widthPt, height: 920)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2.0
                let cgImg = try XCTUnwrap(renderer.cgImage, "Expected EndpointEnablementStudioSheet to render at \(widthPt)pt \(scheme)")
                XCTAssertLessThanOrEqual(CGFloat(cgImg.width) / 2.0, widthPt + 1.0)
            }
        }

        // Also verify P2 + P4 polished Singularity Journey (Lv.1 0/100) and Model Health sheets render cleanly at 375pt Light Mode
        let singularityLight = SovereignSingularityJourneySheet(
            initialPreset: .freshAwakenedGuest,
            airGapHardLock: false
        )
            .environment(\.colorScheme, .light)
            .frame(width: 375.0, height: 860.0)
        let singRenderer = ImageRenderer(content: singularityLight)
        singRenderer.scale = 2.0
        let singImg = try XCTUnwrap(singRenderer.cgImage)
        XCTAssertLessThanOrEqual(CGFloat(singImg.width) / 2.0, 376.0)

        let healthLight = SovereignModelHealthSheet()
            .environment(\.colorScheme, .light)
            .frame(width: 375.0, height: 860.0)
        let healthRenderer = ImageRenderer(content: healthLight)
        healthRenderer.scale = 2.0
        let healthImg = try XCTUnwrap(healthRenderer.cgImage)
        XCTAssertLessThanOrEqual(CGFloat(healthImg.width) / 2.0, 376.0)
    }

    func testSection5LocalMultimodelMixAnd16LoraSoupVerifierChecksCoResidencyQuarantineAndFailClosedGuards() {
        var state = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 2_400)
        XCTAssertFalse(state.multimodelMix.verified)
        XCTAssertEqual(state.multimodelMix.layers.count, 5)

        let titles = state.multimodelMix.layers.map(\.title)
        XCTAssertTrue(titles.contains("Calm-Launch + 3 DSP 233.2 MiB"))
        XCTAssertTrue(titles.contains("FG270M v7 + 16-LoRA Soup (alpha*=0.4278)"))
        XCTAssertTrue(titles.contains("Qwen3.5-0.8B Q4_K_M / Ouro-1.4B 4-bit KV"))
        XCTAssertTrue(titles.contains("Silero-VAD -> Whisper/Moonshine -> Mirage-51M Quarantine Fence"))
        XCTAssertTrue(titles.contains("9/9 Frontier & Nano Banana Kinetic Apps Ready · 0 B Cloud"))

        // 1. >= 6 GB tier (2400 MB Jetsam budget) -> Simultaneous 781.46 MiB + 16/16 LoRA receipt
        state = EndpointEnablementEvaluator.verifyLocalMultimodelMix(state)
        XCTAssertTrue(state.multimodelMix.verified)
        XCTAssertEqual(state.multimodelMix.verifyCount, 1)
        XCTAssertEqual(state.multimodelMix.coResidencyMode, .simultaneousInRam)
        XCTAssertEqual(state.multimodelMix.activeRamMiB, 781.46, accuracy: 0.001)
        XCTAssertEqual(state.multimodelMix.statusBadgeLabel, "VERIFIED · 16/16 LORA · 0 B")
        XCTAssertTrue(state.multimodelMix.receiptSummary.contains("781.46 MiB"))
        XCTAssertTrue(state.multimodelMix.receiptSummary.contains("233.17/250.00 MiB"))
        XCTAssertTrue(state.multimodelMix.receiptSummary.contains("16/16 LoRA Soup alpha*=0.4278"))
        XCTAssertTrue(state.multimodelMix.receiptSummary.contains("9/9 G1..G9 Ready"))
        XCTAssertEqual(state.cloudEgressBytesInAirGap, 0)

        // 2. 3-4 GB tight Jetsam non-NFC iPad/tablet (1400 MB) -> Sequential turboquant_k3v2 595.85 MiB + Ouro L=2 + Optical QR
        var tightTablet = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 1_400)
        tightTablet = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            tightTablet,
            thermalLevel: 2,
            nonNfcTablet: true
        )
        XCTAssertTrue(tightTablet.multimodelMix.verified)
        XCTAssertEqual(tightTablet.multimodelMix.coResidencyMode, .sequentialDemandPaged4BitKv)
        XCTAssertEqual(tightTablet.multimodelMix.activeRamMiB, 595.85, accuracy: 0.001)
        XCTAssertTrue(tightTablet.multimodelMix.receiptSummary.contains("turboquant_k3v2"))
        XCTAssertTrue(tightTablet.multimodelMix.receiptSummary.contains("Ouro L=2"))
        XCTAssertTrue(tightTablet.multimodelMix.receiptSummary.contains("Optical QR Fallback"))

        // 3. Fail-closed guards: Quarantined LFM3, < 48 kHz Nyquist, and < 700 MB HWI1 floor
        let quarantined = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            state,
            quarantinedSlotRequested: true
        )
        XCTAssertFalse(quarantined.multimodelMix.verified)
        XCTAssertEqual(quarantined.multimodelMix.coResidencyMode, .blockedQuarantinedOrInsufficientRam)
        XCTAssertEqual(quarantined.multimodelMix.statusBadgeLabel, EndpointEnablementConstants.quarantinedLfm3RefusalCode)

        let sub48k = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            state,
            audioSampleRateHz: 16_000
        )
        XCTAssertFalse(sub48k.multimodelMix.verified)
        XCTAssertEqual(sub48k.multimodelMix.statusBadgeLabel, EndpointEnablementConstants.sub48KhzNyquistRefusalCode)

        let lowRamRefused = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 640)
        )
        XCTAssertFalse(lowRamRefused.multimodelMix.verified)
        XCTAssertEqual(lowRamRefused.multimodelMix.statusBadgeLabel, EndpointEnablementConstants.insufficientMixRamRefusalCode)
    }
}
