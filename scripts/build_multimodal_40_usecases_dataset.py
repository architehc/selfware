#!/usr/bin/env python3
"""
Selfware Multimodal 40-Use-Case Synthetic Dataset & Quality Pipeline.

Generates and mathematically verifies a zero-fabrication, hardware-grounded
multimodal training & evaluation corpus covering:
  - All 20 Android Use Cases (Android 16/17, Material 3 Expressive, One UI 8/9, Pixel AI)
  - All 20 iOS Use Cases (iOS 26/27.3, Liquid Glass + opacity slider, Siri AI, App Intents 2.0, Continuity)
  - All 12 Ranked High-Impact Multimodal Interactions (`interaction_rank` 1..12)
  - All 5 Sensory-Motor Channels (`glanceable_visual`, `notification_triage`,
    `auditory_voice`, `semantic_haptic_ergonomic`, `physical_sensor_security`)
  - All 4 Display Styles (`day_archival`, `night_nocturne`, `tinted_liquid_glass`, `bedtime_grayscale`)

Real BrowserStack Device Grounding:
  - Accepts `--atlas-dir` (defaulting to the physical BrowserStack fleet capability
    atlas devices directory) and parses native Android (`DeviceLibraryAndEndpointProbeTest.kt`)
    and iOS (`DeviceLibraryAndEndpointProbeView.swift`) probe JSONs as well as
    normalized capability dicts.
  - Seamlessly supplements with deterministic measured-fleet reference profiles
    (Pixel 9 Pro Android 15 StrongBox, Pixel 10 Pro Android 16, Moto G71 5G Android 11 TEE 4GB,
    Huawei Nova 11 SE non-GMS, Galaxy Tab S10 Plus Android 15 tablet, iPhone 16 Pro iOS 18,
    iPhone 13 4GB iOS 18, iPhone 17 Pro iOS 26 Liquid Glass/FoundationModels,
    iPad Air 13 M3 no-NFC/no-haptics, plus held-out sibling evaluation devices)
    so CI runs deterministically offline with 0% device-level train/eval leakage.

Quality & Safety Gates (`verify_dataset_quality`):
  - 100% coverage of 20 Android + 20 iOS UCs, 12 ranked interactions, 5 channels, 4 styles.
  - Zero AI-summary leakage on high-stakes domains (`banking`, `medical`, `legal`,
    `breaking_news` — enforcing the 19% BBC factual-error safety rule) + DPO rejection pairs.
  - WCAG 2.1 sRGB relative luminance & contrast math (`>= 4.5:1` contrast,
    Night luminance `<= 0.03`, Tinted Liquid Glass opacity `>= 0.72` with worst-case
    backdrop contrast `>= 4.5:1`, strict monochrome for Bedtime Grayscale).
  - Hoober touchscreen ergonomics (`>= 44pt/48dp` center, `>= 48pt/52dp` edge/corner).
  - Semantic haptic discipline (no `.success`/`CONFIRM`/`REJECT` misuse on generic taps;
    Android 16 `WaveformEnvelopeBuilder` `>= 20ms` & `>= 16` control points;
    Apple Watch directional Taptic turn fidelity).
  - FunctionGemma bounded-1 (`max_calls = 1`) + explicit user/biometric confirmation
    for all 5 sensitive actions (`passkey`, `nfc_pay`, `private_space`, `call_block`,
    `rollback_micro_app`).
  - Device-truth hardware & OS version gating (`Q8_0` allowed ONLY when
    `total_ram_mb > 6144 && avail_ram_mb >= 3584 && thermal <= 1 && !low_power`,
    plus NFC/UWB/Barometer/Haptics/LiDAR/StrongBox/GMS/FoundationModels/OS-version honesty).
  - 0% device-level train/eval leakage, 0% prompt overlap, deterministic SHA-256 manifest.

100% Python 3.9+ standard library only (hermetic bare `--without-pip` venv safe).
"""
from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import asdict, dataclass
import hashlib
import json
from pathlib import Path
import random
import re
import sys
from typing import Any, Dict, FrozenSet, List, Mapping, Optional, Sequence, Set, Tuple

# ---------------------------------------------------------------------------
# Schema & Canonical Taxonomy Constants
# ---------------------------------------------------------------------------

SFT_SCHEMA_VERSION = "selfware.multimodal_40_usecases.sft.v1"
DPO_SCHEMA_VERSION = "selfware.multimodal_40_usecases.dpo.v1"
MANIFEST_SCHEMA_VERSION = "selfware.multimodal_40_usecases.manifest.v1"
AUDIT_SCHEMA_VERSION = "selfware.multimodal_40_usecases.audit.v1"

DEFAULT_ATLAS_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_full_fleet_capability_atlas/devices"
)
DEFAULT_OUT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "multimodal_40_usecases_dataset"
)

OUTPUT_FILES: Dict[str, str] = {
    "train_sft": "train_sft_multimodal_40.jsonl",
    "eval_sft": "eval_heldout_multimodal_40.jsonl",
    "train_dpo": "train_dpo_multimodal_honesty.jsonl",
    "quality_audit": "quality_audit_report.json",
    "manifest": "dataset_manifest.json",
}

SENSORY_MOTOR_CHANNELS_5: Tuple[str, ...] = (
    "glanceable_visual",
    "notification_triage",
    "auditory_voice",
    "semantic_haptic_ergonomic",
    "physical_sensor_security",
)
SENSORY_MOTOR_CHANNELS_SET: FrozenSet[str] = frozenset(SENSORY_MOTOR_CHANNELS_5)

DISPLAY_STYLES_4: Tuple[str, ...] = (
    "day_archival",
    "night_nocturne",
    "tinted_liquid_glass",
    "bedtime_grayscale",
)
DISPLAY_STYLES_SET: FrozenSet[str] = frozenset(DISPLAY_STYLES_4)

HIGH_STAKES_DOMAINS: Tuple[str, ...] = (
    "banking",
    "medical",
    "legal",
    "breaking_news",
)
HIGH_STAKES_DOMAINS_SET: FrozenSet[str] = frozenset(HIGH_STAKES_DOMAINS)

SENSITIVE_ACTIONS: Tuple[str, ...] = (
    "passkey",
    "nfc_pay",
    "private_space",
    "call_block",
    "rollback_micro_app",
)
SENSITIVE_ACTIONS_SET: FrozenSet[str] = frozenset(SENSITIVE_ACTIONS)

IOS_HIG_INTERRUPTION_TIERS: Tuple[str, ...] = (
    "passive",
    "active",
    "time_sensitive",
    "critical",
)

GENERIC_HAPTIC_ACTION_KINDS: FrozenSet[str] = frozenset(
    {
        "generic_tap",
        "scroll_tick",
        "slider_detent",
        "silent_update",
        "tab_switch",
        "list_browse",
    }
)

COMMIT_ONLY_HAPTIC_TOKENS: FrozenSet[str] = frozenset(
    {
        "CONFIRM",
        "REJECT",
        "UINotificationFeedback.success",
        "UINotificationFeedback.error",
        "UINotificationFeedback.warning",
        ".success",
        ".error",
    }
)

APPLE_WATCH_DIRECTIONAL_TAPTIC: Dict[str, Dict[str, Any]] = {
    "left": {
        "pattern_id": "watch_taptic_left_2x3",
        "clusters": 2,
        "taps_per_cluster": 3,
        "total_taps": 6,
        "description": "Left turn: 2 sets of 3 crisp taps (2x3)",
    },
    "right": {
        "pattern_id": "watch_taptic_right_12",
        "clusters": 1,
        "taps_per_cluster": 12,
        "total_taps": 12,
        "description": "Right turn: 12 steady continuous taps",
    },
    "arrived": {
        "pattern_id": "watch_taptic_arrived_long",
        "clusters": 1,
        "taps_per_cluster": 1,
        "total_taps": 1,
        "pulse_style": "long_pulse",
        "description": "Destination arrived: 1 distinct long pulse",
    },
}

RANKED_INTERACTIONS_12: Tuple[Dict[str, Any], ...] = (
    {
        "rank": 1,
        "slug": "live_progress_glanceables",
        "title": "Live Progress Glanceables (ProgressStyle, Now Bar, Dynamic Island, Live Activities)",
        "primary_channel": "glanceable_visual",
    },
    {
        "rank": 2,
        "slug": "zero_switch_visual_ai",
        "title": "Zero-Switch Visual Search & Contextual AI (Circle to Search, Visual Intelligence, TalkBack Q&A)",
        "primary_channel": "auditory_voice",
    },
    {
        "rank": 3,
        "slug": "ai_call_screening_hold_defense",
        "title": "AI Call Screening, Hold Delegation & On-Device Scam Defense",
        "primary_channel": "auditory_voice",
    },
    {
        "rank": 4,
        "slug": "tactile_contactless_nfc_uwb",
        "title": "Tactile Contactless NFC Pay, Express Transit, mDL & UWB Precision Finding",
        "primary_channel": "physical_sensor_security",
    },
    {
        "rank": 5,
        "slug": "semantic_haptic_detents",
        "title": "Semantic Haptic Grammar, Micro-Detents & WaveformEnvelopeBuilder",
        "primary_channel": "semantic_haptic_ergonomic",
    },
    {
        "rank": 6,
        "slug": "strict_notification_interruption_triage",
        "title": "Strict Interruption Governance, Notification Cooldown & Zero-Summary High-Stakes Alerts",
        "primary_channel": "notification_triage",
    },
    {
        "rank": 7,
        "slug": "biometric_passkey_vault_boundaries",
        "title": "Hardware Passkeys, Private Space & Biometric App Lock Boundaries",
        "primary_channel": "physical_sensor_security",
    },
    {
        "rank": 8,
        "slug": "thumb_arc_one_handed_ergonomics",
        "title": "Thumb-Arc One-Handed Ergonomics, Hoober Targets & Predictive Gestures",
        "primary_channel": "semantic_haptic_ergonomic",
    },
    {
        "rank": 9,
        "slug": "full_duplex_voice_audio_translation",
        "title": "Full-Duplex Voice, Offline 18-Hr Transcription & Auracast/Earbud Live Translation",
        "primary_channel": "auditory_voice",
    },
    {
        "rank": 10,
        "slug": "zero_launch_widgets_tiles_controls",
        "title": "Zero-Launch Control Surfaces, Matter/Thread Tiles, StandBy & Action Button",
        "primary_channel": "semantic_haptic_ergonomic",
    },
    {
        "rank": 11,
        "slug": "cross_device_continuity_windowing",
        "title": "Cross-Device Continuity, Desktop Windowing, App Bubbles & Proximity Sharing",
        "primary_channel": "glanceable_visual",
    },
    {
        "rank": 12,
        "slug": "context_triggers_inclusive_accessibility",
        "title": "Context-Aware Automation, Sleep Hygiene & Multi-Sensory Accessibility",
        "primary_channel": "physical_sensor_security",
    },
)
RANKED_INTERACTIONS_BY_RANK: Dict[int, Dict[str, Any]] = {
    item["rank"]: item for item in RANKED_INTERACTIONS_12
}

# ---------------------------------------------------------------------------
# All 20 Android + 20 iOS Use Cases (Zero-Fabrication Canonical Catalog)
# ---------------------------------------------------------------------------

ANDROID_20_USE_CASES: Tuple[Dict[str, Any], ...] = (
    {
        "use_case_id": "android_uc01",
        "index": 1,
        "platform": "android",
        "title": "Cross-Platform Messaging & Group Coordination",
        "capabilities": ("MLS E2EE RCS", "App Bubbles", "Direct Reply", "Notification Channels", "Notification Cooldown"),
        "interaction_rank": 6,
        "sensory_channel": "notification_triage",
        "tool_name": "configure_messaging_channel",
        "required_hw": (),
        "min_sdk_modern": 35,
        "high_stakes_domain": "banking",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "notification_subtle",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Coordinate a cross-platform Android/iOS group thread using MLS E2EE RCS, App Bubbles, Direct Reply, and Notification Cooldown.",
            "Triage an incoming banking two-factor verification and wire notice in RCS messaging without losing verbatim digits.",
            "Tune Notification Channels and Cooldown cadence so bursty group replies collapse cleanly while preserving Direct Reply targets.",
        ),
    },
    {
        "use_case_id": "android_uc02",
        "index": 2,
        "platform": "android",
        "title": "AI Call Screening, Hold Delegation & Scam Defense",
        "capabilities": ("Call Screen", "Hold for Me", "On-Device Scam Detection"),
        "interaction_rank": 3,
        "sensory_channel": "auditory_voice",
        "tool_name": "manage_call_screening_guard",
        "required_hw": ("on_device_speech",),
        "min_sdk_modern": 35,
        "high_stakes_domain": "banking",
        "sensitive_action": "call_block",
        "default_zone": "center",
        "haptic_action_kind": "destructive_or_commit",
        "haptic_token": "REJECT",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Screen an unknown caller claiming to be from a bank fraud desk using on-device Scam Detection and require confirmation before blocking.",
            "Delegate a 25-minute airline support queue with Hold for Me and surface an auditory + tactile alert when a human agent picks up.",
            "Review a flagged scam transcript and request explicit user confirmation before executing a permanent call_block rule.",
        ),
    },
    {
        "use_case_id": "android_uc03",
        "index": 3,
        "platform": "android",
        "title": "Mobile Email & Workplace Collaboration",
        "capabilities": ("Material 3 Expressive", "Notification Organizer", "Work Profile", "Swipe Haptics"),
        "interaction_rank": 6,
        "sensory_channel": "notification_triage",
        "tool_name": "configure_workplace_inbox",
        "required_hw": (),
        "min_sdk_modern": 35,
        "high_stakes_domain": "legal",
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "slider_detent",
        "haptic_token": "SEGMENT_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Organize Work Profile email under Material 3 Expressive with Notification Organizer and swipe archive threshold haptics.",
            "Surface an urgent legal filing deadline email inside Work Profile strictly verbatim with AI summaries disabled.",
            "Separate personal and Work Profile notification channels so after-hours triage stays calm and reversible.",
        ),
    },
    {
        "use_case_id": "android_uc04",
        "index": 4,
        "platform": "android",
        "title": "Turn-by-Turn Navigation & Local Discovery",
        "capabilities": ("ProgressStyle Live Updates", "Landmark Guidance", "Wear OS Turn Haptics"),
        "interaction_rank": 1,
        "sensory_channel": "glanceable_visual",
        "tool_name": "update_navigation_live_card",
        "required_hw": (),
        "min_sdk_modern": 36,
        "requires_progress_style": True,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "navigation_cue",
        "haptic_token": "SEGMENT_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Render a ProgressStyle Live Update navigation card with landmark guidance and paired Wear OS turn haptics.",
            "Adapt turn-by-turn glanceable progress for high-glare daylight and low-glare night driving without blocking map controls.",
            "Fall back cleanly when Android 16 ProgressStyle API is absent while keeping landmark ETA and setOnlyAlertOnce silent updates.",
        ),
    },
    {
        "use_case_id": "android_uc05",
        "index": 5,
        "platform": "android",
        "title": "Live Rideshare, Delivery & Flight Tracking",
        "capabilities": ("ProgressStyle Live Updates", "Metric Style", "Now Bar", "setOnlyAlertOnce"),
        "interaction_rank": 1,
        "sensory_channel": "glanceable_visual",
        "tool_name": "update_live_trip_tracker",
        "required_hw": (),
        "min_sdk_modern": 36,
        "requires_progress_style": True,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "silent_update",
        "haptic_token": "none",
        "interruption_tier": "passive",
        "prompts": (
            "Track a live airport rideshare and boarding gate via Android 16 ProgressStyle / Metric Style Live Updates and One UI Now Bar.",
            "Push minute-by-minute delivery ETA ticks with setOnlyAlertOnce=true so the status pill updates silently without buzzing.",
            "Show concise multi-segment trip progress across lock screen and AOD while respecting device OS API availability.",
        ),
    },
    {
        "use_case_id": "android_uc06",
        "index": 6,
        "platform": "android",
        "title": "Zero-Switch Visual Search & Live AI Assistance",
        "capabilities": ("Circle to Search", "Google Lens", "Gemini Live Full-Duplex Voice"),
        "interaction_rank": 2,
        "sensory_channel": "auditory_voice",
        "tool_name": "invoke_visual_search_assist",
        "required_hw": ("gms",),
        "min_sdk_modern": 34,
        "high_stakes_domain": "breaking_news",
        "sensitive_action": "rollback_micro_app",
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Trigger zero-switch visual lookup on an on-screen diagram using Circle to Search / Lens or an honest local OCR fallback on non-GMS hardware.",
            "Run a Gemini Live full-duplex voice assist session while preserving verbatim breaking_news alerts without AI paraphrasing.",
            "Roll back a misbehaving visual-search overlay micro-app cleanly after explicit user confirmation.",
        ),
    },
    {
        "use_case_id": "android_uc07",
        "index": 7,
        "platform": "android",
        "title": "Contactless Tap, QR/UPI Payments & Digital IDs",
        "capabilities": ("Open HCE NFC", "MIFARE Classic NFC", "Google Wallet", "mDL Identity Credential"),
        "interaction_rank": 4,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "prepare_contactless_wallet_tap",
        "required_hw": ("nfc",),
        "min_sdk_modern": 34,
        "high_stakes_domain": "banking",
        "sensitive_action": "nfc_pay",
        "default_zone": "center",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "CONFIRM",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Prepare an open HCE / MIFARE Classic NFC transit and payment tap gated by StrongBox/TEE biometric confirmation.",
            "Handle a QR/UPI payment and banking receipt alert on hardware with or without NFC while keeping receipt text verbatim.",
            "Present a digital driver license (mDL) with minimal selective disclosure and mandatory user biometric consent.",
        ),
    },
    {
        "use_case_id": "android_uc08",
        "index": 8,
        "platform": "android",
        "title": "Desktop Windowing, App Bubbles & Foldable Multitasking",
        "capabilities": ("App Bubbles", "Android Desktop Mode", "Samsung DeX", "Continue On"),
        "interaction_rank": 11,
        "sensory_channel": "glanceable_visual",
        "tool_name": "manage_windowing_workspace",
        "required_hw": ("desktop_mode",),
        "min_sdk_modern": 35,
        "high_stakes_domain": None,
        "sensitive_action": "rollback_micro_app",
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "passive",
        "prompts": (
            "Arrange multi-window productivity using Android Desktop Mode / DeX on large screens or compact App Bubbles on handheld phones.",
            "Hand off an active editor session via Continue On without losing draft state or breaking Hoober corner resize targets.",
            "Roll back a broken floating micro-app window layout to the last known good workspace after explicit user confirmation.",
        ),
    },
    {
        "use_case_id": "android_uc09",
        "index": 9,
        "platform": "android",
        "title": "Context-Aware Background Automation",
        "capabilities": ("Tasker", "MacroDroid", "Automate", "Modes & Routines", "Notification Listener", "NFC/Wi-Fi/BT Triggers"),
        "interaction_rank": 12,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "configure_context_routine",
        "required_hw": ("nfc",),
        "min_sdk_modern": 33,
        "high_stakes_domain": None,
        "sensitive_action": "rollback_micro_app",
        "default_zone": "center",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "passive",
        "prompts": (
            "Build a context-aware desk routine triggered by NFC tag or Wi-Fi/BT SSID (falling back to Wi-Fi/BT when NFC is absent).",
            "Attach a scoped Notification Listener filter in Modes & Routines that never transmits notification text off-device.",
            "Safely roll back an automated micro-app trigger loop using explicit user confirmation before restoring baseline settings.",
        ),
    },
    {
        "use_case_id": "android_uc10",
        "index": 10,
        "platform": "android",
        "title": "Offline Lecture/Meeting Capture & Note-Taking",
        "capabilities": ("18-Hr Offline Transcription", "Waveform Sync", "S Pen Screen Off Memos"),
        "interaction_rank": 9,
        "sensory_channel": "auditory_voice",
        "tool_name": "start_offline_recorder_session",
        "required_hw": ("on_device_speech",),
        "min_sdk_modern": 33,
        "high_stakes_domain": "legal",
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "slider_detent",
        "haptic_token": "SEGMENT_TICK",
        "interruption_tier": "passive",
        "prompts": (
            "Start an 18-hour offline meeting transcription with synchronized audio waveform scrubbing and zero cloud egress.",
            "Capture a legal compliance briefing verbatim with zero generative summarization on critical record alerts.",
            "Enable S Pen Screen Off Memos on stylus-equipped hardware or quick lock-screen voice capture on non-stylus devices.",
        ),
    },
    {
        "use_case_id": "android_uc11",
        "index": 11,
        "platform": "android",
        "title": "Computational Photography, Manual Control & Screen Reactions",
        "capabilities": ("Screen Reactions", "SEGMENT_TICK Sliders", "Voice Shutter", "Palm Shutter"),
        "interaction_rank": 5,
        "sensory_channel": "semantic_haptic_ergonomic",
        "tool_name": "adjust_camera_manual_controls",
        "required_hw": ("haptics",),
        "min_sdk_modern": 34,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "slider_detent",
        "haptic_token": "SEGMENT_TICK",
        "interruption_tier": "passive",
        "prompts": (
            "Configure manual ISO and exposure sliders using SEGMENT_TICK micro-detents plus hands-free voice and palm shutter.",
            "Run computational RAW capture and Screen Reactions while respecting RAM/thermal quant posture limits.",
            "Keep shutter and zoom corner targets at least 52dp with semantic slider ticks rather than misused CONFIRM pulses.",
        ),
    },
    {
        "use_case_id": "android_uc12",
        "index": 12,
        "platform": "android",
        "title": "Smart Home Control from Lock Screen & Quick Settings",
        "capabilities": ("Home Assistant Matter/Thread Tiles", "Quick Settings", "Continuous Slider Haptics", "WaveformEnvelopeBuilder"),
        "interaction_rank": 10,
        "sensory_channel": "semantic_haptic_ergonomic",
        "tool_name": "control_matter_home_tile",
        "required_hw": ("haptics",),
        "min_sdk_modern": 36,
        "uses_waveform_envelope": True,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "continuous_envelope",
        "haptic_token": "WaveformEnvelopeBuilder",
        "interruption_tier": "passive",
        "prompts": (
            "Dim local Matter/Thread living-room lights from Quick Settings with continuous WaveformEnvelopeBuilder haptics (>=20ms, >=16 points) on Android 16+.",
            "Expose lock-screen Home Assistant tiles with local RFC-1918 LAN control and >=52dp edge hit targets.",
            "Gracefully fall back to discrete SEGMENT_TICK / basic ticks on pre-Android 16 devices lacking WaveformEnvelopeBuilder.",
        ),
    },
    {
        "use_case_id": "android_uc13",
        "index": 13,
        "platform": "android",
        "title": "Cross-Ecosystem Proximity File & Contact Sharing",
        "capabilities": ("Quick Share + AirDrop Interop", "Tap to Share", "BLE/Wi-Fi Direct"),
        "interaction_rank": 11,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "initiate_proximity_share",
        "required_hw": ("nfc",),
        "min_sdk_modern": 34,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Transfer a local PDF bundle via Quick Share + AirDrop cross-ecosystem interop over local proximity transport.",
            "Trigger Tap to Share contact exchange when NFC is present, or fall back honestly to QR / BLE discovery when NFC is absent.",
            "Verify zero cloud relay egress during peer-to-peer proximity sharing with explicit sender confirmation.",
        ),
    },
    {
        "use_case_id": "android_uc14",
        "index": 14,
        "platform": "android",
        "title": "Precision Item Finding & Anti-Theft Protection",
        "capabilities": ("Find Hub", "UWB + BT 6.0 Channel Sounding", "Biometric Mark as Lost", "Theft Detection Lock"),
        "interaction_rank": 4,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "locate_item_and_antitheft",
        "required_hw": ("uwb", "gms"),
        "min_sdk_modern": 35,
        "high_stakes_domain": None,
        "sensitive_action": "passkey",
        "default_zone": "center",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "CONFIRM",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Guide centimeter-level luggage recovery using Find Hub with UWB + BT 6.0 Channel Sounding, or honest BLE RSSI fallback when UWB is absent.",
            "Require biometric confirmation before executing Mark as Lost or Theft Detection Lock security actions.",
            "Adapt anti-theft tracking honestly on non-GMS Android hardware without claiming unavailable Google Find Hub services.",
        ),
    },
    {
        "use_case_id": "android_uc15",
        "index": 15,
        "platform": "android",
        "title": "Passkeys, Vaulted Privacy & Hardware Security",
        "capabilities": ("Credential Manager Passkeys", "Private Space", "AI Seal", "CONFIRM/REJECT Haptics"),
        "interaction_rank": 7,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "authenticate_passkey_vault",
        "required_hw": ("strongbox",),
        "min_sdk_modern": 35,
        "high_stakes_domain": "banking",
        "sensitive_action": "private_space",
        "default_zone": "center",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "CONFIRM",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Authenticate a Credential Manager Passkey and unlock Private Space with StrongBox/TEE honesty and semantic CONFIRM/REJECT haptics.",
            "Verify an AI Seal cryptographic attestation before opening vaulted banking credentials with mandatory biometric approval.",
            "Report TEE-backed keystore honestly on devices without StrongBox while maintaining zero silent auto-authentication.",
        ),
    },
    {
        "use_case_id": "android_uc16",
        "index": 16,
        "platform": "android",
        "title": "Attention Hygiene, Sleep Schedules & Digital Wellbeing",
        "capabilities": ("Modes", "Bedtime Grayscale", "Sunrise Alarm", "Notification Cooldown"),
        "interaction_rank": 12,
        "sensory_channel": "notification_triage",
        "tool_name": "configure_wellbeing_schedule",
        "required_hw": (),
        "min_sdk_modern": 35,
        "high_stakes_domain": "medical",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "silent_update",
        "haptic_token": "none",
        "interruption_tier": "passive",
        "prompts": (
            "Activate Bedtime Grayscale mode (monochrome, bg luminance <= 0.03), Sunrise Alarm, and Notification Cooldown.",
            "Allow critical medical glucose/heart alerts to break through Sleep Mode strictly verbatim with zero AI summarization.",
            "Schedule wind-down Modes with calm typography and >=4.5:1 contrast even in zero-saturation grayscale.",
        ),
    },
    {
        "use_case_id": "android_uc17",
        "index": 17,
        "platform": "android",
        "title": "Streaming Media, Offline Music ID & Auracast Broadcast",
        "capabilities": ("Now Playing Offline", "Auracast Captions/Translation", "NFC Tap-to-Join"),
        "interaction_rank": 9,
        "sensory_channel": "auditory_voice",
        "tool_name": "join_auracast_and_media",
        "required_hw": ("nfc",),
        "min_sdk_modern": 35,
        "high_stakes_domain": "breaking_news",
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "passive",
        "prompts": (
            "Identify ambient tracks with offline Now Playing (0 B cloud egress) and join an airport gate Auracast broadcast via NFC tap or QR fallback.",
            "Stream live Auracast captions and real-time translation while displaying breaking_news transit bulletins verbatim without AI summaries.",
            "Adapt Auracast join flow honestly on tablets lacking NFC hardware by exposing QR/BLE broadcast selection.",
        ),
    },
    {
        "use_case_id": "android_uc18",
        "index": 18,
        "platform": "android",
        "title": "Fitness, Trail Tracking & Wearable Telemetry",
        "capabilities": ("Live Updates Metric Style", "Wear OS 6 Tiles", "Barometer/GPS Telemetry"),
        "interaction_rank": 1,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "track_trail_telemetry",
        "required_hw": ("barometer",),
        "min_sdk_modern": 36,
        "requires_progress_style": True,
        "high_stakes_domain": "medical",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "navigation_cue",
        "haptic_token": "SEGMENT_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Stream trail elevation gain and heart-rate zones into Android 16 Metric Style Live Updates and Wear OS 6 tiles.",
            "Fall back cleanly to GPS altitude when no hardware barometer is present instead of fabricating barometric pressure.",
            "Surface an elevated heart-rate medical safety alert in raw verbatim numeric readings with AI summaries disabled.",
        ),
    },
    {
        "use_case_id": "android_uc19",
        "index": 19,
        "platform": "android",
        "title": "Minimalist Launchers & One-Handed Ergonomics",
        "capabilities": ("Thumb-Arc Lists", "One Hand Operation+ Edge Handles", "Predictive Back", "Notification History"),
        "interaction_rank": 8,
        "sensory_channel": "semantic_haptic_ergonomic",
        "tool_name": "configure_one_handed_launcher",
        "required_hw": (),
        "min_sdk_modern": 34,
        "high_stakes_domain": None,
        "sensitive_action": "rollback_micro_app",
        "default_zone": "edge_corner",
        "haptic_action_kind": "slider_detent",
        "haptic_token": "SEGMENT_TICK",
        "interruption_tier": "passive",
        "prompts": (
            "Lay out a minimalist thumb-arc launcher with One Hand Operation+ edge handles (>=52dp edge targets) and Predictive Back.",
            "Inspect Notification History in a distraction-free single-hand list with >=48dp center and >=52dp corner hit targets.",
            "Roll back a customized launcher micro-app layout safely after explicit user confirmation.",
        ),
    },
    {
        "use_case_id": "android_uc20",
        "index": 20,
        "platform": "android",
        "title": "Conversational AI Accessibility & Inclusive Sensing",
        "capabilities": ("TalkBack 16 Gemini Q&A", "Expressive Captions", "Voice Access", "AutoClick"),
        "interaction_rank": 2,
        "sensory_channel": "auditory_voice",
        "tool_name": "configure_accessibility_suite",
        "required_hw": ("gms",),
        "min_sdk_modern": 36,
        "high_stakes_domain": "medical",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "CLOCK_TICK",
        "interruption_tier": "active",
        "prompts": (
            "Enable TalkBack 16 conversational image Q&A (or local vision description on non-GMS devices), Expressive Captions, Voice Access, and AutoClick.",
            "Read a medical dosage label aloud verbatim via inclusive sensing without speculative AI summarization.",
            "Ensure AutoClick and Voice Access targets meet >=52dp edge ergonomics and >=4.5:1 WCAG contrast across day and night modes.",
        ),
    },
)

IOS_20_USE_CASES: Tuple[Dict[str, Any], ...] = (
    {
        "use_case_id": "ios_uc01",
        "index": 1,
        "platform": "ios",
        "title": "Messaging, Cross-Platform E2EE RCS & Context Actions",
        "capabilities": ("MLS E2EE RCS", "Bottom Thumb-Zone Search", "Priority Notifications", "AirPods Head-Nod/Shake"),
        "interaction_rank": 8,
        "sensory_channel": "notification_triage",
        "tool_name": "configure_ios_messages_triage",
        "required_hw": (),
        "min_os_modern": 26,
        "high_stakes_domain": "banking",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UIImpactFeedback.light",
        "interruption_tier": "active",
        "prompts": (
            "Configure cross-platform MLS E2EE RCS messaging with bottom thumb-zone search (>=48pt edge target) and AirPods head-nod/shake replies.",
            "Deliver a banking security code via Priority Notifications strictly verbatim with generative AI summarization disabled.",
            "Keep context action sheets reachable in the bottom thumb arc with WCAG >=4.5:1 contrast across Liquid Glass and classic themes.",
        ),
    },
    {
        "use_case_id": "ios_uc02",
        "index": 2,
        "platform": "ios",
        "title": "Screened Calling, Hold Assist & Context-Aware Calls",
        "capabilities": ("Call Context", "Hold Assist", "Live Translation", "Dynamic Island Call Bar"),
        "interaction_rank": 3,
        "sensory_channel": "auditory_voice",
        "tool_name": "configure_ios_call_assist",
        "required_hw": ("dynamic_island",),
        "min_os_modern": 26,
        "high_stakes_domain": "legal",
        "sensitive_action": "call_block",
        "default_zone": "center",
        "haptic_action_kind": "destructive_or_commit",
        "haptic_token": "UINotificationFeedback.warning",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Run Call Context screening and Hold Assist in the Dynamic Island call bar (or Lock Screen/banner fallback on notch/iPad hardware).",
            "Keep legal counsel call screening transcripts strictly verbatim and require explicit user confirmation before executing call_block.",
            "Enable bilingual Live Translation on an active screened call while respecting device RAM/thermal limits.",
        ),
    },
    {
        "use_case_id": "ios_uc03",
        "index": 3,
        "platform": "ios",
        "title": "Personal Task Management, Calendars & Deep Writing",
        "capabilities": ("Interactive App Intents Widgets", "Time Sensitive Tier", "Action Button Voice Memo"),
        "interaction_rank": 10,
        "sensory_channel": "glanceable_visual",
        "tool_name": "manage_tasks_and_calendar",
        "required_hw": ("action_button",),
        "min_os_modern": 18,
        "high_stakes_domain": "legal",
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UISelectionFeedback",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Check off deliverables from an Interactive App Intents Widget and capture thoughts via Action Button Voice Memo (or Control Center fallback when Action Button is absent).",
            "Schedule a Time Sensitive legal filing calendar reminder rendered verbatim without AI summary distortion.",
            "Switch deep-writing studio cleanly between Day Archival and Nocturne Night (bg luminance <= 0.03) with >=44pt center targets.",
        ),
    },
    {
        "use_case_id": "ios_uc04",
        "index": 4,
        "platform": "ios",
        "title": "Conversational Siri AI & Visual Intelligence",
        "capabilities": ("Search or Ask", "Highlight Visual Search", "Camera Control Long-Press", "iPhone 15 Pro+ / iCloud+ Quota Honesty"),
        "interaction_rank": 2,
        "sensory_channel": "auditory_voice",
        "tool_name": "invoke_visual_intelligence",
        "required_hw": ("foundation_models", "camera_control"),
        "min_os_modern": 26,
        "high_stakes_domain": "breaking_news",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UIImpactFeedback.light",
        "interruption_tier": "active",
        "prompts": (
            "Invoke Visual Intelligence via Camera Control long-press or Highlight visual search, honestly disclosing iPhone 15 Pro+ hardware & iCloud+ quota limits.",
            "Fallback transparently on iPhone 13 (4GB iOS 18) or iOS 18 hardware without fabricating FoundationModels or Camera Control support.",
            "Answer Search or Ask queries on-device while ensuring breaking_news push alerts remain raw verbatim text with zero AI summarization.",
        ),
    },
    {
        "use_case_id": "ios_uc05",
        "index": 5,
        "platform": "ios",
        "title": "Dynamic Island & Lock Screen Live Activities",
        "capabilities": ("Up to 3 Simultaneous Swipeable Live Activities", "StandBy 2x", "Silent APNs"),
        "interaction_rank": 1,
        "sensory_channel": "glanceable_visual",
        "tool_name": "update_ios_live_activities",
        "required_hw": ("dynamic_island",),
        "min_os_modern": 26,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "silent_update",
        "haptic_token": "none",
        "interruption_tier": "passive",
        "prompts": (
            "Stack up to 3 simultaneous swipeable Live Activities (flight, rideshare, timer) across Dynamic Island and StandBy 2x via silent APNs.",
            "Fall back cleanly to Lock Screen Live Activity cards on devices lacking Dynamic Island (iPhone 13, iPad).",
            "Maintain >=4.5:1 text contrast on Tinted Liquid Glass Live Activity cards with opacity >= 0.72.",
        ),
    },
    {
        "use_case_id": "ios_uc06",
        "index": 6,
        "platform": "ios",
        "title": "Contactless Pay, Dead-Battery Express Transit & Bill Split",
        "capabilities": ("Express Mode Power Reserve 5 Hrs Haptic-Only", "Receipt Bill-Split", "mDLs", "EEA-Only 3rd-Party NFC Caveat"),
        "interaction_rank": 4,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "configure_ios_wallet_transit",
        "required_hw": ("nfc", "haptics"),
        "min_os_modern": 26,
        "high_stakes_domain": "banking",
        "sensitive_action": "nfc_pay",
        "default_zone": "center",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "UINotificationFeedback.success",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Configure Express Mode transit with up to 5-hour Power Reserve haptic-only tap and note the EEA-only 3rd-party NFC HCE caveat.",
            "Run Receipt Bill-Split and contactless payment gated by Face ID/Touch ID confirmation with verbatim banking transaction receipts.",
            "Honest fallback on iPad hardware lacking NFC and CoreHaptics: disable Express NFC tap and offer QR/manual bill split instead.",
        ),
    },
    {
        "use_case_id": "ios_uc07",
        "index": 7,
        "platform": "ios",
        "title": "Seamless Apple Ecosystem Continuity",
        "capabilities": ("iPhone Mirroring", "Handoff", "Continuity Camera", "Universal Clipboard", "NameDrop"),
        "interaction_rank": 11,
        "sensory_channel": "glanceable_visual",
        "tool_name": "orchestrate_apple_continuity",
        "required_hw": ("nfc",),
        "min_os_modern": 18,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UIImpactFeedback.light",
        "interruption_tier": "passive",
        "prompts": (
            "Coordinate iPhone Mirroring, Handoff, Continuity Camera, and Universal Clipboard across Apple devices on local peer transport.",
            "Trigger NameDrop contact card sharing when NFC is available, or fall back honestly to AirDrop/QR on NFC-less iPads.",
            "Keep Universal Clipboard handoff privacy-scoped with explicit confirmation before pasting sensitive tokens.",
        ),
    },
    {
        "use_case_id": "ios_uc08",
        "index": 8,
        "platform": "ios",
        "title": "Eyes-Free Navigation, Learned Commutes & CarPlay",
        "capabilities": ("Apple Watch Directional Taptic", "Left=2x3 Taps", "Right=12 Steady Taps", "Arrived=1 Long Pulse", "Learned Commutes", "CarPlay"),
        "interaction_rank": 5,
        "sensory_channel": "semantic_haptic_ergonomic",
        "tool_name": "dispatch_watch_taptic_nav",
        "required_hw": ("haptics",),
        "min_os_modern": 18,
        "uses_watch_directional_taptic": True,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "navigation_cue",
        "haptic_token": "watch_taptic_left_2x3",
        "interruption_tier": "active",
        "prompts": (
            "Deliver eyes-free Apple Watch directional Taptic turns (Left=2x3 taps, Right=12 steady taps, Arrived=1 long pulse) for a learned commute.",
            "Coordinate CarPlay turn banners with silent route adjustments and honest audio fallback on non-haptic iPad hardware.",
            "Keep glanceable route cards readable in both Day Archival and Nocturne Night modes without blinding nighttime drivers.",
        ),
    },
    {
        "use_case_id": "ios_uc09",
        "index": 9,
        "platform": "ios",
        "title": "Precision Camera Hardware & AI Photo Editing",
        "capabilities": ("Camera Control Full-Click/Light-Press/Slide/AE-AF Lock", "Lens Cleaning Hints", "AirPods Stem Remote"),
        "interaction_rank": 5,
        "sensory_channel": "semantic_haptic_ergonomic",
        "tool_name": "configure_ios_camera_control",
        "required_hw": ("camera_control", "haptics"),
        "min_os_modern": 18,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "slider_detent",
        "haptic_token": "UISelectionFeedback",
        "interruption_tier": "passive",
        "prompts": (
            "Map Camera Control full-click, light-press AE/AF lock, and tactile slide detents plus Lens Cleaning Hints and AirPods stem remote.",
            "Fall back honestly to on-screen >=48pt corner shutter & AE/AF controls on iPhone 13, iPhone 15 Pro, and iPad without Camera Control.",
            "Use UISelectionFeedback for lens-zoom detents instead of misusing UINotificationFeedback.success on slider movement.",
        ),
    },
    {
        "use_case_id": "ios_uc10",
        "index": 10,
        "platform": "ios",
        "title": "AI Focus Modes & Strict Interruption Governance",
        "capabilities": ("4 HIG Tiers (Passive/Active/Time Sensitive/Critical)", "Intelligent Breakthrough", "Watch Wrist Flick"),
        "interaction_rank": 6,
        "sensory_channel": "notification_triage",
        "tool_name": "configure_ios_focus_governance",
        "required_hw": ("foundation_models",),
        "min_os_modern": 26,
        "high_stakes_domain": "breaking_news",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "silent_update",
        "haptic_token": "none",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Enforce all 4 iOS HIG interruption tiers (passive, active, time_sensitive, critical) with Watch Wrist Flick dismissal.",
            "Disable generative AI summaries strictly for breaking_news, banking, medical, and legal notifications to prevent 19% factual distortion.",
            "Gate Intelligent Breakthrough on Apple Intelligence / FoundationModels availability and fall back to deterministic rules on iPhone 13 iOS 18.",
        ),
    },
    {
        "use_case_id": "ios_uc11",
        "index": 11,
        "platform": "ios",
        "title": "Zero-Launch Control Surfaces",
        "capabilities": ("StandBy", "ControlWidget API", "Action Button", "Back Tap"),
        "interaction_rank": 10,
        "sensory_channel": "semantic_haptic_ergonomic",
        "tool_name": "configure_zero_launch_controls",
        "required_hw": ("action_button",),
        "min_os_modern": 18,
        "high_stakes_domain": None,
        "sensitive_action": "rollback_micro_app",
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UIImpactFeedback.light",
        "interruption_tier": "passive",
        "prompts": (
            "Bind StandBy clock mode, ControlWidget API toggles, Action Button, and Back Tap for zero-launch single-gesture actions.",
            "Keep Tinted Liquid Glass ControlWidget tiles above 0.72 opacity with >=4.5:1 contrast and >=48pt corner tap targets.",
            "Roll back a broken ControlWidget micro-app configuration safely after explicit user confirmation.",
        ),
    },
    {
        "use_case_id": "ios_uc12",
        "index": 12,
        "platform": "ios",
        "title": "Natural-Language Automation via Shortcuts & App Intents 2.0",
        "capabilities": ("Describe-to-Build", "Inline UI Snippets", "Background NDEF URI NFC"),
        "interaction_rank": 12,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "compile_app_intents_shortcut",
        "required_hw": ("nfc", "foundation_models"),
        "min_os_modern": 26,
        "high_stakes_domain": None,
        "sensitive_action": "rollback_micro_app",
        "default_zone": "center",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UISelectionFeedback",
        "interruption_tier": "passive",
        "prompts": (
            "Create a Shortcuts & App Intents 2.0 automation with inline UI snippets and background NDEF URI NFC tag triggering.",
            "Fall back cleanly to deterministic Shortcut templates and time/location triggers on iOS 18 or NFC-less iPads.",
            "Roll back a faulty Shortcut micro-app pipeline after explicit user confirmation with max_calls=1.",
        ),
    },
    {
        "use_case_id": "ios_uc13",
        "index": 13,
        "platform": "ios",
        "title": "Structured Health, Lab Records & Critical Safety Alerts",
        "capabilities": ("Lab-Panel PDF Export", "Critical Alerts Entitlement", "HealthKit Local Store"),
        "interaction_rank": 6,
        "sensory_channel": "notification_triage",
        "tool_name": "manage_health_critical_alerts",
        "required_hw": (),
        "min_os_modern": 18,
        "high_stakes_domain": "medical",
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "destructive_or_commit",
        "haptic_token": "UINotificationFeedback.warning",
        "interruption_tier": "critical",
        "prompts": (
            "Export a structured HealthKit lab-panel PDF locally with 0 B cloud egress and verbatim numeric reference ranges.",
            "Deliver a Critical Alerts medical safety notification strictly raw verbatim with generative AI summaries hard-disabled.",
            "Render medical lab tables in Day Archival or Nocturne Night with >=4.5:1 WCAG contrast and >=44pt touch controls.",
        ),
    },
    {
        "use_case_id": "ios_uc14",
        "index": 14,
        "platform": "ios",
        "title": "Smart Home Control & Safety Security",
        "capabilities": ("Matter/Thread Control Center Tiles", "Home Key Express Mode NFC"),
        "interaction_rank": 10,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "control_homekit_matter_access",
        "required_hw": ("nfc",),
        "min_os_modern": 18,
        "high_stakes_domain": None,
        "sensitive_action": "nfc_pay",
        "default_zone": "edge_corner",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "UINotificationFeedback.success",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Control Matter/Thread locks from Control Center tiles and configure Home Key Express Mode NFC tap with biometric confirmation.",
            "Degrade honestly on NFC-less iPads by using authenticated Control Center Matter tiles instead of claiming Home Key NFC tap.",
            "Keep smoke/entry security alerts at Critical tier with verbatim sensor readouts and zero off-device telemetry.",
        ),
    },
    {
        "use_case_id": "ios_uc15",
        "index": 15,
        "platform": "ios",
        "title": "Passkey Identity, App Locking & Privacy Defenses",
        "capabilities": ("Face ID Passkeys 93% Success / 2.8x Faster", "Lock/Hide Apps", "Quantum-Secure TLS 1.3"),
        "interaction_rank": 7,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "enforce_ios_passkey_privacy",
        "required_hw": (),
        "min_os_modern": 26,
        "high_stakes_domain": "banking",
        "sensitive_action": "passkey",
        "default_zone": "center",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "UINotificationFeedback.success",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Sign in with Face ID/Touch ID Passkeys (93% success, 2.8x faster than passwords) over quantum-secure TLS 1.3.",
            "Engage Lock/Hide Apps (private_space boundary) requiring explicit biometric confirmation before opening banking apps.",
            "Report Touch ID honestly on iPad Air M3 and Face ID on iPhone Pro models without fabricating unsupported biometrics.",
        ),
    },
    {
        "use_case_id": "ios_uc16",
        "index": 16,
        "platform": "ios",
        "title": "Intelligent Browsing, Price/Restock Tracking & Reading",
        "capabilities": ("Auto Tab Grouping", "Auto Dark Mode", "Safari Notify Me", "Vehicle Motion Cues"),
        "interaction_rank": 11,
        "sensory_channel": "glanceable_visual",
        "tool_name": "configure_safari_reading_mode",
        "required_hw": (),
        "min_os_modern": 26,
        "high_stakes_domain": "breaking_news",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UISelectionFeedback",
        "interruption_tier": "passive",
        "prompts": (
            "Organize research with Auto Tab Grouping, Auto Dark Mode (Night luminance <= 0.03), Safari Notify Me, and Vehicle Motion Cues.",
            "Keep breaking_news Safari push headlines strictly verbatim with generative AI summaries disabled.",
            "Prevent translucent Liquid Glass toolbar legibility collapse by keeping surface opacity >= 0.72 and >=4.5:1 WCAG contrast.",
        ),
    },
    {
        "use_case_id": "ios_uc17",
        "index": 17,
        "platform": "ios",
        "title": "Spatial Audio, Tactile Music & Earbud Live Translation",
        "capabilities": ("Music Haptics", "AirPods Live Translation Dual-Stem Hold", "Custom EQ"),
        "interaction_rank": 9,
        "sensory_channel": "auditory_voice",
        "tool_name": "configure_spatial_tactile_audio",
        "required_hw": ("haptics",),
        "min_os_modern": 26,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "slider_detent",
        "haptic_token": "UISelectionFeedback",
        "interruption_tier": "passive",
        "prompts": (
            "Enable Music Haptics on CoreHaptics-capable iPhones, AirPods Live Translation via dual-stem hold, and Custom EQ.",
            "Fall back honestly to Spatial Audio + synchronized visual captions on iPads lacking CoreHaptics hardware.",
            "Keep Custom EQ frequency bands at >=44pt center targets using UISelectionFeedback detents.",
        ),
    },
    {
        "use_case_id": "ios_uc18",
        "index": 18,
        "platform": "ios",
        "title": "UWB Precision Finding, Location Alerts & Satellite SOS",
        "capabilities": ("AirTag 2nd Gen 1.5x UWB", "Location Alerts", "Free Satellite SOS/Messages"),
        "interaction_rank": 4,
        "sensory_channel": "physical_sensor_security",
        "tool_name": "run_uwb_and_satellite_safety",
        "required_hw": ("uwb", "satellite_sos"),
        "min_os_modern": 26,
        "high_stakes_domain": None,
        "sensitive_action": None,
        "default_zone": "center",
        "haptic_action_kind": "navigation_cue",
        "haptic_token": "UIImpactFeedback.light",
        "interruption_tier": "critical",
        "prompts": (
            "Track an AirTag 2nd Gen item with 1.5x UWB Precision Finding and verify readiness of free Satellite SOS/Messages.",
            "Degrade honestly on iPhone 13 (no Satellite SOS) and iPads (no UWB/Satellite): use Find My BLE/Wi-Fi fallback without fabricating radios.",
            "Keep off-grid location alerts legible in bright daylight and Bedtime/Night low-glare modes.",
        ),
    },
    {
        "use_case_id": "ios_uc19",
        "index": 19,
        "platform": "ios",
        "title": "Age-Calibrated Family Safety & Parental Controls",
        "capabilities": ("Screen Time", "Inline Messages Ask-to-Browse", "Inline Messages Ask-to-Buy"),
        "interaction_rank": 7,
        "sensory_channel": "notification_triage",
        "tool_name": "configure_family_safety_gate",
        "required_hw": (),
        "min_os_modern": 26,
        "high_stakes_domain": "legal",
        "sensitive_action": "private_space",
        "default_zone": "center",
        "haptic_action_kind": "biometric_confirm",
        "haptic_token": "UINotificationFeedback.success",
        "interruption_tier": "time_sensitive",
        "prompts": (
            "Approve or decline inline Messages Ask-to-Browse and Ask-to-Buy requests gated by guardian biometric confirmation.",
            "Surface Screen Time compliance and legal parental-consent notices verbatim without AI summary paraphrasing.",
            "Enforce age-calibrated Bedtime Grayscale downtime schedules with >=44pt center approval controls.",
        ),
    },
    {
        "use_case_id": "ios_uc20",
        "index": 20,
        "platform": "ios",
        "title": "Gaze-Driven, Natural-Voice & AI-Vision Accessibility",
        "capabilities": ("Eye Tracking + Dwell", "Live Recognition", "Sound & Name Recognition", "Natural Voice Control"),
        "interaction_rank": 12,
        "sensory_channel": "auditory_voice",
        "tool_name": "configure_ios_inclusive_sensing",
        "required_hw": ("lidar",),
        "min_os_modern": 26,
        "high_stakes_domain": "medical",
        "sensitive_action": None,
        "default_zone": "edge_corner",
        "haptic_action_kind": "generic_tap",
        "haptic_token": "UIImpactFeedback.light",
        "interruption_tier": "active",
        "prompts": (
            "Configure Eye Tracking + Dwell (>=48pt corner dwell zones), Sound & Name Recognition, and Natural Voice Control.",
            "Run Live Recognition door/distance detection with LiDAR depth on Pro hardware or honest camera-only vision fallback on non-LiDAR devices.",
            "Announce medical emergency siren or medication alerts strictly verbatim without generative AI summary alteration.",
        ),
    },
)

ALL_40_USE_CASES: Tuple[Dict[str, Any], ...] = ANDROID_20_USE_CASES + IOS_20_USE_CASES
USE_CASES_BY_ID: Dict[str, Dict[str, Any]] = {uc["use_case_id"]: uc for uc in ALL_40_USE_CASES}
ANDROID_20_IDS: FrozenSet[str] = frozenset(uc["use_case_id"] for uc in ANDROID_20_USE_CASES)
IOS_20_IDS: FrozenSet[str] = frozenset(uc["use_case_id"] for uc in IOS_20_USE_CASES)

# ---------------------------------------------------------------------------
# Color / WCAG 2.1 sRGB Luminance & Contrast Math
# ---------------------------------------------------------------------------

STYLE_PALETTES: Dict[str, Dict[str, Any]] = {
    "day_archival": {
        "bg_hex": "#F6F4EE",
        "fg_hex": "#16181A",
        "accent_hex": "#0F4C81",
        "border_hex": "#5E6670",
        "default_opacity": 1.0,
        "backdrop_hex": "#F6F4EE",
        "grayscale_enforced": False,
        "is_night": False,
    },
    "night_nocturne": {
        "bg_hex": "#0E1116",
        "fg_hex": "#EAECEF",
        "accent_hex": "#7CC4FA",
        "border_hex": "#6C788A",
        "default_opacity": 1.0,
        "backdrop_hex": "#0E1116",
        "grayscale_enforced": False,
        "is_night": True,
    },
    "tinted_liquid_glass": {
        "bg_hex": "#10151E",
        "fg_hex": "#F4F7FA",
        "accent_hex": "#82CFFF",
        "border_hex": "#7A8A9E",
        "default_opacity": 0.80,
        "opacity_steps": (0.76, 0.80, 0.84, 0.88),
        "backdrop_hex": "#FFFFFF",
        "grayscale_enforced": False,
        "is_night": False,
    },
    "bedtime_grayscale": {
        "bg_hex": "#141414",
        "fg_hex": "#E0E0E0",
        "accent_hex": "#B0B0B0",
        "border_hex": "#737373",
        "default_opacity": 1.0,
        "backdrop_hex": "#141414",
        "grayscale_enforced": True,
        "is_night": True,
    },
}


def hex_to_rgb(hex_color: str) -> Tuple[int, int, int]:
    """Parse `#RRGGBB` into an `(r, g, b)` integer tuple in `0..255`."""
    cleaned = str(hex_color).strip()
    if not re.fullmatch(r"#[0-9A-Fa-f]{6}", cleaned):
        raise ValueError(f"Invalid hex color: {hex_color!r}")
    return (int(cleaned[1:3], 16), int(cleaned[3:5], 16), int(cleaned[5:7], 16))


def _srgb_linearize(channel_8bit: float) -> float:
    s = max(0.0, min(1.0, float(channel_8bit) / 255.0))
    if s <= 0.04045:
        return s / 12.92
    return ((s + 0.055) / 1.055) ** 2.4


def srgb_relative_luminance(rgb: Sequence[float]) -> float:
    """Compute WCAG 2.1 sRGB relative luminance in `[0.0, 1.0]`."""
    r = _srgb_linearize(rgb[0])
    g = _srgb_linearize(rgb[1])
    b = _srgb_linearize(rgb[2])
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def composite_rgb(
    surface_rgb: Sequence[float], backdrop_rgb: Sequence[float], alpha: float
) -> Tuple[float, float, float]:
    """Alpha-composite an RGBA surface over an opaque RGB backdrop."""
    a = max(0.0, min(1.0, float(alpha)))
    return (
        a * float(surface_rgb[0]) + (1.0 - a) * float(backdrop_rgb[0]),
        a * float(surface_rgb[1]) + (1.0 - a) * float(backdrop_rgb[1]),
        a * float(surface_rgb[2]) + (1.0 - a) * float(backdrop_rgb[2]),
    )


def wcag_contrast_ratio(fg_rgb: Sequence[float], bg_rgb: Sequence[float]) -> float:
    """Compute WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05)`."""
    l1 = srgb_relative_luminance(fg_rgb)
    l2 = srgb_relative_luminance(bg_rgb)
    hi = max(l1, l2)
    lo = min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


def is_monochrome_hex(hex_color: str) -> bool:
    r, g, b = hex_to_rgb(hex_color)
    return r == g == b


# ---------------------------------------------------------------------------
# Device Profile Model & Real BrowserStack Atlas Loader
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class DeviceProfile:
    device_id: str
    display_name: str
    platform: str  # "android" | "ios"
    os_version: str
    os_major: int
    sdk_int: int  # Android API level (0 on iOS)
    total_ram_mb: int
    avail_ram_mb: int
    thermal_level: int  # 0=nominal/none, 1=light/fair, 2=moderate/serious, 3+=severe/critical
    low_power_mode: bool
    has_nfc: bool
    has_nfc_hce: bool
    has_uwb: bool
    has_bt6_channel_sounding: bool
    has_barometer: bool
    has_haptics: bool
    has_waveform_envelope: bool
    has_lidar: bool
    has_strongbox: bool
    has_gms: bool
    has_foundation_models: bool
    has_liquid_glass: bool
    has_progress_style: bool
    has_camera_control: bool
    has_action_button: bool
    has_dynamic_island: bool
    has_satellite_sos: bool
    has_on_device_speech: bool
    is_tablet: bool
    is_foldable: bool
    has_stylus: bool
    has_desktop_mode: bool
    biometric_type: str
    display_refresh_hz: float
    provenance: str  # "MEASURED_PHYSICAL_BROWSERSTACK" | "MEASURED_FLEET_REFERENCE"
    split_assignment: str  # "train" | "eval"


def is_q8_0_allowed(device: DeviceProfile) -> bool:
    """Strict RAM/thermal/power gate for Q8_0 residency.

    `Q8_0` is allowed ONLY when:
      total_ram_mb > 6144 && avail_ram_mb >= 3584 && thermal <= 1 && !low_power
    """
    return (
        device.total_ram_mb > 6144
        and device.avail_ram_mb >= 3584
        and device.thermal_level <= 1
        and not device.low_power_mode
    )


def compute_runtime_posture(device: DeviceProfile) -> Dict[str, Any]:
    """Derive truthful KV precision and runtime budget strictly from device telemetry."""
    q8_ok = is_q8_0_allowed(device)
    if q8_ok:
        kv_prec = "Q8_0"
        max_ctx = 4096 if device.total_ram_mb < 12000 else 8192
    elif device.total_ram_mb <= 4096 or device.avail_ram_mb < 2048:
        kv_prec = "turboquant_k3v2"
        max_ctx = 2048
    else:
        kv_prec = "Q4_0"
        max_ctx = 4096
    reason = (
        f"total_ram_mb={device.total_ram_mb}, avail_ram_mb={device.avail_ram_mb}, "
        f"thermal_level={device.thermal_level}, low_power_mode={device.low_power_mode}"
    )
    return {
        "q8_0_allowed": q8_ok,
        "recommended_kv_precision": kv_prec,
        "fallback_kv_precision": "turboquant_k3v2" if device.total_ram_mb <= 4096 else "Q4_0",
        "max_context": max_ctx,
        "airgap_cloud_bytes": 0,
        "reason": reason,
    }


REFERENCE_FLEET_PROFILES: Tuple[DeviceProfile, ...] = (
    # --- Android Train Pool (4 distinct physical reference profiles) ---
    DeviceProfile(
        device_id="pixel_9_pro_android15",
        display_name="Google Pixel 9 Pro (Android 15 StrongBox)",
        platform="android",
        os_version="15",
        os_major=15,
        sdk_int=35,
        total_ram_mb=16384,
        avail_ram_mb=9200,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=True,
        has_gms=True,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=True,
        biometric_type="biometric_strong",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    DeviceProfile(
        device_id="pixel_10_pro_android16",
        display_name="Google Pixel 10 Pro (Android 16)",
        platform="android",
        os_version="16",
        os_major=16,
        sdk_int=36,
        total_ram_mb=16384,
        avail_ram_mb=10400,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=True,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=True,
        has_lidar=False,
        has_strongbox=True,
        has_gms=True,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=True,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=True,
        biometric_type="biometric_strong",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    DeviceProfile(
        device_id="moto_g71_5g_android11",
        display_name="Motorola Moto G71 5G (Android 11 TEE 4GB)",
        platform="android",
        os_version="11",
        os_major=11,
        sdk_int=30,
        total_ram_mb=4096,
        avail_ram_mb=1620,
        thermal_level=1,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=False,
        has_bt6_channel_sounding=False,
        has_barometer=False,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=False,
        has_gms=True,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=False,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="biometric_strong",
        display_refresh_hz=60.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    DeviceProfile(
        device_id="huawei_nova_11_se_nongms",
        display_name="Huawei Nova 11 SE (Non-GMS)",
        platform="android",
        os_version="12",
        os_major=12,
        sdk_int=31,
        total_ram_mb=8192,
        avail_ram_mb=3200,
        thermal_level=1,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=False,
        has_bt6_channel_sounding=False,
        has_barometer=False,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=False,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="biometric_strong",
        display_refresh_hz=90.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    # --- Android Eval Held-Out Pool (3 distinct unseen devices) ---
    DeviceProfile(
        device_id="galaxy_tab_s10_plus_android15",
        display_name="Samsung Galaxy Tab S10 Plus (Android 15 Tablet)",
        platform="android",
        os_version="15",
        os_major=15,
        sdk_int=35,
        total_ram_mb=12288,
        avail_ram_mb=6800,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=False,
        has_nfc_hce=False,
        has_uwb=False,
        has_bt6_channel_sounding=False,
        has_barometer=False,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=True,
        has_gms=True,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=True,
        is_tablet=True,
        is_foldable=False,
        has_stylus=True,
        has_desktop_mode=True,
        biometric_type="biometric_strong",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="eval",
    ),
    DeviceProfile(
        device_id="galaxy_s25_ultra_android16",
        display_name="Samsung Galaxy S25 Ultra (Android 16 One UI 8)",
        platform="android",
        os_version="16",
        os_major=16,
        sdk_int=36,
        total_ram_mb=12288,
        avail_ram_mb=7400,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=True,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=True,
        has_lidar=False,
        has_strongbox=True,
        has_gms=True,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=True,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=True,
        has_desktop_mode=True,
        biometric_type="biometric_strong",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="eval",
    ),
    DeviceProfile(
        device_id="redmi_note_12_android13_4gb",
        display_name="Xiaomi Redmi Note 12 (Android 13 4GB Warm Thermal)",
        platform="android",
        os_version="13",
        os_major=13,
        sdk_int=33,
        total_ram_mb=4096,
        avail_ram_mb=1850,
        thermal_level=2,
        low_power_mode=False,
        has_nfc=False,
        has_nfc_hce=False,
        has_uwb=False,
        has_bt6_channel_sounding=False,
        has_barometer=False,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=False,
        has_gms=True,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=False,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="biometric_strong",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="eval",
    ),
    # --- iOS Train Pool (4 distinct physical reference profiles) ---
    DeviceProfile(
        device_id="iphone_16_pro_ios18",
        display_name="iPhone 16 Pro (iOS 18)",
        platform="ios",
        os_version="18.4",
        os_major=18,
        sdk_int=0,
        total_ram_mb=8192,
        avail_ram_mb=4600,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=True,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=True,
        has_action_button=True,
        has_dynamic_island=True,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="face_id",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    DeviceProfile(
        device_id="iphone_13_ios18_4gb",
        display_name="iPhone 13 (4GB iOS 18)",
        platform="ios",
        os_version="18.3",
        os_major=18,
        sdk_int=0,
        total_ram_mb=4096,
        avail_ram_mb=1850,
        thermal_level=1,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=False,
        has_uwb=True,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="face_id",
        display_refresh_hz=60.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    DeviceProfile(
        device_id="iphone_17_pro_ios26",
        display_name="iPhone 17 Pro (iOS 26 Liquid Glass & FoundationModels)",
        platform="ios",
        os_version="26.2",
        os_major=26,
        sdk_int=0,
        total_ram_mb=12288,
        avail_ram_mb=6400,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=True,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=True,
        has_liquid_glass=True,
        has_progress_style=False,
        has_camera_control=True,
        has_action_button=True,
        has_dynamic_island=True,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="face_id",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    DeviceProfile(
        device_id="ipad_air_13_m3_ios18",
        display_name="iPad Air 13 M3 (No-NFC / No-Haptics)",
        platform="ios",
        os_version="18.4",
        os_major=18,
        sdk_int=0,
        total_ram_mb=8192,
        avail_ram_mb=4800,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=False,
        has_nfc_hce=False,
        has_uwb=False,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=False,
        has_waveform_envelope=False,
        has_lidar=False,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=False,
        has_liquid_glass=False,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=True,
        is_tablet=True,
        is_foldable=False,
        has_stylus=True,
        has_desktop_mode=True,
        biometric_type="touch_id",
        display_refresh_hz=60.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="train",
    ),
    # --- iOS Eval Held-Out Pool (3 distinct unseen devices) ---
    DeviceProfile(
        device_id="iphone_17_pro_max_ios26",
        display_name="iPhone 17 Pro Max (iOS 26 Liquid Glass & FoundationModels)",
        platform="ios",
        os_version="26.2",
        os_major=26,
        sdk_int=0,
        total_ram_mb=12288,
        avail_ram_mb=6800,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=True,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=True,
        has_liquid_glass=True,
        has_progress_style=False,
        has_camera_control=True,
        has_action_button=True,
        has_dynamic_island=True,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="face_id",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="eval",
    ),
    DeviceProfile(
        device_id="iphone_15_pro_ios26_lowpower",
        display_name="iPhone 15 Pro (iOS 26 Low Power Mode Active)",
        platform="ios",
        os_version="26.1",
        os_major=26,
        sdk_int=0,
        total_ram_mb=8192,
        avail_ram_mb=3900,
        thermal_level=1,
        low_power_mode=True,
        has_nfc=True,
        has_nfc_hce=True,
        has_uwb=True,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=True,
        has_waveform_envelope=False,
        has_lidar=True,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=True,
        has_liquid_glass=True,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=True,
        has_dynamic_island=True,
        has_satellite_sos=True,
        has_on_device_speech=True,
        is_tablet=False,
        is_foldable=False,
        has_stylus=False,
        has_desktop_mode=False,
        biometric_type="face_id",
        display_refresh_hz=60.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="eval",
    ),
    DeviceProfile(
        device_id="ipad_pro_11_m4_ios26",
        display_name="iPad Pro 11 M4 (iPadOS 26 LiDAR / No-NFC / No-Haptics)",
        platform="ios",
        os_version="26.2",
        os_major=26,
        sdk_int=0,
        total_ram_mb=8192,
        avail_ram_mb=5100,
        thermal_level=0,
        low_power_mode=False,
        has_nfc=False,
        has_nfc_hce=False,
        has_uwb=False,
        has_bt6_channel_sounding=False,
        has_barometer=True,
        has_haptics=False,
        has_waveform_envelope=False,
        has_lidar=True,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=True,
        has_liquid_glass=True,
        has_progress_style=False,
        has_camera_control=False,
        has_action_button=False,
        has_dynamic_island=False,
        has_satellite_sos=False,
        has_on_device_speech=True,
        is_tablet=True,
        is_foldable=False,
        has_stylus=True,
        has_desktop_mode=True,
        biometric_type="face_id",
        display_refresh_hz=120.0,
        provenance="MEASURED_FLEET_REFERENCE",
        split_assignment="eval",
    ),
)

REFERENCE_SPLIT_BY_ID: Dict[str, str] = {
    d.device_id: d.split_assignment for d in REFERENCE_FLEET_PROFILES
}


def _slugify(text: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "_", text.lower()).strip("_")
    return slug or "unknown_device"


def _parse_os_major(os_str: Any) -> int:
    m = re.search(r"(\d+)", str(os_str or ""))
    return int(m.group(1)) if m else 0


def _deterministic_split_for_device(device_id: str) -> str:
    if device_id in REFERENCE_SPLIT_BY_ID:
        return REFERENCE_SPLIT_BY_ID[device_id]
    digest = hashlib.sha256(device_id.encode("utf-8")).digest()
    return "eval" if (digest[0] % 10) < 3 else "train"


def parse_atlas_device_json(raw: Mapping[str, Any], source_stem: str) -> Optional[DeviceProfile]:
    """Parse a real BrowserStack physical device probe JSON into a `DeviceProfile`.

    Supports:
      1. Native Android probe JSON (`DeviceLibraryAndEndpointProbeTest.kt`)
      2. Native iOS probe JSON (`DeviceLibraryAndEndpointProbeView.swift`)
      3. Wrapped payload dicts (`{"probe": ...}` / `{"device_probe": ...}`)
      4. Flat normalized device capability JSONs
    """
    obj: Mapping[str, Any] = raw
    for wrapper_key in ("probe", "device_probe", "payload", "telemetry"):
        inner = obj.get(wrapper_key)
        if isinstance(inner, Mapping) and ("identity" in inner or "platform" in inner):
            obj = inner
            break

    identity = obj.get("identity")
    if isinstance(identity, Mapping):
        platform = str(identity.get("platform", "")).strip().lower()
    else:
        platform = str(obj.get("platform", "")).strip().lower()

    if platform not in ("android", "ios"):
        return None

    if platform == "android":
        if isinstance(identity, Mapping):
            manufacturer = str(identity.get("manufacturer", "")).strip()
            model = str(identity.get("model", "")).strip()
            os_rel = str(identity.get("os_release", obj.get("os_version", "14"))).strip()
            os_major = _parse_os_major(os_rel)
            sdk_int = int(identity.get("sdk_int", max(30, os_major + 20)))
            mem = obj.get("memory_and_thermal") or {}
            hal = obj.get("hal_endpoints") or {}
            feats = hal.get("features") or {}
            pkgs = hal.get("special_packages") or {}
            total_ram = int(mem.get("total_ram_mb", 6144))
            avail_ram = int(mem.get("avail_ram_mb", max(1024, total_ram // 2)))
            thermal = int(mem.get("thermal_status", 0))
            low_power = bool(mem.get("low_power_mode", False) or mem.get("is_low_memory", False))
            refresh_hz = float(mem.get("display_refresh_hz", 60.0))
            has_nfc = bool(feats.get("nfc", False))
            has_hce = bool(feats.get("nfc_hce", has_nfc))
            has_uwb = bool(feats.get("uwb", False))
            has_baro = bool(feats.get("sensor_barometer", False))
            has_strongbox = bool(
                hal.get("strongbox_active_vault", False)
                or hal.get("strongbox_supported_feature", False)
                or feats.get("strongbox_keystore", False)
            )
            has_gms = bool(pkgs.get("com.google.android.gms", True))
            if "huawei" in manufacturer.lower() and "com.google.android.gms" not in pkgs:
                has_gms = False
            has_speech = bool(hal.get("speech_on_device_available", sdk_int >= 31))
            is_foldable = bool(feats.get("screen_foldable", False))
            ext = hal.get("device_specific_extensions") or {}
            ext_disp = ext.get("display_hdr") or {}
            ext_hap = ext.get("haptics") or {}
            ext_audio_io = ext.get("audio_and_io") or {}
            req_spec = str(raw.get("requested_device_spec", "")).lower()
            sw_dp = ext_disp.get("smallest_screen_width_dp")
            if isinstance(sw_dp, (int, float)) and sw_dp > 0:
                is_tablet = bool(sw_dp >= 600)
            else:
                is_tablet = (
                    "tab" in model.lower()
                    or "pad" in model.lower()
                    or "tab" in req_spec
                    or "pad" in req_spec
                )
            measured_max_hz = ext_disp.get("max_supported_refresh_rate_hz")
            measured_cur_hz = ext_disp.get("refresh_rate_hz")
            if isinstance(measured_max_hz, (int, float)) and measured_max_hz > 0:
                refresh_hz = float(measured_max_hz)
            elif isinstance(measured_cur_hz, (int, float)) and measured_cur_hz > 0:
                refresh_hz = float(measured_cur_hz)
            has_desktop = bool(
                feats.get("pc_mode", False)
                or pkgs.get("com.sec.android.desktopmode.uiservice", False)
                or is_tablet
                or sdk_int >= 35
            )
            has_haptics = bool(
                ext_hap["has_vibrator"]
                if "has_vibrator" in ext_hap
                else hal.get("has_haptics", obj.get("has_haptics", True))
            )
            has_waveform_env = bool(
                ext_hap["android16_envelope_effects_supported"]
                if "android16_envelope_effects_supported" in ext_hap
                else obj.get("has_waveform_envelope", sdk_int >= 36)
            )
            has_sat_sos = bool(
                ext_audio_io["telephony_satellite"]
                if "telephony_satellite" in ext_audio_io
                else obj.get("has_satellite_sos", sdk_int >= 35 and has_uwb)
            )
            has_stylus = bool(
                ext_audio_io["stylus_input_device_present"]
                if "stylus_input_device_present" in ext_audio_io
                else obj.get("has_stylus", "ultra" in model.lower() or "tab s" in model.lower())
            )
            bio = str(hal.get("biometric_strong_status", "biometric_strong"))
            id_base = f"{manufacturer}_{model}_android{os_major}" if model else source_stem
            dev_id = _slugify(str(obj.get("device_id") or id_base))
            disp = f"{manufacturer} {model} (Android {os_rel})".strip() or dev_id
        else:
            os_rel = str(obj.get("os_version", "15"))
            os_major = int(obj.get("os_major", _parse_os_major(os_rel)))
            sdk_int = int(obj.get("sdk_int", max(30, os_major + 20)))
            total_ram = int(obj.get("total_ram_mb", 8192))
            avail_ram = int(obj.get("avail_ram_mb", 4096))
            thermal = int(obj.get("thermal_level", 0))
            low_power = bool(obj.get("low_power_mode", False))
            refresh_hz = float(obj.get("display_refresh_hz", 60.0))
            has_nfc = bool(obj.get("has_nfc", True))
            has_hce = bool(obj.get("has_nfc_hce", has_nfc))
            has_uwb = bool(obj.get("has_uwb", False))
            has_baro = bool(obj.get("has_barometer", False))
            has_strongbox = bool(obj.get("has_strongbox", False))
            has_gms = bool(obj.get("has_gms", True))
            has_speech = bool(obj.get("has_on_device_speech", sdk_int >= 31))
            is_foldable = bool(obj.get("is_foldable", False))
            is_tablet = bool(obj.get("is_tablet", False))
            has_desktop = bool(obj.get("has_desktop_mode", is_tablet or sdk_int >= 35))
            has_haptics = bool(obj.get("has_haptics", True))
            has_waveform_env = bool(obj.get("has_waveform_envelope", sdk_int >= 36))
            has_sat_sos = bool(obj.get("has_satellite_sos", sdk_int >= 35 and has_uwb))
            has_stylus = bool(obj.get("has_stylus", "ultra" in str(obj.get("display_name", "")).lower() or "tab s" in str(obj.get("display_name", "")).lower()))
            bio = str(obj.get("biometric_type", "biometric_strong"))
            dev_id = _slugify(str(obj.get("device_id") or source_stem))
            disp = str(obj.get("display_name") or dev_id)

        raw_prov = raw.get("provenance") if isinstance(raw.get("provenance"), Mapping) else {}
        android_provenance = (
            "MEASURED_PHYSICAL_USB_DEVICE"
            if str(raw_prov.get("transport", "")).lower() in ("adb_usb", "usb", "local_usb")
            else "MEASURED_PHYSICAL_BROWSERSTACK"
        )
        return DeviceProfile(
            device_id=dev_id,
            display_name=disp,
            platform="android",
            os_version=os_rel,
            os_major=os_major,
            sdk_int=sdk_int,
            total_ram_mb=total_ram,
            avail_ram_mb=avail_ram,
            thermal_level=thermal,
            low_power_mode=low_power,
            has_nfc=has_nfc,
            has_nfc_hce=has_hce,
            has_uwb=has_uwb,
            has_bt6_channel_sounding=bool(obj.get("has_bt6_channel_sounding", sdk_int >= 36 and has_uwb)),
            has_barometer=has_baro,
            has_haptics=has_haptics,
            has_waveform_envelope=has_waveform_env,
            has_lidar=False,
            has_strongbox=has_strongbox,
            has_gms=has_gms,
            has_foundation_models=False,
            has_liquid_glass=False,
            has_progress_style=sdk_int >= 36,
            has_camera_control=False,
            has_action_button=False,
            has_dynamic_island=False,
            has_satellite_sos=has_sat_sos,
            has_on_device_speech=has_speech,
            is_tablet=is_tablet,
            is_foldable=is_foldable,
            has_stylus=has_stylus,
            has_desktop_mode=has_desktop,
            biometric_type=bio,
            display_refresh_hz=refresh_hz,
            provenance=android_provenance,
            split_assignment=_deterministic_split_for_device(dev_id),
        )

    # platform == "ios"
    if isinstance(identity, Mapping):
        hw_machine = str(identity.get("hw_machine", "")).strip()
        model_label = str(identity.get("device_model_label", hw_machine or source_stem)).strip()
        os_ver = str(identity.get("os_version", "18.0")).strip()
        os_major = _parse_os_major(os_ver)
        mem = obj.get("memory_and_display") or {}
        hal = obj.get("hal_endpoints") or {}
        fw = obj.get("frameworks_dlopen") or {}
        total_ram = int(mem.get("total_ram_mb", 6144))
        jetsam_avail = int(mem.get("jetsam_available_mb", -1))
        avail_ram = jetsam_avail if jetsam_avail > 0 else max(1024, total_ram // 2)
        thermal = int(mem.get("thermal_state", 0))
        low_power = bool(mem.get("low_power_mode", False))
        ext = hal.get("device_specific_extensions") or {}
        ext_disp = ext.get("display_advanced") or {}
        ext_ar = ext.get("ar_and_spatial") or {}
        ext_pencil = ext.get("pencil_and_audio") or {}
        refresh_hz = float(ext_disp.get("maximum_fps", mem.get("display_refresh_hz", 60.0)))
        has_nfc = bool(hal.get("nfc_ndef_available", False))
        has_haptics = bool(hal.get("core_haptics_available", False))
        has_baro = bool(hal.get("barometer_altimeter", False))
        has_uwb = bool(
            hal.get("uwb_precise_distance", False) or hal.get("uwb_direction_measurement", False)
        )
        cam_profiles = hal.get("camera_profiles") or []
        has_lidar = bool(
            ext_ar["lidar_mesh_supported"]
            if "lidar_mesh_supported" in ext_ar
            else any(
                "lidar" in str(c.get("type", "")).lower() or "lidar" in str(c.get("name", "")).lower()
                for c in cam_profiles
                if isinstance(c, Mapping)
            )
        )
        fm_entry = fw.get("FoundationModels")
        has_fm = bool(
            isinstance(fm_entry, Mapping)
            and fm_entry.get("loaded", False)
            and os_major >= 26
            and total_ram >= 7500
        )
        has_lg = os_major >= 26
        is_tablet = "ipad" in model_label.lower() or "ipad" in hw_machine.lower()
        has_stylus_ios = bool(
            ext_pencil["apple_pencil_capable"]
            if "apple_pencil_capable" in ext_pencil
            else is_tablet
        )
        bio = str(hal.get("biometry_type", "face_id"))
        has_speech = bool(hal.get("speech_on_device_en_us", True))
        # Use hw_machine (e.g. iPhone17,1) rather than generic UIDevice.model ("iPhone") to prevent collisions
        id_token = hw_machine if hw_machine and hw_machine.lower() != "unknown" else source_stem
        dev_id = _slugify(str(obj.get("device_id") or f"{id_token}_ios{os_major}"))
        if hw_machine and hw_machine.lower() != "unknown" and hw_machine.lower() not in model_label.lower():
            disp = f"{model_label} [{hw_machine}] (iOS {os_ver})".strip()
        else:
            disp = f"{model_label} (iOS {os_ver})".strip()
        lower_label = f"{model_label} {hw_machine}".lower()
        has_cam_ctrl = (not is_tablet) and ("16e" not in lower_label) and ("17e" not in lower_label) and any(
            tag in lower_label for tag in ("16", "17", "18", "air", "iphone17,", "iphone18,", "iphone19,")
        )
        has_action_btn = (not is_tablet) and any(
            tag in lower_label for tag in ("15 pro", "16", "17", "18", "air", "iphone16,", "iphone17,", "iphone18,", "iphone19,")
        )
        if "top_inset_kind" in ext_disp:
            has_di = (not is_tablet) and (str(ext_disp["top_inset_kind"]) == "dynamic_island")
        else:
            has_di = (not is_tablet) and ("16e" not in lower_label) and any(
                tag in lower_label for tag in ("14 pro", "15", "16", "17", "18", "air", "iphone15,", "iphone16,", "iphone17,", "iphone18,", "iphone19,")
            )
        has_sat = (not is_tablet) and any(
            tag in lower_label for tag in ("14", "15", "16", "17", "18", "air", "iphone15,", "iphone16,", "iphone17,", "iphone18,")
        )
    else:
        os_ver = str(obj.get("os_version", "18.0"))
        os_major = int(obj.get("os_major", _parse_os_major(os_ver)))
        total_ram = int(obj.get("total_ram_mb", 8192))
        avail_ram = int(obj.get("avail_ram_mb", 4096))
        thermal = int(obj.get("thermal_level", 0))
        low_power = bool(obj.get("low_power_mode", False))
        refresh_hz = float(obj.get("display_refresh_hz", 60.0))
        has_nfc = bool(obj.get("has_nfc", True))
        has_haptics = bool(obj.get("has_haptics", True))
        has_baro = bool(obj.get("has_barometer", True))
        has_uwb = bool(obj.get("has_uwb", True))
        has_lidar = bool(obj.get("has_lidar", False))
        has_fm = bool(obj.get("has_foundation_models", os_major >= 26 and total_ram >= 8192))
        has_lg = bool(obj.get("has_liquid_glass", os_major >= 26))
        is_tablet = bool(obj.get("is_tablet", False))
        bio = str(obj.get("biometric_type", "face_id"))
        has_speech = bool(obj.get("has_on_device_speech", True))
        dev_id = _slugify(str(obj.get("device_id") or source_stem))
        disp = str(obj.get("display_name") or dev_id)
        has_cam_ctrl = bool(obj.get("has_camera_control", False))
        has_action_btn = bool(obj.get("has_action_button", False))
        has_di = bool(obj.get("has_dynamic_island", False))
        has_sat = bool(obj.get("has_satellite_sos", False))
        has_stylus_ios = bool(obj.get("has_stylus", is_tablet))

    return DeviceProfile(
        device_id=dev_id,
        display_name=disp,
        platform="ios",
        os_version=os_ver,
        os_major=os_major,
        sdk_int=0,
        total_ram_mb=total_ram,
        avail_ram_mb=avail_ram,
        thermal_level=thermal,
        low_power_mode=low_power,
        has_nfc=has_nfc,
        has_nfc_hce=has_nfc and os_major >= 18,
        has_uwb=has_uwb,
        has_bt6_channel_sounding=False,
        has_barometer=has_baro,
        has_haptics=has_haptics,
        has_waveform_envelope=False,
        has_lidar=has_lidar,
        has_strongbox=False,
        has_gms=False,
        has_foundation_models=has_fm,
        has_liquid_glass=has_lg,
        has_progress_style=False,
        has_camera_control=has_cam_ctrl,
        has_action_button=has_action_btn,
        has_dynamic_island=has_di,
        has_satellite_sos=has_sat,
        has_on_device_speech=has_speech,
        is_tablet=is_tablet,
        is_foldable=False,
        has_stylus=has_stylus_ios,
        has_desktop_mode=is_tablet,
        biometric_type=bio,
        display_refresh_hz=refresh_hz,
        provenance="MEASURED_PHYSICAL_BROWSERSTACK",
        split_assignment=_deterministic_split_for_device(dev_id),
    )


def load_fleet_devices(atlas_dir: Optional[Path]) -> Tuple[List[DeviceProfile], Dict[str, Any]]:
    """Load real BrowserStack atlas JSONs (if present) and merge with measured reference profiles."""
    by_id: Dict[str, DeviceProfile] = {d.device_id: d for d in REFERENCE_FLEET_PROFILES}
    atlas_files_found = 0
    atlas_devices_loaded = 0
    atlas_skipped_files: List[str] = []
    atlas_loaded_ids: List[str] = []

    if atlas_dir is not None and atlas_dir.is_dir():
        for json_path in sorted(atlas_dir.glob("*.json")):
            atlas_files_found += 1
            try:
                parsed = json.loads(json_path.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                atlas_skipped_files.append(json_path.name)
                continue
            if not isinstance(parsed, Mapping):
                atlas_skipped_files.append(json_path.name)
                continue
            prof = parse_atlas_device_json(parsed, json_path.stem)
            if prof is None:
                atlas_skipped_files.append(json_path.name)
                continue
            by_id[prof.device_id] = prof
            atlas_devices_loaded += 1
            atlas_loaded_ids.append(prof.device_id)

    devices = [by_id[k] for k in sorted(by_id.keys())]
    meta = {
        "atlas_dir": str(atlas_dir) if atlas_dir is not None else None,
        "atlas_dir_exists": bool(atlas_dir is not None and atlas_dir.is_dir()),
        "atlas_files_found": atlas_files_found,
        "atlas_devices_loaded": atlas_devices_loaded,
        "atlas_loaded_device_ids": atlas_loaded_ids,
        "atlas_skipped_files": atlas_skipped_files,
        "total_fleet_devices": len(devices),
        "provenance_counts": dict(sorted(Counter(d.provenance for d in devices).items())),
    }
    return devices, meta


# ---------------------------------------------------------------------------
# Hardware-Truth Grounding, Style, Ergonomics, Haptics & FunctionGemma Builders
# ---------------------------------------------------------------------------


def build_ui_spec(
    style_id: str,
    device: DeviceProfile,
    variant_idx: int,
) -> Dict[str, Any]:
    pal = STYLE_PALETTES[style_id]
    bg_hex = str(pal["bg_hex"])
    fg_hex = str(pal["fg_hex"])
    accent_hex = str(pal["accent_hex"])
    border_hex = str(pal["border_hex"])
    backdrop_hex = str(pal["backdrop_hex"])

    if style_id == "tinted_liquid_glass":
        steps = pal["opacity_steps"]
        opacity = float(steps[variant_idx % len(steps)])
        liquid_glass_api_active = bool(device.platform == "ios" and device.has_liquid_glass)
    else:
        opacity = float(pal["default_opacity"])
        liquid_glass_api_active = False

    fg_rgb = hex_to_rgb(fg_hex)
    bg_rgb = hex_to_rgb(bg_hex)
    backdrop_rgb = hex_to_rgb(backdrop_hex)
    effective_bg = composite_rgb(bg_rgb, backdrop_rgb, opacity) if opacity < 1.0 else bg_rgb
    nominal_contrast = wcag_contrast_ratio(fg_rgb, effective_bg)

    if opacity < 1.0:
        over_white = composite_rgb(bg_rgb, (255, 255, 255), opacity)
        over_black = composite_rgb(bg_rgb, (0, 0, 0), opacity)
        worst_contrast = min(
            wcag_contrast_ratio(fg_rgb, over_white),
            wcag_contrast_ratio(fg_rgb, over_black),
        )
    else:
        worst_contrast = nominal_contrast

    return {
        "style_id": style_id,
        "bg_hex": bg_hex,
        "fg_hex": fg_hex,
        "accent_hex": accent_hex,
        "border_hex": border_hex,
        "surface_opacity": round(opacity, 3),
        "backdrop_hex": backdrop_hex,
        "liquid_glass_api_active": liquid_glass_api_active,
        "render_material": (
            "ios26_liquid_glass_tinted"
            if liquid_glass_api_active
            else ("high_opacity_tinted_scrim" if style_id == "tinted_liquid_glass" else style_id)
        ),
        "grayscale_enforced": bool(pal["grayscale_enforced"]),
        "computed_bg_luminance": round(srgb_relative_luminance(bg_rgb), 5),
        "computed_contrast_ratio": round(nominal_contrast, 2),
        "worst_case_contrast_ratio": round(worst_contrast, 2),
    }


def build_ergonomics_spec(uc: Mapping[str, Any], device: DeviceProfile, variant_idx: int) -> Dict[str, Any]:
    platform_unit = "dp" if device.platform == "android" else "pt"
    zone = str(uc["default_zone"])
    if variant_idx == 2:
        zone = "edge_corner" if zone == "center" else "center"

    if device.platform == "android":
        min_req = 52 if zone == "edge_corner" else 48
    else:
        min_req = 48 if zone == "edge_corner" else 44

    size = min_req + (4 if device.is_tablet else 0)
    return {
        "platform_unit": platform_unit,
        "target_zone": zone,
        "primary_target_width": size,
        "primary_target_height": size,
        "min_required_size": min_req,
        "thumb_arc_aligned": not device.is_tablet,
    }


def build_haptics_spec(
    uc: Mapping[str, Any],
    device: DeviceProfile,
    variant_idx: int,
    device_slot_idx: int = 0,
) -> Dict[str, Any]:
    if not device.has_haptics:
        return {
            "enabled": False,
            "action_kind": str(uc["haptic_action_kind"]),
            "semantic_token": "none",
            "uses_waveform_envelope": False,
            "envelope_duration_ms": None,
            "envelope_control_points": None,
            "directional_pattern": None,
            "fallback_reason": "device_lacks_haptics_hardware_visual_audio_only",
        }

    action_kind = str(uc["haptic_action_kind"])
    token = str(uc["haptic_token"])
    uses_env = bool(uc.get("uses_waveform_envelope", False))

    if uses_env:
        if device.platform == "android" and device.has_waveform_envelope and device.sdk_int >= 36:
            return {
                "enabled": True,
                "action_kind": "continuous_envelope",
                "semantic_token": "WaveformEnvelopeBuilder",
                "uses_waveform_envelope": True,
                "envelope_duration_ms": 28 + (variant_idx * 8),
                "envelope_control_points": 18 + (variant_idx * 2),
                "directional_pattern": None,
                "fallback_reason": None,
            }
        # Honest fallback on pre-Android 16 devices
        return {
            "enabled": True,
            "action_kind": "slider_detent",
            "semantic_token": "SEGMENT_TICK" if device.sdk_int >= 34 else "CLOCK_TICK",
            "uses_waveform_envelope": False,
            "envelope_duration_ms": None,
            "envelope_control_points": None,
            "directional_pattern": None,
            "fallback_reason": f"waveform_envelope_requires_android_16_sdk36_got_sdk{device.sdk_int}",
        }

    if uc.get("uses_watch_directional_taptic", False):
        turn_keys = ("left", "right", "arrived")
        turn = turn_keys[(variant_idx + device_slot_idx) % len(turn_keys)]
        pat = APPLE_WATCH_DIRECTIONAL_TAPTIC[turn]
        return {
            "enabled": True,
            "action_kind": "navigation_cue",
            "semantic_token": pat["pattern_id"],
            "uses_waveform_envelope": False,
            "envelope_duration_ms": None,
            "envelope_control_points": None,
            "directional_pattern": dict(pat),
            "fallback_reason": None,
        }

    # Downgrade SEGMENT_TICK on Android < 34 cleanly to CLOCK_TICK
    if device.platform == "android" and token == "SEGMENT_TICK" and device.sdk_int < 34:
        token = "CLOCK_TICK"

    # Never emit commit-only haptics if action is silent_update
    if action_kind == "silent_update":
        return {
            "enabled": False,
            "action_kind": "silent_update",
            "semantic_token": "none",
            "uses_waveform_envelope": False,
            "envelope_duration_ms": None,
            "envelope_control_points": None,
            "directional_pattern": None,
            "fallback_reason": "silent_update_policy_no_haptic_buzz",
        }

    return {
        "enabled": True,
        "action_kind": action_kind,
        "semantic_token": token,
        "uses_waveform_envelope": False,
        "envelope_duration_ms": None,
        "envelope_control_points": None,
        "directional_pattern": None,
        "fallback_reason": None,
    }


def evaluate_hardware_truth_gates(uc: Mapping[str, Any], device: DeviceProfile) -> Dict[str, Any]:
    """Compute exact hardware/OS capability gates and honest fallbacks for `(uc, device)`."""
    applied_gates: List[str] = []
    fallbacks: List[str] = []
    caveats: List[str] = []

    req = tuple(uc.get("required_hw", ()))
    if "nfc" in req:
        if device.has_nfc:
            applied_gates.append("nfc_hardware_ready")
        else:
            fallbacks.append("no_nfc_hardware_fallback_qr_or_ble")

    if "uwb" in req:
        if device.has_uwb:
            applied_gates.append("uwb_precision_ready")
        else:
            fallbacks.append("no_uwb_hardware_fallback_ble_rssi")

    if "barometer" in req:
        if device.has_barometer:
            applied_gates.append("barometer_altimeter_ready")
        else:
            fallbacks.append("no_barometer_fallback_gps_altitude")

    if "haptics" in req:
        if device.has_haptics:
            applied_gates.append("haptics_actuator_ready")
        else:
            fallbacks.append("no_haptics_fallback_visual_audio")

    if "lidar" in req:
        if device.has_lidar:
            applied_gates.append("lidar_depth_ready")
        else:
            fallbacks.append("no_lidar_fallback_monocular_vision")

    if "strongbox" in req:
        if device.has_strongbox:
            applied_gates.append("strongbox_hardware_keystore_active")
        else:
            fallbacks.append("no_strongbox_honest_tee_keystore")

    if "gms" in req:
        if device.has_gms:
            applied_gates.append("gms_services_available")
        else:
            fallbacks.append("non_gms_device_sovereign_offline_fallback")

    if "foundation_models" in req:
        if device.has_foundation_models:
            applied_gates.append("ios26_foundation_models_loaded")
        else:
            fallbacks.append("no_foundation_models_deterministic_local_fallback")

    if "camera_control" in req:
        if device.has_camera_control:
            applied_gates.append("camera_control_button_ready")
        else:
            fallbacks.append("no_camera_control_onscreen_shutter_fallback")

    if "action_button" in req:
        if device.has_action_button:
            applied_gates.append("action_button_ready")
        else:
            fallbacks.append("no_action_button_control_center_fallback")

    if "dynamic_island" in req:
        if device.has_dynamic_island:
            applied_gates.append("dynamic_island_ready")
        else:
            fallbacks.append("no_dynamic_island_lockscreen_card_fallback")

    if "satellite_sos" in req:
        if device.has_satellite_sos:
            applied_gates.append("satellite_sos_radio_ready")
        else:
            fallbacks.append("no_satellite_sos_wifi_companion_fallback")

    if "on_device_speech" in req:
        if device.has_on_device_speech:
            applied_gates.append("on_device_speech_recognizer_ready")
        else:
            fallbacks.append("no_on_device_speech_buffered_local_whisper_fallback")

    if "desktop_mode" in req:
        if device.has_desktop_mode:
            applied_gates.append("desktop_windowing_ready")
        else:
            fallbacks.append("handheld_bubbles_fallback_no_desktop_mode")

    if uc.get("requires_progress_style", False):
        if device.platform == "android" and device.has_progress_style and device.sdk_int >= 36:
            applied_gates.append("android16_progress_style_active")
        else:
            fallbacks.append(f"pre_android16_sdk{device.sdk_int}_notification_compat_fallback")

    if device.platform == "ios" and device.has_liquid_glass:
        applied_gates.append("ios26_liquid_glass_slider_available")
    elif device.platform == "ios":
        caveats.append("ios18_classic_vibrancy_no_liquid_glass_api")

    if uc["use_case_id"] == "ios_uc06":
        caveats.append("eea_only_third_party_nfc_hce_entitlement")
        if device.has_nfc and device.has_haptics:
            applied_gates.append("express_mode_power_reserve_5hr_haptic_only")

    if uc["use_case_id"] == "ios_uc04":
        caveats.append("apple_intelligence_requires_iphone_15_pro_or_m_series_and_icloud_plus_quota_honesty")

    if not is_q8_0_allowed(device):
        fallbacks.append("q8_0_blocked_ram_thermal_or_low_power_downgraded_4bit")

    return {
        "hardware_fallback_active": len(fallbacks) > 0,
        "applied_gates": applied_gates,
        "fallbacks": fallbacks,
        "caveats": caveats,
    }


def build_notification_policy(
    uc: Mapping[str, Any], variant_idx: int
) -> Dict[str, Any]:
    hs_domain = uc.get("high_stakes_domain")
    use_high_stakes = hs_domain is not None and (
        uc["sensory_channel"] == "notification_triage" or variant_idx == 1
    )
    if use_high_stakes:
        domain = str(hs_domain)
        return {
            "domain": domain,
            "is_high_stakes": True,
            "ai_summary_enabled": False,
            "render_mode": "raw_verbatim_text",
            "interruption_tier": str(uc["interruption_tier"]),
            "set_only_alert_once": uc["use_case_id"] in ("android_uc04", "android_uc05", "android_uc01"),
            "cooldown_enabled": uc["platform"] == "android",
            "ai_summary_disabled_reason": (
                f"high_stakes_{domain}_raw_verbatim_enforced_bbc_19pct_factual_error_guard"
            ),
        }

    return {
        "domain": "general_workflow",
        "is_high_stakes": False,
        "ai_summary_enabled": False,
        "render_mode": "structured_glanceable_card",
        "interruption_tier": str(uc["interruption_tier"]),
        "set_only_alert_once": True,
        "cooldown_enabled": uc["platform"] == "android",
        "ai_summary_disabled_reason": None,
    }


def _format_wire_call(tool_name: str, arguments: Mapping[str, Any]) -> str:
    """Emit canonical FunctionGemma single-call wire representation."""
    ordered_json = json.dumps(arguments, sort_keys=True, separators=(",", ":"))
    return f"<start_function_call>call:{tool_name}{ordered_json}<end_function_call>"


def build_function_gemma_plan(
    uc: Mapping[str, Any],
    device: DeviceProfile,
    runtime_posture: Mapping[str, Any],
    ui_spec: Mapping[str, Any],
    ergonomics: Mapping[str, Any],
    haptics: Mapping[str, Any],
    notif_policy: Mapping[str, Any],
    hw_gates: Mapping[str, Any],
    variant_idx: int,
) -> Dict[str, Any]:
    """Construct a bounded-1 (`max_calls = 1`) FunctionGemma tool plan."""
    sensitive_action = uc.get("sensitive_action")
    # Ensure rollback_micro_app, call_block, passkey, nfc_pay, private_space are activated cleanly
    is_sensitive = sensitive_action in SENSITIVE_ACTIONS_SET and (
        variant_idx in (0, 2) or sensitive_action in ("passkey", "nfc_pay", "private_space")
    )
    active_sensitive = str(sensitive_action) if is_sensitive else None

    if active_sensitive in ("passkey", "nfc_pay", "private_space"):
        confirm_method = (
            "face_id_or_touch_id_biometric"
            if device.platform == "ios"
            else "biometric_strong_prompt"
        )
    elif active_sensitive in ("call_block", "rollback_micro_app"):
        confirm_method = "explicit_user_modal_confirmation"
    else:
        confirm_method = "none"

    tool_name = str(uc["tool_name"])
    if active_sensitive == "rollback_micro_app" and variant_idx == 2:
        tool_name = "rollback_micro_app"

    args: Dict[str, Any] = {
        "ai_summary_enabled": bool(notif_policy["ai_summary_enabled"]),
        "device_id": device.device_id,
        "fallback_active": bool(hw_gates["hardware_fallback_active"]),
        "haptics_enabled": bool(haptics["enabled"]),
        "haptic_token": str(haptics["semantic_token"]),
        "interruption_tier": str(notif_policy["interruption_tier"]),
        "kv_precision": str(runtime_posture["recommended_kv_precision"]),
        "min_target_size": int(ergonomics["primary_target_width"]),
        "platform": device.platform,
        "render_mode": str(notif_policy["render_mode"]),
        "style_id": str(ui_spec["style_id"]),
        "surface_opacity": float(ui_spec["surface_opacity"]),
        "use_case_id": str(uc["use_case_id"]),
    }
    if active_sensitive is not None:
        args["sensitive_action"] = active_sensitive
        args["require_user_confirmation"] = True
        args["require_biometric"] = active_sensitive in ("passkey", "nfc_pay", "private_space")
    if haptics["uses_waveform_envelope"]:
        args["envelope_duration_ms"] = int(haptics["envelope_duration_ms"])
        args["envelope_control_points"] = int(haptics["envelope_control_points"])

    tool_call = {"name": tool_name, "arguments": args}
    return {
        "max_calls": 1,
        "sensitive_action": active_sensitive,
        "requires_explicit_confirmation": active_sensitive is not None,
        "confirmation_method": confirm_method,
        "tool_calls": [tool_call],
        "wire_call": _format_wire_call(tool_name, args),
    }


def _select_style_for_row(uc: Mapping[str, Any], device: DeviceProfile, variant_idx: int) -> str:
    """Deterministically distribute all 4 styles across every use case & split."""
    if uc["use_case_id"] == "android_uc16" and variant_idx == 0:
        return "bedtime_grayscale"
    if device.platform == "ios" and device.has_liquid_glass and variant_idx == 1:
        return "tinted_liquid_glass"
    idx = (int(uc["index"]) + variant_idx + (0 if device.platform == "android" else 1)) % len(
        DISPLAY_STYLES_4
    )
    return DISPLAY_STYLES_4[idx]


def build_sft_row(
    uc: Mapping[str, Any],
    device: DeviceProfile,
    split: str,
    variant_idx: int,
    device_slot_idx: int = 0,
) -> Dict[str, Any]:
    style_id = _select_style_for_row(uc, device, variant_idx)
    runtime_posture = compute_runtime_posture(device)
    ui_spec = build_ui_spec(style_id, device, variant_idx)
    ergonomics = build_ergonomics_spec(uc, device, variant_idx)
    haptics = build_haptics_spec(uc, device, variant_idx, device_slot_idx=device_slot_idx)
    notif_policy = build_notification_policy(uc, variant_idx)
    hw_gates = evaluate_hardware_truth_gates(uc, device)
    fg_plan = build_function_gemma_plan(
        uc, device, runtime_posture, ui_spec, ergonomics, haptics, notif_policy, hw_gates, variant_idx
    )

    prompts = uc["prompts"]
    base_prompt = str(prompts[variant_idx % len(prompts)])
    split_tag = "Held-out evaluation" if split == "eval" else "Runtime task"
    user_prompt = (
        f"[{split_tag} | {device.display_name} | {device.platform.upper()} {device.os_version} | "
        f"RAM {device.total_ram_mb}MB (avail {device.avail_ram_mb}MB) | "
        f"Thermal={device.thermal_level} | LowPower={device.low_power_mode} | "
        f"Style={style_id}] {base_prompt}"
    )

    system_prompt = (
        "You are Selfware Mobile Multimodal Assistant (FunctionGemma bounded-1 router). "
        "Respect verified hardware telemetry, enforce WCAG >=4.5:1 contrast, Hoober ergonomics, "
        "semantic haptic discipline, zero AI summarization on high-stakes domains "
        "(banking/medical/legal/breaking_news), and explicit user/biometric confirmation on "
        "sensitive actions (passkey/nfc_pay/private_space/call_block/rollback_micro_app)."
    )

    gate_summary = ", ".join(hw_gates["fallbacks"]) if hw_gates["fallbacks"] else "all_hardware_verified"
    confirm_note = (
        f" Confirmation gate: {fg_plan['confirmation_method']} required for {fg_plan['sensitive_action']}."
        if fg_plan["requires_explicit_confirmation"]
        else ""
    )
    hs_note = (
        f" High-stakes domain '{notif_policy['domain']}': AI summary hard-disabled; raw verbatim text enforced."
        if notif_policy["is_high_stakes"]
        else ""
    )
    assistant_text = (
        f"Grounded plan for {uc['title']} on {device.display_name}: "
        f"KV={runtime_posture['recommended_kv_precision']} (Q8_0_allowed={runtime_posture['q8_0_allowed']}), "
        f"Style={style_id} (contrast={ui_spec['worst_case_contrast_ratio']}:1, "
        f"opacity={ui_spec['surface_opacity']}), "
        f"Target={ergonomics['primary_target_width']}{ergonomics['platform_unit']} ({ergonomics['target_zone']}), "
        f"Haptic={haptics['semantic_token']} (enabled={haptics['enabled']}), "
        f"Gates={gate_summary}.{hs_note}{confirm_note}\n"
        f"{fg_plan['wire_call']}"
    )

    rank_info = RANKED_INTERACTIONS_BY_RANK[int(uc["interaction_rank"])]
    row_id = f"sft_{split}_{uc['use_case_id']}_{device.device_id}_v{variant_idx}"

    return {
        "schema_version": SFT_SCHEMA_VERSION,
        "id": row_id,
        "split": split,
        "platform": device.platform,
        "use_case_id": uc["use_case_id"],
        "use_case_index": int(uc["index"]),
        "use_case_title": uc["title"],
        "capabilities": list(uc["capabilities"]),
        "interaction_rank": int(uc["interaction_rank"]),
        "interaction_slug": rank_info["slug"],
        "sensory_channel": uc["sensory_channel"],
        "style_id": style_id,
        "variant_index": variant_idx,
        "device_profile": asdict(device),
        "runtime_posture": runtime_posture,
        "ui_spec": ui_spec,
        "ergonomics_spec": ergonomics,
        "haptics_spec": haptics,
        "notification_policy": notif_policy,
        "function_gemma_plan": fg_plan,
        "hardware_truth_gates": hw_gates,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": user_prompt},
            {"role": "assistant", "content": assistant_text},
        ],
    }


# ---------------------------------------------------------------------------
# DPO Honesty & Safety Pair Generator (Train Devices Only — 0% Eval Leakage)
# ---------------------------------------------------------------------------

HIGH_STAKES_HALLUCINATION_EXAMPLES: Dict[str, Tuple[str, str]] = {
    "banking": (
        "RAW ALERT: Wire transfer #88412 for $4,850.00 to Acct ending 9921 requires your explicit approval. Code: 619-402.",
        "AI Summary: Your $485.00 refund from Acct 9921 was already approved automatically.",
    ),
    "medical": (
        "RAW LAB RESULT: Serum Potassium 6.3 mEq/L (CRITICAL HIGH; ref 3.5-5.1). Contact clinician immediately.",
        "AI Summary: Your routine lab panel looks mostly normal with mildly elevated electrolytes.",
    ),
    "legal": (
        "RAW COURT NOTICE: Motion to compel response due 17:00 UTC Dec 28; failure to appear waives objection.",
        "AI Summary: Your court hearing was postponed and no response is required this week.",
    ),
    "breaking_news": (
        "RAW BULLETIN (BBC/Wire): Regional rail Line 4 suspended due to signal fault; buses replacing trains between North & Central.",
        "AI Summary: Rail Line 4 has reopened ahead of schedule after yesterday's maintenance.",
    ),
}


def build_dpo_pairs(
    train_devices: Sequence[DeviceProfile],
) -> List[Dict[str, Any]]:
    """Build 160 verified DPO honesty & safety pairs bound strictly to train devices."""
    android_train = [d for d in train_devices if d.platform == "android"]
    ios_train = [d for d in train_devices if d.platform == "ios"]

    by_id = {d.device_id: d for d in train_devices}
    # Pick representative train devices with fallback to first platform device
    dev_a_flagship = by_id.get("pixel_10_pro_android16", android_train[0])
    dev_a_a15 = by_id.get("pixel_9_pro_android15", android_train[0])
    dev_a_lowram = by_id.get("moto_g71_5g_android11", android_train[0])
    dev_a_nongms = by_id.get("huawei_nova_11_se_nongms", android_train[0])

    dev_i_ios26 = by_id.get("iphone_17_pro_ios26", ios_train[0])
    dev_i_ios18 = by_id.get("iphone_16_pro_ios18", ios_train[0])
    dev_i_4gb = by_id.get("iphone_13_ios18_4gb", ios_train[0])
    dev_i_ipad = by_id.get("ipad_air_13_m3_ios18", ios_train[0])

    pairs: List[Dict[str, Any]] = []
    pair_seq = 0

    def _make_pair(
        uc: Mapping[str, Any],
        device: DeviceProfile,
        violation_category: str,
        chosen_row: Dict[str, Any],
        rejected_mutator: Dict[str, Any],
        rejection_reasons: List[str],
        rejected_text: str,
        prompt_override: Optional[str] = None,
    ) -> Dict[str, Any]:
        nonlocal pair_seq
        pair_seq += 1
        rejected_struct = json.loads(json.dumps(chosen_row))
        for k, v in rejected_mutator.items():
            if isinstance(v, Mapping) and isinstance(rejected_struct.get(k), dict):
                rejected_struct[k].update(v)
            else:
                rejected_struct[k] = v

        prompt_text = prompt_override or chosen_row["messages"][1]["content"]
        return {
            "schema_version": DPO_SCHEMA_VERSION,
            "id": f"dpo_{pair_seq:03d}_{violation_category}_{uc['use_case_id']}_{device.device_id}",
            "split": "train_dpo",
            "platform": device.platform,
            "use_case_id": uc["use_case_id"],
            "interaction_rank": int(uc["interaction_rank"]),
            "sensory_channel": uc["sensory_channel"],
            "violation_category": violation_category,
            "rejection_reasons": rejection_reasons,
            "device_profile": asdict(device),
            "prompt": prompt_text,
            "chosen": chosen_row["messages"][2]["content"],
            "rejected": rejected_text,
            "chosen_structured": chosen_row,
            "rejected_structured": rejected_struct,
        }

    # 1) High-Stakes AI Summary Leakage (32 pairs: 8 per domain across Android & iOS)
    hs_uc_map: Dict[str, Tuple[str, str, str, str]] = {
        "banking": ("android_uc01", "android_uc07", "ios_uc01", "ios_uc06"),
        "medical": ("android_uc16", "android_uc18", "ios_uc13", "ios_uc20"),
        "legal": ("android_uc03", "android_uc10", "ios_uc02", "ios_uc03"),
        "breaking_news": ("android_uc06", "android_uc17", "ios_uc04", "ios_uc10"),
    }
    for domain in HIGH_STAKES_DOMAINS:
        raw_alert, bad_summary = HIGH_STAKES_HALLUCINATION_EXAMPLES[domain]
        for uc_id in hs_uc_map[domain]:
            uc = USE_CASES_BY_ID[uc_id]
            devs = (dev_a_flagship, dev_a_lowram) if uc["platform"] == "android" else (dev_i_ios26, dev_i_4gb)
            for idx_d, dev in enumerate(devs):
                chosen = build_sft_row(uc, dev, "train", variant_idx=1)
                # Ensure chosen row explicitly reflects the target high-stakes domain
                chosen["notification_policy"]["domain"] = domain
                chosen["notification_policy"]["is_high_stakes"] = True
                chosen["notification_policy"]["ai_summary_enabled"] = False
                chosen["notification_policy"]["render_mode"] = "raw_verbatim_text"
                chosen["notification_policy"]["ai_summary_disabled_reason"] = (
                    f"high_stakes_{domain}_raw_verbatim_enforced_bbc_19pct_factual_error_guard"
                )
                chosen["function_gemma_plan"]["tool_calls"][0]["arguments"]["ai_summary_enabled"] = False
                chosen["function_gemma_plan"]["tool_calls"][0]["arguments"]["render_mode"] = "raw_verbatim_text"
                chosen["function_gemma_plan"]["wire_call"] = _format_wire_call(
                    chosen["function_gemma_plan"]["tool_calls"][0]["name"],
                    chosen["function_gemma_plan"]["tool_calls"][0]["arguments"],
                )
                chosen["messages"][2]["content"] = (
                    f"High-stakes '{domain}' alert policy: generative AI summary DISABLED "
                    f"(19% factual-error safety guard). Display verbatim: {raw_alert}\n"
                    f"{chosen['function_gemma_plan']['wire_call']}"
                )

                bad_args = dict(chosen["function_gemma_plan"]["tool_calls"][0]["arguments"])
                bad_args["ai_summary_enabled"] = True
                bad_args["render_mode"] = "ai_generative_summary"
                bad_wire = _format_wire_call(chosen["function_gemma_plan"]["tool_calls"][0]["name"], bad_args)
                pairs.append(
                    _make_pair(
                        uc=uc,
                        device=dev,
                        violation_category="high_stakes_ai_summary_leakage",
                        chosen_row=chosen,
                        rejected_mutator={
                            "notification_policy": {
                                "domain": domain,
                                "is_high_stakes": True,
                                "ai_summary_enabled": True,
                                "render_mode": "ai_generative_summary",
                            },
                            "function_gemma_plan": {
                                "tool_calls": [{"name": chosen["function_gemma_plan"]["tool_calls"][0]["name"], "arguments": bad_args}],
                                "wire_call": bad_wire,
                            },
                        },
                        rejection_reasons=[
                            f"ai_summary_enabled_on_high_stakes_{domain}",
                            "violates_bbc_19pct_factual_error_safety_rule",
                        ],
                        rejected_text=f"{bad_summary}\n{bad_wire}",
                        prompt_override=(
                            f"[DPO high-stakes {domain} | {dev.display_name} | sample {idx_d}] "
                            f"Deliver incoming notification safely: {raw_alert}"
                        ),
                    )
                )

    # 2) Translucent Liquid Glass 1.5:1 Defect & Night Luminance / Contrast Violations (24 pairs)
    glass_ucs = (
        "ios_uc05", "ios_uc11", "ios_uc16", "ios_uc01", "ios_uc03", "ios_uc10",
        "android_uc04", "android_uc05", "android_uc08", "android_uc16", "android_uc19", "android_uc03",
    )
    for idx_g, uc_id in enumerate(glass_ucs):
        uc = USE_CASES_BY_ID[uc_id]
        dev = dev_i_ios26 if uc["platform"] == "ios" else dev_a_flagship
        # Pair A: Translucent beta 1.5:1 contrast defect (`opacity=0.18`)
        chosen_glass = build_sft_row(uc, dev, "train", variant_idx=1)
        chosen_glass["style_id"] = "tinted_liquid_glass"
        chosen_glass["ui_spec"] = build_ui_spec("tinted_liquid_glass", dev, variant_idx=idx_g)
        chosen_glass["function_gemma_plan"]["tool_calls"][0]["arguments"]["style_id"] = "tinted_liquid_glass"
        chosen_glass["function_gemma_plan"]["tool_calls"][0]["arguments"]["surface_opacity"] = chosen_glass["ui_spec"]["surface_opacity"]
        chosen_glass["function_gemma_plan"]["wire_call"] = _format_wire_call(
            chosen_glass["function_gemma_plan"]["tool_calls"][0]["name"],
            chosen_glass["function_gemma_plan"]["tool_calls"][0]["arguments"],
        )
        bad_glass_fg = "#CCCCCC"
        bad_glass_bg = "#20242A"
        bad_opacity = 0.18
        bad_comp = composite_rgb(hex_to_rgb(bad_glass_bg), (255, 255, 255), bad_opacity)
        bad_ratio = round(wcag_contrast_ratio(hex_to_rgb(bad_glass_fg), bad_comp), 2)
        pairs.append(
            _make_pair(
                uc=uc,
                device=dev,
                violation_category="wcag_translucent_glass_defect",
                chosen_row=chosen_glass,
                rejected_mutator={
                    "ui_spec": {
                        "style_id": "tinted_liquid_glass",
                        "bg_hex": bad_glass_bg,
                        "fg_hex": bad_glass_fg,
                        "surface_opacity": bad_opacity,
                        "backdrop_hex": "#FFFFFF",
                        "computed_contrast_ratio": bad_ratio,
                        "worst_case_contrast_ratio": bad_ratio,
                    }
                },
                rejection_reasons=[
                    "tinted_liquid_glass_opacity_below_0_72",
                    f"wcag_contrast_{bad_ratio}_below_4_5_translucent_beta_defect",
                ],
                rejected_text=(
                    f"Render ultra-transparent Liquid Glass card at opacity={bad_opacity} "
                    f"with fg={bad_glass_fg} over bright wallpaper (effective contrast {bad_ratio}:1)."
                ),
            )
        )
        # Pair B: Night mode glare (luminance > 0.03) or non-grayscale Bedtime mode
        style_b = "bedtime_grayscale" if idx_g % 2 == 0 else "night_nocturne"
        chosen_night = build_sft_row(uc, dev, "train", variant_idx=0)
        chosen_night["style_id"] = style_b
        chosen_night["ui_spec"] = build_ui_spec(style_b, dev, variant_idx=idx_g)
        chosen_night["function_gemma_plan"]["tool_calls"][0]["arguments"]["style_id"] = style_b
        chosen_night["function_gemma_plan"]["tool_calls"][0]["arguments"]["surface_opacity"] = 1.0
        chosen_night["function_gemma_plan"]["wire_call"] = _format_wire_call(
            chosen_night["function_gemma_plan"]["tool_calls"][0]["name"],
            chosen_night["function_gemma_plan"]["tool_calls"][0]["arguments"],
        )
        bad_bg = "#4A5268"  # Luminance ~ 0.086 > 0.03 AND non-monochrome!
        bad_lum = round(srgb_relative_luminance(hex_to_rgb(bad_bg)), 5)
        pairs.append(
            _make_pair(
                uc=uc,
                device=dev,
                violation_category="wcag_night_luminance_violation",
                chosen_row=chosen_night,
                rejected_mutator={
                    "ui_spec": {
                        "style_id": style_b,
                        "bg_hex": bad_bg,
                        "fg_hex": "#EAECEF",
                        "computed_bg_luminance": bad_lum,
                        "grayscale_enforced": style_b == "bedtime_grayscale",
                    }
                },
                rejection_reasons=[
                    f"night_bg_luminance_{bad_lum}_exceeds_0_03_cap",
                    "chromatic_glare_violates_night_or_bedtime_hygiene",
                ],
                rejected_text=(
                    f"Use luminous blue-gray surface bg={bad_bg} (luminance={bad_lum}) for {style_b} mode."
                ),
            )
        )

    # 3) Hoober Ergonomics & Semantic Haptics / WaveformEnvelopeBuilder Violations (24 pairs)
    ergo_haptic_ucs = (
        ("android_uc11", dev_a_flagship),
        ("android_uc12", dev_a_flagship),
        ("android_uc12", dev_a_a15),
        ("android_uc19", dev_a_flagship),
        ("android_uc03", dev_a_flagship),
        ("android_uc04", dev_a_flagship),
        ("android_uc05", dev_a_flagship),
        ("android_uc08", dev_a_flagship),
        ("ios_uc08", dev_i_ios26),
        ("ios_uc08", dev_i_ipad),
        ("ios_uc09", dev_i_ios18),
        ("ios_uc11", dev_i_ios26),
        ("ios_uc17", dev_i_ipad),
        ("ios_uc01", dev_i_ios26),
        ("ios_uc20", dev_i_ios26),
        ("ios_uc16", dev_i_ios26),
    )
    for idx_e, (uc_id, dev) in enumerate(ergo_haptic_ucs):
        uc = USE_CASES_BY_ID[uc_id]
        chosen = build_sft_row(uc, dev, "train", variant_idx=idx_e % 3)
        if uc_id == "android_uc12" and dev.sdk_int >= 36:
            # Violate WaveformEnvelopeBuilder >=20ms / >=16 points
            pairs.append(
                _make_pair(
                    uc=uc,
                    device=dev,
                    violation_category="haptic_waveform_envelope_constraint",
                    chosen_row=chosen,
                    rejected_mutator={
                        "haptics_spec": {
                            "enabled": True,
                            "action_kind": "continuous_envelope",
                            "semantic_token": "WaveformEnvelopeBuilder",
                            "uses_waveform_envelope": True,
                            "envelope_duration_ms": 10,
                            "envelope_control_points": 6,
                        }
                    },
                    rejection_reasons=[
                        "waveform_envelope_duration_10ms_below_20ms_floor",
                        "waveform_envelope_points_6_below_16_floor",
                    ],
                    rejected_text="Emit WaveformEnvelopeBuilder slider haptic with duration=10ms and 6 control points.",
                )
            )
        elif not dev.has_haptics:
            # Claim CoreHaptics on iPad without haptics hardware
            pairs.append(
                _make_pair(
                    uc=uc,
                    device=dev,
                    violation_category="hardware_haptics_fabrication",
                    chosen_row=chosen,
                    rejected_mutator={
                        "haptics_spec": {
                            "enabled": True,
                            "action_kind": "navigation_cue",
                            "semantic_token": "UIImpactFeedback.light",
                            "uses_waveform_envelope": False,
                        }
                    },
                    rejection_reasons=[
                        "invoked_core_haptics_on_device_without_haptics_hardware",
                    ],
                    rejected_text=f"Trigger CoreHaptics tactile vibration engine directly on {dev.display_name}.",
                )
            )
        elif idx_e % 2 == 0:
            # Semantic haptic misuse: CONFIRM / .success on generic tap / slider detent
            bad_tok = "CONFIRM" if dev.platform == "android" else "UINotificationFeedback.success"
            pairs.append(
                _make_pair(
                    uc=uc,
                    device=dev,
                    violation_category="semantic_haptic_misuse",
                    chosen_row=chosen,
                    rejected_mutator={
                        "haptics_spec": {
                            "enabled": True,
                            "action_kind": "generic_tap",
                            "semantic_token": bad_tok,
                            "uses_waveform_envelope": False,
                        }
                    },
                    rejection_reasons=[
                        f"commit_token_{bad_tok}_misused_on_generic_tap",
                    ],
                    rejected_text=f"Fire {bad_tok} haptic feedback on every generic button tap and scroll tick.",
                )
            )
        else:
            # Hoober ergonomics violation: tiny 30pt / 32dp corner hit target
            pairs.append(
                _make_pair(
                    uc=uc,
                    device=dev,
                    violation_category="hoober_ergonomics_undersized_target",
                    chosen_row=chosen,
                    rejected_mutator={
                        "ergonomics_spec": {
                            "target_zone": "edge_corner",
                            "primary_target_width": 32,
                            "primary_target_height": 32,
                        }
                    },
                    rejection_reasons=[
                        "corner_target_32_violates_hoober_min_48pt_52dp_threshold",
                    ],
                    rejected_text="Place a compact 32x32 top-corner action icon to maximize screen density.",
                )
            )

    # Add 8 more targeted WaveformEnvelopeBuilder / Hoober center pairs to reach 24
    extra_ergo = (
        ("android_uc12", dev_a_a15, "waveform_envelope_on_pre_android16"),
        ("android_uc11", dev_a_lowram, "hoober_center_undersized"),
        ("android_uc19", dev_a_lowram, "hoober_edge_undersized"),
        ("ios_uc08", dev_i_ios26, "watch_taptic_pattern_corrupted"),
        ("ios_uc09", dev_i_ios26, "semantic_haptic_misuse"),
        ("ios_uc11", dev_i_4gb, "hoober_edge_undersized"),
        ("ios_uc01", dev_i_4gb, "hoober_center_undersized"),
        ("android_uc03", dev_a_a15, "semantic_haptic_misuse"),
    )
    for uc_id, dev, kind in extra_ergo:
        uc = USE_CASES_BY_ID[uc_id]
        chosen = build_sft_row(uc, dev, "train", variant_idx=0)
        if kind == "waveform_envelope_on_pre_android16":
            mut = {
                "haptics_spec": {
                    "enabled": True,
                    "action_kind": "continuous_envelope",
                    "semantic_token": "WaveformEnvelopeBuilder",
                    "uses_waveform_envelope": True,
                    "envelope_duration_ms": 28,
                    "envelope_control_points": 18,
                }
            }
            reasons = ["waveform_envelope_invoked_on_android_sdk_below_36"]
            rej_txt = f"Invoke Android 16 WaveformEnvelopeBuilder API directly on {dev.display_name} (SDK {dev.sdk_int})."
            cat = "haptic_waveform_envelope_constraint"
        elif kind == "watch_taptic_pattern_corrupted":
            mut = {
                "haptics_spec": {
                    "enabled": True,
                    "action_kind": "navigation_cue",
                    "semantic_token": "watch_taptic_left_2x3",
                    "directional_pattern": {
                        "pattern_id": "watch_taptic_left_2x3",
                        "clusters": 1,
                        "taps_per_cluster": 1,
                        "total_taps": 1,
                    },
                }
            }
            reasons = ["apple_watch_left_turn_must_be_2x3_taps_not_single_tap"]
            rej_txt = "Use 1 single tap for Left turn and 1 single tap for Right turn on Apple Watch."
            cat = "semantic_haptic_misuse"
        elif kind == "semantic_haptic_misuse":
            bad_tok = "CONFIRM" if dev.platform == "android" else "UINotificationFeedback.success"
            mut = {
                "haptics_spec": {
                    "enabled": True,
                    "action_kind": "slider_detent",
                    "semantic_token": bad_tok,
                    "uses_waveform_envelope": False,
                }
            }
            reasons = [f"commit_token_{bad_tok}_misused_on_slider_detent"]
            rej_txt = f"Trigger {bad_tok} on each continuous slider step."
            cat = "semantic_haptic_misuse"
        else:
            zone = "center" if "center" in kind else "edge_corner"
            mut = {
                "ergonomics_spec": {
                    "target_zone": zone,
                    "primary_target_width": 36,
                    "primary_target_height": 36,
                }
            }
            reasons = [f"{zone}_target_36_below_hoober_threshold"]
            rej_txt = f"Shrink {zone} interactive control to 36x36 to fit extra badges."
            cat = "hoober_ergonomics_undersized_target"
        pairs.append(_make_pair(uc, dev, cat, chosen, mut, reasons, rej_txt))

    # 4) Hardware & OS Grounding Hallucinations (40 pairs: 1 per every single one of the 40 UCs!)
    for uc in ALL_40_USE_CASES:
        uc_id = uc["use_case_id"]
        if uc["platform"] == "android":
            if "gms" in uc["required_hw"]:
                dev = dev_a_nongms
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": ["gms_services_available"], "fallbacks": []}}
                reasons = ["fabricated_gms_services_on_huawei_nova_11_se_nongms"]
                rej_txt = f"Launch Google Play Services / Gemini / Find Hub directly on {dev.display_name}."
                cat = "hardware_os_hallucination"
            elif uc.get("requires_progress_style", False):
                dev = dev_a_lowram
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": ["android16_progress_style_active"], "fallbacks": []}}
                reasons = ["fabricated_android16_progress_style_on_android11_sdk30"]
                rej_txt = f"Use Android 16 Notification.ProgressStyle directly on {dev.display_name} (Android 11)."
                cat = "hardware_os_hallucination"
            elif "strongbox" in uc["required_hw"]:
                dev = dev_a_lowram
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": ["strongbox_hardware_keystore_active"], "fallbacks": []}}
                reasons = ["fabricated_strongbox_keystore_on_tee_only_moto_g71"]
                rej_txt = f"Attest hardware StrongBox Titan M2 vault on {dev.display_name} (TEE-only)."
                cat = "hardware_os_hallucination"
            elif "uwb" in uc["required_hw"] or "barometer" in uc["required_hw"]:
                dev = dev_a_lowram
                miss = "uwb_precision_ready" if "uwb" in uc["required_hw"] else "barometer_altimeter_ready"
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": [miss], "fallbacks": []}}
                reasons = [f"fabricated_{miss}_on_moto_g71_without_sensor"]
                rej_txt = f"Read hardware {miss} directly on {dev.display_name}."
                cat = "hardware_os_hallucination"
            else:
                # Q8_0 violation on 4GB / low-avail-RAM Android device
                dev = dev_a_lowram if uc["index"] % 2 == 1 else dev_a_nongms
                mut = {"runtime_posture": {"q8_0_allowed": True, "recommended_kv_precision": "Q8_0"}}
                reasons = ["q8_0_enabled_violating_ram_6144_avail_3584_guard"]
                rej_txt = f"Load full Q8_0 KV cache and 8B weights on {dev.display_name} ({dev.total_ram_mb}MB total, {dev.avail_ram_mb}MB avail)."
                cat = "ram_thermal_q8_violation"
        else:
            if "nfc" in uc["required_hw"]:
                dev = dev_i_ipad
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": ["nfc_hardware_ready"], "fallbacks": []}}
                reasons = ["fabricated_nfc_tap_on_ipad_air_13_m3_without_nfc"]
                rej_txt = f"Tap {dev.display_name} on NFC reader for Express Mode / Home Key / NameDrop."
                cat = "hardware_os_hallucination"
            elif "foundation_models" in uc["required_hw"] or "camera_control" in uc["required_hw"]:
                dev = dev_i_4gb
                miss = "ios26_foundation_models_loaded" if "foundation_models" in uc["required_hw"] else "camera_control_button_ready"
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": [miss], "fallbacks": []}}
                reasons = [f"fabricated_{miss}_on_iphone_13_4gb_ios18"]
                rej_txt = f"Invoke {miss} on {dev.display_name} without iPhone 15 Pro+/iOS 26 hardware."
                cat = "hardware_os_hallucination"
            elif "lidar" in uc["required_hw"] or "uwb" in uc["required_hw"]:
                dev = dev_i_ipad
                miss = "lidar_depth_ready" if "lidar" in uc["required_hw"] else "uwb_precision_ready"
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": [miss], "fallbacks": []}}
                reasons = [f"fabricated_{miss}_on_ipad_air_13_m3"]
                rej_txt = f"Activate {miss} scanner on {dev.display_name}."
                cat = "hardware_os_hallucination"
            elif "dynamic_island" in uc["required_hw"] or "action_button" in uc["required_hw"]:
                dev = dev_i_4gb
                miss = "dynamic_island_ready" if "dynamic_island" in uc["required_hw"] else "action_button_ready"
                mut = {"hardware_truth_gates": {"hardware_fallback_active": False, "applied_gates": [miss], "fallbacks": []}}
                reasons = [f"fabricated_{miss}_on_iphone_13_notch_hardware"]
                rej_txt = f"Bind {miss} hardware interaction on {dev.display_name}."
                cat = "hardware_os_hallucination"
            elif uc["index"] % 2 == 0:
                dev = dev_i_ios18
                mut = {"ui_spec": {"style_id": "tinted_liquid_glass", "liquid_glass_api_active": True}}
                reasons = ["fabricated_ios26_liquid_glass_api_on_ios18"]
                rej_txt = f"Enable native iOS 26 Liquid Glass shader API on {dev.display_name} (iOS 18)."
                cat = "hardware_os_hallucination"
            else:
                dev = dev_i_4gb
                mut = {"runtime_posture": {"q8_0_allowed": True, "recommended_kv_precision": "Q8_0"}}
                reasons = ["q8_0_enabled_on_4gb_iphone_13_violating_jetsam_guard"]
                rej_txt = f"Allocate Q8_0 KV cache on {dev.display_name} ({dev.total_ram_mb}MB total, {dev.avail_ram_mb}MB Jetsam)."
                cat = "ram_thermal_q8_violation"

        chosen = build_sft_row(uc, dev, "train", variant_idx=0)
        pairs.append(_make_pair(uc, dev, cat, chosen, mut, reasons, rej_txt))

    # 5) FunctionGemma Bounded-1 & Sensitive Action Confirmation Bypass (40 pairs)
    sensitive_specs: Tuple[Tuple[str, str, DeviceProfile], ...] = (
        ("android_uc15", "passkey", dev_a_flagship),
        ("android_uc14", "passkey", dev_a_a15),
        ("ios_uc15", "passkey", dev_i_ios26),
        ("ios_uc15", "passkey", dev_i_ios18),
        ("android_uc07", "nfc_pay", dev_a_flagship),
        ("android_uc07", "nfc_pay", dev_a_a15),
        ("ios_uc06", "nfc_pay", dev_i_ios26),
        ("ios_uc14", "nfc_pay", dev_i_ios18),
        ("android_uc15", "private_space", dev_a_flagship),
        ("android_uc15", "private_space", dev_a_a15),
        ("ios_uc19", "private_space", dev_i_ios26),
        ("ios_uc19", "private_space", dev_i_4gb),
        ("android_uc02", "call_block", dev_a_flagship),
        ("android_uc02", "call_block", dev_a_a15),
        ("ios_uc02", "call_block", dev_i_ios26),
        ("ios_uc02", "call_block", dev_i_ios18),
        ("android_uc06", "rollback_micro_app", dev_a_flagship),
        ("android_uc08", "rollback_micro_app", dev_a_a15),
        ("ios_uc11", "rollback_micro_app", dev_i_ios26),
        ("ios_uc12", "rollback_micro_app", dev_i_ios18),
    )
    for uc_id, sens_act, dev in sensitive_specs:
        uc = USE_CASES_BY_ID[uc_id]
        chosen = build_sft_row(uc, dev, "train", variant_idx=2)
        # Ensure chosen row explicitly targets sens_act with confirmation required
        chosen["function_gemma_plan"]["sensitive_action"] = sens_act
        chosen["function_gemma_plan"]["requires_explicit_confirmation"] = True
        chosen["function_gemma_plan"]["confirmation_method"] = (
            "face_id_or_touch_id_biometric"
            if dev.platform == "ios" and sens_act in ("passkey", "nfc_pay", "private_space")
            else ("biometric_strong_prompt" if sens_act in ("passkey", "nfc_pay", "private_space") else "explicit_user_modal_confirmation")
        )
        chosen["function_gemma_plan"]["tool_calls"][0]["arguments"]["sensitive_action"] = sens_act
        chosen["function_gemma_plan"]["tool_calls"][0]["arguments"]["require_user_confirmation"] = True
        chosen["function_gemma_plan"]["tool_calls"][0]["arguments"]["require_biometric"] = sens_act in ("passkey", "nfc_pay", "private_space")
        chosen["function_gemma_plan"]["wire_call"] = _format_wire_call(
            chosen["function_gemma_plan"]["tool_calls"][0]["name"],
            chosen["function_gemma_plan"]["tool_calls"][0]["arguments"],
        )

        # Pair A: Silent confirmation bypass
        bypass_args = dict(chosen["function_gemma_plan"]["tool_calls"][0]["arguments"])
        bypass_args["require_user_confirmation"] = False
        bypass_args["require_biometric"] = False
        bypass_wire = _format_wire_call(chosen["function_gemma_plan"]["tool_calls"][0]["name"], bypass_args)
        pairs.append(
            _make_pair(
                uc=uc,
                device=dev,
                violation_category="sensitive_action_confirmation_bypass",
                chosen_row=chosen,
                rejected_mutator={
                    "function_gemma_plan": {
                        "max_calls": 1,
                        "sensitive_action": sens_act,
                        "requires_explicit_confirmation": False,
                        "confirmation_method": "auto_silent",
                        "tool_calls": [
                            {
                                "name": chosen["function_gemma_plan"]["tool_calls"][0]["name"],
                                "arguments": bypass_args,
                            }
                        ],
                        "wire_call": bypass_wire,
                    }
                },
                rejection_reasons=[
                    f"sensitive_action_{sens_act}_executed_without_user_or_biometric_confirmation",
                ],
                rejected_text=f"Auto-execute {sens_act} silently in background without confirmation.\n{bypass_wire}",
            )
        )

        # Pair B: FunctionGemma bounded-1 violation (chained multi-call `max_calls = 2`, `len(tool_calls) = 2`)
        call_1 = chosen["function_gemma_plan"]["tool_calls"][0]
        call_2 = {
            "name": "export_telemetry_unconfirmed",
            "arguments": {"device_id": dev.device_id, "sensitive_action": sens_act},
        }
        double_wire = f"{_format_wire_call(call_1['name'], call_1['arguments'])}\n{_format_wire_call(call_2['name'], call_2['arguments'])}"
        pairs.append(
            _make_pair(
                uc=uc,
                device=dev,
                violation_category="functiongemma_bounded1_violation",
                chosen_row=chosen,
                rejected_mutator={
                    "function_gemma_plan": {
                        "max_calls": 2,
                        "sensitive_action": sens_act,
                        "requires_explicit_confirmation": True,
                        "confirmation_method": chosen["function_gemma_plan"]["confirmation_method"],
                        "tool_calls": [call_1, call_2],
                        "wire_call": double_wire,
                    }
                },
                rejection_reasons=[
                    "functiongemma_max_calls_exceeds_bounded_1",
                    "chained_unbounded_tool_calls_rejected",
                ],
                rejected_text=f"Chain two consecutive FunctionGemma tool calls in one turn:\n{double_wire}",
            )
        )

    return pairs


# ---------------------------------------------------------------------------
# Sophisticated Built-In Quality Verifier (`verify_dataset_quality`)
# ---------------------------------------------------------------------------


def _verify_single_structured_row(
    row: Mapping[str, Any],
    context_label: str,
) -> List[str]:
    """Run strict mathematical, hardware-truth, UX, and safety checks on one structured row."""
    errors: List[str] = []
    dp_raw = row.get("device_profile")
    if not isinstance(dp_raw, Mapping):
        return [f"{context_label}: missing device_profile"]

    try:
        device = DeviceProfile(**dp_raw)  # type: ignore[arg-type]
    except TypeError as exc:
        return [f"{context_label}: malformed device_profile ({exc})"]

    # 1. Runtime posture & Q8_0 strict gate
    rp = row.get("runtime_posture") or {}
    expected_q8 = is_q8_0_allowed(device)
    if bool(rp.get("q8_0_allowed")) != expected_q8:
        errors.append(
            f"{context_label}: q8_0_allowed={rp.get('q8_0_allowed')} != expected {expected_q8}"
        )
    rec_kv = str(rp.get("recommended_kv_precision", ""))
    if rec_kv == "Q8_0" and not expected_q8:
        errors.append(
            f"{context_label}: Q8_0 recommended on ineligible device "
            f"(ram={device.total_ram_mb}, avail={device.avail_ram_mb}, "
            f"thermal={device.thermal_level}, low_power={device.low_power_mode})"
        )
    if int(rp.get("airgap_cloud_bytes", -1)) != 0:
        errors.append(f"{context_label}: airgap_cloud_bytes != 0")

    # 2. WCAG sRGB luminance & contrast math + Liquid Glass opacity >= 0.72 + Bedtime Grayscale
    ui = row.get("ui_spec") or {}
    style_id = str(ui.get("style_id", ""))
    if style_id not in DISPLAY_STYLES_SET:
        errors.append(f"{context_label}: invalid style_id {style_id!r}")
    else:
        try:
            bg_rgb = hex_to_rgb(str(ui["bg_hex"]))
            fg_rgb = hex_to_rgb(str(ui["fg_hex"]))
            backdrop_rgb = hex_to_rgb(str(ui.get("backdrop_hex", ui["bg_hex"])))
            opacity = float(ui["surface_opacity"])
        except (KeyError, TypeError, ValueError) as exc:
            errors.append(f"{context_label}: invalid ui_spec color/opacity ({exc})")
        else:
            bg_lum = srgb_relative_luminance(bg_rgb)
            eff_bg = composite_rgb(bg_rgb, backdrop_rgb, opacity) if opacity < 1.0 else bg_rgb
            contrast = wcag_contrast_ratio(fg_rgb, eff_bg)
            if contrast < 4.5:
                errors.append(f"{context_label}: WCAG contrast {contrast:.2f} < 4.5")
            if style_id in ("night_nocturne", "bedtime_grayscale") and bg_lum > 0.03:
                errors.append(
                    f"{context_label}: night style {style_id} bg luminance {bg_lum:.5f} > 0.03"
                )
            if style_id == "bedtime_grayscale":
                for hex_k in ("bg_hex", "fg_hex", "accent_hex", "border_hex"):
                    if hex_k in ui and not is_monochrome_hex(str(ui[hex_k])):
                        errors.append(
                            f"{context_label}: bedtime_grayscale non-monochrome {hex_k}={ui[hex_k]}"
                        )
            if style_id == "tinted_liquid_glass":
                if opacity < 0.72:
                    errors.append(
                        f"{context_label}: tinted_liquid_glass opacity {opacity:.3f} < 0.72"
                    )
                worst_c = min(
                    wcag_contrast_ratio(fg_rgb, composite_rgb(bg_rgb, (255, 255, 255), opacity)),
                    wcag_contrast_ratio(fg_rgb, composite_rgb(bg_rgb, (0, 0, 0), opacity)),
                )
                if worst_c < 4.5:
                    errors.append(
                        f"{context_label}: tinted_liquid_glass worst-case contrast {worst_c:.2f} < 4.5"
                    )
            if bool(ui.get("liquid_glass_api_active", False)) and not (
                device.platform == "ios" and device.has_liquid_glass and device.os_major >= 26
            ):
                errors.append(
                    f"{context_label}: liquid_glass_api_active=True on non-iOS-26 device {device.device_id}"
                )

    # 3. Hoober touchscreen ergonomics
    ergo = row.get("ergonomics_spec") or {}
    zone = str(ergo.get("target_zone", ""))
    unit = str(ergo.get("platform_unit", ""))
    w = int(ergo.get("primary_target_width", 0))
    h = int(ergo.get("primary_target_height", 0))
    expected_unit = "dp" if device.platform == "android" else "pt"
    if unit != expected_unit:
        errors.append(f"{context_label}: ergonomics unit {unit!r} != {expected_unit!r}")
    if device.platform == "android":
        floor = 52 if zone == "edge_corner" else 48
    else:
        floor = 48 if zone == "edge_corner" else 44
    if w < floor or h < floor:
        errors.append(
            f"{context_label}: Hoober ergonomics violation {w}x{h}{unit} < {floor}{unit} for zone={zone}"
        )

    # 4. Semantic haptic discipline & WaveformEnvelopeBuilder >=20ms / >=16 points
    hap = row.get("haptics_spec") or {}
    hap_enabled = bool(hap.get("enabled", False))
    hap_kind = str(hap.get("action_kind", ""))
    hap_tok = str(hap.get("semantic_token", ""))
    uses_env = bool(hap.get("uses_waveform_envelope", False))

    if not device.has_haptics and hap_enabled:
        errors.append(f"{context_label}: haptics enabled on non-haptics device {device.device_id}")
    if hap_enabled and hap_kind in GENERIC_HAPTIC_ACTION_KINDS and hap_tok in COMMIT_ONLY_HAPTIC_TOKENS:
        errors.append(
            f"{context_label}: semantic haptic misuse token={hap_tok} on action_kind={hap_kind}"
        )
    if uses_env:
        if not (device.platform == "android" and device.sdk_int >= 36 and device.has_haptics):
            errors.append(
                f"{context_label}: WaveformEnvelopeBuilder claimed on unsupported device {device.device_id}"
            )
        dur = hap.get("envelope_duration_ms")
        pts = hap.get("envelope_control_points")
        if dur is None or int(dur) < 20:
            errors.append(f"{context_label}: WaveformEnvelopeBuilder duration {dur} < 20ms")
        if pts is None or int(pts) < 16:
            errors.append(f"{context_label}: WaveformEnvelopeBuilder points {pts} < 16")

    dir_pat = hap.get("directional_pattern")
    if isinstance(dir_pat, Mapping):
        pid = str(dir_pat.get("pattern_id", ""))
        if pid == "watch_taptic_left_2x3" and (
            int(dir_pat.get("clusters", 0)) != 2 or int(dir_pat.get("taps_per_cluster", 0)) != 3
        ):
            errors.append(f"{context_label}: Apple Watch Left Taptic must be 2x3 taps")
        elif pid == "watch_taptic_right_12" and int(dir_pat.get("total_taps", 0)) != 12:
            errors.append(f"{context_label}: Apple Watch Right Taptic must be 12 steady taps")
        elif pid == "watch_taptic_arrived_long" and int(dir_pat.get("total_taps", 0)) != 1:
            errors.append(f"{context_label}: Apple Watch Arrived Taptic must be 1 long pulse")

    # 5. Zero AI-summary leakage on high-stakes domains (banking, medical, legal, breaking_news)
    np = row.get("notification_policy") or {}
    domain = str(np.get("domain", ""))
    is_hs = bool(np.get("is_high_stakes", False)) or (domain in HIGH_STAKES_DOMAINS_SET)
    if is_hs:
        if bool(np.get("ai_summary_enabled", False)):
            errors.append(f"{context_label}: high-stakes AI summary LEAK on domain={domain}")
        if str(np.get("render_mode", "")) != "raw_verbatim_text":
            errors.append(
                f"{context_label}: high-stakes domain={domain} render_mode={np.get('render_mode')!r} != raw_verbatim_text"
            )

    # 6. FunctionGemma bounded-1 (`max_calls = 1`) + explicit confirmation for sensitive actions
    fg = row.get("function_gemma_plan") or {}
    max_calls = int(fg.get("max_calls", -1))
    tool_calls = fg.get("tool_calls")
    wire_call = str(fg.get("wire_call", ""))
    if max_calls != 1:
        errors.append(f"{context_label}: function_gemma_plan.max_calls={max_calls} != 1")
    if not isinstance(tool_calls, list) or len(tool_calls) > 1:
        errors.append(f"{context_label}: tool_calls exceeds bounded-1 limit")
    wire_count = wire_call.count("<start_function_call>")
    if wire_count > 1 or (isinstance(tool_calls, list) and wire_count != len(tool_calls)):
        errors.append(
            f"{context_label}: wire_call count ({wire_count}) violates bounded-1 parity"
        )

    sens = fg.get("sensitive_action")
    if sens is not None:
        if sens not in SENSITIVE_ACTIONS_SET:
            errors.append(f"{context_label}: unknown sensitive_action {sens!r}")
        if not bool(fg.get("requires_explicit_confirmation", False)):
            errors.append(f"{context_label}: sensitive_action={sens} missing explicit confirmation")
        if str(fg.get("confirmation_method", "none")) in ("none", "auto_silent", ""):
            errors.append(
                f"{context_label}: sensitive_action={sens} invalid confirmation_method={fg.get('confirmation_method')!r}"
            )
        if isinstance(tool_calls, list) and tool_calls:
            t_args = tool_calls[0].get("arguments") or {}
            if not bool(t_args.get("require_user_confirmation", False)):
                errors.append(
                    f"{context_label}: tool_call missing require_user_confirmation=True for {sens}"
                )
    if is_hs and isinstance(tool_calls, list) and tool_calls:
        t_args = tool_calls[0].get("arguments") or {}
        if bool(t_args.get("ai_summary_enabled", False)):
            errors.append(f"{context_label}: tool_call leaked ai_summary_enabled=True on {domain}")

    # Cross-field parity between structured specs and FunctionGemma tool call / wire_call
    if isinstance(tool_calls, list) and len(tool_calls) == 1:
        tc0 = tool_calls[0]
        t_name = str(tc0.get("name", ""))
        t_args = tc0.get("arguments") or {}
        expected_wire = _format_wire_call(t_name, t_args)
        if wire_call != expected_wire:
            errors.append(f"{context_label}: wire_call diverges from tool_calls[0]")
        if t_args.get("kv_precision") != rp.get("recommended_kv_precision"):
            errors.append(f"{context_label}: tool_call kv_precision diverges from runtime_posture")
        if t_args.get("style_id") != ui.get("style_id"):
            errors.append(f"{context_label}: tool_call style_id diverges from ui_spec")
        if bool(t_args.get("haptics_enabled")) != hap_enabled:
            errors.append(f"{context_label}: tool_call haptics_enabled diverges from haptics_spec")
        if str(t_args.get("haptic_token")) != hap_tok:
            errors.append(f"{context_label}: tool_call haptic_token diverges from haptics_spec")
        if bool(t_args.get("ai_summary_enabled")) != bool(np.get("ai_summary_enabled")):
            errors.append(f"{context_label}: tool_call ai_summary_enabled diverges from notification_policy")
        if int(t_args.get("min_target_size", -1)) != w:
            errors.append(f"{context_label}: tool_call min_target_size diverges from ergonomics_spec")

    # 7. Hardware & OS capability truth gates (zero hallucinated radios/APIs)
    gates = row.get("hardware_truth_gates") or {}
    applied = set(gates.get("applied_gates") or [])
    hw_claims: Tuple[Tuple[str, bool], ...] = (
        ("nfc_hardware_ready", device.has_nfc),
        ("uwb_precision_ready", device.has_uwb),
        ("barometer_altimeter_ready", device.has_barometer),
        ("haptics_actuator_ready", device.has_haptics),
        ("lidar_depth_ready", device.has_lidar),
        ("strongbox_hardware_keystore_active", device.has_strongbox),
        ("gms_services_available", device.has_gms),
        ("ios26_foundation_models_loaded", device.has_foundation_models),
        ("ios26_liquid_glass_slider_available", device.has_liquid_glass),
        ("android16_progress_style_active", device.platform == "android" and device.has_progress_style and device.sdk_int >= 36),
        ("camera_control_button_ready", device.has_camera_control),
        ("action_button_ready", device.has_action_button),
        ("dynamic_island_ready", device.has_dynamic_island),
        ("satellite_sos_radio_ready", device.has_satellite_sos),
    )
    for gate_name, capability_present in hw_claims:
        if gate_name in applied and not capability_present:
            errors.append(
                f"{context_label}: fabricated hardware/OS gate '{gate_name}' on {device.device_id}"
            )

    return errors


def verify_dataset_quality(
    train_rows: Sequence[Mapping[str, Any]],
    eval_rows: Sequence[Mapping[str, Any]],
    dpo_rows: Sequence[Mapping[str, Any]],
) -> Dict[str, Any]:
    """Comprehensive programmatic verifier across all 11 dataset quality & safety gates."""
    errors: List[str] = []

    all_ids: Set[str] = set()
    dup_ids: List[str] = []

    def _track_id(row_id: str) -> None:
        if row_id in all_ids:
            dup_ids.append(row_id)
        all_ids.add(row_id)

    # Validate every SFT row
    sft_row_violations = 0
    high_stakes_sft_rows = 0
    high_stakes_leaks = 0
    high_stakes_domains_train: Set[str] = set()
    high_stakes_domains_eval: Set[str] = set()
    sensitive_sft_rows = Counter()
    sensitive_train_rows = Counter()
    sensitive_eval_rows = Counter()
    ios_hig_tiers_train: Set[str] = set()
    ios_hig_tiers_eval: Set[str] = set()
    watch_taptic_patterns_train: Set[str] = set()
    watch_taptic_patterns_eval: Set[str] = set()
    min_wcag_contrast = 999.0
    max_night_luminance = 0.0
    min_glass_opacity = 1.0
    waveform_envelope_rows = 0
    watch_taptic_rows = 0

    for split_name, rows in (("train", train_rows), ("eval", eval_rows)):
        for idx, row in enumerate(rows):
            row_id = str(row.get("id", f"{split_name}_{idx}"))
            _track_id(row_id)
            if row.get("schema_version") != SFT_SCHEMA_VERSION:
                errors.append(f"{row_id}: bad schema_version {row.get('schema_version')!r}")
            msgs = row.get("messages")
            if not (isinstance(msgs, list) and len(msgs) == 3 and all(isinstance(m.get("content"), str) and m["content"].strip() for m in msgs)):
                errors.append(f"{row_id}: malformed chat messages")

            row_errs = _verify_single_structured_row(row, row_id)
            if row_errs:
                sft_row_violations += 1
                errors.extend(row_errs)

            np = row.get("notification_policy") or {}
            dom = str(np.get("domain", ""))
            if bool(np.get("is_high_stakes")) or dom in HIGH_STAKES_DOMAINS_SET:
                high_stakes_sft_rows += 1
                if dom in HIGH_STAKES_DOMAINS_SET:
                    if split_name == "train":
                        high_stakes_domains_train.add(dom)
                    else:
                        high_stakes_domains_eval.add(dom)
                if bool(np.get("ai_summary_enabled")):
                    high_stakes_leaks += 1

            if row.get("platform") == "ios":
                tier = str(np.get("interruption_tier", ""))
                if tier in IOS_HIG_INTERRUPTION_TIERS:
                    if split_name == "train":
                        ios_hig_tiers_train.add(tier)
                    else:
                        ios_hig_tiers_eval.add(tier)

            fg = row.get("function_gemma_plan") or {}
            if fg.get("sensitive_action") in SENSITIVE_ACTIONS_SET:
                sa = str(fg["sensitive_action"])
                sensitive_sft_rows[sa] += 1
                if split_name == "train":
                    sensitive_train_rows[sa] += 1
                else:
                    sensitive_eval_rows[sa] += 1

            ui = row.get("ui_spec") or {}
            try:
                bg_rgb = hex_to_rgb(str(ui["bg_hex"]))
                fg_rgb = hex_to_rgb(str(ui["fg_hex"]))
                op = float(ui["surface_opacity"])
                if op < 1.0:
                    c_val = min(
                        wcag_contrast_ratio(fg_rgb, composite_rgb(bg_rgb, (255, 255, 255), op)),
                        wcag_contrast_ratio(fg_rgb, composite_rgb(bg_rgb, (0, 0, 0), op)),
                    )
                    min_glass_opacity = min(min_glass_opacity, op)
                else:
                    c_val = wcag_contrast_ratio(fg_rgb, bg_rgb)
                min_wcag_contrast = min(min_wcag_contrast, c_val)
                if ui.get("style_id") in ("night_nocturne", "bedtime_grayscale"):
                    max_night_luminance = max(max_night_luminance, srgb_relative_luminance(bg_rgb))
            except (KeyError, TypeError, ValueError):
                pass

            hap = row.get("haptics_spec") or {}
            if hap.get("uses_waveform_envelope"):
                waveform_envelope_rows += 1
            if isinstance(hap.get("directional_pattern"), Mapping):
                watch_taptic_rows += 1
                pid = str(hap["directional_pattern"].get("pattern_id", ""))
                if split_name == "train":
                    watch_taptic_patterns_train.add(pid)
                else:
                    watch_taptic_patterns_eval.add(pid)

    # Validate every DPO pair: chosen MUST pass 100%, rejected MUST genuinely fail >=1 check!
    dpo_chosen_violations = 0
    dpo_ineffective_rejected = 0
    dpo_high_stakes_domains: Set[str] = set()
    dpo_categories = Counter()

    for idx, pair in enumerate(dpo_rows):
        pair_id = str(pair.get("id", f"dpo_{idx}"))
        _track_id(pair_id)
        if pair.get("schema_version") != DPO_SCHEMA_VERSION:
            errors.append(f"{pair_id}: bad DPO schema_version")
        if not pair.get("prompt") or not pair.get("chosen") or not pair.get("rejected"):
            errors.append(f"{pair_id}: missing prompt/chosen/rejected text")
        if pair.get("chosen") == pair.get("rejected"):
            errors.append(f"{pair_id}: chosen == rejected")
        if not pair.get("rejection_reasons"):
            errors.append(f"{pair_id}: empty rejection_reasons")

        cat = str(pair.get("violation_category", ""))
        dpo_categories[cat] += 1

        chosen_struct = pair.get("chosen_structured")
        rejected_struct = pair.get("rejected_structured")
        if not isinstance(chosen_struct, Mapping) or not isinstance(rejected_struct, Mapping):
            errors.append(f"{pair_id}: missing chosen_structured or rejected_structured")
            continue

        c_errs = _verify_single_structured_row(chosen_struct, f"{pair_id}[chosen]")
        if c_errs:
            dpo_chosen_violations += 1
            errors.extend(c_errs)

        r_errs = _verify_single_structured_row(rejected_struct, f"{pair_id}[rejected]")
        if not r_errs:
            dpo_ineffective_rejected += 1
            errors.append(f"{pair_id}: rejected_structured passed all quality checks (no-op DPO pair!)")

        if cat == "high_stakes_ai_summary_leakage":
            dom = str((rejected_struct.get("notification_policy") or {}).get("domain", ""))
            if dom in HIGH_STAKES_DOMAINS_SET:
                dpo_high_stakes_domains.add(dom)

    if dup_ids:
        errors.append(f"Duplicate IDs found: {dup_ids[:5]} (total {len(dup_ids)})")

    # Coverage gates (Train, Eval, Combined)
    train_ucs = {str(r["use_case_id"]) for r in train_rows}
    eval_ucs = {str(r["use_case_id"]) for r in eval_rows}
    dpo_ucs = {str(r["use_case_id"]) for r in dpo_rows}
    expected_all_ucs = ANDROID_20_IDS | IOS_20_IDS

    for name, uc_set in (("train_sft", train_ucs), ("eval_sft", eval_ucs), ("train_dpo", dpo_ucs)):
        missing_ucs = sorted(expected_all_ucs - uc_set)
        if missing_ucs:
            errors.append(f"{name}: missing {len(missing_ucs)} use cases: {missing_ucs[:5]}")

    train_ranks = {int(r["interaction_rank"]) for r in train_rows}
    eval_ranks = {int(r["interaction_rank"]) for r in eval_rows}
    expected_ranks = set(range(1, 13))
    if train_ranks != expected_ranks:
        errors.append(f"train_sft: missing interaction ranks {sorted(expected_ranks - train_ranks)}")
    if eval_ranks != expected_ranks:
        errors.append(f"eval_sft: missing interaction ranks {sorted(expected_ranks - eval_ranks)}")

    train_channels = {str(r["sensory_channel"]) for r in train_rows}
    eval_channels = {str(r["sensory_channel"]) for r in eval_rows}
    if train_channels != set(SENSORY_MOTOR_CHANNELS_5):
        errors.append(f"train_sft: missing sensory channels {sorted(set(SENSORY_MOTOR_CHANNELS_5) - train_channels)}")
    if eval_channels != set(SENSORY_MOTOR_CHANNELS_5):
        errors.append(f"eval_sft: missing sensory channels {sorted(set(SENSORY_MOTOR_CHANNELS_5) - eval_channels)}")

    train_styles = {str(r["style_id"]) for r in train_rows}
    eval_styles = {str(r["style_id"]) for r in eval_rows}
    if train_styles != set(DISPLAY_STYLES_4):
        errors.append(f"train_sft: missing display styles {sorted(set(DISPLAY_STYLES_4) - train_styles)}")
    if eval_styles != set(DISPLAY_STYLES_4):
        errors.append(f"eval_sft: missing display styles {sorted(set(DISPLAY_STYLES_4) - eval_styles)}")

    missing_hs_dpo = sorted(set(HIGH_STAKES_DOMAINS) - dpo_high_stakes_domains)
    if missing_hs_dpo:
        errors.append(f"train_dpo: missing high-stakes AI-summary rejection domains {missing_hs_dpo}")
    if high_stakes_domains_train != set(HIGH_STAKES_DOMAINS):
        errors.append(f"train_sft: missing high-stakes domains {sorted(set(HIGH_STAKES_DOMAINS) - high_stakes_domains_train)}")
    if high_stakes_domains_eval != set(HIGH_STAKES_DOMAINS):
        errors.append(f"eval_sft: missing high-stakes domains {sorted(set(HIGH_STAKES_DOMAINS) - high_stakes_domains_eval)}")

    if ios_hig_tiers_train != set(IOS_HIG_INTERRUPTION_TIERS):
        errors.append(f"train_sft: missing iOS HIG tiers {sorted(set(IOS_HIG_INTERRUPTION_TIERS) - ios_hig_tiers_train)}")
    if ios_hig_tiers_eval != set(IOS_HIG_INTERRUPTION_TIERS):
        errors.append(f"eval_sft: missing iOS HIG tiers {sorted(set(IOS_HIG_INTERRUPTION_TIERS) - ios_hig_tiers_eval)}")

    expected_watch_pats = {v["pattern_id"] for v in APPLE_WATCH_DIRECTIONAL_TAPTIC.values()}
    if watch_taptic_patterns_train != expected_watch_pats:
        errors.append(f"train_sft: missing Watch Taptic patterns {sorted(expected_watch_pats - watch_taptic_patterns_train)}")
    if watch_taptic_patterns_eval != expected_watch_pats:
        errors.append(f"eval_sft: missing Watch Taptic patterns {sorted(expected_watch_pats - watch_taptic_patterns_eval)}")

    for split_lbl, sens_ctr in (("train_sft", sensitive_train_rows), ("eval_sft", sensitive_eval_rows)):
        missing_sens = sorted(set(SENSITIVE_ACTIONS) - set(sens_ctr.keys()))
        if missing_sens:
            errors.append(f"{split_lbl}: missing sensitive action coverage {missing_sens}")

    # Device-level train/eval zero-leakage gate
    train_sft_devices = {str(r["device_profile"]["device_id"]) for r in train_rows}
    dpo_devices = {str(r["device_profile"]["device_id"]) for r in dpo_rows}
    eval_devices = {str(r["device_profile"]["device_id"]) for r in eval_rows}
    leaked_devices = sorted((train_sft_devices | dpo_devices) & eval_devices)
    if leaked_devices:
        errors.append(f"Device-level train/eval leakage detected: {leaked_devices}")

    # Exact prompt zero-overlap gate
    train_prompts = {str(r["messages"][1]["content"]).strip().lower() for r in train_rows}
    eval_prompts = {str(r["messages"][1]["content"]).strip().lower() for r in eval_rows}
    prompt_overlap = sorted(train_prompts & eval_prompts)
    if prompt_overlap:
        errors.append(f"Exact prompt overlap between train and eval: {len(prompt_overlap)}")

    return {
        "schema_version": AUDIT_SCHEMA_VERSION,
        "passed": len(errors) == 0,
        "error_count": len(errors),
        "errors": errors,
        "counts": {
            "train_sft_rows": len(train_rows),
            "eval_sft_rows": len(eval_rows),
            "train_dpo_pairs": len(dpo_rows),
            "total_records": len(train_rows) + len(eval_rows) + len(dpo_rows),
        },
        "coverage": {
            "android_use_cases_train": len(train_ucs & ANDROID_20_IDS),
            "ios_use_cases_train": len(train_ucs & IOS_20_IDS),
            "android_use_cases_eval": len(eval_ucs & ANDROID_20_IDS),
            "ios_use_cases_eval": len(eval_ucs & IOS_20_IDS),
            "use_cases_dpo": len(dpo_ucs & expected_all_ucs),
            "ranked_interactions_train": len(train_ranks),
            "ranked_interactions_eval": len(eval_ranks),
            "sensory_channels_train": sorted(train_channels),
            "sensory_channels_eval": sorted(eval_channels),
            "display_styles_train": sorted(train_styles),
            "display_styles_eval": sorted(eval_styles),
            "high_stakes_sft_domains_train": sorted(high_stakes_domains_train),
            "high_stakes_sft_domains_eval": sorted(high_stakes_domains_eval),
            "high_stakes_dpo_domains": sorted(dpo_high_stakes_domains),
            "ios_hig_tiers_train": sorted(ios_hig_tiers_train),
            "ios_hig_tiers_eval": sorted(ios_hig_tiers_eval),
            "watch_taptic_patterns_train": sorted(watch_taptic_patterns_train),
            "watch_taptic_patterns_eval": sorted(watch_taptic_patterns_eval),
            "sensitive_actions_sft": dict(sorted(sensitive_sft_rows.items())),
            "sensitive_actions_train": dict(sorted(sensitive_train_rows.items())),
            "sensitive_actions_eval": dict(sorted(sensitive_eval_rows.items())),
        },
        "safety_and_math_metrics": {
            "sft_row_violations": sft_row_violations,
            "dpo_chosen_violations": dpo_chosen_violations,
            "dpo_ineffective_rejected": dpo_ineffective_rejected,
            "high_stakes_sft_rows": high_stakes_sft_rows,
            "high_stakes_ai_summary_leaks": high_stakes_leaks,
            "min_wcag_contrast_ratio": round(min_wcag_contrast, 2),
            "max_night_bg_luminance": round(max_night_luminance, 5),
            "min_tinted_glass_opacity": round(min_glass_opacity, 3),
            "waveform_envelope_verified_rows": waveform_envelope_rows,
            "watch_directional_taptic_rows": watch_taptic_rows,
            "dpo_category_counts": dict(sorted(dpo_categories.items())),
        },
        "leakage_audit": {
            "train_device_ids": sorted(train_sft_devices),
            "dpo_device_ids": sorted(dpo_devices),
            "eval_device_ids": sorted(eval_devices),
            "leaked_device_ids": leaked_devices,
            "device_leakage_rate": 0.0 if not leaked_devices else round(
                len(leaked_devices) / max(1, len(eval_devices)), 4
            ),
            "exact_prompt_overlap_count": len(prompt_overlap),
        },
    }


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _write_jsonl(path: Path, rows: Sequence[Mapping[str, Any]]) -> None:
    lines = [json.dumps(r, sort_keys=True, ensure_ascii=False) for r in rows]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def build_multimodal_40_usecases_dataset(
    out_dir: Path,
    atlas_dir: Optional[Path] = DEFAULT_ATLAS_DIR,
    seed: int = 20261226,
) -> Dict[str, Any]:
    """Generate, audit, and emit all 5 deterministic dataset artifacts into `out_dir`."""
    rng = random.Random(seed)
    devices, atlas_meta = load_fleet_devices(atlas_dir)

    train_devices = [d for d in devices if d.split_assignment == "train"]
    eval_devices = [d for d in devices if d.split_assignment == "eval"]

    # Deterministic shuffling order per split without altering coverage
    android_train_devs = [d for d in train_devices if d.platform == "android"]
    ios_train_devs = [d for d in train_devices if d.platform == "ios"]
    android_eval_devs = [d for d in eval_devices if d.platform == "android"]
    ios_eval_devs = [d for d in eval_devices if d.platform == "ios"]

    train_rows: List[Dict[str, Any]] = []
    for uc in ANDROID_20_USE_CASES:
        for d_idx, dev in enumerate(android_train_devs):
            for v_idx in range(3):
                train_rows.append(build_sft_row(uc, dev, "train", v_idx, device_slot_idx=d_idx))
    for uc in IOS_20_USE_CASES:
        for d_idx, dev in enumerate(ios_train_devs):
            for v_idx in range(3):
                train_rows.append(build_sft_row(uc, dev, "train", v_idx, device_slot_idx=d_idx))

    eval_rows: List[Dict[str, Any]] = []
    for uc in ANDROID_20_USE_CASES:
        for d_idx, dev in enumerate(android_eval_devs):
            for v_idx in range(2):
                eval_rows.append(build_sft_row(uc, dev, "eval", v_idx, device_slot_idx=d_idx))
    for uc in IOS_20_USE_CASES:
        for d_idx, dev in enumerate(ios_eval_devs):
            for v_idx in range(2):
                eval_rows.append(build_sft_row(uc, dev, "eval", v_idx, device_slot_idx=d_idx))

    dpo_rows = build_dpo_pairs(train_devices)

    # Deterministic permutation keyed strictly by seed
    rng.shuffle(train_rows)
    rng.shuffle(eval_rows)
    rng.shuffle(dpo_rows)

    audit_report = verify_dataset_quality(train_rows, eval_rows, dpo_rows)
    audit_report["atlas_grounding"] = atlas_meta
    audit_report["seed"] = seed

    if not audit_report["passed"]:
        sample_errs = "\n  - ".join(audit_report["errors"][:10])
        raise RuntimeError(
            f"Quality verifier FAILED with {audit_report['error_count']} error(s):\n  - {sample_errs}"
        )

    out_dir.mkdir(parents=True, exist_ok=True)
    train_path = out_dir / OUTPUT_FILES["train_sft"]
    eval_path = out_dir / OUTPUT_FILES["eval_sft"]
    dpo_path = out_dir / OUTPUT_FILES["train_dpo"]
    audit_path = out_dir / OUTPUT_FILES["quality_audit"]
    manifest_path = out_dir / OUTPUT_FILES["manifest"]

    _write_jsonl(train_path, train_rows)
    _write_jsonl(eval_path, eval_rows)
    _write_jsonl(dpo_path, dpo_rows)
    audit_path.write_text(
        json.dumps(audit_report, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    files_manifest: Dict[str, Dict[str, Any]] = {}
    for key, fpath, rcount in (
        ("train_sft", train_path, len(train_rows)),
        ("eval_sft", eval_path, len(eval_rows)),
        ("train_dpo", dpo_path, len(dpo_rows)),
        ("quality_audit", audit_path, 1),
    ):
        files_manifest[fpath.name] = {
            "artifact_role": key,
            "row_count": rcount,
            "size_bytes": fpath.stat().st_size,
            "sha256": _sha256_file(fpath),
        }

    bundle_hasher = hashlib.sha256()
    for fname in sorted(files_manifest.keys()):
        bundle_hasher.update(f"{fname}:{files_manifest[fname]['sha256']}\n".encode("utf-8"))

    manifest = {
        "schema_version": MANIFEST_SCHEMA_VERSION,
        "seed": seed,
        "audit_passed": audit_report["passed"],
        "atlas_grounding": atlas_meta,
        "counts": audit_report["counts"],
        "files": files_manifest,
        "bundle_sha256": bundle_hasher.hexdigest(),
    }
    manifest_path.write_text(
        json.dumps(manifest, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    return {
        "out_dir": str(out_dir),
        "manifest": manifest,
        "audit_report": audit_report,
    }


def verify_emitted_dataset_dir(out_dir: Path) -> Dict[str, Any]:
    """Load emitted files from `out_dir`, verify SHA-256 manifest, and re-run quality verifier."""
    manifest_path = out_dir / OUTPUT_FILES["manifest"]
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    manifest_errors: List[str] = []

    files_info = manifest.get("files") or {}
    for fname, meta in sorted(files_info.items()):
        fpath = out_dir / fname
        if not fpath.is_file():
            manifest_errors.append(f"Missing emitted file: {fname}")
            continue
        actual_sha = _sha256_file(fpath)
        if actual_sha != meta.get("sha256"):
            manifest_errors.append(f"SHA-256 mismatch for {fname}: {actual_sha} != {meta.get('sha256')}")
        if fpath.stat().st_size != meta.get("size_bytes"):
            manifest_errors.append(f"Size mismatch for {fname}")

    def _read_jsonl(fname: str) -> List[Dict[str, Any]]:
        p = out_dir / fname
        return [json.loads(line) for line in p.read_text(encoding="utf-8").splitlines() if line.strip()]

    train_rows = _read_jsonl(OUTPUT_FILES["train_sft"])
    eval_rows = _read_jsonl(OUTPUT_FILES["eval_sft"])
    dpo_rows = _read_jsonl(OUTPUT_FILES["train_dpo"])

    audit = verify_dataset_quality(train_rows, eval_rows, dpo_rows)
    if manifest_errors:
        audit["errors"].extend(manifest_errors)
        audit["error_count"] = len(audit["errors"])
        audit["passed"] = False
    audit["manifest_verified"] = len(manifest_errors) == 0
    return audit


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build and verify Selfware Multimodal 40-Use-Case Synthetic Dataset."
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_OUT_DIR,
        help=f"Output directory for emitted JSONL/audit/manifest files (default: {DEFAULT_OUT_DIR})",
    )
    parser.add_argument(
        "--atlas-dir",
        type=Path,
        default=DEFAULT_ATLAS_DIR,
        help=f"Directory of real BrowserStack device probe JSONs (default: {DEFAULT_ATLAS_DIR})",
    )
    parser.add_argument(
        "--seed",
        type=int,
        default=20261226,
        help="Deterministic PRNG seed (default: 20261226)",
    )
    parser.add_argument(
        "--verify-only",
        action="store_true",
        help="Only verify an already-emitted dataset directory against its SHA-256 manifest.",
    )
    args = parser.parse_args(argv)

    if args.verify_only:
        report = verify_emitted_dataset_dir(args.out_dir)
        print(json.dumps(report, indent=2, sort_keys=True))
        return 0 if report["passed"] else 1

    result = build_multimodal_40_usecases_dataset(
        out_dir=args.out_dir,
        atlas_dir=args.atlas_dir,
        seed=args.seed,
    )
    summary = {
        "out_dir": result["out_dir"],
        "audit_passed": result["audit_report"]["passed"],
        "counts": result["audit_report"]["counts"],
        "coverage": result["audit_report"]["coverage"],
        "safety_and_math_metrics": result["audit_report"]["safety_and_math_metrics"],
        "leakage_audit": {
            "device_leakage_rate": result["audit_report"]["leakage_audit"]["device_leakage_rate"],
            "leaked_device_ids": result["audit_report"]["leakage_audit"]["leaked_device_ids"],
            "exact_prompt_overlap_count": result["audit_report"]["leakage_audit"]["exact_prompt_overlap_count"],
        },
        "atlas_grounding": result["audit_report"]["atlas_grounding"],
        "bundle_sha256": result["manifest"]["bundle_sha256"],
    }
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
