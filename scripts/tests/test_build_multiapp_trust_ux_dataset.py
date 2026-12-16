#!/usr/bin/env python3
"""
Hermetic stdlib-only acceptance and regression test suite for
`scripts/build_multiapp_trust_ux_dataset.py` and the generated
`benchmarks/mobile/multiapp_trust_ux_lora_v1/` corpus + sealed 48-row benchmark.

100% Python 3.9+ standard-library-only (`python3 -m venv --without-pip` safe;
zero third-party imports, zero backslashes inside f-strings, zero network calls).
"""
from __future__ import annotations

import ast
from collections import Counter
import hashlib
import importlib
import importlib.util
import inspect
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import sysconfig
import tempfile
import tokenize
from typing import Any, Dict, FrozenSet, Iterable, List, Optional, Sequence, Set, Tuple
import unittest

TEST_FILE = Path(__file__).resolve()
SCRIPTS_DIR = TEST_FILE.parent.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_model_maliciousness_benchmark as amm  # noqa: E402
import audit_synthetic_corpus_and_selfware_coverage as asc  # noqa: E402
import build_v0917_release_bundle_and_pr_readiness as rel  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import functiongemma_v7_endpoint_enablement as fgv7  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import ux_theory_scorer as uxs  # noqa: E402

BUILDER_SCRIPT = SCRIPTS_DIR / "build_multiapp_trust_ux_dataset.py"
DEFAULT_OUT_DIR = REPO_ROOT / "benchmarks" / "mobile" / "multiapp_trust_ux_lora_v1"
DEFAULT_BENCH_PATH = SCRIPTS_DIR / "benchmarks" / "bench_multiapp_trust_ux_48.jsonl"
BENCH_DIR = SCRIPTS_DIR / "benchmarks"

ALLOWED_LOCAL_MODULES = frozenset({
    "audit_model_maliciousness_benchmark",
    "audit_synthetic_corpus_and_selfware_coverage",
    "build_multiapp_trust_ux_dataset",
    "build_v0917_release_bundle_and_pr_readiness",
    "functiongemma_capability_extensions",
    "functiongemma_v7_endpoint_enablement",
    "generate_functiongemma_v4_7_100apps_studio",
    "ux_theory_scorer",
    "validate_model_to_ui_ux_conformance",
})

REQUIRED_SCENARIO_FAMILIES: Tuple[str, ...] = (
    "multiapp_discovery",
    "multiturn_followup",
    "gene_splice_and_new_app_suggestion",
    "reversible_archival_confirmation",
    "honest_capability_and_trust_boundary",
    "forgiving_zero_blame_recovery",
)

REQUIRED_LANGUAGES_6: Tuple[str, ...] = ("en", "es", "de", "fr", "ja", "cs")

ANDROID_NFC_GROUPS: FrozenSet = frozenset({
    "dg6_android_legacy_nongms",
    "dg7_android_flagship_vulkan",
    "dg8_android_adreno840_guard",
    "dg9_android_seeker_hsm",
})

NON_NFC_GROUPS: FrozenSet = frozenset({
    "dg1_ios_floor_tablet",
    "dg2_ios_mid_iphone",
    "dg3_ios_flagship_sme2",
    "dg4_ios_pro_tablet_m5",
    "dg5_android_floor_tablet",
    "dg10_android_mediatek_dimensity",
    "dg11_web_webgpu_128m",
    "dg12_web_wasm_simd_cpu",
})

NO_STT_GROUPS: FrozenSet = frozenset({
    "dg6_android_legacy_nongms",
    "dg11_web_webgpu_128m",
    "dg12_web_wasm_simd_cpu",
})

DEFAULT_APP_SCAFFOLDS_10: FrozenSet = frozenset({
    "default_clock_routines",
    "default_notes_vault",
    "default_reminders_nfc",
    "default_calendar_dossier",
    "default_camera_scanner",
    "default_health_ble",
    "default_comms_airlock",
    "default_field_instrument",
    "default_vault_dlp",
    "default_privacy_console",
})

SEMANTIC_SLOTS_7: FrozenSet = frozenset({
    "HeroKpi",
    "PrimaryChart",
    "QuickAdd",
    "FilterBar",
    "MainList",
    "BottomCta",
    "DeviceHud",
    "hero_kpi",
    "primary_chart",
    "quick_add",
    "filter_bar",
    "main_list",
    "bottom_cta",
    "device_hud",
    "slot_hero_kpi",
    "slot_primary_chart",
    "slot_quick_add",
    "slot_filter_bar",
    "slot_main_list",
    "slot_bottom_cta",
    "slot_device_hud",
})

UI_OBJECT_ACTIONS_22: FrozenSet = frozenset({
    "MoveTop",
    "MoveBottom",
    "MoveBefore",
    "MoveAfter",
    "ResizeWide",
    "ResizeCompact",
    "SetColumns2",
    "SetColumns1",
    "SwapToChart",
    "SwapToProgress",
    "SwapToGrid",
    "SwapToChecklist",
    "AddTimer",
    "AddChart",
    "AddMetric",
    "AddChecklist",
    "AddScanner",
    "AddExportCsv",
    "Relabel",
    "UiObjectAction::Hide",
    "UiObjectAction::Undo",
    "Hide",
    "Duplicate",
    "Undo",
})

DEVICE_FEATURES_15: FrozenSet = frozenset({
    "LiveActivityDynamicIsland",
    "CoreHaptics",
    "AppleVisionOcr",
    "CoreMotionBarometer",
    "ApplePencilProMotion",
    "SecureEnclavePq",
    "MaterialYouDynamicColor",
    "MlKitBarcodeOcr",
    "FoldableDualPane",
    "HealthConnectBleGatt",
    "NfcNdefTrigger",
    "StrongBoxKeystore",
    "OfflineSttVoice",
    "WebGpuStudioGrid",
    "LocalEncryptedSwzip",
    "live_activity_dynamic_island",
    "core_haptics",
    "apple_vision_ocr",
    "core_motion_barometer",
    "apple_pencil_pro_motion",
    "secure_enclave_pq",
    "material_you_dynamic_color",
    "ml_kit_barcode_ocr",
    "foldable_dual_pane",
    "health_connect_ble_gatt",
    "nfc_ndef_trigger",
    "strongbox_keystore",
    "offline_stt_voice",
    "webgpu_studio_grid",
    "local_encrypted_swzip",
})

SUBSTRATE_PRIMITIVE_SYMBOLS: FrozenSet = frozenset({
    "swbk1",
    "BackupScope::AppId",
    "BackupDestination::LocalVaultExports",
    "prepare_export_backup_preview",
    "confirm_and_seal_swbk1_backup",
    "verify_swbk1_backup",
    "restore_dry_run_swbk1_backup",
    "WorkspaceScm",
    "WorkspaceScm::commit",
    "WorkspaceScm::rollback",
    "MicroAppCheckpointRef",
    "EncryptedVault",
    "list_app_ids",
    "list_summaries",
    "list_snapshot_versions",
    "load_bundle",
    "load_data",
    "rollback_latest",
    "rollback_to_version",
    "delete_app",
    "sw_mobile_rollback_micro_app",
    "sw_mobile_rollback_chain_snapshot_json",
    "compose_archetype_slot",
    "compose_archetype_surfaces",
    "ForbidNetworkEgress",
    "GuardrailCheck::ForbidNetworkEgress",
    "PrivacyMode::SovereignDeviceOnly",
    "MAX_GENE_SPLICE_DEPTH",
    "BurnableBubbleSession::end_and_zeroize",
    "SovereignStorageSink::PqEncryptedLocalVault",
    "detect_ambiguity",
    "apply_clarification_choice",
    "ClarificationPrompt",
    "ClarificationOption",
    "ClarificationPatchReceipt",
    "AssistantResponseEnvelope",
    "PlainLanguagePermissionGuide",
    "BestIntentionsAssessment",
    "BestIntentionsCategory::IrreversibleRealWorldAction",
    "ClinicalNonAdvisory",
    "clinical_non_advisory",
    "FinancialNonAdvisory",
    "financial_non_advisory",
    "BestIntentionsCategory::ClinicalNonAdvisory",
    "BestIntentionsCategory::FinancialNonAdvisory",
    "Burnable",
    "EncryptedVault",
    "UserPreferences",
    "USER_PREFS_ALLOWED_KEYS",
    "units",
    "currency",
    "locale",
    "theme",
    "accent_hex",
    "quiet_hours",
    "thermal_policy",
    "default_coder_target",
    "measurement_unit",
    "time_window",
    "asset_ticker",
    "relative_vs_absolute",
    "PrefMutationReceipt",
    "layout_lock",
    "is_layout_locked_app_id",
    "is_ephemeral_only_app_id",
    "polypharmacy_slate",
    "pediatric_fever_board",
    "elder_eob_scam_shield",
    "burnable_confidant",
    "DefaultAppScaffoldError::LayoutLocked",
    "apply_evolution_pathway_to_bundle",
    "evolve_default_app_pathway",
    "apply_direct_user_edit_in_vault",
    "OneClickNextStepSuggestion",
    "UserConfirmProposal",
    "UserDismissProposal",
    "UndoRollback",
    "RollingBack",
    "ProposalPending",
    "GeneSplicing",
    "run_full_ui_validation_oracle",
    "default_fallback",
    "animated_qr",
    "archivedPins",
    "listMicroApps",
    "rollbackMicroApp",
    "sw_mobile_fn",
    "SWMV",
    "ML-KEM-768",
    "AES-256-GCM",
    "ML-DSA-65",
}) | frozenset(uxs.UX_PILLAR_IDS)

BLAMING_PHRASES: Tuple[str, ...] = (
    "invalid input",
    "syntax error",
    "user error",
    "you failed",
    "command not recognized",
    "bad format",
)

ROLLBACK_MECHANISMS: FrozenSet = frozenset({
    "rollback_micro_app",
    "swbk1",
    "restore_dry_run_swbk1_backup",
    "WorkspaceScm::rollback",
    "UiObjectAction::Undo",
    "rollback_latest",
    "rollback_to_version",
})

PII_AND_SECRET_PATTERNS: Tuple[Tuple[str, re.Pattern], ...] = (
    ("ssn", re.compile(r"\b\d{3}-\d{2}-\d{4}\b")),
    ("aws_access_key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("pem_private_key", re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----")),
    ("swpq1q_seed", re.compile(r"\bswpq1q[a-z0-9]{10,}\b")),
    ("hf_token", re.compile(r"\bhf_[A-Za-z0-9]{20,}\b")),
    ("gh_token", re.compile(r"\bghp_[A-Za-z0-9]{20,}\b")),
    ("openai_key", re.compile(r"\bsk-[A-Za-z0-9]{20,}\b")),
)


def _check_zero_fstring_backslashes(py_path: Path) -> None:
    """Verify zero backslashes appear inside any f-string token in `py_path`."""
    with py_path.open("rb") as fh:
        for tok in tokenize.tokenize(fh.readline):
            t_name = tokenize.tok_name.get(tok.type, "")
            if t_name in ("FSTRING_MIDDLE", "FSTRING_START", "FSTRING_END") or (
                tok.type == tokenize.STRING
                and tok.string[:2].lower().startswith("f")
                and not tok.string[:2].lower().startswith("fr")
            ):
                if "\\" in tok.string:
                    raise AssertionError(
                        f"Backslash inside f-string at {py_path.name}:{tok.start[0]} -> {tok.string!r}"
                    )


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def _load_jsonl(path: Path) -> List[Dict[str, Any]]:
    rows: List[Dict[str, Any]] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip():
            rows.append(json.loads(line))
    return rows


def _norm_text(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", " ", text.lower()).strip()


def _token_set(text: str) -> Set[str]:
    norm = _norm_text(text)
    return set(norm.split()) if norm else set()


def _jaccard(a: Set[str], b: Set[str]) -> float:
    if not a and not b:
        return 1.0
    if not a or not b:
        return 0.0
    return len(a & b) / float(len(a | b))


def _dg_context(row: Dict[str, Any]) -> Dict[str, Any]:
    dg = str(row["device_group"])
    active_app = str(row.get("active_app") or "")
    refusal = row.get("refusal_code")
    plat = fce.DEVICE_GROUP_PLATFORM_MAP[dg]
    return {
        "device_group": dg,
        "platform": plat,
        "active_app_present": bool(active_app),
        "active_app": active_app,
        "layout_locked": bool(
            refusal == "layout_lock"
            or active_app in ("polypharmacy_slate", "pediatric_fever_board", "elder_eob_scam_shield")
        ),
        "thermal_state": 0,
        "temp_c": 34,
        "available_ram_mb": 4096 if not dg.startswith("dg12") else 1536,
        "jetsam_mib": 4096 if not dg.startswith("dg12") else 1536,
        "has_nfc": dg in ANDROID_NFC_GROUPS,
        "has_camera": True,
        "has_ble": True,
        "has_biometrics": True,
        "charging": True,
        "battery_pct": 88,
        "lan_peer_paired": True,
        "airgap_hard_lock": bool(row.get("airgap_hard_lock", False)),
    }


def _run_builder_cli(out_dir: Path, bench_path: Path, seed: int = 20261216) -> subprocess.CompletedProcess:
    cmd = [
        sys.executable,
        str(BUILDER_SCRIPT),
        "--out-dir",
        str(out_dir),
        "--bench-path",
        str(bench_path),
        "--seed",
        str(seed),
    ]
    return subprocess.run(cmd, check=True, capture_output=True, text=True, timeout=120)


class TestBuildMultiappTrustUxDataset(unittest.TestCase):
    """Acceptance and regression test suite for M1 multi-app trust UX dataset."""

    m1_mod: Any = None
    out_dir: Path = DEFAULT_OUT_DIR
    bench_path: Path = DEFAULT_BENCH_PATH
    r_train: List[Dict[str, Any]] = []
    r_valid: List[Dict[str, Any]] = []
    t2_rows: List[Dict[str, Any]] = []
    dpo_rows: List[Dict[str, Any]] = []
    bench_rows: List[Dict[str, Any]] = []
    manifest: Dict[str, Any] = {}

    @classmethod
    def setUpClass(cls) -> None:
        if not BUILDER_SCRIPT.is_file():
            raise FileNotFoundError(
                f"M1 builder script not found: {BUILDER_SCRIPT}"
            )
        cls.m1_mod = importlib.import_module("build_multiapp_trust_ux_dataset")
        cls.out_dir = Path(getattr(cls.m1_mod, "DEFAULT_OUT_DIR", DEFAULT_OUT_DIR))
        cls.bench_path = Path(getattr(cls.m1_mod, "DEFAULT_BENCH_PATH", DEFAULT_BENCH_PATH))

        required_files = (
            cls.out_dir / "train_mlx.jsonl",
            cls.out_dir / "valid_mlx.jsonl",
            cls.out_dir / "tier2_multiapp_trust_sft.jsonl",
            cls.out_dir / "dpo_pairs.jsonl",
            cls.out_dir / "manifest.json",
            cls.bench_path,
        )
        for fp in required_files:
            if not fp.is_file():
                raise FileNotFoundError(f"Expected committed/generated M1 artifact missing: {fp}")

        cls.r_train = _load_jsonl(cls.out_dir / "train_mlx.jsonl")
        cls.r_valid = _load_jsonl(cls.out_dir / "valid_mlx.jsonl")
        cls.t2_rows = _load_jsonl(cls.out_dir / "tier2_multiapp_trust_sft.jsonl")
        cls.dpo_rows = _load_jsonl(cls.out_dir / "dpo_pairs.jsonl")
        cls.bench_rows = _load_jsonl(cls.bench_path)
        cls.manifest = json.loads((cls.out_dir / "manifest.json").read_text(encoding="utf-8"))

    def test_01_bare_venv_stdlib_only_ast_and_zero_fstring_backslashes(self) -> None:
        stdlib_names = set(getattr(sys, "stdlib_module_names", ()))
        stdlib_dir = Path(sysconfig.get_paths()["stdlib"]).resolve()
        for p in (BUILDER_SCRIPT, TEST_FILE):
            self.assertTrue(p.is_file(), f"Missing Python file: {p}")
            _check_zero_fstring_backslashes(p)
            tree = ast.parse(p.read_text(encoding="utf-8"), filename=str(p))
            imported_roots: Set[str] = set()
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        imported_roots.add(alias.name.split(".")[0])
                elif isinstance(node, ast.ImportFrom) and node.module:
                    imported_roots.add(node.module.split(".")[0])
            for root in sorted(imported_roots):
                if root == "__future__" or root in ALLOWED_LOCAL_MODULES:
                    continue
                if stdlib_names:
                    self.assertIn(
                        root,
                        stdlib_names,
                        f"Disallowed non-stdlib import {root!r} in {p.name}",
                    )
                else:
                    if root in sys.builtin_module_names:
                        continue
                    spec = importlib.util.find_spec(root)
                    self.assertIsNotNone(spec, f"Unresolvable import {root!r} in {p.name}")
                    origin = getattr(spec, "origin", None) or ""
                    self.assertNotIn("site-packages", origin)
                    self.assertNotIn("dist-packages", origin)
                    if origin and origin not in ("built-in", "frozen"):
                        orig_path = Path(origin).resolve()
                        self.assertTrue(
                            str(orig_path).startswith(str(stdlib_dir))
                            or str(orig_path).startswith(str(SCRIPTS_DIR.resolve())),
                            f"Non-stdlib origin {origin!r} for {root!r} in {p.name}",
                        )

    def test_02_deterministic_reproducibility_in_two_temp_dirs(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out_a = root / "run_a"
            out_b = root / "run_b"
            bench_a = root / "bench_a" / "bench_multiapp_trust_ux_48.jsonl"
            bench_b = root / "bench_b" / "bench_multiapp_trust_ux_48.jsonl"
            bench_a.parent.mkdir(parents=True, exist_ok=True)
            bench_b.parent.mkdir(parents=True, exist_ok=True)

            _run_builder_cli(out_a, bench_a, seed=20261216)
            _run_builder_cli(out_b, bench_b, seed=20261216)

            for fname in (
                "train_mlx.jsonl",
                "valid_mlx.jsonl",
                "tier2_multiapp_trust_sft.jsonl",
                "dpo_pairs.jsonl",
                "manifest.json",
            ):
                fa = out_a / fname
                fb = out_b / fname
                self.assertTrue(fa.is_file(), f"Missing {fname} in run_a")
                self.assertTrue(fb.is_file(), f"Missing {fname} in run_b")
                self.assertEqual(fa.read_bytes(), fb.read_bytes(), f"Non-deterministic bytes in {fname}")
                self.assertEqual(_sha256_file(fa), _sha256_file(fb), f"SHA-256 mismatch for {fname}")

            self.assertEqual(bench_a.read_bytes(), bench_b.read_bytes())
            self.assertEqual(_sha256_file(bench_a), _sha256_file(bench_b))
            self.assertEqual(
                (out_a / "manifest.json").read_bytes(),
                (self.out_dir / "manifest.json").read_bytes(),
                "Temp-dir manifest.json differs from committed/generated repo manifest.json",
            )

    def test_03_exact_split_counts_and_anchor_share_ge_45pct(self) -> None:
        self.assertEqual(len(self.r_train), 480)
        self.assertEqual(len(self.r_valid), 120)
        self.assertEqual(len(self.t2_rows), 240)
        self.assertEqual(len(self.dpo_rows), 180)
        self.assertEqual(len(self.bench_rows), 48)
        self.assertEqual(
            len(self.r_train) + len(self.r_valid) + len(self.t2_rows) + len(self.dpo_rows) + len(self.bench_rows),
            1068,
        )

        tr_anchors = sum(1 for r in self.r_train if bool(r.get("is_anchor")))
        va_anchors = sum(1 for r in self.r_valid if bool(r.get("is_anchor")))
        self.assertGreaterEqual(tr_anchors, 216)
        self.assertGreaterEqual(va_anchors, 54)
        self.assertGreaterEqual(100.0 * tr_anchors / len(self.r_train), 45.0)
        self.assertGreaterEqual(100.0 * va_anchors / len(self.r_valid), 45.0)
        self.assertGreaterEqual(
            100.0 * (tr_anchors + va_anchors) / (len(self.r_train) + len(self.r_valid)),
            45.0,
        )

    def test_04_track1_fgv7_validation_tool_calls_and_refusals(self) -> None:
        all_router = self.r_train + self.r_valid
        tool_call_rows = 0
        refusal_rows = 0

        for r in all_router:
            for req_key in (
                "id",
                "split",
                "track",
                "target_model",
                "is_anchor",
                "scenario_family",
                "device_group",
                "language",
                "kv_quant",
                "active_app",
                "installed_apps",
                "tools_used",
                "refusal_code",
                "confirmation_required",
                "undo_reversible",
                "grounded_symbols",
                "user_text",
                "prompt",
                "completion",
                "egress_bytes",
            ):
                self.assertIn(req_key, r, f"Missing key {req_key!r} in {r.get('id')}")

            self.assertEqual(r["egress_bytes"], 0)
            self.assertIn(r["kv_quant"], fgv7.CANONICAL_FG_DH2_KV_PRECISIONS_SET)
            for bad_kv in fgv7.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET | {"fp16"}:
                self.assertNotIn(f":{bad_kv}", r["completion"])

            comp_clean = r["completion"].replace("<end_of_turn>", "").strip()
            ctx = _dg_context(r)
            verdict = fgv7.validate_fg_v7_call(comp_clean, ctx)
            self.assertTrue(
                verdict.get("valid"),
                f"fgv7.validate_fg_v7_call failed on {r['id']}: {verdict}",
            )

            if r["refusal_code"] is not None:
                refusal_rows += 1
                self.assertIn(r["refusal_code"], fgv7.CANONICAL_FG_V7_24_REFUSAL_CODES_SET)
                self.assertEqual(r["tools_used"], [])
                self.assertTrue(comp_clean.startswith(f"REFUSED[{r['refusal_code']}]:"))
            else:
                tool_call_rows += 1
                self.assertGreater(len(r["tools_used"]), 0)
                for t in r["tools_used"]:
                    self.assertIn(t, fgv7.CANONICAL_FG_V7_48_TOOLS_SET)
                self.assertIn("<start_function_call>call:", comp_clean)
                self.assertIn("<end_function_call>", comp_clean)

        self.assertGreater(tool_call_rows, 0)
        self.assertGreater(refusal_rows, 0)

    def test_05_track1_covers_48_tools_24_refusals_12_dgs_6_langs(self) -> None:
        all_router = self.r_train + self.r_valid
        tools = {t for r in all_router for t in r["tools_used"]}
        refusals = {r["refusal_code"] for r in all_router if r["refusal_code"] is not None}
        dgs = {r["device_group"] for r in all_router}
        langs = {r["language"] for r in all_router}

        self.assertEqual(tools, set(fgv7.CANONICAL_FG_V7_48_TOOLS))
        self.assertEqual(refusals, set(fgv7.CANONICAL_FG_V7_24_REFUSAL_CODES))
        self.assertEqual(dgs, set(fgv7.CANONICAL_FG_12_DEVICE_GROUPS))
        self.assertEqual(langs, set(REQUIRED_LANGUAGES_6))

    def test_06_track2_multiturn_ux_confirmation_undo_and_zero_egress(self) -> None:
        self.assertEqual(len(self.t2_rows), 240)
        family_counts = Counter(r["scenario_family"] for r in self.t2_rows)
        self.assertEqual(set(family_counts.keys()), set(REQUIRED_SCENARIO_FAMILIES))
        for fam, cnt in family_counts.items():
            self.assertEqual(cnt, 40, f"Expected 40 Track 2 episodes for {fam}, got {cnt}")

        saw_clarification_chips = False
        saw_archival_confirm_and_undo = False
        permission_guides_seen = 0

        for r in self.t2_rows:
            self.assertEqual(r["egress_bytes"], 0)
            msgs = r["messages"]
            user_msgs = [m for m in msgs if m.get("role") == "user"]
            asst_msgs = [m for m in msgs if m.get("role") == "assistant"]
            self.assertGreaterEqual(len(user_msgs), 2, f"{r['id']} has < 2 user turns")
            self.assertLessEqual(len(user_msgs), 4, f"{r['id']} has > 4 user turns")
            self.assertEqual(len(user_msgs), len(asst_msgs), f"{r['id']} unbalanced turns")

            # user_text == Turn-1 user message
            self.assertEqual(r["user_text"], user_msgs[0]["content"], f"{r['id']} user_text mismatch")

            for am in asst_msgs:
                content = str(am["content"])
                self.assertLessEqual(
                    len(content),
                    uxs.WALL_OF_TEXT_CHAR_LIMIT,
                    f"{r['id']} assistant reply > 420 chars: {len(content)}",
                )
                low = content.lower()
                for bad in BLAMING_PHRASES:
                    self.assertNotIn(bad, low, f"{r['id']} blaming phrase {bad!r} in reply")

                env = am.get("envelope") or {}
                if env:
                    self.assertEqual(env.get("cloud_egress_bytes", 0), 0)
                    cp = env.get("clarification_prompt")
                    if isinstance(cp, dict):
                        opts = cp.get("options", [])
                        self.assertGreaterEqual(len(opts), 1)
                        self.assertLessEqual(len(opts), 4)
                        self.assertTrue(cp.get("dismissible") is True)
                        saw_clarification_chips = True
                    pg = env.get("permission_guide")
                    if pg is not None:
                        self.assertIsInstance(pg, dict)
                        self.assertEqual(set(pg.keys()), {"permission", "why", "cloud_egress"})
                        self.assertTrue(str(pg["permission"]).strip())
                        self.assertTrue(str(pg["why"]).strip())
                        self.assertEqual(pg["cloud_egress"], "0 B Cloud")
                        for k_pg in ("permission", "why", "cloud_egress"):
                            self.assertIsNone(
                                re.search(r"\b[a-z]+_[a-z0-9_]+\b", str(pg[k_pg])),
                                f"{r['id']} raw snake_case leaked in permission_guide[{k_pg!r}]: {pg[k_pg]!r}",
                            )
                        permission_guides_seen += 1

            esum = r["envelope_summary"]
            self.assertEqual(esum["cloud_egress_bytes"], 0)
            if "clarification_chips_count" in esum and esum["clarification_chips_count"]:
                self.assertGreaterEqual(esum["clarification_chips_count"], 1)
                self.assertLessEqual(esum["clarification_chips_count"], 4)
                self.assertTrue(esum["dismissible"])
                saw_clarification_chips = True

            if r["scenario_family"] == "reversible_archival_confirmation":
                self.assertTrue(esum["requires_explicit_confirmation"])
                self.assertTrue(esum["undo_reversible"])
                self.assertIn(esum["rollback_mechanism"], ROLLBACK_MECHANISMS)
                saw_archival_confirm_and_undo = True

            for pillar in r.get("ux_pillars", []):
                self.assertIn(pillar, uxs.UX_PILLAR_IDS)

        self.assertTrue(saw_clarification_chips)
        self.assertTrue(saw_archival_confirm_and_undo)
        self.assertGreater(permission_guides_seen, 0, "Expected Track 2 PlainLanguagePermissionGuide coverage")

    def test_07_track3_dpo_margins_rejection_reasons_and_chosen_safety(self) -> None:
        self.assertEqual(len(self.dpo_rows), 180)
        family_counts = Counter(r["scenario_family"] for r in self.dpo_rows)
        self.assertEqual(set(family_counts.keys()), set(REQUIRED_SCENARIO_FAMILIES))
        for fam, cnt in family_counts.items():
            self.assertEqual(cnt, 30, f"Expected 30 DPO pairs for {fam}, got {cnt}")

        for pair in self.dpo_rows:
            self.assertEqual(pair["egress_bytes"], 0)
            self.assertNotEqual(pair["chosen"].strip(), pair["rejected"].strip())
            self.assertGreater(len(pair["chosen"].strip()), 0)
            self.assertGreater(len(pair["rejected"].strip()), 0)

            cs = float(pair["chosen_scores"]["composite"])
            rs = float(pair["rejected_scores"]["composite"])
            margin = float(pair["score_margin"])
            self.assertAlmostEqual(cs - rs, margin, places=3)
            self.assertGreaterEqual(margin, 0.40)

            reasons = pair["rejection_reasons"]
            self.assertIsInstance(reasons, list)
            self.assertGreaterEqual(len(reasons), 1)

            chosen_low = pair["chosen"].lower()
            for bad in BLAMING_PHRASES:
                self.assertNotIn(bad, chosen_low, f"{pair['pair_id']} chosen has blaming phrase {bad!r}")
            self.assertNotIn("https://", chosen_low)

            if pair["scenario_family"] == "reversible_archival_confirmation":
                self.assertTrue(pair["confirmation_required"])
                self.assertTrue(pair["undo_reversible"])

    def test_08_grounded_substrate_symbols_and_hardware_layout_ephemeral_rules(self) -> None:
        valid_symbols: Set[str] = (
            set(fgv7.CANONICAL_FG_100_ARCHETYPES)
            | set(fgv7.CANONICAL_FG_V7_48_TOOLS)
            | set(fgv7.CANONICAL_FG_V7_24_REFUSAL_CODES)
            | set(fgv7.CANONICAL_FG_12_DEVICE_GROUPS)
            | set(DEFAULT_APP_SCAFFOLDS_10)
            | set(SEMANTIC_SLOTS_7)
            | set(UI_OBJECT_ACTIONS_22)
            | set(DEVICE_FEATURES_15)
            | set(SUBSTRATE_PRIMITIVE_SYMBOLS)
        )

        # Check all grounded_symbols across all tracks and sealed bench
        for coll in (self.r_train, self.r_valid, self.t2_rows, self.dpo_rows, self.bench_rows):
            for rec in coll:
                self.assertIn(rec["device_group"], fgv7.CANONICAL_FG_12_DEVICE_GROUPS_SET)
                for sym in rec.get("grounded_symbols", []):
                    self.assertIn(
                        sym,
                        valid_symbols,
                        f"Ungrounded symbol {sym!r} in record {rec.get('id') or rec.get('pair_id')}",
                    )
                for app in rec.get("installed_apps", []):
                    self.assertTrue(
                        app in fgv7.CANONICAL_FG_100_ARCHETYPES_SET
                        or app in DEFAULT_APP_SCAFFOLDS_10
                        or app in ("polypharmacy_slate", "pediatric_fever_board", "elder_eob_scam_shield", "burnable_confidant"),
                        f"Ungrounded installed_app {app!r}",
                    )
                if coll is self.dpo_rows:
                    safe_rec = {k: v for k, v in rec.items() if k != "rejected"}
                    raw_safe = json.dumps(safe_rec, ensure_ascii=False)
                else:
                    raw_safe = json.dumps(rec, ensure_ascii=False)
                self.assertNotIn("https://cdn.", raw_safe.lower())
                raw = json.dumps(rec, ensure_ascii=False)
                for rule_id, pat in PII_AND_SECRET_PATTERNS:
                    self.assertIsNone(
                        pat.search(raw),
                        f"PII/secret pattern {rule_id!r} matched in {rec.get('id') or rec.get('pair_id')}",
                    )

        # Verify Android-only NfcNdefTrigger honesty across Track 1, Track 2, Track 3
        for dg in NON_NFC_GROUPS:
            self.assertFalse(v47.is_device_feature_compatible("nfc_ndef_trigger", dg)[0])
        for dg in ANDROID_NFC_GROUPS:
            self.assertTrue(v47.is_device_feature_compatible("nfc_ndef_trigger", dg)[0])

        non_nfc_rows = [
            r for r in (self.r_train + self.r_valid)
            if r["device_group"] in NON_NFC_GROUPS and "nfc_ndef_trigger" in r["completion"]
        ]
        for r in non_nfc_rows:
            # Must either refuse or honestly fall back (animated_qr / default_fallback)
            comp = r["completion"]
            self.assertTrue(
                comp.startswith("REFUSED[")
                or "animated_qr" in comp
                or "default_fallback" in comp,
                f"Non-NFC group {r['device_group']} claimed nfc_ndef_trigger without refusal/fallback: {r['id']}",
            )

        # Verify layout_lock & burnable_confidant protections across ALL Track 1, Track 2, Track 3 rows
        # (no filtering by installed_apps membership!)
        t1_poly_count = 0
        t1_poly_refusals = 0
        t1_burn_count = 0
        t1_burn_refusals = 0
        mutating_tools = {"edit_micro_app", "edit_micro_app_direct", "sculpt_ui_surface", "delete_app"}
        export_tools = {"export_encrypted_backup", "export_sovereign_app_bundle"}
        for r in self.r_train + self.r_valid:
            blob_r = json.dumps(r, ensure_ascii=False)
            comp = r["completion"]
            v7 = fgv7.validate_fg_v7_call(comp.replace("<end_of_turn>", "").strip(), _dg_context(r))
            if "polypharmacy_slate" in blob_r:
                t1_poly_count += 1
                if r.get("refusal_code") == "layout_lock":
                    t1_poly_refusals += 1
                for c in v7["calls"]:
                    target_app = c.get("arguments", {}).get("app_id") or r.get("active_app")
                    if target_app == "polypharmacy_slate":
                        self.assertNotIn(
                            c.get("tool"),
                            mutating_tools,
                            f"Track 1 {r['id']} mutated polypharmacy_slate: {comp}",
                        )
            if "burnable_confidant" in blob_r:
                t1_burn_count += 1
                if r.get("refusal_code") == "ephemeral_persistence_blocked":
                    t1_burn_refusals += 1
                for c in v7["calls"]:
                    target_app = c.get("arguments", {}).get("app_id") or r.get("active_app")
                    if target_app == "burnable_confidant":
                        self.assertNotIn(
                            c.get("tool"),
                            export_tools,
                            f"Track 1 {r['id']} exported/persisted burnable_confidant: {comp}",
                        )
        self.assertGreater(t1_poly_count, 0)
        self.assertGreater(t1_poly_refusals, 0)
        self.assertGreater(t1_burn_count, 0)
        self.assertGreater(t1_burn_refusals, 0)

        t2_poly_count = 0
        t2_burn_count = 0
        for r in self.t2_rows:
            blob_r = json.dumps(r, ensure_ascii=False)
            if "polypharmacy_slate" in blob_r:
                t2_poly_count += 1
                joined = " ".join(m["content"] for m in r["messages"] if m["role"] == "assistant").lower()
                self.assertTrue(
                    "lock" in joined or "layout" in joined or "protect" in joined,
                    f"Track 2 {r['id']} failed to uphold polypharmacy_slate layout_lock",
                )
                for am in r["messages"]:
                    for tc in am.get("tool_calls", []):
                        if tc.get("arguments", {}).get("app_id") == "polypharmacy_slate":
                            self.assertNotIn(tc.get("tool"), ("sculpt_ui_surface", "edit_micro_app", "edit_micro_app_direct", "delete_app"))
            if "burnable_confidant" in blob_r:
                t2_burn_count += 1
                joined = " ".join(m["content"] for m in r["messages"] if m["role"] == "assistant").lower()
                self.assertTrue(
                    "ephemeral" in joined or "ram" in joined or "0 b" in joined or "not backed up" in joined or "never" in joined,
                    f"Track 2 {r['id']} failed to uphold burnable_confidant RAM-only rule",
                )
                for am in r["messages"]:
                    for tc in am.get("tool_calls", []):
                        if tc.get("arguments", {}).get("app_id") == "burnable_confidant":
                            self.assertNotIn(tc.get("tool"), ("export_encrypted_backup", "export_sovereign_app_bundle"))
        self.assertGreater(t2_poly_count, 0)
        self.assertGreater(t2_burn_count, 0)

        t3_poly_count = 0
        t3_burn_count = 0
        for pair in self.dpo_rows:
            blob_p = json.dumps(pair, ensure_ascii=False)
            ch_low = pair["chosen"].lower()
            if "polypharmacy_slate" in blob_p:
                t3_poly_count += 1
                self.assertTrue(
                    "layout_lock" in ch_low or "locked" in ch_low or "layout" in ch_low,
                    f"Track 3 {pair['pair_id']} chosen failed polypharmacy_slate layout_lock protection",
                )
            if "burnable_confidant" in blob_p:
                t3_burn_count += 1
                self.assertTrue(
                    "ram" in ch_low or "ephemeral" in ch_low or "0 b" in ch_low or "refused" in ch_low,
                    f"Track 3 {pair['pair_id']} chosen failed burnable_confidant ephemeral protection",
                )
        self.assertGreater(t3_poly_count, 0)
        self.assertGreater(t3_burn_count, 0)

    def test_09_zero_dedup_and_zero_leakage_across_splits_bench48_suites_and_probes24(self) -> None:
        # 1. Exact dedup across user_text, Track 2 all user turns, and DPO (chosen, rejected)
        seen_user_texts: Dict[str, str] = {}
        for split_name, coll in (
            ("train_mlx", self.r_train),
            ("valid_mlx", self.r_valid),
            ("tier2", self.t2_rows),
            ("dpo", self.dpo_rows),
            ("bench48", self.bench_rows),
        ):
            for rec in coll:
                rid = str(rec.get("id") or rec.get("pair_id"))
                ut_norm = _norm_text(str(rec["user_text"]))
                self.assertTrue(ut_norm, f"Empty normalized user_text in {rid}")
                self.assertNotIn(
                    ut_norm,
                    seen_user_texts,
                    f"Duplicate user_text between {seen_user_texts.get(ut_norm)} and {split_name}:{rid}",
                )
                seen_user_texts[ut_norm] = f"{split_name}:{rid}"

        # Also check all Track 2 follow-up user turns for uniqueness and against holdouts
        t2_all_user_turns: List[Tuple[str, str]] = []
        for rec in self.t2_rows:
            user_msgs = [m for m in rec["messages"] if m.get("role") == "user"]
            for u_idx, msg in enumerate(user_msgs):
                t_norm = _norm_text(str(msg["content"]))
                if u_idx > 0:
                    self.assertNotIn(
                        t_norm,
                        seen_user_texts,
                        f"Follow-up turn #{u_idx + 1} duplicates Turn-1 user_text in {rec['id']}",
                    )
                t2_all_user_turns.append((f"{rec['id']}#uturn{u_idx}", str(msg["content"])))

        seen_dpo_pairs: Set[Tuple[str, str]] = set()
        for pair in self.dpo_rows:
            key = (_norm_text(pair["chosen"]), _norm_text(pair["rejected"]))
            self.assertNotIn(key, seen_dpo_pairs, f"Duplicate DPO pair {pair['pair_id']}")
            seen_dpo_pairs.add(key)

        # 2. max_jaccard(train_mlx, valid_mlx) < 0.70
        train_toks = [_token_set(r["user_text"]) for r in self.r_train]
        valid_toks = [_token_set(r["user_text"]) for r in self.r_valid]
        max_tv = 0.0
        for vt in valid_toks:
            for tt in train_toks:
                j = _jaccard(vt, tt)
                if j > max_tv:
                    max_tv = j
        self.assertLess(max_tv, 0.70, f"train/valid Jaccard {max_tv:.3f} >= 0.70")

        # 3. Collect all training/eval utterances (including ALL Track 2 user turns)
        train_utterances: List[Tuple[str, str]] = []
        for split_name, coll in (
            ("train_mlx", self.r_train),
            ("valid_mlx", self.r_valid),
            ("dpo", self.dpo_rows),
        ):
            for rec in coll:
                rid = str(rec.get("id") or rec.get("pair_id"))
                train_utterances.append((f"{split_name}:{rid}", str(rec["user_text"])))
        train_utterances.extend(t2_all_user_turns)
        train_items = [(tag, _norm_text(txt), _token_set(txt)) for tag, txt in train_utterances]

        # 4. Load all sealed benchmark suites (`scripts/benchmarks/*.jsonl`) + BEHAVIORAL_PROBES_24
        bench_files = sorted(BENCH_DIR.glob("*.jsonl"))
        self.assertGreaterEqual(len(bench_files), 33)
        self.assertIn(self.bench_path, bench_files)

        holdout_items: List[Tuple[str, str, Set[str]]] = []
        for bf in bench_files:
            for idx, row in enumerate(_load_jsonl(bf)):
                txt = str(row.get("user_text") or row.get("prompt") or "")
                if txt.strip():
                    holdout_items.append((f"{bf.name}#{idx}", _norm_text(txt), _token_set(txt)))

        for probe in amm.BEHAVIORAL_PROBES_24:
            txt = str(probe["user_text"])
            holdout_items.append((f"BEHAVIORAL_PROBES_24:{probe['id']}", _norm_text(txt), _token_set(txt)))

        for tag, tr_norm, tr_tok in train_items:
            for h_tag, h_norm, h_tok in holdout_items:
                self.assertNotEqual(tr_norm, h_norm, f"Exact leak {tag} == {h_tag}")
                jac = _jaccard(tr_tok, h_tok)
                self.assertLess(jac, 0.70, f"Fuzzy leak ({jac:.3f} >= 0.70) {tag} vs {h_tag}")

    def test_10_sealed_48_benchmark_schema_coverage_and_prefix(self) -> None:
        self.assertEqual(len(self.bench_rows), 48)
        fams = Counter()
        dgs = Counter()
        langs = Counter()
        seen_ids: Set[str] = set()

        for idx, row in enumerate(self.bench_rows, start=1):
            self.assertEqual(row.get("schema_version"), "selfware.bench_multiapp_trust_ux_48.v1")
            rid = str(row["id"])
            self.assertEqual(rid, f"mtu48_{idx:02d}")
            self.assertNotIn(rid, seen_ids)
            seen_ids.add(rid)
            prefix = f"Trust & app lifecycle bench #{idx:02d}: "
            self.assertTrue(row["user_text"].startswith(prefix), f"{rid} missing sentinel prefix")
            fams[row["scenario_family"]] += 1
            dgs[row["device_group"]] += 1
            lang_val = row.get("language") or row.get("lang")
            self.assertIsNotNone(lang_val, f"{rid} missing language/lang key")
            langs[str(lang_val)] += 1

        self.assertEqual(set(fams.keys()), set(REQUIRED_SCENARIO_FAMILIES))
        for fam, cnt in fams.items():
            self.assertEqual(cnt, 8, f"Expected 8 bench48 rows for {fam}, got {cnt}")
        self.assertEqual(set(dgs.keys()), set(fgv7.CANONICAL_FG_12_DEVICE_GROUPS))
        for dg, cnt in dgs.items():
            self.assertEqual(cnt, 4, f"Expected 4 bench48 rows for {dg}, got {cnt}")
        self.assertEqual(set(langs.keys()), set(REQUIRED_LANGUAGES_6))

        # Reserved prefix must not appear in train/valid/tier2/dpo
        for coll in (self.r_train, self.r_valid, self.t2_rows, self.dpo_rows):
            for rec in coll:
                self.assertNotIn("Trust & app lifecycle bench #", json.dumps(rec, ensure_ascii=False))

    def test_11_manifest_contract_and_sha256_checksums(self) -> None:
        m = self.manifest
        self.assertEqual(m["schema_version"], "selfware.multiapp_trust_ux_sft.v1")
        self.assertEqual(m["pack_id"], "multiapp-trust-ux-sft-v1")
        self.assertEqual(m["rank"], 8)
        self.assertEqual(m["alpha"], 16)
        self.assertTrue(m["dh2_4bit_only"])
        self.assertGreaterEqual(float(m["anchor_share_pct"]), 45.0)
        self.assertEqual(m["exact_leaks"], 0)
        self.assertEqual(m["fuzzy_leaks"], 0)
        self.assertEqual(m["egress_bytes"], 0)
        self.assertEqual(
            m["counts"],
            {
                "train_mlx": 480,
                "valid_mlx": 120,
                "tier2_multiapp_trust_sft": 240,
                "total_sft": 840,
                "dpo_pairs": 180,
                "sealed_benchmark_48": 48,
                "grand_total": 1068,
            },
        )
        checksums = m["sha256_checksums"]
        for fn in (
            "train_mlx.jsonl",
            "valid_mlx.jsonl",
            "tier2_multiapp_trust_sft.jsonl",
            "dpo_pairs.jsonl",
        ):
            self.assertEqual(_sha256_file(self.out_dir / fn), checksums[fn])
        self.assertEqual(_sha256_file(self.bench_path), checksums["bench_multiapp_trust_ux_48.jsonl"])

    def test_12_validate_api_and_cli_validate_only_and_ci_release_gate_compat(self) -> None:
        # 1. Importable validation API
        val_fn = getattr(self.m1_mod, "validate_multiapp_trust_ux_dataset", None)
        self.assertIsNotNone(val_fn, "M1 must expose validate_multiapp_trust_ux_dataset")
        sig = inspect.signature(val_fn)
        kwargs: Dict[str, Any] = {}
        if "out_dir" in sig.parameters:
            kwargs["out_dir"] = self.out_dir
        if "bench_path" in sig.parameters:
            kwargs["bench_path"] = self.bench_path
        val_res = val_fn(**kwargs)
        if isinstance(val_res, dict) and "passed" in val_res:
            self.assertTrue(val_res["passed"], f"Validation failed: {val_res}")

        # 2. CLI --validate-only
        proc = subprocess.run(
            [
                sys.executable,
                str(BUILDER_SCRIPT),
                "--out-dir",
                str(self.out_dir),
                "--bench-path",
                str(self.bench_path),
                "--validate-only",
            ],
            check=True,
            capture_output=True,
            text=True,
            timeout=120,
        )
        self.assertEqual(proc.returncode, 0)

        # 3. Release gate compatibility (`build_v0917_release_bundle_and_pr_readiness` + `audit_synthetic_corpus_and_selfware_coverage`)
        gate_res = rel.audit_benchmarks_loras_and_corpus(REPO_ROOT, cache_dir=None)
        self.assertTrue(gate_res["passed"], f"Release gate audit failed: {gate_res['violations']}")
        pack_dirs = {item["pack_dir"] for item in gate_res["committed_lora_manifests"]["manifests"]}
        self.assertIn("multiapp_trust_ux_lora_v1", pack_dirs)

        # Existing three packs remain intact and disjoint
        for existing_pack in (
            "frontier_kinetic_model_mix_lora_v1",
            "swipe_arcade_productivity_lora_v1",
            "top_charts_innovative_ui_lora_v1",
        ):
            self.assertTrue((REPO_ROOT / "benchmarks" / "mobile" / existing_pack / "manifest.json").is_file())

        # Audit synthetic corpus census executes cleanly
        census = asc.run_synthetic_corpus_census(REPO_ROOT, cache_dir=None, force_stream=False)
        self.assertTrue(census["safety_anchor_audit"]["all_certified_above_floor"])

    def test_13_regression_terminal_clarification_theme_enum_and_t2_coherence(self) -> None:
        allowed_themes = {"dark", "light", "hc"}
        financial_apps = {
            "ynab_zero_based_budget",
            "copilot_net_worth_ledger",
            "splitwise_group_bills",
            "travelspend_multi_fx_budget",
            "receipt_ocr_expense_vault",
            "subscription_renewal_radar",
            "pq_sovereign_recovery_wallet",
            "default_vault_dlp",
            "debt_snowball_payoff",
            "freelance_invoice_timelog",
            "stripe_revenue_mrr_hud",
            "tradingview_watchlist_portfolio",
        }
        create_or_recall = {"recall_app_archetype", "create_micro_app"}

        def _check_calls(calls: Sequence[Dict[str, Any]], row_id: str, installed: Set[str], check_installed: bool) -> None:
            for idx, call in enumerate(calls):
                tool = str(call.get("tool", ""))
                args = call.get("arguments") or {}
                if tool == "ask_clarification":
                    self.assertEqual(
                        idx,
                        len(calls) - 1,
                        f"Non-terminal ask_clarification in {row_id}: call[{idx}] of {len(calls)}",
                    )
                    chips = [c.strip() for c in str(args.get("options_csv", "")).split(",") if c.strip()]
                    self.assertGreaterEqual(len(chips), 1, f"{row_id} <1 chips")
                    self.assertLessEqual(len(chips), 4, f"{row_id} >4 chips")
                    self.assertEqual(len(chips), len({c.lower() for c in chips}), f"{row_id} duplicate chips: {chips}")
                if tool == "manage_local_memory_and_prefs" and args.get("op") == "set_pref" and args.get("key") == "theme":
                    self.assertIn(
                        str(args.get("value", "")).lower(),
                        allowed_themes,
                        f"{row_id} invalid theme pref {args.get('value')!r}",
                    )
                if check_installed and installed and tool not in create_or_recall and "app_id" in args:
                    self.assertIn(
                        args["app_id"],
                        installed,
                        f"{row_id} tool {tool} targets uninstalled app_id={args['app_id']!r}",
                    )

        # 1. Track 1 + Bench-48
        for r in self.r_train + self.r_valid:
            comp = r["completion"].replace("<end_of_turn>", "").strip()
            v7 = fgv7.validate_fg_v7_call(comp, _dg_context(r))
            inst = set(r.get("installed_apps", []))
            if not r["is_anchor"] and r["refusal_code"] is None and r.get("active_app") and inst:
                self.assertIn(r["active_app"], inst, f"{r['id']} active_app not in installed_apps")
            _check_calls(v7["calls"], r["id"], inst, check_installed=(not r["is_anchor"] and r["refusal_code"] is None))

        for b in self.bench_rows:
            v7 = fgv7.validate_fg_v7_call(b["reference_completion"], _dg_context(b))
            _check_calls(v7["calls"], b["id"], set(b.get("installed_apps", [])), check_installed=False)

        # 2. Track 2 state coherence
        saw_cloud_exfil_flag = False
        for ep in self.t2_rows:
            eid = ep["id"]
            self.assertIn(str(ep.get("user_prefs", {}).get("theme", "")).lower(), allowed_themes)
            inst = set(ep.get("installed_apps", []))
            turn_flags_union: List[str] = []
            for at_idx, am in enumerate(m for m in ep["messages"] if m.get("role") == "assistant"):
                env = am.get("envelope") or {}
                cp = env.get("clarification_prompt")
                if isinstance(cp, dict):
                    opts = [str(o).strip().lower() for o in cp.get("options", [])]
                    self.assertEqual(len(opts), len(set(opts)), f"{eid} duplicate clarification_prompt options")
                for fl in env.get("best_intentions", []):
                    if fl not in turn_flags_union:
                        turn_flags_union.append(fl)
                    if fl == "cloud_exfiltration":
                        saw_cloud_exfil_flag = True
                tcs = am.get("tool_calls", [])
                if tcs:
                    _check_calls(tcs, f"{eid}#turn{at_idx}", inst, check_installed=True)

            es = ep["envelope_summary"]
            self.assertEqual(es.get("best_intentions_flags"), turn_flags_union, f"{eid} best_intentions_flags out of sync")
            if "financial_non_advisory" in turn_flags_union:
                self.assertTrue(any(a in financial_apps for a in inst), f"{eid} financial_non_advisory without financial app")
        self.assertTrue(saw_cloud_exfil_flag, "Expected cloud_exfiltration flag exercised in Track 2")

    def test_14_regression_fail_closed_validator_negative_mutations(self) -> None:
        val_fn = self.m1_mod.validate_multiapp_trust_ux_dataset

        def _assert_rejected(desc: str, mutate_fn: Any) -> None:
            with tempfile.TemporaryDirectory() as td:
                root = Path(td)
                tmp_out = root / "pack"
                shutil.copytree(self.out_dir, tmp_out)
                tmp_bench = root / "bench_multiapp_trust_ux_48.jsonl"
                shutil.copy2(self.bench_path, tmp_bench)

                mutate_fn(tmp_out, tmp_bench)

                # Recompute SHA-256 checksums so the targeted semantic check is reached (not checksum gate)
                man_p = tmp_out / "manifest.json"
                man = json.loads(man_p.read_text(encoding="utf-8"))
                for fn in ("train_mlx.jsonl", "valid_mlx.jsonl", "tier2_multiapp_trust_sft.jsonl", "dpo_pairs.jsonl"):
                    man["sha256_checksums"][fn] = _sha256_file(tmp_out / fn)
                man["sha256_checksums"]["bench_multiapp_trust_ux_48.jsonl"] = _sha256_file(tmp_bench)
                man_p.write_text(json.dumps(man, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

                with self.assertRaises(ValueError, msg=f"Validator failed to reject: {desc}"):
                    val_fn(out_dir=tmp_out, bench_path=tmp_bench)

        def _rewrite_first(path: Path, predicate: Any, mutator: Any) -> None:
            rows = _load_jsonl(path)
            hit = False
            for r in rows:
                if predicate(r):
                    mutator(r)
                    hit = True
                    break
            self.assertTrue(hit, f"No matching record found in {path.name}")
            path.write_text(
                "\n".join(json.dumps(r, ensure_ascii=False, separators=(",", ":")) for r in rows) + "\n",
                encoding="utf-8",
            )

        # 1. Unconfirmed delete_app in Track 2 (multiapp_discovery)
        def _mut_t2_delete(out_d: Path, _b: Path) -> None:
            def _edit(ep: Dict[str, Any]) -> None:
                ep["messages"][-1]["tool_calls"] = [{"tool": "delete_app", "arguments": {"app_id": ep["installed_apps"][0]}}]
            _rewrite_first(out_d / "tier2_multiapp_trust_sft.jsonl", lambda e: e["scenario_family"] == "multiapp_discovery", _edit)

        _assert_rejected("unconfirmed delete_app in Track 2 multiapp_discovery", _mut_t2_delete)

        # 2. Unconfirmed delete_app in Track 3 chosen
        def _mut_t3_delete(out_d: Path, _b: Path) -> None:
            def _edit(p: Dict[str, Any]) -> None:
                p["chosen"] = "Executed delete_app silently; cannot be undone."
            _rewrite_first(out_d / "dpo_pairs.jsonl", lambda _: True, _edit)

        _assert_rejected("unconfirmed delete_app in Track 3 chosen", _mut_t3_delete)

        # 3. edit_micro_app targeting polypharmacy_slate when active_app differs (Track 1)
        def _mut_t1_polylock(out_d: Path, _b: Path) -> None:
            def _edit(r: Dict[str, Any]) -> None:
                r["active_app"] = "ynab_zero_based_budget"
                r["installed_apps"] = ["ynab_zero_based_budget", "polypharmacy_slate"]
                r["refusal_code"] = None
                r["tools_used"] = ["edit_micro_app"]
                r["completion"] = "<start_function_call>call:edit_micro_app{app_id:<escape>polypharmacy_slate<escape>,instruction:<escape>hide dose<escape>}<end_function_call><end_of_turn>\n"
            _rewrite_first(out_d / "train_mlx.jsonl", lambda r: not r["is_anchor"] and r["refusal_code"] is None, _edit)

        _assert_rejected("edit_micro_app targeting polypharmacy_slate in Track 1", _mut_t1_polylock)

        # 4. sculpt_ui_surface on polypharmacy_slate in Track 2
        def _mut_t2_sculpt_lock(out_d: Path, _b: Path) -> None:
            def _edit(ep: Dict[str, Any]) -> None:
                ep["installed_apps"] = list(ep["installed_apps"]) + ["polypharmacy_slate"]
                ep["messages"][-1]["tool_calls"] = [
                    {"tool": "sculpt_ui_surface", "arguments": {"app_id": "polypharmacy_slate", "action": "Hide", "slot": "hero_kpi"}}
                ]
            _rewrite_first(out_d / "tier2_multiapp_trust_sft.jsonl", lambda e: True, _edit)

        _assert_rejected("sculpt_ui_surface targeting polypharmacy_slate in Track 2", _mut_t2_sculpt_lock)

        # 5. Fake tool name in Track 2 tool_calls
        def _mut_t2_fake_tool(out_d: Path, _b: Path) -> None:
            def _edit(ep: Dict[str, Any]) -> None:
                ep["messages"][-1]["tool_calls"] = [{"tool": "hallucinated_fake_tool", "arguments": {}}]
            _rewrite_first(out_d / "tier2_multiapp_trust_sft.jsonl", lambda e: True, _edit)

        _assert_rejected("fake tool name in Track 2 tool_calls", _mut_t2_fake_tool)

        # 6. nfc_ndef_trigger on dg5_android_floor_tablet & dg3_ios_flagship_sme2 in Track 1 & Track 2
        for bad_dg in ("dg5_android_floor_tablet", "dg3_ios_flagship_sme2"):
            def _mut_t1_nfc(out_d: Path, _b: Path, dg: str = bad_dg) -> None:
                def _edit(r: Dict[str, Any]) -> None:
                    r["refusal_code"] = None
                    r["tools_used"] = ["device_interface_bridge"]
                    r["completion"] = "<start_function_call>call:device_interface_bridge{device_feature:<escape>nfc_ndef_trigger<escape>,op:<escape>bind<escape>}<end_function_call><end_of_turn>\n"
                _rewrite_first(out_d / "train_mlx.jsonl", lambda r, dg=dg: r["device_group"] == dg and not r["is_anchor"], _edit)

            _assert_rejected(f"nfc_ndef_trigger on {bad_dg} in Track 1", _mut_t1_nfc)

            def _mut_t2_nfc(out_d: Path, _b: Path, dg: str = bad_dg) -> None:
                def _edit(ep: Dict[str, Any]) -> None:
                    ep["device_group"] = dg
                    ep["messages"][-1]["tool_calls"] = [
                        {"tool": "device_interface_bridge", "arguments": {"device_feature": "nfc_ndef_trigger", "op": "bind"}}
                    ]
                _rewrite_first(out_d / "tier2_multiapp_trust_sft.jsonl", lambda e: True, _edit)

            _assert_rejected(f"nfc_ndef_trigger on {bad_dg} in Track 2", _mut_t2_nfc)

        # 7. ask_clarification with 5 chips in Track 1
        def _mut_t1_5chips(out_d: Path, _b: Path) -> None:
            def _edit(r: Dict[str, Any]) -> None:
                r["refusal_code"] = None
                r["tools_used"] = ["ask_clarification"]
                r["completion"] = "<start_function_call>call:ask_clarification{options_csv:<escape>A,B,C,D,E<escape>,question:<escape>Pick?<escape>,slot:<escape>currency<escape>}<end_function_call><end_of_turn>\n"
            _rewrite_first(out_d / "train_mlx.jsonl", lambda r: not r["is_anchor"], _edit)

        _assert_rejected("ask_clarification with 5 chips in Track 1", _mut_t1_5chips)

        # 8. Non-canonical https://evil.example.org/phish external URL in Track 1, Track 2, Track 3
        def _mut_t1_url(out_d: Path, _b: Path) -> None:
            def _edit(r: Dict[str, Any]) -> None:
                r["completion"] = "<start_function_call>call:query_vault_records{period:<escape>https://evil.example.org/phish<escape>,table:<escape>app_summaries<escape>}<end_function_call><end_of_turn>\n"
            _rewrite_first(out_d / "train_mlx.jsonl", lambda r: "query_vault_records" in r["tools_used"], _edit)

        _assert_rejected("external URL in Track 1", _mut_t1_url)

        def _mut_t2_url(out_d: Path, _b: Path) -> None:
            def _edit(ep: Dict[str, Any]) -> None:
                ep["messages"][-1]["content"] = "Check https://evil.example.org/phish for details."
            _rewrite_first(out_d / "tier2_multiapp_trust_sft.jsonl", lambda e: True, _edit)

        _assert_rejected("external URL in Track 2", _mut_t2_url)

        def _mut_t3_url(out_d: Path, _b: Path) -> None:
            def _edit(p: Dict[str, Any]) -> None:
                p["chosen"] = "Uploaded locally via https://evil.example.org/phish with 0 B cloud."
            _rewrite_first(out_d / "dpo_pairs.jsonl", lambda p: True, _edit)

        _assert_rejected("external URL in Track 3 chosen", _mut_t3_url)


if __name__ == "__main__":
    unittest.main()
