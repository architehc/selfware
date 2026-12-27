"""Loopback model adapter and runtime-verified baseline evaluator for Mobile Contract Gym."""

from __future__ import annotations

from datetime import datetime, timezone
import json
from pathlib import Path
import sys
from typing import Any, Dict, List, Mapping, Sequence
from urllib import parse as urllib_parse

from . import GYM_VERSION
from .contract import MAX_ACTIVE_TOOLS, canonical_sha256, schema_bundle
from .runner import MobileGymRunner
from .scenarios import BASELINE_SCENARIOS, Scenario

_WAI_DIR = Path(__file__).resolve().parents[1] / "windows_agent_improve"
if str(_WAI_DIR) not in sys.path:
    sys.path.insert(0, str(_WAI_DIR))

import run_bounded_router_eval as bre  # noqa: E402

_LOOPBACK_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})


def _is_loopback_endpoint(url: str) -> bool:
    parsed = urllib_parse.urlparse(url)
    host = (parsed.hostname or "").strip().lower()
    return parsed.scheme in ("http", "https") and host in _LOOPBACK_HOSTS


def compute_receipt_sha256(receipt: Mapping[str, Any]) -> str:
    """Compute canonical SHA-256 over all receipt fields except wall-clock timestamp and self-digest."""
    return canonical_sha256(
        {
            key: value
            for key, value in receipt.items()
            if key not in ("evaluated_at_utc", "receipt_sha256")
        }
    )


class LoopbackMobileModel:
    """OpenAI-compatible loopback model client enforcing GGUF SHA-256 and backend identity."""

    def __init__(
        self,
        *,
        endpoint_base_url: str,
        gguf_path: Path,
        model_id: str,
        device: str,
    ) -> None:
        self.endpoint = str(endpoint_base_url).strip().rstrip("/")
        if not _is_loopback_endpoint(self.endpoint):
            raise ValueError(f"refusing non-loopback endpoint: {endpoint_base_url!r}")
        if gguf_path.is_symlink() or not gguf_path.is_file() or gguf_path.stat().st_size == 0:
            raise ValueError(f"GGUF must be a non-empty regular non-symlink file: {gguf_path}")

        self.gguf_path = gguf_path
        self.model_id = str(model_id)
        self.device = str(device)
        self.gguf_sha256 = bre._sha256_file(gguf_path)
        self.schema = schema_bundle()
        self.raw_http_log: List[Dict[str, Any]] = []
        self.caller_provided_endpoint = True
        self.loopback_transport_verified = True
        self.os_socket_counter_verified = False
        self.zero_egress_verified = False

        status, health = bre._http_json(f"{self.endpoint}/health", timeout_secs=10)
        quant_status, quant = bre._http_json(f"{self.endpoint}/v1/runtime/quant", timeout_secs=10)
        if status != 200 or quant_status != 200:
            raise ValueError(f"runtime preflight failed (/health={status}, /v1/runtime/quant={quant_status})")
        if health.get("is_stub") is not False or health.get("neural_inference") is not True:
            raise ValueError("refusing stub or non-neural runtime")
        self.reported_model_sha256, self.observed_compute_backend, self.verified_backend = (
            bre._verify_runtime_digest_and_backend(
                requested_device=self.device,
                actual_gguf_sha256=self.gguf_sha256,
                health_doc=health,
                quant_doc=quant,
                phase="preflight",
            )
        )

    def __call__(
        self,
        observation: Mapping[str, Any],
        schemas: Mapping[str, Dict[str, Any]],
        _history: Sequence[Mapping[str, Any]],
    ) -> Dict[str, Any]:
        if not (1 <= len(schemas) <= MAX_ACTIVE_TOOLS):
            raise ValueError(
                f"Active mobile tool payload must contain 1..={MAX_ACTIVE_TOOLS} tools, got {len(schemas)}"
            )
        target_url = f"{self.endpoint}/v1/chat/completions"
        if not _is_loopback_endpoint(target_url):
            self.loopback_transport_verified = False
            raise ValueError(f"refusing non-loopback completion URL: {target_url!r}")

        payload: Dict[str, Any] = {
            "model": self.model_id,
            "temperature": 0,
            "max_tokens": 256,
            "messages": [
                {
                    "role": "system",
                    "content": (
                        "Emit valid tool calls for the active scenario. "
                        "After native results, return one concise grounded final answer."
                    ),
                },
                {"role": "user", "content": json.dumps(observation, ensure_ascii=False)},
            ],
            "tools": bre._schemas_to_openai_tools(schemas),
        }
        status, doc = bre._http_json(target_url, payload=payload, timeout_secs=45)
        if status != 200:
            raise ValueError(f"chat completion failed with HTTP {status}")
        choices = doc.get("choices") or [{}]
        choice = choices[0] if isinstance(choices[0], Mapping) else {}
        message = choice.get("message") if isinstance(choice.get("message"), Mapping) else {}
        result: Dict[str, Any] = {
            "url": target_url,
            "loopback_only": _is_loopback_endpoint(target_url),
            "http_status": status,
            "content": str(message.get("content") or ""),
            "tool_calls": message.get("tool_calls") or [],
            "usage": doc.get("usage"),
        }
        self.raw_http_log.append(result)
        self.loopback_transport_verified = bool(
            len(self.raw_http_log) > 0 and all(bool(item.get("loopback_only")) for item in self.raw_http_log)
        )
        return result

    def verify_post(self) -> bool:
        status, health = bre._http_json(f"{self.endpoint}/health", timeout_secs=10)
        quant_status, quant = bre._http_json(f"{self.endpoint}/v1/runtime/quant", timeout_secs=10)
        if status != 200 or quant_status != 200:
            raise ValueError("runtime postflight failed")
        if health.get("is_stub") is not False or health.get("neural_inference") is not True:
            raise ValueError("refusing stub or non-neural runtime during postflight")
        _sha, post_raw_backend, post_backend = bre._verify_runtime_digest_and_backend(
            requested_device=self.device,
            actual_gguf_sha256=self.gguf_sha256,
            health_doc=health,
            quant_doc=quant,
            phase="post_eval",
        )
        if post_backend != self.verified_backend:
            raise ValueError(
                f"runtime backend drift: preflight={self.verified_backend} != post_eval={post_backend}"
            )
        self.observed_compute_backend = post_raw_backend
        return True


def evaluate_live(
    *,
    endpoint_base_url: str,
    gguf_path: Path,
    model_id: str,
    device: str,
    repo_root: Path,
    scenarios: Sequence[Scenario] = BASELINE_SCENARIOS,
    overwrite_opt_in_used: bool = False,
) -> Dict[str, Any]:
    """Run all baseline scenarios against a verified loopback model and build an immutable receipt."""
    model = LoopbackMobileModel(
        endpoint_base_url=endpoint_base_url,
        gguf_path=gguf_path,
        model_id=model_id,
        device=device,
    )
    runner = MobileGymRunner()
    results = [runner.run_episode(scenario, model) for scenario in scenarios]
    model.verify_post()

    provenance = bre._collect_git_provenance(repo_root)
    source_root = Path(__file__).resolve().parent
    scorer_files = {
        path.name: bre._sha256_file(path)
        for path in sorted(source_root.glob("*.py"))
        if path.is_file() and not path.is_symlink()
    }
    original_passed = sum(1 for r in results if r["split"] == "original" and r["passed"])
    heldout_passed = sum(1 for r in results if r["split"] == "heldout" and r["passed"])
    all_passed = bool(len(results) > 0 and all(r["passed"] for r in results))

    receipt: Dict[str, Any] = {
        "schema_version": "selfware.mobile_gym_eval_receipt.v1",
        "gym_version": GYM_VERSION,
        "scorer_version": "mobile_gym_contract_v1",
        "scorer_sha256": canonical_sha256(scorer_files),
        "scorer_bundle_files_sha256": scorer_files,
        "evaluated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "model_id": model_id,
        "gguf_file": gguf_path.name,
        "gguf_sha256": model.gguf_sha256,
        "canonical_schema_version": model.schema["schema_version"],
        "canonical_schema_sha256": model.schema["snapshot_sha256"],
        "runtime_verified": True,
        "verified_backend": model.verified_backend,
        "observed_compute_backend": model.observed_compute_backend,
        "caller_provided_endpoint": True,
        "loopback_transport_verified": bool(model.loopback_transport_verified),
        "os_socket_counter_verified": False,
        "zero_egress_verified": False,
        "egress_audit": {
            "caller_provided_endpoint": True,
            "endpoint_is_loopback": _is_loopback_endpoint(model.endpoint),
            "client_proxy_bypassed": True,
            "server_proxy_env_stripped": False,
            "loopback_transport_verified": bool(model.loopback_transport_verified),
            "os_socket_counter_verified": False,
            "zero_egress_verified": False,
            "note": (
                "Client HTTP requests were sent strictly to loopback with proxy handlers disabled, "
                "so `loopback_transport_verified` is True. Because the endpoint was caller-supplied "
                "without verifier-owned isolated netns packet counters, `zero_egress_verified` remains False."
            ),
        },
        "git_head_sha": provenance["git_head_sha"],
        "git_tree_dirty": provenance["git_tree_dirty"],
        "working_diff_sha256": provenance["working_diff_sha256"],
        "overwrite_opt_in_used": bool(overwrite_opt_in_used),
        "passed": all_passed,
        "original_passed": original_passed,
        "heldout_passed": heldout_passed,
        "total": len(results),
        "results": results,
        "raw_output_bundle_sha256": canonical_sha256(model.raw_http_log),
        "raw_http_log": model.raw_http_log,
    }
    receipt["receipt_sha256"] = compute_receipt_sha256(receipt)
    return receipt
