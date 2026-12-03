import SelfwareCoreBridge
import SwiftUI

/// Workshop Obsidian + Amber Signal + Honest Status palette shared across the iOS Substrate UI.
public enum SelfwarePalette {
    public static let canvas = Color(red: 0.039, green: 0.047, blue: 0.055)       // #0a0c0e
    public static let panel = Color(red: 0.063, green: 0.078, blue: 0.094)        // #101418
    public static let panelAlt = Color(red: 0.082, green: 0.102, blue: 0.122)     // #151a1f
    public static let hairline = Color(red: 0.129, green: 0.157, blue: 0.188)     // #212830

    public static let textPrimary = Color(red: 0.941, green: 0.957, blue: 0.973)  // #f0f4f8
    public static let textSecondary = Color(red: 0.624, green: 0.690, blue: 0.753)// #9fb0c0
    public static let textMuted = Color(red: 0.431, green: 0.498, blue: 0.569)    // #6e7f91

    public static let phiAmber = Color(red: 0.878, green: 0.478, blue: 0.141)     // #e07a24
    public static let phiGold = Color(red: 0.961, green: 0.620, blue: 0.043)      // #f59e0b

    public static let statusVerified = Color(red: 0.247, green: 0.725, blue: 0.314) // #3fb950
    public static let statusPartial = Color(red: 0.824, green: 0.600, blue: 0.133)  // #d29922
    public static let statusBlocked = Color(red: 0.973, green: 0.318, blue: 0.286)  // #f85149
    public static let statusInfo = Color(red: 0.345, green: 0.651, blue: 1.000)     // #58a6ff
}

public extension HexColor {
    /// Converts a safely parsed `HexColor` into a native SwiftUI `Color`.
    var swiftUIColor: Color {
        Color(red: red, green: green, blue: blue)
    }
}

public extension Color {
    /// Safe `#RRGGBB` parser falling back to Selfware Amber (`#E07A24`) on invalid input.
    static func fromHexOrAmber(_ hex: String?) -> Color {
        HexColor.parse(hex).swiftUIColor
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
    }

    private let label: String
    private let level: Level

    public init(_ label: String, level: Level) {
        self.label = label
        self.level = level
    }

    public var body: some View {
        Text(label)
            .font(.caption.monospaced().weight(.semibold))
            .foregroundStyle(level.foreground)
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
