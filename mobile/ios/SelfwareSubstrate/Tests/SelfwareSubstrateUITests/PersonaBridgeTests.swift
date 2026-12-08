import Foundation
import SelfwareCoreBridge
import XCTest

private final class StubManagingConformer: SelfwareSubstrateManaging, @unchecked Sendable {
    func probeDevice() throws -> DeviceProbeReport {
        throw SelfwareCoreError.handleDestroyed
    }

    func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
        throw SelfwareCoreError.handleDestroyed
    }

    func voiceCommand(
        transcript: String,
        activeAppId: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult {
        throw SelfwareCoreError.handleDestroyed
    }

    func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult {
        throw SelfwareCoreError.handleDestroyed
    }

    func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
        throw SelfwareCoreError.handleDestroyed
    }

    func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle {
        throw SelfwareCoreError.handleDestroyed
    }

    func listMicroApps() throws -> [MicroAppBundle] { [] }

    func getMicroApp(appId: String) throws -> MicroAppBundle {
        throw SelfwareCoreError.handleDestroyed
    }

    func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
        throw SelfwareCoreError.handleDestroyed
    }

    func privacyLedger() throws -> PrivacyLedger {
        throw SelfwareCoreError.handleDestroyed
    }

    func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}
}

final class PersonaBridgeTests: XCTestCase {

    private func makeLiveClient() throws -> (client: SelfwareCoreClient, sandboxRoot: URL) {
        let fm = FileManager.default
        let sandboxRoot = fm.temporaryDirectory.appendingPathComponent(
            "selfware-ios-persona-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = sandboxRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = sandboxRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let testKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.substrate.persona-tests.\(UUID().uuidString)",
            account: "persona-aes256-key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: testKeychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .rotatedQ4_0
        )
        addTeardownBlock {
            client.destroy()
            try? fm.removeItem(at: sandboxRoot)
        }
        return (client, sandboxRoot)
    }

    func testHexColorPreservesAmberDefaultAndSupportsSteelCobaltFallback() {
        XCTAssertEqual(HexColor.parse(nil), HexColor.amberFallback)
        XCTAssertEqual(HexColor.steelCobaltFallback.hex, "#3B82F6")
        XCTAssertEqual(HexColor.parse(nil, fallback: .steelCobaltFallback), .steelCobaltFallback)
        XCTAssertEqual(HexColor.parse("bad", fallback: .steelCobaltFallback), .steelCobaltFallback)
        XCTAssertEqual(HexColor.parse("#10B981", fallback: .steelCobaltFallback).hex, "#10B981")
    }

    func testLiveRustFfiListSetRenderAndExactFallbackParityAcross90Matrix() throws {
        let (client, _) = try makeLiveClient()

        let profiles = try client.listPersonas()
        XCTAssertEqual(profiles.count, 3)
        XCTAssertEqual(profiles.map(\.id), [.elaineFox, .neon, .sable])
        XCTAssertEqual(profiles, SelfwarePersonaFallback.profiles)

        // Switch active persona on Rust handle -> Neon, then Sable.
        let neonProfile = try client.setPersona(.neon)
        XCTAssertEqual(neonProfile.id, .neon)
        XCTAssertEqual(neonProfile.accentLightHex, "#10B981")
        XCTAssertEqual(neonProfile.accentDarkHex, "#34D399")

        // Omitting personaId inherits handle active_persona (.neon).
        let inheritedNeon = try client.renderPersonaCopy(
            PersonaCopyContext(screen: .launcher, state: .idle)
        )
        XCTAssertEqual(inheritedNeon.personaId, .neon)

        let sableProfile = try client.setPersona(.sable)
        XCTAssertEqual(sableProfile.id, .sable)
        XCTAssertEqual(sableProfile.accentLightHex, "#64748B")
        XCTAssertEqual(sableProfile.accentDarkHex, "#94A3B8")

        // Verify exact 1:1 parity between Rust FFI and pure-Swift SelfwarePersonaFallback
        // across all 3 personas x 5 screens x 6 states (90 combinations).
        var allCaptions = Set<String>()
        for screen in MascotScreenContext.allCases {
            for state in MascotExpressionState.allCases {
                var perCellCaptions = Set<String>()
                for persona in PersonaId.allCases {
                    let ctx = PersonaCopyContext(
                        personaId: persona,
                        screen: screen,
                        state: state,
                        activeAppTitle: "Migraine Log",
                        activePeripheral: "BLE Pulse Ox",
                        userTranscript: "Add a medication checklist",
                        isAirgapped: true,
                        isNeuralLive: true
                    )
                    let rustOut = try client.renderPersonaCopy(ctx)
                    let swiftOut = SelfwarePersonaFallback.renderCopy(ctx)
                    let statelessOut = try SelfwareCoreClient.renderPersonaCopyStateless(ctx)

                    XCTAssertEqual(rustOut, swiftOut, "Rust/Swift parity mismatch at (\(persona), \(screen), \(state))")
                    XCTAssertEqual(rustOut, statelessOut)
                    XCTAssertLessThanOrEqual(rustOut.caption.count, 110)
                    XCTAssertLessThanOrEqual(rustOut.compactHint.count, 36)
                    XCTAssertTrue(rustOut.voiceAck.lowercased().contains("checklist"))
                    XCTAssertFalse(rustOut.caption.contains("http://"))
                    XCTAssertFalse(rustOut.caption.contains("https://"))
                    if persona == .sable {
                        XCTAssertFalse(rustOut.caption.contains("!"))
                        XCTAssertFalse(rustOut.compactHint.contains("!"))
                        XCTAssertFalse(rustOut.voiceAck.contains("!"))
                    }
                    perCellCaptions.insert(rustOut.caption)
                    allCaptions.insert(rustOut.caption)
                }
                XCTAssertEqual(perCellCaptions.count, 3)
            }
        }
        XCTAssertEqual(allCaptions.count, 90)
    }

    func testStubManagingConformerUsesProtocolExtensionDefaults() throws {
        let stub: any SelfwareSubstrateManaging = StubManagingConformer()
        let profiles = try stub.listPersonas()
        XCTAssertEqual(profiles.count, 3)

        let selected = try stub.setPersona(.sable)
        XCTAssertEqual(selected.id, .sable)

        let rendered = try stub.renderPersonaCopy(
            PersonaCopyContext(
                personaId: .elaineFox,
                screen: .orbCompact,
                state: .skepticalError,
                userTranscript: "Switch to a violet dark theme"
            )
        )
        XCTAssertEqual(rendered.personaId, .elaineFox)
        XCTAssertTrue(rendered.voiceAck.lowercased().contains("restyling"))
        XCTAssertLessThanOrEqual(rendered.compactHint.count, 36)
    }

    func testCodableSnakeCaseCamelCaseAndAliasDecoding() throws {
        let decoder = JSONDecoder()

        let snakeJson = """
        {
          "id": "elaine_fox",
          "display_name": "Phi · Elaine",
          "tagline": "Sharp-tongued studio realist · 0 B cloud",
          "system_pre_prompt": "Local prompt",
          "builder_speak_tone_hint": "Tone: crisp",
          "accent_light_hex": "#3B82F6",
          "accent_dark_hex": "#60A5FA",
          "ring_accent_hex": "#3B82F6"
        }
        """
        let snakeProfile = try decoder.decode(PersonaProfile.self, from: XCTUnwrap(snakeJson.data(using: .utf8)))
        XCTAssertEqual(snakeProfile.id, .elaineFox)
        XCTAssertEqual(snakeProfile.displayName, "Phi · Elaine")
        XCTAssertEqual(snakeProfile.accentDarkHex, "#60A5FA")

        let camelJson = """
        {
          "ok": true,
          "personaId": "neon",
          "systemPrePrompt": "Local neon prompt",
          "builderSpeakToneHint": "Tone: neon",
          "caption": "Local silicon is humming!",
          "compactHint": "Local lab ready!",
          "voiceAck": "Ooh, restyling now!",
          "accentLightHex": "#10B981",
          "accentDarkHex": "#34D399",
          "ringAccentHex": "#10B981"
        }
        """
        let camelOut = try decoder.decode(PersonaCopyOutput.self, from: XCTUnwrap(camelJson.data(using: .utf8)))
        XCTAssertEqual(camelOut.personaId, .neon)
        XCTAssertEqual(camelOut.compactHint, "Local lab ready!")
        XCTAssertEqual(camelOut.accentLightHex, "#10B981")

        let aliasCtxJson = """
        {
          "screen": "privacy_ledger",
          "state": "active_peripheral",
          "isAirgapped": false
        }
        """
        let aliasCtx = try decoder.decode(PersonaCopyContext.self, from: XCTUnwrap(aliasCtxJson.data(using: .utf8)))
        XCTAssertEqual(aliasCtx.screen, .privacy)
        XCTAssertEqual(aliasCtx.state, .activePeripheral)
        XCTAssertFalse(aliasCtx.isAirgapped)
    }

    func testUnicodeEmojiTruncationParityBetweenLiveRustFfiAndSwiftFallback() throws {
        let (client, _) = try makeLiveClient()

        let prefixCtx = PersonaCopyContext(
            personaId: .elaineFox,
            screen: .microApp,
            state: .success,
            activeAppTitle: "🚀🎉🦊🔥🌟💫 AlphaBetaGammaDelta"
        )
        let prefixRust = try client.renderPersonaCopy(prefixCtx)
        let prefixSwift = SelfwarePersonaFallback.renderCopy(prefixCtx)
        let prefixStateless = try SelfwareCoreClient.renderPersonaCopyStateless(prefixCtx)
        XCTAssertEqual(prefixRust, prefixSwift)
        XCTAssertEqual(prefixRust, prefixStateless)
        XCTAssertEqual(
            prefixRust.caption,
            "Updated 🚀🎉🦊🔥🌟💫 AlphaBetaGammaDe\u{2026} cleanly. Honestly, even I'm mildly impressed."
        )

        let thirteenRockets = String(repeating: "🚀", count: 13)
        let thirteenCtx = PersonaCopyContext(
            personaId: .elaineFox,
            screen: .microApp,
            state: .success,
            activeAppTitle: thirteenRockets
        )
        let thirteenRust = try client.renderPersonaCopy(thirteenCtx)
        let thirteenSwift = SelfwarePersonaFallback.renderCopy(thirteenCtx)
        XCTAssertEqual(thirteenRust, thirteenSwift)
        XCTAssertEqual(
            thirteenRust.caption,
            "Updated \(thirteenRockets) cleanly. Honestly, even I'm mildly impressed."
        )

        let wordBreakCtx = PersonaCopyContext(
            personaId: .elaineFox,
            screen: .microApp,
            state: .success,
            activeAppTitle: "🚀🎉🦊🔥🌟💫 AlphaBeta GammaDelta"
        )
        let wordBreakRust = try client.renderPersonaCopy(wordBreakCtx)
        let wordBreakSwift = SelfwarePersonaFallback.renderCopy(wordBreakCtx)
        XCTAssertEqual(wordBreakRust, wordBreakSwift)
        XCTAssertEqual(
            wordBreakRust.caption,
            "Updated 🚀🎉🦊🔥🌟💫 AlphaBeta\u{2026} cleanly. Honestly, even I'm mildly impressed."
        )

        let thirtyCtx = PersonaCopyContext(
            personaId: .elaineFox,
            screen: .microApp,
            state: .success,
            activeAppTitle: String(repeating: "🚀", count: 30)
        )
        let thirtyRust = try client.renderPersonaCopy(thirtyCtx)
        let thirtySwift = SelfwarePersonaFallback.renderCopy(thirtyCtx)
        XCTAssertEqual(thirtyRust, thirtySwift)
        XCTAssertEqual(
            thirtyRust.caption,
            "Updated \(String(repeating: "🚀", count: 23))\u{2026} cleanly. Honestly, even I'm mildly impressed."
        )
    }

    func testUtf8ZwjFlagEmojiAndCombiningMarkParityWithLiveRustFfi() throws {
        let (client, _) = try makeLiveClient()

        let flagTitle15 = String(repeating: "🇺🇸", count: 15)
        let combiningTitle7 = String(repeating: "Cafe\u{0301}", count: 7)
        let mixedZwjControl = "👩‍🚀\tAlert!!\nLog"

        let testCases: [(label: String, title: String?, peripheral: String?, transcript: String?)] = [
            ("zwj_astronaut", "👩‍🚀", "👩‍🚀 Sensor", "Build 👩‍🚀 log"),
            ("flags_15", flagTitle15, flagTitle15, "Open \(flagTitle15)"),
            ("combining_7", combiningTitle7, combiningTitle7, "Check \(combiningTitle7)"),
            ("zwj_controls_exclaim", mixedZwjControl, "👩‍🚀!!", "Test 👩‍🚀!!"),
        ]

        for testCase in testCases {
            for persona in PersonaId.allCases {
                for (screen, state) in [
                    (MascotScreenContext.microApp, MascotExpressionState.success),
                    (MascotScreenContext.launcher, MascotExpressionState.activePeripheral),
                    (MascotScreenContext.orbCompact, MascotExpressionState.listening),
                ] {
                    let ctx = PersonaCopyContext(
                        personaId: persona,
                        screen: screen,
                        state: state,
                        activeAppTitle: testCase.title,
                        activePeripheral: testCase.peripheral,
                        userTranscript: testCase.transcript,
                        isAirgapped: true,
                        isNeuralLive: false
                    )
                    let rustOut = try client.renderPersonaCopy(ctx)
                    let swiftOut = SelfwarePersonaFallback.renderCopy(ctx)
                    let statelessOut = try SelfwareCoreClient.renderPersonaCopyStateless(ctx)

                    XCTAssertEqual(
                        rustOut,
                        swiftOut,
                        "3-way UTF-8 parity mismatch for \(testCase.label) (\(persona), \(screen), \(state))"
                    )
                    XCTAssertEqual(rustOut, statelessOut)
                    if testCase.label == "zwj_astronaut" {
                        XCTAssertFalse(
                            swiftOut.caption.contains("👩 🚀"),
                            "U+200D ZWJ must not be stripped by control character filter"
                        )
                    }
                    if persona == .sable {
                        XCTAssertFalse(swiftOut.caption.contains("!"))
                        XCTAssertFalse(swiftOut.compactHint.contains("!"))
                        XCTAssertFalse(swiftOut.voiceAck.contains("!"))
                    }
                }
            }
        }
    }
}
