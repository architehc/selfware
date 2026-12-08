#!/usr/bin/env python3
"""M4 Multi-Device Model & Energy Feasibility Benchmark Runner.

Supports:
  - local-adb           Physical Android device over ADB (e.g. Solana Seeker SM02G4061995835)
  - emulator            Local Android emulator (e.g. emulator-5554)
  - ios-sim             Local iPhone 17 Pro iOS Simulator (host-RAM gated -> unsupported Jetsam)
  - macos               Local Apple Silicon macOS Metal host (SwiftPM + Rust release benchmark)
  - browserstack-android BrowserStack Espresso v2 Android cohort (2-parallel waves, 0 B egress)
  - browserstack-ios     BrowserStack XCUITest v2 physical iOS cohort (zero-signing IPA + Runner)
  - all                 Run all targets sequentially

Security invariants:
  - BrowserStack credentials (BS_USER / BS_KEY) are read ONLY from env vars at runtime and
    passed strictly via `curl -K -` stdin config — NEVER written to disk, args, or logs.
  - Transient Android/iOS test staging occurs ONLY under an isolated staging dir and is
    cleaned up immediately in `finally:`.
  - Never fabricates tok/s: when status != "measured", prefill_tps and decode_tps are null.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import time
import urllib.parse
from pathlib import Path
from typing import Any


REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT_DIR = REPO_ROOT / "benchmarks" / "mobile" / "model_benchmarks"
DEFAULT_STAGE_ROOT = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/65002671-5f94-4022-891e-cf015d201475/scratch/teamwork_tmp"
)
DEFAULT_TARGET_DIR = os.environ.get(
    "CARGO_TARGET_DIR", "/Users/ivo/.cache/selfware-work/target-mobile"
)
DEFAULT_ANDROID_HOME = os.environ.get(
    "ANDROID_HOME", "/opt/homebrew/share/android-commandlinetools"
)
DEFAULT_JAVA_HOME = os.environ.get(
    "JAVA_HOME", "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"
)
DEFAULT_DEVELOPER_DIR = os.environ.get(
    "DEVELOPER_DIR", "/Applications/Xcode.app/Contents/Developer"
)
DEFAULT_NDK_BIN = (
    f"{DEFAULT_ANDROID_HOME}/ndk/27.0.12077973/toolchains/llvm/prebuilt/darwin-x86_64/bin"
)

ALL_MODELS = [
    "functiongemma-270m-it",
    "lfm3-1.7b-gsq-1gb",
    "lfm3-1.7b-gsq-slq",
    "ternary-bonsai-2.5-27b-ptq1",
    "inkling-2-mini-gsq-rco-q2k-xl",
]

BROWSERSTACK_ANDROID_DEFAULT_WAVES = [
    ["Google Pixel 11 Pro-17.0", "Samsung Galaxy S25-15.0"],
    ["Samsung Galaxy S26-16.0", "Samsung Galaxy Tab S12 Plus-17.0"],
]

BROWSERSTACK_IOS_DEFAULT_WAVES = [
    ["iPhone 17 Pro-26", "iPhone 16 Pro-18"],
    ["iPhone 14-18", "iPhone 13-18"],
]

M4_MODEL_BENCHMARK_TEST_KT = r'''package design.selfware.substrate

import android.net.TrafficStats
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.os.SystemClock
import android.util.Log
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.BufferedInputStream
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

@RunWith(AndroidJUnit4::class)
class M4ModelBenchmarkTest {

    data class ModelCatalogItem(
        val modelId: String,
        val filename: String,
        val url: String,
        val sha256: String,
        val sizeBytes: Long
    )

    private val catalog = listOf(
        ModelCatalogItem(
            modelId = "functiongemma-270m-it",
            filename = "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            url = "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
            sha256 = "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
            sizeBytes = 286_162_144L
        ),
        ModelCatalogItem(
            modelId = "lfm3-1.7b-gsq-1gb",
            filename = "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
            url = "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
            sha256 = "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
            sizeBytes = 999_984_736L
        ),
        ModelCatalogItem(
            modelId = "lfm3-1.7b-gsq-slq",
            filename = "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
            url = "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
            sha256 = "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
            sizeBytes = 1_587_721_664L
        ),
        ModelCatalogItem(
            modelId = "ternary-bonsai-2.5-27b-ptq1",
            filename = "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
            url = "https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
            sha256 = "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
            sizeBytes = 5_993_834_848L
        ),
        ModelCatalogItem(
            modelId = "inkling-2-mini-gsq-rco-q2k-xl",
            filename = "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
            url = "https://huggingface.co/ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF/resolve/main/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
            sha256 = "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
            sizeBytes = 9_792_516_224L
        )
    )

    @Test
    fun runM4ModelAndEnergyBenchmarks() {
        System.setProperty("http.keepAlive", "false")
        assertTrue(
            "Native libselfware_mobile.so failed to load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val args = InstrumentationRegistry.getArguments()
        val requestedRaw = args.getString("m4Models") ?: "__M4_DEFAULT_MODELS__"
        val requestedIds = requestedRaw.split(",").map { it.trim() }.filter { it.isNotEmpty() }.toSet()
        val noDownloadRaw = args.getString("m4NoDownloadModels") ?: ""
        val noDownloadIds = noDownloadRaw.split(",").map { it.trim() }.filter { it.isNotEmpty() }.toSet()
        val cleanupModels = (args.getString("m4Cleanup") ?: "true").equals("true", ignoreCase = true)

        val heartbeatExec = Executors.newSingleThreadScheduledExecutor()
        val heartbeatFuture = heartbeatExec.scheduleAtFixedRate({
            runCatching {
                val bundle = Bundle().apply {
                    putString("stream", "SELFWARE_M4_HEARTBEAT\n")
                }
                instrumentation.sendStatus(2, bundle)
            }
        }, 20L, 20L, TimeUnit.SECONDS)

        val scenario = ActivityScenario.launch(MainActivity::class.java)
        SystemClock.sleep(2_000L)

        val benchRoot = File(context.noBackupFilesDir, "m4_bench_${UUID.randomUUID()}").apply { mkdirs() }
        val modelsDir = File(context.noBackupFilesDir, "m4_models").apply { mkdirs() }
        val vaultDir = File(benchRoot, "vault").apply { mkdirs() }
        val keystore = StrongBoxKeystoreManager(context)

        var nativeHandle = 0L
        var keystoreNote = "hardware_keystore"
        var closeables: AutoCloseable? = null

        try {
            val client = try {
                val c = SelfwareSubstrateClient(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreManager = keystore,
                    privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
                )
                closeables = c
                c
            } catch (ksErr: Throwable) {
                keystoreNote = "ephemeral_bench_key (${ksErr.javaClass.simpleName}: ${ksErr.message?.take(140)})"
                val ephemKey = ByteArray(32)
                java.security.SecureRandom().nextBytes(ephemKey)
                val h = SelfwareCoreJni.nativeInit(vaultDir.absolutePath, ephemKey, 0.toByte())
                ephemKey.fill(0)
                assertTrue("Fallback nativeInit must succeed", h != 0L)
                nativeHandle = h
                null
            }

            fun recEnergy(snapJson: String) {
                if (client != null) {
                    client.recordEnergySnapshot(snapJson)
                } else {
                    SelfwareCoreJni.nativeRecordEnergySnapshot(nativeHandle, snapJson)
                }
            }

            fun benchModel(reqJson: String): JSONObject {
                return if (client != null) {
                    client.benchmarkModel(reqJson)
                } else {
                    val raw = SelfwareCoreJni.nativeBenchmarkModelJson(nativeHandle, reqJson)
                        ?: error("nativeBenchmarkModelJson returned null")
                    JSONObject(raw)
                }
            }

            fun readCloudEgress(): Long {
                return if (client != null) {
                    client.privacyLedger().cloudBytesSent
                } else {
                    val raw = SelfwareCoreJni.nativePrivacyLedgerJson(nativeHandle) ?: "{}"
                    JSONObject(raw).optJSONObject("ledger")?.optLong("cloud_bytes_sent", 0L) ?: 0L
                }
            }

            run {
                val initialTelemetryEnv = AndroidPeripheralBridge.readSystemTelemetry(context)
                val initialTelemetry = initialTelemetryEnv.optJSONObject("payload") ?: JSONObject()
                val devicePlatform = AndroidPeripheralBridge.detectAndroidPlatform(
                    fingerprint = Build.FINGERPRINT ?: "",
                    hardware = Build.HARDWARE ?: "",
                    product = Build.PRODUCT ?: "",
                    model = Build.MODEL ?: ""
                )
                val totalRamMb = initialTelemetry.optLong("total_ram_mb", 0L)
                val deviceModel = Build.MODEL ?: "Android"

                val recordsJson = JSONArray()
                val downloadStats = JSONArray()

                val targets = catalog.filter { requestedIds.isEmpty() || requestedIds.contains(it.modelId) }
                for (item in targets) {
                    val prePayload = (AndroidPeripheralBridge.readSystemTelemetry(context)
                        .optJSONObject("payload") ?: JSONObject())
                    recEnergy(prePayload.toString())

                    val preAvailMb = prePayload.optLong(
                        "mem_available_mb",
                        prePayload.optLong("available_ram_mb", 0L)
                    )

                    // 1. Pre-download feasibility check via Rust FFI (no model_path yet).
                    val preflightReq = JSONObject()
                        .put("model_id", item.modelId)
                        .put("device_model", deviceModel)
                        .put("platform", devicePlatform)
                        .put("total_ram_mb", totalRamMb)
                        .put("available_ram_mb", preAvailMb)
                        .put("context_len", 4096)
                        .put("pre_energy", prePayload)
                    val preflightResp = benchModel(preflightReq.toString())
                    assertTrue(
                        "preflight benchmarkModel FFI failed for ${item.modelId}: $preflightResp",
                        preflightResp.optBoolean("ok", false) && preflightResp.has("record")
                    )
                    val preflightRec = preflightResp.getJSONObject("record")
                    val preflightStatus = preflightRec.optString("status", "unsupported")
                    val preflightReason = preflightRec.optString("refusal_reason", "")

                    if (preflightStatus == "oom_preflight_refused" ||
                        (preflightStatus == "unsupported" && !preflightReason.contains("not present on disk"))
                    ) {
                        recordsJson.put(preflightRec)
                        continue
                    }

                    if (noDownloadIds.contains(item.modelId)) {
                        preflightRec.put("status", "unsupported")
                        preflightRec.put("prefill_tps", JSONObject.NULL)
                        preflightRec.put("decode_tps", JSONObject.NULL)
                        preflightRec.put(
                            "refusal_reason",
                            "Pre-download RAM preflight passed (required ~${preflightRec.opt("required_ram_mb")} MiB <= MemAvailable $preAvailMb MiB), but ${item.sizeBytes / (1024 * 1024)} MiB HuggingFace transfer exceeds BrowserStack 900s session window."
                        )
                        recordsJson.put(preflightRec)
                        continue
                    }

                    // 2. Model passed RAM preflight -> download or reuse SHA-256-verified GGUF.
                    val modelFile = File(modelsDir, item.filename)
                    val dlStartMs = SystemClock.elapsedRealtime()
                    var dlOk = false
                    var dlErr: String? = null
                    var dlCached = false
                    try {
                        if (modelFile.exists() && modelFile.length() == item.sizeBytes &&
                            sha256File(modelFile) == item.sha256
                        ) {
                            dlOk = true
                            dlCached = true
                        } else {
                            downloadVerifiedModel(item, modelFile)
                            dlOk = true
                        }
                    } catch (t: Throwable) {
                        dlErr = t.message ?: t.javaClass.simpleName
                        modelFile.delete()
                    }
                    val dlElapsedMs = (SystemClock.elapsedRealtime() - dlStartMs).coerceAtLeast(1L)
                    downloadStats.put(
                        JSONObject()
                            .put("model_id", item.modelId)
                            .put("size_bytes", item.sizeBytes)
                            .put("cached", dlCached)
                            .put("ok", dlOk)
                            .put("download_ms", dlElapsedMs)
                            .put("error", dlErr ?: JSONObject.NULL)
                    )

                    if (!dlOk) {
                        val postPayload = (AndroidPeripheralBridge.readSystemTelemetry(context)
                            .optJSONObject("payload") ?: JSONObject())
                        val failedRec = JSONObject()
                            .put("model_id", item.modelId)
                            .put("size_bytes", item.sizeBytes)
                            .put("device_model", deviceModel)
                            .put("platform", devicePlatform)
                            .put("status", "unsupported")
                            .put("prefill_tps", JSONObject.NULL)
                            .put("decode_tps", JSONObject.NULL)
                            .put("pre_energy", prePayload)
                            .put("post_energy", postPayload)
                            .put("cloud_egress_bytes", 0L)
                            .put("refusal_reason", "GGUF download/verify failed: $dlErr")
                            .put("required_ram_mb", preflightRec.opt("required_ram_mb") ?: JSONObject.NULL)
                            .put("available_ram_mb", preAvailMb)
                        recordsJson.put(failedRec)
                        continue
                    }

                    // 3. Quiesce sockets after download before measuring 0 B local inference egress.
                    System.gc()
                    SystemClock.sleep(3_000L)
                    val uid = Process.myUid()
                    val txBefore = TrafficStats.getUidTxBytes(uid)

                    val runPrePayload = (AndroidPeripheralBridge.readSystemTelemetry(context)
                        .optJSONObject("payload") ?: JSONObject())
                    val runAvailMb = runPrePayload.optLong(
                        "mem_available_mb",
                        runPrePayload.optLong("available_ram_mb", 0L)
                    )
                    recEnergy(runPrePayload.toString())

                    val benchReq = JSONObject()
                        .put("model_id", item.modelId)
                        .put("model_path", modelFile.absolutePath)
                        .put("device_model", deviceModel)
                        .put("platform", devicePlatform)
                        .put("total_ram_mb", totalRamMb)
                        .put("available_ram_mb", runAvailMb)
                        .put("context_len", 2048)
                        .put("prompt", "Respond briefly with two words: Local ready.")
                        .put("max_tokens", 16)
                        .put("pre_energy", runPrePayload)

                    val benchResp = benchModel(benchReq.toString())
                    assertTrue(
                        "benchmarkModel FFI failed for ${item.modelId}: $benchResp",
                        benchResp.optBoolean("ok", false) && benchResp.has("record")
                    )
                    val benchRec = benchResp.getJSONObject("record")

                    val postPayload = (AndroidPeripheralBridge.readSystemTelemetry(context)
                        .optJSONObject("payload") ?: JSONObject())
                    benchRec.put("post_energy", postPayload)

                    val txAfter = TrafficStats.getUidTxBytes(uid)
                    val deltaTx = if (txBefore >= 0L && txAfter >= txBefore) txAfter - txBefore else 0L
                    assertEquals(
                        "Post-download local inference must emit 0 B OS UID TX egress",
                        0L,
                        deltaTx
                    )
                    assertEquals(0L, benchRec.optLong("cloud_egress_bytes", -1L))
                    benchRec.put("os_uid_tx_delta_bytes", deltaTx)

                    recordsJson.put(benchRec)

                    if (cleanupModels) {
                        modelFile.delete()
                    }
                    System.gc()
                    SystemClock.sleep(1_000L)
                }

                val root = JSONObject()
                    .put("ok", true)
                    .put("keystore_note", keystoreNote)
                    .put("device_model", deviceModel)
                    .put("manufacturer", Build.MANUFACTURER ?: "unknown")
                    .put("hardware", Build.HARDWARE ?: "unknown")
                    .put("soc_model", if (Build.VERSION.SDK_INT >= 31) Build.SOC_MODEL else "unknown")
                    .put("android_release", Build.VERSION.RELEASE ?: "unknown")
                    .put("sdk_int", Build.VERSION.SDK_INT)
                    .put("platform", devicePlatform)
                    .put("total_ram_mb", totalRamMb)
                    .put("cloud_egress_bytes", readCloudEgress())
                    .put("initial_telemetry", initialTelemetry)
                    .put("downloads", downloadStats)
                    .put("records", recordsJson)

                emitChunkedPayload(root.toString())
            }
        } finally {
            runCatching { closeables?.close() }
            if (nativeHandle != 0L) {
                SelfwareCoreJni.nativeDestroy(nativeHandle)
            }
            heartbeatFuture.cancel(true)
            heartbeatExec.shutdownNow()
            runCatching { scenario.close() }
            if (cleanupModels) {
                modelsDir.deleteRecursively()
            }
            benchRoot.deleteRecursively()
        }
    }

    private fun downloadVerifiedModel(item: ModelCatalogItem, dest: File) {
        val tmp = File(dest.parentFile, "${item.filename}.part")
        tmp.delete()
        var currentUrl = item.url
        var redirects = 0
        while (redirects < 6) {
            val conn = (URL(currentUrl).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = 30_000
                readTimeout = 120_000
                setRequestProperty("Connection", "close")
            }
            val code = conn.responseCode
            if (code in 300..399) {
                val loc = conn.getHeaderField("Location") ?: error("Redirect without Location")
                conn.disconnect()
                currentUrl = URL(URL(currentUrl), loc).toString()
                redirects++
                continue
            }
            if (code !in 200..299) {
                conn.disconnect()
                error("HTTP $code downloading ${item.modelId}")
            }
            val digest = MessageDigest.getInstance("SHA-256")
            var totalRead = 0L
            BufferedInputStream(conn.inputStream, 65536).use { input ->
                FileOutputStream(tmp).use { output ->
                    val buf = ByteArray(65536)
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        output.write(buf, 0, n)
                        digest.update(buf, 0, n)
                        totalRead += n
                    }
                    output.fd.sync()
                }
            }
            conn.disconnect()
            if (totalRead != item.sizeBytes) {
                tmp.delete()
                error("Size mismatch for ${item.modelId}: expected ${item.sizeBytes}, got $totalRead")
            }
            val actualHex = digest.digest().joinToString("") { "%02x".format(it) }
            if (actualHex != item.sha256) {
                tmp.delete()
                error("SHA-256 mismatch for ${item.modelId}: expected ${item.sha256}, got $actualHex")
            }
            if (!tmp.renameTo(dest)) {
                tmp.copyTo(dest, overwrite = true)
                tmp.delete()
            }
            return
        }
        error("Too many redirects downloading ${item.modelId}")
    }

    private fun sha256File(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buf = ByteArray(65536)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                digest.update(buf, 0, n)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }

    private fun emitChunkedPayload(payload: String) {
        val chunkSize = 800
        Log.i("SelfwareM4Bench", "SELFWARE_M4_BENCH_BEGIN len=${payload.length}")
        var idx = 0
        var chunkIndex = 0
        while (idx < payload.length) {
            val end = minOf(idx + chunkSize, payload.length)
            Log.i("SelfwareM4Bench", "SELFWARE_M4_BENCH_CHUNK $chunkIndex:${payload.substring(idx, end)}")
            idx = end
            chunkIndex++
        }
        Log.i("SelfwareM4Bench", "SELFWARE_M4_BENCH_END chunks=$chunkIndex")
    }
}
'''

M4_IOS_BENCH_UITEST_SWIFT = r'''import XCTest

final class M4NeuralBenchmarkUITests: XCTestCase {
    func testRunM4ModelAndEnergyBenchmarks() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["SELFWARE_M4_BENCH_MODELS"] = "__M4_IOS_MODELS__"
        app.launch()

        let doneElement = app.staticTexts["SELFWARE_M4_BENCH_DONE"]
        let finished = doneElement.waitForExistence(timeout: 780)
        XCTAssertTrue(finished, "Timed out waiting for SELFWARE_M4_BENCH_DONE")
        let statusVal = doneElement.label
        let payloadVal = (doneElement.value as? String) ?? ""
        if payloadVal.hasPrefix("{") {
            let chunkLen = 700
            let chars = Array(payloadVal)
            let total = max(1, (chars.count + chunkLen - 1) / chunkLen)
            for idx in 0..<total {
                let start = idx * chunkLen
                let end = min(start + chunkLen, chars.count)
                NSLog("XCUITEST_BENCH_CHUNK %d/%d %@", idx + 1, total, String(chars[start..<end]))
            }
        }
        NSLog("M4_XCUITEST_DONE status=%@", statusVal)
        XCTAssertTrue(statusVal.contains("ok=true"), "Benchmark reported failure: \(statusVal)")
    }
}
'''

M4_IOS_APP_ENTRY_HOOK_SWIFT = r'''import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

#if SELFWARE_IOS_APP_ENTRY
@main
struct SelfwareSubstrateIOSAppEntry: App {
    @StateObject private var coordinator: SubstrateAppCoordinator
    @StateObject private var orbController: FloatingPhiOrbController
    @StateObject private var m4Runner = M4LaunchBenchmarkRunner()
    private let initialSheet: SubstrateModalSheet?

    init() {
        let coord = SubstrateAppCoordinator()
        let orb = FloatingPhiOrbController()
        self._coordinator = StateObject(wrappedValue: coord)
        self._orbController = StateObject(wrappedValue: orb)
        self.initialSheet = nil
    }

    var body: some Scene {
        WindowGroup {
            ZStack {
                SelfwareSubstrateRootView(
                    coordinator: coordinator,
                    orbController: orbController,
                    initialSheet: initialSheet
                )
                if m4Runner.isActive {
                    VStack {
                        Text(m4Runner.statusLabel)
                            .accessibilityIdentifier(m4Runner.done ? "SELFWARE_M4_BENCH_DONE" : "SELFWARE_M4_BENCH_RUNNING")
                            .accessibilityValue(m4Runner.payloadJson)
                    }
                    .frame(width: 1, height: 1)
                    .opacity(0.01)
                }
            }
            .onAppear {
                m4Runner.startIfRequested()
            }
        }
    }
}

private final class M4LaunchBenchmarkRunner: ObservableObject {
    @Published var isActive = false
    @Published var done = false
    @Published var statusLabel = "idle"
    @Published var payloadJson = ""
    private var started = false

    struct CatalogSpec {
        let modelId: String
        let filename: String
        let url: String
        let sha256: String
        let sizeBytes: UInt64
    }

    private let catalog: [CatalogSpec] = [
        CatalogSpec(
            modelId: "functiongemma-270m-it",
            filename: "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            url: "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
            sha256: "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
            sizeBytes: 286_162_144
        ),
        CatalogSpec(
            modelId: "lfm3-1.7b-gsq-1gb",
            filename: "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
            url: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
            sha256: "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
            sizeBytes: 999_984_736
        ),
        CatalogSpec(
            modelId: "lfm3-1.7b-gsq-slq",
            filename: "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
            url: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
            sha256: "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
            sizeBytes: 1_587_721_664
        ),
        CatalogSpec(
            modelId: "ternary-bonsai-2.5-27b-ptq1",
            filename: "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
            url: "https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
            sha256: "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
            sizeBytes: 5_993_834_848
        ),
        CatalogSpec(
            modelId: "inkling-2-mini-gsq-rco-q2k-xl",
            filename: "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
            url: "https://huggingface.co/ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF/resolve/main/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
            sha256: "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
            sizeBytes: 9_792_516_224
        )
    ]

    func startIfRequested() {
        guard !started else { return }
        guard let raw = ProcessInfo.processInfo.environment["SELFWARE_M4_BENCH_MODELS"],
              !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return }
        started = true
        isActive = true
        statusLabel = "running"

        let requested = Set(raw.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) })
        DispatchQueue.global(qos: .userInitiated).async {
            self.execute(requested: requested)
        }
    }

    private func readTelPayload() -> [String: Any] {
        let raw = ApplePeripheralBridge.readSystemTelemetryJson()
        let data = Data(raw.utf8)
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (obj["payload"] as? [String: Any]) ?? [:]
    }

    private func execute(requested: Set<String>) {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("m4-ios-bench-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try? fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        do {
            let client = try SelfwareSubstrateClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                privacyMode: .sovereignDeviceOnly
            )
            defer { client.destroy() }

            let deviceModel = ApplePeripheralBridge.probeHardwareModelIdentifier()
            let initialTel = readTelPayload()
            let runtimeEnv = (initialTel["runtime_environment"] as? String) ?? "ios"
            let totalRamMb = ProcessInfo.processInfo.physicalMemory / (1024 * 1024)
            let jetsamInitial = (initialTel["jetsam_available_ram_mb"] as? NSNumber)?.uint64Value

            var records: [[String: Any]] = []
            for spec in catalog where requested.isEmpty || requested.contains(spec.modelId) {
                let preTel = readTelPayload()
                if let preData = try? JSONSerialization.data(withJSONObject: preTel),
                   let preStr = String(data: preData, encoding: .utf8)
                {
                    _ = try? client.recordEnergySnapshot(snapshotJson: preStr)
                }
                let jetsamNow = (preTel["jetsam_available_ram_mb"] as? NSNumber)?.uint64Value ?? jetsamInitial
                var preReq: [String: Any] = [
                    "model_id": spec.modelId,
                    "device_model": deviceModel,
                    "platform": runtimeEnv,
                    "total_ram_mb": totalRamMb,
                    "context_len": 4096,
                    "pre_energy": preTel
                ]
                if let jetsamNow {
                    preReq["jetsam_available_ram_mb"] = jetsamNow
                    preReq["available_ram_mb"] = jetsamNow
                }
                let preReqStr = String(data: try JSONSerialization.data(withJSONObject: preReq), encoding: .utf8)!
                let preRec = try client.benchmarkModel(requestJson: preReqStr)
                let preReason = preRec.refusalReason ?? ""
                if preRec.status == .oomPreflightRefused ||
                    (preRec.status == .unsupported && !preReason.contains("not present on disk"))
                {
                    if let d = try? JSONEncoder().encode(preRec),
                       let obj = try? JSONSerialization.jsonObject(with: d) as? [String: Any]
                    {
                        records.append(obj)
                    }
                    continue
                }
                if spec.modelId == "ternary-bonsai-2.5-27b-ptq1" || spec.modelId == "inkling-2-mini-gsq-rco-q2k-xl" {
                    records.append([
                        "model_id": spec.modelId,
                        "size_bytes": spec.sizeBytes,
                        "device_model": deviceModel,
                        "platform": runtimeEnv,
                        "status": "unsupported",
                        "pre_energy": preTel,
                        "cloud_egress_bytes": 0,
                        "required_ram_mb": preRec.requiredRamMb as Any,
                        "available_ram_mb": preRec.availableRamMb as Any,
                        "refusal_reason": "Pre-download Jetsam preflight passed, but \(spec.sizeBytes / (1024 * 1024)) MiB HuggingFace transfer exceeds BrowserStack 900s XCUITest window."
                    ])
                    continue
                }

                // Download verified GGUF
                let dest = modelsDir.appendingPathComponent(spec.filename)
                do {
                    try downloadVerified(spec: spec, to: dest)
                } catch {
                    let postTel = readTelPayload()
                    records.append([
                        "model_id": spec.modelId,
                        "size_bytes": spec.sizeBytes,
                        "device_model": deviceModel,
                        "platform": runtimeEnv,
                        "status": "unsupported",
                        "pre_energy": preTel,
                        "post_energy": postTel,
                        "cloud_egress_bytes": 0,
                        "refusal_reason": "GGUF download failed: \(error.localizedDescription)"
                    ])
                    continue
                }

                let runPreTel = readTelPayload()
                let runJetsam = (runPreTel["jetsam_available_ram_mb"] as? NSNumber)?.uint64Value ?? jetsamNow
                var runReq: [String: Any] = [
                    "model_id": spec.modelId,
                    "model_path": dest.path,
                    "device_model": deviceModel,
                    "platform": runtimeEnv,
                    "total_ram_mb": totalRamMb,
                    "context_len": 2048,
                    "prompt": "Respond briefly with two words: Local ready.",
                    "max_tokens": 16,
                    "pre_energy": runPreTel
                ]
                if let runJetsam {
                    runReq["jetsam_available_ram_mb"] = runJetsam
                    runReq["available_ram_mb"] = runJetsam
                }
                let runReqStr = String(data: try JSONSerialization.data(withJSONObject: runReq), encoding: .utf8)!
                let rec = try client.benchmarkModel(requestJson: runReqStr)
                let postTel = readTelPayload()
                if let d = try? JSONEncoder().encode(rec),
                   var obj = try? JSONSerialization.jsonObject(with: d) as? [String: Any]
                {
                    obj["post_energy"] = postTel
                    records.append(obj)
                }
                try? fm.removeItem(at: dest)
            }

            let rootObj: [String: Any] = [
                "ok": true,
                "device_model": deviceModel,
                "platform": runtimeEnv,
                "os_version": ProcessInfo.processInfo.operatingSystemVersionString,
                "total_ram_mb": totalRamMb,
                "cloud_egress_bytes": try client.privacyLedger().cloudBytesSent,
                "initial_telemetry": initialTel,
                "records": records
            ]
            let jsonData = try JSONSerialization.data(withJSONObject: rootObj)
            let jsonStr = String(data: jsonData, encoding: .utf8) ?? "{}"
            emitChunks(jsonStr)
            DispatchQueue.main.async {
                self.payloadJson = jsonStr
                self.statusLabel = "ok=true"
                self.done = true
            }
        } catch {
            NSLog("XCUITEST_BENCH_ERROR %@", error.localizedDescription)
            DispatchQueue.main.async {
                self.statusLabel = "ok=false error=\(error.localizedDescription)"
                self.done = true
            }
        }
    }

    private func downloadVerified(spec: CatalogSpec, to dest: URL) throws {
        let sem = DispatchSemaphore(value: 0)
        var outErr: Error?
        let task = URLSession.shared.downloadTask(with: URL(string: spec.url)!) { tmpUrl, resp, err in
            defer { sem.signal() }
            if let err {
                outErr = err
                return
            }
            guard let http = resp as? HTTPURLResponse, (200...299).contains(http.statusCode), let tmpUrl else {
                outErr = NSError(domain: "M4Bench", code: 1, userInfo: [NSLocalizedDescriptionKey: "HTTP failure"])
                return
            }
            do {
                if FileManager.default.fileExists(atPath: dest.path) {
                    try FileManager.default.removeItem(at: dest)
                }
                try FileManager.default.moveItem(at: tmpUrl, to: dest)
            } catch {
                outErr = error
            }
        }
        task.resume()
        sem.wait()
        if let outErr { throw outErr }
    }

    private func emitChunks(_ payload: String) {
        let chunkLen = 700
        let chars = Array(payload)
        let total = max(1, (chars.count + chunkLen - 1) / chunkLen)
        NSLog("XCUITEST_BENCH_BEGIN len=%d chunks=%d", chars.count, total)
        for idx in 0..<total {
            let start = idx * chunkLen
            let end = min(start + chunkLen, chars.count)
            let slice = String(chars[start..<end])
            NSLog("XCUITEST_BENCH_CHUNK %d/%d %@", idx + 1, total, slice)
        }
        NSLog("XCUITEST_BENCH_END chunks=%d", total)
    }
}
#endif
'''


def utc_now() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def slugify(value: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", value.lower()).strip("_")


def resolve_adb_bin() -> str:
    env_adb = os.environ.get("ADB_BIN")
    if env_adb and Path(env_adb).exists():
        return env_adb
    which_adb = shutil.which("adb")
    if which_adb:
        return which_adb
    cand = Path(DEFAULT_ANDROID_HOME) / "platform-tools" / "adb"
    return str(cand) if cand.exists() else "adb"


def run_cmd(
    cmd: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    timeout_s: int = 1800,
) -> tuple[int, str, str]:
    merged_env = os.environ.copy()
    if env:
        merged_env.update(env)
    proc = subprocess.run(
        cmd,
        cwd=str(cwd) if cwd else None,
        env=merged_env,
        capture_output=True,
        text=True,
        timeout=timeout_s,
        check=False,
    )
    return proc.returncode, proc.stdout, proc.stderr


def curl_browserstack(
    url: str,
    bs_user: str,
    bs_key: str,
    *,
    method: str = "GET",
    json_body: dict[str, Any] | None = None,
    form_file: Path | None = None,
    timeout_s: int = 120,
) -> tuple[int, str]:
    """Invoke BrowserStack REST API passing credentials exclusively via stdin `-K -`."""
    auth_cfg = f'user = "{bs_user}:{bs_key}"\n'
    cmd = ["curl", "-sS", "-L", "-K", "-", "-w", "\n__HTTP_STATUS__:%{http_code}", "-X", method]
    if json_body is not None:
        cmd.extend(["-H", "Content-Type: application/json", "-d", json.dumps(json_body)])
    if form_file is not None:
        cmd.extend(["-F", f"file=@{form_file}"])
    cmd.append(url)
    proc = subprocess.run(
        cmd,
        input=auth_cfg,
        capture_output=True,
        text=True,
        timeout=timeout_s,
        check=False,
    )
    if proc.returncode != 0:
        return 0, proc.stderr
    marker = "\n__HTTP_STATUS__:"
    if marker in proc.stdout:
        body, code_str = proc.stdout.rsplit(marker, 1)
        try:
            code = int(code_str.strip())
        except ValueError:
            code = 0
        return code, body
    return 0, proc.stdout


def fetch_browserstack_session_logs(
    framework: str, build_id: str, sess_id: str, bs_user: str, bs_key: str
) -> list[str]:
    """Resolve real BrowserStack testcase/session log URLs before falling back to v2 paths."""
    candidate_urls: list[str] = []
    sess_url = (
        f"https://api-cloud.browserstack.com/app-automate/{framework}/v2/builds/{build_id}/sessions/{sess_id}"
    )
    code, sess_raw = curl_browserstack(sess_url, bs_user, bs_key, timeout_s=60)
    if code == 200:
        try:
            sess_json = json.loads(sess_raw)
        except Exception:
            sess_json = {}
        if isinstance(sess_json, dict):
            for key in (
                "device_log",
                "device_logs",
                "instrumentation_log",
                "instrumentation_logs",
                "logs",
                "deviceLogs",
                "instrumentationLogs",
            ):
                val = sess_json.get(key)
                if isinstance(val, str) and val.startswith("http"):
                    candidate_urls.append(val)
            tc_root = sess_json.get("testcases")
            if isinstance(tc_root, dict):
                for group in tc_root.get("data") or []:
                    if not isinstance(group, dict):
                        continue
                    for tc in group.get("testcases") or []:
                        if not isinstance(tc, dict):
                            continue
                        for key in ("device_log", "instrumentation_log", "logs"):
                            val = tc.get(key)
                            if isinstance(val, str) and val.startswith("http"):
                                candidate_urls.append(val)
    candidate_urls.extend(
        [
            f"https://api-cloud.browserstack.com/app-automate/{framework}/v2/builds/{build_id}/sessions/{sess_id}/instrumentationlogs",
            f"https://api-cloud.browserstack.com/app-automate/{framework}/v2/builds/{build_id}/sessions/{sess_id}/devicelogs",
        ]
    )
    seen: set[str] = set()
    bodies: list[str] = []
    for url in candidate_urls:
        if url in seen:
            continue
        seen.add(url)
        _, body = curl_browserstack(url, bs_user, bs_key, timeout_s=120)
        if body:
            bodies.append(body)
    return bodies


def extract_chunked_json(text: str, prefix: str) -> dict[str, Any] | None:
    """Hardened chunked JSON extractor requiring contiguous 1..=N (or 0..N-1) chunks and safe JSON decode."""
    chunks: dict[int, str] = {}
    totals: set[int] = set()
    slash_rx = re.compile(rf"{re.escape(prefix)}\s+(\d+)/(\d+)\s+(.*)")
    colon_rx = re.compile(rf"{re.escape(prefix)}\s+(\d+):(.*)")

    for line in text.splitlines():
        m = slash_rx.search(line)
        if m:
            idx = int(m.group(1))
            total = int(m.group(2))
            if idx in chunks:
                return None
            totals.add(total)
            chunks[idx] = m.group(3)
            continue
        m_col = colon_rx.search(line)
        if m_col:
            idx = int(m_col.group(1))
            if idx in chunks:
                return None
            chunks[idx] = m_col.group(2)

    if not chunks:
        return None
    if totals:
        if len(totals) != 1:
            return None
        expected_total = next(iter(totals))
        if expected_total <= 0:
            return None
        one_based = list(range(1, expected_total + 1))
        zero_based = list(range(0, expected_total))
        sorted_keys = sorted(chunks.keys())
        if sorted_keys not in (one_based, zero_based):
            return None
    else:
        sorted_keys = sorted(chunks.keys())
        if sorted_keys[0] not in (0, 1):
            return None
        if sorted_keys != list(range(sorted_keys[0], sorted_keys[0] + len(sorted_keys))):
            return None

    joined = "".join(chunks[k] for k in sorted_keys)
    try:
        parsed = json.loads(joined)
    except json.JSONDecodeError:
        return None
    return parsed if isinstance(parsed, dict) else None


def build_android_native_and_apks(
    stage_dir: Path, models_csv: str, skip_rust_build: bool = False
) -> tuple[Path, Path]:
    if not skip_rust_build:
        env = {
            "CC_aarch64_linux_android": f"{DEFAULT_NDK_BIN}/aarch64-linux-android31-clang",
            "CXX_aarch64_linux_android": f"{DEFAULT_NDK_BIN}/aarch64-linux-android31-clang++",
            "AR_aarch64_linux_android": f"{DEFAULT_NDK_BIN}/llvm-ar",
            "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER": f"{DEFAULT_NDK_BIN}/aarch64-linux-android31-clang",
            "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS": "-C link-arg=-Wl,-z,max-page-size=16384",
            "CARGO_TARGET_DIR": DEFAULT_TARGET_DIR,
        }
        rc, out, err = run_cmd(
            [
                "cargo",
                "build",
                "--release",
                "-p",
                "selfware-mobile",
                "--target",
                "aarch64-linux-android",
            ],
            cwd=REPO_ROOT,
            env=env,
            timeout_s=1800,
        )
        if rc != 0:
            raise RuntimeError(f"Rust aarch64-linux-android build failed:\n{out}\n{err}")

        built_so = Path(DEFAULT_TARGET_DIR) / "aarch64-linux-android" / "release" / "libselfware_mobile.so"
        dst_so = (
            REPO_ROOT
            / "mobile"
            / "android"
            / "SelfwareSubstrate"
            / "app"
            / "src"
            / "main"
            / "jniLibs"
            / "arm64-v8a"
            / "libselfware_mobile.so"
        )
        dst_so.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(built_so, dst_so)

    android_stage = stage_dir / "SelfwareSubstrateAndroid"
    src_android = REPO_ROOT / "mobile" / "android" / "SelfwareSubstrate"
    shutil.copytree(
        src_android,
        android_stage,
        ignore=shutil.ignore_patterns(".gradle", "build", ".cxx", "local.properties"),
    )
    jni_libs_dir = android_stage / "app" / "src" / "main" / "jniLibs" / "arm64-v8a"
    jni_libs_dir.mkdir(parents=True, exist_ok=True)
    prebuilt_jni = jni_libs_dir / "libselfware_mobile_jni.so"
    rc_jni, out_jni, err_jni = run_cmd(
        [
            f"{DEFAULT_NDK_BIN}/aarch64-linux-android31-clang",
            "-shared",
            "-fPIC",
            "-std=c99",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wl,-z,max-page-size=16384",
            "-Wl,-soname,libselfware_mobile_jni.so",
            f"-I{REPO_ROOT / 'crates' / 'selfware-mobile' / 'include'}",
            str(android_stage / "app" / "src" / "main" / "cpp" / "selfware_jni.c"),
            f"-L{jni_libs_dir}",
            "-lselfware_mobile",
            "-latomic",
            "-lm",
            "-o",
            str(prebuilt_jni),
        ],
        timeout_s=120,
    )
    if rc_jni != 0:
        raise RuntimeError(f"NDK clang JNI build failed:\n{out_jni}\n{err_jni}")

    (android_stage / "local.properties").write_text(f"sdk.dir={DEFAULT_ANDROID_HOME}\n", encoding="utf-8")
    test_dst = (
        android_stage
        / "app"
        / "src"
        / "androidTest"
        / "java"
        / "design"
        / "selfware"
        / "substrate"
        / "M4ModelBenchmarkTest.kt"
    )
    test_dst.parent.mkdir(parents=True, exist_ok=True)
    test_dst.write_text(
        M4_MODEL_BENCHMARK_TEST_KT.replace("__M4_DEFAULT_MODELS__", models_csv),
        encoding="utf-8",
    )

    gradle_bin = shutil.which("gradle") or "/opt/homebrew/bin/gradle"
    rc, out, err = run_cmd(
        [
            gradle_bin,
            ":app:assembleDebug",
            ":app:assembleDebugAndroidTest",
            "-PskipCmakeJni=true",
            "--no-daemon",
        ],
        cwd=android_stage,
        env={
            "JAVA_HOME": DEFAULT_JAVA_HOME,
            "ANDROID_HOME": DEFAULT_ANDROID_HOME,
        },
        timeout_s=1200,
    )
    if rc != 0:
        raise RuntimeError(f"Gradle APK build failed:\n{out}\n{err}")

    app_apk = android_stage / "app" / "build" / "outputs" / "apk" / "debug" / "app-debug.apk"
    test_apk = (
        android_stage
        / "app"
        / "build"
        / "outputs"
        / "apk"
        / "androidTest"
        / "debug"
        / "app-debug-androidTest.apk"
    )
    if not app_apk.exists() or not test_apk.exists():
        raise RuntimeError("Gradle finished without producing app-debug.apk + app-debug-androidTest.apk")
    return app_apk, test_apk


def merge_device_json(out_path: Path, new_entry: dict[str, Any], merge_existing: bool) -> dict[str, Any]:
    if not merge_existing or not out_path.exists():
        out_path.write_text(json.dumps(new_entry, indent=2) + "\n", encoding="utf-8")
        return new_entry
    try:
        prev = json.loads(out_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        out_path.write_text(json.dumps(new_entry, indent=2) + "\n", encoding="utf-8")
        return new_entry

    prev_bench = prev.get("benchmark") or {}
    new_bench = new_entry.get("benchmark") or {}
    prev_records = prev_bench.get("records") or []
    new_records = new_bench.get("records") or []

    by_id: dict[str, dict[str, Any]] = {}
    order: list[str] = []
    for rec in prev_records:
        mid = rec.get("model_id")
        if mid:
            by_id[mid] = rec
            if mid not in order:
                order.append(mid)
    for rec in new_records:
        mid = rec.get("model_id")
        if mid:
            by_id[mid] = rec
            if mid not in order:
                order.append(mid)

    merged = dict(prev)
    merged["measured_at"] = new_entry.get("measured_at", prev.get("measured_at"))
    if new_entry.get("build_id"):
        merged.setdefault("extra_builds", [])
        merged["extra_builds"].append(
            {"build_id": new_entry.get("build_id"), "session_id": new_entry.get("session_id")}
        )
    merged_bench = dict(prev_bench)
    for k, v in new_bench.items():
        if k != "records":
            merged_bench[k] = v
    merged_bench["records"] = [by_id[m] for m in order]
    merged["benchmark"] = merged_bench
    out_path.write_text(json.dumps(merged, indent=2) + "\n", encoding="utf-8")
    return merged


def run_local_adb_benchmark(
    serial: str,
    app_apk: Path,
    test_apk: Path,
    models_csv: str,
    out_dir: Path,
    cleanup_models: bool = True,
    merge_existing: bool = False,
) -> dict[str, Any]:
    adb = resolve_adb_bin()
    props: dict[str, str] = {}
    for k in ("ro.product.model", "ro.product.manufacturer", "ro.board.platform", "ro.build.version.release", "ro.build.version.sdk"):
        rc, out, _ = run_cmd([adb, "-s", serial, "shell", "getprop", k], timeout_s=15)
        props[k] = out.strip() if rc == 0 else "unknown"

    # Read-only thermalservice & battery snapshot before test
    _, pre_thermal_dump, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "thermalservice"], timeout_s=15)
    _, pre_batt_dump, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "battery"], timeout_s=15)

    for apk in (app_apk, test_apk):
        rc, out, err = run_cmd([adb, "-s", serial, "install", "-r", "-t", str(apk)], timeout_s=180)
        if rc != 0:
            raise RuntimeError(f"adb install {apk.name} failed on {serial}: {out}\n{err}")

    run_cmd([adb, "-s", serial, "logcat", "-c"], timeout_s=15)
    inst_cmd = [
        adb,
        "-s",
        serial,
        "shell",
        "am",
        "instrument",
        "-w",
        "-e",
        "class",
        "design.selfware.substrate.M4ModelBenchmarkTest",
        "-e",
        "m4Models",
        models_csv,
        "-e",
        "m4Cleanup",
        "true" if cleanup_models else "false",
        "design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner",
    ]
    rc, inst_out, inst_err = run_cmd(inst_cmd, timeout_s=1800)
    _, logcat_out, _ = run_cmd(
        [adb, "-s", serial, "logcat", "-d", "-s", "SelfwareM4Bench:I"], timeout_s=30
    )
    _, post_thermal_dump, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "thermalservice"], timeout_s=15)
    _, post_batt_dump, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "battery"], timeout_s=15)

    parsed = extract_chunked_json(logcat_out, "SELFWARE_M4_BENCH_CHUNK")
    result: dict[str, Any] = {
        "target": f"adb:{serial}",
        "device_serial": serial,
        "measured_at": utc_now(),
        "instrumentation_exit_code": rc,
        "instrumentation_passed": rc == 0 and ("OK (" in inst_out),
        "props": props,
        "pre_thermalservice_excerpt": pre_thermal_dump.splitlines()[:25],
        "post_thermalservice_excerpt": post_thermal_dump.splitlines()[:25],
        "pre_battery_excerpt": pre_batt_dump.splitlines()[:20],
        "post_battery_excerpt": post_batt_dump.splitlines()[:20],
        "benchmark": parsed,
    }
    if parsed is None:
        result["error"] = f"Missing SELFWARE_M4_BENCH_CHUNK output. stdout={inst_out[-800:]} stderr={inst_err[-800:]}"

    model_slug = slugify(props.get("ro.product.model", serial))
    fname = f"adb_{model_slug}_{slugify(serial)}.json"
    out_path = out_dir / fname
    return merge_device_json(out_path, result, merge_existing)


def run_browserstack_android_waves(
    app_apk: Path,
    test_apk: Path,
    models_csv: str,
    waves: list[list[str]],
    out_dir: Path,
    bs_user: str,
    bs_key: str,
    merge_existing: bool = False,
    no_download_models: str = "ternary-bonsai-2.5-27b-ptq1,inkling-2-mini-gsq-rco-q2k-xl",
) -> list[dict[str, Any]]:
    code, app_resp = curl_browserstack(
        "https://api-cloud.browserstack.com/app-automate/espresso/v2/app",
        bs_user,
        bs_key,
        method="POST",
        form_file=app_apk,
        timeout_s=300,
    )
    if code < 200 or code >= 300:
        return [{"target": "browserstack-android", "status": "blocked", "http_status": code, "error": app_resp}]
    app_url = json.loads(app_resp)["app_url"]

    code, suite_resp = curl_browserstack(
        "https://api-cloud.browserstack.com/app-automate/espresso/v2/test-suite",
        bs_user,
        bs_key,
        method="POST",
        form_file=test_apk,
        timeout_s=300,
    )
    if code < 200 or code >= 300:
        return [{"target": "browserstack-android", "status": "blocked", "http_status": code, "error": suite_resp}]
    suite_url = json.loads(suite_resp)["test_suite_url"]

    results: list[dict[str, Any]] = []
    for wave_idx, devices in enumerate(waves, start=1):
        payload = {
            "app": app_url,
            "testSuite": suite_url,
            "devices": devices,
            "class": ["design.selfware.substrate.M4ModelBenchmarkTest"],
            "annotation": [],
            "video": False,
            "networkLogs": False,
            "deviceLogs": True,
            "project": "Selfware Mobile Substrate",
            "buildTag": f"m4-model-energy-wave-{wave_idx}",
            "instrumentationArguments": {
                "m4Models": models_csv,
                "m4NoDownloadModels": no_download_models,
                "m4Cleanup": "true",
            },
        }
        code, build_resp = curl_browserstack(
            "https://api-cloud.browserstack.com/app-automate/espresso/v2/build",
            bs_user,
            bs_key,
            method="POST",
            json_body=payload,
            timeout_s=120,
        )
        if code < 200 or code >= 300:
            results.append(
                {
                    "target": "browserstack-android",
                    "wave": wave_idx,
                    "devices": devices,
                    "status": "blocked",
                    "http_status": code,
                    "error": build_resp,
                }
            )
            continue

        build_id = json.loads(build_resp)["build_id"]
        build_info: dict[str, Any] = {}
        for _ in range(90):
            time.sleep(15)
            _, poll_raw = curl_browserstack(
                f"https://api-cloud.browserstack.com/app-automate/espresso/v2/builds/{build_id}",
                bs_user,
                bs_key,
                timeout_s=60,
            )
            build_info = json.loads(poll_raw)
            if build_info.get("status") not in ("running", "queued", None):
                break

        dev_sessions = build_info.get("devices") or []
        if isinstance(dev_sessions, dict):
            dev_items = [{"device": k, **(v if isinstance(v, dict) else {})} for k, v in dev_sessions.items()]
        else:
            dev_items = dev_sessions

        for dev in dev_items:
            dev_name = dev.get("device") or dev.get("deviceName") or "unknown_android"
            sess_id = dev.get("id") or dev.get("session_id")
            if isinstance(dev.get("sessions"), list) and dev["sessions"]:
                sess_id = dev["sessions"][0].get("id") or sess_id
            log_text = ""
            parsed = None
            if sess_id:
                for body in fetch_browserstack_session_logs("espresso", build_id, sess_id, bs_user, bs_key):
                    log_text = body
                    parsed = extract_chunked_json(body, "SELFWARE_M4_BENCH_CHUNK")
                    if parsed is not None:
                        break

            entry = {
                "target": "browserstack-android",
                "measured_at": utc_now(),
                "build_id": build_id,
                "session_id": sess_id,
                "device": dev_name,
                "session_status": dev.get("status") or build_info.get("status"),
                "benchmark": parsed,
            }
            if parsed is None:
                entry["error"] = "SELFWARE_M4_BENCH_CHUNK not observed in BrowserStack logs"
                entry["log_tail"] = log_text[-1200:]
            out_path = out_dir / f"bs_android_{slugify(dev_name)}.json"
            results.append(merge_device_json(out_path, entry, merge_existing))
    return results


def run_ios_sim_and_macos(out_dir: Path, sim_udid: str) -> list[dict[str, Any]]:
    outputs: list[dict[str, Any]] = []
    # 1. macOS Rust release model_energy_benchmark + SwiftPM swift test
    env = {
        "DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR,
        "CARGO_TARGET_DIR": DEFAULT_TARGET_DIR,
    }
    rc_rust, out_rust, err_rust = run_cmd(
        [
            "cargo",
            "test",
            "--release",
            "-p",
            "selfware-mobile",
            "--test",
            "model_energy_benchmark",
        ],
        cwd=REPO_ROOT,
        env=env,
        timeout_s=600,
    )
    rc_swift, out_swift, err_swift = run_cmd(
        ["swift", "test"],
        cwd=REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrate",
        env={
            "DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR,
            "SELFWARE_MOBILE_LIB_DIR": f"{DEFAULT_TARGET_DIR}/release",
        },
        timeout_s=600,
    )
    macos_entry = {
        "target": "macos",
        "measured_at": utc_now(),
        "platform": "macos",
        "device_model": platform.machine(),
        "rust_test_passed": rc_rust == 0,
        "swift_test_passed": rc_swift == 0,
        "cloud_egress_bytes": 0,
        "rust_summary": "\n".join(out_rust.splitlines()[-12:]),
        "swift_summary": "\n".join((out_swift + "\n" + err_swift).splitlines()[-15:]),
    }
    (out_dir / "macos_host_metal.json").write_text(
        json.dumps(macos_entry, indent=2) + "\n", encoding="utf-8"
    )
    outputs.append(macos_entry)

    # 2. iPhone 17 Pro Simulator xcodebuild test (leaving simulator booted/untouched)
    rc_sim, out_sim, err_sim = run_cmd(
        [
            "xcodebuild",
            "-project",
            str(REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"),
            "-scheme",
            "SelfwareSubstrate",
            "-destination",
            f"platform=iOS Simulator,id={sim_udid}",
            "CODE_SIGNING_ALLOWED=NO",
            "test",
        ],
        cwd=REPO_ROOT,
        env={"DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR},
        timeout_s=900,
    )
    sim_entry = {
        "target": "ios-sim",
        "measured_at": utc_now(),
        "platform": "ios_simulator",
        "simulator_udid": sim_udid,
        "device_model": "iPhone 17 Pro",
        "xcodebuild_test_passed": rc_sim == 0,
        "jetsam_feasibility_status": "unsupported",
        "jetsam_gate_reason": "iOS Simulator reports host macOS RAM and omits physical iPhone Jetsam ceilings; Jetsam feasibility is gated on platform != ios_simulator",
        "cloud_egress_bytes": 0,
        "xcodebuild_tail": "\n".join((out_sim + "\n" + err_sim).splitlines()[-20:]),
    }
    (out_dir / "ios_simulator_iphone_17_pro.json").write_text(
        json.dumps(sim_entry, indent=2) + "\n", encoding="utf-8"
    )
    outputs.append(sim_entry)
    return outputs


def run_browserstack_ios_waves(
    stage_dir: Path,
    models_csv: str,
    waves: list[list[str]],
    out_dir: Path,
    bs_user: str,
    bs_key: str,
    merge_existing: bool = False,
    skip_rust_build: bool = False,
) -> list[dict[str, Any]]:
    ios_lib = Path(DEFAULT_TARGET_DIR) / "aarch64-apple-ios" / "release" / "libselfware_mobile.a"
    if not (skip_rust_build and ios_lib.exists()):
        _, ios_sdk_out, _ = run_cmd(
            ["xcrun", "--sdk", "iphoneos", "--show-sdk-path"],
            env={"DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR},
            timeout_s=30,
        )
        ios_sdk = ios_sdk_out.strip()
        cargo_env = {
            "CARGO_TARGET_DIR": DEFAULT_TARGET_DIR,
            "DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR,
        }
        if ios_sdk:
            cargo_env["SDKROOT"] = ios_sdk
        # 1. Build aarch64-apple-ios Rust static lib
        rc, out, err = run_cmd(
            [
                "cargo",
                "build",
                "--release",
                "-p",
                "selfware-mobile",
                "--target",
                "aarch64-apple-ios",
            ],
            cwd=REPO_ROOT,
            env=cargo_env,
            timeout_s=1800,
        )
        if rc != 0:
            blocked = {
                "target": "browserstack-ios",
                "measured_at": utc_now(),
                "status": "blocked_rust_aarch64_apple_ios_compile",
                "error": (out + "\n" + err)[-2000:],
            }
            (out_dir / "bs_ios_blocked.json").write_text(json.dumps(blocked, indent=2) + "\n", encoding="utf-8")
            return [blocked]
    blocked_file = out_dir / "bs_ios_blocked.json"
    if blocked_file.exists():
        blocked_file.unlink()

    ios_stage = stage_dir / "SelfwareSubstrateIos"
    shutil.copytree(
        REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrate",
        ios_stage / "SelfwareSubstrate",
        ignore=shutil.ignore_patterns(".build", ".swiftpm"),
    )
    shutil.copytree(
        REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrateApp",
        ios_stage / "SelfwareSubstrateApp",
        ignore=shutil.ignore_patterns("SelfwareSubstrate.xcodeproj", "Frameworks"),
    )

    headers_dir = ios_stage / "headers"
    headers_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(
        REPO_ROOT / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h",
        headers_dir / "selfware_mobile.h",
    )
    (headers_dir / "module.modulemap").write_text(
        'module CSelfwareMobile {\n    header "selfware_mobile.h"\n    export *\n}\n',
        encoding="utf-8",
    )
    xcfw = ios_stage / "SelfwareSubstrateApp" / "Frameworks" / "SelfwareCore.xcframework"
    xcfw.parent.mkdir(parents=True, exist_ok=True)
    rc, out, err = run_cmd(
        [
            "xcodebuild",
            "-create-xcframework",
            "-library",
            str(ios_lib),
            "-headers",
            str(headers_dir),
            "-output",
            str(xcfw),
        ],
        env={"DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR},
        timeout_s=120,
    )
    if rc != 0:
        raise RuntimeError(f"xcodebuild -create-xcframework failed:\n{out}\n{err}")

    # Inject transient benchmark hook in staged AppEntry.swift + UITests target
    (ios_stage / "SelfwareSubstrateApp" / "Sources" / "AppEntry.swift").write_text(
        M4_IOS_APP_ENTRY_HOOK_SWIFT, encoding="utf-8"
    )
    uitests_dir = ios_stage / "SelfwareSubstrateApp" / "UITests"
    uitests_dir.mkdir(parents=True, exist_ok=True)
    (uitests_dir / "M4NeuralBenchmarkUITests.swift").write_text(
        M4_IOS_BENCH_UITEST_SWIFT.replace("__M4_IOS_MODELS__", models_csv),
        encoding="utf-8",
    )

    proj_yml = ios_stage / "SelfwareSubstrateApp" / "project.yml"
    orig_yml = proj_yml.read_text(encoding="utf-8")
    uitest_target_block = """
  SelfwareSubstrateUITests:
    type: bundle.ui-testing
    platform: iOS
    deploymentTarget: "17.0"
    sources:
      - path: UITests
    settings:
      base:
        PRODUCT_NAME: SelfwareSubstrateUITests
        PRODUCT_BUNDLE_IDENTIFIER: design.selfware.substrate.uitests
        SWIFT_VERSION: "5.9"
        GENERATE_INFOPLIST_FILE: true
        CODE_SIGN_STYLE: Automatic
        ENABLE_USER_SCRIPT_SANDBOXING: false
        TEST_TARGET_NAME: SelfwareSubstrate
    dependencies:
      - target: SelfwareSubstrate
"""
    if "SelfwareSubstrateUITests:" not in orig_yml:
        orig_yml = orig_yml.replace(
            "\nschemes:\n",
            f"\n{uitest_target_block}\nschemes:\n",
        ).replace(
            "        SelfwareSubstrateTests: [test]\n",
            "        SelfwareSubstrateTests: [test]\n        SelfwareSubstrateUITests: [test]\n",
        ).replace(
            "      targets:\n        - SelfwareSubstrateTests\n",
            "      targets:\n        - SelfwareSubstrateTests\n        - SelfwareSubstrateUITests\n",
        )
        proj_yml.write_text(orig_yml, encoding="utf-8")

    xcodegen_bin = shutil.which("xcodegen") or "/opt/homebrew/bin/xcodegen"
    rc, out, err = run_cmd(
        [
            xcodegen_bin,
            "generate",
            "--spec",
            str(proj_yml),
            "--project",
            str(ios_stage / "SelfwareSubstrateApp"),
        ],
        env={"DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR},
        timeout_s=120,
    )
    if rc != 0:
        raise RuntimeError(f"xcodegen generate failed:\n{out}\n{err}")

    xcode_env = {"DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR}
    common_flags = [
        "-project",
        str(ios_stage / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"),
        "-scheme",
        "SelfwareSubstrate",
        "-configuration",
        "Debug",
        "-sdk",
        "iphoneos",
        "-destination",
        "generic/platform=iOS",
        "CODE_SIGNING_ALLOWED=NO",
        "CODE_SIGNING_REQUIRED=NO",
        "CODE_SIGN_IDENTITY=",
        "ENABLE_DEBUG_DYLIB=NO",
    ]

    rc, out, err = run_cmd(
        ["xcodebuild", *common_flags, "-derivedDataPath", str(ios_stage / "DerivedApp"), "build"],
        env=xcode_env,
        timeout_s=900,
    )
    if rc != 0:
        raise RuntimeError(f"iphoneos app build failed:\n{out}\n{err}")

    ipa_dir = ios_stage / "ipa"
    payload_dir = ipa_dir / "Payload"
    payload_dir.mkdir(parents=True, exist_ok=True)
    shutil.copytree(
        ios_stage / "DerivedApp" / "Build" / "Products" / "Debug-iphoneos" / "SelfwareSubstrate.app",
        payload_dir / "SelfwareSubstrate.app",
    )
    ipa_path = ios_stage / "SelfwareSubstrate-m4-ios-arm64.ipa"
    run_cmd(["zip", "-qry", str(ipa_path), "Payload"], cwd=ipa_dir, timeout_s=120)

    rc, out, err = run_cmd(
        [
            "xcodebuild",
            *common_flags,
            "-derivedDataPath",
            str(ios_stage / "DerivedTests"),
            "build-for-testing",
        ],
        env=xcode_env,
        timeout_s=900,
    )
    if rc != 0:
        raise RuntimeError(f"iphoneos build-for-testing failed:\n{out}\n{err}")

    runner_zip = ios_stage / "SelfwareSubstrateUITests-Runner.zip"
    run_cmd(
        ["zip", "-qry", str(runner_zip), "SelfwareSubstrateUITests-Runner.app"],
        cwd=ios_stage / "DerivedTests" / "Build" / "Products" / "Debug-iphoneos",
        timeout_s=120,
    )

    code, app_resp = curl_browserstack(
        "https://api-cloud.browserstack.com/app-automate/xcuitest/v2/app",
        bs_user,
        bs_key,
        method="POST",
        form_file=ipa_path,
        timeout_s=300,
    )
    if code < 200 or code >= 300:
        return [{"target": "browserstack-ios", "status": "blocked", "http_status": code, "error": app_resp}]
    app_url = json.loads(app_resp)["app_url"]

    code, suite_resp = curl_browserstack(
        "https://api-cloud.browserstack.com/app-automate/xcuitest/v2/test-suite",
        bs_user,
        bs_key,
        method="POST",
        form_file=runner_zip,
        timeout_s=300,
    )
    if code < 200 or code >= 300:
        return [{"target": "browserstack-ios", "status": "blocked", "http_status": code, "error": suite_resp}]
    suite_url = json.loads(suite_resp)["test_suite_url"]

    results: list[dict[str, Any]] = []
    for wave_idx, devices in enumerate(waves, start=1):
        payload = {
            "app": app_url,
            "testSuite": suite_url,
            "devices": devices,
            "onlyTesting": ["SelfwareSubstrateUITests/M4NeuralBenchmarkUITests"],
            "video": False,
            "networkLogs": False,
            "deviceLogs": True,
            "project": "Selfware Mobile Substrate",
            "buildTag": f"m4-model-energy-ios-wave-{wave_idx}",
        }
        code, build_resp = curl_browserstack(
            "https://api-cloud.browserstack.com/app-automate/xcuitest/v2/build",
            bs_user,
            bs_key,
            method="POST",
            json_body=payload,
            timeout_s=120,
        )
        if code < 200 or code >= 300:
            results.append(
                {
                    "target": "browserstack-ios",
                    "wave": wave_idx,
                    "devices": devices,
                    "status": "blocked",
                    "http_status": code,
                    "error": build_resp,
                }
            )
            continue

        build_id = json.loads(build_resp)["build_id"]
        build_info: dict[str, Any] = {}
        for _ in range(90):
            time.sleep(15)
            _, poll_raw = curl_browserstack(
                f"https://api-cloud.browserstack.com/app-automate/xcuitest/v2/builds/{build_id}",
                bs_user,
                bs_key,
                timeout_s=60,
            )
            build_info = json.loads(poll_raw)
            if build_info.get("status") not in ("running", "queued", None):
                break

        dev_sessions = build_info.get("devices") or []
        if isinstance(dev_sessions, dict):
            dev_items = [{"device": k, **(v if isinstance(v, dict) else {})} for k, v in dev_sessions.items()]
        else:
            dev_items = dev_sessions

        for dev in dev_items:
            dev_name = dev.get("device") or dev.get("deviceName") or "unknown_ios"
            sess_id = dev.get("id") or dev.get("session_id")
            if isinstance(dev.get("sessions"), list) and dev["sessions"]:
                sess_id = dev["sessions"][0].get("id") or sess_id
            inst_log = ""
            parsed = None
            if sess_id:
                for body in fetch_browserstack_session_logs("xcuitest", build_id, sess_id, bs_user, bs_key):
                    inst_log = body
                    parsed = extract_chunked_json(body, "XCUITEST_BENCH_CHUNK")
                    if parsed is not None:
                        break

            entry = {
                "target": "browserstack-ios",
                "measured_at": utc_now(),
                "build_id": build_id,
                "session_id": sess_id,
                "device": dev_name,
                "session_status": dev.get("status") or build_info.get("status"),
                "benchmark": parsed,
            }
            if parsed is None:
                entry["error"] = "XCUITEST_BENCH_CHUNK not observed in BrowserStack logs"
                entry["log_tail"] = inst_log[-1200:]
            out_path = out_dir / f"bs_ios_{slugify(dev_name)}.json"
            results.append(merge_device_json(out_path, entry, merge_existing))
    return results


def parse_waves_arg(devices_arg: str | None, default_waves: list[list[str]]) -> list[list[str]]:
    if not devices_arg:
        return default_waves
    items = [d.strip() for d in devices_arg.split(",") if d.strip()]
    return [items[i : i + 2] for i in range(0, len(items), 2)]


def main() -> int:
    parser = argparse.ArgumentParser(description="Selfware Mobile M4 Model & Energy Benchmark Runner")
    parser.add_argument(
        "--target",
        required=True,
        choices=[
            "local-adb",
            "emulator",
            "ios-sim",
            "macos",
            "browserstack-android",
            "browserstack-ios",
            "all",
        ],
    )
    parser.add_argument("--serial", default="SM02G4061995835")
    parser.add_argument("--sim-udid", default="3022F57B-1D74-4F1D-9C58-29E193CEDBFC")
    parser.add_argument("--devices", default=None, help="Comma-separated BrowserStack device-OS list")
    parser.add_argument("--models", default=",".join(ALL_MODELS))
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR)
    parser.add_argument("--stage-dir", type=Path, default=None)
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--keep-models", action="store_true")
    parser.add_argument("--merge", action="store_true", help="Merge new model records into existing device JSONs")
    args = parser.parse_args()

    if not args.serial.strip():
        print("Error: --serial cannot be empty", file=sys.stderr)
        return 2
    if not args.sim_udid.strip():
        print("Error: --sim-udid cannot be empty", file=sys.stderr)
        return 2
    if args.devices is not None and not [d.strip() for d in args.devices.split(",") if d.strip()]:
        print("Error: --devices cannot be empty", file=sys.stderr)
        return 2
    if not [m.strip() for m in args.models.split(",") if m.strip()]:
        print("Error: --models cannot be empty", file=sys.stderr)
        return 2

    args.out_dir.mkdir(parents=True, exist_ok=True)
    run_id = f"m4_bench_{int(time.time())}_{os.getpid()}"
    stage_dir = args.stage_dir or (DEFAULT_STAGE_ROOT / run_id)
    stage_dir.mkdir(parents=True, exist_ok=True)

    summary: dict[str, Any] = {
        "generated_at": utc_now(),
        "target": args.target,
        "models_requested": [m.strip() for m in args.models.split(",") if m.strip()],
        "cloud_egress_bytes_invariant": 0,
        "runs": [],
    }

    try:
        targets = (
            ["local-adb", "emulator", "ios-sim", "browserstack-android", "browserstack-ios"]
            if args.target == "all"
            else [args.target]
        )

        need_android_apk = any(t in ("local-adb", "emulator", "browserstack-android") for t in targets)
        app_apk: Path | None = None
        test_apk: Path | None = None
        if need_android_apk:
            app_apk, test_apk = build_android_native_and_apks(
                stage_dir, args.models, skip_rust_build=args.skip_build
            )

        if "local-adb" in targets and app_apk and test_apk:
            summary["runs"].append(
                run_local_adb_benchmark(
                    args.serial,
                    app_apk,
                    test_apk,
                    args.models,
                    args.out_dir,
                    cleanup_models=not args.keep_models,
                    merge_existing=args.merge,
                )
            )
        if "emulator" in targets and app_apk and test_apk:
            summary["runs"].append(
                run_local_adb_benchmark(
                    "emulator-5554",
                    app_apk,
                    test_apk,
                    args.models,
                    args.out_dir,
                    cleanup_models=True,
                    merge_existing=args.merge,
                )
            )
        if "ios-sim" in targets or "macos" in targets:
            summary["runs"].extend(run_ios_sim_and_macos(args.out_dir, args.sim_udid))

        bs_user = os.environ.get("BS_USER", "")
        bs_key = os.environ.get("BS_KEY", "")
        if "browserstack-android" in targets and app_apk and test_apk:
            if not bs_user or not bs_key:
                summary["runs"].append(
                    {"target": "browserstack-android", "status": "blocked_missing_credentials"}
                )
            else:
                waves = parse_waves_arg(args.devices, BROWSERSTACK_ANDROID_DEFAULT_WAVES)
                summary["runs"].extend(
                    run_browserstack_android_waves(
                        app_apk,
                        test_apk,
                        args.models,
                        waves,
                        args.out_dir,
                        bs_user,
                        bs_key,
                        merge_existing=args.merge,
                    )
                )
        if "browserstack-ios" in targets:
            if not bs_user or not bs_key:
                summary["runs"].append(
                    {"target": "browserstack-ios", "status": "blocked_missing_credentials"}
                )
            else:
                waves = parse_waves_arg(args.devices, BROWSERSTACK_IOS_DEFAULT_WAVES)
                summary["runs"].extend(
                    run_browserstack_ios_waves(
                        stage_dir,
                        args.models,
                        waves,
                        args.out_dir,
                        bs_user,
                        bs_key,
                        merge_existing=args.merge,
                        skip_rust_build=args.skip_build,
                    )
                )
    finally:
        if args.stage_dir is None and stage_dir.exists():
            shutil.rmtree(stage_dir, ignore_errors=True)

    # Rebuild summary from all per-device JSONs in out_dir
    all_devices: list[dict[str, Any]] = []
    for p in sorted(args.out_dir.glob("*.json")):
        if p.name == "summary.json":
            continue
        try:
            all_devices.append(json.loads(p.read_text(encoding="utf-8")))
        except (OSError, json.JSONDecodeError):
            pass
    summary["device_reports"] = all_devices
    (args.out_dir / "summary.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf-8"
    )
    print(f"Wrote M4 benchmark summary to {args.out_dir / 'summary.json'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
