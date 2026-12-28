import SelfwareCoreBridge
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
#if canImport(AppKit)
import AppKit
#endif

/// Architectural Light + Dark ("Less Phi") adaptive palette and Pass A semantic OLED dark tokens
/// shared across the iOS, iPadOS, and macOS Substrate UI.
///
/// - Adaptive Light/Dark Surfaces: Crisp Paper (`#F8F9FA` / `#FFFFFF`) in light mode; Studio Carbon (`#0A0C0F` / `#111418` / `#161B22`) in dark mode.
/// - Pass A OLED Elevation Ladder: `#0D1117` canvas -> `#161B22` surface -> `#1C232D` elevated, `#8B98A8` muted text (`>= 4.8:1` WCAG AA).
/// - Chrome accent: Cool Steel-Cobalt (`#3B82F6` light / `#60A5FA` dark).
/// - Semantic Control-Plane states: `stateRunning #58A6FF`, `stateApproval #E5A93B`, `stateVerified #3FB950`, `stateGuardrail #F85149`.
/// - Warm fox fur tones remain strictly scoped to `PhiMascotView` and explicit amber accents.
public enum SelfwarePalette {
    // MARK: - Canonical Light & Dark Hex Tokens (Backward-Compatible Architectural Contract)

    public static let lightCanvasHex = HexColor(red: 0.973, green: 0.976, blue: 0.980, hex: "#F8F9FA")
    public static let darkCanvasHex = HexColor(red: 0.039, green: 0.047, blue: 0.059, hex: "#0A0C0F")

    public static let lightPanelHex = HexColor(red: 1.000, green: 1.000, blue: 1.000, hex: "#FFFFFF")
    public static let darkPanelHex = HexColor(red: 0.067, green: 0.078, blue: 0.094, hex: "#111418")

    public static let lightPanelAltHex = HexColor(red: 0.945, green: 0.961, blue: 0.976, hex: "#F1F5F9")
    public static let darkPanelAltHex = HexColor(red: 0.086, green: 0.106, blue: 0.133, hex: "#161B22")

    public static let lightHairlineHex = HexColor(red: 0.886, green: 0.910, blue: 0.941, hex: "#E2E8F0")
    public static let darkHairlineHex = HexColor(red: 0.137, green: 0.165, blue: 0.204, hex: "#232A34")

    public static let lightChromeAccentHex = HexColor(red: 0.231, green: 0.510, blue: 0.965, hex: "#3B82F6")
    public static let darkChromeAccentHex = HexColor(red: 0.376, green: 0.647, blue: 0.980, hex: "#60A5FA")

    public static let lightStatusVerifiedHex = HexColor(red: 0.020, green: 0.588, blue: 0.412, hex: "#059669")
    public static let lightEmeraldAccentHex = HexColor(red: 0.063, green: 0.725, blue: 0.506, hex: "#10B981")
    public static let darkStatusVerifiedHex = HexColor(red: 0.204, green: 0.827, blue: 0.600, hex: "#34D399")

    public static let lightStatusBlockedHex = HexColor(red: 0.882, green: 0.114, blue: 0.282, hex: "#E11D48")
    public static let darkStatusBlockedHex = HexColor(red: 0.984, green: 0.443, blue: 0.522, hex: "#FB7185")

    // WCAG 2.1 AA-compliant Light-mode text/foreground ink tokens (>= 4.5:1 on #F8F9FA, #FFFFFF, #F1F5F9, and 14% badge tints)
    public static let lightChromeAccentInkHex = HexColor(red: 0.114, green: 0.306, blue: 0.847, hex: "#1D4ED8")
    public static let lightStatusVerifiedInkHex = HexColor(red: 0.024, green: 0.373, blue: 0.275, hex: "#065F46")
    public static let lightStatusBlockedInkHex = HexColor(red: 0.745, green: 0.071, blue: 0.235, hex: "#BE123C")
    public static let lightStatusPartialInkHex = HexColor(red: 0.573, green: 0.251, blue: 0.055, hex: "#92400E")
    public static let darkStatusPartialHex = HexColor(red: 0.984, green: 0.749, blue: 0.141, hex: "#FBBF24")
    public static let lightTextMutedHex = HexColor(red: 0.278, green: 0.333, blue: 0.412, hex: "#475569")
    public static let darkTextMutedHex = HexColor(red: 0.580, green: 0.639, blue: 0.722, hex: "#94A3B8")

    // MARK: - Pass A Semantic OLED Dark Elevation & State Hex Tokens

    /// Pass A elevated obsidian OLED dark surfaces (`#0D1117` -> `#161B22` -> `#1C232D`, never `#000000`).
    public static let oledCanvasHex = HexColor(red: 0.051, green: 0.067, blue: 0.090, hex: "#0D1117")
    public static let oledSurfaceHex = HexColor(red: 0.086, green: 0.106, blue: 0.133, hex: "#161B22")
    public static let oledElevatedHex = HexColor(red: 0.110, green: 0.137, blue: 0.176, hex: "#1C232D")
    public static let oledHairlineHex = HexColor(red: 0.176, green: 0.212, blue: 0.259, hex: "#2D3642")

    /// Pass A high-contrast OLED text ladder (`>= 4.8:1` WCAG AA across canvas, surface, and elevated cards).
    public static let oledTextPrimaryHex = HexColor(red: 0.941, green: 0.965, blue: 0.988, hex: "#F0F6FC")
    public static let oledTextSecondaryHex = HexColor(red: 0.651, green: 0.710, blue: 0.776, hex: "#A6B5C6")
    public static let oledTextMutedHex = HexColor(red: 0.545, green: 0.596, blue: 0.659, hex: "#8B98A8")

    /// Pass A semantic control-plane state hex tokens.
    public static let stateRunningHex = HexColor(red: 0.345, green: 0.651, blue: 1.000, hex: "#58A6FF")
    public static let stateApprovalHex = HexColor(red: 0.898, green: 0.663, blue: 0.231, hex: "#E5A93B")
    public static let stateVerifiedHex = HexColor(red: 0.247, green: 0.725, blue: 0.314, hex: "#3FB950")
    public static let stateGuardrailHex = HexColor(red: 0.973, green: 0.318, blue: 0.286, hex: "#F85149")

    public static let oledCanvas = oledCanvasHex.swiftUIColor
    public static let oledSurface = oledSurfaceHex.swiftUIColor
    public static let oledElevated = oledElevatedHex.swiftUIColor
    public static let oledHairline = oledHairlineHex.swiftUIColor
    public static let oledTextPrimary = oledTextPrimaryHex.swiftUIColor
    public static let oledTextSecondary = oledTextSecondaryHex.swiftUIColor
    public static let oledTextMuted = oledTextMutedHex.swiftUIColor

    // MARK: - Adaptive Dynamic Colors

    public static let canvas = adaptive(light: lightCanvasHex, dark: darkCanvasHex)
    public static let panel = adaptive(light: lightPanelHex, dark: darkPanelHex)
    public static let panelAlt = adaptive(light: lightPanelAltHex, dark: darkPanelAltHex)
    public static let hairline = adaptive(light: lightHairlineHex, dark: darkHairlineHex)

    public static let textPrimary = adaptive(
        light: HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A"),
        dark: HexColor(red: 0.945, green: 0.961, blue: 0.976, hex: "#F1F5F9")
    )
    public static let textSecondary = adaptive(
        light: lightTextMutedHex,
        dark: darkTextMutedHex
    )
    public static let textMuted = adaptive(
        light: lightTextMutedHex,
        dark: darkTextMutedHex
    )

    /// Primary restrained UI chrome accent: Cool Steel-Cobalt (`#3B82F6` light / `#60A5FA` dark).
    public static let chromeAccent = adaptive(light: lightChromeAccentHex, dark: darkChromeAccentHex)
    /// WCAG 2.1 AA foreground ink for Steel-Cobalt text/labels (`#1D4ED8` light / `#60A5FA` dark).
    public static let chromeAccentInk = adaptive(light: lightChromeAccentInkHex, dark: darkChromeAccentHex)
    public static let steelCobalt = chromeAccent
    public static let steelCobaltBright = adaptive(
        light: HexColor.steelCobaltFallback,
        dark: darkChromeAccentHex
    )

    /// Semantic verified receipt accent for rings/borders (`#059669` light / `#34D399` dark).
    public static let statusVerified = adaptive(
        light: lightStatusVerifiedHex,
        dark: darkStatusVerifiedHex
    )
    /// WCAG 2.1 AA foreground ink for verified/emerald text/labels (`#065F46` light / `#34D399` dark).
    public static let statusVerifiedInk = adaptive(
        light: lightStatusVerifiedInkHex,
        dark: darkStatusVerifiedHex
    )
    public static let emeraldInk = statusVerifiedInk
    /// Vibrant Emerald accent for rings, indicators, and persona accents (`#10B981` light / `#34D399` dark).
    public static let emeraldAccent = adaptive(
        light: lightEmeraldAccentHex,
        dark: darkStatusVerifiedHex
    )
    public static let statusPartial = adaptive(
        light: HexColor(red: 0.851, green: 0.467, blue: 0.024, hex: "#D97706"),
        dark: darkStatusPartialHex
    )
    public static let statusPartialInk = adaptive(
        light: lightStatusPartialInkHex,
        dark: darkStatusPartialHex
    )
    public static let statusBlocked = adaptive(
        light: lightStatusBlockedHex,
        dark: darkStatusBlockedHex
    )
    public static let statusBlockedInk = adaptive(
        light: lightStatusBlockedInkHex,
        dark: darkStatusBlockedHex
    )
    public static let statusInfo = chromeAccent

    /// Control-plane semantic state tokens (`#58A6FF`, `#E5A93B`, `#3FB950`, `#F85149`).
    public static let stateRunning = stateRunningHex.swiftUIColor
    public static let stateApproval = stateApprovalHex.swiftUIColor
    public static let stateVerified = stateVerifiedHex.swiftUIColor
    public static let stateGuardrail = stateGuardrailHex.swiftUIColor

    /// Dark ink (`#0F172A`) for high-contrast text on bright accent fills.
    public static let inkOnLightFill = Color(red: 0.059, green: 0.090, blue: 0.165)

    /// Brand warm-amber accents used by mascot & control-plane highlights.
    public static let phiAmber = Color(red: 0.910, green: 0.514, blue: 0.165)
    public static let phiGold = Color(red: 0.961, green: 0.690, blue: 0.153)

    // MARK: - WCAG 2.1 Relative Luminance & Contrast Helper (Pass A)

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

        public init(hexColor: HexColor) {
            self.r = hexColor.red
            self.g = hexColor.green
            self.b = hexColor.blue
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

    public static let canvasRgb = Rgb(0.051, 0.067, 0.090)         // #0D1117
    public static let panelRgb = Rgb(0.086, 0.106, 0.133)          // #161B22
    public static let panelAltRgb = Rgb(0.110, 0.137, 0.176)       // #1C232D
    public static let textPrimaryRgb = Rgb(0.941, 0.965, 0.988)    // #F0F6FC
    public static let textSecondaryRgb = Rgb(0.651, 0.710, 0.776)  // #A6B5C6
    public static let textMutedRgb = Rgb(0.545, 0.596, 0.659)      // #8B98A8 (>= 4.8:1 on #1C232D)
    public static let statusVerifiedRgb = Rgb(0.247, 0.725, 0.314) // #3FB950
    public static let statusPartialRgb = Rgb(0.898, 0.663, 0.231)  // #E5A93B
    public static let statusBlockedRgb = Rgb(0.973, 0.318, 0.286)  // #F85149
    public static let statusInfoRgb = Rgb(0.345, 0.651, 1.000)     // #58A6FF
    public static let stateRunningRgb = statusInfoRgb
    public static let stateApprovalRgb = statusPartialRgb
    public static let stateVerifiedRgb = statusVerifiedRgb
    public static let stateGuardrailRgb = statusBlockedRgb

    @available(iOS 17.0, macOS 14.0, *)
    private struct AdaptiveDynamicColor: ShapeStyle, Hashable {
        let lightR: Float
        let lightG: Float
        let lightB: Float
        let darkR: Float
        let darkG: Float
        let darkB: Float

        func resolve(in environment: EnvironmentValues) -> Color.Resolved {
            if environment.colorScheme == .dark {
                return Color.Resolved(colorSpace: .sRGB, red: darkR, green: darkG, blue: darkB, opacity: 1.0)
            }
            return Color.Resolved(colorSpace: .sRGB, red: lightR, green: lightG, blue: lightB, opacity: 1.0)
        }
    }

    /// Builds a trait-reactive dynamic SwiftUI `Color` across iOS, iPadOS, and macOS.
    ///
    /// Uses native SwiftUI `ShapeStyle` (`Color.Resolved`) on iOS 17+ / macOS 14+ so trait resolution
    /// in `.preferredColorScheme(.dark/.light)` and `Color.resolve(in:)` is immune to iOS 18.0's
    /// `UIColor(SwiftUI.Color)` reverse-bridging regression (observed on physical iPhone 13 & 14 / iOS 18.0).
    public static func adaptive(light: HexColor, dark: HexColor) -> Color {
        if #available(iOS 17.0, macOS 14.0, *) {
            return Color(
                AdaptiveDynamicColor(
                    lightR: Float(light.red),
                    lightG: Float(light.green),
                    lightB: Float(light.blue),
                    darkR: Float(dark.red),
                    darkG: Float(dark.green),
                    darkB: Float(dark.blue)
                )
            )
        }
        #if canImport(UIKit)
        return Color(
            uiColor: UIColor { traits in
                let chosen = traits.userInterfaceStyle == .dark ? dark : light
                return UIColor(red: chosen.red, green: chosen.green, blue: chosen.blue, alpha: 1.0)
            }
        )
        #elseif canImport(AppKit)
        return Color(
            nsColor: NSColor(name: nil) { appearance in
                let match = appearance.bestMatch(from: [.darkAqua, .aqua])
                let chosen = (match == .darkAqua) ? dark : light
                return NSColor(srgbRed: chosen.red, green: chosen.green, blue: chosen.blue, alpha: 1.0)
            }
        )
        #else
        return dark.swiftUIColor
        #endif
    }
}

/// Ergonomic spacing, HIG `44x44 pt` touch-target minimums, and concise `180–240 ms` transition bounds.
public enum SelfwareMetrics {
    /// Apple HIG minimum touch target (`44x44 pt`).
    public static let minTouchTarget: CGFloat = 44
    public static let screenPadding: CGFloat = 16
    public static let cardPadding: CGFloat = 16
    public static let sectionSpacing: CGFloat = 16
    public static let elementSpacing: CGFloat = 10
    public static let cardCornerRadius: CGFloat = 14
    public static let chipCornerRadius: CGFloat = 10

    /// Purposeful motion bounds (`180–240 ms`, within `150–300 ms`).
    public static let fastTransitionSeconds: Double = 0.18
    public static let standardTransitionSeconds: Double = 0.24

    /// Dual-font minimum point floors (`body >= 16pt`, `monospace >= 13pt`).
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

/// Dual-font Dynamic Type hierarchy: SF Pro (`>= 16pt` body) for reasoning/navigation,
/// crisp tabular monospace (`>= 13pt`) for telemetry, SHA-256 digests, and unified diffs.
public enum SelfwareTypography {
    public static let screenTitle: Font = .title2.weight(.bold)
    public static let cardTitle: Font = .headline.weight(.semibold)
    /// Body text defaults to Apple Dynamic Type `.body` (`17pt` base >= `16pt` floor, scales cleanly).
    public static let body: Font = .body
    /// Secondary body text defaults to `.callout` (`16pt` base >= `16pt` floor).
    public static let bodySecondary: Font = .callout
    /// Section label uses `.footnote` (`13pt` base >= `13pt` floor) crisp tabular monospace.
    public static let sectionLabel: Font = .footnote.monospaced().weight(.semibold).monospacedDigit()
    public static let monoCode: Font = .system(.footnote, design: .monospaced).monospacedDigit()
    public static let monoBadge: Font = .system(.footnote, design: .monospaced).weight(.semibold).monospacedDigit()
    public static let monoMetric: Font = .title2.monospaced().weight(.bold).monospacedDigit()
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

    /// Subtle selection tick when switching apps, tabs, or execution modes.
    @MainActor
    public static func selection() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UISelectionFeedbackGenerator()
        generator.selectionChanged()
        #endif
    }

    /// Distinct milestone cue when a run or approval reaches a verified / Bloom / completed state.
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

    /// Distinct milestone cue on guardrail trip, signing block, failure, or unexpected egress.
    @MainActor
    public static func milestoneGuardrail() {
        #if canImport(UIKit) && !os(macOS)
        let generator = UINotificationFeedbackGenerator()
        generator.notificationOccurred(.error)
        #endif
    }
}

/// Deterministic layout geometry descriptor for regular cards vs wide-iPad centered hero cards (`Finding A`).
public struct SelfwareHeroCardLayoutGeometry: Equatable, Sendable {
    public enum CardHorizontalAlignment: String, Equatable, Sendable {
        case leading
        case center
    }

    public let canvasWidth: CGFloat
    public let contentWidth: CGFloat
    public let contentOriginX: CGFloat
    public let contentCenterX: CGFloat
    public let horizontalAlignment: CardHorizontalAlignment

    /// Computes horizontal placement of a banner's inner content (`PhiMascotView` + title + subtitle)
    /// across any canvas width (e.g., `390pt` iPhone vs `992pt` 13" iPad Air/Pro).
    public static func resolve(
        canvasWidth: CGFloat,
        intrinsicContentWidth: CGFloat = 340,
        horizontalPadding: CGFloat = SelfwareMetrics.screenPadding + SelfwareMetrics.cardPadding,
        isHeroCard: Bool
    ) -> SelfwareHeroCardLayoutGeometry {
        let safeCanvas = max(canvasWidth, 1)
        let maxInnerSpan = max(safeCanvas - horizontalPadding * 2, 1)
        let clampedContent = min(max(intrinsicContentWidth, 1), maxInnerSpan)
        if isHeroCard {
            let originX = (safeCanvas - clampedContent) * 0.5
            return SelfwareHeroCardLayoutGeometry(
                canvasWidth: safeCanvas,
                contentWidth: clampedContent,
                contentOriginX: originX,
                contentCenterX: originX + clampedContent * 0.5,
                horizontalAlignment: .center
            )
        } else {
            let originX = min(horizontalPadding, safeCanvas)
            return SelfwareHeroCardLayoutGeometry(
                canvasWidth: safeCanvas,
                contentWidth: clampedContent,
                contentOriginX: originX,
                contentCenterX: originX + clampedContent * 0.5,
                horizontalAlignment: .leading
            )
        }
    }
}

/// Idiom- and size-class-aware modal sheet presentation policy (`Real-iPad Visual Fix Finding B`).
/// On iPad (`.pad` or `.horizontalSizeClass == .regular`), sheets use `.large` detent and `.presentationSizing(.page)`
/// on iOS 18+ so diffs and pairing forms expand to readable page width instead of a cramped 3.5-line form modal,
/// while iPhone keeps thumb-friendly `[.medium, .large]` bottom sheets.
public enum SelfwareSheetPresentationPolicy {
    public enum DetentKind: String, Equatable, Sendable {
        case medium
        case large
    }

    public struct Resolution: Equatable, Sendable {
        public let isTabletPresentation: Bool
        public let detents: [DetentKind]
        public let usesPagePresentationSizing: Bool
    }

    public static var currentDeviceIsPad: Bool {
        #if canImport(UIKit) && !os(macOS)
        return UIDevice.current.userInterfaceIdiom == .pad
        #else
        return false
        #endif
    }

    public static func resolve(
        horizontalSizeClass: UserInterfaceSizeClass?,
        isPadIdiom: Bool = Self.currentDeviceIsPad
    ) -> Resolution {
        let isTablet = isPadIdiom || horizontalSizeClass == .regular
        if isTablet {
            return Resolution(
                isTabletPresentation: true,
                detents: [.large],
                usesPagePresentationSizing: true
            )
        } else {
            return Resolution(
                isTabletPresentation: false,
                detents: [.medium, .large],
                usesPagePresentationSizing: false
            )
        }
    }
}

public extension View {
    /// Guarantees Apple HIG `44x44 pt` minimum hit target without shrinking larger views.
    func higTouchTarget() -> some View {
        frame(minWidth: SelfwareMetrics.minTouchTarget, minHeight: SelfwareMetrics.minTouchTarget)
            .contentShape(Rectangle())
    }

    /// Shared elevated card chrome with crisp hairline border, generous inner padding,
    /// and configurable alignment (default `.leading` for regular cards, `.center` for hero cards).
    func selfwareCard(
        background: Color = SelfwarePalette.panel,
        borderColor: Color = SelfwarePalette.hairline,
        lineWidth: CGFloat = 1,
        padding: CGFloat = SelfwareMetrics.cardPadding,
        alignment: Alignment = .leading
    ) -> some View {
        self.padding(padding)
            .frame(maxWidth: .infinity, alignment: alignment)
            .background(background)
            .overlay(
                RoundedRectangle(cornerRadius: SelfwareMetrics.cardCornerRadius)
                    .strokeBorder(borderColor, lineWidth: lineWidth)
            )
            .clipShape(RoundedRectangle(cornerRadius: SelfwareMetrics.cardCornerRadius))
    }

    /// Real-iPad Visual Fix `Finding A`: Centers hero banners (`PhiMascotView` + `"Speak to become any app."` + subtitle)
    /// cleanly across wide `992pt` 13" iPad Air/Pro canvases instead of sticking to the left third.
    func selfwareHeroCard(
        background: Color = SelfwarePalette.panel,
        borderColor: Color = SelfwarePalette.hairline,
        lineWidth: CGFloat = 1,
        padding: CGFloat = SelfwareMetrics.cardPadding
    ) -> some View {
        self.multilineTextAlignment(.center)
            .selfwareCard(
                background: background,
                borderColor: borderColor,
                lineWidth: lineWidth,
                padding: padding,
                alignment: .center
            )
    }

    /// Purposeful `180–240 ms` transition that respects OS Reduce Motion with a calm crossfade.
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

    /// Real-iPad Visual Fix `Finding B`: Configures modal sheets with `[.large]` + `.presentationSizing(.page)`
    /// on iPad (`.regular` / `.pad`) and thumb-friendly `[.medium, .large]` bottom sheets on iPhone.
    @ViewBuilder
    func selfwareResponsiveSheetPresentation(
        horizontalSizeClass: UserInterfaceSizeClass?,
        isPadIdiom: Bool = SelfwareSheetPresentationPolicy.currentDeviceIsPad
    ) -> some View {
        let policy = SelfwareSheetPresentationPolicy.resolve(
            horizontalSizeClass: horizontalSizeClass,
            isPadIdiom: isPadIdiom
        )
        if policy.isTabletPresentation {
            #if os(iOS) && compiler(>=6.0)
            if #available(iOS 18.0, *) {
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

    /// Adaptive iPad vs iPhone sheet sizing (`.presentationSizing(.page)` + `.large` detent on iPad;
    /// `[.medium, .large]` detents on iPhone).
    @MainActor
    @ViewBuilder
    func selfwareAdaptiveSheetPresentation() -> some View {
        if SelfwareDeviceIdiom.isPad {
            #if os(iOS) && compiler(>=6.0)
            if #available(iOS 18.0, *) {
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

    /// WCAG 2.1 relative luminance (`0.0` = black ... `1.0` = white).
    var relativeLuminance: Double {
        func linearize(_ c: Double) -> Double {
            c <= 0.03928 ? (c / 12.92) : pow((c + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linearize(red) + 0.7152 * linearize(green) + 0.0722 * linearize(blue)
    }

    /// Crisp foreground ink (`#0F172A` on bright fills, `#FFFFFF` on dark/saturated fills).
    var contrastingForegroundHex: HexColor {
        relativeLuminance > 0.34
            ? HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
            : HexColor(red: 1.0, green: 1.0, blue: 1.0, hex: "#FFFFFF")
    }
}

public extension Color {
    /// Safe `#RRGGBB` parser falling back to adaptive Steel-Cobalt chrome accent (`#3B82F6` light / `#60A5FA` dark).
    static func fromHexOrCobalt(_ hex: String?) -> Color {
        let parsed = HexColor.parse(hex, fallback: .steelCobaltFallback)
        if let raw = hex, !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
           HexColor.parse(raw, fallback: HexColor(red: -1, green: -1, blue: -1, hex: "")).hex != ""
        {
            return parsed.swiftUIColor
        }
        return SelfwarePalette.chromeAccent
    }

    /// Safe `#RRGGBB` parser falling back to Selfware Amber (`#E07A24`) on invalid input.
    static func fromHexOrAmber(_ hex: String?) -> Color {
        HexColor.parse(hex).swiftUIColor
    }

    /// Returns a high-contrast foreground color (white or dark slate ink) for an optional micro-app hex accent.
    static func contrastingForeground(forAccentHex hex: String?, colorScheme: ColorScheme) -> Color {
        if let raw = hex, !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let sentinel = HexColor(red: -1, green: -1, blue: -1, hex: "")
            let parsed = HexColor.parse(raw, fallback: sentinel)
            if !parsed.hex.isEmpty {
                return parsed.contrastingForegroundHex.swiftUIColor
            }
        }
        let defaultChrome = (colorScheme == .dark)
            ? SelfwarePalette.darkChromeAccentHex
            : SelfwarePalette.lightChromeAccentHex
        return defaultChrome.contrastingForegroundHex.swiftUIColor
    }

    /// Resolves a high-contrast foreground color for any SwiftUI `Color` background in the current environment.
    static func contrastingForeground(for background: Color, in environment: EnvironmentValues? = nil) -> Color {
        if #available(iOS 17.0, macOS 14.0, *) {
            let env = environment ?? EnvironmentValues()
            let resolved = background.resolve(in: env)
            let lum = 0.2126 * Double(resolved.linearRed)
                + 0.7152 * Double(resolved.linearGreen)
                + 0.0722 * Double(resolved.linearBlue)
            // WCAG 2.1 midpoint: (1.05)/(L+0.05) vs (L+0.05)/(0.05) crosses at L = sqrt(0.0525) - 0.05 ~= 0.1791
            return lum > 0.1791
                ? HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A").swiftUIColor
                : Color.white
        }
        #if canImport(UIKit)
        let uiColor = UIColor(background)
        var r: CGFloat = 0
        var g: CGFloat = 0
        var b: CGFloat = 0
        var a: CGFloat = 0
        if let env = environment {
            let traits = UITraitCollection(userInterfaceStyle: env.colorScheme == .dark ? .dark : .light)
            uiColor.resolvedColor(with: traits).getRed(&r, green: &g, blue: &b, alpha: &a)
        } else {
            uiColor.getRed(&r, green: &g, blue: &b, alpha: &a)
        }
        let hex = HexColor(red: Double(r), green: Double(g), blue: Double(b), hex: "#000000")
        return hex.contrastingForegroundHex.swiftUIColor
        #elseif canImport(AppKit)
        let nsColor = NSColor(background)
        let srgb = nsColor.usingColorSpace(.sRGB) ?? nsColor
        let hex = HexColor(
            red: Double(srgb.redComponent),
            green: Double(srgb.greenComponent),
            blue: Double(srgb.blueComponent),
            hex: "#000000"
        )
        return hex.contrastingForegroundHex.swiftUIColor
        #else
        _ = environment
        return Color.white
        #endif
    }
}

/// Unicode Left-to-Right Isolate (`U+2066` ... `U+2069`) presentation helper for technical LTR
/// tokens so RTL layouts never mirror or reorder cryptographic identifiers, egress counters,
/// latencies, git refs, wire tags, or shell placeholders.
public enum SelfwareBiDi {
    public static let lri = "\u{2066}"
    public static let pdi = "\u{2069}"

    private static let technicalTokenRegex: NSRegularExpression? = {
        let pattern = [
            #"\[\[record:[0-9A-HJKMNP-TV-Za-hjkmnp-tv-z]{26}\]\]"#,
            #"<UNTRUSTED_[A-Z_]+>"#,
            #"did:swpq1:[A-Za-z0-9:.…]+"#,
            #"\$LAST_(?:APP|WS)_ID(?:\s*→\s*[A-Za-z0-9_\-.]+)?"#,
            #"\bHEAD~\d+\b"#,
            #"\b(?:ML-DSA-65|ML-KEM-768|SHA-256|FIPS\s+203/204|AES-256-GCM|ChaCha20-Poly1305)\b"#,
            #"\b(?i:swpqs?1)[A-Za-z0-9]*\b"#,
            #"\bsel=[a-z0-9_]+\b"#,
            #"\b\d+\s*B(?:\s+(?i:CLOUD|EGRESS|ESCROW|net|exported))?\b"#,
            #"(?:<=|>=|<|>)?\d+(?:\.\d+)?\s*ms\b"#,
            #"\bv\d+\s*->\s*v\d+\b"#,
            #"(?:[A-Za-z0-9_\-]+)?\.swzip\b"#,
            #"\brecord:[0-9A-Za-z…]+"#,
        ].joined(separator: "|")
        return try? NSRegularExpression(pattern: pattern, options: [])
    }()

    /// Wraps an entire technical LTR token in Unicode LRI (`\u{2066}`) + PDI (`\u{2069}`).
    /// Idempotent: already-isolated strings are returned unchanged.
    public static func isolateLtr(_ token: String) -> String {
        guard !token.isEmpty else { return token }
        if token.hasPrefix(lri) && token.hasSuffix(pdi) {
            return token
        }
        return "\(lri)\(token)\(pdi)"
    }

    /// Wraps embedded technical LTR tokens (`0 B CLOUD`, `ms`, `$LAST_APP_ID`, `HEAD~1`,
    /// `ML-DSA-65`, `swpq1`, `sel=...`, `[[record:ULID]]`, etc.) in Unicode LRI/PDI isolates
    /// for safe RTL rendering. Strictly idempotent and leaves non-technical prose untouched.
    public static func isolateTechnicalTokens(in text: String) -> String {
        guard !text.isEmpty, let regex = technicalTokenRegex else { return text }
        let nsText = text as NSString
        let fullRange = NSRange(location: 0, length: nsText.length)
        let matches = regex.matches(in: text, options: [], range: fullRange)
        guard !matches.isEmpty else { return text }

        // Compute existing isolate nesting depth per UTF-16 code unit so we never double-wrap.
        var isInsideIsolate = [Bool](repeating: false, count: nsText.length)
        var depth = 0
        for idx in 0..<nsText.length {
            let unit = nsText.character(at: idx)
            if unit == 0x2066 || unit == 0x2067 || unit == 0x2068 {
                depth += 1
                isInsideIsolate[idx] = true
            } else if unit == 0x2069 {
                isInsideIsolate[idx] = true
                depth = max(0, depth - 1)
            } else {
                isInsideIsolate[idx] = depth > 0
            }
        }

        let result = NSMutableString(string: text)
        for match in matches.reversed() {
            let loc = match.range.location
            let len = match.range.length
            guard loc >= 0, len > 0, loc + len <= nsText.length else { continue }
            if isInsideIsolate[loc] {
                continue
            }
            result.insert(pdi, at: loc + len)
            result.insert(lri, at: loc)
        }
        return result as String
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

        var textForeground: Color {
            switch self {
            case .verified: return SelfwarePalette.statusVerifiedInk
            case .partial: return SelfwarePalette.statusPartialInk
            case .blocked: return SelfwarePalette.statusBlockedInk
            case .info: return SelfwarePalette.chromeAccentInk
            }
        }
    }

    public let label: String
    public let level: Level

    public init(_ label: String, level: Level) {
        self.label = label
        self.level = level
    }

    public var body: some View {
        Text(SelfwareBiDi.isolateTechnicalTokens(in: label))
            .font(.caption.monospaced().weight(.semibold))
            .foregroundStyle(level.textForeground)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(level.foreground.opacity(0.14))
            .overlay(
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(level.foreground.opacity(0.45), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 6))
            .accessibilityLabel("Status: \(label)")
    }
}

/// Cross-platform prominent CTA button style that preserves UIKit `.borderedProminent` on iOS/iPadOS
/// while avoiding AppKit `NSButtonCell`'s unfocused/headless neutral-gray bezel fallback on macOS
/// (which drops `.tint(...)` and violates WCAG 2.1 AA contrast when `controlActiveState == .inactive`).
public struct SelfwareProminentButtonStyle: ButtonStyle {
    private let fill: Color
    @Environment(\.isEnabled) private var isEnabled

    public init(fill: Color) {
        self.fill = fill
    }

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(fill.opacity(configuration.isPressed ? 0.84 : 1.0))
            )
            .opacity(isEnabled ? 1.0 : 0.45)
    }
}

extension View {
    @ViewBuilder
    public func selfwareProminentButton(tint: Color) -> some View {
        #if os(macOS)
        self.buttonStyle(SelfwareProminentButtonStyle(fill: tint))
        #else
        self.buttonStyle(.borderedProminent).tint(tint)
        #endif
    }
}

// MARK: - App-Wide Night & Day Appearance Contract (Anti-Glare Night + Crisp Daylight)

/// Canonical 3-state app appearance mode shared 1:1 with Android (`SubstrateAppearanceMode`).
///
/// - `.system`: Follows OS Light/Dark appearance automatically (default).
/// - `.night`: Forces low-glare obsidian/nocturne surfaces (`relativeLuminance <= 0.03`) so users
///   are never blinded in dark rooms even if the OS is in Light mode.
/// - `.day`: Forces crisp architectural daylight surfaces (`>= 4.5:1` WCAG AA) for outdoor sunlight.
public enum SubstrateAppearanceMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case system = "system"
    case night = "night"
    case day = "day"

    public static let userDefaultsKey = "design.selfware.substrate.appearance_mode.v1"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .system: return "Auto (System)"
        case .night: return "Night Mode"
        case .day: return "Day Mode"
        }
    }

    public var shortLabel: String {
        switch self {
        case .system: return "Auto"
        case .night: return "Night"
        case .day: return "Day"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .system: return "circle.lefthalf.filled"
        case .night: return "moon.stars.fill"
        case .day: return "sun.max.fill"
        }
    }

    public var nextMode: SubstrateAppearanceMode {
        switch self {
        case .system: return .night
        case .night: return .day
        case .day: return .system
        }
    }

    /// Immediate 2-state Day ↔ Night toggle for the quick appearance pill so every single tap
    /// delivers an unmistakable polarity flip (never two consecutive identical bright/dark frames).
    /// `"Follow System"` remains available via Settings, context menu, or `nextMode`.
    public func quickToggled(systemColorScheme: ColorScheme) -> SubstrateAppearanceMode {
        effectiveIsDark(systemColorScheme: systemColorScheme) ? .day : .night
    }

    public func effectiveShortLabel(systemColorScheme: ColorScheme) -> String {
        effectiveIsDark(systemColorScheme: systemColorScheme) ? Self.night.shortLabel : Self.day.shortLabel
    }

    public func effectiveDisplayName(systemColorScheme: ColorScheme) -> String {
        effectiveIsDark(systemColorScheme: systemColorScheme) ? Self.night.displayName : Self.day.displayName
    }

    public func effectiveSfSymbol(systemColorScheme: ColorScheme) -> String {
        effectiveIsDark(systemColorScheme: systemColorScheme) ? Self.night.sfSymbol : Self.day.sfSymbol
    }

    /// SwiftUI `.preferredColorScheme(_:)` override (`nil` follows the OS system setting).
    public var preferredColorScheme: ColorScheme? {
        switch self {
        case .system: return nil
        case .night: return .dark
        case .day: return .light
        }
    }

    /// Resolves whether dark/night low-glare surfaces should be active given the current OS scheme.
    public func effectiveIsDark(systemColorScheme: ColorScheme) -> Bool {
        switch self {
        case .system: return systemColorScheme == .dark
        case .night: return true
        case .day: return false
        }
    }

    /// Resolves the non-blinding default Kaleido edition mode so Night mode never flashes bright paper.
    public func defaultKaleidoMode(systemColorScheme: ColorScheme) -> KaleidoEditionMode {
        effectiveIsDark(systemColorScheme: systemColorScheme) ? .nocturneNight : .archivalDay
    }

    /// Resolves the non-blinding default Nano Banana waitscreen scene for the active polarity.
    public func defaultNanoBananaScene(systemColorScheme: ColorScheme) -> NanoBananaWaitScene {
        effectiveIsDark(systemColorScheme: systemColorScheme)
            ? .nocturneAstrolabeFoxNight
            : .kaleidoFoxWaxPressDay
    }

    /// Rust `user_prefs` `theme` value when explicitly overridden (`nil` for `.system`).
    public var rustUserPrefThemeValue: String? {
        switch self {
        case .system: return nil
        case .night: return "dark"
        case .day: return "light"
        }
    }

    public static func parse(_ raw: String?) -> SubstrateAppearanceMode? {
        guard let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !cleaned.isEmpty
        else {
            return nil
        }
        switch cleaned {
        case "system", "auto", "os":
            return .system
        case "night", "dark", "nocturne", "oled":
            return .night
        case "day", "light", "archival":
            return .day
        default:
            return nil
        }
    }

    public static func loadPersisted(defaults: UserDefaults = .standard) -> SubstrateAppearanceMode {
        parse(defaults.string(forKey: userDefaultsKey)) ?? .system
    }

    public func persist(defaults: UserDefaults = .standard) {
        defaults.set(rawValue, forKey: Self.userDefaultsKey)
    }

    /// Resolves optional launch environment (`SELFWARE_APPEARANCE_MODE`) or CLI argument
    /// (`--selfware-appearance=night|day|system`), falling back to persisted `UserDefaults`.
    public static func resolveInitial(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        arguments: [String] = ProcessInfo.processInfo.arguments,
        defaults: UserDefaults = .standard
    ) -> SubstrateAppearanceMode {
        if let envMode = parse(environment["SELFWARE_APPEARANCE_MODE"]) {
            return envMode
        }
        for arg in arguments {
            if arg.hasPrefix("--selfware-appearance=") {
                if let parsed = parse(String(arg.dropFirst("--selfware-appearance=".count))) {
                    return parsed
                }
            }
        }
        return loadPersisted(defaults: defaults)
    }
}

/// Shared hardware-aware motion budget policy matching Android (`MainActivity.shouldEnableLowOverheadMotion`).
/// Auto-enables low-overhead calm motion on system Reduce Motion, Low Power Mode, or `< 4.5 GiB` RAM devices.
public enum SubstrateMotionBudget {
    public static let autoReduceMotionRamCeilingMb: UInt64 = 4_500

    public static func shouldEnableLowOverheadMotion(
        systemReduceMotion: Bool,
        isLowPowerMode: Bool,
        totalRamMb: UInt64?
    ) -> Bool {
        if systemReduceMotion || isLowPowerMode { return true }
        if let ram = totalRamMb, ram > 0, ram < autoReduceMotionRamCeilingMb {
            return true
        }
        return false
    }
}

/// Measured Day & Night anti-glare luminance and WCAG 2.1 AA contrast audit snapshot.
public struct DayNightAntiGlareAudit: Equatable, Sendable {
    public let passed: Bool
    public let maxNightSurfaceLuminance: Double
    public let minDaySurfaceLuminance: Double
    public let minNightTextContrast: Double
    public let minDayTextContrast: Double
    public let nightStudioUsesNocturne: Bool
    public let dayStudioUsesArchivalDay: Bool
    public let failureReasons: [String]
}

public extension SelfwarePalette {
    /// Verifies both Night Mode (strictly low-glare `L <= 0.03`, zero blinding surfaces, WCAG AA text)
    /// and Day Mode (crisp readable daylight `L >= 0.80`, WCAG AA text) plus non-blinding studio defaults.
    static func verifyDayAndNightLegibilityContract() -> DayNightAntiGlareAudit {
        var failures: [String] = []
        let nightSurfaces: [(String, Rgb)] = [
            ("darkCanvas", Rgb(hexColor: darkCanvasHex)),
            ("darkPanel", Rgb(hexColor: darkPanelHex)),
            ("darkPanelAlt", Rgb(hexColor: darkPanelAltHex)),
            ("oledCanvas", Rgb(hexColor: oledCanvasHex)),
            ("oledSurface", Rgb(hexColor: oledSurfaceHex)),
            ("oledElevated", Rgb(hexColor: oledElevatedHex)),
            ("nocturneCanvas", Rgb(0.063, 0.071, 0.063)),
        ]
        let daySurfaces: [(String, Rgb)] = [
            ("lightCanvas", Rgb(hexColor: lightCanvasHex)),
            ("lightPanel", Rgb(hexColor: lightPanelHex)),
            ("lightPanelAlt", Rgb(hexColor: lightPanelAltHex)),
            ("archivalDayCanvas", Rgb(0.957, 0.937, 0.894)),
        ]

        let maxNightLum = nightSurfaces.map(\.1.relativeLuminance).max() ?? 1.0
        let minDayLum = daySurfaces.map(\.1.relativeLuminance).min() ?? 0.0
        if maxNightLum > 0.03 {
            failures.append(String(format: "Night surface luminance %.4f exceeds anti-glare ceiling 0.03", maxNightLum))
        }
        if minDayLum < 0.80 {
            failures.append(String(format: "Day surface luminance %.4f below daylight floor 0.80", minDayLum))
        }

        let nightInks: [(String, Rgb)] = [
            ("darkTextPrimary", Rgb(0.945, 0.961, 0.976)),
            ("darkTextMuted", Rgb(hexColor: darkTextMutedHex)),
            ("oledTextPrimary", textPrimaryRgb),
            ("oledTextMuted", textMutedRgb),
            ("darkChromeAccent", Rgb(hexColor: darkChromeAccentHex)),
            ("darkStatusVerified", Rgb(hexColor: darkStatusVerifiedHex)),
            ("darkStatusPartial", Rgb(hexColor: darkStatusPartialHex)),
            ("darkStatusBlocked", Rgb(hexColor: darkStatusBlockedHex)),
        ]
        let dayInks: [(String, Rgb)] = [
            ("lightTextPrimary", Rgb(0.059, 0.090, 0.165)),
            ("lightTextMuted", Rgb(hexColor: lightTextMutedHex)),
            ("lightChromeAccentInk", Rgb(hexColor: lightChromeAccentInkHex)),
            ("lightStatusVerifiedInk", Rgb(hexColor: lightStatusVerifiedInkHex)),
            ("lightStatusPartialInk", Rgb(hexColor: lightStatusPartialInkHex)),
            ("lightStatusBlockedInk", Rgb(hexColor: lightStatusBlockedInkHex)),
        ]

        var minNightContrast = Double.greatestFiniteMagnitude
        for (sName, sRgb) in [nightSurfaces[0], nightSurfaces[1], nightSurfaces[2], nightSurfaces[3], nightSurfaces[4], nightSurfaces[5]] {
            for (iName, iRgb) in nightInks {
                let cr = iRgb.contrastRatio(against: sRgb)
                minNightContrast = min(minNightContrast, cr)
                if cr < 4.5 {
                    failures.append(String(format: "Night WCAG AA fail: %@ on %@ = %.2f", iName, sName, cr))
                }
            }
        }

        var minDayContrast = Double.greatestFiniteMagnitude
        for (sName, sRgb) in [daySurfaces[0], daySurfaces[1], daySurfaces[2]] {
            for (iName, iRgb) in dayInks {
                let cr = iRgb.contrastRatio(against: sRgb)
                minDayContrast = min(minDayContrast, cr)
                if cr < 4.5 {
                    failures.append(String(format: "Day WCAG AA fail: %@ on %@ = %.2f", iName, sName, cr))
                }
            }
        }

        let nightUsesNocturne = SubstrateAppearanceMode.night.defaultKaleidoMode(systemColorScheme: .light) == .nocturneNight
            && SubstrateAppearanceMode.system.defaultKaleidoMode(systemColorScheme: .dark) == .nocturneNight
            && SubstrateAppearanceMode.night.defaultNanoBananaScene(systemColorScheme: .light) == .nocturneAstrolabeFoxNight
            && SubstrateAppearanceMode.system.defaultNanoBananaScene(systemColorScheme: .dark) == .nocturneAstrolabeFoxNight
        let dayUsesArchival = SubstrateAppearanceMode.day.defaultKaleidoMode(systemColorScheme: .dark) == .archivalDay
            && SubstrateAppearanceMode.system.defaultKaleidoMode(systemColorScheme: .light) == .archivalDay
            && SubstrateAppearanceMode.day.defaultNanoBananaScene(systemColorScheme: .dark) == .kaleidoFoxWaxPressDay
            && SubstrateAppearanceMode.system.defaultNanoBananaScene(systemColorScheme: .light) == .kaleidoFoxWaxPressDay
        if !nightUsesNocturne {
            failures.append("Night mode studio default failed to resolve Nocturne Night")
        }
        if !dayUsesArchival {
            failures.append("Day mode studio default failed to resolve Archival Day")
        }

        return DayNightAntiGlareAudit(
            passed: failures.isEmpty,
            maxNightSurfaceLuminance: maxNightLum,
            minDaySurfaceLuminance: minDayLum,
            minNightTextContrast: minNightContrast,
            minDayTextContrast: minDayContrast,
            nightStudioUsesNocturne: nightUsesNocturne,
            dayStudioUsesArchivalDay: dayUsesArchival,
            failureReasons: failures
        )
    }
}

// MARK: - Actionable Recovery UX & Two-Step Destructive Confirmation (`P1-5`)

/// Explicit user-driven recovery actions surfaced in recovery banners and sheets (`P1-5`).
public enum RecoveryNextAction: String, Codable, CaseIterable, Identifiable, Hashable, Sendable {
    case retry = "retry"
    case resume = "resume"
    case restorePrevious = "restore_previous"
    case inspectDiagnostics = "inspect_diagnostics"
    case resetAfterConfirmation = "reset_after_confirmation"

    public var id: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .retry:
            return "Retry"
        case .resume:
            return "Resume"
        case .restorePrevious:
            return "Restore Previous"
        case .inspectDiagnostics:
            return "Inspect Diagnostics"
        case .resetAfterConfirmation:
            return "Reset Credentials"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .retry:
            return "arrow.clockwise.circle.fill"
        case .resume:
            return "play.circle.fill"
        case .restorePrevious:
            return "arrow.uturn.backward.circle.fill"
        case .inspectDiagnostics:
            return "doc.text.magnifyingglass"
        case .resetAfterConfirmation:
            return "exclamationmark.triangle.fill"
        }
    }

    public var accessibilityHint: String {
        switch self {
        case .retry:
            return "Retries the blocked operation safely without duplicating side effects."
        case .resume:
            return "Resumes the interrupted workflow using verified state."
        case .restorePrevious:
            return "Reconciles and restores the last verified checkpoint without deleting drafts."
        case .inspectDiagnostics:
            return "Toggles structured technical diagnostics for this recovery event."
        case .resetAfterConfirmation:
            return "Opens a second confirmation step before resetting locked hardware credentials."
        }
    }

    public var isDestructive: Bool {
        self == .resetAfterConfirmation
    }
}

/// Deterministic two-step confirmation state machine preventing single-tap destructive resets (`P1-5`).
public struct TwoStepDestructiveConfirmationGate: Equatable, Sendable {
    public private(set) var isAwaitingFinalConfirmation: Bool = false
    public private(set) var pendingActionLabel: String? = nil
    public private(set) var confirmedExecutionCount: Int = 0

    public init() {}

    /// Step 1: arms confirmation without executing any destructive side effect (always returns `false`).
    @discardableResult
    public mutating func requestStepOne(label: String = "Reset locked hardware credentials") -> Bool {
        isAwaitingFinalConfirmation = true
        pendingActionLabel = label
        return false
    }

    /// Step 2: executes ONLY when Step 1 is currently armed; disarms immediately after returning `true`.
    @discardableResult
    public mutating func confirmStepTwo() -> Bool {
        guard isAwaitingFinalConfirmation else { return false }
        isAwaitingFinalConfirmation = false
        pendingActionLabel = nil
        confirmedExecutionCount += 1
        return true
    }

    /// Cancels Step 1 safely with zero destructive effects.
    public mutating func cancel() {
        isAwaitingFinalConfirmation = false
        pendingActionLabel = nil
    }
}

/// Actionable, honest recovery guidance rendered across Control Plane and Workspace SCM (`P1-5`).
public struct SubstrateRecoveryGuidance: Equatable, Sendable {
    public let whatHappened: String
    public let protectedStateChanged: Bool
    public let availableActions: [RecoveryNextAction]
    public let draftsPreserved: Bool
    public let diagnosticsSummary: String
    public let opGeneration: UInt64
    public let severityBadgeLabel: String
    public let severityIconName: String

    public init(
        whatHappened: String,
        protectedStateChanged: Bool,
        availableActions: [RecoveryNextAction],
        draftsPreserved: Bool,
        diagnosticsSummary: String,
        opGeneration: UInt64,
        severityBadgeLabel: String = "RECOVERY REQUIRED",
        severityIconName: String = "exclamationmark.shield.fill"
    ) {
        self.whatHappened = whatHappened
        self.protectedStateChanged = protectedStateChanged
        self.availableActions = availableActions
        self.draftsPreserved = draftsPreserved
        self.diagnosticsSummary = diagnosticsSummary
        self.opGeneration = opGeneration
        self.severityBadgeLabel = severityBadgeLabel
        self.severityIconName = severityIconName
    }

    /// Builds honest, actionable recovery guidance directly from a typed `SelfwareCoreError` or runtime error.
    public static func fromError(
        _ error: Error,
        protectedStateChanged: Bool = false,
        draftsPreserved: Bool = false,
        opGeneration: UInt64 = 0,
        diagnosticsSummary: String? = nil
    ) -> SubstrateRecoveryGuidance {
        let diag = diagnosticsSummary ?? "\(String(describing: type(of: error))): \(error.localizedDescription)"
        if let coreErr = error as? SelfwareCoreError {
            switch coreErr {
            case .credentialRevokedOrLocked(let detail):
                return SubstrateRecoveryGuidance(
                    whatHappened: "Hardware biometric or App Attest credentials were revoked or locked. Protected approvals and vault operations are paused with zero side effects.",
                    protectedStateChanged: false,
                    availableActions: [.inspectDiagnostics, .resetAfterConfirmation],
                    draftsPreserved: draftsPreserved,
                    diagnosticsSummary: "\(diag) | detail=\(detail)",
                    opGeneration: opGeneration,
                    severityBadgeLabel: "CREDENTIAL LOCKED",
                    severityIconName: "lock.trianglebadge.exclamationmark.fill"
                )
            case .enrollmentRepairRequired(let detail):
                return SubstrateRecoveryGuidance(
                    whatHappened: "Hardware key enrollment or reconciliation did not finish cleanly. Signing and new key minting remain blocked until verified state is restored.",
                    protectedStateChanged: protectedStateChanged,
                    availableActions: [.restorePrevious, .resume, .retry, .inspectDiagnostics, .resetAfterConfirmation],
                    draftsPreserved: draftsPreserved,
                    diagnosticsSummary: "\(diag) | detail=\(detail)",
                    opGeneration: opGeneration,
                    severityBadgeLabel: "ENROLLMENT REPAIR REQUIRED",
                    severityIconName: "wrench.and.screwdriver.fill"
                )
            case .legacyIdentityMigrationConsentRequired(let report):
                return SubstrateRecoveryGuidance(
                    whatHappened: report.plainLanguageStatus,
                    protectedStateChanged: false,
                    availableActions: [.resume, .inspectDiagnostics],
                    draftsPreserved: draftsPreserved,
                    diagnosticsSummary: "legacy=\(report.detectedLegacyDeviceId) target=\(report.targetDeviceId) fp=\(report.existingKeyFingerprint.prefix(16)) slot=\(report.legacyKeychainSlotOrigin?.rawValue ?? "canonical") provenance=\(report.attestationProvenance)",
                    opGeneration: opGeneration,
                    severityBadgeLabel: "MIGRATION CONSENT REQUIRED",
                    severityIconName: "arrow.triangle.2.circlepath.circle.fill"
                )
            case .staleOperationGeneration(let expected, let actual):
                return SubstrateRecoveryGuidance(
                    whatHappened: "A superseded operation (generation #\(actual)) was safely rejected because a newer operation (generation #\(expected)) already took ownership.",
                    protectedStateChanged: false,
                    availableActions: [.retry, .inspectDiagnostics],
                    draftsPreserved: draftsPreserved,
                    diagnosticsSummary: diag,
                    opGeneration: max(opGeneration, expected),
                    severityBadgeLabel: "STALE OPERATION FENCED",
                    severityIconName: "hand.raised.fill"
                )
            default:
                break
            }
        }
        return SubstrateRecoveryGuidance(
            whatHappened: error.localizedDescription,
            protectedStateChanged: protectedStateChanged,
            availableActions: [.restorePrevious, .retry, .inspectDiagnostics],
            draftsPreserved: draftsPreserved,
            diagnosticsSummary: diag,
            opGeneration: opGeneration,
            severityBadgeLabel: "RECOVERY REQUIRED",
            severityIconName: "exclamationmark.shield.fill"
        )
    }
}

/// Accessible, Dynamic-Type-safe recovery guidance card with non-color-only icon+text badges
/// and mandatory 2-step confirmation before destructive credential resets (`P1-5`).
public struct SubstrateRecoveryGuidanceCard: View {
    public let guidance: SubstrateRecoveryGuidance
    public let isBusy: Bool
    public let onAction: (RecoveryNextAction) -> Void
    public let onConfirmedReset: (() -> Void)?

    @State private var showDiagnostics: Bool = false
    @State private var resetGate = TwoStepDestructiveConfirmationGate()

    public init(
        guidance: SubstrateRecoveryGuidance,
        isBusy: Bool = false,
        onAction: @escaping (RecoveryNextAction) -> Void,
        onConfirmedReset: (() -> Void)? = nil
    ) {
        self.guidance = guidance
        self.isBusy = isBusy
        self.onAction = onAction
        self.onConfirmedReset = onConfirmedReset
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            // Non-color-only header badge (SF Symbol icon + uppercase label + op generation)
            HStack(alignment: .center, spacing: 8) {
                Label(guidance.severityBadgeLabel, systemImage: guidance.severityIconName)
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(SelfwarePalette.statusBlocked.opacity(0.14))
                    .overlay(
                        Capsule()
                            .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.65), lineWidth: 1)
                    )
                    .clipShape(Capsule())
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("sw.recovery.severityBadge")

                Spacer(minLength: 4)

                Text("GEN #\(guidance.opGeneration)")
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityLabel("Operation generation \(guidance.opGeneration)")
            }

            Text(guidance.whatHappened)
                .font(.callout)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("sw.recovery.whatHappened")

            // Non-color-only safety & draft preservation posture pills
            HStack(spacing: 8) {
                Label(
                    guidance.protectedStateChanged ? "STATE: RECOVERY PENDING" : "PROTECTED STATE: UNCHANGED",
                    systemImage: guidance.protectedStateChanged ? "exclamationmark.circle.fill" : "checkmark.shield.fill"
                )
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(
                    guidance.protectedStateChanged
                        ? SelfwarePalette.statusPartialInk
                        : SelfwarePalette.statusVerifiedInk
                )
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(
                    (guidance.protectedStateChanged
                        ? SelfwarePalette.statusPartial
                        : SelfwarePalette.statusVerified).opacity(0.12)
                )
                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                .accessibilityIdentifier("sw.recovery.protectedStateBadge")

                if guidance.draftsPreserved {
                    Label("DRAFTS PRESERVED", systemImage: "doc.text.fill")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(SelfwarePalette.chromeAccent.opacity(0.12))
                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .accessibilityIdentifier("sw.recovery.draftsPreservedBadge")
                }
            }

            // Actionable buttons (Dynamic Type + VoiceOver labels/hints + 44pt+ touch target)
            VStack(alignment: .leading, spacing: 8) {
                ForEach(guidance.availableActions) { action in
                    Button {
                        if action == .inspectDiagnostics {
                            showDiagnostics.toggle()
                            onAction(action)
                        } else if action == .resetAfterConfirmation {
                            resetGate.requestStepOne()
                        } else {
                            onAction(action)
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: action.sfSymbol)
                                .font(.callout.weight(.semibold))
                            Text(action == .inspectDiagnostics && showDiagnostics ? "Hide Diagnostics" : action.displayTitle)
                                .font(.callout.weight(.semibold))
                            Spacer()
                        }
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget, alignment: .leading)
                        .padding(.horizontal, 12)
                    }
                    .buttonStyle(.bordered)
                    .tint(
                        action.isDestructive
                            ? SelfwarePalette.statusBlockedInk
                            : SelfwarePalette.chromeAccentInk
                    )
                    .disabled(isBusy)
                    .accessibilityLabel(action.displayTitle)
                    .accessibilityHint(action.accessibilityHint)
                    .accessibilityIdentifier("sw.recovery.action.\(action.rawValue)")
                }
            }

            if resetGate.isAwaitingFinalConfirmation {
                VStack(alignment: .leading, spacing: 8) {
                    Label(
                        "Step 2 of 2: Confirm Destructive Credential Reset",
                        systemImage: "exclamationmark.octagon.fill"
                    )
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    Text("This clears the locked credential latch so you can re-enroll hardware attestation. Existing encrypted workspace drafts remain untouched.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        Button("Cancel") {
                            resetGate.cancel()
                        }
                        .font(.callout.weight(.semibold))
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
                        .buttonStyle(.bordered)
                        .tint(SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.recovery.cancelResetButton")

                        Button("Confirm Reset") {
                            if resetGate.confirmStepTwo() {
                                if let onConfirmedReset {
                                    onConfirmedReset()
                                } else {
                                    onAction(.resetAfterConfirmation)
                                }
                            }
                        }
                        .font(.callout.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                        .buttonStyle(.borderedProminent)
                        .tint(SelfwarePalette.statusBlockedInk)
                        .disabled(isBusy)
                        .accessibilityLabel("Confirm credential reset")
                        .accessibilityHint("Completes step 2 of 2 to clear the locked credential state.")
                        .accessibilityIdentifier("sw.recovery.confirmResetButton")
                    }
                }
                .padding(12)
                .background(SelfwarePalette.statusBlocked.opacity(0.10))
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.65), lineWidth: 1.2)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("sw.recovery.twoStepConfirmationPanel")
            }

            if showDiagnostics {
                VStack(alignment: .leading, spacing: 4) {
                    Text("DIAGNOSTICS SUMMARY")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text(guidance.diagnosticsSummary)
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .accessibilityIdentifier("sw.recovery.diagnosticsSummary")
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.65), lineWidth: 1.25)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.recovery.guidanceCard")
    }
}
