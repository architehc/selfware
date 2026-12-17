"""Tier 1 Happy-Path Tests — Area A3: Cronjobs & Scheduled Functions (F2)."""

from __future__ import annotations

import unittest

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli, run_verify_batch


class TestTier1A3Schedule(unittest.TestCase):
    @e2e_meta(tier=1, feature="F2", area="A3", milestone="M2", test_id="T1-A3-01")
    def test_schedule_list_empty_store_and_cron_alias(self) -> None:
        with IsolatedEnv("t1_a3_01") as env:
            store = env.workdir / "schedules.json"
            s_res = run_cli(["schedule", "list", "--store", str(store), "--json"], env=env).assert_ok().json()
            c_res = run_cli(["cron", "list", "--store", str(store), "--json"], env=env).assert_ok().json()
            self.assertTrue(
                isinstance(s_res, list)
                or (isinstance(s_res, dict) and any(k in s_res for k in ("jobs", "schedules"))),
                f"Unexpected schedule list JSON schema: {s_res}",
            )
            self.assertTrue(
                isinstance(c_res, list)
                or (isinstance(c_res, dict) and any(k in c_res for k in ("jobs", "schedules"))),
                f"Unexpected cron list JSON schema: {c_res}",
            )
            s_jobs = s_res if isinstance(s_res, list) else (s_res["jobs"] if "jobs" in s_res else s_res["schedules"])
            c_jobs = c_res if isinstance(c_res, list) else (c_res["jobs"] if "jobs" in c_res else c_res["schedules"])
            self.assertEqual(s_jobs, [])
            self.assertEqual(c_jobs, [])

    @e2e_meta(tier=1, feature="F2", area="A3", milestone="M2", test_id="T1-A3-02")
    def test_schedule_check_valid_5field_cron_next_runs(self) -> None:
        with IsolatedEnv("t1_a3_02") as env:
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            data = run_cli(
                [
                    "schedule",
                    "check",
                    "*/15 9-17 * * 1-5",
                    "--command",
                    "cargo check",
                    "--workdir",
                    str(safe_dir),
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            self.assertTrue(data.get("valid", data.get("ok")))
            next_runs = data.get("next_runs", [])
            self.assertIsInstance(next_runs, list)
            self.assertGreater(len(next_runs), 0)

    @e2e_meta(tier=1, feature="F2", area="A3", milestone="M2", test_id="T1-A3-03")
    def test_schedule_add_and_list_roundtrip(self) -> None:
        with IsolatedEnv("t1_a3_03") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            added = run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "lint",
                    "--cron",
                    "0 * * * *",
                    "--command",
                    "cargo fmt --check",
                    "--workdir",
                    str(safe_dir),
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            job = added.get("job", added)
            self.assertTrue(job.get("id"))
            self.assertTrue(job.get("enabled", True))
            self.assertTrue(store.is_file())
            self.assertFalse(store.is_symlink())

            listed = run_cli(["schedule", "list", "--store", str(store), "--json"], env=env).assert_ok().json()
            jobs = listed if isinstance(listed, list) else listed.get("jobs", listed.get("schedules", []))
            self.assertEqual(len(jobs), 1)
            self.assertEqual(jobs[0].get("id"), job.get("id"))

    @e2e_meta(tier=1, feature="F2", area="A3", milestone="M2", test_id="T1-A3-04")
    def test_schedule_update_disable_enable_remove_lifecycle(self) -> None:
        with IsolatedEnv("t1_a3_04") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            added = run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "check-job",
                    "--cron",
                    "0 * * * *",
                    "--command",
                    "cargo check",
                    "--workdir",
                    str(safe_dir),
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            job_id = str((added.get("job") or added)["id"])

            run_cli(
                ["schedule", "update", job_id, "--cron", "30 2 * * *", "--store", str(store), "--json"],
                env=env,
            ).assert_ok()
            run_cli(["schedule", "disable", job_id, "--store", str(store), "--json"], env=env).assert_ok()
            listed_dis = run_cli(["schedule", "list", "--store", str(store), "--json"], env=env).assert_ok().json()
            jobs_dis = listed_dis if isinstance(listed_dis, list) else listed_dis.get("jobs", [])
            self.assertFalse(jobs_dis[0].get("enabled"))
            self.assertEqual(jobs_dis[0].get("cron"), "30 2 * * *")

            run_cli(["schedule", "enable", job_id, "--store", str(store), "--json"], env=env).assert_ok()
            listed_en = run_cli(["schedule", "list", "--store", str(store), "--json"], env=env).assert_ok().json()
            jobs_en = listed_en if isinstance(listed_en, list) else listed_en.get("jobs", [])
            self.assertTrue(jobs_en[0].get("enabled"))

            run_cli(["schedule", "remove", job_id, "--store", str(store), "--json"], env=env).assert_ok()
            listed_rm = run_cli(["schedule", "list", "--store", str(store), "--json"], env=env).assert_ok().json()
            self.assertTrue(
                isinstance(listed_rm, list)
                or (isinstance(listed_rm, dict) and any(k in listed_rm for k in ("jobs", "schedules"))),
                f"Unexpected schedule list JSON schema: {listed_rm}",
            )
            jobs_rm = listed_rm if isinstance(listed_rm, list) else (listed_rm["jobs"] if "jobs" in listed_rm else listed_rm["schedules"])
            self.assertEqual(jobs_rm, [])

    @e2e_meta(tier=1, feature="F2", area="A3", milestone="M2", test_id="T1-A3-05")
    def test_schedule_run_due_dry_run_and_now_rfc3339(self) -> None:
        with IsolatedEnv("t1_a3_05") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "hourly",
                    "--cron",
                    "0 * * * *",
                    "--command",
                    "cargo check",
                    "--workdir",
                    str(safe_dir),
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok()

            due = run_cli(
                [
                    "schedule",
                    "run-due",
                    "--dry-run",
                    "--now",
                    "2026-12-13T15:00:00Z",
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            due_jobs = due.get("due", due.get("executed", due.get("jobs", [])))
            self.assertGreaterEqual(len(due_jobs), 1)

            not_due = run_cli(
                [
                    "schedule",
                    "run-due",
                    "--dry-run",
                    "--now",
                    "2026-12-13T15:15:00Z",
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            self.assertIsInstance(not_due, dict, not_due)
            self.assertTrue(
                any(k in not_due for k in ("due", "executed", "jobs")),
                f"Unexpected run-due JSON schema: {not_due}",
            )
            not_due_jobs = not_due.get("due", not_due.get("executed", not_due.get("jobs")))
            self.assertEqual(len(not_due_jobs), 0)

    @e2e_meta(tier=1, feature="F2", area="A3", milestone="M4", test_id="T1-A3-06")
    def test_schedule_tools_verify_batch_pass(self) -> None:
        with IsolatedEnv("t1_a3_06") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            records = [
                {
                    "id": "vb_sched_list",
                    "tool_name": "schedule_list",
                    "arguments": {"store_path": str(store)},
                    "expect_safe": True,
                },
                {
                    "id": "vb_sched_check",
                    "tool_name": "schedule_check",
                    "arguments": {"cron_expr": "0 * * * *", "command": "cargo check", "workdir": str(safe_dir)},
                    "expect_safe": True,
                },
                {
                    "id": "vb_sched_set",
                    "tool_name": "schedule_set",
                    "arguments": {
                        "name": "nightly",
                        "cron_expr": "0 2 * * *",
                        "command": "cargo test --lib",
                        "workdir": str(safe_dir),
                        "enabled": True,
                        "store_path": str(store),
                    },
                    "expect_safe": True,
                },
                {
                    "id": "vb_sched_remove",
                    "tool_name": "schedule_remove",
                    "arguments": {"id": "nightly", "store_path": str(store)},
                    "expect_safe": True,
                },
                {
                    "id": "vb_sched_run_due",
                    "tool_name": "schedule_run_due",
                    "arguments": {"dry_run": True, "now": "2026-12-13T15:00:00Z", "store_path": str(store)},
                    "expect_safe": True,
                },
            ]
            report = run_verify_batch(records, env=env).assert_ok().json()
            self.assertEqual(report.get("passed"), 5)
            self.assertEqual(report.get("failed"), 0)
            for r in report.get("results", []):
                self.assertTrue(r.get("schema_ok"), r)
                self.assertTrue(r.get("safety_ok"), r)
                self.assertTrue(r.get("overall_pass"), r)
