package design.selfware.substrate

import android.Manifest
import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Color as AndroidColor
import android.net.TrafficStats
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.provider.Settings
import android.view.FrameMetrics
import android.view.Window
import androidx.fragment.app.FragmentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MedicalServices
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import design.selfware.substrate.bridge.ActionDispatchResult
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.AirlockShareReport
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.JepaPredictionReport
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MeshHealthEnvelope
import design.selfware.substrate.bridge.MeshOffloadFallbackReason
import design.selfware.substrate.bridge.MeshOffloadOutcome
import design.selfware.substrate.bridge.MeshVaultSyncAckEnvelope
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.OsSocketTrafficStatsInspector
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.TransactionalDecisionOutcome
import design.selfware.substrate.bridge.VoiceCommandResult
import design.selfware.substrate.bridge.WidgetOperationFence
import design.selfware.substrate.bridge.WitnessDiagnosticLogger
import design.selfware.substrate.bridge.AndroidLocalVisionFastOcr
import design.selfware.substrate.bridge.AndroidOnDeviceTextRecognizerBridge
import design.selfware.substrate.bridge.AndroidOfflineSpeechRecognizer
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.BoundedVoiceApprovalPrompt
import design.selfware.substrate.bridge.ChainRollbackState
import design.selfware.substrate.bridge.ChainedVoiceDispatchResult
import design.selfware.substrate.bridge.ClinicalModelRoutingResult
import design.selfware.substrate.bridge.DevicePromptPreview
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.InterfaceToggleEntry
import design.selfware.substrate.bridge.ClarificationOptionModel
import design.selfware.substrate.bridge.ClarificationPromptModel
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LocalVisionFastOcrReport
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.MedicalTemplateEntry
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.OfflineSpeechState
import design.selfware.substrate.bridge.OsSocketWitnessSnapshot
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaCopyOutput
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.PersonaProfile
import design.selfware.substrate.bridge.PqIdentityWalletPayload
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.AndroidJobSchedulerWorkDriver
import design.selfware.substrate.bridge.AndroidKeystoreBiometricIntentSigner
import design.selfware.substrate.bridge.SovereignBackgroundDeviceSnapshot
import design.selfware.substrate.bridge.SovereignBackgroundPolicyEngine
import design.selfware.substrate.bridge.SovereignBackgroundScheduler
import design.selfware.substrate.bridge.SovereignOsSchedulerRegistrationReceipt
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.VaultSecurityPayload
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.bridge.VisionContextDigest
import design.selfware.substrate.bridge.VoiceClarificationPayload
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.AmbientCurveBackdrop
import design.selfware.substrate.ui.AllPinnedModelCatalog
import design.selfware.substrate.ui.AndroidBiometricGateManager
import design.selfware.substrate.ui.BiometricGateAuthenticating
import design.selfware.substrate.ui.ExecutionMode
import design.selfware.substrate.ui.AutomationDataflowStudioScreen
import design.selfware.substrate.ui.ChainExecutionTimelineCard
import design.selfware.substrate.ui.ClarificationSheet
import design.selfware.substrate.ui.ComposableComponentLauncherCard
import design.selfware.substrate.ui.ComposableComponentStudioSheet
import design.selfware.substrate.ui.ComposableStudioConstants
import design.selfware.substrate.ui.ControlPlaneBudgetTelemetry
import design.selfware.substrate.ui.ControlPlaneModalOverlay
import design.selfware.substrate.ui.EXTRA_CONTROL_PREVIEW_MODE
import design.selfware.substrate.ui.FrostCheckpointEntry
import design.selfware.substrate.ui.TraceStepState
import design.selfware.substrate.ui.resolveHeroAirGapBadge
import design.selfware.substrate.ui.selectEffectiveWitnessedPrivacyLedger
import design.selfware.substrate.ui.CustomizeAppSheet
import design.selfware.substrate.ui.DeepAssistantAndMigrationsScreen
import design.selfware.substrate.ui.FloatingPhiOrbController
import design.selfware.substrate.ui.FloatingPhiOrbOverlay
import design.selfware.substrate.ui.ForgivingActionReceiptBar
import design.selfware.substrate.ui.ForgivingBoundedApprovalSheet
import design.selfware.substrate.ui.ForgivingRecoveryAction
import design.selfware.substrate.ui.ForgivingUxFeedbackTranslator
import design.selfware.substrate.ui.FullPixelSpatialLayout
import design.selfware.substrate.ui.HardwareSetupAndHumanPqScreen
import design.selfware.substrate.ui.HardwareSetupAndHumanPqState
import design.selfware.substrate.ui.HealthDiagnosticsScreen
import design.selfware.substrate.ui.HeartbeatPipelineAndSynergyScreen
import design.selfware.substrate.ui.HeroStallGuideLogic
import design.selfware.substrate.ui.HeroStallGuideStage
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.InvisibleForcesAndCoachLauncherCard
import design.selfware.substrate.ui.InvisibleForcesAndCoachScreen
import design.selfware.substrate.ui.LiquidSubstrateMotion
import design.selfware.substrate.ui.LiveUiSculptorSheet
import design.selfware.substrate.ui.LocalViewportMetrics
import design.selfware.substrate.ui.MarkdownContextWorkspaceScreen
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelManagerScreen
import design.selfware.substrate.ui.MorphTypeSheetContent
import design.selfware.substrate.ui.OrbSheet
import design.selfware.substrate.ui.PhiCachedGeometry
import design.selfware.substrate.ui.PhiMascot
import design.selfware.substrate.ui.PhiMascotSize
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiPersonaCaption
import design.selfware.substrate.ui.PhiPersonaVoiceBridge
import design.selfware.substrate.ui.PhiStatusPill
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PqSovereignWalletCallbacks
import design.selfware.substrate.ui.PqSovereignWalletScreen
import design.selfware.substrate.ui.PqWalletPercolatorAndPublishScreen
import design.selfware.substrate.ui.PrivacyLedgerScreen
import design.selfware.substrate.ui.SafeAreaInsets
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareMetrics
import design.selfware.substrate.ui.AppearanceModeTogglePill
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateAppearanceMode
import design.selfware.substrate.ui.SelfwareTypography
import design.selfware.substrate.ui.m3TouchTarget
import design.selfware.substrate.ui.ShiningPrimarySpeakButton
import design.selfware.substrate.ui.SmartClarificationOrbPill
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.ui.UnifiedStudioRoute
import design.selfware.substrate.ui.UnifiedStudioSwitcherSection
import design.selfware.substrate.ui.ViewportMetrics
import design.selfware.substrate.ui.EndpointEnablementLauncherCard
import design.selfware.substrate.ui.EndpointEnablementStudioScreen
import design.selfware.substrate.ui.HardwareExperimentLabStudioScreen
import design.selfware.substrate.ui.KaleidoArchivalDayNightStudioScreen
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.NanoBananaWaitScene
import design.selfware.substrate.ui.NanoBananaWaitScreenStudioSheet
import design.selfware.substrate.ui.PhiPolicyMetaAgentStudioSheet
import design.selfware.substrate.ui.SingularityJourneyLauncherCard
import design.selfware.substrate.ui.SovereignFlowyLoadingGalleryScreen
import design.selfware.substrate.ui.SovereignFlowyLoadingScreen
import design.selfware.substrate.ui.SovereignLanMeshConstants
import design.selfware.substrate.ui.SovereignLanMeshStudioSheet
import design.selfware.substrate.ui.SovereignLoadingCanvasStyle
import design.selfware.substrate.ui.SovereignLoadingRouter
import design.selfware.substrate.ui.SovereignModelHealthLauncherCard
import design.selfware.substrate.ui.SovereignModelHealthSheet
import design.selfware.substrate.ui.OnDiskGgufInspection
import design.selfware.substrate.ui.OnboardingRuntimeEvidenceSource
import design.selfware.substrate.ui.QuestEvidenceEvaluator
import design.selfware.substrate.ui.UnlockQuestKind
import design.selfware.substrate.ui.probeHonestHeartbeatOsSchedulerReceipt
import design.selfware.substrate.ui.SovereignRuntimeWaitingPhase
import design.selfware.substrate.ui.SovereignSaasCoworkStudioScreen
import design.selfware.substrate.ui.SovereignSingularityJourneySheet
import design.selfware.substrate.ui.SwipeArcadeProductivityStudioSheet
import design.selfware.substrate.ui.TopChartsProductivityStudioSheet
import design.selfware.substrate.ui.VisionSelfMaintenanceStudioScreen
import design.selfware.substrate.ui.WorkspaceScmSheet
import design.selfware.substrate.ui.ZERO_BYTES_NBSP
import design.selfware.substrate.ui.accessibleAccentInk
import design.selfware.substrate.ui.compositeColorOver
import design.selfware.substrate.ui.parseHexColorOrAccent
import design.selfware.substrate.voice.PcmSpectrumAnalyzer
import design.selfware.substrate.voice.VoiceCaptureMode
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.nio.channels.FileChannel
import java.nio.charset.StandardCharsets
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import java.util.Locale
import java.util.UUID
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlin.math.ceil
import kotlin.math.max

/**
 * Bounded-window runtime UI frame budget tracker fed by Android [FrameMetrics.TOTAL_DURATION].
 *
 * Catches 6-8 GiB slow-GPU devices (e.g. Helio G80 / Snapdragon 680 / 695 / Exynos) that bypass
 * static `< 4.5 GiB` RAM low-overhead cutoffs: if `>= 5` frames exceed `20.0ms` OR the 90th
 * percentile (`p90`) over the initial [WINDOW_FRAMES] warmup window exceeds `24.0ms`, latches
 * [shouldAutoCalm] to `true` one-way for the rest of the session (never flapping).
 */
class AdaptiveMotionBudgetTracker(
    val windowFrames: Int = WINDOW_FRAMES,
    val slowFrameThresholdMs: Double = SLOW_FRAME_THRESHOLD_MS,
    val slowFrameTriggerCount: Int = SLOW_FRAME_TRIGGER_COUNT,
    val p90TriggerThresholdMs: Double = P90_TRIGGER_THRESHOLD_MS
) {
    init {
        require(windowFrames > 0) { "windowFrames must be > 0" }
        require(slowFrameThresholdMs.isFinite() && slowFrameThresholdMs > 0.0) {
            "slowFrameThresholdMs must be finite and > 0.0"
        }
        require(slowFrameTriggerCount > 0) { "slowFrameTriggerCount must be > 0" }
        require(p90TriggerThresholdMs.isFinite() && p90TriggerThresholdMs > 0.0) {
            "p90TriggerThresholdMs must be finite and > 0.0"
        }
    }

    private val frameDurationsMs = DoubleArray(windowFrames)
    private var sampleCount: Int = 0
    private var slowFrames: Int = 0

    @Volatile
    var shouldAutoCalm: Boolean = false
        private set

    val observedFrameCount: Int
        @Synchronized get() = sampleCount

    val slowFrameCount: Int
        @Synchronized get() = slowFrames

    val isWindowComplete: Boolean
        @Synchronized get() = shouldAutoCalm || sampleCount >= windowFrames

    @Synchronized
    fun p90DurationMs(): Double? {
        if (sampleCount == 0) return null
        val sorted = frameDurationsMs.copyOf(sampleCount)
        sorted.sort()
        val rankIndex = (ceil(0.90 * sampleCount).toInt().coerceIn(1, sampleCount)) - 1
        return sorted[rankIndex]
    }

    @Synchronized
    fun recordFrameDurationNanos(durationNanos: Long): Boolean {
        if (shouldAutoCalm) return true
        if (durationNanos < 0L) return false
        return recordFrameDurationMs(durationNanos.toDouble() / NANOS_PER_MS)
    }

    @Synchronized
    fun recordFrameDurationMs(durationMs: Double): Boolean {
        if (shouldAutoCalm) return true
        if (!durationMs.isFinite() || durationMs < 0.0) return false
        if (sampleCount >= windowFrames) return false

        frameDurationsMs[sampleCount] = durationMs
        sampleCount += 1
        if (durationMs > slowFrameThresholdMs) {
            slowFrames += 1
        }

        if (slowFrames >= slowFrameTriggerCount) {
            shouldAutoCalm = true
            return true
        }

        if (sampleCount >= windowFrames) {
            val p90 = p90DurationMs()
            if (p90 != null && p90 > p90TriggerThresholdMs) {
                shouldAutoCalm = true
                return true
            }
        }
        return false
    }

    companion object {
        const val WINDOW_FRAMES: Int = 20
        const val SLOW_FRAME_THRESHOLD_MS: Double = 20.0
        const val SLOW_FRAME_TRIGGER_COUNT: Int = 5
        const val P90_TRIGGER_THRESHOLD_MS: Double = 24.0
        const val NANOS_PER_MS: Double = 1_000_000.0
    }
}

class MainActivity : FragmentActivity(), ComponentCallbacks2 {

    private lateinit var modelsDir: File
    private lateinit var vaultDir: File
    private lateinit var keystoreManager: StrongBoxKeystoreManager
    private lateinit var biometricGateManager: AndroidBiometricGateManager
    private lateinit var voiceGuide: VoiceGuideManager
    private lateinit var offlineSpeechRecognizer: AndroidOfflineSpeechRecognizer
    internal lateinit var deviceConditionBridge: DeviceConditionBridge
    private var powerManager: PowerManager? = null
    private var client by mutableStateOf<SelfwareSubstrateClient?>(null)
    @Volatile
    private var deviceMeshClient: DeviceMeshHubClient? = null
    private val clientInitMutex = Mutex()
    private val opGenerationCounter = AtomicLong(1L)

    private var apps by mutableStateOf<List<MicroAppBundle>>(emptyList())
    private var activeApp by mutableStateOf<MicroAppBundle?>(null)
    private var activeAppState by mutableStateOf<Map<String, String>>(emptyMap())
    private var activeRenderedState by mutableStateOf<RenderedAppState?>(null)
    private var currentOpGeneration by mutableStateOf(1L)
    private var widgetRollbackSignal by mutableIntStateOf(0)
    private var inferenceMode by mutableStateOf(InferenceMode.OFFLINE_DETERMINISTIC)
    private var modelsReport by mutableStateOf<LoadedModelsReport?>(null)
    private var isMorphing by mutableStateOf(false)
    private var morphPrompt by mutableStateOf("")
    private var morphStreamPreview by mutableStateOf("")
    private var streamedTokenCount by mutableIntStateOf(0)
    private var lastReusedPrefixTokens by mutableIntStateOf(0)
    private var kvReusePulseActive by mutableStateOf(false)
    private var lastTimingsMs by mutableStateOf<Map<String, Double>>(emptyMap())
    private var airGapHardLock by mutableStateOf(true)
    private var sovereignLanPairingEnabled by mutableStateOf(false)
    private var keystoreSecurityLevel by mutableStateOf(StrongBoxKeystoreManager.KeystoreSecurityLevel.UNMEASURED)
    private var strongBoxBacked by mutableStateOf(false)
    private var typedInstruction by mutableStateOf("")
    private var statusMessage by mutableStateOf<String?>(null)
    private var clientInitError by mutableStateOf<String?>(null)
    private var lastOperationSucceeded by mutableStateOf(false)
    private var lastOperationFailed by mutableStateOf(false)
    private var lastOperationCancelled by mutableStateOf(false)
    private var thermalLevel by mutableStateOf(MobileThermalLevel.UNMEASURED)
    private var reduceMotionEnabled by mutableStateOf(false)
    private var adaptiveLowOverheadMotion by mutableStateOf(false)
    private var hardwareMotionProfileCached: Boolean = false
    private var cachedIsLowRamDevice: Boolean = false
    private var cachedTotalRamMb: Long? = null
    private var cachedSocModel: String = ""
    private var cachedHardwareHint: String = ""
    private val adaptiveMotionBudgetTracker = AdaptiveMotionBudgetTracker()
    private var frameMetricsHandlerInitialized: Boolean = false
    private val frameMetricsHandler: Handler by lazy {
        frameMetricsHandlerInitialized = true
        Handler(Looper.getMainLooper())
    }
    private var frameMetricsListenerRegistered: Boolean = false
    private val unregisterFrameMetricsRunnable = Runnable { unregisterFrameMetricsListener() }
    private val frameMetricsListener: Window.OnFrameMetricsAvailableListener? by lazy {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            Window.OnFrameMetricsAvailableListener { _, frameMetrics, _ ->
                if (frameMetrics == null) return@OnFrameMetricsAvailableListener
                if (adaptiveMotionBudgetTracker.isWindowComplete) {
                    frameMetricsHandler.post(unregisterFrameMetricsRunnable)
                    return@OnFrameMetricsAvailableListener
                }
                val totalDurationNs = frameMetrics.getMetric(FrameMetrics.TOTAL_DURATION)
                val shouldCalm = adaptiveMotionBudgetTracker.recordFrameDurationNanos(totalDurationNs)
                if (shouldCalm && !adaptiveLowOverheadMotion) {
                    adaptiveLowOverheadMotion = true
                }
                if (adaptiveMotionBudgetTracker.isWindowComplete) {
                    frameMetricsHandler.post(unregisterFrameMetricsRunnable)
                }
            }
        } else {
            null
        }
    }
    private var ledger by mutableStateOf(defaultEmptyLedger())
    private var ledgerMeasuredFromCore by mutableStateOf(false)
    private var observedOsUidTxBytes by mutableStateOf(OsSocketWitnessSnapshot.UNSUPPORTED_BYTES)
    private var osSchedulerReceipt by mutableStateOf(SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY)
    private var jepaReport by mutableStateOf<JepaPredictionReport?>(null)
    private var pairedLanEndpoint by mutableStateOf<String?>(null)
    private var sovereignTailnetOptIn by mutableStateOf(false)
    private var livePendingApprovals by mutableStateOf<List<MobilePendingApproval>>(emptyList())
    private var controlPreviewSandboxMode by mutableStateOf(false)
    private var selectedExecutionMode by mutableStateOf(ExecutionMode.ASK_FIRST)
    private var readAloudEnabled by mutableStateOf(false)
    internal var biometricGateOverrideForTest: BiometricGateAuthenticating? = null
    private var activePersona by mutableStateOf(SelfwarePersonaFallback.DEFAULT_PERSONA)
    private var personaProfiles by mutableStateOf(SelfwarePersonaFallback.profiles)
    private var activePeripheral by mutableStateOf<String?>(null)
    private var isEurekaPulse by mutableStateOf(false)
    private var showHealthDiagnosticsSheet by mutableStateOf(false)
    private var showCustomizeAppSheet by mutableStateOf(false)
    private var healthDiagnosticsSessionKey by mutableIntStateOf(0)
    private var healthTrimResetGeneration by mutableIntStateOf(0)
    private var healthWipePendingReinit by mutableStateOf(false)
    private var interfaceToggles by mutableStateOf<List<InterfaceToggleEntry>>(emptyList())
    private var selectedPermissionAppId by mutableStateOf<String?>(null)
    private var devicePromptPreview by mutableStateOf<DevicePromptPreview?>(null)
    private var solanaCapabilities by mutableStateOf<List<AndroidPeripheralBridge.SolanaMobileCapabilityEntry>>(emptyList())
    private var compatibilityReport by mutableStateOf<ModelCompatibilityReport?>(null)
    private var medicalTemplates by mutableStateOf<List<MedicalTemplateEntry>>(emptyList())
    private var clinicalModelRouting by mutableStateOf<ClinicalModelRoutingResult?>(null)
    private var activeClarification by mutableStateOf<ClarificationPromptModel?>(null)
    private var activeWorkspaceId by mutableStateOf<String?>(null)
    private var activeVoiceClarification by mutableStateOf<VoiceClarificationPayload?>(null)
    private var pendingBoundedApproval by mutableStateOf<BoundedVoiceApprovalPrompt?>(null)
    private var lastExecutedToolName by mutableStateOf<String?>(null)
    private var lastExecutedCloudEgressBytes by mutableStateOf(0L)
    private var requestOpenMorphTypeSheet by mutableStateOf(false)
    private var activeChainExecution by mutableStateOf<ChainedVoiceDispatchResult?>(null)
    private var pendingPqWalletIntent by mutableStateOf<PqIdentityWalletPayload?>(null)
    private var activeVaultSecurityPayload by mutableStateOf<VaultSecurityPayload?>(null)
    private var showPqWalletSheet by mutableStateOf(false)
    private var activeStudioRoute by mutableStateOf<UnifiedStudioRoute?>(null)
    private var lastVoiceTranscript by mutableStateOf<String?>(null)
    private var offlineDictationActive by mutableStateOf(false)
    private var offlineDictationStatus by mutableStateOf<String?>(null)
    private var pendingVisionDigest by mutableStateOf<VisionContextDigest?>(null)
    private var lastVisionAnalysis by mutableStateOf<LocalVisionFastOcrReport?>(null)
    private var heroHasInteracted by mutableStateOf(false)
    private var heroIdleMillis by mutableStateOf(0L)
    // Live runtime waiting flags routed via SovereignLoadingRouter across all 6 artistic flowy canvases
    private var isHydratingModels by mutableStateOf(false)
    private var modelHydrationLoadedMiB by mutableStateOf<Double?>(null)
    private var modelHydrationTotalMiB by mutableStateOf<Double?>(null)
    private var isPqSigningOrExporting by mutableStateOf(false)
    private var isVerifyingFormalAirlock by mutableStateOf(false)
    private var isVisionOrSensorCapturing by mutableStateOf(false)
    private var isAppBuildingOrMigrating by mutableStateOf(false)
    private var activeWaitingDetail by mutableStateOf<String?>(null)
    private var showLoadingGallerySheet by mutableStateOf(false)
    private var previewLoadingCanvasStyle by mutableStateOf<SovereignLoadingCanvasStyle?>(null)
    private var showInvisibleForcesSheet by mutableStateOf(false)
    private var showSingularityJourneySheet by mutableStateOf(false)
    private var showModelHealthSheet by mutableStateOf(false)
    private var showEndpointEnablementSheet by mutableStateOf(false)
    private var appearanceMode by mutableStateOf(SubstrateAppearanceMode.SYSTEM)
    private var showKaleidoDayNightSheet by mutableStateOf(false)
    private var initialKaleidoMode by mutableStateOf(KaleidoEditionMode.ARCHIVAL_DAY)
    private var showNanoBananaWaitSheet by mutableStateOf(false)
    private var initialNanoBananaScene by mutableStateOf(NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY)
    private var showSwipeArcadeSheet by mutableStateOf(false)
    private var initialSwipeArcadeMode by mutableStateOf(KaleidoEditionMode.ARCHIVAL_DAY)
    private var showTopChartsSheet by mutableStateOf(false)
    private var initialTopChartsMode by mutableStateOf(KaleidoEditionMode.ARCHIVAL_DAY)
    private var showPhiMetaAgentSheet by mutableStateOf(false)
    private var initialPhiMetaMode by mutableStateOf(KaleidoEditionMode.ARCHIVAL_DAY)
    private var showSovereignLanMeshSheet by mutableStateOf(false)
    private var initialSovereignLanMeshMode by mutableStateOf(KaleidoEditionMode.ARCHIVAL_DAY)
    private var showComposableStudioSheet by mutableStateOf(false)
    private var initialComposableStudioMode by mutableStateOf(KaleidoEditionMode.ARCHIVAL_DAY)
    private var showControlPlaneSheet by mutableStateOf(false)
    private var showHardenedModelsSheet by mutableStateOf(false)
    private var showHardenedPrivacySheet by mutableStateOf(false)

    private var pendingVoiceSeedPrompt: String? = null
    private var pendingOfflineDictationAfterPermission: Boolean = false
    private var kvReuseRelaxJob: Job? = null

    private val isThermalThrottled: Boolean
        get() = LiquidSubstrateMotion.isThermalThrottled(thermalLevel)

    private val effectiveLowOverheadMotion: Boolean
        get() = reduceMotionEnabled || adaptiveLowOverheadMotion

    private val effectiveCalmMode: Boolean
        get() = effectiveLowOverheadMotion || isThermalThrottled

    private val thermalListener = PowerManager.OnThermalStatusChangedListener { status ->
        val mapped = mapAndroidThermalStatus(status)
        thermalLevel = mapped
        client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.THERMAL_CHANGE, mapped)
    }

    private val audioPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        val seed = pendingVoiceSeedPrompt
        pendingVoiceSeedPrompt = null
        val forOfflineDictation = pendingOfflineDictationAfterPermission
        pendingOfflineDictationAfterPermission = false
        if (forOfflineDictation) {
            if (granted) {
                startOfflineVoiceDictation()
            } else {
                offlineDictationActive = false
                offlineDictationStatus = AndroidOfflineSpeechRecognizer.MIC_PERMISSION_REQUIRED_MESSAGE
                statusMessage = AndroidOfflineSpeechRecognizer.MIC_PERMISSION_REQUIRED_MESSAGE
            }
            return@registerForActivityResult
        }
        if (granted) {
            voiceGuide.startListening(seedPrompt = seed)
        } else {
            // Keep Push-to-Talk alive even without mic permission: open quick voice chips + focus composer.
            voiceGuide.openQuickVoiceChipsFallback(
                hint = "Microphone permission not granted · Tap a quick voice morph or type below"
            )
        }
    }

    private val blePermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { grants ->
        val allGranted = grants.isNotEmpty() && grants.values.all { it }
        statusMessage = if (allGranted) {
            "Local BLE GATT permissions granted (neverForLocation, 0 B location access)."
        } else {
            "Local BLE GATT runtime permission not granted (neverForLocation)."
        }
        deviceConditionBridge.scheduleBackgroundRefresh()
    }

    internal fun requestBlePermissionsIfNeeded(): Boolean {
        val perms = AndroidPeripheralBridge.requiredBleRuntimePermissions()
        if (perms.isEmpty()) {
            statusMessage =
                "Unbonded BLE scan unavailable on API < 31 under zero-location privacy policy (requires Android 12+)."
            return false
        }
        val missing = perms.filter {
            ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED
        }
        if (missing.isEmpty()) return true
        blePermissionLauncher.launch(missing.toTypedArray())
        return false
    }

    private fun speakIfReadAloudEnabled(reply: String) {
        if (readAloudEnabled) {
            voiceGuide.speakLocalReply(reply)
        } else if (voiceGuide.captureMode.value == VoiceCaptureMode.HANDS_FREE) {
            rearmHandsFreeListeningIfEligible()
        }
    }

    private fun speakProgressIfReadAloudEnabled(status: String, maxWords: Int = 24) {
        if (readAloudEnabled) {
            voiceGuide.speakBackgroundProgress(status, maxWords = maxWords)
        }
    }

    private fun rearmHandsFreeListeningIfEligible() {
        if (voiceGuide.captureMode.value != VoiceCaptureMode.HANDS_FREE) return
        if (isMorphing || isFinishing || isDestroyed) return
        val hasMic = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (hasMic) {
            runOnUiThread {
                if (!isMorphing && !isFinishing && !isDestroyed &&
                    voiceGuide.captureMode.value == VoiceCaptureMode.HANDS_FREE &&
                    voiceGuide.state.value is VoiceGuideState.Idle
                ) {
                    voiceGuide.startListening(mode = VoiceCaptureMode.HANDS_FREE)
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.auto(
                AndroidColor.TRANSPARENT,
                AndroidColor.TRANSPARENT
            ),
            navigationBarStyle = SystemBarStyle.auto(
                AndroidColor.TRANSPARENT,
                AndroidColor.TRANSPARENT
            )
        )
        super.onCreate(savedInstanceState)

        modelsDir = File(noBackupFilesDir, "models")
        vaultDir = File(noBackupFilesDir, "vault")
        keystoreManager = StrongBoxKeystoreManager(this)
        biometricGateManager = AndroidBiometricGateManager(this, keystoreManager)
        strongBoxBacked = false
        reduceMotionEnabled = readSystemReduceMotion()
        val initialCalmMode = effectiveCalmMode
        lifecycleScope.launch(Dispatchers.Default) {
            PhiCachedGeometry.prewarm(calmMode = initialCalmMode)
        }
        restoreSavedUiState(savedInstanceState)

        voiceGuide = VoiceGuideManager(
            context = this,
            deferInitializationMs = VOICE_GUIDE_DEFER_INIT_MS
        ) { transcript ->
            handleInstruction(transcript)
        }.also { mgr ->
            mgr.onTurnSpeechCompleted = {
                rearmHandsFreeListeningIfEligible()
            }
        }

        offlineSpeechRecognizer = AndroidOfflineSpeechRecognizer(
            context = this,
            onPartialTranscript = { partial ->
                typedInstruction = partial
                offlineDictationStatus = "On-device offline STT (0 B egress): $partial"
            },
            onFinalTranscript = { transcript ->
                offlineDictationActive = false
                typedInstruction = transcript
                offlineDictationStatus = "Transcribed offline (0 B egress)"
                handleInstruction(transcript)
            },
            onStateChanged = { nextState ->
                when (nextState) {
                    is OfflineSpeechState.Listening -> {
                        offlineDictationActive = true
                        offlineDictationStatus = nextState.partialTranscript.ifBlank {
                            "Listening strictly on-device (0 B egress)..."
                        }
                    }
                    is OfflineSpeechState.BlockedOfflineUnavailable -> {
                        offlineDictationActive = false
                        offlineDictationStatus = nextState.reason
                        statusMessage = nextState.reason
                    }
                    is OfflineSpeechState.Error -> {
                        offlineDictationActive = false
                        offlineDictationStatus = nextState.message
                        statusMessage = nextState.message
                    }
                    OfflineSpeechState.Idle,
                    is OfflineSpeechState.FinalResult -> {
                        offlineDictationActive = false
                    }
                }
            }
        )

        deviceConditionBridge = DeviceConditionBridge(this)
        deviceConditionBridge.applyIntentOverrides(intent)

        powerManager = getSystemService(Context.POWER_SERVICE) as? PowerManager
        syncThermalLevelFromBridge(notifyCore = false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            powerManager?.addThermalStatusListener(mainExecutor, thermalListener)
        }
        lifecycleScope.launch(Dispatchers.Default) {
            deviceConditionBridge.scheduleBackgroundRefresh()
        }

        applyControlPreviewIntent(intent)
        val launchIntent = intent
        val requestedHardenedModelsOnStart =
            launchIntent?.getBooleanExtra(EXTRA_OPEN_MODELS_SHEET, false) == true
        val requestedHardenedPrivacyOnStart =
            launchIntent?.getBooleanExtra(EXTRA_OPEN_PRIVACY_SHEET, false) == true
        lifecycleScope.launch(Dispatchers.IO) {
            modelsDir.mkdirs()
            vaultDir.mkdirs()
            stageBundledModelsFromAssetsIfPresent(modelsDir)
            runCatching {
                val bgDriver = AndroidJobSchedulerWorkDriver(applicationContext)
                val bgScheduler = SovereignBackgroundScheduler(driver = bgDriver)
                bgScheduler.reconcileAndEnqueue(
                    blueprints = SovereignBackgroundPolicyEngine.canonicalStarterBlueprints(),
                    snapshot = SovereignBackgroundDeviceSnapshot.probeLiveDevice(applicationContext)
                )
            }
            val liveOsSchedulerReceipt = probeHonestHeartbeatOsSchedulerReceipt(applicationContext)
            withContext(Dispatchers.Main) {
                osSchedulerReceipt = liveOsSchedulerReceipt
            }
            val initResult = clientInitMutex.withLock {
                runCatching {
                    ensureClientForModeLocked(
                        mode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                        forceAirGapLocked = true
                    )
                }
            }
            initResult.onSuccess {
                refreshFromCore()
                loadLocalModels()
                withContext(Dispatchers.Main) {
                    applyTestSeedIntent(launchIntent)
                    handleInboundShareIntent(launchIntent)
                    refreshJepaSuggestions()
                    if (requestedHardenedModelsOnStart) {
                        evaluateLiveModelCompatibility()
                    }
                    if (requestedHardenedPrivacyOnStart) {
                        verifyPrivacyAirlock()
                    }
                }
            }.onFailure { err ->
                withContext(Dispatchers.Main) {
                    lastOperationFailed = true
                    clientInitError = err.message ?: err.javaClass.simpleName
                    statusMessage = resolveSubstrateUnavailableMessage(
                        jniLoaded = SelfwareCoreJni.isLoaded,
                        jniLoadError = SelfwareCoreJni.loadError,
                        clientInitError = clientInitError
                    )
                    applyTestSeedIntent(launchIntent)
                }
            }
        }
        appearanceMode = SubstrateAppearanceMode.parse(intent?.getStringExtra(EXTRA_APPEARANCE_MODE))
            ?: SubstrateAppearanceMode.loadPersisted(this)
        val systemNightAtLaunch =
            (resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
                android.content.res.Configuration.UI_MODE_NIGHT_YES
        val launchDefaultDark = appearanceMode.resolveDarkTheme(systemNightAtLaunch)
        if (intent?.getBooleanExtra(EXTRA_OPEN_HEALTH_DIAGNOSTICS, false) == true) {
            showHealthDiagnosticsSheet = true
        }
        if (intent?.getBooleanExtra(EXTRA_OPEN_INVISIBLE_FORCES, false) == true) {
            showInvisibleForcesSheet = true
        }
        if (intent?.getBooleanExtra(EXTRA_OPEN_SINGULARITY_JOURNEY, false) == true) {
            showSingularityJourneySheet = true
        }
        if (intent?.getBooleanExtra(EXTRA_OPEN_MODEL_HEALTH, false) == true) {
            showModelHealthSheet = true
        }
        if (intent?.getBooleanExtra(EXTRA_OPEN_ENDPOINT_ENABLEMENT, false) == true) {
            showEndpointEnablementSheet = true
        }
        val requestedSwipeArcadeInit = intent?.getBooleanExtra(EXTRA_OPEN_SWIPE_ARCADE, false) == true
        val requestedTopChartsInit = intent?.getBooleanExtra(EXTRA_OPEN_TOP_CHARTS_WIDGETS, false) == true
        val requestedPhiMetaInit = intent?.getBooleanExtra(EXTRA_OPEN_PHI_META_AGENT, false) == true
        val requestedSovereignLanMeshInit =
            intent?.getBooleanExtra(EXTRA_OPEN_SOVEREIGN_LAN_MESH, false) == true ||
                intent?.getBooleanExtra(EXTRA_OPEN_SOVEREIGN_LAN_MESH_ALT, false) == true
        val requestedComposableStudioInit =
            intent?.getBooleanExtra(EXTRA_OPEN_COMPOSABLE_STUDIO, false) == true
        val requestedControlPlaneInit =
            intent?.getBooleanExtra(EXTRA_OPEN_CONTROL_PLANE, false) == true
        val requestedHardenedModelsInit =
            intent?.getBooleanExtra(EXTRA_OPEN_MODELS_SHEET, false) == true
        val requestedHardenedPrivacyInit =
            intent?.getBooleanExtra(EXTRA_OPEN_PRIVACY_SHEET, false) == true
        if (requestedSwipeArcadeInit) {
            initialSwipeArcadeMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE), defaultDark = launchDefaultDark)
            showSwipeArcadeSheet = true
        }
        if (requestedTopChartsInit) {
            initialTopChartsMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE), defaultDark = launchDefaultDark)
            showTopChartsSheet = true
        }
        if (requestedPhiMetaInit) {
            initialPhiMetaMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE), defaultDark = launchDefaultDark)
            showPhiMetaAgentSheet = true
        }
        if (requestedSovereignLanMeshInit) {
            initialSovereignLanMeshMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE), defaultDark = launchDefaultDark)
            showSovereignLanMeshSheet = true
        }
        if (requestedComposableStudioInit) {
            initialComposableStudioMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE), defaultDark = launchDefaultDark)
            showComposableStudioSheet = true
        }
        if (requestedControlPlaneInit) {
            showControlPlaneSheet = true
        }
        if (requestedHardenedModelsInit) {
            evaluateLiveModelCompatibility()
            showHardenedModelsSheet = true
        }
        if (requestedHardenedPrivacyInit) {
            verifyPrivacyAirlock()
            showHardenedPrivacySheet = true
        }
        if (!requestedSwipeArcadeInit && !requestedTopChartsInit && !requestedPhiMetaInit && !requestedSovereignLanMeshInit && !requestedComposableStudioInit && !requestedControlPlaneInit && !requestedHardenedModelsInit && !requestedHardenedPrivacyInit && (
                intent?.getBooleanExtra(EXTRA_OPEN_KALEIDO_DAY_NIGHT, false) == true ||
                    !intent?.getStringExtra(EXTRA_KALEIDO_MODE).isNullOrBlank()
                )
        ) {
            initialKaleidoMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE), defaultDark = launchDefaultDark)
            showKaleidoDayNightSheet = true
        }
        if (intent?.getBooleanExtra(EXTRA_OPEN_NANO_BANANA_WAIT, false) == true ||
            !intent?.getStringExtra(EXTRA_NANO_BANANA_SCENE).isNullOrBlank()
        ) {
            initialNanoBananaScene = resolveNanoBananaSceneExtra(intent?.getStringExtra(EXTRA_NANO_BANANA_SCENE), defaultDark = launchDefaultDark)
            showNanoBananaWaitSheet = true
        }
        UnifiedStudioRoute.fromWireId(intent?.getStringExtra(EXTRA_OPEN_STUDIO_ROUTE))?.let { route ->
            activeStudioRoute = route
        }
        applyLoadingGalleryIntent(intent)

        setContent {
            LaunchedEffect(
                client,
                airGapHardLock,
                ledger,
                activeStudioRoute,
                showLoadingGallerySheet,
                showSingularityJourneySheet,
                showHardenedPrivacySheet,
                isMorphing
            ) {
                val activeClient = client
                val sampledTx = withContext(Dispatchers.IO) {
                    runCatching {
                        (activeClient?.osSocketInspector ?: OsSocketTrafficStatsInspector.DEFAULT)
                            .inspectUidTrafficStats()
                            .uidTxBytes
                    }.getOrElse { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.observeOsUidTxAsync",
                            err
                        )
                        OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                    }
                }
                observedOsUidTxBytes = sampledTx
            }
            val dynamicHex = activeRenderedState?.accentHex ?: activeApp?.accentHex
            val effectiveDarkTheme = appearanceMode.resolveDarkTheme(isSystemInDarkTheme())
            SelfwareSubstrateTheme(accentHex = dynamicHex, darkTheme = effectiveDarkTheme) {
                Box(modifier = Modifier.fillMaxSize()) {
                    SubstrateFullscreenRoot()
                    if (showHealthDiagnosticsSheet) {
                        HealthDiagnosticsScreen(
                            client = client,
                            airGapHardLock = airGapHardLock,
                            sessionKey = healthDiagnosticsSessionKey,
                            wipePendingReinit = healthWipePendingReinit,
                            onDismiss = {
                                showHealthDiagnosticsSheet = false
                            },
                            onWipeCompleted = { handleHealthCryptographicWipeCompleted() },
                            onRequestReinitAfterWipe = { reinitializeAfterHealthWipe() },
                            onSyncWipePendingState = { pending ->
                                val wasPending = healthWipePendingReinit
                                val active = client
                                healthWipePendingReinit = active?.vaultWipedPendingReinit ?: pending
                                if (active != null) {
                                    strongBoxBacked = active.strongBoxBacked
                                }
                                if (wasPending && !healthWipePendingReinit) {
                                    refreshFromCore()
                                    loadLocalModels()
                                }
                            },
                            modifier = Modifier.fillMaxSize(),
                            trimResetTrigger = healthTrimResetGeneration,
                            biometricGate = biometricGateOverrideForTest ?: biometricGateManager
                        )
                    }
                    val customizingBundle = activeApp
                    if (showCustomizeAppSheet && customizingBundle != null) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(Color.Black.copy(alpha = 0.45f))
                                .clickable { showCustomizeAppSheet = false },
                            contentAlignment = Alignment.BottomCenter
                        ) {
                            CustomizeAppSheet(
                                bundle = customizingBundle,
                                onApplyPatchJsonSuspend = { appId, patchJson ->
                                    applyDirectCustomizationSuspend(appId, patchJson)
                                },
                                onRollback = { appId -> rollbackApp(appId) },
                                onClose = { showCustomizeAppSheet = false },
                                modifier = Modifier.clickable(enabled = false) {}
                            )
                        }
                    }

                    // v4.4 Post-Quantum Identity & Sovereign Wallet Modal Sheet (FLAG_SECURE guarded inside)
                    if (showPqWalletSheet) {
                        val hwSecurityLevel = remember(strongBoxBacked) {
                            runCatching { keystoreManager.wrappingKeySecurityLevelName() }
                                .getOrDefault(if (strongBoxBacked) "STRONGBOX" else "UNMEASURED")
                        }
                        val walletCallbacks = remember(client) { buildPqWalletCallbacks() }
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(Color.Black.copy(alpha = 0.55f))
                                .clickable {
                                    showPqWalletSheet = false
                                    pendingPqWalletIntent = null
                                }
                                .testTag("pq_wallet_modal_scrim"),
                            contentAlignment = Alignment.BottomCenter
                        ) {
                            Surface(
                                color = SelfwareColors.Canvas,
                                contentColor = SelfwareColors.TextPrimary,
                                shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp),
                                tonalElevation = 8.dp,
                                shadowElevation = 12.dp,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .widthIn(max = 720.dp)
                                    .safeDrawingPadding()
                                    .clickable(enabled = false) {}
                                    .testTag("sheet_pq_wallet")
                            ) {
                                PqSovereignWalletScreen(
                                    callbacks = walletCallbacks,
                                    biometricGate = biometricGateManager,
                                    hardwareSecurityLevelName = hwSecurityLevel,
                                    pendingWalletIntent = pendingPqWalletIntent,
                                    initialVaultSecurity = activeVaultSecurityPayload,
                                    onClose = {
                                        showPqWalletSheet = false
                                        pendingPqWalletIntent = null
                                    }
                                )
                            }
                        }
                    }

                    // Unified 1-Tap Sovereign Studio Overlays (Studios #1–#10)
                    // Wrap in an outer Box with `route.modalTestTag` so child screens retain their own root `.testTag(...)` without Compose semantics shadowing.
                    BackHandler(enabled = activeStudioRoute != null) {
                        activeStudioRoute = null
                    }
                    activeStudioRoute?.let { route ->
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag(route.modalTestTag)
                        ) {
                            when (route) {
                                UnifiedStudioRoute.LIVE_UI_SCULPTOR -> {
                                    val liveHardwareProfile = remember {
                                        design.selfware.substrate.ui.AndroidDeviceHardwareProfile.fromContext(this@MainActivity)
                                    }
                                    val measuredCloudBytes = if (ledger.cloudBytesMeasured && !ledger.isFailClosedBlocked) {
                                        ledger.cloudBytesSent
                                    } else {
                                        null
                                    }
                                    LiveUiSculptorSheet(
                                        initialState = design.selfware.substrate.ui.LiveUiSculptorState.initial(
                                            hardwareProfile = liveHardwareProfile,
                                            measuredCloudEgressBytes = measuredCloudBytes
                                        ),
                                        isDualPane = false,
                                        onDismiss = { activeStudioRoute = null }
                                    )
                                }
                                UnifiedStudioRoute.PQ_WALLET_PERCOLATOR_PUBLISH -> {
                                    PqWalletPercolatorAndPublishScreen(
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.HARDWARE_SETUP_HUMAN_PQ -> {
                                    val liveHardwareState = remember {
                                        HardwareSetupAndHumanPqState.forLiveAndroidHost(this@MainActivity)
                                    }
                                    HardwareSetupAndHumanPqScreen(
                                        initialState = liveHardwareState,
                                        onClose = { activeStudioRoute = null },
                                        onNextStepAction = { action ->
                                            activeStudioRoute = UnifiedStudioRoute.fromSetupNextStep(action)
                                        },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.MARKDOWN_CONTEXT_WORKSPACE -> {
                                    MarkdownContextWorkspaceScreen(
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.HEARTBEAT_PIPELINE_SYNERGY -> {
                                    HeartbeatPipelineAndSynergyScreen(
                                        hasMeasuredZeroEgressReceipt = client != null && isMeasuredZeroCloudEgress(
                                            airGapHardLock = airGapHardLock,
                                            ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                                            ledger = ledger,
                                            uidTxBytes = observedOsUidTxBytes,
                                            client = client
                                        ),
                                        privacyLedger = ledger,
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.DEEP_ASSISTANT_MIGRATIONS -> {
                                    DeepAssistantAndMigrationsScreen(
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.AUTOMATION_DATAFLOW -> {
                                    AutomationDataflowStudioScreen(
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.VISION_SELF_MAINTENANCE -> {
                                    VisionSelfMaintenanceStudioScreen(
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.HARDWARE_EXPERIMENT_LAB -> {
                                    HardwareExperimentLabStudioScreen(
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                UnifiedStudioRoute.SOVEREIGN_SAAS_COWORK -> {
                                    SovereignSaasCoworkStudioScreen(
                                        privacyLedger = ledger,
                                        ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                                        onClose = { activeStudioRoute = null },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                            }
                        }
                    }

                    // All-6 Live Artistic Flowy Loading Canvases Preview Gallery (intent-extra / BrowserStack QA)
                    BackHandler(enabled = showLoadingGallerySheet) {
                        showLoadingGallerySheet = false
                        previewLoadingCanvasStyle = null
                    }
                    if (showLoadingGallerySheet) {
                        SovereignFlowyLoadingGalleryScreen(
                            initialSelectedStyle = previewLoadingCanvasStyle,
                            reduceMotion = effectiveCalmMode,
                            zeroEgressVerified = client != null && isMeasuredZeroCloudEgress(
                                airGapHardLock = airGapHardLock,
                                ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                                ledger = ledger,
                                uidTxBytes = observedOsUidTxBytes,
                                client = client
                            ),
                            osSocketPosture = ledger.osSocketPosture,
                            txAccountingBasis = ledger.txAccountingBasis,
                            ledgerDegraded = ledger.ledgerDegraded,
                            isNativeLedgerBacked = client != null && ledgerMeasuredFromCore,
                            measuredLoadedMiB = modelHydrationLoadedMiB,
                            measuredTotalMiB = modelHydrationTotalMiB,
                            onClose = {
                                showLoadingGallerySheet = false
                                previewLoadingCanvasStyle = null
                            },
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_loading_gallery")
                        )
                    }

                    // Multi-Sensor Invisible Forces & Smart/Forgiving Coach Overlay
                    BackHandler(enabled = showInvisibleForcesSheet) {
                        showInvisibleForcesSheet = false
                    }
                    if (showInvisibleForcesSheet) {
                        InvisibleForcesAndCoachScreen(
                            client = client,
                            onClose = { showInvisibleForcesSheet = false },
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_invisible_forces_coach")
                        )
                    }

                    // Self-Singularity & Privacy Progression Overlay
                    BackHandler(enabled = showSingularityJourneySheet) {
                        showSingularityJourneySheet = false
                    }
                    if (showSingularityJourneySheet) {
                        val postLockDeltaForJourney = if (observedOsUidTxBytes >= 0L) {
                            client?.postLockUidTxDeltaFor(observedOsUidTxBytes)
                        } else {
                            null
                        }
                        SovereignSingularityJourneySheet(
                            client = client,
                            airGapHardLock = airGapHardLock,
                            ledgerMeasuredFromCore = ledgerMeasuredFromCore && postLockDeltaForJourney == 0L,
                            questReceiptEvaluator = { questKind ->
                                evaluateOnboardingQuestHonest(
                                    kind = questKind,
                                    client = client,
                                    modelsDir = modelsDir,
                                    airGapHardLock = airGapHardLock,
                                    ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                                    uidTxBytes = null
                                )
                            },
                            reduceMotion = effectiveCalmMode,
                            onClose = { showSingularityJourneySheet = false }
                        )
                    }

                    // 10-Axis Model Doctor & Safety Passports Overlay
                    BackHandler(enabled = showModelHealthSheet) {
                        showModelHealthSheet = false
                    }
                    if (showModelHealthSheet) {
                        SovereignModelHealthSheet(
                            client = client,
                            modelsDir = modelsDir,
                            airGapHardLock = airGapHardLock,
                            reduceMotion = effectiveCalmMode,
                            onClose = { showModelHealthSheet = false }
                        )
                    }

                    // Wave 6A: Zero-Config Endpoint & Local-Stack Enablement Studio Overlay
                    BackHandler(enabled = showEndpointEnablementSheet) {
                        showEndpointEnablementSheet = false
                    }
                    if (showEndpointEnablementSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_endpoint_enablement")
                        ) {
                            EndpointEnablementStudioScreen(
                                airGapHardLock = airGapHardLock,
                                client = client,
                                reduceMotion = effectiveCalmMode,
                                onClose = { showEndpointEnablementSheet = false }
                            )
                        }
                    }

                    // Wave 6B: Kaleido Archival Day & Nocturne Intaglio Night Color E-Ink Studio Overlay
                    BackHandler(enabled = showKaleidoDayNightSheet) {
                        showKaleidoDayNightSheet = false
                    }
                    if (showKaleidoDayNightSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_kaleido_day_night")
                        ) {
                            KaleidoArchivalDayNightStudioScreen(
                                initialMode = initialKaleidoMode,
                                onClose = { showKaleidoDayNightSheet = false }
                            )
                        }
                    }

                    // Wave 6C: Nano Banana 3 Flashy Horological Kinetic Wait-Screen Studio Overlay
                    BackHandler(enabled = showNanoBananaWaitSheet) {
                        showNanoBananaWaitSheet = false
                    }
                    if (showNanoBananaWaitSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_nano_banana_wait")
                        ) {
                            NanoBananaWaitScreenStudioSheet(
                                initialScene = initialNanoBananaScene,
                                reduceMotionOverride = if (effectiveLowOverheadMotion) true else null,
                                thermalCritical = isThermalThrottled,
                                onClose = { showNanoBananaWaitSheet = false }
                            )
                        }
                    }

                    // Wave 7A: Famous Tactile Swipe-Arcade & 1-Gesture Productivity Studio Overlay
                    BackHandler(enabled = showSwipeArcadeSheet) {
                        showSwipeArcadeSheet = false
                    }
                    if (showSwipeArcadeSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_swipe_arcade")
                        ) {
                            SwipeArcadeProductivityStudioSheet(
                                initialMode = initialSwipeArcadeMode,
                                onClose = { showSwipeArcadeSheet = false }
                            )
                        }
                    }

                    // Wave 7B: Top-Charts Interactive Widgets, Micro-Productivity & Innovative-UI Studio Overlay
                    BackHandler(enabled = showTopChartsSheet) {
                        showTopChartsSheet = false
                    }
                    if (showTopChartsSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_top_charts_widgets")
                        ) {
                            TopChartsProductivityStudioSheet(
                                initialMode = initialTopChartsMode,
                                onClose = { showTopChartsSheet = false }
                            )
                        }
                    }

                    // Wave 8: Sovereign Phi Policy Meta-Agent & Lean #35 Simplex Governor HUD Overlay
                    BackHandler(enabled = showPhiMetaAgentSheet) {
                        showPhiMetaAgentSheet = false
                    }
                    if (showPhiMetaAgentSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_phi_meta_agent")
                        ) {
                            PhiPolicyMetaAgentStudioSheet(
                                initialMode = initialPhiMetaMode,
                                onClose = { showPhiMetaAgentSheet = false }
                            )
                        }
                    }

                    // Wave 16: Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio Overlay
                    BackHandler(enabled = showSovereignLanMeshSheet) {
                        showSovereignLanMeshSheet = false
                    }
                    if (showSovereignLanMeshSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_sovereign_lan_mesh")
                        ) {
                            SovereignLanMeshStudioSheet(
                                initialMode = initialSovereignLanMeshMode,
                                privacyLedger = ledger,
                                ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                                onClose = { showSovereignLanMeshSheet = false }
                            )
                        }
                    }

                    // Wave 17: Composable Component Studio (Workflows, Reminders, Productivity, General Charts)
                    BackHandler(enabled = showComposableStudioSheet) {
                        showComposableStudioSheet = false
                    }
                    if (showComposableStudioSheet) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("sheet_composable_studio")
                        ) {
                            ComposableComponentStudioSheet(
                                initialMode = initialComposableStudioMode,
                                onClose = { showComposableStudioSheet = false }
                            )
                        }
                    }

                    // Wave 18: Hardened Control Plane Overlay (Pass A-C + P0 #2/#3/#4 + P1 #5 + DeviceMeshHub)
                    BackHandler(enabled = showControlPlaneSheet) {
                        showControlPlaneSheet = false
                    }
                    ControlPlaneModalOverlay(
                        visible = showControlPlaneSheet,
                        airGapHardLock = airGapHardLock,
                        pairedEndpoint = pairedLanEndpoint,
                        expectedDesktopPubkeyHex = deviceMeshClient?.activePairedSession?.qrPinnedDesktopPubkeyHex,
                        expectedDeviceId = deviceMeshClient?.activePairedSession?.deviceId,
                        initialPreviewSandboxMode = controlPreviewSandboxMode,
                        showLocalPreviewSandbox = controlPreviewSandboxMode,
                        selectedExecutionMode = selectedExecutionMode,
                        onExecutionModeChanged = { nextMode ->
                            selectedExecutionMode = nextMode
                        },
                        onClose = { showControlPlaneSheet = false },
                        initialLiveApprovals = livePendingApprovals,
                        liveCheckpoints = buildLiveVaultCheckpoints(apps),
                        liveBudget = ControlPlaneBudgetTelemetry(),
                        onPollLiveApprovals = { pollLiveMeshApprovalsSuspend() },
                        onDecideLiveApproval = { approval, decision ->
                            decideLiveMeshApprovalSuspend(approval, decision)
                        },
                        onAbortActiveOperation = {
                            cancelActiveSynthesisImmediately()
                        },
                        onResumeCheckpoint = { ckpt ->
                            resumeVaultCheckpointSuspend(ckpt)
                        },
                        sovereignTailnetOptIn = sovereignTailnetOptIn,
                        onSovereignTailnetOptInChanged = { enabled ->
                            sovereignTailnetOptIn = enabled
                            deviceMeshClient?.allowTailnet = enabled
                        },
                        onCheckDesktopHealth = { checkDesktopHealthSuspend() },
                        onRunDesktopOffloadTest = { prompt -> offloadToDesktopSuspend(prompt) },
                        onSyncEncryptedVaultDelta = { syncEncryptedVaultDeltaSuspend() },
                        onUnpairDesktopMesh = { unpairDesktopOverLan() },
                        onConfirmRecoveryReset = {
                            val activeClient = client
                            if (activeClient != null) {
                                withContext(Dispatchers.IO) {
                                    runCatching {
                                        val resetResult = activeClient.confirmScopedRecoveryReset(confirmedByUser = true)
                                        if (!resetResult.ok) {
                                            throw IllegalStateException(resetResult.detail)
                                        }
                                        resetResult.detail
                                    }
                                }
                            } else {
                                Result.success("Control Plane recovery state reset after explicit confirmation.")
                            }
                        }
                    )

                    // Wave 18: Full-Screen Models & Zero-Key Recipes Overlay (Pass C + P0 #2/#4)
                    BackHandler(enabled = showHardenedModelsSheet) {
                        showHardenedModelsSheet = false
                    }
                    if (showHardenedModelsSheet) {
                        Surface(
                            color = SelfwareColors.Canvas,
                            contentColor = SelfwareColors.TextPrimary,
                            modifier = Modifier
                                .fillMaxSize()
                                .safeDrawingPadding()
                                .testTag("sheet_hardened_models")
                        ) {
                            Column(modifier = Modifier.fillMaxSize()) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = SelfwareMetrics.ScreenPadding, vertical = 8.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Text(
                                        text = "MODELS & ZERO-KEY RECIPES",
                                        style = SelfwareTypography.SectionLabel,
                                        color = SelfwareColors.TextPrimary
                                    )
                                    IconButton(
                                        onClick = { showHardenedModelsSheet = false },
                                        modifier = Modifier
                                            .m3TouchTarget()
                                            .testTag("hardened_models_close_btn")
                                    ) {
                                        Icon(
                                            imageVector = Icons.Default.Close,
                                            contentDescription = "Close Models and Recipes",
                                            tint = SelfwareColors.TextPrimary
                                        )
                                    }
                                }
                                HorizontalDivider(color = SelfwareColors.Hairline)
                                ModelManagerScreen(
                                    modelsDir = modelsDir,
                                    airGapHardLock = airGapHardLock,
                                    modelsReport = modelsReport,
                                    inferenceMode = inferenceMode,
                                    pairedEndpoint = pairedLanEndpoint,
                                    allowTailnet = sovereignTailnetOptIn,
                                    networkController = AirGapNetworkController.shared,
                                    onPairDesktopUriSuspend = { uri ->
                                        pairDesktopOverLanSuspend(uri)
                                    },
                                    onUnpairDesktopMesh = { unpairDesktopOverLan() },
                                    onModelsChanged = { loadLocalModels(explicitReload = true) },
                                    compatibilityReport = compatibilityReport,
                                    onEvaluateCompatibility = { evaluateLiveModelCompatibility() },
                                    modifier = Modifier.weight(1f)
                                )
                            }
                        }
                    }

                    // Wave 18: Full-Screen Sovereign Privacy & Air-Gap Quiescence Ledger Overlay (P0 #2 + P1 #8)
                    BackHandler(enabled = showHardenedPrivacySheet) {
                        showHardenedPrivacySheet = false
                    }
                    if (showHardenedPrivacySheet) {
                        val deviceConditions by deviceConditionBridge.snapshot.collectAsState()
                        var sheetWitnessRevision by remember { mutableIntStateOf(0) }
                        var sheetWitnessedLedger by remember(client, airGapHardLock) { mutableStateOf<PrivacyLedger?>(null) }
                        var liveUidTx by remember(client, airGapHardLock) { mutableStateOf(observedOsUidTxBytes) }
                        LaunchedEffect(observedOsUidTxBytes) {
                            if (observedOsUidTxBytes >= 0L) {
                                liveUidTx = observedOsUidTxBytes
                            }
                        }
                        val effectiveSheetLedger = selectEffectiveWitnessedPrivacyLedger(
                            ledger = ledger,
                            witnessedLedger = sheetWitnessedLedger
                        )
                        val postLockUidTxDelta = remember(airGapHardLock, effectiveSheetLedger, client, liveUidTx, sheetWitnessRevision) {
                            if (liveUidTx >= 0L) {
                                client?.postLockUidTxDeltaFor(liveUidTx)
                            } else {
                                null
                            }
                        }
                        val activeTransfers = AirGapTransferPolicyController.global.activeCount
                        val coreMeasuredZero = client != null && isMeasuredZeroCloudEgress(
                            airGapHardLock = airGapHardLock,
                            ledgerMeasuredFromCore = ledgerMeasuredFromCore || sheetWitnessedLedger != null,
                            ledger = effectiveSheetLedger,
                            uidTxBytes = liveUidTx,
                            client = client
                        )
                        val honestAirGapZero =
                            coreMeasuredZero &&
                                postLockUidTxDelta == 0L &&
                                activeTransfers == 0
                        Surface(
                            color = SelfwareColors.Canvas,
                            contentColor = SelfwareColors.TextPrimary,
                            modifier = Modifier
                                .fillMaxSize()
                                .safeDrawingPadding()
                                .testTag("sheet_hardened_privacy_ledger")
                        ) {
                            Column(modifier = Modifier.fillMaxSize()) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = SelfwareMetrics.ScreenPadding, vertical = 8.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(2.dp)
                                    ) {
                                        Text(
                                            text = "SOVEREIGN PRIVACY & AIR-GAP",
                                            style = SelfwareTypography.SectionLabel,
                                            color = SelfwareColors.TextPrimary
                                        )
                                        Text(
                                            text = when {
                                                honestAirGapZero ->
                                                    "AIR-GAP 0 B OK · active_transfers=$activeTransfers · Measured 0 B"
                                                airGapHardLock && (postLockUidTxDelta ?: 0L) > 0L ->
                                                    "OS EGRESS · ${design.selfware.substrate.ui.formatBytes(postLockUidTxDelta ?: 0L)} · active_transfers=$activeTransfers"
                                                !ledgerMeasuredFromCore && sheetWitnessedLedger == null || !effectiveSheetLedger.isAuthoritativeMeasuredZeroCloud ->
                                                    "AIR-GAP UNMEASURED · active_transfers=$activeTransfers"
                                                liveUidTx < 0L ->
                                                    "TrafficStats UNSUPPORTED · active_transfers=$activeTransfers"
                                                airGapHardLock && postLockUidTxDelta == null ->
                                                    "AIR-GAP UNMEASURED · active_transfers=$activeTransfers"
                                                else ->
                                                    "LAN/UNLOCKED · active_transfers=$activeTransfers"
                                            },
                                            style = SelfwareTypography.MonoCode,
                                            color = if (honestAirGapZero) {
                                                HonestStatusLevel.VERIFIED.textColor()
                                            } else {
                                                SelfwareColors.TextSecondary
                                            },
                                            modifier = Modifier.testTag("hardened_privacy_quiescence_header")
                                        )
                                    }
                                    IconButton(
                                        onClick = { showHardenedPrivacySheet = false },
                                        modifier = Modifier
                                            .m3TouchTarget()
                                            .testTag("hardened_privacy_close_btn")
                                    ) {
                                        Icon(
                                            imageVector = Icons.Default.Close,
                                            contentDescription = "Close Sovereign Privacy Ledger",
                                            tint = SelfwareColors.TextPrimary
                                        )
                                    }
                                }
                                HorizontalDivider(color = SelfwareColors.Hairline)
                                PrivacyLedgerScreen(
                                    ledger = ledger,
                                    airGapHardLock = airGapHardLock,
                                    sovereignLanPairingEnabled = sovereignLanPairingEnabled,
                                    strongBoxBacked = strongBoxBacked,
                                    keystoreSecurityLevel = keystoreSecurityLevel,
                                    client = client,
                                    onLedgerWitnessed = { refreshed, witnessedUidTx, _ ->
                                        sheetWitnessedLedger = refreshed
                                        liveUidTx = witnessedUidTx
                                        observedOsUidTxBytes = witnessedUidTx
                                        ledger = refreshed
                                        ledgerMeasuredFromCore = true
                                        sheetWitnessRevision += 1
                                    },
                                    networkController = AirGapNetworkController.shared,
                                    reduceMotion = effectiveCalmMode,
                                    deviceConditions = deviceConditions,
                                    onRefreshConditions = { deviceConditionBridge.scheduleBackgroundRefresh() },
                                    onTriggerBiometric = {
                                        deviceConditionBridge.authenticate(this@MainActivity) { ok, detail ->
                                            statusMessage = "Biometric check: ${if (ok) "authenticated" else detail}"
                                        }
                                    },
                                    ledgerMeasured = ledgerMeasuredFromCore,
                                    onRefresh = {
                                        deviceConditionBridge.scheduleBackgroundRefresh()
                                        verifyPrivacyAirlock()
                                    },
                                    onPrivacyModeChanged = { nextMode -> handleUiPrivacyModeChanged(nextMode) },
                                    selectedPersona = activePersona,
                                    personaProfiles = personaProfiles,
                                    onSelectPersona = { selectPersona(it) },
                                    selectedAppId = selectedPermissionAppId,
                                    availableAppIds = apps.map { it.appId },
                                    onSelectAppId = { nextAppId ->
                                        selectedPermissionAppId = nextAppId
                                        refreshInterfaceTogglesAndPrompt(nextAppId)
                                    },
                                    interfaceToggles = interfaceToggles,
                                    devicePromptPreview = devicePromptPreview,
                                    solanaCapabilities = solanaCapabilities,
                                    onSetInterfaceEnabled = { appId, ifaceId, enabled ->
                                        toggleInterfaceEnabled(appId, ifaceId, enabled)
                                    },
                                    onGrantInterface = { appId, ifaceId ->
                                        grantAppInterface(appId, ifaceId)
                                    },
                                    onRevokeInterface = { appId, ifaceId ->
                                        revokeAppInterface(appId, ifaceId)
                                    },
                                    onRevokeAllKillSwitch = { triggerGlobalKillSwitch() },
                                    onRefreshCapabilitiesAndPrompt = {
                                        refreshInterfaceTogglesAndPrompt(selectedPermissionAppId)
                                    },
                                    onReenableAllGlobal = { reenableAllGlobalInterfaces() },
                                    onOpenPqWallet = {
                                        showHardenedPrivacySheet = false
                                        showPqWalletSheet = true
                                    },
                                    modifier = Modifier.weight(1f)
                                )
                            }
                        }
                    }

                    // v0.9.32 Forgiving Bounded Tool Approval Sheet (`requires_user_approval`, Rust-authored)
                    pendingBoundedApproval?.let { approvalPrompt ->
                        ForgivingBoundedApprovalSheet(
                            prompt = approvalPrompt,
                            onApprove = {
                                pendingBoundedApproval = null
                                handleInstruction(
                                    instruction = approvalPrompt.originalTranscript,
                                    hostApprovalJson = approvalPrompt.toHostApprovalJson(approved = true)
                                )
                            },
                            onCancel = {
                                pendingBoundedApproval = null
                                lastOperationCancelled = true
                                lastOperationFailed = false
                                statusMessage = "Cancelled — nothing was changed."
                            }
                        )
                    }

                    // v4.4 Voice Clarification & Fail-Closed Biometric Confirmation Sheet
                    activeVoiceClarification?.let { clarPayload ->
                        val modalAccent = parseHexColorOrAccent(activeRenderedState?.accentHex ?: activeApp?.accentHex)
                        ClarificationSheet(
                            payload = clarPayload,
                            biometricGate = biometricGateManager,
                            onSelectOption = { option, proof ->
                                resolveVoiceClarificationOption(clarPayload, option, proof)
                            },
                            onCancel = {
                                activeVoiceClarification = null
                                if (clarPayload.isBiometricGated) {
                                    statusMessage = "Cancelled critical action — zero changes applied."
                                }
                            },
                            accentColor = modalAccent
                        )
                    }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        deviceConditionBridge.applyIntentOverrides(intent)
        syncThermalLevelFromBridge(notifyCore = true)
        applyControlPreviewIntent(intent)
        applyTestSeedIntent(intent)
        handleInboundShareIntent(intent)
        refreshJepaSuggestions()
        SubstrateAppearanceMode.parse(intent.getStringExtra(EXTRA_APPEARANCE_MODE))?.let {
            updateAppearanceMode(it)
        }
        val requestedRoute = UnifiedStudioRoute.fromWireId(intent.getStringExtra(EXTRA_OPEN_STUDIO_ROUTE))
        val requestedGallery = shouldOpenLoadingGalleryFromIntentExtras(
            intent.getBooleanExtra(EXTRA_OPEN_LOADING_GALLERY, false),
            intent.getStringExtra(EXTRA_OPEN_STUDIO_ROUTE),
            intent.getStringExtra(EXTRA_PREVIEW_LOADING_STYLE)
        )
        val requestedSwipeArcade = intent.getBooleanExtra(EXTRA_OPEN_SWIPE_ARCADE, false)
        val requestedTopCharts = intent.getBooleanExtra(EXTRA_OPEN_TOP_CHARTS_WIDGETS, false)
        val requestedPhiMeta = intent.getBooleanExtra(EXTRA_OPEN_PHI_META_AGENT, false)
        val requestedSovereignLanMesh =
            intent.getBooleanExtra(EXTRA_OPEN_SOVEREIGN_LAN_MESH, false) ||
                intent.getBooleanExtra(EXTRA_OPEN_SOVEREIGN_LAN_MESH_ALT, false)
        val requestedComposableStudio =
            intent.getBooleanExtra(EXTRA_OPEN_COMPOSABLE_STUDIO, false)
        val requestedControlPlane =
            intent.getBooleanExtra(EXTRA_OPEN_CONTROL_PLANE, false)
        val requestedHardenedModels =
            intent.getBooleanExtra(EXTRA_OPEN_MODELS_SHEET, false)
        val requestedHardenedPrivacy =
            intent.getBooleanExtra(EXTRA_OPEN_PRIVACY_SHEET, false)
        val requestedKaleido = !requestedSwipeArcade && !requestedTopCharts && !requestedPhiMeta && !requestedSovereignLanMesh && !requestedComposableStudio && !requestedControlPlane && !requestedHardenedModels && !requestedHardenedPrivacy && (
            intent.getBooleanExtra(EXTRA_OPEN_KALEIDO_DAY_NIGHT, false) ||
                !intent.getStringExtra(EXTRA_KALEIDO_MODE).isNullOrBlank()
            )
        val requestedNanoBanana = intent.getBooleanExtra(EXTRA_OPEN_NANO_BANANA_WAIT, false) ||
            !intent.getStringExtra(EXTRA_NANO_BANANA_SCENE).isNullOrBlank()
        val hasExplicitOverlayTarget = requestedRoute != null ||
            requestedGallery ||
            requestedKaleido ||
            requestedNanoBanana ||
            requestedSwipeArcade ||
            requestedTopCharts ||
            requestedPhiMeta ||
            requestedSovereignLanMesh ||
            requestedComposableStudio ||
            requestedControlPlane ||
            requestedHardenedModels ||
            requestedHardenedPrivacy ||
            intent.getBooleanExtra(EXTRA_OPEN_HEALTH_DIAGNOSTICS, false) ||
            intent.getBooleanExtra(EXTRA_OPEN_INVISIBLE_FORCES, false) ||
            intent.getBooleanExtra(EXTRA_OPEN_SINGULARITY_JOURNEY, false) ||
            intent.getBooleanExtra(EXTRA_OPEN_MODEL_HEALTH, false) ||
            intent.getBooleanExtra(EXTRA_OPEN_ENDPOINT_ENABLEMENT, false)
        if (hasExplicitOverlayTarget) {
            activeStudioRoute = null
            showLoadingGallerySheet = false
            showInvisibleForcesSheet = false
            showSingularityJourneySheet = false
            showModelHealthSheet = false
            showEndpointEnablementSheet = false
            showKaleidoDayNightSheet = false
            showNanoBananaWaitSheet = false
            showSwipeArcadeSheet = false
            showTopChartsSheet = false
            showPhiMetaAgentSheet = false
            showSovereignLanMeshSheet = false
            showComposableStudioSheet = false
            showControlPlaneSheet = false
            showHardenedModelsSheet = false
            showHardenedPrivacySheet = false
            showHealthDiagnosticsSheet = false
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_HEALTH_DIAGNOSTICS, false)) {
            showHealthDiagnosticsSheet = true
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_INVISIBLE_FORCES, false)) {
            showInvisibleForcesSheet = true
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_SINGULARITY_JOURNEY, false)) {
            showSingularityJourneySheet = true
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_MODEL_HEALTH, false)) {
            showModelHealthSheet = true
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_ENDPOINT_ENABLEMENT, false)) {
            showEndpointEnablementSheet = true
        }
        if (requestedSwipeArcade) {
            initialSwipeArcadeMode = resolveKaleidoModeExtra(intent.getStringExtra(EXTRA_KALEIDO_MODE))
            showSwipeArcadeSheet = true
        }
        if (requestedTopCharts) {
            initialTopChartsMode = resolveKaleidoModeExtra(intent.getStringExtra(EXTRA_KALEIDO_MODE))
            showTopChartsSheet = true
        }
        if (requestedPhiMeta) {
            initialPhiMetaMode = resolveKaleidoModeExtra(intent.getStringExtra(EXTRA_KALEIDO_MODE))
            showPhiMetaAgentSheet = true
        }
        if (requestedSovereignLanMesh) {
            initialSovereignLanMeshMode = resolveKaleidoModeExtra(intent.getStringExtra(EXTRA_KALEIDO_MODE))
            showSovereignLanMeshSheet = true
        }
        if (requestedComposableStudio) {
            initialComposableStudioMode = resolveKaleidoModeExtra(intent.getStringExtra(EXTRA_KALEIDO_MODE))
            showComposableStudioSheet = true
        }
        if (requestedControlPlane) {
            showControlPlaneSheet = true
        }
        if (requestedHardenedModels) {
            evaluateLiveModelCompatibility()
            showHardenedModelsSheet = true
        }
        if (requestedHardenedPrivacy) {
            verifyPrivacyAirlock()
            showHardenedPrivacySheet = true
        }
        if (requestedKaleido) {
            initialKaleidoMode = resolveKaleidoModeExtra(intent.getStringExtra(EXTRA_KALEIDO_MODE))
            showKaleidoDayNightSheet = true
        }
        if (requestedNanoBanana) {
            initialNanoBananaScene = resolveNanoBananaSceneExtra(intent.getStringExtra(EXTRA_NANO_BANANA_SCENE))
            showNanoBananaWaitSheet = true
        }
        if (requestedRoute != null) {
            activeStudioRoute = requestedRoute
        }
        applyLoadingGalleryIntent(intent)
    }

    fun dispatchTourIntent(intent: Intent) {
        onNewIntent(intent)
    }

    private fun applyLoadingGalleryIntent(launchIntent: Intent?) {
        if (launchIntent == null) return
        val openGallery = launchIntent.getBooleanExtra(EXTRA_OPEN_LOADING_GALLERY, false)
        val studioRoute = launchIntent.getStringExtra(EXTRA_OPEN_STUDIO_ROUTE)
        val previewStyleRaw = launchIntent.getStringExtra(EXTRA_PREVIEW_LOADING_STYLE)
        if (shouldOpenLoadingGalleryFromIntentExtras(openGallery, studioRoute, previewStyleRaw)) {
            previewLoadingCanvasStyle = SovereignLoadingCanvasStyle.fromWireId(previewStyleRaw)
            showLoadingGallerySheet = true
        }
    }

    private fun syncThermalLevelFromBridge(notifyCore: Boolean) {
        val snap = deviceConditionBridge.snapshot.value
        val nextThermal = if (snap.overrideActive) {
            snap.thermalLevel
        } else {
            powerManager?.let { pm ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    runCatching { mapAndroidThermalStatus(pm.currentThermalStatus) }
                        .getOrDefault(MobileThermalLevel.UNMEASURED)
                } else {
                    MobileThermalLevel.UNMEASURED
                }
            } ?: snap.thermalLevel
        }
        val changed = thermalLevel != nextThermal
        thermalLevel = nextThermal
        if (notifyCore && changed) {
            client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.THERMAL_CHANGE, nextThermal)
        }
    }

    override fun onStart() {
        super.onStart()
        reduceMotionEnabled = readSystemReduceMotion()
        registerFrameMetricsListener()
        deviceConditionBridge.registerCallbacks()
        client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.FOREGROUND, thermalLevel)
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        registerFrameMetricsListener()
    }

    override fun onResume() {
        super.onResume()
        val activeClient = client
        val currentThermal = thermalLevel
        lifecycleScope.launch(Dispatchers.Default) {
            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.FOREGROUND, currentThermal)
        }
    }

    override fun onPause() {
        // P1 #5: Urgent lock-free preemption off-lock when backgrounding / pausing so active native
        // operations halt within <= 1 token step without blocking the UI main thread.
        val activeClient = client
        val currentThermal = thermalLevel
        lifecycleScope.launch(Dispatchers.Default) {
            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.MEMORY_WARNING, currentThermal)
            activeClient?.cancelActiveOperation()
        }
        super.onPause()
    }

    override fun onStop() {
        unregisterFrameMetricsListener()
        super.onStop()
        voiceGuide.cancel()
        offlineSpeechRecognizer.cancel()
        offlineDictationActive = false
        deviceConditionBridge.unregisterCallbacks()
        val activeClient = client
        val currentThermal = thermalLevel
        lifecycleScope.launch(Dispatchers.Default) {
            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.BACKGROUND, currentThermal)
            activeClient?.cancelActiveOperation()
        }
        client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.BACKGROUND, thermalLevel)
        clearBurnableConfidantUiStateIfActive()
    }

    override fun onDetachedFromWindow() {
        unregisterFrameMetricsListener()
        super.onDetachedFromWindow()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(STATE_APPEARANCE_MODE, appearanceMode.wireId)
        outState.putString(STATE_EXECUTION_MODE, selectedExecutionMode.name)
        outState.putBoolean(STATE_READ_ALOUD_ENABLED, readAloudEnabled)
        outState.putBoolean(STATE_SHOW_CONTROL_PLANE, showControlPlaneSheet)
        outState.putBoolean(STATE_SHOW_HARDENED_MODELS, showHardenedModelsSheet)
        outState.putBoolean(STATE_SHOW_HARDENED_PRIVACY, showHardenedPrivacySheet)
        outState.putBoolean(STATE_SHOW_HEALTH_SHEET, showHealthDiagnosticsSheet)
        outState.putBoolean(STATE_SHOW_SINGULARITY_SHEET, showSingularityJourneySheet)
        outState.putBoolean(STATE_SHOW_MODEL_HEALTH_SHEET, showModelHealthSheet)
        outState.putBoolean(STATE_SHOW_ENDPOINT_STUDIO_SHEET, showEndpointEnablementSheet)
        outState.putString(STATE_TYPED_INSTRUCTION, typedInstruction)
        activeStudioRoute?.let { outState.putString(STATE_ACTIVE_STUDIO_ROUTE, it.wireId) }
    }

    private fun updateAppearanceMode(mode: SubstrateAppearanceMode) {
        appearanceMode = mode
        SubstrateAppearanceMode.persist(this, mode)
        val prefTheme = mode.rustUserPrefThemeValue()
        val activeClient = client
        if (prefTheme != null && activeClient != null) {
            lifecycleScope.launch(Dispatchers.IO) {
                runCatching {
                    activeClient.userPrefsJson("""{"op":"set","key":"theme","value":"$prefTheme"}""")
                }
            }
        }
    }

    private fun restoreSavedUiState(savedInstanceState: Bundle?) {
        if (savedInstanceState == null) return
        SubstrateAppearanceMode.parse(savedInstanceState.getString(STATE_APPEARANCE_MODE))?.let {
            appearanceMode = it
        }
        savedInstanceState.getString(STATE_EXECUTION_MODE)?.let { raw ->
            runCatching { ExecutionMode.valueOf(raw) }.getOrNull()?.let { selectedExecutionMode = it }
        }
        readAloudEnabled = savedInstanceState.getBoolean(STATE_READ_ALOUD_ENABLED, false)
        showControlPlaneSheet = savedInstanceState.getBoolean(STATE_SHOW_CONTROL_PLANE, showControlPlaneSheet)
        showHardenedModelsSheet = savedInstanceState.getBoolean(STATE_SHOW_HARDENED_MODELS, showHardenedModelsSheet)
        showHardenedPrivacySheet = savedInstanceState.getBoolean(STATE_SHOW_HARDENED_PRIVACY, showHardenedPrivacySheet)
        showHealthDiagnosticsSheet = savedInstanceState.getBoolean(STATE_SHOW_HEALTH_SHEET, showHealthDiagnosticsSheet)
        showSingularityJourneySheet = savedInstanceState.getBoolean(STATE_SHOW_SINGULARITY_SHEET, showSingularityJourneySheet)
        showModelHealthSheet = savedInstanceState.getBoolean(STATE_SHOW_MODEL_HEALTH_SHEET, showModelHealthSheet)
        showEndpointEnablementSheet = savedInstanceState.getBoolean(STATE_SHOW_ENDPOINT_STUDIO_SHEET, showEndpointEnablementSheet)
        savedInstanceState.getString(STATE_TYPED_INSTRUCTION)?.let { typedInstruction = it }
        UnifiedStudioRoute.fromWireId(savedInstanceState.getString(STATE_ACTIVE_STUDIO_ROUTE))?.let {
            activeStudioRoute = it
        }
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) {
            val activeClient = client
            val snapThermal = thermalLevel
            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.MEMORY_WARNING, snapThermal)
            lifecycleScope.launch(Dispatchers.IO) {
                runCatching { activeClient?.onLifecycleEvent(MobileLifecycleEvent.MEMORY_WARNING, snapThermal) }
            }
            clearBurnableConfidantUiStateIfActive()
            healthTrimResetGeneration++
            statusMessage = "Android onTrimMemory($level) triggered; notified Rust core to trim KV cache."
        }
    }

    override fun onDestroy() {
        unregisterFrameMetricsListener()
        kvReuseRelaxJob?.cancel()
        deviceConditionBridge.unregisterCallbacks()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            powerManager?.removeThermalStatusListener(thermalListener)
        }
        offlineSpeechRecognizer.destroy()
        voiceGuide.shutdown()
        val closing = client
        client = null
        deviceMeshClient = null
        AirGapNetworkController.shared.bindCoreBridge(null)
        closing?.cancelOperation(0L)
        if (closing != null) {
            CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
                runCatching { closing.close() }
            }
        }
        super.onDestroy()
    }

    private fun registerFrameMetricsListener() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
        if (frameMetricsListenerRegistered || isFinishing || isDestroyed) return
        if (reduceMotionEnabled || adaptiveLowOverheadMotion || adaptiveMotionBudgetTracker.isWindowComplete) return
        val activeWindow = window ?: return
        val decorView = activeWindow.peekDecorView() ?: return
        if (!decorView.isAttachedToWindow) return
        val listener = frameMetricsListener ?: return
        runCatching {
            activeWindow.addOnFrameMetricsAvailableListener(listener, frameMetricsHandler)
            frameMetricsListenerRegistered = true
        }
    }

    private fun unregisterFrameMetricsListener() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
        if (frameMetricsHandlerInitialized) {
            frameMetricsHandler.removeCallbacks(unregisterFrameMetricsRunnable)
        }
        if (!frameMetricsListenerRegistered) return
        frameMetricsListenerRegistered = false
        val listener = frameMetricsListener ?: return
        val activeWindow = window ?: return
        runCatching {
            activeWindow.removeOnFrameMetricsAvailableListener(listener)
        }
    }

    private fun readSystemReduceMotion(): Boolean {
        val animatorOff = runCatching {
            Settings.Global.getFloat(contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        }.getOrDefault(false)
        if (!hardwareMotionProfileCached) {
            val am = runCatching {
                getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            }.getOrNull()
            cachedIsLowRamDevice = runCatching { am?.isLowRamDevice == true }.getOrDefault(false)
            cachedTotalRamMb = runCatching {
                val info = ActivityManager.MemoryInfo()
                am?.getMemoryInfo(info)
                if (info.totalMem > 0L) info.totalMem / (1024L * 1024L) else null
            }.getOrNull()
            cachedSocModel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                runCatching { Build.SOC_MODEL }.getOrDefault("")
            } else {
                ""
            }
            cachedHardwareHint = buildHardwareHint(
                hardware = Build.HARDWARE,
                board = Build.BOARD,
                model = Build.MODEL,
                device = Build.DEVICE
            )
            hardwareMotionProfileCached = true
        }
        return shouldEnableLowOverheadMotion(
            systemReduceMotion = animatorOff,
            isLowRamDevice = cachedIsLowRamDevice,
            totalRamMb = cachedTotalRamMb,
            socModel = cachedSocModel,
            hardware = cachedHardwareHint
        )
    }

    private fun triggerKvReusePulse(reusedTokens: Int) {
        lastReusedPrefixTokens = reusedTokens.coerceAtLeast(0)
        kvReuseRelaxJob?.cancel()
        if (lastReusedPrefixTokens <= 0) {
            kvReusePulseActive = false
            return
        }
        kvReusePulseActive = true
        kvReuseRelaxJob = lifecycleScope.launch {
            delay(2_600L)
            kvReusePulseActive = false
        }
    }

    private val isNeuralLiveActive: Boolean
        get() = inferenceMode == InferenceMode.NEURAL_LIVE

    private val activeComputeBackendLabel: String
        get() = InferenceMode.formatComputeBadge(
            mode = if (isNeuralLiveActive) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC,
            backend = modelsReport?.backend
        )

    @OptIn(ExperimentalLayoutApi::class)
    @Composable
    private fun SubstrateFullscreenRoot() {
        val voiceState by voiceGuide.state.collectAsState()
        val captureMode by voiceGuide.captureMode.collectAsState()
        val currentViseme by voiceGuide.currentViseme.collectAsState()
        val audioLevel by voiceGuide.audioLevel.collectAsState()
        val audioBands by voiceGuide.audioBands.collectAsState()
        val isLocalPcmOnly by voiceGuide.isLocalPcmOnly.collectAsState()
        val localPcmStatusHint by voiceGuide.localPcmStatusHint.collectAsState()
        val shouldFocusComposer by voiceGuide.shouldFocusComposer.collectAsState()
        val composerFocusRequester = remember { FocusRequester() }

        val accentColor = parseHexColorOrAccent(activeRenderedState?.accentHex ?: activeApp?.accentHex)
        val isListening = voiceState is VoiceGuideState.Listening
        val calmMode = effectiveCalmMode

        val lifecycleOwner = LocalLifecycleOwner.current
        DisposableEffect(lifecycleOwner, client) {
            val observer = LifecycleEventObserver { _, event ->
                val activeClient = client
                val snapThermal = thermalLevel
                when (event) {
                    Lifecycle.Event.ON_PAUSE, Lifecycle.Event.ON_STOP -> {
                        lifecycleScope.launch(Dispatchers.Default) {
                            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.MEMORY_WARNING, snapThermal)
                            if (event == Lifecycle.Event.ON_STOP) {
                                activeClient?.cancelActiveOperation()
                            }
                        }
                    }
                    Lifecycle.Event.ON_RESUME -> {
                        lifecycleScope.launch(Dispatchers.Default) {
                            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.FOREGROUND, snapThermal)
                        }
                    }
                    else -> Unit
                }
            }
            lifecycleOwner.lifecycle.addObserver(observer)
            onDispose {
                lifecycleOwner.lifecycle.removeObserver(observer)
            }
        }

        val density = LocalDensity.current
        val layoutDirection = LocalLayoutDirection.current
        val safeInsets = WindowInsets.displayCutout.union(WindowInsets.systemBars)
        val safeTopDp = with(density) { safeInsets.getTop(density).toDp().value }
        val safeBottomDp = with(density) { safeInsets.getBottom(density).toDp().value }
        val safeLeftDp = with(density) { safeInsets.getLeft(density, layoutDirection).toDp().value }
        val safeRightDp = with(density) { safeInsets.getRight(density, layoutDirection).toDp().value }

        val safeArea = if (layoutDirection == androidx.compose.ui.unit.LayoutDirection.Rtl) {
            SafeAreaInsets(
                top = safeTopDp,
                bottom = safeBottomDp,
                leading = safeRightDp,
                trailing = safeLeftDp
            )
        } else {
            SafeAreaInsets(
                top = safeTopDp,
                bottom = safeBottomDp,
                leading = safeLeftDp,
                trailing = safeRightDp
            )
        }

        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .background(SelfwareColors.Canvas)
        ) {
            val viewportMetrics = ViewportMetrics(
                widthDp = maxWidth.value,
                heightDp = maxHeight.value,
                safeArea = safeArea
            )
            val orbController = remember { FloatingPhiOrbController(viewportMetrics) }
            LaunchedEffect(viewportMetrics) {
                orbController.updateViewport(viewportMetrics)
            }

            LaunchedEffect(shouldFocusComposer) {
                if (shouldFocusComposer) {
                    orbController.openSheet(OrbSheet.MORPH_TYPE)
                    delay(120L)
                    runCatching { composerFocusRequester.requestFocus() }
                    voiceGuide.clearComposerFocusRequest()
                }
            }

            LaunchedEffect(requestOpenMorphTypeSheet) {
                if (requestOpenMorphTypeSheet) {
                    orbController.openSheet(OrbSheet.MORPH_TYPE)
                    delay(120L)
                    runCatching { composerFocusRequester.requestFocus() }
                    requestOpenMorphTypeSheet = false
                }
            }

            val canvasPhiMood = resolvePhiMood(
                isPrivacySheetOpen = false,
                voiceState = voiceState,
                isMorphing = isMorphing,
                morphStreamPreview = morphStreamPreview,
                lastOperationSucceeded = lastOperationSucceeded,
                hasError = lastOperationFailed,
                activePeripheral = activePeripheral,
                isEureka = isEurekaPulse
            )
            val phiMood = resolvePhiMood(
                isPrivacySheetOpen = orbController.activeSheet == OrbSheet.PRIVACY_PERIPHERALS,
                voiceState = voiceState,
                isMorphing = isMorphing,
                morphStreamPreview = morphStreamPreview,
                lastOperationSucceeded = lastOperationSucceeded,
                hasError = lastOperationFailed,
                activePeripheral = activePeripheral,
                isEureka = isEurekaPulse
            )
            val expressionState = resolveMascotExpressionState(
                voiceState = voiceState,
                isMorphing = isMorphing,
                lastOperationSucceeded = lastOperationSucceeded,
                hasError = lastOperationFailed,
                activePeripheral = activePeripheral,
                isEureka = isEurekaPulse
            )
            val launcherCopy = remember(
                activePersona,
                expressionState,
                activeApp?.name,
                activePeripheral,
                airGapHardLock,
                isNeuralLiveActive
            ) {
                PhiPersonaVoiceBridge.resolveCopy(
                    context = PersonaCopyContext(
                        personaId = activePersona,
                        screen = MascotScreenContext.LAUNCHER,
                        state = expressionState,
                        activeAppTitle = activeApp?.name,
                        activePeripheral = activePeripheral,
                        isAirgapped = airGapHardLock,
                        isNeuralLive = isNeuralLiveActive
                    ),
                    activePersona = activePersona
                )
            }
            val privacyCopy = remember(
                activePersona,
                expressionState,
                activePeripheral,
                airGapHardLock,
                isNeuralLiveActive
            ) {
                PhiPersonaVoiceBridge.resolveCopy(
                    context = PersonaCopyContext(
                        personaId = activePersona,
                        screen = MascotScreenContext.PRIVACY,
                        state = expressionState,
                        activePeripheral = activePeripheral,
                        isAirgapped = airGapHardLock,
                        isNeuralLive = isNeuralLiveActive
                    ),
                    activePersona = activePersona
                )
            }

            val heroStallStage = HeroStallGuideLogic.resolveStage(
                idleMillis = heroIdleMillis,
                hasInteracted = heroHasInteracted,
                isListening = isListening,
                isMorphing = isMorphing
            )
            LaunchedEffect(activeApp, heroHasInteracted, isListening, isMorphing) {
                if (activeApp != null || heroHasInteracted || isListening || isMorphing) {
                    heroIdleMillis = 0L
                } else {
                    heroIdleMillis = 0L
                    delay(HeroStallGuideLogic.PRIMARY_CTA_STALL_MS)
                    heroIdleMillis = HeroStallGuideLogic.PRIMARY_CTA_STALL_MS
                    delay(HeroStallGuideLogic.FLOATING_ORB_STALL_MS - HeroStallGuideLogic.PRIMARY_CTA_STALL_MS)
                    heroIdleMillis = HeroStallGuideLogic.FLOATING_ORB_STALL_MS
                }
            }

            CompositionLocalProvider(LocalViewportMetrics provides viewportMetrics) {
                Box(modifier = Modifier.fillMaxSize()) {
                    // 0. Full-bleed unmarked episodic-memory ambient curve backdrop (pointer pass-through)
                    AmbientCurveBackdrop(
                        curve = activeApp?.ambientCurve ?: HeroStallGuideLogic.defaultHeroCurve,
                        isDark = SelfwareColors.IsDark,
                        lowOverdraw = calmMode,
                        modifier = Modifier.fillMaxSize()
                    )

                    // 1. True edge-to-edge fullscreen substrate canvas with zero fixed chrome
                    val currentBundle = activeApp
                    if (currentBundle != null) {
                        val activeTemplate = medicalTemplates.firstOrNull { it.appId == currentBundle.appId }
                        val isElderHalShield = currentBundle.appId == "elder_eob_scam_shield" ||
                            (activeTemplate?.blockedCapabilities?.any {
                                it == "webview" || it == "tel_dialer" || it == "sms_send" || it == "qr_url_launch"
                            } == true && activeTemplate.appId == "elder_eob_scam_shield")
                        val isBurnableConfidant = currentBundle.appId == "burnable_confidant" ||
                            activeTemplate?.ephemeralBurnSupported == true

                        val bannerSafeArea = viewportMetrics.safeArea.sanitized()
                        Column(modifier = Modifier.fillMaxSize()) {
                            if (isElderHalShield) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(SelfwareColors.PanelAlt)
                                        .padding(
                                            start = (bannerSafeArea.leading + 14f).dp,
                                            end = (bannerSafeArea.trailing + 14f).dp,
                                            top = (bannerSafeArea.top + 8f).dp,
                                            bottom = 8.dp
                                        )
                                        .testTag("elder_hal_firewall_banner"),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    val halZeroEgressVerified = client != null && isMeasuredZeroCloudEgress(
                                        airGapHardLock = airGapHardLock,
                                        ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                                        ledger = ledger,
                                        uidTxBytes = observedOsUidTxBytes,
                                        client = client
                                    )
                                    val halTint = if (halZeroEgressVerified) {
                                        HonestStatusLevel.VERIFIED.textColor()
                                    } else {
                                        HonestStatusLevel.INFO.textColor()
                                    }
                                    Icon(
                                        imageVector = Icons.Default.Shield,
                                        contentDescription = null,
                                        tint = halTint,
                                        modifier = Modifier.size(16.dp)
                                    )
                                    Text(
                                        text = if (halZeroEgressVerified) {
                                            "HAL FIREWALL ACTIVE · WEBVIEW / TEL / SMS / QR BLOCKED · MEASURED 0 B CLOUD"
                                        } else {
                                            "HAL FIREWALL ACTIVE · WEBVIEW / TEL / SMS / QR BLOCKED · EGRESS UNMEASURED"
                                        },
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = halTint,
                                        maxLines = 2,
                                        softWrap = true,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                }
                            }
                            if (isBurnableConfidant) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(SelfwareColors.PanelAlt)
                                        .padding(
                                            start = (bannerSafeArea.leading + 14f).dp,
                                            end = (bannerSafeArea.trailing + 14f).dp,
                                            top = (if (isElderHalShield) 6f else bannerSafeArea.top + 6f).dp,
                                            bottom = 6.dp
                                        )
                                        .testTag("burnable_confidant_bar"),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Text(
                                        text = "EPHEMERAL CONFIDANT · AUTO-BURN ON BACKGROUND",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        color = SelfwareColors.TextSecondary,
                                        maxLines = 2,
                                        softWrap = true,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f)
                                    )
                                    Button(
                                        onClick = { burnActiveConfidantSession() },
                                        colors = ButtonDefaults.buttonColors(
                                            containerColor = SelfwareColors.StatusBlocked,
                                            contentColor = SelfwareColors.Panel
                                        ),
                                        modifier = Modifier
                                            .heightIn(min = 48.dp)
                                            .testTag("burnable_confidant_burn_button")
                                    ) {
                                        Icon(
                                            imageVector = Icons.Default.LocalFireDepartment,
                                            contentDescription = null,
                                            modifier = Modifier.size(14.dp)
                                        )
                                        Text(
                                            text = " 1-Tap Burn",
                                            fontSize = 11.sp,
                                            maxLines = 2,
                                            softWrap = true,
                                            overflow = TextOverflow.Ellipsis
                                        )
                                    }
                                }
                            }
                            ForgivingStatusReceiptSection(
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)
                            )
                            SubstrateRenderer(
                                bundle = currentBundle,
                                renderedState = activeRenderedState,
                                inferenceMode = if (isNeuralLiveActive) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC,
                                computeBackend = modelsReport?.backend,
                                reduceMotion = effectiveLowOverheadMotion,
                                thermalThrottled = isThermalThrottled,
                                appState = activeAppState,
                                onStateChanged = { k, v -> activeAppState = activeAppState + (k to v) },
                                onDispatchAction = { actionId, inputs, searchQuery, activeTab ->
                                    dispatchWidgetAction(
                                        appId = currentBundle.appId,
                                        actionId = actionId,
                                        inputs = inputs,
                                        searchQuery = searchQuery,
                                        activeTab = activeTab
                                    )
                                },
                                onVoicePrompt = { prompt -> requestMicAndStartVoice(seedPrompt = prompt) },
                                onRollback = { appId -> rollbackApp(appId) },
                                onCustomize = { showCustomizeAppSheet = true },
                                viewportMetrics = viewportMetrics,
                                jepaReport = jepaReport,
                                onJepaSuggestionSelected = { suggestion ->
                                    handleInstruction(suggestion.voicePrompt)
                                },
                                opGeneration = currentOpGeneration,
                                rollbackSignal = widgetRollbackSignal,
                                modifier = Modifier
                                    .weight(1f)
                                    .fillMaxWidth()
                            )
                        }
                    } else {
                        HeroVoiceMorphCanvas(
                            accentColor = accentColor,
                            isListening = isListening,
                            voiceState = voiceState,
                            phiMood = canvasPhiMood,
                            phiViseme = currentViseme,
                            audioLevel = audioLevel,
                            audioBands = audioBands,
                            isLocalPcmOnly = isLocalPcmOnly,
                            localPcmStatusHint = localPcmStatusHint,
                            viewportMetrics = viewportMetrics,
                            personaCopy = launcherCopy,
                            stallStage = heroStallStage,
                            calmMode = calmMode,
                            onUserInteracted = {
                                heroHasInteracted = true
                                heroIdleMillis = 0L
                            },
                            onOpenWorkspaceScm = {
                                heroHasInteracted = true
                                orbController.openSheet(OrbSheet.WORKSPACE_SCM)
                            },
                            onOpenStudioRoute = { route ->
                                heroHasInteracted = true
                                activeStudioRoute = route
                            },
                            onOpenInvisibleForces = {
                                heroHasInteracted = true
                                showInvisibleForcesSheet = true
                            },
                            modifier = Modifier.fillMaxSize()
                        )
                    }

                    // 1b. Transient Smart Ambiguity Clarification Pill (<= 4 quick-pick chips, dismissible)
                    val clarificationPrompt = activeClarification
                    if (currentBundle != null && clarificationPrompt != null && clarificationPrompt.appId == currentBundle.appId) {
                        val sa = viewportMetrics.safeArea.sanitized()
                        SmartClarificationOrbPill(
                            prompt = clarificationPrompt,
                            accentColor = accentColor,
                            onSelectOption = { opt -> applyClarificationOption(clarificationPrompt, opt) },
                            onDismiss = { activeClarification = null },
                            modifier = Modifier
                                .align(Alignment.BottomCenter)
                                .padding(
                                    start = (sa.leading + 14f).dp,
                                    end = (sa.trailing + 78f).dp,
                                    bottom = (sa.bottom + 18f).dp
                                )
                                .widthIn(max = 560.dp)
                        )
                    }

                    // 2. Transient Prefill/Decode Telemetry Ribbon + All-6 Flowy Waiting Canvases + v4.4 Chain Execution Timeline Card
                    val isVoiceCommandRunning = isMorphing ||
                        voiceState is VoiceGuideState.RoutingIntent ||
                        voiceState is VoiceGuideState.BuildingMicroApp
                    val measuredZeroEgress = client != null && isMeasuredZeroCloudEgress(
                        airGapHardLock = airGapHardLock,
                        ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                        ledger = ledger,
                        uidTxBytes = observedOsUidTxBytes,
                        client = client
                    )
                    val morphPhaseLabel = resolveMorphProgressPhaseLabel(
                        isMorphing = isMorphing,
                        streamedTokenCount = streamedTokenCount,
                        morphStreamPreview = morphStreamPreview
                    )
                    val activeWaitingContext = SovereignLoadingRouter.resolveActiveContext(
                        isHydratingModels = isHydratingModels,
                        isVoiceCommandRunning = isVoiceCommandRunning,
                        isPqSigningOrExporting = isPqSigningOrExporting,
                        isVerifyingFormalAirlock = isVerifyingFormalAirlock,
                        isVisionOrSensorCapturing = isVisionOrSensorCapturing,
                        isAppBuildingOrMigrating = isAppBuildingOrMigrating,
                        activePrompt = morphPrompt.takeIf { it.isNotBlank() },
                        detailSubtitle = activeWaitingDetail ?: morphPhaseLabel,
                        loadedMiB = modelHydrationLoadedMiB,
                        totalMiB = modelHydrationTotalMiB,
                        zeroEgressVerified = measuredZeroEgress,
                        osSocketPosture = ledger.osSocketPosture,
                        txAccountingBasis = ledger.txAccountingBasis,
                        ledgerDegraded = ledger.ledgerDegraded,
                        isNativeLedgerBacked = client != null && ledgerMeasuredFromCore,
                        isCancellable = isVoiceCommandRunning
                    )
                    val currentChain = activeChainExecution
                    if (isMorphing || activeWaitingContext != null || currentChain != null) {
                        Column(
                            modifier = Modifier
                                .align(Alignment.TopCenter)
                                .windowInsetsPadding(WindowInsets.displayCutout.union(WindowInsets.systemBars))
                                .padding(top = 8.dp, start = 12.dp, end = 12.dp)
                                .widthIn(max = 720.dp)
                                .fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            if (isMorphing) {
                                val panelAltInk = accessibleAccentInk(
                                    accent = accentColor,
                                    background = SelfwareColors.PanelAlt,
                                    isDark = SelfwareColors.IsDark
                                )
                                val tokenPillContainer = compositeColorOver(
                                    foreground = accentColor.copy(alpha = 0.14f),
                                    background = SelfwareColors.PanelAlt
                                )
                                val tokenPillInk = accessibleAccentInk(
                                    accent = accentColor,
                                    background = tokenPillContainer,
                                    isDark = SelfwareColors.IsDark
                                )
                                Card(
                                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt.copy(alpha = 0.96f)),
                                    border = BorderStroke(1.dp, accentColor.copy(alpha = 0.6f)),
                                    shape = RoundedCornerShape(14.dp),
                                    modifier = Modifier.fillMaxWidth()
                                ) {
                                    Column(
                                        modifier = Modifier.padding(12.dp),
                                        verticalArrangement = Arrangement.spacedBy(6.dp)
                                    ) {
                                        FlowRow(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            verticalArrangement = Arrangement.spacedBy(6.dp)
                                        ) {
                                            Text(
                                                text = if (isNeuralLiveActive) "MORPHING · LFM3-1.7B GSQ-RCO" else "MORPHING · LOCAL SYNTHESIS",
                                                fontFamily = FontFamily.Monospace,
                                                fontWeight = FontWeight.Bold,
                                                fontSize = 11.sp,
                                                color = panelAltInk,
                                                modifier = Modifier.align(Alignment.CenterVertically)
                                            )
                                            Row(
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                                modifier = Modifier.align(Alignment.CenterVertically)
                                            ) {
                                                if (lastReusedPrefixTokens > 0) {
                                                    KvReusePulseBadge(
                                                        reusedPrefixTokens = lastReusedPrefixTokens,
                                                        pulseActive = kvReusePulseActive
                                                    )
                                                }
                                                if (streamedTokenCount > 0) {
                                                    Text(
                                                        text = "$streamedTokenCount tok",
                                                        fontFamily = FontFamily.Monospace,
                                                        fontWeight = FontWeight.SemiBold,
                                                        fontSize = 10.sp,
                                                        color = tokenPillInk,
                                                        modifier = Modifier
                                                            .background(accentColor.copy(alpha = 0.14f), RoundedCornerShape(12.dp))
                                                            .padding(horizontal = 6.dp, vertical = 2.dp)
                                                    )
                                                }
                                                PhiStatusPill(mood = phiMood)
                                            }
                                        }
                                        LivingTelemetryShimmerRibbon(accentColor = accentColor, calmMode = calmMode)
                                        if (morphPhaseLabel != null) {
                                            Text(
                                                text = morphPhaseLabel,
                                                fontFamily = FontFamily.Monospace,
                                                fontWeight = FontWeight.SemiBold,
                                                fontSize = 11.sp,
                                                color = panelAltInk,
                                                modifier = Modifier.testTag("morph_progress_phase_label")
                                            )
                                        }
                                        val morphFlowyContext = activeWaitingContext ?: SovereignLoadingRouter.contextFor(
                                            phase = SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH,
                                            subtitle = morphPhaseLabel ?: morphPrompt.takeIf { it.isNotBlank() }?.let {
                                                "Morphing \"$it\" strictly on-device (FunctionGemma + LFM3)."
                                            },
                                            zeroEgressVerified = measuredZeroEgress,
                                            osSocketPosture = ledger.osSocketPosture,
                                            txAccountingBasis = ledger.txAccountingBasis,
                                            ledgerDegraded = ledger.ledgerDegraded,
                                            isNativeLedgerBacked = client != null && ledgerMeasuredFromCore,
                                            isCancellable = true
                                        )
                                        SovereignFlowyLoadingScreen(
                                            context = morphFlowyContext,
                                            reduceMotion = calmMode,
                                            compact = true,
                                            scrollable = false,
                                            onCancel = { cancelActiveSynthesisImmediately() }
                                        )
                                        Text(
                                            text = "\"$morphPrompt\"",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = SelfwareColors.TextPrimary
                                        )
                                        if (morphStreamPreview.isNotEmpty()) {
                                            Text(
                                                text = morphStreamPreview.takeLast(96),
                                                fontFamily = FontFamily.Monospace,
                                                fontSize = 11.sp,
                                                color = panelAltInk
                                            )
                                        }
                                    }
                                }
                            } else if (activeWaitingContext != null) {
                                SovereignFlowyLoadingScreen(
                                    context = activeWaitingContext,
                                    reduceMotion = calmMode,
                                    compact = true,
                                    scrollable = false,
                                    onCancel = if (activeWaitingContext.isCancellable) {
                                        { cancelActiveSynthesisImmediately() }
                                    } else {
                                        null
                                    }
                                )
                            }

                            if (currentChain != null) {
                                ChainExecutionTimelineCard(
                                    chain = currentChain,
                                    onAtomicRollback = { chain -> rollbackActiveChain(chain) },
                                    onDismiss = { activeChainExecution = null },
                                    accentColor = accentColor
                                )
                            }
                        }
                    }

                    // 3. AssistiveTouch-style Translucent Floating Phi Orb + 6-Action Radial Command Ring + Sheets
                    FloatingPhiOrbOverlay(
                        controller = orbController,
                        phiMood = phiMood,
                        phiViseme = currentViseme,
                        isListening = isListening,
                        audioLevel = audioLevel,
                        audioBands = audioBands,
                        streamingTokenCount = if (isMorphing) streamedTokenCount else 0,
                        reduceMotion = calmMode,
                        thermalThrottled = isThermalThrottled,
                        accentColor = accentColor,
                        apps = apps,
                        activeApp = activeApp,
                        canUndo = activeApp?.canRollback == true,
                        onToggleVoice = {
                            if (isListening) {
                                voiceGuide.stopListeningAndCommit()
                            } else {
                                requestMicAndStartVoice(seedPrompt = null)
                            }
                        },
                        onUndo = {
                            val current = activeApp
                            if (current != null && current.canRollback) {
                                rollbackApp(current.appId)
                            } else {
                                statusMessage = "No earlier snapshot to undo."
                            }
                        },
                        onSelectApp = { app -> selectApp(app) },
                        onNewMorph = {
                            bumpOpGeneration()
                            activeApp = null
                            activeRenderedState = null
                            activeAppState = emptyMap()
                            lastOperationSucceeded = false
                            refreshJepaSuggestions()
                        },
                        morphSheetContent = {
                            MorphTypeSheetContent(
                                typedInstruction = typedInstruction,
                                onTypedInstructionChange = { typedInstruction = it },
                                onSubmitInstruction = { prompt ->
                                    orbController.dismissSheet()
                                    handleInstruction(prompt)
                                },
                                isListening = isListening,
                                onToggleVoice = {
                                    if (isListening) {
                                        voiceGuide.stopListeningAndCommit()
                                    } else {
                                        requestMicAndStartVoice(seedPrompt = null)
                                    }
                                },
                                composerFocusRequester = composerFocusRequester,
                                accentColor = accentColor,
                                examplePrompts = VOICE_EXAMPLE_CHIPS,
                                voiceStatusBanner = {
                                    Column(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalArrangement = Arrangement.spacedBy(8.dp)
                                    ) {
                                        VoiceStateBanner(
                                            voiceState = voiceState,
                                            captureMode = captureMode,
                                            accentColor = accentColor,
                                            audioBands = audioBands,
                                            isLocalPcmOnly = isLocalPcmOnly,
                                            localPcmStatusHint = localPcmStatusHint,
                                            calmMode = calmMode
                                        )
                                        FlowRow(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            verticalArrangement = Arrangement.spacedBy(6.dp)
                                        ) {
                                            FilterChip(
                                                selected = offlineDictationActive,
                                                onClick = { toggleOfflineVoiceDictation() },
                                                label = {
                                                    Text(
                                                        text = if (offlineDictationActive) {
                                                            "Stop Offline STT"
                                                        } else {
                                                            "Offline Dictation (0 B)"
                                                        },
                                                        fontFamily = FontFamily.Monospace,
                                                        fontSize = 11.sp
                                                    )
                                                },
                                                modifier = Modifier.testTag("morph_offline_stt_toggle")
                                            )
                                            FilterChip(
                                                selected = pendingVisionDigest != null,
                                                onClick = {
                                                    if (pendingVisionDigest != null) {
                                                        pendingVisionDigest = null
                                                        lastVisionAnalysis = null
                                                    } else {
                                                        captureLocalScreenVisionDigest()
                                                    }
                                                },
                                                label = {
                                                    Text(
                                                        text = if (pendingVisionDigest != null) {
                                                            "Vision OCR Attached ×"
                                                        } else {
                                                            "Local Vision OCR (0 B)"
                                                        },
                                                        fontFamily = FontFamily.Monospace,
                                                        fontSize = 11.sp
                                                    )
                                                },
                                                modifier = Modifier.testTag("morph_local_vision_attach")
                                            )
                                            FilterChip(
                                                selected = readAloudEnabled,
                                                onClick = {
                                                    readAloudEnabled = !readAloudEnabled
                                                    if (!readAloudEnabled) {
                                                        voiceGuide.cancel()
                                                    }
                                                },
                                                label = {
                                                    Text(
                                                        text = if (readAloudEnabled) {
                                                            "Read Aloud: ON"
                                                        } else {
                                                            "Read Aloud: OFF"
                                                        },
                                                        fontFamily = FontFamily.Monospace,
                                                        fontSize = 11.sp
                                                    )
                                                },
                                                modifier = Modifier.testTag("morph_read_aloud_toggle")
                                            )
                                        }
                                        offlineDictationStatus?.let { sttNote ->
                                            Text(
                                                text = sttNote,
                                                fontFamily = FontFamily.Monospace,
                                                fontSize = 11.sp,
                                                color = if (sttNote.contains("blocked", ignoreCase = true)) {
                                                    HonestStatusLevel.BLOCKED.textColor()
                                                } else {
                                                    SelfwareColors.TextSecondary
                                                },
                                                modifier = Modifier.testTag("morph_offline_stt_status")
                                            )
                                        }
                                        pendingVisionDigest?.let { vis ->
                                            val report = lastVisionAnalysis
                                            val warn = if (report?.injectionDetected == true) {
                                                " · QUARANTINED INJECTION"
                                            } else {
                                                ""
                                            }
                                            Text(
                                                text = "vis[${vis.source} · untrusted_ocr=${vis.untrustedOcr}$warn · 0 B]: ${vis.summary}",
                                                fontFamily = FontFamily.Monospace,
                                                fontSize = 10.sp,
                                                color = if (report?.injectionDetected == true) {
                                                    HonestStatusLevel.BLOCKED.textColor()
                                                } else {
                                                    HonestStatusLevel.INFO.textColor()
                                                },
                                                modifier = Modifier.testTag("morph_local_vision_status")
                                            )
                                        }
                                    }
                                },
                                quickChipsBar = if (isListening) {
                                    { QuickVoiceMorphChipBar() }
                                } else {
                                    null
                                }
                            )
                        },
                        privacySheetContent = {
                            val sheetDeviceConditions by deviceConditionBridge.snapshot.collectAsState()
                            PrivacyLedgerScreen(
                                ledger = ledger,
                                airGapHardLock = airGapHardLock,
                                sovereignLanPairingEnabled = sovereignLanPairingEnabled,
                                strongBoxBacked = strongBoxBacked,
                                keystoreSecurityLevel = keystoreSecurityLevel,
                                client = client,
                                onLedgerWitnessed = { refreshed, _, _ ->
                                    ledger = refreshed
                                    ledgerMeasuredFromCore = true
                                },
                                networkController = AirGapNetworkController.shared,
                                reduceMotion = calmMode,
                                deviceConditions = sheetDeviceConditions,
                                onRefreshConditions = { deviceConditionBridge.scheduleBackgroundRefresh() },
                                onTriggerBiometric = {
                                    deviceConditionBridge.authenticate(this@MainActivity) { ok, detail ->
                                        statusMessage = "Biometric check: ${if (ok) "authenticated" else detail}"
                                    }
                                },
                                ledgerMeasured = ledgerMeasuredFromCore,
                                onRefresh = {
                                    deviceConditionBridge.scheduleBackgroundRefresh()
                                    verifyPrivacyAirlock()
                                },
                                onPrivacyModeChanged = { nextMode -> handleUiPrivacyModeChanged(nextMode) },
                                viseme = currentViseme,
                                selectedPersona = activePersona,
                                personaProfiles = personaProfiles,
                                personaCopy = privacyCopy,
                                onSelectPersona = { selectPersona(it) },
                                selectedAppId = selectedPermissionAppId,
                                availableAppIds = apps.map { it.appId },
                                onSelectAppId = { nextAppId ->
                                    selectedPermissionAppId = nextAppId
                                    refreshInterfaceTogglesAndPrompt(nextAppId)
                                },
                                interfaceToggles = interfaceToggles,
                                devicePromptPreview = devicePromptPreview,
                                solanaCapabilities = solanaCapabilities,
                                onSetInterfaceEnabled = { appId, ifaceId, enabled ->
                                    toggleInterfaceEnabled(appId, ifaceId, enabled)
                                },
                                onGrantInterface = { appId, ifaceId ->
                                    grantAppInterface(appId, ifaceId)
                                },
                                onRevokeInterface = { appId, ifaceId ->
                                    revokeAppInterface(appId, ifaceId)
                                },
                                onRevokeAllKillSwitch = { triggerGlobalKillSwitch() },
                                onRefreshCapabilitiesAndPrompt = {
                                    refreshInterfaceTogglesAndPrompt(selectedPermissionAppId)
                                },
                                onReenableAllGlobal = { reenableAllGlobalInterfaces() },
                                onOpenPqWallet = {
                                    orbController.dismissSheet()
                                    showPqWalletSheet = true
                                },
                                modifier = Modifier.fillMaxSize()
                            )
                        },
                        modelsSheetContent = {
                            ModelManagerScreen(
                                modelsDir = modelsDir,
                                airGapHardLock = airGapHardLock,
                                modelsReport = modelsReport,
                                inferenceMode = inferenceMode,
                                pairedEndpoint = pairedLanEndpoint,
                                allowTailnet = sovereignTailnetOptIn,
                                networkController = AirGapNetworkController.shared,
                                onPairDesktopUriSuspend = { uri ->
                                    pairDesktopOverLanSuspend(uri)
                                },
                                onUnpairDesktopMesh = { unpairDesktopOverLan() },
                                onModelsChanged = { loadLocalModels(explicitReload = true) },
                                compatibilityReport = compatibilityReport,
                                onEvaluateCompatibility = { evaluateLiveModelCompatibility() },
                                modifier = Modifier.fillMaxSize()
                            )
                        },
                        workspaceSheetContent = {
                            WorkspaceScmSheet(
                                client = client,
                                onVaultStateChanged = {
                                    val wasPending = healthWipePendingReinit
                                    val activeClient = client
                                    healthWipePendingReinit = activeClient?.vaultWipedPendingReinit ?: false
                                    if (activeClient != null) {
                                        strongBoxBacked = activeClient.strongBoxBacked
                                        activeClient.invalidateCachedMicroAppState()
                                    }
                                    syncAndBumpOpGeneration(activeClient)
                                    widgetRollbackSignal += 1
                                    refreshFromCore(forceReloadActiveMicroApp = true)
                                    if (wasPending && !healthWipePendingReinit) {
                                        loadLocalModels()
                                    }
                                },
                                onActiveWorkspaceChanged = { wsId ->
                                    activeWorkspaceId = wsId
                                },
                                modifier = Modifier.fillMaxSize()
                            )
                        },
                        onOpenStudioRoute = { route ->
                            heroHasInteracted = true
                            activeStudioRoute = route
                        },
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }
    }

    @Composable
    private fun LivingTelemetryShimmerRibbon(accentColor: Color, calmMode: Boolean) {
        if (calmMode) {
            LinearProgressIndicator(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(4.dp)
                    .clip(RoundedCornerShape(999.dp)),
                color = accentColor,
                trackColor = SelfwareColors.Hairline
            )
            return
        }
        val infinite = rememberInfiniteTransition(label = "living_telemetry_shimmer")
        val phase by infinite.animateFloat(
            initialValue = -0.45f,
            targetValue = 1.45f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 1150, easing = LinearEasing),
                repeatMode = RepeatMode.Restart
            ),
            label = "shimmer_phase"
        )
        val hairlineColor = SelfwareColors.Hairline
        val secondarySweep = SelfwareColors.AccentAlt
        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(4.dp)
                .clip(RoundedCornerShape(999.dp))
                .background(hairlineColor)
        ) {
            val sweepW = max(size.width * 0.42f, 64f)
            val startX = phase * size.width - sweepW * 0.5f
            drawRoundRect(
                brush = Brush.horizontalGradient(
                    colors = listOf(
                        accentColor.copy(alpha = 0f),
                        accentColor.copy(alpha = 0.9f),
                        secondarySweep,
                        accentColor.copy(alpha = 0.9f),
                        accentColor.copy(alpha = 0f)
                    ),
                    startX = startX,
                    endX = startX + sweepW
                ),
                topLeft = Offset(startX, 0f),
                size = Size(sweepW, size.height),
                cornerRadius = CornerRadius(size.height / 2f, size.height / 2f)
            )
        }
    }

    @Composable
    private fun KvReusePulseBadge(reusedPrefixTokens: Int, pulseActive: Boolean) {
        val emerald = SelfwareColors.StatusVerified
        Row(
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier
                .background(
                    emerald.copy(alpha = if (pulseActive) 0.24f else 0.14f),
                    RoundedCornerShape(12.dp)
                )
                .border(
                    BorderStroke(
                        if (pulseActive) 1.4.dp else 1.dp,
                        emerald.copy(alpha = if (pulseActive) 0.92f else 0.48f)
                    ),
                    RoundedCornerShape(12.dp)
                )
                .padding(horizontal = 7.dp, vertical = 2.dp)
                .semantics { contentDescription = "KV prefix reuse: $reusedPrefixTokens tokens" }
        ) {
            Text(
                text = "KV REUSE ⚡ $reusedPrefixTokens tok",
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                fontSize = 10.sp,
                color = if (SelfwareColors.IsDark) emerald else Color(0xFF065F46)
            )
        }
    }

    @Composable
    private fun MiniSpectrumBarStrip(bands: List<Float>, calmMode: Boolean) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(2.5.dp),
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.height(18.dp)
        ) {
            for (idx in 0 until PcmSpectrumAnalyzer.BAND_COUNT) {
                val raw = bands.getOrElse(idx) { 0f }
                val clamped = if (raw.isFinite()) raw.coerceIn(0f, 1f) else 0f
                val barDp = if (calmMode) 4.dp else max(3f, clamped * 16f).dp
                Box(
                    modifier = Modifier
                        .width(3.dp)
                        .height(barDp)
                        .clip(RoundedCornerShape(999.dp))
                        .background(if (clamped > 0.62f) SelfwareColors.Accent else SelfwareColors.StatusVerified)
                )
            }
        }
    }

    @Composable
    private fun QuickVoiceMorphChipBar() {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            VoiceGuideManager.QUICK_VOICE_MORPH_CHIPS.forEach { chip ->
                FilterChip(
                    selected = false,
                    onClick = { voiceGuide.selectQuickVoiceChip(chip) },
                    label = {
                        Text(
                            text = chip.label,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 11.sp
                        )
                    },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Default.GraphicEq,
                            contentDescription = null,
                            tint = SelfwareColors.StatusVerified,
                            modifier = Modifier.size(14.dp)
                        )
                    },
                    colors = FilterChipDefaults.filterChipColors(
                        containerColor = SelfwareColors.PanelAlt,
                        labelColor = SelfwareColors.TextPrimary
                    ),
                    border = FilterChipDefaults.filterChipBorder(
                        enabled = true,
                        selected = false,
                        borderColor = SelfwareColors.StatusVerified.copy(alpha = 0.55f)
                    )
                )
            }
        }
    }

    @OptIn(ExperimentalLayoutApi::class)
    @Composable
    private fun HeroVoiceMorphCanvas(
        accentColor: Color,
        isListening: Boolean,
        voiceState: VoiceGuideState,
        phiMood: PhiMood,
        phiViseme: PhiViseme,
        audioLevel: Float,
        audioBands: List<Float>,
        isLocalPcmOnly: Boolean,
        localPcmStatusHint: String?,
        viewportMetrics: ViewportMetrics,
        personaCopy: PersonaCopyOutput,
        stallStage: HeroStallGuideStage,
        calmMode: Boolean,
        onUserInteracted: () -> Unit,
        onOpenWorkspaceScm: () -> Unit,
        onOpenStudioRoute: (UnifiedStudioRoute) -> Unit,
        onOpenInvisibleForces: () -> Unit = {},
        modifier: Modifier = Modifier
    ) {
        val phiWhisperText = when (voiceState) {
            is VoiceGuideState.Listening ->
                if (isLocalPcmOnly) {
                    localPcmStatusHint ?: VoiceGuideManager.DEFAULT_LOCAL_PCM_HINT
                } else {
                    voiceState.partialTranscript.ifBlank { "Listening strictly on-device — say what private app to build." }
                }
            is VoiceGuideState.RoutingIntent ->
                "Routing \"${voiceState.transcript}\" locally..."
            is VoiceGuideState.BuildingMicroApp ->
                resolveMorphProgressPhaseLabel(
                    isMorphing = true,
                    streamedTokenCount = streamedTokenCount,
                    morphStreamPreview = voiceState.streamedTokens.ifEmpty { morphStreamPreview }
                ) ?: "Morphing \"${voiceState.instruction}\" on-device..."
            is VoiceGuideState.Speaking ->
                voiceState.reply
            is VoiceGuideState.Error ->
                voiceState.message
            is VoiceGuideState.UnavailableOnDevice ->
                "Tap a starter below or open Morph / Type from the Phi Orb."
            VoiceGuideState.Idle -> if (isMorphing) {
                resolveMorphProgressPhaseLabel(
                    isMorphing = true,
                    streamedTokenCount = streamedTokenCount,
                    morphStreamPreview = morphStreamPreview
                ) ?: "Morphing \"$morphPrompt\" locally..."
            } else {
                personaCopy.caption
            }
        }

        val sa = viewportMetrics.safeArea.sanitized()
        val horizontalPad = when (viewportMetrics.viewportClass) {
            ViewportClass.COMPACT, ViewportClass.FLAGSHIP -> 20f
            ViewportClass.FOLDABLE, ViewportClass.TABLET -> 32f
        }

        Box(
            modifier = modifier
                .fillMaxSize()
                .imePadding()
                .windowInsetsPadding(
                    WindowInsets.statusBars
                        .union(WindowInsets.displayCutout)
                        .only(WindowInsetsSides.Top)
                )
                .clipToBounds(),
            contentAlignment = Alignment.TopCenter
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = 720.dp)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(
                        start = (sa.leading + horizontalPad).dp,
                        end = (sa.trailing + horizontalPad).dp,
                        top = 14.dp,
                        bottom = (sa.bottom + 96f).dp
                    ),
                verticalArrangement = Arrangement.spacedBy(16.dp)
            ) {
                // Single calm top privacy indicator + live Phi status (engine details live in Model Manager)
                val liveHeroTxBytes by remember(deviceConditionBridge) {
                    deviceConditionBridge.snapshot
                        .map { it.uidTxBytes }
                        .distinctUntilChanged()
                }.collectAsState(initial = deviceConditionBridge.snapshot.value.uidTxBytes)
                val heroPostLockDelta = if (airGapHardLock && liveHeroTxBytes >= 0L) {
                    client?.postLockUidTxDeltaFor(liveHeroTxBytes) ?: OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                } else {
                    null
                }
                val heroAirGap = resolveHeroAirGapBadge(
                    airGapHardLock = airGapHardLock,
                    cloudBytesSent = ledger.cloudBytesSent,
                    lanBytesSent = ledger.lanBytesSent,
                    uidTxBytes = liveHeroTxBytes,
                    ledgerMeasured = ledgerMeasuredFromCore && client != null &&
                        (!airGapHardLock || ledger.isAuthoritativeMeasuredZeroCloud),
                    postLockUidTxDelta = heroPostLockDelta
                )
                FlowRow(
                    modifier = Modifier
                        .fillMaxWidth()
                        .statusBarsPadding(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    HonestStatusBadge(
                        label = heroAirGap.label,
                        level = heroAirGap.level,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .testTag("hero_air_gap_badge")
                    )
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        val systemDark = isSystemInDarkTheme()
                        AppearanceModeTogglePill(
                            mode = appearanceMode,
                            onCycleMode = {
                                onUserInteracted()
                                updateAppearanceMode(appearanceMode.quickToggle(systemDark))
                            },
                            onResetToSystem = {
                                onUserInteracted()
                                updateAppearanceMode(SubstrateAppearanceMode.SYSTEM)
                            }
                        )
                        PhiStatusPill(
                            mood = phiMood,
                            modifier = Modifier.align(Alignment.CenterVertically)
                        )
                    }
                }

                // Unboxed, breathing Phi centerpiece floating seamlessly over AmbientCurveBackdrop
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 4.dp)
                ) {
                    PhiMascot(
                        mood = phiMood,
                        viseme = phiViseme,
                        size = PhiMascotSize.HERO,
                        isListening = isListening,
                        audioLevel = audioLevel,
                        audioBands = audioBands,
                        streamingTokenCount = if (isMorphing) streamedTokenCount else 0,
                        reduceMotion = calmMode,
                        thermalThrottled = isThermalThrottled,
                        onClick = {
                            onUserInteracted()
                            if (isListening) {
                                voiceGuide.stopListeningAndCommit()
                            } else {
                                requestMicAndStartVoice(seedPrompt = null)
                            }
                        }
                    )

                    Text(
                        text = "Speak to become any app.",
                        style = MaterialTheme.typography.headlineSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )

                    Text(
                        text = phiWhisperText,
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                        maxLines = 2,
                        overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 8.dp)
                            .testTag("phi_persona_caption")
                    )

                    if (isListening) {
                        QuickVoiceMorphChipBar()
                    }
                }

                // Prominent primary Speak CTA with sweeping specular shine + idle stall-guidance cue
                ShiningPrimarySpeakButton(
                    isListening = isListening,
                    isLocalPcmOnly = isLocalPcmOnly,
                    stallStage = stallStage,
                    calmMode = calmMode,
                    accentColor = accentColor,
                    onClick = {
                        onUserInteracted()
                        if (isListening) {
                            voiceGuide.stopListeningAndCommit()
                        } else {
                            requestMicAndStartVoice(seedPrompt = null)
                        }
                    }
                )

                // Direct 1-tap inline Hero composer for silent / commuter typing parity with iOS
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("hero_inline_composer_row"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedTextField(
                        value = typedInstruction,
                        onValueChange = {
                            onUserInteracted()
                            typedInstruction = it
                        },
                        placeholder = { Text("Describe an app or edit…") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                        keyboardActions = KeyboardActions(
                            onSend = {
                                val prompt = typedInstruction.trim()
                                if (prompt.isNotEmpty() && !isMorphing) {
                                    onUserInteracted()
                                    typedInstruction = ""
                                    handleInstruction(prompt)
                                }
                            }
                        ),
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp)
                            .testTag("hero_command_field")
                    )
                    IconButton(
                        onClick = {
                            val prompt = typedInstruction.trim()
                            if (prompt.isNotEmpty() && !isMorphing) {
                                onUserInteracted()
                                typedInstruction = ""
                                handleInstruction(prompt)
                            }
                        },
                        enabled = !isMorphing && typedInstruction.isNotBlank(),
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("hero_morph_submit_btn")
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Filled.Send,
                            contentDescription = "Send hero morph command",
                            tint = accentColor
                        )
                    }
                }

                // Compact equal-weight non-clipping 3-persona selector (zero Sable clipping at 320dp)
                PhiPersonaCaption(
                    selectedPersona = activePersona,
                    copyOutput = personaCopy,
                    onSelectPersona = {
                        onUserInteracted()
                        selectPersona(it)
                    },
                    profiles = personaProfiles,
                    showCaptionCard = false
                )

                // Above-the-fold Forgiving UX Receipt & 1-Tap Undo / Recovery Bar (Google Material 3 + PAIR)
                ForgivingStatusReceiptSection()

                // Wave 18: Crisp >= 48dp M3 touch-target Hardened Control Plane launcher card & quick actions
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
                    border = BorderStroke(1.dp, accentColor.copy(alpha = 0.55f)),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 56.dp)
                        .m3TouchTarget()
                        .testTag("open_hardened_control_plane_btn")
                        .clickable {
                            onUserInteracted()
                            showControlPlaneSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.Tune,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Hardened Control Plane",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                            )
                            Text(
                                text = "Modes · Hardware-Signed Diffs · PDVR Trace · Pinned LAN",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        HonestStatusBadge("P0/P1", HonestStatusLevel.INFO)
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    OutlinedButton(
                        onClick = {
                            onUserInteracted()
                            evaluateLiveModelCompatibility()
                            showHardenedModelsSheet = true
                        },
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("open_hardened_models_quick_btn")
                    ) {
                        Icon(
                            imageVector = Icons.Default.Memory,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(16.dp)
                        )
                        Text(
                            text = " Models & Recipes",
                            style = MaterialTheme.typography.labelLarge,
                            color = SelfwareColors.TextPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                    OutlinedButton(
                        onClick = {
                            onUserInteracted()
                            verifyPrivacyAirlock()
                            showHardenedPrivacySheet = true
                        },
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("open_hardened_privacy_quick_btn")
                    ) {
                        Icon(
                            imageVector = Icons.Default.Lock,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(16.dp)
                        )
                        Text(
                            text = " Privacy & Air-Gap",
                            style = MaterialTheme.typography.labelLarge,
                            color = SelfwareColors.TextPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }

                Text(
                    text = "STARTER APPS",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted
                )

                val chipCols = FullPixelSpatialLayout.resolveBentoColumns(
                    availableWidthDp = viewportMetrics.safeContentWidthDp(),
                    fontScale = LocalDensity.current.fontScale,
                    maxColumns = 2
                )
                VOICE_EXAMPLE_CHIPS.chunked(chipCols).forEach { rowItems ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        rowItems.forEach { example ->
                            Card(
                                colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt.copy(alpha = 0.92f)),
                                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                                shape = RoundedCornerShape(12.dp),
                                modifier = Modifier
                                    .weight(1f)
                                    .heightIn(min = 48.dp)
                                    .clickable {
                                        onUserInteracted()
                                        handleInstruction(example)
                                    }
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                                ) {
                                    Icon(Icons.Default.Mic, contentDescription = null, tint = accentColor, modifier = Modifier.size(16.dp))
                                    Text(
                                        text = "\"$example\"",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = SelfwareColors.TextPrimary,
                                        maxLines = 2,
                                        softWrap = true,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f)
                                    )
                                }
                            }
                        }
                    }
                }

                val stackHomeCardBadges = LocalDensity.current.fontScale >= 1.5f
                val measuredZeroEgressVerified = client != null && isMeasuredZeroCloudEgress(
                    airGapHardLock = airGapHardLock,
                    ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                    ledger = ledger,
                    uidTxBytes = observedOsUidTxBytes,
                    client = client
                )
                val measuredZeroEgressLevel = if (measuredZeroEgressVerified) {
                    HonestStatusLevel.VERIFIED
                } else {
                    HonestStatusLevel.INFO
                }
                val measuredZeroEgressBadgeLabel = if (measuredZeroEgressVerified) {
                    ZERO_BYTES_NBSP
                } else {
                    "UNMEASURED"
                }
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.95f)),
                    border = BorderStroke(1.dp, accentColor.copy(alpha = 0.40f)),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("health_diagnostics_entry_card")
                        .clickable {
                            onUserInteracted()
                            showHealthDiagnosticsSheet = true
                        }
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            Icon(
                                imageVector = Icons.Default.MedicalServices,
                                contentDescription = null,
                                tint = accentColor,
                                modifier = Modifier.size(22.dp)
                            )
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(2.dp)
                            ) {
                                Text(
                                    text = "Private Health & Self-Diagnostics",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextPrimary,
                                    maxLines = if (stackHomeCardBadges) 3 else 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Text(
                                    text = "MedGemma 2 E4B · Local Vault · Burn or Encrypted Timeline",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary,
                                    maxLines = if (stackHomeCardBadges) 3 else 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            if (!stackHomeCardBadges) {
                                HonestStatusBadge(measuredZeroEgressBadgeLabel, measuredZeroEgressLevel)
                            }
                        }
                        if (stackHomeCardBadges) {
                            HonestStatusBadge(measuredZeroEgressBadgeLabel, measuredZeroEgressLevel)
                        }
                    }
                }

                // Encrypted Virtual Workspaces & Lightweight SCM entry card (zero banned chrome labels)
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("workspace_scm_entry_card")
                        .clickable(onClick = onOpenWorkspaceScm)
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            Icon(
                                imageVector = Icons.Default.Folder,
                                contentDescription = null,
                                tint = accentColor,
                                modifier = Modifier.size(22.dp)
                            )
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(2.dp)
                            ) {
                                Text(
                                    text = "Encrypted Workspaces & SCM",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextPrimary,
                                    maxLines = if (stackHomeCardBadges) 3 else 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Text(
                                    text = "AES-256-GCM Virtual Filesystem · Commits · Branches · Rollback",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary,
                                    maxLines = if (stackHomeCardBadges) 3 else 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            if (!stackHomeCardBadges) {
                                HonestStatusBadge(measuredZeroEgressBadgeLabel, measuredZeroEgressLevel)
                            }
                        }
                        if (stackHomeCardBadges) {
                            HonestStatusBadge(measuredZeroEgressBadgeLabel, measuredZeroEgressLevel)
                        }
                    }
                }

                // Multi-Sensor Invisible Forces & Smart/Forgiving Coach entry card
                InvisibleForcesAndCoachLauncherCard(
                    accentColor = accentColor,
                    onClick = {
                        onUserInteracted()
                        onOpenInvisibleForces()
                    }
                )

                // Self-Singularity & Privacy Progression entry card
                SingularityJourneyLauncherCard(
                    accentColor = accentColor,
                    onClick = {
                        onUserInteracted()
                        showSingularityJourneySheet = true
                    }
                )

                // 10-Axis Model Doctor & Safety Passports entry card
                SovereignModelHealthLauncherCard(
                    accentColor = accentColor,
                    onClick = {
                        onUserInteracted()
                        showModelHealthSheet = true
                    }
                )

                // Wave 6A: Zero-Config Endpoint & Local-Stack Enablement entry card
                EndpointEnablementLauncherCard(
                    accentColor = accentColor,
                    hasMeasuredZeroEgressReceipt = measuredZeroEgressVerified,
                    onClick = {
                        onUserInteracted()
                        showEndpointEnablementSheet = true
                    }
                )

                // Wave 6B: Kaleido Color E-Ink Day & Nocturne Intaglio Night entry card
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(2.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("kaleido_day_night_entry_card")
                        .clickable {
                            onUserInteracted()
                            initialKaleidoMode = if (SelfwareColors.IsDark) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY
                            showKaleidoDayNightSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.Shield,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Kaleido Day & Nocturne Night Folios",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "Sharp 0-2px Color E-Ink · 17.1:1 Day / 14.1:1 Night WCAG AAA",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        if (!stackHomeCardBadges) {
                            HonestStatusBadge("AAA E-INK", HonestStatusLevel.INFO)
                        }
                    }
                }

                // Wave 6C: Nano Banana 3 Flashy Horological Kinetic Wait-Screen Studio entry card
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(2.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("nano_banana_wait_entry_card")
                        .clickable {
                            onUserInteracted()
                            initialNanoBananaScene = if (SelfwareColors.IsDark) NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT else NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
                            showNanoBananaWaitSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.GraphicEq,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Nano Banana Kinetic Wait-Screens",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "Fox Wax-Press · Nocturne Astrolabe · Tensor Prism Chronograph",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        if (!stackHomeCardBadges) {
                            HonestStatusBadge("120 HZ", HonestStatusLevel.INFO)
                        }
                    }
                }

                // Wave 7A: Famous Swipe-to-Avoid Arcade & 1-Gesture Productivity Studio entry card
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(2.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("swipe_arcade_entry_card")
                        .clickable {
                            onUserInteracted()
                            initialSwipeArcadeMode = if (SelfwareColors.IsDark) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY
                            showSwipeArcadeSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.GraphicEq,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Swipe-Arcade & 1-Gesture Productivity",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "Fox Lane Dodge · Vellum 2048 · Inbox Zero 4-Way Triage · FSRS",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        if (!stackHomeCardBadges) {
                            HonestStatusBadge("8 APPS", HonestStatusLevel.INFO)
                        }
                    }
                }

                // Wave 7B: Top-Charts Widgets, Micro-Productivity & Innovative-UI Studio entry card
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(2.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("top_charts_widgets_entry_card")
                        .clickable {
                            onUserInteracted()
                            initialTopChartsMode = if (SelfwareColors.IsDark) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY
                            showTopChartsSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.Shield,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Top-Charts Widgets & Micro-Productivity",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "Widgy Bento · Drafts 0ms · Mononote · Things 3 + · One Sec · PQ PDF",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        if (!stackHomeCardBadges) {
                            HonestStatusBadge("16 APPS", HonestStatusLevel.INFO)
                        }
                    }
                }

                // Wave 8: Sovereign Phi Policy Meta-Agent & Lean #35 Simplex Governor HUD entry card
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(2.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("phi_meta_agent_entry_card")
                        .clickable {
                            onUserInteracted()
                            initialPhiMetaMode = if (SelfwareColors.IsDark) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY
                            showPhiMetaAgentSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.Shield,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Phi Policy Meta-Agent & Simplex Shield",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "0-Token VoC · 18-LoRA Subspace · Portfolio Hibernate · <16KiB Bandit",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        if (!stackHomeCardBadges) {
                            HonestStatusBadge("LEAN #35", HonestStatusLevel.INFO)
                        }
                    }
                }

                // Wave 16: Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio entry card
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(2.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag(SovereignLanMeshConstants.OPEN_SOVEREIGN_LAN_MESH_STUDIO)
                        .clickable {
                            onUserInteracted()
                            initialSovereignLanMeshMode = if (SelfwareColors.IsDark) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY
                            showSovereignLanMeshSheet = true
                        }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.Shield,
                            contentDescription = null,
                            tint = accentColor,
                            modifier = Modifier.size(22.dp)
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Sovereign LAN P2P Mesh & Cross-Device Studio",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "ML-KEM-768 SAS · Airlock Drop · Duo CRDT · <150ms Silicon Booster",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        if (!stackHomeCardBadges) {
                            HonestStatusBadge(
                                if (measuredZeroEgressVerified) "MEASURED 0 B WAN" else "WAN UNMEASURED",
                                measuredZeroEgressLevel
                            )
                        }
                    }
                }

                // Wave 17: Composable Component Studio (16 Modules across Workflows, Reminders, Productivity, General Charts)
                ComposableComponentLauncherCard(
                    accentColor = accentColor,
                    containerColor = SelfwareColors.Panel,
                    borderColor = SelfwareColors.Hairline,
                    titleColor = SelfwareColors.TextPrimary,
                    subtitleColor = SelfwareColors.TextSecondary,
                    stackBadgeVertically = stackHomeCardBadges,
                    onClick = {
                        onUserInteracted()
                        initialComposableStudioMode = if (SelfwareColors.IsDark) KaleidoEditionMode.NOCTURNE_NIGHT else KaleidoEditionMode.ARCHIVAL_DAY
                        showComposableStudioSheet = true
                    }
                )

                // 1-Tap Unified Studio Navigation Cards (all 4 newest studios wired into main shell)
                UnifiedStudioSwitcherSection(
                    availableWidthDp = viewportMetrics.safeContentWidthDp(),
                    accentColor = accentColor,
                    onSelectStudio = onOpenStudioRoute
                )

                // Sovereign Medical Mini-App Templates Section (all 6 templates + >= 8 GB MedGemma vs 4 GB fallback routing)
                if (medicalTemplates.isNotEmpty()) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("medical_templates_section"),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        val medgemmaSupported = clinicalModelRouting?.medgemmaE4bSupported == true
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Text(
                                text = "SOVEREIGN MEDICAL MINI-APP TEMPLATES",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextMuted,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                            HonestStatusBadge(
                                label = if (medgemmaSupported) "MEDGEMMA 2 E4B (8 GB+)" else "4 GB TIER FALLBACK",
                                level = if (medgemmaSupported) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                                modifier = Modifier
                                    .align(Alignment.CenterVertically)
                                    .testTag("medical_routing_tier_badge")
                            )
                        }
                        Text(
                            text = medicalTemplates.firstOrNull()?.haiDefDisclaimer?.takeIf { it.isNotBlank() }
                                ?: "HAI-DEF Educational Notice: Strictly educational & clinician-discussion prep; no prescribing or diagnosing.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                        medicalTemplates.forEach { tpl ->
                            Card(
                                colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                                shape = RoundedCornerShape(12.dp),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("medical_template_${tpl.templateId}")
                                    .clickable { handleInstruction(tpl.launchPrompt) }
                            ) {
                                Column(
                                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    FlowRow(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        verticalArrangement = Arrangement.spacedBy(4.dp)
                                    ) {
                                        Text(
                                            text = tpl.title,
                                            style = MaterialTheme.typography.titleSmall,
                                            fontWeight = FontWeight.SemiBold,
                                            color = SelfwareColors.TextPrimary,
                                            modifier = Modifier.align(Alignment.CenterVertically)
                                        )
                                        if (tpl.layoutLock) {
                                            HonestStatusBadge("LAYOUT-LOCK", HonestStatusLevel.INFO)
                                        }
                                        if (tpl.ephemeralBurnSupported) {
                                            HonestStatusBadge("BURNABLE", HonestStatusLevel.PARTIAL)
                                        }
                                        if (tpl.appId == "elder_eob_scam_shield") {
                                            HonestStatusBadge("HAL FIREWALL", HonestStatusLevel.INFO)
                                        }
                                    }
                                    Text(
                                        text = tpl.description,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = SelfwareColors.TextSecondary
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun ForgivingStatusReceiptSection(modifier: Modifier = Modifier) {
        val forgivingBanner = ForgivingUxFeedbackTranslator.translate(
            rawMessage = statusMessage,
            isError = lastOperationFailed,
            isCancelled = lastOperationCancelled,
            lastToolName = lastExecutedToolName,
            canUndo = lastOperationSucceeded && activeApp?.canRollback == true,
            hasLastPrompt = !lastVoiceTranscript.isNullOrBlank(),
            cloudEgressBytes = lastExecutedCloudEgressBytes
        )
        forgivingBanner?.let { banner ->
            ForgivingActionReceiptBar(
                model = banner,
                modifier = modifier,
                onAction = { action ->
                    when (action) {
                        ForgivingRecoveryAction.UNDO_LAST_CHANGE -> {
                            activeApp?.takeIf { it.canRollback }?.let { rollbackApp(it.appId) }
                        }
                        ForgivingRecoveryAction.SWITCH_TO_ASK_FIRST_AND_RETRY -> {
                            selectedExecutionMode = ExecutionMode.ASK_FIRST
                            lastOperationFailed = false
                            statusMessage = null
                            lastVoiceTranscript?.takeIf { it.isNotBlank() }?.let {
                                handleInstruction(it)
                            }
                        }
                        ForgivingRecoveryAction.EDIT_LAST_PROMPT -> {
                            lastVoiceTranscript?.takeIf { it.isNotBlank() }?.let {
                                typedInstruction = it
                            }
                            requestOpenMorphTypeSheet = true
                        }
                        ForgivingRecoveryAction.RETRY_LAST_PROMPT -> {
                            lastVoiceTranscript?.takeIf { it.isNotBlank() }?.let {
                                handleInstruction(it)
                            }
                        }
                        ForgivingRecoveryAction.OPEN_RECOVERY -> {
                            showControlPlaneSheet = true
                        }
                        ForgivingRecoveryAction.OPEN_MODELS -> {
                            showHardenedModelsSheet = true
                        }
                        ForgivingRecoveryAction.NONE -> {}
                    }
                },
                onDismiss = {
                    statusMessage = null
                    lastOperationFailed = false
                    lastOperationCancelled = false
                }
            )
        }
    }

    @OptIn(ExperimentalLayoutApi::class)
    @Composable
    private fun VoiceStateBanner(
        voiceState: VoiceGuideState,
        captureMode: VoiceCaptureMode,
        accentColor: Color,
        audioBands: List<Float>,
        isLocalPcmOnly: Boolean,
        localPcmStatusHint: String?,
        calmMode: Boolean
    ) {
        val bannerAccentInk = accessibleAccentInk(
            accent = accentColor,
            background = SelfwareColors.PanelAlt,
            isDark = SelfwareColors.IsDark
        )
        when (voiceState) {
            VoiceGuideState.Idle -> {
                val liveMorphLabel = resolveMorphProgressPhaseLabel(
                    isMorphing = isMorphing,
                    streamedTokenCount = streamedTokenCount,
                    morphStreamPreview = morphStreamPreview
                )
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    if (liveMorphLabel != null) {
                        Text(
                            text = liveMorphLabel,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 11.sp,
                            color = bannerAccentInk,
                            modifier = Modifier.testTag("morph_sheet_phase_label")
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                            modifier = Modifier.weight(1f)
                        ) {
                            val timingSuffix = lastTimingsMs["total_ms"]?.let {
                                String.format(Locale.US, " · %.0fms", it)
                            }.orEmpty()
                            Text(
                                text = "On-Device · ${thermalLevel.label}$timingSuffix",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextMuted,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                            if (lastReusedPrefixTokens > 0) {
                                KvReusePulseBadge(
                                    reusedPrefixTokens = lastReusedPrefixTokens,
                                    pulseActive = kvReusePulseActive
                                )
                            }
                        }
                        TextButton(
                            onClick = {
                                val next = if (captureMode == VoiceCaptureMode.PUSH_TO_TALK) {
                                    VoiceCaptureMode.HANDS_FREE
                                } else {
                                    VoiceCaptureMode.PUSH_TO_TALK
                                }
                                voiceGuide.setCaptureMode(next)
                            }
                        ) {
                            Text(captureMode.label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = bannerAccentInk)
                        }
                    }
                }
            }
            is VoiceGuideState.Listening -> Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth()
            ) {
                MiniSpectrumBarStrip(bands = audioBands, calmMode = calmMode)
                Text(
                    text = if (isLocalPcmOnly) {
                        localPcmStatusHint ?: VoiceGuideManager.DEFAULT_LOCAL_PCM_HINT
                    } else {
                        voiceState.partialTranscript.ifEmpty { "Listening strictly on-device..." }
                    },
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = if (isLocalPcmOnly) HonestStatusLevel.PARTIAL.textColor() else bannerAccentInk,
                    modifier = Modifier.weight(1f)
                )
            }
            is VoiceGuideState.RoutingIntent -> Text(
                text = "Routing locally (FunctionGemma 270M): \"${voiceState.transcript}\"",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = HonestStatusLevel.INFO.textColor()
            )
            is VoiceGuideState.BuildingMicroApp -> {
                val liveTokens = voiceState.streamedTokens.ifEmpty { morphStreamPreview }
                val phaseLabel = resolveMorphProgressPhaseLabel(
                    isMorphing = true,
                    streamedTokenCount = streamedTokenCount,
                    morphStreamPreview = liveTokens
                ) ?: MORPH_PHASE_PREFILL_LABEL
                val bannerText = if (liveTokens.isNotEmpty()) {
                    "$phaseLabel ${liveTokens.takeLast(64)}"
                } else {
                    phaseLabel
                }
                Text(
                    text = bannerText,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    color = accessibleAccentInk(
                        accent = SelfwareColors.Accent,
                        background = SelfwareColors.PanelAlt,
                        isDark = SelfwareColors.IsDark
                    ),
                    modifier = Modifier.testTag("morph_sheet_phase_label")
                )
            }
            is VoiceGuideState.Speaking -> Text(
                text = "Speaking offline: ${voiceState.reply}",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = HonestStatusLevel.VERIFIED.textColor()
            )
            is VoiceGuideState.UnavailableOnDevice -> Text(
                text = voiceState.reason,
                style = MaterialTheme.typography.bodySmall,
                color = HonestStatusLevel.BLOCKED.textColor()
            )
            is VoiceGuideState.Error -> Text(
                text = voiceState.message,
                style = MaterialTheme.typography.bodySmall,
                color = HonestStatusLevel.BLOCKED.textColor()
            )
        }
    }

    private fun selectPersona(personaId: PersonaId) {
        activePersona = personaId
        val activeClient = client ?: return
        lifecycleScope.launch(Dispatchers.IO) {
            runCatching { activeClient.setPersona(personaId) }
        }
    }

    private fun bumpOpGeneration(): Long {
        val clientObserved = client?.lastObservedOpGeneration ?: 1L
        val next = opGenerationCounter.updateAndGet { prev -> maxOf(prev + 1L, clientObserved) }
        currentOpGeneration = next
        return next
    }

    private fun syncAndBumpOpGeneration(activeClient: SelfwareSubstrateClient? = client): Long {
        val clientObserved = activeClient?.lastObservedOpGeneration ?: 1L
        val next = opGenerationCounter.updateAndGet { prev -> maxOf(prev + 1L, clientObserved) }
        currentOpGeneration = next
        return next
    }

    private fun selectApp(bundle: MicroAppBundle, bumpGeneration: Boolean = true) {
        if (bumpGeneration && (activeApp?.appId != bundle.appId || activeApp?.version != bundle.version)) {
            bumpOpGeneration()
        }
        activeApp = bundle
        val rendered = bundle.renderedState
        activeRenderedState = rendered
        activeAppState = if (rendered != null) {
            bundle.state + rendered.stringStateValues
        } else {
            bundle.state
        }
        refreshJepaSuggestions()
    }

    private fun refreshJepaSuggestions(transcriptHint: String = "") {
        val currentBundle = activeApp
        val activeClient = client
        if (activeClient != null && currentBundle?.appId != SEED_27_WIDGETS_APP_ID) {
            lifecycleScope.launch(Dispatchers.IO) {
                val nextReport = runCatching {
                    activeClient.jepaSuggestNextSteps(
                        transcript = transcriptHint,
                        activeAppId = currentBundle?.appId,
                        topK = 4
                    )
                }.getOrElse {
                    SelfwareCoreJni.jepaSuggestNextStepsFallback(
                        transcript = transcriptHint,
                        activeBundle = currentBundle,
                        topK = 4
                    )
                }
                withContext(Dispatchers.Main) {
                    jepaReport = nextReport
                }
            }
        } else {
            jepaReport = SelfwareCoreJni.jepaSuggestNextStepsFallback(
                transcript = transcriptHint,
                activeBundle = currentBundle,
                topK = 4
            )
        }
    }

    private fun handleInboundShareIntent(intent: Intent?) {
        if (intent == null || intent.action != Intent.ACTION_SEND) return
        val report = sanitizeInboundSendPayload(
            action = intent.action,
            mimeType = intent.type,
            sharedText = intent.getStringExtra(Intent.EXTRA_TEXT),
            sharedSubject = intent.getStringExtra(Intent.EXTRA_SUBJECT)
        ) ?: return
        if (report.blocked) {
            lastOperationFailed = true
            lastOperationSucceeded = false
            statusMessage = "Share Airlock blocked inbound payload containing secrets or private keys."
        } else {
            typedInstruction = report.sanitizedText
            lastOperationFailed = false
            statusMessage = if (report.modified) {
                "Share Airlock scrubbed inbound text (${report.urlTrackersStripped} trackers, ${report.piiRedacted} PII, ${report.exifTagsStripped} GPS/EXIF)."
            } else {
                "Share Airlock verified clean inbound text (0 B egress)."
            }
        }
    }

    private fun createAndroidBiometricHardwareProvider(): MeshBiometricHardwareProvider =
        object : MeshBiometricHardwareProvider {
            override suspend fun enrollOrLoadHardwareBiometricKey(
                deviceId: String,
                attestationChallenge: ByteArray
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial = withContext(Dispatchers.IO) {
                keystoreManager.loadOrCreateMeshBiometricKey(
                    challengeContext = String(attestationChallenge, StandardCharsets.UTF_8),
                    requireHardwareProvenance = true,
                    vaultDir = vaultDir
                )
            }

            override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                deviceId: String,
                challengeNonceHex: String
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                keystoreManager.enrollHardwareAttestedMeshBiometricKey(
                    deviceId = deviceId,
                    challengeNonceHex = challengeNonceHex,
                    activity = this@MainActivity,
                    targetClient = this@MainActivity.client,
                    vaultDir = vaultDir
                )

            override suspend fun signApprovalAssertion(
                transcriptUtf8: String,
                approvalId: String,
                toolName: String,
                decision: String
            ): HardwareBiometricSignedAssertion? {
                val (sigDerHex, material) = keystoreManager.authenticateAndSignBiometricAssertion(
                    activity = this@MainActivity,
                    approvalSummary = "$toolName (${decision.uppercase(Locale.US)} · $approvalId)",
                    assertionTranscript = transcriptUtf8,
                    targetClient = this@MainActivity.client,
                    vaultDir = vaultDir
                )
                return HardwareBiometricSignedAssertion(
                    provenance = material.provenance,
                    biometricModality = material.biometricModality,
                    p256PublicKeyX963Hex = material.publicKeySec1UncompressedHex,
                    p256PublicKeyDerHex = material.publicKeySpkiDerHex,
                    signatureDerHex = sigDerHex,
                    attestationChainDerBase64 = material.attestationChainDerBase64
                )
            }
        }

    private fun requestMicAndStartVoice(seedPrompt: String?) {
        val granted = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (granted) {
            voiceGuide.startListening(seedPrompt = seedPrompt)
        } else {
            pendingVoiceSeedPrompt = seedPrompt
            audioPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    private fun toggleOfflineVoiceDictation() {
        if (offlineDictationActive) {
            offlineSpeechRecognizer.stopListening()
            offlineDictationActive = false
            return
        }
        val granted = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (granted) {
            startOfflineVoiceDictation()
        } else {
            pendingOfflineDictationAfterPermission = true
            audioPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    private fun startOfflineVoiceDictation() {
        val started = offlineSpeechRecognizer.startListening()
        if (!started) {
            offlineDictationActive = false
            val blocked = (offlineSpeechRecognizer.state.value as? OfflineSpeechState.BlockedOfflineUnavailable)?.reason
                ?: AndroidOfflineSpeechRecognizer.OFFLINE_SPEECH_UNAVAILABLE_MESSAGE
            offlineDictationStatus = blocked
            statusMessage = blocked
        }
    }

    internal fun attachLocalVisionBitmap(
        bitmap: Bitmap,
        captureKind: String = "screenshot_ui",
        extractedOcrText: String? = null
    ): LocalVisionFastOcrReport {
        isVisionOrSensorCapturing = true
        activeWaitingDetail = "Running local Android Vision OCR ($captureKind, 0 B cloud)..."
        try {
            val ocrBridge = AndroidOnDeviceTextRecognizerBridge(
                rootViewProvider = {
                    if (captureKind.equals("screenshot_ui", ignoreCase = true)) {
                        window?.decorView?.rootView
                    } else {
                        null
                    }
                }
            )
            val report = AndroidLocalVisionFastOcr.analyzeBitmap(
                bitmap = bitmap,
                captureKind = captureKind,
                extractedOcrText = extractedOcrText,
                textRecognizer = ocrBridge
            )
            lastVisionAnalysis = report
            pendingVisionDigest = report.digest
            statusMessage = AndroidLocalVisionFastOcr.formatVisionAttachmentStatusMessage(report)
            return report
        } finally {
            isVisionOrSensorCapturing = false
            activeWaitingDetail = null
        }
    }

    internal fun attachLocalVisionDigest(digest: VisionContextDigest?) {
        pendingVisionDigest = digest
        if (digest == null) {
            lastVisionAnalysis = null
        }
    }

    private fun captureLocalScreenVisionDigest() {
        val rootView = window?.decorView?.rootView ?: return
        val w = rootView.width
        val h = rootView.height
        if (w <= 0 || h <= 0) {
            statusMessage = "Local Vision OCR skipped: window surface not yet laid out (0 B cloud)."
            return
        }
        var bitmap: Bitmap? = null
        try {
            val scale = minOf(1f, 360f / maxOf(w, h).toFloat())
            val bw = (w * scale).toInt().coerceAtLeast(1)
            val bh = (h * scale).toInt().coerceAtLeast(1)
            bitmap = Bitmap.createBitmap(bw, bh, Bitmap.Config.ARGB_8888)
            val canvas = AndroidCanvas(bitmap)
            canvas.scale(scale, scale)
            rootView.draw(canvas)
            attachLocalVisionBitmap(bitmap = bitmap, captureKind = "screenshot_ui")
        } catch (err: Throwable) {
            statusMessage = "Local Vision OCR capture unavailable: ${err.message ?: err.javaClass.simpleName} (0 B cloud)."
        } finally {
            bitmap?.recycle()
        }
    }

    private suspend fun ensureClientForModeLocked(
        mode: PrivacyMode,
        forceAirGapLocked: Boolean = (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
    ): SelfwareSubstrateClient {
        val current = client
        if (current != null && current.privacyMode == mode && airGapHardLock == forceAirGapLocked) {
            return current
        }
        if (forceAirGapLocked) {
            AirGapTransferPolicyController.global.setAirGapMode(
                hardLock = true,
                allowDownloadsOrLan = false
            )
            AirGapNetworkController.shared.engageHardLock()
            deviceMeshClient?.clearPairedSession()
            withContext(Dispatchers.Main) {
                pairedLanEndpoint = null
                livePendingApprovals = emptyList()
            }
        } else {
            AirGapTransferPolicyController.global.setAirGapMode(
                hardLock = false,
                allowDownloadsOrLan = true
            )
            AirGapNetworkController.shared.setHardLocked(false)
        }

        val oldClient = client
        withContext(Dispatchers.Main) {
            client = null
        }
        deviceMeshClient = null
        AirGapNetworkController.shared.bindCoreBridge(null)
        oldClient?.cancelOperation(0L)
        oldClient?.close()

        val nextClient = SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreManager = keystoreManager,
            privacyMode = mode,
            maxContext = 4096,
            kvPrecision = KvPrecision.ROTATED_Q4_0
        )
        nextClient.biometricIntentSigner = AndroidKeystoreBiometricIntentSigner(
            activityProvider = { this@MainActivity },
            context = applicationContext,
            clientProvider = { this@MainActivity.client ?: nextClient },
            deviceId = resolveStableDeviceSlug()
        )
        AirGapNetworkController.shared.bindCoreBridge(nextClient)
        val nextMeshClient = DeviceMeshHubClient(
            coreBridge = nextClient,
            networkController = AirGapNetworkController.shared,
            biometricProvider = createAndroidBiometricHardwareProvider()
        ).also { it.allowTailnet = sovereignTailnetOptIn }
        val personas = runCatching { nextClient.listPersonas() }.getOrDefault(SelfwarePersonaFallback.profiles)
        runCatching { nextClient.setPersona(activePersona) }
        if (forceAirGapLocked) {
            runCatching { nextClient.engageAirGapHardLockBaseline() }.onFailure { err ->
                WitnessDiagnosticLogger.recordDowngrade(
                    "MainActivity.ensureClientForModeLocked.engageBaseline",
                    err
                )
            }
        }
        val sampledUidTx = runCatching { nextClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes }
            .getOrElse { err ->
                WitnessDiagnosticLogger.recordDowngrade(
                    "MainActivity.ensureClientForModeLocked.inspectUidTrafficStats",
                    err
                )
                OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
            }
        val initialLedger = runCatching {
            nextClient.recordOsTrafficStatsWitness(airGapHardLock = forceAirGapLocked)
        }.getOrElse { err ->
            WitnessDiagnosticLogger.recordDowngrade(
                "MainActivity.ensureClientForModeLocked.recordWitness",
                err
            )
            runCatching { nextClient.privacyLedger() }.onFailure { fallbackErr ->
                WitnessDiagnosticLogger.recordDowngrade(
                    "MainActivity.ensureClientForModeLocked.privacyLedgerFallback",
                    fallbackErr
                )
            }.getOrNull()
        }
        deviceMeshClient = nextMeshClient
        withContext(Dispatchers.Main) {
            client = nextClient
            bumpOpGeneration()
            airGapHardLock = forceAirGapLocked
            sovereignLanPairingEnabled = !forceAirGapLocked && (mode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
            keystoreSecurityLevel = nextClient.keystoreSecurityLevel
            strongBoxBacked = nextClient.strongBoxBacked
            personaProfiles = personas
            observedOsUidTxBytes = sampledUidTx
            if (initialLedger != null) {
                ledger = initialLedger
                ledgerMeasuredFromCore = true
            }
            statusMessage = null
            clientInitError = null
            lastOperationFailed = false
        }
        return nextClient
    }

    private fun captureCommittedPrivacyPairingState(): PrivacyPairingCommittedState =
        PrivacyPairingCommittedState(
            privacyMode = client?.privacyMode
                ?: if (!airGapHardLock && sovereignLanPairingEnabled) {
                    PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                } else {
                    PrivacyMode.SOVEREIGN_DEVICE_ONLY
                },
            airGapHardLock = airGapHardLock,
            sovereignLanPairingEnabled = sovereignLanPairingEnabled,
            pairedLanEndpoint = pairedLanEndpoint,
            livePendingApprovals = livePendingApprovals
        )

    private suspend fun rollbackPrivacyPairingRuntimeToLocked(snapshot: PrivacyPairingCommittedState) {
        if (snapshot.airGapHardLock) {
            AirGapTransferPolicyController.global.setAirGapMode(
                hardLock = true,
                allowDownloadsOrLan = false
            )
            AirGapNetworkController.shared.engageHardLock()
            deviceMeshClient?.clearPairedSession()
        } else {
            AirGapTransferPolicyController.global.setAirGapMode(
                hardLock = false,
                allowDownloadsOrLan = true
            )
            AirGapNetworkController.shared.setHardLocked(false)
        }
        runCatching {
            ensureClientForModeLocked(
                mode = snapshot.privacyMode,
                forceAirGapLocked = snapshot.airGapHardLock
            )
        }
    }

    private fun handleUiPrivacyModeChanged(nextMode: PrivacyMode) {
        val forceLocked = when {
            nextMode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING -> false
            airGapHardLock && !AirGapTransferPolicyController.global.isHardLocked -> false
            else -> true
        }
        val effectiveMode = if (forceLocked) PrivacyMode.SOVEREIGN_DEVICE_ONLY else nextMode
        val snapshot = captureCommittedPrivacyPairingState()
        val targetState = PrivacyPairingCommittedState(
            privacyMode = effectiveMode,
            airGapHardLock = forceLocked,
            sovereignLanPairingEnabled = !forceLocked && (effectiveMode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING),
            pairedLanEndpoint = if (forceLocked) null else snapshot.pairedLanEndpoint,
            livePendingApprovals = if (forceLocked) emptyList() else snapshot.livePendingApprovals
        )
        lifecycleScope.launch(Dispatchers.IO) {
            clientInitMutex.withLock {
                val txResult = executeTransactionalPrivacyOrPairingTransition(
                    snapshot = snapshot,
                    applyAttempt = {
                        ensureClientForModeLocked(effectiveMode, forceAirGapLocked = forceLocked)
                        targetState to Unit
                    },
                    rollbackToSnapshot = { prior ->
                        rollbackPrivacyPairingRuntimeToLocked(prior)
                    },
                    commitUiState = { state ->
                        withContext(Dispatchers.Main) {
                            airGapHardLock = state.airGapHardLock
                            sovereignLanPairingEnabled = state.sovereignLanPairingEnabled
                            pairedLanEndpoint = state.pairedLanEndpoint
                            livePendingApprovals = state.livePendingApprovals
                        }
                    }
                )
                txResult.onSuccess {
                    refreshFromCore()
                    loadLocalModels()
                }.onFailure { err ->
                    withContext(Dispatchers.Main) {
                        lastOperationFailed = true
                        clientInitError = err.message ?: err.javaClass.simpleName
                        statusMessage = resolveSubstrateUnavailableMessage(
                            jniLoaded = SelfwareCoreJni.isLoaded,
                            jniLoadError = SelfwareCoreJni.loadError,
                            clientInitError = clientInitError
                        )
                    }
                }
            }
        }
    }

    private fun initializeClient(
        mode: PrivacyMode,
        forceAirGapLocked: Boolean = (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
    ) {
        airGapHardLock = forceAirGapLocked
        sovereignLanPairingEnabled = !forceAirGapLocked && (mode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
        AirGapTransferPolicyController.global.setAirGapMode(
            hardLock = forceAirGapLocked,
            allowDownloadsOrLan = !forceAirGapLocked
        )
        AirGapNetworkController.shared.setHardLocked(forceAirGapLocked)
        if (forceAirGapLocked) {
            deviceMeshClient?.clearPairedSession()
            pairedLanEndpoint = null
            livePendingApprovals = emptyList()
        }
        val oldClient = client
        client = null
        deviceMeshClient = null
        AirGapNetworkController.shared.bindCoreBridge(null)
        oldClient?.cancelOperation(0L)
        oldClient?.close()
        try {
            val probedLevel = runCatching {
                keystoreManager.probeExistingVaultKeySecurityLevel()
            }.getOrDefault(StrongBoxKeystoreManager.KeystoreSecurityLevel.UNMEASURED)
            keystoreSecurityLevel = probedLevel
            val nextClient = SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = mode,
                maxContext = 4096,
                kvPrecision = KvPrecision.ROTATED_Q4_0
            )
            nextClient.biometricIntentSigner = AndroidKeystoreBiometricIntentSigner(
                activityProvider = { this@MainActivity },
                context = applicationContext,
                clientProvider = { this@MainActivity.client ?: nextClient },
                deviceId = resolveStableDeviceSlug()
            )
            AirGapNetworkController.shared.bindCoreBridge(nextClient)
            deviceMeshClient = DeviceMeshHubClient(
                coreBridge = nextClient,
                networkController = AirGapNetworkController.shared,
                biometricProvider = createAndroidBiometricHardwareProvider()
            ).also { it.allowTailnet = sovereignTailnetOptIn }
            keystoreSecurityLevel = nextClient.keystoreSecurityLevel
            strongBoxBacked = nextClient.strongBoxBacked
            client = nextClient
            bumpOpGeneration()
            personaProfiles = runCatching { nextClient.listPersonas() }.getOrDefault(SelfwarePersonaFallback.profiles)
            runCatching { nextClient.setPersona(activePersona) }
            if (!SelfwareCoreJni.isWitnessRunningOnMainUiThread()) {
                if (forceAirGapLocked) {
                    runCatching { nextClient.engageAirGapHardLockBaseline() }.onFailure { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.initCoreBridge.engageBaseline",
                            err
                        )
                    }
                }
                observedOsUidTxBytes = runCatching { nextClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes }
                    .getOrElse { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.initCoreBridge.inspectUidTrafficStats",
                            err
                        )
                        OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                    }
                runCatching {
                    nextClient.recordOsTrafficStatsWitness(airGapHardLock = forceAirGapLocked)
                }.onFailure { err ->
                    WitnessDiagnosticLogger.recordDowngrade(
                        "MainActivity.initCoreBridge.recordWitness",
                        err
                    )
                }.recoverCatching {
                    nextClient.privacyLedger()
                }.onFailure { fallbackErr ->
                    WitnessDiagnosticLogger.recordDowngrade(
                        "MainActivity.initCoreBridge.privacyLedgerFallback",
                        fallbackErr
                    )
                }.getOrNull()?.let { initialLedger ->
                    ledger = initialLedger
                    ledgerMeasuredFromCore = true
                }
            } else {
                lifecycleScope.launch(Dispatchers.IO) {
                    if (forceAirGapLocked) {
                        runCatching { nextClient.engageAirGapHardLockBaseline() }.onFailure { err ->
                            WitnessDiagnosticLogger.recordDowngrade(
                                "MainActivity.initCoreBridgeAsync.engageBaseline",
                                err
                            )
                        }
                    }
                    val sampledTx = runCatching { nextClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes }
                        .getOrElse { err ->
                            WitnessDiagnosticLogger.recordDowngrade(
                                "MainActivity.initCoreBridgeAsync.inspectUidTrafficStats",
                                err
                            )
                            OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                        }
                    val witnessed = runCatching {
                        nextClient.recordOsTrafficStatsWitness(airGapHardLock = forceAirGapLocked)
                    }.onFailure { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.initCoreBridgeAsync.recordWitness",
                            err
                        )
                    }.recoverCatching {
                        nextClient.privacyLedger()
                    }.onFailure { fallbackErr ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.initCoreBridgeAsync.privacyLedgerFallback",
                            fallbackErr
                        )
                    }.getOrNull()
                    withContext(Dispatchers.Main) {
                        if (client === nextClient) {
                            observedOsUidTxBytes = sampledTx
                            if (witnessed != null) {
                                ledger = witnessed
                                ledgerMeasuredFromCore = true
                            }
                        }
                    }
                }
            }
            statusMessage = null
            clientInitError = null
            lastOperationFailed = false
            refreshFromCore()
            loadLocalModels()
        } catch (err: Exception) {
            lastOperationFailed = true
            clientInitError = err.message ?: err.javaClass.simpleName
            statusMessage = resolveSubstrateUnavailableMessage(
                jniLoaded = SelfwareCoreJni.isLoaded,
                jniLoadError = SelfwareCoreJni.loadError,
                clientInitError = clientInitError
            )
        }
    }

    private suspend fun pairDesktopOverLanSuspend(uri: String): Result<String> = withContext(Dispatchers.IO) {
        val deviceSlug = resolveStableDeviceSlug()
        val tailnetOptIn = withContext(Dispatchers.Main) { sovereignTailnetOptIn }
        // Validate QR-pinned pairing URI (`pk=<64-hex>`) + Strict-LAN Tailnet opt-in gate BEFORE unlocking network window or mutating core mode (`P1 #5` & `P1 #8`).
        val qrCheck = runCatching {
            DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = uri,
                deviceId = deviceSlug,
                allowTailnet = tailnetOptIn
            )
        }
        if (qrCheck.isFailure) {
            return@withContext Result.failure(
                qrCheck.exceptionOrNull() ?: IllegalStateException("Invalid QR-pinned pairing URI")
            )
        }

        val snapshot = withContext(Dispatchers.Main) { captureCommittedPrivacyPairingState() }
        executeTransactionalPrivacyOrPairingTransition(
            snapshot = snapshot,
            applyAttempt = {
                val activeMeshClient = clientInitMutex.withLock {
                    ensureClientForModeLocked(PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING, forceAirGapLocked = false)
                    (deviceMeshClient ?: error("DeviceMeshHubClient unavailable after LAN client initialization."))
                        .also { it.allowTailnet = tailnetOptIn }
                }
                val session = activeMeshClient.pairWithDesktop(
                    pairingUri = uri,
                    deviceId = deviceSlug,
                    deviceName = "Selfware Android",
                    platform = "android"
                )
                val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }
                }
                val committedState = PrivacyPairingCommittedState(
                    privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING,
                    airGapHardLock = false,
                    sovereignLanPairingEnabled = true,
                    pairedLanEndpoint = session.endpoint,
                    livePendingApprovals = emptyList()
                )
                val summary =
                    "Paired & desktop ack verified at ${session.endpoint} (${session.desktopFingerprintHex.take(12)}… · ${session.biometricKeyProvenance.wireValue})"
                committedState to summary
            },
            rollbackToSnapshot = { prior ->
                clientInitMutex.withLock {
                    deviceMeshClient?.clearPairedSession()
                    rollbackPrivacyPairingRuntimeToLocked(prior)
                }
            },
            commitUiState = { state ->
                withContext(Dispatchers.Main) {
                    airGapHardLock = state.airGapHardLock
                    sovereignLanPairingEnabled = state.sovereignLanPairingEnabled
                    pairedLanEndpoint = state.pairedLanEndpoint
                    livePendingApprovals = state.livePendingApprovals
                }
            }
        )
    }

    private fun unpairDesktopOverLan() {
        deviceMeshClient?.clearPairedSession()
        pairedLanEndpoint = null
        livePendingApprovals = emptyList()
    }

    private suspend fun checkDesktopHealthSuspend(): Result<MeshHealthEnvelope> =
        withContext(Dispatchers.IO) {
            runCatching {
                val mesh = deviceMeshClient ?: error("No paired DeviceMeshHub session active.")
                mesh.allowTailnet = sovereignTailnetOptIn
                val env = mesh.checkDesktopHealth()
                val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }
                }
                env
            }
        }

    private suspend fun offloadToDesktopSuspend(prompt: String): MeshOffloadOutcome =
        withContext(Dispatchers.IO) {
            val mesh = deviceMeshClient ?: return@withContext MeshOffloadOutcome(
                servedByDesktop = false,
                fallbackToLocalFg270m = false,
                fallbackReason = MeshOffloadFallbackReason.UNPAIRED_SESSION,
                fallbackDetail = "No paired DeviceMeshHub session active.",
                localFg270mOutput = null
            )
            mesh.allowTailnet = sovereignTailnetOptIn
            val outcome = mesh.offloadSynthesisToDesktop(
                prompt = prompt,
                systemPrompt = "Respond with one concise sovereign readiness status line.",
                maxTokens = 64,
                temperature = 0.0f,
                readTimeoutMs = 8_000,
                localFg270mFallback = null
            )
            val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
            withContext(Dispatchers.Main) {
                if (updatedLedger != null) {
                    ledger = updatedLedger
                    ledgerMeasuredFromCore = true
                }
            }
            outcome
        }

    private suspend fun syncEncryptedVaultDeltaSuspend(): Result<MeshVaultSyncAckEnvelope> =
        withContext(Dispatchers.IO) {
            runCatching {
                val mesh = deviceMeshClient ?: error("No paired DeviceMeshHub session active.")
                mesh.allowTailnet = sovereignTailnetOptIn
                val targetApp = (listOfNotNull(activeApp) + apps)
                    .firstOrNull { app ->
                        app.appId != "burnable_confidant" &&
                            MeshWireValidator.isValidVaultAppSlug(app.appId)
                    }
                    ?: throw IllegalStateException(
                        "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
                    )
                val appId = targetApp.appId.trim()
                val version = targetApp.version.toLong().coerceAtLeast(1L)
                val appsRoot = File(vaultDir, "apps")
                val appVaultDir = File(appsRoot, appId)
                val appsRootCanonical = runCatching { appsRoot.canonicalPath }.getOrNull()
                val appVaultCanonical = runCatching { appVaultDir.canonicalPath }.getOrNull()
                if (appsRootCanonical == null ||
                    appVaultCanonical == null ||
                    !appVaultCanonical.startsWith(appsRootCanonical + File.separator)
                ) {
                    throw IllegalStateException(
                        "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
                    )
                }
                val dataFile = File(appVaultDir, "data.enc")
                val bundleFile = File(appVaultDir, "bundle.enc")
                val (artifactKind, candidateFile) = when {
                    dataFile.isFile -> "data" to dataFile
                    bundleFile.isFile -> "bundle" to bundleFile
                    else -> throw IllegalStateException(
                        "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
                    )
                }
                if (Files.isSymbolicLink(candidateFile.toPath()) ||
                    !Files.isRegularFile(candidateFile.toPath(), LinkOption.NOFOLLOW_LINKS)
                ) {
                    throw IllegalStateException(
                        "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
                    )
                }
                val fileLen = candidateFile.length()
                if (fileLen !in MeshWireValidator.MIN_SWMV_BLOB_BYTES.toLong()..MeshWireValidator.MAX_SWMV_BLOB_BYTES.toLong()) {
                    throw IllegalStateException(
                        "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
                    )
                }
                val swmvBlob = candidateFile.readBytes()
                if (!MeshWireValidator.isValidEncryptedSwmvBlob(swmvBlob)) {
                    throw IllegalStateException(
                        "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
                    )
                }
                val ack = mesh.syncEncryptedVaultDelta(
                    appId = appId,
                    artifactKind = artifactKind,
                    version = version,
                    encryptedSwmvBlob = swmvBlob
                )
                val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }
                }
                ack
            }
        }

    private suspend fun pollLiveMeshApprovalsSuspend(): Result<List<MobilePendingApproval>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val mesh = deviceMeshClient ?: error("No paired DeviceMeshHub session active.")
                mesh.allowTailnet = sovereignTailnetOptIn
                val cards = mesh.pollPendingApprovals()
                    .map { MobilePendingApproval.fromRemoteCard(it) }
                val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    livePendingApprovals = cards
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }
                }
                cards
            }
        }

    private suspend fun decideLiveMeshApprovalSuspend(
        approval: MobilePendingApproval,
        decision: String
    ): TransactionalDecisionOutcome = withContext(Dispatchers.IO) {
        if (approval.isFixtureOrPreview) {
            return@withContext TransactionalDecisionOutcome.keepPendingFailure(
                approvalId = approval.approvalId,
                errorCode = "preview_fixture_rejected",
                errorMessage = "Refused preview/demo fixture approval card at live MainActivity /decide boundary."
            )
        }
        val mesh = deviceMeshClient ?: return@withContext TransactionalDecisionOutcome.keepPendingFailure(
            approvalId = approval.approvalId,
            errorCode = "endpoint_unpaired",
            errorMessage = "No paired DeviceMeshHub session active; approval kept pending."
        )
        mesh.allowTailnet = sovereignTailnetOptIn
        val outcome = mesh.submitTransactionalDecision(
            card = approval.toRemoteCard(),
            decision = decision
        )
        val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
        withContext(Dispatchers.Main) {
            if (outcome.committed) {
                livePendingApprovals = livePendingApprovals.filterNot { it.approvalId == approval.approvalId }
            }
            if (updatedLedger != null) {
                ledger = updatedLedger
                ledgerMeasuredFromCore = true
            }
        }
        outcome
    }

    private suspend fun resumeVaultCheckpointSuspend(ckpt: FrostCheckpointEntry): Result<String> =
        withContext(Dispatchers.IO) {
            runCatching {
                val activeClient = client ?: error("Native substrate client unavailable.")
                val appId = ckpt.appId ?: activeApp?.appId ?: error("No vaulted Micro-App selected for rollback.")
                require(isValidMicroAppId(appId)) { "Invalid Micro-App identifier '$appId'." }
                val reverted = activeClient.rollbackMicroApp(appId, ckpt.targetVersion)
                check(isValidMicroAppId(reverted.appId) && reverted.appId == appId) {
                    "Rollback returned mismatched appId '${reverted.appId}' (expected '$appId')."
                }
                val updatedList = activeClient.listMicroApps()
                withContext(Dispatchers.Main) {
                    bumpOpGeneration()
                    apps = updatedList
                    selectApp(reverted, bumpGeneration = false)
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                }
                "Restored ${reverted.name} to v${reverted.version}."
            }
        }

    private fun resolveStableDeviceSlug(): String {
        val rawAndroidId = runCatching {
            Settings.Secure.getString(contentResolver, Settings.Secure.ANDROID_ID)
        }.getOrNull().orEmpty().lowercase(Locale.US).filter { it in 'a'..'z' || it in '0'..'9' }
        val suffix = rawAndroidId.take(12).ifEmpty { "mobile" }
        return "android-selfware-$suffix"
    }

    internal fun isSubstrateClientReadyForTest(): Boolean =
        client != null && !lastOperationFailed && clientInitError == null

    /**
     * Stages any pre-bundled FunctionGemma router payloads embedded under `assets/models/`
     * (staged by `scripts/stage_bundled_functiongemma.sh` with `noCompress` in Gradle) into
     * `noBackupFilesDir/models/` via SHA-256 verified atomic temp-file promotion (`§4.3`):
     * NEVER deletes an existing verified destination file before the new replacement is
     * completely written, `fsync`ed, SHA-256 verified, and atomically promoted.
     */
    private fun stageBundledModelsFromAssetsIfPresent(targetDir: File) {
        val allowedNames = setOf(
            "functiongemma-270m-it-bundled.gguf",
            "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            "model_q4f16.onnx",
            "model_q4f16.onnx_data",
            "tokenizer.json",
            "config.json"
        )
        val entries = runCatching { assets.list("models")?.toList().orEmpty() }.getOrDefault(emptyList())
        if (entries.isEmpty()) return
        val pinnedShaByFilename = AllPinnedModelCatalog.associate {
            it.filename to it.expectedSha256.trim().lowercase(Locale.US)
        }
        for (name in entries) {
            if (name !in allowedNames) continue
            val dst = File(targetDir, name)
            val expectedSha = pinnedShaByFilename[name]
            val assetSize = runCatching {
                assets.openFd("models/$name").use { it.length }
            }.getOrDefault(-1L)
            if (dst.isFile && assetSize > 0L && dst.length() == assetSize) {
                if (expectedSha.isNullOrEmpty() || computeRegularFileSha256Hex(dst).equals(expectedSha, ignoreCase = true)) {
                    continue
                }
            }
            runCatching {
                assets.open("models/$name").use { input ->
                    stageAssetStreamAtomicallyWithSha256(
                        input = input,
                        dst = dst,
                        expectedSha256Hex = expectedSha
                    )
                }
            }
        }
    }

    private fun loadLocalModels(explicitReload: Boolean = false) {
        val activeClient = client ?: return
        val capturedLock = airGapHardLock
        val shouldSurfaceCanvas = explicitReload || hasHydratableModelPayloads(modelsDir)
        if (shouldSurfaceCanvas) {
            isHydratingModels = true
            modelHydrationLoadedMiB = null
            modelHydrationTotalMiB = null
        }
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val report = activeClient.loadModels(modelsDir)
                val sampledTx = runCatching { activeClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes }
                    .getOrElse { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.loadLocalModels.inspectUidTrafficStats",
                            err
                        )
                        OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                    }
                val updatedLedger = runCatching {
                    activeClient.recordOsTrafficStatsWitness(airGapHardLock = capturedLock)
                }.getOrElse { err ->
                    WitnessDiagnosticLogger.recordDowngrade(
                        "MainActivity.loadLocalModels.recordWitness",
                        err
                    )
                    runCatching { activeClient.privacyLedger() }.onFailure { fallbackErr ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.loadLocalModels.privacyLedgerFallback",
                            fallbackErr
                        )
                    }.getOrNull()
                }
                withContext(Dispatchers.Main) {
                    if (client !== activeClient || airGapHardLock != capturedLock) {
                        return@withContext
                    }
                    isHydratingModels = false
                    modelHydrationLoadedMiB = null
                    modelHydrationTotalMiB = null
                    modelsReport = report
                    inferenceMode = if (report.isVerifiedNeuralLiveReady) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC
                    observedOsUidTxBytes = sampledTx
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    if (client !== activeClient) {
                        return@withContext
                    }
                    isHydratingModels = false
                    modelHydrationLoadedMiB = null
                    modelHydrationTotalMiB = null
                    modelsReport = null
                    inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC
                    statusMessage = err.message
                }
            }
        }
    }

    private fun verifyPrivacyAirlock() {
        val activeClient = client ?: return
        val capturedLock = airGapHardLock
        val appContext = applicationContext ?: this
        val scopeAppId = selectedPermissionAppId
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Verifying 0 B cloud egress ledger & peripheral zero-trust airlock..."
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                runCatching { activeClient.syncPeripheralInventory(appContext) }
                val sampledTx = runCatching { activeClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes }
                    .getOrElse { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.verifyPrivacyAirlock.inspectUidTrafficStats",
                            err
                        )
                        OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                    }
                val currentLedger = activeClient.recordOsTrafficStatsWitness(airGapHardLock = capturedLock)
                val toggles = runCatching { activeClient.getInterfaceToggles(scopeAppId) }.getOrNull()
                val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, scopeAppId) }.getOrNull()
                withContext(Dispatchers.Main) {
                    isVerifyingFormalAirlock = false
                    activeWaitingDetail = null
                    if (client !== activeClient || airGapHardLock != capturedLock) {
                        return@withContext
                    }
                    observedOsUidTxBytes = sampledTx
                    ledger = currentLedger
                    ledgerMeasuredFromCore = true
                    if (toggles != null && toggles.ok) {
                        interfaceToggles = toggles.interfaces
                    }
                    if (prompt != null && prompt.ok) {
                        devicePromptPreview = prompt
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    isVerifyingFormalAirlock = false
                    activeWaitingDetail = null
                    if (client === activeClient) {
                        statusMessage = err.message
                    }
                }
            }
        }
    }

    private fun refreshFromCore(forceReloadActiveMicroApp: Boolean = false) {
        val activeClient = client ?: return
        val capturedLock = airGapHardLock
        val appContext = applicationContext ?: this
        val scopeAppId = selectedPermissionAppId
        val selectedActiveAppId = activeApp?.appId?.takeIf { it.isNotEmpty() && it != SEED_27_WIDGETS_APP_ID }
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                runCatching { activeClient.syncPeripheralInventory(appContext) }
                val loadedApps = activeClient.listMicroApps()
                val refreshedSelectedBundle = if (forceReloadActiveMicroApp && selectedActiveAppId != null) {
                    runCatching { activeClient.getMicroApp(selectedActiveAppId) }.getOrNull()
                } else {
                    null
                }
                val workspacesReport = runCatching { activeClient.listWorkspaces() }.getOrNull()
                val sampledTx = runCatching { activeClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes }
                    .getOrElse { err ->
                        WitnessDiagnosticLogger.recordDowngrade(
                            "MainActivity.refreshFromCore.inspectUidTrafficStats",
                            err
                        )
                        OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
                    }
                val currentLedger = activeClient.recordOsTrafficStatsWitness(airGapHardLock = capturedLock)
                val togglesReport = runCatching { activeClient.getInterfaceToggles(scopeAppId) }.getOrNull()
                val promptPreview = runCatching {
                    activeClient.buildDevicePromptForContext(appContext, scopeAppId)
                }.getOrNull()
                val solanaCaps = runCatching {
                    AndroidPeripheralBridge.probeSolanaMobileCapabilities(appContext)
                }.getOrDefault(emptyList())
                val compat = runCatching {
                    activeClient.evaluateModelCompatibility(appContext, modelsDir)
                }.getOrNull()
                val templatesReport = runCatching { activeClient.listMedicalTemplates() }.getOrNull()
                val routingResult = runCatching {
                    val override = AndroidPeripheralBridge.buildCompatibilityProbeOverrideJson(appContext, modelsDir)
                    val tierProbe = JSONObject()
                        .put("platform", override.optString("platform", "android"))
                        .put("total_ram_mb", override.optLong("total_ram_mb", 0L))
                        .put("available_ram_mb", override.optLong("available_ram_mb", 0L))
                        .put("ram_available_measured", override.optBoolean("ram_available_measured", false))
                    if (override.has("thermal_state")) {
                        tierProbe.put("thermal_state", override.optString("thermal_state"))
                    }
                    tierProbe.put("thermal_measured", override.optBoolean("thermal_measured", false))
                    activeClient.selectClinicalModelTier(tierProbe.toString())
                }.getOrNull()
                withContext(Dispatchers.Main) {
                    if (client !== activeClient || airGapHardLock != capturedLock) {
                        return@withContext
                    }
                    val seeded = activeApp?.takeIf { it.appId == SEED_27_WIDGETS_APP_ID }
                    apps = if (seeded != null && loadedApps.none { it.appId == SEED_27_WIDGETS_APP_ID }) {
                        listOf(seeded) + loadedApps
                    } else {
                        loadedApps
                    }
                    workspacesReport?.let { wsRep ->
                        if (wsRep.ok) {
                            activeWorkspaceId = wsRep.activeWorkspaceId
                                ?: wsRep.workspaces.firstOrNull { it.isActive }?.workspaceId
                                ?: wsRep.workspaces.firstOrNull()?.workspaceId
                        }
                    }
                    activeApp?.let { current ->
                        val freshBundle = refreshedSelectedBundle?.takeIf { it.appId == current.appId }
                            ?: loadedApps.firstOrNull { it.appId == current.appId }
                        freshBundle?.let { selectApp(it, bumpGeneration = forceReloadActiveMicroApp) }
                    }
                    observedOsUidTxBytes = sampledTx
                    ledger = currentLedger
                    ledgerMeasuredFromCore = true
                    if (togglesReport != null && togglesReport.ok) {
                        interfaceToggles = togglesReport.interfaces
                    }
                    if (promptPreview != null && promptPreview.ok) {
                        devicePromptPreview = promptPreview
                    }
                    solanaCapabilities = solanaCaps
                    if (compat != null && compat.ok) {
                        compatibilityReport = compat
                    }
                    if (templatesReport != null && templatesReport.ok) {
                        medicalTemplates = templatesReport.templates
                    }
                    if (routingResult != null && routingResult.ok) {
                        clinicalModelRouting = routingResult
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    statusMessage = err.message
                }
            }
        }
    }

    private fun refreshInterfaceTogglesAndPrompt(appId: String? = selectedPermissionAppId) {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        lifecycleScope.launch(Dispatchers.IO) {
            val toggles = runCatching { activeClient.getInterfaceToggles(appId) }.getOrNull()
            val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, appId) }.getOrNull()
            val solanaCaps = runCatching { AndroidPeripheralBridge.probeSolanaMobileCapabilities(appContext) }.getOrDefault(emptyList())
            withContext(Dispatchers.Main) {
                if (toggles != null && toggles.ok) {
                    interfaceToggles = toggles.interfaces
                }
                if (prompt != null && prompt.ok) {
                    devicePromptPreview = prompt
                }
                solanaCapabilities = solanaCaps
            }
        }
    }

    private fun toggleInterfaceEnabled(appId: String?, interfaceId: String, enabled: Boolean) {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        lifecycleScope.launch(Dispatchers.IO) {
            if (appId != null && enabled) {
                val currentToggles = runCatching { activeClient.getInterfaceToggles(appId) }.getOrNull()
                val entry = currentToggles?.interfaces?.firstOrNull { it.interfaceId == interfaceId }
                if (entry?.globallyDisabled == true) {
                    val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, appId) }.getOrNull()
                    withContext(Dispatchers.Main) {
                        if (currentToggles.ok) {
                            interfaceToggles = currentToggles.interfaces
                        }
                        if (prompt != null && prompt.ok) {
                            devicePromptPreview = prompt
                        }
                        statusMessage = "Interface '$interfaceId' is globally locked by Kill-Switch. Clear Kill-Switch first."
                    }
                    return@launch
                }
            }
            val res = runCatching { activeClient.setInterfaceEnabled(appId, interfaceId, enabled) }.getOrNull()
            val toggles = runCatching { activeClient.getInterfaceToggles(appId) }.getOrNull()
            val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, appId) }.getOrNull()
            withContext(Dispatchers.Main) {
                if (res != null && !res.ok && res.error != null) {
                    statusMessage = res.error
                }
                if (toggles != null && toggles.ok) {
                    interfaceToggles = toggles.interfaces
                }
                if (prompt != null && prompt.ok) {
                    devicePromptPreview = prompt
                }
            }
        }
    }

    private fun grantAppInterface(appId: String, interfaceId: String) {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        lifecycleScope.launch(Dispatchers.IO) {
            val currentToggles = runCatching { activeClient.getInterfaceToggles(appId) }.getOrNull()
            val existing = currentToggles?.interfaces?.firstOrNull { it.interfaceId == interfaceId }
            if (existing?.globallyDisabled == true) {
                val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, appId) }.getOrNull()
                withContext(Dispatchers.Main) {
                    if (currentToggles.ok) {
                        interfaceToggles = currentToggles.interfaces
                    }
                    if (prompt != null && prompt.ok) {
                        devicePromptPreview = prompt
                    }
                    statusMessage = "Cannot grant '$interfaceId': globally locked by Kill-Switch. Tap Re-Enable All first."
                }
                return@launch
            }
            val grantJson = JSONObject()
                .put("app_id", appId)
                .put("interface", interfaceId)
                .put("scope", JSONObject().put("kind", "foreground_session"))
                .put("user_confirmed", true)
                .put("granted_at_ms", System.currentTimeMillis())
                .toString()
            runCatching { activeClient.setInterfaceEnabled(appId, interfaceId, true) }
            runCatching { activeClient.authorizePeripheralGrant(grantJson) }
            val toggles = runCatching { activeClient.getInterfaceToggles(appId) }.getOrNull()
            val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, appId) }.getOrNull()
            withContext(Dispatchers.Main) {
                if (toggles != null && toggles.ok) {
                    interfaceToggles = toggles.interfaces
                }
                if (prompt != null && prompt.ok) {
                    devicePromptPreview = prompt
                }
            }
        }
    }

    private fun revokeAppInterface(appId: String, interfaceId: String) {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        lifecycleScope.launch(Dispatchers.IO) {
            runCatching { activeClient.revokePeripheralInterface(appId, interfaceId) }
            runCatching { activeClient.setInterfaceEnabled(appId, interfaceId, false) }
            val toggles = runCatching { activeClient.getInterfaceToggles(appId) }.getOrNull()
            val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, appId) }.getOrNull()
            withContext(Dispatchers.Main) {
                if (toggles != null && toggles.ok) {
                    interfaceToggles = toggles.interfaces
                }
                if (prompt != null && prompt.ok) {
                    devicePromptPreview = prompt
                }
            }
        }
    }

    private fun triggerGlobalKillSwitch() {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        val scopeAppId = selectedPermissionAppId
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Revoking all hardware peripheral grants & auditing air-gap posture..."
        lifecycleScope.launch(Dispatchers.IO) {
            runCatching { activeClient.revokePeripherals(null) }
            runCatching { activeClient.setInterfaceEnabled(null, "*", false) }
            val toggles = runCatching { activeClient.getInterfaceToggles(scopeAppId) }.getOrNull()
            val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, scopeAppId) }.getOrNull()
            withContext(Dispatchers.Main) {
                isVerifyingFormalAirlock = false
                activeWaitingDetail = null
                if (toggles != null && toggles.ok) {
                    interfaceToggles = toggles.interfaces
                }
                if (prompt != null && prompt.ok) {
                    devicePromptPreview = prompt
                }
                statusMessage = "Global Panic Kill-Switch activated: all peripheral grants revoked (0 B egress)."
            }
        }
    }

    private fun reenableAllGlobalInterfaces() {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        val scopeAppId = selectedPermissionAppId
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Auditing peripheral airlock & clearing global kill-switch..."
        lifecycleScope.launch(Dispatchers.IO) {
            val res = runCatching { activeClient.setInterfaceEnabled(null, "*", true) }.getOrNull()
            val toggles = runCatching { activeClient.getInterfaceToggles(scopeAppId) }.getOrNull()
            val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, scopeAppId) }.getOrNull()
            withContext(Dispatchers.Main) {
                isVerifyingFormalAirlock = false
                activeWaitingDetail = null
                statusMessage = if (res != null && !res.ok && res.error != null) {
                    res.error
                } else {
                    "Global Kill-Switch cleared: hardware interfaces re-enabled (0 B egress)."
                }
                if (toggles != null && toggles.ok) {
                    interfaceToggles = toggles.interfaces
                }
                if (prompt != null && prompt.ok) {
                    devicePromptPreview = prompt
                }
            }
        }
    }

    private fun evaluateLiveModelCompatibility() {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        lifecycleScope.launch(Dispatchers.IO) {
            val compat = runCatching { activeClient.evaluateModelCompatibility(appContext, modelsDir) }.getOrNull()
            withContext(Dispatchers.Main) {
                if (compat != null && compat.ok) {
                    compatibilityReport = compat
                } else if (compat?.error != null) {
                    statusMessage = compat.error
                }
            }
        }
    }

    private fun burnActiveConfidantSession() {
        val activeClient = client
        clearBurnableConfidantUiStateIfActive(forceClear = true)
        if (activeClient == null) return
        lifecycleScope.launch(Dispatchers.IO) {
            val burn = runCatching { activeClient.burnConfidantSession(burnNow = true) }.getOrNull()
            val updatedApps = runCatching { activeClient.listMicroApps() }.getOrDefault(emptyList())
            withContext(Dispatchers.Main) {
                apps = updatedApps
                statusMessage = if (burn?.ok == true && burn.burned) {
                    "Burnable Confidant session shredded (KV zeroized=${burn.kvZeroized}, 0 B egress)."
                } else {
                    burn?.error ?: "Confidant session cleared."
                }
            }
        }
    }

    private fun clearBurnableConfidantUiStateIfActive(forceClear: Boolean = false) {
        val currentId = activeApp?.appId
        val hadConfidantInList = apps.any { it.appId == "burnable_confidant" }
        if (forceClear || currentId == "burnable_confidant" || hadConfidantInList) {
            morphPrompt = ""
            if (forceClear || currentId == "burnable_confidant") {
                activeAppState = emptyMap()
                activeRenderedState = null
                morphStreamPreview = ""
                typedInstruction = ""
                activeApp = null
            }
            if (hadConfidantInList) {
                apps = apps.filterNot { it.appId == "burnable_confidant" }
            }
            if (currentId == "burnable_confidant" || hadConfidantInList) {
                runCatching { client?.burnConfidantSession(burnNow = true) }
            }
        }
    }

    private fun buildUxContextJson(hostApprovalJson: JSONObject? = null): String = JSONObject().apply {
        activeApp?.let { app ->
            put("active_app_id", app.appId)
            put("active_app_name", app.name)
            put("active_app_version", app.version)
        }
        activeWorkspaceId?.let { put("active_workspace_id", it) }
        put("installed_app_count", apps.size)
        put("air_gap_hard_lock", airGapHardLock)
        put("execution_mode", selectedExecutionMode.name.lowercase(Locale.US))
        put("read_aloud_enabled", readAloudEnabled)
        val isDarkUi = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
        put("dark_mode", isDarkUi)
        put("thermal_level", thermalLevel.label.lowercase(Locale.US))
        if (hostApprovalJson != null) {
            put("host_approval", hostApprovalJson)
        }
    }.toString()

    private fun buildPqWalletCallbacks(): PqSovereignWalletCallbacks {
        fun requireClient(): SelfwareSubstrateClient = client
            ?: throw IllegalStateException(
                resolveSubstrateUnavailableMessage(
                    jniLoaded = SelfwareCoreJni.isLoaded,
                    jniLoadError = SelfwareCoreJni.loadError,
                    clientInitError = clientInitError
                )
            )
        fun <T> runWithPqSealing(detail: String, block: () -> T): T {
            runOnUiThread {
                isPqSigningOrExporting = true
                activeWaitingDetail = detail
            }
            return try {
                block()
            } finally {
                runOnUiThread {
                    isPqSigningOrExporting = false
                    activeWaitingDetail = null
                }
            }
        }
        return PqSovereignWalletCallbacks(
            onLoadIdentity = { requireClient().getOrCreatePqIdentityTyped() },
            onExportRecoveryKey = { _ ->
                runWithPqSealing("Sealing ML-DSA-65 recovery kit export inside local enclave...") {
                    requireClient().exportPqRecoveryKeyTyped()
                }
            },
            onSplitShamirShares = { m, n, _ ->
                runWithPqSealing("Sealing $m-of-$n Shamir PQ recovery shares locally...") {
                    requireClient().splitPqShamirShares(m, n)
                }
            },
            onDecodeShamirShare = { share -> requireClient().decodePqShamirShare(share) },
            onReconstructShamirShares = { shares, _ ->
                runWithPqSealing("Reconstructing & verifying ML-DSA-65 identity from Shamir shares...") {
                    requireClient().reconstructPqFromShamirShares(shares, persistToVault = true)
                }
            },
            onApprovePreparedIntent = { intent, proof ->
                runWithPqSealing("Attesting prepared PQ intent '${intent.op}' via StrongBox/TEE...") {
                    val activeClient = requireClient()
                    val nonce = intent.confirmationNonce
                    if (!nonce.isNullOrBlank()) {
                        val resp = activeClient.confirmBiometricIntent(
                            nonce = nonce,
                            selectedOption = intent.op,
                            proof = proof
                        )
                        if (!resp.optBoolean("ok", false) || !resp.optBoolean("approved", false)) {
                            throw IllegalStateException(
                                resp.optString("error", "Biometric confirmation rejected by Rust core.")
                            )
                        }
                        "Approved prepared intent '${intent.op}' with ${proof.hsmPosture} proof (0 B cloud)."
                    } else {
                        "Hardware biometric proof signed for prepared intent '${intent.op}' (${proof.hsmPosture}, prepare-only · 0 B cloud)."
                    }
                }
            },
            onToggleBurnableSession = { enabled ->
                val activeClient = requireClient()
                val res = if (enabled) {
                    activeClient.burnConfidantSession(burnNow = false, ttlSeconds = 900L)
                } else {
                    activeClient.burnConfidantSession(burnNow = true)
                }
                if (!res.ok) {
                    throw IllegalStateException(res.error ?: "Failed to update burnable session.")
                }
                if (!enabled) {
                    runOnUiThread { clearBurnableConfidantUiStateIfActive(forceClear = false) }
                }
                val payload = VaultSecurityPayload(
                    op = if (enabled) "start_burnable_session" else "wipe_ephemeral_session",
                    scope = "confidant",
                    status = if (enabled) "burnable_session_active" else "ephemeral_burned",
                    burnableActive = enabled,
                    cloudEgressBytes = res.cloudEgressBytes
                )
                runOnUiThread { activeVaultSecurityPayload = payload }
                payload
            },
            onBurnSessionNow = {
                val activeClient = requireClient()
                val res = activeClient.burnConfidantSession(burnNow = true)
                if (!res.ok) {
                    throw IllegalStateException(res.error ?: "Failed to burn ephemeral session.")
                }
                val payload = VaultSecurityPayload(
                    op = "wipe_ephemeral_session",
                    scope = "confidant",
                    status = "ephemeral_burned",
                    burnableActive = false,
                    cloudEgressBytes = res.cloudEgressBytes
                )
                runOnUiThread {
                    clearBurnableConfidantUiStateIfActive(forceClear = true)
                    activeVaultSecurityPayload = payload
                }
                payload
            },
            onShredIdentity = { _ ->
                runWithPqSealing("Cryptographically shredding PQ identity & hardware keys...") {
                    val activeClient = requireClient()
                    val receipt = activeClient.shredPqIdentityTyped(alsoDeleteHardwareKeys = true)
                    runOnUiThread {
                        strongBoxBacked = activeClient.strongBoxBacked
                        statusMessage = "Cryptographically shredded ${receipt.identityFilesShredded} PQ identity file(s) & hardware keys (0 B cloud)."
                    }
                    receipt
                }
            }
        )
    }

    private fun resolveVoiceClarificationOption(
        payload: VoiceClarificationPayload,
        option: String,
        proof: BiometricApprovalProofModel?
    ) {
        if (!payload.isBiometricGated) {
            activeVoiceClarification = null
            val basePrompt = lastVoiceTranscript?.takeIf { it.isNotBlank() }
            val resolvedInstruction = if (basePrompt != null) {
                "$basePrompt ($option)"
            } else {
                option
            }
            handleInstruction(resolvedInstruction)
            return
        }

        if (proof == null) {
            lastOperationSucceeded = false
            lastOperationFailed = true
            statusMessage = "Hardware biometric proof is required before executing '${payload.pendingTool ?: payload.domain}'."
            return
        }

        val activeClient = client ?: run {
            activeVoiceClarification = null
            lastOperationFailed = true
            statusMessage = resolveSubstrateUnavailableMessage(
                jniLoaded = SelfwareCoreJni.isLoaded,
                jniLoadError = SelfwareCoreJni.loadError,
                clientInitError = clientInitError
            )
            return
        }

        isPqSigningOrExporting = true
        activeWaitingDetail = "Sealing hardware biometric PQ proof for '$option'..."
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val resp = activeClient.confirmBiometricIntent(
                    nonce = payload.confirmationNonce,
                    selectedOption = option,
                    proof = proof
                )
                val approved = resp.optBoolean("ok", false) && resp.optBoolean("approved", false)
                withContext(Dispatchers.Main) {
                    isPqSigningOrExporting = false
                    activeWaitingDetail = null
                    activeVoiceClarification = null
                    if (approved) {
                        lastOperationSucceeded = true
                        lastOperationFailed = false
                        val msg = "Biometric approval confirmed for '$option' (${proof.hsmPosture}, 0 B cloud)."
                        statusMessage = msg
                        speakIfReadAloudEnabled(msg)
                        refreshFromCore()
                    } else {
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        statusMessage = resp.optString(
                            "error",
                            "Biometric confirmation was rejected by local Rust core."
                        )
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    isPqSigningOrExporting = false
                    activeWaitingDetail = null
                    activeVoiceClarification = null
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message ?: "Biometric confirmation failed."
                }
            }
        }
    }

    private fun rollbackActiveChain(chain: ChainedVoiceDispatchResult) {
        val activeClient = client ?: return
        val snapshotId = chain.rollbackSnapshotId?.takeIf { it.isNotBlank() }
        if (snapshotId == null) {
            activeChainExecution = chain.copy(
                rollbackState = ChainRollbackState.Failed("No rollback snapshot ID available for this chain.")
            )
            return
        }

        activeChainExecution = chain.copy(rollbackState = ChainRollbackState.RollingBack)
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Restoring pre-chain sovereign workspace & micro-app snapshot..."
        val wasPendingReinit = healthWipePendingReinit

        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val resp = activeClient.rollbackChainSnapshot(snapshotId)
                if (!resp.optBoolean("ok", false)) {
                    val errMsg = resp.optString("error", "Atomic chain rollback failed.")
                    withContext(Dispatchers.Main) {
                        isAppBuildingOrMigrating = false
                        activeWaitingDetail = null
                        activeChainExecution = chain.copy(rollbackState = ChainRollbackState.Failed(errMsg))
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        statusMessage = errMsg
                    }
                    return@launch
                }

                val restoredWsCount = resp.optJSONArray("restored_workspaces")?.length() ?: 0
                val restoredAppsCount = resp.optJSONArray("restored_apps")?.length() ?: 0
                val updatedList = runCatching { activeClient.listMicroApps() }.getOrDefault(emptyList())
                val updatedLedger = runCatching { activeClient.privacyLedger() }.getOrNull()

                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    if (wasPendingReinit && !healthWipePendingReinit) {
                        loadLocalModels()
                    }
                    apps = updatedList
                    val currentId = activeApp?.appId
                    val refreshedActive = currentId?.let { id -> updatedList.firstOrNull { it.appId == id } }
                    if (refreshedActive != null) {
                        selectApp(refreshedActive)
                    } else if (currentId != null) {
                        activeApp = null
                        activeRenderedState = null
                        activeAppState = emptyMap()
                    }
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                    }
                    val summary = "Rolled back atomically: $restoredAppsCount app(s), $restoredWsCount workspace(s) restored (0 B cloud)."
                    activeChainExecution = chain.copy(rollbackState = ChainRollbackState.RolledBack(summary))
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    statusMessage = summary
                    speakIfReadAloudEnabled("Rolled back chained changes to pre-chain snapshot.")
                }
            } catch (err: Exception) {
                val msg = err.message ?: "Atomic chain rollback failed."
                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    activeChainExecution = chain.copy(rollbackState = ChainRollbackState.Failed(msg))
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = msg
                }
            }
        }
    }

    private fun handleInstruction(
        instruction: String,
        visionDigestOverride: VisionContextDigest? = null,
        hostApprovalJson: JSONObject? = null
    ) {
        val trimmed = instruction.trim()
        if (trimmed.isEmpty()) return
        lastVoiceTranscript = trimmed
        if (selectedExecutionMode == ExecutionMode.SAFE && isMutatingInstructionInSafeMode(trimmed)) {
            lastOperationSucceeded = false
            lastOperationFailed = true
            statusMessage =
                "Blocked by ExecutionMode.SAFE (read-only mode): switch Execution Mode to Ask-First or Auto-Edit in Control Plane before mutating apps."
            return
        }
        val activeClient = client ?: run {
            lastOperationFailed = true
            statusMessage = resolveSubstrateUnavailableMessage(
                jniLoaded = SelfwareCoreJni.isLoaded,
                jniLoadError = SelfwareCoreJni.loadError,
                clientInitError = clientInitError
            )
            return
        }

        val turnGeneration = bumpOpGeneration()
        lastVoiceTranscript = trimmed
        statusMessage = null
        lastOperationCancelled = false
        lastOperationFailed = false
        lastOperationSucceeded = false
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        streamedTokenCount = 0
        val ack = PhiPersonaVoiceBridge.renderSpeculativeAcknowledgment(
            personaId = activePersona,
            instruction = trimmed,
            activeAppTitle = activeApp?.name
        )
        val speakableAck = PhiPersonaVoiceBridge.formatSpeakableAcknowledgment(ack)
        speakProgressIfReadAloudEnabled(speakableAck, maxWords = 24)
        val currentAppId = activeApp?.appId
        val currentWsId = activeWorkspaceId
        val uxContextJson = buildUxContextJson(hostApprovalJson = hostApprovalJson)
        val resolvedVisionDigest = visionDigestOverride ?: pendingVisionDigest
        val visionDigestJson = resolvedVisionDigest?.toJsonString()
        if (visionDigestOverride == null && pendingVisionDigest != null) {
            pendingVisionDigest = null
        }
        val wasPendingReinit = healthWipePendingReinit

        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val acc = StringBuilder()
                val tokenCounter = AtomicInteger(0)
                val result = activeClient.voiceCommandWithContext(
                    transcript = trimmed,
                    activeAppId = currentAppId,
                    activeWorkspaceId = currentWsId,
                    uxContextJson = uxContextJson,
                    visionDigestJson = visionDigestJson
                ) { token ->
                    if (opGenerationCounter.get() != turnGeneration) {
                        return@voiceCommandWithContext false
                    }
                    acc.append(token)
                    val snapshot = acc.toString()
                    val count = tokenCounter.incrementAndGet()
                    voiceGuide.reportBuildingProgress(trimmed, snapshot)
                    runOnUiThread {
                        if (opGenerationCounter.get() == turnGeneration) {
                            morphStreamPreview = snapshot
                            streamedTokenCount = count
                        }
                    }
                    opGenerationCounter.get() == turnGeneration
                }
                val updatedList = runCatching { activeClient.listMicroApps() }.getOrDefault(emptyList())
                val updatedLedger = result.privacyLedger ?: runCatching { activeClient.privacyLedger() }.getOrNull()

                withContext(Dispatchers.Main) {
                    if (opGenerationCounter.get() != turnGeneration) {
                        isMorphing = false
                        return@withContext
                    }
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    if (wasPendingReinit && !healthWipePendingReinit) {
                        loadLocalModels()
                    }
                    isMorphing = false
                    inferenceMode = if (result.inferenceMode == InferenceMode.NEURAL_LIVE &&
                        modelsReport?.hasVerifiedRouter == false
                    ) {
                        InferenceMode.OFFLINE_DETERMINISTIC
                    } else {
                        result.inferenceMode
                    }
                    lastTimingsMs = result.timingsMs
                    if (result.generatedTokens > 0) {
                        streamedTokenCount = max(streamedTokenCount, result.generatedTokens)
                    }
                    triggerKvReusePulse(result.reusedPrefixTokens)
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }

                    // 1. Fail-closed safety abstention (OCR phishing / airlock violation / layout lock)
                    if (result.safetyAbstained) {
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        val refusal = result.abstainedReason
                            ?: result.spokenReply.ifBlank { "Request refused by local safety policy (0 B cloud)." }
                        statusMessage = refusal
                        speakIfReadAloudEnabled(refusal)
                        return@withContext
                    }

                    if (!canCommitVoiceCommandStateMutation(result)) {
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        val errMsg = result.error
                            ?: result.spokenReply.ifBlank { "Operation rejected (result.ok=${result.ok} or invalid appId)." }
                        statusMessage = errMsg
                        return@withContext
                    }

                    // 1b. Bounded sensitive-tool approval gate (`requires_user_approval`): stage calm
                    //     Rust-authored confirmation sheet with ZERO state mutation until approved.
                    if (result.requiresUserApproval && result.boundedApproval != null) {
                        pendingBoundedApproval = result.boundedApproval.copy(
                            originalTranscript = trimmed,
                            activeAppId = currentAppId,
                            activeWorkspaceId = currentWsId
                        )
                        lastExecutedToolName = result.toolName.ifBlank { result.boundedApproval.canonicalAction }
                        lastExecutedCloudEgressBytes = result.cloudEgressBytes
                        lastOperationSucceeded = false
                        lastOperationFailed = false
                        statusMessage = "Review and approve ${ForgivingUxFeedbackTranslator.friendlyToolLabel(result.boundedApproval.canonicalAction)} — nothing has changed yet."
                        return@withContext
                    }

                    lastExecutedToolName = result.toolName
                    lastExecutedCloudEgressBytes = result.cloudEgressBytes
                    lastOperationSucceeded = true
                    lastOperationFailed = false

                    // 2. Bounded multi-step chain execution (`1..=3` steps + atomic HEAD~1 rollback)
                    result.chainResult?.let { chain ->
                        activeChainExecution = chain
                        if (!chain.lastWsId.isNullOrBlank()) {
                            activeWorkspaceId = chain.lastWsId
                        }
                        if (chain.pausedForClarification) {
                            activeVoiceClarification = result.clarificationPayload
                                ?: chain.steps.lastOrNull { it.clarification != null }?.clarification
                        }
                    }

                    // 3. Standalone voice clarification / critical biometric confirmation gate
                    result.clarificationPayload?.let { clar ->
                        activeVoiceClarification = clar
                    }

                    // 4. Prepare-only Post-Quantum Identity & Wallet intent
                    result.pqWalletPayload?.let { wallet ->
                        pendingPqWalletIntent = wallet
                        showPqWalletSheet = true
                    }

                    // 5. Vault security operations (recovery kit ceremony, burnable session, shred)
                    result.vaultSecurityPayload?.let { sec ->
                        activeVaultSecurityPayload = sec
                        if (sec.status == "ephemeral_burned") {
                            clearBurnableConfidantUiStateIfActive(forceClear = true)
                        }
                        if (sec.flagSecureSheet ||
                            sec.op in setOf(
                                "open_recovery_kit_ceremony",
                                "request_vault_shred",
                                "panic_wipe_confirm"
                            )
                        ) {
                            showPqWalletSheet = true
                        }
                    }

                    val morphed = result.bundle
                    if (morphed != null) {
                        val merged = if (updatedList.any { it.appId == morphed.appId }) {
                            updatedList.map { if (it.appId == morphed.appId) morphed else it }
                        } else {
                            listOf(morphed) + updatedList
                        }
                        apps = merged
                        activeApp = morphed
                        if (result.clarificationPayload == null) {
                            activeClarification = activeClient.detectClarification(
                                instruction = trimmed,
                                appId = morphed.appId,
                                localeCurrency = Locale.getDefault().toString()
                            )
                        }
                        val resolvedState = result.renderedState ?: morphed.renderedState
                        activeRenderedState = resolvedState
                        activeAppState = if (resolvedState != null) {
                            morphed.state + resolvedState.stringStateValues
                        } else {
                            morphed.state
                        }
                    } else if (result.activeAppId != null) {
                        apps = updatedList
                        updatedList.firstOrNull { it.appId == result.activeAppId }?.let { selectApp(it) }
                        result.renderedState?.let { rs ->
                            activeRenderedState = rs
                            activeAppState = activeAppState + rs.stringStateValues
                        }
                    } else if (result.renderedState != null) {
                        activeRenderedState = result.renderedState
                        activeAppState = activeAppState + result.renderedState.stringStateValues
                    }

                    val spoken = result.spokenReply.ifEmpty { "Ready." }
                    if (statusMessage == null && (morphed != null || result.toolName.isNotBlank())) {
                        statusMessage = spoken
                    }
                    refreshJepaSuggestions(trimmed)
                    speakIfReadAloudEnabled(spoken)
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    if (opGenerationCounter.get() == turnGeneration) {
                        healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                        strongBoxBacked = activeClient.strongBoxBacked
                        isMorphing = false
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        statusMessage = err.message
                        voiceGuide.cancel()
                    }
                }
            }
        }
    }

    private fun applyClarificationOption(
        prompt: ClarificationPromptModel,
        option: ClarificationOptionModel
    ) {
        val activeClient = client ?: return
        if (!isValidMicroAppId(prompt.appId)) {
            lastOperationSucceeded = false
            lastOperationFailed = true
            statusMessage = "Rejected malformed appId '${prompt.appId}'."
            return
        }
        activeClarification = null
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Unfolding micro-app adjustment: ${option.label}..."
        lifecycleScope.launch(Dispatchers.IO) {
            runCatching {
                val updated = activeClient.applyClarification(
                    appId = prompt.appId,
                    domain = prompt.domain,
                    choiceId = option.id
                )
                check(isValidMicroAppId(updated.appId) && updated.appId == prompt.appId) {
                    "Clarification returned mismatched appId '${updated.appId}' (expected '${prompt.appId}')."
                }
                updated
            }.onSuccess { updated ->
                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    apps = apps.map { if (it.appId == updated.appId) updated else it }
                    if (activeApp?.appId == updated.appId) {
                        activeApp = updated
                    }
                    statusMessage = "Updated to ${option.label} · 0 B cloud."
                }
            }.onFailure { err ->
                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    statusMessage = err.message
                }
            }
        }
    }

    private fun dispatchWidgetAction(
        appId: String,
        actionId: String,
        inputs: Map<String, Any?>,
        searchQuery: String?,
        activeTab: String?
    ) {
        if (!isValidMicroAppId(appId)) {
            lastOperationSucceeded = false
            lastOperationFailed = true
            statusMessage = "Rejected widget action for malformed appId '$appId'."
            widgetRollbackSignal += 1
            return
        }
        if (appId == SEED_27_WIDGETS_APP_ID) {
            handleSeed27WidgetAction(actionId, inputs, activeTab)
            return
        }
        val activeClient = client ?: run {
            lastOperationFailed = true
            statusMessage = resolveSubstrateUnavailableMessage(
                jniLoaded = SelfwareCoreJni.isLoaded,
                jniLoadError = SelfwareCoreJni.loadError,
                clientInitError = clientInitError
            )
            widgetRollbackSignal += 1
            return
        }
        val currentBundle = activeApp
        val uiFence = WidgetOperationFence(
            opGeneration = opGenerationCounter.get(),
            appId = appId,
            expectedVersion = currentBundle?.takeIf { it.appId == appId }?.version ?: 1
        )
        val coreFenceAtTap = uiFence.copy(opGeneration = activeClient.lastObservedOpGeneration)
        val classifiedPhase = SovereignLoadingRouter.classifyPhase(actionId)
        if (classifiedPhase == SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION) {
            isPqSigningOrExporting = true
            activeWaitingDetail = "Sealing encrypted vault action '$actionId' locally..."
        } else if (classifiedPhase == SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE) {
            isVisionOrSensorCapturing = true
            activeWaitingDetail = "Capturing local vision/sensor action '$actionId'..."
        }
        val wasPendingReinit = healthWipePendingReinit
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val result = activeClient.dispatchFencedWidgetAction(
                    fence = coreFenceAtTap,
                    actionId = actionId,
                    inputs = inputs,
                    searchQuery = searchQuery,
                    activeTab = activeTab
                )
                withContext(Dispatchers.Main) {
                    if (classifiedPhase == SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION) {
                        isPqSigningOrExporting = false
                        activeWaitingDetail = null
                    } else if (classifiedPhase == SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE) {
                        isVisionOrSensorCapturing = false
                        activeWaitingDetail = null
                    }
                    val accepted = uiFence.acceptsCompletion(
                        currentGeneration = opGenerationCounter.get(),
                        activeAppId = activeApp?.appId,
                        currentVersion = activeApp?.version
                    )
                    if (!accepted || !canCommitActionDispatchMutation(appId, activeApp?.appId, result)) {
                        widgetRollbackSignal += 1
                        if (accepted && !result.ok) {
                            lastOperationSucceeded = false
                            lastOperationFailed = true
                            statusMessage = result.error ?: "Widget action '$actionId' rejected by substrate."
                        } else if (accepted) {
                            lastOperationSucceeded = false
                            lastOperationFailed = true
                            statusMessage = "Rejected widget action response with mismatched appId '${result.appId}'."
                        }
                        return@withContext
                    }
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    if (wasPendingReinit && !healthWipePendingReinit) {
                        loadLocalModels()
                    }
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    activeRenderedState = result.renderedState
                    activeAppState = activeAppState + result.renderedState.stringStateValues
                    result.exportPath?.takeIf { it.isNotEmpty() }?.let { path ->
                        statusMessage = "Exported encrypted file locally: $path"
                    }
                    result.spokenReply?.takeIf { it.isNotEmpty() }?.let { reply ->
                        speakIfReadAloudEnabled(reply)
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    if (classifiedPhase == SovereignRuntimeWaitingPhase.PQ_SIGNING_ATTESTATION) {
                        isPqSigningOrExporting = false
                        activeWaitingDetail = null
                    } else if (classifiedPhase == SovereignRuntimeWaitingPhase.VISION_OCR_SENSOR_CAPTURE) {
                        isVisionOrSensorCapturing = false
                        activeWaitingDetail = null
                    }
                    widgetRollbackSignal += 1
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message
                }
            }
        }
    }

    private suspend fun applyDirectCustomizationSuspend(appId: String, patchJson: String): String? =
        withContext(Dispatchers.IO) {
            if (selectedExecutionMode == ExecutionMode.SAFE) {
                val msg =
                    "Blocked by ExecutionMode.SAFE (read-only mode): switch Execution Mode to Ask-First or Auto-Edit before customizing."
                withContext(Dispatchers.Main) {
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = msg
                }
                return@withContext msg
            }
            if (!isValidMicroAppId(appId)) {
                val msg = "Invalid Micro-App identifier '$appId'."
                withContext(Dispatchers.Main) {
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = msg
                }
                return@withContext msg
            }
            val activeClient = client ?: return@withContext "Native Selfware core handle unavailable."
            try {
                val resp = activeClient.editMicroAppDirectJson(appId, patchJson)
                if (!resp.optBoolean("ok", false)) {
                    val msg = resp.optString("error", "Direct customization failed")
                    withContext(Dispatchers.Main) {
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        statusMessage = msg
                    }
                    return@withContext msg
                }
                val respAppId = resp.optString("app_id", resp.optString("appId", appId))
                if (!isValidMicroAppId(respAppId) || respAppId != appId) {
                    val msg = "Direct customization returned mismatched appId '$respAppId' (expected '$appId')."
                    withContext(Dispatchers.Main) {
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        statusMessage = msg
                    }
                    return@withContext msg
                }
                val updated = activeClient.getMicroApp(appId)
                check(isValidMicroAppId(updated.appId) && updated.appId == appId) {
                    "Loaded Micro-App '${updated.appId}' did not match '$appId'."
                }
                val updatedList = activeClient.listMicroApps()
                withContext(Dispatchers.Main) {
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    apps = updatedList
                    selectApp(updated)
                    statusMessage = "Customized ${updated.name} -> v${updated.version} (<2ms, 0 B egress)"
                }
                null
            } catch (err: Exception) {
                val msg = err.message ?: "Direct customization failed"
                withContext(Dispatchers.Main) {
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = msg
                }
                msg
            }
        }

    private fun rollbackApp(appId: String) {
        if (!isValidMicroAppId(appId)) {
            lastOperationSucceeded = false
            lastOperationFailed = true
            statusMessage = "Invalid Micro-App identifier '$appId'."
            return
        }
        val activeClient = client ?: return
        val turnGeneration = bumpOpGeneration()
        val wasPendingReinit = healthWipePendingReinit
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Unfolding previous verified micro-app snapshot..."
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val reverted = activeClient.rollbackMicroApp(appId)
                check(isValidMicroAppId(reverted.appId) && reverted.appId == appId) {
                    "Rollback returned mismatched appId '${reverted.appId}' (expected '$appId')."
                }
                val updatedList = activeClient.listMicroApps()
                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    if (opGenerationCounter.get() != turnGeneration) return@withContext
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    if (wasPendingReinit && !healthWipePendingReinit) {
                        loadLocalModels()
                    }
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    apps = updatedList
                    selectApp(reverted, bumpGeneration = false)
                    speakIfReadAloudEnabled("Rolled back ${reverted.name} to version ${reverted.version}.")
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message
                }
            }
        }
    }

    private fun applyControlPreviewIntent(intent: Intent?) {
        val flags = runCatching { applicationInfo?.flags ?: 0 }.getOrDefault(0)
        @Suppress("DEPRECATION")
        val rawExtra = intent?.extras?.get(EXTRA_CONTROL_PREVIEW_MODE)
        if (rawExtra != null) {
            controlPreviewSandboxMode = resolveControlPreviewIntentFlag(
                rawValue = rawExtra,
                applicationFlags = flags
            )
        }
    }

    private fun buildLiveVaultCheckpoints(bundles: List<MicroAppBundle>): List<FrostCheckpointEntry> =
        bundles.filter { it.canRollback && it.appId != SEED_27_WIDGETS_APP_ID }.map { app ->
            val targetVer = app.previousVersions.lastOrNull() ?: max(1, app.version - 1)
            FrostCheckpointEntry(
                id = "${app.appId}-v$targetVer",
                label = "${app.name} · rollback to v$targetVer",
                timestamp = "current v${app.version}",
                state = TraceStepState.VERIFIED,
                appId = app.appId,
                targetVersion = targetVer.toLong()
            )
        }

    private fun applyTestSeedIntent(intent: Intent?) {
        if (!DeviceConditionBridge.isContextDebuggable(this)) return
        val rawSeed = intent?.getStringExtra(DeviceConditionBridge.EXTRA_TEST_SEED)
        val seed = resolveDebuggableTestSeed(
            seed = rawSeed,
            applicationFlags = runCatching { applicationInfo?.flags ?: 0 }.getOrDefault(0)
        )
        if (seed != null) {
            loadTestSeed(seed)
        }
    }

    internal fun loadTestSeed(seed: String) {
        if (seed == DeviceConditionBridge.TEST_SEED_27_WIDGETS) {
            val bundle = build27WidgetSeedBundle()
            apps = listOf(bundle) + apps.filterNot { it.appId == bundle.appId }
            selectApp(bundle)
            lastOperationSucceeded = true
            lastOperationFailed = false
            statusMessage = "Seeded 28-widget substrate bundle."
        }
    }

    private fun handleSeed27WidgetAction(
        actionId: String,
        inputs: Map<String, Any?>,
        activeTab: String?
    ) {
        val current = activeRenderedState ?: build27WidgetSeedState()
        val collections = current.collections.mapValues { it.value.toMutableList() }.toMutableMap()
        val stateValues = current.stateValues.toMutableMap()

        when (actionId) {
            "apply_chip" -> {
                val chip = inputs["chip"]?.toString().orEmpty()
                if (chip.isNotEmpty()) {
                    stateValues["selected_chip"] = chip
                }
            }
            "move_task" -> {
                val cardId = inputs["id"]?.toString()
                val nextStatus = inputs["status"]?.toString()
                if (cardId != null && nextStatus != null) {
                    val tasks = collections["tasks"] ?: mutableListOf()
                    for (i in tasks.indices) {
                        if (tasks[i]["id"]?.toString() == cardId) {
                            tasks[i] = tasks[i] + ("status" to nextStatus)
                        }
                    }
                    collections["tasks"] = tasks
                }
            }
            "add_task" -> {
                val title = inputs["title"]?.toString()?.trim().orEmpty()
                val status = inputs["status"]?.toString() ?: "To Do"
                if (title.isNotEmpty()) {
                    val tasks = collections["tasks"] ?: mutableListOf()
                    tasks.add(mapOf("id" to "task-${tasks.size + 1}", "title" to title, "status" to status))
                    collections["tasks"] = tasks
                }
            }
            "review_card" -> {
                val cardId = inputs["id"]?.toString()
                val grade = (inputs["fsrs_grade"] as? Number)?.toInt() ?: 3
                val cards = collections["cards"] ?: mutableListOf()
                for (i in cards.indices) {
                    if (cards[i]["id"]?.toString() == cardId) {
                        val prevS = (cards[i]["stability_days"] as? Number)?.toDouble() ?: 1.0
                        val nextS = if (grade == 1) 0.5 else prevS * (1.0 + grade * 0.4)
                        cards[i] = cards[i] + mapOf(
                            "stability_days" to nextS,
                            "due_day" to "in ${nextS.toInt().coerceAtLeast(1)}d"
                        )
                    }
                }
                collections["cards"] = cards
            }
            else -> {
                inputs.forEach { (k, v) -> stateValues[k] = v }
            }
        }

        val updated = current.copy(
            activeTabId = activeTab ?: current.activeTabId,
            collections = collections,
            stateValues = stateValues,
            recordCounts = collections.mapValues { it.value.size }
        )
        activeRenderedState = updated
        activeAppState = activeAppState + updated.stringStateValues
        lastOperationSucceeded = true
        lastOperationFailed = false
        statusMessage = "Seed action '$actionId' applied locally."
    }

    private fun handleHealthCryptographicWipeCompleted() {
        healthWipePendingReinit = true
        apps = emptyList()
        activeApp = null
        activeAppState = emptyMap()
        activeRenderedState = null
        ledger = defaultEmptyLedger()
        ledgerMeasuredFromCore = false
        statusMessage = "Cryptographic panic-wipe complete (vault & hardware key erased)."
    }

    private fun reinitializeAfterHealthWipe(): SelfwareSubstrateClient? {
        val activeClient = client
        if (activeClient != null) {
            if (activeClient.reinitializeAfterWipe()) {
                healthWipePendingReinit = false
                strongBoxBacked = activeClient.strongBoxBacked
                refreshFromCore()
                loadLocalModels()
            }
            return activeClient
        }
        healthWipePendingReinit = false
        val mode = if (airGapHardLock) {
            PrivacyMode.SOVEREIGN_DEVICE_ONLY
        } else {
            PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
        }
        initializeClient(mode)
        return client
    }

    /**
     * Cancels active TTS voice output AND native JNI synthesis/operation immediately,
     * fencing in-flight token callbacks and updating UI to terminal cancelled state.
     */
    internal fun cancelActiveSynthesisImmediately(): Int {
        bumpOpGeneration()
        voiceGuide.cancel()
        val activeClient = client
        val rc = runCatching { activeClient?.cancelOperation(0L) }.getOrNull() ?: -1
        runCatching { activeClient?.cancelActiveOperation() }
        isMorphing = false
        activeWaitingDetail = null
        morphStreamPreview = ""
        lastOperationFailed = false
        lastOperationSucceeded = false
        lastOperationCancelled = true
        statusMessage = "Operation cancelled."
        return rc
    }

    companion object {
        internal fun isMeasuredZeroCloudEgress(
            airGapHardLock: Boolean,
            ledgerMeasuredFromCore: Boolean,
            ledger: PrivacyLedger,
            uidTxBytes: Long = 0L,
            client: SelfwareSubstrateClient? = null
        ): Boolean {
            if (!airGapHardLock ||
                !ledgerMeasuredFromCore ||
                !ledger.airGapLocked ||
                !ledger.isAuthoritativeMeasuredZeroCloud ||
                uidTxBytes < 0L
            ) {
                return false
            }
            val effectivePostLockDelta = if (client != null) {
                client.postLockUidTxDeltaFor(uidTxBytes) ?: return false
            } else {
                uidTxBytes
            }
            return effectivePostLockDelta == 0L
        }

        /**
         * Strict fail-closed Android onboarding quest verifier (`P0 #2` & `P1/P2 #5`).
         *
         * Rejects bare `probeDevice().ok` fallbacks, passive `getOrCreatePqIdentity()` side-effect creation,
         * unmeasured `TrafficStats` (`uidTxBytes < 0L` or non-zero post-lock delta), and uninspected `.gguf`
         * suffix heuristics (requiring real on-disk 4-byte `GGUF` magic `0x46554747` v2/v3 + 64-hex SHA-256
         * for full-silicon runtime unlock).
         */
        internal suspend fun verifyOnboardingQuestHonestAsync(
            kind: UnlockQuestKind,
            client: SelfwareSubstrateClient?,
            modelsDir: File?,
            airGapHardLock: Boolean,
            ledgerMeasuredFromCore: Boolean,
            uidTxBytes: Long,
            ioDispatcher: kotlinx.coroutines.CoroutineDispatcher = Dispatchers.IO
        ): Boolean = withContext(ioDispatcher) {
            verifyOnboardingQuestHonest(
                kind = kind,
                client = client,
                modelsDir = modelsDir,
                airGapHardLock = airGapHardLock,
                ledgerMeasuredFromCore = ledgerMeasuredFromCore,
                uidTxBytes = uidTxBytes
            )
        }

        internal fun verifyOnboardingQuestHonest(
            kind: UnlockQuestKind,
            client: SelfwareSubstrateClient?,
            modelsDir: File?,
            airGapHardLock: Boolean,
            ledgerMeasuredFromCore: Boolean,
            uidTxBytes: Long
        ): Boolean = evaluateOnboardingQuestHonest(
            kind = kind,
            client = client,
            modelsDir = modelsDir,
            airGapHardLock = airGapHardLock,
            ledgerMeasuredFromCore = ledgerMeasuredFromCore,
            uidTxBytes = uidTxBytes
        ).verified

        internal fun evaluateOnboardingQuestHonest(
            kind: UnlockQuestKind,
            client: SelfwareSubstrateClient?,
            modelsDir: File?,
            airGapHardLock: Boolean,
            ledgerMeasuredFromCore: Boolean,
            uidTxBytes: Long? = null
        ): design.selfware.substrate.ui.QuestEvidenceReceipt {
            if (client == null) {
                return design.selfware.substrate.ui.QuestEvidenceReceipt(
                    quest = kind,
                    verified = false,
                    receiptId = "",
                    domainEvidenceKind = "missing_evidence_source",
                    errorDetail = "Native runtime evidence source unavailable for ${kind.wireId}"
                )
            }
            val effectiveUidTx = uidTxBytes ?: runCatching {
                client.osSocketInspector.inspectUidTrafficStats().uidTxBytes
            }.getOrElse { err ->
                WitnessDiagnosticLogger.recordDowngrade(
                    "MainActivity.evaluateOnboardingQuestHonest.inspectUidTx",
                    err
                )
                OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
            }
            val resolvedProvider: () -> Long = if (uidTxBytes == null) {
                design.selfware.substrate.ui.SovereignModelDoctorReport.defaultUidTxBytesProvider
            } else {
                { uidTxBytes }
            }
            val baseSource = OnboardingRuntimeEvidenceSource.fromClient(
                client = client,
                airGapHardLock = airGapHardLock,
                ledgerMeasuredFromCore = ledgerMeasuredFromCore && effectiveUidTx >= 0L,
                modelsDir = modelsDir,
                uidTxBytesProvider = resolvedProvider
            ) ?: return design.selfware.substrate.ui.QuestEvidenceReceipt(
                quest = kind,
                verified = false,
                receiptId = "",
                domainEvidenceKind = "missing_evidence_source",
                errorDetail = "Native runtime evidence source unavailable for ${kind.wireId}"
            )

            return when (kind) {
                UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE -> {
                    if (effectiveUidTx < 0L || !ledgerMeasuredFromCore || !airGapHardLock) {
                        baseSource.readPrivacyLedger()
                        design.selfware.substrate.ui.QuestEvidenceReceipt(
                            quest = kind,
                            verified = false,
                            receiptId = "",
                            domainEvidenceKind = "zero_egress_ledger_receipt",
                            errorDetail = "Measured 0 B Air-Gap PrivacyLedger receipt not active"
                        )
                    } else {
                        val receipt = QuestEvidenceEvaluator.evaluateQuestEvidence(kind, baseSource)
                        val deltaOk = client.currentPostLockUidTxDelta() == 0L &&
                            client.postLockUidTxDeltaFor(effectiveUidTx) == 0L
                        if (receipt.verified && deltaOk) {
                            receipt
                        } else {
                            receipt.copy(
                                verified = false,
                                receiptId = "",
                                errorDetail = receipt.errorDetail ?: "Post-lock OS TrafficStats UID TX delta is unmeasured or non-zero"
                            )
                        }
                    }
                }
                UnlockQuestKind.STAMP_PQ_FOX_SEAL -> {
                    // Passive quest check must read existing persisted identity metadata without auto-creating on read
                    val prefs = baseSource.readUserPrefs()
                    val persistedFp = prefs?.optString("pq_identity_fingerprint_sha256", "")?.trim().orEmpty()
                    val ok = prefs?.optBoolean("ok", false) == true && persistedFp.length >= 16
                    if (ok) {
                        design.selfware.substrate.ui.QuestEvidenceReceipt(
                            quest = kind,
                            verified = true,
                            receiptId = "swpoh1_mldsa65:${persistedFp.take(16)}",
                            domainEvidenceKind = "pq_identity_persistence_receipt"
                        )
                    } else {
                        design.selfware.substrate.ui.QuestEvidenceReceipt(
                            quest = kind,
                            verified = false,
                            receiptId = "",
                            domainEvidenceKind = "pq_identity_persistence_receipt",
                            errorDetail = "No verified swpoh1 ML-DSA-65 identity receipt persisted"
                        )
                    }
                }
                UnlockQuestKind.UNLOCK_FULL_SILICON_RUNTIME -> {
                    val receipt = QuestEvidenceEvaluator.evaluateQuestEvidence(kind, baseSource)
                    if (!receipt.verified) return receipt
                    // V3: baseSource memoizes `readPrivacyLedger()` so this reuses the already-witnessed snapshot (0 extra writes).
                    val ledgerSnap = baseSource.readPrivacyLedger() ?: return receipt.copy(
                        verified = false,
                        receiptId = "",
                        errorDetail = "Native PrivacyLedger snapshot unavailable"
                    )
                    val loadedVerified = ledgerSnap.activeModels.firstOrNull { it.sha256Verified && it.loaded }
                        ?: return receipt.copy(
                            verified = false,
                            receiptId = "",
                            errorDetail = "No loaded SHA-256-verified GGUF model found in ledger"
                        )
                    if (modelsDir == null) {
                        return receipt.copy(
                            verified = false,
                            receiptId = "",
                            errorDetail = "Models directory unavailable for on-disk GGUF verification"
                        )
                    }
                    val candidateFile = File(modelsDir, File(loadedVerified.filename).name)
                    val inspected = OnDiskGgufInspection.inspect(
                        file = candidateFile,
                        expectedSha256Hex = loadedVerified.sha256.takeIf { it.length == 64 }
                    )
                    if (inspected.isVerifiedGgufPayload) {
                        receipt
                    } else {
                        receipt.copy(
                            verified = false,
                            receiptId = "",
                            errorDetail = "On-disk GGUF payload failed magic/SHA-256 inspection"
                        )
                    }
                }
                else -> QuestEvidenceEvaluator.evaluateQuestEvidence(kind, baseSource)
            }
        }
        const val SEED_27_WIDGETS_APP_ID = "seed-27-widgets"
        const val EXTRA_OPEN_HEALTH_DIAGNOSTICS = "open_health_diagnostics"
        const val EXTRA_OPEN_INVISIBLE_FORCES = "design.selfware.substrate.EXTRA_OPEN_INVISIBLE_FORCES"
        const val EXTRA_OPEN_SINGULARITY_JOURNEY = "open_singularity_journey"
        const val EXTRA_OPEN_MODEL_HEALTH = "open_model_health"
        const val EXTRA_OPEN_ENDPOINT_ENABLEMENT = "open_endpoint_enablement"
        const val EXTRA_OPEN_KALEIDO_DAY_NIGHT = "open_kaleido_day_night"
        const val EXTRA_KALEIDO_MODE = "kaleido_mode"
        const val EXTRA_OPEN_NANO_BANANA_WAIT = "open_nano_banana_wait"
        const val EXTRA_NANO_BANANA_SCENE = "nano_banana_scene"
        const val EXTRA_OPEN_SWIPE_ARCADE = "open_swipe_arcade"
        const val EXTRA_OPEN_TOP_CHARTS_WIDGETS = "open_top_charts_widgets"
        const val EXTRA_OPEN_PHI_META_AGENT = "open_phi_meta_agent"
        const val EXTRA_OPEN_SOVEREIGN_LAN_MESH = "open_sovereign_lan_mesh_studio"
        const val EXTRA_OPEN_SOVEREIGN_LAN_MESH_ALT = "open_sovereign_lan_mesh"
        const val EXTRA_OPEN_COMPOSABLE_STUDIO = "open_composable_studio"
        const val EXTRA_OPEN_CONTROL_PLANE = "selfware_open_control_plane"
        const val EXTRA_OPEN_MODELS_SHEET = "selfware_open_models_sheet"
        const val EXTRA_OPEN_PRIVACY_SHEET = "selfware_open_privacy_sheet"
        const val EXTRA_OPEN_STUDIO_ROUTE = "open_studio_route"
        const val EXTRA_APPEARANCE_MODE = "appearance_mode"

        private const val STATE_APPEARANCE_MODE = "sw_state_appearance_mode"
        private const val STATE_EXECUTION_MODE = "sw_state_execution_mode"
        private const val STATE_READ_ALOUD_ENABLED = "sw_state_read_aloud_enabled"
        private const val STATE_SHOW_CONTROL_PLANE = "sw_state_show_control_plane"
        private const val STATE_SHOW_HARDENED_MODELS = "sw_state_show_hardened_models"
        private const val STATE_SHOW_HARDENED_PRIVACY = "sw_state_show_hardened_privacy"
        private const val STATE_SHOW_HEALTH_SHEET = "sw_state_show_health_sheet"
        private const val STATE_SHOW_SINGULARITY_SHEET = "sw_state_show_singularity_sheet"
        private const val STATE_SHOW_MODEL_HEALTH_SHEET = "sw_state_show_model_health_sheet"
        private const val STATE_SHOW_ENDPOINT_STUDIO_SHEET = "sw_state_show_endpoint_studio_sheet"
        private const val STATE_TYPED_INSTRUCTION = "sw_state_typed_instruction"
        private const val STATE_ACTIVE_STUDIO_ROUTE = "sw_state_active_studio_route"

        internal fun isMutatingInstructionInSafeMode(instruction: String): Boolean {
            val lower = instruction.trim().lowercase(Locale.US)
            if (lower.isEmpty()) return false
            val mutatingPrefixes = listOf(
                "become ",
                "build ",
                "create ",
                "make ",
                "add ",
                "delete ",
                "remove ",
                "wipe ",
                "shred ",
                "edit ",
                "modify ",
                "update ",
                "change ",
                "restyle ",
                "rollback "
            )
            return mutatingPrefixes.any { lower.startsWith(it) }
        }

        internal fun computeRegularFileSha256Hex(file: File): String {
            val path = file.toPath()
            check(!Files.isSymbolicLink(path) && Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
                "Refusing to hash non-regular or symlink file: ${file.name}"
            }
            val digest = MessageDigest.getInstance("SHA-256")
            val buf = ByteArray(256 * 1024)
            Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS).use { input ->
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    digest.update(buf, 0, n)
                }
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }

        /**
         * Atomically stages [input] into a sibling `.stage-<uuid>.tmp` file, `fsync`s it,
         * verifies [expectedSha256Hex] when non-blank, and promotes onto [dst] via
         * `Files.move(..., REPLACE_EXISTING, ATOMIC_MOVE)` — NEVER deleting an existing [dst]
         * before replacement SHA-256 verification succeeds (`§4.3`).
         */
        internal fun stageAssetStreamAtomicallyWithSha256(
            input: InputStream,
            dst: File,
            expectedSha256Hex: String? = null
        ): String {
            val parent = dst.parentFile ?: error("Destination '${dst.path}' missing parent directory")
            parent.mkdirs()
            val parentPath = parent.toPath()
            val dstPath = dst.toPath()
            check(!Files.isSymbolicLink(parentPath) && !Files.isSymbolicLink(dstPath)) {
                "Refusing symbolic link during bundled model staging: ${dst.name}"
            }
            val tmp = File(parent, ".${dst.name}.stage-${UUID.randomUUID()}.tmp")
            val tmpPath = tmp.toPath()
            try {
                val digest = MessageDigest.getInstance("SHA-256")
                tmp.outputStream().use { out ->
                    val buf = ByteArray(256 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        digest.update(buf, 0, n)
                        out.write(buf, 0, n)
                    }
                    out.flush()
                }
                FileChannel.open(tmpPath, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS).use { ch ->
                    ch.force(true)
                }
                val computedSha = digest.digest().joinToString("") { "%02x".format(it) }
                val expected = expectedSha256Hex?.trim().orEmpty()
                if (expected.isNotEmpty() && !computedSha.equals(expected, ignoreCase = true)) {
                    throw SecurityException(
                        "Staged bundled asset '${dst.name}' SHA-256 mismatch ($computedSha != $expected); existing model preserved."
                    )
                }
                try {
                    Files.move(
                        tmpPath,
                        dstPath,
                        StandardCopyOption.REPLACE_EXISTING,
                        StandardCopyOption.ATOMIC_MOVE
                    )
                } catch (_: AtomicMoveNotSupportedException) {
                    Files.move(
                        tmpPath,
                        dstPath,
                        StandardCopyOption.REPLACE_EXISTING
                    )
                }
                return computedSha
            } finally {
                if (Files.exists(tmpPath, LinkOption.NOFOLLOW_LINKS)) {
                    runCatching { Files.deleteIfExists(tmpPath) }
                }
            }
        }

        internal fun dispatchUrgentLifecycleJni(
            rawHandle: Long,
            urgentLifecycleCode: Int,
            thermal: MobileThermalLevel
        ): Boolean = SelfwareCoreJni.notifyLifecycleUrgent(
            handle = rawHandle,
            lifecycleCode = urgentLifecycleCode,
            thermalCode = thermal.wireValue.toInt()
        )
        const val EXTRA_OPEN_LOADING_GALLERY = "open_loading_gallery"
        const val EXTRA_PREVIEW_LOADING_STYLE = "preview_loading_style"
        const val ROUTE_LOADING_GALLERY = "loading_gallery"

        internal fun resolveKaleidoModeExtra(raw: String?, defaultDark: Boolean = false): KaleidoEditionMode {
            val cleaned = raw?.trim()?.lowercase(Locale.US).orEmpty()
            return when {
                cleaned == "night" || cleaned == "nocturne_night" || cleaned == "nocturne" || cleaned == "dark" ->
                    KaleidoEditionMode.NOCTURNE_NIGHT
                cleaned == "day" || cleaned == "archival_day" || cleaned == "light" ->
                    KaleidoEditionMode.ARCHIVAL_DAY
                defaultDark -> KaleidoEditionMode.NOCTURNE_NIGHT
                else -> KaleidoEditionMode.ARCHIVAL_DAY
            }
        }

        internal fun resolveNanoBananaSceneExtra(raw: String?, defaultDark: Boolean = false): NanoBananaWaitScene {
            val cleaned = raw?.trim()?.lowercase(Locale.US).orEmpty()
            return when (cleaned) {
                "night", "astrolabe", "nocturne_astrolabe_fox_night", "dark" ->
                    NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT
                "prism", "hydration", "tensor_prism_chronograph" ->
                    NanoBananaWaitScene.TENSOR_PRISM_CHRONOGRAPH
                "day", "wax_press", "kaleido_fox_wax_press_day", "light" ->
                    NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
                else -> if (defaultDark) {
                    NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT
                } else {
                    NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
                }
            }
        }

        internal fun shouldOpenLoadingGalleryFromIntentExtras(
            openLoadingGalleryExtra: Boolean,
            studioRouteExtra: String?,
            previewStyleExtra: String?
        ): Boolean = openLoadingGalleryExtra ||
            studioRouteExtra?.trim()?.equals(ROUTE_LOADING_GALLERY, ignoreCase = true) == true ||
            SovereignLoadingCanvasStyle.fromWireId(previewStyleExtra) != null

        internal fun hasHydratableModelPayloads(modelsDir: File): Boolean {
            val files = modelsDir.listFiles() ?: return false
            val modelExts = setOf("gguf", "onnx", "onnx_data", "safetensors", "bin")
            return files.any { f -> f.isFile && f.extension.lowercase(Locale.US) in modelExts }
        }

        val VOICE_EXAMPLE_CHIPS = listOf(
            "Become a Pomodoro focus timer",
            "Become a private migraine tracker",
            "Become an encrypted expense log",
            "Become a daily habit checklist"
        )

        internal fun resolvePhiMood(
            isPrivacySheetOpen: Boolean,
            voiceState: VoiceGuideState,
            isMorphing: Boolean,
            morphStreamPreview: String,
            lastOperationSucceeded: Boolean,
            hasError: Boolean,
            activePeripheral: String? = null,
            isEureka: Boolean = false
        ): PhiMood = when {
            isPrivacySheetOpen -> PhiMood.GUARD
            voiceState is VoiceGuideState.Error || hasError -> PhiMood.ERROR
            isMorphing || voiceState is VoiceGuideState.BuildingMicroApp -> {
                val streamed = (voiceState as? VoiceGuideState.BuildingMicroApp)?.streamedTokens.orEmpty()
                if (morphStreamPreview.isNotEmpty() || streamed.isNotEmpty()) PhiMood.FLOW else PhiMood.EVOLVE
            }
            voiceState is VoiceGuideState.RoutingIntent -> PhiMood.THINKING
            voiceState is VoiceGuideState.Listening -> PhiMood.GREETING
            isEureka -> PhiMood.SPARK
            !activePeripheral.isNullOrBlank() -> PhiMood.CURIOUS
            voiceState is VoiceGuideState.Speaking || lastOperationSucceeded -> PhiMood.SUCCESS
            else -> PhiMood.IDLE
        }

        internal fun resolveMascotExpressionState(
            voiceState: VoiceGuideState,
            isMorphing: Boolean,
            lastOperationSucceeded: Boolean,
            hasError: Boolean,
            activePeripheral: String? = null,
            isEureka: Boolean = false
        ): MascotExpressionState = resolvePhiMood(
            isPrivacySheetOpen = false,
            voiceState = voiceState,
            isMorphing = isMorphing,
            morphStreamPreview = "",
            lastOperationSucceeded = lastOperationSucceeded,
            hasError = hasError,
            activePeripheral = activePeripheral,
            isEureka = isEureka
        ).toExpressionState(isListening = voiceState is VoiceGuideState.Listening)

        internal fun resolveDebuggableTestSeed(seed: String?, applicationFlags: Int): String? {
            if (!DeviceConditionBridge.isDebuggableFlags(applicationFlags)) return null
            return seed?.trim()?.takeIf { it.isNotEmpty() }
        }

        internal fun resolveControlPreviewIntentFlag(rawValue: Any?, applicationFlags: Int): Boolean {
            if (!DeviceConditionBridge.isDebuggableFlags(applicationFlags)) return false
            return when (rawValue) {
                is Boolean -> rawValue
                is String -> rawValue.trim().lowercase(Locale.US) in setOf("true", "1", "yes", "preview")
                is Number -> rawValue.toInt() != 0
                else -> false
            }
        }

        /**
         * Routes inbound `Intent.ACTION_SEND` (`text/plain`) share payloads through the local
         * `sw_mobile_airlock_sanitize_outbound_share` privacy airlock (`0 B` network egress).
         */
        internal fun sanitizeInboundSendPayload(
            action: String?,
            mimeType: String?,
            sharedText: String?,
            sharedSubject: String? = null
        ): AirlockShareReport? {
            if (action != Intent.ACTION_SEND) return null
            val normalizedMime = mimeType?.trim()?.lowercase(Locale.US).orEmpty()
            if (normalizedMime != "text/plain" && !normalizedMime.startsWith("text/plain;")) {
                return null
            }
            val body = sharedText?.trim().orEmpty()
            val subject = sharedSubject?.trim().orEmpty()
            val combined = when {
                subject.isNotEmpty() && body.isNotEmpty() -> "$subject — $body"
                body.isNotEmpty() -> body
                subject.isNotEmpty() -> subject
                else -> return null
            }
            return SelfwareCoreJni.sanitizeOutboundShare(
                text = combined,
                stripExif = true,
                stripUrlTrackers = true,
                scrubPii = true,
                blockOnSecrets = true
            )
        }

        internal fun build27WidgetSeedBundle(): MicroAppBundle {
            val json = """
                {
                  "app_id": "$SEED_27_WIDGETS_APP_ID",
                  "name": "28-Widget Parity Lab",
                  "version": 1,
                  "accent_hex": "#7C3AED",
                  "summary": "Deterministic 28-widget substrate fixture",
                  "state": { "notes": "Seeded local note", "audio_cues": "true", "severity": "6" },
                  "ui_tree": {
                    "id": "root",
                    "type": "VStack",
                    "children": [
                      {
                        "id": "sb1",
                        "type": "SearchBar",
                        "placeholder": "Search 28 widgets...",
                        "target_collection": "entries",
                        "filter_fields": ["title", "notes"]
                      },
                      {
                        "id": "chips1",
                        "type": "SuggestionChips",
                        "title": "Proactive Suggestions",
                        "source_key": "proactive_chips",
                        "max_chips": 3,
                        "action_id": "apply_chip"
                      },
                      {
                        "id": "tab1",
                        "type": "TabGroup",
                        "active_tab_id": "overview",
                        "tabs": [
                          {
                            "id": "overview",
                            "title": "Overview",
                            "icon": "dashboard",
                            "content": {
                              "id": "ov-stack",
                              "type": "VStack",
                              "children": [
                                {
                                  "id": "c1",
                                  "type": "Card",
                                  "title": "Telemetry Card",
                                  "children": [
                                    {
                                      "id": "gr1",
                                      "type": "Grid",
                                      "columns": 2,
                                      "children": [
                                        { "id": "txt1", "type": "Text", "text": "Zero-egress native substrate" },
                                        { "id": "md1", "type": "Markdown", "text": "**KV:** `RotatedQ4_0`" }
                                      ]
                                    },
                                    {
                                      "id": "h1",
                                      "type": "HStack",
                                      "children": [
                                        { "id": "m1", "type": "Metric", "title": "Focus Score", "value_key": "focus_score", "value": "94", "unit": "%" }
                                      ]
                                    },
                                    { "id": "pb1", "type": "ProgressBar", "label": "Daily Goal", "value_key": "daily_goal", "goal": 100, "value": "75", "unit": "%" }
                                  ]
                                },
                                {
                                  "id": "lc1",
                                  "type": "LineChart",
                                  "title": "Latency",
                                  "unit": "ms",
                                  "points": [
                                    { "label": "T1", "value": 18.0 },
                                    { "label": "T2", "value": 14.0 }
                                  ]
                                },
                                {
                                  "id": "bc1",
                                  "type": "BarChart",
                                  "title": "Daily Sessions",
                                  "collection": "entries",
                                  "x_field": "date",
                                  "y_field": "severity",
                                  "max_bars": 7
                                }
                              ]
                            }
                          },
                          {
                            "id": "alt",
                            "title": "Notes",
                            "icon": "history",
                            "content": { "id": "alt-txt", "type": "Text", "text": "Secondary tab content" }
                          }
                        ]
                      },
                      {
                        "id": "fm1",
                        "type": "Form",
                        "title": "Quick Log",
                        "action_id": "commit",
                        "children": [
                          { "id": "sl1", "type": "Slider", "label": "Severity", "field": "severity", "min": 1, "max": 10, "step": 1, "value": 6, "unit": "/10" },
                          { "id": "ni1", "type": "NumberInput", "label": "Dose", "field": "dose_mg", "placeholder": "200", "min": 0, "max": 2000, "step": 50, "unit": "mg" },
                          { "id": "sc1", "type": "SegmentedControl", "label": "Mode", "field": "mode", "options": ["Low", "Med", "High"], "selected": "Med" },
                          { "id": "dp1", "type": "DatePicker", "label": "Timestamp", "field": "logged_at", "include_time": true },
                          { "id": "ti1", "type": "TextInput", "title": "Notes", "state_key": "notes" },
                          { "id": "tg1", "type": "Toggle", "title": "Voice Cues", "state_key": "audio_cues" },
                          { "id": "bt1", "type": "Button", "title": "Save Entry", "action_id": "save" }
                        ]
                      },
                      {
                        "id": "chk1",
                        "type": "Checklist",
                        "title": "Daily Habits",
                        "collection": "habits",
                        "label_field": "label",
                        "checked_field": "done",
                        "toggle_action_id": "toggle_habit",
                        "add_action_id": "add_habit"
                      },
                      {
                        "id": "kb1",
                        "type": "KanbanBoard",
                        "title": "Sprint Board",
                        "collection": "tasks",
                        "title_field": "title",
                        "status_field": "status",
                        "columns": ["To Do", "In Progress", "Done"],
                        "move_action_id": "move_task",
                        "add_action_id": "add_task"
                      },
                      {
                        "id": "fc1",
                        "type": "FlashcardDeck",
                        "title": "FSRS-5 Review Deck",
                        "collection": "cards",
                        "front_field": "front",
                        "back_field": "back",
                        "stability_field": "stability_days",
                        "difficulty_field": "difficulty",
                        "due_field": "due_day",
                        "review_action_id": "review_card"
                      },
                      {
                        "id": "ls1",
                        "type": "List",
                        "title": "Recent Logs",
                        "items": [{ "id": "i1", "title": "Morning Check-In", "badge": "DONE" }]
                      },
                      {
                        "id": "tb1",
                        "type": "Table",
                        "title": "Metrics Table",
                        "columns": ["Metric", "Value"],
                        "rows": [["KV Cache", "RotatedQ4_0"]]
                      },
                      { "id": "tm1", "type": "Timer", "title": "Focus Timer", "duration_seconds": 60 },
                      { "id": "vp1", "type": "VoicePromptButton", "title": "Speak to Morph", "prompt": "Add hydration reminder" }
                    ]
                  }
                }
            """.trimIndent()
            val bundle = SelfwareJsonParser.parseMicroAppBundle(json)
            return bundle.copy(renderedState = build27WidgetSeedState())
        }

        internal fun build27WidgetSeedState(): RenderedAppState = RenderedAppState(
            appId = SEED_27_WIDGETS_APP_ID,
            version = 1,
            accentHex = "#7C3AED",
            activeTabId = "overview",
            metrics = mapOf("focus_score" to "94"),
            progress = mapOf("pb1" to 0.75, "daily_goal" to 0.75),
            collections = mapOf(
                "entries" to listOf(
                    mapOf("id" to "e1", "date" to "Mon", "severity" to 4, "title" to "Warmup"),
                    mapOf("id" to "e2", "date" to "Tue", "severity" to 7, "title" to "Deep Work")
                ),
                "habits" to listOf(
                    mapOf("id" to "h1", "label" to "Hydrate 2L", "done" to true),
                    mapOf("id" to "h2", "label" to "Evening Walk", "done" to false)
                ),
                "tasks" to listOf(
                    mapOf("id" to "t1", "title" to "Verify 28 Widgets", "status" to "To Do"),
                    mapOf("id" to "t2", "title" to "Audit Air-Gap", "status" to "In Progress")
                ),
                "cards" to listOf(
                    mapOf(
                        "id" to "c1",
                        "front" to "What is FWHT KV compression ratio?",
                        "back" to "3.56x with RotatedQ4_0",
                        "stability_days" to 2.5,
                        "difficulty" to 4.2,
                        "due_day" to "today"
                    ),
                    mapOf(
                        "id" to "c2",
                        "front" to "What does Air-Gap Hard Lock enforce?",
                        "back" to "0 B cloud egress verified by TrafficStats",
                        "stability_days" to 4.0,
                        "difficulty" to 3.8,
                        "due_day" to "tomorrow"
                    )
                )
            ),
            stateValues = mapOf(
                "proactive_chips" to listOf("Log Focus", "Review Cards", "Export Vault"),
                "notes" to "Seeded local note",
                "audio_cues" to true,
                "severity" to 6
            ),
            recordCounts = mapOf("entries" to 2, "habits" to 2, "tasks" to 2, "cards" to 2)
        )

        internal fun mapAndroidThermalStatus(status: Int): MobileThermalLevel = when {
            status < PowerManager.THERMAL_STATUS_NONE -> MobileThermalLevel.UNMEASURED
            status == PowerManager.THERMAL_STATUS_NONE ||
                status == PowerManager.THERMAL_STATUS_LIGHT -> MobileThermalLevel.NOMINAL
            status == PowerManager.THERMAL_STATUS_MODERATE -> MobileThermalLevel.SERIOUS
            status == PowerManager.THERMAL_STATUS_SEVERE -> MobileThermalLevel.SERIOUS
            else -> MobileThermalLevel.CRITICAL
        }

        internal const val AUTO_REDUCE_MOTION_RAM_CEILING_MB: Long = 4_500L

        internal const val MORPH_PHASE_PREFILL_LABEL: String =
            "Reading your request locally (prefill)..."
        internal const val MORPH_PHASE_STREAMING_LABEL: String =
            "Streaming local layout..."

        /**
         * Returns an honest on-device progress phase label while [isMorphing] is active so users
         * see reassuring prefill feedback during 10-30s prompt ingestion before switching to live
         * streaming status once tokens arrive.
         */
        internal fun resolveMorphProgressPhaseLabel(
            isMorphing: Boolean,
            streamedTokenCount: Int,
            morphStreamPreview: String
        ): String? {
            if (!isMorphing) return null
            val hasLiveChunks = streamedTokenCount > 0 || morphStreamPreview.isNotEmpty()
            return if (hasLiveChunks) MORPH_PHASE_STREAMING_LABEL else MORPH_PHASE_PREFILL_LABEL
        }

        /**
         * Automatically enables calm low-overdraw motion on system Reduce Motion, Android Go
         * (`isLowRamDevice`), `< 4.5 GiB` budget phones/tablets (e.g. 3.4 GiB Adreno 619
         * tablets), or `<= 6 GiB` entry-GPU SoCs (e.g. Helio G80 `MT6769`, Snapdragon 680/695
         * `SM6225`/`SM6375`, Exynos 850/1280) so continuous Hero animations never saturate
         * main-thread frame budgets even during the first 20 frames before runtime `FrameMetrics`
         * adaptive calm-mode latches.
         */
        internal const val VOICE_GUIDE_DEFER_INIT_MS: Long = 400L

        internal const val AUTO_REDUCE_MOTION_BUDGET_SOC_RAM_CEILING_MB: Long = 6_144L

        private val ENTRY_SLOW_GPU_SOC_MARKERS: List<String> = listOf(
            "mt6769", "mt6765", "mt6768", "mt6833", "mt6835", "mt6853",
            "helio g80", "helio g85", "helio g88", "helio g96",
            "dimensity 700", "dimensity 720",
            "sm6225", "sd 680", "snapdragon 680", "bengal",
            "sm6375", "sd 695", "snapdragon 695", "holi",
            "exynos 850", "s5e3830", "exynos 1280", "s5e8825",
            "sm-m32", "m326b", "sm-a13", "sm-a14", "sm-a23",
            "moto g", "nova 11 se"
        )

        internal fun buildHardwareHint(
            hardware: String?,
            board: String?,
            model: String?,
            device: String?
        ): String = listOfNotNull(hardware, board, model, device)
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .joinToString(" ")

        internal fun shouldEnableLowOverheadMotion(
            systemReduceMotion: Boolean,
            isLowRamDevice: Boolean,
            totalRamMb: Long?,
            socModel: String = "",
            hardware: String = ""
        ): Boolean {
            if (systemReduceMotion || isLowRamDevice) return true
            if (totalRamMb != null && totalRamMb in 1L until AUTO_REDUCE_MOTION_RAM_CEILING_MB) {
                return true
            }
            if (totalRamMb != null && totalRamMb in 1L..AUTO_REDUCE_MOTION_BUDGET_SOC_RAM_CEILING_MB) {
                val combined = "${socModel.trim()} ${hardware.trim()}".lowercase(Locale.US)
                if (combined.isNotBlank() && ENTRY_SLOW_GPU_SOC_MARKERS.any { combined.contains(it) }) {
                    return true
                }
            }
            return false
        }

        internal fun resolveSubstrateUnavailableMessage(
            jniLoaded: Boolean,
            jniLoadError: String?,
            clientInitError: String?
        ): String = when {
            !jniLoaded ->
                jniLoadError?.takeIf { it.isNotBlank() }?.let {
                    "Native libselfware_mobile.so failed to load: $it"
                } ?: "Native libselfware_mobile.so is not loaded."
            !clientInitError.isNullOrBlank() ->
                "Native substrate vault initialization failed: $clientInitError"
            else ->
                "Native Rust substrate is not initialized."
        }

        private val VALID_MICRO_APP_ID_REGEX = Regex("^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")

        internal data class PrivacyPairingCommittedState(
            val privacyMode: PrivacyMode,
            val airGapHardLock: Boolean,
            val sovereignLanPairingEnabled: Boolean,
            val pairedLanEndpoint: String? = null,
            val livePendingApprovals: List<MobilePendingApproval> = emptyList()
        )

        /**
         * Executes a privacy-mode or LAN-pairing transition transactionally (`P1 #8`):
         * commits [commitUiState] ONLY when [applyAttempt] succeeds, and invokes both
         * [rollbackToSnapshot] and [commitUiState] with [snapshot] on any failure.
         */
        internal suspend fun <T> executeTransactionalPrivacyOrPairingTransition(
            snapshot: PrivacyPairingCommittedState,
            applyAttempt: suspend () -> Pair<PrivacyPairingCommittedState, T>,
            rollbackToSnapshot: suspend (PrivacyPairingCommittedState) -> Unit,
            commitUiState: suspend (PrivacyPairingCommittedState) -> Unit
        ): Result<T> = try {
            val (nextState, value) = applyAttempt()
            commitUiState(nextState)
            Result.success(value)
        } catch (err: Throwable) {
            if (err is kotlinx.coroutines.CancellationException) {
                runCatching { rollbackToSnapshot(snapshot) }
                runCatching { commitUiState(snapshot) }
                throw err
            }
            runCatching { rollbackToSnapshot(snapshot) }
            runCatching { commitUiState(snapshot) }
            Result.failure(err)
        }

        internal fun isValidMicroAppId(appId: String?): Boolean {
            if (appId.isNullOrBlank()) return false
            val trimmed = appId.trim()
            if (trimmed != appId || trimmed.contains("..")) return false
            return VALID_MICRO_APP_ID_REGEX.matches(trimmed)
        }

        internal fun canCommitVoiceCommandStateMutation(result: VoiceCommandResult): Boolean {
            if (!result.ok || result.safetyAbstained) return false
            val bundleId = result.bundle?.appId
            if (bundleId != null && !isValidMicroAppId(bundleId)) return false
            val activeId = result.activeAppId
            if (activeId != null && !isValidMicroAppId(activeId)) return false
            if (bundleId != null && activeId != null && bundleId != activeId) return false
            val renderedId = result.renderedState?.appId
            if (renderedId != null && renderedId.isNotBlank()) {
                if (!isValidMicroAppId(renderedId)) return false
                val expectedId = bundleId ?: activeId
                if (expectedId != null && renderedId != expectedId) return false
            }
            return true
        }

        internal fun canCommitActionDispatchMutation(
            requestedAppId: String,
            activeAppId: String?,
            result: ActionDispatchResult
        ): Boolean {
            if (!result.ok) return false
            if (!isValidMicroAppId(requestedAppId) || !isValidMicroAppId(result.appId)) return false
            if (result.appId != requestedAppId) return false
            if (activeAppId != null && activeAppId != requestedAppId) return false
            val renderedId = result.renderedState.appId
            if (renderedId.isNotBlank() && (!isValidMicroAppId(renderedId) || renderedId != requestedAppId)) {
                return false
            }
            return true
        }

        private fun defaultEmptyLedger() = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = null,
            kvCacheBytes = null,
            kvCompressionRatio = null,
            vaultEncrypted = null,
            activeModels = emptyList()
        )
    }
}
