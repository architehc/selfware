package design.selfware.substrate

import android.Manifest
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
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
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Stop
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LiquidSubstrateMotion
import design.selfware.substrate.ui.ModelManagerScreen
import design.selfware.substrate.ui.PhiMascot
import design.selfware.substrate.ui.PhiMascotSize
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiStatusPill
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PrivacyLedgerScreen
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.ui.parseHexColorOrAmber
import design.selfware.substrate.voice.PcmSpectrumAnalyzer
import design.selfware.substrate.voice.VoiceCaptureMode
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.max

class MainActivity : ComponentActivity(), ComponentCallbacks2 {

    private lateinit var modelsDir: File
    private lateinit var vaultDir: File
    private lateinit var keystoreManager: StrongBoxKeystoreManager
    private lateinit var voiceGuide: VoiceGuideManager
    private var powerManager: PowerManager? = null
    private var client: SelfwareSubstrateClient? = null

    private var selectedTab by mutableIntStateOf(0)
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
    private var lastOperationSucceeded by mutableStateOf(false)
    private var lastOperationFailed by mutableStateOf(false)
    private var thermalLevel by mutableStateOf(MobileThermalLevel.NOMINAL)
    private var reduceMotionEnabled by mutableStateOf(false)
    private var ledger by mutableStateOf(defaultEmptyLedger())

    private var pendingVoiceSeedPrompt: String? = null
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
        strongBoxBacked = keystoreManager.isStrongBoxSupportedByDevice
        reduceMotionEnabled = readSystemReduceMotion()

        voiceGuide = VoiceGuideManager(this) { transcript ->
            handleInstruction(transcript)
        }

        powerManager = getSystemService(Context.POWER_SERVICE) as? PowerManager
        powerManager?.let { pm ->
            thermalLevel = mapAndroidThermalStatus(pm.currentThermalStatus)
            pm.addThermalStatusListener(mainExecutor, thermalListener)
        }

        initializeClient(PrivacyMode.SOVEREIGN_DEVICE_ONLY)

        setContent {
            val dynamicHex = activeRenderedState?.accentHex ?: activeApp?.accentHex
            SelfwareSubstrateTheme(accentHex = dynamicHex) {
                SubstrateAppScaffold()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        reduceMotionEnabled = readSystemReduceMotion()
        client?.onLifecycleEvent(MobileLifecycleEvent.FOREGROUND, thermalLevel)
    }

    override fun onStop() {
        super.onStop()
        voiceGuide.cancel()
        client?.onLifecycleEvent(MobileLifecycleEvent.BACKGROUND, thermalLevel)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) {
            client?.onLifecycleEvent(MobileLifecycleEvent.MEMORY_WARNING, thermalLevel)
            statusMessage = "Android onTrimMemory($level) triggered; notified Rust core to trim KV cache."
        }
    }

    override fun onDestroy() {
        kvReuseRelaxJob?.cancel()
        powerManager?.removeThermalStatusListener(thermalListener)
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

        Scaffold(
            containerColor = SelfwareColors.Canvas,
            bottomBar = {
                NavigationBar(containerColor = SelfwareColors.Panel) {
                    NavigationBarItem(
                        selected = selectedTab == 0,
                        onClick = { selectedTab = 0 },
                        icon = { Icon(Icons.Default.Widgets, contentDescription = "Canvas") },
                        label = { Text("Canvas") }
                    )
                    NavigationBarItem(
                        selected = selectedTab == 1,
                        onClick = { selectedTab = 1 },
                        icon = { Icon(Icons.Default.Lock, contentDescription = "Privacy") },
                        label = { Text("Privacy") }
                    )
                    NavigationBarItem(
                        selected = selectedTab == 2,
                        onClick = { selectedTab = 2 },
                        icon = { Icon(Icons.Default.Memory, contentDescription = "Models") },
                        label = { Text("Models") }
                    )
                }
            }
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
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
                        composerFocusRequester = composerFocusRequester
                    )
                    1 -> PrivacyLedgerScreen(
                        ledger = ledger,
                        airGapHardLock = airGapHardLock,
                        sovereignLanPairingEnabled = sovereignLanPairingEnabled,
                        strongBoxBacked = strongBoxBacked,
                        onRefresh = { refreshFromCore() },
                        onPrivacyModeChanged = { nextMode -> initializeClient(nextMode) },
                        viseme = currentViseme,
                        modifier = Modifier.fillMaxSize()
                    )
                    2 -> ModelManagerScreen(
                        modelsDir = modelsDir,
                        airGapHardLock = airGapHardLock,
                        modelsReport = modelsReport,
                        inferenceMode = inferenceMode,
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
        composerFocusRequester: FocusRequester
    ) {
        val accentColor = parseHexColorOrAmber(activeRenderedState?.accentHex ?: activeApp?.accentHex)
        val isListening = voiceState is VoiceGuideState.Listening
        val calmMode = reduceMotionEnabled || isThermalThrottled

        Box(modifier = Modifier.fillMaxSize()) {
            Column(modifier = Modifier.fillMaxSize()) {
                // Vaulted micro-apps switcher strip
                if (apps.isNotEmpty()) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.Panel)
                            .horizontalScroll(rememberScrollState())
                            .padding(horizontal = 12.dp, vertical = 6.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        FilterChip(
                            selected = activeApp == null,
                            onClick = {
                                activeApp = null
                                activeRenderedState = null
                                activeAppState = emptyMap()
                                lastOperationSucceeded = false
                            },
                            label = { Text("New Morph", fontFamily = FontFamily.Monospace, fontSize = 11.sp) },
                            leadingIcon = { Icon(Icons.Default.AutoAwesome, contentDescription = null, modifier = Modifier.size(14.dp)) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = accentColor,
                                selectedLabelColor = Color.Black
                            )
                        )
                        apps.forEach { app ->
                            val chipAccent = parseHexColorOrAmber(app.accentHex)
                            FilterChip(
                                selected = activeApp?.appId == app.appId,
                                onClick = { selectApp(app) },
                                label = {
                                    Text("${app.name} v${app.version}", fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                                },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = chipAccent,
                                    selectedLabelColor = Color.Black
                                )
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
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = if (isNeuralLiveActive) "MORPHING · LFM3-1.7B GSQ-RCO" else "MORPHING · LOCAL SYNTHESIS",
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.Bold,
                                fontSize = 11.sp,
                                color = accentColor
                            )
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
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
                                        fontFamily = FontFamily.Monospace,
                                        fontWeight = FontWeight.SemiBold,
                                        fontSize = 10.sp,
                                        color = SelfwareColors.PhiGold,
                                        modifier = Modifier
                                            .background(SelfwareColors.PhiGold.copy(alpha = 0.14f), RoundedCornerShape(999.dp))
                                            .padding(horizontal = 6.dp, vertical = 2.dp)
                                    )
                                }
                                PhiStatusPill(mood = phiMood)
                            }
                        }
                        LivingTelemetryShimmerRibbon(accentColor = accentColor, calmMode = calmMode)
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
                                color = SelfwareColors.PhiGold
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
                        modifier = Modifier.weight(1f)
                    )
                }

                HorizontalDivider(color = SelfwareColors.Hairline)

                // On-device voice & instruction dock
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.Panel)
                        .padding(12.dp),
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
                    if (isListening && activeApp != null) {
                        QuickVoiceMorphChipBar()
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        OutlinedTextField(
                            value = typedInstruction,
                            onValueChange = { typedInstruction = it },
                            placeholder = { Text("Speak or type to morph this app...") },
                            singleLine = true,
                            modifier = Modifier
                                .weight(1f)
                                .focusRequester(composerFocusRequester)
                        )
                        Spacer(Modifier.width(8.dp))
                        IconButton(
                            onClick = {
                                val prompt = typedInstruction
                                typedInstruction = ""
                                handleInstruction(prompt)
                            },
                            enabled = typedInstruction.isNotBlank()
                        ) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Filled.Send,
                                contentDescription = "Run local voice morph command",
                                tint = accentColor
                            )
                        }
                    }
                }
            }

            // Compact animated Phi companion dock when an active Micro-App is open.
            if (activeApp != null) {
                val dockBorderColor = if (isListening) SelfwareColors.StatusVerified else accentColor
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
                    border = BorderStroke(1.5.dp, dockBorderColor.copy(alpha = 0.7f)),
                    shape = RoundedCornerShape(999.dp),
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(end = 14.dp, bottom = 148.dp)
                        .shadow(10.dp, RoundedCornerShape(999.dp))
                        .clickable {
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
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier.padding(start = 6.dp, end = 12.dp, top = 4.dp, bottom = 4.dp)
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
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                text = if (isListening) "Stop" else "Ask Phi",
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.Bold,
                                fontSize = 11.sp,
                                color = if (isListening) SelfwareColors.StatusVerified else SelfwareColors.TextPrimary
                            )
                            Text(
                                text = phiMood.spec.label,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        Icon(
                            imageVector = if (isListening) Icons.Default.Stop else Icons.Default.GraphicEq,
                            contentDescription = null,
                            tint = dockBorderColor,
                            modifier = Modifier.size(18.dp)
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
                    emerald.copy(alpha = if (pulseActive) 0.24f else 0.14f),
                    RoundedCornerShape(999.dp)
                )
                .border(
                    BorderStroke(
                        if (pulseActive) 1.4.dp else 1.dp,
                        emerald.copy(alpha = if (pulseActive) 0.92f else 0.48f)
                    ),
                    RoundedCornerShape(999.dp)
                )
                .padding(horizontal = 7.dp, vertical = 2.dp)
                .semantics { contentDescription = "KV prefix reuse: $reusedPrefixTokens tokens" }
        ) {
            Text(
                text = "KV REUSE ⚡ $reusedPrefixTokens tok",
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                fontSize = 10.sp,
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
        modifier: Modifier = Modifier
    ) {
        val phiSpeechBubbleText = when (voiceState) {
            is VoiceGuideState.Listening ->
                if (isLocalPcmOnly) {
                    localPcmStatusHint ?: VoiceGuideManager.DEFAULT_LOCAL_PCM_HINT
                } else {
                    voiceState.partialTranscript.ifBlank { "Listening strictly on-device... tap Phi to finish." }
                }
            is VoiceGuideState.RoutingIntent ->
                "Routing \"${voiceState.transcript}\" locally with FunctionGemma..."
            is VoiceGuideState.BuildingMicroApp ->
                "Morphing \"${voiceState.instruction}\" into native Compose widgets..."
            is VoiceGuideState.Speaking ->
                voiceState.reply
            is VoiceGuideState.Error ->
                voiceState.message
            is VoiceGuideState.UnavailableOnDevice ->
                "Tap a prompt below or type an instruction — on-device speech pack is not installed yet."
            VoiceGuideState.Idle -> if (isMorphing) {
                "Morphing \"$morphPrompt\" locally..."
            } else {
                "Hi! I'm Phi. Tap me to speak on-device or choose a micro-app morph below."
            }
        }

        Column(
            modifier = modifier
                .verticalScroll(rememberScrollState())
                .padding(start = 18.dp, end = 18.dp, top = 14.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                HonestStatusBadge(
                    if (airGapHardLock) "AIR-GAP · 0 B CLOUD" else "LOCAL LAN ENABLED",
                    if (airGapHardLock) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                )
                HonestStatusBadge(
                    activeComputeBackendLabel,
                    if (isNeuralLiveActive) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            }

            // Hero Animated Phi the Fox Stage + Status Pill + Live Speech Bubble
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(
                    1.5.dp,
                    (if (isListening) SelfwareColors.StatusVerified else accentColor).copy(alpha = 0.55f)
                ),
                shape = RoundedCornerShape(18.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 12.dp)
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
                            if (isListening) {
                                voiceGuide.stopListeningAndCommit()
                            } else {
                                requestMicAndStartVoice(seedPrompt = null)
                            }
                        }
                    )

                    if (isListening) {
                        QuickVoiceMorphChipBar()
                    }

                    PhiStatusPill(mood = phiMood)

                    // Live speech bubble
                    Card(
                        colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(
                                imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                                contentDescription = null,
                                tint = if (isListening) SelfwareColors.StatusVerified else accentColor,
                                modifier = Modifier.size(18.dp)
                            )
                            Text(
                                text = phiSpeechBubbleText,
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.weight(1f)
                            )
                        }
                    }
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = "Speak to become any app.",
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                Text(
                    text = "On-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO morphs this screen into native Material 3 Jetpack Compose widgets encrypted with Android StrongBox/TEE.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }

            Text(
                text = "TRY SPEAKING OR TAPPING A MORPH",
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextMuted
            )

            VOICE_EXAMPLE_CHIPS.forEach { example ->
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { handleInstruction(example) }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Icon(Icons.Default.Mic, contentDescription = null, tint = accentColor, modifier = Modifier.size(18.dp))
                        Text(
                            text = "\"$example\"",
                            style = MaterialTheme.typography.bodyMedium,
                            color = SelfwareColors.TextPrimary,
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
            }

            statusMessage?.let { msg ->
                Text(
                    text = msg,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    color = SelfwareColors.StatusPartial
                )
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
        when (voiceState) {
            VoiceGuideState.Idle -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.weight(1f)
                    ) {
                        val timingSuffix = lastTimingsMs["total_ms"]?.let {
                            String.format(Locale.US, " · %.0fms", it)
                        }.orEmpty()
                        Text(
                            text = "On-Device · ${thermalLevel.label}$timingSuffix",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextMuted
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
                        Text(captureMode.label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = accentColor)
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
                    color = if (isLocalPcmOnly) SelfwareColors.StatusVerified else accentColor,
                    modifier = Modifier.weight(1f)
                )
            }
            is VoiceGuideState.RoutingIntent -> Text(
                text = "Routing locally (FunctionGemma 270M): \"${voiceState.transcript}\"",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = SelfwareColors.StatusInfo
            )
            is VoiceGuideState.BuildingMicroApp -> Text(
                text = "Morphing ui.json (LFM3-1.7B): ${voiceState.streamedTokens.takeLast(64)}",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = SelfwareColors.PhiGold
            )
            is VoiceGuideState.Speaking -> Text(
                text = "Speaking offline: ${voiceState.reply}",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = SelfwareColors.StatusVerified
            )
            is VoiceGuideState.UnavailableOnDevice -> Text(
                text = voiceState.reason,
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.StatusBlocked
            )
            is VoiceGuideState.Error -> Text(
                text = voiceState.message,
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.StatusBlocked
            )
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

    private fun initializeClient(mode: PrivacyMode) {
        airGapHardLock = (mode == PrivacyMode.SOVEREIGN_DEVICE_ONLY)
        sovereignLanPairingEnabled = (mode == PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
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
            statusMessage = null
            lastOperationFailed = false
            refreshFromCore()
            loadLocalModels()
        } catch (err: Exception) {
            lastOperationFailed = true
            statusMessage = err.message ?: "Unable to initialize native Rust substrate."
        }
    }

    private fun loadLocalModels() {
        val activeClient = client ?: return
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val report = activeClient.loadModels(modelsDir)
                val updatedLedger = runCatching { activeClient.privacyLedger() }.getOrNull()
                withContext(Dispatchers.Main) {
                    modelsReport = report
                    inferenceMode = if (report.isNeuralLiveReady) InferenceMode.NEURAL_LIVE else InferenceMode.OFFLINE_DETERMINISTIC
                    if (updatedLedger != null) {
                        ledger = updatedLedger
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
                    apps = loadedApps
                    activeApp?.let { current ->
                        loadedApps.firstOrNull { it.appId == current.appId }?.let { selectApp(it) }
                    }
                    ledger = currentLedger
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
                    isMorphing = false
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    inferenceMode = result.inferenceMode
                    lastTimingsMs = result.timingsMs
                    if (result.generatedTokens > 0) {
                        streamedTokenCount = max(streamedTokenCount, result.generatedTokens)
                    }
                    triggerKvReusePulse(result.reusedPrefixTokens)
                    if (updatedLedger != null) {
                        ledger = updatedLedger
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
                    isMorphing = false
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message
                    voiceGuide.cancel()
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
            statusMessage = "Native libselfware_mobile.so is not loaded."
            return
        }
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
                    lastOperationSucceeded = false
                    lastOperationFailed = true
                    statusMessage = err.message
                }
            }
        }
    }

    private fun rollbackApp(appId: String) {
        val activeClient = client ?: return
        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val reverted = activeClient.rollbackMicroApp(appId)
                val updatedList = activeClient.listMicroApps()
                withContext(Dispatchers.Main) {
                    lastOperationSucceeded = true
                    lastOperationFailed = false
                    apps = updatedList
                    selectApp(reverted)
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

    companion object {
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

        internal fun mapAndroidThermalStatus(status: Int): MobileThermalLevel = when (status) {
            PowerManager.THERMAL_STATUS_NONE,
            PowerManager.THERMAL_STATUS_LIGHT -> MobileThermalLevel.NOMINAL
            PowerManager.THERMAL_STATUS_MODERATE -> MobileThermalLevel.FAIR
            PowerManager.THERMAL_STATUS_SEVERE -> MobileThermalLevel.SERIOUS
            else -> MobileThermalLevel.CRITICAL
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
