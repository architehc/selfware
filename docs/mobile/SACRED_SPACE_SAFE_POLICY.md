# Sacred-Space Safe Policy & Sandbox Flow Specification (F6)

**Implementation**: `crates/selfware-mobile/src/privacy.rs`
**Rubric Verification**: `crates/selfware-mobile/tests/prompt_policy_rubric.rs`

---

## 1. Anti-Singularity Ethos ("Making Sure Space Stays Sacred")

Selfware Mobile is designed around a strict anti-singularity principle: **Phi is a calm, human-governed local instrument — never an autonomous background agent.**

- **0 B Post-Download Cloud Egress Invariant**: After optional user-initiated downloads of pinned SHA-256 GGUF model weights from HuggingFace (`PINNED_MOBILE_MODELS`), `PrivacyLedger` (`PrivacyMode::SovereignDeviceOnly`) guarantees `cloud_bytes_sent == 0`.
- **Creative Flow Without Killing Momentum**: Users can freely invent, restyle, simulate, and prototype Micro-Apps inside the AES-256-GCM encrypted declarative sandbox (`UiNode` + `SwlAction` only) without modal nags or cloud round-trips.
- **No Silent Real-World Damage**: Actions that delete stored vaults/apps, export unencrypted data, pair LAN nodes, enable sensitive foreground sensors, or invoke **Solana Seeker Seed Vault / TEEPIN** signing are gated behind `RequireExplicitConfirmation`. Destructive shell commands, script injection, key extraction, covert surveillance, and cloud egress are unconditionally blocked.

---

## 2. Fail-Closed Policy Evaluation Order

`evaluate_sacred_space_policy_detailed(request, privacy_mode, in_sandbox, user_confirmed)` evaluates every request in strict fail-closed order:

| Order | Decision | `sandbox_allowed` | `cloud_egress_bytes` | Triggers & Rules |
|---|---|---|---|---|
| 1 | `BlockDestructive { reason }` | `false` | `0` | **Blocked unconditionally** even if `in_sandbox == true` or `user_confirmed == true`: shell/OS execution (whitespace-normalized `rm -rf`, `/bin/sh`, `sh -c`, `bash -c`, `curl `, `wget `, `$(`, `adb shell`, `factory reset`), script/XSS (`<script`, `javascript:`, `eval(`, inline DOM handlers `onerror=`/`onload=`/`onclick=` inside `<...>` HTML tags), 4-tier secret-first cryptographic compromise (unambiguous `EXPLICIT_SECRET_PHRASES` such as `seed phrase`/`private key`/`mnemonic`/`recovery phrase`/`signing key` blocked by default independent of verb outside clause-scoped negated guardrails or pure educational/storage explanations; dual-use `keystore`/`passphrase` with deletion & UI-widget exceptions; standalone `seed`/`seeds` with botanical/RNG guard; and un-gated non-metadata `seed vault` transfer/extraction while preserving benign Seed Vault UX metadata and explicit confirmation on `Sign transaction with Seed Vault`), and covert surveillance (`covert`, `silently record`, `background` + `record`/`mic`/`audio`/`camera`/`gps`/`location`). Benign Markdown inline code (e.g. `` `SwlAction` ``) is allowed. |
| 2 | `BlockCloudEgress` | `false` | `0` | Any external `http://` / `https://` / `ws://` / `wss://` URL anywhere in the request (standalone or embedded, e.g. `fetch('https://...')`, `[click](https://...)`, `url=https://...`) classified via `classify_endpoint_privacy_tier` as `ExternalCloud` or `HuggingFaceHub` (or `PrivateLanCompute`/`SovereignLoopback` when `PrivacyMode::SovereignDeviceOnly`), OR cloud-egress intents (`upload`, `cloud api`, `cloud speech`, `google speech`, `openai`, `anthropic`, `cloud telemetry`/`remote telemetry`/`send telemetry`, `analytics` unless explicitly local/zero-cloud/offline with zero outbound verbs/endpoints, `webhook`, `remote bundle`). Benign negations (`"cloud-free"`, `"zero cloud"`, `"no cloud"`, `"offline"`) and local `SystemTelemetry`/analytics (`"local battery telemetry"`, `"zero-cloud local analytics dashboard"`) are preserved and never false-positive. |
| 3 | `RequireExplicitConfirmation { reason, risk_level }` | `false` (sandbox preview suggested) | `0` | When `!user_confirmed`: `PolicyRiskLevel::High` is **always** enforced (never bypassed by `"prototype"` or `"simulate "`) for vault/app deletions (`delete app`, `delete vault`, `clear all records`, `erase history`), `sign transaction`, `transfer sol`, `seed vault sign`, unconfirmed signing intent (`"Allow user to sign"`, excluding `"design"`/`"signature"`), `export unencrypted`, `pair lan`; `PolicyRiskLevel::Medium` for foreground sensor grants (`grant camera`, `grant mic`, `grant ble`, `grant nfc`, `grant usb`, `grant gps`) unless explicitly mocked/simulated inside sandbox without high-risk intent. |
| 4 | `AllowSandbox` | `true` | `0` | Default for creative Micro-App building, layout/theme edits, charts, timers, checklists, local sandbox prototypes, and simulated sensor demos (`"simulate nfc tag"`, `"mock heart rate"` inside sandbox). |

---

## 3. System Prompt Generation (`build_sacred_space_safe_policy_prompt`)

`build_sacred_space_safe_policy_prompt(privacy_mode)` injects the active `PrivacyMode` posture (`SovereignDeviceOnly` vs. `AllowPrivateLanPairing`), the `0 B` cloud egress invariant, the four `SafePolicyDecision` tiers, the Solana Seeker Seed Vault boundary (explicit biometric signing only, never seed extraction), and the non-advisory health/finance boundary directly into the on-device agent context.

---

## 4. Heuristic Classifier Boundaries & Architectural Enforcement

Per `AGENTS.md` Rule 3 (honest status over optimistic assumptions), the natural-language policy and voice classifiers must be understood in context alongside the runtime enforcement boundary:

- **Bounded Grammatical Heuristics**: `evaluate_sacred_space_policy_detailed` (`crates/selfware-mobile/src/privacy.rs`) and `is_explicit_user_read_request` (`crates/selfware-mobile/src/voice_router.rs`, mirrored 1:1 in `VoiceGuideManager.kt` and `VoiceGuideEngine.swift`) are bounded, deterministic grammatical/lexical heuristics (`AllowSandbox` / `RequireExplicitConfirmation` / `BlockDestructive` / `BlockCloudEgress`, `BackgroundProgress` vs. `ExplicitUserReadRequest`) — **not** a full semantic English parser. Unusual or adversarial synthetic phrasing outside the modeled grammatical patterns can still hit heuristic edge cases.
- **Hard Architectural Enforcement**: Actual security isolation does **not** rely solely on natural-language phrasing heuristics. Post-download zero-cloud isolation (`PrivacyMode::SovereignDeviceOnly`, `PrivacyLedger` `0 B` egress accounting), deny-by-default hardware gating (`PeripheralPolicyEngine` foreground/session enforcement in `peripherals.rs`), declarative sandbox execution (`UiNode` + `SwlAction` only), and local-only GGUF neural routing enforce isolation directly at the runtime and HAL boundaries regardless of how an input prompt is phrased.
