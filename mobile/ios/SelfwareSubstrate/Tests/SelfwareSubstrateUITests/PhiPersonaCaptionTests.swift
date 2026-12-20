import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class PhiPersonaCaptionTests: XCTestCase {
    func testPhiPersonaVoiceHookPrePromptsToneHintsAndSpeculativeAcks() {
        var prePrompts = Set<String>()
        var toneHints = Set<String>()
        var acks = Set<String>()

        for persona in PersonaId.allCases {
            let prompt = PhiPersonaVoiceHook.systemPrePrompt(for: persona)
            let tone = PhiPersonaVoiceHook.toneHint(for: persona)
            let ack = PhiPersonaVoiceHook.speculativeAcknowledgment(
                persona: persona,
                instruction: "Become a private migraine tracker",
                appTitle: nil,
                isAirgapped: true,
                isNeuralLive: false
            )

            XCTAssertFalse(prompt.isEmpty)
            XCTAssertFalse(tone.isEmpty)
            XCTAssertFalse(ack.isEmpty)
            XCTAssertFalse(prompt.contains("http://"))
            XCTAssertFalse(prompt.contains("https://"))

            if persona == .sable {
                XCTAssertFalse(prompt.contains("!"))
                XCTAssertFalse(tone.contains("!"))
                XCTAssertFalse(ack.contains("!"))
            }

            prePrompts.insert(prompt)
            toneHints.insert(tone)
            acks.insert(ack)
        }

        XCTAssertEqual(prePrompts.count, 3)
        XCTAssertEqual(toneHints.count, 3)
        XCTAssertEqual(acks.count, 3)
    }

    @MainActor
    func testCoordinatorPersonaSwitchingAndScreenStateCopyRendering() {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-persona-ui-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try? fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: tempDir)
        }

        let coordinator = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        XCTAssertEqual(coordinator.activePersona, .elaineFox)

        var launcherCaptions = Set<String>()
        var privacyCaptions = Set<String>()
        var compactHints = Set<String>()

        for persona in PersonaId.allCases {
            coordinator.setPersona(persona)
            XCTAssertEqual(coordinator.activePersona, persona)
            XCTAssertEqual(coordinator.activePersonaProfile.id, persona)
            XCTAssertEqual(
                coordinator.activePersonaSystemPrePrompt,
                PhiPersonaVoiceHook.systemPrePrompt(for: persona)
            )

            let launcherCopy = coordinator.currentPersonaCopy(screen: .launcher, state: .idle)
            let privacyCopy = coordinator.currentPersonaCopy(screen: .privacy, state: .activePeripheral)
            let orbCopy = coordinator.currentPersonaCopy(screen: .orbCompact, state: .skepticalError)

            XCTAssertEqual(launcherCopy.personaId, persona)
            XCTAssertLessThanOrEqual(launcherCopy.caption.count, 110)
            XCTAssertLessThanOrEqual(privacyCopy.caption.count, 110)
            XCTAssertLessThanOrEqual(orbCopy.compactHint.count, 36)

            launcherCaptions.insert(launcherCopy.caption)
            privacyCaptions.insert(privacyCopy.caption)
            compactHints.insert(orbCopy.compactHint)
        }

        XCTAssertEqual(launcherCaptions.count, 3)
        XCTAssertEqual(privacyCaptions.count, 3)
        XCTAssertEqual(compactHints.count, 3)
    }

    @MainActor
    func testPhiPersonaPickerCaptionAndCompactOrbHintPillRenderCleanly() {
        for scheme in [ColorScheme.dark, ColorScheme.light] {
            for persona in PersonaId.allCases {
                let output = SelfwarePersonaFallback.renderCopy(
                    PersonaCopyContext(
                        personaId: persona,
                        screen: .launcher,
                        state: .idle,
                        isAirgapped: true,
                        isNeuralLive: false
                    )
                )

                let stack = VStack(spacing: 10) {
                    PhiPersonaPickerView(selectedPersona: persona, onSelect: { _ in })
                    PhiPersonaCaptionView(output: output, style: .hero, isAirgapped: true, showTagline: true)
                    PhiCompactOrbHintPill(output: output)
                }
                .padding(12)
                .frame(width: 340)
                .background(scheme == .dark ? Color(red: 0.04, green: 0.05, blue: 0.06) : Color(red: 0.97, green: 0.98, blue: 0.98))
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: stack)
                renderer.scale = 2.0
                XCTAssertNotNil(renderer.cgImage, "Expected rendered persona UI image for \(persona) in \(scheme)")
            }
        }
    }

    func testWcag21ContrastRatiosMeetAaAcrossLightAndDarkSurfaces() {
        func contrastRatio(_ fg: HexColor, _ bg: HexColor) -> Double {
            let l1 = fg.relativeLuminance
            let l2 = bg.relativeLuminance
            return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)
        }

        func blend(_ fg: HexColor, over bg: HexColor, alpha: Double) -> HexColor {
            HexColor(
                red: alpha * fg.red + (1.0 - alpha) * bg.red,
                green: alpha * fg.green + (1.0 - alpha) * bg.green,
                blue: alpha * fg.blue + (1.0 - alpha) * bg.blue,
                hex: "#BLEND"
            )
        }

        let lightPrimary = HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
        let darkPrimary = HexColor(red: 0.945, green: 0.961, blue: 0.976, hex: "#F1F5F9")

        let lightSurfaces: [(String, HexColor)] = [
            ("lightCanvas", SelfwarePalette.lightCanvasHex),
            ("lightPanel", SelfwarePalette.lightPanelHex),
            ("lightPanelAlt", SelfwarePalette.lightPanelAltHex),
        ]
        let lightInks: [(String, HexColor, HexColor)] = [
            ("textPrimary", lightPrimary, lightPrimary),
            ("textMuted", SelfwarePalette.lightTextMutedHex, SelfwarePalette.lightTextMutedHex),
            ("chromeAccentInk", SelfwarePalette.lightChromeAccentInkHex, SelfwarePalette.lightChromeAccentHex),
            ("statusVerifiedInk", SelfwarePalette.lightStatusVerifiedInkHex, SelfwarePalette.lightStatusVerifiedHex),
            ("statusBlockedInk", SelfwarePalette.lightStatusBlockedInkHex, SelfwarePalette.lightStatusBlockedHex),
            ("statusPartialInk", SelfwarePalette.lightStatusPartialInkHex, HexColor(red: 0.851, green: 0.467, blue: 0.024, hex: "#D97706")),
        ]

        for (inkName, ink, tintBase) in lightInks {
            for (surfaceName, bg) in lightSurfaces {
                let ratio = contrastRatio(ink, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "Light \(inkName) (\(ink.hex)) on \(surfaceName) (\(bg.hex)) contrast \(ratio) < 4.5"
                )
            }
            let badgeBg = blend(tintBase, over: SelfwarePalette.lightCanvasHex, alpha: 0.14)
            let badgeRatio = contrastRatio(ink, badgeBg)
            XCTAssertGreaterThanOrEqual(
                badgeRatio,
                4.5,
                "Light badge \(inkName) (\(ink.hex)) on 14% tint contrast \(badgeRatio) < 4.5"
            )
        }

        let darkSurfaces: [(String, HexColor)] = [
            ("darkCanvas", SelfwarePalette.darkCanvasHex),
            ("darkPanel", SelfwarePalette.darkPanelHex),
            ("darkPanelAlt", SelfwarePalette.darkPanelAltHex),
        ]
        let darkInks: [(String, HexColor)] = [
            ("textPrimary", darkPrimary),
            ("textMuted", SelfwarePalette.darkTextMutedHex),
            ("chromeAccentInk", SelfwarePalette.darkChromeAccentHex),
            ("statusVerifiedInk", SelfwarePalette.darkStatusVerifiedHex),
            ("statusBlockedInk", SelfwarePalette.darkStatusBlockedHex),
            ("statusPartialInk", SelfwarePalette.darkStatusPartialHex),
        ]

        for (inkName, ink) in darkInks {
            for (surfaceName, bg) in darkSurfaces {
                let ratio = contrastRatio(ink, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "Dark \(inkName) (\(ink.hex)) on \(surfaceName) (\(bg.hex)) contrast \(ratio) < 4.5"
                )
            }
            let badgeBg = blend(ink, over: SelfwarePalette.darkCanvasHex, alpha: 0.14)
            let badgeRatio = contrastRatio(ink, badgeBg)
            XCTAssertGreaterThanOrEqual(
                badgeRatio,
                4.5,
                "Dark badge \(inkName) (\(ink.hex)) on 14% tint contrast \(badgeRatio) < 4.5"
            )
        }

        // Verify PhiPersonaAccent.textColor resolves distinctly for all 3 personas.
        let personaColors = Set(PersonaId.allCases.map { PhiPersonaAccent.textColor(for: $0) })
        XCTAssertEqual(personaColors.count, 3)
    }

    #if DEBUG
    @MainActor
    func testDebugCalmModeToggleOnCoordinator() {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent("selfware-calm-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try? fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock { try? fm.removeItem(at: tempDir) }

        let coordinator = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        XCTAssertFalse(coordinator.debugForceCalmMode)
        coordinator.debugForceCalmMode = true
        XCTAssertTrue(coordinator.debugForceCalmMode)
    }
    #endif

    @MainActor
    func testStreamingAndVoiceBannerAccentInkMeetsWcagAaInLightAndDarkModes() {
        let lightSurfaces: [(String, HexColor)] = [
            ("lightPanelAlt", SelfwarePalette.lightPanelAltHex),
            ("lightCanvas", SelfwarePalette.lightCanvasHex),
            ("lightPanel", SelfwarePalette.lightPanelHex),
        ]
        let darkSurfaces: [(String, HexColor)] = [
            ("darkPanelAlt", SelfwarePalette.darkPanelAltHex),
            ("darkCanvas", SelfwarePalette.darkCanvasHex),
            ("darkPanel", SelfwarePalette.darkPanelHex),
        ]

        let candidateAccents: [String?] = [
            nil,
            "#3B82F6",
            "#60A5FA",
            "#10B981",
            "#F59E0B",
            "#7C3AED",
            "#EC4899",
            "#1D4ED8",
        ]

        for accentHex in candidateAccents {
            let lightInk = SubstrateAppCoordinator.accessibleAccentInkHex(
                forAccentHex: accentHex,
                colorScheme: .light
            )
            for (surfaceName, bg) in lightSurfaces {
                let ratio = SubstrateAppCoordinator.wcagContrastRatio(lightInk, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "Light banner ink \(lightInk.hex) for accent \(accentHex ?? "nil") on \(surfaceName) (\(bg.hex)) contrast \(ratio) < 4.5"
                )
            }

            let darkInk = SubstrateAppCoordinator.accessibleAccentInkHex(
                forAccentHex: accentHex,
                colorScheme: .dark
            )
            for (surfaceName, bg) in darkSurfaces {
                let ratio = SubstrateAppCoordinator.wcagContrastRatio(darkInk, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "Dark banner ink \(darkInk.hex) for accent \(accentHex ?? "nil") on \(surfaceName) (\(bg.hex)) contrast \(ratio) < 4.5"
                )
            }
        }
    }

    @MainActor
    func testReinitializePrivacyModePreservesNonDefaultPersonaOnUnderlyingClient() throws {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-reinit-persona-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        final class ClientBox: @unchecked Sendable {
            var clients: [SelfwareCoreClient] = []
        }
        let box = ClientBox()
        addTeardownBlock {
            for c in box.clients {
                c.destroy()
            }
            try? fm.removeItem(at: tempDir)
        }

        let factory: (PrivacyMode) -> Result<any SelfwareSubstrateManaging, Error> = { mode in
            let keychain = SelfwareKeychainVaultKey(
                service: "design.selfware.substrate.reinit-tests.\(UUID().uuidString)",
                account: "reinit-aes256-key"
            )
            return Result {
                let c = try SelfwareCoreClient(
                    modelsDirectory: modelsDir,
                    vaultDirectory: vaultDir,
                    keychain: keychain,
                    privacyMode: mode,
                    maxContext: 2048,
                    kvPrecision: .rotatedQ4_0
                )
                box.clients.append(c)
                return c
            }
        }

        guard case .success(let initialClient) = factory(.sovereignDeviceOnly) else {
            return XCTFail("Expected initial SelfwareCoreClient")
        }

        let coordinator = SubstrateAppCoordinator(
            client: initialClient,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            clientFactory: factory
        )

        for targetPersona in [PersonaId.sable, PersonaId.neon] {
            coordinator.setPersona(targetPersona)
            XCTAssertEqual(coordinator.activePersona, targetPersona)

            let targetMode: PrivacyMode = (targetPersona == .sable) ? .allowPrivateLanPairing : .sovereignDeviceOnly
            coordinator.reinitializePrivacyMode(targetMode)

            XCTAssertEqual(coordinator.activePersona, targetPersona)
            XCTAssertEqual(coordinator.activePersonaProfile.id, targetPersona)
            let latestClient = try XCTUnwrap(box.clients.last)
            let inherited = try latestClient.renderPersonaCopy(
                PersonaCopyContext(screen: .launcher, state: .idle)
            )
            XCTAssertEqual(
                inherited.personaId,
                targetPersona,
                "Expected reinitialized Rust client to preserve \(targetPersona), got \(inherited.personaId)"
            )
        }
    }

    @MainActor
    func testSubstrateRendererAndModelManagerSiblingInkContrastMeetsWcagAaInLightAndDarkModes() {
        func blend(_ fg: HexColor, over bg: HexColor, alpha: Double) -> HexColor {
            HexColor(
                red: alpha * fg.red + (1.0 - alpha) * bg.red,
                green: alpha * fg.green + (1.0 - alpha) * bg.green,
                blue: alpha * fg.blue + (1.0 - alpha) * bg.blue,
                hex: "#BLEND"
            )
        }

        let lightSurfaces: [(String, HexColor)] = [
            ("lightPanel", SelfwarePalette.lightPanelHex),
            ("lightPanelAlt", SelfwarePalette.lightPanelAltHex),
            ("lightCanvas", SelfwarePalette.lightCanvasHex),
        ]
        let darkSurfaces: [(String, HexColor)] = [
            ("darkPanel", SelfwarePalette.darkPanelHex),
            ("darkPanelAlt", SelfwarePalette.darkPanelAltHex),
            ("darkCanvas", SelfwarePalette.darkCanvasHex),
        ]

        // 1. VaultSealRecordsBadge (non-shimmer & shimmer) across Light (0.06 / 0.10 tint) and Dark (0.14 / 0.22 tint)
        for (surfaceName, bg) in lightSurfaces {
            let nonShimmerBg = blend(SelfwarePalette.lightChromeAccentHex, over: bg, alpha: 0.06)
            let nonShimmerRatio = SubstrateAppCoordinator.wcagContrastRatio(
                SelfwarePalette.lightChromeAccentInkHex,
                nonShimmerBg
            )
            XCTAssertGreaterThanOrEqual(
                nonShimmerRatio,
                4.5,
                "Light VaultSeal non-shimmer on \(surfaceName) (\(bg.hex)) contrast \(nonShimmerRatio) < 4.5"
            )

            let shimmerBg = blend(SelfwarePalette.lightStatusVerifiedHex, over: bg, alpha: 0.10)
            let shimmerRatio = SubstrateAppCoordinator.wcagContrastRatio(
                SelfwarePalette.lightStatusVerifiedInkHex,
                shimmerBg
            )
            XCTAssertGreaterThanOrEqual(
                shimmerRatio,
                4.5,
                "Light VaultSeal shimmer on \(surfaceName) (\(bg.hex)) contrast \(shimmerRatio) < 4.5"
            )
        }

        for (surfaceName, bg) in darkSurfaces {
            let nonShimmerBg = blend(SelfwarePalette.darkChromeAccentHex, over: bg, alpha: 0.14)
            let nonShimmerRatio = SubstrateAppCoordinator.wcagContrastRatio(
                SelfwarePalette.darkChromeAccentHex,
                nonShimmerBg
            )
            XCTAssertGreaterThanOrEqual(
                nonShimmerRatio,
                4.5,
                "Dark VaultSeal non-shimmer on \(surfaceName) (\(bg.hex)) contrast \(nonShimmerRatio) < 4.5"
            )

            let shimmerBg = blend(SelfwarePalette.darkStatusVerifiedHex, over: bg, alpha: 0.22)
            let shimmerRatio = SubstrateAppCoordinator.wcagContrastRatio(
                SelfwarePalette.darkStatusVerifiedHex,
                shimmerBg
            )
            XCTAssertGreaterThanOrEqual(
                shimmerRatio,
                4.5,
                "Dark VaultSeal shimmer on \(surfaceName) (\(bg.hex)) contrast \(shimmerRatio) < 4.5"
            )
        }

        // 2. MetricNodeView positive/negative deltas on panelAlt (#F1F5F9 Light / #161B22 Dark)
        let lightPositiveDelta = SubstrateAppCoordinator.wcagContrastRatio(
            SelfwarePalette.lightStatusVerifiedInkHex,
            SelfwarePalette.lightPanelAltHex
        )
        let lightNegativeDelta = SubstrateAppCoordinator.wcagContrastRatio(
            SelfwarePalette.lightStatusBlockedInkHex,
            SelfwarePalette.lightPanelAltHex
        )
        let darkPositiveDelta = SubstrateAppCoordinator.wcagContrastRatio(
            SelfwarePalette.darkStatusVerifiedHex,
            SelfwarePalette.darkPanelAltHex
        )
        let darkNegativeDelta = SubstrateAppCoordinator.wcagContrastRatio(
            SelfwarePalette.darkStatusBlockedHex,
            SelfwarePalette.darkPanelAltHex
        )
        XCTAssertGreaterThanOrEqual(lightPositiveDelta, 4.5)
        XCTAssertGreaterThanOrEqual(lightNegativeDelta, 4.5)
        XCTAssertGreaterThanOrEqual(darkPositiveDelta, 4.5)
        XCTAssertGreaterThanOrEqual(darkNegativeDelta, 4.5)

        // 3. Undo -> vN button & node accent ink across default + custom accents in Light and Dark modes
        let candidateAccents: [String?] = [nil, "#3B82F6", "#60A5FA", "#10B981", "#F59E0B", "#7C3AED", "#EC4899", "#FFFFFF"]
        for accentHex in candidateAccents {
            let lightUndoInk = SubstrateAppCoordinator.accessibleAccentInkHex(
                forAccentHex: accentHex,
                colorScheme: .light
            )
            let darkUndoInk = SubstrateAppCoordinator.accessibleAccentInkHex(
                forAccentHex: accentHex,
                colorScheme: .dark
            )
            for (surfaceName, bg) in lightSurfaces {
                let ratio = SubstrateAppCoordinator.wcagContrastRatio(lightUndoInk, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "Light Undo/renderer ink \(lightUndoInk.hex) for \(accentHex ?? "nil") on \(surfaceName) contrast \(ratio) < 4.5"
                )
            }
            for (surfaceName, bg) in darkSurfaces {
                let ratio = SubstrateAppCoordinator.wcagContrastRatio(darkUndoInk, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "Dark Undo/renderer ink \(darkUndoInk.hex) for \(accentHex ?? "nil") on \(surfaceName) contrast \(ratio) < 4.5"
                )
            }
        }

        // 4. ModelManagerView chromeAccentInk / statusVerifiedInk / statusBlockedInk on panel, panelAlt & canvas
        let modelManagerLightInks: [(String, HexColor)] = [
            ("chromeAccentInk", SelfwarePalette.lightChromeAccentInkHex),
            ("statusVerifiedInk", SelfwarePalette.lightStatusVerifiedInkHex),
            ("statusBlockedInk", SelfwarePalette.lightStatusBlockedInkHex),
        ]
        for (inkName, ink) in modelManagerLightInks {
            for (surfaceName, bg) in lightSurfaces {
                let ratio = SubstrateAppCoordinator.wcagContrastRatio(ink, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "ModelManager Light \(inkName) (\(ink.hex)) on \(surfaceName) (\(bg.hex)) contrast \(ratio) < 4.5"
                )
            }
        }
        let modelManagerDarkInks: [(String, HexColor)] = [
            ("chromeAccentInk", SelfwarePalette.darkChromeAccentHex),
            ("statusVerifiedInk", SelfwarePalette.darkStatusVerifiedHex),
            ("statusBlockedInk", SelfwarePalette.darkStatusBlockedHex),
        ]
        for (inkName, ink) in modelManagerDarkInks {
            for (surfaceName, bg) in darkSurfaces {
                let ratio = SubstrateAppCoordinator.wcagContrastRatio(ink, bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "ModelManager Dark \(inkName) (\(ink.hex)) on \(surfaceName) (\(bg.hex)) contrast \(ratio) < 4.5"
                )
            }
        }

        // 5. Render SubstrateRendererView (VaultSealRecordsBadge, Undo -> v1, positive/negative Metric deltas) & ModelManagerView
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent("selfware-renderer-contrast-\(UUID().uuidString)", isDirectory: true)
        try? fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
        addTeardownBlock { try? fm.removeItem(at: tempDir) }

        let renderedState = RenderedAppState(
            appId: "contrast-probe",
            version: 2,
            accentHex: "#3B82F6",
            metrics: ["up": "+12%", "down": "-4%"],
            recordCounts: ["entries": 3]
        )
        let bundle = MicroAppBundle(
            appId: "contrast-probe",
            name: "Contrast Probe",
            version: 2,
            summary: "AA Contrast Audit",
            ui: UiNode(
                id: "root",
                kind: .vStack,
                children: [
                    UiNode(id: "m_pos", kind: .metric, title: "Positive", value: "98", unit: "pts", delta: "+12%"),
                    UiNode(id: "m_neg", kind: .metric, title: "Negative", value: "12", unit: "ms", delta: "-4%"),
                ]
            ),
            previousVersions: [1],
            accentHex: "#3B82F6",
            renderedState: renderedState
        )
        let installer = LocalModelInstaller(modelsDirectory: tempDir)

        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let rendererView = SubstrateRendererView(
                bundle: bundle,
                renderedState: renderedState,
                viewportOverride: ViewportMetrics(width: 390, height: 844),
                appState: .constant([:]),
                onDispatchAction: { _, _, _, _ in },
                onVoicePrompt: { _ in },
                onRollback: { _ in }
            )
            .frame(width: 390, height: 600)
            .environment(\.colorScheme, scheme)
            let rendererImg = ImageRenderer(content: rendererView)
            rendererImg.scale = 2.0
            XCTAssertNotNil(rendererImg.cgImage, "Expected SubstrateRendererView render in \(scheme)")

            let modelsView = ModelManagerView(
                installer: installer,
                airGapHardLock: true,
                jetsamTier: .ram8GBPlus,
                onReloadModels: {},
                onClose: {}
            )
            .frame(width: 390, height: 600)
            .environment(\.colorScheme, scheme)
            let modelsImg = ImageRenderer(content: modelsView)
            modelsImg.scale = 2.0
            XCTAssertNotNil(modelsImg.cgImage, "Expected ModelManagerView render in \(scheme)")
        }
    }

    @MainActor
    func testPrivacyLedgerModelManagerAndSubstrateButtonsMeetWcagAaAcrossLightDarkAndCustomAccents() {
        func blend(_ fg: HexColor, over bg: HexColor, alpha: Double) -> HexColor {
            HexColor(
                red: alpha * fg.red + (1.0 - alpha) * bg.red,
                green: alpha * fg.green + (1.0 - alpha) * bg.green,
                blue: alpha * fg.blue + (1.0 - alpha) * bg.blue,
                hex: "#BLEND"
            )
        }

        func rgbFromCGImage(_ image: CGImage) -> [(r: Double, g: Double, b: Double)] {
            let w = image.width
            let h = image.height
            var buf = [UInt8](repeating: 0, count: w * h * 4)
            let cs = CGColorSpaceCreateDeviceRGB()
            guard let ctx = CGContext(
                data: &buf,
                width: w,
                height: h,
                bitsPerComponent: 8,
                bytesPerRow: w * 4,
                space: cs,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else {
                return []
            }
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            var out: [(Double, Double, Double)] = []
            out.reserveCapacity(w * h)
            for i in stride(from: 0, to: buf.count, by: 4) {
                let a = Double(buf[i + 3]) / 255.0
                if a > 0.95 {
                    out.append((Double(buf[i]) / 255.0, Double(buf[i + 1]) / 255.0, Double(buf[i + 2]) / 255.0))
                }
            }
            return out
        }

        func dominantFillAndExtremeTextContrast(
            of view: some View,
            size: CGSize = CGSize(width: 220, height: 60)
        ) -> (fill: HexColor, bestTextContrast: Double, hasInkPixels: Bool)? {
            let renderer = ImageRenderer(content: view.frame(width: size.width, height: size.height))
            renderer.scale = 1.0
            guard let cg = renderer.cgImage else { return nil }
            let pixels = rgbFromCGImage(cg)
            guard !pixels.isEmpty else { return nil }

            // Quantize to find dominant button fill (excluding pure white/panel/canvas outer background)
            var buckets: [Int: (count: Int, r: Double, g: Double, b: Double)] = [:]
            for p in pixels {
                let ri = Int((p.r * 255).rounded())
                let gi = Int((p.g * 255).rounded())
                let bi = Int((p.b * 255).rounded())
                let key = ((ri / 4) << 16) | ((gi / 4) << 8) | (bi / 4)
                let cur = buckets[key] ?? (0, 0, 0, 0)
                buckets[key] = (cur.count + 1, cur.r + p.r, cur.g + p.g, cur.b + p.b)
            }
            let sorted = buckets.values.sorted { $0.count > $1.count }
            // Skip outer white (#FFFFFF) / dark panel (#111418) if a colored button capsule exists as 2nd largest cluster
            let candidateFill = sorted.first(where: { b in
                let r = b.r / Double(b.count)
                let g = b.g / Double(b.count)
                let bl = b.b / Double(b.count)
                let isPurePanel = (r > 0.98 && g > 0.98 && bl > 0.98)
                    || (abs(r - 0.067) < 0.03 && abs(g - 0.078) < 0.03 && abs(bl - 0.094) < 0.03)
                return !isPurePanel && b.count > pixels.count / 12
            }) ?? sorted.first!
            let fill = HexColor(
                red: candidateFill.r / Double(candidateFill.count),
                green: candidateFill.g / Double(candidateFill.count),
                blue: candidateFill.b / Double(candidateFill.count),
                hex: "#FILL"
            )
            var maxContrast = 0.0
            var inkPixelCount = 0
            for p in pixels {
                let c = HexColor(red: p.r, green: p.g, blue: p.b, hex: "#PX")
                let cr = SubstrateAppCoordinator.wcagContrastRatio(c, fill)
                if cr >= 4.5 {
                    inkPixelCount += 1
                }
                if cr > maxContrast {
                    maxContrast = cr
                }
            }
            return (fill, maxContrast, inkPixelCount >= 8)
        }

        // 1. PrivacyLedgerView Refresh .bordered button uses chromeAccentInk (>= 4.5:1 on Light 15% tint & Dark 15% tint)
        let lightRefreshFill = blend(SelfwarePalette.lightChromeAccentInkHex, over: SelfwarePalette.lightPanelHex, alpha: 0.15)
        let lightRefreshRatio = SubstrateAppCoordinator.wcagContrastRatio(SelfwarePalette.lightChromeAccentInkHex, lightRefreshFill)
        XCTAssertGreaterThanOrEqual(lightRefreshRatio, 4.5, "PrivacyLedger Refresh Light .bordered contrast \(lightRefreshRatio) < 4.5")

        let darkRefreshFill = blend(SelfwarePalette.darkChromeAccentHex, over: SelfwarePalette.darkPanelHex, alpha: 0.15)
        let darkRefreshRatio = SubstrateAppCoordinator.wcagContrastRatio(SelfwarePalette.darkChromeAccentHex, darkRefreshFill)
        XCTAssertGreaterThanOrEqual(darkRefreshRatio, 4.5, "PrivacyLedger Refresh Dark .bordered contrast \(darkRefreshRatio) < 4.5")

        var airGapLocked = true
        var lanPairing = false
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let privacyView = PrivacyLedgerView(
                ledger: PrivacyLedger(
                    privacyMode: .sovereignDeviceOnly,
                    airGapLocked: true,
                    cloudBytesSent: 0,
                    lanBytesSent: 0,
                    cloudBytesMeasured: true,
                    lanBytesMeasured: true,
                    securityStatus: .measured,
                    kvPrecision: .rotatedQ4_0,
                    kvCacheBytes: 1024,
                    kvCompressionRatio: 3.5,
                    vaultEncrypted: true,
                    activeModels: [],
                    lastAuditTimestamp: "now"
                ),
                airGapHardLock: Binding(get: { airGapLocked }, set: { airGapLocked = $0 }),
                sovereignLanPairingEnabled: Binding(get: { lanPairing }, set: { lanPairing = $0 }),
                onRefresh: {},
                onPrivacyModeChanged: { _ in },
                onClose: {}
            )
            .frame(width: 390, height: 600)
            .environment(\.colorScheme, scheme)
            let img = ImageRenderer(content: privacyView)
            img.scale = 2.0
            XCTAssertNotNil(img.cgImage, "Expected PrivacyLedgerView render in \(scheme)")
        }

        // 2. ModelManagerView .borderedProminent buttons (Air-Gap Locked & Unlocked) via ImageRenderer pixel contrast
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent("selfware-mm-contrast-\(UUID().uuidString)", isDirectory: true)
        try? fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
        addTeardownBlock { try? fm.removeItem(at: tempDir) }
        let installer = LocalModelInstaller(modelsDirectory: tempDir)

        for locked in [true, false] {
            for scheme in [ColorScheme.light, ColorScheme.dark] {
                let view = ModelManagerView(
                    installer: installer,
                    airGapHardLock: locked,
                    jetsamTier: .ram8GBPlus,
                    onReloadModels: {},
                    onClose: {}
                )
                .frame(width: 390, height: 760)
                .environment(\.colorScheme, scheme)
                let rendered = ImageRenderer(content: view)
                rendered.scale = 2.0
                XCTAssertNotNil(rendered.cgImage, "Expected ModelManagerView render locked=\(locked) in \(scheme)")

                let fgHex: HexColor = {
                    let accentHex = locked
                        ? (scheme == .dark ? SelfwarePalette.darkTextMutedHex.hex : SelfwarePalette.lightTextMutedHex.hex)
                        : (scheme == .dark ? SelfwarePalette.darkChromeAccentHex.hex : SelfwarePalette.lightChromeAccentInkHex.hex)
                    let fg = Color.contrastingForeground(forAccentHex: accentHex, colorScheme: scheme)
                    let bg = HexColor.parse(accentHex)
                    let white = HexColor(red: 1, green: 1, blue: 1, hex: "#FFFFFF")
                    let dark = HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
                    _ = fg
                    let chosen = bg.contrastingForegroundHex
                    XCTAssertGreaterThanOrEqual(
                        SubstrateAppCoordinator.wcagContrastRatio(chosen, bg),
                        4.5,
                        "ModelManager button locked=\(locked) scheme=\(scheme) contrast < 4.5"
                    )
                    return bg.relativeLuminance > 0.34 ? dark : white
                }()
                _ = fgHex

                // Render isolated prominent CTA button matching ModelManagerView's tint/foregroundStyle and measure pixels
                let buttonTint = locked ? SelfwarePalette.textMuted : SelfwarePalette.chromeAccentInk
                let buttonFgHex = locked
                    ? (scheme == .dark ? SelfwarePalette.darkTextMutedHex.hex : SelfwarePalette.lightTextMutedHex.hex)
                    : (scheme == .dark ? SelfwarePalette.darkChromeAccentHex.hex : SelfwarePalette.lightChromeAccentInkHex.hex)
                let buttonProbe = Button {} label: {
                    Label(
                        locked ? "Air-Gap Locked (Unlock to Download)" : "Download & Verify SHA-256",
                        systemImage: locked ? "lock.fill" : "arrow.down.circle.fill"
                    )
                    .frame(maxWidth: .infinity)
                    .foregroundStyle(Color.contrastingForeground(forAccentHex: buttonFgHex, colorScheme: scheme))
                }
                .selfwareProminentButton(tint: buttonTint)
                .padding(10)
                .background(SelfwarePalette.panel)
                .environment(\.colorScheme, scheme)

                let stats = dominantFillAndExtremeTextContrast(of: buttonProbe, size: CGSize(width: 280, height: 60))
                XCTAssertNotNil(stats)
                if let stats {
                    XCTAssertTrue(stats.hasInkPixels, "Expected >= 4.5:1 ink pixels on ModelManager button locked=\(locked) scheme=\(scheme)")
                    XCTAssertGreaterThanOrEqual(
                        stats.bestTextContrast,
                        4.5,
                        "Rendered ModelManager button locked=\(locked) scheme=\(scheme) max contrast \(stats.bestTextContrast) < 4.5"
                    )
                }
            }
        }

        // 3. SubstrateRendererView (.borderedProminent form/button/timer + .bordered + voicePromptButton + markdown) across default + custom accents
        let customAccents: [String?] = [nil, "#3B82F6", "#60A5FA", "#10B981", "#F59E0B", "#7C3AED", "#EC4899", "#1D4ED8"]
        let lightSurfaces: [(String, HexColor)] = [
            ("lightPanel", SelfwarePalette.lightPanelHex),
            ("lightPanelAlt", SelfwarePalette.lightPanelAltHex),
            ("lightCanvas", SelfwarePalette.lightCanvasHex),
        ]
        let darkSurfaces: [(String, HexColor)] = [
            ("darkPanel", SelfwarePalette.darkPanelHex),
            ("darkPanelAlt", SelfwarePalette.darkPanelAltHex),
            ("darkCanvas", SelfwarePalette.darkCanvasHex),
        ]
        let lightPrimary = HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
        let darkPrimary = HexColor(red: 0.945, green: 0.961, blue: 0.976, hex: "#F1F5F9")

        for accentHex in customAccents {
            let accentColorHex = HexColor.parse(accentHex, fallback: .steelCobaltFallback)
            // Verify voicePromptButtonView 0.10-alpha background preserves textPrimary & textSecondary >= 4.5:1
            for (name, bg) in lightSurfaces {
                let blended = blend(accentColorHex, over: bg, alpha: 0.10)
                XCTAssertGreaterThanOrEqual(
                    SubstrateAppCoordinator.wcagContrastRatio(lightPrimary, blended),
                    4.5,
                    "voicePrompt light textPrimary on \(name) with \(accentHex ?? "nil") < 4.5"
                )
                XCTAssertGreaterThanOrEqual(
                    SubstrateAppCoordinator.wcagContrastRatio(SelfwarePalette.lightTextMutedHex, blended),
                    4.5,
                    "voicePrompt light textSecondary on \(name) with \(accentHex ?? "nil") < 4.5"
                )
            }
            for (name, bg) in darkSurfaces {
                let blended = blend(accentColorHex, over: bg, alpha: 0.10)
                XCTAssertGreaterThanOrEqual(
                    SubstrateAppCoordinator.wcagContrastRatio(darkPrimary, blended),
                    4.5,
                    "voicePrompt dark textPrimary on \(name) with \(accentHex ?? "nil") < 4.5"
                )
                XCTAssertGreaterThanOrEqual(
                    SubstrateAppCoordinator.wcagContrastRatio(SelfwarePalette.darkTextMutedHex, blended),
                    4.5,
                    "voicePrompt dark textSecondary on \(name) with \(accentHex ?? "nil") < 4.5"
                )
            }

            // Render full SubstrateRendererView exercising markdown, form, button, voicePromptButton, timer, and tabGroup
            let tree = UiNode(
                id: "root",
                kind: .vStack,
                children: [
                    UiNode(id: "md", kind: .markdown, text: "Check [local vault](selfware://vault) details."),
                    UiNode(id: "btn", kind: .button, title: "Run Action", action: "run"),
                    UiNode(id: "vpb", kind: .voicePromptButton, title: "Speak to Modify", prompt: "Refine tracker"),
                    UiNode(id: "tmr", kind: .timer, title: "Focus", action: "save_timer", durationSeconds: 120),
                    UiNode(
                        id: "frm",
                        kind: .form,
                        title: "Log",
                        text: "Submit Entry",
                        action: "submit",
                        children: [UiNode(id: "inp", kind: .textInput, title: "Note")]
                    ),
                ]
            )
            let state = RenderedAppState(appId: "probe", version: 1, accentHex: accentHex)
            let bundle = MicroAppBundle(
                appId: "probe",
                name: "Probe",
                version: 1,
                summary: "Contrast check",
                ui: tree,
                accentHex: accentHex,
                renderedState: state
            )
            for scheme in [ColorScheme.light, ColorScheme.dark] {
                let view = SubstrateRendererView(
                    bundle: bundle,
                    renderedState: state,
                    viewportOverride: ViewportMetrics(width: 390, height: 844),
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _ in },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in }
                )
                .frame(width: 390, height: 800)
                .environment(\.colorScheme, scheme)

                let img = ImageRenderer(content: view)
                img.scale = 2.0
                XCTAssertNotNil(img.cgImage, "Expected SubstrateRendererView render for \(accentHex ?? "nil") in \(scheme)")

                // Also render isolated UiNodeView(.button) directly and verify actual rendered prominent-button pixel contrast >= 4.5:1
                let btnNode = UiNode(id: "btn_probe", kind: .button, title: "Run Action", action: "run")
                let btnView = UiNodeView(
                    node: btnNode,
                    accentColor: Color.fromHexOrCobalt(accentHex),
                    renderedState: state,
                    appState: .constant([:]),
                    onDispatchAction: { _, _, _, _ in },
                    onVoicePrompt: { _ in }
                )
                .padding(10)
                .background(SelfwarePalette.panel)
                .environment(\.colorScheme, scheme)

                let btnStats = dominantFillAndExtremeTextContrast(of: btnView, size: CGSize(width: 240, height: 70))
                XCTAssertNotNil(btnStats)
                if let btnStats {
                    XCTAssertTrue(
                        btnStats.hasInkPixels,
                        "Expected >= 4.5:1 ink pixels on SubstrateRendererView prominent button for \(accentHex ?? "nil") in \(scheme)"
                    )
                    XCTAssertGreaterThanOrEqual(
                        btnStats.bestTextContrast,
                        4.5,
                        "Rendered SubstrateRendererView prominent button contrast \(btnStats.bestTextContrast) < 4.5 for \(accentHex ?? "nil") in \(scheme)"
                    )
                }
            }
        }
    }

    @MainActor
    func testSelfwareSubstrateAppMorphCtaAndAppSwitcherContrastMeetsWcagAa() {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-app-contrast-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try? fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock {
            try? fm.removeItem(at: tempDir)
        }

        func rgbPixels(from image: CGImage) -> (width: Int, height: Int, data: [(r: Double, g: Double, b: Double, a: Double)]) {
            let w = image.width
            let h = image.height
            var buf = [UInt8](repeating: 0, count: w * h * 4)
            let cs = CGColorSpaceCreateDeviceRGB()
            guard let ctx = CGContext(
                data: &buf,
                width: w,
                height: h,
                bitsPerComponent: 8,
                bytesPerRow: w * 4,
                space: cs,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else {
                return (0, 0, [])
            }
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            var out: [(Double, Double, Double, Double)] = []
            out.reserveCapacity(w * h)
            for i in stride(from: 0, to: buf.count, by: 4) {
                let a = Double(buf[i + 3]) / 255.0
                if a > 0.01 {
                    out.append((
                        min(1.0, Double(buf[i]) / (255.0 * a)),
                        min(1.0, Double(buf[i + 1]) / (255.0 * a)),
                        min(1.0, Double(buf[i + 2]) / (255.0 * a)),
                        a
                    ))
                } else {
                    out.append((0, 0, 0, 0))
                }
            }
            return (w, h, out)
        }

        func verifyInteriorCapsuleContrast(
            image: CGImage,
            expectedFill: HexColor,
            searchRect: CGRect? = nil,
            label: String
        ) {
            let decoded = rgbPixels(from: image)
            XCTAssertGreaterThan(decoded.width, 0, "\(label): empty image")
            XCTAssertGreaterThan(decoded.height, 0, "\(label): empty image")

            let xStart = max(0, Int((searchRect?.minX ?? 0).rounded(.down)))
            let xEnd = min(decoded.width - 1, Int((searchRect?.maxX ?? CGFloat(decoded.width - 1)).rounded(.up)))
            let yStart = max(0, Int((searchRect?.minY ?? 0).rounded(.down)))
            let yEnd = min(decoded.height - 1, Int((searchRect?.maxY ?? CGFloat(decoded.height - 1)).rounded(.up)))

            var minX = xEnd
            var maxX = xStart
            var minY = yEnd
            var maxY = yStart
            var fillHits = 0
            var sumR = 0.0
            var sumG = 0.0
            var sumB = 0.0

            let tol = 0.018
            for y in yStart...yEnd {
                for x in xStart...xEnd {
                    let px = decoded.data[y * decoded.width + x]
                    guard px.a > 0.95 else { continue }
                    if abs(px.r - expectedFill.red) <= tol
                        && abs(px.g - expectedFill.green) <= tol
                        && abs(px.b - expectedFill.blue) <= tol
                    {
                        fillHits += 1
                        sumR += px.r
                        sumG += px.g
                        sumB += px.b
                        if x < minX { minX = x }
                        if x > maxX { maxX = x }
                        if y < minY { minY = y }
                        if y > maxY { maxY = y }
                    }
                }
            }

            XCTAssertGreaterThan(fillHits, 40, "\(label): expected rendered fill pixels matching \(expectedFill.hex), found \(fillHits)")
            let insetMinX = min(maxX, minX + 2)
            let insetMaxX = max(minX, maxX - 2)
            let insetMinY = min(maxY, minY + 2)
            let insetMaxY = max(minY, maxY - 2)
            XCTAssertGreaterThan(insetMaxX, insetMinX, "\(label): collapsed capsule width")
            XCTAssertGreaterThan(insetMaxY, insetMinY, "\(label): collapsed capsule height")

            let avgFill = HexColor(
                red: sumR / Double(max(1, fillHits)),
                green: sumG / Double(max(1, fillHits)),
                blue: sumB / Double(max(1, fillHits)),
                hex: expectedFill.hex
            )

            var bestRatio = 0.0
            var passingInkPixels = 0
            for y in insetMinY...insetMaxY {
                for x in insetMinX...insetMaxX {
                    let px = decoded.data[y * decoded.width + x]
                    guard px.a > 0.95 else { continue }
                    let pxColor = HexColor(red: px.r, green: px.g, blue: px.b, hex: "#PX")
                    let ratio = SubstrateAppCoordinator.wcagContrastRatio(pxColor, avgFill)
                    if ratio >= 4.5 {
                        passingInkPixels += 1
                    }
                    if ratio > bestRatio {
                        bestRatio = ratio
                    }
                }
            }

            XCTAssertGreaterThanOrEqual(
                passingInkPixels,
                15,
                "\(label): expected >= 15 interior ink pixels >= 4.5:1 on fill \(expectedFill.hex), found \(passingInkPixels) (best=\(bestRatio))"
            )
            XCTAssertGreaterThanOrEqual(
                bestRatio,
                4.5,
                "\(label): interior contrast \(bestRatio) < 4.5 on fill \(expectedFill.hex)"
            )
        }

        let coordinator = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        let accents: [String?] = [nil, "#3B82F6", "#60A5FA", "#EC4899", "#10B981", "#F59E0B", "#FFFFFF", "#7C3AED"]

        for accentHex in accents {
            for scheme in [ColorScheme.light, ColorScheme.dark] {
                let expectedFill = SubstrateAppCoordinator.prominentFillHex(forAccentHex: accentHex, colorScheme: scheme)
                let expectedFg = SubstrateAppCoordinator.accessibleProminentForegroundHex(forAccentHex: accentHex, colorScheme: scheme)
                let mathRatio = SubstrateAppCoordinator.wcagContrastRatio(expectedFg, expectedFill)
                XCTAssertGreaterThanOrEqual(
                    mathRatio,
                    4.5,
                    "Math contrast for \(accentHex ?? "nil") in \(scheme) (\(expectedFg.hex) on \(expectedFill.hex)) = \(mathRatio) < 4.5"
                )

                let bundle = MicroAppBundle(
                    appId: "app-\(accentHex ?? "default")",
                    name: "Contrast App",
                    version: 2,
                    summary: "On-device encrypted state",
                    ui: UiNode(id: "root", kind: .vStack, children: []),
                    accentHex: accentHex,
                    renderedState: RenderedAppState(appId: "app-\(accentHex ?? "default")", version: 2, accentHex: accentHex)
                )

                // 1. Real Morph Sheet (`SelfwareSubstrateApp.swift` morphComposerSheet) "Morph" .borderedProminent CTA
                coordinator.apps = [bundle]
                coordinator.selectApp(bundle)
                coordinator.typedInstruction = "Become a migraine tracker"
                let morphRoot = SubstrateRootView(coordinator: coordinator)
                let morphSheet = morphRoot.modalSheetView(for: .morphType)
                    .frame(width: 390, height: 480)
                    .environment(\.colorScheme, scheme)
                let morphRenderer = ImageRenderer(content: morphSheet)
                morphRenderer.scale = 2.0
                XCTAssertNotNil(morphRenderer.cgImage, "Expected Morph sheet CGImage for \(accentHex ?? "nil") in \(scheme)")
                if let cg = morphRenderer.cgImage {
                    verifyInteriorCapsuleContrast(
                        image: cg,
                        expectedFill: expectedFill,
                        searchRect: CGRect(x: 380, y: 150, width: 380, height: 220),
                        label: "MorphSheet CTA accent=\(accentHex ?? "nil") scheme=\(scheme)"
                    )
                }

                // 2. Real App Switcher Sheet (`SelfwareSubstrateApp.swift` appSwitcherListContentView) selected app card
                let switchRoot = SubstrateRootView(coordinator: coordinator)
                let selectedAppRows = switchRoot.appSwitcherListContentView
                    .frame(width: 390)
                    .environment(\.colorScheme, scheme)
                let appRenderer = ImageRenderer(content: selectedAppRows)
                appRenderer.scale = 2.0
                XCTAssertNotNil(appRenderer.cgImage, "Expected App Switcher CGImage for \(accentHex ?? "nil") in \(scheme)")
                if let cg = appRenderer.cgImage {
                    verifyInteriorCapsuleContrast(
                        image: cg,
                        expectedFill: expectedFill,
                        searchRect: nil,
                        label: "AppSwitcher selected card accent=\(accentHex ?? "nil") scheme=\(scheme)"
                    )
                }
            }
        }

        // 3. Real App Switcher Sheet selected "Voice Morph Canvas (New App)" row (activeAppId == nil)
        coordinator.showVoiceMorphCanvas()
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let expectedCanvasFill = SubstrateAppCoordinator.prominentFillHex(forAccentHex: nil, colorScheme: scheme)
            let canvasRoot = SubstrateRootView(coordinator: coordinator)
            let canvasRows = canvasRoot.appSwitcherListContentView
                .frame(width: 390)
                .environment(\.colorScheme, scheme)
            let canvasRenderer = ImageRenderer(content: canvasRows)
            canvasRenderer.scale = 2.0
            XCTAssertNotNil(canvasRenderer.cgImage, "Expected App Switcher Canvas CGImage in \(scheme)")
            if let cg = canvasRenderer.cgImage {
                verifyInteriorCapsuleContrast(
                    image: cg,
                    expectedFill: expectedCanvasFill,
                    searchRect: nil,
                    label: "AppSwitcher selected Canvas row scheme=\(scheme)"
                )
            }
        }
    }
}
