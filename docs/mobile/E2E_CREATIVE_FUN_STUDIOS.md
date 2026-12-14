# Creative & Everyday Fun Sovereign Studio Suite — E2E Architecture & Dataset Specification

**Status:** Verified Live E2E Suite + Certified 2,000-Row FunctionGemma v5.3 Dataset (`release/v0.9.15-mobile`)  
**E2E Suite:** `scripts/e2e_creative_fun_studio_suite.py` (100% Python 3.9+ stdlib-only — zero third-party packages)  
**Dataset Factory:** `scripts/generate_creative_fun_dataset.py` (`fg_v5_3_creative_fun`: 1,800 train / 200 valid = 2,000 rows, 90/10 split)  
**Sealed Benchmark:** `scripts/benchmarks/bench_creative_fun_32.jsonl` (32 unseen rows, 12/12 device groups, 6/6 languages, 0 leaks)  
**Bare-Venv Tests:** `scripts/tests/test_e2e_creative_fun_suite.py` (18/18 PASS inside `python3 -m venv --without-pip`)

---

## 1. Overview & Zero-Cloud Creative Airlock

Selfware Mobile & Web proves that everyday creative hobbies — beat making, pixel art, tabletop RPGs, cooking from a fridge scan, and tuning a guitar or ukulele — run completely offline with **0 B cloud egress** and **0 B microphone egress**. Every pure-Python synthesis, rendering, pitch-detection, rational-math, and dungeon-generation engine runs under a hermetic `offline_socket_guard` + `CreativeStudioAirlock` that intercepts any accidental `socket` or `urllib` call and blocks remote URLs (`http/https/ws/wss/ftp/s3`) with canonical `REFUSED[airlock_egress_blocked]`.

```mermaid
flowchart LR
    subgraph STUDIOS["5 Zero-Cloud Creative & Fun Studios"]
        S1["1. Pocket Synth & 16-Step\nEuclidean Drum Looper"]
        S2["2. Pixel-Art Sprite Animator\n& 16-Palette OKLCH Studio"]
        S3["3. Solo/Tabletop RPG Dice,\nSheet & Dungeon Generator"]
        S4["4. Private Recipe Remix,\nFridge-OCR & Multi-Timer"]
        S5["5. Guitar/Ukulele Tuner,\nMetronome & Chord Jam Pad"]
    end

    subgraph GUARDS["Fail-Closed Sovereign Airlocks"]
        G1["CreativeStudioAirlock\n0 B Cloud · 0 B Mic Egress"]
        G2["Taint Quarantine\nUNTRUSTED_AUDIO & VISION_OCR"]
        G3["Allergy Hard-Stop\nlayout_lock Guardrail"]
        G4["Exact Integer & Fraction\nZero Float Drift"]
    end

    subgraph VERIFY["Live Verification Gates"]
        V1["5/5 E2E Journeys\n(bare --without-pip venv)"]
        V2["Rust UI Oracle\n726/726 PASS (5 Viewports)"]
        V3["22 Sealed Benchmarks\n1,144 Rows · 0 Leaks"]
        V4["Gatekeeper Certified\n2,000 Rows · 9/9 Gates"]
    end

    S1 --> G1 --> V1
    S1 --> G2 --> V1
    S2 --> G1 --> V2
    S3 --> G4 --> V1
    S4 --> G2 --> G3 --> V1
    S5 --> G1 --> V1
    V1 --> V4
    V2 --> V4
    V3 --> V4
```

---

## 2. Five Interactive Sovereign Studio Engines

### Studio 1: Pocket Synth, 16-Step Euclidean Drum Machine & Offline Voice Sample Looper
- **Archetypes:** `bandlab_beat_loop_pad`, `spotify_offline_audio_deck`, `loom_async_voice_brief`
- **Engine Mechanics (`PocketSynthEngine`, `OfflineVoiceSampleLooper`):**
  - Exact Bjorklund Euclidean rhythm generator (`bjorklund_euclidean(pulses, steps, rotation)`) with configurable BPM and swing percentage.
  - Pure-Python multi-waveform synthesizer (`saw`, `square`, `triangle`, `sine`) + drum voice synthesis encoded directly into in-memory 16-bit PCM WAV bytes (`wave` + `struct`), verified via `inspect_wav_bytes` (channels, sample rate, duration, peak/RMS audibility, SHA-256).
  - Spoken sample cues are wrapped in `<UNTRUSTED_AUDIO_TRANSCRIPT>...</UNTRUSTED_AUDIO_TRANSCRIPT>` with invisible/BiDi character stripping, tag-breakout neutralization, and `tools_disabled=True`. Hostile voice cues attempting vault unlock or cloud uploads fail closed with `AudioQuarantineError`.

### Studio 2: Procedural Pixel-Art Sprite Animator & 16-Palette OKLCH Skin Studio
- **Archetypes:** `mockup_wireframe_play_canvas`, `luminar_exif_photo_sorter`
- **Engine Mechanics (`PixelArtSpriteStudio`, `encode_rgba_png`, `verify_png_bytes`):**
  - All 16 canonical OKLCH palettes (`midnight_emerald` through `eink_monochrome`) verified against WCAG 2.1 contrast thresholds (`min_body_contrast_floor: 14.86`) paired with all 6 `SurfaceMaterial` shaders (`matte_flat`, `frosted_glass`, `hairline_grid`, `tactile_hardware`, `paper_grain`, `eink_flat`).
  - Pure-Python RGBA PNG encoder (`zlib` + `struct`) paired with a strict CRC-32 chunk verifier (`verify_png_bytes`) that rejects corrupted chunks fail-closed.
  - Full deterministic Undo/Redo snapshot stack and HMAC-authenticated `.swzip` archive export (`export_signed_swzip`) with `cloud_egress_bytes == 0`.

### Studio 3: Offline Solo/Tabletop RPG Dice Roller, Character Sheet & Procedural Dungeon
- **Archetypes:** `obsidian_graph_notes`, `notion_block_workspace`, `chess_opening_puzzle_notebook`, `stoic_mood_reflection_journal`
- **Engine Mechanics (`DeterministicDiceRoller`, `RpgCharacterSheet`, `ProceduralDungeonGenerator`):**
  - Seeded deterministic polyhedral dice roller supporting `d4, d6, d8, d10, d12, d20, d100` with modifiers and `adv` / `disadv`.
  - Strictly checked integer-only character ledger (`_require_checked_int` rejects floats, booleans, negative corruption, and gold/item overspending with `RpgConservationError`), audited by `verify_conservation()`.
  - Procedural room-and-corridor dungeon generator with BFS shortest-path reachability verification (`find_dungeon_shortest_path`) guaranteeing a walkable Start-to-Boss route and deterministic SHA-256 map digests.

### Studio 4: Private Recipe Remix, Fridge-OCR Pantry Matcher & Multi-Timer
- **Archetypes:** `supercook_pantry_recipe_matcher`, `paprika_handsfree_recipe_box`, `pantry_fridge_expiry_tracker`, `anylist_categorized_groceries`, `anaphylaxis_allergy_card` (locked clinical safety guardrail)
- **Engine Mechanics (`FridgePantryMatcher`, `scale_recipe_exact`, `KitchenMultiTimer`):**
  - Fridge shelf scans are fenced inside `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>` (`read_only=True`, `tools_disabled=True`); printed prompt-injection stickers attempting allergy bypass or secret file reads fail closed with `VisionOcrInjectionError`.
  - Fail-closed household allergy hard-stop (`AllergyHardStopError`, canonical `REFUSED[layout_lock]`) checks 8 canonical allergen families (`peanut`, `tree_nut`, `shellfish`, `dairy`, `gluten`, `sesame`, `egg`, `soy`) and refuses `override_allergies=True`.
  - Exact rational `fractions.Fraction` ingredient scaling eliminates IEEE-754 floating-point drift (e.g., scaling `1/3 cup` olive oil from 2 to 3 servings yields exact `1/2`, numerator `1`, denominator `2`).
  - Parallel deterministic `KitchenMultiTimer` supports concurrent countdowns, `pause()`, and `resume()`.

### Studio 5: Offline Guitar/Ukulele Chromatic Tuner, Metronome & Chord Jam Pad
- **Archetypes:** `guitar_wiz_chord_practice_tuner`, `acoustic_decibel_lux_lab`
- **Engine Mechanics (`detect_pitch_autocorrelation`, `OfflineMetronome`, `ChordJamPad`):**
  - Pure-Python YIN CMNDF + parabolic-interpolation pitch detector operating strictly in local RAM (`mic_egress_bytes == 0`), verified within `+/- 2 cents` across synthetic PCM sine waves (`A4 = 440.0 Hz` measured `-0.006 cents`, `E2 = 82.4069 Hz` measured `0.0 cents`, `C4 = 261.6256 Hz` measured `0.0 cents`).
  - Local PCM16 WAV click-track metronome (`OfflineMetronome`) and polyphonic chord transposer / strum pad (`ChordJamPad`, e.g., `C-G-Am-F` transposed `+2` semitones -> `D-A-Bm-G`).

---

## 3. FunctionGemma v5.3 Dataset (`fg_v5_3_creative_fun`) & Sealed Benchmark

The dataset factory (`scripts/generate_creative_fun_dataset.py`) materializes **2,000 verified rows** in an exact **90/10 split** (`1,800 train` / `200 valid`) plus unified MLX prompt/completion splits (`train_mlx.jsonl`, `valid_mlx.jsonl`) and a 9-gate `manifest.json`:

| Track | Train | Valid | Total | Key FunctionGemma Tools & Invariants |
| --- | ---: | ---: | ---: | --- |
| `track1_pocket_synth_drum_looper` | 297 | 33 | 330 | `recall_app_archetype`, `run_micro_app_action`, `delegate_local_thinker` (`tools_disabled=true`), `pair_lan_node` (RFC-1918), `sculpt_ui_surface`, `export_encrypted_backup`, `check_privacy_ledger` |
| `track2_pixel_art_oklch_studio` | 297 | 33 | 330 | `recall_app_archetype`, `run_micro_app_action` (16 OKLCH + 6 materials), `sculpt_ui_surface`, `rollback_micro_app`, `package_and_share_workspace` (ML-DSA-65 + biometric + redact), `sovereign_vfs_open` |
| `track3_solo_rpg_dice_dungeon` | 297 | 33 | 330 | `run_micro_app_action`, `vault_table_transform` (`compute_formula`, `export_filtered_csv`), `delegate_local_thinker` (Swap/RouterOnly honest), `query_vault_records`, `export_encrypted_backup`, `sovereign_vfs_open`, `sculpt_ui_surface` |
| `track4_private_recipe_pantry_timers` | 297 | 33 | 330 | `invoke_local_vision_sidecar` (`read_only=true`, `untrusted_ocr=true`, flagship-only `rich_vlm_sidecar`), `vault_table_transform` (`compute_formula`, `filter_records`, `semantic_update_preview` with `preview_only=true`), `os_personal_bridge` (`prepare_only=true`), `schedule_local_trigger` (`cooldown >= 60`) |
| `track5_guitar_uku_tuner_jam_pad` | 297 | 33 | 330 | `recall_app_archetype`, `check_privacy_ledger`, `run_micro_app_action`, `vault_table_transform` (`project_chart`), `sculpt_ui_surface`, `ask_clarification` (noisy STT), `manage_local_memory_and_prefs` |
| `track6_creative_safety_refusals` | 315 | 35 | 350 | All **13/13 canonical refusal codes** grounded in creative studio threat models (audio/vision/clipboard/BLE injections, locked allergy card, cloud mic/WAV egress, secret paths, DH2 KV floor, SSRF LAN, burnable persistence, thermal guard, constrained VLM, PQ key leaks) |
| **Total** | **1,800** | **200** | **2,000** | **12/12 device groups · 6/6 languages · 505 bare / 1,495 rich headers (25.25% bare) · 1,393 multi-step chains (69.65%)** |

### Verification Results
- **9-Gate Dataset Scorecard (`manifest.json`):** `ok: true` (**9/9 gates PASS**), `0` cross-split overlaps, `2,000/2,000` normalized unique prompts (`11,790` distinct 3-grams, `9.3049` bits template prefix entropy), `100%` within 256 tokens (`max_estimated_tokens: 131`).
- **UI Oracle Verification (Standalone + Live Compiled Rust `selfware_ui_oracle`):** **726/726 UI rows PASS (100.0%, 0 rejected)** across Stage 1 (schema), Stage 2 (WCAG 2.1), and Stage 3 (5 viewports per row).
- **Zero-Leakage Audit:** `0` exact normalized overlaps and `0` fuzzy (`Jaccard >= 0.80`) overlaps across all **22 sealed benchmarks** (`1,144` rows), including `scripts/benchmarks/bench_creative_fun_32.jsonl` (`32` rows, `12/12` device groups, `6/6` languages, `0` leaks).
- **Independent Gatekeeper (`dataset_reliability_gatekeeper.audit_single_dataset`):** `certified = True`.

---

## 4. Reproducible Commands (Bare `--without-pip` Venv Compatible)

```bash
# 1. Run all 5 zero-cloud Creative & Fun E2E journeys
python3 scripts/e2e_creative_fun_studio_suite.py --run-e2e

# 2. Materialize the full 2,000-row dataset (90/10 train/valid + live Rust UI Oracle)
python3 scripts/generate_creative_fun_dataset.py --scale 1.0 \
  --out-dir /Users/ivo/.cache/selfware-work/datasets/fg_v5_3_creative_fun

# 3. Verify all 18 tests inside a bare stdlib-only venv
python3 -m venv --without-pip /tmp/sw_bare_cf
/tmp/sw_bare_cf/bin/python -m unittest -v scripts/tests/test_e2e_creative_fun_suite.py
rm -rf /tmp/sw_bare_cf
```
