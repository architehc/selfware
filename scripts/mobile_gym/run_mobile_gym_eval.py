#!/usr/bin/env python3
"""CLI entry point for evaluating the Selfware Mobile Contract Gym against a loopback model."""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import sys
from typing import Optional, Sequence

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)
import scripts as _scripts_pkg  # noqa: E402
if hasattr(_scripts_pkg, "__path__") and str(SCRIPTS_DIR) not in _scripts_pkg.__path__:
    _scripts_pkg.__path__.insert(0, str(SCRIPTS_DIR))

from scripts.mobile_gym.live_eval import compute_receipt_sha256, evaluate_live  # noqa: E402
from scripts.mobile_gym.receipts import (  # noqa: E402
    render_markdown_summary,
    write_markdown,
    write_receipt,
)


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Evaluate the Selfware mobile contract gym against a loopback model"
    )
    parser.add_argument("--endpoint-url", required=True)
    parser.add_argument("--gguf", type=Path, required=True)
    parser.add_argument("--model-id", required=True)
    parser.add_argument("--device", default="cpu")
    parser.add_argument("--json-out", type=Path, required=True)
    parser.add_argument("--md-out", type=Path, required=True)
    parser.add_argument("--allow-overwrite", action="store_true")
    args = parser.parse_args(argv)

    receipt = evaluate_live(
        endpoint_base_url=args.endpoint_url,
        gguf_path=Path(os.path.abspath(args.gguf)),
        model_id=args.model_id,
        device=args.device,
        repo_root=REPO_ROOT,
        overwrite_opt_in_used=bool(args.allow_overwrite),
    )
    receipt["receipt_sha256"] = compute_receipt_sha256(receipt)
    summary_md = render_markdown_summary(receipt)
    write_receipt(Path(os.path.abspath(args.json_out)), receipt, allow_overwrite=bool(args.allow_overwrite))
    write_markdown(Path(os.path.abspath(args.md_out)), summary_md, allow_overwrite=bool(args.allow_overwrite))
    print(summary_md, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
