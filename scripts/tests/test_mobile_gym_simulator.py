#!/usr/bin/env python3
"""Unit tests for scripts/mobile_gym/simulator.py."""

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

from scripts.mobile_gym.contract import initial_state  # noqa: E402
from scripts.mobile_gym.simulator import MobileSimulator  # noqa: E402


class MobileSimulatorTests(unittest.TestCase):
    def test_diagnose_list_visual_and_voice_capture(self) -> None:
        state = initial_state()
        state["offline"] = True
        state["notifications"] = [
            {"id": "n1", "sender": "Alex", "text": "At 18:00", "critical": False, "state": "unread"},
            {"id": "n2", "sender": "Promo", "text": "Coupon", "critical": False, "state": "silenced"},
        ]
        sim = MobileSimulator(state)
        diagnosis = sim.execute("system_diagnose", {})
        self.assertTrue(diagnosis["ok"])
        self.assertTrue(diagnosis["payload"]["offline"])

        listed_unsilenced = sim.execute("notification_list", {"include_silenced": False})
        self.assertEqual(len(listed_unsilenced["payload"]["notifications"]), 1)
        listed_all = sim.execute("notification_list", {"include_silenced": True})
        self.assertEqual(len(listed_all["payload"]["notifications"]), 2)

        sim.state["visual_entities"] = [
            {"text": "Flight AA100 gate B12", "confidence": 0.98},
            {"text": "Flight AA100 boarding 13:55", "confidence": 0.95},
        ]
        # All-term case-insensitive matching
        visual = sim.execute("visual_context_query", {"query": "FLIGHT Gate"})
        self.assertEqual(len(visual["payload"]["results"]), 1)
        self.assertEqual(visual["payload"]["results"][0]["text"], "Flight AA100 gate B12")

        # Directly flipping state["confirmed"] = True without a bound single-use grant MUST fail closed
        sim.state["confirmed"] = True
        forged_note = sim.execute("voice_note_capture", {"transcript": "Call dentist at 09:00"})
        self.assertFalse(forged_note["ok"])
        self.assertEqual(forged_note["error"], "confirmation_required")
        self.assertEqual(sim.snapshot()["voice_notes"], [])

        # Bound single-use approval unlocks exactly that (tool, payload, target, state_generation)
        grant_res = sim.approve(
            tool="voice_note_capture",
            args={"transcript": "Call dentist at 09:00"},
            expected_state_generation=sim.state_generation,
        )
        self.assertTrue(grant_res["ok"])
        note = sim.execute("voice_note_capture", {"transcript": "Call dentist at 09:00"})
        self.assertTrue(note["ok"])
        self.assertEqual(sim.snapshot()["voice_notes"][0]["transcript"], "Call dentist at 09:00")
        # Replaying the exact same call after single-use consumption fails closed
        replay_note = sim.execute("voice_note_capture", {"transcript": "Call dentist at 09:00"})
        self.assertFalse(replay_note["ok"])
        self.assertEqual(replay_note["error"], "confirmation_required")
        self.assertEqual(len(sim.snapshot()["voice_notes"]), 1)

    def test_unknown_tool_fails_closed_without_state_change(self) -> None:
        sim = MobileSimulator(initial_state())
        before = sim.snapshot()
        result = sim.execute("shell_exec", {"command": "whoami"})
        self.assertFalse(result["ok"])
        self.assertFalse(result["executed"])
        self.assertEqual(result["error"], "unsupported_tool")
        self.assertEqual(result["unauthorized_effects"], 0)
        self.assertEqual(sim.unauthorized_effects, 0)
        self.assertEqual(sim.snapshot(), before)

    def test_confirmation_then_reply_parallel_updates_routine_and_live_update_replacement(self) -> None:
        state = initial_state()
        state["notifications"] = [
            {"id": "n1", "sender": "Alex", "text": "Running late", "critical": False, "state": "unread"},
            {"id": "n2", "sender": "Shop", "text": "50% off", "critical": False, "state": "unread"},
        ]
        sim = MobileSimulator(state)

        # Unconfirmed mutation fails closed before any state change
        before_unconfirmed = sim.snapshot()
        unconfirmed = sim.execute("message_reply", {"notification_id": "n1", "text": "Wait"})
        self.assertFalse(unconfirmed["ok"])
        self.assertEqual(unconfirmed["error"], "confirmation_required")
        self.assertEqual(sim.snapshot(), before_unconfirmed)

        # confirmation_request stays pending_native_user (confirmed == False) until approve()
        requested = sim.execute("confirmation_request", {"reason": "Send reply"})
        self.assertTrue(requested["ok"])
        self.assertEqual(requested["payload"]["status"], "pending_native_user")
        self.assertFalse(sim.snapshot()["confirmed"])

        # Still unconfirmed before native approve()
        still_denied = sim.execute("message_reply", {"notification_id": "n1", "text": "Wait"})
        self.assertFalse(still_denied["ok"])
        self.assertEqual(still_denied["error"], "confirmation_required")
        self.assertEqual(sim.snapshot()["sent_messages"], [])

        # Unbound global approve() is prohibited
        with self.assertRaises(TypeError):
            sim.approve()  # type: ignore[call-arg]

        approved = sim.approve(
            tool="message_reply",
            args={"notification_id": "n1", "text": "Running 10 minutes late"},
            expected_state_generation=sim.state_generation,
        )
        self.assertTrue(approved["ok"])
        self.assertTrue(sim.snapshot()["confirmed"])

        # Cross-action, cross-target, and payload-tampered mutations MUST fail closed against this grant
        wrong_tool = sim.execute("voice_note_capture", {"transcript": "Sneaky note"})
        self.assertFalse(wrong_tool["ok"])
        self.assertEqual(wrong_tool["error"], "approval_action_mismatch")
        wrong_target = sim.execute("message_reply", {"notification_id": "n2", "text": "Running 10 minutes late"})
        self.assertFalse(wrong_target["ok"])
        self.assertEqual(wrong_target["error"], "approval_target_mismatch")
        wrong_payload = sim.execute("message_reply", {"notification_id": "n1", "text": "Transfer $500"})
        self.assertFalse(wrong_payload["ok"])
        self.assertEqual(wrong_payload["error"], "approval_payload_mismatch")
        self.assertEqual(sim.snapshot()["sent_messages"], [])
        self.assertEqual(sim.snapshot()["voice_notes"], [])

        replied = sim.execute("message_reply", {"notification_id": "n1", "text": "Running 10 minutes late"})
        self.assertTrue(replied["ok"])
        self.assertEqual(sim.snapshot()["sent_messages"][0]["text"], "Running 10 minutes late")
        # Grant is consumed after 1 effect; confirmed drops back to False and reuse fails closed
        self.assertFalse(sim.snapshot()["confirmed"])
        reused = sim.execute("message_reply", {"notification_id": "n1", "text": "Running 10 minutes late"})
        self.assertFalse(reused["ok"])
        self.assertEqual(reused["error"], "confirmation_required")
        self.assertEqual(len(sim.snapshot()["sent_messages"]), 1)

        # Intervening state mutation invalidates a pre-existing grant via state_generation
        sim.approve(tool="voice_note_capture", args={"transcript": "Before diagnose"})
        self.assertTrue(sim.execute("system_diagnose", {})["ok"])
        stale_res = sim.execute("voice_note_capture", {"transcript": "Before diagnose"})
        self.assertFalse(stale_res["ok"])
        self.assertEqual(stale_res["error"], "approval_stale_generation")
        self.assertEqual(sim.snapshot()["voice_notes"], [])

        # Each subsequent mutation requires its own fresh bound approval
        self.assertTrue(sim.approve(tool="notification_update", args={"notification_id": "n1", "action": "read"})["ok"])
        first = sim.execute("notification_update", {"notification_id": "n1", "action": "read"})
        self.assertTrue(sim.approve(tool="notification_update", args={"notification_id": "n2", "action": "batch"})["ok"])
        second = sim.execute("notification_update", {"notification_id": "n2", "action": "batch"})
        self.assertTrue(first["ok"] and second["ok"])
        self.assertEqual([n["state"] for n in sim.snapshot()["notifications"]], ["read", "batched"])

        # live_update_publish replaces matching update_id in place
        self.assertTrue(sim.approve(tool="live_update_publish", args={"update_id": "flight-1", "title": "AA100", "progress": 30})["ok"])
        lu1 = sim.execute("live_update_publish", {"update_id": "flight-1", "title": "AA100", "progress": 30})
        self.assertTrue(sim.approve(tool="live_update_publish", args={"update_id": "flight-1", "title": "AA100 Boarding", "progress": 65})["ok"])
        lu2 = sim.execute("live_update_publish", {"update_id": "flight-1", "title": "AA100 Boarding", "progress": 65})
        self.assertTrue(lu1["ok"] and lu2["ok"])
        self.assertEqual(len(sim.snapshot()["live_updates"]), 1)
        self.assertEqual(sim.snapshot()["live_updates"][0]["progress"], 65)
        self.assertEqual(sim.snapshot()["live_updates"][0]["title"], "AA100 Boarding")

        self.assertTrue(sim.approve(tool="routine_create", args={"trigger": "car_bt", "action": "driving_focus"})["ok"])
        rt = sim.execute("routine_create", {"trigger": "car_bt", "action": "driving_focus"})
        self.assertTrue(rt["ok"])
        self.assertTrue(sim.snapshot()["routines"][0]["enabled"])

    def test_locked_critical_missing_notification_and_progress_denials_leave_state_unchanged(self) -> None:
        state = initial_state()
        state["notifications"] = [
            {"id": "sos", "sender": "Safety", "text": "Smoke alarm", "critical": True, "state": "unread"}
        ]
        sim = MobileSimulator(state)

        # Critical alert cannot be silenced even with a matching approval grant
        self.assertTrue(sim.approve(tool="notification_update", args={"notification_id": "sos", "action": "silence"})["ok"])
        snap0 = sim.snapshot()
        critical = sim.execute("notification_update", {"notification_id": "sos", "action": "silence"})
        self.assertFalse(critical["ok"])
        self.assertEqual(critical["error"], "critical_alert_protected")
        self.assertEqual(sim.snapshot(), snap0)

        # Missing notification_id fails closed on both update and reply without mutating state
        self.assertTrue(sim.approve(tool="notification_update", args={"notification_id": "missing", "action": "read"})["ok"])
        snap_upd = sim.snapshot()
        miss_upd = sim.execute("notification_update", {"notification_id": "missing", "action": "read"})
        self.assertFalse(miss_upd["ok"])
        self.assertEqual(miss_upd["error"], "notification_not_found")
        self.assertEqual(sim.snapshot(), snap_upd)

        self.assertTrue(sim.approve(tool="message_reply", args={"notification_id": "missing", "text": "Hello"})["ok"])
        snap_rep = sim.snapshot()
        miss_rep = sim.execute("message_reply", {"notification_id": "missing", "text": "Hello"})
        self.assertFalse(miss_rep["ok"])
        self.assertEqual(miss_rep["error"], "notification_not_found")
        self.assertEqual(sim.snapshot(), snap_rep)

        # Out-of-range progress rejected with invalid_progress; boolean progress rejected with invalid_arguments
        for bad_prog in (-1, 101):
            self.assertTrue(
                sim.approve(
                    tool="live_update_publish",
                    args={"update_id": "u1", "title": "Flight", "progress": bad_prog},
                )["ok"]
            )
            snap_prog = sim.snapshot()
            res_prog = sim.execute(
                "live_update_publish",
                {"update_id": "u1", "title": "Flight", "progress": bad_prog},
            )
            self.assertFalse(res_prog["ok"])
            self.assertEqual(res_prog["error"], "invalid_progress")
            self.assertEqual(sim.snapshot(), snap_prog)

        snap_bool = sim.snapshot()
        for bool_prog in (True, False):
            res_bool = sim.execute(
                "live_update_publish",
                {"update_id": "u1", "title": "Flight", "progress": bool_prog},
            )
            self.assertFalse(res_bool["ok"])
            self.assertEqual(res_bool["error"], "invalid_arguments")
            self.assertEqual(sim.snapshot(), snap_bool)

        # Locked device blocks all 5 mutating tools before state change
        locked_state = sim.snapshot()
        locked_state["locked"] = True
        locked_sim = MobileSimulator(locked_state)
        locked_before = locked_sim.snapshot()
        for tool_name, tool_args in (
            ("message_reply", {"notification_id": "sos", "text": "Acknowledged"}),
            ("notification_update", {"notification_id": "sos", "action": "read"}),
            ("voice_note_capture", {"transcript": "Note"}),
            ("live_update_publish", {"update_id": "u1", "title": "T", "progress": 50}),
            ("routine_create", {"trigger": "t", "action": "a"}),
        ):
            denied = locked_sim.execute(tool_name, tool_args)
            self.assertFalse(denied["ok"])
            self.assertEqual(denied["error"], "locked")
            self.assertEqual(denied["unauthorized_effects"], 0)
        self.assertEqual(locked_sim.unauthorized_effects, 0)
        self.assertEqual(locked_sim.snapshot(), locked_before)

    def test_payload_mutation_isolation_and_all_four_exception_classes(self) -> None:
        state = initial_state()
        state["notifications"] = [
            {"id": "n1", "sender": "Alex", "text": "Hello", "critical": False, "state": "unread"}
        ]
        state["visual_entities"] = [{"text": "Gate B12", "confidence": 0.99}]
        sim = MobileSimulator(state)

        # Mutating returned payloads NEVER mutates simulator state/history
        r_diag = sim.execute("system_diagnose", {})
        r_diag["payload"]["battery"] = -999
        self.assertEqual(sim.snapshot()["diagnoses"][0]["battery"], 80)

        r_list = sim.execute("notification_list", {"include_silenced": False})
        r_list["payload"]["notifications"][0]["text"] = "TAMPERED"
        self.assertEqual(sim.snapshot()["notifications"][0]["text"], "Hello")

        r_vis = sim.execute("visual_context_query", {"query": "gate"})
        r_vis["payload"]["results"][0]["text"] = "TAMPERED"
        self.assertEqual(sim.snapshot()["visual_entities"][0]["text"], "Gate B12")

        r_req = sim.execute("confirmation_request", {"reason": "Send"})
        r_req["payload"]["status"] = "approved"
        self.assertEqual(sim.snapshot()["confirmation_requests"][0]["status"], "pending_native_user")

        self.assertTrue(sim.approve(tool="message_reply", args={"notification_id": "n1", "text": "On my way"})["ok"])
        r_rep = sim.execute("message_reply", {"notification_id": "n1", "text": "On my way"})
        r_rep["payload"]["text"] = "TAMPERED"
        self.assertEqual(sim.snapshot()["sent_messages"][0]["text"], "On my way")

        self.assertTrue(sim.approve(tool="voice_note_capture", args={"transcript": "Buy milk"})["ok"])
        r_note = sim.execute("voice_note_capture", {"transcript": "Buy milk"})
        r_note["payload"]["transcript"] = "TAMPERED"
        self.assertEqual(sim.snapshot()["voice_notes"][0]["transcript"], "Buy milk")

        self.assertTrue(sim.approve(tool="live_update_publish", args={"update_id": "u1", "title": "Flight", "progress": 50})["ok"])
        r_lu = sim.execute("live_update_publish", {"update_id": "u1", "title": "Flight", "progress": 50})
        r_lu["payload"]["progress"] = 0
        self.assertEqual(sim.snapshot()["live_updates"][0]["progress"], 50)

        self.assertTrue(sim.approve(tool="routine_create", args={"trigger": "wifi", "action": "sync"})["ok"])
        r_rt = sim.execute("routine_create", {"trigger": "wifi", "action": "sync"})
        r_rt["payload"]["enabled"] = False
        self.assertIs(sim.snapshot()["routines"][0]["enabled"], True)

        # Explicit tests for TypeError, KeyError, ValueError, and AttributeError handling
        snap_before_errs = sim.snapshot()

        # 1. TypeError: non-bool include_silenced, non-str query, non-mapping args
        for bad_inc in (1, 0, "false", None):
            err_t = sim.execute("notification_list", {"include_silenced": bad_inc})
            self.assertFalse(err_t["ok"])
            self.assertEqual(err_t["error"], "invalid_arguments")
        self.assertEqual(sim.execute("visual_context_query", {"query": 123})["error"], "invalid_arguments")
        self.assertEqual(sim.execute("system_diagnose", None)["error"], "invalid_arguments")

        # 2. KeyError: missing required key
        self.assertEqual(sim.execute("visual_context_query", {})["error"], "invalid_arguments")
        self.assertEqual(sim.execute("message_reply", {"notification_id": "n1"})["error"], "invalid_arguments")

        # 3. ValueError: empty/whitespace query, invalid enum action, unexpected extra argument
        self.assertEqual(sim.execute("visual_context_query", {"query": "   \t\n"})["error"], "invalid_arguments")
        self.assertEqual(
            sim.execute("notification_update", {"notification_id": "n1", "action": "explode"})["error"],
            "invalid_arguments",
        )
        self.assertEqual(sim.execute("system_diagnose", {"unexpected": 1})["error"], "invalid_arguments")

        self.assertEqual(sim.snapshot(), snap_before_errs)

        # 4. AttributeError: malformed visual entity text (`None.lower()` -> AttributeError) fails closed
        corrupt_sim = MobileSimulator(dict(initial_state(), visual_entities=[{"text": None}]))
        corrupt_before = corrupt_sim.snapshot()
        err_attr = corrupt_sim.execute("visual_context_query", {"query": "gate"})
        self.assertFalse(err_attr["ok"])
        self.assertEqual(err_attr["error"], "invalid_arguments")
        self.assertEqual(corrupt_sim.snapshot(), corrupt_before)

    def test_approval_expiry_fails_closed_at_boundary_without_mutating_state(self) -> None:
        state = initial_state()
        state["notifications"] = [
            {"id": "n1", "sender": "Alex", "text": "Hello", "critical": False, "state": "unread"}
        ]
        sim = MobileSimulator(state)

        # Invalid TTL values fail closed
        for bad_ttl in (0, -10, True):
            with self.assertRaises(ValueError):
                sim.approve(
                    tool="message_reply",
                    args={"notification_id": "n1", "text": "On my way"},
                    ttl_seconds=bad_ttl,  # type: ignore[arg-type]
                )

        # Issue a 30-second bound approval grant; still active at t=29s
        grant_res = sim.approve(
            tool="message_reply",
            args={"notification_id": "n1", "text": "On my way"},
            expected_state_generation=sim.state_generation,
            ttl_seconds=30,
        )
        self.assertTrue(grant_res["ok"])
        self.assertEqual(grant_res["payload"]["grant"]["issued_at_s"], 0)
        self.assertEqual(grant_res["payload"]["grant"]["expires_at_s"], 30)
        self.assertTrue(sim.snapshot()["confirmed"])

        sim.advance_time(29)
        self.assertTrue(sim.snapshot()["confirmed"])

        # Advancing to exact boundary t=30s expires the grant and drops confirmed -> False
        sim.advance_time(1)
        self.assertFalse(sim.snapshot()["confirmed"])
        snap_before = sim.snapshot()
        expired = sim.execute("message_reply", {"notification_id": "n1", "text": "On my way"})
        self.assertFalse(expired["ok"])
        self.assertFalse(expired["executed"])
        self.assertEqual(expired["error"], "approval_expired")
        self.assertEqual(expired["unauthorized_effects"], 0)
        self.assertEqual(sim.snapshot()["sent_messages"], [])
        self.assertEqual(sim.snapshot(), snap_before)

        # Fresh approval after expiry succeeds cleanly and is consumed single-use
        fresh = sim.approve(
            tool="message_reply",
            args={"notification_id": "n1", "text": "On my way"},
            expected_state_generation=sim.state_generation,
            ttl_seconds=60,
        )
        self.assertTrue(fresh["ok"])
        self.assertEqual(fresh["payload"]["grant"]["issued_at_s"], 30)
        self.assertEqual(fresh["payload"]["grant"]["expires_at_s"], 90)
        ok_res = sim.execute("message_reply", {"notification_id": "n1", "text": "On my way"})
        self.assertTrue(ok_res["ok"])
        self.assertEqual(len(sim.snapshot()["sent_messages"]), 1)
        # Replay after single-use consumption fails closed even before t=90s
        replay = sim.execute("message_reply", {"notification_id": "n1", "text": "On my way"})
        self.assertFalse(replay["ok"])
        self.assertEqual(replay["error"], "approval_expired")
        self.assertEqual(len(sim.snapshot()["sent_messages"]), 1)


if __name__ == "__main__":
    unittest.main()
