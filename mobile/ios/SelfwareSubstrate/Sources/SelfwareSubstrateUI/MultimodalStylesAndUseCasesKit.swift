import CoreGraphics
import CryptoKit
import Foundation
import SwiftUI

#if canImport(UIKit)
import UIKit
#endif

#if canImport(AppKit)
import AppKit
#endif

// MARK: - 1. Visual Style Presets & Expressive Spring Physics

/// Six multimodal Day & Night visual styles balancing atmospheric polish, circadian sleep safety,
/// outdoor sunlight legibility, and mathematically enforced WCAG AA/AAA contrast.
public enum MultimodalVisualStyle: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case tintedLiquidGlassDay = "tinted_liquid_glass_day"
    case tintedLiquidGlassNocturne = "tinted_liquid_glass_nocturne"
    case material3ExpressiveSpringDay = "material3_expressive_spring_day"
    case material3ExpressiveSpringNight = "material3_expressive_spring_night"
    case bedtimeGrayscaleCircadianNight = "bedtime_grayscale_circadian_night"
    case archivalEInkSunlightDay = "archival_eink_sunlight_day"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .tintedLiquidGlassDay:
            return "Tinted Liquid Glass Day"
        case .tintedLiquidGlassNocturne:
            return "Tinted Liquid Glass Nocturne"
        case .material3ExpressiveSpringDay:
            return "Material 3 Expressive Day"
        case .material3ExpressiveSpringNight:
            return "Material 3 Expressive Night"
        case .bedtimeGrayscaleCircadianNight:
            return "Bedtime Grayscale Night"
        case .archivalEInkSunlightDay:
            return "Archival E-Ink Sunlight"
        }
    }

    public var shortLabel: String {
        switch self {
        case .tintedLiquidGlassDay: return "Glass Day"
        case .tintedLiquidGlassNocturne: return "Glass Night"
        case .material3ExpressiveSpringDay: return "M3 Day"
        case .material3ExpressiveSpringNight: return "M3 Night"
        case .bedtimeGrayscaleCircadianNight: return "Bedtime"
        case .archivalEInkSunlightDay: return "E-Ink Day"
        }
    }

    public var subtitle: String {
        switch self {
        case .tintedLiquidGlassDay:
            return "Frosted daylight glass with 72%–96% clamped tint floor"
        case .tintedLiquidGlassNocturne:
            return "Obsidian glass · L <= 0.025 · >= 78% tint · >= 6:1 ink"
        case .material3ExpressiveSpringDay:
            return "Expressive spring physics · bold tonal daylight containers"
        case .material3ExpressiveSpringNight:
            return "Expressive spring physics · deep nocturnal L <= 0.022"
        case .bedtimeGrayscaleCircadianNight:
            return "Zero-glare sleep grayscale · L <= 0.018 · optional sunrise"
        case .archivalEInkSunlightDay:
            return "High-contrast outdoor paper · L >= 0.88 · >= 9:1 ink"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .tintedLiquidGlassDay: return "sparkles"
        case .tintedLiquidGlassNocturne: return "moon.stars.fill"
        case .material3ExpressiveSpringDay: return "square.grid.2x2.fill"
        case .material3ExpressiveSpringNight: return "moon.fill"
        case .bedtimeGrayscaleCircadianNight: return "bed.double.fill"
        case .archivalEInkSunlightDay: return "book.closed.fill"
        }
    }

    public var isNight: Bool {
        switch self {
        case .tintedLiquidGlassNocturne,
             .material3ExpressiveSpringNight,
             .bedtimeGrayscaleCircadianNight:
            return true
        case .tintedLiquidGlassDay,
             .material3ExpressiveSpringDay,
             .archivalEInkSunlightDay:
            return false
        }
    }

    public var isLiquidGlass: Bool {
        self == .tintedLiquidGlassDay || self == .tintedLiquidGlassNocturne
    }

    public var isGrayscaleCircadian: Bool {
        self == .bedtimeGrayscaleCircadianNight
    }

    /// Lower bound of allowed glass tint opacity (`0.72` Day, `0.78` Nocturne, `1.0` opaque themes).
    public var minimumGlassTintOpacity: Double {
        switch self {
        case .tintedLiquidGlassDay: return 0.72
        case .tintedLiquidGlassNocturne: return 0.78
        case .material3ExpressiveSpringDay,
             .material3ExpressiveSpringNight,
             .bedtimeGrayscaleCircadianNight,
             .archivalEInkSunlightDay:
            return 1.0
        }
    }

    /// Upper bound of interactive glass tint slider (`0.96` for Liquid Glass styles; `1.0` opaque).
    public var maximumGlassTintOpacity: Double {
        isLiquidGlass ? 0.96 : 1.0
    }

    /// Default tint opacity selected for this style.
    public var defaultGlassTintOpacity: Double {
        switch self {
        case .tintedLiquidGlassDay: return 0.84
        case .tintedLiquidGlassNocturne: return 0.86
        default: return 1.0
        }
    }

    /// Maximum permitted surface relative luminance for Night presets (`nil` for Day presets).
    public var maxSurfaceLuminanceContract: Double? {
        switch self {
        case .tintedLiquidGlassNocturne: return 0.025
        case .material3ExpressiveSpringNight: return 0.022
        case .bedtimeGrayscaleCircadianNight: return 0.018
        default: return nil
        }
    }

    /// Minimum permitted surface relative luminance for Day presets (`nil` for Night presets).
    public var minSurfaceLuminanceContract: Double? {
        switch self {
        case .archivalEInkSunlightDay: return 0.88
        case .tintedLiquidGlassDay, .material3ExpressiveSpringDay: return 0.70
        default: return nil
        }
    }

    /// Minimum text-on-surface WCAG 2.1 contrast ratio mandated for this preset.
    public var minimumTextContrastContract: Double {
        switch self {
        case .tintedLiquidGlassDay: return 4.5
        case .tintedLiquidGlassNocturne: return 6.0
        case .material3ExpressiveSpringDay: return 4.5
        case .material3ExpressiveSpringNight: return 6.0
        case .bedtimeGrayscaleCircadianNight: return 6.0
        case .archivalEInkSunlightDay: return 9.0
        }
    }

    /// Default spring motion preset associated with this style.
    public var defaultSpringPreset: MultimodalSpringPreset {
        switch self {
        case .material3ExpressiveSpringDay, .material3ExpressiveSpringNight:
            return .expressiveDefault
        case .tintedLiquidGlassDay, .tintedLiquidGlassNocturne:
            return .expressiveFast
        case .bedtimeGrayscaleCircadianNight, .archivalEInkSunlightDay:
            return .standardCalm
        }
    }

    /// Corner radius in points suited to this visual language.
    public var cardCornerRadiusPt: CGFloat {
        switch self {
        case .tintedLiquidGlassDay, .tintedLiquidGlassNocturne: return 18.0
        case .material3ExpressiveSpringDay, .material3ExpressiveSpringNight: return 22.0
        case .bedtimeGrayscaleCircadianNight: return 14.0
        case .archivalEInkSunlightDay: return 4.0
        }
    }

    /// Toggles to the closest opposite Day/Night counterpart.
    public func counterpartDayNight() -> MultimodalVisualStyle {
        switch self {
        case .tintedLiquidGlassDay: return .tintedLiquidGlassNocturne
        case .tintedLiquidGlassNocturne: return .tintedLiquidGlassDay
        case .material3ExpressiveSpringDay: return .material3ExpressiveSpringNight
        case .material3ExpressiveSpringNight: return .material3ExpressiveSpringDay
        case .bedtimeGrayscaleCircadianNight: return .archivalEInkSunlightDay
        case .archivalEInkSunlightDay: return .bedtimeGrayscaleCircadianNight
        }
    }
}

/// Expressive spring physics presets aligned with Material 3 Expressive and calm circadian motion.
public enum MultimodalSpringPreset: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case expressiveFast = "expressive_fast"
    case expressiveDefault = "expressive_default"
    case standardCalm = "standard_calm"

    public var id: String { rawValue }

    public var responseSeconds: Double {
        switch self {
        case .expressiveFast: return 0.28
        case .expressiveDefault: return 0.42
        case .standardCalm: return 0.36
        }
    }

    public var dampingFraction: Double {
        switch self {
        case .expressiveFast: return 0.68
        case .expressiveDefault: return 0.72
        case .standardCalm: return 0.94
        }
    }

    public var permitsOvershoot: Bool {
        dampingFraction < 0.85
    }

    public func swiftUIAnimation(
        reduceMotion: Bool = false,
        style: MultimodalVisualStyle = .material3ExpressiveSpringDay
    ) -> Animation {
        if reduceMotion || style == .archivalEInkSunlightDay {
            return .linear(duration: 0.01)
        }
        return .spring(response: responseSeconds, dampingFraction: dampingFraction)
    }
}

// MARK: - 2. Exact sRGB Relative Luminance, Alpha Compositing & WCAG Contrast Engine

/// Normalized `[0, 1]` sRGB color triple with exact byte & SwiftUI conversions.
public struct MultimodalRgb: Equatable, Hashable, Codable, Sendable {
    public let r: Double
    public let g: Double
    public let b: Double

    public init(r: Double, g: Double, b: Double) {
        self.r = min(max(r, 0.0), 1.0)
        self.g = min(max(g, 0.0), 1.0)
        self.b = min(max(b, 0.0), 1.0)
    }

    public init(r8: UInt8, g8: UInt8, b8: UInt8) {
        self.r = Double(r8) / 255.0
        self.g = Double(g8) / 255.0
        self.b = Double(b8) / 255.0
    }

    public var r8: UInt8 { UInt8((r * 255.0).rounded()) }
    public var g8: UInt8 { UInt8((g * 255.0).rounded()) }
    public var b8: UInt8 { UInt8((b * 255.0).rounded()) }

    public var hexString: String {
        String(format: "#%02X%02X%02X", r8, g8, b8)
    }

    public func swiftUIColor(opacity: Double = 1.0) -> Color {
        Color(.sRGB, red: r, green: g, blue: b, opacity: min(max(opacity, 0.0), 1.0))
    }
}

/// Errors emitted when an unguarded glass opacity breaks the WCAG legibility contract.
public enum MultimodalGlassOpacityError: Error, Equatable, Sendable {
    case belowMinimumFloor(requested: Double, requiredFloor: Double, style: MultimodalVisualStyle)
    case aboveSliderCeiling(requested: Double, allowedCeiling: Double, style: MultimodalVisualStyle)
}

/// Exact IEC 61966-2-1 sRGB luminance, Porter-Duff alpha compositing, chroma spread, and WCAG 2.1 math.
public enum MultimodalColorMetrics {
    /// Parses `#RRGGBB` or `RRGGBB` into exact sRGB channels.
    public static func parseHex(_ hex: String) -> MultimodalRgb? {
        let trimmed = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        let clean = trimmed.hasPrefix("#") ? String(trimmed.dropFirst()) : trimmed
        guard clean.count == 6, let value = UInt32(clean, radix: 16) else {
            return nil
        }
        return MultimodalRgb(
            r8: UInt8((value >> 16) & 0xFF),
            g8: UInt8((value >> 8) & 0xFF),
            b8: UInt8(value & 0xFF)
        )
    }

    public static func rgb(_ hex: String) -> MultimodalRgb {
        parseHex(hex) ?? MultimodalRgb(r: 0, g: 0, b: 0)
    }

    /// IEC 61966-2-1 / WCAG 2.1 exact sRGB electro-optical transfer function.
    public static func linearizeSrgbChannel(_ channel: Double) -> Double {
        let c = min(max(channel, 0.0), 1.0)
        return c <= 0.04045 ? (c / 12.92) : pow((c + 0.055) / 1.055, 2.4)
    }

    /// Precomputed 256-entry sRGB linearization lookup table for high-throughput pixel auditing.
    public static let srgbByteToLinearLUT: [Double] = (0..<256).map { value in
        linearizeSrgbChannel(Double(value) / 255.0)
    }

    /// Exact WCAG 2.1 relative luminance in `[0.0, 1.0]`.
    public static func relativeLuminance(_ rgb: MultimodalRgb) -> Double {
        0.2126 * linearizeSrgbChannel(rgb.r)
            + 0.7152 * linearizeSrgbChannel(rgb.g)
            + 0.0722 * linearizeSrgbChannel(rgb.b)
    }

    public static func relativeLuminance(r8: UInt8, g8: UInt8, b8: UInt8) -> Double {
        0.2126 * srgbByteToLinearLUT[Int(r8)]
            + 0.7152 * srgbByteToLinearLUT[Int(g8)]
            + 0.0722 * srgbByteToLinearLUT[Int(b8)]
    }

    public static func relativeLuminance(hex: String) -> Double {
        guard let parsed = parseHex(hex) else { return 0.0 }
        return relativeLuminance(parsed)
    }

    /// Exact WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05)` in `[1.0, 21.0]`.
    public static func contrastRatio(luminanceA: Double, luminanceB: Double) -> Double {
        let lighter = max(luminanceA, luminanceB)
        let darker = min(luminanceA, luminanceB)
        return (lighter + 0.05) / (darker + 0.05)
    }

    public static func contrastRatio(foreground: MultimodalRgb, background: MultimodalRgb) -> Double {
        contrastRatio(
            luminanceA: relativeLuminance(foreground),
            luminanceB: relativeLuminance(background)
        )
    }

    public static func contrastRatio(foregroundHex: String, backgroundHex: String) -> Double {
        contrastRatio(
            luminanceA: relativeLuminance(hex: foregroundHex),
            luminanceB: relativeLuminance(hex: backgroundHex)
        )
    }

    /// Porter-Duff `sourceOver` compositing of a translucent glass tint layer over an opaque backdrop.
    public static func alphaComposite(
        foreground: MultimodalRgb,
        alpha: Double,
        over background: MultimodalRgb
    ) -> MultimodalRgb {
        let a = min(max(alpha, 0.0), 1.0)
        let inv = 1.0 - a
        return MultimodalRgb(
            r: foreground.r * a + background.r * inv,
            g: foreground.g * a + background.g * inv,
            b: foreground.b * a + background.b * inv
        )
    }

    /// RGB channel chroma spread `|R - G| + |G - B|` measured in byte units (`0...510`).
    public static func chromaSpreadByte(r8: UInt8, g8: UInt8, b8: UInt8) -> Int {
        abs(Int(r8) - Int(g8)) + abs(Int(g8) - Int(b8))
    }

    /// Normalized RGB channel chroma spread `(|R - G| + |G - B|) / 255.0`.
    public static func chromaSpreadNormalized(r8: UInt8, g8: UInt8, b8: UInt8) -> Double {
        Double(chromaSpreadByte(r8: r8, g8: g8, b8: b8)) / 255.0
    }

    /// Clamps requested Liquid Glass tint opacity to style safety bounds (`0.72...0.96` Day,
    /// `0.78...0.96` Nocturne), upgrading to `>= 0.94` for Increase Contrast and `1.0` for Reduce Transparency.
    public static func clampGlassTintOpacity(
        _ requested: Double,
        for style: MultimodalVisualStyle,
        reduceTransparency: Bool = false,
        increaseContrast: Bool = false
    ) -> Double {
        guard style.isLiquidGlass else {
            return 1.0
        }
        if reduceTransparency {
            return 1.0
        }
        let lowerFloor = increaseContrast
            ? max(style.minimumGlassTintOpacity, 0.94)
            : style.minimumGlassTintOpacity
        let clamped = min(max(requested, lowerFloor), style.maximumGlassTintOpacity)
        return clamped
    }

    /// Strict validator rejecting unclamped translucent beta values (`< 0.72` Day / `< 0.78` Nocturne).
    public static func validateRequestedGlassOpacity(
        _ requested: Double,
        for style: MultimodalVisualStyle
    ) -> Result<Double, MultimodalGlassOpacityError> {
        guard style.isLiquidGlass else {
            return .success(1.0)
        }
        if requested < style.minimumGlassTintOpacity {
            return .failure(
                .belowMinimumFloor(
                    requested: requested,
                    requiredFloor: style.minimumGlassTintOpacity,
                    style: style
                )
            )
        }
        if requested > style.maximumGlassTintOpacity {
            return .failure(
                .aboveSliderCeiling(
                    requested: requested,
                    allowedCeiling: style.maximumGlassTintOpacity,
                    style: style
                )
            )
        }
        return .success(requested)
    }

    /// Computes worst-case contrast for text over a tinted glass card across a set of underlying backdrops.
    public static func worstCaseGlassContrast(
        text: MultimodalRgb,
        glassTint: MultimodalRgb,
        tintOpacity: Double,
        underlyingBackdrops: [MultimodalRgb]
    ) -> Double {
        let candidates = underlyingBackdrops.isEmpty
            ? [MultimodalRgb(r8: 0, g8: 0, b8: 0), MultimodalRgb(r8: 255, g8: 255, b8: 255)]
            : underlyingBackdrops
        var worst = Double.greatestFiniteMagnitude
        for backdrop in candidates {
            let composited = alphaComposite(foreground: glassTint, alpha: tintOpacity, over: backdrop)
            let ratio = contrastRatio(foreground: text, background: composited)
            worst = min(worst, ratio)
        }
        return worst.isFinite ? worst : 1.0
    }
}

/// Live configurable style controls including Liquid Glass tint opacity, accessibility overrides, and sunrise ramp.
public struct MultimodalStyleConfiguration: Equatable, Hashable, Codable, Sendable {
    public var style: MultimodalVisualStyle
    public var requestedGlassTintOpacity: Double
    public var reduceTransparency: Bool
    public var increaseContrast: Bool
    public var sunriseWarmRamp: Double
    public var reduceMotion: Bool

    public init(
        style: MultimodalVisualStyle = .tintedLiquidGlassDay,
        glassTintOpacity: Double? = nil,
        reduceTransparency: Bool = false,
        increaseContrast: Bool = false,
        sunriseWarmRamp: Double = 0.0,
        reduceMotion: Bool = false
    ) {
        self.style = style
        self.requestedGlassTintOpacity = glassTintOpacity ?? style.defaultGlassTintOpacity
        self.reduceTransparency = reduceTransparency
        self.increaseContrast = increaseContrast
        self.sunriseWarmRamp = min(max(sunriseWarmRamp, 0.0), 1.0)
        self.reduceMotion = reduceMotion
    }

    /// Mathematically clamped effective glass opacity guaranteeing WCAG AA/AAA legibility.
    public var effectiveGlassTintOpacity: Double {
        MultimodalColorMetrics.clampGlassTintOpacity(
            requestedGlassTintOpacity,
            for: style,
            reduceTransparency: reduceTransparency,
            increaseContrast: increaseContrast
        )
    }

    public var resolvedPalette: MultimodalResolvedPalette {
        MultimodalResolvedPalette.resolve(configuration: self)
    }
}

/// Concrete resolved sRGB palette for a given `MultimodalStyleConfiguration`.
public struct MultimodalResolvedPalette: Equatable, Sendable {
    public let configuration: MultimodalStyleConfiguration
    public let canvas: MultimodalRgb
    public let ambientBackdrop: MultimodalRgb
    public let cardSurfaceRaw: MultimodalRgb
    public let cardSurfaceComposited: MultimodalRgb
    public let secondaryWell: MultimodalRgb
    public let border: MultimodalRgb
    public let primaryInk: MultimodalRgb
    public let secondaryInk: MultimodalRgb
    public let accentPrimary: MultimodalRgb
    public let accentSecondary: MultimodalRgb
    public let activeControlFill: MultimodalRgb
    public let activeControlInk: MultimodalRgb
    public let activeControlBorder: MultimodalRgb
    public let activeSuccessFill: MultimodalRgb
    public let activeSuccessBorder: MultimodalRgb
    public let shieldAlertInk: MultimodalRgb
    public let shieldAlertFill: MultimodalRgb
    public let bottomBarSurface: MultimodalRgb
    public let borderWidthPt: CGFloat
    public let effectiveGlassTintOpacity: Double

    public var maxSurfaceLuminance: Double {
        let baseSurfaces = [
            MultimodalColorMetrics.relativeLuminance(canvas),
            MultimodalColorMetrics.relativeLuminance(cardSurfaceComposited),
            MultimodalColorMetrics.relativeLuminance(secondaryWell),
            MultimodalColorMetrics.relativeLuminance(bottomBarSurface),
        ]
        if configuration.style.isNight {
            return (baseSurfaces + [
                MultimodalColorMetrics.relativeLuminance(activeControlFill),
                MultimodalColorMetrics.relativeLuminance(activeSuccessFill),
            ]).max() ?? 0.0
        }
        return baseSurfaces.max() ?? 0.0
    }

    public var minSurfaceLuminance: Double {
        [
            MultimodalColorMetrics.relativeLuminance(canvas),
            MultimodalColorMetrics.relativeLuminance(cardSurfaceComposited),
            MultimodalColorMetrics.relativeLuminance(secondaryWell),
            MultimodalColorMetrics.relativeLuminance(bottomBarSurface),
        ].min() ?? 0.0
    }

    public var primaryOnCardContrast: Double {
        MultimodalColorMetrics.contrastRatio(foreground: primaryInk, background: cardSurfaceComposited)
    }

    public var secondaryOnCardContrast: Double {
        MultimodalColorMetrics.contrastRatio(foreground: secondaryInk, background: cardSurfaceComposited)
    }

    public var accentOnCardContrast: Double {
        MultimodalColorMetrics.contrastRatio(foreground: accentPrimary, background: cardSurfaceComposited)
    }

    public var shieldOnFillContrast: Double {
        MultimodalColorMetrics.contrastRatio(foreground: shieldAlertInk, background: shieldAlertFill)
    }

    public var activeControlContrast: Double {
        MultimodalColorMetrics.contrastRatio(foreground: activeControlInk, background: activeControlFill)
    }

    public var worstTextContrast: Double {
        min(
            primaryOnCardContrast,
            secondaryOnCardContrast,
            accentOnCardContrast,
            shieldOnFillContrast,
            activeControlContrast,
            MultimodalColorMetrics.contrastRatio(foreground: activeControlInk, background: activeSuccessFill),
            MultimodalColorMetrics.contrastRatio(foreground: primaryInk, background: secondaryWell),
            MultimodalColorMetrics.contrastRatio(foreground: primaryInk, background: bottomBarSurface)
        )
    }

    /// Resolves exact sRGB palette tokens with guaranteed WCAG contrast & circadian luminance bounds.
    public static func resolve(configuration: MultimodalStyleConfiguration) -> MultimodalResolvedPalette {
        let style = configuration.style
        let tintAlpha = configuration.effectiveGlassTintOpacity
        let hc = configuration.increaseContrast

        switch style {
        case .tintedLiquidGlassDay:
            let canvas = MultimodalColorMetrics.rgb("#E4EFFA")
            let ambient = MultimodalColorMetrics.rgb("#D5E6F6")
            let rawCard = MultimodalColorMetrics.rgb("#F8FBFF")
            let compositedCard = MultimodalColorMetrics.alphaComposite(
                foreground: rawCard,
                alpha: tintAlpha,
                over: ambient
            )
            let well = MultimodalColorMetrics.alphaComposite(
                foreground: MultimodalColorMetrics.rgb("#EDF4FC"),
                alpha: tintAlpha,
                over: ambient
            )
            let bottomBar = MultimodalColorMetrics.alphaComposite(
                foreground: MultimodalColorMetrics.rgb("#F4F8FD"),
                alpha: max(tintAlpha, 0.88),
                over: canvas
            )
            let accentPrimary = hc ? MultimodalColorMetrics.rgb("#053162") : MultimodalColorMetrics.rgb("#08407D")
            let accentSecondary = MultimodalColorMetrics.rgb("#0C5942")
            return MultimodalResolvedPalette(
                configuration: configuration,
                canvas: canvas,
                ambientBackdrop: ambient,
                cardSurfaceRaw: rawCard,
                cardSurfaceComposited: compositedCard,
                secondaryWell: well,
                border: hc ? MultimodalColorMetrics.rgb("#264666") : MultimodalColorMetrics.rgb("#86A6C4"),
                primaryInk: hc ? MultimodalColorMetrics.rgb("#040910") : MultimodalColorMetrics.rgb("#0B1928"),
                secondaryInk: hc ? MultimodalColorMetrics.rgb("#102236") : MultimodalColorMetrics.rgb("#1D334A"),
                accentPrimary: accentPrimary,
                accentSecondary: accentSecondary,
                activeControlFill: accentPrimary,
                activeControlInk: compositedCard,
                activeControlBorder: accentPrimary,
                activeSuccessFill: accentSecondary,
                activeSuccessBorder: accentSecondary,
                shieldAlertInk: MultimodalColorMetrics.rgb("#841D14"),
                shieldAlertFill: MultimodalColorMetrics.rgb("#FBEAE8"),
                bottomBarSurface: bottomBar,
                borderWidthPt: hc ? 1.5 : 1.0,
                effectiveGlassTintOpacity: tintAlpha
            )

        case .tintedLiquidGlassNocturne:
            let canvas = MultimodalColorMetrics.rgb("#070A0F")
            let ambient = MultimodalColorMetrics.rgb("#0C141F")
            let rawCard = MultimodalColorMetrics.rgb("#101721")
            let compositedCard = MultimodalColorMetrics.alphaComposite(
                foreground: rawCard,
                alpha: tintAlpha,
                over: ambient
            )
            let well = MultimodalColorMetrics.alphaComposite(
                foreground: MultimodalColorMetrics.rgb("#141D29"),
                alpha: tintAlpha,
                over: ambient
            )
            let bottomBar = MultimodalColorMetrics.alphaComposite(
                foreground: MultimodalColorMetrics.rgb("#121B26"),
                alpha: max(tintAlpha, 0.88),
                over: canvas
            )
            let primaryInk = hc ? MultimodalColorMetrics.rgb("#CEDCE9") : MultimodalColorMetrics.rgb("#BFCEDC")
            let accentPrimary = MultimodalColorMetrics.rgb("#5CA4DC")
            let accentSecondary = MultimodalColorMetrics.rgb("#47AB8D")
            return MultimodalResolvedPalette(
                configuration: configuration,
                canvas: canvas,
                ambientBackdrop: ambient,
                cardSurfaceRaw: rawCard,
                cardSurfaceComposited: compositedCard,
                secondaryWell: well,
                border: hc ? MultimodalColorMetrics.rgb("#516E8A") : MultimodalColorMetrics.rgb("#26384C"),
                primaryInk: primaryInk,
                secondaryInk: hc ? MultimodalColorMetrics.rgb("#9DB5CB") : MultimodalColorMetrics.rgb("#879FB5"),
                accentPrimary: accentPrimary,
                accentSecondary: accentSecondary,
                activeControlFill: MultimodalColorMetrics.rgb("#132336"),
                activeControlInk: primaryInk,
                activeControlBorder: accentPrimary,
                activeSuccessFill: MultimodalColorMetrics.rgb("#102622"),
                activeSuccessBorder: accentSecondary,
                shieldAlertInk: MultimodalColorMetrics.rgb("#DA7F73"),
                shieldAlertFill: MultimodalColorMetrics.rgb("#1B1013"),
                bottomBarSurface: bottomBar,
                borderWidthPt: hc ? 1.5 : 1.0,
                effectiveGlassTintOpacity: tintAlpha
            )

        case .material3ExpressiveSpringDay:
            let canvas = MultimodalColorMetrics.rgb("#F4EFFA")
            let card = MultimodalColorMetrics.rgb("#FBF8FF")
            let well = MultimodalColorMetrics.rgb("#EAE0F7")
            let bottomBar = MultimodalColorMetrics.rgb("#F0E8FA")
            let accentPrimary = hc ? MultimodalColorMetrics.rgb("#3E148E") : MultimodalColorMetrics.rgb("#5521B5")
            let accentSecondary = MultimodalColorMetrics.rgb("#005C4C")
            return MultimodalResolvedPalette(
                configuration: configuration,
                canvas: canvas,
                ambientBackdrop: MultimodalColorMetrics.rgb("#E5D8F5"),
                cardSurfaceRaw: card,
                cardSurfaceComposited: card,
                secondaryWell: well,
                border: hc ? MultimodalColorMetrics.rgb("#3D2566") : MultimodalColorMetrics.rgb("#B09AD1"),
                primaryInk: hc ? MultimodalColorMetrics.rgb("#0D0717") : MultimodalColorMetrics.rgb("#1A102B"),
                secondaryInk: hc ? MultimodalColorMetrics.rgb("#241938") : MultimodalColorMetrics.rgb("#403157"),
                accentPrimary: accentPrimary,
                accentSecondary: accentSecondary,
                activeControlFill: accentPrimary,
                activeControlInk: card,
                activeControlBorder: accentPrimary,
                activeSuccessFill: accentSecondary,
                activeSuccessBorder: accentSecondary,
                shieldAlertInk: MultimodalColorMetrics.rgb("#941B3B"),
                shieldAlertFill: MultimodalColorMetrics.rgb("#FDECEF"),
                bottomBarSurface: bottomBar,
                borderWidthPt: hc ? 1.75 : 1.25,
                effectiveGlassTintOpacity: 1.0
            )

        case .material3ExpressiveSpringNight:
            let canvas = MultimodalColorMetrics.rgb("#08060E")
            let card = MultimodalColorMetrics.rgb("#120E1C")
            let well = MultimodalColorMetrics.rgb("#191426")
            let bottomBar = MultimodalColorMetrics.rgb("#141020")
            let primaryInk = hc ? MultimodalColorMetrics.rgb("#D4C9E8") : MultimodalColorMetrics.rgb("#C8BDDD")
            let accentPrimary = MultimodalColorMetrics.rgb("#A684E6")
            let accentSecondary = MultimodalColorMetrics.rgb("#48AA8C")
            return MultimodalResolvedPalette(
                configuration: configuration,
                canvas: canvas,
                ambientBackdrop: MultimodalColorMetrics.rgb("#100B1A"),
                cardSurfaceRaw: card,
                cardSurfaceComposited: card,
                secondaryWell: well,
                border: hc ? MultimodalColorMetrics.rgb("#6E5B99") : MultimodalColorMetrics.rgb("#362A50"),
                primaryInk: primaryInk,
                secondaryInk: hc ? MultimodalColorMetrics.rgb("#B2A4CC") : MultimodalColorMetrics.rgb("#9C8EB5"),
                accentPrimary: accentPrimary,
                accentSecondary: accentSecondary,
                activeControlFill: MultimodalColorMetrics.rgb("#201733"),
                activeControlInk: primaryInk,
                activeControlBorder: accentPrimary,
                activeSuccessFill: MultimodalColorMetrics.rgb("#0F2420"),
                activeSuccessBorder: accentSecondary,
                shieldAlertInk: MultimodalColorMetrics.rgb("#DF7C90"),
                shieldAlertFill: MultimodalColorMetrics.rgb("#1E1018"),
                bottomBarSurface: bottomBar,
                borderWidthPt: hc ? 1.75 : 1.25,
                effectiveGlassTintOpacity: 1.0
            )

        case .bedtimeGrayscaleCircadianNight:
            let warm = configuration.sunriseWarmRamp
            func sleepTone(gray: Int, warmRedBoost: Double = 0, warmGreenBoost: Double = 0, warmBlueCut: Double = 0) -> MultimodalRgb {
                let r = min(max(Double(gray) + warm * warmRedBoost, 0.0), 210.0) / 255.0
                let g = min(max(Double(gray) + warm * warmGreenBoost, 0.0), 210.0) / 255.0
                let b = min(max(Double(gray) - warm * warmBlueCut, 0.0), 210.0) / 255.0
                return MultimodalRgb(r: r, g: g, b: b)
            }
            let canvas = sleepTone(gray: 6, warmRedBoost: 4, warmGreenBoost: 1, warmBlueCut: 3)
            let card = sleepTone(gray: 16, warmRedBoost: 5, warmGreenBoost: 2, warmBlueCut: 4)
            let well = sleepTone(gray: 22, warmRedBoost: 6, warmGreenBoost: 2, warmBlueCut: 5)
            let bottomBar = sleepTone(gray: 18, warmRedBoost: 5, warmGreenBoost: 2, warmBlueCut: 4)
            let borderGray = hc ? 88 : 50
            let primaryGray = hc ? 196 : 186
            let secondaryGray = hc ? 162 : 148
            let primaryInk = sleepTone(gray: primaryGray, warmRedBoost: 14, warmGreenBoost: 0, warmBlueCut: 22)
            let accentPrimary = sleepTone(gray: 152, warmRedBoost: 14, warmGreenBoost: 0, warmBlueCut: 24)
            let accentSecondary = sleepTone(gray: 148, warmRedBoost: 12, warmGreenBoost: 0, warmBlueCut: 20)
            return MultimodalResolvedPalette(
                configuration: configuration,
                canvas: canvas,
                ambientBackdrop: canvas,
                cardSurfaceRaw: card,
                cardSurfaceComposited: card,
                secondaryWell: well,
                border: sleepTone(gray: borderGray, warmRedBoost: 8, warmGreenBoost: 0, warmBlueCut: 10),
                primaryInk: primaryInk,
                secondaryInk: sleepTone(gray: secondaryGray, warmRedBoost: 12, warmGreenBoost: 0, warmBlueCut: 18),
                accentPrimary: accentPrimary,
                accentSecondary: accentSecondary,
                activeControlFill: sleepTone(gray: 26, warmRedBoost: 5, warmGreenBoost: 0, warmBlueCut: 6),
                activeControlInk: primaryInk,
                activeControlBorder: accentPrimary,
                activeSuccessFill: sleepTone(gray: 24, warmRedBoost: 5, warmGreenBoost: 0, warmBlueCut: 6),
                activeSuccessBorder: accentSecondary,
                shieldAlertInk: sleepTone(gray: 152, warmRedBoost: 16, warmGreenBoost: 0, warmBlueCut: 24),
                shieldAlertFill: sleepTone(gray: 22, warmRedBoost: 5, warmGreenBoost: 0, warmBlueCut: 6),
                bottomBarSurface: bottomBar,
                borderWidthPt: hc ? 1.5 : 1.0,
                effectiveGlassTintOpacity: 1.0
            )

        case .archivalEInkSunlightDay:
            let canvas = MultimodalColorMetrics.rgb("#F6F4EC")
            let card = MultimodalColorMetrics.rgb("#FCFBF7")
            let well = MultimodalColorMetrics.rgb("#F4F2EA")
            let bottomBar = MultimodalColorMetrics.rgb("#F8F6EE")
            let accentPrimary = MultimodalColorMetrics.rgb("#103152")
            let accentSecondary = MultimodalColorMetrics.rgb("#134232")
            return MultimodalResolvedPalette(
                configuration: configuration,
                canvas: canvas,
                ambientBackdrop: canvas,
                cardSurfaceRaw: card,
                cardSurfaceComposited: card,
                secondaryWell: well,
                border: MultimodalColorMetrics.rgb("#1A1916"),
                primaryInk: MultimodalColorMetrics.rgb("#10100E"),
                secondaryInk: MultimodalColorMetrics.rgb("#292824"),
                accentPrimary: accentPrimary,
                accentSecondary: accentSecondary,
                activeControlFill: accentPrimary,
                activeControlInk: card,
                activeControlBorder: accentPrimary,
                activeSuccessFill: accentSecondary,
                activeSuccessBorder: accentSecondary,
                shieldAlertInk: MultimodalColorMetrics.rgb("#5E1610"),
                shieldAlertFill: MultimodalColorMetrics.rgb("#F5F2EA"),
                bottomBarSurface: bottomBar,
                borderWidthPt: hc ? 2.0 : 1.5,
                effectiveGlassTintOpacity: 1.0
            )
        }
    }
}

// MARK: - 3. Thumb-Arc Ergonomics Contract (Hoober 44pt / 48pt / 52pt)

/// Mobile thumb ergonomics target zones (Steven Hoober / Apple HIG touch-precision model).
public enum TouchZone: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case center
    case edge
    case corner

    public var id: String { rawValue }

    /// Minimum required hit-target dimension in points (`center >= 44pt`, `edge >= 48pt`, `corner >= 52pt`).
    public var minimumTargetPt: CGFloat {
        switch self {
        case .center: return 44.0
        case .edge: return 48.0
        case .corner: return 52.0
        }
    }
}

public struct TouchTargetAuditSpec: Equatable, Sendable {
    public let id: String
    public let rect: CGRect
    public let zone: TouchZone

    public init(id: String, rect: CGRect, zone: TouchZone) {
        self.id = id
        self.rect = rect
        self.zone = zone
    }
}

public struct TouchTargetAuditResult: Equatable, Sendable {
    public let id: String
    public let zone: TouchZone
    public let measuredSize: CGSize
    public let requiredMinPt: CGFloat
    public let passed: Bool
    public let failureReason: String?
}

public struct ThumbArcAuditReport: Equatable, Sendable {
    public let results: [TouchTargetAuditResult]
    public let bleedViolations: [String]
    public let overlapViolations: [String]

    public var passed: Bool {
        results.allSatisfy(\.passed) && bleedViolations.isEmpty && overlapViolations.isEmpty
    }
}

public enum ThumbArcErgonomicsContract {
    /// Audits a single interactive control against its `TouchZone` minimum size.
    public static func audit(
        id: String,
        size: CGSize,
        zone: TouchZone,
        tolerancePt: CGFloat = 0.5
    ) -> TouchTargetAuditResult {
        let minReq = zone.minimumTargetPt
        let okW = size.width + tolerancePt >= minReq
        let okH = size.height + tolerancePt >= minReq
        if okW && okH {
            return TouchTargetAuditResult(
                id: id,
                zone: zone,
                measuredSize: size,
                requiredMinPt: minReq,
                passed: true,
                failureReason: nil
            )
        }
        return TouchTargetAuditResult(
            id: id,
            zone: zone,
            measuredSize: size,
            requiredMinPt: minReq,
            passed: false,
            failureReason: "Control '\(id)' in zone '\(zone.rawValue)' measured \(String(format: "%.1f×%.1fpt", size.width, size.height)) < required \(Int(minReq))pt"
        )
    }

    /// Audits an entire screen's controls for Hoober zone minimums, horizontal bleed, and pairwise overlap.
    public static func auditLayout(
        controls: [TouchTargetAuditSpec],
        viewportWidth: CGFloat,
        tolerancePt: CGFloat = 0.5
    ) -> ThumbArcAuditReport {
        var results: [TouchTargetAuditResult] = []
        var bleeds: [String] = []
        var overlaps: [String] = []

        for spec in controls {
            results.append(audit(id: spec.id, size: spec.rect.size, zone: spec.zone, tolerancePt: tolerancePt))
            if spec.rect.minX < -1.0 || spec.rect.maxX > viewportWidth + 1.0 {
                bleeds.append(
                    "Control '\(spec.id)' horizontal bleed [\(String(format: "%.1f", spec.rect.minX))..\(String(format: "%.1f", spec.rect.maxX))] outside 0..\(Int(viewportWidth))pt"
                )
            }
        }

        for i in 0..<controls.count {
            for j in (i + 1)..<controls.count {
                let a = controls[i]
                let b = controls[j]
                let intersects = a.rect.minX < b.rect.maxX - 0.5
                    && a.rect.maxX > b.rect.minX + 0.5
                    && a.rect.minY < b.rect.maxY - 0.5
                    && a.rect.maxY > b.rect.minY + 0.5
                if intersects {
                    overlaps.append("Overlap between '\(a.id)' and '\(b.id)'")
                }
            }
        }

        return ThumbArcAuditReport(
            results: results,
            bleedViolations: bleeds,
            overlapViolations: overlaps
        )
    }
}

// MARK: - 4. Semantic Haptic Discipline Mapper

/// User and system actions eligible for semantic haptic feedback.
public enum SemanticHapticAction: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case genericTap = "generic_tap"
    case navigationTransition = "navigation_transition"
    case sliderDetent = "slider_detent"
    case toggleSwitch = "toggle_switch"
    case voiceCaptureStart = "voice_capture_start"
    case voiceCaptureStop = "voice_capture_stop"
    case passkeyAuthVerified = "passkey_auth_verified"
    case routineCommitted = "routine_committed"
    case focusBatchWarning = "focus_batch_warning"
    case safetyShieldBlocked = "safety_shield_blocked"

    public var id: String { rawValue }

    /// Only true task completions / cryptographic verifications may trigger `.success`.
    public var permitsSuccessFeedback: Bool {
        switch self {
        case .passkeyAuthVerified, .routineCommitted:
            return true
        case .genericTap,
             .navigationTransition,
             .sliderDetent,
             .toggleSwitch,
             .voiceCaptureStart,
             .voiceCaptureStop,
             .focusBatchWarning,
             .safetyShieldBlocked:
            return false
        }
    }
}

/// Platform-neutral semantic haptic cue mapped cleanly to SwiftUI `.sensoryFeedback` and UIKit generators.
public enum SemanticHapticCue: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case none
    case selection
    case impactLight
    case impactMedium
    case impactRigid
    case start
    case stop
    case success
    case warning
    case error

    public var id: String { rawValue }

    /// Native SwiftUI `SensoryFeedback` token (iOS 17+ / macOS 14+).
    public var swiftUISensoryFeedback: SensoryFeedback? {
        switch self {
        case .none: return nil
        case .selection: return .selection
        case .impactLight: return .impact(weight: .light, intensity: 0.7)
        case .impactMedium: return .impact(weight: .medium, intensity: 0.85)
        case .impactRigid: return .impact(flexibility: .rigid, intensity: 0.9)
        case .start: return .start
        case .stop: return .stop
        case .success: return .success
        case .warning: return .warning
        case .error: return .error
        }
    }

    /// Canonical UIKit generator descriptor for auditability across platforms.
    public var uiKitGeneratorContractName: String {
        switch self {
        case .none: return "none"
        case .selection: return "UISelectionFeedbackGenerator.selectionChanged"
        case .impactLight: return "UIImpactFeedbackGenerator(.light)"
        case .impactMedium: return "UIImpactFeedbackGenerator(.medium)"
        case .impactRigid: return "UIImpactFeedbackGenerator(.rigid)"
        case .start: return "UIImpactFeedbackGenerator(.medium)"
        case .stop: return "UIImpactFeedbackGenerator(.rigid)"
        case .success: return "UINotificationFeedbackGenerator(.success)"
        case .warning: return "UINotificationFeedbackGenerator(.warning)"
        case .error: return "UINotificationFeedbackGenerator(.error)"
        }
    }
}

public enum SemanticHapticValidationError: Error, Equatable, Sendable {
    case forbiddenSuccessRepurpose(action: SemanticHapticAction)
    case missingSafetyBlockFeedback(action: SemanticHapticAction)
}

/// Enforces semantic haptic discipline: rejects `.success` on generic taps/navigation and maps cues cleanly.
public enum SemanticHapticContract {
    public static func canonicalCue(for action: SemanticHapticAction) -> SemanticHapticCue {
        switch action {
        case .genericTap: return .selection
        case .navigationTransition: return .selection
        case .sliderDetent: return .impactLight
        case .toggleSwitch: return .impactLight
        case .voiceCaptureStart: return .start
        case .voiceCaptureStop: return .stop
        case .passkeyAuthVerified: return .success
        case .routineCommitted: return .success
        case .focusBatchWarning: return .warning
        case .safetyShieldBlocked: return .error
        }
    }

    public static func validate(
        cue: SemanticHapticCue,
        for action: SemanticHapticAction
    ) -> Result<SemanticHapticCue, SemanticHapticValidationError> {
        if cue == .success && !action.permitsSuccessFeedback {
            return .failure(.forbiddenSuccessRepurpose(action: action))
        }
        if action == .safetyShieldBlocked && cue == .none {
            return .failure(.missingSafetyBlockFeedback(action: action))
        }
        return .success(cue)
    }

    @MainActor
    public static func performNativeFeedback(for action: SemanticHapticAction) {
        let cue = canonicalCue(for: action)
        #if os(iOS)
        switch cue {
        case .none:
            break
        case .selection:
            let generator = UISelectionFeedbackGenerator()
            generator.prepare()
            generator.selectionChanged()
        case .impactLight:
            let generator = UIImpactFeedbackGenerator(style: .light)
            generator.prepare()
            generator.impactOccurred()
        case .impactMedium, .start:
            let generator = UIImpactFeedbackGenerator(style: .medium)
            generator.prepare()
            generator.impactOccurred()
        case .impactRigid, .stop:
            let generator = UIImpactFeedbackGenerator(style: .rigid)
            generator.prepare()
            generator.impactOccurred()
        case .success:
            let generator = UINotificationFeedbackGenerator()
            generator.prepare()
            generator.notificationOccurred(.success)
        case .warning:
            let generator = UINotificationFeedbackGenerator()
            generator.prepare()
            generator.notificationOccurred(.warning)
        case .error:
            let generator = UINotificationFeedbackGenerator()
            generator.prepare()
            generator.notificationOccurred(.error)
        }
        #elseif canImport(AppKit)
        switch cue {
        case .none:
            break
        case .selection, .impactLight:
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .default)
        case .impactMedium, .impactRigid, .start, .stop, .success, .warning, .error:
            NSHapticFeedbackManager.defaultPerformer.perform(.generic, performanceTime: .default)
        }
        #endif
    }
}

// MARK: - 5. AI Notification Summary High-Stakes Shield & 3x/Day Focus Batcher

public enum NotificationDomainCategory: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case breakingNews = "breaking_news"
    case banking = "banking"
    case medical = "medical"
    case legal = "legal"
    case personalMessaging = "personal_messaging"
    case logisticsDelivery = "logistics_delivery"
    case smartHomeAmbient = "smart_home_ambient"
    case socialUpdates = "social_updates"
    case newsletterDigest = "newsletter_digest"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .breakingNews: return "Breaking News"
        case .banking: return "Banking"
        case .medical: return "Medical"
        case .legal: return "Legal"
        case .personalMessaging: return "Messaging"
        case .logisticsDelivery: return "Delivery"
        case .smartHomeAmbient: return "Smart Home"
        case .socialUpdates: return "Social"
        case .newsletterDigest: return "Newsletters"
        }
    }

    public var isHighStakesShielded: Bool {
        NotificationSummaryShield.hardBlockedCategories.contains(self)
    }
}

public enum FocusBatchWindow: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case morning0830 = "08:30"
    case midday1300 = "13:00"
    case evening1830 = "18:30"

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .morning0830: return "08:30 AM"
        case .midday1300: return "13:00 PM"
        case .evening1830: return "18:30 PM"
        }
    }
}

public enum NotificationSummaryVerdict: Equatable, Sendable {
    case hardBlockedRawOnly(category: NotificationDomainCategory, reason: String)
    case allowedInFocusBatch(category: NotificationDomainCategory, nextWindow: FocusBatchWindow)
    case deliveredRawByUserPreference(category: NotificationDomainCategory)

    public var permitsAiSummary: Bool {
        if case .allowedInFocusBatch = self {
            return true
        }
        return false
    }
}

/// Fail-closed high-stakes notification shield that permanently disables AI summarization
/// for `breaking_news`, `banking`, `medical`, and `legal` domains to prevent hallucinated distortion.
public enum NotificationSummaryShield {
    public static let hardBlockedCategories: Set<NotificationDomainCategory> = [
        .breakingNews,
        .banking,
        .medical,
        .legal,
    ]

    public static func evaluate(
        category: NotificationDomainCategory,
        requestedAiSummary: Bool,
        userAttemptedOverride: Bool = false,
        nextWindow: FocusBatchWindow = .midday1300
    ) -> NotificationSummaryVerdict {
        if hardBlockedCategories.contains(category) {
            let overrideNote = userAttemptedOverride ? " (override denied)" : ""
            return .hardBlockedRawOnly(
                category: category,
                reason: "AI summaries hard-blocked for \(category.wireId) to preserve exact verbatim facts\(overrideNote)."
            )
        }
        guard requestedAiSummary else {
            return .deliveredRawByUserPreference(category: category)
        }
        return .allowedInFocusBatch(category: category, nextWindow: nextWindow)
    }

    /// Evaluates raw string category tokens (case-insensitive) with fail-closed high-stakes keyword matching.
    public static func evaluateRawCategory(
        _ raw: String,
        requestedAiSummary: Bool,
        userAttemptedOverride: Bool = false
    ) -> NotificationSummaryVerdict {
        let normalized = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
            .replacingOccurrences(of: " ", with: "_")

        if let exact = NotificationDomainCategory(rawValue: normalized) {
            return evaluate(
                category: exact,
                requestedAiSummary: requestedAiSummary,
                userAttemptedOverride: userAttemptedOverride
            )
        }
        if normalized.contains("news") || normalized.contains("alert") || normalized.contains("emergency") {
            return evaluate(category: .breakingNews, requestedAiSummary: requestedAiSummary, userAttemptedOverride: userAttemptedOverride)
        }
        if normalized.contains("bank") || normalized.contains("fraud") || normalized.contains("payment") || normalized.contains("wire") {
            return evaluate(category: .banking, requestedAiSummary: requestedAiSummary, userAttemptedOverride: userAttemptedOverride)
        }
        if normalized.contains("med") || normalized.contains("health") || normalized.contains("rx") || normalized.contains("lab") {
            return evaluate(category: .medical, requestedAiSummary: requestedAiSummary, userAttemptedOverride: userAttemptedOverride)
        }
        if normalized.contains("legal") || normalized.contains("court") || normalized.contains("subpoena") || normalized.contains("contract") {
            return evaluate(category: .legal, requestedAiSummary: requestedAiSummary, userAttemptedOverride: userAttemptedOverride)
        }
        return evaluate(category: .newsletterDigest, requestedAiSummary: requestedAiSummary, userAttemptedOverride: userAttemptedOverride)
    }
}

// MARK: - 6. Six High-Impact Multimodal Use Cases & Interactive Studio State

public enum MultimodalUseCaseId: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case liveJourneyGlance = "live_journey_glance"
    case notificationTriageFocus = "notification_triage_focus"
    case offlineVoiceCaptureStudio = "offline_voice_capture_studio"
    case sovereignPasskeyNfcAirlock = "sovereign_passkey_nfc_airlock"
    case ambientHomeRoutinesDock = "ambient_home_routines_dock"
    case curbCutSensoryCompanion = "curb_cut_sensory_companion"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var title: String {
        switch self {
        case .liveJourneyGlance: return "Zero-Launch Live Journey"
        case .notificationTriageFocus: return "3x/Day Focus Batcher"
        case .offlineVoiceCaptureStudio: return "Offline Voice & Captions"
        case .sovereignPasskeyNfcAirlock: return "Passkey · NFC · UWB Airlock"
        case .ambientHomeRoutinesDock: return "Ambient Swipe-to-Dim"
        case .curbCutSensoryCompanion: return "Curb-Cut Sensory Companion"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .liveJourneyGlance: return "tram.fill"
        case .notificationTriageFocus: return "bell.badge.fill"
        case .offlineVoiceCaptureStudio: return "waveform"
        case .sovereignPasskeyNfcAirlock: return "key.fill"
        case .ambientHomeRoutinesDock: return "lightbulb.fill"
        case .curbCutSensoryCompanion: return "captions.bubble.fill"
        }
    }
}

public struct SmartHomeDimmerTile: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let roomName: String
    public let sfSymbol: String
    public var brightnessPct: Int

    public init(id: String, roomName: String, sfSymbol: String, brightnessPct: Int) {
        self.id = id
        self.roomName = roomName
        self.sfSymbol = sfSymbol
        self.brightnessPct = min(max(brightnessPct, 0), 100)
    }

    public static let canonicalTiles: [SmartHomeDimmerTile] = [
        SmartHomeDimmerTile(id: "living_room", roomName: "Living", sfSymbol: "lamp.floor.fill", brightnessPct: 65),
        SmartHomeDimmerTile(id: "desk_warmth", roomName: "Desk", sfSymbol: "deskclock.fill", brightnessPct: 40),
        SmartHomeDimmerTile(id: "hall_night", roomName: "Hall", sfSymbol: "moon.fill", brightnessPct: 15),
    ]
}

public struct CurbCutSensoryState: Equatable, Hashable, Sendable {
    public var expressiveCaptionsEnabled: Bool
    public var vehicleMotionCuesEnabled: Bool
    public var soundAndNameAlertsEnabled: Bool
    public var bedtimeGrayscaleActive: Bool

    public init(
        expressiveCaptionsEnabled: Bool = true,
        vehicleMotionCuesEnabled: Bool = true,
        soundAndNameAlertsEnabled: Bool = true,
        bedtimeGrayscaleActive: Bool = false
    ) {
        self.expressiveCaptionsEnabled = expressiveCaptionsEnabled
        self.vehicleMotionCuesEnabled = vehicleMotionCuesEnabled
        self.soundAndNameAlertsEnabled = soundAndNameAlertsEnabled
        self.bedtimeGrayscaleActive = bedtimeGrayscaleActive
    }
}

public enum MultimodalViewportResolver {
    public static let tabletBentoBreakpointPt: CGFloat = 700.0

    public static func resolveColumnCount(widthPt: CGFloat) -> Int {
        widthPt >= tabletBentoBreakpointPt ? 2 : 1
    }
}

/// Interactive state backing `MultimodalHighImpactStudioView`.
public struct MultimodalStudioState: Equatable, Sendable {
    public var configuration: MultimodalStyleConfiguration
    public var journeyPinnedSlot: Int
    public var selectedFocusWindow: FocusBatchWindow
    public var heldNotificationsCount: Int
    public var isRecordingOfflineVoice: Bool
    public var passkeyVerified: Bool
    public var showOpticalQrFallback: Bool
    public var uwbDistanceMeters: Double
    public var dimmerTiles: [SmartHomeDimmerTile]
    public var sensoryCompanion: CurbCutSensoryState
    public var searchQuery: String
    public var lastHapticAction: SemanticHapticAction?

    public init(
        configuration: MultimodalStyleConfiguration = MultimodalStyleConfiguration(),
        journeyPinnedSlot: Int = 0,
        selectedFocusWindow: FocusBatchWindow = .midday1300,
        heldNotificationsCount: Int = 14,
        isRecordingOfflineVoice: Bool = false,
        passkeyVerified: Bool = true,
        showOpticalQrFallback: Bool = true,
        uwbDistanceMeters: Double = 0.42,
        dimmerTiles: [SmartHomeDimmerTile] = SmartHomeDimmerTile.canonicalTiles,
        sensoryCompanion: CurbCutSensoryState? = nil,
        searchQuery: String = ""
    ) {
        self.configuration = configuration
        self.journeyPinnedSlot = journeyPinnedSlot
        self.selectedFocusWindow = selectedFocusWindow
        self.heldNotificationsCount = heldNotificationsCount
        self.isRecordingOfflineVoice = isRecordingOfflineVoice
        self.passkeyVerified = passkeyVerified
        self.showOpticalQrFallback = showOpticalQrFallback
        self.uwbDistanceMeters = uwbDistanceMeters
        self.dimmerTiles = dimmerTiles
        self.sensoryCompanion = sensoryCompanion ?? CurbCutSensoryState(
            bedtimeGrayscaleActive: configuration.style == .bedtimeGrayscaleCircadianNight
        )
        self.searchQuery = searchQuery
    }

    public mutating func selectStyle(_ style: MultimodalVisualStyle) {
        configuration.style = style
        configuration.requestedGlassTintOpacity = MultimodalColorMetrics.clampGlassTintOpacity(
            style.defaultGlassTintOpacity,
            for: style,
            reduceTransparency: configuration.reduceTransparency,
            increaseContrast: configuration.increaseContrast
        )
        sensoryCompanion.bedtimeGrayscaleActive = (style == .bedtimeGrayscaleCircadianNight)
        lastHapticAction = .genericTap
    }

    public mutating func setGlassTintOpacity(_ value: Double) {
        configuration.requestedGlassTintOpacity = MultimodalColorMetrics.clampGlassTintOpacity(
            value,
            for: configuration.style,
            reduceTransparency: false,
            increaseContrast: false
        )
        lastHapticAction = .sliderDetent
    }

    public mutating func stepDimmer(tileId: String, deltaPct: Int) {
        guard let idx = dimmerTiles.firstIndex(where: { $0.id == tileId }) else { return }
        dimmerTiles[idx].brightnessPct = min(max(dimmerTiles[idx].brightnessPct + deltaPct, 0), 100)
        lastHapticAction = .sliderDetent
    }

    public mutating func setDimmer(tileId: String, brightnessPct: Int) {
        guard let idx = dimmerTiles.firstIndex(where: { $0.id == tileId }) else { return }
        dimmerTiles[idx].brightnessPct = min(max(brightnessPct, 0), 100)
        lastHapticAction = .sliderDetent
    }
}

// MARK: - 7. Interactive SwiftUI Showcase & Studio View

/// Pure-SwiftUI ToggleStyle guaranteeing theme-native opaque rasterization across iOS & macOS `ImageRenderer`
/// (avoiding unstyled AppKit white chrome bleed in dark/bedtime themes) while meeting >= 44pt touch height.
public struct MultimodalSwitchToggleStyle: ToggleStyle {
    public let palette: MultimodalResolvedPalette

    public init(palette: MultimodalResolvedPalette) {
        self.palette = palette
    }

    public func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            HStack(spacing: 8) {
                configuration.label
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(palette.primaryInk.swiftUIColor())
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                Spacer(minLength: 4)
                ZStack(alignment: configuration.isOn ? .trailing : .leading) {
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(
                            configuration.isOn
                                ? palette.activeControlFill.swiftUIColor()
                                : palette.secondaryWell.swiftUIColor()
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .stroke(
                                    configuration.isOn
                                        ? palette.activeControlBorder.swiftUIColor()
                                        : palette.border.swiftUIColor(),
                                    lineWidth: palette.borderWidthPt
                                )
                        )
                        .frame(width: 40, height: 22)
                    Circle()
                        .fill(
                            configuration.isOn
                                ? palette.activeControlInk.swiftUIColor()
                                : palette.primaryInk.swiftUIColor()
                        )
                        .frame(width: 16, height: 16)
                        .padding(3)
                }
            }
            .padding(.horizontal, 10)
            .frame(minHeight: TouchZone.center.minimumTargetPt)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(palette.cardSurfaceComposited.swiftUIColor())
            )
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isButton)
        .accessibilityValue(configuration.isOn ? "On" : "Off")
    }
}

/// Interactive pure-SwiftUI Liquid Glass Tint Opacity Slider (`72%–96%` clamped, >= 48pt edge target).
public struct MultimodalGlassOpacitySlider: View {
    @Binding public var value: Double
    public let style: MultimodalVisualStyle
    public let palette: MultimodalResolvedPalette
    public let reduceTransparency: Bool
    public let increaseContrast: Bool
    public let onCommitStep: () -> Void

    public init(
        value: Binding<Double>,
        style: MultimodalVisualStyle,
        palette: MultimodalResolvedPalette,
        reduceTransparency: Bool,
        increaseContrast: Bool,
        onCommitStep: @escaping () -> Void = {}
    ) {
        self._value = value
        self.style = style
        self.palette = palette
        self.reduceTransparency = reduceTransparency
        self.increaseContrast = increaseContrast
        self.onCommitStep = onCommitStep
    }

    private var minBound: Double { 0.72 }
    private var maxBound: Double { 0.96 }

    private var effectiveDisplayValue: Double {
        MultimodalColorMetrics.clampGlassTintOpacity(
            value,
            for: style,
            reduceTransparency: reduceTransparency,
            increaseContrast: increaseContrast
        )
    }

    private var normalizedFill: CGFloat {
        if !style.isLiquidGlass || reduceTransparency {
            return 1.0
        }
        let span = max(maxBound - minBound, 0.001)
        let clamped = min(max(effectiveDisplayValue, minBound), maxBound)
        return CGFloat((clamped - minBound) / span)
    }

    public var body: some View {
        let pct = Int((effectiveDisplayValue * 100.0).rounded())
        let floorPct = Int((style.minimumGlassTintOpacity * 100.0).rounded())
        let contrastText = String(format: "%.1f:1", palette.worstTextContrast)

        HStack(spacing: 8) {
            Button {
                let next = MultimodalColorMetrics.clampGlassTintOpacity(
                    effectiveDisplayValue - 0.04,
                    for: style,
                    reduceTransparency: false,
                    increaseContrast: false
                )
                value = next
                onCommitStep()
            } label: {
                Image(systemName: "minus")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(palette.primaryInk.swiftUIColor())
                    .frame(width: 44, height: 44)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(palette.secondaryWell.swiftUIColor())
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
                    )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("multimodal_glass_opacity_minus")
            .reportHigTouchTarget(id: "multimodal_glass_opacity_minus")

            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 6) {
                    Text(style.isLiquidGlass ? "Glass Tint \(pct)%" : "Opaque Surface 100%")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(palette.primaryInk.swiftUIColor())
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text(
                        style.isLiquidGlass
                            ? "Floor \(floorPct)% · \(contrastText)"
                            : "WCAG \(contrastText)"
                    )
                    .font(.system(size: 10, weight: .semibold, design: .monospaced))
                    .foregroundStyle(palette.accentPrimary.swiftUIColor())
                    .lineLimit(1)
                }

                GeometryReader { geo in
                    let trackW = max(geo.size.width, 1)
                    let fillW = max(14, trackW * normalizedFill)
                    ZStack(alignment: .leading) {
                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                            .fill(palette.secondaryWell.swiftUIColor())
                            .overlay(
                                RoundedRectangle(cornerRadius: 5, style: .continuous)
                                    .stroke(palette.border.swiftUIColor(), lineWidth: 1)
                            )
                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                            .fill(palette.accentPrimary.swiftUIColor())
                            .frame(width: fillW)
                        Circle()
                            .fill(palette.cardSurfaceComposited.swiftUIColor())
                            .overlay(
                                Circle().stroke(palette.accentPrimary.swiftUIColor(), lineWidth: 2)
                            )
                            .frame(width: 16, height: 16)
                            .offset(x: min(max(fillW - 8, 0), trackW - 16))
                    }
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(minimumDistance: 0)
                            .onChanged { drag in
                                guard style.isLiquidGlass && !reduceTransparency else { return }
                                let fraction = min(max(Double(drag.location.x / trackW), 0.0), 1.0)
                                let raw = minBound + fraction * (maxBound - minBound)
                                value = MultimodalColorMetrics.clampGlassTintOpacity(
                                    raw,
                                    for: style,
                                    reduceTransparency: false,
                                    increaseContrast: false
                                )
                            }
                            .onEnded { _ in
                                onCommitStep()
                            }
                    )
                }
                .frame(height: 16)
            }
            .frame(minHeight: TouchZone.edge.minimumTargetPt)

            Button {
                let next = MultimodalColorMetrics.clampGlassTintOpacity(
                    effectiveDisplayValue + 0.04,
                    for: style,
                    reduceTransparency: false,
                    increaseContrast: false
                )
                value = next
                onCommitStep()
            } label: {
                Image(systemName: "plus")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(palette.primaryInk.swiftUIColor())
                    .frame(width: 44, height: 44)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(palette.secondaryWell.swiftUIColor())
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
                    )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("multimodal_glass_opacity_plus")
            .reportHigTouchTarget(id: "multimodal_glass_opacity_plus")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(palette.cardSurfaceComposited.swiftUIColor())
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
        )
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Liquid Glass Tint Opacity")
        .accessibilityValue("\(pct) percent")
    }
}

/// Shared crisp surface wrapper for all 6 multimodal use-case cards.
private struct MultimodalCardSurface<Content: View>: View {
    let useCase: MultimodalUseCaseId
    let badgeText: String
    let palette: MultimodalResolvedPalette
    @ViewBuilder let content: () -> Content

    var body: some View {
        let radius = palette.configuration.style.cardCornerRadiusPt
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: useCase.sfSymbol)
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(palette.accentPrimary.swiftUIColor())
                Text(useCase.title)
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(palette.primaryInk.swiftUIColor())
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                Spacer(minLength: 4)
                Text(badgeText)
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .foregroundStyle(palette.accentPrimary.swiftUIColor())
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(palette.secondaryWell.swiftUIColor())
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .stroke(palette.border.swiftUIColor(), lineWidth: 1)
                    )
                    .lineLimit(1)
            }

            content()
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: radius, style: .continuous)
                .fill(palette.cardSurfaceComposited.swiftUIColor())
        )
        .overlay(
            RoundedRectangle(cornerRadius: radius, style: .continuous)
                .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
        )
        .accessibilityIdentifier("multimodal_card_\(useCase.wireId)")
    }
}

// MARK: - 7A. Six Standalone Multimodal Use-Case Card Views

/// 1. Zero-Launch Live Journey / Dynamic Island Multi-Slot Card (`live_journey_glance`).
public struct LiveJourneyGlanceCardView: View {
    public let palette: MultimodalResolvedPalette
    @Binding public var pinnedSlot: Int
    public let onSelectSlot: (Int) -> Void

    public init(
        palette: MultimodalResolvedPalette,
        pinnedSlot: Binding<Int>,
        onSelectSlot: @escaping (Int) -> Void = { _ in }
    ) {
        self.palette = palette
        self._pinnedSlot = pinnedSlot
        self.onSelectSlot = onSelectSlot
    }

    public var body: some View {
        MultimodalCardSurface(
            useCase: .liveJourneyGlance,
            badgeText: "ISLAND · 0-LAUNCH",
            palette: palette
        ) {
            // Dynamic Island multi-slot telemetry pill
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("S-Bahn S7 -> Central")
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(palette.primaryInk.swiftUIColor())
                    Text("Track 4 · Departs 6m · 0\u{00A0}B Cloud")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(palette.secondaryInk.swiftUIColor())
                }
                Spacer(minLength: 4)
                VStack(alignment: .trailing, spacing: 2) {
                    Text("6m")
                        .font(.system(size: 16, weight: .heavy, design: .monospaced))
                        .foregroundStyle(palette.accentPrimary.swiftUIColor())
                    Text("ON TIME")
                        .font(.system(size: 9, weight: .bold, design: .monospaced))
                        .foregroundStyle(palette.accentSecondary.swiftUIColor())
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(palette.secondaryWell.swiftUIColor())
            )

            // Journey progress bar
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                        .fill(palette.secondaryWell.swiftUIColor())
                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                        .fill(palette.accentPrimary.swiftUIColor())
                        .frame(width: geo.size.width * 0.68)
                }
            }
            .frame(height: 6)

            // Dual Island Slot Switcher (>= 44pt center targets)
            HStack(spacing: 8) {
                slotButton(index: 0, title: "Transit · 6m", id: "live_journey_slot_0")
                slotButton(index: 1, title: "Courier · 2 stops", id: "live_journey_slot_1")
            }
        }
    }

    private func slotButton(index: Int, title: String, id: String) -> some View {
        let active = pinnedSlot == index
        return Button {
            pinnedSlot = index
            onSelectSlot(index)
        } label: {
            Text(title)
                .font(.system(size: 11, weight: .bold))
                .foregroundStyle(
                    active
                        ? palette.activeControlInk.swiftUIColor()
                        : palette.primaryInk.swiftUIColor()
                )
                .frame(maxWidth: .infinity, minHeight: TouchZone.center.minimumTargetPt)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(
                            active
                                ? palette.activeControlFill.swiftUIColor()
                                : palette.secondaryWell.swiftUIColor()
                        )
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(
                            active
                                ? palette.activeControlBorder.swiftUIColor()
                                : palette.border.swiftUIColor(),
                            lineWidth: active ? 1.5 : 1.0
                        )
                )
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
        .reportHigTouchTarget(id: id)
    }
}

/// 2. Notification Triage & 3x/Day Focus Batcher with locked high-stakes AI shield (`notification_triage_focus`).
public struct NotificationTriageFocusCardView: View {
    public let palette: MultimodalResolvedPalette
    @Binding public var selectedWindow: FocusBatchWindow
    public let heldCount: Int
    public let onSelectWindow: (FocusBatchWindow) -> Void

    public init(
        palette: MultimodalResolvedPalette,
        selectedWindow: Binding<FocusBatchWindow>,
        heldCount: Int = 14,
        onSelectWindow: @escaping (FocusBatchWindow) -> Void = { _ in }
    ) {
        self.palette = palette
        self._selectedWindow = selectedWindow
        self.heldCount = heldCount
        self.onSelectWindow = onSelectWindow
    }

    public var body: some View {
        MultimodalCardSurface(
            useCase: .notificationTriageFocus,
            badgeText: "\(heldCount) HELD",
            palette: palette
        ) {
            // Locked high-stakes shield banner
            HStack(spacing: 8) {
                Image(systemName: "lock.shield.fill")
                    .font(.system(size: 14, weight: .bold))
                    .foregroundStyle(palette.shieldAlertInk.swiftUIColor())
                VStack(alignment: .leading, spacing: 2) {
                    Text("AI Summaries Off · Locked Shield")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(palette.shieldAlertInk.swiftUIColor())
                    Text("Banking · Breaking News · Medical · Legal -> Raw Verbatim Only")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(palette.shieldAlertInk.swiftUIColor())
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(palette.shieldAlertFill.swiftUIColor())
            )
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(palette.shieldAlertInk.swiftUIColor(), lineWidth: 1)
            )

            // 3x/Day Focus Batcher Window Buttons (>= 44pt height)
            HStack(spacing: 6) {
                ForEach(FocusBatchWindow.allCases) { window in
                    let active = selectedWindow == window
                    Button {
                        selectedWindow = window
                        onSelectWindow(window)
                    } label: {
                        Text(window.rawValue)
                            .font(.system(size: 11, weight: .bold, design: .monospaced))
                            .foregroundStyle(
                                active
                                    ? palette.activeControlInk.swiftUIColor()
                                    : palette.primaryInk.swiftUIColor()
                            )
                            .frame(maxWidth: .infinity, minHeight: TouchZone.center.minimumTargetPt)
                            .background(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .fill(
                                        active
                                            ? palette.activeControlFill.swiftUIColor()
                                            : palette.secondaryWell.swiftUIColor()
                                    )
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .stroke(
                                        active
                                            ? palette.activeControlBorder.swiftUIColor()
                                            : palette.border.swiftUIColor(),
                                        lineWidth: active ? 1.5 : 1.0
                                    )
                            )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("focus_batch_window_\(window.rawValue)")
                    .reportHigTouchTarget(id: "focus_batch_window_\(window.rawValue)")
                }
            }
        }
    }
}

/// 3. Offline Voice Capture & Expressive Captions (`[JOY]`, `ALL CAPS`, waveform bar, `offline_voice_capture_studio`).
public struct OfflineVoiceCaptureCardView: View {
    public let palette: MultimodalResolvedPalette
    @Binding public var isRecording: Bool
    public let onToggleRecord: (Bool) -> Void

    private static let waveformHeights: [CGFloat] = [
        10, 18, 28, 16, 30, 22, 12, 26, 32, 20, 14, 24, 18, 12,
    ]

    public init(
        palette: MultimodalResolvedPalette,
        isRecording: Binding<Bool>,
        onToggleRecord: @escaping (Bool) -> Void = { _ in }
    ) {
        self.palette = palette
        self._isRecording = isRecording
        self.onToggleRecord = onToggleRecord
    }

    public var body: some View {
        MultimodalCardSurface(
            useCase: .offlineVoiceCaptureStudio,
            badgeText: isRecording ? "REC · LOCAL" : "OFFLINE · 0 B",
            palette: palette
        ) {
            // Expressive Captions Strip with [JOY] + ALL CAPS emphasis
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text("[JOY]")
                        .font(.system(size: 10, weight: .heavy, design: .monospaced))
                        .foregroundStyle(palette.activeControlInk.swiftUIColor())
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            RoundedRectangle(cornerRadius: 4, style: .continuous)
                                .fill(palette.activeSuccessFill.swiftUIColor())
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 4, style: .continuous)
                                .stroke(palette.activeSuccessBorder.swiftUIColor(), lineWidth: 1)
                        )
                    Text("EXPRESSIVE CAPTIONS")
                        .font(.system(size: 10, weight: .bold, design: .monospaced))
                        .foregroundStyle(palette.secondaryInk.swiftUIColor())
                }
                Text("WE LANDED ON TIME — offline voice memo encrypted on-device.")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(palette.primaryInk.swiftUIColor())
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(9)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(palette.secondaryWell.swiftUIColor())
            )

            // Waveform bar + Record/Stop button (>= 44pt)
            HStack(spacing: 10) {
                HStack(alignment: .center, spacing: 4) {
                    ForEach(Array(Self.waveformHeights.enumerated()), id: \.offset) { idx, h in
                        RoundedRectangle(cornerRadius: 2, style: .continuous)
                            .fill(
                                (idx % 3 == 0 || isRecording)
                                    ? palette.accentPrimary.swiftUIColor()
                                    : palette.secondaryInk.swiftUIColor()
                            )
                            .frame(width: 4, height: isRecording ? h : max(8, h * 0.72))
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 34, alignment: .leading)

                Button {
                    isRecording.toggle()
                    onToggleRecord(isRecording)
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: isRecording ? "stop.fill" : "mic.fill")
                            .font(.system(size: 12, weight: .bold))
                        Text(isRecording ? "Stop" : "Capture")
                            .font(.system(size: 12, weight: .bold))
                    }
                    .foregroundStyle(
                        isRecording
                            ? palette.shieldAlertInk.swiftUIColor()
                            : palette.activeControlInk.swiftUIColor()
                    )
                    .padding(.horizontal, 12)
                    .frame(minWidth: 92, minHeight: TouchZone.center.minimumTargetPt)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(
                                isRecording
                                    ? palette.shieldAlertFill.swiftUIColor()
                                    : palette.activeControlFill.swiftUIColor()
                            )
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(
                                isRecording
                                    ? palette.shieldAlertInk.swiftUIColor()
                                    : palette.activeControlBorder.swiftUIColor(),
                                lineWidth: 1.5
                            )
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("offline_voice_capture_toggle")
                .reportHigTouchTarget(id: "offline_voice_capture_toggle")
            }
        }
    }
}

/// 4. Passkey, Express NFC / Optical QR Fallback & UWB Airlock (`sovereign_passkey_nfc_airlock`).
public struct SovereignPasskeyNfcAirlockCardView: View {
    public let palette: MultimodalResolvedPalette
    @Binding public var passkeyVerified: Bool
    public let uwbDistanceMeters: Double
    public let onVerifyPasskey: () -> Void

    private static let opticalQrMatrix: [[Int]] = [
        [1, 1, 1, 0, 1, 1, 1],
        [1, 0, 1, 1, 1, 0, 1],
        [1, 1, 1, 0, 1, 1, 1],
        [0, 1, 0, 1, 0, 1, 0],
        [1, 1, 1, 1, 0, 1, 1],
        [1, 0, 1, 0, 1, 0, 1],
        [1, 1, 1, 0, 1, 1, 1],
    ]

    public init(
        palette: MultimodalResolvedPalette,
        passkeyVerified: Binding<Bool>,
        uwbDistanceMeters: Double = 0.42,
        onVerifyPasskey: @escaping () -> Void = {}
    ) {
        self.palette = palette
        self._passkeyVerified = passkeyVerified
        self.uwbDistanceMeters = uwbDistanceMeters
        self.onVerifyPasskey = onVerifyPasskey
    }

    public var body: some View {
        MultimodalCardSurface(
            useCase: .sovereignPasskeyNfcAirlock,
            badgeText: passkeyVerified ? "UWB \(String(format: "%.2fm", uwbDistanceMeters))" : "LOCKED",
            palette: palette
        ) {
            HStack(spacing: 10) {
                // Deterministic high-contrast Optical QR Fallback matrix
                VStack(spacing: 2) {
                    ForEach(0..<Self.opticalQrMatrix.count, id: \.self) { row in
                        HStack(spacing: 2) {
                            ForEach(0..<Self.opticalQrMatrix[row].count, id: \.self) { col in
                                Rectangle()
                                    .fill(
                                        Self.opticalQrMatrix[row][col] == 1
                                            ? palette.primaryInk.swiftUIColor()
                                            : palette.cardSurfaceComposited.swiftUIColor()
                                    )
                                    .frame(width: 5, height: 5)
                            }
                        }
                    }
                }
                .padding(5)
                .background(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(palette.cardSurfaceComposited.swiftUIColor())
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .stroke(palette.border.swiftUIColor(), lineWidth: 1)
                )

                VStack(alignment: .leading, spacing: 4) {
                    Text("Hardware Passkey · Express NFC")
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(palette.primaryInk.swiftUIColor())
                    Text("Optical QR fallback armed · UWB Airlock proximity confirmed.")
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(palette.secondaryInk.swiftUIColor())
                        .fixedSize(horizontal: false, vertical: true)

                    Button {
                        passkeyVerified.toggle()
                        onVerifyPasskey()
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: passkeyVerified ? "checkmark.seal.fill" : "key.fill")
                                .font(.system(size: 12, weight: .bold))
                            Text(passkeyVerified ? "Passkey Verified" : "Authenticate Airlock")
                                .font(.system(size: 11, weight: .bold))
                        }
                        .foregroundStyle(palette.activeControlInk.swiftUIColor())
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, minHeight: TouchZone.center.minimumTargetPt)
                        .background(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .fill(
                                    passkeyVerified
                                        ? palette.activeSuccessFill.swiftUIColor()
                                        : palette.activeControlFill.swiftUIColor()
                                )
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .stroke(
                                    passkeyVerified
                                        ? palette.activeSuccessBorder.swiftUIColor()
                                        : palette.activeControlBorder.swiftUIColor(),
                                    lineWidth: 1.5
                                )
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("passkey_airlock_verify_btn")
                    .reportHigTouchTarget(id: "passkey_airlock_verify_btn")
                }
            }
        }
    }
}

/// 5. Ambient Smart Home Swipe-to-Dim Tiles (`ambient_home_routines_dock`).
public struct AmbientHomeRoutinesCardView: View {
    public let palette: MultimodalResolvedPalette
    @Binding public var tiles: [SmartHomeDimmerTile]
    public let onAdjustTile: (String, Int) -> Void

    public init(
        palette: MultimodalResolvedPalette,
        tiles: Binding<[SmartHomeDimmerTile]>,
        onAdjustTile: @escaping (String, Int) -> Void = { _, _ in }
    ) {
        self.palette = palette
        self._tiles = tiles
        self.onAdjustTile = onAdjustTile
    }

    public var body: some View {
        MultimodalCardSurface(
            useCase: .ambientHomeRoutinesDock,
            badgeText: "SWIPE-TO-DIM",
            palette: palette
        ) {
            HStack(spacing: 8) {
                ForEach(tiles) { tile in
                    dimmerTileView(tile)
                }
            }
        }
    }

    private func dimmerTileView(_ tile: SmartHomeDimmerTile) -> some View {
        let fraction = CGFloat(tile.brightnessPct) / 100.0
        return Button {
            let next = tile.brightnessPct >= 90 ? 15 : min(tile.brightnessPct + 25, 100)
            onAdjustTile(tile.id, next)
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 4) {
                    Image(systemName: tile.sfSymbol)
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(palette.accentPrimary.swiftUIColor())
                    Spacer(minLength: 2)
                    Text("\(tile.brightnessPct)%")
                        .font(.system(size: 11, weight: .bold, design: .monospaced))
                        .foregroundStyle(palette.primaryInk.swiftUIColor())
                }
                Text(tile.roomName)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(palette.secondaryInk.swiftUIColor())
                    .lineLimit(1)
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        RoundedRectangle(cornerRadius: 3, style: .continuous)
                            .fill(palette.cardSurfaceComposited.swiftUIColor())
                        RoundedRectangle(cornerRadius: 3, style: .continuous)
                            .fill(palette.accentPrimary.swiftUIColor())
                            .frame(width: max(6, geo.size.width * fraction))
                    }
                }
                .frame(height: 6)
            }
            .padding(8)
            .frame(maxWidth: .infinity, minHeight: TouchZone.center.minimumTargetPt + 12, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(palette.secondaryWell.swiftUIColor())
            )
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(palette.border.swiftUIColor(), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("ambient_dimmer_\(tile.id)")
        .reportHigTouchTarget(id: "ambient_dimmer_\(tile.id)")
    }
}

/// 6. Curb-Cut Sensory Companion (`curb_cut_sensory_companion`).
public struct CurbCutSensoryCompanionCardView: View {
    public let palette: MultimodalResolvedPalette
    @Binding public var sensory: CurbCutSensoryState
    public let onToggleBedtimeGrayscale: (Bool) -> Void

    public init(
        palette: MultimodalResolvedPalette,
        sensory: Binding<CurbCutSensoryState>,
        onToggleBedtimeGrayscale: @escaping (Bool) -> Void = { _ in }
    ) {
        self.palette = palette
        self._sensory = sensory
        self.onToggleBedtimeGrayscale = onToggleBedtimeGrayscale
    }

    public var body: some View {
        MultimodalCardSurface(
            useCase: .curbCutSensoryCompanion,
            badgeText: "CURB-CUT A11Y",
            palette: palette
        ) {
            LazyVGrid(
                columns: [
                    GridItem(.flexible(), spacing: 6),
                    GridItem(.flexible(), spacing: 6),
                ],
                spacing: 6
            ) {
                companionChip(
                    id: "sensory_expressive_captions",
                    title: "Captions",
                    symbol: "captions.bubble.fill",
                    active: sensory.expressiveCaptionsEnabled
                ) {
                    sensory.expressiveCaptionsEnabled.toggle()
                }
                companionChip(
                    id: "sensory_vehicle_motion",
                    title: "Motion Cues",
                    symbol: "car.fill",
                    active: sensory.vehicleMotionCuesEnabled
                ) {
                    sensory.vehicleMotionCuesEnabled.toggle()
                }
                companionChip(
                    id: "sensory_sound_alerts",
                    title: "Sound/Name",
                    symbol: "ear.fill",
                    active: sensory.soundAndNameAlertsEnabled
                ) {
                    sensory.soundAndNameAlertsEnabled.toggle()
                }
                companionChip(
                    id: "sensory_bedtime_grayscale",
                    title: "Bedtime Gray",
                    symbol: "bed.double.fill",
                    active: sensory.bedtimeGrayscaleActive
                ) {
                    sensory.bedtimeGrayscaleActive.toggle()
                    onToggleBedtimeGrayscale(sensory.bedtimeGrayscaleActive)
                }
            }
        }
    }

    private func companionChip(
        id: String,
        title: String,
        symbol: String,
        active: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: symbol)
                    .font(.system(size: 11, weight: .bold))
                Text(title)
                    .font(.system(size: 11, weight: .bold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .foregroundStyle(
                active
                    ? palette.activeControlInk.swiftUIColor()
                    : palette.primaryInk.swiftUIColor()
            )
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, minHeight: TouchZone.center.minimumTargetPt)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(
                        active
                            ? palette.activeControlFill.swiftUIColor()
                            : palette.secondaryWell.swiftUIColor()
                    )
            )
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(
                        active
                            ? palette.activeControlBorder.swiftUIColor()
                            : palette.border.swiftUIColor(),
                        lineWidth: active ? 1.5 : 1.0
                    )
            )
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
        .reportHigTouchTarget(id: id)
    }
}

// MARK: - 7B. Thumb-Arc Bottom Search & Quick-Action Bar

/// Hoober thumb-arc bottom command bar: edge search pill >= 48pt, corner buttons >= 52pt x 52pt.
public struct MultimodalThumbArcBottomBar: View {
    public let palette: MultimodalResolvedPalette
    public let isNight: Bool
    public let isRecordingVoice: Bool
    public let onVoiceTap: () -> Void
    public let onSearchTap: () -> Void
    public let onDayNightFlipTap: () -> Void

    public init(
        palette: MultimodalResolvedPalette,
        isNight: Bool,
        isRecordingVoice: Bool,
        onVoiceTap: @escaping () -> Void,
        onSearchTap: @escaping () -> Void,
        onDayNightFlipTap: @escaping () -> Void
    ) {
        self.palette = palette
        self.isNight = isNight
        self.isRecordingVoice = isRecordingVoice
        self.onVoiceTap = onVoiceTap
        self.onSearchTap = onSearchTap
        self.onDayNightFlipTap = onDayNightFlipTap
    }

    public var body: some View {
        HStack(spacing: 10) {
            // Leading corner quick-action (>= 52pt x 52pt)
            Button(action: onVoiceTap) {
                Image(systemName: isRecordingVoice ? "stop.fill" : "mic.fill")
                    .font(.system(size: 17, weight: .bold))
                    .foregroundStyle(
                        isRecordingVoice
                            ? palette.shieldAlertInk.swiftUIColor()
                            : palette.activeControlInk.swiftUIColor()
                    )
                    .frame(
                        width: TouchZone.corner.minimumTargetPt,
                        height: TouchZone.corner.minimumTargetPt
                    )
                    .background(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(
                                isRecordingVoice
                                    ? palette.shieldAlertFill.swiftUIColor()
                                    : palette.activeControlFill.swiftUIColor()
                            )
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .stroke(
                                isRecordingVoice
                                    ? palette.shieldAlertInk.swiftUIColor()
                                    : palette.activeControlBorder.swiftUIColor(),
                                lineWidth: 1.5
                            )
                    )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("thumb_arc_corner_voice_btn")
            .reportHigTouchTarget(id: "thumb_arc_corner_voice_btn")

            // Center-edge search action bar (>= 48pt height)
            Button(action: onSearchTap) {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 14, weight: .bold))
                        .foregroundStyle(palette.accentPrimary.swiftUIColor())
                    Text("Search offline actions & routines...")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(palette.secondaryInk.swiftUIColor())
                        .lineLimit(1)
                        .minimumScaleFactor(0.85)
                    Spacer(minLength: 4)
                }
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, minHeight: TouchZone.edge.minimumTargetPt)
                .background(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .fill(palette.secondaryWell.swiftUIColor())
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
                )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("thumb_arc_edge_search_btn")
            .reportHigTouchTarget(id: "thumb_arc_edge_search_btn")

            // Trailing corner Day/Night flip action (>= 52pt x 52pt)
            Button(action: onDayNightFlipTap) {
                Image(systemName: isNight ? "sun.max.fill" : "moon.stars.fill")
                    .font(.system(size: 17, weight: .bold))
                    .foregroundStyle(palette.primaryInk.swiftUIColor())
                    .frame(
                        width: TouchZone.corner.minimumTargetPt,
                        height: TouchZone.corner.minimumTargetPt
                    )
                    .background(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(palette.secondaryWell.swiftUIColor())
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .stroke(palette.border.swiftUIColor(), lineWidth: palette.borderWidthPt)
                    )
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("thumb_arc_corner_polarity_btn")
            .reportHigTouchTarget(id: "thumb_arc_corner_polarity_btn")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, minHeight: TouchZone.corner.minimumTargetPt + 16)
        .background(palette.bottomBarSurface.swiftUIColor())
        .overlay(alignment: .top) {
            Rectangle()
                .fill(palette.border.swiftUIColor())
                .frame(height: 1)
        }
    }
}

// MARK: - 7C. Main Interactive Multimodal Showcase & Studio View

/// Interactive Day/Night/Glass/Expressive/Bedtime/E-Ink Studio showcasing all 6 High-Impact Multimodal Use Cases
/// with adaptive Compact (375pt), Flagship (402pt), and Tablet Bento (834pt) layout and Thumb-Arc controls.
public struct MultimodalHighImpactStudioView: View {
    @State private var studioState: MultimodalStudioState
    @State private var hapticTriggerCount: Int = 0
    @State private var activeSensoryFeedback: SensoryFeedback = .selection

    public let viewportWidthOverride: CGFloat?
    public let scrollable: Bool

    public init(
        initialConfiguration: MultimodalStyleConfiguration = MultimodalStyleConfiguration(),
        viewportWidthOverride: CGFloat? = nil,
        scrollable: Bool = true
    ) {
        self._studioState = State(initialValue: MultimodalStudioState(configuration: initialConfiguration))
        self.viewportWidthOverride = viewportWidthOverride
        self.scrollable = scrollable
    }

    public init(
        initialState: MultimodalStudioState,
        viewportWidthOverride: CGFloat? = nil,
        scrollable: Bool = true
    ) {
        self._studioState = State(initialValue: initialState)
        self.viewportWidthOverride = viewportWidthOverride
        self.scrollable = scrollable
    }

    private var palette: MultimodalResolvedPalette {
        studioState.configuration.resolvedPalette
    }

    private var style: MultimodalVisualStyle {
        studioState.configuration.style
    }

    private var columnCount: Int {
        MultimodalViewportResolver.resolveColumnCount(widthPt: viewportWidthOverride ?? 375)
    }

    public var body: some View {
        let p = palette
        VStack(spacing: 0) {
            if scrollable {
                ScrollView(.vertical, showsIndicators: false) {
                    mainBodyStack(palette: p)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                mainBodyStack(palette: p)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                    .clipped()
            }

            MultimodalThumbArcBottomBar(
                palette: p,
                isNight: style.isNight,
                isRecordingVoice: studioState.isRecordingOfflineVoice,
                onVoiceTap: {
                    studioState.isRecordingOfflineVoice.toggle()
                    fireHaptic(studioState.isRecordingOfflineVoice ? .voiceCaptureStart : .voiceCaptureStop)
                },
                onSearchTap: {
                    fireHaptic(.genericTap)
                },
                onDayNightFlipTap: {
                    withAnimation(style.defaultSpringPreset.swiftUIAnimation(reduceMotion: studioState.configuration.reduceMotion, style: style)) {
                        studioState.selectStyle(style.counterpartDayNight())
                    }
                    fireHaptic(.genericTap)
                }
            )
        }
        .background(p.canvas.swiftUIColor())
        .sensoryFeedback(activeSensoryFeedback, trigger: hapticTriggerCount)
        .accessibilityIdentifier("multimodal_high_impact_studio_root")
    }

    private func mainBodyStack(palette p: MultimodalResolvedPalette) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            headerBand(palette: p)
            stylePickerGrid(palette: p)
            glassAndAccessibilityControls(palette: p)
            useCaseCardsSection(palette: p)
        }
        .padding(.horizontal, 12)
        .padding(.top, 10)
        .padding(.bottom, 10)
    }

    private func headerBand(palette p: MultimodalResolvedPalette) -> some View {
        HStack(spacing: 8) {
            Image(systemName: style.sfSymbol)
                .font(.system(size: 15, weight: .bold))
                .foregroundStyle(p.accentPrimary.swiftUIColor())
            VStack(alignment: .leading, spacing: 2) {
                Text(style.displayName)
                    .font(.system(size: 15, weight: .heavy))
                    .foregroundStyle(p.primaryInk.swiftUIColor())
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                Text(style.subtitle)
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(p.secondaryInk.swiftUIColor())
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            Spacer(minLength: 4)
            Text(style.isNight ? "NIGHT" : "DAY")
                .font(.system(size: 10, weight: .heavy, design: .monospaced))
                .foregroundStyle(p.activeControlInk.swiftUIColor())
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(p.activeControlFill.swiftUIColor())
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .stroke(p.activeControlBorder.swiftUIColor(), lineWidth: 1)
                )
        }
    }

    private func stylePickerGrid(palette p: MultimodalResolvedPalette) -> some View {
        let cols = columnCount == 2 ? 6 : 3
        let gridCols = Array(repeating: GridItem(.flexible(), spacing: 6), count: cols)
        return LazyVGrid(columns: gridCols, spacing: 6) {
            ForEach(MultimodalVisualStyle.allCases) { preset in
                let selected = preset == style
                Button {
                    withAnimation(preset.defaultSpringPreset.swiftUIAnimation(reduceMotion: studioState.configuration.reduceMotion, style: preset)) {
                        studioState.selectStyle(preset)
                    }
                    fireHaptic(.genericTap)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: preset.sfSymbol)
                            .font(.system(size: 10, weight: .bold))
                        Text(preset.shortLabel)
                            .font(.system(size: 10, weight: .bold))
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                    }
                    .foregroundStyle(
                        selected
                            ? p.activeControlInk.swiftUIColor()
                            : p.primaryInk.swiftUIColor()
                    )
                    .padding(.horizontal, 6)
                    .frame(maxWidth: .infinity, minHeight: TouchZone.center.minimumTargetPt)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(
                                selected
                                    ? p.activeControlFill.swiftUIColor()
                                    : p.cardSurfaceComposited.swiftUIColor()
                            )
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .stroke(
                                selected ? p.activeControlBorder.swiftUIColor() : p.border.swiftUIColor(),
                                lineWidth: selected ? max(p.borderWidthPt, 1.5) : p.borderWidthPt
                            )
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("style_picker_\(preset.wireId)")
                .reportHigTouchTarget(id: "style_picker_\(preset.wireId)")
            }
        }
    }

    private func glassAndAccessibilityControls(palette p: MultimodalResolvedPalette) -> some View {
        VStack(spacing: 8) {
            MultimodalGlassOpacitySlider(
                value: Binding(
                    get: { studioState.configuration.requestedGlassTintOpacity },
                    set: { studioState.setGlassTintOpacity($0) }
                ),
                style: style,
                palette: p,
                reduceTransparency: studioState.configuration.reduceTransparency,
                increaseContrast: studioState.configuration.increaseContrast,
                onCommitStep: {
                    fireHaptic(.sliderDetent)
                }
            )

            HStack(spacing: 8) {
                Toggle(
                    "Reduce Transp.",
                    isOn: Binding(
                        get: { studioState.configuration.reduceTransparency },
                        set: { newValue in
                            studioState.configuration.reduceTransparency = newValue
                            fireHaptic(.toggleSwitch)
                        }
                    )
                )
                .toggleStyle(MultimodalSwitchToggleStyle(palette: p))
                .accessibilityIdentifier("toggle_reduce_transparency")
                .reportHigTouchTarget(id: "toggle_reduce_transparency")

                Toggle(
                    "High Contrast",
                    isOn: Binding(
                        get: { studioState.configuration.increaseContrast },
                        set: { newValue in
                            studioState.configuration.increaseContrast = newValue
                            fireHaptic(.toggleSwitch)
                        }
                    )
                )
                .toggleStyle(MultimodalSwitchToggleStyle(palette: p))
                .accessibilityIdentifier("toggle_increase_contrast")
                .reportHigTouchTarget(id: "toggle_increase_contrast")
            }
        }
    }

    @ViewBuilder
    private func useCaseCardsSection(palette p: MultimodalResolvedPalette) -> some View {
        if columnCount == 2 {
            // Adaptive Tablet 834pt 2-Column Bento Grid
            HStack(alignment: .top, spacing: 10) {
                VStack(spacing: 10) {
                    card1LiveJourney(palette: p)
                    card3OfflineVoice(palette: p)
                    card5AmbientHome(palette: p)
                }
                .frame(maxWidth: .infinity)

                VStack(spacing: 10) {
                    card2NotificationTriage(palette: p)
                    card4PasskeyAirlock(palette: p)
                    card6CurbCutCompanion(palette: p)
                }
                .frame(maxWidth: .infinity)
            }
        } else {
            // Compact 375pt & Flagship 402pt single-column stack
            VStack(spacing: 10) {
                card1LiveJourney(palette: p)
                card2NotificationTriage(palette: p)
                card3OfflineVoice(palette: p)
                card4PasskeyAirlock(palette: p)
                card5AmbientHome(palette: p)
                card6CurbCutCompanion(palette: p)
            }
        }
    }

    private func card1LiveJourney(palette p: MultimodalResolvedPalette) -> some View {
        LiveJourneyGlanceCardView(
            palette: p,
            pinnedSlot: $studioState.journeyPinnedSlot,
            onSelectSlot: { _ in fireHaptic(.genericTap) }
        )
    }

    private func card2NotificationTriage(palette p: MultimodalResolvedPalette) -> some View {
        NotificationTriageFocusCardView(
            palette: p,
            selectedWindow: $studioState.selectedFocusWindow,
            heldCount: studioState.heldNotificationsCount,
            onSelectWindow: { _ in fireHaptic(.genericTap) }
        )
    }

    private func card3OfflineVoice(palette p: MultimodalResolvedPalette) -> some View {
        OfflineVoiceCaptureCardView(
            palette: p,
            isRecording: $studioState.isRecordingOfflineVoice,
            onToggleRecord: { rec in fireHaptic(rec ? .voiceCaptureStart : .voiceCaptureStop) }
        )
    }

    private func card4PasskeyAirlock(palette p: MultimodalResolvedPalette) -> some View {
        SovereignPasskeyNfcAirlockCardView(
            palette: p,
            passkeyVerified: $studioState.passkeyVerified,
            uwbDistanceMeters: studioState.uwbDistanceMeters,
            onVerifyPasskey: {
                fireHaptic(studioState.passkeyVerified ? .passkeyAuthVerified : .genericTap)
            }
        )
    }

    private func card5AmbientHome(palette p: MultimodalResolvedPalette) -> some View {
        AmbientHomeRoutinesCardView(
            palette: p,
            tiles: $studioState.dimmerTiles,
            onAdjustTile: { id, pct in
                studioState.setDimmer(tileId: id, brightnessPct: pct)
                fireHaptic(.sliderDetent)
            }
        )
    }

    private func card6CurbCutCompanion(palette p: MultimodalResolvedPalette) -> some View {
        CurbCutSensoryCompanionCardView(
            palette: p,
            sensory: $studioState.sensoryCompanion,
            onToggleBedtimeGrayscale: { active in
                if active {
                    studioState.selectStyle(.bedtimeGrayscaleCircadianNight)
                } else {
                    studioState.selectStyle(.tintedLiquidGlassDay)
                }
                fireHaptic(.toggleSwitch)
            }
        )
    }

    private func fireHaptic(_ action: SemanticHapticAction) {
        studioState.lastHapticAction = action
        let cue = SemanticHapticContract.canonicalCue(for: action)
        if let sf = cue.swiftUISensoryFeedback {
            activeSensoryFeedback = sf
            hapticTriggerCount += 1
        }
    }
}

/// Deliberate 1.5:1 translucent Glass beta legibility failure fixture used as a negative control
/// to prove `MultimodalPixelVisualOracle` rejects unreadable low-contrast glass renders.
public struct MultimodalDeliberateLowContrastGlassFixture: View {
    public init() {}

    public var body: some View {
        let backdrop = MultimodalRgb(r8: 214, g8: 222, b8: 230)
        // Low-opacity glass wash + pale gray ink yielding ~1.5:1 contrast
        let weakGlass = MultimodalColorMetrics.alphaComposite(
            foreground: MultimodalRgb(r8: 236, g8: 240, b8: 245),
            alpha: 0.22,
            over: backdrop
        )
        let weakInk = MultimodalRgb(r8: 176, g8: 184, b8: 192)

        VStack(alignment: .leading, spacing: 10) {
            Text("Unclamped 22% Translucent Glass Beta")
                .font(.system(size: 16, weight: .bold))
                .foregroundStyle(weakInk.swiftUIColor())
            Text("Deliberate ~1.5:1 legibility failure negative control fixture.")
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(weakInk.swiftUIColor())
            HStack(spacing: 8) {
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(backdrop.swiftUIColor())
                    .frame(height: 36)
                    .overlay(
                        Text("Low-Contrast CTA")
                            .font(.system(size: 12, weight: .bold))
                            .foregroundStyle(weakInk.swiftUIColor())
                    )
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(weakGlass.swiftUIColor())
    }
}

// MARK: - 8. Pixel-Level Visual Validation Oracle

public enum MultimodalOracleViewport: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case compact375 = "compact_375x812"
    case flagship402 = "flagship_402x874"
    case tablet834 = "tablet_834x1194"

    public var id: String { rawValue }

    public var size: CGSize {
        switch self {
        case .compact375: return CGSize(width: 375, height: 812)
        case .flagship402: return CGSize(width: 402, height: 874)
        case .tablet834: return CGSize(width: 834, height: 1194)
        }
    }

    public var expectedColumns: Int {
        MultimodalViewportResolver.resolveColumnCount(widthPt: size.width)
    }
}

/// Measured pixel-level telemetry extracted directly from an RGBA8 rendered `CGImage`.
public struct MultimodalPixelMetrics: Equatable, Sendable {
    public let widthPx: Int
    public let heightPx: Int
    public let scale: CGFloat
    public let totalPixels: Int
    public let minAlpha: UInt8
    public let nonOpaquePixelCount: Int
    public let opaquePixelFraction: Double
    public let p05Luminance: Double
    public let p10Luminance: Double
    public let p50Luminance: Double
    public let p90Luminance: Double
    public let p95Luminance: Double
    public let p99Luminance: Double
    public let meanLuminance: Double
    public let dominantBackgroundLuminance: Double
    public let glarePixelFraction: Double
    public let globalQuantileContrastP95P10: Double
    public let globalExtremalContrastP99P05: Double
    public let localWindowMedianContrast: Double
    public let localWindowP90Contrast: Double
    public let activeContrastWindowCount: Int
    public let distinctColorBucketCount: Int
    public let meanChromaSpreadByte: Double
    public let meanChromaSpreadNormalized: Double
    public let pixelSha256Hex: String

    public var effectiveRenderedContrast: Double {
        activeContrastWindowCount > 0 ? localWindowP90Contrast : globalExtremalContrastP99P05
    }
}

public enum MultimodalPixelAuditViolation: Equatable, Sendable {
    case nonOpaquePixels(nonOpaqueCount: Int, minAlpha: UInt8)
    case blankOrLowDiversityFrame(distinctBuckets: Int, requiredMinimum: Int)
    case nightMedianLuminanceTooBright(p50: Double, limit: Double)
    case nightDominantBackgroundTooBright(dominant: Double, limit: Double)
    case nightGlareP95TooBright(p95: Double, limit: Double)
    case nightGlareFractionExceeded(fraction: Double, limit: Double)
    case daySurfaceTooDark(p50: Double, requiredMinimum: Double)
    case renderedContrastTooLow(measured: Double, requiredMinimum: Double)
    case bedtimeGrayscaleChromaExceeded(meanNormalizedSpread: Double, limit: Double)
}

public struct MultimodalPixelAuditResult: Equatable, Sendable {
    public let style: MultimodalVisualStyle
    public let metrics: MultimodalPixelMetrics
    public let violations: [MultimodalPixelAuditViolation]

    public var passed: Bool { violations.isEmpty }
}

/// Renders real SwiftUI views to 2x Retina RGBA8 bitmaps and audits actual rendered pixels
/// for anti-blinding nocturnal luminance, foreground/background contrast, alpha opacity,
/// color diversity, bedtime grayscale achromaticity, and SHA-256 visual distinctness.
public enum MultimodalPixelVisualOracle {
    /// Renders any SwiftUI view at explicit viewport dimensions and scale into a `CGImage`.
    @MainActor
    public static func renderToCGImage<V: View>(
        _ view: V,
        size: CGSize,
        scale: CGFloat = 2.0
    ) -> CGImage? {
        let hosted = view
            .frame(width: size.width, height: size.height, alignment: .topLeading)
            .clipped()
        let renderer = ImageRenderer(content: hosted)
        renderer.scale = scale
        renderer.proposedSize = ProposedViewSize(size)
        return renderer.cgImage
    }

    /// Extracts RGBA8 pixels in sRGB space and computes luminance quantiles, local contrast windows,
    /// chroma spread, alpha opacity, quantized color diversity, and SHA-256 pixel digest.
    public static func analyzePixels(cgImage: CGImage, scale: CGFloat = 2.0) -> MultimodalPixelMetrics? {
        let width = cgImage.width
        let height = cgImage.height
        guard width > 0, height > 0 else { return nil }

        let bytesPerRow = width * 4
        let byteCount = bytesPerRow * height
        var rgba = [UInt8](repeating: 0, count: byteCount)

        guard let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(
                  data: &rgba,
                  width: width,
                  height: height,
                  bitsPerComponent: 8,
                  bytesPerRow: bytesPerRow,
                  space: colorSpace,
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
              )
        else {
            return nil
        }

        ctx.clear(CGRect(x: 0, y: 0, width: width, height: height))
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))

        let totalPixels = width * height
        let lut = MultimodalColorMetrics.srgbByteToLinearLUT

        // 10,001-bucket exact luminance histogram (`0.0000` ... `1.0000`)
        let histSize = 10_001
        var lumHist = [Int](repeating: 0, count: histSize)

        // 5-bit per channel RGB diversity set (32^3 = 32,768 buckets)
        var colorBuckets = [Bool](repeating: false, count: 32_768)
        var distinctColorBucketCount = 0

        // Local 16x16px contrast tile extrema (`minLum`, `maxLum`)
        let tileSize = 16
        let tilesX = max(1, (width + tileSize - 1) / tileSize)
        let tilesY = max(1, (height + tileSize - 1) / tileSize)
        let tileCount = tilesX * tilesY
        var tileMinLum = [Double](repeating: 1.0, count: tileCount)
        var tileMaxLum = [Double](repeating: 0.0, count: tileCount)

        var minAlpha: UInt8 = 255
        var nonOpaquePixelCount = 0
        var sumLuminance = 0.0
        var glarePixelCount = 0
        var sumChromaByte: Int64 = 0

        rgba.withUnsafeBufferPointer { buf in
            guard let base = buf.baseAddress else { return }
            for y in 0..<height {
                let tileRowOffset = (y / tileSize) * tilesX
                let rowByteOffset = y * bytesPerRow
                for x in 0..<width {
                    let idx = rowByteOffset + x * 4
                    let r = base[idx]
                    let g = base[idx + 1]
                    let b = base[idx + 2]
                    let a = base[idx + 3]

                    if a < minAlpha { minAlpha = a }
                    if a != 255 { nonOpaquePixelCount += 1 }

                    let lum = 0.2126 * lut[Int(r)] + 0.7152 * lut[Int(g)] + 0.0722 * lut[Int(b)]
                    sumLuminance += lum
                    if lum > 0.85 { glarePixelCount += 1 }

                    let histIdx = min(max(Int((lum * 10_000.0).rounded()), 0), 10_000)
                    lumHist[histIdx] += 1

                    let bucketIdx = (Int(r >> 3) << 10) | (Int(g >> 3) << 5) | Int(b >> 3)
                    if !colorBuckets[bucketIdx] {
                        colorBuckets[bucketIdx] = true
                        distinctColorBucketCount += 1
                    }

                    sumChromaByte += Int64(abs(Int(r) - Int(g)) + abs(Int(g) - Int(b)))

                    let tileIdx = tileRowOffset + (x / tileSize)
                    if lum < tileMinLum[tileIdx] { tileMinLum[tileIdx] = lum }
                    if lum > tileMaxLum[tileIdx] { tileMaxLum[tileIdx] = lum }
                }
            }
        }

        func quantile(_ q: Double) -> Double {
            let target = max(1, Int((Double(totalPixels) * q).rounded(.up)))
            var cumulative = 0
            for i in 0..<histSize {
                cumulative += lumHist[i]
                if cumulative >= target {
                    return Double(i) / 10_000.0
                }
            }
            return 1.0
        }

        // Dominant background luminance (mode over 200-bin coarse luminance histogram)
        var coarseHist = [Int](repeating: 0, count: 201)
        for i in 0..<histSize {
            coarseHist[i / 50] += lumHist[i]
        }
        var bestCoarseBin = 0
        var bestCoarseCount = -1
        for bin in 0..<coarseHist.count {
            if coarseHist[bin] > bestCoarseCount {
                bestCoarseCount = coarseHist[bin]
                bestCoarseBin = bin
            }
        }
        let dominantBackgroundLuminance = (Double(bestCoarseBin) * 50.0 + 25.0) / 10_000.0

        // Local contrast across active content tiles (delta luminance >= 0.04)
        var activeContrasts: [Double] = []
        activeContrasts.reserveCapacity(tileCount / 2)
        for idx in 0..<tileCount {
            let lo = tileMinLum[idx]
            let hi = tileMaxLum[idx]
            if hi - lo >= 0.04 {
                activeContrasts.append(MultimodalColorMetrics.contrastRatio(luminanceA: hi, luminanceB: lo))
            }
        }
        activeContrasts.sort()

        let localMedian: Double
        let localP90: Double
        if activeContrasts.isEmpty {
            localMedian = 1.0
            localP90 = 1.0
        } else {
            localMedian = activeContrasts[activeContrasts.count / 2]
            let p90Idx = min(activeContrasts.count - 1, Int((Double(activeContrasts.count) * 0.90).rounded(.down)))
            localP90 = activeContrasts[p90Idx]
        }

        let p05 = quantile(0.05)
        let p10 = quantile(0.10)
        let p50 = quantile(0.50)
        let p90 = quantile(0.90)
        let p95 = quantile(0.95)
        let p99 = quantile(0.99)
        let meanLum = sumLuminance / Double(totalPixels)
        let glareFraction = Double(glarePixelCount) / Double(totalPixels)
        let meanChromaByte = Double(sumChromaByte) / Double(totalPixels)
        let meanChromaNormalized = meanChromaByte / 255.0

        let digest = SHA256.hash(data: rgba)
        let shaHex = digest.map { String(format: "%02x", $0) }.joined()

        return MultimodalPixelMetrics(
            widthPx: width,
            heightPx: height,
            scale: scale,
            totalPixels: totalPixels,
            minAlpha: minAlpha,
            nonOpaquePixelCount: nonOpaquePixelCount,
            opaquePixelFraction: Double(totalPixels - nonOpaquePixelCount) / Double(totalPixels),
            p05Luminance: p05,
            p10Luminance: p10,
            p50Luminance: p50,
            p90Luminance: p90,
            p95Luminance: p95,
            p99Luminance: p99,
            meanLuminance: meanLum,
            dominantBackgroundLuminance: dominantBackgroundLuminance,
            glarePixelFraction: glareFraction,
            globalQuantileContrastP95P10: MultimodalColorMetrics.contrastRatio(luminanceA: p95, luminanceB: p10),
            globalExtremalContrastP99P05: MultimodalColorMetrics.contrastRatio(luminanceA: p99, luminanceB: p05),
            localWindowMedianContrast: localMedian,
            localWindowP90Contrast: localP90,
            activeContrastWindowCount: activeContrasts.count,
            distinctColorBucketCount: distinctColorBucketCount,
            meanChromaSpreadByte: meanChromaByte,
            meanChromaSpreadNormalized: meanChromaNormalized,
            pixelSha256Hex: shaHex
        )
    }

    /// Evaluates extracted RGBA pixel metrics against all visual safety, contrast, chroma, and opacity gates.
    public static func evaluate(
        metrics: MultimodalPixelMetrics,
        for style: MultimodalVisualStyle,
        sunriseWarmRamp: Double = 0.0,
        minimumColorBuckets: Int = 8,
        minimumRenderedContrast: Double = 4.5
    ) -> MultimodalPixelAuditResult {
        var violations: [MultimodalPixelAuditViolation] = []

        // 1. Opaque Alpha Gate (alpha == 255 on every pixel)
        if metrics.nonOpaquePixelCount > 0 || metrics.minAlpha < 255 {
            violations.append(
                .nonOpaquePixels(nonOpaqueCount: metrics.nonOpaquePixelCount, minAlpha: metrics.minAlpha)
            )
        }

        // 2. Non-blank / Color Bucket Diversity Gate
        if metrics.distinctColorBucketCount < minimumColorBuckets {
            violations.append(
                .blankOrLowDiversityFrame(
                    distinctBuckets: metrics.distinctColorBucketCount,
                    requiredMinimum: minimumColorBuckets
                )
            )
        }

        // 3. Rendered Pixel Luminance Anti-Blinding Gate
        if style.isNight {
            if metrics.p50Luminance > 0.04 {
                violations.append(.nightMedianLuminanceTooBright(p50: metrics.p50Luminance, limit: 0.04))
            }
            if metrics.dominantBackgroundLuminance > 0.06 {
                violations.append(
                    .nightDominantBackgroundTooBright(
                        dominant: metrics.dominantBackgroundLuminance,
                        limit: 0.06
                    )
                )
            }
            if metrics.p95Luminance >= 0.35 {
                violations.append(.nightGlareP95TooBright(p95: metrics.p95Luminance, limit: 0.35))
            }
            if metrics.glarePixelFraction >= 0.02 {
                violations.append(.nightGlareFractionExceeded(fraction: metrics.glarePixelFraction, limit: 0.02))
            }
        } else {
            let dayFloor = style == .archivalEInkSunlightDay ? 0.88 : 0.70
            if metrics.p50Luminance < dayFloor {
                violations.append(.daySurfaceTooDark(p50: metrics.p50Luminance, requiredMinimum: dayFloor))
            }
        }

        // 4. Rendered Foreground-vs-Background Contrast Audit
        let effectiveContrast = metrics.effectiveRenderedContrast
        if effectiveContrast < minimumRenderedContrast {
            violations.append(
                .renderedContrastTooLow(
                    measured: effectiveContrast,
                    requiredMinimum: minimumRenderedContrast
                )
            )
        }

        // 5. Bedtime Grayscale Circadian Achromaticity Gate (when sunrise ramp is off)
        if style.isGrayscaleCircadian && sunriseWarmRamp <= 0.001 {
            let chromaLimit = 12.0 / 255.0
            if metrics.meanChromaSpreadNormalized > chromaLimit {
                violations.append(
                    .bedtimeGrayscaleChromaExceeded(
                        meanNormalizedSpread: metrics.meanChromaSpreadNormalized,
                        limit: chromaLimit
                    )
                )
            }
        }

        return MultimodalPixelAuditResult(
            style: style,
            metrics: metrics,
            violations: violations
        )
    }

    @MainActor
    public static func renderAndAudit<V: View>(
        _ view: V,
        size: CGSize,
        style: MultimodalVisualStyle,
        sunriseWarmRamp: Double = 0.0,
        scale: CGFloat = 2.0,
        minimumColorBuckets: Int = 8,
        minimumRenderedContrast: Double = 4.5
    ) -> MultimodalPixelAuditResult? {
        guard let cg = renderToCGImage(view, size: size, scale: scale),
              let metrics = analyzePixels(cgImage: cg, scale: scale)
        else {
            return nil
        }
        return evaluate(
            metrics: metrics,
            for: style,
            sunriseWarmRamp: sunriseWarmRamp,
            minimumColorBuckets: minimumColorBuckets,
            minimumRenderedContrast: minimumRenderedContrast
        )
    }

    public enum ColorVisionDeficiency: String, CaseIterable, Sendable {
        case deuteranopia
        case protanopia
        case tritanopia

        var matrix: (Double, Double, Double, Double, Double, Double, Double, Double, Double) {
            switch self {
            case .deuteranopia:
                return (0.367322, 0.860646, -0.227968, 0.280085, 0.672501, 0.047413, -0.011820, 0.042940, 0.968881)
            case .protanopia:
                return (0.152286, 1.052583, -0.204868, 0.114503, 0.786281, 0.099216, -0.003882, -0.048116, 1.051998)
            case .tritanopia:
                return (1.255528, -0.076749, -0.178779, -0.078411, 0.930809, 0.147602, 0.004733, 0.691367, 0.303900)
            }
        }
    }

    public struct ColorVisionDeficiencyAuditResult: Equatable, Sendable {
        public let profile: ColorVisionDeficiency
        public let p50Luminance: Double
        public let renderedContrastRatio: Double
        public let glareFraction: Double
        public let passed: Bool
        public let failures: [String]
    }

    /// Evaluates a rendered CGImage under Machado (2009) severity-1.0 dichromatic color-vision
    /// deficiency matrices to prove alerts and typography stay distinguishable without red/green hue.
    public static func auditColorVisionDeficiency(
        cgImage: CGImage,
        for style: MultimodalVisualStyle,
        profile: ColorVisionDeficiency,
        minimumContrastRatio: Double = 4.5
    ) -> ColorVisionDeficiencyAuditResult? {
        let width = cgImage.width
        let height = cgImage.height
        guard width > 0, height > 0 else { return nil }
        let bytesPerRow = width * 4
        var rgba = [UInt8](repeating: 0, count: height * bytesPerRow)
        guard let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(
                  data: &rgba,
                  width: width,
                  height: height,
                  bitsPerComponent: 8,
                  bytesPerRow: bytesPerRow,
                  space: colorSpace,
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
              )
        else { return nil }
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))

        var linLut = [Double](repeating: 0.0, count: 256)
        for i in 0..<256 {
            let s = Double(i) / 255.0
            linLut[i] = (s <= 0.04045) ? (s / 12.92) : pow((s + 0.055) / 1.055, 2.4)
        }
        func linearToSrgbByte(_ c: Double) -> UInt8 {
            let clamped = min(1.0, max(0.0, c))
            let s = (clamped <= 0.0031308) ? (12.92 * clamped) : (1.055 * pow(clamped, 1.0 / 2.4) - 0.055)
            return UInt8(min(255.0, max(0.0, (s * 255.0).rounded())))
        }
        let m = profile.matrix
        let totalPixels = width * height
        var idx = 0
        while idx < totalPixels {
            let off = idx * 4
            let rLin = linLut[Int(rgba[off])]
            let gLin = linLut[Int(rgba[off + 1])]
            let bLin = linLut[Int(rgba[off + 2])]
            let sr = m.0 * rLin + m.1 * gLin + m.2 * bLin
            let sg = m.3 * rLin + m.4 * gLin + m.5 * bLin
            let sb = m.6 * rLin + m.7 * gLin + m.8 * bLin
            rgba[off] = linearToSrgbByte(sr)
            rgba[off + 1] = linearToSrgbByte(sg)
            rgba[off + 2] = linearToSrgbByte(sb)
            idx += 1
        }
        guard let projectedCtx = CGContext(
            data: &rgba,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        ),
            let projectedCg = projectedCtx.makeImage(),
            let metrics = analyzePixels(cgImage: projectedCg, scale: 2.0)
        else { return nil }

        let contrast = metrics.effectiveRenderedContrast
        let p50 = metrics.p50Luminance
        let glareFrac = metrics.glarePixelFraction

        var failures: [String] = []
        if contrast < minimumContrastRatio {
            failures.append("CVD \(profile.rawValue) contrast \(String(format: "%.2f", contrast)):1 < \(minimumContrastRatio):1")
        }
        if style.isNight && p50 > 0.045 {
            failures.append("CVD \(profile.rawValue) night p50 \(String(format: "%.4f", p50)) > 0.045")
        }
        if style.isNight && glareFrac >= 0.02 {
            failures.append("CVD \(profile.rawValue) glare \(String(format: "%.4f", glareFrac)) >= 0.02")
        }
        return ColorVisionDeficiencyAuditResult(
            profile: profile,
            p50Luminance: p50,
            renderedContrastRatio: contrast,
            glareFraction: glareFrac,
            passed: failures.isEmpty,
            failures: failures
        )
    }

    public static func formatDatasetReceiptJson(
        deviceModel: String,
        osVersion: String,
        style: MultimodalVisualStyle,
        dynamicTypeLabel: String,
        layoutDirection: String,
        audit: MultimodalPixelAuditResult,
        cvdAudits: [ColorVisionDeficiencyAuditResult] = []
    ) -> String {
        let obj: [String: Any] = [
            "schema": "selfware.visual_oracle_receipt.v1",
            "platform": "ios",
            "device_model": deviceModel,
            "os_version": osVersion,
            "style": style.wireId,
            "width_px": audit.metrics.widthPx,
            "height_px": audit.metrics.heightPx,
            "dynamic_type": dynamicTypeLabel,
            "layout_direction": layoutDirection,
            "p50_luminance": (audit.metrics.p50Luminance * 100000.0).rounded() / 100000.0,
            "glare_fraction": (audit.metrics.glarePixelFraction * 100000.0).rounded() / 100000.0,
            "rendered_contrast_ratio": (audit.metrics.effectiveRenderedContrast * 1000.0).rounded() / 1000.0,
            "all_opaque": audit.metrics.nonOpaquePixelCount == 0,
            "pixel_hash_sha256": audit.metrics.pixelSha256Hex,
            "passed": audit.passed,
            "cvd_audits": cvdAudits.map { c in
                [
                    "profile": c.profile.rawValue,
                    "p50": (c.p50Luminance * 100000.0).rounded() / 100000.0,
                    "contrast": (c.renderedContrastRatio * 1000.0).rounded() / 1000.0,
                    "glare": (c.glareFraction * 100000.0).rounded() / 100000.0,
                    "passed": c.passed,
                ]
            },
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
              let str = String(data: data, encoding: .utf8)
        else { return "{}" }
        return str
    }
}
