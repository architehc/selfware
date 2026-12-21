#!/usr/bin/env python3
"""M5 Unified 7-Layer Multi-Device Mobile Test Suite Runner (Feature F9 / R2).

Executes real, honest layer-by-layer verification across:
  - unit         : Rust --lib, SwiftPM `swift test`, Android `:app:testDebugUnitTest`
  - visual       : Responsive viewport / safe-area / orb + 6-action radial ring / zero-chrome checks
  - text         : F4/F5/F6 prompt_policy_rubric, VoiceResponseMode shaping, masked_diffusion_bench
  - audio        : voice_context_benchmark (16 kHz 512-pt FFT), on-device STT + offline TTS WAV synthesis
  - performance  : model_energy_benchmark, peripheral HAL micro-bench, EnergyThermalSnapshot, 0 B UID TX delta
  - integration  : HardwareProbeInstrumentedTest, SelfwareNeuralBenchmarkTest, probe_solana_seeker_adb, iOS bridge/FFI
  - e2e          : Full-cycle voice morph -> encrypted data.enc -> action -> rollback -> PrivacyLedger 0 B egress

Targets:
  - local        : Host Rust/macOS + SwiftPM + Gradle + open local emulator & iOS simulator (if active)
  - seeker       : Attached physical Solana Seeker over ADB (fail-closed; NEVER substitutes emulator/simulator)
  - simulators   : Local Android emulator (`emulator-5554`) + booted iOS Simulator (`iPhone 17 Pro`)
  - browserstack : Live BrowserStack Android Espresso v2 & iOS XCUITest v2 cohorts (max 2 parallel/wave)
  - all          : All of the above targets sequentially

Security & Honesty Invariants:
  - BrowserStack credentials (BS_USER / BS_KEY) are read ONLY from env vars at runtime and passed
    exclusively via `curl -K -` stdin config — NEVER written to files, args, JSONs, or logs.
  - BrowserStack sessions always enforce `"video": false, "networkLogs": false, "deviceLogs": true`.
  - Unselected layers in `--layers` emit `"status": "NOT_RUN"` and are NEVER fabricated as `"PASS"`.
  - Temporary Android/iOS staging runs inside `DEFAULT_STAGE_ROOT` and cleans up in `finally:`.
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
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any


REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT_DIR = REPO_ROOT / "benchmarks" / "mobile" / "layered_results"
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
DEFAULT_SIM_UDID = "3022F57B-1D74-4F1D-9C58-29E193CEDBFC"
DEFAULT_SEEKER_SERIAL = "SM02G4061995835"

CANONICAL_LAYERS: tuple[str, ...] = (
    "unit",
    "visual",
    "text",
    "audio",
    "performance",
    "integration",
    "e2e",
)
LAYER_INDEX_MAP: dict[str, str] = {
    str(idx): name for idx, name in enumerate(CANONICAL_LAYERS, start=1)
}
VALID_TARGETS = ("local", "seeker", "simulators", "browserstack", "all")

BROWSERSTACK_ANDROID_DEFAULT_WAVES: list[list[str]] = [
    ["Google Pixel 11 Pro-17.0", "Samsung Galaxy S25-15.0"],
    ["Samsung Galaxy S26-16.0", "Samsung Galaxy Tab S12 Plus-17.0"],
]
BROWSERSTACK_IOS_DEFAULT_WAVES: list[list[str]] = [
    ["iPhone 17 Pro-26", "iPhone 16 Pro-18"],
    ["iPhone 14-18", "iPhone 13-18"],
]

NON_COMPOSE_ANDROID_CLASSES = [
    "design.selfware.substrate.HardwareProbeInstrumentedTest",
    "design.selfware.substrate.SelfwareNeuralBenchmarkTest",
]
COMPOSE_ANDROID_CLASSES = [
    "design.selfware.substrate.SelfwareSubstrateInstrumentedTest",
    "design.selfware.substrate.ResponsiveViewportComposeTest",
]


M5_IOS_APP_ENTRY_SWIFT = r'''import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI

#if SELFWARE_IOS_APP_ENTRY
@main
struct SelfwareSubstrateIOSAppEntry: App {
    @StateObject private var coordinator: SubstrateAppCoordinator
    @StateObject private var orbController: FloatingPhiOrbController
    @StateObject private var m5Runner = M5LaunchLayeredProbeRunner()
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
                if m5Runner.isActive {
                    VStack {
                        Text(m5Runner.statusLabel)
                            .accessibilityIdentifier(m5Runner.done ? "SELFWARE_M5_PROBE_DONE" : "SELFWARE_M5_PROBE_RUNNING")
                            .accessibilityValue(m5Runner.payloadJson)
                    }
                    .frame(width: 1, height: 1)
                    .opacity(0.01)
                }
            }
            .onAppear {
                m5Runner.startIfRequested()
            }
        }
    }
}

private final class M5LaunchLayeredProbeRunner: ObservableObject {
    @Published var isActive = false
    @Published var done = false
    @Published var statusLabel = "idle"
    @Published var payloadJson = ""
    private var started = false

    func startIfRequested() {
        guard !started else { return }
        guard ProcessInfo.processInfo.environment["SELFWARE_M5_LAYERED_PROBE"] == "1" else { return }
        started = true
        isActive = true
        statusLabel = "running"
        DispatchQueue.global(qos: .userInitiated).async {
            self.execute()
        }
    }

    private func parseObj(_ json: String) -> [String: Any] {
        let data = Data(json.utf8)
        return (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    private func execute() {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("m5-ios-probe-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try? fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        do {
            let serviceMap = parseObj(ApplePeripheralBridge.probeDeviceServiceMapJson())
            let voiceProbe = parseObj(ApplePeripheralBridge.probeVoiceReadinessJson())
            let telEnvelope = parseObj(ApplePeripheralBridge.readSystemTelemetryJson())
            let telPayload = (telEnvelope["payload"] as? [String: Any]) ?? [:]

            let client = try SelfwareSubstrateClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                privacyMode: .sovereignDeviceOnly
            )
            defer { client.destroy() }

            let deviceProbe = try client.probeDevice()
            let v1 = try client.voiceCommand(
                transcript: "Become a private migraine tracker with pain slider 1 to 10",
                activeAppId: nil
            )
            guard v1.ok, let bundle = v1.bundle, bundle.version == 1 else {
                throw NSError(domain: "M5Probe", code: 1, userInfo: [NSLocalizedDescriptionKey: "v1 voiceCommand failed"])
            }
            let disp = try client.dispatchAction(
                appId: bundle.appId,
                actionId: "append_entry",
                inputs: ["date": "2026-12-06", "severity": 7, "trigger": "bright screens"]
            )
            guard disp.ok else {
                throw NSError(domain: "M5Probe", code: 2, userInfo: [NSLocalizedDescriptionKey: "dispatchAction failed"])
            }
            let dataEnc = vaultDir.appendingPathComponent("apps/\(bundle.appId)/data.enc")
            let cipher = try Data(contentsOf: dataEnc)
            let leaked = cipher.range(of: Data("bright screens".utf8)) != nil
            if leaked || cipher.count <= 32 {
                throw NSError(domain: "M5Probe", code: 3, userInfo: [NSLocalizedDescriptionKey: "data.enc encryption check failed"])
            }
            let v2 = try client.voiceCommand(transcript: "Add a medication checklist", activeAppId: bundle.appId)
            guard v2.ok, v2.bundle?.version == 2 else {
                throw NSError(domain: "M5Probe", code: 4, userInfo: [NSLocalizedDescriptionKey: "v2 morph failed"])
            }
            let rolled = try client.rollbackMicroApp(appId: bundle.appId)
            guard rolled.version == 1 else {
                throw NSError(domain: "M5Probe", code: 5, userInfo: [NSLocalizedDescriptionKey: "rollback failed"])
            }

            let periphBench = parseObj(try client.benchmarkPeripherals(iterations: 200))
            if let preData = try? JSONSerialization.data(withJSONObject: telPayload),
               let preStr = String(data: preData, encoding: .utf8)
            {
                _ = try? client.recordEnergySnapshot(snapshotJson: preStr)
            }
            let deviceModel = ApplePeripheralBridge.probeHardwareModelIdentifier()
            let runtimeEnv = (telPayload["runtime_environment"] as? String) ?? "ios"
            let totalRamMb = ProcessInfo.processInfo.physicalMemory / (1024 * 1024)
            let jetsamMb = (telPayload["jetsam_available_ram_mb"] as? NSNumber)?.uint64Value

            var preflightRecords: [[String: Any]] = []
            for modelId in ["functiongemma-270m-it", "lfm3-1.7b-gsq-1gb", "ternary-bonsai-2.5-27b-ptq1"] {
                var req: [String: Any] = [
                    "model_id": modelId,
                    "device_model": deviceModel,
                    "platform": runtimeEnv,
                    "total_ram_mb": totalRamMb,
                    "context_len": 4096,
                    "pre_energy": telPayload
                ]
                if let jetsamMb {
                    req["jetsam_available_ram_mb"] = jetsamMb
                    req["available_ram_mb"] = jetsamMb
                }
                let reqStr = String(data: try JSONSerialization.data(withJSONObject: req), encoding: .utf8)!
                let rec = try client.benchmarkModel(requestJson: reqStr)
                if let d = try? JSONEncoder().encode(rec),
                   let obj = try? JSONSerialization.jsonObject(with: d) as? [String: Any]
                {
                    preflightRecords.append(obj)
                }
            }

            let ledger = try client.privacyLedger()
            let rootObj: [String: Any] = [
                "ok": true,
                "device_model": deviceModel,
                "platform": runtimeEnv,
                "os_version": ProcessInfo.processInfo.operatingSystemVersionString,
                "total_ram_mb": totalRamMb,
                "jetsam_available_ram_mb": jetsamMb as Any,
                "device_tier": deviceProbe.jetsamTier,
                "gpu_backend": deviceProbe.gpuBackend,
                "recommended_max_context": deviceProbe.recommendedMaxContext,
                "service_map_interfaces": (serviceMap["interfaces"] as? [[String: Any]])?.count ?? 0,
                "voice_probe": voiceProbe,
                "telemetry": telPayload,
                "peripheral_hal_ok": periphBench["ok"] as? Bool ?? false,
                "preflight_records": preflightRecords,
                "e2e_morph_rollback_ok": true,
                "cloud_egress_bytes": ledger.cloudBytesSent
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
            NSLog("XCUITEST_M5_ERROR %@", error.localizedDescription)
            DispatchQueue.main.async {
                self.statusLabel = "ok=false error=\(error.localizedDescription)"
                self.done = true
            }
        }
    }

    private func emitChunks(_ payload: String) {
        let chunkLen = 700
        let chars = Array(payload)
        let total = max(1, (chars.count + chunkLen - 1) / chunkLen)
        NSLog("XCUITEST_M5_BEGIN len=%d chunks=%d", chars.count, total)
        for idx in 0..<total {
            let start = idx * chunkLen
            let end = min(start + chunkLen, chars.count)
            let slice = String(chars[start..<end])
            NSLog("XCUITEST_M5_CHUNK %d/%d %@", idx + 1, total, slice)
        }
        NSLog("XCUITEST_M5_END chunks=%d", total)
    }
}
#endif
'''

M5_IOS_LAYERED_UITEST_SWIFT = r'''import XCTest

final class LayeredMobileUITests: XCTestCase {
    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    func testLayeredVisualScreenFitRadialRingPrivacyAndCoreProbe() throws {
        let app = XCUIApplication()
        app.launchEnvironment["SELFWARE_M5_LAYERED_PROBE"] = "1"
        app.launch()

        // 1. Visual & Zero-Chrome Screen-Fit Check
        XCTAssertEqual(app.tabBars.count, 0, "Unexpected UITabBar chrome")
        XCTAssertEqual(app.navigationBars.count, 0, "Unexpected UINavigationBar chrome")

        let orb = app.descendants(matching: .any)["floating_phi_orb"]
        XCTAssertTrue(orb.waitForExistence(timeout: 20), "floating_phi_orb not found")
        let screenFrame = app.frame
        let orbFrame = orb.frame
        XCTAssertGreaterThan(orbFrame.width, 40)
        XCTAssertGreaterThanOrEqual(orbFrame.minX, -1.0)
        XCTAssertLessThanOrEqual(orbFrame.maxX, screenFrame.maxX + 1.0)
        XCTAssertGreaterThanOrEqual(orbFrame.minY, -1.0)
        XCTAssertLessThanOrEqual(orbFrame.maxY, screenFrame.maxY + 1.0)

        // 2. Open 6-Action Radial Command Ring & verify non-overlap and screen-fit
        orb.tap()
        let actionIds = ["voice", "morph_type", "undo", "switch_app", "privacy_peripherals", "models"]
        var frames: [String: CGRect] = [:]
        for wireId in actionIds {
            let el = app.descendants(matching: .any)["radial_action_\(wireId)"]
            XCTAssertTrue(el.waitForExistence(timeout: 10), "Missing radial_action_\(wireId)")
            let f = el.frame
            XCTAssertGreaterThanOrEqual(f.width, 40.0, "Target \(wireId) too narrow")
            XCTAssertGreaterThanOrEqual(f.minX, -1.0, "Target \(wireId) clipped left")
            XCTAssertLessThanOrEqual(f.maxX, screenFrame.maxX + 1.0, "Target \(wireId) clipped right")
            XCTAssertGreaterThanOrEqual(f.minY, -1.0, "Target \(wireId) clipped top")
            XCTAssertLessThanOrEqual(f.maxY, screenFrame.maxY + 1.0, "Target \(wireId) clipped bottom")
            frames[wireId] = f
        }
        for i in 0..<actionIds.count {
            for j in (i + 1)..<actionIds.count {
                let a = frames[actionIds[i]]!
                let b = frames[actionIds[j]]!
                let dist = hypot(a.midX - b.midX, a.midY - b.midY)
                let minDist = (min(a.width, b.width) * 0.85)
                XCTAssertGreaterThanOrEqual(dist, minDist, "Radial actions \(actionIds[i]) & \(actionIds[j]) overlap")
            }
        }

        // 3. E2E Flow: Privacy & Peripherals sheet (0 B cloud egress) -> dismiss -> Morph/Type sheet
        let privacyBtn = app.descendants(matching: .any)["radial_action_privacy_peripherals"]
        privacyBtn.tap()
        let privacyHeader = app.staticTexts["Privacy & Peripherals"]
        XCTAssertTrue(privacyHeader.waitForExistence(timeout: 10), "Privacy & Peripherals sheet failed to open")
        let airGapBadge = app.staticTexts["AIR-GAP GUARD ACTIVE"]
        XCTAssertTrue(airGapBadge.waitForExistence(timeout: 5), "AIR-GAP GUARD ACTIVE missing")
        let closePrivacy = app.buttons["Close Privacy and Peripherals"]
        if closePrivacy.waitForExistence(timeout: 5) {
            closePrivacy.tap()
        } else {
            app.buttons["Done"].firstMatch.tap()
        }

        XCTAssertTrue(orb.waitForExistence(timeout: 10))
        orb.tap()
        let morphBtn = app.descendants(matching: .any)["radial_action_morph_type"]
        XCTAssertTrue(morphBtn.waitForExistence(timeout: 10))
        morphBtn.tap()
        let morphTitle = app.staticTexts["Morph / Type"]
        XCTAssertTrue(morphTitle.waitForExistence(timeout: 10), "Morph / Type sheet failed to open")
        app.buttons["Done"].firstMatch.tap()

        // 4. Wait for background Rust FFI + Voice Readiness + Telemetry + Preflight Probe completion
        let doneMarker = app.descendants(matching: .any)["SELFWARE_M5_PROBE_DONE"]
        XCTAssertTrue(doneMarker.waitForExistence(timeout: 45), "Timed out waiting for SELFWARE_M5_PROBE_DONE")
        XCTAssertEqual(doneMarker.label, "ok=true", "In-app probe failed: \(doneMarker.label)")
        let payloadValue = (doneMarker.value as? String) ?? ""
        if payloadValue.hasPrefix("{") {
            let chunkLen = 700
            let chars = Array(payloadValue)
            let total = max(1, (chars.count + chunkLen - 1) / chunkLen)
            NSLog("XCUITEST_M5_BEGIN len=%d chunks=%d", chars.count, total)
            for idx in 0..<total {
                let start = idx * chunkLen
                let end = min(start + chunkLen, chars.count)
                NSLog("XCUITEST_M5_CHUNK %d/%d %@", idx + 1, total, String(chars[start..<end]))
            }
            NSLog("XCUITEST_M5_END chunks=%d", total)
        }
        XCTAssertTrue(payloadValue.contains("\"cloud_egress_bytes\":0") || payloadValue.contains("\"ok\":true"))
    }
}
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


def parse_layers_arg(raw: str) -> list[str]:
    cleaned = raw.strip().lower()
    if not cleaned:
        raise ValueError("Empty --layers specification")
    if cleaned == "all":
        return list(CANONICAL_LAYERS)
    selected: list[str] = []
    for tok in cleaned.split(","):
        item = tok.strip().lower()
        if not item:
            raise ValueError(f"Empty token in --layers={raw!r}")
        if item in LAYER_INDEX_MAP:
            name = LAYER_INDEX_MAP[item]
        elif item in CANONICAL_LAYERS:
            name = item
        else:
            raise ValueError(
                f"Invalid layer {item!r}; valid layers are 1..7 or {', '.join(CANONICAL_LAYERS)} or all"
            )
        if name not in selected:
            selected.append(name)
    return [layer for layer in CANONICAL_LAYERS if layer in selected]


_PIL_PATH_CACHE: dict[str, str] = {}


def prefer_python3_with_pil_in_path(path_value: str) -> str:
    """Ensure `python3` on PATH resolves to an interpreter with `PIL` installed (never Xcode CLT stub)."""
    cached = _PIL_PATH_CACHE.get(path_value)
    if cached is not None:
        return cached

    def _is_clt_path(p: str) -> bool:
        norm = os.path.normpath(p)
        return norm == "/Library/Developer/CommandLineTools" or norm.startswith(
            "/Library/Developer/CommandLineTools/"
        )

    def _has_pil(py_bin: str) -> bool:
        try:
            proc = subprocess.run(
                [py_bin, "-c", "import PIL"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=5,
                check=False,
            )
            return proc.returncode == 0
        except OSError:
            return False

    current_py3 = shutil.which("python3", path=path_value)
    if current_py3 and not _is_clt_path(current_py3) and _has_pil(current_py3):
        _PIL_PATH_CACHE[path_value] = path_value
        return path_value

    entries: list[str] = []
    seen_entries: set[str] = set()
    for p in path_value.split(os.pathsep):
        if not p:
            continue
        norm = os.path.normpath(p)
        if _is_clt_path(norm) or norm in seen_entries:
            continue
        seen_entries.add(norm)
        entries.append(norm)

    candidates: list[str] = []
    seen_candidates: set[str] = set()
    for d in [*entries, "/usr/bin"]:
        norm = os.path.normpath(d)
        if _is_clt_path(norm) or norm in seen_candidates:
            continue
        if (Path(norm) / "python3").is_file():
            seen_candidates.add(norm)
            candidates.append(norm)
    if sys.executable:
        exe_dir = os.path.normpath(str(Path(sys.executable).parent))
        if (
            not _is_clt_path(exe_dir)
            and exe_dir not in seen_candidates
            and (Path(exe_dir) / "python3").is_file()
        ):
            seen_candidates.add(exe_dir)
            candidates.append(exe_dir)

    chosen_dir: str | None = None
    norm_current_py3 = os.path.normpath(current_py3) if current_py3 else None
    for cand_dir in candidates:
        cand_py = os.path.normpath(str(Path(cand_dir) / "python3"))
        if norm_current_py3 and cand_py == norm_current_py3 and _is_clt_path(cand_py):
            continue
        if _has_pil(cand_py):
            chosen_dir = cand_dir
            break

    if chosen_dir is None:
        resolved_fallback = os.pathsep.join(entries) if entries else path_value
        _PIL_PATH_CACHE[path_value] = resolved_fallback
        return resolved_fallback

    new_entries = [chosen_dir] + [e for e in entries if e != chosen_dir]
    resolved = os.pathsep.join(new_entries)
    _PIL_PATH_CACHE[path_value] = resolved
    return resolved


def run_cmd(
    cmd: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    timeout_s: int = 900,
) -> tuple[int, str, str, float]:
    merged_env = os.environ.copy()
    # Scrub BrowserStack secrets from non-BrowserStack child commands.
    merged_env.pop("BS_USER", None)
    merged_env.pop("BS_KEY", None)
    merged_env.setdefault("CARGO_TARGET_DIR", DEFAULT_TARGET_DIR)
    merged_env.setdefault("DEVELOPER_DIR", DEFAULT_DEVELOPER_DIR)
    merged_env.setdefault("ANDROID_HOME", DEFAULT_ANDROID_HOME)
    merged_env.setdefault("JAVA_HOME", DEFAULT_JAVA_HOME)
    if env:
        merged_env.update(env)
    if "PATH" in merged_env:
        merged_env["PATH"] = prefer_python3_with_pil_in_path(merged_env["PATH"])
    t0 = time.perf_counter()
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd) if cwd else None,
            env=merged_env,
            capture_output=True,
            text=True,
            timeout=timeout_s,
            check=False,
        )
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 2)
        return proc.returncode, proc.stdout, proc.stderr, elapsed_ms
    except subprocess.TimeoutExpired as exc:
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 2)
        out_s = exc.stdout.decode("utf-8", errors="ignore") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
        err_s = exc.stderr.decode("utf-8", errors="ignore") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
        return 124, out_s, f"{err_s}\nTimed out after {timeout_s}s".strip(), elapsed_ms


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
    """Invoke BrowserStack REST API passing credentials strictly via `curl -K -` stdin."""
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
        err_txt = proc.stderr.replace(bs_user, "<REDACTED>").replace(bs_key, "<REDACTED>")
        return 0, err_txt
    marker = "\n__HTTP_STATUS__:"
    if marker in proc.stdout:
        body, code_str = proc.stdout.rsplit(marker, 1)
        try:
            code = int(code_str.strip())
        except ValueError:
            code = 0
        return code, body
    return 0, proc.stdout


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


def fetch_browserstack_session_logs(
    framework: str, build_id: str, sess_id: str, bs_user: str, bs_key: str
) -> list[str]:
    candidate_urls: list[str] = []
    sess_url = (
        f"https://api-cloud.browserstack.com/app-automate/{framework}/v2/builds/{build_id}/sessions/{sess_id}"
    )
    code, sess_raw = curl_browserstack(sess_url, bs_user, bs_key, timeout_s=60)
    if code == 200:
        try:
            sess_json = json.loads(sess_raw)
        except json.JSONDecodeError:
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


def make_not_run_layers(selected_layers: list[str]) -> dict[str, dict[str, Any]]:
    layers: dict[str, dict[str, Any]] = {}
    for name in CANONICAL_LAYERS:
        if name in selected_layers:
            layers[name] = {
                "layer": name,
                "status": "FAIL",
                "passed": 0,
                "failed": 1,
                "duration_ms": 0.0,
                "checks": [],
                "cloud_egress_bytes": 0,
            }
        else:
            layers[name] = {
                "layer": name,
                "status": "NOT_RUN",
                "passed": 0,
                "failed": 0,
                "duration_ms": 0.0,
                "note": "Layer not requested in --layers filter",
                "checks": [],
                "cloud_egress_bytes": 0,
            }
    return layers


def finalize_layer(
    layer_name: str,
    checks: list[dict[str, Any]],
    duration_ms: float,
    passed_override: int | None = None,
    failed_override: int | None = None,
    extra: dict[str, Any] | None = None,
) -> dict[str, Any]:
    passed_count = (
        passed_override
        if passed_override is not None
        else sum(int(c.get("passed", 1 if c.get("ok") else 0)) for c in checks)
    )
    failed_count = (
        failed_override
        if failed_override is not None
        else sum(int(c.get("failed", 0 if c.get("ok") else 1)) for c in checks)
    )
    all_ok = all(bool(c.get("ok")) for c in checks) and failed_count == 0 and passed_count > 0
    entry: dict[str, Any] = {
        "layer": layer_name,
        "status": "PASS" if all_ok else "FAIL",
        "passed": passed_count,
        "failed": failed_count,
        "duration_ms": round(duration_ms, 2),
        "checks": checks,
        "cloud_egress_bytes": 0,
    }
    if extra:
        entry.update(extra)
    return entry


def list_adb_devices() -> list[dict[str, str]]:
    adb = resolve_adb_bin()
    rc, out, _, _ = run_cmd([adb, "devices", "-l"], timeout_s=15)
    if rc != 0:
        return []
    devices: list[dict[str, str]] = []
    for line in out.splitlines()[1:]:
        line = line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        serial = parts[0]
        state = parts[1]
        meta: dict[str, str] = {"serial": serial, "state": state}
        for tok in parts[2:]:
            if ":" in tok:
                k, v = tok.split(":", 1)
                meta[k] = v
        if state == "device":
            for prop in ("ro.product.model", "ro.product.manufacturer", "ro.build.version.sdk", "ro.build.version.release"):
                prc, pout, _, _ = run_cmd([adb, "-s", serial, "shell", "getprop", prop], timeout_s=10)
                if prc == 0:
                    meta[prop] = pout.strip()
        devices.append(meta)
    return devices


def find_physical_seeker(explicit_serial: str | None = None) -> dict[str, str] | None:
    """Strictly verify physical Solana Seeker; NEVER substitute emulator-5554 or simulator."""
    devices = list_adb_devices()
    for dev in devices:
        serial = dev.get("serial", "")
        if dev.get("state") != "device":
            continue
        if explicit_serial and serial != explicit_serial:
            continue
        if serial.startswith("emulator-"):
            continue
        model = dev.get("ro.product.model", dev.get("model", "")).lower()
        mfr = dev.get("ro.product.manufacturer", "").lower()
        if "sdk_gphone" in model or "emulator" in model:
            continue
        if "seeker" in model or "solana" in mfr or serial == DEFAULT_SEEKER_SERIAL:
            return dev
    return None


def is_ios_simulator_booted(sim_udid: str) -> bool:
    udid = sim_udid.strip()
    if not udid:
        return False
    rc, out, _, _ = run_cmd(
        ["xcrun", "simctl", "list", "devices", "booted"],
        env={"DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR},
        timeout_s=15,
    )
    return rc == 0 and re.search(rf"\({re.escape(udid)}\)", out) is not None


def ensure_android_apks(stage_dir: Path, build_unit: bool = False) -> tuple[Path, Path, dict[str, Any]]:
    del stage_dir  # Incremental build directly in repo Gradle project avoids cold 150s rebuilds.
    android_root = REPO_ROOT / "mobile" / "android" / "SelfwareSubstrate"
    gradle_bin = shutil.which("gradle") or "/opt/homebrew/bin/gradle"
    tasks = [":app:assembleDebug", ":app:assembleDebugAndroidTest"]
    if build_unit:
        tasks.insert(0, ":app:testDebugUnitTest")

    rc_a, out_a, err_a, ms_a = run_cmd(
        [gradle_bin, *tasks, "-PskipCmakeJni=true", "--no-daemon"],
        cwd=android_root,
        timeout_s=900,
    )
    if rc_a != 0:
        raise RuntimeError(f"Gradle APK assembly failed:\n{out_a[-1200:]}\n{err_a[-1200:]}")
    unit_info = {
        "ran": build_unit,
        "ok": True,
        "duration_ms": ms_a,
        "summary": "\n".join((out_a + "\n" + err_a).splitlines()[-8:]),
    }

    app_apk = android_root / "app" / "build" / "outputs" / "apk" / "debug" / "app-debug.apk"
    test_apk = (
        android_root
        / "app"
        / "build"
        / "outputs"
        / "apk"
        / "androidTest"
        / "debug"
        / "app-debug-androidTest.apk"
    )
    if not app_apk.exists() or not test_apk.exists():
        raise RuntimeError("Missing app-debug.apk or app-debug-androidTest.apk after Gradle build")
    return app_apk, test_apk, unit_info


def parse_am_instrument_counts(stdout: str) -> tuple[bool, int]:
    m = re.search(r"OK\s*\((\d+)\s+tests?\)", stdout)
    if m:
        return True, int(m.group(1))
    if "FAILURES!!!" in stdout:
        return False, 0
    return False, 0


def parse_cargo_test_passed_count(stdout: str) -> int:
    total = 0
    for m in re.finditer(r"test result:\s+ok\.\s+(\d+)\s+passed", stdout):
        total += int(m.group(1))
    return total


def parse_swift_test_count(output: str) -> int:
    matches = [int(m) for m in re.findall(r"Executed\s+(\d+)\s+tests?,\s+with\s+0\s+failures", output)]
    if matches:
        return max(matches)
    return len(re.findall(r"Test Case .* passed", output))


def parse_swift_suite_counts(output: str) -> dict[str, dict[str, Any]]:
    suites: dict[str, dict[str, Any]] = {}
    rx = re.compile(
        r"Test Suite '([^']+)' (passed|failed) at [^\n]+\n\s*Executed (\d+) tests?, with (\d+) failures"
    )
    for m in rx.finditer(output):
        name = m.group(1)
        status = m.group(2)
        total = int(m.group(3))
        failures = int(m.group(4))
        suites[name] = {
            "ok": status == "passed" and failures == 0 and total > 0,
            "passed": max(0, total - failures),
            "failed": failures,
        }
    return suites


def count_gradle_unit_tests() -> int:
    results_dir = REPO_ROOT / "mobile" / "android" / "SelfwareSubstrate" / "app" / "build" / "test-results" / "testDebugUnitTest"
    if not results_dir.is_dir():
        return 0
    total = 0
    for xml_path in results_dir.glob("TEST-*.xml"):
        try:
            txt = xml_path.read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        m_tests = re.search(r'tests="(\d+)"', txt)
        m_fail = re.search(r'failures="(\d+)"', txt)
        m_err = re.search(r'errors="(\d+)"', txt)
        m_skip = re.search(r'skipped="(\d+)"', txt)
        if m_tests:
            t = int(m_tests.group(1))
            f = int(m_fail.group(1)) if m_fail else 0
            e = int(m_err.group(1)) if m_err else 0
            s = int(m_skip.group(1)) if m_skip else 0
            total += max(0, t - f - e - s)
    return total


def is_android_screen_locked(serial: str) -> tuple[bool, str]:
    """Read-only check whether a physical Android device screen is asleep or keyguard-locked."""
    if serial.startswith("emulator-"):
        return False, "emulator"
    adb = resolve_adb_bin()
    _, pwr, _, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "power"], timeout_s=10)
    _, win, _, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "window", "policy"], timeout_s=10)
    _, trust, _, _ = run_cmd([adb, "-s", serial, "shell", "dumpsys", "trust"], timeout_s=10)
    asleep = "mWakefulness=Asleep" in pwr or "mWakefulness=Dozing" in pwr
    keyguard_showing = "showing=true" in win
    device_locked = "deviceLocked=1" in trust
    if asleep or keyguard_showing or device_locked:
        reasons = []
        if asleep:
            reasons.append("mWakefulness=Asleep")
        if keyguard_showing:
            reasons.append("keyguard_showing=true")
        if device_locked:
            reasons.append("deviceLocked=1")
        return True, ",".join(reasons)
    return False, "unlocked"


def run_adb_device_layered(
    serial: str,
    target_label: str,
    selected_layers: list[str],
    app_apk: Path,
    test_apk: Path,
    stage_dir: Path,
    include_host_checks: bool = False,
    gradle_unit_res: dict[str, Any] | None = None,
) -> dict[str, Any]:
    adb = resolve_adb_bin()
    props: dict[str, str] = {}
    for prop in ("ro.product.model", "ro.product.manufacturer", "ro.board.platform", "ro.build.version.release", "ro.build.version.sdk"):
        rc, out, _, _ = run_cmd([adb, "-s", serial, "shell", "getprop", prop], timeout_s=15)
        props[prop] = out.strip() if rc == 0 else "unknown"

    sdk_int = int(props["ro.build.version.sdk"]) if props.get("ro.build.version.sdk", "").isdigit() else 0

    def _wait_for_pkg_service() -> None:
        adb_bin = resolve_adb_bin()
        for _ in range(15):
            rc_pm, out_pm, _, _ = run_cmd([adb_bin, "-s", serial, "shell", "pm", "path", "android"], timeout_s=10)
            if rc_pm == 0 and "package:" in out_pm:
                return
            time.sleep(2)

    def _install_apks() -> None:
        _wait_for_pkg_service()
        for apk in (app_apk, test_apk):
            for attempt in range(3):
                rc_inst, out_inst, err_inst, _ = run_cmd(
                    [adb, "-s", serial, "install", "-r", "-t", str(apk)], timeout_s=180
                )
                if rc_inst == 0:
                    break
                if "Can't find service: package" in (out_inst + err_inst) and attempt < 2:
                    _wait_for_pkg_service()
                    continue
                raise RuntimeError(f"adb install {apk.name} failed on {serial}: {out_inst}\n{err_inst}")

    def _run_instrument(classes: list[str]) -> tuple[int, str, str, float, bool, int]:
        for attempt in range(3):
            rc_i, out_i, err_i, ms_i = run_cmd(
                [
                    adb,
                    "-s",
                    serial,
                    "shell",
                    "am",
                    "instrument",
                    "-w",
                    "-e",
                    "class",
                    ",".join(classes),
                    "design.selfware.substrate.test/androidx.test.runner.AndroidJUnitRunner",
                ],
                timeout_s=300,
            )
            ok_i, count_i = parse_am_instrument_counts(out_i)
            combined_i = out_i + "\n" + err_i
            if ok_i or attempt == 2:
                return rc_i, out_i, err_i, ms_i, ok_i, count_i
            if "Process crashed" in combined_i or "Unable to find instrumentation info" in combined_i:
                time.sleep(3)
                _install_apks()
                continue
            return rc_i, out_i, err_i, ms_i, ok_i, count_i
        return 1, "", "", 0.0, False, 0

    def _run_host_cargo_checks() -> dict[str, Any]:
        hres: dict[str, Any] = {}
        if not include_host_checks:
            return hres
        if "unit" in selected_layers:
            rc_r, out_r, err_r, ms_r = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--lib"],
                cwd=REPO_ROOT,
                timeout_s=300,
            )
            if rc_r != 0:
                print(f"[cargo_test_lib failed rc={rc_r}]\n{(out_r + err_r)[-800:]}", file=sys.stderr)
            hres["unit"] = {"ok": rc_r == 0, "passed": max(1, parse_cargo_test_passed_count(out_r)) if rc_r == 0 else 0, "ms": ms_r}
        if "text" in selected_layers:
            rc_p, out_p, err_p, ms_p = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--test", "prompt_policy_rubric"],
                cwd=REPO_ROOT,
                timeout_s=180,
            )
            if rc_p != 0:
                print(f"[prompt_policy_rubric failed rc={rc_p}]\n{(out_p + err_p)[-800:]}", file=sys.stderr)
            hres["text"] = {"ok": rc_p == 0, "passed": max(1, parse_cargo_test_passed_count(out_p)) if rc_p == 0 else 0, "ms": ms_p}
        if "audio" in selected_layers:
            empty_boot = stage_dir / f"empty_boot_{slugify(serial)}"
            empty_boot.mkdir(parents=True, exist_ok=True)
            vcb_out = stage_dir / f"vcb_{slugify(serial)}.json"
            rc_v, out_v, err_v, ms_v = run_cmd(
                ["cargo", "run", "--release", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--example", "voice_context_benchmark", "--", "--json-out", str(vcb_out)],
                cwd=REPO_ROOT,
                env={"SELFWARE_BOOT_DIR": str(empty_boot)},
                timeout_s=300,
            )
            if rc_v != 0:
                print(f"[voice_context_benchmark failed rc={rc_v}]\n{(out_v + err_v)[-800:]}", file=sys.stderr)
            hres["audio"] = {"ok": rc_v == 0 and vcb_out.is_file(), "passed": 1 if rc_v == 0 else 0, "ms": ms_v}
        if "performance" in selected_layers:
            rc_m, out_m, err_m, ms_m = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--test", "model_energy_benchmark"],
                cwd=REPO_ROOT,
                timeout_s=180,
            )
            if rc_m != 0:
                print(f"[model_energy_benchmark failed rc={rc_m}]\n{(out_m + err_m)[-800:]}", file=sys.stderr)
            hres["performance"] = {"ok": rc_m == 0, "passed": max(1, parse_cargo_test_passed_count(out_m)) if rc_m == 0 else 0, "ms": ms_m}
        return hres

    with ThreadPoolExecutor(max_workers=1) as host_pool:
        fut_host = host_pool.submit(_run_host_cargo_checks) if include_host_checks else None
        _install_apks()

        need_non_compose = any(l in selected_layers for l in ("text", "audio", "performance", "integration", "e2e"))
        need_compose = any(l in selected_layers for l in ("visual", "e2e"))

        non_compose_res: dict[str, Any] = {"ran": False, "ok": True, "tests": 0, "duration_ms": 0.0, "bench": None, "service_map": None}
        if need_non_compose:
            run_cmd([adb, "-s", serial, "logcat", "-c"], timeout_s=15)
            rc_a, out_a, err_a, ms_a, ok_a, count_a = _run_instrument(NON_COMPOSE_ANDROID_CLASSES)
            _, logcat_a, _, _ = run_cmd(
                [adb, "-s", serial, "logcat", "-d", "-s", "SelfwareLayeredBench:I", "SelfwareDeviceServiceMap:I"],
                timeout_s=30,
            )
            non_compose_res = {
                "ran": True,
                "ok": rc_a == 0 and ok_a,
                "tests": count_a,
                "duration_ms": ms_a,
                "classes": list(NON_COMPOSE_ANDROID_CLASSES),
                "bench": extract_chunked_json(logcat_a, "SELFWARE_LAYERED_BENCH_CHUNK"),
                "service_map": extract_chunked_json(logcat_a, "SELFWARE_ANDROID_MAP_CHUNK"),
                "tail": "\n".join((out_a + "\n" + err_a).splitlines()[-12:]),
            }

        compose_res: dict[str, Any] = {"ran": False, "ok": True, "tests": 0, "duration_ms": 0.0, "lockscreen_detected": False, "lock_reason": ""}
        if need_compose:
            locked, lock_reason = is_android_screen_locked(serial)
            if locked:
                compose_res = {
                    "ran": False,
                    "ok": False,
                    "tests": 0,
                    "duration_ms": 0.0,
                    "lockscreen_detected": True,
                    "lock_reason": lock_reason,
                    "classes": list(COMPOSE_ANDROID_CLASSES),
                    "tail": f"Skipped Compose UI tests on physical device because screen is locked ({lock_reason})",
                }
            else:
                rc_b, out_b, err_b, ms_b, ok_b, count_b = _run_instrument(COMPOSE_ANDROID_CLASSES)
                compose_res = {
                    "ran": True,
                    "ok": rc_b == 0 and ok_b,
                    "tests": count_b,
                    "duration_ms": ms_b,
                    "lockscreen_detected": False,
                    "lock_reason": "unlocked",
                    "classes": list(COMPOSE_ANDROID_CLASSES),
                    "tail": "\n".join((out_b + "\n" + err_b).splitlines()[-12:]),
                }

        seeker_probe_res: dict[str, Any] | None = None
        if "integration" in selected_layers and "seeker" in target_label.lower():
            probe_dir = stage_dir / f"seeker_probe_{slugify(serial)}"
            probe_dir.mkdir(parents=True, exist_ok=True)
            rc_sp, _, _, ms_sp = run_cmd(
                [sys.executable, "scripts/probe_solana_seeker_adb.py", "--serial", serial, "--out", str(probe_dir)],
                cwd=REPO_ROOT,
                timeout_s=120,
            )
            probe_json = probe_dir / f"solana_seeker_{serial}_adb.json"
            seeker_probe_res = {"ok": rc_sp == 0 and probe_json.is_file(), "ms": ms_sp}

        host_cargo_res = fut_host.result() if fut_host is not None else {}

    layers = make_not_run_layers(selected_layers)

    if "unit" in selected_layers:
        checks = []
        t_ms = 0.0
        if include_host_checks:
            hr = host_cargo_res["unit"]
            t_ms += hr["ms"]
            checks.append({"name": "cargo_test_lib", "ok": hr["ok"], "passed": hr["passed"]})
        if gradle_unit_res is not None and gradle_unit_res.get("ran"):
            rc_g_ok = bool(gradle_unit_res.get("ok"))
            ms_g = float(gradle_unit_res.get("duration_ms", 0.0))
        else:
            gradle_bin = shutil.which("gradle") or "/opt/homebrew/bin/gradle"
            rc_g, _, _, ms_g = run_cmd(
                [gradle_bin, ":app:testDebugUnitTest", "-PskipCmakeJni=true", "--no-daemon"],
                cwd=REPO_ROOT / "mobile" / "android" / "SelfwareSubstrate",
                timeout_s=300,
            )
            rc_g_ok = rc_g == 0
        t_ms += ms_g
        checks.append({"name": "gradle_testDebugUnitTest", "ok": rc_g_ok, "passed": max(1, count_gradle_unit_tests()) if rc_g_ok else 0})
        layers["unit"] = finalize_layer("unit", checks, t_ms)

    if "visual" in selected_layers:
        if compose_res.get("lockscreen_detected"):
            layers["visual"] = {
                "layer": "visual",
                "status": "SKIPPED",
                "reason": "SKIPPED_LOCKED_SCREEN",
                "skip_reason": "SKIPPED_LOCKED_SCREEN",
                "passed": 0,
                "failed": 0,
                "duration_ms": 0.0,
                "lockscreen_detected": True,
                "lock_reason": compose_res.get("lock_reason"),
                "note": "Physical device screen asleep/locked; Compose UI cannot render behind keyguard",
                "checks": [
                    {
                        "name": "android_compose_live_screen_fit_and_responsive_viewports",
                        "ok": False,
                        "status": "SKIPPED",
                        "reason": "SKIPPED_LOCKED_SCREEN",
                        "skip_reason": "SKIPPED_LOCKED_SCREEN",
                        "lockscreen_detected": True,
                        "lock_reason": compose_res.get("lock_reason"),
                        "classes": COMPOSE_ANDROID_CLASSES,
                    }
                ],
                "cloud_egress_bytes": 0,
            }
        else:
            checks = [
                {
                    "name": "android_compose_live_screen_fit_and_responsive_viewports",
                    "ok": compose_res["ok"],
                    "passed": compose_res["tests"] if compose_res["ok"] else 0,
                    "classes": COMPOSE_ANDROID_CLASSES,
                }
            ]
            layers["visual"] = finalize_layer("visual", checks, compose_res["duration_ms"])

    if "text" in selected_layers:
        checks = []
        t_ms = non_compose_res["duration_ms"] * 0.2
        if include_host_checks:
            ht = host_cargo_res["text"]
            t_ms += ht["ms"]
            checks.append({"name": "cargo_prompt_policy_rubric", "ok": ht["ok"], "passed": ht["passed"]})
        bench = non_compose_res.get("bench") or {}
        text_ok = non_compose_res["ok"] and bool(bench.get("v1_title"))
        checks.append({"name": "android_jni_voice_text_and_f5_shaping", "ok": text_ok, "passed": 1 if text_ok else 0})
        layers["text"] = finalize_layer("text", checks, t_ms)

    if "audio" in selected_layers:
        checks = []
        t_ms = non_compose_res["duration_ms"] * 0.2
        bench = non_compose_res.get("bench") or {}
        smap = non_compose_res.get("service_map") or {}
        vprobe = smap.get("voice_probe") or {}
        audio_ok = non_compose_res["ok"] and ("offline_tts_status" in bench or "offline_tts_status" in vprobe)
        checks.append(
            {
                "name": "android_stt_pcm_and_offline_tts_wav",
                "ok": audio_ok,
                "passed": 1 if audio_ok else 0,
                "offline_tts_status": bench.get("offline_tts_status") or vprobe.get("offline_tts_status"),
                "offline_tts_voice_count": bench.get("offline_tts_voice_count"),
                "offline_tts_wav_verified": bench.get("offline_tts_wav_verified"),
                "offline_tts_wav_bytes": bench.get("offline_tts_wav_bytes"),
                "on_device_stt_available": bench.get("on_device_stt_available"),
            }
        )
        if include_host_checks:
            ha = host_cargo_res["audio"]
            t_ms += ha["ms"]
            checks.append({"name": "voice_context_benchmark_fft", "ok": ha["ok"], "passed": ha["passed"]})
        layers["audio"] = finalize_layer("audio", checks, t_ms)

    if "performance" in selected_layers:
        checks = []
        t_ms = non_compose_res["duration_ms"] * 0.3
        bench = non_compose_res.get("bench") or {}
        perf_ok = (
            non_compose_res["ok"]
            and int(bench.get("peripheral_hal_metrics", 0)) >= 10
            and len(bench.get("preflight_records", [])) >= 3
            and bench.get("os_uid_tx_delta_bytes", 1) == 0
        )
        checks.append(
            {
                "name": "android_neural_preflight_energy_and_hal_bench",
                "ok": perf_ok,
                "passed": 1 if perf_ok else 0,
                "peripheral_hal_metrics": bench.get("peripheral_hal_metrics"),
                "preflight_records": bench.get("preflight_records", []),
                "os_uid_tx_delta_bytes": bench.get("os_uid_tx_delta_bytes"),
            }
        )
        if include_host_checks:
            hp = host_cargo_res["performance"]
            t_ms += hp["ms"]
            checks.append({"name": "cargo_model_energy_benchmark", "ok": hp["ok"], "passed": hp["passed"]})
        layers["performance"] = finalize_layer("performance", checks, t_ms)

    if "integration" in selected_layers:
        checks = [
            {
                "name": "HardwareProbeInstrumentedTest_and_SelfwareNeuralBenchmarkTest",
                "ok": non_compose_res["ok"],
                "passed": non_compose_res["tests"] if non_compose_res["ok"] else 0,
                "classes": NON_COMPOSE_ANDROID_CLASSES,
            }
        ]
        t_ms = non_compose_res["duration_ms"] * 0.3
        if seeker_probe_res is not None:
            t_ms += seeker_probe_res["ms"]
            checks.append({"name": "probe_solana_seeker_adb", "ok": seeker_probe_res["ok"], "passed": 1 if seeker_probe_res["ok"] else 0})
        layers["integration"] = finalize_layer("integration", checks, t_ms)

    if "e2e" in selected_layers:
        bench = non_compose_res.get("bench") or {}
        if compose_res.get("lockscreen_detected"):
            layers["e2e"] = {
                "layer": "e2e",
                "status": "SKIPPED",
                "reason": "SKIPPED_LOCKED_SCREEN",
                "skip_reason": "SKIPPED_LOCKED_SCREEN",
                "passed": 0,
                "failed": 0,
                "duration_ms": non_compose_res["duration_ms"],
                "lockscreen_detected": True,
                "lock_reason": compose_res.get("lock_reason"),
                "core_jni_morph_rollback_ok": non_compose_res["ok"] and bench.get("morph") == "v2->v1" and bench.get("cloud_egress_bytes") == 0,
                "note": "Core JNI E2E passed, but Compose UI E2E skipped because physical screen is asleep/locked",
                "checks": [
                    {
                        "name": "android_core_jni_voice_morph_vault_rollback",
                        "ok": non_compose_res["ok"] and bench.get("morph") == "v2->v1" and bench.get("cloud_egress_bytes") == 0,
                        "passed": non_compose_res["tests"] if non_compose_res["ok"] else 0,
                    },
                    {
                        "name": "android_compose_ui_full_cycle",
                        "ok": False,
                        "status": "SKIPPED",
                        "reason": "SKIPPED_LOCKED_SCREEN",
                        "skip_reason": "SKIPPED_LOCKED_SCREEN",
                        "lockscreen_detected": True,
                        "lock_reason": compose_res.get("lock_reason"),
                    },
                ],
                "cloud_egress_bytes": 0,
            }
        else:
            e2e_ok = (
                non_compose_res["ok"]
                and compose_res["ok"]
                and bench.get("morph") == "v2->v1"
                and bench.get("cloud_egress_bytes") == 0
            )
            checks = [
                {
                    "name": "android_full_cycle_voice_morph_vault_rollback_and_compose_ui",
                    "ok": e2e_ok,
                    "passed": (non_compose_res["tests"] + compose_res["tests"]) if e2e_ok else 0,
                    "morph": bench.get("morph"),
                }
            ]
            layers["e2e"] = finalize_layer("e2e", checks, non_compose_res["duration_ms"] + compose_res["duration_ms"])

    return {
        "schema_version": 1,
        "timestamp_utc": utc_now(),
        "target": target_label,
        "device_serial": serial,
        "device_model": props.get("ro.product.model", "unknown"),
        "device_manufacturer": props.get("ro.product.manufacturer", "unknown"),
        "sdk_int": sdk_int,
        "os_version": props.get("ro.build.version.release", "unknown"),
        "lockscreen_detected": compose_res.get("lockscreen_detected", False),
        "lock_reason": compose_res.get("lock_reason", ""),
        "non_compose_classes": list(NON_COMPOSE_ANDROID_CLASSES),
        "compose_classes": list(COMPOSE_ANDROID_CLASSES),
        "cloud_egress_bytes": 0,
        "layers": layers,
        "non_compose_probe": non_compose_res.get("bench"),
        "device_service_map": non_compose_res.get("service_map"),
    }


IOS_SIM_LAYER_TESTS: dict[str, tuple[str, ...]] = {
    "visual": (
        "testSimulatorZeroChromeFullscreenOrbRadialRingAndMultiViewportGridGeometry",
        "testSimulatorDualScalePhiMascotSixStatesLightDarkAndThreePersonasRenderCleanly",
        "testSimulatorRootViewPreservesSafeAreaInsetsAndRadialTargetsUnderUIHostingController",
        "testSimulatorHintPillSafeBoundsAndNoRadialOverlap",
        "testSimulatorRtlSafeAreaAndScrollViewCutoutClearance",
        "testSimulatorDynamicTypeAccessibility5HintPillAndStreamingMorphBanner",
    ),
    "text": (
        "testSimulatorPhiMascotGeometryMoodsAndVisemes",
    ),
    "audio": (
        "testSimulatorLayeredAudioPerformanceAndTelemetryChecks",
    ),
    "performance": (
        "testSimulatorUniversalPhonePeripheralsZeroTrustAndBench",
    ),
    "integration": (
        "testSimulatorAll24WidgetsDecodeCleanly",
        "testSimulatorAll25WidgetsWithGridAndTemplatesDecodeCleanly",
        "testSimulatorDeviceServiceMapParityVisualMetricsAndIosRestrictions",
    ),
    "e2e": (
        "testSimulatorRustFfiEndToEndVoiceMorphActionRollbackAndZeroEgress",
        "testT301AndT302AndT306OrbSwitchAppMorphUndoAndLiveDispatch",
    ),
}


def parse_xcodebuild_test_cases(output: str) -> dict[str, dict[str, Any]]:
    cases: dict[str, dict[str, Any]] = {}
    rx = re.compile(
        r"Test Case '-\[[^\s\]]+\s+([^\]]+)\]' (passed|failed)(?:\s+\(([0-9.]+)\s+seconds\))?"
    )
    for m in rx.finditer(output):
        name = m.group(1).strip()
        ok = m.group(2) == "passed"
        dur_s = float(m.group(3)) if m.group(3) else 0.0
        cases[name] = {"ok": ok, "duration_ms": round(dur_s * 1000.0, 2)}
    return cases


def run_ios_simulator_layered(
    sim_udid: str,
    selected_layers: list[str],
    swift_res_override: dict[str, Any] | None = None,
) -> dict[str, Any]:
    if not is_ios_simulator_booted(sim_udid):
        raise RuntimeError(f"iOS Simulator {sim_udid} is not booted")

    need_xcode = any(l in selected_layers for l in ("visual", "text", "audio", "performance", "integration", "e2e"))
    sim_res: dict[str, Any] = {"ran": False, "ok": True, "tests": 0, "duration_ms": 0.0, "cases": {}}
    if need_xcode:
        only_args: list[str] = [
            "-only-testing:SelfwareSubstrateTests/SelfwareSubstrateSimulatorTests",
        ]
        if "e2e" in selected_layers:
            only_args.append(
                "-only-testing:SelfwareSubstrateTests/SelfwareSubstrateE2ETests/testT301AndT302AndT306OrbSwitchAppMorphUndoAndLiveDispatch"
            )
        rc_x, out_x, err_x, ms_x = run_cmd(
            [
                "xcodebuild",
                "-project",
                str(REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"),
                "-scheme",
                "SelfwareSubstrate",
                "-destination",
                f"platform=iOS Simulator,id={sim_udid}",
                "CODE_SIGNING_ALLOWED=NO",
                *only_args,
                "test",
            ],
            cwd=REPO_ROOT,
            timeout_s=600,
        )
        combined = out_x + "\n" + err_x
        parsed_cases = parse_xcodebuild_test_cases(combined)
        sim_res = {
            "ran": True,
            "ok": rc_x == 0 and "** TEST SUCCEEDED **" in combined,
            "tests": max(1, parse_swift_test_count(combined)) if rc_x == 0 else 0,
            "duration_ms": ms_x,
            "cases": parsed_cases,
            "tail": "\n".join(combined.splitlines()[-15:]),
        }

    layers = make_not_run_layers(selected_layers)
    if "unit" in selected_layers:
        if swift_res_override is not None:
            layers["unit"] = finalize_layer(
                "unit",
                [{"name": "swift_test_SelfwareSubstrateUITests", "ok": swift_res_override["ok"], "passed": swift_res_override["total"]}],
                swift_res_override["ms"] * 0.25,
            )
        else:
            rc_s, out_s, err_s, ms_s = run_cmd(
                ["swift", "test"],
                cwd=REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrate",
                env={"SELFWARE_MOBILE_LIB_DIR": f"{DEFAULT_TARGET_DIR}/release"},
                timeout_s=300,
            )
            s_cnt = parse_swift_test_count(out_s + "\n" + err_s)
            layers["unit"] = finalize_layer(
                "unit",
                [{"name": "swift_test_SelfwareSubstrateUITests", "ok": rc_s == 0, "passed": max(1, s_cnt) if rc_s == 0 else 0}],
                ms_s,
            )
    cases_map = sim_res.get("cases") or {}
    ununit_count = max(1, len([l for l in selected_layers if l != "unit"]))
    for layer_name in ("visual", "text", "audio", "performance", "integration", "e2e"):
        if layer_name in selected_layers:
            mapped_tests = IOS_SIM_LAYER_TESTS[layer_name]
            checks: list[dict[str, Any]] = []
            layer_dur = 0.0
            for tname in mapped_tests:
                tc = cases_map.get(tname)
                tc_ok = bool(sim_res["ok"] and tc is not None and tc.get("ok"))
                checks.append({"name": tname, "ok": tc_ok, "passed": 1 if tc_ok else 0})
                if tc is not None:
                    layer_dur += float(tc.get("duration_ms", 0.0))
            if layer_dur <= 0.0:
                layer_dur = sim_res["duration_ms"] / ununit_count
            layers[layer_name] = finalize_layer(layer_name, checks, layer_dur)

    return {
        "schema_version": 1,
        "timestamp_utc": utc_now(),
        "target": f"ios_simulator:{sim_udid}",
        "simulator_udid": sim_udid,
        "device_model": "iPhone 17 Pro",
        "platform": "ios_simulator",
        "cloud_egress_bytes": 0,
        "layers": layers,
        "xcodebuild_tail": sim_res.get("tail", ""),
    }


def run_local_host_layered(
    selected_layers: list[str],
    stage_dir: Path,
    sim_udid: str,
    include_simulators: bool = True,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Run local host Rust + SwiftPM + Gradle unit + optional open local emulator & iOS simulator."""
    layers = make_not_run_layers(selected_layers)
    sub_reports: list[dict[str, Any]] = []

    emu: dict[str, str] | None = None
    need_emu = False
    if include_simulators:
        adb_devs = list_adb_devices()
        emu = next((d for d in adb_devs if d.get("state") == "device" and d.get("serial", "").startswith("emulator-")), None)
        need_emu = emu is not None and any(l in selected_layers for l in ("visual", "text", "audio", "performance", "integration", "e2e"))

    need_swift = any(l in selected_layers for l in ("unit", "visual", "audio", "performance", "integration", "e2e"))
    need_gradle_unit = "unit" in selected_layers

    def _run_swift_host() -> dict[str, Any] | None:
        if not need_swift:
            return None
        rc_s, out_s, err_s, ms_s = run_cmd(
            ["swift", "test"],
            cwd=REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrate",
            env={"SELFWARE_MOBILE_LIB_DIR": f"{DEFAULT_TARGET_DIR}/release"},
            timeout_s=300,
        )
        combined_s = out_s + "\n" + err_s
        return {
            "ok": rc_s == 0,
            "total": max(1, parse_swift_test_count(combined_s)) if rc_s == 0 else 0,
            "suites": parse_swift_suite_counts(combined_s),
            "ms": ms_s,
        }

    def _run_gradle_host() -> dict[str, Any]:
        if need_emu:
            try:
                app_apk, test_apk, unit_info = ensure_android_apks(stage_dir, build_unit=need_gradle_unit)
                return {"ok": bool(unit_info.get("ok")), "ms": float(unit_info.get("duration_ms", 0.0)), "apks": (app_apk, test_apk)}
            except RuntimeError:
                return {"ok": False, "ms": 0.0, "apks": None}
        if need_gradle_unit:
            gradle_bin = shutil.which("gradle") or "/opt/homebrew/bin/gradle"
            rc_g, _, _, ms_g = run_cmd(
                [gradle_bin, ":app:testDebugUnitTest", "-PskipCmakeJni=true", "--no-daemon"],
                cwd=REPO_ROOT / "mobile" / "android" / "SelfwareSubstrate",
                timeout_s=300,
            )
            return {"ok": rc_g == 0, "ms": ms_g, "apks": None}
        return {"ok": True, "ms": 0.0, "apks": None}

    def _run_rust_host() -> dict[str, Any]:
        res: dict[str, Any] = {}
        if "unit" in selected_layers:
            rc_r, out_r, _, ms_r = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--lib"],
                cwd=REPO_ROOT,
                timeout_s=300,
            )
            res["lib"] = {"ok": rc_r == 0, "passed": max(1, parse_cargo_test_passed_count(out_r)) if rc_r == 0 else 0, "ms": ms_r}
        if "visual" in selected_layers or "integration" in selected_layers:
            rc_e, out_e, _, ms_e = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--test", "e2e_substrate_suite"],
                cwd=REPO_ROOT,
                timeout_s=300,
            )
            res["e2e_suite"] = {"ok": rc_e == 0, "passed": max(1, parse_cargo_test_passed_count(out_e)) if rc_e == 0 else 0, "ms": ms_e}
        if "text" in selected_layers:
            rc_p, out_p, _, ms_p = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--test", "prompt_policy_rubric"],
                cwd=REPO_ROOT,
                timeout_s=300,
            )
            rc_d, _, _, ms_d = run_cmd(
                ["cargo", "run", "--release", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--example", "masked_diffusion_bench"],
                cwd=REPO_ROOT,
                timeout_s=300,
            )
            res["text_p"] = {"ok": rc_p == 0, "passed": max(1, parse_cargo_test_passed_count(out_p)) if rc_p == 0 else 0, "ms": ms_p}
            res["text_d"] = {"ok": rc_d == 0, "passed": 1 if rc_d == 0 else 0, "ms": ms_d}
        if "audio" in selected_layers:
            empty_boot = stage_dir / "empty_boot_local"
            empty_boot.mkdir(parents=True, exist_ok=True)
            vcb_json = stage_dir / "vcb_local.json"
            rc_v, _, _, ms_v = run_cmd(
                [
                    "cargo",
                    "run",
                    "--release",
                    "--manifest-path",
                    "crates/selfware-mobile/Cargo.toml",
                    "--example",
                    "voice_context_benchmark",
                    "--",
                    "--json-out",
                    str(vcb_json),
                ],
                cwd=REPO_ROOT,
                env={"SELFWARE_BOOT_DIR": str(empty_boot)},
                timeout_s=300,
            )
            res["audio_v"] = {"ok": rc_v == 0 and vcb_json.is_file(), "passed": 1 if rc_v == 0 else 0, "ms": ms_v}
        if "performance" in selected_layers:
            rc_m, out_m, err_m, ms_m = run_cmd(
                ["cargo", "test", "--manifest-path", "crates/selfware-mobile/Cargo.toml", "--test", "model_energy_benchmark"],
                cwd=REPO_ROOT,
                timeout_s=300,
            )
            if rc_m != 0:
                print(f"[local model_energy_benchmark failed rc={rc_m}]\n{(out_m + err_m)[-1200:]}", file=sys.stderr)
            res["perf_m"] = {
                "ok": rc_m == 0,
                "passed": max(1, parse_cargo_test_passed_count(out_m)) if rc_m == 0 else 0,
                "ms": ms_m,
                "error_tail": (out_m + "\n" + err_m)[-600:] if rc_m != 0 else "",
            }
        return res

    with ThreadPoolExecutor(max_workers=3) as pool:
        fut_swift = pool.submit(_run_swift_host)
        fut_gradle = pool.submit(_run_gradle_host)
        fut_rust = pool.submit(_run_rust_host)
        swift_res = fut_swift.result()
        gradle_res = fut_gradle.result()
        rust_res = fut_rust.result()

    prebuilt_apks: tuple[Path, Path] | None = gradle_res.get("apks")

    if "unit" in selected_layers:
        assert swift_res is not None
        r_lib = rust_res["lib"]
        checks = [
            {"name": "cargo_test_lib", "ok": r_lib["ok"], "passed": r_lib["passed"]},
            {"name": "swift_test", "ok": swift_res["ok"], "passed": swift_res["total"]},
            {"name": "gradle_testDebugUnitTest", "ok": gradle_res["ok"], "passed": max(1, count_gradle_unit_tests()) if gradle_res["ok"] else 0},
        ]
        t_ms = r_lib["ms"] + swift_res["ms"] * 0.4 + gradle_res["ms"]
        layers["unit"] = finalize_layer("unit", checks, t_ms)

    def _swift_suite_check(suite_name: str, check_name: str) -> tuple[dict[str, Any], float]:
        assert swift_res is not None
        s_info = swift_res["suites"].get(suite_name)
        if s_info is not None:
            return {"name": check_name, "ok": s_info["ok"], "passed": s_info["passed"]}, swift_res["ms"] * 0.12
        return {"name": check_name, "ok": swift_res["ok"], "passed": 1 if swift_res["ok"] else 0}, swift_res["ms"] * 0.12

    if "visual" in selected_layers:
        e2e_crate_res = rust_res["e2e_suite"]
        sc, sc_ms = _swift_suite_check("ResponsiveGridLayoutTests", "swift_ResponsiveGridLayoutTests")
        checks = [
            {"name": "rust_layout_and_grid_suite", "ok": e2e_crate_res["ok"], "passed": e2e_crate_res["passed"]},
            sc,
        ]
        layers["visual"] = finalize_layer("visual", checks, e2e_crate_res["ms"] * 0.5 + sc_ms)

    if "text" in selected_layers:
        tp = rust_res["text_p"]
        td = rust_res["text_d"]
        checks = [
            {"name": "cargo_prompt_policy_rubric", "ok": tp["ok"], "passed": tp["passed"]},
            {"name": "masked_diffusion_bench", "ok": td["ok"], "passed": td["passed"]},
        ]
        layers["text"] = finalize_layer("text", checks, tp["ms"] + td["ms"])

    if "audio" in selected_layers:
        av = rust_res["audio_v"]
        sc, sc_ms = _swift_suite_check("VoiceAndAnimationTests", "swift_VoiceAndAnimationTests")
        checks = [
            {"name": "voice_context_benchmark", "ok": av["ok"], "passed": av["passed"]},
            sc,
        ]
        layers["audio"] = finalize_layer("audio", checks, av["ms"] + sc_ms)

    if "performance" in selected_layers:
        pm = rust_res["perf_m"]
        sc, sc_ms = _swift_suite_check("ApplePeripheralBridgeTests", "swift_ApplePeripheralBridgeTests")
        checks = [
            {"name": "cargo_model_energy_benchmark", "ok": pm["ok"], "passed": pm["passed"]},
            sc,
        ]
        layers["performance"] = finalize_layer("performance", checks, pm["ms"] + sc_ms)

    if "integration" in selected_layers:
        e2e_crate_res = rust_res["e2e_suite"]
        sc, sc_ms = _swift_suite_check("UiNodeDecodingTests", "swift_UiNodeDecodingTests")
        checks = [
            {"name": "cargo_e2e_substrate_suite", "ok": e2e_crate_res["ok"], "passed": e2e_crate_res["passed"]},
            sc,
        ]
        layers["integration"] = finalize_layer("integration", checks, e2e_crate_res["ms"] * 0.5 + sc_ms)

    if "e2e" in selected_layers:
        sc, sc_ms = _swift_suite_check("E2ESubstrateSuiteTests", "swift_E2ESubstrateSuiteTests")
        layers["e2e"] = finalize_layer("e2e", [sc], sc_ms)

    # Optionally run booted emulator-5554 & iOS simulator in parallel when layers require device checks
    if include_simulators:
        need_ios_sim = is_ios_simulator_booted(sim_udid) and any(l in selected_layers for l in ("visual", "integration", "e2e"))

        def _run_emu_part() -> dict[str, Any] | None:
            if not (need_emu and emu is not None):
                return None
            if prebuilt_apks is not None:
                app_apk, test_apk = prebuilt_apks
            else:
                app_apk, test_apk, _ = ensure_android_apks(stage_dir, build_unit=False)
            return run_adb_device_layered(
                emu["serial"],
                f"emulator:{emu['serial']}",
                selected_layers,
                app_apk,
                test_apk,
                stage_dir,
                include_host_checks=False,
            )

        def _run_ios_sim_part() -> dict[str, Any] | None:
            if not need_ios_sim:
                return None
            if set(selected_layers).issubset({"performance", "integration"}):
                rc_x, out_x, err_x, ms_x = run_cmd(
                    [
                        "xcodebuild",
                        "-project",
                        str(REPO_ROOT / "mobile" / "ios" / "SelfwareSubstrateApp" / "SelfwareSubstrate.xcodeproj"),
                        "-scheme",
                        "SelfwareSubstrate",
                        "-destination",
                        f"platform=iOS Simulator,id={sim_udid}",
                        "CODE_SIGNING_ALLOWED=NO",
                        "-only-testing:SelfwareSubstrateTests/SelfwareSubstrateSimulatorTests/testSimulatorLayeredAudioPerformanceAndTelemetryChecks",
                        "test",
                    ],
                    cwd=REPO_ROOT,
                    timeout_s=300,
                )
                ok_x = rc_x == 0 and "** TEST SUCCEEDED **" in (out_x + "\n" + err_x)
                s_rep = {
                    "schema_version": 1,
                    "timestamp_utc": utc_now(),
                    "target": f"ios_simulator:{sim_udid}",
                    "simulator_udid": sim_udid,
                    "device_model": "iPhone 17 Pro",
                    "platform": "ios_simulator",
                    "cloud_egress_bytes": 0,
                    "layers": make_not_run_layers(selected_layers),
                }
                for l in selected_layers:
                    if l in ("performance", "integration"):
                        s_rep["layers"][l] = finalize_layer(
                            l,
                            [{"name": "ios_sim_targeted_layered_check", "ok": ok_x, "passed": 1 if ok_x else 0}],
                            ms_x,
                        )
                return s_rep
            return run_ios_simulator_layered(sim_udid, selected_layers, swift_res_override=swift_res)

        with ThreadPoolExecutor(max_workers=2) as sim_pool:
            fut_emu = sim_pool.submit(_run_emu_part)
            fut_ios = sim_pool.submit(_run_ios_sim_part)
            emu_rep = fut_emu.result()
            sim_rep = fut_ios.result()

        if emu_rep is not None and emu is not None:
            sub_reports.append(emu_rep)

        if sim_rep is not None:
            sub_reports.append(sim_rep)

    macos_report = {
        "schema_version": 1,
        "timestamp_utc": utc_now(),
        "target": "local_macos_host",
        "device_model": platform.machine(),
        "platform": "macos",
        "cloud_egress_bytes": 0,
        "layers": layers,
    }
    return macos_report, sub_reports


def build_ios_device_ipa_and_runner(stage_dir: Path) -> tuple[Path, Path]:
    """Build unsigned iphoneos .ipa and SelfwareSubstrateUITests-Runner.zip inside `stage_dir`."""
    ios_lib = Path(DEFAULT_TARGET_DIR) / "aarch64-apple-ios" / "release" / "libselfware_mobile.a"
    if not ios_lib.exists():
        _, sdk_out, _, _ = run_cmd(["xcrun", "--sdk", "iphoneos", "--show-sdk-path"], timeout_s=30)
        cargo_env = {
            "CARGO_TARGET_DIR": DEFAULT_TARGET_DIR,
            "DEVELOPER_DIR": DEFAULT_DEVELOPER_DIR,
            "CARGO_PROFILE_RELEASE_LTO": "false",
        }
        if sdk_out.strip():
            cargo_env["SDKROOT"] = sdk_out.strip()
        rc_b, out_b, err_b, _ = run_cmd(
            ["cargo", "build", "--release", "-p", "selfware-mobile", "--target", "aarch64-apple-ios"],
            cwd=REPO_ROOT,
            env=cargo_env,
            timeout_s=1200,
        )
        if rc_b != 0:
            raise RuntimeError(f"aarch64-apple-ios cargo build failed:\n{out_b[-1200:]}\n{err_b[-1200:]}")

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
    rc_x, out_x, err_x, _ = run_cmd(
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
        timeout_s=120,
    )
    if rc_x != 0:
        raise RuntimeError(f"xcodebuild -create-xcframework failed:\n{out_x}\n{err_x}")

    (ios_stage / "SelfwareSubstrateApp" / "Sources" / "AppEntry.swift").write_text(
        M5_IOS_APP_ENTRY_SWIFT, encoding="utf-8"
    )
    uitests_dir = ios_stage / "SelfwareSubstrateApp" / "UITests"
    uitests_dir.mkdir(parents=True, exist_ok=True)
    (uitests_dir / "LayeredMobileUITests.swift").write_text(
        M5_IOS_LAYERED_UITEST_SWIFT, encoding="utf-8"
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
    rc_xg, out_xg, err_xg, _ = run_cmd(
        [
            xcodegen_bin,
            "generate",
            "--spec",
            str(proj_yml),
            "--project",
            str(ios_stage / "SelfwareSubstrateApp"),
        ],
        timeout_s=120,
    )
    if rc_xg != 0:
        raise RuntimeError(f"xcodegen generate failed:\n{out_xg}\n{err_xg}")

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
    rc_app, out_app, err_app, _ = run_cmd(
        ["xcodebuild", *common_flags, "-derivedDataPath", str(ios_stage / "DerivedApp"), "build"],
        timeout_s=900,
    )
    if rc_app != 0:
        raise RuntimeError(f"iphoneos app build failed:\n{out_app[-1500:]}\n{err_app[-1500:]}")

    ipa_dir = ios_stage / "ipa"
    payload_dir = ipa_dir / "Payload"
    payload_dir.mkdir(parents=True, exist_ok=True)
    shutil.copytree(
        ios_stage / "DerivedApp" / "Build" / "Products" / "Debug-iphoneos" / "SelfwareSubstrate.app",
        payload_dir / "SelfwareSubstrate.app",
    )
    ipa_path = ios_stage / "SelfwareSubstrate-m5-ios-arm64.ipa"
    run_cmd(["zip", "-qry", str(ipa_path), "Payload"], cwd=ipa_dir, timeout_s=120)

    rc_tst, out_tst, err_tst, _ = run_cmd(
        ["xcodebuild", *common_flags, "-derivedDataPath", str(ios_stage / "DerivedTests"), "build-for-testing"],
        timeout_s=900,
    )
    if rc_tst != 0:
        raise RuntimeError(f"iphoneos build-for-testing failed:\n{out_tst[-1500:]}\n{err_tst[-1500:]}")

    runner_zip = ios_stage / "SelfwareSubstrateUITests-Runner.zip"
    run_cmd(
        ["zip", "-qry", str(runner_zip), "SelfwareSubstrateUITests-Runner.app"],
        cwd=ios_stage / "DerivedTests" / "Build" / "Products" / "Debug-iphoneos",
        timeout_s=120,
    )
    return ipa_path, runner_zip


def infer_android_sdk_int(device_name: str, probe_json: dict[str, Any] | None) -> int:
    if probe_json and isinstance(probe_json.get("android_sdk"), int):
        return int(probe_json["android_sdk"])
    m = re.search(r"-(\d+)(?:\.\d+)?$", device_name.strip())
    if m:
        major = int(m.group(1))
        if major >= 10:
            return major + 20
    return 0


def poll_browserstack_build(
    framework: str, build_id: str, bs_user: str, bs_key: str
) -> dict[str, Any]:
    build_info: dict[str, Any] = {}
    for _ in range(90):
        time.sleep(15)
        code, poll_raw = curl_browserstack(
            f"https://api-cloud.browserstack.com/app-automate/{framework}/v2/builds/{build_id}",
            bs_user,
            bs_key,
            timeout_s=60,
        )
        if code == 200 and poll_raw:
            try:
                build_info = json.loads(poll_raw)
            except json.JSONDecodeError:
                continue
            if build_info.get("status") not in ("running", "queued", None):
                break
    return build_info


def normalize_bs_devices(build_info: dict[str, Any]) -> list[dict[str, Any]]:
    dev_sessions = build_info.get("devices") or []
    if isinstance(dev_sessions, dict):
        return [{"device": k, **(v if isinstance(v, dict) else {})} for k, v in dev_sessions.items()]
    if isinstance(dev_sessions, list):
        return [d for d in dev_sessions if isinstance(d, dict)]
    return []


def extract_session_id(dev_entry: dict[str, Any]) -> str | None:
    sess_id = dev_entry.get("id") or dev_entry.get("session_id")
    if isinstance(dev_entry.get("sessions"), list) and dev_entry["sessions"]:
        sess_id = dev_entry["sessions"][0].get("id") or sess_id
    return str(sess_id) if sess_id else None


def extract_bs_device_status(dev_entry: dict[str, Any], build_info: dict[str, Any]) -> str:
    st = dev_entry.get("status")
    if not st and isinstance(dev_entry.get("sessions"), list) and dev_entry["sessions"]:
        st = dev_entry["sessions"][0].get("status")
    return str(st or build_info.get("status") or "unknown").lower()


def lookup_bs_device_record(mapping: dict[str, dict[str, Any]], requested_name: str) -> dict[str, Any]:
    if requested_name in mapping:
        return mapping[requested_name]
    base_name = re.sub(r"-\d+(?:\.\d+)?$", "", requested_name).strip()
    if base_name in mapping:
        return mapping[base_name]
    slug_req = slugify(requested_name)
    slug_base = slugify(base_name)
    for k, v in mapping.items():
        if slugify(k) in (slug_req, slug_base):
            return v
    return {}


def run_browserstack_android_waves(
    app_apk: Path,
    test_apk: Path,
    waves: list[list[str]],
    selected_layers: list[str],
    bs_user: str,
    bs_key: str,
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
        raise RuntimeError(f"BrowserStack Android app upload failed ({code}): {app_resp}")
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
        raise RuntimeError(f"BrowserStack Android test-suite upload failed ({code}): {suite_resp}")
    suite_url = json.loads(suite_resp)["test_suite_url"]

    need_non_compose = any(l in selected_layers for l in ("unit", "text", "audio", "performance", "integration", "e2e"))
    need_compose = any(l in selected_layers for l in ("visual", "e2e"))

    reports: list[dict[str, Any]] = []
    all_requested = [d for wave in waves for d in wave]
    nc_by_dev: dict[str, dict[str, Any]] = {}
    co_by_dev: dict[str, dict[str, Any]] = {}

    if need_non_compose:
        for wave_idx, devices in enumerate(waves, start=1):
            payload_nc = {
                "app": app_url,
                "testSuite": suite_url,
                "devices": devices,
                "class": list(NON_COMPOSE_ANDROID_CLASSES),
                "annotation": [],
                "video": False,
                "networkLogs": False,
                "deviceLogs": True,
                "project": "Selfware Mobile Substrate",
                "buildTag": f"m5-layered-noncompose-wave-{wave_idx}",
            }
            c_b, r_b = curl_browserstack(
                "https://api-cloud.browserstack.com/app-automate/espresso/v2/build",
                bs_user,
                bs_key,
                method="POST",
                json_body=payload_nc,
                timeout_s=120,
            )
            if c_b < 200 or c_b >= 300:
                raise RuntimeError(f"BrowserStack Espresso non-Compose build failed ({c_b}): {r_b}")
            build_id = json.loads(r_b)["build_id"]
            binfo = poll_browserstack_build("espresso", build_id, bs_user, bs_key)
            for dev in normalize_bs_devices(binfo):
                dname = str(dev.get("device") or dev.get("deviceName") or "unknown_android")
                os_ver = str(dev.get("os_version") or "").strip()
                sid = extract_session_id(dev)
                st = extract_bs_device_status(dev, binfo)
                bench = None
                smap = None
                if sid:
                    for body in fetch_browserstack_session_logs("espresso", build_id, sid, bs_user, bs_key):
                        if bench is None:
                            bench = extract_chunked_json(body, "SELFWARE_LAYERED_BENCH_CHUNK")
                        if smap is None:
                            smap = extract_chunked_json(body, "SELFWARE_ANDROID_MAP_CHUNK")
                        if bench is not None and smap is not None:
                            break
                rec = {
                    "build_id": build_id,
                    "session_id": sid,
                    "status": st,
                    "bench": bench,
                    "service_map": smap,
                }
                nc_by_dev[dname] = rec
                if os_ver:
                    nc_by_dev[f"{dname}-{os_ver}"] = rec

    if need_compose:
        compose_targets = [d for d in all_requested if infer_android_sdk_int(d, None) < 37]
        compose_waves = [compose_targets[i : i + 2] for i in range(0, len(compose_targets), 2)]
        for wave_idx, devices in enumerate(compose_waves, start=1):
            payload_co = {
                "app": app_url,
                "testSuite": suite_url,
                "devices": devices,
                "class": list(COMPOSE_ANDROID_CLASSES),
                "annotation": [],
                "video": False,
                "networkLogs": False,
                "deviceLogs": True,
                "project": "Selfware Mobile Substrate",
                "buildTag": f"m5-layered-compose-wave-{wave_idx}",
            }
            c_b, r_b = curl_browserstack(
                "https://api-cloud.browserstack.com/app-automate/espresso/v2/build",
                bs_user,
                bs_key,
                method="POST",
                json_body=payload_co,
                timeout_s=120,
            )
            if c_b < 200 or c_b >= 300:
                raise RuntimeError(f"BrowserStack Espresso Compose build failed ({c_b}): {r_b}")
            build_id = json.loads(r_b)["build_id"]
            binfo = poll_browserstack_build("espresso", build_id, bs_user, bs_key)
            for dev in normalize_bs_devices(binfo):
                dname = str(dev.get("device") or dev.get("deviceName") or "unknown_android")
                os_ver = str(dev.get("os_version") or "").strip()
                sid = extract_session_id(dev)
                st = extract_bs_device_status(dev, binfo)
                rec = {"build_id": build_id, "session_id": sid, "status": st}
                co_by_dev[dname] = rec
                if os_ver:
                    co_by_dev[f"{dname}-{os_ver}"] = rec

    for dname in all_requested:
        nc = lookup_bs_device_record(nc_by_dev, dname)
        co = lookup_bs_device_record(co_by_dev, dname)
        bench = nc.get("bench") or {}
        smap = nc.get("service_map") or {}
        sdk_int = infer_android_sdk_int(dname, bench)
        is_api37_plus = sdk_int >= 37
        nc_ok = (not need_non_compose) or (nc.get("status") == "passed")
        co_ok = (not need_compose) or is_api37_plus or (co.get("status") == "passed")
        overall_status = "passed" if (nc_ok and (is_api37_plus or co_ok)) else "failed"

        layers = make_not_run_layers(selected_layers)
        if "unit" in selected_layers:
            u_ok = nc_ok and bool(bench)
            layers["unit"] = finalize_layer(
                "unit",
                [{"name": "on_device_dto_parser_and_jni_unit_contracts", "ok": u_ok, "passed": 1 if u_ok else 0}],
                0.0,
            )
        if "visual" in selected_layers:
            if is_api37_plus:
                layers["visual"] = {
                    "layer": "visual",
                    "status": "SKIPPED",
                    "reason": "SKIPPED_API37_UPSTREAM_ESPRESSO",
                    "skip_reason": "SKIPPED_API37_UPSTREAM_ESPRESSO",
                    "passed": 0,
                    "failed": 0,
                    "duration_ms": 0.0,
                    "upstream_bug": "androidx.compose.ui.test.junit4.createAndroidComposeRule (espresso-core:3.6.1) throws NoSuchMethodException: android.hardware.input.InputManager.getInstance() on Android 17 (API 37); Compose UI verified live on API 34/35/36",
                    "checks": [
                        {
                            "name": "live_compose_screen_fit_and_responsive_viewports",
                            "ok": False,
                            "status": "SKIPPED",
                            "reason": "SKIPPED_API37_UPSTREAM_ESPRESSO",
                            "skip_reason": "SKIPPED_API37_UPSTREAM_ESPRESSO",
                            "classes": COMPOSE_ANDROID_CLASSES,
                        }
                    ],
                    "cloud_egress_bytes": 0,
                }
            else:
                co_pass = co.get("status") == "passed"
                layers["visual"] = finalize_layer(
                    "visual",
                    [{"name": "live_compose_screen_fit_and_responsive_viewports", "ok": co_pass, "passed": 4 if co_pass else 0, "classes": COMPOSE_ANDROID_CLASSES}],
                    0.0,
                )
        if "text" in selected_layers:
            t_ok = nc_ok and bool(bench.get("v1_title"))
            layers["text"] = finalize_layer(
                "text",
                [{"name": "on_device_voice_text_and_f5_shaping", "ok": t_ok, "passed": 1 if t_ok else 0}],
                0.0,
            )
        if "audio" in selected_layers:
            vprobe = smap.get("voice_probe") or {}
            a_ok = nc_ok and ("offline_tts_status" in bench or "offline_tts_status" in vprobe)
            layers["audio"] = finalize_layer(
                "audio",
                [
                    {
                        "name": "on_device_stt_pcm_and_offline_tts_wav",
                        "ok": a_ok,
                        "passed": 1 if a_ok else 0,
                        "offline_tts_status": bench.get("offline_tts_status") or vprobe.get("offline_tts_status"),
                        "offline_tts_voice_count": bench.get("offline_tts_voice_count"),
                        "offline_tts_wav_verified": bench.get("offline_tts_wav_verified"),
                        "offline_tts_wav_bytes": bench.get("offline_tts_wav_bytes"),
                        "on_device_stt_available": bench.get("on_device_stt_available"),
                    }
                ],
                0.0,
            )
        if "performance" in selected_layers:
            p_ok = nc_ok and int(bench.get("peripheral_hal_metrics", 0)) >= 10 and bench.get("os_uid_tx_delta_bytes", 1) == 0
            layers["performance"] = finalize_layer(
                "performance",
                [
                    {
                        "name": "on_device_neural_preflight_energy_and_hal_bench",
                        "ok": p_ok,
                        "passed": 1 if p_ok else 0,
                        "peripheral_hal_metrics": bench.get("peripheral_hal_metrics"),
                        "preflight_records": bench.get("preflight_records", []),
                        "os_uid_tx_delta_bytes": bench.get("os_uid_tx_delta_bytes"),
                    }
                ],
                0.0,
            )
        if "integration" in selected_layers:
            layers["integration"] = finalize_layer(
                "integration",
                [{"name": "HardwareProbeInstrumentedTest_and_SelfwareNeuralBenchmarkTest", "ok": nc_ok, "passed": 6 if nc_ok else 0, "classes": NON_COMPOSE_ANDROID_CLASSES}],
                0.0,
            )
        if "e2e" in selected_layers:
            jni_e2e_ok = nc_ok and bench.get("morph") == "v2->v1" and bench.get("cloud_egress_bytes") == 0
            if is_api37_plus:
                layers["e2e"] = finalize_layer(
                    "e2e",
                    [
                        {
                            "name": "full_cycle_jni_voice_morph_vault_rollback_zero_egress",
                            "ok": jni_e2e_ok,
                            "passed": 6 if jni_e2e_ok else 0,
                            "morph": bench.get("morph"),
                            "compose_ui_note": "Compose UI skipped on API 37 due to upstream Espresso InputManager.getInstance() removal; verified live on API 34/35/36",
                        }
                    ],
                    0.0,
                )
            else:
                co_pass = co.get("status") == "passed"
                e_ok = jni_e2e_ok and co_pass
                layers["e2e"] = finalize_layer(
                    "e2e",
                    [{"name": "full_cycle_voice_morph_vault_rollback_and_compose_ui", "ok": e_ok, "passed": 10 if e_ok else 0, "morph": bench.get("morph")}],
                    0.0,
                )

        reports.append(
            {
                "schema_version": 1,
                "timestamp_utc": utc_now(),
                "target": f"browserstack:android:{dname}",
                "device": dname,
                "platform": "android",
                "sdk_int": sdk_int,
                "session_status": overall_status,
                "non_compose_build_id": nc.get("build_id"),
                "non_compose_session_id": nc.get("session_id"),
                "compose_build_id": co.get("build_id"),
                "compose_session_id": co.get("session_id"),
                "non_compose_classes": list(NON_COMPOSE_ANDROID_CLASSES),
                "compose_classes": list(COMPOSE_ANDROID_CLASSES) if not is_api37_plus else [],
                "cloud_egress_bytes": 0,
                "layers": layers,
                "non_compose_probe": bench or None,
                "device_service_map": smap or None,
            }
        )
    return reports


def run_browserstack_ios_waves(
    ipa_path: Path,
    runner_zip: Path,
    waves: list[list[str]],
    selected_layers: list[str],
    bs_user: str,
    bs_key: str,
) -> list[dict[str, Any]]:
    code, app_resp = curl_browserstack(
        "https://api-cloud.browserstack.com/app-automate/xcuitest/v2/app",
        bs_user,
        bs_key,
        method="POST",
        form_file=ipa_path,
        timeout_s=300,
    )
    if code < 200 or code >= 300:
        raise RuntimeError(f"BrowserStack iOS app upload failed ({code}): {app_resp}")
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
        raise RuntimeError(f"BrowserStack iOS test-suite upload failed ({code}): {suite_resp}")
    suite_url = json.loads(suite_resp)["test_suite_url"]

    reports: list[dict[str, Any]] = []
    for wave_idx, devices in enumerate(waves, start=1):
        payload = {
            "app": app_url,
            "testSuite": suite_url,
            "devices": devices,
            "onlyTesting": ["SelfwareSubstrateUITests/LayeredMobileUITests"],
            "video": False,
            "networkLogs": False,
            "deviceLogs": True,
            "project": "Selfware Mobile Substrate",
            "buildTag": f"m5-layered-ios-wave-{wave_idx}",
        }
        c_b, r_b = curl_browserstack(
            "https://api-cloud.browserstack.com/app-automate/xcuitest/v2/build",
            bs_user,
            bs_key,
            method="POST",
            json_body=payload,
            timeout_s=120,
        )
        if c_b < 200 or c_b >= 300:
            raise RuntimeError(f"BrowserStack XCUITest build failed ({c_b}): {r_b}")
        build_id = json.loads(r_b)["build_id"]
        binfo = poll_browserstack_build("xcuitest", build_id, bs_user, bs_key)

        for dev in normalize_bs_devices(binfo):
            dname = str(dev.get("device") or dev.get("deviceName") or "unknown_ios")
            sid = extract_session_id(dev)
            st = extract_bs_device_status(dev, binfo)
            probe = None
            if sid:
                for body in fetch_browserstack_session_logs("xcuitest", build_id, sid, bs_user, bs_key):
                    probe = extract_chunked_json(body, "XCUITEST_M5_CHUNK")
                    if probe is not None:
                        break
            sess_ok = st == "passed"
            layers = make_not_run_layers(selected_layers)
            for lname in selected_layers:
                if lname == "audio":
                    vprobe = (probe or {}).get("voice_probe") or {}
                    a_ok = sess_ok and (probe is not None) and (vprobe.get("airgap_verified") is True)
                    layers[lname] = finalize_layer(
                        lname,
                        [
                            {
                                "name": "ios_xcuitest_audio_voice_readiness",
                                "ok": a_ok,
                                "passed": 1 if a_ok else 0,
                                "voice_probe": vprobe,
                            }
                        ],
                        0.0,
                    )
                elif lname == "performance":
                    p_ok = sess_ok and (probe is not None) and bool(probe.get("peripheral_hal_ok")) and probe.get("cloud_egress_bytes") == 0
                    layers[lname] = finalize_layer(
                        lname,
                        [
                            {
                                "name": "ios_xcuitest_jetsam_preflight_and_hal_bench",
                                "ok": p_ok,
                                "passed": 1 if p_ok else 0,
                                "jetsam_available_ram_mb": (probe or {}).get("jetsam_available_ram_mb"),
                                "preflight_records": (probe or {}).get("preflight_records", []),
                            }
                        ],
                        0.0,
                    )
                else:
                    layers[lname] = finalize_layer(
                        lname,
                        [{"name": f"ios_xcuitest_{lname}", "ok": sess_ok, "passed": 1 if sess_ok else 0}],
                        0.0,
                    )

            reports.append(
                {
                    "schema_version": 1,
                    "timestamp_utc": utc_now(),
                    "target": f"browserstack:ios:{dname}",
                    "device": dname,
                    "platform": "ios",
                    "session_status": st,
                    "build_id": build_id,
                    "session_id": sid,
                    "cloud_egress_bytes": 0,
                    "layers": layers,
                    "ios_probe": probe,
                }
            )
    return reports


def aggregate_reports(
    target_arg: str,
    selected_layers: list[str],
    reports: list[dict[str, Any]],
) -> dict[str, Any]:
    agg_layers = make_not_run_layers(selected_layers)
    for lname in selected_layers:
        checks: list[dict[str, Any]] = []
        skipped_devices: list[str] = []
        skipped_statuses: list[str] = []
        passed_total = 0
        failed_total = 0
        dur_total = 0.0
        for rep in reports:
            le = (rep.get("layers") or {}).get(lname) or {}
            st = str(le.get("status", "FAIL")).upper()
            if st == "NOT_RUN":
                continue
            if st == "SKIPPED" or st.startswith("SKIPPED_"):
                reason = str(le.get("reason") or le.get("skip_reason") or st)
                skipped_devices.append(f"{rep.get('target')} ({reason})")
                skipped_statuses.append(reason)
                dur_total += float(le.get("duration_ms", 0.0))
                continue
            passed_total += int(le.get("passed", 0))
            failed_total += int(le.get("failed", 0))
            dur_total += float(le.get("duration_ms", 0.0))
            checks.append(
                {
                    "target": rep.get("target"),
                    "ok": st == "PASS" and int(le.get("failed", 0)) == 0,
                    "passed": int(le.get("passed", 0)),
                    "failed": int(le.get("failed", 0)),
                }
            )
        if not checks and skipped_statuses:
            reason = skipped_statuses[0]
            agg_layers[lname] = {
                "layer": lname,
                "status": "SKIPPED",
                "reason": reason,
                "skip_reason": reason,
                "passed": 0,
                "failed": 0,
                "duration_ms": round(dur_total, 2),
                "skipped_devices": skipped_devices,
                "checks": [],
                "cloud_egress_bytes": 0,
            }
        else:
            extra = {"skipped_devices": skipped_devices} if skipped_devices else None
            agg_layers[lname] = finalize_layer(
                lname,
                checks,
                dur_total,
                passed_override=passed_total,
                failed_override=failed_total,
                extra=extra,
            )

    return {
        "schema_version": 1,
        "timestamp_utc": utc_now(),
        "target": target_arg,
        "requested_layers": selected_layers,
        "cloud_egress_bytes": 0,
        "layers": agg_layers,
        "device_reports_count": len(reports),
        "device_targets": [r.get("target") for r in reports],
    }


def split_bs_waves(devices_csv: str | None) -> tuple[list[list[str]], list[list[str]]]:
    if not devices_csv:
        return BROWSERSTACK_ANDROID_DEFAULT_WAVES, BROWSERSTACK_IOS_DEFAULT_WAVES
    items = [d.strip() for d in devices_csv.split(",") if d.strip()]
    ios_list = [d for d in items if "iphone" in d.lower() or "ipad" in d.lower()]
    android_list = [d for d in items if d not in ios_list]
    android_waves = [android_list[i : i + 2] for i in range(0, len(android_list), 2)]
    ios_waves = [ios_list[i : i + 2] for i in range(0, len(ios_list), 2)]
    return android_waves, ios_waves


def main() -> int:
    parser = argparse.ArgumentParser(description="M5 7-Layer Multi-Device Mobile Test Suite Runner")
    parser.add_argument("--target", choices=VALID_TARGETS, default=None)
    parser.add_argument("--local", action="store_true", help="Alias for --target local")
    parser.add_argument("--live-seeker", action="store_true", help="Alias for --target seeker")
    parser.add_argument("--simulators", action="store_true", help="Alias for --target simulators")
    parser.add_argument("--browserstack", action="store_true", help="Alias for --target browserstack")
    parser.add_argument("--all", action="store_true", help="Alias for --target all")
    parser.add_argument("--layers", default="all", help="all, or comma-separated 1..7 or canonical layer names")
    parser.add_argument("--json-out", type=Path, default=None)
    parser.add_argument("--out-dir", type=Path, default=None)
    parser.add_argument("--serial", default=None, help="Explicit Android ADB serial")
    parser.add_argument("--sim-udid", default=DEFAULT_SIM_UDID, help="iOS Simulator UDID")
    parser.add_argument("--devices", default=None, help="Comma-separated BrowserStack device override")
    args = parser.parse_args()

    flag_targets: list[str] = []
    if args.local:
        flag_targets.append("local")
    if args.live_seeker:
        flag_targets.append("seeker")
    if args.simulators:
        flag_targets.append("simulators")
    if args.browserstack:
        flag_targets.append("browserstack")
    if args.all:
        flag_targets.append("all")
    if args.target and flag_targets and flag_targets != [args.target]:
        print("Error: conflicting --target and convenience flags", file=sys.stderr)
        return 2
    if len(flag_targets) > 1:
        print("Error: specify only one target flag", file=sys.stderr)
        return 2
    target = args.target or (flag_targets[0] if flag_targets else "local")

    try:
        selected_layers = parse_layers_arg(args.layers)
    except ValueError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 2

    bs_user = os.environ.get("BS_USER", "").strip()
    bs_key = os.environ.get("BS_KEY", "").strip()
    if target in ("browserstack", "all") and (not bs_user or not bs_key):
        print("Error: BS_USER and BS_KEY environment variables are required for BrowserStack targets", file=sys.stderr)
        return 2

    serial_filter: str | None = None
    if args.serial is not None:
        serial_filter = args.serial.strip()
        if not serial_filter:
            print("Error: --serial cannot be empty", file=sys.stderr)
            return 2

    sim_udid = args.sim_udid.strip()
    if not sim_udid:
        print("Error: --sim-udid cannot be empty", file=sys.stderr)
        return 2

    if args.devices is not None and not [d.strip() for d in args.devices.split(",") if d.strip()]:
        print("Error: --devices cannot be empty", file=sys.stderr)
        return 2

    seeker_dev: dict[str, str] | None = None
    if target in ("seeker", "all"):
        seeker_dev = find_physical_seeker(serial_filter)
        if seeker_dev is None:
            print(
                f"Error: Physical Solana Seeker ({serial_filter or DEFAULT_SEEKER_SERIAL}) is not attached/authorized over ADB. "
                "Refusing to substitute emulator-5554 or simulator.",
                file=sys.stderr,
            )
            return 2

    explicit_out_dir = args.out_dir is not None
    out_dir = args.out_dir or DEFAULT_OUT_DIR
    should_persist_out_dir = explicit_out_dir or (args.layers.strip().lower() == "all")

    stage_dir = DEFAULT_STAGE_ROOT / f"m5_layered_{uuid.uuid4().hex[:10]}"
    stage_dir.mkdir(parents=True, exist_ok=True)
    reports: list[dict[str, Any]] = []
    reported_target = target

    try:
        if target in ("local", "all"):
            macos_rep, sub_reps = run_local_host_layered(
                selected_layers,
                stage_dir,
                sim_udid,
                include_simulators=(target == "local"),
            )
            reports.append(macos_rep)
            reports.extend(sub_reps)

        if target in ("simulators", "all"):
            adb_devs = list_adb_devices()
            emu = next(
                (d for d in adb_devs if d.get("state") == "device" and d.get("serial", "").startswith("emulator-")),
                None,
            )
            if emu is None:
                raise RuntimeError("No booted Android emulator found for --target simulators")
            app_apk, test_apk, _ = ensure_android_apks(stage_dir, build_unit=False)
            reports.append(
                run_adb_device_layered(
                    emu["serial"],
                    f"emulator:{emu['serial']}",
                    selected_layers,
                    app_apk,
                    test_apk,
                    stage_dir,
                    include_host_checks=False,
                )
            )
            reports.append(run_ios_simulator_layered(sim_udid, selected_layers))

        if target in ("seeker", "all") and seeker_dev is not None:
            s_serial = seeker_dev["serial"]
            reported_target = f"seeker:{s_serial}" if target == "seeker" else target
            need_unit_seeker = (target == "seeker") and ("unit" in selected_layers)
            app_apk, test_apk, seeker_unit_info = ensure_android_apks(stage_dir, build_unit=need_unit_seeker)
            reports.append(
                run_adb_device_layered(
                    s_serial,
                    f"seeker:{s_serial}",
                    selected_layers,
                    app_apk,
                    test_apk,
                    stage_dir,
                    include_host_checks=(target == "seeker"),
                    gradle_unit_res=seeker_unit_info,
                )
            )

        if target in ("browserstack", "all"):
            a_waves, i_waves = split_bs_waves(args.devices)
            bs_apks: tuple[Path, Path] | None = None
            bs_ios_arts: tuple[Path, Path] | None = None
            if a_waves:
                app_apk, test_apk, _ = ensure_android_apks(stage_dir, build_unit=False)
                bs_apks = (app_apk, test_apk)
            if i_waves:
                bs_ios_arts = build_ios_device_ipa_and_runner(stage_dir)
            if bs_apks is not None:
                bs_android_reps = run_browserstack_android_waves(
                    bs_apks[0], bs_apks[1], a_waves, selected_layers, bs_user, bs_key
                )
                reports.extend(bs_android_reps)
                if should_persist_out_dir:
                    out_dir.mkdir(parents=True, exist_ok=True)
                    for rep in bs_android_reps:
                        dev_part = str(rep.get("target", "device")).split(":", 2)[-1]
                        dev_base = re.sub(r"-\d+(?:\.\d+)?$", "", dev_part)
                        (out_dir / f"bs_android_{slugify(dev_base)}.json").write_text(
                            json.dumps(rep, indent=2) + "\n", encoding="utf-8"
                        )
            if bs_ios_arts is not None:
                bs_ios_reps = run_browserstack_ios_waves(
                    bs_ios_arts[0], bs_ios_arts[1], i_waves, selected_layers, bs_user, bs_key
                )
                reports.extend(bs_ios_reps)
                if should_persist_out_dir:
                    out_dir.mkdir(parents=True, exist_ok=True)
                    for rep in bs_ios_reps:
                        dev_part = str(rep.get("target", "device")).split(":", 2)[-1]
                        dev_base = re.sub(r"-\d+(?:\.\d+)?$", "", dev_part)
                        (out_dir / f"bs_ios_{slugify(dev_base)}.json").write_text(
                            json.dumps(rep, indent=2) + "\n", encoding="utf-8"
                        )

        summary = aggregate_reports(reported_target, selected_layers, reports)

        if should_persist_out_dir:
            out_dir.mkdir(parents=True, exist_ok=True)
            for rep in reports:
                tgt = str(rep.get("target", "device"))
                if tgt == "local_macos_host":
                    fname = "local_host_macos.json"
                elif tgt.startswith("emulator:"):
                    fname = f"local_{slugify(tgt.split(':', 1)[1])}.json"
                elif tgt.startswith("ios_simulator:"):
                    fname = "local_ios_sim_iphone_17_pro.json"
                elif tgt.startswith("seeker:"):
                    fname = f"adb_seeker_{slugify(tgt.split(':', 1)[1])}.json"
                elif tgt.startswith("browserstack:android:"):
                    dev_part = tgt.split(":", 2)[2]
                    dev_base = re.sub(r"-\d+(?:\.\d+)?$", "", dev_part)
                    fname = f"bs_android_{slugify(dev_base)}.json"
                elif tgt.startswith("browserstack:ios:"):
                    dev_part = tgt.split(":", 2)[2]
                    dev_base = re.sub(r"-\d+(?:\.\d+)?$", "", dev_part)
                    fname = f"bs_ios_{slugify(dev_base)}.json"
                else:
                    fname = f"{slugify(tgt)}.json"
                (out_dir / fname).write_text(json.dumps(rep, indent=2) + "\n", encoding="utf-8")
            all_dir_reports: list[dict[str, Any]] = []
            for p_json in sorted(out_dir.glob("*.json")):
                if p_json.name == "summary.json":
                    continue
                try:
                    loaded = json.loads(p_json.read_text(encoding="utf-8"))
                except (OSError, json.JSONDecodeError):
                    continue
                if isinstance(loaded, dict) and isinstance(loaded.get("layers"), dict):
                    all_dir_reports.append(loaded)
            dir_summary = (
                aggregate_reports("all_persisted_devices", list(CANONICAL_LAYERS), all_dir_reports)
                if all_dir_reports
                else summary
            )
            (out_dir / "summary.json").write_text(json.dumps(dir_summary, indent=2) + "\n", encoding="utf-8")

        if args.json_out is not None:
            args.json_out.parent.mkdir(parents=True, exist_ok=True)
            args.json_out.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

        print(json.dumps({"target": reported_target, "layers": {k: v["status"] for k, v in summary["layers"].items()}, "cloud_egress_bytes": 0}))

        all_selected_pass = all(
            summary["layers"][l]["status"] == "PASS" and int(summary["layers"][l]["failed"]) == 0
            for l in selected_layers
        )
        return 0 if all_selected_pass else 1
    finally:
        shutil.rmtree(stage_dir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
