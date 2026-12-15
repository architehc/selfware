import Foundation
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 1. Canonical Three-Scene Nano Banana Kinetic Waitscreen Contracts

/// Three signature tactile-luxury horological kinetic waitscreen scenes distilled from the Nano Banana
/// master plates. Wire IDs match Android Compose (`NanoBananaWaitScene`) and Python stdlib showcase 1:1.
public enum NanoBananaWaitScene: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case kaleidoFoxWaxPressDay = "kaleido_fox_wax_press_day"
    case nocturneAstrolabeFoxNight = "nocturne_astrolabe_fox_night"
    case tensorPrismChronograph = "tensor_prism_chronograph"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public static func fromWireId(_ raw: String?) -> NanoBananaWaitScene? {
        guard let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !cleaned.isEmpty
        else {
            return nil
        }
        if let direct = Self(rawValue: cleaned) {
            return direct
        }
        switch cleaned {
        case "day", "wax_press", "kaleido_day":
            return .kaleidoFoxWaxPressDay
        case "night", "astrolabe", "nocturne_night":
            return .nocturneAstrolabeFoxNight
        case "prism", "hydration", "tensor_prism":
            return .tensorPrismChronograph
        default:
            return nil
        }
    }

    public var displayName: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "Kaleido Wax-Press Chronometer · Day"
        case .nocturneAstrolabeFoxNight: return "Nocturne Celestial Astrolabe · Night"
        case .tensorPrismChronograph: return "Guilloché Tensor Prism · Hydration"
        }
    }

    public var tabLabel: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "DAY · WAX PRESS"
        case .nocturneAstrolabeFoxNight: return "NIGHT · ASTROLABE"
        case .tensorPrismChronograph: return "HYDRATION · PRISM"
        }
    }

    public var tabAccessibilityId: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return NanoBananaAccessibilityIds.tabDay
        case .nocturneAstrolabeFoxNight: return NanoBananaAccessibilityIds.tabNight
        case .tensorPrismChronograph: return NanoBananaAccessibilityIds.tabPrism
        }
    }

    public var defaultHeadline: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "Engraving Sovereign Attestation Seal"
        case .nocturneAstrolabeFoxNight: return "Aligning Nocturne Celestial Astrolabe"
        case .tensorPrismChronograph: return "Hydrating Local GGUF Tensor Prism"
        }
    }

    public var defaultTelemetryCaption: String {
        switch self {
        case .kaleidoFoxWaxPressDay:
            return "Swiss planetary escapement locked · Molten Venetian cinnabar press active"
        case .nocturneAstrolabeFoxNight:
            return "3-axis armillary verniers synchronized · Low-blue circadian obsidian field"
        case .tensorPrismChronograph:
            return NanoBananaHydrationStage.canonicalTrail
        }
    }

    public var baseCycleDurationSeconds: Double {
        switch self {
        case .kaleidoFoxWaxPressDay: return 7.2
        case .nocturneAstrolabeFoxNight: return 8.0
        case .tensorPrismChronograph: return 6.8
        }
    }

    public var surfaceHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#F4EFE4"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#101210"
        }
    }

    public var surfaceAltHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#FAF7F0"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#171A17"
        }
    }

    public var inkHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#161513"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#ECE6D8"
        }
    }

    public var mutedInkHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#433D33"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#C5BCA9"
        }
    }

    public var borderRuleHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#6E4B11"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#7A6C4D"
        }
    }

    public var claspAccentHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#1E5647"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#DFB45A"
        }
    }

    public var primaryAccentHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#19445C"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#DFB45A"
        }
    }

    public var secondaryAccentHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#1E5647"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#72BEAA"
        }
    }

    public var tertiaryAccentHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#9E7B2F"
        case .nocturneAstrolabeFoxNight, .tensorPrismChronograph: return "#6E9BC5"
        }
    }

    public var waxCoreHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#A62B22"
        case .nocturneAstrolabeFoxNight: return "#E06D58"
        case .tensorPrismChronograph: return "#D6493E"
        }
    }

    public var waxHighlightHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay: return "#D6493E"
        case .nocturneAstrolabeFoxNight: return "#DFB45A"
        case .tensorPrismChronograph: return "#F4EFE4"
        }
    }

    public var waxShadowHex: String {
        switch self {
        case .kaleidoFoxWaxPressDay, .nocturneAstrolabeFoxNight: return "#5C140F"
        case .tensorPrismChronograph: return "#19445C"
        }
    }

    public var surfaceColor: Color { NanoBananaColorAudit.parseSwiftUIColor(surfaceHex) }
    public var surfaceAltColor: Color { NanoBananaColorAudit.parseSwiftUIColor(surfaceAltHex) }
    public var inkColor: Color { NanoBananaColorAudit.parseSwiftUIColor(inkHex) }
    public var mutedInkColor: Color { NanoBananaColorAudit.parseSwiftUIColor(mutedInkHex) }
    public var borderRuleColor: Color { NanoBananaColorAudit.parseSwiftUIColor(borderRuleHex) }
    public var claspAccentColor: Color { NanoBananaColorAudit.parseSwiftUIColor(claspAccentHex) }
    public var primaryAccentColor: Color { NanoBananaColorAudit.parseSwiftUIColor(primaryAccentHex) }
    public var secondaryAccentColor: Color { NanoBananaColorAudit.parseSwiftUIColor(secondaryAccentHex) }
    public var tertiaryAccentColor: Color { NanoBananaColorAudit.parseSwiftUIColor(tertiaryAccentHex) }
    public var waxCoreColor: Color { NanoBananaColorAudit.parseSwiftUIColor(waxCoreHex) }
    public var waxHighlightColor: Color { NanoBananaColorAudit.parseSwiftUIColor(waxHighlightHex) }
    public var waxShadowColor: Color { NanoBananaColorAudit.parseSwiftUIColor(waxShadowHex) }
}

/// Kinetic cadence / horological flashiness speed tier selectable inside the Studio gallery.
public enum NanoBananaKineticCadence: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case calmArchival = "calm_archival"
    case horologicalFlash = "horological_flash"
    case overdriveStamp = "overdrive_stamp"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var badgeLabel: String {
        switch self {
        case .calmArchival: return "CALM ARCHIVAL 0.5x"
        case .horologicalFlash: return "HOROLOGICAL FLASH 1.0x"
        case .overdriveStamp: return "OVERDRIVE STAMP 1.6x"
        }
    }

    public var speedMultiplier: Double {
        switch self {
        case .calmArchival: return 0.5
        case .horologicalFlash: return 1.0
        case .overdriveStamp: return 1.6
        }
    }

    public var accessibilityId: String {
        "nano_banana_cadence_\(rawValue)"
    }
}

/// Four sequential zero-egress runtime stages surfaced on the Tensor Prism Chronograph ribbon telemetry.
public enum NanoBananaHydrationStage: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case endpointRadar = "endpoint_radar"
    case localStackSpawn = "local_stack_spawn"
    case ggufTensorHydration = "gguf_tensor_hydration"
    case zdrAirlockReady = "zdr_airlock_ready"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public static let canonicalTrail: String =
        "Endpoint Radar -> Local Stack Spawn -> GGUF Tensor Hydration -> ZDR Airlock Ready"

    public var label: String {
        switch self {
        case .endpointRadar: return "Endpoint Radar"
        case .localStackSpawn: return "Local Stack Spawn"
        case .ggufTensorHydration: return "GGUF Tensor Hydration"
        case .zdrAirlockReady: return "ZDR Airlock Ready"
        }
    }

    public static func forProgress(_ progress: Double?) -> NanoBananaHydrationStage {
        guard let progress, progress.isFinite else {
            return .ggufTensorHydration
        }
        let clamped = min(1.0, max(0.0, progress))
        if clamped < 0.25 { return .endpointRadar }
        if clamped < 0.55 { return .localStackSpawn }
        if clamped < 0.90 { return .ggufTensorHydration }
        return .zdrAirlockReady
    }
}

public enum NanoBananaAccessibilityIds {
    public static let studioRoot: String = "nano_banana_wait_studio_root"
    public static let kineticCanvas: String = "nano_banana_kinetic_canvas"
    public static let tabDay: String = "nano_banana_tab_day"
    public static let tabNight: String = "nano_banana_tab_night"
    public static let tabPrism: String = "nano_banana_tab_prism"
    public static let stampTrigger: String = "nano_banana_stamp_trigger"
    public static let telemetryStrip: String = "nano_banana_telemetry_strip"
    public static let closeButton: String = "nano_banana_close_button"

    public static let telemetryStripText: String =
        "0 B EGRESS · 60/120 HZ VECTOR · REDUCE-MOTION SAFE"
}

// MARK: - 2. Pure WCAG AAA Contrast, Luminance & Mineral HSV Luxury Verifier

public struct NanoBananaHsv: Equatable, Hashable, Sendable {
    public let hueDeg: Double
    public let saturation: Double
    public let value: Double

    public init(hueDeg: Double, saturation: Double, value: Double) {
        self.hueDeg = hueDeg
        self.saturation = saturation
        self.value = value
    }
}

public enum NanoBananaColorAudit {
    public static func parseRgbBytes(_ hex: String) -> (Int, Int, Int) {
        var clean = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        if clean.hasPrefix("#") {
            clean.removeFirst()
        }
        guard clean.count == 6, let packed = Int(clean, radix: 16) else {
            return (22, 21, 19)
        }
        return ((packed >> 16) & 0xFF, (packed >> 8) & 0xFF, packed & 0xFF)
    }

    public static func parseSwiftUIColor(_ hex: String) -> Color {
        let (r, g, b) = parseRgbBytes(hex)
        return Color(
            .sRGB,
            red: Double(r) / 255.0,
            green: Double(g) / 255.0,
            blue: Double(b) / 255.0,
            opacity: 1.0
        )
    }

    public static func relativeLuminance(_ hex: String) -> Double {
        let (r8, g8, b8) = parseRgbBytes(hex)
        func linearize(_ c8: Int) -> Double {
            let s = Double(c8) / 255.0
            return (s <= 0.04045) ? (s / 12.92) : pow((s + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linearize(r8) + 0.7152 * linearize(g8) + 0.0722 * linearize(b8)
    }

    public static func wcagContrastRatio(foregroundHex: String, backgroundHex: String) -> Double {
        let l1 = relativeLuminance(foregroundHex)
        let l2 = relativeLuminance(backgroundHex)
        let hi = max(l1, l2)
        let lo = min(l1, l2)
        return (hi + 0.05) / (lo + 0.05)
    }

    public static func dayNightLuminanceSeparation() -> Double {
        let dayLum = relativeLuminance(NanoBananaWaitScene.kaleidoFoxWaxPressDay.surfaceHex)
        let nightLum = relativeLuminance(NanoBananaWaitScene.nocturneAstrolabeFoxNight.surfaceHex)
        return abs(dayLum - nightLum)
    }

    public static func toHsv(_ hex: String) -> NanoBananaHsv {
        let (r8, g8, b8) = parseRgbBytes(hex)
        let r = Double(r8) / 255.0
        let g = Double(g8) / 255.0
        let b = Double(b8) / 255.0
        let cMax = max(r, max(g, b))
        let cMin = min(r, min(g, b))
        let delta = cMax - cMin
        var hue: Double = 0.0
        if delta > 1e-9 {
            if cMax == r {
                hue = 60.0 * (((g - b) / delta).truncatingRemainder(dividingBy: 6.0))
            } else if cMax == g {
                hue = 60.0 * (((b - r) / delta) + 2.0)
            } else {
                hue = 60.0 * (((r - g) / delta) + 4.0)
            }
            if hue < 0.0 {
                hue += 360.0
            }
        }
        let sat = (cMax <= 1e-9) ? 0.0 : (delta / cMax)
        return NanoBananaHsv(hueDeg: hue, saturation: sat, value: cMax)
    }

    /// Rejects synthetic casino-neon colors (`S > 0.85 && V > 0.88` or electric magenta/green neon).
    public static func isMineralLuxurySafe(_ hex: String) -> Bool {
        let hsv = toHsv(hex)
        if hsv.saturation > 0.85 && hsv.value > 0.88 {
            return false
        }
        let inNeonHueBand = (hsv.hueDeg >= 275.0 && hsv.hueDeg <= 335.0)
            || (hsv.hueDeg >= 95.0 && hsv.hueDeg <= 145.0)
        if inNeonHueBand && hsv.saturation > 0.72 && hsv.value > 0.82 {
            return false
        }
        return true
    }
}

// MARK: - 3. Deterministic Horological, Wax-Shockwave & Origami Fox Math Engine

public struct NanoBananaPoint: Equatable, Hashable, Sendable {
    public let x: Double
    public let y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

public struct NanoBananaCaliperPose: Equatable, Hashable, Sendable {
    public let index: Int
    public let angleRad: Double
    public let pivot: NanoBananaPoint
    public let needleTip: NanoBananaPoint
    public let leftJawTip: NanoBananaPoint
    public let rightJawTip: NanoBananaPoint
    public let harmonicPulse: Double
}

public struct NanoBananaPlanetaryGearPose: Equatable, Hashable, Sendable {
    public let index: Int
    public let center: NanoBananaPoint
    public let pitchRadius: Double
    public let toothCount: Int
    public let orbitAngleRad: Double
    public let spinAngleRad: Double
    public let isMajorSpokedWheel: Bool
}

public struct NanoBananaFoxFacet: Equatable, Hashable, Sendable {
    public let id: String
    public let vertices: [NanoBananaPoint]
    public let shadeFactor: Double
}

public struct NanoBananaGoldEmber: Equatable, Hashable, Sendable {
    public let index: Int
    public let position: NanoBananaPoint
    public let radius: Double
    public let alpha: Double
}

public struct NanoBananaDispersionRibbon: Equatable, Hashable, Sendable {
    public let index: Int
    public let pigmentName: String
    public let rootHex: String
    public let tipHex: String
    public let polygon: [NanoBananaPoint]
}

/// Bit-exact normalized `[0.0, 1.0]` horological geometry engine shared across SwiftUI, Compose, and Python.
public enum NanoBananaHorologicalMath {
    public static let reducedMotionKeyframe: Double = 0.25
    public static let caliperCount: Int = 8
    public static let planetaryGearCount: Int = 8
    public static let vernierTickCount: Int = 120
    public static let waxPoolLobes: Int = 10
    public static let goldGuillocheRingCount: Int = 14
    public static let foxCrestFacetCount: Int = 14
    public static let goldEmberCount: Int = 18

    private static func clampUnit(_ v: Double, lo: Double = 0.02, hi: Double = 0.98) -> Double {
        min(hi, max(lo, v))
    }

    public static func wrapUnitPhase(_ rawPhase: Double) -> Double {
        guard rawPhase.isFinite else { return reducedMotionKeyframe }
        let wrapped = rawPhase - floor(rawPhase)
        return (wrapped >= 1.0) ? 0.0 : max(0.0, wrapped)
    }

    public static func resolvePhase(
        clockPhase: Double,
        reduceMotion: Bool,
        thermalCritical: Bool = false,
        deterministicPhaseOverride: Double? = nil,
        speedMultiplier: Double = 1.0
    ) -> Double {
        if let overridePhase = deterministicPhaseOverride, overridePhase.isFinite {
            return wrapUnitPhase(overridePhase)
        }
        if reduceMotion || thermalCritical {
            return reducedMotionKeyframe
        }
        let mult = (speedMultiplier.isFinite && speedMultiplier > 0.0) ? speedMultiplier : 1.0
        return wrapUnitPhase(clockPhase * mult)
    }

    /// Layer 1: 8 radial brass compass calipers pulsing in harmonic lock around the mitered frame.
    public static func radialCalipers(
        phase: Double,
        reduceMotion: Bool = false
    ) -> [NanoBananaCaliperPose] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let tau = 2.0 * Double.pi * p
        return (0..<caliperCount).map { idx in
            let angle = -Double.pi / 2.0 + Double(idx) * (2.0 * Double.pi / Double(caliperCount))
            let pulse = 0.008 * sin(tau + Double(idx) * (Double.pi / 4.0))
            let pivotR = 0.438 + pulse
            let needleR = 0.308 + pulse * 0.65
            let jawR = 0.362 + pulse * 0.8
            let jawSpread = 0.082
            return NanoBananaCaliperPose(
                index: idx,
                angleRad: angle,
                pivot: NanoBananaPoint(
                    x: clampUnit(0.5 + pivotR * cos(angle)),
                    y: clampUnit(0.5 + pivotR * sin(angle))
                ),
                needleTip: NanoBananaPoint(
                    x: clampUnit(0.5 + needleR * cos(angle)),
                    y: clampUnit(0.5 + needleR * sin(angle))
                ),
                leftJawTip: NanoBananaPoint(
                    x: clampUnit(0.5 + jawR * cos(angle - jawSpread)),
                    y: clampUnit(0.5 + jawR * sin(angle - jawSpread))
                ),
                rightJawTip: NanoBananaPoint(
                    x: clampUnit(0.5 + jawR * cos(angle + jawSpread)),
                    y: clampUnit(0.5 + jawR * sin(angle + jawSpread))
                ),
                harmonicPulse: pulse
            )
        }
    }

    /// Layer 2: Prussian-cobalt triple-sine guilloché ring rotating smoothly clockwise.
    public static func guillocheWavePoints(
        waveIndex: Int,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 144
    ) -> [NanoBananaPoint] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let count = max(36, sampleCount)
        let rot = 2.0 * Double.pi * p
        let phaseShift = Double(waveIndex % 3) * (2.0 * Double.pi / 3.0)
        return (0..<count).map { i in
            let theta = (Double(i) / Double(count)) * 2.0 * Double.pi
            let r = 0.352 + 0.011 * sin(24.0 * (theta - rot * 0.35) + phaseShift)
            return NanoBananaPoint(
                x: clampUnit(0.5 + r * cos(theta)),
                y: clampUnit(0.5 + r * sin(theta))
            )
        }
    }

    /// Layer 3: 8 satellite Swiss escapement brass gears orbiting counter-clockwise around the ring gear.
    public static func planetaryEscapementGears(
        phase: Double,
        reduceMotion: Bool = false
    ) -> [NanoBananaPlanetaryGearPose] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let orbitShift = -2.0 * Double.pi * p * 0.5
        let orbitRadius = 0.292
        return (0..<planetaryGearCount).map { idx in
            let isMajor = (idx % 2 == 1)
            let baseAngle = -Double.pi / 2.0 + Double(idx) * (2.0 * Double.pi / Double(planetaryGearCount))
            let orbitAngle = baseAngle + orbitShift
            let pitchR = isMajor ? 0.044 : 0.028
            let teeth = isMajor ? 16 : 11
            let gearRatio = isMajor ? 4.0 : -6.0
            let spin = gearRatio * 2.0 * Double.pi * p + Double(idx) * 0.4
            return NanoBananaPlanetaryGearPose(
                index: idx,
                center: NanoBananaPoint(
                    x: clampUnit(0.5 + orbitRadius * cos(orbitAngle)),
                    y: clampUnit(0.5 + orbitRadius * sin(orbitAngle))
                ),
                pitchRadius: pitchR,
                toothCount: teeth,
                orbitAngleRad: orbitAngle,
                spinAngleRad: spin,
                isMajorSpokedWheel: isMajor
            )
        }
    }

    /// Layer 4a: Molten Venetian cinnabar 10-lobe sealing-wax pool contour.
    public static func moltenWaxPoolContour(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Bool = false,
        sampleCount: Int = 100
    ) -> [NanoBananaPoint] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let imp = reduceMotion ? 0.0 : min(1.0, max(0.0, stampImpulse))
        let count = max(40, sampleCount)
        let tau = 2.0 * Double.pi * p
        let pressSquash = 1.0 + 0.045 * sin(Double.pi * imp)
        return (0..<count).map { i in
            let theta = (Double(i) / Double(count)) * 2.0 * Double.pi
            let lobeWave = 0.014 * sin(Double(waxPoolLobes) * theta + 0.35 * sin(tau))
            let secondary = 0.006 * cos(5.0 * theta - tau)
            let r = (0.192 + lobeWave + secondary) * pressSquash
            return NanoBananaPoint(
                x: clampUnit(0.5 + r * cos(theta)),
                y: clampUnit(0.5 + r * sin(theta))
            )
        }
    }

    /// Layer 4b: Golden shockwave ripple radius propagating outward across the 14 wavy gold guilloché rings.
    public static func waxShockwaveRadius(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Bool = false
    ) -> Double {
        if reduceMotion { return 0.215 }
        let imp = min(1.0, max(0.0, stampImpulse))
        if imp > 0.001 {
            return 0.165 + 0.185 * imp
        }
        let p = wrapUnitPhase(phase)
        return 0.165 + 0.170 * p
    }

    /// Layer 4c: 14 concentric wavy gold-leaf guilloché rings modulated by the molten-wax shockwave.
    public static func wavyGoldGuillocheRing(
        ringIndex: Int,
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Bool = false,
        sampleCount: Int = 96
    ) -> [NanoBananaPoint] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let idx = min(goldGuillocheRingCount - 1, max(0, ringIndex))
        let count = max(36, sampleCount)
        let baseR = 0.198 + Double(idx) * 0.0062
        let shockR = waxShockwaveRadius(phase: p, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        let distToShock = abs(baseR - shockR)
        let shockBoost = reduceMotion ? 0.0 : max(0.0, 1.0 - distToShock / 0.035) * 0.0045
        let rot = 2.0 * Double.pi * p * 0.25
        return (0..<count).map { i in
            let theta = (Double(i) / Double(count)) * 2.0 * Double.pi
            let wave = (0.0028 + shockBoost) * sin(28.0 * theta + Double(idx) * 0.55 + rot)
            let r = baseR + wave
            return NanoBananaPoint(
                x: clampUnit(0.5 + r * cos(theta)),
                y: clampUnit(0.5 + r * sin(theta))
            )
        }
    }

    /// Layer 4d: Exact 14-facet geometric origami Fox crest stamped in gold leaf at the center of the wax seal.
    public static func origamiFoxCrestFacets(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Bool = false
    ) -> [NanoBananaFoxFacet] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let imp = reduceMotion ? 0.0 : min(1.0, max(0.0, stampImpulse))
        let breathe = reduceMotion ? 1.0 : (1.0 + 0.015 * sin(2.0 * Double.pi * p) - 0.05 * sin(Double.pi * imp))
        func tx(_ nx: Double, _ ny: Double) -> NanoBananaPoint {
            let sx = 0.5 + (nx - 0.5) * breathe
            let sy = 0.5 + (ny - 0.5) * breathe
            return NanoBananaPoint(x: clampUnit(sx), y: clampUnit(sy))
        }

        return [
            NanoBananaFoxFacet(id: "ear_outer_left", vertices: [tx(0.422, 0.392), tx(0.436, 0.448), tx(0.456, 0.432)], shadeFactor: 0.92),
            NanoBananaFoxFacet(id: "ear_inner_left", vertices: [tx(0.428, 0.404), tx(0.442, 0.444), tx(0.452, 0.434)], shadeFactor: 0.72),
            NanoBananaFoxFacet(id: "ear_outer_right", vertices: [tx(0.578, 0.392), tx(0.544, 0.432), tx(0.564, 0.448)], shadeFactor: 1.00),
            NanoBananaFoxFacet(id: "ear_inner_right", vertices: [tx(0.572, 0.404), tx(0.548, 0.434), tx(0.558, 0.444)], shadeFactor: 0.76),
            NanoBananaFoxFacet(id: "brow_diamond", vertices: [tx(0.500, 0.424), tx(0.464, 0.452), tx(0.500, 0.474), tx(0.536, 0.452)], shadeFactor: 0.98),
            NanoBananaFoxFacet(id: "temple_left", vertices: [tx(0.436, 0.448), tx(0.418, 0.482), tx(0.464, 0.452)], shadeFactor: 0.84),
            NanoBananaFoxFacet(id: "temple_right", vertices: [tx(0.564, 0.448), tx(0.536, 0.452), tx(0.582, 0.482)], shadeFactor: 0.95),
            NanoBananaFoxFacet(id: "nasal_bridge", vertices: [tx(0.500, 0.474), tx(0.484, 0.518), tx(0.500, 0.532), tx(0.516, 0.518)], shadeFactor: 1.00),
            NanoBananaFoxFacet(id: "cheek_left", vertices: [tx(0.418, 0.482), tx(0.464, 0.452), tx(0.484, 0.518), tx(0.448, 0.512)], shadeFactor: 0.78),
            NanoBananaFoxFacet(id: "cheek_right", vertices: [tx(0.582, 0.482), tx(0.552, 0.512), tx(0.516, 0.518), tx(0.536, 0.452)], shadeFactor: 0.89),
            NanoBananaFoxFacet(id: "chest_shield", vertices: [tx(0.470, 0.528), tx(0.500, 0.536), tx(0.530, 0.528), tx(0.500, 0.576)], shadeFactor: 0.96),
            NanoBananaFoxFacet(id: "foreleg_left", vertices: [tx(0.466, 0.536), tx(0.488, 0.566), tx(0.484, 0.614), tx(0.456, 0.614)], shadeFactor: 0.82),
            NanoBananaFoxFacet(id: "foreleg_right", vertices: [tx(0.534, 0.536), tx(0.544, 0.614), tx(0.516, 0.614), tx(0.512, 0.566)], shadeFactor: 0.90),
            NanoBananaFoxFacet(id: "tail_plume", vertices: [tx(0.540, 0.598), tx(0.588, 0.534), tx(0.602, 0.566), tx(0.566, 0.612)], shadeFactor: 0.94),
        ]
    }

    /// Layer 4e: 18 drifting 24k gold-leaf spark embers around the molten wax press.
    public static func goldLeafEmbers(
        phase: Double,
        stampImpulse: Double = 0.0,
        reduceMotion: Bool = false
    ) -> [NanoBananaGoldEmber] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let imp = reduceMotion ? 0.0 : min(1.0, max(0.0, stampImpulse))
        return (0..<goldEmberCount).map { idx in
            let goldenAngle = Double(idx) * 2.399963229728653
            let radialCycle = (p + Double(idx) * 0.0618).truncatingRemainder(dividingBy: 1.0)
            let r = 0.185 + 0.155 * radialCycle + 0.045 * imp
            let theta = goldenAngle + 0.45 * sin(2.0 * Double.pi * p + Double(idx))
            let alpha = min(0.95, max(0.18, 1.0 - radialCycle * 0.72))
            return NanoBananaGoldEmber(
                index: idx,
                position: NanoBananaPoint(
                    x: clampUnit(0.5 + r * cos(theta)),
                    y: clampUnit(0.5 + r * sin(theta))
                ),
                radius: 0.0032 + Double(idx % 3) * 0.0014 + 0.0018 * imp,
                alpha: alpha
            )
        }
    }

    /// Nocturne Scene: 3-axis tilted 3D armillary astrolabe orbital ellipses (0..2).
    public static func astrolabeArmillaryRing(
        axisIndex: Int,
        phase: Double,
        reduceMotion: Bool = false,
        sampleCount: Int = 96
    ) -> [NanoBananaPoint] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let count = max(36, sampleCount)
        let idx = abs(axisIndex) % 3
        let majorR = 0.365 - Double(idx) * 0.048
        let minorRatio: Double
        switch idx {
        case 0: minorRatio = 0.56 + 0.08 * cos(2.0 * Double.pi * p)
        case 1: minorRatio = 0.48 + 0.10 * sin(2.0 * Double.pi * p + 1.0)
        default: minorRatio = 0.64 - 0.07 * sin(2.0 * Double.pi * p)
        }
        let dir = (idx % 2 == 0) ? 1.0 : -1.0
        let tilt = (Double(idx) * Double.pi / 3.0) + dir * 2.0 * Double.pi * p * 0.5
        let cosT = cos(tilt)
        let sinT = sin(tilt)
        return (0..<count).map { i in
            let u = (Double(i) / Double(count)) * 2.0 * Double.pi
            let lx = majorR * cos(u)
            let ly = majorR * minorRatio * sin(u)
            return NanoBananaPoint(
                x: clampUnit(0.5 + lx * cosT - ly * sinT),
                y: clampUnit(0.5 + lx * sinT + ly * cosT)
            )
        }
    }

    /// Nocturne Scene: Sweeping radar alidade vernier needle endpoint.
    public static func astrolabeAlidadeEndpoint(
        phase: Double,
        reduceMotion: Bool = false
    ) -> NanoBananaPoint {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let angle = -Double.pi / 3.0 + 2.0 * Double.pi * p
        let r = 0.415
        return NanoBananaPoint(
            x: clampUnit(0.5 + r * cos(angle)),
            y: clampUnit(0.5 + r * sin(angle))
        )
    }

    /// Hydration Scene: 12-vertex chamfered optical crystal prism rotating subtly on the chronograph turbine.
    public static func prismCrystalVertices(
        phase: Double,
        reduceMotion: Bool = false
    ) -> [NanoBananaPoint] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let rot = 0.12 * sin(2.0 * Double.pi * p)
        let radius = 0.195
        return (0..<12).map { i in
            let theta = rot + Double(i) * (2.0 * Double.pi / 12.0)
            return NanoBananaPoint(
                x: clampUnit(0.5 + radius * cos(theta)),
                y: clampUnit(0.5 + radius * sin(theta))
            )
        }
    }

    /// Hydration Scene: 4 dispersing Kaleido mineral pigment ribbons fanning across the bottom-right obsidian field.
    public static func prismDispersionRibbons(
        phase: Double,
        phaseProgress: Double? = nil,
        reduceMotion: Bool = false
    ) -> [NanoBananaDispersionRibbon] {
        let p = reduceMotion ? reducedMotionKeyframe : wrapUnitPhase(phase)
        let reach: Double
        if let prog = phaseProgress, prog.isFinite {
            reach = min(1.0, max(0.25, prog))
        } else {
            reach = 1.0
        }
        let specs: [(String, String, String)] = [
            ("Venetian Cinnabar", "#A62B22", "#D6493E"),
            ("Horological Gold", "#C89B3C", "#DFB45A"),
            ("Verdigris Celadon", "#1E5647", "#72BEAA"),
            ("Prussian Ultramarine", "#19445C", "#6E9BC5"),
        ]
        return specs.enumerated().map { idx, spec in
            let (name, rootHex, tipHex) = spec
            let shimmer = reduceMotion ? 0.0 : 0.018 * sin(2.0 * Double.pi * p + Double(idx) * 0.85)
            let baseAngleDeg = 11.0 + Double(idx) * 17.5
            let a0 = (baseAngleDeg - 3.2) * (Double.pi / 180.0) + shimmer
            let a1 = (baseAngleDeg + 5.8) * (Double.pi / 180.0) + shimmer
            let innerR = 0.145
            let outerR = 0.195 + 0.285 * reach
            let poly = [
                NanoBananaPoint(x: clampUnit(0.5 + innerR * cos(a0)), y: clampUnit(0.5 + innerR * sin(a0))),
                NanoBananaPoint(x: clampUnit(0.5 + outerR * cos(a0 - 0.025)), y: clampUnit(0.5 + outerR * sin(a0 - 0.025))),
                NanoBananaPoint(x: clampUnit(0.5 + outerR * cos(a1 + 0.025)), y: clampUnit(0.5 + outerR * sin(a1 + 0.025))),
                NanoBananaPoint(x: clampUnit(0.5 + innerR * cos(a1)), y: clampUnit(0.5 + innerR * sin(a1))),
            ]
            return NanoBananaDispersionRibbon(
                index: idx,
                pigmentName: name,
                rootHex: rootHex,
                tipHex: tipHex,
                polygon: poly
            )
        }
    }
}

// MARK: - 4. Reusable Inline / Overlay Kinetic Waitscreen Component (`NanoBananaKineticWaitCanvas`)

public struct NanoBananaKineticWaitCanvas: View {
    public let scene: NanoBananaWaitScene
    public let phaseProgress: Double?
    public let statusHeadline: String
    public let telemetryCaption: String
    public let reduceMotionOverride: Bool?
    public let deterministicPhaseOverride: Double?
    public let thermalCritical: Bool
    public let cadence: NanoBananaKineticCadence
    public let stampImpulseProgress: Double

    @Environment(\.accessibilityReduceMotion) private var systemReduceMotion

    public init(
        scene: NanoBananaWaitScene = .kaleidoFoxWaxPressDay,
        phaseProgress: Double? = nil,
        statusHeadline: String? = nil,
        telemetryCaption: String? = nil,
        reduceMotionOverride: Bool? = nil,
        deterministicPhaseOverride: Double? = nil,
        thermalCritical: Bool = false,
        cadence: NanoBananaKineticCadence = .horologicalFlash,
        stampImpulseProgress: Double = 0.0
    ) {
        self.scene = scene
        self.phaseProgress = phaseProgress
        self.statusHeadline = statusHeadline ?? scene.defaultHeadline
        self.telemetryCaption = telemetryCaption ?? scene.defaultTelemetryCaption
        self.reduceMotionOverride = reduceMotionOverride
        self.deterministicPhaseOverride = deterministicPhaseOverride
        self.thermalCritical = thermalCritical || (ProcessInfo.processInfo.thermalState == .critical)
        self.cadence = cadence
        self.stampImpulseProgress = stampImpulseProgress
    }

    private var effectiveReduceMotion: Bool {
        (reduceMotionOverride ?? systemReduceMotion) || thermalCritical
    }

    public var body: some View {
        let clampedProgress: Double? = {
            guard let p = phaseProgress, p.isFinite, p >= 0.0 else { return nil }
            return min(1.0, max(0.0, p))
        }()
        let activeStage = NanoBananaHydrationStage.forProgress(clampedProgress)
        let rectShape = RoundedRectangle(cornerRadius: 1, style: .continuous)

        VStack(spacing: 12) {
            TimelineView(
                .animation(
                    minimumInterval: 1.0 / 120.0,
                    paused: effectiveReduceMotion || deterministicPhaseOverride != nil
                )
            ) { timeline in
                let rawClock = (timeline.date.timeIntervalSinceReferenceDate * cadence.speedMultiplier)
                    / scene.baseCycleDurationSeconds
                let resolvedPhase = NanoBananaHorologicalMath.resolvePhase(
                    clockPhase: rawClock,
                    reduceMotion: effectiveReduceMotion,
                    thermalCritical: thermalCritical,
                    deterministicPhaseOverride: deterministicPhaseOverride,
                    speedMultiplier: 1.0
                )
                Canvas { ctx, size in
                    NanoBananaCanvasRenderer.drawScene(
                        scene: scene,
                        ctx: &ctx,
                        size: size,
                        phase: resolvedPhase,
                        phaseProgress: clampedProgress,
                        stampImpulse: stampImpulseProgress,
                        reduceMotion: effectiveReduceMotion
                    )
                }
                .aspectRatio(1.0, contentMode: .fit)
                .frame(maxWidth: 420)
                .background(scene.surfaceAltColor)
                .overlay(rectShape.stroke(scene.borderRuleColor, lineWidth: 1.0))
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(scene.displayName). \(statusHeadline)")
                .accessibilityValue(
                    effectiveReduceMotion
                        ? "Static horological keyframe (Reduce Motion active)"
                        : "60 to 120 Hz multi-layer kinetic engraving"
                )
                .accessibilityIdentifier(NanoBananaAccessibilityIds.kineticCanvas)
            }

            VStack(spacing: 5) {
                Text(statusHeadline)
                    .font(.system(size: 18, weight: .bold, design: .serif))
                    .foregroundStyle(scene.inkColor)
                    .multilineTextAlignment(.center)
                    .accessibilityAddTraits(.isHeader)

                Text(telemetryCaption)
                    .font(.system(size: 12, weight: .regular, design: .monospaced))
                    .foregroundStyle(scene.mutedInkColor)
                    .multilineTextAlignment(.center)

                if scene == .tensorPrismChronograph || clampedProgress != nil {
                    let stageSummary: String = {
                        if let prog = clampedProgress {
                            let pct = Int((prog * 100.0).rounded())
                            return "\(activeStage.label.uppercased()) · \(pct)% MEASURED"
                        }
                        return "\(activeStage.label.uppercased()) · INDETERMINATE STREAM"
                    }()
                    Text(stageSummary)
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(scene.inkColor)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity)
                        .background(scene.surfaceAltColor)
                        .overlay(rectShape.stroke(scene.borderRuleColor, lineWidth: 1.0))
                        .padding(.top, 4)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity)
        .background(scene.surfaceColor)
        .overlay(rectShape.stroke(scene.borderRuleColor, lineWidth: 1.5))
    }
}

// MARK: - 5. Interactive Full-Screen Studio / Gallery View (`NanoBananaWaitScreenStudioView`)

public struct NanoBananaWaitScreenStudioView: View {
    @State private var selectedScene: NanoBananaWaitScene
    @State private var selectedCadence: NanoBananaKineticCadence
    @State private var stampCount: Int = 0
    @State private var stampImpulseProgress: Double = 0.0

    public let phaseProgress: Double?
    public let reduceMotionOverride: Bool?
    public let deterministicPhaseOverride: Double?
    public let thermalCritical: Bool
    public let onClose: () -> Void

    @Environment(\.accessibilityReduceMotion) private var systemReduceMotion

    public init(
        initialScene: NanoBananaWaitScene = .kaleidoFoxWaxPressDay,
        initialCadence: NanoBananaKineticCadence = .horologicalFlash,
        phaseProgress: Double? = nil,
        reduceMotionOverride: Bool? = nil,
        deterministicPhaseOverride: Double? = nil,
        thermalCritical: Bool = false,
        onClose: @escaping () -> Void = {}
    ) {
        _selectedScene = State(initialValue: initialScene)
        _selectedCadence = State(initialValue: initialCadence)
        self.phaseProgress = phaseProgress
        self.reduceMotionOverride = reduceMotionOverride
        self.deterministicPhaseOverride = deterministicPhaseOverride
        self.thermalCritical = thermalCritical || (ProcessInfo.processInfo.thermalState == .critical)
        self.onClose = onClose
    }

    private var effectiveReduceMotion: Bool {
        (reduceMotionOverride ?? systemReduceMotion) || thermalCritical
    }

    public var body: some View {
        let sharpRect = RoundedRectangle(cornerRadius: 1, style: .continuous)

        ZStack {
            selectedScene.surfaceColor
                .ignoresSafeArea()

            ScrollView(.vertical, showsIndicators: false) {
                VStack(spacing: 12) {
                    // Architectural Masthead + Close Button
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("NANO BANANA · KINETIC CHRONOMETER STUDIO")
                                .font(.system(size: 10, weight: .bold, design: .monospaced))
                                .foregroundStyle(selectedScene.mutedInkColor)
                            Text(selectedScene.displayName)
                                .font(.system(size: 16, weight: .bold, design: .serif))
                                .foregroundStyle(selectedScene.inkColor)
                                .accessibilityAddTraits(.isHeader)
                        }
                        Spacer(minLength: 8)
                        neoArchivalButton(
                            label: "CLOSE [X]",
                            isSelected: false,
                            accent: selectedScene.primaryAccentColor,
                            accessibilityId: NanoBananaAccessibilityIds.closeButton,
                            action: onClose
                        )
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: 620)
                    .background(selectedScene.surfaceAltColor)
                    .overlay(sharpRect.stroke(selectedScene.borderRuleColor, lineWidth: 1.5))

                    // Top Scene Switcher Tabs
                    HStack(spacing: 8) {
                        ForEach(NanoBananaWaitScene.allCases) { candidate in
                            neoArchivalButton(
                                label: candidate.tabLabel,
                                isSelected: selectedScene == candidate,
                                accent: selectedScene.primaryAccentColor,
                                accessibilityId: candidate.tabAccessibilityId,
                                expandWidth: true
                            ) {
                                selectedScene = candidate
                            }
                        }
                    }
                    .frame(maxWidth: 620)

                    // Kinetic Cadence / Flashiness Selector
                    HStack(spacing: 8) {
                        ForEach(NanoBananaKineticCadence.allCases) { tier in
                            neoArchivalButton(
                                label: tier.badgeLabel,
                                isSelected: selectedCadence == tier,
                                accent: selectedScene.claspAccentColor,
                                accessibilityId: tier.accessibilityId,
                                expandWidth: true
                            ) {
                                selectedCadence = tier
                            }
                        }
                    }
                    .frame(maxWidth: 620)

                    // Main Multi-Layer 60/120 Hz Kinetic Waitscreen Canvas
                    NanoBananaKineticWaitCanvas(
                        scene: selectedScene,
                        phaseProgress: phaseProgress,
                        statusHeadline: selectedScene.defaultHeadline,
                        telemetryCaption: selectedScene.defaultTelemetryCaption,
                        reduceMotionOverride: reduceMotionOverride,
                        deterministicPhaseOverride: deterministicPhaseOverride,
                        thermalCritical: thermalCritical,
                        cadence: selectedCadence,
                        stampImpulseProgress: stampImpulseProgress
                    )
                    .frame(maxWidth: 620)

                    // Interactive STAMP FOX SEAL Shockwave Trigger
                    Button {
                        triggerMoltenWaxStampImpulse()
                    } label: {
                        let stampLabel = (stampCount > 0)
                            ? "STAMP FOX SEAL · EMBOSSED #\(stampCount)"
                            : "STAMP FOX SEAL"
                        Text(stampLabel)
                            .font(.system(size: 13, weight: .bold, design: .monospaced))
                            .foregroundStyle(Color(.sRGB, red: 0.98, green: 0.969, blue: 0.941, opacity: 1.0))
                            .padding(.horizontal, 16)
                            .padding(.vertical, 12)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(selectedScene.waxCoreColor)
                            .overlay(sharpRect.stroke(selectedScene.borderRuleColor, lineWidth: 1.8))
                            .background(
                                sharpRect
                                    .fill(selectedScene.borderRuleColor.opacity(0.65))
                                    .offset(x: 2, y: 2)
                            )
                    }
                    .buttonStyle(.plain)
                    .frame(maxWidth: 620)
                    .accessibilityIdentifier(NanoBananaAccessibilityIds.stampTrigger)

                    // Live Zero-Egress Horological Telemetry Strip
                    Text(NanoBananaAccessibilityIds.telemetryStripText)
                        .font(.system(size: 11, weight: .bold, design: .monospaced))
                        .foregroundStyle(selectedScene.inkColor)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .frame(maxWidth: 620)
                        .frame(maxWidth: .infinity)
                        .background(selectedScene.surfaceAltColor)
                        .overlay(sharpRect.stroke(selectedScene.borderRuleColor, lineWidth: 1.0))
                        .accessibilityIdentifier(NanoBananaAccessibilityIds.telemetryStrip)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .frame(maxWidth: .infinity)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(NanoBananaAccessibilityIds.studioRoot)
    }

    @ViewBuilder
    private func neoArchivalButton(
        label: String,
        isSelected: Bool,
        accent: Color,
        accessibilityId: String,
        expandWidth: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        let sharpRect = RoundedRectangle(cornerRadius: 1, style: .continuous)
        let strokeColor = isSelected ? accent : selectedScene.borderRuleColor
        let fillColor = isSelected ? accent.opacity(0.20) : selectedScene.surfaceAltColor

        Button(action: action) {
            Text(label)
                .font(.system(size: 11, weight: isSelected ? .bold : .semibold, design: .monospaced))
                .foregroundStyle(selectedScene.inkColor)
                .lineLimit(1)
                .minimumScaleFactor(0.75)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .frame(maxWidth: expandWidth ? .infinity : nil, minHeight: 44)
                .background(fillColor)
                .overlay(sharpRect.stroke(strokeColor, lineWidth: isSelected ? 1.8 : 1.0))
                .background(
                    sharpRect
                        .fill(strokeColor.opacity(0.55))
                        .offset(x: 2, y: 2)
                )
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier(accessibilityId)
    }

    private func triggerMoltenWaxStampImpulse() {
        #if os(iOS) && canImport(UIKit)
        let gen = UIImpactFeedbackGenerator(style: .heavy)
        gen.impactOccurred()
        #endif
        stampCount += 1
        guard !effectiveReduceMotion else {
            stampImpulseProgress = 0.0
            return
        }
        stampImpulseProgress = 0.05
        withAnimation(.easeOut(duration: 0.58)) {
            stampImpulseProgress = 1.0
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.62) {
            stampImpulseProgress = 0.0
        }
    }
}

// MARK: - 6. Multi-Layer 60/120 Hz Horological SwiftUI GraphicsContext Renderers

private enum NanoBananaCanvasRenderer {
    static func drawScene(
        scene: NanoBananaWaitScene,
        ctx: inout GraphicsContext,
        size: CGSize,
        phase: Double,
        phaseProgress: Double?,
        stampImpulse: Double,
        reduceMotion: Bool
    ) {
        switch scene {
        case .kaleidoFoxWaxPressDay:
            drawKaleidoWaxPressDay(ctx: &ctx, size: size, phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        case .nocturneAstrolabeFoxNight:
            drawNocturneAstrolabeNight(ctx: &ctx, size: size, phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        case .tensorPrismChronograph:
            drawTensorPrismChronograph(
                ctx: &ctx,
                size: size,
                phase: phase,
                phaseProgress: phaseProgress,
                stampImpulse: stampImpulse,
                reduceMotion: reduceMotion
            )
        }
    }

    private static func toSquarePt(_ pt: NanoBananaPoint, in size: CGSize) -> CGPoint {
        let side = min(size.width, size.height)
        let ox = (size.width - side) * 0.5
        let oy = (size.height - side) * 0.5
        return CGPoint(x: ox + pt.x * side, y: oy + pt.y * side)
    }

    private static func buildPolygonPath(_ points: [NanoBananaPoint], in size: CGSize, closed: Bool = true) -> Path {
        var path = Path()
        guard let first = points.first else { return path }
        path.move(to: toSquarePt(first, in: size))
        for pt in points.dropFirst() {
            path.addLine(to: toSquarePt(pt, in: size))
        }
        if closed { path.closeSubpath() }
        return path
    }

    private static func circlePath(center: CGPoint, radius: CGFloat) -> Path {
        Path(ellipseIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2))
    }

    private static func linePath(from a: CGPoint, to b: CGPoint) -> Path {
        var p = Path()
        p.move(to: a)
        p.addLine(to: b)
        return p
    }

    // MARK: Scene 1 — Kaleido Wax-Press Chronometer (Day)
    private static func drawKaleidoWaxPressDay(
        ctx: inout GraphicsContext,
        size: CGSize,
        phase: Double,
        stampImpulse: Double,
        reduceMotion: Bool
    ) {
        let side = min(size.width, size.height)
        let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)

        let vellum = NanoBananaColorAudit.parseSwiftUIColor("#F4EFE4")
        let vellumHi = NanoBananaColorAudit.parseSwiftUIColor("#FAF7F0")
        let verdigris = NanoBananaColorAudit.parseSwiftUIColor("#1E5647")
        let cobalt = NanoBananaColorAudit.parseSwiftUIColor("#19445C")
        let brassLight = NanoBananaColorAudit.parseSwiftUIColor("#C89B3C")
        let brassMid = NanoBananaColorAudit.parseSwiftUIColor("#9E7B2F")
        let brassDark = NanoBananaColorAudit.parseSwiftUIColor("#6E4B11")
        let waxCore = NanoBananaColorAudit.parseSwiftUIColor("#A62B22")
        let waxHi = NanoBananaColorAudit.parseSwiftUIColor("#D6493E")
        let waxShadow = NanoBananaColorAudit.parseSwiftUIColor("#5C140F")
        let goldLeaf = NanoBananaColorAudit.parseSwiftUIColor("#DFB45A")

        ctx.fill(
            Path(CGRect(origin: .zero, size: size)),
            with: .radialGradient(
                Gradient(colors: [vellumHi, vellum]),
                center: center,
                startRadius: 0,
                endRadius: side * 0.65
            )
        )

        // Layer 1a: Mitered double architectural frame + verdigris corner clasps
        let padOuter = side * 0.042
        let padInner = side * 0.068
        ctx.stroke(
            Path(CGRect(x: padOuter, y: padOuter, width: size.width - padOuter * 2, height: size.height - padOuter * 2)),
            with: .color(brassDark),
            lineWidth: max(1.2, side * 0.0035)
        )
        ctx.stroke(
            Path(CGRect(x: padInner, y: padInner, width: size.width - padInner * 2, height: size.height - padInner * 2)),
            with: .color(verdigris.opacity(0.85)),
            lineWidth: max(1.0, side * 0.0025)
        )

        let claspSpan = side * 0.088
        let corners: [(CGPoint, CGFloat, CGFloat)] = [
            (CGPoint(x: padOuter, y: padOuter), 1, 1),
            (CGPoint(x: size.width - padOuter, y: padOuter), -1, 1),
            (CGPoint(x: padOuter, y: size.height - padOuter), 1, -1),
            (CGPoint(x: size.width - padOuter, y: size.height - padOuter), -1, -1),
        ]
        for (origin, sx, sy) in corners {
            var tri = Path()
            tri.move(to: origin)
            tri.addLine(to: CGPoint(x: origin.x + sx * claspSpan, y: origin.y))
            tri.addLine(to: CGPoint(x: origin.x, y: origin.y + sy * claspSpan))
            tri.closeSubpath()
            ctx.fill(tri, with: .color(verdigris))
            ctx.stroke(tri, with: .color(brassDark), lineWidth: max(1.0, side * 0.0024))
            ctx.stroke(
                linePath(
                    from: CGPoint(x: origin.x + sx * claspSpan * 1.12, y: origin.y),
                    to: CGPoint(x: origin.x, y: origin.y + sy * claspSpan * 1.12)
                ),
                with: .color(brassLight),
                lineWidth: max(2.2, side * 0.011)
            )
        }

        // Layer 2: Counter-rotating 120 vernier ticks + Prussian-cobalt guilloché
        let tickRot = reduceMotion ? 0.0 : 2.0 * Double.pi * phase * 0.25
        for i in 0..<NanoBananaHorologicalMath.vernierTickCount {
            let theta = tickRot + Double(i) * (2.0 * Double.pi / Double(NanoBananaHorologicalMath.vernierTickCount))
            let isMajor = (i % 10 == 0)
            let isMid = (i % 5 == 0)
            let r0 = side * 0.382
            let r1 = side * (isMajor ? 0.420 : (isMid ? 0.408 : 0.398))
            let p0 = CGPoint(x: center.x + r0 * CGFloat(cos(theta)), y: center.y + r0 * CGFloat(sin(theta)))
            let p1 = CGPoint(x: center.x + r1 * CGFloat(cos(theta)), y: center.y + r1 * CGFloat(sin(theta)))
            ctx.stroke(
                linePath(from: p0, to: p1),
                with: .color(isMajor ? cobalt : brassDark.opacity(0.72)),
                lineWidth: isMajor ? max(1.4, side * 0.0036) : max(0.8, side * 0.0018)
            )
        }

        ctx.stroke(circlePath(center: center, radius: side * 0.376), with: .color(cobalt), lineWidth: max(1.2, side * 0.003))
        ctx.stroke(circlePath(center: center, radius: side * 0.330), with: .color(cobalt), lineWidth: max(1.2, side * 0.003))
        for wIdx in 0..<3 {
            let wavePts = NanoBananaHorologicalMath.guillocheWavePoints(waveIndex: wIdx, phase: phase, reduceMotion: reduceMotion)
            ctx.stroke(
                buildPolygonPath(wavePts, in: size, closed: true),
                with: .color(cobalt.opacity(0.86)),
                lineWidth: max(1.0, side * 0.0024)
            )
        }

        // Layer 3: Planetary Swiss Escapement Gear Train
        ctx.stroke(circlePath(center: center, radius: side * 0.316), with: .color(brassDark), lineWidth: max(1.4, side * 0.004))
        let gears = NanoBananaHorologicalMath.planetaryEscapementGears(phase: phase, reduceMotion: reduceMotion)
        for gear in gears {
            let gCenter = toSquarePt(gear.center, in: size)
            let gRadius = CGFloat(gear.pitchRadius) * side
            for t in 0..<gear.toothCount {
                let a = gear.spinAngleRad + Double(t) * (2.0 * Double.pi / Double(gear.toothCount))
                let p0 = CGPoint(x: gCenter.x + gRadius * 0.88 * CGFloat(cos(a)), y: gCenter.y + gRadius * 0.88 * CGFloat(sin(a)))
                let p1 = CGPoint(x: gCenter.x + gRadius * 1.14 * CGFloat(cos(a)), y: gCenter.y + gRadius * 1.14 * CGFloat(sin(a)))
                ctx.stroke(linePath(from: p0, to: p1), with: .color(brassDark), lineWidth: max(1.3, side * 0.0042))
            }
            ctx.fill(circlePath(center: gCenter, radius: gRadius * 0.92), with: .color(brassLight))
            ctx.stroke(circlePath(center: gCenter, radius: gRadius * 0.92), with: .color(brassDark), lineWidth: max(1.1, side * 0.0028))
            if gear.isMajorSpokedWheel {
                ctx.fill(circlePath(center: gCenter, radius: gRadius * 0.62), with: .color(vellum))
                for sp in 0..<5 {
                    let sa = gear.spinAngleRad + Double(sp) * (2.0 * Double.pi / 5.0)
                    let spEnd = CGPoint(x: gCenter.x + gRadius * 0.66 * CGFloat(cos(sa)), y: gCenter.y + gRadius * 0.66 * CGFloat(sin(sa)))
                    ctx.stroke(linePath(from: gCenter, to: spEnd), with: .color(brassMid), lineWidth: max(1.4, side * 0.0045))
                }
            }
            ctx.fill(circlePath(center: gCenter, radius: gRadius * 0.22), with: .color(brassDark))
        }

        // Layer 1b: 8 Radial Brass Compass Calipers
        let calipers = NanoBananaHorologicalMath.radialCalipers(phase: phase, reduceMotion: reduceMotion)
        for cal in calipers {
            let pivot = toSquarePt(cal.pivot, in: size)
            let leftJaw = toSquarePt(cal.leftJawTip, in: size)
            let rightJaw = toSquarePt(cal.rightJawTip, in: size)
            let needle = toSquarePt(cal.needleTip, in: size)
            ctx.stroke(linePath(from: pivot, to: leftJaw), with: .color(brassDark), lineWidth: max(2.2, side * 0.007))
            ctx.stroke(linePath(from: pivot, to: leftJaw), with: .color(brassLight), lineWidth: max(1.2, side * 0.0038))
            ctx.stroke(linePath(from: pivot, to: rightJaw), with: .color(brassDark), lineWidth: max(2.2, side * 0.007))
            ctx.stroke(linePath(from: pivot, to: rightJaw), with: .color(brassLight), lineWidth: max(1.2, side * 0.0038))
            ctx.stroke(linePath(from: pivot, to: needle), with: .color(verdigris), lineWidth: max(1.8, side * 0.0052))
            ctx.fill(circlePath(center: pivot, radius: side * 0.014), with: .color(brassLight))
            ctx.stroke(circlePath(center: pivot, radius: side * 0.014), with: .color(brassDark), lineWidth: max(1.0, side * 0.0025))
        }

        // Layer 4a: 14 Concentric Wavy Gold-Leaf Guilloché Rings + Shockwave
        for rIdx in 0..<NanoBananaHorologicalMath.goldGuillocheRingCount {
            let ringPts = NanoBananaHorologicalMath.wavyGoldGuillocheRing(
                ringIndex: rIdx,
                phase: phase,
                stampImpulse: stampImpulse,
                reduceMotion: reduceMotion
            )
            ctx.stroke(
                buildPolygonPath(ringPts, in: size, closed: true),
                with: .color(brassMid.opacity(0.62)),
                lineWidth: max(0.9, side * 0.002)
            )
        }
        if !reduceMotion {
            let shockR = CGFloat(NanoBananaHorologicalMath.waxShockwaveRadius(phase: phase, stampImpulse: stampImpulse, reduceMotion: false)) * side
            let shockAlpha = (stampImpulse > 0.001) ? max(0.12, 1.0 - stampImpulse * 0.65) : 0.38
            ctx.stroke(
                circlePath(center: center, radius: shockR),
                with: .color(goldLeaf.opacity(shockAlpha)),
                lineWidth: max(1.6, side * 0.0045)
            )
        }

        // Layer 4b: Molten Venetian Cinnabar Sealing-Wax Pool
        let waxPts = NanoBananaHorologicalMath.moltenWaxPoolContour(phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        let waxPath = buildPolygonPath(waxPts, in: size, closed: true)
        ctx.fill(
            waxPath,
            with: .radialGradient(
                Gradient(colors: [waxHi, waxCore, waxShadow]),
                center: CGPoint(x: center.x - side * 0.045, y: center.y - side * 0.045),
                startRadius: side * 0.01,
                endRadius: side * 0.24
            )
        )
        ctx.stroke(circlePath(center: center, radius: side * 0.150), with: .color(waxShadow.opacity(0.65)), lineWidth: max(2.2, side * 0.007))
        ctx.stroke(circlePath(center: center, radius: side * 0.146), with: .color(waxHi.opacity(0.72)), lineWidth: max(1.1, side * 0.0028))

        // Layer 4c: Laurel Sprigs + 14-Facet Origami Fox Crest + 18 Gold Embers
        for sideSign in [-1.0, 1.0] {
            for leaf in 0..<5 {
                let a = Double.pi * 0.68 + Double(leaf) * 0.22
                let lx = center.x + CGFloat(sideSign * sin(a)) * side * 0.118
                let ly = center.y + CGFloat(cos(a)) * side * 0.105 - side * 0.01
                ctx.fill(circlePath(center: CGPoint(x: lx, y: ly), radius: side * 0.0075), with: .color(goldLeaf))
            }
        }

        let facets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        for facet in facets {
            let fPath = buildPolygonPath(facet.vertices, in: size, closed: true)
            let shade = facet.shadeFactor
            let shadedGold = Color(
                .sRGB,
                red: min(1.0, (223.0 / 255.0) * shade),
                green: min(1.0, (180.0 / 255.0) * shade),
                blue: min(1.0, (90.0 / 255.0) * shade * 0.92),
                opacity: 1.0
            )
            ctx.fill(fPath, with: .color(shadedGold))
            ctx.stroke(fPath, with: .color(waxShadow.opacity(0.65)), lineWidth: max(0.8, side * 0.0018))
        }

        let embers = NanoBananaHorologicalMath.goldLeafEmbers(phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        for ember in embers {
            let ePt = toSquarePt(ember.position, in: size)
            ctx.fill(
                circlePath(center: ePt, radius: max(1.2, CGFloat(ember.radius) * side)),
                with: .color(goldLeaf.opacity(ember.alpha))
            )
        }
    }

    // MARK: Scene 2 — Nocturne Celestial Astrolabe (Night)
    private static func drawNocturneAstrolabeNight(
        ctx: inout GraphicsContext,
        size: CGSize,
        phase: Double,
        stampImpulse: Double,
        reduceMotion: Bool
    ) {
        let side = min(size.width, size.height)
        let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)

        let obsidian = NanoBananaColorAudit.parseSwiftUIColor("#101210")
        let obsidianElevated = NanoBananaColorAudit.parseSwiftUIColor("#171A17")
        let antiqueBrass = NanoBananaColorAudit.parseSwiftUIColor("#7A6C4D")
        let lumenGold = NanoBananaColorAudit.parseSwiftUIColor("#DFB45A")
        let celadon = NanoBananaColorAudit.parseSwiftUIColor("#72BEAA")
        let ultramarine = NanoBananaColorAudit.parseSwiftUIColor("#6E9BC5")
        let waxEmber = NanoBananaColorAudit.parseSwiftUIColor("#E06D58")
        let waxDeep = NanoBananaColorAudit.parseSwiftUIColor("#A62B22")
        let parchment = NanoBananaColorAudit.parseSwiftUIColor("#ECE6D8")

        ctx.fill(
            Path(CGRect(origin: .zero, size: size)),
            with: .radialGradient(
                Gradient(colors: [obsidianElevated, obsidian]),
                center: center,
                startRadius: 0,
                endRadius: side * 0.60
            )
        )

        let bezelRadii: [CGFloat] = [0.455, 0.422, 0.378, 0.258]
        for (idx, rFrac) in bezelRadii.enumerated() {
            ctx.stroke(
                circlePath(center: center, radius: side * rFrac),
                with: .color((idx == 0 || idx == 3) ? lumenGold.opacity(0.82) : antiqueBrass),
                lineWidth: max(1.1, side * ((idx == 0) ? 0.0042 : 0.0026))
            )
        }

        for i in 0..<NanoBananaHorologicalMath.vernierTickCount {
            let theta = Double(i) * (2.0 * Double.pi / Double(NanoBananaHorologicalMath.vernierTickCount))
            let isMajor = (i % 10 == 0)
            let r0 = side * 0.424
            let r1 = side * (isMajor ? 0.450 : 0.436)
            let p0 = CGPoint(x: center.x + r0 * CGFloat(cos(theta)), y: center.y + r0 * CGFloat(sin(theta)))
            let p1 = CGPoint(x: center.x + r1 * CGFloat(cos(theta)), y: center.y + r1 * CGFloat(sin(theta)))
            ctx.stroke(
                linePath(from: p0, to: p1),
                with: .color(isMajor ? lumenGold : antiqueBrass),
                lineWidth: isMajor ? max(1.3, side * 0.0034) : max(0.8, side * 0.0016)
            )
        }

        for ray in 0..<72 {
            let theta = Double(ray) * (2.0 * Double.pi / 72.0)
            let r0 = side * 0.262
            let r1 = side * ((ray % 3 == 0) ? 0.372 : 0.340)
            let p0 = CGPoint(x: center.x + r0 * CGFloat(cos(theta)), y: center.y + r0 * CGFloat(sin(theta)))
            let p1 = CGPoint(x: center.x + r1 * CGFloat(cos(theta)), y: center.y + r1 * CGFloat(sin(theta)))
            ctx.stroke(linePath(from: p0, to: p1), with: .color(antiqueBrass.opacity(0.50)), lineWidth: max(0.8, side * 0.0016))
        }

        let gears = NanoBananaHorologicalMath.planetaryEscapementGears(phase: phase, reduceMotion: reduceMotion)
        for gear in gears {
            let gPos = CGPoint(
                x: center.x + CGFloat(gear.center.x - 0.5) * side * 0.62,
                y: center.y + CGFloat(gear.center.y - 0.5) * side * 0.62
            )
            let gr = CGFloat(gear.pitchRadius) * side * 0.85
            ctx.stroke(circlePath(center: gPos, radius: gr), with: .color(antiqueBrass.opacity(0.78)), lineWidth: max(1.2, side * 0.003))
            ctx.fill(circlePath(center: gPos, radius: gr * 0.35), with: .color(lumenGold.opacity(0.45)))
        }
        ctx.stroke(
            linePath(from: CGPoint(x: center.x - side * 0.255, y: center.y), to: CGPoint(x: center.x + side * 0.255, y: center.y)),
            with: .color(antiqueBrass),
            lineWidth: max(2.0, side * 0.0055)
        )
        ctx.stroke(
            linePath(from: CGPoint(x: center.x, y: center.y - side * 0.255), to: CGPoint(x: center.x, y: center.y + side * 0.255)),
            with: .color(antiqueBrass),
            lineWidth: max(2.0, side * 0.0055)
        )

        let ringColors = [lumenGold, celadon, ultramarine]
        for axis in 0..<3 {
            let ringPts = NanoBananaHorologicalMath.astrolabeArmillaryRing(axisIndex: axis, phase: phase, reduceMotion: reduceMotion)
            let c = ringColors[axis]
            ctx.stroke(
                buildPolygonPath(ringPts, in: size, closed: true),
                with: .color(c.opacity(0.88)),
                lineWidth: max(1.5, side * ((axis == 0) ? 0.0052 : 0.0034))
            )
            let starIdx = (Int(phase * Double(ringPts.count)) + axis * 23) % ringPts.count
            let starPt = toSquarePt(ringPts[starIdx], in: size)
            ctx.fill(circlePath(center: starPt, radius: max(2.4, side * 0.008)), with: .color(parchment))
            ctx.stroke(circlePath(center: starPt, radius: max(4.2, side * 0.014)), with: .color(c), lineWidth: max(1.0, side * 0.0024))
        }

        let alidadeTip = toSquarePt(NanoBananaHorologicalMath.astrolabeAlidadeEndpoint(phase: phase, reduceMotion: reduceMotion), in: size)
        let oppositeTip = CGPoint(x: center.x * 2 - alidadeTip.x, y: center.y * 2 - alidadeTip.y)
        ctx.stroke(linePath(from: oppositeTip, to: alidadeTip), with: .color(lumenGold.opacity(0.90)), lineWidth: max(1.6, side * 0.0042))
        ctx.fill(circlePath(center: alidadeTip, radius: max(3.0, side * 0.009)), with: .color(celadon))

        let pulse = reduceMotion ? 1.0 : (1.0 + 0.05 * sin(2.0 * Double.pi * phase) + 0.08 * stampImpulse)
        ctx.stroke(
            circlePath(center: center, radius: side * 0.145 * CGFloat(pulse)),
            with: .color(waxEmber.opacity(0.35)),
            lineWidth: max(1.4, side * 0.0035)
        )
        ctx.fill(
            circlePath(center: center, radius: side * 0.110),
            with: .radialGradient(
                Gradient(colors: [waxEmber, waxDeep]),
                center: CGPoint(x: center.x - side * 0.02, y: center.y - side * 0.02),
                startRadius: 0,
                endRadius: side * 0.115
            )
        )
        ctx.stroke(circlePath(center: center, radius: side * 0.112), with: .color(lumenGold), lineWidth: max(1.8, side * 0.0048))

        let facets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        for facet in facets {
            let scaled = facet.vertices.map {
                NanoBananaPoint(x: 0.5 + ($0.x - 0.5) * 0.68, y: 0.5 + ($0.y - 0.5) * 0.68)
            }
            ctx.fill(
                buildPolygonPath(scaled, in: size, closed: true),
                with: .color(parchment.opacity(0.72 + 0.26 * facet.shadeFactor))
            )
        }
    }

    // MARK: Scene 3 — Guilloché Tensor Prism Chronograph (Hydration)
    private static func drawTensorPrismChronograph(
        ctx: inout GraphicsContext,
        size: CGSize,
        phase: Double,
        phaseProgress: Double?,
        stampImpulse: Double,
        reduceMotion: Bool
    ) {
        let side = min(size.width, size.height)
        let center = CGPoint(x: size.width * 0.5, y: size.height * 0.5)

        let vellum = NanoBananaColorAudit.parseSwiftUIColor("#F4EFE4")
        let obsidian = NanoBananaColorAudit.parseSwiftUIColor("#101210")
        let brassLight = NanoBananaColorAudit.parseSwiftUIColor("#DFB45A")
        let brassMid = NanoBananaColorAudit.parseSwiftUIColor("#C89B3C")
        let brassDark = NanoBananaColorAudit.parseSwiftUIColor("#6E4B11")
        let crystalIce = NanoBananaColorAudit.parseSwiftUIColor("#FAF7F0")
        let crystalSlate = NanoBananaColorAudit.parseSwiftUIColor("#6E9BC5")

        var topLeftHalf = Path()
        topLeftHalf.move(to: .zero)
        topLeftHalf.addLine(to: CGPoint(x: size.width, y: 0))
        topLeftHalf.addLine(to: CGPoint(x: 0, y: size.height))
        topLeftHalf.closeSubpath()

        var bottomRightHalf = Path()
        bottomRightHalf.move(to: CGPoint(x: size.width, y: 0))
        bottomRightHalf.addLine(to: CGPoint(x: size.width, y: size.height))
        bottomRightHalf.addLine(to: CGPoint(x: 0, y: size.height))
        bottomRightHalf.closeSubpath()

        ctx.fill(topLeftHalf, with: .color(vellum))
        ctx.fill(bottomRightHalf, with: .color(obsidian))

        func drawVernierAndGuilloche(in targetCtx: inout GraphicsContext, ringColor: Color) {
            for i in 0..<NanoBananaHorologicalMath.vernierTickCount {
                let theta = Double(i) * (2.0 * Double.pi / Double(NanoBananaHorologicalMath.vernierTickCount))
                let isMajor = (i % 10 == 0)
                let r0 = side * 0.355
                let r1 = side * (isMajor ? 0.402 : 0.378)
                let p0 = CGPoint(x: center.x + r0 * CGFloat(cos(theta)), y: center.y + r0 * CGFloat(sin(theta)))
                let p1 = CGPoint(x: center.x + r1 * CGFloat(cos(theta)), y: center.y + r1 * CGFloat(sin(theta)))
                targetCtx.stroke(
                    linePath(from: p0, to: p1),
                    with: .color(ringColor),
                    lineWidth: isMajor ? max(1.3, side * 0.0032) : max(0.8, side * 0.0016)
                )
            }
            for wIdx in 0..<4 {
                let ringPts = NanoBananaHorologicalMath.wavyGoldGuillocheRing(
                    ringIndex: wIdx * 3,
                    phase: phase,
                    stampImpulse: stampImpulse,
                    reduceMotion: reduceMotion
                )
                let expanded = ringPts.map {
                    NanoBananaPoint(x: 0.5 + ($0.x - 0.5) * 1.52, y: 0.5 + ($0.y - 0.5) * 1.52)
                }
                targetCtx.stroke(
                    buildPolygonPath(expanded, in: size, closed: true),
                    with: .color(ringColor.opacity(0.72)),
                    lineWidth: max(0.9, side * 0.0020)
                )
            }
        }

        var vellumCtx = ctx
        vellumCtx.clip(to: topLeftHalf)
        drawVernierAndGuilloche(in: &vellumCtx, ringColor: brassDark)

        var obsidianCtx = ctx
        obsidianCtx.clip(to: bottomRightHalf)
        drawVernierAndGuilloche(in: &obsidianCtx, ringColor: brassLight.opacity(0.80))

        // 1.5pt Burnished Brass 45-degree Dividing Rule
        ctx.stroke(
            linePath(from: CGPoint(x: 0, y: size.height), to: CGPoint(x: size.width, y: 0)),
            with: .color(brassMid),
            lineWidth: max(1.5, side * 0.004)
        )

        // Incoming Parchment Light Beam from Top-Left
        var beamPath = Path()
        beamPath.move(to: CGPoint(x: 0, y: side * 0.08))
        beamPath.addLine(to: CGPoint(x: side * 0.08, y: 0))
        beamPath.addLine(to: CGPoint(x: center.x + side * 0.04, y: center.y - side * 0.04))
        beamPath.addLine(to: CGPoint(x: center.x - side * 0.04, y: center.y + side * 0.04))
        beamPath.closeSubpath()
        ctx.fill(
            beamPath,
            with: .linearGradient(
                Gradient(colors: [Color.white.opacity(0.82), brassLight.opacity(0.32)]),
                startPoint: .zero,
                endPoint: center
            )
        )

        // 4 Dispersing Kaleido Mineral Pigment Ribbons
        let ribbons = NanoBananaHorologicalMath.prismDispersionRibbons(
            phase: phase,
            phaseProgress: phaseProgress,
            reduceMotion: reduceMotion
        )
        for rib in ribbons {
            let rootC = NanoBananaColorAudit.parseSwiftUIColor(rib.rootHex)
            let tipC = NanoBananaColorAudit.parseSwiftUIColor(rib.tipHex)
            let rPath = buildPolygonPath(rib.polygon, in: size, closed: true)
            ctx.fill(
                rPath,
                with: .linearGradient(
                    Gradient(colors: [rootC, tipC]),
                    startPoint: center,
                    endPoint: toSquarePt(rib.polygon[1], in: size)
                )
            )
            ctx.stroke(rPath, with: .color(tipC.opacity(0.85)), lineWidth: max(1.0, side * 0.0022))
        }

        // Toothed Brass Chronograph Turbine Ring
        let turbineR = side * 0.238
        let turbineRot = reduceMotion ? 0.0 : -2.0 * Double.pi * phase * 0.4
        for t in 0..<72 {
            let a = turbineRot + Double(t) * (2.0 * Double.pi / 72.0)
            let p0 = CGPoint(x: center.x + turbineR * 0.96 * CGFloat(cos(a)), y: center.y + turbineR * 0.96 * CGFloat(sin(a)))
            let p1 = CGPoint(x: center.x + turbineR * 1.05 * CGFloat(cos(a)), y: center.y + turbineR * 1.05 * CGFloat(sin(a)))
            ctx.stroke(linePath(from: p0, to: p1), with: .color(brassMid), lineWidth: max(1.3, side * 0.0038))
        }
        ctx.fill(circlePath(center: center, radius: turbineR * 0.95), with: .color(obsidian))
        ctx.stroke(circlePath(center: center, radius: turbineR * 0.95), with: .color(brassLight), lineWidth: max(3.5, side * 0.015))
        ctx.stroke(circlePath(center: center, radius: turbineR * 0.88), with: .color(brassDark), lineWidth: max(1.2, side * 0.003))

        // Multifaceted 12-Vertex Chamfered Optical Crystal Prism + Wireframe Fox
        let crystalPts = NanoBananaHorologicalMath.prismCrystalVertices(phase: phase, reduceMotion: reduceMotion)
        let crystalPath = buildPolygonPath(crystalPts, in: size, closed: true)
        ctx.fill(
            crystalPath,
            with: .linearGradient(
                Gradient(colors: [crystalIce.opacity(0.86), crystalSlate.opacity(0.34), crystalIce.opacity(0.72)]),
                startPoint: CGPoint(x: center.x - turbineR, y: center.y - turbineR),
                endPoint: CGPoint(x: center.x + turbineR, y: center.y + turbineR)
            )
        )
        for pt in crystalPts {
            let pOuter = toSquarePt(pt, in: size)
            let pInner = CGPoint(
                x: center.x + (pOuter.x - center.x) * 0.72,
                y: center.y + (pOuter.y - center.y) * 0.72
            )
            ctx.stroke(linePath(from: pOuter, to: pInner), with: .color(crystalIce.opacity(0.70)), lineWidth: max(1.0, side * 0.0022))
        }
        ctx.stroke(crystalPath, with: .color(crystalIce), lineWidth: max(1.6, side * 0.0042))

        let foxFacets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase: phase, stampImpulse: stampImpulse, reduceMotion: reduceMotion)
        for facet in foxFacets {
            let fPath = buildPolygonPath(facet.vertices, in: size, closed: true)
            ctx.fill(fPath, with: .color(crystalIce.opacity(0.24)))
            ctx.stroke(fPath, with: .color(brassLight), lineWidth: max(1.2, side * 0.0028))
        }

        // Outer Architectural Brass Rule + 4 Screwed L-Shaped Brass Corner Clasps
        let framePad = side * 0.036
        ctx.stroke(
            Path(CGRect(x: framePad, y: framePad, width: size.width - framePad * 2, height: size.height - framePad * 2)),
            with: .color(brassMid),
            lineWidth: max(1.4, side * 0.0036)
        )
        let bracketLen = side * 0.115
        let bracketThick = side * 0.032
        let cornerSpecs: [(CGPoint, CGFloat, CGFloat)] = [
            (CGPoint(x: framePad, y: framePad), 1, 1),
            (CGPoint(x: size.width - framePad, y: framePad), -1, 1),
            (CGPoint(x: framePad, y: size.height - framePad), 1, -1),
            (CGPoint(x: size.width - framePad, y: size.height - framePad), -1, -1),
        ]
        for (orig, sx, sy) in cornerSpecs {
            var lPath = Path()
            lPath.move(to: orig)
            lPath.addLine(to: CGPoint(x: orig.x + sx * bracketLen, y: orig.y))
            lPath.addLine(to: CGPoint(x: orig.x + sx * (bracketLen - bracketThick * 0.6), y: orig.y + sy * bracketThick))
            lPath.addLine(to: CGPoint(x: orig.x + sx * bracketThick, y: orig.y + sy * bracketThick))
            lPath.addLine(to: CGPoint(x: orig.x + sx * bracketThick, y: orig.y + sy * (bracketLen - bracketThick * 0.6)))
            lPath.addLine(to: CGPoint(x: orig.x, y: orig.y + sy * bracketLen))
            lPath.closeSubpath()
            ctx.fill(lPath, with: .color(brassMid))
            ctx.stroke(lPath, with: .color(brassDark), lineWidth: max(1.0, side * 0.0025))
            let screwCenter = CGPoint(x: orig.x + sx * bracketThick * 0.55, y: orig.y + sy * bracketThick * 0.55)
            ctx.fill(circlePath(center: screwCenter, radius: side * 0.009), with: .color(brassLight))
            ctx.stroke(circlePath(center: screwCenter, radius: side * 0.009), with: .color(brassDark), lineWidth: max(0.9, side * 0.002))
        }
    }
}
