import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - Canonical Palette (`src/evolve/web/phi/phi_fox.js`)

/// Canonical color palette for Phi (Φ) the Fox, ported verbatim from `src/evolve/web/phi/phi_fox.js`.
public enum PhiPalette {
    public static let furHex = "#D4A373"
    public static let furHighlightHex = "#E0B68C"
    public static let tailHex = "#B87333"
    public static let tailHighlightHex = "#C98545"
    public static let creamHex = "#FFF2DF"
    public static let inkHex = "#241B16"
    public static let sageHex = "#8F9779"
    public static let shadeHex = "#B98A5E"
    public static let sparkHex = "#E8C468"
    public static let mouthCavityHex = "#5A2E22"
    public static let mouthTongueHex = "#C97B6B"

    public static let fur = HexColor.parse(furHex).swiftUIColor
    public static let furHighlight = HexColor.parse(furHighlightHex).swiftUIColor
    public static let tail = HexColor.parse(tailHex).swiftUIColor
    public static let tailHighlight = HexColor.parse(tailHighlightHex).swiftUIColor
    public static let cream = HexColor.parse(creamHex).swiftUIColor
    public static let ink = HexColor.parse(inkHex).swiftUIColor
    public static let sage = HexColor.parse(sageHex).swiftUIColor
    public static let shade = HexColor.parse(shadeHex).swiftUIColor
    public static let spark = HexColor.parse(sparkHex).swiftUIColor
    public static let mouthCavity = HexColor.parse(mouthCavityHex).swiftUIColor
    public static let mouthTongue = HexColor.parse(mouthTongueHex).swiftUIColor
}

// MARK: - Lifelike Architectural Fox Illustration Palette (Strict Mascot Scope)

/// Shaded architectural copper, warm cream, deep recessed ear, and iris/sclera tokens used strictly
/// inside `PhiMascotView` artwork while keeping UI chrome restrained in Steel-Cobalt / Slate / Emerald.
public enum PhiIllustrationPalette {
    public static let copperHighlightHex = "#D99B66"
    public static let copperMidHex = "#C8834B"
    public static let copperShadowHex = "#9E5B2D"
    public static let umberOutlineHex = "#743F1D"
    public static let creamLightHex = "#FAF0E4"
    public static let creamShadowHex = "#E7D5BE"
    public static let innerEarDeepHex = "#522B18"
    public static let innerEarMidHex = "#8C522E"
    public static let scleraHex = "#FCF8F2"
    public static let irisWarmHex = "#B87038"
    public static let irisSlateHex = "#52647A"
    public static let irisRimHex = "#241B16"
    public static let pupilInkHex = "#1A1412"
    public static let cheekBlushHex = "#D9826C"
    public static let darkRimHex = "#FFF6EA"

    public static let copperHighlight = HexColor.parse(copperHighlightHex).swiftUIColor
    public static let copperMid = HexColor.parse(copperMidHex).swiftUIColor
    public static let copperShadow = HexColor.parse(copperShadowHex).swiftUIColor
    public static let umberOutline = HexColor.parse(umberOutlineHex).swiftUIColor
    public static let creamLight = HexColor.parse(creamLightHex).swiftUIColor
    public static let creamShadow = HexColor.parse(creamShadowHex).swiftUIColor
    public static let innerEarDeep = HexColor.parse(innerEarDeepHex).swiftUIColor
    public static let innerEarMid = HexColor.parse(innerEarMidHex).swiftUIColor
    public static let sclera = HexColor.parse(scleraHex).swiftUIColor
    public static let irisWarm = HexColor.parse(irisWarmHex).swiftUIColor
    public static let irisSlate = HexColor.parse(irisSlateHex).swiftUIColor
    public static let irisRim = HexColor.parse(irisRimHex).swiftUIColor
    public static let pupilInk = HexColor.parse(pupilInkHex).swiftUIColor
    public static let cheekBlush = HexColor.parse(cheekBlushHex).swiftUIColor
    public static let darkRim = HexColor.parse(darkRimHex).swiftUIColor

    /// Surface-aware contour rim separating warm cream & copper fur cleanly on both Studio Carbon and Crisp Paper.
    public static func rimStroke(for colorScheme: ColorScheme) -> Color {
        colorScheme == .dark ? darkRim.opacity(0.24) : umberOutline.opacity(0.42)
    }
}

// MARK: - Canonical 12 Moods & Expression Vocabulary (`src/evolve/web/phi/phi_expression.js`)

/// Head-space visual accessories drawn around Phi for specific moods.
public enum PhiAccessory: String, CaseIterable, Codable, Sendable, Equatable {
    case thoughts
    case sprout
    case reticle
    case glyph
    case speedlines
    case shield
    case sparkles
    case zs
}

/// Complete facial & posture expression parameters ported verbatim from `phi_expression.js`.
public struct PhiExpressionSpec: Equatable, Sendable {
    public let label: String
    public let statusText: String
    public let accentHex: String
    public let browAngle: Double
    public let browLift: Double
    public let browAsymmetry: Double
    public let eyeOpen: Double
    public let eyeArc: Double
    public let pupilScale: Double
    public let earTilt: Double
    public let smile: Double
    public let tailEnergy: Double
    public let accessory: PhiAccessory?

    public init(
        label: String,
        statusText: String,
        accentHex: String,
        browAngle: Double,
        browLift: Double,
        browAsymmetry: Double,
        eyeOpen: Double,
        eyeArc: Double,
        pupilScale: Double,
        earTilt: Double,
        smile: Double,
        tailEnergy: Double,
        accessory: PhiAccessory?
    ) {
        self.label = label
        self.statusText = statusText
        self.accentHex = accentHex
        self.browAngle = browAngle
        self.browLift = browLift
        self.browAsymmetry = browAsymmetry
        self.eyeOpen = eyeOpen
        self.eyeArc = eyeArc
        self.pupilScale = pupilScale
        self.earTilt = earTilt
        self.smile = smile
        self.tailEnergy = tailEnergy
        self.accessory = accessory
    }

    public var accentColor: Color {
        HexColor.parse(accentHex).swiftUIColor
    }
}

/// Selfware's 12 canonical moods for Phi the Fox.
public enum PhiMood: String, CaseIterable, Codable, Sendable, Equatable {
    case greeting
    case thinking
    case working
    case success
    case error
    case idle
    case curious
    case evolve
    case flow
    case `guard` = "guard"
    case spark
    case sleep

    /// Architectural Light + Dark expression specifications preserving all 12 canonical moods & bounds.
    public var spec: PhiExpressionSpec {
        switch self {
        case .greeting:
            return PhiExpressionSpec(
                label: "Hello",
                statusText: "Phi · Listening",
                accentHex: "#10B981",
                browAngle: -2,
                browLift: 3,
                browAsymmetry: 0,
                eyeOpen: 1.0,
                eyeArc: 0.0,
                pupilScale: 1.12,
                earTilt: 8,
                smile: 0.45,
                tailEnergy: 0.90,
                accessory: nil
            )
        case .thinking:
            return PhiExpressionSpec(
                label: "Thinking",
                statusText: "Phi · Thinking",
                accentHex: "#60A5FA",
                browAngle: 4,
                browLift: 1,
                browAsymmetry: 4.5,
                eyeOpen: 0.76,
                eyeArc: 0.0,
                pupilScale: 0.90,
                earTilt: -8,
                smile: -0.05,
                tailEnergy: 0.55,
                accessory: .thoughts
            )
        case .working:
            return PhiExpressionSpec(
                label: "Working",
                statusText: "Phi · Reading it",
                accentHex: "#3B82F6",
                browAngle: -6,
                browLift: -1,
                browAsymmetry: 1.5,
                eyeOpen: 0.64,
                eyeArc: 0.0,
                pupilScale: 0.88,
                earTilt: -4,
                smile: 0.12,
                tailEnergy: 1.0,
                accessory: nil
            )
        case .success:
            return PhiExpressionSpec(
                label: "Bloom",
                statusText: "Phi · Green for now",
                accentHex: "#10B981",
                browAngle: 0,
                browLift: 3,
                browAsymmetry: 0,
                eyeOpen: 0.25,
                eyeArc: 1.0,
                pupilScale: 1.0,
                earTilt: 6,
                smile: 1.0,
                tailEnergy: 1.3,
                accessory: .sprout
            )
        case .error:
            return PhiExpressionSpec(
                label: "Concerned",
                statusText: "Phi · Concerned",
                accentHex: "#E11D48",
                browAngle: 14,
                browLift: -2,
                browAsymmetry: 5.5,
                eyeOpen: 0.86,
                eyeArc: 0.0,
                pupilScale: 1.08,
                earTilt: -16,
                smile: -0.8,
                tailEnergy: 0.4,
                accessory: nil
            )
        case .idle:
            return PhiExpressionSpec(
                label: "Resting",
                statusText: "Phi · Waiting",
                accentHex: "#64748B",
                browAngle: 0,
                browLift: 1,
                browAsymmetry: 1.5,
                eyeOpen: 0.68,
                eyeArc: 0.0,
                pupilScale: 0.95,
                earTilt: -2,
                smile: 0.25,
                tailEnergy: 0.45,
                accessory: nil
            )
        case .curious:
            return PhiExpressionSpec(
                label: "Inspect",
                statusText: "Phi · Inspecting",
                accentHex: "#3B82F6",
                browAngle: 2,
                browLift: 4,
                browAsymmetry: 5.5,
                eyeOpen: 1.0,
                eyeArc: 0.0,
                pupilScale: 1.25,
                earTilt: 11,
                smile: 0.18,
                tailEnergy: 0.95,
                accessory: .reticle
            )
        case .evolve:
            return PhiExpressionSpec(
                label: "Evolve",
                statusText: "Phi · Reworking",
                accentHex: "#60A5FA",
                browAngle: 0,
                browLift: 3,
                browAsymmetry: 0,
                eyeOpen: 0.78,
                eyeArc: 0.0,
                pupilScale: 1.0,
                earTilt: 4,
                smile: 0.4,
                tailEnergy: 1.4,
                accessory: .glyph
            )
        case .flow:
            return PhiExpressionSpec(
                label: "Flow",
                statusText: "Phi · In flow",
                accentHex: "#3B82F6",
                browAngle: -4,
                browLift: -2,
                browAsymmetry: 0,
                eyeOpen: 0.46,
                eyeArc: 0.0,
                pupilScale: 0.85,
                earTilt: -12,
                smile: 0.25,
                tailEnergy: 1.5,
                accessory: .speedlines
            )
        case .guard:
            return PhiExpressionSpec(
                label: "Guarded",
                statusText: "Phi · Guarding",
                accentHex: "#10B981",
                browAngle: -10,
                browLift: -3,
                browAsymmetry: 0,
                eyeOpen: 0.76,
                eyeArc: 0.0,
                pupilScale: 0.95,
                earTilt: 2,
                smile: 0.0,
                tailEnergy: 0.7,
                accessory: .shield
            )
        case .spark:
            return PhiExpressionSpec(
                label: "Eureka",
                statusText: "Phi · That one held",
                accentHex: "#34D399",
                browAngle: 0,
                browLift: 5,
                browAsymmetry: 0,
                eyeOpen: 0.22,
                eyeArc: 1.0,
                pupilScale: 1.0,
                earTilt: 12,
                smile: 1.0,
                tailEnergy: 1.6,
                accessory: .sparkles
            )
        case .sleep:
            return PhiExpressionSpec(
                label: "Dormant",
                statusText: "Phi · Resting",
                accentHex: "#64748B",
                browAngle: 0,
                browLift: 0,
                browAsymmetry: 0,
                eyeOpen: 0.04,
                eyeArc: 0.0,
                pupilScale: 0.8,
                earTilt: -20,
                smile: 0.2,
                tailEnergy: 0.2,
                accessory: .zs
            )
        }
    }

    /// Maps the Rust-shared 6-state `MascotExpressionState` to its canonical `PhiMood`.
    public static func from(expressionState: MascotExpressionState) -> PhiMood {
        switch expressionState {
        case .idle:
            return .idle
        case .listening:
            return .greeting
        case .thinking:
            return .thinking
        case .activePeripheral:
            return .curious
        case .success:
            return .success
        case .skepticalError:
            return .error
        }
    }

    /// Projects this 12-mood value onto the canonical 6-state `MascotExpressionState`.
    public var expressionState: MascotExpressionState {
        switch self {
        case .idle, .sleep, .guard:
            return .idle
        case .greeting:
            return .listening
        case .thinking, .evolve, .flow:
            return .thinking
        case .curious, .working:
            return .activePeripheral
        case .success, .spark:
            return .success
        case .error:
            return .skepticalError
        }
    }
}

// MARK: - Preston Blair 10-Viseme Mouth Vocabulary (`src/evolve/web/phi/phi_viseme.js` & `phi_rig.js`)

/// All 10 Preston Blair / Disney visemes used for real-time on-device speech lip-sync.
public enum PhiViseme: String, CaseIterable, Codable, Sendable, Equatable {
    case rest
    case mbp
    case fv
    case lTh
    case wq
    case ai
    case e
    case o
    case u
    case etc

    /// Shared 9-parameter mouth topology from `MOUTH_POSES` in `phi_rig.js`.
    public var mouthPose: PhiMouthPose {
        switch self {
        case .rest:
            return PhiMouthPose(halfWidth: 8, cornerY: 103, top: 103, bottom: 103, roundness: 0.65, teeth: 0.0, tongue: 0.0, tongueY: 103, tongueWidth: 4)
        case .mbp:
            return PhiMouthPose(halfWidth: 9, cornerY: 103, top: 103, bottom: 103, roundness: 0.85, teeth: 0.0, tongue: 0.0, tongueY: 103, tongueWidth: 4)
        case .etc:
            return PhiMouthPose(halfWidth: 9, cornerY: 103, top: 102, bottom: 106, roundness: 0.70, teeth: 0.9, tongue: 0.0, tongueY: 105, tongueWidth: 4)
        case .ai:
            return PhiMouthPose(halfWidth: 10, cornerY: 103, top: 100, bottom: 113, roundness: 0.60, teeth: 0.8, tongue: 0.9, tongueY: 110, tongueWidth: 6)
        case .e:
            return PhiMouthPose(halfWidth: 12, cornerY: 103, top: 102, bottom: 107, roundness: 0.85, teeth: 1.0, tongue: 0.3, tongueY: 106, tongueWidth: 6)
        case .o:
            return PhiMouthPose(halfWidth: 6, cornerY: 103, top: 98, bottom: 110, roundness: 0.55, teeth: 0.3, tongue: 0.7, tongueY: 107, tongueWidth: 4)
        case .u:
            return PhiMouthPose(halfWidth: 4, cornerY: 103, top: 100, bottom: 107, roundness: 0.55, teeth: 0.0, tongue: 0.0, tongueY: 105, tongueWidth: 3)
        case .fv:
            return PhiMouthPose(halfWidth: 9, cornerY: 103, top: 102, bottom: 105, roundness: 0.85, teeth: 1.0, tongue: 0.0, tongueY: 104, tongueWidth: 4)
        case .lTh:
            return PhiMouthPose(halfWidth: 9, cornerY: 103, top: 101, bottom: 109, roundness: 0.70, teeth: 0.7, tongue: 1.0, tongueY: 104, tongueWidth: 3)
        case .wq:
            return PhiMouthPose(halfWidth: 4, cornerY: 103, top: 101, bottom: 106, roundness: 0.85, teeth: 0.0, tongue: 0.0, tongueY: 104, tongueWidth: 3)
        }
    }
}

/// Shared continuous mouth topology keeping lips, cavity, teeth, and tongue smooth across transitions.
public struct PhiMouthPose: Equatable, Sendable {
    public var halfWidth: Double
    public var cornerY: Double
    public var top: Double
    public var bottom: Double
    public var roundness: Double
    public var teeth: Double
    public var tongue: Double
    public var tongueY: Double
    public var tongueWidth: Double

    public init(
        halfWidth: Double,
        cornerY: Double,
        top: Double,
        bottom: Double,
        roundness: Double,
        teeth: Double,
        tongue: Double,
        tongueY: Double,
        tongueWidth: Double
    ) {
        self.halfWidth = halfWidth
        self.cornerY = cornerY
        self.top = top
        self.bottom = bottom
        self.roundness = roundness
        self.teeth = teeth
        self.tongue = tongue
        self.tongueY = tongueY
        self.tongueWidth = tongueWidth
    }

    public func scaled(openness: Double) -> PhiMouthPose {
        let clamped = max(0.0, min(1.0, openness))
        return PhiMouthPose(
            halfWidth: halfWidth,
            cornerY: 103.0 + (cornerY - 103.0) * clamped,
            top: 103.0 + (top - 103.0) * clamped,
            bottom: 103.0 + (bottom - 103.0) * clamped,
            roundness: roundness,
            teeth: teeth * clamped,
            tongue: tongue * clamped,
            tongueY: 103.0 + (tongueY - 103.0) * clamped,
            tongueWidth: tongueWidth
        )
    }

    public mutating func interpolate(toward target: PhiMouthPose, factor: Double) {
        halfWidth += (target.halfWidth - halfWidth) * factor
        cornerY += (target.cornerY - cornerY) * factor
        top += (target.top - top) * factor
        bottom += (target.bottom - bottom) * factor
        roundness += (target.roundness - roundness) * factor
        teeth += (target.teeth - teeth) * factor
        tongue += (target.tongue - tongue) * factor
        tongueY += (target.tongueY - tongueY) * factor
        tongueWidth += (target.tongueWidth - tongueWidth) * factor
    }
}

/// Single timed viseme frame produced by `PhiVisemeMapper`.
public struct TimedPhiViseme: Equatable, Sendable {
    public let phoneme: String
    public let viseme: PhiViseme
    public let durationMs: Double

    public init(phoneme: String, viseme: PhiViseme, durationMs: Double) {
        self.phoneme = phoneme
        self.viseme = viseme
        self.durationMs = durationMs
    }
}

/// Maps spoken English words and sentences to smooth Preston Blair viseme sequences.
/// Mirrors `COMMON_LEXICON` and the English digraph/grapheme-to-viseme mapper in `phi_viseme.js`.
public struct PhiVisemeMapper: Sendable {
    /// Explicit lexicon entries matching `COMMON_LEXICON` in `src/evolve/web/phi/phi_viseme.js`.
    public static let commonLexicon: [String: [TimedPhiViseme]] = [
        "selfware": [
            TimedPhiViseme(phoneme: "s", viseme: .etc, durationMs: 60),
            TimedPhiViseme(phoneme: "eh", viseme: .e, durationMs: 90),
            TimedPhiViseme(phoneme: "l", viseme: .lTh, durationMs: 60),
            TimedPhiViseme(phoneme: "f", viseme: .fv, durationMs: 60),
            TimedPhiViseme(phoneme: "w", viseme: .wq, durationMs: 60),
            TimedPhiViseme(phoneme: "eh", viseme: .e, durationMs: 90),
            TimedPhiViseme(phoneme: "r", viseme: .etc, durationMs: 60),
        ],
        "phi": [
            TimedPhiViseme(phoneme: "f", viseme: .fv, durationMs: 80),
            TimedPhiViseme(phoneme: "ay", viseme: .ai, durationMs: 160),
        ],
        "security": [
            TimedPhiViseme(phoneme: "s", viseme: .etc, durationMs: 60),
            TimedPhiViseme(phoneme: "ih", viseme: .e, durationMs: 60),
            TimedPhiViseme(phoneme: "k", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "y", viseme: .e, durationMs: 50),
            TimedPhiViseme(phoneme: "uh", viseme: .u, durationMs: 70),
            TimedPhiViseme(phoneme: "r", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "ih", viseme: .e, durationMs: 60),
            TimedPhiViseme(phoneme: "t", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "iy", viseme: .e, durationMs: 90),
        ],
        "container": [
            TimedPhiViseme(phoneme: "k", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "ah", viseme: .ai, durationMs: 70),
            TimedPhiViseme(phoneme: "n", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "t", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "ey", viseme: .e, durationMs: 90),
            TimedPhiViseme(phoneme: "n", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "er", viseme: .etc, durationMs: 70),
        ],
        "docker": [
            TimedPhiViseme(phoneme: "d", viseme: .etc, durationMs: 60),
            TimedPhiViseme(phoneme: "aa", viseme: .ai, durationMs: 90),
            TimedPhiViseme(phoneme: "k", viseme: .etc, durationMs: 60),
            TimedPhiViseme(phoneme: "er", viseme: .etc, durationMs: 80),
        ],
        "sandbox": [
            TimedPhiViseme(phoneme: "s", viseme: .etc, durationMs: 60),
            TimedPhiViseme(phoneme: "ae", viseme: .ai, durationMs: 90),
            TimedPhiViseme(phoneme: "n", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "d", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "b", viseme: .mbp, durationMs: 60),
            TimedPhiViseme(phoneme: "aa", viseme: .ai, durationMs: 90),
            TimedPhiViseme(phoneme: "k", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "s", viseme: .etc, durationMs: 60),
        ],
        "code": [
            TimedPhiViseme(phoneme: "k", viseme: .etc, durationMs: 60),
            TimedPhiViseme(phoneme: "ow", viseme: .o, durationMs: 120),
            TimedPhiViseme(phoneme: "d", viseme: .etc, durationMs: 60),
        ],
        "fox": [
            TimedPhiViseme(phoneme: "f", viseme: .fv, durationMs: 80),
            TimedPhiViseme(phoneme: "aa", viseme: .ai, durationMs: 110),
            TimedPhiViseme(phoneme: "k", viseme: .etc, durationMs: 50),
            TimedPhiViseme(phoneme: "s", viseme: .etc, durationMs: 70),
        ],
    ]

    public init() {}

    /// Maps a single spoken word (or punctuation/silence) into its ordered Preston Blair visemes.
    public static func visemes(forWord word: String) -> [PhiViseme] {
        timedVisemes(forWord: word).map(\.viseme)
    }

    /// Maps a spoken word into timed viseme frames scaled to `targetDurationMs`.
    public static func timedVisemes(forWord word: String, targetDurationMs: Double = 250.0) -> [TimedPhiViseme] {
        let clampedDuration = max(20.0, targetDurationMs)
        let splitParts = splitCompoundWord(word)
        if splitParts.count > 1 {
            let sliceMs = clampedDuration / Double(splitParts.count)
            return splitParts.flatMap { timedVisemes(forWord: $0, targetDurationMs: sliceMs) }
        }

        let cleanScalars = word.lowercased().unicodeScalars.filter { $0.value >= 97 && $0.value <= 122 }
        let cleanWord = String(String.UnicodeScalarView(cleanScalars))
        guard !cleanWord.isEmpty else {
            return [TimedPhiViseme(phoneme: "sil", viseme: .rest, durationMs: clampedDuration)]
        }

        if let lexiconEntries = commonLexicon[cleanWord] {
            let rawSum = lexiconEntries.reduce(0.0) { $0 + $1.durationMs }
            let ratio = rawSum > 0 ? clampedDuration / rawSum : 1.0
            return lexiconEntries.map {
                TimedPhiViseme(phoneme: $0.phoneme, viseme: $0.viseme, durationMs: $0.durationMs * ratio)
            }
        }

        let chars = Array(cleanWord)
        var raw: [TimedPhiViseme] = []
        var index = 0
        while index < chars.count {
            let c = chars[index]
            let next: Character? = (index + 1 < chars.count) ? chars[index + 1] : nil
            if let next {
                let pair = String([c, next])
                switch pair {
                case "th":
                    raw.append(TimedPhiViseme(phoneme: "th", viseme: .lTh, durationMs: 65))
                    index += 2
                    continue
                case "sh", "ch":
                    raw.append(TimedPhiViseme(phoneme: "sh", viseme: .etc, durationMs: 60))
                    index += 2
                    continue
                case "ph":
                    raw.append(TimedPhiViseme(phoneme: "f", viseme: .fv, durationMs: 65))
                    index += 2
                    continue
                case "wh":
                    raw.append(TimedPhiViseme(phoneme: "w", viseme: .wq, durationMs: 65))
                    index += 2
                    continue
                case "ee", "ea":
                    raw.append(TimedPhiViseme(phoneme: "iy", viseme: .e, durationMs: 90))
                    index += 2
                    continue
                case "oo":
                    raw.append(TimedPhiViseme(phoneme: "uw", viseme: .u, durationMs: 90))
                    index += 2
                    continue
                case "ou", "ow":
                    raw.append(TimedPhiViseme(phoneme: "aw", viseme: .ai, durationMs: 90))
                    index += 2
                    continue
                case "ai", "ay":
                    raw.append(TimedPhiViseme(phoneme: "ey", viseme: .ai, durationMs: 90))
                    index += 2
                    continue
                default:
                    break
                }
            }

            switch c {
            case "b", "m", "p":
                raw.append(TimedPhiViseme(phoneme: String(c), viseme: .mbp, durationMs: 55))
            case "f", "v":
                raw.append(TimedPhiViseme(phoneme: String(c), viseme: .fv, durationMs: 60))
            case "l":
                raw.append(TimedPhiViseme(phoneme: "l", viseme: .lTh, durationMs: 60))
            case "w", "q":
                raw.append(TimedPhiViseme(phoneme: String(c), viseme: .wq, durationMs: 60))
            case "a":
                raw.append(TimedPhiViseme(phoneme: "ae", viseme: .ai, durationMs: 85))
            case "e":
                raw.append(TimedPhiViseme(phoneme: "eh", viseme: .e, durationMs: 80))
            case "i":
                raw.append(TimedPhiViseme(phoneme: "ih", viseme: .e, durationMs: 80))
            case "o":
                raw.append(TimedPhiViseme(phoneme: "ow", viseme: .o, durationMs: 85))
            case "u":
                raw.append(TimedPhiViseme(phoneme: "uh", viseme: .u, durationMs: 80))
            default:
                raw.append(TimedPhiViseme(phoneme: String(c), viseme: .etc, durationMs: 50))
            }
            index += 1
        }

        let totalRaw = max(1.0, raw.reduce(0.0) { $0 + $1.durationMs })
        let factor = clampedDuration / totalRaw
        return raw.map {
            TimedPhiViseme(phoneme: $0.phoneme, viseme: $0.viseme, durationMs: $0.durationMs * factor)
        }
    }

    /// Returns the most visually salient viseme for a word (or `.rest` for silence/empty input).
    public static func dominantViseme(forWord word: String) -> PhiViseme {
        let sequence = visemes(forWord: word)
        guard !sequence.isEmpty else { return .rest }
        let vowelPriority: Set<PhiViseme> = [.ai, .o, .e, .u]
        if let firstVowel = sequence.first(where: { vowelPriority.contains($0) }) {
            return firstVowel
        }
        return sequence.first ?? .rest
    }

    /// Maps an entire spoken sentence into timed visemes interspersed with brief rest pauses.
    public static func sentenceToVisemes(_ text: String, wordsPerMinute: Double = 155.0) -> [TimedPhiViseme] {
        let safeWpm = max(40.0, min(400.0, wordsPerMinute))
        let wordDurationMs = 60_000.0 / safeWpm
        let words = text.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard !words.isEmpty else {
            return [TimedPhiViseme(phoneme: "sil", viseme: .rest, durationMs: wordDurationMs * 0.25)]
        }
        var output: [TimedPhiViseme] = []
        for word in words {
            output.append(contentsOf: timedVisemes(forWord: word, targetDurationMs: wordDurationMs * 0.85))
            output.append(TimedPhiViseme(phoneme: "sil", viseme: .rest, durationMs: wordDurationMs * 0.15))
        }
        return output
    }

    private static func splitCompoundWord(_ word: String) -> [String] {
        // Split snake_case, kebab-case, whitespace, and camelCase boundaries like `phi_viseme.js`.
        var spaced = ""
        var previous: Character?
        for ch in word {
            if let prev = previous, prev.isLowercase, ch.isUppercase {
                spaced.append(" ")
            }
            if ch == "_" || ch == "-" || ch.isWhitespace {
                spaced.append(" ")
            } else {
                spaced.append(ch)
            }
            previous = ch
        }
        return spaced.split(separator: " ").map(String.init).filter { !$0.isEmpty }
    }
}

// MARK: - Exact Parametric Geometry (`src/evolve/web/phi/phi_fox.js`)

/// Sample point along Phi's golden-spiral tail centerline with unit normal and ribbon half-width.
public struct PhiTailSample: Equatable, Sendable {
    public let x: Double
    public let y: Double
    public let nx: Double
    public let ny: Double
    public let width: Double
    public let radius: Double
    public let theta: Double

    public init(x: Double, y: Double, nx: Double, ny: Double, width: Double, radius: Double, theta: Double) {
        self.x = x
        self.y = y
        self.nx = nx
        self.ny = ny
        self.width = width
        self.radius = radius
        self.theta = theta
    }
}

/// Exact parametric equations for Phi the Fox, matching `src/evolve/web/phi/phi_fox.js` verbatim.
public struct PhiParametricGeometry: Sendable {
    /// Golden ratio φ = (1 + √5) / 2.
    public static let PHI: Double = (1.0 + sqrt(5.0)) / 2.0
    public static let phi: Double = PHI

    // Mascot units -> canonical 200x200 viewBox transform.
    public static let originX: Double = 100.0
    public static let originY: Double = 110.0
    public static let scale: Double = 76.0

    // Canonical posture parameter ranges from `RANGE` in `phi_fox.js`.
    public static let earsMin: Double = 0.62
    public static let earsMax: Double = 1.04
    public static let earsRest: Double = 0.82

    public static let curlMin: Double = 0.78
    public static let curlMax: Double = 1.18
    public static let curlRest: Double = 1.0

    public static let softnessMin: Double = 2.0
    public static let softnessMax: Double = 3.2
    public static let softnessRest: Double = 2.4

    // Canonical anchor coordinates.
    public static let TAIL_PIVOT_MASCOT = CGPoint(x: 0.22, y: 0.58)
    public static let TAIL_PIVOT = toScreen(x: 0.22, y: 0.58)
    public static let EYE_LEFT = toScreen(x: -0.22, y: -0.435)
    public static let EYE_RIGHT = toScreen(x: 0.22, y: -0.435)
    public static let MOUTH_CENTRE = toScreen(x: 0.0, y: 0.028)
    public static let NECK = toScreen(x: 0.0, y: 0.09)

    /// Converts mascot-unit coordinates into the canonical `200x200` viewBox coordinate space.
    public static func toScreen(x: Double, y: Double) -> CGPoint {
        CGPoint(x: originX + x * scale, y: originY + y * scale)
    }

    public static func toScreen(_ point: CGPoint) -> CGPoint {
        CGPoint(x: originX + point.x * scale, y: originY + point.y * scale)
    }

    /// Signed fractional power: `sign(x) * |x|^p`.
    public static func signedPow(_ x: Double, _ p: Double) -> Double {
        if x == 0.0 { return 0.0 }
        return (x > 0.0 ? 1.0 : -1.0) * pow(abs(x), p)
    }

    /// 1. Superellipse seated body: `0.455 * signedPow(cos(t), 2/n)`, `0.55 + 0.52 * signedPow(sin(t), 2/n)`.
    public static func bodyPoint(t: Double, softness: Double = softnessRest) -> CGPoint {
        let exponent = 2.0 / softness
        let x = 0.455 * signedPow(cos(t), exponent)
        let y = 0.55 + 0.52 * signedPow(sin(t), exponent)
        return CGPoint(x: x, y: y)
    }

    /// 2. Tapered oval head with two exactly mirrored Gaussian ear peaks about `x = 0`.
    /// Replacing `t` with `pi - t` negates `x` and preserves `y` identically for all `ears`.
    public static func headPoint(t: Double, ears: Double = earsRest) -> CGPoint {
        let c = cos(t)
        let s = sin(t)
        let dPos = c - 0.68
        let dNeg = c + 0.68
        let peaks = exp(-(dPos * dPos) / 0.025) + exp(-(dNeg * dNeg) / 0.025)
        let x = 0.66 * c * (1.0 + 0.32 * s)
        let y = -0.40 - 0.52 * s - ears * max(s, 0.0) * peaks
        return CGPoint(x: x, y: y)
    }

    /// 3. Inward golden spiral tail: every quarter turn reduces centerline radius by exactly `PHI`.
    public static func tailSample(u: Double, curl: Double = curlRest) -> PhiTailSample {
        let omega = 5.2 * curl
        let theta = 2.1 - omega * u
        let radius = 0.98 * pow(PHI, -2.0 * omega * u / Double.pi)
        let growth = 2.0 * omega * log(PHI) / Double.pi
        let x = 0.75 + radius * cos(theta)
        let y = 0.13 + radius * sin(theta)
        let dx = radius * (-growth * cos(theta) + omega * sin(theta))
        let dy = radius * (-growth * sin(theta) - omega * cos(theta))
        let rawLength = hypot(dx, dy)
        let length = rawLength > 0.0 ? rawLength : 1.0
        let sinTerm = max(0.0, sin(Double.pi * u))
        let width = 0.018 + 0.205 * pow(sinTerm, 0.7)
        return PhiTailSample(
            x: x,
            y: y,
            nx: -dy / length,
            ny: dx / length,
            width: width,
            radius: radius,
            theta: theta
        )
    }

    // MARK: - SwiftUI Vector Paths (in 200x200 screen space)

    public static func bodyPath(softness: Double = softnessRest, steps: Int = 120) -> Path {
        polygonPath(count: steps, closed: true) { i in
            let t = (Double(i) / Double(steps)) * (Double.pi * 2.0)
            return toScreen(bodyPoint(t: t, softness: softness))
        }
    }

    public static func headPath(ears: Double = earsRest, steps: Int = 200) -> Path {
        polygonPath(count: steps, closed: true) { i in
            let t = (Double(i) / Double(steps)) * (Double.pi * 2.0)
            return toScreen(headPoint(t: t, ears: ears))
        }
    }

    public static func tailRibbonPath(
        curl: Double = curlRest,
        start: Double = 0.0,
        end: Double = 1.0,
        steps: Int = 100
    ) -> Path {
        var samples: [PhiTailSample] = []
        samples.reserveCapacity(steps + 1)
        for i in 0...steps {
            let u = start + (end - start) * Double(i) / Double(steps)
            samples.append(tailSample(u: u, curl: curl))
        }
        var path = Path()
        guard let first = samples.first else { return path }
        path.move(to: toScreen(x: first.x + first.nx * first.width, y: first.y + first.ny * first.width))
        for p in samples.dropFirst() {
            path.addLine(to: toScreen(x: p.x + p.nx * p.width, y: p.y + p.ny * p.width))
        }
        for p in samples.reversed() {
            path.addLine(to: toScreen(x: p.x - p.nx * p.width, y: p.y - p.ny * p.width))
        }
        path.closeSubpath()
        return path
    }

    /// Inner-ear triangular patch anchored to the live Gaussian ear peak (`phi_fox.js`).
    public static func innerEarPath(ears: Double = earsRest, mirroredLeft: Bool) -> Path {
        let peakY = headPoint(t: acos(0.68), ears: ears).y
        let sign: Double = mirroredLeft ? -1.0 : 1.0
        var path = Path()
        path.move(to: toScreen(x: sign * 0.415, y: peakY + 0.14))
        path.addQuadCurve(
            to: toScreen(x: sign * 0.57, y: -0.69),
            control: toScreen(x: sign * 0.65, y: -0.84)
        )
        path.addQuadCurve(
            to: toScreen(x: sign * 0.415, y: -0.855),
            control: toScreen(x: sign * 0.46, y: -0.73)
        )
        path.closeSubpath()
        return path
    }

    public static let chestPath: Path = {
        var p = Path()
        p.move(to: toScreen(x: 0.0, y: 0.075))
        p.addCurve(
            to: toScreen(x: 0.0, y: 0.885),
            control1: toScreen(x: -0.19, y: 0.265),
            control2: toScreen(x: -0.27, y: 0.565)
        )
        p.addCurve(
            to: toScreen(x: 0.0, y: 0.075),
            control1: toScreen(x: 0.27, y: 0.565),
            control2: toScreen(x: 0.19, y: 0.265)
        )
        p.closeSubpath()
        return p
    }()

    public static let muzzlePath: Path = {
        var p = Path()
        p.move(to: toScreen(x: 0.0, y: 0.109))
        p.addCurve(
            to: toScreen(x: -0.586, y: -0.338),
            control1: toScreen(x: -0.145, y: 0.105),
            control2: toScreen(x: -0.495, y: -0.06)
        )
        p.addCurve(
            to: toScreen(x: 0.0, y: -0.046),
            control1: toScreen(x: -0.445, y: -0.376),
            control2: toScreen(x: -0.255, y: -0.321)
        )
        p.addCurve(
            to: toScreen(x: 0.586, y: -0.338),
            control1: toScreen(x: 0.255, y: -0.321),
            control2: toScreen(x: 0.445, y: -0.376)
        )
        p.addCurve(
            to: toScreen(x: 0.0, y: 0.109),
            control1: toScreen(x: 0.495, y: -0.06),
            control2: toScreen(x: 0.145, y: 0.105)
        )
        p.closeSubpath()
        return p
    }()

    public static let nosePath: Path = {
        var p = Path()
        p.move(to: toScreen(x: -0.048, y: -0.052))
        p.addQuadCurve(to: toScreen(x: 0.048, y: -0.052), control: toScreen(x: 0.0, y: -0.069))
        p.addQuadCurve(to: toScreen(x: 0.0, y: -0.007), control: toScreen(x: 0.042, y: -0.025))
        p.addQuadCurve(to: toScreen(x: -0.048, y: -0.052), control: toScreen(x: -0.042, y: -0.025))
        p.closeSubpath()
        return p
    }()

    public static let haunchPath: Path = {
        var p = Path()
        p.move(to: toScreen(x: -0.225, y: 0.45))
        p.addQuadCurve(to: toScreen(x: -0.215, y: 0.93), control: toScreen(x: -0.2, y: 0.71))
        p.move(to: toScreen(x: 0.225, y: 0.45))
        p.addQuadCurve(to: toScreen(x: 0.215, y: 0.93), control: toScreen(x: 0.2, y: 0.71))
        return p
    }()

    public static let toesPath: Path = {
        var p = Path()
        p.move(to: toScreen(x: -0.24, y: 1.014))
        p.addQuadCurve(to: toScreen(x: -0.11, y: 1.031), control: toScreen(x: -0.18, y: 0.991))
        p.move(to: toScreen(x: 0.11, y: 1.031))
        p.addQuadCurve(to: toScreen(x: 0.24, y: 1.014), control: toScreen(x: 0.18, y: 0.991))
        return p
    }()

    private static func polygonPath(count: Int, closed: Bool, pointAt: (Int) -> CGPoint) -> Path {
        var path = Path()
        guard count > 0 else { return path }
        path.move(to: pointAt(0))
        for i in 1...count {
            path.addLine(to: pointAt(i))
        }
        if closed {
            path.closeSubpath()
        }
        return path
    }
}

// MARK: - Liquid-Substrate Animation Policy & Bounds

/// Deterministic animation policy helpers governing Liquid-Substrate widget materialization,
/// 16-band neural halo rendering, thermal throttling, and Reduce Motion accessibility.
public enum LiquidSubstrateMotion: Sendable {
    public static let maxStaggerDelayMs: Int = 280
    public static let staggerStepMs: Int = 45
    public static let vaultSealShimmerDurationMs: Int = 550
    public static let haloBandCount: Int = 16

    /// Returns `true` when thermal pressure is `.serious` or `.critical` and animations should throttle.
    public static func isThermalThrottled(_ level: MobileThermalLevel) -> Bool {
        level == .serious || level == .critical
    }

    /// Computes capped entrance stagger delay in milliseconds (`0...280 ms`).
    /// Returns `0` immediately when `reduceMotion` or `thermalThrottled` is active.
    public static func staggerDelayMs(
        index: Int,
        reduceMotion: Bool,
        thermalThrottled: Bool = false
    ) -> Int {
        guard !reduceMotion && !thermalThrottled else { return 0 }
        let safeIndex = max(0, index)
        return min(maxStaggerDelayMs, safeIndex * staggerStepMs)
    }

    /// Computes capped entrance stagger delay in seconds (`0.0...0.28 s`).
    public static func staggerDelaySeconds(
        index: Int,
        reduceMotion: Bool,
        thermalThrottled: Bool = false
    ) -> Double {
        Double(staggerDelayMs(index: index, reduceMotion: reduceMotion, thermalThrottled: thermalThrottled)) / 1000.0
    }

    /// Initial vertical translation (`10 pt`, or `0 pt` under Reduce Motion / thermal throttling).
    public static func entranceOffsetY(reduceMotion: Bool, thermalThrottled: Bool = false) -> CGFloat {
        (reduceMotion || thermalThrottled) ? 0.0 : 10.0
    }

    /// Initial entrance scale (`0.95`, or `1.0` under Reduce Motion / thermal throttling).
    public static func entranceInitialScale(reduceMotion: Bool, thermalThrottled: Bool = false) -> CGFloat {
        (reduceMotion || thermalThrottled) ? 1.0 : 0.95
    }

    /// Returns `false` when Reduce Motion or thermal throttling disables orbital particles and halos.
    public static func particlesEnabled(reduceMotion: Bool, thermalThrottled: Bool) -> Bool {
        !(reduceMotion || thermalThrottled)
    }

    /// Clamps and pads/truncates incoming spectrum bands to exactly 16 normalized values (`0.0...1.0`).
    /// Returns 16 zeros when calm mode (`reduceMotion || thermalThrottled`) or idle.
    public static func normalizedHaloBands(
        _ audioBands: [Double],
        audioLevel: Double = 0.0,
        isListening: Bool,
        reduceMotion: Bool,
        thermalThrottled: Bool
    ) -> [Double] {
        guard isListening, particlesEnabled(reduceMotion: reduceMotion, thermalThrottled: thermalThrottled) else {
            return Array(repeating: 0.0, count: haloBandCount)
        }
        let clampedLevel = audioLevel.isFinite ? max(0.0, min(1.0, audioLevel)) : 0.0
        var out = Array(repeating: 0.0, count: haloBandCount)
        if !audioBands.isEmpty {
            for idx in 0..<haloBandCount {
                let raw = idx < audioBands.count ? audioBands[idx] : 0.0
                out[idx] = raw.isFinite ? max(0.0, min(1.0, raw)) : 0.0
            }
            return out
        }
        for idx in 0..<haloBandCount {
            let contour = 0.55 + 0.45 * sin(Double(idx) * 0.785)
            out[idx] = max(0.0, min(1.0, clampedLevel * contour))
        }
        return out
    }

    /// Smooth decode breathing glow intensity (`0.0...1.0`) synced to `streamingTokenCount`.
    public static func decodeGlowIntensity(
        streamingTokenCount: Int,
        isDecoding: Bool,
        reduceMotion: Bool,
        thermalThrottled: Bool
    ) -> Double {
        guard isDecoding || streamingTokenCount > 0 else { return 0.0 }
        guard particlesEnabled(reduceMotion: reduceMotion, thermalThrottled: thermalThrottled) else {
            return 0.35
        }
        let wave = 0.5 + 0.5 * sin(Double(max(0, streamingTokenCount)) * 0.55)
        return max(0.0, min(1.0, 0.32 + 0.48 * wave))
    }
}

// MARK: - 120 Hz Animation State Engine

/// Mutable per-instance animation rig mutated strictly inside `TimelineView` + `Canvas` frames
/// (zero `@Published` churn, 120 Hz ProMotion-friendly, smooth spring & exponential interpolation).
private final class PhiAnimationRig {
    private var lastFrameDate: Date?

    // Interpolated expression channels
    var browAngle: Double
    var browLift: Double
    var browAsymmetry: Double
    var eyeOpen: Double
    var eyeArc: Double
    var pupilScale: Double
    var earTilt: Double
    var smile: Double
    var tailEnergy: Double

    // Interpolated parametric geometry parameters
    var foxEars: Double = PhiParametricGeometry.earsRest
    var foxCurl: Double = PhiParametricGeometry.curlRest
    var foxSoftness: Double = PhiParametricGeometry.softnessRest

    // Cached resampled paths (rebuilt only when geometry parameter moves > 0.004)
    private var cachedEars: Double = -1
    private var cachedCurl: Double = -1
    private var cachedSoftness: Double = -1
    var cachedHeadPath: Path = PhiParametricGeometry.headPath()
    var cachedInnerEarLeft: Path = PhiParametricGeometry.innerEarPath(mirroredLeft: true)
    var cachedInnerEarRight: Path = PhiParametricGeometry.innerEarPath(mirroredLeft: false)
    var cachedTailPath: Path = PhiParametricGeometry.tailRibbonPath()
    var cachedTailTipPath: Path = PhiParametricGeometry.tailRibbonPath(start: 0.70, end: 1.0)
    var cachedBodyPath: Path = PhiParametricGeometry.bodyPath()

    // Continuous motion clocks & springs
    var elapsed: Double = 0.0
    var breathPhase: Double = 0.0
    var tailPhase: Double = 0.0
    var blinkTimer: Double = 0.0
    var blinkInterval: Double = 4.6
    var blinkProgress: Double = 0.0

    // Ear/head micro-twitch spring (semi-implicit Euler matching phi_rig.js)
    var twitchValue: Double = 0.0
    var twitchVelocity: Double = 0.0
    var nextTwitchIn: Double = 4.2

    // Interpolated Preston Blair mouth pose & 16-band neural halo springs
    var mouthPose: PhiMouthPose = PhiViseme.rest.mouthPose
    var activeViseme: PhiViseme = .rest
    var smoothedAudioLevel: Double = 0.0
    var smoothedBands: [Double] = Array(repeating: 0.0, count: LiquidSubstrateMotion.haloBandCount)
    var bandVelocities: [Double] = Array(repeating: 0.0, count: LiquidSubstrateMotion.haloBandCount)
    var auraOpacity: Double = 0.0
    var listeningHaloOpacity: Double = 0.0
    var decodeGlowIntensity: Double = 0.0

    init(initialMood: PhiMood) {
        let s = initialMood.spec
        self.browAngle = s.browAngle
        self.browLift = s.browLift
        self.browAsymmetry = s.browAsymmetry
        self.eyeOpen = s.eyeOpen
        self.eyeArc = s.eyeArc
        self.pupilScale = s.pupilScale
        self.earTilt = s.earTilt
        self.smile = s.smile
        self.tailEnergy = s.tailEnergy
        let initialEarTilt = max(-20.0, min(14.0, s.earTilt))
        self.foxEars = PhiParametricGeometry.earsMin
            + ((initialEarTilt + 20.0) / 34.0) * (PhiParametricGeometry.earsMax - PhiParametricGeometry.earsMin)
        self.foxCurl = max(
            PhiParametricGeometry.curlMin,
            min(PhiParametricGeometry.curlMax, PhiParametricGeometry.curlRest + (s.tailEnergy - 1.0) * 0.10)
        )
        self.foxSoftness = initialMood == .sleep ? 2.75 : PhiParametricGeometry.softnessRest
        rebuildGeometryIfNeeded(force: true)
    }

    func step(
        to date: Date,
        mood: PhiMood,
        viseme: PhiViseme,
        isListening: Bool,
        isSpeaking: Bool,
        audioLevel: Double,
        audioBands: [Double],
        streamingTokenCount: Int,
        reduceMotion: Bool,
        thermalThrottled: Bool
    ) {
        let dt: Double
        if let prev = lastFrameDate {
            dt = max(0.0, min(0.05, date.timeIntervalSince(prev)))
        } else {
            dt = 0.0
        }
        lastFrameDate = date

        let calmMode = reduceMotion || thermalThrottled
        let target = mood.spec
        let poseBlend = calmMode ? 1.0 : (1.0 - exp(-7.5 * dt))
        let mouthBlend = calmMode ? 1.0 : (1.0 - exp(-28.0 * dt))

        // Smooth expression interpolation (never hard-snaps on mood change)
        browAngle += (target.browAngle - browAngle) * poseBlend
        browLift += (target.browLift - browLift) * poseBlend
        browAsymmetry += (target.browAsymmetry - browAsymmetry) * poseBlend
        eyeOpen += (target.eyeOpen - eyeOpen) * poseBlend
        eyeArc += (target.eyeArc - eyeArc) * poseBlend
        pupilScale += (target.pupilScale - pupilScale) * poseBlend
        earTilt += (target.earTilt - earTilt) * poseBlend
        smile += (target.smile - smile) * poseBlend
        tailEnergy += (target.tailEnergy - tailEnergy) * poseBlend

        // Audio / speaking level smoothing
        let clampedAudio = audioLevel.isFinite ? max(0.0, min(1.0, audioLevel)) : 0.0
        let effectiveAudio: Double
        if clampedAudio > 0.01 {
            effectiveAudio = clampedAudio
        } else if isSpeaking && viseme != .rest {
            effectiveAudio = calmMode ? 0.45 : (0.55 + 0.35 * sin(elapsed * 14.0))
        } else if isListening {
            effectiveAudio = calmMode ? 0.25 : (0.18 + 0.10 * sin(elapsed * 4.8))
        } else {
            effectiveAudio = 0.0
        }
        smoothedAudioLevel += (effectiveAudio - smoothedAudioLevel) * (calmMode ? 1.0 : (1.0 - exp(-18.0 * dt)))

        // 16-band neural soundwave halo spring interpolation
        let targetHaloOpacity = isListening ? 1.0 : 0.0
        listeningHaloOpacity += (targetHaloOpacity - listeningHaloOpacity) * poseBlend
        let targetBands = LiquidSubstrateMotion.normalizedHaloBands(
            audioBands,
            audioLevel: effectiveAudio,
            isListening: isListening,
            reduceMotion: reduceMotion,
            thermalThrottled: thermalThrottled
        )
        if calmMode {
            smoothedBands = targetBands
            bandVelocities = Array(repeating: 0.0, count: LiquidSubstrateMotion.haloBandCount)
        } else {
            let slice = min(dt, 1.0 / 60.0)
            for idx in 0..<LiquidSubstrateMotion.haloBandCount {
                let targetVal = targetBands[idx]
                // Crisp damped spring (`stiffness = 240`, `damping = 22`) for organic audio reactivity
                let force = (targetVal - smoothedBands[idx]) * 240.0 - bandVelocities[idx] * 22.0
                bandVelocities[idx] += force * slice
                smoothedBands[idx] = max(0.0, min(1.0, smoothedBands[idx] + bandVelocities[idx] * slice))
                if !smoothedBands[idx].isFinite {
                    smoothedBands[idx] = 0.0
                    bandVelocities[idx] = 0.0
                }
            }
        }

        // Rotating routing / morphing spark ring opacity (.thinking / .evolve / .flow)
        let targetAura = (mood == .thinking || mood == .evolve || mood == .flow) ? 1.0 : 0.0
        auraOpacity += (targetAura - auraOpacity) * poseBlend

        // Breathing decode glow synced to streamingTokenCount
        let isDecoding = (mood == .evolve || mood == .flow || streamingTokenCount > 0)
        let targetDecodeGlow = LiquidSubstrateMotion.decodeGlowIntensity(
            streamingTokenCount: streamingTokenCount,
            isDecoding: isDecoding,
            reduceMotion: reduceMotion,
            thermalThrottled: thermalThrottled
        )
        decodeGlowIntensity += (targetDecodeGlow - decodeGlowIntensity) * (calmMode ? 1.0 : (1.0 - exp(-10.0 * dt)))

        if !calmMode {
            elapsed += dt
            // Thoracic breathing (1.55 rad/s, matching phi_rig.js)
            let breathRate = mood == .sleep ? 0.95 : 1.55
            breathPhase += dt * breathRate

            // Golden-spiral tail sway phase scaled by tailEnergy
            tailPhase += dt * max(0.2, tailEnergy)

            // Natural randomized periodic Gaussian eye blink
            if mood == .sleep {
                blinkProgress = 0.0
            } else {
                blinkTimer += dt
                if blinkTimer >= blinkInterval {
                    blinkTimer = 0.0
                    blinkInterval = Double.random(in: 3.4...6.8)
                }
                let blinkCenter = blinkInterval - 0.35
                let delta = blinkTimer - blinkCenter
                blinkProgress = 0.96 * exp(-(delta * delta) / 0.010)
            }

            // Organic periodic ear/head micro-twitch spring
            if mood != .sleep {
                nextTwitchIn -= dt
                if nextTwitchIn <= 0 {
                    let dir = Bool.random() ? 1.0 : -1.0
                    twitchVelocity += dir * Double.random(in: 7.0...14.0)
                    nextTwitchIn = Double.random(in: 4.0...8.5)
                }
            }
            let slice = min(dt, 1.0 / 60.0)
            twitchVelocity += (-220.0 * twitchValue - 18.0 * twitchVelocity) * slice
            twitchValue += twitchVelocity * slice
            if !twitchValue.isFinite || !twitchVelocity.isFinite {
                twitchValue = 0
                twitchVelocity = 0
            }
        } else {
            blinkProgress = 0.0
            twitchValue = 0.0
            twitchVelocity = 0.0
        }

        // Parametric ear height tracks earTilt + subtle live audioLevel ear-perk while listening
        let earAudioBoost = isListening ? (smoothedAudioLevel * 8.5) : (smoothedAudioLevel * 5.0)
        let reactiveEarTilt = max(-20.0, min(14.0, earTilt + earAudioBoost))
        let targetEars = PhiParametricGeometry.earsMin
            + ((reactiveEarTilt + 20.0) / 34.0) * (PhiParametricGeometry.earsMax - PhiParametricGeometry.earsMin)
        let targetCurl = max(
            PhiParametricGeometry.curlMin,
            min(PhiParametricGeometry.curlMax, PhiParametricGeometry.curlRest + (tailEnergy - 1.0) * 0.10)
        )
        let targetSoftness = mood == .sleep ? 2.75 : PhiParametricGeometry.softnessRest

        foxEars += (targetEars - foxEars) * poseBlend
        foxCurl += (targetCurl - foxCurl) * poseBlend
        foxSoftness += (targetSoftness - foxSoftness) * poseBlend
        rebuildGeometryIfNeeded(force: false)

        // Smooth Preston Blair viseme interpolation
        activeViseme = viseme
        let openness = (viseme == .rest) ? 0.0 : (isSpeaking ? 0.95 : 0.85)
        let targetMouth = viseme.mouthPose.scaled(openness: openness)
        mouthPose.interpolate(toward: targetMouth, factor: mouthBlend)
    }

    private func rebuildGeometryIfNeeded(force: Bool) {
        if force || abs(foxEars - cachedEars) > 0.004 {
            cachedEars = foxEars
            cachedHeadPath = PhiParametricGeometry.headPath(ears: foxEars)
            cachedInnerEarLeft = PhiParametricGeometry.innerEarPath(ears: foxEars, mirroredLeft: true)
            cachedInnerEarRight = PhiParametricGeometry.innerEarPath(ears: foxEars, mirroredLeft: false)
        }
        if force || abs(foxCurl - cachedCurl) > 0.004 {
            cachedCurl = foxCurl
            cachedTailPath = PhiParametricGeometry.tailRibbonPath(curl: foxCurl)
            cachedTailTipPath = PhiParametricGeometry.tailRibbonPath(curl: foxCurl, start: 0.70, end: 1.0)
        }
        if force || abs(foxSoftness - cachedSoftness) > 0.004 {
            cachedSoftness = foxSoftness
            cachedBodyPath = PhiParametricGeometry.bodyPath(softness: foxSoftness)
        }
    }
}

// MARK: - Dual-Scale LOD & Curved Almond Eye Geometry

/// Resolves Hero (`>= 96pt`) vs Compact Orb (`< 96pt`, `~46–52pt`) framing, stroke boost, and eye scale.
public struct PhiMascotLayout: Equatable, Sendable {
    public enum ScaleTier: String, Equatable, Sendable {
        case hero
        case compact
    }

    public let tier: ScaleTier
    public let padFactor: CGFloat
    public let zoom: CGFloat
    public let focalPoint: CGPoint
    public let strokeScale: CGFloat
    public let eyeScale: Double

    /// Radius of the circular compact orb clip boundary in canonical `200x200` viewBox units.
    public var clipRadius: CGFloat {
        100.0 / padFactor
    }

    /// Projects a head-space point (`200x200` coordinates) through the neck tilt rotation,
    /// vertical breath/bob offset, and compact/hero camera transform used by `drawPhi`.
    public func transformHeadPoint(
        _ point: CGPoint,
        headAngleDegrees: Double = 0.0,
        verticalOffset: Double = 0.0
    ) -> CGPoint {
        let neck = PhiParametricGeometry.NECK
        let radians = headAngleDegrees * .pi / 180.0
        let cosA = cos(radians)
        let sinA = sin(radians)
        let dx = Double(point.x - neck.x)
        let dy = Double(point.y - neck.y)
        let rx = Double(neck.x) + dx * cosA - dy * sinA
        let ry = Double(neck.y) + dx * sinA + dy * cosA + verticalOffset
        guard tier == .compact else {
            return CGPoint(x: rx, y: ry)
        }
        return CGPoint(
            x: 100.0 + (CGFloat(rx) - focalPoint.x) * zoom,
            y: 100.0 + (CGFloat(ry) - focalPoint.y) * zoom
        )
    }

    public static func resolve(size: CGSize, style: PhiMascotStyle) -> PhiMascotLayout {
        let minDim = min(size.width, size.height)
        let isCompact = (style == .compact || minDim < 96.0)
        if isCompact {
            return PhiMascotLayout(
                tier: .compact,
                padFactor: 0.84,
                zoom: 1.42,
                focalPoint: CGPoint(x: 100.0, y: 54.0),
                strokeScale: 1.55,
                eyeScale: 1.20
            )
        }
        return PhiMascotLayout(
            tier: .hero,
            padFactor: 0.96,
            zoom: 1.0,
            focalPoint: CGPoint(x: 100.0, y: 100.0),
            strokeScale: 1.0,
            eyeScale: 1.0
        )
    }
}

/// Parametric curved almond eye anatomy replacing flat slit + rectangular eyelid boxes.
public struct PhiMascotEyeGeometry: Equatable, Sendable {
    public let center: CGPoint
    public let isLeft: Bool
    public let eyeOpen: Double
    public let pupilScale: Double
    public let gazeOffset: CGPoint
    public let scaleFactor: Double

    public init(
        center: CGPoint,
        isLeft: Bool,
        eyeOpen: Double,
        pupilScale: Double = 1.0,
        gazeOffset: CGPoint = .zero,
        scaleFactor: Double = 1.0
    ) {
        self.center = center
        self.isLeft = isLeft
        self.eyeOpen = eyeOpen
        self.pupilScale = pupilScale
        self.gazeOffset = gazeOffset
        self.scaleFactor = max(0.5, scaleFactor)
    }

    public var clampedOpen: Double {
        max(0.0, min(1.0, eyeOpen))
    }

    public var apertureWidth: Double {
        16.4 * scaleFactor
    }

    public var apertureHeight: Double {
        max(0.8 * scaleFactor, 12.2 * scaleFactor * clampedOpen)
    }

    public var isClosedOrBlink: Bool {
        clampedOpen <= 0.12
    }

    private var outerSign: Double {
        isLeft ? -1.0 : 1.0
    }

    private var innerCorner: CGPoint {
        CGPoint(
            x: center.x - outerSign * (apertureWidth * 0.5),
            y: center.y + 0.45 * scaleFactor
        )
    }

    private var outerCorner: CGPoint {
        CGPoint(
            x: center.x + outerSign * (apertureWidth * 0.5),
            y: center.y - 0.95 * scaleFactor
        )
    }

    private var upperControl: CGPoint {
        let halfH = apertureHeight * 0.5
        return CGPoint(
            x: center.x + outerSign * (0.55 * scaleFactor),
            y: center.y - halfH * 1.26
        )
    }

    private var lowerControl: CGPoint {
        let halfH = apertureHeight * 0.5
        return CGPoint(
            x: center.x - outerSign * (0.35 * scaleFactor),
            y: center.y + halfH * 1.04
        )
    }

    /// Closed almond eye aperture for clipping sclera, iris, pupil, and catchlights.
    public func almondAperturePath() -> Path {
        var path = Path()
        path.move(to: innerCorner)
        path.addQuadCurve(to: outerCorner, control: upperControl)
        path.addQuadCurve(to: innerCorner, control: lowerControl)
        path.closeSubpath()
        return path
    }

    /// Tapered curved upper-lash contour with subtle outer fox-wing flick.
    public func upperLashPath() -> Path {
        var path = Path()
        path.move(to: innerCorner)
        path.addQuadCurve(to: outerCorner, control: upperControl)
        path.addLine(
            to: CGPoint(
                x: outerCorner.x + outerSign * (1.75 * scaleFactor),
                y: outerCorner.y - 1.15 * scaleFactor
            )
        )
        return path
    }

    /// Subtle lower-lid crease along the bottom edge of the almond aperture.
    public func lowerLidPath() -> Path {
        var path = Path()
        path.move(to: innerCorner)
        path.addQuadCurve(to: outerCorner, control: lowerControl)
        return path
    }

    /// Gentle downward resting lash arc for `.sleep` and blink troughs (zero rectangular box).
    public func restingClosedPath() -> Path {
        var path = Path()
        path.move(to: CGPoint(x: center.x - apertureWidth * 0.42, y: center.y + 0.4 * scaleFactor))
        path.addQuadCurve(
            to: CGPoint(x: center.x + apertureWidth * 0.42, y: center.y + 0.4 * scaleFactor),
            control: CGPoint(x: center.x, y: center.y + 3.1 * scaleFactor)
        )
        return path
    }

    /// Upturned crescent arc for `.success` and `.spark` joy states.
    public func happyCrescentPath() -> Path {
        var path = Path()
        path.move(to: CGPoint(x: center.x - apertureWidth * 0.40, y: center.y + 1.8 * scaleFactor))
        path.addQuadCurve(
            to: CGPoint(x: center.x + apertureWidth * 0.40, y: center.y + 1.8 * scaleFactor),
            control: CGPoint(x: center.x, y: center.y - 4.8 * scaleFactor)
        )
        return path
    }

    public func irisCenter() -> CGPoint {
        CGPoint(
            x: center.x + gazeOffset.x * scaleFactor,
            y: center.y + gazeOffset.y * scaleFactor
        )
    }
}

// MARK: - SwiftUI 120 Hz Interactive Phi Mascot View

/// Presentation presets for `PhiMascotView`.
public enum PhiMascotStyle: String, Sendable, Equatable {
    /// Large centerpiece companion on the Voice Morph Canvas (tapping starts/stops listening).
    case hero
    /// Compact interactive companion for the command dock or Privacy Ledger header.
    case compact

    public var defaultDimension: CGFloat {
        switch self {
        case .hero: return 164
        case .compact: return 50
        }
    }
}

/// Native 120 Hz vector animated mascot view rendering Selfware's canonical Phi (Φ) the Fox
/// with a 16-band audio-reactive neural soundwave halo, rotating routing spark ring, and
/// token-synced breathing decode glow.
public struct PhiMascotView: View {
    public let mood: PhiMood
    public let viseme: PhiViseme
    public let isListening: Bool
    public let isSpeaking: Bool
    public let audioLevel: Double
    public let audioBands: [Double]
    public let streamingTokenCount: Int
    public let reduceMotionOverride: Bool?
    public let thermalThrottled: Bool
    public let style: PhiMascotStyle
    public let customSize: CGFloat?
    public let onTap: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var envReduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @State private var rig: PhiAnimationRig
    @State private var isPressed: Bool = false

    public init(
        mood: PhiMood = .idle,
        viseme: PhiViseme = .rest,
        isListening: Bool = false,
        isSpeaking: Bool = false,
        audioLevel: Double = 0.0,
        audioBands: [Double] = [],
        streamingTokenCount: Int = 0,
        reduceMotion: Bool? = nil,
        thermalThrottled: Bool = false,
        style: PhiMascotStyle = .hero,
        size: CGFloat? = nil,
        onTap: (() -> Void)? = nil
    ) {
        self.mood = mood
        self.viseme = viseme
        self.isListening = isListening
        self.isSpeaking = isSpeaking
        self.audioLevel = audioLevel
        self.audioBands = audioBands
        self.streamingTokenCount = streamingTokenCount
        self.reduceMotionOverride = reduceMotion
        self.thermalThrottled = thermalThrottled
        self.style = style
        self.customSize = size
        self.onTap = onTap
        self._rig = State(initialValue: PhiAnimationRig(initialMood: mood))
    }

    private var effectiveReduceMotion: Bool {
        reduceMotionOverride ?? envReduceMotion
    }

    private var calmMode: Bool {
        effectiveReduceMotion || thermalThrottled
    }

    private var dimension: CGFloat {
        customSize ?? style.defaultDimension
    }

    private var accentColor: Color {
        if isListening {
            return SelfwarePalette.emeraldAccent
        }
        return mood.spec.accentColor
    }

    private var decodeGlowBoost: Double {
        LiquidSubstrateMotion.decodeGlowIntensity(
            streamingTokenCount: streamingTokenCount,
            isDecoding: mood == .evolve || mood == .flow || streamingTokenCount > 0,
            reduceMotion: effectiveReduceMotion,
            thermalThrottled: thermalThrottled
        )
    }

    public var body: some View {
        Group {
            if let onTap {
                Button {
                    if calmMode {
                        onTap()
                    } else {
                        withAnimation(.spring(response: 0.22, dampingFraction: 0.6)) {
                            isPressed = true
                        }
                        onTap()
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.14) {
                            withAnimation(.spring(response: 0.28, dampingFraction: 0.72)) {
                                isPressed = false
                            }
                        }
                    }
                } label: {
                    mascotVisual
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Phi the Fox, \(mood.spec.statusText)")
                .accessibilityHint(isListening ? "Tap to stop listening and route your voice command." : "Tap to speak to Phi strictly on-device.")
            } else {
                mascotVisual
                    .accessibilityLabel("Phi the Fox, \(mood.spec.statusText)")
            }
        }
    }

    private var mascotVisual: some View {
        let isCompactLayout = (style == .compact || dimension < 96.0)
        let baseHaloOpacity: Double = !isCompactLayout
            ? (isListening ? 0.28 : 0.16)
            : (isListening ? 0.34 : 0.16)
        let activeHaloOpacity = min(0.55, baseHaloOpacity + decodeGlowBoost * 0.22)
        let haloScale: CGFloat = calmMode ? 1.12 : CGFloat(1.12 + decodeGlowBoost * 0.08)

        return ZStack {
            // Subtle architectural Steel-Cobalt / Emerald / Slate ambient halo
            Circle()
                .fill(
                    RadialGradient(
                        colors: [
                            accentColor.opacity(activeHaloOpacity),
                            accentColor.opacity(0.0),
                        ],
                        center: .center,
                        startRadius: dimension * 0.12,
                        endRadius: dimension * 0.56
                    )
                )
                .frame(width: dimension * haloScale, height: dimension * haloScale)

            if isCompactLayout {
                Circle()
                    .fill(SelfwarePalette.panelAlt.opacity(0.92))
                    .frame(width: dimension, height: dimension)
                    .overlay(
                        Circle()
                            .strokeBorder(
                                accentColor.opacity(isListening || isSpeaking ? 0.85 : 0.48),
                                lineWidth: isListening ? 2.0 : 1.25
                            )
                    )
            }

            TimelineView(.animation(paused: calmMode)) { timeline in
                Canvas(opaque: false, colorMode: .linear, rendersAsynchronously: false) { context, canvasSize in
                    rig.step(
                        to: timeline.date,
                        mood: mood,
                        viseme: viseme,
                        isListening: isListening,
                        isSpeaking: isSpeaking,
                        audioLevel: audioLevel,
                        audioBands: audioBands,
                        streamingTokenCount: streamingTokenCount,
                        reduceMotion: effectiveReduceMotion,
                        thermalThrottled: thermalThrottled
                    )
                    drawPhi(in: &context, size: canvasSize)
                }
                .frame(width: dimension, height: dimension)
                .clipShape(isCompactLayout ? AnyShape(Circle()) : AnyShape(Rectangle()))
            }
        }
        .scaleEffect(isPressed ? 0.94 : 1.0)
        .shadow(
            color: Color.black.opacity(colorScheme == .dark ? (isCompactLayout ? 0.28 : 0.38) : (isCompactLayout ? 0.10 : 0.14)),
            radius: isCompactLayout ? 5 : 14,
            x: 0,
            y: isCompactLayout ? 2 : 5
        )
    }

    // MARK: - 200x200 Vector Rendering Pipeline (`phi_fox.js` + `phi_rig.js`)

    private func drawPhi(in context: inout GraphicsContext, size: CGSize) {
        let layout = PhiMascotLayout.resolve(size: size, style: style)
        let side = min(size.width, size.height)
        let viewScale = (side * layout.padFactor) / 200.0
        let offsetX = (size.width - 200.0 * viewScale) * 0.5
        let offsetY = (size.height - 200.0 * viewScale) * 0.5

        context.translateBy(x: offsetX, y: offsetY)
        context.scaleBy(x: viewScale, y: viewScale)

        // 0a. 16-band audio-reactive organic radial soundwave halo while listening (kept in unzoomed orb space)
        if isListening || rig.listeningHaloOpacity > 0.02 {
            drawListeningSoundwaveHalo(
                in: &context,
                opacity: max(isListening ? 1.0 : 0.0, rig.listeningHaloOpacity),
                layout: layout
            )
        }

        // 0b. Optional Thinking / Evolve / Flow rotating Steel-Cobalt routing spark ring
        if rig.auraOpacity > 0.02 {
            drawMorphAura(in: &context, opacity: rig.auraOpacity, layout: layout)
        }

        // Apply Dual-Scale LOD camera framing (Hero full fox vs Compact bust/head portrait)
        var foxCtx = context
        if layout.tier == .compact {
            foxCtx.translateBy(x: 100.0, y: 100.0)
            foxCtx.scaleBy(x: layout.zoom, y: layout.zoom)
            foxCtx.translateBy(x: -layout.focalPoint.x, y: -layout.focalPoint.y)
        }

        let furGradient = GraphicsContext.Shading.linearGradient(
            Gradient(stops: [
                .init(color: PhiIllustrationPalette.copperHighlight, location: 0.0),
                .init(color: PhiIllustrationPalette.copperMid, location: 0.52),
                .init(color: PhiIllustrationPalette.copperShadow, location: 0.90),
                .init(color: PhiIllustrationPalette.umberOutline, location: 1.0),
            ]),
            startPoint: CGPoint(x: 52, y: 18),
            endPoint: CGPoint(x: 158, y: 188)
        )
        let headGradient = GraphicsContext.Shading.radialGradient(
            Gradient(stops: [
                .init(color: PhiIllustrationPalette.copperHighlight, location: 0.0),
                .init(color: PhiIllustrationPalette.copperMid, location: 0.62),
                .init(color: PhiIllustrationPalette.copperShadow, location: 1.0),
            ]),
            center: CGPoint(x: 96, y: 62),
            startRadius: 6,
            endRadius: 68
        )
        let tailGradient = GraphicsContext.Shading.linearGradient(
            Gradient(stops: [
                .init(color: PhiIllustrationPalette.copperHighlight, location: 0.0),
                .init(color: PhiIllustrationPalette.copperMid, location: 0.45),
                .init(color: PhiIllustrationPalette.copperShadow, location: 1.0),
            ]),
            startPoint: CGPoint(x: 95, y: 64),
            endPoint: CGPoint(x: 192, y: 175)
        )
        let creamGradient = GraphicsContext.Shading.linearGradient(
            Gradient(stops: [
                .init(color: PhiIllustrationPalette.creamLight, location: 0.0),
                .init(color: PhiIllustrationPalette.creamShadow, location: 1.0),
            ]),
            startPoint: CGPoint(x: 100, y: 80),
            endPoint: CGPoint(x: 100, y: 178)
        )
        let innerEarGradient = GraphicsContext.Shading.linearGradient(
            Gradient(stops: [
                .init(color: PhiIllustrationPalette.innerEarDeep, location: 0.0),
                .init(color: PhiIllustrationPalette.innerEarMid, location: 1.0),
            ]),
            startPoint: CGPoint(x: 100, y: 14),
            endPoint: CGPoint(x: 100, y: 54)
        )
        let rimColor = PhiIllustrationPalette.rimStroke(for: colorScheme)
        let rimWidth: CGFloat = (colorScheme == .dark ? 0.95 : 1.15) * layout.strokeScale

        // 1. Thoracic breathing transform on body group (exact `phi_rig.js` math)
        let breathY = calmMode ? 0.0 : 1.6 * sin(rig.breathPhase)
        let breathScaleX = calmMode ? 1.0 : (1.0 + 0.010 * cos(rig.breathPhase))
        let breathScaleY = calmMode ? 1.0 : (1.0 - 0.007 * cos(rig.breathPhase))

        var bodyCtx = foxCtx
        bodyCtx.translateBy(x: 0, y: breathY)
        bodyCtx.translateBy(x: 100, y: 152)
        bodyCtx.scaleBy(x: breathScaleX, y: breathScaleY)
        bodyCtx.translateBy(x: -100, y: -152)

        // 1a. Golden-spiral tail swaying about TAIL_PIVOT with shaded underside & feathered tip
        let tailSwayDegrees = calmMode
            ? 0.0
            : (4.4 * sin(rig.tailPhase * 1.6 - 0.4) * rig.tailEnergy)
        var tailCtx = bodyCtx
        let pivot = PhiParametricGeometry.TAIL_PIVOT
        tailCtx.translateBy(x: pivot.x, y: pivot.y)
        tailCtx.rotate(by: .degrees(tailSwayDegrees))
        tailCtx.translateBy(x: -pivot.x, y: -pivot.y)
        tailCtx.fill(rig.cachedTailPath, with: tailGradient)
        tailCtx.stroke(
            rig.cachedTailPath,
            with: .color(rimColor),
            style: StrokeStyle(lineWidth: rimWidth * 0.9, lineJoin: .round)
        )
        tailCtx.fill(rig.cachedTailTipPath, with: creamGradient)
        tailCtx.stroke(
            rig.cachedTailTipPath,
            with: .color(rimColor.opacity(colorScheme == .light ? 0.85 : 0.45)),
            style: StrokeStyle(lineWidth: rimWidth * 0.75, lineJoin: .round)
        )

        // 1b. Superellipse seated body + shaded cream chest + neck cast shadow + haunch & toe lines
        bodyCtx.fill(rig.cachedBodyPath, with: furGradient)
        bodyCtx.stroke(
            rig.cachedBodyPath,
            with: .color(rimColor),
            style: StrokeStyle(lineWidth: rimWidth, lineJoin: .round)
        )
        bodyCtx.fill(PhiParametricGeometry.chestPath, with: creamGradient)
        bodyCtx.stroke(
            PhiParametricGeometry.chestPath,
            with: .color(PhiIllustrationPalette.umberOutline.opacity(colorScheme == .light ? 0.25 : 0.18)),
            style: StrokeStyle(lineWidth: 0.75 * layout.strokeScale)
        )
        // Soft neck/chin cast shadow onto upper chest ruff
        let neckShadowRect = CGRect(x: 78, y: 112, width: 44, height: 15)
        bodyCtx.fill(
            Path(ellipseIn: neckShadowRect),
            with: .radialGradient(
                Gradient(colors: [
                    PhiIllustrationPalette.umberOutline.opacity(0.28),
                    PhiIllustrationPalette.umberOutline.opacity(0.0),
                ]),
                center: CGPoint(x: 100, y: 116),
                startRadius: 2,
                endRadius: 24
            )
        )
        bodyCtx.stroke(
            PhiParametricGeometry.haunchPath,
            with: .color(PhiIllustrationPalette.copperShadow.opacity(0.75)),
            style: StrokeStyle(lineWidth: 0.95 * layout.strokeScale, lineCap: .round)
        )
        bodyCtx.stroke(
            PhiParametricGeometry.toesPath,
            with: .color(PhiIllustrationPalette.umberOutline.opacity(0.85)),
            style: StrokeStyle(lineWidth: 0.95 * layout.strokeScale, lineCap: .round)
        )

        // 2. Head group countering the breath a beat late, pivoting around NECK
        let counterBob = calmMode ? 0.0 : (-0.9 * sin(rig.breathPhase - 0.4))
        let headAngle = calmMode ? 0.0 : (rig.twitchValue * 0.35 + (isListening ? sin(rig.elapsed * 2.1) * 2.2 : 0.0))
        let neck = PhiParametricGeometry.NECK

        var headCtx = bodyCtx
        headCtx.translateBy(x: 0, y: counterBob)
        headCtx.translateBy(x: neck.x, y: neck.y)
        headCtx.rotate(by: .degrees(headAngle))
        headCtx.translateBy(x: -neck.x, y: -neck.y)

        // 2a. Tapered oval head with mirrored Gaussian ear peaks + recessed inner ears + ear tufts + muzzle + nose
        headCtx.fill(rig.cachedHeadPath, with: headGradient)
        headCtx.stroke(
            rig.cachedHeadPath,
            with: .color(rimColor),
            style: StrokeStyle(lineWidth: rimWidth, lineJoin: .round)
        )

        // Recessed inner-ear cavities with rim shadow and subtle cream ear tufts
        headCtx.fill(rig.cachedInnerEarLeft, with: innerEarGradient)
        headCtx.fill(rig.cachedInnerEarRight, with: innerEarGradient)
        headCtx.stroke(
            rig.cachedInnerEarLeft,
            with: .color(PhiIllustrationPalette.umberOutline.opacity(0.55)),
            style: StrokeStyle(lineWidth: 0.7 * layout.strokeScale)
        )
        headCtx.stroke(
            rig.cachedInnerEarRight,
            with: .color(PhiIllustrationPalette.umberOutline.opacity(0.55)),
            style: StrokeStyle(lineWidth: 0.7 * layout.strokeScale)
        )
        drawEarTufts(in: &headCtx, layout: layout)

        // Shaded muzzle + cheek-ruff contour
        headCtx.fill(PhiParametricGeometry.muzzlePath, with: creamGradient)
        headCtx.stroke(
            PhiParametricGeometry.muzzlePath,
            with: .color(
                colorScheme == .light
                    ? PhiIllustrationPalette.umberOutline.opacity(0.32)
                    : PhiIllustrationPalette.copperShadow.opacity(0.28)
            ),
            style: StrokeStyle(lineWidth: 0.8 * layout.strokeScale, lineJoin: .round)
        )
        drawNose(in: &headCtx, layout: layout)

        // 2b. Audio level equalizer bars inside both ears (`phi_fox.js` lines 177-186)
        drawEarEqualizer(in: &headCtx, level: rig.smoothedAudioLevel)

        // 2c. Expressive brows
        drawBrows(in: &headCtx, layout: layout)

        // 2d. Lifelike curved almond eyes (sclera, amber-slate iris, gaze-shifted pupil, dual catchlights)
        drawEyes(in: &headCtx, layout: layout)

        // 2e. Philtrum + Preston Blair viseme mouth (or asymmetric Elaine smirk / crooked frown at rest)
        drawMouth(in: &headCtx, layout: layout)

        // 2f. Head-space mood accessory (Cobalt/Emerald/Slate — zero orange chrome)
        if let accessory = mood.spec.accessory {
            drawAccessory(accessory, in: &headCtx, layout: layout)
        }
    }

    private func drawEarTufts(in context: inout GraphicsContext, layout: PhiMascotLayout) {
        var tufts = Path()
        tufts.move(to: CGPoint(x: 68.0, y: 49.0))
        tufts.addQuadCurve(to: CGPoint(x: 61.5, y: 41.5), control: CGPoint(x: 64.0, y: 47.0))
        tufts.move(to: CGPoint(x: 71.0, y: 46.0))
        tufts.addQuadCurve(to: CGPoint(x: 66.0, y: 39.0), control: CGPoint(x: 68.0, y: 43.0))

        tufts.move(to: CGPoint(x: 132.0, y: 49.0))
        tufts.addQuadCurve(to: CGPoint(x: 138.5, y: 41.5), control: CGPoint(x: 136.0, y: 47.0))
        tufts.move(to: CGPoint(x: 129.0, y: 46.0))
        tufts.addQuadCurve(to: CGPoint(x: 134.0, y: 39.0), control: CGPoint(x: 132.0, y: 43.0))

        context.stroke(
            tufts,
            with: .color(PhiIllustrationPalette.creamShadow.opacity(0.68)),
            style: StrokeStyle(lineWidth: 1.0 * layout.strokeScale, lineCap: .round)
        )
    }

    private func drawNose(in context: inout GraphicsContext, layout: PhiMascotLayout) {
        context.fill(PhiParametricGeometry.nosePath, with: .color(PhiPalette.ink))

        // Crisp nose bridge specular pill
        let highlight = Path(roundedRect: CGRect(x: 97.6, y: 106.4, width: 3.4, height: 1.15), cornerRadius: 0.6)
        context.fill(highlight, with: .color(PhiIllustrationPalette.creamLight.opacity(0.42)))

        // Subtle nostril crescents
        var nostrils = Path()
        nostrils.move(to: CGPoint(x: 98.2, y: 108.1))
        nostrils.addQuadCurve(to: CGPoint(x: 99.1, y: 108.5), control: CGPoint(x: 98.5, y: 108.6))
        nostrils.move(to: CGPoint(x: 101.8, y: 108.1))
        nostrils.addQuadCurve(to: CGPoint(x: 100.9, y: 108.5), control: CGPoint(x: 101.5, y: 108.6))
        context.stroke(
            nostrils,
            with: .color(PhiIllustrationPalette.umberOutline.opacity(0.65)),
            style: StrokeStyle(lineWidth: 0.55 * layout.strokeScale, lineCap: .round)
        )
    }

    private func drawListeningSoundwaveHalo(
        in context: inout GraphicsContext,
        opacity: Double,
        layout: PhiMascotLayout
    ) {
        let center = CGPoint(x: 100.0, y: 104.0)
        let emerald = HexColor.parse("#10B981").swiftUIColor
        let cobalt = HexColor.parse("#60A5FA").swiftUIColor

        // Calm static ring when Reduce Motion or thermal throttling is active.
        if calmMode {
            let staticRing = Path(ellipseIn: CGRect(x: center.x - 84, y: center.y - 84, width: 168, height: 168))
            context.stroke(
                staticRing,
                with: .color(emerald.opacity(0.55 * opacity)),
                style: StrokeStyle(lineWidth: layout.tier == .hero ? 2.0 : 3.0)
            )
            return
        }

        // Subtle inner guide ring
        let guideRing = Path(ellipseIn: CGRect(x: center.x - 80, y: center.y - 80, width: 160, height: 160))
        context.stroke(
            guideRing,
            with: .color(emerald.opacity(0.24 * opacity)),
            style: StrokeStyle(lineWidth: 1.0)
        )

        // 16 organic radial soundwave capsules spring-driven from `rig.smoothedBands`
        let count = LiquidSubstrateMotion.haloBandCount
        let baseRadius: Double = 80.5
        let maxExtension: Double = (layout.tier == .hero) ? 16.5 : 13.0
        let barWidth: CGFloat = (layout.tier == .hero) ? 3.2 : 4.2

        for idx in 0..<count {
            let angle = (Double(idx) / Double(count)) * (Double.pi * 2.0) - Double.pi * 0.5
            let bandVal = idx < rig.smoothedBands.count ? rig.smoothedBands[idx] : 0.0
            let idleRipple = 0.08 + 0.05 * sin(rig.elapsed * 3.8 + Double(idx) * 0.65)
            let energy = max(idleRipple, bandVal)
            let innerR = baseRadius
            let outerR = baseRadius + 3.0 + energy * maxExtension

            let startPt = CGPoint(x: center.x + cos(angle) * innerR, y: center.y + sin(angle) * innerR)
            let endPt = CGPoint(x: center.x + cos(angle) * outerR, y: center.y + sin(angle) * outerR)

            var barPath = Path()
            barPath.move(to: startPt)
            barPath.addLine(to: endPt)

            let barColor: Color = energy > 0.62 ? cobalt : (idx.isMultiple(of: 2) ? emerald : cobalt.opacity(0.85))
            context.stroke(
                barPath,
                with: .color(barColor.opacity((0.42 + 0.54 * energy) * opacity)),
                style: StrokeStyle(lineWidth: barWidth, lineCap: .round)
            )
        }
    }

    private func drawMorphAura(
        in context: inout GraphicsContext,
        opacity: Double,
        layout: PhiMascotLayout
    ) {
        let cobalt = SelfwarePalette.chromeAccent
        let slate = HexColor.parse("#94A3B8").swiftUIColor
        let ringColor = (mood == .thinking || mood == .evolve || mood == .flow) ? cobalt : mood.spec.accentColor

        // Calm static dashed ring when Reduce Motion or thermal throttling is active (zero rotating particles).
        if calmMode {
            let calmRing = Path(ellipseIn: CGRect(x: 16, y: 20, width: 168, height: 168))
            context.stroke(
                calmRing,
                with: .color(ringColor.opacity(0.65 * opacity)),
                style: StrokeStyle(lineWidth: 1.6 * layout.strokeScale, lineCap: .round, dash: [8, 5, 20, 5])
            )
            return
        }

        var auraCtx = context
        auraCtx.opacity = opacity * (0.72 + 0.22 * rig.decodeGlowIntensity)
        let rotationSpeed = (mood == .flow) ? 42.0 : 28.0
        let angle = rig.elapsed * rotationSpeed
        auraCtx.translateBy(x: 100, y: 104)
        auraCtx.rotate(by: .degrees(angle))
        auraCtx.translateBy(x: -100, y: -104)

        let innerRing = Path(ellipseIn: CGRect(x: 16, y: 20, width: 168, height: 168))
        auraCtx.stroke(
            innerRing,
            with: .color(ringColor),
            style: StrokeStyle(lineWidth: 1.6, lineCap: .round, dash: [8, 5, 20, 5])
        )

        let outerRing = Path(ellipseIn: CGRect(x: 7, y: 11, width: 186, height: 186))
        auraCtx.stroke(
            outerRing,
            with: .color(slate.opacity(0.55)),
            style: StrokeStyle(lineWidth: 1.1, dash: [20, 8, 4, 8])
        )

        // 3 luminous orbital Steel-Cobalt routing sparks
        for sparkIdx in 0..<3 {
            let sparkAngle = (Double(sparkIdx) / 3.0) * Double.pi * 2.0
            let sx = 100.0 + cos(sparkAngle) * 84.0
            let sy = 104.0 + sin(sparkAngle) * 84.0
            let sparkRadius = 2.4 + 0.8 * rig.decodeGlowIntensity
            let dotRect = CGRect(x: sx - sparkRadius, y: sy - sparkRadius, width: sparkRadius * 2, height: sparkRadius * 2)
            auraCtx.fill(Path(ellipseIn: dotRect), with: .color(ringColor))
        }
    }

    private func drawEarEqualizer(in context: inout GraphicsContext, level: Double) {
        let activeBars = Int(ceil(max(0.0, min(1.0, level)) * 3.0))
        let emerald = HexColor.parse("#34D399").swiftUIColor
        let cobalt = HexColor.parse("#60A5FA").swiftUIColor
        let leftBars: [(CGFloat, CGFloat, Color)] = [
            (57.5, 47, PhiIllustrationPalette.creamLight),
            (58.5, 51, emerald),
            (59.5, 55, cobalt),
        ]
        let rightBars: [(CGFloat, CGFloat, Color)] = [
            (138.9, 47, PhiIllustrationPalette.creamLight),
            (137.9, 51, emerald),
            (136.9, 55, cobalt),
        ]

        for (idx, bar) in leftBars.enumerated() {
            let alpha = (idx < activeBars) ? 0.92 : 0.22
            let rect = CGRect(x: bar.0, y: bar.1, width: 3.6, height: 1.8)
            context.fill(Path(roundedRect: rect, cornerRadius: 0.9), with: .color(bar.2.opacity(alpha)))
        }
        for (idx, bar) in rightBars.enumerated() {
            let alpha = (idx < activeBars) ? 0.92 : 0.22
            let rect = CGRect(x: bar.0, y: bar.1, width: 3.6, height: 1.8)
            context.fill(Path(roundedRect: rect, cornerRadius: 0.9), with: .color(bar.2.opacity(alpha)))
        }
    }

    private func drawBrows(in context: inout GraphicsContext, layout: PhiMascotLayout) {
        let leftEye = PhiParametricGeometry.EYE_LEFT
        let rightEye = PhiParametricGeometry.EYE_RIGHT
        let browLiftScale = layout.tier == .compact ? 1.15 : 1.0
        let strokeStyle = StrokeStyle(lineWidth: 2.0 * layout.strokeScale, lineCap: .round)

        // Left brow
        var leftCtx = context
        leftCtx.translateBy(x: 0, y: -rig.browLift * browLiftScale)
        leftCtx.translateBy(x: leftEye.x, y: leftEye.y - 10.2)
        leftCtx.rotate(by: .degrees(-rig.browAngle))
        leftCtx.translateBy(x: -leftEye.x, y: -(leftEye.y - 10.2))
        var leftBrow = Path()
        leftBrow.move(to: CGPoint(x: leftEye.x - 8.2, y: leftEye.y - 9.6))
        leftBrow.addQuadCurve(
            to: CGPoint(x: leftEye.x + 8.2, y: leftEye.y - 9.6),
            control: CGPoint(x: leftEye.x, y: leftEye.y - 13.6)
        )
        leftCtx.stroke(leftBrow, with: .color(PhiPalette.ink), style: strokeStyle)

        // Right brow (includes expressive Elaine-style asymmetry lift)
        var rightCtx = context
        rightCtx.translateBy(x: 0, y: (-rig.browLift - rig.browAsymmetry) * browLiftScale)
        rightCtx.translateBy(x: rightEye.x, y: rightEye.y - 10.2)
        rightCtx.rotate(by: .degrees(rig.browAngle))
        rightCtx.translateBy(x: -rightEye.x, y: -(rightEye.y - 10.2))
        var rightBrow = Path()
        rightBrow.move(to: CGPoint(x: rightEye.x - 8.2, y: rightEye.y - 9.6))
        rightBrow.addQuadCurve(
            to: CGPoint(x: rightEye.x + 8.2, y: rightEye.y - 9.6),
            control: CGPoint(x: rightEye.x, y: rightEye.y - 13.6)
        )
        rightCtx.stroke(rightBrow, with: .color(PhiPalette.ink), style: strokeStyle)
    }

    private func drawEyes(in context: inout GraphicsContext, layout: PhiMascotLayout) {
        let leftCenter = PhiParametricGeometry.EYE_LEFT
        let rightCenter = PhiParametricGeometry.EYE_RIGHT
        let blinkFactor = 1.0 - max(0.0, min(1.0, rig.blinkProgress))
        let effectiveOpen = max(0.0, min(1.0, rig.eyeOpen * blinkFactor))
        let gazeOffset = resolvedGazeOffset()

        let leftGeo = PhiMascotEyeGeometry(
            center: leftCenter,
            isLeft: true,
            eyeOpen: effectiveOpen,
            pupilScale: rig.pupilScale,
            gazeOffset: gazeOffset,
            scaleFactor: layout.eyeScale
        )
        let rightGeo = PhiMascotEyeGeometry(
            center: rightCenter,
            isLeft: false,
            eyeOpen: effectiveOpen,
            pupilScale: rig.pupilScale,
            gazeOffset: gazeOffset,
            scaleFactor: layout.eyeScale
        )

        // Happy crescent eyes + rosy-copper cheek blush for .success and .spark
        if rig.eyeArc > 0.35 {
            let arcAlpha = max(0.0, min(1.0, rig.eyeArc))
            var arcPath = Path()
            arcPath.addPath(leftGeo.happyCrescentPath())
            arcPath.addPath(rightGeo.happyCrescentPath())
            context.stroke(
                arcPath,
                with: .color(PhiPalette.ink.opacity(arcAlpha)),
                style: StrokeStyle(lineWidth: 2.2 * layout.strokeScale, lineCap: .round)
            )
            // Subtle warm cheek blush
            let blushOpacity = 0.28 * arcAlpha
            let leftBlush = Path(ellipseIn: CGRect(x: leftCenter.x - 10.5, y: leftCenter.y + 6.5, width: 10.0, height: 5.5))
            let rightBlush = Path(ellipseIn: CGRect(x: rightCenter.x + 0.5, y: rightCenter.y + 6.5, width: 10.0, height: 5.5))
            context.fill(leftBlush, with: .color(PhiIllustrationPalette.cheekBlush.opacity(blushOpacity)))
            context.fill(rightBlush, with: .color(PhiIllustrationPalette.cheekBlush.opacity(blushOpacity)))
            return
        }

        // Clean downward curved lashes when asleep or mid-blink (zero rectangular lid box)
        if leftGeo.isClosedOrBlink {
            var closedPath = Path()
            closedPath.addPath(leftGeo.restingClosedPath())
            closedPath.addPath(rightGeo.restingClosedPath())
            context.stroke(
                closedPath,
                with: .color(PhiPalette.ink),
                style: StrokeStyle(lineWidth: 2.0 * layout.strokeScale, lineCap: .round)
            )
            return
        }

        let pupilFactor = max(0.4, min(1.8, rig.pupilScale))
        for geo in [leftGeo, rightGeo] {
            let almond = geo.almondAperturePath()

            // 1. Warm ivory sclera fill
            context.fill(almond, with: .color(PhiIllustrationPalette.sclera))

            // 2. Clipped iris, limbal ring, pupil, upper-lid shadow, and dual catchlights
            context.drawLayer { layer in
                layer.clip(to: almond)

                let irisCenter = geo.irisCenter()
                let irisRadius = 4.35 * geo.scaleFactor
                let irisRect = CGRect(
                    x: irisCenter.x - irisRadius,
                    y: irisCenter.y - irisRadius,
                    width: irisRadius * 2.0,
                    height: irisRadius * 2.0
                )
                layer.fill(
                    Path(ellipseIn: irisRect),
                    with: .radialGradient(
                        Gradient(stops: [
                            .init(color: PhiIllustrationPalette.irisWarm, location: 0.0),
                            .init(color: PhiIllustrationPalette.irisSlate, location: 0.72),
                            .init(color: PhiIllustrationPalette.irisRim, location: 1.0),
                        ]),
                        center: irisCenter,
                        startRadius: 0.5 * geo.scaleFactor,
                        endRadius: irisRadius
                    )
                )

                // Dark pupil
                let pupilRadius = 2.35 * pupilFactor * geo.scaleFactor
                let pupilRect = CGRect(
                    x: irisCenter.x - pupilRadius,
                    y: irisCenter.y - pupilRadius,
                    width: pupilRadius * 2.0,
                    height: pupilRadius * 2.0
                )
                layer.fill(Path(ellipseIn: pupilRect), with: .color(PhiIllustrationPalette.pupilInk))

                // Subtle upper orbital shadow inside sclera
                let shadowBand = CGRect(
                    x: geo.center.x - geo.apertureWidth * 0.6,
                    y: geo.center.y - geo.apertureHeight * 0.68,
                    width: geo.apertureWidth * 1.2,
                    height: 2.6 * geo.scaleFactor
                )
                layer.fill(
                    Path(shadowBand),
                    with: .color(PhiIllustrationPalette.umberOutline.opacity(0.18))
                )

                // Dual catchlights (primary crisp upper-inner + secondary soft lower-outer)
                let c1R = 0.95 * geo.scaleFactor
                let c1Rect = CGRect(
                    x: irisCenter.x - 1.35 * geo.scaleFactor - c1R,
                    y: irisCenter.y - 1.45 * geo.scaleFactor - c1R,
                    width: c1R * 2.0,
                    height: c1R * 2.0
                )
                layer.fill(Path(ellipseIn: c1Rect), with: .color(Color.white.opacity(0.95)))

                let c2R = 0.48 * geo.scaleFactor
                let c2Rect = CGRect(
                    x: irisCenter.x + 1.35 * geo.scaleFactor - c2R,
                    y: irisCenter.y + 1.35 * geo.scaleFactor - c2R,
                    width: c2R * 2.0,
                    height: c2R * 2.0
                )
                layer.fill(Path(ellipseIn: c2Rect), with: .color(PhiIllustrationPalette.creamLight.opacity(0.82)))
            }

            // 3. Tapered curved upper-lash arc + subtle lower-lid contour
            context.stroke(
                geo.upperLashPath(),
                with: .color(PhiPalette.ink),
                style: StrokeStyle(lineWidth: 2.05 * layout.strokeScale, lineCap: .round, lineJoin: .round)
            )
            context.stroke(
                geo.lowerLidPath(),
                with: .color(PhiIllustrationPalette.umberOutline.opacity(0.38)),
                style: StrokeStyle(lineWidth: 0.85 * layout.strokeScale, lineCap: .round)
            )
        }
    }

    private func resolvedGazeOffset() -> CGPoint {
        switch mood {
        case .thinking:
            return CGPoint(x: 1.35, y: -0.95)
        case .curious, .working:
            return CGPoint(x: 1.05, y: -0.25)
        case .error:
            return CGPoint(x: -0.65, y: 0.35)
        default:
            return .zero
        }
    }

    private func drawMouth(in context: inout GraphicsContext, layout: PhiMascotLayout) {
        let mouthCenter = PhiParametricGeometry.MOUTH_CENTRE
        var mouthCtx = context
        mouthCtx.translateBy(x: mouthCenter.x - 100.0, y: mouthCenter.y - 103.0)

        // Subtle philtrum line connecting nose base to upper lip
        var philtrum = Path()
        philtrum.move(to: CGPoint(x: 100.0, y: 100.2))
        philtrum.addLine(to: CGPoint(x: 100.0, y: 102.4))
        mouthCtx.stroke(
            philtrum,
            with: .color(PhiIllustrationPalette.umberOutline.opacity(0.45)),
            style: StrokeStyle(lineWidth: 0.75 * layout.strokeScale, lineCap: .round)
        )

        let p = rig.mouthPose
        let w = p.halfWidth
        let cy = p.cornerY
        let top = p.top
        let bottom = p.bottom
        let r = p.roundness

        var cavityPath = Path()
        cavityPath.move(to: CGPoint(x: 100.0 - w, y: cy))
        cavityPath.addCurve(
            to: CGPoint(x: 100.0, y: top),
            control1: CGPoint(x: 100.0 - w, y: top),
            control2: CGPoint(x: 100.0 - w * r, y: top)
        )
        cavityPath.addCurve(
            to: CGPoint(x: 100.0 + w, y: cy),
            control1: CGPoint(x: 100.0 + w * r, y: top),
            control2: CGPoint(x: 100.0 + w, y: top)
        )
        cavityPath.addCurve(
            to: CGPoint(x: 100.0, y: bottom),
            control1: CGPoint(x: 100.0 + w, y: bottom),
            control2: CGPoint(x: 100.0 + w * r, y: bottom)
        )
        cavityPath.addCurve(
            to: CGPoint(x: 100.0 - w, y: cy),
            control1: CGPoint(x: 100.0 - w * r, y: bottom),
            control2: CGPoint(x: 100.0 - w, y: bottom)
        )
        cavityPath.closeSubpath()

        let mouthOpeningHeight = abs(bottom - top)
        if mouthOpeningHeight > 0.35 {
            mouthCtx.fill(cavityPath, with: .color(PhiPalette.mouthCavity))

            if p.tongue > 0.04 {
                var tonguePath = Path()
                tonguePath.move(to: CGPoint(x: 100.0 - p.tongueWidth, y: p.tongueY))
                tonguePath.addQuadCurve(
                    to: CGPoint(x: 100.0 + p.tongueWidth, y: p.tongueY),
                    control: CGPoint(x: 100.0, y: p.tongueY - 2.0)
                )
                tonguePath.addQuadCurve(
                    to: CGPoint(x: 100.0 - p.tongueWidth, y: p.tongueY),
                    control: CGPoint(x: 100.0, y: bottom)
                )
                tonguePath.closeSubpath()
                mouthCtx.fill(tonguePath, with: .color(PhiPalette.mouthTongue.opacity(max(0.0, min(1.0, p.tongue)))))
            }

            if p.teeth > 0.04 {
                var teethPath = Path()
                teethPath.move(to: CGPoint(x: 100.0 - w * 0.72, y: top + 1.0))
                teethPath.addLine(to: CGPoint(x: 100.0 + w * 0.72, y: top + 1.0))
                mouthCtx.stroke(
                    teethPath,
                    with: .color(PhiPalette.cream.opacity(max(0.0, min(1.0, p.teeth)))),
                    style: StrokeStyle(lineWidth: 1.6 * layout.strokeScale, lineCap: .round)
                )
            }
        }

        let mouthStroke = StrokeStyle(lineWidth: 1.55 * layout.strokeScale, lineCap: .round, lineJoin: .round)

        // At rest, closed mouth carries nuanced character contour: joyful fox grin, Elaine smirk, or skeptical crook.
        if rig.activeViseme == .rest && mouthOpeningHeight < 0.45 {
            if rig.smile >= 0.65 {
                let half = 9.5
                var joyful = Path()
                joyful.move(to: CGPoint(x: 100.0 - half, y: cy - 1.5))
                joyful.addQuadCurve(
                    to: CGPoint(x: 100.0 + half, y: cy - 1.5),
                    control: CGPoint(x: 100.0, y: cy + 8.5 * rig.smile)
                )
                joyful.addQuadCurve(
                    to: CGPoint(x: 100.0 - half, y: cy - 1.5),
                    control: CGPoint(x: 100.0, y: cy + 0.5)
                )
                joyful.closeSubpath()
                mouthCtx.fill(joyful, with: .color(PhiPalette.mouthCavity.opacity(0.88)))
                mouthCtx.stroke(joyful, with: .color(PhiPalette.ink), style: mouthStroke)
            } else if rig.smile > 0.02 {
                // Asymmetric witty Elaine-style smirk (right corner lifted slightly with crisp corner tick)
                let half = 8.6
                let lift = 1.75 * rig.smile
                let dip = rig.smile * 4.4
                var smirk = Path()
                smirk.move(to: CGPoint(x: 100.0 - half, y: cy + 0.4))
                smirk.addQuadCurve(
                    to: CGPoint(x: 100.0 + half, y: cy - lift),
                    control: CGPoint(x: 100.0 + 1.5, y: cy + dip)
                )
                smirk.addLine(to: CGPoint(x: 100.0 + half + 1.2, y: cy - lift - 0.8))
                mouthCtx.stroke(smirk, with: .color(PhiPalette.ink), style: mouthStroke)
            } else if rig.smile < -0.02 {
                // Asymmetric skeptical/error crook
                let half = 8.4
                let drop = abs(rig.smile) * 4.2
                var frown = Path()
                frown.move(to: CGPoint(x: 100.0 - half, y: cy + drop * 0.45))
                frown.addQuadCurve(
                    to: CGPoint(x: 100.0 + half, y: cy + drop * 0.15),
                    control: CGPoint(x: 100.0 - 1.0, y: cy - drop * 0.65)
                )
                mouthCtx.stroke(frown, with: .color(PhiPalette.ink), style: mouthStroke)
            } else {
                // Neutral poised line (.thinking / .guard)
                var poised = Path()
                poised.move(to: CGPoint(x: 93.0, y: cy + 0.3))
                poised.addQuadCurve(to: CGPoint(x: 107.0, y: cy - 0.3), control: CGPoint(x: 100.0, y: cy + 0.5))
                mouthCtx.stroke(poised, with: .color(PhiPalette.ink), style: mouthStroke)
            }
        } else {
            mouthCtx.stroke(
                cavityPath,
                with: .color(PhiPalette.ink),
                style: mouthStroke
            )
        }
    }

    private func drawAccessory(_ accessory: PhiAccessory, in context: inout GraphicsContext, layout: PhiMascotLayout) {
        let bob = calmMode ? 0.0 : sin(rig.elapsed * 2.6) * 1.8
        let cobalt = HexColor.parse("#3B82F6").swiftUIColor
        let cobaltBright = HexColor.parse("#60A5FA").swiftUIColor
        let emerald = HexColor.parse("#10B981").swiftUIColor
        let emeraldBright = HexColor.parse("#34D399").swiftUIColor
        let slate = HexColor.parse("#94A3B8").swiftUIColor

        let anchorX: CGFloat = (layout.tier == .compact) ? 148 : 170
        let anchorY: CGFloat = (layout.tier == .compact) ? 38 : 38
        let compactAccScale: CGFloat = (layout.tier == .compact) ? 0.72 : 1.0

        switch accessory {
        case .thoughts:
            let color = cobaltBright.opacity(0.92)
            let bubbles: [(CGFloat, CGFloat, CGFloat)] = layout.tier == .compact
                ? [
                    (144, 46 + bob * 0.3, 1.9),
                    (151, 37 + bob * 0.5, 2.7),
                    (159, 27 + bob * 0.7, 3.8),
                ]
                : [
                    (163, 50 + bob * 0.4, 2.4),
                    (172, 39 + bob * 0.7, 3.6),
                    (184, 26 + bob, 5.2),
                ]
            for b in bubbles {
                context.fill(
                    Path(ellipseIn: CGRect(x: b.0 - b.2, y: b.1 - b.2, width: b.2 * 2, height: b.2 * 2)),
                    with: .color(color)
                )
            }

        case .sprout:
            var ctx = context
            ctx.translateBy(x: anchorX, y: anchorY + bob * 0.5)
            ctx.scaleBy(x: compactAccScale, y: compactAccScale)
            var stem = Path()
            stem.move(to: CGPoint(x: 0, y: 14))
            stem.addQuadCurve(to: CGPoint(x: 8, y: -13), control: CGPoint(x: -2, y: -1))
            ctx.stroke(
                stem,
                with: .color(emerald),
                style: StrokeStyle(lineWidth: 2.0, lineCap: .round)
            )
            var leftLeaf = Path()
            leftLeaf.move(to: CGPoint(x: 3, y: -5))
            leftLeaf.addQuadCurve(to: CGPoint(x: -10, y: -1), control: CGPoint(x: -16, y: -18))
            leftLeaf.addQuadCurve(to: CGPoint(x: 3, y: -5), control: CGPoint(x: -1, y: 7))
            leftLeaf.closeSubpath()
            ctx.fill(leftLeaf, with: .color(emerald))

            var rightLeaf = Path()
            rightLeaf.move(to: CGPoint(x: 6, y: -9))
            rightLeaf.addQuadCurve(to: CGPoint(x: 20, y: -20), control: CGPoint(x: 7, y: -27))
            rightLeaf.addQuadCurve(to: CGPoint(x: 6, y: -9), control: CGPoint(x: 24, y: -8))
            rightLeaf.closeSubpath()
            ctx.fill(rightLeaf, with: .color(emeraldBright))

        case .reticle:
            var ctx = context
            ctx.translateBy(x: anchorX, y: anchorY + 2)
            ctx.scaleBy(x: compactAccScale, y: compactAccScale)
            if !calmMode {
                ctx.rotate(by: .degrees(rig.elapsed * 22.0))
            }
            ctx.stroke(
                Path(ellipseIn: CGRect(x: -9.5, y: -9.5, width: 19, height: 19)),
                with: .color(cobaltBright.opacity(0.95)),
                style: StrokeStyle(lineWidth: 1.5)
            )
            var cross = Path()
            cross.move(to: CGPoint(x: 0, y: -14))
            cross.addLine(to: CGPoint(x: 0, y: 14))
            cross.move(to: CGPoint(x: -14, y: 0))
            cross.addLine(to: CGPoint(x: 14, y: 0))
            ctx.stroke(cross, with: .color(cobaltBright.opacity(0.95)), style: StrokeStyle(lineWidth: 1.5))
            ctx.fill(Path(ellipseIn: CGRect(x: -2.6, y: -2.6, width: 5.2, height: 5.2)), with: .color(cobalt))

        case .glyph:
            var ctx = context
            ctx.translateBy(x: anchorX, y: anchorY + bob * 0.6)
            ctx.scaleBy(x: compactAccScale, y: compactAccScale)
            ctx.stroke(
                Path(ellipseIn: CGRect(x: -7.5, y: -7.5, width: 15, height: 15)),
                with: .color(cobalt),
                style: StrokeStyle(lineWidth: 2.0)
            )
            var bar = Path()
            bar.move(to: CGPoint(x: 0, y: -14))
            bar.addLine(to: CGPoint(x: 0, y: 14))
            ctx.stroke(bar, with: .color(cobalt), style: StrokeStyle(lineWidth: 2.0, lineCap: .round))
            ctx.fill(Path(ellipseIn: CGRect(x: 12.6, y: -18.4, width: 4.8, height: 4.8)), with: .color(cobaltBright.opacity(0.92)))

        case .speedlines:
            let shift = calmMode ? 0.0 : sin(rig.elapsed * 12.0) * 3.0
            var lines = Path()
            lines.move(to: CGPoint(x: 34 + shift, y: 62))
            lines.addLine(to: CGPoint(x: 14 + shift, y: 62))
            lines.move(to: CGPoint(x: 30 - shift, y: 73))
            lines.addLine(to: CGPoint(x: 8 - shift, y: 73))
            lines.move(to: CGPoint(x: 36 + shift, y: 84))
            lines.addLine(to: CGPoint(x: 18 + shift, y: 84))
            lines.move(to: CGPoint(x: 166 - shift, y: 62))
            lines.addLine(to: CGPoint(x: 186 - shift, y: 62))
            lines.move(to: CGPoint(x: 170 + shift, y: 73))
            lines.addLine(to: CGPoint(x: 192 + shift, y: 73))
            lines.move(to: CGPoint(x: 164 - shift, y: 84))
            lines.addLine(to: CGPoint(x: 182 - shift, y: 84))
            context.stroke(lines, with: .color(cobaltBright.opacity(0.85)), style: StrokeStyle(lineWidth: 1.8 * layout.strokeScale, lineCap: .round))

        case .shield:
            var ctx = context
            ctx.translateBy(x: anchorX + 1, y: anchorY + 4 + bob * 0.4)
            ctx.scaleBy(x: compactAccScale, y: compactAccScale)
            var shield = Path()
            shield.move(to: CGPoint(x: 0, y: -13))
            shield.addLine(to: CGPoint(x: 11, y: -8))
            shield.addLine(to: CGPoint(x: 11, y: 2))
            shield.addQuadCurve(to: CGPoint(x: 0, y: 16), control: CGPoint(x: 11, y: 12))
            shield.addQuadCurve(to: CGPoint(x: -11, y: 2), control: CGPoint(x: -11, y: 12))
            shield.addLine(to: CGPoint(x: -11, y: -8))
            shield.closeSubpath()
            ctx.fill(shield, with: .color(emerald.opacity(0.22)))
            ctx.stroke(shield, with: .color(emerald), style: StrokeStyle(lineWidth: 1.8, lineJoin: .round))

            var check = Path()
            check.move(to: CGPoint(x: -4.5, y: 1.0))
            check.addLine(to: CGPoint(x: -1.0, y: 5.5))
            check.addLine(to: CGPoint(x: 5.5, y: -4.5))
            ctx.stroke(check, with: .color(emeraldBright), style: StrokeStyle(lineWidth: 2.0, lineCap: .round, lineJoin: .round))

        case .sparkles:
            guard !thermalThrottled else { return }
            let pulse = calmMode ? 1.0 : (0.85 + 0.15 * sin(rig.elapsed * 6.0))
            if layout.tier == .compact {
                drawFourPointStar(in: &context, center: CGPoint(x: 152, y: 40), outer: 8 * pulse, inner: 2.2 * pulse, color: emeraldBright)
                drawFourPointStar(in: &context, center: CGPoint(x: 48, y: 46), outer: 6 * pulse, inner: 1.8 * pulse, color: cobaltBright)
            } else {
                drawFourPointStar(in: &context, center: CGPoint(x: 172, y: 46), outer: 12 * pulse, inner: 3 * pulse, color: emeraldBright)
                drawFourPointStar(in: &context, center: CGPoint(x: 28, y: 58), outer: 8 * pulse, inner: 2 * pulse, color: cobaltBright)
                drawFourPointStar(in: &context, center: CGPoint(x: 190, y: 77), outer: 5 * pulse, inner: 1.2 * pulse, color: emeraldBright)
            }

        case .zs:
            let zColor = slate.opacity(0.92)
            let baseX: CGFloat = layout.tier == .compact ? 142 : 162
            context.draw(
                Text("z").font(.system(size: 12 * compactAccScale, weight: .bold)).foregroundColor(zColor),
                at: CGPoint(x: baseX, y: 48 + bob * 0.5)
            )
            context.draw(
                Text("z").font(.system(size: 16 * compactAccScale, weight: .bold)).foregroundColor(zColor),
                at: CGPoint(x: baseX + 11 * compactAccScale, y: 34 + bob * 0.8)
            )
            context.draw(
                Text("z").font(.system(size: 21 * compactAccScale, weight: .bold)).foregroundColor(zColor),
                at: CGPoint(x: baseX + 24 * compactAccScale, y: 18 + bob)
            )
        }
    }

    private func drawFourPointStar(
        in context: inout GraphicsContext,
        center: CGPoint,
        outer: CGFloat,
        inner: CGFloat,
        color: Color
    ) {
        var star = Path()
        star.move(to: CGPoint(x: center.x, y: center.y - outer))
        star.addLine(to: CGPoint(x: center.x + inner, y: center.y - inner))
        star.addLine(to: CGPoint(x: center.x + outer, y: center.y))
        star.addLine(to: CGPoint(x: center.x + inner, y: center.y + inner))
        star.addLine(to: CGPoint(x: center.x, y: center.y + outer))
        star.addLine(to: CGPoint(x: center.x - inner, y: center.y + inner))
        star.addLine(to: CGPoint(x: center.x - outer, y: center.y))
        star.addLine(to: CGPoint(x: center.x - inner, y: center.y - inner))
        star.closeSubpath()
        context.fill(star, with: .color(color))
    }
}
