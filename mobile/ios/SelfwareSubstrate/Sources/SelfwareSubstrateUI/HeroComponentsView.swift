import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Deterministic idle stall-guidance stages for the Hero launch screen:
/// - `active`: fresh arrival or user already interacted / listening / morphing.
/// - `guidePrimaryCta`: paused >= 4.5s -> soft breathing halo + animated bounce cue onto the shining CTA.
/// - `guideFloatingOrb`: paused >= 9.0s -> keeps CTA inviting while adding a subtle cue toward the Floating Phi Orb.
public enum HeroStallGuideStage: String, Equatable, Sendable {
    case active = "active"
    case guidePrimaryCta = "guide_primary_cta"
    case guideFloatingOrb = "guide_floating_orb"
}

/// Pure-Swift deterministic timing & threshold solver for Hero idle stall guidance.
public enum HeroStallGuideLogic {
    public static let primaryCtaStallSeconds: Double = 4.5
    public static let floatingOrbStallSeconds: Double = 9.0

    public static func resolveStage(
        idleSeconds: Double,
        hasInteracted: Bool,
        isListening: Bool,
        isMorphing: Bool
    ) -> HeroStallGuideStage {
        guard !hasInteracted, !isListening, !isMorphing, idleSeconds.isFinite else {
            return .active
        }
        if idleSeconds >= floatingOrbStallSeconds {
            return .guideFloatingOrb
        }
        if idleSeconds >= primaryCtaStallSeconds {
            return .guidePrimaryCta
        }
        return .active
    }

    /// Subtle tranquil default curve rendered behind the Hero canvas when no app is open.
    public static let defaultHeroCurve = AmbientCurveBackdropModel(
        normalizedPoints: [0.32, 0.38, 0.35, 0.48, 0.44, 0.58, 0.64, 0.72],
        polarity: .rising,
        intensity: 0.08,
        observedSubject: "Sacred Space",
        windowLabel: "local"
    )
}

/// Full-bleed, unmarked episodic-memory performance curve rendered behind the fullscreen canvas.
/// Zero axis lines, zero ticks, zero text, strictly non-interactive, and contrast-clamped (`0.04...0.22`).
public struct AmbientCurveBackdropView: View {
    public let curve: AmbientCurveBackdropModel?

    @Environment(\.colorScheme) private var colorScheme

    public init(curve: AmbientCurveBackdropModel?) {
        self.curve = curve
    }

    private func strokeColor(for polarity: CurvePolarity) -> Color {
        let isDark = colorScheme == .dark
        switch polarity {
        case .rising:
            return isDark ? Color(red: 0.204, green: 0.827, blue: 0.600) : Color(red: 0.020, green: 0.588, blue: 0.412)
        case .flat:
            return isDark ? Color(red: 0.580, green: 0.639, blue: 0.722) : Color(red: 0.392, green: 0.455, blue: 0.545)
        case .drawdown:
            return isDark ? Color(red: 0.973, green: 0.443, blue: 0.443) : Color(red: 0.725, green: 0.110, blue: 0.110)
        case .volatile:
            return isDark ? Color(red: 0.376, green: 0.647, blue: 0.980) : Color(red: 0.145, green: 0.388, blue: 0.922)
        }
    }

    public var body: some View {
        if let curve, curve.normalizedPoints.count >= 2 {
            let pts = curve.normalizedPoints
            let base = strokeColor(for: curve.polarity)
            let washAlpha = curve.clampedIntensity * (colorScheme == .dark ? 1.0 : 0.82)
            let strokeAlpha = min(washAlpha * 2.1, 0.34)

            Canvas { context, size in
                guard size.width > 1, size.height > 1 else { return }
                let bandTop = size.height * 0.28
                let bandSpan = size.height * 0.42
                let stepX = size.width / CGFloat(max(pts.count - 1, 1))
                let coords: [CGPoint] = pts.enumerated().map { idx, norm in
                    let clamped = min(max(norm.isFinite ? norm : 0.5, 0.0), 1.0)
                    return CGPoint(
                        x: CGFloat(idx) * stepX,
                        y: bandTop + CGFloat(1.0 - clamped) * bandSpan
                    )
                }

                var line = Path()
                line.move(to: coords[0])
                for i in 0..<(coords.count - 1) {
                    let p0 = coords[max(0, i - 1)]
                    let p1 = coords[i]
                    let p2 = coords[i + 1]
                    let p3 = coords[min(coords.count - 1, i + 2)]
                    let c1 = CGPoint(x: p1.x + (p2.x - p0.x) / 6.0, y: p1.y + (p2.y - p0.y) / 6.0)
                    let c2 = CGPoint(x: p2.x - (p3.x - p1.x) / 6.0, y: p2.y - (p3.y - p1.y) / 6.0)
                    line.addCurve(to: p2, control1: c1, control2: c2)
                }

                var fill = line
                fill.addLine(to: CGPoint(x: size.width, y: size.height))
                fill.addLine(to: CGPoint(x: 0, y: size.height))
                fill.closeSubpath()

                context.fill(
                    fill,
                    with: .linearGradient(
                        Gradient(colors: [
                            base.opacity(washAlpha),
                            base.opacity(washAlpha * 0.35),
                            Color.clear,
                        ]),
                        startPoint: CGPoint(x: 0, y: bandTop),
                        endPoint: CGPoint(x: 0, y: size.height)
                    )
                )
                context.stroke(
                    line,
                    with: .color(base.opacity(strokeAlpha)),
                    style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round)
                )
            }
            .ignoresSafeArea()
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

/// Prominent primary Voice-Morph CTA button with sweeping diagonal specular shine
/// and animated idle stall-guidance cue.
public struct ShiningPrimarySpeakButton: View {
    public let isListening: Bool
    public let isLocalPcmOnly: Bool
    public let stallStage: HeroStallGuideStage
    public let calmMode: Bool
    public let accentColor: Color
    public let onTap: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var shineOffset: CGFloat = -0.85
    @State private var guideRipple: CGFloat = 0.0
    @State private var arrowBounce: CGFloat = 0.0

    public init(
        isListening: Bool,
        isLocalPcmOnly: Bool,
        stallStage: HeroStallGuideStage,
        calmMode: Bool,
        accentColor: Color,
        onTap: @escaping () -> Void
    ) {
        self.isListening = isListening
        self.isLocalPcmOnly = isLocalPcmOnly
        self.stallStage = stallStage
        self.calmMode = calmMode
        self.accentColor = accentColor
        self.onTap = onTap
    }

    private var isGuiding: Bool {
        stallStage != .active && !isListening
    }

    private var primaryLabel: String {
        if isListening {
            return isLocalPcmOnly ? "Mic Live · Tap to Stop" : "Listening · Tap to Morph"
        }
        return "Speak to Build an App"
    }

    private var subLabel: String {
        isListening ? "On-device audio · 0 B cloud" : "Strictly on-device · 0 B cloud"
    }

    private var fillColors: [Color] {
        if isListening {
            return [SelfwarePalette.statusVerified, Color(red: 0.016, green: 0.471, blue: 0.341)]
        }
        if colorScheme == .dark {
            return [Color(red: 0.145, green: 0.388, blue: 0.922), Color(red: 0.231, green: 0.510, blue: 0.965)]
        }
        return [Color(red: 0.114, green: 0.306, blue: 0.847), Color(red: 0.145, green: 0.388, blue: 0.922)]
    }

    public var body: some View {
        VStack(spacing: 8) {
            ZStack {
                if isGuiding && !calmMode {
                    RoundedRectangle(cornerRadius: 20, style: .continuous)
                        .strokeBorder(accentColor.opacity(Double(1.0 - guideRipple) * 0.48), lineWidth: 2)
                        .scaleEffect(x: 1.0 + guideRipple * 0.045, y: 1.0 + guideRipple * 0.10)
                        .allowsHitTesting(false)
                }

                Button(action: onTap) {
                    HStack(spacing: 12) {
                        ZStack {
                            Circle()
                                .fill(Color.white.opacity(0.18))
                                .frame(width: 34, height: 34)
                            Image(systemName: isListening ? "stop.fill" : "mic.fill")
                                .font(.callout.weight(.bold))
                                .foregroundStyle(Color.white)
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(primaryLabel)
                                .font(.subheadline.weight(.bold))
                                .foregroundStyle(Color.white)
                                .lineLimit(1)
                            Text(subLabel)
                                .font(.caption2.monospaced())
                                .foregroundStyle(Color.white.opacity(0.88))
                                .lineLimit(1)
                        }
                    }
                    .padding(.horizontal, 18)
                    .padding(.vertical, 13)
                    .frame(maxWidth: .infinity, minHeight: 58)
                    .background(
                        LinearGradient(
                            colors: fillColors,
                            startPoint: .leading,
                            endPoint: .trailing
                        )
                    )
                    .overlay {
                        if !calmMode {
                            GeometryReader { geo in
                                LinearGradient(
                                    colors: [
                                        Color.clear,
                                        Color.white.opacity(isGuiding ? 0.34 : 0.24),
                                        Color.white.opacity(isGuiding ? 0.44 : 0.30),
                                        Color.clear,
                                    ],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                                .frame(width: max(64, geo.size.width * 0.40))
                                .rotationEffect(.degrees(18))
                                .offset(x: shineOffset * geo.size.width)
                                .allowsHitTesting(false)
                            }
                            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                        }
                    }
                    .overlay(
                        RoundedRectangle(cornerRadius: 18, style: .continuous)
                            .strokeBorder(
                                Color.white.opacity(isGuiding ? 0.52 : 0.26),
                                lineWidth: isGuiding ? 1.5 : 1.0
                            )
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                    .shadow(
                        color: fillColors[0].opacity(isGuiding ? 0.35 : 0.20),
                        radius: isGuiding ? 12 : 6,
                        y: 4
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("hero_primary_speak_cta")
                .accessibilityLabel("\(primaryLabel). \(subLabel)")
            }

            if isGuiding {
                let guideText = (stallStage == .guideFloatingOrb)
                    ? "Tap Speak above, pick a starter below, or tap the Phi Orb for Health & Vault"
                    : "Tap Speak above and describe any private app — or pick a starter below"
                HStack(spacing: 6) {
                    Image(systemName: "chevron.up")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .offset(y: calmMode ? 0 : arrowBounce)
                    Text(guideText)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(SelfwarePalette.panelAlt.opacity(0.96))
                .overlay(
                    Capsule()
                        .strokeBorder(accentColor.opacity(0.42), lineWidth: 1)
                )
                .clipShape(Capsule())
                .transition(.opacity)
                .accessibilityIdentifier("hero_stall_guide_hint")
            }
        }
        .onAppear {
            startAnimationsIfNeeded()
        }
        .onChangeCompat(of: calmMode) { _ in
            startAnimationsIfNeeded()
        }
        .onChangeCompat(of: isGuiding) { _ in
            startAnimationsIfNeeded()
        }
    }

    private func startAnimationsIfNeeded() {
        guard !calmMode else {
            shineOffset = -0.85
            guideRipple = 0.0
            arrowBounce = 0.0
            return
        }
        shineOffset = -0.85
        withAnimation(.easeInOut(duration: 2.6).repeatForever(autoreverses: false)) {
            shineOffset = 1.45
        }
        if isGuiding {
            guideRipple = 0.0
            withAnimation(.easeOut(duration: 1.5).repeatForever(autoreverses: false)) {
                guideRipple = 1.0
            }
            arrowBounce = -2.5
            withAnimation(.easeInOut(duration: 0.85).repeatForever(autoreverses: true)) {
                arrowBounce = 2.0
            }
        } else {
            guideRipple = 0.0
            arrowBounce = 0.0
        }
    }
}

/// Compact dismissible Smart Ambiguity Clarification pill (`<= 4` quick-pick chips).
public struct SmartClarificationOrbPillView: View {
    public let prompt: ClarificationPromptModel
    public let accentColor: Color
    public let onSelectOption: (ClarificationOptionModel) -> Void
    public let onDismiss: () -> Void

    public init(
        prompt: ClarificationPromptModel,
        accentColor: Color,
        onSelectOption: @escaping (ClarificationOptionModel) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.prompt = prompt
        self.accentColor = accentColor
        self.onSelectOption = onSelectOption
        self.onDismiss = onDismiss
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(prompt.question)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.caption2.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("smart_clarification_dismiss")
                .accessibilityLabel("Dismiss clarification")
            }

            HStack(spacing: 6) {
                ForEach(Array(prompt.options.prefix(4))) { opt in
                    Button {
                        onSelectOption(opt)
                    } label: {
                        Text(opt.label)
                            .font(.caption2.monospaced().weight(opt.isLocaleDefault ? .bold : .medium))
                            .foregroundStyle(opt.isLocaleDefault ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textPrimary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            .background(
                                opt.isLocaleDefault
                                    ? accentColor.opacity(0.14)
                                    : SelfwarePalette.panelAlt
                            )
                            .overlay(
                                Capsule()
                                    .strokeBorder(
                                        opt.isLocaleDefault ? accentColor.opacity(0.72) : SelfwarePalette.hairline,
                                        lineWidth: 1
                                    )
                            )
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("clarification_option_\(opt.id)")
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel.opacity(0.97))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(accentColor.opacity(0.55), lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .shadow(color: Color.black.opacity(0.12), radius: 8, y: 3)
        .accessibilityIdentifier("smart_clarification_pill")
    }
}
