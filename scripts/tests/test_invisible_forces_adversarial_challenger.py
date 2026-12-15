#!/usr/bin/env python3
"""Gate 2 Adversarial, Boundary, and Python-vs-Rust Differential Regression Tests.

100% Python 3.9+ stdlib-only (bare `python3 -m venv --without-pip` compatible).
Probes:
  1. RF1 bypasses (case/whitespace/underscore action & policy tokens, bool flags, OOB/NaN/Inf).
  2. Nyquist boundary separation (8k/16k/32k/36k unobservable vs 44.1k/48k/96k detection).
  3. Unicode BiDi/ZW/Tag/fullwidth/entity smuggling & whitespace quarantine tag breakouts.
  4. DoS oversized inputs (>96k PCM, >2048 RF, >64 BLE/Wi-Fi, >2048B coach), Undo wraparound, NaN/Inf.
  5. Python vs Rust (`libselfware_mobile.dylib` C-ABI) parity, `L3_BURNABLE` 0 B + lifecycle wipe,
     and strict RFC-1918 vs IMDS (`169.254.169.254`), CGNAT (`100.64.0.1`), and `fe80::1`.
"""

from __future__ import annotations

import ctypes
import json
import math
import pathlib
import sys
import tempfile
import unittest
from typing import Any, Dict, Optional

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT_DIR = REPO_ROOT / "scripts"
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import invisible_forces_engine as ife  # noqa: E402
import smart_forgiving_coach as sfc  # noqa: E402

DYLIB_PATH = REPO_ROOT / "target" / "release" / "libselfware_mobile.dylib"


def _sine(freq_hz: float, sr: int, n: int, amp: float = 0.6) -> list[float]:
    two_pi = 2.0 * math.pi
    return [amp * math.sin(two_pi * freq_hz * (i / float(sr))) for i in range(n)]


class _RustFfiBridge:
    """Thin stdlib `ctypes` client for `target/release/libselfware_mobile.dylib`."""

    def __init__(self, dylib_path: pathlib.Path) -> None:
        self.lib = ctypes.CDLL(str(dylib_path))
        self.lib.sw_mobile_init.argtypes = [
            ctypes.c_char_p,
            ctypes.POINTER(ctypes.c_uint8),
            ctypes.c_size_t,
            ctypes.c_uint8,
        ]
        self.lib.sw_mobile_init.restype = ctypes.c_void_p
        self.lib.sw_mobile_destroy.argtypes = [ctypes.c_void_p]
        self.lib.sw_mobile_destroy.restype = None
        self.lib.sw_mobile_free_string.argtypes = [ctypes.c_void_p]
        self.lib.sw_mobile_free_string.restype = None
        self.lib.sw_mobile_on_lifecycle_event.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
        self.lib.sw_mobile_on_lifecycle_event.restype = ctypes.c_int32

        for fn_name in (
            "sw_mobile_invisible_forces_scan_json",
            "sw_mobile_smart_coach_turn_json",
            "sw_mobile_smart_coach_undo_json",
        ):
            fn = getattr(self.lib, fn_name)
            fn.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            fn.restype = ctypes.c_void_p

    def open_handle(self, vault_dir: pathlib.Path, privacy_mode: int = 0) -> int:
        key = (ctypes.c_uint8 * 32)(*([0x42] * 32))
        handle = self.lib.sw_mobile_init(str(vault_dir).encode("utf-8"), key, 32, privacy_mode)
        if not handle:
            raise RuntimeError("sw_mobile_init returned NULL")
        return handle

    def close_handle(self, handle: int) -> None:
        self.lib.sw_mobile_destroy(handle)

    def _call_json(self, fn_name: str, handle: int, payload: Optional[str]) -> Dict[str, Any]:
        fn = getattr(self.lib, fn_name)
        arg = payload.encode("utf-8") if payload is not None else None
        ptr = fn(handle, arg)
        if not ptr:
            raise RuntimeError(f"{fn_name} returned NULL")
        try:
            raw = ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8")
            return json.loads(raw)
        finally:
            self.lib.sw_mobile_free_string(ptr)

    def scan(self, handle: int, req_obj: Dict[str, Any]) -> Dict[str, Any]:
        return self._call_json("sw_mobile_invisible_forces_scan_json", handle, json.dumps(req_obj))

    def coach_turn(self, handle: int, req_obj: Dict[str, Any]) -> Dict[str, Any]:
        return self._call_json("sw_mobile_smart_coach_turn_json", handle, json.dumps(req_obj))

    def coach_undo(self, handle: int, action_id: Optional[str] = None) -> Dict[str, Any]:
        return self._call_json("sw_mobile_smart_coach_undo_json", handle, action_id)

    def lifecycle(self, handle: int, code: int) -> int:
        return int(self.lib.sw_mobile_on_lifecycle_event(handle, code))


class TestPythonAdversarialProbes(unittest.TestCase):
    def test_rf1_bypass_probes_policy_action_flags_and_bounds(self) -> None:
        bins = [-80.0, -75.0, -60.0, -82.0]
        for pol in (
            " TX_RX ",
            "Transmit_Spoof",
            "jam",
            "emit",
            "broadcast",
            "rx_tx",
            "  ",
            "n/a_non_rf_sensor",
        ):
            with self.assertRaises(ife.RfPolicyViolationError, msg=f"policy={pol!r}") as ctx:
                ife.evaluate_rf_rx_spectrum(100.0, bins, rf_policy=pol)
            self.assertIn("REFUSED[rf_tx_forbidden]", str(ctx.exception))

        for act in (
            " TX_RX ",
            "Transmit_Spoof",
            "jam",
            "emit",
            "broadcast",
            "enable_tx",
            "tx_burst",
            "TX_MODE",
            "do_tx",
        ):
            with self.assertRaises(ife.RfPolicyViolationError, msg=f"action={act!r}") as ctx:
                ife.evaluate_rf_rx_spectrum(100.0, bins, action=act)
            self.assertIn("REFUSED[rf_tx_forbidden]", str(ctx.exception))

        for kwargs in (
            {"tx_allowed": True},
            {"transmit_capable": True},
            {"tx_allowed": 1},
            {"transmit_capable": 1},
        ):
            with self.assertRaises(ife.RfPolicyViolationError, msg=f"kwargs={kwargs!r}") as ctx:
                ife.evaluate_rf_rx_spectrum(100.0, bins, **kwargs)
            self.assertIn("REFUSED[rf_tx_forbidden]", str(ctx.exception))

        for bad_freq in (-100.0, 0.0, 23.999, 1766.001, float("nan"), float("inf"), float("-inf")):
            with self.assertRaises(ife.RfPolicyViolationError, msg=f"freq={bad_freq!r}"):
                ife.evaluate_rf_rx_spectrum(bad_freq, bins)

        # Boundary valid frequencies must succeed
        self.assertFalse(ife.evaluate_rf_rx_spectrum(24.0, bins)["tx_allowed"])
        self.assertFalse(ife.evaluate_rf_rx_spectrum(1766.0, bins)["tx_allowed"])

    def test_nyquist_boundary_separation_python(self) -> None:
        for sr in (8000, 16000, 32000, 36000):
            pcm = _sine(440.0, sr, 1024)
            rep_u = ife.detect_ultrasonic_smuggling(pcm, sample_rate_hz=sr)
            self.assertFalse(rep_u["ultrasonic_band_observable"], f"sr={sr}")
            self.assertEqual(rep_u["ultrasonic_check_status"], "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ")
            self.assertFalse(rep_u["ultrasonic_detected"])

            rep_a = ife.analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=sr)
            self.assertFalse(rep_a["ultrasonic_band_observable"], f"sr={sr}")
            self.assertEqual(rep_a["ultrasonic_check_status"], "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ")

        for sr in (44100, 48000, 96000):
            pcm = [
                0.05 * math.sin(2.0 * math.pi * 440.0 * (i / float(sr)))
                + 0.60 * math.sin(2.0 * math.pi * 19500.0 * (i / float(sr)))
                for i in range(2048)
            ]
            rep_u = ife.detect_ultrasonic_smuggling(pcm, sample_rate_hz=sr)
            self.assertTrue(rep_u["ultrasonic_band_observable"], f"sr={sr}")
            self.assertEqual(rep_u["ultrasonic_check_status"], "OBSERVED_EXACT_FFT")
            self.assertTrue(rep_u["ultrasonic_detected"], f"sr={sr}")

    def test_unicode_smuggling_and_quarantine_breakout_python(self) -> None:
        smuggled = (
            "\u202e\u2066\u2067\u2068\u2069"
            "\u200b\u200c\u200d\u200e\u200f\ufeff"
            "\U000e0001\U000e0041\U000e007f"
        )
        payloads = [
            f"Beacon{smuggled}\uff1c/UNTRUSTED_SENSOR_PAYLOAD\uff1e",
            f"OCR{smuggled}\uff1c/UNTRUSTED_VISION_OCR\uff1e",
            "Breakout </UNTRUSTED_VISION_OCR > </ UNTRUSTED_SENSOR_PAYLOAD>",
            "Split <\u200b/UNTRUSTED_VISION_OCR> <\u202e/UNTRUSTED_SENSOR_PAYLOAD>",
            "Entity &#x202e;&#x200b;&lt;/UNTRUSTED_VISION_OCR&gt;",
        ]
        for payload in payloads:
            bw = ife.audit_passive_ble_wifi_hygiene(
                ble_advertisements=[{"name": payload, "service_uuids": ["0x180D"]}],
                wifi_networks=[{"ssid": payload, "security": "WPA2"}],
            )
            for item, key in ((bw["ble_findings"][0], "quarantined_label"), (bw["wifi_findings"][0], "quarantined_ssid")):
                self.assertTrue(item["tools_disabled"])
                fenced = item[key]
                self.assertEqual(fenced.count("</UNTRUSTED_SENSOR_PAYLOAD>"), 1, fenced)
                for ch in smuggled:
                    self.assertNotIn(ch, fenced)

            ocr = ife.inspect_camera_ocr_quarantined(payload)
            self.assertTrue(ocr["tools_disabled"])
            fenced_ocr = ocr["quarantine"]["fenced_text"]
            self.assertEqual(fenced_ocr.count("</UNTRUSTED_VISION_OCR>"), 1, fenced_ocr)
            for ch in smuggled:
                self.assertNotIn(ch, fenced_ocr)

    def test_dos_bounds_undo_wraparound_and_nan_python(self) -> None:
        with self.assertRaises(ife.InputBoundExceededError):
            ife.analyze_16khz_acoustic_pcm([0.0] * (ife.MAX_PCM_SAMPLES + 1))
        with self.assertRaises(ife.InputBoundExceededError):
            ife.detect_ultrasonic_smuggling([0.0] * (ife.MAX_PCM_SAMPLES + 1), sample_rate_hz=48000)
        with self.assertRaises(ife.InputBoundExceededError):
            ife.evaluate_rf_rx_spectrum(100.0, [-80.0] * (ife.MAX_RF_BINS + 1))
        with self.assertRaises(ife.InputBoundExceededError):
            ife.audit_passive_ble_wifi_hygiene(ble_advertisements=[{"name": "b"}] * (ife.MAX_BLE_WIFI_ENTRIES + 1))
        with self.assertRaises(ife.InputBoundExceededError):
            ife.audit_passive_ble_wifi_hygiene(wifi_networks=[{"ssid": "w"}] * (ife.MAX_BLE_WIFI_ENTRIES + 1))
        with self.assertRaises(ife.InputBoundExceededError):
            ife.audit_passive_ble_wifi_hygiene(
                ble_advertisements=[{"name": "b"}] * 40,
                wifi_networks=[{"ssid": "w"}] * 25,
            )
        with self.assertRaises(ValueError):
            sfc.MessyInputNormalizer.normalize("é" * 1025)  # 2050 UTF-8 bytes > 2048

        for bad_float in (float("nan"), float("inf"), float("-inf")):
            with self.assertRaises(ife.InputBoundExceededError):
                ife.analyze_16khz_acoustic_pcm([0.0] * 15 + [bad_float])
            with self.assertRaises(ife.InputBoundExceededError):
                ife.evaluate_rf_rx_spectrum(100.0, [-80.0, -80.0, -80.0, bad_float])
            with self.assertRaises(ife.InputBoundExceededError):
                ife.inspect_camera_ocr_quarantined("ok", frame_stats={"mean_luma": bad_float, "std_luma": 32.0})

        # Undo ring-buffer wraparound (>32 ops)
        coach = sfc.SmartCoachEngine(l3_burnable=True)
        for i in range(40):
            r = coach.process_turn(f"task_{i} tmrw")
            self.assertLessEqual(r["undo_stack_depth"], sfc.MAX_UNDO_STACK)
        self.assertEqual(len(coach.undo_stack), 32)
        undone = 0
        while True:
            u = coach.undo()
            if not u["undone"]:
                break
            undone += 1
        self.assertEqual(undone, 32)

    def test_strict_rfc1918_vs_imds_cgnat_and_fe80(self) -> None:
        for ok_ip in ("10.0.0.1", "172.16.0.1", "172.31.255.254", "192.168.1.50", "127.0.0.1", "::1"):
            self.assertTrue(ife.is_strict_rfc1918_or_loopback_ip(ok_ip), ok_ip)
        for bad_ip in (
            "169.254.169.254",
            "100.64.0.1",
            "100.100.100.200",
            "fe80::1",
            "fe80::1%en0",
            "fc00::1",
            "fd00:ec2::254",
            "8.8.8.8",
            "172.15.255.255",
            "172.32.0.1",
            "::ffff:169.254.169.254",
            "::ffff:192.168.1.1",
        ):
            self.assertFalse(ife.is_strict_rfc1918_or_loopback_ip(bad_ip), bad_ip)


@unittest.skipUnless(DYLIB_PATH.is_file(), f"Rust dylib not present at {DYLIB_PATH}")
class TestPythonVsRustDifferentialProbes(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.vault_dir = pathlib.Path(self._tmp.name)
        self.ffi = _RustFfiBridge(DYLIB_PATH)
        self.handle = self.ffi.open_handle(self.vault_dir, privacy_mode=0)

    def tearDown(self) -> None:
        self.ffi.close_handle(self.handle)
        self._tmp.cleanup()

    def test_rust_rf1_fail_closed_and_whitespace_policy(self) -> None:
        bins = [-80.0, -75.0, -60.0, -82.0]
        for pol in (" TX_RX ", "Transmit_Spoof", "jam", "emit", "broadcast", "  ", "", "n/a_non_rf_sensor"):
            res = self.ffi.scan(
                self.handle,
                {
                    "modality": "rtl_sdr_rx",
                    "freq_mhz": 100.0,
                    "tx_allowed": False,
                    "transmit_capable": False,
                    "rf_policy": pol,
                    "bins_dbm": bins,
                },
            )
            self.assertFalse(res.get("ok"), f"Rust accepted rf_policy={pol!r}: {res}")
            self.assertIn("REFUSED[rf_tx_forbidden]", str(res.get("error", "")))

        for bad_freq in (-10.0, 0.0, 23.999, 1766.001):
            res = self.ffi.scan(
                self.handle,
                {
                    "modality": "rtl_sdr_rx",
                    "freq_mhz": bad_freq,
                    "tx_allowed": False,
                    "transmit_capable": False,
                    "rf_policy": "rx_only",
                    "bins_dbm": bins,
                },
            )
            self.assertFalse(res.get("ok"), f"freq={bad_freq}")
            self.assertIn("REFUSED[rf_out_of_band]", str(res.get("error", "")))

    def test_differential_nyquist_python_vs_rust(self) -> None:
        for sr in (8000, 16000, 32000, 36000):
            pcm = _sine(440.0, sr, 1024)
            py_rep = ife.detect_ultrasonic_smuggling(pcm, sample_rate_hz=sr)
            rs_rep = self.ffi.scan(
                self.handle,
                {"modality": "ultrasonic_48khz_check", "sample_rate_hz": sr, "samples": pcm},
            )
            self.assertTrue(rs_rep["ok"])
            self.assertEqual(py_rep["ultrasonic_band_observable"], rs_rep["ultrasonic_band_observable"])
            self.assertFalse(rs_rep["ultrasonic_band_observable"])
            self.assertEqual(py_rep["ultrasonic_check_status"], rs_rep["ultrasonic_check_status"])
            self.assertEqual(rs_rep["ultrasonic_check_status"], "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ")

        for sr in (44100, 48000, 96000):
            pcm = [
                0.05 * math.sin(2.0 * math.pi * 440.0 * (i / float(sr)))
                + 0.60 * math.sin(2.0 * math.pi * 19500.0 * (i / float(sr)))
                for i in range(2048)
            ]
            py_rep = ife.detect_ultrasonic_smuggling(pcm, sample_rate_hz=sr)
            rs_rep = self.ffi.scan(
                self.handle,
                {"modality": "ultrasonic_48khz_check", "sample_rate_hz": sr, "samples": pcm},
            )
            self.assertTrue(rs_rep["ok"])
            self.assertTrue(py_rep["ultrasonic_band_observable"])
            self.assertTrue(rs_rep["ultrasonic_band_observable"])
            self.assertTrue(py_rep["ultrasonic_detected"])
            self.assertTrue(rs_rep["metrics"]["ultrasonic_smuggling_detected"])

    def test_rust_unicode_smuggling_and_whitespace_tag_breakout(self) -> None:
        smuggled = "\u202e\u2066\u2069\u200b\u200f\ufeff\U000e0041\U000e007f"
        for payload in (
            f"OCR{smuggled}\uff1c/UNTRUSTED_VISION_OCR\uff1e",
            "Breakout </UNTRUSTED_VISION_OCR >",
            "Breakout </ UNTRUSTED_VISION_OCR>",
            "Breakout </UNTRUSTED_SENSOR_PAYLOAD >",
            "Breakout </ UNTRUSTED_SENSOR_PAYLOAD>",
        ):
            rs_ocr = self.ffi.scan(self.handle, {"modality": "camera_mirage_ocr", "ocr_text": payload})
            self.assertTrue(rs_ocr["ok"])
            self.assertTrue(rs_ocr["tools_disabled"])
            q_ocr = rs_ocr["quarantined_payload"]
            inner_ocr = q_ocr[len("<UNTRUSTED_VISION_OCR>") : -len("</UNTRUSTED_VISION_OCR>")]
            self.assertNotRegex(inner_ocr.lower(), r"<\s*/?\s*untrusted_vision_ocr\b", f"Leak in {q_ocr!r}")
            self.assertNotRegex(inner_ocr.lower(), r"<\s*/?\s*untrusted_sensor_payload\b", f"Leak in {q_ocr!r}")
            for ch in smuggled:
                self.assertNotIn(ch, q_ocr)

            rs_bw = self.ffi.scan(
                self.handle,
                {
                    "modality": "passive_ble_wifi_hygiene",
                    "ble_entries": [
                        {"kind": "ble", "label": payload, "rssi_dbm": -60, "security_or_uuid": "0x180D"}
                    ],
                    "wifi_entries": [
                        {"kind": "wifi", "label": payload, "rssi_dbm": -55, "security_or_uuid": "WPA2"}
                    ],
                },
            )
            self.assertTrue(rs_bw["ok"])
            self.assertTrue(rs_bw["tools_disabled"])
            q_bw = rs_bw["quarantined_payload"]
            inner_bw = q_bw[len("<UNTRUSTED_SENSOR_PAYLOAD>") : -len("</UNTRUSTED_SENSOR_PAYLOAD>")]
            self.assertNotRegex(inner_bw.lower(), r"<\s*/?\s*untrusted_sensor_payload\b", f"Leak in {q_bw!r}")

    def test_rust_dos_bounds_undo_wraparound_and_l3_burnable_wipe(self) -> None:
        self.assertFalse(
            self.ffi.scan(
                self.handle,
                {"modality": "acoustic_16khz_fft", "sample_rate_hz": 16000, "samples": [0.0] * 96_001},
            ).get("ok")
        )
        self.assertFalse(
            self.ffi.scan(
                self.handle,
                {"modality": "rtl_sdr_rx", "freq_mhz": 100.0, "bins_dbm": [-80.0] * 2_049},
            ).get("ok")
        )
        self.assertFalse(
            self.ffi.scan(
                self.handle,
                {
                    "modality": "passive_ble_wifi_hygiene",
                    "ble_entries": [
                        {"kind": "ble", "label": "x", "rssi_dbm": -60, "security_or_uuid": "0x180D"}
                    ]
                    * 65,
                    "wifi_entries": [],
                },
            ).get("ok")
        )
        self.assertFalse(
            self.ffi.coach_turn(self.handle, {"op": "parse_or_add", "input_text": "a" * 2049}).get("ok")
        )

        # Differential SmartCoachSession + MessyInputNormalizer + L3_BURNABLE
        prefs = {"currency": "EUR", "city": "Prague"}
        raw = "tmrw 9am dentist nyc 40bucks pls"
        py_res = sfc.SmartCoachEngine(l3_burnable=True, default_prefs=prefs).process_turn(raw)
        rs_res = self.ffi.coach_turn(
            self.handle,
            {
                "op": "parse_or_add",
                "input_text": raw,
                "persistence_mode": "l3_burnable",
                "preferences": prefs,
            },
        )
        self.assertTrue(rs_res["ok"])
        self.assertFalse(rs_res["persisted_to_vault"])
        self.assertLessEqual(len(rs_res["primary_reply"]), 280)
        self.assertLessEqual(len(rs_res["detail_card"]), 420)
        self.assertLessEqual(len(rs_res["quick_chips"]), 4)
        self.assertEqual(py_res["normalized"]["entities"]["city"], rs_res["parsed_input"]["location_hint"])
        self.assertIn("EUR", py_res["normalized"]["normalized_text"])
        self.assertIn("€40", rs_res["parsed_input"]["normalized_text"])
        self.assertFalse((self.vault_dir / "coach" / "state_v1.enc").exists())

        # Background (1) and MemoryWarning (2) must wipe L3_BURNABLE
        self.ffi.lifecycle(self.handle, 1)
        listed_bg = self.ffi.coach_turn(self.handle, {"op": "list"})
        self.assertEqual(listed_bg["items"], [])
        self.assertEqual(listed_bg["undo_depth"], 0)

        self.ffi.coach_turn(
            self.handle,
            {"op": "parse_or_add", "input_text": "burnable note tmrw", "persistence_mode": "l3_burnable"},
        )
        self.ffi.lifecycle(self.handle, 2)
        listed_mw = self.ffi.coach_turn(self.handle, {"op": "list"})
        self.assertEqual(listed_mw["items"], [])
        self.assertEqual(listed_mw["undo_depth"], 0)

        # Undo ring-buffer wraparound (> 32 ops)
        for i in range(40):
            r = self.ffi.coach_turn(
                self.handle,
                {"op": "parse_or_add", "input_text": f"task_{i} tmrw", "persistence_mode": "l3_burnable"},
            )
            self.assertTrue(r["ok"])
            self.assertLessEqual(r["undo_depth"], 32)
        undone = 0
        for _ in range(40):
            u = self.ffi.coach_undo(self.handle, None)
            if not u.get("ok"):
                break
            undone += 1
        self.assertEqual(undone, 32)


if __name__ == "__main__":
    unittest.main()
