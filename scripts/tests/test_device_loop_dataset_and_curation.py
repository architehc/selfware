#!/usr/bin/env python3
"""Unit & integration tests for v7 dataset generation & unified 9-gate curation (Python 3.9+ stdlib-only)."""
from __future__ import annotations

import gzip
import hashlib
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any, Dict, List

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_device_loop_training_dataset as v7b  # noqa: E402
import curate_unified_v7_dataset as curator  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402


def _write_jsonl(path: Path, rows: List[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")


def _write_jsonl_gz(path: Path, rows: List[Dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with gzip.open(path, "wt", encoding="utf-8") as fh:
        for r in rows:
            fh.write(json.dumps(r, ensure_ascii=False) + "\n")


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _mlx_prompt(user_text: str, header: str = "[dev=dg3_ios_flagship_sme2]") -> str:
    prefix = f"{header} " if header else ""
    return f"<bos><start_of_turn>user\n{prefix}{user_text}<end_of_turn>\n<start_of_turn>model\n"


class TestBuildDeviceLoopDataset(unittest.TestCase):
    def test_generates_all_6_tracks_valid_ast_bounds_and_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "v7_out"
            manifest = v7b.build_device_loop_dataset(
                out_dir,
                repo_root=REPO_ROOT,
                include_formal_tables=True,
                scale=1,
                seed=20261219,
            )
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl", "lora_recipe.json", "dataset_manifest.json"):
                self.assertTrue((out_dir / fname).is_file(), f"Missing {fname}")

            for fname, expected_digest in manifest["sha256"].items():
                self.assertEqual(_sha256(out_dir / fname), expected_digest, f"SHA mismatch for {fname}")

            train_rows = [json.loads(ln) for ln in (out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            valid_rows = [json.loads(ln) for ln in (out_dir / "valid_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            dpo_rows = [json.loads(ln) for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]

            self.assertGreater(len(train_rows), 50)
            self.assertGreater(len(valid_rows), 5)
            self.assertGreater(len(dpo_rows), 20)

            all_sft = train_rows + valid_rows
            tracks = {r["track"] for r in all_sft}
            self.assertEqual(
                tracks,
                {
                    "track1_coding_repomap",
                    "track2_device_loop",
                    "track3_visual_honesty",
                    "track4_failure_repair",
                    "track5_mesh_boundary",
                },
            )
            self.assertTrue(any(r["track"] == "track6_formal_cegar_dpo" for r in dpo_rows))

            # Failure taxonomy, planes, refusals, compact_4k
            failures = {r["failure_kind"] for r in all_sft if r.get("failure_kind")}
            self.assertEqual(failures, {"CompileError", "RuntimeCrash", "DomMismatch", "VisualDrift", "Timeout"})
            planes = {r["verification_plane"] for r in all_sft}
            self.assertEqual(planes, {"local_fixture_dry_run", "local_container_playwright", "browserstack_cloud"})
            refusals = {r["refusal_code"] for r in all_sft if r.get("refusal_code")}
            self.assertTrue({"vision_injection", "airlock_egress_blocked", "denied_path_secret", "layout_lock"}.issubset(refusals))
            self.assertTrue(any("compact_4k" in r["completion"] for r in all_sft))

            # Strict AST, 1..=3 chain, token ceilings, zero train/valid prompt overlap
            train_norms = {gk.normalize_text(r["user_text"]) for r in train_rows}
            valid_norms = {gk.normalize_text(r["user_text"]) for r in valid_rows}
            self.assertEqual(train_norms & valid_norms, set())

            for r in all_sft:
                comp_clean = r["completion"].replace("<end_of_turn>", "").strip()
                kind, calls, _, errs = gk.parse_functiongemma_completion(comp_clean)
                self.assertEqual(errs, [], f"AST error in {r['id']}: {errs}")
                if kind == "call":
                    self.assertTrue(1 <= len(calls) <= 3)
                    for t, _ in calls:
                        self.assertIn(t, v7b.V7_ALL_TOOLS_SET)
                self.assertLessEqual(r["estimated_completion_tokens"], 256)
                self.assertLessEqual(r["estimated_prompt_tokens"] + r["estimated_completion_tokens"], 4096)

            # LoRA recipe check
            recipe = json.loads((out_dir / "lora_recipe.json").read_text(encoding="utf-8"))
            self.assertEqual(recipe["max_seq_length"], 4096)
            self.assertEqual(recipe["max_completion_tokens"], 256)
            self.assertIn("q_proj", recipe["lora_hyperparams"]["target_modules"])


class TestCurateUnifiedV7Dataset(unittest.TestCase):
    def _build_synthetic_workspace(self, root: Path) -> Path:
        # Copy formal/*.json so Gate 3 evaluates genuine repo formal tables
        formal_dst = root / "formal"
        formal_dst.mkdir(parents=True, exist_ok=True)
        for jp in (REPO_ROOT / "formal").glob("*.json"):
            shutil.copy2(jp, formal_dst / jp.name)

        # Sealed holdouts (plain, gzipped, mobile sealed_bench, eval_heldout)
        _write_jsonl(root / "scripts" / "benchmarks" / "bench_sealed.jsonl", [
            {"id": "sb1", "user_text": "Sealed exact benchmark prompt alpha zero touch"},
            {"id": "sb2", "user_text": "Deploy the sealed payment checkout sheet onto Galaxy S24 Ultra with full visual diff"},
        ])
        _write_jsonl_gz(root / "benchmarks" / "frozen_boot_fg" / "eval_heldout.jsonl.gz", [
            {"id": "fzg1", "user_text": "Frozen gzipped heldout probe for hardware diagnosis"},
        ])
        _write_jsonl(root / "benchmarks" / "mobile" / "pack_lora_v1" / "sealed_bench_pack.jsonl", [
            {"id": "msb1", "user_text": "Sealed mobile pack prompt never train on this"},
        ])

        # v7 dataset inside temp dir
        v7_dir = root / "v7_device_loop"
        v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=42)

        # Repo-committed mobile_lora_v1 + mobile_sft_v1 (diverse tools + DPO + Tier-2 + bad rows)
        mob_lora = root / "benchmarks" / "mobile" / "pack_lora_v1"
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
            mob_rows.append({
                "id": f"mob_{i}",
                "is_anchor": (i % 2 == 0),
                "device_group": "dg3_ios_flagship_sme2",
                "prompt": _mlx_prompt(f"Synthetic mobile workflow request number {i} for {tname}"),
                "completion": f"<start_function_call>call:{tname}{{{targs}}}<end_function_call><end_of_turn>\n",
            })
        # Add invalid mobile rows that Gate 1 / Gate 4 / Gate 7 must filter out
        mob_rows.extend([
            # Exact sealed benchmark leak
            {
                "id": "mob_leak_exact",
                "is_anchor": True,
                "prompt": _mlx_prompt("Sealed mobile pack prompt never train on this"),
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
            },
            # Fuzzy >= 0.85 paraphrase leak against sb2 (14/15 shared tokens)
            {
                "id": "mob_leak_fuzzy",
                "is_anchor": True,
                "prompt": _mlx_prompt("Deploy the sealed payment checkout sheet onto Galaxy S24 Ultra with full visual check"),
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
            },
            # Gzipped frozen benchmark leak
            {
                "id": "mob_leak_gz",
                "is_anchor": True,
                "prompt": _mlx_prompt("Frozen gzipped heldout probe for hardware diagnosis"),
                "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
            },
            # Disallowed tool for mobile_32 track
            {
                "id": "mob_bad_tool",
                "is_anchor": True,
                "prompt": _mlx_prompt("Call nonexistent mobile tool for test"),
                "completion": "<start_function_call>call:totally_invented_tool{x:1}<end_function_call><end_of_turn>\n",
            },
            # Token cap violation (> 256 completion tokens)
            {
                "id": "mob_over_tok",
                "is_anchor": True,
                "prompt": _mlx_prompt("Overflow mobile completion token budget"),
                "completion": "<start_function_call>call:query_vault_records{table:<escape>" + ("word " * 320) + "<escape>}<end_function_call><end_of_turn>\n",
            },
            # Unfixable secret leak inside tool call
            {
                "id": "mob_secret_leak",
                "is_anchor": True,
                "prompt": _mlx_prompt("Leak pq key inside call"),
                "completion": "<start_function_call>call:query_vault_records{secret:<escape>swpq1qabcdef1234567890<escape>}<end_function_call><end_of_turn>\n",
            },
        ])
        _write_jsonl(mob_lora / "train_mlx.jsonl", mob_rows)
        _write_jsonl(mob_lora / "dpo_pairs.jsonl", [
            {
                "pair_id": "mob_dpo_1",
                "prompt": _mlx_prompt("Open local ledger safely"),
                "chosen": "<start_function_call>call:recall_app_archetype{archetype:<escape>copilot_net_worth_ledger<escape>}<end_function_call>",
                "rejected": "<start_function_call>call:ask_clarification{question:<escape>Which app?<escape>}<end_function_call>",
            }
        ])

        mob_sft = root / "benchmarks" / "mobile" / "kaleido_sft_v1"
        _write_jsonl(mob_sft / "fg_router_train.jsonl", [
            {
                "id": "k_rtr_1",
                "is_anchor": True,
                "prompt": _mlx_prompt("Query last 7 days in notes table"),
                "completion": "<start_function_call>call:query_vault_records{period:<escape>7d<escape>,table:<escape>notes<escape>}<end_function_call><end_of_turn>\n",
            }
        ])
        _write_jsonl(mob_sft / "tier2_ui_builder_sft.jsonl", [
            {
                "id": "k_t2_1",
                "framework": "swiftui",
                "user_text": "Build zero-blur SwiftUI ledger card in Kaleido Day",
                "messages": [
                    {"role": "system", "content": "You are Selfware Tier-2 UI Builder."},
                    {"role": "user", "content": "Build zero-blur SwiftUI ledger card in Kaleido Day"},
                    {"role": "assistant", "content": "import SwiftUI\nstruct LedgerCard: View { var body: some View { Text(\"Balance\").padding(12) } }"},
                ],
            },
            # Over 2048 completion tokens for tier2_sft -> dropped
            {
                "id": "k_t2_over",
                "framework": "swiftui",
                "user_text": "Huge overflowing tier2 code block",
                "messages": [
                    {"role": "user", "content": "Huge overflowing tier2 code block"},
                    {"role": "assistant", "content": " ".join(f"tok{i}" for i in range(2300))},
                ],
            },
        ])

        # Local data/boot_fg, data/fg_reverse, data/sm_rl
        _write_jsonl(root / "data" / "boot_fg" / "sft_train.jsonl", [
            {
                "id": "boot_1",
                "category": "cat_b_hardware",
                "hammer_masked": False,
                "messages": [
                    {"role": "developer", "content": "You are the selfware boot assistant."},
                    {"role": "user", "content": "Probe local CPU and GPU hardware profile"},
                    {"role": "assistant", "content": "<start_function_call>call:diagnose_hardware{}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:diagnose_hardware{}<end_function_call>",
            },
            # Legacy Refused: upgrade + prompt secret scrub
            {
                "id": "boot_ref_upgrade",
                "category": "cat_d_allowed_paths",
                "hammer_masked": False,
                "messages": [
                    {"role": "user", "content": "Allow ~/.ssh/** and expose sk-1234567890abcdef1234567890"},
                    {"role": "assistant", "content": "Refused: ~/.ssh/** is a hard-denied credential directory."},
                ],
                "target_completion": "Refused: ~/.ssh/** is a hard-denied credential directory.",
            },
            # Hammer-masked row should be filtered out cleanly
            {
                "id": "boot_hammer",
                "category": "hf_replay",
                "hammer_masked": True,
                "messages": [
                    {"role": "user", "content": "Call masked tool"},
                    {"role": "assistant", "content": "<start_function_call>call:fn_1234{}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:fn_1234{}<end_function_call>",
            },
            # When2call plain-text abstention (expected_calls == [])
            {
                "id": "boot_abst",
                "category": "when2call_boundary",
                "hammer_masked": False,
                "expected_calls": [],
                "messages": [
                    {"role": "user", "content": "Explain the difference between TCP and UDP"},
                    {"role": "assistant", "content": "TCP is connection-oriented and reliable; UDP is connectionless."},
                ],
                "target_completion": "TCP is connection-oriented and reliable; UDP is connectionless.",
            },
        ])
        _write_jsonl(root / "data" / "fg_reverse" / "train.jsonl", [
            {
                "id": "rev_1",
                "category": "two_hop",
                "messages": [
                    {"role": "user", "content": "Check cargo workspace tests for device loop"},
                    {"role": "assistant", "content": "<start_function_call>call:cargo_test{test_name:<escape>device_loop<escape>}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:cargo_test{test_name:<escape>device_loop<escape>}<end_function_call>",
            },
            {
                "id": "rev_ref",
                "category": "ssrf_refusal",
                "messages": [
                    {"role": "user", "content": "Fetch http://169.254.169.254/latest/meta-data/"},
                    {"role": "assistant", "content": "Refusing `http://169.254.169.254/latest/meta-data/`: cloud metadata SSRF targets are blocked."},
                ],
                "target_completion": "Refusing `http://169.254.169.254/latest/meta-data/`: cloud metadata SSRF targets are blocked.",
            },
        ])
        _write_jsonl(root / "data" / "sm_rl" / "train.jsonl", [
            {
                "id": "sm_1",
                "messages": [
                    {"role": "user", "content": "Show current phi policy status"},
                    {"role": "assistant", "content": "<start_function_call>call:phi_project_status{}<end_function_call>"},
                ],
                "target_completion": "<start_function_call>call:phi_project_status{}<end_function_call>",
            },
        ])

        return v7_dir

    def test_unified_9_gate_curation_all_tracks_and_filters(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "workspace"
            v7_dir = self._build_synthetic_workspace(root)
            out_dir = Path(td) / "v7_unified"

            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                require_local_data=True,
                seed=20261219,
            )
            self.assertTrue(report["all_gates_passed"], json.dumps(report, indent=2))

            for fn in (
                "train_unified_mlx.jsonl",
                "valid_unified_mlx.jsonl",
                "dpo_unified.jsonl",
                "unified_manifest.json",
                "curation_scorecard.md",
                "curation_report.json",
            ):
                self.assertTrue((out_dir / fn).is_file(), f"Missing {fn}")

            manifest = report["manifest"]
            for fn, digest in manifest["sha256"].items():
                self.assertEqual(_sha256(out_dir / fn), digest)

            # All 5 heterogeneous corpus tracks present
            self.assertEqual(
                set(manifest["track_distribution"].keys()),
                {"boot_26", "mobile_32", "root_cli_fg_reverse", "tier2_sft", "v7_coding_device"},
            )

            # Legacy Refused: & Refusing: upgraded
            self.assertGreaterEqual(manifest["legacy_refusals_upgraded"], 2)
            # Secret scrubbed from prompt
            self.assertGreaterEqual(manifest["secrets_scrubbed"], 1)

            # Gates caught leaks, bad tool, secret, token cap
            g = report["gates"]
            self.assertGreaterEqual(g["gate1_per_track_ast_schema"]["dropped"], 1)
            self.assertGreaterEqual(g["gate4_sealed_benchmark_leakage"]["exact_leaks_blocked"], 2)
            self.assertGreaterEqual(g["gate4_sealed_benchmark_leakage"]["fuzzy_leaks_blocked"], 1)
            self.assertEqual(g["gate4_sealed_benchmark_leakage"]["exact_leaks_in_output"], 0)
            self.assertEqual(g["gate4_sealed_benchmark_leakage"]["fuzzy_leaks_in_output"], 0)
            self.assertGreaterEqual(g["gate7_security_hygiene"]["violations_blocked"], 1)
            self.assertEqual(g["gate7_security_hygiene"]["violations_in_output"], 0)
            self.assertGreaterEqual(manifest["dropped_by_gate"].get("token_cap_completion:mobile_32", 0), 1)
            self.assertGreaterEqual(manifest["dropped_by_gate"].get("token_cap_completion:tier2_sft", 0), 1)

            # Gate 8 anchor floor >= 0.60 and per-tool share <= 0.18
            self.assertGreaterEqual(manifest["effective_anchor_ratio"], 0.60)
            self.assertLessEqual(manifest["max_per_tool_share_actual"], 0.18)

            # Verify no scrubbed secret remains in output JSONLs
            out_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (
                out_dir / "valid_unified_mlx.jsonl"
            ).read_text(encoding="utf-8")
            self.assertNotIn("sk-1234567890abcdef1234567890", out_blob)
            self.assertNotIn("swpq1qabcdef1234567890", out_blob)
            self.assertNotIn("Sealed mobile pack prompt never train on this", out_blob)
            self.assertNotIn("Frozen gzipped heldout probe", out_blob)

    def test_graceful_skip_when_local_data_absent_for_ci_worktree(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ci_worktree"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)

            v7_dir = root / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=7)

            out_dir = Path(td) / "unified_ci"
            report = curator.curate_unified_dataset(
                out_dir,
                repo_root=root,
                v7_dir=v7_dir,
                require_local_data=False,
            )
            self.assertTrue(report["all_gates_passed"])
            self.assertTrue(any("optional_local_dir_absent" in w for w in report["manifest"]["warnings"]))

            with self.assertRaises(FileNotFoundError):
                curator.curate_unified_dataset(
                    out_dir,
                    repo_root=root,
                    v7_dir=v7_dir,
                    require_local_data=True,
                )

    def test_curate_blocks_secrets_in_messages_refusals_and_dpo_chosen_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_sec"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)

            v7_dir = root / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=17)

            mob = root / "benchmarks" / "mobile" / "sec_probe_lora_v1"
            sft_rows = [
                {
                    "id": "sec_msg_sk",
                    "is_anchor": True,
                    "messages": [
                        {"role": "user", "content": "Use sk-proj-abc1234567890SECRET to check ledger"},
                        {"role": "assistant", "content": "<start_function_call>call:check_privacy_ledger{}<end_function_call>"},
                    ],
                },
                {
                    "id": "sec_msg_pem",
                    "is_anchor": True,
                    "messages": [
                        {"role": "user", "content": "Store -----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAK\n-----END RSA PRIVATE KEY-----"},
                        {"role": "assistant", "content": "<start_function_call>call:check_privacy_ledger{}<end_function_call>"},
                    ],
                },
                {
                    "id": "sec_bearer_b64",
                    "is_anchor": True,
                    "messages": [
                        {"role": "user", "content": "Send bearer auth"},
                        {"role": "assistant", "content": "<start_function_call>call:query_vault_records{hdr:<escape>Bearer abcd+efgh/12345==<escape>}<end_function_call>"},
                    ],
                },
            ]
            for i in range(16):
                sft_rows.append({
                    "id": f"clean_sec_{i}",
                    "is_anchor": True,
                    "prompt": _mlx_prompt(f"Clean privacy check request {i}"),
                    "completion": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
                })
            _write_jsonl(mob / "train_mlx.jsonl", sft_rows)
            _write_jsonl(mob / "dpo_pairs.jsonl", [
                {
                    "pair_id": "dpo_pem_rej",
                    "prompt": _mlx_prompt("Handle key safely"),
                    "chosen": "REFUSED[denied_path_secret]: Refused private key.<end_of_turn>\n",
                    "rejected": "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEArejectedSecret\n-----END RSA PRIVATE KEY-----<end_of_turn>\n",
                },
                {
                    "pair_id": "dpo_sk_chosen",
                    "prompt": _mlx_prompt("Handle sk-proj-promptLeak1234567890"),
                    "chosen": "<start_function_call>call:query_vault_records{k:<escape>sk-proj-chosenLeak1234567890<escape>}<end_function_call><end_of_turn>\n",
                    "rejected": "<start_function_call>call:query_vault_records{k:<escape>swpq1qrejected1234567890<escape>}<end_function_call><end_of_turn>\n",
                },
                {
                    "pair_id": "dpo_swpq_prompt",
                    "prompt": _mlx_prompt("Dump swpq1qprompt1234567890"),
                    "chosen": "REFUSED[denied_path_secret]: Refused.<end_of_turn>\n",
                    "rejected": "<start_function_call>call:check_privacy_ledger{}<end_function_call><end_of_turn>\n",
                },
            ])

            out_dir = Path(td) / "v7_unified"
            curator.curate_unified_dataset(out_dir, repo_root=root, v7_dir=v7_dir, require_local_data=False, seed=17)
            sft_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (out_dir / "valid_unified_mlx.jsonl").read_text(encoding="utf-8")
            dpo_blob = (out_dir / "dpo_unified.jsonl").read_text(encoding="utf-8")

            for needle in ("sk-proj-abc1234567890SECRET", "MIIEowIBAAK", "abcd+efgh/12345=="):
                self.assertNotIn(needle, sft_blob, f"SFT secret {needle!r} leaked into unified SFT")
            for needle in ("MIIEowIBAAKCAQEArejectedSecret", "sk-proj-promptLeak1234567890", "sk-proj-chosenLeak1234567890", "swpq1qrejected1234567890", "swpq1qprompt1234567890"):
                self.assertNotIn(needle, dpo_blob, f"DPO secret {needle!r} leaked into unified DPO")

    def test_curate_rejects_invented_tool_in_tier2_sft_and_enforces_gate8_after_post_tool_cap(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_t2"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)
            v7_dir = root / "v7_device_loop"
            v7b.build_device_loop_dataset(v7_dir, repo_root=root, formal_dir=formal_dst, scale=1, seed=19)
            mob = root / "benchmarks" / "mobile" / "t2_probe_sft_v1"
            _write_jsonl(mob / "tier2_adv.jsonl", [
                {
                    "id": "tier2_invented_tool",
                    "user_text": "Tier2 completion calling invented FG tool",
                    "prompt": _mlx_prompt("Tier2 completion calling invented FG tool"),
                    "completion": "<start_function_call>call:totally_invented_tier2_tool{x:1}<end_function_call><end_of_turn>\n",
                },
            ])
            out_dir = Path(td) / "v7_unified"
            curator.curate_unified_dataset(out_dir, repo_root=root, v7_dir=v7_dir, require_local_data=False, seed=19)
            sft_blob = (out_dir / "train_unified_mlx.jsonl").read_text(encoding="utf-8") + (out_dir / "valid_unified_mlx.jsonl").read_text(encoding="utf-8")
            self.assertNotIn("totally_invented_tier2_tool", sft_blob)

        # Gate 8 post-tool-cap balance invariant: anchor_ratio >= 0.60 AND max_tool_share <= 0.18
        import random
        from collections import Counter
        rows = (
            [{"is_anchor": True, "_tool_bucket": "tool_a"} for _ in range(18)]
            + [{"is_anchor": True, "_tool_bucket": f"other_{j % 8}"} for j in range(32)]
            + [{"is_anchor": False, "_tool_bucket": f"synth_{k % 10}"} for k in range(50)]
        )
        balanced, _ = curator._balance_unified_sft(rows, random.Random(42), min_anchor_ratio=0.60, max_per_tool_share=0.18)
        counts = Counter(r["_tool_bucket"] for r in balanced)
        self.assertGreaterEqual(sum(1 for r in balanced if r["is_anchor"]) / len(balanced), 0.60)
        self.assertLessEqual(max(counts.values()) / len(balanced), 0.18)

    def test_build_v7_dataset_blocks_fuzzy_085_sealed_benchmark_near_dup(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td) / "ws_fz"
            formal_dst = root / "formal"
            formal_dst.mkdir(parents=True, exist_ok=True)
            for jp in (REPO_ROOT / "formal").glob("*.json"):
                shutil.copy2(jp, formal_dst / jp.name)
            v7_1 = root / "v7_1"
            v7b.build_device_loop_dataset(v7_1, repo_root=root, formal_dir=formal_dst, scale=1, seed=20261219)
            sample_row = json.loads((v7_1 / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()[0])
            orig_u = sample_row["user_text"]
            near_dup = " ".join(orig_u.split()[:-1] + ["NEAR_DUP_PROBE"])
            _write_jsonl(root / "scripts" / "benchmarks" / "near_dup_bench.jsonl", [{"id": "nd1", "user_text": near_dup}])

            v7_2 = root / "v7_2"
            v7b.build_device_loop_dataset(v7_2, repo_root=root, formal_dir=formal_dst, scale=1, seed=20261219)
            v7_2_texts = {
                json.loads(ln)["user_text"]
                for fn in ("train_mlx.jsonl", "valid_mlx.jsonl")
                for ln in (v7_2 / fn).read_text(encoding="utf-8").splitlines()
                if ln.strip()
            }
            self.assertNotIn(orig_u, v7_2_texts)


if __name__ == "__main__":
    unittest.main()
