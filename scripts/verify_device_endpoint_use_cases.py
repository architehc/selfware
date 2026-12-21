#!/usr/bin/env python3
"""Single-Perspective Device Endpoint Use-Case Verifier CLI (All 20 Paths P01-P20).

Python 3.9+ standard-library-only (bare-venv CI safe).

Verifies 25 realistic end-to-end client harness situations spanning all 20 canonical
paths (`P01`..`P20`) from ONE unified client observer vantage point:
  - `--mode loopback-harness` (default): runs real local TCP/HTTP device endpoints on
    `127.0.0.1:0` with deterministic fault injection (`trust_state=loopback_endpoint_verified`,
    `simulated_peer=true`, `0 B` cloud egress).
  - `--mode live-endpoint --endpoint-url <URL>`: probes a real live laptop/phone/proxy
    device endpoint from the exact same observer (`trust_state=live_endpoint_verified` /
    `live_endpoint_degraded` / `live_endpoint_failed`).

Examples:
  python3 scripts/verify_device_endpoint_use_cases.py --list
  python3 scripts/verify_device_endpoint_use_cases.py --mode loopback-harness --out-dir target/device_endpoint_verify
  python3 scripts/verify_device_endpoint_use_cases.py --mode live-endpoint --endpoint-url http://127.0.0.1:8787/v1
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

from synth_workflows.endpoint_verifier import (  # noqa: E402
    CANONICAL_25_SITUATIONS,
    ClientHarnessEndpointObserver,
    export_situation_catalog_json,
    render_verification_markdown,
)

DEFAULT_CATALOG_PATH = SCRIPT_DIR / "synth_workflows" / "device_endpoint_scenarios.json"


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(
        description="Verify realistic client-harness use-case situations against device endpoints from one perspective."
    )
    ap.add_argument(
        "--mode",
        choices=("loopback-harness", "live-endpoint"),
        default="loopback-harness",
        help="Verification mode (default: loopback-harness).",
    )
    ap.add_argument(
        "--endpoint-url",
        type=str,
        default="",
        help="Target live device endpoint URL (required for --mode live-endpoint).",
    )
    ap.add_argument(
        "--mesh-url",
        type=str,
        default="",
        help="Optional live Sovereign LAN Mesh URL to also verify `/api/mesh/pair` policy.",
    )
    ap.add_argument(
        "--tls-fp",
        type=str,
        default="",
        help="Optional expected 64-hex SPKI TLS fingerprint for `/api/mesh/pair`.",
    )
    ap.add_argument(
        "--allow-remote",
        action="store_true",
        help="Explicitly authorize probing a non-loopback HTTPS live endpoint (still enforces SSRF/IMDS/redirect guards).",
    )
    ap.add_argument(
        "--situations",
        type=str,
        default="",
        help="Comma-separated subset of situation IDs to execute in loopback-harness mode.",
    )
    ap.add_argument(
        "--out-dir",
        type=Path,
        default=None,
        help="Optional directory to write `verification_receipts.json` and `verification_report.md`.",
    )
    ap.add_argument(
        "--repo-root",
        type=Path,
        default=REPO_ROOT_DEFAULT,
        help="Repository root path.",
    )
    ap.add_argument(
        "--list",
        action="store_true",
        help="List all 25 canonical realistic situations and exit.",
    )
    ap.add_argument(
        "--export-catalog",
        type=Path,
        default=None,
        help="Export validated JSON catalog of all 25 situations to the given path and exit.",
    )
    ap.add_argument(
        "--json",
        dest="emit_json",
        action="store_true",
        help="Emit full JSON report to stdout.",
    )
    return ap.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    repo_root = args.repo_root.resolve()

    if args.export_catalog is not None:
        cat = export_situation_catalog_json(repo_root, args.export_catalog.resolve())
        print(json.dumps(cat["counts"], indent=2, sort_keys=True))
        return 0

    if args.list:
        for s in CANONICAL_25_SITUATIONS:
            print(f"{s.situation_id:48s} | {s.canonical_path_id} | {s.ontology_state_id:32s} | {s.title}")
        return 0

    observer = ClientHarnessEndpointObserver(repo_root)
    if args.mode == "live-endpoint":
        if not args.endpoint_url.strip():
            print("[ERROR] --endpoint-url is required in --mode live-endpoint", file=sys.stderr)
            return 2
        report = observer.probe_live_device_endpoint(
            args.endpoint_url.strip(),
            mesh_url=args.mesh_url.strip() or None,
            expected_tls_fp=args.tls_fp.strip() or None,
            allow_remote=bool(args.allow_remote),
        )
    else:
        subset = [x.strip() for x in args.situations.split(",") if x.strip()] or None
        report = observer.run_all_loopback_situations(situation_ids=subset)

    if args.out_dir is not None:
        out_dir = args.out_dir.resolve()
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "verification_receipts.json").write_text(
            json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
        (out_dir / "verification_report.md").write_text(
            render_verification_markdown(report),
            encoding="utf-8",
        )

    if args.emit_json:
        print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        s = report["summary"]
        print(
            f"[{'OK' if report['ok'] else 'FAIL'}] trust_state={report['trust_state']} "
            f"passed={s['situations_passed']}/{s['situations_total']} "
            f"cloud_egress={s['cloud_egress_bytes']}B secret_leaks={s['secret_leaks_detected']}"
        )
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
