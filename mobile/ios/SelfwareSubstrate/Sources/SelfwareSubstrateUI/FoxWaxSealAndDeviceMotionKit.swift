import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 1. Animated Selfware Fox Wax Seal Contracts & Deterministic Geometry

/// Lifecycle animation state of the Selfware Fox Wax Seal attestation stamp.
public enum FoxWaxSealState: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case idleBreathing = "idle_breathing"
    case stamping = "stamping"
    case sealedVerified = "sealed_verified"
    case refusalBlocked = "refusal_blocked"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var accessibilitySummary: String {
        switch self {
        case .idleBreathing: return "Selfware fox wax seal standing by, 0 bytes cloud egress"
        case .stamping: return "Sealing post-quantum attestation stamp"
        case .sealedVerified: return "Verified local seal locked with Lean 4 and ML-DSA-65"
        case .refusalBlocked: return "Fail-closed privacy lock engaged"
        }
    }
}

/// Curated wax pigment styles for the Selfware Fox Wax Seal (all high-craft, offline-only).
public enum FoxWaxSealPalette: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case crimsonClassic = "crimson_classic"
    case emeraldVault = "emerald_vault"
    case amberStudio = "amber_studio"
    case obsidianAaa = "obsidian_aaa"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .crimsonClassic: return "Crimson Wax"
        case .emeraldVault: return "Emerald Vault"
        case .amberStudio: return "Amber Atelier"
        case .obsidianAaa: return "Obsidian AAA"
        }
    }

    public var waxOuterHex: String {
        switch self {
        case .crimsonClassic: return "#881337"
        case .emeraldVault: return "#064E3B"
        case .amberStudio: return "#78350F"
        case .obsidianAaa: return "#09090B"
        }
    }

    public var waxInnerHex: String {
        switch self {
        case .crimsonClassic: return "#BE123C"
        case .emeraldVault: return "#047857"
        case .amberStudio: return "#B45309"
        case .obsidianAaa: return "#18181B"
        }
    }

    public var rimHighlightHex: String {
        switch self {
        case .crimsonClassic: return "#FDA4AF"
        case .emeraldVault: return "#6EE7B7"
        case .amberStudio: return "#FCD34D"
        case .obsidianAaa: return "#E4E4E7"
        }
    }

    public var foxReliefHex: String {
        switch self {
        case .crimsonClassic: return "#FFF1F2"
        case .emeraldVault: return "#ECFDF5"
        case .amberStudio: return "#FEF3C7"
        case .obsidianAaa: return "#FFFFFF"
        }
    }

    public var verifiedHaloHex: String {
        switch self {
        case .crimsonClassic: return "#FDE68A"
        case .emeraldVault: return "#34D399"
        case .amberStudio: return "#FBBF24"
        case .obsidianAaa: return "#FFFFFF"
        }
    }
}

/// Pure-value normalized 2D point (`[0, 1]` unit square centered at `(0.5, 0.5)`) for cross-platform parity.
public struct NormalizedSealPoint: Equatable, Hashable, Sendable {
    public let x: Double
    public let y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

/// Deterministic scalloped molten-wax contour and geometric Selfware Fox relief head shared with Android & Web.
public enum FoxWaxSealGeometry {
    public static let scallopLobes: Int = 12
    public static let contourSampleCount: Int = 96
    public static let innerBrassRingRadiusRatio: Double = 0.72

    /// Generates organic molten wax rim points in normalized `[0, 1]` space centered at `(0.5, 0.5)`.
    public static func waxContourPoints(sampleCount: Int = contourSampleCount) -> [NormalizedSealPoint] {
        let count = max(24, sampleCount)
        let lobes = Double(scallopLobes)
        return (0..<count).map { idx in
            let theta = (Double(idx) / Double(count)) * (2.0 * Double.pi)
            let harmonic = 0.022 * sin(lobes * theta) + 0.018 * cos(5.0 * theta + 0.8)
            let r = 0.445 + harmonic
            return NormalizedSealPoint(
                x: 0.5 + r * cos(theta),
                y: 0.5 + r * sin(theta)
            )
        }
    }

    /// Minimalist geometric Selfware Fox head outer silhouette tucked cleanly inside the brass stamp ring.
    public static let foxHeadOutline: [NormalizedSealPoint] = [
        NormalizedSealPoint(x: 0.50, y: 0.74), // nose tip
        NormalizedSealPoint(x: 0.36, y: 0.58), // left snout cheek
        NormalizedSealPoint(x: 0.29, y: 0.46), // left outer cheek flare
        NormalizedSealPoint(x: 0.31, y: 0.28), // left alert ear tip
        NormalizedSealPoint(x: 0.43, y: 0.38), // left inner ear notch
        NormalizedSealPoint(x: 0.50, y: 0.36), // crown bridge
        NormalizedSealPoint(x: 0.57, y: 0.38), // right inner ear notch
        NormalizedSealPoint(x: 0.69, y: 0.28), // right alert ear tip
        NormalizedSealPoint(x: 0.71, y: 0.46), // right outer cheek flare
        NormalizedSealPoint(x: 0.64, y: 0.58), // right snout cheek
    ]

    /// Left and right faceted inner cheek highlight planes for wax embossing relief.
    public static let foxLeftCheekFacet: [NormalizedSealPoint] = [
        NormalizedSealPoint(x: 0.50, y: 0.70),
        NormalizedSealPoint(x: 0.38, y: 0.56),
        NormalizedSealPoint(x: 0.44, y: 0.49),
    ]

    public static let foxRightCheekFacet: [NormalizedSealPoint] = [
        NormalizedSealPoint(x: 0.50, y: 0.70),
        NormalizedSealPoint(x: 0.62, y: 0.56),
        NormalizedSealPoint(x: 0.56, y: 0.49),
    ]

    public static let foxLeftEye: NormalizedSealPoint = NormalizedSealPoint(x: 0.42, y: 0.50)
    public static let foxRightEye: NormalizedSealPoint = NormalizedSealPoint(x: 0.58, y: 0.50)
    public static let foxNoseTip: NormalizedSealPoint = NormalizedSealPoint(x: 0.50, y: 0.71)
}

// MARK: - 2. Per-Device Custom Silicon Motion Signatures (Honest Hardware-Mapped)

/// Custom micro-animation signature tailored honestly to each detected Apple silicon / form-factor tier.
public enum IosDeviceMotionSignature: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case neuralOrbitPro = "neural_orbit_pro"
    case compactOledHeartbeat = "compact_oled_heartbeat"
    case bentoPencilGlide = "bento_pencil_glide"
    case balancedSlatePulse = "balanced_slate_pulse"
    case sandboxTelemetryRing = "sandbox_telemetry_ring"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .neuralOrbitPro: return "Neural Orbit · 120 Hz"
        case .compactOledHeartbeat: return "OLED Heartbeat · Saver"
        case .bentoPencilGlide: return "Bento & Pencil Glide"
        case .balancedSlatePulse: return "Slate Pulse · 60 Hz"
        case .sandboxTelemetryRing: return "Sandbox Telemetry Ring"
        }
    }

    public var frameRateCapHz: Int {
        switch self {
        case .neuralOrbitPro, .bentoPencilGlide: return 120
        case .balancedSlatePulse, .sandboxTelemetryRing: return 60
        case .compactOledHeartbeat: return 30
        }
    }

    public var cycleDurationSeconds: Double {
        switch self {
        case .neuralOrbitPro: return 2.8
        case .compactOledHeartbeat: return 4.2
        case .bentoPencilGlide: return 3.2
        case .balancedSlatePulse: return 3.6
        case .sandboxTelemetryRing: return 3.0
        }
    }

    public var prefersLowPowerBudget: Bool {
        self == .compactOledHeartbeat
    }

    /// Maps an honest `IosDeviceHardwareTier` (`sysctlbyname("hw.machine")`) to its custom device micro-animation.
    public static func forHardwareTier(_ tier: IosDeviceHardwareTier) -> IosDeviceMotionSignature {
        switch tier {
        case .iphonePro: return .neuralOrbitPro
        case .iphoneSeBudget: return .compactOledHeartbeat
        case .ipadProPencil: return .bentoPencilGlide
        case .ipad9thGen: return .balancedSlatePulse
        case .simulator: return .sandboxTelemetryRing
        }
    }
}

// MARK: - 3. Animated Selfware Fox Wax Seal Stamp View (`FoxWaxSealStampView`)

/// Tactile, GPU-composited animated Selfware Fox Wax Seal stamp honoring `accessibilityReduceMotion`.
public struct FoxWaxSealStampView: View {
    public let state: FoxWaxSealState
    public let palette: FoxWaxSealPalette
    public let size: CGFloat
    public let onStamp: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var stampPressed: Bool = false
    @State private var haloBurst: Bool = false

    public init(
        state: FoxWaxSealState = .idleBreathing,
        palette: FoxWaxSealPalette = .crimsonClassic,
        size: CGFloat = 56,
        onStamp: (() -> Void)? = nil
    ) {
        self.state = state
        self.palette = palette
        self.size = max(44, size)
        self.onStamp = onStamp
    }

    public var body: some View {
        let content = TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: reduceMotion)) { timeline in
            let phase = reduceMotion ? 0.0 : (timeline.date.timeIntervalSinceReferenceDate / 3.6).truncatingRemainder(dividingBy: 1.0)
            Canvas { ctx, canvasSize in
                drawWaxSeal(ctx: &ctx, canvasSize: canvasSize, phase: phase)
            }
            .frame(width: size, height: size)
        }
        .scaleEffect(stampPressed ? 0.91 : (state == .stamping && !reduceMotion ? 1.07 : 1.0))
        .animation(reduceMotion ? nil : .spring(response: 0.28, dampingFraction: 0.58), value: stampPressed)
        .animation(reduceMotion ? nil : .spring(response: 0.30, dampingFraction: 0.62), value: state)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(state.accessibilitySummary)
        .accessibilityIdentifier("selfware_fox_wax_seal_\(state.wireId)")

        if let onStamp {
            Button {
                triggerStampFeedback()
                onStamp()
            } label: {
                content
                    .frame(minWidth: 44, minHeight: 44)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("selfware_fox_wax_seal_btn")
        } else {
            content
        }
    }

    private func triggerStampFeedback() {
        #if os(iOS) && canImport(UIKit)
        let gen = UIImpactFeedbackGenerator(style: .medium)
        gen.impactOccurred()
        #endif
        guard !reduceMotion else { return }
        stampPressed = true
        haloBurst = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.16) {
            stampPressed = false
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.42) {
            haloBurst = false
        }
    }

    private func pt(_ p: NormalizedSealPoint, in s: CGSize, earPerk: Double = 0.0) -> CGPoint {
        let yAdj = (p.y < 0.30) ? (p.y - earPerk) : p.y
        return CGPoint(x: p.x * s.width, y: yAdj * s.height)
    }

    private func drawWaxSeal(ctx: inout GraphicsContext, canvasSize: CGSize, phase: Double) {
        let w = canvasSize.width
        let h = canvasSize.height
        let center = CGPoint(x: w * 0.5, y: h * 0.5)
        let earPerk = reduceMotion ? 0.0 : (state == .sealedVerified || haloBurst ? 0.024 : 0.008 * sin(phase * 2.0 * .pi))

        // 1. Verified / Stamping outer halo ring
        if state == .sealedVerified || state == .stamping || haloBurst {
            let pulse = reduceMotion ? 1.0 : (0.94 + 0.06 * sin(phase * 4.0 * .pi))
            let r = min(w, h) * 0.48 * pulse
            let haloRect = CGRect(x: center.x - r, y: center.y - r, width: r * 2, height: r * 2)
            ctx.stroke(
                Path(ellipseIn: haloRect),
                with: .color(HexColor.parse(palette.verifiedHaloHex, fallback: .steelCobaltFallback).swiftUIColor.opacity(0.68)),
                lineWidth: 2.0
            )
        }

        // 2. Scalloped molten wax disc with radial depth shading
        let contour = FoxWaxSealGeometry.waxContourPoints()
        var waxPath = Path()
        if let first = contour.first {
            waxPath.move(to: pt(first, in: canvasSize))
            for p in contour.dropFirst() {
                waxPath.addLine(to: pt(p, in: canvasSize))
            }
            waxPath.closeSubpath()
        }
        let outerColor = HexColor.parse(palette.waxOuterHex, fallback: .steelCobaltFallback).swiftUIColor
        let innerColor = HexColor.parse(palette.waxInnerHex, fallback: .steelCobaltFallback).swiftUIColor
        ctx.fill(
            waxPath,
            with: .radialGradient(
                Gradient(colors: [innerColor, outerColor]),
                center: CGPoint(x: w * 0.40, y: h * 0.36),
                startRadius: min(w, h) * 0.04,
                endRadius: min(w, h) * 0.50
            )
        )

        // 3. Concentric debossed brass stamp ring + rotating specular sheen
        let ringR = min(w, h) * 0.5 * FoxWaxSealGeometry.innerBrassRingRadiusRatio
        let ringRect = CGRect(x: center.x - ringR, y: center.y - ringR, width: ringR * 2, height: ringR * 2)
        let rimColor = HexColor.parse(palette.rimHighlightHex, fallback: .steelCobaltFallback).swiftUIColor
        ctx.stroke(Path(ellipseIn: ringRect), with: .color(rimColor.opacity(0.55)), lineWidth: max(1.2, w * 0.028))

        if !reduceMotion {
            let gleamAngle = phase * 2.0 * .pi
            let gx = center.x + cos(gleamAngle) * ringR
            let gy = center.y + sin(gleamAngle) * ringR
            let dotR = max(1.8, w * 0.042)
            ctx.fill(
                Path(ellipseIn: CGRect(x: gx - dotR, y: gy - dotR, width: dotR * 2, height: dotR * 2)),
                with: .color(rimColor.opacity(0.85))
            )
        }

        // 4. Stamped geometric Selfware Fox relief head
        var foxPath = Path()
        if let first = FoxWaxSealGeometry.foxHeadOutline.first {
            foxPath.move(to: pt(first, in: canvasSize, earPerk: earPerk))
            for p in FoxWaxSealGeometry.foxHeadOutline.dropFirst() {
                foxPath.addLine(to: pt(p, in: canvasSize, earPerk: earPerk))
            }
            foxPath.closeSubpath()
        }
        let foxColor = HexColor.parse(palette.foxReliefHex, fallback: .steelCobaltFallback).swiftUIColor
        ctx.fill(foxPath, with: .color(foxColor))

        // Embossed cheek bevel planes & crisp eyes/nose cutouts
        for facet in [FoxWaxSealGeometry.foxLeftCheekFacet, FoxWaxSealGeometry.foxRightCheekFacet] {
            var fp = Path()
            if let f0 = facet.first {
                fp.move(to: pt(f0, in: canvasSize))
                for p in facet.dropFirst() { fp.addLine(to: pt(p, in: canvasSize)) }
                fp.closeSubpath()
            }
            ctx.fill(fp, with: .color(outerColor.opacity(0.24)))
        }

        let eyeR = max(1.4, w * 0.028)
        for eye in [FoxWaxSealGeometry.foxLeftEye, FoxWaxSealGeometry.foxRightEye] {
            let ep = pt(eye, in: canvasSize)
            ctx.fill(
                Path(ellipseIn: CGRect(x: ep.x - eyeR, y: ep.y - eyeR, width: eyeR * 2, height: eyeR * 2)),
                with: .color(outerColor)
            )
        }
        let np = pt(FoxWaxSealGeometry.foxNoseTip, in: canvasSize)
        let noseR = max(1.6, w * 0.032)
        ctx.fill(
            Path(ellipseIn: CGRect(x: np.x - noseR, y: np.y - noseR, width: noseR * 2, height: noseR * 2)),
            with: .color(outerColor)
        )
    }
}

// MARK: - 4. Per-Device Silicon Micro-Animation Badge (`DeviceSiliconMotionBadgeView`)

/// Compact custom micro-animation badge tailored honestly to the active iOS hardware tier.
public struct DeviceSiliconMotionBadgeView: View {
    public let hardwareTier: IosDeviceHardwareTier
    public let deviceLabel: String
    public let accentColor: Color
    public let panelColor: Color
    public let textColor: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(
        hardwareTier: IosDeviceHardwareTier,
        deviceLabel: String,
        accentColor: Color,
        panelColor: Color,
        textColor: Color
    ) {
        self.hardwareTier = hardwareTier
        self.deviceLabel = deviceLabel
        self.accentColor = accentColor
        self.panelColor = panelColor
        self.textColor = textColor
    }

    public var signature: IosDeviceMotionSignature {
        IosDeviceMotionSignature.forHardwareTier(hardwareTier)
    }

    public var body: some View {
        HStack(spacing: 8) {
            TimelineView(.animation(minimumInterval: 1.0 / Double(signature.frameRateCapHz == 30 ? 15 : 30), paused: reduceMotion)) { tl in
                let t = reduceMotion ? 0.25 : (tl.date.timeIntervalSinceReferenceDate / signature.cycleDurationSeconds).truncatingRemainder(dividingBy: 1.0)
                Canvas { ctx, s in
                    drawDeviceGlyph(ctx: &ctx, size: s, phase: t)
                }
                .frame(width: 22, height: 22)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(deviceLabel)
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(textColor)
                    .lineLimit(1)
                Text(signature.displayName)
                    .font(.caption2.monospaced())
                    .foregroundStyle(textColor.opacity(0.75))
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(panelColor)
        .clipShape(Capsule())
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(deviceLabel), \(signature.displayName)")
        .accessibilityIdentifier("device_silicon_motion_\(signature.wireId)")
    }

    private func drawDeviceGlyph(ctx: inout GraphicsContext, size: CGSize, phase: Double) {
        let c = CGPoint(x: size.width * 0.5, y: size.height * 0.5)
        let r = min(size.width, size.height) * 0.40
        switch signature {
        case .neuralOrbitPro:
            ctx.stroke(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .color(accentColor.opacity(0.4)), lineWidth: 1.2)
            for k in 0..<2 {
                let a = (phase + Double(k) * 0.5) * 2.0 * .pi
                let px = c.x + cos(a) * r
                let py = c.y + sin(a) * r
                ctx.fill(Path(ellipseIn: CGRect(x: px - 2.4, y: py - 2.4, width: 4.8, height: 4.8)), with: .color(accentColor))
            }
            ctx.fill(Path(ellipseIn: CGRect(x: c.x - 2.5, y: c.y - 2.5, width: 5, height: 5)), with: .color(accentColor))
        case .compactOledHeartbeat:
            let pulse = 0.72 + 0.28 * sin(phase * 2.0 * .pi)
            let pr = r * pulse
            ctx.stroke(Path(ellipseIn: CGRect(x: c.x - pr, y: c.y - pr, width: pr * 2, height: pr * 2)), with: .color(accentColor.opacity(0.55)), lineWidth: 1.2)
            ctx.fill(Path(ellipseIn: CGRect(x: c.x - 2.2, y: c.y - 2.2, width: 4.4, height: 4.4)), with: .color(accentColor))
        case .bentoPencilGlide:
            let split = 0.42 + 0.14 * sin(phase * 2.0 * .pi)
            let w1 = size.width * split - 2
            ctx.fill(Path(roundedRect: CGRect(x: 2, y: 4, width: w1, height: size.height - 8), cornerRadius: 3), with: .color(accentColor.opacity(0.85)))
            ctx.fill(Path(roundedRect: CGRect(x: w1 + 4, y: 4, width: size.width - w1 - 6, height: size.height - 8), cornerRadius: 3), with: .color(accentColor.opacity(0.45)))
        case .balancedSlatePulse:
            let inset = 3.0 + 1.2 * sin(phase * 2.0 * .pi)
            ctx.stroke(Path(roundedRect: CGRect(x: inset, y: inset, width: size.width - inset * 2, height: size.height - inset * 2), cornerRadius: 4), with: .color(accentColor), lineWidth: 1.5)
        case .sandboxTelemetryRing:
            ctx.stroke(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .color(accentColor.opacity(0.75)), style: StrokeStyle(lineWidth: 1.4, dash: [3, 2]))
        }
    }
}
