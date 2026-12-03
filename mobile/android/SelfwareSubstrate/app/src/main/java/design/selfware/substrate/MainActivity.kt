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
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Widgets
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.MobileLifecycleEvent
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.ModelManagerScreen
import design.selfware.substrate.ui.PrivacyLedgerScreen
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.voice.VoiceCaptureMode
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceGuideState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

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
            SelfwareSubstrateTheme {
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
                        icon = { Icon(Icons.Default.Widgets, contentDescription = "Substrate") },
                        label = { Text("Substrate") }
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
                    0 -> WorkspaceTab(voiceState = voiceState, captureMode = captureMode)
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
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }
    }

    @Composable
    private fun WorkspaceTab(
        voiceState: VoiceGuideState,
        captureMode: VoiceCaptureMode
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            val currentBundle = activeApp
            if (currentBundle != null) {
                SubstrateRenderer(
                    bundle = currentBundle,
                    appState = activeAppState,
                    onStateChanged = { k, v -> activeAppState = activeAppState + (k to v) },
                    onAction = { action, state ->
                        activeAppState = state
                        handleInstruction("Handle action '$action' with state $state")
                    },
                    onVoicePrompt = { prompt -> requestMicAndStartVoice(seedPrompt = prompt) },
                    onRollback = { appId -> rollbackApp(appId) },
                    modifier = Modifier.weight(1f)
                )
            } else {
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    HonestStatusBadge(
                        if (airGapHardLock) "AIR-GAP · 0 B CLOUD" else "LOCAL LAN ENABLED",
                        if (airGapHardLock) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                    )
                    Text(
                        text = "Speak or type to build your first local micro-app.",
                        style = MaterialTheme.typography.titleMedium,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = "Micro-apps compile to declarative ui.json schemas rendered natively with Jetpack Compose and saved in your StrongBox/TEE encrypted vault.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = SelfwareColors.TextSecondary
                    )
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

            HorizontalDivider(color = SelfwareColors.Hairline)

            // On-device voice & instruction dock
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(SelfwareColors.Panel)
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                VoiceStateBanner(voiceState = voiceState, captureMode = captureMode)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = typedInstruction,
                        onValueChange = { typedInstruction = it },
                        placeholder = { Text("Describe a micro-app or edit locally...") },
                        singleLine = true,
                        modifier = Modifier.weight(1f)
                    )
                    Spacer(Modifier.width(8.dp))
                    TextButton(
                        onClick = {
                            val prompt = typedInstruction
                            typedInstruction = ""
                            handleInstruction(prompt)
                        }
                    ) {
                        Text("Run", color = SelfwareColors.PhiAmber)
                    }
                    val isListening = voiceState is VoiceGuideState.Listening
                    IconButton(
                        onClick = {
                            if (isListening) {
                                voiceGuide.stopListeningAndCommit()
                            } else {
                                requestMicAndStartVoice(seedPrompt = null)
                            }
                        }
                    ) {
                        Icon(
                            imageVector = if (isListening) Icons.Default.Stop else Icons.Default.Mic,
                            contentDescription = if (isListening) "Stop voice capture" else "Start on-device voice capture",
                            tint = if (isListening) SelfwareColors.StatusBlocked else SelfwareColors.PhiAmber
                        )
                    }
                }
            }
        }
    }

    @Composable
    private fun VoiceStateBanner(
        voiceState: VoiceGuideState,
        captureMode: VoiceCaptureMode
    ) {
        when (voiceState) {
            VoiceGuideState.Idle -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "On-Device Speech · Thermal: ${thermalLevel.label}",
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
                        Text(captureMode.label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.PhiAmber)
                    }
                }
            }
            is VoiceGuideState.Listening -> Text(
                text = voiceState.partialTranscript.ifEmpty { "Listening strictly on-device..." },
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = SelfwareColors.PhiAmber
            )
            is VoiceGuideState.RoutingIntent -> Text(
                text = "Routing locally (FunctionGemma 270M): \"${voiceState.transcript}\"",
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = SelfwareColors.StatusInfo
            )
            is VoiceGuideState.BuildingMicroApp -> Text(
                text = "Building ui.json (LFM3-1.7B): ${voiceState.streamedTokens.takeLast(64)}",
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
        } catch (err: Exception) {
            statusMessage = err.message ?: "Unable to initialize native Rust substrate."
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
                    if (activeApp == null && loadedApps.isNotEmpty()) {
                        activeApp = loadedApps.first()
                        activeAppState = loadedApps.first().state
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
        val fallbackId = activeApp?.appId ?: "microapp-${System.currentTimeMillis() / 1000}"

        lifecycleScope.launch(Dispatchers.IO) {
            try {
                val intent = activeClient.routeVoiceIntent(trimmed)
                val targetId = intent.targetAppId ?: fallbackId
                val acc = StringBuilder()
                val updated = activeClient.buildOrEditMicroApp(targetId, trimmed) { token ->
                    acc.append(token)
                    voiceGuide.reportBuildingProgress(trimmed, acc.toString())
                    true
                }
                val updatedList = activeClient.listMicroApps()
                val updatedLedger = activeClient.privacyLedger()
                withContext(Dispatchers.Main) {
                    apps = updatedList.ifEmpty { listOf(updated) }
                    activeApp = updated
                    activeAppState = updated.state
                    ledger = updatedLedger
                    val spoken = intent.spokenReply.ifEmpty {
                        "Updated ${updated.name} to version ${updated.version}."
                    }
                    voiceGuide.speakLocalReply(spoken)
                }
            } catch (err: Exception) {
                withContext(Dispatchers.Main) {
                    statusMessage = err.message
                    voiceGuide.cancel()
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
                    activeApp = reverted
                    activeAppState = reverted.state
                    apps = updatedList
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
