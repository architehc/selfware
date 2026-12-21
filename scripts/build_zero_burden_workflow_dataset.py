#!/usr/bin/env python3
"""CLI entrypoint for the Selfware Zero-Burden Workflow Synthetic Dataset Framework.

Python 3.9+ standard-library-only (bare-venv CI safe). Generates validated SFT
(MLX FunctionGemma + multi-turn Chat JSONL), DPO preference pairs, SHA-256
manifest, and UX-burden scorecard covering:
  - W1: Effortless LLM model downloading, HTTP 206 resume & 4 GiB disk reserve
  - W2: Automatic hardware, RAM/VRAM, KV-precision & thermal fit checking
  - W3: Zero-headache connection & reverse-proxy debugging (ngrok, nginx, Cloudflare,
        TLS cert/pin mismatch, corporate proxy NO_PROXY, auth 401, port 8443)
  - W4: Big-Brain (PC/Laptop) <-> Small-Brain (Phone) sovereign mesh linking
  - W5: Multi-turn progressive-disclosure recovery dialogues
  - W6: Calm safety/consent refusals & 8-anti-pattern DPO preference pairs

Usage:
  python3 scripts/build_zero_burden_workflow_dataset.py --out-dir data/zero_burden_workflows --scale 2
  python3 scripts/build_zero_burden_workflow_dataset.py --dry-run
  python3 scripts/build_zero_burden_workflow_dataset.py --custom-blueprints path/to/custom.json
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Optional, Sequence

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from synth_workflows import (  # noqa: E402
    FrameworkBuildConfig,
    WorkflowDatasetFramework,
)
from synth_workflows.pipeline import DEFAULT_SEED  # noqa: E402


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Build a schema-validated, low-burden-UX synthetic workflow dataset for Selfware."
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=REPO_ROOT_DEFAULT / "data" / "zero_burden_workflows",
        help="Output directory for JSONL splits, manifest, and scorecard.",
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=REPO_ROOT_DEFAULT,
        help="Repository root used for Gate 4 sealed benchmark discovery.",
    )
    parser.add_argument(
        "--scale",
        type=int,
        default=1,
        help="Combinatorial scale multiplier (>= 1).",
    )
    parser.add_argument(
        "--seed",
        type=int,
        default=DEFAULT_SEED,
        help="Deterministic PRNG seed.",
    )
    parser.add_argument(
        "--valid-ratio",
        type=float,
        default=0.15,
        help="Fraction of stratified groups reserved for validation (default: 0.15).",
    )
    parser.add_argument(
        "--min-ux-score",
        type=float,
        default=0.80,
        help="Minimum UX-burden overall score required for accepted SFT rows (default: 0.80).",
    )
    parser.add_argument(
        "--min-dpo-margin",
        type=float,
        default=0.20,
        help="Minimum UX score margin required for DPO preference pairs (default: 0.20).",
    )
    parser.add_argument(
        "--tracks",
        type=str,
        default="",
        help="Comma-separated subset of track IDs to generate (default: all tracks).",
    )
    parser.add_argument(
        "--format",
        choices=("all", "mlx", "chat", "dpo"),
        default="all",
        help="Output format(s) to emit (default: all).",
    )
    parser.add_argument(
        "--custom-blueprints",
        type=Path,
        action="append",
        default=[],
        help="Optional declarative JSON file(s) defining extra custom workflow blueprints.",
    )
    parser.add_argument(
        "--schemas-json",
        type=Path,
        default=None,
        help="Optional path to `selfware --schemas-json` output to merge live tool schemas.",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Run full generation, UX scoring, and Gate 4/7 validation without writing files.",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    tracks = tuple(t.strip() for t in args.tracks.split(",") if t.strip()) or None
    cfg = FrameworkBuildConfig(
        out_dir=args.out_dir,
        repo_root=args.repo_root,
        scale=max(1, args.scale),
        seed=args.seed,
        valid_ratio=args.valid_ratio,
        min_ux_score=args.min_ux_score,
        min_dpo_margin=args.min_dpo_margin,
        tracks=tracks,
        emit_format=args.format,
        dry_run=args.dry_run,
        custom_blueprint_paths=tuple(args.custom_blueprints),
        schemas_json_path=args.schemas_json,
    )
    framework = WorkflowDatasetFramework()
    manifest = framework.build(cfg)
    print(
        json.dumps(
            {
                "ok": manifest["ok"],
                "counts": manifest["counts"],
                "gates": manifest["gates"],
                "ux_metrics": manifest["ux_metrics"],
                "out_dir": str(args.out_dir),
                "dry_run": args.dry_run,
            },
            indent=2,
            sort_keys=True,
        )
    )
    return 0 if manifest["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
