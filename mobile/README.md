# Selfware Mobile Substrate v0.9.27 (iOS 17.0+ & Android 12+ / API 31+)

**Selfware Substrate (`v0.9.27`)** is a strictly local-first, voice-guided mobile substrate (`crates/selfware-mobile` `"0.9.27"`) that lets you create, iterate, and use personal micro-apps and Wave 1–11 Sovereign Studios entirely on your own phone or iPad — with **zero cloud inference**, **zero cloud speech recognition**, **AES-256-GCM hardware-key encrypted storage**, **one-tap atomic version rollback**, and an optional **Sovereign `DeviceMeshHub` Control Plane** over loopback / private LAN.

---

## Quick-Start Testing & Sideloading

Try the full 27-widget Voice Morph loop immediately on Apple Silicon, in your terminal, on any ARM64 Android phone, or on an iPhone via Xcode / TestFlight:

### 1. Live macOS SwiftUI Preview App (Apple Silicon Metal)

Runs the real SwiftUI 27-widget Voice Morph Canvas linked directly against `libselfware_mobile.a` — executing on-device **FunctionGemma 270M + LFM3-1.7B GSQ-RCO** on Apple Metal with zero Xcode project setup:

```bash
./mobile/ios/run_macos_preview.sh
```

- Uses `SELFWARE_MODELS_DIR` (defaults to `~/Library/Application Support/selfware/boot`) for SHA-256 verified GGUF weights and `SELFWARE_VAULT_DIR` (defaults to `~/Library/Application Support/SelfwareSubstrate/vault`) for the AES-256-GCM encrypted vault.
- Pass `--build-only` to verify compilation and linking without launching the GUI, or `--release` for an optimized SwiftUI build.

### 2. Interactive Terminal Voice-Morph REPL (macOS / Linux)

Test live voice routing, streaming LFM3 micro-app synthesis, reactive `sw_mobile_dispatch_action` state updates, atomic rollback, and the Sovereign Privacy Ledger interactively in your terminal:

```bash
cargo run --release -p selfware-mobile --example voice_morph_harness -- --interactive
```

*(Omit `-- --interactive` to run the automated 3-turn end-to-end verification session.)*

### 3. 1-Command Android APK Sideload (ARM64 Android 12+ / API 31+)

Every CI run of `.github/workflows/mobile-ci.yml` verifies exact `150`-symbol C99 ABI / `115` JNI exports parity, compiles both `libselfware_mobile.so` and `libselfware_mobile_jni.so`, runs JVM unit tests (`:app:testDebugUnitTest`) and connected ARM64 instrumentation (`:app:connectedDebugAndroidTest`), and publishes SHA-256 artifact-bound APKs (`android-arm64-v8a-apk`):

```bash
# Download the latest sideloadable arm64-v8a debug APK from GitHub Actions
RUN_ID=$(gh run list --workflow mobile-ci.yml --status success --limit 1 --json databaseId --jq '.[0].databaseId')
gh run download "$RUN_ID" -n android-arm64-v8a-apk

# Sideload directly onto a USB-connected Android 12+ (arm64-v8a) phone
adb install -r selfware-substrate-arm64-debug.apk
```

Optional — sideload offline GGUF weights over USB while keeping **Air-Gap Hard Lock** turned ON (then tap **Scan & Load Local GGUF Weights** in the **Models** tab):

```bash
adb push functiongemma-270m-it-UD-Q6_K_XL.gguf /data/local/tmp/
adb push LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf /data/local/tmp/
adb shell 'run-as design.selfware.substrate mkdir -p no_backup/models && \
  run-as design.selfware.substrate cp /data/local/tmp/functiongemma-270m-it-UD-Q6_K_XL.gguf no_backup/models/ && \
  run-as design.selfware.substrate cp /data/local/tmp/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf no_backup/models/ && \
  rm -f /data/local/tmp/functiongemma-270m-it-UD-Q6_K_XL.gguf /data/local/tmp/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf'
```

### 4. 1-Click iPhone Xcode / TestFlight Build (iOS 17.0+)

`mobile/ios/SelfwareSubstrateApp/project.yml` (`MARKETING_VERSION = "0.9.27"`, `IPHONEOS_DEPLOYMENT_TARGET = "17.0"`) generates a ready-to-sign Xcode project linking `SelfwareCore.xcframework` and the `SelfwareSubstrate` Swift package:

```bash
# Option A: Download pre-built SelfwareCore.xcframework + SelfwareSubstrate.xcodeproj from CI
RUN_ID=$(gh run list --workflow mobile-ci.yml --status success --limit 1 --json databaseId --jq '.[0].databaseId')
gh run download "$RUN_ID" -n SelfwareCore-xcframework -D /tmp/selfware-ios
mkdir -p mobile/ios/SelfwareSubstrateApp/Frameworks
cp -R /tmp/selfware-ios/build/SelfwareCore.xcframework mobile/ios/SelfwareSubstrateApp/Frameworks/

# Option B: Generate locally after building build/SelfwareCore.xcframework (Section 2.1)
brew list xcodegen >/dev/null 2>&1 || brew install xcodegen
xcodegen generate \
  --spec mobile/ios/SelfwareSubstrateApp/project.yml \
  --project mobile/ios/SelfwareSubstrateApp

# Open in Xcode -> pick your Apple Team under Signing & Capabilities -> ⌘R (iPhone) or Product > Archive (TestFlight)
open mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj
```

---

## 1. Architecture of the Self-Building Voice-Guided Substrate

```
┌────────────────────────────────────────────────────────────────────────────┐
│ Native UI Shell (120 Hz SwiftUI on iOS 17+ / Jetpack Compose on Android 12+)│
│  • Hero Voice Morph Canvas ("Speak to become any app") + Voice Morph Orb   │
│  • 100% On-Device Speech (Apple Speech requiresOnDeviceRecognition=true /  │
│    Android API 31+ createOnDeviceSpeechRecognizer) — fails CLOSED if absent│
│  • Native 27-Widget Declarative Renderer (15 base + 12 interactive:         │
│    TabGroup, Slider, ProgressBar, BarChart, Checklist, NumberInput,        │
│    SegmentedControl, DatePicker, SearchBar, SuggestionChips, KanbanBoard,  │
│    FlashcardDeck) + dynamic accent_hex morphing — ZERO WebView, ZERO JIT   │
│  • Live Privacy Ledger (Cloud Bytes Sent: 0 B + OS TrafficStats check)     │
│  • OS Lifecycle Hooks (ScenePhase / MemoryWarning / Thermal / onTrimMemory)│
└───────────────────────────┬────────────────────────────────────────────────┘
                            │  Stable C99 ABI (150 exports in selfware_mobile.h) / JNI (115 exports)
                            ▼
┌────────────────────────────────────────────────────────────────────────────┐
│ Rust Core (`crates/selfware-mobile`, release `v0.9.27`)                    │
│  • Voice Intent Router: FunctionGemma 270M (`UD-Q6_K_XL`, 18L 5:1 SWA)     │
│  • Micro-App Builder:   LFM3-1.7B GSQ-RCO (`IQ4_XS_RCO`, 24L Hybrid)       │
│  • Live Voice Morph Loop (`sw_mobile_load_models`, `sw_mobile_voice_command`│
│    -> streaming token morph -> `sw_mobile_dispatch_action` RenderedAppState)│
│  • Non-ABA Monotonic Opaque FFI Handles + Per-Op `op_id` Cancel (`MS1`/`P0#4`)│
│  • FD-Bound `O_NOFOLLOW` SHA-256 Model Verify-and-Load (`MS6`)             │
│  • 4-bit `RotatedQ4_0` GPU KV Cache (normalized Sylvester FWHT, 18B/32-el) │
│  • AES-256-GCM Vault + OS `flock` (`LOCK_SH`/`LOCK_EX`) & CAS Fencing (`MS7`)│
│  • Atomic Versioned Snapshots (`sw_mobile_rollback_micro_app`)             │
│  • `AirGapNetworkController` Quiescence + LAN Ed25519 & Attested P-256 (`MS2-4`)│
└────────────────────────────────────────────────────────────────────────────┘
```

### C99 & JNI ABI Surface (`150` C99 Exports / `115` JNI Exports)

Both native shells bind to the unified **`150`-symbol C99 ABI (`sw_mobile_*`)** declared in [`crates/selfware-mobile/include/selfware_mobile.h`](../crates/selfware-mobile/include/selfware_mobile.h) (mirrored byte-for-byte in [`c_selfware_mobile.h`](ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h) and exported 1:1 by `crates/selfware-mobile/src/ffi.rs`), mapped onto **`115` `JNIEXPORT` bridge functions (`Java_design_selfware_substrate_bridge_SelfwareCoreJni_*` — `115` JNI exports)** in [`selfware_jni.c`](android/SelfwareSubstrate/app/src/main/cpp/selfware_jni.c) / [`SelfwareCoreJni.kt`](android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/bridge/SelfwareCoreJni.kt). This unified surface combines all Wave 1–11 Sovereign Studios, LAN CRDT Mesh, 16-Component App Forge, PQ Sovereign Wallet, and Hardware Peripheral Lab APIs with the `DeviceMeshHub` Control Plane, `AirGapNetworkController` ledger, Outbound Share Airlock, bounded FunctionGemma policy gate, and Solana Seeker preflight entrypoints summarized below:

| # | C99 Export (`sw_mobile_*`) | Android JNI Export (`SelfwareCoreJni.native*`) | Role |
|---:|---|---|---|
| 1 | `sw_mobile_init(vault_dir_utf8, device_key_32, device_key_len, privacy_mode)` | `nativeInit` | Initializes a non-reused monotonic opaque `SwMobileHandle*` token (eliminating ABA pointer-reuse hazards across `init`/`destroy`) with the sandbox vault directory, 32-byte Secure Enclave / StrongBox AES-256-GCM key (`SW_MOBILE_KEY_LEN = 32`), and `privacy_mode` (`0 = SovereignDeviceOnly`, `1 = AllowPrivateLanPairing`). |
| 2 | `sw_mobile_probe_device_json(handle)` | `nativeProbeDeviceJson` | Reports measured device RAM, recommended mobile model tier, 4-bit `RotatedQ4_0` KV context cap, compute backend, neural residency, and lifecycle posture as JSON. |
| 3 | `sw_mobile_load_models(handle, models_dir_utf8)` | `nativeLoadModels` | Discovers, SHA-256 verifies (rejecting symlinks/tampered files), and loads FunctionGemma 270M + LFM3-1.7B GSQ-RCO GGUF weights, returning `{ ok, models_dir, router_ready, builder_ready, backend, kv_precision, verified_models, memory_mode }`. |
| 4 | `sw_mobile_route_voice_intent(handle, transcript_utf8)` | `nativeRouteVoiceIntent` | Routes a local speech transcript via FunctionGemma 270M (`tool_choice = "required"`) into one of the 7 mobile tools and returns the routed command JSON. |
| 5 | `sw_mobile_voice_command(handle, transcript_utf8, active_app_id_utf8, on_token, user_data)` | `nativeVoiceCommand` | End-to-end on-device Voice Morph loop: routes `transcript_utf8`, streams LFM3-1.7B synthesis tokens via `SwMobileTokenCallback`, updates the encrypted vault, and reports `inference_mode` honestly as `"neural_live"` or `"offline_deterministic"`. |
| 6 | `sw_mobile_voice_command_v2(handle, transcript_utf8, active_app_id_utf8, on_token_v2, user_data)` | `nativeVoiceCommandV2` | Cancellable Voice Morph entrypoint returning a caller-visible `"op_id"` field bound to a per-operation shared `Arc<AtomicBool>` cancellation flag (`SwMobileTokenCallbackV2`: `1` = continue, `0` = cancel; preemptible via `sw_mobile_cancel_operation`). |
| 7 | `sw_mobile_dispatch_action(handle, app_id_utf8, action_payload_json_utf8)` | `nativeDispatchAction` | Executes declarative widget actions against encrypted `data.enc` and returns `{ ok, app_id, action_id, rendered_state, spoken_reply?, export_path? }`. |
| 8 | `sw_mobile_build_widget_action_json(request_json_utf8)` | `nativeBuildWidgetActionJson` | Constructs and validates canonical `ActionDispatchRequest` JSON envelopes in Rust so SwiftUI and Jetpack Compose share identical widget-action serialization. |
| 9 | `sw_mobile_build_or_edit_micro_app(handle, prompt_utf8, target_app_id_utf8, neural_bundle_json_utf8, on_token, user_data)` | `nativeBuildOrEditMicroApp` | Streams UTF-8 token chunks to synthesize or morph a validated declarative `MicroAppBundle` with automatic pre-mutation encrypted rollback snapshots. |
| 10 | `sw_mobile_build_or_edit_micro_app_v2(handle, prompt_utf8, target_app_id_utf8, neural_bundle_json_utf8, on_token_v2, user_data)` | `nativeBuildOrEditMicroAppV2` | Cancellable Micro-App synthesis/morph entrypoint returning a caller-visible `"op_id"` field bound to a per-operation shared `Arc<AtomicBool>` cancellation flag for deterministic `sw_mobile_cancel_operation(handle, op_id)` preemption. |
| 11 | `sw_mobile_cancel_operation(handle, operation_id)` | `nativeCancelOperation` | Atomically trips the per-operation shared cancellation flag for a specific caller-visible `"op_id"` (`operation_id > 0`), or cancels all active operations on `handle` when `operation_id == 0` during user abort, backgrounding, or Air-Gap lock quiescence. |
| 12 | `sw_mobile_list_micro_apps_json(handle)` | `nativeListMicroAppsJson` | Lists encrypted micro-app summaries stored inside the `SWMV` AES-256-GCM vault. |
| 13 | `sw_mobile_get_micro_app_json(handle, app_id_utf8)` | `nativeGetMicroAppJson` | Decrypts and returns a Micro-App bundle, `manifest.swl`, private `data.enc`, rollback versions, and live 27-widget `rendered_state`. |
| 14 | `sw_mobile_rollback_micro_app(handle, app_id_utf8, target_version)` | `nativeRollbackMicroApp` | Atomically reverts a micro-app to its previous snapshot (`target_version == 0`) or a specific immutable snapshot version (`target_version > 0`). |
| 15 | `sw_mobile_privacy_ledger_json(handle)` | `nativePrivacyLedgerJson` | Returns real-time egress & block counters (`cloud_bytes_sent`, `lan_bytes_sent`, `lan_bytes_received`, `egress_blocks`, plus separately labeled measured body vs estimated HTTP header TX byte accounting), `on_device_voice_only`, and SHA-256 verified weights. |
| 16 | `sw_mobile_record_network_outcome(handle, outcome_json_utf8)` | `nativeRecordNetworkOutcome` | Records native platform socket outcomes into the Rust Sovereign Privacy Ledger, keeping exact measured HTTP request/response body bytes distinct from explicitly labeled estimated HTTP header TX bytes (`AGENTS.md` Rules 3 & 4). |
| 17 | `sw_mobile_on_lifecycle_event(handle, event_code)` | `nativeOnLifecycleEvent` | Handles `0=Foreground`, `1=Background` (drains GPU & cancels background work), `2=MemoryWarning` (trims KV cache & unloads builder weights), and `3=ThermalChange`. |
| 18 | `sw_mobile_jepa_suggest_next_steps(handle, transcript_utf8, active_app_id_utf8, top_k)` | `nativeJepaSuggestNextSteps` | Sub-millisecond encoder-only JEPA next-step chip predictor and natural voice acknowledgment planner (`0` decode tokens). |
| 19 | `sw_mobile_airlock_sanitize_outbound_share(request_json_utf8)` | `nativeAirlockSanitizeOutboundShare` | Offline share-sheet sanitizer (`0 B` egress, 16 MiB cap) stripping EXIF/GPS, URL trackers, PII, and secret/PEM tokens. |
| 20 | `sw_mobile_seeker_tx_preflight(request_json_utf8)` | `nativeSeekerTxPreflight` | Offline Solana MWA 2.0 transaction preflight (`0 B` egress) blocking `SetAuthority`/`Assign` hijacks and excessive SPL `Approve` drainers before Seed Vault TEE signing. |
| 21 | `sw_mobile_mesh_parse_pairing_uri(uri_utf8, unix_ms)` | `nativeMeshParsePairingUri` | Parses `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...`, enforces loopback/RFC-1918/CGNAT LAN SSRF boundaries, verifies key fingerprint, and computes 6-digit `TOTP-SHA256`. |
| 22 | `sw_mobile_pair_lan_node(handle, pairing_request_json_utf8)` | `nativePairLanNode` | Constructs and signs a `POST /api/mesh/pair` handshake over RFC-1918 / Tailscale LAN using `HMAC-SHA256`, `TOTP-SHA256`, vaulted transport `Ed25519`, and hardware-attested NIST `P-256` biometric key binding (`DCAppAttestService` / Android KeyStore StrongBox/TEE). |
| 23 | `sw_mobile_sign_mesh_poll_headers(handle, poll_request_json_utf8)` | `nativeSignMeshPollHeaders` | Signs `GET /api/mesh/approvals` polling headers (`x-selfware-mesh-device`, `x-selfware-mesh-ts`, `x-selfware-mesh-sig`) with the paired device's vaulted `Ed25519` transport key. |
| 24 | `sw_mobile_decide_remote_approval(handle, decision_request_json_utf8)` | `nativeDecideRemoteApproval` | Signs a TOCTOU-bound `POST /api/mesh/approvals/:id/decide` envelope (`"deny"` or `"once"` only) over the server-issued `biometric_challenge_nonce` and hardware-attested biometric key signature. |
| 25 | `sw_mobile_destroy(handle)` | `nativeDestroy` | Removes the non-reused monotonic opaque `SwMobileHandle*` token from `LIVE_HANDLES` and zeroizes in-memory vault and mesh key material without ever recycling the handle ID. |
| 26 | `sw_mobile_free_string(ptr)` | *(internal to `selfware_jni.c`)* | Deterministic Rust heap string deallocator invoked directly by Swift `SelfwareCoreBridge` and C JNI `take_rust_json_to_jstring`. |

### Sovereign `DeviceMeshHub` Wire Contract (`/api/mesh/*`)

When `privacy_mode` is explicitly switched to `AllowPrivateLanPairing (1)`, mobile Control Plane clients communicate exclusively with a loopback (`127.0.0.1` / `adb reverse`) or private-LAN (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, Tailscale `100.64.0.0/10`, `.local`/`.lan`/`.ts.net`) desktop [`DeviceMeshHub`](../src/evolve/server/device_mesh.rs) (`cloud_bytes_sent` is strictly `0`) using **RFC-1918 / Tailscale LAN Ed25519 + Hardware-Attested P-256 Pairing (TLS SNI preserved, zero redirects on `/api/mesh/*`, validated `<=3`-hop HTTPS redirects on Hugging Face model downloads)**:

0. **Production Attestation & Trusted Root Onboarding (`P0 #1`)**:
   - Provision trusted platform attestation roots before production remote approval pairing via `selfware mobile` (`<project_root>/.selfware/mesh_trusted_roots.json`), pinning verified NIST P-256 hardware attestation roots and certificate serial revocation lists under workspace control.
   - **iOS (`DCAppAttestService`)**: `DeviceMeshHub` parses the CBOR attestation object, validates the `x5c` X.509 certificate chain up to a provisioned root in `.selfware/mesh_trusted_roots.json`, and verifies Apple App Attest nonce extension OID `1.2.840.113635.100.8.2` against the pairing challenge digest.
   - **Android (Android KeyStore StrongBox / TEE)**: `DeviceMeshHub` validates the X.509 certificate chain up to a provisioned root in `.selfware/mesh_trusted_roots.json`, inspects Key Attestation extension OID `1.3.6.1.4.1.11129.2.1.17` to require StrongBox or TEE hardware security levels (with challenge binding), and enforces certificate serial revocation checks.
   - **Fail-Closed on Simulator / Software Keys**: Any iOS Simulator token, software-keystore origin (`SecurityLevel::Software`), migrated/unverified chain, or revoked certificate serial fails closed — never promoting unattested keys to hardware-attested remote approval authority.

1. **Pair Handshake — `POST /api/mesh/pair`** (built by `sw_mobile_pair_lan_node`):
   - **Request JSON**:
     ```json
     {
       "device_id": "iphone-16-pro-local",
       "device_name": "iPhone 16 Pro",
       "platform": "ios",
       "device_public_key_hex": "<64-hex transport Ed25519 pubkey>",
       "totp_code": "482910",
       "timestamp_ms": 1765900000123,
       "hmac_hex": "<64-hex HMAC-SHA256(pairing_secret, pair_transcript)>",
       "device_signature_hex": "<128-hex transport Ed25519 sig>",
       "biometric_pubkey_hex": "<64-hex dedicated Secure Enclave / StrongBox Ed25519 pubkey>",
       "biometric_key_bind_sig_hex": "<128-hex transport Ed25519 binding sig>",
       "biometric_hardware_attestation": {
         "format": "apple_secure_enclave_app_attest_v1 | android_keystore_x509_chain_v1",
         "attestation_chain_b64": ["<DER/CBOR hardware attestation>"],
         "challenge_sha256": "<64-hex challenge digest>"
       }
     }
     ```
   - **Response JSON**:
     ```json
     {
       "status": "paired",
       "device_id": "iphone-16-pro-local",
       "device_fingerprint_hex": "<32-hex>",
       "desktop_public_key_hex": "<64-hex>",
       "desktop_fingerprint_hex": "<32-hex>",
       "desktop_signature_hex": "<128-hex>",
       "upstream_privacy_tier": "sovereign_loopback",
       "state_version": 1,
       "cloud_bytes_sent": 0
     }
     ```
   - Note: `biometric_pubkey_hex` **must** be distinct from `device_public_key_hex`. `DeviceMeshHub` records `biometric_hardware_attested = true` **only** when the Apple `DCAppAttestService` CBOR `x5c` chain (OID `1.2.840.113635.100.8.2`) or Android KeyStore X.509 chain (OID `1.3.6.1.4.1.11129.2.1.17` StrongBox/TEE + serial revocation check) verifies against `<project_root>/.selfware/mesh_trusted_roots.json`, failing closed on iOS Simulator or software keys (`AGENTS.md` Rule 3).

2. **Poll Pending Approvals — `GET /api/mesh/approvals`** (headers signed by `sw_mobile_sign_mesh_poll_headers`):
   - **Required Request Headers**:
     - `x-selfware-mesh-device: <paired_device_id>`
     - `x-selfware-mesh-ts: <unix_timestamp_ms>`
     - `x-selfware-mesh-sig: <128-hex Ed25519 signature over selfware-mesh-poll-approvals:v1:<device_id>:<ts_ms>>`
   - **Response JSON**:
     ```json
     {
       "approvals": [
         {
           "approval_id": "appr_9f4c2e10a8b7",
           "tool_name": "file_edit",
           "risk_label": "[writes workspace]",
           "summary": "Update crates/selfware-mobile/src/ffi.rs",
           "diff_or_preview": "@@ -12,4 +12,6 @@ ...",
           "payload_sha256": "<64-hex canonical O_NOFOLLOW target + args SHA-256>",
           "biometric_challenge_nonce": "<32-hex server-issued per-card challenge>",
           "created_at_ms": 1765900010000,
           "expires_at_ms": 1765900310000,
           "status": "pending",
           "resolution": null
         }
       ],
       "count": 1,
       "cloud_bytes_sent": 0
     }
     ```

3. **Decide Remote Approval — `POST /api/mesh/approvals/:id/decide`** (signed by `sw_mobile_decide_remote_approval`):
   - Strictly accepts `"deny"` or `"once"` (`"yolo"` / `"always"` is rejected HTTP `403 remote_yolo_forbidden`).
   - Requires the exact server-issued `biometric_challenge_nonce` from `PendingApprovalCard`, a live hardware-biometric prompt (`face_id`, `touch_id`, or `biometric_strong`), and a signature from the enrolled dedicated hardware-biometric key:
   - **Request JSON**:
     ```json
     {
       "device_id": "iphone-16-pro-local",
       "payload_sha256": "<64-hex staged payload SHA-256>",
       "decision": "once",
       "timestamp_ms": 1765900015400,
       "biometric_modality": "face_id",
       "signature_hex": "<128-hex transport Ed25519 sig>",
       "biometric_pubkey_hex": "<64-hex dedicated biometric Ed25519 pubkey>",
       "biometric_challenge_nonce": "<32-hex server-issued challenge from card>",
       "biometric_assertion_sig_hex": "<128-hex biometric Ed25519 sig over device_id:approval_id:nonce:payload_sha256:decision:ts:modality>",
       "biometric_hardware_attestation": {
         "hardware_backed": true,
         "modality": "face_id"
       }
     }
     ```
   - **Response JSON**:
     ```json
     {
       "status": "decided",
       "approval_id": "appr_9f4c2e10a8b7",
       "decision": "once",
       "permission_answer": "once",
       "payload_sha256": "<64-hex>",
       "toctou_verified": true,
       "biometric_key_signature_valid": true,
       "hardware_attestation_verified": false,
       "biometric_verified": false,
       "biometric_pubkey_hex": "<64-hex>",
       "biometric_challenge_nonce": "<32-hex>",
       "decided_by_device_id": "iphone-16-pro-local",
       "biometric_modality": "face_id",
       "cloud_bytes_sent": 0
     }
     ```
   - `toctou_verified` is `true` **only** when `DeviceMeshHub` re-reads the regular single-link workspace target via `O_NOFOLLOW` under the decision mutex and confirms its live SHA-256 still matches `payload_sha256`.

### `AirGapNetworkController` Quiescence & Honest Core-vs-Socket Telemetry

Both native shells route all optional outbound sockets (GGUF weight downloads from pinned Hugging Face digests and private-LAN `DeviceMeshHub` requests) through a single `AirGapNetworkController` gatekeeper:

1. **Deterministic Quiescence on Air-Gap Lock**: Switching to `SovereignDeviceOnly (0)` immediately closes the controller gate, invokes `sw_mobile_cancel_operation(handle, 0)`, cancels/invalidates every active `URLSession` / `HttpURLConnection` task and mesh poll timer, and waits for in-flight socket readers/writers to drain (`active_transfers == 0`) before transitioning from `QUIESCING` to locked air-gap state. Any socket attempt while locked is rejected before DNS/TCP connect and recorded as an egress block.
2. **Transport Redirect Policy & Measured-Body vs Estimated-Header Byte Accounting (`P1 #5`, `AGENTS.md` Rules 3 & 4)**:
   - **Transport & Redirect Boundaries**: LAN Control Plane sockets use **RFC-1918 / Tailscale LAN Ed25519 + Hardware-Attested P-256 Pairing** with **TLS SNI preserved** over hostname-verified HTTPS, enforce **zero redirects (`0` hops)** on `/api/mesh/*` (blocking redirect-based SSRF / LAN escape), and permit **validated `<=3`-hop HTTPS redirects** strictly on allowlisted Hugging Face CDN hosts during pinned-SHA-256 GGUF model downloads.
   - **Measured Body vs Estimated HTTP Header TX Labels**: Every allowed LAN request, GGUF chunk download, or blocked socket attempt reports into Rust via `sw_mobile_record_network_outcome` (`nativeRecordNetworkOutcome`) with **exact measured HTTP request/response body bytes** (`measured_tx_body_bytes` / `measured_rx_body_bytes`) tracked separately from **explicitly labeled estimated HTTP header TX bytes** (`estimated_tx_header_bytes`, since `URLSession` and `HttpURLConnection` do not expose raw serialized request-header wire bytes). Estimated header overhead is never silently conflated with kernel-measured wire counters.
3. **Honest Core-vs-Kernel Telemetry Badges (`AGENTS.md` Rule 3)**:
   - **Rust Core + Controller Ledger**: Reports exact measured body bytes (`cloud_bytes_sent`, `lan_bytes_sent`, `lan_bytes_received`), separately labeled estimated HTTP header TX byte overhead, and `egress_blocks` tracked by `selfware-mobile` + `AirGapNetworkController`.
   - **OS Kernel Per-UID Counter**: Android baselines `TrafficStats.getUidTxBytes(Process.myUid())` when Air-Gap Hard Lock engages (`MB1`, skipping `127.0.0.1` background probes under Hard Lock and failing closed to `AIR-GAP UNMEASURED` whenever unanchored, on counter wrap/reset, or if non-cloud subtraction would be needed to explain a non-zero UID TX delta per `P0 #3` / `P1 #8` / `V1`) and renders `AIR-GAP VERIFIED` / `AIR-GAP 0 B OK` **only** when all 5 witness conditions hold with post-lock kernel UID TX delta `== 0 B` (rendering `OS TX UNSUPPORTED` when `TrafficStats` returns `-1`). iOS renders `HARD-LOCKED (UNMEASURED)` and `UNMEASURED (iOS Sandbox)` because Darwin exposes no public per-UID TX counter API — never fabricating green kernel verification where the OS provides no measurement; likewise on Darwin/iOS, `.verifyTenAxisDoctor` remains unverified (`nil` receipt) when `A6` is `.sandboxed` while surfacing an explicit skippable `UNSUPPORTED_PLATFORM` onboarding step so iOS users are never dead-ended (`MB5`).

### Control Plane Contract: Production (`Empty / UNMEASURED`) vs Explicit `Preview Mode`

The mobile **Control Plane** tab (`ControlPlaneView.swift` / `ControlPlaneScreen.kt`) strictly separates real desktop mesh telemetry from local UI demonstrations:

- **Production Default (Live / Honest Empty State)**: Launches with **`Preview Mode` OFF**, `0` synthetic pending approvals, `0` fabricated PDVR trace cards, and `0` mock Frost checkpoints. Until paired with a reachable `DeviceMeshHub` over loopback or private LAN, connection and remote telemetry badges render honestly as `UNPAIRED` / `UNMEASURED` with an explicit pairing prompt (`selfware://mesh/pair?...`).
- **Explicit `Preview Mode` (Opt-In Local Fixtures Only)**: Sample PDVR swarm cards, Frost checkpoints, and the sample `isLocalPreview = true` approval card appear **only** when the user explicitly activates **`Preview Mode`**. Preview cards display a prominent `LOCAL PREVIEW` badge and resolve strictly in memory without signing or transmitting fake decisions to any network endpoint.

### 27 Pre-Compiled Native Interactive Widgets & Live Morphing Loop

Both SwiftUI (`SubstrateRendererView.swift`) and Material 3 Jetpack Compose (`SubstrateRenderer.kt`) render **27 strictly declarative, pre-compiled native widgets** at 120 Hz:

- **15 Base Widgets**: `VStack`, `HStack`, `Card`, `Text`, `Markdown`, `Metric`, `LineChart`, `List`, `Table`, `Form`, `TextInput`, `Toggle`, `Button`, `Timer`, `VoicePromptButton`.
- **9 Phase 4 Interactive Widgets**: `TabGroup` (multi-tab switcher), `Slider` (min/max/step + live unit readout), `ProgressBar` (goal & custom `accent_hex`), `BarChart` (collection-backed native Path/Canvas bars), `Checklist` (tap-to-toggle + inline quick-add), `NumberInput` (numeric field + `-`/`+` steppers), `SegmentedControl` (iOS `.segmented` Picker / Compose `SingleChoiceSegmentedButtonRow`), `DatePicker` (date or date+time ISO-8601), and `SearchBar` (live collection filtering + search action dispatch).
- **3 Phase 5 / Top-100 Widgets**: `SuggestionChips` (tappable prompt/filter chip bar), `KanbanBoard` (adaptive status-column board), and `FlashcardDeck` (interactive flip & study deck).
- **Dynamic Accent Morphing**: Each `MicroAppBundle` and `RenderedAppState` can carry an optional `accent_hex` (`#RRGGBB`, safely falling back to Selfware Amber `#E07A24`) so the app's accent color morphs immediately on voice command.
- **Voice Morph Loop**:
  1. Launch (or post-download) calls `sw_mobile_load_models(handle, models_dir)` to verify and load FunctionGemma 270M + LFM3-1.7B GSQ-RCO weights.
  2. Tapping the floating **Voice Morph Orb** (or any example chip on the *"Speak to become any app"* canvas) invokes `sw_mobile_voice_command`, streaming LFM3 tokens into the live morph banner, rendering the resulting 27-widget app + `RenderedAppState`, displaying an honest **`Neural Live`** vs **`Offline Deterministic`** badge, speaking `spoken_reply` via offline TTS, and offering 1-tap **Undo / Rollback**.
  3. Every interactive control (`Button`, `Form`, `Checklist`, `Slider`, `SegmentedControl`, `Timer`, `SearchBar`, `TabGroup`) dispatches directly to `sw_mobile_dispatch_action`, updating `RenderedAppState` in place with zero cloud egress.

### Animated Mascot Phi (Φ) — Parametric Fox, 12 Moods & 10-Viseme Lip-Sync

Both native apps embed **Phi (Φ) the Fox** as a 100% native vector companion rendered at 120 Hz — [`PhiMascotView.swift`](ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/PhiMascotView.swift) (SwiftUI `Canvas`/`Path` on iOS 17+ and macOS 14+) and [`PhiMascot.kt`](android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/PhiMascot.kt) (Jetpack Compose `Canvas` on Android 12+) — with **zero WebView, zero video assets, and zero network calls**:

- **Parametric Fox Geometry (ported verbatim from [`src/evolve/web/phi/phi_fox.js`](../src/evolve/web/phi/phi_fox.js))**:
  - **Body**: seated superellipse `|x/a|^n + |(y - 0.55)/b|^n = 1` (`softness` `n ∈ [2.0, 3.2]`, rest `2.4`).
  - **Head**: symmetric tapered oval with mirrored Gaussian ear peaks (`ears ∈ [0.62, 1.04]`, rest `0.82`) plus peak-anchored inner-ear patches.
  - **Tail**: inward golden spiral whose centerline radius shrinks by `φ = (1 + √5) / 2` every quarter turn (`curl ∈ [0.78, 1.18]`, rest `1.0`) with a cream tip (`u ∈ [0.70, 1.0]`).
  - **Canonical Palette**: fur `#D4A373`, shade `#B98A5E`, tail `#B87333`, cream `#FFF2DF`, ink `#241B16`, sage `#8F9779`, and spark `#E8C468`.
- **12 Canonical Moods (aligned with [`src/evolve/web/phi/phi_expression.js`](../src/evolve/web/phi/phi_expression.js))**:
  - `greeting` (*Hello*), `thinking` (*Thinking*), `working` (*Working*), `success` (*Bloom*), `error` (*Concerned*), `idle` (*Resting*), `curious` (*Inspect*), `evolve` (*Evolve*), `flow` (*Flow*), `guard` (*Guarded*), `spark` (*Eureka*), and `sleep` (*Dormant*).
  - Each mood smoothly interpolates facial parameters (brow angle/lift/asymmetry, eyelid openness, happy eye arcs, pupil scale, ear tilt, smile curve, tail sway energy, accent color, and head-space accessories such as thought bubbles, sprout, reticle, `Φ` glyph, speedlines, air-gap shield, sparkles, or `Z`s).
- **10 Preston Blair Lip-Sync Visemes Synced to On-Device TTS (aligned with [`phi_rig.js`](../src/evolve/web/phi/phi_rig.js) & [`phi_viseme.js`](../src/evolve/web/phi/phi_viseme.js))**:
  - `rest` (closed neutral), `mbp` (M/B/P bilabial closure), `fv` (F/V labiodental), `l_th` (L/TH/DH lingual-dental), `wq` (W/Q tight pucker), `ai` (A/I/AY/AW open jaw), `e` (E/EE/EH/IH wide smile), `o` (O/OH/OW/AO open round), `u` (U/OO/UW pursed round), and `etc` (alveolar/velar consonants).
  - Driven locally in real time by on-device speech synthesis (`AVSpeechSynthesizer` on iOS/macOS SwiftUI and Android `TextToSpeech` `UtteranceProgressListener` on Jetpack Compose) using the shared 9-parameter continuous mouth topology (lip outline, cavity, teeth, and tongue) so interrupted utterances never snap or pop.

### P0 / P1 Hardened Mobile Security & Artifact-Bound Evidence Guarantees (`v0.9.27`)

Every `v0.9.27` mobile build enforces the formally verified `MS1..MS8` invariants (`formal/MobileSubstrateP0P1SafetyInvariants.lean`):

- **Operation Identity, Per-Operation Cancellation & Non-ABA Monotonic Opaque Handles (`MS1` / `P0 #4`)**: `LIVE_HANDLES` maps non-reused monotonic opaque `SwMobileHandle*` integer tokens (never raw heap addresses, eliminating ABA pointer-reuse hazards across `sw_mobile_init` / `sw_mobile_destroy`) to reference-counted `Arc<SwMobileHandleInner>` instances. Cancellable `v2` synthesis APIs (`sw_mobile_voice_command_v2` / `nativeVoiceCommandV2` and `sw_mobile_build_or_edit_micro_app_v2` / `nativeBuildOrEditMicroAppV2`) allocate a dedicated per-operation shared `Arc<AtomicBool>` cancellation flag and return a caller-visible `"op_id"` field so `sw_mobile_cancel_operation(handle, op_id)` preempts the exact target operation without cross-cancelling sibling work (while `op_id == 0` cancels all active operations on the handle).
- **`AirGapNetworkController` Transfer Quiescence & Measured-vs-Estimated Byte Accounting (`MS2` / `P1 #5`)**: Engaging Air-Gap Hard Lock (`PrivacyMode::SovereignDeviceOnly`) synchronously cancels and quiesces in-flight weight downloads and clears LAN pairing state before sealing; platform socket accounting labels exact **measured HTTP body bytes** separately from **estimated HTTP header TX bytes**; iOS privacy badges report OS per-UID TX bytes honestly as `UNMEASURED (iOS Sandbox)` (never an unverified green badge), and simulator biometric hooks report `Simulated (matched)` rather than hardware `Face ID`.
- **Production Hardware Attestation, Trusted Root Onboarding & Serial Revocation (`MS3` / `P0 #1`)**: `selfware mobile` provisions trusted hardware attestation roots and revoked certificate serials in `<project_root>/.selfware/mesh_trusted_roots.json`. Control-plane pairing and single-use nonce-bound diff/shell approvals verify Apple `DCAppAttestService` CBOR `x5c` chains + OID `1.2.840.113635.100.8.2` and Android KeyStore X.509 chains + OID `1.3.6.1.4.1.11129.2.1.17` StrongBox/TEE security levels + serial revocation, failing closed on iOS Simulator or software keys and rejecting remote YOLO switches (`HTTP 403`).
- **RFC-1918 / Tailscale LAN Ed25519 + Hardware-Attested P-256 Pairing (`MS4` / `P1 #5`)**: Private LAN pairing uses **RFC-1918 / Tailscale LAN Ed25519 + Hardware-Attested P-256 Pairing (TLS SNI preserved, zero redirects on `/api/mesh/*`, validated `<=3`-hop HTTPS redirects on Hugging Face model downloads)** alongside pinned resolved peer IP + port verification, eliminating DNS-rebinding TOCTOU windows, redirect-based SSRF, cloud IMDS link-local probes (`169.254.169.254`), and cleartext fallbacks.
- **FD-Bound `O_NOFOLLOW` Model Verify-and-Load (`MS6`)**: On-device GGUF/ONNX weights are opened with `O_NOFOLLOW`, SHA-256 verified directly over the open file descriptor (`open_and_verify_pinned_model_fd`), and mapped without path re-resolution (`Neural Live` mode is blocked unless FD-bound digest verification succeeds).
- **Vault OS `flock`, CAS Version Fencing & WAL-Journaled Two-Phase Workspace Rollback (`MS7`)**: Encrypted `SWMV` AES-256-GCM vault operations coordinate through advisory OS file locks (`<vault_root>/.vault.lock` via `VaultFlockGuard` `LOCK_SH` / `LOCK_EX`), `O_NOFOLLOW` file opens, and compare-and-swap (`CAS`) version fencing across concurrent mutations and rollbacks. Single Micro-App snapshot rollbacks (`sw_mobile_rollback_micro_app`) restore immutable versioned envelopes, while standalone workspace SCM rollbacks (`sw_mobile_workspace_rollback`) write an encrypted pre-rollback Undo-WAL journal (`_rollback_wal.enc`, automatically recovered on vault startup / next `WorkspaceScm` access if interrupted by a crash) before executing two-phase pre-validated working-tree + linked-app restoration with in-process compensation under the vault advisory `flock` (advancing `op_generation` so stale widget actions against same-version restored apps are fenced fail-closed). Because workspace `meta.enc` and linked Micro-App `bundle.enc`/`data.enc` remain separate encrypted files on disk, standalone rollback guarantees WAL-journaled crash recovery across restarts rather than a single-syscall POSIX multi-directory atomic swap.
- **Artifact-Hash-Bound Release & CI Evidence (`MS8` / `P1 #9` / `P1 #7`, `host_evidence` vs `physical_device_certification`)**: [`scripts/verify_mobile_artifact_bound_evidence.py`](../scripts/verify_mobile_artifact_bound_evidence.py) verifies byte-identical C99 headers, `150` C99 exports / `115` JNI exports parity, `v0.9.27` version alignment, `iOS 17.0+` deployment targets, and fail-closed SHA-256 receipt binding across `.apk`, `androidTest.apk`, `.ipa`, and `.xcframework` artifacts. All iOS Simulator, Android Emulator (`TestAVD`), Host-JNI, JVM, and GitHub Actions runner passes are strictly classified as **`evidence_tier: "host_evidence"` (`physical_device_certified: false`)** — never claiming physical device certification from simulator or JVM runs (`AGENTS.md` Rule 3). Promoting a receipt to **`evidence_tier: "physical_device_certification"` (`physical_device_certified: true`)** requires verified non-simulator physical iOS (`is_simulator: false`, `secure_enclave_available: true`) and non-emulator physical Android (`is_emulator: false`, `hardware_keystore_backed: true`) receipts proving all 6 positive security paths (`enrolled_root_attestation`, `desktop_signed_approvals`, `delayed_permission_cancellation`, `crash_safe_rollback`, `process_restart_recovery`, and `complete_erasure`) via `--physical-ios-receipt`, `--physical-android-receipt`, and `--require-physical-device-certification`. Unattended GitHub Actions CI and unsigned host runs emit `decision: "verified_ci_artifact_bound_subset"` (`evidence_tier: "host_evidence"`, `full_four_artifact_release_certified: false`), while full 4-artifact release sign-off (`decision: "certified_artifact_bound_release"`) binds `.apk`, `androidTest.apk`, `.xcframework`, and physical-device `.ipa`.

### Directory Layout

- `mobile/ios/SelfwareSubstrate/` — Swift 5.9+ / SwiftUI iOS 17.0+ & macOS 14+ Swift Package (`CSelfwareMobileABI`, `SelfwareCoreBridge`, `SelfwareSubstrateUI` including `PhiMascotView.swift` & `DeviceConditionMonitor.swift`, `SelfwareSubstrateMacApp`, `SelfwareSubstrateUITests`).
- `mobile/ios/SelfwareSubstrateApp/` — XcodeGen iOS 17.0+ App wrapper (`project.yml` @ `MARKETING_VERSION = "0.9.27"`, `Info.plist`, `Resources/PrivacyInfo.xcprivacy`, `Sources/AppEntry.swift`, `SelfwareSubstrateTests`, `UITests/SelfwareSubstrateUITests.swift`) linking `SelfwareCore.xcframework` for 1-click Xcode, iOS Simulator XCTest/XCUITest, & TestFlight builds.
- `mobile/ios/run_macos_preview.sh` — One-command Apple Silicon Metal live preview launcher.
- `mobile/android/SelfwareSubstrate/` — Gradle KTS / Kotlin / Material 3 Jetpack Compose Android app (`versionName = "0.9.27"`, `minSdk = 29`, `targetSdk = 35`, `arm64-v8a`, including `PhiMascot.kt`) + CMake C99 JNI shim (`app/src/main/cpp/selfware_jni.c` -> `115`-symbol `libselfware_mobile_jni.so`, auto-skipped when a prebuilt `.so` is already staged in `jniLibs/arm64-v8a/`).
- `scripts/mobile_simulator_validation.sh` — Standard 5-Stage Simulator & Physical-Device Validation Suite (Rust Core, macOS SwiftUI Preview, iOS Simulator/iPhone S1–S3, Android Emulator/Device S1–S3, and structured JSON/Markdown reporting).
- `scripts/verify_mobile_artifact_bound_evidence.py` — Pure-stdlib repo contract & `MS8` artifact-hash-bound CI/release receipt verifier (`150` C99 exports, `115` JNI exports, `v0.9.27` version parity, `iOS 17.0+` target check, and `.apk` / `androidTest.apk` / `.ipa` / `.xcframework` SHA-256 receipt binding).
- `.github/workflows/mobile-ci.yml` — Automated repo contract & ABI parity gate (`150` C99 exports / `115` JNI exports & `iOS >= 17.0` target check), Rust host tests + validation script syntax check, macOS SwiftPM tests (`swift test`) + iOS `SelfwareCore.xcframework` + XcodeGen `.xcodeproj` + `SelfwareSubstrateTests` & `SelfwareSubstrateUITests`, and Android `arm64-v8a` `libselfware_mobile.so` + `115`-symbol `libselfware_mobile_jni.so` + `:app:testDebugUnitTest` + connected ARM64 emulator `:app:connectedDebugAndroidTest` bound to SHA-256 digests of the built `.apk`, `androidTest.apk`, and `.xcframework`.

---

## 2. Exact Build Commands

### 2.1 iOS (`SelfwareCore.xcframework` + SwiftPM / Xcode)

Prerequisites: macOS 14+, Xcode 15+, Rust stable with iOS targets.

```bash
# 1. Install Apple Silicon iOS device & simulator Rust targets
rustup target add aarch64-apple-ios aarch64-apple-ios-sim

# 2. Build the Rust static libraries
cargo build --release -p selfware-mobile --target aarch64-apple-ios
cargo build --release -p selfware-mobile --target aarch64-apple-ios-sim

# 3. Stage the C header + modulemap and create SelfwareCore.xcframework
mkdir -p build/ios-headers
cp crates/selfware-mobile/include/selfware_mobile.h build/ios-headers/selfware_mobile.h
cat <<'EOF' > build/ios-headers/module.modulemap
module CSelfwareMobile {
    header "selfware_mobile.h"
    export *
}
EOF

rm -rf build/SelfwareCore.xcframework
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libselfware_mobile.a \
  -headers build/ios-headers \
  -library target/aarch64-apple-ios-sim/release/libselfware_mobile.a \
  -headers build/ios-headers \
  -output build/SelfwareCore.xcframework

# 4. Build the SwiftPM package and generate the Xcode iOS App project via XcodeGen
(cd mobile/ios/SelfwareSubstrate && swift build)
mkdir -p mobile/ios/SelfwareSubstrateApp/Frameworks
cp -R build/SelfwareCore.xcframework mobile/ios/SelfwareSubstrateApp/Frameworks/
xcodegen generate \
  --spec mobile/ios/SelfwareSubstrateApp/project.yml \
  --project mobile/ios/SelfwareSubstrateApp
open mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj
```

### 2.2 Android (`cargo-ndk` + Gradle `arm64-v8a`)

Prerequisites: Rust stable, `cargo-ndk`, Android SDK 35 + NDK r26+, JDK 17, Gradle 8.10.2.

```bash
# 1. Install Android arm64 target and cargo-ndk
rustup target add aarch64-linux-android
cargo install cargo-ndk --locked

# 2. Compile libselfware_mobile.so directly into jniLibs/arm64-v8a
cargo ndk \
  -t arm64-v8a \
  -o mobile/android/SelfwareSubstrate/app/src/main/jniLibs \
  build --release -p selfware-mobile

# 3. Verify ELF64 AArch64 binary header
readelf -h mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so \
  | grep -E "Class:|Machine:"

# 4. Run JVM unit tests and build the sideloadable arm64-v8a debug APK
#    (Gradle runs CMake to build libselfware_mobile_jni.so automatically unless a prebuilt
#    libselfware_mobile_jni.so is already staged in jniLibs/arm64-v8a/ or -PskipCmakeJni=true is passed.)
cd mobile/android/SelfwareSubstrate
gradle :app:testDebugUnitTest :app:assembleDebug
# Output APK: app/build/outputs/apk/debug/app-debug.apk
```

### 2.3 Runnable Host Voice Morph Harness (macOS / Linux)

Test the full FunctionGemma 270M + LFM3-1.7B GSQ-RCO Voice Morph loop, action dispatch (`RenderedAppState`), and encrypted rollback directly from the command line without an emulator:

```bash
# Automated 3-turn verification session
cargo run --release -p selfware-mobile --example voice_morph_harness

# Interactive voice-morph REPL
cargo run --release -p selfware-mobile --example voice_morph_harness -- --interactive
```

### 2.4 Standard Simulator & Physical-Device Validation Suite

[`scripts/mobile_simulator_validation.sh`](../scripts/mobile_simulator_validation.sh) runs the repeatable **5-Stage Mobile Validation Suite (S1–S5)** across Rust Core, macOS SwiftUI Preview, iOS Simulator / Physical iPhone, and Android Emulator / Physical Android Phone. It auto-discovers `DEVELOPER_DIR` (`/Applications/Xcode.app/Contents/Developer`) and `ANDROID_HOME` (`/opt/homebrew/share/android-commandlinetools` or `~/Library/Android/sdk`), cleans up any temporary XcodeGen/SwiftPM outputs and emulators it started (unless `--keep-emulators` is passed), and reports every stage honestly as `PASS`, `FAIL`, or `SKIP (tool/device absent)` in both `mobile_validation_report.json` and `mobile_validation_report.md`:

| Stage | Flag | What Is Verified |
|---|---|---|
| **Stage 1 — Rust Core** | `--rust` | `cargo test -p selfware-mobile` with exact pass/fail count and measured latency. |
| **Stage 2 — macOS SwiftUI Preview** | `--macos` | `mobile/ios/run_macos_preview.sh --build-only` static link against `libselfware_mobile.a` + `Metal.framework` (cleans `.build/`). |
| **Stage 3 — iOS Simulator / Device (S1–S3)** | `--ios` | **S1:** Build/stage `SelfwareCore.xcframework` (bound to measured tree `sha256`) + XcodeGen (`iOS >= 17.0`). **S2:** Boot iOS 17+ simulator (prefers booted simulator, then `iPhone 17 Pro`, then newest iPhone) and run `xcodebuild test` (`SelfwareSubstrateTests` + `SelfwareSubstrateUITests`). **S3:** Install & launch `design.selfware.substrate`, confirm 4s zero-crash PID liveness, capture `ios_simulator_phi.png`. |
| **Stage 4 — Android Emulator / Device (S1–S3)** | `--android` | **S1:** `gradle :app:testDebugUnitTest` (if SDK 35 present) and verify `lib/arm64-v8a/libselfware_mobile.so` + `libselfware_mobile_jni.so` + measured `sha256` of `app-debug.apk` (and `app-debug-androidTest.apk` when built). **S2:** Attach USB device or boot `TestAVD` until `sys.boot_completed=1`. **S3:** `adb install -r`, run `connectedDebugAndroidTest` + launch `.MainActivity`, confirm 5s zero-crash PID + zero `FATAL EXCEPTION`/`UnsatisfiedLinkError` in logcat, capture `android_emulator_phi.png`, and audit zero plaintext vault leaks (`SWMV` AES-256-GCM). |
| **Stage 5 — Structured Report** | *(always)* | Emits SHA-256 artifact-bound `mobile_validation_report.json` and `mobile_validation_report.md` inside `--artifacts-dir` (default `./target/mobile-validation-artifacts`) and exits non-zero if any executed stage fails, skips, or lacks required artifact digests. |

#### Run on Simulators Right Now

```bash
# Full 5-stage suite on local macOS + iOS Simulator + Android AVD
./scripts/mobile_simulator_validation.sh --all

# Pass a CI-downloaded Android APK and keep simulators open for visual inspection
./scripts/mobile_simulator_validation.sh --all \
  --apk selfware-substrate-arm64-debug.apk \
  --keep-emulators
```

#### Run on Physical USB iPhone & Android Devices

```bash
# 1. Real USB-connected iPhone (discover UDID via `xcrun xctrace list devices`)
./scripts/mobile_simulator_validation.sh --ios --ios-udid <udid>

# 2. Real USB-connected Android 12+ (arm64-v8a) phone (discover serial via `adb devices`)
./scripts/mobile_simulator_validation.sh --android \
  --android-serial <serial> \
  --apk selfware-substrate-arm64-debug.apk
```

Artifacts (`ios_simulator_phi.png`, `android_emulator_phi.png`, `mobile_validation_report.json`, `mobile_validation_report.md`, and stage logs) are written strictly under `--artifacts-dir` (default `./target/mobile-validation-artifacts`) so tracked source directories stay clean.

---

## 3. Memory Budgets: GSQ-RCO (`IQ4_XS_RCO`) + 4-Bit `RotatedQ4_0` KV + FunctionGemma 270M

Selfware's mobile cohort pairs two ultra-compact architectures defined in [`src/engine/gguf_preflight.rs`](../src/engine/gguf_preflight.rs) and accelerated with 4-bit `RotatedQ4_0` GPU KV kernels in [`src/engine/gpu_metal.rs`](../src/engine/gpu_metal.rs):

1. **Tier 1 Router — `functiongemma-270m-it-UD-Q6_K_XL.gguf`** (`286,162,144` bytes / ~273 MiB, pinned SHA-256 `906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759`)
   - 18 layers, 5:1 sliding-window attention (15 SWA + 3 Full layers).
   - Classifies voice transcripts into the 7 bounded mobile tools (`tool_choice = "required"`) in milliseconds.
2. **Tier 2 Micro-App Builder — `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`** (`999,984,736` bytes / ~954 MiB, pinned SHA-256 `e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f`)
   - 24-layer LiquidAI LFM3 hybrid split: 6 Full GQA + 5 SWA (`w = 256`) + 13 ShortConv layers (ShortConv layers allocate **0** attention KV bytes!).
   - Flagship 8 GB+ phones can optionally upgrade to `LFM3-1.7B-GSQ-Q6_K_SLQ.gguf` (`1,587,721,664` bytes / ~1.48 GiB, pinned SHA-256 `9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506`).
3. **4-Bit `RotatedQ4_0` GPU KV Cache**
   - Uses a normalized Sylvester Fast Walsh-Hadamard Transform (FWHT) before symmetric Q4_0 block packing (`ceil(head_dim / 32) * 18` bytes per head vector vs `head_dim * 2` bytes for F16 — **3.56x smaller KV footprint**).

### Measured RAM Envelopes by Device Class

| Phone RAM | Typical OS App Ceiling (iOS Jetsam / Android LMK) | Resident Cohort Mode | KV Precision & Context | Estimated Peak RSS |
|---|---|---|---|---|
| **4 GB** | ~1.8–2.1 GiB | Single-resident swap (FunctionGemma routes, unloads -> LFM3-1.7B builds) | `RotatedQ4_0` @ **2,048 tokens** (~18 MiB KV) | ~1.35 GiB |
| **6 GB** | ~3.0–3.5 GiB | Co-resident FunctionGemma 270M + LFM3-1.7B GSQ-RCO | `RotatedQ4_0` @ **4,096 tokens** (~36 MiB KV) | ~1.75 GiB |
| **8 GB** | ~4.5–5.5 GiB | Co-resident + full Metal/Vulkan scratch headroom | `RotatedQ4_0` @ **8,192 tokens** (~72 MiB KV) | ~1.95 GiB |
| **16 GB** | ~9.0+ GiB | Co-resident + extended multi-app context | `RotatedQ4_0` @ **16,384 tokens** (~144 MiB KV) | ~2.20 GiB |

When iOS fires `UIApplication.didReceiveMemoryWarningNotification` or Android invokes `ComponentCallbacks2.onTrimMemory(TRIM_MEMORY_RUNNING_LOW+)`, the native shell immediately calls `sw_mobile_on_lifecycle_event(h, 2)` (`SW_MOBILE_EVENT_MEMORY_WARNING`) so Rust evicts inactive KV slots and releases transient buffers before the OS can terminate the process. On `.background` / `onStop()`, `sw_mobile_on_lifecycle_event(h, 1)` (`SW_MOBILE_EVENT_BACKGROUND`) drains and pauses GPU command queues cleanly.

---

## 4. App Store Guideline 2.5.2 & Google Play Policy Compliance

Both Apple App Store Review Guideline **2.5.2** (prohibiting downloading or executing unreviewed native code/interpreters that alter app behavior outside WebKit) and Google Play's **Device and Network Abuse / Malicious Behavior** policies strictly forbid apps from dynamically compiling or executing downloaded executable code.

Selfware Substrate is architected to comply by construction:

1. **Zero Executable Code Generation or JIT**: Micro-apps are **pure declarative JSON data** (`ui.json` containing only the 27 static `UiNodeKind` enum variants) plus an AES-256 encrypted key-value state dictionary. No Swift, Kotlin, WebAssembly, JavaScript, Python, or native machine code is ever generated, downloaded, or `eval()`'d.
2. **Pre-Compiled Native Widget Set**: Every widget (`VStack`, `HStack`, `Card`, `Text`, `Markdown`, `Metric`, `LineChart`, `List`, `Table`, `Form`, `TextInput`, `Toggle`, `Button`, `Timer`, `VoicePromptButton`, `TabGroup`, `Slider`, `ProgressBar`, `BarChart`, `Checklist`, `NumberInput`, `SegmentedControl`, `DatePicker`, `SearchBar`, `SuggestionChips`, `KanbanBoard`, `FlashcardDeck`) is statically compiled into the signed iOS/Android binary at submission time and bounded by a hard recursion depth limit (`MAX_RENDER_DEPTH = 24`).
3. **No Remote Micro-App Store**: Micro-apps are created strictly by the device owner on their own hardware and stored locally inside the backup-excluded encrypted vault (`isExcludedFromBackup = true` on iOS; `allowBackup="false"` + `data_extraction_rules.xml` on Android).
4. **Honest Permission Minimization**:
   - iOS: Microphone + On-Device Speech Recognition (`requiresOnDeviceRecognition = true`) + optional Local Network (`NSAllowsLocalNetworking = true` for pinned `https://` LAN pairing) only. No ATT, no IDFA, no background location, no analytics SDKs.
   - Android: `RECORD_AUDIO`, legacy API 29–30 BLE (`BLUETOOTH` & `BLUETOOTH_ADMIN` bounded to `android:maxSdkVersion="30"` with zero `ACCESS_FINE_LOCATION` / `ACCESS_COARSE_LOCATION`), API 31+ BLE (`BLUETOOTH_SCAN` `neverForLocation` & `BLUETOOTH_CONNECT`), and `INTERNET` strictly gated behind explicit user opt-in for GGUF model download or pinned `https://` RFC-1918 LAN pairing (with `com.google.android.gms.permission.AD_ID` explicitly stripped via `tools:node="remove"`).

### 4.1 Unified M4 LAN Pairing Transport Contract (`https://` Certificate/SPKI Pinning & Loopback-Only Cleartext)

When Air-Gap Hard Lock is unlocked by the user for optional Sovereign LAN Pairing with a desktop workstation, transport security is enforced identically across Desktop, Android, and iOS:

- **Desktop `EvolveServer` + `tokio-rustls` Pinned-HTTPS Listener (`PinnedLanTlsIdentity`)**: `EvolveServer` serves its local browser workspace panel on plaintext loopback `http://127.0.0.1:<port>` while binding a dedicated `tokio-rustls` TLS 1.2 / TLS 1.3 mesh listener (`DeviceMeshHub::serve_pinned_https_on_listener` defaulting to `127.0.0.1:8443` with automatic ephemeral port fallback to `127.0.0.1:0` when `:8443` is busy, or `<lan-ip>:<tls_port>` configured via `SELFWARE_MESH_TLS_ADDR` / `EvolveServer::with_mesh_tls_bind_addr`) and printing the bound `https://` mesh URL and certificate SHA-256 fingerprint at startup. On first bind (`EvolveServer::start_with_shutdown`), the server atomically persists `<project_root>/.selfware/mesh_hub_identity.json`, the zero-dependency X.509v3 NIST P-256 server identity `<project_root>/.selfware/mesh_lan_tls_identity.json`, and the live listener record `<project_root>/.selfware/mesh_active_listener.json` (`0600`, `O_NOFOLLOW`, `nlink == 1`). Running `selfware mobile pair` in a separate process discovers and TLS-handshakes the running server's live `https://` endpoint via `discover_live_active_tls_listener_endpoint` (verifying hub ID parity, PID liveness, persisted certificate/SPKI SHA-256 parity, and a `500ms`-bounded `rustls` peer leaf-certificate SHA-256 + `CertificateVerify` handshake probe). Both `discover_live_active_tls_listener_endpoint` and `try_bootstrap_for_endpoint` fail closed whenever a present `.selfware/mesh_active_listener.json` fails validation or live `rustls` peer-cert probing — **only** an absent record enters pair-first `SELFWARE_MESH_TLS_ADDR` / `https://127.0.0.1:8443` bootstrap (failing closed if `127.0.0.1:8443` is occupied by an unverified foreign listener or if a non-loopback `http://` `--endpoint` is supplied) — and `load_or_create_pinned_lan_tls_identity` refuses to rotate `mesh_lan_tls_identity.json` SANs out from under a running server (`MB2`). Every `https://` bootstrap embeds `&tls_fp=<64-hex-cert-sha256>` directly in the `selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...&tls_fp=...` QR payload. **User-repository secret hygiene:** `<project_root>/.selfware/` contains workspace pairing secrets and TLS private keys (`0600`); always add `.selfware/` to `.gitignore` in user repositories and never commit `.selfware/` to version control.
- **Android `PinnedTlsSocketFactory` & `network_security_config.xml`**: Android LAN pairing connections require `https://`. When paired via a desktop QR URI (which always carries `&tls_fp=<64-hex>`), `PinnedTlsSocketFactory` (`X509TrustManager` + `SSLSocketFactory`) verifies the server leaf certificate / SPKI SHA-256 digest against the QR pin fail-closed; if a custom `https://` endpoint is entered manually without a `tls_fp` pin, Android evaluates standard system-CA trust (which rejects unpinned self-signed certificates rather than allowing unauthenticated TLS). `res/xml/network_security_config.xml` sets `cleartextTrafficPermitted="false"` globally and restricts cleartext `http://` strictly to local on-device loopback (`127.0.0.1`, `localhost`, `::1`); Android Emulator host testing uses `adb reverse` (`http://127.0.0.1:<port>`) or QR-pinned `https://10.0.2.2:<port>`.
- **iOS `URLSessionDelegate` Pinning & `NSAllowsLocalNetworking`**: iOS LAN pairing connections require `https://` with `NSAllowsArbitraryLoads = false` and `NSAllowsLocalNetworking = true`. When paired via a desktop QR URI (`&tls_fp=<64-hex>`), a custom `URLSessionDelegate` (`urlSession(_:didReceive:completionHandler:)`) verifies the server leaf certificate / SPKI SHA-256 digest against the QR pin fail-closed; if a custom `https://` endpoint is configured manually without a `tls_fp` pin, `URLSession` evaluates standard system-CA trust (rejecting unpinned self-signed certificates). Plain `http://` is restricted strictly to local `127.0.0.1`, `::1`, and `localhost` loopback. Across all platforms, LAN mesh and sync sessions use server-pinned TLS 1.2/1.3 transport (`&tls_fp=<64-hex-cert-sha256>`) combined with application-layer Ed25519 / ML-DSA-65 signed envelopes and hardware-attested P-256 assertions (rather than a client-certificate-authenticated or hybrid-PQ TLS-layer handshake).

### 4.2 iOS Export Compliance (`ITSAppUsesNonExemptEncryption` & 15 CFR § 742.15(b))

Selfware's iOS distribution (`SelfwareCore.xcframework` + `SelfwareSubstrateApp`, aligned 1:1 with [`mobile/store-submission/ios/app_store_connect_metadata.md`](store-submission/ios/app_store_connect_metadata.md)) uses standard, published cryptographic algorithms strictly for local data-at-rest protection, model integrity verification, hardware biometric/post-quantum authentication, and pinned local LAN transport:

1. **Apple OS Frameworks (`CryptoKit` & `Security.framework` Keychain / Secure Enclave)**: SHA-256 GGUF weight integrity digests, Keychain device-only master-key storage (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, `kSecAttrSynchronizable = false`), Secure Enclave NIST P-256 (`secp256r1`) ECDSA biometric receipts, and `URLSession` TLS 1.3 transport.
2. **NIST FIPS 197 / SP 800-38D `AES-256-GCM` (`crates/selfware-mobile/src/vault.rs`)**: Authenticated encryption protecting local micro-app vault bundles, records, and rollback snapshots at rest.
3. **NIST FIPS 203 `ML-KEM-768` & NIST FIPS 204 `ML-DSA-65` (`crates/selfware-mobile/src/pq_identity.rs`)**: Standard post-quantum key encapsulation (SAS LAN mesh session establishment) and digital signatures (`swpoh1` local identity seals and offline workspace commit chains), alongside Ed25519 / HMAC-SHA256 mesh transcript authentication.
4. **EAR 15 CFR § 742.15(b) Open-Source Compliance & `ITSAppUsesNonExemptEncryption`**: Because `selfware` is MIT-licensed publicly available open-source encryption software (`https://github.com/architehc/selfware`) implementing published NIST standards (`AES-256-GCM`, `ML-KEM-768`, `ML-DSA-65`), submit the one-time public source-code URL notification email to BIS and the ENC Encryption Request Coordinator (`crypt@bis.doc.gov` and `enc@nsa.gov`) per **15 CFR § 742.15(b)** (or complete Apple's standard data-protection/authentication exemption in App Store Connect) before setting `<key>ITSAppUsesNonExemptEncryption</key><false/>` in `Info.plist`.

---

## 5. Airplane-Mode 0-Byte Egress Privacy Verification Protocol

You can independently audit Selfware's zero-egress claim without trusting any marketing badge:

### Step 1 — Install & Verify Weights
1. Install `functiongemma-270m-it-UD-Q6_K_XL.gguf` and `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` via the **Models** tab (or sideload via Finder/Files/AirDrop on iOS or `adb push` into `noBackupFilesDir/models` on Android).
2. Confirm both weights display `SHA-256 VERIFIED` in the **Privacy** tab.

### Step 2 — Lock Air-Gap & Enable Airplane Mode
1. Enable **Air-Gap Hard Lock** (`PrivacyMode = SovereignDeviceOnly (0)`) in the **Privacy** tab.
2. Turn on **Airplane Mode** (Wi-Fi OFF, Cellular OFF, Bluetooth OFF).
3. Force-quit and relaunch **Selfware Substrate** so OS per-UID counters start cleanly.

### Step 3 — Run End-to-End Voice Build & Rollback Offline
1. Tap the microphone and speak: *"Create a daily hydration tracker with a metric card, a 7-day line chart, and a 25-minute reminder timer."*
2. Confirm:
   - On-device speech transcribes locally (or fails closed with an explicit privacy message if offline dictation assets are not installed — never silently contacting Apple/Google servers).
   - FunctionGemma 270M routes the intent and LFM3-1.7B builds `v1` of the declarative `ui.json` bundle.
   - Speak a second edit (*"Add a toggle for evening reminders"*) -> upgrades to `v2`.
   - Tap **Undo / Rollback Version** -> atomically restores `v1`.

### Step 4 — Verify 0-Byte Egress at Both Rust and OS Layers
- **In-App Privacy Ledger**:
  - Verify `Cloud Bytes Sent: 0 B` and `Private LAN Bytes Sent: 0 B` in the **Privacy** tab.
  - **Android**: Baselines `TrafficStats.getUidTxBytes(Process.myUid())` when Air-Gap Hard Lock engages (`MB1`, failing closed to `AIR-GAP UNMEASURED` while unanchored, on counter wrap/reset, or if non-cloud subtraction would be needed to explain a non-zero UID TX delta per `P0 #3` / `P1 #8` / `V1`) and displays `AIR-GAP VERIFIED` (or `AIR-GAP 0 B OK` in Device Conditions) only when all 5 witness conditions hold and the raw post-lock UID TX delta measures `0 B`, or **`OS TX UNSUPPORTED`** on devices/kernels where `TrafficStats` returns `UNSUPPORTED (-1)` (never fabricates `0 B` when the OS counter is unavailable).
  - **iOS**: Displays **`HARD-LOCKED (UNMEASURED)`** and **`UNMEASURED (iOS Sandbox)`** for the OS TX line because Darwin/iOS provides no public per-UID kernel TX byte counter API (keeping `.verifyTenAxisDoctor` unverified with a `nil` receipt when `A6 == .sandboxed` while offering an explicit skippable `UNSUPPORTED_PLATFORM` onboarding step per `MB5`); verify OS-level network silence via Apple's App Privacy Report below.
- **Android OS Kernel Verification**:
  - In **Privacy** tab, confirm the post-lock `OS UID TX Bytes (TrafficStats)` delta reads `0 B` since Air-Gap Hard Lock engaged (or `OS TX UNSUPPORTED` if kernel accounting is disabled on that device).
  - From host machine over USB:
    ```bash
    APP_UID=$(adb shell dumpsys package design.selfware.substrate | grep userId= | head -n1 | cut -d= -f2)
    adb shell dumpsys netstats detail | grep -A 4 "uid=$APP_UID"
    ```
    Confirm `tb=0` (total transmitted bytes = 0) across the entire offline session.
- **iOS OS Verification**:
  - Open **iOS Settings -> Privacy & Security -> App Privacy Report -> App Network Activity** and confirm **0 domains contacted** by Selfware Substrate while Air-Gap Hard Lock is enabled.

---

## 6. 4-Pillar BrowserStack & All-OS Verification Suite (`tests/browserstack/`)

The `tests/browserstack/` package complements `scripts/mobile_device_matrix.py` across all 5 OS families (`Windows`, `OS X`, `iOS`, `Android`, and `Linux (local/container)`) and all 4 BrowserStack pillars, with pure-stdlib offline contract checks plus live runners that skip honestly when cloud credentials or optional SDKs are absent:

- **`tests/browserstack/appium/` (Pillar 2 — Mobile App Automate)**: Appium 2.19.0 W3C capability builders (strictly targeting `iOS >= 17` on iPhone — `iPhone 16 Pro` `18`, `iPhone 15` `17`, `iPhone 14` `17`, `iPhone SE 2022` `17` matching `IPHONEOS_DEPLOYMENT_TARGET = 17.0` — and `Android 14+` on `Samsung Galaxy S24 Ultra`, `S24`, `Tab S10 Plus`, `Google Pixel 9 Pro`, `Pixel 8`), real-world condition executors (biometrics, `media://` camera injection, GPS, battery/thermal telemetry aligned with Android `AIR-GAP 0 B OK` / `OS TX UNSUPPORTED` and iOS `HARD-LOCKED (UNMEASURED)`, and `2g`–`5g`/`offline`/`reset` network throttling), plus SHA-256 artifact-bound `app_automate` receipt builders.
- **`tests/browserstack/pillar1_web/` (Pillar 1 — Web & Cross-Browser)**:
  - `proxy.py`: Stdlib `ThreadingHTTPServer` loopback reverse proxy rewriting `Host: 127.0.0.1:<upstream_port>` (and `Origin`/`Referer`) so `BrowserStackLocal` `bs-local.com` traffic passes `EvolveServer::is_loopback_host` without weakening production DNS-rebinding protection.
  - `matrix.py` & `browserstack.yml`: 5-OS matrix (`Windows` `11`/`10`, `OS X` `Sequoia`/`Sonoma`, `iOS` `17+`/`18` with `browserName: iphone`, `Android` `Samsung Galaxy S24 Ultra` `14.0` / `Google Pixel 9 Pro` `15.0` with `browserName: android`, and `Linux (local/container)`), iOS Safari WebDriver workarounds (`get_element_attribute`, explicit submit click, `scroll_to_element`/`scroll_page(0)`), CSP route assertions, and fail-closed `desktop_web`/`mobile_web` receipt builders.
  - `linux_playwright.py`: Local/container Chromium Playwright runner exercising `/`, `/phi/`, `/phi/gallery.html`, `/phi/scenarios.html`, `/api/workspace`, `/api/graph`, `:8787/health`, and `:8787/v1/models` with `local_container` provenance.
- **`tests/browserstack/pillar3_quality/` (Pillar 3 — Visual, Accessibility & Load)**:
  - `percy.yml` & `visual_percy.py`: Percy v2 snapshot manifest (`[375, 1280, 1920]`), MCP/CLI payload builders, and `"percy"` receipt builder.
  - `accessibility_wcag.py`: BrowserStack `startAccessibilityScan` (`wcag22aa`) / `fetchAccessibilityIssues` payloads, local Playwright WCAG/DOM audit, and `"accessibility"` receipt builder.
  - `load_bench.py`: SLA evaluator (`requests_total > 0`, finite `0.0 <= error_rate_pct <= 5.0`, finite `p95_latency_ms > 0.0`), `k6`/`locust` templates for `loadtesting:createLoadTest`, async HTTP benchmark runner (`aiohttp` with stdlib `urllib` fallback), and `"load_test"` receipt builder.
- **`tests/browserstack/pillar4_tm_ai/` (Pillar 4 — Test Management, TRA/RCA & Self-Healing)**:
  - `tm_sync.py`: Canonical Test Management project/folder/case/run/result MCP payload builders and `"test_management"` receipt builder.
  - `tra_rca_healing.py`: TRA build/insights/failure-log/RCA (`testId` numeric `<= 3`) query builders and read-only advisory self-healing plan builders.

Run the offline CI-parity suite and full `tests/browserstack/` suite:

```bash
python3 -m unittest discover -s scripts/tests -p test_browserstack_pillars.py -v
python3 -m unittest discover -s tests/browserstack -v
```
