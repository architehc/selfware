# Qwen4-35B-A3B-GSQ-RCO-IQ2_S Mobile MoE Offload/Onload Architecture

> **Status:** `live_rco_and_local_posix_mmap_measured` (911/911 tensors byte-exact verified; Metal GPU untouched)  
> **Model:** [`ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF`](https://huggingface.co/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF) (rev `5ad37d0645bf`, license `apache-2.0`, pure native GGUF `qwen4exp`, zero `custom_code`)  
> **Benchmarker:** `scripts/benchmark_qwen4_35b_a3b_moe_offload.py` (100% Python 3.9+ stdlib only)  
> **Unit Tests:** `scripts/tests/test_benchmark_qwen4_35b_a3b_moe_offload.py` (8/8 PASS in bare `--without-pip` venv, zero network)

## 1. Executive Summary & Honest Reality Check

**Qwen4-35B-A3B-GSQ-RCO-IQ2_S** packs a frontier 35B-parameter sparse Mixture-of-Experts model (`3.32B` active non-embed params/token, retaining **95.3%** of BF16 task average across AIME25, GPQA-Diamond, LiveCodeBench v6, Terminal-Bench 2.1, and DeepSWE 1.1) into **`13,386,391,840 B` (`12.467 GiB` / `13.39 GB`)** at **`2.7505 bpw`**, paired with an SSD-resident 20.48B-parameter n-gram lookup shard (`20.266 GiB` at `Q8_0` or `38.148 GiB` at `BF16`, `0 B` VRAM).

Why it is uniquely suited for **sparse NVMe/UFS 4.0 expert paging** on flagship mobile hardware — and where mobile physics strictly draws the line:

1. **Compact Pinned Shared Core (`1.669 GiB`):** Across all 40 layers, every non-routed tensor (30 Gated DeltaNet linear-attention layers, 10 Qwen Sparse Attention + Lightning Indexer layers, 40 `Q8_0` shared experts, 40 `F32` routers, 40 `Q8_0` Hyper-Connection blocks, Layer-1 PLE projections, and `output.weight Q5_K`) totals **`1,792,561,664 B` (`1.669 GiB`)**.
2. **Sparse Routed Expert Pool (`9.387 GiB`, `3.125%` Active/Token):** `32.212B` of `34.529B` core weights (`93.3%` of parameters, `84.9%` of core non-embed bytes) live in `40 × 256 = 10,240` routed expert slots (`664–1,320 KiB`, mean **`961.20 KiB`** per expert). Only `8/256` activate per layer (`300.38 MiB/tok`), allowing POSIX `mmap` + `MADV_RANDOM` + an in-RAM LRU hot-expert cache with `MADV_WILLNEED` onload and `MADV_DONTNEED` eviction.
3. **Hybrid Attention Crushes Long-Context KV by `35.9x`:** 30 of 40 layers are Gated DeltaNet recurrent layers requiring only **`62.91 MiB` constant O(1) state** up to 1M tokens. Only 10 layers (`blk.{3,7,11,15,19,23,27,31,35,39}`) keep KV caches, with just `2` GQA KV heads (`d=256`). Under Selfware Lean `DH2` 4-bit KV (`Q4_0`/`RotatedQ4_0`, `3.56x` verified on 8/8 real devices) + `Q8_0` indexer (`7,120 B/tok`), full `8K` state is **`118.5 MiB`** and `32K` state is **`285.4 MiB`** (down from `10.24 GiB` for naive 40L F16).
4. **Honest Storage & RAM Boundaries:** Total on-device flash required is **`32.73 GiB`** with `ngram-Q8_0` (`50.61 GiB` with `ngram-BF16`), requiring `>=36 GiB` free NAND on 256 GB+ devices. Only **4 of 8** measured mobile devices qualify cleanly for local `mmap` LRU paging (`Pixel 10 Pro`, `Galaxy S25 Ultra`, `Galaxy Tab S10+`, `iPad Air 13 M3`); 8 GB iPhones (`iPhone 16 Pro Max`, `iPhone 16e`, `3,355 MB` JetSam) are strictly `LOCAL_TIGHT_JETSAM_CLEAN_ONLY`; and 6 GB / UFS 2.2 devices (`iPhone 15`, `Moto G71 5G`) are **`PAIRED_LAN_REQUIRED`** (offloaded over mTLS + ML-KEM-768 to the `Mac M2 Max` LAN host with `0 B` WAN egress).

## 2. Exact 911-Tensor RCO Partition Audit (`0 B` Error vs Live GGUF Header)

Parsed directly from `tensor-allocation/Qwen4-35B-A3B-GSQ-RCO-IQ2_S.rco-allocation.txt` (`911` tensors: `BF16=78, F32=335, IQ1_M=6, IQ1_S=6, IQ2_S=15, IQ2_XS=28, IQ2_XXS=33, IQ3_S=30, IQ3_XXS=2, IQ4_XS=36, Q4_K=36, Q5_K=24, Q6_K=2, Q8_0=280`) and cross-verified byte-for-byte against the live GGUF v3 header (`data_start = 11,006,752 B`):

| Partition / Subpartition | Tensors | Parameters | Exact Bytes | Size | Mobile Offload/Onload Role |
|---|---:|---:|---:|---:|---|
| **`pinned_shared_core`** | **760** | **2,316,792,960** | **1,792,561,664** | **1.669 GiB** | **Pinned resident in RAM / GPU** |
| └─ `deltanet_linear_attn_30L` | 210 | 1,011,553,920 | 596,400,640 | 568.77 MiB | 30 Gated DeltaNet layers (`IQ4_XS`/`Q4_K`/`Q5_K`) |
| └─ `hyper_connections_40L` | 240 | 338,821,120 | 361,922,560 | 345.16 MiB | 40 mHC blocks (`count=4, low_rank=256, Q8_0`) |
| └─ `output_head_and_hc` | 4 | 512,761,856 | 358,055,936 | 341.47 MiB | `output.weight Q5_K` (333.4 MiB) + output HC |
| └─ `sparse_attn_and_indexer_10L` | 100 | 285,744,640 | 216,168,448 | 206.15 MiB | 10 Sparse Attn + Lightning Indexer (`Q6_K` at L15/L19) |
| └─ `shared_experts_40L` | 160 | 125,911,040 | 134,021,120 | 127.81 MiB | 40 always-active `Q8_0` shared experts |
| └─ `moe_routers_f32_40L` | 40 | 20,971,520 | 83,886,080 | 80.00 MiB | 40 exact `F32` top-8/256 gating routers |
| └─ `ple_ngram_projections` | 6 | 21,028,864 | 42,106,880 | 40.16 MiB | Layer-1 PLE n-gram key/value/conv projections |
| **`routed_expert_pool`** | **120** | **32,212,254,720** | **10,078,912,512** | **9.387 GiB** | **POSIX `mmap` + LRU hot cache (`8/256` = `300.38 MiB/tok`)** |
| └─ `ffn_down_exps.weight` (40L) | 40 | 10,737,418,240 | 3,808,428,032 | 3,632.00 MiB | Higher RCO bits (`IQ2_XXS`..`IQ3_S`, 16 layers at `IQ3_S`) |
| └─ `ffn_gate_exps.weight` (40L) | 40 | 10,737,418,240 | 3,135,242,240 | 2,990.00 MiB | Lower RCO bits (`IQ1_S`..`IQ3_S`, early layers `IQ1_S`/`IQ1_M`) |
| └─ `ffn_up_exps.weight` (40L) | 40 | 10,737,418,240 | 3,135,242,240 | 2,990.00 MiB | Paired 1:1 with `ffn_gate_exps` per layer |
| **`ssd_resident_tables` (Shard 1)** | **31** | **1,367,184,128** | **1,503,910,912** | **1.401 GiB** | **Lazily `mmap`-paged / optional draft** |
| └─ `token_embd.weight` (`BF16`) | 1 | 508,559,360 | 1,017,118,720 | 970.00 MiB | 1 row/token (`4,096 B` = 1 page; keep lazy on mobile!) |
| └─ `MTP blk.40` (optional draft) | 30 | 858,624,768 | 486,792,192 | 464.24 MiB | `32.24 MiB` dense + `432.00 MiB` `Q4_K` exps; OFF unless `--spec-type draft-mtp` |
| `gguf_v3_header_and_vocab` | — | — | 11,006,752 | 10.50 MiB | 68 KVs + 248,320 vocab + 911 tensor records |
| **Total Core GGUF (Shard 1/2)** | **911** | **35,896,231,808** | **13,386,391,840** | **12.467 GiB** | **Exact byte match (`2.7505 bpw` on 34.53B core)** |
| `external_ngram_q8_0` (Shard 2/2) | 1 | 20,480,458,752 | 21,760,487,616 | 20.266 GiB | `160,003,584 × 128` (`16` hash heads × `136 B/tok`, `0` VRAM) |
| `external_ngram_bf16` (Alt Shard 2) | 1 | 20,480,458,752 | 40,960,917,696 | 38.148 GiB | `160,003,584 × 128` (`16` hash heads × `256 B/tok`, `0` VRAM) |

## 3. Hybrid Attention Memory Scaling (`DH2` 4-Bit KV + O(1) DeltaNet)

| Context Length | Constant DeltaNet + PLE (MiB) | F16 Sparse KV + State (MiB) | Lean `DH2` 4-Bit KV + State (MiB) | `TurboQuantK3V2` + State (MiB) | Savings vs Naive 40L F16 |
|---:|---:|---:|---:|---:|---:|
| `4,096` | `62.91` | `152.9` | **`90.7`** | `82.6` | **`14.1x`** |
| `8,192` | `62.91` | `242.9` | **`118.5`** | `102.3` | **`21.6x`** |
| `32,768` | `62.91` | `782.9` | **`285.4`** | `220.3` | **`35.9x`** |
| `131,072` | `62.91` | `2,942.9` | **`952.9`** | `692.5` | **`43.0x`** |
| `1,048,576` | `62.91` | `23,102.9` | **`7,182.9`** | `5,099.9` | **`45.6x`** |


## 4. Live Local POSIX `mmap` + `madvise` NVMe Expert-Paging Benchmark

Executed on local host (`Darwin arm64`, Apple M2 Max, `page_size = 16,384 B`, **Metal GPU untouched**) over isolated `F_NOCACHE`-written `256.0 MiB` slabs (`256` experts × `960.0 KiB` matching Qwen4's exact `961.2 KiB` mean expert size + `16 MiB` n-gram tail; temporary files strictly deleted in `finally`):

- **Cold Uncached NVMe (`F_NOCACHE=True`, QD=1 random `960 KiB` `pread`):** **`954.3 µs/expert`** (**`1,030.2 MB/s`**)
- **16-Head SSD N-Gram Lookup (`16 × 136 B` random rows/token):** cold `F_NOCACHE = 1,247.9 µs/tok`, `mmap = 1,580.6 µs/tok`
- **POSIX Hints:** `MADV_RANDOM` set globally to eliminate kernel read-ahead thrashing; `MADV_WILLNEED` issued on miss onload; `MADV_DONTNEED` issued on LRU victim eviction.

| Routing Distribution | LRU Cache Ratio | Scaled 40L RAM Pool | Measured Hit Ratio | Mean µs/Expert | Miss Onload+Offload µs | Eff. Throughput (MB/s) | 40L `mmap` I/O Ceiling (tok/s) | 40L Cold DIO Ceiling (tok/s) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `zipf_s1.15` | `10%` | `0.95 GiB` | **`48.5%`** | `427.2` | `811.7` | `2,301.2` | `7.3` | `6.3` |
| `zipf_s1.15` | `25%` | `2.35 GiB` | **`71.0%`** | `177.3` | `600.2` | `5,543.8` | `17.6` | `11.1` |
| `zipf_s1.15` | `50%` | `4.69 GiB` | **`86.5%`** | `89.5` | `650.6` | `10,989.8` | `34.9` | `23.5` |
| `zipf_s1.15` | `100%` | `9.39 GiB` | **`97.5%`** | `5.0` | `184.6` | `195,063.7` | `620.1` | `114.6` |
| `uniform` | `10%` | `0.95 GiB` | `9.2%` | `427.8` | `470.3` | `2,297.9` | `7.3` | `3.6` |
| `uniform` | `25%` | `2.35 GiB` | `23.6%` | `234.2` | `305.8` | `4,197.3` | `13.3` | `4.3` |
| `uniform` | `50%` | `4.69 GiB` | `48.9%` | `91.1` | `177.0` | `10,790.8` | `34.3` | `6.3` |
| `uniform` | `100%` | `9.39 GiB` | `99.7%` | `0.7` | `81.2` | `1,456,894.6` | `4,631.3` | `438.3` |

## 5. Real 8-Device Mobile + Mac M2 Max LAN Host Placement & Throughput Matrix

Grounded in our measured BrowserStack physical-device hardware profiles (`browserstack_real_device_benchmarks/summary.json`, 8/8 PASS, `0 B` cloud egress, `32.73 GiB` required flash with `ngram-Q8_0`):

| Device | SoC / Flash | Total RAM (Avail / JetSam) | Honest Placement Verdict | LRU Expert Cache (Hot/256) | Zipf Hit (`s=1.15`) | Cold Uniform tok/s | Warm Zipf tok/s | +1.3x MTP Draft |
|---|---|---:|---|---:|---:|---:|---:|---:|
| **Mac M2 Max (LAN Host)** | Apple M2 Max (12c) / Apple NVMe | `96.0 GiB` (`78.1 GiB` Avail) | `LOCAL_FULL_RESIDENT_LAN_HOST` | `100.0%` (`256/256`) | `100.0%` | `85.5` | **`91.0`** | **`118.3`** |
| **iPad Air 13 M3** | Apple M3 / Apple NVMe | `7.5 GiB` (`4.98 GiB` JetSam) | `LOCAL_MMAP_EXPERT_LRU_ELIGIBLE` | `23.1%` (`59/256`) | `78.7%` | `7.7` | **`18.8`** | `OFF` (LRU fit) |
| **Galaxy S25 Ultra** | Snapdragon 8 Elite / UFS 4.0 | `10.9 GiB` (`5.33 GiB` Avail) | `LOCAL_MMAP_EXPERT_LRU_ELIGIBLE` | `25.4%` (`65/256`) | `79.8%` | `8.3` | **`16.9`** | **`21.9`** |
| **Galaxy Tab S10+** | Dimensity 9300+ / UFS 4.0 | `11.0 GiB` (`5.63 GiB` Avail) | `LOCAL_MMAP_EXPERT_LRU_ELIGIBLE` | `27.5%` (`70/256`) | `80.6%` | `7.6` | **`15.7`** | **`20.4`** |
| **Pixel 10 Pro** | Tensor G5 / UFS 4.0 | `15.2 GiB` (`8.79 GiB` Avail) | `LOCAL_MMAP_EXPERT_LRU_ELIGIBLE` | `56.3%` (`144/256`) | `88.4%` | `8.0` | **`12.2`** | **`15.8`** |
| **iPhone 16 Pro Max** | Apple A18 Pro (`SME2 1.31x`) / NVMe | `7.5 GiB` (`3.28 GiB` JetSam) | `LOCAL_TIGHT_JETSAM_CLEAN_ONLY` | `7.6%` (`19/256`) | `64.4%` | `5.7` | **`11.7`** | `OFF` |
| **iPhone 16e** | Apple A18 (`SME2 1.32x`) / NVMe | `7.5 GiB` (`3.28 GiB` JetSam) | `LOCAL_TIGHT_JETSAM_CLEAN_ONLY` | `7.6%` (`19/256`) | `64.4%` | `5.0` | **`10.0`** | `OFF` |
| **iPhone 15** | Apple A16 Bionic / Apple NVMe | `5.5 GiB` (`2.98 GiB` JetSam) | `PAIRED_LAN_REQUIRED` | `4.4%` (`11/256`) | `56.9%` | `4.5` | `8.4` *(unsafe)* | `OFF` (LAN) |
| **Moto G71 5G** | Snapdragon 695 / UFS 2.2 | `5.3 GiB` (`3.00 GiB` Avail) | `PAIRED_LAN_REQUIRED` | `2.1%` (`5/256`) | `45.2%` | `1.4` | `2.3` *(unsafe)* | `OFF` (LAN) |

## 6. Mobile Memory-Safety & Flash-Endurance Guardrails

1. **Zero Dirty-Page Explosion on iOS JetSam:** Never `malloc`+copy the `9.39 GiB` routed expert pool or `970 MiB` `token_embd` into anonymous heap. Keep both in read-only `MAP_SHARED` / `MAP_PRIVATE` file-backed `mmap` regions (`MADV_RANDOM`) so iOS/Android can reclaim cold pages cleanly without triggering JetSam SIGKILL or Android `lmkd`.
2. **Router-Lookahead Async Prefetch:** Immediately after each layer's pinned `F32` router (`ffn_gate_inp.weight`, `80 MiB` total across 40L) selects top-8 expert IDs, dispatch `madvise(MADV_WILLNEED)` for any LRU-missed experts concurrently while executing the layer's pinned `Q8_0` shared expert + attention path (~35% I/O overlap).
3. **Zero Flash-Wear Reads:** Expert paging and `--ple` n-gram lookups are strictly **read-only** (`ACCESS_READ`); zero flash writes occur during inference, preventing NAND P/E wear.
4. **Tiered UX Policy:** Auto-enable local `mmap` LRU on the 4 `LOCAL_MMAP_EXPERT_LRU_ELIGIBLE` flagships (`>=36 GiB` free flash required); gate `iPhone 16 Pro Max` / `16e` behind an explicit opt-in clean-`mmap` experimental toggle (defaulting to Mac LAN host on Wi-Fi); force `PAIRED_LAN_REQUIRED` on `iPhone 15` and `Moto G71 5G` (with small on-device models `0.3B–4B` for offline fallback).

## 7. Verified `llama.cpp` Runtime Audit & CLI Reproduction

Local runtime verified: `llama-completion` / `llama-server` **`version: 1.0.0 (build 12359, commit b1b770d90)`** (`Darwin arm64`) has native **`qwen4exp` + `per_layer_token_embd` + `graph_mtp`** compiled directly into `libllama.dylib`, with `--ple`/`--shard`, `--lazy-mode on`, `--load-mode mmap|dio`, `-ctk q4_0 -ctv q4_0`, `--cpu-moe`/`--n-cpu-moe`/`--moe-cache-mib`, and `--spec-type draft-mtp` (in `llama-server`/`llama-cli`; note `llama-completion` does not expose `--spec-type`, and `--load-mode` supersedes legacy `--no-mmap`).

```bash
# 1. Recommended Mac M2 Max LAN Host invocation (100% resident IQ2_S + lazy SSD n-gram + 4-bit KV + MTP)
llama-server -m Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf \
  --ple Qwen4-35B-A3B-ngram-Q8_0.gguf \
  --load-mode mmap --lazy-mode on \
  -ctk q4_0 -ctv q4_0 -fa on \
  --spec-type draft-mtp --spec-draft-n-max 3

# 2. Run live local POSIX mmap + madvise + F_NOCACHE benchmark and regenerate report + PNG
python3 scripts/benchmark_qwen4_35b_a3b_moe_offload.py \
  --run-live-mmap-bench --slab-mib 256 --output-dir /tmp/qwen4_moe_report

# 3. Verify 100% stdlib unit tests in a bare --without-pip venv (zero network)
python3 -m venv --without-pip /tmp/sw_qwen4_venv
/tmp/sw_qwen4_venv/bin/python -m unittest discover -s scripts/tests -p "test_benchmark_qwen4_35b_a3b_moe_offload.py" -v
```
