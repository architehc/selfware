import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - 1. Canonical Shared Accessibility / Test Identifiers & Architectural Invariants

public enum SwipeArcadeConstants {
    public static let schemaVersion: String = "selfware.swipe_arcade_productivity.v1"

    /// Razor-mitered `0pt` folio plate corners (zero rounded cards).
    public static let plateCornerRadiusPt: Int = 0

    /// Micro-chamfered `2pt` letterpress stamp/button/tile corners (zero rounded pills).
    public static let stampCornerRadiusPt: Int = 2

    /// Hard upper bound across every shape in the Swipe-Arcade & Productivity Studio (`<= 2pt`).
    public static let maxAllowedCornerRadiusPt: Int = 2

    /// Sharp `1pt` architectural frame border stroke.
    public static let frameBorderWidthPt: Int = 1

    /// Hard zero-blur `2pt` letterpress / intaglio offset shadow.
    public static let letterpressShadowOffsetPt: Int = 2

    /// Strict WCAG 2.1 AAA contrast threshold enforced on all text, stamps, and 2048 tile plates.
    public static let minWcagAaaContrast: Double = 7.0

    /// Responsive 2-column Folio Spread width threshold on iPadOS (`>= 600pt`).
    public static let tabletFolioSpreadBreakpointPt: CGFloat = 600.0

    /// Minimum drag displacement in points before classifying a 4-way cardinal swipe.
    public static let minSwipeThresholdPt: CGFloat = 24.0

    /// Sovereign zero-ads, zero-lootboxes, zero-cloud-egress invariants.
    public static let cloudEgressBytes: Int64 = 0
    public static let adsCount: Int = 0
    public static let lootboxCount: Int = 0

    public static let sovereignZeroSeal: String = "0 Ads / 0 Lootboxes / 0 B Cloud Egress"
    public static let shippedModelMixPipeline: String =
        "Silero-VAD -> Whisper-Tiny -> FunctionGemma-270M -> Qwen3.5-0.8B-Q4_K_M"

    // Canonical top-level Studio shell & tab identifiers (shared 1:1 with Android Compose testTags)
    public static let idStudioSheet: String = "swipe_arcade_studio_sheet"
    public static let idScrollView: String = "swipe_arcade_scroll_view"
    public static let idCloseBtn: String = "swipe_arcade_close_btn"
    public static let idEditionToggleBtn: String = "swipe_arcade_edition_toggle_btn"
    public static let idTabDodgeBtn: String = "swipe_arcade_tab_dodge_btn"
    public static let idTab2048Btn: String = "swipe_arcade_tab_2048_btn"
    public static let idTabTriageBtn: String = "swipe_arcade_tab_triage_btn"
    public static let idTabCatalogBtn: String = "swipe_arcade_tab_catalog_btn"

    // Fox Lane Dodge (3-Lane Swipe-to-Avoid Obstacle Runner)
    public static let idFoxDodgeCanvas: String = "fox_dodge_canvas"
    public static let idFoxDodgeLeftBtn: String = "fox_dodge_left_btn"
    public static let idFoxDodgeStayBtn: String = "fox_dodge_stay_btn"
    public static let idFoxDodgeRightBtn: String = "fox_dodge_right_btn"
    public static let idFoxDodgeJumpBtn: String = "fox_dodge_jump_btn"
    public static let idFoxDodgeDuckBtn: String = "fox_dodge_duck_btn"
    public static let idFoxDodgeResetBtn: String = "fox_dodge_reset_btn"

    // Vellum 2048 Press (4x4 Swipe-to-Merge Puzzle with 1-tap Undo)
    public static let idVellum2048Board: String = "vellum_2048_board"
    public static let idVellum2048LeftBtn: String = "vellum_2048_left_btn"
    public static let idVellum2048UpBtn: String = "vellum_2048_up_btn"
    public static let idVellum2048DownBtn: String = "vellum_2048_down_btn"
    public static let idVellum2048RightBtn: String = "vellum_2048_right_btn"
    public static let idVellum2048UndoBtn: String = "vellum_2048_undo_btn"

    // Inbox Zero 4-Way Swipe Triage & FSRS Productivity Deck
    public static let idTriageActiveCard: String = "triage_active_card"
    public static let idTriageSwipeDoneBtn: String = "triage_swipe_done_btn"
    public static let idTriageSwipeSnoozeBtn: String = "triage_swipe_snooze_btn"
    public static let idTriageSwipeAiDraftBtn: String = "triage_swipe_ai_draft_btn"
    public static let idTriageSwipeUndoBtn: String = "triage_swipe_undo_btn"

    // 8-App Sovereign Arcade & Productivity Catalog + Local Model-Mix Matrix
    public static let id8AppCatalogCard: String = "swipe_arcade_8app_catalog_card"

    public static let allCanonicalIds: [String] = [
        idStudioSheet,
        idScrollView,
        idCloseBtn,
        idEditionToggleBtn,
        idTabDodgeBtn,
        idTab2048Btn,
        idTabTriageBtn,
        idTabCatalogBtn,
        idFoxDodgeCanvas,
        idFoxDodgeLeftBtn,
        idFoxDodgeStayBtn,
        idFoxDodgeRightBtn,
        idFoxDodgeJumpBtn,
        idFoxDodgeDuckBtn,
        idFoxDodgeResetBtn,
        idVellum2048Board,
        idVellum2048LeftBtn,
        idVellum2048UpBtn,
        idVellum2048DownBtn,
        idVellum2048RightBtn,
        idVellum2048UndoBtn,
        idTriageActiveCard,
        idTriageSwipeDoneBtn,
        idTriageSwipeSnoozeBtn,
        idTriageSwipeAiDraftBtn,
        idTriageSwipeUndoBtn,
        id8AppCatalogCard,
    ]
}

// MARK: - 2. Studio Tabs, Cardinal Gesture Classifier & Deterministic 64-Bit RNG

public enum SwipeArcadeTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case foxDodge = "fox_dodge"
    case vellum2048 = "vellum_2048"
    case inboxTriage = "inbox_triage"
    case famousCatalog = "famous_catalog"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var title: String {
        switch self {
        case .foxDodge: return "Fox Lane Dodge"
        case .vellum2048: return "Vellum 2048 Press"
        case .inboxTriage: return "Inbox Zero Triage"
        case .famousCatalog: return "8-App Sovereign Folio"
        }
    }

    public var shortStamp: String {
        switch self {
        case .foxDodge: return "FOX DODGE"
        case .vellum2048: return "2048 PRESS"
        case .inboxTriage: return "INBOX ZERO"
        case .famousCatalog: return "8-APP FOLIO"
        }
    }

    public var folioCode: String {
        switch self {
        case .foxDodge: return "PLATE I · ARCADE RUNNER"
        case .vellum2048: return "PLATE II · NUMBER PRESS"
        case .inboxTriage: return "PLATE III · 4-WAY TRIAGE"
        case .famousCatalog: return "PLATE IV · MODEL-MIX LEDGER"
        }
    }

    public var accessibilityId: String {
        switch self {
        case .foxDodge: return SwipeArcadeConstants.idTabDodgeBtn
        case .vellum2048: return SwipeArcadeConstants.idTab2048Btn
        case .inboxTriage: return SwipeArcadeConstants.idTabTriageBtn
        case .famousCatalog: return SwipeArcadeConstants.idTabCatalogBtn
        }
    }

    public var sfSymbol: String {
        switch self {
        case .foxDodge: return "figure.run"
        case .vellum2048: return "square.grid.4x3.fill"
        case .inboxTriage: return "tray.full.fill"
        case .famousCatalog: return "square.grid.2x2.fill"
        }
    }
}

public enum SwipeCardinalDirection: String, CaseIterable, Codable, Hashable, Sendable {
    case left = "left"
    case right = "right"
    case up = "up"
    case down = "down"
}

public enum SwipeVectorClassifier {
    /// Classifies a 2D drag vector `(dx, dy)` (screen Y pointing downward) into one of 4 cardinal
    /// swipe directions, or `nil` when dominant displacement is below `threshold`.
    public static func classify(
        dx: CGFloat,
        dy: CGFloat,
        threshold: CGFloat = SwipeArcadeConstants.minSwipeThresholdPt
    ) -> SwipeCardinalDirection? {
        guard dx.isFinite, dy.isFinite else { return nil }
        let safeThreshold = max(1.0, threshold)
        let ax = abs(dx)
        let ay = abs(dy)
        guard max(ax, ay) >= safeThreshold else { return nil }
        if ax >= ay {
            return dx >= 0 ? .right : .left
        } else {
            return dy < 0 ? .up : .down
        }
    }
}

/// Bit-exact XorShift64* deterministic PRNG shared 1:1 with Android `SwipeArcadeRng`.
public enum SwipeArcadeRng {
    public static let defaultDodgeSeed: UInt64 = 0x5E1F_F048_2026_0917
    public static let default2048Seed: UInt64 = 0x2048_F011_0000_0917

    public static func nextU64(_ state: UInt64) -> (nextState: UInt64, value: UInt64) {
        var x = (state == 0) ? 0x9E37_79B9_7F4A_7C15 : state
        x ^= (x >> 12)
        x ^= (x << 25)
        x ^= (x >> 27)
        let value = x &* 0x2545_F491_4F6C_DD1D
        return (x, value)
    }

    public static func nextInt(_ state: UInt64, bound: Int) -> (nextState: UInt64, index: Int) {
        precondition(bound > 0, "bound must be > 0")
        let (nextState, raw) = nextU64(state)
        return (nextState, Int(raw % UInt64(bound)))
    }
}

// MARK: - 3. Neo-Archival Day & Nocturne Intaglio Night Palette + WCAG AAA 2048 Tile Plates

public struct Vellum2048TilePigment: Equatable, Hashable, Sendable {
    public let value: Int
    public let fillHex: String
    public let foregroundHex: String
    public let borderHex: String
    public let labelStamp: String

    public init(
        value: Int,
        fillHex: String,
        foregroundHex: String,
        borderHex: String,
        labelStamp: String
    ) {
        self.value = value
        self.fillHex = fillHex
        self.foregroundHex = foregroundHex
        self.borderHex = borderHex
        self.labelStamp = labelStamp
    }

    public var fillColor: Color { KaleidoColorMath.swiftUIColor(fillHex) }
    public var foregroundColor: Color { KaleidoColorMath.swiftUIColor(foregroundHex) }
    public var borderColor: Color { KaleidoColorMath.swiftUIColor(borderHex) }

    public var wcagContrastRatio: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: foregroundHex, backgroundHex: fillHex)
    }

    public var isWcagAaaCompliant: Bool {
        wcagContrastRatio >= SwipeArcadeConstants.minWcagAaaContrast
    }
}

public struct SwipeArcadePalette: Equatable, Hashable, Sendable {
    public static let canonicalTileValues: [Int] = [0, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048]

    public let editionMode: KaleidoEditionMode
    public let tokens: KaleidoPaletteTokens

    public init(editionMode: KaleidoEditionMode, tokens: KaleidoPaletteTokens) {
        self.editionMode = editionMode
        self.tokens = tokens
    }

    public var bgCanvasHex: String { tokens.canvasHex }
    public var bgPlateHex: String { tokens.plateHex }
    public var bgWellHex: String { tokens.wellHex }
    public var primaryInkHex: String { tokens.primaryInkHex }
    public var secondaryInkHex: String { tokens.secondaryInkHex }
    public var frameHex: String { tokens.frameHex }
    public var shadowHex: String { tokens.shadowHex }
    public var cinnabarOrEmberHex: String { tokens.foxSealHex }
    public var prussianOrGoldHex: String {
        editionMode.isNight ? tokens.brassOrLumenGoldHex : tokens.cobaltOrUltramarineHex
    }
    public var verdigrisOrCeladonHex: String { tokens.verdigrisOrCeladonHex }
    public var activeStampFillHex: String { tokens.activeStampFillHex }
    public var onActiveStampHex: String { tokens.onActiveStampHex }

    public var bgCanvas: Color { tokens.canvasColor }
    public var bgPlate: Color { tokens.plateColor }
    public var bgWell: Color { tokens.wellColor }
    public var primaryInk: Color { tokens.primaryInkColor }
    public var secondaryInk: Color { tokens.secondaryInkColor }
    public var frameBorder: Color { tokens.frameColor }
    public var shadowInk: Color { tokens.shadowColor }
    public var cinnabarOrEmber: Color { tokens.foxSealColor }
    public var prussianOrGold: Color { KaleidoColorMath.swiftUIColor(prussianOrGoldHex) }
    public var verdigrisOrCeladon: Color { tokens.verdigrisOrCeladonColor }
    public var brassOrCobaltAccent: Color { tokens.brassOrLumenGoldColor }
    public var activeStampFill: Color { tokens.activeStampFillColor }
    public var onActiveStamp: Color { tokens.onActiveStampColor }

    public var plateCornerRadiusPt: Int { SwipeArcadeConstants.plateCornerRadiusPt }
    public var stampCornerRadiusPt: Int { SwipeArcadeConstants.stampCornerRadiusPt }
    public var maxCornerRadiusPt: Int { SwipeArcadeConstants.maxAllowedCornerRadiusPt }

    /// Distinct Kaleido E-Ink / Nocturne Intaglio pigment plate for every 2048 tile tier.
    /// Every tier satisfies `wcagContrastRatio(foregroundHex, fillHex) >= 7.0:1` (WCAG 2.1 AAA).
    public func tilePigment(_ value: Int) -> Vellum2048TilePigment {
        if !editionMode.isNight {
            switch value {
            case 0: return Vellum2048TilePigment(value: 0, fillHex: "#EFE9DC", foregroundHex: "#3D3932", borderHex: "#1B1917", labelStamp: "EMPTY")
            case 2: return Vellum2048TilePigment(value: 2, fillHex: "#FAF7F0", foregroundHex: "#161513", borderHex: "#1B1917", labelStamp: "FOLIO II")
            case 4: return Vellum2048TilePigment(value: 4, fillHex: "#F3EBD8", foregroundHex: "#161513", borderHex: "#6E4B11", labelStamp: "BUFF IV")
            case 8: return Vellum2048TilePigment(value: 8, fillHex: "#E3EEF4", foregroundHex: "#161513", borderHex: "#19445C", labelStamp: "COBALT VIII")
            case 16: return Vellum2048TilePigment(value: 16, fillHex: "#E0EFEA", foregroundHex: "#161513", borderHex: "#1E5647", labelStamp: "PATINA XVI")
            case 32: return Vellum2048TilePigment(value: 32, fillHex: "#F6E2DC", foregroundHex: "#161513", borderHex: "#A62B22", labelStamp: "BLOT XXXII")
            case 64: return Vellum2048TilePigment(value: 64, fillHex: "#8E2018", foregroundHex: "#FAF7F0", borderHex: "#1B1917", labelStamp: "WAX LXIV")
            case 128: return Vellum2048TilePigment(value: 128, fillHex: "#1E5647", foregroundHex: "#FAF7F0", borderHex: "#1B1917", labelStamp: "SEAL 128")
            case 256: return Vellum2048TilePigment(value: 256, fillHex: "#19445C", foregroundHex: "#FAF7F0", borderHex: "#1B1917", labelStamp: "PRUSSIAN 256")
            case 512: return Vellum2048TilePigment(value: 512, fillHex: "#6E4B11", foregroundHex: "#FAF7F0", borderHex: "#1B1917", labelStamp: "BULLION 512")
            case 1024: return Vellum2048TilePigment(value: 1024, fillHex: "#382452", foregroundHex: "#FAF7F0", borderHex: "#1B1917", labelStamp: "IMPERIAL 1K")
            default: return Vellum2048TilePigment(value: value, fillHex: "#161513", foregroundHex: "#FAF7F0", borderHex: "#A62B22", labelStamp: "CROWN 2048")
            }
        } else {
            switch value {
            case 0: return Vellum2048TilePigment(value: 0, fillHex: "#121512", foregroundHex: "#BDB5A2", borderHex: "#7A6C4D", labelStamp: "EMPTY")
            case 2: return Vellum2048TilePigment(value: 2, fillHex: "#171A17", foregroundHex: "#ECE6D8", borderHex: "#7A6C4D", labelStamp: "SLATE II")
            case 4: return Vellum2048TilePigment(value: 4, fillHex: "#211E15", foregroundHex: "#ECE6D8", borderHex: "#DFB45A", labelStamp: "UMBER IV")
            case 8: return Vellum2048TilePigment(value: 8, fillHex: "#142029", foregroundHex: "#ECE6D8", borderHex: "#85B2D6", labelStamp: "LUNAR VIII")
            case 16: return Vellum2048TilePigment(value: 16, fillHex: "#13231F", foregroundHex: "#ECE6D8", borderHex: "#72BEAA", labelStamp: "CELADON XVI")
            case 32: return Vellum2048TilePigment(value: 32, fillHex: "#281714", foregroundHex: "#ECE6D8", borderHex: "#E06D58", labelStamp: "EMBER XXXII")
            case 64: return Vellum2048TilePigment(value: 64, fillHex: "#EA8B78", foregroundHex: "#070807", borderHex: "#ECE6D8", labelStamp: "CORAL LXIV")
            case 128: return Vellum2048TilePigment(value: 128, fillHex: "#72BEAA", foregroundHex: "#070807", borderHex: "#ECE6D8", labelStamp: "PATINA 128")
            case 256: return Vellum2048TilePigment(value: 256, fillHex: "#85B2D6", foregroundHex: "#070807", borderHex: "#ECE6D8", labelStamp: "COBALT 256")
            case 512: return Vellum2048TilePigment(value: 512, fillHex: "#DFB45A", foregroundHex: "#070807", borderHex: "#ECE6D8", labelStamp: "GOLD 512")
            case 1024: return Vellum2048TilePigment(value: 1024, fillHex: "#EDD08A", foregroundHex: "#070807", borderHex: "#ECE6D8", labelStamp: "ELECTRUM 1K")
            default: return Vellum2048TilePigment(value: value, fillHex: "#ECE6D8", foregroundHex: "#101210", borderHex: "#DFB45A", labelStamp: "CROWN 2048")
            }
        }
    }

    public var canonical2048Tiers: [Vellum2048TilePigment] {
        Self.canonicalTileValues.map { tilePigment($0) }
    }

    public var minimumAllSurfaceTextContrast: Double {
        let baseMin = tokens.minimumTextContrastRatio
        let tileMin = canonical2048Tiers.map(\.wcagContrastRatio).min() ?? 1.0
        return min(baseMin, tileMin)
    }

    public var isWcagAaaCompliant: Bool {
        tokens.isWcagAaaCompliant
            && minimumAllSurfaceTextContrast >= SwipeArcadeConstants.minWcagAaaContrast
            && maxCornerRadiusPt <= SwipeArcadeConstants.maxAllowedCornerRadiusPt
    }

    public static func resolve(mode: KaleidoEditionMode) -> SwipeArcadePalette {
        SwipeArcadePalette(
            editionMode: mode,
            tokens: KaleidoPaletteTokens.resolve(
                mode: mode,
                subPlate: .florentineLetterpress
            )
        )
    }
}

// MARK: - 4. Pure Deterministic State Machine 1: `FoxLaneDodgeState` (3-Lane Swipe-to-Avoid)

public enum FoxRunnerStance: String, CaseIterable, Codable, Hashable, Sendable {
    case run = "run"
    case jump = "jump"
    case duck = "duck"

    public var badgeLabel: String {
        switch self {
        case .run: return "STRIDE"
        case .jump: return "VAULT JUMP"
        case .duck: return "LOW DUCK"
        }
    }
}

public enum FoxTrackEntityKind: String, CaseIterable, Codable, Hashable, Sendable {
    case lowBarrier = "low_barrier"
    case highArch = "high_arch"
    case fullPillar = "full_pillar"
    case waxSealBonus = "wax_seal_bonus"

    public var displayTitle: String {
        switch self {
        case .lowBarrier: return "LOW BARRIER"
        case .highArch: return "HIGH ARCH"
        case .fullPillar: return "FULL PILLAR"
        case .waxSealBonus: return "WAX SEAL BONUS"
        }
    }

    public var isHostile: Bool {
        self != .waxSealBonus
    }
}

public enum FoxDodgeAction: String, CaseIterable, Codable, Hashable, Sendable {
    case moveLeft = "move_left"
    case stay = "stay"
    case moveRight = "move_right"
    case jump = "jump"
    case duck = "duck"
    case reset = "reset"
}

public struct FoxTrackEntity: Equatable, Hashable, Identifiable, Sendable {
    public let id: Int
    public let lane: Int
    public let row: Int
    public let kind: FoxTrackEntityKind

    public init(id: Int, lane: Int, row: Int, kind: FoxTrackEntityKind) {
        self.id = id
        self.lane = lane
        self.row = row
        self.kind = kind
    }
}

public struct FoxLaneDodgeState: Equatable, Hashable, Sendable {
    public static let laneCount: Int = 3
    public static let trackRows: Int = 6
    public static let runnerRow: Int = 5
    public static let initialShields: Int = 3
    public static let maxComboCap: Int = 8
    public static let laneLabels: [String] = ["I · PORT", "II · MERIDIAN", "III · STARBOARD"]

    public let seed: UInt64
    public let rngState: UInt64
    public let nextEntityId: Int
    public let tick: Int
    public let lane: Int
    public let stance: FoxRunnerStance
    public let entities: [FoxTrackEntity]
    public let score: Int
    public let combo: Int
    public let maxCombo: Int
    public let shields: Int
    public let avoidedCount: Int
    public let sealsCollected: Int
    public let collisionsCount: Int
    public let isGameOver: Bool
    public let lastEventBanner: String

    public var formattedCombo: String { "\(combo)x" }
    public var cloudEgressBytes: Int64 { SwipeArcadeConstants.cloudEgressBytes }

    public func apply(_ action: FoxDodgeAction) -> FoxLaneDodgeState {
        switch action {
        case .moveLeft:
            return step(targetLane: max(0, lane - 1), nextStance: .run)
        case .stay:
            return step(targetLane: lane, nextStance: .run)
        case .moveRight:
            return step(targetLane: min(Self.laneCount - 1, lane + 1), nextStance: .run)
        case .jump:
            return step(targetLane: lane, nextStance: .jump)
        case .duck:
            return step(targetLane: lane, nextStance: .duck)
        case .reset:
            return Self.initial(seed: seed)
        }
    }

    public func applySwipe(_ direction: SwipeCardinalDirection) -> FoxLaneDodgeState {
        switch direction {
        case .left: return apply(.moveLeft)
        case .right: return apply(.moveRight)
        case .up: return apply(.jump)
        case .down: return apply(.duck)
        }
    }

    public func swipeLeft() -> FoxLaneDodgeState { apply(.moveLeft) }
    public func stay() -> FoxLaneDodgeState { apply(.stay) }
    public func swipeRight() -> FoxLaneDodgeState { apply(.moveRight) }
    public func jump() -> FoxLaneDodgeState { apply(.jump) }
    public func duck() -> FoxLaneDodgeState { apply(.duck) }
    public func reset(newSeed: UInt64? = nil) -> FoxLaneDodgeState {
        Self.initial(seed: newSeed ?? seed)
    }

    private func step(targetLane: Int, nextStance: FoxRunnerStance) -> FoxLaneDodgeState {
        if isGameOver {
            return FoxLaneDodgeState(
                seed: seed,
                rngState: rngState,
                nextEntityId: nextEntityId,
                tick: tick,
                lane: lane,
                stance: stance,
                entities: entities,
                score: score,
                combo: combo,
                maxCombo: maxCombo,
                shields: shields,
                avoidedCount: avoidedCount,
                sealsCollected: sealsCollected,
                collisionsCount: collisionsCount,
                isGameOver: true,
                lastEventBanner: "RUN ENDED · TAP RESET FOR NEW FOLIO TRACK"
            )
        }

        let clampedLane = min(Self.laneCount - 1, max(0, targetLane))
        let advanced = entities.map {
            FoxTrackEntity(id: $0.id, lane: $0.lane, row: $0.row + 1, kind: $0.kind)
        }
        let atRunnerLine = advanced.filter { $0.row == Self.runnerRow }
        var remainingOnTrack = advanced.filter { $0.row >= 0 && $0.row < Self.runnerRow }

        var nextScore = score
        var nextCombo = combo
        var nextMaxCombo = maxCombo
        var nextShields = shields
        var nextAvoided = avoidedCount
        var nextSeals = sealsCollected
        var nextCollisions = collisionsCount
        var hitThisTick = false
        var eventSummary: String?

        for entity in atRunnerLine where entity.lane == clampedLane {
            switch entity.kind {
            case .waxSealBonus:
                nextCombo = min(Self.maxComboCap, nextCombo + 1)
                nextMaxCombo = max(nextMaxCombo, nextCombo)
                let bonus = 50 * nextCombo
                nextScore += bonus
                nextSeals += 1
                eventSummary = "WAX SEAL COLLECTED (+\(bonus) · \(nextCombo)x)"

            case .lowBarrier:
                if nextStance == .jump {
                    nextCombo = min(Self.maxComboCap, nextCombo + 1)
                    nextMaxCombo = max(nextMaxCombo, nextCombo)
                    let pts = 25 * nextCombo
                    nextScore += pts
                    nextAvoided += 1
                    eventSummary = "VAULTED LOW BARRIER (+\(pts) · \(nextCombo)x)"
                } else {
                    hitThisTick = true
                    nextShields = max(0, nextShields - 1)
                    nextCollisions += 1
                    nextCombo = 1
                    eventSummary = "HIT LOW BARRIER · SWIPE UP TO JUMP"
                }

            case .highArch:
                if nextStance == .duck {
                    nextCombo = min(Self.maxComboCap, nextCombo + 1)
                    nextMaxCombo = max(nextMaxCombo, nextCombo)
                    let pts = 25 * nextCombo
                    nextScore += pts
                    nextAvoided += 1
                    eventSummary = "DUCKED HIGH ARCH (+\(pts) · \(nextCombo)x)"
                } else {
                    hitThisTick = true
                    nextShields = max(0, nextShields - 1)
                    nextCollisions += 1
                    nextCombo = 1
                    eventSummary = "HIT HIGH ARCH · SWIPE DOWN TO DUCK"
                }

            case .fullPillar:
                hitThisTick = true
                nextShields = max(0, nextShields - 1)
                nextCollisions += 1
                nextCombo = 1
                eventSummary = "STRUCK FULL PILLAR · SWIPE LEFT/RIGHT"
            }
        }

        let offLaneHostiles = atRunnerLine.filter { $0.lane != clampedLane && $0.kind.isHostile }
        if !offLaneHostiles.isEmpty {
            nextAvoided += offLaneHostiles.count
            if !hitThisTick {
                nextCombo = min(Self.maxComboCap, nextCombo + 1)
                nextMaxCombo = max(nextMaxCombo, nextCombo)
                let dodgePts = 15 * offLaneHostiles.count * nextCombo
                nextScore += dodgePts
                if eventSummary == nil {
                    eventSummary = "DODGED \(offLaneHostiles[0].kind.displayTitle) (+\(dodgePts) · \(nextCombo)x)"
                }
            }
        }

        if !hitThisTick {
            nextScore += 10 * nextCombo
        }

        let nextGameOver = nextShields <= 0
        if nextGameOver {
            eventSummary = "SHIELDS DEPLETED · FINAL SCORE \(nextScore)"
        } else if eventSummary == nil {
            let laneRoman = Self.laneLabels[clampedLane]
            eventSummary = "LANE \(laneRoman) · \(nextStance.badgeLabel) (\(nextCombo)x)"
        }

        var rng = rngState
        var nextId = nextEntityId
        if !nextGameOver {
            let spawned = Self.spawnHorizonWave(rngState: rng, startId: nextId, tickIndex: tick + 1)
            rng = spawned.rng
            nextId = spawned.nextId
            remainingOnTrack.append(contentsOf: spawned.entities)
        }

        let sortedTrack = remainingOnTrack.sorted {
            if $0.row != $1.row { return $0.row < $1.row }
            return $0.lane < $1.lane
        }

        return FoxLaneDodgeState(
            seed: seed,
            rngState: rng,
            nextEntityId: nextId,
            tick: tick + 1,
            lane: clampedLane,
            stance: nextStance,
            entities: sortedTrack,
            score: nextScore,
            combo: nextCombo,
            maxCombo: nextMaxCombo,
            shields: nextShields,
            avoidedCount: nextAvoided,
            sealsCollected: nextSeals,
            collisionsCount: nextCollisions,
            isGameOver: nextGameOver,
            lastEventBanner: eventSummary ?? "READY"
        )
    }

    private static func spawnHorizonWave(
        rngState: UInt64,
        startId: Int,
        tickIndex: Int
    ) -> (rng: UInt64, nextId: Int, entities: [FoxTrackEntity]) {
        var rng = rngState
        var id = startId
        var spawned: [FoxTrackEntity] = []

        let r1 = SwipeArcadeRng.nextInt(rng, bound: laneCount)
        rng = r1.nextState
        let primaryLane = r1.index

        let r2 = SwipeArcadeRng.nextInt(rng, bound: 100)
        rng = r2.nextState
        let kindRoll = r2.index

        let primaryKind: FoxTrackEntityKind
        if kindRoll < 30 {
            primaryKind = .lowBarrier
        } else if kindRoll < 58 {
            primaryKind = .highArch
        } else if kindRoll < 82 {
            primaryKind = .fullPillar
        } else {
            primaryKind = .waxSealBonus
        }
        spawned.append(FoxTrackEntity(id: id, lane: primaryLane, row: 0, kind: primaryKind))
        id += 1

        if tickIndex % 2 == 0 {
            let r3 = SwipeArcadeRng.nextInt(rng, bound: 2)
            rng = r3.nextState
            let secondaryLane = (primaryLane + 1 + r3.index) % laneCount
            let r4 = SwipeArcadeRng.nextInt(rng, bound: 100)
            rng = r4.nextState
            let secondaryKind: FoxTrackEntityKind
            if r4.index < 40 {
                secondaryKind = .waxSealBonus
            } else if r4.index < 70 {
                secondaryKind = .lowBarrier
            } else {
                secondaryKind = .highArch
            }
            spawned.append(FoxTrackEntity(id: id, lane: secondaryLane, row: 0, kind: secondaryKind))
            id += 1
        }

        return (rng, id, spawned)
    }

    public static func initial(seed: UInt64 = SwipeArcadeRng.defaultDodgeSeed) -> FoxLaneDodgeState {
        var rng = seed
        var nextId = 1
        var openingEntities: [FoxTrackEntity] = []
        for presetRow in [3, 2, 1, 0] {
            let wave = spawnHorizonWave(rngState: rng, startId: nextId, tickIndex: 4 - presetRow)
            rng = wave.rng
            nextId = wave.nextId
            for e in wave.entities {
                openingEntities.append(
                    FoxTrackEntity(id: e.id, lane: e.lane, row: presetRow, kind: e.kind)
                )
            }
        }
        let sorted = openingEntities.sorted {
            if $0.row != $1.row { return $0.row < $1.row }
            return $0.lane < $1.lane
        }
        return FoxLaneDodgeState(
            seed: seed,
            rngState: rng,
            nextEntityId: nextId,
            tick: 0,
            lane: 1,
            stance: .run,
            entities: sorted,
            score: 0,
            combo: 1,
            maxCombo: 1,
            shields: initialShields,
            avoidedCount: 0,
            sealsCollected: 0,
            collisionsCount: 0,
            isGameOver: false,
            lastEventBanner: "READY · LANE II MERIDIAN · SWIPE OR TAP"
        )
    }

    public static func fixture(
        lane: Int = 1,
        shields: Int = initialShields,
        combo: Int = 1,
        score: Int = 0,
        entities: [FoxTrackEntity],
        seed: UInt64 = SwipeArcadeRng.defaultDodgeSeed
    ) -> FoxLaneDodgeState {
        let clampedCombo = min(maxComboCap, max(1, combo))
        let maxId = entities.map(\.id).max() ?? 0
        return FoxLaneDodgeState(
            seed: seed,
            rngState: seed,
            nextEntityId: maxId + 1,
            tick: 0,
            lane: min(laneCount - 1, max(0, lane)),
            stance: .run,
            entities: entities,
            score: score,
            combo: clampedCombo,
            maxCombo: clampedCombo,
            shields: max(0, shields),
            avoidedCount: 0,
            sealsCollected: 0,
            collisionsCount: 0,
            isGameOver: shields <= 0,
            lastEventBanner: "FIXTURE READY"
        )
    }
}

// MARK: - 5. Pure Deterministic State Machine 2: `Vellum2048State` (4x4 Merge + 1-Tap Undo)

public enum SwipeDirection2048: String, CaseIterable, Codable, Hashable, Sendable {
    case left = "left"
    case up = "up"
    case down = "down"
    case right = "right"

    public var label: String { rawValue.uppercased() }

    public static func fromCardinal(_ cardinal: SwipeCardinalDirection) -> SwipeDirection2048 {
        switch cardinal {
        case .left: return .left
        case .up: return .up
        case .down: return .down
        case .right: return .right
        }
    }
}

public struct Vellum2048Snapshot: Equatable, Hashable, Sendable {
    public let grid: [Int]
    public let score: Int
    public let rngState: UInt64
    public let moveCount: Int
}

public struct Vellum2048State: Equatable, Hashable, Sendable {
    public static let boardSide: Int = 4
    public static let boardCellCount: Int = 16
    public static let maxUndoDepth: Int = 32

    public let seed: UInt64
    public let rngState: UInt64
    public let grid: [Int]
    public let score: Int
    public let bestScore: Int
    public let moveCount: Int
    public let undoCount: Int
    public let undoStack: [Vellum2048Snapshot]
    public let lastMergedGain: Int
    public let statusStamp: String

    public init(
        seed: UInt64,
        rngState: UInt64,
        grid: [Int],
        score: Int,
        bestScore: Int,
        moveCount: Int,
        undoCount: Int,
        undoStack: [Vellum2048Snapshot],
        lastMergedGain: Int,
        statusStamp: String
    ) {
        precondition(grid.count == Self.boardCellCount, "Vellum 2048 grid must have exactly 16 cells")
        self.seed = seed
        self.rngState = rngState
        self.grid = grid
        self.score = score
        self.bestScore = bestScore
        self.moveCount = moveCount
        self.undoCount = undoCount
        self.undoStack = undoStack
        self.lastMergedGain = lastMergedGain
        self.statusStamp = statusStamp
    }

    public var highestTile: Int { grid.max() ?? 0 }
    public var hasWon2048: Bool { highestTile >= 2048 }
    public var canUndo: Bool { !undoStack.isEmpty }
    public var isGameOver: Bool { !Self.hasAnyValidMove(grid) }
    public var cloudEgressBytes: Int64 { SwipeArcadeConstants.cloudEgressBytes }

    public func tileAt(row: Int, col: Int) -> Int {
        grid[row * Self.boardSide + col]
    }

    public func swipe(_ direction: SwipeDirection2048, spawnNewTile: Bool = true) -> Vellum2048State {
        let (mergedGrid, gain) = Self.slideAndMergeBoard(grid, direction: direction)
        if mergedGrid == grid {
            return Vellum2048State(
                seed: seed,
                rngState: rngState,
                grid: grid,
                score: score,
                bestScore: bestScore,
                moveCount: moveCount,
                undoCount: undoCount,
                undoStack: undoStack,
                lastMergedGain: 0,
                statusStamp: "NO SHIFT (\(direction.label)) · TRY ANOTHER VECTOR"
            )
        }

        let snapshot = Vellum2048Snapshot(
            grid: grid,
            score: score,
            rngState: rngState,
            moveCount: moveCount
        )
        let nextUndoStack = Array((undoStack + [snapshot]).suffix(Self.maxUndoDepth))

        var nextRng = rngState
        var finalGrid = mergedGrid
        if spawnNewTile {
            let spawned = Self.spawnTileDeterministically(mergedGrid, rngState: nextRng)
            finalGrid = spawned.grid
            nextRng = spawned.rng
        }

        let nextScore = score + gain
        let nextBest = max(bestScore, nextScore)
        let peak = finalGrid.max() ?? 0
        let nextStatus: String
        if peak >= 2048 {
            nextStatus = "FOLIO 2048 CROWN FORGED (+\(gain))"
        } else if !Self.hasAnyValidMove(finalGrid) {
            nextStatus = "PRESS LOCKED · TAP UNDO TO REWIND"
        } else if gain > 0 {
            nextStatus = "MERGED +\(gain) · PEAK \(peak)"
        } else {
            nextStatus = "SHIFTED \(direction.label) · PEAK \(peak)"
        }

        return Vellum2048State(
            seed: seed,
            rngState: nextRng,
            grid: finalGrid,
            score: nextScore,
            bestScore: nextBest,
            moveCount: moveCount + 1,
            undoCount: undoCount,
            undoStack: nextUndoStack,
            lastMergedGain: gain,
            statusStamp: nextStatus
        )
    }

    public func applyCardinalSwipe(_ cardinal: SwipeCardinalDirection) -> Vellum2048State {
        swipe(SwipeDirection2048.fromCardinal(cardinal))
    }

    public func undo() -> Vellum2048State {
        guard let prev = undoStack.last else {
            return Vellum2048State(
                seed: seed,
                rngState: rngState,
                grid: grid,
                score: score,
                bestScore: bestScore,
                moveCount: moveCount,
                undoCount: undoCount,
                undoStack: undoStack,
                lastMergedGain: 0,
                statusStamp: "UNDO STACK EMPTY"
            )
        }
        return Vellum2048State(
            seed: seed,
            rngState: prev.rngState,
            grid: prev.grid,
            score: prev.score,
            bestScore: bestScore,
            moveCount: prev.moveCount,
            undoCount: undoCount + 1,
            undoStack: Array(undoStack.dropLast()),
            lastMergedGain: 0,
            statusStamp: "REWIND COMPLETE · RESTORED MOVE #\(prev.moveCount)"
        )
    }

    public func reset(newSeed: UInt64? = nil) -> Vellum2048State {
        Self.initial(seed: newSeed ?? seed, carryBestScore: bestScore)
    }

    /// Pure 1D 2048 line slide-and-single-merge toward index 0.
    public static func mergeLineLeft(_ line: [Int]) -> (line: [Int], gain: Int) {
        let nonZero = line.filter { $0 > 0 }
        var result: [Int] = []
        result.reserveCapacity(boardSide)
        var gain = 0
        var i = 0
        while i < nonZero.count {
            if i + 1 < nonZero.count && nonZero[i] == nonZero[i + 1] {
                let merged = nonZero[i] * 2
                result.append(merged)
                gain += merged
                i += 2
            } else {
                result.append(nonZero[i])
                i += 1
            }
        }
        while result.count < boardSide {
            result.append(0)
        }
        return (result, gain)
    }

    public static func slideAndMergeBoard(
        _ grid: [Int],
        direction: SwipeDirection2048
    ) -> (grid: [Int], gain: Int) {
        var out = Array(repeating: 0, count: boardCellCount)
        var totalGain = 0

        for idx in 0..<boardSide {
            let extracted: [Int] = (0..<boardSide).map { step in
                switch direction {
                case .left: return grid[idx * boardSide + step]
                case .right: return grid[idx * boardSide + (boardSide - 1 - step)]
                case .up: return grid[step * boardSide + idx]
                case .down: return grid[(boardSide - 1 - step) * boardSide + idx]
                }
            }
            let merged = mergeLineLeft(extracted)
            totalGain += merged.gain
            for step in 0..<boardSide {
                switch direction {
                case .left: out[idx * boardSide + step] = merged.line[step]
                case .right: out[idx * boardSide + (boardSide - 1 - step)] = merged.line[step]
                case .up: out[step * boardSide + idx] = merged.line[step]
                case .down: out[(boardSide - 1 - step) * boardSide + idx] = merged.line[step]
                }
            }
        }
        return (out, totalGain)
    }

    public static func hasAnyValidMove(_ grid: [Int]) -> Bool {
        if grid.contains(0) { return true }
        for r in 0..<boardSide {
            for c in 0..<boardSide {
                let v = grid[r * boardSide + c]
                if c + 1 < boardSide && v == grid[r * boardSide + c + 1] { return true }
                if r + 1 < boardSide && v == grid[(r + 1) * boardSide + c] { return true }
            }
        }
        return false
    }

    private static func spawnTileDeterministically(
        _ grid: [Int],
        rngState: UInt64
    ) -> (grid: [Int], rng: UInt64) {
        let emptyIndices = grid.indices.filter { grid[$0] == 0 }
        guard !emptyIndices.isEmpty else { return (grid, rngState) }
        let r1 = SwipeArcadeRng.nextInt(rngState, bound: emptyIndices.count)
        let r2 = SwipeArcadeRng.nextInt(r1.nextState, bound: 10)
        let tileValue = (r2.index == 0) ? 4 : 2
        var next = grid
        next[emptyIndices[r1.index]] = tileValue
        return (next, r2.nextState)
    }

    public static func initial(
        seed: UInt64 = SwipeArcadeRng.default2048Seed,
        carryBestScore: Int = 0
    ) -> Vellum2048State {
        let blank = Array(repeating: 0, count: boardCellCount)
        let s1 = spawnTileDeterministically(blank, rngState: seed)
        let s2 = spawnTileDeterministically(s1.grid, rngState: s1.rng)
        return Vellum2048State(
            seed: seed,
            rngState: s2.rng,
            grid: s2.grid,
            score: 0,
            bestScore: carryBestScore,
            moveCount: 0,
            undoCount: 0,
            undoStack: [],
            lastMergedGain: 0,
            statusStamp: "VELLUM 4×4 PRESS READY · SWIPE TO MERGE"
        )
    }

    public static func fromGrid(
        _ grid: [Int],
        score: Int = 0,
        seed: UInt64 = SwipeArcadeRng.default2048Seed
    ) -> Vellum2048State {
        Vellum2048State(
            seed: seed,
            rngState: seed,
            grid: grid,
            score: score,
            bestScore: score,
            moveCount: 0,
            undoCount: 0,
            undoStack: [],
            lastMergedGain: 0,
            statusStamp: "CUSTOM PRESS LOADED"
        )
    }
}

// MARK: - 6. Pure Deterministic State Machine 3: `InboxSwipeTriageState` (4-Way Triage + Local Qwen3.5-0.8B Draft)

public enum TriageSwipeDisposition: String, CaseIterable, Codable, Hashable, Sendable {
    case stampDone = "stamp_done"
    case smartSnooze = "smart_snooze"
    case localAiDraft = "local_ai_draft"
    case pinToRibbon = "pin_to_ribbon"

    public var stampLabel: String {
        switch self {
        case .stampDone: return "STAMPED DONE"
        case .smartSnooze: return "ANCHOR SNOOZED"
        case .localAiDraft: return "QWEN3.5-0.8B DRAFTED"
        case .pinToRibbon: return "TIMEBLOCK PINNED"
        }
    }
}

public struct InboxDossierCard: Equatable, Hashable, Identifiable, Sendable {
    public let id: String
    public let senderOrSource: String
    public let subjectTitle: String
    public let summaryBody: String
    public let fsrsOrPriorityBadge: String
    public let snoozeAnchorLabel: String
    public let localQwenDraftText: String
    public let modelPipelineBadge: String

    public init(
        id: String,
        senderOrSource: String,
        subjectTitle: String,
        summaryBody: String,
        fsrsOrPriorityBadge: String,
        snoozeAnchorLabel: String,
        localQwenDraftText: String,
        modelPipelineBadge: String = SwipeArcadeConstants.shippedModelMixPipeline
    ) {
        self.id = id
        self.senderOrSource = senderOrSource
        self.subjectTitle = subjectTitle
        self.summaryBody = summaryBody
        self.fsrsOrPriorityBadge = fsrsOrPriorityBadge
        self.snoozeAnchorLabel = snoozeAnchorLabel
        self.localQwenDraftText = localQwenDraftText
        self.modelPipelineBadge = modelPipelineBadge
    }

    public static let canonicalDeck: [InboxDossierCard] = [
        InboxDossierCard(
            id: "dossier_01_zdr_gate",
            senderOrSource: "SIGNAL · SUBSTRATE SECURITY BOARD",
            subjectTitle: "Sign off v0.9.17 Mobile Zero-Egress Release Ledger",
            summaryBody: "Verify all 8 tactile arcade & productivity micro-apps execute strictly on loopback GGUF/ONNX weights with 0 B cloud telemetry.",
            fsrsOrPriorityBadge: "P0 RELEASE · FSRS S=18.4d · R=96%",
            snoozeAnchorLabel: "08:30 Morning Standup Folio",
            localQwenDraftText: "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Approved: Loopback FFI & 4-bit GSQ KV residency verified across Android & iOS with zero external sockets."
        ),
        InboxDossierCard(
            id: "dossier_02_fsrs_rust_ffi",
            senderOrSource: "FSRS ANVIL · SPACED MEMORY DECK",
            subjectTitle: "Recall: Why align Android 15/16 JNI .so pages to 16 KB?",
            summaryBody: "Flashcard prompt: Explain bionic mmap() page-alignment invariant for uncompressed FunctionGemma & Whisper-Tiny native libraries.",
            fsrsOrPriorityBadge: "FSRS S=14.2d · D=4.1 · R=93%",
            snoozeAnchorLabel: "19:00 Evening FSRS Review",
            localQwenDraftText: "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Answer synthesis: 16 KB ZIP-aligned uncompressed .so segments let bionic mmap() weights directly with zero page-fault copy."
        ),
        InboxDossierCard(
            id: "dossier_03_things_timeblock",
            senderOrSource: "THINGS FOLIO · DEEP WORK RIBBON",
            subjectTitle: "Lock 90-min Horological Deep-Work Block for Kaleido E-Ink",
            summaryBody: "Protect uninterrupted afternoon craft block for WCAG AAA 7.0:1 contrast proofs and iPadOS 2-column Folio Spread.",
            fsrsOrPriorityBadge: "P1 CRAFT · FSRS S=9.6d · R=91%",
            snoozeAnchorLabel: "13:30 Observatory Bell",
            localQwenDraftText: "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Scheduled: 14:00-15:30 locked in local Timeblock Ribbon; notifications silenced via FunctionGemma-270M intent."
        ),
        InboxDossierCard(
            id: "dossier_04_voice_memo",
            senderOrSource: "VOICE MEMO · SILERO-VAD -> WHISPER-TINY",
            subjectTitle: "Transcribed 14s Cockpit Note: 1-Tap Undo Everywhere",
            summaryBody: "Every destructive or accidental swipe in 2048 Press and Inbox Triage must reverse deterministically in a single tap.",
            fsrsOrPriorityBadge: "P1 UX · FSRS S=21.0d · R=97%",
            snoozeAnchorLabel: "Tomorrow 09:00 Design Critique",
            localQwenDraftText: "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Action item logged: Bounded 32-step immutable snapshot stack wired to Vellum 2048 and Inbox Zero Undo stamps."
        ),
    ]
}

public struct InboxTriageHistoryEntry: Equatable, Hashable, Sendable {
    public let previousIndex: Int
    public let previousDoneCount: Int
    public let previousSnoozedCount: Int
    public let previousPinnedCount: Int
    public let previousDraftGeneratedCount: Int
    public let previousDraftCardId: String?
    public let previousBanner: String
    public let disposition: TriageSwipeDisposition
}

public struct InboxSwipeTriageState: Equatable, Hashable, Sendable {
    public let deck: [InboxDossierCard]
    public let activeIndex: Int
    public let doneCount: Int
    public let snoozedCount: Int
    public let pinnedCount: Int
    public let draftGeneratedCount: Int
    public let activeDraftForCardId: String?
    public let undoHistory: [InboxTriageHistoryEntry]
    public let statusBanner: String

    public var activeCard: InboxDossierCard? {
        guard activeIndex >= 0 && activeIndex < deck.count else { return nil }
        return deck[activeIndex]
    }

    public var remainingCount: Int {
        max(0, deck.count - activeIndex)
    }

    public var isInboxZero: Bool {
        activeIndex >= deck.count
    }

    public var activeLocalDraftPreview: String? {
        guard let card = activeCard, activeDraftForCardId == card.id else { return nil }
        return card.localQwenDraftText
    }

    public var canUndo: Bool { !undoHistory.isEmpty }
    public var cloudEgressBytes: Int64 { SwipeArcadeConstants.cloudEgressBytes }

    public func applyDisposition(_ disposition: TriageSwipeDisposition) -> InboxSwipeTriageState {
        guard let card = activeCard else {
            return InboxSwipeTriageState(
                deck: deck,
                activeIndex: activeIndex,
                doneCount: doneCount,
                snoozedCount: snoozedCount,
                pinnedCount: pinnedCount,
                draftGeneratedCount: draftGeneratedCount,
                activeDraftForCardId: activeDraftForCardId,
                undoHistory: undoHistory,
                statusBanner: "INBOX ZERO COMPLETE · TAP UNDO OR RESET DECK"
            )
        }

        let entry = InboxTriageHistoryEntry(
            previousIndex: activeIndex,
            previousDoneCount: doneCount,
            previousSnoozedCount: snoozedCount,
            previousPinnedCount: pinnedCount,
            previousDraftGeneratedCount: draftGeneratedCount,
            previousDraftCardId: activeDraftForCardId,
            previousBanner: statusBanner,
            disposition: disposition
        )
        let nextHistory = Array((undoHistory + [entry]).suffix(32))

        switch disposition {
        case .stampDone:
            let nextIdx = activeIndex + 1
            let banner = nextIdx >= deck.count
                ? "INBOX ZERO ACHIEVED · ALL \(deck.count) DOSSIERS TRIAGED (0 B EGRESS)"
                : "STAMPED DONE: \(String(card.subjectTitle.prefix(28)))…"
            return InboxSwipeTriageState(
                deck: deck,
                activeIndex: nextIdx,
                doneCount: doneCount + 1,
                snoozedCount: snoozedCount,
                pinnedCount: pinnedCount,
                draftGeneratedCount: draftGeneratedCount,
                activeDraftForCardId: nil,
                undoHistory: nextHistory,
                statusBanner: banner
            )

        case .smartSnooze:
            return InboxSwipeTriageState(
                deck: deck,
                activeIndex: activeIndex + 1,
                doneCount: doneCount,
                snoozedCount: snoozedCount + 1,
                pinnedCount: pinnedCount,
                draftGeneratedCount: draftGeneratedCount,
                activeDraftForCardId: nil,
                undoHistory: nextHistory,
                statusBanner: "SNOOZED -> \(card.snoozeAnchorLabel)"
            )

        case .localAiDraft:
            return InboxSwipeTriageState(
                deck: deck,
                activeIndex: activeIndex,
                doneCount: doneCount,
                snoozedCount: snoozedCount,
                pinnedCount: pinnedCount,
                draftGeneratedCount: draftGeneratedCount + 1,
                activeDraftForCardId: card.id,
                undoHistory: nextHistory,
                statusBanner: "LOCAL QWEN3.5-0.8B DRAFT READY · 0 B CLOUD EGRESS"
            )

        case .pinToRibbon:
            return InboxSwipeTriageState(
                deck: deck,
                activeIndex: activeIndex + 1,
                doneCount: doneCount,
                snoozedCount: snoozedCount,
                pinnedCount: pinnedCount + 1,
                draftGeneratedCount: draftGeneratedCount,
                activeDraftForCardId: nil,
                undoHistory: nextHistory,
                statusBanner: "PINNED TO 14:00 TIMEBLOCK RIBBON"
            )
        }
    }

    public func applyCardinalSwipe(_ direction: SwipeCardinalDirection) -> InboxSwipeTriageState {
        switch direction {
        case .right: return stampDone()
        case .left: return smartSnooze()
        case .up: return generateLocalAiDraft()
        case .down: return pinToRibbon()
        }
    }

    public func stampDone() -> InboxSwipeTriageState { applyDisposition(.stampDone) }
    public func smartSnooze() -> InboxSwipeTriageState { applyDisposition(.smartSnooze) }
    public func generateLocalAiDraft() -> InboxSwipeTriageState { applyDisposition(.localAiDraft) }
    public func pinToRibbon() -> InboxSwipeTriageState { applyDisposition(.pinToRibbon) }

    public func undo() -> InboxSwipeTriageState {
        guard let last = undoHistory.last else {
            return InboxSwipeTriageState(
                deck: deck,
                activeIndex: activeIndex,
                doneCount: doneCount,
                snoozedCount: snoozedCount,
                pinnedCount: pinnedCount,
                draftGeneratedCount: draftGeneratedCount,
                activeDraftForCardId: activeDraftForCardId,
                undoHistory: undoHistory,
                statusBanner: "NOTHING TO UNDO"
            )
        }
        return InboxSwipeTriageState(
            deck: deck,
            activeIndex: last.previousIndex,
            doneCount: last.previousDoneCount,
            snoozedCount: last.previousSnoozedCount,
            pinnedCount: last.previousPinnedCount,
            draftGeneratedCount: last.previousDraftGeneratedCount,
            activeDraftForCardId: last.previousDraftCardId,
            undoHistory: Array(undoHistory.dropLast()),
            statusBanner: "UNDID \(last.disposition.stampLabel) · DOSSIER RESTORED"
        )
    }

    public func resetDeck() -> InboxSwipeTriageState {
        Self.initial(deck: deck)
    }

    public static func initial(deck: [InboxDossierCard] = InboxDossierCard.canonicalDeck) -> InboxSwipeTriageState {
        InboxSwipeTriageState(
            deck: deck,
            activeIndex: 0,
            doneCount: 0,
            snoozedCount: 0,
            pinnedCount: 0,
            draftGeneratedCount: 0,
            activeDraftForCardId: nil,
            undoHistory: [],
            statusBanner: "4-WAY SWIPE: ► DONE · ◄ SNOOZE · ▲ QWEN3.5 DRAFT · ▼ PIN"
        )
    }
}

// MARK: - 7. Pure Deterministic Catalog 4: `FamousSwipeCatalog` (8 Famous Apps + Model-Mix Matrix)

public enum SwipeAppDomain: String, CaseIterable, Codable, Hashable, Sendable {
    case swipeArcade = "SWIPE ARCADE"
    case oneGestureProductivity = "1-GESTURE PRODUCTIVITY"

    public var label: String { rawValue }
}

public struct FamousSwipeAppSpec: Equatable, Hashable, Identifiable, Sendable {
    public let id: String
    public let ordinalPlate: String
    public let title: String
    public let domain: SwipeAppDomain
    public let primaryGestureSignature: String
    public let localModelMix: String
    public let architecturalHighlight: String
    public let interactiveTab: SwipeArcadeTab?
    public let adsCount: Int
    public let lootboxCount: Int
    public let cloudEgressBytes: Int64

    public init(
        id: String,
        ordinalPlate: String,
        title: String,
        domain: SwipeAppDomain,
        primaryGestureSignature: String,
        localModelMix: String,
        architecturalHighlight: String,
        interactiveTab: SwipeArcadeTab?,
        adsCount: Int = SwipeArcadeConstants.adsCount,
        lootboxCount: Int = SwipeArcadeConstants.lootboxCount,
        cloudEgressBytes: Int64 = SwipeArcadeConstants.cloudEgressBytes
    ) {
        self.id = id
        self.ordinalPlate = ordinalPlate
        self.title = title
        self.domain = domain
        self.primaryGestureSignature = primaryGestureSignature
        self.localModelMix = localModelMix
        self.architecturalHighlight = architecturalHighlight
        self.interactiveTab = interactiveTab
        self.adsCount = adsCount
        self.lootboxCount = lootboxCount
        self.cloudEgressBytes = cloudEgressBytes
    }
}

public struct ShippedLocalModelSpec: Equatable, Hashable, Identifiable, Sendable {
    public let id: String
    public let modelName: String
    public let footprintLabel: String
    public let roleSummary: String
    public let loopbackOnly: Bool

    public init(
        id: String,
        modelName: String,
        footprintLabel: String,
        roleSummary: String,
        loopbackOnly: Bool = true
    ) {
        self.id = id
        self.modelName = modelName
        self.footprintLabel = footprintLabel
        self.roleSummary = roleSummary
        self.loopbackOnly = loopbackOnly
    }
}

public enum FamousSwipeCatalog {
    public static let requiredAppCount: Int = 8
    public static let sovereignSeal: String = SwipeArcadeConstants.sovereignZeroSeal
    public static let canonicalPipeline: String = SwipeArcadeConstants.shippedModelMixPipeline

    public static let shippedModelMixLedger: [ShippedLocalModelSpec] = [
        ShippedLocalModelSpec(
            id: "silero_vad",
            modelName: "Silero-VAD",
            footprintLabel: "1.8 MB ONNX",
            roleSummary: "Sub-millisecond voice activity gate; zero wake-word cloud leak"
        ),
        ShippedLocalModelSpec(
            id: "whisper_tiny",
            modelName: "Whisper-Tiny",
            footprintLabel: "39 MB Q5_1",
            roleSummary: "On-device 16 kHz PCM voice-to-dossier transcription"
        ),
        ShippedLocalModelSpec(
            id: "function_gemma_270m",
            modelName: "FunctionGemma-270M v7",
            footprintLabel: "182 MB GGUF",
            roleSummary: "Deterministic swipe-intent router & structured tool dispatch"
        ),
        ShippedLocalModelSpec(
            id: "qwen35_08b",
            modelName: "Qwen3.5-0.8B-Q4_K_M",
            footprintLabel: "512 MB GGUF",
            roleSummary: "Instant on-card inbox reply & FSRS flashcard synthesis"
        ),
        ShippedLocalModelSpec(
            id: "ouro_14b",
            modelName: "Ouro-1.4B",
            footprintLabel: "890 MB GGUF",
            roleSummary: "Deep local timeblock solver & multi-step schedule reasoning"
        ),
        ShippedLocalModelSpec(
            id: "mirage_ui_51m",
            modelName: "Mirage-UI-51M",
            footprintLabel: "34 MB INT8",
            roleSummary: "Tactile micro-surface layout & gesture-affordance ranker"
        ),
    ]

    public static let apps: [FamousSwipeAppSpec] = [
        FamousSwipeAppSpec(
            id: "fox_lane_dodge",
            ordinalPlate: "APP 01",
            title: "Fox Lane Dodge",
            domain: .swipeArcade,
            primaryGestureSignature: "4-Way Lane / Vault / Duck Swipe",
            localModelMix: "Mirage-UI-51M + FunctionGemma-270M v7",
            architecturalHighlight: "Engraved 3-lane horological runner with cinnabar barriers, arches & wax seals",
            interactiveTab: .foxDodge
        ),
        FamousSwipeAppSpec(
            id: "orbital_meteor_shield",
            ordinalPlate: "APP 02",
            title: "Orbital Meteor Shield",
            domain: .swipeArcade,
            primaryGestureSignature: "Radial Bezel Arc Swipe",
            localModelMix: "Mirage-UI-51M",
            architecturalHighlight: "360° brass vernier shield parry with zero-blur intaglio vectors",
            interactiveTab: nil
        ),
        FamousSwipeAppSpec(
            id: "vellum_2048_press",
            ordinalPlate: "APP 03",
            title: "Vellum 2048 Press",
            domain: .swipeArcade,
            primaryGestureSignature: "4-Way Merge Swipe + 1-Tap Undo",
            localModelMix: "Mirage-UI-51M + FunctionGemma-270M v7",
            architecturalHighlight: "4×4 Kaleido E-Ink pigment plates (WCAG AAA >= 7.0:1) & 32-step undo",
            interactiveTab: .vellum2048
        ),
        FamousSwipeAppSpec(
            id: "intaglio_brick_zen",
            ordinalPlate: "APP 04",
            title: "Intaglio Brick Zen",
            domain: .swipeArcade,
            primaryGestureSignature: "1-Thumb Horizontal Rail Glide",
            localModelMix: "Mirage-UI-51M",
            architecturalHighlight: "Zero-timer meditative letterpress mason blocks & harmonic ricochet",
            interactiveTab: nil
        ),
        FamousSwipeAppSpec(
            id: "inbox_zero_swipe_triage",
            ordinalPlate: "APP 05",
            title: "Inbox Zero Swipe Triage",
            domain: .oneGestureProductivity,
            primaryGestureSignature: "Right Done · Left Snooze · Up AI Draft",
            localModelMix: "Silero-VAD + Whisper-Tiny + FunctionGemma-270M v7 + Qwen3.5-0.8B",
            architecturalHighlight: "Superhuman/Things-grade dossier deck with instant local 0 B egress draft",
            interactiveTab: .inboxTriage
        ),
        FamousSwipeAppSpec(
            id: "timeblock_ribbon_slider",
            ordinalPlate: "APP 06",
            title: "Timeblock Ribbon Slider",
            domain: .oneGestureProductivity,
            primaryGestureSignature: "Vertical 15-Min Vernier Drag",
            localModelMix: "FunctionGemma-270M v7 + Ouro-1.4B",
            architecturalHighlight: "Tactile day-ribbon sculptor backed by Ouro-1.4B constraint solver",
            interactiveTab: nil
        ),
        FamousSwipeAppSpec(
            id: "fsrs_swipe_flashcard_anvil",
            ordinalPlate: "APP 07",
            title: "FSRS Swipe Flashcard Anvil",
            domain: .oneGestureProductivity,
            primaryGestureSignature: "4-Grade Memory Recall Swipe",
            localModelMix: "Qwen3.5-0.8B + Ouro-1.4B + Whisper-Tiny",
            architecturalHighlight: "Spaced-repetition stability & retrievability math on cotton-vellum plates",
            interactiveTab: .inboxTriage
        ),
        FamousSwipeAppSpec(
            id: "habit_press_streak_grid",
            ordinalPlate: "APP 08",
            title: "Habit Press Streak Grid",
            domain: .oneGestureProductivity,
            primaryGestureSignature: "1-Tap Wax Stamp Punch",
            localModelMix: "FunctionGemma-270M v7 + Mirage-UI-51M",
            architecturalHighlight: "Engraved 90-day punch-card matrix with deterministic streak proofs",
            interactiveTab: nil
        ),
    ]

    public static var totalCloudEgressBytes: Int64 {
        apps.reduce(0) { $0 + $1.cloudEgressBytes }
    }

    public static var totalAdsAndLootboxes: Int {
        apps.reduce(0) { $0 + $1.adsCount + $1.lootboxCount }
    }

    public static func resolveFolioColumns(
        widthPt: CGFloat,
        isRegularHorizontalClass: Bool? = nil,
        isAccessibilityType: Bool = false
    ) -> Int {
        KaleidoFolioLayoutResolver.resolveFolioColumns(
            widthPt: widthPt,
            isRegularHorizontalClass: isRegularHorizontalClass,
            isAccessibilityType: isAccessibilityType
        )
    }
}

// MARK: - 8. Top-Level Deterministic Studio State Container

public struct SwipeArcadeStudioState: Equatable, Hashable, Sendable {
    public var editionMode: KaleidoEditionMode
    public var activeTab: SwipeArcadeTab
    public var dodgeState: FoxLaneDodgeState
    public var vellum2048State: Vellum2048State
    public var triageState: InboxSwipeTriageState

    public init(
        editionMode: KaleidoEditionMode = .archivalDay,
        activeTab: SwipeArcadeTab = .foxDodge,
        dodgeState: FoxLaneDodgeState = .initial(),
        vellum2048State: Vellum2048State = .initial(),
        triageState: InboxSwipeTriageState = .initial()
    ) {
        self.editionMode = editionMode
        self.activeTab = activeTab
        self.dodgeState = dodgeState
        self.vellum2048State = vellum2048State
        self.triageState = triageState
    }

    public var palette: SwipeArcadePalette {
        SwipeArcadePalette.resolve(mode: editionMode)
    }

    public var cloudEgressBytes: Int64 {
        SwipeArcadeConstants.cloudEgressBytes
    }

    public func toggleEdition() -> SwipeArcadeStudioState {
        var next = self
        next.editionMode = editionMode.toggled()
        return next
    }

    public func selectTab(_ tab: SwipeArcadeTab) -> SwipeArcadeStudioState {
        var next = self
        next.activeTab = tab
        return next
    }
}

// MARK: - 9. Synchronous Responsive Folio Spread & Uniform Grid Layouts (`>= 600pt` iPad Spread)

private struct SwipeArcadeFolioSpreadLayout: Layout {
    let isRegularHorizontalClass: Bool?
    let isAccessibilityType: Bool
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard !subviews.isEmpty else { return .zero }
        let totalWidth = resolvedWidth(proposal)
        let useSpread = KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(
            widthPt: totalWidth,
            isRegularHorizontalClass: isRegularHorizontalClass,
            isAccessibilityType: isAccessibilityType
        ) && subviews.count >= 2

        if !useSpread {
            var totalHeight: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                totalHeight += subview.sizeThatFits(ProposedViewSize(width: totalWidth, height: nil)).height
                if idx + 1 < subviews.count { totalHeight += spacing }
            }
            return CGSize(width: totalWidth, height: totalHeight)
        }

        let leftW = max(220, floor((totalWidth - spacing) * 0.52))
        let rightW = max(200, totalWidth - spacing - leftW)
        let leftH = subviews[0].sizeThatFits(ProposedViewSize(width: leftW, height: nil)).height
        let rightH = subviews[1].sizeThatFits(ProposedViewSize(width: rightW, height: nil)).height
        var totalHeight = max(leftH, rightH)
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
                let h = subview.sizeThatFits(ProposedViewSize(width: totalWidth, height: nil)).height
                subview.place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: h)
                )
                y += h + spacing
            }
            return
        }

        let leftW = max(220, floor((totalWidth - spacing) * 0.52))
        let rightW = max(200, totalWidth - spacing - leftW)
        let leftH = subviews[0].sizeThatFits(ProposedViewSize(width: leftW, height: nil)).height
        let rightH = subviews[1].sizeThatFits(ProposedViewSize(width: rightW, height: nil)).height

        subviews[0].place(
            at: CGPoint(x: bounds.minX, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: leftW, height: leftH)
        )
        subviews[1].place(
            at: CGPoint(x: bounds.minX + leftW + spacing, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: rightW, height: rightH)
        )

        var y = bounds.minY + max(leftH, rightH) + spacing
        if subviews.count > 2 {
            for idx in 2..<subviews.count {
                let h = subviews[idx].sizeThatFits(ProposedViewSize(width: totalWidth, height: nil)).height
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: h)
                )
                y += h + spacing
            }
        }
    }

    private func resolvedWidth(_ proposal: ProposedViewSize) -> CGFloat {
        if let w = proposal.width, w.isFinite, w > 0 { return w }
        return 375
    }
}

private struct SwipeArcadeUniformColumnsLayout: Layout {
    let columns: Int
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard !subviews.isEmpty else { return .zero }
        let totalWidth = (proposal.width?.isFinite == true && (proposal.width ?? 0) > 0) ? proposal.width! : 340
        let cols = max(1, min(columns, subviews.count))
        let colWidth = max(44, floor((totalWidth - CGFloat(cols - 1) * spacing) / CGFloat(cols)))

        var totalHeight: CGFloat = 0
        var idx = 0
        while idx < subviews.count {
            let end = min(subviews.count, idx + cols)
            var rowMax: CGFloat = 0
            for c in idx..<end {
                let h = subviews[c].sizeThatFits(ProposedViewSize(width: colWidth, height: nil)).height
                rowMax = max(rowMax, h)
            }
            totalHeight += rowMax
            if end < subviews.count { totalHeight += spacing }
            idx = end
        }
        return CGSize(width: totalWidth, height: totalHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard !subviews.isEmpty else { return }
        let totalWidth = bounds.width > 0 ? bounds.width : 340
        let cols = max(1, min(columns, subviews.count))
        let colWidth = max(44, floor((totalWidth - CGFloat(cols - 1) * spacing) / CGFloat(cols)))

        var y = bounds.minY
        var idx = 0
        while idx < subviews.count {
            let end = min(subviews.count, idx + cols)
            var rowMax: CGFloat = 0
            for c in idx..<end {
                let h = subviews[c].sizeThatFits(ProposedViewSize(width: colWidth, height: nil)).height
                rowMax = max(rowMax, h)
            }
            for c in idx..<end {
                let colOffset = CGFloat(c - idx) * (colWidth + spacing)
                subviews[c].place(
                    at: CGPoint(x: bounds.minX + colOffset, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: colWidth, height: rowMax)
                )
            }
            y += rowMax + spacing
            idx = end
        }
    }
}

/// Adaptive 2-column grid when container proposal >= 540pt (iPad 600pt+ Folio Spread minus card padding),
/// collapsing cleanly to 1 column on phones and AX Dynamic Type.
private struct SwipeArcadeResponsiveCatalogGridLayout: Layout {
    let isRegularHorizontalClass: Bool?
    let isAccessibilityType: Bool
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let totalWidth = (proposal.width?.isFinite == true && (proposal.width ?? 0) > 0) ? proposal.width! : 340
        let cols = resolvedColumns(for: totalWidth, count: subviews.count)
        return SwipeArcadeUniformColumnsLayout(columns: cols, spacing: spacing)
            .sizeThatFits(proposal: ProposedViewSize(width: totalWidth, height: proposal.height), subviews: subviews, cache: &cache)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let totalWidth = bounds.width > 0 ? bounds.width : 340
        let cols = resolvedColumns(for: totalWidth, count: subviews.count)
        SwipeArcadeUniformColumnsLayout(columns: cols, spacing: spacing)
            .placeSubviews(in: bounds, proposal: proposal, subviews: subviews, cache: &cache)
    }

    private func resolvedColumns(for innerWidth: CGFloat, count: Int) -> Int {
        guard count >= 2 else { return 1 }
        // Inner width inside outer 14pt + card 14pt padding is `viewportWidth - 56pt`,
        // so `>= 600pt` viewport yields `innerWidth >= 540pt`.
        let estimatedViewport = innerWidth + 60.0
        return KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(
            widthPt: estimatedViewport,
            isRegularHorizontalClass: isRegularHorizontalClass,
            isAccessibilityType: isAccessibilityType
        ) ? 2 : 1
    }
}

// MARK: - 10. Sharp-Edge Letterpress Stamp Button & Badge Chip (`>= 44pt` HIG, `0-2pt` Miter)

private struct SwipeArcadeStampButton: View {
    let label: String
    let sfSymbol: String?
    let palette: SwipeArcadePalette
    let isSelected: Bool
    let identifier: String
    let accessibilityText: String
    let action: () -> Void

    var body: some View {
        let radius = CGFloat(palette.stampCornerRadiusPt)
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let bgColor = isSelected ? palette.activeStampFill : palette.bgPlate
        let fgColor = isSelected ? palette.onActiveStamp : palette.primaryInk
        let borderW: CGFloat = isSelected ? 2.0 : 1.0

        Button(action: action) {
            HStack(spacing: 5) {
                if let sfSymbol {
                    Image(systemName: sfSymbol)
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                }
                Text(SelfwareBiDi.isolateTechnicalTokens(in: label))
                    .font(.caption.monospaced().weight(.bold))
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(fgColor)
            .padding(.horizontal, 8)
            .padding(.vertical, 9)
            .frame(minWidth: 44, maxWidth: .infinity, minHeight: 46)
            .background(
                ZStack {
                    shape
                        .fill(palette.shadowInk)
                        .offset(x: 2, y: 2)
                    shape
                        .fill(bgColor)
                }
            )
            .overlay(
                shape.strokeBorder(palette.frameBorder, lineWidth: borderW)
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

private struct SwipeArcadeBadgeChip: View {
    let text: String
    let palette: SwipeArcadePalette
    var highlightColor: Color?

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: CGFloat(palette.stampCornerRadiusPt), style: .continuous)
        Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption2.monospaced().weight(.bold))
            .foregroundStyle(highlightColor ?? palette.primaryInk)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(shape.fill(palette.bgWell))
            .overlay(shape.strokeBorder(palette.frameBorder, lineWidth: 1))
    }
}

// MARK: - 11. Flagship Native SwiftUI Sheet (`SwipeArcadeProductivityStudioSheet`)

public typealias SwipeArcadeProductivityStudioView = SwipeArcadeProductivityStudioSheet

public struct SwipeArcadeProductivityStudioSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    @State private var studioState: SwipeArcadeStudioState

    private let scrollable: Bool
    private let syncColorScheme: Bool
    private let onModeChanged: ((KaleidoEditionMode) -> Void)?
    private let onClose: (() -> Void)?

    public init(
        initialMode: KaleidoEditionMode = .archivalDay,
        initialTab: SwipeArcadeTab = .foxDodge,
        scrollable: Bool = true,
        syncColorScheme: Bool = true,
        onModeChanged: ((KaleidoEditionMode) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._studioState = State(
            initialValue: SwipeArcadeStudioState(
                editionMode: initialMode,
                activeTab: initialTab
            )
        )
        self.scrollable = scrollable
        self.syncColorScheme = syncColorScheme
        self.onModeChanged = onModeChanged
        self.onClose = onClose
    }

    private var palette: SwipeArcadePalette { studioState.palette }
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
                    folioScrollContent
                }
                .accessibilityIdentifier(SwipeArcadeConstants.idScrollView)
            } else {
                folioScrollContent
                    .accessibilityIdentifier(SwipeArcadeConstants.idScrollView)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(palette.bgCanvas.ignoresSafeArea())
        .modifier(
            SwipeArcadeOptionalColorSchemeModifier(
                enabled: syncColorScheme,
                prefersDarkStatusBarIcons: palette.tokens.prefersDarkStatusBarIcons
            )
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SwipeArcadeConstants.idStudioSheet)
    }

    // MARK: - Masthead & Live Day/Night Polarity Ribbon

    private var mastheadHeader: some View {
        let closeRadius = CGFloat(palette.stampCornerRadiusPt)
        let closeShape = RoundedRectangle(cornerRadius: closeRadius, style: .continuous)

        return VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 10) {
                if !isAccessibilitySize {
                    KaleidoOctagonalFoxCrest(tokens: palette.tokens, sizePt: 42)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(studioState.activeTab.folioCode) · 0 B CLOUD"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(palette.tokens.accentInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text("Sovereign Swipe-Arcade & Productivity")
                        .font(.system(.headline, design: .serif).weight(.bold))
                        .foregroundStyle(palette.primaryInk)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(studioState.editionMode.displayName) (\(palette.bgCanvasHex))"
                    ))
                    .font(.caption.monospaced())
                    .foregroundStyle(palette.secondaryInk)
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
                        if !isAccessibilitySize {
                            Text("CLOSE")
                                .font(.caption2.monospaced().weight(.bold))
                        }
                    }
                    .foregroundStyle(palette.primaryInk)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(minWidth: 48, minHeight: 46)
                    .background(
                        ZStack {
                            closeShape.fill(palette.shadowInk).offset(x: 2, y: 2)
                            closeShape.fill(palette.bgWell)
                        }
                    )
                    .overlay(closeShape.strokeBorder(palette.frameBorder, lineWidth: 1))
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: SwipeArcadeConstants.idCloseBtn)
                .accessibilityIdentifier(SwipeArcadeConstants.idCloseBtn)
                .accessibilityLabel("Close Swipe-Arcade and Productivity Studio")
            }
            .padding(.horizontal, 14)
            .padding(.top, 10)
            .padding(.bottom, 8)

            SwipeArcadeStampButton(
                label: studioState.editionMode.isNight
                    ? "EDITION: NOCTURNE NIGHT (#101210) -> FLIP DAY"
                    : "EDITION: ARCHIVAL DAY (#F4EFE4) -> FLIP NIGHT",
                sfSymbol: studioState.editionMode.sfSymbol,
                palette: palette,
                isSelected: false,
                identifier: SwipeArcadeConstants.idEditionToggleBtn,
                accessibilityText: "Toggle between Kaleido Archival Day and Nocturne Intaglio Night"
            ) {
                studioState = studioState.toggleEdition()
                onModeChanged?(studioState.editionMode)
            }
            .padding(.horizontal, 14)
            .padding(.bottom, 10)

            Rectangle().fill(palette.frameBorder).frame(height: 1)
            Rectangle().fill(palette.bgCanvas).frame(height: 2)
            Rectangle().fill(palette.frameBorder).frame(height: 1)
        }
        .background(palette.bgPlate)
    }

    // MARK: - Main Scrollable Folio Body

    private var folioScrollContent: some View {
        VStack(alignment: .leading, spacing: 14) {
            tabSelectorPlate

            KaleidoDoubleHairlineRule(tokens: palette.tokens)

            switch studioState.activeTab {
            case .foxDodge:
                foxLaneDodgeFolioSection
            case .vellum2048:
                vellum2048FolioSection
            case .inboxTriage:
                inboxZeroTriageFolioSection
            case .famousCatalog:
                famous8AppCatalogCard
            }

            if studioState.activeTab != .famousCatalog {
                KaleidoDoubleHairlineRule(tokens: palette.tokens)
                famous8AppCatalogCard
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var tabSelectorPlate: some View {
        KaleidoFolioPlateCard(tokens: palette.tokens, padding: 12) {
            VStack(alignment: .leading, spacing: 8) {
                Text("SELECT TACTILE STUDIO FOLIO (1-THUMB SWIPE + >= 44PT STAMPS)")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(palette.tokens.accentInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 8) {
                    ForEach(SwipeArcadeTab.allCases) { tab in
                        SwipeArcadeStampButton(
                            label: isAccessibilitySize ? tab.title : tab.shortStamp,
                            sfSymbol: tab.sfSymbol,
                            palette: palette,
                            isSelected: studioState.activeTab == tab,
                            identifier: tab.accessibilityId,
                            accessibilityText: "Open \(tab.title)"
                        ) {
                            studioState = studioState.selectTab(tab)
                        }
                    }
                }
            }
        }
    }

    // MARK: - Tab 1: Playable Fox Lane Dodge (3-Lane Swipe-to-Avoid Obstacle Runner)

    private var foxLaneDodgeFolioSection: some View {
        let state = studioState.dodgeState
        return SwipeArcadeFolioSpreadLayout(
            isRegularHorizontalClass: resolvedRegularSizeClass,
            isAccessibilityType: isAccessibilitySize,
            spacing: 14
        ) {
            KaleidoFolioPlateCard(tokens: palette.tokens) {
                VStack(alignment: .leading, spacing: 10) {
                    ViewThatFits(in: .horizontal) {
                        HStack {
                            Text("FOX LANE DODGE · 3-LANE TRACK")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.accentInkColor)
                                .accessibilityAddTraits(.isHeader)
                            Spacer(minLength: 4)
                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "SCORE \(state.score) · \(state.formattedCombo)"
                            ))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                        }
                        VStack(alignment: .leading, spacing: 3) {
                            Text("FOX LANE DODGE · 3-LANE TRACK")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.accentInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityAddTraits(.isHeader)
                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "SCORE \(state.score) · \(state.formattedCombo)"
                            ))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                        }
                    }

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 6) {
                        SwipeArcadeBadgeChip(
                            text: "SHIELDS \(state.shields)/3 · AVOIDED \(state.avoidedCount)",
                            palette: palette,
                            highlightColor: palette.tokens.verifiedInkColor
                        )
                        SwipeArcadeBadgeChip(
                            text: "STANCE \(state.stance.badgeLabel) · SEALS \(state.sealsCollected)",
                            palette: palette,
                            highlightColor: palette.tokens.accentInkColor
                        )
                    }

                    FoxLaneDodgeCanvasView(
                        state: state,
                        palette: palette
                    ) { cardinal in
                        studioState.dodgeState = studioState.dodgeState.applySwipe(cardinal)
                    }

                    Text(SelfwareBiDi.isolateTechnicalTokens(in: state.lastEventBanner))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(state.isGameOver ? palette.tokens.accentInkColor : palette.primaryInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            KaleidoFolioPlateCard(tokens: palette.tokens) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("TACTILE LANE & STANCE KEYCAPS (OR SWIPE TRACK)")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(palette.tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text("• Cinnabar LOW BARRIER: Swipe UP (Jump) or switch lanes.\n• Prussian/Gold HIGH ARCH: Swipe DOWN (Duck) or switch lanes.\n• Carbon/Silver FULL PILLAR: Swipe LEFT or RIGHT.\n• Verdigris/Celadon WAX SEAL: Collect for +50 × combo!")
                        .font(.system(.footnote, design: .serif))
                        .foregroundStyle(palette.secondaryInk)
                        .fixedSize(horizontal: false, vertical: true)

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 3, spacing: 8) {
                        SwipeArcadeStampButton(
                            label: "◄ LEFT",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idFoxDodgeLeftBtn,
                            accessibilityText: "Move Fox Runner left one lane and advance"
                        ) {
                            studioState.dodgeState = studioState.dodgeState.swipeLeft()
                        }

                        SwipeArcadeStampButton(
                            label: "● STAY",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idFoxDodgeStayBtn,
                            accessibilityText: "Advance Fox Runner one beat in current lane"
                        ) {
                            studioState.dodgeState = studioState.dodgeState.stay()
                        }

                        SwipeArcadeStampButton(
                            label: "RIGHT ►",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idFoxDodgeRightBtn,
                            accessibilityText: "Move Fox Runner right one lane and advance"
                        ) {
                            studioState.dodgeState = studioState.dodgeState.swipeRight()
                        }
                    }

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 3, spacing: 8) {
                        SwipeArcadeStampButton(
                            label: "▲ JUMP",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idFoxDodgeJumpBtn,
                            accessibilityText: "Jump over low cinnabar barrier"
                        ) {
                            studioState.dodgeState = studioState.dodgeState.jump()
                        }

                        SwipeArcadeStampButton(
                            label: "▼ DUCK",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idFoxDodgeDuckBtn,
                            accessibilityText: "Duck under high arch"
                        ) {
                            studioState.dodgeState = studioState.dodgeState.duck()
                        }

                        SwipeArcadeStampButton(
                            label: "↺ RESET",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idFoxDodgeResetBtn,
                            accessibilityText: "Deterministically reset Fox Lane Dodge track"
                        ) {
                            studioState.dodgeState = studioState.dodgeState.reset()
                        }
                    }
                }
            }
        }
    }

    // MARK: - Tab 2: Playable Vellum 2048 Press (`4x4` Engraved Grid + 1-Tap Undo)

    private var vellum2048FolioSection: some View {
        let state = studioState.vellum2048State
        return SwipeArcadeFolioSpreadLayout(
            isRegularHorizontalClass: resolvedRegularSizeClass,
            isAccessibilityType: isAccessibilitySize,
            spacing: 14
        ) {
            KaleidoFolioPlateCard(tokens: palette.tokens) {
                VStack(alignment: .leading, spacing: 10) {
                    ViewThatFits(in: .horizontal) {
                        HStack {
                            Text("VELLUM 2048 PRESS · 4×4 GRID")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.accentInkColor)
                                .accessibilityAddTraits(.isHeader)
                            Spacer(minLength: 4)
                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "SCORE \(state.score) · BEST \(state.bestScore)"
                            ))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                        }
                        VStack(alignment: .leading, spacing: 3) {
                            Text("VELLUM 2048 PRESS · 4×4 GRID")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.accentInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityAddTraits(.isHeader)
                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "SCORE \(state.score) · BEST \(state.bestScore)"
                            ))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                        }
                    }

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 6) {
                        SwipeArcadeBadgeChip(
                            text: "PEAK \(state.highestTile) · MOVES \(state.moveCount)",
                            palette: palette,
                            highlightColor: palette.tokens.accentInkColor
                        )
                        SwipeArcadeBadgeChip(
                            text: "UNDOS \(state.undoCount) · WCAG AAA >= 7.0:1",
                            palette: palette,
                            highlightColor: palette.tokens.verifiedInkColor
                        )
                    }

                    Vellum2048BoardView(
                        state: state,
                        palette: palette
                    ) { cardinal in
                        studioState.vellum2048State = studioState.vellum2048State.applyCardinalSwipe(cardinal)
                    }

                    Text(SelfwareBiDi.isolateTechnicalTokens(in: state.statusStamp))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.primaryInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            KaleidoFolioPlateCard(tokens: palette.tokens) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("4-WAY PRESS VECTORS & 1-TAP SNAPSHOT UNDO")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(palette.tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text("Swipe directly across the 4×4 vellum press or stamp the directional keycaps below. Every valid merge snapshots the board for instant 1-tap Undo.")
                        .font(.system(.footnote, design: .serif))
                        .foregroundStyle(palette.secondaryInk)
                        .fixedSize(horizontal: false, vertical: true)

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 8) {
                        SwipeArcadeStampButton(
                            label: "▲ UP",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idVellum2048UpBtn,
                            accessibilityText: "Swipe 2048 board up"
                        ) {
                            studioState.vellum2048State = studioState.vellum2048State.swipe(.up)
                        }

                        SwipeArcadeStampButton(
                            label: "↺ UNDO (\(state.undoStack.count))",
                            sfSymbol: "arrow.uturn.backward",
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idVellum2048UndoBtn,
                            accessibilityText: "Undo last 2048 move"
                        ) {
                            studioState.vellum2048State = studioState.vellum2048State.undo()
                        }
                    }

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 3, spacing: 8) {
                        SwipeArcadeStampButton(
                            label: "◄ LEFT",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idVellum2048LeftBtn,
                            accessibilityText: "Swipe 2048 board left"
                        ) {
                            studioState.vellum2048State = studioState.vellum2048State.swipe(.left)
                        }

                        SwipeArcadeStampButton(
                            label: "▼ DOWN",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idVellum2048DownBtn,
                            accessibilityText: "Swipe 2048 board down"
                        ) {
                            studioState.vellum2048State = studioState.vellum2048State.swipe(.down)
                        }

                        SwipeArcadeStampButton(
                            label: "RIGHT ►",
                            sfSymbol: nil,
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idVellum2048RightBtn,
                            accessibilityText: "Swipe 2048 board right"
                        ) {
                            studioState.vellum2048State = studioState.vellum2048State.swipe(.right)
                        }
                    }
                }
            }
        }
    }

    // MARK: - Tab 3: Playable Inbox Zero 4-Way Swipe Triage & Local `Qwen3.5-0.8B` Draft

    private var inboxZeroTriageFolioSection: some View {
        let state = studioState.triageState
        return SwipeArcadeFolioSpreadLayout(
            isRegularHorizontalClass: resolvedRegularSizeClass,
            isAccessibilityType: isAccessibilitySize,
            spacing: 14
        ) {
            KaleidoFolioPlateCard(tokens: palette.tokens) {
                VStack(alignment: .leading, spacing: 10) {
                    ViewThatFits(in: .horizontal) {
                        HStack {
                            Text("INBOX ZERO 4-WAY SWIPE TRIAGE")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.accentInkColor)
                                .accessibilityAddTraits(.isHeader)
                            Spacer(minLength: 4)
                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "QUEUE \(state.remainingCount)/\(state.deck.count) · 0 B"
                            ))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                        }
                        VStack(alignment: .leading, spacing: 3) {
                            Text("INBOX ZERO 4-WAY SWIPE TRIAGE")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.accentInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityAddTraits(.isHeader)
                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "QUEUE \(state.remainingCount)/\(state.deck.count) · 0 B"
                            ))
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                        }
                    }

                    if let card = state.activeCard {
                        SwipeArcadeBadgeChip(
                            text: card.fsrsOrPriorityBadge,
                            palette: palette,
                            highlightColor: palette.tokens.accentInkColor
                        )

                        Text(SelfwareBiDi.isolateTechnicalTokens(in: card.senderOrSource))
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(palette.secondaryInk)
                            .fixedSize(horizontal: false, vertical: true)

                        Text(card.subjectTitle)
                            .font(.system(.headline, design: .serif).weight(.bold))
                            .foregroundStyle(palette.primaryInk)
                            .fixedSize(horizontal: false, vertical: true)

                        Text(card.summaryBody)
                            .font(.system(.footnote, design: .serif))
                            .foregroundStyle(palette.secondaryInk)
                            .fixedSize(horizontal: false, vertical: true)

                        VStack(alignment: .leading, spacing: 4) {
                            Text("LOCAL MODEL-MIX PIPELINE (0 B EGRESS)")
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.verifiedInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: card.modelPipelineBadge))
                                .font(.caption2.monospaced())
                                .foregroundStyle(palette.primaryInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(palette.bgWell)
                        .overlay(Rectangle().strokeBorder(palette.frameBorder, lineWidth: 1))

                        if let draftPreview = state.activeLocalDraftPreview {
                            VStack(alignment: .leading, spacing: 4) {
                                Text("ON-CARD LOCAL QWEN3.5-0.8B DRAFT PREVIEW · 0 B EGRESS")
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(palette.tokens.verifiedInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: draftPreview))
                                    .font(.system(.footnote, design: .serif))
                                    .foregroundStyle(palette.primaryInk)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(palette.bgWell)
                            .overlay(Rectangle().strokeBorder(palette.verdigrisOrCeladon, lineWidth: 2))
                        }
                    } else {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("INBOX ZERO SEAL · ALL DOSSIERS DISPOSED")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(palette.tokens.verifiedInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                            Text("Done \(state.doneCount) · Snoozed \(state.snoozedCount) · Pinned \(state.pinnedCount) · Local Qwen3.5 Drafts \(state.draftGeneratedCount) · 0 B Cloud Egress.")
                                .font(.system(.footnote, design: .serif))
                                .foregroundStyle(palette.primaryInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(palette.bgWell)
                        .overlay(Rectangle().strokeBorder(palette.verdigrisOrCeladon, lineWidth: 2))
                    }

                    Text(SelfwareBiDi.isolateTechnicalTokens(in: state.statusBanner))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.primaryInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: SwipeArcadeConstants.minSwipeThresholdPt)
                    .onEnded { value in
                        if let cardinal = SwipeVectorClassifier.classify(
                            dx: value.translation.width,
                            dy: value.translation.height
                        ) {
                            studioState.triageState = studioState.triageState.applyCardinalSwipe(cardinal)
                        }
                    }
            )
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(SwipeArcadeConstants.idTriageActiveCard)

            KaleidoFolioPlateCard(tokens: palette.tokens) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("4-WAY DISPOSITION STAMPS (OR SWIPE DOSSIER)")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(palette.tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 8) {
                        SwipeArcadeStampButton(
                            label: "◄ SNOOZE",
                            sfSymbol: "clock.fill",
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idTriageSwipeSnoozeBtn,
                            accessibilityText: "Swipe left to snooze dossier to smart anchor"
                        ) {
                            studioState.triageState = studioState.triageState.smartSnooze()
                        }

                        SwipeArcadeStampButton(
                            label: "DONE ►",
                            sfSymbol: "checkmark.seal.fill",
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idTriageSwipeDoneBtn,
                            accessibilityText: "Swipe right to stamp active dossier Done"
                        ) {
                            studioState.triageState = studioState.triageState.stampDone()
                        }
                    }

                    SwipeArcadeUniformColumnsLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 8) {
                        SwipeArcadeStampButton(
                            label: "▲ AI DRAFT",
                            sfSymbol: "sparkles",
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idTriageSwipeAiDraftBtn,
                            accessibilityText: "Swipe up to synthesize instant local Qwen3.5-0.8B draft with 0 bytes egress"
                        ) {
                            studioState.triageState = studioState.triageState.generateLocalAiDraft()
                        }

                        SwipeArcadeStampButton(
                            label: "↺ UNDO",
                            sfSymbol: "arrow.uturn.backward",
                            palette: palette,
                            isSelected: false,
                            identifier: SwipeArcadeConstants.idTriageSwipeUndoBtn,
                            accessibilityText: "Undo last inbox triage disposition"
                        ) {
                            studioState.triageState = studioState.triageState.undo()
                        }
                    }
                }
            }
        }
    }

    // MARK: - Tab 4 & Persistent Companion: 8-App Sovereign Catalog & Shipped Model-Mix Card

    private var famous8AppCatalogCard: some View {
        KaleidoFolioPlateCard(tokens: palette.tokens) {
            VStack(alignment: .leading, spacing: 12) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        Text("8-APP SOVEREIGN ARCADE & PRODUCTIVITY CATALOG")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.accentInkColor)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 4)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: FamousSwipeCatalog.sovereignSeal))
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text("8-APP SOVEREIGN ARCADE & PRODUCTIVITY CATALOG")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.accentInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: FamousSwipeCatalog.sovereignSeal))
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                SwipeArcadeResponsiveCatalogGridLayout(
                    isRegularHorizontalClass: resolvedRegularSizeClass,
                    isAccessibilityType: isAccessibilitySize,
                    spacing: 10
                ) {
                    ForEach(FamousSwipeCatalog.apps) { spec in
                        VStack(alignment: .leading, spacing: 4) {
                            ViewThatFits(in: .horizontal) {
                                HStack {
                                    Text(SelfwareBiDi.isolateTechnicalTokens(
                                        in: "\(spec.ordinalPlate) · \(spec.domain.label)"
                                    ))
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(palette.tokens.accentInkColor)
                                    Spacer(minLength: 4)
                                    Text(spec.interactiveTab != nil ? "LIVE PLAYABLE" : "0 B EGRESS")
                                        .font(.caption2.monospaced().weight(.bold))
                                        .foregroundStyle(palette.tokens.verifiedInkColor)
                                }
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(SelfwareBiDi.isolateTechnicalTokens(
                                        in: "\(spec.ordinalPlate) · \(spec.domain.label)"
                                    ))
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(palette.tokens.accentInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                                    Text(spec.interactiveTab != nil ? "LIVE PLAYABLE" : "0 B EGRESS")
                                        .font(.caption2.monospaced().weight(.bold))
                                        .foregroundStyle(palette.tokens.verifiedInkColor)
                                }
                            }

                            Text(spec.title)
                                .font(.system(.subheadline, design: .serif).weight(.bold))
                                .foregroundStyle(palette.primaryInk)
                                .fixedSize(horizontal: false, vertical: true)

                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "Gesture: \(spec.primaryGestureSignature)"
                            ))
                            .font(.caption2.monospaced())
                            .foregroundStyle(palette.secondaryInk)
                            .fixedSize(horizontal: false, vertical: true)

                            Text(SelfwareBiDi.isolateTechnicalTokens(
                                in: "Models: \(spec.localModelMix)"
                            ))
                            .font(.caption2.monospaced())
                            .foregroundStyle(palette.tokens.verifiedInkColor)
                            .fixedSize(horizontal: false, vertical: true)

                            Text(spec.architecturalHighlight)
                                .font(.system(.caption, design: .serif))
                                .foregroundStyle(palette.secondaryInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                        .background(palette.bgWell)
                        .overlay(Rectangle().strokeBorder(palette.frameBorder, lineWidth: 1))
                    }
                }

                KaleidoDoubleHairlineRule(tokens: palette.tokens)

                Text("VERIFIED LOCAL MODEL-MIX PIPELINE · LOOPBACK ONLY")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(palette.tokens.accentInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                SwipeArcadeResponsiveCatalogGridLayout(
                    isRegularHorizontalClass: resolvedRegularSizeClass,
                    isAccessibilityType: isAccessibilitySize,
                    spacing: 6
                ) {
                    ForEach(FamousSwipeCatalog.shippedModelMixLedger) { model in
                        SwipeArcadeBadgeChip(
                            text: "\(model.modelName) (\(model.footprintLabel))",
                            palette: palette
                        )
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SwipeArcadeConstants.id8AppCatalogCard)
    }
}

// MARK: - 12. Interactive Engraved Canvases (`fox_dodge_canvas` & `vellum_2048_board`)

private struct FoxLaneDodgeCanvasView: View {
    let state: FoxLaneDodgeState
    let palette: SwipeArcadePalette
    let onCardinalSwipe: (SwipeCardinalDirection) -> Void

    var body: some View {
        Canvas { context, size in
            let w = size.width
            let h = size.height
            let laneW = w / CGFloat(FoxLaneDodgeState.laneCount)
            let rowH = h / CGFloat(FoxLaneDodgeState.trackRows)

            // Active lane highlight ribbon
            let activeLaneRect = CGRect(x: CGFloat(state.lane) * laneW, y: 0, width: laneW, height: h)
            context.fill(Path(activeLaneRect), with: .color(palette.bgPlate))

            // Vertical lane dividers
            for i in 1..<FoxLaneDodgeState.laneCount {
                let x = CGFloat(i) * laneW
                var line = Path()
                line.move(to: CGPoint(x: x, y: 0))
                line.addLine(to: CGPoint(x: x, y: h))
                context.stroke(line, with: .color(palette.frameBorder), lineWidth: 1.0)
            }

            // Horizontal row graduations & vernier rail ticks
            for r in 1..<FoxLaneDodgeState.trackRows {
                let y = CGFloat(r) * rowH
                let isHorizon = (r == FoxLaneDodgeState.runnerRow)
                var line = Path()
                line.move(to: CGPoint(x: 0, y: y))
                line.addLine(to: CGPoint(x: w, y: y))
                context.stroke(
                    line,
                    with: .color(isHorizon ? palette.brassOrCobaltAccent : palette.frameBorder.opacity(0.35)),
                    lineWidth: isHorizon ? 2.0 : 1.0
                )

                var ticks = Path()
                ticks.move(to: CGPoint(x: 0, y: y))
                ticks.addLine(to: CGPoint(x: 6, y: y))
                ticks.move(to: CGPoint(x: w - 6, y: y))
                ticks.addLine(to: CGPoint(x: w, y: y))
                context.stroke(ticks, with: .color(palette.brassOrCobaltAccent), lineWidth: 1.0)
            }

            // Obstacles & collectible wax seals
            for entity in state.entities where entity.row >= 0 && entity.row < FoxLaneDodgeState.trackRows {
                let cellLeft = CGFloat(entity.lane) * laneW + 8
                let cellTop = CGFloat(entity.row) * rowH + 6
                let cellW = max(12, laneW - 16)
                let cellH = max(12, rowH - 12)

                switch entity.kind {
                case .lowBarrier:
                    let bh = cellH * 0.56
                    let by = cellTop + (cellH - bh)
                    let rect = CGRect(x: cellLeft, y: by, width: cellW, height: bh)
                    context.fill(Path(rect.offsetBy(dx: 2, dy: 2)), with: .color(palette.shadowInk))
                    context.fill(Path(rect), with: .color(palette.cinnabarOrEmber))
                    context.stroke(Path(rect), with: .color(palette.frameBorder), lineWidth: 1.0)

                case .highArch:
                    let lintelH = cellH * 0.46
                    let legW: CGFloat = 5
                    let lintel = CGRect(x: cellLeft, y: cellTop, width: cellW, height: lintelH)
                    context.fill(Path(lintel.offsetBy(dx: 2, dy: 2)), with: .color(palette.shadowInk))
                    context.fill(Path(lintel), with: .color(palette.prussianOrGold))
                    context.fill(Path(CGRect(x: cellLeft, y: cellTop, width: legW, height: cellH)), with: .color(palette.prussianOrGold))
                    context.fill(Path(CGRect(x: cellLeft + cellW - legW, y: cellTop, width: legW, height: cellH)), with: .color(palette.prussianOrGold))
                    context.stroke(Path(lintel), with: .color(palette.frameBorder), lineWidth: 1.0)

                case .fullPillar:
                    let rect = CGRect(x: cellLeft, y: cellTop, width: cellW, height: cellH)
                    context.fill(Path(rect.offsetBy(dx: 2, dy: 2)), with: .color(palette.shadowInk))
                    context.fill(Path(rect), with: .color(palette.primaryInk))
                    var cross = Path()
                    cross.move(to: CGPoint(x: rect.minX + 4, y: rect.minY + 4))
                    cross.addLine(to: CGPoint(x: rect.maxX - 4, y: rect.maxY - 4))
                    cross.move(to: CGPoint(x: rect.maxX - 4, y: rect.minY + 4))
                    cross.addLine(to: CGPoint(x: rect.minX + 4, y: rect.maxY - 4))
                    context.stroke(cross, with: .color(palette.bgPlate), lineWidth: 1.0)

                case .waxSealBonus:
                    let side = min(cellW, cellH) * 0.86
                    let ox = cellLeft + (cellW - side) * 0.5
                    let oy = cellTop + (cellH - side) * 0.5
                    var oct = Path()
                    for (idx, pt) in KaleidoOctagonalCrestGeometry.octagonVertices(radius: 0.46).enumerated() {
                        let p = CGPoint(x: ox + CGFloat(pt.x) * side, y: oy + CGFloat(pt.y) * side)
                        if idx == 0 { oct.move(to: p) } else { oct.addLine(to: p) }
                    }
                    oct.closeSubpath()
                    context.fill(oct, with: .color(palette.verdigrisOrCeladon))
                    context.stroke(oct, with: .color(palette.frameBorder), lineWidth: 1.0)
                }
            }

            // Sharp geometric Fox Runner Crest in active lane
            let runnerSide = min(laneW * 0.66, rowH * 0.84)
            let stanceScaleY: CGFloat = {
                switch state.stance {
                case .run: return 1.0
                case .jump: return 1.08
                case .duck: return 0.68
                }
            }()
            let stanceLiftY: CGFloat = {
                switch state.stance {
                case .jump: return -6
                case .duck: return 5
                case .run: return 0
                }
            }()
            let rx = CGFloat(state.lane) * laneW + (laneW - runnerSide) * 0.5
            let ry = CGFloat(FoxLaneDodgeState.runnerRow) * rowH + (rowH - runnerSide) * 0.5 + stanceLiftY

            var runnerOct = Path()
            for (idx, pt) in KaleidoOctagonalCrestGeometry.octagonVertices(radius: 0.46).enumerated() {
                let px = rx + CGFloat(pt.x) * runnerSide
                let py = ry + ((CGFloat(pt.y) - 0.5) * stanceScaleY + 0.5) * runnerSide
                if idx == 0 { runnerOct.move(to: CGPoint(x: px, y: py)) } else { runnerOct.addLine(to: CGPoint(x: px, y: py)) }
            }
            runnerOct.closeSubpath()
            context.fill(runnerOct, with: .color(palette.cinnabarOrEmber))
            context.stroke(runnerOct, with: .color(palette.frameBorder), lineWidth: 2.0)

            var foxHead = Path()
            for (idx, pt) in KaleidoOctagonalCrestGeometry.foxReliefPolygon.enumerated() {
                let px = rx + CGFloat(pt.x) * runnerSide
                let py = ry + ((CGFloat(pt.y) - 0.5) * stanceScaleY + 0.5) * runnerSide
                if idx == 0 { foxHead.move(to: CGPoint(x: px, y: py)) } else { foxHead.addLine(to: CGPoint(x: px, y: py)) }
            }
            foxHead.closeSubpath()
            context.fill(foxHead, with: .color(palette.tokens.foxSealReliefColor))
        }
        .frame(maxWidth: .infinity)
        .frame(height: 264)
        .background(palette.bgWell)
        .overlay(Rectangle().strokeBorder(palette.frameBorder, lineWidth: 1))
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: SwipeArcadeConstants.minSwipeThresholdPt)
                .onEnded { value in
                    if let dir = SwipeVectorClassifier.classify(
                        dx: value.translation.width,
                        dy: value.translation.height
                    ) {
                        onCardinalSwipe(dir)
                    }
                }
        )
        .accessibilityElement(children: .ignore)
        .accessibilityIdentifier(SwipeArcadeConstants.idFoxDodgeCanvas)
        .accessibilityLabel(
            "Fox Lane Dodge 3-lane track. Active lane \(state.lane + 1), stance \(state.stance.badgeLabel), score \(state.score), combo \(state.formattedCombo), shields \(state.shields)"
        )
    }
}

private struct Vellum2048BoardView: View {
    let state: Vellum2048State
    let palette: SwipeArcadePalette
    let onCardinalSwipe: (SwipeCardinalDirection) -> Void

    var body: some View {
        let tileRadius = CGFloat(palette.stampCornerRadiusPt)
        let tileShape = RoundedRectangle(cornerRadius: tileRadius, style: .continuous)

        VStack(spacing: 8) {
            ForEach(0..<Vellum2048State.boardSide, id: \.self) { row in
                HStack(spacing: 8) {
                    ForEach(0..<Vellum2048State.boardSide, id: \.self) { col in
                        let value = state.tileAt(row: row, col: col)
                        let pigment = palette.tilePigment(value)
                        let borderW: CGFloat = value >= 64 ? 2.0 : 1.0

                        ZStack {
                            if value > 0 {
                                tileShape
                                    .fill(palette.shadowInk)
                                    .offset(x: 1, y: 1)
                            }
                            tileShape
                                .fill(pigment.fillColor)
                            tileShape
                                .strokeBorder(pigment.borderColor, lineWidth: borderW)

                            if value > 0 {
                                Text("\(value)")
                                    .font(.system(value >= 1024 ? .footnote : .callout, design: .monospaced).weight(.bold))
                                    .foregroundStyle(pigment.foregroundColor)
                                    .minimumScaleFactor(0.65)
                                    .lineLimit(1)
                            }
                        }
                        .frame(maxWidth: .infinity)
                        .frame(height: 58)
                    }
                }
            }
        }
        .padding(8)
        .background(palette.bgWell)
        .overlay(Rectangle().strokeBorder(palette.frameBorder, lineWidth: 1))
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: SwipeArcadeConstants.minSwipeThresholdPt)
                .onEnded { value in
                    if let dir = SwipeVectorClassifier.classify(
                        dx: value.translation.width,
                        dy: value.translation.height
                    ) {
                        onCardinalSwipe(dir)
                    }
                }
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SwipeArcadeConstants.idVellum2048Board)
        .accessibilityLabel(
            "Vellum 2048 4 by 4 press board. Highest tile \(state.highestTile), score \(state.score)"
        )
    }
}

private struct SwipeArcadeOptionalColorSchemeModifier: ViewModifier {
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
