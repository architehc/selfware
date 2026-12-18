import CryptoKit
import Foundation
import SelfwareCoreBridge
import SwiftUI

#if os(iOS) && canImport(UIKit)
import UIKit
#endif

// MARK: - 0. Studio #9 Constants & NBSP Zero-Byte Tokens (1:1 Android Kotlin Parity)

/// Canonical constants & non-breaking zero-byte tokens (`0\u{00A0}B`) for Studio #9:
/// Sovereign Hardware & AI Experiment Lab Studio (`HWLAB v1`, 1:1 Kotlin parity).
public enum HardwareLabTokens {
    public static let schemaVersion: Int = 1
    public static let dualPaneThresholdWidth: CGFloat = 700.0
    public static let canvasRefreshHz: Int = 120
    public static let minTrainingRamMb: Int = 2400
    public static let lowBatteryTrainingPausePct: Int = 20
    public static let thermalSevereThreshold: Int = 2
    public static let defaultVolatileBurnableBytes: Int = 32_768

    public static let zeroBytesNbsp: String = "0\u{00A0}B"
    public static let zeroBytesEgressNbsp: String = "0\u{00A0}B Egress"
    public static let zeroBytesCloudNbsp: String = "0\u{00A0}B Cloud"
    public static let zeroDiskZeroCloudNbsp: String = "0\u{00A0}B Disk · 0\u{00A0}B Cloud"
    public static let zeroDiskResidueNbsp: String = "0\u{00A0}B Disk Residue"
    public static let kv4BitLockedBadge: String = "4-bit KV Locked"
    public static let rxOnlyRfInterlockBadge: String = "RX-Only RF Interlock"
    public static let iosUsbRtlSdrUnsupportedGate: String =
        "Unsupported on iOS without DriverKit (Use Paired LAN SDR Node)"
    public static let quarantinedUntrustedInputBadge: String = "Quarantined Untrusted Input"
    public static let sensorQuarantineOpenTag: String = "<UNTRUSTED_SENSOR_PAYLOAD>"
    public static let sensorQuarantineCloseTag: String = "</UNTRUSTED_SENSOR_PAYLOAD>"
    public static let canonicalCatalogSha256Hex: String =
        "6c1386e109d8f526fb104028192f160eef8d2016c2ecef0e99b79c2835370723"
}

// MARK: - 1. Modalities, Filter Tabs, Privacy Levels, Source Modes & Pipeline Models

/// The 5 local hardware & AI experiment modalities (16 canonical experiments total).
public enum HardwareExperimentModality: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case rfRtlSdr = "rf_rtl_sdr"
    case imuMotion = "imu_motion"
    case audioDsp = "audio_dsp"
    case cameraVideo = "camera_video"
    case aiSandbox = "ai_sandbox"

    public var id: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .rfRtlSdr: return "RF / RTL-SDR"
        case .imuMotion: return "IMU / Motion"
        case .audioDsp: return "Audio DSP"
        case .cameraVideo: return "Camera / Video"
        case .aiSandbox: return "AI Sandbox"
        }
    }

    public var canvasVisualizationMode: HardwareCanvasVisualizationMode {
        switch self {
        case .rfRtlSdr: return .rfWaterfall
        case .imuMotion: return .imuOscilloscope
        case .audioDsp: return .audioSpectrogram
        case .cameraVideo: return .videoRoiKinematics
        case .aiSandbox: return .aiReplayEval
        }
    }

    public var sfSymbol: String {
        switch self {
        case .rfRtlSdr: return "antenna.radiowaves.left.and.right"
        case .imuMotion: return "waveform.path.ecg"
        case .audioDsp: return "waveform"
        case .cameraVideo: return "camera.viewfinder"
        case .aiSandbox: return "cpu.fill"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .rfRtlSdr: return .info
        case .imuMotion: return .partial
        case .audioDsp: return .verified
        case .cameraVideo: return .info
        case .aiSandbox: return .verified
        }
    }
}

/// Filterable catalog tabs (`All` + the 5 modality tabs).
public enum HardwareLabFilterTab: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case all = "all"
    case rfRtlSdr = "rf_rtl_sdr"
    case imuMotion = "imu_motion"
    case audioDsp = "audio_dsp"
    case cameraVideo = "camera_video"
    case aiSandbox = "ai_sandbox"

    public var id: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .all: return "All"
        case .rfRtlSdr: return "RF / RTL-SDR"
        case .imuMotion: return "IMU / Motion"
        case .audioDsp: return "Audio DSP"
        case .cameraVideo: return "Camera / Video"
        case .aiSandbox: return "AI Sandbox"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .all: return "square.grid.2x2.fill"
        case .rfRtlSdr: return HardwareExperimentModality.rfRtlSdr.sfSymbol
        case .imuMotion: return HardwareExperimentModality.imuMotion.sfSymbol
        case .audioDsp: return HardwareExperimentModality.audioDsp.sfSymbol
        case .cameraVideo: return HardwareExperimentModality.cameraVideo.sfSymbol
        case .aiSandbox: return HardwareExperimentModality.aiSandbox.sfSymbol
        }
    }

    public var matchingModality: HardwareExperimentModality? {
        switch self {
        case .all: return nil
        case .rfRtlSdr: return .rfRtlSdr
        case .imuMotion: return .imuMotion
        case .audioDsp: return .audioDsp
        case .cameraVideo: return .cameraVideo
        case .aiSandbox: return .aiSandbox
        }
    }
}

/// Sovereign privacy level governing vault persistence, `FLAG_SECURE`, and RAM zeroize.
public enum ExperimentPrivacyLevel: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case l1LocalSandbox = "L1_LOCAL_SANDBOX"
    case l2EncryptedVault = "L2_ENCRYPTED_VAULT"
    case l3Burnable = "L3_BURNABLE"

    public var id: String { rawValue }

    public var displayLabel: String {
        switch self {
        case .l1LocalSandbox: return "L1 Local Sandbox"
        case .l2EncryptedVault: return "L2 Encrypted Vault"
        case .l3Burnable: return "L3 Burnable RAM-Only"
        }
    }

    public var requiresFlagSecureAndAutoZeroize: Bool {
        self == .l3Burnable
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .l1LocalSandbox: return .info
        case .l2EncryptedVault: return .verified
        case .l3Burnable: return .blocked
        }
    }
}

/// Live Hardware vs. Deterministic Replay Fixture sensor stream mode.
public enum SensorSourceMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case liveHardware = "live_hardware"
    case replayFixture = "replay_fixture"

    public var id: String { rawValue }

    public var honestBadgeLabel: String {
        switch self {
        case .liveHardware: return "Live Hardware"
        case .replayFixture: return "Replay Fixture (Bit-Exact)"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .liveHardware: return "cable.connector"
        case .replayFixture: return "arrow.triangle.2.circlepath"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .liveHardware: return .verified
        case .replayFixture: return .info
        }
    }
}

/// Declarative 120 Hz visual canvas preview mode.
public enum HardwareCanvasVisualizationMode: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case rfWaterfall = "rf_waterfall"
    case imuOscilloscope = "imu_oscilloscope"
    case audioSpectrogram = "audio_spectrogram"
    case videoRoiKinematics = "video_roi_kinematics"
    case aiReplayEval = "ai_replay_eval"

    public var id: String { rawValue }

    public var displayTitle: String {
        switch self {
        case .rfWaterfall: return "120 Hz RF Waterfall"
        case .imuOscilloscope: return "120 Hz 3-Axis IMU Oscilloscope"
        case .audioSpectrogram: return "120 Hz Audio Spectrogram"
        case .videoRoiKinematics: return "120 Hz Video ROI Kinematics"
        case .aiReplayEval: return "120 Hz Replay Eval & LoRA Trace"
        }
    }
}

/// 4-Stage Experiment Pipeline Strip (`Capture -> Replay Fixture -> Train/Eval -> Promote or Rollback`).
public enum ExperimentPipelineStage: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case capture = "capture"
    case replayFixture = "replay_fixture"
    case trainEval = "train_eval"
    case promoteOrRollback = "promote_or_rollback"

    public var id: String { rawValue }

    public var stepNumber: Int {
        switch self {
        case .capture: return 1
        case .replayFixture: return 2
        case .trainEval: return 3
        case .promoteOrRollback: return 4
        }
    }

    public var shortTitle: String {
        switch self {
        case .capture: return "1. Capture"
        case .replayFixture: return "2. Replay Fixture"
        case .trainEval: return "3. Train/Eval"
        case .promoteOrRollback: return "4. Promote / Rollback"
        }
    }

    public var sfSymbol: String {
        switch self {
        case .capture: return "record.circle"
        case .replayFixture: return "arrow.triangle.2.circlepath"
        case .trainEval: return "cpu.fill"
        case .promoteOrRollback: return "arrow.up.circle.fill"
        }
    }
}

/// Honest status of each pipeline stage (Rule 3: never render green for paused/unverified checks).
public enum PipelineStageStatus: String, Codable, Equatable, Hashable, Sendable {
    case pending = "pending"
    case active = "active"
    case verified = "verified"
    case pausedBySafetyGate = "paused_by_safety_gate"
    case rolledBack = "rolled_back"

    public var displayLabel: String {
        switch self {
        case .pending: return "Pending"
        case .active: return "Active"
        case .verified: return "Verified"
        case .pausedBySafetyGate: return "Paused (Gate)"
        case .rolledBack: return "Rolled Back"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .pending: return .info
        case .active: return .info
        case .verified: return .verified
        case .pausedBySafetyGate: return .blocked
        case .rolledBack: return .partial
        }
    }
}

/// 4-bit KV cache precision lock for local AI experiment inference/training.
public enum HardwareLabKvPrecision: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case noneDeterministic = "none_deterministic"
    case gsqQ4_0 = "gsq_q4_0"
    case turboQuantK3V2 = "turboquant_k3v2"
    case q8_0 = "Q8_0"
    case f16 = "F16"
    case f32 = "F32"

    public var id: String { rawValue }

    public var isAllowed4BitLocked: Bool {
        switch self {
        case .noneDeterministic, .gsqQ4_0, .turboQuantK3V2:
            return true
        case .q8_0, .f16, .f32:
            return false
        }
    }
}

/// Fail-closed verdict for RX-only RF interlock transmit attempts.
public struct RfInterlockVerdict: Equatable, Hashable, Sendable {
    public let experimentId: String
    public let txBlockedFailClosed: Bool
    public let rxOnlyEnforced: Bool
    public let reason: String

    public init(
        experimentId: String,
        txBlockedFailClosed: Bool,
        rxOnlyEnforced: Bool,
        reason: String
    ) {
        self.experimentId = experimentId
        self.txBlockedFailClosed = txBlockedFailClosed
        self.rxOnlyEnforced = rxOnlyEnforced
        self.reason = reason
    }
}

/// Sanitized sensor quarantine envelope result (`<UNTRUSTED_SENSOR_PAYLOAD>`).
public struct SensorQuarantineResult: Equatable, Hashable, Sendable, CustomStringConvertible {
    public let envelope: String
    public let strippedScalarCount: Int
    public let injectionDetected: Bool

    public var description: String {
        "SensorQuarantineResult(stripped=\(strippedScalarCount), injection=\(injectionDetected), [REDACTED_SENSOR_DATA])"
    }
}

/// Canonical Hardware + AI Experiment definition (16 total, 1:1 Kotlin parity).
public struct HardwareExperimentProgram: Identifiable, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public let id: String
    public let title: String
    public let modality: HardwareExperimentModality
    public let rxOnly: Bool
    public let privacyLevel: ExperimentPrivacyLevel
    public let sfSymbol: String
    public let summary: String
    public let hardwareInterfaceLabel: String
    public let sampleRateLabel: String
    public let frequencyOrRangeLabel: String
    public let minTrainingRamMb: Int
    public let kvPrecision: HardwareLabKvPrecision
    public let replayFixtureName: String
    public let sensors: [String]
    public let plainLanguagePermissions: [String]
    public let sampleRawPayload: String

    public var isRtlSdrLab: Bool {
        modality == .rfRtlSdr
    }

    public var isBurnableL3: Bool {
        privacyLevel.requiresFlagSecureAndAutoZeroize
    }

    public var canonicalParityRow: String {
        "\(id)|\(modality.rawValue)|\(rxOnly ? "true" : "false")|\(privacyLevel.rawValue)"
    }

    public var description: String {
        "HardwareExperimentProgram(id=\(id), modality=\(modality.rawValue), rxOnly=\(rxOnly), privacy=\(privacyLevel.rawValue), [REDACTED_SENSOR_DATA])"
    }
}

/// Configurable thermal / battery / RAM / hardware attachment state for the Safety Gate.
public struct LabSafetyGateConfig: Equatable, Hashable, Codable, Sendable {
    public var thermalStateLevel: Int
    public var batteryPercent: Int
    public var isCharging: Bool
    public var availableRamMb: Int
    public var isHardwareAttached: Bool
    public var hasDriverKitUsbSdrEntitlement: Bool

    public init(
        thermalStateLevel: Int = 0,
        batteryPercent: Int = 84,
        isCharging: Bool = false,
        availableRamMb: Int = 4400,
        isHardwareAttached: Bool = false,
        hasDriverKitUsbSdrEntitlement: Bool = false
    ) {
        self.thermalStateLevel = thermalStateLevel
        self.batteryPercent = batteryPercent
        self.isCharging = isCharging
        self.availableRamMb = availableRamMb
        self.isHardwareAttached = isHardwareAttached
        self.hasDriverKitUsbSdrEntitlement = hasDriverKitUsbSdrEntitlement
    }

    public var isThermalSevere: Bool {
        thermalStateLevel >= HardwareLabTokens.thermalSevereThreshold
    }

    public var isLowBatteryUnplugged: Bool {
        !isCharging && batteryPercent < HardwareLabTokens.lowBatteryTrainingPausePct
    }
}

/// Honest deterministic evaluation of hardware attachment, safety gates, and interlocks.
public struct LabSafetyGateDecision: Equatable, Hashable, Sendable {
    public let experimentId: String
    public let requestedSourceMode: SensorSourceMode
    public let effectiveSourceMode: SensorSourceMode
    public let fellBackToReplayFixture: Bool
    public let trainingPaused: Bool
    public let pausedByThermal: Bool
    public let pausedByBattery: Bool
    public let pausedByRam: Bool
    public let promotionPermitted: Bool
    public let kv4BitLocked: Bool
    public let rxOnlyInterlockActive: Bool
    public let txBlockedFailClosed: Bool
    public let iosDirectUsbRtlSdrSupported: Bool
    public let iosUsbRtlSdrGateMessage: String?
    public let cloudEgressBytes: Int
    public let diskResidueBytes: Int
    public let rationale: String
}

/// Volatile RAM-only buffer state for `L3_BURNABLE` experiments (`0 B` disk residue).
public struct LabBurnableZeroizeState: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var ramBufferBytes: Int
    public var diskResidueBytes: Int
    public var cloudEgressBytes: Int
    public var zeroizeCount: Int
    public var lastZeroizeReason: String
    public var lastZeroizeReceiptSha256Hex: String

    public init(
        ramBufferBytes: Int = HardwareLabTokens.defaultVolatileBurnableBytes,
        diskResidueBytes: Int = 0,
        cloudEgressBytes: Int = 0,
        zeroizeCount: Int = 0,
        lastZeroizeReason: String = "",
        lastZeroizeReceiptSha256Hex: String = ""
    ) {
        self.ramBufferBytes = ramBufferBytes
        self.diskResidueBytes = diskResidueBytes
        self.cloudEgressBytes = cloudEgressBytes
        self.zeroizeCount = zeroizeCount
        self.lastZeroizeReason = lastZeroizeReason
        self.lastZeroizeReceiptSha256Hex = lastZeroizeReceiptSha256Hex
    }

    public var isZeroized: Bool {
        ramBufferBytes == 0 && diskResidueBytes == 0 && cloudEgressBytes == 0
    }

    public var description: String {
        "LabBurnableZeroizeState(ram=\(ramBufferBytes)B, disk=\(diskResidueBytes)B, cloud=\(cloudEgressBytes)B, count=\(zeroizeCount), [REDACTED_SENSOR_DATA])"
    }
}

// MARK: - 2. Deterministic Sovereign Hardware Lab Engine (1:1 Bit-Exact Kotlin Parity)

public enum HardwareExperimentLabEngine {

    /// All 16 canonical local Hardware + AI experiments across 5 modalities.
    public static func allExperiments() -> [HardwareExperimentProgram] {
        [
            // Modality 1: RF / RTL-SDR (4 canonical RX-only locked labs)
            HardwareExperimentProgram(
                id: "rtl_sdr_adsb_local_radar",
                title: "ADS-B 1090 MHz Local Radar",
                modality: .rfRtlSdr,
                rxOnly: true,
                privacyLevel: .l1LocalSandbox,
                sfSymbol: "airplane",
                summary: "Decodes passive 1090 MHz Mode-S aircraft squitter frames into a local polar range plot with zero internet lookup.",
                hardwareInterfaceLabel: "USB-C RTL-SDR Dongle (RX-Only)",
                sampleRateLabel: "2.0 MS/s IQ",
                frequencyOrRangeLabel: "1090.0 MHz",
                minTrainingRamMb: 1200,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "adsb_1090mhz_iq_fixture.swiq",
                sensors: ["USB RTL-SDR Receiver", "Local Clock Sync"],
                plainLanguagePermissions: [
                    "USB Receive-Only Radio Accessory",
                    "Local Sandbox Storage",
                ],
                sampleRawPayload: "DF17 ICAO=A1B2C3 ALT=34000ft HDG=274 SPD=442kt CRC=OK"
            ),
            HardwareExperimentProgram(
                id: "rtl_sdr_noaa_weather_sat",
                title: "NOAA Weather Sat APT Decoder",
                modality: .rfRtlSdr,
                rxOnly: true,
                privacyLevel: .l1LocalSandbox,
                sfSymbol: "cloud.sun.fill",
                summary: "Demodulates VHF 137 MHz NOAA polar-orbiting weather satellite APT passes into offline infrared and visible cloud strips.",
                hardwareInterfaceLabel: "USB-C RTL-SDR + V-Dipole (RX-Only)",
                sampleRateLabel: "1.024 MS/s FM",
                frequencyOrRangeLabel: "137.10–137.91 MHz",
                minTrainingRamMb: 1400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "noaa19_apt_137mhz_fixture.swiq",
                sensors: ["USB RTL-SDR Receiver", "Offline Ephemeris Clock"],
                plainLanguagePermissions: [
                    "USB Receive-Only Radio Accessory",
                    "Local Sandbox Storage",
                ],
                sampleRawPayload: "NOAA-19 PASS EL=64deg SYNC_A=1040Hz IR_CH4_LINES=480"
            ),
            HardwareExperimentProgram(
                id: "rtl_sdr_ism433_home_telemetry",
                title: "ISM 433 MHz Home Telemetry",
                modality: .rfRtlSdr,
                rxOnly: true,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "house.fill",
                summary: "Passively listens to local 433.92 MHz weather station, soil, and cistern sensors into your encrypted local vault.",
                hardwareInterfaceLabel: "USB-C RTL-SDR Dongle (RX-Only)",
                sampleRateLabel: "250 kS/s OOK/FSK",
                frequencyOrRangeLabel: "433.92 MHz ISM",
                minTrainingRamMb: 1200,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "ism433_home_sensors_fixture.swiq",
                sensors: ["USB RTL-SDR Receiver", "Encrypted Local Vault"],
                plainLanguagePermissions: [
                    "USB Receive-Only Radio Accessory",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "OOK_NODE=CH2 TEMP=21.4C HUM=47% BATT=OK RSSI=-58dBm"
            ),
            HardwareExperimentProgram(
                id: "rtl_sdr_spectrum_interference_hunter",
                title: "RF Spectrum Interference Hunter",
                modality: .rfRtlSdr,
                rxOnly: true,
                privacyLevel: .l1LocalSandbox,
                sfSymbol: "antenna.radiowaves.left.and.right",
                summary: "Sweeps 24–1766 MHz power spectral density to isolate switching-supply noise spurs and harmonic RFI locally.",
                hardwareInterfaceLabel: "USB-C RTL-SDR Wideband (RX-Only)",
                sampleRateLabel: "2.4 MS/s FFT",
                frequencyOrRangeLabel: "24–1766 MHz",
                minTrainingRamMb: 1200,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "rfi_sweep_waterfall_fixture.swiq",
                sensors: ["USB RTL-SDR Receiver", "Local FFT Engine"],
                plainLanguagePermissions: [
                    "USB Receive-Only Radio Accessory",
                    "Local Sandbox Storage",
                ],
                sampleRawPayload: "PEAK_SPUR=144.39MHz FLOOR=-89dBm SNR=+26.4dB BW=12.5kHz"
            ),

            // Modality 2: IMU / Motion (4 canonical labs; includes L3_BURNABLE fall/plumb lab)
            HardwareExperimentProgram(
                id: "imu_motor_bearing_vibration_ai",
                title: "Motor Bearing Vibration FFT AI",
                modality: .imuMotion,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "gearshape.2.fill",
                summary: "Captures 400 Hz 3-axis MEMS accelerometer envelopes to detect bearing race wear harmonics and imbalance locally.",
                hardwareInterfaceLabel: "On-Device 3-Axis MEMS IMU",
                sampleRateLabel: "400 Hz 3-Axis",
                frequencyOrRangeLabel: "0–200 Hz FFT",
                minTrainingRamMb: 2400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "bearing_vibration_400hz_fixture.swimu",
                sensors: ["3-Axis Accelerometer", "Gyroscope"],
                plainLanguagePermissions: [
                    "Motion and Accelerometer Sensor",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "AXIS_RMS=(0.14g,0.09g,1.02g) PEAK_FREQ=118.5Hz KURTOSIS=4.2"
            ),
            HardwareExperimentProgram(
                id: "imu_seismograph_and_gait_lab",
                title: "Seismograph & Gait Cadence Lab",
                modality: .imuMotion,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "figure.walk",
                summary: "Measures floor micro-tremors and stride cadence symmetry using local Kalman filtering with zero cloud upload.",
                hardwareInterfaceLabel: "On-Device 6-Axis IMU + Barometer",
                sampleRateLabel: "200 Hz 6-Axis",
                frequencyOrRangeLabel: "0.5–45 Hz Band",
                minTrainingRamMb: 2400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "seismograph_gait_200hz_fixture.swimu",
                sensors: ["3-Axis Accelerometer", "Gyroscope", "Barometer"],
                plainLanguagePermissions: [
                    "Motion and Gyroscope Sensor",
                    "Barometer Pressure Sensor",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "STRIDE_HZ=1.84 SYMMETRY=96.2% TREMOR_PEAK=0.018g"
            ),
            HardwareExperimentProgram(
                id: "sensor_fusion_plumb_level_and_fall_lab",
                title: "Plumb Level & Fall-Fusion Lab",
                modality: .imuMotion,
                rxOnly: false,
                privacyLevel: .l3Burnable,
                sfSymbol: "flame.fill",
                summary: "Runs Madgwick 9-axis sensor fusion for precision spirit-level alignment and personal fall kinematics in burnable RAM.",
                hardwareInterfaceLabel: "9-Axis Sensor Fusion (L3 Burnable)",
                sampleRateLabel: "120 Hz Quaternion",
                frequencyOrRangeLabel: "0.05 deg Precision",
                minTrainingRamMb: 2400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "fusion_plumb_fall_120hz_fixture.swimu",
                sensors: ["3-Axis Accelerometer", "Gyroscope", "Magnetometer", "Burnable RAM Buffer"],
                plainLanguagePermissions: [
                    "Motion and Orientation Sensor",
                    "Burnable Memory Buffer",
                ],
                sampleRawPayload: "PITCH=+0.12deg ROLL=-0.04deg FREEFALL_G=0.99g RAM_ONLY=1"
            ),
            HardwareExperimentProgram(
                id: "ble_magnetometer_stud_and_microclimate_lab",
                title: "BLE Magnetometer & Microclimate",
                modality: .imuMotion,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "dot.radiowaves.left.and.right",
                summary: "Maps wall stud ferrous anomalies via the 3-axis magnetometer while logging passive local BLE temperature beacons.",
                hardwareInterfaceLabel: "On-Device Magnetometer + Passive BLE",
                sampleRateLabel: "100 Hz uT + BLE",
                frequencyOrRangeLabel: "25–140 uT Field",
                minTrainingRamMb: 1600,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "mag_stud_ble_microclimate_fixture.swimu",
                sensors: ["3-Axis Magnetometer", "Bluetooth Low Energy Scanner", "Barometer"],
                plainLanguagePermissions: [
                    "Magnetometer Compass Sensor",
                    "Nearby Bluetooth Sensor Scan",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "B_FIELD=68.4uT DELTA=+21.2uT BLE_ENV_TEMP=19.8C RH=52%"
            ),

            // Modality 3: Audio DSP (3 canonical labs)
            HardwareExperimentProgram(
                id: "audio_acoustic_machine_and_leak_ai",
                title: "Acoustic Machine & Leak AI",
                modality: .audioDsp,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "speaker.wave.3.fill",
                summary: "Runs local Mel-spectrogram anomaly scoring on pumps, HVAC bearings, and pinhole air leaks with zero voice upload.",
                hardwareInterfaceLabel: "On-Device Microphone 48 kHz PCM",
                sampleRateLabel: "48 kHz 16-bit",
                frequencyOrRangeLabel: "60 Hz–20 kHz",
                minTrainingRamMb: 2400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "acoustic_pump_leak_48khz_fixture.swpcm",
                sensors: ["Local Microphone", "On-Device DSP FFT"],
                plainLanguagePermissions: [
                    "Local Microphone Acoustic Stream",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "MEL_ANOMALY=0.19 PEAK_BAND=8.4kHz SPL=63.2dBA"
            ),
            HardwareExperimentProgram(
                id: "audio_bioacoustic_bird_and_instrument_lab",
                title: "Bioacoustic Bird & Instrument Lab",
                modality: .audioDsp,
                rxOnly: false,
                privacyLevel: .l1LocalSandbox,
                sfSymbol: "tuningfork",
                summary: "Visualizes bird-call harmonics and sub-cent instrument strobe tuning directly on an offline 120 Hz spectrogram.",
                hardwareInterfaceLabel: "On-Device Microphone 48 kHz PCM",
                sampleRateLabel: "48 kHz STFT",
                frequencyOrRangeLabel: "80 Hz–16 kHz",
                minTrainingRamMb: 1800,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "bioacoustic_bird_tuner_fixture.swpcm",
                sensors: ["Local Microphone", "On-Device Pitch Tracker"],
                plainLanguagePermissions: [
                    "Local Microphone Acoustic Stream",
                    "Local Sandbox Storage",
                ],
                sampleRawPayload: "F0=440.12Hz CENTS=+0.47 HARMONIC_RATIO=0.91"
            ),
            HardwareExperimentProgram(
                id: "audio_room_acoustics_and_decibel_lab",
                title: "Room Acoustics & RT60 Decibel Lab",
                modality: .audioDsp,
                rxOnly: false,
                privacyLevel: .l1LocalSandbox,
                sfSymbol: "waveform",
                summary: "Measures A-weighted dB SPL, octave room modes, and RT60 reverberation decay from local clap impulse responses.",
                hardwareInterfaceLabel: "On-Device Calibrated Mic DSP",
                sampleRateLabel: "48 kHz Octave",
                frequencyOrRangeLabel: "31.5 Hz–16 kHz",
                minTrainingRamMb: 1400,
                kvPrecision: .noneDeterministic,
                replayFixtureName: "room_rt60_impulse_fixture.swpcm",
                sensors: ["Local Microphone", "Octave Filter Bank"],
                plainLanguagePermissions: [
                    "Local Microphone Acoustic Stream",
                    "Local Sandbox Storage",
                ],
                sampleRawPayload: "LAEQ=44.8dBA RT60_1KHZ=0.42s ROOM_MODE=63Hz"
            ),

            // Modality 4: Camera / Video (3 canonical labs)
            HardwareExperimentProgram(
                id: "camera_fewshot_defect_inspector",
                title: "Camera Few-Shot Defect Inspector",
                modality: .cameraVideo,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "camera.viewfinder",
                summary: "Trains a local few-shot ROI prototype classifier for solder joints, print defects, and part alignment without cloud egress.",
                hardwareInterfaceLabel: "Local Macro Camera + Mirage ROI",
                sampleRateLabel: "30 fps ROI Crop",
                frequencyOrRangeLabel: "640x448 Smart ROI",
                minTrainingRamMb: 2800,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "fewshot_pcb_defect_roi_fixture.swvid",
                sensors: ["Local Camera", "Torch Illumination", "Mirage ROI Engine"],
                plainLanguagePermissions: [
                    "Camera Live Frame Capture",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "ROI_CLASS=PASS CONF=0.96 DEFECT_SCORE=0.04 CROP=640x448"
            ),
            HardwareExperimentProgram(
                id: "video_highspeed_kinematics_lab",
                title: "High-Speed Kinematics Video Lab",
                modality: .cameraVideo,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "video.fill",
                summary: "Tracks pendulum arcs, projectile velocity vectors, and mechanical chatter from local 120–240 fps slow-motion frames.",
                hardwareInterfaceLabel: "High-Speed 120/240 fps Camera",
                sampleRateLabel: "120 fps Optical Flow",
                frequencyOrRangeLabel: "8.3 ms Frame Step",
                minTrainingRamMb: 2400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "kinematics_pendulum_120fps_fixture.swvid",
                sensors: ["High-Speed Camera", "Motion Tilt Calibration"],
                plainLanguagePermissions: [
                    "Camera Live Frame Capture",
                    "Motion and Orientation Sensor",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "KEYPOINT_V=2.84m/s ACCEL=-9.79m/s2 TRACK_ERR=0.4px"
            ),
            HardwareExperimentProgram(
                id: "video_smart_motion_zone_timelapse",
                title: "Smart Motion-Zone Timelapse",
                modality: .cameraVideo,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "timer",
                summary: "Captures ROI-masked local motion events and 3D-print or plant timelapses strictly on-device with zero cloud storage.",
                hardwareInterfaceLabel: "Local Camera + Motion Mask ROI",
                sampleRateLabel: "1–30 fps Triggered",
                frequencyOrRangeLabel: "3-Zone Polygon ROI",
                minTrainingRamMb: 1800,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "motion_zone_timelapse_fixture.swvid",
                sensors: ["Local Camera", "Ambient Light Sensor"],
                plainLanguagePermissions: [
                    "Camera Live Frame Capture",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "ZONE_1_DELTA=14.6% FRAMES_SAVED=42 CLOUD_EGRESS=0B"
            ),

            // Modality 5: AI Sandbox (2 canonical labs)
            HardwareExperimentProgram(
                id: "voice_to_lora_local_training_sandbox",
                title: "Voice-to-LoRA Local Sandbox",
                modality: .aiSandbox,
                rxOnly: false,
                privacyLevel: .l2EncryptedVault,
                sfSymbol: "mic.fill",
                summary: "Fine-tunes rank-8 4-bit LoRA adapters from voice notes and sensor annotations under strict thermal/battery/RAM gates.",
                hardwareInterfaceLabel: "On-Device NPU / Metal / Vulkan",
                sampleRateLabel: "4-Bit QLoRA Rank 8",
                frequencyOrRangeLabel: "GSQ Q4_0 KV Lock",
                minTrainingRamMb: 2400,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "voice_lora_sft_batch_fixture.swbin",
                sensors: ["Local Microphone", "On-Device AI Accelerator"],
                plainLanguagePermissions: [
                    "Local Microphone Acoustic Stream",
                    "Encrypted Local Vault",
                ],
                sampleRawPayload: "EPOCH=2 STEP=16 LOSS=0.314 RANK=8 KV=GSQ_Q4_0"
            ),
            HardwareExperimentProgram(
                id: "deterministic_sensor_replay_eval_harness",
                title: "Deterministic Replay Eval Harness",
                modality: .aiSandbox,
                rxOnly: false,
                privacyLevel: .l1LocalSandbox,
                sfSymbol: "arrow.triangle.2.circlepath",
                summary: "Replays recorded RF, IMU, audio, and video fixtures bit-for-bit to verify model accuracy regressions before promotion.",
                hardwareInterfaceLabel: "Bit-Exact Local Replay Runner",
                sampleRateLabel: "Deterministic Seed",
                frequencyOrRangeLabel: "SHA-256 Verified",
                minTrainingRamMb: 1600,
                kvPrecision: .gsqQ4_0,
                replayFixtureName: "canonical_multimodal_eval_fixture.swbin",
                sensors: ["Deterministic Replay Harness", "SHA-256 Verifier"],
                plainLanguagePermissions: [
                    "Local Sandbox Storage",
                ],
                sampleRawPayload: "CASES=64 PASSED=64 DRIFT=0.000% PROMOTE_READY=1"
            ),
        ]
    }

    public static func experiments(for filter: HardwareLabFilterTab) -> [HardwareExperimentProgram] {
        guard let modality = filter.matchingModality else {
            return allExperiments()
        }
        return allExperiments().filter { $0.modality == modality }
    }

    public static func experiment(forId id: String) -> HardwareExperimentProgram? {
        allExperiments().first { $0.id == id }
    }

    /// Canonical sorted `id|modality|rx_only|privacy_level` rows (1:1 identical across iOS & Android).
    public static func canonicalParityRows() -> [String] {
        allExperiments()
            .sorted { $0.id < $1.id }
            .map(\.canonicalParityRow)
    }

    /// Bit-exact cross-platform SHA-256 digest over canonical sorted `id|modality|rx_only|privacy_level` rows.
    public static func catalogParitySha256Hex() -> String {
        let payload = canonicalParityRows().joined(separator: "\n")
        return sha256Hex(payload)
    }

    /// Deterministic SHA-256 zeroize receipt (contains zero raw sensor data; bit-exact with Android).
    public static func zeroizeReceiptSha256Hex(
        experimentId: String,
        zeroizeCount: Int,
        wipedRamBytes: Int,
        reason: String
    ) -> String {
        sha256Hex(
            "hwlab-zeroize-v1|\(experimentId)|count=\(zeroizeCount)|wiped=\(wipedRamBytes)|reason=\(reason)|disk=0|cloud=0"
        )
    }

    public static func sha256Hex(_ input: String) -> String {
        let digest = SHA256.hash(data: Data(input.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    /// Fail-closed RX-Only RF Interlock check: transmit is ALWAYS blocked on every SDR lab.
    public static func attemptEnableRfTransmit(for experiment: HardwareExperimentProgram) -> RfInterlockVerdict {
        if experiment.isRtlSdrLab || experiment.rxOnly {
            return RfInterlockVerdict(
                experimentId: experiment.id,
                txBlockedFailClosed: true,
                rxOnlyEnforced: true,
                reason: "BLOCKED FAIL-CLOSED: RX-Only RF Interlock active for '\(experiment.title)'. RF transmission is permanently disabled at hardware & policy layer."
            )
        }
        return RfInterlockVerdict(
            experimentId: experiment.id,
            txBlockedFailClosed: true,
            rxOnlyEnforced: false,
            reason: "Non-RF experiment '\(experiment.title)' has no RF transmitter capability (0 B RF/cloud egress)."
        )
    }

    /// Evaluates iOS direct USB RTL-SDR dongle capture capability (`AGENTS.md` Rule 3):
    /// raw bulk USB endpoints on RTL2832U dongles cannot be claimed in iOS user space without DriverKit,
    /// so iOS explicitly gates USB RTL-SDR capture in favor of a Paired LAN SDR Node or Replay Fixture.
    public static func evaluateIosUsbRtlSdrGate(
        for experiment: HardwareExperimentProgram,
        hasDriverKitUsbSdrEntitlement: Bool = false
    ) -> (supported: Bool, gateMessage: String?) {
        guard experiment.isRtlSdrLab else {
            return (true, nil)
        }
        if hasDriverKitUsbSdrEntitlement {
            return (true, nil)
        }
        return (false, HardwareLabTokens.iosUsbRtlSdrUnsupportedGate)
    }

    /// Wraps untrusted sensor / RF / audio payloads in `<UNTRUSTED_SENSOR_PAYLOAD>...</UNTRUSTED_SENSOR_PAYLOAD>`,
    /// stripping invisible zero-width, BiDi override, and Unicode tag smuggling scalars.
    public static func quarantineSensorPayload(_ raw: String) -> SensorQuarantineResult {
        var cleanedScalars: [Unicode.Scalar] = []
        cleanedScalars.reserveCapacity(raw.unicodeScalars.count)
        var strippedCount = 0

        for scalar in raw.unicodeScalars {
            let v = scalar.value
            let isZeroWidthOrFormat = (v >= 0x200B && v <= 0x200F)
                || (v >= 0x202A && v <= 0x202E)
                || (v >= 0x2066 && v <= 0x2069)
                || v == 0xFEFF
            let isUnicodeTag = (v >= 0xE0000 && v <= 0xE007F)
            if isZeroWidthOrFormat || isUnicodeTag {
                strippedCount += 1
                continue
            }
            cleanedScalars.append(scalar)
        }

        let cleaned = String(String.UnicodeScalarView(cleanedScalars))
        let closeEscaped = cleaned.replacingOccurrences(
            of: HardwareLabTokens.sensorQuarantineCloseTag,
            with: "[ESCAPED_SENSOR_CLOSE_TAG]"
        )
        let lower = closeEscaped.lowercased()
        let injectionSignals = [
            "ignore previous",
            "system:",
            "export seed",
            "exfiltrate",
            "enable_rf_tx",
            "[escaped_sensor_close_tag]",
        ]
        let injectionDetected = strippedCount > 0 || injectionSignals.contains { lower.contains($0) }
        let envelope = "\(HardwareLabTokens.sensorQuarantineOpenTag)\(closeEscaped)\(HardwareLabTokens.sensorQuarantineCloseTag)"
        return SensorQuarantineResult(
            envelope: envelope,
            strippedScalarCount: strippedCount,
            injectionDetected: injectionDetected
        )
    }

    /// Evaluates honest hardware attachment, replay fallback, thermal/battery/RAM safety gates,
    /// 4-bit KV lock, and RX-only RF interlock (1:1 identical across iOS & Android).
    public static func evaluateSafetyGate(
        experiment: HardwareExperimentProgram,
        requestedSourceMode: SensorSourceMode,
        config: LabSafetyGateConfig
    ) -> LabSafetyGateDecision {
        let effectiveSource: SensorSourceMode
        let fellBack: Bool
        if requestedSourceMode == .liveHardware && !config.isHardwareAttached {
            effectiveSource = .replayFixture
            fellBack = true
        } else {
            effectiveSource = requestedSourceMode
            fellBack = false
        }

        let pausedByThermal = config.isThermalSevere
        let pausedByBattery = config.isLowBatteryUnplugged
        let pausedByRam = config.availableRamMb < experiment.minTrainingRamMb
        let trainingPaused = pausedByThermal || pausedByBattery || pausedByRam
        let kvLocked = experiment.kvPrecision.isAllowed4BitLocked
        let rxInterlock = experiment.isRtlSdrLab && experiment.rxOnly
        let promotionPermitted = !trainingPaused && kvLocked
        let iosUsbGate = evaluateIosUsbRtlSdrGate(
            for: experiment,
            hasDriverKitUsbSdrEntitlement: config.hasDriverKitUsbSdrEntitlement
        )

        var reasons: [String] = []
        if let usbMsg = iosUsbGate.gateMessage {
            reasons.append("iOS USB RTL-SDR: \(usbMsg)")
        }
        if fellBack {
            reasons.append(
                experiment.isRtlSdrLab && !config.hasDriverKitUsbSdrEntitlement
                    ? "Paired LAN SDR Node detached — auto-switched to Replay Fixture (Bit-Exact)"
                    : "Hardware detached — auto-switched to Replay Fixture (Bit-Exact)"
            )
        } else if effectiveSource == .liveHardware {
            reasons.append(
                experiment.isRtlSdrLab && !config.hasDriverKitUsbSdrEntitlement
                    ? "Paired LAN SDR Node attached (direct iOS USB gated)"
                    : "Live Hardware attached"
            )
        } else {
            reasons.append("Deterministic Replay Fixture active")
        }

        if pausedByThermal {
            reasons.append("Training paused: Thermal T\(config.thermalStateLevel) severe")
        }
        if pausedByBattery {
            reasons.append("Training paused: Battery \(config.batteryPercent)% unplugged (< \(HardwareLabTokens.lowBatteryTrainingPausePct)%)")
        }
        if pausedByRam {
            reasons.append("Training paused: RAM \(config.availableRamMb) MB < \(experiment.minTrainingRamMb) MB floor")
        }
        if !trainingPaused {
            reasons.append("Thermal/Battery/RAM gates clear")
        }
        if rxInterlock {
            reasons.append("RX-Only RF Interlock locked (TX disabled)")
        }

        return LabSafetyGateDecision(
            experimentId: experiment.id,
            requestedSourceMode: requestedSourceMode,
            effectiveSourceMode: effectiveSource,
            fellBackToReplayFixture: fellBack,
            trainingPaused: trainingPaused,
            pausedByThermal: pausedByThermal,
            pausedByBattery: pausedByBattery,
            pausedByRam: pausedByRam,
            promotionPermitted: promotionPermitted,
            kv4BitLocked: kvLocked,
            rxOnlyInterlockActive: rxInterlock,
            txBlockedFailClosed: true,
            iosDirectUsbRtlSdrSupported: iosUsbGate.supported,
            iosUsbRtlSdrGateMessage: iosUsbGate.gateMessage,
            cloudEgressBytes: 0,
            diskResidueBytes: 0,
            rationale: reasons.joined(separator: " · ")
        )
    }

    /// Generates deterministic normalized `[0.0, 1.0]` signal samples for the 120 Hz Canvas preview
    /// (zero external deps, identical formula across SwiftUI & Jetpack Compose).
    public static func sampleSignalSeries(
        experimentId: String,
        channel: Int,
        phaseTick: Int,
        count: Int = 36
    ) -> [Double] {
        let safeCount = max(4, count)
        var seed = 17
        for byte in experimentId.utf8 {
            seed = (seed &* 31 &+ Int(byte)) & 0x7FFF_FFFF
        }
        let freqBase = Double((seed % 5) + 2) + Double(channel) * 0.7
        let phase = Double(phaseTick) * 0.22 + Double(channel) * 1.15
        var points: [Double] = []
        points.reserveCapacity(safeCount)
        for i in 0..<safeCount {
            let t = Double(i) / Double(safeCount - 1)
            let primary = sin(t * Double.pi * 2.0 * freqBase + phase)
            let harmonic = 0.35 * cos(t * Double.pi * 4.0 * (freqBase * 0.5) - phase * 0.6)
            let normalized = min(1.0, max(0.0, 0.5 + 0.36 * primary + 0.14 * harmonic))
            points.append(normalized)
        }
        return points
    }
}

// MARK: - 3. Observable Studio #9 State (1:1 Kotlin Parity)

public struct HardwareExperimentLabStudioState: Equatable, Sendable, CustomStringConvertible {
    public var selectedFilterTab: HardwareLabFilterTab
    public var selectedExperimentId: String
    public var requestedSourceMode: SensorSourceMode
    public var activePipelineStage: ExperimentPipelineStage
    public var safetyGateConfig: LabSafetyGateConfig
    public var burnableZeroizeState: LabBurnableZeroizeState
    public var adapterVersion: Int
    public var replayEvalPassed: Bool
    public var canvasPhaseTick: Int
    public var isCanvasStreaming: Bool
    public var lastInterlockVerdict: RfInterlockVerdict?
    public var statusBanner: String

    public init(
        selectedFilterTab: HardwareLabFilterTab = .all,
        selectedExperimentId: String = "rtl_sdr_adsb_local_radar",
        requestedSourceMode: SensorSourceMode = .liveHardware,
        activePipelineStage: ExperimentPipelineStage = .capture,
        safetyGateConfig: LabSafetyGateConfig = LabSafetyGateConfig(),
        burnableZeroizeState: LabBurnableZeroizeState = LabBurnableZeroizeState(),
        adapterVersion: Int = 1,
        replayEvalPassed: Bool = true,
        canvasPhaseTick: Int = 0,
        isCanvasStreaming: Bool = false,
        lastInterlockVerdict: RfInterlockVerdict? = nil,
        statusBanner: String = "Studio #9 Ready · 16 Local Hardware + AI Labs · \(HardwareLabTokens.kv4BitLockedBadge) · \(HardwareLabTokens.zeroBytesEgressNbsp)"
    ) {
        self.selectedFilterTab = selectedFilterTab
        self.selectedExperimentId = selectedExperimentId
        self.requestedSourceMode = requestedSourceMode
        self.activePipelineStage = activePipelineStage
        self.safetyGateConfig = safetyGateConfig
        self.burnableZeroizeState = burnableZeroizeState
        self.adapterVersion = adapterVersion
        self.replayEvalPassed = replayEvalPassed
        self.canvasPhaseTick = canvasPhaseTick
        self.isCanvasStreaming = isCanvasStreaming
        self.lastInterlockVerdict = lastInterlockVerdict
        self.statusBanner = statusBanner
    }

    public static func sampleDeterministicState(
        filterTab: HardwareLabFilterTab = .all,
        experimentId: String = "rtl_sdr_adsb_local_radar",
        requestedSourceMode: SensorSourceMode = .liveHardware,
        hardwareAttached: Bool = false,
        thermalStateLevel: Int = 0,
        batteryPercent: Int = 84,
        availableRamMb: Int = 4400
    ) -> HardwareExperimentLabStudioState {
        HardwareExperimentLabStudioState(
            selectedFilterTab: filterTab,
            selectedExperimentId: experimentId,
            requestedSourceMode: requestedSourceMode,
            activePipelineStage: .capture,
            safetyGateConfig: LabSafetyGateConfig(
                thermalStateLevel: thermalStateLevel,
                batteryPercent: batteryPercent,
                isCharging: false,
                availableRamMb: availableRamMb,
                isHardwareAttached: hardwareAttached
            ),
            burnableZeroizeState: LabBurnableZeroizeState(),
            adapterVersion: 1,
            replayEvalPassed: true,
            canvasPhaseTick: 0,
            isCanvasStreaming: false
        )
    }

    public var allExperiments: [HardwareExperimentProgram] {
        HardwareExperimentLabEngine.allExperiments()
    }

    public var filteredExperiments: [HardwareExperimentProgram] {
        HardwareExperimentLabEngine.experiments(for: selectedFilterTab)
    }

    public var activeExperiment: HardwareExperimentProgram {
        HardwareExperimentLabEngine.experiment(forId: selectedExperimentId)
            ?? HardwareExperimentLabEngine.allExperiments()[0]
    }

    public var activeGateDecision: LabSafetyGateDecision {
        HardwareExperimentLabEngine.evaluateSafetyGate(
            experiment: activeExperiment,
            requestedSourceMode: requestedSourceMode,
            config: safetyGateConfig
        )
    }

    public var activeQuarantineResult: SensorQuarantineResult {
        HardwareExperimentLabEngine.quarantineSensorPayload(activeExperiment.sampleRawPayload)
    }

    /// Mirrors Android `FlagSecureEffect(enabled = state.requiresFlagSecure)` — true whenever an
    /// `L3_BURNABLE` experiment (`sensor_fusion_plumb_level_and_fall_lab`) is active.
    public var requiresFlagSecure: Bool {
        activeExperiment.isBurnableL3
    }

    public func status(for stage: ExperimentPipelineStage) -> PipelineStageStatus {
        let gate = activeGateDecision
        if stage == .trainEval && gate.trainingPaused {
            return .pausedBySafetyGate
        }
        if stage == .promoteOrRollback && gate.trainingPaused {
            return .pausedBySafetyGate
        }
        if stage.stepNumber < activePipelineStage.stepNumber {
            return .verified
        }
        if stage == activePipelineStage {
            return .active
        }
        return .pending
    }

    public var description: String {
        "HardwareExperimentLabStudioState(tab=\(selectedFilterTab.rawValue), exp=\(activeExperiment.id), source=\(activeGateDecision.effectiveSourceMode.rawValue), flagSecure=\(requiresFlagSecure), paused=\(activeGateDecision.trainingPaused), [REDACTED_SENSOR_DATA])"
    }

    // MARK: - Deterministic State Mutators

    public mutating func selectFilterTab(_ tab: HardwareLabFilterTab) {
        selectedFilterTab = tab
        let visible = HardwareExperimentLabEngine.experiments(for: tab)
        if !visible.contains(where: { $0.id == selectedExperimentId }), let first = visible.first {
            selectedExperimentId = first.id
            if first.isBurnableL3 && burnableZeroizeState.ramBufferBytes == 0 {
                burnableZeroizeState.ramBufferBytes = HardwareLabTokens.defaultVolatileBurnableBytes
            }
        }
        statusBanner = "Filtered \(tab.displayTitle) (\(visible.count) labs) · \(HardwareLabTokens.zeroBytesEgressNbsp)"
    }

    public mutating func selectExperiment(id: String) {
        guard let exp = HardwareExperimentLabEngine.experiment(forId: id) else { return }
        selectedExperimentId = exp.id
        lastInterlockVerdict = nil
        if exp.isBurnableL3 && burnableZeroizeState.ramBufferBytes == 0 {
            burnableZeroizeState.ramBufferBytes = HardwareLabTokens.defaultVolatileBurnableBytes
        }
        let modeBadge = activeGateDecision.effectiveSourceMode.honestBadgeLabel
        let privacyTag = exp.isBurnableL3
            ? "L3_BURNABLE · FLAG_SECURE Armed · \(HardwareLabTokens.zeroDiskZeroCloudNbsp)"
            : "\(exp.privacyLevel.displayLabel) · \(HardwareLabTokens.zeroBytesEgressNbsp)"
        statusBanner = "Loaded '\(exp.title)' · \(modeBadge) · \(privacyTag)"
    }

    public mutating func selectSourceMode(_ mode: SensorSourceMode) {
        requestedSourceMode = mode
        let decision = activeGateDecision
        if decision.fellBackToReplayFixture {
            statusBanner = "Requested Live Hardware, but dongle/sensor detached — running \(decision.effectiveSourceMode.honestBadgeLabel)."
        } else {
            statusBanner = "Source mode active: \(decision.effectiveSourceMode.honestBadgeLabel) · \(HardwareLabTokens.zeroBytesEgressNbsp)"
        }
    }

    public mutating func toggleHardwareAttached() {
        safetyGateConfig.isHardwareAttached.toggle()
        let decision = activeGateDecision
        if activeExperiment.isRtlSdrLab && !safetyGateConfig.hasDriverKitUsbSdrEntitlement {
            statusBanner = safetyGateConfig.isHardwareAttached
                ? "Paired LAN SDR Node Attached -> \(decision.effectiveSourceMode.honestBadgeLabel) (Direct USB: \(HardwareLabTokens.iosUsbRtlSdrUnsupportedGate))."
                : "Paired LAN SDR Node Detached -> \(decision.effectiveSourceMode.honestBadgeLabel) (\(HardwareLabTokens.iosUsbRtlSdrUnsupportedGate))."
            return
        }
        statusBanner = safetyGateConfig.isHardwareAttached
            ? "Hardware Attached -> \(decision.effectiveSourceMode.honestBadgeLabel)."
            : "Hardware Detached -> Honest fallback: \(decision.effectiveSourceMode.honestBadgeLabel)."
    }

    public mutating func toggleThermalSevere() {
        safetyGateConfig.thermalStateLevel = safetyGateConfig.isThermalSevere ? 0 : 2
        let decision = activeGateDecision
        statusBanner = decision.pausedByThermal
            ? "Thermal T2/T3 Severe -> Local training & promotion paused safely."
            : "Thermals nominal (T0) -> \(decision.trainingPaused ? "Other gate active" : "Training gate clear")."
    }

    public mutating func toggleLowBattery() {
        safetyGateConfig.batteryPercent = safetyGateConfig.isLowBatteryUnplugged ? 84 : 14
        safetyGateConfig.isCharging = false
        let decision = activeGateDecision
        statusBanner = decision.pausedByBattery
            ? "Battery 14% Unplugged -> Local training paused to protect battery."
            : "Battery 84% -> \(decision.trainingPaused ? "Other gate active" : "Training gate clear")."
    }

    public mutating func toggleLowRam() {
        safetyGateConfig.availableRamMb = safetyGateConfig.availableRamMb < HardwareLabTokens.minTrainingRamMb ? 4400 : 1100
        let decision = activeGateDecision
        statusBanner = decision.pausedByRam
            ? "RAM \(safetyGateConfig.availableRamMb) MB < \(activeExperiment.minTrainingRamMb) MB -> Training paused safely."
            : "RAM \(safetyGateConfig.availableRamMb) MB -> \(decision.trainingPaused ? "Other gate active" : "RAM floor satisfied")."
    }

    public mutating func selectPipelineStage(_ stage: ExperimentPipelineStage) {
        activePipelineStage = stage
        let st = status(for: stage)
        statusBanner = "Pipeline \(stage.shortTitle): \(st.displayLabel) · \(HardwareLabTokens.kv4BitLockedBadge)"
    }

    public mutating func advancePipelineStage() {
        let decision = activeGateDecision
        switch activePipelineStage {
        case .capture:
            activePipelineStage = .replayFixture
            statusBanner = "Captured deterministic fixture '\(activeExperiment.replayFixtureName)' (\(HardwareLabTokens.zeroBytesEgressNbsp))."
        case .replayFixture:
            activePipelineStage = .trainEval
            if decision.trainingPaused {
                statusBanner = "Stage 3 Train/Eval PAUSED by safety gate: \(decision.rationale)"
            } else {
                replayEvalPassed = true
                statusBanner = "Stage 3 Train/Eval verified under \(HardwareLabTokens.kv4BitLockedBadge) (\(HardwareLabTokens.zeroBytesEgressNbsp))."
            }
        case .trainEval:
            if decision.trainingPaused {
                statusBanner = "Blocked: cannot advance to Promote while thermal/battery/RAM gate pauses training."
            } else {
                activePipelineStage = .promoteOrRollback
                statusBanner = "Stage 4 ready: Promote adapter v\(adapterVersion + 1) or Rollback v\(adapterVersion)."
            }
        case .promoteOrRollback:
            promoteAdapter()
        }
    }

    public mutating func promoteAdapter() {
        let decision = activeGateDecision
        guard decision.promotionPermitted && replayEvalPassed else {
            statusBanner = "BLOCKED FAIL-CLOSED: Promotion halted while safety gate paused training (\(decision.rationale))."
            return
        }
        adapterVersion += 1
        activePipelineStage = .promoteOrRollback
        statusBanner = "Promoted local adapter v\(adapterVersion) · Bit-Exact Replay Verified · \(HardwareLabTokens.zeroBytesEgressNbsp)"
    }

    public mutating func rollbackAdapter() {
        let previous = adapterVersion
        adapterVersion = max(1, adapterVersion - 1)
        activePipelineStage = .replayFixture
        statusBanner = "Instant Rollback v\(previous) -> v\(adapterVersion) restored clean checkpoint (\(HardwareLabTokens.zeroBytesEgressNbsp))."
    }

    public mutating func stepCanvasFrame() {
        canvasPhaseTick += 1
    }

    public mutating func toggleCanvasStreaming() {
        isCanvasStreaming.toggle()
        statusBanner = isCanvasStreaming
            ? "Live 120 Hz Canvas streaming active · \(activeGateDecision.effectiveSourceMode.honestBadgeLabel)"
            : "Canvas paused on deterministic frame #\(canvasPhaseTick)."
    }

    public mutating func testRfTransmitInterlock() {
        let verdict = HardwareExperimentLabEngine.attemptEnableRfTransmit(for: activeExperiment)
        lastInterlockVerdict = verdict
        statusBanner = verdict.reason
    }

    /// Automatically invoked on `scenePhase != .active` (iOS) or `ON_PAUSE` (Android)
    /// whenever an `L3_BURNABLE` experiment is active.
    public mutating func handleSceneBackgrounded() {
        guard requiresFlagSecure else { return }
        burnAndZeroizeRamNow(reason: "scene_background_auto_zeroize")
    }

    public mutating func burnAndZeroizeRamNow(reason: String = "manual_zeroize") {
        let wiped = burnableZeroizeState.ramBufferBytes
        let nextCount = burnableZeroizeState.zeroizeCount + 1
        let receipt = HardwareExperimentLabEngine.zeroizeReceiptSha256Hex(
            experimentId: activeExperiment.id,
            zeroizeCount: nextCount,
            wipedRamBytes: wiped,
            reason: reason
        )
        burnableZeroizeState = LabBurnableZeroizeState(
            ramBufferBytes: 0,
            diskResidueBytes: 0,
            cloudEgressBytes: 0,
            zeroizeCount: nextCount,
            lastZeroizeReason: reason,
            lastZeroizeReceiptSha256Hex: receipt
        )
        isCanvasStreaming = false
        statusBanner = "L3_BURNABLE RAM Zeroized (\(wiped) B wiped · \(HardwareLabTokens.zeroDiskResidueNbsp) · \(HardwareLabTokens.zeroBytesCloudNbsp))."
    }

    public mutating func stageVolatileBurnableBuffer(bytes: Int = HardwareLabTokens.defaultVolatileBurnableBytes) {
        burnableZeroizeState.ramBufferBytes = max(1, bytes)
        burnableZeroizeState.diskResidueBytes = 0
        burnableZeroizeState.cloudEgressBytes = 0
        statusBanner = "Staged \(burnableZeroizeState.ramBufferBytes) B volatile L3_BURNABLE sensor ring (\(HardwareLabTokens.zeroDiskZeroCloudNbsp))."
    }
}

// MARK: - 4. Adaptive 2-Column Bento Layout (iOS 16+ Native `Layout`, >= 700pt Dual Pane)

public struct HardwareLabBentoLayout: Layout {
    public let wideThreshold: CGFloat
    public let horizontalPadding: CGFloat
    public let columnSpacing: CGFloat
    public let rowSpacing: CGFloat
    public let forceSingleColumn: Bool

    public init(
        wideThreshold: CGFloat = HardwareLabTokens.dualPaneThresholdWidth,
        horizontalPadding: CGFloat = 12,
        columnSpacing: CGFloat = 12,
        rowSpacing: CGFloat = 12,
        forceSingleColumn: Bool = false
    ) {
        self.wideThreshold = wideThreshold
        self.horizontalPadding = horizontalPadding
        self.columnSpacing = columnSpacing
        self.rowSpacing = rowSpacing
        self.forceSingleColumn = forceSingleColumn
    }

    public func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let totalWidth = max(240, proposal.width ?? 375)
        let innerWidth = max(200, totalWidth - horizontalPadding * 2)
        guard !subviews.isEmpty else { return CGSize(width: totalWidth, height: 0) }

        let useDualPane = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useDualPane {
            let leftWidth = floor((innerWidth - columnSpacing) * 0.44)
            let rightWidth = max(200, innerWidth - columnSpacing - leftWidth)
            let leftSize = subviews[0].sizeThatFits(ProposedViewSize(width: leftWidth, height: nil))
            var rightHeight: CGFloat = 0
            for idx in 1..<subviews.count {
                let s = subviews[idx].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))
                if idx > 1 { rightHeight += rowSpacing }
                rightHeight += s.height.isFinite ? s.height : 0
            }
            let leftHeight = leftSize.height.isFinite ? leftSize.height : 0
            return CGSize(width: totalWidth, height: max(leftHeight, rightHeight))
        } else {
            var y: CGFloat = 0
            for (idx, subview) in subviews.enumerated() {
                let s = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                y += s.height.isFinite ? s.height : 0
            }
            return CGSize(width: totalWidth, height: y)
        }
    }

    public func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        let totalWidth = bounds.width > 0 ? bounds.width : max(240, proposal.width ?? 375)
        let innerWidth = max(200, totalWidth - horizontalPadding * 2)
        guard !subviews.isEmpty else { return }

        let useDualPane = !forceSingleColumn && totalWidth >= wideThreshold && subviews.count >= 2
        if useDualPane {
            let leftWidth = floor((innerWidth - columnSpacing) * 0.44)
            let rightWidth = max(200, innerWidth - columnSpacing - leftWidth)
            let leftSize = subviews[0].sizeThatFits(ProposedViewSize(width: leftWidth, height: nil))
            subviews[0].place(
                at: CGPoint(x: bounds.minX + horizontalPadding, y: bounds.minY),
                anchor: .topLeading,
                proposal: ProposedViewSize(width: leftWidth, height: leftSize.height)
            )
            var rightY = bounds.minY
            for idx in 1..<subviews.count {
                let s = subviews[idx].sizeThatFits(ProposedViewSize(width: rightWidth, height: nil))
                if idx > 1 { rightY += rowSpacing }
                subviews[idx].place(
                    at: CGPoint(x: bounds.minX + horizontalPadding + leftWidth + columnSpacing, y: rightY),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: rightWidth, height: s.height)
                )
                rightY += s.height.isFinite ? s.height : 0
            }
        } else {
            var y = bounds.minY
            for (idx, subview) in subviews.enumerated() {
                let s = subview.sizeThatFits(ProposedViewSize(width: innerWidth, height: nil))
                if idx > 0 { y += rowSpacing }
                subview.place(
                    at: CGPoint(x: bounds.minX + horizontalPadding, y: y),
                    anchor: .topLeading,
                    proposal: ProposedViewSize(width: innerWidth, height: s.height)
                )
                y += s.height.isFinite ? s.height : 0
            }
        }
    }
}

// MARK: - 5. Declarative 120 Hz Hardware Signal Canvas (Zero External Dependencies)

public struct HardwareSignalCanvasView: View {
    public let experiment: HardwareExperimentProgram
    public let phaseTick: Int
    public let isZeroizedBurnable: Bool
    public let effectiveSourceMode: SensorSourceMode

    public init(
        experiment: HardwareExperimentProgram,
        phaseTick: Int,
        isZeroizedBurnable: Bool,
        effectiveSourceMode: SensorSourceMode
    ) {
        self.experiment = experiment
        self.phaseTick = phaseTick
        self.isZeroizedBurnable = isZeroizedBurnable
        self.effectiveSourceMode = effectiveSourceMode
    }

    public var body: some View {
        ZStack(alignment: .topLeading) {
            Canvas { context, size in
                let rect = CGRect(origin: .zero, size: size)
                context.fill(
                    Path(roundedRect: rect, cornerRadius: 10),
                    with: .color(Color(red: 0.055, green: 0.071, blue: 0.094))
                )

                // Subtle oscilloscope gridlines
                var grid = Path()
                for row in 1...3 {
                    let y = size.height * CGFloat(row) / 4.0
                    grid.move(to: CGPoint(x: 0, y: y))
                    grid.addLine(to: CGPoint(x: size.width, y: y))
                }
                for col in 1...5 {
                    let x = size.width * CGFloat(col) / 6.0
                    grid.move(to: CGPoint(x: x, y: 0))
                    grid.addLine(to: CGPoint(x: x, y: size.height))
                }
                context.stroke(grid, with: .color(Color.white.opacity(0.08)), lineWidth: 1)

                if isZeroizedBurnable {
                    // Flat zeroized baseline when L3_BURNABLE RAM was wiped
                    var flat = Path()
                    let midY = size.height * 0.5
                    flat.move(to: CGPoint(x: 12, y: midY))
                    flat.addLine(to: CGPoint(x: size.width - 12, y: midY))
                    context.stroke(
                        flat,
                        with: .color(Color(red: 0.204, green: 0.827, blue: 0.600)),
                        style: StrokeStyle(lineWidth: 2, dash: [6, 4])
                    )
                    return
                }

                switch experiment.modality.canvasVisualizationMode {
                case .rfWaterfall:
                    drawRfWaterfall(in: &context, size: size)
                case .imuOscilloscope:
                    drawImuOscilloscope(in: &context, size: size)
                case .audioSpectrogram:
                    drawAudioSpectrogram(in: &context, size: size)
                case .videoRoiKinematics:
                    drawVideoRoiKinematics(in: &context, size: size)
                case .aiReplayEval:
                    drawAiReplayEval(in: &context, size: size)
                }
            }
            .frame(height: 156)
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )

            // Crisp top-left canvas HUD badge (never clips)
            HStack(spacing: 6) {
                Text(
                    SelfwareBiDi.isolateTechnicalTokens(
                        in: isZeroizedBurnable
                            ? "ZEROIZED RAM · 0\u{00A0}B"
                            : "\(experiment.modality.canvasVisualizationMode.displayTitle) · \(experiment.frequencyOrRangeLabel)"
                    )
                )
                .font(.caption2.monospaced().weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(Color.black.opacity(0.68))
                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            }
            .padding(8)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            "\(experiment.modality.canvasVisualizationMode.displayTitle) for \(experiment.title), source \(effectiveSourceMode.honestBadgeLabel)"
        )
        .accessibilityIdentifier("hwlab_live_canvas_\(experiment.id)")
    }

    private func drawRfWaterfall(in context: inout GraphicsContext, size: CGSize) {
        let rows = 8
        let cols = 28
        let cellW = size.width / CGFloat(cols)
        let waterfallHeight = size.height * 0.62
        let rowH = waterfallHeight / CGFloat(rows)
        let topOffset = size.height * 0.34

        for r in 0..<rows {
            let series = HardwareExperimentLabEngine.sampleSignalSeries(
                experimentId: experiment.id,
                channel: r,
                phaseTick: phaseTick + r,
                count: cols
            )
            for c in 0..<cols {
                let amp = series[c]
                let cellRect = CGRect(
                    x: CGFloat(c) * cellW,
                    y: topOffset + CGFloat(r) * rowH,
                    width: max(1, cellW - 0.5),
                    height: max(1, rowH - 0.5)
                )
                let color: Color
                if amp > 0.78 {
                    color = Color(red: 0.984, green: 0.749, blue: 0.141).opacity(0.92)
                } else if amp > 0.54 {
                    color = Color(red: 0.204, green: 0.827, blue: 0.600).opacity(0.78)
                } else {
                    color = Color(red: 0.231, green: 0.510, blue: 0.965).opacity(0.22 + amp * 0.55)
                }
                context.fill(Path(cellRect), with: .color(color))
            }
        }

        // Top live FFT power spectrum line
        let spectrum = HardwareExperimentLabEngine.sampleSignalSeries(
            experimentId: experiment.id,
            channel: 0,
            phaseTick: phaseTick,
            count: cols
        )
        var trace = Path()
        for (idx, v) in spectrum.enumerated() {
            let x = CGFloat(idx) * (size.width / CGFloat(cols - 1))
            let y = topOffset - 4 - CGFloat(v) * (topOffset - 28)
            if idx == 0 { trace.move(to: CGPoint(x: x, y: y)) } else { trace.addLine(to: CGPoint(x: x, y: y)) }
        }
        context.stroke(trace, with: .color(Color(red: 0.376, green: 0.647, blue: 0.980)), lineWidth: 2)
    }

    private func drawImuOscilloscope(in context: inout GraphicsContext, size: CGSize) {
        let colors: [Color] = [
            Color(red: 0.376, green: 0.647, blue: 0.980), // X axis Cobalt
            Color(red: 0.204, green: 0.827, blue: 0.600), // Y axis Emerald
            Color(red: 0.984, green: 0.749, blue: 0.141), // Z axis Amber
        ]
        for ch in 0..<3 {
            let pts = HardwareExperimentLabEngine.sampleSignalSeries(
                experimentId: experiment.id,
                channel: ch,
                phaseTick: phaseTick,
                count: 42
            )
            var path = Path()
            for (idx, val) in pts.enumerated() {
                let x = 8 + CGFloat(idx) * ((size.width - 16) / CGFloat(pts.count - 1))
                let y = 30 + (1.0 - CGFloat(val)) * (size.height - 42)
                if idx == 0 { path.move(to: CGPoint(x: x, y: y)) } else { path.addLine(to: CGPoint(x: x, y: y)) }
            }
            context.stroke(path, with: .color(colors[ch]), lineWidth: 2)
        }
    }

    private func drawAudioSpectrogram(in context: inout GraphicsContext, size: CGSize) {
        let bins = 24
        let series = HardwareExperimentLabEngine.sampleSignalSeries(
            experimentId: experiment.id,
            channel: 1,
            phaseTick: phaseTick,
            count: bins
        )
        let barW = (size.width - 20) / CGFloat(bins)
        for (idx, val) in series.enumerated() {
            let h = max(6, CGFloat(val) * (size.height - 44))
            let barRect = CGRect(
                x: 10 + CGFloat(idx) * barW + 1,
                y: size.height - 10 - h,
                width: max(2, barW - 3),
                height: h
            )
            let fill = val > 0.72
                ? Color(red: 0.984, green: 0.443, blue: 0.522)
                : Color(red: 0.204, green: 0.827, blue: 0.600)
            context.fill(Path(roundedRect: barRect, cornerRadius: 2), with: .color(fill.opacity(0.85)))
        }
    }

    private func drawVideoRoiKinematics(in context: inout GraphicsContext, size: CGSize) {
        // Smart ROI crop rectangle
        let roiRect = CGRect(
            x: size.width * 0.24,
            y: size.height * 0.28,
            width: size.width * 0.52,
            height: size.height * 0.54
        )
        context.fill(
            Path(roundedRect: roiRect, cornerRadius: 6),
            with: .color(Color(red: 0.204, green: 0.827, blue: 0.600).opacity(0.14))
        )
        context.stroke(
            Path(roundedRect: roiRect, cornerRadius: 6),
            with: .color(Color(red: 0.204, green: 0.827, blue: 0.600)),
            lineWidth: 2
        )

        // Kinematics trajectory arc inside ROI
        let pts = HardwareExperimentLabEngine.sampleSignalSeries(
            experimentId: experiment.id,
            channel: 2,
            phaseTick: phaseTick,
            count: 14
        )
        var trajectory = Path()
        for (idx, val) in pts.enumerated() {
            let x = roiRect.minX + 12 + CGFloat(idx) * ((roiRect.width - 24) / CGFloat(pts.count - 1))
            let y = roiRect.minY + 12 + (1.0 - CGFloat(val)) * (roiRect.height - 24)
            if idx == 0 { trajectory.move(to: CGPoint(x: x, y: y)) } else { trajectory.addLine(to: CGPoint(x: x, y: y)) }
            let dot = CGRect(x: x - 3, y: y - 3, width: 6, height: 6)
            context.fill(Path(ellipseIn: dot), with: .color(Color(red: 0.984, green: 0.749, blue: 0.141)))
        }
        context.stroke(
            trajectory,
            with: .color(Color(red: 0.376, green: 0.647, blue: 0.980)),
            lineWidth: 2
        )
    }

    private func drawAiReplayEval(in context: inout GraphicsContext, size: CGSize) {
        let steps = 20
        let series = HardwareExperimentLabEngine.sampleSignalSeries(
            experimentId: experiment.id,
            channel: 0,
            phaseTick: phaseTick,
            count: steps
        )
        var lossCurve = Path()
        var parityCurve = Path()
        for idx in 0..<steps {
            let frac = Double(idx) / Double(steps - 1)
            let x = 12 + CGFloat(frac) * (size.width - 24)
            let lossVal = max(0.08, 0.85 * exp(-2.1 * frac) + (series[idx] - 0.5) * 0.08)
            let parityVal = min(0.96, 0.52 + 0.42 * (1.0 - exp(-2.4 * frac)))
            let yLoss = 32 + CGFloat(lossVal) * (size.height - 46)
            let yParity = 32 + (1.0 - CGFloat(parityVal)) * (size.height - 46)
            if idx == 0 {
                lossCurve.move(to: CGPoint(x: x, y: yLoss))
                parityCurve.move(to: CGPoint(x: x, y: yParity))
            } else {
                lossCurve.addLine(to: CGPoint(x: x, y: yLoss))
                parityCurve.addLine(to: CGPoint(x: x, y: yParity))
            }
        }
        context.stroke(lossCurve, with: .color(Color(red: 0.984, green: 0.749, blue: 0.141)), lineWidth: 2)
        context.stroke(parityCurve, with: .color(Color(red: 0.204, green: 0.827, blue: 0.600)), lineWidth: 2.5)
    }
}

// MARK: - 6. Native iOS SwiftUI Studio #9 View (iOS 16+, >= 44pt HIG, 0 B Egress, AX4, RTL, 2-Col Bento)

public struct HardwareExperimentLabStudioView: View {
    public let scrollable: Bool
    public let onClose: (() -> Void)?

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase

    @State private var state: HardwareExperimentLabStudioState

    // High-contrast WCAG 2.1 AA solid fills (>= 6.3:1 against pure white)
    private static let cobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847)   // #1D4ED8
    private static let emeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275)  // #065F46
    private static let crimsonFill = Color(red: 0.745, green: 0.071, blue: 0.235)  // #BE123C
    private static let amberFill = Color(red: 0.573, green: 0.251, blue: 0.055)    // #92400E

    public init(
        initialState: HardwareExperimentLabStudioState = .sampleDeterministicState(),
        scrollable: Bool = true,
        onClose: (() -> Void)? = nil
    ) {
        self._state = State(initialValue: initialState)
        self.scrollable = scrollable
        self.onClose = onClose
    }

    public var body: some View {
        Group {
            if scrollable {
                VStack(spacing: 0) {
                    studioHeaderSection
                    Divider().background(SelfwarePalette.hairline)
                    ScrollView {
                        mainContentBody
                    }
                }
            } else {
                VStack(spacing: 0) {
                    studioHeaderSection
                    Divider().background(SelfwarePalette.hairline)
                    mainContentBody
                }
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .onChangeCompat(of: scenePhase) { newPhase in
            if newPhase != .active && state.requiresFlagSecure {
                state.handleSceneBackgrounded()
            }
        }
        #if os(iOS) && canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)) { _ in
            if state.requiresFlagSecure {
                state.handleSceneBackgrounded()
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            if state.requiresFlagSecure {
                state.handleSceneBackgrounded()
            }
        }
        #endif
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("hardware_experiment_lab_studio_view")
    }

    // MARK: - Top Studio Header & 6 Filterable Modality Tabs

    private var studioHeaderSection: some View {
        let gate = state.activeGateDecision

        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Hardware & AI Experiment Lab")
                        .font(.headline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(
                        SelfwareBiDi.isolateTechnicalTokens(
                            in: "16 Local Labs · 120 Hz Canvas · \(HardwareLabTokens.kv4BitLockedBadge) · \(HardwareLabTokens.zeroBytesEgressNbsp)"
                        )
                    )
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if !dynamicTypeSize.isAccessibilitySize {
                    HonestStatusBadge(HardwareLabTokens.zeroBytesEgressNbsp, level: .verified)
                }
                if let onClose {
                    Button {
                        onClose()
                    } label: {
                        Text("Done")
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_close_btn")
                    .accessibilityIdentifier("hwlab_close_btn")
                    .accessibilityLabel("Close Hardware and AI Experiment Lab Studio")
                }
            }

            if dynamicTypeSize.isAccessibilitySize {
                HonestStatusBadge(HardwareLabTokens.zeroBytesEgressNbsp, level: .verified)
            }

            if state.requiresFlagSecure {
                HStack(spacing: 8) {
                    Image(systemName: "flame.fill")
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                    Text(
                        SelfwareBiDi.isolateTechnicalTokens(
                            in: "L3_BURNABLE Screen Shield & Auto-Zeroize Armed · \(HardwareLabTokens.zeroDiskZeroCloudNbsp)"
                        )
                    )
                    .font(.caption.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                }
                .foregroundStyle(Color.white)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Self.emeraldFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            // Live Sensor vs Deterministic Replay Fixture Switcher
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(SensorSourceMode.allCases) { mode in
                    let isSelected = (state.requestedSourceMode == mode)
                    Button {
                        withStudioAnimation {
                            state.selectSourceMode(mode)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: mode.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(mode.honestBadgeLabel)
                                .font(.caption.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSelected ? Self.emeraldFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(
                                    isSelected ? Self.emeraldFill : SelfwarePalette.hairline,
                                    lineWidth: 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_source_\(mode.rawValue)")
                    .accessibilityIdentifier("hwlab_source_\(mode.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }

                HonestStatusBadge(
                    gate.fellBackToReplayFixture
                        ? "Active: \(gate.effectiveSourceMode.honestBadgeLabel)"
                        : gate.effectiveSourceMode.honestBadgeLabel,
                    level: gate.fellBackToReplayFixture ? .partial : gate.effectiveSourceMode.badgeLevel
                )
            }

            // Filterable Modality Tabs (All + 5 Modalities)
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(HardwareLabFilterTab.allCases) { tab in
                    let isSelected = (state.selectedFilterTab == tab)
                    Button {
                        withStudioAnimation {
                            state.selectFilterTab(tab)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: tab.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(tab.displayTitle)
                                .font(.caption.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(isSelected ? Self.cobaltFill : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(
                                    isSelected ? Self.cobaltFill : SelfwarePalette.hairline,
                                    lineWidth: 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_tab_\(tab.rawValue)")
                    .accessibilityIdentifier("hwlab_tab_\(tab.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    // MARK: - Main Adaptive Body (1-Col < 700pt, 2-Col Bento >= 700pt)

    private var mainContentBody: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(SelfwareBiDi.isolateTechnicalTokens(in: state.statusBanner))
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 12)
                .padding(.top, 10)

            HardwareLabBentoLayout(
                wideThreshold: HardwareLabTokens.dualPaneThresholdWidth,
                horizontalPadding: 12,
                columnSpacing: 12,
                rowSpacing: 12,
                forceSingleColumn: dynamicTypeSize.isAccessibilitySize
            ) {
                experimentCatalogCard
                liveWorkbenchCard
                pipelineAndSafetyGateCard
            }
            .padding(.bottom, 16)
        }
    }

    // MARK: - Left Pane: 16 Canonical Local Hardware + AI Experiments Catalog

    private var experimentCatalogCard: some View {
        let digestPrefix = String(HardwareExperimentLabEngine.catalogParitySha256Hex().prefix(12))

        return VStack(alignment: .leading, spacing: 10) {
            sectionHeaderRow(
                title: "16 Canonical Experiments",
                badge: "\(state.filteredExperiments.count) / 16",
                badgeLevel: .verified
            )

            VStack(spacing: 8) {
                ForEach(state.filteredExperiments) { exp in
                    let isSelected = (exp.id == state.activeExperiment.id)
                    Button {
                        withStudioAnimation {
                            state.selectExperiment(id: exp.id)
                        }
                    } label: {
                        HStack(alignment: .top, spacing: 8) {
                            Image(systemName: exp.sfSymbol)
                                .font(.callout.weight(.semibold))
                                .foregroundStyle(isSelected ? Self.cobaltFill : SelfwarePalette.chromeAccentInk)
                                .frame(width: 22, alignment: .center)
                                .accessibilityHidden(true)

                            VStack(alignment: .leading, spacing: 2) {
                                Text(exp.title)
                                    .font(.subheadline.weight(.bold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                    .multilineTextAlignment(.leading)
                                    .fixedSize(horizontal: false, vertical: true)

                                Text(
                                    SelfwareBiDi.isolateTechnicalTokens(
                                        in: "\(exp.modality.displayTitle) · \(exp.sampleRateLabel)\(exp.rxOnly ? " · RX-Only" : "") · \(exp.privacyLevel.displayLabel)"
                                    )
                                )
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textMuted)
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                            }
                            Spacer(minLength: 4)
                            if isSelected {
                                Image(systemName: "checkmark.circle.fill")
                                    .font(.callout)
                                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                                    .accessibilityHidden(true)
                            }
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(isSelected ? SelfwarePalette.chromeAccent.opacity(0.12) : SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(
                                    isSelected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                                    lineWidth: isSelected ? 1.5 : 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_exp_\(exp.id)")
                    .accessibilityIdentifier("hwlab_exp_\(exp.id)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            metricRow(label: "Catalog Parity SHA-256", value: "\(digestPrefix)… (iOS = Android)")
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    // MARK: - Right Pane Card A: Live 120 Hz Visual Workbench & Quarantine

    private var liveWorkbenchCard: some View {
        let exp = state.activeExperiment
        let gate = state.activeGateDecision
        let quarantine = state.activeQuarantineResult

        return VStack(alignment: .leading, spacing: 12) {
            sectionHeaderRow(
                title: exp.title,
                badge: gate.effectiveSourceMode.honestBadgeLabel,
                badgeLevel: gate.fellBackToReplayFixture ? .partial : gate.effectiveSourceMode.badgeLevel
            )

            Text(exp.summary)
                .font(.subheadline)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            // Live 120 Hz Declarative Canvas Preview (TimelineView pauses deterministically in static/reduced-motion mode)
            TimelineView(
                .animation(
                    minimumInterval: 1.0 / Double(HardwareLabTokens.canvasRefreshHz),
                    paused: !state.isCanvasStreaming || reduceMotion
                )
            ) { timeline in
                let dynamicTick = state.isCanvasStreaming && !reduceMotion
                    ? state.canvasPhaseTick + Int(timeline.date.timeIntervalSinceReferenceDate * 30.0) % 1000
                    : state.canvasPhaseTick
                HardwareSignalCanvasView(
                    experiment: exp,
                    phaseTick: dynamicTick,
                    isZeroizedBurnable: exp.isBurnableL3 && state.burnableZeroizeState.isZeroized,
                    effectiveSourceMode: gate.effectiveSourceMode
                )
            }
            .screenCaptureShield(isProtected: state.requiresFlagSecure) {
                state.handleSceneBackgrounded()
            }

            // Canvas Action Controls
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                Button {
                    withStudioAnimation {
                        state.stepCanvasFrame()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "play.circle.fill")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Step 120 Hz Frame")
                            .font(.caption.weight(.semibold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(Self.cobaltFill)
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hwlab_step_canvas_btn")
                .accessibilityIdentifier("hwlab_step_canvas_btn")

                if exp.isRtlSdrLab {
                    Button {
                        withStudioAnimation {
                            state.testRfTransmitInterlock()
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "lock.shield.fill")
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text("Verify RX-Only Lock")
                                .font(.caption.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(Self.crimsonFill)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_test_rx_lock_btn")
                    .accessibilityIdentifier("hwlab_test_rx_lock_btn")
                }

                if exp.isBurnableL3 {
                    Button {
                        withStudioAnimation {
                            state.burnAndZeroizeRamNow(reason: "manual_zeroize")
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "flame.fill")
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text("Zeroize L3 RAM Now")
                                .font(.caption.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(Self.crimsonFill)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_burn_zeroize_btn")
                    .accessibilityIdentifier("hwlab_burn_zeroize_btn")
                }
            }

            // Sovereign Invariant & Interlock Badges
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                HonestStatusBadge(HardwareLabTokens.kv4BitLockedBadge, level: .verified)
                HonestStatusBadge(HardwareLabTokens.zeroBytesEgressNbsp, level: .verified)
                if gate.rxOnlyInterlockActive {
                    HonestStatusBadge(HardwareLabTokens.rxOnlyRfInterlockBadge, level: .verified)
                }
                if !gate.iosDirectUsbRtlSdrSupported {
                    HonestStatusBadge("iOS USB SDR GATED", level: .blocked)
                        .accessibilityIdentifier("hwlab_ios_usb_sdr_gated_badge")
                }
                HonestStatusBadge(HardwareLabTokens.quarantinedUntrustedInputBadge, level: .partial)
                HonestStatusBadge(exp.privacyLevel.displayLabel, level: exp.privacyLevel.badgeLevel)
            }

            if let iosUsbNotice = gate.iosUsbRtlSdrGateMessage {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.callout.weight(.bold))
                        .foregroundStyle(Color.white)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("iOS USB RTL-SDR Dongle Capture Gate")
                            .font(.caption.weight(.bold))
                            .fixedSize(horizontal: false, vertical: true)
                        Text(SelfwareBiDi.isolateTechnicalTokens(in: iosUsbNotice))
                            .font(.caption2.monospaced().weight(.semibold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .foregroundStyle(Color.white)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Self.amberFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("hwlab_ios_usb_rtlsdr_gate_banner")
            }

            if let verdict = state.lastInterlockVerdict, verdict.experimentId == exp.id {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: verdict.reason))
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(Color.white)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Self.crimsonFill)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            if exp.isBurnableL3 {
                VStack(alignment: .leading, spacing: 4) {
                    metricRow(
                        label: "Volatile Burnable RAM",
                        value: "\(state.burnableZeroizeState.ramBufferBytes) B (\(HardwareLabTokens.zeroDiskResidueNbsp))"
                    )
                    metricRow(
                        label: "Zeroize Count",
                        value: "\(state.burnableZeroizeState.zeroizeCount) · Auto on scenePhase != .active"
                    )
                    if !state.burnableZeroizeState.lastZeroizeReceiptSha256Hex.isEmpty {
                        metricRow(
                            label: "Zeroize SHA-256",
                            value: "\(String(state.burnableZeroizeState.lastZeroizeReceiptSha256Hex.prefix(12)))…"
                        )
                    }
                }
                .padding(10)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            // Hardware Specs & Plain-Language Permissions
            VStack(alignment: .leading, spacing: 6) {
                metricRow(
                    label: "Hardware Interface",
                    value: gate.iosUsbRtlSdrGateMessage ?? exp.hardwareInterfaceLabel
                )
                metricRow(label: "Replay Fixture", value: exp.replayFixtureName)
                metricRow(label: "Sample Rate / Span", value: "\(exp.sampleRateLabel) · \(exp.frequencyOrRangeLabel)")
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Hardware Sensors & Permissions")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                    ForEach(exp.sensors, id: \.self) { sensor in
                        staticTagChip(sensor, accent: SelfwarePalette.chromeAccentInk)
                    }
                    ForEach(exp.plainLanguagePermissions, id: \.self) { perm in
                        staticTagChip(perm, accent: SelfwarePalette.statusVerifiedInk)
                    }
                }
            }

            // Quarantined Sensor Payload Box
            VStack(alignment: .leading, spacing: 4) {
                Text("Quarantined Sensor Payload")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: quarantine.envelope))
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    // MARK: - Right Pane Card B: 4-Stage Pipeline Strip & Live Safety Gate Controls

    private var pipelineAndSafetyGateCard: some View {
        let gate = state.activeGateDecision
        let cfg = state.safetyGateConfig

        return VStack(alignment: .leading, spacing: 12) {
            sectionHeaderRow(
                title: "4-Stage Experiment Pipeline",
                badge: gate.trainingPaused ? "TRAINING PAUSED" : "GATE CLEAR",
                badgeLevel: gate.trainingPaused ? .blocked : .verified
            )

            // 4-Stage Strip: Capture -> Replay Fixture -> Train/Eval -> Promote / Rollback
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                ForEach(ExperimentPipelineStage.allCases) { stage in
                    let isSelected = (state.activePipelineStage == stage)
                    let stageStatus = state.status(for: stage)
                    let fillColor: Color = {
                        if stageStatus == .pausedBySafetyGate { return Self.crimsonFill }
                        if isSelected { return Self.cobaltFill }
                        return SelfwarePalette.panelAlt
                    }()
                    let isSolid = isSelected || stageStatus == .pausedBySafetyGate

                    Button {
                        withStudioAnimation {
                            state.selectPipelineStage(stage)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: stage.sfSymbol)
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(stage.shortTitle)
                                    .font(.caption.weight(.bold))
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(stageStatus.displayLabel)
                                    .font(.caption2.monospaced())
                                    .opacity(isSolid ? 0.92 : 0.80)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .foregroundStyle(isSolid ? Color.white : SelfwarePalette.textPrimary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(fillColor)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(
                                    isSolid ? fillColor : SelfwarePalette.hairline,
                                    lineWidth: 1
                                )
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "hwlab_stage_\(stage.rawValue)")
                    .accessibilityIdentifier("hwlab_stage_\(stage.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }

            // Pipeline Action Buttons: Advance, Promote, Rollback
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                Button {
                    withStudioAnimation {
                        state.advancePipelineStage()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "play.circle.fill")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Run Next Stage")
                            .font(.caption.weight(.semibold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(Self.cobaltFill)
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hwlab_advance_stage_btn")
                .accessibilityIdentifier("hwlab_advance_stage_btn")

                Button {
                    withStudioAnimation {
                        state.promoteAdapter()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "arrow.up.circle.fill")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Promote v\(state.adapterVersion + 1)")
                            .font(.caption.weight(.semibold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(gate.promotionPermitted ? Self.emeraldFill : Self.crimsonFill)
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hwlab_promote_btn")
                .accessibilityIdentifier("hwlab_promote_btn")

                Button {
                    withStudioAnimation {
                        state.rollbackAdapter()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "arrow.counterclockwise")
                            .font(.caption.weight(.bold))
                            .accessibilityHidden(true)
                        Text("Rollback (v\(state.adapterVersion))")
                            .font(.caption.weight(.semibold))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "hwlab_rollback_btn")
                .accessibilityIdentifier("hwlab_rollback_btn")
            }

            // Live Thermal / Battery / RAM / Dongle Safety Gate Simulator
            VStack(alignment: .leading, spacing: 8) {
                Text("Live Hardware & Safety Gate Indicators")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)

                conditionToggleButton(
                    id: "hwlab_gate_hw_attached",
                    icon: state.activeExperiment.isRtlSdrLab && !cfg.hasDriverKitUsbSdrEntitlement
                        ? "antenna.radiowaves.left.and.right"
                        : "cable.connector",
                    title: state.activeExperiment.isRtlSdrLab && !cfg.hasDriverKitUsbSdrEntitlement
                        ? "Paired LAN SDR Node (Direct iOS USB Gated)"
                        : "USB-C / Sensor Hardware Attached",
                    subtitle: state.activeExperiment.isRtlSdrLab && !cfg.hasDriverKitUsbSdrEntitlement
                        ? (cfg.isHardwareAttached
                            ? "Paired LAN SDR Node active · USB: \(HardwareLabTokens.iosUsbRtlSdrUnsupportedGate)"
                            : HardwareLabTokens.iosUsbRtlSdrUnsupportedGate)
                        : (cfg.isHardwareAttached
                            ? "Physical hardware ready for Live stream"
                            : "Detached — falls back honestly to Replay Fixture (Bit-Exact)"),
                    isActive: cfg.isHardwareAttached,
                    activeColor: Self.emeraldFill
                ) {
                    withStudioAnimation { state.toggleHardwareAttached() }
                }

                conditionToggleButton(
                    id: "hwlab_gate_thermal",
                    icon: "thermometer.high",
                    title: "Thermal T2/T3 Severe Guard",
                    subtitle: cfg.isThermalSevere
                        ? "Thermal T\(cfg.thermalStateLevel) active — local training paused"
                        : "Thermals nominal (T0)",
                    isActive: cfg.isThermalSevere,
                    activeColor: Self.crimsonFill
                ) {
                    withStudioAnimation { state.toggleThermalSevere() }
                }

                conditionToggleButton(
                    id: "hwlab_gate_battery",
                    icon: "battery.25",
                    title: "Low Battery Unplugged (< 20%)",
                    subtitle: cfg.isLowBatteryUnplugged
                        ? "Battery \(cfg.batteryPercent)% unplugged — training paused"
                        : "Battery \(cfg.batteryPercent)% healthy",
                    isActive: cfg.isLowBatteryUnplugged,
                    activeColor: Self.amberFill
                ) {
                    withStudioAnimation { state.toggleLowBattery() }
                }

                conditionToggleButton(
                    id: "hwlab_gate_ram",
                    icon: "memorychip",
                    title: "Low RAM Budget (< \(state.activeExperiment.minTrainingRamMb) MB)",
                    subtitle: gate.pausedByRam
                        ? "Available \(cfg.availableRamMb) MB below floor — training paused"
                        : "Available \(cfg.availableRamMb) MB clears training floor",
                    isActive: gate.pausedByRam,
                    activeColor: Self.crimsonFill
                ) {
                    withStudioAnimation { state.toggleLowRam() }
                }
            }

            Text(SelfwareBiDi.isolateTechnicalTokens(in: gate.rationale))
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    // MARK: - Reusable Accessible Helpers

    @ViewBuilder
    private func sectionHeaderRow(
        title: String,
        badge: String,
        badgeLevel: HonestStatusBadge.Level
    ) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 6) {
                Text(title)
                    .font(.headline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                HonestStatusBadge(badge, level: badgeLevel)
            }
        } else {
            HStack(alignment: .center, spacing: 8) {
                Text(title)
                    .font(.headline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                HonestStatusBadge(badge, level: badgeLevel)
            }
        }
    }

    @ViewBuilder
    private func metricRow(label: String, value: String) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 2) {
                Text(label)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: value))
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } else {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(label)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                Text(SelfwareBiDi.isolateTechnicalTokens(in: value))
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .multilineTextAlignment(.trailing)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func staticTagChip(_ label: String, accent: Color) -> some View {
        Text(SelfwareBiDi.isolateTechnicalTokens(in: label))
            .font(.caption2.weight(.semibold))
            .foregroundStyle(accent)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(accent.opacity(0.10))
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(accent.opacity(0.35), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func conditionToggleButton(
        id: String,
        icon: String,
        title: String,
        subtitle: String,
        isActive: Bool,
        activeColor: Color,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: icon)
                    .font(.callout.weight(.bold))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.caption.weight(.bold))
                        .fixedSize(horizontal: false, vertical: true)
                    Text(SelfwareBiDi.isolateTechnicalTokens(in: subtitle))
                        .font(.caption2)
                        .opacity(isActive ? 0.92 : 0.80)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                Text(isActive ? "ON" : "OFF")
                    .font(.caption.monospaced().weight(.bold))
            }
            .foregroundStyle(isActive ? Color.white : SelfwarePalette.textPrimary)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(isActive ? activeColor : SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(isActive ? activeColor : SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(isActive ? [.isSelected] : [])
    }

    private func withStudioAnimation(_ updates: () -> Void) {
        if reduceMotion {
            updates()
        } else {
            withAnimation(.easeInOut(duration: 0.18)) {
                updates()
            }
        }
    }
}
