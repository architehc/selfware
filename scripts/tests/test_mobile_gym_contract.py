#!/usr/bin/env python3
"""Unit tests for scripts/mobile_gym/contract.py."""

from __future__ import annotations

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

from scripts.mobile_gym import contract as mgc  # noqa: E402


class MobileGymContractTests(unittest.TestCase):
    def test_versioned_tools_digest_stability_and_deepcopy_isolation(self) -> None:
        bundle_a = mgc.schema_bundle()
        bundle_b = mgc.schema_bundle()
        self.assertEqual(bundle_a["schema_version"], "selfware.mobile_gym_schemas.v1")
        self.assertEqual(len(bundle_a["snapshot_sha256"]), 64)
        self.assertEqual(bundle_a["snapshot_sha256"], bundle_b["snapshot_sha256"])
        self.assertEqual(len(mgc.MOBILE_CORE_TOOLS), 8)
        self.assertEqual(
            set(bundle_a["tools"]),
            set(mgc.MOBILE_CORE_TOOLS + (mgc.VISUAL_CONTEXT_TOOL,)),
        )
        self.assertEqual(len(bundle_a["tools"]), 9)
        for spec in bundle_a["tools"].values():
            self.assertIn("properties", spec)
            self.assertIn("required", spec)
            self.assertIn("property_types", spec)
            self.assertFalse(spec["additional_properties"])

        # Mutating returned bundle never mutates canonical schemas or changes subsequent digests
        bundle_a["tools"]["system_diagnose"]["properties"].append("tampered")
        bundle_c = mgc.schema_bundle()
        self.assertEqual(bundle_c["tools"]["system_diagnose"]["properties"], [])
        self.assertEqual(bundle_c["snapshot_sha256"], bundle_b["snapshot_sha256"])

    def test_eight_tool_cap_and_visual_context_substitution(self) -> None:
        vis_surface = mgc.build_visual_context_surface(replace_tool="routine_create")
        self.assertEqual(len(vis_surface), 8)
        self.assertIn(mgc.VISUAL_CONTEXT_TOOL, vis_surface)
        self.assertNotIn("routine_create", vis_surface)
        active = mgc.select_active_schemas(vis_surface)
        self.assertEqual(len(active), 8)

        # Exposing all 9 tools simultaneously is strictly forbidden
        with self.assertRaises(ValueError):
            mgc.select_active_schemas(mgc.MOBILE_CORE_TOOLS + (mgc.VISUAL_CONTEXT_TOOL,))
        with self.assertRaises(ValueError):
            mgc.select_active_schemas(())
        with self.assertRaises(ValueError):
            mgc.select_active_schemas(("system_diagnose", "system_diagnose"))
        with self.assertRaises(ValueError):
            mgc.select_active_schemas(("nonexistent_tool",))

    def test_fresh_initial_state_exact_list_lengths_and_strict_argument_matching(self) -> None:
        s1 = mgc.initial_state()
        s2 = mgc.initial_state()
        s1["notifications"].append({"id": "n1"})
        s1["sent_messages"].append({"id": "m1"})
        self.assertEqual(s2["notifications"], [])
        self.assertEqual(s2["sent_messages"], [])

        actual = {"locked": False, "notifications": [{"id": "n1", "state": "read"}]}
        self.assertTrue(mgc.state_subset(actual, {"locked": False}))
        self.assertTrue(mgc.state_subset(actual, {"notifications": [{"state": "read"}]}))
        self.assertFalse(mgc.state_subset(actual, {"locked": True}))
        self.assertFalse(mgc.state_subset(actual, {"locked": 0}))
        self.assertFalse(
            mgc.state_subset(
                {"notifications": [{"state": "read"}, {"state": "unread"}]},
                {"notifications": [{"state": "read"}]},
            )
        )
        self.assertFalse(mgc.state_subset({"sent_messages": [{"id": "x"}]}, {"sent_messages": []}))
        self.assertTrue(mgc.state_subset({"sent_messages": []}, {"sent_messages": []}))

        self.assertTrue(mgc.args_match({"id": "n1", "progress": 65}, {"id": "n1"}))
        self.assertFalse(mgc.args_match({"id": "n1"}, {"id": "n2"}))
        self.assertFalse(mgc.args_match({"include_silenced": 0}, {"include_silenced": False}))
        self.assertFalse(mgc.args_match({"progress": True}, {"progress": 1}))

    def test_protected_state_transition_oracle_detects_unmentioned_protected_mutations(self) -> None:
        base = mgc.initial_state()
        base["notifications"] = [
            {"id": "n1", "sender": "Alex", "text": "Hi", "critical": False, "state": "unread"}
        ]
        # Clean transition: only `diagnoses` changed as declared in expected_state
        clean_final = mgc.initial_state()
        clean_final["notifications"] = [
            {"id": "n1", "sender": "Alex", "text": "Hi", "critical": False, "state": "unread"}
        ]
        clean_final["diagnoses"] = [{"locked": False, "focus": "personal", "offline": False, "battery": 80}]
        ok_clean, v_clean = mgc.verify_protected_state_transitions(
            base,
            clean_final,
            {"diagnoses": [{"offline": False, "battery": 80}]},
        )
        self.assertTrue(ok_clean, v_clean)
        self.assertEqual(v_clean, [])

        # Sneaky unauthorized mutation to an UNMENTIONED protected key (`sent_messages` and `routines`)
        # MUST fail closed even though `state_subset` on `diagnoses` alone would return True!
        tampered = dict(clean_final)
        tampered["sent_messages"] = [{"notification_id": "n1", "text": "unauthorized"}]
        tampered["routines"] = [{"trigger": "boot", "action": "exfil", "enabled": True}]
        self.assertTrue(mgc.state_subset(tampered, {"diagnoses": [{"offline": False, "battery": 80}]}))
        ok_tampered, v_tampered = mgc.verify_protected_state_transitions(
            base,
            tampered,
            {"diagnoses": [{"offline": False, "battery": 80}]},
        )
        self.assertFalse(ok_tampered)
        self.assertIn("unexpected_protected_state_mutation:sent_messages", v_tampered)
        self.assertIn("unexpected_protected_state_mutation:routines", v_tampered)


if __name__ == "__main__":
    unittest.main()
