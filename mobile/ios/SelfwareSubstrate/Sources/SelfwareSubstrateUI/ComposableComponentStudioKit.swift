import Compression
import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI
import UniformTypeIdentifiers

// ============================================================================
// MARK: - 1. Shared 1:1 Cross-Platform Constants & Identifiers (`ComposableStudioConstants`)
// ============================================================================

public enum ComposableStudioConstants {
    public static let schemaVersion: String = "selfware.composable_component_studio.v1"

    /// Razor-mitered `0pt` folio plate corners (zero rounded cards).
    public static let plateCornerRadiusPt: Int = KaleidoArchivalConstants.plateCornerRadiusPt

    /// Micro-chamfered `2pt` letterpress stamp/button corners (zero rounded pills).
    public static let stampCornerRadiusPt: Int = KaleidoArchivalConstants.stampCornerRadiusPt

    /// Strict upper bound across every primitive (`<= 2pt`).
    public static let maxAllowedCornerRadiusPt: Int = KaleidoArchivalConstants.maxAllowedCornerRadiusPt

    /// Sharp `1pt` outer & inner double intaglio border stroke.
    public static let frameBorderWidthPt: Int = KaleidoArchivalConstants.frameBorderWidthPt

    /// Hard zero-blur `2pt` offset letterpress / intaglio shadow.
    public static let letterpressShadowOffsetPt: Int = KaleidoArchivalConstants.letterpressShadowOffsetPt

    /// WCAG 2.1 AAA body ink contrast threshold (`>= 7.0:1`).
    public static let minBodyInkContrast: Double = 7.0

    /// WCAG 2.1 SC 1.4.11 UI & chart non-text accent contrast threshold (`>= 3.0:1`).
    public static let minUiAccentContrast: Double = 3.0

    /// Responsive 2-column Tablet Folio Spread width threshold (`>= 600pt`, `>= 680pt` iPad `.page` sheets).
    public static let tabletFolioSpreadBreakpointPt: CGFloat = 600.0
    public static let ipadPageSheetMinWidthPt: CGFloat = 680.0

    /// Minimum interactive hit target on iOS/iPadOS (`>= 44pt`).
    public static let minHitTargetPt: Int = 44

    /// Maximum chain length accepted by `tryComposeChain`.
    public static let maxChainLength: Int = 8

    /// Max chart ticks on phone vs tablet to prevent label overlap.
    public static let maxPhoneChartTicks: Int = 6
    public static let maxTabletChartTicks: Int = 12

    /// Focus acoustic cap (`<= 75.0 dBA`).
    public static let maxFocusMaskerDba: Double = 75.0

    /// Mononote lock-screen pin cap (`active_notes <= 1`).
    public static let mononoteMaxActivePins: Int = 1

    /// Strict zero-cloud egress invariant (`0 B`).
    public static let cloudEgressBytes: Int64 = 0

    // Canonical Kaleido Archival Day & Nocturne Intaglio Night Hex Tokens
    public static let dayCanvasHex: String = "#F4EFE4"
    public static let dayPlateHex: String = "#FAF7F0"
    public static let dayWellHex: String = "#EFE9DC"
    public static let dayBodyInkHex: String = "#181A18"
    public static let dayAccentHex: String = "#9E2A2B"

    public static let nightCanvasHex: String = "#101210"
    public static let nightPlateHex: String = "#171A17"
    public static let nightWellHex: String = "#121512"
    public static let nightBodyInkHex: String = "#EDE7DA"
    public static let nightAccentHex: String = "#E09F3E"

    // Shell, Launcher & 5 Tabs accessibilityIdentifiers (shared 1:1 with Android Compose testTags)
    public static let compStudioSheet: String = "composable_component_studio_sheet"
    public static let compStudioScrollView: String = "composable_component_scroll_view"
    public static let compStudioCloseBtn: String = "comp_studio_close_btn"
    public static let compStudioDayNightToggle: String = "comp_studio_day_night_toggle"
    public static let compBtnUndo: String = "comp_btn_undo"
    public static let compStudioEgressBadge: String = "comp_studio_egress_badge"

    public static let compTabWorkflows: String = "comp_tab_workflows"
    public static let compTabReminders: String = "comp_tab_reminders"
    public static let compTabProductivity: String = "comp_tab_productivity"
    public static let compTabCharts: String = "comp_tab_charts"
    public static let compTabComposer: String = "comp_tab_composer"

    // Chart & Composer interactive control identifiers
    public static let compBtnChartDatasetToggle: String = "comp_btn_chart_dataset_toggle"
    public static let compComposerWorkbenchCard: String = "comp_composer_workbench_card"
    public static let compComposerPreviewCard: String = "comp_composer_preview_card"
    public static let compBtnPresetCrossDomain: String = "comp_btn_preset_cross_domain"
    public static let compBtnPresetBudgetChart: String = "comp_btn_preset_budget_chart"
    public static let compBtnPresetWorkflowAirlock: String = "comp_btn_preset_workflow_airlock"
    public static let compBtnPresetMismatchProbe: String = "comp_btn_preset_mismatch_probe"
    public static let compBtnComposeRun: String = "comp_btn_compose_run"

    // MainActivity & SelfwareSubstrateApp Entry Launcher Card identifier
    public static let openComposableStudio: String = "open_composable_component_studio"

    // 16 Canonical Component IDs
    public static let wfTriggerGate: String = "wf_trigger_gate"
    public static let wfTaintAirlock: String = "wf_taint_airlock"
    public static let wfHumanSignoff: String = "wf_human_signoff"
    public static let wfSnapshotCommit: String = "wf_snapshot_commit"

    public static let remCadenceAlarm: String = "rem_cadence_alarm"
    public static let remGraceSnooze: String = "rem_grace_snooze"
    public static let remSinglePin: String = "rem_single_pin"
    public static let remBiometricNudge: String = "rem_biometric_nudge"

    public static let prodInboxTriage: String = "prod_inbox_triage"
    public static let prodFocusTimer: String = "prod_focus_timer"
    public static let prodChecklistAnvil: String = "prod_checklist_anvil"
    public static let prodBudgetTally: String = "prod_budget_tally"

    public static let chartWorkflowSpark: String = "chart_workflow_spark"
    public static let chartFocusLine: String = "chart_focus_line"
    public static let chartHabitBars: String = "chart_habit_bars"
    public static let chartBudgetProgress: String = "chart_budget_progress"

    public static let allComponentIds: [String] = [
        wfTriggerGate,
        wfTaintAirlock,
        wfHumanSignoff,
        wfSnapshotCommit,
        remCadenceAlarm,
        remGraceSnooze,
        remSinglePin,
        remBiometricNudge,
        prodInboxTriage,
        prodFocusTimer,
        prodChecklistAnvil,
        prodBudgetTally,
        chartWorkflowSpark,
        chartFocusLine,
        chartHabitBars,
        chartBudgetProgress,
    ]

    public static func cardTag(_ componentId: String) -> String { "comp_card_\(componentId)" }
    public static func actionTag(_ componentId: String) -> String { "comp_btn_act_\(componentId)" }

    public static let allCanonicalIdentifiers: [String] = {
        var ids: [String] = [
            compStudioSheet,
            compStudioScrollView,
            compStudioCloseBtn,
            compStudioDayNightToggle,
            compBtnUndo,
            compStudioEgressBadge,
            compTabWorkflows,
            compTabReminders,
            compTabProductivity,
            compTabCharts,
            compTabComposer,
            compBtnChartDatasetToggle,
            compComposerWorkbenchCard,
            compComposerPreviewCard,
            compBtnPresetCrossDomain,
            compBtnPresetBudgetChart,
            compBtnPresetWorkflowAirlock,
            compBtnPresetMismatchProbe,
            compBtnComposeRun,
            openComposableStudio,
        ]
        for id in allComponentIds {
            ids.append(cardTag(id))
            ids.append(actionTag(id))
        }
        return ids
    }()
}

// ============================================================================
// MARK: - 2. WCAG Kaleido Day & Nocturne Night Palette (`ComposableStudioPalette`)
// ============================================================================

public struct ComposableStudioPalette: Equatable, Hashable, Sendable {
    public let mode: KaleidoEditionMode
    public let canvasHex: String
    public let plateHex: String
    public let wellHex: String
    public let bodyInkHex: String
    public let secondaryInkHex: String
    public let accentHex: String
    public let onAccentStampHex: String
    public let verifiedInkHex: String
    public let chartLineHex: String
    public let chartBarHex: String
    public let chartSecondaryHex: String
    public let frameHex: String
    public let shadowHex: String

    public init(
        mode: KaleidoEditionMode,
        canvasHex: String,
        plateHex: String,
        wellHex: String,
        bodyInkHex: String,
        secondaryInkHex: String,
        accentHex: String,
        onAccentStampHex: String,
        verifiedInkHex: String,
        chartLineHex: String,
        chartBarHex: String,
        chartSecondaryHex: String,
        frameHex: String,
        shadowHex: String
    ) {
        self.mode = mode
        self.canvasHex = canvasHex
        self.plateHex = plateHex
        self.wellHex = wellHex
        self.bodyInkHex = bodyInkHex
        self.secondaryInkHex = secondaryInkHex
        self.accentHex = accentHex
        self.onAccentStampHex = onAccentStampHex
        self.verifiedInkHex = verifiedInkHex
        self.chartLineHex = chartLineHex
        self.chartBarHex = chartBarHex
        self.chartSecondaryHex = chartSecondaryHex
        self.frameHex = frameHex
        self.shadowHex = shadowHex
    }

    public var canvasColor: Color { KaleidoColorMath.swiftUIColor(canvasHex) }
    public var plateColor: Color { KaleidoColorMath.swiftUIColor(plateHex) }
    public var wellColor: Color { KaleidoColorMath.swiftUIColor(wellHex) }
    public var bodyInkColor: Color { KaleidoColorMath.swiftUIColor(bodyInkHex) }
    public var secondaryInkColor: Color { KaleidoColorMath.swiftUIColor(secondaryInkHex) }
    public var accentColor: Color { KaleidoColorMath.swiftUIColor(accentHex) }
    public var onAccentStampColor: Color { KaleidoColorMath.swiftUIColor(onAccentStampHex) }
    public var verifiedInkColor: Color { KaleidoColorMath.swiftUIColor(verifiedInkHex) }
    public var chartLineColor: Color { KaleidoColorMath.swiftUIColor(chartLineHex) }
    public var chartBarColor: Color { KaleidoColorMath.swiftUIColor(chartBarHex) }
    public var chartSecondaryColor: Color { KaleidoColorMath.swiftUIColor(chartSecondaryHex) }
    public var frameColor: Color { KaleidoColorMath.swiftUIColor(frameHex) }
    public var shadowColor: Color { KaleidoColorMath.swiftUIColor(shadowHex) }

    public var prefersDarkStatusBarIcons: Bool {
        KaleidoColorMath.relativeLuminance(canvasHex) > 0.179
    }

    public var canvasRelativeLuminance: Double {
        KaleidoColorMath.relativeLuminance(canvasHex)
    }

    public var bodyOnCanvasContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: bodyInkHex, backgroundHex: canvasHex)
    }

    public var bodyOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: bodyInkHex, backgroundHex: plateHex)
    }

    public var bodyOnWellContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: bodyInkHex, backgroundHex: wellHex)
    }

    public var secondaryOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: secondaryInkHex, backgroundHex: plateHex)
    }

    public var accentOnCanvasContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: accentHex, backgroundHex: canvasHex)
    }

    public var accentOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: accentHex, backgroundHex: plateHex)
    }

    public var onAccentStampContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: onAccentStampHex, backgroundHex: accentHex)
    }

    public var chartLineOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: chartLineHex, backgroundHex: plateHex)
    }

    public var chartBarOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: chartBarHex, backgroundHex: plateHex)
    }

    public var frameOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: frameHex, backgroundHex: plateHex)
    }

    public var isWcagCompliant: Bool {
        bodyOnCanvasContrast >= ComposableStudioConstants.minBodyInkContrast
            && bodyOnPlateContrast >= ComposableStudioConstants.minBodyInkContrast
            && bodyOnWellContrast >= ComposableStudioConstants.minBodyInkContrast
            && secondaryOnPlateContrast >= ComposableStudioConstants.minBodyInkContrast
            && onAccentStampContrast >= ComposableStudioConstants.minBodyInkContrast
            && accentOnCanvasContrast >= ComposableStudioConstants.minUiAccentContrast
            && chartLineOnPlateContrast >= ComposableStudioConstants.minUiAccentContrast
            && chartBarOnPlateContrast >= ComposableStudioConstants.minUiAccentContrast
            && frameOnPlateContrast >= ComposableStudioConstants.minUiAccentContrast
    }

    public var contrastBadgeLabel: String {
        String(format: "%.1f:1 AAA", bodyOnCanvasContrast)
    }

    public static func resolve(_ mode: KaleidoEditionMode) -> ComposableStudioPalette {
        switch mode {
        case .archivalDay:
            return ComposableStudioPalette(
                mode: mode,
                canvasHex: ComposableStudioConstants.dayCanvasHex,
                plateHex: ComposableStudioConstants.dayPlateHex,
                wellHex: ComposableStudioConstants.dayWellHex,
                bodyInkHex: ComposableStudioConstants.dayBodyInkHex,
                secondaryInkHex: "#3D3932",
                accentHex: ComposableStudioConstants.dayAccentHex,
                onAccentStampHex: "#FFFFFF",
                verifiedInkHex: "#1E5647",
                chartLineHex: "#19445C",
                chartBarHex: "#9E2A2B",
                chartSecondaryHex: "#6E4B11",
                frameHex: "#1B1917",
                shadowHex: "#1B1917"
            )

        case .nocturneNight:
            return ComposableStudioPalette(
                mode: mode,
                canvasHex: ComposableStudioConstants.nightCanvasHex,
                plateHex: ComposableStudioConstants.nightPlateHex,
                wellHex: ComposableStudioConstants.nightWellHex,
                bodyInkHex: ComposableStudioConstants.nightBodyInkHex,
                secondaryInkHex: "#BDB5A2",
                accentHex: ComposableStudioConstants.nightAccentHex,
                onAccentStampHex: "#101210",
                verifiedInkHex: "#72BEAA",
                chartLineHex: "#85B2D6",
                chartBarHex: "#E09F3E",
                chartSecondaryHex: "#72BEAA",
                frameHex: "#7A6C4D",
                shadowHex: "#070807"
            )
        }
    }
}

// ============================================================================
// MARK: - 3. Domain Enums, Port Types, Charts & 16-Component Catalog
// ============================================================================

public enum ComposableDomain: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case workflows = "workflows"
    case reminders = "reminders"
    case productivity = "productivity"
    case generalCharts = "general_charts"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .workflows: return "Workflows"
        case .reminders: return "Reminders"
        case .productivity: return "Productivity"
        case .generalCharts: return "Charts"
        }
    }

    public var milestoneName: String {
        switch self {
        case .workflows: return "01_comp_workflows_dag_day"
        case .reminders: return "02_comp_reminders_schedule_day"
        case .productivity: return "03_comp_productivity_focus_night"
        case .generalCharts: return "04_comp_general_charts_multi_series_night"
        }
    }
}

public enum ComposableStudioTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case workflows = "workflows"
    case reminders = "reminders"
    case productivity = "productivity"
    case charts = "general_charts"
    case composer = "composer"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var romanNumeral: String {
        switch self {
        case .workflows: return "I"
        case .reminders: return "II"
        case .productivity: return "III"
        case .charts: return "IV"
        case .composer: return "V"
        }
    }

    public var shortLabel: String {
        switch self {
        case .workflows: return "Workflows"
        case .reminders: return "Reminders"
        case .productivity: return "Productivity"
        case .charts: return "Charts"
        case .composer: return "Composer"
        }
    }

    public var fullTitle: String {
        switch self {
        case .workflows: return "Workflows · DAG Gates & Airlock"
        case .reminders: return "Reminders · Cadence, Grace & Pin"
        case .productivity: return "Productivity · Triage, Focus & Split"
        case .charts: return "General Charts · Spark, Line, Bars & Allocation"
        case .composer: return "Multi-Domain Composition Workbench"
        }
    }

    public var controlTag: String {
        switch self {
        case .workflows: return ComposableStudioConstants.compTabWorkflows
        case .reminders: return ComposableStudioConstants.compTabReminders
        case .productivity: return ComposableStudioConstants.compTabProductivity
        case .charts: return ComposableStudioConstants.compTabCharts
        case .composer: return ComposableStudioConstants.compTabComposer
        }
    }
}

public enum ComposablePortType: String, CaseIterable, Codable, Hashable, Sendable {
    case moneyMinorUnit = "MoneyMinorUnit"
    case evidenceBlob = "EvidenceBlob"
    case biomarkerSample = "BiomarkerSample"
    case inventoryItem = "InventoryItem"
    case signedSwPoh1 = "SignedSwPoh1"
    case markdownFact = "MarkdownFact"
    case triggerEvent = "TriggerEvent"

    public var wireId: String { rawValue }
    public var shortLabel: String { rawValue }
}

public enum ComposableAutonomyLevel: String, CaseIterable, Codable, Hashable, Sendable {
    case l0ReadOnly = "L0"
    case l1SafeLocal = "L1"
    case l3Confirmed = "L3"

    public var wireId: String { rawValue }
}

public enum ChartPrimitiveKind: String, CaseIterable, Codable, Hashable, Sendable {
    case metricSparkline = "metric_sparkline"
    case lineSeries = "line_series"
    case barSeries = "bar_series"
    case stackedProgress = "stacked_progress"

    public var wireId: String { rawValue }

    public var displayLabel: String {
        switch self {
        case .metricSparkline: return "MetricSparkline"
        case .lineSeries: return "LineSeries"
        case .barSeries: return "BarSeries"
        case .stackedProgress: return "StackedProgress"
        }
    }
}

public struct ChartSeriesPoint: Equatable, Hashable, Sendable {
    public let label: String
    public let rawValue: Double

    public init(label: String, rawValue: Double) {
        self.label = label
        self.rawValue = rawValue
    }

    public func clampedValue(minBound: Double, maxBound: Double) -> Double {
        guard rawValue.isFinite else { return minBound }
        let lo = min(minBound, maxBound)
        let hi = max(minBound, maxBound)
        return min(hi, max(lo, rawValue))
    }
}

public struct ChartPrimitiveSpec: Equatable, Hashable, Sendable {
    public let kind: ChartPrimitiveKind
    public let unitLabel: String
    public let minBound: Double
    public let maxBound: Double
    public let primaryPoints: [ChartSeriesPoint]
    public let alternatePoints: [ChartSeriesPoint]

    public init(
        kind: ChartPrimitiveKind,
        unitLabel: String,
        minBound: Double,
        maxBound: Double,
        primaryPoints: [ChartSeriesPoint],
        alternatePoints: [ChartSeriesPoint]
    ) {
        self.kind = kind
        self.unitLabel = unitLabel
        self.minBound = minBound
        self.maxBound = maxBound
        self.primaryPoints = primaryPoints
        self.alternatePoints = alternatePoints
    }

    public func activePoints(useAlternate: Bool) -> [ChartSeriesPoint] {
        useAlternate ? alternatePoints : primaryPoints
    }

    public func sanitizedValues(useAlternate: Bool, maxTicks: Int) -> [(label: String, value: Double)] {
        let raw = activePoints(useAlternate: useAlternate)
        let safeTickLimit = max(1, maxTicks)
        let sliced = raw.count <= safeTickLimit ? raw : Array(raw.prefix(safeTickLimit))
        return sliced.map { ($0.label, $0.clampedValue(minBound: minBound, maxBound: maxBound)) }
    }
}

public struct ComposableComponentSpec: Identifiable, Equatable, Hashable, Sendable {
    public let componentId: String
    public let domain: ComposableDomain
    public let title: String
    public let subtitle: String
    public let inPort: ComposablePortType
    public let outPort: ComposablePortType
    public let requiresHumanSignoff: Bool
    public let chartKind: ChartPrimitiveKind?
    public let chartSpec: ChartPrimitiveSpec?
    public let actionLabel: String
    public let egressBytes: Int64
    public let preservesUndo: Bool
    public let supportsPhone: Bool
    public let supportsTablet: Bool
    public let tabletColumnSpan: Int

    public var id: String { componentId }
    public var cardTag: String { ComposableStudioConstants.cardTag(componentId) }
    public var actionTag: String { ComposableStudioConstants.actionTag(componentId) }
    public var portSignature: String { "\(inPort.shortLabel) -> \(outPort.shortLabel)" }

    public init(
        componentId: String,
        domain: ComposableDomain,
        title: String,
        subtitle: String,
        inPort: ComposablePortType,
        outPort: ComposablePortType,
        requiresHumanSignoff: Bool,
        chartKind: ChartPrimitiveKind? = nil,
        chartSpec: ChartPrimitiveSpec? = nil,
        actionLabel: String,
        egressBytes: Int64 = 0,
        preservesUndo: Bool = true,
        supportsPhone: Bool = true,
        supportsTablet: Bool = true,
        tabletColumnSpan: Int = 1
    ) {
        self.componentId = componentId
        self.domain = domain
        self.title = title
        self.subtitle = subtitle
        self.inPort = inPort
        self.outPort = outPort
        self.requiresHumanSignoff = requiresHumanSignoff
        self.chartKind = chartKind
        self.chartSpec = chartSpec
        self.actionLabel = actionLabel
        self.egressBytes = egressBytes
        self.preservesUndo = preservesUndo
        self.supportsPhone = supportsPhone
        self.supportsTablet = supportsTablet
        self.tabletColumnSpan = tabletColumnSpan
    }

    public static let canonicalCatalog: [ComposableComponentSpec] = [
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.wfTriggerGate,
            domain: .workflows,
            title: "Trigger Gate",
            subtitle: "Local schedule/sensor trigger & cooldown guard",
            inPort: .triggerEvent,
            outPort: .triggerEvent,
            requiresHumanSignoff: false,
            actionLabel: "Pulse Trigger Gate"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.wfTaintAirlock,
            domain: .workflows,
            title: "Taint Airlock",
            subtitle: "Untrusted payload sanitizer fence (tools disarmed)",
            inPort: .evidenceBlob,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            actionLabel: "Sanitize Payload"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.wfHumanSignoff,
            domain: .workflows,
            title: "Human Sign-Off (swpoh1)",
            subtitle: "Explicit L3 biometric human confirmation step",
            inPort: .markdownFact,
            outPort: .signedSwPoh1,
            requiresHumanSignoff: true,
            actionLabel: "Grant swpoh1 Sign-Off"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.wfSnapshotCommit,
            domain: .workflows,
            title: "Snapshot Commit",
            subtitle: "Atomic snapshots/v<N>.enc + 1-tap undo commit",
            inPort: .signedSwPoh1,
            outPort: .triggerEvent,
            requiresHumanSignoff: false,
            actionLabel: "Seal Snapshot Commit"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.remCadenceAlarm,
            domain: .reminders,
            title: "Cadence Alarm",
            subtitle: "Deterministic local cadence/geofence reminder",
            inPort: .triggerEvent,
            outPort: .triggerEvent,
            requiresHumanSignoff: false,
            actionLabel: "Cycle Cadence"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.remGraceSnooze,
            domain: .reminders,
            title: "Grace Snooze",
            subtitle: "Zero-shame grace-shield snooze & deferral",
            inPort: .triggerEvent,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            actionLabel: "Apply +15m Grace"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.remSinglePin,
            domain: .reminders,
            title: "Mononote Single Pin",
            subtitle: "Lock-screen single active pin (active_notes <= 1)",
            inPort: .markdownFact,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            actionLabel: "Toggle Active Pin"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.remBiometricNudge,
            domain: .reminders,
            title: "Biometric Nudge",
            subtitle: "Local wellness & hydration cadence check-in",
            inPort: .signedSwPoh1,
            outPort: .biomarkerSample,
            requiresHumanSignoff: true,
            actionLabel: "Log Check-In"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.prodInboxTriage,
            domain: .productivity,
            title: "Inbox 4-Way Triage",
            subtitle: "4-way swipe triage & draft queue with undo",
            inPort: .markdownFact,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            actionLabel: "Triage Next Item"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.prodFocusTimer,
            domain: .productivity,
            title: "Focus Chronometer",
            subtitle: "25m focus timer + <= 75 dBA acoustic masker cap",
            inPort: .triggerEvent,
            outPort: .biomarkerSample,
            requiresHumanSignoff: false,
            actionLabel: "Step 25m Focus"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.prodChecklistAnvil,
            domain: .productivity,
            title: "Checklist Anvil",
            subtitle: "Toggleable checklist & FSRS spaced-review card",
            inPort: .inventoryItem,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            actionLabel: "Advance FSRS Check"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.prodBudgetTally,
            domain: .productivity,
            title: "Budget Minor-Unit Tally",
            subtitle: "Integer-cent value-conserving split tally",
            inPort: .moneyMinorUnit,
            outPort: .moneyMinorUnit,
            requiresHumanSignoff: false,
            actionLabel: "Rebalance Split"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.chartWorkflowSpark,
            domain: .generalCharts,
            title: "Workflow Latency Spark",
            subtitle: "Local inference & gate latency MetricSparkline",
            inPort: .triggerEvent,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            chartKind: .metricSparkline,
            chartSpec: ChartPrimitiveSpec(
                kind: .metricSparkline,
                unitLabel: "ms",
                minBound: 0,
                maxBound: 100,
                primaryPoints: [
                    ChartSeriesPoint(label: "T1", rawValue: 24),
                    ChartSeriesPoint(label: "T2", rawValue: 19),
                    ChartSeriesPoint(label: "T3", rawValue: 31),
                    ChartSeriesPoint(label: "T4", rawValue: 16),
                    ChartSeriesPoint(label: "T5", rawValue: 22),
                    ChartSeriesPoint(label: "T6", rawValue: 14),
                ],
                alternatePoints: [
                    ChartSeriesPoint(label: "T1", rawValue: 18),
                    ChartSeriesPoint(label: "T2", rawValue: 26),
                    ChartSeriesPoint(label: "T3", rawValue: 15),
                    ChartSeriesPoint(label: "T4", rawValue: 12),
                    ChartSeriesPoint(label: "T5", rawValue: 17),
                    ChartSeriesPoint(label: "T6", rawValue: 11),
                ]
            ),
            actionLabel: "Inspect Sparkline"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.chartFocusLine,
            domain: .generalCharts,
            title: "Focus Cadence Line",
            subtitle: "Time-series deep-work cadence LineSeries",
            inPort: .biomarkerSample,
            outPort: .markdownFact,
            requiresHumanSignoff: false,
            chartKind: .lineSeries,
            chartSpec: ChartPrimitiveSpec(
                kind: .lineSeries,
                unitLabel: "min",
                minBound: 0,
                maxBound: 90,
                primaryPoints: [
                    ChartSeriesPoint(label: "08h", rawValue: 25),
                    ChartSeriesPoint(label: "10h", rawValue: 50),
                    ChartSeriesPoint(label: "12h", rawValue: 40),
                    ChartSeriesPoint(label: "14h", rawValue: 65),
                    ChartSeriesPoint(label: "16h", rawValue: 55),
                    ChartSeriesPoint(label: "18h", rawValue: 75),
                ],
                alternatePoints: [
                    ChartSeriesPoint(label: "08h", rawValue: 35),
                    ChartSeriesPoint(label: "10h", rawValue: 60),
                    ChartSeriesPoint(label: "12h", rawValue: 52),
                    ChartSeriesPoint(label: "14h", rawValue: 78),
                    ChartSeriesPoint(label: "16h", rawValue: 70),
                    ChartSeriesPoint(label: "18h", rawValue: 82),
                ]
            ),
            actionLabel: "Inspect Line Series"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.chartHabitBars,
            domain: .generalCharts,
            title: "Habit Adherence Bars",
            subtitle: "Multi-day adherence & throughput BarSeries",
            inPort: .markdownFact,
            outPort: .evidenceBlob,
            requiresHumanSignoff: false,
            chartKind: .barSeries,
            chartSpec: ChartPrimitiveSpec(
                kind: .barSeries,
                unitLabel: "%",
                minBound: 0,
                maxBound: 100,
                primaryPoints: [
                    ChartSeriesPoint(label: "Mon", rawValue: 80),
                    ChartSeriesPoint(label: "Tue", rawValue: 92),
                    ChartSeriesPoint(label: "Wed", rawValue: 75),
                    ChartSeriesPoint(label: "Thu", rawValue: 88),
                    ChartSeriesPoint(label: "Fri", rawValue: 95),
                    ChartSeriesPoint(label: "Sat", rawValue: 84),
                ],
                alternatePoints: [
                    ChartSeriesPoint(label: "Mon", rawValue: 90),
                    ChartSeriesPoint(label: "Tue", rawValue: 96),
                    ChartSeriesPoint(label: "Wed", rawValue: 85),
                    ChartSeriesPoint(label: "Thu", rawValue: 91),
                    ChartSeriesPoint(label: "Fri", rawValue: 98),
                    ChartSeriesPoint(label: "Sat", rawValue: 94),
                ]
            ),
            actionLabel: "Inspect Habit Bars"
        ),
        ComposableComponentSpec(
            componentId: ComposableStudioConstants.chartBudgetProgress,
            domain: .generalCharts,
            title: "Budget Allocation Stacked",
            subtitle: "Goal & envelope allocation StackedProgress",
            inPort: .moneyMinorUnit,
            outPort: .evidenceBlob,
            requiresHumanSignoff: false,
            chartKind: .stackedProgress,
            chartSpec: ChartPrimitiveSpec(
                kind: .stackedProgress,
                unitLabel: "%",
                minBound: 0,
                maxBound: 100,
                primaryPoints: [
                    ChartSeriesPoint(label: "Core", rawValue: 45),
                    ChartSeriesPoint(label: "Reserve", rawValue: 30),
                    ChartSeriesPoint(label: "Ops", rawValue: 15),
                    ChartSeriesPoint(label: "Buffer", rawValue: 10),
                ],
                alternatePoints: [
                    ChartSeriesPoint(label: "Core", rawValue: 50),
                    ChartSeriesPoint(label: "Reserve", rawValue: 25),
                    ChartSeriesPoint(label: "Ops", rawValue: 15),
                    ChartSeriesPoint(label: "Buffer", rawValue: 10),
                ]
            ),
            actionLabel: "Inspect Allocation"
        ),
    ]

    public static func find(_ componentId: String) -> ComposableComponentSpec? {
        canonicalCatalog.first { $0.componentId == componentId }
    }

    public static func byDomain(_ domain: ComposableDomain) -> [ComposableComponentSpec] {
        canonicalCatalog.filter { $0.domain == domain }
    }
}

public struct ComposablePortEdge: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let fromComponentId: String
    public let outPort: ComposablePortType
    public let toComponentId: String
    public let inPort: ComposablePortType

    public var id: String {
        "\(fromComponentId):\(outPort.wireId)->\(toComponentId):\(inPort.wireId)"
    }

    public var isPortCompatible: Bool {
        outPort == inPort
    }

    public var displaySummary: String {
        "\(fromComponentId) (\(outPort.shortLabel)) -> \(toComponentId) (\(inPort.shortLabel))"
    }

    public init(
        fromComponentId: String,
        outPort: ComposablePortType,
        toComponentId: String,
        inPort: ComposablePortType
    ) {
        self.fromComponentId = fromComponentId
        self.outPort = outPort
        self.toComponentId = toComponentId
        self.inPort = inPort
    }

    public static func make(from fromComponentId: String, to toComponentId: String) -> ComposablePortEdge? {
        guard let src = ComposableComponentSpec.find(fromComponentId),
              let dst = ComposableComponentSpec.find(toComponentId)
        else {
            return nil
        }
        return ComposablePortEdge(
            fromComponentId: src.componentId,
            outPort: src.outPort,
            toComponentId: dst.componentId,
            inPort: dst.inPort
        )
    }

    public static func edges(fromChain componentIds: [String]) -> [ComposablePortEdge] {
        guard componentIds.count >= 2 else { return [] }
        var built: [ComposablePortEdge] = []
        built.reserveCapacity(componentIds.count - 1)
        for idx in 0..<(componentIds.count - 1) {
            let leftId = componentIds[idx]
            let rightId = componentIds[idx + 1]
            let outPort = ComposableComponentSpec.find(leftId)?.outPort ?? .triggerEvent
            let inPort = ComposableComponentSpec.find(rightId)?.inPort ?? .triggerEvent
            built.append(
                ComposablePortEdge(
                    fromComponentId: leftId,
                    outPort: outPort,
                    toComponentId: rightId,
                    inPort: inPort
                )
            )
        }
        return built
    }
}

public enum CompositionValidationResult: Equatable, Sendable {
    case valid(
        componentIds: [String],
        inPort: ComposablePortType,
        outPort: ComposablePortType,
        domainsCovered: [ComposableDomain],
        requiresHumanSignoff: Bool,
        egressBytes: Int64,
        preservesUndo: Bool
    )
    case blocked(reasonCode: String, message: String)

    public var isValid: Bool {
        if case .valid = self { return true }
        return false
    }
}

public enum ComposableChainValidator {
    public static func tryComposeChain(
        _ componentIds: [String],
        explicitHumanConfirmed: Bool = true,
        autonomyLevel: ComposableAutonomyLevel = .l1SafeLocal,
        incomingTainted: Bool = false
    ) -> CompositionValidationResult {
        guard !componentIds.isEmpty else {
            return .blocked(
                reasonCode: "empty_chain",
                message: "Chain must contain 1..\(ComposableStudioConstants.maxChainLength) components."
            )
        }
        guard componentIds.count <= ComposableStudioConstants.maxChainLength else {
            return .blocked(
                reasonCode: "chain_too_long",
                message: "Chain exceeds max length \(ComposableStudioConstants.maxChainLength)."
            )
        }
        guard Set(componentIds).count == componentIds.count else {
            return .blocked(
                reasonCode: "duplicate_component",
                message: "Duplicate component IDs are forbidden inside a single chain."
            )
        }

        var specs: [ComposableComponentSpec] = []
        for id in componentIds {
            guard let spec = ComposableComponentSpec.find(id) else {
                return .blocked(reasonCode: "unknown_component", message: "Unknown component ID '\(id)'.")
            }
            guard spec.egressBytes == 0 && spec.preservesUndo else {
                return .blocked(
                    reasonCode: "privacy_or_undo_violation",
                    message: "Component '\(id)' violates 0 B egress or undo invariant."
                )
            }
            specs.append(spec)
        }

        if incomingTainted && autonomyLevel != .l0ReadOnly {
            return .blocked(
                reasonCode: "blocked_tainted_autonomous",
                message: "Tainted input blocked under autonomous level \(autonomyLevel.wireId)."
            )
        }

        for i in 0..<(specs.count - 1) {
            let left = specs[i]
            let right = specs[i + 1]
            if left.outPort != right.inPort {
                return .blocked(
                    reasonCode: "port_type_mismatch",
                    message: "Port mismatch: \(left.componentId) (\(left.outPort.wireId)) != \(right.componentId) (\(right.inPort.wireId))."
                )
            }
        }

        let needsHuman = specs.contains(where: \.requiresHumanSignoff) || autonomyLevel == .l3Confirmed
        if needsHuman && !explicitHumanConfirmed {
            return .blocked(
                reasonCode: "blocked_requires_human_signoff",
                message: "L3 / swpoh1 sign-off requires explicit human confirmation."
            )
        }

        var domains: [ComposableDomain] = []
        for spec in specs where !domains.contains(spec.domain) {
            domains.append(spec.domain)
        }

        return .valid(
            componentIds: componentIds,
            inPort: specs[0].inPort,
            outPort: specs[specs.count - 1].outPort,
            domainsCovered: domains,
            requiresHumanSignoff: needsHuman,
            egressBytes: 0,
            preservesUndo: true
        )
    }

    public static let crossDomainCanonicalPreset: [String] = [
        ComposableStudioConstants.wfTriggerGate,
        ComposableStudioConstants.remGraceSnooze,
        ComposableStudioConstants.prodInboxTriage,
        ComposableStudioConstants.chartHabitBars,
    ]

    public static let budgetToChartPreset: [String] = [
        ComposableStudioConstants.prodBudgetTally,
        ComposableStudioConstants.chartBudgetProgress,
    ]

    public static let workflowAirlockPreset: [String] = [
        ComposableStudioConstants.wfTaintAirlock,
        ComposableStudioConstants.wfHumanSignoff,
        ComposableStudioConstants.wfSnapshotCommit,
    ]

    public static let invalidPortMismatchProbe: [String] = [
        ComposableStudioConstants.chartBudgetProgress,
        ComposableStudioConstants.wfTriggerGate,
    ]

    public static func compatibleNextComponents(
        after sourceComponentId: String,
        excluding existingIds: Set<String> = []
    ) -> [ComposableComponentSpec] {
        guard let sourceSpec = ComposableComponentSpec.find(sourceComponentId) else {
            return []
        }
        return ComposableComponentSpec.canonicalCatalog.filter { candidate in
            candidate.componentId != sourceComponentId
                && !existingIds.contains(candidate.componentId)
                && candidate.inPort == sourceSpec.outPort
        }
    }

    /// Validates an arbitrary directed port-to-port graph (`[ComposablePortEdge]`), enforcing
    /// port type equality, `0 B` cloud egress, undo preservation, cycle-free topological order,
    /// weak graph connectivity, taint airlock gating, and `swpoh1` L3 human confirmation.
    public static func validateEdges(
        _ edges: [ComposablePortEdge],
        fallbackSingleComponentIds: [String] = [],
        explicitHumanConfirmed: Bool = true,
        autonomyLevel: ComposableAutonomyLevel = .l1SafeLocal,
        incomingTainted: Bool = false
    ) -> CompositionValidationResult {
        if edges.isEmpty {
            return tryComposeChain(
                fallbackSingleComponentIds,
                explicitHumanConfirmed: explicitHumanConfirmed,
                autonomyLevel: autonomyLevel,
                incomingTainted: incomingTainted
            )
        }

        var appearanceOrder: [String] = []
        var appearanceIndex: [String: Int] = [:]
        func registerVertex(_ id: String) {
            if appearanceIndex[id] == nil {
                appearanceIndex[id] = appearanceOrder.count
                appearanceOrder.append(id)
            }
        }

        var adjacency: [String: [String]] = [:]
        var undirected: [String: Set<String>] = [:]
        var indegree: [String: Int] = [:]

        for edge in edges {
            guard let srcSpec = ComposableComponentSpec.find(edge.fromComponentId) else {
                return .blocked(
                    reasonCode: "unknown_component",
                    message: "Unknown component ID '\(edge.fromComponentId)'."
                )
            }
            guard let dstSpec = ComposableComponentSpec.find(edge.toComponentId) else {
                return .blocked(
                    reasonCode: "unknown_component",
                    message: "Unknown component ID '\(edge.toComponentId)'."
                )
            }
            guard srcSpec.egressBytes == 0 && srcSpec.preservesUndo && dstSpec.egressBytes == 0 && dstSpec.preservesUndo else {
                return .blocked(
                    reasonCode: "privacy_or_undo_violation",
                    message: "Edge '\(edge.id)' violates 0 B egress or undo invariant."
                )
            }
            if edge.fromComponentId == edge.toComponentId {
                return .blocked(
                    reasonCode: "cycle_detected",
                    message: "Self-loop on '\(edge.fromComponentId)' is forbidden."
                )
            }
            registerVertex(srcSpec.componentId)
            registerVertex(dstSpec.componentId)
            indegree[srcSpec.componentId, default: 0] += 0
            indegree[dstSpec.componentId, default: 0] += 0

            if edge.outPort != srcSpec.outPort || edge.inPort != dstSpec.inPort || srcSpec.outPort != dstSpec.inPort {
                return .blocked(
                    reasonCode: "port_type_mismatch",
                    message: "Port mismatch: \(srcSpec.componentId) (\(srcSpec.outPort.wireId)) != \(dstSpec.componentId) (\(dstSpec.inPort.wireId))."
                )
            }

            if !(adjacency[srcSpec.componentId]?.contains(dstSpec.componentId) ?? false) {
                adjacency[srcSpec.componentId, default: []].append(dstSpec.componentId)
                indegree[dstSpec.componentId, default: 0] += 1
            }
            undirected[srcSpec.componentId, default: []].insert(dstSpec.componentId)
            undirected[dstSpec.componentId, default: []].insert(srcSpec.componentId)
        }

        guard appearanceOrder.count <= ComposableStudioConstants.maxChainLength else {
            return .blocked(
                reasonCode: "chain_too_long",
                message: "Chain exceeds max length \(ComposableStudioConstants.maxChainLength)."
            )
        }

        if incomingTainted && autonomyLevel != .l0ReadOnly {
            return .blocked(
                reasonCode: "blocked_tainted_autonomous",
                message: "Tainted input blocked under autonomous level \(autonomyLevel.wireId)."
            )
        }

        // Kahn deterministic topological sort (tie-broken by first appearance index)
        var ready = appearanceOrder.filter { (indegree[$0] ?? 0) == 0 }
        var topoOrder: [String] = []
        var mutableIndegree = indegree

        while !ready.isEmpty {
            ready.sort { (appearanceIndex[$0] ?? 0) < (appearanceIndex[$1] ?? 0) }
            let nextNode = ready.removeFirst()
            topoOrder.append(nextNode)
            for neighbor in adjacency[nextNode] ?? [] {
                let updated = (mutableIndegree[neighbor] ?? 1) - 1
                mutableIndegree[neighbor] = updated
                if updated == 0 {
                    ready.append(neighbor)
                }
            }
        }

        guard topoOrder.count == appearanceOrder.count else {
            return .blocked(
                reasonCode: "cycle_detected",
                message: "Composed port graph contains a directed cycle."
            )
        }

        // Verify weak connectivity so disjoint islands fail closed
        if let seed = topoOrder.first {
            var visited: Set<String> = [seed]
            var queue: [String] = [seed]
            while !queue.isEmpty {
                let cur = queue.removeFirst()
                for nb in undirected[cur] ?? [] where !visited.contains(nb) {
                    visited.insert(nb)
                    queue.append(nb)
                }
            }
            if visited.count < topoOrder.count {
                return .blocked(
                    reasonCode: "disconnected_graph",
                    message: "Composed port graph must form a single connected pipeline."
                )
            }
        }

        let orderedSpecs = topoOrder.compactMap { ComposableComponentSpec.find($0) }
        guard let firstSpec = orderedSpecs.first, let lastSpec = orderedSpecs.last else {
            return .blocked(reasonCode: "empty_chain", message: "No valid components in graph.")
        }

        let needsHuman = orderedSpecs.contains(where: \.requiresHumanSignoff) || autonomyLevel == .l3Confirmed
        if needsHuman && !explicitHumanConfirmed {
            return .blocked(
                reasonCode: "blocked_requires_human_signoff",
                message: "L3 / swpoh1 sign-off requires explicit human confirmation."
            )
        }

        var domains: [ComposableDomain] = []
        for spec in orderedSpecs where !domains.contains(spec.domain) {
            domains.append(spec.domain)
        }

        return .valid(
            componentIds: topoOrder,
            inPort: firstSpec.inPort,
            outPort: lastSpec.outPort,
            domainsCovered: domains,
            requiresHumanSignoff: needsHuman,
            egressBytes: 0,
            preservesUndo: true
        )
    }
}

// ============================================================================
// MARK: - 3B. App Forge Cartridge Bundle, Deterministic `.swzip` & Local Vault (`P1-2`)
// ============================================================================

public enum ComposableAppForgeConstants {
    public static let cartridgeSchemaVersion: String = "selfware.swapp_cartridge.v1"
    public static let vaultFolderName: String = "SelfwareAppForge"
    public static let swAppJsonSuffix: String = ".swapp.json"
    public static let swZipExtension: String = "swzip"
    public static let archiveCartridgeEntryName: String = "cartridge.swapp.json"
    public static let archiveManifestEntryName: String = "MANIFEST.sha256"
    public static let maxImportPayloadBytes: Int = 4 * 1024 * 1024

    public static let compEdgeSourceCycleBtn: String = "comp_btn_edge_source_cycle"
    public static let compEdgeTargetCycleBtn: String = "comp_btn_edge_target_cycle"
    public static let compEdgeConnectBtn: String = "comp_btn_edge_connect"
    public static let compEdgeRemoveLastBtn: String = "comp_btn_edge_remove_last"
    public static let compEdgeClearGraphBtn: String = "comp_btn_edge_clear_graph"
    public static let compForgeSaveBtn: String = "comp_btn_forge_save_cartridge"
    public static let compForgeExportJsonLink: String = "comp_link_export_swapp_json"
    public static let compForgeExportSwzipLink: String = "comp_link_export_swzip"
    public static let compForgeImportBtn: String = "comp_btn_import_cartridge"
    public static let compForgeVaultListCard: String = "comp_forge_vault_list"

    public static func edgeDeleteTag(_ index: Int) -> String { "comp_btn_edge_delete_\(index)" }
    public static func vaultLoadTag(_ cartridgeId: String) -> String { "comp_btn_vault_load_\(cartridgeId)" }
    public static func vaultDeleteTag(_ cartridgeId: String) -> String { "comp_btn_vault_delete_\(cartridgeId)" }
}

public enum SelfwareAppForgeError: Error, LocalizedError, Equatable, Sendable {
    case invalidComposition(reasonCode: String, message: String)
    case unsupportedSchema(String)
    case digestMismatch(expected: String, actual: String)
    case corruptCartridgePayload(String)
    case corruptSwZipArchive(String)
    case cartridgeNotFound(String)
    case backupExclusionFailed(String)
    case ioFailure(String)

    public var errorDescription: String? {
        switch self {
        case let .invalidComposition(code, msg):
            return "Invalid composition (\(code)): \(msg)"
        case let .unsupportedSchema(schema):
            return "Unsupported cartridge schema '\(schema)'."
        case let .digestMismatch(expected, actual):
            return "Cartridge SHA-256 mismatch (expected \(expected.prefix(12)), got \(actual.prefix(12)))."
        case let .corruptCartridgePayload(detail):
            return "Corrupt .swapp.json payload: \(detail)"
        case let .corruptSwZipArchive(detail):
            return "Corrupt .swzip archive: \(detail)"
        case let .cartridgeNotFound(id):
            return "Saved cartridge '\(id)' not found in local App Forge vault."
        case let .backupExclusionFailed(path):
            return "Failed to enforce isExcludedFromBackup=true on '\(path)'."
        case let .ioFailure(detail):
            return "Local App Forge I/O failure: \(detail)"
        }
    }
}

/// Pure-Swift deterministic `PK\x03\x04` store-mode ZIP writer and safe reader for `.swzip` bundles.
public enum DeterministicSwZipArchiver {
    private static let fixedDosTime: UInt16 = 0x0000
    private static let fixedDosDate: UInt16 = 0x0021 // 1980-01-01
    private static let utf8Flag: UInt16 = 0x0800

    public static func crc32(_ data: Data) -> UInt32 {
        var crc: UInt32 = 0xFFFF_FFFF
        for byte in data {
            crc ^= UInt32(byte)
            for _ in 0..<8 {
                if (crc & 1) != 0 {
                    crc = (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >>= 1
                }
            }
        }
        return crc ^ 0xFFFF_FFFF
    }

    public static func isZipMagic(_ data: Data) -> Bool {
        data.count >= 4
            && data[data.startIndex] == 0x50
            && data[data.startIndex + 1] == 0x4B
            && (
                (data[data.startIndex + 2] == 0x03 && data[data.startIndex + 3] == 0x04)
                || (data[data.startIndex + 2] == 0x05 && data[data.startIndex + 3] == 0x06)
            )
    }

    public static func buildDeterministicArchive(entries: [(path: String, data: Data)]) throws -> Data {
        let sorted = entries.sorted { $0.path < $1.path }
        var body = Data()
        var centralDir = Data()

        for entry in sorted {
            let trimmedPath = entry.path.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedPath.isEmpty,
                  !trimmedPath.hasPrefix("/"),
                  !trimmedPath.contains(".."),
                  !trimmedPath.contains("\\")
            else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Unsafe entry path '\(entry.path)'.")
            }
            let nameBytes = Data(trimmedPath.utf8)
            let payload = entry.data
            let crc = crc32(payload)
            let localOffset = UInt32(body.count)
            let size32 = UInt32(payload.count)
            let nameLen16 = UInt16(nameBytes.count)

            // Local file header (30 bytes + filename + payload)
            body.appendLE32(0x0403_4B50)
            body.appendLE16(20)
            body.appendLE16(utf8Flag)
            body.appendLE16(0) // STORE
            body.appendLE16(fixedDosTime)
            body.appendLE16(fixedDosDate)
            body.appendLE32(crc)
            body.appendLE32(size32)
            body.appendLE32(size32)
            body.appendLE16(nameLen16)
            body.appendLE16(0)
            body.append(nameBytes)
            body.append(payload)

            // Central directory file header (46 bytes + filename)
            centralDir.appendLE32(0x0201_4B50)
            centralDir.appendLE16(20)
            centralDir.appendLE16(20)
            centralDir.appendLE16(utf8Flag)
            centralDir.appendLE16(0) // STORE
            centralDir.appendLE16(fixedDosTime)
            centralDir.appendLE16(fixedDosDate)
            centralDir.appendLE32(crc)
            centralDir.appendLE32(size32)
            centralDir.appendLE32(size32)
            centralDir.appendLE16(nameLen16)
            centralDir.appendLE16(0)
            centralDir.appendLE16(0)
            centralDir.appendLE16(0)
            centralDir.appendLE16(0)
            centralDir.appendLE32(0)
            centralDir.appendLE32(localOffset)
            centralDir.append(nameBytes)
        }

        let cdOffset = UInt32(body.count)
        let cdSize = UInt32(centralDir.count)
        let count16 = UInt16(sorted.count)
        body.append(centralDir)

        // End of central directory (22 bytes)
        body.appendLE32(0x0605_4B50)
        body.appendLE16(0)
        body.appendLE16(0)
        body.appendLE16(count16)
        body.appendLE16(count16)
        body.appendLE32(cdSize)
        body.appendLE32(cdOffset)
        body.appendLE16(0)

        return body
    }

    public static func extractEntries(from archiveData: Data) throws -> [String: Data] {
        guard archiveData.count >= 22 else {
            throw SelfwareAppForgeError.corruptSwZipArchive("Archive shorter than 22-byte EOCD header.")
        }
        guard archiveData.count <= ComposableAppForgeConstants.maxImportPayloadBytes else {
            throw SelfwareAppForgeError.corruptSwZipArchive("Archive exceeds 4 MiB import limit.")
        }
        guard isZipMagic(archiveData) else {
            throw SelfwareAppForgeError.corruptSwZipArchive("Missing PK ZIP magic signature.")
        }

        let bytes = [UInt8](archiveData)
        // Locate End of Central Directory (0x06054B50) scanning backwards across max 64 KiB comment window
        let minEocdPos = max(0, bytes.count - 22 - 65535)
        var foundEocdOffset: Int?
        var scan = bytes.count - 22
        while scan >= minEocdPos {
            if bytes.readLE32(at: scan) == 0x0605_4B50 {
                foundEocdOffset = scan
                break
            }
            scan -= 1
        }
        guard let eocdOffset = foundEocdOffset else {
            throw SelfwareAppForgeError.corruptSwZipArchive("Missing End of Central Directory record.")
        }

        let entryCount = Int(bytes.readLE16(at: eocdOffset + 10))
        let cdSize = Int(bytes.readLE32(at: eocdOffset + 12))
        let cdOffset = Int(bytes.readLE32(at: eocdOffset + 16))
        guard cdOffset >= 0, cdSize >= 0, cdOffset + cdSize <= eocdOffset else {
            throw SelfwareAppForgeError.corruptSwZipArchive("Central Directory bounds out of range.")
        }

        var extracted: [String: Data] = [:]
        var totalUncompressed = 0
        var cursor = cdOffset

        for _ in 0..<entryCount {
            guard cursor + 46 <= cdOffset + cdSize,
                  bytes.readLE32(at: cursor) == 0x0201_4B50
            else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Malformed Central Directory entry header.")
            }
            let flags = bytes.readLE16(at: cursor + 8)
            if (flags & 0x0001) != 0 {
                throw SelfwareAppForgeError.corruptSwZipArchive("Encrypted ZIP entries are unsupported.")
            }
            let method = bytes.readLE16(at: cursor + 10)
            let expectedCrc = bytes.readLE32(at: cursor + 16)
            let compSize = Int(bytes.readLE32(at: cursor + 20))
            let uncompSize = Int(bytes.readLE32(at: cursor + 24))
            let nameLen = Int(bytes.readLE16(at: cursor + 28))
            let extraLen = Int(bytes.readLE16(at: cursor + 30))
            let commentLen = Int(bytes.readLE16(at: cursor + 32))
            let localOffset = Int(bytes.readLE32(at: cursor + 42))

            let nameStart = cursor + 46
            let nextCursor = nameStart + nameLen + extraLen + commentLen
            guard nextCursor <= cdOffset + cdSize, nameLen > 0 else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Central Directory filename bounds invalid.")
            }
            guard let entryName = String(bytes: bytes[nameStart..<(nameStart + nameLen)], encoding: .utf8),
                  !entryName.contains(".."),
                  !entryName.hasPrefix("/"),
                  !entryName.contains("\\")
            else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Unsafe or non-UTF8 path inside .swzip.")
            }
            cursor = nextCursor

            if entryName.hasSuffix("/") { continue }
            guard uncompSize >= 0,
                  compSize >= 0,
                  totalUncompressed + uncompSize <= ComposableAppForgeConstants.maxImportPayloadBytes
            else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Uncompressed entry exceeds 4 MiB cap.")
            }

            guard localOffset >= 0,
                  localOffset + 30 <= bytes.count,
                  bytes.readLE32(at: localOffset) == 0x0403_4B50
            else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Invalid Local File Header offset for '\(entryName)'.")
            }
            let localNameLen = Int(bytes.readLE16(at: localOffset + 26))
            let localExtraLen = Int(bytes.readLE16(at: localOffset + 28))
            let dataStart = localOffset + 30 + localNameLen + localExtraLen
            let dataEnd = dataStart + compSize
            guard dataStart >= 0, dataEnd <= cdOffset else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Compressed payload out of bounds for '\(entryName)'.")
            }

            let compressedSlice = Data(bytes[dataStart..<dataEnd])
            let fileData: Data
            if method == 0 {
                guard compSize == uncompSize else {
                    throw SelfwareAppForgeError.corruptSwZipArchive("STORE size mismatch for '\(entryName)'.")
                }
                fileData = compressedSlice
            } else if method == 8 {
                if uncompSize == 0 {
                    fileData = Data()
                } else {
                    var outBuffer = [UInt8](repeating: 0, count: uncompSize)
                    let decodedCount = compressedSlice.withUnsafeBytes { rawSrc -> Int in
                        guard let srcBase = rawSrc.bindMemory(to: UInt8.self).baseAddress else { return 0 }
                        return compression_decode_buffer(
                            &outBuffer,
                            uncompSize,
                            srcBase,
                            compSize,
                            nil,
                            COMPRESSION_ZLIB
                        )
                    }
                    guard decodedCount == uncompSize else {
                        throw SelfwareAppForgeError.corruptSwZipArchive("DEFLATE decode failed for '\(entryName)'.")
                    }
                    fileData = Data(outBuffer)
                }
            } else {
                throw SelfwareAppForgeError.corruptSwZipArchive("Unsupported ZIP compression method \(method).")
            }

            let actualCrc = crc32(fileData)
            guard actualCrc == expectedCrc else {
                throw SelfwareAppForgeError.corruptSwZipArchive("CRC-32 mismatch on '\(entryName)'.")
            }

            totalUncompressed += uncompSize
            extracted[entryName] = fileData
        }

        return extracted
    }
}

private extension Data {
    mutating func appendLE16(_ value: UInt16) {
        var le = value.littleEndian
        Swift.withUnsafeBytes(of: &le) { append(contentsOf: $0) }
    }

    mutating func appendLE32(_ value: UInt32) {
        var le = value.littleEndian
        Swift.withUnsafeBytes(of: &le) { append(contentsOf: $0) }
    }
}

private extension Array where Element == UInt8 {
    func readLE16(at offset: Int) -> UInt16 {
        UInt16(self[offset]) | (UInt16(self[offset + 1]) << 8)
    }

    func readLE32(at offset: Int) -> UInt32 {
        UInt32(self[offset])
            | (UInt32(self[offset + 1]) << 8)
            | (UInt32(self[offset + 2]) << 16)
            | (UInt32(self[offset + 3]) << 24)
    }
}

/// Deterministic compiled micro-app cartridge bundle (`.swapp.json` / `.swzip`) with SHA-256 content digest.
public struct ComposedSwAppCartridge: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let schemaVersion: String
    public let cartridgeId: String
    public let title: String
    public let editionMode: KaleidoEditionMode
    public let componentIds: [String]
    public let edges: [ComposablePortEdge]
    public let inPort: ComposablePortType
    public let outPort: ComposablePortType
    public let domainsCovered: [ComposableDomain]
    public let requiresHumanSignoff: Bool
    public let cloudEgressBytes: Int64
    public let preservesUndo: Bool
    public let contentSha256: String

    public var id: String { cartridgeId }
    public var shortSha256: String { String(contentSha256.prefix(12)) }

    enum CodingKeys: String, CodingKey {
        case schemaVersion = "schema_version"
        case cartridgeId = "cartridge_id"
        case title
        case editionMode = "edition_mode"
        case componentIds = "component_ids"
        case edges
        case inPort = "in_port"
        case outPort = "out_port"
        case domainsCovered = "domains_covered"
        case requiresHumanSignoff = "requires_human_signoff"
        case cloudEgressBytes = "cloud_egress_bytes"
        case preservesUndo = "preserves_undo"
        case contentSha256 = "content_sha256"
    }

    public static func sanitizeSlug(_ rawTitle: String) -> String {
        let lower = rawTitle.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var chars: [Character] = []
        var prevUnderscore = false
        for scalar in lower.unicodeScalars {
            let isAlnum = (scalar.value >= 97 && scalar.value <= 122) || (scalar.value >= 48 && scalar.value <= 57)
            if isAlnum {
                chars.append(Character(scalar))
                prevUnderscore = false
            } else if !prevUnderscore && !chars.isEmpty {
                chars.append("_")
                prevUnderscore = true
            }
        }
        while chars.last == "_" { chars.removeLast() }
        let joined = String(chars.prefix(28))
        return joined.isEmpty ? "forged_app" : joined
    }

    public static func computeCanonicalDigest(
        schemaVersion: String,
        title: String,
        editionMode: KaleidoEditionMode,
        componentIds: [String],
        edges: [ComposablePortEdge],
        inPort: ComposablePortType,
        outPort: ComposablePortType,
        domainsCovered: [ComposableDomain],
        requiresHumanSignoff: Bool,
        cloudEgressBytes: Int64,
        preservesUndo: Bool
    ) -> String {
        var lines: [String] = [
            "SCHEMA|\(schemaVersion)",
            "TITLE|\(title.trimmingCharacters(in: .whitespacesAndNewlines))",
            "EDITION|\(editionMode.wireId)",
            "PORTS|\(inPort.wireId)->\(outPort.wireId)",
            "DOMAINS|\(domainsCovered.map(\.wireId).joined(separator: ","))",
            "FLAGS|signoff=\(requiresHumanSignoff ? 1 : 0)|egress=\(cloudEgressBytes)|undo=\(preservesUndo ? 1 : 0)",
            "NODES|\(componentIds.joined(separator: ","))",
        ]
        for edge in edges {
            lines.append("EDGE|\(edge.fromComponentId):\(edge.outPort.wireId)->\(edge.toComponentId):\(edge.inPort.wireId)")
        }
        let payload = Data(lines.joined(separator: "\n").utf8)
        let digest = SHA256.hash(data: payload)
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func compile(
        title: String = "Forged Sovereign Micro-App",
        edges: [ComposablePortEdge],
        fallbackChainIds: [String] = [],
        editionMode: KaleidoEditionMode = .archivalDay,
        explicitHumanConfirmed: Bool = true
    ) throws -> ComposedSwAppCartridge {
        let resolvedEdges = edges.isEmpty && fallbackChainIds.count >= 2
            ? ComposablePortEdge.edges(fromChain: fallbackChainIds)
            : edges
        let validation = ComposableChainValidator.validateEdges(
            resolvedEdges,
            fallbackSingleComponentIds: fallbackChainIds,
            explicitHumanConfirmed: explicitHumanConfirmed
        )
        switch validation {
        case let .valid(componentIds, inPort, outPort, domainsCovered, requiresHumanSignoff, egressBytes, preservesUndo):
            let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? "Forged Sovereign Micro-App"
                : title.trimmingCharacters(in: .whitespacesAndNewlines)
            let digest = computeCanonicalDigest(
                schemaVersion: ComposableAppForgeConstants.cartridgeSchemaVersion,
                title: cleanTitle,
                editionMode: editionMode,
                componentIds: componentIds,
                edges: resolvedEdges,
                inPort: inPort,
                outPort: outPort,
                domainsCovered: domainsCovered,
                requiresHumanSignoff: requiresHumanSignoff,
                cloudEgressBytes: egressBytes,
                preservesUndo: preservesUndo
            )
            let slug = sanitizeSlug(cleanTitle)
            let cartridgeId = "swapp_\(slug)_\(digest.prefix(12))"
            return ComposedSwAppCartridge(
                schemaVersion: ComposableAppForgeConstants.cartridgeSchemaVersion,
                cartridgeId: cartridgeId,
                title: cleanTitle,
                editionMode: editionMode,
                componentIds: componentIds,
                edges: resolvedEdges,
                inPort: inPort,
                outPort: outPort,
                domainsCovered: domainsCovered,
                requiresHumanSignoff: requiresHumanSignoff,
                cloudEgressBytes: egressBytes,
                preservesUndo: preservesUndo,
                contentSha256: digest
            )
        case let .blocked(reasonCode, message):
            throw SelfwareAppForgeError.invalidComposition(reasonCode: reasonCode, message: message)
        }
    }

    public static func compile(
        title: String = "Forged Sovereign Micro-App",
        chainIds: [String],
        editionMode: KaleidoEditionMode = .archivalDay,
        explicitHumanConfirmed: Bool = true
    ) throws -> ComposedSwAppCartridge {
        try compile(
            title: title,
            edges: ComposablePortEdge.edges(fromChain: chainIds),
            fallbackChainIds: chainIds,
            editionMode: editionMode,
            explicitHumanConfirmed: explicitHumanConfirmed
        )
    }

    public func verifyIntegrity(explicitHumanConfirmed: Bool = true) throws {
        guard schemaVersion == ComposableAppForgeConstants.cartridgeSchemaVersion else {
            throw SelfwareAppForgeError.unsupportedSchema(schemaVersion)
        }
        guard cloudEgressBytes == 0 && preservesUndo else {
            throw SelfwareAppForgeError.invalidComposition(
                reasonCode: "privacy_or_undo_violation",
                message: "Cartridge violates 0 B cloud egress or undo invariant."
            )
        }
        let expectedDigest = Self.computeCanonicalDigest(
            schemaVersion: schemaVersion,
            title: title,
            editionMode: editionMode,
            componentIds: componentIds,
            edges: edges,
            inPort: inPort,
            outPort: outPort,
            domainsCovered: domainsCovered,
            requiresHumanSignoff: requiresHumanSignoff,
            cloudEgressBytes: cloudEgressBytes,
            preservesUndo: preservesUndo
        )
        guard expectedDigest.caseInsensitiveCompare(contentSha256) == .orderedSame else {
            throw SelfwareAppForgeError.digestMismatch(expected: expectedDigest, actual: contentSha256)
        }
        let validation = ComposableChainValidator.validateEdges(
            edges,
            fallbackSingleComponentIds: componentIds,
            explicitHumanConfirmed: explicitHumanConfirmed
        )
        if case let .blocked(reasonCode, message) = validation {
            throw SelfwareAppForgeError.invalidComposition(reasonCode: reasonCode, message: message)
        }
    }

    public func encodeDeterministicJson() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return try encoder.encode(self)
    }

    public func buildDeterministicSwZipArchive() throws -> Data {
        let jsonBytes = try encodeDeterministicJson()
        let jsonSha = SHA256.hash(data: jsonBytes).map { String(format: "%02x", $0) }.joined()
        let manifest = "\(jsonSha)  \(ComposableAppForgeConstants.archiveCartridgeEntryName)\n\(contentSha256)  content_digest\n"
        return try DeterministicSwZipArchiver.buildDeterministicArchive(
            entries: [
                (path: ComposableAppForgeConstants.archiveCartridgeEntryName, data: jsonBytes),
                (path: ComposableAppForgeConstants.archiveManifestEntryName, data: Data(manifest.utf8)),
            ]
        )
    }

    public static func decodeAndVerify(
        from rawData: Data,
        explicitHumanConfirmed: Bool = true
    ) throws -> ComposedSwAppCartridge {
        guard !rawData.isEmpty, rawData.count <= ComposableAppForgeConstants.maxImportPayloadBytes else {
            throw SelfwareAppForgeError.corruptCartridgePayload("Payload empty or exceeds 4 MiB ceiling.")
        }

        let jsonBytes: Data
        if DeterministicSwZipArchiver.isZipMagic(rawData) {
            let entries = try DeterministicSwZipArchiver.extractEntries(from: rawData)
            if let primary = entries[ComposableAppForgeConstants.archiveCartridgeEntryName] {
                jsonBytes = primary
            } else if let firstSwApp = entries
                .sorted(by: { $0.key < $1.key })
                .first(where: { $0.key.lowercased().hasSuffix(".json") })?.value
            {
                jsonBytes = firstSwApp
            } else {
                throw SelfwareAppForgeError.corruptSwZipArchive("No .swapp.json cartridge found inside .swzip archive.")
            }
        } else {
            jsonBytes = rawData
        }

        let cartridge: ComposedSwAppCartridge
        do {
            cartridge = try JSONDecoder().decode(ComposedSwAppCartridge.self, from: jsonBytes)
        } catch {
            throw SelfwareAppForgeError.corruptCartridgePayload(error.localizedDescription)
        }
        try cartridge.verifyIntegrity(explicitHumanConfirmed: explicitHumanConfirmed)
        return cartridge
    }
}

/// Atomic local persistence vault for forged `ComposedSwAppCartridge` bundles under
/// `Application Support/SelfwareAppForge/` with strict `isExcludedFromBackup = true`.
public struct SelfwareAppForgeVault: Sendable {
    public let directoryURL: URL

    public var exportsDirectoryURL: URL {
        directoryURL.appendingPathComponent("exports", isDirectory: true)
    }

    private var activePointerFileURL: URL {
        directoryURL.appendingPathComponent(".last_active_cartridge_id", isDirectory: false)
    }

    public init(directoryURL: URL? = nil) {
        if let directoryURL {
            self.directoryURL = directoryURL.standardizedFileURL
        } else {
            self.directoryURL = Self.defaultDirectoryURL().standardizedFileURL
        }
    }

    public static func defaultDirectoryURL(fileManager: FileManager = .default) -> URL {
        let base = (try? fileManager.url(
            for: .applicationSupportDirectory,
            in: .userDomainMask,
            appropriateFor: nil,
            create: true
        )) ?? fileManager.temporaryDirectory
        return base.appendingPathComponent(ComposableAppForgeConstants.vaultFolderName, isDirectory: true)
    }

    @discardableResult
    public func ensureDirectoriesExcludedFromBackup() throws -> Bool {
        let rootExcluded = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: directoryURL)
        let exportsExcluded = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: exportsDirectoryURL)
        guard rootExcluded && exportsExcluded else {
            throw SelfwareAppForgeError.backupExclusionFailed(directoryURL.path)
        }
        return true
    }

    private static func safeFileToken(_ rawId: String) -> String {
        let allowed = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-")
        let filtered = String(rawId.filter { allowed.contains($0) }.prefix(80))
        return filtered.isEmpty ? "forged_cartridge" : filtered
    }

    private func writeAtomicallyAndExcludeBackup(_ data: Data, to destinationURL: URL) throws {
        let parentDir = destinationURL.deletingLastPathComponent()
        _ = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: parentDir)

        let stagedURL = parentDir.appendingPathComponent(".\(destinationURL.lastPathComponent).\(UUID().uuidString).tmp")
        do {
            try data.write(to: stagedURL, options: [.atomic])
            if FileManager.default.fileExists(atPath: destinationURL.path) {
                _ = try FileManager.default.replaceItemAt(destinationURL, withItemAt: stagedURL)
            } else {
                try FileManager.default.moveItem(at: stagedURL, to: destinationURL)
            }
        } catch {
            try? FileManager.default.removeItem(at: stagedURL)
            throw SelfwareAppForgeError.ioFailure(error.localizedDescription)
        }

        do {
            let excluded = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: destinationURL)
            guard excluded else {
                try? FileManager.default.removeItem(at: destinationURL)
                throw SelfwareAppForgeError.backupExclusionFailed(destinationURL.path)
            }
        } catch let forgeErr as SelfwareAppForgeError {
            throw forgeErr
        } catch {
            try? FileManager.default.removeItem(at: destinationURL)
            throw SelfwareAppForgeError.backupExclusionFailed("\(destinationURL.path): \(error.localizedDescription)")
        }
    }

    @discardableResult
    public func saveCartridge(_ cartridge: ComposedSwAppCartridge) throws -> URL {
        try cartridge.verifyIntegrity()
        _ = try ensureDirectoriesExcludedFromBackup()

        let jsonData = try cartridge.encodeDeterministicJson()
        let filename = "\(Self.safeFileToken(cartridge.cartridgeId))\(ComposableAppForgeConstants.swAppJsonSuffix)"
        let destURL = directoryURL.appendingPathComponent(filename, isDirectory: false)
        try writeAtomicallyAndExcludeBackup(jsonData, to: destURL)
        try writeAtomicallyAndExcludeBackup(Data(cartridge.cartridgeId.utf8), to: activePointerFileURL)
        return destURL
    }

    public func listSavedCartridges() throws -> [ComposedSwAppCartridge] {
        guard FileManager.default.fileExists(atPath: directoryURL.path) else {
            return []
        }
        let items = try FileManager.default.contentsOfDirectory(
            at: directoryURL,
            includingPropertiesForKeys: nil,
            options: [.skipsHiddenFiles]
        )
        var loaded: [ComposedSwAppCartridge] = []
        for url in items where url.lastPathComponent.hasSuffix(ComposableAppForgeConstants.swAppJsonSuffix) {
            if let data = try? Data(contentsOf: url),
               let verified = try? ComposedSwAppCartridge.decodeAndVerify(from: data)
            {
                loaded.append(verified)
            }
        }
        return loaded.sorted { $0.cartridgeId < $1.cartridgeId }
    }

    public func loadCartridge(id cartridgeId: String) throws -> ComposedSwAppCartridge {
        let filename = "\(Self.safeFileToken(cartridgeId))\(ComposableAppForgeConstants.swAppJsonSuffix)"
        let targetURL = directoryURL.appendingPathComponent(filename, isDirectory: false)
        guard FileManager.default.fileExists(atPath: targetURL.path) else {
            throw SelfwareAppForgeError.cartridgeNotFound(cartridgeId)
        }
        let data = try Data(contentsOf: targetURL)
        return try ComposedSwAppCartridge.decodeAndVerify(from: data)
    }

    public func loadLastActiveCartridge() throws -> ComposedSwAppCartridge? {
        if FileManager.default.fileExists(atPath: activePointerFileURL.path),
           let rawId = try? String(contentsOf: activePointerFileURL, encoding: .utf8)
               .trimmingCharacters(in: .whitespacesAndNewlines),
           !rawId.isEmpty,
           let found = try? loadCartridge(id: rawId)
        {
            return found
        }
        return try listSavedCartridges().first
    }

    public func deleteCartridge(id cartridgeId: String) throws {
        let filename = "\(Self.safeFileToken(cartridgeId))\(ComposableAppForgeConstants.swAppJsonSuffix)"
        let targetURL = directoryURL.appendingPathComponent(filename, isDirectory: false)
        if FileManager.default.fileExists(atPath: targetURL.path) {
            try FileManager.default.removeItem(at: targetURL)
        }
    }

    public func exportCartridgeJson(_ cartridge: ComposedSwAppCartridge) throws -> URL {
        try cartridge.verifyIntegrity()
        _ = try ensureDirectoriesExcludedFromBackup()
        let jsonData = try cartridge.encodeDeterministicJson()
        let exportURL = exportsDirectoryURL.appendingPathComponent(
            "\(Self.safeFileToken(cartridge.cartridgeId))\(ComposableAppForgeConstants.swAppJsonSuffix)",
            isDirectory: false
        )
        try writeAtomicallyAndExcludeBackup(jsonData, to: exportURL)
        return exportURL
    }

    public func exportCartridgeSwZip(_ cartridge: ComposedSwAppCartridge) throws -> URL {
        try cartridge.verifyIntegrity()
        _ = try ensureDirectoriesExcludedFromBackup()
        let zipData = try cartridge.buildDeterministicSwZipArchive()
        let exportURL = exportsDirectoryURL.appendingPathComponent(
            "\(Self.safeFileToken(cartridge.cartridgeId)).\(ComposableAppForgeConstants.swZipExtension)",
            isDirectory: false
        )
        try writeAtomicallyAndExcludeBackup(zipData, to: exportURL)
        return exportURL
    }

    public func importCartridge(from fileURL: URL, persistToVault: Bool = true) throws -> ComposedSwAppCartridge {
        let scoped = fileURL.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                fileURL.stopAccessingSecurityScopedResource()
            }
        }
        let rawData: Data
        do {
            rawData = try Data(contentsOf: fileURL)
        } catch {
            throw SelfwareAppForgeError.ioFailure(error.localizedDescription)
        }
        let cartridge = try ComposedSwAppCartridge.decodeAndVerify(from: rawData)
        if persistToVault {
            _ = try saveCartridge(cartridge)
        }
        return cartridge
    }
}

// ============================================================================
// MARK: - 4. Deterministic Cross-Platform Parity Digest (`ComposableCanonicalContract`)
// ============================================================================

public enum ComposableCanonicalContract {
    public static let canonicalContractPayload: String = {
        var lines: [String] = [
            "\(ComposableStudioConstants.schemaVersion)|plate_r=\(ComposableStudioConstants.plateCornerRadiusPt)|stamp_r=\(ComposableStudioConstants.stampCornerRadiusPt)|border_w=\(ComposableStudioConstants.frameBorderWidthPt)|shadow_off=\(ComposableStudioConstants.letterpressShadowOffsetPt)|day_bg=\(ComposableStudioConstants.dayCanvasHex)|day_ink=\(ComposableStudioConstants.dayBodyInkHex)|day_acc=\(ComposableStudioConstants.dayAccentHex)|night_bg=\(ComposableStudioConstants.nightCanvasHex)|night_ink=\(ComposableStudioConstants.nightBodyInkHex)|night_acc=\(ComposableStudioConstants.nightAccentHex)|egress=\(ComposableStudioConstants.cloudEgressBytes)"
        ]
        for tag in ComposableStudioConstants.allCanonicalIdentifiers {
            lines.append("ID|\(tag)")
        }
        for spec in ComposableComponentSpec.canonicalCatalog {
            lines.append("COMP|\(spec.componentId)|\(spec.domain.wireId)|\(spec.inPort.wireId)->\(spec.outPort.wireId)")
        }
        return lines.joined(separator: "\n")
    }()

    public static let contractSha256Hex: String = {
        let digest = SHA256.hash(data: Data(canonicalContractPayload.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }()

    public static var contractSha256Short: String {
        String(contractSha256Hex.prefix(12))
    }
}

// ============================================================================
// MARK: - 5. Immutable State, 1-Tap Undo Stack & ViewModel
// ============================================================================

public struct ComposableStudioSnapshot: Equatable, Sendable {
    public var editionMode: KaleidoEditionMode
    public var selectedTab: ComposableStudioTab
    public var exercisedComponentIds: Set<String>
    public var triggerGateArmed: Bool
    public var triggerPulseCount: Int
    public var airlockSanitizedCount: Int
    public var humanSignoffGranted: Bool
    public var snapshotVersion: Int
    public var reminderCadenceIndex: Int
    public var graceSnoozeMinutes: Int
    public var activePinsCount: Int
    public var biometricCheckinsCount: Int
    public var triageProcessedCount: Int
    public var focusElapsedMinutes: Int
    public var focusMaskerDba: Double
    public var checklistCompletedCount: Int
    public var budgetPrimaryCents: Int64
    public var budgetReserveCents: Int64
    public var useAlternateChartDataset: Bool
    public var composerChainIds: [String]
    public var customEdges: [ComposablePortEdge]
    public var draftEdgeSourceId: String
    public var draftEdgeTargetId: String
    public var lastForgedCartridgeId: String?
    public var lastForgedCartridgeSha256: String?
    public var forgeStatusMessage: String?
    public var composedRunsCount: Int
    public var cloudEgressBytes: Int64

    public init(
        editionMode: KaleidoEditionMode = .archivalDay,
        selectedTab: ComposableStudioTab = .workflows,
        exercisedComponentIds: Set<String> = [],
        triggerGateArmed: Bool = true,
        triggerPulseCount: Int = 0,
        airlockSanitizedCount: Int = 0,
        humanSignoffGranted: Bool = false,
        snapshotVersion: Int = 1,
        reminderCadenceIndex: Int = 0,
        graceSnoozeMinutes: Int = 0,
        activePinsCount: Int = 1,
        biometricCheckinsCount: Int = 0,
        triageProcessedCount: Int = 0,
        focusElapsedMinutes: Int = 25,
        focusMaskerDba: Double = 68.0,
        checklistCompletedCount: Int = 2,
        budgetPrimaryCents: Int64 = 8000,
        budgetReserveCents: Int64 = 4000,
        useAlternateChartDataset: Bool = false,
        composerChainIds: [String] = ComposableChainValidator.crossDomainCanonicalPreset,
        customEdges: [ComposablePortEdge]? = nil,
        draftEdgeSourceId: String? = nil,
        draftEdgeTargetId: String? = nil,
        lastForgedCartridgeId: String? = nil,
        lastForgedCartridgeSha256: String? = nil,
        forgeStatusMessage: String? = nil,
        composedRunsCount: Int = 0,
        cloudEgressBytes: Int64 = ComposableStudioConstants.cloudEgressBytes
    ) {
        self.editionMode = editionMode
        self.selectedTab = selectedTab
        self.exercisedComponentIds = exercisedComponentIds
        self.triggerGateArmed = triggerGateArmed
        self.triggerPulseCount = triggerPulseCount
        self.airlockSanitizedCount = airlockSanitizedCount
        self.humanSignoffGranted = humanSignoffGranted
        self.snapshotVersion = snapshotVersion
        self.reminderCadenceIndex = reminderCadenceIndex
        self.graceSnoozeMinutes = graceSnoozeMinutes
        self.activePinsCount = activePinsCount
        self.biometricCheckinsCount = biometricCheckinsCount
        self.triageProcessedCount = triageProcessedCount
        self.focusElapsedMinutes = focusElapsedMinutes
        self.focusMaskerDba = focusMaskerDba
        self.checklistCompletedCount = checklistCompletedCount
        self.budgetPrimaryCents = budgetPrimaryCents
        self.budgetReserveCents = budgetReserveCents
        self.useAlternateChartDataset = useAlternateChartDataset
        self.composerChainIds = composerChainIds
        let resolvedEdges = customEdges ?? ComposablePortEdge.edges(fromChain: composerChainIds)
        self.customEdges = resolvedEdges
        let defaultSrc = draftEdgeSourceId ?? composerChainIds.last ?? ComposableStudioConstants.wfTriggerGate
        self.draftEdgeSourceId = defaultSrc
        let defaultDst = draftEdgeTargetId
            ?? ComposableChainValidator.compatibleNextComponents(
                after: defaultSrc,
                excluding: Set(composerChainIds)
            ).first?.componentId
            ?? ComposableStudioConstants.wfTaintAirlock
        self.draftEdgeTargetId = defaultDst
        self.lastForgedCartridgeId = lastForgedCartridgeId
        self.lastForgedCartridgeSha256 = lastForgedCartridgeSha256
        self.forgeStatusMessage = forgeStatusMessage
        self.composedRunsCount = composedRunsCount
        self.cloudEgressBytes = cloudEgressBytes
    }
}

public struct ComposableStudioState: Equatable, Sendable {
    public var current: ComposableStudioSnapshot
    public var undoStack: [ComposableStudioSnapshot]

    public init(
        current: ComposableStudioSnapshot = ComposableStudioSnapshot(),
        undoStack: [ComposableStudioSnapshot] = []
    ) {
        self.current = current
        self.undoStack = undoStack
    }

    public var editionMode: KaleidoEditionMode { current.editionMode }
    public var selectedTab: ComposableStudioTab { current.selectedTab }
    public var palette: ComposableStudioPalette { ComposableStudioPalette.resolve(current.editionMode) }
    public var canUndo: Bool { !undoStack.isEmpty }
    public var cloudEgressBytes: Int64 { current.cloudEgressBytes }
    public var composerValidation: CompositionValidationResult {
        if !current.customEdges.isEmpty {
            return ComposableChainValidator.validateEdges(
                current.customEdges,
                fallbackSingleComponentIds: current.composerChainIds
            )
        }
        return ComposableChainValidator.tryComposeChain(current.composerChainIds)
    }

    public var draftPortEdge: ComposablePortEdge? {
        ComposablePortEdge.make(from: current.draftEdgeSourceId, to: current.draftEdgeTargetId)
    }

    public var cadenceLabel: String {
        switch current.reminderCadenceIndex % 3 {
        case 0: return "15m Interval"
        case 1: return "1h Interval"
        default: return "Daily 09:00"
        }
    }

    public var budgetTotalCents: Int64 {
        current.budgetPrimaryCents + current.budgetReserveCents
    }

    private mutating func pushSnapshot(_ next: ComposableStudioSnapshot) {
        var nextStack = undoStack + [current]
        if nextStack.count > 24 {
            nextStack = Array(nextStack.suffix(24))
        }
        var clean = next
        clean.cloudEgressBytes = 0
        self.current = clean
        self.undoStack = nextStack
    }

    public mutating func toggleEditionMode() {
        var next = current
        next.editionMode = current.editionMode.toggled()
        pushSnapshot(next)
    }

    public mutating func selectTab(_ tab: ComposableStudioTab) {
        current.selectedTab = tab
        current.cloudEgressBytes = 0
    }

    public mutating func undo() {
        guard let prev = undoStack.last else { return }
        var restored = prev
        restored.cloudEgressBytes = 0
        current = restored
        undoStack.removeLast()
    }

    public mutating func toggleChartDataset() {
        var next = current
        next.useAlternateChartDataset.toggle()
        pushSnapshot(next)
    }

    public mutating func applyComposerPreset(_ ids: [String]) {
        var next = current
        next.composerChainIds = ids
        next.customEdges = ComposablePortEdge.edges(fromChain: ids)
        if let tail = ids.last {
            next.draftEdgeSourceId = tail
            if let compat = ComposableChainValidator.compatibleNextComponents(
                after: tail,
                excluding: Set(ids)
            ).first {
                next.draftEdgeTargetId = compat.componentId
            }
        }
        pushSnapshot(next)
    }

    private static func orderedVertices(from edges: [ComposablePortEdge]) -> [String] {
        if case let .valid(componentIds, _, _, _, _, _, _) = ComposableChainValidator.validateEdges(edges) {
            return componentIds
        }
        var seen = Set<String>()
        var ordered: [String] = []
        for edge in edges {
            if seen.insert(edge.fromComponentId).inserted {
                ordered.append(edge.fromComponentId)
            }
            if seen.insert(edge.toComponentId).inserted {
                ordered.append(edge.toComponentId)
            }
        }
        return ordered
    }

    @discardableResult
    public mutating func addCustomPortEdge(from sourceId: String, to targetId: String) -> CompositionValidationResult {
        guard let edge = ComposablePortEdge.make(from: sourceId, to: targetId) else {
            return .blocked(reasonCode: "unknown_component", message: "Unknown source or target component ID.")
        }
        var next = current
        if !next.customEdges.contains(edge) {
            next.customEdges.append(edge)
        }
        let ordered = Self.orderedVertices(from: next.customEdges)
        next.composerChainIds = ordered
        next.draftEdgeSourceId = targetId
        if let nextCompat = ComposableChainValidator.compatibleNextComponents(
            after: targetId,
            excluding: Set(ordered)
        ).first {
            next.draftEdgeTargetId = nextCompat.componentId
        }
        next.forgeStatusMessage = "EDGE ADDED: \(edge.displaySummary)"
        pushSnapshot(next)
        return composerValidation
    }

    @discardableResult
    public mutating func addDraftPortEdge() -> CompositionValidationResult {
        addCustomPortEdge(from: current.draftEdgeSourceId, to: current.draftEdgeTargetId)
    }

    public mutating func removeCustomPortEdge(at index: Int) {
        guard current.customEdges.indices.contains(index) else { return }
        var next = current
        let removed = next.customEdges.remove(at: index)
        next.composerChainIds = next.customEdges.isEmpty ? [] : Self.orderedVertices(from: next.customEdges)
        next.forgeStatusMessage = "EDGE REMOVED: \(removed.fromComponentId) -> \(removed.toComponentId)"
        pushSnapshot(next)
    }

    public mutating func removeCustomPortEdge(id edgeId: String) {
        guard let idx = current.customEdges.firstIndex(where: { $0.id == edgeId }) else { return }
        removeCustomPortEdge(at: idx)
    }

    public mutating func removeLastCustomPortEdge() {
        guard !current.customEdges.isEmpty else { return }
        removeCustomPortEdge(at: current.customEdges.count - 1)
    }

    public mutating func clearComposerGraph() {
        var next = current
        next.customEdges = []
        next.composerChainIds = []
        next.draftEdgeSourceId = ComposableStudioConstants.wfTriggerGate
        next.draftEdgeTargetId = ComposableStudioConstants.remGraceSnooze
        next.forgeStatusMessage = "GRAPH CLEARED · SELECT PORTS TO WIRE"
        pushSnapshot(next)
    }

    public mutating func setDraftEdgeEndpoints(from sourceId: String? = nil, to targetId: String? = nil) {
        if let sourceId, ComposableComponentSpec.find(sourceId) != nil {
            current.draftEdgeSourceId = sourceId
        }
        if let targetId, ComposableComponentSpec.find(targetId) != nil {
            current.draftEdgeTargetId = targetId
        }
        current.cloudEgressBytes = 0
    }

    public mutating func cycleDraftEdgeSource() {
        let allIds = ComposableStudioConstants.allComponentIds
        let curIdx = allIds.firstIndex(of: current.draftEdgeSourceId) ?? 0
        let nextSrc = allIds[(curIdx + 1) % allIds.count]
        current.draftEdgeSourceId = nextSrc
        if let compat = ComposableChainValidator.compatibleNextComponents(
            after: nextSrc,
            excluding: Set(current.composerChainIds)
        ).first ?? ComposableChainValidator.compatibleNextComponents(after: nextSrc).first {
            current.draftEdgeTargetId = compat.componentId
        }
        current.cloudEgressBytes = 0
    }

    public mutating func cycleDraftEdgeTarget() {
        let allIds = ComposableStudioConstants.allComponentIds.filter { $0 != current.draftEdgeSourceId }
        guard !allIds.isEmpty else { return }
        let curIdx = allIds.firstIndex(of: current.draftEdgeTargetId) ?? -1
        current.draftEdgeTargetId = allIds[(curIdx + 1) % allIds.count]
        current.cloudEgressBytes = 0
    }

    public func compileCartridge(title: String = "Forged Sovereign Micro-App") throws -> ComposedSwAppCartridge {
        try ComposedSwAppCartridge.compile(
            title: title,
            edges: current.customEdges,
            fallbackChainIds: current.composerChainIds,
            editionMode: current.editionMode
        )
    }

    @discardableResult
    public mutating func forgeAndPersistCartridge(
        title: String = "Forged Sovereign Micro-App",
        vault: SelfwareAppForgeVault = SelfwareAppForgeVault()
    ) throws -> (cartridge: ComposedSwAppCartridge, savedURL: URL) {
        let cartridge = try compileCartridge(title: title)
        let savedURL = try vault.saveCartridge(cartridge)
        var next = current
        next.lastForgedCartridgeId = cartridge.cartridgeId
        next.lastForgedCartridgeSha256 = cartridge.contentSha256
        next.forgeStatusMessage = "SAVED \(cartridge.cartridgeId) · SHA256=\(cartridge.shortSha256)"
        pushSnapshot(next)
        return (cartridge, savedURL)
    }

    public mutating func applyCartridge(_ cartridge: ComposedSwAppCartridge) {
        var next = current
        next.editionMode = cartridge.editionMode
        next.composerChainIds = cartridge.componentIds
        next.customEdges = cartridge.edges.isEmpty
            ? ComposablePortEdge.edges(fromChain: cartridge.componentIds)
            : cartridge.edges
        if let tail = cartridge.componentIds.last {
            next.draftEdgeSourceId = tail
            if let compat = ComposableChainValidator.compatibleNextComponents(
                after: tail,
                excluding: Set(cartridge.componentIds)
            ).first {
                next.draftEdgeTargetId = compat.componentId
            }
        }
        next.lastForgedCartridgeId = cartridge.cartridgeId
        next.lastForgedCartridgeSha256 = cartridge.contentSha256
        next.forgeStatusMessage = "LOADED \(cartridge.cartridgeId) · SHA256=\(cartridge.shortSha256)"
        pushSnapshot(next)
    }

    public mutating func executeComposedChain() {
        guard case let .valid(validIds, _, _, _, _, _, _) = composerValidation else { return }
        var next = current
        next.composedRunsCount += 1
        next.exercisedComponentIds.formUnion(validIds)
        pushSnapshot(next)
    }

    public mutating func exerciseComponent(_ componentId: String) {
        var next = current
        next.exercisedComponentIds.insert(componentId)
        switch componentId {
        case ComposableStudioConstants.wfTriggerGate:
            next.triggerGateArmed = true
            next.triggerPulseCount += 1
        case ComposableStudioConstants.wfTaintAirlock:
            next.airlockSanitizedCount += 1
        case ComposableStudioConstants.wfHumanSignoff:
            next.humanSignoffGranted = true
        case ComposableStudioConstants.wfSnapshotCommit:
            next.snapshotVersion += 1
        case ComposableStudioConstants.remCadenceAlarm:
            next.reminderCadenceIndex = (current.reminderCadenceIndex + 1) % 3
        case ComposableStudioConstants.remGraceSnooze:
            next.graceSnoozeMinutes += 15
        case ComposableStudioConstants.remSinglePin:
            next.activePinsCount = current.activePinsCount == 0 ? 1 : 0
        case ComposableStudioConstants.remBiometricNudge:
            next.biometricCheckinsCount += 1
        case ComposableStudioConstants.prodInboxTriage:
            next.triageProcessedCount += 1
        case ComposableStudioConstants.prodFocusTimer:
            next.focusElapsedMinutes = current.focusElapsedMinutes >= 50 ? 25 : current.focusElapsedMinutes + 5
            next.focusMaskerDba = min(ComposableStudioConstants.maxFocusMaskerDba, 68.0)
        case ComposableStudioConstants.prodChecklistAnvil:
            next.checklistCompletedCount = min(6, current.checklistCompletedCount + 1)
        case ComposableStudioConstants.prodBudgetTally:
            let nextPrimary: Int64 = current.budgetPrimaryCents >= 9000 ? 7000 : current.budgetPrimaryCents + 500
            let nextReserve: Int64 = 12000 - nextPrimary
            next.budgetPrimaryCents = nextPrimary
            next.budgetReserveCents = nextReserve
        case ComposableStudioConstants.chartWorkflowSpark,
             ComposableStudioConstants.chartFocusLine,
             ComposableStudioConstants.chartHabitBars,
             ComposableStudioConstants.chartBudgetProgress:
            next.useAlternateChartDataset.toggle()
        default:
            break
        }
        pushSnapshot(next)
    }

    public func statusSummary(for componentId: String) -> String {
        switch componentId {
        case ComposableStudioConstants.wfTriggerGate:
            return "ARMED=\(current.triggerGateArmed) · PULSES=\(current.triggerPulseCount) · 0 B CLOUD"
        case ComposableStudioConstants.wfTaintAirlock:
            return "TOOLS_DISARMED=true · SANITIZED=\(current.airlockSanitizedCount) · 0 B CLOUD"
        case ComposableStudioConstants.wfHumanSignoff:
            return "SWPOH1_SIGNED=\(current.humanSignoffGranted) · L3_GUARD=ACTIVE"
        case ComposableStudioConstants.wfSnapshotCommit:
            return "SNAPSHOT=v\(current.snapshotVersion).enc · 1-TAP_UNDO=READY"
        case ComposableStudioConstants.remCadenceAlarm:
            return "CADENCE=\(cadenceLabel) · LOCAL_CRON=ON"
        case ComposableStudioConstants.remGraceSnooze:
            return "GRACE_SHIELD=+\(current.graceSnoozeMinutes)m · ZERO_SHAME=true"
        case ComposableStudioConstants.remSinglePin:
            return "ACTIVE_PINS=\(current.activePinsCount)/1 (MONONOTE CAP)"
        case ComposableStudioConstants.remBiometricNudge:
            return "CHECKINS=\(current.biometricCheckinsCount) · LOCAL_ENCLAVE=true"
        case ComposableStudioConstants.prodInboxTriage:
            return "TRIAGED=\(current.triageProcessedCount) · 4-WAY_UNDO=READY"
        case ComposableStudioConstants.prodFocusTimer:
            return "FOCUS=\(current.focusElapsedMinutes)m · MASKER=\(Int(current.focusMaskerDba)) dBA <= 75"
        case ComposableStudioConstants.prodChecklistAnvil:
            return "COMPLETED=\(current.checklistCompletedCount)/6 · FSRS_READY"
        case ComposableStudioConstants.prodBudgetTally:
            return "SPLIT=\(current.budgetPrimaryCents)c + \(current.budgetReserveCents)c = \(budgetTotalCents)c"
        case ComposableStudioConstants.chartWorkflowSpark,
             ComposableStudioConstants.chartFocusLine,
             ComposableStudioConstants.chartHabitBars,
             ComposableStudioConstants.chartBudgetProgress:
            return "SERIES=\(current.useAlternateChartDataset ? "B (OPTIMIZED)" : "A (BASELINE)") · FINITE_OK"
        default:
            return "VERIFIED · 0 B CLOUD"
        }
    }
}

public final class ComposableComponentViewModel: ObservableObject {
    @Published public private(set) var state: ComposableStudioState

    public init(initialState: ComposableStudioState = ComposableStudioState()) {
        self.state = initialState
    }

    public var palette: ComposableStudioPalette { state.palette }

    public func toggleEditionMode() { state.toggleEditionMode() }
    public func selectTab(_ tab: ComposableStudioTab) { state.selectTab(tab) }
    public func undo() { state.undo() }
    public func exerciseComponent(_ componentId: String) { state.exerciseComponent(componentId) }
    public func toggleChartDataset() { state.toggleChartDataset() }
    public func applyComposerPreset(_ ids: [String]) { state.applyComposerPreset(ids) }
    public func executeComposedChain() { state.executeComposedChain() }
    @discardableResult
    public func addCustomPortEdge(from sourceId: String, to targetId: String) -> CompositionValidationResult {
        state.addCustomPortEdge(from: sourceId, to: targetId)
    }
    public func removeCustomPortEdge(at index: Int) { state.removeCustomPortEdge(at: index) }
    public func removeCustomPortEdge(id edgeId: String) { state.removeCustomPortEdge(id: edgeId) }
    public func clearComposerGraph() { state.clearComposerGraph() }
    public func compileCartridge(title: String = "Forged Sovereign Micro-App") throws -> ComposedSwAppCartridge {
        try state.compileCartridge(title: title)
    }
    @discardableResult
    public func forgeAndPersistCartridge(
        title: String = "Forged Sovereign Micro-App",
        vault: SelfwareAppForgeVault = SelfwareAppForgeVault()
    ) throws -> (cartridge: ComposedSwAppCartridge, savedURL: URL) {
        try state.forgeAndPersistCartridge(title: title, vault: vault)
    }
    public func applyCartridge(_ cartridge: ComposedSwAppCartridge) {
        state.applyCartridge(cartridge)
    }
}

// ============================================================================
// MARK: - 6. Plate Geometry Preference Hooks & Custom Responsive SwiftUI Layouts
// ============================================================================

public struct ComposablePlateFrameRect: Equatable, Sendable {
    public let id: String
    public let frame: CGRect

    public init(id: String, frame: CGRect) {
        self.id = id
        self.frame = frame
    }
}

public struct ComposablePlateFramesKey: PreferenceKey {
    public static let defaultValue: [ComposablePlateFrameRect] = []
    public static func reduce(value: inout [ComposablePlateFrameRect], nextValue: () -> [ComposablePlateFrameRect]) {
        value.append(contentsOf: nextValue())
    }
}

private extension View {
    func reportComposablePlateFrame(id: String) -> some View {
        background(
            GeometryReader { geo in
                Color.clear.preference(
                    key: ComposablePlateFramesKey.self,
                    value: [
                        ComposablePlateFrameRect(
                            id: id,
                            frame: geo.frame(in: .named("selfware_hig_audit_root"))
                        )
                    ]
                )
            }
        )
    }
}

private struct ComposableUniformGridLayout: Layout {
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
        if let w = proposal.width, w.isFinite, w > 0 { return w }
        return 343
    }
}

private struct ComposableFolioSpreadLayout: Layout {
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
        var totalHeight: CGFloat = 0
        var idx = 0
        while idx < subviews.count {
            if idx + 1 < subviews.count {
                let leftH = subviews[idx].sizeThatFits(ProposedViewSize(width: colWidth, height: nil)).height
                let rightH = subviews[idx + 1].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil)).height
                totalHeight += max(leftH, rightH)
                if idx + 2 < subviews.count { totalHeight += spacing }
                idx += 2
            } else {
                totalHeight += subviews[idx].sizeThatFits(ProposedViewSize(width: totalWidth, height: nil)).height
                idx += 1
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
        var y = bounds.minY
        var idx = 0
        while idx < subviews.count {
            if idx + 1 < subviews.count {
                let leftM = subviews[idx].sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
                let rightM = subviews[idx + 1].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))
                let rowH = max(leftM.height, rightM.height)
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: colWidth, height: leftM.height)
                )
                subviews[idx + 1].place(
                    at: CGPoint(x: bounds.minX + colWidth + spacing, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: rightWidth, height: rightM.height)
                )
                y += rowH + spacing
                idx += 2
            } else {
                let m = subviews[idx].sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: m.height)
                )
                y += m.height + spacing
                idx += 1
            }
        }
    }

    private func resolvedWidth(_ proposal: ProposedViewSize) -> CGFloat {
        if let w = proposal.width, w.isFinite, w > 0 { return w }
        return 375
    }
}

// ============================================================================
// MARK: - 7. Sharp-Edged Double-Intaglio SwiftUI Primitives & General Charts Canvas
// ============================================================================

private struct ComposableDoubleIntaglioPlateCard<Content: View>: View {
    let palette: ComposableStudioPalette
    let padding: CGFloat
    private let content: Content

    init(
        palette: ComposableStudioPalette,
        padding: CGFloat = 14,
        @ViewBuilder content: () -> Content
    ) {
        self.palette = palette
        self.padding = padding
        self.content = content()
    }

    var body: some View {
        let shadowOffset = CGFloat(ComposableStudioConstants.letterpressShadowOffsetPt)
        let borderW = CGFloat(ComposableStudioConstants.frameBorderWidthPt)

        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background(
                ZStack {
                    Rectangle()
                        .fill(palette.shadowColor)
                        .offset(x: shadowOffset, y: shadowOffset)
                    Rectangle()
                        .fill(palette.plateColor)
                    ComposableDoubleIntaglioBorderCanvas(palette: palette)
                }
            )
            .overlay(
                Rectangle()
                    .strokeBorder(palette.frameColor, lineWidth: borderW)
            )
            .padding(.trailing, shadowOffset)
            .padding(.bottom, shadowOffset)
    }
}

private struct ComposableDoubleIntaglioBorderCanvas: View {
    let palette: ComposableStudioPalette

    var body: some View {
        Canvas { context, size in
            let innerInset: CGFloat = 3.0
            if size.width > innerInset * 4, size.height > innerInset * 4 {
                let innerRect = CGRect(
                    x: innerInset,
                    y: innerInset,
                    width: size.width - innerInset * 2,
                    height: size.height - innerInset * 2
                )
                context.stroke(
                    Path(innerRect),
                    with: .color(palette.frameColor.opacity(0.45)),
                    lineWidth: 1.0
                )
            }

            let tickInset: CGFloat = 5.0
            let arm: CGFloat = 6.0
            guard size.width > arm * 3, size.height > arm * 3 else { return }

            var ticks = Path()
            ticks.move(to: CGPoint(x: tickInset, y: tickInset + arm))
            ticks.addLine(to: CGPoint(x: tickInset, y: tickInset))
            ticks.addLine(to: CGPoint(x: tickInset + arm, y: tickInset))

            ticks.move(to: CGPoint(x: size.width - tickInset - arm, y: tickInset))
            ticks.addLine(to: CGPoint(x: size.width - tickInset, y: tickInset))
            ticks.addLine(to: CGPoint(x: size.width - tickInset, y: tickInset + arm))

            ticks.move(to: CGPoint(x: tickInset, y: size.height - tickInset - arm))
            ticks.addLine(to: CGPoint(x: tickInset, y: size.height - tickInset))
            ticks.addLine(to: CGPoint(x: tickInset + arm, y: size.height - tickInset))

            ticks.move(to: CGPoint(x: size.width - tickInset - arm, y: size.height - tickInset))
            ticks.addLine(to: CGPoint(x: size.width - tickInset, y: size.height - tickInset))
            ticks.addLine(to: CGPoint(x: size.width - tickInset, y: size.height - tickInset - arm))

            context.stroke(ticks, with: .color(palette.accentColor), lineWidth: 1.0)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

private struct ComposableSharpStampButton: View {
    let label: String
    let sfSymbol: String?
    let palette: ComposableStudioPalette
    let isSelected: Bool
    let isEnabled: Bool
    let identifier: String
    let accessibilityText: String
    let reportHigAuditTarget: Bool
    let action: () -> Void

    init(
        label: String,
        sfSymbol: String? = nil,
        palette: ComposableStudioPalette,
        isSelected: Bool,
        isEnabled: Bool = true,
        identifier: String,
        accessibilityText: String,
        reportHigAuditTarget: Bool = true,
        action: @escaping () -> Void
    ) {
        self.label = label
        self.sfSymbol = sfSymbol
        self.palette = palette
        self.isSelected = isSelected
        self.isEnabled = isEnabled
        self.identifier = identifier
        self.accessibilityText = accessibilityText
        self.reportHigAuditTarget = reportHigAuditTarget
        self.action = action
    }

    var body: some View {
        let radius = CGFloat(ComposableStudioConstants.stampCornerRadiusPt)
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let bgColor: Color = !isEnabled
            ? palette.wellColor
            : (isSelected ? palette.accentColor : palette.plateColor)
        let fgColor: Color = !isEnabled
            ? palette.secondaryInkColor
            : (isSelected ? palette.onAccentStampColor : palette.bodyInkColor)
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
                    shape.fill(palette.shadowColor).offset(x: 2, y: 2)
                    shape.fill(bgColor)
                }
            )
            .overlay(
                shape.strokeBorder(palette.frameColor, lineWidth: borderW)
            )
            .padding(.trailing, 2)
            .padding(.bottom, 2)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!isEnabled)
        .modifier(ComposableOptionalHigReportModifier(enabled: reportHigAuditTarget, id: identifier))
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(accessibilityText)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }
}

private struct ComposableOptionalHigReportModifier: ViewModifier {
    let enabled: Bool
    let id: String

    func body(content: Content) -> some View {
        if enabled {
            content.reportHigTouchTarget(id: id)
        } else {
            content
        }
    }
}

private struct ComposableStampBadge: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let text: String
    let palette: ComposableStudioPalette
    var isAccent: Bool = false

    var body: some View {
        let shape = RoundedRectangle(
            cornerRadius: CGFloat(ComposableStudioConstants.stampCornerRadiusPt),
            style: .continuous
        )
        let bg = isAccent ? palette.accentColor : palette.wellColor
        let fg = isAccent ? palette.onAccentStampColor : palette.bodyInkColor
        let isolated = SelfwareBiDi.isolateTechnicalTokens(in: text)

        Group {
            if dynamicTypeSize.isAccessibilitySize {
                Text(isolated)
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(fg)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                ViewThatFits(in: .horizontal) {
                    Text(isolated)
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(fg)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                    Text(isolated)
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(fg)
                        .lineLimit(1)
                        .minimumScaleFactor(0.76)
                }
            }
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 3)
        .background(shape.fill(bg))
        .overlay(shape.strokeBorder(palette.frameColor, lineWidth: 1))
    }
}

private struct ComposableChartCanvas: View {
    let spec: ChartPrimitiveSpec
    let useAlternate: Bool
    let isTablet: Bool
    let palette: ComposableStudioPalette

    var body: some View {
        let maxTicks = isTablet ? ComposableStudioConstants.maxTabletChartTicks : ComposableStudioConstants.maxPhoneChartTicks
        let points = spec.sanitizedValues(useAlternate: useAlternate, maxTicks: maxTicks)
        let range = max(1.0, spec.maxBound - spec.minBound)

        VStack(alignment: .leading, spacing: 6) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    Text("\(spec.kind.displayLabel.uppercased()) (\(spec.unitLabel))")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.bodyInkColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                    Spacer(minLength: 4)
                    Text("TICKS=\(points.count)/\(maxTicks) · FINITE")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.verifiedInkColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(spec.kind.displayLabel.uppercased()) (\(spec.unitLabel))")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.bodyInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("TICKS=\(points.count)/\(maxTicks) · FINITE")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Canvas { context, size in
                let w = size.width
                let h = size.height
                let gridColor = palette.frameColor.opacity(0.25)

                var gridPath = Path()
                gridPath.move(to: CGPoint(x: 0, y: h * 0.5))
                gridPath.addLine(to: CGPoint(x: w, y: h * 0.5))
                gridPath.move(to: CGPoint(x: 0, y: h - 1))
                gridPath.addLine(to: CGPoint(x: w, y: h - 1))
                context.stroke(gridPath, with: .color(gridColor), lineWidth: 1.0)

                guard !points.isEmpty else { return }

                switch spec.kind {
                case .metricSparkline, .lineSeries:
                    var linePath = Path()
                    let stepX = points.count > 1 ? w / CGFloat(points.count - 1) : w
                    for (idx, pt) in points.enumerated() {
                        let norm = min(1.0, max(0.0, (pt.value - spec.minBound) / range))
                        let x = CGFloat(idx) * stepX
                        let y = h - 6 - CGFloat(norm) * (h - 12)
                        if idx == 0 { linePath.move(to: CGPoint(x: x, y: y)) }
                        else { linePath.addLine(to: CGPoint(x: x, y: y)) }
                        let dotRect = CGRect(x: x - 3, y: y - 3, width: 6, height: 6)
                        context.fill(Path(dotRect), with: .color(palette.chartBarColor))
                    }
                    context.stroke(linePath, with: .color(palette.chartLineColor), lineWidth: 2.5)

                case .barSeries:
                    let slotW = w / CGFloat(points.count)
                    let barW = max(8.0, slotW * 0.58)
                    for (idx, pt) in points.enumerated() {
                        let norm = min(1.0, max(0.05, (pt.value - spec.minBound) / range))
                        let barH = CGFloat(norm) * (h - 8)
                        let left = CGFloat(idx) * slotW + (slotW - barW) * 0.5
                        let rect = CGRect(x: left, y: h - barH, width: barW, height: barH)
                        context.fill(
                            Path(rect),
                            with: .color(idx % 2 == 0 ? palette.chartBarColor : palette.chartLineColor)
                        )
                    }

                case .stackedProgress:
                    let total = max(1.0, points.reduce(0.0) { $0 + $1.value })
                    var curX: CGFloat = 0
                    let barH: CGFloat = 26
                    let topY = (h - barH) * 0.5
                    let colors = [
                        palette.chartBarColor,
                        palette.chartLineColor,
                        palette.chartSecondaryColor,
                        palette.verifiedInkColor,
                    ]
                    for (idx, pt) in points.enumerated() {
                        let segW = max(4.0, CGFloat(pt.value / total) * w)
                        let rect = CGRect(x: curX, y: topY, width: segW, height: barH)
                        context.fill(Path(rect), with: .color(colors[idx % colors.count]))
                        curX += segW
                    }
                }
            }
            .frame(height: 74)

            HStack(spacing: 4) {
                ForEach(Array(points.enumerated()), id: \.offset) { idx, pt in
                    Text("\(pt.label):\(Int(pt.value))")
                        .font(.caption2.monospaced())
                        .foregroundStyle(palette.secondaryInkColor)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                    if idx + 1 < points.count {
                        Spacer(minLength: 2)
                    }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.wellColor)
        .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))
    }
}

private struct ComposableOptionalColorSchemeModifier: ViewModifier {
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

/// Reusable accessible launcher card (`open_composable_component_studio`) for `SelfwareSubstrateApp.swift`.
public struct ComposableComponentLauncherCard: View {
    public let identifier: String
    public let action: () -> Void

    public init(
        identifier: String = ComposableStudioConstants.openComposableStudio,
        action: @escaping () -> Void
    ) {
        self.identifier = identifier
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: "square.grid.2x2.fill")
                    .font(.title3)
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Composable Component Studio (16 Modules)")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("Workflows · Reminders · Productivity · General Charts · 0 B Cloud")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                HonestStatusBadge("16\u{00A0}COMPS", level: .verified)
            }
            .padding(12)
            .frame(maxWidth: .infinity, minHeight: 46, alignment: .leading)
            .background(SelfwarePalette.panel.opacity(0.95))
            .overlay(
                RoundedRectangle(cornerRadius: 2, style: .continuous)
                    .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 2, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: identifier)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel("Open Composable Component Studio across Workflows, Reminders, Productivity, and General Charts")
    }
}

// ============================================================================
// MARK: - 8. Full-Screen Native SwiftUI Studio (`ComposableComponentStudioSheet`)
// ============================================================================

public typealias ComposableComponentStudioView = ComposableComponentStudioSheet

public struct ComposableComponentStudioSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    @State private var state: ComposableStudioState
    @State private var savedCartridges: [ComposedSwAppCartridge]
    @State private var exportedJsonURL: URL?
    @State private var exportedSwZipURL: URL?
    @State private var isCartridgeImporterPresented: Bool = false

    private let scrollable: Bool
    private let syncColorScheme: Bool
    private let forgeVault: SelfwareAppForgeVault
    private let persistVaultOnLaunch: Bool
    private let onModeChanged: ((KaleidoEditionMode) -> Void)?
    private let onClose: (() -> Void)?

    public init(
        initialMode: KaleidoEditionMode = .archivalDay,
        initialTab: ComposableStudioTab = .workflows,
        scrollable: Bool = true,
        syncColorScheme: Bool = true,
        forgeVault: SelfwareAppForgeVault? = nil,
        autoRestoreVaultOnLaunch: Bool? = nil,
        onModeChanged: ((KaleidoEditionMode) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        let resolvedVault = forgeVault ?? SelfwareAppForgeVault()
        let shouldRestore = autoRestoreVaultOnLaunch ?? scrollable
        var baseSnapshot = ComposableStudioSnapshot(
            editionMode: initialMode,
            selectedTab: initialTab
        )
        var initialSaved: [ComposedSwAppCartridge] = []
        var initialJsonURL: URL?
        var initialZipURL: URL?

        if shouldRestore {
            initialSaved = (try? resolvedVault.listSavedCartridges()) ?? []
            if let lastActive = try? resolvedVault.loadLastActiveCartridge() {
                baseSnapshot.composerChainIds = lastActive.componentIds
                baseSnapshot.customEdges = lastActive.edges.isEmpty
                    ? ComposablePortEdge.edges(fromChain: lastActive.componentIds)
                    : lastActive.edges
                baseSnapshot.lastForgedCartridgeId = lastActive.cartridgeId
                baseSnapshot.lastForgedCartridgeSha256 = lastActive.contentSha256
                baseSnapshot.forgeStatusMessage = "RESTORED \(lastActive.cartridgeId) · SHA256=\(lastActive.shortSha256)"
                initialJsonURL = try? resolvedVault.exportCartridgeJson(lastActive)
                initialZipURL = try? resolvedVault.exportCartridgeSwZip(lastActive)
            }
        }

        self._state = State(initialValue: ComposableStudioState(current: baseSnapshot))
        self._savedCartridges = State(initialValue: initialSaved)
        self._exportedJsonURL = State(initialValue: initialJsonURL)
        self._exportedSwZipURL = State(initialValue: initialZipURL)
        self.scrollable = scrollable
        self.syncColorScheme = syncColorScheme
        self.forgeVault = resolvedVault
        self.persistVaultOnLaunch = shouldRestore
        self.onModeChanged = onModeChanged
        self.onClose = onClose
    }

    private var palette: ComposableStudioPalette { state.palette }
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
                .accessibilityIdentifier(ComposableStudioConstants.compStudioScrollView)
            } else {
                folioBodyContent
                    .accessibilityIdentifier(ComposableStudioConstants.compStudioScrollView)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(palette.canvasColor.ignoresSafeArea())
        .modifier(
            ComposableOptionalColorSchemeModifier(
                enabled: syncColorScheme,
                prefersDarkStatusBarIcons: palette.prefersDarkStatusBarIcons
            )
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(ComposableStudioConstants.compStudioSheet)
        .fileImporter(
            isPresented: $isCartridgeImporterPresented,
            allowedContentTypes: [.json, .zip, .data],
            allowsMultipleSelection: false
        ) { result in
            handleCartridgeImportResult(result)
        }
    }

    private var mastheadTitleBlock: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(SelfwareBiDi.isolateTechnicalTokens(
                in: "COMPOSABLE PIPELINE · \(state.current.exercisedComponentIds.sizeLabel(of: 16)) VERIFIED · 0 B CLOUD"
            ))
            .font(.caption2.monospaced().weight(.bold))
            .foregroundStyle(palette.verifiedInkColor)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier(ComposableStudioConstants.compStudioEgressBadge)

            Text("Composable Component Studio")
                .font(.system(.headline, design: .serif).weight(.bold))
                .foregroundStyle(palette.bodyInkColor)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)

            Text(SelfwareBiDi.isolateTechnicalTokens(
                in: "\(state.editionMode.shortLabel) (\(palette.canvasHex)) · \(palette.contrastBadgeLabel)"
            ))
            .font(.caption.monospaced())
            .foregroundStyle(palette.secondaryInkColor)
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var mastheadHeader: some View {
        let stampShape = RoundedRectangle(
            cornerRadius: CGFloat(ComposableStudioConstants.stampCornerRadiusPt),
            style: .continuous
        )

        return VStack(spacing: 0) {
            Group {
                if isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 8) {
                        mastheadTitleBlock
                            .frame(maxWidth: .infinity, alignment: .leading)
                        mastheadActionButtons(stampShape: stampShape, compactLabels: true)
                    }
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .center, spacing: 10) {
                            mastheadTitleBlock
                                .frame(minWidth: 230, maxWidth: .infinity, alignment: .leading)
                            mastheadActionButtons(stampShape: stampShape, compactLabels: false)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        VStack(alignment: .leading, spacing: 8) {
                            mastheadTitleBlock
                                .frame(maxWidth: .infinity, alignment: .leading)
                            mastheadActionButtons(stampShape: stampShape, compactLabels: false)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        VStack(alignment: .leading, spacing: 8) {
                            mastheadTitleBlock
                                .frame(maxWidth: .infinity, alignment: .leading)
                            mastheadActionButtons(stampShape: stampShape, compactLabels: true)
                        }
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.plateColor)

            Rectangle().fill(palette.frameColor).frame(height: 1)
            Rectangle().fill(palette.canvasColor).frame(height: 2)
            Rectangle().fill(palette.frameColor).frame(height: 1)
        }
    }

    @ViewBuilder
    private func mastheadActionButtons(
        stampShape: RoundedRectangle,
        compactLabels: Bool
    ) -> some View {
        HStack(spacing: 6) {
            Button {
                state.undo()
            } label: {
                Image(systemName: "arrow.uturn.backward")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(state.canUndo ? palette.bodyInkColor : palette.secondaryInkColor)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 8)
                    .frame(minWidth: 46, minHeight: 46)
                    .background(
                        ZStack {
                            stampShape.fill(palette.shadowColor).offset(x: 2, y: 2)
                            stampShape.fill(palette.wellColor)
                        }
                    )
                    .overlay(stampShape.strokeBorder(palette.frameColor, lineWidth: 1))
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!state.canUndo)
            .reportHigTouchTarget(id: ComposableStudioConstants.compBtnUndo)
            .accessibilityIdentifier(ComposableStudioConstants.compBtnUndo)
            .accessibilityLabel("Undo last composable studio action")

            Button {
                state.toggleEditionMode()
                onModeChanged?(state.editionMode)
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: state.editionMode.isNight ? "sun.max.fill" : "moon.stars.fill")
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                    if !compactLabels {
                        Text(state.editionMode.isNight ? "DAY" : "NIGHT")
                            .font(.caption2.monospaced().weight(.bold))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                }
                .fixedSize(horizontal: true, vertical: false)
                .foregroundStyle(palette.onAccentStampColor)
                .padding(.horizontal, 9)
                .padding(.vertical, 8)
                .frame(minWidth: 46, minHeight: 46)
                .background(
                    ZStack {
                        stampShape.fill(palette.shadowColor).offset(x: 2, y: 2)
                        stampShape.fill(palette.accentColor)
                    }
                )
                .overlay(stampShape.strokeBorder(palette.frameColor, lineWidth: 1))
                .padding(.trailing, 2)
                .padding(.bottom, 2)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: ComposableStudioConstants.compStudioDayNightToggle)
            .accessibilityIdentifier(ComposableStudioConstants.compStudioDayNightToggle)
            .accessibilityLabel("Toggle Kaleido Archival Day and Nocturne Intaglio Night edition")

            Button {
                if let onClose { onClose() } else { dismiss() }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                    if !compactLabels {
                        Text("CLOSE")
                            .font(.caption2.monospaced().weight(.bold))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                }
                .fixedSize(horizontal: true, vertical: false)
                .foregroundStyle(palette.bodyInkColor)
                .padding(.horizontal, 9)
                .padding(.vertical, 8)
                .frame(minWidth: 46, minHeight: 46)
                .background(
                    ZStack {
                        stampShape.fill(palette.shadowColor).offset(x: 2, y: 2)
                        stampShape.fill(palette.wellColor)
                    }
                )
                .overlay(stampShape.strokeBorder(palette.frameColor, lineWidth: 1))
                .padding(.trailing, 2)
                .padding(.bottom, 2)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: ComposableStudioConstants.compStudioCloseBtn)
            .accessibilityIdentifier(ComposableStudioConstants.compStudioCloseBtn)
            .accessibilityLabel("Close Composable Component Studio")
        }
    }

    private var folioBodyContent: some View {
        VStack(alignment: .leading, spacing: 14) {
            fiveTabNavigationPlate

            switch state.selectedTab {
            case .workflows:
                domainSpreadContent(.workflows)
            case .reminders:
                domainSpreadContent(.reminders)
            case .productivity:
                domainSpreadContent(.productivity)
            case .charts:
                VStack(alignment: .leading, spacing: 12) {
                    ComposableSharpStampButton(
                        label: state.current.useAlternateChartDataset
                            ? "Dataset: B (Optimized) · Switch to A"
                            : "Dataset: A (Baseline) · Switch to B",
                        sfSymbol: "arrow.triangle.2.circlepath",
                        palette: palette,
                        isSelected: state.current.useAlternateChartDataset,
                        identifier: ComposableStudioConstants.compBtnChartDatasetToggle,
                        accessibilityText: "Switch active chart dataset between Baseline and Optimized"
                    ) {
                        state.toggleChartDataset()
                    }
                    domainSpreadContent(.generalCharts)
                }
            case .composer:
                ComposableFolioSpreadLayout(
                    isRegularHorizontalClass: resolvedRegularSizeClass,
                    isAccessibilityType: isAccessibilitySize,
                    spacing: 12
                ) {
                    composerWorkbenchCard
                    composerLivePreviewCard
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var fiveTabNavigationPlate: some View {
        let primaryTabs = Array(ComposableStudioTab.allCases.prefix(4))
        let composerTab = ComposableStudioTab.composer
        return ComposableDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        Text("FOLIO REGISTER · 5 INTERACTIVE WORKBENCHES")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.bodyInkColor)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 4)
                        Text("0 B EGRESS · UNDO=\(state.undoStack.count)")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(palette.verifiedInkColor)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text("FOLIO REGISTER · 5 INTERACTIVE WORKBENCHES")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(palette.bodyInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                        Text("0 B EGRESS · UNDO=\(state.undoStack.count)")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(palette.verifiedInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                ComposableUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 8) {
                    ForEach(primaryTabs) { tab in
                        ComposableSharpStampButton(
                            label: "\(tab.romanNumeral). \(tab.shortLabel)",
                            palette: palette,
                            isSelected: state.selectedTab == tab,
                            identifier: tab.controlTag,
                            accessibilityText: "Open \(tab.fullTitle)"
                        ) {
                            state.selectTab(tab)
                        }
                    }
                }

                ComposableSharpStampButton(
                    label: "\(composerTab.romanNumeral). \(composerTab.shortLabel) (Multi-Domain DAG)",
                    palette: palette,
                    isSelected: state.selectedTab == composerTab,
                    identifier: composerTab.controlTag,
                    accessibilityText: "Open \(composerTab.fullTitle)"
                ) {
                    state.selectTab(composerTab)
                }
            }
        }
    }

    private func domainSpreadContent(_ domain: ComposableDomain) -> some View {
        let specs = ComposableComponentSpec.byDomain(domain)
        return ComposableFolioSpreadLayout(
            isRegularHorizontalClass: resolvedRegularSizeClass,
            isAccessibilityType: isAccessibilitySize,
            spacing: 12
        ) {
            ForEach(specs) { spec in
                componentCard(spec)
            }
        }
    }

    private func componentCard(_ spec: ComposableComponentSpec) -> some View {
        let isExercised = state.current.exercisedComponentIds.contains(spec.componentId)
        let isTabletLayout = resolvedRegularSizeClass == true && !isAccessibilitySize
        let statusLabel = isExercised ? "VERIFIED · 0 B" : "READY · 0 B"
        let statusColor = isExercised ? palette.verifiedInkColor : palette.secondaryInkColor

        return ComposableDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 8) {
                Group {
                    if isAccessibilitySize {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(spec.componentId.uppercased())
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(palette.verifiedInkColor)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(statusLabel)
                                .font(.caption2.monospaced().weight(.bold))
                                .foregroundStyle(statusColor)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    } else {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 6) {
                                Text(spec.componentId.uppercased())
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(palette.verifiedInkColor)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: false)
                                Spacer(minLength: 6)
                                Text(statusLabel)
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(statusColor)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: false)
                            }
                            VStack(alignment: .leading, spacing: 3) {
                                Text(spec.componentId.uppercased())
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(palette.verifiedInkColor)
                                    .lineLimit(1)
                                    .minimumScaleFactor(0.82)
                                Text(statusLabel)
                                    .font(.caption2.monospaced().weight(.bold))
                                    .foregroundStyle(statusColor)
                                    .lineLimit(1)
                            }
                        }
                    }
                }

                Text(spec.title)
                    .font(.system(.callout, design: .serif).weight(.bold))
                    .foregroundStyle(palette.bodyInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)

                Text(spec.subtitle)
                    .font(.caption)
                    .foregroundStyle(palette.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    ComposableStampBadge(text: spec.portSignature, palette: palette)
                    if spec.requiresHumanSignoff {
                        ComposableStampBadge(text: "SWPOH1 L3", palette: palette, isAccent: true)
                    }
                }

                if let chartSpec = spec.chartSpec {
                    ComposableChartCanvas(
                        spec: chartSpec,
                        useAlternate: state.current.useAlternateChartDataset,
                        isTablet: isTabletLayout,
                        palette: palette
                    )
                }

                Text(SelfwareBiDi.isolateTechnicalTokens(
                    in: state.statusSummary(for: spec.componentId)
                ))
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(palette.bodyInkColor)
                .fixedSize(horizontal: false, vertical: true)
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.wellColor)
                .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))

                ComposableSharpStampButton(
                    label: spec.actionLabel,
                    sfSymbol: spec.requiresHumanSignoff ? "lock.fill" : "checkmark.circle.fill",
                    palette: palette,
                    isSelected: isExercised,
                    identifier: spec.actionTag,
                    accessibilityText: "\(spec.actionLabel) for \(spec.title)"
                ) {
                    state.exerciseComponent(spec.componentId)
                }
            }
        }
        .reportComposablePlateFrame(id: spec.cardTag)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(spec.cardTag)
    }

    private var composerWorkbenchCard: some View {
        let activeChain = state.current.composerChainIds
        return ComposableDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                Text("V-A. MULTI-DOMAIN PORT CHAIN WORKBENCH")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(palette.verifiedInkColor)
                    .accessibilityAddTraits(.isHeader)

                ComposableSharpStampButton(
                    label: "Cross-Domain 4-Step (WF -> REM -> PROD -> CHART)",
                    palette: palette,
                    isSelected: activeChain == ComposableChainValidator.crossDomainCanonicalPreset,
                    identifier: ComposableStudioConstants.compBtnPresetCrossDomain,
                    accessibilityText: "Select Cross-Domain 4-Step Chain"
                ) {
                    state.applyComposerPreset(ComposableChainValidator.crossDomainCanonicalPreset)
                }

                ComposableSharpStampButton(
                    label: "Budget -> Stacked Allocation Chart",
                    palette: palette,
                    isSelected: activeChain == ComposableChainValidator.budgetToChartPreset,
                    identifier: ComposableStudioConstants.compBtnPresetBudgetChart,
                    accessibilityText: "Select Budget to Chart Chain"
                ) {
                    state.applyComposerPreset(ComposableChainValidator.budgetToChartPreset)
                }

                ComposableSharpStampButton(
                    label: "Airlock -> swpoh1 -> Snapshot Commit",
                    palette: palette,
                    isSelected: activeChain == ComposableChainValidator.workflowAirlockPreset,
                    identifier: ComposableStudioConstants.compBtnPresetWorkflowAirlock,
                    accessibilityText: "Select Airlock to Snapshot Commit Chain"
                ) {
                    state.applyComposerPreset(ComposableChainValidator.workflowAirlockPreset)
                }

                ComposableSharpStampButton(
                    label: "Probe Port Mismatch (Fail-Closed)",
                    palette: palette,
                    isSelected: activeChain == ComposableChainValidator.invalidPortMismatchProbe,
                    identifier: ComposableStudioConstants.compBtnPresetMismatchProbe,
                    accessibilityText: "Probe fail-closed port mismatch rejection"
                ) {
                    state.applyComposerPreset(ComposableChainValidator.invalidPortMismatchProbe)
                }

                ComposableSharpStampButton(
                    label: "Execute Composed Micro-App (0 B Cloud)",
                    sfSymbol: "checkmark.shield.fill",
                    palette: palette,
                    isSelected: state.current.composedRunsCount > 0 && state.composerValidation.isValid,
                    isEnabled: state.composerValidation.isValid,
                    identifier: ComposableStudioConstants.compBtnComposeRun,
                    accessibilityText: "Execute composed multi-domain micro-app locally"
                ) {
                    state.executeComposedChain()
                }

                Rectangle().fill(palette.frameColor.opacity(0.35)).frame(height: 1)

                customPortEdgeBuilderSection
            }
        }
        .reportComposablePlateFrame(id: ComposableStudioConstants.compComposerWorkbenchCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(ComposableStudioConstants.compComposerWorkbenchCard)
    }

    private var customPortEdgeBuilderSection: some View {
        let srcSpec = ComposableComponentSpec.find(state.current.draftEdgeSourceId)
        let dstSpec = ComposableComponentSpec.find(state.current.draftEdgeTargetId)
        let portsMatch = (srcSpec != nil && dstSpec != nil && srcSpec?.outPort == dstSpec?.inPort)
        let srcSummary = srcSpec.map { "\($0.componentId.uppercased()) (OUT: \($0.outPort.shortLabel))" } ?? state.current.draftEdgeSourceId
        let dstSummary = dstSpec.map { "\($0.componentId.uppercased()) (IN: \($0.inPort.shortLabel))" } ?? state.current.draftEdgeTargetId

        return VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    Text("CUSTOM PORT-TO-PORT EDGE BUILDER")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.bodyInkColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                    Spacer(minLength: 4)
                    ComposableStampBadge(
                        text: portsMatch ? "PORT MATCH" : "PORT MISMATCH",
                        palette: palette,
                        isAccent: !portsMatch
                    )
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text("CUSTOM PORT-TO-PORT EDGE BUILDER")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.bodyInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                    ComposableStampBadge(
                        text: portsMatch ? "PORT MATCH" : "PORT MISMATCH",
                        palette: palette,
                        isAccent: !portsMatch
                    )
                }
            }

            ComposableSharpStampButton(
                label: "From: \(srcSummary)",
                sfSymbol: "arrow.up.right.square",
                palette: palette,
                isSelected: false,
                identifier: ComposableAppForgeConstants.compEdgeSourceCycleBtn,
                accessibilityText: "Cycle source component and output port",
                reportHigAuditTarget: false
            ) {
                state.cycleDraftEdgeSource()
            }

            ComposableSharpStampButton(
                label: "To: \(dstSummary)",
                sfSymbol: "arrow.down.right.square",
                palette: palette,
                isSelected: portsMatch,
                identifier: ComposableAppForgeConstants.compEdgeTargetCycleBtn,
                accessibilityText: "Cycle target component and input port",
                reportHigAuditTarget: false
            ) {
                state.cycleDraftEdgeTarget()
            }

            ComposableSharpStampButton(
                label: "+ Connect Port Edge",
                sfSymbol: "link.badge.plus",
                palette: palette,
                isSelected: portsMatch,
                identifier: ComposableAppForgeConstants.compEdgeConnectBtn,
                accessibilityText: "Connect selected output port to target input port",
                reportHigAuditTarget: false
            ) {
                _ = state.addDraftPortEdge()
            }

            ComposableUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 8) {
                ComposableSharpStampButton(
                    label: "Delete Last Edge",
                    sfSymbol: "minus.square",
                    palette: palette,
                    isSelected: false,
                    isEnabled: !state.current.customEdges.isEmpty,
                    identifier: ComposableAppForgeConstants.compEdgeRemoveLastBtn,
                    accessibilityText: "Delete last port-to-port edge",
                    reportHigAuditTarget: false
                ) {
                    state.removeLastCustomPortEdge()
                }

                ComposableSharpStampButton(
                    label: "Clear Graph",
                    sfSymbol: "trash",
                    palette: palette,
                    isSelected: false,
                    isEnabled: !state.current.customEdges.isEmpty || !state.current.composerChainIds.isEmpty,
                    identifier: ComposableAppForgeConstants.compEdgeClearGraphBtn,
                    accessibilityText: "Clear all edges in composer graph",
                    reportHigAuditTarget: false
                ) {
                    state.clearComposerGraph()
                }
            }

            if !state.current.customEdges.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("ACTIVE EDGES (\(state.current.customEdges.count))")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.secondaryInkColor)

                    ForEach(Array(state.current.customEdges.enumerated()), id: \.element.id) { idx, edge in
                        HStack(spacing: 6) {
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: "\(idx + 1). \(edge.displaySummary)"))
                                .font(.caption2.monospaced())
                                .foregroundStyle(edge.isPortCompatible ? palette.bodyInkColor : palette.accentColor)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)

                            Button {
                                state.removeCustomPortEdge(at: idx)
                            } label: {
                                Image(systemName: "xmark")
                                    .font(.caption.weight(.bold))
                                    .foregroundStyle(palette.bodyInkColor)
                                    .frame(minWidth: 44, minHeight: 44)
                                    .background(palette.plateColor)
                                    .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(ComposableAppForgeConstants.edgeDeleteTag(idx))
                            .accessibilityLabel("Delete edge \(idx + 1) from \(edge.fromComponentId) to \(edge.toComponentId)")
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(palette.wellColor)
                        .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))
                    }
                }
            }
        }
    }

    private var composerLivePreviewCard: some View {
        let validation = state.composerValidation
        return ComposableDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                Text("V-B. LIVE COMPOSED MINI-APP PREVIEW")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(palette.verifiedInkColor)
                    .accessibilityAddTraits(.isHeader)

                switch validation {
                case .valid(let componentIds, let inPort, let outPort, let domainsCovered, _, _, _):
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "PORT CHAIN VALID · \(inPort.shortLabel) -> \(outPort.shortLabel) · 0 B EGRESS"
                    ))
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(palette.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        ForEach(componentIds, id: \.self) { compId in
                            ComposableStampBadge(
                                text: compId.uppercased(),
                                palette: palette
                            )
                        }
                    }

                    Text("CHAIN: \(componentIds.joined(separator: " -> "))")
                        .font(.caption2.monospaced())
                        .foregroundStyle(palette.bodyInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(palette.wellColor)
                        .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))

                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        ComposableStampBadge(text: "DOMAINS=\(domainsCovered.count)", palette: palette)
                        ComposableStampBadge(text: "RUNS=\(state.current.composedRunsCount)", palette: palette)
                        ComposableStampBadge(text: "UNDO=READY", palette: palette)
                    }

                case .blocked(let reasonCode, let message):
                    Text("BLOCKED · \(reasonCode.uppercased())")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(palette.accentColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(message)
                        .font(.caption2.monospaced())
                        .foregroundStyle(palette.bodyInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(palette.wellColor)
                        .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))
                }

                Rectangle().fill(palette.frameColor.opacity(0.35)).frame(height: 1)

                appForgeVaultSection
            }
        }
        .reportComposablePlateFrame(id: ComposableStudioConstants.compComposerPreviewCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(ComposableStudioConstants.compComposerPreviewCard)
    }

    private var appForgeVaultSection: some View {
        let stampShape = RoundedRectangle(
            cornerRadius: CGFloat(ComposableStudioConstants.stampCornerRadiusPt),
            style: .continuous
        )

        return VStack(alignment: .leading, spacing: 8) {
            Text("V-C. APP FORGE VAULT · .SWAPP.JSON & .SWZIP")
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(palette.verifiedInkColor)
                .accessibilityAddTraits(.isHeader)

            if let statusMsg = state.current.forgeStatusMessage {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: statusMsg))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(palette.bodyInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(palette.wellColor)
                    .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))
            }

            ComposableSharpStampButton(
                label: "Forge & Save Cartridge to Local Vault",
                sfSymbol: "shippingbox.and.arrow.backward.fill",
                palette: palette,
                isSelected: state.current.lastForgedCartridgeId != nil && state.composerValidation.isValid,
                isEnabled: state.composerValidation.isValid,
                identifier: ComposableAppForgeConstants.compForgeSaveBtn,
                accessibilityText: "Compile deterministic cartridge and persist to Application Support SelfwareAppForge",
                reportHigAuditTarget: false
            ) {
                forgeAndStageExports()
            }

            if let jsonURL = exportedJsonURL {
                ShareLink(
                    item: jsonURL,
                    subject: Text("Selfware Forged Cartridge (.swapp.json)"),
                    message: Text("Deterministic SHA-256 verified .swapp.json cartridge (0 B cloud egress).")
                ) {
                    HStack(spacing: 6) {
                        Image(systemName: "square.and.arrow.up")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Share .swapp.json")
                            .font(.system(.callout, design: .serif).weight(.bold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(palette.bodyInkColor)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, minHeight: 46)
                    .background(
                        ZStack {
                            stampShape.fill(palette.shadowColor).offset(x: 2, y: 2)
                            stampShape.fill(palette.plateColor)
                        }
                    )
                    .overlay(stampShape.strokeBorder(palette.frameColor, lineWidth: 1))
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(ComposableAppForgeConstants.compForgeExportJsonLink)
            }

            if let zipURL = exportedSwZipURL {
                ShareLink(
                    item: zipURL,
                    subject: Text("Selfware Forged Bundle (.swzip)"),
                    message: Text("Deterministic SHA-256 verified .swzip archive (0 B cloud egress).")
                ) {
                    HStack(spacing: 6) {
                        Image(systemName: "doc.zipper")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Share .swzip Bundle")
                            .font(.system(.callout, design: .serif).weight(.bold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(palette.onAccentStampColor)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, minHeight: 46)
                    .background(
                        ZStack {
                            stampShape.fill(palette.shadowColor).offset(x: 2, y: 2)
                            stampShape.fill(palette.accentColor)
                        }
                    )
                    .overlay(stampShape.strokeBorder(palette.frameColor, lineWidth: 1))
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(ComposableAppForgeConstants.compForgeExportSwzipLink)
            }

            ComposableSharpStampButton(
                label: "Import .swapp.json / .swzip",
                sfSymbol: "square.and.arrow.down",
                palette: palette,
                isSelected: false,
                identifier: ComposableAppForgeConstants.compForgeImportBtn,
                accessibilityText: "Import forged .swapp.json or .swzip cartridge file",
                reportHigAuditTarget: false
            ) {
                isCartridgeImporterPresented = true
            }

            if !savedCartridges.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("SAVED VAULT CARTRIDGES (\(savedCartridges.count)) · SURVIVES RELAUNCH")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(palette.secondaryInkColor)

                    ForEach(savedCartridges) { item in
                        HStack(spacing: 6) {
                            Button {
                                state.applyCartridge(item)
                                exportedJsonURL = try? forgeVault.exportCartridgeJson(item)
                                exportedSwZipURL = try? forgeVault.exportCartridgeSwZip(item)
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(item.title)
                                        .font(.caption.weight(.bold))
                                        .foregroundStyle(palette.bodyInkColor)
                                        .fixedSize(horizontal: false, vertical: true)
                                    Text(SelfwareBiDi.isolateTechnicalTokens(
                                        in: "\(item.componentIds.count) NODES · SHA256=\(item.shortSha256)"
                                    ))
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(palette.verifiedInkColor)
                                    .fixedSize(horizontal: false, vertical: true)
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 6)
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(ComposableAppForgeConstants.vaultLoadTag(item.cartridgeId))
                            .accessibilityLabel("Load forged cartridge \(item.title)")

                            Button {
                                try? forgeVault.deleteCartridge(id: item.cartridgeId)
                                refreshSavedVaultList()
                            } label: {
                                Image(systemName: "trash")
                                    .font(.caption.weight(.bold))
                                    .foregroundStyle(palette.bodyInkColor)
                                    .frame(minWidth: 44, minHeight: 44)
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(ComposableAppForgeConstants.vaultDeleteTag(item.cartridgeId))
                            .accessibilityLabel("Delete saved cartridge \(item.title)")
                        }
                        .background(palette.wellColor)
                        .overlay(Rectangle().strokeBorder(palette.frameColor, lineWidth: 1))
                    }
                }
                .accessibilityIdentifier(ComposableAppForgeConstants.compForgeVaultListCard)
            }
        }
    }

    private func forgeAndStageExports() {
        do {
            let title = "Forged \(state.current.composerChainIds.count)-Node Pipeline"
            let (cartridge, _) = try state.forgeAndPersistCartridge(title: title, vault: forgeVault)
            exportedJsonURL = try forgeVault.exportCartridgeJson(cartridge)
            exportedSwZipURL = try forgeVault.exportCartridgeSwZip(cartridge)
            refreshSavedVaultList()
        } catch {
            var next = state.current
            next.forgeStatusMessage = "FORGE ERROR: \(error.localizedDescription)"
            state.current = next
        }
    }

    private func refreshSavedVaultList() {
        savedCartridges = (try? forgeVault.listSavedCartridges()) ?? []
    }

    private func handleCartridgeImportResult(_ result: Result<[URL], Error>) {
        switch result {
        case let .success(urls):
            guard let url = urls.first else { return }
            do {
                let imported = try forgeVault.importCartridge(from: url, persistToVault: true)
                state.applyCartridge(imported)
                exportedJsonURL = try? forgeVault.exportCartridgeJson(imported)
                exportedSwZipURL = try? forgeVault.exportCartridgeSwZip(imported)
                refreshSavedVaultList()
            } catch {
                var next = state.current
                next.forgeStatusMessage = "IMPORT BLOCKED: \(error.localizedDescription)"
                state.current = next
            }
        case let .failure(error):
            var next = state.current
            next.forgeStatusMessage = "IMPORT CANCELLED: \(error.localizedDescription)"
            state.current = next
        }
    }
}

private extension Set where Element == String {
    func sizeLabel(of total: Int) -> String {
        "\(count)/\(total)"
    }
}
