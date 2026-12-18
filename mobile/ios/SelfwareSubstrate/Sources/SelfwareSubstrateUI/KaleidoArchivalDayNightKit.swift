import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - 1. Architectural Constants & Neo-Archival Sharp-Edge Invariants

public enum KaleidoArchivalConstants {
    public static let schemaVersion: String = "selfware.kaleido_archival.v1"

    /// Razor-mitered `0pt` folio plate corners (zero rounded cards).
    public static let plateCornerRadiusPt: Int = 0

    /// Micro-chamfered `2pt` letterpress stamp/button corners (zero rounded pills).
    public static let stampCornerRadiusPt: Int = 2

    /// Hard upper bound across every shape in the Kaleido Day/Night kit (`<= 2pt`).
    public static let maxAllowedCornerRadiusPt: Int = 2

    /// Sharp `1pt` outer architectural frame stroke.
    public static let frameBorderWidthPt: Int = 1

    /// Hard zero-blur `2pt` offset letterpress / intaglio shadow.
    public static let letterpressShadowOffsetPt: Int = 2

    /// Engraver corner registration tick arm length in points.
    public static let registrationTickLengthPt: CGFloat = 7.0

    /// Strict WCAG 2.1 AAA contrast threshold enforced on all text & stamp labels.
    public static let minWcagAaaContrast: Double = 7.0

    /// WCAG 2.1 SC 1.4.11 non-text UI border & graphical object threshold.
    public static let minNonTextBorderContrast: Double = 3.0

    /// Minimum Day <-> Night canvas relative luminance delta (`|L_day - L_night| >= 0.72`).
    public static let minDayNightLuminanceDelta: Double = 0.72

    /// Responsive 2-column Folio Spread width threshold (`>= 600pt`).
    public static let tabletFolioSpreadBreakpointPt: CGFloat = 600.0

    /// Strict zero-cloud-egress invariant (`0 B`).
    public static let cloudEgressBytes: Int64 = 0

    // Canonical accessibility identifiers shared 1:1 with Android Compose testTags
    public static let idStudioSheet: String = "kaleido_day_night_studio_sheet"
    public static let idStudioScrollView: String = "kaleido_day_night_scroll_view"
    public static let idCloseButton: String = "kaleido_close_button"
    public static let idModeDayBtn: String = "kaleido_mode_day_btn"
    public static let idModeNightBtn: String = "kaleido_mode_night_btn"
    public static let idSubPlateFlorentineBtn: String = "kaleido_subplate_florentine_btn"
    public static let idSubPlateObservatoryBtn: String = "kaleido_subplate_observatory_btn"
    public static let idFolioEnablementCard: String = "kaleido_folio_enablement_card"
    public static let idFolioChronometerCard: String = "kaleido_folio_chronometer_card"
    public static let idWcagProofCard: String = "kaleido_wcag_proof_card"
    public static let idVerifyLedgerBtn: String = "kaleido_verify_ledger_btn"
    public static let idChronometerStepBtn: String = "kaleido_chronometer_step_btn"
    public static let idApplyEditionBtn: String = "kaleido_apply_edition_btn"
    public static let idRestoreOledDarkBtn: String = "kaleido_restore_oled_dark_btn"

    /// Persistent `UserDefaults` keys and `NotificationCenter` broadcast for global theme palette selection.
    public static let globalThemePaletteDefaultsKey: String = "selfware.globalThemePalette"
    public static let globalThemeSubPlateDefaultsKey: String = "selfware.globalThemeSubPlate"
    public static let globalThemeDidChangeNotification: Notification.Name =
        Notification.Name("selfware.globalThemePaletteDidChange")
}

// MARK: - 1B. Global Theme Palette Contract & Persistence (`oled_dark`, `kaleido_day`, `nocturne_night`)

/// App-wide persisted theme palette governing color scheme and root canvas tint across launches.
public enum SelfwareGlobalThemePalette: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case oledDark = "oled_dark"
    case kaleidoDay = "kaleido_day"
    case nocturneNight = "nocturne_night"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .oledDark:
            return "OLED Dark"
        case .kaleidoDay:
            return "Kaleido Archival Day"
        case .nocturneNight:
            return "Nocturne Intaglio Night"
        }
    }

    public var shortLabel: String {
        switch self {
        case .oledDark:
            return "OLED"
        case .kaleidoDay:
            return "Kaleido Day"
        case .nocturneNight:
            return "Nocturne"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .oledDark:
            return "moon.fill"
        case .kaleidoDay:
            return "sun.max.fill"
        case .nocturneNight:
            return "moon.stars.fill"
        }
    }

    public var preferredColorScheme: ColorScheme {
        switch self {
        case .kaleidoDay:
            return .light
        case .oledDark, .nocturneNight:
            return .dark
        }
    }

    public var shellCanvasHex: String {
        switch self {
        case .oledDark:
            return SelfwarePalette.darkCanvasHex.hex
        case .kaleidoDay:
            return KaleidoPaletteTokens.resolve(mode: .archivalDay).canvasHex
        case .nocturneNight:
            return KaleidoPaletteTokens.resolve(mode: .nocturneNight).canvasHex
        }
    }

    public var shellCanvasColor: Color {
        switch self {
        case .oledDark:
            return SelfwarePalette.canvas
        case .kaleidoDay:
            return KaleidoPaletteTokens.resolve(mode: .archivalDay).canvasColor
        case .nocturneNight:
            return KaleidoPaletteTokens.resolve(mode: .nocturneNight).canvasColor
        }
    }

    public var kaleidoEditionMode: KaleidoEditionMode? {
        switch self {
        case .oledDark:
            return nil
        case .kaleidoDay:
            return .archivalDay
        case .nocturneNight:
            return .nocturneNight
        }
    }

    public static func from(editionMode: KaleidoEditionMode) -> SelfwareGlobalThemePalette {
        switch editionMode {
        case .archivalDay:
            return .kaleidoDay
        case .nocturneNight:
            return .nocturneNight
        }
    }

    public static func parse(_ raw: String?) -> SelfwareGlobalThemePalette {
        guard let raw else { return .oledDark }
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
        switch normalized {
        case "kaleido_day", "archival_day", "day", "light":
            return .kaleidoDay
        case "nocturne_night", "kaleido_night", "nocturne", "night":
            return .nocturneNight
        case "oled_dark", "oled", "dark":
            return .oledDark
        default:
            return .oledDark
        }
    }
}

/// Centralized `UserDefaults.standard` + `NotificationCenter` persistence store for global theme polarity.
public enum KaleidoGlobalThemePersistence {
    public static let paletteDefaultsKey: String = KaleidoArchivalConstants.globalThemePaletteDefaultsKey
    public static let subPlateDefaultsKey: String = KaleidoArchivalConstants.globalThemeSubPlateDefaultsKey
    public static let didChangeNotification: Notification.Name =
        KaleidoArchivalConstants.globalThemeDidChangeNotification

    public static func currentPalette(defaults: UserDefaults = .standard) -> SelfwareGlobalThemePalette {
        SelfwareGlobalThemePalette.parse(defaults.string(forKey: paletteDefaultsKey))
    }

    public static func currentSubPlate(defaults: UserDefaults = .standard) -> KaleidoAccentSubPlate {
        KaleidoAccentSubPlate.parse(defaults.string(forKey: subPlateDefaultsKey)) ?? .florentineLetterpress
    }

    public static func resolvedEditionMode(
        fallback: KaleidoEditionMode = .archivalDay,
        defaults: UserDefaults = .standard
    ) -> KaleidoEditionMode {
        currentPalette(defaults: defaults).kaleidoEditionMode ?? fallback
    }

    @discardableResult
    public static func persistPalette(
        _ palette: SelfwareGlobalThemePalette,
        subPlate: KaleidoAccentSubPlate? = nil,
        defaults: UserDefaults = .standard
    ) -> SelfwareGlobalThemePalette {
        defaults.set(palette.rawValue, forKey: paletteDefaultsKey)
        if let subPlate {
            defaults.set(subPlate.rawValue, forKey: subPlateDefaultsKey)
        }
        NotificationCenter.default.post(
            name: didChangeNotification,
            object: nil,
            userInfo: ["palette": palette.rawValue]
        )
        return palette
    }

    @discardableResult
    public static func persistEditionMode(
        _ mode: KaleidoEditionMode,
        subPlate: KaleidoAccentSubPlate? = nil,
        defaults: UserDefaults = .standard
    ) -> SelfwareGlobalThemePalette {
        persistPalette(
            SelfwareGlobalThemePalette.from(editionMode: mode),
            subPlate: subPlate,
            defaults: defaults
        )
    }

    @discardableResult
    public static func persistSelection(
        _ selection: KaleidoStudioSelection,
        defaults: UserDefaults = .standard
    ) -> SelfwareGlobalThemePalette {
        persistEditionMode(selection.mode, subPlate: selection.subPlate, defaults: defaults)
    }

    public static func persistSubPlate(
        _ subPlate: KaleidoAccentSubPlate,
        defaults: UserDefaults = .standard
    ) {
        defaults.set(subPlate.rawValue, forKey: subPlateDefaultsKey)
        NotificationCenter.default.post(
            name: didChangeNotification,
            object: nil,
            userInfo: ["subPlate": subPlate.rawValue]
        )
    }
}

// MARK: - 2. Primary Day / Night Edition Mode & Switchable Sub-Plates

/// Primary 1-tap Neo-Archival Color E-Ink polarity editions shared bit-for-bit with Android.
public enum KaleidoEditionMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case archivalDay = "archival_day"
    case nocturneNight = "nocturne_night"

    // Upper-snake static aliases for cross-platform call-site ergonomics
    public static let ARCHIVAL_DAY: KaleidoEditionMode = .archivalDay
    public static let NOCTURNE_NIGHT: KaleidoEditionMode = .nocturneNight

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .archivalDay: return "Kaleido Archival Day"
        case .nocturneNight: return "Nocturne Intaglio Night"
        }
    }

    public var shortLabel: String {
        switch self {
        case .archivalDay: return "Archival Day"
        case .nocturneNight: return "Nocturne Night"
        }
    }

    public var plateCode: String {
        switch self {
        case .archivalDay: return "FOLIO I · DAY"
        case .nocturneNight: return "FOLIO II · NIGHT"
        }
    }

    public var editorialTagline: String {
        switch self {
        case .archivalDay:
            return "Cotton-vellum #F4EFE4 · Iron-gall ink #161513 · Venetian wax & letterpress"
        case .nocturneNight:
            return "Lampblack #101210 · Bone-vellum #ECE6D8 · Etched brass & horological lumen"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .archivalDay: return "sun.max.fill"
        case .nocturneNight: return "moon.stars.fill"
        }
    }

    public var isNight: Bool {
        self == .nocturneNight
    }

    /// Dark OS status-bar icons on Cotton-Vellum Day (`true`); light icons on Lampblack Night (`false`).
    public var prefersDarkStatusBarIcons: Bool {
        self == .archivalDay
    }

    public func toggled() -> KaleidoEditionMode {
        self == .archivalDay ? .nocturneNight : .archivalDay
    }

    public static func parse(_ raw: String?) -> KaleidoEditionMode? {
        guard let raw else { return nil }
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
        guard !normalized.isEmpty else { return nil }
        switch normalized {
        case "archival_day", "day", "kaleido_day", "light":
            return .archivalDay
        case "nocturne_night", "night", "kaleido_night", "nocturne", "dark":
            return .nocturneNight
        default:
            return nil
        }
    }
}

/// Two switchable Neo-Archival accent sub-plates layered onto the primary Day / Night toggle.
public enum KaleidoAccentSubPlate: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case florentineLetterpress = "florentine_letterpress"
    case horologicalObservatory = "horological_observatory"

    public static let FLORENTINE_LETTERPRESS: KaleidoAccentSubPlate = .florentineLetterpress
    public static let HOROLOGICAL_OBSERVATORY: KaleidoAccentSubPlate = .horologicalObservatory

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .florentineLetterpress: return "Florentine Letterpress"
        case .horologicalObservatory: return "Horological Observatory"
        }
    }

    public var shortLabel: String {
        switch self {
        case .florentineLetterpress: return "Florentine"
        case .horologicalObservatory: return "Observatory"
        }
    }

    public var subtitle: String {
        switch self {
        case .florentineLetterpress:
            return "Cinnabar Wax Seal · Prussian Cobalt · Lead-Type Double Rules"
        case .horologicalObservatory:
            return "Engraved Compass Bezel · Verdigris Patina · Brass Vernier"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .florentineLetterpress: return "book.closed.fill"
        case .horologicalObservatory: return "clock.fill"
        }
    }

    public static func parse(_ raw: String?) -> KaleidoAccentSubPlate? {
        guard let raw else { return nil }
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
        guard !normalized.isEmpty else { return nil }
        switch normalized {
        case "florentine_letterpress", "florentine", "letterpress":
            return .florentineLetterpress
        case "horological_observatory", "horological", "observatory", "chronometer":
            return .horologicalObservatory
        default:
            return nil
        }
    }
}

// MARK: - 3. Deterministic WCAG 2.1 Color Algebra & Cross-Platform SHA-256 Digest

public struct KaleidoRgb: Equatable, Hashable, Sendable {
    public let r: Double
    public let g: Double
    public let b: Double

    public init(r: Double, g: Double, b: Double) {
        self.r = r
        self.g = g
        self.b = b
    }
}

public enum KaleidoColorMath {
    /// Strictly parses `#RRGGBB` into normalized `[0, 1]` sRGB channels.
    public static func parseHexRgb(_ hex: String) -> KaleidoRgb? {
        let trimmed = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        let clean = trimmed.hasPrefix("#") ? String(trimmed.dropFirst()) : trimmed
        guard clean.count == 6, let value = UInt32(clean, radix: 16) else {
            return nil
        }
        let r = Double((value >> 16) & 0xFF) / 255.0
        let g = Double((value >> 8) & 0xFF) / 255.0
        let b = Double(value & 0xFF) / 255.0
        return KaleidoRgb(r: r, g: g, b: b)
    }

    public static func swiftUIColor(_ hex: String) -> Color {
        guard let rgb = parseHexRgb(hex) else {
            return Color(red: 0.957, green: 0.937, blue: 0.894)
        }
        return Color(red: rgb.r, green: rgb.g, blue: rgb.b)
    }

    private static func linearizeChannel(_ c: Double) -> Double {
        c <= 0.03928 ? (c / 12.92) : pow((c + 0.055) / 1.055, 2.4)
    }

    /// Exact WCAG 2.1 relative luminance (`0.0` = pure black ... `1.0` = pure white).
    public static func relativeLuminance(_ hex: String) -> Double {
        guard let rgb = parseHexRgb(hex) else { return 0.0 }
        return 0.2126 * linearizeChannel(rgb.r)
            + 0.7152 * linearizeChannel(rgb.g)
            + 0.0722 * linearizeChannel(rgb.b)
    }

    /// Exact WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05)` in `[1.0, 21.0]`.
    public static func wcagContrastRatio(foregroundHex: String, backgroundHex: String) -> Double {
        let l1 = relativeLuminance(foregroundHex)
        let l2 = relativeLuminance(backgroundHex)
        let lighter = max(l1, l2)
        let darker = min(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }

    /// Absolute relative-luminance delta between two hex surfaces (`0.0`..`1.0`).
    public static func luminanceDelta(_ hexA: String, _ hexB: String) -> Double {
        abs(relativeLuminance(hexA) - relativeLuminance(hexB))
    }

    /// Measured Day-to-Night canvas luminance delta (`|#F4EFE4 - #101210| ≈ 0.8599 >= 0.72`).
    public static var dayNightCanvasLuminanceDelta: Double {
        luminanceDelta(
            KaleidoPaletteTokens.resolve(mode: .archivalDay).canvasHex,
            KaleidoPaletteTokens.resolve(mode: .nocturneNight).canvasHex
        )
    }

    /// Measured Day-to-Night folio plate luminance delta (`|#FAF7F0 - #171A17| ≈ 0.9215 >= 0.72`).
    public static var dayNightPlateLuminanceDelta: Double {
        luminanceDelta(
            KaleidoPaletteTokens.resolve(mode: .archivalDay).plateHex,
            KaleidoPaletteTokens.resolve(mode: .nocturneNight).plateHex
        )
    }

    /// Canonical pipe-delimited token payload shared bit-for-bit with Android `KaleidoColorMath`.
    public static let canonicalTokenCatalogPayload: String = {
        var lines: [String] = [
            "\(KaleidoArchivalConstants.schemaVersion)|plate_r=\(KaleidoArchivalConstants.plateCornerRadiusPt)|stamp_r=\(KaleidoArchivalConstants.stampCornerRadiusPt)|frame_w=\(KaleidoArchivalConstants.frameBorderWidthPt)|shadow_off=\(KaleidoArchivalConstants.letterpressShadowOffsetPt)"
        ]
        for mode in KaleidoEditionMode.allCases {
            for sub in KaleidoAccentSubPlate.allCases {
                let t = KaleidoPaletteTokens.resolve(mode: mode, subPlate: sub)
                let fields = [
                    "K",
                    mode.wireId,
                    sub.wireId,
                    t.canvasHex,
                    t.plateHex,
                    t.wellHex,
                    t.primaryInkHex,
                    t.secondaryInkHex,
                    t.frameHex,
                    t.shadowHex,
                    t.foxSealHex,
                    t.foxSealReliefHex,
                    t.cobaltOrUltramarineHex,
                    t.verdigrisOrCeladonHex,
                    t.brassOrLumenGoldHex,
                    t.activeStampFillHex,
                    t.onActiveStampHex,
                    t.accentInkHex,
                    t.verifiedInkHex,
                    t.chronometerInkHex,
                ]
                lines.append(fields.joined(separator: "|"))
            }
        }
        return lines.joined(separator: "\n")
    }()

    /// 64-char lowercase SHA-256 hex digest of `canonicalTokenCatalogPayload`.
    public static let catalogSha256Hex: String = {
        let digest = SHA256.hash(data: Data(canonicalTokenCatalogPayload.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }()

    public static var catalogSha256Short: String {
        String(catalogSha256Hex.prefix(12))
    }
}

// MARK: - 4. Kaleido Archival Day & Nocturne Intaglio Night Token Set

public struct KaleidoPaletteTokens: Equatable, Hashable, Sendable {
    public let mode: KaleidoEditionMode
    public let subPlate: KaleidoAccentSubPlate
    public let canvasHex: String
    public let plateHex: String
    public let wellHex: String
    public let primaryInkHex: String
    public let secondaryInkHex: String
    public let frameHex: String
    public let shadowHex: String
    public let foxSealHex: String
    public let foxSealReliefHex: String
    public let cobaltOrUltramarineHex: String
    public let verdigrisOrCeladonHex: String
    public let brassOrLumenGoldHex: String
    public let activeStampFillHex: String
    public let onActiveStampHex: String
    public let accentInkHex: String
    public let verifiedInkHex: String
    public let chronometerInkHex: String
    public let plateCornerRadiusPt: Int
    public let stampCornerRadiusPt: Int
    public let frameBorderWidthPt: Int
    public let shadowOffsetPt: Int

    public init(
        mode: KaleidoEditionMode,
        subPlate: KaleidoAccentSubPlate,
        canvasHex: String,
        plateHex: String,
        wellHex: String,
        primaryInkHex: String,
        secondaryInkHex: String,
        frameHex: String,
        shadowHex: String,
        foxSealHex: String,
        foxSealReliefHex: String,
        cobaltOrUltramarineHex: String,
        verdigrisOrCeladonHex: String,
        brassOrLumenGoldHex: String,
        activeStampFillHex: String,
        onActiveStampHex: String,
        accentInkHex: String,
        verifiedInkHex: String,
        chronometerInkHex: String,
        plateCornerRadiusPt: Int = KaleidoArchivalConstants.plateCornerRadiusPt,
        stampCornerRadiusPt: Int = KaleidoArchivalConstants.stampCornerRadiusPt,
        frameBorderWidthPt: Int = KaleidoArchivalConstants.frameBorderWidthPt,
        shadowOffsetPt: Int = KaleidoArchivalConstants.letterpressShadowOffsetPt
    ) {
        self.mode = mode
        self.subPlate = subPlate
        self.canvasHex = canvasHex
        self.plateHex = plateHex
        self.wellHex = wellHex
        self.primaryInkHex = primaryInkHex
        self.secondaryInkHex = secondaryInkHex
        self.frameHex = frameHex
        self.shadowHex = shadowHex
        self.foxSealHex = foxSealHex
        self.foxSealReliefHex = foxSealReliefHex
        self.cobaltOrUltramarineHex = cobaltOrUltramarineHex
        self.verdigrisOrCeladonHex = verdigrisOrCeladonHex
        self.brassOrLumenGoldHex = brassOrLumenGoldHex
        self.activeStampFillHex = activeStampFillHex
        self.onActiveStampHex = onActiveStampHex
        self.accentInkHex = accentInkHex
        self.verifiedInkHex = verifiedInkHex
        self.chronometerInkHex = chronometerInkHex
        self.plateCornerRadiusPt = plateCornerRadiusPt
        self.stampCornerRadiusPt = stampCornerRadiusPt
        self.frameBorderWidthPt = frameBorderWidthPt
        self.shadowOffsetPt = shadowOffsetPt
    }

    public var allHexTokens: [String] {
        [
            canvasHex,
            plateHex,
            wellHex,
            primaryInkHex,
            secondaryInkHex,
            frameHex,
            shadowHex,
            foxSealHex,
            foxSealReliefHex,
            cobaltOrUltramarineHex,
            verdigrisOrCeladonHex,
            brassOrLumenGoldHex,
            activeStampFillHex,
            onActiveStampHex,
            accentInkHex,
            verifiedInkHex,
            chronometerInkHex,
        ]
    }

    public var canvasColor: Color { KaleidoColorMath.swiftUIColor(canvasHex) }
    public var plateColor: Color { KaleidoColorMath.swiftUIColor(plateHex) }
    public var wellColor: Color { KaleidoColorMath.swiftUIColor(wellHex) }
    public var primaryInkColor: Color { KaleidoColorMath.swiftUIColor(primaryInkHex) }
    public var secondaryInkColor: Color { KaleidoColorMath.swiftUIColor(secondaryInkHex) }
    public var frameColor: Color { KaleidoColorMath.swiftUIColor(frameHex) }
    public var shadowColor: Color { KaleidoColorMath.swiftUIColor(shadowHex) }
    public var foxSealColor: Color { KaleidoColorMath.swiftUIColor(foxSealHex) }
    public var foxSealReliefColor: Color { KaleidoColorMath.swiftUIColor(foxSealReliefHex) }
    public var cobaltOrUltramarineColor: Color { KaleidoColorMath.swiftUIColor(cobaltOrUltramarineHex) }
    public var verdigrisOrCeladonColor: Color { KaleidoColorMath.swiftUIColor(verdigrisOrCeladonHex) }
    public var brassOrLumenGoldColor: Color { KaleidoColorMath.swiftUIColor(brassOrLumenGoldHex) }
    public var activeStampFillColor: Color { KaleidoColorMath.swiftUIColor(activeStampFillHex) }
    public var onActiveStampColor: Color { KaleidoColorMath.swiftUIColor(onActiveStampHex) }
    public var accentInkColor: Color { KaleidoColorMath.swiftUIColor(accentInkHex) }
    public var verifiedInkColor: Color { KaleidoColorMath.swiftUIColor(verifiedInkHex) }
    public var chronometerInkColor: Color { KaleidoColorMath.swiftUIColor(chronometerInkHex) }

    public var prefersDarkStatusBarIcons: Bool {
        KaleidoColorMath.relativeLuminance(canvasHex) > 0.179
    }

    public var canvasRelativeLuminance: Double {
        KaleidoColorMath.relativeLuminance(canvasHex)
    }

    public var plateRelativeLuminance: Double {
        KaleidoColorMath.relativeLuminance(plateHex)
    }

    public var primaryOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: primaryInkHex, backgroundHex: plateHex)
    }

    public var primaryOnCanvasContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: primaryInkHex, backgroundHex: canvasHex)
    }

    public var secondaryOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: secondaryInkHex, backgroundHex: plateHex)
    }

    public var secondaryOnCanvasContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: secondaryInkHex, backgroundHex: canvasHex)
    }

    public var activeStampContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: onActiveStampHex, backgroundHex: activeStampFillHex)
    }

    public var accentOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: accentInkHex, backgroundHex: plateHex)
    }

    public var verifiedOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: verifiedInkHex, backgroundHex: plateHex)
    }

    public var chronometerOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: chronometerInkHex, backgroundHex: plateHex)
    }

    public var frameOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: frameHex, backgroundHex: plateHex)
    }

    /// Worst-case contrast ratio across all text & interactive stamp foregrounds (`>= 7.0:1` WCAG AAA).
    public var minimumTextContrastRatio: Double {
        let checks = [
            primaryOnPlateContrast,
            primaryOnCanvasContrast,
            KaleidoColorMath.wcagContrastRatio(foregroundHex: primaryInkHex, backgroundHex: wellHex),
            secondaryOnPlateContrast,
            secondaryOnCanvasContrast,
            KaleidoColorMath.wcagContrastRatio(foregroundHex: secondaryInkHex, backgroundHex: wellHex),
            activeStampContrast,
            accentOnPlateContrast,
            verifiedOnPlateContrast,
            chronometerOnPlateContrast,
        ]
        return checks.min() ?? 1.0
    }

    public var isWcagAaaCompliant: Bool {
        minimumTextContrastRatio >= KaleidoArchivalConstants.minWcagAaaContrast
            && frameOnPlateContrast >= KaleidoArchivalConstants.minNonTextBorderContrast
            && plateCornerRadiusPt <= KaleidoArchivalConstants.maxAllowedCornerRadiusPt
            && stampCornerRadiusPt <= KaleidoArchivalConstants.maxAllowedCornerRadiusPt
    }

    public static func resolve(
        mode: KaleidoEditionMode,
        subPlate: KaleidoAccentSubPlate = .florentineLetterpress
    ) -> KaleidoPaletteTokens {
        switch mode {
        case .archivalDay:
            let isFlorentine = subPlate == .florentineLetterpress
            return KaleidoPaletteTokens(
                mode: mode,
                subPlate: subPlate,
                canvasHex: "#F4EFE4",
                plateHex: "#FAF7F0",
                wellHex: "#EFE9DC",
                primaryInkHex: "#161513",
                secondaryInkHex: "#3D3932",
                frameHex: "#1B1917",
                shadowHex: "#1B1917",
                foxSealHex: "#A62B22",
                foxSealReliefHex: "#FFFFFF",
                cobaltOrUltramarineHex: "#19445C",
                verdigrisOrCeladonHex: "#1E5647",
                brassOrLumenGoldHex: "#6E4B11",
                activeStampFillHex: isFlorentine ? "#19445C" : "#1E5647",
                onActiveStampHex: "#FAF7F0",
                accentInkHex: isFlorentine ? "#19445C" : "#6E4B11",
                verifiedInkHex: "#1E5647",
                chronometerInkHex: isFlorentine ? "#6E4B11" : "#19445C"
            )

        case .nocturneNight:
            let isFlorentine = subPlate == .florentineLetterpress
            return KaleidoPaletteTokens(
                mode: mode,
                subPlate: subPlate,
                canvasHex: "#101210",
                plateHex: "#171A17",
                wellHex: "#121512",
                primaryInkHex: "#ECE6D8",
                secondaryInkHex: "#BDB5A2",
                frameHex: "#7A6C4D",
                shadowHex: "#070807",
                foxSealHex: "#E06D58",
                foxSealReliefHex: "#070807",
                cobaltOrUltramarineHex: "#85B2D6",
                verdigrisOrCeladonHex: "#72BEAA",
                brassOrLumenGoldHex: "#DFB45A",
                activeStampFillHex: isFlorentine ? "#DFB45A" : "#85B2D6",
                onActiveStampHex: "#101210",
                accentInkHex: isFlorentine ? "#DFB45A" : "#85B2D6",
                verifiedInkHex: "#72BEAA",
                chronometerInkHex: isFlorentine ? "#85B2D6" : "#DFB45A"
            )
        }
    }
}

// MARK: - 5. Responsive Folio Spread Resolver & Engraved Octagonal Fox Seal Geometry

public enum KaleidoFolioLayoutResolver {
    /// Resolves 2-column Folio Spread on iPadOS (`horizontalSizeClass == .regular`, or `>= 600pt` when
    /// size class is unspecified on macOS) and crisp 1-column Folio on `360pt`/`375pt` phones
    /// (`.compact` size class or `< 600pt`) and AX Dynamic Type on `< 840pt`.
    public static func resolveFolioColumns(
        widthPt: CGFloat,
        isRegularHorizontalClass: Bool? = nil,
        isAccessibilityType: Bool = false
    ) -> Int {
        guard widthPt.isFinite, widthPt > 0 else { return 1 }
        if isRegularHorizontalClass == false {
            return 1
        }
        if isAccessibilityType && widthPt < 840.0 {
            return 1
        }
        if let isRegularHorizontalClass, isRegularHorizontalClass {
            return widthPt >= 500.0 ? 2 : 1
        }
        return widthPt >= KaleidoArchivalConstants.tabletFolioSpreadBreakpointPt ? 2 : 1
    }

    public static func isTwoColumnFolioSpread(
        widthPt: CGFloat,
        isRegularHorizontalClass: Bool? = nil,
        isAccessibilityType: Bool = false
    ) -> Bool {
        resolveFolioColumns(
            widthPt: widthPt,
            isRegularHorizontalClass: isRegularHorizontalClass,
            isAccessibilityType: isAccessibilityType
        ) >= 2
    }
}

public struct KaleidoNormalizedPoint: Equatable, Hashable, Sendable {
    public let x: Double
    public let y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

/// Deterministic sharp-edged octagonal Fox Seal crest & horological bezel geometry (1:1 with Android).
public enum KaleidoOctagonalCrestGeometry {
    public static let octagonVerticesCount: Int = 8
    public static let chronometerTotalTicks: Int = 60
    public static let chronometerHourTicks: Int = 12
    public static let chronometerCardinalTicks: Int = 4

    public static func octagonVertices(radius: Double = 0.46) -> [KaleidoNormalizedPoint] {
        let r = min(0.5, max(0.1, radius))
        return (0..<octagonVerticesCount).map { idx in
            let theta = (Double.pi / 8.0) + Double(idx) * (2.0 * Double.pi / Double(octagonVerticesCount))
            return KaleidoNormalizedPoint(
                x: 0.5 + r * cos(theta),
                y: 0.5 + r * sin(theta)
            )
        }
    }

    public static let foxReliefPolygon: [KaleidoNormalizedPoint] = [
        KaleidoNormalizedPoint(x: 0.50, y: 0.75),
        KaleidoNormalizedPoint(x: 0.35, y: 0.58),
        KaleidoNormalizedPoint(x: 0.28, y: 0.45),
        KaleidoNormalizedPoint(x: 0.31, y: 0.26),
        KaleidoNormalizedPoint(x: 0.43, y: 0.37),
        KaleidoNormalizedPoint(x: 0.50, y: 0.35),
        KaleidoNormalizedPoint(x: 0.57, y: 0.37),
        KaleidoNormalizedPoint(x: 0.69, y: 0.26),
        KaleidoNormalizedPoint(x: 0.72, y: 0.45),
        KaleidoNormalizedPoint(x: 0.65, y: 0.58),
    ]
}

// MARK: - 6. Pure-Value Folio Ledger, Horological Chronometer & WCAG Proof Models

public struct KaleidoEnablementEntry: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let endpointToken: String
    public let roleTitle: String
    public let statusStamp: String
    public let isFailClosedDeny: Bool

    public init(
        id: String,
        endpointToken: String,
        roleTitle: String,
        statusStamp: String,
        isFailClosedDeny: Bool
    ) {
        self.id = id
        self.endpointToken = endpointToken
        self.roleTitle = roleTitle
        self.statusStamp = statusStamp
        self.isFailClosedDeny = isFailClosedDeny
    }

    public static let canonicalLocalStackLedger: [KaleidoEnablementEntry] = [
        KaleidoEnablementEntry(
            id: "rust_substrate",
            endpointToken: "127.0.0.1:8787 RUST",
            roleTitle: "Rust Core Substrate FFI & Local Loopback",
            statusStamp: "LOOPBACK VERIFIED",
            isFailClosedDeny: false
        ),
        KaleidoEnablementEntry(
            id: "ollama_local",
            endpointToken: "127.0.0.1:11434 OLLAMA",
            roleTitle: "Local FunctionGemma / GGUF Inference Pool",
            statusStamp: "LOCAL PINNED",
            isFailClosedDeny: false
        ),
        KaleidoEnablementEntry(
            id: "openrouter_zdr",
            endpointToken: "OPENROUTER ZDR [DENY]",
            roleTitle: "Zero-Data-Retention Remote Cloud Airlock",
            statusStamp: "EGRESS BLOCKED · 0 B",
            isFailClosedDeny: true
        ),
        KaleidoEnablementEntry(
            id: "kv_4bit_locked",
            endpointToken: "4-BIT KV LOCKED",
            roleTitle: "4-Bit GSQ KV Cache Residency & Page Alignment",
            statusStamp: "4-BIT LOCKED",
            isFailClosedDeny: false
        ),
    ]
}

public struct KaleidoChronometerReading: Equatable, Hashable, Sendable {
    public let azimuthDegrees: Int
    public let cardinalDirection: String
    public let barometricHpa: Double
    public let beatSequence: Int
    public let plateLuminance: Double

    public var formattedBearing: String {
        let norm = ((azimuthDegrees % 360) + 360) % 360
        return String(format: "%03d° %@", norm, cardinalDirection)
    }

    public var formattedPressure: String {
        String(format: "%.1f hPa", barometricHpa)
    }

    public var formattedBeat: String {
        String(format: "BEAT #%02d", beatSequence)
    }

    public var formattedLuminance: String {
        String(format: "L=%.3f", plateLuminance)
    }

    public static func cardinalForAzimuth(_ deg: Int) -> String {
        let norm = ((deg % 360) + 360) % 360
        switch norm {
        case 0..<23, 338..<360: return "N"
        case 23..<68: return "NE"
        case 68..<113: return "E"
        case 113..<158: return "SE"
        case 158..<203: return "S"
        case 203..<248: return "SW"
        case 248..<293: return "W"
        default: return "NW"
        }
    }
}

public struct KaleidoWcagProofRow: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let tokenPairLabel: String
    public let foregroundHex: String
    public let backgroundHex: String
    public let measuredRatio: Double
    public let passesAaa: Bool

    public var formattedRatio: String {
        String(format: "%.1f:1", measuredRatio)
    }

    public var verdictStamp: String {
        passesAaa ? "AAA PASS" : "CHECK"
    }
}

public struct KaleidoStudioSelection: Equatable, Hashable, Codable, Sendable {
    public let mode: KaleidoEditionMode
    public let subPlate: KaleidoAccentSubPlate

    public init(
        mode: KaleidoEditionMode = .archivalDay,
        subPlate: KaleidoAccentSubPlate = .florentineLetterpress
    ) {
        self.mode = mode
        self.subPlate = subPlate
    }

    public var tokens: KaleidoPaletteTokens {
        KaleidoPaletteTokens.resolve(mode: mode, subPlate: subPlate)
    }

    public var wireSignature: String {
        "edition=\(mode.wireId) subplate=\(subPlate.wireId)"
    }
}

public struct KaleidoStudioState: Equatable, Sendable {
    public private(set) var mode: KaleidoEditionMode
    public private(set) var subPlate: KaleidoAccentSubPlate
    public private(set) var azimuthDegrees: Int
    public private(set) var beatSequence: Int
    public private(set) var ledgerVerificationCount: Int
    public private(set) var appliedSelection: KaleidoStudioSelection
    public private(set) var cloudEgressBytes: Int64

    public init(
        mode: KaleidoEditionMode = .archivalDay,
        subPlate: KaleidoAccentSubPlate = .florentineLetterpress,
        azimuthDegrees: Int = 45,
        beatSequence: Int = 1,
        ledgerVerificationCount: Int = 1,
        cloudEgressBytes: Int64 = KaleidoArchivalConstants.cloudEgressBytes
    ) {
        self.mode = mode
        self.subPlate = subPlate
        self.azimuthDegrees = ((azimuthDegrees % 360) + 360) % 360
        self.beatSequence = max(1, beatSequence)
        self.ledgerVerificationCount = max(1, ledgerVerificationCount)
        self.appliedSelection = KaleidoStudioSelection(mode: mode, subPlate: subPlate)
        self.cloudEgressBytes = cloudEgressBytes
    }

    public var selection: KaleidoStudioSelection {
        KaleidoStudioSelection(mode: mode, subPlate: subPlate)
    }

    public var tokens: KaleidoPaletteTokens {
        KaleidoPaletteTokens.resolve(mode: mode, subPlate: subPlate)
    }

    public var isCurrentSelectionApplied: Bool {
        appliedSelection == selection
    }

    public var chronometerReading: KaleidoChronometerReading {
        KaleidoChronometerReading(
            azimuthDegrees: azimuthDegrees,
            cardinalDirection: KaleidoChronometerReading.cardinalForAzimuth(azimuthDegrees),
            barometricHpa: 1013.2,
            beatSequence: beatSequence,
            plateLuminance: tokens.canvasRelativeLuminance
        )
    }

    public var wcagProofRows: [KaleidoWcagProofRow] {
        let t = tokens
        let specs: [(String, String, String, String)] = [
            ("primary_plate", "Primary Ink / Folio Plate", t.primaryInkHex, t.plateHex),
            ("primary_canvas", "Primary Ink / Vellum Canvas", t.primaryInkHex, t.canvasHex),
            ("secondary_plate", "Secondary Ink / Folio Plate", t.secondaryInkHex, t.plateHex),
            ("active_stamp", "Stamp Ink / Active Keycap", t.onActiveStampHex, t.activeStampFillHex),
            ("verified_plate", "Patina Ink / Folio Plate", t.verifiedInkHex, t.plateHex),
            ("chrono_plate", "Horological Ink / Folio Plate", t.chronometerInkHex, t.plateHex),
        ]
        return specs.map { id, label, fg, bg in
            let ratio = KaleidoColorMath.wcagContrastRatio(foregroundHex: fg, backgroundHex: bg)
            return KaleidoWcagProofRow(
                id: id,
                tokenPairLabel: label,
                foregroundHex: fg,
                backgroundHex: bg,
                measuredRatio: ratio,
                passesAaa: ratio >= KaleidoArchivalConstants.minWcagAaaContrast
            )
        }
    }

    public mutating func selectMode(_ nextMode: KaleidoEditionMode) {
        mode = nextMode
    }

    public mutating func toggleDayNight() {
        mode = mode.toggled()
    }

    public mutating func selectSubPlate(_ nextSubPlate: KaleidoAccentSubPlate) {
        subPlate = nextSubPlate
    }

    public mutating func stepChronometer(deltaDegrees: Int = 15) {
        azimuthDegrees = ((azimuthDegrees + deltaDegrees) % 360 + 360) % 360
        beatSequence += 1
    }

    public mutating func verifyLocalEnablementLedger() {
        ledgerVerificationCount += 1
        cloudEgressBytes = 0
    }

    @discardableResult
    public mutating func applyEdition() -> KaleidoStudioSelection {
        let current = selection
        appliedSelection = current
        return current
    }
}

// MARK: - 7. Custom Responsive iOS 16+ / macOS 14+ Layouts (Zero GeometryReader Collapse)

/// Equal-width multi-column grid layout with equalized row heights and zero horizontal bleed.
private struct KaleidoUniformGridLayout: Layout {
    let columns: Int
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let totalWidth = resolvedWidth(proposal)
        guard !subviews.isEmpty else { return CGSize(width: totalWidth, height: 0) }
        let cols = max(1, columns)
        let cellWidth = max(44, (totalWidth - spacing * CGFloat(cols - 1)) / CGFloat(cols))

        var totalHeight: CGFloat = 0
        var idx = 0
        while idx < subviews.count {
            let rowEnd = min(idx + cols, subviews.count)
            var rowHeight: CGFloat = 0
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
        let totalWidth = bounds.width > 0 ? bounds.width : resolvedWidth(proposal)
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

    private func resolvedWidth(_ proposal: ProposedViewSize) -> CGFloat {
        if let w = proposal.width, w.isFinite, w > 0 {
            return w
        }
        return 343
    }
}

/// Responsive 2-column Folio Spread layout on iPadOS (`horizontalSizeClass == .regular` / `>= 600pt`),
/// collapsing seamlessly to a single-column Folio on `360pt`/`375pt` phones and AX Dynamic Type.
private struct KaleidoFolioSpreadLayout: Layout {
    let isRegularHorizontalClass: Bool?
    let isAccessibilityType: Bool
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let totalWidth = resolvedWidth(proposal)
        guard !subviews.isEmpty else { return CGSize(width: totalWidth, height: 0) }
        let useSpread = KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(
            widthPt: totalWidth,
            isRegularHorizontalClass: isRegularHorizontalClass,
            isAccessibilityType: isAccessibilityType
        ) && subviews.count >= 2

        if !useSpread {
            var totalHeight: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                let measured = subview.sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                totalHeight += measured.height
                if idx + 1 < subviews.count {
                    totalHeight += spacing
                }
            }
            return CGSize(width: totalWidth, height: totalHeight)
        }

        let colWidth = max(220, floor((totalWidth - spacing) * 0.5))
        let rightWidth = max(220, totalWidth - spacing - colWidth)
        let leftHeight = subviews[0].sizeThatFits(ProposedViewSize(width: colWidth, height: nil)).height
        let rightHeight = subviews[1].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil)).height
        var totalHeight = max(leftHeight, rightHeight)

        if subviews.count > 2 {
            for idx in 2..<subviews.count {
                totalHeight += spacing + subviews[idx].sizeThatFits(ProposedViewSize(width: totalWidth, height: nil)).height
            }
        }
        return CGSize(width: totalWidth, height: totalHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard !subviews.isEmpty else { return }
        let totalWidth = bounds.width > 0 ? bounds.width : resolvedWidth(proposal)
        let useSpread = KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(
            widthPt: totalWidth,
            isRegularHorizontalClass: isRegularHorizontalClass,
            isAccessibilityType: isAccessibilityType
        ) && subviews.count >= 2

        if !useSpread {
            var y = bounds.minY
            for subview in subviews {
                let measured = subview.sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                subview.place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: measured.height)
                )
                y += measured.height + spacing
            }
            return
        }

        let colWidth = max(220, floor((totalWidth - spacing) * 0.5))
        let rightWidth = max(220, totalWidth - spacing - colWidth)
        let leftMeasured = subviews[0].sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
        let rightMeasured = subviews[1].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))

        subviews[0].place(
            at: CGPoint(x: bounds.minX, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: colWidth, height: leftMeasured.height)
        )
        subviews[1].place(
            at: CGPoint(x: bounds.minX + colWidth + spacing, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: rightWidth, height: rightMeasured.height)
        )

        var y = bounds.minY + max(leftMeasured.height, rightMeasured.height) + spacing
        if subviews.count > 2 {
            for idx in 2..<subviews.count {
                let measured = subviews[idx].sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: measured.height)
                )
                y += measured.height + spacing
            }
        }
    }

    private func resolvedWidth(_ proposal: ProposedViewSize) -> CGFloat {
        if let w = proposal.width, w.isFinite, w > 0 {
            return w
        }
        return 375
    }
}

// MARK: - 8. Sharp-Edge Architectural SwiftUI Primitives (0-2pt Miter, Hard Shadow, Corner Ticks)

/// Sharp-edged archival folio plate (`0pt` corner radius, `1pt` architectural frame, `2pt` hard
/// letterpress/intaglio offset shadow, and 4 engraved L-shaped corner registration ticks).
public struct KaleidoFolioPlateCard<Content: View>: View {
    public let tokens: KaleidoPaletteTokens
    public let padding: CGFloat
    private let content: Content

    public init(
        tokens: KaleidoPaletteTokens,
        padding: CGFloat = 14,
        @ViewBuilder content: () -> Content
    ) {
        self.tokens = tokens
        self.padding = padding
        self.content = content()
    }

    public var body: some View {
        let shadowOffset = CGFloat(tokens.shadowOffsetPt)
        let borderW = CGFloat(tokens.frameBorderWidthPt)

        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background(
                ZStack {
                    Rectangle()
                        .fill(tokens.shadowColor)
                        .offset(x: shadowOffset, y: shadowOffset)
                    Rectangle()
                        .fill(tokens.plateColor)
                    KaleidoCornerRegistrationTicksCanvas(tokens: tokens)
                }
            )
            .overlay(
                Rectangle()
                    .strokeBorder(tokens.frameColor, lineWidth: borderW)
            )
            .padding(.trailing, shadowOffset)
            .padding(.bottom, shadowOffset)
    }
}

private struct KaleidoCornerRegistrationTicksCanvas: View {
    let tokens: KaleidoPaletteTokens

    var body: some View {
        Canvas { context, size in
            let inset: CGFloat = 4
            let arm: CGFloat = KaleidoArchivalConstants.registrationTickLengthPt
            guard size.width > arm * 3, size.height > arm * 3 else { return }

            var path = Path()
            // Top-left
            path.move(to: CGPoint(x: inset, y: inset + arm))
            path.addLine(to: CGPoint(x: inset, y: inset))
            path.addLine(to: CGPoint(x: inset + arm, y: inset))
            // Top-right
            path.move(to: CGPoint(x: size.width - inset - arm, y: inset))
            path.addLine(to: CGPoint(x: size.width - inset, y: inset))
            path.addLine(to: CGPoint(x: size.width - inset, y: inset + arm))
            // Bottom-left
            path.move(to: CGPoint(x: inset, y: size.height - inset - arm))
            path.addLine(to: CGPoint(x: inset, y: size.height - inset))
            path.addLine(to: CGPoint(x: inset + arm, y: size.height - inset))
            // Bottom-right
            path.move(to: CGPoint(x: size.width - inset - arm, y: size.height - inset))
            path.addLine(to: CGPoint(x: size.width - inset, y: size.height - inset))
            path.addLine(to: CGPoint(x: size.width - inset, y: size.height - inset - arm))

            context.stroke(path, with: .color(tokens.brassOrLumenGoldColor), lineWidth: 1.0)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// Architectural double-hairline letterpress rule with centered diamond printers' fleuron.
public struct KaleidoDoubleHairlineRule: View {
    public let tokens: KaleidoPaletteTokens

    public init(tokens: KaleidoPaletteTokens) {
        self.tokens = tokens
    }

    public var body: some View {
        Canvas { context, size in
            let yTop: CGFloat = 2
            let yBottom: CGFloat = 5
            let cx = size.width * 0.5
            let cy = (yTop + yBottom) * 0.5
            let gap: CGFloat = 10

            var rules = Path()
            if size.width > gap * 3 {
                rules.move(to: CGPoint(x: 0, y: yTop))
                rules.addLine(to: CGPoint(x: cx - gap, y: yTop))
                rules.move(to: CGPoint(x: 0, y: yBottom))
                rules.addLine(to: CGPoint(x: cx - gap, y: yBottom))
                rules.move(to: CGPoint(x: cx + gap, y: yTop))
                rules.addLine(to: CGPoint(x: size.width, y: yTop))
                rules.move(to: CGPoint(x: cx + gap, y: yBottom))
                rules.addLine(to: CGPoint(x: size.width, y: yBottom))
            } else {
                rules.move(to: CGPoint(x: 0, y: yTop))
                rules.addLine(to: CGPoint(x: size.width, y: yTop))
                rules.move(to: CGPoint(x: 0, y: yBottom))
                rules.addLine(to: CGPoint(x: size.width, y: yBottom))
            }
            context.stroke(rules, with: .color(tokens.frameColor.opacity(0.55)), lineWidth: 1.0)

            let r: CGFloat = 3.2
            var diamond = Path()
            diamond.move(to: CGPoint(x: cx, y: cy - r))
            diamond.addLine(to: CGPoint(x: cx + r, y: cy))
            diamond.addLine(to: CGPoint(x: cx, y: cy + r))
            diamond.addLine(to: CGPoint(x: cx - r, y: cy))
            diamond.closeSubpath()
            context.fill(diamond, with: .color(tokens.brassOrLumenGoldColor))
        }
        .frame(maxWidth: .infinity)
        .frame(height: 8)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// Engraved sharp-edged octagonal Fox Wax Seal crest (`#A62B22` Day Cinnabar / `#E06D58` Night Ember).
public struct KaleidoOctagonalFoxCrest: View {
    public let tokens: KaleidoPaletteTokens
    public let sizePt: CGFloat

    public init(tokens: KaleidoPaletteTokens, sizePt: CGFloat = 44) {
        self.tokens = tokens
        self.sizePt = sizePt
    }

    public var body: some View {
        let innerRing = tokens.mode.isNight ? tokens.shadowColor : tokens.plateColor
        Canvas { context, size in
            let side = min(size.width, size.height)
            let shadowShift: CGFloat = 1.5

            func octagonPath(radiusRatio: Double, dx: CGFloat = 0, dy: CGFloat = 0) -> Path {
                let pts = KaleidoOctagonalCrestGeometry.octagonVertices(radius: radiusRatio)
                var path = Path()
                for (idx, pt) in pts.enumerated() {
                    let p = CGPoint(x: CGFloat(pt.x) * side + dx, y: CGFloat(pt.y) * side + dy)
                    if idx == 0 { path.move(to: p) } else { path.addLine(to: p) }
                }
                path.closeSubpath()
                return path
            }

            context.fill(octagonPath(radiusRatio: 0.45, dx: shadowShift, dy: shadowShift), with: .color(tokens.shadowColor))
            let outer = octagonPath(radiusRatio: 0.45)
            context.fill(outer, with: .color(tokens.foxSealColor))
            context.stroke(outer, with: .color(tokens.frameColor), lineWidth: 1.4)
            context.stroke(octagonPath(radiusRatio: 0.37), with: .color(innerRing), lineWidth: 1.0)

            var fox = Path()
            for (idx, pt) in KaleidoOctagonalCrestGeometry.foxReliefPolygon.enumerated() {
                let p = CGPoint(x: CGFloat(pt.x) * side, y: CGFloat(pt.y) * side)
                if idx == 0 { fox.move(to: p) } else { fox.addLine(to: p) }
            }
            fox.closeSubpath()
            context.fill(fox, with: .color(tokens.foxSealReliefColor))
        }
        .frame(width: sizePt, height: sizePt)
        .accessibilityLabel("Engraved octagonal Selfware Fox wax seal crest")
    }
}

/// Sharp-edged `2pt` micro-chamfered letterpress keycap button (`>= 44pt` HIG touch target, zero pills).
private struct KaleidoSharpStampButton: View {
    let label: String
    let sfSymbol: String?
    let tokens: KaleidoPaletteTokens
    let isSelected: Bool
    let identifier: String
    let accessibilityText: String
    let action: () -> Void

    var body: some View {
        let radius = CGFloat(tokens.stampCornerRadiusPt)
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let bgColor = isSelected ? tokens.activeStampFillColor : tokens.plateColor
        let fgColor = isSelected ? tokens.onActiveStampColor : tokens.primaryInkColor
        let borderW: CGFloat = isSelected ? 2.0 : 1.0

        Button(action: action) {
            HStack(spacing: 6) {
                if let sfSymbol {
                    Image(systemName: sfSymbol)
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                }
                Text(label)
                    .font(.system(.callout, design: .serif).weight(.bold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(fgColor)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 46)
            .background(
                ZStack {
                    shape
                        .fill(tokens.shadowColor)
                        .offset(x: 2, y: 2)
                    shape
                        .fill(bgColor)
                }
            )
            .overlay(
                shape.strokeBorder(tokens.frameColor, lineWidth: borderW)
            )
            .padding(.trailing, 2)
            .padding(.bottom, 2)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: identifier)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(accessibilityText)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }
}

// MARK: - 9. Full-Screen Native SwiftUI Studio Sheet (`KaleidoArchivalDayNightStudioSheet`)

public typealias KaleidoArchivalDayNightStudioView = KaleidoArchivalDayNightStudioSheet

/// Museum-grade Neo-Archival Color E-Ink Day & Nocturne Intaglio Night Design Studio Sheet.
///
/// - Edge-to-edge opaque `tokens.canvasColor` fill behind OS status/home bars (`.ignoresSafeArea()`).
/// - Instant 1-tap flip between `.archivalDay` (`#F4EFE4`) and `.nocturneNight` (`#101210`)
///   with measured luminance delta `>= 0.72`.
/// - Two switchable Neo-Archival accent sub-plates (`.florentineLetterpress` & `.horologicalObservatory`).
/// - Responsive 2-column Folio Spread on iPadOS (`horizontalSizeClass == .regular` / `>= 600pt`) and
///   crisp single-column Folio on `360pt`/`375pt` phones (AX4 Dynamic Type & RTL safe, zero bleed).
public struct KaleidoArchivalDayNightStudioSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    @State private var studioState: KaleidoStudioState
    @State private var activeGlobalPalette: SelfwareGlobalThemePalette

    private let scrollable: Bool
    private let syncColorScheme: Bool
    private let persistGlobalTheme: Bool
    private let showOledResetStamp: Bool
    private let onModeChanged: ((KaleidoEditionMode) -> Void)?
    private let onApplyEdition: ((KaleidoStudioSelection) -> Void)?
    private let onGlobalPaletteChanged: ((SelfwareGlobalThemePalette) -> Void)?
    private let onClose: (() -> Void)?

    public init(
        initialMode: KaleidoEditionMode = .archivalDay,
        initialSubPlate: KaleidoAccentSubPlate = .florentineLetterpress,
        scrollable: Bool = true,
        syncColorScheme: Bool = true,
        persistGlobalTheme: Bool = true,
        showOledResetStamp: Bool = false,
        onModeChanged: ((KaleidoEditionMode) -> Void)? = nil,
        onApplyEdition: ((KaleidoStudioSelection) -> Void)? = nil,
        onGlobalPaletteChanged: ((SelfwareGlobalThemePalette) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._studioState = State(
            initialValue: KaleidoStudioState(mode: initialMode, subPlate: initialSubPlate)
        )
        self._activeGlobalPalette = State(
            initialValue: KaleidoGlobalThemePersistence.currentPalette()
        )
        self.scrollable = scrollable
        self.syncColorScheme = syncColorScheme
        self.persistGlobalTheme = persistGlobalTheme
        self.showOledResetStamp = showOledResetStamp
        self.onModeChanged = onModeChanged
        self.onApplyEdition = onApplyEdition
        self.onGlobalPaletteChanged = onGlobalPaletteChanged
        self.onClose = onClose
    }

    private var tokens: KaleidoPaletteTokens { studioState.tokens }
    private var isAccessibilitySize: Bool { dynamicTypeSize.isAccessibilitySize }

    private var resolvedRegularSizeClass: Bool? {
        #if os(iOS)
        guard let horizontalSizeClass else { return nil }
        return horizontalSizeClass == .regular
        #else
        return nil
        #endif
    }

    public var body: some View {
        VStack(spacing: 0) {
            mastheadHeader

            if scrollable {
                ScrollView(.vertical, showsIndicators: true) {
                    folioBodyContent
                }
                .accessibilityIdentifier(KaleidoArchivalConstants.idStudioScrollView)
            } else {
                folioBodyContent
                    .accessibilityIdentifier(KaleidoArchivalConstants.idStudioScrollView)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(tokens.canvasColor.ignoresSafeArea())
        .modifier(
            KaleidoOptionalColorSchemeModifier(
                enabled: syncColorScheme,
                prefersDarkStatusBarIcons: tokens.prefersDarkStatusBarIcons
            )
        )
        .onReceive(NotificationCenter.default.publisher(for: KaleidoGlobalThemePersistence.didChangeNotification)) { _ in
            activeGlobalPalette = KaleidoGlobalThemePersistence.currentPalette()
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(KaleidoArchivalConstants.idStudioSheet)
    }

    private var mastheadHeader: some View {
        let closeRadius = CGFloat(tokens.stampCornerRadiusPt)
        let closeShape = RoundedRectangle(cornerRadius: closeRadius, style: .continuous)

        return VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 10) {
                if !isAccessibilitySize {
                    KaleidoOctagonalFoxCrest(tokens: tokens, sizePt: 42)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(studioState.mode.plateCode) · NEO-ARCHIVAL E-INK"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.accentInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(studioState.mode.displayName)
                        .font(.system(.headline, design: .serif).weight(.bold))
                        .foregroundStyle(tokens.primaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(studioState.subPlate.displayName) · 0 B Cloud"
                    ))
                    .font(.caption.monospaced())
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                Button {
                    if let onClose {
                        onClose()
                    } else {
                        dismiss()
                    }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "xmark")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        if !isAccessibilitySize {
                            Text("CLOSE")
                                .font(.caption2.monospaced().weight(.bold))
                        }
                    }
                    .foregroundStyle(tokens.primaryInkColor)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(minWidth: 46, minHeight: 46)
                    .background(
                        ZStack {
                            closeShape.fill(tokens.shadowColor).offset(x: 2, y: 2)
                            closeShape.fill(tokens.wellColor)
                        }
                    )
                    .overlay(
                        closeShape.strokeBorder(tokens.frameColor, lineWidth: 1)
                    )
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: KaleidoArchivalConstants.idCloseButton)
                .accessibilityIdentifier(KaleidoArchivalConstants.idCloseButton)
                .accessibilityLabel("Close Kaleido Day and Nocturne Night Studio")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(tokens.plateColor)

            Rectangle().fill(tokens.frameColor).frame(height: 1)
            Rectangle().fill(tokens.canvasColor).frame(height: 2)
            Rectangle().fill(tokens.frameColor).frame(height: 1)
        }
    }

    private var folioBodyContent: some View {
        VStack(alignment: .leading, spacing: 14) {
            editionTogglePlate
            KaleidoDoubleHairlineRule(tokens: tokens)

            KaleidoFolioSpreadLayout(
                isRegularHorizontalClass: resolvedRegularSizeClass,
                isAccessibilityType: isAccessibilitySize,
                spacing: 14
            ) {
                folioEnablementLedgerCard
                folioChronometerCard
                wcagProofCard
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    // MARK: - Primary Day / Night Toggle & Sub-Plate Register

    private var editionTogglePlate: some View {
        let lumDelta = String(format: "ΔL %.3f", KaleidoColorMath.dayNightCanvasLuminanceDelta)
        return KaleidoFolioPlateCard(tokens: tokens) {
            VStack(alignment: .leading, spacing: 12) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        Text("PRIMARY 1-TAP EDITION POLARITY")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.accentInkColor)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 4)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(lumDelta) · 0–2pt MITER"))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.verifiedInkColor)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text("PRIMARY 1-TAP EDITION POLARITY")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.accentInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(lumDelta) · 0–2pt MITER"))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.verifiedInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                Text(SelfwareBiDi.isolateTechnicalTokens(in: studioState.mode.editorialTagline))
                    .font(.system(.footnote, design: .serif))
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                KaleidoUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 10) {
                    KaleidoSharpStampButton(
                        label: KaleidoEditionMode.archivalDay.shortLabel,
                        sfSymbol: KaleidoEditionMode.archivalDay.sfSymbol,
                        tokens: tokens,
                        isSelected: studioState.mode == .archivalDay,
                        identifier: KaleidoArchivalConstants.idModeDayBtn,
                        accessibilityText: "Switch to Kaleido Archival Day edition"
                    ) {
                        studioState.selectMode(.archivalDay)
                        if persistGlobalTheme {
                            let persisted = KaleidoGlobalThemePersistence.persistEditionMode(
                                .archivalDay,
                                subPlate: studioState.subPlate
                            )
                            activeGlobalPalette = persisted
                            onGlobalPaletteChanged?(persisted)
                        }
                        onModeChanged?(.archivalDay)
                    }

                    KaleidoSharpStampButton(
                        label: KaleidoEditionMode.nocturneNight.shortLabel,
                        sfSymbol: KaleidoEditionMode.nocturneNight.sfSymbol,
                        tokens: tokens,
                        isSelected: studioState.mode == .nocturneNight,
                        identifier: KaleidoArchivalConstants.idModeNightBtn,
                        accessibilityText: "Switch to Nocturne Intaglio Night edition"
                    ) {
                        studioState.selectMode(.nocturneNight)
                        if persistGlobalTheme {
                            let persisted = KaleidoGlobalThemePersistence.persistEditionMode(
                                .nocturneNight,
                                subPlate: studioState.subPlate
                            )
                            activeGlobalPalette = persisted
                            onGlobalPaletteChanged?(persisted)
                        }
                        onModeChanged?(.nocturneNight)
                    }
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                Text("ACCENT SUB-PLATE REGISTER (2 ENGRAVINGS)")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                KaleidoUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 10) {
                    KaleidoSharpStampButton(
                        label: isAccessibilitySize
                            ? KaleidoAccentSubPlate.florentineLetterpress.displayName
                            : KaleidoAccentSubPlate.florentineLetterpress.shortLabel,
                        sfSymbol: KaleidoAccentSubPlate.florentineLetterpress.sfSymbol,
                        tokens: tokens,
                        isSelected: studioState.subPlate == .florentineLetterpress,
                        identifier: KaleidoArchivalConstants.idSubPlateFlorentineBtn,
                        accessibilityText: "Select Florentine Letterpress accent sub-plate"
                    ) {
                        studioState.selectSubPlate(.florentineLetterpress)
                        if persistGlobalTheme {
                            KaleidoGlobalThemePersistence.persistSubPlate(.florentineLetterpress)
                        }
                    }

                    KaleidoSharpStampButton(
                        label: isAccessibilitySize
                            ? KaleidoAccentSubPlate.horologicalObservatory.displayName
                            : KaleidoAccentSubPlate.horologicalObservatory.shortLabel,
                        sfSymbol: KaleidoAccentSubPlate.horologicalObservatory.sfSymbol,
                        tokens: tokens,
                        isSelected: studioState.subPlate == .horologicalObservatory,
                        identifier: KaleidoArchivalConstants.idSubPlateObservatoryBtn,
                        accessibilityText: "Select Horological Observatory accent sub-plate"
                    ) {
                        studioState.selectSubPlate(.horologicalObservatory)
                        if persistGlobalTheme {
                            KaleidoGlobalThemePersistence.persistSubPlate(.horologicalObservatory)
                        }
                    }
                }

                let isGloballyStamped = !showOledResetStamp
                    ? studioState.isCurrentSelectionApplied
                    : (studioState.isCurrentSelectionApplied
                        && activeGlobalPalette == SelfwareGlobalThemePalette.from(editionMode: studioState.mode))

                KaleidoSharpStampButton(
                    label: isGloballyStamped
                        ? "Edition Stamped · \(studioState.mode.shortLabel)"
                        : "Stamp Active Folio Edition",
                    sfSymbol: "checkmark.seal.fill",
                    tokens: tokens,
                    isSelected: isGloballyStamped,
                    identifier: KaleidoArchivalConstants.idApplyEditionBtn,
                    accessibilityText: "Stamp and apply \(studioState.mode.displayName) with \(studioState.subPlate.displayName)"
                ) {
                    let applied = studioState.applyEdition()
                    if persistGlobalTheme {
                        let persisted = KaleidoGlobalThemePersistence.persistSelection(applied)
                        activeGlobalPalette = persisted
                        onGlobalPaletteChanged?(persisted)
                    }
                    onApplyEdition?(applied)
                }

                if showOledResetStamp {
                    KaleidoSharpStampButton(
                        label: activeGlobalPalette == .oledDark
                            ? "Global Shell · OLED Dark Active"
                            : "Restore OLED Dark Shell",
                        sfSymbol: SelfwareGlobalThemePalette.oledDark.sfSymbol,
                        tokens: tokens,
                        isSelected: activeGlobalPalette == .oledDark,
                        identifier: KaleidoArchivalConstants.idRestoreOledDarkBtn,
                        accessibilityText: "Restore global app shell palette to OLED Dark"
                    ) {
                        let persisted = KaleidoGlobalThemePersistence.persistPalette(.oledDark)
                        activeGlobalPalette = persisted
                        onGlobalPaletteChanged?(persisted)
                    }
                }
            }
        }
    }

    // MARK: - Card 1: Endpoint & Local-Stack Enablement Ledger (`kaleido_folio_enablement_card`)

    private var folioEnablementLedgerCard: some View {
        KaleidoFolioPlateCard(tokens: tokens) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("I. ENDPOINT & LOCAL-STACK ENABLEMENT LEDGER")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "PASS #\(studioState.ledgerVerificationCount) · 0 B EGRESS"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                ForEach(KaleidoEnablementEntry.canonicalLocalStackLedger) { entry in
                    VStack(alignment: .leading, spacing: 4) {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 8) {
                                Text(SelfwareBiDi.isolateLtr(entry.endpointToken))
                                    .font(.caption.monospaced().weight(.bold))
                                    .foregroundStyle(tokens.primaryInkColor)
                                Spacer(minLength: 4)
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: entry.statusStamp))
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(entry.isFailClosedDeny ? tokens.accentInkColor : tokens.verifiedInkColor)
                            }
                            VStack(alignment: .leading, spacing: 2) {
                                Text(SelfwareBiDi.isolateLtr(entry.endpointToken))
                                    .font(.caption.monospaced().weight(.bold))
                                    .foregroundStyle(tokens.primaryInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: entry.statusStamp))
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(entry.isFailClosedDeny ? tokens.accentInkColor : tokens.verifiedInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }

                        Text(entry.roleTitle)
                            .font(.system(.caption, design: .serif))
                            .foregroundStyle(tokens.secondaryInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(tokens.wellColor)
                    .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))
                }

                KaleidoSharpStampButton(
                    label: "Verify Local Loopback Ledger (0 B)",
                    sfSymbol: "checkmark.seal.fill",
                    tokens: tokens,
                    isSelected: false,
                    identifier: KaleidoArchivalConstants.idVerifyLedgerBtn,
                    accessibilityText: "Verify local Rust and Ollama loopback ledger with zero cloud egress"
                ) {
                    studioState.verifyLocalEnablementLedger()
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(KaleidoArchivalConstants.idFolioEnablementCard)
    }

    // MARK: - Card 2: Horological Chronometer & Field Folio (`kaleido_folio_chronometer_card`)

    private var folioChronometerCard: some View {
        let reading = studioState.chronometerReading
        return KaleidoFolioPlateCard(tokens: tokens) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("II. HOROLOGICAL CHRONOMETER & FIELD FOLIO")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.chronometerInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateLtr(reading.formattedBeat))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.secondaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                if isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 10) {
                        KaleidoHorologicalDialCanvas(
                            tokens: tokens,
                            azimuthDegrees: reading.azimuthDegrees,
                            dialSizePt: 124
                        )
                        chronometerReadoutWell(reading: reading)
                    }
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .center, spacing: 12) {
                            KaleidoHorologicalDialCanvas(
                                tokens: tokens,
                                azimuthDegrees: reading.azimuthDegrees,
                                dialSizePt: 112
                            )
                            chronometerReadoutWell(reading: reading)
                        }
                        VStack(alignment: .leading, spacing: 10) {
                            KaleidoHorologicalDialCanvas(
                                tokens: tokens,
                                azimuthDegrees: reading.azimuthDegrees,
                                dialSizePt: 112
                            )
                            chronometerReadoutWell(reading: reading)
                        }
                    }
                }

                KaleidoSharpStampButton(
                    label: "Advance Bezel +15° (\(reading.formattedBearing))",
                    sfSymbol: "location.north.line.fill",
                    tokens: tokens,
                    isSelected: false,
                    identifier: KaleidoArchivalConstants.idChronometerStepBtn,
                    accessibilityText: "Advance horological compass bezel by 15 degrees"
                ) {
                    studioState.stepChronometer(deltaDegrees: 15)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(KaleidoArchivalConstants.idFolioChronometerCard)
    }

    private func chronometerReadoutWell(reading: KaleidoChronometerReading) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(SelfwareBiDi.isolateLtr("AZIMUTH \(reading.formattedBearing)"))
                .font(.callout.monospacedDigit().monospaced().weight(.bold))
                .foregroundStyle(tokens.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)
            Text(SelfwareBiDi.isolateLtr("BARO \(reading.formattedPressure)"))
                .font(.caption.monospacedDigit().monospaced().weight(.semibold))
                .foregroundStyle(tokens.chronometerInkColor)
                .fixedSize(horizontal: false, vertical: true)
            Text(SelfwareBiDi.isolateTechnicalTokens(
                in: "SURFACE \(reading.formattedLuminance) · 60-TICK BEZEL"
            ))
            .font(.caption2.monospacedDigit().monospaced())
            .foregroundStyle(tokens.secondaryInkColor)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tokens.wellColor)
        .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))
    }

    // MARK: - Card 3: WCAG AAA Contrast & Sharp-Miter Proof Ledger (`kaleido_wcag_proof_card`)

    private var wcagProofCard: some View {
        let rows = studioState.wcagProofRows
        let minMeasured = String(format: "%.1f:1", tokens.minimumTextContrastRatio)

        return KaleidoFolioPlateCard(tokens: tokens) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("III. WCAG AAA CONTRAST & TOKEN PROOF LEDGER")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: "MIN \(minMeasured) AAA"))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 6) {
                    proofStampTag("14.8:1 Day / 13.8:1 Night")
                    proofStampTag("0-2px Sharp Miter")
                    proofStampTag("0 B Cloud")
                    proofStampTag("SHA \(KaleidoColorMath.catalogSha256Short)")
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                ForEach(rows) { row in
                    VStack(alignment: .leading, spacing: 4) {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 8) {
                                Text(row.tokenPairLabel)
                                    .font(.system(.caption, design: .serif).weight(.bold))
                                    .foregroundStyle(tokens.primaryInkColor)
                                Spacer(minLength: 4)
                                HStack(spacing: 6) {
                                    Rectangle()
                                        .fill(KaleidoColorMath.swiftUIColor(row.foregroundHex))
                                        .frame(width: 12, height: 12)
                                        .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))
                                        .accessibilityHidden(true)
                                    Text(SelfwareBiDi.isolateLtr("\(row.formattedRatio) \(row.verdictStamp)"))
                                        .font(.caption2.monospaced().weight(.bold))
                                        .foregroundStyle(tokens.verifiedInkColor)
                                }
                            }
                            VStack(alignment: .leading, spacing: 3) {
                                Text(row.tokenPairLabel)
                                    .font(.system(.caption, design: .serif).weight(.bold))
                                    .foregroundStyle(tokens.primaryInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(SelfwareBiDi.isolateLtr("\(row.formattedRatio) \(row.verdictStamp)"))
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(tokens.verifiedInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }

                        Text(SelfwareBiDi.isolateTechnicalTokens(
                            in: "\(row.foregroundHex) on \(row.backgroundHex)"
                        ))
                        .font(.caption2.monospaced())
                        .foregroundStyle(tokens.secondaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(tokens.wellColor)
                    .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(KaleidoArchivalConstants.idWcagProofCard)
    }

    private func proofStampTag(_ text: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: CGFloat(tokens.stampCornerRadiusPt), style: .continuous)
        return Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption2.monospaced().weight(.bold))
            .foregroundStyle(tokens.primaryInkColor)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(tokens.wellColor))
            .overlay(shape.strokeBorder(tokens.frameColor, lineWidth: 1))
    }
}

/// Native `Canvas`-drawn engraved square horological compass & chronometer bezel with mitered
/// corner registration ticks, 60 etched radial graduations, crosshairs, and diamond azimuth hand.
private struct KaleidoHorologicalDialCanvas: View {
    let tokens: KaleidoPaletteTokens
    let azimuthDegrees: Int
    let dialSizePt: CGFloat

    var body: some View {
        Canvas { context, size in
            let w = size.width
            let h = size.height
            let cx = w * 0.5
            let cy = h * 0.5
            let outerR = min(w, h) * 0.42
            let innerR = outerR * 0.76

            // Mitered corner ticks inside square bezel housing
            let inset: CGFloat = 4
            let arm: CGFloat = 6
            var corners = Path()
            corners.move(to: CGPoint(x: inset, y: inset + arm))
            corners.addLine(to: CGPoint(x: inset, y: inset))
            corners.addLine(to: CGPoint(x: inset + arm, y: inset))

            corners.move(to: CGPoint(x: w - inset - arm, y: inset))
            corners.addLine(to: CGPoint(x: w - inset, y: inset))
            corners.addLine(to: CGPoint(x: w - inset, y: inset + arm))

            corners.move(to: CGPoint(x: inset, y: h - inset - arm))
            corners.addLine(to: CGPoint(x: inset, y: h - inset))
            corners.addLine(to: CGPoint(x: inset + arm, y: h - inset))

            corners.move(to: CGPoint(x: w - inset - arm, y: h - inset))
            corners.addLine(to: CGPoint(x: w - inset, y: h - inset))
            corners.addLine(to: CGPoint(x: w - inset, y: h - inset - arm))
            context.stroke(corners, with: .color(tokens.brassOrLumenGoldColor), lineWidth: 1.0)

            // Concentric engraved bezel circles
            let outerRect = CGRect(x: cx - outerR, y: cy - outerR, width: outerR * 2, height: outerR * 2)
            let innerRect = CGRect(x: cx - innerR, y: cy - innerR, width: innerR * 2, height: innerR * 2)
            context.stroke(Path(ellipseIn: outerRect), with: .color(tokens.frameColor), lineWidth: 1.0)
            context.stroke(Path(ellipseIn: innerRect), with: .color(tokens.brassOrLumenGoldColor.opacity(0.7)), lineWidth: 1.0)

            // Crosshairs
            var cross = Path()
            cross.move(to: CGPoint(x: cx - innerR, y: cy))
            cross.addLine(to: CGPoint(x: cx + innerR, y: cy))
            cross.move(to: CGPoint(x: cx, y: cy - innerR))
            cross.addLine(to: CGPoint(x: cx, y: cy + innerR))
            context.stroke(cross, with: .color(tokens.frameColor.opacity(0.35)), lineWidth: 1.0)

            // 60 radial chronometer graduations
            for i in 0..<KaleidoOctagonalCrestGeometry.chronometerTotalTicks {
                let rad = (Double(i) * 6.0 - 90.0) * (Double.pi / 180.0)
                let isCardinal = (i % 15 == 0)
                let isHour = (i % 5 == 0)
                let tickInner: CGFloat = isCardinal ? outerR * 0.78 : (isHour ? outerR * 0.85 : outerR * 0.91)
                let tickWidth: CGFloat = isCardinal ? 1.8 : (isHour ? 1.2 : 0.8)
                let tickColor: Color = isCardinal
                    ? tokens.primaryInkColor
                    : (isHour ? tokens.brassOrLumenGoldColor : tokens.frameColor.opacity(0.65))
                let cosA = CGFloat(cos(rad))
                let sinA = CGFloat(sin(rad))

                var tick = Path()
                tick.move(to: CGPoint(x: cx + tickInner * cosA, y: cy + tickInner * sinA))
                tick.addLine(to: CGPoint(x: cx + outerR * cosA, y: cy + outerR * sinA))
                context.stroke(tick, with: .color(tickColor), lineWidth: tickWidth)
            }

            // Sharp diamond-tipped azimuth hand
            let handRad = (Double(azimuthDegrees) - 90.0) * (Double.pi / 180.0)
            let hx = CGFloat(cos(handRad))
            let hy = CGFloat(sin(handRad))
            let px = -hy
            let py = hx
            let tipLen = outerR * 0.74
            let tailLen = outerR * 0.24
            let halfWing: CGFloat = 3.2

            var needle = Path()
            needle.move(to: CGPoint(x: cx + tipLen * hx, y: cy + tipLen * hy))
            needle.addLine(to: CGPoint(x: cx + halfWing * px, y: cy + halfWing * py))
            needle.addLine(to: CGPoint(x: cx - tailLen * hx, y: cy - tailLen * hy))
            needle.addLine(to: CGPoint(x: cx - halfWing * px, y: cy - halfWing * py))
            needle.closeSubpath()
            context.fill(needle, with: .color(tokens.foxSealColor))

            let cap: CGFloat = 3
            context.fill(
                Path(CGRect(x: cx - cap, y: cy - cap, width: cap * 2, height: cap * 2)),
                with: .color(tokens.primaryInkColor)
            )
        }
        .frame(width: dialSizePt, height: dialSizePt)
        .background(tokens.wellColor)
        .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))
        .accessibilityLabel("Engraved 60-tick horological compass bezel at \(azimuthDegrees) degrees")
    }
}

private struct KaleidoOptionalColorSchemeModifier: ViewModifier {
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
