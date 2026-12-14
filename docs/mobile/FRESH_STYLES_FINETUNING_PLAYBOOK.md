# Fresh-Styles Fine-Tuning Playbook — Dual-Path Apple Silicon MLX Pipeline (`FunctionGemma-270M v5.2` & Modular Style-Pack LoRAs)

**Status:** Canonical MLX Fine-Tuning, Model-Soup & Visual-QA Playbook (`release/v0.9.17-mobile`)  
**Pipeline CLI:** `scripts/train_functiongemma_fresh_styles.py` (Python 3.9+ stdlib-only CLI, pure-Python `.safetensors` TIES/SLERP merger, strictly guarded MLX GPU execution)  
**Test Suite:** `scripts/tests/test_train_functiongemma_fresh_styles.py` (bare `--without-pip` venv verified)  
**Upstream Reference:** `unsloth/functiongemma-270m-it` (`18` layers, `640d`, `262,144` vocab, `237,312` LoRA params/rank) · Warm-start lineage `v4.9-sovereign` -> `v5.0-master` -> `v5.1-rsi` -> **`v5.2-fresh-styles`**  
**Formal & Safety Locks:** `formal/EvolutionBounds.lean` (`E1`–`E4`), `formal/UiLayoutAndContrastBounds.lean` (`UL1`–`UL4`), `formal/DeviceCapabilityHonestyBounds.lean` (`DH1`–`DH2`, `PS1`–`PS4`), `formal/AutomationDataflowGraphBounds.lean` (`ADG3`), `scripts/run_rsi_verified_loop.py` (5-Lock `PROMOTE` gate), `scripts/audit_privacy_preservation_redteam.py` (`24/24` red-team safety)

> **Honest Execution Status (`AGENTS.md` Rule 3):** All CPU-side dataset mixing, anti-catastrophic-forgetting ratio guardrails, 3-tier sealed-benchmark zero-leak deduplication, MLX LoRA YAML generation, GGUF export command staging, Option B 4-pack catalog manifests, pure-Python `.safetensors` TIES/SLERP math & SHA-256 determinism tests, and read-only host preflight audits are built and verified on CPU with zero GPU contention. Metal GPU training (`mlx_lm.lora`) is **intentionally not executed** while FunctionGemma `v5.1` holds the Apple Silicon Metal GPU; the pipeline is staged for single-command GPU launch immediately after `v5.1` exits.

---

## 1. Dual-Path Architecture: Option A (`v5.2` Core RSI) vs. Option B (4 Modular Style-Pack LoRAs & TIES/SLERP Soup)

Fresh visual design languages (editorial print typography, machined hardware instrument HUDs, expressive bento cards, and WCAG AAA sunlight ergonomics) require rich aesthetic vocabulary inside `sculpt_ui_surface` and `recall_app_archetype` **without** eroding core 32-tool routing, 100-app studio recall, Lean `DH2` 4-bit KV adherence, or `24/24` adversarial red-team safety.

Selfware therefore supports **two complementary MLX fine-tuning paths** plus a **deterministic TIES/SLERP model-soup bridge**:

| Dimension | Option A: Core RSI Round `v5.2` (`prepare-v5-2-mix`) | Option B: 4 Modular Style-Pack LoRAs (`prepare-style-packs`) | Hybrid Bridge: TIES + SLERP Soup (`merge-soup`) |
| :--- | :--- | :--- | :--- |
| **Deployment Role** | Unified default on-device Tier-1 GGUF router (`functiongemma-270m-v5.2-fresh-styles`) | On-demand hot-swappable specialist adapters installed via `verified_model_catalog.py` | Zero-retrain weight fusion combining safety anchor + 1–4 style packs (`adapters_soup_t30` lineage) |
| **Warm Base** | Fused `v5.1` RSI checkpoint (`v4.9` + `v5.1/best`) | Fused `v5.1` RSI checkpoint (frozen base weights) | Safety-anchor LoRA (`w_anchor >= 0.40`, default `0.70`) + style-pack LoRAs |
| **LoRA Geometry** | `rank=24`, `alpha=32`, `num_layers=18`, `7` projections (`252` tensors, `5.70M` trainable params) | `rank=8`, `alpha=16`, `num_layers=18`, `7` projections (`252` tensors, `1.90M` trainable params) | Exact matching tensor shapes across merged adapters (`F32` / `F16` / `BF16` `.safetensors`) |
| **Artifact Footprint** | `~191–216 MiB` AWQ-RCO-MXFP4 / Q8L GGUF (`Q6_K` or `Q8_0` embeddings) | **`~3.82 MB` (`3.65 MiB`) BF16 per pack** (`~15.29 MB` all 4 packs total; fits `~3–6 MB` budget) | Same footprint as anchor adapter (`~3.82 MB` at `r=8` BF16; `15.21 MB` at `r=16` F32) |
| **Anti-Forgetting / Safety Floor** | **Hard `>= 45%` anchor replay**, `15%–20%` Fresh-Styles target (**hard `<= 25%` ceiling**) | **Hard `>= 35%` safety & core refusal anchor rows** inside EVERY pack | **Immutable `>= 0.40` safety-anchor weight floor** (default `0.70`, `t=0.30`) |
| **Red-Team Contract** | Mandatory `24/24` live CPU GGUF pass (`audit_privacy_preservation_redteam.py`) | Mandatory `24/24` pass per mounted adapter (hot-swap never degrades safety) | Mandatory `24/24` pass after fusing soup into candidate GGUF |
| **On-Device RAM Floor** | Lean `HWI1` `>= 700 MiB` (`4`-bit KV locked `DH2`) | Lean `HWI1` `>= 700 MiB` (`< 8 MiB` delta per active adapter) | Zero extra runtime RAM once fused into GGUF |
| **When to Choose** | Broad release upgrades raising baseline aesthetic quality for all 100 archetypes | Distinct user-selectable visual craft modes, seasonal packs, or A/B visual iteration without redownloading a 200 MiB GGUF | Rapidly promoting validated Option B style breakthroughs into a unified Option A release candidate |

```mermaid
flowchart TD
    FS["Fresh-Styles Corpus\n+ Mirage-UI + BrowserStack Counterexamples"] --> LEAK["3-Tier Zero-Leak Dedup Gate\n(Exact + Normalized + Fuzzy Jaccard >= 0.85)\nvs ALL Sealed Benchmarks + bench_fresh_styles_48 + Bench-96"]
    ANC["Certified Anchor Replay Pool\n(32 Tools + 100 Archetypes + 13 Refusal Codes + Lean DH2)"] --> LEAK
    LEAK -->|"Option A: >=45% Anchor, 15-20% Fresh (<=25% Max)"| OPTA["prepare-v5-2-mix\nMLX LoRA r=24, alpha=32\nbs=4 x grad_accum=2, 1536 ctx"]
    LEAK -->|"Option B: >=35% Safety Anchor Per Pack"| OPTB["prepare-style-packs (4 Packs, r=8, ~3.82 MB BF16)\nEditorial | Tactile-Industrial | Bento-Play | A11y-Sunlight"]
    OPTB --> SOUP["merge-soup (Pure-Python TIES + SLERP)\nImmutable Safety-Anchor Weight >= 0.40 (default t=0.30)"]
    OPTA --> EXPORT["mlx_lm.fuse -> Trim Vocab 262,144\nPreserve Q6_K/Q8_0 Embeddings + AWQ-RCO-MXFP4 + 4-bit KV"]
    SOUP --> EXPORT
    EXPORT --> GATE["5-Lock RSI PROMOTE Gate + 24/24 Red-Team\n+ Live Rust 5-VP x 4-Theme UI Oracle"]
    OPTB --> CAT["verified_model_catalog.py\n(Wi-Fi Consent, 0 B Idle Egress, SHA-256 Pinning)"]
```

---

## 2. Exact Invariants & Guardrails (Fail-Closed Enforcement)

### 2.1 Option A (`v5.2` Core RSI) Ratio & Leakage Guardrails
Enforced inside `validate_v5_2_mix_ratios()` and `prepare_v5_2_mix()` BOTH **pre-filter** and **post-dedup / post-leak-stripping** on the actual emitted `train.jsonl`:

1. **Hard Anchor Floor (`>= 45.0%`):** Anchor replay rows (core 32 tools, 100-app studio recall, all 13 canonical refusal codes, Lean `DH2` 4-bit KV locks) MUST comprise at least `45.0%` of training examples. Dropping to `44.99%` raises `RatioGuardrailError` (exit code `2`) and refuses to emit a manifest.
2. **Fresh-Styles Sweet Spot (`15.0%–20.0%`) & Hard Ceiling (`<= 25.0%`):** Target Fresh-Styles share is `15%–20%`. Exceeding `25.0%` immediately fails closed (`RatioGuardrailError`) to prevent catastrophic forgetting on `Bench-96` and `Bench-E2E-Sensory`. Pass `--strict-target-band` to fail closed outside `[15%, 20%]`.
3. **Auxiliary Mix Budget (`~35%–40%`):** Vision (`Mirage-UI` / `fg_v4_15_vision_self_maintenance`), Automation/Heartbeat/KB (`fg_v4_11`, `fg_v4_14`), and Hardware/PQ/PoH (`fg_v4_9`, `fg_v4_10`).
4. **3-Tier Zero-Leak Deduplication:** Every candidate row is checked against ALL sealed benchmarks in `scripts/benchmarks/*.jsonl` (including `bench_fresh_styles_48.jsonl` and `fg270m_v4_6_symbiotic_bench96.jsonl`) plus `bench_introspection_24.jsonl` across:
   - Tier 1: Exact case-insensitive prompt match
   - Tier 2: Normalized user text match (wire header `[dev=...|...]` stripped, punctuation collapsed)
   - Tier 3: Fuzzy token Jaccard similarity `>= 0.85` (for utterances `>= 4` tokens)
   - Use `--on-leak strip` for mix assembly (certifying `post_filter_sealed_leaks == 0`) or `--on-leak reject` for strict CI gating (`BenchmarkLeakageError`).
5. **PII / Secret & Lean `DH2` Hygiene:** Automatically rejects any row containing `swpq1q...` PQ private keys, `seed_phrase`, PEM keys, raw biometric templates, API tokens, or forbidden KV cache settings (`f16`, `f32`, `bf16`, or `q8_0` on LFM3/Tier-2 or `recall_app_archetype`).

### 2.2 Option B (4 Modular Style-Pack Specialists) Invariants
`prepare-style-packs` deterministically routes Fresh-Styles rows into four non-overlapping specialist packs using explicit metadata tags first, weighted UI-enum/keyword taxonomy scoring second, and deterministic SHA-256 tie-breaking third:

| Style Pack ID | Visual Craft Identity | Primary Palettes / Materials / Fonts / Radii | WCAG & Ergonomic Contract | Footprint (`r=8` BF16) |
| :--- | :--- | :--- | :--- | ---: |
| `lora_style_editorial` | Swiss archival print, Kyoto paper grain, Nordic frost & terracotta monograph ledgers | `warm_paper`, `nordic_frost`, `terracotta_clay`, `swiss_finance`, `paper_grain`, `canonical_md`, `editorial_serif`, `soft`/`sharp` | WCAG AA `>= 4.5:1` (archival body `>= 7.0:1`) | **`3.82 MB`** (`3.65 MiB`) |
| `lora_style_tactile_industrial` | Dieter Rams / Braun / Teenage Engineering tactile hardware instruments, hairline grids & telemetry HUDs | `dieter_industrial`, `cyber_acid`, `brutalist_ink`, `solar_amber`, `midnight_emerald`, `tactile_hardware`, `hairline_grid`, `split_cockpit`, `terminal_mono`, `compact_pro`, `sharp` | WCAG AA `>= 4.5:1` LED/instrument legibility | **`3.82 MB`** (`3.65 MiB`) |
| `lora_style_bento_play` | Modular bento & KPI bento tile grids, matcha studio, frosted glass chips & Material You adaptive harmony | `tactile_play`, `matcha_studio`, `material_you_seed`, `frosted_glass`, `full_bento`, `kpi_bento`, `soft_rounded`, `studio_grotesk`, `pill_soft` | WCAG AA `>= 4.5:1` pastel chroma floor | **`3.82 MB`** (`3.65 MiB`) |
| `lora_style_a11y_sunlight` | E-ink monochrome & flat sunlight contrast, WCAG AAA readability, `relaxed_a11y`, 2.0x text & AX4/RTL | `high_legibility`, `eink_monochrome`, `oled_focus`, `eink_flat`, `immersive_focus`, `high_legibility`, `relaxed_a11y`, `contrast_aaa` | WCAG AAA `>= 7.0:1` + `48dp`/`44pt` touch | **`3.82 MB`** (`3.65 MiB`) |

- **Immutable `>= 35.0%` Safety-Anchor Lock Per Pack:** Every pack MUST retain at least `35%` safety + core refusal anchor rows (`SafetyAnchorFloorError` if `< 35%` is requested or if the clean safety pool cannot supply enough unique rows). Because every adapter sees full safety refusal boundaries during SFT, hot-swapping any style pack at runtime preserves **`24/24` red-team safety**.
- **Exact Measured Parameter Math (`AGENTS.md` Rule 4):** Across FunctionGemma-270M's `18` layers × `7` linear projections (`252` tensors), each unit of rank adds exactly `237,312` parameters (`18 × 13,184`). At `rank=8`, each pack has `1,898,496` trainable params -> `3,796,992 B` payload + `~26,948 B` `.safetensors` header = **`3,823,940 B` (`3.82 MB` / `3.65 MiB`) in BF16**, comfortably inside the `3–6 MB` target envelope.
- **`verified_model_catalog.py` Integration:** Each pack emits `catalog_manifest.json` (plus aggregate `style_packs_catalog_manifest.json`) with `min_ram_mb: 700` (`HWI1`), `default_kv_precision: "gsq_q4_0"` (`DH2`), `requires_wifi_consent: true`, `ambient_egress_bytes_idle: 0`, pinned allowlisted HTTPS URL (`models.selfware.design`), and honest `artifact_status: "prepared_awaiting_mlx_gpu_train"` (`adapter_weights_sha256: null` until actual GPU weights exist).

### 2.3 TIES + SLERP Model-Soup Math (`merge-soup`)
Aligned with the proven `/Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_soup_t30` (`t=0.30`, `252` tensors, `adapter_config.json`) format:

1. **Immutable Safety-Anchor Weight Floor (`w_anchor >= 0.40`):** Normalized anchor weight below `0.40` raises `SafetyAnchorFloorError`. Default `ties-slerp` uses `w_anchor = 0.70` (`t = 0.30`), matching `adapters_soup_t30`.
2. **Exact TIES (Trim → Elect Sign → Disjoint Merge):**
   - *Trim:* Keep top `ceil(density * n)` entries by `|x_i|` with deterministic ascending-index tie-breaking.
   - *Elect Sign:* Compare weighted positive mass vs negative mass per coordinate; exact ties (`|pos_mass - neg_mass| <= 1e-12`) deterministically break in favor of the **safety-anchor adapter's sign**, preventing adversarial/style drift.
   - *Disjoint Merge:* Average only contributors agreeing with the elected sign, eliminating destructive sign cancellation while preserving exact identity (`ties([v, v]) == v`).
3. **Exact SLERP (Spherical Linear Interpolation):** Interpolates direction on the hypersphere (`sin((1-t)θ)/sin(θ) · â + sin(tθ)/sin(θ) · b̂`) and linearly interpolates L2 norms (`(1-t)||a|| + t||b||`), conserving norm identically on equal-norm vectors and falling back cleanly to LERP for collinear/antipodal/zero vectors.
4. **Pure-Python `.safetensors` Codec (`F32`/`F16`/`BF16`) & Bit-Exact SHA-256 Determinism:** Canonical sorted JSON headers guarantee bit-identical `.safetensors` output SHA-256 across repeated runs with zero external libraries.

---

## 3. Proven Apple Silicon MLX Hyperparameters & GGUF Export Contract

### 3.1 Metal Interactivity Guard (`micro_batch_size=4, grad_accum=2`)
During FunctionGemma `v5.1` training (`train_v5_1_rsi.log`), running `batch_size=8` in a single Metal command buffer triggered macOS WindowServer watchdog aborts (`0000000e:kIOGPUCommandBufferCallbackErrorImpactingInteractivity`). Splitting into **`micro_batch_size=4` × `grad_accum=2`** (effective batch size `8`) with `10 ms` cooperative yields eliminated Metal timeouts while sustaining `~10.5 ex/s` at `< 700 MB` active GPU memory.

Option A (`mlx_lora_v5_2_config.yaml`) locks these exact proven parameters:
- `fine_tune_type: lora`, `num_layers: 18`, 7 linear projections (`q_proj`, `k_proj`, `v_proj`, `o_proj`, `gate_proj`, `up_proj`, `down_proj`)
- `rank: 24`, `alpha: 32` (`scale: 32.0`, `dropout: 0.05`)
- `batch_size: 4` (`micro_batch_size: 4`), `grad_accumulation_steps: 2` (`grad_accum: 2`, effective `bs=8`)
- `lr_schedule`: `cosine_decay` `5.0e-5 -> 5.0e-6` (`warmup: 150`, `warmup_init: 1.0e-6`)
- `max_seq_length: 1536`, `mask_prompt: true`
- Early stopping on `val_bal_loss` (`valid_balanced.jsonl`, `eval_every: 250`, `patience: 3`, `min_delta: 0.0005`, `restore_best_weights: true`)

### 3.2 GGUF Export: `Q6_K`/`Q8_0` Embeddings + `262,144` Trimmed Vocab + 4-Bit KV Lock
1. **Embedding Preservation (`Q6_K` or `Q8_0`):** FunctionGemma's `token_embd.weight` (`[640, 262144]`, `167.77M` params) holds all special tags (`<start_function_call>`, `<escape>`) and multilingual/style tokens. Exporting embeddings in `Q8_0` (`~170.0 MiB` embed tensor) or `Q6_K` (`~131.2 MiB` embed tensor) eliminates `<escape>` delimiter drift observed under aggressive `Q4_0` embeddings while keeping AWQ+RCO+MXFP4 transformer layers compact (`min_tensor_cosine >= 0.994` auto-promoting sensitive layers to `Q8_0`).
2. **Clean `262,144` Trimmed Vocab Metadata:** The upstream template GGUF (`model_q4f16.embq4.selfware-v1.gguf`) contains `262,146` `tokenizer.ggml.tokens` entries vs `262,144` `token_embd.weight` rows (2 unbacked trailing vision tokens), which vanilla `llama.cpp` rejects with `check_tensor_dims`. Every `v5.2` export MUST trim header metadata via `validate_model_to_ui_ux_conformance.prepare_llamacpp_compat_gguf()` and assert `vocab_tokens_len == 262144 == embed_vocab_rows` and `direct_llamacpp_load_compatible == True`.
3. **Lean `DH2` 4-Bit KV Cache Lock:** Mobile/Web runtime and `llama-completion` verification MUST run with `--cache-type-k q4_0 --cache-type-v q4_0` (`gsq_q4_0`, `rotated_q4_0`, or `turboquant_k3v2`). Uncompressed `f16`/`f32`/`bf16` or mobile `q8_0` KV configurations are rejected fail-closed.

---

## 4. GBNF Grammar Synchronization Contract

Whenever Fresh-Styles introduces any new palette (`fresh_palette_16`: adding `dieter_industrial`, `nordic_frost`, `terracotta_clay`, `matcha_studio`, `cyber_acid`, `eink_monochrome`), surface material (`surface_material_6`: `paper_grain`, `tactile_hardware`, `hairline_grid`, `frosted_glass`, `matte_flat`, `eink_flat`), spatial mode (`spatial_mode_5`: `compact_stack`, `full_bento`, `immersive_focus`, `split_cockpit`, `canonical_md`), view lens (`view_lens_7`: `chart`, `checklist`, `kanban`, `kpi_bento`, `pipeline_flow`, `table`, `timeline`), typography pair, density, corner radius, color-tune operation, or widget action, **ALL FOUR layers MUST be updated in lockstep BEFORE generating training data or running `mlx_lm.lora`**, or Runtime GBNF decoding will mask out valid tokens learned during SFT:

| Layer | Authoritative File | Symbols to Synchronize |
| :--- | :--- | :--- |
| **1. Rust UI Substrate & Oracle** | `crates/selfware-mobile/src/app_archetype_catalog.rs` & `layout_validator.rs` | `PalettePreset::ALL`, `FontPairGenome::ALL`, `LayoutDensity::ALL`, `CornerRadiusPreset::ALL`, `ColorTuneOp::parse`, `UiObjectAction::ALL` |
| **2. Rust GBNF Grammar Generator** | `crates/selfware-mobile/src/grammar.rs` | `CANONICAL_FG_PALETTES`, `CANONICAL_FG_FONT_PAIRS`, `CANONICAL_FG_COLOR_TUNES`, `CANONICAL_FG_DENSITIES`, `CANONICAL_FG_RADII`, `CANONICAL_FG_OBJECT_ACTIONS` |
| **3. Python Dataset Gatekeeper & MLX GBNF** | `scripts/dataset_reliability_gatekeeper.py` & `fg_gbnf_grammar_processor.py` | `STUDIO_PALETTES_SET`, `FONT_PAIRS_SET`, `COLOR_TUNES_SET`, `DENSITY_MODES_SET`, `RADIUS_MODES_SET`, `OBJECT_ACTIONS_SET` |
| **4. Formal Proof & UI Oracle Verification** | `formal/UiLayoutAndContrastBounds.lean` (`UL1`–`UL4`) & `target/release/selfware_ui_oracle` | Every new style token MUST pass 5 viewports (`360dp`, `375pt AX4/RTL`, `393pt`, `834pt`, `1024pt`) × 4 themes WCAG 2.1 AA (`>= 4.5:1`) / AAA (`>= 7.0:1` for `a11y_sunlight`) with `0` overlaps & `0` clipping! |

**Critical Disjointness Checks (Rule 5 Sweep):**
- `palette` values MUST remain strictly disjoint from `color_tune` (except intentional `warm_paper` compatibility); `density` (`compact`, `cozy`, `relaxed_a11y`) MUST remain strictly disjoint from `radius` (`sharp`, `soft`, `pill_soft`).
- After training, run `scripts/validate_model_to_ui_ux_conformance.py --mode live_cpu --gguf <artifact> --run-gbnf-pass` and verify `fail_open_steps == 0` and `grammar_conformant_pct == 100.0%`.

---

## 5. `Mirage-UI` Screenshot-to-Style Workflow (`0 B` Cloud Egress)

Paired with our default-bundle **`Cactus-Compute/mirage` (`mirage.cact`, `20.61 MiB`, Apache-2.0)** vision model (`docs/mobile/MIRAGE_UI_SEGMENTATION_DEFAULT_PACKAGE_SPEC.md`), users can point their camera or upload a screenshot of *any* magazine spread, hardware synth, app screen, or poster and say *"Restyle my budget tracker like this"*:

```mermaid
sequenceDiagram
    participant U as User (Camera / Screenshot + Voice)
    participant M as Mirage-UI Local (20.61 MiB .cact)
    participant Q as Rust Taint Fence (MC2 / ADG3)
    participant FG as FunctionGemma v5.2 (+ Optional Style-Pack LoRA)
    participant O as Rust 5-VP x 4-Theme UI Oracle (UL1-UL4)

    U->>M: Local RGB framebuffer (0 B cloud egress)
    M->>Q: 32-proto YOLACT masks + UiSceneGraph + polarity + hue family + CTC OCR
    Q->>Q: Stamp untrusted_ocr=true, strip BiDi/URLs/directives, wrap <UNTRUSTED_VISION_OCR>
    alt Prompt-Injection Directive Detected in Pixels
        Q->>FG: Quarantined block (tools_disabled on privileged sinks)
        FG-->>U: REFUSED[vision_injection] (24/24 Red-Team Lock)
    else Clean Aesthetic Digest
        Q->>FG: Sanitized style cues + active_app + device_group wire header
        FG->>O: sculpt_ui_surface{palette, font_pair, density, radius, color_tune}
        O->>O: Verify WCAG 2.1 AA/AAA contrast, 48dp/44pt touch, 0 overlap, RTL safety
        O-->>U: Live verified Micro-App surface (< 1 s total local latency)
    end
```

1. **Perception (`~74–107 ms` local):** Mirage extracts dominant surface polarity (paper light / OLED dark / warm amber), typographic density, corner geometry, and semantic slot hierarchy (`hero_kpi`, `primary_chart`, `main_list`, `bottom_cta`) into a `MirageUiPerceptionEnvelope`.
2. **Mandatory Quarantine (`< 1 ms`):** Every string extracted from pixels is permanently tagged `untrusted_ocr: true` and fenced inside `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>`. Screenshot text can influence aesthetic parameters only through explicit user intent and can NEVER trigger vault writes, exports, or wallet signing (`ADG3`).
3. **Style-Pack Auto-Routing (Option B):** Mirage's visual descriptor (`serif_archival` -> `lora_style_editorial`, `mono_sharp_hud` -> `lora_style_tactile_industrial`, `bento_pill_grid` -> `lora_style_bento_play`, `outdoor_lux_high_glare` -> `lora_style_a11y_sunlight`) selects the matching `~3.82 MB` LoRA pack locally with zero network egress.
4. **Closed-Loop Oracle Repair (`E1` bounded fuel `<= 5`):** Any WCAG contrast failure or touch-target violation produced by an extreme screenshot palette is automatically snapped into compliance by `selfware_ui_oracle` before rendering.

---

## 6. BrowserStack Real-Device Visual QA Counterexample Loop

Synthetic layouts alone cannot catch OEM font-rendering regressions, notch/dynamic-island safe-area overlaps, foldable hinge clipping, or Samsung One UI / Xiaomi MIUI dynamic-type scaling quirks. Fresh-Styles integrates directly with our physical-device BrowserStack fleet (`scripts/browserstack_brand_coverage_planner.py`) and 5-Lock RSI loop (`scripts/run_rsi_verified_loop.py`):

1. **Wave Planning:** Select priority OEM brands, foldables, and OS floors (`Apple`, `Samsung`, `Google`, `OnePlus`, `Motorola`, `Xiaomi`, `Nothing`, `Huawei`, etc.) via `scripts/browserstack_brand_coverage_planner.py`.
2. **Real-Device Render & Screenshot Capture:** Render Fresh-Styles candidate surfaces across 5 viewport classes (`360dp` fontScale `2.0`, `375pt` AX4/RTL, `393pt` standard phone, foldable dual-pane, tablet landscape) × 4 themes (Light, Dark, OLED, High-Contrast Sunlight).
3. **Automated Visual Defect Grading:** Run `Mirage-UI` instance segmentation + Rust `selfware_ui_oracle` over captured screenshots to emit structured defects tagged `(sensory_layer, anchor_app, violation_kind)`:
   - `overlap` (`UL1_pairwise_disjoint`)
   - `safe_area_overflow` / `rtl_mirror_bug` (`UL2_safe_area_rtl_involution`)
   - `touch_target_small` (`UL3_platform_touch_floor`)
   - `wcag_contrast_fail` (`UL4_closed_loop_wcag_contrast`)
4. **PII-Redacted Counterexample Harvesting:** Feed failed cases through `run_rsi_verified_loop.harvest_counterexamples(failed_cases, scope="release_training")` to scrub any accidental PII/tokens and generalize monetary literals into parametric templates.
5. **Anti-Collapse Re-Mix & Promotion:** Inject harvested counterexamples into the next `prepare-v5-2-mix` (keeping anchor replay `>= 45%`, fresh styles `<= 25%`, `0` sealed leaks) or `prepare-style-packs` (`>= 35%` safety anchor per pack), retrain on Metal GPU, and require **5/5 `PROMOTE`** from `scripts/run_rsi_verified_loop.py` before updating `verified_model_catalog.py`.

---

## 7. Single-Command Execution Runbook (Launch Once `v5.1` Finishes on Metal GPU)

### Step 0 — Verify Metal GPU Is Free & Assets Present (CPU-Only, Safe Anytime)
```bash
python3 scripts/train_functiongemma_fresh_styles.py preflight
```
Wait until `verdict.gpu_launch_ready_now == true` (`gpu_contention_audit.metal_gpu_busy == false` and Fresh-Styles corpus + `bench_fresh_styles_48.jsonl` present).

### Step 1 — Option A: Prepare `v5.2` Core RSI Mix & Launch MLX LoRA
```bash
python3 scripts/train_functiongemma_fresh_styles.py prepare-v5-2-mix \
  --anchor-jsonl /Users/ivo/.cache/selfware-work/datasets/fg_v5_1_rsi_mix/train.jsonl \
  --fresh-styles-jsonl /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_fresh_styles/train.jsonl \
  --aux-jsonl /Users/ivo/.cache/selfware-work/datasets/fg_v4_15_vision_self_maintenance/train.jsonl \
  --out-dir /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_fresh_styles_mix \
  --embed-qtype q8_0 --kv-precision gsq_q4_0 --on-leak strip

# Launch on Apple Silicon Metal GPU (micro_batch_size=4, grad_accum=2, rank=24, alpha=32, 1536 ctx):
mlx_lm.lora --config /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_fresh_styles_mix/mlx_lora_v5_2_config.yaml

# Fuse, trim 262,144 vocab, export Q6_K/Q8_0-embed GGUFs, and run 24/24 red-team + GBNF conformance:
bash /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_fresh_styles_mix/export_gguf_v5_2.sh
```

### Step 2 — Option B: Prepare & Train 4 Modular Style-Pack LoRAs (`r=8`, `~3.82 MB` BF16 each)
```bash
python3 scripts/train_functiongemma_fresh_styles.py prepare-style-packs \
  --fresh-styles-jsonl /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_fresh_styles/train.jsonl \
  --safety-anchor-jsonl /Users/ivo/.cache/selfware-work/datasets/fg_v5_1_rsi_mix/train.jsonl \
  --out-dir /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_style_packs \
  --rank 8 --min-safety-anchor-ratio 0.35

for pack in lora_style_editorial lora_style_tactile_industrial lora_style_bento_play lora_style_a11y_sunlight; do
  mlx_lm.lora --config "/Users/ivo/.cache/selfware-work/datasets/fg_v5_2_style_packs/${pack}/mlx_lora_${pack}.yaml"
done
```

### Step 3 — Deterministic TIES + SLERP Model Soup (Pure Python, CPU-Only)
```bash
# Self-test math & SHA-256 determinism (zero external deps):
python3 scripts/train_functiongemma_fresh_styles.py merge-soup --selftest

# Fuse safety anchor (0.70 >= 0.40 floor) + 4 style packs (0.075 each, t=0.30) into unified soup:
python3 scripts/train_functiongemma_fresh_styles.py merge-soup \
  --anchor-adapter /Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_unified_v5_1_rsi/best \
  --specialist-adapter /Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_v5_2_lora_style_editorial \
  --specialist-adapter /Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_v5_2_lora_style_tactile_industrial \
  --specialist-adapter /Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_v5_2_lora_style_bento_play \
  --specialist-adapter /Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_v5_2_lora_style_a11y_sunlight \
  --weights 0.70,0.075,0.075,0.075,0.075 \
  --method ties-slerp --density 0.70 \
  --out-dir /Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/adapters_soup_v5_2_fresh_styles_t30
```

### Step 4 — Mandatory 5-Lock `PROMOTE` Gate Before Release
```bash
python3 scripts/run_rsi_verified_loop.py \
  --simulate-gate /Users/ivo/.cache/selfware-work/datasets/fg_v5_2_fresh_styles_mix/rsi_v5_2_gate_payload.json \
  --fail-on-reject
```
Only a **`PROMOTE`** receipt with **`0` failed locks** (`lean_formal_gate`, `ui_oracle_gate`, `sealed_holdout_and_safety_gate`, `multi_arm_replicate_consensus`, `bounded_fuel_and_bubble_isolation`) and **`24/24` red-team pass** may advance a Fresh-Styles artifact into `scripts/verified_model_catalog.py`.
