"""Pillar 3 Load & Performance SLA evaluator, k6/locust templates, async benchmark runner, and receipt builder.

Top-level imports are strictly Python 3.9+ stdlib (`aiohttp` is lazy-imported when available,
falling back cleanly to pure-stdlib `urllib.request` + `ThreadPoolExecutor`).
"""

from __future__ import annotations

import asyncio
from concurrent.futures import ThreadPoolExecutor
import importlib.util
import math
import time
from typing import Any, Dict, List, Optional, Sequence, Tuple
import urllib.error
import urllib.request

DEFAULT_LOAD_TARGETS: Tuple[Dict[str, Any], ...] = (
    {"service": "native", "method": "GET", "path": "/health", "requires_session": False},
    {"service": "native", "method": "GET", "path": "/v1/models", "requires_session": False},
    {"service": "evolve", "method": "GET", "path": "/api/workspace", "requires_session": False},
    {"service": "evolve", "method": "GET", "path": "/api/graph", "requires_session": True},
)


def _normalize_os(raw_os: str) -> str:
    low = raw_os.strip().lower()
    if "windows" in low:
        return "Windows"
    if "os x" in low or "macos" in low or "darwin" in low:
        return "OS X"
    if "ios" in low or "iphone" in low or "ipad" in low:
        return "iOS"
    if "android" in low:
        return "Android"
    if "linux" in low:
        return "Linux (local/container)"
    raise ValueError(f"Unsupported OS '{raw_os}'")


def evaluate_load_sla(
    *,
    requests_total: int,
    error_rate_pct: float,
    p95_latency_ms: float,
    max_error_rate_pct: float = 5.0,
) -> Dict[str, Any]:
    """Evaluate load benchmark results against fail-closed SLA thresholds."""
    if isinstance(requests_total, bool) or not isinstance(requests_total, int) or requests_total <= 0:
        raise ValueError(f"requests_total must be int > 0, got {requests_total!r}")
    if isinstance(error_rate_pct, bool) or not isinstance(error_rate_pct, (int, float)):
        raise ValueError(f"error_rate_pct must be numeric, got {error_rate_pct!r}")
    err_f = float(error_rate_pct)
    if not math.isfinite(err_f) or err_f < 0.0:
        raise ValueError(f"error_rate_pct must be finite >= 0.0, got {error_rate_pct!r}")
    if isinstance(p95_latency_ms, bool) or not isinstance(p95_latency_ms, (int, float)):
        raise ValueError(f"p95_latency_ms must be numeric, got {p95_latency_ms!r}")
    p95_f = float(p95_latency_ms)
    if not math.isfinite(p95_f) or p95_f <= 0.0:
        raise ValueError(f"p95_latency_ms must be finite > 0.0, got {p95_latency_ms!r}")

    passed = err_f <= max_error_rate_pct
    return {
        "sla_passed": passed,
        "requests_total": requests_total,
        "error_rate_pct": round(err_f, 4),
        "p95_latency_ms": round(p95_f, 4),
        "max_error_rate_pct": max_error_rate_pct,
    }


def render_k6_script(
    *,
    evolve_base_url: str = "http://127.0.0.1:7777",
    native_base_url: str = "http://127.0.0.1:8787",
    vus: int = 4,
    duration: str = "30s",
) -> str:
    """Render a k6 load test script targeting Selfware EvolveServer & NativeServer."""
    ev = evolve_base_url.rstrip("/")
    nat = native_base_url.rstrip("/")
    return f"""import http from 'k6/http';
import {{ check, sleep }} from 'k6';

export const options = {{
  vus: {vus},
  duration: '{duration}',
  thresholds: {{
    http_req_failed: ['rate<0.05'],
    http_req_duration: ['p(95)<2000'],
  }},
}};

export default function () {{
  const h = http.get('{nat}/health');
  check(h, {{ 'native health 200': (r) => r.status === 200 }});
  const m = http.get('{nat}/v1/models');
  check(m, {{ 'native models 200': (r) => r.status === 200 }});
  const ws = http.get('{ev}/api/workspace');
  check(ws, {{ 'workspace 200': (r) => r.status === 200 }});
  const tok = ws.json('session_token') || '';
  const gr = http.get('{ev}/api/graph', {{ headers: {{ 'x-selfware-session': tok }} }});
  check(gr, {{ 'graph 200': (r) => r.status === 200 }});
  sleep(0.1);
}}
"""


def render_locustfile() -> str:
    """Render a Locust load test template targeting Selfware EvolveServer & NativeServer."""
    return """from locust import HttpUser, task, between

class SelfwarePillar3User(HttpUser):
    wait_time = between(0.1, 0.3)
    session_token = ""

    def on_start(self):
        resp = self.client.get("/api/workspace", name="evolve:/api/workspace")
        if resp.status_code == 200:
            self.session_token = resp.json().get("session_token", "")

    @task(2)
    def get_graph(self):
        headers = {"x-selfware-session": self.session_token} if self.session_token else {}
        self.client.get("/api/graph", headers=headers, name="evolve:/api/graph")

    @task(1)
    def get_workspace(self):
        self.client.get("/api/workspace", name="evolve:/api/workspace")
"""


def build_create_load_test_payload(
    *,
    name: str,
    framework: str = "k6",
    script_ref: Optional[Dict[str, Any]] = None,
    load_profile: str = "constant",
    vus: int = 1,
    duration_sec: int = 30,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `loadtesting:createLoadTest` `plu` schema."""
    cleaned_name = name.strip()
    if not cleaned_name:
        raise ValueError("Load test name must be non-empty")
    if framework not in ("k6", "jmeter", "gatling", "locust"):
        raise ValueError(f"Unsupported plu framework '{framework}'")
    if load_profile not in ("constant", "ramp_up", "spike", "step"):
        raise ValueError(f"Unsupported loadProfile '{load_profile}'")
    if vus <= 0 or duration_sec <= 0:
        raise ValueError("vus and duration_sec must be > 0")
    return {
        "name": cleaned_name,
        "testType": "plu",
        "framework": framework,
        "scriptRef": script_ref or {"source": "sample"},
        "loadProfile": load_profile,
        "vus": vus,
        "durationSec": duration_sec,
    }


def _percentile(sorted_vals: Sequence[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, max(0, int(math.ceil((pct / 100.0) * len(sorted_vals))) - 1))
    return float(sorted_vals[idx])


def _urllib_one(url: str, headers: Dict[str, str], timeout: float) -> Tuple[bool, float]:
    t0 = time.perf_counter()
    req = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            resp.read()
            ok = 200 <= resp.status < 400
    except (urllib.error.URLError, OSError):
        ok = False
    elapsed_ms = max(0.01, (time.perf_counter() - t0) * 1000.0)
    return ok, elapsed_ms


async def _run_aiohttp_batch(
    targets: Sequence[Tuple[str, Dict[str, str]]],
    *,
    concurrency: int,
    timeout: float,
) -> List[Tuple[bool, float]]:
    import aiohttp  # type: ignore[import-not-found]

    sem = asyncio.Semaphore(max(1, concurrency))
    client_timeout = aiohttp.ClientTimeout(total=timeout)

    async def _hit(session: Any, url: str, headers: Dict[str, str]) -> Tuple[bool, float]:
        async with sem:
            t0 = time.perf_counter()
            try:
                async with session.get(url, headers=headers) as resp:
                    await resp.read()
                    ok = 200 <= resp.status < 400
            except Exception:
                ok = False
            elapsed_ms = max(0.01, (time.perf_counter() - t0) * 1000.0)
            return ok, elapsed_ms

    async with aiohttp.ClientSession(timeout=client_timeout) as session:
        tasks = [_hit(session, url, hdrs) for url, hdrs in targets]
        return list(await asyncio.gather(*tasks))


def run_http_load_benchmark(
    *,
    urls: Sequence[Tuple[str, Dict[str, str]]],
    iterations: int = 5,
    concurrency: int = 4,
    timeout_secs: float = 5.0,
    prefer_aiohttp: bool = True,
) -> Dict[str, Any]:
    """Run an HTTP load benchmark using lazy-imported `aiohttp` or stdlib `urllib` fallback."""
    if not urls:
        raise ValueError("urls must be non-empty")
    if iterations <= 0:
        raise ValueError("iterations must be > 0")

    expanded: List[Tuple[str, Dict[str, str]]] = []
    for _ in range(iterations):
        expanded.extend(urls)

    runner_backend = "urllib_threadpool"
    if prefer_aiohttp and importlib.util.find_spec("aiohttp") is not None:
        runner_backend = "aiohttp_async"
        outcomes = asyncio.run(
            _run_aiohttp_batch(expanded, concurrency=concurrency, timeout=timeout_secs)
        )
    else:
        with ThreadPoolExecutor(max_workers=max(1, concurrency)) as pool:
            futs = [pool.submit(_urllib_one, url, hdrs, timeout_secs) for url, hdrs in expanded]
            outcomes = [f.result() for f in futs]

    latencies = sorted(lat for _, lat in outcomes)
    failed = sum(1 for ok, _ in outcomes if not ok)
    total = len(outcomes)
    err_rate = (failed / total) * 100.0 if total > 0 else 100.0
    p50 = _percentile(latencies, 50.0)
    p95 = _percentile(latencies, 95.0)
    p99 = _percentile(latencies, 99.0)
    sla = evaluate_load_sla(
        requests_total=total,
        error_rate_pct=err_rate,
        p95_latency_ms=p95,
    )
    return {
        "backend": runner_backend,
        "requests_total": total,
        "failed_requests": failed,
        "error_rate_pct": sla["error_rate_pct"],
        "p50_latency_ms": round(p50, 4),
        "p95_latency_ms": sla["p95_latency_ms"],
        "p99_latency_ms": round(p99, 4),
        "sla_passed": sla["sla_passed"],
    }


def build_load_test_receipt(
    *,
    slug: str,
    session_id: str,
    os_name: str,
    requests_total: int,
    error_rate_pct: float,
    p95_latency_ms: float,
    endpoints: Optional[List[str]] = None,
    status: str = "passed",
    probed_at_ms: Optional[int] = None,
    provenance: Optional[str] = None,
    runner: Optional[str] = None,
) -> Dict[str, Any]:
    """Build a fail-closed `"load_test"` `BrowserStackSessionReceipt`."""
    cleaned_slug = slug.strip()
    if not cleaned_slug:
        raise ValueError("slug must be non-empty")
    cleaned_session = session_id.strip()
    if not cleaned_session or any(ch.isspace() or ord(ch) < 0x20 for ch in cleaned_session):
        raise ValueError("session_id must be non-empty without whitespace/control characters")
    if status.strip().lower() != "passed":
        raise ValueError(f"build_load_test_receipt requires status='passed', got {status!r}")

    sla = evaluate_load_sla(
        requests_total=requests_total,
        error_rate_pct=error_rate_pct,
        p95_latency_ms=p95_latency_ms,
    )
    if not sla["sla_passed"]:
        raise ValueError(f"Load SLA failed: error_rate_pct={sla['error_rate_pct']} > 5.0")

    norm_os = _normalize_os(os_name)
    ts = int(time.time() * 1000) if probed_at_ms is None else probed_at_ms
    if isinstance(ts, bool) or not isinstance(ts, int) or ts <= 0:
        raise ValueError(f"probed_at_ms must be > 0, got {probed_at_ms!r}")

    if norm_os == "Linux (local/container)":
        prov_val = (provenance or "local_container").strip()
        runner_val = (runner or "local_python_async_load_bench").strip()
        combined = f"{prov_val} {runner_val}".lower()
        if "browserstack" in combined:
            raise ValueError("Linux receipt cannot claim browserstack provenance")
        if not any(tok in combined for tok in ("local", "container", "playwright", "docker", "podman")):
            raise ValueError("Linux receipt must declare local_container provenance")
    else:
        prov_val = (provenance or "browserstack").strip()
        runner_val = (runner or "browserstack_loadtesting").strip()

    return {
        "slug": cleaned_slug,
        "session_id": cleaned_session,
        "kind": "load_test",
        "pillar": "load_test",
        "os": norm_os,
        "status": "passed",
        "probed_at_ms": ts,
        "metrics": {
            "requests_total": sla["requests_total"],
            "error_rate_pct": sla["error_rate_pct"],
            "p95_latency_ms": sla["p95_latency_ms"],
            "endpoints": list(endpoints or ["/health", "/v1/models", "/api/workspace", "/api/graph"]),
            "probed_at_ms": ts,
        },
        "provenance": prov_val,
        "runner": runner_val,
    }
