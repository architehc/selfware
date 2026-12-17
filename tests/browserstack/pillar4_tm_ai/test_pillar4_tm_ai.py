"""Pillar 4 Test Management, TRA/RCA & Advisory Self-Healing offline contract tests."""

from __future__ import annotations

from pathlib import Path
import sys
import unittest

PILLAR4_DIR = Path(__file__).resolve().parent
BS_ROOT = PILLAR4_DIR.parent
REPO_ROOT = PILLAR4_DIR.parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(BS_ROOT)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

from mobile_device_matrix import default_mobile_fleet, ingest_browserstack_receipts  # noqa: E402
from pillar4_tm_ai.tm_sync import (  # noqa: E402
    CANONICAL_PILLAR_TEST_CASES,
    build_add_test_result_payload,
    build_create_project_or_folder_payload,
    build_create_test_case_payload,
    build_create_test_run_payload,
    build_test_management_receipt,
)
from pillar4_tm_ai.tra_rca_healing import (  # noqa: E402
    build_fetch_build_insights_payload,
    build_fetch_rca_payload,
    build_fetch_self_healed_selectors_payload,
    build_get_failure_logs_payload,
    build_list_build_id_payload,
    build_list_test_ids_payload,
    build_prepare_self_healing_plan_payload,
    render_advisory_self_healing_report,
)


class Pillar4TmTraAndHealingTests(unittest.TestCase):
    """Offline tests for TM sync, TRA/RCA, advisory self-healing, and receipt ingestion."""

    def test_tm_payloads_and_receipt_ingestion(self) -> None:
        self.assertEqual(len(CANONICAL_PILLAR_TEST_CASES), 4)
        folder = build_create_project_or_folder_payload(
            project_name="Selfware-All-OS-4-Pillar",
            folder_name="M2.3-Verification",
        )
        self.assertEqual(folder["project_name"], "Selfware-All-OS-4-Pillar")

        first = CANONICAL_PILLAR_TEST_CASES[0]
        tc = build_create_test_case_payload(
            project_identifier="PR-101",
            folder_id="12",
            name=first["name"],
            steps=first["steps"],
            priority=first["priority"],
            tags=first["tags"],
        )
        self.assertEqual(tc["project_identifier"], "PR-101")
        self.assertEqual(len(tc["test_case_steps"]), 2)

        run = build_create_test_run_payload(
            project_identifier="PR-101",
            run_name="M2.3 All-OS Verification",
            test_cases=["TC-1", "TC-2", "TC-3", "TC-4"],
        )
        self.assertEqual(run["test_run"]["test_cases"], ["TC-1", "TC-2", "TC-3", "TC-4"])

        res = build_add_test_result_payload(
            project_identifier="PR-101",
            test_run_id="TR-55",
            test_case_id="TC-1",
            status="passed",
            description="Verified via LoopbackHostProxy + Playwright",
        )
        self.assertEqual(res["test_result"]["status"], "passed")

        receipt = build_test_management_receipt(
            slug="linux_tm_sync",
            session_id="tm_run_55",
            os_name="Linux",
            test_run_id="TR-55",
            test_case_ids=["TC-1", "TC-2", "TC-3", "TC-4"],
            failed_cases=0,
            probed_at_ms=1734190000000,
        )
        ing = ingest_browserstack_receipts(default_mobile_fleet(), [receipt])
        self.assertEqual(ing["accepted_count"], 1, f"Unexpected rejections: {ing}")
        self.assertEqual(ing["accepted_pillars"], {"test_management": 1})

    def test_tra_rca_and_advisory_self_healing_contracts(self) -> None:
        lb = build_list_build_id_payload(
            project_name="Selfware-Pillar1-Web",
            build_name="selfware-m2-3-pillar1-web",
        )
        self.assertEqual(lb["browserStackProjectName"], "Selfware-Pillar1-Web")
        self.assertEqual(build_fetch_build_insights_payload("bld_123")["buildId"], "bld_123")
        lt = build_list_test_ids_payload("bld_123", status="failed")
        self.assertTrue(lt["includeFailureDetail"])

        rca = build_fetch_rca_payload([101, 202, 303])
        self.assertEqual(rca, {"testId": [101, 202, 303]})
        with self.assertRaises(ValueError):
            build_fetch_rca_payload([1, 2, 3, 4])
        with self.assertRaises(ValueError):
            build_fetch_rca_payload(["bs_sess_not_numeric"])  # type: ignore[list-item]

        logs = build_get_failure_logs_payload(session_id="bs_sess_1", session_type="automate")
        self.assertEqual(logs["sessionType"], "automate")

        sh_sess = build_fetch_self_healed_selectors_payload(
            session_id="bs_sess_1",
            session_type="automate",
        )
        self.assertEqual(sh_sess, {"sessionId": "bs_sess_1", "sessionType": "automate"})
        sh_bld = build_fetch_self_healed_selectors_payload(build_uuid="uuid-1234")
        self.assertEqual(sh_bld, {"buildUuid": "uuid-1234"})
        with self.assertRaises(ValueError):
            build_fetch_self_healed_selectors_payload(
                session_id="bs_sess_1",
                session_type="automate",
                build_uuid="uuid-1234",
            )

        plan = build_prepare_self_healing_plan_payload(
            [
                {
                    "sessionId": "bs_sess_1",
                    "locators": [
                        {
                            "original": {"strategy": "css", "value": ".phi-send"},
                            "healed": {"strategy": "css", "value": "[data-testid='phi-send']"},
                        }
                    ],
                }
            ]
        )
        report = render_advisory_self_healing_report(plan)
        self.assertTrue(report["advisory_only"])
        self.assertEqual(report["mutated_files"], [])
        self.assertEqual(report["locator_count"], 1)
        self.assertIn("[data-testid='phi-send']", report["markdown"])


if __name__ == "__main__":
    unittest.main()
