#!/usr/bin/env python3
"""phi_tmux_game.py — Phi Fox Tmux Cockpit, Debt Slayer Game HUD & Terminal Bot.

Brings Phi the Fox (Φ) into tmux / terminal sessions with:
  1. Animated ANSI + Braille Phi Fox sprite with real-time mood/posture
     transitions driven by `.selfware/phi/activity` and `PhiPolicy`.
  2. Gamified "Verification Debt / Boss HP" bar & Grounded XP streak counter
     that drains Boss HP as unreviewed/untested lines and failed runs are cleared.
  3. 10-viseme terminal mouth animation (`rest`, `mbp`, `etc`, `ai`, `e`, `o`,
     `u`, `fv`, `l_th`, `wq`) synchronized with bot replies.
  4. Interactive hotkeys (`[r]` What's red, `[d]` Debt check, `[h]` Hunt target,
     `[g]` God mode, `[c]` Chat with `/api/phi/chat`, `[o]` Jump tmux pane to
     cited `path:line`, `[q]` Quit).

Honest status contract (AGENTS.md Rule 3):
  - Captures from `.selfware/phi/activity` are reported as `observed_signals`.
  - Absence of captures (`no_capture`) or stale captures (`stale`) never renders
    as "verified" or "all tests passing".
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import select
import shutil
import stat
import subprocess
import sys
import time
import unicodedata
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

MAX_SCAN = 256
MAX_AGENTS = 64
MAX_FILE_BYTES = 256 * 1024
MAX_TOTAL_BYTES = 4 * 1024 * 1024
STALE_MS = 5 * 60 * 1000
RETENTION_SECS = 24 * 60 * 60

VISEME_MOUTH_GLYPHS: Dict[str, str] = {
    "rest": "───",
    "mbp": "═══",
    "etc": "─▫─",
    "ai": "◁◯▷",
    "e": "◁═▷",
    "o": "(◯)",
    "u": "(▫)",
    "fv": "─▿─",
    "l_th": "─△─",
    "wq": "∘▫∘",
}

VISEME_SEQUENCE: Tuple[str, ...] = (
    "rest", "mbp", "etc", "ai", "e", "o", "u", "fv", "l_th", "wq"
)

EMOTION_THEMES: Dict[str, Dict[str, str]] = {
    "curious": {"color": "\033[38;5;214m", "badge": "CURIOUS · EARS PERKED", "eyes": "o . o", "ears": "/\\_/\\"},
    "working": {"color": "\033[38;5;220m", "badge": "WORKING · TRACKING RUN", "eyes": "◉ . ◉", "ears": "/\\_/\\"},
    "analytical": {"color": "\033[38;5;117m", "badge": "ANALYTICAL · LASER LOCK", "eyes": "◈ _ ◉", "ears": "/\\_/\\"},
    "skeptical": {"color": "\033[38;5;208m", "badge": "SKEPTICAL · DEBT RISING", "eyes": "¬ . o", "ears": "/\\_/˜"},
    "guard": {"color": "\033[38;5;178m", "badge": "GUARD · UNCERTAIN EVIDENCE", "eyes": "Ѻ . Ѻ", "ears": "/\\_/\\"},
    "error": {"color": "\033[38;5;203m", "badge": "ALERT · RED CHECKS OBSERVED", "eyes": "> . <", "ears": "\\_/_/"},
    "idle": {"color": "\033[38;5;180m", "badge": "IDLE · CALM WATCH", "eyes": "- . -", "ears": "/\\_/\\"},
    "sleep": {"color": "\033[38;5;103m", "badge": "SLEEP · QUIET PERCH", "eyes": "u . u", "ears": "v\\_/v"},
    "god_mode": {"color": "\033[38;5;51m", "badge": "✧ GOD MODE · GOLDEN SPIRAL ✧", "eyes": "✦ . ✦", "ears": "/\\varphi/\\"},
}

BRAILLE_SPARKS: Tuple[str, ...] = ("⠁", "⠂", "⠄", "⡀", "⢀", "⠠", "⠐", "⠈", "✦", "✧", "φ")


@dataclass
class PolicyConfig:
    mode: str = "advise"
    debt_gate_lines: int = 250
    bulk_generation_lines: int = 500
    capitulation_threshold: int = 2
    interrupt_budget: int = 3


@dataclass
class DebtBossState:
    boss_name: str
    current_hp: int
    max_hp: int
    debt_ratio: float
    level: int
    xp: int
    streak: float
    status_label: str
    trust_state: str
    quests: List[str] = field(default_factory=list)
    raw_hp: int = 0
    obs_complete: bool = False
    failed_runs: int = 0


_MISSING = object()


def _coerce_nonneg_int(value: Any, default: Optional[int] = 0) -> Optional[int]:
    """Coerce a JSON counter to a non-negative integer without raising TypeError/ValueError.

    Returns `default` when `value is _MISSING` (key omitted), and `None` when present
    as JSON `null`, boolean, float, negative integer, or non-numeric string/container.
    """
    if value is _MISSING:
        return default
    if isinstance(value, bool) or value is None:
        return None
    if isinstance(value, int):
        return value if value >= 0 else None
    if isinstance(value, str):
        s = value.strip()
        if s.isdigit():
            return int(s)
        return None
    return None


def _coerce_positive_streak(value: Any, default: float = 1.0) -> Optional[float]:
    if value is _MISSING:
        return default
    if isinstance(value, bool) or value is None:
        return None
    if isinstance(value, (int, float)):
        fval = float(value)
        if math.isfinite(fval) and fval >= 1.0:
            return fval
        return None
    return None


def word_to_viseme(word: str) -> str:
    cleaned = re.sub(r"[^a-zA-Z]", "", word).lower()
    if not cleaned:
        return "rest"
    if cleaned.startswith(("m", "b", "p")):
        return "mbp"
    if cleaned.startswith(("f", "v")):
        return "fv"
    if cleaned.startswith(("l", "th")):
        return "l_th"
    if cleaned.startswith(("w", "qu", "q")):
        return "wq"
    for ch in cleaned:
        if ch == "a":
            return "ai"
        if ch == "e":
            return "e"
        if ch == "o":
            return "o"
        if ch == "u":
            return "u"
    return "etc"


def text_to_viseme_frames(text: str, max_frames: int = 24) -> List[Tuple[str, str]]:
    words = [w for w in re.split(r"\s+", text.strip()) if w]
    if not words:
        return [("rest", "")]
    frames: List[Tuple[str, str]] = []
    for word in words[: max(1, max_frames - 1)]:
        frames.append((word_to_viseme(word), word))
    frames.append(("rest", ""))
    return frames


def _opaque_id(value: str) -> str:
    return hashlib.sha256(value.encode("utf-8")).hexdigest()[:24]


_PRIVATE_DISCOVERY_DIR_NAMES = frozenset(
    {".claude", ".codex", ".agents", ".qwen", ".superpowers", ".git", ".selfware"}
)
_SAFE_CITATION_RELPATH_RE = re.compile(r"^[A-Za-z0-9_./-]+$")
_TMP_SEQ = 0


def _has_control_chars(text: str) -> bool:
    return any(ord(ch) < 32 or ord(ch) == 0x7F for ch in text)


def _is_verified_macos_firmlink(cur: Path) -> bool:
    if sys.platform != "darwin":
        return False
    expected = {
        Path("/tmp"): "private/tmp",
        Path("/var"): "private/var",
        Path("/etc"): "private/etc",
    }.get(cur)
    if expected is None:
        return False
    try:
        return os.readlink(cur) == expected and os.path.isdir(cur)
    except OSError:
        return False


def _validate_workspace_root_ancestors(workspace_root: Path) -> Optional[Path]:
    if not isinstance(workspace_root, Path):
        return None
    raw_s = str(workspace_root)
    if not raw_s.strip() or _has_control_chars(raw_s):
        return None
    try:
        full = workspace_root if workspace_root.is_absolute() else (Path(os.getcwd()) / workspace_root)
    except OSError:
        return None
    parts = full.parts
    if not parts:
        return None
    cur = Path(parts[0])
    last_firmlink = False
    for seg in parts[1:]:
        if seg in ("", "."):
            continue
        if seg == "..":
            if last_firmlink or cur.parent == cur:
                return None
            cur = cur.parent
            last_firmlink = _is_verified_macos_firmlink(cur)
            continue
        cur = cur / seg
        try:
            st = os.lstat(cur)
        except OSError:
            return None
        if stat.S_ISLNK(st.st_mode):
            if _is_verified_macos_firmlink(cur):
                last_firmlink = True
                continue
            return None
        if not stat.S_ISDIR(st.st_mode):
            return None
        last_firmlink = False
    return cur


def _percent_decode_once(text: str) -> str:
    out = bytearray()
    b = text.encode("utf-8", errors="surrogatepass")
    i = 0
    while i < len(b):
        if b[i] == 0x25 and i + 2 < len(b):
            try:
                out.append(int(b[i + 1 : i + 3].decode("ascii"), 16))
                i += 3
                continue
            except ValueError:
                pass
        out.append(b[i])
        i += 1
    return out.decode("utf-8", errors="replace")


def _is_private_discovery_segment(seg: str) -> bool:
    if not seg or seg in (".", ".."):
        return False
    low = seg.lower()
    if low in _PRIVATE_DISCOVERY_DIR_NAMES:
        return True
    trimmed = seg.rstrip(". ").lower()
    return bool(trimmed) and trimmed in _PRIVATE_DISCOVERY_DIR_NAMES


def _raw_str_has_private_discovery_dir(raw: str) -> bool:
    cur = raw.strip()
    for _ in range(4):
        for seg in cur.replace("\\", "/").split("/"):
            if _is_private_discovery_segment(seg):
                return True
        nxt = _percent_decode_once(cur)
        if nxt == cur:
            break
        cur = nxt
    return False


def _has_private_discovery_dir_component(path: Path) -> bool:
    return any(_is_private_discovery_segment(part) for part in path.parts) or _raw_str_has_private_discovery_dir(
        str(path)
    )


def read_workspace_activity(workspace_root: Path, now_ms: Optional[int] = None) -> Dict[str, Any]:
    """Read `.selfware/phi/activity` with symlink/hardlink/size guards matching phi_activity.rs."""
    now = int(now_ms if now_ms is not None else time.time() * 1000)
    if not os.path.lexists(workspace_root):
        return {
            "status": "unavailable",
            "reason": "workspace_unavailable",
            "observed_at_ms": now,
            "agents": [],
            "truncated": False,
        }
    if _validate_workspace_root_ancestors(workspace_root) is None:
        return {
            "status": "unavailable",
            "reason": "unsafe_capture",
            "observed_at_ms": now,
            "agents": [],
            "truncated": False,
        }
    try:
        canon_root = workspace_root.resolve(strict=True)
    except Exception:
        return {
            "status": "unavailable",
            "reason": "workspace_unavailable",
            "observed_at_ms": now,
            "agents": [],
            "truncated": False,
        }

    rel_parts = (".selfware", "phi", "activity")
    curr = canon_root
    for part in rel_parts:
        curr = curr / part
        try:
            st = os.lstat(curr)
        except FileNotFoundError:
            return {
                "status": "unavailable",
                "reason": "no_capture",
                "observed_at_ms": now,
                "agents": [],
                "truncated": False,
            }
        except OSError:
            return {
                "status": "unavailable",
                "reason": "unsafe_capture",
                "observed_at_ms": now,
                "agents": [],
                "truncated": False,
            }
        if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
            return {
                "status": "unavailable",
                "reason": "unsafe_capture",
                "observed_at_ms": now,
                "agents": [],
                "truncated": False,
            }

    try:
        entries = list(os.scandir(curr))
    except OSError:
        return {
            "status": "unavailable",
            "reason": "capture_read_failed",
            "observed_at_ms": now,
            "agents": [],
            "truncated": False,
        }

    json_candidates: List[Tuple[float, str]] = []
    rejected = False
    truncated = False
    now_sec = time.time()

    for entry in entries:
        name = entry.name
        if name.startswith(".tmp-") or not name.endswith(".json"):
            continue
        try:
            st = entry.stat(follow_symlinks=False)
        except OSError:
            rejected = True
            continue
        json_candidates.append((st.st_mtime, name))

    if len(json_candidates) > MAX_SCAN:
        truncated = True
    json_candidates.sort(key=lambda item: item[0], reverse=True)
    json_candidates = json_candidates[:MAX_SCAN]
    json_candidates = [
        (mtime, name)
        for (mtime, name) in json_candidates
        if (now_sec - mtime) <= RETENTION_SECS
    ]

    agents: List[Dict[str, Any]] = []
    total_bytes = 0
    open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)

    for _, name in json_candidates:
        file_path = curr / name
        try:
            fd = os.open(file_path, open_flags)
        except FileNotFoundError:
            continue
        except OSError:
            rejected = True
            continue
        try:
            st = os.fstat(fd)
            if st.st_nlink == 0:
                continue
            if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_size > MAX_FILE_BYTES:
                rejected = True
                continue
            if total_bytes >= MAX_TOTAL_BYTES:
                truncated = True
                break
            raw = os.read(fd, min(MAX_FILE_BYTES + 1, MAX_TOTAL_BYTES - total_bytes))
            total_bytes += len(raw)
            if len(raw) > MAX_FILE_BYTES:
                rejected = True
                continue
            capture = json.loads(raw.decode("utf-8"))
        except Exception:
            rejected = True
            continue
        finally:
            os.close(fd)

        if not isinstance(capture, dict) or capture.get("schema_version") != 1:
            rejected = True
            continue
        cap_root = capture.get("workspace_root")
        agent_id = capture.get("agent_id", "")
        task_id = capture.get("task_id", "")
        session_id = capture.get("session_id", "")
        if (
            not isinstance(cap_root, str)
            or Path(cap_root) != canon_root
            or any(not isinstance(x, str) or not (1 <= len(x) <= 128) for x in (agent_id, task_id, session_id))
        ):
            rejected = True
            continue
        agents.append(_summarize_capture(capture, now))

    agents.sort(key=lambda row: _coerce_nonneg_int(row.get("recorded_at_ms", _MISSING)) or 0, reverse=True)
    seen_agents = set()
    deduped = []
    for row in agents:
        aid = row["agent_id"]
        if aid not in seen_agents:
            seen_agents.add(aid)
            deduped.append(row)
    agents = deduped
    if len(agents) > MAX_AGENTS:
        agents = agents[:MAX_AGENTS]
        truncated = True

    if rejected or truncated:
        status = "incomplete"
        reason: Optional[str] = "capture_limit" if truncated else "invalid_capture"
    elif not agents:
        status = "unavailable"
        reason = "no_capture"
    else:
        status = "available"
        reason = None

    return {
        "status": status,
        "reason": reason,
        "observed_at_ms": now,
        "agents": agents,
        "truncated": truncated,
    }


def _summarize_capture(capture: Dict[str, Any], now_ms: int) -> Dict[str, Any]:
    rec_ts = _coerce_nonneg_int(capture.get("recorded_at_ms", _MISSING))
    recorded_at = rec_ts if rec_ts is not None else 0
    age = max(0, now_ms - recorded_at) if rec_ts is not None else 0
    phase_raw = capture.get("phase", "running")
    phase = phase_raw.lower() if isinstance(phase_raw, str) else "incomplete"
    if phase not in ("running", "completed", "failed", "partial", "abandoned"):
        phase = "incomplete"
    obs_raw = capture.get("observation_truncated", False)
    obs_truncated = obs_raw if isinstance(obs_raw, bool) else True
    ev = capture.get("evidence")
    status = "available"
    reason: Optional[str] = None
    evidence_summary: Optional[Dict[str, Any]] = None
    outstanding = unreviewed = untested = unknown_obl = passed = failed = 0

    if isinstance(ev, dict):
        malformed_evidence = not isinstance(obs_raw, bool)
        if "observations" in ev and not isinstance(ev.get("observations"), list):
            malformed_evidence = True
            obs: List[Any] = []
        else:
            obs = ev.get("observations") if isinstance(ev.get("observations"), list) else []
        runs = [r for r in obs if isinstance(r, dict) and r.get("kind") in ("run_finished", "opaque_run")]
        passed = sum(1 for r in runs if r.get("outcome") == "Passed")
        failed = sum(1 for r in runs if r.get("outcome") == "Failed")

        raw_outstanding = _coerce_nonneg_int(ev.get("outstanding", _MISSING))
        raw_unreviewed = _coerce_nonneg_int(ev.get("unreviewed_lines", _MISSING))
        raw_untested = _coerce_nonneg_int(ev.get("untested_lines", _MISSING))
        raw_unknown_obl = _coerce_nonneg_int(ev.get("unknown_size_obligations", _MISSING))
        raw_unrecorded = _coerce_nonneg_int(ev.get("possible_unrecorded_mutations", _MISSING))
        if any(
            v is None
            for v in (raw_outstanding, raw_unreviewed, raw_untested, raw_unknown_obl, raw_unrecorded)
        ):
            malformed_evidence = True
        outstanding = raw_outstanding or 0
        unreviewed = raw_unreviewed or 0
        untested = raw_untested or 0
        unknown_obl = raw_unknown_obl or 0
        unrecorded = raw_unrecorded or 0

        if "unattributed" in ev and not isinstance(ev.get("unattributed"), list):
            malformed_evidence = True
            unattributed = 0
        else:
            unattributed = len(ev.get("unattributed", [])) if isinstance(ev.get("unattributed"), list) else 0

        if (
            malformed_evidence
            or unknown_obl > 0
            or unattributed > 0
            or unrecorded > 0
            or obs_truncated
            or len(runs) != passed + failed
        ):
            status = "incomplete"
            reason = "uncertain_evidence"
        latest_run = None
        if not obs_truncated and not malformed_evidence and runs:
            last_out = runs[-1].get("outcome")
            if last_out == "Passed":
                latest_run = "passed"
            elif last_out == "Failed":
                latest_run = "failed"
        evidence_summary = {
            "outstanding": outstanding,
            "unreviewed_lines": unreviewed,
            "untested_lines": untested,
            "unknown_size_obligations": unknown_obl,
            "unattributed_mutations": unattributed,
            "possible_unrecorded_mutations": unrecorded,
            "observed_runs": len(runs),
            "passed_runs": passed,
            "failed_runs": failed,
            "unknown_runs": len(runs) - passed - failed,
            "latest_run": latest_run,
        }
    else:
        status = "incomplete"
        reason = "evidence_unavailable"

    if rec_ts is None:
        status = "incomplete"
        reason = "uncertain_evidence"
    elif age > STALE_MS:
        status = "stale"
        reason = "capture_expired"
    elif recorded_at > now_ms + 5000:
        status = "incomplete"
        reason = "capture_in_future"

    emotion = derive_posture_emotion(
        phase=phase,
        status=status,
        failed_runs=failed,
        unreviewed_lines=unreviewed,
        untested_lines=untested,
        outstanding=outstanding,
        unknown_obligations=unknown_obl
        + (evidence_summary.get("unattributed_mutations", 0) if evidence_summary else 0)
        + (evidence_summary.get("possible_unrecorded_mutations", 0) if evidence_summary else 0),
        latest_run=evidence_summary.get("latest_run") if evidence_summary else None,
    )
    debt_lines = max(unreviewed, untested)
    debt_ratio = min(1.0, debt_lines / 250.0) if debt_lines > 0 else 0.0

    return {
        "agent_id": _opaque_id(f"{capture['session_id']}\0{capture['agent_id']}"),
        "task_id": _opaque_id(capture["task_id"]),
        "session_id": _opaque_id(capture["session_id"]),
        "status": status,
        "reason": reason,
        "recorded_at_ms": recorded_at,
        "age_ms": age,
        "phase": phase,
        "evidence": evidence_summary,
        "fox_posture": {
            "emotion": emotion,
            "debt_ratio": round(debt_ratio, 3),
            "channel": "ambient",
        },
    }


def derive_posture_emotion(
    *,
    phase: str,
    status: str,
    failed_runs: int,
    unreviewed_lines: int,
    untested_lines: int,
    outstanding: int,
    unknown_obligations: int = 0,
    latest_run: Optional[str] = None,
) -> str:
    """Derive Phi Fox emotion honestly from observed evidence (never claiming green)."""
    if status == "stale":
        return "idle"
    if phase == "failed" or latest_run == "failed" or (failed_runs > 0 and latest_run != "passed"):
        return "error"
    if status == "incomplete" or unknown_obligations > 0:
        return "guard"
    if unreviewed_lines > 0 or untested_lines > 0 or outstanding > 0:
        return "skeptical"
    if phase == "running":
        return "working"
    return "idle"


def compute_debt_boss_state(
    activity: Dict[str, Any],
    *,
    peak_hp: int = 0,
    xp: int = 0,
    streak: float = 1.0,
    prev_raw_hp: Optional[int] = None,
) -> DebtBossState:
    """Compute gamified Debt Boss HP & quests from real workspace activity."""
    safe_peak_hp = _coerce_nonneg_int(peak_hp) or 0
    safe_xp = _coerce_nonneg_int(xp) or 0
    safe_streak = _coerce_positive_streak(streak) or 1.0
    status = activity.get("status", "unavailable")
    agents = [a for a in activity.get("agents", []) if isinstance(a, dict) and a.get("status") != "stale"]

    if status == "unavailable" or not agents:
        reason = activity.get("reason") or "no_capture"
        prefix = "OBSERVATION INCOMPLETE" if status == "incomplete" else "OBSERVATION ABSENT"
        return DebtBossState(
            boss_name="Dormant Fog (No Live Agent Captures)",
            current_hp=0,
            max_hp=max(100, safe_peak_hp),
            debt_ratio=0.0,
            level=max(1, 1 + safe_xp // 100),
            xp=safe_xp,
            streak=safe_streak,
            status_label=f"{prefix} ({reason}) — NOT VERIFIED",
            trust_state="observed_signals",
            quests=[
                "Press [r] to probe workspace gates & status",
                "Press [h] to launch a Debt Slayer training drill",
                "Press [c] to chat with Phi Fox Bot",
            ],
            raw_hp=0,
            obs_complete=False,
            failed_runs=0,
        )

    obs_complete = status == "available"
    unreviewed = 0
    untested = 0
    outstanding = 0
    failed_runs = 0
    unknown_runs = 0
    unknown_obl = 0
    running = 0

    for agent in agents:
        if agent.get("phase") == "running":
            running += 1
        agent_status = agent.get("status", "available")
        if agent_status != "available":
            obs_complete = False
        ev = agent.get("evidence")
        if isinstance(ev, dict):
            ev_unrev = _coerce_nonneg_int(ev.get("unreviewed_lines", _MISSING))
            ev_untest = _coerce_nonneg_int(ev.get("untested_lines", _MISSING))
            ev_outst = _coerce_nonneg_int(ev.get("outstanding", _MISSING))
            ev_failed = _coerce_nonneg_int(ev.get("failed_runs", _MISSING))
            ev_unk_runs = _coerce_nonneg_int(ev.get("unknown_runs", _MISSING))
            ev_unrec = _coerce_nonneg_int(ev.get("possible_unrecorded_mutations", _MISSING))
            ev_unk_size = _coerce_nonneg_int(ev.get("unknown_size_obligations", _MISSING))
            ev_unattr = _coerce_nonneg_int(ev.get("unattributed_mutations", _MISSING))
            ev_obs_runs = _coerce_nonneg_int(ev.get("observed_runs", _MISSING))
            ev_pass_runs = _coerce_nonneg_int(ev.get("passed_runs", _MISSING))
            ev_malformed = any(
                v is None
                for v in (
                    ev_unrev,
                    ev_untest,
                    ev_outst,
                    ev_failed,
                    ev_unk_runs,
                    ev_unrec,
                    ev_unk_size,
                    ev_unattr,
                    ev_obs_runs,
                    ev_pass_runs,
                )
            )
            if ev_malformed:
                obs_complete = False

            unreviewed += ev_unrev or 0
            untested += ev_untest or 0
            outstanding += ev_outst or 0
            failed_runs += ev_failed or 0
            agent_unknown_runs = ev_unk_runs or 0
            unrecorded = ev_unrec or 0
            if unrecorded > 0:
                obs_complete = False
            agent_unknown_obl = (ev_unk_size or 0) + (ev_unattr or 0) + unrecorded
            if (agent_status != "available" or ev_malformed) and agent_unknown_obl == 0 and agent_unknown_runs == 0:
                agent_unknown_obl = 1
            unknown_runs += agent_unknown_runs
            unknown_obl += agent_unknown_obl
        else:
            obs_complete = False
            unknown_obl += 1

    if not obs_complete and unknown_obl == 0 and unknown_runs == 0:
        unknown_obl += 1

    raw_hp = (
        unreviewed * 1
        + untested * 2
        + outstanding * 25
        + failed_runs * 50
        + unknown_runs * 20
        + unknown_obl * 40
    )
    max_hp = max(100, safe_peak_hp, raw_hp)
    coerced_prev_raw = _coerce_nonneg_int(prev_raw_hp, default=None) if prev_raw_hp is not None else None
    cleared = max(0, coerced_prev_raw - raw_hp) if (obs_complete and coerced_prev_raw is not None) else 0
    new_xp = safe_xp + cleared
    new_streak = (
        round(min(3.0, max(safe_streak, 1.0 + (cleared / 100.0) * 0.25)), 2)
        if cleared > 0
        else safe_streak
    )

    quests: List[str] = []
    if failed_runs > 0:
        boss_name = "Regression Hydra (Failing Command Runs)"
        quests.append(f"Slay {failed_runs} failing command run(s) (+{failed_runs * 50} XP)")
    elif unknown_obl > 0 or unknown_runs > 0 or not obs_complete:
        boss_name = "Phantom Specter (Unbounded / Uncertain Mutations)"
        quests.append(f"Audit {max(1, unknown_obl + unknown_runs)} uncertain mutation(s) (+40 XP)")
    elif unreviewed > 0 or untested > 0:
        boss_name = "Boilerplate Golem (Unreviewed & Untested Diff)"
        if unreviewed > 0:
            quests.append(f"Review {unreviewed} unreviewed line(s) (+{unreviewed} XP)")
        if untested > 0:
            quests.append(f"Cover {untested} untested line(s) (+{untested * 2} XP)")
    elif outstanding > 0:
        boss_name = "Sentinel Ward (Outstanding Obligations)"
        quests.append(f"Resolve {outstanding} verification obligation(s) (+{outstanding * 25} XP)")
    else:
        boss_name = "Arena Clear (0 Observed Debt Obligations)"
        quests.append("All observed agent obligations cleared — ready for next mission")

    status_suffix = "" if obs_complete else " · INCOMPLETE"
    status_label = (
        f"{len(agents)} agent(s) observed ({running} running) · "
        f"failed={failed_runs} · unreviewed={unreviewed} · untested={untested}{status_suffix}"
    )

    return DebtBossState(
        boss_name=boss_name,
        current_hp=raw_hp,
        max_hp=max_hp,
        debt_ratio=min(1.0, raw_hp / float(max(1, max_hp))),
        level=max(1, 1 + new_xp // 100),
        xp=new_xp,
        streak=new_streak,
        status_label=status_label,
        trust_state="observed_signals",
        quests=quests,
        raw_hp=raw_hp,
        obs_complete=obs_complete,
        failed_runs=failed_runs,
    )


def render_hp_bar(current_hp: int, max_hp: int, width: int = 24) -> str:
    safe_max = max(1, max_hp)
    ratio = max(0.0, min(1.0, current_hp / float(safe_max)))
    filled = int(round(ratio * width))
    empty = max(0, width - filled)
    color = "\033[38;5;203m" if ratio > 0.6 else "\033[38;5;214m" if ratio > 0.2 else "\033[38;5;114m"
    reset = "\033[0m"
    return f"{color}[{'█' * filled}{'░' * empty}]{reset} {current_hp}/{safe_max} HP"


def render_fox_sprite(
    emotion: str,
    frame_tick: int,
    *,
    viseme: str = "rest",
    god_mode: bool = False,
    laser_target: Optional[str] = None,
) -> List[str]:
    """Render an 8-line animated ANSI + Braille Phi Fox sprite."""
    effective_emotion = "god_mode" if god_mode else (emotion if emotion in EMOTION_THEMES else "curious")
    theme = EMOTION_THEMES[effective_emotion]
    color = theme["color"]
    reset = "\033[0m"
    gold = "\033[38;5;220m"
    cyan = "\033[38;5;117m"

    spark_a = BRAILLE_SPARKS[frame_tick % len(BRAILLE_SPARKS)]
    spark_b = BRAILLE_SPARKS[(frame_tick + 3) % len(BRAILLE_SPARKS)]
    blink = (frame_tick % 19) == 0 and effective_emotion not in ("error", "sleep")
    eyes = "- . -" if blink else theme["eyes"]
    mouth = VISEME_MOUTH_GLYPHS.get(viseme, VISEME_MOUTH_GLYPHS["rest"])
    tail_wave = ("╭─φ─╮", "╭─✦─╮", "╰─φ─╯", "╭─φ─╰")[frame_tick % 4]

    halo = f"{cyan}✧ ✦ φ ✦ ✧{reset}" if god_mode else f"{gold}{spark_a}   φ   {spark_b}{reset}"
    laser_line = (
        f"  {cyan}═══╬══► 🎯 {laser_target}{reset}"
        if laser_target
        else f"  {color}{theme['badge']}{reset}"
    )

    return [
        f"      {halo}",
        f"     {color}{theme['ears']}{reset}    {laser_line}",
        f"    {color}( {eyes} ){reset}   {gold}Viseme:{reset} [{viseme.upper():^4}]",
        f"    {color}(  {mouth}  ){reset}   {gold}Tail:{reset}   {tail_wave}",
        f"   {color}╭─┴─────┴─╮{reset}",
        f"   {color}│  ╭───╮  │{reset} {color}{ tail_wave }{reset}",
        f"   {color}╰──┴───┴──╯{reset}",
    ]


MAX_PROFILE_BYTES = 64 * 1024

ACHIEVEMENT_TITLES: Dict[str, str] = {
    "first_laser_lock": "🏆 Optical Lock",
    "debt_slayer_i": "🏆 Debt Slayer I",
    "hydra_hunter": "🏆 Hydra Hunter",
    "golden_spiral": "🏆 Golden Spiral (1.61x φ)",
    "drill_master": "🏆 Drill Master",
}


def default_arena_profile() -> Dict[str, Any]:
    return {
        "schema_version": 1,
        "xp": 0,
        "level": 1,
        "best_streak": 1.0,
        "bosses_slain": 0,
        "drills_completed": 0,
        "citations_inspected": 0,
        "achievements": [],
    }


def recompute_profile_achievements(
    profile: Dict[str, Any],
    current_streak: float,
    drained_hp: int = 0,
    cleared_failing_run: bool = False,
) -> Dict[str, Any]:
    prev_best = _coerce_positive_streak(profile.get("best_streak", _MISSING)) or 1.0
    safe_curr_streak = _coerce_positive_streak(current_streak) or 1.0
    xp_val = _coerce_nonneg_int(profile.get("xp", _MISSING)) or 0
    citations_val = _coerce_nonneg_int(profile.get("citations_inspected", _MISSING)) or 0
    drills_val = _coerce_nonneg_int(profile.get("drills_completed", _MISSING)) or 0
    bosses_val = _coerce_nonneg_int(profile.get("bosses_slain", _MISSING)) or 0
    safe_drained = _coerce_nonneg_int(drained_hp) or 0

    profile["xp"] = xp_val
    profile["citations_inspected"] = citations_val
    profile["drills_completed"] = drills_val
    profile["bosses_slain"] = bosses_val
    profile["best_streak"] = round(max(prev_best, safe_curr_streak), 2)
    profile["level"] = max(1, 1 + xp_val // 100)
    raw_ach = profile.get("achievements")
    unlocked: List[str] = [a for a in raw_ach if isinstance(a, str)] if isinstance(raw_ach, list) else []

    def _unlock(ach_id: str) -> None:
        if ach_id not in unlocked:
            unlocked.append(ach_id)

    if citations_val >= 1:
        _unlock("first_laser_lock")
    if safe_drained >= 100 or xp_val >= 100:
        _unlock("debt_slayer_i")
    if cleared_failing_run:
        _unlock("hydra_hunter")
    if float(profile["best_streak"]) >= 1.61:
        _unlock("golden_spiral")
    if drills_val >= 3:
        _unlock("drill_master")

    profile["achievements"] = unlocked
    return profile


_POISONED_PROFILE_ROOTS: Dict[Path, str] = {}
_CANONICAL_PROFILE_KEYS = (
    "schema_version",
    "xp",
    "level",
    "best_streak",
    "bosses_slain",
    "drills_completed",
    "citations_inspected",
    "achievements",
)


def _poisoned_default_profile(canon: Optional[Path], reason: str) -> Dict[str, Any]:
    prof = default_arena_profile()
    prof["load_error"] = reason
    if canon is not None:
        _POISONED_PROFILE_ROOTS[canon] = reason
    return prof


def _clean_default_profile(canon: Optional[Path]) -> Dict[str, Any]:
    prof = default_arena_profile()
    prof["load_error"] = None
    if canon is not None:
        _POISONED_PROFILE_ROOTS.pop(canon, None)
    return prof


def load_arena_profile(workspace_root: Path) -> Dict[str, Any]:
    """Load `.selfware/phi/arena_profile.json` distinguishing genuine NotFound from symlink/read/JSON errors."""
    if not os.path.lexists(workspace_root):
        return _poisoned_default_profile(None, "workspace_root_not_found")
    if _validate_workspace_root_ancestors(workspace_root) is None:
        return _poisoned_default_profile(None, "symlink_workspace_ancestor")
    try:
        canon = workspace_root.resolve(strict=True)
    except Exception as exc:
        return _poisoned_default_profile(None, f"workspace_root_invalid:{type(exc).__name__}")
    if _validate_workspace_root_ancestors(canon) is None:
        return _poisoned_default_profile(None, "symlink_workspace_ancestor")

    curr = canon
    for part in (".selfware", "phi"):
        curr = curr / part
        if not os.path.lexists(curr):
            return _clean_default_profile(canon)
        try:
            st = os.lstat(curr)
        except FileNotFoundError:
            if os.path.lexists(curr):
                return _poisoned_default_profile(canon, f"symlink_{part}")
            return _clean_default_profile(canon)
        except OSError as exc:
            return _poisoned_default_profile(canon, f"stat_error_{part}:{exc.errno or 'io'}")
        if stat.S_ISLNK(st.st_mode):
            return _poisoned_default_profile(canon, f"symlink_{part}")
        if not stat.S_ISDIR(st.st_mode):
            return _poisoned_default_profile(canon, f"not_directory_{part}")

    target = curr / "arena_profile.json"
    if not os.path.lexists(target):
        return _clean_default_profile(canon)
    try:
        target_lstat = os.lstat(target)
    except FileNotFoundError:
        if os.path.lexists(target):
            return _poisoned_default_profile(canon, "symlink_arena_profile")
        return _clean_default_profile(canon)
    except OSError as exc:
        return _poisoned_default_profile(canon, f"stat_error_arena_profile:{exc.errno or 'io'}")

    if stat.S_ISLNK(target_lstat.st_mode):
        return _poisoned_default_profile(canon, "symlink_arena_profile")
    if not stat.S_ISREG(target_lstat.st_mode):
        return _poisoned_default_profile(canon, "non_regular_arena_profile")
    if target_lstat.st_nlink != 1:
        return _poisoned_default_profile(canon, "hardlink_arena_profile")
    if target_lstat.st_size > MAX_PROFILE_BYTES:
        return _poisoned_default_profile(canon, "oversized_arena_profile")

    open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(target, open_flags)
    except FileNotFoundError:
        if os.path.lexists(target):
            return _poisoned_default_profile(canon, "symlink_arena_profile")
        return _clean_default_profile(canon)
    except OSError as exc:
        return _poisoned_default_profile(canon, f"open_error_arena_profile:{exc.errno or 'io'}")
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_size > MAX_PROFILE_BYTES:
            return _poisoned_default_profile(canon, "invalid_descriptor_arena_profile")
        raw = os.read(fd, MAX_PROFILE_BYTES + 1)
        if len(raw) > MAX_PROFILE_BYTES:
            return _poisoned_default_profile(canon, "oversized_arena_profile")
        parsed = json.loads(raw.decode("utf-8"))
        if not isinstance(parsed, dict) or parsed.get("schema_version") != 1:
            return _poisoned_default_profile(canon, "invalid_schema_arena_profile")
        base = default_arena_profile()
        for int_key in ("xp", "level", "bosses_slain", "drills_completed", "citations_inspected"):
            coerced = _coerce_nonneg_int(parsed.get(int_key, _MISSING), default=base[int_key])
            if coerced is None:
                return _poisoned_default_profile(canon, f"invalid_field:{int_key}")
            base[int_key] = coerced
        streak_val = _coerce_positive_streak(parsed.get("best_streak", _MISSING), default=1.0)
        if streak_val is None:
            return _poisoned_default_profile(canon, "invalid_field:best_streak")
        base["best_streak"] = round(streak_val, 2)
        if "achievements" in parsed:
            ach = parsed.get("achievements")
            if not isinstance(ach, list) or any(not isinstance(item, str) for item in ach):
                return _poisoned_default_profile(canon, "invalid_field:achievements")
            base["achievements"] = list(ach)
        base["level"] = max(1, 1 + base["xp"] // 100)
        base["load_error"] = None
        _POISONED_PROFILE_ROOTS.pop(canon, None)
        return base
    except Exception as exc:
        return _poisoned_default_profile(canon, f"corrupt_arena_profile:{type(exc).__name__}")
    finally:
        os.close(fd)


def _verify_phi_profile_dirs_and_target(canon: Path, target: Path) -> bool:
    if _validate_workspace_root_ancestors(canon) is None:
        return False
    for rel in (Path(".selfware"), Path(".selfware/phi")):
        dp = canon / rel
        try:
            st = os.lstat(dp)
        except OSError:
            return False
        if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
            return False
    if os.path.lexists(target):
        try:
            tst = os.lstat(target)
        except OSError:
            return False
        if stat.S_ISLNK(tst.st_mode) or not stat.S_ISREG(tst.st_mode) or tst.st_nlink != 1:
            return False
    return True


def save_arena_profile(workspace_root: Path, profile: Dict[str, Any]) -> bool:
    """Atomically write `.selfware/phi/arena_profile.json` rejecting symlinks and poisoned loads."""
    global _TMP_SEQ
    if profile.get("load_error"):
        return False
    if _validate_workspace_root_ancestors(workspace_root) is None:
        return False
    try:
        canon = workspace_root.resolve(strict=True)
    except Exception:
        return False
    if _validate_workspace_root_ancestors(canon) is None:
        return False

    phi_dir = canon / ".selfware" / "phi"
    target = phi_dir / "arena_profile.json"
    if canon in _POISONED_PROFILE_ROOTS:
        dirs_clean = True
        for rel in (Path(".selfware"), Path(".selfware/phi")):
            dp = canon / rel
            if os.path.lexists(dp):
                try:
                    st = os.lstat(dp)
                except OSError:
                    dirs_clean = False
                    break
                if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
                    dirs_clean = False
                    break
        if not os.path.lexists(target) and dirs_clean:
            _POISONED_PROFILE_ROOTS.pop(canon, None)
        else:
            return False

    for rel in (Path(".selfware"), Path(".selfware/phi")):
        dir_path = canon / rel
        if os.path.lexists(dir_path):
            try:
                st = os.lstat(dir_path)
            except OSError:
                return False
            if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
                return False
        else:
            if _validate_workspace_root_ancestors(canon) is None:
                return False
            try:
                dir_path.mkdir(mode=0o700)
                st = os.lstat(dir_path)
            except OSError:
                return False
            if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
                return False

    if not _verify_phi_profile_dirs_and_target(canon, target):
        return False

    serializable = default_arena_profile()
    for key in _CANONICAL_PROFILE_KEYS:
        if key in profile:
            serializable[key] = profile[key]

    _TMP_SEQ += 1
    tmp_path = phi_dir / f".tmp-arena-profile-{os.getpid()}-{_TMP_SEQ}.json"
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
    created_tmp = False
    replaced = False
    try:
        if not _verify_phi_profile_dirs_and_target(canon, target):
            return False
        fd = os.open(tmp_path, flags, 0o600)
        created_tmp = True
        try:
            fst = os.fstat(fd)
            if not stat.S_ISREG(fst.st_mode) or fst.st_nlink != 1:
                raise OSError("Temporary arena profile descriptor is not a single-link regular file")
            payload = json.dumps(serializable, indent=2).encode("utf-8")
            view = memoryview(payload)
            written = 0
            while written < len(payload):
                n = os.write(fd, view[written:])
                if n <= 0:
                    raise OSError(f"Short write ({n} bytes) while saving arena profile")
                written += n
            os.fsync(fd)
        finally:
            os.close(fd)
        if not _verify_phi_profile_dirs_and_target(canon, target):
            return False
        os.replace(tmp_path, target)
        replaced = True
        return True
    except OSError:
        return False
    finally:
        if created_tmp and not replaced:
            try:
                os.unlink(tmp_path)
            except OSError:
                pass


def collect_workspace_landmarks(workspace_root: Path, limit: int = 24) -> List[Dict[str, Any]]:
    """Collect real `pub fn` / `pub struct` / `pub enum` landmarks in `src/`."""
    landmarks: List[Dict[str, Any]] = []
    if _validate_workspace_root_ancestors(workspace_root) is None:
        return landmarks
    try:
        ws_abs = Path(os.path.abspath(workspace_root))
        ws_real = Path(os.path.realpath(workspace_root))
    except OSError:
        return landmarks
    if (
        _has_private_discovery_dir_component(workspace_root)
        or _has_private_discovery_dir_component(ws_abs)
        or _has_private_discovery_dir_component(ws_real)
    ):
        return landmarks
    src_dir = workspace_root / "src"
    if not src_dir.is_dir() or src_dir.is_symlink():
        return landmarks
    try:
        src_real = Path(os.path.realpath(src_dir))
    except OSError:
        return landmarks
    if _has_private_discovery_dir_component(src_real):
        return landmarks

    for cur_root, dirs, files in os.walk(src_dir, topdown=True, followlinks=False):
        dirs[:] = [
            d
            for d in sorted(dirs)
            if d.lower() not in _PRIVATE_DISCOVERY_DIR_NAMES
            and not os.path.islink(os.path.join(cur_root, d))
        ]
        if len(landmarks) >= limit:
            break
        cur_path = Path(cur_root)
        if _has_private_discovery_dir_component(cur_path) or _has_private_discovery_dir_component(
            Path(os.path.abspath(cur_path))
        ):
            continue
        for fname in sorted(files):
            if not fname.endswith(".rs"):
                continue
            if len(landmarks) >= limit:
                break
            candidate = cur_path / fname
            try:
                if (
                    _has_private_discovery_dir_component(candidate.parent)
                    or _has_private_discovery_dir_component(Path(os.path.abspath(candidate)).parent)
                ):
                    continue
                st = os.lstat(candidate)
                if (
                    stat.S_ISLNK(st.st_mode)
                    or not stat.S_ISREG(st.st_mode)
                    or st.st_nlink != 1
                    or st.st_size > 128 * 1024
                ):
                    continue
                cand_real = Path(os.path.realpath(candidate))
                if (
                    src_real not in cand_real.parents
                    or _has_private_discovery_dir_component(cand_real.parent)
                ):
                    continue
                rel = str(candidate.relative_to(workspace_root)).replace("\\", "/")
                flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
                fd = os.open(candidate, flags)
                try:
                    fst = os.fstat(fd)
                    if not stat.S_ISREG(fst.st_mode) or fst.st_nlink != 1 or fst.st_size > 128 * 1024:
                        os.close(fd)
                        continue
                    with os.fdopen(fd, "r", encoding="utf-8", errors="ignore") as f:
                        fd = -1
                        for idx, line in enumerate(f, start=1):
                            stripped = line.strip()
                            for prefix in ("pub fn ", "pub async fn ", "pub struct ", "pub enum "):
                                if stripped.startswith(prefix):
                                    rest = stripped[len(prefix):]
                                    sym = re.match(r"^[A-Za-z0-9_]+", rest)
                                    if sym and len(sym.group(0)) >= 4:
                                        landmarks.append(
                                            {
                                                "rel_path": rel,
                                                "line": idx,
                                                "symbol": sym.group(0),
                                                "snippet": stripped[:72],
                                            }
                                        )
                                        break
                            if len(landmarks) >= limit:
                                break
                finally:
                    if fd >= 0:
                        os.close(fd)
            except OSError:
                continue
    return landmarks


def generate_workspace_drill(workspace_root: Path, seed: int = 0) -> Dict[str, Any]:
    """Generate a 3-option multiple-choice Boss Battle drill from real workspace symbols."""
    landmarks = collect_workspace_landmarks(workspace_root, limit=24)
    if len(landmarks) >= 3:
        target = landmarks[seed % len(landmarks)]
        distractors: List[str] = []
        for cand in landmarks:
            if cand["rel_path"] != target["rel_path"] and cand["rel_path"] not in distractors:
                distractors.append(cand["rel_path"])
                if len(distractors) == 2:
                    break
        while len(distractors) < 2:
            fb = "src/safety/redact.rs" if not distractors else "src/evolve/ontology.rs"
            if fb != target["rel_path"] and fb not in distractors:
                distractors.append(fb)
            else:
                distractors.append("src/main.rs")

        correct_slot = seed % 3
        options = ["", "", ""]
        options[correct_slot] = f"{target['rel_path']}:{target['line']}"
        options[(correct_slot + 1) % 3] = f"{distractors[0]}:1"
        options[(correct_slot + 2) % 3] = f"{distractors[1]}:1"
        return {
            "question": f"BOSS DRILL: Which workspace file & line defines `{target['symbol']}`?",
            "symbol": target["symbol"],
            "citation": f"{target['rel_path']}:{target['line']}",
            "snippet": target["snippet"],
            "options": options,
            "correct_index": correct_slot,
        }

    return {
        "question": 'BOSS DRILL: What does `trust_state: "observed_signals"` guarantee?',
        "symbol": "observed_signals",
        "citation": "src/evolve/server/phi_activity.rs:1",
        "snippet": "Honest status over optimistic success (AGENTS.md Rule 3)",
        "options": [
            "Observed telemetry only — never fabricates green for unrun checks",
            "All unit and integration tests were executed and passed",
            "Static types were skipped to save tokens",
        ],
        "correct_index": 0,
    }


def _parse_citation_path_and_line(citation: str) -> Optional[Tuple[str, int]]:
    if not isinstance(citation, str) or not citation or _has_control_chars(citation):
        return None
    path_part, sep, line_part = citation.partition(":")
    if not path_part:
        return None
    if not sep or line_part == "":
        return path_part, 1
    if not re.fullmatch(r"[0-9]+", line_part):
        return None
    return path_part, max(1, int(line_part))


def validate_safe_citation_relpath(workspace_root: Path, raw_path_part: str) -> Optional[str]:
    """Validate a workspace-relative citation path rejecting private dirs, symlinks, and hardlinks."""
    if not isinstance(workspace_root, Path) or not isinstance(raw_path_part, str):
        return None
    if not raw_path_part or raw_path_part != raw_path_part.strip() or _has_control_chars(raw_path_part):
        return None
    if (
        "\\" in raw_path_part
        or raw_path_part.startswith("/")
        or raw_path_part.endswith("/")
        or os.path.isabs(raw_path_part)
        or Path(raw_path_part).is_absolute()
        or re.match(r"^[A-Za-z]:", raw_path_part)
    ):
        return None
    if _raw_str_has_private_discovery_dir(raw_path_part):
        return None

    decoded = _percent_decode_once(raw_path_part)
    if ".." in decoded.replace("\\", "/").split("/"):
        return None

    raw_segments = raw_path_part.split("/")
    rel_parts: List[str] = []
    for seg in raw_segments:
        if seg == "" or seg == "..":
            return None
        if seg == ".":
            continue
        if _is_private_discovery_segment(seg):
            return None
        rel_parts.append(seg)
    if not rel_parts:
        return None

    if _validate_workspace_root_ancestors(workspace_root) is None:
        return None
    try:
        ws_abs = Path(os.path.abspath(workspace_root))
        canon_root = workspace_root.resolve(strict=True)
    except Exception:
        return None
    if _validate_workspace_root_ancestors(canon_root) is None:
        return None
    if (
        _has_private_discovery_dir_component(workspace_root)
        or _has_private_discovery_dir_component(ws_abs)
        or _has_private_discovery_dir_component(canon_root)
    ):
        return None

    curr = canon_root
    leaf_stat: Optional[os.stat_result] = None
    for idx, part in enumerate(rel_parts):
        if part in ("", ".", "..") or _is_private_discovery_segment(part):
            return None
        curr = curr / part
        try:
            st = os.lstat(curr)
        except OSError:
            return None
        if stat.S_ISLNK(st.st_mode) or curr.is_symlink():
            return None
        if idx < len(rel_parts) - 1:
            if not stat.S_ISDIR(st.st_mode):
                return None
        else:
            if not stat.S_ISREG(st.st_mode) or st.st_nlink > 1:
                return None
            leaf_stat = st

    if leaf_stat is None:
        return None

    try:
        resolved = curr.resolve(strict=True)
        st_res = os.lstat(resolved)
        if (
            stat.S_ISLNK(st_res.st_mode)
            or not stat.S_ISREG(st_res.st_mode)
            or st_res.st_nlink > 1
            or st_res.st_ino != leaf_stat.st_ino
            or st_res.st_dev != leaf_stat.st_dev
        ):
            return None
        rel = resolved.relative_to(canon_root)
    except Exception:
        return None

    if not rel.parts or _has_private_discovery_dir_component(rel):
        return None
    rel_posix = rel.as_posix()
    if not _SAFE_CITATION_RELPATH_RE.fullmatch(rel_posix):
        return None
    if any(seg in ("", ".", "..") or _is_private_discovery_segment(seg) for seg in rel_posix.split("/")):
        return None
    return rel_posix


def inspect_citation_preview(workspace_root: Path, citation: str) -> Optional[str]:
    """Safely read a 1-line preview around `path:line` strictly inside `workspace_root`."""
    try:
        parsed = _parse_citation_path_and_line(citation)
        if parsed is None or workspace_root is None:
            return None
        path_part, line_no = parsed
        safe_rel = validate_safe_citation_relpath(workspace_root, path_part)
        if safe_rel is None:
            return None
        canon_root = workspace_root.resolve(strict=True)
        target = canon_root / safe_rel
        st = os.lstat(target)
        if (
            stat.S_ISLNK(st.st_mode)
            or not stat.S_ISREG(st.st_mode)
            or st.st_nlink > 1
            or st.st_size > MAX_FILE_BYTES
        ):
            return None
        open_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
        fd = os.open(target, open_flags)
        try:
            fst = os.fstat(fd)
            if (
                not stat.S_ISREG(fst.st_mode)
                or fst.st_nlink > 1
                or fst.st_size > MAX_FILE_BYTES
                or fst.st_ino != st.st_ino
                or fst.st_dev != st.st_dev
            ):
                os.close(fd)
                fd = -1
                return None
            with os.fdopen(fd, "r", encoding="utf-8", errors="ignore") as f:
                fd = -1
                for idx, raw in enumerate(f, start=1):
                    if idx == line_no:
                        return f"{safe_rel}:{line_no} │ {raw.strip()[:68]}"
        finally:
            if fd >= 0:
                os.close(fd)
    except Exception:
        return None
    return None


_ANSI_ESCAPE_RE = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-_]")


def _char_display_width(ch: str) -> int:
    code = ord(ch)
    if code < 32 or (0x7F <= code < 0xA0):
        return 0
    if ch in ("\u200d", "\ufe0e", "\ufe0f") or unicodedata.combining(ch):
        return 0
    if 0x1F300 <= code <= 0x1FAFF or code == 0x2694:
        return 2
    if unicodedata.east_asian_width(ch) in ("W", "F"):
        return 2
    return 1


def visible_display_width(text: str) -> int:
    stripped = _ANSI_ESCAPE_RE.sub("", text).replace("\r", "")
    return sum(_char_display_width(ch) for ch in stripped)


def clamp_ansi_line(line: str, max_cols: int) -> str:
    """Clamp an ANSI-styled line to `max_cols` terminal display columns without splitting escapes."""
    if max_cols <= 0:
        return ""
    clean = line.replace("\r", "").replace("\ufe0f", "")
    out: List[str] = []
    cols = 0
    idx = 0
    n = len(clean)
    saw_ansi = False
    truncated = False

    while idx < n:
        if clean[idx] == "\x1b":
            m = _ANSI_ESCAPE_RE.match(clean, idx)
            if m:
                out.append(m.group(0))
                saw_ansi = True
                idx = m.end()
                continue
            idx += 1
            continue

        ch = clean[idx]
        w = _char_display_width(ch)
        if cols + w > max_cols:
            truncated = True
            break
        out.append(ch)
        cols += w
        idx += 1

    result = "".join(out)
    if truncated and saw_ansi and not result.endswith("\033[0m"):
        result += "\033[0m"
    return result


def detect_pane_size(default_cols: int = 76, default_rows: int = 28) -> Tuple[int, int]:
    """Query live terminal / tmux pane dimensions with safe fallback."""
    try:
        sz = shutil.get_terminal_size((default_cols, default_rows))
        return max(20, int(sz.columns)), max(10, int(sz.lines))
    except Exception:
        return default_cols, default_rows


def read_terminal_key(fd: int, esc_timeout: float = 0.025) -> str:
    """Read one logical key or complete CSI/SS3 escape sequence from raw/cbreak `fd`."""
    try:
        first = os.read(fd, 1)
    except OSError:
        return ""
    if not first:
        return ""

    b0 = first[0]
    if b0 == 0x1B:
        rlist, _, _ = select.select([fd], [], [], esc_timeout)
        if not rlist:
            return "\x1b"
        try:
            second = os.read(fd, 1)
        except OSError:
            return "\x1b"
        if not second:
            return "\x1b"
        seq = bytearray(first + second)
        if second == b"[":
            # CSI sequence: read parameter/intermediate bytes until final byte 0x40..0x7E
            for _ in range(16):
                r_more, _, _ = select.select([fd], [], [], esc_timeout)
                if not r_more:
                    break
                nxt = os.read(fd, 1)
                if not nxt:
                    break
                seq.extend(nxt)
                if 0x40 <= nxt[0] <= 0x7E:
                    break
            final_ch = chr(seq[-1])
            if final_ch == "A":
                return "UP"
            if final_ch == "B":
                return "DOWN"
            if final_ch == "C":
                return "RIGHT"
            if final_ch == "D":
                return "LEFT"
            return f"CSI:{seq[2:].decode('latin1', errors='ignore')}"
        if second == b"O":
            r_more, _, _ = select.select([fd], [], [], esc_timeout)
            if r_more:
                nxt = os.read(fd, 1)
                if nxt:
                    seq.extend(nxt)
                    final_ch = chr(nxt[0])
                    if final_ch == "A":
                        return "UP"
                    if final_ch == "B":
                        return "DOWN"
                    if final_ch == "C":
                        return "RIGHT"
                    if final_ch == "D":
                        return "LEFT"
            return f"SS3:{seq[2:].decode('latin1', errors='ignore')}"
        return f"ALT:{second.decode('utf-8', errors='ignore')}"

    # Reassemble multi-byte UTF-8 codepoints cleanly
    needed = 0
    if (b0 & 0xE0) == 0xC0:
        needed = 1
    elif (b0 & 0xF0) == 0xE0:
        needed = 2
    elif (b0 & 0xF8) == 0xF0:
        needed = 3

    buf = bytearray(first)
    for _ in range(needed):
        r_more, _, _ = select.select([fd], [], [], 0.01)
        if not r_more:
            break
        nxt = os.read(fd, 1)
        if not nxt:
            break
        buf.extend(nxt)
    return buf.decode("utf-8", errors="ignore")


def render_cockpit_frame(
    *,
    workspace_root: Path,
    activity: Dict[str, Any],
    boss: DebtBossState,
    emotion: str,
    frame_tick: int,
    viseme: str = "rest",
    god_mode: bool = False,
    laser_target: Optional[str] = None,
    chat_turns: Optional[List[Dict[str, str]]] = None,
    input_buffer: Optional[str] = None,
    active_drill: Optional[Dict[str, Any]] = None,
    achievements: Optional[List[str]] = None,
    code_preview: Optional[str] = None,
    width: int = 76,
    max_rows: Optional[int] = None,
) -> str:
    """Render a complete, flicker-free ANSI frame for the tmux Phi Fox HUD pane."""
    bold = "\033[1m"
    dim = "\033[2m"
    gold = "\033[38;5;214m"
    cyan = "\033[38;5;117m"
    emerald = "\033[38;5;114m"
    reset = "\033[0m"

    effective_width = max(20, width)
    inner_cols = effective_width - 2
    rule = "─" * inner_cols
    lines: List[str] = []
    lines.append(f"{gold}╭{rule}╮{reset}")
    full_title = " φ SELFWARE · PHI FOX TMUX COCKPIT & DEBT SLAYER"
    short_title = " φ PHI FOX COCKPIT"
    badge = f"[TRUST: {boss.trust_state.upper()}]"
    title = full_title if visible_display_width(full_title) + len(badge) + 1 <= inner_cols else short_title
    avail_badge = inner_cols - visible_display_width(title) - 1
    if avail_badge >= len(badge):
        pad = " " * (avail_badge - len(badge))
        lines.append(f"{gold}│{reset}{bold}{title}{reset} {pad}{cyan}{badge}{reset}{gold}│{reset}")
    else:
        trimmed_header = clamp_ansi_line(f"{title} {badge}", inner_cols)
        rem = max(0, inner_cols - visible_display_width(trimmed_header))
        lines.append(f"{gold}│{reset}{bold}{trimmed_header}{reset}{' ' * rem}{gold}│{reset}")
    lines.append(f"{gold}├{rule}┤{reset}")

    for sprite_line in render_fox_sprite(
        emotion,
        frame_tick,
        viseme=viseme,
        god_mode=god_mode,
        laser_target=laser_target,
    ):
        lines.append(f"  {sprite_line}")

    hp_bar_width = max(10, min(24, effective_width - 28))
    lines.append(f"{gold}├{rule}┤{reset}")
    lines.append(
        f"  {bold}⚔ BOSS:{reset} {boss.boss_name[:52]} "
        f"{emerald}Lv.{boss.level} · {boss.xp} XP ({boss.streak:.2f}x φ){reset}"
    )
    lines.append(f"  {bold}♥ DEBT:{reset} {render_hp_bar(boss.current_hp, boss.max_hp, width=hp_bar_width)}")
    lines.append(f"  {dim}📡 {boss.status_label}{reset}")
    badge_str = (
        " · ".join(ACHIEVEMENT_TITLES.get(a, a) for a in (achievements or []))
        if achievements
        else "None yet — press [h], [o], or [b] to unlock"
    )
    lines.append(f"  {bold}🏅 BADGES:{reset} {gold}{badge_str}{reset}")
    if code_preview:
        lines.append(f"  {cyan}🔎 LASER:{reset} {code_preview}")

    lines.append(f"{gold}├{rule}┤{reset}")
    if active_drill:
        lines.append(f"  {bold}{cyan}⚡ {active_drill['question']}{reset}")
        for idx, opt in enumerate(active_drill.get("options", [])):
            lines.append(f"   {gold}[{idx + 1}]{reset} {opt}")
    else:
        lines.append(f"  {bold}📜 ACTIVE QUESTS & VERIFICATION OBLIGATIONS:{reset}")
        for q in boss.quests[:3]:
            lines.append(f"   • {q}")

    lines.append(f"{gold}├{rule}┤{reset}")
    lines.append(f"  {bold}💬 PHI FOX BOT CHANNEL:{reset}")
    turns = (chat_turns or [])[-3:]
    if not turns:
        lines.append(
            f"   {cyan}Phi:{reset} Ready on perch. Press {bold}[r]{reset} Red?, "
            f"{bold}[d]{reset} Debt, {bold}[h]{reset} Hunt, {bold}[b]{reset} Boss Drill, or {bold}[c]{reset} Chat."
        )
    else:
        for turn in turns:
            role = "You" if turn.get("role") == "user" else "Phi"
            role_color = cyan if role == "Phi" else gold
            text = turn.get("content", "").replace("\n", " ")
            cite = turn.get("citation")
            cite_suffix = f" {emerald}[🎯 {cite}]{reset}" if cite else ""
            lines.append(f"   {role_color}{role}:{reset} {text[:110]}{cite_suffix}")

    lines.append(f"{gold}├{rule}┤{reset}")
    if input_buffer is not None:
        lines.append(f"  {bold}{cyan}Ask Phi > {reset}{input_buffer}█")
    else:
        lines.append(
            f"  {bold}Keys:{reset} {gold}[r]{reset} Red?  {gold}[d]{reset} Debt  "
            f"{gold}[h]{reset} Hunt  {gold}[b]{reset} Drill  {gold}[1-3]{reset} Strike  "
            f"{gold}[g]{reset} GodMode  {gold}[c]{reset} Chat  {gold}[o]{reset} Open  {gold}[q]{reset} Quit"
        )
    lines.append(f"{gold}╰{rule}╯{reset}")

    clamped = [clamp_ansi_line(line, effective_width) for line in lines]
    if max_rows is not None and max_rows >= 8 and len(clamped) > max_rows:
        clamped = clamped[: max_rows - 2] + clamped[-2:]
    return "\n".join(clamped)


def query_phi_bot_server(
    server_url: str,
    message: str,
    intent: str = "chat",
    timeout: float = 5.0,
    session_token: Optional[str] = None,
) -> Optional[Dict[str, Any]]:
    """Query a running local EvolveServer `/api/workspace` + `/api/phi/chat`."""
    base = server_url.rstrip("/")
    try:
        token = session_token
        if not token:
            ws_req = urllib.request.Request(f"{base}/api/workspace", headers={"Host": "127.0.0.1"})
            with urllib.request.urlopen(ws_req, timeout=timeout) as resp:
                ws = json.loads(resp.read().decode("utf-8"))
            token = ws.get("session_token")
        if not token:
            return None
        payload = json.dumps({"message": message, "intent": intent, "mode": "local_signals"}).encode("utf-8")
        chat_req = urllib.request.Request(
            f"{base}/api/phi/chat",
            data=payload,
            headers={
                "Content-Type": "application/json",
                "Host": "127.0.0.1",
                "x-selfware-session": token,
            },
            method="POST",
        )
        with urllib.request.urlopen(chat_req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except Exception:
        return None


def scan_workspace_target(workspace_root: Path, seed: int = 0) -> Optional[str]:
    """Find a concrete `path:line` landmark in `src/` for Phi's optical laser."""
    landmarks = collect_workspace_landmarks(workspace_root, limit=16)
    if not landmarks:
        return None
    chosen = landmarks[seed % len(landmarks)]
    return f"{chosen['rel_path']}:{chosen['line']}"


def jump_tmux_to_citation(
    citation: str,
    workspace_root: Optional[Path] = None,
    tmux_session: Optional[str] = None,
    editor_pane: Optional[str] = None,
) -> bool:
    """Validate `path:line` inside `workspace_root` and jump active editor pane via tmux."""
    if workspace_root is None:
        return False
    parsed = _parse_citation_path_and_line(citation)
    if parsed is None:
        return False
    path_part, line_no = parsed
    safe_rel = validate_safe_citation_relpath(workspace_root, path_part)
    if safe_rel is None:
        return False

    if not (os.environ.get("TMUX") or tmux_session) or not shutil.which("tmux"):
        return False
    try:
        target_pane = f"{tmux_session}:{editor_pane}" if (tmux_session and editor_pane) else None
        if target_pane and (target_pane.startswith("-") or _has_control_chars(target_pane)):
            return False

        jumped_editor = False
        if target_pane:
            probe = subprocess.run(
                ["tmux", "display-message", "-p", "-t", target_pane, "#{pane_current_command}"],
                capture_output=True,
                text=True,
                check=False,
                timeout=2,
            )
            active_cmd = os.path.basename(probe.stdout.strip()).lower() if probe.returncode == 0 else ""
            if active_cmd in ("nvim", "vim", "vi"):
                send_res = subprocess.run(
                    [
                        "tmux",
                        "send-keys",
                        "-t",
                        target_pane,
                        "Escape",
                        f":e +{line_no} {safe_rel}",
                        "Enter",
                    ],
                    check=False,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=2,
                )
                jumped_editor = send_res.returncode == 0

        safe_banner_target = f"{safe_rel}:{line_no}".replace("#", "##")
        cmd = ["tmux", "display-message"]
        if target_pane:
            cmd.extend(["-t", target_pane])
        cmd.append(f"🦊 Phi Laser locked on {safe_banner_target}")
        subprocess.run(
            cmd,
            check=False,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=2,
        )
        return jumped_editor
    except Exception:
        return False


class PhiTmuxArenaApp:
    def __init__(
        self,
        workspace_root: Path,
        server_url: str = "http://127.0.0.1:8888",
        fps: float = 10.0,
        session_token: Optional[str] = None,
        tmux_session: Optional[str] = None,
        editor_pane: Optional[str] = None,
    ) -> None:
        self.workspace_root = workspace_root
        self.server_url = server_url
        self.fps = max(1.0, min(30.0, fps))
        self.session_token = session_token
        self.tmux_session = tmux_session
        self.editor_pane = editor_pane
        self.frame_tick = 0
        self.god_mode = False
        self.laser_target: Optional[str] = None
        self.code_preview: Optional[str] = None
        self.profile = load_arena_profile(workspace_root)
        self.peak_hp = 100
        self.prev_raw_hp: Optional[int] = None
        self.prev_failed_runs: int = 0
        self.drill_damage = 0
        self.drill_seed = 0
        self.active_drill: Optional[Dict[str, Any]] = None
        self.xp = _coerce_nonneg_int(self.profile.get("xp", _MISSING)) or 0
        self.streak = _coerce_positive_streak(self.profile.get("best_streak", _MISSING)) or 1.0
        self.chat_turns: List[Dict[str, str]] = []
        self.viseme_queue: List[Tuple[str, str]] = []
        self.input_buffer: Optional[str] = None
        self.activity: Dict[str, Any] = {}
        self.boss: DebtBossState = compute_debt_boss_state(
            {"status": "unavailable", "reason": "no_capture", "agents": []}
        )
        self.emotion = "curious"
        self.last_poll = 0.0

    def refresh(self, now_ms: Optional[int] = None) -> None:
        prev_raw = self.prev_raw_hp
        prev_failed = self.prev_failed_runs
        self.activity = read_workspace_activity(self.workspace_root, now_ms=now_ms)
        self.boss = compute_debt_boss_state(
            self.activity,
            peak_hp=self.peak_hp,
            xp=self.xp,
            streak=self.streak,
            prev_raw_hp=prev_raw,
        )
        if self.drill_damage > 0 and self.boss.current_hp > 0:
            self.boss.current_hp = max(0, self.boss.current_hp - self.drill_damage)
            self.boss.debt_ratio = min(1.0, self.boss.current_hp / float(max(1, self.boss.max_hp)))

        self.peak_hp = max(self.peak_hp, self.boss.raw_hp)
        self.xp = max(self.xp, self.boss.xp)
        self.streak = max(self.streak, self.boss.streak)
        self.boss.xp = self.xp
        self.boss.level = max(1, 1 + self.xp // 100)
        self.boss.streak = self.streak

        if self.boss.obs_complete:
            if prev_raw is not None and prev_raw > self.boss.raw_hp:
                drained = prev_raw - self.boss.raw_hp
                self.profile["xp"] = self.xp
                if self.boss.raw_hp == 0:
                    self.profile["bosses_slain"] = (
                        _coerce_nonneg_int(self.profile.get("bosses_slain", _MISSING)) or 0
                    ) + 1
                cleared_failing = prev_failed > 0 and self.boss.failed_runs == 0
                recompute_profile_achievements(
                    self.profile,
                    self.streak,
                    drained_hp=drained,
                    cleared_failing_run=cleared_failing,
                )
                save_arena_profile(self.workspace_root, self.profile)
            self.prev_raw_hp = self.boss.raw_hp
            self.prev_failed_runs = self.boss.failed_runs
        else:
            self.prev_raw_hp = None
            self.prev_failed_runs = 0

        agents = [a for a in self.activity.get("agents", []) if isinstance(a, dict) and a.get("status") != "stale"]
        if agents:
            posture = agents[0].get("fox_posture") or {}
            self.emotion = posture.get("emotion", "curious")
        elif not self.viseme_queue:
            self.emotion = "curious"

    def speak(self, reply: str, emotion: str = "analytical", citation: Optional[str] = None) -> None:
        self.emotion = emotion
        if citation:
            self.laser_target = citation
            self.code_preview = inspect_citation_preview(self.workspace_root, citation)
            self.profile["citations_inspected"] = (
                _coerce_nonneg_int(self.profile.get("citations_inspected", _MISSING)) or 0
            ) + 1
            recompute_profile_achievements(self.profile, self.streak)
            save_arena_profile(self.workspace_root, self.profile)
        self.viseme_queue = text_to_viseme_frames(reply, max_frames=20)
        self.chat_turns.append({"role": "assistant", "content": reply, "citation": citation or ""})

    def start_boss_drill(self) -> Dict[str, Any]:
        drill = generate_workspace_drill(self.workspace_root, seed=self.drill_seed)
        self.drill_seed += 1
        self.active_drill = drill
        msg = f"{drill['question']} Press [1], [2], or [3] to strike the Debt Boss!"
        self.speak(msg, emotion="working")
        return drill

    def answer_boss_drill(self, choice_index: int) -> bool:
        if not self.active_drill:
            return False
        drill = self.active_drill
        self.active_drill = None
        if choice_index == drill["correct_index"]:
            self.drill_damage += 50
            self.xp += 35
            self.streak = round(min(3.0, self.streak + 0.25), 2)
            self.profile["xp"] = self.xp
            self.profile["drills_completed"] = (
                _coerce_nonneg_int(self.profile.get("drills_completed", _MISSING)) or 0
            ) + 1
            recompute_profile_achievements(self.profile, self.streak, drained_hp=0)
            save_arena_profile(self.workspace_root, self.profile)
            self.refresh()
            msg = (
                f"CRITICAL HIT! `{drill['symbol']}` verified at `{drill['citation']}` "
                f"(+35 XP, -50 Boss HP, {self.streak:.2f}x φ streak)!"
            )
            self.speak(msg, emotion="analytical", citation=drill["citation"])
            return True

        self.streak = 1.0
        msg = f"Glancing blow! `{drill['symbol']}` actually lives at `{drill['citation']}` (`{drill['snippet']}`)."
        self.speak(msg, emotion="skeptical", citation=drill["citation"])
        return False

    def handle_intent(self, intent: str, user_prompt: str) -> Dict[str, Any]:
        if intent == "drill":
            drill = self.start_boss_drill()
            return {
                "reply": drill["question"],
                "emotion": "working",
                "trust_state": "observed_signals",
                "citation": drill["citation"],
                "drill": drill,
            }

        self.chat_turns.append({"role": "user", "content": user_prompt})
        server_reply = query_phi_bot_server(
            self.server_url,
            user_prompt,
            intent=intent,
            timeout=1.5,
            session_token=self.session_token,
        )
        if server_reply and isinstance(server_reply.get("reply"), str):
            cites = server_reply.get("citations") or []
            first_cite = None
            if cites and isinstance(cites[0], dict):
                first_cite = f"{cites[0].get('path')}:{cites[0].get('start_line', 1)}"
            emotion = str(server_reply.get("emotion") or "analytical")
            self.speak(server_reply["reply"], emotion=emotion, citation=first_cite)
            return server_reply

        # Deterministic local fallback (honest observed_signals status)
        self.refresh()
        landmark = scan_workspace_target(self.workspace_root, seed=self.drill_seed)
        self.drill_seed += 1
        if intent == "whats_red":
            if self.boss.current_hp > 0:
                reply = f"Observed signals: {self.boss.status_label}. Debt Boss HP is {self.boss.current_hp}/{self.boss.max_hp}."
                emotion = "error" if "failed=0" not in self.boss.status_label else "skeptical"
            else:
                reply = (
                    f"{self.boss.status_label}. Note: absence of failed captures does not claim unrun tests passed."
                )
                emotion = "curious"
        elif intent in ("check_debt", "audit_unreviewed"):
            quest_summary = "; ".join(self.boss.quests[:2])
            reply = f"Boss: {self.boss.boss_name} ({self.boss.current_hp} HP). Next: {quest_summary}."
            emotion = "skeptical" if self.boss.current_hp > 0 else "analytical"
        elif intent == "hunt":
            target = landmark or "src/lib.rs:1"
            self.laser_target = target
            reply = f"Optical laser locked onto `{target}`. Press [o] to open in tmux or [b] for a Boss Drill."
            emotion = "analytical"
        else:
            target = landmark or "src/lib.rs:1"
            reply = f"Anchored to local workspace (`{target}`). {self.boss.status_label}."
            emotion = "analytical"

        self.speak(reply, emotion=emotion, citation=landmark)
        return {
            "reply": reply,
            "emotion": emotion,
            "trust_state": "observed_signals",
            "citation": landmark,
        }

    def step_frame(
        self,
        width: Optional[int] = None,
        max_rows: Optional[int] = None,
    ) -> str:
        now = time.time()
        if now - self.last_poll >= 1.5 or not self.activity:
            self.refresh()
            self.last_poll = now
        self.frame_tick += 1
        current_viseme = "rest"
        if self.viseme_queue:
            current_viseme, _ = self.viseme_queue.pop(0)
        return render_cockpit_frame(
            workspace_root=self.workspace_root,
            activity=self.activity,
            boss=self.boss,
            emotion=self.emotion,
            frame_tick=self.frame_tick,
            viseme=current_viseme,
            god_mode=self.god_mode,
            laser_target=self.laser_target,
            chat_turns=self.chat_turns,
            input_buffer=self.input_buffer,
            active_drill=self.active_drill,
            achievements=self.profile.get("achievements", []),
            code_preview=self.code_preview,
            width=width if width is not None else 76,
            max_rows=max_rows,
        )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Phi Fox Tmux Cockpit & Debt Slayer Game HUD")
    parser.add_argument("--workspace", default=".", help="Workspace root directory")
    parser.add_argument("--server", default="http://127.0.0.1:8888", help="Local EvolveServer base URL")
    parser.add_argument("--session-token", default=None, help="Optional X-Selfware-Session token")
    parser.add_argument("--tmux-session", default=None, help="Optional tmux session name")
    parser.add_argument("--editor-pane", default="0.0", help="Optional tmux target pane for [o] open citation")
    parser.add_argument("--once", action="store_true", help="Render a single frame and exit")
    parser.add_argument("--json", action="store_true", help="Print activity + Debt Boss JSON state and exit")
    parser.add_argument(
        "--intent",
        choices=["whats_red", "check_debt", "hunt", "drill", "chat"],
        help="Run one bot intent",
    )
    parser.add_argument("--prompt", default="", help="Prompt message when --intent is provided")
    parser.add_argument("--fps", type=float, default=8.0, help="Animation refresh rate")
    args = parser.parse_args(argv)

    ws_root = Path(os.path.abspath(args.workspace))
    app = PhiTmuxArenaApp(
        ws_root,
        server_url=args.server,
        fps=args.fps,
        session_token=args.session_token,
        tmux_session=args.tmux_session,
        editor_pane=args.editor_pane,
    )
    app.refresh()

    if args.intent:
        default_prompts = {
            "whats_red": "What checks or agent runs are red?",
            "check_debt": "Check verification debt and Boss HP.",
            "hunt": "Lock laser on the next code target.",
            "drill": "Start a Boss Battle verification drill.",
            "chat": args.prompt or "Status report",
        }
        app.handle_intent(args.intent, args.prompt or default_prompts[args.intent])

    if args.json:
        print(
            json.dumps(
                {
                    "activity": app.activity,
                    "boss": {
                        "boss_name": app.boss.boss_name,
                        "current_hp": app.boss.current_hp,
                        "max_hp": app.boss.max_hp,
                        "debt_ratio": app.boss.debt_ratio,
                        "level": app.boss.level,
                        "xp": app.boss.xp,
                        "streak": app.boss.streak,
                        "trust_state": app.boss.trust_state,
                        "quests": app.boss.quests,
                    },
                    "profile": app.profile,
                    "active_drill": app.active_drill,
                    "emotion": app.emotion,
                    "laser_target": app.laser_target,
                    "code_preview": app.code_preview,
                    "chat_turns": app.chat_turns,
                },
                indent=2,
            )
        )
        return 0

    if args.once or not sys.stdin.isatty():
        if sys.stdout.isatty():
            once_cols, once_rows = detect_pane_size()
            print(app.step_frame(width=max(20, once_cols - 1), max_rows=once_rows))
        else:
            print(app.step_frame())
        return 0

    import termios
    import tty

    fd = sys.stdin.fileno()
    old_settings = termios.tcgetattr(fd)
    try:
        tty.setcbreak(fd)
        sys.stdout.write("\033[?25l\033[2J")
        sys.stdout.flush()
        interval = 1.0 / app.fps
        while True:
            pane_cols, pane_rows = detect_pane_size()
            # Reserve 1 column from right edge to prevent terminal auto-margin wrap bounce
            frame = app.step_frame(width=max(20, pane_cols - 1), max_rows=pane_rows)
            rendered = "\033[K\n".join(frame.split("\n"))
            sys.stdout.write("\033[?2026h\033[H" + rendered + "\033[K\033[J\033[?2026l")
            sys.stdout.flush()

            rlist, _, _ = select.select([fd], [], [], interval)
            if not rlist:
                continue
            ch = read_terminal_key(fd)
            if not ch:
                continue
            if app.input_buffer is not None:
                if ch in ("\n", "\r"):
                    prompt = app.input_buffer.strip()
                    app.input_buffer = None
                    if prompt:
                        app.handle_intent("chat", prompt)
                elif ch == "\x1b":
                    app.input_buffer = None
                elif ch in ("\x7f", "\b"):
                    app.input_buffer = app.input_buffer[:-1]
                elif len(ch) == 1 and ch.isprintable():
                    app.input_buffer += ch
                continue

            if ch in ("q", "Q", "\x03"):
                break
            if ch in ("r", "R"):
                app.handle_intent("whats_red", "What's red?")
            elif ch in ("d", "D"):
                app.handle_intent("check_debt", "Check agent debt")
            elif ch in ("h", "H"):
                app.handle_intent("hunt", "Hunt next target")
            elif ch in ("b", "B"):
                app.start_boss_drill()
            elif ch in ("1", "2", "3") and app.active_drill is not None:
                app.answer_boss_drill(int(ch) - 1)
            elif ch in ("g", "G"):
                app.god_mode = not app.god_mode
                app.speak(
                    "✧ Celestial God Mode engaged." if app.god_mode else "Returning to quiet amber glow.",
                    emotion="god_mode" if app.god_mode else "curious",
                )
            elif ch in ("o", "O") and app.laser_target:
                app.code_preview = inspect_citation_preview(app.workspace_root, app.laser_target)
                jump_tmux_to_citation(
                    app.laser_target,
                    workspace_root=app.workspace_root,
                    tmux_session=app.tmux_session,
                    editor_pane=app.editor_pane,
                )
            elif ch in ("c", "C", "/"):
                app.input_buffer = ""
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old_settings)
        sys.stdout.write("\033[?2026l\033[?25h\n")
        sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
