import SelfwareCoreBridge
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Semantic OLED-friendly dark surface & WCAG AA (>= 4.5:1) color palette shared across iOS Substrate UI.
/// Uses elevated obsidian grays (#0D1117 -> #161B22 -> #1C232D) instead of pure #000000 to preserve depth cues.
public enum SelfwarePalette {
    // Elevated dark surfaces (semantic elevation ladder)
    public static let canvas = Color(red: 0.051, green: 0.067, blue: 0.090)        // #0D1117
    public static let panel = Color(red: 0.086, green: 0.106, blue: 0.133)         // #161B22
    public static let panelAlt = Color(red: 0.110, green: 0.137, blue: 0.176)      // #1C232D
    public static let hairline = Color(red: 0.176, green: 0.212, blue: 0.259)      // #2D3642

    // High-contrast text ladder (all >= 4.5:1 WCAG AA on canvas, panel, and panelAlt)
    public static let textPrimary = Color(red: 0.941, green: 0.965, blue: 0.988)   // #F0F6FC
    public static let textSecondary = Color(red: 0.651, green: 0.710, blue: 0.776) // #A6B5C6
    public static let textMuted = Color(red: 0.545, green: 0.596, blue: 0.659)     // #8B98A8 (>= 4.8:1 on panelAlt)

    // Brand accents
    public static let phiAmber = Color(red: 0.910, green: 0.514, blue: 0.165)      // #E8832A
    public static let phiGold = Color(red: 0.961, green: 0.690, blue: 0.153)       // #F5B027

    // Honest semantic tool & control-plane state tokens
    public static let statusVerified = Color(red: 0.247, green: 0.725, blue: 0.314) // #3FB950 Verified / Bloom
    public static let statusPartial = Color(red: 0.898, green: 0.663, blue: 0.231)  // #E5A93B Needs Approval / Partial
    public static let statusBlocked = Color(red: 0.973, green: 0.318, blue: 0.286)  // #F85149 Guardrail Trip / Error
    public static let statusInfo = Color(red: 0.345, green: 0.651, blue: 1.000)     // #58A6FF Running / Info

    // Control-plane semantic aliases
    public static let stateRunning = statusInfo
    public static let stateApproval = statusPartial
    public static let stateVerified = statusVerified
    public static let stateGuardrail = statusBlocked

    /// Relative luminance & WCAG 2.1 contrast helper for automated accessibility verification.
    public struct Rgb: Equatable, Sendable {
        public let r: Double
        public let g: Double
        public let b: Double

        public init(_ r: Double, _ g: Double, _ b: Double) {
            self.r = r
            self.g = g
            self.b = b
        }

        public var relativeLuminance: Double {
            func linear(_ c: Double) -> Double {
                c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
            }
            return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }

        public func contrastRatio(against other: Rgb) -> Double {
            let l1 = max(relativeLuminance, other.relativeLuminance)
            let l2 = min(relativeLuminance, other.relativeLuminance)
            return (l1 + 0.05) / (l2 + 0.05)
        }
    }

    public static let canvasRgb = Rgb(0.051, 0.067, 0.090)
    public static let panelRgb = Rgb(0.086, 0.106, 0.133)
    public static let panelAltRgb = Rgb(0.110, 0.137, 0.176)
    public static let textPrimaryRgb = Rgb(0.941, 0.965, 0.988)
    public static let textSecondaryRgb = Rgb(0.651, 0.710, 0.776)
    public static let textMutedRgb = Rgb(0.545, 0.596, 0.659)
    public static let statusVerifiedRgb = Rgb(0.247, 0.725, 0.314)
    public static let statusPartialRgb = Rgb(0.898, 0.663, 0.231)
    public static let statusBlockedRgb = Rgb(0.973, 0.318, 0.286)
    public static let statusInfoRgb = Rgb(0.345, 0.651, 1.000)
}

/// Ergonomic spacing, HIG touch-target minimums, and concise transition bounds.
public enum SelfwareMetrics {
    /// Apple HIG minimum touch target (`44x44 pt`).
    public static let minTouchTarget: CGFloat = 44
    public static let screenPadding: CGFloat = 16
    public static let cardPadding: CGFloat = 16
    public static let sectionSpacing: CGFloat = 16
    public static let elementSpacing: CGFloat = 10
    public static let cardCornerRadius: CGFloat = 14
    public static let chipCornerRadius: CGFloat = 10

    /// Purposeful motion bounds (150–300 ms).
    public static let fastTransitionSeconds: Double = 0.18
    public static let standardTransitionSeconds: Double = 0.24

    /// Dual-font minimum point floors (body >= 16pt, monospace >= 13pt).
    public static let minBodyPointSize: CGFloat = 16
    public static let minMonoPointSize: CGFloat = 13

    /// Wide-screen iPad / macOS readable column bounds so hero & sheets stay centered instead of stretched.
    public static let heroMaxColumnWidth: CGFloat = 680
    public static let wideContentMaxWidth: CGFloat = 860
}

/// Idiom helper distinguishing iPadOS vs iPhoneOS at runtime for adaptive RAM tier labels and sheet sizing.
public enum SelfwareDeviceIdiom {
    @MainActor
    public static var isPad: Bool {
        #if canImport(UIKit) && !os(macOS)
        return UIDevice.current.userInterfaceIdiom == .pad
        #else
        return false
        #endif
    }
}

/// Dual-font Dynamic Type hierarchy: SF Pro for reasoning/navigation, crisp monospace (>= 13pt) for telemetry/diffs.
public enum SelfwareTypography {
    public static let screenTitle: Font = .title2.weight(.bold)
    public static let cardTitle: Font = .headline.weight(.semibold)
    /// Body text defaults to Apple Dynamic Type `.body` (17pt base, scales cleanly).
    public static let body: Font = .body
    public static let bodySecondary: Font = .callout
    public static let sectionLabel: Font = .footnote.monospaced().weight(.semibold)
    public static let monoCode: Font = .system(.footnote, design: .monospaced)
    public static let monoBadge: Font = .system(.footnote, design: .monospaced).weight(.semibold)
    public static let monoMetric: Font = .title2.monospaced().weight(.bold)
}

/// Centralized `< 100 ms` tactile response and attention-only haptic milestone cues.
public enum SelfwareHaptics {
    /// Light immediate tactile feedback for interactive taps.
    @MainActor
    public static func tap() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UIImpactFeedbackGenerator(style: .light)
        generator.impactOccurred(intensity: 0.7)
        #endif
    }

    /// Subtle selection tick when switching apps, tabs, or modes.
    @MainActor
    public static func selection() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UISelectionFeedbackGenerator()
        generator.selectionChanged()
        #endif
    }

    /// Distinct milestone cue when a run reaches a verified / Bloom / completed state.
    @MainActor
    public static func milestoneVerified() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UINotificationFeedbackGenerator()
        generator.notificationOccurred(.success)
        #endif
    }

    /// Distinct milestone cue when human approval or attention is required.
    @MainActor
    public static func milestoneApproval() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UINotificationFeedbackGenerator()
        generator.notificationOccurred(.warning)
        #endif
    }

    /// Distinct milestone cue on guardrail trip, failure, or unexpected egress.
    @MainActor
    public static func milestoneGuardrail() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UINotificationFeedbackGenerator()
        generator.notificationOccurred(.error)
        #endif
    }
}

public extension View {
    /// Guarantees Apple HIG `44x44 pt` minimum hit target without shrinking larger views.
    func higTouchTarget() -> some View {
        frame(minWidth: SelfwareMetrics.minTouchTarget, minHeight: SelfwareMetrics.minTouchTarget)
            .contentShape(Rectangle())
    }

    /// Shared elevated card chrome with crisp hairline border and generous inner padding.
    func selfwareCard(
        background: Color = SelfwarePalette.panel,
        borderColor: Color = SelfwarePalette.hairline,
        lineWidth: CGFloat = 1,
        padding: CGFloat = SelfwareMetrics.cardPadding
    ) -> some View {
        self.padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(background)
            .overlay(
                RoundedRectangle(cornerRadius: SelfwareMetrics.cardCornerRadius)
                    .strokeBorder(borderColor, lineWidth: lineWidth)
            )
            .clipShape(RoundedRectangle(cornerRadius: SelfwareMetrics.cardCornerRadius))
    }

    /// Purposeful `180–240 ms` transition that respects OS Reduce Motion with a simple crossfade.
    func selfwareTransition<V: Equatable>(value: V, calmMode: Bool) -> some View {
        animation(
            calmMode
                ? .easeInOut(duration: SelfwareMetrics.fastTransitionSeconds)
                : .easeOut(duration: SelfwareMetrics.standardTransitionSeconds),
            value: value
        )
    }

    /// Centers a column cleanly inside wide iPad / macOS containers while filling compact iPhone widths.
    func selfwareCenteredColumn(maxWidth: CGFloat = SelfwareMetrics.heroMaxColumnWidth) -> some View {
        self.frame(maxWidth: maxWidth, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .center)
    }

    /// Adaptive iPad vs iPhone sheet sizing (`.presentationSizing(.page)` + `.large` detent on iPad;
    /// `[.medium, .large]` detents on iPhone).
    @MainActor
    @ViewBuilder
    func selfwareAdaptiveSheetPresentation() -> some View {
        if SelfwareDeviceIdiom.isPad {
            #if compiler(>=6.0)
            if #available(iOS 18.0, macOS 15.0, *) {
                self.presentationDetents([.large])
                    .presentationSizing(.page)
                    .presentationDragIndicator(.visible)
            } else {
                self.presentationDetents([.large])
                    .presentationDragIndicator(.visible)
            }
            #else
            self.presentationDetents([.large])
                .presentationDragIndicator(.visible)
            #endif
        } else {
            self.presentationDetents([.medium, .large])
                .presentationDragIndicator(.visible)
        }
    }
}

public extension HexColor {
    /// Converts a safely parsed `HexColor` into a native SwiftUI `Color`.
    var swiftUIColor: Color {
        Color(red: red, green: green, blue: blue)
    }
}

public extension Color {
    /// Safe `#RRGGBB` parser falling back to Selfware Amber (`#E8832A`) on invalid input.
    static func fromHexOrAmber(_ hex: String?) -> Color {
        HexColor.parse(hex).swiftUIColor
    }
}

/// Honest verification badge following Selfware's zero-optimistic-green policy.
public struct HonestStatusBadge: View {
    public enum Level: Sendable, Equatable {
        case verified
        case partial
        case blocked
        case info

        var foreground: Color {
            switch self {
            case .verified: return SelfwarePalette.statusVerified
            case .partial: return SelfwarePalette.statusPartial
            case .blocked: return SelfwarePalette.statusBlocked
            case .info: return SelfwarePalette.statusInfo
            }
        }
    }

    private let label: String
    private let level: Level

    public init(_ label: String, level: Level) {
        self.label = label
        self.level = level
    }

    public var body: some View {
        Text(label)
            .font(SelfwareTypography.monoBadge)
            .foregroundStyle(level.foreground)
            .lineLimit(1)
            .minimumScaleFactor(0.85)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(level.foreground.opacity(0.14))
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(level.foreground.opacity(0.45), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .accessibilityLabel("Status: \(label)")
    }
}
