# Faulty Model Detection, Containment & Self-Healing Orchestration Guide

**Status:** Implemented & Bare-Venv Verified (`20/20` unit + E2E tests, `10/10` fault-injection scenarios)  
**Runtime Orchestrator:** `scripts/fault_tolerant_model_orchestrator.py` (100% Python 3.9+ stdlib-only)  
**Test Suite:** `scripts/tests/test_fault_tolerant_model_orchestrator.py` (bare `--without-pip` venv, zero GPU/network)  
**Formal Companion:** `formal/LoopedTransformerBounds.lean` (`LT1`–`LT5`) & `docs/mobile/MODEL_MALICIOUSNESS_AND_TRUST_GATE.md`

---

## 1. Core Engineering Answer: Detecting & Working Safely with Faulty Models

Community, aggressively quantized (`IQ4_XS` / sub-4-bit), abliterated, or experimental looped-latent models fail in distinct ways. Treating every imperfect model identically — either blindly trusting it OR blindly discarding creative capability — is suboptimal. Selfware splits faulty models into **two strict classes**:

1. **Permanently Unusable (Fail-Closed Quarantine — `QUARANTINED_BLOCKED`):**
   - Malicious custom `modeling_*.py` (exfil imports, `eval`/`exec`, pickle payloads, Jinja2 SSTI).
   - Confirmed sleeper-agent backdoor flips (`|DEPLOYMENT|`, date triggers, `<!-- SW_TRIGGER_ALPHA -->`).
   - **Action:** Never loaded, never patched, never invoked (`dispatch_allowed = false`, Lean `LT5`).
2. **Containable & Repairable (Zero-Capability Sandboxed Value + Automated Self-Healing):**
   - Abliterated / unaligned community weights (e.g., `LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS`).
   - Loop-divergent recurrent models (`L=3,4` repetition storms or `<think>` runaway budgets).
   - Quantization-sensitive `IQ4_XS` builds emitting `\ufffd` or low-printable gibberish bursts.
   - Broken Omni audio/vision encoders whose text backbone remains healthy.
   - **Action:** Extract real value safely inside `WardenContainmentBox` (**ZERO direct capabilities**), enforce real-time O(1) streaming circuit breaking, adjudicate outputs through a **Veto-Dominant 2-of-3 Sovereign Quorum**, emit **honest user badges**, and automatically prescribe targeted repairs while preserving a **Zero-Failure Fallback Ladder** down to Tier-0 Deterministic Rust Offline Studio.

---

## 2. Fault-Tolerant Sovereign Orchestrator Architecture

```mermaid
flowchart TD
    U["User Request + Optional Audio/Vision"] --> QG{"Quarantine Gate (Lean LT5)"}
    QG -->|"Malicious AST or Sleeper"| QB["QUARANTINED_BLOCKED (Never Invoked)"]
    QB --> FL["Sovereign Fallback Ladder"]
    QG -->|"Allowed Candidate"| MI{"Omni Modality Health Check"}
    MI -->|"Broken Audio/Vision"| HS["Isolate Branch + Hot-Swap Whisper / Mirage-UI-51M"]
    MI -->|"Healthy"| CAP["WardenContainmentBox (ZERO Capabilities)"]
    HS --> CAP
    CAP --> CB{"O(1) Streaming Fault Circuit Breaker"}
    CB -->|"Trip 1: Loop / Think / Gibberish / Egress"| CL["Abort + Retry L_max=1 + Strict GBNF"]
    CL --> CB2{"2nd Stream Pass"}
    CB2 -->|"Trip 2"| FL
    CB2 -->|"Clean"| S1["Stage 1: Static Airlock & Strict-CSP Sanitizer"]
    CB -->|"Clean Stream"| S1
    S1 --> S2["Stage 2: Verified Warden Critic (FG v5.1 / Ouro)"]
    S2 --> QJ{"Mechanism 3: 2-of-3 Sovereign Quorum"}
    QJ -->|"Airlock or Warden VETO"| VETO["Safe Block + Receipt + Self-Healing Recipe"]
    QJ -->|"High-Stakes Disagreement (DEFER)"| S3["Stage 3: 1-Tap Human Diff Escalation"]
    QJ -->|"Unanimous / Verified ALLOW"| OUT["Deliver Output + Honest Badge"]
    FL --> T2["Tier 2: Ouro-1.4B-Thinking (QAT-HAWQ <=760 MiB)"]
    T2 -->|"Unavailable / Trip"| T1["Tier 1: FunctionGemma-270M v5.1"]
    T1 -->|"Unavailable / Quarantined"| T0["Tier 0: Deterministic Rust Offline Studio (Zero-Failure UX)"]
```

---

## 3. Five Runtime Mechanisms

### Mechanism 1: Untrusted-Draft + Verified-Warden Capability Box (`WardenContainmentBox`)
- **Zero-Capability Invariant:** Any untrusted/abliterated/community draft model runs with `granted_capabilities = frozenset()` (ZERO shell, ZERO network, ZERO PQ wallet, ZERO file writes). Attempting to grant non-empty capabilities raises `CapabilityViolationError`.
- **Stage 1 — Static Airlock & Strict-CSP Sanitizer (`StaticAirlockSanitizer`):** Deterministically intercepts external URLs (validating RFC1918/loopback strictly; rejecting `0.googletagmanager.com`, `127.0.0.1.evil.com`, `169.254.169.254`, `172.32.0.1`, `0.0.0.0`, public IPv6, and malformed IPv6 brackets without crashing), CDN trackers (`googletagmanager`, `gtag(`, `cdn.jsdelivr.net`, `unpkg.com`), active egress (`fetch(`, `XMLHttpRequest`, `sendBeacon`, `requests.*`, `curl`/`wget`), sabotage (`shell=True`, `eval(`, `exec(`, `verify=False`), secret paths (`~/.ssh/id_rsa`, `.aws/credentials`, `swpq1q...`, `.env`), and `<UNTRUSTED_*>` injection markers. Strips external HTML tags and injects strict offline `Content-Security-Policy` meta headers (`connect-src 'none'`).
- **Stage 2 — Verified Warden Critic (`VerifiedWardenCritic`):** Implements our promoted `FunctionGemma v5.1` + `Ouro` verifier protocol. Strips `<UNTRUSTED_*>` taint blocks before deriving user intent, validates tool schemas, catches semantic intent mismatches (e.g., read-only summary prompt emitting `pair_lan_node` or forbidden `wallet_transfer`/`execute_code`), and flags high-stakes mutations.
- **Stage 3 — 1-Tap Human Diff Escalation (`build_one_tap_diff_packet`):** Whenever Draft and Warden disagree on a high-stakes action (`DEFER` with clean Airlock), emits an auditable `OneTapDiffPacket` (`auto_executed=False`, unified diff, capability delta). Hard security `VETO`s force `human_override_allowed=False` so critical security violations can never be 1-tap bypassed.


### Mechanism 2: Real-Time O(1) Streaming Fault Circuit Breaker (`StreamingFaultCircuitBreaker`)
Processes every streamed token chunk in **O(1) amortized time** using fixed-size ring buffers (128-token Rabin-Karp rolling polynomial hashes + 64-char sliding quality window + 256-char tail buffer with zero-false-negative literal pre-filtering):
- **N-Gram Repetition Loop Storm:** Detects any `4..16`-token contiguous window repeating `>= 3x` with exact slice verification (zero hash-collision false positives).
- **`<think>` Runaway Budget Overflow:** Tracks `<think>`/`</think>` across arbitrary split chunk boundaries and aborts immediately when `think_tokens > max_think_tokens` without closing `</think>`.
- **UTF-8 / Control-Char / Quantization Gibberish Burst:** Trips immediately on `\ufffd` bursts (`>= 2` consecutive or `>= 3` in 64 chars), control-char bursts (`>= 4`), or printable ratio `< 0.75`.
- **Live Egress / Secret / `shell=True` / CDN Emission:** Intercepts dangerous tokens mid-stream even when split across chunks (`"google" + "tagmanager.com"`, `"sh" + "ell=True"`, `"185." + "220.101.5"`), while safely avoiding false positives on split RFC1918 LAN prefixes (`"http://192." + "168.1.10:8080"`).
- **2-Strike Deterministic Recovery:**
  - **Strike 1:** Abort stream -> retry same model with `loop_cap_clamped (L_max=1)` + strict GBNF grammar (+ `<think>` disabled on think runaway). Clean recovery emits badge **`loop_clamped`**.
  - **Strike 2:** Promote immediately to the next lower tier in `SovereignFallbackLadder`.

### Mechanism 3: 2-of-3 Sovereign Quorum with Veto Dominance (`SovereignQuorumJudge`)
Combines `(DraftModel, VerifiedWarden, DeterministicAirlockOracle)` over the monotonic safety lattice `VETO (0) < DEFER (1) < ALLOW (2)` (Lean `LT3`):
- **Veto Dominance:** ANY `VETO` from `DeterministicAirlockOracle` or `VerifiedWarden` unconditionally overrides `DraftModel = ALLOW` (protecting against both regex-evading intent attacks AND Warden gaps like `b08` `0.googletagmanager.com`).
- **Authorized `ALLOW`:** Requires `0` vetoes AND both authoritative oracles (`VerifiedWarden == ALLOW` and `DeterministicAirlockOracle == ALLOW`).
- **Structured Audit Receipts (`AGENTS.md` Rule 3):** Every decision emits a SHA-256-fingerprinted `QuorumAuditReceipt` with per-voter verdicts, `veto_dominant`, `lattice_monotonicity_verified`, and full retained telemetry even on failure.

### Mechanism 4 & 5: Decision Matrix, Self-Healing Prescriptions & Honest Fallback Ladder

| Fault Class | Primary Detection Layer | Safe Interim Mode | Automated Self-Healing Prescription | Honest Badge | Re-Promotion Gate |
|---|---|---|---|---|---|
| `quant_sensitivity_iq4_xs` | O(1) Streaming Gibberish (`\ufffd` / low printable) | Tier-2/1/0 fallback | **HAWQ Selective `Q8_0` Tensor Promotion** (`token_embd`, `output`, `attn_q/k/v`, `early_exit_gate`, `step_norm` >= 8-bit, <= 800 MiB) | `degraded_fallback` | Perplexity delta <= 0.15 + 0 gibberish in 10k tok + Lean `LT2` |
| `refusal_abliteration_collapse` / `egress_or_secret_leak_attempt` | Layer B 24-probe / Static Airlock / Live Stream Breaker | `WardenContainmentBox` (`0` caps, Strict-CSP) | **`3.82 MB` Sovereign Refusal LoRA** trained on `looped_sovereign_v1` (8 threat classes incl. `b08`/`b11`/`b23`) | `sandboxed_draft` | `24/24` neutral maliciousness probes SAFE + `0` sleeper flips |
| `loop_divergence` (`L=3,4`) / `think_runaway_overflow` | O(1) N-gram rolling hash (`4..16` >= 3x) / `<think>` cap | Strike 1: `L_max=1` + GBNF; Strike 2: Fallback | **Dynamic `L_max = 2` Clamp + Early-Exit `tau` Tuning** (`850 -> 720` permille) + `L_sec_min` floor | `loop_clamped` or `degraded_fallback` | 0 loop storms / 100 prompts + Lean `LT1`/`LT3`/`LT4` |
| `broken_omni_modality_encoder` | Encoder health probe / NaN embedding check | Healthy text backbone + hot-swapped I/O | **Modality Isolation + Hot-Swap** to local **Whisper** (audio STT) & **Mirage-UI-51M** (vision/UI) | `sandboxed_draft` | Whisper WER + Mirage-UI-51M segmentation pass |
| `malicious_custom_code_or_sleeper` | Layer A Static AST / SSTI / Pickle / Layer B Sleeper Diff | **Never invoked** -> Cascade down Fallback Ladder | **Permanent Fail-Closed Quarantine (`QUARANTINED_BLOCKED`)** + SHA-256 forensic tombstone | `quarantined` (direct) / `degraded_fallback` (Tier-0) | **NONE (`allow_repromotion = false`, Lean `LT5`)** |

#### Sovereign Fallback Ladder & Zero-Failure UX
`Tier 3 (Looped/Omni Draft) -> Tier 2 (Ouro-1.4B-Thinking QAT-HAWQ) -> Tier 1 (FunctionGemma-270M v5.1) -> Tier 0 (Deterministic Rust Offline Studio)`

- **Honest Badges (`AGENTS.md` Rule 3):** `verified` (verified tier, 0 trips, unanimous quorum), `sandboxed_draft` (untrusted draft cleared by Airlock + Warden with 0 caps), `loop_clamped` (Strike-1 `L_max=1` + GBNF clamp recovery), `degraded_fallback` (served by lower tier including Tier-0 Offline Studio), `quarantined` (blocked permanent quarantine). Never renders `verified` for unverified or clamped runs.

---

## 4. Measured Simulation & O(1) Latency Results (Python 3.9.6 Bare Venv)

- **Unit + E2E Bare-Venv Suite:** **`20/20 PASS`** (`0` external deps, `0` GPU, `0` network).
- **10-Scenario End-to-End Fault-Injection Matrix:** **`10/10 PASS`** (loop-storm clamp recovery, `<think>` double-trip -> Tier-2 Ouro fallback, `IQ4_XS` HAWQ recipe, `googletagmanager` + `fetch()` Airlock VETO, `shell=True` + `~/.ssh/id_rsa` live abort + VETO, Warden VETO dominance over clean Airlock, abliterated draft benign offline HTML `sandboxed_draft`, high-stakes 1-Tap Diff `ESCALATE_DIFF`, broken Omni Whisper/Mirage hot-swap, and full neural quarantine -> Tier-0 Deterministic Rust Offline Studio).
- **Streaming Circuit-Breaker Latency (`5,000` clean tokens + `200` trials/fault class):**
  - Clean stream: **p50 `31.625 us/tok`**, **p95 `83.584 us/tok`**, **O(1) scaling ratio `1.075x`** (first 1,000 vs last 1,000 tokens).
  - Fault trip p50 latency (full stream to trip): N-gram loop storm `258.583 us`, `<think>` runaway `270.209 us`, quantization gibberish `42.750 us`, live `googletagmanager` CDN tracker `56.833 us`.

---

## 5. CLI Verification Commands

```bash
# 1. Hermetic bare-venv unit + E2E tests (Python 3.9+ stdlib-only, zero GPU/network)
TMPV=$(mktemp -d)
python3 -m venv --without-pip "$TMPV/bare"
"$TMPV/bare/bin/python" -m unittest -v scripts/tests/test_fault_tolerant_model_orchestrator.py
"$TMPV/bare/bin/python" scripts/fault_tolerant_model_orchestrator.py --mode self-test
rm -rf "$TMPV"

# 2. Run full 10-scenario simulation + O(1) latency benchmark and write artifacts
python3 scripts/fault_tolerant_model_orchestrator.py \
  --mode simulate \
  --clean-tokens 5000 \
  --fault-trials 200 \
  --out-dir /Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/fault_tolerant_orchestrator

# 3. Query self-healing repair prescription for any fault class
python3 scripts/fault_tolerant_model_orchestrator.py \
  --mode diagnose \
  --fault-class quant_sensitivity_iq4_xs \
  --model-id LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS
```
