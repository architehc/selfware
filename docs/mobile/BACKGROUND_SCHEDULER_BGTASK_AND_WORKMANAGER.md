# Sovereign Native Background Scheduler (`BGTaskScheduler` & `WorkManager`)

**Status:** Policy Engine & OS Driver Library Verified (`v0.9.22`; explicit app-shell registration required for unattended OS wakes — see §1.1)  
**Formal Verification Alignment:** Core Lean 4 Model #10 (`formal/AutomationDataflowGraphBounds.lean`, invariants `ADG1`–`ADG5`, `0` escape hatches) & Rust `SADG v1` engine (`crates/selfware-mobile/src/automation_graph.rs`)  
**iOS Implementation:** `mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SovereignBackgroundScheduler.swift` (iOS 17.0+ / macOS 14+ testable)  
**Android Implementation:** `mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/bridge/SovereignBackgroundScheduler.kt` (Android API 29+ / pure JVM testable)  
**Bit-Exact Cross-Platform Policy SHA-256:** `76d1161190414570d019b0c1a79e43684144baecb3b1d4bc84cfe98e117410fc`  
**Privacy North Star:** `requiresNetworkConnectivity = false` / `NetworkType.NOT_REQUIRED` **ALWAYS** · `0 B` cloud egress · `0 B` biometric egress · works identically in **Airplane Mode**.

---

## 1. Architecture Overview

Every permanent `SADG v1` automation stored under `<workspace_root>/automations/` runs through a **shared, deterministic, fail-closed background policy engine** before touching either Apple's `BGTaskScheduler` or Android's `WorkManager` / `JobScheduler`.

```mermaid
flowchart TD
    G["SADG v1 Blueprints\n(GRAPH.json + HEARTBEAT.md)"] --> P["SovereignBackgroundPolicyEngine\n(ADG1-ADG5 + L3_BURNABLE + Thermal/Battery)"]
    P -->|"blocked_kill_switch"| K["Cancel All OS Tasks\n(Global Kill-Switch Supremacy)"]
    P -->|"blocked_burnable_l3"| B["Refuse Unattended Wake\n(Foreground Biometric Only)"]
    P -->|"blocked_cycle_or_taint"| C["Fail-Closed Reject\n(Cycle / Depth>8 / Taint / KV>4b / Egress>0)"]
    P -->|"deferred_low_battery / deferred_thermal"| D["Preserve Pending State\n(Zero Data Loss + Offline Retry)"]
    P -->|"executed"| IOS["iOS BGTaskScheduler\n(requiresNetworkConnectivity = false)"]
    P -->|"executed"| AND["Android WorkManager / JobScheduler\n(NetworkType.NOT_REQUIRED / NETWORK_TYPE_NONE)"]
    IOS --> LED["Append-Only RUN_LEDGER.jsonl\n(0 B Cloud Egress · Monotonic seqNo)"]
    AND --> LED
    D --> LED
    B --> LED
    C --> LED
    K --> LED
```

### Design Invariants (Swept Across Registration, Enqueue, Wake, and Ledger Paths)
1. **Hard Offline Airlock (`ADG3`):** Both the policy gate AND the OS task drivers (`AppleBGTaskSchedulerDriver`, `InMemoryBackgroundTaskDriver`, `AndroidJobSchedulerWorkDriver`, `InMemoryWorkManagerDriver`) unconditionally reject any task or blueprint requesting network connectivity (`requiresNetworkConnectivity == true` or `NetworkType != NOT_REQUIRED`) or declaring `cloudEgressBytes != 0` / `biometricEgressBytes != 0`.
2. **Strict `L3_BURNABLE` & `L3_BIOMETRIC_SIGN` Isolation (`ADG5`):** Burnable health/HR/legal flows (`autonomyTier == L3_burnable`, `isBurnableFlow == true`, or `BurnableRamScratchpad` sinks) and `L3_biometric_sign` wallet/treasury flows (`requiresForegroundBiometric == true`) **NEVER** schedule into `BGTaskScheduler` or `WorkManager` and **NEVER** execute on a silent background wake (`decision = blocked_burnable_l3`).
3. **Zero-Data-Loss Thermal & Low-Battery Deferral:** Non-critical background jobs cleanly defer without data loss when:
   - `batteryPct < 20 && !isCharging` → `decision = deferred_low_battery` (rescheduled with `requiresCharging = true`, `earliestBeginDelaySeconds = 1800`, `requiresNetworkConnectivity = false`), OR
   - `thermalLevel >= 3` (`ProcessInfo.ThermalState.critical` / Android `THERMAL_STATUS_SEVERE`+) → `decision = deferred_thermal` (rescheduled after cooldown `earliestBeginDelaySeconds = 900`, `requiresNetworkConnectivity = false`).
4. **Global Kill-Switch Supremacy (`ADG5`):** When `globalKillSwitch == true`, all dispatch is halted (`blocked_kill_switch`) and `cancelAll()` / `cancelAllWork()` immediately purges every queued OS background task.
5. **Append-Only Permanent Ledger (`ADG4`):** Every wake decision (`executed`, `deferred_low_battery`, `deferred_thermal`, `blocked_burnable_l3`, `blocked_cycle_or_taint`, `blocked_kill_switch`, `blocked_missing_requirement`) is appended monotonically to `RUN_LEDGER.jsonl` with strict `cloudEgressBytes == 0` and `biometricEgressBytes == 0` enforcement.

### 1.1 Current App-Shell Wiring & OS Scheduler Boundaries (`AGENTS.md` Rule 3 — Honest Status)
- **Verified Policy Engine & OS Drivers (Shipped Today):** `SovereignBackgroundPolicyEngine`, `AppleBGTaskSchedulerDriver`, `InMemoryBackgroundTaskDriver`, `AndroidJobSchedulerWorkDriver`, `InMemoryWorkManagerDriver`, and append-only `RUN_LEDGER.jsonl` are implemented and unit-tested in `SovereignBackgroundScheduler.swift` and `SovereignBackgroundScheduler.kt`.
- **Foreground-First Default App Shells (No Silent Background Wakes Out of the Box):**
  - **iOS (`mobile/ios/SelfwareSubstrateApp/`):** `Info.plist` declares `BGTaskSchedulerPermittedIdentifiers` (`design.selfware.substrate.heartbeat.refresh`, `design.selfware.substrate.vault.maintenance`), while intentionally omitting `UIBackgroundModes` (`fetch` / `processing`), and `Sources/AppEntry.swift` does not call `BGTaskScheduler.shared.register(...)` at launch. Thus the shipped iOS app shell executes automations strictly in the foreground until an embedder explicitly adds `UIBackgroundModes` and invokes `AppleBGTaskSchedulerDriver` during `App.init()`.
  - **Android (`mobile/android/SelfwareSubstrate/`):** `app/build.gradle.kts` keeps a zero-extra-dependency runtime footprint (omitting `androidx.work:work-runtime-ktx`) and `MainActivity.kt` does not auto-enqueue periodic jobs on startup. Unattended Android background execution uses `AndroidJobSchedulerWorkDriver` over platform `JobScheduler` (`JobInfo.NETWORK_TYPE_NONE`, API 29+) — or an optional `WorkManager` `PeriodicWorkRequest` adapter — only when explicitly registered by the host activity/application.
- **OS Platform Scheduling Boundaries:** Even when host-wired, both iOS `BGTaskScheduler` (`earliestBeginDate`) and Android `JobScheduler` / `WorkManager` (`>= 15 min` minimum periodic interval, Doze & App Standby buckets) treat wakeup timestamps as **opportunistic lower bounds, never real-time cron guarantees**, and `L3_burnable` / `L3_biometric_sign` flows remain permanently blocked from headless background execution.

---

## 2. Exact Canonical `SADG v1` Starter Blueprint Mapping

Aligned directly with `canonical_starter_blueprints()` in `crates/selfware-mobile/src/automation_graph.rs` and all 4 verified Lean 4 Model #10 witnesses in `formal/AutomationDataflowGraphBounds.lean` (plus the canonical `L3_BURNABLE` specimen):

| Canonical `blueprintId` | Autonomy Tier | Trigger (`cooldown_sec`) | iOS `BGTaskScheduler` Lane | Android `WorkManager` Unique Work | RAM (Native / Fallback) | Background Policy |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `receipt_ocr_expense_vault` | `L2_local_safe_act` | `data_change` (`60s`) | `design.selfware.substrate.vault.maintenance` (`BGProcessingTaskRequest`) | `design.selfware.substrate.work.vault.maintenance` | `320 MB` / `0 MB` (`gsq_q4_0`) | Eligible (`0 B` offline, taint-fenced) |
| `migraine_barometer_alert` | `L1_draft` | `sensor_event` (`300s`) | `design.selfware.substrate.heartbeat.refresh` (`BGAppRefreshTaskRequest`) | `design.selfware.substrate.work.heartbeat.refresh` | `320 MB` / `0 MB` (`gsq_q4_0`) | Eligible when barometer present (`blocked_missing_requirement` on barometer-less tablets) |
| `morning_sovereign_briefing` | `L1_draft` | `time_cron` `30 7 * * *` (`3600s`) | `design.selfware.substrate.heartbeat.refresh` (`BGAppRefreshTaskRequest`) | `design.selfware.substrate.work.heartbeat.refresh` | `1450 MB` / `320 MB` (`turboquant_k3v2`) | Eligible; auto-downshifts at thermal `T2` or `< 15%` battery / `< 1450 MB` RAM |
| `percolator_guarded_treasury_watch` *(UI alias: `percolator_treasury_watch`)* | `L3_biometric_sign` | `data_change` (`60s`) | **NEVER SCHEDULED** | **NEVER SCHEDULED** | `0 MB` / `0 MB` (`none_deterministic`) | **Refused (`blocked_burnable_l3`)** — requires foreground `swpoh1` biometric tap |
| `burnable_confidant_health_hr_legal` *(Specimen)* | `L3_burnable` | `heartbeat_pulse` (`300s`) | **NEVER SCHEDULED** | **NEVER SCHEDULED** | `320 MB` / `0 MB` (`gsq_q4_0`) | **Refused (`blocked_burnable_l3`)** — Burnable RAM-only health/HR/legal session |

---

## 3. Exact iOS `Info.plist` & `BGTaskScheduler` Configuration

`mobile/ios/SelfwareSubstrateApp/Info.plist` already includes `BGTaskSchedulerPermittedIdentifiers`. To activate unattended background heartbeats and offline encrypted vault maintenance on physical iOS 17.0+ devices (when opting out of the foreground-only app-shell default), also add `UIBackgroundModes` (`fetch`, `processing`) in `Info.plist` and register `AppleBGTaskSchedulerDriver` during `App.init()`:

```xml
<key>UIBackgroundModes</key>
<array>
    <string>fetch</string>
    <string>processing</string>
</array>
<key>BGTaskSchedulerPermittedIdentifiers</key>
<array>
    <string>design.selfware.substrate.heartbeat.refresh</string>
    <string>design.selfware.substrate.vault.maintenance</string>
</array>
```

### Apple Task Request Contract (`AppleBGTaskSchedulerDriver`)
- **Heartbeat Refresh (`design.selfware.substrate.heartbeat.refresh`):**
  - Uses `BGAppRefreshTaskRequest`.
  - Sets `earliestBeginDate = Date(timeIntervalSinceNow: TimeInterval(max(60, earliestBeginDelaySeconds)))`.
  - Registers via `BGTaskScheduler.shared.register(forTaskWithIdentifier:using:launchHandler:)` during app launch (`application(_:didFinishLaunchingWithOptions:)` / SwiftUI `App.init()`).
- **Vault Maintenance (`design.selfware.substrate.vault.maintenance`):**
  - Uses `BGProcessingTaskRequest`.
  - Hard-locks **`processing.requiresNetworkConnectivity = false`** unconditionally (works in Airplane Mode; `0 B` cloud egress).
  - Sets `processing.requiresExternalPower = request.requiresCharging` (becomes `true` automatically on low-battery deferral retry).
  - Always attaches `task.expirationHandler = { task.setTaskCompleted(success: false) }` so iOS thermal/CPU time-slice expirations terminate cleanly without corrupting atomic vault writes.
- **Deterministic macOS / iOS SwiftPM Testing:**
  - `SovereignBackgroundTaskDriver` protocol isolates `BGTaskScheduler.shared` behind `InMemoryBackgroundTaskDriver`, enabling fast, 100% deterministic unit tests on macOS 14+ and iOS 17.0+.

---

## 4. Exact Android `WorkManager` & `JobScheduler` Configuration

### Unique Work Names & Tags
| Task Lane | `uniqueWorkName` | Work Tag | `JobScheduler` Fallback Job ID |
| :--- | :--- | :--- | :--- |
| Heartbeat Refresh | `design.selfware.substrate.work.heartbeat.refresh` | `sadg_v1_heartbeat_refresh` | `0x53570917` |
| Vault Maintenance | `design.selfware.substrate.work.vault.maintenance` | `sadg_v1_vault_maintenance` | `0x53570918` |

### Exact `WorkManager` `PeriodicWorkRequest` Constraints
Every scheduled periodic request enforces:
- `requiredNetworkType = NetworkType.NOT_REQUIRED` (`SovereignNetworkType.NOT_REQUIRED` — **never** `CONNECTED` or `UNMETERED`).
- `requiresBatteryNotLow = true` (for all non-critical jobs).
- `requiresCharging = false` nominally (`true` on low-battery deferral retry or charging-preferred maintenance).
- `requiresStorageNotLow = true`.
- `existingWorkPolicy = ExistingPeriodicWorkPolicy.UPDATE`.
- `repeatIntervalMinutes >= 15` (`PeriodicWorkRequest.MIN_PERIODIC_INTERVAL_MILLIS`).
- `flexIntervalMinutes >= 5` (`PeriodicWorkRequest.MIN_PERIODIC_FLEX_MILLIS`, clamped to `min(15, repeat / 3)`).
- `backoffPolicy = BackoffPolicy.EXPONENTIAL`, `backoffDelaySeconds = 300`.

When integrating `androidx.work:work-runtime-ktx` in a release build:
```kotlin
val constraints = Constraints.Builder()
    .setRequiredNetworkType(NetworkType.NOT_REQUIRED) // Hard 0 B offline lock (Airplane Mode safe)
    .setRequiresBatteryNotLow(spec.constraints.requiresBatteryNotLow)
    .setRequiresCharging(spec.constraints.requiresCharging)
    .setRequiresStorageNotLow(spec.constraints.requiresStorageNotLow)
    .build()

val request = PeriodicWorkRequestBuilder<SovereignSadgWorker>(
    spec.repeatIntervalMinutes, TimeUnit.MINUTES,
    spec.flexIntervalMinutes, TimeUnit.MINUTES
)
    .setConstraints(constraints)
    .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, spec.backoffDelaySeconds, TimeUnit.SECONDS)
    .addTag(spec.taskKind.androidWorkTag)
    .build()

WorkManager.getInstance(context).enqueueUniquePeriodicWork(
    spec.uniqueWorkName,
    ExistingPeriodicWorkPolicy.UPDATE,
    request
)
```
When zero extra Gradle dependencies are desired, `AndroidJobSchedulerWorkDriver` maps the exact same `SovereignPeriodicWorkRequestSpec` onto Android SDK `JobScheduler` using **`JobInfo.NETWORK_TYPE_NONE`** (`0 B` network requirement, API 29+).

---

## 5. Battery, Thermal & `ADG1`–`ADG5` Resource Budgets

| Condition | Threshold | Scheduler Decision | State & Retry Semantics |
| :--- | :--- | :--- | :--- |
| Global Kill-Switch (`ADG5`) | `globalKillSwitch == true` | `blocked_kill_switch` | Calls `cancelAll()` / `cancelAllWork()`; zero executions |
| `L3_BURNABLE` / `L3_BIOMETRIC_SIGN` (`ADG5`) | `autonomyTier ∈ {L3_burnable, L3_biometric_sign}` or `isBurnableFlow` or `requiresForegroundBiometric` | `blocked_burnable_l3` | Never enqueued; never executed headless |
| Graph Cycle / Depth / Cooldown / Taint / KV / Egress / Net (`ADG1`–`ADG3`) | Cycle detected, `hopDepth > 8`, `cooldownSec < 60`, unfenced untrusted→privileged sink, `kvPolicy ∈ {q8_0, f16, f32}`, `egress > 0`, `networkType != NOT_REQUIRED` | `blocked_cycle_or_taint` | Rejected fail-closed prior to enqueue and at wake |
| Missing Hardware Sensor / Paused / RAM Floor (`ADG2`) | Paused, missing barometer/camera/enclave, or `availRamMb < fallbackRamMb` | `blocked_missing_requirement` | Honest fail-closed refusal |
| Critical Thermal (`thermalLevel >= 3`) | Non-critical job & `thermalLevel >= 3` | `deferred_thermal` | Preserved in `pendingDeferredBlueprintIds`; retries after `900s` offline |
| Low Battery Unplugged (`batteryPct < 20 && !isCharging`) | Non-critical job & `< 20%` unplugged | `deferred_low_battery` | Preserved in `pendingDeferredBlueprintIds`; retries after `1800s` with `requiresCharging = true`, offline |
| Warm Thermal / Low RAM / Low Battery Plugged Downshift (`ADG2`) | `thermalLevel == 2` OR `availRamMb < peakRamMb` OR (`!isCharging && batteryPct < 15` on critical jobs) | `executed` (`downshiftedToFallback = true`) | Automatically downshifts heavy processor (e.g., `1450 MB LFM3` → `320 MB FunctionGemma-270M`) |
| Nominal / Airplane Mode | `batteryPct >= 20` (or `isCharging == true`) & `thermalLevel < 3` | `executed` | Executes locally with `0 B` cloud egress |

---

## 6. Permanent `RUN_LEDGER.jsonl` Contract & Bit-Exact SHA-256 Parity

Every background wake appends a single canonical JSON line to `<workspace_root>/automations/RUN_LEDGER.jsonl`:

```json
{"seqNo":1,"runId":"run_000001_morning_sovereign_briefing","blueprintId":"morning_sovereign_briefing","triggerKind":"time_cron","decision":"executed","durationMs":42,"cloudEgressBytes":0,"biometricEgressBytes":0,"timestampUnixMs":1765670400000,"policySha256":"76d1161190414570d019b0c1a79e43684144baecb3b1d4bc84cfe98e117410fc","downshiftedToFallback":false,"effectiveRamMb":1450,"reason":"Executed locally in native (1450 MB) mode (Airplane Mode verified, 0 B cloud egress)."}
```

### Append-Only Monotonic Guarantees (`ADG4`)
- `seqNo` strictly increments `1, 2, 3, ...`; out-of-order appends throw `nonMonotonicLedgerSequence` (`NonMonotonicLedgerSequence`).
- Any entry with `cloudEgressBytes != 0` or `biometricEgressBytes != 0` throws `nonZeroEgressViolation` (`NonZeroEgressViolation`) and never mutates the ledger.
- Negative `durationMs` throws `invalidDuration` (`InvalidDuration`).

### Verified Cross-Platform SHA-256 Digests (Locked in Both iOS & Android Test Suites)
| Artifact | Bit-Exact SHA-256 Digest (iOS Swift `CryptoKit` == Android Kotlin `MessageDigest`) |
| :--- | :--- |
| Canonical 4-Starter-Blueprint Schedule Policy (`sadg_bg_scheduler_v1`) | `76d1161190414570d019b0c1a79e43684144baecb3b1d4bc84cfe98e117410fc` |
| Deterministic 5-Decision `RUN_LEDGER.jsonl` Transcript (`executed`, `deferred_low_battery`, `deferred_thermal`, `blocked_burnable_l3`, `blocked_cycle_or_taint`) | `e7c2aec409b3d096cf64d8cd0713b8699d5a72aa4b4fb91aee539539a5a25f35` |

---

## 7. Verification Commands

- **iOS (SwiftPM, isolated scratch path):**
  ```bash
  cd mobile/ios/SelfwareSubstrate && \
  DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer \
  SELFWARE_MOBILE_LIB_DIR=../../../target/debug \
  swift test --scratch-path /tmp/sw-build-s15 --filter SovereignBackgroundSchedulerTests
  ```
- **Android (Gradle JVM unit tests):**
  ```bash
  cd mobile/android/SelfwareSubstrate && \
  JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
  ANDROID_HOME=/opt/homebrew/share/android-commandlinetools \
  gradle --no-daemon testDebugUnitTest --tests "design.selfware.substrate.SovereignBackgroundSchedulerUnitTest"
  ```
