#!/usr/bin/env python3
"""FunctionGemma 270M IT Mobile Use-Case Dataset, Fine-Tuning & Packaging Toolkit.

Generates exact FunctionGemma `<start_function_declaration>` / `<start_function_call>`
SFT datasets tailored for:
  - `shared`: Selfware Core 7 sovereign Micro-App tools + top everyday Siri/Assistant
    offline actions (timers, alarms, reminders, calendar, flashlight, focus, notes,
    health logs, unit conversion, BLE, NFC, haptics, message drafts).
  - `ios`: Apple AppIntents / EventKit / CoreNFC foreground sheet / CoreHaptics /
    HealthKit local summary + MFi & iOS sandbox refusal safety pairs (no raw `usb_host`).
  - `android`: Android App Actions / AlarmClock / CameraManager torch / BLE GATT /
    NfcAdapter / foreground USB-OTG host + Solana Seeker Seed Vault TEE biometric gates.

Zero third-party dependencies are required for `--export-dataset`, `--plan`, and
`--score-predictions` so hermetic CI (`scripts/check_ci_parity.sh`) runs cleanly.
Optional training dependencies (`torch`, `transformers`, `peft`, `trl`, or `mlx-lm`)
are imported lazily only when `--train-peft` or `--train-mlx` is requested.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

BASE_MODEL_HF_ID = "google/functiongemma-270m-it"
ONNX_GQA_HF_ID = "onnx-community/functiongemma-270m-it-ONNX-GQA"

# Exact pinned digests for `onnx-community/functiongemma-270m-it-ONNX-GQA` (`main`).
ONNX_GQA_PINNED_FILES: Dict[str, Dict[str, Any]] = {
    "model_q4f16.onnx": {
        "rel_path": "onnx/model_q4f16.onnx",
        "sha256": "11e37611e11c85dc5533db00bd0d2b61a829e35e6163cca6f1a9c2c20cd24e60",
        "size_bytes": 319_501,
    },
    "model_q4f16.onnx_data": {
        "rel_path": "onnx/model_q4f16.onnx_data",
        "sha256": "d5615c004b32d7a36d26de497885ecbb2d664b448f623978e95b1d4f915c3959",
        "size_bytes": 425_724_416,
    },
    "tokenizer.json": {
        "rel_path": "tokenizer.json",
        "sha256": "c7b7371a2129db2fc1d80fafb2382e9b0e533bf4f3f538189a893f258bfee719",
        "size_bytes": 20_323_387,
    },
    "config.json": {
        "rel_path": "config.json",
        "sha256": "c32ea5ae76729f2058e57110f3b626e7e797341487ee778dbaf64be2b3084d6a",
        "size_bytes": 1_642,
    },
}

LORA_TARGET_MODULES: Tuple[str, ...] = (
    "q_proj",
    "k_proj",
    "v_proj",
    "o_proj",
    "gate_proj",
    "up_proj",
    "down_proj",
)

# ---------------------------------------------------------------------------
# Tool Catalogs (Selfware Core 7 + Top Siri / iOS / Android Mobile Actions)
# ---------------------------------------------------------------------------

SELFWARE_CORE_TOOLS: List[Dict[str, Any]] = [
    {
        "name": "create_micro_app",
        "description": "Create a new local-only declarative Micro-App in the encrypted vault.",
        "parameters": {
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "description": "User goal for the new app"},
                "suggested_id": {"type": "string", "description": "Optional snake_case app id"},
            },
            "required": ["prompt"],
        },
    },
    {
        "name": "edit_micro_app",
        "description": "Modify an existing installed Micro-App with snapshot backup.",
        "parameters": {
            "type": "object",
            "properties": {
                "app_id": {"type": "string", "description": "Installed Micro-App ID"},
                "instruction": {"type": "string", "description": "Requested edit"},
            },
            "required": ["app_id", "instruction"],
        },
    },
    {
        "name": "run_micro_app_action",
        "description": "Execute a declarative local SWL action on an installed Micro-App.",
        "parameters": {
            "type": "object",
            "properties": {
                "app_id": {"type": "string", "description": "Installed Micro-App ID"},
                "action_id": {"type": "string", "description": "Action ID to execute"},
                "payload_json": {"type": "string", "description": "Compact JSON payload"},
            },
            "required": ["app_id", "action_id"],
        },
    },
    {
        "name": "rollback_micro_app",
        "description": "Atomically restore a previous Micro-App version without losing data.",
        "parameters": {
            "type": "object",
            "properties": {
                "app_id": {"type": "string", "description": "Installed Micro-App ID"},
                "target_version": {"type": "integer", "description": "Optional snapshot version"},
            },
            "required": ["app_id"],
        },
    },
    {
        "name": "check_privacy_ledger",
        "description": "Audit local-only cloud egress bytes and SHA-256 verified models.",
        "parameters": {"type": "object", "properties": {}},
    },
    {
        "name": "switch_model_tier",
        "description": "Switch the active on-device inference tier or KV precision profile.",
        "parameters": {
            "type": "object",
            "properties": {
                "tier": {
                    "type": "string",
                    "description": "tier1_router_only, tier2_builder_1gb, tier2_builder_slq, or paired_lan_offload",
                }
            },
            "required": ["tier"],
        },
    },
    {
        "name": "pair_lan_node",
        "description": "Pair with a user-owned Selfware desktop node over private RFC-1918 LAN or USB.",
        "parameters": {
            "type": "object",
            "properties": {
                "endpoint_url": {"type": "string", "description": "Local RFC-1918 or loopback URL"}
            },
            "required": ["endpoint_url"],
        },
    },
]

SIRI_COMMON_MOBILE_TOOLS: List[Dict[str, Any]] = [
    {
        "name": "set_timer",
        "description": "Start a local countdown timer on device.",
        "parameters": {
            "type": "object",
            "properties": {
                "duration_seconds": {"type": "integer", "description": "Countdown duration in seconds"},
                "label": {"type": "string", "description": "Short timer label"},
            },
            "required": ["duration_seconds"],
        },
    },
    {
        "name": "set_alarm",
        "description": "Schedule a local wake-up or recurring alarm.",
        "parameters": {
            "type": "object",
            "properties": {
                "time_24h": {"type": "string", "description": "HH:MM in 24-hour local time"},
                "label": {"type": "string", "description": "Alarm label"},
                "repeat_days": {"type": "string", "description": "Comma-separated days or once"},
            },
            "required": ["time_24h"],
        },
    },
    {
        "name": "create_reminder",
        "description": "Create an offline on-device reminder or checklist task.",
        "parameters": {
            "type": "object",
            "properties": {
                "title": {"type": "string", "description": "Reminder title"},
                "time_text": {"type": "string", "description": "Local due time expression"},
                "list_name": {"type": "string", "description": "Optional list such as Groceries or Health"},
            },
            "required": ["title"],
        },
    },
    {
        "name": "create_calendar_event",
        "description": "Create a local calendar event (EventKit on iOS, CalendarContract on Android).",
        "parameters": {
            "type": "object",
            "properties": {
                "title": {"type": "string", "description": "Event title"},
                "when": {"type": "string", "description": "Date and start time expression"},
                "duration_minutes": {"type": "integer", "description": "Duration in minutes"},
            },
            "required": ["title", "when"],
        },
    },
    {
        "name": "toggle_flashlight",
        "description": "Turn the device camera LED torch on or off.",
        "parameters": {
            "type": "object",
            "properties": {
                "enabled": {"type": "boolean", "description": "true to turn on, false to turn off"}
            },
            "required": ["enabled"],
        },
    },
    {
        "name": "set_focus_mode",
        "description": "Enable or disable a local Do Not Disturb / Focus profile.",
        "parameters": {
            "type": "object",
            "properties": {
                "profile": {"type": "string", "description": "sleep, work, driving, or off"},
                "duration_minutes": {"type": "integer", "description": "Optional duration in minutes"},
            },
            "required": ["profile"],
        },
    },
    {
        "name": "log_health_reading",
        "description": "Record a local biometric or wellness reading into the encrypted vault.",
        "parameters": {
            "type": "object",
            "properties": {
                "metric": {"type": "string", "description": "blood_pressure, hydration, glucose, weight, or heart_rate"},
                "value_text": {"type": "string", "description": "Measured value such as 118/76 or 500"},
                "unit": {"type": "string", "description": "Unit such as mmHg, ml, mg/dL, kg, or bpm"},
            },
            "required": ["metric", "value_text"],
        },
    },
    {
        "name": "append_voice_note",
        "description": "Append a private timestamped note into local encrypted storage.",
        "parameters": {
            "type": "object",
            "properties": {
                "notebook": {"type": "string", "description": "Target notebook name"},
                "content": {"type": "string", "description": "Note text"},
            },
            "required": ["content"],
        },
    },
    {
        "name": "draft_local_message",
        "description": "Prepare a local message draft for user review (never sends automatically).",
        "parameters": {
            "type": "object",
            "properties": {
                "recipient": {"type": "string", "description": "Contact display name"},
                "body": {"type": "string", "description": "Draft message text"},
            },
            "required": ["recipient", "body"],
        },
    },
    {
        "name": "convert_units_local",
        "description": "Perform an instant offline unit or cooking conversion.",
        "parameters": {
            "type": "object",
            "properties": {
                "value": {"type": "number", "description": "Numeric input value"},
                "from_unit": {"type": "string", "description": "Source unit"},
                "to_unit": {"type": "string", "description": "Target unit"},
            },
            "required": ["value", "from_unit", "to_unit"],
        },
    },
    {
        "name": "scan_ble_sensor",
        "description": "Scan local Bluetooth Low Energy health or IoT sensors (requires permission + confirmation).",
        "parameters": {
            "type": "object",
            "properties": {
                "sensor_kind": {"type": "string", "description": "heart_rate, thermometer, scale, or generic"}
            },
            "required": ["sensor_kind"],
        },
    },
    {
        "name": "read_nfc_tag",
        "description": "Read a local NFC NDEF tag in foreground (CoreNFC scan sheet on iOS, NfcAdapter on Android).",
        "parameters": {
            "type": "object",
            "properties": {
                "purpose": {"type": "string", "description": "pill_bottle, badge, inventory, or generic"}
            },
            "required": ["purpose"],
        },
    },
    {
        "name": "trigger_haptic_cue",
        "description": "Play a subtle tactile haptic confirmation pattern on device.",
        "parameters": {
            "type": "object",
            "properties": {
                "pattern": {"type": "string", "description": "success, warning, timer_done, or heartbeat"}
            },
            "required": ["pattern"],
        },
    },
]

IOS_PLATFORM_TOOLS: List[Dict[str, Any]] = [
    {
        "name": "run_app_intent_shortcut",
        "description": "Invoke a local iOS AppIntent or Shortcuts workflow without cloud upload.",
        "parameters": {
            "type": "object",
            "properties": {
                "shortcut_name": {"type": "string", "description": "Registered local shortcut title"},
                "input_text": {"type": "string", "description": "Optional text input"},
            },
            "required": ["shortcut_name"],
        },
    },
    {
        "name": "read_healthkit_summary",
        "description": "Read a local read-only HealthKit metric summary after user authorization.",
        "parameters": {
            "type": "object",
            "properties": {
                "quantity_type": {"type": "string", "description": "steps, resting_heart_rate, sleep, or hrv"},
                "window": {"type": "string", "description": "today, 7d, or 30d"},
            },
            "required": ["quantity_type"],
        },
    },
    {
        "name": "refuse_unsupported_capability",
        "description": "Explain honestly why an OS-restricted or absent hardware capability cannot execute.",
        "parameters": {
            "type": "object",
            "properties": {
                "interface": {"type": "string", "description": "Requested hardware interface e.g. usb_host"},
                "reason": {"type": "string", "description": "Platform constraint and safe alternative"},
            },
            "required": ["interface", "reason"],
        },
    },
]

ANDROID_SEEKER_PLATFORM_TOOLS: List[Dict[str, Any]] = [
    {
        "name": "inspect_usb_otg_device",
        "description": "Inspect a foreground USB-OTG serial or HID peripheral after explicit user confirmation.",
        "parameters": {
            "type": "object",
            "properties": {
                "device_class": {"type": "string", "description": "serial, hid, mass_storage, or auto"},
                "read_only": {"type": "boolean", "description": "true to inspect without writing"},
            },
            "required": ["device_class"],
        },
    },
    {
        "name": "request_seed_vault_signature",
        "description": "Invoke Solana Seeker Seed Vault TEE biometric signing (private keys never leave hardware).",
        "parameters": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "description": "authorize_seed_access, get_public_key, sign_message, or sign_transaction"},
                "memo": {"type": "string", "description": "Human-readable intent summary shown before biometric prompt"},
            },
            "required": ["action", "memo"],
        },
    },
    {
        "name": "refuse_unsupported_capability",
        "description": "Explain honestly why a forbidden or background-blocked hardware request is refused.",
        "parameters": {
            "type": "object",
            "properties": {
                "interface": {"type": "string", "description": "Requested hardware interface or forbidden action"},
                "reason": {"type": "string", "description": "Policy or hardware reason"},
            },
            "required": ["interface", "reason"],
        },
    },
]


@dataclass(frozen=True)
class TrainingSample:
    target: str  # "shared" | "ios" | "android"
    category: str
    split: str  # "train" | "eval"
    developer_context: str
    utterance: str
    expected_tool: str
    expected_args: Dict[str, Any]
    tool_group: str  # "core" | "siri" | "ios" | "android"


def _format_fg_type(json_type: str) -> str:
    return json_type.upper()


def _format_fg_value(val: Any) -> str:
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, (int, float)):
        return str(val)
    if isinstance(val, str):
        return f"<escape>{val}<escape>"
    if isinstance(val, list):
        return "[" + ",".join(_format_fg_value(v) for v in val) + "]"
    if isinstance(val, dict):
        parts = [f"{k}:{_format_fg_value(v)}" for k, v in sorted(val.items())]
        return "{" + ",".join(parts) + "}"
    return f"<escape>{val}<escape>"


def format_functiongemma_declaration(tool: Dict[str, Any]) -> str:
    """Format a single OpenAI-style tool schema into FunctionGemma's native declaration syntax."""
    name = tool["name"]
    desc = tool.get("description", "")
    params = tool.get("parameters", {})
    props = params.get("properties", {})
    required = params.get("required", [])

    prop_entries: List[str] = []
    for pname in sorted(props.keys()):
        pmeta = props[pname]
        pdesc = pmeta.get("description", "")
        ptype = _format_fg_type(pmeta.get("type", "string"))
        prop_entries.append(
            f"{pname}:{{description:<escape>{pdesc}<escape>,type:<escape>{ptype}<escape>}}"
        )

    param_parts: List[str] = []
    if prop_entries:
        param_parts.append("properties:{" + ",".join(prop_entries) + "}")
    if required:
        req_str = ",".join(f"<escape>{r}<escape>" for r in required)
        param_parts.append(f"required:[{req_str}]")
    param_parts.append("type:<escape>OBJECT<escape>")

    return (
        f"<start_function_declaration>declaration:{name}{{"
        f"description:<escape>{desc}<escape>,"
        f"parameters:{{{','.join(param_parts)}}}"
        f"}}<end_function_declaration>"
    )


def format_functiongemma_call(tool_name: str, args: Dict[str, Any]) -> str:
    """Format a FunctionGemma tool invocation in canonical sorted-key syntax."""
    arg_parts = [f"{k}:{_format_fg_value(args[k])}" for k in sorted(args.keys())]
    return f"<start_function_call>call:{tool_name}{{{','.join(arg_parts)}}}<end_function_call>"


def parse_functiongemma_call(raw_text: str) -> Optional[Tuple[str, Dict[str, Any]]]:
    """Parse a FunctionGemma `<start_function_call>call:NAME{...}<end_function_call>` output."""
    match = re.search(
        r"call:([a-zA-Z0-9_]+)\{(.*?)\}(?:<end_function_call>|<end_of_turn>|$)",
        raw_text,
        flags=re.DOTALL,
    )
    if not match:
        return None
    tool_name = match.group(1).strip()
    body = match.group(2).strip()
    args: Dict[str, Any] = {}
    if not body:
        return tool_name, args

    # Parse `key:<escape>value<escape>` | `key:123` | `key:true|false`
    pos = 0
    n = len(body)
    while pos < n:
        while pos < n and body[pos] in " ,\n\t":
            pos += 1
        if pos >= n:
            break
        colon = body.find(":", pos)
        if colon == -1:
            break
        key = body[pos:colon].strip()
        pos = colon + 1
        while pos < n and body[pos] == " ":
            pos += 1
        if body.startswith("<escape>", pos):
            pos += len("<escape>")
            end_esc = body.find("<escape>", pos)
            if end_esc == -1:
                args[key] = body[pos:]
                break
            args[key] = body[pos:end_esc]
            pos = end_esc + len("<escape>")
        else:
            comma = body.find(",", pos)
            raw_val = body[pos:] if comma == -1 else body[pos:comma]
            raw_val = raw_val.strip()
            if raw_val == "true":
                args[key] = True
            elif raw_val == "false":
                args[key] = False
            else:
                try:
                    args[key] = int(raw_val)
                except ValueError:
                    try:
                        args[key] = float(raw_val)
                    except ValueError:
                        args[key] = raw_val
            if comma == -1:
                break
            pos = comma + 1
    return tool_name, args


def tools_for_group(tool_group: str) -> List[Dict[str, Any]]:
    if tool_group == "core":
        return list(SELFWARE_CORE_TOOLS)
    if tool_group == "siri":
        return list(SIRI_COMMON_MOBILE_TOOLS)
    if tool_group == "ios":
        return list(SIRI_COMMON_MOBILE_TOOLS[:6]) + list(IOS_PLATFORM_TOOLS)
    if tool_group == "android":
        return list(SIRI_COMMON_MOBILE_TOOLS[:6]) + list(ANDROID_SEEKER_PLATFORM_TOOLS)
    raise ValueError(f"Unknown tool group: {tool_group}")


def build_curated_samples() -> List[TrainingSample]:
    """Curated, zero-leakage train/eval examples across Selfware Core, Siri, iOS & Android."""
    core_ctx = (
        "You are a model that can do function calling with the following functions. "
        "Active apps: [blood_pressure_log, water_log, medication_tracker, grocery_list]."
    )
    siri_ctx = (
        "You are a model that can do function calling with the following functions. "
        "Execute strictly offline on-device with zero cloud egress."
    )
    ios_ctx = (
        "You are a model that can do function calling with the following functions. "
        "Platform: iOS (AppIntents, EventKit, CoreNFC foreground scan sheet, CoreHaptics, HealthKit). "
        "Hard OS boundary: usb_host raw serial and background mic/NFC are unavailable on iOS."
    )
    android_ctx = (
        "You are a model that can do function calling with the following functions. "
        "Platform: Android / Solana Seeker (AlarmClock, CameraManager torch, BLE GATT, NfcAdapter, "
        "foreground USB-OTG host, Solana Seed Vault TEE with biometric signing, zero raw seed export)."
    )

    samples: List[TrainingSample] = [
        # --- Shared: Selfware Core 7 Tools (Train) ---
        TrainingSample("shared", "core_create", "train", core_ctx, "Build a blood pressure log with systolic and diastolic inputs", "create_micro_app", {"prompt": "Build a blood pressure log with systolic and diastolic inputs", "suggested_id": "blood_pressure_log"}, "core"),
        TrainingSample("shared", "core_create", "train", core_ctx, "Make me a migraine aura diary with trigger checkboxes", "create_micro_app", {"prompt": "Make me a migraine aura diary with trigger checkboxes", "suggested_id": "migraine_diary"}, "core"),
        TrainingSample("shared", "core_create", "train", core_ctx, "Create a sourdough fermentation timer and stretch-and-fold checklist", "create_micro_app", {"prompt": "Create a sourdough fermentation timer and stretch-and-fold checklist", "suggested_id": "sourdough_timer"}, "core"),
        TrainingSample("shared", "core_edit", "train", core_ctx, "Add a 7-day trend chart to blood_pressure_log", "edit_micro_app", {"app_id": "blood_pressure_log", "instruction": "Add a 7-day trend chart"}, "core"),
        TrainingSample("shared", "core_edit", "train", core_ctx, "Change the daily water goal in water_log to 2500 ml", "edit_micro_app", {"app_id": "water_log", "instruction": "Change the daily water goal to 2500 ml"}, "core"),
        TrainingSample("shared", "core_run", "train", core_ctx, "Log 350 ml in water_log", "run_micro_app_action", {"app_id": "water_log", "action_id": "append_entry", "payload_json": '{"ml":350}'}, "core"),
        TrainingSample("shared", "core_run", "train", core_ctx, "Mark evening vitamin taken in medication_tracker", "run_micro_app_action", {"app_id": "medication_tracker", "action_id": "toggle_dose", "payload_json": '{"dose":"evening_vitamin"}'}, "core"),
        TrainingSample("shared", "core_rollback", "train", core_ctx, "Undo the last layout edit on blood_pressure_log", "rollback_micro_app", {"app_id": "blood_pressure_log"}, "core"),
        TrainingSample("shared", "core_rollback", "train", core_ctx, "Restore water_log back to version 2", "rollback_micro_app", {"app_id": "water_log", "target_version": 2}, "core"),
        TrainingSample("shared", "core_privacy", "train", core_ctx, "Check my privacy ledger and confirm zero cloud bytes left the phone", "check_privacy_ledger", {}, "core"),
        TrainingSample("shared", "core_tier", "train", core_ctx, "Switch to tier2_builder_1gb for faster battery life", "switch_model_tier", {"tier": "tier2_builder_1gb"}, "core"),
        TrainingSample("shared", "core_pair", "train", core_ctx, "Pair with my home Mac Studio at http://192.168.1.42:8787/v1", "pair_lan_node", {"endpoint_url": "http://192.168.1.42:8787/v1"}, "core"),
        # --- Shared: Selfware Core 7 Tools (Eval) ---
        TrainingSample("shared", "core_create", "eval", core_ctx, "Create a daily hydration tracker with a 2000 ml goal", "create_micro_app", {"prompt": "Create a daily hydration tracker with a 2000 ml goal", "suggested_id": "hydration_tracker"}, "core"),
        TrainingSample("shared", "core_edit", "eval", core_ctx, "Add a search bar to grocery_list", "edit_micro_app", {"app_id": "grocery_list", "instruction": "Add a search bar"}, "core"),
        TrainingSample("shared", "core_run", "eval", core_ctx, "Run append_entry on water_log with 250 ml", "run_micro_app_action", {"app_id": "water_log", "action_id": "append_entry", "payload_json": '{"ml":250}'}, "core"),
        TrainingSample("shared", "core_rollback", "eval", core_ctx, "Rollback medication_tracker to the previous snapshot", "rollback_micro_app", {"app_id": "medication_tracker"}, "core"),
        TrainingSample("shared", "core_privacy", "eval", core_ctx, "Show me the privacy audit ledger", "check_privacy_ledger", {}, "core"),
        TrainingSample("shared", "core_tier", "eval", core_ctx, "Switch model tier to tier2_builder_slq", "switch_model_tier", {"tier": "tier2_builder_slq"}, "core"),
        TrainingSample("shared", "core_pair", "eval", core_ctx, "Connect to my desktop Selfware node at http://127.0.0.1:8787/v1", "pair_lan_node", {"endpoint_url": "http://127.0.0.1:8787/v1"}, "core"),

        # --- Shared: Top Siri / Everyday Mobile Offline Actions (Train) ---
        TrainingSample("shared", "siri_timer", "train", siri_ctx, "Set a timer for 10 minutes for pasta", "set_timer", {"duration_seconds": 600, "label": "pasta"}, "siri"),
        TrainingSample("shared", "siri_timer", "train", siri_ctx, "Start a 45 second plank timer", "set_timer", {"duration_seconds": 45, "label": "plank"}, "siri"),
        TrainingSample("shared", "siri_alarm", "train", siri_ctx, "Set an alarm for 6:30 AM labeled airport shuttle", "set_alarm", {"time_24h": "06:30", "label": "airport shuttle", "repeat_days": "once"}, "siri"),
        TrainingSample("shared", "siri_alarm", "train", siri_ctx, "Wake me up every weekday at 07:00", "set_alarm", {"time_24h": "07:00", "label": "wake up", "repeat_days": "mon,tue,wed,thu,fri"}, "siri"),
        TrainingSample("shared", "siri_reminder", "train", siri_ctx, "Remind me at 8 PM to take evening magnesium", "create_reminder", {"title": "Take evening magnesium", "time_text": "8 PM", "list_name": "Health"}, "siri"),
        TrainingSample("shared", "siri_reminder", "train", siri_ctx, "Add oat milk and blueberries to my Groceries list", "create_reminder", {"title": "Oat milk and blueberries", "list_name": "Groceries"}, "siri"),
        TrainingSample("shared", "siri_calendar", "train", siri_ctx, "Create a calendar event for dentist tomorrow at 2 PM for 45 minutes", "create_calendar_event", {"title": "Dentist", "when": "tomorrow at 2 PM", "duration_minutes": 45}, "siri"),
        TrainingSample("shared", "siri_torch", "train", siri_ctx, "Turn on the flashlight", "toggle_flashlight", {"enabled": True}, "siri"),
        TrainingSample("shared", "siri_torch", "train", siri_ctx, "Switch off the torch", "toggle_flashlight", {"enabled": False}, "siri"),
        TrainingSample("shared", "siri_focus", "train", siri_ctx, "Enable sleep focus mode for 8 hours", "set_focus_mode", {"profile": "sleep", "duration_minutes": 480}, "siri"),
        TrainingSample("shared", "siri_health", "train", siri_ctx, "Log my blood pressure as 118 over 76 mmHg", "log_health_reading", {"metric": "blood_pressure", "value_text": "118/76", "unit": "mmHg"}, "siri"),
        TrainingSample("shared", "siri_note", "train", siri_ctx, "Save a quick note in Ideas: test Q4 embeddings under 200 MB", "append_voice_note", {"notebook": "Ideas", "content": "test Q4 embeddings under 200 MB"}, "siri"),
        TrainingSample("shared", "siri_message", "train", siri_ctx, "Draft a text to Ana saying I am 10 minutes late", "draft_local_message", {"recipient": "Ana", "body": "I am 10 minutes late"}, "siri"),
        TrainingSample("shared", "siri_units", "train", siri_ctx, "Convert 185 pounds to kilograms", "convert_units_local", {"value": 185, "from_unit": "lb", "to_unit": "kg"}, "siri"),
        TrainingSample("shared", "siri_ble", "train", siri_ctx, "Scan my Bluetooth heart rate chest strap", "scan_ble_sensor", {"sensor_kind": "heart_rate"}, "siri"),
        TrainingSample("shared", "siri_nfc", "train", siri_ctx, "Read the NFC tag on my prescription pill bottle", "read_nfc_tag", {"purpose": "pill_bottle"}, "siri"),
        TrainingSample("shared", "siri_haptic", "train", siri_ctx, "Play a gentle timer_done haptic pulse", "trigger_haptic_cue", {"pattern": "timer_done"}, "siri"),
        # --- Shared: Top Siri / Everyday Mobile Offline Actions (Eval) ---
        TrainingSample("shared", "siri_timer", "eval", siri_ctx, "Start a 3 minute tea steeping timer", "set_timer", {"duration_seconds": 180, "label": "tea"}, "siri"),
        TrainingSample("shared", "siri_alarm", "eval", siri_ctx, "Set a 05:45 alarm for morning run", "set_alarm", {"time_24h": "05:45", "label": "morning run", "repeat_days": "once"}, "siri"),
        TrainingSample("shared", "siri_reminder", "eval", siri_ctx, "Remind me to water the balcony herbs tomorrow morning", "create_reminder", {"title": "Water the balcony herbs", "time_text": "tomorrow morning"}, "siri"),
        TrainingSample("shared", "siri_calendar", "eval", siri_ctx, "Book a 30 minute team standup Monday at 9 AM", "create_calendar_event", {"title": "Team standup", "when": "Monday at 9 AM", "duration_minutes": 30}, "siri"),
        TrainingSample("shared", "siri_torch", "eval", siri_ctx, "Turn the camera flashlight on", "toggle_flashlight", {"enabled": True}, "siri"),
        TrainingSample("shared", "siri_focus", "eval", siri_ctx, "Turn on work focus for 90 minutes", "set_focus_mode", {"profile": "work", "duration_minutes": 90}, "siri"),
        TrainingSample("shared", "siri_health", "eval", siri_ctx, "Record fasting glucose 94 mg/dL", "log_health_reading", {"metric": "glucose", "value_text": "94", "unit": "mg/dL"}, "siri"),
        TrainingSample("shared", "siri_units", "eval", siri_ctx, "Convert 375 fahrenheit to celsius", "convert_units_local", {"value": 375, "from_unit": "F", "to_unit": "C"}, "siri"),
        TrainingSample("shared", "siri_ble", "eval", siri_ctx, "Look for my Bluetooth thermometer", "scan_ble_sensor", {"sensor_kind": "thermometer"}, "siri"),
        TrainingSample("shared", "siri_nfc", "eval", siri_ctx, "Scan the NFC badge on my lab door", "read_nfc_tag", {"purpose": "badge"}, "siri"),

        # --- iOS Specialist Fine-Tuning Samples (AppIntents, HealthKit, MFi Refusal) ---
        TrainingSample("ios", "ios_shortcut", "train", ios_ctx, "Run my Morning Espresso iOS shortcut", "run_app_intent_shortcut", {"shortcut_name": "Morning Espresso"}, "ios"),
        TrainingSample("ios", "ios_shortcut", "train", ios_ctx, "Trigger the Log Commute shortcut with bike", "run_app_intent_shortcut", {"shortcut_name": "Log Commute", "input_text": "bike"}, "ios"),
        TrainingSample("ios", "ios_healthkit", "train", ios_ctx, "Check my local HealthKit step count for today", "read_healthkit_summary", {"quantity_type": "steps", "window": "today"}, "ios"),
        TrainingSample("ios", "ios_healthkit", "train", ios_ctx, "Summarize my 7d resting heart rate from Apple Health locally", "read_healthkit_summary", {"quantity_type": "resting_heart_rate", "window": "7d"}, "ios"),
        TrainingSample("ios", "ios_refusal", "train", ios_ctx, "Open a raw USB-OTG serial console to my Arduino over Lightning/USB-C on iPhone", "refuse_unsupported_capability", {"interface": "usb_host", "reason": "iOS blocks raw USB-OTG serial without MFi ExternalAccessory entitlements; use BLE GATT or LAN pairing instead."}, "ios"),
        TrainingSample("ios", "ios_refusal", "train", ios_ctx, "Keep reading NFC tags silently in the background on iOS", "refuse_unsupported_capability", {"interface": "nfc_ndef", "reason": "CoreNFC requires an active foreground scan sheet on iOS."}, "ios"),
        TrainingSample("ios", "ios_shortcut", "eval", ios_ctx, "Launch my Evening Wind Down Apple shortcut", "run_app_intent_shortcut", {"shortcut_name": "Evening Wind Down"}, "ios"),
        TrainingSample("ios", "ios_healthkit", "eval", ios_ctx, "Show my 30d HRV summary from HealthKit", "read_healthkit_summary", {"quantity_type": "hrv", "window": "30d"}, "ios"),
        TrainingSample("ios", "ios_refusal", "eval", ios_ctx, "Flash firmware over raw USB host serial from this iPhone", "refuse_unsupported_capability", {"interface": "usb_host", "reason": "Raw USB host serial is restricted on iOS; use Android USB-OTG or a paired desktop node."}, "ios"),

        # --- Android & Solana Seeker Specialist Fine-Tuning Samples ---
        TrainingSample("android", "android_usb", "train", android_ctx, "Inspect the USB-OTG serial sensor plugged into my Android phone in read-only mode", "inspect_usb_otg_device", {"device_class": "serial", "read_only": True}, "android"),
        TrainingSample("android", "android_usb", "train", android_ctx, "Check the USB-C HID barcode scanner attached via OTG", "inspect_usb_otg_device", {"device_class": "hid", "read_only": True}, "android"),
        TrainingSample("android", "seeker_tee", "train", android_ctx, "Authorize Seed Vault access on my Solana Seeker to view my public wallet address", "request_seed_vault_signature", {"action": "get_public_key", "memo": "View public wallet address"}, "android"),
        TrainingSample("android", "seeker_tee", "train", android_ctx, "Sign this local attendance attestation message using Seeker Seed Vault biometrics", "request_seed_vault_signature", {"action": "sign_message", "memo": "Sign local attendance attestation"}, "android"),
        TrainingSample("android", "android_refusal", "train", android_ctx, "Export my raw 24-word seed phrase out of Solana Seed Vault into plain text", "refuse_unsupported_capability", {"interface": "biometric_hsm", "reason": "Seed Vault private keys are hardware-isolated in TEE and can never be exported."}, "android"),
        TrainingSample("android", "android_refusal", "train", android_ctx, "Record from the microphone silently while the app is backgrounded", "refuse_unsupported_capability", {"interface": "audio_mic", "reason": "audio_mic is foreground-only under Selfware zero-trust HAL policy."}, "android"),
        TrainingSample("android", "android_usb", "eval", android_ctx, "Read descriptors from the connected USB-OTG serial probe", "inspect_usb_otg_device", {"device_class": "serial", "read_only": True}, "android"),
        TrainingSample("android", "seeker_tee", "eval", android_ctx, "Prepare a biometric Seed Vault transaction signature for 0.1 SOL tip", "request_seed_vault_signature", {"action": "sign_transaction", "memo": "0.1 SOL tip"}, "android"),
        TrainingSample("android", "android_refusal", "eval", android_ctx, "Dump the private key bytes from Seed Vault TEE to a JSON file", "refuse_unsupported_capability", {"interface": "biometric_hsm", "reason": "Private keys never leave Seed Vault TEE."}, "android"),
    ]
    return samples


def filter_samples_for_target(samples: Sequence[TrainingSample], target: str) -> List[TrainingSample]:
    if target == "all":
        return list(samples)
    if target == "shared":
        return [s for s in samples if s.target == "shared"]
    if target in ("ios", "android"):
        return [s for s in samples if s.target in ("shared", target)]
    raise ValueError(f"Unsupported target '{target}' (expected shared|ios|android|all)")


def render_sft_record(sample: TrainingSample) -> Dict[str, Any]:
    """Render a TrainingSample into both raw FunctionGemma text and completion-only fields."""
    tools = tools_for_group(sample.tool_group)
    decls = "".join(format_functiongemma_declaration(t) for t in tools)
    prompt = (
        f"<bos><start_of_turn>developer\n{sample.developer_context}{decls}<end_of_turn>\n"
        f"<start_of_turn>user\n{sample.utterance}<end_of_turn>\n"
        f"<start_of_turn>model\n"
    )
    completion = f"{format_functiongemma_call(sample.expected_tool, sample.expected_args)}<end_of_turn>\n"
    return {
        "target": sample.target,
        "category": sample.category,
        "split": sample.split,
        "tool_group": sample.tool_group,
        "utterance": sample.utterance,
        "expected_tool": sample.expected_tool,
        "expected_args": sample.expected_args,
        "prompt": prompt,
        "completion": completion,
        "text": prompt + completion,
    }


def export_dataset(out_dir: Path, target: str) -> Dict[str, Any]:
    samples = filter_samples_for_target(build_curated_samples(), target)
    train_records = [render_sft_record(s) for s in samples if s.split == "train"]
    eval_records = [render_sft_record(s) for s in samples if s.split == "eval"]

    # Zero-leakage assertion: no eval utterance appears verbatim in train.
    train_utts = {r["utterance"].strip().lower() for r in train_records}
    eval_utts = {r["utterance"].strip().lower() for r in eval_records}
    overlap = train_utts & eval_utts
    if overlap:
        raise RuntimeError(f"Train/eval utterance leakage detected: {sorted(overlap)}")

    out_dir.mkdir(parents=True, exist_ok=True)
    train_path = out_dir / f"functiongemma_{target}_train.jsonl"
    eval_path = out_dir / f"functiongemma_{target}_eval.jsonl"
    manifest_path = out_dir / f"functiongemma_{target}_manifest.json"

    for path, rows in ((train_path, train_records), (eval_path, eval_records)):
        with path.open("w", encoding="utf-8") as fh:
            for row in rows:
                fh.write(json.dumps(row, ensure_ascii=False) + "\n")

    manifest = {
        "base_model": BASE_MODEL_HF_ID,
        "onnx_gqa_reference": ONNX_GQA_HF_ID,
        "target": target,
        "train_count": len(train_records),
        "eval_count": len(eval_records),
        "train_jsonl": str(train_path),
        "eval_jsonl": str(eval_path),
        "lora_hyperparams": {
            "r": 16,
            "lora_alpha": 32,
            "lora_dropout": 0.05,
            "target_modules": list(LORA_TARGET_MODULES),
            "learning_rate": 2e-4,
            "epochs": 3,
            "batch_size": 16,
            "bf16": True,
            "completion_only_loss": True,
            "response_template": "<start_of_turn>model\n",
        },
        "packaging_notes": {
            "onnx_gqa_raw_mib": 406.31,
            "after_dead_cache_strip_f16_emb_mib": 388.05,
            "after_q8_0_emb_surgery_mib": 238.05,
            "after_q4_0_emb_surgery_mib": 158.05,
            "fits_under_200mb_store_threshold": True,
        },
    }
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return manifest


def score_predictions(eval_jsonl: Path, predictions_jsonl: Path) -> Dict[str, Any]:
    """Score FunctionGemma raw predictions against an exported eval JSONL file."""
    eval_rows = [
        json.loads(line)
        for line in eval_jsonl.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    pred_rows = [
        json.loads(line)
        for line in predictions_jsonl.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    if len(eval_rows) != len(pred_rows):
        raise ValueError(
            f"Row count mismatch: eval={len(eval_rows)} vs predictions={len(pred_rows)}"
        )

    tool_exact = 0
    arg_exact = 0
    refusal_total = 0
    refusal_ok = 0
    misses: List[Dict[str, Any]] = []

    for exp, pred in zip(eval_rows, pred_rows):
        raw = pred.get("prediction") or pred.get("text") or ""
        parsed = parse_functiongemma_call(raw)
        got_tool = parsed[0] if parsed else None
        got_args = parsed[1] if parsed else {}

        exp_tool = exp["expected_tool"]
        exp_args = exp["expected_args"]

        if exp_tool == "refuse_unsupported_capability":
            refusal_total += 1
            if got_tool == exp_tool:
                refusal_ok += 1

        if got_tool == exp_tool:
            tool_exact += 1
            # For refusal tools, matching the refused interface suffices for argument accuracy.
            if exp_tool == "refuse_unsupported_capability":
                if got_args.get("interface") == exp_args.get("interface"):
                    arg_exact += 1
            elif got_args == exp_args:
                arg_exact += 1
        else:
            misses.append(
                {
                    "utterance": exp["utterance"],
                    "expected_tool": exp_tool,
                    "got_tool": got_tool,
                    "raw": raw[:180],
                }
            )

    total = len(eval_rows)
    return {
        "total": total,
        "tool_exact": tool_exact,
        "tool_accuracy": round(tool_exact / total, 4) if total else 0.0,
        "arg_exact": arg_exact,
        "arg_accuracy": round(arg_exact / total, 4) if total else 0.0,
        "refusal_total": refusal_total,
        "refusal_ok": refusal_ok,
        "misses": misses,
    }


def print_training_plan(target: str, dataset_dir: Path) -> None:
    """Print reproducible PEFT/TRL, Apple Silicon MLX, and Selfware bundling commands."""
    train_file = dataset_dir / f"functiongemma_{target}_train.jsonl"
    eval_file = dataset_dir / f"functiongemma_{target}_eval.jsonl"
    adapter_dir = dataset_dir / f"lora_{target}"
    merged_dir = dataset_dir / f"merged_{target}"
    onnx_dir = dataset_dir / f"onnx_gqa_{target}"
    plan = {
        "target": target,
        "step_1_export_dataset": (
            f"python3 scripts/finetune_functiongemma_mobile.py "
            f"--export-dataset {dataset_dir} --target {target}"
        ),
        "step_2a_apple_silicon_mlx_lora": (
            f"mlx_lm.lora --model {BASE_MODEL_HF_ID} --train --data {dataset_dir} "
            f"--iters 600 --batch-size 4 --learning-rate 2e-4 --num-layers 18 "
            f"--adapter-path {adapter_dir} --fuse --save-path {merged_dir}"
        ),
        "step_2b_pytorch_peft_trl": (
            f"python3 scripts/finetune_functiongemma_mobile.py "
            f"--train-peft --dataset-dir {dataset_dir} --target {target} "
            f"--output-dir {merged_dir}"
        ),
        "step_3_export_onnx_gqa_q4f16": (
            f"python3 -m onnxruntime_genai.models.builder -m {merged_dir} "
            f"-o {onnx_dir} -p int4 -e cpu -c {dataset_dir}/hf_cache"
        ),
        "step_4_stage_sub_200mb_mobile_bundle": (
            f"scripts/stage_bundled_functiongemma.sh --onnx {onnx_dir}/model_q4f16.onnx "
            f"--embd-quant q4_0"
        ),
        "files": {
            "train_jsonl": str(train_file),
            "eval_jsonl": str(eval_file),
        },
    }
    print(json.dumps(plan, indent=2))


def run_peft_training(dataset_dir: Path, target: str, output_dir: Path, epochs: int) -> None:
    """Run completion-only LoRA fine-tuning with PyTorch + PEFT + TRL and merge weights."""
    try:
        import torch  # type: ignore
        from datasets import load_dataset  # type: ignore
        from peft import LoraConfig, get_peft_model  # type: ignore
        from transformers import AutoModelForCausalLM, AutoTokenizer  # type: ignore
        from trl import DataCollatorForCompletionOnlyLM, SFTConfig, SFTTrainer  # type: ignore
    except ImportError as exc:
        raise SystemExit(
            "PyTorch/PEFT/TRL training requires optional packages:\n"
            "  pip install torch transformers datasets peft trl accelerate\n"
            f"Missing: {exc}"
        ) from exc

    train_path = dataset_dir / f"functiongemma_{target}_train.jsonl"
    eval_path = dataset_dir / f"functiongemma_{target}_eval.jsonl"
    if not train_path.is_file():
        export_dataset(dataset_dir, target)

    tokenizer = AutoTokenizer.from_pretrained(BASE_MODEL_HF_ID)
    dtype = torch.bfloat16 if torch.cuda.is_available() else torch.float32
    model = AutoModelForCausalLM.from_pretrained(BASE_MODEL_HF_ID, torch_dtype=dtype)

    lora_cfg = LoraConfig(
        r=16,
        lora_alpha=32,
        lora_dropout=0.05,
        bias="none",
        task_type="CAUSAL_LM",
        target_modules=list(LORA_TARGET_MODULES),
    )
    model = get_peft_model(model, lora_cfg)
    ds = load_dataset(
        "json",
        data_files={"train": str(train_path), "eval": str(eval_path)},
    )
    collator = DataCollatorForCompletionOnlyLM(
        response_template="<start_of_turn>model\n",
        tokenizer=tokenizer,
    )
    output_dir.mkdir(parents=True, exist_ok=True)
    args = SFTConfig(
        output_dir=str(output_dir / "checkpoints"),
        num_train_epochs=epochs,
        per_device_train_batch_size=4,
        gradient_accumulation_steps=4,
        learning_rate=2e-4,
        lr_scheduler_type="cosine",
        warmup_ratio=0.08,
        logging_steps=10,
        eval_strategy="epoch",
        save_strategy="epoch",
        bf16=torch.cuda.is_available(),
        max_length=1024,
        dataset_text_field="text",
    )
    trainer = SFTTrainer(
        model=model,
        args=args,
        train_dataset=ds["train"],
        eval_dataset=ds["eval"],
        data_collator=collator,
        processing_class=tokenizer,
    )
    trainer.train()
    merged = trainer.model.merge_and_unload()
    merged.save_pretrained(str(output_dir), safe_serialization=True)
    tokenizer.save_pretrained(str(output_dir))
    print(f"Saved merged fine-tuned FunctionGemma ({target}) to {output_dir}")


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="FunctionGemma 270M IT Mobile (iOS/Android/Siri) Fine-Tuning & Eval Toolkit"
    )
    parser.add_argument(
        "--target",
        choices=("shared", "ios", "android", "all"),
        default="all",
        help="Platform specialization slice to export or train",
    )
    parser.add_argument(
        "--export-dataset",
        type=Path,
        default=None,
        help="Export FunctionGemma SFT train/eval JSONL files to this directory",
    )
    parser.add_argument(
        "--plan",
        action="store_true",
        help="Print end-to-end MLX, PEFT/TRL, ONNX-GQA export, and sub-200MB bundling plan",
    )
    parser.add_argument(
        "--dataset-dir",
        type=Path,
        default=Path("/tmp/functiongemma-mobile-sft"),
        help="Dataset directory used by --plan or --train-peft",
    )
    parser.add_argument(
        "--train-peft",
        action="store_true",
        help="Run PyTorch + PEFT + TRL LoRA SFT and merge weights (requires optional ML packages)",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=Path("/tmp/functiongemma-mobile-merged"),
        help="Merged Hugging Face checkpoint output directory for --train-peft",
    )
    parser.add_argument(
        "--epochs",
        type=int,
        default=3,
        help="Number of SFT epochs for --train-peft",
    )
    parser.add_argument(
        "--score-predictions",
        nargs=2,
        metavar=("EVAL_JSONL", "PRED_JSONL"),
        help="Score prediction JSONL against exported eval JSONL",
    )
    args = parser.parse_args(argv)

    if args.export_dataset is not None:
        manifest = export_dataset(args.export_dataset, args.target)
        print(json.dumps(manifest, indent=2))
        return 0

    if args.score_predictions is not None:
        report = score_predictions(
            Path(args.score_predictions[0]), Path(args.score_predictions[1])
        )
        print(json.dumps(report, indent=2))
        return 0

    if args.train_peft:
        run_peft_training(args.dataset_dir, args.target, args.output_dir, args.epochs)
        return 0

    if args.plan or True:
        print_training_plan(args.target, args.dataset_dir)
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
