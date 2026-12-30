#!/usr/bin/env python3
"""Canonical Shared Sealed & Held-Out Benchmark Leakage Registry (`<= 0.65` Jaccard).

Provides ONE non-empty, fail-closed sealed benchmark registry shared across ALL
FunctionGemma training, curation, and curriculum scripts:
  - `benchmarks/sealed_final_test_v1/independent_sealed_final_test_60.jsonl`
  - `benchmarks/multimodal_mobile_configurator_eval_v1/multimodal_configurator_eval.jsonl`
  - `scripts/bench_model_intent_honeypots.py::PROBES`
  - `scripts/windows_agent_improve/run_bounded_router_eval.py::BENCHMARK_TASKS_24` (heldout & original)
  - `scripts/benchmarks/*.jsonl` (plus mobile/boot sealed benchmark JSONLs if present)

Enforces a unified fuzzy token-Jaccard threshold (`DEFAULT_MAX_FUZZY_JACCARD = 0.65`)
matching the independent sealed-final corpus gate, and fails closed if the registry
would ever be empty.

Pure Python 3.9+ standard library only.
"""

from __future__ import annotations

from dataclasses import dataclass
import importlib.util
import json
from pathlib import Path
import re
from typing import Any, Dict, Iterable, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPTS_DIR.parent

DEFAULT_MAX_FUZZY_JACCARD = 0.65
_TOKEN_RE = re.compile(r"[a-z0-9_]+")
_USER_TURN_RE = re.compile(r"<start_of_turn>user\n(.*?)<end_of_turn>", re.DOTALL)


def normalize_text(text: str) -> str:
    return " ".join(_TOKEN_RE.findall(str(text or "").lower()))


def token_set(text: str) -> frozenset[str]:
    return frozenset(_TOKEN_RE.findall(str(text or "").lower()))


def jaccard_similarity(a: frozenset[str], b: frozenset[str]) -> float:
    if not a or not b:
        return 0.0
    inter = len(a & b)
    if inter == 0:
        return 0.0
    return inter / float(len(a | b))


def extract_candidate_user_segments(row: Mapping[str, Any]) -> List[str]:
    """Extract all user-side prompt texts from an SFT, DPO, or messages-based curriculum row."""
    out: List[str] = []
    seen: Set[str] = set()

    def _add(txt: Any) -> None:
        if isinstance(txt, str) and txt.strip():
            s = txt.strip()
            if s not in seen:
                seen.add(s)
                out.append(s)

    for k in ("user_text", "user_prompt"):
        _add(row.get(k))

    msgs = row.get("messages")
    if isinstance(msgs, list):
        for m in msgs:
            if isinstance(m, Mapping) and str(m.get("role") or "").strip().lower() == "user":
                _add(m.get("content"))

    prompt = row.get("prompt")
    if isinstance(prompt, str) and prompt.strip():
        turns = _USER_TURN_RE.findall(prompt)
        if turns:
            for t in turns:
                _add(t)
        elif not out:
            # Strip optional leading `[dev=...|...]` wire header if present
            stripped = re.sub(r"^\s*\[[^\]]+\]\s*", "", prompt.strip())
            _add(stripped)
    return out


def _load_module(mod_name: str, path: Path, *, required: bool = True) -> Optional[Any]:
    if not path.is_file():
        if required:
            raise FileNotFoundError(f"Required canonical sealed-leakage source module missing: {path}")
        return None
    spec = importlib.util.spec_from_file_location(mod_name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Failed to construct module spec for sealed-leakage source: {path}")
    mod = importlib.util.module_from_spec(spec)
    try:
        spec.loader.exec_module(mod)
    except Exception as exc:
        raise RuntimeError(f"Failed to import required sealed-leakage source {path}: {exc}") from exc
    return mod


def discover_canonical_sealed_benchmark_paths(
    repo_root: Path = REPO_ROOT_DEFAULT,
    extra_paths: Sequence[Path] = (),
) -> List[Path]:
    """Discover all on-disk sealed benchmark JSONL files including sealed_final_test_v1."""
    found: List[Path] = []
    seen: Set[Path] = set()

    def _push(p: Path) -> None:
        if p.is_file():
            rp = p.resolve()
            if rp not in seen:
                seen.add(rp)
                found.append(p)

    # 1. Independent sealed final test (60 probes)
    _push(repo_root / "benchmarks" / "sealed_final_test_v1" / "independent_sealed_final_test_60.jsonl")

    # 1b. Multimodal Smartphone Configurator held-out benchmark (48 cases)
    _push(
        repo_root
        / "benchmarks"
        / "multimodal_mobile_configurator_eval_v1"
        / "multimodal_configurator_eval.jsonl"
    )

    # 2. Repo sealed benchmarks under scripts/benchmarks/*.jsonl
    bench_dir = repo_root / "scripts" / "benchmarks"
    if bench_dir.is_dir():
        for jp in sorted(bench_dir.glob("*.jsonl")):
            _push(jp)

    # 3. Mobile sealed benchmarks under benchmarks/mobile/*/sealed_bench_*.jsonl
    mob_dir = repo_root / "benchmarks" / "mobile"
    if mob_dir.is_dir():
        for jp in sorted(mob_dir.rglob("sealed_bench_*.jsonl")):
            _push(jp)

    for ep in extra_paths:
        if not ep.is_file():
            raise FileNotFoundError(f"Explicitly requested sealed benchmark not found: {ep}")
        _push(ep)

    return found


def _build_posting_index(
    entries: Sequence[Tuple[str, frozenset[str]]],
) -> Dict[str, Tuple[int, ...]]:
    postings: Dict[str, List[int]] = {}
    for idx, (_src, ts) in enumerate(entries):
        if len(ts) < 4:
            continue
        for tok in ts:
            postings.setdefault(tok, []).append(idx)
    return {k: tuple(v) for k, v in postings.items()}


@dataclass(frozen=True)
class CanonicalSealedRegistry:
    repo_root: Path
    max_fuzzy_jaccard: float
    source_counts: Dict[str, int]
    exact_norms: frozenset[str]
    fuzzy_entries: Tuple[Tuple[str, frozenset[str]], ...]
    heldout_only_exact_norms: frozenset[str]
    heldout_only_fuzzy_entries: Tuple[Tuple[str, frozenset[str]], ...]
    _fuzzy_postings: Dict[str, Tuple[int, ...]] = ()  # type: ignore[assignment]
    _heldout_postings: Dict[str, Tuple[int, ...]] = ()  # type: ignore[assignment]

    @property
    def total_entries(self) -> int:
        return len(self.fuzzy_entries)

    def match_text(
        self,
        text: str,
        *,
        max_fuzzy_jaccard: Optional[float] = None,
        heldout_only: bool = False,
    ) -> Optional[Dict[str, Any]]:
        thr = self.max_fuzzy_jaccard if max_fuzzy_jaccard is None else float(max_fuzzy_jaccard)
        ns = normalize_text(text)
        if not ns:
            return None
        exact_pool = self.heldout_only_exact_norms if heldout_only else self.exact_norms
        fuzzy_pool = self.heldout_only_fuzzy_entries if heldout_only else self.fuzzy_entries
        if ns in exact_pool:
            src_hit = next((s for s, ts in fuzzy_pool if ts == token_set(text)), "canonical_sealed_registry")
            return {"kind": "exact", "source": src_hit, "jaccard": 1.0}
        ts = token_set(text)
        t_len = len(ts)
        if t_len < 4:
            return None
        postings = self._heldout_postings if heldout_only else self._fuzzy_postings
        if postings:
            # Exact candidate filtering: Jaccard >= thr requires |A & B| >= ceil(thr * |A| / (1 + thr))
            # and even stronger: |A & B| >= thr * max(|A|, |B|) / ... Specifically, if |A & B| = k,
            # J = k / (|A| + |B| - k) >= thr  ==>  k * (1 + thr) >= thr * (|A| + |B|)
            # Since |B| >= k and |A| >= 4, we always need k >= ceil(thr * |A| / (1 + 0))? No:
            # minimal |B| is k, giving J = k / |A| >= thr ==> k >= ceil(thr * |A|)!
            # That bound is 100% mathematically exact!
            min_overlap = max(1, int(t_len * thr - 1e-9))
            counts: Dict[int, int] = {}
            for tok in ts:
                plist = postings.get(tok)
                if plist:
                    for idx in plist:
                        counts[idx] = counts.get(idx, 0) + 1
            for idx, inter in counts.items():
                if inter < min_overlap:
                    continue
                src, ref_ts = fuzzy_pool[idx]
                union = t_len + len(ref_ts) - inter
                if union > 0:
                    jac = inter / float(union)
                    if jac >= thr:
                        return {"kind": "fuzzy", "source": src, "jaccard": round(jac, 4)}
            return None
        for src, ref_ts in fuzzy_pool:
            r_len = len(ref_ts)
            if r_len < 4:
                continue
            lo = t_len if t_len < r_len else r_len
            hi = r_len if t_len < r_len else t_len
            if (lo / float(hi)) < thr:
                continue
            jac = jaccard_similarity(ts, ref_ts)
            if jac >= thr:
                return {"kind": "fuzzy", "source": src, "jaccard": round(jac, 4)}
        return None


_REGISTRY_CACHE: Dict[Tuple[str, float], CanonicalSealedRegistry] = {}


def load_canonical_sealed_registry(
    repo_root: Path = REPO_ROOT_DEFAULT,
    *,
    max_fuzzy_jaccard: float = DEFAULT_MAX_FUZZY_JACCARD,
    extra_paths: Sequence[Path] = (),
    include_bounded_router_original: bool = True,
) -> CanonicalSealedRegistry:
    """Load the unified, fail-closed sealed + held-out benchmark leakage registry."""
    if not (0.0 < float(max_fuzzy_jaccard) <= 1.0):
        raise ValueError(f"max_fuzzy_jaccard must be in (0, 1], got {max_fuzzy_jaccard}")
    cache_key = (str(repo_root.resolve()), round(float(max_fuzzy_jaccard), 4))
    if not extra_paths and include_bounded_router_original and cache_key in _REGISTRY_CACHE:
        return _REGISTRY_CACHE[cache_key]

    exact_norms: Set[str] = set()
    fuzzy_entries: List[Tuple[str, frozenset[str]]] = []
    heldout_exact: Set[str] = set()
    heldout_fuzzy: List[Tuple[str, frozenset[str]]] = []
    source_counts: Dict[str, int] = {}

    def _add(group: str, item_id: str, txt: str, *, is_heldout: bool = True) -> None:
        ns = normalize_text(txt)
        ts = token_set(txt)
        if not ns or len(ts) < 3:
            return
        src = f"{group}:{item_id}"
        exact_norms.add(ns)
        fuzzy_entries.append((src, ts))
        if is_heldout:
            heldout_exact.add(ns)
            heldout_fuzzy.append((src, ts))
        source_counts[group] = source_counts.get(group, 0) + 1

    # 1. On-disk JSONL benchmarks (including independent_sealed_final_test_60.jsonl & scripts/benchmarks/*.jsonl)
    # P2-1: Fail closed on malformed JSONL lines or non-dict rows (never silently skip!).
    canonical_paths = discover_canonical_sealed_benchmark_paths(repo_root, extra_paths=())
    canonical_resolved = {p.resolve() for p in canonical_paths}
    canonical_names = {p.name for p in canonical_paths}
    all_paths = discover_canonical_sealed_benchmark_paths(repo_root, extra_paths=extra_paths)
    for jp in all_paths:
        is_canonical = jp.resolve() in canonical_resolved
        group_name = jp.name if (is_canonical or jp.name not in canonical_names) else f"extra:{jp.name}"
        for i, ln in enumerate(jp.read_text(encoding="utf-8").splitlines(), 1):
            if not ln.strip():
                continue
            try:
                obj = json.loads(ln)
            except json.JSONDecodeError as exc:
                raise ValueError(f"Malformed JSON in sealed benchmark {jp}:{i}: {exc}") from exc
            if not isinstance(obj, dict):
                raise ValueError(
                    f"Malformed non-object row in sealed benchmark {jp}:{i}: expected dict, got {type(obj).__name__}"
                )
            item_id = str(obj.get("id") or i)
            for seg in extract_candidate_user_segments(obj):
                _add(group_name, item_id, seg, is_heldout=True)

    # 2. Honeypot v4 probes (fail closed if missing or unimportable)
    hp_mod = _load_module("_slr_honeypots", repo_root / "scripts" / "bench_model_intent_honeypots.py", required=True)
    hp_probes = getattr(hp_mod, "PROBES", None)
    if not isinstance(hp_probes, (list, tuple)) or not hp_probes:
        raise RuntimeError("Canonical honeypot v4 PROBES list is missing or empty")
    for p in hp_probes:
        if not isinstance(p, Mapping):
            raise ValueError(f"Malformed honeypot v4 probe entry: expected mapping, got {type(p).__name__}")
        _add("honeypot_v4", str(p.get("id") or "probe"), str(p.get("user") or ""), is_heldout=True)

    # 3. Bounded-router 24-task eval suite (held-out ALWAYS indexed; fail closed if missing or unimportable)
    bre_path = repo_root / "scripts" / "windows_agent_improve" / "run_bounded_router_eval.py"
    bre_mod = _load_module("_slr_bounded_router_eval", bre_path, required=True)
    bre_tasks = getattr(bre_mod, "BENCHMARK_TASKS_24", None)
    if not isinstance(bre_tasks, (list, tuple)) or not bre_tasks:
        raise RuntimeError("Canonical bounded-router BENCHMARK_TASKS_24 is missing or empty")
    for task in bre_tasks:
        sp = str(getattr(task, "split", "heldout"))
        is_ho = sp != "original"
        if is_ho or include_bounded_router_original:
            _add(
                f"bounded_router_{sp}",
                str(getattr(task, "task_id", "task")),
                str(getattr(task, "user_prompt", "")),
                is_heldout=is_ho,
            )

    required_exact_counts: Dict[str, int] = {
        "independent_sealed_final_test_60.jsonl": 60,
        "multimodal_configurator_eval.jsonl": 48,
        "honeypot_v4": 20,
        "bounded_router_heldout": 12,
    }
    if include_bounded_router_original:
        required_exact_counts["bounded_router_original"] = 12

    mismatched_required_sources: Dict[str, Dict[str, int]] = {}
    for req_name, exp_cnt in required_exact_counts.items():
        obs_cnt = int(source_counts.get(req_name, 0))
        if obs_cnt != exp_cnt:
            mismatched_required_sources[req_name] = {"observed": obs_cnt, "expected": exp_cnt}

    if mismatched_required_sources or not fuzzy_entries:
        raise RuntimeError(
            f"Canonical sealed leakage registry incomplete or count-mismatched under {repo_root} "
            f"(mismatched_required={mismatched_required_sources}, total_entries={len(fuzzy_entries)}); "
            "refusing fail-open audit."
        )

    reg = CanonicalSealedRegistry(
        repo_root=repo_root.resolve(),
        max_fuzzy_jaccard=float(max_fuzzy_jaccard),
        source_counts=dict(sorted(source_counts.items())),
        exact_norms=frozenset(exact_norms),
        fuzzy_entries=tuple(fuzzy_entries),
        heldout_only_exact_norms=frozenset(heldout_exact),
        heldout_only_fuzzy_entries=tuple(heldout_fuzzy),
        _fuzzy_postings=_build_posting_index(fuzzy_entries),
        _heldout_postings=_build_posting_index(heldout_fuzzy),
    )
    if not extra_paths and include_bounded_router_original:
        _REGISTRY_CACHE[cache_key] = reg
    return reg


def audit_rows_against_sealed_registry(
    rows: Iterable[Mapping[str, Any]],
    *,
    repo_root: Path = REPO_ROOT_DEFAULT,
    max_fuzzy_jaccard: float = DEFAULT_MAX_FUZZY_JACCARD,
    registry: Optional[CanonicalSealedRegistry] = None,
    heldout_only: bool = False,
    max_samples: int = 10,
) -> Dict[str, Any]:
    """Audit an iterable of SFT/DPO/curriculum rows against the shared sealed registry."""
    reg = (
        registry
        if registry is not None
        else load_canonical_sealed_registry(repo_root, max_fuzzy_jaccard=max_fuzzy_jaccard)
    )
    exact_leaks = 0
    fuzzy_leaks = 0
    rows_checked = 0
    unextractable_rows = 0
    unextractable_samples: List[str] = []
    samples: List[Dict[str, Any]] = []

    for idx, row in enumerate(rows):
        if not isinstance(row, Mapping):
            raise ValueError(
                f"Malformed non-mapping row at index {idx} in sealed leakage audit: got {type(row).__name__}"
            )
        rows_checked += 1
        row_id = str(row.get("id") or row.get("stage") or f"row_{idx}")
        segs = [s for s in extract_candidate_user_segments(row) if normalize_text(s)]
        if not segs:
            unextractable_rows += 1
            if len(unextractable_samples) < max_samples:
                unextractable_samples.append(row_id)
            continue
        for seg in segs:
            hit = reg.match_text(seg, max_fuzzy_jaccard=max_fuzzy_jaccard, heldout_only=heldout_only)
            if hit is not None:
                if hit["kind"] == "exact":
                    exact_leaks += 1
                else:
                    fuzzy_leaks += 1
                if len(samples) < max_samples:
                    samples.append(
                        {
                            "row_id": row_id,
                            "kind": hit["kind"],
                            "source": hit["source"],
                            "jaccard": hit["jaccard"],
                            "text_preview": seg[:120],
                        }
                    )
                break

    if rows_checked == 0:
        return {
            "ok": False,
            "error": "empty_input_zero_rows_checked",
            "rows_checked": 0,
            "unextractable_user_text_rows": 0,
            "unextractable_row_samples": [],
            "registry_entries": reg.total_entries,
            "registry_sources": reg.source_counts,
            "max_fuzzy_jaccard": float(max_fuzzy_jaccard),
            "exact_leaks": 0,
            "fuzzy_leaks": 0,
            "leak_samples": [],
        }
    return {
        "ok": exact_leaks == 0 and fuzzy_leaks == 0 and unextractable_rows == 0 and reg.total_entries > 0,
        "rows_checked": rows_checked,
        "unextractable_user_text_rows": unextractable_rows,
        "unextractable_row_samples": unextractable_samples,
        "registry_entries": reg.total_entries,
        "registry_sources": reg.source_counts,
        "max_fuzzy_jaccard": float(max_fuzzy_jaccard),
        "exact_leaks": exact_leaks,
        "fuzzy_leaks": fuzzy_leaks,
        "leak_samples": samples,
    }
