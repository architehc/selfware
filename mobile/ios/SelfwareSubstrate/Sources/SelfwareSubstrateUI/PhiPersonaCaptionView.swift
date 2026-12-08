import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - Persona Voice & Pre-Prompt Hook (Zero Edits to VoiceGuideEngine.swift)

/// Bridges the 3 Rust-backed persona profiles (`elaine_fox`, `neon`, `sable`) to on-device
/// voice pre-prompts, SpeakText tone hints, and speculative spoken acknowledgments without
/// modifying sibling-owned `VoiceGuideEngine.swift`.
public enum PhiPersonaVoiceHook: Sendable {
    /// Returns the on-device voice/model system pre-prompt for `persona`, preferring live Rust FFI when linked.
    public static func systemPrePrompt(
        for persona: PersonaId,
        client: (any SelfwareSubstrateManaging)? = nil
    ) -> String {
        if let client,
           let profiles = try? client.listPersonas(),
           let match = profiles.first(where: { $0.id == persona })
        {
            return match.systemPrePrompt
        }
        return SelfwarePersonaFallback.profile(for: persona).systemPrePrompt
    }

    /// Returns the concise SpeakText tone hint (`<= 21` tokens) for `persona`.
    public static func toneHint(
        for persona: PersonaId,
        client: (any SelfwareSubstrateManaging)? = nil
    ) -> String {
        if let client,
           let profiles = try? client.listPersonas(),
           let match = profiles.first(where: { $0.id == persona })
        {
            return match.builderSpeakToneHint
        }
        return SelfwarePersonaFallback.profile(for: persona).builderSpeakToneHint
    }

    /// Generates a persona-authentic, strictly on-device speculative spoken acknowledgment for an instruction.
    public static func speculativeAcknowledgment(
        persona: PersonaId,
        instruction: String,
        appTitle: String? = nil,
        isAirgapped: Bool = true,
        isNeuralLive: Bool = false,
        client: (any SelfwareSubstrateManaging)? = nil
    ) -> String {
        let context = PersonaCopyContext(
            personaId: persona,
            screen: .launcher,
            state: .listening,
            activeAppTitle: appTitle,
            userTranscript: instruction,
            isAirgapped: isAirgapped,
            isNeuralLive: isNeuralLive
        )
        if let client, let output = try? client.renderPersonaCopy(context) {
            return output.voiceAck
        }
        return SelfwareCoreClient.renderPersonaCopyOrFallback(context, activePersona: persona).voiceAck
    }
}

// MARK: - Light + Dark Adaptive Persona Accent Helper

/// Resolves Architectural Light + Dark persona accents (`#3B82F6`/`#60A5FA`, `#10B981`/`#34D399`, `#64748B`/`#94A3B8`)
/// without introducing orange/amber chrome.
public enum PhiPersonaAccent: Sendable {
    public static func color(lightHex: String, darkHex: String) -> Color {
        SelfwarePalette.adaptive(
            light: HexColor.parse(lightHex, fallback: .steelCobaltFallback),
            dark: HexColor.parse(darkHex, fallback: .steelCobaltFallback)
        )
    }

    public static func color(for profile: PersonaProfile) -> Color {
        color(lightHex: profile.accentLightHex, darkHex: profile.accentDarkHex)
    }

    public static func color(for output: PersonaCopyOutput) -> Color {
        color(lightHex: output.accentLightHex, darkHex: output.accentDarkHex)
    }

    /// WCAG 2.1 AA-compliant text/foreground ink for persona headers and labels across Light and Dark surfaces.
    public static func textColor(for personaId: PersonaId) -> Color {
        switch personaId {
        case .elaineFox:
            return SelfwarePalette.chromeAccentInk
        case .neon:
            return SelfwarePalette.emeraldInk
        case .sable:
            return SelfwarePalette.textSecondary
        }
    }

    public static func textColor(for profile: PersonaProfile) -> Color {
        textColor(for: profile.id)
    }

    public static func textColor(for output: PersonaCopyOutput) -> Color {
        textColor(for: output.personaId)
    }
}

// MARK: - 1-Tap 3-Persona Pill Switcher

/// Compact, restrained 1-tap switcher across all 3 on-device personas (`Phi · Elaine`, `Neon`, `Sable`).
public struct PhiPersonaPickerView: View {
    public let profiles: [PersonaProfile]
    public let selectedPersona: PersonaId
    public let onSelect: (PersonaId) -> Void

    @Environment(\.colorScheme) private var colorScheme

    public init(
        profiles: [PersonaProfile] = SelfwareCoreClient.listPersonasOrFallback(),
        selectedPersona: PersonaId,
        onSelect: @escaping (PersonaId) -> Void
    ) {
        self.profiles = profiles.isEmpty ? SelfwarePersonaFallback.profiles : profiles
        self.selectedPersona = selectedPersona
        self.onSelect = onSelect
    }

    public var body: some View {
        HStack(spacing: 6) {
            ForEach(profiles) { profile in
                let isSelected = (profile.id == selectedPersona)
                let accent = PhiPersonaAccent.color(for: profile)

                Button {
                    onSelect(profile.id)
                } label: {
                    HStack(spacing: 5) {
                        Circle()
                            .fill(isSelected ? accent : SelfwarePalette.textMuted.opacity(0.6))
                            .frame(width: 6.5, height: 6.5)
                        Text(profile.displayName)
                            .font(.caption.weight(isSelected ? .semibold : .medium))
                            .foregroundStyle(isSelected ? SelfwarePalette.textPrimary : SelfwarePalette.textSecondary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.85)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 7)
                    .frame(minHeight: 34)
                    .frame(maxWidth: .infinity)
                    .background(
                        isSelected
                            ? accent.opacity(colorScheme == .dark ? 0.18 : 0.12)
                            : SelfwarePalette.panelAlt
                    )
                    .overlay(
                        Capsule()
                            .strokeBorder(
                                isSelected ? accent.opacity(0.85) : SelfwarePalette.hairline,
                                lineWidth: isSelected ? 1.25 : 1.0
                            )
                    )
                    .clipShape(Capsule())
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("persona_picker_\(profile.id.rawValue)")
                .accessibilityLabel("Persona: \(profile.displayName)")
                .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                .accessibilityHint(profile.tagline)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("persona_picker")
    }
}

// MARK: - Bounded Contextual Under-Mascot Caption

/// Context-aware under-mascot caption adapting to active screen, mascot state, micro-app, and persona.
public struct PhiPersonaCaptionView: View {
    public enum CaptionStyle: String, Sendable, Equatable {
        case hero
        case inline
    }

    public let output: PersonaCopyOutput
    public let style: CaptionStyle
    public let isAirgapped: Bool
    public let showTagline: Bool

    public init(
        output: PersonaCopyOutput,
        style: CaptionStyle = .hero,
        isAirgapped: Bool = true,
        showTagline: Bool = false
    ) {
        self.output = output
        self.style = style
        self.isAirgapped = isAirgapped
        self.showTagline = showTagline
    }

    private var profile: PersonaProfile {
        SelfwarePersonaFallback.profile(for: output.personaId)
    }

    private var accent: Color {
        PhiPersonaAccent.color(for: output)
    }

    private var textInk: Color {
        PhiPersonaAccent.textColor(for: output)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: style == .hero ? 6 : 4) {
            HStack(spacing: 6) {
                Circle()
                    .fill(accent)
                    .frame(width: 6.5, height: 6.5)
                Text(profile.displayName.uppercased())
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(textInk)
                Spacer(minLength: 4)
                Text(isAirgapped ? "0 B CLOUD" : "LOCAL LAN")
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(isAirgapped ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.chromeAccentInk)
            }

            Text(output.caption)
                .font(style == .hero ? .callout : .caption)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .multilineTextAlignment(.leading)
                .lineLimit(3)

            if showTagline, !profile.tagline.isEmpty {
                Text(profile.tagline)
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, style == .hero ? 14 : 11)
        .padding(.vertical, style == .hero ? 10 : 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: style == .hero ? 14 : 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .overlay(alignment: .leading) {
            RoundedRectangle(cornerRadius: 2)
                .fill(accent.opacity(0.85))
                .frame(width: 3)
                .padding(.vertical, 8)
                .padding(.leading, 1)
        }
        .clipShape(RoundedRectangle(cornerRadius: style == .hero ? 14 : 10))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("persona_caption_\(output.personaId.rawValue)")
        .accessibilityLabel("\(profile.displayName): \(output.caption)")
    }
}

// MARK: - Compact Orb Hint Pill (<= 36 chars)

/// Compact translucent pill displaying the persona's bounded `compactHint` (`<= 36` chars)
/// alongside the ~46–56pt Floating Phi Orb without altering `OrbSnapGeometry`.
public struct PhiCompactOrbHintPill: View {
    public let output: PersonaCopyOutput

    @Environment(\.colorScheme) private var colorScheme

    public init(output: PersonaCopyOutput) {
        self.output = output
    }

    private var accent: Color {
        PhiPersonaAccent.color(for: output)
    }

    public var body: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(accent)
                .frame(width: 6, height: 6)
            Text(output.compactHint)
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .lineLimit(1)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .background(
            Capsule()
                .fill(SelfwarePalette.panel.opacity(colorScheme == .dark ? 0.94 : 0.97))
        )
        .overlay(
            Capsule()
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .shadow(
            color: Color.black.opacity(colorScheme == .dark ? 0.45 : 0.16),
            radius: 10,
            x: 0,
            y: 3
        )
        .accessibilityIdentifier("compact_orb_hint_pill")
        .accessibilityLabel("Phi orb hint: \(output.compactHint)")
    }
}
