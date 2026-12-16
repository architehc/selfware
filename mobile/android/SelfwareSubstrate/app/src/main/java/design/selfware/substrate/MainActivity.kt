package design.selfware.substrate

import android.Manifest
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Color as AndroidColor
import android.net.TrafficStats
import android.os.Bundle
import android.os.PowerManager
import android.os.Process
import android.provider.Settings
import androidx.activity.ComponentActivity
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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.AndroidLocalVisionFastOcr
import design.selfware.substrate.bridge.AndroidOfflineSpeechRecognizer
import design.selfware.substrate.bridge.BiometricApprovalProofModel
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
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.VaultSecurityPayload
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.bridge.VisionContextDigest
import design.selfware.substrate.bridge.VoiceClarificationPayload
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.AmbientCurveBackdrop
import design.selfware.substrate.ui.AndroidBiometricGateManager
import design.selfware.substrate.ui.AutomationDataflowStudioScreen
import design.selfware.substrate.ui.ChainExecutionTimelineCard
import design.selfware.substrate.ui.ClarificationSheet
import design.selfware.substrate.ui.ComposableComponentLauncherCard
import design.selfware.substrate.ui.ComposableComponentStudioSheet
import design.selfware.substrate.ui.ComposableStudioConstants
import design.selfware.substrate.ui.ControlPlaneModalOverlay
import design.selfware.substrate.ui.CustomizeAppSheet
import design.selfware.substrate.ui.DeepAssistantAndMigrationsScreen
import design.selfware.substrate.ui.FloatingPhiOrbController
import design.selfware.substrate.ui.FloatingPhiOrbOverlay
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
import design.selfware.substrate.ui.SelfwareSubstrateTheme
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
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.max

class MainActivity : ComponentActivity(), ComponentCallbacks2 {

    private lateinit var modelsDir: File
    private lateinit var vaultDir: File
    private lateinit var keystoreManager: StrongBoxKeystoreManager
    private lateinit var biometricGateManager: AndroidBiometricGateManager
    private lateinit var voiceGuide: VoiceGuideManager
    private lateinit var offlineSpeechRecognizer: AndroidOfflineSpeechRecognizer
    private var powerManager: PowerManager? = null
    private var client by mutableStateOf<SelfwareSubstrateClient?>(null)

    private var apps by mutableStateOf<List<MicroAppBundle>>(emptyList())
    private var activeApp by mutableStateOf<MicroAppBundle?>(null)
    private var activeAppState by mutableStateOf<Map<String, String>>(emptyMap())
    private var activeRenderedState by mutableStateOf<RenderedAppState?>(null)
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
    private var strongBoxBacked by mutableStateOf(false)
    private var typedInstruction by mutableStateOf("")
    private var statusMessage by mutableStateOf<String?>(null)
    private var clientInitError by mutableStateOf<String?>(null)
    private var lastOperationSucceeded by mutableStateOf(false)
    private var lastOperationFailed by mutableStateOf(false)
    private var thermalLevel by mutableStateOf(MobileThermalLevel.NOMINAL)
    private var reduceMotionEnabled by mutableStateOf(false)
    private var ledger by mutableStateOf(defaultEmptyLedger())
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

    private val thermalListener = PowerManager.OnThermalStatusChangedListener { status ->
        val mapped = mapAndroidThermalStatus(status)
        thermalLevel = mapped
        client?.onLifecycleEvent(MobileLifecycleEvent.THERMAL_CHANGE, mapped)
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

        modelsDir = File(noBackupFilesDir, "models").apply { mkdirs() }
        stageBundledModelsFromAssetsIfPresent(modelsDir)
        vaultDir = File(noBackupFilesDir, "vault").apply { mkdirs() }
        keystoreManager = StrongBoxKeystoreManager(this)
        biometricGateManager = AndroidBiometricGateManager(this, keystoreManager)
        strongBoxBacked = keystoreManager.isStrongBoxSupportedByDevice
        reduceMotionEnabled = readSystemReduceMotion()

        voiceGuide = VoiceGuideManager(this) { transcript ->
            handleInstruction(transcript)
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

        powerManager = getSystemService(Context.POWER_SERVICE) as? PowerManager
        powerManager?.let { pm ->
            thermalLevel = mapAndroidThermalStatus(pm.currentThermalStatus)
            pm.addThermalStatusListener(mainExecutor, thermalListener)
        }

        initializeClient(PrivacyMode.SOVEREIGN_DEVICE_ONLY)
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
            initialSwipeArcadeMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE))
            showSwipeArcadeSheet = true
        }
        if (requestedTopChartsInit) {
            initialTopChartsMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE))
            showTopChartsSheet = true
        }
        if (requestedPhiMetaInit) {
            initialPhiMetaMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE))
            showPhiMetaAgentSheet = true
        }
        if (requestedSovereignLanMeshInit) {
            initialSovereignLanMeshMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE))
            showSovereignLanMeshSheet = true
        }
        if (requestedComposableStudioInit) {
            initialComposableStudioMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE))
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
            initialKaleidoMode = resolveKaleidoModeExtra(intent?.getStringExtra(EXTRA_KALEIDO_MODE))
            showKaleidoDayNightSheet = true
        }
        if (intent?.getBooleanExtra(EXTRA_OPEN_NANO_BANANA_WAIT, false) == true ||
            !intent?.getStringExtra(EXTRA_NANO_BANANA_SCENE).isNullOrBlank()
        ) {
            initialNanoBananaScene = resolveNanoBananaSceneExtra(intent?.getStringExtra(EXTRA_NANO_BANANA_SCENE))
            showNanoBananaWaitSheet = true
        }
        UnifiedStudioRoute.fromWireId(intent?.getStringExtra(EXTRA_OPEN_STUDIO_ROUTE))?.let { route ->
            activeStudioRoute = route
        }
        applyLoadingGalleryIntent(intent)

        setContent {
            val dynamicHex = activeRenderedState?.accentHex ?: activeApp?.accentHex
            SelfwareSubstrateTheme(accentHex = dynamicHex) {
                Box(modifier = Modifier.fillMaxSize()) {
                    SubstrateFullscreenRoot()
                    if (showHealthDiagnosticsSheet) {
                        HealthDiagnosticsScreen(
                            client = client,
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
                            trimResetTrigger = healthTrimResetGeneration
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
                                onApplyPatchJson = { appId, patchJson ->
                                    applyDirectCustomization(appId, patchJson)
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
                                .getOrDefault(if (strongBoxBacked) "STRONGBOX" else "TRUSTED_ENVIRONMENT")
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
                                    LiveUiSculptorSheet(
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
                            reduceMotion = reduceMotionEnabled || isThermalThrottled,
                            zeroEgressVerified = airGapHardLock && ledger.cloudBytesSent == 0L,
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
                        SovereignSingularityJourneySheet(
                            reduceMotion = isThermalThrottled,
                            onClose = { showSingularityJourneySheet = false }
                        )
                    }

                    // 10-Axis Model Doctor & Safety Passports Overlay
                    BackHandler(enabled = showModelHealthSheet) {
                        showModelHealthSheet = false
                    }
                    if (showModelHealthSheet) {
                        SovereignModelHealthSheet(
                            reduceMotion = isThermalThrottled,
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
                                reduceMotion = reduceMotionEnabled || isThermalThrottled,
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
                                reduceMotionOverride = if (reduceMotionEnabled) true else null,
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

                    // Wave 18: Hardened Control Plane Overlay (Pass A-C + P0 #2/#3/#4 + P1 #5)
                    BackHandler(enabled = showControlPlaneSheet) {
                        showControlPlaneSheet = false
                    }
                    ControlPlaneModalOverlay(
                        visible = showControlPlaneSheet,
                        airGapHardLock = airGapHardLock,
                        onClose = { showControlPlaneSheet = false },
                        initialLiveApprovals = listOf(DEFAULT_HARDENED_LIVE_GATE_APPROVAL)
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
                        val liveUidTx = remember(airGapHardLock, ledger) {
                            TrafficStats.getUidTxBytes(Process.myUid())
                        }
                        val activeTransfers = AirGapTransferPolicyController.global.activeCount
                        val honestAirGapZero =
                            airGapHardLock &&
                                ledger.cloudBytesSent == 0L &&
                                liveUidTx >= 0L &&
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
                                            text = if (honestAirGapZero) {
                                                "AIR-GAP 0 B OK · active_transfers=$activeTransfers"
                                            } else if (liveUidTx < 0L) {
                                                "TrafficStats UNSUPPORTED · active_transfers=$activeTransfers"
                                            } else {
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
                                    onRefresh = { verifyPrivacyAirlock() },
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

    override fun onStart() {
        super.onStart()
        reduceMotionEnabled = readSystemReduceMotion()
        client?.onLifecycleEvent(MobileLifecycleEvent.FOREGROUND, thermalLevel)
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
        super.onStop()
        voiceGuide.cancel()
        offlineSpeechRecognizer.cancel()
        offlineDictationActive = false
        val activeClient = client
        val currentThermal = thermalLevel
        lifecycleScope.launch(Dispatchers.Default) {
            activeClient?.notifyLifecycleUrgent(MobileLifecycleEvent.MEMORY_WARNING, currentThermal)
            activeClient?.cancelActiveOperation()
        }
        client?.onLifecycleEvent(MobileLifecycleEvent.BACKGROUND, thermalLevel)
        clearBurnableConfidantUiStateIfActive()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) {
            client?.onLifecycleEvent(MobileLifecycleEvent.MEMORY_WARNING, thermalLevel)
            clearBurnableConfidantUiStateIfActive()
            healthTrimResetGeneration++
            statusMessage = "Android onTrimMemory($level) triggered; notified Rust core to trim KV cache."
        }
    }

    override fun onDestroy() {
        kvReuseRelaxJob?.cancel()
        powerManager?.removeThermalStatusListener(thermalListener)
        offlineSpeechRecognizer.destroy()
        voiceGuide.shutdown()
        client?.close()
        client = null
        super.onDestroy()
    }

    private fun readSystemReduceMotion(): Boolean = runCatching {
        Settings.Global.getFloat(contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }.getOrDefault(false)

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
        val calmMode = reduceMotionEnabled || isThermalThrottled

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
                                    Icon(
                                        imageVector = Icons.Default.Shield,
                                        contentDescription = null,
                                        tint = HonestStatusLevel.VERIFIED.textColor(),
                                        modifier = Modifier.size(16.dp)
                                    )
                                    Text(
                                        text = "HAL FIREWALL ACTIVE · WEBVIEW / TEL / SMS / QR BLOCKED · 0 B CLOUD",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = HonestStatusLevel.VERIFIED.textColor(),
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
                            SubstrateRenderer(
                                bundle = currentBundle,
                                renderedState = activeRenderedState,
                                inferenceMode = if (isNeuralLiveActive) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC,
                                computeBackend = modelsReport?.backend,
                                reduceMotion = reduceMotionEnabled,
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
                    val activeWaitingContext = SovereignLoadingRouter.resolveActiveContext(
                        isHydratingModels = isHydratingModels,
                        isVoiceCommandRunning = isVoiceCommandRunning,
                        isPqSigningOrExporting = isPqSigningOrExporting,
                        isVerifyingFormalAirlock = isVerifyingFormalAirlock,
                        isVisionOrSensorCapturing = isVisionOrSensorCapturing,
                        isAppBuildingOrMigrating = isAppBuildingOrMigrating,
                        activePrompt = morphPrompt.takeIf { it.isNotBlank() },
                        detailSubtitle = activeWaitingDetail,
                        loadedMiB = modelHydrationLoadedMiB,
                        totalMiB = modelHydrationTotalMiB,
                        zeroEgressVerified = airGapHardLock && ledger.cloudBytesSent == 0L,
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
                                        val morphFlowyContext = activeWaitingContext ?: SovereignLoadingRouter.contextFor(
                                            phase = SovereignRuntimeWaitingPhase.VOICE_THINKING_MORPH,
                                            subtitle = morphPrompt.takeIf { it.isNotBlank() }?.let {
                                                "Morphing \"$it\" strictly on-device (FunctionGemma + LFM3)."
                                            },
                                            zeroEgressVerified = airGapHardLock && ledger.cloudBytesSent == 0L,
                                            isCancellable = true
                                        )
                                        SovereignFlowyLoadingScreen(
                                            context = morphFlowyContext,
                                            reduceMotion = calmMode,
                                            compact = true,
                                            scrollable = false,
                                            onCancel = { voiceGuide.cancel() }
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
                                        { voiceGuide.cancel() }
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
                        reduceMotion = reduceMotionEnabled,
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
                            activeApp = null
                            activeRenderedState = null
                            activeAppState = emptyMap()
                            lastOperationSucceeded = false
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
                            PrivacyLedgerScreen(
                                ledger = ledger,
                                airGapHardLock = airGapHardLock,
                                sovereignLanPairingEnabled = sovereignLanPairingEnabled,
                                strongBoxBacked = strongBoxBacked,
                                onRefresh = { verifyPrivacyAirlock() },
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
                                    }
                                    refreshFromCore()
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
                "Morphing \"${voiceState.instruction}\" on-device..."
            is VoiceGuideState.Speaking ->
                voiceState.reply
            is VoiceGuideState.Error ->
                voiceState.message
            is VoiceGuideState.UnavailableOnDevice ->
                "Tap a starter below or open Morph / Type from the Phi Orb."
            VoiceGuideState.Idle -> if (isMorphing) {
                "Morphing \"$morphPrompt\" locally..."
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
                FlowRow(
                    modifier = Modifier
                        .fillMaxWidth()
                        .statusBarsPadding(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    HonestStatusBadge(
                        if (airGapHardLock) "AIR-GAP · 0 B CLOUD" else "LOCAL LAN ENABLED",
                        if (airGapHardLock) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    PhiStatusPill(
                        mood = phiMood,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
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
                        reduceMotion = reduceMotionEnabled,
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
                        HonestStatusBadge("P0/P1", HonestStatusLevel.VERIFIED)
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
                                    text = "MedGemma 2 E4B · 0 B Cloud · Burn or Encrypted Timeline",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary,
                                    maxLines = if (stackHomeCardBadges) 3 else 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            if (!stackHomeCardBadges) {
                                HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
                            }
                        }
                        if (stackHomeCardBadges) {
                            HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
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
                                HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
                            }
                        }
                        if (stackHomeCardBadges) {
                            HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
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
                            initialKaleidoMode = KaleidoEditionMode.ARCHIVAL_DAY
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
                            HonestStatusBadge("AAA E-INK", HonestStatusLevel.VERIFIED)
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
                            initialNanoBananaScene = NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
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
                            HonestStatusBadge("120 HZ", HonestStatusLevel.VERIFIED)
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
                            initialSwipeArcadeMode = KaleidoEditionMode.ARCHIVAL_DAY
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
                            HonestStatusBadge("8 APPS", HonestStatusLevel.VERIFIED)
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
                            initialTopChartsMode = KaleidoEditionMode.ARCHIVAL_DAY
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
                            HonestStatusBadge("16 APPS", HonestStatusLevel.VERIFIED)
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
                            initialPhiMetaMode = KaleidoEditionMode.ARCHIVAL_DAY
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
                            HonestStatusBadge("LEAN #35", HonestStatusLevel.VERIFIED)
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
                            initialSovereignLanMeshMode = KaleidoEditionMode.ARCHIVAL_DAY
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
                            HonestStatusBadge("0 B WAN", HonestStatusLevel.VERIFIED)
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
                        initialComposableStudioMode = KaleidoEditionMode.ARCHIVAL_DAY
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
                                            HonestStatusBadge("HAL FIREWALL", HonestStatusLevel.VERIFIED)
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

                statusMessage?.let { msg ->
                    Text(
                        text = msg,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        color = if (lastOperationFailed) HonestStatusLevel.BLOCKED.textColor() else SelfwareColors.TextSecondary
                    )
                }
            }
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
                    color = if (isLocalPcmOnly) HonestStatusLevel.VERIFIED.textColor() else bannerAccentInk,
                    modifier = Modifier.weight(1f)
                )
            }
            is VoiceGuideState.RoutingIntent -> Text(
                text = "Routing locally (FunctionGemma 270M): \"${voiceState.transcript}\"",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = HonestStatusLevel.INFO.textColor()
            )
            is VoiceGuideState.BuildingMicroApp -> Text(
                text = "Morphing ui.json (LFM3-1.7B): ${voiceState.streamedTokens.takeLast(64)}",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = accessibleAccentInk(
                    accent = SelfwareColors.Accent,
                    background = SelfwareColors.PanelAlt,
                    isDark = SelfwareColors.IsDark
                )
            )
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

    private fun selectApp(bundle: MicroAppBundle) {
        activeApp = bundle
        val rendered = bundle.renderedState
        activeRenderedState = rendered
        activeAppState = if (rendered != null) {
            bundle.state + rendered.stringStateValues
        } else {
            bundle.state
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
            val report = AndroidLocalVisionFastOcr.analyzeBitmap(
                bitmap = bitmap,
                captureKind = captureKind,
                extractedOcrText = extractedOcrText
            )
            lastVisionAnalysis = report
            pendingVisionDigest = report.digest
            statusMessage = if (report.injectionDetected) {
                "Local Vision OCR flagged untrusted injection pattern; quarantined in <UNTRUSTED_VISION_OCR> (0 B cloud)."
            } else {
                "Attached local Vision fast_ocr_layout digest (${report.metrics.widthPx}x${report.metrics.heightPx}, contrast=${String.format(Locale.US, "%.1f", report.metrics.contrastRatio)}, overflow=${report.metrics.overflowEdge}, 0 B cloud)."
            }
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

    private fun handleUiPrivacyModeChanged(nextMode: PrivacyMode) {
        when {
            nextMode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING -> {
                AirGapTransferPolicyController.global.setAirGapMode(
                    hardLock = false,
                    allowDownloadsOrLan = true
                )
                initializeClient(nextMode, forceAirGapLocked = false)
            }
            airGapHardLock && !AirGapTransferPolicyController.global.isHardLocked -> {
                // User explicitly toggled Air-Gap Hard Lock OFF to unlock local LAN / pinned download window.
                initializeClient(nextMode, forceAirGapLocked = false)
            }
            else -> {
                AirGapTransferPolicyController.global.setAirGapMode(
                    hardLock = true,
                    allowDownloadsOrLan = false
                )
                initializeClient(PrivacyMode.SOVEREIGN_DEVICE_ONLY, forceAirGapLocked = true)
            }
        }
    }

    private fun initializeClient(
        mode: PrivacyMode,
        forceAirGapLocked: Boolean = (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
    ) {
        airGapHardLock = forceAirGapLocked
        sovereignLanPairingEnabled = !forceAirGapLocked && (mode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
        client?.close()
        client = null
        try {
            val nextClient = SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = mode,
                maxContext = 4096,
                kvPrecision = KvPrecision.ROTATED_Q4_0
            )
            strongBoxBacked = nextClient.strongBoxBacked
            client = nextClient
            personaProfiles = runCatching { nextClient.listPersonas() }.getOrDefault(SelfwarePersonaFallback.profiles)
            runCatching { nextClient.setPersona(activePersona) }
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

    internal fun isSubstrateClientReadyForTest(): Boolean =
        client != null && !lastOperationFailed && clientInitError == null

    /**
     * Stages any pre-bundled FunctionGemma router payloads embedded under `assets/models/`
     * (staged by `scripts/stage_bundled_functiongemma.sh` with `noCompress` in Gradle) into
     * `noBackupFilesDir/models/` via atomic temp-file rename so Rust `load_models_from_dir`
     * verifies and loads FunctionGemma on first launch with zero network access.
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
        for (name in entries) {
            if (name !in allowedNames) continue
            val dst = File(targetDir, name)
            val assetSize = runCatching {
                assets.openFd("models/$name").use { it.length }
            }.getOrDefault(-1L)
            if (dst.isFile && assetSize > 0L && dst.length() == assetSize) continue
            val tmp = File(targetDir, ".$name.stage.tmp")
            runCatching {
                assets.open("models/$name").use { input ->
                    tmp.outputStream().use { output ->
                        input.copyTo(output, bufferSize = 256 * 1024)
                    }
                }
                if (dst.exists()) dst.delete()
                if (!tmp.renameTo(dst)) {
                    tmp.copyTo(dst, overwrite = true)
                    tmp.delete()
                }
            }.onFailure {
                tmp.delete()
            }
        }
    }

    private fun loadLocalModels(explicitReload: Boolean = false) {
        val activeClient = client ?: return
        val shouldSurfaceCanvas = explicitReload || hasHydratableModelPayloads(modelsDir)
        if (shouldSurfaceCanvas) {
            isHydratingModels = true
            modelHydrationLoadedMiB = null
            modelHydrationTotalMiB = null
        }
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val report = activeClient.loadModels(modelsDir)
                val updatedLedger = runCatching { activeClient.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    isHydratingModels = false
                    modelHydrationLoadedMiB = null
                    modelHydrationTotalMiB = null
                    modelsReport = report
                    inferenceMode = if (report.isNeuralLiveReady) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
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
        val appContext = applicationContext ?: this
        val scopeAppId = selectedPermissionAppId
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Verifying 0 B cloud egress ledger & peripheral zero-trust airlock..."
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                runCatching { activeClient.syncPeripheralInventory(appContext) }
                val currentLedger = activeClient.privacyLedger()
                val toggles = runCatching { activeClient.getInterfaceToggles(scopeAppId) }.getOrNull()
                val prompt = runCatching { activeClient.buildDevicePromptForContext(appContext, scopeAppId) }.getOrNull()
                withContext(Dispatchers.Main) {
                    ledger = currentLedger
                    if (toggles != null && toggles.ok) {
                        interfaceToggles = toggles.interfaces
                    }
                    if (prompt != null && prompt.ok) {
                        devicePromptPreview = prompt
                    }
                    isVerifyingFormalAirlock = false
                    activeWaitingDetail = null
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    isVerifyingFormalAirlock = false
                    activeWaitingDetail = null
                    statusMessage = err.message
                }
            }
        }
    }

    private fun refreshFromCore() {
        val activeClient = client ?: return
        val appContext = applicationContext ?: this
        val scopeAppId = selectedPermissionAppId
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                runCatching { activeClient.syncPeripheralInventory(appContext) }
                val loadedApps = activeClient.listMicroApps()
                val workspacesReport = runCatching { activeClient.listWorkspaces() }.getOrNull()
                val currentLedger = activeClient.privacyLedger()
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
                        .put("thermal_state", override.optString("thermal_state", "nominal"))
                    activeClient.selectClinicalModelTier(tierProbe.toString())
                }.getOrNull()
                withContext(Dispatchers.Main) {
                    apps = loadedApps
                    workspacesReport?.let { wsRep ->
                        if (wsRep.ok) {
                            activeWorkspaceId = wsRep.activeWorkspaceId
                                ?: wsRep.workspaces.firstOrNull { it.isActive }?.workspaceId
                                ?: wsRep.workspaces.firstOrNull()?.workspaceId
                        }
                    }
                    activeApp?.let { current ->
                        loadedApps.firstOrNull { it.appId == current.appId }?.let { selectApp(it) }
                    }
                    ledger = currentLedger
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

    private fun buildUxContextJson(): String = JSONObject().apply {
        activeApp?.let { app ->
            put("active_app_id", app.appId)
            put("active_app_name", app.name)
            put("active_app_version", app.version)
        }
        activeWorkspaceId?.let { put("active_workspace_id", it) }
        put("installed_app_count", apps.size)
        put("air_gap_hard_lock", airGapHardLock)
        val isDarkUi = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
        put("dark_mode", isDarkUi)
        put("thermal_level", thermalLevel.label.lowercase(Locale.US))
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
                        voiceGuide.speakLocalReply(msg)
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
                    voiceGuide.speakLocalReply("Rolled back chained changes to pre-chain snapshot.")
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
        visionDigestOverride: VisionContextDigest? = null
    ) {
        val trimmed = instruction.trim()
        if (trimmed.isEmpty()) return
        val activeClient = client ?: run {
            lastOperationFailed = true
            statusMessage = resolveSubstrateUnavailableMessage(
                jniLoaded = SelfwareCoreJni.isLoaded,
                jniLoadError = SelfwareCoreJni.loadError,
                clientInitError = clientInitError
            )
            return
        }

        lastVoiceTranscript = trimmed
        statusMessage = null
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
        voiceGuide.speakBackgroundProgress(speakableAck, maxWords = 24)
        val currentAppId = activeApp?.appId
        val currentWsId = activeWorkspaceId
        val uxContextJson = buildUxContextJson()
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
                    acc.append(token)
                    val snapshot = acc.toString()
                    val count = tokenCounter.incrementAndGet()
                    voiceGuide.reportBuildingProgress(trimmed, snapshot)
                    runOnUiThread {
                        morphStreamPreview = snapshot
                        streamedTokenCount = count
                    }
                    true
                }
                val updatedList = runCatching { activeClient.listMicroApps() }.getOrDefault(emptyList())
                val updatedLedger = result.privacyLedger ?: runCatching { activeClient.privacyLedger() }.getOrNull()

                withContext(Dispatchers.Main) {
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    if (wasPendingReinit && !healthWipePendingReinit) {
                        loadLocalModels()
                    }
                    isMorphing = false
                    inferenceMode = result.inferenceMode
                    lastTimingsMs = result.timingsMs
                    if (result.generatedTokens > 0) {
                        streamedTokenCount = max(streamedTokenCount, result.generatedTokens)
                    }
                    triggerKvReusePulse(result.reusedPrefixTokens)
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                    }

                    // 1. Fail-closed safety abstention (OCR phishing / airlock violation / layout lock)
                    if (result.safetyAbstained) {
                        lastOperationSucceeded = false
                        lastOperationFailed = true
                        val refusal = result.abstainedReason
                            ?: result.spokenReply.ifBlank { "Request refused by local safety policy (0 B cloud)." }
                        statusMessage = refusal
                        voiceGuide.speakLocalReply(refusal)
                        return@withContext
                    }

                    lastOperationSucceeded = result.ok
                    lastOperationFailed = !result.ok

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
                    voiceGuide.speakLocalReply(spoken)
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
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

    private fun applyClarificationOption(
        prompt: ClarificationPromptModel,
        option: ClarificationOptionModel
    ) {
        val activeClient = client ?: return
        activeClarification = null
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Unfolding micro-app adjustment: ${option.label}..."
        lifecycleScope.launch(Dispatchers.IO) {
            runCatching {
                activeClient.applyClarification(
                    appId = prompt.appId,
                    domain = prompt.domain,
                    choiceId = option.id
                )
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
        val activeClient = client ?: run {
            lastOperationFailed = true
            statusMessage = resolveSubstrateUnavailableMessage(
                jniLoaded = SelfwareCoreJni.isLoaded,
                jniLoadError = SelfwareCoreJni.loadError,
                clientInitError = clientInitError
            )
            return
        }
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
                val result = activeClient.dispatchAction(
                    appId = appId,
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
                        voiceGuide.speakLocalReply(reply)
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
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message
                }
            }
        }
    }

    private fun applyDirectCustomization(appId: String, patchJson: String): String? {
        val activeClient = client ?: return "Native Selfware core handle unavailable."
        return try {
            val resp = activeClient.editMicroAppDirectJson(appId, patchJson)
            if (!resp.optBoolean("ok", false)) {
                val msg = resp.optString("error", "Direct customization failed")
                lastOperationSucceeded = false
                lastOperationFailed = true
                statusMessage = msg
                return msg
            }
            val updated = activeClient.getMicroApp(appId)
            val updatedList = activeClient.listMicroApps()
            lastOperationSucceeded = true
            lastOperationFailed = false
            apps = updatedList
            selectApp(updated)
            statusMessage = "Customized ${updated.name} -> v${updated.version} (<2ms, 0 B egress)"
            null
        } catch (err: Exception) {
            lastOperationSucceeded = false
            lastOperationFailed = true
            statusMessage = err.message
            err.message ?: "Direct customization failed"
        }
    }

    private fun rollbackApp(appId: String) {
        val activeClient = client ?: return
        val wasPendingReinit = healthWipePendingReinit
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Unfolding previous verified micro-app snapshot..."
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val reverted = activeClient.rollbackMicroApp(appId)
                val updatedList = activeClient.listMicroApps()
                withContext(Dispatchers.Main) {
                    isAppBuildingOrMigrating = false
                    activeWaitingDetail = null
                    healthWipePendingReinit = activeClient.vaultWipedPendingReinit
                    strongBoxBacked = activeClient.strongBoxBacked
                    if (wasPendingReinit && !healthWipePendingReinit) {
                        loadLocalModels()
                    }
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    apps = updatedList
                    selectApp(reverted)
                    voiceGuide.speakLocalReply("Rolled back ${reverted.name} to version ${reverted.version}.")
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

    private fun handleHealthCryptographicWipeCompleted() {
        healthWipePendingReinit = true
        apps = emptyList()
        activeApp = null
        activeAppState = emptyMap()
        activeRenderedState = null
        ledger = defaultEmptyLedger()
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

    companion object {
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

        private const val HARDENED_GATE_DIFF_PREVIEW = """@@ -41,4 +41,4 @@
-    conn.instanceFollowRedirects = true
-    val hostOk = url.host.endsWith(".local")
+    conn.instanceFollowRedirects = false // P0 #4 zero-redirect pinned IP
+    val pinned = SovereignLanChannelValidator.resolveAndPinEndpoint(url)"""

        internal val DEFAULT_HARDENED_LIVE_GATE_APPROVAL = MobilePendingApproval(
            approvalId = "appr_live_gate_01",
            toolName = "file_edit",
            riskLabel = "[remote gate · non-sandbox]",
            summary = "Enforce resolved-IP LAN pinning & hardware-signed approval receipt",
            diffOrPreview = HARDENED_GATE_DIFF_PREVIEW,
            payloadSha256 = SovereignLanChannelValidator.computeApprovalPayloadSha256(
                "file_edit",
                HARDENED_GATE_DIFF_PREVIEW
            ),
            serverNonce = "a9f8e7d6c5b4a3928171615141312110",
            isLocalPreview = false
        )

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

        internal fun resolveKaleidoModeExtra(raw: String?): KaleidoEditionMode {
            val cleaned = raw?.trim()?.lowercase(Locale.US).orEmpty()
            return if (cleaned == "night" || cleaned == "nocturne_night" || cleaned == "nocturne") {
                KaleidoEditionMode.NOCTURNE_NIGHT
            } else {
                KaleidoEditionMode.ARCHIVAL_DAY
            }
        }

        internal fun resolveNanoBananaSceneExtra(raw: String?): NanoBananaWaitScene {
            val cleaned = raw?.trim()?.lowercase(Locale.US).orEmpty()
            return when (cleaned) {
                "night", "astrolabe", "nocturne_astrolabe_fox_night" ->
                    NanoBananaWaitScene.NOCTURNE_ASTROLABE_FOX_NIGHT
                "prism", "hydration", "tensor_prism_chronograph" ->
                    NanoBananaWaitScene.TENSOR_PRISM_CHRONOGRAPH
                else ->
                    NanoBananaWaitScene.KALEIDO_FOX_WAX_PRESS_DAY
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

        internal fun mapAndroidThermalStatus(status: Int): MobileThermalLevel = when (status) {
            PowerManager.THERMAL_STATUS_NONE,
            PowerManager.THERMAL_STATUS_LIGHT -> MobileThermalLevel.NOMINAL
            PowerManager.THERMAL_STATUS_MODERATE -> MobileThermalLevel.FAIR
            PowerManager.THERMAL_STATUS_SEVERE -> MobileThermalLevel.SERIOUS
            else -> MobileThermalLevel.CRITICAL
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

        private fun defaultEmptyLedger() = PrivacyLedger(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            airGapLocked = true,
            cloudBytesSent = 0L,
            lanBytesSent = 0L,
            kvPrecision = KvPrecision.ROTATED_Q4_0,
            kvCacheBytes = 0L,
            kvCompressionRatio = 3.56,
            vaultEncrypted = true,
            activeModels = emptyList()
        )
    }
}
