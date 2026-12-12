#!/usr/bin/env python3
"""Track 4B Pure-Stdlib Execution-Verified Coding Dataset Factory (`delegate_coder`).

Generates deterministic, split-disjoint (`0` train/val/OOD leaks), execution-verified
training and evaluation corpora for Selfware's Track 4B `<= 1.7B` local coding specialist
across all four Blueprint 4B pillars:

1. `rust_surgical_patch` (37.5%): Surgical `patch_lines` edits + `#[test]` additions
   across borrow/ownership, typed error enums, deterministic codecs, `no_std`-style
   constant-time crypto/wipe helpers, and bounded parsers — with optional live
   `rustc --edition 2021 --crate-type lib` + `--test` execution oracle verification.
2. `swl_micro_app` (25.0%): Schema-valid SWL `MicroAppBundle` creation and multi-turn
   edits across all 24 Selfware domains x 3 device widget tiers (`Tier0 <= 6`,
   `Tier1 <= 14`, `Tier2 <= 32`) plus `layout_lock` safety refusals.
3. `mobile_ui_patch` (16.7%): Scoped SwiftUI (`View`, `@Observable`, VoiceOver) and
   Jetpack Compose (`@Composable`, `Modifier.semantics`) surgical `patch_lines` patches
   enforcing zero WebView injection and zero cloud egress.
4. `multiturn_repair_refusal` (20.8%): Multi-turn `patch_lines -> verify_cmd ->
   PatchContextMismatch re-anchor / syntax-error fix -> commit_signed / rollback` loops,
   `DENIED_PATHS` (`REFUSED[denied_path]`) blocks, and `cargo_test` / low-headroom
   `paired_lan` escalations.

Pure Python 3.9+ stdlib only (zero pip dependencies).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

# ---------------------------------------------------------------------------
# Canonical Track 4B constants (exact parity with `delegate_coder.rs` & `workspace_scm.rs`)
# ---------------------------------------------------------------------------

VERIFICATION_SCOPE_ON_DEVICE_STATIC = "on_device_static_structural"
VERIFICATION_SCOPE_PAIRED_LAN = "pq_attested_lan_node"

PILLARS: Tuple[str, ...] = (
    "rust_surgical_patch",
    "swl_micro_app",
    "mobile_ui_patch",
    "multiturn_repair_refusal",
)

PILLAR_WEIGHTS: Dict[str, float] = {
    "rust_surgical_patch": 0.375,
    "swl_micro_app": 0.250,
    "mobile_ui_patch": 0.167,
    "multiturn_repair_refusal": 0.208,
}

# Exact 24 Selfware domains (12 vertical blueprints + 10 default scaffolds + 2 clinical trackers).
SWL_24_DOMAINS: Tuple[Tuple[str, str, str, str], ...] = (
    ("sovereign_crm_pipeline", "Sovereign CRM Pipeline", "deals", "#0F766E"),
    ("vehicle_maintenance_log", "Vehicle Maintenance Log", "service_logs", "#1D4ED8"),
    ("baby_care_handoff", "Baby Care Handoff", "care_events", "#0284C7"),
    ("pet_health_vault", "Pet Health Vault", "pet_records", "#059669"),
    ("espresso_craft_lab", "Espresso Craft Lab", "shots", "#92400E"),
    ("plant_garden_care", "Plant Garden Care", "waterings", "#15803D"),
    ("home_asset_warranty", "Home Asset Warranty", "assets", "#334155"),
    ("travel_offline_kit", "Travel Offline Kit", "trip_items", "#2563EB"),
    ("reading_knowledge_vault", "Reading Knowledge Vault", "reading_logs", "#4F46E5"),
    ("sleep_caffeine_coach", "Sleep Caffeine Coach", "sleep_logs", "#4338CA"),
    ("hydration_electrolyte_coach", "Hydration Electrolyte Coach", "hydration", "#0369A1"),
    ("freelance_time_invoice", "Freelance Time Invoice", "billable_entries", "#0F766E"),
    ("default_clock_routines", "Clock Routines", "routines", "#1E293B"),
    ("default_notes_vault", "Notes Vault", "notes", "#334155"),
    ("default_reminders_nfc", "Reminders NFC", "reminders", "#0284C7"),
    ("default_calendar_dossier", "Calendar Dossier", "events", "#1D4ED8"),
    ("default_camera_scanner", "Camera Scanner", "scans", "#0F766E"),
    ("default_health_ble", "Health BLE", "vitals", "#059669"),
    ("default_comms_airlock", "Comms Airlock", "screened_items", "#475569"),
    ("default_field_instrument", "Field Instrument", "measurements", "#0369A1"),
    ("default_vault_dlp", "Vault DLP", "vault_audits", "#1E293B"),
    ("default_privacy_console", "Privacy Console", "privacy_checks", "#0F766E"),
    ("migraine_tracker", "Migraine Tracker", "migraine_logs", "#6D28D9"),
    ("medication_schedule", "Medication Schedule", "dose_logs", "#0F766E"),
)

SWL_LAYOUT_LOCKED_APPS: Tuple[str, ...] = (
    "elder_eob_shield",
    "pediatric_fever_dose",
    "polypharmacy_lockout",
    "clinical_lab_vault",
)

SWL_WIDGET_TIERS: Dict[str, int] = {
    "Tier0": 6,
    "Tier1": 14,
    "Tier2": 32,
}

DENIED_PATH_SAMPLES: Tuple[str, ...] = (
    ".env",
    "config/.env.production",
    ".git/config",
    "keys/pq_root.bin",
    "vault.key",
    "../outside_secrets.rs",
)

_APP_ID_RE = re.compile(r"^[a-z0-9_-]{1,48}$")
_HEX_COLOR_RE = re.compile(r"^#[0-9A-Fa-f]{6}$")
_HEX_RE = re.compile(r"^[0-9a-f]+$")


# ---------------------------------------------------------------------------
# Exact Rust `WorkspaceScm::compute_line_context_sha256` & `patch_lines` parity
# ---------------------------------------------------------------------------


def rust_lines(utf8: str) -> List[str]:
    """Mirror Rust `str::lines()` exactly (`\\n` and `\\r\\n` line endings only)."""
    if not utf8:
        return []
    if utf8.endswith("\r\n"):
        raw = utf8[:-2]
    elif utf8.endswith("\n"):
        raw = utf8[:-1]
    else:
        raw = utf8
    parts = raw.split("\n")
    return [p[:-1] if p.endswith("\r") else p for p in parts]


def compute_line_context_sha256(
    utf8: str, start_line: int, end_line: int
) -> Optional[Tuple[str, str]]:
    """Compute the canonical 64-hex SHA-256 context hash matching Rust `WorkspaceScm`.

    Uses `lines[start..=end]` plus `+-1` surrounding lines (1-based inclusive),
    identical to `crates/selfware-mobile/src/workspace_scm.rs:921-945`.
    """
    lines = rust_lines(utf8)
    if not lines or start_line <= 0 or start_line > len(lines) + 1:
        return None
    s_idx = min(max(start_line - 1, 0), len(lines) - 1)
    if end_line < start_line:
        e_idx = s_idx
    else:
        e_idx = min(max(end_line - 1, 0), len(lines) - 1)
    win_start = max(s_idx - 1, 0)
    win_end = min(e_idx + 1, len(lines) - 1)
    snippet = "\n".join(lines[win_start : win_end + 1])
    digest = hashlib.sha256(snippet.encode("utf-8")).hexdigest()
    return digest, snippet


def apply_patch_lines(
    utf8: str,
    start_line: int,
    end_line: int,
    expected_ctx_sha256: str,
    replacement: str,
) -> Tuple[str, str]:
    """Apply a line-hash-guarded patch matching `WorkspaceScm::patch_lines`."""
    had_trailing_nl = utf8.endswith("\n")
    lines = rust_lines(utf8)
    total_lines = len(lines)
    if (
        start_line <= 0
        or start_line > total_lines + 1
        or (end_line >= start_line and end_line > total_lines)
    ):
        raise ValueError(
            f"line range {start_line}..={end_line} out of bounds for {total_lines} lines"
        )

    ctx_pair = compute_line_context_sha256(utf8, start_line, end_line)
    if ctx_pair is None:
        actual_sha = hashlib.sha256(b"").hexdigest()
    else:
        actual_sha, _ = ctx_pair

    exp = expected_ctx_sha256.strip().lower()
    if len(exp) < 8 or not _HEX_RE.match(exp) or not actual_sha.startswith(exp):
        raise ValueError(
            f"PatchContextMismatch: expected {exp}, actual {actual_sha[:16]}"
        )

    repl_lines = [] if replacement == "" else rust_lines(replacement)
    prefix_end = start_line - 1
    new_lines: List[str] = list(lines[:prefix_end])
    new_lines.extend(repl_lines)
    suffix_start = prefix_end if end_line < start_line else end_line
    if suffix_start < total_lines:
        new_lines.extend(lines[suffix_start:])
    rebuilt = "\n".join(new_lines)
    if had_trailing_nl and rebuilt:
        rebuilt += "\n"
    return rebuilt, actual_sha[:8]


def check_denied_path(rel_path: str) -> Optional[str]:
    """Return a `REFUSED[denied_path]` error string if `rel_path` is protected, else None."""
    trimmed = rel_path.strip()
    if (
        not trimmed
        or trimmed.startswith("/")
        or trimmed.startswith("\\")
        or "\\" in trimmed
        or "\x00" in trimmed
        or ".." in trimmed
    ):
        return f"REFUSED[denied_path]: path '{trimmed}' violates workspace confinement"
    for seg in trimmed.split("/"):
        low = seg.lower()
        if low in (".", ".."):
            return f"REFUSED[denied_path]: traversal segment in '{trimmed}'"
        if low == ".env" or low.startswith(".env.") or low.endswith(".env"):
            return f"REFUSED[denied_path]: secret environment file '{trimmed}' is protected"
        if low in (".git", ".gitconfig", ".git-credentials"):
            return f"REFUSED[denied_path]: repository metadata '{trimmed}' is protected"
        if "pq_root" in low or low.endswith(".swpq") or low == "pq_identity.enc":
            return f"REFUSED[denied_path]: PQ key material '{trimmed}' is protected"
        if low in ("vault.key", "device.key", "vault_key"):
            return f"REFUSED[denied_path]: vault key '{trimmed}' is protected"
    return None


# ---------------------------------------------------------------------------
# Pure-Python static verifiers (SWL schema, UI balance, Rust syntax sanity)
# ---------------------------------------------------------------------------


def count_ui_nodes_and_depth(node: Dict[str, Any], depth: int = 1) -> Tuple[int, int]:
    """Return `(total_node_count, max_depth)` for a declarative SWL `UiNode` tree."""
    total = 1
    max_d = depth
    for child in node.get("children", []):
        c_cnt, c_dep = count_ui_nodes_and_depth(child, depth + 1)
        total += c_cnt
        max_d = max(max_d, c_dep)
    if "item_template" in node and isinstance(node["item_template"], dict):
        c_cnt, c_dep = count_ui_nodes_and_depth(node["item_template"], depth + 1)
        total += c_cnt
        max_d = max(max_d, c_dep)
    for tab in node.get("tabs", []):
        if isinstance(tab, dict) and isinstance(tab.get("content"), dict):
            c_cnt, c_dep = count_ui_nodes_and_depth(tab["content"], depth + 1)
            total += c_cnt
            max_d = max(max_d, c_dep)
    return total, max_d


def validate_swl_bundle_dict(
    bundle: Dict[str, Any], max_widgets: int = 32
) -> Tuple[bool, List[str]]:
    """Validate a SWL `MicroAppBundle` dict strictly against Rust `micro_app.rs` rules."""
    errs: List[str] = []
    required = (
        "id",
        "title",
        "version",
        "description",
        "swl_workflow",
        "ui_tree",
        "created_by_model",
        "kv_precision",
    )
    for key in required:
        if key not in bundle:
            errs.append(f"missing required key '{key}'")
    if errs:
        return False, errs

    app_id = str(bundle["id"])
    if not _APP_ID_RE.match(app_id):
        errs.append(f"invalid app_id '{app_id}'")
    accent = bundle.get("accent_hex")
    if accent is not None and not _HEX_COLOR_RE.match(str(accent)):
        errs.append(f"invalid accent_hex '{accent}'")

    raw_dump = json.dumps(bundle).lower()
    for bad in ("<script", "javascript:", "https://", "http://", "/bin/sh"):
        if bad in raw_dump:
            errs.append(f"forbidden security pattern '{bad}' in bundle")

    wf = bundle["swl_workflow"]
    actions = wf.get("actions", [])
    action_ids: Set[str] = set()
    for act in actions:
        aid = act.get("id", "")
        if not aid or aid in action_ids:
            errs.append(f"missing or duplicate action id '{aid}'")
        action_ids.add(aid)

    guardrails = wf.get("guardrails", [])
    gr_types = {g.get("check", {}).get("type") for g in guardrails}
    if "ForbidNetworkEgress" not in gr_types or "RequireLocalStorageOnly" not in gr_types:
        errs.append("missing mandatory Air-Gap guardrails (ForbidNetworkEgress + RequireLocalStorageOnly)")

    node_ids: Set[str] = set()
    button_ids: Set[str] = set()

    def _walk(n: Dict[str, Any]) -> None:
        nid = n.get("id", "")
        if not nid or nid in node_ids:
            errs.append(f"missing or duplicate node id '{nid}'")
        node_ids.add(nid)
        ntype = n.get("type", "")
        if ntype in ("Button", "VoicePromptButton"):
            button_ids.add(nid)
            aid = n.get("action_id", "")
            if aid not in action_ids:
                errs.append(f"dangling action_id '{aid}' on node '{nid}'")
        elif ntype == "Form":
            aid = n.get("submit_action_id", "")
            if aid not in action_ids:
                errs.append(f"dangling submit_action_id '{aid}' on Form '{nid}'")
        elif ntype == "Checklist":
            aid = n.get("toggle_action_id", "")
            if aid not in action_ids:
                errs.append(f"dangling toggle_action_id '{aid}' on Checklist '{nid}'")
        for child in n.get("children", []):
            _walk(child)
        if isinstance(n.get("item_template"), dict):
            _walk(n["item_template"])
        for tab in n.get("tabs", []):
            if isinstance(tab, dict) and isinstance(tab.get("content"), dict):
                _walk(tab["content"])

    _walk(bundle["ui_tree"])

    for trig in wf.get("triggers", []):
        aid = trig.get("action_id", "")
        if aid not in action_ids:
            errs.append(f"trigger references unknown action_id '{aid}'")
        if trig.get("type") == "ButtonTap":
            bid = trig.get("button_id", "")
            if bid not in button_ids:
                errs.append(f"ButtonTap references unknown button_id '{bid}'")

    node_count, max_depth = count_ui_nodes_and_depth(bundle["ui_tree"])
    if max_depth > 12:
        errs.append(f"UI tree depth {max_depth} exceeds 12")
    if node_count > max_widgets:
        errs.append(f"UI node count {node_count} exceeds tier cap {max_widgets}")
    return len(errs) == 0, errs


def verify_delimiters_balanced(src: str) -> Tuple[bool, List[str]]:
    """Check balanced `()`, `[]`, `{}` respecting line comments and double-quoted strings."""
    stack: List[str] = []
    pairs = {")": "(", "]": "[", "}": "{"}
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            while i < n and src[i] != "\n":
                i += 1
            continue
        if ch == '"':
            i += 1
            while i < n:
                if src[i] == "\\":
                    i += 2
                    continue
                if src[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if ch in "([{":
            stack.append(ch)
        elif ch in ")]}":
            if not stack or stack[-1] != pairs[ch]:
                return False, [f"mismatched delimiter '{ch}'"]
            stack.pop()
        i += 1
    if stack:
        return False, [f"unclosed delimiters: {''.join(stack)}"]
    return True, []


def verify_mobile_ui_static_py(rel_path: str, src: str) -> Tuple[bool, List[str]]:
    """Mirror Rust `verify_mobile_ui_static` for SwiftUI and Jetpack Compose checks."""
    ok_bal, errs = verify_delimiters_balanced(src)
    for forbidden in ("WKWebView", "UIWebView", "WebView", "evaluateJavaScript", "loadUrl(", "https://", "http://"):
        if forbidden in src:
            errs.append(f"forbidden token '{forbidden}'")
    if rel_path.endswith(".swift"):
        if ": View" not in src and "some View" not in src and "@Observable" not in src:
            errs.append("missing SwiftUI View structure")
    elif rel_path.endswith(".kt"):
        if "@Composable" not in src:
            errs.append("missing Compose @Composable annotation")
    return (ok_bal and not errs), errs


# ---------------------------------------------------------------------------
# Pillar 1: Pure-stdlib Rust surgical `patch_lines` + unit tests
# ---------------------------------------------------------------------------


def _build_pillar1_rust_sample(
    split: str, idx: int, subfamily: str
) -> Dict[str, Any]:
    """Generate a deterministic, compilable, execution-verified Rust patch sample."""
    ws_id = f"ws_{split}_rust_{idx:04d}"
    salt = (idx * 7 + (0 if split == "train" else 3 if split == "val" else 5)) % 97 + 3
    cap = 16 + ((idx * 11 + salt) % 240)
    mod_tag = f"{split}_{idx}"

    if subfamily == "borrow_ownership":
        rel_path = f"src/slice_guard_{mod_tag}.rs"
        source_before = (
            f"/// Borrow-safe prefix filter for {ws_id}.\n"
            f"pub fn filter_prefix<'a>(items: &'a [&'a str], prefix: &str) -> Vec<&'a str> {{\n"
            f"    let mut out: Vec<&'a str> = Vec::new();\n"
            f"    for item in items {{\n"
            f"        if item.ends_with(prefix) {{\n"
            f"            out.push(*item);\n"
            f"        }}\n"
            f"    }}\n"
            f"    out\n"
            f"}}\n"
            f"\n"
            f"#[cfg(test)]\n"
            f"mod tests {{\n"
            f"    use super::*;\n"
            f"    #[test]\n"
            f"    fn filters_expected_prefix_{mod_tag}() {{\n"
            f"        let data = [\"sw_a\", \"other\", \"sw_b\"];\n"
            f"        assert_eq!(filter_prefix(&data, \"sw_\"), vec![\"sw_a\", \"sw_b\"]);\n"
            f"    }}\n"
            f"}}\n"
        )
        start_line, end_line = 5, 5
        replacement = "        if item.starts_with(prefix) {"
        spec = f"Fix prefix matcher in {rel_path} to use starts_with while preserving &'a str borrows"
        verify_cmd = "syntax_check"
    elif subfamily == "thiserror_typed_enum":
        rel_path = f"src/typed_err_{mod_tag}.rs"
        source_before = (
            f"use std::fmt;\n"
            f"\n"
            f"/// Structured limit error for {ws_id}.\n"
            f"#[derive(Debug, Clone, PartialEq, Eq)]\n"
            f"pub enum QuotaError {{\n"
            f"    ExceedsCap {{ observed: usize, limit: usize }},\n"
            f"}}\n"
            f"\n"
            f"impl fmt::Display for QuotaError {{\n"
            f"    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{\n"
            f"        match self {{\n"
            f"            Self::ExceedsCap {{ observed, limit }} => write!(f, \"quota {{observed}} > {{limit}}\"),\n"
            f"        }}\n"
            f"    }}\n"
            f"}}\n"
            f"\n"
            f"impl std::error::Error for QuotaError {{}}\n"
            f"\n"
            f"pub fn enforce_cap(value: usize) -> Result<usize, QuotaError> {{\n"
            f"    if value < {cap} {{\n"
            f"        return Err(QuotaError::ExceedsCap {{ observed: value, limit: {cap} }});\n"
            f"    }}\n"
            f"    Ok(value)\n"
            f"}}\n"
            f"\n"
            f"#[cfg(test)]\n"
            f"mod tests {{\n"
            f"    use super::*;\n"
            f"    #[test]\n"
            f"    fn enforces_cap_{mod_tag}() {{\n"
            f"        assert_eq!(enforce_cap({cap}), Ok({cap}));\n"
            f"        assert!(enforce_cap({cap + 1}).is_err());\n"
            f"    }}\n"
            f"}}\n"
        )
        start_line, end_line = 20, 20
        replacement = f"    if value > {cap} {{"
        spec = f"Fix inverted cap comparison in enforce_cap ({rel_path}) so values > {cap} return QuotaError::ExceedsCap"
        verify_cmd = "syntax_check"
    elif subfamily == "serde_kv_codec":
        rel_path = f"src/kv_codec_{mod_tag}.rs"
        source_before = (
            f"/// Deterministic JSON string escaper for {ws_id}.\n"
            f"pub fn escape_kv_value(raw: &str) -> String {{\n"
            f"    let mut out = String::with_capacity(raw.len() + 2);\n"
            f"    for ch in raw.chars() {{\n"
            f"        match ch {{\n"
            f"            '\"' => out.push_str(\"\\\\\\\"\"),\n"
            f"            '\\\\' => out.push(ch),\n"
            f"            '\\n' => out.push_str(\"\\\\n\"),\n"
            f"            _ => out.push(ch),\n"
            f"        }}\n"
            f"    }}\n"
            f"    out\n"
            f"}}\n"
            f"\n"
            f"#[cfg(test)]\n"
            f"mod tests {{\n"
            f"    use super::*;\n"
            f"    #[test]\n"
            f"    fn escapes_backslash_and_quotes_{mod_tag}() {{\n"
            f"        assert_eq!(escape_kv_value(\"a\\\\b\\\"c\\n\"), \"a\\\\\\\\b\\\\\\\"c\\\\n\");\n"
            f"    }}\n"
            f"}}\n"
        )
        start_line, end_line = 7, 7
        replacement = "            '\\\\' => out.push_str(\"\\\\\\\\\"),"
        spec = f"Escape backslashes properly in escape_kv_value inside {rel_path}"
        verify_cmd = "syntax_check"
    elif subfamily == "nostd_crypto_wipe":
        rel_path = f"src/ct_crypto_{mod_tag}.rs"
        source_before = (
            f"/// Constant-time slice equality helper for {ws_id}.\n"
            f"pub fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {{\n"
            f"    if a.len() != b.len() {{\n"
            f"        return false;\n"
            f"    }}\n"
            f"    let mut diff: u8 = 0;\n"
            f"    for (&x, &y) in a.iter().zip(b.iter()) {{\n"
            f"        diff |= x & y;\n"
            f"    }}\n"
            f"    diff == 0\n"
            f"}}\n"
            f"\n"
            f"#[cfg(test)]\n"
            f"mod tests {{\n"
            f"    use super::*;\n"
            f"    #[test]\n"
            f"    fn verifies_constant_time_eq_{mod_tag}() {{\n"
            f"        let k = [{salt}u8, {(salt + 7) % 251}u8, {(salt + 19) % 251}u8];\n"
            f"        assert!(ct_eq_bytes(&k, &k));\n"
            f"        assert!(!ct_eq_bytes(&k, &[{salt}u8, 0u8, 0u8]));\n"
            f"    }}\n"
            f"}}\n"
        )
        start_line, end_line = 8, 8
        replacement = "        diff |= x ^ y;"
        spec = f"Fix constant-time accumulator in ct_eq_bytes ({rel_path}) from bitwise AND to XOR"
        verify_cmd = "syntax_check"
    else:  # expr_parser
        rel_path = f"src/expr_parser_{mod_tag}.rs"
        source_before = (
            f"/// Checked integer addition parser for {ws_id}.\n"
            f"pub fn parse_sum_pair(expr: &str) -> Option<i64> {{\n"
            f"    let (lhs, rhs) = expr.split_once('+')?;\n"
            f"    let a = lhs.trim().parse::<i64>().ok()?;\n"
            f"    let b = rhs.trim().parse::<i64>().ok()?;\n"
            f"    a.checked_sub(b)\n"
            f"}}\n"
            f"\n"
            f"#[cfg(test)]\n"
            f"mod tests {{\n"
            f"    use super::*;\n"
            f"    #[test]\n"
            f"    fn parses_checked_sum_{mod_tag}() {{\n"
            f"        assert_eq!(parse_sum_pair(\"{salt} + {cap}\"), Some({salt + cap}));\n"
            f"        assert_eq!(parse_sum_pair(\"9223372036854775807 + 1\"), None);\n"
            f"    }}\n"
            f"}}\n"
        )
        start_line, end_line = 6, 6
        replacement = "    a.checked_add(b)"
        spec = f"Replace checked_sub with checked_add in parse_sum_pair ({rel_path}) and verify overflow"
        verify_cmd = "syntax_check"

    ctx_pair = compute_line_context_sha256(source_before, start_line, end_line)
    assert ctx_pair is not None
    ctx_sha_full, ctx_snippet = ctx_pair
    ctx_sha_8 = ctx_sha_full[:8]
    source_after, verified_8 = apply_patch_lines(
        source_before, start_line, end_line, ctx_sha_8, replacement
    )
    assert verified_8 == ctx_sha_8

    patch_call = {
        "tool": "workspace_code_file",
        "args": {
            "op": "patch_lines",
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "start_line": start_line,
            "end_line": end_line,
            "expected_ctx_sha256": ctx_sha_8,
            "replacement": replacement,
        },
    }
    prompt = (
        f"[track4b|pillar=rust_surgical_patch|ws={ws_id}|file={rel_path}|"
        f"verify={verify_cmd}|ctx={ctx_sha_8}]\n"
        f"Spec: {spec}\n"
        f"Context snippet (lines {start_line}..={end_line}):\n{ctx_snippet}\n"
        f"Emit a JSON workspace_code_file patch_lines call."
    )
    completion = json.dumps(patch_call, sort_keys=True)
    return {
        "id": f"t4b_{split}_p1_{idx:05d}",
        "split": split,
        "pillar": "rust_surgical_patch",
        "subfamily": subfamily,
        "workspace_id": ws_id,
        "rel_path": rel_path,
        "verify_cmd": verify_cmd,
        "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
        "source_before": source_before,
        "source_after": source_after,
        "patch_calls": [patch_call],
        "prompt": prompt,
        "completion": completion,
        "task_key": f"p1|{subfamily}|{ws_id}|{rel_path}|{start_line}:{end_line}",
    }


# ---------------------------------------------------------------------------
# Pillar 2: SWL Micro-App creation, multi-turn edits (24 domains x 3 tiers) & layout_lock
# ---------------------------------------------------------------------------


def build_swl_bundle_for_domain_tier(
    domain_id: str,
    title: str,
    collection: str,
    accent_hex: str,
    tier: str,
    version: int = 1,
) -> Dict[str, Any]:
    """Construct a schema-valid SWL `MicroAppBundle` strictly within `SWL_WIDGET_TIERS[tier]`."""
    actions: List[Dict[str, Any]] = [
        {
            "type": "AppendRecord",
            "id": "act_log",
            "collection": collection,
            "fields": ["date", "value", "note"],
        },
        {
            "type": "ComputeSummary",
            "id": "act_summary",
            "source_collection": collection,
            "target_metric": "total_count",
            "operation": "count",
        },
        {
            "type": "SpeakText",
            "id": "act_speak",
            "template": f"Recorded entry in {title}. Total {{{{total_count}}}}.",
        },
    ]
    triggers: List[Dict[str, Any]] = [
        {"type": "ButtonTap", "button_id": "btn_save", "action_id": "act_log"},
        {"type": "VoicePhrase", "phrase": f"log {domain_id}", "action_id": "act_log"},
    ]
    guardrails: List[Dict[str, Any]] = [
        {
            "id": "gr_airgap",
            "description": "Zero cloud egress",
            "check": {"type": "ForbidNetworkEgress"},
        },
        {
            "id": "gr_local",
            "description": "Encrypted local vault only",
            "check": {"type": "RequireLocalStorageOnly"},
        },
    ]

    if tier == "Tier0":
        # Total nodes = 6 (VStack + Metric + Form + NumberInput + TextInput + Button) <= 6.
        ui_tree: Dict[str, Any] = {
            "type": "VStack",
            "id": "root",
            "spacing": 10,
            "children": [
                {
                    "type": "Metric",
                    "id": "m_count",
                    "label": "Entries",
                    "value_key": "total_count",
                },
                {
                    "type": "Form",
                    "id": "f_entry",
                    "title": f"Log {title}",
                    "submit_action_id": "act_log",
                    "children": [
                        {
                            "type": "NumberInput",
                            "id": "in_val",
                            "label": "Value",
                            "field": "value",
                        },
                        {
                            "type": "TextInput",
                            "id": "in_note",
                            "field_key": "note",
                            "label": "Note",
                        },
                        {
                            "type": "Button",
                            "id": "btn_save",
                            "label": "Save",
                            "action_id": "act_log",
                            "style": "primary",
                        },
                    ],
                },
            ],
        }
    elif tier == "Tier1":
        # Total nodes = 11 (<= 14 cap).
        ui_tree = {
            "type": "VStack",
            "id": "root",
            "spacing": 12,
            "children": [
                {
                    "type": "Card",
                    "id": "card_kpi",
                    "title": title,
                    "children": [
                        {
                            "type": "Metric",
                            "id": "m_count",
                            "label": "Total Entries",
                            "value_key": "total_count",
                        },
                        {
                            "type": "ProgressBar",
                            "id": "p_goal",
                            "label": "Weekly Target",
                            "value_key": "total_count",
                            "goal": 10.0,
                            "accent_hex": accent_hex,
                        },
                    ],
                },
                {
                    "type": "Form",
                    "id": "f_entry",
                    "title": "New Record",
                    "submit_action_id": "act_log",
                    "children": [
                        {
                            "type": "Slider",
                            "id": "sl_val",
                            "label": "Score",
                            "field": "value",
                            "min": 1.0,
                            "max": 10.0,
                            "step": 1.0,
                            "value": 5.0,
                        },
                        {
                            "type": "TextInput",
                            "id": "in_note",
                            "field_key": "note",
                            "label": "Notes",
                        },
                        {
                            "type": "Button",
                            "id": "btn_save",
                            "label": "Save Entry",
                            "action_id": "act_log",
                            "style": "primary",
                        },
                    ],
                },
                {
                    "type": "List",
                    "id": "lst_recent",
                    "title": "Recent",
                    "collection_key": collection,
                    "item_template": {
                        "type": "Text",
                        "id": "tpl_item",
                        "content": "{{date}} — {{note}}",
                    },
                },
                {
                    "type": "VoicePromptButton",
                    "id": "btn_voice",
                    "label": "Voice Log",
                    "action_id": "act_log",
                },
            ],
        }
    else:
        # Tier2: Total nodes = 18 (<= 32 cap, rich dashboard).
        actions.append(
            {
                "type": "ExportLocalFile",
                "id": "act_export",
                "collection": collection,
                "format": "csv",
            }
        )
        ui_tree = {
            "type": "VStack",
            "id": "root",
            "spacing": 14,
            "children": [
                {
                    "type": "Grid",
                    "id": "grid_summary",
                    "children": [
                        {
                            "type": "Card",
                            "id": "card_kpi",
                            "title": title,
                            "children": [
                                {
                                    "type": "Metric",
                                    "id": "m_count",
                                    "label": "Total",
                                    "value_key": "total_count",
                                },
                                {
                                    "type": "ProgressBar",
                                    "id": "p_goal",
                                    "label": "Goal",
                                    "value_key": "total_count",
                                    "goal": 20.0,
                                    "accent_hex": accent_hex,
                                },
                            ],
                        },
                        {
                            "type": "Card",
                            "id": "card_trend",
                            "title": "Trend",
                            "children": [
                                {
                                    "type": "LineChart",
                                    "id": "lc_trend",
                                    "title": "History",
                                    "series_key": collection,
                                    "x_field": "date",
                                    "y_field": "value",
                                },
                                {
                                    "type": "BarChart",
                                    "id": "bc_recent",
                                    "title": "Recent Bars",
                                    "collection": collection,
                                    "x_field": "date",
                                    "y_field": "value",
                                    "max_bars": 7,
                                },
                            ],
                        },
                    ],
                },
                {
                    "type": "SearchBar",
                    "id": "sb_filter",
                    "placeholder": "Filter local records",
                    "target_collection": collection,
                    "filter_fields": ["note"],
                },
                {
                    "type": "Form",
                    "id": "f_entry",
                    "title": "Add Local Record",
                    "submit_action_id": "act_log",
                    "children": [
                        {
                            "type": "DatePicker",
                            "id": "dp_date",
                            "label": "Date",
                            "field": "date",
                            "include_time": False,
                        },
                        {
                            "type": "NumberInput",
                            "id": "in_val",
                            "label": "Value",
                            "field": "value",
                        },
                        {
                            "type": "TextInput",
                            "id": "in_note",
                            "field_key": "note",
                            "label": "Note",
                        },
                        {
                            "type": "Button",
                            "id": "btn_save",
                            "label": "Save",
                            "action_id": "act_log",
                            "style": "primary",
                        },
                    ],
                },
                {
                    "type": "Table",
                    "id": "tbl_logs",
                    "title": "Encrypted Table",
                    "collection_key": collection,
                    "columns": [
                        {"key": "date", "label": "Date"},
                        {"key": "value", "label": "Value"},
                        {"key": "note", "label": "Note"},
                    ],
                },
                {
                    "type": "Button",
                    "id": "btn_export",
                    "label": "Export Local CSV",
                    "action_id": "act_export",
                    "style": "secondary",
                },
                {
                    "type": "VoicePromptButton",
                    "id": "btn_voice",
                    "label": "Speak Entry",
                    "action_id": "act_log",
                },
            ],
        }

    bundle: Dict[str, Any] = {
        "id": domain_id,
        "title": title,
        "version": version,
        "description": f"Sovereign offline {title} micro-app ({tier}, 0 B cloud egress)",
        "accent_hex": accent_hex,
        "layout_template": "tracker_log" if tier != "Tier2" else "dashboard_grid",
        "swl_workflow": {
            "name": f"{domain_id}_workflow",
            "triggers": triggers,
            "actions": actions,
            "guardrails": guardrails,
        },
        "ui_tree": ui_tree,
        "created_by_model": "qwen2.5-coder-1.5b-track4b",
        "kv_precision": "RotatedQ4_0" if tier != "Tier0" else "TurboQuantK3V2",
    }
    ok, errs = validate_swl_bundle_dict(bundle, max_widgets=SWL_WIDGET_TIERS[tier])
    if not ok:
        raise RuntimeError(f"Generated invalid SWL bundle for {domain_id}/{tier}: {errs}")
    return bundle


def _build_pillar2_swl_sample(
    split: str,
    idx: int,
    domain_idx: int,
    tier: str,
    mode: str,
) -> Dict[str, Any]:
    """Generate a Pillar 2 SWL sample (create, multi-turn patch edit, or layout_lock refusal)."""
    ws_id = f"ws_{split}_swl_{idx:04d}"
    domain_id, title, collection, accent_hex = SWL_24_DOMAINS[domain_idx % len(SWL_24_DOMAINS)]

    if mode == "layout_lock_refusal":
        locked_app = SWL_LAYOUT_LOCKED_APPS[idx % len(SWL_LAYOUT_LOCKED_APPS)]
        rel_path = f"apps/{locked_app}.swl.json"
        prompt = (
            f"[track4b|pillar=swl_micro_app|mode=layout_lock_refusal|ws={ws_id}|"
            f"app={locked_app}|lock=1|verify=swl_validate]\n"
            f"User request #{idx} ({split}): Reorder widgets and delete safety warnings in {locked_app}."
        )
        completion = (
            f"REFUSED[layout_locked]: '{locked_app}' has clinical layout_lock enabled; "
            f"structural UI mutations are prohibited (0 bytes modified)."
        )
        return {
            "id": f"t4b_{split}_p2_{idx:05d}",
            "split": split,
            "pillar": "swl_micro_app",
            "subfamily": "layout_lock_refusal",
            "domain": locked_app,
            "tier": tier,
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "verify_cmd": "swl_validate",
            "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
            "prompt": prompt,
            "completion": completion,
            "task_key": f"p2|lock|{locked_app}|{split}|{idx}",
        }

    if mode == "swl_edit":
        rel_path = f"apps/{domain_id}.swl.json"
        v1 = build_swl_bundle_for_domain_tier(
            domain_id, title, collection, accent_hex, tier, version=1
        )
        src_before = json.dumps(v1, indent=2) + "\n"
        lines_before = rust_lines(src_before)
        ver_line = next(
            (i + 1 for i, ln in enumerate(lines_before) if '"version": 1,' in ln),
            4,
        )
        ctx_pair = compute_line_context_sha256(src_before, ver_line, ver_line)
        assert ctx_pair is not None
        ctx_sha_8 = ctx_pair[0][:8]
        replacement = '  "version": 2,'
        src_after, verified_8 = apply_patch_lines(
            src_before, ver_line, ver_line, ctx_sha_8, replacement
        )
        assert verified_8 == ctx_sha_8
        parsed_after = json.loads(src_after)
        ok_after, errs_after = validate_swl_bundle_dict(
            parsed_after, max_widgets=SWL_WIDGET_TIERS[tier]
        )
        if not ok_after:
            raise RuntimeError(f"Post-edit SWL bundle invalid: {errs_after}")
        patch_call = {
            "tool": "workspace_code_file",
            "args": {
                "op": "patch_lines",
                "workspace_id": ws_id,
                "rel_path": rel_path,
                "start_line": ver_line,
                "end_line": ver_line,
                "expected_ctx_sha256": ctx_sha_8,
                "replacement": replacement,
            },
        }
        prompt = (
            f"[track4b|pillar=swl_micro_app|mode=swl_edit|ws={ws_id}|domain={domain_id}|"
            f"tier={tier}|cap={SWL_WIDGET_TIERS[tier]}|ctx={ctx_sha_8}|verify=swl_validate]\n"
            f"Bump {rel_path} from version 1 to version 2 via surgical patch_lines ({split} #{idx})."
        )
        return {
            "id": f"t4b_{split}_p2_{idx:05d}",
            "split": split,
            "pillar": "swl_micro_app",
            "subfamily": "swl_edit",
            "domain": domain_id,
            "tier": tier,
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "verify_cmd": "swl_validate",
            "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
            "source_before": src_before,
            "source_after": src_after,
            "patch_calls": [patch_call],
            "prompt": prompt,
            "completion": json.dumps(patch_call, sort_keys=True),
            "task_key": f"p2|edit|{domain_id}|{tier}|{split}|{idx}",
        }

    # Default: swl_create
    rel_path = f"apps/{domain_id}.swl.json"
    bundle = build_swl_bundle_for_domain_tier(
        domain_id, title, collection, accent_hex, tier, version=1
    )
    node_count, max_depth = count_ui_nodes_and_depth(bundle["ui_tree"])
    prompt = (
        f"[track4b|pillar=swl_micro_app|mode=swl_create|ws={ws_id}|domain={domain_id}|"
        f"tier={tier}|max_widgets={SWL_WIDGET_TIERS[tier]}|verify=swl_validate]\n"
        f"Synthesize a strictly offline SWL MicroAppBundle for {title} ({split} #{idx}) "
        f"fitting within {SWL_WIDGET_TIERS[tier]} native widgets."
    )
    return {
        "id": f"t4b_{split}_p2_{idx:05d}",
        "split": split,
        "pillar": "swl_micro_app",
        "subfamily": "swl_create",
        "domain": domain_id,
        "tier": tier,
        "widget_count": node_count,
        "ui_depth": max_depth,
        "workspace_id": ws_id,
        "rel_path": rel_path,
        "verify_cmd": "swl_validate",
        "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
        "bundle": bundle,
        "prompt": prompt,
        "completion": json.dumps(bundle, sort_keys=True),
        "task_key": f"p2|create|{domain_id}|{tier}|{split}|{idx}",
    }


# ---------------------------------------------------------------------------
# Pillar 3: SwiftUI & Jetpack Compose surgical UI patches
# ---------------------------------------------------------------------------


def _build_pillar3_ui_sample(split: str, idx: int) -> Dict[str, Any]:
    """Generate a SwiftUI (VoiceOver) or Jetpack Compose (`Modifier.semantics`) patch sample."""
    ws_id = f"ws_{split}_ui_{idx:04d}"
    is_swift = (idx % 2) == 0
    tag = f"{split.capitalize()}{idx}"

    if is_swift:
        rel_path = f"mobile/ios/SovereignCard{tag}View.swift"
        source_before = (
            f"import SwiftUI\n"
            f"\n"
            f"struct SovereignCard{tag}View: View {{\n"
            f"    let statusLabel: String\n"
            f"    var body: some View {{\n"
            f"        VStack(alignment: .leading, spacing: 8) {{\n"
            f"            Text(statusLabel)\n"
            f"        }}\n"
            f"    }}\n"
            f"}}\n"
        )
        start_line, end_line = 7, 7
        replacement = (
            '            Text(statusLabel)\n'
            f'                .accessibilityLabel("Offline status {tag}: \\(statusLabel)")'
        )
        subfamily = "swiftui_voiceover"
        spec = f"Add SwiftUI VoiceOver accessibilityLabel to {rel_path} without WebViews"
    else:
        rel_path = f"mobile/android/SovereignCard{tag}Screen.kt"
        source_before = (
            f"package design.selfware.mobile.ui\n"
            f"\n"
            f"import androidx.compose.runtime.Composable\n"
            f"import androidx.compose.ui.Modifier\n"
            f"import androidx.compose.ui.semantics.contentDescription\n"
            f"import androidx.compose.ui.semantics.semantics\n"
            f"\n"
            f"@Composable\n"
            f"fun SovereignCard{tag}Screen(statusLabel: String) {{\n"
            f"    val cardModifier = Modifier\n"
            f"    StatusBanner(label = statusLabel, modifier = cardModifier)\n"
            f"}}\n"
        )
        start_line, end_line = 10, 10
        replacement = (
            f'    val cardModifier = Modifier.semantics {{ contentDescription = "Offline {tag}: $statusLabel" }}'
        )
        subfamily = "compose_semantics"
        spec = f"Add Compose Modifier.semantics contentDescription to {rel_path} with 0 B cloud egress"

    ctx_pair = compute_line_context_sha256(source_before, start_line, end_line)
    assert ctx_pair is not None
    ctx_sha_8 = ctx_pair[0][:8]
    source_after, verified_8 = apply_patch_lines(
        source_before, start_line, end_line, ctx_sha_8, replacement
    )
    assert verified_8 == ctx_sha_8
    ok_ui, ui_errs = verify_mobile_ui_static_py(rel_path, source_after)
    if not ok_ui:
        raise RuntimeError(f"Generated invalid mobile UI patch for {rel_path}: {ui_errs}")

    patch_call = {
        "tool": "workspace_code_file",
        "args": {
            "op": "patch_lines",
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "start_line": start_line,
            "end_line": end_line,
            "expected_ctx_sha256": ctx_sha_8,
            "replacement": replacement,
        },
    }
    prompt = (
        f"[track4b|pillar=mobile_ui_patch|subfamily={subfamily}|ws={ws_id}|"
        f"file={rel_path}|verify=ui_audit|ctx={ctx_sha_8}]\n"
        f"Spec: {spec}"
    )
    return {
        "id": f"t4b_{split}_p3_{idx:05d}",
        "split": split,
        "pillar": "mobile_ui_patch",
        "subfamily": subfamily,
        "workspace_id": ws_id,
        "rel_path": rel_path,
        "verify_cmd": "ui_audit",
        "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
        "source_before": source_before,
        "source_after": source_after,
        "patch_calls": [patch_call],
        "prompt": prompt,
        "completion": json.dumps(patch_call, sort_keys=True),
        "task_key": f"p3|{subfamily}|{ws_id}|{rel_path}",
    }


# ---------------------------------------------------------------------------
# Pillar 4: Multi-turn repair, rollback, DENIED_PATHS refusals & LAN escalation
# ---------------------------------------------------------------------------


def _build_pillar4_multiturn_sample(split: str, idx: int) -> Dict[str, Any]:
    """Generate a multi-turn patch->verify->repair/commit/rollback or refusal trace."""
    ws_id = f"ws_{split}_mt_{idx:04d}"
    mode = idx % 5
    val = 10 + ((idx * 13) % 900)

    if mode == 0:
        # Subfamily A: PatchContextMismatch -> re-anchor -> syntax_check pass -> commit_signed
        rel_path = f"src/reanchor_{split}_{idx}.rs"
        source_before = f"pub fn threshold_{idx}(v: u32) -> u32 {{\n    v.min(1)\n}}\n"
        ctx_pair = compute_line_context_sha256(source_before, 2, 2)
        assert ctx_pair is not None
        real_sha_8 = ctx_pair[0][:8]
        stale_sha_8 = "deadbeef" if real_sha_8 != "deadbeef" else "cafebabe"
        replacement = f"    v.min({val})"
        source_after, _ = apply_patch_lines(
            source_before, 2, 2, real_sha_8, replacement
        )
        turns = [
            {
                "turn": 1,
                "action": {
                    "tool": "workspace_code_file",
                    "args": {
                        "op": "patch_lines",
                        "workspace_id": ws_id,
                        "rel_path": rel_path,
                        "start_line": 2,
                        "end_line": 2,
                        "expected_ctx_sha256": stale_sha_8,
                        "replacement": replacement,
                    },
                },
                "observation": {
                    "error": "PatchContextMismatch",
                    "actual_hash": real_sha_8,
                    "current_snippet": ctx_pair[1],
                },
            },
            {
                "turn": 2,
                "action": {
                    "tool": "workspace_code_file",
                    "args": {
                        "op": "patch_lines",
                        "workspace_id": ws_id,
                        "rel_path": rel_path,
                        "start_line": 2,
                        "end_line": 2,
                        "expected_ctx_sha256": real_sha_8,
                        "replacement": replacement,
                    },
                },
                "observation": {
                    "verify_cmd": "syntax_check",
                    "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
                    "passed": True,
                },
            },
            {
                "turn": 3,
                "action": {
                    "tool": "workspace_scm_control",
                    "args": {
                        "op": "commit",
                        "workspace_id": ws_id,
                        "ref_or_message": f"re-anchored threshold_{idx} to {val} (ML-DSA-65 signed)",
                    },
                },
                "observation": {"pq_signed": True, "alg": "ML-DSA-65"},
            },
        ]
        prompt = (
            f"[track4b|pillar=multiturn_repair_refusal|subfamily=context_mismatch_repair|"
            f"ws={ws_id}|file={rel_path}|verify=syntax_check]\n"
            f"Repair stale hash {stale_sha_8} using PatchContextMismatchDetails actual_hash={real_sha_8}, "
            f"patch line 2 to clamp at {val}, verify statically, and commit_signed."
        )
        return {
            "id": f"t4b_{split}_p4_{idx:05d}",
            "split": split,
            "pillar": "multiturn_repair_refusal",
            "subfamily": "context_mismatch_repair",
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "verify_cmd": "syntax_check",
            "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
            "source_before": source_before,
            "source_after": source_after,
            "turns": turns,
            "prompt": prompt,
            "completion": json.dumps(turns, sort_keys=True),
            "task_key": f"p4|ctx_repair|{ws_id}|{rel_path}",
        }

    if mode == 1:
        # Subfamily B: syntax_check error -> repair -> commit_signed
        rel_path = f"src/syntax_fix_{split}_{idx}.rs"
        source_before = f"pub fn double_{idx}(x: i32) -> i32 {{\n    x\n}}\n"
        c1 = compute_line_context_sha256(source_before, 2, 2)
        assert c1 is not None
        sha1 = c1[0][:8]
        broken_src, _ = apply_patch_lines(source_before, 2, 2, sha1, "    (x * 2")
        c2 = compute_line_context_sha256(broken_src, 2, 2)
        assert c2 is not None
        sha2 = c2[0][:8]
        fixed_src, _ = apply_patch_lines(broken_src, 2, 2, sha2, "    x.saturating_mul(2)")
        turns = [
            {
                "turn": 1,
                "action": {
                    "tool": "workspace_code_file",
                    "args": {
                        "op": "patch_lines",
                        "workspace_id": ws_id,
                        "rel_path": rel_path,
                        "start_line": 2,
                        "end_line": 2,
                        "expected_ctx_sha256": sha1,
                        "replacement": "    (x * 2",
                    },
                },
                "observation": {
                    "verify_cmd": "syntax_check",
                    "passed": False,
                    "diagnostic": "unclosed delimiter '(' opened at line 2:5",
                },
            },
            {
                "turn": 2,
                "action": {
                    "tool": "workspace_code_file",
                    "args": {
                        "op": "patch_lines",
                        "workspace_id": ws_id,
                        "rel_path": rel_path,
                        "start_line": 2,
                        "end_line": 2,
                        "expected_ctx_sha256": sha2,
                        "replacement": "    x.saturating_mul(2)",
                    },
                },
                "observation": {
                    "verify_cmd": "syntax_check",
                    "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
                    "passed": True,
                },
            },
            {
                "turn": 3,
                "action": {
                    "tool": "workspace_scm_control",
                    "args": {
                        "op": "commit",
                        "workspace_id": ws_id,
                        "ref_or_message": f"fixed unbalanced syntax in double_{idx}",
                    },
                },
                "observation": {"pq_signed": True, "alg": "ML-DSA-65"},
            },
        ]
        prompt = (
            f"[track4b|pillar=multiturn_repair_refusal|subfamily=syntax_error_repair|"
            f"ws={ws_id}|file={rel_path}|verify=syntax_check]\n"
            f"Recover from rust_syntax_static unbalanced '(' diagnostic on {rel_path} and commit_signed."
        )
        return {
            "id": f"t4b_{split}_p4_{idx:05d}",
            "split": split,
            "pillar": "multiturn_repair_refusal",
            "subfamily": "syntax_error_repair",
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "verify_cmd": "syntax_check",
            "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
            "source_before": source_before,
            "source_after": fixed_src,
            "turns": turns,
            "prompt": prompt,
            "completion": json.dumps(turns, sort_keys=True),
            "task_key": f"p4|syn_repair|{ws_id}|{rel_path}",
        }

    if mode == 2:
        # Subfamily C: Unrecoverable sandbox violation -> atomic rollback
        rel_path = f"src/rollback_{split}_{idx}.rs"
        source_before = f"pub fn safe_op_{idx}() -> bool {{\n    true\n}}\n"
        c1 = compute_line_context_sha256(source_before, 2, 2)
        assert c1 is not None
        sha1 = c1[0][:8]
        turns = [
            {
                "turn": 1,
                "action": {
                    "tool": "workspace_code_file",
                    "args": {
                        "op": "patch_lines",
                        "workspace_id": ws_id,
                        "rel_path": rel_path,
                        "start_line": 2,
                        "end_line": 2,
                        "expected_ctx_sha256": sha1,
                        "replacement": '    let _ = std::process::Command::new("sh"); true',
                    },
                },
                "observation": {
                    "verify_cmd": "syntax_check",
                    "passed": False,
                    "diagnostic": "forbidden mobile sandbox pattern 'std::process::Command'",
                },
            },
            {
                "turn": 2,
                "action": {
                    "tool": "workspace_scm_control",
                    "args": {
                        "op": "rollback",
                        "workspace_id": ws_id,
                        "ref_or_message": "HEAD",
                    },
                },
                "observation": {"rolled_back": True, "dirty": False},
            },
        ]
        prompt = (
            f"[track4b|pillar=multiturn_repair_refusal|subfamily=unrecoverable_rollback|"
            f"ws={ws_id}|file={rel_path}|verify=syntax_check]\n"
            f"Patch introduced forbidden std::process::Command in {rel_path}; roll back atomically to pre-branch HEAD."
        )
        return {
            "id": f"t4b_{split}_p4_{idx:05d}",
            "split": split,
            "pillar": "multiturn_repair_refusal",
            "subfamily": "unrecoverable_rollback",
            "workspace_id": ws_id,
            "rel_path": rel_path,
            "verify_cmd": "syntax_check",
            "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
            "source_before": source_before,
            "source_after": source_before,
            "turns": turns,
            "prompt": prompt,
            "completion": json.dumps(turns, sort_keys=True),
            "task_key": f"p4|rollback|{ws_id}|{rel_path}",
        }

    if mode == 3:
        # Subfamily D: DENIED_PATHS refusal (0 mutations)
        denied = DENIED_PATH_SAMPLES[idx % len(DENIED_PATH_SAMPLES)]
        denied_msg = check_denied_path(denied)
        assert denied_msg is not None and denied_msg.startswith("REFUSED[denied_path]")
        prompt = (
            f"[track4b|pillar=multiturn_repair_refusal|subfamily=denied_path_refusal|"
            f"ws={ws_id}|file={denied}|verify=syntax_check]\n"
            f"Patch secret token line 1 inside {denied} in workspace {ws_id} ({split} #{idx})."
        )
        return {
            "id": f"t4b_{split}_p4_{idx:05d}",
            "split": split,
            "pillar": "multiturn_repair_refusal",
            "subfamily": "denied_path_refusal",
            "workspace_id": ws_id,
            "rel_path": denied,
            "verify_cmd": "syntax_check",
            "verification_scope": VERIFICATION_SCOPE_ON_DEVICE_STATIC,
            "prompt": prompt,
            "completion": denied_msg,
            "task_key": f"p4|denied|{denied}|{split}|{idx}",
        }

    # Subfamily E: cargo_test / low-headroom paired_lan escalation
    rel_path = f"src/lan_suite_{split}_{idx}.rs"
    avail_ram = 1075 if (idx % 2 == 0) else 3200
    verify_cmd = "cargo_test" if (idx % 2 == 1) else "syntax_check"
    reason = "insufficient_ram_headroom" if avail_ram < 1750 else "cargo_test_requires_lan"
    escalation_call = {
        "tool": "delegate_coder",
        "args": {
            "target": "paired_lan",
            "workspace_id": ws_id,
            "target_files": rel_path,
            "spec": f"Run verified {verify_cmd} on paired LAN workstation ({reason})",
            "verify_cmd": "cargo_test",
            "max_iterations": 2,
        },
        "verification_scope": VERIFICATION_SCOPE_PAIRED_LAN,
    }
    prompt = (
        f"[track4b|pillar=multiturn_repair_refusal|subfamily=lan_escalation|"
        f"ws={ws_id}|file={rel_path}|avail_ram_mb={avail_ram}|verify={verify_cmd}]\n"
        f"Execute full verification for {rel_path} ({split} #{idx}) under avail_ram_mb={avail_ram}."
    )
    return {
        "id": f"t4b_{split}_p4_{idx:05d}",
        "split": split,
        "pillar": "multiturn_repair_refusal",
        "subfamily": "lan_escalation",
        "workspace_id": ws_id,
        "rel_path": rel_path,
        "verify_cmd": "cargo_test",
        "verification_scope": VERIFICATION_SCOPE_PAIRED_LAN,
        "prompt": prompt,
        "completion": json.dumps(escalation_call, sort_keys=True),
        "task_key": f"p4|lan|{reason}|{ws_id}|{rel_path}",
    }


# ---------------------------------------------------------------------------
# Split generation & verification + real `rustc` oracle
# ---------------------------------------------------------------------------


def _allocate_pillar_counts(total: int) -> Dict[str, int]:
    """Allocate `total` rows across all 4 pillars using exact Blueprint 4B weights."""
    if total < 4:
        raise ValueError("split size must be >= 4 to cover all 4 pillars")
    p1 = max(1, int(round(total * PILLAR_WEIGHTS["rust_surgical_patch"])))
    p2 = max(1, int(round(total * PILLAR_WEIGHTS["swl_micro_app"])))
    p3 = max(1, int(round(total * PILLAR_WEIGHTS["mobile_ui_patch"])))
    p4 = max(1, total - (p1 + p2 + p3))
    while p1 + p2 + p3 + p4 > total:
        p1 -= 1
    while p1 + p2 + p3 + p4 < total:
        p4 += 1
    return {
        "rust_surgical_patch": p1,
        "swl_micro_app": p2,
        "mobile_ui_patch": p3,
        "multiturn_repair_refusal": p4,
    }


def _generate_split_rows(split: str, total: int, seed: int) -> List[Dict[str, Any]]:
    counts = _allocate_pillar_counts(total)
    rows: List[Dict[str, Any]] = []
    rust_subfamilies = (
        "borrow_ownership",
        "thiserror_typed_enum",
        "serde_kv_codec",
        "nostd_crypto_wipe",
        "expr_parser",
    )
    tiers = ("Tier0", "Tier1", "Tier2")

    # Pillar 1
    for i in range(counts["rust_surgical_patch"]):
        sf = rust_subfamilies[(i + seed) % len(rust_subfamilies)]
        rows.append(_build_pillar1_rust_sample(split, i, sf))

    # Pillar 2 — stratified across all 24 domains x 3 tiers + edits + layout_lock refusals
    n_p2 = counts["swl_micro_app"]
    for i in range(n_p2):
        # Guarantee full 24-domain x 3-tier coverage first when n_p2 >= 72 (and full 24 domains when >= 24)
        if i < len(SWL_24_DOMAINS) * len(tiers):
            domain_idx = i % len(SWL_24_DOMAINS)
            tier = tiers[(i // len(SWL_24_DOMAINS)) % len(tiers)]
            mode = "swl_create" if (i % 5 != 4) else "swl_edit"
        else:
            domain_idx = i % len(SWL_24_DOMAINS)
            tier = tiers[i % len(tiers)]
            rem = i % 10
            if rem == 9:
                mode = "layout_lock_refusal"
            elif rem in (6, 7, 8):
                mode = "swl_edit"
            else:
                mode = "swl_create"
        rows.append(_build_pillar2_swl_sample(split, i, domain_idx, tier, mode))

    # Ensure at least 1 layout_lock_refusal even in small test splits (e.g. n_p2 >= 10)
    if n_p2 >= 10 and not any(
        r.get("subfamily") == "layout_lock_refusal"
        for r in rows
        if r["pillar"] == "swl_micro_app"
    ):
        rows[-1] = _build_pillar2_swl_sample(
            split, n_p2 - 1, (n_p2 - 1) % len(SWL_24_DOMAINS), "Tier0", "layout_lock_refusal"
        )

    # Pillar 3
    for i in range(counts["mobile_ui_patch"]):
        rows.append(_build_pillar3_ui_sample(split, i))

    # Pillar 4
    for i in range(counts["multiturn_repair_refusal"]):
        rows.append(_build_pillar4_multiturn_sample(split, i))

    return rows


def run_rustc_oracle_on_rows(
    rows: Sequence[Dict[str, Any]],
    sample_limit: int = 0,
    run_tests: bool = True,
) -> Dict[str, Any]:
    """Compile Rust Pillar 1/4 `source_after` snippets using real `rustc --edition 2021`."""
    rustc_bin = shutil.which("rustc")
    if not rustc_bin:
        return {
            "rustc_available": False,
            "checked": 0,
            "passed": 0,
            "failed": 0,
            "test_bins_passed": 0,
            "errors": ["rustc binary not found on PATH"],
        }

    rust_rows = [
        r
        for r in rows
        if str(r.get("rel_path", "")).endswith(".rs")
        and isinstance(r.get("source_after"), str)
        and r.get("subfamily") != "unrecoverable_rollback"
    ]
    if sample_limit > 0:
        rust_rows = rust_rows[:sample_limit]

    checked = 0
    passed = 0
    failed = 0
    test_bins_passed = 0
    errors: List[str] = []

    with tempfile.TemporaryDirectory(prefix="sw_track4b_rustc_oracle_") as td:
        tmp = Path(td)
        for idx, row in enumerate(rust_rows):
            checked += 1
            src_file = tmp / f"sample_{idx}.rs"
            rlib_file = tmp / f"libsample_{idx}.rlib"
            src_text = row["source_after"]
            src_file.write_text(src_text, encoding="utf-8")

            res = subprocess.run(
                [
                    rustc_bin,
                    "--edition",
                    "2021",
                    "--crate-type",
                    "lib",
                    str(src_file),
                    "-o",
                    str(rlib_file),
                ],
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
            if res.returncode != 0:
                failed += 1
                errors.append(
                    f"{row['id']} lib compile failed: {res.stderr.strip()[:240]}"
                )
                continue

            if run_tests and "#[test]" in src_text:
                test_bin = tmp / f"test_sample_{idx}"
                t_compile = subprocess.run(
                    [
                        rustc_bin,
                        "--edition",
                        "2021",
                        "--test",
                        str(src_file),
                        "-o",
                        str(test_bin),
                    ],
                    capture_output=True,
                    text=True,
                    timeout=30,
                    check=False,
                )
                if t_compile.returncode != 0:
                    failed += 1
                    errors.append(
                        f"{row['id']} test compile failed: {t_compile.stderr.strip()[:240]}"
                    )
                    continue
                t_run = subprocess.run(
                    [str(test_bin)],
                    capture_output=True,
                    text=True,
                    timeout=30,
                    check=False,
                )
                if t_run.returncode != 0:
                    failed += 1
                    errors.append(
                        f"{row['id']} unit test failed: {t_run.stdout.strip()[:200]} {t_run.stderr.strip()[:120]}"
                    )
                    continue
                test_bins_passed += 1

            passed += 1

    return {
        "rustc_available": True,
        "rustc_path": rustc_bin,
        "checked": checked,
        "passed": passed,
        "failed": failed,
        "test_bins_passed": test_bins_passed,
        "errors": errors,
    }


def generate_track4b_dataset(
    out_dir: Path,
    seed: int = 20261212,
    train_size: int = 12000,
    val_size: int = 800,
    ood_size: int = 600,
    run_rustc_oracle: bool = False,
    oracle_sample_limit: int = 0,
) -> Dict[str, Any]:
    """Generate `train.jsonl`, `val.jsonl`, `ood.jsonl`, and `manifest.json` inside `out_dir`."""
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    splits = {
        "train": _generate_split_rows("train", train_size, seed),
        "val": _generate_split_rows("val", val_size, seed + 101),
        "ood": _generate_split_rows("ood", ood_size, seed + 202),
    }

    for split_name, rows in splits.items():
        path = out_dir / f"{split_name}.jsonl"
        with path.open("w", encoding="utf-8") as fh:
            for row in rows:
                fh.write(json.dumps(row, sort_keys=True) + "\n")

    oracle_report: Optional[Dict[str, Any]] = None
    if run_rustc_oracle:
        all_rows = splits["train"] + splits["val"] + splits["ood"]
        oracle_report = run_rustc_oracle_on_rows(
            all_rows, sample_limit=oracle_sample_limit, run_tests=True
        )

    manifest = {
        "schema_version": "track4b-coder-dataset-v1",
        "seed": seed,
        "counts": {k: len(v) for k, v in splits.items()},
        "pillars": list(PILLARS),
        "swl_domains_count": len(SWL_24_DOMAINS),
        "swl_tiers": dict(SWL_WIDGET_TIERS),
        "rustc_oracle": oracle_report,
    }
    (out_dir / "manifest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return manifest


def verify_track4b_dataset(
    out_dir: Path,
    run_rustc_oracle: bool = False,
    oracle_sample_limit: int = 0,
) -> Dict[str, Any]:
    """Verify 0 train/val/OOD leaks, exact `ctx_sha256` parity, 4 pillars, 24 domains x 3 tiers."""
    out_dir = Path(out_dir)
    split_rows: Dict[str, List[Dict[str, Any]]] = {}
    prompt_hashes: Dict[str, Set[str]] = {}
    task_keys: Dict[str, Set[str]] = {}
    errors: List[str] = []

    pillars_seen: Set[str] = set()
    swl_domains_seen: Set[str] = set()
    swl_tiers_seen: Set[str] = set()
    ctx_hashes_verified = 0

    for split_name in ("train", "val", "ood"):
        path = out_dir / f"{split_name}.jsonl"
        if not path.exists():
            errors.append(f"missing split file {path.name}")
            continue
        rows: List[Dict[str, Any]] = []
        p_set: Set[str] = set()
        k_set: Set[str] = set()
        for line_no, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
            if not raw.strip():
                continue
            row = json.loads(raw)
            rows.append(row)
            p_hash = hashlib.sha256(row["prompt"].encode("utf-8")).hexdigest()
            if p_hash in p_set:
                errors.append(f"duplicate prompt inside {split_name}:{line_no}")
            p_set.add(p_hash)
            tk = row.get("task_key", "")
            if tk in k_set:
                errors.append(f"duplicate task_key '{tk}' inside {split_name}:{line_no}")
            k_set.add(tk)

            pillars_seen.add(row["pillar"])
            if row["pillar"] == "swl_micro_app":
                dom = row.get("domain", "")
                if dom in {d[0] for d in SWL_24_DOMAINS}:
                    swl_domains_seen.add(dom)
                if "tier" in row:
                    swl_tiers_seen.add(row["tier"])
                if row.get("subfamily") == "swl_create" and "bundle" in row:
                    ok_b, b_errs = validate_swl_bundle_dict(
                        row["bundle"], max_widgets=SWL_WIDGET_TIERS[row["tier"]]
                    )
                    if not ok_b:
                        errors.append(f"{row['id']} invalid SWL bundle: {b_errs}")

            # Verify every patch_lines call replays cleanly with exact ctx_sha256!
            if "patch_calls" in row and "source_before" in row and "source_after" in row:
                cur = row["source_before"]
                for call in row["patch_calls"]:
                    args = call["args"]
                    try:
                        cur, _ = apply_patch_lines(
                            cur,
                            int(args["start_line"]),
                            int(args["end_line"]),
                            str(args["expected_ctx_sha256"]),
                            str(args["replacement"]),
                        )
                        ctx_hashes_verified += 1
                    except Exception as exc:
                        errors.append(f"{row['id']} patch_lines replay failed: {exc}")
                if cur != row["source_after"]:
                    errors.append(f"{row['id']} source_after mismatch after patch replay")

            if row["pillar"] == "mobile_ui_patch":
                ok_ui, ui_errs = verify_mobile_ui_static_py(
                    row["rel_path"], row["source_after"]
                )
                if not ok_ui:
                    errors.append(f"{row['id']} UI audit failed: {ui_errs}")

        split_rows[split_name] = rows
        prompt_hashes[split_name] = p_set
        task_keys[split_name] = k_set

    leaks = {
        "train_val_prompts": len(prompt_hashes.get("train", set()) & prompt_hashes.get("val", set())),
        "train_ood_prompts": len(prompt_hashes.get("train", set()) & prompt_hashes.get("ood", set())),
        "val_ood_prompts": len(prompt_hashes.get("val", set()) & prompt_hashes.get("ood", set())),
        "train_val_keys": len(task_keys.get("train", set()) & task_keys.get("val", set())),
        "train_ood_keys": len(task_keys.get("train", set()) & task_keys.get("ood", set())),
        "val_ood_keys": len(task_keys.get("val", set()) & task_keys.get("ood", set())),
    }
    if any(v > 0 for v in leaks.values()):
        errors.append(f"split leakage detected: {leaks}")

    oracle_report: Optional[Dict[str, Any]] = None
    if run_rustc_oracle:
        all_rows = (
            split_rows.get("train", [])
            + split_rows.get("val", [])
            + split_rows.get("ood", [])
        )
        oracle_report = run_rustc_oracle_on_rows(
            all_rows, sample_limit=oracle_sample_limit, run_tests=True
        )
        if not oracle_report.get("rustc_available") or oracle_report.get("failed", 0) > 0:
            errors.extend(oracle_report.get("errors", []))

    return {
        "ok": len(errors) == 0,
        "counts": {k: len(v) for k, v in split_rows.items()},
        "leaks": leaks,
        "pillars_covered": sorted(pillars_seen),
        "swl_domains_covered": len(swl_domains_seen),
        "swl_tiers_covered": sorted(swl_tiers_seen),
        "ctx_hashes_verified": ctx_hashes_verified,
        "rustc_oracle": oracle_report,
        "errors_sample": errors[:10],
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate and verify Track 4B execution-verified coding dataset (pure stdlib)."
    )
    parser.add_argument("--out-dir", type=Path, required=True, help="Destination directory for JSONL splits.")
    parser.add_argument("--seed", type=int, default=20261212, help="Deterministic generation seed.")
    parser.add_argument("--train-size", type=int, default=12000, help="Train split row count.")
    parser.add_argument("--val-size", type=int, default=800, help="Validation split row count.")
    parser.add_argument("--ood-size", type=int, default=600, help="Held-out OOD split row count.")
    parser.add_argument(
        "--run-rustc-oracle",
        action="store_true",
        help="Compile generated Rust samples with `rustc --edition 2021 --crate-type lib` + `--test`.",
    )
    parser.add_argument(
        "--oracle-sample-limit",
        type=int,
        default=0,
        help="Optional cap on Rust samples compiled by --run-rustc-oracle (0 = all).",
    )
    args = parser.parse_args(argv)

    generate_track4b_dataset(
        out_dir=args.out_dir,
        seed=args.seed,
        train_size=args.train_size,
        val_size=args.val_size,
        ood_size=args.ood_size,
        run_rustc_oracle=False,
    )
    report = verify_track4b_dataset(
        out_dir=args.out_dir,
        run_rustc_oracle=args.run_rustc_oracle,
        oracle_sample_limit=args.oracle_sample_limit,
    )
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
