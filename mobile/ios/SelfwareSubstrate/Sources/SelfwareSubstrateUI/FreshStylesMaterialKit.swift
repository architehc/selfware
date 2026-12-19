import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - 1. Canonical Theme Mode (`dark`, `light`, `night_recovery`, `hc_a11y`)

/// Canonical 4-theme surface polarity contract shared bit-for-bit across iOS, Android, and Rust.
public enum FreshThemeMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case dark = "dark"
    case light = "light"
    case nightRecovery = "night_recovery"
    case hcA11y = "hc_a11y"

    public var id: String { rawValue }

    /// Exact `snake_case` wire identifier.
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .dark: return "Dark"
        case .light: return "Light"
        case .nightRecovery: return "Night Recovery"
        case .hcA11y: return "HC AAA"
        }
    }

    public var shortLabel: String {
        switch self {
        case .dark: return "Dark"
        case .light: return "Light"
        case .nightRecovery: return "Night"
        case .hcA11y: return "HC AAA"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .dark: return "moon.fill"
        case .light: return "sun.max.fill"
        case .nightRecovery: return "moon.stars.fill"
        case .hcA11y: return "circle.lefthalf.filled"
        }
    }

    /// Whether this theme renders a dark canvas surface.
    public var isDarkSurface: Bool {
        self != .light
    }

    /// Recommended OS status-bar icon polarity (`true` = dark icons on light surface; `false` = light icons on dark surface).
    public var prefersDarkStatusBarIcons: Bool {
        !isDarkSurface
    }

    /// Whether this theme enforces strict WCAG 2.1 AAA (`>= 7.0:1`) contrast across all text & chrome.
    public var requiresAaa: Bool {
        self == .hcA11y
    }

    /// Case-insensitive parser accepting `snake_case`, `kebab-case`, and canonical aliases.
    public static func parse(_ raw: String) -> FreshThemeMode? {
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
        switch normalized {
        case "dark", "studio_carbon":
            return .dark
        case "light", "crisp_paper":
            return .light
        case "night_recovery", "night", "sleep":
            return .nightRecovery
        case "hc_a11y", "hc", "high_contrast", "aaa":
            return .hcA11y
        default:
            return nil
        }
    }
}

// MARK: - 2. Canonical 6 SurfaceMaterial Tokens

/// Canonical 6 tactile surface material treatments paired with all 16 `PalettePreset` tokens.
public enum SurfaceMaterial: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case matteFlat = "matte_flat"
    case frostedGlass = "frosted_glass"
    case hairlineGrid = "hairline_grid"
    case tactileHardware = "tactile_hardware"
    case paperGrain = "paper_grain"
    case einkFlat = "eink_flat"

    public var id: String { rawValue }

    /// Exact `snake_case` wire identifier.
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .matteFlat: return "Matte Flat"
        case .frostedGlass: return "Frosted Glass"
        case .hairlineGrid: return "Hairline Grid"
        case .tactileHardware: return "Tactile Hardware"
        case .paperGrain: return "Paper Grain"
        case .einkFlat: return "E-Ink Flat"
        }
    }

    public var subtitle: String {
        switch self {
        case .matteFlat: return "Crisp architectural matte plane"
        case .frostedGlass: return "Translucent .ultraThinMaterial frost"
        case .hairlineGrid: return "Precision 1pt drafting grid lines"
        case .tactileHardware: return "Machined chassis bevel & shadow"
        case .paperGrain: return "Warm archival cotton paper grain"
        case .einkFlat: return "Zero-blur high-contrast flat e-paper"
        }
    }

    public var backdropTreatmentSummary: String {
        switch self {
        case .matteFlat: return "Solid matte fill"
        case .frostedGlass: return ".ultraThinMaterial frost"
        case .hairlineGrid: return "1pt hairline drafting grid"
        case .tactileHardware: return "Tactile machined bevel"
        case .paperGrain: return "Warm paper tint & stipple"
        case .einkFlat: return "Flat e-ink zero shadow"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .matteFlat: return "rectangle.fill"
        case .frostedGlass: return "square.stack.3d.up.fill"
        case .hairlineGrid: return "grid"
        case .tactileHardware: return "slider.horizontal.3"
        case .paperGrain: return "doc.plaintext.fill"
        case .einkFlat: return "book.closed.fill"
        }
    }

    /// Stroke width encoded in integer tenths of a point (`10` = `1.0pt`, `15` = `1.5pt`) for exact cross-platform hashing.
    public var borderWidthTenths: Int {
        switch self {
        case .matteFlat, .frostedGlass, .hairlineGrid, .paperGrain:
            return 10
        case .tactileHardware, .einkFlat:
            return 15
        }
    }

    /// Elevation/shadow radius encoded in integer tenths of a point (`0` = flat, `60` = `6.0pt`).
    public var elevationTenths: Int {
        switch self {
        case .matteFlat, .hairlineGrid, .einkFlat:
            return 0
        case .paperGrain:
            return 20
        case .tactileHardware:
            return 40
        case .frostedGlass:
            return 60
        }
    }

    /// Corner radius encoded in integer tenths of a point (`40` = `4.0pt` ... `180` = `18.0pt`).
    public var cornerRadiusTenths: Int {
        switch self {
        case .matteFlat: return 140
        case .frostedGlass: return 180
        case .hairlineGrid: return 60
        case .tactileHardware: return 120
        case .paperGrain: return 100
        case .einkFlat: return 40
        }
    }

    /// Panel fill opacity percentage (`100` = opaque, `78` = translucent frosted glass overlay).
    public var backdropOpacityPct: Int {
        switch self {
        case .frostedGlass: return 78
        case .matteFlat, .hairlineGrid, .tactileHardware, .paperGrain, .einkFlat: return 100
        }
    }

    /// Drop shadow opacity percentage (`0`..`100`).
    public var shadowOpacityPct: Int {
        switch self {
        case .matteFlat, .hairlineGrid, .einkFlat: return 0
        case .paperGrain: return 8
        case .frostedGlass: return 14
        case .tactileHardware: return 22
        }
    }

    /// Top specular/machined bevel highlight opacity percentage (`0`..`100`).
    public var bevelOpacityPct: Int {
        switch self {
        case .frostedGlass: return 24
        case .tactileHardware: return 35
        case .matteFlat, .hairlineGrid, .paperGrain, .einkFlat: return 0
        }
    }

    /// Paper stipple grain overlay opacity percentage (`0`..`100`).
    public var grainOpacityPct: Int {
        self == .paperGrain ? 6 : 0
    }

    /// Whether the renderer layers native `.ultraThinMaterial` blur beneath the tinted panel.
    public var usesPlatformBlur: Bool {
        self == .frostedGlass
    }

    /// Whether the renderer draws subtle 1pt drafting grid rules across the surface backdrop.
    public var usesTechnicalGrid: Bool {
        self == .hairlineGrid
    }

    /// Whether the renderer applies a warm archival paper tint and fiber grain overlay.
    public var usesPaperTint: Bool {
        self == .paperGrain
    }

    /// Whether animations/shadows should stay disabled for crisp zero-ghosting e-paper redraws.
    public var prefersReducedMotion: Bool {
        self == .einkFlat
    }

    /// Canonical standalone status-bar icon polarity recommendation for this material (`true` = dark icons on light chrome).
    public var defaultPrefersDarkStatusBarIcons: Bool {
        switch self {
        case .frostedGlass, .tactileHardware, .paperGrain, .einkFlat:
            return true
        case .matteFlat, .hairlineGrid:
            return false
        }
    }

    public var borderWidthPt: CGFloat { CGFloat(borderWidthTenths) / 10.0 }
    public var elevationPt: CGFloat { CGFloat(elevationTenths) / 10.0 }
    public var cornerRadiusPt: CGFloat { CGFloat(cornerRadiusTenths) / 10.0 }
    public var backdropOpacity: Double { Double(backdropOpacityPct) / 100.0 }
    public var shadowOpacity: Double { Double(shadowOpacityPct) / 100.0 }
    public var bevelOpacity: Double { Double(bevelOpacityPct) / 100.0 }
    public var grainOpacity: Double { Double(grainOpacityPct) / 100.0 }

    /// Computes exact WCAG 2.1 luminance-verified status-bar icon polarity when rendered with `tokens`.
    /// Returns `true` when the composited top surface has relative luminance `> 0.179` (requiring dark icons on light chrome).
    public func prefersDarkStatusBarIcons(for tokens: FreshPaletteTokenSet) -> Bool {
        let effectiveLuminance = FreshStylesMaterialKit.compositedSurfaceLuminance(
            panelHex: tokens.panelHex,
            canvasHex: tokens.canvasHex,
            panelAlpha: backdropOpacity
        )
        return effectiveLuminance > 0.179
    }

    /// Measures worst-case text contrast (`textPrimary`, `textSecondary`, `accentInk`) over this material's composited backdrop.
    public func effectiveSurfaceContrastRatio(for tokens: FreshPaletteTokenSet) -> Double {
        let checks = [
            FreshStylesMaterialKit.wcagContrastRatioOverCompositedSurface(
                foregroundHex: tokens.textPrimaryHex,
                panelHex: tokens.panelHex,
                canvasHex: tokens.canvasHex,
                panelAlpha: backdropOpacity
            ),
            FreshStylesMaterialKit.wcagContrastRatioOverCompositedSurface(
                foregroundHex: tokens.textSecondaryHex,
                panelHex: tokens.panelHex,
                canvasHex: tokens.canvasHex,
                panelAlpha: backdropOpacity
            ),
            FreshStylesMaterialKit.wcagContrastRatioOverCompositedSurface(
                foregroundHex: tokens.accentInkHex,
                panelHex: tokens.panelHex,
                canvasHex: tokens.canvasHex,
                panelAlpha: backdropOpacity
            ),
        ]
        return checks.min() ?? 1.0
    }

    /// Case-insensitive parser accepting `snake_case`, `kebab-case`, and common aliases.
    public static func parse(_ raw: String) -> SurfaceMaterial? {
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
        switch normalized {
        case "matte_flat", "matte", "flat":
            return .matteFlat
        case "frosted_glass", "frosted", "glass", "ultra_thin_material":
            return .frostedGlass
        case "hairline_grid", "hairline", "grid":
            return .hairlineGrid
        case "tactile_hardware", "tactile", "hardware", "bevel":
            return .tactileHardware
        case "paper_grain", "paper", "grain":
            return .paperGrain
        case "eink_flat", "eink", "e_ink", "epaper":
            return .einkFlat
        default:
            return nil
        }
    }
}

// MARK: - 3. WCAG 2.1 AA/AAA Verified Token Set (`FreshPaletteTokenSet`)

/// Complete WCAG 2.1 AA/AAA verified hex color token set for one `(PalettePreset, FreshThemeMode)` pair.
public struct FreshPaletteTokenSet: Equatable, Hashable, Sendable {
    public let preset: PalettePreset
    public let themeMode: FreshThemeMode
    public let isDarkSurface: Bool
    public let canvasHex: String
    public let panelHex: String
    public let panelAltHex: String
    public let hairlineHex: String
    public let textPrimaryHex: String
    public let textSecondaryHex: String
    public let accentHex: String
    public let accentInkHex: String
    public let onAccentHex: String
    public let focusRingHex: String

    public init(
        preset: PalettePreset,
        themeMode: FreshThemeMode,
        isDarkSurface: Bool,
        canvasHex: String,
        panelHex: String,
        panelAltHex: String,
        hairlineHex: String,
        textPrimaryHex: String,
        textSecondaryHex: String,
        accentHex: String,
        accentInkHex: String,
        onAccentHex: String,
        focusRingHex: String
    ) {
        self.preset = preset
        self.themeMode = themeMode
        self.isDarkSurface = isDarkSurface
        self.canvasHex = canvasHex
        self.panelHex = panelHex
        self.panelAltHex = panelAltHex
        self.hairlineHex = hairlineHex
        self.textPrimaryHex = textPrimaryHex
        self.textSecondaryHex = textSecondaryHex
        self.accentHex = accentHex
        self.accentInkHex = accentInkHex
        self.onAccentHex = onAccentHex
        self.focusRingHex = focusRingHex
    }

    public var allHexTokens: [String] {
        [
            canvasHex,
            panelHex,
            panelAltHex,
            hairlineHex,
            textPrimaryHex,
            textSecondaryHex,
            accentHex,
            accentInkHex,
            onAccentHex,
            focusRingHex,
        ]
    }

    public var canvasRelativeLuminance: Double {
        FreshStylesMaterialKit.wcagRelativeLuminance(hex: canvasHex)
    }

    public var panelRelativeLuminance: Double {
        FreshStylesMaterialKit.wcagRelativeLuminance(hex: panelHex)
    }

    /// Status-bar icon polarity recommendation derived strictly from WCAG relative luminance (`L > 0.179`).
    public var prefersDarkStatusBarIcons: Bool {
        canvasRelativeLuminance > 0.179
    }

    /// Minimum WCAG 2.1 contrast ratio across primary text, secondary text, accent ink, and accent button foregrounds.
    public var minimumTextContrastRatio: Double {
        let checks = [
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: textPrimaryHex, backgroundHex: canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: textPrimaryHex, backgroundHex: panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: textPrimaryHex, backgroundHex: panelAltHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: textSecondaryHex, backgroundHex: canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: textSecondaryHex, backgroundHex: panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: textSecondaryHex, backgroundHex: panelAltHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: accentInkHex, backgroundHex: canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: accentInkHex, backgroundHex: panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: accentInkHex, backgroundHex: panelAltHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: onAccentHex, backgroundHex: accentHex),
        ]
        return checks.min() ?? 1.0
    }

    /// Minimum WCAG 1.4.11 UI component / focus-ring contrast ratio over canvas and panel surfaces.
    public var minimumFocusContrastRatio: Double {
        let checks = [
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: focusRingHex, backgroundHex: canvasHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: focusRingHex, backgroundHex: panelHex),
            FreshStylesMaterialKit.wcagContrastRatio(foregroundHex: accentHex, backgroundHex: panelHex),
        ]
        return checks.min() ?? 1.0
    }

    public var isAaCompliant: Bool {
        minimumTextContrastRatio >= 4.5 && minimumFocusContrastRatio >= 3.0
    }

    public var isAaaCompliant: Bool {
        minimumTextContrastRatio >= 7.0 && minimumFocusContrastRatio >= 7.0
    }

    public var wcagComplianceBadge: String {
        if isAaaCompliant { return "AAA" }
        if isAaCompliant { return "AA" }
        return "FAIL"
    }

    // MARK: - SwiftUI Colors

    public var canvasColor: Color { HexColor.parse(canvasHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var panelColor: Color { HexColor.parse(panelHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var panelAltColor: Color { HexColor.parse(panelAltHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var hairlineColor: Color { HexColor.parse(hairlineHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var textPrimaryColor: Color { HexColor.parse(textPrimaryHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var textSecondaryColor: Color { HexColor.parse(textSecondaryHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var accentColor: Color { HexColor.parse(accentHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var accentInkColor: Color { HexColor.parse(accentInkHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var onAccentColor: Color { HexColor.parse(onAccentHex, fallback: .steelCobaltFallback).swiftUIColor }
    public var focusRingColor: Color { HexColor.parse(focusRingHex, fallback: .steelCobaltFallback).swiftUIColor }
}

// MARK: - 4. Canonical 16 PalettePreset Tokens (10 Core + 6 Fresh v0.9.17)

/// Canonical 16 WCAG-verified color-harmony presets (10 core studio palettes + 6 fresh v0.9.17 styles).
public enum PalettePreset: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    // Existing 10 canonical studio palettes
    case midnightEmerald = "midnight_emerald"
    case warmPaper = "warm_paper"
    case tactilePlay = "tactile_play"
    case swissFinance = "swiss_finance"
    case calmTimeline = "calm_timeline"
    case brutalistInk = "brutalist_ink"
    case oledFocus = "oled_focus"
    case solarAmber = "solar_amber"
    case highLegibility = "high_legibility"
    case materialYouSeed = "material_you_seed"

    // 6 fresh v0.9.17 palettes
    case nordicFrost = "nordic_frost"
    case matchaStudio = "matcha_studio"
    case terracottaClay = "terracotta_clay"
    case dieterIndustrial = "dieter_industrial"
    case cyberAcid = "cyber_acid"
    case einkMonochrome = "eink_monochrome"

    public var id: String { rawValue }

    /// Exact `snake_case` wire identifier.
    public var wireId: String { rawValue }

    /// Plain-language human display name (zero `snake_case`).
    public var displayName: String {
        switch self {
        case .midnightEmerald: return "Midnight Emerald"
        case .warmPaper: return "Warm Paper"
        case .tactilePlay: return "Tactile Play"
        case .swissFinance: return "Swiss Finance"
        case .calmTimeline: return "Calm Timeline"
        case .brutalistInk: return "Brutalist Ink"
        case .oledFocus: return "OLED Focus"
        case .solarAmber: return "Solar Amber"
        case .highLegibility: return "High Legibility"
        case .materialYouSeed: return "Material You Seed"
        case .nordicFrost: return "Nordic Frost"
        case .matchaStudio: return "Matcha Studio"
        case .terracottaClay: return "Terracotta Clay"
        case .dieterIndustrial: return "Dieter Industrial"
        case .cyberAcid: return "Cyber Acid"
        case .einkMonochrome: return "E-Ink Monochrome"
        }
    }

    public var tagline: String {
        switch self {
        case .midnightEmerald: return "Obsidian slate & mineral emerald"
        case .warmPaper: return "Archival ivory & espresso ink"
        case .tactilePlay: return "Studio cobalt & soft indigo"
        case .swissFinance: return "Ledger slate & precision teal"
        case .calmTimeline: return "Low-glare lavender focus"
        case .brutalistInk: return "Concrete ink & signal vermilion"
        case .oledFocus: return "True black OLED & glacier cyan"
        case .solarAmber: return "Warm umber & solar ochre"
        case .highLegibility: return "WCAG AAA >= 7:1 maximum clarity"
        case .materialYouSeed: return "Adaptive coastal tonal seed"
        case .nordicFrost: return "Scandinavian ice & fjord blue"
        case .matchaStudio: return "Ceremonial matcha & rice paper"
        case .terracottaClay: return "Sun-baked clay & burnt sienna"
        case .dieterIndustrial: return "Anodized aluminum & signal orange"
        case .cyberAcid: return "Carbon midnight & electric lime"
        case .einkMonochrome: return "Pure achromatic AAA e-paper"
        }
    }

    public var defaultThemeMode: FreshThemeMode {
        switch self {
        case .midnightEmerald, .oledFocus, .solarAmber, .cyberAcid:
            return .dark
        case .warmPaper, .tactilePlay, .swissFinance, .calmTimeline,
             .brutalistInk, .highLegibility, .materialYouSeed,
             .nordicFrost, .matchaStudio, .terracottaClay,
             .dieterIndustrial, .einkMonochrome:
            return .light
        }
    }

    /// Strict WCAG 2.1 AAA (`>= 7.0:1`) enforcement across all 4 themes for `high_legibility` and `eink_monochrome`.
    public var requiresAaa: Bool {
        self == .highLegibility || self == .einkMonochrome
    }

    /// Whether this preset is one of the 6 fresh v0.9.17 aesthetic additions.
    public var isFreshPalette: Bool {
        switch self {
        case .nordicFrost, .matchaStudio, .terracottaClay,
             .dieterIndustrial, .cyberAcid, .einkMonochrome:
            return true
        default:
            return false
        }
    }

    /// Signature `SurfaceMaterial` paired cleanly with this palette's craft character.
    public var recommendedMaterial: SurfaceMaterial {
        switch self {
        case .midnightEmerald, .oledFocus: return .matteFlat
        case .warmPaper, .matchaStudio, .terracottaClay: return .paperGrain
        case .tactilePlay, .solarAmber, .dieterIndustrial: return .tactileHardware
        case .swissFinance, .brutalistInk, .cyberAcid: return .hairlineGrid
        case .calmTimeline, .materialYouSeed, .nordicFrost: return .frostedGlass
        case .highLegibility, .einkMonochrome: return .einkFlat
        }
    }

    public static let corePresets: [PalettePreset] = allCases.filter { !$0.isFreshPalette }
    public static let freshPresets: [PalettePreset] = allCases.filter { $0.isFreshPalette }

    /// Tokens for this palette's canonical default theme polarity.
    public var defaultTokens: FreshPaletteTokenSet {
        tokens(for: defaultThemeMode)
    }

    /// Status-bar icon polarity recommendation for this palette in `themeMode`.
    public func prefersDarkStatusBarIcons(for themeMode: FreshThemeMode) -> Bool {
        tokens(for: themeMode).prefersDarkStatusBarIcons
    }

    /// Case-insensitive parser accepting `snake_case`, `kebab-case`, and common short aliases.
    public static func parse(_ raw: String) -> PalettePreset? {
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
        if let exact = PalettePreset(rawValue: normalized) {
            return exact
        }
        switch normalized {
        case "emerald", "midnight": return .midnightEmerald
        case "paper", "ivory": return .warmPaper
        case "tactile", "play": return .tactilePlay
        case "swiss", "finance": return .swissFinance
        case "calm", "timeline": return .calmTimeline
        case "brutalist", "ink": return .brutalistInk
        case "oled", "oled_black": return .oledFocus
        case "solar", "amber": return .solarAmber
        case "hc_a11y", "high_contrast", "aaa": return .highLegibility
        case "material_you", "dynamic": return .materialYouSeed
        case "nordic", "frost": return .nordicFrost
        case "matcha": return .matchaStudio
        case "terracotta", "clay": return .terracottaClay
        case "dieter", "industrial", "rams": return .dieterIndustrial
        case "cyber", "acid": return .cyberAcid
        case "eink", "e_ink", "monochrome": return .einkMonochrome
        default: return nil
        }
    }

    /// Resolves the WCAG 2.1 AA/AAA verified hex tokens for this palette in `themeMode`.
    public func tokens(for themeMode: FreshThemeMode) -> FreshPaletteTokenSet {
        switch (self, themeMode) {
        // 1. midnight_emerald
        case (.midnightEmerald, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#080D10", panelHex: "#101920", panelAltHex: "#16232C", hairlineHex: "#243642",
                textPrimaryHex: "#F0FDF4", textSecondaryHex: "#A7C4B8",
                accentHex: "#10B981", accentInkHex: "#34D399", onAccentHex: "#042117", focusRingHex: "#34D399"
            )
        case (.midnightEmerald, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F2FBF7", panelHex: "#FFFFFF", panelAltHex: "#E4F4ED", hairlineHex: "#C2E0D4",
                textPrimaryHex: "#0B241B", textSecondaryHex: "#355447",
                accentHex: "#047857", accentInkHex: "#065F46", onAccentHex: "#FFFFFF", focusRingHex: "#047857"
            )
        case (.midnightEmerald, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#05090B", panelHex: "#0C1419", panelAltHex: "#111D24", hairlineHex: "#1F303B",
                textPrimaryHex: "#DCFCE7", textSecondaryHex: "#9AB9AC",
                accentHex: "#34D399", accentInkHex: "#6EE7B7", onAccentHex: "#031A12", focusRingHex: "#6EE7B7"
            )
        case (.midnightEmerald, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#6EE7B7",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E2F8EE",
                accentHex: "#6EE7B7", accentInkHex: "#6EE7B7", onAccentHex: "#000000", focusRingHex: "#6EE7B7"
            )

        // 2. warm_paper
        case (.warmPaper, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#14110E", panelHex: "#1E1914", panelAltHex: "#28211B", hairlineHex: "#42362B",
                textPrimaryHex: "#FAF4EC", textSecondaryHex: "#D2C1AE",
                accentHex: "#F59E0B", accentInkHex: "#FBBF24", onAccentHex: "#1C1204", focusRingHex: "#FBBF24"
            )
        case (.warmPaper, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#FAF7F2", panelHex: "#FFFFFF", panelAltHex: "#F3ECE1", hairlineHex: "#DFD5C5",
                textPrimaryHex: "#1C1917", textSecondaryHex: "#57534E",
                accentHex: "#B45309", accentInkHex: "#92400E", onAccentHex: "#FFFFFF", focusRingHex: "#B45309"
            )
        case (.warmPaper, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0C0A08", panelHex: "#15110E", panelAltHex: "#1E1813", hairlineHex: "#362C22",
                textPrimaryHex: "#F5EBE0", textSecondaryHex: "#C5B29E",
                accentHex: "#FBBF24", accentInkHex: "#FCD34D", onAccentHex: "#1A1003", focusRingHex: "#FCD34D"
            )
        case (.warmPaper, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#FDE68A",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#F5EDE4",
                accentHex: "#FDE68A", accentInkHex: "#FDE68A", onAccentHex: "#000000", focusRingHex: "#FDE68A"
            )

        // 3. tactile_play
        case (.tactilePlay, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0B0D17", panelHex: "#131626", panelAltHex: "#1B2036", hairlineHex: "#2E3659",
                textPrimaryHex: "#EEF2FF", textSecondaryHex: "#A8B3D8",
                accentHex: "#818CF8", accentInkHex: "#A5B4FC", onAccentHex: "#0F1233", focusRingHex: "#A5B4FC"
            )
        case (.tactilePlay, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F6F7FB", panelHex: "#FFFFFF", panelAltHex: "#EEF1FA", hairlineHex: "#D8DFF0",
                textPrimaryHex: "#0F172A", textSecondaryHex: "#475569",
                accentHex: "#4F46E5", accentInkHex: "#3730A3", onAccentHex: "#FFFFFF", focusRingHex: "#4F46E5"
            )
        case (.tactilePlay, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#070912", panelHex: "#0E1120", panelAltHex: "#151A2E", hairlineHex: "#272F4F",
                textPrimaryHex: "#E0E7FF", textSecondaryHex: "#9DA8CE",
                accentHex: "#A5B4FC", accentInkHex: "#C7D2FE", onAccentHex: "#0D102E", focusRingHex: "#C7D2FE"
            )
        case (.tactilePlay, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#C7D2FE",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E4E8FA",
                accentHex: "#C7D2FE", accentInkHex: "#C7D2FE", onAccentHex: "#000000", focusRingHex: "#C7D2FE"
            )

        // 4. swiss_finance
        case (.swissFinance, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#090E11", panelHex: "#111A1F", panelAltHex: "#18242B", hairlineHex: "#293B45",
                textPrimaryHex: "#F0FDFA", textSecondaryHex: "#A0BCC0",
                accentHex: "#2DD4BF", accentInkHex: "#5EEAD4", onAccentHex: "#042320", focusRingHex: "#5EEAD4"
            )
        case (.swissFinance, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F4F5F7", panelHex: "#FFFFFF", panelAltHex: "#E9ECEF", hairlineHex: "#CFD6DF",
                textPrimaryHex: "#111827", textSecondaryHex: "#4B5563",
                accentHex: "#0F766E", accentInkHex: "#115E59", onAccentHex: "#FFFFFF", focusRingHex: "#0F766E"
            )
        case (.swissFinance, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#060A0D", panelHex: "#0D1419", panelAltHex: "#131D24", hairlineHex: "#23333D",
                textPrimaryHex: "#E6FFFA", textSecondaryHex: "#97B4B8",
                accentHex: "#5EEAD4", accentInkHex: "#99F6E4", onAccentHex: "#031D1A", focusRingHex: "#99F6E4"
            )
        case (.swissFinance, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#99F6E4",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E2F2F1",
                accentHex: "#99F6E4", accentInkHex: "#99F6E4", onAccentHex: "#000000", focusRingHex: "#99F6E4"
            )

        // 5. calm_timeline
        case (.calmTimeline, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0E0B18", panelHex: "#171226", panelAltHex: "#201936", hairlineHex: "#352A54",
                textPrimaryHex: "#F5F3FF", textSecondaryHex: "#B9B0D8",
                accentHex: "#A78BFA", accentInkHex: "#C4B5FD", onAccentHex: "#1A0E38", focusRingHex: "#C4B5FD"
            )
        case (.calmTimeline, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F5F3FF", panelHex: "#FFFFFF", panelAltHex: "#EDE9FE", hairlineHex: "#DDD6FE",
                textPrimaryHex: "#1E1B4B", textSecondaryHex: "#4C467A",
                accentHex: "#6D28D9", accentInkHex: "#5B21B6", onAccentHex: "#FFFFFF", focusRingHex: "#6D28D9"
            )
        case (.calmTimeline, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#090710", panelHex: "#110D1D", panelAltHex: "#181329", hairlineHex: "#2C2347",
                textPrimaryHex: "#EDE9FE", textSecondaryHex: "#ADA3CE",
                accentHex: "#C4B5FD", accentInkHex: "#DDD6FE", onAccentHex: "#160B30", focusRingHex: "#DDD6FE"
            )
        case (.calmTimeline, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#DDD6FE",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#ECE8FA",
                accentHex: "#DDD6FE", accentInkHex: "#DDD6FE", onAccentHex: "#000000", focusRingHex: "#DDD6FE"
            )

        // 6. brutalist_ink
        case (.brutalistInk, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0A0A0B", panelHex: "#141416", panelAltHex: "#1D1D20", hairlineHex: "#D4D4D8",
                textPrimaryHex: "#FAFAFA", textSecondaryHex: "#B4B4BC",
                accentHex: "#F4F4F5", accentInkHex: "#F4F4F5", onAccentHex: "#09090B", focusRingHex: "#F87171"
            )
        case (.brutalistInk, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F5F5F4", panelHex: "#FFFFFF", panelAltHex: "#E7E5E4", hairlineHex: "#27272A",
                textPrimaryHex: "#09090B", textSecondaryHex: "#3F3F46",
                accentHex: "#18181B", accentInkHex: "#18181B", onAccentHex: "#FFFFFF", focusRingHex: "#B91C1C"
            )
        case (.brutalistInk, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#060607", panelHex: "#101012", panelAltHex: "#18181B", hairlineHex: "#A1A1AA",
                textPrimaryHex: "#F4F4F5", textSecondaryHex: "#A8A8B2",
                accentHex: "#E4E4E7", accentInkHex: "#E4E4E7", onAccentHex: "#09090B", focusRingHex: "#FCA5A5"
            )
        case (.brutalistInk, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#FFFFFF",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E4E4E7",
                accentHex: "#FFFFFF", accentInkHex: "#FFFFFF", onAccentHex: "#000000", focusRingHex: "#FCA5A5"
            )

        // 7. oled_focus
        case (.oledFocus, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0D1117", panelAltHex: "#161B22", hairlineHex: "#2A3441",
                textPrimaryHex: "#F8FAFC", textSecondaryHex: "#94A3B8",
                accentHex: "#38BDF8", accentInkHex: "#7DD3FC", onAccentHex: "#082F49", focusRingHex: "#38BDF8"
            )
        case (.oledFocus, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F4F9FD", panelHex: "#FFFFFF", panelAltHex: "#E6F1FA", hairlineHex: "#C4DCEF",
                textPrimaryHex: "#082032", textSecondaryHex: "#3A556A",
                accentHex: "#0369A1", accentInkHex: "#075985", onAccentHex: "#FFFFFF", focusRingHex: "#0369A1"
            )
        case (.oledFocus, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#080C10", panelAltHex: "#10161D", hairlineHex: "#222C38",
                textPrimaryHex: "#E2E8F0", textSecondaryHex: "#94A3B8",
                accentHex: "#7DD3FC", accentInkHex: "#BAE6FD", onAccentHex: "#062338", focusRingHex: "#7DD3FC"
            )
        case (.oledFocus, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#BAE6FD",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E2EEF8",
                accentHex: "#BAE6FD", accentInkHex: "#BAE6FD", onAccentHex: "#000000", focusRingHex: "#BAE6FD"
            )

        // 8. solar_amber
        case (.solarAmber, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#120E0A", panelHex: "#1D1710", panelAltHex: "#2A2117", hairlineHex: "#453726",
                textPrimaryHex: "#FEF3C7", textSecondaryHex: "#D6C2A5",
                accentHex: "#F59E0B", accentInkHex: "#FBBF24", onAccentHex: "#1F1304", focusRingHex: "#FBBF24"
            )
        case (.solarAmber, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#FCF8F0", panelHex: "#FFFFFF", panelAltHex: "#F5ECDA", hairlineHex: "#E2D1B3",
                textPrimaryHex: "#23170A", textSecondaryHex: "#5B4631",
                accentHex: "#A14B07", accentInkHex: "#853D06", onAccentHex: "#FFFFFF", focusRingHex: "#A14B07"
            )
        case (.solarAmber, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0A0805", panelHex: "#14100B", panelAltHex: "#1E1810", hairlineHex: "#382C1E",
                textPrimaryHex: "#FEF3C7", textSecondaryHex: "#CBB69A",
                accentHex: "#FBBF24", accentInkHex: "#FCD34D", onAccentHex: "#1A1003", focusRingHex: "#FCD34D"
            )
        case (.solarAmber, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#FDE047",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#F6EBD4",
                accentHex: "#FDE047", accentInkHex: "#FDE047", onAccentHex: "#000000", focusRingHex: "#FDE047"
            )

        // 9. high_legibility (WCAG AAA >= 7.0:1 across all 4 themes)
        case (.highLegibility, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0B0E14", panelAltHex: "#121720", hairlineHex: "#93C5FD",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#DCE6F2",
                accentHex: "#93C5FD", accentInkHex: "#BFDBFE", onAccentHex: "#000000", focusRingHex: "#BFDBFE"
            )
        case (.highLegibility, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#FFFFFF", panelHex: "#F8FAFC", panelAltHex: "#E2E8F0", hairlineHex: "#0F172A",
                textPrimaryHex: "#000000", textSecondaryHex: "#1E293B",
                accentHex: "#1E3A8A", accentInkHex: "#1E3A8A", onAccentHex: "#FFFFFF", focusRingHex: "#1E3A8A"
            )
        case (.highLegibility, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#080B10", panelAltHex: "#10141C", hairlineHex: "#BFDBFE",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#D8E2EE",
                accentHex: "#BFDBFE", accentInkHex: "#DBEAFE", onAccentHex: "#000000", focusRingHex: "#DBEAFE"
            )
        case (.highLegibility, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#93C5FD",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E2E8F0",
                accentHex: "#93C5FD", accentInkHex: "#BFDBFE", onAccentHex: "#000000", focusRingHex: "#BFDBFE"
            )

        // 10. material_you_seed
        case (.materialYouSeed, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#081113", panelHex: "#101D20", panelAltHex: "#17282C", hairlineHex: "#284147",
                textPrimaryHex: "#ECFEFF", textSecondaryHex: "#A2C2C7",
                accentHex: "#22D3EE", accentInkHex: "#67E8F9", onAccentHex: "#052229", focusRingHex: "#67E8F9"
            )
        case (.materialYouSeed, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F3F7F6", panelHex: "#FFFFFF", panelAltHex: "#E6F0EE", hairlineHex: "#C7DDD8",
                textPrimaryHex: "#0F1F1D", textSecondaryHex: "#3F5451",
                accentHex: "#0E7490", accentInkHex: "#155E75", onAccentHex: "#FFFFFF", focusRingHex: "#0E7490"
            )
        case (.materialYouSeed, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#050C0E", panelHex: "#0C1619", panelAltHex: "#122024", hairlineHex: "#22373D",
                textPrimaryHex: "#E0F9FB", textSecondaryHex: "#98B8BD",
                accentHex: "#67E8F9", accentInkHex: "#A5F3FC", onAccentHex: "#041C22", focusRingHex: "#A5F3FC"
            )
        case (.materialYouSeed, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#A5F3FC",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E0F2F4",
                accentHex: "#A5F3FC", accentInkHex: "#A5F3FC", onAccentHex: "#000000", focusRingHex: "#A5F3FC"
            )

        // 11. nordic_frost (Fresh v0.9.17)
        case (.nordicFrost, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0B1219", panelHex: "#121C26", panelAltHex: "#192735", hairlineHex: "#2B3F54",
                textPrimaryHex: "#F0F6FC", textSecondaryHex: "#A6BDD4",
                accentHex: "#60A5FA", accentInkHex: "#93C5FD", onAccentHex: "#0A1D36", focusRingHex: "#93C5FD"
            )
        case (.nordicFrost, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F2F6FA", panelHex: "#FFFFFF", panelAltHex: "#E5EEF6", hairlineHex: "#C7D8E8",
                textPrimaryHex: "#0D1B2A", textSecondaryHex: "#3D546C",
                accentHex: "#1D5B9E", accentInkHex: "#16467C", onAccentHex: "#FFFFFF", focusRingHex: "#1D5B9E"
            )
        case (.nordicFrost, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#070C12", panelHex: "#0E1620", panelAltHex: "#14202D", hairlineHex: "#243548",
                textPrimaryHex: "#E6F0FA", textSecondaryHex: "#9BB3CC",
                accentHex: "#7DD3FC", accentInkHex: "#BAE6FD", onAccentHex: "#071E30", focusRingHex: "#BAE6FD"
            )
        case (.nordicFrost, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#BAE6FD",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E3EEF8",
                accentHex: "#BAE6FD", accentInkHex: "#BAE6FD", onAccentHex: "#000000", focusRingHex: "#BAE6FD"
            )

        // 12. matcha_studio (Fresh v0.9.17)
        case (.matchaStudio, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0D130B", panelHex: "#141D12", panelAltHex: "#1C2819", hairlineHex: "#31422C",
                textPrimaryHex: "#F4FCEB", textSecondaryHex: "#B3C7A6",
                accentHex: "#84CC16", accentInkHex: "#A3E635", onAccentHex: "#132104", focusRingHex: "#A3E635"
            )
        case (.matchaStudio, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F5F7F0", panelHex: "#FFFFFF", panelAltHex: "#E9EFE0", hairlineHex: "#CBD6BA",
                textPrimaryHex: "#192414", textSecondaryHex: "#44543B",
                accentHex: "#3F6212", accentInkHex: "#365314", onAccentHex: "#FFFFFF", focusRingHex: "#3F6212"
            )
        case (.matchaStudio, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#080C07", panelHex: "#10170E", panelAltHex: "#172114", hairlineHex: "#293825",
                textPrimaryHex: "#ECF7DF", textSecondaryHex: "#A6BA99",
                accentHex: "#A3E635", accentInkHex: "#BEF264", onAccentHex: "#101D03", focusRingHex: "#BEF264"
            )
        case (.matchaStudio, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#D9F99D",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E8F2DF",
                accentHex: "#D9F99D", accentInkHex: "#D9F99D", onAccentHex: "#000000", focusRingHex: "#D9F99D"
            )

        // 13. terracotta_clay (Fresh v0.9.17)
        case (.terracottaClay, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#150E0B", panelHex: "#201612", panelAltHex: "#2B1E18", hairlineHex: "#473329",
                textPrimaryHex: "#FDF4EE", textSecondaryHex: "#D4B6A4",
                accentHex: "#FB923C", accentInkHex: "#FDBA74", onAccentHex: "#261004", focusRingHex: "#FDBA74"
            )
        case (.terracottaClay, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#FBF5F0", panelHex: "#FFFFFF", panelAltHex: "#F3E7DD", hairlineHex: "#DEC9B8",
                textPrimaryHex: "#26160E", textSecondaryHex: "#5E4335",
                accentHex: "#B4431D", accentInkHex: "#9A3412", onAccentHex: "#FFFFFF", focusRingHex: "#B4431D"
            )
        case (.terracottaClay, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0D0806", panelHex: "#17100D", panelAltHex: "#211712", hairlineHex: "#3B2921",
                textPrimaryHex: "#F8ECE4", textSecondaryHex: "#C8AA98",
                accentHex: "#FDBA74", accentInkHex: "#FED7AA", onAccentHex: "#210E03", focusRingHex: "#FED7AA"
            )
        case (.terracottaClay, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#FED7AA",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#F5E9E0",
                accentHex: "#FED7AA", accentInkHex: "#FED7AA", onAccentHex: "#000000", focusRingHex: "#FED7AA"
            )

        // 14. dieter_industrial (Fresh v0.9.17)
        case (.dieterIndustrial, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#111312", panelHex: "#1A1D1B", panelAltHex: "#232725", hairlineHex: "#3C423F",
                textPrimaryHex: "#F4F5F4", textSecondaryHex: "#B3B9B5",
                accentHex: "#F97316", accentInkHex: "#FB923C", onAccentHex: "#1F0D02", focusRingHex: "#FB923C"
            )
        case (.dieterIndustrial, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#ECEEEB", panelHex: "#F9FAF8", panelAltHex: "#E0E3DF", hairlineHex: "#BFC4BE",
                textPrimaryHex: "#141615", textSecondaryHex: "#454A46",
                accentHex: "#B8380A", accentInkHex: "#9A2D07", onAccentHex: "#FFFFFF", focusRingHex: "#B8380A"
            )
        case (.dieterIndustrial, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0A0B0B", panelHex: "#131514", panelAltHex: "#1B1E1D", hairlineHex: "#333836",
                textPrimaryHex: "#EAECEB", textSecondaryHex: "#A7ADA9",
                accentHex: "#FB923C", accentInkHex: "#FDBA74", onAccentHex: "#1C0B02", focusRingHex: "#FDBA74"
            )
        case (.dieterIndustrial, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#FDBA74",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E6EAE8",
                accentHex: "#FDBA74", accentInkHex: "#FDBA74", onAccentHex: "#000000", focusRingHex: "#FDBA74"
            )

        // 15. cyber_acid (Fresh v0.9.17)
        case (.cyberAcid, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#07090B", panelHex: "#101418", panelAltHex: "#171D23", hairlineHex: "#27323C",
                textPrimaryHex: "#F4F8EC", textSecondaryHex: "#A8B89F",
                accentHex: "#A3E635", accentInkHex: "#BEF264", onAccentHex: "#0A1402", focusRingHex: "#BEF264"
            )
        case (.cyberAcid, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#F5F8EE", panelHex: "#FFFFFF", panelAltHex: "#E8F0DA", hairlineHex: "#C2D4A6",
                textPrimaryHex: "#121A0A", textSecondaryHex: "#3B4D2B",
                accentHex: "#3F6212", accentInkHex: "#324E0E", onAccentHex: "#FFFFFF", focusRingHex: "#3F6212"
            )
        case (.cyberAcid, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#050708", panelHex: "#0C1013", panelAltHex: "#12181D", hairlineHex: "#222C34",
                textPrimaryHex: "#ECF4E2", textSecondaryHex: "#9EAE95",
                accentHex: "#BEF264", accentInkHex: "#D9F99D", onAccentHex: "#081202", focusRingHex: "#D9F99D"
            )
        case (.cyberAcid, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#ECFCCB",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E8F2DC",
                accentHex: "#ECFCCB", accentInkHex: "#ECFCCB", onAccentHex: "#000000", focusRingHex: "#ECFCCB"
            )

        // 16. eink_monochrome (Fresh v0.9.17 — strict pure-gray AAA >= 7.0:1 across all 4 themes)
        case (.einkMonochrome, .dark):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#0A0A0A", panelHex: "#141414", panelAltHex: "#1E1E1E", hairlineHex: "#E5E5E5",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#D4D4D4",
                accentHex: "#F5F5F5", accentInkHex: "#FFFFFF", onAccentHex: "#000000", focusRingHex: "#FFFFFF"
            )
        case (.einkMonochrome, .light):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: false,
                canvasHex: "#FAFAFA", panelHex: "#FFFFFF", panelAltHex: "#ECECEC", hairlineHex: "#1A1A1A",
                textPrimaryHex: "#000000", textSecondaryHex: "#262626",
                accentHex: "#111111", accentInkHex: "#000000", onAccentHex: "#FFFFFF", focusRingHex: "#000000"
            )
        case (.einkMonochrome, .nightRecovery):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#050505", panelHex: "#0F0F0F", panelAltHex: "#171717", hairlineHex: "#D4D4D4",
                textPrimaryHex: "#F2F2F2", textSecondaryHex: "#CCCCCC",
                accentHex: "#E5E5E5", accentInkHex: "#F2F2F2", onAccentHex: "#000000", focusRingHex: "#F2F2F2"
            )
        case (.einkMonochrome, .hcA11y):
            return FreshPaletteTokenSet(
                preset: self, themeMode: themeMode, isDarkSurface: true,
                canvasHex: "#000000", panelHex: "#0A0A0A", panelAltHex: "#121212", hairlineHex: "#FFFFFF",
                textPrimaryHex: "#FFFFFF", textSecondaryHex: "#E5E5E5",
                accentHex: "#FFFFFF", accentInkHex: "#FFFFFF", onAccentHex: "#000000", focusRingHex: "#FFFFFF"
            )
        }
    }
}

// MARK: - 5. Selection & Deterministic SHA-256 Parity Kit (`FreshStylesMaterialKit`)

/// Immutable live selection combining one of the 16 `PalettePreset` tokens, one of the 6 `SurfaceMaterial`
/// treatments, and one of the 4 `FreshThemeMode` polarities.
public struct FreshStyleSelection: Equatable, Hashable, Sendable {
    public let palette: PalettePreset
    public let surfaceMaterial: SurfaceMaterial
    public let themeMode: FreshThemeMode

    public init(
        palette: PalettePreset = .nordicFrost,
        surfaceMaterial: SurfaceMaterial? = nil,
        themeMode: FreshThemeMode? = nil
    ) {
        self.palette = palette
        self.surfaceMaterial = surfaceMaterial ?? palette.recommendedMaterial
        self.themeMode = themeMode ?? palette.defaultThemeMode
    }

    public var tokens: FreshPaletteTokenSet {
        palette.tokens(for: themeMode)
    }

    /// Luminance-verified OS status-bar icon polarity (`true` = dark icons on light surface; `false` = light icons on dark surface).
    public var prefersDarkStatusBarIcons: Bool {
        surfaceMaterial.prefersDarkStatusBarIcons(for: tokens)
    }

    /// Plain-language status bar polarity summary for honest UI disclosure.
    public var statusBarPolarityLabel: String {
        prefersDarkStatusBarIcons ? "Dark Status Icons · Light Bar" : "Light Status Icons · Dark Bar"
    }

    /// Compact deterministic wire tag (`pal=<palette> mat=<material> theme=<theme>`).
    public var wireSignature: String {
        "pal=\(palette.wireId) mat=\(surfaceMaterial.wireId) theme=\(themeMode.wireId)"
    }
}

/// Deterministic Fresh-Styles SurfaceMaterial & 16-Palette catalog facade with bit-exact iOS/Android SHA-256 parity.
public enum FreshStylesMaterialKit {
    public static let catalogSchemaVersion = "selfware.fresh_styles.catalog.v1"

    public static let allPalettes: [PalettePreset] = PalettePreset.allCases
    public static let freshPalettes: [PalettePreset] = PalettePreset.freshPresets
    public static let corePalettes: [PalettePreset] = PalettePreset.corePresets
    public static let allMaterials: [SurfaceMaterial] = SurfaceMaterial.allCases
    public static let allThemeModes: [FreshThemeMode] = FreshThemeMode.allCases

    /// Parses `#RRGGBB` into normalized sRGB `[0.0, 1.0]` channel components.
    public static func parseHexRgb(_ hex: String) -> (r: Double, g: Double, b: Double)? {
        let cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = cleaned.hasPrefix("#") ? String(cleaned.dropFirst()) : cleaned
        guard body.count == 6,
              body.allSatisfy({ $0.isHexDigit }),
              let rgb = UInt32(body, radix: 16)
        else {
            return nil
        }
        return (
            r: Double((rgb >> 16) & 0xFF) / 255.0,
            g: Double((rgb >> 8) & 0xFF) / 255.0,
            b: Double(rgb & 0xFF) / 255.0
        )
    }

    /// WCAG 2.1 relative luminance for normalized sRGB channels (`0.0` black ... `1.0` white).
    public static func wcagRelativeLuminance(r: Double, g: Double, b: Double) -> Double {
        func linearize(_ channel: Double) -> Double {
            let clamped = min(max(channel, 0.0), 1.0)
            return clamped <= 0.03928 ? (clamped / 12.92) : pow((clamped + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
    }

    /// WCAG 2.1 relative luminance for a `#RRGGBB` hex token.
    public static func wcagRelativeLuminance(hex: String) -> Double {
        guard let rgb = parseHexRgb(hex) else { return 0.0 }
        return wcagRelativeLuminance(r: rgb.r, g: rgb.g, b: rgb.b)
    }

    /// WCAG 2.1 contrast ratio (`1.0 ... 21.0`) between two `#RRGGBB` hex tokens.
    public static func wcagContrastRatio(foregroundHex: String, backgroundHex: String) -> Double {
        let l1 = wcagRelativeLuminance(hex: foregroundHex)
        let l2 = wcagRelativeLuminance(hex: backgroundHex)
        let hi = max(l1, l2)
        let lo = min(l1, l2)
        return (hi + 0.05) / (lo + 0.05)
    }

    /// Computes relative luminance of `panelHex` source-over composited at `panelAlpha` onto `canvasHex`.
    public static func compositedSurfaceLuminance(
        panelHex: String,
        canvasHex: String,
        panelAlpha: Double
    ) -> Double {
        guard let fg = parseHexRgb(panelHex), let bg = parseHexRgb(canvasHex) else { return 0.0 }
        let a = min(max(panelAlpha, 0.0), 1.0)
        let inv = 1.0 - a
        return wcagRelativeLuminance(
            r: fg.r * a + bg.r * inv,
            g: fg.g * a + bg.g * inv,
            b: fg.b * a + bg.b * inv
        )
    }

    /// WCAG 2.1 contrast ratio of `foregroundHex` over `panelHex` composited at `panelAlpha` onto `canvasHex`.
    public static func wcagContrastRatioOverCompositedSurface(
        foregroundHex: String,
        panelHex: String,
        canvasHex: String,
        panelAlpha: Double
    ) -> Double {
        let fgLum = wcagRelativeLuminance(hex: foregroundHex)
        let bgLum = compositedSurfaceLuminance(panelHex: panelHex, canvasHex: canvasHex, panelAlpha: panelAlpha)
        let hi = max(fgLum, bgLum)
        let lo = min(fgLum, bgLum)
        return (hi + 0.05) / (lo + 0.05)
    }

    /// Returns whether dark OS status-bar icons should be requested for `(palette, themeMode, material)`.
    public static func prefersDarkStatusBarIcons(
        palette: PalettePreset,
        themeMode: FreshThemeMode,
        material: SurfaceMaterial
    ) -> Bool {
        material.prefersDarkStatusBarIcons(for: palette.tokens(for: themeMode))
    }

    /// Canonical locale-independent UTF-8 payload serializing all 16 palettes × 4 themes and all 6 surface materials.
    /// Identical byte-for-byte to Android `FreshStylesMaterialKit.canonicalCatalogPayload`.
    public static let canonicalCatalogPayload: String = {
        var lines: [String] = [
            catalogSchemaVersion,
            "palettes=\(allPalettes.count)|materials=\(allMaterials.count)|themes=\(allThemeModes.count)",
        ]
        for palette in allPalettes {
            let reqAaa = palette.requiresAaa ? 1 : 0
            let isFresh = palette.isFreshPalette ? 1 : 0
            lines.append(
                "P|\(palette.wireId)|\(palette.displayName)|\(palette.defaultThemeMode.wireId)|\(reqAaa)|\(isFresh)|\(palette.recommendedMaterial.wireId)"
            )
            for theme in allThemeModes {
                let t = palette.tokens(for: theme)
                let darkFlag = t.isDarkSurface ? 1 : 0
                lines.append(
                    "T|\(palette.wireId)|\(theme.wireId)|\(darkFlag)|\(t.canvasHex)|\(t.panelHex)|\(t.panelAltHex)|\(t.hairlineHex)|\(t.textPrimaryHex)|\(t.textSecondaryHex)|\(t.accentHex)|\(t.accentInkHex)|\(t.onAccentHex)|\(t.focusRingHex)"
                )
            }
        }
        for material in allMaterials {
            let blur = material.usesPlatformBlur ? 1 : 0
            let grid = material.usesTechnicalGrid ? 1 : 0
            let paper = material.usesPaperTint ? 1 : 0
            let reducedMotion = material.prefersReducedMotion ? 1 : 0
            let darkIcons = material.defaultPrefersDarkStatusBarIcons ? 1 : 0
            lines.append(
                "M|\(material.wireId)|\(material.displayName)|\(material.borderWidthTenths)|\(material.elevationTenths)|\(material.cornerRadiusTenths)|\(material.backdropOpacityPct)|\(material.shadowOpacityPct)|\(material.bevelOpacityPct)|\(material.grainOpacityPct)|\(blur)|\(grid)|\(paper)|\(reducedMotion)|\(darkIcons)"
            )
        }
        return lines.joined(separator: "\n")
    }()

    /// Deterministic 64-char lowercase SHA-256 catalog fingerprint matching Android bit-for-bit.
    public static let catalogSha256Hex: String = {
        let digest = SHA256.hash(data: Data(canonicalCatalogPayload.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }()

    /// Short 12-character fingerprint prefix for compact badge display.
    public static var catalogSha256Short: String {
        String(catalogSha256Hex.prefix(12))
    }
}

// MARK: - 6. Pure-Value Deck State Machine (1-Tap Apply + Lossless Undo)

/// Pure-value state controller powering `FreshStylePreviewDeck` with 1-tap apply and lossless undo.
public struct FreshStyleDeckState: Equatable, Sendable {
    public private(set) var selection: FreshStyleSelection
    public private(set) var appliedSelection: FreshStyleSelection
    public private(set) var history: [FreshStyleSelection]

    public init(
        initialSelection: FreshStyleSelection = FreshStyleSelection(
            palette: .nordicFrost,
            surfaceMaterial: .frostedGlass,
            themeMode: .light
        )
    ) {
        self.selection = initialSelection
        self.appliedSelection = initialSelection
        self.history = []
    }

    public var isApplied: Bool {
        selection == appliedSelection
    }

    public var canUndo: Bool {
        !history.isEmpty
    }

    public mutating func selectPalette(_ palette: PalettePreset, adoptDefaultTheme: Bool = false) {
        let nextTheme = adoptDefaultTheme ? palette.defaultThemeMode : selection.themeMode
        let next = FreshStyleSelection(
            palette: palette,
            surfaceMaterial: selection.surfaceMaterial,
            themeMode: nextTheme
        )
        guard next != selection else { return }
        recordHistory(selection)
        selection = next
    }

    public mutating func selectMaterial(_ material: SurfaceMaterial) {
        let next = FreshStyleSelection(
            palette: selection.palette,
            surfaceMaterial: material,
            themeMode: selection.themeMode
        )
        guard next != selection else { return }
        recordHistory(selection)
        selection = next
    }

    public mutating func selectThemeMode(_ themeMode: FreshThemeMode) {
        let next = FreshStyleSelection(
            palette: selection.palette,
            surfaceMaterial: selection.surfaceMaterial,
            themeMode: themeMode
        )
        guard next != selection else { return }
        recordHistory(selection)
        selection = next
    }

    public mutating func matchRecommendedPair() {
        let next = FreshStyleSelection(
            palette: selection.palette,
            surfaceMaterial: selection.palette.recommendedMaterial,
            themeMode: selection.palette.defaultThemeMode
        )
        guard next != selection else { return }
        recordHistory(selection)
        selection = next
    }

    @discardableResult
    public mutating func applyCurrentSelection() -> FreshStyleSelection {
        appliedSelection = selection
        return appliedSelection
    }

    @discardableResult
    public mutating func undo() -> Bool {
        guard let previous = history.popLast() else { return false }
        selection = previous
        return true
    }

    private mutating func recordHistory(_ snapshot: FreshStyleSelection) {
        history.append(snapshot)
        if history.count > 32 {
            history.removeFirst(history.count - 32)
        }
    }
}

// MARK: - 7. FreshStyleSurfaceCard (All 6 Material Backdrop Treatments)

/// Native SwiftUI surface container rendering any of the 6 `SurfaceMaterial` treatments
/// (`matte_flat`, `frosted_glass`, `hairline_grid`, `tactile_hardware`, `paper_grain`, `eink_flat`)
/// with WCAG-verified borders, focus rings, and zero iOS 17-only dependencies.
public struct FreshStyleSurfaceCard<Content: View>: View {
    public let tokens: FreshPaletteTokenSet
    public let material: SurfaceMaterial
    public let isSelected: Bool
    public let padding: CGFloat
    private let content: () -> Content

    public init(
        tokens: FreshPaletteTokenSet,
        material: SurfaceMaterial,
        isSelected: Bool = false,
        padding: CGFloat = 14,
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.tokens = tokens
        self.material = material
        self.isSelected = isSelected
        self.padding = padding
        self.content = content
    }

    public var body: some View {
        let radius = material.cornerRadiusPt
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let strokeColor = isSelected ? tokens.focusRingColor : tokens.hairlineColor
        let strokeWidth: CGFloat = isSelected ? max(2.0, material.borderWidthPt + 0.5) : material.borderWidthPt

        content()
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(backdropView(shape: shape))
            .clipShape(shape)
            .overlay(bevelOverlay(shape: shape))
            .overlay(
                shape.strokeBorder(strokeColor, lineWidth: strokeWidth)
            )
            .shadow(
                color: material.shadowOpacity > 0
                    ? Color.black.opacity(tokens.isDarkSurface ? material.shadowOpacity * 1.4 : material.shadowOpacity)
                    : .clear,
                radius: material.elevationPt,
                x: 0,
                y: material.elevationPt > 0 ? max(1.0, material.elevationPt * 0.45) : 0
            )
    }

    @ViewBuilder
    private func backdropView(shape: RoundedRectangle) -> some View {
        ZStack {
            if material.usesPlatformBlur {
                shape.fill(.ultraThinMaterial)
                shape.fill(tokens.panelColor.opacity(material.backdropOpacity))
            } else {
                shape.fill(tokens.panelColor)
            }

            if material.usesTechnicalGrid {
                Canvas { context, size in
                    let step: CGFloat = 16
                    var path = Path()
                    var x: CGFloat = step
                    while x < size.width {
                        path.move(to: CGPoint(x: x, y: 0))
                        path.addLine(to: CGPoint(x: x, y: size.height))
                        x += step
                    }
                    var y: CGFloat = step
                    while y < size.height {
                        path.move(to: CGPoint(x: 0, y: y))
                        path.addLine(to: CGPoint(x: size.width, y: y))
                        y += step
                    }
                    let lineOpacity = tokens.isDarkSurface ? 0.28 : 0.26
                    context.stroke(path, with: .color(tokens.hairlineColor.opacity(lineOpacity)), lineWidth: 0.5)
                }
                .allowsHitTesting(false)
            }

            if material.usesPaperTint {
                shape.fill(
                    Color(red: 0.96, green: 0.92, blue: 0.85)
                        .opacity(tokens.isDarkSurface ? 0.04 : 0.14)
                )
                Canvas { context, size in
                    let strideX: CGFloat = 14
                    let strideY: CGFloat = 14
                    let dotColor = (tokens.isDarkSurface ? Color.white : Color.black)
                        .opacity(material.grainOpacity)
                    var row = 0
                    var y: CGFloat = 4
                    while y < size.height {
                        var col = 0
                        var x: CGFloat = (row % 2 == 0) ? 4 : 11
                        while x < size.width {
                            let jitterX = CGFloat((row * 7 + col * 13) % 5) - 2.0
                            let jitterY = CGFloat((row * 11 + col * 5) % 5) - 2.0
                            let rect = CGRect(x: x + jitterX, y: y + jitterY, width: 1.2, height: 1.2)
                            context.fill(Path(ellipseIn: rect), with: .color(dotColor))
                            x += strideX
                            col += 1
                        }
                        y += strideY
                        row += 1
                    }
                }
                .allowsHitTesting(false)
            }
        }
    }

    @ViewBuilder
    private func bevelOverlay(shape: RoundedRectangle) -> some View {
        if material.bevelOpacity > 0 {
            shape.strokeBorder(
                LinearGradient(
                    colors: [
                        Color.white.opacity(tokens.isDarkSurface ? material.bevelOpacity * 0.65 : material.bevelOpacity),
                        Color.clear,
                        Color.black.opacity(tokens.isDarkSurface ? material.bevelOpacity * 0.8 : material.bevelOpacity * 0.45),
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                ),
                lineWidth: 1.0
            )
            .allowsHitTesting(false)
        }
    }
}

// MARK: - 8. Responsive iOS 16+ / macOS 13+ Custom Layouts (Zero GeometryReader Collapse)

/// Two-column Bento layout (`>= 700pt` & non-AX) collapsing seamlessly to a single column on phones and AX4.
private struct FreshDeckBentoLayout: Layout {
    let wideThreshold: CGFloat
    let columnSpacing: CGFloat
    let rowSpacing: CGFloat
    let forceSingleColumn: Bool

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let totalWidth = resolvedWidth(proposal)
        guard !subviews.isEmpty else { return CGSize(width: totalWidth, height: 0) }
        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2

        if !useTwoColumns {
            var totalHeight: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                let measured = subview.sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                totalHeight += measured.height
                if idx + 1 < subviews.count {
                    totalHeight += rowSpacing
                }
            }
            return CGSize(width: totalWidth, height: totalHeight)
        }

        let leftWidth = max(240, floor((totalWidth - columnSpacing) * 0.44))
        let rightWidth = max(240, totalWidth - columnSpacing - leftWidth)
        let leftHeight = subviews[0].sizeThatFits(ProposedViewSize(width: leftWidth, height: nil)).height
        var rightHeight: CGFloat = 0
        for idx in 1..<subviews.count {
            rightHeight += subviews[idx].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil)).height
            if idx + 1 < subviews.count {
                rightHeight += rowSpacing
            }
        }
        return CGSize(width: totalWidth, height: max(leftHeight, rightHeight))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard !subviews.isEmpty else { return }
        let totalWidth = bounds.width > 0 ? bounds.width : resolvedWidth(proposal)
        let useTwoColumns = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2

        if !useTwoColumns {
            var y = bounds.minY
            for subview in subviews {
                let measured = subview.sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                subview.place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: measured.height)
                )
                y += measured.height + rowSpacing
            }
            return
        }

        let leftWidth = max(240, floor((totalWidth - columnSpacing) * 0.44))
        let rightWidth = max(240, totalWidth - columnSpacing - leftWidth)
        let leftMeasured = subviews[0].sizeThatFits(ProposedViewSize(width: leftWidth, height: nil))
        subviews[0].place(
            at: CGPoint(x: bounds.minX, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: leftWidth, height: leftMeasured.height)
        )

        var rightY = bounds.minY
        let rightX = bounds.minX + leftWidth + columnSpacing
        for idx in 1..<subviews.count {
            let measured = subviews[idx].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))
            subviews[idx].place(
                at: CGPoint(x: rightX, y: rightY),
                anchor: .topLeading,
                proposal: ProposedViewSize(width: rightWidth, height: measured.height)
            )
            rightY += measured.height + rowSpacing
        }
    }

    private func resolvedWidth(_ proposal: ProposedViewSize) -> CGFloat {
        if let w = proposal.width, w.isFinite, w > 0 {
            return w
        }
        return 375
    }
}

/// Equal-track responsive grid layout guaranteeing zero horizontal viewport bleed and equal row heights.
private struct FreshDeckUniformGridLayout: Layout {
    let columns: Int
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let totalWidth = (proposal.width.map { $0.isFinite && $0 > 0 ? $0 : 343 }) ?? 343
        let cols = max(1, columns)
        let cellWidth = max(44, floor((totalWidth - spacing * CGFloat(cols - 1)) / CGFloat(cols)))

        var totalHeight: CGFloat = 0
        var idx = 0
        while idx < subviews.count {
            var rowHeight: CGFloat = 0
            let rowEnd = min(idx + cols, subviews.count)
            for cellIdx in idx..<rowEnd {
                let measured = subviews[cellIdx].sizeThatFits(ProposedViewSize(width: cellWidth, height: nil))
                rowHeight = max(rowHeight, measured.height)
            }
            totalHeight += rowHeight
            if rowEnd < subviews.count {
                totalHeight += spacing
            }
            idx = rowEnd
        }
        return CGSize(width: totalWidth, height: totalHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let totalWidth = bounds.width > 0 ? bounds.width : 343
        let cols = max(1, columns)
        let cellWidth = max(44, (totalWidth - spacing * CGFloat(cols - 1)) / CGFloat(cols))

        var y = bounds.minY
        var idx = 0
        while idx < subviews.count {
            let rowEnd = min(idx + cols, subviews.count)
            var rowHeight: CGFloat = 0
            for cellIdx in idx..<rowEnd {
                let measured = subviews[cellIdx].sizeThatFits(ProposedViewSize(width: cellWidth, height: nil))
                rowHeight = max(rowHeight, measured.height)
            }
            for offset in 0..<(rowEnd - idx) {
                let x = bounds.minX + CGFloat(offset) * (cellWidth + spacing)
                subviews[idx + offset].place(
                    at: CGPoint(x: x, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: cellWidth, height: rowHeight)
                )
            }
            y += rowHeight + spacing
            idx = rowEnd
        }
    }
}

// MARK: - 9. FreshStylePreviewDeck (16 Palettes × 6 Surface Materials Live 1-Tap Studio)

/// Interactive live studio deck for previewing and 1-tap applying all 16 `PalettePreset` tokens
/// × 6 `SurfaceMaterial` treatments × 4 `FreshThemeMode` polarities with HIG >= 44pt targets,
/// AX4 Dynamic Type reflow, RTL mirroring, and live status-bar polarity sync.
public struct FreshStylePreviewDeck: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var deckState: FreshStyleDeckState

    private let scrollable: Bool
    private let syncColorScheme: Bool
    private let onApply: ((FreshStyleSelection) -> Void)?

    public init(
        initialSelection: FreshStyleSelection = FreshStyleSelection(
            palette: .nordicFrost,
            surfaceMaterial: .frostedGlass,
            themeMode: .light
        ),
        scrollable: Bool = true,
        syncColorScheme: Bool = true,
        onApply: ((FreshStyleSelection) -> Void)? = nil
    ) {
        _deckState = State(initialValue: FreshStyleDeckState(initialSelection: initialSelection))
        self.scrollable = scrollable
        self.syncColorScheme = syncColorScheme
        self.onApply = onApply
    }

    private var selection: FreshStyleSelection { deckState.selection }
    private var tokens: FreshPaletteTokenSet { selection.tokens }
    private var material: SurfaceMaterial { selection.surfaceMaterial }
    private var isAccessibilitySize: Bool { dynamicTypeSize.isAccessibilitySize }

    public var body: some View {
        Group {
            if scrollable {
                ScrollView(.vertical, showsIndicators: true) {
                    deckContent
                }
            } else {
                deckContent
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(tokens.canvasColor)
        .modifier(OptionalColorSchemeSyncModifier(
            enabled: syncColorScheme,
            prefersDarkStatusBarIcons: selection.prefersDarkStatusBarIcons
        ))
    }

    private var deckContent: some View {
        VStack(alignment: .leading, spacing: 16) {
            headerSection

            FreshDeckBentoLayout(
                wideThreshold: 700,
                columnSpacing: 16,
                rowSpacing: 16,
                forceSingleColumn: isAccessibilitySize
            ) {
                VStack(alignment: .leading, spacing: 16) {
                    livePreviewCard
                    themeModePickerSection
                    surfaceMaterialPickerSection
                }
                .frame(maxWidth: .infinity, alignment: .topLeading)

                paletteCatalogSection
                    .frame(maxWidth: .infinity, alignment: .topLeading)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var headerSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: "paintpalette.fill")
                    .font(.headline)
                    .foregroundStyle(tokens.accentInkColor)
                    .accessibilityHidden(true)
                Text("Fresh Styles & Surface Materials")
                    .font(.title3.weight(.bold))
                    .foregroundStyle(tokens.textPrimaryColor)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
            }

            Text(SelfwareBiDi.isolateTechnicalTokens(
                in: "16 WCAG Palettes · 6 Surface Materials · SHA-256 \(FreshStylesMaterialKit.catalogSha256Short)"
            ))
            .font(.caption.monospaced().weight(.medium))
            .foregroundStyle(tokens.textSecondaryColor)
            .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var livePreviewCard: some View {
        let minRatio = tokens.minimumTextContrastRatio
        let ratioText = String(format: "%.1f:1", minRatio)
        let badgeText = "CR \(ratioText) · \(tokens.wcagComplianceBadge)"

        return FreshStyleSurfaceCard(tokens: tokens, material: material, isSelected: true, padding: 16) {
            VStack(alignment: .leading, spacing: 12) {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .top, spacing: 8) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(selection.palette.displayName)
                                .font(.headline.weight(.bold))
                                .foregroundStyle(tokens.textPrimaryColor)
                                .fixedSize(horizontal: false, vertical: true)
                            Text("\(material.displayName) · \(selection.themeMode.displayName)")
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(tokens.accentInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 4)
                        Text(SelfwareBiDi.isolateLtr(badgeText))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.onAccentColor)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(tokens.accentColor)
                            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(selection.palette.displayName)
                                .font(.headline.weight(.bold))
                                .foregroundStyle(tokens.textPrimaryColor)
                                .fixedSize(horizontal: false, vertical: true)
                            Text("\(material.displayName) · \(selection.themeMode.displayName)")
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(tokens.accentInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Text(SelfwareBiDi.isolateLtr(badgeText))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.onAccentColor)
                            .lineLimit(isAccessibilitySize ? 2 : 1)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(tokens.accentColor)
                            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                    }
                }

                Text(selection.palette.tagline)
                    .font(.callout)
                    .foregroundStyle(tokens.textSecondaryColor)
                    .fixedSize(horizontal: false, vertical: true)

                // Secondary elevated metric well demonstrating panelAlt contrast
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        Image(systemName: selection.prefersDarkStatusBarIcons ? "sun.max.fill" : "moon.fill")
                            .font(.caption)
                            .foregroundStyle(tokens.accentInkColor)
                            .accessibilityHidden(true)
                        Text(selection.statusBarPolarityLabel)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(tokens.textPrimaryColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(material.backdropTreatmentSummary) · Border \(String(format: "%.1f", material.borderWidthPt))pt · Radius \(Int(material.cornerRadiusPt))pt"
                    ))
                    .font(.caption2.monospaced())
                    .foregroundStyle(tokens.textSecondaryColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.panelAltColor)
                .clipShape(RoundedRectangle(cornerRadius: max(4, material.cornerRadiusPt - 4), style: .continuous))

                FreshDeckUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 10) {
                    Button {
                        let applied = deckState.applyCurrentSelection()
                        onApply?(applied)
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: deckState.isApplied ? "checkmark.circle.fill" : "sparkles")
                                .font(.callout.weight(.semibold))
                            Text(deckState.isApplied ? "Style Applied" : "Apply Live Style")
                                .font(.callout.weight(.bold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(tokens.onAccentColor)
                        .frame(maxWidth: .infinity, minHeight: 46)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .background(tokens.accentColor)
                        .clipShape(RoundedRectangle(cornerRadius: max(6, material.cornerRadiusPt - 2), style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "fresh_apply_cta")
                    .accessibilityLabel("Apply \(selection.palette.displayName) with \(material.displayName)")

                    Button {
                        deckState.matchRecommendedPair()
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "wand.and.stars")
                                .font(.callout.weight(.semibold))
                            Text("Match Pair")
                                .font(.callout.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(tokens.textPrimaryColor)
                        .frame(maxWidth: .infinity, minHeight: 46)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .background(tokens.panelAltColor)
                        .overlay(
                            RoundedRectangle(cornerRadius: max(6, material.cornerRadiusPt - 2), style: .continuous)
                                .strokeBorder(tokens.hairlineColor, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: max(6, material.cornerRadiusPt - 2), style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "fresh_match_recommended_btn")
                    .accessibilityLabel("Match recommended material and default polarity for \(selection.palette.displayName)")
                }
            }
        }
    }

    private var themeModePickerSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Theme Polarity (4 Modes)")
                .font(.subheadline.weight(.bold))
                .foregroundStyle(tokens.textPrimaryColor)
                .accessibilityAddTraits(.isHeader)

            FreshDeckUniformGridLayout(columns: isAccessibilitySize ? 1 : 4, spacing: 8) {
                ForEach(FreshThemeMode.allCases) { mode in
                    let isSelected = selection.themeMode == mode
                    Button {
                        deckState.selectThemeMode(mode)
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: mode.sfSymbol)
                                .font(.caption.weight(.semibold))
                                .accessibilityHidden(true)
                            Text(mode.shortLabel)
                                .font(.caption.weight(.bold))
                                .lineLimit(isAccessibilitySize ? 2 : 1)
                                .minimumScaleFactor(0.8)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? tokens.onAccentColor : tokens.textPrimaryColor)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 6)
                        .background(isSelected ? tokens.accentColor : tokens.panelColor)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(isSelected ? tokens.focusRingColor : tokens.hairlineColor, lineWidth: isSelected ? 2 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "fresh_theme_\(mode.wireId)")
                    .accessibilityLabel("Theme mode \(mode.displayName)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
    }

    private var surfaceMaterialPickerSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Surface Material (6 Tactile Treatments)")
                .font(.subheadline.weight(.bold))
                .foregroundStyle(tokens.textPrimaryColor)
                .accessibilityAddTraits(.isHeader)

            FreshDeckUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 10) {
                ForEach(SurfaceMaterial.allCases) { item in
                    let isSelected = selection.surfaceMaterial == item
                    Button {
                        deckState.selectMaterial(item)
                    } label: {
                        FreshStyleSurfaceCard(tokens: tokens, material: item, isSelected: isSelected, padding: 10) {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 6) {
                                    Image(systemName: item.sfSymbol)
                                        .font(.caption.weight(.bold))
                                        .foregroundStyle(tokens.accentInkColor)
                                        .accessibilityHidden(true)
                                    Text(item.displayName)
                                        .font(.caption.weight(.bold))
                                        .foregroundStyle(tokens.textPrimaryColor)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Text(item.backdropTreatmentSummary)
                                    .font(.caption2)
                                    .foregroundStyle(tokens.textSecondaryColor)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
                        }
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "fresh_material_\(item.wireId)")
                    .accessibilityLabel("Surface material \(item.displayName): \(item.subtitle)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
    }

    private var paletteCatalogSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            paletteGroup(title: "Fresh v0.9.17 Palettes (6)", presets: PalettePreset.freshPresets)
            paletteGroup(title: "Core Studio Palettes (10)", presets: PalettePreset.corePresets)
        }
    }

    private func paletteGroup(title: String, presets: [PalettePreset]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(.subheadline.weight(.bold))
                .foregroundStyle(tokens.textPrimaryColor)
                .accessibilityAddTraits(.isHeader)

            FreshDeckUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 10) {
                ForEach(presets) { preset in
                    paletteTile(for: preset)
                }
            }
        }
    }

    private func paletteTile(for preset: PalettePreset) -> some View {
        let tileTokens = preset.tokens(for: selection.themeMode)
        let isSelected = selection.palette == preset
        return Button {
            deckState.selectPalette(preset, adoptDefaultTheme: false)
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    HStack(spacing: 3) {
                        Circle()
                            .fill(tileTokens.canvasColor)
                            .frame(width: 12, height: 12)
                            .overlay(Circle().strokeBorder(tileTokens.hairlineColor, lineWidth: 1))
                        Circle()
                            .fill(tileTokens.accentColor)
                            .frame(width: 12, height: 12)
                        Circle()
                            .fill(tileTokens.textPrimaryColor)
                            .frame(width: 12, height: 12)
                    }
                    .accessibilityHidden(true)

                    Spacer(minLength: 4)

                    if preset.requiresAaa {
                        Text("AAA")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(tileTokens.onAccentColor)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 2)
                            .background(tileTokens.accentColor)
                            .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
                    }
                }

                Text(preset.displayName)
                    .font(.caption.weight(.bold))
                    .foregroundStyle(tileTokens.textPrimaryColor)
                    .fixedSize(horizontal: false, vertical: true)

                Text(preset.tagline)
                    .font(.caption2)
                    .foregroundStyle(tileTokens.textSecondaryColor)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(10)
            .frame(maxWidth: .infinity, minHeight: 58, alignment: .topLeading)
            .background(tileTokens.panelColor)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(
                        isSelected ? tokens.focusRingColor : tileTokens.hairlineColor,
                        lineWidth: isSelected ? 2.5 : 1.0
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "fresh_palette_\(preset.wireId)")
        .accessibilityLabel("Palette \(preset.displayName), \(preset.tagline)")
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }
}

private struct OptionalColorSchemeSyncModifier: ViewModifier {
    let enabled: Bool
    let prefersDarkStatusBarIcons: Bool

    func body(content: Content) -> some View {
        if enabled {
            content.preferredColorScheme(prefersDarkStatusBarIcons ? .light : .dark)
        } else {
            content
        }
    }
}
