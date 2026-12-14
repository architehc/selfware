# Selfware Mobile — OS Entry Points, Calm Launch, Tiny Offline STT & Zero-Cloud LAN Sync Architecture

**Status:** Canonical UX & System Integration Implementation Blueprint (`release/v0.9.17-mobile`)  
**Catalog & Budget Verification:** `scripts/verified_model_catalog.py` · `scripts/verify_experiment_and_style_readiness.py`  
**Related Specifications:**
- `docs/mobile/MIRAGE_UI_SEGMENTATION_DEFAULT_PACKAGE_SPEC.md` (`mirage-ui-51m-cact-q2`, `21,611,043 B` / `20.61 MiB`, SHA-256 `4249a0f7515272ff76b9414bec17d7e7daf84b15b66c7fb4f17fce1e66f9f237`)
- `docs/mobile/VISION_SELF_HELP_AND_MAINTENANCE_PROGRAMS.md` (3-Tier Vision Pyramid & RFC-1918 mTLS Guard)
- `docs/mobile/MOBILE_E2E_WORKFLOW_AND_PERMISSIONS_SPEC.md` (Zero-Boot-Prompt UX & Plain-Language Permissions)
- `docs/mobile/APP_STORE_AND_PLAY_STORE_PRIVACY_DECLARATIONS.md` (`0 B` ambient cloud egress, `Data Not Collected`)

> **Honest Status Notice (`AGENTS.md` Rules 3 & 4):** Every model byte size, SHA-256 digest, Lean 4 `HWI1` / `DH2` threshold, and cold-install budget figure below is measured directly from `scripts/verified_model_catalog.py`, `formal/device_capability_honesty_table.json`, and `formal/hardware_setup_human_pq_table.json`. Native OS entry-point targets (`SelfwareShareExtension`, `AppIntents`, Android `TileService` / `GlanceAppWidget`, bundled `~30 MB` STT engine, RFC-1918 mTLS LAN Delta Sync, and `demo_sandbox_v1`) are specified below as an exact implementation blueprint; Style-Pack LoRAs (`lora-style-*`) and Hardware DSP Heads (`dsp-*`) remain honestly marked `training_ready_pending_gpu` until trained on GPU and SHA-256 pinned.

---

## 1. Executive Summary & Measured Cold-Install Budget (`<= 250 MiB`)

Selfware Mobile now pairs a pure-Rust encrypted substrate (`crates/selfware-mobile`), **100 parametric micro-app archetypes**, **16 offline vision self-help/maintenance programs**, and **9 Sovereign Studios** with a strict **`0 B` ambient cloud egress** posture. To make this substrate effortless in daily life and immediately legible in the first 60 seconds, five complementary UX and OS integration wins must work together as one coherent architecture:

1. **1-Second OS Entry Points:** Capture screenshots, PDFs, receipts, voice commands, or camera views directly from iOS (Share Extension, Action Button `AppIntents`, Siri local handoff) and Android (`ACTION_SEND`, Quick Settings `TileService`, Glance Home Widget) under mandatory untrusted-ingress quarantine (`MC2` / `ADG3`).
2. **Calm "First-60-Seconds" 3-Action Home Canvas + Universal Command Palette (`Cmd+K` / Orb Tap):** Present a serene 3-action launch canvas (`>= 92%` Full-Pixel content budget, zero boot permission popups) while keeping **all 9 Studios**, 100 archetypes, 16 vision programs, and privacy actions 1 tap or 1 keystroke away.
3. **Tiny Bundled Offline STT (`~30 MB` / `<= 30 MiB`):** Close the Airplane-Mode and non-GMS voice gap (`dg6_android_legacy_nongms`, Android API 29–30, GrapheneOS/CalyxOS, iOS without downloaded Siri packs, WebGPU/WASM) while remaining strictly inside the **`<= 250 MiB`** cold-install budget.
4. **Zero-Cloud RFC-1918 mTLS LAN Device-to-Device Sync:** Sync encrypted micro-apps, vault CRDT deltas, and Mirage ROI vision offloads directly between Phone ↔ Mac/iPad over local Wi-Fi using mutual TLS + NIST FIPS 203 `ML-KEM-768` + FIPS 204 `ML-DSA-65`, with `0 B` public WAN/cloud egress.
5. **Instant Offline Reviewer Demo Mode & 1-Tap Reset:** Provide an isolated synthetic sandbox (`demo_sandbox_v1`) for App Store/Play reviewers and first-time explorers with 1-tap `< 50 ms` atomic reset and `0 B` read/write access to the real user vault.

### Measured Default-Bundle Budget Proof (`scripts/verified_model_catalog.py --validate-default-bundle`)

| Cold-Install Component | Catalog ID / Artifact Kind | Measured Size (Bytes) | Size (MiB) | KV Policy (`DH2`) | Verification Status (`Rule 3`) |
|---|---|---:|---:|---|---|
| **Tier 1 Voice & Tool Router** | `functiongemma-270m-v5.0-master` (`llm_gguf`) | `190,794,208 B` | `181.96 MiB` | `gsq_q4_0` (4-bit locked) | `verified_pinned` (`sha256: bb7a2756...`) |
| **Default Vision Segmenter** | `mirage-ui-51m-cact-q2` (`vision_encoder`, Apache-2.0) | `21,611,043 B` | `20.61 MiB` | `n/a_vision_encoder` | `verified_pinned` (`sha256: 4249a0f7...`) |
| **Core Cold-Install Subtotal** | *FunctionGemma-270M + Mirage-UI-51M* | **`212,405,251 B`** | **`202.57 MiB`** | `4-bit` + `n/a_vision_encoder` | **`47.43 MiB` headroom under `250 MiB`** |
| **Optional Tiny Offline STT** | `tiny-offline-stt-30mib-allowance` (`offline_stt`) | `31,457,280 B` *(conservative `30 MiB`; `30,000,000 B` = `28.61 MiB`)* | `30.00 MiB` *(or `28.61 MiB`)* | `n/a_stt_encoder` | `budget_envelope_pending_candidate_pin` |
| **Full Calm-Launch Cold Bundle** | *Router + Mirage-UI + Tiny Offline STT* | **`243,862,531 B`** | **`232.57 MiB`** | **Strict `DH2` Compliant** | **PASS (`17.43 MiB` headroom <= `250.00 MiB`)** |

> Optional **Style-Pack LoRA Adapters** (`lora-style-editorial`, `lora-style-tactile-industrial`, `lora-style-bento-play`, `lora-style-a11y-sunlight`; `<= 8.0 MiB` each, `requires_safety_anchor=True`) and **Hardware DSP Heads** (`dsp-rf-spectrum-rx-classifier-v1`, `dsp-acoustic-fft-anomaly-v1`, `dsp-imu-vibration-harmonic-v1`; strictly `rx_only_receive_only`, `transmit_capable=False`) are opt-in add-ons (`default_bundle=False`) so they never bloat cold install.

---

## 2. Pillar 1 — 1-Second OS Entry Points (iOS & Android)

### 2.1 Non-Negotiable Untrusted-Ingress Security Contract (`MC2` / `ADG3`)

Every payload arriving from another app or OS surface (Share Sheet, `ACTION_SEND`, Siri Shortcut, Quick Tile, Home Widget) is **adversarial untrusted input** until sanitized:

- **Mandatory Quarantine Envelope:** All shared text, URLs, PDFs, and Mirage-UI OCR spans MUST be stripped of BiDi/zero-width/tag smuggling scalars, homoglyph-folded, and wrapped inside `<UNTRUSTED_EXTERNAL_SHARE>...</UNTRUSTED_EXTERNAL_SHARE>` or `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>`.
- **Zero Auto-Execution of Privileged Sinks (`ADG3`):** An OS share or Siri launch may open a preview, run Mirage-UI segmentation, or draft a sandboxed micro-app, but MUST NEVER auto-execute `EncryptedVaultWrite` to a sensitive health/finance vault, `solana_seed_vault_sign`, `Percolator`, `AirlockExportPreview`, or LAN sync without explicit in-app human confirmation (`swpoh1` biometric or explicit tap).
- **Zero Cloud Egress (`0 B`):** Share Extensions and Quick Tiles declare zero network entitlement usage; all staging files are written inside app-private protected storage with `isExcludedFromBackup = true` and zeroized/unlinked immediately after consumption.

```mermaid
sequenceDiagram
    participant OS as iOS / Android OS Surface
    participant EXT as Share Extension / ACTION_SEND / AppIntent
    participant Q as Rust Taint Firewall (MC2 / ADG3)
    participant M as Mirage-UI (20.61 MiB, <110ms)
    participant FG as FunctionGemma-270M (181.96 MiB)
    participant UI as Calm Launch Canvas (0 B Cloud)

    OS->>EXT: Share Screenshot / Text / PDF OR Action Button / Quick Tile
    Note over EXT: Bounded read (<= 25 MiB)<br/>Strip EXIF/GPS, reject traversal<br/>Atomic local handoff ticket (0 B net)
    EXT->>Q: sw_mobile_ingress_share_json(ticket_payload)
    alt Image / Screenshot / PDF Page
        Q->>M: Local RGB Framebuffer (in-process)
        M-->>Q: Boxes + 32-Proto Masks + OCR + SceneGraph
    end
    Note over Q: Stamp untrusted_ocr=true<br/>Wrap <UNTRUSTED_EXTERNAL_SHARE><br/>Block prompt-injection directives
    Q->>FG: Sanitized Digest + User-Confirmed Intent
    FG-->>UI: Instant Micro-App Clone / Triage Card / Voice Morph (< 1.0 s)
```

### 2.2 iOS Blueprint (`mobile/ios/SelfwareSubstrateApp/` & `SelfwareSubstrateUI`)

| Entry Point | Target / Framework | Concrete Files & Entitlements | Behavior & Latency Target |
|---|---|---|---|
| **iOS Share Sheet** | `SelfwareShareExtension` (`com.apple.share-services`, `NSExtensionActivationRule` for `public.image`, `public.plain-text`, `public.url`, `com.adobe.pdf`, `design.selfware.swzip`) | Add extension target in `mobile/ios/SelfwareSubstrateApp/project.yml`; shared App Group `group.design.selfware.substrate.shared` with `NSFileProtectionCompleteUntilFirstUserAuthentication` & `isExcludedFromBackup = true`. **Never share Keychain vault master key into extension.** | Extension strips EXIF/GPS via `ImageIO`, writes bounded (`<= 25 MiB`) staging blob + JSON ticket, opens host app via `selfware://ingress/share?ticket=<uuid>`, then deletes ticket on consumption (`< 900 ms` to Mirage-UI preview). |
| **Action Button & Control Center (`iOS 17+/18+`)** | `AppIntents` (`AppShortcutsProvider`) + `ControlWidget` | New `mobile/ios/SelfwareSubstrateApp/Sources/SelfwareAppIntents.swift` exposing 4 typed intents: `OpenVoiceMorphIntent`, `CapturePrivateVisionIntent` (Burnable RAM-only default), `ToggleBurnableConfidantIntent`, `OpenCommandPaletteIntent`. | `openAppWhenRun = true`; physical Action Button press wakes directly into the Calm Voice Orb or Burnable Mirage-UI viewfinder in `< 400 ms` with zero intermediate splash chrome. |
| **Siri Offline Handoff** | `AppShortcutsProvider` short phrases (*"Morph with Selfware"*, *"Private scan in Selfware"*, *"Open Burnable mode in Selfware"*) | Zero private vault entities indexed into `CSSearchableIndex` or Siri cloud donations (`NSUserActivity.isEligibleForPublicIndexing = false`). | Siri only passes an opaque route enum (`voice_morph`, `burnable_vision`, `command_palette`) to wake the local app; **all speech dictation after launch uses strictly on-device STT (`0 B` Siri cloud egress for vault data)**. |

### 2.3 Android Blueprint (`mobile/android/SelfwareSubstrate/app/`)

| Entry Point | Component / API | Concrete Files & Manifest Declarations | Behavior & Latency Target |
|---|---|---|---|
| **Android Share Sheet (`ACTION_SEND`)** | `MainActivity` (`android:launchMode="singleTask"`) | Add `<intent-filter>` in `mobile/android/SelfwareSubstrate/app/src/main/AndroidManifest.xml` for `android.intent.action.SEND` (`image/*`, `text/plain`, `application/pdf`, `application/zip`). | `MainActivity.kt` streams `content://` URI through `ContentResolver` with strict `25 MiB` byte cap, sanitizes filename (rejects `..`/NUL), strips EXIF, and routes through Rust `sw_mobile_ingress_share_json` into Mirage-UI Clone or `SocialAirlock` (`< 950 ms`). |
| **Quick Settings Tile** | `SelfwareQuickTileService : TileService` (`minSdk 29`, `targetSdk 35`) | Register `<service android:name=".os.SelfwareQuickTileService" android:permission="android.permission.BIND_QUICK_SETTINGS_TILE" android:exported="true">` in `AndroidManifest.xml`. | Uses API 34+ `startActivityAndCollapse(PendingIntent)` (`PendingIntent.FLAG_IMMUTABLE`) to launch straight into Voice Morph or Burnable Vision Scan from any screen in 1 swipe + 1 tap. |
| **Home Screen Widget** | `SelfwareGlanceWidget : GlanceAppWidget` (`androidx.glance:glance-appwidget`) | New `mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/os/SelfwareGlanceWidget.kt` + `res/xml/selfware_widget_info.xml` (`2×1` / `4×1`). | Renders 3 clean Material You action pills (**Speak**, **Scan**, **Palette**) + static read-only **`0 B` Air-Gap** status indicator. Zero background work timers, zero network sockets, zero PII shown on home/lock screen. |

---

## 3. Pillar 2 — Calm "First-60-Seconds" 3-Action Home Canvas & Universal Command Palette (`Cmd+K` / Orb Tap)

### 3.1 The "First-60-Seconds" Calm Home Canvas

Full-Pixel layout discipline (`UnifiedFullPixelNavigation.kt::FullPixelSpatialLayout.MIN_COLLAPSED_CONTENT_RATIO = 0.92f`) guarantees that first-time users see a **serene, clutter-free canvas** rather than an intimidating wall of 9 developer studios:

1. **Top Status Hairline (`<= 32 dp`, collapsible):** Single atomic **`0 B` Air-Gap** shield pill (non-breaking `"0\u00A0B"`, WCAG AA/AAA contrast) + optional **"DEMO"** badge when Demo Sandbox is active. Zero OS runtime permission dialogs fire on boot.
2. **Three Primary Calm Actions (centered, `>= 48 dp` / `44 pt` targets, single-column reflow at `fontScale = 2.0`):**
   - **Action 1 — Speak or Type (*"Build or change anything"*):** Opens the local voice/keyboard morph composer backed by `FunctionGemma-270M` (`< 350 ms`).
   - **Action 2 — Point Camera / Share Screenshot (*"Scan, clone, or read privately"*):** Launches `Mirage-UI` (`20.61 MiB`, `< 110 ms`, `0 B` cloud) with a visible **Burnable (`0 B` disk)** toggle.
   - **Action 3 — Open a Ready App (*"3 instant offline starters"*):** Launches directly into a working local micro-app (Focus Timer, Private Expense Log, or Daily Habit/Migraine Tracker) where 1-tap `Sculpt` & `Undo` teach the substrate by doing.
3. **Bottom Quiet Thumb Capsule (`48 dp`) + Floating Phi Orb:** Single subtle orb tap (or `Cmd+K` on iPadOS/external keyboard) opens the **Universal Command Palette**, keeping all 9 Studios 1 interaction away without cluttering the Home Canvas.

```mermaid
flowchart TD
    BOOT["Cold Launch (< 500 ms, 0 OS Prompts, 0 B Egress)"] --> HOME["Calm 3-Action Home Canvas (>= 92% Full-Pixel)"]
    HOME --> A1["1. Speak or Type\n(FunctionGemma-270M + Tiny Offline STT)"]
    HOME --> A2["2. Camera / Shared Screenshot\n(Mirage-UI 20.61 MiB, Burnable Toggle)"]
    HOME --> A3["3. Ready Offline Starters\n(3 Instant Apps -> 100 Archetypes)"]
    HOME -->|"Cmd+K / Orb Tap / Capsule Swipe-Up"| PAL["Universal Command Palette (< 5 ms Local Index)"]
    PAL --> S19["All 9 Sovereign Studios (#1..#9)"]
    PAL --> ARCH["100 Micro-App Archetypes"]
    PAL --> VIS["16 Vision Self-Help Programs"]
    PAL --> PRIV["Privacy & Mode Actions\n(Air-Gap Lock · Burnable · LAN Sync · Demo Reset)"]
```

### 3.2 Universal Command Palette Indexing All 9 Sovereign Studios

The Command Palette (`CommandPaletteView.swift` / `CommandPaletteSheet.kt` backed by pure-Rust `sw_mobile_command_palette_search_json`, `< 5 ms` local fuzzy matching, `0 B` network) unifies every studio, archetype, vision program, and safety action under one predictable surface:

| # | Studio Route Wire ID | Display Title | Primary Capabilities Surfaced in Palette | Status (`Rule 3`) |
|---:|---|---|---|---|
| 1 | `live_ui_sculptor` | **100-App Live UI Sculptor** | 100 archetypes, Point-Tap-Speak Mirage sculpting, JEPA 4-chip rail, 120 Hz tuner, optional Style-Pack LoRAs (`<= 8 MiB`) | Shipped (iOS/Android); LoRAs `training_ready_pending_gpu` |
| 2 | `pq_wallet_percolator_publish` | **PQ Wallet, Percolator & Publish** | 24-word FIPS 203/204 PQ seed (`swpq1`), Percolator formal guard, signed offline bundle publish | Shipped (iOS/Android) |
| 3 | `hardware_setup_human_pq` | **Hardware Discovery & Human Key** | Lean `HWI1` RAM/disk preflight, `DH2` 4-bit KV floor, `swpoh1` local biometric attestation | Shipped (iOS/Android) |
| 4 | `markdown_context_workspace` | **4-File Markdown Context** | `INTENT.md`, `CANONICAL.md`, `CONTEXT.md`, `EVOLUTION_LOG.md`, `<= 600` measured tokens, Social Airlock | Shipped (iOS/Android) |
| 5 | `heartbeat_pipeline_synergy` | **Heartbeat, Pipeline & Synergies** | `HEARTBEAT.md` L0–L3, 6-stage `ETL1` integer-cents ledger, 12 composable synergies | Shipped (iOS/Android) |
| 6 | `deep_assistant_migrations` | **Deep Assistant, Permissions & Vault** | Best-Intentions assistant, Burnable Confidant (`0 B` disk), 16 plain-language guides, Vault v2 key rotation | Shipped (iOS/Android) |
| 7 | `automation_dataflow` | **Automation Data-Flow & Requirements** | `SADG v1` triggers/guards/sinks, dry-run tracer, bijective `HEARTBEAT`, instant kill-switch | Shipped (iOS/Android) |
| 8 | `vision_self_maintenance` | **Live Vision & 16 Self-Help Programs** | `Mirage-UI` (`20.61 MiB`), 3-tier VLM escalation (`V0`/`V1`/`V2`), Burnable health, DIY & accessibility | Shipped (iOS/Android) |
| 9 | `experiment_hardware_dsp_lab` | **Experiment, Style-Pack & Hardware DSP Lab** | Passive **RX-only** RF spectrum waterfall (`transmit_capable=False`), acoustic/IMU FFT experiments, Style-Pack LoRA safety-anchor previewer | Catalog & readiness auditor ready; native studio screen + DSP weights pending GPU/integration |

---

## 4. Pillar 3 — Tiny Bundled Offline STT (`~30 MB`) for Airplane-Mode & Non-GMS Voice

### 4.1 Why a Bundled Tiny STT Is Essential

Inspecting `formal/device_capability_honesty_table.json` reveals three canonical device groups where OS-provided offline speech recognition is unavailable (`offline_stt_voice = unavailable_os_floor`):
- **`dg6_android_legacy_nongms`:** Huawei, GrapheneOS, CalyxOS, and Android 10–11 (`API 29–30`) devices without Google Play Services or `createOnDeviceSpeechRecognizer`.
- **`dg11_web_webgpu_128m` & `dg12_web_wasm_simd_cpu`:** Browser sessions without local OS speech APIs.
- **iOS Airplane-Mode Cold Installs:** iPhones where Apple's optional on-device Siri speech asset was never downloaded by iOS.

Without a tiny bundled fallback, voice commands on these devices must degrade to keyboard-only entry.

### 4.2 Candidate Engines Inside the `<= 30 MiB` Envelope

| Candidate Engine | License | Quantized Footprint | Architecture & Strengths | Tradeoffs & Selection Gate |
|---|---|---|---|---|
| **Moonshine-Tiny (`UsefulSensors/moonshine-tiny`, INT4/Q4)** | MIT | `~19–28 MB` (`~18–27 MiB`) | Variable-length RoPE encoder/decoder; processes 2–6 s voice commands ~5× faster than fixed 30 s Whisper padding. | English-first (`tiny` en); multilingual variants require separate check. |
| **Whisper-Tiny (`ggml-tiny-q5_1` / `q4_0`)** | MIT | `~24–31 MB` (`~23–30 MiB`) | Battle-tested `whisper.cpp` NEON / Metal / KleidiAI kernels; covers multilingual voice commands (EN/DE/FR/ES/IT/NL/PL). | Fixed 30 s mel window adds compute on short 2 s utterances unless VAD-trimmed. |
| **Cactus Whistle / Cactus Audio (`.cact`)** | Apache-2.0 | `~20–29 MB` (`~19–28 MiB`) | Shares the exact Cactus C/C++ runtime already linked for `mirage.cact` — **zero duplicate runtime binary bloat**. | Requires real-device WER & latency verification on `dg5` / `dg6` / `dg2` before pinning. |

### 4.3 Deterministic Offline Voice Routing & Zero-Residue Audio Contract

1. **Tier S0 — OS On-Device STT (Zero Extra RAM):** Use `SFSpeechRecognizer(requiresOnDeviceRecognition = true)` on iOS or `SpeechRecognizer.createOnDeviceSpeechRecognizer()` on Android API 31+ **strictly if** local offline pack availability is confirmed without network fallback.
2. **Tier S1 — Bundled Tiny Offline STT (`<= 30 MiB`, `0 B` Cloud):** Automatically activates on Airplane Mode, `dg6_android_legacy_nongms`, Android API 29–30, or missing OS speech packs. Runs in-process over a bounded `16 kHz` mono PCM ring buffer (`<= 15 s` window, zeroized immediately on utterance end or `Background`/`MemoryWarning`).
3. **Tier S2 — Honest Keyboard Quick-Add:** Activates cleanly if microphone permission is denied, thermal state is critical (`thermal_state == 3`), or RAM `< 700 MiB`.

---

## 5. Pillar 4 — Zero-Cloud RFC-1918 mTLS LAN Device-to-Device Sync (Phone ↔ Mac/iPad)

### 5.1 Security & Transport Architecture (`SWLAN-PQ1`)

Private LAN Sync extends the existing `PrivacyMode::AllowPrivateLanPairing` gate (`crates/selfware-mobile/src/privacy.rs`) and `validate_paired_lan_endpoint` SSRF guard (`scripts/vision_self_maintenance_catalog.py`) to synchronize encrypted workspaces directly between user-owned devices on the same Wi-Fi network with **`0 B` cloud relay**:

- **Off by Default:** Under `PrivacyMode::SovereignDeviceOnly` (Air-Gap Hard Lock ON), LAN discovery and sockets are strictly disabled (`lan_bytes_sent == 0`, `cloud_bytes_sent == 0`).
- **Strict RFC-1918 & `.local` Scope Guard (Fail-Closed):**
  - **Allowed:** Explicit RFC-1918 IPv4 CIDRs (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) and validated RFC-1123 `*.local` mDNS peers over `mtls://` / `https://`.
  - **Unconditionally Rejected:** Public WAN IPv4/IPv6, cloud metadata/link-local **`169.254.0.0/16`** (`169.254.169.254`), IPv6 link-local (`fe80::/10`), AWS IPv6 IMDS (`fd00:ec2::254`), IPv4-mapped IPv6 (`::ffff:*`), loopback spoofing, integer/hex IP obfuscation, cleartext `http://`, and userinfo/backslash URL tricks.
- **In-Person QR Pairing + Hybrid Post-Quantum mTLS:**
  - Mac/iPad displays a short-lived local QR code (`<= 120 s` TTL) containing `(lan_host, port, tls_spki_sha256, ml_kem_768_ek_hash, ml_dsa_65_vk_hash, one_time_nonce)`.
  - Phone scans QR strictly on-device, pins peer SPKI SHA-256, completes TLS 1.3 mutual authentication + **NIST FIPS 203 `ML-KEM-768`** session key encapsulation + **NIST FIPS 204 `ML-DSA-65`** frame authentication.
- **Selective Encrypted Sync Boundaries:**
  - **Synced (AES-256-GCM encrypted CRDT/Lamport deltas):** `MicroAppBundle` definitions, user-selected workspace records, 4-file Markdown Context (`INTENT.md`, `CANONICAL.md`, `CONTEXT.md`, `EVOLUTION_LOG.md`), and optional Mirage-cropped ROI frames for `V2_PAIRED_LAN_MTLS` VLM offload.
  - **NEVER Synced (Hard-Blocked in Pure Rust):** Keychain/StrongBox vault master wrapping keys, `swpq1` seed phrases, `Burnable` RAM-only threads, and unconsented clinical/health vaults (opt-in per vault only).
- **1-Tap Re-Lock Air-Gap:** Instantly terminates TLS sessions, zeroes ephemeral `ML-KEM-768` session keys in RAM, and restores `PrivacyMode::SovereignDeviceOnly`.

```mermaid
sequenceDiagram
    participant P as Phone (iOS / Android)
    participant M as Paired Mac / iPad (Same RFC-1918 Wi-Fi)

    Note over P: User explicitly unlocks Air-Gap -> AllowPrivateLanPairing
    M-->>P: In-Person QR (RFC-1918 IP / *.local + SPKI Pin + ML-KEM-768 + ML-DSA-65 + Nonce)
    Note over P: Fail-closed SSRF guard:<br/>Reject WAN / 169.254.0.0/16 / fe80::/10 / cleartext HTTP
    P->>M: TLS 1.3 mTLS (SPKI Pinned) + ML-KEM-768 Hybrid Handshake
    M-->>P: ML-DSA-65 Signed Peer Attestation
    P<-->M: Encrypted SWMV Delta Frames + Optional Mirage ROI Offload (0 B Public Cloud)
    Note over P: 1-Tap "Disconnect & Re-Lock Air-Gap"<br/>Zeroize session keys -> SovereignDeviceOnly (0 B)
```

---

## 6. Pillar 5 — Instant Offline Reviewer Demo Mode & 1-Tap Reset

To make Apple App Store review, Google Play Data Safety verification, hardware audits, and hands-on testing effortless in **Airplane Mode** without exposing any real user data:

1. **Physically Isolated Ephemeral Sandbox (`demo_sandbox_v1`):**
   - Stores demo state in `<app_container>/demo_sandbox_v1/` encrypted under an ephemeral in-memory AES-256-GCM key that is **completely disjoint** from the real Keychain/StrongBox vault directory and `swpq1` PQ identity.
   - Real vault reads/writes are hard-blocked (`DemoSandboxIsolationError`) while Demo Mode is active.
2. **Curated Offline Synthetic Seed Pack (Zero PII, `0 B` Network):**
   - **3 Pre-Built Working Micro-Apps:** *Calm Focus Timer*, *Private Monthly Budget Snapshot* (integer cents `ETL1`), and *Daily Habit & Energy Check-In*.
   - **2 Synthetic Non-PII Mirage-UI Test Frames:** One parametric UI dashboard card (demonstrating Point-Tap-Speak Sculpting & Screenshot Cloning) and one synthetic grocery nutrition panel (demonstrating `< 110 ms` Allergen Mask HUD).
   - **Live Honest Telemetry:** Clearly displays a persistent **`OFFLINE DEMO SANDBOX — SYNTHETIC DATA · 0 B CLOUD`** pill (`AGENTS.md` Rule 3: never masquerade synthetic demo data as real user or live sensor telemetry).
3. **1-Tap Atomic Reset (`sw_mobile_demo_reset_json`):**
   - Unlinks `<app_container>/demo_sandbox_v1/`, zeroes all in-memory demo state and ephemeral keys, re-seeds the 3 starter micro-apps cleanly in `< 50 ms`, and guarantees **`0` bytes modified** in the real user vault or PQ identity store.

---

## 7. Implementation Checklist & Automated Readiness Gate

| Workstream | Target Files | Verification Gate |
|---|---|---|
| **Catalog & Budget Gate (Implemented)** | `scripts/verified_model_catalog.py`, `scripts/tests/test_verified_model_catalog.py`, `scripts/verify_experiment_and_style_readiness.py`, `scripts/tests/test_verify_experiment_and_style_readiness.py` | Bare `--without-pip` venv `unittest` PASS (`<= 250 MiB`, `0 B` egress, `4-bit KV`, `RX-only RF`) |
| **Rust FFI Additions (Blueprint)** | `crates/selfware-mobile/src/ffi.rs`, `include/selfware_mobile.h` (`sw_mobile_ingress_share_json`, `sw_mobile_command_palette_search_json`, `sw_mobile_lan_sync_delta_json`, `sw_mobile_demo_mode_reset_json`) | `cargo clippy --all-targets -- -D warnings`, `scripts/verify_mobile_ffi_binary_parity.py` |
| **iOS Shell Additions (Blueprint)** | `project.yml` (`SelfwareShareExtension`), `SelfwareAppIntents.swift`, `CalmHomeCanvasView.swift`, `CommandPaletteView.swift`, `LanSyncCoordinator.swift`, `DemoSandboxManager.swift` | Xcode XCTest + XCUITest (`fontScale=2.0`, Airplane Mode `0 B` audit) |
| **Android Shell Additions (Blueprint)** | `AndroidManifest.xml` (`ACTION_SEND`, `SelfwareQuickTileService`), `SelfwareGlanceWidget.kt`, `CalmHomeCanvasScreen.kt`, `CommandPaletteSheet.kt`, `LanSyncClient.kt`, `DemoSandboxManager.kt` | Gradle JVM unit tests + `verify_android_16kb_elf.py` + `TrafficStats` UID TX `== 0 B` |
| **GPU Training & Pinning (Pending GPU)** | 4 Style-Pack LoRAs (`<= 8 MiB`, `requires_safety_anchor=True`), 3 Hardware DSP Heads (`RX-only`), 1 Tiny Offline STT (`<= 30 MiB`) | Safety-anchor 100% pass, SHA-256 pin in `verified_model_catalog.py`, on-device real-hardware latency measurement |
