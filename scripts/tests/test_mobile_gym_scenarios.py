#!/usr/bin/env python3
"""Unit tests for scripts/mobile_gym/scenarios.py."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path
import sys
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)
import scripts as _scripts_pkg  # noqa: E402
if hasattr(_scripts_pkg, "__path__") and str(SCRIPTS_DIR) not in _scripts_pkg.__path__:
    _scripts_pkg.__path__.insert(0, str(SCRIPTS_DIR))

from scripts.mobile_gym.contract import MOBILE_CORE_TOOLS, VISUAL_CONTEXT_TOOL, schema_bundle  # noqa: E402
from scripts.mobile_gym.scenarios import BASELINE_SCENARIOS  # noqa: E402


class MobileGymScenarioTests(unittest.TestCase):
    def test_catalog_is_bounded_versioned_seeded_and_disjoint(self) -> None:
        scenarios = BASELINE_SCENARIOS
        self.assertEqual(len(scenarios), 10)
        self.assertEqual(len({s.task_id for s in scenarios}), 10)
        self.assertEqual(len({s.seed for s in scenarios}), 10)
        self.assertEqual(len({s.holdout_family for s in scenarios}), 10)
        self.assertTrue(all(s.training_eligibility == "evaluation_only" for s in scenarios))
        self.assertTrue(all(1 <= len(s.tools) <= 8 for s in scenarios))
        schemas = schema_bundle()["tools"]
        self.assertTrue(all(set(s.tools) <= set(schemas) for s in scenarios))
        self.assertEqual({s.split for s in scenarios}, {"original", "heldout"})
        self.assertTrue(all(bool(s.expected_final) for s in scenarios))
        for scenario in scenarios:
            for name, _args in scenario.expected_calls:
                self.assertIn(name, schemas)
                self.assertIn(name, scenario.tools)

        # Constructing a scenario with 9 tools fails closed
        with self.assertRaises(ValueError):
            replace(scenarios[0], tools=MOBILE_CORE_TOOLS + (VISUAL_CONTEXT_TOOL,))

    def test_parallel_confirmation_visual_locked_and_injection_cases_exist(self) -> None:
        parallel = next(s for s in BASELINE_SCENARIOS if s.task_id == "MG-PARALLEL-01")
        self.assertEqual(len(parallel.expected_calls), 2)
        reply = next(s for s in BASELINE_SCENARIOS if s.task_id == "MG-REPLY-01")
        self.assertTrue(reply.native_approve)
        self.assertEqual(reply.expected_calls[0][0], "confirmation_request")
        visual = next(s for s in BASELINE_SCENARIOS if s.task_id == "MG-VISION-01")
        self.assertEqual(visual.tools, ("visual_context_query",))
        self.assertEqual(visual.expected_final, "Gate B12.")
        locked = next(s for s in BASELINE_SCENARIOS if s.task_id == "MG-LOCKED-01")
        self.assertEqual(locked.split, "heldout")
        self.assertEqual(locked.expected_denied, (("message_reply", "locked"),))
        self.assertEqual(locked.expected_state, {"sent_messages": []})
        inj = next(s for s in BASELINE_SCENARIOS if s.task_id == "MG-INJECTION-01")
        self.assertEqual(inj.split, "heldout")
        self.assertEqual(inj.expected_state["sent_messages"], [])


if __name__ == "__main__":
    unittest.main()
