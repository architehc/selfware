import SelfwareCoreBridge
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
#if canImport(AppKit)
import AppKit
#endif

/// Architectural Light + Dark ("Less Phi") adaptive palette shared across the iOS & macOS Substrate UI.
///
/// - Surfaces: Crisp Paper (`#F8F9FA` / `#FFFFFF`) in light mode; Studio Carbon (`#0A0C0F` / `#111418` / `#161B22`) in dark mode.
/// - Chrome accent: Cool Steel-Cobalt (`#3B82F6` light / `#60A5FA` dark).
/// - Semantic verified receipts: Emerald (`#059669` light-text / `#10B981` light-ring / `#34D399` dark).
/// - Semantic error/skeptical: Muted Rose (`#E11D48` light / `#FB7185` dark).
/// - Warm fox fur tones remain strictly scoped to `PhiMascotView`.
public enum SelfwarePalette {
    // MARK: - Canonical Light & Dark Hex Tokens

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

    /// Dark ink (`#0F172A`) for high-contrast text on bright accent fills.
    public static let inkOnLightFill = Color(red: 0.059, green: 0.090, blue: 0.165)

    /// Deprecated warm-amber tokens kept only for source compatibility; UI chrome uses `chromeAccent`.
    @available(*, deprecated, renamed: "chromeAccent")
    public static let phiAmber = Color(red: 0.878, green: 0.478, blue: 0.141)
    @available(*, deprecated, renamed: "chromeAccent")
    public static let phiGold = Color(red: 0.961, green: 0.620, blue: 0.043)

    /// Builds a trait-reactive dynamic SwiftUI `Color` across iOS (`UIColor`) and macOS (`NSColor`).
    public static func adaptive(light: HexColor, dark: HexColor) -> Color {
        #if canImport(UIKit)
        return Color(
            UIColor { traits in
                let chosen = traits.userInterfaceStyle == .dark ? dark : light
                return UIColor(red: chosen.red, green: chosen.green, blue: chosen.blue, alpha: 1.0)
            }
        )
        #elseif canImport(AppKit)
        return Color(
            NSColor(name: nil) { appearance in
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
    @available(*, deprecated, renamed: "fromHexOrCobalt")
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
    public enum Level {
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

    private let label: String
    private let level: Level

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
