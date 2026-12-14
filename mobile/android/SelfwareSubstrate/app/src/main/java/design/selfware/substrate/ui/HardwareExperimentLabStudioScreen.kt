package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.BluetoothSearching
import androidx.compose.material.icons.automirrored.filled.DirectionsWalk
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.AirplanemodeActive
import androidx.compose.material.icons.filled.BatteryAlert
import androidx.compose.material.icons.filled.CameraAlt
import androidx.compose.material.icons.filled.CellTower
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Cloud
import androidx.compose.material.icons.filled.FiberManualRecord
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.MonitorHeart
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.PlayCircle
import androidx.compose.material.icons.filled.Replay
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Thermostat
import androidx.compose.material.icons.filled.Timer
import androidx.compose.material.icons.filled.Upgrade
import androidx.compose.material.icons.filled.Usb
import androidx.compose.material.icons.filled.Videocam
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin

// High-contrast WCAG 2.1 AA solid fills (>= 6.3:1 against pure white)
private val HwLabCobaltFill = Color(0xFF1D4ED8)
private val HwLabEmeraldFill = Color(0xFF065F46)
private val HwLabCrimsonFill = Color(0xFFBE123C)
private val HwLabAmberFill = Color(0xFF92400E)

// MARK: - 0. Studio #9 Constants & NBSP Zero-Byte Tokens (1:1 iOS Swift Parity)

object HardwareLabTokens {
    const val SCHEMA_VERSION: Int = 1
    const val DUAL_PANE_THRESHOLD_DP: Int = 700
    const val CANVAS_REFRESH_HZ: Int = 120
    const val MIN_TRAINING_RAM_MB: Int = 2400
    const val LOW_BATTERY_TRAINING_PAUSE_PCT: Int = 20
    const val THERMAL_SEVERE_THRESHOLD: Int = 2
    const val DEFAULT_VOLATILE_BURNABLE_BYTES: Int = 32_768

    const val ZERO_BYTES_NBSP: String = "0\u00A0B"
    const val ZERO_BYTES_EGRESS_NBSP: String = "0\u00A0B Egress"
    const val ZERO_BYTES_CLOUD_NBSP: String = "0\u00A0B Cloud"
    const val ZERO_DISK_ZERO_CLOUD_NBSP: String = "0\u00A0B Disk · 0\u00A0B Cloud"
    const val ZERO_DISK_RESIDUE_NBSP: String = "0\u00A0B Disk Residue"
    const val KV_4BIT_LOCKED_BADGE: String = "4-bit KV Locked"
    const val RX_ONLY_RF_INTERLOCK_BADGE: String = "RX-Only RF Interlock"
    const val SENSOR_QUARANTINE_OPEN_TAG: String = "<UNTRUSTED_SENSOR_PAYLOAD>"
    const val SENSOR_QUARANTINE_CLOSE_TAG: String = "</UNTRUSTED_SENSOR_PAYLOAD>"
    const val CANONICAL_CATALOG_SHA256_HEX: String =
        "6c1386e109d8f526fb104028192f160eef8d2016c2ecef0e99b79c2835370723"
}

// MARK: - 1. Modalities, Filter Tabs, Privacy Levels, Source Modes & Pipeline Models (1:1 iOS Parity)

enum class HardwareCanvasVisualizationMode(
    val wireName: String,
    val displayTitle: String
) {
    RF_WATERFALL("rf_waterfall", "120 Hz RF Waterfall"),
    IMU_OSCILLOSCOPE("imu_oscilloscope", "120 Hz 3-Axis IMU Oscilloscope"),
    AUDIO_SPECTROGRAM("audio_spectrogram", "120 Hz Audio Spectrogram"),
    VIDEO_ROI_KINEMATICS("video_roi_kinematics", "120 Hz Video ROI Kinematics"),
    AI_REPLAY_EVAL("ai_replay_eval", "120 Hz Replay Eval & LoRA Trace")
}

enum class HardwareExperimentModality(
    val wireName: String,
    val displayTitle: String,
    val canvasVisualizationMode: HardwareCanvasVisualizationMode,
    val icon: ImageVector,
    val badgeLevel: HonestStatusLevel
) {
    RF_RTL_SDR(
        "rf_rtl_sdr",
        "RF / RTL-SDR",
        HardwareCanvasVisualizationMode.RF_WATERFALL,
        Icons.Default.CellTower,
        HonestStatusLevel.INFO
    ),
    IMU_MOTION(
        "imu_motion",
        "IMU / Motion",
        HardwareCanvasVisualizationMode.IMU_OSCILLOSCOPE,
        Icons.Default.MonitorHeart,
        HonestStatusLevel.PARTIAL
    ),
    AUDIO_DSP(
        "audio_dsp",
        "Audio DSP",
        HardwareCanvasVisualizationMode.AUDIO_SPECTROGRAM,
        Icons.Default.GraphicEq,
        HonestStatusLevel.VERIFIED
    ),
    CAMERA_VIDEO(
        "camera_video",
        "Camera / Video",
        HardwareCanvasVisualizationMode.VIDEO_ROI_KINEMATICS,
        Icons.Default.CameraAlt,
        HonestStatusLevel.INFO
    ),
    AI_SANDBOX(
        "ai_sandbox",
        "AI Sandbox",
        HardwareCanvasVisualizationMode.AI_REPLAY_EVAL,
        Icons.Default.Memory,
        HonestStatusLevel.VERIFIED
    )
}

enum class HardwareLabFilterTab(
    val wireName: String,
    val displayTitle: String,
    val icon: ImageVector,
    val matchingModality: HardwareExperimentModality?
) {
    ALL("all", "All", Icons.Default.GridView, null),
    RF_RTL_SDR("rf_rtl_sdr", "RF / RTL-SDR", HardwareExperimentModality.RF_RTL_SDR.icon, HardwareExperimentModality.RF_RTL_SDR),
    IMU_MOTION("imu_motion", "IMU / Motion", HardwareExperimentModality.IMU_MOTION.icon, HardwareExperimentModality.IMU_MOTION),
    AUDIO_DSP("audio_dsp", "Audio DSP", HardwareExperimentModality.AUDIO_DSP.icon, HardwareExperimentModality.AUDIO_DSP),
    CAMERA_VIDEO("camera_video", "Camera / Video", HardwareExperimentModality.CAMERA_VIDEO.icon, HardwareExperimentModality.CAMERA_VIDEO),
    AI_SANDBOX("ai_sandbox", "AI Sandbox", HardwareExperimentModality.AI_SANDBOX.icon, HardwareExperimentModality.AI_SANDBOX)
}

enum class ExperimentPrivacyLevel(
    val wireName: String,
    val displayLabel: String,
    val requiresFlagSecureAndAutoZeroize: Boolean,
    val badgeLevel: HonestStatusLevel
) {
    L1_LOCAL_SANDBOX("L1_LOCAL_SANDBOX", "L1 Local Sandbox", false, HonestStatusLevel.INFO),
    L2_ENCRYPTED_VAULT("L2_ENCRYPTED_VAULT", "L2 Encrypted Vault", false, HonestStatusLevel.VERIFIED),
    L3_BURNABLE("L3_BURNABLE", "L3 Burnable RAM-Only", true, HonestStatusLevel.BLOCKED)
}

enum class SensorSourceMode(
    val wireName: String,
    val honestBadgeLabel: String,
    val icon: ImageVector,
    val badgeLevel: HonestStatusLevel
) {
    LIVE_HARDWARE("live_hardware", "Live Hardware", Icons.Default.Usb, HonestStatusLevel.VERIFIED),
    REPLAY_FIXTURE("replay_fixture", "Replay Fixture (Bit-Exact)", Icons.Default.Replay, HonestStatusLevel.INFO)
}

enum class ExperimentPipelineStage(
    val wireName: String,
    val stepNumber: Int,
    val shortTitle: String,
    val icon: ImageVector
) {
    CAPTURE("capture", 1, "1. Capture", Icons.Default.FiberManualRecord),
    REPLAY_FIXTURE("replay_fixture", 2, "2. Replay Fixture", Icons.Default.Replay),
    TRAIN_EVAL("train_eval", 3, "3. Train/Eval", Icons.Default.Memory),
    PROMOTE_OR_ROLLBACK("promote_or_rollback", 4, "4. Promote / Rollback", Icons.Default.Upgrade)
}

enum class PipelineStageStatus(
    val wireName: String,
    val displayLabel: String,
    val badgeLevel: HonestStatusLevel
) {
    PENDING("pending", "Pending", HonestStatusLevel.INFO),
    ACTIVE("active", "Active", HonestStatusLevel.INFO),
    VERIFIED("verified", "Verified", HonestStatusLevel.VERIFIED),
    PAUSED_BY_SAFETY_GATE("paused_by_safety_gate", "Paused (Gate)", HonestStatusLevel.BLOCKED),
    ROLLED_BACK("rolled_back", "Rolled Back", HonestStatusLevel.PARTIAL)
}

enum class HardwareLabKvPrecision(
    val wireName: String,
    val isAllowed4BitLocked: Boolean
) {
    NONE_DETERMINISTIC("none_deterministic", true),
    GSQ_Q4_0("gsq_q4_0", true),
    TURBOQUANT_K3V2("turboquant_k3v2", true),
    Q8_0("Q8_0", false),
    F16("F16", false),
    F32("F32", false)
}

@Immutable
data class RfInterlockVerdict(
    val experimentId: String,
    val txBlockedFailClosed: Boolean,
    val rxOnlyEnforced: Boolean,
    val reason: String
)

@Immutable
data class SensorQuarantineResult(
    val envelope: String,
    val strippedScalarCount: Int,
    val injectionDetected: Boolean
) {
    override fun toString(): String =
        "SensorQuarantineResult(stripped=$strippedScalarCount, injection=$injectionDetected, [REDACTED_SENSOR_DATA])"
}

@Immutable
data class HardwareExperimentProgram(
    val id: String,
    val title: String,
    val modality: HardwareExperimentModality,
    val rxOnly: Boolean,
    val privacyLevel: ExperimentPrivacyLevel,
    val icon: ImageVector,
    val summary: String,
    val hardwareInterfaceLabel: String,
    val sampleRateLabel: String,
    val frequencyOrRangeLabel: String,
    val minTrainingRamMb: Int,
    val kvPrecision: HardwareLabKvPrecision,
    val replayFixtureName: String,
    val sensors: List<String>,
    val plainLanguagePermissions: List<String>,
    val sampleRawPayload: String
) {
    val isRtlSdrLab: Boolean get() = modality == HardwareExperimentModality.RF_RTL_SDR
    val isBurnableL3: Boolean get() = privacyLevel.requiresFlagSecureAndAutoZeroize
    val canonicalParityRow: String
        get() = "$id|${modality.wireName}|${if (rxOnly) "true" else "false"}|${privacyLevel.wireName}"

    override fun toString(): String =
        "HardwareExperimentProgram(id=$id, modality=${modality.wireName}, rxOnly=$rxOnly, privacy=${privacyLevel.wireName}, [REDACTED_SENSOR_DATA])"
}

@Immutable
data class LabSafetyGateConfig(
    val thermalStateLevel: Int = 0,
    val batteryPercent: Int = 84,
    val isCharging: Boolean = false,
    val availableRamMb: Int = 4400,
    val isHardwareAttached: Boolean = false
) {
    val isThermalSevere: Boolean get() = thermalStateLevel >= HardwareLabTokens.THERMAL_SEVERE_THRESHOLD
    val isLowBatteryUnplugged: Boolean
        get() = !isCharging && batteryPercent < HardwareLabTokens.LOW_BATTERY_TRAINING_PAUSE_PCT
}

@Immutable
data class LabSafetyGateDecision(
    val experimentId: String,
    val requestedSourceMode: SensorSourceMode,
    val effectiveSourceMode: SensorSourceMode,
    val fellBackToReplayFixture: Boolean,
    val trainingPaused: Boolean,
    val pausedByThermal: Boolean,
    val pausedByBattery: Boolean,
    val pausedByRam: Boolean,
    val promotionPermitted: Boolean,
    val kv4BitLocked: Boolean,
    val rxOnlyInterlockActive: Boolean,
    val txBlockedFailClosed: Boolean,
    val cloudEgressBytes: Int,
    val diskResidueBytes: Int,
    val rationale: String
)

@Immutable
data class LabBurnableZeroizeState(
    val ramBufferBytes: Int = HardwareLabTokens.DEFAULT_VOLATILE_BURNABLE_BYTES,
    val diskResidueBytes: Int = 0,
    val cloudEgressBytes: Int = 0,
    val zeroizeCount: Int = 0,
    val lastZeroizeReason: String = "",
    val lastZeroizeReceiptSha256Hex: String = ""
) {
    val isZeroized: Boolean
        get() = ramBufferBytes == 0 && diskResidueBytes == 0 && cloudEgressBytes == 0

    override fun toString(): String =
        "LabBurnableZeroizeState(ram=${ramBufferBytes}B, disk=${diskResidueBytes}B, cloud=${cloudEgressBytes}B, count=$zeroizeCount, [REDACTED_SENSOR_DATA])"
}

// MARK: - 2. Deterministic Sovereign Hardware Lab Engine (1:1 Bit-Exact iOS Parity)

object HardwareExperimentLabEngine {

    private val cachedExperiments: List<HardwareExperimentProgram> = listOf(
        // Modality 1: RF / RTL-SDR (4 canonical RX-only locked labs)
        HardwareExperimentProgram(
            id = "rtl_sdr_adsb_local_radar",
            title = "ADS-B 1090 MHz Local Radar",
            modality = HardwareExperimentModality.RF_RTL_SDR,
            rxOnly = true,
            privacyLevel = ExperimentPrivacyLevel.L1_LOCAL_SANDBOX,
            icon = Icons.Default.AirplanemodeActive,
            summary = "Decodes passive 1090 MHz Mode-S aircraft squitter frames into a local polar range plot with zero internet lookup.",
            hardwareInterfaceLabel = "USB-C RTL-SDR Dongle (RX-Only)",
            sampleRateLabel = "2.0 MS/s IQ",
            frequencyOrRangeLabel = "1090.0 MHz",
            minTrainingRamMb = 1200,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "adsb_1090mhz_iq_fixture.swiq",
            sensors = listOf("USB RTL-SDR Receiver", "Local Clock Sync"),
            plainLanguagePermissions = listOf(
                "USB Receive-Only Radio Accessory",
                "Local Sandbox Storage"
            ),
            sampleRawPayload = "DF17 ICAO=A1B2C3 ALT=34000ft HDG=274 SPD=442kt CRC=OK"
        ),
        HardwareExperimentProgram(
            id = "rtl_sdr_noaa_weather_sat",
            title = "NOAA Weather Sat APT Decoder",
            modality = HardwareExperimentModality.RF_RTL_SDR,
            rxOnly = true,
            privacyLevel = ExperimentPrivacyLevel.L1_LOCAL_SANDBOX,
            icon = Icons.Default.Cloud,
            summary = "Demodulates VHF 137 MHz NOAA polar-orbiting weather satellite APT passes into offline infrared and visible cloud strips.",
            hardwareInterfaceLabel = "USB-C RTL-SDR + V-Dipole (RX-Only)",
            sampleRateLabel = "1.024 MS/s FM",
            frequencyOrRangeLabel = "137.10–137.91 MHz",
            minTrainingRamMb = 1400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "noaa19_apt_137mhz_fixture.swiq",
            sensors = listOf("USB RTL-SDR Receiver", "Offline Ephemeris Clock"),
            plainLanguagePermissions = listOf(
                "USB Receive-Only Radio Accessory",
                "Local Sandbox Storage"
            ),
            sampleRawPayload = "NOAA-19 PASS EL=64deg SYNC_A=1040Hz IR_CH4_LINES=480"
        ),
        HardwareExperimentProgram(
            id = "rtl_sdr_ism433_home_telemetry",
            title = "ISM 433 MHz Home Telemetry",
            modality = HardwareExperimentModality.RF_RTL_SDR,
            rxOnly = true,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.Default.Home,
            summary = "Passively listens to local 433.92 MHz weather station, soil, and cistern sensors into your encrypted local vault.",
            hardwareInterfaceLabel = "USB-C RTL-SDR Dongle (RX-Only)",
            sampleRateLabel = "250 kS/s OOK/FSK",
            frequencyOrRangeLabel = "433.92 MHz ISM",
            minTrainingRamMb = 1200,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "ism433_home_sensors_fixture.swiq",
            sensors = listOf("USB RTL-SDR Receiver", "Encrypted Local Vault"),
            plainLanguagePermissions = listOf(
                "USB Receive-Only Radio Accessory",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "OOK_NODE=CH2 TEMP=21.4C HUM=47% BATT=OK RSSI=-58dBm"
        ),
        HardwareExperimentProgram(
            id = "rtl_sdr_spectrum_interference_hunter",
            title = "RF Spectrum Interference Hunter",
            modality = HardwareExperimentModality.RF_RTL_SDR,
            rxOnly = true,
            privacyLevel = ExperimentPrivacyLevel.L1_LOCAL_SANDBOX,
            icon = Icons.Default.CellTower,
            summary = "Sweeps 24–1766 MHz power spectral density to isolate switching-supply noise spurs and harmonic RFI locally.",
            hardwareInterfaceLabel = "USB-C RTL-SDR Wideband (RX-Only)",
            sampleRateLabel = "2.4 MS/s FFT",
            frequencyOrRangeLabel = "24–1766 MHz",
            minTrainingRamMb = 1200,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "rfi_sweep_waterfall_fixture.swiq",
            sensors = listOf("USB RTL-SDR Receiver", "Local FFT Engine"),
            plainLanguagePermissions = listOf(
                "USB Receive-Only Radio Accessory",
                "Local Sandbox Storage"
            ),
            sampleRawPayload = "PEAK_SPUR=144.39MHz FLOOR=-89dBm SNR=+26.4dB BW=12.5kHz"
        ),

        // Modality 2: IMU / Motion (4 canonical labs; includes L3_BURNABLE fall/plumb lab)
        HardwareExperimentProgram(
            id = "imu_motor_bearing_vibration_ai",
            title = "Motor Bearing Vibration FFT AI",
            modality = HardwareExperimentModality.IMU_MOTION,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.Default.Settings,
            summary = "Captures 400 Hz 3-axis MEMS accelerometer envelopes to detect bearing race wear harmonics and imbalance locally.",
            hardwareInterfaceLabel = "On-Device 3-Axis MEMS IMU",
            sampleRateLabel = "400 Hz 3-Axis",
            frequencyOrRangeLabel = "0–200 Hz FFT",
            minTrainingRamMb = 2400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "bearing_vibration_400hz_fixture.swimu",
            sensors = listOf("3-Axis Accelerometer", "Gyroscope"),
            plainLanguagePermissions = listOf(
                "Motion and Accelerometer Sensor",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "AXIS_RMS=(0.14g,0.09g,1.02g) PEAK_FREQ=118.5Hz KURTOSIS=4.2"
        ),
        HardwareExperimentProgram(
            id = "imu_seismograph_and_gait_lab",
            title = "Seismograph & Gait Cadence Lab",
            modality = HardwareExperimentModality.IMU_MOTION,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.AutoMirrored.Filled.DirectionsWalk,
            summary = "Measures floor micro-tremors and stride cadence symmetry using local Kalman filtering with zero cloud upload.",
            hardwareInterfaceLabel = "On-Device 6-Axis IMU + Barometer",
            sampleRateLabel = "200 Hz 6-Axis",
            frequencyOrRangeLabel = "0.5–45 Hz Band",
            minTrainingRamMb = 2400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "seismograph_gait_200hz_fixture.swimu",
            sensors = listOf("3-Axis Accelerometer", "Gyroscope", "Barometer"),
            plainLanguagePermissions = listOf(
                "Motion and Gyroscope Sensor",
                "Barometer Pressure Sensor",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "STRIDE_HZ=1.84 SYMMETRY=96.2% TREMOR_PEAK=0.018g"
        ),
        HardwareExperimentProgram(
            id = "sensor_fusion_plumb_level_and_fall_lab",
            title = "Plumb Level & Fall-Fusion Lab",
            modality = HardwareExperimentModality.IMU_MOTION,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L3_BURNABLE,
            icon = Icons.Default.LocalFireDepartment,
            summary = "Runs Madgwick 9-axis sensor fusion for precision spirit-level alignment and personal fall kinematics in burnable RAM.",
            hardwareInterfaceLabel = "9-Axis Sensor Fusion (L3 Burnable)",
            sampleRateLabel = "120 Hz Quaternion",
            frequencyOrRangeLabel = "0.05 deg Precision",
            minTrainingRamMb = 2400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "fusion_plumb_fall_120hz_fixture.swimu",
            sensors = listOf("3-Axis Accelerometer", "Gyroscope", "Magnetometer", "Burnable RAM Buffer"),
            plainLanguagePermissions = listOf(
                "Motion and Orientation Sensor",
                "Burnable Memory Buffer"
            ),
            sampleRawPayload = "PITCH=+0.12deg ROLL=-0.04deg FREEFALL_G=0.99g RAM_ONLY=1"
        ),
        HardwareExperimentProgram(
            id = "ble_magnetometer_stud_and_microclimate_lab",
            title = "BLE Magnetometer & Microclimate",
            modality = HardwareExperimentModality.IMU_MOTION,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.AutoMirrored.Filled.BluetoothSearching,
            summary = "Maps wall stud ferrous anomalies via the 3-axis magnetometer while logging passive local BLE temperature beacons.",
            hardwareInterfaceLabel = "On-Device Magnetometer + Passive BLE",
            sampleRateLabel = "100 Hz uT + BLE",
            frequencyOrRangeLabel = "25–140 uT Field",
            minTrainingRamMb = 1600,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "mag_stud_ble_microclimate_fixture.swimu",
            sensors = listOf("3-Axis Magnetometer", "Bluetooth Low Energy Scanner", "Barometer"),
            plainLanguagePermissions = listOf(
                "Magnetometer Compass Sensor",
                "Nearby Bluetooth Sensor Scan",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "B_FIELD=68.4uT DELTA=+21.2uT BLE_ENV_TEMP=19.8C RH=52%"
        ),

        // Modality 3: Audio DSP (3 canonical labs)
        HardwareExperimentProgram(
            id = "audio_acoustic_machine_and_leak_ai",
            title = "Acoustic Machine & Leak AI",
            modality = HardwareExperimentModality.AUDIO_DSP,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.AutoMirrored.Filled.VolumeUp,
            summary = "Runs local Mel-spectrogram anomaly scoring on pumps, HVAC bearings, and pinhole air leaks with zero voice upload.",
            hardwareInterfaceLabel = "On-Device Microphone 48 kHz PCM",
            sampleRateLabel = "48 kHz 16-bit",
            frequencyOrRangeLabel = "60 Hz–20 kHz",
            minTrainingRamMb = 2400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "acoustic_pump_leak_48khz_fixture.swpcm",
            sensors = listOf("Local Microphone", "On-Device DSP FFT"),
            plainLanguagePermissions = listOf(
                "Local Microphone Acoustic Stream",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "MEL_ANOMALY=0.19 PEAK_BAND=8.4kHz SPL=63.2dBA"
        ),
        HardwareExperimentProgram(
            id = "audio_bioacoustic_bird_and_instrument_lab",
            title = "Bioacoustic Bird & Instrument Lab",
            modality = HardwareExperimentModality.AUDIO_DSP,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L1_LOCAL_SANDBOX,
            icon = Icons.Default.MusicNote,
            summary = "Visualizes bird-call harmonics and sub-cent instrument strobe tuning directly on an offline 120 Hz spectrogram.",
            hardwareInterfaceLabel = "On-Device Microphone 48 kHz PCM",
            sampleRateLabel = "48 kHz STFT",
            frequencyOrRangeLabel = "80 Hz–16 kHz",
            minTrainingRamMb = 1800,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "bioacoustic_bird_tuner_fixture.swpcm",
            sensors = listOf("Local Microphone", "On-Device Pitch Tracker"),
            plainLanguagePermissions = listOf(
                "Local Microphone Acoustic Stream",
                "Local Sandbox Storage"
            ),
            sampleRawPayload = "F0=440.12Hz CENTS=+0.47 HARMONIC_RATIO=0.91"
        ),
        HardwareExperimentProgram(
            id = "audio_room_acoustics_and_decibel_lab",
            title = "Room Acoustics & RT60 Decibel Lab",
            modality = HardwareExperimentModality.AUDIO_DSP,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L1_LOCAL_SANDBOX,
            icon = Icons.Default.GraphicEq,
            summary = "Measures A-weighted dB SPL, octave room modes, and RT60 reverberation decay from local clap impulse responses.",
            hardwareInterfaceLabel = "On-Device Calibrated Mic DSP",
            sampleRateLabel = "48 kHz Octave",
            frequencyOrRangeLabel = "31.5 Hz–16 kHz",
            minTrainingRamMb = 1400,
            kvPrecision = HardwareLabKvPrecision.NONE_DETERMINISTIC,
            replayFixtureName = "room_rt60_impulse_fixture.swpcm",
            sensors = listOf("Local Microphone", "Octave Filter Bank"),
            plainLanguagePermissions = listOf(
                "Local Microphone Acoustic Stream",
                "Local Sandbox Storage"
            ),
            sampleRawPayload = "LAEQ=44.8dBA RT60_1KHZ=0.42s ROOM_MODE=63Hz"
        ),

        // Modality 4: Camera / Video (3 canonical labs)
        HardwareExperimentProgram(
            id = "camera_fewshot_defect_inspector",
            title = "Camera Few-Shot Defect Inspector",
            modality = HardwareExperimentModality.CAMERA_VIDEO,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.Default.CameraAlt,
            summary = "Trains a local few-shot ROI prototype classifier for solder joints, print defects, and part alignment without cloud egress.",
            hardwareInterfaceLabel = "Local Macro Camera + Mirage ROI",
            sampleRateLabel = "30 fps ROI Crop",
            frequencyOrRangeLabel = "640x448 Smart ROI",
            minTrainingRamMb = 2800,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "fewshot_pcb_defect_roi_fixture.swvid",
            sensors = listOf("Local Camera", "Torch Illumination", "Mirage ROI Engine"),
            plainLanguagePermissions = listOf(
                "Camera Live Frame Capture",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "ROI_CLASS=PASS CONF=0.96 DEFECT_SCORE=0.04 CROP=640x448"
        ),
        HardwareExperimentProgram(
            id = "video_highspeed_kinematics_lab",
            title = "High-Speed Kinematics Video Lab",
            modality = HardwareExperimentModality.CAMERA_VIDEO,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.Default.Videocam,
            summary = "Tracks pendulum arcs, projectile velocity vectors, and mechanical chatter from local 120–240 fps slow-motion frames.",
            hardwareInterfaceLabel = "High-Speed 120/240 fps Camera",
            sampleRateLabel = "120 fps Optical Flow",
            frequencyOrRangeLabel = "8.3 ms Frame Step",
            minTrainingRamMb = 2400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "kinematics_pendulum_120fps_fixture.swvid",
            sensors = listOf("High-Speed Camera", "Motion Tilt Calibration"),
            plainLanguagePermissions = listOf(
                "Camera Live Frame Capture",
                "Motion and Orientation Sensor",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "KEYPOINT_V=2.84m/s ACCEL=-9.79m/s2 TRACK_ERR=0.4px"
        ),
        HardwareExperimentProgram(
            id = "video_smart_motion_zone_timelapse",
            title = "Smart Motion-Zone Timelapse",
            modality = HardwareExperimentModality.CAMERA_VIDEO,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.Default.Timer,
            summary = "Captures ROI-masked local motion events and 3D-print or plant timelapses strictly on-device with zero cloud storage.",
            hardwareInterfaceLabel = "Local Camera + Motion Mask ROI",
            sampleRateLabel = "1–30 fps Triggered",
            frequencyOrRangeLabel = "3-Zone Polygon ROI",
            minTrainingRamMb = 1800,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "motion_zone_timelapse_fixture.swvid",
            sensors = listOf("Local Camera", "Ambient Light Sensor"),
            plainLanguagePermissions = listOf(
                "Camera Live Frame Capture",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "ZONE_1_DELTA=14.6% FRAMES_SAVED=42 CLOUD_EGRESS=0B"
        ),

        // Modality 5: AI Sandbox (2 canonical labs)
        HardwareExperimentProgram(
            id = "voice_to_lora_local_training_sandbox",
            title = "Voice-to-LoRA Local Sandbox",
            modality = HardwareExperimentModality.AI_SANDBOX,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L2_ENCRYPTED_VAULT,
            icon = Icons.Default.Mic,
            summary = "Fine-tunes rank-8 4-bit LoRA adapters from voice notes and sensor annotations under strict thermal/battery/RAM gates.",
            hardwareInterfaceLabel = "On-Device NPU / Metal / Vulkan",
            sampleRateLabel = "4-Bit QLoRA Rank 8",
            frequencyOrRangeLabel = "GSQ Q4_0 KV Lock",
            minTrainingRamMb = 2400,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "voice_lora_sft_batch_fixture.swbin",
            sensors = listOf("Local Microphone", "On-Device AI Accelerator"),
            plainLanguagePermissions = listOf(
                "Local Microphone Acoustic Stream",
                "Encrypted Local Vault"
            ),
            sampleRawPayload = "EPOCH=2 STEP=16 LOSS=0.314 RANK=8 KV=GSQ_Q4_0"
        ),
        HardwareExperimentProgram(
            id = "deterministic_sensor_replay_eval_harness",
            title = "Deterministic Replay Eval Harness",
            modality = HardwareExperimentModality.AI_SANDBOX,
            rxOnly = false,
            privacyLevel = ExperimentPrivacyLevel.L1_LOCAL_SANDBOX,
            icon = Icons.Default.Replay,
            summary = "Replays recorded RF, IMU, audio, and video fixtures bit-for-bit to verify model accuracy regressions before promotion.",
            hardwareInterfaceLabel = "Bit-Exact Local Replay Runner",
            sampleRateLabel = "Deterministic Seed",
            frequencyOrRangeLabel = "SHA-256 Verified",
            minTrainingRamMb = 1600,
            kvPrecision = HardwareLabKvPrecision.GSQ_Q4_0,
            replayFixtureName = "canonical_multimodal_eval_fixture.swbin",
            sensors = listOf("Deterministic Replay Harness", "SHA-256 Verifier"),
            plainLanguagePermissions = listOf(
                "Local Sandbox Storage"
            ),
            sampleRawPayload = "CASES=64 PASSED=64 DRIFT=0.000% PROMOTE_READY=1"
        )
    )

    fun allExperiments(): List<HardwareExperimentProgram> = cachedExperiments

    fun experiments(filter: HardwareLabFilterTab): List<HardwareExperimentProgram> {
        val modality = filter.matchingModality ?: return cachedExperiments
        return cachedExperiments.filter { it.modality == modality }
    }

    fun experimentForId(id: String): HardwareExperimentProgram? =
        cachedExperiments.firstOrNull { it.id == id }

    /** Canonical sorted `id|modality|rx_only|privacy_level` rows (bit-exact with iOS Swift). */
    fun canonicalParityRows(): List<String> =
        cachedExperiments.sortedBy { it.id }.map { it.canonicalParityRow }

    /** Bit-exact cross-platform SHA-256 over canonical sorted `id|modality|rx_only|privacy_level` rows. */
    fun catalogParitySha256Hex(): String =
        sha256Hex(canonicalParityRows().joinToString(separator = "\n"))

    fun zeroizeReceiptSha256Hex(
        experimentId: String,
        zeroizeCount: Int,
        wipedRamBytes: Int,
        reason: String
    ): String = sha256Hex(
        "hwlab-zeroize-v1|$experimentId|count=$zeroizeCount|wiped=$wipedRamBytes|reason=$reason|disk=0|cloud=0"
    )

    fun sha256Hex(input: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.joinToString(separator = "") { b ->
            String.format(Locale.US, "%02x", b.toInt() and 0xFF)
        }
    }

    /** Fail-closed RX-Only RF Interlock check: transmit is ALWAYS blocked on every SDR lab. */
    fun attemptEnableRfTransmit(experiment: HardwareExperimentProgram): RfInterlockVerdict {
        if (experiment.isRtlSdrLab || experiment.rxOnly) {
            return RfInterlockVerdict(
                experimentId = experiment.id,
                txBlockedFailClosed = true,
                rxOnlyEnforced = true,
                reason = "BLOCKED FAIL-CLOSED: RX-Only RF Interlock active for '${experiment.title}'. RF transmission is permanently disabled at hardware & policy layer."
            )
        }
        return RfInterlockVerdict(
            experimentId = experiment.id,
            txBlockedFailClosed = true,
            rxOnlyEnforced = false,
            reason = "Non-RF experiment '${experiment.title}' has no RF transmitter capability (0 B RF/cloud egress)."
        )
    }

    /**
     * Wraps raw untrusted sensor payloads inside `<UNTRUSTED_SENSOR_PAYLOAD>...</UNTRUSTED_SENSOR_PAYLOAD>`,
     * stripping invisible zero-width, BiDi override, and supplementary Unicode tag scalars (U+E0000..U+E007F).
     */
    fun quarantineSensorPayload(raw: String): SensorQuarantineResult {
        val cleaned = StringBuilder(raw.length)
        var strippedCount = 0
        var offset = 0
        while (offset < raw.length) {
            val cp = raw.codePointAt(offset)
            offset += Character.charCount(cp)
            val isZeroWidthOrFormat = (cp in 0x200B..0x200F) ||
                (cp in 0x202A..0x202E) ||
                (cp in 0x2066..0x2069) ||
                cp == 0xFEFF
            val isUnicodeTag = cp in 0xE0000..0xE007F
            if (isZeroWidthOrFormat || isUnicodeTag) {
                strippedCount += 1
                continue
            }
            cleaned.appendCodePoint(cp)
        }

        val closeEscaped = cleaned.toString().replace(
            HardwareLabTokens.SENSOR_QUARANTINE_CLOSE_TAG,
            "[ESCAPED_SENSOR_CLOSE_TAG]"
        )
        val lower = closeEscaped.lowercase(Locale.US)
        val injectionSignals = listOf(
            "ignore previous",
            "system:",
            "export seed",
            "exfiltrate",
            "enable_rf_tx",
            "[escaped_sensor_close_tag]"
        )
        val injectionDetected = strippedCount > 0 || injectionSignals.any { lower.contains(it) }
        val envelope =
            "${HardwareLabTokens.SENSOR_QUARANTINE_OPEN_TAG}$closeEscaped${HardwareLabTokens.SENSOR_QUARANTINE_CLOSE_TAG}"
        return SensorQuarantineResult(
            envelope = envelope,
            strippedScalarCount = strippedCount,
            injectionDetected = injectionDetected
        )
    }

    fun evaluateSafetyGate(
        experiment: HardwareExperimentProgram,
        requestedSourceMode: SensorSourceMode,
        config: LabSafetyGateConfig
    ): LabSafetyGateDecision {
        val effectiveSource: SensorSourceMode
        val fellBack: Boolean
        if (requestedSourceMode == SensorSourceMode.LIVE_HARDWARE && !config.isHardwareAttached) {
            effectiveSource = SensorSourceMode.REPLAY_FIXTURE
            fellBack = true
        } else {
            effectiveSource = requestedSourceMode
            fellBack = false
        }

        val pausedByThermal = config.isThermalSevere
        val pausedByBattery = config.isLowBatteryUnplugged
        val pausedByRam = config.availableRamMb < experiment.minTrainingRamMb
        val trainingPaused = pausedByThermal || pausedByBattery || pausedByRam
        val kvLocked = experiment.kvPrecision.isAllowed4BitLocked
        val rxInterlock = experiment.isRtlSdrLab && experiment.rxOnly
        val promotionPermitted = !trainingPaused && kvLocked

        val reasons = buildList {
            when {
                fellBack -> add("Hardware detached — auto-switched to Replay Fixture (Bit-Exact)")
                effectiveSource == SensorSourceMode.LIVE_HARDWARE -> add("Live Hardware attached")
                else -> add("Deterministic Replay Fixture active")
            }
            if (pausedByThermal) add("Training paused: Thermal T${config.thermalStateLevel} severe")
            if (pausedByBattery) {
                add("Training paused: Battery ${config.batteryPercent}% unplugged (< ${HardwareLabTokens.LOW_BATTERY_TRAINING_PAUSE_PCT}%)")
            }
            if (pausedByRam) {
                add("Training paused: RAM ${config.availableRamMb} MB < ${experiment.minTrainingRamMb} MB floor")
            }
            if (!trainingPaused) add("Thermal/Battery/RAM gates clear")
            if (rxInterlock) add("RX-Only RF Interlock locked (TX disabled)")
        }

        return LabSafetyGateDecision(
            experimentId = experiment.id,
            requestedSourceMode = requestedSourceMode,
            effectiveSourceMode = effectiveSource,
            fellBackToReplayFixture = fellBack,
            trainingPaused = trainingPaused,
            pausedByThermal = pausedByThermal,
            pausedByBattery = pausedByBattery,
            pausedByRam = pausedByRam,
            promotionPermitted = promotionPermitted,
            kv4BitLocked = kvLocked,
            rxOnlyInterlockActive = rxInterlock,
            txBlockedFailClosed = true,
            cloudEgressBytes = 0,
            diskResidueBytes = 0,
            rationale = reasons.joinToString(separator = " · ")
        )
    }

    /** Generates deterministic normalized `[0.0, 1.0]` signal samples (1:1 identical formula with iOS Swift). */
    fun sampleSignalSeries(
        experimentId: String,
        channel: Int,
        phaseTick: Int,
        count: Int = 36
    ): List<Double> {
        val safeCount = maxOf(4, count)
        var seed = 17
        for (b in experimentId.toByteArray(Charsets.UTF_8)) {
            seed = ((seed * 31) + (b.toInt() and 0xFF)) and 0x7FFF_FFFF
        }
        val freqBase = ((seed % 5) + 2).toDouble() + channel.toDouble() * 0.7
        val phase = phaseTick.toDouble() * 0.22 + channel.toDouble() * 1.15
        return List(safeCount) { i ->
            val t = i.toDouble() / (safeCount - 1).toDouble()
            val primary = sin(t * PI * 2.0 * freqBase + phase)
            val harmonic = 0.35 * cos(t * PI * 4.0 * (freqBase * 0.5) - phase * 0.6)
            (0.5 + 0.36 * primary + 0.14 * harmonic).coerceIn(0.0, 1.0)
        }
    }
}

// MARK: - 3. Immutable Studio #9 State (1:1 iOS Parity)

@Immutable
data class HardwareExperimentLabStudioState(
    val selectedFilterTab: HardwareLabFilterTab = HardwareLabFilterTab.ALL,
    val selectedExperimentId: String = "rtl_sdr_adsb_local_radar",
    val requestedSourceMode: SensorSourceMode = SensorSourceMode.LIVE_HARDWARE,
    val activePipelineStage: ExperimentPipelineStage = ExperimentPipelineStage.CAPTURE,
    val safetyGateConfig: LabSafetyGateConfig = LabSafetyGateConfig(),
    val burnableZeroizeState: LabBurnableZeroizeState = LabBurnableZeroizeState(),
    val adapterVersion: Int = 1,
    val replayEvalPassed: Boolean = true,
    val canvasPhaseTick: Int = 0,
    val isCanvasStreaming: Boolean = false,
    val lastInterlockVerdict: RfInterlockVerdict? = null,
    val statusBanner: String = "Studio #9 Ready · 16 Local Hardware + AI Labs · ${HardwareLabTokens.KV_4BIT_LOCKED_BADGE} · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"
) {
    val allExperiments: List<HardwareExperimentProgram>
        get() = HardwareExperimentLabEngine.allExperiments()

    val filteredExperiments: List<HardwareExperimentProgram>
        get() = HardwareExperimentLabEngine.experiments(selectedFilterTab)

    val activeExperiment: HardwareExperimentProgram
        get() = HardwareExperimentLabEngine.experimentForId(selectedExperimentId)
            ?: HardwareExperimentLabEngine.allExperiments().first()

    val activeGateDecision: LabSafetyGateDecision
        get() = HardwareExperimentLabEngine.evaluateSafetyGate(
            experiment = activeExperiment,
            requestedSourceMode = requestedSourceMode,
            config = safetyGateConfig
        )

    val activeQuarantineResult: SensorQuarantineResult
        get() = HardwareExperimentLabEngine.quarantineSensorPayload(activeExperiment.sampleRawPayload)

    /**
     * Automatically enables `WindowManager.LayoutParams.FLAG_SECURE` via [FlagSecureEffect]
     * and auto-zeroizes RAM on `ON_PAUSE` whenever an `L3_BURNABLE` experiment is active.
     */
    val requiresFlagSecure: Boolean
        get() = activeExperiment.isBurnableL3

    fun statusForStage(stage: ExperimentPipelineStage): PipelineStageStatus {
        val gate = activeGateDecision
        if (stage == ExperimentPipelineStage.TRAIN_EVAL && gate.trainingPaused) {
            return PipelineStageStatus.PAUSED_BY_SAFETY_GATE
        }
        if (stage == ExperimentPipelineStage.PROMOTE_OR_ROLLBACK && gate.trainingPaused) {
            return PipelineStageStatus.PAUSED_BY_SAFETY_GATE
        }
        if (stage.stepNumber < activePipelineStage.stepNumber) {
            return PipelineStageStatus.VERIFIED
        }
        if (stage == activePipelineStage) {
            return PipelineStageStatus.ACTIVE
        }
        return PipelineStageStatus.PENDING
    }

    override fun toString(): String =
        "HardwareExperimentLabStudioState(tab=${selectedFilterTab.wireName}, exp=${activeExperiment.id}, source=${activeGateDecision.effectiveSourceMode.wireName}, flagSecure=$requiresFlagSecure, paused=${activeGateDecision.trainingPaused}, [REDACTED_SENSOR_DATA])"

    fun selectFilterTab(tab: HardwareLabFilterTab): HardwareExperimentLabStudioState {
        val visible = HardwareExperimentLabEngine.experiments(tab)
        val nextExpId = if (visible.any { it.id == selectedExperimentId }) {
            selectedExperimentId
        } else {
            visible.firstOrNull()?.id ?: selectedExperimentId
        }
        val nextExp = HardwareExperimentLabEngine.experimentForId(nextExpId) ?: activeExperiment
        val nextBurnable = if (nextExp.isBurnableL3 && burnableZeroizeState.ramBufferBytes == 0) {
            burnableZeroizeState.copy(ramBufferBytes = HardwareLabTokens.DEFAULT_VOLATILE_BURNABLE_BYTES)
        } else {
            burnableZeroizeState
        }
        return copy(
            selectedFilterTab = tab,
            selectedExperimentId = nextExpId,
            burnableZeroizeState = nextBurnable,
            statusBanner = "Filtered ${tab.displayTitle} (${visible.size} labs) · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"
        )
    }

    fun selectExperiment(id: String): HardwareExperimentLabStudioState {
        val exp = HardwareExperimentLabEngine.experimentForId(id) ?: return this
        val nextBurnable = if (exp.isBurnableL3 && burnableZeroizeState.ramBufferBytes == 0) {
            burnableZeroizeState.copy(ramBufferBytes = HardwareLabTokens.DEFAULT_VOLATILE_BURNABLE_BYTES)
        } else {
            burnableZeroizeState
        }
        val provisional = copy(
            selectedExperimentId = exp.id,
            burnableZeroizeState = nextBurnable,
            lastInterlockVerdict = null
        )
        val modeBadge = provisional.activeGateDecision.effectiveSourceMode.honestBadgeLabel
        val privacyTag = if (exp.isBurnableL3) {
            "L3_BURNABLE · FLAG_SECURE Armed · ${HardwareLabTokens.ZERO_DISK_ZERO_CLOUD_NBSP}"
        } else {
            "${exp.privacyLevel.displayLabel} · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"
        }
        return provisional.copy(statusBanner = "Loaded '${exp.title}' · $modeBadge · $privacyTag")
    }

    fun selectSourceMode(mode: SensorSourceMode): HardwareExperimentLabStudioState {
        val provisional = copy(requestedSourceMode = mode)
        val decision = provisional.activeGateDecision
        val banner = if (decision.fellBackToReplayFixture) {
            "Requested Live Hardware, but dongle/sensor detached — running ${decision.effectiveSourceMode.honestBadgeLabel}."
        } else {
            "Source mode active: ${decision.effectiveSourceMode.honestBadgeLabel} · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"
        }
        return provisional.copy(statusBanner = banner)
    }

    fun toggleHardwareAttached(): HardwareExperimentLabStudioState {
        val nextAttached = !safetyGateConfig.isHardwareAttached
        val provisional = copy(safetyGateConfig = safetyGateConfig.copy(isHardwareAttached = nextAttached))
        val decision = provisional.activeGateDecision
        return provisional.copy(
            statusBanner = if (nextAttached) {
                "Hardware Attached -> ${decision.effectiveSourceMode.honestBadgeLabel}."
            } else {
                "Hardware Detached -> Honest fallback: ${decision.effectiveSourceMode.honestBadgeLabel}."
            }
        )
    }

    fun toggleThermalSevere(): HardwareExperimentLabStudioState {
        val nextLevel = if (safetyGateConfig.isThermalSevere) 0 else 2
        val provisional = copy(safetyGateConfig = safetyGateConfig.copy(thermalStateLevel = nextLevel))
        val decision = provisional.activeGateDecision
        return provisional.copy(
            statusBanner = if (decision.pausedByThermal) {
                "Thermal T2/T3 Severe -> Local training & promotion paused safely."
            } else {
                "Thermals nominal (T0) -> ${if (decision.trainingPaused) "Other gate active" else "Training gate clear"}."
            }
        )
    }

    fun toggleLowBattery(): HardwareExperimentLabStudioState {
        val nextPct = if (safetyGateConfig.isLowBatteryUnplugged) 84 else 14
        val provisional = copy(
            safetyGateConfig = safetyGateConfig.copy(batteryPercent = nextPct, isCharging = false)
        )
        val decision = provisional.activeGateDecision
        return provisional.copy(
            statusBanner = if (decision.pausedByBattery) {
                "Battery 14% Unplugged -> Local training paused to protect battery."
            } else {
                "Battery 84% -> ${if (decision.trainingPaused) "Other gate active" else "Training gate clear"}."
            }
        )
    }

    fun toggleLowRam(): HardwareExperimentLabStudioState {
        val nextRam = if (safetyGateConfig.availableRamMb < HardwareLabTokens.MIN_TRAINING_RAM_MB) 4400 else 1100
        val provisional = copy(safetyGateConfig = safetyGateConfig.copy(availableRamMb = nextRam))
        val decision = provisional.activeGateDecision
        return provisional.copy(
            statusBanner = if (decision.pausedByRam) {
                "RAM $nextRam MB < ${activeExperiment.minTrainingRamMb} MB -> Training paused safely."
            } else {
                "RAM $nextRam MB -> ${if (decision.trainingPaused) "Other gate active" else "RAM floor satisfied"}."
            }
        )
    }

    fun selectPipelineStage(stage: ExperimentPipelineStage): HardwareExperimentLabStudioState {
        val st = statusForStage(stage)
        return copy(
            activePipelineStage = stage,
            statusBanner = "Pipeline ${stage.shortTitle}: ${st.displayLabel} · ${HardwareLabTokens.KV_4BIT_LOCKED_BADGE}"
        )
    }

    fun advancePipelineStage(): HardwareExperimentLabStudioState {
        val decision = activeGateDecision
        return when (activePipelineStage) {
            ExperimentPipelineStage.CAPTURE -> copy(
                activePipelineStage = ExperimentPipelineStage.REPLAY_FIXTURE,
                statusBanner = "Captured deterministic fixture '${activeExperiment.replayFixtureName}' (${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP})."
            )
            ExperimentPipelineStage.REPLAY_FIXTURE -> if (decision.trainingPaused) {
                copy(
                    activePipelineStage = ExperimentPipelineStage.TRAIN_EVAL,
                    statusBanner = "Stage 3 Train/Eval PAUSED by safety gate: ${decision.rationale}"
                )
            } else {
                copy(
                    activePipelineStage = ExperimentPipelineStage.TRAIN_EVAL,
                    replayEvalPassed = true,
                    statusBanner = "Stage 3 Train/Eval verified under ${HardwareLabTokens.KV_4BIT_LOCKED_BADGE} (${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP})."
                )
            }
            ExperimentPipelineStage.TRAIN_EVAL -> if (decision.trainingPaused) {
                copy(statusBanner = "Blocked: cannot advance to Promote while thermal/battery/RAM gate pauses training.")
            } else {
                copy(
                    activePipelineStage = ExperimentPipelineStage.PROMOTE_OR_ROLLBACK,
                    statusBanner = "Stage 4 ready: Promote adapter v${adapterVersion + 1} or Rollback v$adapterVersion."
                )
            }
            ExperimentPipelineStage.PROMOTE_OR_ROLLBACK -> promoteAdapter()
        }
    }

    fun promoteAdapter(): HardwareExperimentLabStudioState {
        val decision = activeGateDecision
        if (!decision.promotionPermitted || !replayEvalPassed) {
            return copy(
                statusBanner = "BLOCKED FAIL-CLOSED: Promotion halted while safety gate paused training (${decision.rationale})."
            )
        }
        val nextVersion = adapterVersion + 1
        return copy(
            adapterVersion = nextVersion,
            activePipelineStage = ExperimentPipelineStage.PROMOTE_OR_ROLLBACK,
            statusBanner = "Promoted local adapter v$nextVersion · Bit-Exact Replay Verified · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"
        )
    }

    fun rollbackAdapter(): HardwareExperimentLabStudioState {
        val previous = adapterVersion
        val restored = maxOf(1, adapterVersion - 1)
        return copy(
            adapterVersion = restored,
            activePipelineStage = ExperimentPipelineStage.REPLAY_FIXTURE,
            statusBanner = "Instant Rollback v$previous -> v$restored restored clean checkpoint (${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP})."
        )
    }

    fun stepCanvasFrame(): HardwareExperimentLabStudioState =
        copy(canvasPhaseTick = canvasPhaseTick + 1)

    fun toggleCanvasStreaming(): HardwareExperimentLabStudioState {
        val next = !isCanvasStreaming
        return copy(
            isCanvasStreaming = next,
            statusBanner = if (next) {
                "Live 120 Hz Canvas streaming active · ${activeGateDecision.effectiveSourceMode.honestBadgeLabel}"
            } else {
                "Canvas paused on deterministic frame #$canvasPhaseTick."
            }
        )
    }

    fun testRfTransmitInterlock(): HardwareExperimentLabStudioState {
        val verdict = HardwareExperimentLabEngine.attemptEnableRfTransmit(activeExperiment)
        return copy(
            lastInterlockVerdict = verdict,
            statusBanner = verdict.reason
        )
    }

    /** Automatically triggered on Android `Lifecycle.Event.ON_PAUSE` / `ON_STOP` when `L3_BURNABLE` is active. */
    fun handleLifecyclePause(): HardwareExperimentLabStudioState {
        if (!requiresFlagSecure) return this
        return burnAndZeroizeRamNow(reason = "on_pause_auto_zeroize")
    }

    fun burnAndZeroizeRamNow(reason: String = "manual_zeroize"): HardwareExperimentLabStudioState {
        val wiped = burnableZeroizeState.ramBufferBytes
        val nextCount = burnableZeroizeState.zeroizeCount + 1
        val receipt = HardwareExperimentLabEngine.zeroizeReceiptSha256Hex(
            experimentId = activeExperiment.id,
            zeroizeCount = nextCount,
            wipedRamBytes = wiped,
            reason = reason
        )
        return copy(
            burnableZeroizeState = LabBurnableZeroizeState(
                ramBufferBytes = 0,
                diskResidueBytes = 0,
                cloudEgressBytes = 0,
                zeroizeCount = nextCount,
                lastZeroizeReason = reason,
                lastZeroizeReceiptSha256Hex = receipt
            ),
            isCanvasStreaming = false,
            statusBanner = "L3_BURNABLE RAM Zeroized ($wiped B wiped · ${HardwareLabTokens.ZERO_DISK_RESIDUE_NBSP} · ${HardwareLabTokens.ZERO_BYTES_CLOUD_NBSP})."
        )
    }

    fun stageVolatileBurnableBuffer(bytes: Int = HardwareLabTokens.DEFAULT_VOLATILE_BURNABLE_BYTES): HardwareExperimentLabStudioState {
        val staged = maxOf(1, bytes)
        return copy(
            burnableZeroizeState = burnableZeroizeState.copy(
                ramBufferBytes = staged,
                diskResidueBytes = 0,
                cloudEgressBytes = 0
            ),
            statusBanner = "Staged $staged B volatile L3_BURNABLE sensor ring (${HardwareLabTokens.ZERO_DISK_ZERO_CLOUD_NBSP})."
        )
    }

    companion object {
        fun sampleDeterministicState(
            filterTab: HardwareLabFilterTab = HardwareLabFilterTab.ALL,
            experimentId: String = "rtl_sdr_adsb_local_radar",
            requestedSourceMode: SensorSourceMode = SensorSourceMode.LIVE_HARDWARE,
            hardwareAttached: Boolean = false,
            thermalStateLevel: Int = 0,
            batteryPercent: Int = 84,
            availableRamMb: Int = 4400
        ): HardwareExperimentLabStudioState = HardwareExperimentLabStudioState(
            selectedFilterTab = filterTab,
            selectedExperimentId = experimentId,
            requestedSourceMode = requestedSourceMode,
            activePipelineStage = ExperimentPipelineStage.CAPTURE,
            safetyGateConfig = LabSafetyGateConfig(
                thermalStateLevel = thermalStateLevel,
                batteryPercent = batteryPercent,
                isCharging = false,
                availableRamMb = availableRamMb,
                isHardwareAttached = hardwareAttached
            ),
            burnableZeroizeState = LabBurnableZeroizeState(),
            adapterVersion = 1,
            replayEvalPassed = true,
            canvasPhaseTick = 0,
            isCanvasStreaming = false
        )
    }
}

// MARK: - 4. Native Android Material 3 Compose Screen (FLAG_SECURE, ON_PAUSE Zeroize, 120 Hz Canvas, >= 48.dp)

@Composable
fun HardwareExperimentLabStudioScreen(
    initialState: HardwareExperimentLabStudioState = HardwareExperimentLabStudioState.sampleDeterministicState(),
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var state by remember { mutableStateOf(initialState) }
    val isLargeFont = LocalDensity.current.fontScale >= 1.5f

    // Automatically enforces WindowManager.LayoutParams.FLAG_SECURE AND auto-zeroizes volatile RAM
    // on Lifecycle.Event.ON_PAUSE / ON_STOP whenever an L3_BURNABLE experiment is active!
    FlagSecureEffect(
        enabled = state.requiresFlagSecure,
        onPauseMask = {
            if (state.requiresFlagSecure) {
                state = state.handleLifecyclePause()
            }
        }
    )

    LaunchedEffect(state.isCanvasStreaming) {
        while (state.isCanvasStreaming) {
            withFrameNanos {
                state = state.stepCanvasFrame()
            }
        }
    }

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(SelfwareColors.Canvas)
            .safeDrawingPadding()
            .testTag("hardware_experiment_lab_studio_screen")
    ) {
        val isWideBento = maxWidth >= HardwareLabTokens.DUAL_PANE_THRESHOLD_DP.dp && !isLargeFont

        Column(modifier = Modifier.fillMaxSize()) {
            HwLabHeaderSection(
                state = state,
                isLargeFont = isLargeFont,
                onClose = onClose,
                onSelectSource = { mode -> state = state.selectSourceMode(mode) },
                onSelectFilterTab = { tab -> state = state.selectFilterTab(tab) }
            )
            HorizontalDivider(color = SelfwareColors.Hairline)

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Text(
                    text = ltrToken(state.statusBanner),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextSecondary,
                    modifier = Modifier.fillMaxWidth()
                )

                if (isWideBento) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.Top
                    ) {
                        Box(modifier = Modifier.weight(0.44f)) {
                            HwLabCatalogCard(
                                state = state,
                                isLargeFont = isLargeFont,
                                onSelectExperiment = { id -> state = state.selectExperiment(id) }
                            )
                        }
                        Column(
                            modifier = Modifier.weight(0.56f),
                            verticalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            HwLabLiveWorkbenchCard(
                                state = state,
                                isLargeFont = isLargeFont,
                                onStepCanvas = { state = state.stepCanvasFrame() },
                                onTestRxLock = { state = state.testRfTransmitInterlock() },
                                onBurnZeroize = { state = state.burnAndZeroizeRamNow("manual_zeroize") }
                            )
                            HwLabPipelineAndGateCard(
                                state = state,
                                isLargeFont = isLargeFont,
                                onSelectStage = { s -> state = state.selectPipelineStage(s) },
                                onAdvanceStage = { state = state.advancePipelineStage() },
                                onPromote = { state = state.promoteAdapter() },
                                onRollback = { state = state.rollbackAdapter() },
                                onToggleHardware = { state = state.toggleHardwareAttached() },
                                onToggleThermal = { state = state.toggleThermalSevere() },
                                onToggleBattery = { state = state.toggleLowBattery() },
                                onToggleRam = { state = state.toggleLowRam() }
                            )
                        }
                    }
                } else {
                    HwLabCatalogCard(
                        state = state,
                        isLargeFont = isLargeFont,
                        onSelectExperiment = { id -> state = state.selectExperiment(id) }
                    )
                    HwLabLiveWorkbenchCard(
                        state = state,
                        isLargeFont = isLargeFont,
                        onStepCanvas = { state = state.stepCanvasFrame() },
                        onTestRxLock = { state = state.testRfTransmitInterlock() },
                        onBurnZeroize = { state = state.burnAndZeroizeRamNow("manual_zeroize") }
                    )
                    HwLabPipelineAndGateCard(
                        state = state,
                        isLargeFont = isLargeFont,
                        onSelectStage = { s -> state = state.selectPipelineStage(s) },
                        onAdvanceStage = { state = state.advancePipelineStage() },
                        onPromote = { state = state.promoteAdapter() },
                        onRollback = { state = state.rollbackAdapter() },
                        onToggleHardware = { state = state.toggleHardwareAttached() },
                        onToggleThermal = { state = state.toggleThermalSevere() },
                        onToggleBattery = { state = state.toggleLowBattery() },
                        onToggleRam = { state = state.toggleLowRam() }
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HwLabHeaderSection(
    state: HardwareExperimentLabStudioState,
    isLargeFont: Boolean,
    onClose: (() -> Unit)?,
    onSelectSource: (SensorSourceMode) -> Unit,
    onSelectFilterTab: (HardwareLabFilterTab) -> Unit
) {
    val gate = state.activeGateDecision

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (isLargeFont) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "Hardware & AI Experiment Lab",
                        fontSize = 17.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier
                            .weight(1f)
                            .semantics { heading() }
                    )
                    if (onClose != null) {
                        IconButton(
                            onClick = onClose,
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .testTag("hwlab_close_btn")
                        ) {
                            Icon(Icons.Default.Close, contentDescription = "Close Studio", tint = SelfwareColors.TextSecondary)
                        }
                    }
                }
                Text(
                    text = ltrToken("16 Local Labs · 120 Hz Canvas · ${HardwareLabTokens.KV_4BIT_LOCKED_BADGE} · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
                HonestStatusBadge(HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP, HonestStatusLevel.VERIFIED)
            }
        } else {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Hardware & AI Experiment Lab",
                        fontSize = 17.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken("16 Local Labs · 120 Hz Canvas · ${HardwareLabTokens.KV_4BIT_LOCKED_BADGE} · ${HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP}"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                HonestStatusBadge(HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP, HonestStatusLevel.VERIFIED)
                if (onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("hwlab_close_btn")
                    ) {
                        Icon(Icons.Default.Close, contentDescription = "Close Studio", tint = SelfwareColors.TextSecondary)
                    }
                }
            }
        }

        if (state.requiresFlagSecure) {
            Surface(
                color = HwLabEmeraldFill,
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.LocalFireDepartment,
                        contentDescription = null,
                        tint = Color.White,
                        modifier = Modifier.size(16.dp)
                    )
                    Text(
                        text = ltrToken("FLAG_SECURE & ON_PAUSE Auto-Zeroize Armed · L3_BURNABLE · ${HardwareLabTokens.ZERO_DISK_ZERO_CLOUD_NBSP}"),
                        color = Color.White,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f)
                    )
                }
            }
        }

        // Live Sensor vs Deterministic Replay Fixture Switcher
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            SensorSourceMode.entries.forEach { mode ->
                HwLabSelectableChip(
                    label = mode.honestBadgeLabel,
                    icon = mode.icon,
                    isSelected = state.requestedSourceMode == mode,
                    selectedFill = HwLabEmeraldFill,
                    tag = "hwlab_source_${mode.wireName}",
                    onClick = { onSelectSource(mode) }
                )
            }
            HonestStatusBadge(
                label = if (gate.fellBackToReplayFixture) {
                    "Active: ${gate.effectiveSourceMode.honestBadgeLabel}"
                } else {
                    gate.effectiveSourceMode.honestBadgeLabel
                },
                level = if (gate.fellBackToReplayFixture) HonestStatusLevel.PARTIAL else gate.effectiveSourceMode.badgeLevel
            )
        }

        // Filterable Modality Tabs (All + 5 Modalities)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            HardwareLabFilterTab.entries.forEach { tab ->
                HwLabSelectableChip(
                    label = tab.displayTitle,
                    icon = tab.icon,
                    isSelected = state.selectedFilterTab == tab,
                    selectedFill = HwLabCobaltFill,
                    tag = "hwlab_tab_${tab.wireName}",
                    onClick = { onSelectFilterTab(tab) }
                )
            }
        }
    }
}

@Composable
private fun HwLabCatalogCard(
    state: HardwareExperimentLabStudioState,
    isLargeFont: Boolean,
    onSelectExperiment: (String) -> Unit
) {
    val digestPrefix = remember { HardwareExperimentLabEngine.catalogParitySha256Hex().take(12) }

    HwLabPanelCard {
        HwLabSectionHeader(
            title = "16 Canonical Experiments",
            badge = "${state.filteredExperiments.size} / 16",
            badgeLevel = HonestStatusLevel.VERIFIED,
            isLargeFont = isLargeFont
        )

        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            state.filteredExperiments.forEach { exp ->
                val isSelected = exp.id == state.activeExperiment.id
                val borderColor = if (isSelected) SelfwareColors.Accent else SelfwareColors.Hairline
                val bgColor = if (isSelected) SelfwareColors.Accent.copy(alpha = 0.12f) else SelfwareColors.PanelAlt

                Surface(
                    color = bgColor,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, borderColor),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .clickable { onSelectExperiment(exp.id) }
                        .semantics {
                            role = Role.Button
                            selected = isSelected
                        }
                        .testTag("hwlab_exp_${exp.id}")
                ) {
                    Row(
                        modifier = Modifier.padding(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Icon(
                            imageVector = exp.icon,
                            contentDescription = null,
                            tint = if (isSelected) HwLabCobaltFill else SelfwareColors.Accent,
                            modifier = Modifier.size(20.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = exp.title,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = ltrToken(
                                    "${exp.modality.displayTitle} · ${exp.sampleRateLabel}${if (exp.rxOnly) " · RX-Only" else ""} · ${exp.privacyLevel.displayLabel}"
                                ),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }
                        if (isSelected) {
                            Icon(
                                imageVector = Icons.Default.CheckCircle,
                                contentDescription = "Selected",
                                tint = SelfwareColors.StatusVerified,
                                modifier = Modifier.size(18.dp)
                            )
                        }
                    }
                }
            }
        }

        HwLabMetricRow(
            label = "Catalog Parity SHA-256",
            value = "$digestPrefix… (iOS = Android)",
            isLargeFont = isLargeFont
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HwLabLiveWorkbenchCard(
    state: HardwareExperimentLabStudioState,
    isLargeFont: Boolean,
    onStepCanvas: () -> Unit,
    onTestRxLock: () -> Unit,
    onBurnZeroize: () -> Unit
) {
    val exp = state.activeExperiment
    val gate = state.activeGateDecision
    val quarantine = state.activeQuarantineResult

    HwLabPanelCard {
        HwLabSectionHeader(
            title = exp.title,
            badge = gate.effectiveSourceMode.honestBadgeLabel,
            badgeLevel = if (gate.fellBackToReplayFixture) HonestStatusLevel.PARTIAL else gate.effectiveSourceMode.badgeLevel,
            isLargeFont = isLargeFont
        )

        Text(
            text = exp.summary,
            fontSize = 13.sp,
            color = SelfwareColors.TextSecondary
        )

        // Declarative 120 Hz Hardware Signal Canvas (zero external deps)
        HwLabSignalCanvasPreview(
            experiment = exp,
            phaseTick = state.canvasPhaseTick,
            isZeroizedBurnable = exp.isBurnableL3 && state.burnableZeroizeState.isZeroized,
            effectiveSourceMode = gate.effectiveSourceMode
        )

        // Interactive Workbench Controls (>= 48.dp, RoundedCornerShape(12.dp))
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HwLabSelectableChip(
                label = "Step 120 Hz Frame",
                icon = Icons.Default.PlayCircle,
                isSelected = true,
                selectedFill = HwLabCobaltFill,
                tag = "hwlab_step_canvas_btn",
                onClick = onStepCanvas
            )
            if (exp.isRtlSdrLab) {
                HwLabSelectableChip(
                    label = "Verify RX-Only Lock",
                    icon = Icons.Default.Lock,
                    isSelected = true,
                    selectedFill = HwLabCrimsonFill,
                    tag = "hwlab_test_rx_lock_btn",
                    onClick = onTestRxLock
                )
            }
            if (exp.isBurnableL3) {
                HwLabSelectableChip(
                    label = "Zeroize L3 RAM Now",
                    icon = Icons.Default.LocalFireDepartment,
                    isSelected = true,
                    selectedFill = HwLabCrimsonFill,
                    tag = "hwlab_burn_zeroize_btn",
                    onClick = onBurnZeroize
                )
            }
        }

        // Sovereign Invariant & Interlock Badges
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            HonestStatusBadge(HardwareLabTokens.KV_4BIT_LOCKED_BADGE, HonestStatusLevel.VERIFIED)
            HonestStatusBadge(HardwareLabTokens.ZERO_BYTES_EGRESS_NBSP, HonestStatusLevel.VERIFIED)
            if (gate.rxOnlyInterlockActive) {
                HonestStatusBadge(HardwareLabTokens.RX_ONLY_RF_INTERLOCK_BADGE, HonestStatusLevel.VERIFIED)
            }
            HonestStatusBadge(HardwareLabTokens.SENSOR_QUARANTINE_OPEN_TAG, HonestStatusLevel.INFO)
            HonestStatusBadge(exp.privacyLevel.displayLabel, exp.privacyLevel.badgeLevel)
        }

        state.lastInterlockVerdict?.takeIf { it.experimentId == exp.id }?.let { verdict ->
            Surface(
                color = HwLabCrimsonFill,
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(
                    text = ltrToken(verdict.reason),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = Color.White,
                    modifier = Modifier.padding(10.dp)
                )
            }
        }

        if (exp.isBurnableL3) {
            Surface(
                color = SelfwareColors.PanelAlt,
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    HwLabMetricRow(
                        label = "Volatile Burnable RAM",
                        value = "${state.burnableZeroizeState.ramBufferBytes} B (${HardwareLabTokens.ZERO_DISK_RESIDUE_NBSP})",
                        isLargeFont = isLargeFont
                    )
                    HwLabMetricRow(
                        label = "Zeroize Count",
                        value = "${state.burnableZeroizeState.zeroizeCount} · Auto on ON_PAUSE",
                        isLargeFont = isLargeFont
                    )
                    if (state.burnableZeroizeState.lastZeroizeReceiptSha256Hex.isNotEmpty()) {
                        HwLabMetricRow(
                            label = "Zeroize SHA-256",
                            value = "${state.burnableZeroizeState.lastZeroizeReceiptSha256Hex.take(12)}…",
                            isLargeFont = isLargeFont
                        )
                    }
                }
            }
        }

        HwLabMetricRow(label = "Hardware Interface", value = exp.hardwareInterfaceLabel, isLargeFont = isLargeFont)
        HwLabMetricRow(label = "Replay Fixture", value = exp.replayFixtureName, isLargeFont = isLargeFont)
        HwLabMetricRow(
            label = "Sample Rate / Span",
            value = "${exp.sampleRateLabel} · ${exp.frequencyOrRangeLabel}",
            isLargeFont = isLargeFont
        )

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                text = "Hardware Sensors & Permissions",
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                exp.sensors.forEach { sensor ->
                    HwLabStaticTagChip(sensor, HonestStatusLevel.INFO.textColor())
                }
                exp.plainLanguagePermissions.forEach { perm ->
                    HwLabStaticTagChip(perm, HonestStatusLevel.VERIFIED.textColor())
                }
            }
        }

        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                text = "Quarantined Sensor Payload",
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
            Surface(
                color = SelfwareColors.PanelAlt,
                shape = RoundedCornerShape(10.dp),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                modifier = Modifier.fillMaxWidth()
            ) {
                Text(
                    text = ltrToken(quarantine.envelope),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextSecondary,
                    modifier = Modifier.padding(10.dp)
                )
            }
        }
    }
}

@Composable
private fun HwLabSignalCanvasPreview(
    experiment: HardwareExperimentProgram,
    phaseTick: Int,
    isZeroizedBurnable: Boolean,
    effectiveSourceMode: SensorSourceMode
) {
    val description =
        "${experiment.modality.canvasVisualizationMode.displayTitle} for ${experiment.title}, source ${effectiveSourceMode.honestBadgeLabel}"
    val canvasShape = RoundedCornerShape(10.dp)

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(156.dp)
            .clip(canvasShape)
            .border(BorderStroke(1.dp, SelfwareColors.Hairline), canvasShape)
            .semantics { contentDescription = description }
            .testTag("hwlab_live_canvas_${experiment.id}")
    ) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            drawRoundRect(
                color = Color(0xFF0E1218),
                cornerRadius = CornerRadius(10.dp.toPx(), 10.dp.toPx())
            )
            // Subtle oscilloscope grid
            for (row in 1..3) {
                val y = size.height * row / 4f
                drawLine(
                    color = Color.White.copy(alpha = 0.08f),
                    start = Offset(0f, y),
                    end = Offset(size.width, y),
                    strokeWidth = 1f
                )
            }
            for (col in 1..5) {
                val x = size.width * col / 6f
                drawLine(
                    color = Color.White.copy(alpha = 0.08f),
                    start = Offset(x, 0f),
                    end = Offset(x, size.height),
                    strokeWidth = 1f
                )
            }

            if (isZeroizedBurnable) {
                val midY = size.height * 0.5f
                drawLine(
                    color = Color(0xFF34D399),
                    start = Offset(12f, midY),
                    end = Offset(size.width - 12f, midY),
                    strokeWidth = 3f,
                    pathEffect = PathEffect.dashPathEffect(floatArrayOf(12f, 8f), 0f)
                )
                return@Canvas
            }

            when (experiment.modality.canvasVisualizationMode) {
                HardwareCanvasVisualizationMode.RF_WATERFALL -> drawRfWaterfall(experiment.id, phaseTick)
                HardwareCanvasVisualizationMode.IMU_OSCILLOSCOPE -> drawImuOscilloscope(experiment.id, phaseTick)
                HardwareCanvasVisualizationMode.AUDIO_SPECTROGRAM -> drawAudioSpectrogram(experiment.id, phaseTick)
                HardwareCanvasVisualizationMode.VIDEO_ROI_KINEMATICS -> drawVideoRoiKinematics(experiment.id, phaseTick)
                HardwareCanvasVisualizationMode.AI_REPLAY_EVAL -> drawAiReplayEval(experiment.id, phaseTick)
            }
        }

        Surface(
            color = Color.Black.copy(alpha = 0.68f),
            shape = RoundedCornerShape(6.dp),
            modifier = Modifier
                .align(Alignment.TopStart)
                .padding(8.dp)
        ) {
            Text(
                text = ltrToken(
                    if (isZeroizedBurnable) {
                        "ZEROIZED RAM · ${HardwareLabTokens.ZERO_BYTES_NBSP}"
                    } else {
                        "${experiment.modality.canvasVisualizationMode.displayTitle} · ${experiment.frequencyOrRangeLabel}"
                    }
                ),
                fontFamily = FontFamily.Monospace,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                color = Color.White,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
            )
        }
    }
}

private fun DrawScope.drawRfWaterfall(experimentId: String, phaseTick: Int) {
    val rows = 8
    val cols = 28
    val cellW = size.width / cols
    val waterfallHeight = size.height * 0.62f
    val rowH = waterfallHeight / rows
    val topOffset = size.height * 0.34f

    for (r in 0 until rows) {
        val series = HardwareExperimentLabEngine.sampleSignalSeries(experimentId, r, phaseTick + r, cols)
        for (c in 0 until cols) {
            val amp = series[c]
            val color = when {
                amp > 0.78 -> Color(0xFFFBBF24).copy(alpha = 0.92f)
                amp > 0.54 -> Color(0xFF34D399).copy(alpha = 0.78f)
                else -> Color(0xFF3B82F6).copy(alpha = (0.22 + amp * 0.55).toFloat())
            }
            drawRect(
                color = color,
                topLeft = Offset(c * cellW, topOffset + r * rowH),
                size = Size(maxOf(1f, cellW - 0.5f), maxOf(1f, rowH - 0.5f))
            )
        }
    }

    val spectrum = HardwareExperimentLabEngine.sampleSignalSeries(experimentId, 0, phaseTick, cols)
    val trace = Path()
    spectrum.forEachIndexed { idx, v ->
        val x = idx * (size.width / (cols - 1))
        val y = topOffset - 4f - v.toFloat() * (topOffset - 28f)
        if (idx == 0) trace.moveTo(x, y) else trace.lineTo(x, y)
    }
    drawPath(trace, color = Color(0xFF60A5FA), style = Stroke(width = 3f))
}

private fun DrawScope.drawImuOscilloscope(experimentId: String, phaseTick: Int) {
    val colors = listOf(Color(0xFF60A5FA), Color(0xFF34D399), Color(0xFFFBBF24))
    for (ch in 0 until 3) {
        val pts = HardwareExperimentLabEngine.sampleSignalSeries(experimentId, ch, phaseTick, 42)
        val path = Path()
        pts.forEachIndexed { idx, value ->
            val x = 8f + idx * ((size.width - 16f) / (pts.size - 1))
            val y = 30f + (1f - value.toFloat()) * (size.height - 42f)
            if (idx == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        drawPath(path, color = colors[ch], style = Stroke(width = 3f))
    }
}

private fun DrawScope.drawAudioSpectrogram(experimentId: String, phaseTick: Int) {
    val bins = 24
    val series = HardwareExperimentLabEngine.sampleSignalSeries(experimentId, 1, phaseTick, bins)
    val barW = (size.width - 20f) / bins
    series.forEachIndexed { idx, value ->
        val h = maxOf(6f, value.toFloat() * (size.height - 44f))
        val fill = if (value > 0.72) Color(0xFFFB7185) else Color(0xFF34D399)
        drawRoundRect(
            color = fill.copy(alpha = 0.85f),
            topLeft = Offset(10f + idx * barW + 1f, size.height - 10f - h),
            size = Size(maxOf(2f, barW - 3f), h),
            cornerRadius = CornerRadius(2f, 2f)
        )
    }
}

private fun DrawScope.drawVideoRoiKinematics(experimentId: String, phaseTick: Int) {
    val roiLeft = size.width * 0.24f
    val roiTop = size.height * 0.28f
    val roiW = size.width * 0.52f
    val roiH = size.height * 0.54f
    drawRoundRect(
        color = Color(0xFF34D399).copy(alpha = 0.14f),
        topLeft = Offset(roiLeft, roiTop),
        size = Size(roiW, roiH),
        cornerRadius = CornerRadius(6f, 6f)
    )
    drawRoundRect(
        color = Color(0xFF34D399),
        topLeft = Offset(roiLeft, roiTop),
        size = Size(roiW, roiH),
        cornerRadius = CornerRadius(6f, 6f),
        style = Stroke(width = 3f)
    )
    val pts = HardwareExperimentLabEngine.sampleSignalSeries(experimentId, 2, phaseTick, 14)
    val trajectory = Path()
    pts.forEachIndexed { idx, value ->
        val x = roiLeft + 12f + idx * ((roiW - 24f) / (pts.size - 1))
        val y = roiTop + 12f + (1f - value.toFloat()) * (roiH - 24f)
        if (idx == 0) trajectory.moveTo(x, y) else trajectory.lineTo(x, y)
        drawCircle(color = Color(0xFFFBBF24), radius = 4f, center = Offset(x, y))
    }
    drawPath(trajectory, color = Color(0xFF60A5FA), style = Stroke(width = 3f))
}

private fun DrawScope.drawAiReplayEval(experimentId: String, phaseTick: Int) {
    val steps = 20
    val series = HardwareExperimentLabEngine.sampleSignalSeries(experimentId, 0, phaseTick, steps)
    val lossCurve = Path()
    val parityCurve = Path()
    for (idx in 0 until steps) {
        val frac = idx.toDouble() / (steps - 1).toDouble()
        val x = 12f + frac.toFloat() * (size.width - 24f)
        val lossVal = maxOf(0.08, 0.85 * exp(-2.1 * frac) + (series[idx] - 0.5) * 0.08)
        val parityVal = minOf(0.96, 0.52 + 0.42 * (1.0 - exp(-2.4 * frac)))
        val yLoss = 32f + lossVal.toFloat() * (size.height - 46f)
        val yParity = 32f + (1f - parityVal.toFloat()) * (size.height - 46f)
        if (idx == 0) {
            lossCurve.moveTo(x, yLoss)
            parityCurve.moveTo(x, yParity)
        } else {
            lossCurve.lineTo(x, yLoss)
            parityCurve.lineTo(x, yParity)
        }
    }
    drawPath(lossCurve, color = Color(0xFFFBBF24), style = Stroke(width = 3f))
    drawPath(parityCurve, color = Color(0xFF34D399), style = Stroke(width = 3.5f))
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HwLabPipelineAndGateCard(
    state: HardwareExperimentLabStudioState,
    isLargeFont: Boolean,
    onSelectStage: (ExperimentPipelineStage) -> Unit,
    onAdvanceStage: () -> Unit,
    onPromote: () -> Unit,
    onRollback: () -> Unit,
    onToggleHardware: () -> Unit,
    onToggleThermal: () -> Unit,
    onToggleBattery: () -> Unit,
    onToggleRam: () -> Unit
) {
    val gate = state.activeGateDecision
    val cfg = state.safetyGateConfig

    HwLabPanelCard {
        HwLabSectionHeader(
            title = "4-Stage Experiment Pipeline",
            badge = if (gate.trainingPaused) "TRAINING PAUSED" else "GATE CLEAR",
            badgeLevel = if (gate.trainingPaused) HonestStatusLevel.BLOCKED else HonestStatusLevel.VERIFIED,
            isLargeFont = isLargeFont
        )

        // 4-Stage Pipeline Strip: Capture -> Replay Fixture -> Train/Eval -> Promote / Rollback
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            ExperimentPipelineStage.entries.forEach { stage ->
                val isSelected = state.activePipelineStage == stage
                val stageStatus = state.statusForStage(stage)
                val fill = when {
                    stageStatus == PipelineStageStatus.PAUSED_BY_SAFETY_GATE -> HwLabCrimsonFill
                    isSelected -> HwLabCobaltFill
                    else -> SelfwareColors.PanelAlt
                }
                val isSolid = isSelected || stageStatus == PipelineStageStatus.PAUSED_BY_SAFETY_GATE
                val shape = RoundedCornerShape(12.dp)

                Surface(
                    color = fill,
                    shape = shape,
                    border = BorderStroke(1.dp, if (isSolid) fill else SelfwareColors.Hairline),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(shape)
                        .clickable { onSelectStage(stage) }
                        .semantics {
                            role = Role.Button
                            selected = isSelected
                        }
                        .testTag("hwlab_stage_${stage.wireName}")
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(
                            imageVector = stage.icon,
                            contentDescription = null,
                            tint = if (isSolid) Color.White else SelfwareColors.TextPrimary,
                            modifier = Modifier.size(16.dp)
                        )
                        Column {
                            Text(
                                text = stage.shortTitle,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = if (isSolid) Color.White else SelfwareColors.TextPrimary
                            )
                            Text(
                                text = stageStatus.displayLabel,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = if (isSolid) Color.White.copy(alpha = 0.92f) else SelfwareColors.TextSecondary
                            )
                        }
                    }
                }
            }
        }

        // Pipeline Actions: Advance, Promote, Rollback
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HwLabSelectableChip(
                label = "Run Next Stage",
                icon = Icons.Default.PlayCircle,
                isSelected = true,
                selectedFill = HwLabCobaltFill,
                tag = "hwlab_advance_stage_btn",
                onClick = onAdvanceStage
            )
            HwLabSelectableChip(
                label = "Promote v${state.adapterVersion + 1}",
                icon = Icons.Default.Upgrade,
                isSelected = true,
                selectedFill = if (gate.promotionPermitted) HwLabEmeraldFill else HwLabCrimsonFill,
                tag = "hwlab_promote_btn",
                onClick = onPromote
            )
            HwLabSelectableChip(
                label = "Rollback (v${state.adapterVersion})",
                icon = Icons.Default.Restore,
                isSelected = false,
                selectedFill = HwLabCobaltFill,
                tag = "hwlab_rollback_btn",
                onClick = onRollback
            )
        }

        // Live Thermal / Battery / RAM / Hardware Attachment Controls
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                text = "Live Hardware & Safety Gate Indicators",
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )

            HwLabConditionToggleRow(
                tag = "hwlab_gate_hw_attached",
                icon = Icons.Default.Usb,
                title = "USB-C / Sensor Hardware Attached",
                subtitle = if (cfg.isHardwareAttached) {
                    "Physical hardware ready for Live stream"
                } else {
                    "Detached — falls back honestly to Replay Fixture (Bit-Exact)"
                },
                isActive = cfg.isHardwareAttached,
                activeColor = HwLabEmeraldFill,
                onClick = onToggleHardware
            )

            HwLabConditionToggleRow(
                tag = "hwlab_gate_thermal",
                icon = Icons.Default.Thermostat,
                title = "Thermal T2/T3 Severe Guard",
                subtitle = if (cfg.isThermalSevere) {
                    "Thermal T${cfg.thermalStateLevel} active — local training paused"
                } else {
                    "Thermals nominal (T0)"
                },
                isActive = cfg.isThermalSevere,
                activeColor = HwLabCrimsonFill,
                onClick = onToggleThermal
            )

            HwLabConditionToggleRow(
                tag = "hwlab_gate_battery",
                icon = Icons.Default.BatteryAlert,
                title = "Low Battery Unplugged (< 20%)",
                subtitle = if (cfg.isLowBatteryUnplugged) {
                    "Battery ${cfg.batteryPercent}% unplugged — training paused"
                } else {
                    "Battery ${cfg.batteryPercent}% healthy"
                },
                isActive = cfg.isLowBatteryUnplugged,
                activeColor = HwLabAmberFill,
                onClick = onToggleBattery
            )

            HwLabConditionToggleRow(
                tag = "hwlab_gate_ram",
                icon = Icons.Default.Memory,
                title = "Low RAM Budget (< ${state.activeExperiment.minTrainingRamMb} MB)",
                subtitle = if (gate.pausedByRam) {
                    "Available ${cfg.availableRamMb} MB below floor — training paused"
                } else {
                    "Available ${cfg.availableRamMb} MB clears training floor"
                },
                isActive = gate.pausedByRam,
                activeColor = HwLabCrimsonFill,
                onClick = onToggleRam
            )
        }

        Surface(
            color = SelfwareColors.PanelAlt,
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Text(
                text = ltrToken(gate.rationale),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.padding(10.dp)
            )
        }
    }
}

// MARK: - Reusable Accessible Material 3 Helpers

@Composable
private fun HwLabPanelCard(content: @Composable () -> Unit) {
    Surface(
        color = SelfwareColors.Panel,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun HwLabSectionHeader(
    title: String,
    badge: String,
    badgeLevel: HonestStatusLevel,
    isLargeFont: Boolean
) {
    if (isLargeFont) {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                text = title,
                fontSize = 15.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.semantics { heading() }
            )
            HonestStatusBadge(badge, badgeLevel)
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Text(
                text = title,
                fontSize = 15.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() }
            )
            HonestStatusBadge(badge, badgeLevel)
        }
    }
}

@Composable
private fun HwLabSelectableChip(
    label: String,
    icon: ImageVector?,
    isSelected: Boolean,
    selectedFill: Color,
    tag: String,
    onClick: () -> Unit
) {
    val shape = RoundedCornerShape(12.dp)
    Surface(
        color = if (isSelected) selectedFill else SelfwareColors.PanelAlt,
        shape = shape,
        border = BorderStroke(1.dp, if (isSelected) selectedFill else SelfwareColors.Hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(shape)
            .clickable(onClick = onClick)
            .semantics {
                role = Role.Button
                selected = isSelected
            }
            .testTag(tag)
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                    modifier = Modifier.size(16.dp)
                )
            }
            Text(
                text = label,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun HwLabStaticTagChip(
    label: String,
    accentInk: Color
) {
    val shape = RoundedCornerShape(12.dp)
    Text(
        text = ltrToken(label),
        fontSize = 11.sp,
        fontWeight = FontWeight.SemiBold,
        color = accentInk,
        modifier = Modifier
            .background(accentInk.copy(alpha = 0.10f), shape)
            .border(BorderStroke(1.dp, accentInk.copy(alpha = 0.35f)), shape)
            .padding(horizontal = 10.dp, vertical = 6.dp)
    )
}

@Composable
private fun HwLabConditionToggleRow(
    tag: String,
    icon: ImageVector,
    title: String,
    subtitle: String,
    isActive: Boolean,
    activeColor: Color,
    onClick: () -> Unit
) {
    val shape = RoundedCornerShape(12.dp)
    Surface(
        color = if (isActive) activeColor else SelfwareColors.PanelAlt,
        shape = shape,
        border = BorderStroke(1.dp, if (isActive) activeColor else SelfwareColors.Hairline),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(shape)
            .clickable(onClick = onClick)
            .semantics {
                role = Role.Switch
                selected = isActive
            }
            .testTag(tag)
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (isActive) Color.White else SelfwareColors.TextPrimary,
                modifier = Modifier.size(18.dp)
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = title,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Bold,
                    color = if (isActive) Color.White else SelfwareColors.TextPrimary
                )
                Text(
                    text = ltrToken(subtitle),
                    fontSize = 11.sp,
                    color = if (isActive) Color.White.copy(alpha = 0.92f) else SelfwareColors.TextSecondary
                )
            }
            Spacer(modifier = Modifier.width(4.dp))
            Text(
                text = if (isActive) "ON" else "OFF",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = if (isActive) Color.White else SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun HwLabMetricRow(
    label: String,
    value: String,
    isLargeFont: Boolean
) {
    if (isLargeFont) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = label,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextMuted
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Text(
                text = label,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextMuted
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary,
                textAlign = TextAlign.End
            )
        }
    }
}
