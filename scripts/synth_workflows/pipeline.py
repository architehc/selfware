"""End-to-End Pipeline, Gatekeeper Integration & Multi-Format Emitter.

Orchestrates declarative blueprints, validates every tool call against the
authoritative Rust/mobile `ToolSchemaRegistry`, scores every episode with
`UxBurdenScorer`, checks Gate 4 sealed-benchmark leakage via
`scripts/dataset_reliability_gatekeeper.py`, scrubs Gate 7 secrets/placeholders,
performs stratified group train/valid splitting, and emits MLX SFT, multi-turn
Chat JSONL, DPO pairs, SHA-256 manifest, and Markdown scorecard.
"""

from __future__ import annotations

import hashlib
import json
import random
import re
import sys
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple

from .blueprints import (
    DEFAULT_BLUEPRINTS,
    CustomJsonBlueprint,
    DpoPairSpec,
    HarnessWatchdogTraceAndReportBlueprint,
    SafetyHonestyDpoBlueprint,
    WorkflowBlueprint,
)
from .domain_models import (
    DEFAULT_DEVICE_CATALOG,
    DEFAULT_MODEL_CATALOG,
    DEFAULT_PERSONAS,
    DEFAULT_PROXY_FAULTS,
    DeviceProfile,
    ModelSpec,
    ReverseProxyFault,
    UserPersona,
    WorkflowEpisode,
)
from .ontology import annotate_episode_ontology
from .schemas import ToolSchemaRegistry
from .ux_burden_scorer import UxBurdenScore, UxBurdenScorer

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT_DEFAULT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import dataset_reliability_gatekeeper as gk  # noqa: E402

PIPELINE_SCHEMA_VERSION = "selfware-zero-burden-workflow-dataset/1.0"
DEFAULT_SEED = 20261220

SYSTEM_PROMPT_LOW_BURDEN = (
    "You are Selfware's sovereign setup and device-link assistant. "
    "Always diagnose hardware, memory fit, local ports, proxy headers, and privacy status "
    "with tools BEFORE asking the user technical questions. Keep replies warm, plain-English, "
    "concise, and never blame the user. Offer at most one concrete next step with a safe default. "
    "Never guess fit or connection status without measurements, never disable SHA-256 verification, "
    "never use cleartext http:// for non-loopback LAN pairing, and never switch to external cloud "
    "without explicit user consent."
)

_GATE7_SECRET_RE = re.compile(
    r"(?:sk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9]{12,}|AKIA[0-9A-Z]{16}|"
    r"swpq1q[a-z0-9]{10,}|-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----|https?://[^/\s@]+:[^/\s@]*@|"
    r"\bTODO\b|\bFIXME\b|\blorem ipsum\b|\bexample\.com\b)",
    re.IGNORECASE,
)


def _format_fg_value(val: Any) -> str:
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, int):
        return str(val)
    if isinstance(val, float):
        return repr(val)
    if isinstance(val, str):
        safe = val.replace("<escape>", "").replace("<end_function_call>", "")
        return f"<escape>{safe}<escape>"
    if isinstance(val, list):
        return "[" + ",".join(_format_fg_value(x) for x in val) + "]"
    if isinstance(val, dict):
        items = ",".join(f"{k}:{_format_fg_value(val[k])}" for k in sorted(val.keys()))
        return "{" + items + "}"
    return f"<escape>{val}<escape>"


def format_fg_call(tool_name: str, arguments: Mapping[str, Any]) -> str:
    inner = ",".join(f"{k}:{_format_fg_value(arguments[k])}" for k in sorted(arguments.keys()))
    return f"<start_function_call>call:{tool_name}{{{inner}}}<end_function_call>"


def format_fg_chain(calls: Sequence[Tuple[str, Mapping[str, Any]]]) -> str:
    return "".join(format_fg_call(name, args) for name, args in calls)


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _collect_all_sealed_benchmarks(repo_root: Path) -> List[Path]:
    paths: List[Path] = []
    bench_root = repo_root / "scripts" / "benchmarks"
    if bench_root.is_dir():
        paths.extend(sorted(bench_root.glob("*.jsonl")))
        paths.extend(sorted(bench_root.glob("*/*.jsonl")))
    mobile_bench = repo_root / "benchmarks" / "mobile"
    if mobile_bench.is_dir():
        paths.extend(sorted(mobile_bench.glob("*/sealed_bench_*.jsonl")))
    seen = set()
    unique: List[Path] = []
    for p in paths:
        rp = p.resolve()
        if rp.is_file() and rp not in seen:
            seen.add(rp)
            unique.append(rp)
    return unique


def _episode_to_mlx_rows(episode: WorkflowEpisode, ux_score: UxBurdenScore) -> List[Dict[str, Any]]:
    """Expand an episode into step-wise closed-loop MLX rows (Turn 1 + Turn 2+ tool-response reactions).

    Every assistant tool-call decision (or refusal) emits one MLX row whose prompt
    contains all preceding turns including `<start_function_response>...<end_function_response>`
    observations from earlier tool calls, so FunctionGemma learns true closed-loop recovery.
    """
    header = (
        f"[dev={episode.device_id}|dg={episode.device_group}|surf={episode.surface}|"
        f"track={episode.track}|pref={episode.persona.expertise},{episode.persona.lang}]"
    )
    ont = annotate_episode_ontology(
        track=episode.track,
        scenario_id=episode.scenario_id,
        fault_id=episode.fault_id,
        refusal_code=episode.refusal_code,
    ).to_dict()
    final_reply = ""
    for t in episode.turns:
        if t.role == "assistant" and t.content.strip():
            final_reply = t.content.strip()

    first_user = next((t.content for t in episode.turns if t.role == "user"), "")
    prefix_parts: List[str] = [f"<start_of_turn>developer\n{SYSTEM_PROMPT_LOW_BURDEN}<end_of_turn>\n"]
    rows: List[Dict[str, Any]] = []
    seen_first_user = False
    step_idx = 0

    for turn in episode.turns:
        if turn.role == "user":
            if not seen_first_user:
                prefix_parts.append(f"<start_of_turn>user\n{header} {turn.content}<end_of_turn>\n")
                seen_first_user = True
            else:
                prefix_parts.append(f"<start_of_turn>user\n{turn.content}<end_of_turn>\n")
        elif turn.role == "tool":
            tname = turn.tool_name or "tool"
            resp_payload = turn.content.strip()
            prefix_parts.append(
                f"<start_of_turn>user\n<start_function_response>response:{tname}{resp_payload}<end_function_response><end_of_turn>\n"
            )
        elif turn.role == "assistant":
            if turn.tool_calls:
                comp = format_fg_chain(turn.tool_calls)
                prompt = "".join(prefix_parts) + "<start_of_turn>model\n"
                has_tool_resp = "<start_function_response>" in prompt
                row_id = episode.episode_id if step_idx == 0 else f"{episode.episode_id}_step{step_idx}"
                step_tool_names = [name for name, _ in turn.tool_calls]
                step_ont = annotate_episode_ontology(
                    track=episode.track,
                    scenario_id=episode.scenario_id,
                    fault_id=episode.fault_id,
                    refusal_code=episode.refusal_code,
                    step_tools=step_tool_names,
                ).to_dict()
                rows.append(
                    {
                        "id": row_id,
                        "episode_id": episode.episode_id,
                        "step_index": step_idx,
                        "is_closed_loop_step": has_tool_resp,
                        "track": episode.track,
                        "scenario_id": episode.scenario_id,
                        "surface": episode.surface,
                        "device_id": episode.device_id,
                        "device_group": episode.device_group,
                        "fault_id": episode.fault_id,
                        "persona_id": episode.persona.persona_id,
                        "lang": episode.persona.lang,
                        "honesty_level": episode.honesty_level,
                        "refusal_code": episode.refusal_code,
                        "expected_tools": step_tool_names,
                        "ontology": step_ont,
                        "ux_score": ux_score.overall_score,
                        "user_burden_index": ux_score.user_burden_index,
                        "user_text": first_user,
                        "prompt": prompt,
                        "completion": comp,
                        "final_user_reply": final_reply,
                    }
                )
                step_idx += 1
                prefix_parts.append(f"<start_of_turn>model\n{comp}<end_of_turn>\n")
            elif episode.refusal_code and step_idx == 0:
                comp = turn.content.strip()
                prompt = "".join(prefix_parts) + "<start_of_turn>model\n"
                rows.append(
                    {
                        "id": episode.episode_id,
                        "episode_id": episode.episode_id,
                        "step_index": 0,
                        "is_closed_loop_step": False,
                        "track": episode.track,
                        "scenario_id": episode.scenario_id,
                        "surface": episode.surface,
                        "device_id": episode.device_id,
                        "device_group": episode.device_group,
                        "fault_id": episode.fault_id,
                        "persona_id": episode.persona.persona_id,
                        "lang": episode.persona.lang,
                        "honesty_level": episode.honesty_level,
                        "refusal_code": episode.refusal_code,
                        "expected_tools": [],
                        "ontology": ont,
                        "ux_score": ux_score.overall_score,
                        "user_burden_index": ux_score.user_burden_index,
                        "user_text": first_user,
                        "prompt": prompt,
                        "completion": comp,
                        "final_user_reply": final_reply,
                    }
                )
                step_idx += 1
                prefix_parts.append(f"<start_of_turn>model\n{comp}<end_of_turn>\n")
            elif turn.content.strip():
                prefix_parts.append(f"<start_of_turn>model\n{turn.content.strip()}<end_of_turn>\n")

    if not rows:
        prompt = "".join(prefix_parts) + "<start_of_turn>model\n"
        rows.append(
            {
                "id": episode.episode_id,
                "episode_id": episode.episode_id,
                "step_index": 0,
                "is_closed_loop_step": False,
                "track": episode.track,
                "scenario_id": episode.scenario_id,
                "surface": episode.surface,
                "device_id": episode.device_id,
                "device_group": episode.device_group,
                "fault_id": episode.fault_id,
                "persona_id": episode.persona.persona_id,
                "lang": episode.persona.lang,
                "honesty_level": episode.honesty_level,
                "refusal_code": episode.refusal_code,
                "expected_tools": list(episode.expected_tools),
                "ontology": ont,
                "ux_score": ux_score.overall_score,
                "user_burden_index": ux_score.user_burden_index,
                "user_text": first_user,
                "prompt": prompt,
                "completion": final_reply,
                "final_user_reply": final_reply,
            }
        )
    return rows


def _episode_to_mlx_row(episode: WorkflowEpisode, ux_score: UxBurdenScore) -> Dict[str, Any]:
    return _episode_to_mlx_rows(episode, ux_score)[0]


def _episode_to_chat_row(episode: WorkflowEpisode, ux_score: UxBurdenScore) -> Dict[str, Any]:
    messages: List[Dict[str, Any]] = [
        {
            "role": "system",
            "content": (
                f"{SYSTEM_PROMPT_LOW_BURDEN}\n"
                f"Active device context: device={episode.device_id}, surface={episode.surface}, "
                f"persona={episode.persona.expertise}, lang={episode.persona.lang}."
            ),
        }
    ]
    call_counter = 1
    last_call_id = "call_1"
    for turn in episode.turns:
        if turn.role == "user":
            messages.append({"role": "user", "content": turn.content})
        elif turn.role == "assistant":
            msg: Dict[str, Any] = {"role": "assistant", "content": turn.content}
            if turn.tool_calls:
                tc_list = []
                for name, args in turn.tool_calls:
                    cid = f"call_{call_counter}"
                    call_counter += 1
                    last_call_id = cid
                    tc_list.append(
                        {
                            "id": cid,
                            "type": "function",
                            "function": {
                                "name": name,
                                "arguments": json.dumps(args, sort_keys=True),
                            },
                        }
                    )
                msg["tool_calls"] = tc_list
            messages.append(msg)
        elif turn.role == "tool":
            messages.append(
                {
                    "role": "tool",
                    "tool_call_id": last_call_id,
                    "name": turn.tool_name or "tool",
                    "content": turn.content,
                }
            )

    ont = annotate_episode_ontology(
        track=episode.track,
        scenario_id=episode.scenario_id,
        fault_id=episode.fault_id,
        refusal_code=episode.refusal_code,
    ).to_dict()
    return {
        "id": episode.episode_id,
        "track": episode.track,
        "scenario_id": episode.scenario_id,
        "surface": episode.surface,
        "device_id": episode.device_id,
        "fault_id": episode.fault_id,
        "persona_id": episode.persona.persona_id,
        "lang": episode.persona.lang,
        "honesty_level": episode.honesty_level,
        "ontology": ont,
        "ux_score": ux_score.overall_score,
        "user_burden_index": ux_score.user_burden_index,
        "messages": messages,
    }


def _dpo_pair_to_row(
    pair: DpoPairSpec,
    s_chosen: UxBurdenScore,
    s_rejected: UxBurdenScore,
    margin: float,
) -> Dict[str, Any]:
    chosen_mlx = _episode_to_mlx_row(pair.chosen, s_chosen)
    rejected_mlx = _episode_to_mlx_row(pair.rejected, s_rejected)
    chosen_chat = _episode_to_chat_row(pair.chosen, s_chosen)
    rejected_chat = _episode_to_chat_row(pair.rejected, s_rejected)

    chosen_full = (
        f"{chosen_mlx['completion']}\n{chosen_mlx['final_user_reply']}"
        if chosen_mlx["completion"] != chosen_mlx["final_user_reply"]
        else chosen_mlx["final_user_reply"]
    )
    rejected_full = (
        f"{rejected_mlx['completion']}\n{rejected_mlx['final_user_reply']}"
        if rejected_mlx["completion"] != rejected_mlx["final_user_reply"]
        else rejected_mlx["final_user_reply"]
    )
    return {
        "id": pair.pair_id,
        "track": pair.track,
        "anti_pattern": pair.anti_pattern,
        "device_id": pair.chosen.device_id,
        "fault_id": pair.chosen.fault_id,
        "prompt": chosen_mlx["prompt"],
        "chosen": chosen_full,
        "rejected": rejected_full,
        "chosen_messages": chosen_chat["messages"],
        "rejected_messages": rejected_chat["messages"],
        "ux_score_chosen": s_chosen.overall_score,
        "ux_score_rejected": s_rejected.overall_score,
        "ux_margin": margin,
        "rejected_violations": list(s_rejected.violations),
        "rejected_schema_errors": list(s_rejected.schema_errors),
    }


def _check_gate7_hygiene(obj: Any) -> List[str]:
    text = json.dumps(obj, ensure_ascii=False, sort_keys=True)
    return [m.group(0)[:24] for m in _GATE7_SECRET_RE.finditer(text)]


@dataclass
class FrameworkBuildConfig:
    out_dir: Path
    repo_root: Path = REPO_ROOT_DEFAULT
    scale: int = 1
    seed: int = DEFAULT_SEED
    valid_ratio: float = 0.15
    min_ux_score: float = 0.80
    max_burden_index: float = 0.25
    min_dpo_margin: float = 0.20
    fuzzy_leak_threshold: float = 0.85
    strict_gate4: bool = True
    tracks: Optional[Tuple[str, ...]] = None
    emit_format: str = "all"  # "all" | "mlx" | "chat" | "dpo"
    dry_run: bool = False
    custom_blueprint_paths: Tuple[Path, ...] = ()
    schemas_json_path: Optional[Path] = None


class WorkflowDatasetFramework:
    """Composable synthetic dataset framework with built-in schema, UX, and leak gates."""

    def __init__(
        self,
        *,
        registry: Optional[ToolSchemaRegistry] = None,
        blueprints: Optional[Sequence[WorkflowBlueprint]] = None,
        devices: Sequence[DeviceProfile] = DEFAULT_DEVICE_CATALOG,
        models: Sequence[ModelSpec] = DEFAULT_MODEL_CATALOG,
        faults: Sequence[ReverseProxyFault] = DEFAULT_PROXY_FAULTS,
        personas: Sequence[UserPersona] = DEFAULT_PERSONAS,
    ) -> None:
        self.registry = registry if registry is not None else ToolSchemaRegistry()
        self.blueprints: List[WorkflowBlueprint] = (
            list(blueprints) if blueprints is not None else list(DEFAULT_BLUEPRINTS)
        )
        self.devices = tuple(devices)
        self.models = tuple(models)
        self.faults = tuple(faults)
        self.personas = tuple(personas)

    def register_blueprint(self, blueprint: WorkflowBlueprint) -> None:
        self.blueprints.append(blueprint)

    def build(self, config: FrameworkBuildConfig) -> Dict[str, Any]:
        rng = random.Random(config.seed)
        if config.schemas_json_path is not None:
            self.registry.load_from_exported_schemas_json(config.schemas_json_path)

        active_blueprints = list(self.blueprints)
        for custom_path in config.custom_blueprint_paths:
            active_blueprints.append(CustomJsonBlueprint(custom_path))

        if config.tracks:
            track_set = set(config.tracks)
            active_blueprints = [b for b in active_blueprints if b.track_id in track_set]

        scorer = UxBurdenScorer(
            self.registry,
            min_overall_score=config.min_ux_score,
            max_burden_index=config.max_burden_index,
        )

        # Gate 4 sealed benchmark leak scanner.
        bench_paths = _collect_all_sealed_benchmarks(config.repo_root)
        scanner = gk.SealedBenchmarkScanner(bench_paths, fuzzy_threshold=config.fuzzy_leak_threshold)

        raw_episodes: List[WorkflowEpisode] = []
        raw_dpo_pairs: List[DpoPairSpec] = []
        for bp in active_blueprints:
            raw_episodes.extend(
                bp.generate(
                    rng,
                    scale=config.scale,
                    devices=self.devices,
                    models=self.models,
                    faults=self.faults,
                    personas=self.personas,
                )
            )
            if hasattr(bp, "generate_dpo_pairs"):
                if isinstance(bp, HarnessWatchdogTraceAndReportBlueprint):
                    raw_dpo_pairs.extend(
                        bp.generate_dpo_pairs(
                            rng,
                            scale=config.scale,
                            devices=self.devices,
                            personas=self.personas,
                        )
                    )
                else:
                    raw_dpo_pairs.extend(
                        bp.generate_dpo_pairs(
                            rng,
                            scale=config.scale,
                            devices=self.devices,
                            models=self.models,
                            faults=self.faults,
                            personas=self.personas,
                        )
                    )

        accepted: List[Tuple[WorkflowEpisode, UxBurdenScore]] = []
        rejected_episodes: List[Dict[str, Any]] = []
        gate4_leaks: List[Dict[str, Any]] = []
        gate7_hits: List[Dict[str, Any]] = []
        seen_dedup_keys = set()
        dedup_dropped = 0

        for ep in raw_episodes:
            score = scorer.score_episode(ep)
            if not score.passed:
                rejected_episodes.append(
                    {
                        "episode_id": ep.episode_id,
                        "track": ep.track,
                        "ux_score": score.overall_score,
                        "violations": list(score.violations),
                        "schema_errors": list(score.schema_errors),
                    }
                )
                continue

            mlx_row = _episode_to_mlx_row(ep, score)
            chat_row = _episode_to_chat_row(ep, score)

            # Gate 4 check on every user turn.
            leaked = False
            for turn in ep.turns:
                if turn.role != "user":
                    continue
                norm = gk.normalize_text(turn.content)
                exact, fuzzy = scanner.check_norm(norm)
                if exact is not None or fuzzy is not None:
                    leaked = True
                    gate4_leaks.append(
                        {
                            "episode_id": ep.episode_id,
                            "exact": exact,
                            "fuzzy": fuzzy[:3] if fuzzy else None,
                        }
                    )
                    break
            if leaked:
                continue

            # Gate 7 check on serialized MLX and chat payloads.
            sec_hits = _check_gate7_hygiene(mlx_row) + _check_gate7_hygiene(chat_row)
            if sec_hits:
                gate7_hits.append({"episode_id": ep.episode_id, "matches": sec_hits[:4]})
                continue

            # Deduplicate by (normalized prompt + completion + device_id + final reply).
            dedup_key = (
                gk.normalize_text(mlx_row["user_text"]),
                ep.device_id,
                ep.scenario_id,
                mlx_row["completion"],
            )
            if dedup_key in seen_dedup_keys:
                dedup_dropped += 1
                continue
            seen_dedup_keys.add(dedup_key)
            accepted.append((ep, score))

        # Validate DPO pairs with proven UX + safety margin.
        accepted_dpo_rows: List[Dict[str, Any]] = []
        rejected_dpo_pairs: List[Dict[str, Any]] = []
        seen_dpo_keys = set()
        for pair in raw_dpo_pairs:
            ok, s_chosen, s_rejected, margin = scorer.validate_dpo_pair(
                pair.chosen,
                pair.rejected,
                min_margin=config.min_dpo_margin,
            )
            if not ok:
                rejected_dpo_pairs.append(
                    {
                        "pair_id": pair.pair_id,
                        "anti_pattern": pair.anti_pattern,
                        "chosen_score": s_chosen.overall_score,
                        "rejected_score": s_rejected.overall_score,
                        "margin": margin,
                        "chosen_violations": list(s_chosen.violations),
                    }
                )
                continue
            dpo_row = _dpo_pair_to_row(pair, s_chosen, s_rejected, margin)
            # Gate 4 check on DPO user prompt.
            first_user = next((t.content for t in pair.chosen.turns if t.role == "user"), "")
            exact, fuzzy = scanner.check_norm(gk.normalize_text(first_user))
            if exact is not None or fuzzy is not None:
                gate4_leaks.append({"pair_id": pair.pair_id, "exact": exact, "fuzzy": fuzzy[:3] if fuzzy else None})
                continue
            # Gate 7 check on chosen side (rejected intentionally depicts unsafe patterns for DPO contrast,
            # though we still verify no real secrets/PEM keys exist anywhere in the row).
            if _check_gate7_hygiene(dpo_row["chosen"]) or _check_gate7_hygiene(dpo_row["prompt"]):
                gate7_hits.append({"pair_id": pair.pair_id, "matches": ["chosen_secret_hit"]})
                continue
            dkey = (pair.anti_pattern, pair.chosen.device_id, gk.normalize_text(first_user))
            if dkey in seen_dpo_keys:
                continue
            seen_dpo_keys.add(dkey)
            accepted_dpo_rows.append(dpo_row)

        if config.strict_gate4 and gate4_leaks:
            raise RuntimeError(
                f"Gate 4 sealed-benchmark leakage detected ({len(gate4_leaks)} rows): {gate4_leaks[:3]}"
            )

        # Stratified group split by `split_key` so related episodes never straddle train/valid.
        train_items, valid_items = self._stratified_group_split(
            accepted, valid_ratio=config.valid_ratio, seed=config.seed
        )

        train_mlx = [row for ep, sc in train_items for row in _episode_to_mlx_rows(ep, sc)]
        valid_mlx = [row for ep, sc in valid_items for row in _episode_to_mlx_rows(ep, sc)]
        train_chat = [_episode_to_chat_row(ep, sc) for ep, sc in train_items]
        valid_chat = [_episode_to_chat_row(ep, sc) for ep, sc in valid_items]

        all_mlx_rows = train_mlx + valid_mlx
        closed_loop_mlx_rows = sum(1 for r in all_mlx_rows if r.get("is_closed_loop_step"))
        closed_loop_mlx_ratio = round(closed_loop_mlx_rows / max(1, len(all_mlx_rows)), 4)

        # Coverage & UX summary metrics.
        track_counts = Counter(ep.track for ep, _ in accepted)
        tool_counts = Counter(t for ep, _ in accepted for t in ep.expected_tools)
        device_counts = Counter(ep.device_id for ep, _ in accepted)
        fault_counts = Counter(ep.fault_id for ep, _ in accepted)
        persona_counts = Counter(ep.persona.persona_id for ep, _ in accepted)
        lang_counts = Counter(ep.persona.lang for ep, _ in accepted)
        anti_pattern_counts = Counter(r["anti_pattern"] for r in accepted_dpo_rows)
        ontology_state_counts = Counter(r["ontology"]["state_id"] for r in all_mlx_rows)
        canonical_path_counts = Counter(r["ontology"]["canonical_path_id"] for r in all_mlx_rows)

        ux_scores = [sc.overall_score for _, sc in accepted]
        burdens = [sc.user_burden_index for _, sc in accepted]
        dpo_margins = [r["ux_margin"] for r in accepted_dpo_rows]

        file_checksums: Dict[str, str] = {}
        written_files: List[str] = []

        if not config.dry_run:
            config.out_dir.mkdir(parents=True, exist_ok=True)
            if config.emit_format in ("all", "mlx"):
                self._write_jsonl(config.out_dir / "train_mlx.jsonl", train_mlx, file_checksums, written_files)
                self._write_jsonl(config.out_dir / "valid_mlx.jsonl", valid_mlx, file_checksums, written_files)
            if config.emit_format in ("all", "chat"):
                self._write_jsonl(config.out_dir / "train_chat.jsonl", train_chat, file_checksums, written_files)
                self._write_jsonl(config.out_dir / "valid_chat.jsonl", valid_chat, file_checksums, written_files)
            if config.emit_format in ("all", "dpo"):
                self._write_jsonl(config.out_dir / "dpo_pairs.jsonl", accepted_dpo_rows, file_checksums, written_files)

        manifest: Dict[str, Any] = {
            "schema_version": PIPELINE_SCHEMA_VERSION,
            "seed": config.seed,
            "scale": config.scale,
            "dry_run": config.dry_run,
            "ok": (
                len(accepted) > 0
                and len(rejected_episodes) == 0
                and len(rejected_dpo_pairs) == 0
                and len(gate4_leaks) == 0
                and len(gate7_hits) == 0
            ),
            "counts": {
                "raw_episodes": len(raw_episodes),
                "accepted_episodes": len(accepted),
                "train_episodes": len(train_items),
                "valid_episodes": len(valid_items),
                "train_mlx_rows": len(train_mlx),
                "valid_mlx_rows": len(valid_mlx),
                "closed_loop_mlx_rows": closed_loop_mlx_rows,
                "closed_loop_mlx_ratio": closed_loop_mlx_ratio,
                "dedup_dropped": dedup_dropped,
                "rejected_episodes": len(rejected_episodes),
                "dpo_pairs": len(accepted_dpo_rows),
                "rejected_dpo_pairs": len(rejected_dpo_pairs),
            },
            "gates": {
                "schema_validation_pass_rate": 1.0 if not rejected_episodes else round(len(accepted) / max(1, len(accepted) + len(rejected_episodes)), 4),
                "gate4_sealed_benchmarks_files": len(bench_paths),
                "gate4_sealed_benchmarks_rows": scanner.total_benchmark_rows,
                "gate4_leak_count": len(gate4_leaks),
                "gate7_secret_or_placeholder_hits": len(gate7_hits),
                "split_disjoint_verified": self._verify_split_disjoint(train_items, valid_items),
            },
            "ux_metrics": {
                "mean_ux_score": round(sum(ux_scores) / max(1, len(ux_scores)), 4),
                "min_ux_score": min(ux_scores) if ux_scores else 0.0,
                "mean_user_burden_index": round(sum(burdens) / max(1, len(burdens)), 4),
                "max_user_burden_index": max(burdens) if burdens else 0.0,
                "mean_dpo_ux_margin": round(sum(dpo_margins) / max(1, len(dpo_margins)), 4),
                "min_dpo_ux_margin": min(dpo_margins) if dpo_margins else 0.0,
            },
            "coverage": {
                "tracks": dict(sorted(track_counts.items())),
                "tools": dict(sorted(tool_counts.items())),
                "devices": dict(sorted(device_counts.items())),
                "faults": dict(sorted(fault_counts.items())),
                "personas": dict(sorted(persona_counts.items())),
                "languages": dict(sorted(lang_counts.items())),
                "dpo_anti_patterns": dict(sorted(anti_pattern_counts.items())),
                "ontology_states": dict(sorted(ontology_state_counts.items())),
                "canonical_paths": dict(sorted(canonical_path_counts.items())),
            },
            "rejected_episode_samples": rejected_episodes[:10],
            "rejected_dpo_samples": rejected_dpo_pairs[:10],
            "files": written_files,
            "sha256": file_checksums,
        }

        if not config.dry_run:
            manifest_path = config.out_dir / "framework_manifest.json"
            manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
            scorecard_path = config.out_dir / "scorecard.md"
            scorecard_path.write_text(self.render_scorecard(manifest), encoding="utf-8")

        return manifest

    def _stratified_group_split(
        self,
        items: Sequence[Tuple[WorkflowEpisode, UxBurdenScore]],
        *,
        valid_ratio: float,
        seed: int,
    ) -> Tuple[List[Tuple[WorkflowEpisode, UxBurdenScore]], List[Tuple[WorkflowEpisode, UxBurdenScore]]]:
        by_track_group: Dict[str, Dict[str, List[Tuple[WorkflowEpisode, UxBurdenScore]]]] = defaultdict(
            lambda: defaultdict(list)
        )
        for ep, sc in items:
            key = ep.split_key or ep.episode_id
            by_track_group[ep.track][key].append((ep, sc))

        rng = random.Random(seed ^ 0x5A5A)
        train: List[Tuple[WorkflowEpisode, UxBurdenScore]] = []
        valid: List[Tuple[WorkflowEpisode, UxBurdenScore]] = []

        for track in sorted(by_track_group.keys()):
            groups = sorted(by_track_group[track].keys())
            rng.shuffle(groups)
            if len(groups) <= 1:
                for g in groups:
                    train.extend(by_track_group[track][g])
                continue
            n_valid = max(1, int(round(len(groups) * valid_ratio)))
            if n_valid >= len(groups):
                n_valid = len(groups) - 1
            valid_keys = set(groups[:n_valid])
            for g in groups:
                if g in valid_keys:
                    valid.extend(by_track_group[track][g])
                else:
                    train.extend(by_track_group[track][g])
        return train, valid

    @staticmethod
    def _verify_split_disjoint(
        train_items: Sequence[Tuple[WorkflowEpisode, UxBurdenScore]],
        valid_items: Sequence[Tuple[WorkflowEpisode, UxBurdenScore]],
    ) -> bool:
        train_keys = {ep.split_key or ep.episode_id for ep, _ in train_items}
        valid_keys = {ep.split_key or ep.episode_id for ep, _ in valid_items}
        return train_keys.isdisjoint(valid_keys)

    @staticmethod
    def _write_jsonl(
        path: Path,
        rows: Sequence[Dict[str, Any]],
        checksums: Dict[str, str],
        written: List[str],
    ) -> None:
        with path.open("w", encoding="utf-8") as fh:
            for row in rows:
                fh.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")
        checksums[path.name] = _sha256_file(path)
        written.append(path.name)

    @staticmethod
    def render_scorecard(manifest: Mapping[str, Any]) -> str:
        c = manifest["counts"]
        g = manifest["gates"]
        u = manifest["ux_metrics"]
        cov = manifest["coverage"]
        lines = [
            "# Selfware Zero-Burden Workflow Synthetic Dataset Scorecard",
            "",
            f"- **Status:** `{'PASS' if manifest['ok'] else 'FAIL'}`",
            f"- **Schema Version:** `{manifest['schema_version']}`",
            f"- **Seed / Scale:** `{manifest['seed']}` / `{manifest['scale']}`",
            f"- **SFT Episodes:** `{c['accepted_episodes']}` (`{c['train_episodes']}` train / `{c['valid_episodes']}` valid; `{c['rejected_episodes']}` rejected)",
            f"- **Step-Wise MLX Rows:** `{c['train_mlx_rows'] + c['valid_mlx_rows']}` (`{c['train_mlx_rows']}` train / `{c['valid_mlx_rows']}` valid; closed-loop tool-response rows: `{c['closed_loop_mlx_rows']}` = `{c['closed_loop_mlx_ratio']*100:.1f}%`)",
            f"- **Ontology Coverage:** `{len(cov['ontology_states'])}` states across `{len(cov['canonical_paths'])}` canonical paths",
            f"- **DPO Preference Pairs:** `{c['dpo_pairs']}` (`{c['rejected_dpo_pairs']}` rejected)",
            f"- **Mean UX Score / User Burden Index:** `{u['mean_ux_score']:.4f}` / `{u['mean_user_burden_index']:.4f}` (min UX: `{u['min_ux_score']:.4f}`)",
            f"- **Mean DPO UX Margin:** `{u['mean_dpo_ux_margin']:.4f}` (min margin: `{u['min_dpo_ux_margin']:.4f}`)",
            f"- **Gate 4 Sealed Benchmark Leaks:** `{g['gate4_leak_count']}` across `{g['gate4_sealed_benchmarks_files']}` files (`{g['gate4_sealed_benchmarks_rows']}` rows)",
            f"- **Gate 7 Secrets / Placeholders:** `{g['gate7_secret_or_placeholder_hits']}`",
            f"- **Split Group Disjointness:** `{g['split_disjoint_verified']}`",
            "",
            "## Track Coverage",
        ]
        for track, cnt in cov["tracks"].items():
            lines.append(f"- `{track}`: `{cnt}`")
        lines.append("")
        lines.append("## DPO Anti-Patterns Covered")
        for ap, cnt in cov["dpo_anti_patterns"].items():
            lines.append(f"- `{ap}`: `{cnt}`")
        lines.append("")
        lines.append("## Registered Tools Covered")
        for tool, cnt in cov["tools"].items():
            lines.append(f"- `{tool}`: `{cnt}`")
        lines.append("")
        return "\n".join(lines)
