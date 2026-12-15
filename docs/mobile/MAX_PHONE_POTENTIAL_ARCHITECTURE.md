# Sovereign Phone Max-Potential Architecture (4-Plane Silicon, Cold Flash & Nocturnal Consolidation)

> **Status:** `measured_hardware_grounded_planner` (`18/18` unit tests PASS in bare `python3 -m venv --without-pip`, `0` external deps, `0 B` cloud egress)  
> **Planner CLI:** [`scripts/phone_max_potential_planner.py`](../../scripts/phone_max_potential_planner.py) (100% Python 3.9+ stdlib-only)  
> **Test Suite:** [`scripts/tests/test_phone_max_potential_planner.py`](../../scripts/tests/test_phone_max_potential_planner.py)  
> **Hardware Grounding (`AGENTS.md` Rule 4):** Calibrated directly against our live physical BrowserStack hardware & MoE offload runs (`2026-12-14`, 8/8 physical devices PASS, 8/8 verified `0 B` cloud egress).

---

## 1. Executive Thesis: Extracting 100% of a Modern Phone With `0 B` Cloud Egress

Modern smartphones carry four massively underutilized compute and storage tiers: a `1–2 W` Neural Engine/NPU/TPU that sleeps 98% of the day, a Metal/Vulkan GPU + ARMv9 SME2 engine idle between touch frames, 4–6 CPU Efficiency Cores with hardware cryptographic acceleration, and `50–210+ GiB` of `458–918 MB/s` APFS NVMe / `1+ GB/s` UFS 4.0 flash sitting largely empty alongside 7 hours of plugged-in overnight charging every night.

Selfware Mobile turns those four idle tiers into a **non-overlapping 4-Plane Sovereign Compute & Storage Architecture** without ever crossing the public internet (`cloud_egress_bytes == 0`), without breaching iOS JetSam or Android LMK ceilings, and without starving the OS of APFS/UFS breathing space.

```mermaid
flowchart LR
    subgraph P1["Plane 1: NPU / ANE / Hexagon / TPU (1-2 W Always-On)"]
        STT["Moonshine Streaming STT\n(27.0 MiB disk · 95 MiB RAM · <100 ms)"]
        MIR["Mirage-UI-51M\n(20.61 MiB disk · 84 MiB RAM · UI/OCR)"]
        EMB["INT4 Embeddings + Wake-Word + VAD\n(24.0 MiB disk · 48 MiB RAM)"]
    end

    subgraph P2["Plane 2: Metal / Vulkan GPU + Apple SME2 (Interactive + Deep)"]
        FG["Fast Reflex: FunctionGemma-270M v5.1\n(265.44 MiB · 251.9 tok/s A18 Pro · <45 ms)"]
        OURO["Mobile Deep Tier (<= 800 MiB Cap):\nOuro-1.4B-Thinking (759.95 MiB · 4x=96L · 4-bit KV)"]
        UPG["Optional Flagship Upgrades:\nOuro-2.6B (1,420 MiB) or Qwen4-35B mmap LRU\n(12-16 GB Android & >= 64 GiB Free Flash ONLY)"]
    end

    subgraph P3["Plane 3: CPU E-Cores + Hardware Crypto + Sensor DSP (0.5-1.5 W)"]
        AIR["Zero-Alloc Rust Airlock +\nO(1) StreamingFaultWatchdog (18 MiB)"]
        PQ["ML-KEM-768 + ML-DSA-65\n(1.09-5.29 ms measured · 12 MiB)"]
        RAG["SQLite FTS5 + Vector RAG (48-96 MiB)"]
        DSP["Pure-Rust Sensor DSP (34 MiB)\nRTL-SDR 24-1766 MHz RX-Only · FFT · IMU · OBD-II"]
        ALORA["Active LoRA Slots (<= 2x 3.82 MB = <= 7.64 MiB)"]
    end

    subgraph P4["Plane 4: NVMe APFS F_NOCACHE (458-918 MB/s) / UFS 4.0 (1+ GB/s)"]
        LORAS["100-Pack Modular 3.82 MB LoRA Library\n(382 MiB flash · 0.77-8.34 ms < 15 ms swap)"]
        VAULTS["Offline Sovereign World Knowledge Vaults\nWiki ZIM · OSM Vector · Med/First-Aid · DevDocs · Personal RAG"]
        Q4DISK["Optional Qwen4-35B-A3B-IQ2_S (32.74 GiB)\nEligible Android >= 10 GiB RAM & >= 64 GiB Free"]
        OSRES["Protected OS / APFS Breathing Reserve\nSTRICT >= max(8.0 GiB, 10% of Free Flash)"]
    end

    P1 --> P3
    P2 --> P3
    P4 -->|"mmap / <15ms LoRA Swap"| P2
    P4 -->|"FTS5 / ZIM / Vector Read"| P3
    P3 -.->|"0 B Cloud Egress Verified"| P2
```

---

## 2. Grounded Real-Device 4-Plane Allocation Matrix (8/8 BrowserStack Physical Devices)

Every RAM ceiling, JetSam boundary, free-flash measurement, Q4_0 throughput, PQ latency, and cold NVMe/UFS bandwidth below comes verbatim from our live Dec 14, 2026 BrowserStack benchmark & offload runs (`8/8` passing, `0 B` cloud egress):

| Physical Device | SoC / Silicon | Usable RAM Ceiling | P1 NPU | P2 GPU (FG + Ouro-1.4B) | P3 E-Cores + DSP + LoRA | Total Active (Headroom) | 270M tok/s | ML-DSA-65 | Cold I/O (MB/s) | LoRA Swap | Qwen4-35B Verdict |
|---|---|---:|---:|---:|---:|---|---:|---:|---:|---:|---|
| **iPhone 16 Pro Max** | Apple A18 Pro (`SME2 1.31x`) | `3,368 MiB` (JetSam) | `227.0` | `1,057.39` | `167.64` | `1,452.0 MiB` (`+1,916 MiB`) | **`251.9`** | `1.43 ms` | `918.0` (APFS) | `4.16 ms` | `PAIRED_LAN_REQUIRED` |
| **iPad Air 13 M3** | Apple M3 | `5,112 MiB` (JetSam) | `227.0` | `1,057.39` | `167.64` | `1,452.0 MiB` (`+3,660 MiB`) | **`249.7`** | `1.12 ms` | `611.3` (APFS) | `6.25 ms` | `PAIRED_LAN_REQUIRED` |
| **iPhone 16e** | Apple A18 (`SME2 1.32x`) | `3,367 MiB` (JetSam) | `227.0` | `1,057.39` | `167.64` | `1,452.0 MiB` (`+1,915 MiB`) | `171.0` | `1.12 ms` | `458.0` (APFS) | `8.34 ms` | `PAIRED_LAN_REQUIRED` |
| **iPhone 15** | Apple A16 Bionic | `3,064 MiB` (JetSam) | `227.0` | `1,057.39` | `119.64` | `1,404.0 MiB` (`+1,660 MiB`) | `138.4` | **`1.09 ms`** | `852.2` (APFS) | `4.48 ms` | `PAIRED_LAN_REQUIRED` |
| **Galaxy S25 Ultra** | Snapdragon 8 Elite | `6,086 MiB` (Avail-LMK) | `227.0` | `1,057.39` | `167.64` | `1,452.0 MiB` (`+4,634 MiB`) | `103.8` | `2.09 ms` | `3,899.6` (UFS4) | `0.98 ms` | **`LOCAL_MMAP_EXPERT_LRU_ELIGIBLE`** |
| **Pixel 10 Pro** | Google Tensor G5 | `9,684 MiB` (Avail-LMK) | `227.0` | `1,057.39` | `167.64` | `1,452.0 MiB` (`+8,232 MiB`) | `72.4` | `2.04 ms` | `1,728.3` (UFS4) | `2.21 ms` | **`LOCAL_MMAP_EXPERT_LRU_ELIGIBLE`** |
| **Galaxy Tab S10+** | Dimensity 9300+ | `6,075 MiB` (Avail-LMK) | `227.0` | `1,057.39` | `167.64` | `1,452.0 MiB` (`+4,623 MiB`) | `62.7` | `3.49 ms` | `4,988.3` (UFS4) | `0.77 ms` | **`LOCAL_MMAP_EXPERT_LRU_ELIGIBLE`** |
| **Moto G71 5G** | Snapdragon 695 5G | `2,767 MiB` (Avail-LMK) | `227.0` | `1,057.39` | `119.64` | `1,404.0 MiB` (`+1,363 MiB`) | `42.3` | `5.29 ms` | `1,657.2` (OS) | `2.31 ms` | `PAIRED_LAN_REQUIRED` |

### Key Architectural Invariants
1. **Strict `<= 800 MiB` Mobile Deep-Tier Residency:** `Ouro-1.4B-Thinking-Sovereign-v1` runs 100% resident with zero paging in **`759.95 MiB <= 760 MiB <= 800 MiB`** (`4×` looped depth = `96` effective layers / `5.135B` unrolled parameters, Cross-Loop Shared `TurboQuantK3V2` 4-bit KV = `66.75 MiB`, `F32`-pinned `early_exit_gate` + 97 sandwich RMSNorms).
2. **Honest `Qwen4-35B-A3B` Placement (`AGENTS.md` Rule 3):** Local `Qwen4-35B-A3B-GSQ-RCO-IQ2_S` (`32.74 GiB` flash = `12.47 GiB` weights + `20.27 GiB` `--ple` n-gram) is enabled **ONLY** on Android devices with `total_ram_gib >= 10.0` AND `free_flash_gib >= 64.0` (`Galaxy S25 Ultra`, `Pixel 10 Pro`, `Galaxy Tab S10+` — `3/8` devices). All 4 iOS devices (`3.0–5.1 GiB` JetSam) and `Moto G71 5G` (`5.36 GiB` RAM) are strictly marked `PAIRED_LAN_REQUIRED` (RFC-1918 mTLS LAN host, `0 B` WAN egress). If an eligible Android has `< 64 GiB` free flash, it honestly reports `LOCAL_STORAGE_BLOCKED_NEEDS_64GB_FREE_FLASH`.
3. **Sub-15 ms Modular LoRA Swaps Proven on Real Flash:** Each rank-8 BF16 adapter is `3.82 MB` (`3,823,940 B`). Storing 100 adapters takes only `382 MiB` (`0.373 GiB`) of flash and `<= 7.64 MiB` active RAM (`<= 2` mounted slots). Even on the slowest measured Apple APFS `F_NOCACHE` storage (`iPhone 16e`, `458.048 MB/s`), cold swap latency is `3.82 / 458.048 = 8.34 ms < 15 ms` (`4.16 ms` on iPhone 16 Pro Max, `< 2.5 ms` on UFS 4.0 Android).
4. **RX-Only RF & Hardware Sandbox (`RF1` / `EXP1`):** Plane 3's Pure-Rust Sensor DSP strictly locks RTL-SDR to passive RX-only (`tx_allowed = false`, `24–1766 MHz`): native USB-OTG host on Android, or verified RFC-1918 mTLS LAN bridge on iOS.

---

## 3. Plane 4 Cold Flash Tiering & Mandatory `max(8 GiB, 10%)` OS Breathing Reserve

Flash allocation enforces an unconditional **APFS / UFS / OS breathing reserve** ceiling-rounded to the nearest milli-GiB:

```text
os_reserve_gib = ceil_milli(max(8.0 GiB, 0.10 * free_flash_gib))
total_allocated_gib + os_reserve_gib <= free_flash_gib
```

If a device has `< 8.0 GiB` free flash, the allocator fails closed (`INSUFFICIENT_FLASH_BELOW_8GIB_RESERVE`, `0.0 GiB` allocated). Across standard free-flash tiers (`16 / 32 / 64 / 128 / 256 GiB`), Plane 4 scales **five Offline Sovereign World Knowledge Vaults** cleanly alongside core models, the 100-pack LoRA library (`0.373 GiB`), and eligible `Qwen4-35B` offload (`32.74 GiB`):

| Free Flash Tier | Mandatory OS Reserve | Core Models + 100-LoRA | Optional Qwen4 (Eligible Android) | Offline Wikipedia ZIM/FTS5 | Continental OSM Vector | Medical / First-Aid / Drug DB | Offline Dev Docs & RFCs | Encrypted Personal RAG Vault |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`16 GiB`** | `8.00 GiB` | `1.42 GiB` | `0.00 GiB` *(blocked `< 64G`)* | `1.80 GiB` (Top-50k) | `1.20 GiB` (Metro) | `0.80 GiB` | `0.70 GiB` | `1.50 GiB` |
| **`32 GiB`** | `8.00 GiB` | `1.42–2.64 GiB` | `0.00 GiB` *(blocked `< 64G`)* | `5.50 GiB` (Top-500k) | `3.80 GiB` (Regional) | `1.40 GiB` | `1.60 GiB` | `3.50 GiB` |
| **`64 GiB`** | `8.00 GiB` | `1.42–2.64 GiB` | `0.00 GiB` (iOS) / **`32.74 GiB`** (Android) | `11.50 GiB` (or `5.50 GiB` w/ Q4) | `6.50 GiB` (or `3.80 GiB`) | `1.80 GiB` (or `1.40 GiB`) | `2.40 GiB` (or `1.60 GiB`) | `10.00 GiB` (or `3.50 GiB`) |
| **`128 GiB`** | `12.80 GiB` | `1.42–2.64 GiB` | `0.00 GiB` (iOS) / **`32.74 GiB`** (Android) | `28.00 GiB` (Full Mini-Pic) | `18.00 GiB` (Multi-Cont.) | `3.20 GiB` | `5.50 GiB` | `22.00 GiB` (or `13.00 GiB`) |
| **`256 GiB`** | `25.60 GiB` | `1.42–2.64 GiB` | `0.00 GiB` (iOS) / **`32.74 GiB`** (Android) | `62.00 GiB` (Full + SO/Gutenberg) | `38.00 GiB` (World+Terrain) | `3.20 GiB` | `5.50 GiB` | `56.00 GiB` (Lifetime) |

On real BrowserStack measured flash, **Galaxy S25 Ultra (`211.5 GiB` free)** and **Galaxy Tab S10+ (`210.1 GiB` free)** simultaneously host **Core Models (`2.27 GiB`) + 100-LoRA Library (`0.373 GiB`) + Qwen4-35B-A3B (`32.74 GiB`) + `118.0 GiB` Ultra Sovereign World Vaults** while retaining **`21.0–21.2 GiB` OS Reserve** and **`35.7–36.9 GiB` unallocated headroom**!

---

## 4. Nocturnal "Dreaming" Overnight Scheduler (Lean `EXP3` + `DH2` + `ADG5` Guarded)

Overnight maintenance converts idle charging hours (`00:00–07:00`) into private local consolidation using `18.6%` duty cycle (`78 min` active compute + `342 min` cool-down buffer so devices wake cool at `100%` battery).

### Hard Entry & Mid-Run Abort Predicates
- **Mandatory Entry Predicate (Fail-Closed):**
  ```python
  plugged_in == True and battery_pct >= 80 and thermal_state <= 1 and screen_locked == True
  ```
  Plus `global_kill_switch == False`, strict `4-bit DH2` KV (`turboquant_k3v2` / `gsq_q4_0` / `rotated_q4_0`), `requires_network_connectivity == False` (iOS `BGProcessingTaskRequest` / Android `WorkManager` `NetworkType.NOT_REQUIRED`), `cloud_egress_bytes == 0`, and permanent exclusion of `L3_BURNABLE` health/HR/legal sessions.
- **Zero-Loss Clean Mid-Run Abort (`simulate_nocturnal_interrupt`):**
  If the user unplugs the phone (`plugged_in == False`), unlocks the screen (`screen_locked == False`), battery dips below `80%`, or SoC reaches `thermal_state >= 2`, the scheduler flushes an atomic `fsync` checkpoint (`saved_step == completed_step`, `zero_data_loss == True`), releases GPU/NPU locks in `< 20 ms`, and resumes cleanly on the next qualifying charge cycle.

| Phase | Window | Active Plane | Overnight Task | Checkpointing & Guardrails |
|---|---|---|---|---|
| **P1** | `01:00–01:18` (`18m`) | Plane 3 E-Cores + Plane 1 NPU | Encrypted Personal RAG Re-Indexing & Vector Compaction | Every 25 steps · `L3_BURNABLE` excluded · `0 B` egress |
| **P2** | `01:30–01:42` (`12m`) | Plane 3 Crypto + Plane 2 GPU | 10-Axis Model Doctor Integrity & `ML-DSA-65` Passport Audit | Every 10 steps · streaming SHA-256 + canary probes |
| **P3** | `02:00–02:18` (`18m`) | Plane 2 GPU/SME2 + Plane 3 Airlock | Sovereign Device-Gym Offline Replay Verification | Every 10 steps · `<= 800 MiB` + `4-bit KV` + `0 B` TX |
| **P4** | `02:35–03:05` (`30m`) | Plane 2 GPU/SME2 (`EXP3` 4-Bit KV) | Personal Skill-Graduation `3.82 MB` LoRA Update | Every 10 steps · `>= 35%` safety anchor · `w_anchor >= 0.40` · auto-rollback |
| **Cool** | `03:05–07:00` (`235m`) | Idle | Zero AI compute thermal & battery cool-down buffer | Device wakes cool at `100%` charge |

---

## 5. Full-Pixel Screen-Density & Spatial-Freedom Budgeter

Legacy mobile apps waste `~144 pt/dp` of vertical screen estate on stacked navigation bars, search bars, and bottom tab strips. Selfware replaces static chrome with a `40–48 pt/dp` floating command pill + edge-to-edge full-bleed canvas (`94.7%–96.4%` usable viewport utilization, verified at **`0` clipped elements** and **`0` touch-target violations** across Wave 9 BrowserStack real-device UI audits):

- **Compact Phones (`iPhone 16e` `390×844 pt`, Wave 9 `top_safe_margin_pt = 69.67`, `iPhone 15` `393×852 pt`):** `1` zero-chrome single-focus canvas + floating command pill & gesture bottom sheet (`94.7–94.8%` utilization, `44 pt` WCAG touch floor).
- **Flagship Large Phones (`iPhone 16 Pro Max` `440×956 pt`, `Pixel 10 Pro` `427×952 dp`, `Galaxy S25 Ultra` `412×891 dp`):** `1` edge-to-edge studio canvas + collapsible floating telemetry pill (`94.7–95.0%` utilization, `120 Hz` ProMotion/LTPO).
- **Split-Pane Multi-Studio Tablets (`iPad Air 13 M3` `1032×1376 pt`, `Galaxy Tab S10+` `876×1400 dp`):** **`3` concurrent split-pane Bento studios** (Live Code/RAG + Sensor DSP + Preview side-by-side, `96.4%` utilization).

---

## 6. CLI & Hermetic Bare-Venv Reproduction

```bash
# 1. Generate full 8-device report, JSON summary, and pure-stdlib Blueprint PNG
python3 scripts/phone_max_potential_planner.py \
  --device all --render-png \
  --out-dir /tmp/phone_max_potential_out

# 2. Query a specific device at any free-flash tier (16 / 32 / 64 / 128 / 256 GiB) as JSON
python3 scripts/phone_max_potential_planner.py \
  --device "Pixel 10 Pro" --free-flash-gb 64 --json

# 3. Verify 18/18 stdlib unit tests inside a bare --without-pip venv (zero third-party deps)
TMPV=$(mktemp -d) && python3 -m venv --without-pip "$TMPV/bare"
"$TMPV/bare/bin/python" -m unittest discover -s scripts/tests -p "test_phone_max_potential_planner.py" -v
rm -rf "$TMPV"
```
