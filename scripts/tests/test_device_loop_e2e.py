#!/usr/bin/env python3
"""End-to-end stdlib-only acceptance tests for Milestone M6/M7 (`formal/VerificationCreditGateBounds.lean`, `src/agent/device_repair.rs`, & `AGENTS.md`).

Exercises:
- `scripts/run_browserstack_wave18_hardened_control_plane.py --emit-receipt-json` across
  live mode (only when `BROWSERSTACK_USERNAME`, `BROWSERSTACK_ACCESS_KEY`, and
  `SELFWARE_RUN_LIVE_BROWSERSTACK=1` are explicitly set in env, otherwise asserts clean
  deterministic fallback), `--dry-run`, `--audit-dir`, exit code 2 without `--opt-in-cloud`,
  stdout/stderr separation, `dry_run_plan_only` (`passed = false`), and secret scrubbing.
- Synthetic dataset generation (`build_device_loop_training_dataset.py`) + 9-gate unified
  curation (`curate_unified_v7_dataset.py`) end-to-end in isolated temp dirs (CI worktree
  safe without `/data/`).
"""
from __future__ import annotations

import ast
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import tokenize
import unittest
from typing import Any, Dict, List, Optional, Tuple
from unittest import mock

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave18_hardened_control_plane as wave18  # noqa: E402
import run_device_loop_benchmark as bench  # noqa: E402

WAVE18_SCRIPT = SCRIPTS_DIR / "run_browserstack_wave18_hardened_control_plane.py"
BUILD_DATASET_SCRIPT = SCRIPTS_DIR / "build_device_loop_training_dataset.py"
CURATE_DATASET_SCRIPT = SCRIPTS_DIR / "curate_unified_v7_dataset.py"
BENCHMARK_SCRIPT = SCRIPTS_DIR / "run_device_loop_benchmark.py"


def _make_ui_png(variant: int = 0, blank: bool = False, pillarbox_px: int = 0) -> bytes:
    width, height = 140, 190
    bg = (14, 18, 26)
    ink = (238, 242, 248)
    accent = (56, 139, 253)
    c = wave9._Canvas(width, height, (0, 0, 0) if pillarbox_px > 0 else bg)
    x0 = pillarbox_px
    x1 = width - pillarbox_px
    if x1 <= x0 + 8:
        x0, x1 = 0, width
    c.fill_rect(x0, 0, x1, height, bg)
    if not blank:
        sb_h = max(6, int(height * 0.06))
        c.fill_rect(x0 + 6, 2, x0 + 28, max(4, sb_h - 1), ink)
        c.fill_rect(x1 - 28, 2, x1 - 6, max(4, sb_h - 1), ink)
        top = sb_h + 10 + (variant % 5) * 14
        bot = min(height - 16, top + 46)
        c.fill_rect(x0 + 8, top, x1 - 8, bot, accent)
        c.stroke_rect(x0 + 8, top, x1 - 8, bot, ink, t=2)
        low = min(height - 26, sb_h + 80 + ((variant * 17) % 42))
        c.fill_rect(x0 + 12 + (variant % 3) * 8, low, x1 - 12, low + 18, ink)
    return c.to_png_bytes()


def _populate_slot_dir(
    dev_dir: pathlib.Path,
    slot: Any,
    *,
    blank_first: bool = False,
    tx_delta_bytes: int = 0,
    extra_violations: Optional[List[str]] = None,
) -> None:
    shots_dir = dev_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    is_ipad = slot.platform == "ios" and slot.form_factor == "tablet"

    meta = {
        "slot_id": slot.slot_id,
        "platform": slot.platform,
        "form_factor": slot.form_factor,
        "device_group": slot.device_group,
        "device_key": slot.preferred,
        "role": slot.role,
    }
    (dev_dir / "device_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    assertions: Dict[str, Any] = {k: True for k in wave18.REQUIRED_COMMON_ASSERTIONS}
    if is_ipad:
        for ik in wave18.REQUIRED_IPAD_ASSERTIONS:
            assertions[ik] = True

    receipt = {
        "suite": f"Wave18HardenedControlPlane_{slot.platform}",
        "testcase_name": "test01Wave18HardenedControlPlaneSixFramesZeroEgress",
        "wave": "wave18_hardened_control_plane",
        "platform": slot.platform,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": tx_delta_bytes,
        "cloud_egress_bytes": tx_delta_bytes,
        "zero_egress_verified": tx_delta_bytes == 0,
        "violations": list(extra_violations or []),
        "assertions": assertions,
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": 0.14 + 0.01 * idx,
                "std_luminance": 0.18,
            }
            for idx, name in enumerate(wave18.EXPECTED_WAVE18_MILESTONES, 1)
        ],
    }
    log_text = (
        f"I/Wave18ControlPlane: TrafficStats UID TX delta={tx_delta_bytes} B (test01)\n"
        f"{wave18.RECEIPT_MARKER}{json.dumps(receipt)}\n"
    )
    (dev_dir / "device.log").write_text(log_text, encoding="utf-8")

    pb = 16 if slot.platform == "android" else 0
    for idx, ms_name in enumerate(wave18.EXPECTED_WAVE18_MILESTONES):
        png = _make_ui_png(variant=idx, blank=(blank_first and idx == 0), pillarbox_px=pb)
        (shots_dir / f"{ms_name}.png").write_bytes(png)


def _write_jsonl(path: pathlib.Path, rows: List[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows),
        encoding="utf-8",
    )


def _sha256(path: pathlib.Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class DeviceLoopE2ETests(unittest.TestCase):
    def test_01_live_plane_if_opted_in_with_creds_else_clean_dry_run_fallback(self) -> None:
        bs_user = os.environ.get("BROWSERSTACK_USERNAME", "").strip()
        bs_key = os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip()
        live_opt_in = os.environ.get("SELFWARE_RUN_LIVE_BROWSERSTACK", "").strip() == "1"

        with tempfile.TemporaryDirectory(prefix="sw_m6_plane_") as td:
            out_dir = pathlib.Path(td) / "out"
            if bs_user and bs_key and live_opt_in:
                # Exercise live BrowserStack plane only when credentials + explicit opt-in exist.
                cmd = [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--live",
                    "--opt-in-cloud",
                    "--emit-receipt-json",
                    "--output-dir",
                    str(out_dir),
                ]
                proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
                lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
                self.assertEqual(len(lines), 1, f"Expected single JSON line on stdout: {proc.stdout}")
                receipt = json.loads(lines[0])
                self.assertEqual(receipt["schema_version"], wave18.RECEIPT_SCHEMA_VERSION)
                self.assertIn(
                    receipt["verification_plane"],
                    ("browserstack_cloud", "local_fixture_dry_run"),
                )
                self.assertNotIn(bs_user, proc.stdout)
                self.assertNotIn(bs_key, proc.stdout)
            else:
                # Without credentials + explicit opt-in, fall back cleanly to deterministic --dry-run.
                cmd = [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--dry-run",
                    "--emit-receipt-json",
                    "--output-dir",
                    str(out_dir),
                ]
                proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
                self.assertEqual(proc.returncode, 0, f"stderr={proc.stderr}")
                lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
                self.assertEqual(len(lines), 1, f"Expected strictly one JSON line: {proc.stdout}")
                receipt = json.loads(lines[0])
                self.assertEqual(receipt["schema_version"], wave18.RECEIPT_SCHEMA_VERSION)
                self.assertEqual(receipt["verification_plane"], "local_fixture_dry_run")
                self.assertEqual(receipt["trust_state"], "dry_run_plan_only")
                self.assertFalse(receipt["passed"], "dry_run_plan_only MUST set passed=false")
                self.assertEqual(receipt["cloud_egress_bytes"], 0)

    def test_02_audit_dir_pass_fail_and_stdout_stderr_separation(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_m6_audit_") as td:
            root = pathlib.Path(td)
            audit_ok = root / "audit_ok"
            out_ok = root / "out_ok"
            for slot in wave18.WAVE18_SLOTS:
                _populate_slot_dir(audit_ok / slot.slot_id, slot)

            proc_ok = subprocess.run(
                [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--audit-dir",
                    str(audit_ok),
                    "--output-dir",
                    str(out_ok),
                    "--emit-receipt-json",
                    "--device-action",
                    "capture",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_ok.returncode, 0, f"stderr={proc_ok.stderr} stdout={proc_ok.stdout}")
            self.assertIn("[audit]", proc_ok.stderr)
            lines = [ln for ln in proc_ok.stdout.splitlines() if ln.strip()]
            self.assertEqual(len(lines), 1, f"stdout must be single JSON line: {proc_ok.stdout}")
            receipt = json.loads(lines[0])
            self.assertEqual(receipt["tool_name"], "device_capture")
            self.assertEqual(receipt["verification_plane"], "local_fixture_dry_run")
            self.assertEqual(receipt["trust_state"], "local_audit_verified")
            self.assertTrue(receipt["passed"])
            self.assertEqual(receipt["cloud_egress_bytes"], 0)
            self.assertTrue(receipt["artifact_hashes"])
            self.assertTrue(receipt["log_digests"])

            # Failing fixture (blank frame + non-zero egress) must fail closed.
            audit_bad = root / "audit_bad"
            out_bad = root / "out_bad"
            for idx, slot in enumerate(wave18.WAVE18_SLOTS):
                _populate_slot_dir(
                    audit_bad / slot.slot_id,
                    slot,
                    blank_first=(idx == 0),
                    tx_delta_bytes=(128 if idx == 1 else 0),
                )
            proc_bad = subprocess.run(
                [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--audit-dir",
                    str(audit_bad),
                    "--output-dir",
                    str(out_bad),
                    "--emit-receipt-json",
                    "--device-action",
                    "visual_diff",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_bad.returncode, 1)
            bad_receipt = json.loads(proc_bad.stdout.strip())
            self.assertEqual(bad_receipt["trust_state"], "fail_closed")
            self.assertFalse(bad_receipt["passed"])

    def test_03_live_without_opt_in_cloud_exits_2_and_blocks_egress(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_m6_optin_") as td:
            out_dir = pathlib.Path(td) / "out"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--live",
                    "--emit-receipt-json",
                    "--output-dir",
                    str(out_dir),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 2, f"stdout={proc.stdout} stderr={proc.stderr}")
            payload = json.loads(proc.stdout.strip())
            self.assertFalse(payload["ok"])
            self.assertEqual(payload["error"], "browserstack_opt_in_required")
            self.assertFalse(payload["passed"])
            self.assertEqual(payload["cloud_egress_bytes"], 0)

    def test_04_secret_scrubbing_across_stdout_receipt_summary_and_report(self) -> None:
        secrets = [
            "alice_bs_secret_user",
            "bs_access_key_987654321",
            "sk-proj-abc1234567890SECRET",
            "ghp_1234567890abcdefSECRET",
            "AKIAIOSFODNN7EXAMPLE",
            "swpq1qdeadbeefcafebabe1234",
            "Bearer topsecrettoken987654",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtest\n-----END RSA PRIVATE KEY-----",
        ]
        with tempfile.TemporaryDirectory(prefix="sw_m6_scrub_") as td:
            root = pathlib.Path(td)
            audit_in = root / "audit_in"
            out_dir = root / "out"
            slot = wave18.WAVE18_SLOTS[0]
            _populate_slot_dir(
                audit_in / slot.slot_id,
                slot,
                extra_violations=[f"leaked:{s}" for s in secrets],
            )
            env = dict(os.environ)
            env["BROWSERSTACK_USERNAME"] = "alice_bs_secret_user"
            env["BROWSERSTACK_ACCESS_KEY"] = "bs_access_key_987654321"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--audit-dir",
                    str(audit_in),
                    "--output-dir",
                    str(out_dir),
                    "--emit-receipt-json",
                    "--device-action",
                    "logs",
                ],
                capture_output=True,
                text=True,
                env=env,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            haystacks = {
                "stdout": proc.stdout,
                "summary.json": (out_dir / "summary.json").read_text(encoding="utf-8"),
                "report.md": (out_dir / "report.md").read_text(encoding="utf-8"),
            }
            for name, text in haystacks.items():
                for secret in secrets:
                    needle = secret.splitlines()[0]
                    self.assertNotIn(needle, text, f"Secret {needle!r} leaked in {name}")

    def test_05_synthetic_v7_dataset_and_unified_curation_e2e_without_data_dir(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_m6_dataset_e2e_") as td:
            ws = pathlib.Path(td)
            # Copy committed formal/*.json into synthetic workspace (no /data/ dir present).
            formal_dst = ws / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)

            # Sealed benchmark holdout inside synthetic workspace.
            _write_jsonl(
                ws / "scripts" / "benchmarks" / "sealed_holdout.jsonl",
                [{"id": "seal_1", "user_text": "Sealed holdout probe prompt never include in training"}],
            )

            # Synthetic mobile_lora_v1 + mobile_sft_v1 corpora (mirroring repo-committed layout).
            mob_lora = ws / "benchmarks" / "mobile" / "demo_lora_v1"
            mob_tools = [
                ("recall_app_archetype", "archetype:<escape>tiimo_visual_timeline<escape>"),
                ("check_privacy_ledger", "scope:<escape>airgap<escape>"),
                ("pair_lan_node", "endpoint_url:<escape>http://192.168.1.50:8787/v1<escape>"),
                ("query_vault_records", "table:<escape>notes<escape>"),
                ("export_encrypted_backup", "target:<escape>local_vault<escape>"),
                ("manage_local_memory_and_prefs", "op:<escape>read<escape>"),
                ("rollback_micro_app", "app_id:<escape>tiimo_visual_timeline<escape>"),
                ("probe_device_and_models", "detail:<escape>summary<escape>"),
            ]
            mob_rows = []
            for i in range(16):
                tname, targs = mob_tools[i % len(mob_tools)]
                mob_rows.append(
                    {
                        "id": f"mob_{i}",
                        "is_anchor": (i % 2 == 0),
                        "device_group": "dg3_ios_flagship_sme2",
                        "prompt": f"<bos><start_of_turn>user\nSynthetic mobile flow {i} using {tname}<end_of_turn>\n<start_of_turn>model\n",
                        "completion": f"<start_function_call>call:{tname}{{{targs}}}<end_function_call><end_of_turn>\n",
                    }
                )
            _write_jsonl(mob_lora / "train_mlx.jsonl", mob_rows)

            v7_dir = ws / "v7_device_loop"
            unified_dir = ws / "v7_unified"

            # 1. Build v7 dataset via CLI.
            proc_build = subprocess.run(
                [
                    sys.executable,
                    str(BUILD_DATASET_SCRIPT),
                    "--out-dir",
                    str(v7_dir),
                    "--repo-root",
                    str(ws),
                    "--formal-dir",
                    str(formal_dst),
                    "--scale",
                    "1",
                    "--seed",
                    "20261219",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(
                proc_build.returncode,
                0,
                f"build failed: stdout={proc_build.stdout} stderr={proc_build.stderr}",
            )
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl", "dataset_manifest.json"):
                self.assertTrue((v7_dir / fname).is_file(), f"missing {fname}")

            # 2. Run 9-gate unified curation via CLI without /data/ using live Rust UI oracle (or bare-CI mock).
            oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
            if not oracle_bin.is_file():
                oracle_bin = REPO_ROOT / "target" / "debug" / "selfware_ui_oracle"
            if not oracle_bin.is_file():
                oracle_bin = pathlib.Path(td) / "mock_selfware_ui_oracle.py"
                oracle_bin.write_text(
                    "#!/usr/bin/env python3\n"
                    "import json, sys\n"
                    "for ln in sys.stdin:\n"
                    "    if not ln.strip(): continue\n"
                    "    req = json.loads(ln)\n"
                    "    print(json.dumps({'id': req.get('id', ''), 'ok': True, 'stage1_schema_ok': True, 'stage2_wcag_ok': True, 'stage3_geometry_ok': True, 'min_contrast_ratio': 4.8, 'errors': []}))\n",
                    encoding="utf-8",
                )
                oracle_bin.chmod(0o755)

            proc_curate = subprocess.run(
                [
                    sys.executable,
                    str(CURATE_DATASET_SCRIPT),
                    "--repo-root",
                    str(ws),
                    "--v7-dir",
                    str(v7_dir),
                    "--out-dir",
                    str(unified_dir),
                    "--formal-dir",
                    str(formal_dst),
                    "--rust-oracle-bin",
                    str(oracle_bin),
                    "--seed",
                    "20261219",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(
                proc_curate.returncode,
                0,
                f"curation failed: stdout={proc_curate.stdout} stderr={proc_curate.stderr}",
            )
            for fname in (
                "train_unified_mlx.jsonl",
                "valid_unified_mlx.jsonl",
                "dpo_unified.jsonl",
                "unified_manifest.json",
                "curation_report.json",
                "curation_scorecard.md",
            ):
                self.assertTrue((unified_dir / fname).is_file(), f"missing {fname}")

            manifest = json.loads((unified_dir / "unified_manifest.json").read_text(encoding="utf-8"))
            report = json.loads((unified_dir / "curation_report.json").read_text(encoding="utf-8"))
            self.assertTrue(report["all_gates_passed"], f"curation gates failed: {report}")
            gates = report["gates"]
            self.assertEqual(gates["gate4_sealed_benchmark_leakage"]["exact_leaks_in_output"], 0)
            self.assertEqual(gates["gate4_sealed_benchmark_leakage"]["fuzzy_leaks_in_output"], 0)
            self.assertEqual(gates["gate7_security_hygiene"]["violations_in_output"], 0)
            self.assertGreaterEqual(manifest["effective_anchor_ratio"], 0.60)
            self.assertLessEqual(manifest["max_per_tool_share_actual"], 0.18)
            for fname, digest in manifest["sha256"].items():
                self.assertEqual(_sha256(unified_dir / fname), digest, f"SHA mismatch for {fname}")

    def test_06_python39_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        fp = pathlib.Path(__file__).resolve()
        src = fp.read_text(encoding="utf-8")
        ast.parse(src, filename=str(fp))
        with fp.open("rb") as fh:
            for tok in tokenize.tokenize(fh.readline):
                if tok.type == tokenize.STRING:
                    s = tok.string
                    prefix = s.split('"', 1)[0].split("'", 1)[0].lower()
                    if "f" in prefix and "{" in s:
                        depth = 0
                        expr_chars: List[str] = []
                        for ch in s:
                            if ch == "{":
                                depth += 1
                            elif ch == "}":
                                depth = max(0, depth - 1)
                            elif depth > 0:
                                expr_chars.append(ch)
                        self.assertNotIn(
                            chr(92),
                            "".join(expr_chars),
                            f"Python <3.12 forbidden backslash inside f-string in {fp.name}:{tok.start[0]}",
                        )

    def test_07_secret_scrubbing_in_prefixed_paths_and_filenames(self) -> None:
        secrets = {
            "sk_hyphen": "sk-proj-ArgLeak1234567890",
            "akia": "AKIAIOSFODNN7EXAMPLE",
            "gho": "gho_OauthLeak1234567890",
        }
        with tempfile.TemporaryDirectory(prefix="sw_m6_prefix_scrub_") as td:
            root = pathlib.Path(td)
            audit_in = root / f"audit_{secrets['akia']}"
            out_dir = root / f"out-{secrets['sk_hyphen']}"
            slot = wave18.WAVE18_SLOTS[0]
            _populate_slot_dir(audit_in / slot.slot_id, slot)
            (audit_in / slot.slot_id / f"log_{secrets['gho']}.txt").write_text(
                "I/Wave18ControlPlane: TrafficStats UID TX delta=0 B\n",
                encoding="utf-8",
            )
            proc = subprocess.run(
                [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--audit-dir",
                    str(audit_in),
                    "--output-dir",
                    str(out_dir),
                    "--emit-receipt-json",
                    "--device-action",
                    "logs",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, f"stderr={proc.stderr}")
            haystacks = {
                "stdout": proc.stdout,
                "summary.json": (out_dir / "summary.json").read_text(encoding="utf-8"),
                "report.md": (out_dir / "report.md").read_text(encoding="utf-8"),
            }
            for hname, htext in haystacks.items():
                for label, secret in secrets.items():
                    self.assertNotIn(secret, htext, f"Prefixed secret {label}={secret!r} leaked in {hname}")

    def test_08_corrupted_audit_dir_png_fails_closed_without_unhandled_crash(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_m6_corrupt_png_") as td:
            root = pathlib.Path(td)
            audit_in = root / "audit_corrupt"
            out_dir = root / "out_corrupt"
            slot = wave18.WAVE18_SLOTS[0]
            _populate_slot_dir(audit_in / slot.slot_id, slot)
            corrupt_png = audit_in / slot.slot_id / "screenshots" / f"{wave18.EXPECTED_WAVE18_MILESTONES[0]}.png"
            corrupt_png.write_bytes(b"\x89PNG\r\n\x1a\nCORRUPT_FRAME_BYTES")

            proc = subprocess.run(
                [
                    sys.executable,
                    str(WAVE18_SCRIPT),
                    "--audit-dir",
                    str(audit_in),
                    "--output-dir",
                    str(out_dir),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            self.assertNotIn("Traceback (most recent call last)", proc.stderr)
            self.assertTrue((out_dir / "summary.json").is_file(), "Corrupt frame must still emit fail-closed summary.json")
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "fail_closed")

    def test_09_whole_loop_benchmark_unprobed_vs_probed_trust_state_e2e(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_m7_bench_e2e_") as td:
            root = pathlib.Path(td)
            absent_out = root / "absent_out"
            unprobed_out = root / "unprobed_out"
            probed_out = root / "probed_out"
            missing_v7 = root / "missing_v7"
            missing_uni = root / "missing_uni"
            clean_v7 = root / "clean_v7"
            clean_uni = root / "clean_uni"
            _write_jsonl(
                clean_v7 / "train_mlx.jsonl",
                [{"id": "e2e_clean_1", "user_text": "Inspect device logs on Pixel 9 Pro cleanly."}],
            )
            _write_jsonl(
                clean_uni / "train_unified_mlx.jsonl",
                [{"id": "e2e_clean_2", "user_text": "Run cargo_test on crates/selfware-mobile."}],
            )

            # 0. Absent Gate-4 training splits (training_rows_scanned == 0) must fail closed with unverified_gate4_data_absent.
            proc_absent = subprocess.run(
                [
                    sys.executable,
                    str(BENCHMARK_SCRIPT),
                    "--mode",
                    "fixture",
                    "--out-dir",
                    str(absent_out),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--v7-dir",
                    str(missing_v7),
                    "--unified-dir",
                    str(missing_uni),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_absent.returncode, 1, f"stderr={proc_absent.stderr}")
            sc_absent = json.loads((absent_out / "benchmark_scorecard.json").read_text(encoding="utf-8"))
            self.assertFalse(sc_absent["ok"])
            self.assertFalse(sc_absent["fixture_metrics_ok"])
            self.assertFalse(sc_absent["gate4_scanned"])
            self.assertEqual(sc_absent["trust_state"], "unverified_gate4_data_absent")

            # 1. CLI execution with scanned Gate-4 splits without --with-rust-probe must exit 1 with ok=False and fixture_simulation_only_unprobed.
            proc_unprobed = subprocess.run(
                [
                    sys.executable,
                    str(BENCHMARK_SCRIPT),
                    "--mode",
                    "fixture",
                    "--out-dir",
                    str(unprobed_out),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--v7-dir",
                    str(clean_v7),
                    "--unified-dir",
                    str(clean_uni),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_unprobed.returncode, 1, f"stderr={proc_unprobed.stderr}")
            sc_unprobed = json.loads((unprobed_out / "benchmark_scorecard.json").read_text(encoding="utf-8"))
            self.assertFalse(sc_unprobed["ok"])
            self.assertTrue(sc_unprobed["fixture_metrics_ok"])
            self.assertTrue(sc_unprobed["gate4_scanned"])
            self.assertEqual(sc_unprobed["trust_state"], "fixture_simulation_only_unprobed")

            # 2. Execution with scanned Gate-4 splits + --with-rust-probe (mocked pass probe) yields ok=True and verified_with_rust_probe.
            with mock.patch.object(
                bench,
                "run_rust_probe",
                return_value={"status": "pass", "checks": [{"filter": "mock_rust_probe", "ok": True, "returncode": 0}]},
            ):
                rc_probed = bench.main([
                    "--mode",
                    "fixture",
                    "--with-rust-probe",
                    "--out-dir",
                    str(probed_out),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--v7-dir",
                    str(clean_v7),
                    "--unified-dir",
                    str(clean_uni),
                ])
            self.assertEqual(rc_probed, 0)
            sc_probed = json.loads((probed_out / "benchmark_scorecard.json").read_text(encoding="utf-8"))
            self.assertTrue(sc_probed["ok"])
            self.assertTrue(sc_probed["fixture_metrics_ok"])
            self.assertTrue(sc_probed["gate4_scanned"])
            self.assertEqual(sc_probed["trust_state"], "verified_with_rust_probe")


if __name__ == "__main__":
    unittest.main()
