import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - 1. Canonical 5-Channel Output & User Response Feedback Vocabulary

/// Canonical 5 output channels of the Closed-Loop Interaction Engine:
/// `Incoming event` -> `{Importance & urgency, User context, User preferences}` -> `Interaction engine`
/// -> `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`
/// -> `User response` -> `Preference learning` -> feedback loop into `Interaction engine`.
public enum ClosedLoopOutputChannel: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case silentUpdate = "silent_update"
    case visualNotification = "visual_notification"
    case hapticFeedback = "haptic_feedback"
    case soundOrSpeech = "sound_or_speech"
    case combinedAlert = "combined_alert"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .silentUpdate: return "Silent update"
        case .visualNotification: return "Visual notification"
        case .hapticFeedback: return "Haptic feedback"
        case .soundOrSpeech: return "Sound or speech"
        case .combinedAlert: return "Combined alert"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .silentUpdate: return "bell.slash.fill"
        case .visualNotification: return "app.badge.fill"
        case .hapticFeedback: return "iphone.radiowaves.left.and.right"
        case .soundOrSpeech: return "waveform.and.mic"
        case .combinedAlert: return "light.beacon.max.fill"
        }
    }

    public var modalitySummary: String {
        switch self {
        case .silentUpdate:
            return "0 dB badge / Scheduled Summary / silent Live Activity refresh"
        case .visualNotification:
            return "Glanceable Lock Screen / Dynamic Island actionable banner (0 dB audio)"
        case .hapticFeedback:
            return "Eyes-free Core Haptics Taptic signature without speaker disruption"
        case .soundOrSpeech:
            return "Spoken AirPods / CarPlay readback or single semantic earcon"
        case .combinedAlert:
            return "Critical banner + LED/screen flash + urgent multi-pulse Taptic + alarm"
        }
    }

    public var accessibilityIdentifier: String {
        "closed_loop_ios_channel_\(rawValue)"
    }
}

/// User feedback signals feeding the closed-loop preference learner.
public enum ClosedLoopUserResponse: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case completedInline = "completed_inline"
    case dismissedInFocus = "dismissed_in_focus"
    case missedOnSilent = "missed_on_silent"
    case headGestureConfirmed = "head_gesture_confirmed"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayName: String {
        switch self {
        case .completedInline: return "Completed inline"
        case .dismissedInFocus: return "Dismissed in focus"
        case .missedOnSilent: return "Missed on silent"
        case .headGestureConfirmed: return "Head gesture confirmed"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .completedInline: return "checkmark.circle.fill"
        case .dismissedInFocus: return "moon.zzz.fill"
        case .missedOnSilent: return "exclamationmark.bubble.fill"
        case .headGestureConfirmed: return "airpodspro"
        }
    }

    /// Deterministic permille adaptation vector applied to learned channel offsets on feedback.
    public var learnedChannelDeltasPermille: [ClosedLoopOutputChannel: Int] {
        switch self {
        case .completedInline:
            return [
                .silentUpdate: -50,
                .visualNotification: 280,
                .hapticFeedback: 180,
                .soundOrSpeech: 80,
                .combinedAlert: -80,
            ]
        case .dismissedInFocus:
            return [
                .silentUpdate: 480,
                .visualNotification: -360,
                .hapticFeedback: -260,
                .soundOrSpeech: -420,
                .combinedAlert: -480,
            ]
        case .missedOnSilent:
            return [
                .silentUpdate: -780,
                .visualNotification: 560,
                .hapticFeedback: 660,
                .soundOrSpeech: 240,
                .combinedAlert: 160,
            ]
        case .headGestureConfirmed:
            return [
                .silentUpdate: -160,
                .visualNotification: -120,
                .hapticFeedback: 120,
                .soundOrSpeech: 560,
                .combinedAlert: -100,
            ]
        }
    }
}

// MARK: - 2. Incoming Event Presets & 3 Converging Input Models

/// Canonical 5 interactive event preset chips for the iOS Closed-Loop Studio card.
public enum ClosedLoopEventPreset: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case focusChatPing = "focus_chat_ping"
    case calendarTtl10m = "calendar_ttl_10m"
    case bankWireAlert = "bank_wire_alert"
    case smokeEmergency = "smoke_emergency"
    case trebuchet15sDuel = "trebuchet_15s_duel"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var chipTitle: String {
        switch self {
        case .focusChatPing: return "Focus Chat Ping"
        case .calendarTtl10m: return "Calendar TTL (10m)"
        case .bankWireAlert: return "Bank Wire Alert"
        case .smokeEmergency: return "Smoke Emergency"
        case .trebuchet15sDuel: return "Trebuchet 15s Duel"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .focusChatPing: return "message.badge.filled.fill"
        case .calendarTtl10m: return "calendar.badge.clock"
        case .bankWireAlert: return "building.columns.fill"
        case .smokeEmergency: return "flame.fill"
        case .trebuchet15sDuel: return "timer.square"
        }
    }

    public var accessibilityIdentifier: String {
        "closed_loop_ios_preset_\(rawValue)"
    }

    public var incomingEvent: ClosedLoopIncomingEvent {
        switch self {
        case .focusChatPing:
            return ClosedLoopIncomingEvent(
                id: rawValue,
                title: chipTitle,
                domainCategory: "messaging",
                importancePermille: 580,
                urgencyPermille: 540,
                timeToDeadlineSeconds: nil,
                safetyCritical: false,
                requestedAiSummary: true,
                rawPayload: "Design thread: Can you review the 4-bit KV-cache diff after your focus block?",
                requestedToolWireName: "os_personal_bridge",
                requiresOutboundOrPrivilegedTool: false,
                requiresNetworkOrLanTool: false,
                autoExecutionRequested: false
            )
        case .calendarTtl10m:
            return ClosedLoopIncomingEvent(
                id: rawValue,
                title: chipTitle,
                domainCategory: "calendar",
                importancePermille: 760,
                urgencyPermille: 840,
                timeToDeadlineSeconds: 600,
                safetyCritical: false,
                requestedAiSummary: true,
                rawPayload: "Architecture Review starts in 10m — 6m walk to Studio B.",
                requestedToolWireName: "schedule_local_trigger",
                requiresOutboundOrPrivilegedTool: false,
                requiresNetworkOrLanTool: false,
                autoExecutionRequested: false
            )
        case .bankWireAlert:
            return ClosedLoopIncomingEvent(
                id: rawValue,
                title: chipTitle,
                domainCategory: "banking",
                importancePermille: 880,
                urgencyPermille: 820,
                timeToDeadlineSeconds: 300,
                safetyCritical: false,
                requestedAiSummary: true,
                rawPayload: "Wire transfer USD 12,450.00 staged — verbatim amount & Face ID verification required.",
                requestedToolWireName: "pq_identity_wallet",
                requiresOutboundOrPrivilegedTool: true,
                requiresNetworkOrLanTool: false,
                autoExecutionRequested: false
            )
        case .smokeEmergency:
            return ClosedLoopIncomingEvent(
                id: rawValue,
                title: chipTitle,
                domainCategory: "security",
                importancePermille: 1_000,
                urgencyPermille: 1_000,
                timeToDeadlineSeconds: 5,
                safetyCritical: true,
                requestedAiSummary: true,
                rawPayload: "On-device SoundAnalysis siren detector: Smoke / CO alarm (98% confidence, 0 B audio egress).",
                requestedToolWireName: "hotswap_omni_modality",
                requiresOutboundOrPrivilegedTool: false,
                requiresNetworkOrLanTool: false,
                autoExecutionRequested: false
            )
        case .trebuchet15sDuel:
            return ClosedLoopIncomingEvent(
                id: rawValue,
                title: chipTitle,
                domainCategory: "news",
                importancePermille: 740,
                urgencyPermille: 910,
                timeToDeadlineSeconds: 15,
                safetyCritical: false,
                requestedAiSummary: true,
                rawPayload: "Trebuchet Live Duel T-15s · +1.42% vs +0.88% benchmark · Final countdown window.",
                requestedToolWireName: "sculpt_ui_surface",
                requiresOutboundOrPrivilegedTool: false,
                requiresNetworkOrLanTool: false,
                autoExecutionRequested: false
            )
        }
    }
}

/// Incoming event entering the Closed-Loop Interaction Engine.
public struct ClosedLoopIncomingEvent: Codable, Identifiable, Hashable, Sendable, Equatable {
    public var id: String
    public var title: String
    public var domainCategory: String
    public var importancePermille: Int
    public var urgencyPermille: Int
    public var timeToDeadlineSeconds: Int?
    public var safetyCritical: Bool
    public var requestedAiSummary: Bool
    public var rawPayload: String
    public var requestedToolWireName: String
    public var requiresOutboundOrPrivilegedTool: Bool
    public var requiresNetworkOrLanTool: Bool
    public var autoExecutionRequested: Bool

    public init(
        id: String,
        title: String,
        domainCategory: String,
        importancePermille: Int,
        urgencyPermille: Int,
        timeToDeadlineSeconds: Int? = nil,
        safetyCritical: Bool = false,
        requestedAiSummary: Bool = true,
        rawPayload: String = "",
        requestedToolWireName: String = "sculpt_ui_surface",
        requiresOutboundOrPrivilegedTool: Bool = false,
        requiresNetworkOrLanTool: Bool = false,
        autoExecutionRequested: Bool = false
    ) {
        self.id = id
        self.title = title
        self.domainCategory = domainCategory.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.importancePermille = min(1_000, max(0, importancePermille))
        self.urgencyPermille = min(1_000, max(0, urgencyPermille))
        self.timeToDeadlineSeconds = timeToDeadlineSeconds.map { max(0, $0) }
        self.safetyCritical = safetyCritical
        self.requestedAiSummary = requestedAiSummary
        self.rawPayload = rawPayload
        self.requestedToolWireName = requestedToolWireName.trimmingCharacters(in: .whitespacesAndNewlines)
        self.requiresOutboundOrPrivilegedTool = requiresOutboundOrPrivilegedTool
        self.requiresNetworkOrLanTool = requiresNetworkOrLanTool
        self.autoExecutionRequested = autoExecutionRequested
    }
}

/// Input Node 1/3: Computed `Importance & urgency` synthesis.
public struct ClosedLoopImportanceUrgencyAssessment: Codable, Hashable, Sendable, Equatable {
    public let importancePermille: Int
    public let urgencyPermille: Int
    public let deadlineBoostPermille: Int
    public let compositePriorityPermille: Int
    public let safetyCritical: Bool
    public let higInterruptionTier: IosHigInterruptionTier
}

/// Input Node 2/3: Live `User context` across all 7 postures, `<=5%` dead-battery reserve, AirPods, and Air-Gap lock.
public struct ClosedLoopUserContext: Codable, Hashable, Sendable, Equatable {
    public static let deadBatteryReserveThresholdPct: Int = 5

    public var posture: IosUserPosture
    public var batteryPct: Int
    public var airPodsConnected: Bool
    public var airGapHardLock: Bool
    public var isPadIdiom: Bool

    public var isDeadBatteryReserve: Bool {
        batteryPct <= Self.deadBatteryReserveThresholdPct
    }

    public init(
        posture: IosUserPosture = .deepWork,
        batteryPct: Int = 82,
        airPodsConnected: Bool = false,
        airGapHardLock: Bool = true,
        isPadIdiom: Bool = false
    ) {
        self.posture = posture
        self.batteryPct = min(100, max(0, batteryPct))
        self.airPodsConnected = airPodsConnected
        self.airGapHardLock = airGapHardLock
        self.isPadIdiom = isPadIdiom
    }
}

/// Input Node 3/3: `User preferences` combining explicit + learned permille offsets strictly clamped to `[-2500, +2500]`.
public struct ClosedLoopUserPreferences: Codable, Hashable, Sendable, Equatable {
    public static let minOffsetPermille: Int = -2_500
    public static let maxOffsetPermille: Int = 2_500

    public var explicitOffsetsPermille: [ClosedLoopOutputChannel: Int]
    public var learnedOffsetsPermille: [ClosedLoopOutputChannel: Int]
    public var preferAiSummary: Bool

    public static func clampPermille(_ value: Int) -> Int {
        min(maxOffsetPermille, max(minOffsetPermille, value))
    }

    public init(
        explicitOffsetsPermille: [ClosedLoopOutputChannel: Int] = [:],
        learnedOffsetsPermille: [ClosedLoopOutputChannel: Int] = [:],
        preferAiSummary: Bool = true
    ) {
        var clampedExplicit: [ClosedLoopOutputChannel: Int] = [:]
        var clampedLearned: [ClosedLoopOutputChannel: Int] = [:]
        for channel in ClosedLoopOutputChannel.allCases {
            clampedExplicit[channel] = Self.clampPermille(explicitOffsetsPermille[channel] ?? 0)
            clampedLearned[channel] = Self.clampPermille(learnedOffsetsPermille[channel] ?? 0)
        }
        self.explicitOffsetsPermille = clampedExplicit
        self.learnedOffsetsPermille = clampedLearned
        self.preferAiSummary = preferAiSummary
    }

    public func explicitOffset(for channel: ClosedLoopOutputChannel) -> Int {
        Self.clampPermille(explicitOffsetsPermille[channel] ?? 0)
    }

    public func learnedOffset(for channel: ClosedLoopOutputChannel) -> Int {
        Self.clampPermille(learnedOffsetsPermille[channel] ?? 0)
    }

    /// Merged `explicit + learned` permille preference offset clamped strictly to `[-2500, +2500]`.
    public func effectiveOffsetPermille(for channel: ClosedLoopOutputChannel) -> Int {
        Self.clampPermille(explicitOffset(for: channel) + learnedOffset(for: channel))
    }

    public var hasNonZeroLearnedOffsets: Bool {
        ClosedLoopOutputChannel.allCases.contains { learnedOffset(for: $0) != 0 }
    }
}

// MARK: - 3. Safety Invariant Audit, Transitions & Pure Evaluator

/// Structured audit of the 4 hard safety invariants on every closed-loop decision.
public struct ClosedLoopSafetyAudit: Codable, Hashable, Sendable, Equatable {
    public let safetyCriticalFloorApplied: Bool
    public let deadBatteryReserveClamped: Bool
    public let aiSummaryAllowed: Bool
    public let aiSummaryBlockedDomainOrReason: String?
    public let deliveryCopyMode: String
    public let untrustedTaintDetected: Bool
    public let outboundOrPrivilegedAutoExecBlocked: Bool
    public let autoExecutionPermitted: Bool
    public let airGapHardLockActive: Bool
    public let networkOrLanToolBlockedByAirGap: Bool
    public let cloudEgressBytes: Int
}

/// Complete deterministic evaluation of an incoming event across all 5 output channels.
public struct ClosedLoopChannelEvaluation: Codable, Hashable, Sendable, Equatable {
    public let event: ClosedLoopIncomingEvent
    public let importanceUrgency: ClosedLoopImportanceUrgencyAssessment
    public let context: ClosedLoopUserContext
    public let preferences: ClosedLoopUserPreferences
    public let channelScoresPermille: [ClosedLoopOutputChannel: Int]
    public let rawTopChannelBeforeSafetyClamps: ClosedLoopOutputChannel
    public let selectedChannel: ClosedLoopOutputChannel
    public let semanticTaptic: IosSemanticTaptic
    public let safetyAudit: ClosedLoopSafetyAudit
    public let rationaleSummary: String

    public func score(for channel: ClosedLoopOutputChannel) -> Int {
        channelScoresPermille[channel] ?? 0
    }
}

/// Records a live `previousChannel -> updatedChannel` transition after user response, undo, or reset.
public struct ClosedLoopChannelTransition: Codable, Hashable, Sendable, Equatable {
    public enum TriggerKind: Codable, Hashable, Sendable, Equatable {
        case userResponse(ClosedLoopUserResponse)
        case undoStep
        case resetLearned
    }

    public let stepNumber: Int
    public let trigger: TriggerKind
    public let previousChannel: ClosedLoopOutputChannel
    public let updatedChannel: ClosedLoopOutputChannel
    public let appliedDeltasPermille: [ClosedLoopOutputChannel: Int]

    public var didChangeChannel: Bool {
        previousChannel != updatedChannel
    }

    public var triggerLabel: String {
        switch trigger {
        case .userResponse(let response):
            return response.displayName
        case .undoStep:
            return "Undo last learning step"
        case .resetLearned:
            return "Reset learned preferences"
        }
    }

    public var formattedArrowLine: String {
        "\(previousChannel.displayName) -> \(updatedChannel.displayName)"
    }
}

/// Pure value-type state snapshot for 32-step bounded undo.
public struct ClosedLoopUndoSnapshot: Codable, Hashable, Sendable, Equatable {
    public let stepNumber: Int
    public let learnedOffsetsPermille: [ClosedLoopOutputChannel: Int]
    public let previousTransition: ClosedLoopChannelTransition?
}

/// Pure value-type closed-loop interaction & preference learning engine.
public enum ClosedLoopPreferenceEvaluator {
    public static let maxUndoStackDepth: Int = 32

    /// Canonical 5-domain AI-summary factual distortion blocklist (`Verbatim only`).
    public static let aiSummaryBlockedDomains5: Set<String> = [
        "banking",
        "legal",
        "medical",
        "news",
        "security",
    ]

    /// Outbound / privileged tools blocked from auto-execution under `<UNTRUSTED_*>` taint.
    public static let outboundOrPrivilegedToolWireNames: Set<String> = [
        "package_and_share_workspace",
        "pair_lan_node",
        "pq_identity_wallet",
        "export_encrypted_backup",
        "os_personal_bridge",
        "connect_openrouter_catalog",
        "manage_model_download",
        "configure_and_register_endpoint",
        "discover_and_probe_endpoints",
        "bind_workload_routing_matrix",
    ]

    /// Network / LAN / cloud tools blocked when `airGapHardLock == true`.
    public static let networkAndLanToolWireNames: Set<String> = [
        "pair_lan_node",
        "package_and_share_workspace",
        "connect_openrouter_catalog",
        "manage_model_download",
        "configure_and_register_endpoint",
        "discover_and_probe_endpoints",
        "bind_workload_routing_matrix",
    ]

    /// Computes Input 1 (`Importance & urgency`).
    public static func assessImportanceAndUrgency(
        for event: ClosedLoopIncomingEvent
    ) -> ClosedLoopImportanceUrgencyAssessment {
        if event.safetyCritical {
            return ClosedLoopImportanceUrgencyAssessment(
                importancePermille: 1_000,
                urgencyPermille: 1_000,
                deadlineBoostPermille: 200,
                compositePriorityPermille: 1_000,
                safetyCritical: true,
                higInterruptionTier: .critical
            )
        }

        let deadlineBoost: Int
        if let ttl = event.timeToDeadlineSeconds {
            if ttl <= 30 {
                deadlineBoost = 140
            } else if ttl <= 600 {
                deadlineBoost = 80
            } else if ttl <= 1_800 {
                deadlineBoost = 35
            } else {
                deadlineBoost = 0
            }
        } else {
            deadlineBoost = 0
        }

        let weighted = (event.importancePermille * 45 + event.urgencyPermille * 55) / 100
        let composite = min(1_000, max(0, weighted + deadlineBoost))
        let tier: IosHigInterruptionTier
        if composite >= 780 {
            tier = .timeSensitive
        } else if composite >= 450 {
            tier = .active
        } else {
            tier = .passive
        }

        return ClosedLoopImportanceUrgencyAssessment(
            importancePermille: event.importancePermille,
            urgencyPermille: event.urgencyPermille,
            deadlineBoostPermille: deadlineBoost,
            compositePriorityPermille: composite,
            safetyCritical: false,
            higInterruptionTier: tier
        )
    }

    /// Detects `<UNTRUSTED_*>` fence markers (e.g. `<UNTRUSTED_OCR>`, `<UNTRUSTED_PEER_MSG>`, `<UNTRUSTED_WEB>`).
    public static func containsUntrustedTaint(_ text: String) -> Bool {
        let upper = text.uppercased()
        if upper.contains("<UNTRUSTED_") || upper.contains("</UNTRUSTED_") {
            return true
        }
        return false
    }

    public static func isDomainBlockedForAiSummary(_ domainCategory: String) -> Bool {
        let normalized = domainCategory.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return aiSummaryBlockedDomains5.contains(normalized)
    }

    /// Evaluates all 5 output channel scores and applies the 4 hard safety invariants.
    public static func evaluate(
        event: ClosedLoopIncomingEvent,
        context: ClosedLoopUserContext,
        preferences: ClosedLoopUserPreferences
    ) -> ClosedLoopChannelEvaluation {
        let priorityAssessment = assessImportanceAndUrgency(for: event)
        let p = priorityAssessment.compositePriorityPermille

        // 1. Base channel scores from Importance & Urgency + User Context (7 postures, AirPods, <=5% battery)
        var silentBase = 1_000 - (p * 75) / 100
        var visualBase = 320 + (p * 55) / 100
        var hapticBase = 260 + (p * 62) / 100
        var soundBase = 120 + (p * 64) / 100
        var combinedBase = p >= 900 ? (340 + (p * 68) / 100) : (-120 + (p * 55) / 100)

        switch context.posture {
        case .deepWork:
            silentBase += 40
            visualBase += 60
            hapticBase -= 20
            soundBase -= 260
            if !event.safetyCritical { combinedBase -= 280 }
        case .walking:
            visualBase += 40
            hapticBase += 190
            soundBase -= 90
        case .driving:
            silentBase += 60
            visualBase -= 450
            hapticBase += 60
            soundBase += 340
        case .pocketed:
            visualBase -= 420
            hapticBase += 280
            soundBase -= 140
        case .sleeping:
            silentBase += 320
            visualBase -= 500
            hapticBase -= 380
            soundBase -= 550
            if !event.safetyCritical { combinedBase -= 600 }
        case .headphonesOn:
            visualBase -= 60
            hapticBase += 30
            soundBase += 360
        case .glanceLockScreen:
            visualBase += 180
            hapticBase += 40
            soundBase -= 90
        }

        if context.airPodsConnected && context.posture != .sleeping {
            soundBase += 280
        }
        if context.isDeadBatteryReserve {
            hapticBase += 420
            soundBase -= 700
            combinedBase -= 700
            visualBase -= 320
        }
        if event.safetyCritical {
            combinedBase += 750
        }

        // 2. Merge clamped explicit + learned user preference offsets ([-2500, +2500])
        var scores: [ClosedLoopOutputChannel: Int] = [
            .silentUpdate: silentBase + preferences.effectiveOffsetPermille(for: .silentUpdate),
            .visualNotification: visualBase + preferences.effectiveOffsetPermille(for: .visualNotification),
            .hapticFeedback: hapticBase + preferences.effectiveOffsetPermille(for: .hapticFeedback),
            .soundOrSpeech: soundBase + preferences.effectiveOffsetPermille(for: .soundOrSpeech),
            .combinedAlert: combinedBase + preferences.effectiveOffsetPermille(for: .combinedAlert),
        ]

        // Deterministic tie-break order across the 5 canonical channels
        let tieBreakOrder: [ClosedLoopOutputChannel] = [
            .combinedAlert,
            .soundOrSpeech,
            .hapticFeedback,
            .visualNotification,
            .silentUpdate,
        ]
        let rawWinner = tieBreakOrder.max { lhs, rhs in
            (scores[lhs] ?? 0) < (scores[rhs] ?? 0)
        } ?? .visualNotification

        // 3. Enforce the 4 Hard Safety & Battery Invariants
        var selected = rawWinner
        var safetyFloorApplied = false
        var deadBatteryClamped = false

        if event.safetyCritical {
            // Invariant 1: Life-safety NEVER downgrades to .silentUpdate
            // (.combinedAlert normally, or .hapticFeedback Express Transit reserve when batteryPct <= 5)
            safetyFloorApplied = true
            if context.isDeadBatteryReserve {
                deadBatteryClamped = true
                selected = .hapticFeedback
                scores[.hapticFeedback] = max(scores[.hapticFeedback] ?? 0, (scores[.silentUpdate] ?? 0) + 500)
            } else {
                selected = .combinedAlert
                scores[.combinedAlert] = max(scores[.combinedAlert] ?? 0, (scores[.silentUpdate] ?? 0) + 500)
            }
        } else if context.isDeadBatteryReserve {
            // <=5% dead-battery power reserve clamp: block high-drain speaker/torch/bright wakeups
            if selected == .combinedAlert || selected == .soundOrSpeech {
                deadBatteryClamped = true
                selected = p >= 480 ? .hapticFeedback : .silentUpdate
            } else if selected == .visualNotification {
                deadBatteryClamped = true
                selected = p >= 520 ? .hapticFeedback : .silentUpdate
            }
        }

        // Invariant 2: 5-domain AI-summary blocklist (banking, legal, medical, news, security) -> Verbatim only
        let domainBlocked = isDomainBlockedForAiSummary(event.domainCategory)
        let aiSummaryAllowed = event.requestedAiSummary
            && preferences.preferAiSummary
            && !domainBlocked
            && !event.safetyCritical
        let aiBlockedReason: String?
        if domainBlocked {
            aiBlockedReason = "BLOCKED_AI_SUMMARY_DOMAIN[\(event.domainCategory)]"
        } else if event.safetyCritical {
            aiBlockedReason = "BLOCKED_AI_SUMMARY_SAFETY_CRITICAL"
        } else {
            aiBlockedReason = nil
        }

        // Invariant 3: <UNTRUSTED_*> taint blocks outbound / privileged auto-execution
        let taintDetected = containsUntrustedTaint(event.rawPayload)
        let isPrivilegedOrOutbound = event.requiresOutboundOrPrivilegedTool
            || outboundOrPrivilegedToolWireNames.contains(event.requestedToolWireName)
        let outboundBlockedByTaint = taintDetected
            && (isPrivilegedOrOutbound || event.autoExecutionRequested || !event.requestedToolWireName.isEmpty)

        // Invariant 4: airGapHardLock blocks network/LAN tools (0 B cloud egress)
        let isNetworkOrLan = event.requiresNetworkOrLanTool
            || networkAndLanToolWireNames.contains(event.requestedToolWireName)
        let networkBlockedByAirGap = context.airGapHardLock && isNetworkOrLan

        let autoExecPermitted = event.autoExecutionRequested
            && !taintDetected
            && !isPrivilegedOrOutbound
            && !networkBlockedByAirGap

        let taptic: IosSemanticTaptic = {
            if context.isDeadBatteryReserve && selected == .hapticFeedback {
                return .expressTransitDeadBattery
            }
            switch selected {
            case .silentUpdate:
                return .none
            case .visualNotification:
                return context.posture == .deepWork ? .none : .lightTick
            case .hapticFeedback:
                return p >= 800 ? .warningDoublePulse : .customVipSignature
            case .soundOrSpeech:
                return .lightTick
            case .combinedAlert:
                return .errorReject
            }
        }()

        let audit = ClosedLoopSafetyAudit(
            safetyCriticalFloorApplied: safetyFloorApplied,
            deadBatteryReserveClamped: deadBatteryClamped,
            aiSummaryAllowed: aiSummaryAllowed,
            aiSummaryBlockedDomainOrReason: aiBlockedReason,
            deliveryCopyMode: aiSummaryAllowed ? "AI summary allowed" : "Verbatim only",
            untrustedTaintDetected: taintDetected,
            outboundOrPrivilegedAutoExecBlocked: outboundBlockedByTaint,
            autoExecutionPermitted: autoExecPermitted,
            airGapHardLockActive: context.airGapHardLock,
            networkOrLanToolBlockedByAirGap: networkBlockedByAirGap,
            cloudEgressBytes: 0
        )

        var guards: [String] = []
        if safetyFloorApplied { guards.append("LIFE-SAFETY FLOOR") }
        if deadBatteryClamped { guards.append("<=5% RESERVE CLAMP") }
        if !aiSummaryAllowed { guards.append("VERBATIM ONLY") }
        if outboundBlockedByTaint { guards.append("<UNTRUSTED_*> AUTO-EXEC BLOCKED") }
        if networkBlockedByAirGap { guards.append("AIR-GAP LAN/WAN BLOCKED") }
        let guardSuffix = guards.isEmpty ? "0 B WAN" : guards.joined(separator: " · ")

        let rationale = "\(selected.displayName) (\(scores[selected] ?? 0)‰) · Posture \(context.posture.displayName) · Battery \(context.batteryPct)% · \(guardSuffix)"

        return ClosedLoopChannelEvaluation(
            event: event,
            importanceUrgency: priorityAssessment,
            context: context,
            preferences: preferences,
            channelScoresPermille: scores,
            rawTopChannelBeforeSafetyClamps: rawWinner,
            selectedChannel: selected,
            semanticTaptic: taptic,
            safetyAudit: audit,
            rationaleSummary: rationale
        )
    }

    /// Pure closed-loop learning step applying a `ClosedLoopUserResponse` with 32-step undo journaling.
    public static func applyUserResponse(
        _ response: ClosedLoopUserResponse,
        event: ClosedLoopIncomingEvent,
        context: ClosedLoopUserContext,
        preferences: ClosedLoopUserPreferences,
        undoStack: [ClosedLoopUndoSnapshot],
        learningStepCount: Int,
        lastTransition: ClosedLoopChannelTransition?
    ) -> (
        updatedPreferences: ClosedLoopUserPreferences,
        updatedEvaluation: ClosedLoopChannelEvaluation,
        updatedUndoStack: [ClosedLoopUndoSnapshot],
        updatedStepCount: Int,
        transition: ClosedLoopChannelTransition
    ) {
        let beforeEval = evaluate(event: event, context: context, preferences: preferences)
        let snapshot = ClosedLoopUndoSnapshot(
            stepNumber: learningStepCount,
            learnedOffsetsPermille: preferences.learnedOffsetsPermille,
            previousTransition: lastTransition
        )
        var nextStack = undoStack
        nextStack.append(snapshot)
        if nextStack.count > maxUndoStackDepth {
            nextStack.removeFirst(nextStack.count - maxUndoStackDepth)
        }

        var deltas = response.learnedChannelDeltasPermille
        // When completedInline, also reinforce whichever active channel succeeded
        if response == .completedInline {
            deltas[beforeEval.selectedChannel, default: 0] += 140
        }

        var nextPrefs = preferences
        for channel in ClosedLoopOutputChannel.allCases {
            let currentLearned = nextPrefs.learnedOffset(for: channel)
            let delta = deltas[channel] ?? 0
            nextPrefs.learnedOffsetsPermille[channel] = ClosedLoopUserPreferences.clampPermille(currentLearned + delta)
        }

        let nextStep = learningStepCount + 1
        let afterEval = evaluate(event: event, context: context, preferences: nextPrefs)
        let transition = ClosedLoopChannelTransition(
            stepNumber: nextStep,
            trigger: .userResponse(response),
            previousChannel: beforeEval.selectedChannel,
            updatedChannel: afterEval.selectedChannel,
            appliedDeltasPermille: deltas
        )
        return (nextPrefs, afterEval, nextStack, nextStep, transition)
    }
}

// MARK: - 4. Observable MainActor Store (`ClosedLoopPreferenceStore`)

/// Reactive `@MainActor` Closed-Loop Preference Learning Store driving the SwiftUI Studio card
/// and supporting 1-tap `recordResponse(_:)`, 32-step `undoLastLearningStep()`, and `resetLearnedPreferences()`.
@MainActor
public final class ClosedLoopPreferenceStore: ObservableObject {
    public static let maxUndoSteps: Int = ClosedLoopPreferenceEvaluator.maxUndoStackDepth

    @Published public private(set) var selectedPreset: ClosedLoopEventPreset
    @Published public private(set) var currentEvent: ClosedLoopIncomingEvent
    @Published public private(set) var context: ClosedLoopUserContext
    @Published public private(set) var preferences: ClosedLoopUserPreferences
    @Published public private(set) var evaluation: ClosedLoopChannelEvaluation
    @Published public private(set) var undoStack: [ClosedLoopUndoSnapshot] = []
    @Published public private(set) var learningStepCount: Int = 0
    @Published public private(set) var lastTransition: ClosedLoopChannelTransition?
    public let isPreviewSandbox: Bool

    public var canUndo: Bool {
        !undoStack.isEmpty
    }

    public var undoStackCount: Int {
        undoStack.count
    }

    public init(
        initialPreset: ClosedLoopEventPreset = .focusChatPing,
        initialEvent: ClosedLoopIncomingEvent? = nil,
        context: ClosedLoopUserContext = ClosedLoopUserContext(),
        preferences: ClosedLoopUserPreferences = ClosedLoopUserPreferences(),
        isPreviewSandbox: Bool = false
    ) {
        let resolvedEvent = initialEvent ?? initialPreset.incomingEvent
        self.selectedPreset = initialPreset
        self.currentEvent = resolvedEvent
        self.context = context
        self.preferences = preferences
        self.isPreviewSandbox = isPreviewSandbox
        self.evaluation = ClosedLoopPreferenceEvaluator.evaluate(
            event: resolvedEvent,
            context: context,
            preferences: preferences
        )
    }

    public func selectPreset(_ preset: ClosedLoopEventPreset) {
        selectedPreset = preset
        currentEvent = preset.incomingEvent
        recomputeEvaluation()
    }

    public func setCustomEvent(_ event: ClosedLoopIncomingEvent) {
        currentEvent = event
        recomputeEvaluation()
    }

    public func updateContext(_ nextContext: ClosedLoopUserContext) {
        guard nextContext != context else { return }
        context = nextContext
        recomputeEvaluation()
    }

    public func syncAmbientContext(posture: IosUserPosture, batteryPct: Int) {
        var updated = context
        updated.posture = posture
        updated.batteryPct = min(100, max(0, batteryPct))
        updateContext(updated)
    }

    public func setExplicitOffsetPermille(_ offsetPermille: Int, for channel: ClosedLoopOutputChannel) {
        preferences.explicitOffsetsPermille[channel] = ClosedLoopUserPreferences.clampPermille(offsetPermille)
        recomputeEvaluation()
    }

    public func setPreferAiSummary(_ allowed: Bool) {
        preferences.preferAiSummary = allowed
        recomputeEvaluation()
    }

    @discardableResult
    public func recordResponse(_ response: ClosedLoopUserResponse) -> ClosedLoopChannelTransition {
        let result = ClosedLoopPreferenceEvaluator.applyUserResponse(
            response,
            event: currentEvent,
            context: context,
            preferences: preferences,
            undoStack: undoStack,
            learningStepCount: learningStepCount,
            lastTransition: lastTransition
        )
        preferences = result.updatedPreferences
        evaluation = result.updatedEvaluation
        undoStack = result.updatedUndoStack
        learningStepCount = result.updatedStepCount
        lastTransition = result.transition
        evaluation.semanticTaptic.playIfAvailable()
        return result.transition
    }

    @discardableResult
    public func undoLastLearningStep() -> Bool {
        guard let snapshot = undoStack.popLast() else {
            return false
        }
        let previousChannel = evaluation.selectedChannel
        preferences.learnedOffsetsPermille = snapshot.learnedOffsetsPermille
        learningStepCount = snapshot.stepNumber
        evaluation = ClosedLoopPreferenceEvaluator.evaluate(
            event: currentEvent,
            context: context,
            preferences: preferences
        )
        lastTransition = ClosedLoopChannelTransition(
            stepNumber: learningStepCount,
            trigger: .undoStep,
            previousChannel: previousChannel,
            updatedChannel: evaluation.selectedChannel,
            appliedDeltasPermille: [:]
        )
        IosSemanticTaptic.lightTick.playIfAvailable()
        return true
    }

    public func resetLearnedPreferences() {
        let previousChannel = evaluation.selectedChannel
        preferences = ClosedLoopUserPreferences(
            explicitOffsetsPermille: preferences.explicitOffsetsPermille,
            learnedOffsetsPermille: [:],
            preferAiSummary: preferences.preferAiSummary
        )
        undoStack.removeAll()
        learningStepCount = 0
        evaluation = ClosedLoopPreferenceEvaluator.evaluate(
            event: currentEvent,
            context: context,
            preferences: preferences
        )
        lastTransition = ClosedLoopChannelTransition(
            stepNumber: 0,
            trigger: .resetLearned,
            previousChannel: previousChannel,
            updatedChannel: evaluation.selectedChannel,
            appliedDeltasPermille: [:]
        )
        IosSemanticTaptic.lightTick.playIfAvailable()
    }

    private func recomputeEvaluation() {
        evaluation = ClosedLoopPreferenceEvaluator.evaluate(
            event: currentEvent,
            context: context,
            preferences: preferences
        )
    }
}

// MARK: - 5. Interactive SwiftUI View (`ClosedLoopPreferenceEngineIosCard`)

/// Native iOS/iPadOS SwiftUI realization of the Closed-Loop Interaction Engine:
/// `Incoming event` -> `{Importance & urgency, User context, User preferences}` -> `Interaction engine`
/// -> `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`
/// -> `User response` -> `Preference learning` -> feedback loop into `Interaction engine`.
///
/// Enforces `>= 44x44pt` touch targets on every chip & response button, scales cleanly across
/// `.xSmall ... .accessibility5` Dynamic Type without clamping, and honors Kaleido Day & Nocturne Night.
public struct ClosedLoopPreferenceEngineIosCard: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass

    @ScaledMetric(relativeTo: .body) private var bodyPointSize: CGFloat = 16
    @ScaledMetric(relativeTo: .footnote) private var receiptPointSize: CGFloat = 13

    @ObservedObject private var store: ClosedLoopPreferenceStore
    public let palette: IosPart1SurfacePalette

    public init(
        store: ClosedLoopPreferenceStore,
        palette: IosPart1SurfacePalette = .resolve(.kaleidoDay)
    ) {
        self.store = store
        self.palette = palette
    }

    public var body: some View {
        let eval = store.evaluation
        VStack(alignment: .leading, spacing: 14) {
            cardHeaderSection
            eventPresetsSelectorSection
            convergingInputsGrid(eval: eval)
            engineDecisionAndTransitionBanner(eval: eval)
            fiveOutputChannelsSection(eval: eval)
            userResponseFeedbackSection
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.cardColor)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(palette.borderColor, lineWidth: 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("closed_loop_preference_engine_card")
    }

    private var cardHeaderSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 10) {
                    titleTextBlock
                    Spacer(minLength: 8)
                    honestyModePill
                }
                VStack(alignment: .leading, spacing: 8) {
                    titleTextBlock
                    honestyModePill
                }
            }

            Text(
                SelfwareBiDi.isolateTechnicalTokens(
                    in: "Incoming event -> {Importance & urgency · User context · User preferences} -> Interaction engine -> 5 Channels -> User response -> Preference learning"
                )
            )
            .font(.system(size: max(13, receiptPointSize), weight: .medium, design: .monospaced))
            .foregroundStyle(palette.secondaryInkColor)
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var titleTextBlock: some View {
        Text("Closed-Loop 5-Channel Interaction & Preference Learning Engine")
            .font(.title3.weight(.bold))
            .foregroundStyle(palette.primaryInkColor)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityAddTraits(.isHeader)
    }

    private var honestyModePill: some View {
        let label = store.isPreviewSandbox
            ? "PREVIEW SANDBOX · 0 B WAN"
            : "LOCAL ENGINE · 0 B WAN"
        let bg = store.isPreviewSandbox ? palette.warningFillColor : palette.accentTintFillColor
        let fg = store.isPreviewSandbox ? palette.warningInkColor : palette.accentTintInkColor
        return Text(SelfwareBiDi.isolateTechnicalTokens(in: label))
            .font(.system(size: max(13, receiptPointSize), weight: .bold, design: .monospaced))
            .foregroundStyle(fg)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(bg)
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(palette.borderColor, lineWidth: 1.0)
            )
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    @ViewBuilder
    private var eventPresetsSelectorSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("1. Incoming Event Preset")
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            if dynamicTypeSize.isAccessibilitySize || horizontalSizeClass != .regular {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(ClosedLoopEventPreset.allCases) { preset in
                        presetChipButton(preset)
                    }
                }
            } else {
                let presets = ClosedLoopEventPreset.allCases
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(0..<((presets.count + 1) / 2), id: \.self) { rowIdx in
                        HStack(alignment: .top, spacing: 8) {
                            presetChipButton(presets[rowIdx * 2])
                            if rowIdx * 2 + 1 < presets.count {
                                presetChipButton(presets[rowIdx * 2 + 1])
                            } else {
                                Color.clear.frame(maxWidth: .infinity, minHeight: 1)
                            }
                        }
                    }
                }
            }
        }
    }

    private func presetChipButton(_ preset: ClosedLoopEventPreset) -> some View {
        let isSelected = store.selectedPreset == preset && store.currentEvent.id == preset.rawValue
        return Button {
            IosSemanticTaptic.lightTick.playIfAvailable()
            store.selectPreset(preset)
        } label: {
            HStack(spacing: 6) {
                Image(systemName: preset.sfSymbol)
                    .accessibilityHidden(true)
                Text(preset.chipTitle)
                    .font(.system(size: max(15, bodyPointSize - 1), weight: .semibold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(isSelected ? palette.primaryCtaInkColor : palette.primaryInkColor)
            .padding(.horizontal, 12)
            .frame(minWidth: 44, maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(isSelected ? palette.primaryCtaFillColor : palette.receiptWellColor)
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(palette.borderColor, lineWidth: isSelected ? 1.5 : 1.0)
            )
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
        .accessibilityIdentifier(preset.accessibilityIdentifier)
    }

    @ViewBuilder
    private func convergingInputsGrid(eval: ClosedLoopChannelEvaluation) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("2. Converging Inputs into Interaction Engine")
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            if dynamicTypeSize.isAccessibilitySize || horizontalSizeClass != .regular {
                VStack(alignment: .leading, spacing: 10) {
                    importanceUrgencyInputBox(eval: eval)
                    userContextInputBox(eval: eval)
                    userPreferencesInputBox(eval: eval)
                }
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(alignment: .top, spacing: 10) {
                        importanceUrgencyInputBox(eval: eval)
                        userContextInputBox(eval: eval)
                    }
                    userPreferencesInputBox(eval: eval)
                }
            }
        }
    }

    private func importanceUrgencyInputBox(eval: ClosedLoopChannelEvaluation) -> some View {
        let iu = eval.importanceUrgency
        return VStack(alignment: .leading, spacing: 6) {
            Label("Importance & urgency", systemImage: "bolt.badge.clock.fill")
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            Text(
                SelfwareBiDi.isolateTechnicalTokens(
                    in: "Imp \(iu.importancePermille)‰ · Urg \(iu.urgencyPermille)‰ · Composite \(iu.compositePriorityPermille)‰ · \(iu.higInterruptionTier.shortLabel)"
                )
            )
            .font(.system(size: max(13, receiptPointSize), weight: .medium, design: .monospaced))
            .foregroundStyle(palette.secondaryInkColor)
            .fixedSize(horizontal: false, vertical: true)

            Text("Domain: \(eval.event.domainCategory) · \(eval.safetyAudit.deliveryCopyMode)")
                .font(.system(size: max(13, receiptPointSize), weight: .semibold, design: .monospaced))
                .foregroundStyle(eval.safetyAudit.aiSummaryAllowed ? palette.accentTintInkColor : palette.warningInkColor)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(palette.receiptWellColor)
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(palette.borderColor, lineWidth: 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("closed_loop_ios_input_importance_urgency")
    }

    private func userContextInputBox(eval: ClosedLoopChannelEvaluation) -> some View {
        let ctx = eval.context
        return VStack(alignment: .leading, spacing: 8) {
            Label("User context", systemImage: ctx.posture.sfSymbol)
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            Text(
                SelfwareBiDi.isolateTechnicalTokens(
                    in: "\(ctx.posture.displayName) · Battery \(ctx.batteryPct)% · AirPods \(ctx.airPodsConnected ? "ON" : "OFF") · Air-Gap \(ctx.airGapHardLock ? "LOCKED" : "OFF")"
                )
            )
            .font(.system(size: max(13, receiptPointSize), weight: .medium, design: .monospaced))
            .foregroundStyle(palette.secondaryInkColor)
            .fixedSize(horizontal: false, vertical: true)

            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    contextMiniToggle(
                        title: ctx.airPodsConnected ? "AirPods: ON" : "AirPods: OFF",
                        isOn: ctx.airPodsConnected,
                        id: "closed_loop_ios_toggle_airpods"
                    ) {
                        var next = store.context
                        next.airPodsConnected.toggle()
                        store.updateContext(next)
                    }
                    contextMiniToggle(
                        title: ctx.isDeadBatteryReserve ? "Battery: 4%" : "Battery: \(ctx.batteryPct)%",
                        isOn: ctx.isDeadBatteryReserve,
                        id: "closed_loop_ios_toggle_low_battery"
                    ) {
                        var next = store.context
                        next.batteryPct = ctx.isDeadBatteryReserve ? 82 : 4
                        store.updateContext(next)
                    }
                }
                VStack(alignment: .leading, spacing: 6) {
                    contextMiniToggle(
                        title: ctx.airPodsConnected ? "AirPods: ON" : "AirPods: OFF",
                        isOn: ctx.airPodsConnected,
                        id: "closed_loop_ios_toggle_airpods"
                    ) {
                        var next = store.context
                        next.airPodsConnected.toggle()
                        store.updateContext(next)
                    }
                    contextMiniToggle(
                        title: ctx.isDeadBatteryReserve ? "Battery: 4%" : "Battery: \(ctx.batteryPct)%",
                        isOn: ctx.isDeadBatteryReserve,
                        id: "closed_loop_ios_toggle_low_battery"
                    ) {
                        var next = store.context
                        next.batteryPct = ctx.isDeadBatteryReserve ? 82 : 4
                        store.updateContext(next)
                    }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(palette.receiptWellColor)
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(palette.borderColor, lineWidth: 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("closed_loop_ios_input_user_context")
    }

    private func contextMiniToggle(
        title: String,
        isOn: Bool,
        id: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Text(SelfwareBiDi.isolateTechnicalTokens(in: title))
                .font(.system(size: max(13, receiptPointSize), weight: .semibold, design: .monospaced))
                .foregroundStyle(isOn ? palette.primaryCtaInkColor : palette.primaryInkColor)
                .padding(.horizontal, 10)
                .frame(minWidth: 44, minHeight: 44)
                .background(isOn ? palette.primaryCtaFillColor : palette.cardColor)
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(palette.borderColor, lineWidth: 1.0)
                )
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? [.isSelected] : [])
        .accessibilityIdentifier(id)
    }

    private func userPreferencesInputBox(eval: ClosedLoopChannelEvaluation) -> some View {
        let activeOffset = eval.preferences.effectiveOffsetPermille(for: eval.selectedChannel)
        let sign = activeOffset >= 0 ? "+" : ""
        return VStack(alignment: .leading, spacing: 6) {
            Label("User preferences", systemImage: "slider.horizontal.3")
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            Text(
                SelfwareBiDi.isolateTechnicalTokens(
                    in: "Active offset \(sign)\(activeOffset)‰ · Clamp [-2500, +2500]‰ · Undo \(store.undoStackCount)/\(ClosedLoopPreferenceStore.maxUndoSteps)"
                )
            )
            .font(.system(size: max(13, receiptPointSize), weight: .medium, design: .monospaced))
            .foregroundStyle(palette.secondaryInkColor)
            .fixedSize(horizontal: false, vertical: true)

            Text("Steps learned: \(store.learningStepCount) · Egress: \(eval.safetyAudit.cloudEgressBytes) B")
                .font(.system(size: max(13, receiptPointSize), weight: .semibold, design: .monospaced))
                .foregroundStyle(palette.accentTintInkColor)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(palette.receiptWellColor)
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(palette.borderColor, lineWidth: 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("closed_loop_ios_input_user_preferences")
    }

    private func engineDecisionAndTransitionBanner(eval: ClosedLoopChannelEvaluation) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(SelfwareBiDi.isolateTechnicalTokens(in: "INTERACTION ENGINE -> \(eval.rationaleSummary)"))
                .font(.system(size: max(13, receiptPointSize), weight: .semibold, design: .monospaced))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("closed_loop_ios_engine_rationale")

            if let transition = store.lastTransition {
                Text(
                    SelfwareBiDi.isolateTechnicalTokens(
                        in: "FEEDBACK LOOP (#\(transition.stepNumber) · \(transition.triggerLabel)): \(transition.formattedArrowLine)"
                    )
                )
                .font(.system(size: max(13, receiptPointSize), weight: .bold, design: .monospaced))
                .foregroundStyle(palette.accentTintInkColor)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(palette.accentTintFillColor)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .accessibilityIdentifier("closed_loop_ios_transition_badge")
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.receiptWellColor)
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(palette.borderColor, lineWidth: 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    @ViewBuilder
    private func fiveOutputChannelsSection(eval: ClosedLoopChannelEvaluation) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("3. 5 Canonical Output Channels (Active Channel Highlighted)")
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            if dynamicTypeSize.isAccessibilitySize || horizontalSizeClass != .regular {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(ClosedLoopOutputChannel.allCases) { channel in
                        outputChannelPill(channel, eval: eval)
                    }
                }
            } else {
                let channels = ClosedLoopOutputChannel.allCases
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(0..<((channels.count + 1) / 2), id: \.self) { rowIdx in
                        HStack(alignment: .top, spacing: 8) {
                            outputChannelPill(channels[rowIdx * 2], eval: eval)
                            if rowIdx * 2 + 1 < channels.count {
                                outputChannelPill(channels[rowIdx * 2 + 1], eval: eval)
                            } else {
                                Color.clear.frame(maxWidth: .infinity, minHeight: 1)
                            }
                        }
                    }
                }
            }
        }
    }

    private func outputChannelPill(
        _ channel: ClosedLoopOutputChannel,
        eval: ClosedLoopChannelEvaluation
    ) -> some View {
        let isSelected = eval.selectedChannel == channel
        let score = eval.score(for: channel)
        let learned = eval.preferences.learnedOffset(for: channel)
        let learnedSign = learned >= 0 ? "+" : ""
        let fill = isSelected ? palette.primaryCtaFillColor : palette.receiptWellColor
        let ink = isSelected ? palette.primaryCtaInkColor : palette.primaryInkColor
        let subInk = isSelected ? palette.primaryCtaInkColor : palette.secondaryInkColor

        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: channel.sfSymbol)
                    .accessibilityHidden(true)
                Text(channel.displayName)
                    .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                if isSelected {
                    Text(store.isPreviewSandbox ? "SIMULATED" : "ACTIVE")
                        .font(.system(size: max(12, receiptPointSize - 1), weight: .heavy, design: .monospaced))
                }
            }
            .foregroundStyle(ink)

            Text(
                SelfwareBiDi.isolateTechnicalTokens(
                    in: "Score \(score)‰ (Learned \(learnedSign)\(learned)‰)"
                )
            )
            .font(.system(size: max(13, receiptPointSize), weight: .medium, design: .monospaced))
            .foregroundStyle(subInk)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(minWidth: 44, maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .background(fill)
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(palette.borderColor, lineWidth: isSelected ? 2.0 : 1.0)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
        .accessibilityIdentifier(channel.accessibilityIdentifier)
    }

    @ViewBuilder
    private var userResponseFeedbackSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("4. User Response -> Closed-Loop Preference Learning")
                .font(.system(size: max(15, bodyPointSize - 1), weight: .bold))
                .foregroundStyle(palette.primaryInkColor)
                .fixedSize(horizontal: false, vertical: true)

            VStack(alignment: .leading, spacing: 8) {
                feedbackButtonsList
            }
        }
    }

    @ViewBuilder
    private var feedbackButtonsList: some View {
        responseActionButton(
            title: "Dismissed in focus",
            sfSymbol: ClosedLoopUserResponse.dismissedInFocus.sfSymbol,
            id: "closed_loop_ios_btn_dismiss_focus",
            isPrimary: false
        ) {
            store.recordResponse(.dismissedInFocus)
        }

        responseActionButton(
            title: "Missed on silent",
            sfSymbol: ClosedLoopUserResponse.missedOnSilent.sfSymbol,
            id: "closed_loop_ios_btn_missed_silent",
            isPrimary: false
        ) {
            store.recordResponse(.missedOnSilent)
        }

        responseActionButton(
            title: "Completed inline",
            sfSymbol: ClosedLoopUserResponse.completedInline.sfSymbol,
            id: "closed_loop_ios_btn_complete_inline",
            isPrimary: true
        ) {
            store.recordResponse(.completedInline)
        }

        responseActionButton(
            title: "Head gesture confirmed",
            sfSymbol: ClosedLoopUserResponse.headGestureConfirmed.sfSymbol,
            id: "closed_loop_ios_btn_head_gesture",
            isPrimary: false
        ) {
            store.recordResponse(.headGestureConfirmed)
        }

        responseActionButton(
            title: store.canUndo
                ? "Undo Step (\(store.undoStackCount)/\(ClosedLoopPreferenceStore.maxUndoSteps))"
                : "Reset Learned",
            sfSymbol: "arrow.uturn.backward.circle.fill",
            id: "closed_loop_ios_btn_undo_reset",
            isPrimary: false
        ) {
            if store.canUndo {
                _ = store.undoLastLearningStep()
            } else {
                store.resetLearnedPreferences()
            }
        }

        if store.canUndo || store.preferences.hasNonZeroLearnedOffsets {
            responseActionButton(
                title: "Reset All Preferences",
                sfSymbol: "arrow.counterclockwise.circle",
                id: "closed_loop_ios_btn_reset_all",
                isPrimary: false
            ) {
                store.resetLearnedPreferences()
            }
        }
    }

    private func responseActionButton(
        title: String,
        sfSymbol: String,
        id: String,
        isPrimary: Bool,
        action: @escaping () -> Void
    ) -> some View {
        let bg = isPrimary ? palette.primaryCtaFillColor : palette.accentTintFillColor
        let fg = isPrimary ? palette.primaryCtaInkColor : palette.accentTintInkColor
        return Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: sfSymbol)
                    .accessibilityHidden(true)
                Text(title)
                    .font(.system(size: max(15, bodyPointSize - 1), weight: .semibold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(fg)
            .padding(.horizontal, 14)
            .frame(minWidth: 44, maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(bg)
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(palette.borderColor, lineWidth: 1.0)
            )
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
    }
}
