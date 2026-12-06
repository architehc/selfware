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

    /// Exact expression specification matching `EXPRESSIONS` in `src/evolve/web/phi/phi_expression.js`.
    public var spec: PhiExpressionSpec {
        switch self {
        case .greeting:
            return PhiExpressionSpec(
                label: "Hello",
                statusText: "Phi · Listening",
                accentHex: "#10B981",
                browAngle: 0,
                browLift: 2,
                browAsymmetry: 0,
                eyeOpen: 1.0,
                eyeArc: 0.0,
                pupilScale: 1.0,
                earTilt: 0,
                smile: 0.5,
                tailEnergy: 0.85,
                accessory: nil
            )
        case .thinking:
            return PhiExpressionSpec(
                label: "Thinking",
                statusText: "Phi · Thinking",
                accentHex: "#A78BFA",
                browAngle: 4,
                browLift: 1,
                browAsymmetry: 3,
                eyeOpen: 0.74,
                eyeArc: 0.0,
                pupilScale: 0.9,
                earTilt: -8,
                smile: 0.0,
                tailEnergy: 0.55,
                accessory: .thoughts
            )
        case .working:
            return PhiExpressionSpec(
                label: "Working",
                statusText: "Phi · Reading it",
                accentHex: "#FBBF24",
                browAngle: -6,
                browLift: -1,
                browAsymmetry: 0,
                eyeOpen: 0.6,
                eyeArc: 0.0,
                pupilScale: 0.85,
                earTilt: -4,
                smile: 0.1,
                tailEnergy: 1.0,
                accessory: nil
            )
        case .success:
            return PhiExpressionSpec(
                label: "Bloom",
                statusText: "Phi · Green for now",
                accentHex: "#22C55E",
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
                accentHex: "#F43F5E",
                browAngle: 14,
                browLift: -2,
                browAsymmetry: 0,
                eyeOpen: 0.88,
                eyeArc: 0.0,
                pupilScale: 1.1,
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
                browLift: 0,
                browAsymmetry: 0,
                eyeOpen: 0.3,
                eyeArc: 0.0,
                pupilScale: 0.9,
                earTilt: -6,
                smile: 0.15,
                tailEnergy: 0.45,
                accessory: nil
            )
        case .curious:
            return PhiExpressionSpec(
                label: "Inspect",
                statusText: "Phi · Inspecting",
                accentHex: "#38BDF8",
                browAngle: 2,
                browLift: 4,
                browAsymmetry: 5,
                eyeOpen: 1.0,
                eyeArc: 0.0,
                pupilScale: 1.25,
                earTilt: 10,
                smile: 0.2,
                tailEnergy: 0.95,
                accessory: .reticle
            )
        case .evolve:
            return PhiExpressionSpec(
                label: "Evolve",
                statusText: "Phi · Reworking",
                accentHex: "#FBBF24",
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
                accentHex: "#F59E0B",
                browAngle: -4,
                browLift: -2,
                browAsymmetry: 0,
                eyeOpen: 0.38,
                eyeArc: 0.0,
                pupilScale: 0.8,
                earTilt: -12,
                smile: 0.25,
                tailEnergy: 1.5,
                accessory: .speedlines
            )
        case .guard:
            return PhiExpressionSpec(
                label: "Guarded",
                statusText: "Phi · Guarding",
                accentHex: "#F43F5E",
                browAngle: -10,
                browLift: -3,
                browAsymmetry: 0,
                eyeOpen: 0.72,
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
                accentHex: "#FDE047",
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
                accentHex: "#475569",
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
            return HexColor.parse("#10B981").swiftUIColor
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
        let baseHaloOpacity: Double = style == .hero
            ? (isListening ? 0.34 : 0.22)
            : (isListening ? 0.38 : 0.20)
        let activeHaloOpacity = min(0.62, baseHaloOpacity + decodeGlowBoost * 0.24)
        let haloScale: CGFloat = calmMode ? 1.12 : CGFloat(1.12 + decodeGlowBoost * 0.08)

        return ZStack {
            // Subtle ambient mood halo synced to streaming decode pulse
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

            if style == .compact {
                Circle()
                    .fill(SelfwarePalette.panelAlt.opacity(0.92))
                    .frame(width: dimension, height: dimension)
                    .overlay(
                        Circle()
                            .strokeBorder(
                                accentColor.opacity(isListening || isSpeaking ? 0.85 : 0.45),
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
            }
        }
        .scaleEffect(isPressed ? 0.94 : 1.0)
        .shadow(
            color: PhiPalette.tail.opacity(style == .hero ? 0.34 : 0.24),
            radius: style == .hero ? 16 : 6,
            x: 0,
            y: style == .hero ? 6 : 2
        )
    }

    // MARK: - 200x200 Vector Rendering Pipeline (`phi_fox.js` + `phi_rig.js`)

    private func drawPhi(in context: inout GraphicsContext, size: CGSize) {
        let side = min(size.width, size.height)
        let padFactor: CGFloat = (style == .compact) ? 0.90 : 0.96
        let viewScale = (side * padFactor) / 200.0
        let offsetX = (size.width - 200.0 * viewScale) * 0.5
        let offsetY = (size.height - 200.0 * viewScale) * 0.5

        context.translateBy(x: offsetX, y: offsetY)
        context.scaleBy(x: viewScale, y: viewScale)

        let furGradient = GraphicsContext.Shading.linearGradient(
            Gradient(stops: [
                .init(color: PhiPalette.furHighlight, location: 0.0),
                .init(color: PhiPalette.fur, location: 0.55),
                .init(color: PhiPalette.shade, location: 1.0),
            ]),
            startPoint: CGPoint(x: 34, y: 20),
            endPoint: CGPoint(x: 166, y: 186)
        )
        let tailGradient = GraphicsContext.Shading.linearGradient(
            Gradient(colors: [PhiPalette.tailHighlight, PhiPalette.tail]),
            startPoint: CGPoint(x: 90, y: 60),
            endPoint: CGPoint(x: 195, y: 175)
        )

        // 0a. 16-band audio-reactive organic radial soundwave halo while listening
        if isListening || rig.listeningHaloOpacity > 0.02 {
            drawListeningSoundwaveHalo(in: &context, opacity: max(isListening ? 1.0 : 0.0, rig.listeningHaloOpacity))
        }

        // 0b. Optional Thinking / Evolve / Flow rotating golden/accent routing spark ring
        if rig.auraOpacity > 0.02 {
            drawMorphAura(in: &context, opacity: rig.auraOpacity)
        }

        // 1. Thoracic breathing transform on body group (exact `phi_rig.js` math)
        let breathY = calmMode ? 0.0 : 1.6 * sin(rig.breathPhase)
        let breathScaleX = calmMode ? 1.0 : (1.0 + 0.010 * cos(rig.breathPhase))
        let breathScaleY = calmMode ? 1.0 : (1.0 - 0.007 * cos(rig.breathPhase))

        var bodyCtx = context
        bodyCtx.translateBy(x: 0, y: breathY)
        bodyCtx.translateBy(x: 100, y: 152)
        bodyCtx.scaleBy(x: breathScaleX, y: breathScaleY)
        bodyCtx.translateBy(x: -100, y: -152)

        // 1a. Golden-spiral tail swaying about TAIL_PIVOT
        let tailSwayDegrees = calmMode
            ? 0.0
            : (4.4 * sin(rig.tailPhase * 1.6 - 0.4) * rig.tailEnergy)
        var tailCtx = bodyCtx
        let pivot = PhiParametricGeometry.TAIL_PIVOT
        tailCtx.translateBy(x: pivot.x, y: pivot.y)
        tailCtx.rotate(by: .degrees(tailSwayDegrees))
        tailCtx.translateBy(x: -pivot.x, y: -pivot.y)
        tailCtx.fill(rig.cachedTailPath, with: tailGradient)
        tailCtx.fill(rig.cachedTailTipPath, with: .color(PhiPalette.cream))

        // 1b. Superellipse seated body + cream chest + haunch & toe lines
        bodyCtx.fill(rig.cachedBodyPath, with: furGradient)
        bodyCtx.fill(PhiParametricGeometry.chestPath, with: .color(PhiPalette.cream))
        bodyCtx.stroke(
            PhiParametricGeometry.haunchPath,
            with: .color(PhiPalette.tail.opacity(0.70)),
            style: StrokeStyle(lineWidth: 0.92, lineCap: .round)
        )
        bodyCtx.stroke(
            PhiParametricGeometry.toesPath,
            with: .color(PhiPalette.tail),
            style: StrokeStyle(lineWidth: 0.92, lineCap: .round)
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

        // 2a. Tapered oval head with mirrored Gaussian ear peaks + inner ears + muzzle + nose
        headCtx.fill(rig.cachedHeadPath, with: furGradient)
        headCtx.fill(rig.cachedInnerEarLeft, with: .color(PhiPalette.tail))
        headCtx.fill(rig.cachedInnerEarRight, with: .color(PhiPalette.tail))
        headCtx.fill(PhiParametricGeometry.muzzlePath, with: .color(PhiPalette.cream))
        headCtx.fill(PhiParametricGeometry.nosePath, with: .color(PhiPalette.ink))

        // 2b. Audio level equalizer bars inside both ears (`phi_fox.js` lines 177-186)
        drawEarEqualizer(in: &headCtx, level: rig.smoothedAudioLevel)

        // 2c. Expressive brows
        drawBrows(in: &headCtx)

        // 2d. Dark almond eyes + cream catchlights + fur eyelids + happy eye arcs
        drawEyes(in: &headCtx, furGradient: furGradient)

        // 2e. Preston Blair viseme mouth (or expressive smile at rest)
        drawMouth(in: &headCtx)

        // 2f. Head-space mood accessory (sparkles, thoughts, sprout, shield, glyph, reticle, speedlines, zs)
        if let accessory = mood.spec.accessory {
            drawAccessory(accessory, in: &headCtx)
        }
    }

    private func drawListeningSoundwaveHalo(in context: inout GraphicsContext, opacity: Double) {
        let center = CGPoint(x: 100.0, y: 104.0)
        let emerald = HexColor.parse("#10B981").swiftUIColor
        let mint = HexColor.parse("#34D399").swiftUIColor

        // Calm static ring when Reduce Motion or thermal throttling is active.
        if calmMode {
            let staticRing = Path(ellipseIn: CGRect(x: center.x - 84, y: center.y - 84, width: 168, height: 168))
            context.stroke(
                staticRing,
                with: .color(emerald.opacity(0.55 * opacity)),
                style: StrokeStyle(lineWidth: style == .hero ? 2.0 : 3.0)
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
        let maxExtension: Double = (style == .hero) ? 16.5 : 13.0
        let barWidth: CGFloat = (style == .hero) ? 3.2 : 4.2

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

            let barColor: Color = energy > 0.62 ? PhiPalette.spark : (idx.isMultiple(of: 2) ? emerald : mint)
            context.stroke(
                barPath,
                with: .color(barColor.opacity((0.42 + 0.54 * energy) * opacity)),
                style: StrokeStyle(lineWidth: barWidth, lineCap: .round)
            )
        }
    }

    private func drawMorphAura(in context: inout GraphicsContext, opacity: Double) {
        let ringColor = (mood == .thinking) ? mood.spec.accentColor : PhiPalette.spark

        // Calm static ring when Reduce Motion or thermal throttling is active (zero rotating particles).
        if calmMode {
            let calmRing = Path(ellipseIn: CGRect(x: 16, y: 20, width: 168, height: 168))
            context.stroke(
                calmRing,
                with: .color(ringColor.opacity(0.45 * opacity)),
                style: StrokeStyle(lineWidth: 1.5)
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
            with: .color(PhiPalette.sage.opacity(0.75)),
            style: StrokeStyle(lineWidth: 1.1, dash: [20, 8, 4, 8])
        )

        // 3 luminous orbital routing sparks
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
        let leftBars: [(CGFloat, CGFloat, Color)] = [
            (57.5, 47, PhiPalette.cream),
            (58.5, 51, PhiPalette.cream),
            (59.5, 55, PhiPalette.spark),
        ]
        let rightBars: [(CGFloat, CGFloat, Color)] = [
            (138.9, 47, PhiPalette.cream),
            (137.9, 51, PhiPalette.cream),
            (136.9, 55, PhiPalette.spark),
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

    private func drawBrows(in context: inout GraphicsContext) {
        let leftEye = PhiParametricGeometry.EYE_LEFT
        let rightEye = PhiParametricGeometry.EYE_RIGHT
        let strokeStyle = StrokeStyle(lineWidth: 2.0, lineCap: .round)

        // Left brow
        var leftCtx = context
        leftCtx.translateBy(x: 0, y: -rig.browLift)
        leftCtx.translateBy(x: leftEye.x, y: leftEye.y - 8.0)
        leftCtx.rotate(by: .degrees(-rig.browAngle))
        leftCtx.translateBy(x: -leftEye.x, y: -(leftEye.y - 8.0))
        var leftBrow = Path()
        leftBrow.move(to: CGPoint(x: leftEye.x - 7.0, y: leftEye.y - 7.5))
        leftBrow.addQuadCurve(
            to: CGPoint(x: leftEye.x + 7.0, y: leftEye.y - 7.5),
            control: CGPoint(x: leftEye.x, y: leftEye.y - 11.0)
        )
        leftCtx.stroke(leftBrow, with: .color(PhiPalette.ink), style: strokeStyle)

        // Right brow (includes asymmetry offset)
        var rightCtx = context
        rightCtx.translateBy(x: 0, y: -rig.browLift - rig.browAsymmetry)
        rightCtx.translateBy(x: rightEye.x, y: rightEye.y - 8.0)
        rightCtx.rotate(by: .degrees(rig.browAngle))
        rightCtx.translateBy(x: -rightEye.x, y: -(rightEye.y - 8.0))
        var rightBrow = Path()
        rightBrow.move(to: CGPoint(x: rightEye.x - 7.0, y: rightEye.y - 7.5))
        rightBrow.addQuadCurve(
            to: CGPoint(x: rightEye.x + 7.0, y: rightEye.y - 7.5),
            control: CGPoint(x: rightEye.x, y: rightEye.y - 11.0)
        )
        rightCtx.stroke(rightBrow, with: .color(PhiPalette.ink), style: strokeStyle)
    }

    private func drawEyes(in context: inout GraphicsContext, furGradient: GraphicsContext.Shading) {
        let leftEye = PhiParametricGeometry.EYE_LEFT
        let rightEye = PhiParametricGeometry.EYE_RIGHT
        let pupilFactor = max(0.4, min(1.8, rig.pupilScale))
        let rx = 2.6 * pupilFactor
        let ry = 4.2 * (1.0 + (pupilFactor - 1.0) * 0.25)

        // Lid height merges expression openness, natural blink, and happy arc (`phi_rig.js`)
        let lidCoverage = max(
            1.0 - max(0.0, min(1.0, rig.eyeOpen)),
            max(0.0, min(1.0, rig.blinkProgress)),
            max(0.0, min(1.0, rig.eyeArc))
        )
        let lidHeight = lidCoverage * 13.0

        for eye in [leftEye, rightEye] {
            let pupilRect = CGRect(x: eye.x - rx, y: eye.y - ry, width: rx * 2.0, height: ry * 2.0)
            context.fill(Path(ellipseIn: pupilRect), with: .color(PhiPalette.ink))

            let catchlightRect = CGRect(x: eye.x + 1.05 - 0.85, y: eye.y - 1.7 - 0.85, width: 1.7, height: 1.7)
            context.fill(Path(ellipseIn: catchlightRect), with: .color(PhiPalette.cream.opacity(0.92)))

            if lidHeight > 0.05 {
                let lidRect = CGRect(x: eye.x - 5.2, y: eye.y - 6.4, width: 10.4, height: lidHeight)
                context.fill(Path(roundedRect: lidRect, cornerRadius: 2.4), with: furGradient)
            }
        }

        // Happy eye arcs for .success and .spark
        if rig.eyeArc > 0.02 {
            var arcPath = Path()
            arcPath.move(to: CGPoint(x: leftEye.x - 4.6, y: leftEye.y + 2.0))
            arcPath.addQuadCurve(
                to: CGPoint(x: leftEye.x + 4.6, y: leftEye.y + 2.0),
                control: CGPoint(x: leftEye.x, y: leftEye.y - 4.6)
            )
            arcPath.move(to: CGPoint(x: rightEye.x - 4.6, y: rightEye.y + 2.0))
            arcPath.addQuadCurve(
                to: CGPoint(x: rightEye.x + 4.6, y: rightEye.y + 2.0),
                control: CGPoint(x: rightEye.x, y: rightEye.y - 4.6)
            )
            context.stroke(
                arcPath,
                with: .color(PhiPalette.ink.opacity(max(0.0, min(1.0, rig.eyeArc)))),
                style: StrokeStyle(lineWidth: 1.9, lineCap: .round)
            )
        }
    }

    private func drawMouth(in context: inout GraphicsContext) {
        let mouthCenter = PhiParametricGeometry.MOUTH_CENTRE
        var mouthCtx = context
        mouthCtx.translateBy(x: mouthCenter.x - 100.0, y: mouthCenter.y - 103.0)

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
                    style: StrokeStyle(lineWidth: 1.6, lineCap: .round)
                )
            }
        }

        // At rest, closed mouth carries the mood smile; while speaking, render exact viseme outline.
        if rig.activeViseme == .rest && mouthOpeningHeight < 0.45 && abs(rig.smile) > 0.02 {
            let curve = rig.smile * 7.0
            let half = 8.5
            var smilePath = Path()
            smilePath.move(to: CGPoint(x: 100.0 - half, y: cy - curve * 0.3))
            smilePath.addQuadCurve(
                to: CGPoint(x: 100.0 + half, y: cy - curve * 0.3),
                control: CGPoint(x: 100.0, y: cy + curve)
            )
            mouthCtx.stroke(
                smilePath,
                with: .color(PhiPalette.ink),
                style: StrokeStyle(lineWidth: 1.5, lineCap: .round)
            )
        } else {
            mouthCtx.stroke(
                cavityPath,
                with: .color(PhiPalette.ink),
                style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round)
            )
        }
    }

    private func drawAccessory(_ accessory: PhiAccessory, in context: inout GraphicsContext) {
        let bob = calmMode ? 0.0 : sin(rig.elapsed * 2.6) * 1.8

        switch accessory {
        case .thoughts:
            let color = HexColor.parse("#A78BFA").swiftUIColor.opacity(0.92)
            let bubbles: [(CGFloat, CGFloat, CGFloat)] = [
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
            ctx.translateBy(x: 170, y: 38 + bob * 0.5)
            var stem = Path()
            stem.move(to: CGPoint(x: 0, y: 14))
            stem.addQuadCurve(to: CGPoint(x: 8, y: -13), control: CGPoint(x: -2, y: -1))
            ctx.stroke(
                stem,
                with: .color(HexColor.parse("#22C55E").swiftUIColor),
                style: StrokeStyle(lineWidth: 2.0, lineCap: .round)
            )
            var leftLeaf = Path()
            leftLeaf.move(to: CGPoint(x: 3, y: -5))
            leftLeaf.addQuadCurve(to: CGPoint(x: -10, y: -1), control: CGPoint(x: -16, y: -18))
            leftLeaf.addQuadCurve(to: CGPoint(x: 3, y: -5), control: CGPoint(x: -1, y: 7))
            leftLeaf.closeSubpath()
            ctx.fill(leftLeaf, with: .color(HexColor.parse("#22C55E").swiftUIColor))

            var rightLeaf = Path()
            rightLeaf.move(to: CGPoint(x: 6, y: -9))
            rightLeaf.addQuadCurve(to: CGPoint(x: 20, y: -20), control: CGPoint(x: 7, y: -27))
            rightLeaf.addQuadCurve(to: CGPoint(x: 6, y: -9), control: CGPoint(x: 24, y: -8))
            rightLeaf.closeSubpath()
            ctx.fill(rightLeaf, with: .color(HexColor.parse("#4ADE80").swiftUIColor))

        case .reticle:
            let cyan = HexColor.parse("#38BDF8").swiftUIColor
            var ctx = context
            ctx.translateBy(x: 170, y: 40)
            if !calmMode {
                ctx.rotate(by: .degrees(rig.elapsed * 22.0))
            }
            ctx.stroke(
                Path(ellipseIn: CGRect(x: -9.5, y: -9.5, width: 19, height: 19)),
                with: .color(cyan.opacity(0.95)),
                style: StrokeStyle(lineWidth: 1.4)
            )
            var cross = Path()
            cross.move(to: CGPoint(x: 0, y: -14))
            cross.addLine(to: CGPoint(x: 0, y: 14))
            cross.move(to: CGPoint(x: -14, y: 0))
            cross.addLine(to: CGPoint(x: 14, y: 0))
            ctx.stroke(cross, with: .color(cyan.opacity(0.95)), style: StrokeStyle(lineWidth: 1.4))
            ctx.fill(Path(ellipseIn: CGRect(x: -2.6, y: -2.6, width: 5.2, height: 5.2)), with: .color(cyan))

        case .glyph:
            let gold = HexColor.parse("#FBBF24").swiftUIColor
            let spark = HexColor.parse("#FDE047").swiftUIColor
            var ctx = context
            ctx.translateBy(x: 170, y: 38 + bob * 0.6)
            ctx.stroke(
                Path(ellipseIn: CGRect(x: -7.5, y: -7.5, width: 15, height: 15)),
                with: .color(gold),
                style: StrokeStyle(lineWidth: 2.0)
            )
            var bar = Path()
            bar.move(to: CGPoint(x: 0, y: -14))
            bar.addLine(to: CGPoint(x: 0, y: 14))
            ctx.stroke(bar, with: .color(gold), style: StrokeStyle(lineWidth: 2.0, lineCap: .round))
            ctx.fill(Path(ellipseIn: CGRect(x: 12.6, y: -18.4, width: 4.8, height: 4.8)), with: .color(spark.opacity(0.92)))

        case .speedlines:
            let amber = HexColor.parse("#F59E0B").swiftUIColor
            let shift = calmMode ? 0.0 : sin(rig.elapsed * 12.0) * 3.0
            var lines = Path()
            lines.move(to: CGPoint(x: 30 + shift, y: 62))
            lines.addLine(to: CGPoint(x: 8 + shift, y: 62))
            lines.move(to: CGPoint(x: 26 - shift, y: 73))
            lines.addLine(to: CGPoint(x: 0 - shift, y: 73))
            lines.move(to: CGPoint(x: 32 + shift, y: 84))
            lines.addLine(to: CGPoint(x: 12 + shift, y: 84))
            lines.move(to: CGPoint(x: 170 - shift, y: 62))
            lines.addLine(to: CGPoint(x: 192 - shift, y: 62))
            lines.move(to: CGPoint(x: 174 + shift, y: 73))
            lines.addLine(to: CGPoint(x: 200 + shift, y: 73))
            lines.move(to: CGPoint(x: 168 - shift, y: 84))
            lines.addLine(to: CGPoint(x: 188 - shift, y: 84))
            context.stroke(lines, with: .color(amber.opacity(0.85)), style: StrokeStyle(lineWidth: 1.8, lineCap: .round))

        case .shield:
            let rose = HexColor.parse("#F43F5E").swiftUIColor
            var ctx = context
            ctx.translateBy(x: 171, y: 42 + bob * 0.4)
            var shield = Path()
            shield.move(to: CGPoint(x: 0, y: -13))
            shield.addLine(to: CGPoint(x: 11, y: -8))
            shield.addLine(to: CGPoint(x: 11, y: 2))
            shield.addQuadCurve(to: CGPoint(x: 0, y: 16), control: CGPoint(x: 11, y: 12))
            shield.addQuadCurve(to: CGPoint(x: -11, y: 2), control: CGPoint(x: -11, y: 12))
            shield.addLine(to: CGPoint(x: -11, y: -8))
            shield.closeSubpath()
            ctx.fill(shield, with: .color(rose.opacity(0.22)))
            ctx.stroke(shield, with: .color(rose), style: StrokeStyle(lineWidth: 1.8, lineJoin: .round))

            var check = Path()
            check.move(to: CGPoint(x: -4.5, y: 1.0))
            check.addLine(to: CGPoint(x: -1.0, y: 5.5))
            check.addLine(to: CGPoint(x: 5.5, y: -4.5))
            ctx.stroke(check, with: .color(rose), style: StrokeStyle(lineWidth: 2.0, lineCap: .round, lineJoin: .round))

        case .sparkles:
            guard !thermalThrottled else { return }
            let gold = HexColor.parse("#FDE047").swiftUIColor
            let pulse = calmMode ? 1.0 : (0.85 + 0.15 * sin(rig.elapsed * 6.0))
            drawFourPointStar(in: &context, center: CGPoint(x: 172, y: 46), outer: 12 * pulse, inner: 3 * pulse, color: gold)
            drawFourPointStar(in: &context, center: CGPoint(x: 28, y: 58), outer: 8 * pulse, inner: 2 * pulse, color: gold)
            drawFourPointStar(in: &context, center: CGPoint(x: 190, y: 77), outer: 5 * pulse, inner: 1.2 * pulse, color: gold)

        case .zs:
            let slate = HexColor.parse("#CBD5E1").swiftUIColor.opacity(0.90)
            context.draw(
                Text("z").font(.system(size: 12, weight: .bold)).foregroundColor(slate),
                at: CGPoint(x: 162, y: 48 + bob * 0.5)
            )
            context.draw(
                Text("z").font(.system(size: 16, weight: .bold)).foregroundColor(slate),
                at: CGPoint(x: 174, y: 34 + bob * 0.8)
            )
            context.draw(
                Text("z").font(.system(size: 21, weight: .bold)).foregroundColor(slate),
                at: CGPoint(x: 188, y: 18 + bob)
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
