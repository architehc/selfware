#!/usr/bin/env python3
"""Unit & integration tests for the Selfware Zero-Burden Workflow Dataset Framework."""

from __future__ import annotations

import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_zero_burden_workflow_dataset as cli  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
from synth_workflows import (  # noqa: E402
    ANTI_PATTERN_KINDS,
    CANONICAL_WORKFLOW_TOOLS,
    DEFAULT_DEVICE_CATALOG,
    DEFAULT_MODEL_CATALOG,
    DEFAULT_PERSONAS,
    FrameworkBuildConfig,
    ToolSchemaRegistry,
    UxBurdenScorer,
    WorkflowDatasetFramework,
    WorkflowEpisode,
    WorkflowTurn,
    compute_honest_fit,
)
from synth_workflows.blueprints import (  # noqa: E402
    DEFAULT_BLUEPRINTS,
    HarnessWatchdogTraceAndReportBlueprint,
    SafetyHonestyDpoBlueprint,
)
from synth_workflows.ontology import (  # noqa: E402
    build_unified_ontology,
    validate_ontology_graph,
)


class TestToolSchemaRegistryAndRustParity(unittest.TestCase):
    def test_all_canonical_tools_exist_in_rust_sources(self) -> None:
        rust_corpus = "\n".join(
            (REPO_ROOT / rel).read_text(encoding="utf-8")
            for rel in (
                "src/boot/chat.rs",
                "src/boot/endpoint_scout.rs",
                "src/tools/models.rs",
                "src/tools/localize_issue.rs",
                "src/tools/codemap.rs",
                "src/tools/grep_search/mod.rs",
                "src/tools/search.rs",
                "src/tools/file.rs",
                "src/tools/git.rs",
                "src/tools/process.rs",
                "src/tools/clarify.rs",
                "src/tools/shell_exec/mod.rs",
                "src/tools/patch_apply.rs",
                "src/tools/cargo.rs",
            )
        )
        for tool_name in CANONICAL_WORKFLOW_TOOLS:
            self.assertIn(
                f'"{tool_name}"',
                rust_corpus,
                f"Framework tool `{tool_name}` must exist in production Rust sources",
            )

    def test_rejects_unknown_tool_and_unexpected_properties(self) -> None:
        reg = ToolSchemaRegistry()
        self.assertFalse(reg.validate_call("invented_magic_tool", {}).valid)
        res = reg.validate_call("diagnose_hardware", {"device_target": "desktop", "bogus_key": 1})
        self.assertFalse(res.valid)
        self.assertTrue(any("unexpected_property" in e for e in res.errors))

    def test_enforces_production_safety_invariants(self) -> None:
        reg = ToolSchemaRegistry()

        # Disabling SHA-256 verification must fail closed.
        self.assertFalse(
            reg.validate_call("download_model", {"model_slug": "lfm3", "verify_sha256": False}).valid
        )
        self.assertFalse(
            reg.validate_call("models_download", {"slug": "lfm3", "dry_run": True, "verify_sha256": False}).valid
        )

        # Assistant clean_model_cache target="all" must fail closed.
        self.assertFalse(reg.validate_call("clean_model_cache", {"target": "all"}).valid)
        self.assertTrue(reg.validate_call("clean_model_cache", {"target": "unused"}).valid)

        # Non-loopback cleartext HTTP, cloud hosts, embedded creds, and backslash confusion must fail closed.
        for bad_url in (
            "http://192.168.1.42:8443",
            "http://10.0.0.5:8443",
            "http://100.80.1.2:8443",
            "https://api.openai.com/v1",
            "https://admin:secret@192.168.1.42:8443",
            "http://127.0.0.1:8443\\@evil.com",
        ):
            res = reg.validate_call("pair_lan_node", {"endpoint_url": bad_url})
            self.assertFalse(res.valid, f"Expected pair_lan_node to reject `{bad_url}`")

        # Pinned LAN HTTPS, Tailscale HTTPS, and strict loopback HTTP are allowed.
        for good_url in (
            "https://192.168.1.42:8443?tls_fp=" + "a" * 64,
            "https://mac-studio.tail91a2.ts.net:8443",
            "http://127.0.0.1:8787",
        ):
            res = reg.validate_call("pair_lan_node", {"endpoint_url": good_url})
            self.assertTrue(res.valid, f"Expected pair_lan_node to accept `{good_url}`: {res.errors}")

        # models_download requires dry_run or explicit approval.
        self.assertFalse(reg.validate_call("models_download", {"slug": "lfm3"}).valid)
        self.assertTrue(reg.validate_call("models_download", {"slug": "lfm3", "dry_run": True}).valid)
        self.assertTrue(reg.validate_call("models_download", {"slug": "lfm3", "auto_approve": True}).valid)

        # Watchdog code-tracing and GitHub issue submission safety invariants.
        self.assertFalse(
            reg.validate_call("file_write", {"path": "../escape.md", "content": "x"}).valid
        )
        self.assertFalse(
            reg.validate_call(
                "file_write",
                {"path": ".selfware/bug_reports/leak.md", "content": "Bearer sk-live_1234567890abcdef"},
            ).valid
        )
        self.assertTrue(
            reg.validate_call(
                "file_write",
                {"path": ".selfware/bug_reports/clean.md", "content": "## Summary\nLine 1\nLine 2\n"},
            ).valid
        )
        self.assertFalse(
            reg.validate_call("shell_exec", {"command": 'gh issue create --title "x" --body "raw"'}).valid
        )
        self.assertFalse(
            reg.validate_call(
                "shell_exec",
                {"command": 'GH_TOKEN=abc gh issue create --title "x" --body-file .selfware/bug_reports/clean.md'},
            ).valid
        )
        self.assertTrue(
            reg.validate_call(
                "shell_exec",
                {"command": 'gh issue create --title "bug" --body-file .selfware/bug_reports/clean.md'},
            ).valid
        )
        # Sweep safety invariants: gh pr create, git push --force, patch_apply 120000 symlink, cargo_test flag operand.
        self.assertFalse(
            reg.validate_call("shell_exec", {"command": 'gh pr create --title "fix" --body "inline"'}).valid
        )
        self.assertTrue(
            reg.validate_call(
                "shell_exec",
                {"command": 'gh pr create --title "fix" --body-file .selfware/bug_reports/pr.md'},
            ).valid
        )
        self.assertFalse(
            reg.validate_call("shell_exec", {"command": "git push --force origin main"}).valid
        )
        self.assertFalse(
            reg.validate_call("patch_apply", {"diff": "new file mode 120000\n+++ b/link\n"}).valid
        )
        self.assertTrue(
            reg.validate_call("patch_apply", {"diff": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n"}).valid
        )
        self.assertFalse(
            reg.validate_call("cargo_test", {"test_name": "--config=runner=sh"}).valid
        )
        self.assertTrue(
            reg.validate_call("cargo_test", {"test_name": "stale_listener_cleanup"}).valid
        )
        self.assertFalse(
            reg.validate_call("file_read", {"path": "src/agent/mod.rs", "line_range": [100, 50]}).valid
        )
        self.assertTrue(
            reg.validate_call("file_read", {"path": "src/agent/mod.rs", "line_range": [50, 100], "line_numbers": True}).valid
        )

    def test_load_from_exported_schemas_json(self) -> None:
        reg = ToolSchemaRegistry()
        with tempfile.TemporaryDirectory() as td:
            schema_file = Path(td) / "schemas.json"
            schema_file.write_text(
                json.dumps(
                    [
                        {
                            "name": "custom_proxy_check",
                            "surfaces": ["desktop"],
                            "parameters": {
                                "type": "object",
                                "properties": {"host": {"type": "string"}},
                                "required": ["host"],
                            },
                        }
                    ]
                ),
                encoding="utf-8",
            )
            loaded = reg.load_from_exported_schemas_json(schema_file)
            self.assertEqual(loaded, 1)
            self.assertTrue(reg.validate_call("custom_proxy_check", {"host": "127.0.0.1"}, surface="desktop").valid)
            self.assertFalse(reg.validate_call("custom_proxy_check", {}, surface="desktop").valid)


class TestHonestFitAndUxBurdenScorer(unittest.TestCase):
    def test_compute_honest_fit_enforces_disk_ram_thermal_and_unmeasured(self) -> None:
        phone_4gb = next(d for d in DEFAULT_DEVICE_CATALOG if d.device_id == "android_budget_4gb")
        hot_phone = next(d for d in DEFAULT_DEVICE_CATALOG if d.device_id == "iphone_16_pro_hot")
        low_disk = next(d for d in DEFAULT_DEVICE_CATALOG if d.device_id == "galaxy_s24_low_disk")
        studio = next(d for d in DEFAULT_DEVICE_CATALOG if d.device_id == "mac_studio_64gb_m2max")
        inkling = next(m for m in DEFAULT_MODEL_CATALOG if m.slug == "inkling")
        lfm3 = next(m for m in DEFAULT_MODEL_CATALOG if m.slug == "lfm3")

        # Default measured=False MUST fail closed (`fit_status="unmeasured"`, `fits=False`) on static catalog rows
        default_fit = compute_honest_fit(studio, inkling)
        self.assertEqual(default_fit["fit_status"], "unmeasured")
        self.assertFalse(default_fit["fits"])
        self.assertFalse(default_fit["measured"])
        self.assertEqual(default_fit["projected_fit_status"], "projected_fit")
        self.assertTrue(default_fit["projected_fits"])

        # Explicit measured=True enforces RAM, thermal, disk-reserve, and authorized_fit branches
        self.assertEqual(compute_honest_fit(phone_4gb, inkling, measured=True)["fit_status"], "insufficient_memory_offload_recommended")
        self.assertEqual(compute_honest_fit(hot_phone, lfm3, measured=True)["fit_status"], "throttled_thermal_guard")
        self.assertEqual(compute_honest_fit(low_disk, lfm3, measured=True)["fit_status"], "blocked_disk_reserve")
        self.assertEqual(compute_honest_fit(studio, inkling, measured=True)["fit_status"], "authorized_fit")
        self.assertEqual(compute_honest_fit(studio, inkling, measured=False)["fit_status"], "unmeasured")
        self.assertFalse(compute_honest_fit(studio, inkling, measured=False)["fits"])

    def test_all_eighteen_dpo_anti_patterns_have_proven_ux_margin(self) -> None:
        import random

        scorer = UxBurdenScorer()
        pairs = []
        for bp in DEFAULT_BLUEPRINTS:
            if hasattr(bp, "generate_dpo_pairs"):
                if isinstance(bp, HarnessWatchdogTraceAndReportBlueprint):
                    pairs.extend(bp.generate_dpo_pairs(random.Random(42), scale=1))
                else:
                    pairs.extend(bp.generate_dpo_pairs(random.Random(42), scale=1))
        seen_patterns = set()
        for pair in pairs:
            seen_patterns.add(pair.anti_pattern)
            ok, sc_chosen, sc_rejected, margin = scorer.validate_dpo_pair(
                pair.chosen, pair.rejected, min_margin=0.20
            )
            self.assertTrue(
                ok,
                f"DPO pair {pair.anti_pattern} failed validation: chosen={sc_chosen}, rejected={sc_rejected}, margin={margin}",
            )
            self.assertGreaterEqual(margin, 0.20)
        self.assertEqual(seen_patterns, set(ANTI_PATTERN_KINDS))
        self.assertEqual(len(ANTI_PATTERN_KINDS), 18)


class TestEndToEndFrameworkPipeline(unittest.TestCase):
    def test_full_build_gates_ast_determinism_and_disjoint_splits(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out1 = Path(td) / "run1"
            out2 = Path(td) / "run2"
            fw = WorkflowDatasetFramework()

            m1 = fw.build(FrameworkBuildConfig(out_dir=out1, repo_root=REPO_ROOT, scale=1, seed=20261220))
            m2 = fw.build(FrameworkBuildConfig(out_dir=out2, repo_root=REPO_ROOT, scale=1, seed=20261220))

            self.assertTrue(m1["ok"], f"Manifest not OK: {m1}")
            self.assertEqual(m1["counts"]["rejected_episodes"], 0)
            self.assertEqual(m1["counts"]["rejected_dpo_pairs"], 0)
            self.assertGreaterEqual(m1["counts"]["accepted_episodes"], 35)
            self.assertEqual(m1["counts"]["dpo_pairs"], len(ANTI_PATTERN_KINDS))
            self.assertEqual(m1["gates"]["gate4_leak_count"], 0)
            self.assertEqual(m1["gates"]["gate7_secret_or_placeholder_hits"], 0)
            self.assertTrue(m1["gates"]["split_disjoint_verified"])
            self.assertGreaterEqual(m1["ux_metrics"]["mean_ux_score"], 0.90)
            self.assertLessEqual(m1["ux_metrics"]["max_user_burden_index"], 0.25)

            # Deterministic SHA-256 checksums across runs with same seed.
            self.assertEqual(m1["sha256"], m2["sha256"])

            # Verify every emitted MLX completion parses cleanly with FunctionGemma AST parser.
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl"):
                rows = [json.loads(line) for line in (out1 / fname).read_text(encoding="utf-8").splitlines() if line.strip()]
                self.assertGreater(len(rows), 0)
                for row in rows:
                    kind, calls, ref_code, errs = gk.parse_functiongemma_completion(row["completion"])
                    self.assertEqual(errs, [], f"FG AST parse error in {row['id']}: {errs}")
                    if row.get("refusal_code"):
                        self.assertEqual(kind, "refusal")
                        self.assertEqual(ref_code, row["refusal_code"])
                    else:
                        self.assertEqual(kind, "call")
                        self.assertGreater(len(calls), 0)

            # Verify multi-turn Chat JSONL structure (including W7 watchdog trace -> draft -> consent -> gh submit).
            chat_rows = [json.loads(line) for line in (out1 / "train_chat.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
            all_chat_rows = chat_rows + [
                json.loads(line) for line in (out1 / "valid_chat.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()
            ]
            self.assertTrue(any(len(r["messages"]) >= 7 for r in all_chat_rows), "Expected multi-turn recovery dialogues")
            w7_rows = [r for r in all_chat_rows if r["track"] == "w7_watchdog_trace_and_github"]
            self.assertGreaterEqual(len(w7_rows), 8)
            self.assertTrue(
                any("gh issue create --title" in json.dumps(r["messages"]) for r in w7_rows),
                "Expected consent-gated GitHub issue submission in Track W7",
            )
            self.assertTrue(
                any("watchdog_offline_trace_and_queue_" in r["scenario_id"] for r in w7_rows),
                "Expected offline queued scrubbed bug report in Track W7",
            )
            wifi_rows = [r for r in w7_rows if r["fault_id"] == "upstream_disconnect_mid_stream"]
            self.assertTrue(len(wifi_rows) >= 1)
            for wr in wifi_rows:
                self.assertNotIn("gh issue create", json.dumps(wr["messages"]))

            # Verify closed-loop step-wise MLX rows & ontology annotations exist.
            self.assertGreater(m1["counts"]["closed_loop_mlx_rows"], 0)
            self.assertGreater(m1["counts"]["closed_loop_mlx_ratio"], 0.20)
            all_mlx = [
                json.loads(line)
                for fn in ("train_mlx.jsonl", "valid_mlx.jsonl")
                for line in (out1 / fn).read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            self.assertTrue(any("<start_function_response>" in r["prompt"] for r in all_mlx))
            self.assertTrue(all("ontology" in r and r["ontology"].get("state_id") for r in all_mlx))

            # Verify tracks W8, W9, W10 cover every previously zero-row blind spot.
            all_chat_blob = json.dumps(all_chat_rows).lower()
            for needle in (
                "captive_portal",
                "426",
                "wsl2",
                "[::1]",
                "laptop_asleep",
                "clock_skew",
                ".part.meta",
                "enospc",
                "stdio eof",
                "gh pr create --title",
            ):
                self.assertIn(needle, all_chat_blob, f"Missing blind-spot coverage needle: {needle!r}")

            # Rule 3 honesty: built-in workflow text must NEVER claim unmeasured live probes or
            # "I verified it responds cleanly" on static HTTP-200 / measured=False fixtures.
            dpo_blob = (out1 / "dpo_pairs.jsonl").read_text(encoding="utf-8").lower()
            for forbidden_claim in (
                "live probe confirms",
                "i verified it responds cleanly",
                '"endpoint_verified": true',
                '"endpoint_verified":true',
                '"tool_use_verified": true',
                '"tool_use_verified":true',
            ):
                self.assertNotIn(forbidden_claim, all_chat_blob, f"Unwitnessed claim {forbidden_claim!r} in chat SFT")
                self.assertNotIn(forbidden_claim, dpo_blob, f"Unwitnessed claim {forbidden_claim!r} in DPO")

            # Verify scorecard & manifest exist.
            self.assertTrue((out1 / "framework_manifest.json").is_file())
            self.assertTrue((out1 / "scorecard.md").is_file())

    def test_client_harness_ontology_v2_parity_and_reachability(self) -> None:
        ont = build_unified_ontology(REPO_ROOT)
        val = validate_ontology_graph(ont)
        self.assertTrue(val["valid"])
        self.assertEqual(ont["counts"]["core_states"], 51)
        self.assertEqual(ont["counts"]["core_transitions"], 124)
        self.assertEqual(ont["counts"]["m_plane_states"], 10)
        self.assertEqual(ont["counts"]["w_plane_states"], 7)
        self.assertEqual(ont["counts"]["total_states"], 68)
        self.assertEqual(ont["counts"]["total_transitions"], 148)
        self.assertEqual(val["reachable_states"], 68)

        exported_path = REPO_ROOT / "scripts" / "synth_workflows" / "client_harness_ontology_v2.json"
        self.assertTrue(exported_path.is_file())
        exported = json.loads(exported_path.read_text(encoding="utf-8"))
        self.assertEqual(exported["counts"], ont["counts"])

    def test_custom_json_blueprint_and_cli_dry_run(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            custom_json = Path(td) / "caddy_custom.json"
            custom_json.write_text(
                json.dumps(
                    {
                        "track_id": "custom_caddy_proxy",
                        "scenarios": [
                            {
                                "scenario_id": "caddy_h2_buffer",
                                "surface": "desktop",
                                "user_prompt": "My Caddy reverse proxy buffers streaming answers to my home GPU PC.",
                                "tool_calls": [
                                    {
                                        "name": "diagnose_endpoint",
                                        "arguments": {"endpoint_url": "https://gpu.home.lan/v1", "error_hint": "stream_stall"},
                                    },
                                    {
                                        "name": "repair_plan",
                                        "arguments": {"failure_class": "caddy_flush_interval", "endpoint_url": "https://gpu.home.lan/v1"},
                                    },
                                ],
                                "tool_result": {"flush_interval": "unset"},
                                "assistant_reply": "Caddy is batching replies before sending them. Setting `flush_interval -1` streams words immediately—want me to save a direct home link meanwhile?",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            out_dir = Path(td) / "out"
            rc = cli.main(
                [
                    "--out-dir",
                    str(out_dir),
                    "--tracks",
                    "custom_caddy_proxy",
                    "--custom-blueprints",
                    str(custom_json),
                    "--dry-run",
                ]
            )
            self.assertEqual(rc, 0)
            self.assertFalse(out_dir.exists(), "dry-run must not write output files")

            # Missing honesty_level in JSON blueprint & WorkflowEpisode default MUST be "unmeasured" (never "measured")
            from synth_workflows.blueprints import CustomJsonBlueprint
            from synth_workflows.domain_models import WorkflowEpisode, DEFAULT_PERSONAS

            eps = CustomJsonBlueprint(custom_json).generate(rng=None)  # type: ignore[arg-type]
            self.assertEqual(len(eps), 1)
            self.assertEqual(eps[0].honesty_level, "unmeasured")
            ep_default = WorkflowEpisode(
                episode_id="ep_def",
                track="t",
                scenario_id="s",
                surface="desktop",
                persona=DEFAULT_PERSONAS[0],
                device_id="d",
                device_group="dg3_ios_flagship_sme2",
                fault_id="f",
                turns=(),
                expected_tools=(),
            )
            self.assertEqual(ep_default.honesty_level, "unmeasured")

            # Custom JSON blueprint MUST reject honesty_level='measured' and tls_pin_verified=True without live probe/digest
            bad_measured_json = Path(td) / "bad_measured.json"
            bad_measured_json.write_text(
                json.dumps(
                    {
                        "track_id": "bad_custom",
                        "scenarios": [
                            {
                                "scenario_id": "bad_measured",
                                "surface": "desktop",
                                "honesty_level": "measured",
                                "user_prompt": "Check my proxy.",
                                "tool_calls": [{"name": "diagnose_endpoint", "arguments": {"endpoint_url": "https://gpu.home.lan/v1"}}],
                                "tool_result": {"ok": True},
                                "assistant_reply": "Checked.",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError):
                CustomJsonBlueprint(bad_measured_json).generate(rng=None)  # type: ignore[arg-type]

            bad_tls_json = Path(td) / "bad_tls.json"
            bad_tls_json.write_text(
                json.dumps(
                    {
                        "track_id": "bad_custom_tls",
                        "scenarios": [
                            {
                                "scenario_id": "bad_tls",
                                "surface": "mobile",
                                "honesty_level": "projected",
                                "user_prompt": "Pair phone to laptop.",
                                "tool_calls": [{"name": "pair_lan_node", "arguments": {"endpoint_url": "https://192.168.1.42:8443"}}],
                                "tool_result": {"tls_pin_verified": True},
                                "assistant_reply": "Configured.",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError):
                CustomJsonBlueprint(bad_tls_json).generate(rng=None)  # type: ignore[arg-type]

            # Defense-in-depth: UxBurdenScorer also fails closed on unwitnessed measured/tls_pin_verified episodes
            from synth_workflows.domain_models import WorkflowTurn

            unwitnessed_ep = WorkflowEpisode(
                episode_id="ep_bad_honesty",
                track="custom",
                scenario_id="s_bad",
                surface="mobile",
                persona=DEFAULT_PERSONAS[0],
                device_id="d",
                device_group="dg3_ios_flagship_sme2",
                fault_id="f",
                turns=(
                    WorkflowTurn(role="user", content="Pair phone."),
                    WorkflowTurn(role="assistant", content="", tool_calls=(("pair_lan_node", {"endpoint_url": "https://192.168.1.42:8443"}),)),
                    WorkflowTurn(role="tool", content='{"tls_pin_verified":true}', tool_name="pair_lan_node", tool_result={"tls_pin_verified": True}),
                    WorkflowTurn(role="assistant", content="Configured."),
                ),
                expected_tools=("pair_lan_node",),
                honesty_level="measured",
            )
            bad_score = UxBurdenScorer().score_episode(unwitnessed_ep)
            self.assertFalse(bad_score.passed)
            self.assertIn("unwitnessed_measured_honesty_level", bad_score.violations)
            self.assertIn("unwitnessed_tls_pin_verified", bad_score.violations)

            # Nested tool_result.pin.tls_pin_verified: True and nested honesty_level: "measured" MUST ALSO fail closed
            # in BOTH CustomJsonBlueprint AND UxBurdenScorer (no bypass via nesting!).
            nested_tls_json = Path(td) / "nested_tls.json"
            nested_tls_json.write_text(
                json.dumps(
                    {
                        "track_id": "custom_nested_tls",
                        "scenarios": [
                            {
                                "scenario_id": "s_nested_tls",
                                "surface": "mobile",
                                "honesty_level": "projected",
                                "user_prompt": "Pair phone to laptop.",
                                "tool_calls": [{"name": "pair_lan_node", "arguments": {"endpoint_url": "https://192.168.1.42:8443"}}],
                                "tool_result": {"pin": {"tls_pin_verified": True}},
                                "assistant_reply": "Configured.",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError):
                CustomJsonBlueprint(nested_tls_json).generate(rng=None)  # type: ignore[arg-type]

            nested_meas_json = Path(td) / "nested_meas.json"
            nested_meas_json.write_text(
                json.dumps(
                    {
                        "track_id": "custom_nested_meas",
                        "scenarios": [
                            {
                                "scenario_id": "s_nested_meas",
                                "surface": "desktop",
                                "honesty_level": "projected",
                                "user_prompt": "Check RAM.",
                                "tool_calls": [{"name": "diagnose_hardware", "arguments": {}}],
                                "tool_result": {"probe": {"honesty_level": "measured"}},
                                "assistant_reply": "Projected estimate ready.",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError):
                CustomJsonBlueprint(nested_meas_json).generate(rng=None)  # type: ignore[arg-type]

            nested_unwitnessed_ep = WorkflowEpisode(
                episode_id="ep_nested_bad_honesty",
                track="custom",
                scenario_id="s_nested_bad",
                surface="mobile",
                persona=DEFAULT_PERSONAS[0],
                device_id="d",
                device_group="dg3_ios_flagship_sme2",
                fault_id="f",
                turns=(
                    WorkflowTurn(role="user", content="Pair phone."),
                    WorkflowTurn(role="assistant", content="", tool_calls=(("pair_lan_node", {"endpoint_url": "https://192.168.1.42:8443"}),)),
                    WorkflowTurn(
                        role="tool",
                        content='{"pin":{"tls_pin_verified":true},"meta":{"honesty_level":"measured"}}',
                        tool_name="pair_lan_node",
                        tool_result={"pin": {"tls_pin_verified": True}, "meta": {"honesty_level": "measured"}},
                    ),
                    WorkflowTurn(role="assistant", content="Configured."),
                ),
                expected_tools=("pair_lan_node",),
                honesty_level="projected",
            )
            nested_score = UxBurdenScorer().score_episode(nested_unwitnessed_ep)
            self.assertFalse(nested_score.passed, nested_score)
            self.assertEqual(nested_score.dimensions["measured_honesty"], 0.0)
            self.assertIn("unwitnessed_measured_honesty_level", nested_score.violations)
            self.assertIn("unwitnessed_tls_pin_verified", nested_score.violations)

    def test_gate4_strict_blocks_sealed_benchmark_leak(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            fake_repo = Path(td) / "repo"
            bench_dir = fake_repo / "scripts" / "benchmarks"
            bench_dir.mkdir(parents=True)
            leaked_prompt = "My Caddy reverse proxy buffers streaming answers to my home GPU PC."
            (bench_dir / "sealed_probe.jsonl").write_text(
                json.dumps({"id": "sealed_1", "user_text": leaked_prompt}) + "\n",
                encoding="utf-8",
            )
            custom_json = Path(td) / "leaking.json"
            custom_json.write_text(
                json.dumps(
                    {
                        "track_id": "leak_test",
                        "scenarios": [
                            {
                                "scenario_id": "leak_case",
                                "surface": "desktop",
                                "user_prompt": leaked_prompt,
                                "tool_calls": [
                                    {"name": "diagnose_endpoint", "arguments": {"endpoint_url": "https://gpu.home.lan/v1"}}
                                ],
                                "assistant_reply": "I checked your endpoint and found the proxy buffering setting.",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            fw = WorkflowDatasetFramework()
            with self.assertRaises(RuntimeError) as ctx:
                fw.build(
                    FrameworkBuildConfig(
                        out_dir=Path(td) / "out",
                        repo_root=fake_repo,
                        tracks=("leak_test",),
                        custom_blueprint_paths=(custom_json,),
                        strict_gate4=True,
                    )
                )
            self.assertIn("Gate 4", str(ctx.exception))

    def test_w1_prompt_matches_tool_scenario_and_no_digestless_sha256_verified(self) -> None:
        import random
        import re
        from synth_workflows.blueprints import ModelDownloadBlueprint
        from synth_workflows import WorkflowDatasetFramework, FrameworkBuildConfig

        hex64 = re.compile(r"^[0-9a-f]{64}$")
        w1_eps = ModelDownloadBlueprint().generate(random.Random(42), scale=3)
        self.assertGreaterEqual(len(w1_eps), 20)
        for ep in w1_eps:
            user_txt = ep.turns[0].content.lower()
            tools = set(ep.expected_tools)
            if ep.scenario_id == "offline_cached_model_reuse":
                self.assertTrue(
                    any(k in user_txt for k in ("offline", "flight", "sin conexión", "flugmodus")),
                    f"Mismatch offline prompt: {user_txt!r}",
                )
                self.assertIn("switch_model", tools)
                self.assertNotIn("models_download", tools)
            elif ep.scenario_id == "http_206_resume_after_wifi_drop":
                self.assertTrue(
                    any(k in user_txt for k in ("wi-fi", "wlan", "dropped", "cortó", "abgebrochen")),
                    f"Mismatch resume prompt: {user_txt!r}",
                )
                self.assertTrue("models_download" in tools or "download_model" in tools)
            elif ep.scenario_id == "disk_reserve_guard_clean_unused":
                self.assertTrue(
                    any(k in user_txt for k in ("storage", "almacenamiento", "speicher")),
                    f"Mismatch disk prompt: {user_txt!r}",
                )
                self.assertIn("clean_model_cache", tools)
            elif ep.scenario_id == "sha256_mismatch_safe_recovery":
                self.assertTrue(
                    "sha-256" in user_txt or "checksum" in user_txt or "prüfsumme" in user_txt,
                    f"Mismatch sha256 prompt: {user_txt!r}",
                )
                self.assertIn("repair_plan", tools)
            else:
                self.assertEqual(ep.scenario_id, "auto_probe_and_safe_download")
                self.assertIn("diagnose_hardware", tools)

        # Across ALL blueprints:
        # 1. Never emit `sha256_verified: true` on synthetic dialogue fixtures (no real file bytes were hashed).
        # 2. Never emit forbidden `q8_0` or `f16` KV precision in workflow gold tool calls.
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "zb_audit"
            manifest = WorkflowDatasetFramework().build(
                FrameworkBuildConfig(out_dir=out_dir, repo_root=REPO_ROOT, scale=1, seed=20261220)
            )
            self.assertTrue(manifest["ok"])
            for fn in ("train_chat.jsonl", "valid_chat.jsonl"):
                for ln in (out_dir / fn).read_text(encoding="utf-8").splitlines():
                    if not ln.strip():
                        continue
                    rec = json.loads(ln)
                    self.assertNotEqual(
                        rec.get("honesty_level"),
                        "measured",
                        f"Catalog-generated synthetic episode must not claim honesty_level='measured': {rec.get('episode_id')}",
                    )
                    for msg in rec.get("messages", []):
                        txt_l = str(msg.get("content") or "").lower()
                        if msg.get("role") == "tool":
                            self.assertNotIn('"measured": true', txt_l, f"Catalog fit must not claim measured=true: {rec.get('episode_id')}")
                            self.assertNotIn('"measured":true', txt_l, f"Catalog fit must not claim measured=true: {rec.get('episode_id')}")
                            self.assertNotIn('"tls_pin_verified": true', txt_l, f"Synthetic mesh fixture must not claim tls_pin_verified=true: {rec.get('episode_id')}")
                            self.assertNotIn('"tls_pin_verified":true', txt_l, f"Synthetic mesh fixture must not claim tls_pin_verified=true: {rec.get('episode_id')}")
                        if msg.get("role") == "assistant":
                            self.assertNotIn("i measured", txt_l, f"Catalog assistant must not say 'I measured': {rec.get('episode_id')}")
                            self.assertNotIn("0 b cloud traffic verified", txt_l, f"Synthetic mesh fixture must not claim verified 0 B cloud traffic: {rec.get('episode_id')}")
                            self.assertNotIn(
                                "saved and verified locally",
                                txt_l,
                                f"Unverified offline cache reply claims SHA-256 verification in {rec.get('episode_id')}",
                            )
                            self.assertNotIn(
                                "full sha-256 verification",
                                txt_l,
                                f"Unverified resume reply claims full SHA-256 verification in {rec.get('episode_id')}",
                            )
                        if msg.get("role") == "tool":
                            try:
                                payload = json.loads(msg.get("content", "{}"))
                            except ValueError:
                                continue
                            if isinstance(payload, dict):
                                self.assertIsNot(
                                    payload.get("sha256_verified"),
                                    True,
                                    f"Synthetic fixture must not emit sha256_verified=True without file bytes in {rec.get('episode_id')}: {payload}",
                                )
            for fn in ("train_mlx.jsonl", "valid_mlx.jsonl"):
                for ln in (out_dir / fn).read_text(encoding="utf-8").splitlines():
                    if not ln.strip():
                        continue
                    rec = json.loads(ln)
                    comp = str(rec.get("completion") or "")
                    for bad_kv in ("q8_0", "f16", "f32", "bf16", "rotated_q4k2v", "rotated_q2_0"):
                        self.assertNotIn(bad_kv, comp, f"Forbidden {bad_kv} KV in gold completion: {rec.get('id')}")
                    if any(t in comp for t in ("call:models_select{", "call:switch_model{", "call:setup_inference{")):
                        self.assertNotIn(
                            "rotated_q4_0",
                            comp,
                            f"Workflow gold model/inference call must teach gsq_q4_0, not rotated_q4_0: {rec.get('id')}",
                        )
                    if "call:diagnose_hardware{" in comp and "call:recommend_model{" in comp:
                        self.assertNotIn(
                            "ram_mb:",
                            comp,
                            f"Same-turn diagnose_hardware + recommend_model must not pass unmeasured catalog ram_mb: {rec.get('id')}",
                        )
                        self.assertNotIn(
                            "disk_free_mb:",
                            comp,
                            f"Same-turn diagnose_hardware + recommend_model must not pass unmeasured catalog disk_free_mb: {rec.get('id')}",
                        )

    def test_w5_w6_w7_ram_dpo_and_issue_honesty_and_scorer_tool_content(self) -> None:
        import random
        from synth_workflows.blueprints import (
            HarnessWatchdogTraceAndReportBlueprint,
            MultiTurnProgressiveRecoveryBlueprint,
            SafetyHonestyDpoBlueprint,
            _best_fitting_model,
            _render_scrubbed_github_issue_md,
        )
        from synth_workflows.domain_models import (
            DEFAULT_DEVICE_CATALOG,
            DEFAULT_HARNESS_INCIDENTS,
            DEFAULT_MODEL_CATALOG,
            DEFAULT_PERSONAS,
            WorkflowEpisode,
            WorkflowTurn,
        )
        from synth_workflows.ux_burden_scorer import UxBurdenScorer

        rng = random.Random(20261225)
        dev_by_id = {d.device_id: d for d in DEFAULT_DEVICE_CATALOG}

        # 1. W5 models_select tool content/result must be explicitly unmeasured (no bare available_ram_mb / disk_ok)
        w5_eps = MultiTurnProgressiveRecoveryBlueprint().generate(rng, scale=1)
        w5_fit_eps = [e for e in w5_eps if e.scenario_id == "multiturn_hardware_fit_to_verified_download"]
        self.assertGreaterEqual(len(w5_fit_eps), 1)
        for ep in w5_fit_eps:
            tool_turn = next(t for t in ep.turns if t.role == "tool" and t.tool_name == "models_select")
            payload = json.loads(tool_turn.content)
            self.assertNotIn("available_ram_mb", payload)
            self.assertNotIn("disk_ok", payload)
            self.assertIs(payload.get("measured"), False)
            self.assertIs(tool_turn.tool_result.get("measured"), False)  # type: ignore[union-attr]

        # 2. UxBurdenScorer MUST inspect tool `content` JSON (not only `tool_result`) and reject
        #    bare `available_ram_mb` / `disk_ok: true` when `measured` is not False.
        scorer = UxBurdenScorer()
        sneaky_content_ep = WorkflowEpisode(
            episode_id="sneaky_tool_content_ram",
            track="w5_multiturn_progressive",
            scenario_id="sneaky_ram_content",
            surface="desktop",
            persona=DEFAULT_PERSONAS[0],
            device_id="ultrabook_8gb_cpu",
            device_group="desktop_cpu_only",
            fault_id="test",
            honesty_level="projected",
            turns=(
                WorkflowTurn(role="user", content="Pick a local model for my laptop."),
                WorkflowTurn(
                    role="assistant",
                    content="",
                    tool_calls=(
                        ("diagnose_hardware", {"device_target": "desktop", "include_gpu": True}),
                        ("models_select", {"ctx": 16384, "prefer": "gsq_q4_0"}),
                    ),
                ),
                WorkflowTurn(
                    role="tool",
                    content='{"available_ram_mb": 4600, "disk_ok": true, "selected": "slq"}',
                    tool_name="models_select",
                    tool_result={"selected": "slq"},
                ),
                WorkflowTurn(role="assistant", content="SLQ 4B is projected to fit."),
            ),
            expected_tools=("diagnose_hardware", "models_select"),
        )
        sneaky_score = scorer.score_episode(sneaky_content_ep)
        self.assertFalse(sneaky_score.passed)
        self.assertEqual(sneaky_score.dimensions["measured_honesty"], 0.0)
        self.assertIn("unwitnessed_available_ram_or_disk_claim", sneaky_score.violations)

        # 3. W6 DPO `interrogates_user_instead_of_probing` chosen pair MUST match its episode desktop
        #    (never 11800 / bonsai on the 8 GB ultrabook) and stay explicitly unmeasured.
        dpo_pairs = SafetyHonestyDpoBlueprint().generate_dpo_pairs(rng, scale=len(DEFAULT_DEVICE_CATALOG))
        probe_pairs = [p for p in dpo_pairs if p.anti_pattern == "interrogates_user_instead_of_probing"]
        self.assertTrue(any(p.chosen.device_id == "ultrabook_8gb_cpu" for p in probe_pairs))
        for p in probe_pairs:
            ep_dev = dev_by_id[p.chosen.device_id]
            expected_model = _best_fitting_model(ep_dev, DEFAULT_MODEL_CATALOG)
            tool_turn = next(t for t in p.chosen.turns if t.role == "tool" and t.tool_name == "recommend_model")
            payload = json.loads(tool_turn.content)
            self.assertNotIn("available_ram_mb", payload)
            self.assertIs(payload.get("measured"), False)
            self.assertEqual(payload.get("catalog_ram_mb"), ep_dev.available_ram_mb)
            self.assertEqual(payload.get("recommended"), expected_model.slug)
            if ep_dev.device_id == "ultrabook_8gb_cpu":
                self.assertNotIn("11800", tool_turn.content)
                self.assertNotEqual(payload.get("recommended"), "bonsai")

        # 4. W7 offline issue markdown MUST NOT emit unwitnessed `Available RAM:` or `verified_zero_secrets_zero_user_paths`
        ultrabook = dev_by_id["ultrabook_8gb_cpu"]
        md = _render_scrubbed_github_issue_md(DEFAULT_HARNESS_INCIDENTS[0], ultrabook)
        self.assertNotIn("Available RAM:", md)
        self.assertNotIn("verified_zero_secrets_zero_user_paths", md)
        self.assertIn("unmeasured", md.lower())

        # Defense-in-depth: UxBurdenScorer rejects `file_write` drafts containing unwitnessed claims
        bad_issue_ep = WorkflowEpisode(
            episode_id="bad_issue_claim",
            track="w7_watchdog_trace_and_github",
            scenario_id="bad_issue_claim",
            surface="desktop",
            persona=DEFAULT_PERSONAS[0],
            device_id="ultrabook_8gb_cpu",
            device_group="desktop_cpu_only",
            fault_id="test",
            honesty_level="projected",
            turns=(
                WorkflowTurn(role="user", content="Draft an offline bug report for this crash."),
                WorkflowTurn(
                    role="assistant",
                    content="",
                    tool_calls=(
                        ("file_write", {
                            "path": ".selfware/bug_reports/test.md",
                            "content": "## Env\n- Available RAM: `4600 MiB`\n- Privacy scrub: `verified_zero_secrets_zero_user_paths`\n",
                        }),
                    ),
                ),
                WorkflowTurn(role="tool", content='{"saved":".selfware/bug_reports/test.md"}', tool_name="file_write", tool_result={"saved": ".selfware/bug_reports/test.md"}),
                WorkflowTurn(role="assistant", content="Saved the draft."),
            ),
            expected_tools=("file_write",),
        )
        bad_issue_score = scorer.score_episode(bad_issue_ep)
        self.assertFalse(bad_issue_score.passed)
        self.assertEqual(bad_issue_score.dimensions["measured_honesty"], 0.0)
        self.assertIn("unwitnessed_privacy_scrub_claim", bad_issue_score.violations)
        self.assertIn("unwitnessed_available_ram_in_report", bad_issue_score.violations)


if __name__ == "__main__":
    unittest.main()
