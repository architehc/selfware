package design.selfware.substrate

import android.Manifest
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.fragment.app.FragmentActivity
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
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Widgets
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirlockShareReport
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.JepaPredictionReport
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.TransactionalDecisionOutcome
import design.selfware.substrate.bridge.WidgetOperationFence
import design.selfware.substrate.ui.ControlPlaneBudgetTelemetry
import design.selfware.substrate.ui.ControlPlaneScreen
import design.selfware.substrate.ui.EXTRA_CONTROL_PREVIEW_MODE
import design.selfware.substrate.ui.FrostCheckpointEntry
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.JepaNextStepChipsBar
import design.selfware.substrate.ui.LiquidSubstrateMotion
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelManagerScreen
import design.selfware.substrate.ui.PhiMascot
import design.selfware.substrate.ui.PhiMascotSize
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiStatusPill
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PrivacyLedgerScreen
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareHaptics
import design.selfware.substrate.ui.SelfwareMetrics
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SelfwareTypography
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.ui.TraceStepState
import design.selfware.substrate.ui.m3TouchTarget
import design.selfware.substrate.ui.parseHexColorOrAmber
import design.selfware.substrate.ui.resolveHeroAirGapBadge
import design.selfware.substrate.voice.PcmSpectrumAnalyzer
import design.selfware.substrate.voice.VoiceCaptureMode
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.charset.StandardCharsets
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.max

class MainActivity : FragmentActivity(), ComponentCallbacks2 {

    private lateinit var modelsDir: File
    private lateinit var vaultDir: File
    private lateinit var keystoreManager: StrongBoxKeystoreManager
    private lateinit var voiceGuide: VoiceGuideManager
    internal lateinit var deviceConditionBridge: DeviceConditionBridge
    private var powerManager: PowerManager? = null
    @Volatile
    private var client: SelfwareSubstrateClient? = null
    @Volatile
    private var deviceMeshClient: DeviceMeshHubClient? = null
    private val clientInitMutex = Mutex()
    private val opGenerationCounter = AtomicLong(1L)

    private var selectedTab by mutableIntStateOf(0)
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
    private var lastOperationSucceeded by mutableStateOf(false)
    private var lastOperationFailed by mutableStateOf(false)
    private var thermalLevel by mutableStateOf(MobileThermalLevel.UNMEASURED)
    private var reduceMotionEnabled by mutableStateOf(false)
    private var ledger by mutableStateOf(defaultEmptyLedger())
    private var ledgerMeasuredFromCore by mutableStateOf(false)
    private var jepaReport by mutableStateOf<JepaPredictionReport?>(null)
    private var pairedLanEndpoint by mutableStateOf<String?>(null)
    private var livePendingApprovals by mutableStateOf<List<MobilePendingApproval>>(emptyList())
    private var controlPreviewSandboxMode by mutableStateOf(false)

    private var pendingVoiceSeedPrompt: String? = null
    private var kvReuseRelaxJob: Job? = null

    private val isThermalThrottled: Boolean
        get() = LiquidSubstrateMotion.isThermalThrottled(thermalLevel)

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
        super.onCreate(savedInstanceState)

        modelsDir = File(noBackupFilesDir, "models").apply { mkdirs() }
        vaultDir = File(noBackupFilesDir, "vault").apply { mkdirs() }
        keystoreManager = StrongBoxKeystoreManager(this)
        reduceMotionEnabled = readSystemReduceMotion()

        voiceGuide = VoiceGuideManager(this) { transcript ->
            handleInstruction(transcript)
        }

        deviceConditionBridge = DeviceConditionBridge(this)
        deviceConditionBridge.applyIntentOverrides(intent)
        deviceConditionBridge.refresh()

        powerManager = getSystemService(Context.POWER_SERVICE) as? PowerManager
        syncThermalLevelFromBridge(notifyCore = false)
        powerManager?.addThermalStatusListener(mainExecutor, thermalListener)

        applyControlPreviewIntent(intent)
        applyTestSeedIntent(intent)
        handleInboundShareIntent(intent)
        refreshJepaSuggestions()
        initializeClientAsync(PrivacyMode.SOVEREIGN_DEVICE_ONLY)

        setContent {
            val dynamicHex = activeRenderedState?.accentHex ?: activeApp?.accentHex
            SelfwareSubstrateTheme(accentHex = dynamicHex) {
                SubstrateAppScaffold()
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
        deviceConditionBridge.registerCallbacks()
        client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.FOREGROUND, thermalLevel)
    }

    override fun onPause() {
        client?.cancelOperation(0L)
        super.onPause()
    }

    override fun onStop() {
        super.onStop()
        voiceGuide.cancel()
        deviceConditionBridge.unregisterCallbacks()
        client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.BACKGROUND, thermalLevel)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) {
            client?.onLifecycleEventNonBlocking(MobileLifecycleEvent.MEMORY_WARNING, thermalLevel)
            statusMessage = "Android onTrimMemory($level) triggered; notified Rust core to trim KV cache."
        }
    }

    override fun onDestroy() {
        kvReuseRelaxJob?.cancel()
        deviceConditionBridge.unregisterCallbacks()
        powerManager?.removeThermalStatusListener(thermalListener)
        voiceGuide.shutdown()
        val closing = client
        client = null
        deviceMeshClient = null
        AirGapNetworkController.shared.bindCoreBridge(null)
        closing?.cancelOperation(0L)
        if (closing != null) {
            Thread(
                { runCatching { closing.close() } },
                "selfware-client-destroy"
            ).apply {
                isDaemon = true
                start()
            }
        }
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

    @Composable
    private fun SubstrateAppScaffold() {
        val voiceState by voiceGuide.state.collectAsState()
        val captureMode by voiceGuide.captureMode.collectAsState()
        val currentViseme by voiceGuide.currentViseme.collectAsState()
        val audioLevel by voiceGuide.audioLevel.collectAsState()
        val audioBands by voiceGuide.audioBands.collectAsState()
        val isLocalPcmOnly by voiceGuide.isLocalPcmOnly.collectAsState()
        val localPcmStatusHint by voiceGuide.localPcmStatusHint.collectAsState()
        val shouldFocusComposer by voiceGuide.shouldFocusComposer.collectAsState()
        val deviceConditions by deviceConditionBridge.snapshot.collectAsState()
        val composerFocusRequester = remember { FocusRequester() }

        LaunchedEffect(shouldFocusComposer) {
            if (shouldFocusComposer) {
                runCatching { composerFocusRequester.requestFocus() }
                voiceGuide.clearComposerFocusRequest()
            }
        }

        val phiMood = resolvePhiMood(
            selectedTab = selectedTab,
            voiceState = voiceState,
            isMorphing = isMorphing,
            morphStreamPreview = morphStreamPreview,
            lastOperationSucceeded = lastOperationSucceeded,
            hasError = lastOperationFailed
        )

        val view = LocalView.current
        LaunchedEffect(lastOperationSucceeded) {
            if (lastOperationSucceeded) {
                SelfwareHaptics.milestoneVerified(view)
            }
        }
        LaunchedEffect(lastOperationFailed) {
            if (lastOperationFailed) {
                SelfwareHaptics.milestoneGuardrail(view)
            }
        }

        Scaffold(
            containerColor = SelfwareColors.Canvas,
            bottomBar = {
                val navItemColors = NavigationBarItemDefaults.colors(
                    selectedIconColor = SelfwareColors.PhiAmber,
                    selectedTextColor = SelfwareColors.TextPrimary,
                    indicatorColor = SelfwareColors.PhiAmber.copy(alpha = 0.20f),
                    unselectedIconColor = SelfwareColors.TextSecondary,
                    unselectedTextColor = SelfwareColors.TextSecondary
                )
                NavigationBar(containerColor = SelfwareColors.Panel) {
                    NavigationBarItem(
                        selected = selectedTab == 0,
                        onClick = {
                            if (selectedTab != 0) SelfwareHaptics.selection(view)
                            selectedTab = 0
                        },
                        icon = { Icon(Icons.Default.Widgets, contentDescription = "Canvas") },
                        label = { Text("Canvas") },
                        colors = navItemColors
                    )
                    NavigationBarItem(
                        selected = selectedTab == 1,
                        onClick = {
                            if (selectedTab != 1) SelfwareHaptics.selection(view)
                            selectedTab = 1
                        },
                        icon = { Icon(Icons.Default.Tune, contentDescription = "Control") },
                        label = { Text("Control") },
                        colors = navItemColors
                    )
                    NavigationBarItem(
                        selected = selectedTab == 2,
                        onClick = {
                            if (selectedTab != 2) SelfwareHaptics.selection(view)
                            selectedTab = 2
                        },
                        icon = { Icon(Icons.Default.Lock, contentDescription = "Privacy") },
                        label = { Text("Privacy") },
                        colors = navItemColors
                    )
                    NavigationBarItem(
                        selected = selectedTab == 3,
                        onClick = {
                            if (selectedTab != 3) SelfwareHaptics.selection(view)
                            selectedTab = 3
                        },
                        icon = { Icon(Icons.Default.Memory, contentDescription = "Models") },
                        label = { Text("Models") },
                        colors = navItemColors
                    )
                }
            }
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
                    .imePadding()
                    .background(SelfwareColors.Canvas)
            ) {
                when (selectedTab) {
                    0 -> VoiceMorphCanvasTab(
                        voiceState = voiceState,
                        captureMode = captureMode,
                        phiMood = phiMood,
                        phiViseme = currentViseme,
                        audioLevel = audioLevel,
                        audioBands = audioBands,
                        isLocalPcmOnly = isLocalPcmOnly,
                        localPcmStatusHint = localPcmStatusHint,
                        composerFocusRequester = composerFocusRequester,
                        ledger = ledger,
                        ledgerMeasured = ledgerMeasuredFromCore,
                        uidTxBytes = deviceConditions.uidTxBytes
                    )
                    1 -> ControlPlaneScreen(
                        airGapHardLock = airGapHardLock,
                        pairedEndpoint = pairedLanEndpoint,
                        initialPreviewSandboxMode = controlPreviewSandboxMode,
                        liveApprovals = livePendingApprovals,
                        livePdvrCards = emptyList(),
                        liveCheckpoints = buildLiveVaultCheckpoints(apps),
                        liveBudget = ControlPlaneBudgetTelemetry(),
                        onPollLiveApprovals = { pollLiveMeshApprovalsSuspend() },
                        onDecideLiveApproval = { approval, decision ->
                            decideLiveMeshApprovalSuspend(approval, decision)
                        },
                        onAbortActiveOperation = {
                            bumpOpGeneration()
                            val rc = client?.cancelOperation(0L) ?: -1
                            isMorphing = false
                            rc
                        },
                        onResumeCheckpoint = { ckpt ->
                            resumeVaultCheckpointSuspend(ckpt)
                        },
                        modifier = Modifier.fillMaxSize()
                    )
                    2 -> PrivacyLedgerScreen(
                        ledger = ledger,
                        airGapHardLock = airGapHardLock,
                        sovereignLanPairingEnabled = sovereignLanPairingEnabled,
                        strongBoxBacked = strongBoxBacked,
                        keystoreSecurityLevel = keystoreSecurityLevel,
                        networkController = AirGapNetworkController.shared,
                        onRefresh = {
                            deviceConditionBridge.refresh()
                            refreshFromCore()
                        },
                        onPrivacyModeChanged = { nextMode -> initializeClientAsync(nextMode) },
                        viseme = currentViseme,
                        deviceConditions = deviceConditions,
                        onRefreshConditions = { deviceConditionBridge.refresh() },
                        onTriggerBiometric = {
                            deviceConditionBridge.authenticate(this@MainActivity) { ok, detail ->
                                statusMessage = "Biometric check: ${if (ok) "authenticated" else detail}"
                            }
                        },
                        ledgerMeasured = ledgerMeasuredFromCore,
                        modifier = Modifier.fillMaxSize()
                    )
                    3 -> ModelManagerScreen(
                        modelsDir = modelsDir,
                        airGapHardLock = airGapHardLock,
                        modelsReport = modelsReport,
                        inferenceMode = inferenceMode,
                        pairedEndpoint = pairedLanEndpoint,
                        networkController = AirGapNetworkController.shared,
                        onPairDesktopUriSuspend = { uri ->
                            pairDesktopOverLanSuspend(uri)
                        },
                        onModelsChanged = { loadLocalModels() },
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }
    }

    @Composable
    private fun VoiceMorphCanvasTab(
        voiceState: VoiceGuideState,
        captureMode: VoiceCaptureMode,
        phiMood: PhiMood,
        phiViseme: PhiViseme,
        audioLevel: Float,
        audioBands: List<Float>,
        isLocalPcmOnly: Boolean,
        localPcmStatusHint: String?,
        composerFocusRequester: FocusRequester,
        ledger: PrivacyLedger,
        ledgerMeasured: Boolean,
        uidTxBytes: Long
    ) {
        val view = LocalView.current
        val accentColor = parseHexColorOrAmber(activeRenderedState?.accentHex ?: activeApp?.accentHex)
        val isListening = voiceState is VoiceGuideState.Listening
        val calmMode = reduceMotionEnabled || isThermalThrottled

        Column(modifier = Modifier.fillMaxSize()) {
            // Vaulted micro-apps switcher strip (48dp Material 3 targets)
            if (apps.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.Panel)
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = SelfwareMetrics.ScreenPadding, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    FilterChip(
                        selected = activeApp == null,
                        onClick = {
                            SelfwareHaptics.selection(view)
                            bumpOpGeneration()
                            activeApp = null
                            activeRenderedState = null
                            activeAppState = emptyMap()
                            lastOperationSucceeded = false
                            refreshJepaSuggestions()
                        },
                        label = {
                            Text(
                                "New Morph",
                                style = SelfwareTypography.MonoBadge,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        },
                        leadingIcon = {
                            Icon(Icons.Default.AutoAwesome, contentDescription = null, modifier = Modifier.size(16.dp))
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = SelfwareColors.PanelAlt,
                            labelColor = SelfwareColors.TextSecondary,
                            selectedContainerColor = accentColor,
                            selectedLabelColor = SelfwareColors.Canvas
                        ),
                        border = FilterChipDefaults.filterChipBorder(
                            enabled = true,
                            selected = activeApp == null,
                            borderColor = SelfwareColors.Hairline
                        ),
                        modifier = Modifier.m3TouchTarget()
                    )
                    apps.forEach { app ->
                        val chipAccent = parseHexColorOrAmber(app.accentHex)
                        val isSelected = activeApp?.appId == app.appId
                        FilterChip(
                            selected = isSelected,
                            onClick = {
                                SelfwareHaptics.selection(view)
                                selectApp(app)
                            },
                            label = {
                                Text(
                                    "${app.name} v${app.version}",
                                    style = SelfwareTypography.MonoBadge,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            },
                            colors = FilterChipDefaults.filterChipColors(
                                containerColor = SelfwareColors.PanelAlt,
                                labelColor = SelfwareColors.TextPrimary,
                                selectedContainerColor = chipAccent,
                                selectedLabelColor = SelfwareColors.Canvas
                            ),
                            border = FilterChipDefaults.filterChipBorder(
                                enabled = true,
                                selected = isSelected,
                                borderColor = SelfwareColors.Hairline
                            ),
                            modifier = Modifier.m3TouchTarget()
                        )
                    }
                }
                HorizontalDivider(color = SelfwareColors.Hairline)
            }

            // Living Prefill/Decode Telemetry Ribbon
            if (isMorphing) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt)
                        .padding(SelfwareMetrics.CardPadding),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = if (isNeuralLiveActive) "BUILDING · LOCAL NEURAL" else "BUILDING · ON-DEVICE",
                            style = SelfwareTypography.SectionLabel,
                            color = accentColor
                        )
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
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
                                    style = SelfwareTypography.MonoBadge,
                                    color = SelfwareColors.PhiGold,
                                    modifier = Modifier
                                        .background(SelfwareColors.PhiGold.copy(alpha = 0.14f), RoundedCornerShape(999.dp))
                                        .padding(horizontal = 8.dp, vertical = 3.dp)
                                )
                            }
                        }
                    }
                    LivingTelemetryShimmerRibbon(accentColor = accentColor, calmMode = calmMode)
                    Text(
                        text = "\"$morphPrompt\"",
                        style = MaterialTheme.typography.bodyMedium,
                        color = SelfwareColors.TextPrimary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )
                    if (morphStreamPreview.isNotEmpty()) {
                        Text(
                            text = morphStreamPreview.takeLast(96),
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.PhiGold,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
                HorizontalDivider(color = accentColor.copy(alpha = 0.5f))
            }

            val currentBundle = activeApp
            if (currentBundle != null) {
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
                    opGeneration = currentOpGeneration,
                    rollbackSignal = widgetRollbackSignal,
                    modifier = Modifier.weight(1f)
                )
            } else {
                HeroVoiceMorphCanvas(
                    accentColor = accentColor,
                    isListening = isListening,
                    voiceState = voiceState,
                    phiMood = phiMood,
                    phiViseme = phiViseme,
                    audioLevel = audioLevel,
                    audioBands = audioBands,
                    isLocalPcmOnly = isLocalPcmOnly,
                    localPcmStatusHint = localPcmStatusHint,
                    ledger = ledger,
                    ledgerMeasured = ledgerMeasured,
                    uidTxBytes = uidTxBytes,
                    modifier = Modifier.weight(1f)
                )
            }

            HorizontalDivider(color = SelfwareColors.Hairline)

            // Thumb-zone voice & instruction dock (decluttered on Hero; docked Phi when Micro-App active)
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.Panel)
                    .padding(horizontal = SelfwareMetrics.ScreenPadding, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                if (activeApp != null || voiceState !is VoiceGuideState.Idle || isMorphing) {
                    VoiceStateBanner(
                        voiceState = voiceState,
                        captureMode = captureMode,
                        accentColor = accentColor,
                        audioBands = audioBands,
                        isLocalPcmOnly = isLocalPcmOnly,
                        localPcmStatusHint = localPcmStatusHint,
                        calmMode = calmMode
                    )
                }
                if (isListening && activeApp != null) {
                    QuickVoiceMorphChipBar()
                } else if (activeApp != null && !isListening && !isMorphing) {
                    jepaReport?.takeIf { it.suggestions.isNotEmpty() }?.let { liveJepa ->
                        JepaNextStepChipsBar(
                            report = liveJepa,
                            accentColor = accentColor,
                            onSelectSuggestion = { suggestion ->
                                SelfwareHaptics.tap(view)
                                handleInstruction(suggestion.voicePrompt)
                            }
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    if (activeApp != null) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(SelfwareMetrics.MinTouchTarget)
                                .clip(RoundedCornerShape(999.dp))
                                .border(
                                    BorderStroke(
                                        1.5.dp,
                                        (if (isListening) SelfwareColors.StatusVerified else accentColor).copy(alpha = 0.65f)
                                    ),
                                    RoundedCornerShape(999.dp)
                                )
                                .clickable {
                                    SelfwareHaptics.tap(view)
                                    if (isListening) {
                                        voiceGuide.stopListeningAndCommit()
                                    } else {
                                        requestMicAndStartVoice(seedPrompt = null)
                                    }
                                }
                                .semantics {
                                    contentDescription = if (isListening) "Stop voice morph capture" else "Ask Phi voice companion"
                                }
                        ) {
                            PhiMascot(
                                mood = phiMood,
                                viseme = phiViseme,
                                size = PhiMascotSize.COMPACT,
                                isListening = isListening,
                                audioLevel = audioLevel,
                                audioBands = audioBands,
                                streamingTokenCount = if (isMorphing) streamedTokenCount else 0,
                                reduceMotion = reduceMotionEnabled,
                                thermalThrottled = isThermalThrottled
                            )
                        }
                    } else {
                        IconButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                if (isListening) {
                                    voiceGuide.stopListeningAndCommit()
                                } else {
                                    requestMicAndStartVoice(seedPrompt = null)
                                }
                            },
                            modifier = Modifier.m3TouchTarget()
                        ) {
                            Icon(
                                imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                                contentDescription = if (isListening) "Stop voice capture" else "Start voice capture",
                                tint = if (isListening) SelfwareColors.StatusVerified else accentColor
                            )
                        }
                    }

                    OutlinedTextField(
                        value = typedInstruction,
                        onValueChange = { typedInstruction = it },
                        placeholder = {
                            Text(
                                "Describe an app or edit…",
                                style = MaterialTheme.typography.bodyLarge,
                                color = SelfwareColors.TextMuted
                            )
                        },
                        textStyle = MaterialTheme.typography.bodyLarge.copy(color = SelfwareColors.TextPrimary),
                        singleLine = true,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .weight(1f)
                            .focusRequester(composerFocusRequester)
                    )

                    IconButton(
                        onClick = {
                            SelfwareHaptics.tap(view)
                            val prompt = typedInstruction
                            typedInstruction = ""
                            handleInstruction(prompt)
                        },
                        enabled = typedInstruction.isNotBlank(),
                        modifier = Modifier.m3TouchTarget()
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Filled.Send,
                            contentDescription = "Run local voice morph command",
                            tint = if (typedInstruction.isNotBlank()) accentColor else SelfwareColors.TextMuted
                        )
                    }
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
        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(4.dp)
                .clip(RoundedCornerShape(999.dp))
                .background(SelfwareColors.Hairline)
        ) {
            val sweepW = max(size.width * 0.42f, 64f)
            val startX = phase * size.width - sweepW * 0.5f
            drawRoundRect(
                brush = Brush.horizontalGradient(
                    colors = listOf(
                        accentColor.copy(alpha = 0f),
                        accentColor.copy(alpha = 0.9f),
                        SelfwareColors.PhiGold,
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
                    emerald.copy(alpha = if (pulseActive) 0.22f else 0.14f),
                    RoundedCornerShape(999.dp)
                )
                .border(
                    BorderStroke(
                        if (pulseActive) 1.4.dp else 1.dp,
                        emerald.copy(alpha = if (pulseActive) 0.90f else 0.48f)
                    ),
                    RoundedCornerShape(999.dp)
                )
                .padding(horizontal = 10.dp, vertical = 4.dp)
                .semantics { contentDescription = "KV prefix reuse: $reusedPrefixTokens tokens" }
        ) {
            Text(
                text = "KV REUSE ⚡ $reusedPrefixTokens tok",
                style = SelfwareTypography.MonoBadge,
                color = emerald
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
                        .background(if (clamped > 0.62f) SelfwareColors.PhiGold else SelfwareColors.StatusVerified)
                )
            }
        }
    }

    @Composable
    private fun QuickVoiceMorphChipBar() {
        val view = LocalView.current
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            VoiceGuideManager.QUICK_VOICE_MORPH_CHIPS.forEach { chip ->
                FilterChip(
                    selected = false,
                    onClick = {
                        SelfwareHaptics.tap(view)
                        voiceGuide.selectQuickVoiceChip(chip)
                    },
                    label = {
                        Text(
                            text = chip.label,
                            style = SelfwareTypography.MonoBadge
                        )
                    },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Default.GraphicEq,
                            contentDescription = null,
                            tint = SelfwareColors.StatusVerified,
                            modifier = Modifier.size(16.dp)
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
                    ),
                    modifier = Modifier.m3TouchTarget()
                )
            }
        }
    }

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
        ledger: PrivacyLedger,
        ledgerMeasured: Boolean,
        uidTxBytes: Long,
        modifier: Modifier = Modifier
    ) {
        val view = LocalView.current
        val liveBubbleText: String? = when (voiceState) {
            is VoiceGuideState.Listening ->
                if (isLocalPcmOnly) {
                    localPcmStatusHint ?: VoiceGuideManager.DEFAULT_LOCAL_PCM_HINT
                } else {
                    voiceState.partialTranscript.ifBlank { "Listening on-device… tap Phi to finish." }
                }
            is VoiceGuideState.RoutingIntent ->
                "Routing \"${voiceState.transcript}\" locally…"
            is VoiceGuideState.BuildingMicroApp ->
                "Building \"${voiceState.instruction}\"…"
            is VoiceGuideState.Speaking ->
                voiceState.reply
            is VoiceGuideState.Error ->
                voiceState.message
            is VoiceGuideState.UnavailableOnDevice ->
                "On-device speech pack not installed yet — pick a starter or type below."
            VoiceGuideState.Idle -> if (isMorphing) "Building \"$morphPrompt\"…" else null
        }

        Column(
            modifier = modifier
                .verticalScroll(rememberScrollState())
                .padding(SelfwareMetrics.ScreenPadding),
            verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
        ) {
            // Single responsive status bar: Air-Gap honesty badge + active compute backend
            val heroAirGap = resolveHeroAirGapBadge(
                airGapHardLock = airGapHardLock,
                cloudBytesSent = ledger.cloudBytesSent,
                lanBytesSent = ledger.lanBytesSent,
                uidTxBytes = uidTxBytes,
                ledgerMeasured = ledgerMeasured
            )
            @OptIn(ExperimentalLayoutApi::class)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                HonestStatusBadge(
                    label = heroAirGap.label,
                    level = heroAirGap.level,
                    modifier = Modifier.testTag("hero_air_gap_badge")
                )
                HonestStatusBadge(
                    activeComputeBackendLabel,
                    if (isNeuralLiveActive) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            }

            // Focused single-column hero card with generous whitespace and clear hierarchy
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(
                    if (isListening) 1.5.dp else 1.dp,
                    if (isListening) SelfwareColors.StatusVerified else SelfwareColors.Hairline
                ),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(20.dp)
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
                            SelfwareHaptics.tap(view)
                            if (isListening) {
                                voiceGuide.stopListeningAndCommit()
                            } else {
                                requestMicAndStartVoice(seedPrompt = null)
                            }
                        }
                    )

                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Text(
                            text = "Speak to become any app.",
                            style = MaterialTheme.typography.headlineSmall,
                            color = SelfwareColors.TextPrimary,
                            textAlign = TextAlign.Center
                        )
                        Text(
                            text = if (isListening) {
                                "Listening on-device · Tap Phi to stop"
                            } else {
                                "Encrypted, offline native apps — built by voice or text."
                            },
                            style = MaterialTheme.typography.bodyLarge,
                            color = SelfwareColors.TextSecondary,
                            textAlign = TextAlign.Center
                        )
                    }

                    PhiStatusPill(mood = phiMood)

                    if (isListening) {
                        QuickVoiceMorphChipBar()
                    }

                    liveBubbleText?.let { liveText ->
                        Card(
                            colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                            border = BorderStroke(1.dp, SelfwareColors.Hairline),
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.fillMaxWidth()
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp)
                            ) {
                                Icon(
                                    imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                                    contentDescription = null,
                                    tint = if (isListening) SelfwareColors.StatusVerified else accentColor,
                                    modifier = Modifier.size(18.dp)
                                )
                                Text(
                                    text = liveText,
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = SelfwareColors.TextPrimary,
                                    modifier = Modifier.weight(1f)
                                )
                            }
                        }
                    }
                }
            }

            // Concise single-column starter prompts (>= 52dp touch targets, 16sp body)
            Text(
                text = "STARTERS",
                style = SelfwareTypography.SectionLabel,
                color = SelfwareColors.TextMuted
            )

            Column(verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.ElementSpacing)) {
                VOICE_EXAMPLE_CHIPS.forEach { example ->
                    Card(
                        colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                        modifier = Modifier
                            .fillMaxWidth()
                            .m3TouchTarget()
                            .clickable {
                                SelfwareHaptics.tap(view)
                                handleInstruction(example)
                            }
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 16.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp)
                        ) {
                            Icon(
                                Icons.Default.Mic,
                                contentDescription = null,
                                tint = accentColor,
                                modifier = Modifier.size(20.dp)
                            )
                            Text(
                                text = example,
                                style = MaterialTheme.typography.bodyLarge,
                                fontWeight = FontWeight.Medium,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.weight(1f)
                            )
                            Icon(
                                Icons.AutoMirrored.Filled.KeyboardArrowRight,
                                contentDescription = null,
                                tint = SelfwareColors.TextMuted,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                    }
                }
            }

            statusMessage?.let { msg ->
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text(
                        text = msg,
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.StatusPartial,
                        modifier = Modifier.padding(12.dp)
                    )
                }
            }
        }
    }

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
        val view = LocalView.current
        when (voiceState) {
            VoiceGuideState.Idle -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.weight(1f)
                    ) {
                        val timingSuffix = lastTimingsMs["total_ms"]?.let {
                            String.format(Locale.US, " · %.0fms", it)
                        }.orEmpty()
                        Text(
                            text = "On-Device · ${thermalLevel.label}$timingSuffix",
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.TextMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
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
                            SelfwareHaptics.selection(view)
                            val next = if (captureMode == VoiceCaptureMode.PUSH_TO_TALK) {
                                VoiceCaptureMode.HANDS_FREE
                            } else {
                                VoiceCaptureMode.PUSH_TO_TALK
                            }
                            voiceGuide.setCaptureMode(next)
                        },
                        modifier = Modifier.m3TouchTarget()
                    ) {
                        Text(
                            captureMode.label,
                            style = SelfwareTypography.MonoBadge,
                            color = accentColor
                        )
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
                        voiceState.partialTranscript.ifEmpty { "Listening on-device…" }
                    },
                    style = SelfwareTypography.MonoCode,
                    color = if (isLocalPcmOnly) SelfwareColors.StatusVerified else accentColor,
                    modifier = Modifier.weight(1f)
                )
            }
            is VoiceGuideState.RoutingIntent -> Text(
                text = "Routing: \"${voiceState.transcript}\"",
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.StatusInfo
            )
            is VoiceGuideState.BuildingMicroApp -> Text(
                text = "Building: ${voiceState.streamedTokens.takeLast(64)}",
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.PhiGold
            )
            is VoiceGuideState.Speaking -> Text(
                text = voiceState.reply,
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.StatusVerified
            )
            is VoiceGuideState.UnavailableOnDevice -> Text(
                text = voiceState.reason,
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.StatusBlocked
            )
            is VoiceGuideState.Error -> Text(
                text = voiceState.message,
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.StatusBlocked
            )
        }
    }

    private fun bumpOpGeneration(): Long {
        val next = opGenerationCounter.incrementAndGet()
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
        selectedTab = 0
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

    private fun createAndroidBiometricHardwareProvider(): MeshBiometricHardwareProvider =
        object : MeshBiometricHardwareProvider {
            override suspend fun enrollOrLoadHardwareBiometricKey(
                deviceId: String,
                attestationChallenge: ByteArray
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial = withContext(Dispatchers.IO) {
                keystoreManager.loadOrCreateMeshBiometricKey(
                    challengeContext = String(attestationChallenge, StandardCharsets.UTF_8),
                    requireHardwareProvenance = true
                )
            }

            override suspend fun signApprovalAssertion(
                transcriptUtf8: String,
                approvalId: String,
                toolName: String,
                decision: String
            ): HardwareBiometricSignedAssertion? {
                val (sigDerHex, material) = keystoreManager.authenticateAndSignBiometricAssertion(
                    activity = this@MainActivity,
                    approvalSummary = "$toolName (${decision.uppercase(Locale.US)} · $approvalId)",
                    assertionTranscript = transcriptUtf8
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

    private suspend fun ensureClientForModeLocked(mode: PrivacyMode): SelfwareSubstrateClient {
        val current = client
        if (current != null && current.privacyMode == mode) {
            return current
        }
        if (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY) {
            AirGapNetworkController.shared.engageHardLock()
            deviceMeshClient?.clearPairedSession()
            withContext(Dispatchers.Main) {
                pairedLanEndpoint = null
                livePendingApprovals = emptyList()
            }
        } else {
            AirGapNetworkController.shared.setHardLocked(false)
        }

        val oldClient = client
        client = null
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
        AirGapNetworkController.shared.bindCoreBridge(nextClient)
        val nextMeshClient = DeviceMeshHubClient(
            coreBridge = nextClient,
            networkController = AirGapNetworkController.shared,
            biometricProvider = createAndroidBiometricHardwareProvider()
        )
        client = nextClient
        deviceMeshClient = nextMeshClient
        withContext(Dispatchers.Main) {
            bumpOpGeneration()
            airGapHardLock = (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
            sovereignLanPairingEnabled = (mode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
            keystoreSecurityLevel = nextClient.keystoreSecurityLevel
            strongBoxBacked = nextClient.strongBoxBacked
            statusMessage = null
            lastOperationFailed = false
        }
        return nextClient
    }

    /**
     * Initializes or re-initializes [SelfwareSubstrateClient] strictly off the Android main UI thread
     * (`Dispatchers.IO`, serialized by [clientInitMutex]) and enforces `AirGapNetworkController`
     * task quiescence when locking ON (`P0 #4` & `P1 #5`).
     */
    private fun initializeClientAsync(mode: PrivacyMode) {
        airGapHardLock = (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
        sovereignLanPairingEnabled = (mode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
        ledgerMeasuredFromCore = false
        if (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY) {
            pairedLanEndpoint = null
            livePendingApprovals = emptyList()
        }
        lifecycleScope.launch(Dispatchers.IO) {
            clientInitMutex.withLock {
                try {
                    if (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY && !SelfwareCoreJni.isLoaded) {
                        AirGapNetworkController.shared.engageHardLock()
                    } else if (!SelfwareCoreJni.isLoaded) {
                        AirGapNetworkController.shared.setHardLocked(false)
                    }
                    val probedLevel = runCatching {
                        keystoreManager.probeExistingVaultKeySecurityLevel()
                    }.getOrDefault(StrongBoxKeystoreManager.KeystoreSecurityLevel.UNMEASURED)
                    withContext(Dispatchers.Main) {
                        keystoreSecurityLevel = probedLevel
                        strongBoxBacked = (probedLevel == StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX)
                    }
                    ensureClientForModeLocked(mode)
                    refreshFromCore()
                    loadLocalModels()
                } catch (err: Exception) {
                    withContext(Dispatchers.Main) {
                        lastOperationFailed = true
                        statusMessage = err.message ?: "Unable to initialize native Rust substrate."
                    }
                }
            }
        }
    }

    private suspend fun pairDesktopOverLanSuspend(uri: String): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val activeMeshClient = clientInitMutex.withLock {
                ensureClientForModeLocked(PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
                deviceMeshClient ?: error("DeviceMeshHubClient unavailable after LAN client initialization.")
            }
            val session = activeMeshClient.pairWithDesktop(
                pairingUri = uri,
                deviceId = resolveStableDeviceSlug(),
                deviceName = "Selfware Android",
                platform = "android"
            )
            val updatedLedger = runCatching { client?.privacyLedger() }.getOrNull()
            withContext(Dispatchers.Main) {
                pairedLanEndpoint = session.endpoint
                livePendingApprovals = emptyList()
                if (updatedLedger != null) {
                    ledger = updatedLedger
                    ledgerMeasuredFromCore = true
                }
            }
            "Paired & desktop ack verified at ${session.endpoint} (${session.desktopFingerprintHex.take(12)}… · ${session.biometricKeyProvenance.wireValue})"
        }
    }

    private suspend fun pollLiveMeshApprovalsSuspend(): Result<List<MobilePendingApproval>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val mesh = deviceMeshClient ?: error("No paired DeviceMeshHub session active.")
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
        val mesh = deviceMeshClient ?: return@withContext TransactionalDecisionOutcome.keepPendingFailure(
            approvalId = approval.approvalId,
            errorCode = "endpoint_unpaired",
            errorMessage = "No paired DeviceMeshHub session active; approval kept pending."
        )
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
                val reverted = activeClient.rollbackMicroApp(appId, ckpt.targetVersion)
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

    private fun loadLocalModels() {
        val activeClient = client ?: return
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val report = activeClient.loadModels(modelsDir)
                val updatedLedger = runCatching { activeClient.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    modelsReport = report
                    // Require verified router AND builder before claiming NEURAL_LIVE (`P1 #7`).
                    inferenceMode = if (report.isVerifiedNeuralLiveReady) {
                        InferenceMode.NEURAL_LIVE
                    } else {
                        InferenceMode.OFFLINE_DETERMINISTIC
                    }
                    if (updatedLedger != null) {
                        ledger = updatedLedger
                        ledgerMeasuredFromCore = true
                    }
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    modelsReport = null
                    inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC
                    statusMessage = err.message
                }
            }
        }
    }

    private fun refreshFromCore() {
        val activeClient = client ?: return
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val loadedApps = activeClient.listMicroApps()
                val currentLedger = activeClient.privacyLedger()
                withContext(Dispatchers.Main) {
                    val seeded = activeApp?.takeIf { it.appId == SEED_27_WIDGETS_APP_ID }
                    apps = if (seeded != null && loadedApps.none { it.appId == SEED_27_WIDGETS_APP_ID }) {
                        listOf(seeded) + loadedApps
                    } else {
                        loadedApps
                    }
                    activeApp?.let { current ->
                        loadedApps.firstOrNull { it.appId == current.appId }?.let { selectApp(it) }
                    }
                    ledger = currentLedger
                    ledgerMeasuredFromCore = true
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    statusMessage = err.message
                }
            }
        }
    }

    private fun handleInstruction(instruction: String) {
        val trimmed = instruction.trim()
        if (trimmed.isEmpty()) return
        val activeClient = client ?: run {
            statusMessage = "Native libselfware_mobile.so is not loaded."
            return
        }

        val turnGeneration = bumpOpGeneration()
        statusMessage = null
        lastOperationFailed = false
        lastOperationSucceeded = false
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        streamedTokenCount = 0
        voiceGuide.speakSpeculativeAcknowledgment(trimmed)
        val currentAppId = activeApp?.appId

        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val acc = StringBuilder()
                val tokenCounter = AtomicInteger(0)
                val result = activeClient.voiceCommand(
                    transcript = trimmed,
                    activeAppId = currentAppId
                ) { token ->
                    if (opGenerationCounter.get() != turnGeneration) {
                        return@voiceCommand false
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
                    isMorphing = false
                    lastOperationSucceeded = true
                    lastOperationFailed = false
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

                    val morphed = result.bundle
                    if (morphed != null) {
                        val merged = if (updatedList.any { it.appId == morphed.appId }) {
                            updatedList.map { if (it.appId == morphed.appId) morphed else it }
                        } else {
                            listOf(morphed) + updatedList
                        }
                        apps = merged
                        activeApp = morphed
                        val resolvedState = result.renderedState ?: morphed.renderedState
                        activeRenderedState = resolvedState
                        activeAppState = if (resolvedState != null) {
                            morphed.state + resolvedState.stringStateValues
                        } else {
                            morphed.state
                        }
                    } else if (result.activeAppId != null) {
                        apps = updatedList
                        updatedList.firstOrNull { it.appId == result.activeAppId }?.let {
                            selectApp(it, bumpGeneration = false)
                        }
                        result.renderedState?.let { rs ->
                            activeRenderedState = rs
                            activeAppState = activeAppState + rs.stringStateValues
                        }
                    } else if (result.renderedState != null) {
                        activeRenderedState = result.renderedState
                        activeAppState = activeAppState + result.renderedState.stringStateValues
                    }

                    val spoken = result.spokenReply.ifEmpty { "Ready." }
                    refreshJepaSuggestions(trimmed)
                    voiceGuide.speakLocalReply(spoken)
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    if (opGenerationCounter.get() == turnGeneration) {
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

    private fun dispatchWidgetAction(
        appId: String,
        actionId: String,
        inputs: Map<String, Any?>,
        searchQuery: String?,
        activeTab: String?
    ) {
        if (appId == SEED_27_WIDGETS_APP_ID) {
            handleSeed27WidgetAction(actionId, inputs, activeTab)
            return
        }
        val activeClient = client ?: run {
            lastOperationFailed = true
            statusMessage = "Native libselfware_mobile.so is not loaded."
            widgetRollbackSignal += 1
            return
        }
        val currentBundle = activeApp
        val fence = WidgetOperationFence(
            opGeneration = opGenerationCounter.get(),
            appId = appId,
            expectedVersion = currentBundle?.takeIf { it.appId == appId }?.version ?: 1
        )
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val result = activeClient.dispatchFencedWidgetAction(
                    fence = fence,
                    actionId = actionId,
                    inputs = inputs,
                    searchQuery = searchQuery,
                    activeTab = activeTab
                )
                withContext(Dispatchers.Main) {
                    val accepted = fence.acceptsCompletion(
                        currentGeneration = opGenerationCounter.get(),
                        activeAppId = activeApp?.appId,
                        currentVersion = activeApp?.version
                    )
                    if (!accepted) {
                        widgetRollbackSignal += 1
                        return@withContext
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
                    widgetRollbackSignal += 1
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message
                }
            }
        }
    }

    private fun rollbackApp(appId: String) {
        val activeClient = client ?: return
        val turnGeneration = bumpOpGeneration()
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val reverted = activeClient.rollbackMicroApp(appId)
                val updatedList = activeClient.listMicroApps()
                withContext(Dispatchers.Main) {
                    if (opGenerationCounter.get() != turnGeneration) return@withContext
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    apps = updatedList
                    selectApp(reverted, bumpGeneration = false)
                    voiceGuide.speakLocalReply("Rolled back ${reverted.name} to version ${reverted.version}.")
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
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
            selectedTab = 0
            lastOperationSucceeded = true
            lastOperationFailed = false
            statusMessage = "Seeded 27-widget substrate bundle."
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

    companion object {
        const val SEED_27_WIDGETS_APP_ID = "seed-27-widgets"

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
                  "name": "27-Widget Parity Lab",
                  "version": 1,
                  "accent_hex": "#7C3AED",
                  "summary": "Deterministic 27-widget substrate fixture",
                  "state": { "notes": "Seeded local note", "audio_cues": "true", "severity": "6" },
                  "ui_tree": {
                    "id": "root",
                    "type": "VStack",
                    "children": [
                      {
                        "id": "sb1",
                        "type": "SearchBar",
                        "placeholder": "Search 27 widgets...",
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
                                    { "id": "txt1", "type": "Text", "text": "Zero-egress native substrate" },
                                    { "id": "md1", "type": "Markdown", "text": "**KV:** `RotatedQ4_0`" },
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
                    mapOf("id" to "t1", "title" to "Verify 27 Widgets", "status" to "To Do"),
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

        val VOICE_EXAMPLE_CHIPS = listOf(
            "Become a Pomodoro focus timer",
            "Become a private migraine tracker",
            "Become an encrypted expense log",
            "Become a daily habit checklist"
        )

        internal fun resolvePhiMood(
            selectedTab: Int,
            voiceState: VoiceGuideState,
            isMorphing: Boolean,
            morphStreamPreview: String,
            lastOperationSucceeded: Boolean,
            hasError: Boolean
        ): PhiMood = when {
            selectedTab == 1 -> PhiMood.GUARD
            voiceState is VoiceGuideState.Error || hasError -> PhiMood.ERROR
            isMorphing || voiceState is VoiceGuideState.BuildingMicroApp -> {
                val streamed = (voiceState as? VoiceGuideState.BuildingMicroApp)?.streamedTokens.orEmpty()
                if (morphStreamPreview.isNotEmpty() || streamed.isNotEmpty()) PhiMood.FLOW else PhiMood.EVOLVE
            }
            voiceState is VoiceGuideState.RoutingIntent -> PhiMood.THINKING
            voiceState is VoiceGuideState.Listening -> {
                if (voiceState.partialTranscript.isNotBlank()) PhiMood.CURIOUS else PhiMood.GREETING
            }
            voiceState is VoiceGuideState.Speaking || lastOperationSucceeded -> PhiMood.SUCCESS
            else -> PhiMood.IDLE
        }

        internal fun mapAndroidThermalStatus(status: Int): MobileThermalLevel = when {
            status < PowerManager.THERMAL_STATUS_NONE -> MobileThermalLevel.UNMEASURED
            status == PowerManager.THERMAL_STATUS_NONE ||
                status == PowerManager.THERMAL_STATUS_LIGHT -> MobileThermalLevel.NOMINAL
            status == PowerManager.THERMAL_STATUS_MODERATE -> MobileThermalLevel.FAIR
            status == PowerManager.THERMAL_STATUS_SEVERE -> MobileThermalLevel.SERIOUS
            else -> MobileThermalLevel.CRITICAL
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
