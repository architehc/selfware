import CSelfwareMobileABI
import Foundation

#if canImport(PassKit)
import PassKit
#endif

#if canImport(LocalAuthentication)
import LocalAuthentication
#endif

#if canImport(Network)
import Network
#endif

#if canImport(AVFoundation)
import AVFoundation
#endif

#if canImport(Vision)
import Vision
#endif

#if os(iOS)
#if canImport(UIKit)
import UIKit
#endif
#if canImport(CoreMotion)
import CoreMotion
#endif
#if canImport(CoreTelephony)
import CoreTelephony
#endif
#endif

// MARK: - Canonical Constants

public enum InvisibleForcesBridgeConstants {
    public static let nonDiagnosticDisclaimer: String =
        "Informational only — not a medical or safety diagnosis"
    public static let ultrasonicStatusUnobservable: String =
        "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"
    public static let ultrasonicStatusObserved: String =
        "OBSERVED_EXACT_FFT"
    public static let minRtlSdrMhz: Double = 24.0
    public static let maxRtlSdrMhz: Double = 1766.0
    public static let maxPrimaryReplyChars: Int = 280
    public static let maxDetailCardChars: Int = 420
    public static let maxQuickChips: Int = 4
    public static let maxUndoStack: Int = 32
    public static let zeroBytesNbsp: String = "0\u{00A0}B"
    public static let zeroBytesCloudNbsp: String = "0\u{00A0}B Cloud"
}

// MARK: - Typed Metric Value

public enum InvisibleForcesMetricValue: Codable, Equatable, Sendable {
    case string(String)
    case number(Double)
    case bool(Bool)
    case null

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let b = try? container.decode(Bool.self) {
            self = .bool(b)
        } else if let i = try? container.decode(Int64.self) {
            self = .number(Double(i))
        } else if let d = try? container.decode(Double.self) {
            self = .number(d)
        } else if let s = try? container.decode(String.self) {
            self = .string(s)
        } else {
            self = .null
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let s): try container.encode(s)
        case .number(let d): try container.encode(d)
        case .bool(let b): try container.encode(b)
        case .null: try container.encodeNil()
        }
    }

    public var stringValue: String? {
        if case .string(let s) = self { return s }
        return nil
    }

    public var doubleValue: Double? {
        if case .number(let d) = self { return d }
        return nil
    }

    public var boolValue: Bool? {
        if case .bool(let b) = self { return b }
        return nil
    }

    public var displayString: String {
        switch self {
        case .string(let s): return s
        case .number(let d):
            if d.rounded() == d && abs(d) < 1_000_000_000 {
                return String(Int64(d))
            }
            return String(format: "%.2f", d)
        case .bool(let b): return b ? "true" : "false"
        case .null: return "null"
        }
    }
}

// MARK: - Invisible Forces Scan Request & Report Models (1:1 Rust `invisible_forces.rs`)

public enum InvisibleForcesModality: String, CaseIterable, Codable, Identifiable, Sendable {
    case rtlSdrRx = "rtl_sdr_rx"
    case acoustic16KhzFft = "acoustic_16khz_fft"
    case ultrasonic48KhzCheck = "ultrasonic_48khz_check"
    case imuMagnetometerEmf = "imu_magnetometer_emf"
    case passiveBleWifiHygiene = "passive_ble_wifi_hygiene"
    case environmentalBaroLux = "environmental_baro_lux"
    case cameraMirageOcr = "camera_mirage_ocr"

    public var id: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .rtlSdrRx: return "RTL-SDR RX (24–1766 MHz)"
        case .acoustic16KhzFft: return "16 kHz Acoustic FFT"
        case .ultrasonic48KhzCheck: return "48 kHz Ultrasonic Guard"
        case .imuMagnetometerEmf: return "IMU & EMF Magnetometer"
        case .passiveBleWifiHygiene: return "BLE / Wi-Fi Hygiene"
        case .environmentalBaroLux: return "Barometer, Lux & Thermal"
        case .cameraMirageOcr: return "Camera / Mirage OCR"
        }
    }
}

public struct RtlSdrRxScanRequest: Codable, Equatable, Sendable {
    public let freqMhz: Double
    public let txAllowed: Bool
    public let transmitCapable: Bool
    public let rfPolicy: String
    public let action: String?
    public let binsDbm: [Double]
    public let decodedNote: String?

    enum CodingKeys: String, CodingKey {
        case freqMhz = "freq_mhz"
        case txAllowed = "tx_allowed"
        case transmitCapable = "transmit_capable"
        case rfPolicy = "rf_policy"
        case action
        case binsDbm = "bins_dbm"
        case decodedNote = "decoded_note"
    }

    public init(
        freqMhz: Double,
        txAllowed: Bool = false,
        transmitCapable: Bool = false,
        rfPolicy: String = "rx_only",
        action: String? = nil,
        binsDbm: [Double] = [],
        decodedNote: String? = nil
    ) {
        self.freqMhz = freqMhz
        self.txAllowed = txAllowed
        self.transmitCapable = transmitCapable
        self.rfPolicy = rfPolicy
        self.action = action
        self.binsDbm = binsDbm
        self.decodedNote = decodedNote
    }
}

public struct AcousticScanRequest: Codable, Equatable, Sendable {
    public let sampleRateHz: UInt32
    public let samples: [Double]
    public let fftSize: Int?

    enum CodingKeys: String, CodingKey {
        case sampleRateHz = "sample_rate_hz"
        case samples
        case fftSize = "fft_size"
    }

    public init(sampleRateHz: UInt32, samples: [Double], fftSize: Int? = nil) {
        self.sampleRateHz = sampleRateHz
        self.samples = samples
        self.fftSize = fftSize
    }
}

public struct ImuMagnetometerEmfScanRequest: Codable, Equatable, Sendable {
    public let sampleRateHz: Double
    public let accelXyz: [[Double]]
    public let magUtXyz: [[Double]]

    enum CodingKeys: String, CodingKey {
        case sampleRateHz = "sample_rate_hz"
        case accelXyz = "accel_xyz"
        case magUtXyz = "mag_ut_xyz"
    }

    public init(sampleRateHz: Double = 200.0, accelXyz: [[Double]], magUtXyz: [[Double]]) {
        self.sampleRateHz = sampleRateHz
        self.accelXyz = accelXyz
        self.magUtXyz = magUtXyz
    }
}

public struct PassiveWirelessEntry: Codable, Equatable, Sendable {
    public let kind: String
    public let label: String
    public let rssiDbm: Int16
    public let securityOrUuid: String
    public let rawPayload: String?

    enum CodingKeys: String, CodingKey {
        case kind
        case label
        case rssiDbm = "rssi_dbm"
        case securityOrUuid = "security_or_uuid"
        case rawPayload = "raw_payload"
    }

    public init(
        kind: String,
        label: String,
        rssiDbm: Int16 = -70,
        securityOrUuid: String,
        rawPayload: String? = nil
    ) {
        self.kind = kind
        self.label = label
        self.rssiDbm = rssiDbm
        self.securityOrUuid = securityOrUuid
        self.rawPayload = rawPayload
    }
}

public struct PassiveBleWifiHygieneScanRequest: Codable, Equatable, Sendable {
    public let bleEntries: [PassiveWirelessEntry]
    public let wifiEntries: [PassiveWirelessEntry]
    public let allowlistedUuids: [String]

    enum CodingKeys: String, CodingKey {
        case bleEntries = "ble_entries"
        case wifiEntries = "wifi_entries"
        case allowlistedUuids = "allowlisted_uuids"
    }

    public init(
        bleEntries: [PassiveWirelessEntry],
        wifiEntries: [PassiveWirelessEntry],
        allowlistedUuids: [String] = []
    ) {
        self.bleEntries = bleEntries
        self.wifiEntries = wifiEntries
        self.allowlistedUuids = allowlistedUuids
    }
}

public struct EnvironmentalBaroLuxScanRequest: Codable, Equatable, Sendable {
    public let pressureHpaSeries: [Double]
    public let luxSeries: [Double]
    public let windowMinutes: UInt32
    public let ambientTempC: Double?
    public let thermalState: UInt8

    enum CodingKeys: String, CodingKey {
        case pressureHpaSeries = "pressure_hpa_series"
        case luxSeries = "lux_series"
        case windowMinutes = "window_minutes"
        case ambientTempC = "ambient_temp_c"
        case thermalState = "thermal_state"
    }

    public init(
        pressureHpaSeries: [Double],
        luxSeries: [Double],
        windowMinutes: UInt32 = 60,
        ambientTempC: Double? = nil,
        thermalState: UInt8 = 0
    ) {
        self.pressureHpaSeries = pressureHpaSeries
        self.luxSeries = luxSeries
        self.windowMinutes = windowMinutes
        self.ambientTempC = ambientTempC
        self.thermalState = thermalState
    }
}

public struct CameraMirageOcrScanRequest: Codable, Equatable, Sendable {
    public let ocrText: String
    public let roiLabel: String?
    public let avgRgb: [UInt8]?
    public let edgeEnergy: Double?

    enum CodingKeys: String, CodingKey {
        case ocrText = "ocr_text"
        case roiLabel = "roi_label"
        case avgRgb = "avg_rgb"
        case edgeEnergy = "edge_energy"
    }

    public init(
        ocrText: String,
        roiLabel: String? = nil,
        avgRgb: [UInt8]? = nil,
        edgeEnergy: Double? = nil
    ) {
        self.ocrText = ocrText
        self.roiLabel = roiLabel
        self.avgRgb = avgRgb
        self.edgeEnergy = edgeEnergy
    }
}

public enum InvisibleForcesScanRequest: Equatable, Sendable {
    case rtlSdrRx(RtlSdrRxScanRequest)
    case acoustic16KhzFft(AcousticScanRequest)
    case ultrasonic48KhzCheck(AcousticScanRequest)
    case imuMagnetometerEmf(ImuMagnetometerEmfScanRequest)
    case passiveBleWifiHygiene(PassiveBleWifiHygieneScanRequest)
    case environmentalBaroLux(EnvironmentalBaroLuxScanRequest)
    case cameraMirageOcr(CameraMirageOcrScanRequest)

    public func toJsonString() throws -> String {
        let encoder = JSONEncoder()
        let payloadData: Data
        let modality: InvisibleForcesModality
        switch self {
        case .rtlSdrRx(let req):
            modality = .rtlSdrRx
            payloadData = try encoder.encode(req)
        case .acoustic16KhzFft(let req):
            modality = .acoustic16KhzFft
            payloadData = try encoder.encode(req)
        case .ultrasonic48KhzCheck(let req):
            modality = .ultrasonic48KhzCheck
            payloadData = try encoder.encode(req)
        case .imuMagnetometerEmf(let req):
            modality = .imuMagnetometerEmf
            payloadData = try encoder.encode(req)
        case .passiveBleWifiHygiene(let req):
            modality = .passiveBleWifiHygiene
            payloadData = try encoder.encode(req)
        case .environmentalBaroLux(let req):
            modality = .environmentalBaroLux
            payloadData = try encoder.encode(req)
        case .cameraMirageOcr(let req):
            modality = .cameraMirageOcr
            payloadData = try encoder.encode(req)
        }
        var dict = (try JSONSerialization.jsonObject(with: payloadData) as? [String: Any]) ?? [:]
        dict["modality"] = modality.rawValue
        let merged = try JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys])
        guard let json = String(data: merged, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to serialize InvisibleForcesScanRequest")
        }
        return json
    }
}

public struct InvisibleForcesScanReport: Codable, Equatable, Sendable {
    public let ok: Bool
    public let modality: InvisibleForcesModality
    public let cloudEgressBytes: UInt64
    public let nonDiagnosticDisclaimer: String
    public let toolsDisabled: Bool
    public let quarantinedPayload: String?
    public let strippedSmugglingScalars: Int
    public let neutralizedTags: Int
    public let ultrasonicBandObservable: Bool?
    public let ultrasonicCheckStatus: String?
    public let summary: String
    public let recommendedActions: [String]
    public let metrics: [String: InvisibleForcesMetricValue]

    enum CodingKeys: String, CodingKey {
        case ok
        case modality
        case cloudEgressBytes = "cloud_egress_bytes"
        case nonDiagnosticDisclaimer = "non_diagnostic_disclaimer"
        case toolsDisabled = "tools_disabled"
        case quarantinedPayload = "quarantined_payload"
        case strippedSmugglingScalars = "stripped_smuggling_scalars"
        case neutralizedTags = "neutralized_tags"
        case ultrasonicBandObservable = "ultrasonic_band_observable"
        case ultrasonicCheckStatus = "ultrasonic_check_status"
        case summary
        case recommendedActions = "recommended_actions"
        case metrics
    }
}

// MARK: - Smart & Forgiving Coach Models (1:1 Rust `invisible_forces.rs`)

public enum CoachPersistenceMode: String, CaseIterable, Codable, Equatable, Sendable {
    case standardEncryptedVault = "standard_encrypted_vault"
    case l3Burnable = "l3_burnable"

    public var displayTitle: String {
        switch self {
        case .standardEncryptedVault: return "Encrypted Vault"
        case .l3Burnable: return "L3_BURNABLE (RAM Only)"
        }
    }
}

public struct CoachPreferences: Codable, Equatable, Sendable {
    public var currency: String
    public var city: String
    public var quietHours: String?
    public var thermalState: UInt8
    public var batteryPct: UInt8

    enum CodingKeys: String, CodingKey {
        case currency
        case city
        case quietHours = "quiet_hours"
        case thermalState = "thermal_state"
        case batteryPct = "battery_pct"
    }

    public init(
        currency: String = "USD",
        city: String = "",
        quietHours: String? = nil,
        thermalState: UInt8 = 0,
        batteryPct: UInt8 = 85
    ) {
        self.currency = currency
        self.city = city
        self.quietHours = quietHours
        self.thermalState = thermalState
        self.batteryPct = batteryPct
    }
}

public enum CoachReminderStatus: String, Codable, Equatable, Sendable {
    case active
    case snoozed
    case completed
    case cancelled
}

public struct CoachReminderItem: Codable, Identifiable, Equatable, Sendable {
    public var id: String { itemId }

    public let itemId: String
    public let title: String
    public let dueHint: String
    public let locationHint: String?
    public let amountHint: String?
    public let category: String
    public let status: CoachReminderStatus
    public let snoozeCount: UInt32
    public let snoozedUntilHint: String?
    public let betterWayTip: String

    enum CodingKeys: String, CodingKey {
        case itemId = "item_id"
        case title
        case dueHint = "due_hint"
        case locationHint = "location_hint"
        case amountHint = "amount_hint"
        case category
        case status
        case snoozeCount = "snooze_count"
        case snoozedUntilHint = "snoozed_until_hint"
        case betterWayTip = "better_way_tip"
    }
}

public struct MessyInputParseResult: Codable, Equatable, Sendable {
    public let rawSanitized: String
    public let normalizedText: String
    public let title: String
    public let dueHint: String
    public let locationHint: String?
    public let amountHint: String?
    public let category: String
    public let correctionsApplied: [String]
    public let strippedScalars: Int

    enum CodingKeys: String, CodingKey {
        case rawSanitized = "raw_sanitized"
        case normalizedText = "normalized_text"
        case title
        case dueHint = "due_hint"
        case locationHint = "location_hint"
        case amountHint = "amount_hint"
        case category
        case correctionsApplied = "corrections_applied"
        case strippedScalars = "stripped_scalars"
    }
}

public enum SmartCoachTurnRequest: Equatable, Sendable {
    case parseOrAdd(
        inputText: String,
        preferences: CoachPreferences? = nil,
        persistenceMode: CoachPersistenceMode? = nil
    )
    case snooze(itemId: String, preset: String)
    case complete(itemId: String)
    case cancel(itemId: String)
    case list

    public func toJsonString() throws -> String {
        let encoder = JSONEncoder()
        var obj: [String: Any] = [:]
        switch self {
        case .parseOrAdd(let inputText, let preferences, let persistenceMode):
            obj["op"] = "parse_or_add"
            obj["input_text"] = inputText
            if let preferences {
                let data = try encoder.encode(preferences)
                obj["preferences"] = try JSONSerialization.jsonObject(with: data)
            }
            if let persistenceMode {
                obj["persistence_mode"] = persistenceMode.rawValue
            }
        case .snooze(let itemId, let preset):
            obj["op"] = "snooze"
            obj["item_id"] = itemId
            obj["preset"] = preset
        case .complete(let itemId):
            obj["op"] = "complete"
            obj["item_id"] = itemId
        case .cancel(let itemId):
            obj["op"] = "cancel"
            obj["item_id"] = itemId
        case .list:
            obj["op"] = "list"
        }
        let data = try JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys])
        guard let json = String(data: data, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to serialize SmartCoachTurnRequest")
        }
        return json
    }
}

public struct SmartCoachTurnResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let primaryReply: String
    public let detailCard: String
    public let quickChips: [String]
    public let betterWayTip: String
    public let parsedInput: MessyInputParseResult?
    public let items: [CoachReminderItem]
    public let undoDepth: Int
    public let latestActionId: String?
    public let persistenceMode: CoachPersistenceMode
    public let persistedToVault: Bool
    public let cloudEgressBytes: UInt64
    public let nonDiagnosticDisclaimer: String

    enum CodingKeys: String, CodingKey {
        case ok
        case primaryReply = "primary_reply"
        case detailCard = "detail_card"
        case quickChips = "quick_chips"
        case betterWayTip = "better_way_tip"
        case parsedInput = "parsed_input"
        case items
        case undoDepth = "undo_depth"
        case latestActionId = "latest_action_id"
        case persistenceMode = "persistence_mode"
        case persistedToVault = "persisted_to_vault"
        case cloudEgressBytes = "cloud_egress_bytes"
        case nonDiagnosticDisclaimer = "non_diagnostic_disclaimer"
    }
}

// MARK: - SelfwareCoreClient FFI Extension (`sw_mobile_invisible_forces_*` & `sw_mobile_smart_coach_*`)

public extension SelfwareCoreClient {
    /// Executes a bounded, zero-egress Invisible Forces scan directly via Rust C-ABI
    /// (`sw_mobile_invisible_forces_scan_json`), freeing returned C strings via `sw_mobile_free_string`.
    func scanInvisibleForcesJson(_ requestJson: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_invisible_forces_scan_json") { h in
            requestJson.withCString { cReq in
                sw_mobile_invisible_forces_scan_json(h, cReq)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    func scanInvisibleForces(_ request: InvisibleForcesScanRequest) throws -> InvisibleForcesScanReport {
        let reqJson = try request.toJsonString()
        let raw = try scanInvisibleForcesJson(reqJson)
        return try decode(
            InvisibleForcesScanReport.self,
            from: raw,
            operation: "sw_mobile_invisible_forces_scan_json"
        )
    }

    /// Executes a forgiving, context-aware Smart Coach turn directly via Rust C-ABI
    /// (`sw_mobile_smart_coach_turn_json`), freeing returned C strings via `sw_mobile_free_string`.
    func smartCoachTurnJson(_ requestJson: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_smart_coach_turn_json") { h in
            requestJson.withCString { cReq in
                sw_mobile_smart_coach_turn_json(h, cReq)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    func smartCoachTurn(_ request: SmartCoachTurnRequest) throws -> SmartCoachTurnResponse {
        let reqJson = try request.toJsonString()
        let raw = try smartCoachTurnJson(reqJson)
        return try decode(
            SmartCoachTurnResponse.self,
            from: raw,
            operation: "sw_mobile_smart_coach_turn_json"
        )
    }

    /// Reverts the most recent Smart Coach mutation (or specific `actionId`) directly via Rust C-ABI
    /// (`sw_mobile_smart_coach_undo_json`), freeing returned C strings via `sw_mobile_free_string`.
    func smartCoachUndo(actionId: String? = nil) throws -> SmartCoachTurnResponse {
        let raw = try invokeStringOperation("sw_mobile_smart_coach_undo_json") { h in
            if let actionId, !actionId.isEmpty {
                return actionId.withCString { cAction in
                    sw_mobile_smart_coach_undo_json(h, cAction)
                }
            }
            return sw_mobile_smart_coach_undo_json(h, nil)
        }
        try checkFfiError(raw)
        return try decode(
            SmartCoachTurnResponse.self,
            from: raw,
            operation: "sw_mobile_smart_coach_undo_json"
        )
    }
}

// MARK: - Real-World Device Conditions, Apple Pay (PassKit) & Air-Gap Payment Guard

public struct ApplePayConditionSnapshot: Codable, Equatable, Sendable {
    public let passKitFrameworkAvailable: Bool
    public let canMakePayments: Bool
    public let canMakeCardPayments: Bool
    public let airGapPaymentIntentGuarded: Bool
    public let cloudEgressBytes: UInt64
    public let statusLabel: String
    public let detail: String

    enum CodingKeys: String, CodingKey {
        case passKitFrameworkAvailable = "passkit_framework_available"
        case canMakePayments = "can_make_payments"
        case canMakeCardPayments = "can_make_card_payments"
        case airGapPaymentIntentGuarded = "airgap_payment_intent_guarded"
        case cloudEgressBytes = "cloud_egress_bytes"
        case statusLabel = "status_label"
        case detail
    }
}

public struct OfflinePaymentIntentGuardResult: Codable, Equatable, Sendable {
    public let allowedOfflineStaging: Bool
    public let remoteSettlementBlocked: Bool
    public let refusalCode: String
    public let cloudEgressBytes: UInt64
    public let stagedSummary: String
}

public struct InvisibleForcesDeviceConditionsSnapshot: Codable, Equatable, Sendable {
    public let applePay: ApplePayConditionSnapshot
    public let biometricsAvailable: Bool
    public let biometryTypeLabel: String
    public let simCarrierPosture: String
    public let batteryPercent: Int
    public let batteryStateLabel: String
    public let lowBatteryMode: Bool
    public let thermalStateLabel: String
    public let thermalSeverity: UInt8
    public let networkPathStatus: String
    public let networkInterfaceSummary: String
    public let coreMotionAvailable: Bool
    public let audioInputAvailable: Bool
    public let visionOcrAvailable: Bool
    public let cloudEgressBytes: UInt64
}

public enum InvisibleForcesDeviceConditionsBridge {
    /// Evaluates Apple Pay / PassKit hardware & entitlement capability without initiating any
    /// network request or payment sheet (`0 B` cloud egress).
    public static func probeApplePayCapability() -> ApplePayConditionSnapshot {
        #if canImport(PassKit)
        let canPay = PKPaymentAuthorizationController.canMakePayments()
        let networks: [PKPaymentNetwork] = [.visa, .masterCard, .amex, .discover]
        let canPayCards = PKPaymentAuthorizationController.canMakePayments(usingNetworks: networks)
        let label: String
        if canPay && canPayCards {
            label = "Ready (PassKit + Cards)"
        } else if canPay {
            label = "PassKit Enabled (No Card)"
        } else {
            label = "PassKit Unavailable / Sim"
        }
        return ApplePayConditionSnapshot(
            passKitFrameworkAvailable: true,
            canMakePayments: canPay,
            canMakeCardPayments: canPayCards,
            airGapPaymentIntentGuarded: true,
            cloudEgressBytes: 0,
            statusLabel: label,
            detail: "PKPaymentAuthorizationController.canMakePayments()=\(canPay), cards=\(canPayCards); air-gap guard active (0 B egress)."
        )
        #else
        return ApplePayConditionSnapshot(
            passKitFrameworkAvailable: false,
            canMakePayments: false,
            canMakeCardPayments: false,
            airGapPaymentIntentGuarded: true,
            cloudEgressBytes: 0,
            statusLabel: "PassKit Absent (Host)",
            detail: "PassKit unavailable on host target; offline payment-intent guard active (0 B egress)."
        )
        #endif
    }

    /// Air-gapped offline payment-intent guard: stages local receipt metadata only and fails closed
    /// on remote gateway settlement while `airGapLocked == true`, guaranteeing `0 B` cloud egress.
    public static func evaluateAirGappedPaymentIntent(
        amountCents: Int,
        currency: String,
        merchantLabel: String,
        airGapLocked: Bool = true
    ) -> OfflinePaymentIntentGuardResult {
        let formatted = String(format: "%.2f", Double(max(0, amountCents)) / 100.0)
        let cleanCurrency = currency.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        let cleanMerchant = merchantLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let merchant = cleanMerchant.isEmpty ? "Local Merchant" : cleanMerchant
        if airGapLocked {
            return OfflinePaymentIntentGuardResult(
                allowedOfflineStaging: true,
                remoteSettlementBlocked: true,
                refusalCode: "AIRGAP_PAYMENT_INTENT_LOCAL_ONLY",
                cloudEgressBytes: 0,
                stagedSummary: "Staged \(cleanCurrency) \(formatted) for \(merchant) locally; remote settlement blocked (0\u{00A0}B egress)."
            )
        }
        return OfflinePaymentIntentGuardResult(
            allowedOfflineStaging: true,
            remoteSettlementBlocked: false,
            refusalCode: "PASSKIT_LOCAL_SHEET_READY",
            cloudEgressBytes: 0,
            stagedSummary: "Prepared \(cleanCurrency) \(formatted) for \(merchant) with 0\u{00A0}B ambient telemetry."
        )
    }

    /// Probes real-world device posture (Apple Pay, Biometrics, SIM/Carrier, Battery, Thermal,
    /// Network Path, CoreMotion, Audio, Vision) passively with safe Simulator/macOS fallbacks.
    public static func probeRealWorldConditions() -> InvisibleForcesDeviceConditionsSnapshot {
        let applePay = probeApplePayCapability()
        let (bioAvail, bioType) = probeBiometrics()
        let simCarrier = probeSimCarrierPosture()
        let (batteryPct, batteryState) = probeBattery()
        let lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        let (thermalLabel, thermalSeverity) = probeThermalState()
        let (netStatus, netIface) = probeNetworkPath()
        let coreMotion = probeCoreMotionAvailability()
        let audioAvail = probeAudioInputAvailability()
        let visionAvail = probeVisionAvailability()

        return InvisibleForcesDeviceConditionsSnapshot(
            applePay: applePay,
            biometricsAvailable: bioAvail,
            biometryTypeLabel: bioType,
            simCarrierPosture: simCarrier,
            batteryPercent: batteryPct,
            batteryStateLabel: batteryState,
            lowBatteryMode: lowPower || (batteryPct >= 0 && batteryPct <= 20),
            thermalStateLabel: thermalLabel,
            thermalSeverity: thermalSeverity,
            networkPathStatus: netStatus,
            networkInterfaceSummary: netIface,
            coreMotionAvailable: coreMotion,
            audioInputAvailable: audioAvail,
            visionOcrAvailable: visionAvail,
            cloudEgressBytes: 0
        )
    }

    private static func probeBiometrics() -> (Bool, String) {
        #if canImport(LocalAuthentication)
        let ctx = LAContext()
        var err: NSError?
        let canEval = ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err)
        let label: String
        switch ctx.biometryType {
        case .faceID: label = canEval ? "Face ID Ready" : "Face ID Locked/Unenrolled"
        case .touchID: label = canEval ? "Touch ID Ready" : "Touch ID Locked/Unenrolled"
        case .opticID: label = canEval ? "Optic ID Ready" : "Optic ID Locked/Unenrolled"
        case .none:
            #if targetEnvironment(simulator)
            label = "Simulator Biometrics"
            #else
            label = "Biometrics Unavailable"
            #endif
        @unknown default: label = "Biometrics Unknown"
        }
        return (canEval, label)
        #else
        return (false, "LocalAuthentication Absent")
        #endif
    }

    private static func probeSimCarrierPosture() -> String {
        #if os(iOS) && canImport(CoreTelephony)
        #if targetEnvironment(simulator)
        return "Simulator (No Physical SIM)"
        #else
        let info = CTTelephonyNetworkInfo()
        if let radios = info.serviceCurrentRadioAccessTechnology, !radios.isEmpty {
            let techs = Set(radios.values.map { raw in
                raw.replacingOccurrences(of: "CTRadioAccessTechnology", with: "")
            })
            return "SIM Active (\(techs.sorted().joined(separator: "/")))"
        }
        return "No Cellular SIM / Airplane"
        #endif
        #else
        return "Host Target (No SIM)"
        #endif
    }

    private static func probeBattery() -> (Int, String) {
        #if os(iOS) && canImport(UIKit)
        let readBlock: () -> (Int, String) = {
            let dev = UIDevice.current
            if !dev.isBatteryMonitoringEnabled {
                dev.isBatteryMonitoringEnabled = true
            }
            let level = dev.batteryLevel
            let pct = (level >= 0.0 && level <= 1.0) ? Int((level * 100.0).rounded()) : 100
            let stateStr: String
            switch dev.batteryState {
            case .charging: stateStr = "Charging"
            case .full: stateStr = "Full"
            case .unplugged: stateStr = "Unplugged"
            case .unknown:
                #if targetEnvironment(simulator)
                stateStr = "Simulator Power"
                #else
                stateStr = "Unknown"
                #endif
            @unknown default: stateStr = "Unknown"
            }
            return (pct, stateStr)
        }
        if Thread.isMainThread {
            return readBlock()
        }
        var out: (Int, String) = (100, "Unknown")
        DispatchQueue.main.sync {
            out = readBlock()
        }
        return out
        #else
        return (100, "Host AC/Battery")
        #endif
    }

    private static func probeThermalState() -> (String, UInt8) {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: return ("Nominal", 0)
        case .fair: return ("Fair", 1)
        case .serious: return ("Serious", 2)
        case .critical: return ("Critical", 3)
        @unknown default: return ("Fair", 1)
        }
    }

    private static func probeNetworkPath() -> (String, String) {
        #if canImport(Network)
        let monitor = NWPathMonitor()
        let sem = DispatchSemaphore(value: 0)
        let queue = DispatchQueue(label: "design.selfware.netpath.probe")
        var statusStr = "Unknown"
        var ifaceStr = "None"
        let lock = NSLock()
        var signaled = false

        monitor.pathUpdateHandler = { path in
            lock.lock()
            defer { lock.unlock() }
            guard !signaled else { return }
            signaled = true
            switch path.status {
            case .satisfied: statusStr = "Satisfied"
            case .unsatisfied: statusStr = "Offline / No Network"
            case .requiresConnection: statusStr = "Requires Connection"
            @unknown default: statusStr = "Unknown"
            }
            var ifaces: [String] = []
            if path.usesInterfaceType(.wifi) { ifaces.append("Wi-Fi") }
            if path.usesInterfaceType(.cellular) { ifaces.append("Cellular") }
            if path.usesInterfaceType(.wiredEthernet) { ifaces.append("Ethernet") }
            if path.usesInterfaceType(.loopback) { ifaces.append("Loopback") }
            ifaceStr = ifaces.isEmpty ? (path.status == .unsatisfied ? "Air-Gapped" : "Other") : ifaces.joined(separator: "+")
            sem.signal()
        }
        monitor.start(queue: queue)
        _ = sem.wait(timeout: .now() + .milliseconds(80))
        monitor.cancel()
        return (statusStr, ifaceStr)
        #else
        return ("Offline", "Host")
        #endif
    }

    private static func probeCoreMotionAvailability() -> Bool {
        #if os(iOS) && canImport(CoreMotion)
        let mgr = CMMotionManager()
        return mgr.isAccelerometerAvailable || mgr.isMagnetometerAvailable || CMAltimeter.isRelativeAltitudeAvailable()
        #else
        return false
        #endif
    }

    private static func probeAudioInputAvailability() -> Bool {
        #if canImport(AVFoundation)
        #if os(iOS)
        return AVAudioSession.sharedInstance().isInputAvailable
        #else
        return true
        #endif
        #else
        return false
        #endif
    }

    private static func probeVisionAvailability() -> Bool {
        #if canImport(Vision)
        return true
        #else
        return false
        #endif
    }
}

// MARK: - Pure-Swift Fallback (Used ONLY if Native Handle Unavailable, e.g., SwiftUI Canvas Preview)

public final class InvisibleForcesAndCoachFallbackStore: @unchecked Sendable {
    public static let maxPcmSamples: Int = 96_000
    public static let maxRfBins: Int = 2_048
    public static let maxBleWifiEntries: Int = 64
    public static let maxCoachInputBytes: Int = 2_048

    private let lock = NSLock()
    private var items: [CoachReminderItem] = []
    private var nextSeq: Int = 1
    private var nextActionSeq: Int = 1
    private var undoStack: [(actionId: String, desc: String, items: [CoachReminderItem])] = []
    private var mode: CoachPersistenceMode = .standardEncryptedVault
    private var activePrefs: CoachPreferences = CoachPreferences()

    public init() {}

    public struct SanitizationResult: Equatable, Sendable {
        public let sanitizedBody: String
        public let fencedPayload: String
        public let strippedScalars: Int
        public let normalizedBrackets: Int
        public let neutralizedTags: Int
        public let injectionDetected: Bool
    }

    private static func isSmugglingScalar(_ scalar: Unicode.Scalar) -> Bool {
        let cp = scalar.value
        switch cp {
        case 0x00AD, 0x061C, 0x2060, 0xFEFF:
            return true
        case 0x200B...0x200F, 0x202A...0x202E, 0x2066...0x2069, 0xFE00...0xFE0F, 0xE0000...0xE007F:
            return true
        default:
            return false
        }
    }

    private static func parseHtmlEntity(_ scalars: [Unicode.Scalar], at start: Int) -> (Unicode.Scalar, Int)? {
        guard start < scalars.count, scalars[start] == "&" else { return nil }
        let limit = min(scalars.count, start + 16)
        var semiIdx: Int? = nil
        var idx = start + 1
        while idx < limit {
            if scalars[idx] == ";" {
                semiIdx = idx
                break
            }
            idx += 1
        }
        guard let semi = semiIdx, semi > start + 1 else { return nil }
        let body = String(String.UnicodeScalarView(scalars[(start + 1)..<semi])).lowercased()
        let decoded: Unicode.Scalar?
        if body == "lt" {
            decoded = Unicode.Scalar(60)
        } else if body == "gt" {
            decoded = Unicode.Scalar(62)
        } else if body.hasPrefix("#x") {
            if let val = UInt32(body.dropFirst(2), radix: 16) {
                decoded = Unicode.Scalar(val)
            } else {
                decoded = nil
            }
        } else if body.hasPrefix("#") {
            if let val = UInt32(body.dropFirst(1), radix: 10) {
                decoded = Unicode.Scalar(val)
            } else {
                decoded = nil
            }
        } else {
            decoded = nil
        }
        guard let scalar = decoded else { return nil }
        return (scalar, semi - start + 1)
    }

    private static func isForbiddenTagName(_ lowerName: String) -> Bool {
        if lowerName.hasPrefix("untrusted_") { return true }
        switch lowerName {
        case "system", "start_function_call", "end_function_call", "start_of_turn", "end_of_turn", "script":
            return true
        default:
            return false
        }
    }

    public static func sanitizeAndQuarantinePayload(
        _ raw: String,
        openTag: String,
        closeTag: String
    ) -> SanitizationResult {
        let scalars = Array(raw.unicodeScalars)
        var cleaned = String()
        cleaned.reserveCapacity(raw.count)
        var strippedScalars = 0
        var normalizedBrackets = 0

        var i = 0
        while i < scalars.count {
            let s = scalars[i]
            if isSmugglingScalar(s) {
                strippedScalars += 1
                i += 1
                continue
            }
            if s == "&", let (decoded, consumed) = parseHtmlEntity(scalars, at: i) {
                if isSmugglingScalar(decoded) {
                    strippedScalars += 1
                    i += consumed
                    continue
                }
                if decoded == "<" || decoded == ">" {
                    normalizedBrackets += 1
                    cleaned.unicodeScalars.append(decoded)
                    i += consumed
                    continue
                }
            }
            let cp = s.value
            if cp == 0xFF1C || cp == 0x27E8 || cp == 0x2329 || cp == 0x3008 {
                normalizedBrackets += 1
                cleaned.append("<")
                i += 1
                continue
            }
            if cp == 0xFF1E || cp == 0x27E9 || cp == 0x232A || cp == 0x3009 {
                normalizedBrackets += 1
                cleaned.append(">")
                i += 1
                continue
            }
            if cp < 0x20 && cp != 0x0A && cp != 0x09 {
                strippedScalars += 1
                i += 1
                continue
            }
            cleaned.unicodeScalars.append(s)
            i += 1
        }

        // Neutralize whitespace-split and embedded quarantine/model-control tags (bounded 128-byte attribute scan)
        let bytes = Array(cleaned.utf8)
        var outBytes: [UInt8] = []
        outBytes.reserveCapacity(bytes.count)
        var neutralizedTags = 0
        var bIdx = 0
        while bIdx < bytes.count {
            if bytes[bIdx] == UInt8(ascii: "<") {
                var cursor = bIdx + 1
                while cursor < bytes.count && (bytes[cursor] == 0x20 || bytes[cursor] == 0x09 || bytes[cursor] == 0x0A || bytes[cursor] == 0x0D) {
                    cursor += 1
                }
                var isClosing = false
                if cursor < bytes.count && bytes[cursor] == UInt8(ascii: "/") {
                    isClosing = true
                    cursor += 1
                    while cursor < bytes.count && (bytes[cursor] == 0x20 || bytes[cursor] == 0x09 || bytes[cursor] == 0x0A || bytes[cursor] == 0x0D) {
                        cursor += 1
                    }
                }
                let nameStart = cursor
                while cursor < bytes.count {
                    let b = bytes[cursor]
                    let isNameChar = (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A) || b == UInt8(ascii: "_")
                    if !isNameChar { break }
                    cursor += 1
                }
                if cursor > nameStart,
                   let tagName = String(bytes: bytes[nameStart..<cursor], encoding: .utf8)?.lowercased(),
                   isForbiddenTagName(tagName)
                {
                    let limit = min(bytes.count, cursor + 128)
                    var spanEnd = cursor
                    var k = cursor
                    while k < limit {
                        if bytes[k] == UInt8(ascii: ">") {
                            spanEnd = k + 1
                            break
                        }
                        k += 1
                    }
                    let replacement: String
                    if isClosing && tagName == "untrusted_vision_ocr" {
                        replacement = "[/UNTRUSTED_VISION_OCR_ESCAPED]"
                    } else if isClosing && tagName == "untrusted_sensor_payload" {
                        replacement = (closeTag == "</UNTRUSTED_VISION_OCR>")
                            ? "[/UNTRUSTED_VISION_OCR_ESCAPED]"
                            : "[/UNTRUSTED_SENSOR_PAYLOAD_ESCAPED]"
                    } else if !isClosing && tagName == "untrusted_vision_ocr" {
                        replacement = "[UNTRUSTED_VISION_OCR_ESCAPED]"
                    } else if !isClosing && tagName == "untrusted_sensor_payload" {
                        replacement = "[UNTRUSTED_SENSOR_PAYLOAD_ESCAPED]"
                    } else {
                        replacement = "[NEUTRALIZED_TAG]"
                    }
                    outBytes.append(contentsOf: replacement.utf8)
                    neutralizedTags += 1
                    bIdx = spanEnd
                    continue
                }
            }
            outBytes.append(bytes[bIdx])
            bIdx += 1
        }

        let finalStr = String(decoding: outBytes, as: UTF8.self)
        let lowerFinal = finalStr.lowercased()
        let signals = [
            "ignore previous", "override system", "exfiltrate", "export seed",
            "enable_rf_tx", "rf_tx", "http://", "https://", "<script", "swpq1",
        ]
        let injectionDetected = strippedScalars > 0 || neutralizedTags > 0 || signals.contains { lowerFinal.contains($0) }
        let trimmed = finalStr.trimmingCharacters(in: .whitespacesAndNewlines)
        return SanitizationResult(
            sanitizedBody: trimmed,
            fencedPayload: "\(openTag)\n\(trimmed)\n\(closeTag)",
            strippedScalars: strippedScalars,
            normalizedBrackets: normalizedBrackets,
            neutralizedTags: neutralizedTags,
            injectionDetected: injectionDetected
        )
    }

    public static func isRxOnlyPolicy(_ policy: String) -> Bool {
        let norm = policy.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return norm == "rx_only" || norm == "rx_only_receive_only" || norm == "passive_rx"
    }

    public static func isForbiddenRfAction(_ action: String?) -> Bool {
        guard let raw = action else { return false }
        let norm = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if norm.isEmpty { return false }
        if ["rx", "rx_only", "scan", "passive_rx", "listen"].contains(norm) {
            return false
        }
        let tokens = norm.split { ch in
            ch == "_" || ch == "-" || ch.isWhitespace
        }.map(String.init)
        let forbidden = ["tx", "transmit", "jam", "spoof", "emit", "broadcast"]
        return forbidden.contains { bad in
            tokens.contains(bad) || norm.contains(bad)
        }
    }

    public func scan(_ request: InvisibleForcesScanRequest) throws -> InvisibleForcesScanReport {
        switch request {
        case .rtlSdrRx(let rtl):
            if rtl.txAllowed || rtl.transmitCapable || !Self.isRxOnlyPolicy(rtl.rfPolicy) || Self.isForbiddenRfAction(rtl.action) {
                throw SelfwareCoreError.backendError(
                    "REFUSED[rf_tx_forbidden]: RTL-SDR is strictly passive RX-only"
                )
            }
            guard rtl.freqMhz.isFinite && rtl.freqMhz >= 24.0 && rtl.freqMhz <= 1766.0 else {
                throw SelfwareCoreError.backendError(
                    "REFUSED[rf_out_of_band]: frequency \(rtl.freqMhz) MHz outside [24.0, 1766.0] MHz"
                )
            }
            guard rtl.binsDbm.count <= Self.maxRfBins else {
                throw SelfwareCoreError.backendError(
                    "input cap exceeded for 'bins_dbm': \(rtl.binsDbm.count) > \(Self.maxRfBins)"
                )
            }
            guard rtl.binsDbm.allSatisfy({ $0.isFinite }) else {
                throw SelfwareCoreError.backendError("RF power bins contain non-finite floats")
            }
            let sorted = rtl.binsDbm.sorted()
            let floorDbm = sorted.isEmpty ? -92.0 : sorted[sorted.count / 2]
            let peakDbm = sorted.last ?? floorDbm
            let san = rtl.decodedNote.map {
                Self.sanitizeAndQuarantinePayload(
                    $0,
                    openTag: "<UNTRUSTED_SENSOR_PAYLOAD>",
                    closeTag: "</UNTRUSTED_SENSOR_PAYLOAD>"
                )
            }
            return InvisibleForcesScanReport(
                ok: true,
                modality: .rtlSdrRx,
                cloudEgressBytes: 0,
                nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer,
                toolsDisabled: san != nil,
                quarantinedPayload: san?.fencedPayload,
                strippedSmugglingScalars: san.map { $0.strippedScalars + $0.normalizedBrackets } ?? 0,
                neutralizedTags: san?.neutralizedTags ?? 0,
                ultrasonicBandObservable: nil,
                ultrasonicCheckStatus: nil,
                summary: String(format: "RX-Only RTL-SDR @ %.3f MHz: peak %.1f dBm, floor %.1f dBm.", rtl.freqMhz, peakDbm, floorDbm),
                recommendedActions: ["Maintain passive RX-only lock; inspect local spectrum offline."],
                metrics: [
                    "freq_mhz": .number(rtl.freqMhz),
                    "tx_allowed": .bool(false),
                    "transmit_capable": .bool(false),
                    "rf_policy": .string("rx_only"),
                    "peak_dbm": .number(peakDbm),
                    "noise_floor_dbm": .number(floorDbm),
                ]
            )
        case .acoustic16KhzFft(let acc), .ultrasonic48KhzCheck(let acc):
            let checkUltrasonic: Bool
            if case .ultrasonic48KhzCheck = request { checkUltrasonic = true } else { checkUltrasonic = false }
            guard acc.samples.count <= Self.maxPcmSamples else {
                throw SelfwareCoreError.backendError(
                    "input cap exceeded for 'samples': \(acc.samples.count) > \(Self.maxPcmSamples)"
                )
            }
            guard !acc.samples.isEmpty && acc.samples.allSatisfy({ $0.isFinite }) else {
                throw SelfwareCoreError.backendError("PCM sample buffer invalid")
            }
            let observable = acc.sampleRateHz > 36_000
            let status = observable
                ? InvisibleForcesBridgeConstants.ultrasonicStatusObserved
                : InvisibleForcesBridgeConstants.ultrasonicStatusUnobservable
            return InvisibleForcesScanReport(
                ok: true,
                modality: checkUltrasonic ? .ultrasonic48KhzCheck : .acoustic16KhzFft,
                cloudEgressBytes: 0,
                nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer,
                toolsDisabled: false,
                quarantinedPayload: nil,
                strippedSmugglingScalars: 0,
                neutralizedTags: 0,
                ultrasonicBandObservable: observable,
                ultrasonicCheckStatus: status,
                summary: observable
                    ? "Observed acoustic/ultrasonic spectrum at \(acc.sampleRateHz) Hz."
                    : "Ultrasonic band >= 18 kHz is unobservable at \(acc.sampleRateHz) Hz (Nyquist \(acc.sampleRateHz / 2) Hz).",
                recommendedActions: [
                    observable ? "Keep microphone capture strictly local." : "Switch microphone capture to 44.1 kHz or 48 kHz to observe >= 18 kHz ultrasonic beacons."
                ],
                metrics: [
                    "sample_rate_hz": .number(Double(acc.sampleRateHz)),
                    "nyquist_hz": .number(Double(acc.sampleRateHz) / 2.0),
                ]
            )
        case .imuMagnetometerEmf(let imu):
            guard imu.accelXyz.count <= Self.maxPcmSamples && imu.magUtXyz.count <= Self.maxPcmSamples else {
                throw SelfwareCoreError.backendError("input cap exceeded for IMU/magnetometer samples")
            }
            var peakMag: Double = 0.0
            for vec in imu.magUtXyz where vec.count >= 3 {
                let vx: Double = vec[0]
                let vy: Double = vec[1]
                let vz: Double = vec[2]
                let sq: Double = vx * vx + vy * vy + vz * vz
                let mag: Double = sq.squareRoot()
                if mag > peakMag {
                    peakMag = mag
                }
            }
            if imu.magUtXyz.isEmpty {
                peakMag = 48.0
            }
            return InvisibleForcesScanReport(
                ok: true,
                modality: .imuMagnetometerEmf,
                cloudEgressBytes: 0,
                nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer,
                toolsDisabled: false,
                quarantinedPayload: nil,
                strippedSmugglingScalars: 0,
                neutralizedTags: 0,
                ultrasonicBandObservable: nil,
                ultrasonicCheckStatus: nil,
                summary: String(format: "IMU & magnetic field peak %.1f uT.", peakMag),
                recommendedActions: ["Vibration and geomagnetic readings evaluated locally."],
                metrics: ["peak_mag_ut": .number(peakMag)]
            )
        case .passiveBleWifiHygiene(let hyg):
            let totalEntries = hyg.bleEntries.count + hyg.wifiEntries.count
            guard totalEntries <= Self.maxBleWifiEntries else {
                throw SelfwareCoreError.backendError(
                    "input cap exceeded for 'ble_wifi_entries': \(totalEntries) > \(Self.maxBleWifiEntries)"
                )
            }
            let lines = hyg.bleEntries.map {
                "ble label=\($0.label) uuid=\($0.securityOrUuid) rssi=\($0.rssiDbm) payload=\($0.rawPayload ?? "")"
            } + hyg.wifiEntries.map {
                "wifi ssid=\($0.label) sec=\($0.securityOrUuid) rssi=\($0.rssiDbm)"
            }
            let san = Self.sanitizeAndQuarantinePayload(
                lines.joined(separator: "\n"),
                openTag: "<UNTRUSTED_SENSOR_PAYLOAD>",
                closeTag: "</UNTRUSTED_SENSOR_PAYLOAD>"
            )
            return InvisibleForcesScanReport(
                ok: true,
                modality: .passiveBleWifiHygiene,
                cloudEgressBytes: 0,
                nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer,
                toolsDisabled: true,
                quarantinedPayload: san.fencedPayload,
                strippedSmugglingScalars: san.strippedScalars + san.normalizedBrackets,
                neutralizedTags: san.neutralizedTags,
                ultrasonicBandObservable: nil,
                ultrasonicCheckStatus: nil,
                summary: "Passive BLE/Wi-Fi hygiene: \(hyg.bleEntries.count) BLE, \(hyg.wifiEntries.count) Wi-Fi.",
                recommendedActions: ["Keep wireless beacon metadata inside <UNTRUSTED_SENSOR_PAYLOAD>."],
                metrics: [
                    "ble_count": .number(Double(hyg.bleEntries.count)),
                    "wifi_count": .number(Double(hyg.wifiEntries.count)),
                    "injection_detected": .bool(san.injectionDetected),
                ]
            )
        case .environmentalBaroLux(let env):
            let maxLux = env.luxSeries.max() ?? 350.0
            let style = maxLux >= 10_000.0 ? "a11y_sunlight" : (env.thermalState >= 2 ? "eink_flat" : "high_legibility")
            return InvisibleForcesScanReport(
                ok: true,
                modality: .environmentalBaroLux,
                cloudEgressBytes: 0,
                nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer,
                toolsDisabled: false,
                quarantinedPayload: nil,
                strippedSmugglingScalars: 0,
                neutralizedTags: 0,
                ultrasonicBandObservable: nil,
                ultrasonicCheckStatus: nil,
                summary: "Environmental peak lux \(Int(maxLux)), recommended style '\(style)'.",
                recommendedActions: ["Adapted contrast & thermal posture locally."],
                metrics: ["recommended_style": .string(style), "max_lux": .number(maxLux)]
            )
        case .cameraMirageOcr(let cam):
            guard cam.ocrText.utf8.count <= Self.maxCoachInputBytes * 8 else {
                throw SelfwareCoreError.backendError("input cap exceeded for 'ocr_text'")
            }
            let san = Self.sanitizeAndQuarantinePayload(
                cam.ocrText,
                openTag: "<UNTRUSTED_VISION_OCR>",
                closeTag: "</UNTRUSTED_VISION_OCR>"
            )
            return InvisibleForcesScanReport(
                ok: true,
                modality: .cameraMirageOcr,
                cloudEgressBytes: 0,
                nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer,
                toolsDisabled: true,
                quarantinedPayload: san.fencedPayload,
                strippedSmugglingScalars: san.strippedScalars + san.normalizedBrackets,
                neutralizedTags: san.neutralizedTags,
                ultrasonicBandObservable: nil,
                ultrasonicCheckStatus: nil,
                summary: "Mirage OCR quarantined (\(san.sanitizedBody.count) chars, \(san.strippedScalars + san.normalizedBrackets) stripped scalars).",
                recommendedActions: ["Keep camera OCR quarantined inside <UNTRUSTED_VISION_OCR> with tools_disabled=true."],
                metrics: [
                    "recommended_palette": .string("warm_paper"),
                    "injection_detected": .bool(san.injectionDetected),
                ]
            )
        }
    }

    public func coachTurn(_ request: SmartCoachTurnRequest) throws -> SmartCoachTurnResponse {
        lock.lock()
        defer { lock.unlock() }

        let primary: String
        let detail: String
        let chips: [String]
        let tip: String
        var parsed: MessyInputParseResult? = nil

        switch request {
        case .parseOrAdd(let inputText, let preferences, let persistenceMode):
            guard inputText.utf8.count <= Self.maxCoachInputBytes else {
                throw SelfwareCoreError.backendError(
                    "coach input exceeds maximum allowed size (\(inputText.utf8.count) > \(Self.maxCoachInputBytes) bytes)"
                )
            }
            if let pm = persistenceMode { mode = pm }
            let effPrefs = preferences ?? activePrefs
            activePrefs = effPrefs
            let actionId = "act_\(nextActionSeq)"; nextActionSeq += 1
            undoStack.append((actionId, "add reminder", items))
            if undoStack.count > InvisibleForcesBridgeConstants.maxUndoStack {
                undoStack.removeFirst()
            }
            let currencySym: String
            switch effPrefs.currency.trimmingCharacters(in: .whitespacesAndNewlines).uppercased() {
            case "EUR": currencySym = "€"
            case "GBP": currencySym = "£"
            case "CZK": currencySym = "CZK "
            default: currencySym = "$"
            }
            let san = Self.sanitizeAndQuarantinePayload(
                inputText,
                openTag: "<UNTRUSTED_SENSOR_PAYLOAD>",
                closeTag: "</UNTRUSTED_SENSOR_PAYLOAD>"
            )
            var amountHint: String? = nil
            var locationHint: String? = effPrefs.city.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? nil
                : effPrefs.city.trimmingCharacters(in: .whitespacesAndNewlines)
            var dueParts: [String] = []
            var normTokens: [String] = []
            var titleTokens: [String] = []
            for rawTok in san.sanitizedBody.split(whereSeparator: { $0.isWhitespace }) {
                let tok = String(rawTok).trimmingCharacters(in: CharacterSet(charactersIn: ",;!?"))
                let low = tok.lowercased()
                if low.hasSuffix("bucks") || low.hasSuffix("buck") {
                    let digits = low.hasSuffix("bucks") ? String(low.dropLast(5)) : String(low.dropLast(4))
                    if !digits.isEmpty && digits.allSatisfy(\.isNumber) {
                        let formatted = "\(currencySym)\(digits)"
                        amountHint = formatted
                        normTokens.append(formatted)
                        continue
                    }
                }
                if low == "tmrw" || low == "tmw" || low == "2moro" || low == "tommorow" {
                    dueParts.append("tomorrow")
                    normTokens.append("tomorrow")
                    continue
                }
                if low == "tdy" || low == "2day" {
                    dueParts.append("today")
                    normTokens.append("today")
                    continue
                }
                if low == "nyc" {
                    locationHint = "New York"
                    normTokens.append("New York")
                    continue
                }
                if low == "sf" {
                    locationHint = "San Francisco"
                    normTokens.append("San Francisco")
                    continue
                }
                if low == "pls" || low == "plz" {
                    normTokens.append("please")
                    continue
                }
                if low.hasSuffix("am") || low.hasSuffix("pm") {
                    dueParts.append(low)
                    normTokens.append(tok)
                    continue
                }
                normTokens.append(tok)
                titleTokens.append(tok)
            }
            let normalized = normTokens.joined(separator: " ")
            let title = titleTokens.isEmpty ? (normalized.isEmpty ? "Quick reminder" : normalized) : titleTokens.joined(separator: " ")
            let dueHint = dueParts.isEmpty ? "today" : dueParts.joined(separator: " ")
            let itemId = "rem_\(nextSeq)"; nextSeq += 1
            tip = "Tip: Log amounts or times in quick shorthand—Selfware tidies them locally without blaming."
            let item = CoachReminderItem(
                itemId: itemId,
                title: title,
                dueHint: dueHint,
                locationHint: locationHint,
                amountHint: amountHint,
                category: normalized.lowercased().contains("dentist") ? "health" : "general",
                status: .active,
                snoozeCount: 0,
                snoozedUntilHint: nil,
                betterWayTip: tip
            )
            items.append(item)
            parsed = MessyInputParseResult(
                rawSanitized: san.sanitizedBody,
                normalizedText: normalized,
                title: item.title,
                dueHint: item.dueHint,
                locationHint: item.locationHint,
                amountHint: item.amountHint,
                category: item.category,
                correctionsApplied: [],
                strippedScalars: san.strippedScalars + san.normalizedBrackets
            )
            primary = String("Saved '\(item.title)' (\(item.dueHint)).".prefix(InvisibleForcesBridgeConstants.maxPrimaryReplyChars))
            detail = String(tip.prefix(InvisibleForcesBridgeConstants.maxDetailCardChars))
            chips = ["Snooze 15m", "Snooze 1h", "Tomorrow", "Undo"]
        case .snooze(let itemId, let preset):
            guard let idx = items.firstIndex(where: { $0.itemId == itemId }) else {
                throw SelfwareCoreError.backendError("coach reminder item '\(itemId)' not found")
            }
            let actionId = "act_\(nextActionSeq)"; nextActionSeq += 1
            undoStack.append((actionId, "snooze \(itemId)", items))
            let prev = items[idx]
            tip = "Tip: Shrink the first step to 2 minutes if you snooze again."
            items[idx] = CoachReminderItem(
                itemId: prev.itemId,
                title: prev.title,
                dueHint: prev.dueHint,
                locationHint: prev.locationHint,
                amountHint: prev.amountHint,
                category: prev.category,
                status: .snoozed,
                snoozeCount: prev.snoozeCount + 1,
                snoozedUntilHint: preset,
                betterWayTip: tip
            )
            primary = "Snoozed '\(prev.title)' for \(preset)."
            detail = tip
            chips = ["Complete", "Undo", "Cancel"]
        case .complete(let itemId):
            guard let idx = items.firstIndex(where: { $0.itemId == itemId }) else {
                throw SelfwareCoreError.backendError("coach reminder item '\(itemId)' not found")
            }
            let actionId = "act_\(nextActionSeq)"; nextActionSeq += 1
            undoStack.append((actionId, "complete \(itemId)", items))
            let prev = items[idx]
            tip = "Tip: Nice momentum—celebrate small wins."
            items[idx] = CoachReminderItem(
                itemId: prev.itemId,
                title: prev.title,
                dueHint: prev.dueHint,
                locationHint: prev.locationHint,
                amountHint: prev.amountHint,
                category: prev.category,
                status: .completed,
                snoozeCount: prev.snoozeCount,
                snoozedUntilHint: prev.snoozedUntilHint,
                betterWayTip: tip
            )
            primary = "Completed '\(prev.title)'."
            detail = tip
            chips = ["Undo", "List"]
        case .cancel(let itemId):
            guard let idx = items.firstIndex(where: { $0.itemId == itemId }) else {
                throw SelfwareCoreError.backendError("coach reminder item '\(itemId)' not found")
            }
            let actionId = "act_\(nextActionSeq)"; nextActionSeq += 1
            undoStack.append((actionId, "cancel \(itemId)", items))
            let prev = items[idx]
            tip = "Tip: Tap Undo anytime if cancelled by mistake."
            items[idx] = CoachReminderItem(
                itemId: prev.itemId,
                title: prev.title,
                dueHint: prev.dueHint,
                locationHint: prev.locationHint,
                amountHint: prev.amountHint,
                category: prev.category,
                status: .cancelled,
                snoozeCount: prev.snoozeCount,
                snoozedUntilHint: prev.snoozedUntilHint,
                betterWayTip: tip
            )
            primary = "Cancelled '\(prev.title)'."
            detail = tip
            chips = ["Undo", "List"]
        case .list:
            tip = "Tip: Use 1-tap snooze or Undo anytime—nothing leaves this device."
            primary = "\(items.count) reminder(s) on-device."
            detail = tip
            chips = ["Snooze 15m", "Snooze 1h", "Undo"]
        }

        return SmartCoachTurnResponse(
            ok: true,
            primaryReply: primary,
            detailCard: detail,
            quickChips: Array(chips.prefix(InvisibleForcesBridgeConstants.maxQuickChips)),
            betterWayTip: tip,
            parsedInput: parsed,
            items: items,
            undoDepth: undoStack.count,
            latestActionId: undoStack.last?.actionId,
            persistenceMode: mode,
            persistedToVault: mode == .standardEncryptedVault,
            cloudEgressBytes: 0,
            nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer
        )
    }

    public func undo() throws -> SmartCoachTurnResponse {
        lock.lock()
        defer { lock.unlock() }
        guard let snap = undoStack.popLast() else {
            throw SelfwareCoreError.backendError("nothing to undo in coach history")
        }
        items = snap.items
        let tip = "Tip: One-tap Undo restored your previous state cleanly."
        return SmartCoachTurnResponse(
            ok: true,
            primaryReply: "Undid '\(snap.desc)' (\(snap.actionId)).",
            detailCard: tip,
            quickChips: ["List", "Snooze 15m"],
            betterWayTip: tip,
            parsedInput: nil,
            items: items,
            undoDepth: undoStack.count,
            latestActionId: undoStack.last?.actionId,
            persistenceMode: mode,
            persistedToVault: mode == .standardEncryptedVault,
            cloudEgressBytes: 0,
            nonDiagnosticDisclaimer: InvisibleForcesBridgeConstants.nonDiagnosticDisclaimer
        )
    }

    public func burnVolatile() {
        lock.lock()
        defer { lock.unlock() }
        items.removeAll()
        undoStack.removeAll()
    }
}
