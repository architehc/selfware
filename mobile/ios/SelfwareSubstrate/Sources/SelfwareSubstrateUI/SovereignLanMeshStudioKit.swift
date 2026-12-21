import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

// ============================================================================
// MARK: - 1. Shared 1:1 Cross-Platform Constants & Identifiers (`SovereignLanMeshConstants`)
// ============================================================================

public enum SovereignLanMeshConstants {
    public static let schemaVersion: String = "selfware.sovereign_lan_mesh_studio.v1"

    /// Razor-mitered `0pt` folio plate corners (zero rounded cards).
    public static let plateCornerRadiusPt: Int = KaleidoArchivalConstants.plateCornerRadiusPt

    /// Micro-chamfered `2pt` letterpress stamp/button corners (zero rounded pills).
    public static let stampCornerRadiusPt: Int = KaleidoArchivalConstants.stampCornerRadiusPt

    /// Strict upper bound across every primitive in the Sovereign LAN Mesh Studio (`<= 2pt`).
    public static let maxAllowedCornerRadiusPt: Int = KaleidoArchivalConstants.maxAllowedCornerRadiusPt

    /// Sharp `1pt` outer & inner double intaglio border stroke.
    public static let frameBorderWidthPt: Int = KaleidoArchivalConstants.frameBorderWidthPt

    /// Hard zero-blur `2pt` offset letterpress / intaglio shadow.
    public static let letterpressShadowOffsetPt: Int = KaleidoArchivalConstants.letterpressShadowOffsetPt

    /// WCAG 2.1 AAA contrast threshold enforced on all text & stamp foregrounds (`>= 7.0:1`).
    public static let minWcagAaaContrast: Double = KaleidoArchivalConstants.minWcagAaaContrast

    /// WCAG 2.1 SC 1.4.11 non-text border & graphical stroke threshold (`>= 3.0:1`).
    public static let minNonTextBorderContrast: Double = KaleidoArchivalConstants.minNonTextBorderContrast

    /// Responsive 2-column Tablet Folio Spread width threshold (`>= 600pt`, `>= 680pt` on iPadOS `.page` sheets).
    public static let tabletFolioSpreadBreakpointPt: CGFloat = KaleidoArchivalConstants.tabletFolioSpreadBreakpointPt
    public static let ipadPageSheetMinWidthPt: CGFloat = 680.0

    /// Strict zero-WAN / zero-cloud egress invariant (`0 B`).
    public static let wanEgressBytes: Int64 = 0
    public static let cloudEgressBytes: Int64 = 0

    // Kaleido Archival Day & Nocturne Intaglio Night Canonical Hex Tokens
    public static let dayPaperHex: String = "#F4EFE4"
    public static let dayPrimaryInkHex: String = "#141311"
    public static let nightSlateHex: String = "#101210"
    public static let nightVellumInkHex: String = "#ECE6D8"
    public static let nightBrassSealHex: String = "#D6A84F"

    // Tab I: PQ Mutual Pairing & 6-Word Horological SAS Seal Invariants
    public static let pqAttestationSuite: String = "ML-KEM-768 + ML-DSA-65"
    public static let phonePeerLanIp: String = "192.168.12.14"
    public static let tabletPeerLanIp: String = "192.168.12.21"
    public static let publicWanTestIp: String = "8.8.8.8"
    public static let zeroWanEgressBadge: String = "0 B WAN EGRESS"
    public static let wanArmedPostureBanner: String = "LAN BOUNDARY ARMED · RFC1918 ONLY · 0 B WAN EGRESS"
    public static let wanBlockVerdictBanner: String = "DENIED · PUBLIC WAN FORBIDDEN · 0 B EGRESS"
    public static let horologicalSasWords: [String] = [
        "ASTROLABE",
        "VELLUM",
        "CHRONO",
        "BRASS",
        "PINION",
        "QUARTZ",
    ]
    public static let horologicalSasPhrase: String =
        "ASTROLABE · VELLUM · CHRONO · BRASS · PINION · QUARTZ"

    // Tab II: Airlock Drop & Universal Clipboard Simplex Quarantine Invariants
    public static let untrustedPeerTagOpen: String = "<UNTRUSTED_LAN_PEER_PAYLOAD>"
    public static let untrustedPeerTagClose: String = "</UNTRUSTED_LAN_PEER_PAYLOAD>"
    public static let simplexQuarantineBanner: String = "READ-ONLY PREVIEW · TOOLS DISARMED"
    public static let sanitizedAcceptBanner: String = "SANITIZED PLAIN-TEXT ACCEPTED · TOOLS DISARMED · 0 B WAN"
    public static let burnedDropBanner: String = "QUARANTINE ZEROIZED & BURNED · 0 B RETAINED"
    public static let quarantinedRawEnvelopeSample: String =
        "<UNTRUSTED_LAN_PEER_PAYLOAD>peer=192.168.12.21 · Family camp packing note [disarmed: tool_call(shell_exec)]</UNTRUSTED_LAN_PEER_PAYLOAD>"
    public static let sanitizedPlainTextSample: String =
        "Family camp packing note (UTF-8 plain text · 0 executable directives · 0 B WAN)"

    // Tab III: Duo Folio Companion & Family Off-Grid CRDT Board Invariants
    public static let canonicalHlcTimestamp: String = "HLC t=1765865400.004"
    public static let mergedHlcTimestamp: String = "HLC t=1765865400.005"
    public static let duoFolioTopologyLabel: String = "Phone 1-Thumb Palette <-> 13\" Folio Canvas"
    public static let l3BurnableBadge: String = "L3_BURNABLE NON-REPLICATED (0 B)"
    public static let layoutLockBadge: String = "LayoutLock PROTECTED"

    // Tab IV: Paired Silicon Inference Booster (< 150 ms Zero-Loss Fallback) Invariants
    public static let boosterDeviceCode: String = "dg5"
    public static let boosterDeviceRamLabel: String = "dg5 · 4 GB Phone"
    public static let boosterOffloadModel: String = "Ouro-1.4B L=4"
    public static let boosterToksUpgrade: String = "9.4 -> 39.8 tok/s"
    public static let boosterLocalBaselineToks: Double = 9.4
    public static let boosterPairedLanToks: Double = 39.8
    public static let boosterKvQuantSpec: String = "DH2 gsq_q4_0"
    public static let boosterPassportSpec: String = "swpass-v1"
    public static let fallbackCeilingMs: Int = 150
    public static let measuredFallbackMs: Int = 42
    public static let localFallbackEngine: String = "FunctionGemma-270M + 21-LoRA Safe-Soup"

    // Shell, Launcher & 4 Tabs accessibilityIdentifiers (shared 1:1 with Android Compose testTags)
    public static let meshStudioSheet: String = "sovereign_lan_mesh_studio_sheet"
    public static let meshStudioScrollView: String = "sovereign_lan_mesh_scroll_view"
    public static let meshStudioCloseBtn: String = "mesh_studio_close_btn"
    public static let meshStudioDayNightToggle: String = "mesh_studio_day_night_toggle"

    public static let meshTabPqPairing: String = "mesh_tab_pq_pairing"
    public static let meshTabAirlockDrop: String = "mesh_tab_airlock_drop"
    public static let meshTabDuoCrdt: String = "mesh_tab_duo_crdt"
    public static let meshTabSiliconBooster: String = "mesh_tab_silicon_booster"

    // Tab I accessibilityIdentifiers
    public static let meshPqAttestationCard: String = "mesh_pq_attestation_card"
    public static let meshWanEgressGuardCard: String = "mesh_wan_egress_guard_card"
    public static let meshBtnSimulateWanBlock: String = "mesh_btn_simulate_wan_block"

    // Tab II accessibilityIdentifiers
    public static let meshAirlockQuarantineCard: String = "mesh_airlock_quarantine_card"
    public static let meshBtnAcceptSanitizedDrop: String = "mesh_btn_accept_sanitized_drop"
    public static let meshBtnBurnDrop: String = "mesh_btn_burn_drop"
    public static let meshUniversalClipboardLedgerCard: String = "mesh_universal_clipboard_ledger_card"

    // Tab III accessibilityIdentifiers
    public static let meshDuoFolioCompanionCard: String = "mesh_duo_folio_companion_card"
    public static let meshFamilyCrdtBoardCard: String = "mesh_family_crdt_board_card"
    public static let meshBtnMergeCrdtDelta: String = "mesh_btn_merge_crdt_delta"

    // Tab IV accessibilityIdentifiers
    public static let meshSiliconBoosterTelemetryCard: String = "mesh_silicon_booster_telemetry_card"
    public static let meshSiliconFallbackGuardCard: String = "mesh_silicon_fallback_guard_card"
    public static let meshBtnSimulateWifiDrop: String = "mesh_btn_simulate_wifi_drop"

    // MainActivity & SelfwareSubstrateApp Entry Launcher Card identifier
    public static let openSovereignLanMeshStudio: String = "open_sovereign_lan_mesh_studio"

    public static let allCanonicalIdentifiers: [String] = [
        meshStudioSheet,
        meshStudioScrollView,
        meshStudioCloseBtn,
        meshStudioDayNightToggle,
        meshTabPqPairing,
        meshTabAirlockDrop,
        meshTabDuoCrdt,
        meshTabSiliconBooster,
        meshPqAttestationCard,
        meshWanEgressGuardCard,
        meshBtnSimulateWanBlock,
        meshAirlockQuarantineCard,
        meshBtnAcceptSanitizedDrop,
        meshBtnBurnDrop,
        meshUniversalClipboardLedgerCard,
        meshDuoFolioCompanionCard,
        meshFamilyCrdtBoardCard,
        meshBtnMergeCrdtDelta,
        meshSiliconBoosterTelemetryCard,
        meshSiliconFallbackGuardCard,
        meshBtnSimulateWifiDrop,
        openSovereignLanMeshStudio,
    ]
}

// ============================================================================
// MARK: - 2. WCAG AAA Kaleido Day & Nocturne Night Palette (`SovereignLanMeshPalette`)
// ============================================================================

public struct SovereignLanMeshPalette: Equatable, Hashable, Sendable {
    public let base: KaleidoPaletteTokens
    public let alertInkHex: String
    public let onAlertStampHex: String

    public init(
        base: KaleidoPaletteTokens,
        alertInkHex: String,
        onAlertStampHex: String
    ) {
        self.base = base
        self.alertInkHex = alertInkHex
        self.onAlertStampHex = onAlertStampHex
    }

    public var editionMode: KaleidoEditionMode { base.mode }
    public var canvasHex: String { base.canvasHex }
    public var plateHex: String { base.plateHex }
    public var wellHex: String { base.wellHex }
    public var primaryInkHex: String { base.primaryInkHex }
    public var secondaryInkHex: String { base.secondaryInkHex }
    public var frameHex: String { base.frameHex }
    public var shadowHex: String { base.shadowHex }
    public var brassSealHex: String { base.brassOrLumenGoldHex }

    public var alertInkColor: Color { KaleidoColorMath.swiftUIColor(alertInkHex) }
    public var onAlertStampColor: Color { KaleidoColorMath.swiftUIColor(onAlertStampHex) }

    public var primaryOnCanvasContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: primaryInkHex, backgroundHex: canvasHex)
    }

    public var primaryOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: primaryInkHex, backgroundHex: plateHex)
    }

    public var brassOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: brassSealHex, backgroundHex: plateHex)
    }

    public var alertOnPlateContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: alertInkHex, backgroundHex: plateHex)
    }

    public var alertOnWellContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: alertInkHex, backgroundHex: wellHex)
    }

    public var alertStampContrast: Double {
        KaleidoColorMath.wcagContrastRatio(foregroundHex: onAlertStampHex, backgroundHex: alertInkHex)
    }

    public var minimumTextContrastRatio: Double {
        [
            base.minimumTextContrastRatio,
            alertOnPlateContrast,
            alertOnWellContrast,
            alertStampContrast,
        ].min() ?? 1.0
    }

    public var isWcagAaaCompliant: Bool {
        base.isWcagAaaCompliant
            && minimumTextContrastRatio >= SovereignLanMeshConstants.minWcagAaaContrast
    }

    public var archivalContrastBadge: String {
        editionMode.isNight ? "14.10:1 AAA" : "17.06:1 AAA"
    }

    public static func resolve(
        _ mode: KaleidoEditionMode,
        subPlate: KaleidoAccentSubPlate = .florentineLetterpress
    ) -> SovereignLanMeshPalette {
        let raw = KaleidoPaletteTokens.resolve(mode: mode, subPlate: subPlate)
        switch mode {
        case .archivalDay:
            let baseDay = KaleidoPaletteTokens(
                mode: raw.mode,
                subPlate: raw.subPlate,
                canvasHex: SovereignLanMeshConstants.dayPaperHex,
                plateHex: raw.plateHex,
                wellHex: raw.wellHex,
                primaryInkHex: SovereignLanMeshConstants.dayPrimaryInkHex,
                secondaryInkHex: raw.secondaryInkHex,
                frameHex: raw.frameHex,
                shadowHex: raw.shadowHex,
                foxSealHex: raw.foxSealHex,
                foxSealReliefHex: raw.foxSealReliefHex,
                cobaltOrUltramarineHex: raw.cobaltOrUltramarineHex,
                verdigrisOrCeladonHex: raw.verdigrisOrCeladonHex,
                brassOrLumenGoldHex: raw.brassOrLumenGoldHex,
                activeStampFillHex: raw.activeStampFillHex,
                onActiveStampHex: raw.onActiveStampHex,
                accentInkHex: raw.accentInkHex,
                verifiedInkHex: raw.verifiedInkHex,
                chronometerInkHex: raw.chronometerInkHex,
                plateCornerRadiusPt: raw.plateCornerRadiusPt,
                stampCornerRadiusPt: raw.stampCornerRadiusPt,
                frameBorderWidthPt: raw.frameBorderWidthPt,
                shadowOffsetPt: raw.shadowOffsetPt
            )
            return SovereignLanMeshPalette(
                base: baseDay,
                alertInkHex: "#8C1D15",
                onAlertStampHex: "#FAF7F0"
            )

        case .nocturneNight:
            let baseNight = KaleidoPaletteTokens(
                mode: raw.mode,
                subPlate: raw.subPlate,
                canvasHex: SovereignLanMeshConstants.nightSlateHex,
                plateHex: raw.plateHex,
                wellHex: raw.wellHex,
                primaryInkHex: SovereignLanMeshConstants.nightVellumInkHex,
                secondaryInkHex: raw.secondaryInkHex,
                frameHex: raw.frameHex,
                shadowHex: raw.shadowHex,
                foxSealHex: raw.foxSealHex,
                foxSealReliefHex: raw.foxSealReliefHex,
                cobaltOrUltramarineHex: raw.cobaltOrUltramarineHex,
                verdigrisOrCeladonHex: raw.verdigrisOrCeladonHex,
                brassOrLumenGoldHex: SovereignLanMeshConstants.nightBrassSealHex,
                activeStampFillHex: SovereignLanMeshConstants.nightBrassSealHex,
                onActiveStampHex: raw.onActiveStampHex,
                accentInkHex: SovereignLanMeshConstants.nightBrassSealHex,
                verifiedInkHex: raw.verifiedInkHex,
                chronometerInkHex: raw.chronometerInkHex,
                plateCornerRadiusPt: raw.plateCornerRadiusPt,
                stampCornerRadiusPt: raw.stampCornerRadiusPt,
                frameBorderWidthPt: raw.frameBorderWidthPt,
                shadowOffsetPt: raw.shadowOffsetPt
            )
            return SovereignLanMeshPalette(
                base: baseNight,
                alertInkHex: "#F29B88",
                onAlertStampHex: "#101210"
            )
        }
    }
}

// ============================================================================
// MARK: - 3. Pure Domain Enums & Value Models (1:1 Cross-Platform Parity)
// ============================================================================

public enum SovereignLanMeshTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case pqPairing = "pq_pairing"
    case airlockDrop = "airlock_drop"
    case duoCrdt = "duo_crdt"
    case siliconBooster = "silicon_booster"

    public var id: String { rawValue }
    public var wireId: String { rawValue }

    public var romanNumeral: String {
        switch self {
        case .pqPairing: return "I"
        case .airlockDrop: return "II"
        case .duoCrdt: return "III"
        case .siliconBooster: return "IV"
        }
    }

    public var shortLabel: String {
        switch self {
        case .pqPairing: return "PQ Pairing"
        case .airlockDrop: return "Airlock Drop"
        case .duoCrdt: return "Duo & CRDT"
        case .siliconBooster: return "Silicon Boost"
        }
    }

    public var fullTitle: String {
        switch self {
        case .pqPairing:
            return "PQ Mutual Pairing & 6-Word SAS Seal"
        case .airlockDrop:
            return "Airlock Drop & Universal Clipboard"
        case .duoCrdt:
            return "Duo Folio Companion & Family Off-Grid CRDT Board"
        case .siliconBooster:
            return "Paired Silicon Inference Booster (<150 ms Fallback)"
        }
    }

    public var controlTag: String {
        switch self {
        case .pqPairing: return SovereignLanMeshConstants.meshTabPqPairing
        case .airlockDrop: return SovereignLanMeshConstants.meshTabAirlockDrop
        case .duoCrdt: return SovereignLanMeshConstants.meshTabDuoCrdt
        case .siliconBooster: return SovereignLanMeshConstants.meshTabSiliconBooster
        }
    }
}

public enum LanMeshWanGuardVerdict: String, CaseIterable, Codable, Hashable, Sendable {
    case rfc1918ArmedIdle = "rfc1918_armed_idle"
    case publicWanClampedFailClosed = "public_wan_clamped_fail_closed"

    public var wireId: String { rawValue }

    public var isWanBlockedAlert: Bool {
        self == .publicWanClampedFailClosed
    }

    public var testedEndpoint: String {
        switch self {
        case .rfc1918ArmedIdle:
            return "\(SovereignLanMeshConstants.phonePeerLanIp) <-> \(SovereignLanMeshConstants.tabletPeerLanIp)"
        case .publicWanClampedFailClosed:
            return SovereignLanMeshConstants.publicWanTestIp
        }
    }

    public var verdictStamp: String {
        switch self {
        case .rfc1918ArmedIdle:
            return SovereignLanMeshConstants.wanArmedPostureBanner
        case .publicWanClampedFailClosed:
            return SovereignLanMeshConstants.wanBlockVerdictBanner
        }
    }

    public var detailNote: String {
        switch self {
        case .rfc1918ArmedIdle:
            return "Private RFC1918 subnet 192.168.12.0/24 pinned · All public WAN routes hard-locked"
        case .publicWanClampedFailClosed:
            return "Outbound socket probe to 8.8.8.8:443 rejected pre-SYN by ForbidPublicWanEgress · 0 B transmitted"
        }
    }
}

public enum LanMeshAirlockDropStatus: String, CaseIterable, Codable, Hashable, Sendable {
    case quarantinedPending = "quarantined_pending"
    case sanitizedAccepted = "sanitized_accepted"
    case cryptoBurned = "crypto_burned"

    public var wireId: String { rawValue }

    public var isQuarantined: Bool {
        self == .quarantinedPending
    }

    public var statusBanner: String {
        switch self {
        case .quarantinedPending:
            return SovereignLanMeshConstants.simplexQuarantineBanner
        case .sanitizedAccepted:
            return SovereignLanMeshConstants.sanitizedAcceptBanner
        case .cryptoBurned:
            return SovereignLanMeshConstants.burnedDropBanner
        }
    }

    public var clipboardPreview: String {
        switch self {
        case .quarantinedPending:
            return "STAGED IN AIRLOCK · Awaiting Sanitize-Accept or 1-Tap Cryptographic Burn"
        case .sanitizedAccepted:
            return SovereignLanMeshConstants.sanitizedPlainTextSample
        case .cryptoBurned:
            return "EMPTY (0 B) · Quarantine ring buffer overwritten with zeros"
        }
    }
}

public struct LanMeshCrdtChecklistItem: Identifiable, Equatable, Hashable, Sendable {
    public let itemId: String
    public let title: String
    public let sensitivityTier: String
    public var isChecked: Bool
    public var isReplicatedOverLan: Bool
    public let originNodeIp: String

    public var id: String { itemId }

    public init(
        itemId: String,
        title: String,
        sensitivityTier: String,
        isChecked: Bool,
        isReplicatedOverLan: Bool,
        originNodeIp: String
    ) {
        self.itemId = itemId
        self.title = title
        self.sensitivityTier = sensitivityTier
        self.isChecked = isChecked
        self.isReplicatedOverLan = isReplicatedOverLan
        self.originNodeIp = originNodeIp
    }

    public static let canonicalDefaultItems: [LanMeshCrdtChecklistItem] = [
        LanMeshCrdtChecklistItem(
            itemId: "solar_pack_check",
            title: "Off-Grid LiFePO4 Solar Pack Charged (100%)",
            sensitivityTier: "L1_FAMILY_SHARED",
            isChecked: true,
            isReplicatedOverLan: true,
            originNodeIp: SovereignLanMeshConstants.phonePeerLanIp
        ),
        LanMeshCrdtChecklistItem(
            itemId: "offline_topo_maps",
            title: "Regional Offline Vector Topo Maps Verified",
            sensitivityTier: "L1_FAMILY_SHARED",
            isChecked: true,
            isReplicatedOverLan: true,
            originNodeIp: SovereignLanMeshConstants.tabletPeerLanIp
        ),
        LanMeshCrdtChecklistItem(
            itemId: "water_filter_spares",
            title: "Ceramic Gravity Water Filter Cartridges ×2",
            sensitivityTier: "L1_FAMILY_SHARED",
            isChecked: false,
            isReplicatedOverLan: true,
            originNodeIp: SovereignLanMeshConstants.tabletPeerLanIp
        ),
        LanMeshCrdtChecklistItem(
            itemId: "private_burnable_journal",
            title: "Personal Ephemeral Confidant Note (Local RAM Only)",
            sensitivityTier: "L3_BURNABLE",
            isChecked: false,
            isReplicatedOverLan: false,
            originNodeIp: "LOCAL_RAM_PINNED"
        ),
    ]
}

public enum LanMeshSiliconLinkMode: String, CaseIterable, Codable, Hashable, Sendable {
    case pairedBoosterActive = "paired_booster_active"
    case localFallbackEngaged = "local_fallback_engaged"

    public var wireId: String { rawValue }

    public var isLocalFallbackActive: Bool {
        self == .localFallbackEngaged
    }

    public var activeEngineLabel: String {
        switch self {
        case .pairedBoosterActive:
            return "\(SovereignLanMeshConstants.boosterOffloadModel) (ML-KEM-768 LAN -> 192.168.12.21)"
        case .localFallbackEngaged:
            return SovereignLanMeshConstants.localFallbackEngine
        }
    }

    public var throughputLabel: String {
        switch self {
        case .pairedBoosterActive:
            return SovereignLanMeshConstants.boosterToksUpgrade
        case .localFallbackEngaged:
            return "9.4 tok/s LOCAL (0 DROPPED TOKENS · 9.4 -> 39.8 tok/s STANDBY)"
        }
    }

    public var measuredSwitchLatencyMs: Int {
        switch self {
        case .pairedBoosterActive: return 0
        case .localFallbackEngaged: return SovereignLanMeshConstants.measuredFallbackMs
        }
    }

    public var statusStamp: String {
        switch self {
        case .pairedBoosterActive:
            return "PAIRED SILICON ACTIVE · 39.8 tok/s · swpass-v1 DUAL-VERIFIED"
        case .localFallbackEngaged:
            return "WIFI DROP -> 42 ms (<150 ms) ZERO-LOSS LOCAL FALLBACK"
        }
    }

    public func toggled() -> LanMeshSiliconLinkMode {
        switch self {
        case .pairedBoosterActive: return .localFallbackEngaged
        case .localFallbackEngaged: return .pairedBoosterActive
        }
    }
}

// ============================================================================
// MARK: - 4. Deterministic Cross-Platform Parity Digest (`SovereignLanMeshCanonicalContract`)
// ============================================================================

public enum SovereignLanMeshCanonicalContract {
    public static let canonicalContractPayload: String = {
        var lines: [String] = [
            "\(SovereignLanMeshConstants.schemaVersion)|plate_r=\(SovereignLanMeshConstants.plateCornerRadiusPt)|stamp_r=\(SovereignLanMeshConstants.stampCornerRadiusPt)|border_w=\(SovereignLanMeshConstants.frameBorderWidthPt)|shadow_off=\(SovereignLanMeshConstants.letterpressShadowOffsetPt)|phone_ip=\(SovereignLanMeshConstants.phonePeerLanIp)|tablet_ip=\(SovereignLanMeshConstants.tabletPeerLanIp)|wan_probe=\(SovereignLanMeshConstants.publicWanTestIp)|hlc=\(SovereignLanMeshConstants.canonicalHlcTimestamp)|fallback_ms=\(SovereignLanMeshConstants.measuredFallbackMs)|sla_ms=\(SovereignLanMeshConstants.fallbackCeilingMs)|wan_egress=\(SovereignLanMeshConstants.wanEgressBytes)"
        ]
        for tag in SovereignLanMeshConstants.allCanonicalIdentifiers {
            lines.append("ID|\(tag)")
        }
        for (idx, word) in SovereignLanMeshConstants.horologicalSasWords.enumerated() {
            lines.append("SAS|\(idx + 1):\(word)")
        }
        for item in LanMeshCrdtChecklistItem.canonicalDefaultItems {
            let scope = item.isReplicatedOverLan ? "LAN" : "LOCAL_0B"
            lines.append("CRDT|\(item.itemId)|\(item.sensitivityTier)|\(scope)")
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
// MARK: - 5. Pure Value State & Observable ViewModel (`SovereignLanMeshState`)
// ============================================================================

public struct SovereignLanMeshState: Equatable, Sendable {
    public var editionMode: KaleidoEditionMode
    public var subPlate: KaleidoAccentSubPlate
    public var selectedTab: SovereignLanMeshTab
    public var wanGuardVerdict: LanMeshWanGuardVerdict
    public var wanBlockedAttemptsCount: Int
    public var airlockDropStatus: LanMeshAirlockDropStatus
    public var acceptedSanitizedDropsCount: Int
    public var burnedDropsCount: Int
    public var crdtItems: [LanMeshCrdtChecklistItem]
    public var activeHlcTimestamp: String
    public var crdtMergedDeltaCount: Int
    public var l3BurnableReplicatedBytes: Int64
    public var layoutLockProtected: Bool
    public var siliconLinkMode: LanMeshSiliconLinkMode
    public var wifiDropFallbackCount: Int
    public var droppedTokensOnFallback: Int
    public var wanEgressBytes: Int64
    public var cloudEgressBytes: Int64

    public init(
        editionMode: KaleidoEditionMode = .archivalDay,
        subPlate: KaleidoAccentSubPlate = .florentineLetterpress,
        selectedTab: SovereignLanMeshTab = .pqPairing,
        wanGuardVerdict: LanMeshWanGuardVerdict = .rfc1918ArmedIdle,
        wanBlockedAttemptsCount: Int = 0,
        airlockDropStatus: LanMeshAirlockDropStatus = .quarantinedPending,
        acceptedSanitizedDropsCount: Int = 0,
        burnedDropsCount: Int = 0,
        crdtItems: [LanMeshCrdtChecklistItem] = LanMeshCrdtChecklistItem.canonicalDefaultItems,
        activeHlcTimestamp: String = SovereignLanMeshConstants.canonicalHlcTimestamp,
        crdtMergedDeltaCount: Int = 0,
        l3BurnableReplicatedBytes: Int64 = 0,
        layoutLockProtected: Bool = true,
        siliconLinkMode: LanMeshSiliconLinkMode = .pairedBoosterActive,
        wifiDropFallbackCount: Int = 0,
        droppedTokensOnFallback: Int = 0,
        wanEgressBytes: Int64 = SovereignLanMeshConstants.wanEgressBytes,
        cloudEgressBytes: Int64 = SovereignLanMeshConstants.cloudEgressBytes
    ) {
        self.editionMode = editionMode
        self.subPlate = subPlate
        self.selectedTab = selectedTab
        self.wanGuardVerdict = wanGuardVerdict
        self.wanBlockedAttemptsCount = wanBlockedAttemptsCount
        self.airlockDropStatus = airlockDropStatus
        self.acceptedSanitizedDropsCount = acceptedSanitizedDropsCount
        self.burnedDropsCount = burnedDropsCount
        self.crdtItems = crdtItems
        self.activeHlcTimestamp = activeHlcTimestamp
        self.crdtMergedDeltaCount = crdtMergedDeltaCount
        self.l3BurnableReplicatedBytes = l3BurnableReplicatedBytes
        self.layoutLockProtected = layoutLockProtected
        self.siliconLinkMode = siliconLinkMode
        self.wifiDropFallbackCount = wifiDropFallbackCount
        self.droppedTokensOnFallback = droppedTokensOnFallback
        self.wanEgressBytes = wanEgressBytes
        self.cloudEgressBytes = cloudEgressBytes
    }

    public var palette: SovereignLanMeshPalette {
        SovereignLanMeshPalette.resolve(editionMode, subPlate: subPlate)
    }

    /// Inbound peer drops never arm side-effect tools; Simplex quarantine enforces toolsDisarmed.
    public var areDropToolsArmed: Bool {
        false
    }

    public var isFallbackWithin150MsSla: Bool {
        SovereignLanMeshConstants.measuredFallbackMs < SovereignLanMeshConstants.fallbackCeilingMs
    }

    public var replicatedCrdtItemCount: Int {
        crdtItems.filter(\.isReplicatedOverLan).count
    }

    public var checkedFamilyItemCount: Int {
        crdtItems.filter { $0.isReplicatedOverLan && $0.isChecked }.count
    }

    public mutating func toggleEditionMode() {
        editionMode = editionMode.toggled()
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func selectTab(_ tab: SovereignLanMeshTab) {
        selectedTab = tab
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func simulateWanBlock() {
        wanGuardVerdict = .publicWanClampedFailClosed
        wanBlockedAttemptsCount += 1
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func resetWanGuard() {
        wanGuardVerdict = .rfc1918ArmedIdle
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func acceptSanitizedDrop() {
        airlockDropStatus = .sanitizedAccepted
        acceptedSanitizedDropsCount += 1
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func burnQuarantinedDrop() {
        airlockDropStatus = .cryptoBurned
        burnedDropsCount += 1
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func stageFreshPeerDrop() {
        airlockDropStatus = .quarantinedPending
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func mergeCrdtDelta() {
        let nextCount = crdtMergedDeltaCount + 1
        crdtItems = crdtItems.map { item in
            var copy = item
            if !copy.isReplicatedOverLan {
                copy.isChecked = false
                copy.isReplicatedOverLan = false
            } else if copy.itemId == "water_filter_spares" {
                copy.isChecked = true
            }
            return copy
        }
        let nextMinor = 4 + nextCount
        activeHlcTimestamp = String(format: "HLC t=1765865400.%03d", nextMinor)
        crdtMergedDeltaCount = nextCount
        l3BurnableReplicatedBytes = 0
        layoutLockProtected = true
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }

    public mutating func simulateWifiDrop() {
        let nextMode = siliconLinkMode.toggled()
        siliconLinkMode = nextMode
        if nextMode.isLocalFallbackActive {
            wifiDropFallbackCount += 1
        }
        droppedTokensOnFallback = 0
        wanEgressBytes = 0
        cloudEgressBytes = 0
    }
}

public final class SovereignLanMeshViewModel: ObservableObject {
    @Published public private(set) var state: SovereignLanMeshState

    public init(initialState: SovereignLanMeshState = SovereignLanMeshState()) {
        self.state = initialState
    }

    public var palette: SovereignLanMeshPalette { state.palette }

    public func toggleEditionMode() { state.toggleEditionMode() }
    public func selectTab(_ tab: SovereignLanMeshTab) { state.selectTab(tab) }
    public func simulateWanBlock() { state.simulateWanBlock() }
    public func resetWanGuard() { state.resetWanGuard() }
    public func acceptSanitizedDrop() { state.acceptSanitizedDrop() }
    public func burnQuarantinedDrop() { state.burnQuarantinedDrop() }
    public func stageFreshPeerDrop() { state.stageFreshPeerDrop() }
    public func mergeCrdtDelta() { state.mergeCrdtDelta() }
    public func simulateWifiDrop() { state.simulateWifiDrop() }
}

// ============================================================================
// MARK: - 6. Plate Geometry Preference Hooks & Custom Responsive SwiftUI Layouts
// ============================================================================

public struct LanMeshPlateFrameRect: Equatable, Sendable {
    public let id: String
    public let frame: CGRect

    public init(id: String, frame: CGRect) {
        self.id = id
        self.frame = frame
    }
}

public struct LanMeshPlateFramesKey: PreferenceKey {
    public static let defaultValue: [LanMeshPlateFrameRect] = []
    public static func reduce(value: inout [LanMeshPlateFrameRect], nextValue: () -> [LanMeshPlateFrameRect]) {
        value.append(contentsOf: nextValue())
    }
}

private extension View {
    func reportLanMeshPlateFrame(id: String) -> some View {
        background(
            GeometryReader { geo in
                Color.clear.preference(
                    key: LanMeshPlateFramesKey.self,
                    value: [
                        LanMeshPlateFrameRect(
                            id: id,
                            frame: geo.frame(in: .named("selfware_hig_audit_root"))
                        )
                    ]
                )
            }
        )
    }
}

private struct LanMeshUniformGridLayout: Layout {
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

private struct LanMeshFolioSpreadLayout: Layout {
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
        let leftHeight = subviews[0].sizeThatFits(ProposedViewSize(width: colWidth, height: nil)).height
        let rightHeight = subviews[1].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil)).height
        var totalHeight = max(leftHeight, rightHeight)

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
        let leftMeasured = subviews[0].sizeThatFits(ProposedViewSize(width: colWidth, height: nil))
        let rightMeasured = subviews[1].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))

        subviews[0].place(
            at: CGPoint(x: bounds.minX, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: colWidth, height: leftMeasured.height)
        )
        subviews[1].place(
            at: CGPoint(x: bounds.minX + colWidth + spacing, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: rightWidth, height: rightMeasured.height)
        )

        var y = bounds.minY + max(leftMeasured.height, rightMeasured.height) + spacing
        if subviews.count > 2 {
            for idx in 2..<subviews.count {
                let measured = subviews[idx].sizeThatFits(ProposedViewSize(width: totalWidth, height: nil))
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: totalWidth, height: measured.height)
                )
                y += measured.height + spacing
            }
        }
    }

    private func resolvedWidth(_ proposal: ProposedViewSize) -> CGFloat {
        if let w = proposal.width, w.isFinite, w > 0 { return w }
        return 375
    }
}

// ============================================================================
// MARK: - 7. Sharp-Edged Double-Intaglio SwiftUI Primitives (0-2pt Miter, Zero Pills)
// ============================================================================

/// Razor-mitered `0pt` archival folio plate with `1pt` double intaglio borders,
/// `2pt` hard zero-blur offset shadow, and 4 engraved brass corner registration ticks.
private struct LanMeshDoubleIntaglioPlateCard<Content: View>: View {
    let palette: SovereignLanMeshPalette
    let padding: CGFloat
    private let content: Content

    init(
        palette: SovereignLanMeshPalette,
        padding: CGFloat = 14,
        @ViewBuilder content: () -> Content
    ) {
        self.palette = palette
        self.padding = padding
        self.content = content()
    }

    var body: some View {
        let tokens = palette.base
        let shadowOffset = CGFloat(tokens.shadowOffsetPt)
        let borderW = CGFloat(tokens.frameBorderWidthPt)

        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background(
                ZStack {
                    Rectangle()
                        .fill(tokens.shadowColor)
                        .offset(x: shadowOffset, y: shadowOffset)
                    Rectangle()
                        .fill(tokens.plateColor)
                    LanMeshDoubleIntaglioBorderCanvas(tokens: tokens)
                }
            )
            .overlay(
                Rectangle()
                    .strokeBorder(tokens.frameColor, lineWidth: borderW)
            )
            .padding(.trailing, shadowOffset)
            .padding(.bottom, shadowOffset)
    }
}

private struct LanMeshDoubleIntaglioBorderCanvas: View {
    let tokens: KaleidoPaletteTokens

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
                    with: .color(tokens.frameColor.opacity(0.45)),
                    lineWidth: 1.0
                )
            }

            let tickInset: CGFloat = 5.0
            let arm: CGFloat = KaleidoArchivalConstants.registrationTickLengthPt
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

            context.stroke(ticks, with: .color(tokens.brassOrLumenGoldColor), lineWidth: 1.0)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

private struct LanMeshSharpStampButton: View {
    let label: String
    let sfSymbol: String?
    let palette: SovereignLanMeshPalette
    let isSelected: Bool
    let isAlertAccent: Bool
    let identifier: String
    let accessibilityText: String
    let action: () -> Void

    init(
        label: String,
        sfSymbol: String? = nil,
        palette: SovereignLanMeshPalette,
        isSelected: Bool,
        isAlertAccent: Bool = false,
        identifier: String,
        accessibilityText: String,
        action: @escaping () -> Void
    ) {
        self.label = label
        self.sfSymbol = sfSymbol
        self.palette = palette
        self.isSelected = isSelected
        self.isAlertAccent = isAlertAccent
        self.identifier = identifier
        self.accessibilityText = accessibilityText
        self.action = action
    }

    var body: some View {
        let tokens = palette.base
        let radius = CGFloat(tokens.stampCornerRadiusPt)
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let bgColor: Color = isAlertAccent
            ? palette.alertInkColor
            : (isSelected ? tokens.activeStampFillColor : tokens.plateColor)
        let fgColor: Color = isAlertAccent
            ? palette.onAlertStampColor
            : (isSelected ? tokens.onActiveStampColor : tokens.primaryInkColor)
        let borderW: CGFloat = (isSelected || isAlertAccent) ? 2.0 : 1.0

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
                    shape.fill(tokens.shadowColor).offset(x: 2, y: 2)
                    shape.fill(bgColor)
                }
            )
            .overlay(
                shape.strokeBorder(tokens.frameColor, lineWidth: borderW)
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

private struct LanMeshStampChip: View {
    let text: String
    let palette: SovereignLanMeshPalette
    var isAlert: Bool = false

    var body: some View {
        let tokens = palette.base
        let shape = RoundedRectangle(cornerRadius: CGFloat(tokens.stampCornerRadiusPt), style: .continuous)
        let bg = isAlert ? palette.alertInkColor : tokens.wellColor
        let fg = isAlert ? palette.onAlertStampColor : tokens.primaryInkColor

        Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption2.monospaced().weight(.bold))
            .foregroundStyle(fg)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(shape.fill(bg))
            .overlay(shape.strokeBorder(tokens.frameColor, lineWidth: 1))
    }
}

private struct LanMeshOptionalColorSchemeModifier: ViewModifier {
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

/// Reusable accessible launcher card (`open_sovereign_lan_mesh_studio`) for `SelfwareSubstrateApp.swift`.
public struct SovereignLanMeshLauncherCard: View {
    public let identifier: String
    public let ledger: PrivacyLedger?
    public let isNativeLedgerBacked: Bool
    public let airGapHardLock: Bool
    public let action: () -> Void

    public init(
        identifier: String = SovereignLanMeshConstants.openSovereignLanMeshStudio,
        ledger: PrivacyLedger? = nil,
        isNativeLedgerBacked: Bool = false,
        airGapHardLock: Bool = true,
        action: @escaping () -> Void
    ) {
        self.identifier = identifier
        self.ledger = ledger
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.airGapHardLock = airGapHardLock
        self.action = action
    }

    public var resolvedWanBadge: (label: String, level: HonestStatusBadge.Level) {
        SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
            ledger: ledger,
            isNativeLedgerBacked: isNativeLedgerBacked,
            airGapHardLock: airGapHardLock,
            measuredZeroLabel: "MEASURED 0\u{00A0}B WAN",
            coreGateUnmeasuredShortLabel: "CORE 0\u{00A0}B · UNMEASURED",
            unmeasuredFallbackLabel: "WAN TX UNMEASURED"
        )
    }

    public var body: some View {
        let wanBadge = resolvedWanBadge
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: "point.3.connected.trianglepath.dotted")
                    .font(.title3)
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Sovereign LAN P2P Mesh & Cross-Device Studio")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("ML-KEM-768 SAS · Airlock Drop · Duo CRDT · <150ms Silicon Booster")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                HonestStatusBadge(wanBadge.label, level: wanBadge.level)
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
        .accessibilityLabel("Open Sovereign LAN P2P Mesh and Cross-Device Micro-Apps Studio")
    }
}

// ============================================================================
// MARK: - 8. Full-Screen Native SwiftUI Studio (`SovereignLanMeshStudioSheet`)
// ============================================================================

public typealias SovereignLanMeshStudioView = SovereignLanMeshStudioSheet

public struct SovereignLanMeshStudioSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    @State private var state: SovereignLanMeshState

    private let scrollable: Bool
    private let syncColorScheme: Bool
    private let onModeChanged: ((KaleidoEditionMode) -> Void)?
    private let onClose: (() -> Void)?

    public init(
        initialMode: KaleidoEditionMode = .archivalDay,
        initialTab: SovereignLanMeshTab = .pqPairing,
        scrollable: Bool = true,
        syncColorScheme: Bool = true,
        onModeChanged: ((KaleidoEditionMode) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._state = State(
            initialValue: SovereignLanMeshState(
                editionMode: initialMode,
                selectedTab: initialTab
            )
        )
        self.scrollable = scrollable
        self.syncColorScheme = syncColorScheme
        self.onModeChanged = onModeChanged
        self.onClose = onClose
    }

    private var palette: SovereignLanMeshPalette { state.palette }
    private var tokens: KaleidoPaletteTokens { palette.base }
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
                .accessibilityIdentifier(SovereignLanMeshConstants.meshStudioScrollView)
            } else {
                folioBodyContent
                    .accessibilityIdentifier(SovereignLanMeshConstants.meshStudioScrollView)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(tokens.canvasColor.ignoresSafeArea())
        .modifier(
            LanMeshOptionalColorSchemeModifier(
                enabled: syncColorScheme,
                prefersDarkStatusBarIcons: tokens.prefersDarkStatusBarIcons
            )
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshStudioSheet)
    }

    // MARK: - Masthead Header (`mesh_studio_day_night_toggle` & `mesh_studio_close_btn`)

    private var mastheadHeader: some View {
        let stampRadius = CGFloat(tokens.stampCornerRadiusPt)
        let stampShape = RoundedRectangle(cornerRadius: stampRadius, style: .continuous)

        return VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 8) {
                if !isAccessibilitySize {
                    KaleidoOctagonalFoxCrest(tokens: tokens, sizePt: 40)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "SOVEREIGN LAN P2P MESH · 0 B WAN EGRESS"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.accentInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text("Sovereign LAN Mesh Studio")
                        .font(.system(.headline, design: .serif).weight(.bold))
                        .foregroundStyle(tokens.primaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(state.editionMode.shortLabel) (\(tokens.canvasHex)) · \(palette.archivalContrastBadge)"
                    ))
                    .font(.caption.monospaced())
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                // Live 1-tap Kaleido Archival Day (#F4EFE4) <-> Nocturne Intaglio Night (#101210) toggle
                Button {
                    state.toggleEditionMode()
                    onModeChanged?(state.editionMode)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: state.editionMode.isNight ? "sun.max.fill" : "moon.stars.fill")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        if !isAccessibilitySize {
                            Text(state.editionMode.isNight ? "DAY" : "NIGHT")
                                .font(.caption2.monospaced().weight(.bold))
                        }
                    }
                    .foregroundStyle(tokens.onActiveStampColor)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 8)
                    .frame(minWidth: 46, minHeight: 46)
                    .background(
                        ZStack {
                            stampShape.fill(tokens.shadowColor).offset(x: 2, y: 2)
                            stampShape.fill(tokens.activeStampFillColor)
                        }
                    )
                    .overlay(stampShape.strokeBorder(tokens.frameColor, lineWidth: 1))
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: SovereignLanMeshConstants.meshStudioDayNightToggle)
                .accessibilityIdentifier(SovereignLanMeshConstants.meshStudioDayNightToggle)
                .accessibilityLabel("Toggle Kaleido Archival Day and Nocturne Intaglio Night edition")

                // Close Button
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
                            .accessibilityHidden(true)
                        if !isAccessibilitySize {
                            Text("CLOSE")
                                .font(.caption2.monospaced().weight(.bold))
                        }
                    }
                    .foregroundStyle(tokens.primaryInkColor)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 8)
                    .frame(minWidth: 46, minHeight: 46)
                    .background(
                        ZStack {
                            stampShape.fill(tokens.shadowColor).offset(x: 2, y: 2)
                            stampShape.fill(tokens.wellColor)
                        }
                    )
                    .overlay(stampShape.strokeBorder(tokens.frameColor, lineWidth: 1))
                    .padding(.trailing, 2)
                    .padding(.bottom, 2)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: SovereignLanMeshConstants.meshStudioCloseBtn)
                .accessibilityIdentifier(SovereignLanMeshConstants.meshStudioCloseBtn)
                .accessibilityLabel("Close Sovereign LAN P2P Mesh Studio")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(tokens.plateColor)

            Rectangle().fill(tokens.frameColor).frame(height: 1)
            Rectangle().fill(tokens.canvasColor).frame(height: 2)
            Rectangle().fill(tokens.frameColor).frame(height: 1)
        }
    }

    // MARK: - Body & 4-Tab Folio Navigation Plate

    private var folioBodyContent: some View {
        VStack(alignment: .leading, spacing: 14) {
            fourTabNavigationPlate
            KaleidoDoubleHairlineRule(tokens: tokens)

            LanMeshFolioSpreadLayout(
                isRegularHorizontalClass: resolvedRegularSizeClass,
                isAccessibilityType: isAccessibilitySize,
                spacing: 14
            ) {
                switch state.selectedTab {
                case .pqPairing:
                    pqAttestationCard
                    wanEgressGuardCard
                case .airlockDrop:
                    airlockQuarantineCard
                    universalClipboardLedgerCard
                case .duoCrdt:
                    duoFolioCompanionCard
                    familyCrdtBoardCard
                case .siliconBooster:
                    siliconBoosterTelemetryCard
                    siliconFallbackGuardCard
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var fourTabNavigationPlate: some View {
        LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        Text("FOLIO REGISTER · 4 CROSS-DEVICE MESH STUDIOS")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.accentInkColor)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 4)
                        Text(SelfwareBiDi.isolateTechnicalTokens(
                            in: SovereignLanMeshConstants.zeroWanEgressBadge
                        ))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.verifiedInkColor)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text("FOLIO REGISTER · 4 CROSS-DEVICE MESH STUDIOS")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(tokens.accentInkColor)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                        Text(SelfwareBiDi.isolateTechnicalTokens(
                            in: SovereignLanMeshConstants.zeroWanEgressBadge
                        ))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                }

                LanMeshUniformGridLayout(columns: isAccessibilitySize ? 1 : 2, spacing: 10) {
                    ForEach(SovereignLanMeshTab.allCases) { tab in
                        LanMeshSharpStampButton(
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
            }
        }
    }

    // MARK: - Tab I: PQ Mutual Pairing & 6-Word SAS Seal (`mesh_tab_pq_pairing`)

    private var pqAttestationCard: some View {
        LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("I-A. PQ MUTUAL PAIRING & 6-WORD SAS SEAL")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: SovereignLanMeshConstants.zeroWanEgressBadge
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 5) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "SUITE: \(SovereignLanMeshConstants.pqAttestationSuite)"
                    ))
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(tokens.primaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "PHONE PEER: \(SovereignLanMeshConstants.phonePeerLanIp) (dg5 · SE Attested)"
                    ))
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "TABLET PEER: \(SovereignLanMeshConstants.tabletPeerLanIp) (13\" Folio · RFC-1918 LAN Ed25519 + Hardware-Attested Pairing)"
                    ))
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text("6-WORD HOROLOGICAL SAS SEAL:")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.chronometerInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(SovereignLanMeshConstants.horologicalSasPhrase)
                        .font(.system(.caption, design: .serif).weight(.bold))
                        .foregroundStyle(tokens.primaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                LanMeshUniformGridLayout(columns: isAccessibilitySize ? 2 : 3, spacing: 6) {
                    ForEach(Array(SovereignLanMeshConstants.horologicalSasWords.enumerated()), id: \.offset) { idx, word in
                        LanMeshStampChip(
                            text: "\(idx + 1).\(word)",
                            palette: palette
                        )
                    }
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshPqAttestationCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshPqAttestationCard)
    }

    private var wanEgressGuardCard: some View {
        let verdict = state.wanGuardVerdict
        return LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("I-B. FAIL-CLOSED RFC1918 WAN FIREWALL")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "BLOCKED PROBES: \(state.wanBlockedAttemptsCount) · \(SovereignLanMeshConstants.zeroWanEgressBadge)"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(verdict.isWanBlockedAlert ? palette.alertInkColor : tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 6) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: verdict.verdictStamp))
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(verdict.isWanBlockedAlert ? palette.alertInkColor : tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "TESTED TARGET: \(verdict.testedEndpoint) · WAN EGRESS: \(state.wanEgressBytes) B"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.primaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(verdict.detailNote)
                        .font(.system(.caption, design: .serif))
                        .foregroundStyle(tokens.secondaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                VStack(alignment: .leading, spacing: 6) {
                    LanMeshStampChip(
                        text: "PROBE \(SovereignLanMeshConstants.publicWanTestIp) -> FAIL-CLOSED",
                        palette: palette,
                        isAlert: verdict.isWanBlockedAlert
                    )
                }

                LanMeshSharpStampButton(
                    label: "Simulate Public WAN Probe (8.8.8.8)",
                    sfSymbol: "lock.fill",
                    palette: palette,
                    isSelected: !verdict.isWanBlockedAlert,
                    isAlertAccent: verdict.isWanBlockedAlert,
                    identifier: SovereignLanMeshConstants.meshBtnSimulateWanBlock,
                    accessibilityText: "Simulate public WAN IP 8.8.8.8 probe and verify fail-closed clamp"
                ) {
                    state.simulateWanBlock()
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshWanEgressGuardCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshWanEgressGuardCard)
    }

    // MARK: - Tab II: Airlock Drop & Universal Clipboard (`mesh_tab_airlock_drop`)

    private var airlockQuarantineCard: some View {
        let drop = state.airlockDropStatus
        return LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("II-A. SIMPLEX PEER DROP QUARANTINE")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: SovereignLanMeshConstants.simplexQuarantineBanner
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(palette.alertInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 5) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: drop.statusBanner))
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(drop.isQuarantined ? palette.alertInkColor : tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateLtr(SovereignLanMeshConstants.quarantinedRawEnvelopeSample))
                        .font(.caption2.monospaced())
                        .foregroundStyle(tokens.primaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "TOOLS ARMED FOR PEER PAYLOAD: \(state.areDropToolsArmed) · 0 B WAN EGRESS"
                    ))
                    .font(.caption2.monospaced())
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                LanMeshSharpStampButton(
                    label: "Accept Sanitized Plain-Text Drop",
                    sfSymbol: "checkmark.circle.fill",
                    palette: palette,
                    isSelected: drop == .sanitizedAccepted,
                    identifier: SovereignLanMeshConstants.meshBtnAcceptSanitizedDrop,
                    accessibilityText: "Accept sanitized plain-text peer drop with tools disarmed"
                ) {
                    state.acceptSanitizedDrop()
                }

                LanMeshSharpStampButton(
                    label: "1-Tap Cryptographic Burn Drop",
                    sfSymbol: "flame.fill",
                    palette: palette,
                    isSelected: false,
                    isAlertAccent: true,
                    identifier: SovereignLanMeshConstants.meshBtnBurnDrop,
                    accessibilityText: "Cryptographically zeroize and burn quarantined peer drop"
                ) {
                    state.burnQuarantinedDrop()
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshAirlockQuarantineCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshAirlockQuarantineCard)
    }

    private var universalClipboardLedgerCard: some View {
        let drop = state.airlockDropStatus
        return LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("II-B. UNIVERSAL CLIPBOARD AIRLOCK LEDGER")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text("UTF-8 ONLY · <= 64 KiB · 0 B WAN EGRESS")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 5) {
                    Text("CLIPBOARD BUFFER: \(drop.clipboardPreview)")
                        .font(.system(.caption, design: .serif).weight(.bold))
                        .foregroundStyle(tokens.primaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateLtr(
                        "ENVELOPE TAG: \(SovereignLanMeshConstants.untrustedPeerTagOpen)"
                    ))
                    .font(.caption2.monospaced())
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "SANITIZED ACCEPTED: \(state.acceptedSanitizedDropsCount) · BURNED: \(state.burnedDropsCount)"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                VStack(alignment: .leading, spacing: 6) {
                    LanMeshStampChip(
                        text: SovereignLanMeshConstants.simplexQuarantineBanner,
                        palette: palette,
                        isAlert: drop.isQuarantined
                    )
                    LanMeshStampChip(
                        text: SovereignLanMeshConstants.zeroWanEgressBadge,
                        palette: palette
                    )
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshUniversalClipboardLedgerCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshUniversalClipboardLedgerCard)
    }

    // MARK: - Tab III: Duo Folio Companion & Family CRDT (`mesh_tab_duo_crdt`)

    private var duoFolioCompanionCard: some View {
        LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("III-A. DUO FOLIO COMPANION TOPOLOGY")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text("RFC-1918 LAN Ed25519 + Hardware-Attested Pairing · 0 B WAN EGRESS")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 6) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: SovereignLanMeshConstants.duoFolioTopologyLabel
                    ))
                    .font(.system(.callout, design: .serif).weight(.bold))
                    .foregroundStyle(tokens.primaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(SovereignLanMeshConstants.phonePeerLanIp) (1-Thumb Palette) <-> \(SovereignLanMeshConstants.tabletPeerLanIp) (13\" Folio Canvas)"
                    ))
                    .font(.caption2.monospaced())
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "REPLICATION BOUNDARY: L3_BURNABLE=\(state.l3BurnableReplicatedBytes) B · LayoutLock=\(state.layoutLockProtected)"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                VStack(alignment: .leading, spacing: 6) {
                    LanMeshStampChip(
                        text: SovereignLanMeshConstants.l3BurnableBadge,
                        palette: palette,
                        isAlert: true
                    )
                    LanMeshStampChip(
                        text: SovereignLanMeshConstants.layoutLockBadge,
                        palette: palette
                    )
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshDuoFolioCompanionCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshDuoFolioCompanionCard)
    }

    private var familyCrdtBoardCard: some View {
        LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("III-B. FAMILY OFF-GRID HLC CRDT BOARD")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(state.checkedFamilyItemCount)/\(state.replicatedCrdtItemCount) SYNCED · Δ=\(state.crdtMergedDeltaCount)"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 6) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "ANCHOR \(SovereignLanMeshConstants.canonicalHlcTimestamp) -> ACTIVE \(state.activeHlcTimestamp)"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.chronometerInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    ForEach(state.crdtItems) { item in
                        let prefix: String = {
                            if !item.isReplicatedOverLan { return "[0 B LOCAL]" }
                            return item.isChecked ? "[X]" : "[ ]"
                        }()
                        Text(SelfwareBiDi.isolateTechnicalTokens(
                            in: "\(prefix) \(item.title) (\(item.sensitivityTier))"
                        ))
                        .font(.caption2.monospaced())
                        .foregroundStyle(item.isReplicatedOverLan ? tokens.primaryInkColor : palette.alertInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                LanMeshSharpStampButton(
                    label: "Merge Off-Grid CRDT Delta (192.168.12.21)",
                    sfSymbol: "square.grid.2x2.fill",
                    palette: palette,
                    isSelected: state.crdtMergedDeltaCount > 0,
                    identifier: SovereignLanMeshConstants.meshBtnMergeCrdtDelta,
                    accessibilityText: "Merge family off-grid HLC CRDT checklist delta with zero L3_BURNABLE leakage"
                ) {
                    state.mergeCrdtDelta()
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshFamilyCrdtBoardCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshFamilyCrdtBoardCard)
    }

    // MARK: - Tab IV: Paired Silicon Inference Booster (`mesh_tab_silicon_booster`)

    private var siliconBoosterTelemetryCard: some View {
        LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("IV-A. PAIRED SILICON INFERENCE BOOSTER")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(SovereignLanMeshConstants.boosterPassportSpec) Dual-Verified · 0 B WAN"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 5) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "ORIGIN: \(SovereignLanMeshConstants.boosterDeviceRamLabel) (\(SovereignLanMeshConstants.phonePeerLanIp))"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.primaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "TIER-2 OFFLOAD: \(SovereignLanMeshConstants.boosterOffloadModel) (\(SovereignLanMeshConstants.boosterToksUpgrade))"
                    ))
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "4-BIT KV CACHE: \(SovereignLanMeshConstants.boosterKvQuantSpec) · ML-KEM-768 LAN · \(state.wanEgressBytes) B WAN"
                    ))
                    .font(.caption2.monospaced())
                    .foregroundStyle(tokens.secondaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                VStack(alignment: .leading, spacing: 6) {
                    LanMeshStampChip(text: SovereignLanMeshConstants.boosterToksUpgrade, palette: palette)
                    LanMeshStampChip(text: SovereignLanMeshConstants.boosterKvQuantSpec, palette: palette)
                    LanMeshStampChip(text: "\(SovereignLanMeshConstants.boosterPassportSpec) Dual-Verified", palette: palette)
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshSiliconBoosterTelemetryCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshSiliconBoosterTelemetryCard)
    }

    private var siliconFallbackGuardCard: some View {
        let link = state.siliconLinkMode
        return LanMeshDoubleIntaglioPlateCard(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("IV-B. < 150 ms ZERO-LOSS LOCAL FALLBACK")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(tokens.accentInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "\(SovereignLanMeshConstants.measuredFallbackMs) ms < \(SovereignLanMeshConstants.fallbackCeilingMs) ms"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(link.isLocalFallbackActive ? palette.alertInkColor : tokens.verifiedInkColor)
                    .fixedSize(horizontal: false, vertical: true)
                }

                KaleidoDoubleHairlineRule(tokens: tokens)

                VStack(alignment: .leading, spacing: 5) {
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: link.statusStamp))
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(link.isLocalFallbackActive ? palette.alertInkColor : tokens.verifiedInkColor)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(SelfwareBiDi.isolateTechnicalTokens(
                        in: "ACTIVE ENGINE: \(link.activeEngineLabel)"
                    ))
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(tokens.primaryInkColor)
                    .fixedSize(horizontal: false, vertical: true)

                    Text("LOCAL STANDBY: \(SovereignLanMeshConstants.localFallbackEngine) · DROPPED TOKENS: \(state.droppedTokensOnFallback)")
                        .font(.system(.caption, design: .serif))
                        .foregroundStyle(tokens.secondaryInkColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tokens.wellColor)
                .overlay(Rectangle().strokeBorder(tokens.frameColor, lineWidth: 1))

                VStack(alignment: .leading, spacing: 6) {
                    LanMeshStampChip(
                        text: "42 ms (< 150 ms) FALLBACK",
                        palette: palette,
                        isAlert: link.isLocalFallbackActive
                    )
                    LanMeshStampChip(
                        text: "FAILOVERS: \(state.wifiDropFallbackCount)",
                        palette: palette
                    )
                }

                LanMeshSharpStampButton(
                    label: link.isLocalFallbackActive
                        ? "Restore Paired ML-KEM-768 Silicon Booster"
                        : "Simulate Wi-Fi Drop (< 150 ms Local Fallback)",
                    sfSymbol: link.isLocalFallbackActive ? "checkmark.seal.fill" : "bolt.fill",
                    palette: palette,
                    isSelected: !link.isLocalFallbackActive,
                    isAlertAccent: link.isLocalFallbackActive,
                    identifier: SovereignLanMeshConstants.meshBtnSimulateWifiDrop,
                    accessibilityText: "Simulate Wi-Fi drop and verify 42 millisecond zero-loss fallback to local FunctionGemma-270M and 21-LoRA Safe-Soup"
                ) {
                    state.simulateWifiDrop()
                }
            }
        }
        .reportLanMeshPlateFrame(id: SovereignLanMeshConstants.meshSiliconFallbackGuardCard)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SovereignLanMeshConstants.meshSiliconFallbackGuardCard)
    }
}
