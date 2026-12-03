package design.selfware.substrate

import android.Manifest
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.PowerManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Send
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
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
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
import design.selfware.substrate.ui.ModelManagerScreen
import design.selfware.substrate.ui.PrivacyLedgerScreen
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.ui.parseHexColorOrAmber
import design.selfware.substrate.voice.VoiceCaptureMode
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.Locale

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
    private var lastTimingsMs by mutableStateOf<Map<String, Double>>(emptyMap())
    private var airGapHardLock by mutableStateOf(true)
    private var sovereignLanPairingEnabled by mutableStateOf(false)
    private var strongBoxBacked by mutableStateOf(false)
    private var typedInstruction by mutableStateOf("")
    private var statusMessage by mutableStateOf<String?>(null)
    private var thermalLevel by mutableStateOf(MobileThermalLevel.NOMINAL)
    private var ledger by mutableStateOf(defaultEmptyLedger())

    private var pendingVoiceSeedPrompt: String? = null

    private val thermalListener = PowerManager.OnThermalStatusChangedListener { status ->
        val mapped = mapAndroidThermalStatus(status)
        thermalLevel = mapped
        client?.onLifecycleEvent(MobileLifecycleEvent.THERMAL_CHANGE, mapped)
    }

    private val audioPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) {
            val seed = pendingVoiceSeedPrompt
            pendingVoiceSeedPrompt = null
            voiceGuide.startListening(seedPrompt = seed)
        } else {
            statusMessage = "RECORD_AUDIO permission denied. Type instructions below or grant microphone permission."
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        modelsDir = File(noBackupFilesDir, "models").apply { mkdirs() }
        vaultDir = File(noBackupFilesDir, "vault").apply { mkdirs() }
        keystoreManager = StrongBoxKeystoreManager(this)
        strongBoxBacked = keystoreManager.isStrongBoxSupportedByDevice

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
        powerManager?.removeThermalStatusListener(thermalListener)
        voiceGuide.shutdown()
        client?.close()
        client = null
        super.onDestroy()
    }

    private val isNeuralLiveActive: Boolean
        get() = inferenceMode == InferenceMode.NEURAL_LIVE || (modelsReport?.isNeuralLiveReady == true)

    @Composable
    private fun SubstrateAppScaffold() {
        val voiceState by voiceGuide.state.collectAsState()
        val captureMode by voiceGuide.captureMode.collectAsState()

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
                    0 -> VoiceMorphCanvasTab(voiceState = voiceState, captureMode = captureMode)
                    1 -> PrivacyLedgerScreen(
                        ledger = ledger,
                        airGapHardLock = airGapHardLock,
                        sovereignLanPairingEnabled = sovereignLanPairingEnabled,
                        strongBoxBacked = strongBoxBacked,
                        onRefresh = { refreshFromCore() },
                        onPrivacyModeChanged = { nextMode -> initializeClient(nextMode) },
                        modifier = Modifier.fillMaxSize()
                    )
                    2 -> ModelManagerScreen(
                        modelsDir = modelsDir,
                        airGapHardLock = airGapHardLock,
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
        captureMode: VoiceCaptureMode
    ) {
        val accentColor = parseHexColorOrAmber(activeRenderedState?.accentHex ?: activeApp?.accentHex)
        val isListening = voiceState is VoiceGuideState.Listening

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

                // Live streaming morph progress banner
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
                        }
                        LinearProgressIndicator(
                            modifier = Modifier.fillMaxWidth(),
                            color = accentColor,
                            trackColor = SelfwareColors.Hairline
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
                    VoiceStateBanner(voiceState = voiceState, captureMode = captureMode, accentColor = accentColor)
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        OutlinedTextField(
                            value = typedInstruction,
                            onValueChange = { typedInstruction = it },
                            placeholder = { Text("Speak or type to morph this app...") },
                            singleLine = true,
                            modifier = Modifier.weight(1f)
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
                                imageVector = Icons.Default.Send,
                                contentDescription = "Run local voice morph command",
                                tint = accentColor
                            )
                        }
                    }
                }
            }

            // Prominent floating glowing Voice Morph Orb
            val orbColor = if (isListening) SelfwareColors.StatusBlocked else accentColor
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = 18.dp, bottom = 104.dp)
                    .size(66.dp)
                    .clip(CircleShape)
                    .background(orbColor.copy(alpha = if (isListening || isMorphing) 0.34f else 0.18f))
                    .clickable {
                        if (isListening) {
                            voiceGuide.stopListeningAndCommit()
                        } else {
                            requestMicAndStartVoice(seedPrompt = null)
                        }
                    }
                    .semantics {
                        contentDescription = if (isListening) "Stop voice morph capture" else "Start Voice Morph Orb"
                    }
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .size(54.dp)
                        .shadow(10.dp, CircleShape)
                        .clip(CircleShape)
                        .background(
                            Brush.linearGradient(
                                colors = listOf(orbColor, SelfwareColors.PhiGold)
                            )
                        )
                ) {
                    Icon(
                        imageVector = if (isListening) Icons.Default.Stop else Icons.Default.GraphicEq,
                        contentDescription = null,
                        tint = Color.White,
                        modifier = Modifier.size(26.dp)
                    )
                }
            }
        }
    }

    @Composable
    private fun HeroVoiceMorphCanvas(
        accentColor: Color,
        isListening: Boolean,
        modifier: Modifier = Modifier
    ) {
        Column(
            modifier = modifier
                .verticalScroll(rememberScrollState())
                .padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 92.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp)
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                HonestStatusBadge(
                    if (airGapHardLock) "AIR-GAP · 0 B CLOUD" else "LOCAL LAN ENABLED",
                    if (airGapHardLock) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                )
                HonestStatusBadge(
                    if (isNeuralLiveActive) "NEURAL LIVE" else "OFFLINE DETERMINISTIC",
                    if (isNeuralLiveActive) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "Speak to become any app.",
                    style = MaterialTheme.typography.headlineMedium,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                Text(
                    text = "On-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO morphs this screen into native Material 3 Jetpack Compose widgets encrypted with Android StrongBox/TEE.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = SelfwareColors.TextSecondary
                )
            }

            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.5.dp, (if (isListening) SelfwareColors.StatusBlocked else accentColor).copy(alpha = 0.6f)),
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable {
                        if (isListening) voiceGuide.stopListeningAndCommit()
                        else requestMicAndStartVoice(seedPrompt = null)
                    }
            ) {
                Row(
                    modifier = Modifier.padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier
                            .size(52.dp)
                            .clip(CircleShape)
                            .background(
                                Brush.radialGradient(
                                    colors = listOf(
                                        if (isListening) SelfwareColors.StatusBlocked else accentColor,
                                        (if (isListening) SelfwareColors.StatusBlocked else accentColor).copy(alpha = 0.2f)
                                    )
                                )
                            )
                    ) {
                        Icon(
                            imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                            contentDescription = null,
                            tint = Color.White
                        )
                    }
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            text = if (isListening) "Listening strictly on-device..." else "Tap Voice Morph Orb to Speak",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            text = if (isNeuralLiveActive) InferenceMode.NEURAL_LIVE.displayLabel else InferenceMode.OFFLINE_DETERMINISTIC.displayLabel,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = if (isNeuralLiveActive) SelfwareColors.StatusVerified else SelfwareColors.StatusPartial
                        )
                    }
                }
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
        accentColor: Color
    ) {
        when (voiceState) {
            VoiceGuideState.Idle -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    val timingSuffix = lastTimingsMs["total_ms"]?.let {
                        String.format(Locale.US, " · %.0fms", it)
                    }.orEmpty()
                    Text(
                        text = "On-Device · Thermal: ${thermalLevel.label}$timingSuffix",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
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
            is VoiceGuideState.Listening -> Text(
                text = voiceState.partialTranscript.ifEmpty { "Listening strictly on-device..." },
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = accentColor
            )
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
            refreshFromCore()
            loadLocalModels()
        } catch (err: Exception) {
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
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        val currentAppId = activeApp?.appId

        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val acc = StringBuilder()
                val result = activeClient.voiceCommand(
                    transcript = trimmed,
                    activeAppId = currentAppId
                ) { token ->
                    acc.append(token)
                    val snapshot = acc.toString()
                    voiceGuide.reportBuildingProgress(trimmed, snapshot)
                    runOnUiThread { morphStreamPreview = snapshot }
                    true
                }
                val updatedList = runCatching { activeClient.listMicroApps() }.getOrDefault(emptyList())
                val updatedLedger = result.privacyLedger ?: runCatching { activeClient.privacyLedger() }.getOrNull()

                withContext(Dispatchers.Main) {
                    isMorphing = false
                    inferenceMode = result.inferenceMode
                    lastTimingsMs = result.timingsMs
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
                    apps = updatedList
                    selectApp(reverted)
                    voiceGuide.speakLocalReply("Rolled back ${reverted.name} to version ${reverted.version}.")
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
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
