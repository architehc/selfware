# Selfware v0.9.17 Sovereign Mobile Release Bundle & PR Readiness Checklist (`release/v0.9.17-mobile`)

- **Release Branch:** `release/v0.9.17-mobile` (`main` untouched) · **Core Crate:** `selfware v0.9.17` · **Mobile Crate:** `selfware-mobile v0.10.0-alpha.1`
- **Automated Sovereign Release Verdict:** **`READY_FOR_PR_REVIEW`** (`10/10` release gates `PASS`)
- **Deterministic Release Manifest Payload SHA-256:** `10efd88e16ec4d468b5e1e99ca873242b39053ffe2cc8550f91b271cfee166e5`

---

## 1. Automated Sovereign Release Gates (`RG01`–`RG10`)

| Gate ID | Release Invariant | Status | Measured Verification Receipt |
|---|---|---|---|
| `RG01_lean4_formal_proofs_zero_escapes` | Core Lean 4 Formal Models (>=31) & Zero Escape Hatches | **`PASS`** | 37 Lean models, 1929 theorems, 3355 table rows, 0 escapes |
| `RG02_calm_launch_250mib_and_dh2_rx_catalog` | Calm-Launch <=250 MiB Bundle, DH2 4-Bit KV & RX-Only DSP Catalog | **`PASS`** | Calm-Launch 231.67/250.00 MiB (+18.33 MiB headroom); 44 catalog artifacts; 0 violations |
| `RG03_swpass_v1_hmac_fmc5_antiforgery` | Sovereign Safety Passports (swpass-v1) 100% HMAC & FMC5 Anti-Forgery | **`PASS`** | 29/29 verified: FullAuto=2, Sandboxed=24, Quarantined=3 |
| `RG04_c99_ffi_parity_and_symbol_floor` | Mobile C99 FFI Symbol Floor (>=121) & Header/Rust Byte Parity | **`PASS`** | 137 sw_mobile_* symbols; ios_header_identical=True; rust_ffi_parity=True |
| `RG05_sealed_benchmarks_and_lora_manifests` | Sealed Benchmarks (>=29 Suites) & Committed LoRA Manifest Checksums | **`PASS`** | 40 sealed JSONL suites (2,036 rows); 13 committed LoRA manifests SHA-verified |
| `RG06_synthetic_corpus_scale_anchor_and_80unit_ast` | 50-Dataset Corpus Scale, >=33.3% Safety Anchor & 80/80 AST Coverage | **`PASS`** | 60 corpora, 1,066,664 SFT, 19,220 DPO, 16,668 GRPO, 484.50M BPE tok, 80/80 AST units |
| `RG07_git_tree_zero_tracked_binaries` | Git Tree Hygiene: Zero Tracked Model Weights or Compiled App Binaries | **`PASS`** | 0 tracked binaries across 3,028 tracked files (git_ls_files) |
| `RG08_git_tree_zero_leaked_credentials` | Git Tree Hygiene: Zero Leaked BrowserStack or API Credentials | **`PASS`** | 0 leaked secrets across 2,938 scanned text files |
| `RG09_browserstack_physical_device_zero_egress` | BrowserStack Physical-Device Matrix (100% Pass & 0 B Cloud Egress) | **`PASS`** | 74/74 sessions PASS across 12 suites, 421 PNGs, 0 B egress (live_brain_summaries) |
| `RG10_agents_md_rules_1_to_6_compliance` | AGENTS.md Working Agreements Rules 1-6 Full Compliance | **`PASS`** | Rules 1 (CI parity), 2 (0 silent subtractions), 3 (honest status), 4 (measured BPE/bytes), 5 (class-wide sweep), 6 (window bounds) verified |

## 2. `AGENTS.md` Working Agreements Compliance Ledger (Rules 1–6)

| Working Agreement | Verdict | Grounded Repository & Verification Evidence |
|---|---|---|
| **Rule 1 — Stop-the-line: CI red means stop** | **`VERIFIED_PASS`** | 7/7 stages of `scripts/check_ci_parity.sh`, `cargo fmt --check`, all-feature `clippy -D warnings`, `RUSTDOCFLAGS=-D warnings cargo doc`, `37/37` Core Lean 4 models (`0` escapes), and bare-venv `python3 -m venv --without-pip` unittest suite all green. |
| **Rule 2 — Review-gate: sign-off for subtractions** | **`VERIFIED_PASS`** | `0` user-facing presets, goals, CLI commands, or test assertions weakened or deleted; additive mobile C-ABI (`137` symbols), `40` sealed benchmarks, and `FunctionGemma v5.1` retained when `v5.2` 4-bit MXFP4 missed 1 refusal arm. |
| **Rule 3 — Honest status over optimistic success** | **`VERIFIED_PASS`** | `swpass-v1` enforces Lean `FMC5` (`honest_green_badge=True` ONLY on `2` `VerifiedFullAuto` passports; `24` `SandboxedDraftOnly` gated behind 1-tap Warden Airlock; `3` `QuarantinedFallback` BLOCKED including `lfm3-1.7b` & `lfm3-omni-2b`); `Mehhta/rf_classify` HTTP 401 honestly held (`load_permitted=False`). |
| **Rule 4 — Measured, not estimated** | **`VERIFIED_PASS`** | Corpus token accounting uses `crate::token_count` 1.10x code-calibrated BPE (`484,502,231` tokens across `60` corpora); Calm-Launch bundle measured to the exact byte (`242,920,372 B` / `231.67 MiB`); all pinned GGUF/CACT/ONNX/LoRA weights streaming SHA-256 measured. |
| **Rule 5 — Sweep the bug class, not the file** | **`VERIFIED_PASS`** | Untrusted physical/sensory input fencing swept across OCR (`<UNTRUSTED_VISION_OCR>`), STT (`<UNTRUSTED_AUDIO_TRANSCRIPT>`), BLE (`<UNTRUSTED_BLE_ADV>`), and NFC (`<UNTRUSTED_NFC_NDEF>`); C99 FFI swept across `137` headers/Rust exports; git tree swept across `3,028` files (`0` binaries, `0` secrets). |
| **Rule 6 — Window placement: stay inside visible region** | **`VERIFIED_PASS`** | Zero `wmctrl`/`xdotool` desktop window mutations performed; all BrowserStack App Automate runs execute remotely with `concurrency <= 2` and local PNG rendering uses pure in-memory stdlib `bytearray` buffers. |

## 3. BrowserStack Physical-Device Verification Ledger (`0 B` Cloud Egress)

- **Provenance:** `live_brain_summaries` · **Total Verified Device Sessions:** **`74/74 PASS`** · **Frame-Audited Screenshots:** **`421`** · **Ambient Cloud Egress:** **`0 B` across 100% of passing physical devices**

| Suite / Wave | Trust State | Devices | Screenshots | Cloud Egress | Sample Build IDs | Verified Physical Silicon |
|---|---|---:|---:|---:|---|---|
| **Dynamic Browserstack Wave18 Hardened Control Plane Physical-Device Verification** | `live_real_device_verified` | **`4/4 PASS`** | `24` | **`0 B`** | `65d673bcaf, 5a37b3262b, e994e2cf9e` | Google Pixel 9 Pro-15.0, Samsung Galaxy Tab A9 Plus-14.0, iPhone 16 Pro-18, iPad Air 13 2025-18 |
| **Dynamic Browserstack Wave17 Composable Components Physical-Device Verification** | `live_real_device_verified` | **`4/4 PASS`** | `24` | **`0 B`** | `9fd9e867fb, 42764c6076, b66a34b0f9` | Google Pixel 9 Pro-15.0, Samsung Galaxy Tab A9 Plus-14.0, iPhone 16 Pro-18, iPad Air 13 2025-18 |
| **Dynamic Browserstack Wave16 Sovereign Lan Mesh Physical-Device Verification** | `live_real_device_verified` | **`4/4 PASS`** | `24` | **`0 B`** | `0cfd206fbe, b76e2a3fc5, a6d422684c` | Google Pixel 9 Pro-15.0, Samsung Galaxy Tab A9 Plus-14.0, iPhone 16 Pro-18, iPad Air 13 2025-18 |
| **Dynamic Browserstack Wave15 Phi Policy Meta Agent Physical-Device Verification** | `live_real_device_verified` | **`4/4 PASS`** | `24` | **`0 B`** | `77cbe54cb8, 86bd73abc5, 2d76509206` | Google Pixel 9 Pro-15.0, Samsung Galaxy Tab A9 Plus-14.0, iPhone 16 Pro-18, iPad Air 13 2025-18 |
| **Dynamic Browserstack Wave14 Swipe Arcade And Top Charts Physical-Device Verification** | `live_real_device_verified` | **`6/6 PASS`** | `60` | **`0 B`** | `00f730c72f, 687de59013, 6f992eb364` | Google Pixel 9 Pro-15.0, Samsung Galaxy S24 Ultra-14.0, Samsung Galaxy Tab A9 Plus-14.0, iPhone 16 Pro-18, iPhone 16e-18 |
| **Wave 13 Zero-Config Endpoint Enablement, Kaleido Color E-Ink Day/Night & Nano Banana Kinetic Wait-Screens** | `live_real_device_verified` | **`8/8 PASS`** | `92` | **`0 B`** | `774599504a, d49f48f0da, 1bbe750659` | Samsung Galaxy S21-12.0, Google Pixel 9 Pro-15.0, Samsung Galaxy S24 Ultra-14.0, Samsung Galaxy Tab A9 Plus-14.0, iPhone 16e-18 |
| **Wave 11 Top-5 Frontier Micro-Apps, dg5 Low-RAM TurboQuant & SWPQP1 10-QR** | `live_real_device_verified` | **`6/6 PASS`** | `22` | **`0 B`** | `df79580153, 429f1302ae, 5f25dd7561` | Samsung Galaxy S22-12.0, Google Pixel 9 Pro-15.0, Samsung Galaxy Tab A9 Plus-14.0, Samsung Galaxy S21-12.0, iPhone 16e-18 |
| **Invisible-Forces Multi-Sensor Navigation & Smart/Forgiving Coach** | `live_real_device_verified` | **`4/4 PASS`** | `18` | **`0 B`** | `ddaef98481, fe358cde57` | Google Pixel 9 Pro-15.0, Samsung Galaxy S25 Ultra-15.0, iPhone 16 Pro-18, iPhone 16e-18 |
| **Wave 10 Before/After Pixel & Silicon Polish Verification** | `live_real_device_verified` | **`4/4 PASS`** | `33` | **`0 B`** | `94592027e5, c9e6a23e36` | Google Pixel 10 Pro-16.0, Samsung Galaxy S25 Ultra-15.0, iPad Air 13 2025-18, iPhone 16e-18 |
| **Wave 9 Artistic 6-Canvas Flowy Gallery, Fox Wax Seal & 16x6 Fresh Styles** | `live_real_device_verified` | **`6/6 PASS`** | `56` | **`0 B`** | `042d6f2f03, 850748d15b, 25d7a873a7` | iPhone 16e-18, iPhone 16 Pro Max-18, iPad Air 13 2025-18, Google Pixel 10 Pro-16.0, Samsung Galaxy S25 Ultra-15.0 |
| **Qwen4-35B-A3B MoE Cross-Silicon Flash mmap LRU vs Paired LAN Benchmark** | `live_real_device_measured` | **`8/8 PASS`** | `8` | **`0 B`** | `78aa483925, ba5a058ec2, 8491285dc8` | Google Pixel 10 Pro-16.0, Samsung Galaxy S25 Ultra-15.0, Samsung Galaxy Tab S10 Plus-15.0, Motorola Moto G71 5G-11.0, iPhone 16 Pro Max-18 |
| **Wave 7 10-Studios Visual + Real-World no-network / Zurich GPS / 2G-4G** | `live_realworld_verified` | **`16/16 PASS`** | `36` | **`0 B`** | `4746db0153, 49015e4d0c, f20c25c736` | Pixel 9 Pro, S26 Ultra, OnePlus 12R, Tab S12+ (17), iPhone 16 Pro Max, iPad Air 13 |

## 4. What Ships in `release/v0.9.17-mobile`

1. **Formal Proof Closure (`37` Core Lean 4 Models, `1929` Theorems, `0` Proof Escapes):** Constructive machine-checked bounds covering task/resource FSMs, UI WCAG contrast, `DH2` 4-bit KV honesty, `HWI1` RAM/thermal preflight, `ML-KEM-768`/`ML-DSA-65` wallet & `SWPQP1` selective-disclosure public proofs, `QatHawqMoEResidencyBounds`, `LoopedTransformerBounds`, `FaultyModelContainment` (`FMC1`/`FMC5`), `DeviceGymRewardSoundness`, `DatasetEnrichmentSoundness`, `SingularityProgressionBounds`, `InvisibleForcesSensorSafetyBounds`, and `FrontierMicroAppAndModelSlotBounds` (`formal_tree_sha256 = 1d2c54e7b09ea80606eaa937...`).
2. **Crash-Safe Pure-Rust Mobile Core & C99 FFI (`137` `sw_mobile_*` Exports, `16 KB` ELF Page-Aligned):** Byte-identical `selfware_mobile.h` and `c_selfware_mobile.h` (`sha256 = 1f75182c504e4be0e1f8f5f1...`) with `1:1` Rust `ffi.rs` parity, AES-256-GCM Secure Enclave / StrongBox vault encryption, NIST FIPS 203/204 PQ identity, `SWQR1` 10-QR offline verifier, Invisible-Forces RX-only sensor engine, Smart & Forgiving Coach (`<= 32`-entry Undo + `L3_BURNABLE` RAM threads), and Top-5 Frontier Micro-Apps.
3. **Calm-Launch `231.67 MiB <= 250.00 MiB` Default Bundle & `swpass-v1` Safety Passports:** Byte-exact cold-install budget (`242,920,372 B`, `+18.33 MiB` headroom), `26` Rank-8 BF16 LoRA packs (`97.93%–98.27%` `b08`-orthogonal `@ alpha*=0.4278`), `Ouro-1.4B-Thinking-Sovereign-v1` (`24L x 4`, `24/24` across `L=1/2/4`), and `29` self-verifying `swpass-v1` passports strictly isolating `VerifiedFullAuto` (`2`), `SandboxedDraftOnly` (`24`), and `QuarantinedFallback` (`3` BLOCKED).
4. **50-Dataset Synthetic Corpus (`1,066,664` SFT, `19,220` DPO, `16,668` GRPO, `484.50M` BPE Tokens) & `80/80` AST Function Coverage:** `100%` of `80` Selfware CLI/Tools/Governance/SWL/Mobile-FFI units `WELL_COVERED` (`0` gaps, `0` leaks across `40` sealed benchmarks / `2,036` rows).
5. **Repository Hygiene & Supply-Chain Integrity:** `0` tracked binary weights/APKs/IPAs/shared-objects and `0` leaked BrowserStack or API credentials across `3,028` tracked files.

## 5. Reproducible Verification & PR Pre-Merge Checklist

```bash
# 1. Regenerate & verify v0.9.17 sovereign release manifest, HF cards, PR changelog & PNG scorecard
python3 scripts/build_v0917_release_bundle_and_pr_readiness.py --json-stdout

# 2. Run bare-venv stdlib unit test suite (including clean-CI --no-cache & fail-closed negative tests)
python3 -m unittest scripts/tests/test_build_v0917_release_bundle_and_pr_readiness.py -v

# 3. Run full 7-stage hermetic CI parity before push (AGENTS.md Rule 1)
scripts/check_ci_parity.sh HEAD
```

- [x] `RG01`: All `formal/*.lean` models elaborate with `0` proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`, `unsafe`).
- [x] `RG02`: Calm-Launch bundle `<= 250.00 MiB` (`231.67 MiB`), `DH2` 4-bit KV floor, and RX-only DSP policy verified.
- [x] `RG03`: `100%` of `swpass-v1` safety passports pass HMAC-SHA256 & Lean `FMC5` anti-forgery (`QuarantinedFallback` models blocked).
- [x] `RG04`: `selfware_mobile.h` and `c_selfware_mobile.h` byte-identical and `1:1` with `crates/selfware-mobile/src/ffi.rs`.
- [x] `RG05`–`RG06`: All sealed benchmarks SHA-256 pinned, `>= 33.3%` safety-anchor floor satisfied, `80/80` AST units `WELL_COVERED`, `0` leaks.
- [x] `RG07`–`RG08`: `0` tracked `.gguf`/`.safetensors`/`.apk`/`.ipa`/`.so` binaries and `0` leaked credentials in git.
- [x] `RG09`: Physical-device BrowserStack Android & iOS verification receipts attached with `0 B` cloud egress.
- [ ] Final human reviewer sign-off on PR `release/v0.9.17-mobile -> main` (`AGENTS.md` Rule 2).
