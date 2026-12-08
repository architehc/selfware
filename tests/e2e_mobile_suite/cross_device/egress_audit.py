"""Zero-egress audit, encrypted SWMV vault canary inspection, Cargo hygiene, and secret scanner."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Tuple

from .ffi_client import CrossDeviceFfiClient
from .oracles import scan_vault_for_canaries, verify_swmv_header
from .schemas import validate_privacy_ledger_response

FORBIDDEN_CARGO_CRATES: Tuple[str, ...] = (
    "reqwest",
    "hyper",
    "ureq",
    "surf",
    "isahc",
    "awc",
    "git2",
    "libgit2-sys",
    "openssl",
    "axum",
    "sysinfo",
)

# Strict safe environment-lookup RHS pattern: only empty/None env lookups (with optional .strip() / empty `or ""`)
# are exempted; any hardcoded fallback, `or "secret"`, conditional fallback, or path-like token is flagged.
_SAFE_ENV_EXPR = (
    r"""(?:"""
    r"""(?:(?:os\.)?(?:environ\.get|getenv)|env\.get)\(\s*["'][A-Za-z0-9_]+["']\s*(?:,\s*(?:default\s*=\s*)?(?:""|''|None)\s*)?\)"""
    r"""|(?:(?:os\.)?environ|env)\[\s*["'][A-Za-z0-9_]+["']\s*\]"""
    r""")"""
    r"""(?:[ \t]*\.[ \t]*strip\([ \t]*\))?"""
)
_SAFE_OR_CHAIN = rf"""{_SAFE_ENV_EXPR}(?:(?:\s|\\\r?\n)+or(?:\s|\\\r?\n)+(?:{_SAFE_ENV_EXPR}|""|''))*"""
_SAFE_END_QUOTE = r"""(?:["'][ \t]*(?=[,;}\])\s#]|\Z))?"""
_SAFE_ENV_UNPAREN = (
    rf"""(?:{_SAFE_ENV_EXPR}(?:(?:[ \t]|\\\r?\n)+or(?:[ \t]|\\\r?\n)+(?:{_SAFE_ENV_EXPR}|""|''))*(?:[ \t]*\))*(?:[ \t]*\.[ \t]*strip\([ \t]*\))?[ \t]*{_SAFE_END_QUOTE}(?:[,;}}\]#]|\r?\n|\Z))"""
)
_SAFE_ENV_PAREN = (
    rf"""(?:{_SAFE_OR_CHAIN}(?:\s*\))+(?:[ \t]*\.[ \t]*strip\([ \t]*\))?[ \t]*{_SAFE_END_QUOTE}(?:[,;}}\]#]|\r?\n|\Z))"""
)

# Type-annotated assignments (`bs_key: str = ...`) must be matched while bare parameter/field
# annotations (`def f(bs_user: str, bs_key: str):`) without `=` must NOT be flagged.
_TYPE_ATOM = r"[A-Za-z_][A-Za-z0-9_.]*(?:\[[^\]\r\n=]+\])?"
_TYPE_ANNOT = rf"{_TYPE_ATOM}(?:[ \t]*\|[ \t]*{_TYPE_ATOM})*"
_ASSIGN_OP = (
    rf"(?:"
    rf"[ \t]*:[ \t]*{_TYPE_ANNOT}[ \t]*=(?!=)"
    rf"|[ \t]*(?::=|=(?!=)|:(?![ \t]*(?:str|int|bool|bytes|float|object|Any|None|Optional|Union|Sequence|Mapping|List|Dict|Tuple|Final|Literal|Annotated)\b(?:[ \t]*\[[^\]\r\n]*\])?(?:[ \t]*\|[ \t]*{_TYPE_ATOM})*[ \t]*(?:[,)\r\n]|\Z)))"
    rf")"
)
_CONT_UNPAREN = r"(?:[ \t]|\\\r?\n)*"
_CONT_PAREN = r"(?:[ \t]|\\\r?\n)*(?:\(\s*)+"
_CONT_ANY = r"(?:[ \t]|\\\r?\n)*(?:\((?:\s|\\\r?\n)*)*"
_Q_EMPTY = r"""[furb]{0,2}(?:""|'')"""
_Q_NONEMPTY = r"""[furb]{0,2}(?:"[^"\r\n]+"|'[^'\r\n]+')"""
_Q_ANY = r"""[furb]{0,2}(?:"[^"\r\n]*"|'[^'\r\n]*')"""
_RHS_QUOTED_OR_CONCAT = (
    r"""[furb]{0,2}(?:["']{3})(?!\s*(?:["']{3}))[^"']{4,}"""
    r"""|[furb]{0,2}["'](?!\s*["'])[^"'\r\n]{4,}"""
    rf"""|{_Q_NONEMPTY}(?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?{_Q_NONEMPTY}(?:\s*(?:\+\s*)?{_Q_ANY})*"""
    rf"""|(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))+{_Q_NONEMPTY}(?:\s*(?:\+\s*)?{_Q_ANY})*"""
    r"""|[furb]{0,2}["'][^"'\r\n]{1,}["'][ \t]*\*[ \t]*[0-9]+"""
    r"""|["'][^"'\r\n]{0,3}["']\.join\("""
)
_RHS_CALL_OR_BARE = (
    r"""(?:[A-Za-z_][A-Za-z0-9_.]*\((?:\s*[furb]{0,2}["'](?!\s*["'])[^"'\r\n]{1,}["']|\s*[0-9A-Za-z+/=._\-]{4,}\s*\))|[A-Za-z0-9_.\-/+=]{4,})"""
)
_RHS_UNPAREN = rf"(?:{_RHS_QUOTED_OR_CONCAT}|(?!(?:{_SAFE_ENV_UNPAREN})){_RHS_CALL_OR_BARE})"
_RHS_PAREN = rf"(?:{_RHS_QUOTED_OR_CONCAT}|(?!(?:{_SAFE_ENV_PAREN})){_RHS_CALL_OR_BARE})"
_SECRET_KEY_NAMES = (
    r"(?:BS_USER|BS_KEY|BS_USERNAME|BS_ACCESS_KEY|"
    r"BROWSERSTACK_USERNAME|BROWSERSTACK_ACCESS_KEY|HF_TOKEN|HUGGINGFACE_TOKEN)"
)
_QJOIN = rf"""(?:["'](?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?[furb]{{0,2}}["'])?"""
_BASIC_SPLIT = rf"B{_QJOIN}a{_QJOIN}s{_QJOIN}i{_QJOIN}c"
_BEARER_SPLIT = rf"B{_QJOIN}e{_QJOIN}a{_QJOIN}r{_QJOIN}e{_QJOIN}r"
_AUTH_SCHEME_SEP = rf"""(?:[ \t]|["'](?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?[furb]{{0,2}}["'])+"""
_AUTH_TOKEN = rf"""(?:[A-Za-z0-9+/=._\-]{{8,}}|(?:[A-Za-z0-9+/=._\-]{{2,}}["'](?:\s*(?:\+\s*)?{_Q_EMPTY})*\s*(?:\+\s*)?[furb]{{0,2}}["'])+[A-Za-z0-9+/=._\-]{{2,}})"""

# Secret-leak patterns built cleanly to avoid literal false positives in test source files.
_SECRET_ASSIGN_RE = re.compile(
    rf"""(?:\b{_SECRET_KEY_NAMES}["']?\]?{_ASSIGN_OP}(?:{_CONT_PAREN}{_RHS_PAREN}|{_CONT_UNPAREN}{_RHS_UNPAREN})|"""
    rf"""["']{_SECRET_KEY_NAMES}["']\s*:\s*(?:{_RHS_QUOTED_OR_CONCAT})|"""
    rf"""\bAuthori[z]ation["']?\]?{_ASSIGN_OP}{_CONT_ANY}(?:(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))*[furb]{{0,2}}["'](?:{_BASIC_SPLIT}|{_BEARER_SPLIT}){_AUTH_SCHEME_SEP}{_AUTH_TOKEN}|(?:Basic|Bearer)[ \t]+[A-Za-z0-9+/=._\-]{{8,}})|"""
    rf"""["']Authori[z]ation["']\s*:\s*(?:{_Q_EMPTY}(?:\s*\+\s*|\s+))*[furb]{{0,2}}["'](?:{_BASIC_SPLIT}|{_BEARER_SPLIT}){_AUTH_SCHEME_SEP}{_AUTH_TOKEN}|"""
    r"""https?://[^:\s/@]+:[^:\s/@]+@[^/\s]*browserstack\.com|"""
    r"""\bhf_[A-Za-z0-9]{16,})""",
    re.I | re.M,
)


def audit_rust_privacy_ledger(client: CrossDeviceFfiClient, handle: int) -> Dict[str, Any]:
    payload = client.privacy_ledger(handle)
    validate_privacy_ledger_response(payload)
    if payload.get("airgapped") is not True:
        raise AssertionError(f"Expected airgapped=True, got {payload}")
    if payload["ledger"]["cloud_bytes_sent"] != 0:
        raise AssertionError(f"Non-zero cloud egress: {payload['ledger']}")
    return payload


def audit_vault_directory(
    vault_dir: Path,
    canaries: Iterable[str],
    *,
    expect_empty: bool = False,
) -> None:
    findings = scan_vault_for_canaries(vault_dir, canaries, forbid_plaintext_exts=True)
    if findings:
        raise AssertionError("Vault plaintext/canary findings:\n" + "\n".join(findings))
    enc_files = sorted(vault_dir.rglob("*.enc")) if vault_dir.exists() else []
    if expect_empty and enc_files:
        raise AssertionError(f"Expected 0 encrypted vault files, found: {[str(p) for p in enc_files]}")
    for enc in enc_files:
        ok, detail = verify_swmv_header(enc)
        if not ok:
            raise AssertionError(f"Invalid SWMV blob: {detail}")


def audit_cargo_toml_hygiene(cargo_toml: Path) -> List[str]:
    """Verify crates/selfware-mobile/Cargo.toml contains zero HTTP/git2/heavy server crates."""
    text = cargo_toml.read_text(encoding="utf-8")
    violations: List[str] = []
    for line in text.splitlines():
        stripped = line.split("#", 1)[0].strip()
        if not stripped or stripped.startswith("["):
            continue
        for crate in FORBIDDEN_CARGO_CRATES:
            if re.match(rf"^{re.escape(crate)}\s*=", stripped):
                violations.append(f"Forbidden dependency {crate!r} in {cargo_toml}")
    return violations


def scan_text_for_secrets(text: str, source_label: str = "<text>") -> List[str]:
    findings: List[str] = []
    seen_lines: set[int] = set()
    for match in _SECRET_ASSIGN_RE.finditer(text):
        line_no = text.count("\n", 0, match.start()) + 1
        if line_no not in seen_lines:
            seen_lines.add(line_no)
            findings.append(f"Potential secret leak at {source_label}:{line_no}")
    return findings


def scan_directory_for_secrets(root: Path, extensions: Tuple[str, ...] = (".py", ".json", ".md", ".sh", ".yml", ".yaml")) -> List[str]:
    findings: List[str] = []
    if not root.exists():
        return findings
    for p in sorted(root.rglob("*")):
        if not p.is_file() or p.suffix.lower() not in extensions:
            continue
        if p.stat().st_size > 2 * 1024 * 1024:
            continue
        try:
            content = p.read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        findings.extend(scan_text_for_secrets(content, str(p)))
    return findings


def _strip_kotlin_comments(source: str) -> str:
    """Lex Kotlin source and strip // and nested /* ... */ comments.

    Preserves string literals ("..." and \"\"\"...\"\"\"), nested ${...}
    template expressions (including strings/comments inside templates),
    character literals ('...'), and backtick-quoted identifiers (`...`).
    """
    out: List[str] = []
    n = len(source)
    i = 0
    stack: List[Tuple[str, int]] = []

    while i < n:
        mode = stack[-1][0] if stack else "CODE"

        if mode == "STRING":
            ch = source[i]
            if ch == "\\":
                if i + 1 < n:
                    out.append(source[i : i + 2])
                    i += 2
                else:
                    out.append(ch)
                    i += 1
            elif source.startswith("${", i):
                out.append("${")
                i += 2
                stack.append(("EXPR", 1))
            elif ch == '"':
                out.append('"')
                i += 1
                stack.pop()
            else:
                out.append(ch)
                i += 1
            continue

        if mode == "RAW_STRING":
            if source.startswith('"""', i):
                while i < n and source[i] == '"':
                    out.append('"')
                    i += 1
                stack.pop()
            elif source.startswith("${", i):
                out.append("${")
                i += 2
                stack.append(("EXPR", 1))
            else:
                out.append(source[i])
                i += 1
            continue

        if source.startswith("//", i):
            out.append(" ")
            i += 2
            while i < n and source[i] != "\n":
                i += 1
            continue

        if source.startswith("/*", i):
            out.append(" ")
            i += 2
            depth = 1
            while i < n and depth > 0:
                if source.startswith("/*", i):
                    depth += 1
                    i += 2
                elif source.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    if source[i] == "\n":
                        out.append("\n")
                    i += 1
            continue

        ch = source[i]

        if ch == "`":
            out.append("`")
            i += 1
            while i < n:
                c = source[i]
                out.append(c)
                i += 1
                if c == "`" or c == "\n":
                    break
            continue

        if source.startswith('"""', i):
            out.append('"""')
            i += 3
            stack.append(("RAW_STRING", 0))
            continue

        if ch == '"':
            out.append('"')
            i += 1
            stack.append(("STRING", 0))
            continue

        if ch == "'":
            out.append("'")
            i += 1
            while i < n:
                c = source[i]
                if c == "\\" and i + 1 < n:
                    out.append(source[i : i + 2])
                    i += 2
                else:
                    out.append(c)
                    i += 1
                    if c == "'" or c == "\n":
                        break
            continue

        if mode == "EXPR":
            if ch == "{":
                stack[-1] = ("EXPR", stack[-1][1] + 1)
            elif ch == "}":
                new_depth = stack[-1][1] - 1
                if new_depth <= 0:
                    stack.pop()
                else:
                    stack[-1] = ("EXPR", new_depth)

        out.append(ch)
        i += 1

    return "".join(out)


def audit_android_compose_isolation(android_test_dir: Path) -> Tuple[bool, List[str]]:
    """Verify non-Compose instrumented test files do NOT import Compose or Espresso UI rules."""
    from .live_targets import COMPOSE_ANDROID_CLASSES

    compose_filenames = {f"{cls.rsplit('.', 1)[-1]}.kt" for cls in COMPOSE_ANDROID_CLASSES}
    forbidden_tokens = (
        "androidx.compose.ui.test",
        "createAndroidComposeRule",
        "createComposeRule",
        "createEmptyComposeRule",
        "androidx.test.espresso",
    )
    violations: List[str] = []
    if not android_test_dir.is_dir():
        return True, violations
    for fpath in sorted(android_test_dir.rglob("*.kt")):
        if fpath.name in compose_filenames:
            continue
        stripped = _strip_kotlin_comments(fpath.read_text(encoding="utf-8"))
        unbackticked = re.sub(r"`([A-Za-z_][A-Za-z0-9_]*)`", r"\1", stripped)
        dot_normalized = re.sub(r"\s*\.\s*", ".", unbackticked)
        for tok in forbidden_tokens:
            if tok in stripped or tok in dot_normalized:
                rel_name = str(fpath.relative_to(android_test_dir))
                violations.append(f"{rel_name} contains forbidden Compose/Espresso test token {tok!r} (breaks API 37 isolation)")
    return (len(violations) == 0), violations
