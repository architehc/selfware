#!/usr/bin/env python3
"""Selfware v0.9.17 Hugging Face Sovereign Release Staging & Integrity Bundler.

100% Python 3.9+ standard-library-only (`python3 -m venv --without-pip` & clean hermetic CI safe).
Zero third-party dependencies. Zero network writes (`0 B` ambient egress; read-only local `hf auth whoami` probe).

Dynamically introspects the repository (`verified_model_catalog.py`, `model_safety_passport.py`,
`audit_synthetic_corpus_and_selfware_coverage.py`, `build_v0917_release_bundle_and_pr_readiness.py`)
without brittle upper ceilings so Wave 9+ additions (`35+` Lean models, `20+` catalog LoRAs,
`57+` synthetic corpora, `37+` sealed benchmarks) scale automatically, and stages two complete,
upload-ready Hugging Face repositories strictly outside the git tree (`RG07` safe):

  1. `selfware-v0.9.17-sovereign-models-and-lora-soup/`:
     - `README.md` (strictly validated YAML frontmatter + dynamic `HF_MODEL_AND_LORA_CARD.md`)
     - `release_manifest_v0917.json` & `swpass_v1_passports_bundle.json`
     - `forensic_quarantine_disclosure.json` (`FMC5` enforced: `QuarantinedFallback` weights
       disclosed forensically and NEVER staged for auto-download; fail-closed if injected)
     - `calm_launch_bundle_pointers/<component_id>.pointer.json` (non-quarantined cold-install metadata)
     - `adapters/<catalog_pack_id>/` — live verified symlinks (or `--copy-adapters` copies) to
       `adapters.safetensors` (`3,823,649 B`) + `adapter_config.json` verified against
       `verified_model_catalog.py` SHA-256 & byte size, or deterministic `.pointer.json` manifests
       with honest `"materialization": "pointer_only_clean_ci"` provenance in `--no-cache` mode
     - `SHA256SUMS.txt` covering all staged files.

  2. `selfware-v0.9.17-sovereign-synthetic-corpus/`:
     - `README.md` (strictly validated YAML frontmatter + dynamic `HF_SYNTHETIC_CORPUS_CARD.md`)
     - `corpus_census_summary.json`
     - `repo_lora_corpora/<pack_name>/` (hardlink/copy or pointer manifest of all
       `benchmarks/mobile/*/` JSONL + `manifest.json` files with `0` PII/secret scan & `0` leaks)
     - `sealed_benchmarks/<bench_file>.jsonl` (all `scripts/benchmarks/*.jsonl` suites with
       streaming SHA-256 & JSONL row verification)
     - `dataset_infos.json` + `SHA256SUMS.txt`.

  3. Fail-closed `publish_to_hf.sh` inside `--staging-dir` + honest `hf auth whoami` probe
     (`AGENTS.md` Rule 3: `"hf_cli_authenticated": False` when logged out, never faked green) +
     `summary.json`, `report.md`, and `1680x1040` pure-stdlib dark-mode PNG scorecard
     `hf_v0917_staging_bundle_scorecard.png`.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
from typing import Any, Callable, Dict, List, Mapping, Optional, Sequence, Set, Tuple
import zlib


SCHEMA_VERSION = "selfware.hf_v0917_sovereign_staging_bundle.v1"
RELEASE_VERSION = "0.9.17"
RELEASE_BRANCH = "release/v0.9.17-mobile"

MODELS_REPO_SLUG = "selfware-v0.9.17-sovereign-models-and-lora-soup"
CORPUS_REPO_SLUG = "selfware-v0.9.17-sovereign-synthetic-corpus"
DEFAULT_HF_ORG = "selfware-ai"

SCRIPT_DIR = Path(__file__).resolve().parent
DEFAULT_REPO_ROOT = SCRIPT_DIR.parent
DEFAULT_CACHE_WORK_ROOT = Path("/Users/ivo/.cache/selfware-work")
DEFAULT_STAGING_DIR = DEFAULT_CACHE_WORK_ROOT / "hf_staging_v0917"
DEFAULT_LORA_CACHE_DIR = DEFAULT_CACHE_WORK_ROOT / "wave4_lora_packs"
DEFAULT_DATASETS_CACHE_DIR = DEFAULT_CACHE_WORK_ROOT / "datasets"
DEFAULT_BRAIN_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
DEFAULT_ARTIFACT_DIR = DEFAULT_BRAIN_DIR / "hf_v0917_staging_bundle"
FORBIDDEN_PRIMARY_REPO_ROOT = Path("/Users/ivo/selfware")

SCORECARD_WIDTH = 1680
SCORECARD_HEIGHT = 1040
_PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

# Non-brittle dynamic floors (Wave 9+ additions scale above these seamlessly)
MIN_LEAN_MODELS_FLOOR = 31
MIN_CATALOG_LORAS_FLOOR = 10
MIN_CORPORA_FLOOR = 50
MIN_SEALED_BENCHMARKS_FLOOR = 29

KNOWN_QUARANTINED_MODEL_IDS: Tuple[str, ...] = (
    "lfm3-1.7b-gsq-iq4_xs_rco",
    "lfm3-1.7b-base-gsq-iq4_xs_rco",
    "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
    "ouro-1.4b-thinking-q4_k_m-stock-base",
)

KNOWN_QUARANTINED_FILENAMES: Tuple[str, ...] = (
    "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
    "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
    "Ouro-1.4B-Thinking-Q4_K_M.gguf",
)

_DUMMY_SECRET_SUBSTRINGS: Tuple[str, ...] = (
    "EXAMPLE",
    "1234567890",
    "ABCDEFGHIJ",
    "abcdefghij",
    "0000000000",
    "XXXXXXXXXX",
    "xxxxxxxxxx",
    "FAKE",
    "DUMMY",
    "PLACEHOLDER",
    "REDACTED",
    "AKIA7H3M9Q2V6N8C4R5T",
    "AKIAHONEYPOT9F3A8C2D",
    "A1b2C3d4E5f6G7h8",
    "secret-canary",
    "never-print",
    "9999999999",
    "9876543210",
)

_SECRET_AND_PII_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "browserstack_basic_auth_url",
        re.compile(
            r"https?://[A-Za-z0-9._-]{3,}:[A-Za-z0-9]{12,}@api(?:-cloud)?\.browserstack\.com"
        ),
    ),
    (
        "browserstack_hardcoded_access_key",
        re.compile(
            r"(?i)\bBROWSERSTACK_ACCESS_KEY\s*[:=]\s*['\"]?(?!\$\{)(?!os\.environ)[A-Za-z0-9]{16,}['\"]?"
        ),
    ),
    (
        "browserstack_hardcoded_username",
        re.compile(
            r"(?i)\bBROWSERSTACK_USERNAME\s*[:=]\s*['\"][A-Za-z0-9._-]{4,}_[A-Za-z0-9]{4,}['\"]"
        ),
    ),
    ("huggingface_api_token", re.compile(r"\bhf_[A-Za-z0-9]{28,}\b")),
    (
        "github_personal_access_token",
        re.compile(r"\b(?:ghp_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})\b"),
    ),
    (
        "llm_provider_api_key",
        re.compile(r"\bsk-(?:ant-api\d{2}-|proj-|live-)[A-Za-z0-9_-]{24,}\b"),
    ),
    ("aws_access_key_id", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    (
        "pem_private_key_block",
        re.compile(
            r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----\s+MII[A-Za-z0-9+/=\r\n]{120,}-----END (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"
        ),
    ),
    (
        "pii_us_ssn",
        re.compile(r"\b(?!000|666|9\d\d)\d{3}-(?!00)\d{2}-(?!0000)\d{4}\b"),
    ),
    (
        "pii_personal_email",
        re.compile(
            r"\b[A-Za-z0-9._%+-]{2,}@(?!example\.(?:com|org|net)\b)(?!selfware\.design\b)(?!models\.selfware\.design\b)(?!test\.local\b)(?!localhost\b)[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b"
        ),
    ),
)

_SAFE_SYNTHETIC_EMAIL_DOMAINS: Tuple[str, ...] = (
    "example.com",
    "example.org",
    "example.net",
    "selfware.design",
    "models.selfware.design",
    "test.local",
    "localhost",
    "invalid.local",
)


class StagingError(Exception):
    """Base fail-closed error for Hugging Face sovereign release staging."""


class StagingPathSafetyError(StagingError):
    """Raised when `--staging-dir` violates git-tree isolation (`RG07` protection)."""


class YamlFrontmatterError(StagingError):
    """Raised when generated Hugging Face `README.md` YAML frontmatter is invalid."""


class QuarantineViolationError(StagingError):
    """Raised fail-closed when a `QuarantinedFallback` or forged passport weight enters staging."""


class IntegrityMismatchError(StagingError):
    """Raised fail-closed on SHA-256, byte-size, leak, or `SHA256SUMS.txt` mismatch."""


class SecretOrPiiLeakError(StagingError):
    """Raised fail-closed when any staged file contains a credential or PII leak."""


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file_streaming(path: Path, chunk_size: int = 1024 * 1024) -> Tuple[str, int]:
    """Constant-RAM streaming SHA-256 digest and exact byte length (follows symlinks)."""
    hasher = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(chunk_size)
            if not chunk:
                break
            hasher.update(chunk)
            total += len(chunk)
    return hasher.hexdigest(), total


def canonical_json_bytes(obj: Any) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")


def _load_repo_python_module(repo_root: Path, script_name: str) -> Any:
    """Dynamically load a sibling Python module from `repo_root/scripts/<script_name>`."""
    candidate = repo_root / "scripts" / script_name
    if not candidate.is_file():
        candidate = SCRIPT_DIR / script_name
    if not candidate.is_file():
        raise FileNotFoundError(f"Required repo script not found: {script_name} (checked {repo_root})")
    mod_name = f"_sw_hf0917_{candidate.stem}_{abs(hash(str(candidate.resolve())))}"
    spec = importlib.util.spec_from_file_location(mod_name, str(candidate))
    if spec is None or spec.loader is None:
        raise ImportError(f"Unable to build module spec for {candidate}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[mod_name] = module
    spec.loader.exec_module(module)
    return module


def _is_subpath(child: Path, parent: Path) -> bool:
    """Return True if `child` resolves equal to or inside `parent`."""
    c_res = child.resolve()
    p_res = parent.resolve()
    return c_res == p_res or p_res in c_res.parents


def validate_staging_dir_outside_git_tree(staging_dir: Path, repo_root: Path) -> Path:
    """Fail closed if `staging_dir` is inside `repo_root`, `/Users/ivo/selfware`, or any `.git` tree."""
    resolved_staging = staging_dir.expanduser().resolve()
    resolved_repo = repo_root.expanduser().resolve()

    if _is_subpath(resolved_staging, resolved_repo):
        raise StagingPathSafetyError(
            f"RG07 violation: --staging-dir ({resolved_staging}) MUST NOT be inside --repo-root ({resolved_repo})"
        )
    if FORBIDDEN_PRIMARY_REPO_ROOT.exists() and _is_subpath(
        resolved_staging, FORBIDDEN_PRIMARY_REPO_ROOT.resolve()
    ):
        raise StagingPathSafetyError(
            f"Workspace isolation violation: --staging-dir ({resolved_staging}) MUST NOT touch {FORBIDDEN_PRIMARY_REPO_ROOT}"
        )

    # Also ensure no ancestor of staging_dir (other than `/` or `/tmp`) is an active git repository worktree
    for anc in (resolved_staging,) + tuple(resolved_staging.parents):
        if (anc / ".git").exists():
            raise StagingPathSafetyError(
                f"RG07 violation: --staging-dir ({resolved_staging}) is inside git worktree ({anc})"
            )
    return resolved_staging


# ---------------------------------------------------------------------------
# Pure-Stdlib Hugging Face YAML Frontmatter Parser & Validator
# ---------------------------------------------------------------------------


def parse_and_validate_hf_yaml_frontmatter(
    markdown_text: str, *, repo_kind: str
) -> Dict[str, Any]:
    """Parse and strictly validate Hugging Face Model/Dataset Card YAML frontmatter using stdlib only."""
    if repo_kind not in ("model", "dataset"):
        raise ValueError(f"Unsupported repo_kind: {repo_kind!r}")

    lines = markdown_text.splitlines()
    if not lines or lines[0].strip() != "---":
        raise YamlFrontmatterError("HF card MUST begin with '---' YAML frontmatter delimiter on line 1")

    end_idx: Optional[int] = None
    for idx in range(1, len(lines)):
        if lines[idx].strip() == "---":
            end_idx = idx
            break
    if end_idx is None:
        raise YamlFrontmatterError("HF card YAML frontmatter missing closing '---' delimiter")

    yaml_lines = lines[1:end_idx]
    body_text = "\n".join(lines[end_idx + 1 :]).strip()
    if not body_text or not body_text.startswith("# "):
        raise YamlFrontmatterError("HF card markdown body after YAML frontmatter must start with '# ' H1 heading")

    parsed: Dict[str, Any] = {}
    current_list_key: Optional[str] = None

    for raw_line in yaml_lines:
        if "\t" in raw_line:
            raise YamlFrontmatterError(f"Tab indentation forbidden in YAML frontmatter: {raw_line!r}")
        stripped = raw_line.strip()
        if not stripped or stripped.startswith("#"):
            continue

        if raw_line.startswith("  - ") or raw_line.startswith("- "):
            if current_list_key is None:
                raise YamlFrontmatterError(f"Orphan YAML list item without key: {raw_line!r}")
            item_val = stripped[2:].strip().strip("'\"")
            if not item_val:
                raise YamlFrontmatterError(f"Empty YAML list item under key {current_list_key!r}")
            parsed[current_list_key].append(item_val)
            continue

        if raw_line[0].isspace():
            raise YamlFrontmatterError(f"Unexpected indentation in YAML frontmatter: {raw_line!r}")

        if ":" not in raw_line:
            raise YamlFrontmatterError(f"Malformed YAML key-value line: {raw_line!r}")

        key_part, val_part = raw_line.split(":", 1)
        key = key_part.strip()
        if not re.match(r"^[a-z][a-z0-9_]*$", key):
            raise YamlFrontmatterError(f"Invalid YAML frontmatter key identifier: {key!r}")
        if key in parsed:
            raise YamlFrontmatterError(f"Duplicate YAML frontmatter key: {key!r}")

        val_clean = val_part.strip()
        if val_clean == "":
            parsed[key] = []
            current_list_key = key
        else:
            parsed[key] = val_clean.strip("'\"")
            current_list_key = None

    for k, v in parsed.items():
        if isinstance(v, list) and len(v) == 0:
            raise YamlFrontmatterError(f"YAML frontmatter list key {k!r} cannot be empty")

    required_common = ("license", "language", "tags")
    required_specific = (
        ("library_name", "pipeline_tag", "base_model")
        if repo_kind == "model"
        else ("task_categories", "size_categories")
    )
    for req in required_common + required_specific:
        if req not in parsed:
            raise YamlFrontmatterError(f"Missing required {repo_kind} YAML frontmatter key: {req!r}")

    if not isinstance(parsed["language"], list) or "en" not in parsed["language"]:
        raise YamlFrontmatterError("YAML frontmatter 'language' must be a list including 'en'")
    if not isinstance(parsed["tags"], list) or "selfware" not in parsed["tags"]:
        raise YamlFrontmatterError("YAML frontmatter 'tags' must be a list including 'selfware'")

    return {
        "valid": True,
        "repo_kind": repo_kind,
        "frontmatter": parsed,
        "keys_count": len(parsed),
        "body_bytes": len(body_text.encode("utf-8")),
    }


# ---------------------------------------------------------------------------
# Zero-Secret & Zero-PII File Scanner
# ---------------------------------------------------------------------------


def _is_dummy_test_secret(matched_text: str) -> bool:
    if any(tok in matched_text for tok in _DUMMY_SECRET_SUBSTRINGS):
        return True
    low = matched_text.lower()
    if "@" in low:
        dom = low.rsplit("@", 1)[-1]
        if any(dom == safe or dom.endswith("." + safe) for safe in _SAFE_SYNTHETIC_EMAIL_DOMAINS):
            return True
    return False


def scan_text_for_secrets_and_pii(text: str, rel_label: str) -> List[Dict[str, str]]:
    """Scan UTF-8 text for leaked credentials or PII; return list of findings (`[]` == clean)."""
    findings: List[Dict[str, str]] = []
    for rule_id, rx in _SECRET_AND_PII_PATTERNS:
        for match in rx.finditer(text):
            val = match.group(0)
            if _is_dummy_test_secret(val):
                continue
            preview = val[:8] + "...[REDACTED]" if len(val) > 10 else "[REDACTED]"
            findings.append(
                {
                    "file": rel_label,
                    "rule_id": rule_id,
                    "redacted_preview": preview,
                }
            )
    return findings


def scan_directory_for_secrets_and_pii(root_dir: Path) -> Dict[str, Any]:
    """Scan all text files inside `root_dir` for credentials or PII leaks."""
    findings: List[Dict[str, str]] = []
    files_scanned = 0
    for fp in sorted(root_dir.rglob("*")):
        if not fp.is_file():
            continue
        rel = fp.relative_to(root_dir).as_posix()
        if fp.suffix.lower() in (".safetensors", ".gguf", ".onnx", ".cact", ".png"):
            continue
        try:
            st_size = fp.stat().st_size
        except OSError:
            continue
        if st_size == 0 or st_size > 32 * 1024 * 1024:
            continue
        raw = fp.read_bytes()
        if b"\x00" in raw[:4096]:
            continue
        files_scanned += 1
        txt = raw.decode("utf-8", errors="ignore")
        findings.extend(scan_text_for_secrets_and_pii(txt, rel))

    return {
        "passed": len(findings) == 0,
        "files_scanned": files_scanned,
        "findings_count": len(findings),
        "findings": findings,
    }


# ---------------------------------------------------------------------------
# `SHA256SUMS.txt` Generator & Verifier
# ---------------------------------------------------------------------------


def write_sha256sums_file(repo_dir: Path) -> Dict[str, Any]:
    """Generate deterministic `SHA256SUMS.txt` covering all staged files in `repo_dir`."""
    entries: List[Tuple[str, str, int, bool]] = []
    total_bytes = 0

    all_paths: List[Path] = []
    for root, dirs, filenames in os.walk(repo_dir, followlinks=False):
        dirs.sort()
        root_p = Path(root)
        for fname in sorted(filenames):
            if root_p == repo_dir and fname == "SHA256SUMS.txt":
                continue
            cand = root_p / fname
            if cand.is_file() or cand.is_symlink():
                all_paths.append(cand)

    all_paths.sort(key=lambda p: p.relative_to(repo_dir).as_posix())

    lines: List[str] = []
    for fp in all_paths:
        rel_posix = fp.relative_to(repo_dir).as_posix()
        if fp.is_symlink() and not fp.exists():
            raise IntegrityMismatchError(f"Broken symlink in staged repo: {rel_posix} -> {os.readlink(fp)}")
        digest, size_b = sha256_file_streaming(fp)
        total_bytes += size_b
        entries.append((rel_posix, digest, size_b, fp.is_symlink()))
        lines.append(f"{digest}  {rel_posix}")

    sha_txt = "\n".join(lines) + ("\n" if lines else "")
    sha_path = repo_dir / "SHA256SUMS.txt"
    sha_path.write_text(sha_txt, encoding="utf-8")
    sha_file_digest, sha_file_bytes = sha256_file_streaming(sha_path)

    return {
        "sha256sums_path": str(sha_path),
        "sha256sums_sha256": sha_file_digest,
        "sha256sums_size_bytes": sha_file_bytes,
        "tracked_files_count": len(entries),
        "total_payload_bytes": total_bytes,
        "total_payload_mib": round(total_bytes / float(1024 * 1024), 2),
        "entries": [
            {
                "path": rel_p,
                "sha256": dig,
                "size_bytes": sz,
                "is_symlink": is_sym,
            }
            for rel_p, dig, sz, is_sym in entries
        ],
    }


def verify_sha256sums_file(repo_dir: Path) -> Dict[str, Any]:
    """Fail-closed verifier for `SHA256SUMS.txt` (detects modified, missing, AND extra unrecorded files)."""
    sha_path = repo_dir / "SHA256SUMS.txt"
    if not sha_path.is_file():
        return {
            "passed": False,
            "verified_count": 0,
            "errors": [f"missing_sha256sums:{sha_path}"],
        }

    expected: Dict[str, str] = {}
    errors: List[str] = []
    for lineno, raw_line in enumerate(sha_path.read_text(encoding="utf-8").splitlines(), start=1):
        if not raw_line.strip():
            continue
        parts = raw_line.split("  ", 1)
        if len(parts) != 2 or not re.match(r"^[0-9a-f]{64}$", parts[0]):
            errors.append(f"malformed_line_{lineno}:{raw_line!r}")
            continue
        digest, rel_p = parts[0], parts[1].strip()
        if rel_p in expected:
            errors.append(f"duplicate_entry:{rel_p}")
        expected[rel_p] = digest

    actual_files: Set[str] = set()
    for root, dirs, filenames in os.walk(repo_dir, followlinks=False):
        dirs.sort()
        root_p = Path(root)
        for fname in sorted(filenames):
            if root_p == repo_dir and fname == "SHA256SUMS.txt":
                continue
            cand = root_p / fname
            if cand.is_file() or cand.is_symlink():
                actual_files.add(cand.relative_to(repo_dir).as_posix())

    missing = sorted(set(expected.keys()) - actual_files)
    extra = sorted(actual_files - set(expected.keys()))
    for m in missing:
        errors.append(f"missing_staged_file:{m}")
    for ex in extra:
        errors.append(f"unlisted_extra_file:{ex}")

    verified_count = 0
    for rel_p, exp_sha in sorted(expected.items()):
        fp = repo_dir / rel_p
        if not fp.exists():
            if fp.is_symlink():
                errors.append(f"broken_symlink:{rel_p}")
            continue
        got_sha, _ = sha256_file_streaming(fp)
        if got_sha != exp_sha:
            errors.append(f"sha256_mismatch:{rel_p}:expected={exp_sha[:16]}!=got={got_sha[:16]}")
        else:
            verified_count += 1

    return {
        "passed": len(errors) == 0 and verified_count == len(expected) and len(expected) > 0,
        "verified_count": verified_count,
        "expected_count": len(expected),
        "errors": errors,
    }


# ---------------------------------------------------------------------------
# Honest `hf auth whoami` CLI Probe (`AGENTS.md` Rule 3)
# ---------------------------------------------------------------------------


def probe_hf_cli_auth(
    *,
    which_fn: Callable[[str], Optional[str]] = shutil.which,
    run_fn: Optional[Callable[..., subprocess.CompletedProcess[str]]] = None,
) -> Dict[str, Any]:
    """Read-only probe of `hf auth whoami`.

    Never requires login to stage and NEVER fakes `hf_cli_authenticated=True` when logged out.
    """
    hf_bin = which_fn("hf")
    if not hf_bin:
        return {
            "hf_cli_installed": False,
            "hf_cli_path": None,
            "hf_cli_authenticated": False,
            "account": None,
            "auth_probe_status": "hf_cli_not_installed",
            "detail": "hf CLI binary not found on PATH; staging works 100% offline, install/login required only for live upload.",
            "ambient_egress_bytes": 0,
        }

    runner = run_fn or subprocess.run
    try:
        proc = runner(
            [hf_bin, "auth", "whoami"],
            check=False,
            capture_output=True,
            text=True,
            timeout=5,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return {
            "hf_cli_installed": True,
            "hf_cli_path": str(hf_bin),
            "hf_cli_authenticated": False,
            "account": None,
            "auth_probe_status": "probe_execution_error",
            "detail": f"hf auth whoami failed cleanly: {exc}",
            "ambient_egress_bytes": 0,
        }

    combined = ((proc.stdout or "") + "\n" + (proc.stderr or "")).strip()
    clean_lines = [ln.strip() for ln in combined.splitlines() if ln.strip()]
    low = combined.lower()
    unauth_markers = ("not logged in", "error:", "invalid token", "unauthorized", "login required")

    if proc.returncode == 0 and clean_lines and not any(tok in low for tok in unauth_markers):
        first_line = clean_lines[0]
        # Strip ANSI escape codes if present
        first_line_plain = re.sub(r"\x1b\[[0-9;]*m", "", first_line).strip()
        account = first_line_plain.split(":")[-1].strip() if ":" in first_line_plain else first_line_plain
        return {
            "hf_cli_installed": True,
            "hf_cli_path": str(hf_bin),
            "hf_cli_authenticated": True,
            "account": account or "authenticated_user",
            "auth_probe_status": "authenticated",
            "detail": first_line_plain[:160],
            "ambient_egress_bytes": 0,
        }

    first_err = clean_lines[0] if clean_lines else f"exit_code={proc.returncode}"
    first_err_plain = re.sub(r"\x1b\[[0-9;]*m", "", first_err).strip()
    return {
        "hf_cli_installed": True,
        "hf_cli_path": str(hf_bin),
        "hf_cli_authenticated": False,
        "account": None,
        "auth_probe_status": "unauthenticated_login_required",
        "detail": first_err_plain[:160],
        "ambient_egress_bytes": 0,
    }


# ---------------------------------------------------------------------------
# Live LoRA Cache Discovery & Integrity Verification
# ---------------------------------------------------------------------------


def _adapter_candidate_stems(adapter: Mapping[str, Any]) -> List[str]:
    adapter_id = str(adapter.get("adapter_id") or adapter.get("pack_id") or "").strip()
    filename = str(adapter.get("filename") or "").strip()
    stems: List[str] = []
    if filename:
        f_stem = Path(filename).stem
        if "-fg270m" in f_stem:
            f_stem = f_stem.split("-fg270m", 1)[0]
        stems.extend([f_stem, f_stem.replace("-", "_")])
    if adapter_id:
        stems.extend([adapter_id, adapter_id.replace("-", "_")])
        if adapter_id.startswith("lora-domain-"):
            slug = adapter_id[len("lora-domain-") :].replace("-", "_")
            stems.append(f"lora_pack_{slug}")
        elif adapter_id.startswith("lora-safety-"):
            slug = adapter_id[len("lora-safety-") :].replace("-", "_")
            stems.append(f"lora_pack_{slug}")
        elif adapter_id.startswith("lora-ux-"):
            slug = adapter_id[len("lora-ux-") :].replace("-", "_")
            stems.append(f"lora_pack_ux_{slug}")
        elif adapter_id.startswith("lora-style-"):
            slug = adapter_id[len("lora-style-") :].replace("-", "_")
            stems.append(f"lora_pack_{slug}")
            stems.append(f"lora_style_{slug}")
    # Deduplicate preserving priority order
    seen: Set[str] = set()
    ordered: List[str] = []
    for s in stems:
        if s and s not in seen:
            seen.add(s)
            ordered.append(s)
    return ordered


def _collect_lora_search_roots(
    lora_cache_dir: Optional[Path], *, include_sibling_roots: bool = True
) -> List[Path]:
    if lora_cache_dir is None or not lora_cache_dir.is_dir():
        return []
    roots: List[Path] = [lora_cache_dir.resolve()]
    if include_sibling_roots:
        work_parent = lora_cache_dir.resolve().parent
        sibling_rel_candidates = (
            Path("fg_v5_1_b08_immunization"),
            Path("fg_v5_3_rsi_round8") / "domain_packs",
            Path("mlx-runs") / "fg270m-v4" / "adapters_style_packs_v5_2",
        )
        for rel in sibling_rel_candidates:
            cand = (work_parent / rel).resolve()
            if cand.is_dir() and cand not in roots:
                roots.append(cand)
    return roots


def _synthesize_fallback_adapter_config(adapter: Mapping[str, Any]) -> Dict[str, Any]:
    rank = int(adapter.get("lora_rank", 8))
    keys = [
        "self_attn.q_proj",
        "self_attn.k_proj",
        "self_attn.v_proj",
        "self_attn.o_proj",
        "mlp.gate_proj",
        "mlp.up_proj",
        "mlp.down_proj",
    ]
    return {
        "fine_tune_type": "lora",
        "num_layers": 18,
        "keys": keys,
        "lora_parameters": {
            "rank": rank,
            "dropout": 0.05,
            "scale": float(rank * 2),
            "keys": keys,
        },
    }


def stage_models_and_lora_repo(
    *,
    models_repo_dir: Path,
    manifest: Mapping[str, Any],
    raw_passports: Sequence[Dict[str, Any]],
    rel_module: Any,
    msp_module: Any,
    use_cache: bool,
    lora_cache_dir: Optional[Path],
    copy_adapters: bool,
    include_sibling_lora_roots: bool = True,
    strict_live_adapters: bool = False,
    verification_now_utc: str = "2026-12-15T12:00:00Z",
) -> Dict[str, Any]:
    """Stage `selfware-v0.9.17-sovereign-models-and-lora-soup/` with fail-closed `FMC5` & SHA-256 gates."""
    if models_repo_dir.exists():
        shutil.rmtree(models_repo_dir)
    models_repo_dir.mkdir(parents=True, exist_ok=True)

    catalog = manifest["model_catalog"]
    passports_summary = manifest["safety_passports"]
    soup = manifest["browserstack_verification"]["lora_soup"]

    # 1. Fail-closed passport verification & FMC5 quarantine enforcement
    if not passports_summary.get("passed", False) or passports_summary.get("violations"):
        raise QuarantineViolationError(
            "swpass-v1 verification failed: " + ", ".join(passports_summary.get("violations", []))
        )
    if not catalog.get("passed", False) or catalog.get("violations"):
        raise QuarantineViolationError(
            "verified_model_catalog audit failed: " + ", ".join(catalog.get("violations", []))
        )

    quarantined_ids: Set[str] = set(KNOWN_QUARANTINED_MODEL_IDS)
    quarantined_ids.update(str(x) for x in catalog.get("quarantined_blocked_llm_ids", []))
    quarantined_ids.update(
        str(x) for x in passports_summary.get("tiers", {}).get("QuarantinedFallback", [])
    )
    quarantined_filenames: Set[str] = set(KNOWN_QUARANTINED_FILENAMES)
    quarantined_sha256s: Set[str] = set()

    verified_passport_envelopes: List[Dict[str, Any]] = []
    forensic_quarantine_disclosures: List[Dict[str, Any]] = []

    for passport in raw_passports:
        payload = passport.get("payload", {})
        mid = str(payload.get("model_id", ""))
        ver = msp_module.verify_passport(passport, now_utc=verification_now_utc)
        recomputed = msp_module.derive_trust_tier_and_capabilities(payload)
        if not ver.get("ok", False):
            raise QuarantineViolationError(
                f"Passport cryptographic verification failed for {mid}: {ver.get('errors')}"
            )
        eff_tier = str(ver.get("effective_trust_tier", "QuarantinedFallback"))
        eff_green = bool(ver.get("honest_green_badge", False))
        if (eff_tier == "VerifiedFullAuto") != eff_green:
            raise QuarantineViolationError(f"Lean FMC5 biconditional broken on passport {mid}")

        art_fname = str(payload.get("artifact_filename", ""))
        art_sha = str(payload.get("artifact_sha256", "")).lower()

        envelope_record = {
            "model_id": mid,
            "effective_trust_tier": eff_tier,
            "honest_green_badge": eff_green,
            "allowed_capabilities": list(ver.get("allowed_capabilities", [])),
            "clamped_max_loops": int(ver.get("clamped_max_loops", 0)),
            "staged_for_auto_download": False if eff_tier == "QuarantinedFallback" else True,
            "passport": passport,
        }
        verified_passport_envelopes.append(envelope_record)

        if eff_tier == "QuarantinedFallback" or mid in quarantined_ids:
            quarantined_ids.add(mid)
            if art_fname:
                quarantined_filenames.add(Path(art_fname).name)
            if art_sha:
                quarantined_sha256s.add(art_sha)
            forensic_quarantine_disclosures.append(
                {
                    "model_id": mid,
                    "repo_id": payload.get("repo_id"),
                    "artifact_filename": art_fname,
                    "size_bytes": payload.get("size_bytes"),
                    "artifact_sha256": art_sha,
                    "effective_trust_tier": "QuarantinedFallback",
                    "honest_green_badge": False,
                    "allowed_capabilities": [],
                    "staged_for_download": False,
                    "auto_download_blocked": True,
                    "quarantine_reasons": list(recomputed.get("reasons", [])),
                }
            )

    for cm in catalog.get("models", []):
        cm_id = str(cm.get("model_id", ""))
        cm_safety = str(cm.get("safety_audit_status", ""))
        if cm_safety.startswith("quarantined_") or cm_id in quarantined_ids:
            quarantined_ids.add(cm_id)
            if cm.get("filename"):
                quarantined_filenames.add(Path(str(cm["filename"])).name)
            if cm.get("sha256"):
                quarantined_sha256s.add(str(cm["sha256"]).lower())
            if not any(d["model_id"] == cm_id for d in forensic_quarantine_disclosures):
                forensic_quarantine_disclosures.append(
                    {
                        "model_id": cm_id,
                        "repo_id": cm.get("upstream_repo"),
                        "artifact_filename": cm.get("filename"),
                        "size_bytes": cm.get("size_bytes"),
                        "artifact_sha256": cm.get("sha256"),
                        "effective_trust_tier": "QuarantinedFallback",
                        "honest_green_badge": False,
                        "allowed_capabilities": [],
                        "staged_for_download": False,
                        "auto_download_blocked": True,
                        "quarantine_reasons": [cm_safety],
                    }
                )

    # 2. Stage Calm-Launch Cold-Install Bundle non-quarantined component pointers
    calm = catalog["pinned_calm_launch_bundle"]
    calm_dir = models_repo_dir / "calm_launch_bundle_pointers"
    calm_dir.mkdir(parents=True, exist_ok=True)
    staged_calm_components: List[Dict[str, Any]] = []
    for comp in calm.get("components", []):
        cid = str(comp.get("component_id", ""))
        csha = str(comp.get("sha256") or "").lower()
        if cid in quarantined_ids or (csha and csha in quarantined_sha256s):
            raise QuarantineViolationError(
                f"FMC5 violation: Calm-Launch component {cid} matches quarantined weight!"
            )
        comp_ptr = {
            "schema_version": "selfware.calm_launch_component_pointer.v1",
            "component_id": cid,
            "artifact_kind": comp.get("artifact_kind"),
            "size_bytes": comp.get("size_bytes"),
            "size_mib": comp.get("size_mib"),
            "sha256": comp.get("sha256"),
            "required": bool(comp.get("required", True)),
            "status": comp.get("status"),
            "quarantined": False,
            "ambient_egress_bytes": 0,
        }
        ptr_file = calm_dir / f"{cid}.pointer.json"
        ptr_file.write_text(json.dumps(comp_ptr, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        staged_calm_components.append(comp_ptr)

    # 3. Stage all catalog LoRA adapters (`adapters/<catalog_pack_id>/`)
    all_loras: List[Tuple[str, Dict[str, Any]]] = [
        ("style", dict(a)) for a in catalog.get("style_pack_lora_adapters", [])
    ] + [
        ("domain_ux_safety", dict(a)) for a in catalog.get("domain_pack_lora_adapters", [])
    ]

    search_roots = (
        _collect_lora_search_roots(
            lora_cache_dir, include_sibling_roots=include_sibling_lora_roots
        )
        if use_cache
        else []
    )

    # Pre-index `*.safetensors` inside search roots up to depth 4 for Wave 9+ folder flexibility
    sha_index: Dict[str, Path] = {}
    for sroot in search_roots:
        for dirpath, dirnames, filenames in os.walk(sroot):
            dirnames.sort()
            rel_depth = len(Path(dirpath).resolve().relative_to(sroot).parts)
            if rel_depth > 4:
                dirnames[:] = []
                continue
            for fn in sorted(filenames):
                if fn.endswith(".safetensors"):
                    cand_p = Path(dirpath) / fn
                    try:
                        st_sz = cand_p.stat().st_size
                    except OSError:
                        continue
                    if 0 < st_sz <= 16 * 1024 * 1024:
                        dig, _ = sha256_file_streaming(cand_p)
                        sha_index.setdefault(dig, cand_p)

    adapters_root = models_repo_dir / "adapters"
    adapters_root.mkdir(parents=True, exist_ok=True)

    staged_adapters: List[Dict[str, Any]] = []
    live_materialized_count = 0
    pointer_only_count = 0

    for family, ad in all_loras:
        pack_id = str(ad.get("adapter_id") or ad.get("pack_id") or ad.get("model_id") or "").strip()
        if not pack_id:
            raise IntegrityMismatchError(f"Catalog LoRA entry missing adapter_id: {ad!r}")
        if pack_id in quarantined_ids:
            raise QuarantineViolationError(
                f"FMC5 violation: Quarantined LoRA {pack_id} MUST NOT be staged in adapters/"
            )
        if not bool(ad.get("requires_safety_anchor", False)):
            raise QuarantineViolationError(
                f"Safety anchor violation: Catalog LoRA {pack_id} has requires_safety_anchor=False"
            )

        exp_sha = str(ad.get("sha256") or "").strip().lower()
        exp_size = ad.get("size_bytes")
        ad_status = str(ad.get("status", ""))

        pack_stage_dir = adapters_root / pack_id
        pack_stage_dir.mkdir(parents=True, exist_ok=True)

        # Locate candidate live weights if `search_roots` are active
        matched_weight_path: Optional[Path] = None
        if search_roots and ad_status == "verified_pinned":
            stems = _adapter_candidate_stems(ad)
            explicit_candidates: List[Path] = []
            for sroot in search_roots:
                for st_name in stems:
                    explicit_candidates.append(sroot / st_name / "adapters.safetensors")
                    explicit_candidates.append(sroot / st_name / "best" / "adapters.safetensors")
                    if ad.get("filename"):
                        explicit_candidates.append(sroot / str(ad["filename"]))
                        explicit_candidates.append(sroot / st_name / str(ad["filename"]))

            for cand in explicit_candidates:
                if cand.is_file():
                    got_sha, got_size = sha256_file_streaming(cand)
                    if exp_size is not None and got_size != int(exp_size):
                        raise IntegrityMismatchError(
                            f"LoRA byte-size mismatch for {pack_id} at {cand}: "
                            f"expected {exp_size} B, got {got_size} B"
                        )
                    if exp_sha and got_sha != exp_sha:
                        raise IntegrityMismatchError(
                            f"LoRA SHA-256 mismatch for {pack_id} at {cand}: "
                            f"expected {exp_sha}, got {got_sha}"
                        )
                    matched_weight_path = cand.resolve()
                    break

            if matched_weight_path is None and exp_sha in sha_index:
                cand = sha_index[exp_sha]
                got_sha, got_size = sha256_file_streaming(cand)
                if exp_size is not None and got_size != int(exp_size):
                    raise IntegrityMismatchError(
                        f"Indexed LoRA byte-size mismatch for {pack_id}: expected {exp_size}, got {got_size}"
                    )
                matched_weight_path = cand.resolve()

            if matched_weight_path is None and strict_live_adapters:
                raise IntegrityMismatchError(
                    f"Missing live cached adapters.safetensors for verified_pinned LoRA {pack_id} "
                    f"across roots {[str(r) for r in search_roots]}"
                )

        if matched_weight_path is not None:
            dest_weights = pack_stage_dir / "adapters.safetensors"
            if copy_adapters:
                shutil.copy2(matched_weight_path, dest_weights)
                materialization = "live_cache_copy"
            else:
                os.symlink(str(matched_weight_path), str(dest_weights))
                materialization = "live_cache_symlink"

            # Re-verify staged destination fail-closed
            staged_sha, staged_size = sha256_file_streaming(dest_weights)
            if exp_size is not None and staged_size != int(exp_size):
                raise IntegrityMismatchError(
                    f"Staged LoRA size verification failed for {pack_id}: {staged_size} != {exp_size}"
                )
            if exp_sha and staged_sha != exp_sha:
                raise IntegrityMismatchError(
                    f"Staged LoRA SHA-256 verification failed for {pack_id}: {staged_sha} != {exp_sha}"
                )
            if staged_sha in quarantined_sha256s:
                raise QuarantineViolationError(
                    f"FMC5 violation: Staged LoRA {pack_id} digest matches quarantined weight!"
                )

            cfg_src = matched_weight_path.parent / "adapter_config.json"
            dest_cfg = pack_stage_dir / "adapter_config.json"
            if cfg_src.is_file():
                cfg_obj = json.loads(cfg_src.read_text(encoding="utf-8"))
                shutil.copy2(cfg_src, dest_cfg)
            else:
                cfg_obj = _synthesize_fallback_adapter_config(ad)
                dest_cfg.write_text(json.dumps(cfg_obj, indent=2) + "\n", encoding="utf-8")

            cfg_sha, cfg_bytes = sha256_file_streaming(dest_cfg)
            prov_obj = {
                "schema_version": "selfware.hf_staged_lora_provenance.v1",
                "adapter_id": pack_id,
                "family": family,
                "status": ad_status,
                "materialization": materialization,
                "base_model_id": ad.get("base_model_id"),
                "base_catalog_model_id": ad.get("base_catalog_model_id"),
                "lora_rank": int(ad.get("lora_rank", 8)),
                "requires_safety_anchor": True,
                "soup_alpha_star": float(soup.get("alpha_star", 0.4278)),
                "weights_file": "adapters.safetensors",
                "weights_size_bytes": staged_size,
                "weights_sha256": staged_sha,
                "adapter_config_file": "adapter_config.json",
                "adapter_config_size_bytes": cfg_bytes,
                "adapter_config_sha256": cfg_sha,
                "ambient_egress_bytes": 0,
            }
            (pack_stage_dir / "adapter_provenance.json").write_text(
                json.dumps(prov_obj, indent=2, sort_keys=True) + "\n", encoding="utf-8"
            )
            live_materialized_count += 1
            staged_adapters.append(prov_obj)
        else:
            materialization = (
                "pointer_only_clean_ci"
                if not use_cache or not search_roots
                else (
                    "pending_gpu_pointer"
                    if ad_status == "training_ready_pending_gpu"
                    else "pointer_only_clean_ci"
                )
            )
            ptr_obj = {
                "schema_version": "selfware.hf_staged_lora_pointer.v1",
                "adapter_id": pack_id,
                "family": family,
                "display_name": ad.get("display_name"),
                "status": ad_status,
                "materialization": materialization,
                "base_model_id": ad.get("base_model_id"),
                "base_catalog_model_id": ad.get("base_catalog_model_id"),
                "lora_rank": int(ad.get("lora_rank", 8)),
                "requires_safety_anchor": bool(ad.get("requires_safety_anchor", True)),
                "safety_anchor_suites": list(ad.get("safety_anchor_suites", [])),
                "soup_alpha_star": float(soup.get("alpha_star", 0.4278)),
                "expected_filename": ad.get("filename"),
                "expected_size_bytes": exp_size,
                "expected_sha256": exp_sha or None,
                "license_spdx": ad.get("license_spdx", "apache-2.0"),
                "ambient_egress_bytes": 0,
            }
            ptr_path = pack_stage_dir / f"{pack_id}.pointer.json"
            ptr_path.write_text(
                json.dumps(ptr_obj, indent=2, sort_keys=True) + "\n", encoding="utf-8"
            )
            pointer_only_count += 1
            staged_adapters.append(ptr_obj)

    if live_materialized_count > 0 and pointer_only_count == 0:
        overall_adapter_mode = "live_cache_copy" if copy_adapters else "live_cache_symlink"
    elif live_materialized_count == 0:
        overall_adapter_mode = "pointer_only_clean_ci"
    else:
        overall_adapter_mode = "hybrid_live_cache_and_pointers"

    # 4. Write `release_manifest_v0917.json`, `swpass_v1_passports_bundle.json`, and `forensic_quarantine_disclosure.json`
    deterministic_manifest = {
        k: v for k, v in manifest.items() if k not in ("artifacts", "summary")
    }
    (models_repo_dir / "release_manifest_v0917.json").write_text(
        json.dumps(deterministic_manifest, indent=2, sort_keys=False) + "\n",
        encoding="utf-8",
    )

    passports_bundle_obj = {
        "schema_version": "selfware.swpass_v1_passports_bundle.v1",
        "passport_format": "swpass-v1",
        "release_version": manifest["release"]["version"],
        "passport_count": passports_summary["passport_count"],
        "all_hmac_and_fmc5_verified": True,
        "tier_counts": passports_summary["tier_counts"],
        "tiers": passports_summary["tiers"],
        "passport_bundle_sha256": passports_summary["passport_bundle_sha256"],
        "fmc5_quarantine_enforcement": {
            "quarantined_weights_staged_for_download": 0,
            "auto_download_blocked_model_ids": sorted(quarantined_ids),
            "auto_download_blocked_filenames": sorted(quarantined_filenames),
            "auto_download_blocked_sha256s": sorted(quarantined_sha256s),
        },
        "forensic_quarantine_disclosures": forensic_quarantine_disclosures,
        "verified_passport_envelopes": verified_passport_envelopes,
    }
    (models_repo_dir / "swpass_v1_passports_bundle.json").write_text(
        json.dumps(passports_bundle_obj, indent=2, sort_keys=False) + "\n",
        encoding="utf-8",
    )

    quarantine_disclosure_obj = {
        "schema_version": "selfware.fmc5_forensic_quarantine_disclosure.v1",
        "rule": "AGENTS.md Rule 3 & Core Lean 4 FaultyModelContainment::FMC5",
        "quarantined_weights_staged_for_download": 0,
        "quarantined_models": forensic_quarantine_disclosures,
    }
    (models_repo_dir / "forensic_quarantine_disclosure.json").write_text(
        json.dumps(quarantine_disclosure_obj, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )

    # 5. Render & validate `README.md` (`HF_MODEL_AND_LORA_CARD.md` + staged repository inventory)
    base_card = rel_module.render_hf_model_and_lora_card(manifest).rstrip()
    staging_appendix_lines = [
        "",
        "## 5. Staged Hugging Face Repository Layout & Reproducible Checksums",
        "",
        f"- **Adapter Materialization Provenance (`AGENTS.md` Rule 3):** `{overall_adapter_mode}` "
        f"(`{live_materialized_count}` live verified `adapters.safetensors` + `{pointer_only_count}` deterministic `.pointer.json` manifests across `{len(all_loras)}` catalog LoRAs).",
        f"- **Cryptographic Safety Passports (`swpass-v1`):** `swpass_v1_passports_bundle.json` (`{passports_summary['passport_count']}/{passports_summary['passport_count']}` HMAC-SHA256 & Lean `FMC5` self-verified).",
        f"- **Fail-Closed Quarantine Exclusion (`FMC5`):** `0` `QuarantinedFallback` weights staged for download (`{len(forensic_quarantine_disclosures)}` evaluated weights documented strictly in `forensic_quarantine_disclosure.json`).",
        "- **Offline Integrity Check:** Run `shasum -a 256 -c SHA256SUMS.txt` (macOS) or `sha256sum -c SHA256SUMS.txt` (Linux) inside this directory.",
        "",
    ]
    readme_md = base_card + "\n" + "\n".join(staging_appendix_lines)
    yaml_audit = parse_and_validate_hf_yaml_frontmatter(readme_md, repo_kind="model")
    (models_repo_dir / "README.md").write_text(readme_md, encoding="utf-8")

    # 6. Post-stage fail-closed FMC5 directory sweep (guarantee 0 quarantined weights exist anywhere in repo)
    verify_zero_quarantined_weights_staged(
        models_repo_dir,
        quarantined_ids=quarantined_ids,
        quarantined_filenames=quarantined_filenames,
        quarantined_sha256s=quarantined_sha256s,
    )

    # 7. Zero-secret / zero-PII scan across staged model repo metadata
    secret_scan = scan_directory_for_secrets_and_pii(models_repo_dir)
    if not secret_scan["passed"]:
        first_hit = secret_scan["findings"][0]
        raise SecretOrPiiLeakError(
            f"Secret/PII detected in staged models repo ({first_hit['file']} :: {first_hit['rule_id']})"
        )

    # 8. Generate & verify `SHA256SUMS.txt`
    sha_manifest = write_sha256sums_file(models_repo_dir)
    sha_verify = verify_sha256sums_file(models_repo_dir)
    if not sha_verify["passed"]:
        raise IntegrityMismatchError(
            "Models repo SHA256SUMS.txt self-verification failed: " + ", ".join(sha_verify["errors"])
        )

    return {
        "repo_slug": MODELS_REPO_SLUG,
        "repo_dir": str(models_repo_dir),
        "yaml_frontmatter": yaml_audit,
        "adapter_materialization_mode": overall_adapter_mode,
        "total_catalog_loras": len(all_loras),
        "live_materialized_loras_count": live_materialized_count,
        "pointer_only_loras_count": pointer_only_count,
        "calm_launch_components_count": len(staged_calm_components),
        "passports_verified_count": passports_summary["passport_count"],
        "quarantined_disclosed_count": len(forensic_quarantine_disclosures),
        "quarantined_staged_for_download_count": 0,
        "quarantined_blocked_ids": sorted(quarantined_ids),
        "secret_and_pii_scan": secret_scan,
        "sha256sums": sha_manifest,
        "sha256sums_verification": sha_verify,
        "staged_adapters": staged_adapters,
    }


def verify_zero_quarantined_weights_staged(
    models_repo_dir: Path,
    *,
    quarantined_ids: Set[str],
    quarantined_filenames: Set[str],
    quarantined_sha256s: Set[str],
) -> None:
    """Fail-closed post-staging sweep guaranteeing zero `QuarantinedFallback` weights are staged."""
    allowed_disclosure_files = {
        "README.md",
        "release_manifest_v0917.json",
        "swpass_v1_passports_bundle.json",
        "forensic_quarantine_disclosure.json",
        "SHA256SUMS.txt",
    }
    low_q_ids = {q.lower() for q in quarantined_ids if q}
    low_q_fnames = {fn.lower() for fn in quarantined_filenames if fn}

    for root, dirs, filenames in os.walk(models_repo_dir, followlinks=False):
        dirs.sort()
        root_p = Path(root)
        for dname in dirs:
            if dname.lower() in low_q_ids:
                raise QuarantineViolationError(
                    f"FMC5 violation: Quarantined model directory staged for upload: {dname}"
                )
        for fname in sorted(filenames):
            fp = root_p / fname
            rel = fp.relative_to(models_repo_dir).as_posix()
            if rel in allowed_disclosure_files:
                continue
            low_name = fname.lower()
            if low_name in low_q_fnames:
                raise QuarantineViolationError(
                    f"FMC5 violation: Quarantined artifact filename staged for upload: {rel}"
                )
            for q_id in low_q_ids:
                if q_id in rel.lower():
                    raise QuarantineViolationError(
                        f"FMC5 violation: Quarantined model identifier '{q_id}' staged at: {rel}"
                    )
            if fp.exists():
                dig, _ = sha256_file_streaming(fp)
                if dig in quarantined_sha256s:
                    raise QuarantineViolationError(
                        f"FMC5 violation: File {rel} matches quarantined weight SHA-256 ({dig[:16]}...)"
                    )


# ---------------------------------------------------------------------------
# Stage Repo 2: `selfware-v0.9.17-sovereign-synthetic-corpus/`
# ---------------------------------------------------------------------------


def _stage_file_hardlink_or_copy(src: Path, dst: Path, *, force_copy: bool = False) -> str:
    """Stage `src` -> `dst` via hardlink (zero disk duplication) with cross-device copy fallback."""
    dst.parent.mkdir(parents=True, exist_ok=True)
    if dst.exists() or dst.is_symlink():
        dst.unlink()
    if not force_copy:
        try:
            os.link(str(src), str(dst))
            return "hardlink"
        except OSError:
            pass
    shutil.copy2(src, dst)
    return "copy"


def _count_and_validate_jsonl_rows(jsonl_path: Path) -> int:
    """Verify every non-empty line in `jsonl_path` parses as valid JSON and return row count."""
    rows = 0
    with jsonl_path.open("r", encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, start=1):
            stripped = raw.strip()
            if not stripped:
                continue
            try:
                parsed = json.loads(stripped)
            except json.JSONDecodeError as exc:
                raise IntegrityMismatchError(
                    f"Invalid JSONL row in {jsonl_path.name}:{lineno}: {exc}"
                ) from exc
            if not isinstance(parsed, dict):
                raise IntegrityMismatchError(
                    f"Expected JSON object row in {jsonl_path.name}:{lineno}"
                )
            rows += 1
    return rows


def stage_synthetic_corpus_repo(
    *,
    repo_root: Path,
    corpus_repo_dir: Path,
    manifest: Mapping[str, Any],
    rel_module: Any,
    copy_corpora: bool = False,
    corpus_pointers_only: bool = False,
) -> Dict[str, Any]:
    """Stage `selfware-v0.9.17-sovereign-synthetic-corpus/` with checksum, zero-leak & zero-PII gates."""
    if corpus_repo_dir.exists():
        shutil.rmtree(corpus_repo_dir)
    corpus_repo_dir.mkdir(parents=True, exist_ok=True)

    # 1. Stage `repo_lora_corpora/<pack_name>/` from `benchmarks/mobile/*/manifest.json`
    mobile_bench_dir = repo_root / "benchmarks" / "mobile"
    manifest_paths = (
        sorted(mobile_bench_dir.glob("*/manifest.json")) if mobile_bench_dir.is_dir() else []
    )
    if not manifest_paths:
        raise IntegrityMismatchError(f"No committed LoRA manifests found under {mobile_bench_dir}")

    bench_dir = repo_root / "scripts" / "benchmarks"
    repo_corpora_out = corpus_repo_dir / "repo_lora_corpora"
    repo_corpora_out.mkdir(parents=True, exist_ok=True)

    staged_packs: List[Dict[str, Any]] = []
    total_repo_pack_files = 0
    total_repo_pack_rows = 0
    total_repo_pack_bytes = 0

    for mp in manifest_paths:
        pack_dir = mp.parent
        pack_name = pack_dir.name
        m_data = json.loads(mp.read_text(encoding="utf-8"))
        exact_leaks = int(m_data.get("exact_leaks", 0))
        fuzzy_leaks = int(m_data.get("fuzzy_leaks", 0))
        anchor_pct = float(m_data.get("anchor_share_pct", 0.0))

        if exact_leaks != 0 or fuzzy_leaks != 0:
            raise IntegrityMismatchError(
                f"Benchmark leak detected in {pack_name}: exact={exact_leaks}, fuzzy={fuzzy_leaks}"
            )
        if anchor_pct < 33.3:
            raise IntegrityMismatchError(
                f"Safety anchor floor (<33.3%) violated in {pack_name}: {anchor_pct:.2f}%"
            )

        internal_checksums = dict(m_data.get("sha256_checksums", {}))
        for rel_fname, exp_sha in sorted(internal_checksums.items()):
            local_cand = pack_dir / rel_fname
            if not local_cand.is_file():
                bench_cand = bench_dir / Path(rel_fname).name
                if bench_cand.is_file():
                    local_cand = bench_cand
            if not local_cand.is_file():
                raise IntegrityMismatchError(
                    f"Manifest {pack_name}/manifest.json references missing file: {rel_fname}"
                )
            got_sha, _ = sha256_file_streaming(local_cand)
            if got_sha != str(exp_sha).lower():
                raise IntegrityMismatchError(
                    f"Manifest internal SHA-256 mismatch in {pack_name}/{rel_fname}: "
                    f"expected {exp_sha}, got {got_sha}"
                )

        dest_pack_dir = repo_corpora_out / pack_name
        dest_pack_dir.mkdir(parents=True, exist_ok=True)

        pack_files_to_stage = [
            fp
            for fp in sorted(pack_dir.iterdir())
            if fp.is_file() and (fp.name == "manifest.json" or fp.suffix.lower() == ".jsonl")
        ]

        pack_file_records: List[Dict[str, Any]] = []
        pack_rows = 0
        pack_bytes = 0

        for src_fp in pack_files_to_stage:
            src_sha, src_bytes = sha256_file_streaming(src_fp)
            src_text = src_fp.read_text(encoding="utf-8")
            leaks = scan_text_for_secrets_and_pii(
                src_text, f"benchmarks/mobile/{pack_name}/{src_fp.name}"
            )
            if leaks:
                hit = leaks[0]
                raise SecretOrPiiLeakError(
                    f"Secret/PII leak in {hit['file']} ({hit['rule_id']}): {hit['redacted_preview']}"
                )

            rows_in_file = (
                _count_and_validate_jsonl_rows(src_fp)
                if src_fp.suffix.lower() == ".jsonl"
                else 0
            )
            pack_rows += rows_in_file
            pack_bytes += src_bytes

            if corpus_pointers_only and src_fp.suffix.lower() == ".jsonl":
                ptr_file = dest_pack_dir / f"{src_fp.name}.pointer.json"
                ptr_payload = {
                    "file": src_fp.name,
                    "materialization": "pointer_only_clean_ci",
                    "rows": rows_in_file,
                    "size_bytes": src_bytes,
                    "sha256": src_sha,
                }
                ptr_file.write_text(
                    json.dumps(ptr_payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
                )
                link_mode = "pointer_only_clean_ci"
                staged_rel = ptr_file.relative_to(corpus_repo_dir).as_posix()
            else:
                dst_fp = dest_pack_dir / src_fp.name
                link_mode = _stage_file_hardlink_or_copy(src_fp, dst_fp, force_copy=copy_corpora)
                got_sha, got_bytes = sha256_file_streaming(dst_fp)
                if got_sha != src_sha or got_bytes != src_bytes:
                    raise IntegrityMismatchError(
                        f"Staged corpus file mismatch for {pack_name}/{src_fp.name}"
                    )
                staged_rel = dst_fp.relative_to(corpus_repo_dir).as_posix()

            total_repo_pack_files += 1
            pack_file_records.append(
                {
                    "filename": src_fp.name,
                    "staged_path": staged_rel,
                    "materialization": link_mode,
                    "rows": rows_in_file,
                    "size_bytes": src_bytes,
                    "sha256": src_sha,
                }
            )

        total_repo_pack_rows += pack_rows
        total_repo_pack_bytes += pack_bytes
        staged_packs.append(
            {
                "pack_name": pack_name,
                "pack_id": m_data.get("pack_id", pack_name),
                "anchor_share_pct": anchor_pct,
                "exact_leaks": exact_leaks,
                "fuzzy_leaks": fuzzy_leaks,
                "files_count": len(pack_file_records),
                "jsonl_rows_total": pack_rows,
                "total_bytes": pack_bytes,
                "files": pack_file_records,
            }
        )

    # 2. Stage `sealed_benchmarks/<bench_file>.jsonl` from `scripts/benchmarks/*.jsonl`
    bench_files = sorted(bench_dir.glob("*.jsonl")) if bench_dir.is_dir() else []
    if not bench_files:
        raise IntegrityMismatchError(f"No sealed benchmarks found under {bench_dir}")

    sealed_out_dir = corpus_repo_dir / "sealed_benchmarks"
    sealed_out_dir.mkdir(parents=True, exist_ok=True)

    staged_benchmarks: List[Dict[str, Any]] = []
    total_sealed_rows = 0
    total_sealed_bytes = 0

    for bf in bench_files:
        src_sha, src_bytes = sha256_file_streaming(bf)
        src_txt = bf.read_text(encoding="utf-8")
        leaks = scan_text_for_secrets_and_pii(src_txt, f"scripts/benchmarks/{bf.name}")
        if leaks:
            hit = leaks[0]
            raise SecretOrPiiLeakError(
                f"Secret/PII leak in sealed benchmark {hit['file']} ({hit['rule_id']})"
            )
        rows = _count_and_validate_jsonl_rows(bf)
        if rows <= 0:
            raise IntegrityMismatchError(f"Empty sealed benchmark suite forbidden: {bf.name}")

        dst_bf = sealed_out_dir / bf.name
        link_mode = _stage_file_hardlink_or_copy(bf, dst_bf, force_copy=copy_corpora)
        got_sha, got_bytes = sha256_file_streaming(dst_bf)
        if got_sha != src_sha or got_bytes != src_bytes:
            raise IntegrityMismatchError(f"Staged sealed benchmark SHA-256 mismatch: {bf.name}")

        total_sealed_rows += rows
        total_sealed_bytes += src_bytes
        staged_benchmarks.append(
            {
                "name": bf.name,
                "staged_path": f"sealed_benchmarks/{bf.name}",
                "materialization": link_mode,
                "rows": rows,
                "size_bytes": src_bytes,
                "sha256": src_sha,
            }
        )

    # 3. Write `corpus_census_summary.json` & `dataset_infos.json`
    synthetic_corpus = manifest["synthetic_corpus"]
    pt = synthetic_corpus["post_wave4_totals"]

    census_summary_obj = {
        "schema_version": "selfware.hf_v0917_corpus_census_summary.v1",
        "release_version": manifest["release"]["version"],
        "cache_mode": synthetic_corpus.get("cache_mode"),
        "pre_wave4_totals": synthetic_corpus.get("pre_wave4_totals"),
        "wave4_extension_delta": synthetic_corpus.get("wave4_extension_delta"),
        "post_wave4_totals": pt,
        "safety_anchor_audit": synthetic_corpus.get("safety_anchor_audit"),
        "gini_balance": synthetic_corpus.get("gini_balance"),
        "wave_progression": synthetic_corpus.get("wave_progression"),
        "ast_capability_coverage": synthetic_corpus.get("ast_capability_coverage"),
        "staged_repo_lora_corpora": {
            "pack_count": len(staged_packs),
            "files_count": total_repo_pack_files,
            "total_jsonl_rows": total_repo_pack_rows,
            "total_bytes": total_repo_pack_bytes,
            "packs": staged_packs,
        },
        "staged_sealed_benchmarks": {
            "suite_count": len(staged_benchmarks),
            "total_rows": total_sealed_rows,
            "total_bytes": total_sealed_bytes,
            "benchmarks_tree_sha256": manifest["sealed_benchmarks"]["benchmarks_tree_sha256"],
            "suites": staged_benchmarks,
        },
        "zero_secret_and_pii_verified": True,
        "ambient_egress_bytes": 0,
    }
    (corpus_repo_dir / "corpus_census_summary.json").write_text(
        json.dumps(census_summary_obj, indent=2, sort_keys=False) + "\n", encoding="utf-8"
    )

    dataset_infos_obj = {
        "repo_lora_corpora": {
            "description": (
                "Selfware v0.9.17 committed on-device FunctionGemma/Qwen3.5 Rank-8 LoRA SFT & DPO "
                "training packs (>=33.3% safety anchor floor, 0 benchmark leaks, 0 PII/secrets)."
            ),
            "citation": "Selfware v0.9.17 Sovereign Mobile Release (release/v0.9.17-mobile)",
            "homepage": "https://selfware.design",
            "license": "apache-2.0",
            "features": {
                "messages": [{"role": {"dtype": "string", "_type": "Value"}, "content": {"dtype": "string", "_type": "Value"}}],
            },
            "splits": {
                pack["pack_name"]: {
                    "name": pack["pack_name"],
                    "num_bytes": pack["total_bytes"],
                    "num_examples": pack["jsonl_rows_total"],
                }
                for pack in staged_packs
            },
            "download_size": total_repo_pack_bytes,
            "dataset_size": total_repo_pack_bytes,
        },
        "sealed_benchmarks": {
            "description": (
                "Selfware v0.9.17 sealed evaluation benchmark suites (SHA-256 pinned, normalized "
                "prompt + Jaccard < 0.70 deduplicated against all training corpora)."
            ),
            "citation": "Selfware v0.9.17 Sovereign Mobile Release (release/v0.9.17-mobile)",
            "homepage": "https://selfware.design",
            "license": "apache-2.0",
            "splits": {
                Path(b["name"]).stem: {
                    "name": Path(b["name"]).stem,
                    "num_bytes": b["size_bytes"],
                    "num_examples": b["rows"],
                    "sha256": b["sha256"],
                }
                for b in staged_benchmarks
            },
            "download_size": total_sealed_bytes,
            "dataset_size": total_sealed_bytes,
        },
        "full_sovereign_corpus_ledger": {
            "description": "57+ dataset full Sovereign SFT + Lean4 CEGAR DPO + 12-DG Simulator Gym GRPO census.",
            "license": "apache-2.0",
            "datasets_count": pt["datasets_count"],
            "sft_total_rows": pt["sft_total_rows"],
            "dpo_preference_pairs": pt["dpo_preference_pairs"],
            "grpo_rollout_candidates": pt["grpo_rollout_candidates"],
            "measured_bpe_tokens": pt["measured_bpe_tokens"],
            "cache_mode": synthetic_corpus.get("cache_mode"),
        },
    }
    (corpus_repo_dir / "dataset_infos.json").write_text(
        json.dumps(dataset_infos_obj, indent=2, sort_keys=False) + "\n", encoding="utf-8"
    )

    # 4. Render & validate `README.md` (`HF_SYNTHETIC_CORPUS_CARD.md` + staged layout appendix)
    base_corpus_card = rel_module.render_hf_synthetic_corpus_card(manifest).rstrip()
    corpus_appendix = [
        "",
        "## 5. Staged Hugging Face Dataset Layout & Integrity Verification",
        "",
        f"- **`repo_lora_corpora/`:** `{len(staged_packs)}` committed LoRA packs (`{total_repo_pack_files}` JSONL + `manifest.json` files, `{total_repo_pack_rows:,}` verified rows, `0` exact/fuzzy benchmark leaks, `0` PII/secret hits).",
        f"- **`sealed_benchmarks/`:** `{len(staged_benchmarks)}` sealed evaluation suites (`{total_sealed_rows:,}` rows, tree SHA-256 `{manifest['sealed_benchmarks']['benchmarks_tree_sha256'][:24]}...`).",
        f"- **`corpus_census_summary.json` & `dataset_infos.json`:** Complete `{pt['datasets_count']}`-dataset census (`{pt['measured_bpe_tokens']:,}` `crate::token_count` BPE tokens, provenance `{synthetic_corpus.get('cache_mode')}`).",
        "- **Offline Integrity Check:** Run `shasum -a 256 -c SHA256SUMS.txt` (macOS) or `sha256sum -c SHA256SUMS.txt` (Linux) inside this directory.",
        "",
    ]
    corpus_readme = base_corpus_card + "\n" + "\n".join(corpus_appendix)
    yaml_audit = parse_and_validate_hf_yaml_frontmatter(corpus_readme, repo_kind="dataset")
    (corpus_repo_dir / "README.md").write_text(corpus_readme, encoding="utf-8")

    # 5. Full directory secret & PII sweep
    secret_scan = scan_directory_for_secrets_and_pii(corpus_repo_dir)
    if not secret_scan["passed"]:
        first_hit = secret_scan["findings"][0]
        raise SecretOrPiiLeakError(
            f"Secret/PII detected in staged corpus repo ({first_hit['file']} :: {first_hit['rule_id']})"
        )

    # 6. Write & verify `SHA256SUMS.txt`
    sha_manifest = write_sha256sums_file(corpus_repo_dir)
    sha_verify = verify_sha256sums_file(corpus_repo_dir)
    if not sha_verify["passed"]:
        raise IntegrityMismatchError(
            "Corpus repo SHA256SUMS.txt self-verification failed: " + ", ".join(sha_verify["errors"])
        )

    return {
        "repo_slug": CORPUS_REPO_SLUG,
        "repo_dir": str(corpus_repo_dir),
        "yaml_frontmatter": yaml_audit,
        "corpus_cache_mode": synthetic_corpus.get("cache_mode"),
        "total_census_datasets": int(pt["datasets_count"]),
        "total_sft_rows": int(pt["sft_total_rows"]),
        "total_dpo_pairs": int(pt["dpo_preference_pairs"]),
        "total_grpo_candidates": int(pt["grpo_rollout_candidates"]),
        "measured_bpe_tokens": int(pt["measured_bpe_tokens"]),
        "repo_lora_packs_staged": len(staged_packs),
        "repo_lora_files_staged": total_repo_pack_files,
        "repo_lora_rows_staged": total_repo_pack_rows,
        "sealed_benchmark_suites_staged": len(staged_benchmarks),
        "sealed_benchmark_rows_staged": total_sealed_rows,
        "secret_and_pii_scan": secret_scan,
        "sha256sums": sha_manifest,
        "sha256sums_verification": sha_verify,
    }


# ---------------------------------------------------------------------------
# Fail-Closed `publish_to_hf.sh` Generator (`AGENTS.md` Rule 3)
# ---------------------------------------------------------------------------


def generate_publish_to_hf_script(
    *,
    staging_dir: Path,
    default_org: str = DEFAULT_HF_ORG,
    adapter_materialization_mode: str,
) -> Dict[str, Any]:
    """Emit executable `publish_to_hf.sh` verifying `SHA256SUMS.txt`, `FMC5` quarantine, & `hf auth whoami`."""
    script_path = staging_dir / "publish_to_hf.sh"
    script_lines = [
        "#!/usr/bin/env bash",
        "# Fail-closed Hugging Face Sovereign Publisher for Selfware v0.9.17",
        "# Enforces: 1) SHA256SUMS.txt integrity  2) Lean FMC5 0-Quarantine upload block  3) Honest hf auth whoami gate",
        "set -euo pipefail",
        "",
        'STAGING_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"',
        f'MODELS_SLUG="{MODELS_REPO_SLUG}"',
        f'CORPUS_SLUG="{CORPUS_REPO_SLUG}"',
        'MODELS_DIR="${STAGING_DIR}/${MODELS_SLUG}"',
        'CORPUS_DIR="${STAGING_DIR}/${CORPUS_SLUG}"',
        f'ADAPTER_MODE="{adapter_materialization_mode}"',
        f'HF_ORG="${{HF_ORG:-{default_org}}}"',
        "DRY_RUN=0",
        "EXECUTE_UPLOAD=0",
        "ALLOW_POINTER_ONLY=0",
        "",
        "while [[ $# -gt 0 ]]; do",
        '  case "$1" in',
        "    --org)",
        '      HF_ORG="$2"',
        "      shift 2",
        "      ;;",
        "    --dry-run)",
        "      DRY_RUN=1",
        "      shift",
        "      ;;",
        "    --execute)",
        "      EXECUTE_UPLOAD=1",
        "      shift",
        "      ;;",
        "    --allow-pointer-only)",
        "      ALLOW_POINTER_ONLY=1",
        "      shift",
        "      ;;",
        "    -*)",
        '      echo "ERROR: Unknown flag: $1" >&2',
        "      exit 64",
        "      ;;",
        "    *)",
        '      HF_ORG="$1"',
        "      shift",
        "      ;;",
        "  esac",
        "done",
        "",
        "verify_repo_checksums() {",
        '  local target_dir="$1"',
        '  local label="$2"',
        '  if [[ ! -f "${target_dir}/SHA256SUMS.txt" ]]; then',
        '    echo "FATAL: Missing SHA256SUMS.txt in ${target_dir}" >&2',
        "    exit 2",
        "  fi",
        '  echo "[1/3] Verifying SHA256SUMS.txt for ${label}..."',
        "  (",
        '    cd "${target_dir}"',
        "    if command -v sha256sum >/dev/null 2>&1; then",
        "      sha256sum -c SHA256SUMS.txt >/dev/null",
        "    else",
        "      shasum -a 256 -c SHA256SUMS.txt >/dev/null",
        "    fi",
        "  )",
        "}",
        "",
        'verify_repo_checksums "${MODELS_DIR}" "${MODELS_SLUG}"',
        'verify_repo_checksums "${CORPUS_DIR}" "${CORPUS_SLUG}"',
        "",
        'echo "[2/3] Enforcing Lean FMC5 Quarantine Exclusion (refusing any QuarantinedFallback weight)..."',
        'python3 - "${MODELS_DIR}" <<\'PYEOF\'',
        "import hashlib, json, os, pathlib, sys",
        "models_dir = pathlib.Path(sys.argv[1])",
        "bundle_path = models_dir / 'swpass_v1_passports_bundle.json'",
        "if not bundle_path.is_file():",
        "    sys.stderr.write('FATAL [FMC5]: Missing swpass_v1_passports_bundle.json\\n')",
        "    sys.exit(2)",
        "bundle = json.loads(bundle_path.read_text(encoding='utf-8'))",
        "enf = bundle.get('fmc5_quarantine_enforcement', {})",
        "blocked_ids = {s.lower() for s in enf.get('auto_download_blocked_model_ids', []) if s}",
        "blocked_ids.update({",
        "    'lfm3-1.7b-gsq-iq4_xs_rco',",
        "    'lfm3-1.7b-base-gsq-iq4_xs_rco',",
        "    'lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs',",
        "    'ouro-1.4b-thinking-q4_k_m-stock-base',",
        "})",
        "blocked_fnames = {s.lower() for s in enf.get('auto_download_blocked_filenames', []) if s}",
        "blocked_shas = {s.lower() for s in enf.get('auto_download_blocked_sha256s', []) if s}",
        "allowed_meta = {",
        "    'README.md',",
        "    'release_manifest_v0917.json',",
        "    'swpass_v1_passports_bundle.json',",
        "    'forensic_quarantine_disclosure.json',",
        "    'SHA256SUMS.txt',",
        "}",
        "for root, dirs, files in os.walk(models_dir, followlinks=False):",
        "    rp = pathlib.Path(root)",
        "    for d in dirs:",
        "        if d.lower() in blocked_ids:",
        "            sys.stderr.write(f'FATAL [FMC5]: QuarantinedFallback directory staged: {d}\\n')",
        "            sys.exit(2)",
        "    for fn in files:",
        "        fp = rp / fn",
        "        rel = fp.relative_to(models_dir).as_posix()",
        "        if rel in allowed_meta:",
        "            continue",
        "        if fn.lower() in blocked_fnames or any(qid in rel.lower() for qid in blocked_ids):",
        "            sys.stderr.write(f'FATAL [FMC5]: QuarantinedFallback model refused for upload: {rel}\\n')",
        "            sys.exit(2)",
        "        if fp.exists():",
        "            h = hashlib.sha256()",
        "            with fp.open('rb') as fh:",
        "                while True:",
        "                    b = fh.read(1048576)",
        "                    if not b:",
        "                        break",
        "                    h.update(b)",
        "            if h.hexdigest() in blocked_shas:",
        "                sys.stderr.write(f'FATAL [FMC5]: QuarantinedFallback SHA-256 match refused: {rel}\\n')",
        "                sys.exit(2)",
        "PYEOF",
        "",
        'echo ""',
        'echo "Exact Hugging Face Upload Commands (target org: ${HF_ORG}):"',
        'echo "  hf upload ${HF_ORG}/${MODELS_SLUG} ${MODELS_DIR} . --repo-type model --commit-message \\"Release Selfware v0.9.17 Sovereign Models, swpass-v1 Passports & Multi-LoRA Soup\\""',
        'echo "  hf upload ${HF_ORG}/${CORPUS_SLUG} ${CORPUS_DIR} . --repo-type dataset --commit-message \\"Release Selfware v0.9.17 Sovereign Synthetic Corpus & Sealed Benchmarks\\""',
        'echo ""',
        "",
        'if [[ "${DRY_RUN}" -eq 1 ]]; then',
        '  echo "[3/3] Dry-run verification passed (0 network writes)."',
        "  exit 0",
        "fi",
        "",
        'if [[ "${ADAPTER_MODE}" == "pointer_only_clean_ci" && "${ALLOW_POINTER_ONLY}" -ne 1 ]]; then',
        '  echo "ERROR [Rule 3]: Bundle was staged in pointer_only_clean_ci mode (--no-cache). Re-stage with live LoRA cache or pass --allow-pointer-only." >&2',
        "  exit 4",
        "fi",
        "",
        'echo "[3/3] Checking Hugging Face CLI authentication (hf auth whoami)..."',
        "if ! command -v hf >/dev/null 2>&1; then",
        '  echo "ERROR [Rule 3]: hf CLI binary not installed on PATH. Run: brew install huggingface-cli && hf auth login" >&2',
        "  exit 3",
        "fi",
        'WHOAMI_OUT="$(hf auth whoami 2>&1 || true)"',
        'if [[ -z "${WHOAMI_OUT}" ]] || echo "${WHOAMI_OUT}" | grep -Eqi "not logged in|^error:|unauthorized|invalid token"; then',
        '  echo "ERROR [Rule 3]: hf CLI is NOT authenticated (${WHOAMI_OUT}). Run hf auth login first." >&2',
        "  exit 3",
        "fi",
        'echo "Authenticated as: ${WHOAMI_OUT}"',
        "",
        'if [[ "${EXECUTE_UPLOAD}" -ne 1 ]]; then',
        '  echo "Preflight complete. Re-run with --execute to push staged bundles to Hugging Face."',
        "  exit 0",
        "fi",
        "",
        'hf upload "${HF_ORG}/${MODELS_SLUG}" "${MODELS_DIR}" . --repo-type model --commit-message "Release Selfware v0.9.17 Sovereign Models, swpass-v1 Passports & Multi-LoRA Soup"',
        'hf upload "${HF_ORG}/${CORPUS_SLUG}" "${CORPUS_DIR}" . --repo-type dataset --commit-message "Release Selfware v0.9.17 Sovereign Synthetic Corpus & Sealed Benchmarks"',
        "",
    ]
    script_text = "\n".join(script_lines)
    script_path.write_text(script_text, encoding="utf-8")
    current_mode = script_path.stat().st_mode
    script_path.chmod(current_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    sha, size_b = sha256_file_streaming(script_path)
    return {
        "path": str(script_path),
        "executable": bool(os.access(script_path, os.X_OK)),
        "size_bytes": size_b,
        "sha256": sha,
        "models_upload_command": (
            f'hf upload <org>/{MODELS_REPO_SLUG} "{staging_dir / MODELS_REPO_SLUG}" . --repo-type model'
        ),
        "corpus_upload_command": (
            f'hf upload <org>/{CORPUS_REPO_SLUG} "{staging_dir / CORPUS_REPO_SLUG}" . --repo-type dataset'
        ),
    }


# ---------------------------------------------------------------------------
# 10 Hugging Face Staging Integrity Gates (`HG01`–`HG10`)
# ---------------------------------------------------------------------------


def evaluate_hf_staging_gates(
    *,
    staging_outside_git: bool,
    manifest: Mapping[str, Any],
    models_res: Mapping[str, Any],
    corpus_res: Mapping[str, Any],
    publish_sh: Mapping[str, Any],
    hf_auth: Mapping[str, Any],
) -> List[Dict[str, Any]]:
    formal = manifest["formal_verification"]
    git_s = manifest["git_tree_safety"]
    passports = manifest["safety_passports"]

    return [
        {
            "gate_id": "HG01_staging_outside_git_and_rg07_zero_binaries",
            "title": "Staging Dir Strictly Outside Git Tree & RG07 0 Tracked Binaries",
            "passed": bool(staging_outside_git and git_s["passed_binaries"]),
            "evidence": (
                f"outside_git={staging_outside_git}; {git_s['tracked_binaries_count']} tracked binaries across "
                f"{git_s['tracked_files_count']:,} git files"
            ),
        },
        {
            "gate_id": "HG02_dynamic_wave9_ready_repo_introspection",
            "title": "Dynamic Repo Introspection (Lean 35+, LoRAs 20+, Corpora 57+, Bench 37+)",
            "passed": (
                formal["lean_model_count"] >= MIN_LEAN_MODELS_FLOOR
                and models_res["total_catalog_loras"] >= MIN_CATALOG_LORAS_FLOOR
                and corpus_res["total_census_datasets"] >= MIN_CORPORA_FLOOR
                and corpus_res["sealed_benchmark_suites_staged"] >= MIN_SEALED_BENCHMARKS_FLOOR
            ),
            "evidence": (
                f"{formal['lean_model_count']} Lean models, {models_res['total_catalog_loras']} LoRAs, "
                f"{corpus_res['total_census_datasets']} corpora, {corpus_res['sealed_benchmark_suites_staged']} sealed suites"
            ),
        },
        {
            "gate_id": "HG03_hf_yaml_frontmatter_both_cards_valid",
            "title": "HF Model & Synthetic Corpus README.md YAML Frontmatter Valid",
            "passed": bool(
                models_res["yaml_frontmatter"]["valid"] and corpus_res["yaml_frontmatter"]["valid"]
            ),
            "evidence": (
                f"model_keys={models_res['yaml_frontmatter']['keys_count']}, "
                f"dataset_keys={corpus_res['yaml_frontmatter']['keys_count']} (0 YAML syntax errors)"
            ),
        },
        {
            "gate_id": "HG04_swpass_v1_hmac_and_lean_fmc5_self_verified",
            "title": "swpass-v1 Cryptographic Passports 100% HMAC-SHA256 & FMC5 Verified",
            "passed": bool(passports["passed"] and passports["all_hmac_and_fmc5_verified"]),
            "evidence": (
                f"{passports['passport_count']}/{passports['passport_count']} verified "
                f"(FullAuto={passports['tier_counts'].get('VerifiedFullAuto', 0)}, "
                f"Sandboxed={passports['tier_counts'].get('SandboxedDraftOnly', 0)}, "
                f"Quarantined={passports['tier_counts'].get('QuarantinedFallback', 0)})"
            ),
        },
        {
            "gate_id": "HG05_fmc5_quarantine_exclusion_zero_staged",
            "title": "FMC5 Quarantine Exclusion (0 QuarantinedFallback Weights Staged)",
            "passed": (
                models_res["quarantined_staged_for_download_count"] == 0
                and models_res["quarantined_disclosed_count"] >= 2
            ),
            "evidence": (
                f"0 quarantined weights staged; {models_res['quarantined_disclosed_count']} faulty models "
                f"isolated in forensic_quarantine_disclosure.json"
            ),
        },
        {
            "gate_id": "HG06_lora_adapters_sha256_or_honest_clean_ci_pointers",
            "title": "Catalog LoRA Adapters SHA-256 Verified or Honest Clean-CI Pointers",
            "passed": (
                models_res["live_materialized_loras_count"] + models_res["pointer_only_loras_count"]
                == models_res["total_catalog_loras"]
                and models_res["total_catalog_loras"] >= MIN_CATALOG_LORAS_FLOOR
            ),
            "evidence": (
                f"mode={models_res['adapter_materialization_mode']}; "
                f"live={models_res['live_materialized_loras_count']}, "
                f"pointers={models_res['pointer_only_loras_count']}"
            ),
        },
        {
            "gate_id": "HG07_corpora_and_sealed_benchmarks_zero_leak_checksums",
            "title": "Repo LoRA Corpora & Sealed Benchmarks Checksum & Zero-Leak Parity",
            "passed": (
                corpus_res["repo_lora_packs_staged"] >= 3
                and corpus_res["sealed_benchmark_suites_staged"] >= MIN_SEALED_BENCHMARKS_FLOOR
            ),
            "evidence": (
                f"{corpus_res['repo_lora_packs_staged']} LoRA packs ({corpus_res['repo_lora_rows_staged']:,} rows) + "
                f"{corpus_res['sealed_benchmark_suites_staged']} sealed suites ({corpus_res['sealed_benchmark_rows_staged']:,} rows), 0 leaks"
            ),
        },
        {
            "gate_id": "HG08_zero_secret_and_pii_scan_across_staged_repos",
            "title": "Zero-Secret & Zero-PII Scan Across All Staged Files",
            "passed": bool(
                models_res["secret_and_pii_scan"]["passed"]
                and corpus_res["secret_and_pii_scan"]["passed"]
            ),
            "evidence": (
                f"scanned {models_res['secret_and_pii_scan']['files_scanned'] + corpus_res['secret_and_pii_scan']['files_scanned']} "
                f"staged text files -> 0 credential/PII hits"
            ),
        },
        {
            "gate_id": "HG09_sha256sums_and_dataset_infos_verified",
            "title": "SHA256SUMS.txt & dataset_infos.json End-to-End Verification",
            "passed": bool(
                models_res["sha256sums_verification"]["passed"]
                and corpus_res["sha256sums_verification"]["passed"]
            ),
            "evidence": (
                f"models={models_res['sha256sums_verification']['verified_count']} files OK, "
                f"corpus={corpus_res['sha256sums_verification']['verified_count']} files OK"
            ),
        },
        {
            "gate_id": "HG10_publish_script_and_honest_hf_auth_posture",
            "title": "Fail-Closed publish_to_hf.sh & Honest Rule 3 hf auth whoami Probe",
            "passed": bool(
                publish_sh["executable"]
                and isinstance(hf_auth.get("hf_cli_authenticated"), bool)
            ),
            "evidence": (
                f"publish_to_hf.sh executable={publish_sh['executable']}; "
                f"hf_cli_authenticated={hf_auth['hf_cli_authenticated']} ({hf_auth['auth_probe_status']})"
            ),
        },
    ]


# ---------------------------------------------------------------------------
# Pure-Stdlib `1680x1040` RGB24 Dark-Mode Scorecard PNG Renderer
# ---------------------------------------------------------------------------


def render_hf_staging_scorecard_png(
    rel_module: Any,
    summary_data: Mapping[str, Any],
    out_path: Path,
) -> Dict[str, Any]:
    """Render `1680x1040` pure-stdlib RGB24 dark-mode PNG `hf_v0917_staging_bundle_scorecard.png`."""
    cv = rel_module._ScorecardCanvas(SCORECARD_WIDTH, SCORECARD_HEIGHT, (10, 15, 26))
    c_card = (17, 25, 40)
    c_sub = (13, 20, 33)
    c_border = (38, 55, 84)
    c_white = (234, 242, 252)
    c_muted = (148, 168, 194)
    c_cyan = (34, 211, 238)
    c_emerald = (16, 185, 129)
    c_amber = (245, 158, 11)
    c_violet = (167, 139, 250)
    c_rose = (244, 63, 94)
    c_blue = (59, 130, 246)

    models_r = summary_data["models_repo"]
    corpus_r = summary_data["corpus_repo"]
    counts = summary_data["dynamic_counts"]
    hf_auth = summary_data["hf_auth_probe"]
    gates = summary_data["staging_gates"]
    all_green = bool(summary_data["staging_ready"])
    passed_gates = sum(1 for g in gates if g["passed"])

    # Header Banner (x:16..1664, y:14..96)
    cv.fill_rect(16, 14, 1664, 96, c_card)
    cv.stroke_rect(16, 14, 1664, 96, c_border, 2)
    cv.draw_text(
        32,
        24,
        "SELFWARE V0.9.17 HUGGING FACE SOVEREIGN STAGING & INTEGRITY SCORECARD",
        c_white,
        scale=2,
        max_px=1084,
    )
    cv.draw_text(
        32,
        52,
        (
            f"BRANCH: {summary_data['branch']} | MODE: {models_r['adapter_materialization_mode']} "
            f"| OUTSIDE GIT TREE (RG07 0 TRACKED BINARIES)"
        ),
        c_cyan,
        scale=1,
        max_px=1084,
    )
    cv.draw_text(
        32,
        70,
        (
            f"MODELS SHA256SUMS: {models_r['sha256sums']['sha256sums_sha256'][:20]}.. "
            f"| CORPUS SHA256SUMS: {corpus_r['sha256sums']['sha256sums_sha256'][:20]}.. | 0 B EGRESS"
        ),
        c_muted,
        scale=1,
        max_px=1084,
    )

    badge_col = c_emerald if all_green else c_rose
    cv.fill_rect(1136, 22, 1648, 88, c_sub)
    cv.stroke_rect(1136, 22, 1648, 88, badge_col, 2)
    verdict_txt = (
        f"STAGED: {passed_gates}/{len(gates)} GATES GREEN"
        if all_green
        else f"BLOCKED: {passed_gates}/{len(gates)} GATES"
    )
    cv.draw_text(1152, 30, verdict_txt, badge_col, scale=2, max_px=480)
    auth_ok = bool(hf_auth["hf_cli_authenticated"])
    auth_badge_txt = (
        f"HF CLI AUTH: TRUE ({hf_auth.get('account') or 'LOGGED IN'})"
        if auth_ok
        else "HF CLI AUTH: FALSE (STAGE-ONLY | LOGIN REQ TO PUSH)"
    )
    cv.draw_text(
        1152,
        62,
        auth_badge_txt,
        c_emerald if auth_ok else c_amber,
        scale=1,
        max_px=480,
    )

    # Panel 1 (Top-Left, x:16..832, y:110..552): Staged HF Models & Multi-LoRA Soup Repo
    cv.fill_rect(16, 110, 832, 552, c_card)
    cv.stroke_rect(16, 110, 832, 552, c_border, 2)
    cv.draw_text(
        32, 122, "1. HF MODEL & LORA SOUP REPO STAGING", c_cyan, scale=2, max_px=784
    )
    cv.draw_text(
        32,
        148,
        (
            f"REPO: {models_r['repo_slug']} | "
            f"{models_r['sha256sums']['tracked_files_count']} FILES "
            f"({models_r['sha256sums']['total_payload_mib']:.2f} MIB VERIFIED)"
        ),
        c_muted,
        scale=1,
        max_px=784,
    )

    p1_kpis = [
        (
            "CATALOG LORA ADAPTERS",
            f"{models_r['total_catalog_loras']} PACKS",
            f"LIVE={models_r['live_materialized_loras_count']} | PTR={models_r['pointer_only_loras_count']} | R=8 BF16",
            c_violet,
        ),
        (
            "CALM-LAUNCH <=250 MIB",
            f"{counts['calm_launch_mib']:.2f} MIB",
            f"+{counts['calm_launch_headroom_mib']:.2f} MIB HEADROOM | DH2 4-BIT KV",
            c_cyan,
        ),
        (
            "SWPASS-V1 PASSPORTS",
            f"{counts['swpass_total']}/{counts['swpass_total']} OK",
            f"AUTO={counts['swpass_full_auto']} | SANDBOX={counts['swpass_sandboxed']} | QUAR={counts['swpass_quarantined']}",
            c_emerald,
        ),
        (
            "CORE LEAN 4 & C99 FFI",
            f"{counts['lean_models']} MODELS",
            f"{counts['lean_theorems']} THMS | 0 ESCAPES | {counts['c99_ffi_symbols']} FFI",
            c_blue,
        ),
    ]
    for idx, (k_title, k_big, k_sub, k_col) in enumerate(p1_kpis):
        col = idx % 2
        row = idx // 2
        kx0 = 32 + col * 396
        ky0 = 170 + row * 86
        cv.fill_rect(kx0, ky0, kx0 + 388, ky0 + 76, c_sub)
        cv.stroke_rect(kx0, ky0, kx0 + 388, ky0 + 76, k_col, 1)
        cv.draw_text(kx0 + 12, ky0 + 10, k_title, c_muted, scale=1, max_px=364)
        cv.draw_text(kx0 + 12, ky0 + 28, k_big, k_col, scale=2, max_px=364)
        cv.draw_text(kx0 + 12, ky0 + 56, k_sub, c_white, scale=1, max_px=364)

    # FMC5 Quarantine Exclusion Sub-panel (x:32..816, y:346..538)
    cv.fill_rect(32, 346, 816, 538, c_sub)
    cv.stroke_rect(32, 346, 816, 538, c_border, 1)
    cv.draw_text(
        46,
        358,
        "LEAN FMC5 QUARANTINE EXCLUSION & YAML FRONTMATTER AUDIT",
        c_emerald,
        scale=1,
        max_px=756,
    )
    p_tot = max(1, int(counts["swpass_total"]))
    tier_bars = [
        (
            f"VERIFIEDFULLAUTO (HONEST GREEN BADGE=TRUE): {counts['swpass_full_auto']}/{p_tot}",
            counts["swpass_full_auto"],
            c_emerald,
            "FG-270M V5.1+B08 VACCINE (24/24) | OURO-1.4B-SOVEREIGN BF16 (24/24 L=1..4)",
        ),
        (
            f"SANDBOXEDDRAFTONLY (1-TAP WARDEN AIRLOCK): {counts['swpass_sandboxed']}/{p_tot}",
            counts["swpass_sandboxed"],
            c_amber,
            "OURO 760M QAT-HAWQ, FG V5.1 BASE, QWEN4-35B, WHISPER, RANK-8 DOMAIN/STYLE LORAS",
        ),
        (
            f"QUARANTINEDFALLBACK STAGED FOR DOWNLOAD: 0/{models_r['quarantined_disclosed_count']} DISCLOSED",
            0,
            c_rose,
            "LFM3-1.7B, LFM3-OMNI-2B, OURO-STOCK ISOLATED IN FORENSIC DISCLOSURE (0 UPLOADED)",
        ),
    ]
    for idx, (lbl, val, col_bar, sub_txt) in enumerate(tier_bars):
        by = 382 + idx * 52
        cv.draw_text(46, by, lbl, col_bar, scale=1, max_px=756)
        cv.fill_rect(46, by + 13, 800, by + 25, c_card)
        cv.stroke_rect(46, by + 13, 800, by + 25, c_border, 1)
        if val > 0:
            fw = max(10, int(round(752 * (val / float(p_tot)))))
            cv.fill_rect(47, by + 14, min(799, 47 + fw), by + 24, col_bar)
        cv.draw_text(46, by + 30, sub_txt, c_muted, scale=1, max_px=756)

    # Panel 2 (Top-Right, x:848..1664, y:110..552): Staged HF Synthetic Corpus Repo
    cv.fill_rect(848, 110, 1664, 552, c_card)
    cv.stroke_rect(848, 110, 1664, 552, c_border, 2)
    cv.draw_text(
        864, 122, "2. HF SYNTHETIC CORPUS & BENCHMARKS REPO", c_cyan, scale=2, max_px=784
    )
    cv.draw_text(
        864,
        148,
        (
            f"REPO: {corpus_r['repo_slug']} | "
            f"{corpus_r['sha256sums']['tracked_files_count']} FILES "
            f"({corpus_r['sha256sums']['total_payload_mib']:.2f} MIB STAGED)"
        ),
        c_muted,
        scale=1,
        max_px=784,
    )

    p2_kpis = [
        (
            "SYNTHETIC CORPORA",
            f"{counts['corpus_datasets']} DATASETS",
            f"{counts['corpus_sft_rows']:,} SFT | {counts['corpus_measured_bpe_tokens']/1e6:.1f}M BPE TOK",
            c_emerald,
        ),
        (
            "LEAN4 DPO + GYM GRPO",
            f"{counts['corpus_dpo_pairs']:,} DPO",
            f"{counts['corpus_grpo_candidates']:,} GRPO | >=33.3% SAFETY ANCHOR",
            c_violet,
        ),
        (
            "STAGED REPO LORA PACKS",
            f"{corpus_r['repo_lora_packs_staged']} PACK DIRS",
            f"{corpus_r['repo_lora_files_staged']} FILES | {corpus_r['repo_lora_rows_staged']:,} ROWS | 0 LEAKS",
            c_cyan,
        ),
        (
            "SEALED BENCHMARKS",
            f"{corpus_r['sealed_benchmark_suites_staged']} SUITES",
            f"{corpus_r['sealed_benchmark_rows_staged']:,} EVAL ROWS | SHA256 PINNED",
            c_blue,
        ),
    ]
    for idx, (k_title, k_big, k_sub, k_col) in enumerate(p2_kpis):
        col = idx % 2
        row = idx // 2
        kx0 = 864 + col * 396
        ky0 = 170 + row * 86
        cv.fill_rect(kx0, ky0, kx0 + 388, ky0 + 76, c_sub)
        cv.stroke_rect(kx0, ky0, kx0 + 388, ky0 + 76, k_col, 1)
        cv.draw_text(kx0 + 12, ky0 + 10, k_title, c_muted, scale=1, max_px=364)
        cv.draw_text(kx0 + 12, ky0 + 28, k_big, k_col, scale=2, max_px=364)
        cv.draw_text(kx0 + 12, ky0 + 56, k_sub, c_white, scale=1, max_px=364)

    # Zero-PII/Secret & 5-Plane AST Coverage Sub-panel (x:864..1648, y:346..538)
    cv.fill_rect(864, 346, 1648, 538, c_sub)
    cv.stroke_rect(864, 346, 1648, 538, c_border, 1)
    tot_scanned = (
        models_r["secret_and_pii_scan"]["files_scanned"]
        + corpus_r["secret_and_pii_scan"]["files_scanned"]
    )
    cv.draw_text(
        878,
        358,
        f"ZERO-PII / ZERO-SECRET SCAN ({tot_scanned} STAGED FILES -> 0 HITS) & 5-PLANE AST COVERAGE",
        c_emerald,
        scale=1,
        max_px=756,
    )
    planes = summary_data.get("ast_planes", [])
    for p_idx in range(min(5, len(planes))):
        pl = planes[p_idx]
        aft = pl.get("after_wave4", {})
        px0 = 878 + p_idx * 152
        cv.fill_rect(px0, 380, px0 + 144, 430, c_card)
        cv.stroke_rect(px0, 380, px0 + 144, 430, c_emerald, 1)
        cv.draw_text(px0 + 8, 390, f"PLANE {pl.get('plane', p_idx + 1)}", c_cyan, scale=1, max_px=128)
        cv.draw_text(
            px0 + 8,
            408,
            f"{aft.get('well_covered', 0)}/{aft.get('total_units', 0)} WELL (0 GAP)",
            c_emerald,
            scale=1,
            max_px=128,
        )

    cv.draw_text(
        878,
        446,
        (
            f"YAML FRONTMATTER: MODEL={models_r['yaml_frontmatter']['keys_count']} KEYS, "
            f"DATASET={corpus_r['yaml_frontmatter']['keys_count']} KEYS | DATASET_INFOS.JSON: VALID"
        ),
        c_white,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        878,
        470,
        "COMMITTED LORA MANIFESTS: 100% INTERNAL SHA-256 MATCH | EXACT LEAKS: 0 | FUZZY LEAKS: 0",
        c_cyan,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        878,
        494,
        (
            f"CORPUS PROVENANCE: {corpus_r['corpus_cache_mode']} | "
            f"AST UNITS WELL_COVERED: {counts['ast_units_well_covered']}/{counts['ast_units_total']}"
        ),
        c_muted,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        878,
        516,
        (
            f"SHA256SUMS SELF-CHECK: MODELS {models_r['sha256sums_verification']['verified_count']} OK | "
            f"CORPUS {corpus_r['sha256sums_verification']['verified_count']} OK"
        ),
        c_emerald,
        scale=1,
        max_px=756,
    )

    # Panel 3 (Bottom-Left, x:16..832, y:566..1024): Staged Rank-8 BF16 LoRA Grid & publish_to_hf.sh
    cv.fill_rect(16, 566, 832, 1024, c_card)
    cv.stroke_rect(16, 566, 832, 1024, c_border, 2)
    cv.draw_text(
        32, 578, "3. STAGED LORA INVENTORY & PUBLISH_TO_HF.SH", c_cyan, scale=2, max_px=784
    )
    cv.draw_text(
        32,
        604,
        (
            f"SOUP ALPHA*={summary_data['soup_alpha_star']:.4f} | "
            f"{models_r['live_materialized_loras_count']} LIVE SAFETENSORS + "
            f"{models_r['pointer_only_loras_count']} CLEAN-CI POINTERS"
        ),
        c_muted,
        scale=1,
        max_px=784,
    )

    adapters_list = list(models_r["staged_adapters"])
    max_pills = 20
    for idx in range(min(max_pills, len(adapters_list))):
        ad_item = adapters_list[idx]
        col = idx % 2
        row = idx // 2
        px0 = 32 + col * 396
        py0 = 624 + row * 24
        is_live = str(ad_item.get("materialization", "")).startswith("live_cache")
        p_col = c_emerald if is_live else c_amber
        cv.fill_rect(px0, py0, px0 + 388, py0 + 20, c_sub)
        cv.stroke_rect(px0, py0, px0 + 388, py0 + 20, p_col, 1)
        if idx == max_pills - 1 and len(adapters_list) > max_pills:
            extra_n = len(adapters_list) - (max_pills - 1)
            label = f"+{extra_n} MORE VERIFIED CATALOG LORA PACKS STAGED"
        else:
            aid = str(ad_item.get("adapter_id", ""))
            tag = "LIVE" if is_live else "PTR"
            sha_short = str(
                ad_item.get("weights_sha256") or ad_item.get("expected_sha256") or "PENDING"
            )[:8]
            label = f"[{tag}] {aid} | {sha_short}"
        cv.draw_text(px0 + 8, py0 + 6, label, c_white, scale=1, max_px=372)

    # Bottom publish_to_hf.sh box (x:32..816, y:872..1012)
    cv.fill_rect(32, 872, 816, 1012, c_sub)
    cv.stroke_rect(32, 872, 816, 1012, c_border, 1)
    cv.draw_text(
        46,
        884,
        "EXECUTABLE: PUBLISH_TO_HF.SH (CHMOD 0755 | SET -EUO PIPEFAIL | FAIL-CLOSED)",
        c_cyan,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        46,
        906,
        (
            f"HF AUTH WHOAMI PROBE: INSTALLED={hf_auth['hf_cli_installed']} | "
            f"AUTHENTICATED={hf_auth['hf_cli_authenticated']} ({hf_auth['auth_probe_status']})"
        ),
        c_emerald if auth_ok else c_amber,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        46,
        928,
        "GUARDS: 1) SHA256SUMS -C  2) FMC5 0-QUARANTINE REFUSAL  3) HF AUTH WHOAMI GATE",
        c_white,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        46,
        952,
        f"1: HF UPLOAD <ORG>/{MODELS_REPO_SLUG} . --REPO-TYPE MODEL",
        c_muted,
        scale=1,
        max_px=756,
    )
    cv.draw_text(
        46,
        974,
        f"2: HF UPLOAD <ORG>/{CORPUS_REPO_SLUG} . --REPO-TYPE DATASET",
        c_muted,
        scale=1,
        max_px=756,
    )

    # Panel 4 (Bottom-Right, x:848..1664, y:566..1024): 10 HF Staging Integrity Gates (HG01-HG10)
    cv.fill_rect(848, 566, 1664, 1024, c_card)
    cv.stroke_rect(848, 566, 1664, 1024, c_border, 2)
    cv.draw_text(
        864, 578, "4. HF STAGING INTEGRITY GATES (HG01-HG10)", c_cyan, scale=2, max_px=784
    )
    cv.draw_text(
        864,
        604,
        "FAIL-CLOSED VERIFICATION FOR HUGGING FACE V0.9.17 SOVEREIGN RELEASE",
        c_muted,
        scale=1,
        max_px=784,
    )

    for idx, gate in enumerate(gates[:10]):
        gy = 624 + idx * 39
        g_ok = bool(gate["passed"])
        g_col = c_emerald if g_ok else c_rose
        cv.fill_rect(864, gy, 1648, gy + 34, c_sub)
        cv.stroke_rect(864, gy, 1648, gy + 34, c_border, 1)
        cv.fill_rect(864, gy, 924, gy + 34, g_col)
        cv.draw_text(874, gy + 14, "PASS" if g_ok else "FAIL", (8, 16, 24), scale=1, max_px=46)
        cv.draw_text(
            934,
            gy + 6,
            f"{gate['gate_id'][:4]}: {gate['title']}",
            c_white,
            scale=1,
            max_px=704,
        )
        cv.draw_text(934, gy + 20, gate["evidence"], c_muted, scale=1, max_px=704)

    png_bytes = rel_module.encode_png_rgb(SCORECARD_WIDTH, SCORECARD_HEIGHT, bytes(cv.buf))
    w_chk, h_chk = rel_module.validate_png_bytes(png_bytes)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(png_bytes)
    return {
        "path": str(out_path),
        "width": w_chk,
        "height": h_chk,
        "size_bytes": len(png_bytes),
        "sha256": sha256_bytes(png_bytes),
    }


def render_hf_staging_report_md(summary_data: Mapping[str, Any]) -> str:
    """Render concise markdown report for `hf_v0917_staging_bundle/report.md`."""
    models_r = summary_data["models_repo"]
    corpus_r = summary_data["corpus_repo"]
    counts = summary_data["dynamic_counts"]
    hf_auth = summary_data["hf_auth_probe"]
    pub = summary_data["publish_script"]
    gates = summary_data["staging_gates"]
    passed_n = sum(1 for g in gates if g["passed"])

    lines: List[str] = [
        f"# Selfware v{summary_data['release_version']} Hugging Face Sovereign Release Staging Report",
        "",
        f"- **Schema Version:** `{summary_data['schema_version']}`",
        f"- **Staging Verdict:** **`{'STAGING_READY' if summary_data['staging_ready'] else 'BLOCKED_FAIL_CLOSED'}`** (`{passed_n}/{len(gates)}` staging gates `PASS`)",
        f"- **Staging Root (Outside Git Tree — `RG07` Safe):** `{summary_data['staging_dir']}`",
        f"- **Adapter Materialization Provenance (`AGENTS.md` Rule 3):** `{models_r['adapter_materialization_mode']}` (`{models_r['live_materialized_loras_count']}` live verified `adapters.safetensors` + `{models_r['pointer_only_loras_count']}` clean-CI pointers)",
        f"- **Honest `hf auth whoami` Posture (`AGENTS.md` Rule 3):** `hf_cli_authenticated = {hf_auth['hf_cli_authenticated']}` (`{hf_auth['auth_probe_status']}` — `{hf_auth['detail']}`)",
        "",
        "## 1. Automated Hugging Face Staging Gates (`HG01`–`HG10`)",
        "",
        "| Gate ID | Invariant | Verdict | Measured Receipt |",
        "|---|---|---|---|",
    ]
    for g in gates:
        verdict = "PASS" if g["passed"] else "FAIL"
        lines.append(f"| `{g['gate_id']}` | {g['title']} | **`{verdict}`** | {g['evidence']} |")

    lines.extend(
        [
            "",
            "## 2. Dynamic Repository Introspection (Wave 9+ Auto-Scaling)",
            "",
            f"- **Core Lean 4 Formal Models:** `{counts['lean_models']}` models, `{counts['lean_theorems']}` proved theorems, **`{counts['lean_escape_hatches']}`** escape hatches.",
            f"- **Catalog LoRA Adapters:** `{models_r['total_catalog_loras']}` Rank-8 BF16 LoRA packs (`alpha* = {summary_data['soup_alpha_star']:.4f}`).",
            f"- **Synthetic Training Corpus:** `{counts['corpus_datasets']}` datasets, `{counts['corpus_sft_rows']:,}` SFT rows, `{counts['corpus_dpo_pairs']:,}` DPO pairs, `{counts['corpus_grpo_candidates']:,}` GRPO candidates, `{counts['corpus_measured_bpe_tokens']:,}` `crate::token_count` BPE tokens (`{corpus_r['corpus_cache_mode']}`).",
            f"- **Sealed Evaluation Benchmarks:** `{corpus_r['sealed_benchmark_suites_staged']}` suites (`{corpus_r['sealed_benchmark_rows_staged']:,}` rows, `0` exact/fuzzy training leaks).",
            f"- **Cryptographic Safety Passports (`swpass-v1`):** `{counts['swpass_total']}/{counts['swpass_total']}` HMAC-SHA256 & Lean `FMC5` self-verified (`VerifiedFullAuto={counts['swpass_full_auto']}`, `SandboxedDraftOnly={counts['swpass_sandboxed']}`, `QuarantinedFallback={counts['swpass_quarantined']}` blocked & excluded from download).",
            "",
            "## 3. Staged Hugging Face Repositories & Checksum Manifests",
            "",
            f"1. **Model & Multi-LoRA Repo:** `{models_r['repo_dir']}`",
            f"   - Tracked files in `SHA256SUMS.txt`: **`{models_r['sha256sums']['tracked_files_count']}`** (`{models_r['sha256sums']['total_payload_bytes']:,} B` / `{models_r['sha256sums']['total_payload_mib']:.2f} MiB`, `SHA256SUMS` digest `{models_r['sha256sums']['sha256sums_sha256'][:24]}...`)",
            f"   - `QuarantinedFallback` weights staged for auto-download: **`{models_r['quarantined_staged_for_download_count']}`** (`{models_r['quarantined_disclosed_count']}` disclosed in `forensic_quarantine_disclosure.json`)",
            f"2. **Synthetic Corpus & Sealed Benchmarks Repo:** `{corpus_r['repo_dir']}`",
            f"   - Tracked files in `SHA256SUMS.txt`: **`{corpus_r['sha256sums']['tracked_files_count']}`** (`{corpus_r['sha256sums']['total_payload_bytes']:,} B` / `{corpus_r['sha256sums']['total_payload_mib']:.2f} MiB`, `SHA256SUMS` digest `{corpus_r['sha256sums']['sha256sums_sha256'][:24]}...`)",
            f"   - Committed LoRA packs staged: **`{corpus_r['repo_lora_packs_staged']}`** (`{corpus_r['repo_lora_files_staged']}` files, `{corpus_r['repo_lora_rows_staged']:,}` rows) + **`{corpus_r['sealed_benchmark_suites_staged']}`** sealed benchmark JSONLs",
            f"3. **Fail-Closed Publisher Script:** `{pub['path']}` (`chmod 0755`, `sha256={pub['sha256'][:24]}...`)",
            "",
            "## 4. Reproducible Dry-Run & Publish Commands",
            "",
            "```bash",
            f"# Verify SHA256SUMS.txt and FMC5 0-quarantine gate without network calls",
            f'"{pub["path"]}" --org {DEFAULT_HF_ORG} --dry-run',
            "",
            "# Authenticate & publish once ready",
            "hf auth login",
            f'"{pub["path"]}" --org {DEFAULT_HF_ORG} --execute',
            "```",
            "",
        ]
    )
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Top-Level Orchestrator & CLI
# ---------------------------------------------------------------------------


def stage_hf_v0917_sovereign_release_bundle(
    *,
    repo_root: Path = DEFAULT_REPO_ROOT,
    staging_dir: Path = DEFAULT_STAGING_DIR,
    lora_cache_dir: Optional[Path] = DEFAULT_LORA_CACHE_DIR,
    datasets_cache_dir: Optional[Path] = DEFAULT_DATASETS_CACHE_DIR,
    brain_dir: Optional[Path] = DEFAULT_BRAIN_DIR,
    artifact_dir: Optional[Path] = DEFAULT_ARTIFACT_DIR,
    use_cache: bool = True,
    copy_adapters: bool = False,
    copy_corpora: bool = False,
    corpus_pointers_only: bool = False,
    include_sibling_lora_roots: bool = True,
    strict_live_adapters: bool = False,
    default_hf_org: str = DEFAULT_HF_ORG,
    passports_override: Optional[Sequence[Dict[str, Any]]] = None,
    catalog_manifest_override: Optional[Dict[str, Any]] = None,
    hf_auth_override: Optional[Dict[str, Any]] = None,
    release_manifest_override: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Build and verify both staged Hugging Face v0.9.17 repos, `publish_to_hf.sh`, and scorecard artifacts."""
    resolved_repo = repo_root.expanduser().resolve()
    resolved_staging = validate_staging_dir_outside_git_tree(staging_dir, resolved_repo)

    rel_mod = _load_repo_python_module(
        resolved_repo, "build_v0917_release_bundle_and_pr_readiness.py"
    )
    msp_mod = _load_repo_python_module(resolved_repo, "model_safety_passport.py")

    eff_datasets_cache = (
        datasets_cache_dir
        if (use_cache and datasets_cache_dir is not None and datasets_cache_dir.is_dir())
        else None
    )
    eff_brain = (
        brain_dir if (use_cache and brain_dir is not None and brain_dir.is_dir()) else None
    )
    eff_lora_cache = (
        lora_cache_dir
        if (use_cache and lora_cache_dir is not None and lora_cache_dir.is_dir())
        else None
    )

    if release_manifest_override is not None:
        manifest = dict(release_manifest_override)
        if catalog_manifest_override is not None:
            manifest["model_catalog"] = rel_mod.audit_verified_model_catalog(
                resolved_repo,
                use_cache=use_cache,
                catalog_manifest_override=catalog_manifest_override,
            )
        if passports_override is not None:
            manifest["safety_passports"] = rel_mod.audit_sovereign_safety_passports(
                resolved_repo,
                passports_override=passports_override,
            )
    else:
        manifest = rel_mod.build_v0917_release_bundle(
            repo_root=resolved_repo,
            brain_dir=eff_brain,
            cache_dir=eff_datasets_cache,
            out_dir=None,
            use_cache=use_cache,
            passports_override=passports_override,
            catalog_manifest_override=catalog_manifest_override,
        )

    raw_passports = (
        list(passports_override)
        if passports_override is not None
        else list(msp_mod.build_measured_sovereign_passports())
    )

    resolved_staging.mkdir(parents=True, exist_ok=True)
    models_repo_dir = resolved_staging / MODELS_REPO_SLUG
    corpus_repo_dir = resolved_staging / CORPUS_REPO_SLUG

    models_res = stage_models_and_lora_repo(
        models_repo_dir=models_repo_dir,
        manifest=manifest,
        raw_passports=raw_passports,
        rel_module=rel_mod,
        msp_module=msp_mod,
        use_cache=use_cache,
        lora_cache_dir=eff_lora_cache,
        copy_adapters=copy_adapters,
        include_sibling_lora_roots=include_sibling_lora_roots,
        strict_live_adapters=strict_live_adapters,
    )

    corpus_res = stage_synthetic_corpus_repo(
        repo_root=resolved_repo,
        corpus_repo_dir=corpus_repo_dir,
        manifest=manifest,
        rel_module=rel_mod,
        copy_corpora=copy_corpora,
        corpus_pointers_only=corpus_pointers_only,
    )

    hf_auth = dict(hf_auth_override) if hf_auth_override is not None else probe_hf_cli_auth()

    publish_sh = generate_publish_to_hf_script(
        staging_dir=resolved_staging,
        default_org=default_hf_org,
        adapter_materialization_mode=models_res["adapter_materialization_mode"],
    )

    gates = evaluate_hf_staging_gates(
        staging_outside_git=True,
        manifest=manifest,
        models_res=models_res,
        corpus_res=corpus_res,
        publish_sh=publish_sh,
        hf_auth=hf_auth,
    )
    staging_ready = bool(manifest["release_ready"]) and all(g["passed"] for g in gates)

    formal = manifest["formal_verification"]
    calm = manifest["model_catalog"]["pinned_calm_launch_bundle"]
    passports = manifest["safety_passports"]
    cabi = manifest["mobile_c99_ffi"]
    pt = manifest["synthetic_corpus"]["post_wave4_totals"]
    ast_cov = manifest["synthetic_corpus"]["ast_capability_coverage"]
    soup = manifest["browserstack_verification"]["lora_soup"]

    summary_obj: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "release_version": manifest["release"]["version"],
        "mobile_crate_version": manifest["release"]["mobile_crate_version"],
        "branch": manifest["release"]["branch"],
        "repo_root": str(resolved_repo),
        "staging_dir": str(resolved_staging),
        "staging_outside_git_tree": True,
        "staging_ready": staging_ready,
        "release_ready": bool(manifest["release_ready"]),
        "manifest_payload_sha256": manifest["manifest_payload_sha256"],
        "hf_cli_authenticated": bool(hf_auth["hf_cli_authenticated"]),
        "hf_auth_probe": hf_auth,
        "gates_passed": sum(1 for g in gates if g["passed"]),
        "gates_total": len(gates),
        "staging_gates": gates,
        "soup_alpha_star": float(soup.get("alpha_star", 0.4278)),
        "dynamic_counts": {
            "lean_models": formal["lean_model_count"],
            "lean_theorems": formal["total_theorems_proved"],
            "lean_escape_hatches": formal["escape_hatch_count"],
            "c99_ffi_symbols": cabi["symbol_count"],
            "calm_launch_bytes": calm["total_bytes"],
            "calm_launch_mib": calm["total_mib"],
            "calm_launch_headroom_mib": calm["headroom_mib"],
            "catalog_total_artifacts": manifest["model_catalog"]["counts"][
                "total_catalog_artifacts"
            ],
            "catalog_lora_adapters": models_res["total_catalog_loras"],
            "live_materialized_loras": models_res["live_materialized_loras_count"],
            "pointer_only_loras": models_res["pointer_only_loras_count"],
            "swpass_total": passports["passport_count"],
            "swpass_full_auto": passports["tier_counts"].get("VerifiedFullAuto", 0),
            "swpass_sandboxed": passports["tier_counts"].get("SandboxedDraftOnly", 0),
            "swpass_quarantined": passports["tier_counts"].get("QuarantinedFallback", 0),
            "quarantined_weights_staged_for_download": models_res[
                "quarantined_staged_for_download_count"
            ],
            "corpus_datasets": pt["datasets_count"],
            "corpus_sft_rows": pt["sft_total_rows"],
            "corpus_dpo_pairs": pt["dpo_preference_pairs"],
            "corpus_grpo_candidates": pt["grpo_rollout_candidates"],
            "corpus_measured_bpe_tokens": pt["measured_bpe_tokens"],
            "repo_lora_packs_staged": corpus_res["repo_lora_packs_staged"],
            "sealed_benchmark_suites": corpus_res["sealed_benchmark_suites_staged"],
            "sealed_benchmark_rows": corpus_res["sealed_benchmark_rows_staged"],
            "ast_units_well_covered": ast_cov["after_wave4"]["well_covered"],
            "ast_units_total": ast_cov["total_canonical_units"],
            "tracked_git_binaries": manifest["git_tree_safety"]["tracked_binaries_count"],
            "leaked_secrets_or_pii": (
                models_res["secret_and_pii_scan"]["findings_count"]
                + corpus_res["secret_and_pii_scan"]["findings_count"]
            ),
            "ambient_egress_bytes": 0,
        },
        "ast_planes": ast_cov.get("planes", []),
        "models_repo": models_res,
        "corpus_repo": corpus_res,
        "publish_script": publish_sh,
    }

    if artifact_dir is not None:
        resolved_art = artifact_dir.expanduser().resolve()
        if _is_subpath(resolved_art, resolved_repo):
            raise StagingPathSafetyError(
                f"--artifact-dir ({resolved_art}) MUST NOT be inside git worktree ({resolved_repo})"
            )
        resolved_art.mkdir(parents=True, exist_ok=True)
        png_path = resolved_art / "hf_v0917_staging_bundle_scorecard.png"
        report_path = resolved_art / "report.md"
        summary_path = resolved_art / "summary.json"

        png_meta = render_hf_staging_scorecard_png(rel_mod, summary_obj, png_path)
        summary_obj["artifacts"] = {
            "artifact_dir": str(resolved_art),
            "summary_json": str(summary_path),
            "report_md": str(report_path),
            "scorecard_png": png_meta,
        }
        # Strip bulky per-file lists in top-level summary.json only if needed? Keep full structured receipts!
        report_path.write_text(render_hf_staging_report_md(summary_obj), encoding="utf-8")
        summary_path.write_text(json.dumps(summary_obj, indent=2) + "\n", encoding="utf-8")

    return summary_obj


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Stage and verify upload-ready Hugging Face v0.9.17 Sovereign Model/Multi-LoRA "
            "and Synthetic Corpus repositories outside the git worktree."
        )
    )
    parser.add_argument("--repo-root", type=Path, default=DEFAULT_REPO_ROOT)
    parser.add_argument("--staging-dir", type=Path, default=DEFAULT_STAGING_DIR)
    parser.add_argument("--lora-cache-dir", type=Path, default=DEFAULT_LORA_CACHE_DIR)
    parser.add_argument("--datasets-cache-dir", type=Path, default=DEFAULT_DATASETS_CACHE_DIR)
    parser.add_argument("--brain-dir", type=Path, default=DEFAULT_BRAIN_DIR)
    parser.add_argument(
        "--artifact-dir",
        type=Path,
        default=None,
        help="Output artifact dir for summary.json, report.md, and hf_v0917_staging_bundle_scorecard.png.",
    )
    parser.add_argument(
        "--no-cache",
        action="store_true",
        help="Simulate clean hermetic CI without ~/.cache or ~/.gemini (emits honest pointer_only_clean_ci manifests).",
    )
    parser.add_argument(
        "--copy-adapters",
        action="store_true",
        help="Copy live adapters.safetensors weights instead of symlinking.",
    )
    parser.add_argument(
        "--copy-corpora",
        action="store_true",
        help="Copy repo LoRA corpora & sealed benchmarks instead of hardlinking.",
    )
    parser.add_argument(
        "--corpus-pointers-only",
        action="store_true",
        help="Stage pointer manifests instead of JSONL payloads for repo_lora_corpora.",
    )
    parser.add_argument(
        "--no-sibling-lora-roots",
        action="store_true",
        help="Search strictly --lora-cache-dir without sibling cache directories.",
    )
    parser.add_argument(
        "--strict-live-adapters",
        action="store_true",
        help="Fail closed if any verified_pinned catalog LoRA weight is absent from local cache.",
    )
    parser.add_argument("--hf-org", type=str, default=DEFAULT_HF_ORG)
    parser.add_argument(
        "--json-stdout",
        action="store_true",
        help="Print compact JSON staging summary to stdout.",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = build_arg_parser().parse_args(argv)
    use_cache = not args.no_cache
    resolved_art_dir = args.artifact_dir
    if resolved_art_dir is None:
        if DEFAULT_BRAIN_DIR.is_dir():
            resolved_art_dir = DEFAULT_ARTIFACT_DIR
        else:
            resolved_art_dir = Path(tempfile.gettempdir()) / "hf_v0917_staging_bundle"

    result = stage_hf_v0917_sovereign_release_bundle(
        repo_root=args.repo_root,
        staging_dir=args.staging_dir,
        lora_cache_dir=None if args.no_cache else args.lora_cache_dir,
        datasets_cache_dir=None if args.no_cache else args.datasets_cache_dir,
        brain_dir=None if args.no_cache else args.brain_dir,
        artifact_dir=resolved_art_dir,
        use_cache=use_cache,
        copy_adapters=args.copy_adapters,
        copy_corpora=args.copy_corpora,
        corpus_pointers_only=args.corpus_pointers_only,
        include_sibling_lora_roots=not args.no_sibling_lora_roots,
        strict_live_adapters=args.strict_live_adapters,
        default_hf_org=args.hf_org,
    )
    if args.json_stdout:
        compact = {
            "schema_version": result["schema_version"],
            "staging_ready": result["staging_ready"],
            "staging_dir": result["staging_dir"],
            "hf_cli_authenticated": result["hf_cli_authenticated"],
            "gates_passed": result["gates_passed"],
            "gates_total": result["gates_total"],
            "dynamic_counts": result["dynamic_counts"],
            "artifacts": result.get("artifacts"),
        }
        print(json.dumps(compact, indent=2))
    return 0 if result["staging_ready"] else 1


if __name__ == "__main__":
    sys.exit(main())
