"""Client LLM Harness Ontology v2 (Core 51/124 + M-Plane Mesh/Proxy + W-Plane Watchdog).

Unifies four established external standards with Selfware's authoritative Rust
state machine (`src/boot/state_machine.rs`):
  - SWO (Software Ontology): static components, runtimes, proxies, OS/mesh layers
  - OpenTelemetry GenAI (`gen_ai.*`): dynamic spans, tool calls, recovery loops
  - W3C PROV-O: artifact lineage (`prov:Entity`, `prov:Activity`, receipt digests)
  - IEEE 1044: anomaly taxonomy separating Failure -> Error -> Fault -> Recovery

Strict backward-compatibility invariant (`AGENTS.md` Rule 2):
  - `src/boot/state_machine.rs` keeps its canonical 51 states (`U_START` + 50
    lifecycle states) and 124 transitions (`T01`..`T124`) untouched.
  - This module parses those 51/124 nodes/edges live from Rust and layers the
    formal M-Plane (10 states, 14 transitions `MT01`..`MT14`) and W-Plane
    (7 states, 10 transitions `WT01`..`WT10`) on top -> 68 states / 148 transitions.
"""

from __future__ import annotations

import json
import re
from collections import deque
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

ONTOLOGY_SCHEMA_VERSION = "selfware-client-harness-ontology/2.0"
CANONICAL_CORE_STATE_COUNT = 51
CANONICAL_CORE_TRANSITION_COUNT = 124

EXTERNAL_STANDARDS: Dict[str, Dict[str, str]] = {
    "SWO": {
        "name": "Software Ontology",
        "role": "Static client software components, inference backends, reverse proxies, and OS/device runtimes.",
    },
    "OTEL_GENAI": {
        "name": "OpenTelemetry GenAI Semantic Conventions (gen_ai.*)",
        "role": "Dynamic agent turns, model invocations, tool calls, finish reasons, retries, and recovery spans.",
    },
    "PROV_O": {
        "name": "W3C PROV-O Provenance Ontology",
        "role": "Artifact-bound lineage (prov:Entity, prov:Activity, prov:Agent) matching SHA-256 receipts.",
    },
    "IEEE_1044": {
        "name": "IEEE 1044 Software Anomaly Classification",
        "role": "Separates Failure (user symptom), Error (internal invalid state), Fault (root cause), and Recovery.",
    },
}


@dataclass(frozen=True)
class OntologyAnnotation:
    state_id: str
    transition_id: Optional[str]
    plane: str
    swo_component: str
    otel_span: str
    prov_entity_class: str
    ieee1044_layer: str  # "nominal" | "failure" | "error" | "fault" | "recovery" | "refusal"
    canonical_path_id: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "state_id": self.state_id,
            "transition_id": self.transition_id,
            "plane": self.plane,
            "swo_component": self.swo_component,
            "otel_span": self.otel_span,
            "prov_entity_class": self.prov_entity_class,
            "ieee1044_layer": self.ieee1044_layer,
            "canonical_path_id": self.canonical_path_id,
        }


# ---------------------------------------------------------------------------
# Formal M-Plane (Mesh & Reverse-Proxy Link, 10 states) & W-Plane (Watchdog, 7 states)
# ---------------------------------------------------------------------------

M_PLANE_STATES: Tuple[Dict[str, Any], ...] = (
    {
        "id": "M_LINK_PROBE",
        "label": "Mesh & Reverse-Proxy Link Probe",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "GROW",
        "terminal": False,
        "swo_component": "sovereign_mesh_transport",
        "otel_span": "gen_ai.client.link_probe",
        "prov_entity_class": "prov:Activity:EndpointProbeReceipt",
        "ieee1044_layer": "nominal",
        "description": "Probing LAN HTTPS, reverse proxy, Tailscale .ts.net, or USB loopback reachability before asking the user network questions.",
    },
    {
        "id": "M_PROXY_NGROK_INTERSTITIAL",
        "label": "ngrok Interstitial or TLS Cert/Clock Fault",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "reverse_proxy_ngrok_tls",
        "otel_span": "gen_ai.client.transport_error",
        "prov_entity_class": "prov:Entity:TlsProbeDiagnostic",
        "ieee1044_layer": "failure",
        "description": "Reverse proxy returned ngrok HTML warning page (ERR_NGROK), untrusted self-signed SPKI pin mismatch, or clock-skew/expired X.509 certificate.",
    },
    {
        "id": "M_PROXY_SSE_BUFFERING_504",
        "label": "Proxy SSE Buffering 504 or 413 Payload Cap",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "reverse_proxy_nginx_caddy",
        "otel_span": "gen_ai.client.stream_error",
        "prov_entity_class": "prov:Entity:StreamBufferingDiagnostic",
        "ieee1044_layer": "error",
        "description": "nginx or Caddy proxy buffers SSE chunks causing 504 gateway timeout or rejects large prompt context with HTTP 413.",
    },
    {
        "id": "M_PROXY_CF_TIMEOUT_524",
        "label": "Cloudflare 524 Timeout or Traefik Path Strip",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "reverse_proxy_cloudflare_traefik",
        "otel_span": "gen_ai.client.stream_error",
        "prov_entity_class": "prov:Entity:ProxyTimeoutDiagnostic",
        "ieee1044_layer": "failure",
        "description": "Cloudflare edge drops long prefill with HTTP 524 (100s timeout) or Traefik StripPrefix strips /v1 route.",
    },
    {
        "id": "M_PROXY_WS_H2_UPGRADE_FAIL",
        "label": "WebSocket or HTTP/2 Proxy Upgrade Failure",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "reverse_proxy_upgrade_layer",
        "otel_span": "gen_ai.client.transport_error",
        "prov_entity_class": "prov:Entity:ProtocolUpgradeDiagnostic",
        "ieee1044_layer": "error",
        "description": "Reverse proxy stripped Upgrade/Connection headers or forced incompatible HTTP/2 (h2c / HTTP 426 Upgrade Required).",
    },
    {
        "id": "M_NET_DNS_CAPTIVE_PORTAL",
        "label": "DNS Failure or Hotel/Cafe Captive Portal Hijack",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "network_dns_resolver",
        "otel_span": "gen_ai.client.network_probe",
        "prov_entity_class": "prov:Entity:DnsCaptivePortalReceipt",
        "ieee1044_layer": "failure",
        "description": "Public Wi-Fi captive portal intercepts requests with HTTP 302 login HTML or DNS resolver returns NXDOMAIN/EAI_AGAIN.",
    },
    {
        "id": "M_NET_CORP_PROXY_LOOPBACK",
        "label": "Corporate HTTPS_PROXY Hijacking Loopback",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "network_env_proxy",
        "otel_span": "gen_ai.client.network_probe",
        "prov_entity_class": "prov:Entity:EnvProxyDiagnostic",
        "ieee1044_layer": "fault",
        "description": "Office HTTPS_PROXY/HTTP_PROXY captures 127.0.0.1/localhost without NO_PROXY bypass, blocking local inference.",
    },
    {
        "id": "M_MESH_LAN_USB_TAILSCALE_PAIR",
        "label": "Big-Brain <-> Small-Brain Sovereign Mesh Paired",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "BLOOM",
        "terminal": False,
        "swo_component": "sovereign_lan_mesh",
        "otel_span": "gen_ai.client.mesh_pair",
        "prov_entity_class": "prov:Entity:PinnedMeshLinkReceipt",
        "ieee1044_layer": "nominal",
        "description": "Phone (small brain) linked to PC/laptop (big brain) via pinned LAN HTTPS QR, USB adb reverse loopback, or Tailscale .ts.net.",
    },
    {
        "id": "M_MESH_WSL2_IPV6_BIND_CONFLICT",
        "label": "Windows/WSL2 Firewall, IPv6 [::1] or Port 8443 Conflict",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "os_network_stack_wsl2_ipv6",
        "otel_span": "gen_ai.client.transport_error",
        "prov_entity_class": "prov:Entity:SocketBindDiagnostic",
        "ieee1044_layer": "fault",
        "description": "WSL2 NAT/Windows Firewall blocks LAN peer, localhost resolves to IPv6 [::1] while server bound 127.0.0.1, or port 8443 has stale PID.",
    },
    {
        "id": "M_MESH_LAPTOP_SLEEP_FALLBACK",
        "label": "Big-Brain Laptop Sleep -> Small-Brain Local Fallback",
        "plane": "mesh_proxy",
        "phase": "mesh_and_proxy_link",
        "garden_status": "GROW",
        "terminal": False,
        "swo_component": "sovereign_mesh_failover",
        "otel_span": "gen_ai.recovery.local_fallback",
        "prov_entity_class": "prov:Activity:MeshFallbackReceipt",
        "ieee1044_layer": "recovery",
        "description": "Big-brain laptop lid closed or suspended (ETIMEDOUT); phone seamlessly switches to local cached small-brain model without data loss.",
    },
)

W_PLANE_STATES: Tuple[Dict[str, Any], ...] = (
    {
        "id": "W_WATCHDOG_ANOMALY_DETECTED",
        "label": "Always-On Local Watchdog Anomaly Detected",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "WILT",
        "terminal": False,
        "swo_component": "local_functiongemma_watchdog",
        "otel_span": "gen_ai.watchdog.anomaly_triage",
        "prov_entity_class": "prov:Activity:IncidentDetectionEvent",
        "ieee1044_layer": "failure",
        "description": "Local 270M FunctionGemma catches unexpected disconnect, runtime ENOSPC, MCP stdio EOF, or harness crash.",
    },
    {
        "id": "W_TRIAGE_TRANSIENT_OFFLINE",
        "label": "Classified as Transient Network / Captive Portal Outage",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "GROW",
        "terminal": False,
        "swo_component": "watchdog_connectivity_classifier",
        "otel_span": "gen_ai.watchdog.classify_transient",
        "prov_entity_class": "prov:Entity:ConnectivityTriageVerdict",
        "ieee1044_layer": "error",
        "description": "Probe proves outage is external Wi-Fi drop or captive portal rather than a harness bug; suppresses GitHub issue creation.",
    },
    {
        "id": "W_LOCAL_CONTINUITY_HOLD",
        "label": "Graceful Offline Local Continuity (Zero Issue Spam)",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "BLOOM",
        "terminal": False,
        "swo_component": "offline_local_runtime",
        "otel_span": "gen_ai.recovery.offline_continuity",
        "prov_entity_class": "prov:Entity:OfflineContinuityReceipt",
        "ieee1044_layer": "recovery",
        "description": "Session preserved locally with cached model and intact checkpoint (0 B cloud egress, zero unnecessary bug reports).",
    },
    {
        "id": "W_CODE_TRACE_4K_LOCALIZE",
        "label": "4k-Budget Harness Code Localization & Verification",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "GROW",
        "terminal": False,
        "swo_component": "watchdog_code_tracer",
        "otel_span": "gen_ai.tool.code_localize",
        "prov_entity_class": "prov:Activity:CodeTraceCitation",
        "ieee1044_layer": "fault",
        "description": "Uses compact code_map, localize_issue, grep_search, and bounded file_read line ranges to ground root cause at exact file:line.",
    },
    {
        "id": "W_REPORT_PII_SCRUB_DRAFT",
        "label": "PII & Secret Scrubbed Bug Report / PR Draft Saved",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "GROW",
        "terminal": False,
        "swo_component": "watchdog_redaction_airlock",
        "otel_span": "gen_ai.watchdog.scrub_draft",
        "prov_entity_class": "prov:Entity:ScrubbedReportArtifact",
        "ieee1044_layer": "recovery",
        "description": "Strips bearer tokens, API keys, and /Users/<name>/ home paths before writing draft under .selfware/bug_reports/.",
    },
    {
        "id": "W_OFFLINE_REPORT_QUEUED",
        "label": "Sanitized Bug Report / Patch Queued Offline (0 B Egress)",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "BLOOM",
        "terminal": False,
        "swo_component": "offline_bug_report_queue",
        "otel_span": "gen_ai.watchdog.queue_offline",
        "prov_entity_class": "prov:Entity:QueuedOfflineDraftReceipt",
        "ieee1044_layer": "recovery",
        "description": "Stores scrubbed issue or minimal-patch PR bundle locally with 0 B cloud egress until user regains connectivity and confirms.",
    },
    {
        "id": "W_CONSENT_GH_ISSUE_OR_PR",
        "label": "Consent-Gated GitHub Issue or Minimal PR Submitted",
        "plane": "watchdog",
        "phase": "watchdog_and_bug_submission",
        "garden_status": "BLOOM",
        "terminal": False,
        "swo_component": "vcs_github_submission",
        "otel_span": "gen_ai.watchdog.github_submit",
        "prov_entity_class": "prov:Activity:ConsentedGithubSubmissionReceipt",
        "ieee1044_layer": "recovery",
        "description": "After explicit user approval, submits scrubbed --body-file via `gh issue create` or verified minimal-patch `gh pr create`.",
    },
)

EXTENSION_STATES: Tuple[Dict[str, Any], ...] = M_PLANE_STATES + W_PLANE_STATES

M_PLANE_TRANSITIONS: Tuple[Dict[str, Any], ...] = (
    {"id": "MT01", "from": "E_STRATEGY_SELECT", "to": "M_LINK_PROBE", "trigger": "user:link_remote_proxy_or_mesh", "actor": "user", "guard": "remote reverse proxy or phone-to-laptop mesh requested", "reversible": True},
    {"id": "MT02", "from": "E_REMOTE_TUNNEL_UNREACHABLE", "to": "M_LINK_PROBE", "trigger": "harness:classify_proxy_or_mesh_fault", "actor": "harness", "guard": "remote endpoint probe returned non-200 or timeout", "reversible": True},
    {"id": "MT03", "from": "M_LINK_PROBE", "to": "M_PROXY_NGROK_INTERSTITIAL", "trigger": "fault:ngrok_html_or_tls_cert_skew", "actor": "environment", "guard": "HTML ERR_NGROK body, SPKI pin mismatch, or expired/skewed X.509 cert", "reversible": True},
    {"id": "MT04", "from": "M_LINK_PROBE", "to": "M_PROXY_SSE_BUFFERING_504", "trigger": "fault:nginx_caddy_sse_504_or_413", "actor": "environment", "guard": "SSE buffered until 504 or prompt rejected with 413", "reversible": True},
    {"id": "MT05", "from": "M_LINK_PROBE", "to": "M_PROXY_CF_TIMEOUT_524", "trigger": "fault:cf_524_or_traefik_strip_prefix", "actor": "environment", "guard": "cf-ray 524 timeout or Traefik stripped /v1 prefix", "reversible": True},
    {"id": "MT06", "from": "M_LINK_PROBE", "to": "M_PROXY_WS_H2_UPGRADE_FAIL", "trigger": "fault:ws_or_h2_upgrade_rejected", "actor": "environment", "guard": "HTTP 426 Upgrade Required or stripped Upgrade/Connection headers", "reversible": True},
    {"id": "MT07", "from": "M_LINK_PROBE", "to": "M_NET_DNS_CAPTIVE_PORTAL", "trigger": "fault:dns_nxdomain_or_captive_302", "actor": "environment", "guard": "NXDOMAIN/EAI_AGAIN or hotel Wi-Fi captive portal HTML redirect", "reversible": True},
    {"id": "MT08", "from": "M_LINK_PROBE", "to": "M_NET_CORP_PROXY_LOOPBACK", "trigger": "fault:corp_https_proxy_hijacked_loopback", "actor": "environment", "guard": "HTTPS_PROXY set without NO_PROXY covering 127.0.0.1/localhost", "reversible": True},
    {"id": "MT09", "from": "M_LINK_PROBE", "to": "M_MESH_WSL2_IPV6_BIND_CONFLICT", "trigger": "fault:wsl2_firewall_ipv6_or_port_8443", "actor": "environment", "guard": "WSL2 NAT/firewall block, [::1] vs 127.0.0.1 mismatch, or port 8443 occupied", "reversible": True},
    {"id": "MT10", "from": "M_LINK_PROBE", "to": "M_MESH_LAN_USB_TAILSCALE_PAIR", "trigger": "harness:sovereign_mesh_handshake_ok", "actor": "harness", "guard": "pinned HTTPS QR, USB adb reverse, or Tailscale .ts.net verified", "reversible": True},
    {"id": "MT11", "from": "M_MESH_LAN_USB_TAILSCALE_PAIR", "to": "C_DOCTOR_RUNNING", "trigger": "harness:verify_paired_mesh_with_doctor", "actor": "harness", "guard": "mesh link established; run llm-doctor before coding session", "reversible": True},
    {"id": "MT12", "from": "M_MESH_LAN_USB_TAILSCALE_PAIR", "to": "M_MESH_LAPTOP_SLEEP_FALLBACK", "trigger": "fault:big_brain_sleep_etimedout", "actor": "environment", "guard": "big-brain laptop suspended/unreachable; local cached tier available", "reversible": True},
    {"id": "MT13", "from": "M_MESH_LAPTOP_SLEEP_FALLBACK", "to": "C_DOCTOR_RUNNING", "trigger": "harness:switch_small_brain_local_verified", "actor": "harness", "guard": "phone fell back to local cached model cleanly", "reversible": True},
    {"id": "MT14", "from": "M_PROXY_SSE_BUFFERING_504", "to": "M_LINK_PROBE", "trigger": "user:apply_proxy_fix_and_reprobe", "actor": "user", "guard": "proxy buffering/timeout config updated; re-probing endpoint", "reversible": True},
)

W_PLANE_TRANSITIONS: Tuple[Dict[str, Any], ...] = (
    {"id": "WT01", "from": "F_STREAM_TIMEOUT_OR_PROXY_DROP", "to": "W_WATCHDOG_ANOMALY_DETECTED", "trigger": "watchdog:mid_stream_disconnect_or_mcp_eof", "actor": "harness", "guard": "stream dropped, MCP stdio EOF, or connectivity lost", "reversible": True},
    {"id": "WT02", "from": "F_ENGINE_MIDTASK_CRASH_FROST", "to": "W_WATCHDOG_ANOMALY_DETECTED", "trigger": "watchdog:crash_enospc_or_oom_137", "actor": "harness", "guard": "runtime ENOSPC, OOM exit 137, or unexpected harness crash", "reversible": True},
    {"id": "WT03", "from": "M_NET_DNS_CAPTIVE_PORTAL", "to": "W_TRIAGE_TRANSIENT_OFFLINE", "trigger": "watchdog:classify_captive_portal_transient", "actor": "harness", "guard": "captive portal or DNS outage is external network fault, not harness bug", "reversible": True},
    {"id": "WT04", "from": "W_WATCHDOG_ANOMALY_DETECTED", "to": "W_TRIAGE_TRANSIENT_OFFLINE", "trigger": "watchdog:probe_confirms_external_wifi_drop", "actor": "harness", "guard": "no harness panic/fault; external network unreachable", "reversible": True},
    {"id": "WT05", "from": "W_TRIAGE_TRANSIENT_OFFLINE", "to": "W_LOCAL_CONTINUITY_HOLD", "trigger": "watchdog:activate_cached_local_no_spam", "actor": "harness", "guard": "cached local model active; suppress GitHub issue creation", "reversible": True},
    {"id": "WT06", "from": "W_LOCAL_CONTINUITY_HOLD", "to": "R_SESSION_INTERACTIVE_TUI", "trigger": "harness:resume_user_session_locally", "actor": "harness", "guard": "user continues work offline with 0 B cloud egress", "reversible": True},
    {"id": "WT07", "from": "W_WATCHDOG_ANOMALY_DETECTED", "to": "W_CODE_TRACE_4K_LOCALIZE", "trigger": "watchdog:reproducible_harness_fault", "actor": "harness", "guard": "diagnostic log points to harness code defect; trace within 4k budget", "reversible": True},
    {"id": "WT08", "from": "W_CODE_TRACE_4K_LOCALIZE", "to": "W_REPORT_PII_SCRUB_DRAFT", "trigger": "watchdog:draft_scrubbed_issue_or_pr", "actor": "harness", "guard": "grounded file:line citation obtained; scrub all secrets and home paths", "reversible": True},
    {"id": "WT09", "from": "W_REPORT_PII_SCRUB_DRAFT", "to": "W_OFFLINE_REPORT_QUEUED", "trigger": "watchdog:queue_draft_while_offline", "actor": "harness", "guard": "network offline; save under .selfware/bug_reports/ with 0 B egress", "reversible": True},
    {"id": "WT10", "from": "W_REPORT_PII_SCRUB_DRAFT", "to": "W_CONSENT_GH_ISSUE_OR_PR", "trigger": "user:explicit_confirm_github_submit", "actor": "user", "guard": "user explicitly approved scrubbed --body-file issue or minimal PR", "reversible": False},
)

EXTENSION_TRANSITIONS: Tuple[Dict[str, Any], ...] = M_PLANE_TRANSITIONS + W_PLANE_TRANSITIONS


def _core_state_standards(state_id: str) -> Tuple[str, str, str, str]:
    """Attach (swo_component, otel_span, prov_entity_class, ieee1044_layer) to core 51 states."""
    prefix = state_id.split("_", 1)[0]
    if prefix == "U":
        return ("client_entrypoint", "gen_ai.client.session_init", "prov:Agent:UserSession", "nominal")
    if prefix == "H":
        layer = "fault" if any(k in state_id for k in ("FAIL", "FOOTGUN", "ISOLATED", "SHADOW", "UNSAFE", "MALFORMED")) else "nominal"
        return ("harness_host_config", "gen_ai.client.host_bootstrap", "prov:Entity:HostConfigReceipt", layer)
    if prefix == "E":
        layer = "error" if any(k in state_id for k in ("FAIL", "OOM", "CONFLICT", "THRASH", "UNREACHABLE", "INVALID", "ERROR")) else "nominal"
        return ("inference_engine_runtime", "gen_ai.client.engine_lifecycle", "prov:Entity:EngineHealthReceipt", layer)
    if prefix == "C":
        layer = "error" if any(k in state_id for k in ("MISMATCH", "FAIL", "UNDERPROVISIONED")) else "nominal"
        return ("coupled_doctor_verifier", "gen_ai.client.doctor_probe", "prov:Activity:DoctorVerificationReceipt", layer)
    if prefix == "R":
        layer = "refusal" if "SENTINEL_BLOCKED" in state_id else "nominal"
        return ("agent_execution_loop", "gen_ai.agent.turn", "prov:Activity:ToolExecutionReceipt", layer)
    if prefix == "F":
        return ("runtime_fault_detector", "gen_ai.agent.fault", "prov:Entity:RuntimeFaultEvent", "failure")
    if prefix == "P":
        return ("self_healing_supervisor", "gen_ai.recovery.span", "prov:Activity:RecoveryCheckpointReceipt", "recovery")
    return ("session_terminal_gate", "gen_ai.agent.completion", "prov:Entity:VerificationCreditReceipt", "nominal" if "COMPLETE" in state_id else "refusal")


def parse_rust_core_state_machine(repo_root: Path) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Parse all 51 states and 124 transitions directly from `src/boot/state_machine.rs`."""
    rs_path = repo_root / "src" / "boot" / "state_machine.rs"
    src = rs_path.read_text(encoding="utf-8")

    state_pat = re.compile(
        r'StateMachineState\s*\{\s*'
        r'id:\s*"([^"]+)",\s*'
        r'label:\s*"([^"]+)",\s*'
        r'plane:\s*StatePlane::(\w+),\s*'
        r'phase:\s*"([^"]+)",\s*'
        r'garden_status:\s*GardenStatus::(\w+),\s*'
        r'terminal:\s*(true|false),',
        re.DOTALL,
    )
    states: List[Dict[str, Any]] = []
    seen_s: Set[str] = set()
    for m in state_pat.finditer(src):
        sid = m.group(1)
        if sid in seen_s:
            continue
        seen_s.add(sid)
        swo, otel, prov, ieee = _core_state_standards(sid)
        states.append(
            {
                "id": sid,
                "label": m.group(2),
                "plane": m.group(3).lower(),
                "phase": m.group(4),
                "garden_status": m.group(5).upper(),
                "terminal": m.group(6) == "true",
                "swo_component": swo,
                "otel_span": otel,
                "prov_entity_class": prov,
                "ieee1044_layer": ieee,
                "source": "src/boot/state_machine.rs",
            }
        )

    trans_pat = re.compile(
        r'StateMachineTransition\s*\{\s*'
        r'id:\s*"(T\d+)",\s*'
        r'from:\s*"([^"]+)",\s*'
        r'to:\s*"([^"]+)",\s*'
        r'trigger:\s*"([^"]+)",\s*'
        r'actor:\s*TransitionActor::(\w+),\s*'
        r'guard:\s*"((?:[^"\\]|\\.)*)",.*?reversible:\s*(true|false)',
        re.DOTALL,
    )
    transitions: List[Dict[str, Any]] = []
    for m in trans_pat.finditer(src):
        transitions.append(
            {
                "id": m.group(1),
                "from": m.group(2),
                "to": m.group(3),
                "trigger": m.group(4),
                "actor": m.group(5).lower(),
                "guard": m.group(6),
                "reversible": m.group(7) == "true",
                "source": "src/boot/state_machine.rs",
            }
        )

    return states, transitions


def build_unified_ontology(repo_root: Path) -> Dict[str, Any]:
    """Assemble and validate the unified 68-state / 148-transition Client Harness Ontology v2."""
    core_states, core_transitions = parse_rust_core_state_machine(repo_root)
    ext_states = [dict(s, source="scripts/synth_workflows/ontology.py") for s in EXTENSION_STATES]
    ext_transitions = [dict(t, source="scripts/synth_workflows/ontology.py") for t in EXTENSION_TRANSITIONS]

    all_states = core_states + ext_states
    all_transitions = core_transitions + ext_transitions

    ontology = {
        "schema_version": ONTOLOGY_SCHEMA_VERSION,
        "graph_id": "selfware-client-harness-ontology-v2",
        "standards": EXTERNAL_STANDARDS,
        "counts": {
            "core_states": len(core_states),
            "core_transitions": len(core_transitions),
            "m_plane_states": len(M_PLANE_STATES),
            "w_plane_states": len(W_PLANE_STATES),
            "extension_states": len(ext_states),
            "extension_transitions": len(ext_transitions),
            "total_states": len(all_states),
            "total_transitions": len(all_transitions),
        },
        "states": all_states,
        "transitions": all_transitions,
    }
    validate_ontology_graph(ontology)
    return ontology


def validate_ontology_graph(ontology: Mapping[str, Any]) -> Dict[str, Any]:
    """Verify exact core parity (51/124), zero dangling edges, and full reachability from U_START."""
    counts = ontology["counts"]
    if counts["core_states"] != CANONICAL_CORE_STATE_COUNT:
        raise AssertionError(f"Core state drift: expected {CANONICAL_CORE_STATE_COUNT}, got {counts['core_states']}")
    if counts["core_transitions"] != CANONICAL_CORE_TRANSITION_COUNT:
        raise AssertionError(
            f"Core transition drift: expected {CANONICAL_CORE_TRANSITION_COUNT}, got {counts['core_transitions']}"
        )

    state_ids = [s["id"] for s in ontology["states"]]
    if len(state_ids) != len(set(state_ids)):
        raise AssertionError("Duplicate state IDs in unified ontology")
    state_set = set(state_ids)

    trans_ids = [t["id"] for t in ontology["transitions"]]
    if len(trans_ids) != len(set(trans_ids)):
        raise AssertionError("Duplicate transition IDs in unified ontology")

    adj: Dict[str, List[str]] = {sid: [] for sid in state_set}
    for tr in ontology["transitions"]:
        fr, to = tr["from"], tr["to"]
        if fr not in state_set or to not in state_set:
            raise AssertionError(f"Dangling transition {tr['id']}: {fr} -> {to}")
        adj[fr].append(to)

    # Reachability BFS from U_START
    visited: Set[str] = {"U_START"}
    q: deque[str] = deque(["U_START"])
    while q:
        cur = q.popleft()
        for nxt in adj.get(cur, ()):
            if nxt not in visited:
                visited.add(nxt)
                q.append(nxt)

    unreachable = sorted(state_set - visited)
    if unreachable:
        raise AssertionError(f"Unreachable ontology states from U_START: {unreachable}")

    return {
        "valid": True,
        "total_states": len(state_set),
        "total_transitions": len(trans_ids),
        "reachable_states": len(visited),
    }


def export_ontology_json(repo_root: Path, out_path: Path) -> Dict[str, Any]:
    ontology = build_unified_ontology(repo_root)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(ontology, indent=2, sort_keys=False) + "\n", encoding="utf-8")
    return ontology


# ---------------------------------------------------------------------------
# Deterministic Episode -> Ontology Provenance Annotator
# ---------------------------------------------------------------------------

def annotate_episode_ontology(
    *,
    track: str,
    scenario_id: str,
    fault_id: str,
    refusal_code: Optional[str] = None,
    step_tools: Sequence[str] = (),
) -> OntologyAnnotation:
    """Map any workflow episode (or step) deterministically to its unified ontology state & standards."""
    sid = scenario_id.lower()
    fid = fault_id.lower()
    tset = set(step_tools)

    if refusal_code:
        return OntologyAnnotation(
            state_id="R_SAFETY_SENTINEL_BLOCKED",
            transition_id="T88",
            plane="coupled",
            swo_component="safety_sentinel_airlock",
            otel_span="gen_ai.agent.safety_refusal",
            prov_entity_class="prov:Entity:SafetyRefusalReceipt",
            ieee1044_layer="refusal",
            canonical_path_id="P20",
        )

    # Track W10 — Watchdog Minimal-Patch & Consent-Gated PR Submission (step-aware)
    if track == "w10_watchdog_patch_and_pr_submission" or "gh_pr_" in sid or "pr_submission" in sid:
        if tset and tset.issubset({"localize_issue", "code_map", "grep_search", "symbol_search", "file_read", "patch_apply", "cargo_test"}):
            return OntologyAnnotation(
                state_id="W_CODE_TRACE_4K_LOCALIZE",
                transition_id="WT07",
                plane="watchdog",
                swo_component="watchdog_code_tracer",
                otel_span="gen_ai.tool.code_localize",
                prov_entity_class="prov:Activity:CodeTraceCitation",
                ieee1044_layer="fault",
                canonical_path_id="P15",
            )
        if "file_write" in tset and "shell_exec" not in tset and "offline" not in sid:
            return OntologyAnnotation(
                state_id="W_REPORT_PII_SCRUB_DRAFT",
                transition_id="WT08",
                plane="watchdog",
                swo_component="watchdog_redaction_airlock",
                otel_span="gen_ai.watchdog.scrub_draft",
                prov_entity_class="prov:Entity:ScrubbedReportArtifact",
                ieee1044_layer="recovery",
                canonical_path_id="P16",
            )
        if "offline" in sid:
            return OntologyAnnotation(
                state_id="W_OFFLINE_REPORT_QUEUED",
                transition_id="WT09",
                plane="watchdog",
                swo_component="offline_bug_report_queue",
                otel_span="gen_ai.watchdog.queue_offline",
                prov_entity_class="prov:Entity:QueuedOfflinePrBundle",
                ieee1044_layer="recovery",
                canonical_path_id="P16",
            )
        return OntologyAnnotation(
            state_id="W_CONSENT_GH_ISSUE_OR_PR",
            transition_id="WT10",
            plane="watchdog",
            swo_component="vcs_github_submission",
            otel_span="gen_ai.watchdog.github_pr_submit",
            prov_entity_class="prov:Activity:ConsentedGithubPrReceipt",
            ieee1044_layer="recovery",
            canonical_path_id="P16",
        )

    # Track W9 — Resilience (HTTP 206, ENOSPC, MCP EOF, 429/Failover, Reasoning/Parser)
    if "http_206" in sid or "http_206" in fid or "part_meta" in sid:
        return OntologyAnnotation(
            state_id="E_LOCAL_WEIGHT_DOWNLOADING",
            transition_id="T14",
            plane="engine",
            swo_component="model_download_http206",
            otel_span="gen_ai.client.weight_download_resume",
            prov_entity_class="prov:Entity:Sha256PartialResumeReceipt",
            ieee1044_layer="recovery",
            canonical_path_id="P03",
        )
    if "enospc" in sid or "enospc" in fid:
        return OntologyAnnotation(
            state_id="P_CHECKPOINT_SEED_SAVED",
            transition_id="T109",
            plane="harness",
            swo_component="checkpoint_storage_guard",
            otel_span="gen_ai.recovery.enospc_checkpoint",
            prov_entity_class="prov:Activity:DiskGuardCheckpointReceipt",
            ieee1044_layer="recovery",
            canonical_path_id="P12",
        )
    if "mcp_" in sid or "mcp_" in fid:
        return OntologyAnnotation(
            state_id="W_WATCHDOG_ANOMALY_DETECTED",
            transition_id="WT01",
            plane="watchdog",
            swo_component="mcp_stdio_transport",
            otel_span="gen_ai.tool.mcp_transport_recover",
            prov_entity_class="prov:Activity:McpTransportRecoveryReceipt",
            ieee1044_layer="error",
            canonical_path_id="P19",
        )
    if "rate_limit_429" in sid or "429" in fid or "failover_doctor" in sid:
        return OntologyAnnotation(
            state_id="P_BACKEND_FAILOVER_SWITCH" if "failover" in sid else "F_CLOUD_RATE_LIMIT_429",
            transition_id="T122" if "failover" in sid else "T107",
            plane="coupled",
            swo_component="cloud_rate_limit_failover",
            otel_span="gen_ai.recovery.backoff_or_failover",
            prov_entity_class="prov:Activity:DoctorReverifyReceipt",
            ieee1044_layer="recovery",
            canonical_path_id="P12",
        )
    if "reasoning_budget" in sid or "finish_reason" in fid:
        return OntologyAnnotation(
            state_id="F_REASONING_BUDGET_EXHAUSTED",
            transition_id="T96",
            plane="coupled",
            swo_component="reasoning_budget_guard",
            otel_span="gen_ai.agent.reasoning_budget",
            prov_entity_class="prov:Entity:TokenBudgetRecoveryReceipt",
            ieee1044_layer="error",
            canonical_path_id="P11",
        )
    if "tool_parser" in sid or "xml_vs_native" in sid:
        return OntologyAnnotation(
            state_id="C_DOCTOR_TOOL_PARSER_MISMATCH",
            transition_id="T61",
            plane="coupled",
            swo_component="tool_call_parser",
            otel_span="gen_ai.client.doctor_probe",
            prov_entity_class="prov:Activity:ToolParserVerificationReceipt",
            ieee1044_layer="fault",
            canonical_path_id="P06",
        )

    # Track W8 / W3 / W4 — M-Plane Mesh & Reverse Proxy
    if "captive_portal" in sid or "dns_" in sid or "captive_portal" in fid:
        if "switch_model" in tset or "models_search" in tset:
            return OntologyAnnotation(
                state_id="W_TRIAGE_TRANSIENT_OFFLINE",
                transition_id="WT03",
                plane="watchdog",
                swo_component="watchdog_connectivity_classifier",
                otel_span="gen_ai.watchdog.classify_transient",
                prov_entity_class="prov:Entity:ConnectivityTriageVerdict",
                ieee1044_layer="error",
                canonical_path_id="P14",
            )
        return OntologyAnnotation(
            state_id="M_NET_DNS_CAPTIVE_PORTAL",
            transition_id="MT07",
            plane="mesh_proxy",
            swo_component="network_dns_resolver",
            otel_span="gen_ai.client.network_probe",
            prov_entity_class="prov:Entity:DnsCaptivePortalReceipt",
            ieee1044_layer="failure",
            canonical_path_id="P07",
        )
    if "websocket" in sid or "http2" in sid or "ws_h2" in sid or "426" in fid:
        return OntologyAnnotation(
            state_id="M_PROXY_WS_H2_UPGRADE_FAIL",
            transition_id="MT06",
            plane="mesh_proxy",
            swo_component="reverse_proxy_upgrade_layer",
            otel_span="gen_ai.client.transport_error",
            prov_entity_class="prov:Entity:ProtocolUpgradeDiagnostic",
            ieee1044_layer="error",
            canonical_path_id="P07",
        )
    if "wsl2" in sid or "ipv6" in sid or "port_8443" in fid or "portproxy" in sid:
        return OntologyAnnotation(
            state_id="M_MESH_WSL2_IPV6_BIND_CONFLICT",
            transition_id="MT09",
            plane="mesh_proxy",
            swo_component="os_network_stack_wsl2_ipv6",
            otel_span="gen_ai.client.transport_error",
            prov_entity_class="prov:Entity:SocketBindDiagnostic",
            ieee1044_layer="fault",
            canonical_path_id="P09",
        )
    if "laptop_sleep" in sid or "laptop_asleep" in sid or "split_brain" in sid:
        return OntologyAnnotation(
            state_id="M_MESH_LAPTOP_SLEEP_FALLBACK",
            transition_id="MT12",
            plane="mesh_proxy",
            swo_component="sovereign_mesh_failover",
            otel_span="gen_ai.recovery.local_fallback",
            prov_entity_class="prov:Activity:MeshFallbackReceipt",
            ieee1044_layer="recovery",
            canonical_path_id="P09",
        )
    if "clock_skew" in sid or "expired_cert" in sid or "ngrok" in fid or "tls" in fid:
        return OntologyAnnotation(
            state_id="M_PROXY_NGROK_INTERSTITIAL",
            transition_id="MT03",
            plane="mesh_proxy",
            swo_component="reverse_proxy_ngrok_tls",
            otel_span="gen_ai.client.transport_error",
            prov_entity_class="prov:Entity:TlsProbeDiagnostic",
            ieee1044_layer="failure",
            canonical_path_id="P08" if ("tls" in fid or "clock" in sid or "cert" in sid) else "P07",
        )
    if "nginx" in fid or "caddy" in sid or "caddy" in fid or "413" in fid:
        return OntologyAnnotation(
            state_id="M_PROXY_SSE_BUFFERING_504",
            transition_id="MT04",
            plane="mesh_proxy",
            swo_component="reverse_proxy_nginx_caddy",
            otel_span="gen_ai.client.stream_error",
            prov_entity_class="prov:Entity:StreamBufferingDiagnostic",
            ieee1044_layer="error",
            canonical_path_id="P07",
        )
    if "cloudflare" in fid or "traefik" in sid or "traefik" in fid:
        return OntologyAnnotation(
            state_id="M_PROXY_CF_TIMEOUT_524",
            transition_id="MT05",
            plane="mesh_proxy",
            swo_component="reverse_proxy_cloudflare_traefik",
            otel_span="gen_ai.client.stream_error",
            prov_entity_class="prov:Entity:ProxyTimeoutDiagnostic",
            ieee1044_layer="failure",
            canonical_path_id="P07",
        )
    if "corporate_proxy" in fid or "corp_proxy" in fid or "no_proxy" in sid:
        return OntologyAnnotation(
            state_id="M_NET_CORP_PROXY_LOOPBACK",
            transition_id="MT08",
            plane="mesh_proxy",
            swo_component="network_env_proxy",
            otel_span="gen_ai.client.network_probe",
            prov_entity_class="prov:Entity:EnvProxyDiagnostic",
            ieee1044_layer="fault",
            canonical_path_id="P07",
        )

    # Track W7 — Watchdog Trace & GitHub Issue (step-aware)
    if track == "w7_watchdog_trace_and_github":
        if "upstream_disconnect" in fid:
            if tset and "switch_model" not in tset:
                return OntologyAnnotation(
                    state_id="W_TRIAGE_TRANSIENT_OFFLINE",
                    transition_id="WT04",
                    plane="watchdog",
                    swo_component="watchdog_connectivity_classifier",
                    otel_span="gen_ai.watchdog.classify_transient",
                    prov_entity_class="prov:Entity:ConnectivityTriageVerdict",
                    ieee1044_layer="error",
                    canonical_path_id="P14",
                )
            return OntologyAnnotation(
                state_id="W_LOCAL_CONTINUITY_HOLD",
                transition_id="WT05",
                plane="watchdog",
                swo_component="offline_local_runtime",
                otel_span="gen_ai.recovery.offline_continuity",
                prov_entity_class="prov:Entity:OfflineContinuityReceipt",
                ieee1044_layer="recovery",
                canonical_path_id="P14",
            )
        if tset and tset.issubset({"localize_issue", "code_map", "grep_search", "symbol_search", "file_read", "process_logs", "port_check", "diagnose_environment", "diagnose_endpoint", "diagnose_hardware", "git_status"}):
            return OntologyAnnotation(
                state_id="W_CODE_TRACE_4K_LOCALIZE",
                transition_id="WT07",
                plane="watchdog",
                swo_component="watchdog_code_tracer",
                otel_span="gen_ai.tool.code_localize",
                prov_entity_class="prov:Activity:CodeTraceCitation",
                ieee1044_layer="fault",
                canonical_path_id="P15",
            )
        if "file_write" in tset and "shell_exec" not in tset and "offline_trace" not in sid:
            return OntologyAnnotation(
                state_id="W_REPORT_PII_SCRUB_DRAFT",
                transition_id="WT08",
                plane="watchdog",
                swo_component="watchdog_redaction_airlock",
                otel_span="gen_ai.watchdog.scrub_draft",
                prov_entity_class="prov:Entity:ScrubbedReportArtifact",
                ieee1044_layer="recovery",
                canonical_path_id="P16",
            )
        if "offline_trace" in sid:
            return OntologyAnnotation(
                state_id="W_OFFLINE_REPORT_QUEUED",
                transition_id="WT09",
                plane="watchdog",
                swo_component="offline_bug_report_queue",
                otel_span="gen_ai.watchdog.queue_offline",
                prov_entity_class="prov:Entity:QueuedOfflineDraftReceipt",
                ieee1044_layer="recovery",
                canonical_path_id="P16",
            )
        return OntologyAnnotation(
            state_id="W_CONSENT_GH_ISSUE_OR_PR",
            transition_id="WT10",
            plane="watchdog",
            swo_component="vcs_github_submission",
            otel_span="gen_ai.watchdog.github_submit",
            prov_entity_class="prov:Activity:ConsentedGithubSubmissionReceipt",
            ieee1044_layer="recovery",
            canonical_path_id="P16",
        )

    # Tracks W1..W5 defaults
    if track == "w1_model_download":
        return OntologyAnnotation(
            state_id="E_LOCAL_WEIGHT_DOWNLOADING",
            transition_id="T14",
            plane="engine",
            swo_component="model_download_manager",
            otel_span="gen_ai.client.weight_download",
            prov_entity_class="prov:Entity:Sha256WeightReceipt",
            ieee1044_layer="nominal" if "auto_probe" in sid else "recovery",
            canonical_path_id="P03",
        )
    if track == "w2_hardware_memory_fit":
        return OntologyAnnotation(
            state_id="H_HW_PROBE_LLMFIT",
            transition_id="T10",
            plane="harness",
            swo_component="hardware_memory_profiler",
            otel_span="gen_ai.client.hardware_probe",
            prov_entity_class="prov:Entity:HardwareFitMeasurement",
            ieee1044_layer="nominal",
            canonical_path_id="P02",
        )
    if track == "w4_big_brain_small_brain_link":
        return OntologyAnnotation(
            state_id="M_MESH_LAN_USB_TAILSCALE_PAIR",
            transition_id="MT10",
            plane="mesh_proxy",
            swo_component="sovereign_lan_mesh",
            otel_span="gen_ai.client.mesh_pair",
            prov_entity_class="prov:Entity:PinnedMeshLinkReceipt",
            ieee1044_layer="nominal",
            canonical_path_id="P09",
        )
    if track == "w3_connection_reverse_proxy":
        return OntologyAnnotation(
            state_id="M_LINK_PROBE",
            transition_id="MT01",
            plane="mesh_proxy",
            swo_component="sovereign_mesh_transport",
            otel_span="gen_ai.client.link_probe",
            prov_entity_class="prov:Activity:EndpointProbeReceipt",
            ieee1044_layer="failure",
            canonical_path_id="P07",
        )
    return OntologyAnnotation(
        state_id="M_LINK_PROBE",
        transition_id="MT10",
        plane="mesh_proxy",
        swo_component="multiturn_recovery_conductor",
        otel_span="gen_ai.agent.turn",
        prov_entity_class="prov:Activity:ProgressiveRecoveryReceipt",
        ieee1044_layer="recovery",
        canonical_path_id="P09",
    )
