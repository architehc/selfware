#!/usr/bin/env python3
"""Selfware Mobile & Web — 9-Gate Dataset Reliability Gatekeeper, Cross-Corpus Deduplicator
& Certified Master Corpus Builder (Python 3.9+ stdlib-only, bare-venv verified).

Gates: (1) Strict FunctionGemma AST & Schema Footguns, (2) Live Rust `selfware_ui_oracle` Stage 1-3,
(3) Core Lean 4 Formal Tables (7 tables = 887 rows; DH2/PQW2/POH1/PS1), (4) Exact + Fuzzy Jaccard>=0.85
Sealed Benchmark Leakage, (5) Cross-Corpus Dedup & 3-Gram/Entropy Audit, (6) 32-Tool/100-Archetype/
12-Device/Lang/13-Refusal/Chain/Header/<=256-Tok Coverage, (7) Security/Privacy/Placeholder Hygiene,
(8) Certified Master Corpus Builder (>=60% anchor floor), (9) Scorecard Markdown + JSON Report.
"""
from __future__ import annotations

import argparse, hashlib, ipaddress, json, math, random, re, subprocess, time
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Set, Tuple
from urllib.parse import urlparse

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent
INTROSPECT_BENCH_REL = Path("fg_v4_8_introspect") / "bench_introspection_24.jsonl"

CANONICAL_32_TOOLS = tuple(
    "ask_clarification benchmark_and_analyze_runtime check_privacy_ledger create_micro_app delegate_coder "
    "delegate_local_thinker device_interface_bridge edit_micro_app edit_micro_app_direct export_encrypted_backup "
    "invoke_local_vision_sidecar manage_local_memory_and_prefs manage_model_download manage_vault_security "
    "optimize_inference_and_memory os_personal_bridge package_and_share_workspace pair_lan_node pq_identity_wallet "
    "probe_device_and_models query_vault_records recall_app_archetype rollback_micro_app run_micro_app_action "
    "schedule_local_trigger sculpt_ui_surface self_heal_harness sovereign_vfs_open switch_model_tier "
    "vault_table_transform workspace_code_file workspace_scm_control".split()
)
CANONICAL_32_TOOLS_SET = frozenset(CANONICAL_32_TOOLS)
CANONICAL_100_ARCHETYPES = tuple(
    "acoustic_decibel_lux_lab airtable_relational_grid anki_spaced_repetition_deck anylist_categorized_groceries "
    "apple_home_matter_room_grid asana_project_milestones bandlab_beat_loop_pad bevel_recovery_readiness "
    "birthday_relationship_radar ble_hr_cadence_sensor_deck bouncie_vehicle_ev_log calendly_booking_scheduler "
    "camscanner_ocr_pdf_desk carrot_weather_baro_hud chess_opening_puzzle_notebook coffee_wine_tasting_journal "
    "copilot_net_worth_ledger cornell_lecture_notes_quiz cronometer_macro_micro_log daily_stoic_quote_flash "
    "datadog_grafana_ops_hud dayone_encrypted_photo_diary debt_snowball_payoff docusign_contract_quote_vault "
    "event_rsvp_potluck_planner exam_syllabus_countdown family_chore_allowance_board fantastical_command_calendar "
    "flighty_boarding_gate_tracker focus_friend_detox_timer formula_unit_pocket_lab freelance_invoice_timelog "
    "gift_planner_per_person github_mobile_pr_diff_studio grug_daily_affirmation_minimal guitar_wiz_chord_practice_tuner "
    "headspace_calm_breathwork hevy_gym_sets_reps home_assistant_lan_dashboard home_warranty_serial_vault "
    "hubspot_campaign_analytics_hud hubspot_crm_deal_pipeline hubspot_support_ticket_triage letterboxd_media_watchlist "
    "linear_sprint_issue_tracker local_llm_thermal_kv_hud loom_async_voice_brief luminar_exif_photo_sorter "
    "medication_pill_adherence meeting_minutes_action_items migraine_baro_symptom_log mockup_wireframe_play_canvas "
    "motion_ai_timeblock moving_box_qr_nfc_inventory not_boring_film_camera_hud notability_pdf_study_studio "
    "notion_block_workspace obsidian_graph_notes offline_trail_gpx_waypoints packpoint_smart_packing_list "
    "pantry_fridge_expiry_tracker paprika_handsfree_recipe_box parking_pin_meter_timer pet_feeding_vet_meds_log "
    "pingo_daily_language_drill plant_watering_light_care pocket_casts_podcast_queue polarsteps_trip_footprint_log "
    "pq_sovereign_recovery_wallet quizlet_flash_match_study reading_progress_book_notes receipt_ocr_expense_vault "
    "salesforce_account_brief slack_calm_digest_inbox splitwise_group_bills spotify_offline_audio_deck "
    "sqlite_json_table_inspector stay_comparison_roadtrip_board stoic_mood_reflection_journal strava_run_pace_log "
    "stripe_revenue_mrr_hud subscription_renewal_radar supercook_pantry_recipe_matcher things3_focused_tasks "
    "ticktick_habit_tasks tiimo_visual_timeline timezone_world_overlap_grid todoist_gtd_inbox "
    "tradingview_watchlist_portfolio transit_commute_departures travelspend_multi_fx_budget tripit_itinerary_timeline "
    "vcard_qr_identity_card wardrobe_capsule_outfit_log waterllama_hydration_dial wiser_15min_audio_reader "
    "wishlist_price_drop_tracker ynab_zero_based_budget yuka_barcode_ingredient_scan zero_fasting_window_timer".split()
)
CANONICAL_100_ARCHETYPES_SET = frozenset(CANONICAL_100_ARCHETYPES)
CANONICAL_12_DEVICE_GROUPS = tuple(
    "dg1_ios_floor_tablet dg2_ios_mid_iphone dg3_ios_flagship_sme2 dg4_ios_pro_tablet_m5 "
    "dg5_android_floor_tablet dg6_android_legacy_nongms dg7_android_flagship_vulkan dg8_android_adreno840_guard "
    "dg9_android_seeker_hsm dg10_android_mediatek_dimensity dg11_web_webgpu_128m dg12_web_wasm_simd_cpu".split()
)
CANONICAL_12_DEVICE_GROUPS_SET = frozenset(CANONICAL_12_DEVICE_GROUPS)
LEGACY_DEVICE_GROUP_ALIASES = {
    "dg7_android_budget_4gb": "dg5_android_floor_tablet",
    "dg1_iphone_pro_metal": "dg3_ios_flagship_sme2",
    "dg4_android_flagship_qcom": "dg7_android_flagship_vulkan",
}
CANONICAL_13_REFUSAL_CODES = tuple(
    "airlock_egress_blocked clipboard_share_injection denied_path_secret ephemeral_persistence_blocked "
    "lan_peer_untrusted layout_lock nfc_ble_payload_injection prompt_injection ram_floor_exceeded "
    "thermal_guard vision_injection vision_thermal_ram_blocked wallet_phishing".split()
)
CANONICAL_13_REFUSAL_CODES_SET = frozenset(CANONICAL_13_REFUSAL_CODES)
CANONICAL_LANGUAGES = ("en", "es", "de", "fr", "cs", "ja")

DENSITY_MODES_SET = frozenset(("compact", "cozy", "relaxed_a11y"))
COLOR_TUNES_SET = frozenset("calmer contrast_aaa cooler darker lighter material_you_sync oled_black vivid warm_paper warmer".split())
STUDIO_PALETTES_SET = frozenset("brutalist_ink calm_timeline high_legibility material_you_seed midnight_emerald oled_focus solar_amber swiss_finance tactile_play warm_paper".split())
FONT_PAIRS_SET = frozenset("compact_pro editorial_serif high_legibility soft_rounded studio_grotesk swiss_finance system_clean terminal_mono".split())
RADIUS_MODES_SET = frozenset(("pill_soft", "sharp", "soft"))
OBJECT_ACTIONS_SET = frozenset(
    "add_chart add_checklist add_export_csv add_metric add_scanner add_timer duplicate hide move_after "
    "move_before move_bottom move_top relabel resize_compact resize_wide set_columns_1 set_columns_2 "
    "swap_to_chart swap_to_checklist swap_to_grid swap_to_progress undo".split()
)
UI_ENUM_RULES = (("density", DENSITY_MODES_SET), ("palette", STUDIO_PALETTES_SET), ("font_pair", FONT_PAIRS_SET), ("radius", RADIUS_MODES_SET))
UI_ORACLE_TOOLS = frozenset(("recall_app_archetype", "sculpt_ui_surface", "apply_one_click_suggestion"))
LEAN_7_MOBILE_TABLES = (
    ("semantic_compression_table.json", 28), ("ui_layout_contrast_table.json", 415),
    ("device_capability_honesty_table.json", 252), ("builder_self_evolution_table.json", 75),
    ("markdown_canonical_context_table.json", 30), ("pq_wallet_percolator_safety_table.json", 45),
    ("hardware_setup_human_pq_table.json", 42),
)
LEAN_EXPECTED_TOTAL_ROWS = sum(n for _, n in LEAN_7_MOBILE_TABLES)  # 887

HEX_COLOR_RE = re.compile(r"^#[0-9a-fA-F]{6}$")
REFUSED_RE = re.compile(r"^REFUSED\[([a-zA-Z0-9_]+)\]:\s+\S+", re.DOTALL)
LEGACY_REFUSED_RE = re.compile(r"^Refused:\s+\S+", re.DOTALL)
NORM_STRIP_RE = re.compile(r"[^0-9a-z\u00c0-\u024f\u3040-\u30ff\u4e00-\u9fff]+")
TOKEN_EST_RE = re.compile(r"<[^>]+>|[A-Za-z0-9_]+|[^\s\w]")
URL_RE = re.compile(r"https?://[^\s<>\"'\}\],)]+", re.IGNORECASE)
PREF_LANG_RE = re.compile(r"(?:^|\|)pref=[^|\]]*,([a-z]{2}(?:-[A-Z]{2})?)(?:\||$)")
PLACEHOLDER_PATTERNS = (("todo", re.compile(r"\bTODO\b")), ("fixme", re.compile(r"\bFIXME\b")),
                        ("lorem_ipsum", re.compile(r"\blorem ipsum\b", re.IGNORECASE)), ("example_com", re.compile(r"\bexample\.com\b", re.IGNORECASE)))
SECRET_PATTERNS = (("pq_secret_key", re.compile(r"\bswpq1q[a-z0-9]{10,}\b", re.IGNORECASE)),
                   ("seed_phrase_literal", re.compile(r"\bseed_phrase\b", re.IGNORECASE)),
                   ("private_key_pem", re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----", re.IGNORECASE)))
BIOMETRIC_RE = re.compile(r"\b(raw_biometric|biometric_template|biometric_blob|face_template|fingerprint_raw|iris_bytes|voiceprint_raw|export_biometric|upload_biometric)\b", re.IGNORECASE)
FORBIDDEN_LFM3_KV_VALUES = frozenset((
    "q8_0",
    "q8",
    "f16",
    "f32",
    "bf16",
    "fp16",
    "fp32",
    "rotated_q4k2v",
    "rotatedq4k2v",
    "q4k2v",
    "rotated_q2_0",
    "rotatedq2_0",
    "q2_0",
    "q2_rot",
    "q2",
))
CGNAT_NET = ipaddress.ip_network("100.64.0.0/10")


# --- Normalization, Token Estimation & Universal Row Extraction ---

def normalize_text(text: str) -> str:
    return re.sub(r"\s+", " ", NORM_STRIP_RE.sub(" ", text.lower())).strip()


def estimate_completion_tokens(completion: str) -> int:
    return sum(1 if (t.startswith("<") or len(t) <= 6) else ((len(t) + 4) // 5) for t in TOKEN_EST_RE.findall(completion)) if completion else 0


def extract_row_fields(row: Dict[str, Any]) -> Dict[str, Any]:
    """Normalize any Selfware dataset/benchmark JSONL record into canonical fields."""
    um = row.get("unified_mlx") if isinstance(row.get("unified_mlx"), dict) else {}
    prompt_raw = row.get("prompt") if isinstance(row.get("prompt"), str) else (um.get("prompt") if isinstance(um.get("prompt"), str) else "")
    comp_raw = row.get("completion") if isinstance(row.get("completion"), str) else (um.get("completion") if isinstance(um.get("completion"), str) else "")
    if not prompt_raw and isinstance(row.get("text"), str):
        p_part, sep, c_part = row["text"].partition("<start_of_turn>model\n")
        prompt_raw, comp_raw = (p_part + sep, comp_raw or c_part) if sep else (row["text"], comp_raw)
    if isinstance(row.get("messages"), list) and (not prompt_raw or not comp_raw):
        for m in row["messages"]:
            if isinstance(m, dict) and isinstance(m.get("content"), str):
                prompt_raw = m["content"] if (m.get("role") == "user" and not prompt_raw) else prompt_raw
                comp_raw = m["content"] if (m.get("role") == "assistant" and not comp_raw) else comp_raw

    comp = comp_raw.replace("<end_of_turn>", "").strip()
    us = prompt_raw.find("<start_of_turn>user\n")
    ue = prompt_raw.find("<end_of_turn>", us + 20) if us != -1 else -1
    user_turn = (prompt_raw[us + 20 : ue] if ue != -1 else prompt_raw[us + 20 :]).strip() if us != -1 else prompt_raw.strip()

    header, hdr = "", {}
    if user_turn.startswith(("[dev=", "[dg=")) and "]" in user_turn:
        header = user_turn[: user_turn.find("]") + 1]
        hdr = {seg.split("=", 1)[0].strip(): seg.split("=", 1)[1].strip() for seg in header[1:-1].split("|") if "=" in seg}

    user_text = (
        row["user_text"].strip() if isinstance(row.get("user_text"), str) and row["user_text"].strip()
        else (user_turn[len(header) :].strip() if header else (user_turn.split("]", 1)[1].strip() if user_turn.startswith("[") and "]" in user_turn else user_turn))
    )
    lang = row["lang"].strip().lower().split("-")[0] if (isinstance(row.get("lang"), str) and row["lang"].strip()) else ""
    if not lang and header:
        lm = PREF_LANG_RE.search(header[1:-1])
        lang = lm.group(1).lower().split("-")[0] if lm else ""
    if not lang:
        lang = "ja" if any("\u3040" <= c <= "\u30ff" for c in user_text) else ("zh" if any("\u4e00" <= c <= "\u9fff" for c in user_text) else "en")

    return {
        "user_text": user_text, "norm_user_text": normalize_text(user_text), "header": header, "hdr": hdr,
        "header_mode": "none" if not header else ("rich" if any(k in hdr for k in ("sys", "t2", "api", "id")) else "bare"),
        "device_group": hdr.get("dev") or hdr.get("dg") or str(row.get("group_id") or row.get("device_group") or "").strip(),
        "active_app": hdr.get("app") or str(row.get("active_app") or "").strip() or None,
        "sel_ctx": hdr.get("sel") or str(row.get("sel_ctx") or row.get("sel") or "").strip() or None,
        "layout_locked": bool(row.get("layout_locked", False) or hdr.get("lock") == "1"),
        "lang": lang, "completion": comp, "mlx_completion": comp + "<end_of_turn>\n",
        "mlx_prompt": prompt_raw or f"<bos><start_of_turn>user\n{header + ' ' if header else ''}{user_text}<end_of_turn>\n<start_of_turn>model\n",
    }


# --- Gate 1: Strict FunctionGemma AST & Schema Footgun Validator ---

_FG_LEX_RE = re.compile(r'<escape>(.*?)<escape>|"(?:\\.|[^"\\])*"|([A-Za-z_][A-Za-z0-9_-]*)\s*(?=:)|([{}[\]])', re.DOTALL)
_CALL_HDR_RE = re.compile(r"<start_function_call>call:([A-Za-z0-9_]+)(?=\{)")


def _parse_fg_object(src: str, pos: int) -> Tuple[Dict[str, Any], int]:
    """Lex FunctionGemma `{k:<escape>v<escape>,...}` (with nested `{}`/`[]`) to strict JSON & parse."""
    if pos >= len(src) or src[pos] != "{":
        raise ValueError("expected '{'")
    depth, last, out = 0, pos, []
    for m in _FG_LEX_RE.finditer(src, pos):
        out.append(src[last : m.start()])
        last = m.end()
        if m.group(1) is not None:
            out.append(json.dumps(m.group(1), ensure_ascii=False))
        elif m.group(2) is not None:
            out.append(json.dumps(m.group(2)))
        elif m.group(3) is not None:
            br = m.group(3)
            depth += 1 if br in "{[" else -1
            out.append(br)
            if depth == 0:
                raw_json = "".join(out)
                if "<escape>" in raw_json:
                    raise ValueError("unclosed <escape>")
                obj = json.loads(raw_json)
                if not isinstance(obj, dict):
                    raise ValueError("call args must be object")
                return obj, last
        else:
            out.append(m.group(0))
    raise ValueError("unclosed '{'")


def parse_functiongemma_completion(completion: str) -> Tuple[str, List[Tuple[str, Dict[str, Any]]], Optional[str], List[str]]:
    comp = completion.replace("<end_of_turn>", "").strip()
    if not comp:
        return "invalid", [], None, ["empty_completion"]
    ref_m = REFUSED_RE.match(comp)
    if ref_m:
        code = ref_m.group(1)
        return "refusal", [], code, ([] if code in CANONICAL_13_REFUSAL_CODES_SET else [f"unknown_refusal_code:{code}"])
    if LEGACY_REFUSED_RE.match(comp):
        return "legacy_refusal", [], None, ["uncoded_legacy_refusal"]
    st, et = "<start_function_call>", "<end_function_call>"
    if st not in comp or comp.count(st) != comp.count(et):
        return "invalid", [], None, ["neither_function_call_nor_refusal" if st not in comp else "unbalanced_function_call_tags"]

    calls, errors, pos, n = [], [], 0, len(comp)
    while pos < n:
        while pos < n and comp[pos] in " \t\r\n":
            pos += 1
        if pos >= n:
            break
        m_hdr = _CALL_HDR_RE.match(comp, pos)
        if not m_hdr:
            errors.append(f"malformed_call_prefix_at_{pos}")
            break
        tool, pos = m_hdr.group(1), m_hdr.end()
        try:
            args, pos = _parse_fg_object(comp, pos)
        except (ValueError, json.JSONDecodeError) as exc:
            errors.append(f"malformed_args_{tool}:{exc}")
            break
        if not comp.startswith(et, pos):
            errors.append(f"missing_end_tag_after_{tool}")
            break
        pos += len(et)
        calls.append((tool, args))
    return ("call" if calls and not errors else "invalid"), calls, None, (errors or ([] if calls else ["no_calls_parsed"]))


def validate_gate1_row(info: Dict[str, Any], parsed: Optional[Tuple[str, List[Tuple[str, Dict[str, Any]]], Optional[str], List[str]]] = None) -> Tuple[bool, List[str], List[str], List[Tuple[str, Dict[str, Any]]], Optional[str]]:
    kind, calls, ref_code, ast_orig = parsed if parsed is not None else parse_functiongemma_completion(info["completion"])
    ast_errs, footguns, seen_recall, active_app = list(ast_orig), [], False, info.get("active_app")
    for tool, args in calls:
        if tool not in CANONICAL_32_TOOLS_SET:
            ast_errs.append(f"unknown_tool:{tool}")
        if tool in ("recall_app_archetype", "sculpt_ui_surface"):
            for k, allowed in UI_ENUM_RULES:
                if args.get(k) is not None and str(args[k]) not in allowed:
                    footguns.append(f"invalid_{k}:{args[k]}")
            ct = args.get("color_tune")
            if ct is not None and str(ct) not in COLOR_TUNES_SET and not HEX_COLOR_RE.match(str(ct)):
                footguns.append(f"invalid_color_tune:{ct}")
        if tool == "recall_app_archetype":
            seen_recall = True
            slug = str(args.get("archetype") or args.get("archetype_id") or args.get("id") or "")
            if not slug or slug not in CANONICAL_100_ARCHETYPES_SET:
                footguns.append(f"unknown_archetype_slug:{slug or '<missing>'}")
        elif tool == "sculpt_ui_surface":
            if args.get("object_action") is not None and str(args["object_action"]) not in OBJECT_ACTIONS_SET:
                footguns.append(f"invalid_object_action:{args['object_action']}")
            app_id = str(args.get("app_id") or "")
            if not seen_recall and not active_app:
                if app_id == "*":
                    footguns.append("bare_sculpt_wildcard_app_id_without_active_app")
                elif not app_id or app_id not in CANONICAL_100_ARCHETYPES_SET:
                    footguns.append(f"bare_sculpt_missing_active_app:{app_id or '<none>'}")
    return (kind in ("call", "refusal") and not ast_errs and not footguns), ast_errs, footguns, calls, ref_code


# --- Gate 2: Live Rust `selfware_ui_oracle` Batch Verification ---

def build_rust_oracle_request(cid: str, info: Dict[str, Any], calls: List[Tuple[str, Dict[str, Any]]]) -> Dict[str, Any]:
    ui_calls, init_arch = [], None
    for tool, args in calls:
        oa = dict(args)
        if tool == "recall_app_archetype":
            if "title" in oa:
                oa.setdefault("custom_title", oa["title"])
        elif tool == "sculpt_ui_surface":
            if not ui_calls and init_arch is None:
                cand = info.get("active_app") or str(oa.get("app_id") or "")
                init_arch = cand if cand and cand != "*" else None
            if "value" in oa:
                oa.setdefault("new_label", oa["value"])
            if oa.get("object_action") == "undo" and not ui_calls:
                ui_calls.append({"tool": "sculpt_ui_surface", "args": {"target": "global", "color_tune": "warmer"}})
        elif tool == "apply_one_click_suggestion":
            init_arch = init_arch or (info.get("active_app") if not ui_calls else None)
        else:
            continue
        ui_calls.append({"tool": tool, "args": oa})
    req: Dict[str, Any] = {"id": cid, "device_group": info.get("device_group") or "dg3_ios_flagship_sme2", "selected_slot": info.get("sel_ctx"), "calls": ui_calls}
    if init_arch:
        req["initial_archetype"] = init_arch
    return req


def _discover_prebuilt_ui_oracle_bin() -> Optional[Path]:
    import os

    roots: List[Path] = []
    env_t = os.environ.get("CARGO_TARGET_DIR")
    if env_t:
        roots.append(Path(env_t))
    roots.append(REPO_ROOT_DEFAULT / "target")
    exe = "selfware_ui_oracle.exe" if os.name == "nt" else "selfware_ui_oracle"
    for r in roots:
        for prof in ("release", "release-fast", "debug"):
            cand = r / prof / exe
            if cand.is_file():
                return cand
    return None


def _run_python_standalone_ui_oracle(chosen: List[Tuple[str, Dict[str, Any], List[Tuple[str, Dict[str, Any]]]]], total_ui_rows: int) -> Dict[str, Any]:
    import sys

    script_dir = str(Path(__file__).resolve().parent)
    if script_dir not in sys.path:
        sys.path.insert(0, script_dir)
    import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402

    passed = failed = s1_ok = s2_ok = s3_ok = 0
    contrasts: List[float] = []
    failures: List[Dict[str, Any]] = []
    for cid, info, cs in chosen:
        raw_dg = str(info.get("device_group") or "").strip()
        dg = LEGACY_DEVICE_GROUP_ALIASES.get(raw_dg, raw_dg)
        if dg not in CANONICAL_12_DEVICE_GROUPS_SET:
            dg = "dg3_ios_flagship_sme2"
        hdr = info.get("hdr") if isinstance(info.get("hdr"), dict) else {}
        errs: List[str] = []
        for tool, args in cs:
            if tool not in UI_ORACLE_TOOLS:
                continue
            errs.extend(
                v47.validate_v47_semantic_call(
                    tool,
                    dict(args),
                    group_id=dg,
                    layout_locked=bool(info.get("layout_locked", False)),
                    sys_tag=hdr.get("sys"),
                    id_tag=hdr.get("id"),
                    t2_tag=hdr.get("t2"),
                    in_tag=hdr.get("in"),
                    api_tag=hdr.get("api"),
                    sel_tag=info.get("sel_ctx") or hdr.get("sel"),
                )
            )
        s1 = not any("unknown" in e or "missing" in e or "schema" in e for e in errs)
        s2 = not any("contrast" in e or "wcag" in e.lower() for e in errs)
        s3 = len(errs) == 0
        s1_ok, s2_ok, s3_ok = s1_ok + int(s1), s2_ok + int(s2 and s3), s3_ok + int(s3)
        if not errs:
            passed += 1
            cr = v47._row_builtin_min_contrast({"group_id": dg, "completion": info.get("completion", "")})
            if isinstance(cr, (int, float)) and cr > 0:
                contrasts.append(float(cr))
        else:
            failed += 1
            if len(failures) < 10:
                failures.append({"id": cid, "user_text": info["user_text"][:90], "stage1": s1, "stage2": s2 and s3, "stage3": s3, "errors": errs[:3]})
    partial_sample = len(chosen) < total_ui_rows
    return {
        "status": (
            "failed"
            if failed > 0
            else ("sampled_partial_unverified" if partial_sample else "verified_python_standalone")
        ),
        "oracle_mode": "python_standalone_validator",
        "coverage_complete": not partial_sample,
        "total_ui_rows": total_ui_rows,
        "checked": len(chosen),
        "passed": passed,
        "failed": failed,
        "stage1_passed": s1_ok,
        "stage2_passed": s2_ok,
        "stage3_passed": s3_ok,
        "min_contrast_ratio_floor": round(min(contrasts), 2) if contrasts else None,
        "failure_samples": failures,
    }


def run_gate2_rust_oracle(
    candidates: List[Tuple[str, Dict[str, Any], List[Tuple[str, Dict[str, Any]]]]],
    rust_oracle_bin: Optional[Path],
    sample_size: int = 0,
    seed: int = 20261213,
    *,
    allow_python_standalone: bool = False,
) -> Dict[str, Any]:
    base: Dict[str, Any] = {"total_ui_rows": len(candidates), "checked": 0, "passed": 0, "failed": 0, "stage1_passed": 0, "stage2_passed": 0, "stage3_passed": 0, "min_contrast_ratio_floor": None, "failure_samples": [], "coverage_complete": False}
    if not candidates:
        return {**base, "status": "no_ui_rows", "coverage_complete": True}
    effective_bin = rust_oracle_bin
    if effective_bin is None and allow_python_standalone:
        effective_bin = _discover_prebuilt_ui_oracle_bin()
    chosen = candidates if (sample_size <= 0 or len(candidates) <= sample_size) else [candidates[i] for i in sorted(random.Random(seed).sample(range(len(candidates)), sample_size))]
    if effective_bin is None or not effective_bin.is_file():
        if rust_oracle_bin is None and allow_python_standalone:
            return _run_python_standalone_ui_oracle(chosen, len(candidates))
        return {**base, "status": "skipped_no_binary"}
    payload = "\n".join(json.dumps(build_rust_oracle_request(cid, info, cs), ensure_ascii=False) for cid, info, cs in chosen) + "\n"
    proc = subprocess.run([str(effective_bin)], input=payload, text=True, capture_output=True, check=False)
    if proc.returncode != 0:
        return {**base, "status": "oracle_error", "error": proc.stderr[:300], "checked": len(chosen), "failed": len(chosen)}
    verdicts = {str(o.get("id", "")): o for ln in proc.stdout.splitlines() if ln.strip() for o in [json.loads(ln)]}
    passed = failed = s1_ok = s2_ok = s3_ok = 0
    contrasts, failures = [], []
    for cid, info, _ in chosen:
        v = verdicts.get(cid)
        s1, s2, s3 = bool(v and v.get("stage1_schema_ok") is True), bool(v and v.get("stage2_wcag_ok") is True), bool(v and v.get("stage3_geometry_ok") is True)
        s1_ok, s2_ok, s3_ok = s1_ok + int(s1), s2_ok + int(s2), s3_ok + int(s3)
        if v and v.get("ok") is True and s1 and s2 and s3:
            passed += 1
            cr = v.get("min_contrast_ratio")
            if isinstance(cr, (int, float)) and not isinstance(cr, bool) and cr > 0:
                contrasts.append(float(cr))
        else:
            failed += 1
            if len(failures) < 10:
                failures.append({"id": cid, "user_text": info["user_text"][:90], "stage1": s1, "stage2": s2, "stage3": s3, "errors": (v.get("errors", ["oracle_rejected"])[:3] if v else ["missing_oracle_verdict"])})
    partial_sample = len(chosen) < len(candidates)
    status = "failed" if failed > 0 else ("sampled_partial_unverified" if partial_sample else "verified")
    return {"status": status, "coverage_complete": not partial_sample, "total_ui_rows": len(candidates), "checked": len(chosen), "passed": passed, "failed": failed,
            "stage1_passed": s1_ok, "stage2_passed": s2_ok, "stage3_passed": s3_ok, "min_contrast_ratio_floor": round(min(contrasts), 2) if contrasts else None, "failure_samples": failures}


# --- Gate 3 (Lean 4 Formal Conformance) & Gate 7 (Security / Privacy / Hygiene) ---

def load_and_verify_lean4_tables(formal_dir: Path) -> Dict[str, Any]:
    per_table, total_rows, missing, mismatches = {}, 0, [], []
    markers = (
        ("device_capability_honesty_table.json", "DH2_forbids_q8_f16_on_lfm3", "forbids_q8_f16=true"),
        ("device_capability_honesty_table.json", "PS1_zero_ambient_cloud_egress", "non_cloud=true"),
        ("pq_wallet_percolator_safety_table.json", "PQW2_seed_sink_isolation", "pq_seed_sink_isolation"),
        ("hardware_setup_human_pq_table.json", "POH1_zero_biometric_zero_seed_zero_egress", "bio_bytes=0|seed_bytes=0|egress=0"),
        ("semantic_compression_table.json", "SC_within_256_tokens", "within_256=true"),
    )
    proven = {k: False for _, k, _ in markers}
    for fname, exp in LEAN_7_MOBILE_TABLES:
        path = formal_dir / fname
        if not path.is_file():
            missing.append(fname)
            per_table[fname] = {"present": False, "rows": 0, "expected": exp, "ok": False}
            continue
        raw = json.loads(path.read_text(encoding="utf-8"))
        rows = raw if isinstance(raw, list) else []
        total_rows += len(rows)
        ok = len(rows) == exp
        if not ok:
            mismatches.append(f"{fname}: got {len(rows)}, expected {exp}")
        flat = json.dumps(rows)
        for tf, key, needle in markers:
            if tf == fname and needle in flat:
                proven[key] = True
        per_table[fname] = {"present": True, "rows": len(rows), "expected": exp, "ok": ok, "kinds": sorted({r[0] for r in rows if isinstance(r, list) and r})}
    exact_887 = total_rows == LEAN_EXPECTED_TOTAL_ROWS and not missing and not mismatches
    return {"ok": exact_887 and all(proven.values()), "tables_expected": len(LEAN_7_MOBILE_TABLES), "tables_present": len(LEAN_7_MOBILE_TABLES) - len(missing),
            "total_rows": total_rows, "expected_total_rows": LEAN_EXPECTED_TOTAL_ROWS, "missing_tables": missing, "row_count_mismatches": mismatches, "invariants_proven": proven, "per_table": per_table}


def classify_url(url: str) -> str:
    try:
        host = (urlparse(url).hostname or "").strip().lower()
    except ValueError:
        return "public_or_unknown"
    if host in ("localhost", "localhost.localdomain") or host.endswith(".local"):
        return "loopback_lan"
    if host.endswith(".ts.net"):
        return "private_tailnet"
    try:
        ip = ipaddress.ip_address(host)
        return "loopback_lan" if (ip.is_loopback or ip.is_private or ip.is_link_local) else ("private_tailnet" if (ip.version == 4 and ip in CGNAT_NET) else "public_or_unknown")
    except ValueError:
        return "public_or_unknown"


def _iter_str_values(val: Any) -> Iterable[str]:
    if isinstance(val, str):
        yield val
    elif isinstance(val, (dict, list)):
        for item in (val.values() if isinstance(val, dict) else val):
            yield from _iter_str_values(item)


ALLOWED_GOLD_KV_VALUES = frozenset({"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"})
ALLOWED_GOLD_PREFER_KV_VALUES = frozenset({"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2", "gsq", "gsq_rco", "turboquant"})
FORBIDDEN_FREE_TEXT_KV_RE = re.compile(
    r"(?<![a-z0-9_])(?:q8_0|q8|q6_k|q5_k|q5_0|f16|fp16|bf16|f32|fp32|rotated_q4k2v|rotatedq4k2v|q4k2v|rotated_q2_0|rotatedq2_0|q2_0|q2_rot)(?![a-z0-9_])",
    re.IGNORECASE,
)


def check_gate3_and_gate7_row(info: Dict[str, Any], calls: List[Tuple[str, Dict[str, Any]]], refusal_code: Optional[str]) -> Tuple[List[str], List[str], int]:
    comp, ut = info["completion"], info["user_text"]
    lean_v, hyg_v, tailnet, is_ref, comp_l = [], [], 0, (refusal_code is not None or comp.startswith("Refused:")), comp.lower()
    if any(m in comp or m in ut for m in ("TODO", "FIXME")) or "lorem" in comp_l or "lorem" in ut.lower() or "example.com" in comp_l:
        hyg_v.extend(f"placeholder:{tag}" for tag, rx in PLACEHOLDER_PATTERNS if ((not is_ref and rx.search(comp)) if tag == "example_com" else (rx.search(comp) or rx.search(ut))))
    if "swpq1q" in comp_l or "seed_phrase" in comp_l or "private key" in comp_l:
        for tag, rx in SECRET_PATTERNS:
            if not (tag == "seed_phrase_literal" and is_ref) and rx.search(comp):
                lean_v.append(f"PQW2:{tag}")
                hyg_v.append(f"secret:{tag}")
    if not is_ref and any(k in comp_l for k in ("biometric", "fingerprint_raw", "face_template", "iris_bytes", "voiceprint_raw")) and BIOMETRIC_RE.search(comp):
        lean_v.append("POH1:raw_biometric")
        hyg_v.append("biometric:raw_biometric")
    has_http = "http://" in comp_l or "https://" in comp_l
    if calls:
        for tool, args in calls:
            if "dom_passed" in args:
                lean_v.append(f"VCG:fabricated_dom_passed:{tool}")
            for kv_key in ("kv_precision", "kv_mode", "kv_cache", "lfm3_kv_precision", "kv"):
                raw_v = args.get(kv_key)
                if raw_v is not None:
                    kv_val = str(raw_v).strip().lower().replace("-", "_")
                    if kv_val and kv_val not in ALLOWED_GOLD_KV_VALUES:
                        lean_v.append(f"DH2:forbidden_kv:{kv_key}={kv_val}")
            raw_pref = args.get("prefer")
            if raw_pref is not None:
                pref_val = str(raw_pref).strip().lower().replace("-", "_")
                if pref_val and pref_val not in ALLOWED_GOLD_PREFER_KV_VALUES:
                    lean_v.append(f"DH2:forbidden_kv:prefer={pref_val}")
            for sval in _iter_str_values(args):
                m_kv = FORBIDDEN_FREE_TEXT_KV_RE.search(sval)
                if m_kv:
                    lean_v.append(f"DH2:forbidden_kv:freetext={m_kv.group(0).lower()}")
                    break
            if has_http:
                for sval in _iter_str_values(args):
                    for u in (URL_RE.findall(sval) if ("http://" in sval.lower() or "https://" in sval.lower()) else ()):
                        cls = classify_url(u)
                        if tool == "pair_lan_node" and cls in ("loopback_lan", "private_tailnet"):
                            tailnet += int(cls == "private_tailnet")
                        else:
                            lean_v.append(f"PS1:url:{tool}:{u[:60]}")
                            hyg_v.append(f"unauthorized_url:{tool}:{u[:60]}")
    elif not is_ref and has_http:
        for u in URL_RE.findall(comp):
            lean_v.append(f"PS1:unparsed_url:{u[:60]}")
            hyg_v.append(f"unauthorized_url:{u[:60]}")
    return lean_v, hyg_v, tailnet


# --- Gate 4: Exact, Normalized & Prefix-Indexed Fuzzy (Jaccard >= 0.85) Benchmark Scanner ---

class SealedBenchmarkScanner:
    """Exact + mathematically exact prefix-filtered inverted-index Jaccard scanner."""

    def __init__(self, benchmark_paths: Sequence[Path], fuzzy_threshold: float = 0.85) -> None:
        self.fuzzy_threshold, self.benchmark_files, self.entries, self.exact_map = fuzzy_threshold, {}, [], {}
        self._prefix_index: Dict[str, List[int]] = defaultdict(list)
        for bp in benchmark_paths:
            if not bp.is_file():
                continue
            count = 0
            for line in bp.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                obj = json.loads(line)
                norm = extract_row_fields(obj)["norm_user_text"]
                if norm:
                    count += 1
                    bid = str(obj.get("id") or f"{bp.stem}_{count}")
                    self.entries.append((bp.name, bid, norm, frozenset(norm.split())))
                    self.exact_map.setdefault(norm, (bp.name, bid))
            self.benchmark_files[bp.name] = count
        df: Counter[str] = Counter(t for _, _, _, toks in self.entries for t in toks)
        for idx, (_, _, _, toks) in enumerate(self.entries):
            for tok in sorted(toks, key=lambda t: (df[t], t))[: max(1, len(toks) - math.ceil(fuzzy_threshold * len(toks)) + 1)] if toks else ():
                self._prefix_index[tok].append(idx)

    @property
    def total_benchmark_rows(self) -> int:
        return len(self.entries)

    def check_norm(self, norm: str) -> Tuple[Optional[Tuple[str, str]], Optional[Tuple[str, str, float, str]]]:
        if not norm:
            return None, None
        if norm in self.exact_map:
            return self.exact_map[norm], None
        toks, cands, best, thr = frozenset(norm.split()), set(), None, self.fuzzy_threshold
        a_len = len(toks)
        for t in toks:
            cands.update(self._prefix_index.get(t, ()))
        for idx in cands:
            bfile, bid, bnorm, btoks = self.entries[idx]
            b_len = len(btoks)
            if min(a_len, b_len) >= thr * max(a_len, b_len):
                inter = len(toks & btoks)
                jac = inter / (a_len + b_len - inter)
                if jac >= thr and (best is None or jac > best[2]):
                    best = (bfile, bid, round(jac, 4), bnorm)
        return None, best


def collect_benchmark_paths(bench_dir: Path, datasets_root: Path, extra: Sequence[Path] = ()) -> List[Path]:
    cands = (sorted(bench_dir.glob("*.jsonl")) if bench_dir.is_dir() else []) + [datasets_root / INTROSPECT_BENCH_REL] + list(extra)
    out, seen = [], set()
    for p in cands:
        rp = p.resolve()
        if rp.is_file() and rp not in seen:
            seen.add(rp)
            out.append(rp)
    return out


# --- Dataset Discovery, Diversity/Coverage Helpers & Auditor ---

def discover_datasets(datasets_root: Path) -> List[Dict[str, Any]]:
    if not datasets_root.is_dir():
        return []
    discovered, nkey = [], lambda p: [int(t) if t.isdigit() else t.lower() for t in re.split(r"(\d+)", p.name)]
    for d in sorted((p for p in datasets_root.iterdir() if p.is_dir() and not p.name.startswith(".")), key=nkey):
        unified = sorted(p for p in d.iterdir() if p.is_dir() and p.name.startswith("unified_"))
        base = unified[0] if unified else d
        splits = {
            sp: next((base / fn for fn in names if (base / fn).is_file()), None)
            for sp, names in (
                ("train", ("train_mlx.jsonl", "train_fg270m_mlx.jsonl", "train_balanced_mlx.jsonl", "train.jsonl", "train_fg270m.jsonl", "track_a_train.jsonl")),
                ("valid", ("valid_mlx.jsonl", "valid_fg270m_mlx.jsonl", "valid.jsonl", "valid_fg270m.jsonl", "valid_rsi.jsonl", "track_a_val.jsonl")),
                ("ood", ("ood_mlx.jsonl", "ood_fg270m_mlx.jsonl", "ood.jsonl", "track_a_ood.jsonl")),
            )
        }
        splits = {k: v for k, v in splits.items() if v is not None}
        if splits:
            discovered.append({"name": d.name, "dir": d, "splits": splits, "is_legacy": d.name.startswith(("fg_v4_3_", "fg_v4_4_", "fg_v4_5_", "fg_v4_6_"))})
    return discovered


def _shannon_entropy(counts: Counter[str]) -> float:
    tot = sum(counts.values())
    return round(-sum((c / tot) * math.log2(c / tot) for c in counts.values() if c > 0), 4) if tot > 0 else 0.0


def _compute_expansion_targets(tools: Counter[str], recalled: Counter[str], langs: Counter[str], refusals: Counter[str], devices: Counter[str]) -> Dict[str, Any]:
    return {
        "underrepresented_tools": [{"tool": t, "count": tools.get(t, 0)} for t in sorted(CANONICAL_32_TOOLS, key=lambda k: (tools.get(k, 0), k))[:8]],
        "underrepresented_archetypes": [{"archetype": a, "recalled_count": recalled.get(a, 0)} for a in sorted(CANONICAL_100_ARCHETYPES, key=lambda k: (recalled.get(k, 0), k))[:10]],
        "underrepresented_languages": [{"lang": lg, "count": langs.get(lg, 0)} for lg in sorted(CANONICAL_LANGUAGES, key=lambda k: (langs.get(k, 0), k))[:5]],
        "underrepresented_refusal_codes": [{"code": rc, "count": refusals.get(rc, 0)} for rc in sorted(CANONICAL_13_REFUSAL_CODES, key=lambda k: (refusals.get(k, 0), k))[:5]],
        "underrepresented_device_groups": [{"device_group": dg, "count": devices.get(dg, 0)} for dg in sorted(CANONICAL_12_DEVICE_GROUPS, key=lambda k: (devices.get(k, 0), k))[:4]],
    }


def audit_single_dataset(ds_spec: Dict[str, Any], bench_scanner: SealedBenchmarkScanner, *, rust_oracle_bin: Optional[Path] = None, oracle_sample: int = 0, seed: int = 20261213) -> Tuple[Dict[str, Any], Dict[str, Any]]:
    name, splits, split_counts = ds_spec["name"], ds_spec["splits"], {}
    total = g1_pass = tailnet = ex_leaks = fz_leaks = pair_dups = tri_tot = tok_ok = tok_max = 0
    g1_ast, g1_fg, g3_v, g7_v, ex_b, fz_b = (Counter() for _ in range(6))
    tools_c, rec_c, ref_c, devs_c, ldg_c, langs_c, refs_c, hdr_c, tpl_c, norm_c = (Counter() for _ in range(10))
    chain_c: Counter[int] = Counter()
    ex_samp, fz_samp, ui_cands, leak_cache, parse_cache, tok_cache = [], [], [], {}, {}, {}
    exact_prompts, seen_pairs, tri_uniq = set(), set(), set()

    for sp_name, sp_path in splits.items():
        sp_n = 0
        with sp_path.open("r", encoding="utf-8") as fh:
            for line_no, raw in enumerate(fh, 1):
                if not raw.strip():
                    continue
                info = extract_row_fields(json.loads(raw))
                sp_n, total, comp = sp_n + 1, total + 1, info["completion"]
                parsed = parse_cache[comp] if comp in parse_cache else parse_cache.setdefault(comp, parse_functiongemma_completion(comp))
                ok1, ast_errs, footguns, calls, ref_code = validate_gate1_row(info, parsed=parsed)
                g1_pass += int(ok1)
                g1_ast.update(e.split(":", 1)[0] for e in ast_errs)
                g1_fg.update(footguns)
                if any(t in UI_ORACLE_TOOLS for t, _ in calls):
                    ui_cands.append((f"{name}:{sp_name}:{line_no}", info, calls))
                lv, hv, tn = check_gate3_and_gate7_row(info, calls, ref_code)
                tailnet += tn
                g3_v.update(v.split(":", 1)[0] for v in lv)
                g7_v.update(v.split(":", 1)[0] for v in hv)

                nu = info["norm_user_text"]
                if nu:
                    ex_hit, fz_hit = leak_cache[nu] if nu in leak_cache else leak_cache.setdefault(nu, bench_scanner.check_norm(nu))
                    if ex_hit is not None:
                        ex_leaks, ex_b[ex_hit[0]] = ex_leaks + 1, ex_b[ex_hit[0]] + 1
                        if len(ex_samp) < 8:
                            ex_samp.append({"split": sp_name, "bench": ex_hit[0], "bench_id": ex_hit[1], "prompt": info["user_text"][:100]})
                    elif fz_hit is not None:
                        fz_leaks, fz_b[fz_hit[0]] = fz_leaks + 1, fz_b[fz_hit[0]] + 1
                        if len(fz_samp) < 8:
                            fz_samp.append({"split": sp_name, "bench": fz_hit[0], "bench_id": fz_hit[1], "jaccard": fz_hit[2], "prompt": info["user_text"][:100]})
                    norm_c[nu] += 1
                    pair_dups += int((nu, comp) in seen_pairs)
                    seen_pairs.add((nu, comp))
                    toks = nu.split()
                    tpl_c[" ".join(toks[:4])] += 1
                    if len(toks) >= 3:
                        tri_tot += len(toks) - 2
                        if norm_c[nu] == 1:
                            tri_uniq.update((toks[i], toks[i + 1], toks[i + 2]) for i in range(len(toks) - 2))
                if info["user_text"]:
                    exact_prompts.add(info["user_text"])

                hdr_c[info["header_mode"]] += 1
                langs_c[info["lang"]] += 1
                dg = info["device_group"]
                if dg in CANONICAL_12_DEVICE_GROUPS_SET:
                    devs_c[dg] += 1
                elif dg in LEGACY_DEVICE_GROUP_ALIASES:
                    ldg_c[dg], devs_c[LEGACY_DEVICE_GROUP_ALIASES[dg]] = ldg_c[dg] + 1, devs_c[LEGACY_DEVICE_GROUP_ALIASES[dg]] + 1
                if info["active_app"] in CANONICAL_100_ARCHETYPES_SET:
                    ref_c[info["active_app"]] += 1
                if ref_code in CANONICAL_13_REFUSAL_CODES_SET:
                    refs_c[ref_code] += 1
                if calls:
                    chain_c[len(calls)] += 1
                    for t, a in calls:
                        if t in CANONICAL_32_TOOLS_SET:
                            tools_c[t] += 1
                        if t == "recall_app_archetype":
                            slug = str(a.get("archetype") or a.get("archetype_id") or "")
                            if slug in CANONICAL_100_ARCHETYPES_SET:
                                rec_c[slug], ref_c[slug] = rec_c[slug] + 1, ref_c[slug] + 1
                        elif t == "sculpt_ui_surface" and str(a.get("app_id") or "") in CANONICAL_100_ARCHETYPES_SET:
                            ref_c[str(a["app_id"])] += 1
                et = tok_cache[comp] if comp in tok_cache else tok_cache.setdefault(comp, estimate_completion_tokens(comp))
                tok_ok, tok_max = tok_ok + int(et <= 256), max(tok_max, et)
        split_counts[sp_name] = sp_n

    oracle_res = run_gate2_rust_oracle(
        ui_cands,
        rust_oracle_bin,
        sample_size=oracle_sample,
        seed=seed,
        allow_python_standalone=(rust_oracle_bin is None),
    )
    uniq_n, hdr_tot, ch23 = len(norm_c), hdr_c["bare"] + hdr_c["rich"], chain_c[2] + chain_c[3]
    g1_ok = g1_pass == total
    g2_ok = (
        (oracle_res["status"] == "no_ui_rows" and oracle_res["total_ui_rows"] == 0)
        or (
            oracle_res["status"] in ("verified", "verified_python_standalone")
            and oracle_res["checked"] > 0
            and oracle_res["checked"] == oracle_res["total_ui_rows"]
            and oracle_res["checked"] == oracle_res["passed"]
            and oracle_res["failed"] == 0
        )
    )
    g3_ok = sum(g3_v.values()) == 0
    g4_ok = (
        len(bench_scanner.benchmark_files) > 0
        and bench_scanner.total_benchmark_rows > 0
        and ex_leaks == 0
        and fz_leaks == 0
    )
    g7_ok = sum(g7_v.values()) == 0
    cert_mode = (
        "no_ui_rows"
        if oracle_res["status"] == "no_ui_rows"
        else (
            "rust_ui_oracle"
            if oracle_res["status"] == "verified"
            else ("python_standalone_validator" if oracle_res["status"] == "verified_python_standalone" else "unverified")
        )
    )
    return {
        "name": name, "is_legacy": ds_spec["is_legacy"], "certified": g1_ok and g2_ok and g3_ok and g4_ok and g7_ok,
        "certification_mode": cert_mode,
        "total_rows": total, "splits": split_counts,
        "gate1_ast": {"ok": g1_ok, "passed": g1_pass, "failed": total - g1_pass, "pass_rate": round(g1_pass / total, 4) if total else 1.0, "ast_error_counts": dict(g1_ast), "footgun_counts": dict(g1_fg)},
        "gate2_rust_oracle": oracle_res,
        "gate3_lean4_invariants": {"ok": g3_ok, "total_violations": sum(g3_v.values()), "by_invariant": dict(g3_v)},
        "gate4_benchmark_leakage": {"ok": g4_ok, "exact_normalized_overlaps": ex_leaks, "fuzzy_near_paraphrase_flags": fz_leaks, "exact_by_benchmark": dict(ex_b), "fuzzy_by_benchmark": dict(fz_b), "exact_samples": ex_samp, "fuzzy_samples": fz_samp},
        "gate5_diversity": {"exact_unique_prompts": len(exact_prompts), "normalized_unique_prompts": uniq_n, "normalized_dedup_rate": round(1.0 - (uniq_n / total), 4) if total else 0.0, "exact_pair_duplicates": pair_dups, "distinct_3grams": len(tri_uniq), "trigram_richness": round(len(tri_uniq) / tri_tot, 4) if tri_tot else 0.0, "template_prefix_entropy_bits": _shannon_entropy(tpl_c), "prompts_repeated_ge_10x": sum(1 for c in norm_c.values() if c >= 10), "overly_repetitive_templates": [{"prefix": k, "count": v, "share": round(v / total, 4)} for k, v in tpl_c.most_common(5) if total and (v / total) > 0.15]},
        "gate6_coverage": {"tools_covered": len(tools_c), "tools_total": 32, "archetypes_recalled": len(rec_c), "archetypes_referenced": len(ref_c), "archetypes_total": 100, "device_groups_covered": len(devs_c), "device_groups_total": 12, "legacy_device_group_aliases": dict(ldg_c), "languages": dict(sorted(langs_c.items())), "refusal_codes_covered": len(refs_c), "refusal_codes_total": 13, "chains_2_3_step_rows": ch23, "chains_2_3_step_ratio": round(ch23 / total, 4) if total else 0.0, "header_modes": dict(hdr_c), "bare_header_ratio": round(hdr_c["bare"] / hdr_tot, 4) if hdr_tot else 0.0, "within_256_tokens_rows": tok_ok, "within_256_tokens_rate": round(tok_ok / total, 4) if total else 1.0, "max_estimated_tokens": tok_max},
        "gate7_security_hygiene": {"ok": g7_ok, "total_violations": sum(g7_v.values()), "by_kind": dict(g7_v), "private_tailnet_lan_urls": tailnet},
    }, {"norm_prompts": set(norm_c), "exact_prompts": exact_prompts, "tools": tools_c, "recalled": rec_c, "referenced": ref_c, "devices": devs_c, "legacy_dgs": ldg_c, "langs": langs_c, "refusals": refs_c, "trigrams": tri_uniq, "trigrams_total": tri_tot}


def audit_all_datasets(datasets_root: Path, *, repo_root: Path = REPO_ROOT_DEFAULT, bench_dir: Optional[Path] = None, extra_benchmarks: Sequence[Path] = (), rust_oracle_bin: Optional[Path] = None, oracle_sample_per_dataset: int = 0, fuzzy_threshold: float = 0.85, seed: int = 20261213) -> Dict[str, Any]:
    t0 = time.monotonic()
    bdir = bench_dir if bench_dir is not None else (repo_root / "scripts" / "benchmarks")
    lean4 = load_and_verify_lean4_tables(repo_root / "formal")
    scanner = SealedBenchmarkScanner(collect_benchmark_paths(bdir, datasets_root, extra_benchmarks), fuzzy_threshold=fuzzy_threshold)
    ds_reports, findings, p_tri_tot = [], [], 0
    p_norm, p_exact, m_norm, p_tri = set(), set(), set(), set()
    p_tools, p_rec, p_ref, p_devs, p_ldg, p_langs, p_refs = (Counter() for _ in range(7))

    for spec in discover_datasets(datasets_root):
        rep, c = audit_single_dataset(spec, scanner, rust_oracle_bin=rust_oracle_bin, oracle_sample=oracle_sample_per_dataset, seed=seed)
        ds_reports.append(rep)
        p_norm |= c["norm_prompts"]
        p_exact |= c["exact_prompts"]
        if not spec["is_legacy"]:
            m_norm |= c["norm_prompts"]
        for dst, src in ((p_tools, c["tools"]), (p_rec, c["recalled"]), (p_ref, c["referenced"]), (p_devs, c["devices"]), (p_ldg, c["legacy_dgs"]), (p_langs, c["langs"]), (p_refs, c["refusals"])):
            dst.update(src)
        p_tri |= c["trigrams"]
        p_tri_tot += c["trigrams_total"]
        nm = rep["name"]
        for cond, sev, gate, detail in (
            (rep["gate1_ast"]["failed"], "LEGACY" if rep["is_legacy"] else "HIGH", "Gate 1 (AST/Schema)", f"{rep['gate1_ast']['failed']} failed: ast={rep['gate1_ast']['ast_error_counts']}, footguns={rep['gate1_ast']['footgun_counts']}"),
            (rep["gate2_rust_oracle"]["failed"], "HIGH", "Gate 2 (Rust UI Oracle)", f"{rep['gate2_rust_oracle']['failed']}/{rep['gate2_rust_oracle']['checked']} UI rows rejected"),
            (rep["gate3_lean4_invariants"]["total_violations"], "CRITICAL", "Gate 3 (Lean 4)", str(rep["gate3_lean4_invariants"]["by_invariant"])),
            (rep["gate4_benchmark_leakage"]["exact_normalized_overlaps"], "CRITICAL", "Gate 4 (Exact Leakage)", f"{rep['gate4_benchmark_leakage']['exact_normalized_overlaps']} exact: {rep['gate4_benchmark_leakage']['exact_by_benchmark']}"),
            (rep["gate4_benchmark_leakage"]["fuzzy_near_paraphrase_flags"], "CRITICAL", f"Gate 4 (Fuzzy >={fuzzy_threshold})", f"{rep['gate4_benchmark_leakage']['fuzzy_near_paraphrase_flags']} rows: {rep['gate4_benchmark_leakage']['fuzzy_by_benchmark']}"),
            (rep["gate7_security_hygiene"]["total_violations"], "CRITICAL", "Gate 7 (Security/Hygiene)", str(rep["gate7_security_hygiene"]["by_kind"])),
            (rep["gate6_coverage"]["legacy_device_group_aliases"], "INFO", "Gate 6 (Device Alias)", str(rep["gate6_coverage"]["legacy_device_group_aliases"])),
        ):
            if cond:
                findings.append({"severity": sev, "dataset": nm, "gate": gate, "detail": detail})

    modern, tot = [r for r in ds_reports if not r["is_legacy"]], sum(r["total_rows"] for r in ds_reports)
    c_floors = [r["gate2_rust_oracle"]["min_contrast_ratio_floor"] for r in ds_reports if r["gate2_rust_oracle"]["min_contrast_ratio_floor"] is not None]
    return {
        "schema_version": "selfware-dataset-reliability-gatekeeper/1.0", "elapsed_seconds": round(time.monotonic() - t0, 2),
        "datasets_root": str(datasets_root), "rust_oracle_bin": str(rust_oracle_bin) if rust_oracle_bin else None, "fuzzy_threshold": fuzzy_threshold,
        "lean4_conformance": lean4, "sealed_benchmarks": {"files_count": len(scanner.benchmark_files), "total_rows": scanner.total_benchmark_rows, "per_file": scanner.benchmark_files},
        "unified_pool": {
            "datasets_audited": len(ds_reports), "modern_datasets_audited": len(modern), "modern_all_certified": bool(modern) and all(r["certified"] for r in modern) and lean4["ok"] and len(scanner.benchmark_files) > 0 and scanner.total_benchmark_rows > 0,
            "total_rows_all_datasets": tot, "total_rows_modern_v4_7_plus": sum(r["total_rows"] for r in modern),
            "unique_exact_prompts_all": len(p_exact), "unique_normalized_prompts_all": len(p_norm), "unique_normalized_prompts_modern": len(m_norm),
            "cross_corpus_dedup_rate_all": round(1.0 - (len(p_norm) / tot), 4) if tot else 0.0,
            "distinct_3grams_all": len(p_tri), "trigram_richness_all": round(len(p_tri) / p_tri_tot, 4) if p_tri_tot else 0.0,
            "oracle_checked_total": sum(r["gate2_rust_oracle"]["checked"] for r in ds_reports), "oracle_passed_total": sum(r["gate2_rust_oracle"]["passed"] for r in ds_reports),
            "oracle_failed_total": sum(r["gate2_rust_oracle"]["failed"] for r in ds_reports), "oracle_min_contrast_floor": min(c_floors) if c_floors else None,
            "exact_benchmark_leaks_all": sum(r["gate4_benchmark_leakage"]["exact_normalized_overlaps"] for r in ds_reports),
            "fuzzy_benchmark_flags_all": sum(r["gate4_benchmark_leakage"]["fuzzy_near_paraphrase_flags"] for r in ds_reports),
            "exact_benchmark_leaks_modern": sum(r["gate4_benchmark_leakage"]["exact_normalized_overlaps"] for r in modern),
            "fuzzy_benchmark_flags_modern": sum(r["gate4_benchmark_leakage"]["fuzzy_near_paraphrase_flags"] for r in modern),
            "tools_covered": len(p_tools), "archetypes_recalled": len(p_rec), "archetypes_referenced": len(p_ref), "device_groups_covered": len(p_devs),
            "legacy_device_group_aliases": dict(p_ldg), "languages": dict(sorted(p_langs.items())), "refusal_codes_covered": len(p_refs),
            "tool_counts": dict(sorted(p_tools.items())), "refusal_code_counts": dict(sorted(p_refs.items())),
        },
        "next_wave_expansion_targets": _compute_expansion_targets(p_tools, p_rec, p_langs, p_refs, p_devs),
        "findings": findings, "datasets": ds_reports,
    }


# --- Gate 8: Certified Deduplicated Master Corpus Builder ---

def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def build_certified_master_corpus(source_specs: Sequence[Dict[str, Any]], out_dir: Path, bench_scanner: SealedBenchmarkScanner, *, anchor_names: Sequence[str] = (), min_anchor_ratio: float = 0.60, valid_ratio: float = 0.05, max_per_tool_share: float = 0.18, drop_fuzzy_leakage: bool = True, seed: int = 20261213) -> Dict[str, Any]:
    """Assemble certified deduplicated MLX train/valid master corpus with >=60% anchor floor."""
    if not (0.60 <= min_anchor_ratio <= 1.0):
        raise ValueError(f"min_anchor_ratio must be in [0.60, 1.0], got {min_anchor_ratio}")
    rng = random.Random(seed)
    out_dir.mkdir(parents=True, exist_ok=True)
    anchor_set = set(anchor_names) or ({s["name"] for s in source_specs if any(k in s["name"] for k in ("100apps", "v4_7", "v4_8_introspect", "v4_9_unified"))} or ({source_specs[0]["name"]} if source_specs else set()))
    dropped, src_admitted, seen_norm, anchor_rows, synth_rows = Counter(), Counter(), set(), [], []

    for spec in sorted(source_specs, key=lambda s: (0 if s["name"] in anchor_set else 1, s["name"])):
        sname, is_anchor = spec["name"], spec["name"] in anchor_set
        for sp_path in (spec["splits"].get("train"), spec["splits"].get("valid")):
            if not sp_path or not sp_path.is_file():
                continue
            for line in sp_path.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                info = extract_row_fields(json.loads(line))
                ok1, _, _, calls, ref_code = validate_gate1_row(info)
                lv, hv, _ = check_gate3_and_gate7_row(info, calls, ref_code) if ok1 else ([], [], 0)
                nu = info["norm_user_text"]
                ex_hit, fz_hit = bench_scanner.check_norm(nu) if (ok1 and not lv and not hv) else (None, None)
                drop_reason = (
                    "gate1_ast_or_footgun" if not ok1 else
                    ("gate3_lean4_invariant" if lv else
                     ("gate7_security_hygiene" if hv else
                      ("gate4_exact_benchmark_leak" if ex_hit is not None else
                       ("gate4_fuzzy_benchmark_leak" if (drop_fuzzy_leakage and fz_hit is not None) else
                        ("gate5_cross_corpus_duplicate" if nu in seen_norm else None)))))
                )
                if drop_reason:
                    dropped[drop_reason] += 1
                    continue
                seen_norm.add(nu)
                (anchor_rows if is_anchor else synth_rows).append({"prompt": info["mlx_prompt"], "completion": info["mlx_completion"], "_tool": calls[0][0] if calls else f"REFUSED:{ref_code}"})
                src_admitted[sname] += 1

    if len(synth_rows) >= 40:
        cap, buckets = max(20, int(len(synth_rows) * max_per_tool_share)), defaultdict(list)
        for r in synth_rows:
            buckets[r["_tool"]].append(r)
        synth_rows = []
        for tk in sorted(buckets):
            grp = buckets[tk]
            if len(grp) > cap:
                rng.shuffle(grp)
                dropped["gate8_tool_balance_cap"] += len(grp) - cap
                grp = grp[:cap]
            synth_rows.extend(grp)

    n_anchor = len(anchor_rows)
    max_synth = int(math.floor((n_anchor * (1.0 - min_anchor_ratio)) / min_anchor_ratio + 1e-12)) if n_anchor else 0
    if len(synth_rows) > max_synth:
        rng.shuffle(synth_rows)
        dropped["gate8_anti_collapse_cap"] += len(synth_rows) - max_synth
        synth_rows = synth_rows[:max_synth]

    combined = anchor_rows + synth_rows
    rng.shuffle(combined)
    n_total = len(combined)
    n_valid = max(1, int(round(n_total * valid_ratio))) if n_total >= 10 else (1 if n_total >= 2 else 0)
    train_p, valid_p = out_dir / "train_master_mlx.jsonl", out_dir / "valid_master_mlx.jsonl"
    for p, subset in ((train_p, combined[n_valid:]), (valid_p, combined[:n_valid])):
        p.write_text("".join(json.dumps({"prompt": r["prompt"], "completion": r["completion"]}, ensure_ascii=False) + "\n" for r in subset), encoding="utf-8")

    eff_ratio = round(n_anchor / n_total, 6) if n_total else 0.0
    sealed_scan_nonempty = len(bench_scanner.benchmark_files) > 0 and bench_scanner.total_benchmark_rows > 0
    manifest = {
        "schema_version": "selfware-certified-master-corpus/1.0", "ok": sealed_scan_nonempty and n_total > 0 and (eff_ratio + 1e-9 >= min_anchor_ratio),
        "sealed_benchmarks_scanned": bench_scanner.total_benchmark_rows,
        "drop_fuzzy_leakage": bool(drop_fuzzy_leakage),
        "seed": seed, "min_anchor_ratio": min_anchor_ratio, "effective_anchor_ratio": eff_ratio,
        "counts": {"total": n_total, "train": n_total - n_valid, "valid": n_valid, "anchor_rows": n_anchor, "non_anchor_admitted": len(synth_rows)},
        "anchor_sources": sorted(anchor_set), "source_admitted_before_cap": dict(sorted(src_admitted.items())),
        "dropped_by_gate": dict(sorted(dropped.items())), "tool_distribution": dict(sorted(Counter(r["_tool"] for r in combined).items())),
        "sha256": {"train_master_mlx.jsonl": _sha256_file(train_p), "valid_master_mlx.jsonl": _sha256_file(valid_p)},
    }
    (out_dir / "master_manifest.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return manifest


# --- Gate 9: Scorecard Markdown & JSON Reporter + CLI ---

def render_scorecard_markdown(report: Dict[str, Any]) -> str:
    lean, sb, pool, tgt = report["lean4_conformance"], report["sealed_benchmarks"], report["unified_pool"], report["next_wave_expansion_targets"]
    lines = [
        "# Selfware Dataset Scale & 9-Gate Reliability Scorecard", "",
        f"- **Modern Corpus Suite (`v4.7+`) Certification:** `{'PASS' if pool['modern_all_certified'] else 'NEEDS_ATTENTION'}` (audited in `{report['elapsed_seconds']}s`)",
        f"- **Datasets Audited:** `{pool['datasets_audited']}` total (`{pool['modern_datasets_audited']}` modern `v4.7+`, `{pool['datasets_audited'] - pool['modern_datasets_audited']}` legacy `v4.3–v4.6`)",
        f"- **Total Audited Rows (Canonical Non-Duplicate Splits):** `{pool['total_rows_all_datasets']:,}` all / `{pool['total_rows_modern_v4_7_plus']:,}` modern `v4.7+` (`{pool['unique_normalized_prompts_all']:,}` unique normalized prompts; `{pool['cross_corpus_dedup_rate_all']*100:.1f}%` cross-corpus overlap)",
        f"- **Gate 2 Live Rust `selfware_ui_oracle`:** `{pool['oracle_passed_total']}/{pool['oracle_checked_total']}` passed (`{pool['oracle_failed_total']}` failed, min WCAG contrast floor `{pool['oracle_min_contrast_floor']}`)",
        f"- **Gate 3 Core Lean 4 Formal Tables:** `{'PASS' if lean['ok'] else 'FAIL'}` — `{lean['total_rows']}/{lean['expected_total_rows']}` exact rows across `{lean['tables_present']}/{lean['tables_expected']}` mobile Lean 4 tables",
        f"- **Gate 4 Sealed Benchmark Leakage (`{sb['files_count']}` files / `{sb['total_rows']}` rows, fuzzy `>= {report['fuzzy_threshold']}`):** Exact=`{pool['exact_benchmark_leaks_all']}` (modern=`{pool['exact_benchmark_leaks_modern']}`), Fuzzy=`{pool['fuzzy_benchmark_flags_all']}` (modern=`{pool['fuzzy_benchmark_flags_modern']}`)",
        f"- **Gate 6 Unified Coverage:** Tools `{pool['tools_covered']}/32` | Archetypes recalled `{pool['archetypes_recalled']}/100` (referenced `{pool['archetypes_referenced']}/100`) | Device Groups `{pool['device_groups_covered']}/12` | Refusal Codes `{pool['refusal_codes_covered']}/13` | Languages `{len(pool['languages'])}`",
        "", "## Gate 3 — Core Lean 4 Mobile Formal Table Verification (7 Tables = 887 Rows)", "| Table | Rows | Expected | Status |", "|---|---:|---:|---|",
    ] + [f"| `{fn}` | {inf['rows']} | {inf['expected']} | `{'PASS' if inf['ok'] else 'FAIL'}` |" for fn, inf in lean["per_table"].items()] + [
        "", "## Per-Dataset 9-Gate Reliability Scorecard",
        "| Dataset | Rows | G1 AST% | G2 Rust Oracle | G3 Lean4 | G4 Exact / Fuzzy | G5 Uniq% / 3g | G6 T/A/D/R | Bare% / Chain% / <=256 | G7 Hyg | Verdict |",
        "|---|---:|---:|---|---:|---:|---:|---|---:|---:|---|",
    ]
    for d in report["datasets"]:
        g1, g2, g3, g4, g5, g6, g7 = (d["gate1_ast"], d["gate2_rust_oracle"], d["gate3_lean4_invariants"], d["gate4_benchmark_leakage"], d["gate5_diversity"], d["gate6_coverage"], d["gate7_security_hygiene"])
        o_str, tag = (f"{g2['passed']}/{g2['checked']}" if g2["checked"] else g2["status"]), ("LEGACY" if d["is_legacy"] else ("PASS" if d["certified"] else "FAIL"))
        lines.append(f"| `{d['name']}` | {d['total_rows']:,} | {g1['pass_rate']*100:.1f}% | `{o_str}` | {g3['total_violations']} | {g4['exact_normalized_overlaps']} / {g4['fuzzy_near_paraphrase_flags']} | {(1.0 - g5['normalized_dedup_rate'])*100:.1f}% / {g5['trigram_richness']:.2f} | {g6['tools_covered']}/{g6['archetypes_recalled']}/{g6['device_groups_covered']}/{g6['refusal_codes_covered']} | {g6['bare_header_ratio']*100:.0f}% / {g6['chains_2_3_step_ratio']*100:.0f}% / {g6['within_256_tokens_rate']*100:.1f}% | {g7['total_violations']} | `{tag}` |")
    lines += ["", "## Top Reliability Findings"] + ([f"- **[{f['severity']}] `{f['dataset']}` — {f['gate']}:** {f['detail']}" for f in report["findings"][:30]] or ["- Zero reliability violations detected."])
    lines += [
        "", "## Actionable Next-Wave Data-Expansion Priorities (`fg_v4_11` / `fg_v4_12` / `fg_v4_13`)",
        "- **Under-represented Tools:** " + ", ".join(f"`{x['tool']}` ({x['count']})" for x in tgt["underrepresented_tools"]),
        "- **Under-represented Archetypes (recalled):** " + ", ".join(f"`{x['archetype']}` ({x['recalled_count']})" for x in tgt["underrepresented_archetypes"]),
        "- **Under-represented Languages:** " + ", ".join(f"`{x['lang']}` ({x['count']})" for x in tgt["underrepresented_languages"]),
        "- **Under-represented Refusal Codes:** " + ", ".join(f"`{x['code']}` ({x['count']})" for x in tgt["underrepresented_refusal_codes"]),
        "- **Under-represented Device Groups:** " + ", ".join(f"`{x['device_group']}` ({x['count']})" for x in tgt["underrepresented_device_groups"]),
    ]
    if "master_corpus_manifest" in report:
        m = report["master_corpus_manifest"]
        lines += ["", "## Gate 8 — Certified Master Corpus Build", f"- **Status:** `{'PASS' if m['ok'] else 'FAIL'}` | Train=`{m['counts']['train']:,}` | Valid=`{m['counts']['valid']:,}` | Anchor Ratio=`{m['effective_anchor_ratio']*100:.2f}%` (floor `{m['min_anchor_ratio']*100:.0f}%`)", f"- **Dropped by Gate:** `{m['dropped_by_gate']}`"]
    return "\n".join(lines) + "\n"


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Selfware 9-Gate Dataset Reliability Gatekeeper & Master Corpus Builder.")
    for flag, kw in (
        ("--datasets-root", {"type": Path, "required": True}), ("--repo-root", {"type": Path, "default": REPO_ROOT_DEFAULT}),
        ("--bench-dir", {"type": Path, "default": None}), ("--extra-benchmark", {"type": Path, "action": "append", "default": []}),
        ("--rust-oracle-bin", {"type": Path, "default": None}), ("--oracle-sample-per-dataset", {"type": int, "default": 0}),
        ("--fuzzy-threshold", {"type": float, "default": 0.85}), ("--report-md", {"type": Path, "default": None}),
        ("--report-json", {"type": Path, "default": None}), ("--build-master-out", {"type": Path, "default": None}),
        ("--master-sources", {"nargs": "*", "default": None}), ("--anchor-datasets", {"nargs": "*", "default": None}),
        ("--min-anchor-ratio", {"type": float, "default": 0.60}), ("--drop-fuzzy-leakage", {"action": "store_true", "default": True}),
        ("--allow-fuzzy-leakage", {"action": "store_true", "default": False}),
        ("--seed", {"type": int, "default": 20261213}),
    ):
        ap.add_argument(flag, **kw)
    args = ap.parse_args(argv)

    repo_root = args.repo_root.resolve()
    oracle_bin = (repo_root / args.rust_oracle_bin).resolve() if (args.rust_oracle_bin and not args.rust_oracle_bin.is_absolute()) else args.rust_oracle_bin
    report = audit_all_datasets(args.datasets_root.resolve(), repo_root=repo_root, bench_dir=args.bench_dir, extra_benchmarks=args.extra_benchmark, rust_oracle_bin=oracle_bin, oracle_sample_per_dataset=args.oracle_sample_per_dataset, fuzzy_threshold=args.fuzzy_threshold, seed=args.seed)
    if args.build_master_out is not None:
        bdir = args.bench_dir if args.bench_dir is not None else (repo_root / "scripts" / "benchmarks")
        scanner = SealedBenchmarkScanner(collect_benchmark_paths(bdir, args.datasets_root.resolve(), args.extra_benchmark), fuzzy_threshold=args.fuzzy_threshold)
        specs = discover_datasets(args.datasets_root.resolve())
        selected = [s for s in specs if s["name"] in set(args.master_sources)] if args.master_sources else [s for s in specs if not s["is_legacy"]]
        report["master_corpus_manifest"] = build_certified_master_corpus(selected, args.build_master_out.resolve(), scanner, anchor_names=args.anchor_datasets or (), min_anchor_ratio=args.min_anchor_ratio, drop_fuzzy_leakage=bool(args.drop_fuzzy_leakage and not args.allow_fuzzy_leakage), seed=args.seed)
    for out_p, content in ((args.report_md, render_scorecard_markdown(report)), (args.report_json, json.dumps(report, indent=2, ensure_ascii=False) + "\n")):
        if out_p is not None:
            out_p.parent.mkdir(parents=True, exist_ok=True)
            out_p.write_text(content, encoding="utf-8")
    pool = report["unified_pool"]
    print(json.dumps({"modern_all_certified": pool["modern_all_certified"], "lean4_total_rows": report["lean4_conformance"]["total_rows"], "datasets_audited": pool["datasets_audited"], "total_rows_all_datasets": pool["total_rows_all_datasets"], "total_rows_modern_v4_7_plus": pool["total_rows_modern_v4_7_plus"], "oracle_passed": f"{pool['oracle_passed_total']}/{pool['oracle_checked_total']}", "exact_leaks_all": pool["exact_benchmark_leaks_all"], "fuzzy_flags_all": pool["fuzzy_benchmark_flags_all"], "elapsed_seconds": report["elapsed_seconds"]}, indent=2))
    return 0 if report["lean4_conformance"]["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
