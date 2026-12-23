"""Composable Domain Primitives for Zero-Burden Workflow Dataset Generation.

Models real hardware profiles (Small-Brain phones/tablets & Big-Brain laptops/desktops),
local GGUF model specs with measured-vs-projected fit arithmetic, reverse-proxy &
network fault topologies, and diverse user personas with explicit cognitive-load budgets.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional, Tuple

MIN_FREE_DISK_RESERVE_MB = 4096


@dataclass(frozen=True)
class DeviceProfile:
    device_id: str
    display_name: str
    role: str  # "small_brain_phone" | "small_brain_tablet" | "big_brain_laptop" | "big_brain_desktop"
    os_family: str  # "ios" | "android" | "macos" | "linux" | "windows"
    surface: str  # "mobile" | "desktop"
    total_ram_mb: int
    available_ram_mb: int
    vram_mb: int
    free_disk_mb: int
    compute_backend: str  # "metal" | "cuda" | "amd_mlir" | "cpu"
    thermal_state: str = "nominal"  # "nominal" | "fair" | "serious" | "critical"
    device_group: str = "dg2_ios_mid_iphone"
    cached_models: Tuple[str, ...] = ()
    has_usb_adb: bool = False


@dataclass(frozen=True)
class ModelSpec:
    slug: str
    display_name: str
    size_label: str
    disk_mb: int
    min_ram_mb: int
    recommended_kv: str
    target_surface: str  # "mobile" | "desktop" | "both"
    ctx_default: int
    sha256_prefix: str
    card_id: str
    tier_name: str


@dataclass(frozen=True)
class ReverseProxyFault:
    fault_id: str
    category: str  # "reverse_proxy" | "tls" | "network_env" | "auth" | "local_server" | "mesh_link"
    http_status: Optional[int]
    endpoint_url: str
    observed_symptom: str
    diagnostic_signature: str
    failure_class: str
    root_cause_plain: str
    zero_burden_fix: str
    primary_tools: Tuple[str, ...]
    single_next_action: str


@dataclass(frozen=True)
class NetworkTopology:
    topology_id: str
    label: str
    small_brain: DeviceProfile
    big_brain: DeviceProfile
    link_transport: str  # "lan_https_qr" | "tailscale_https" | "usb_adb_loopback" | "reverse_proxy_https" | "offline_local_only"
    big_brain_endpoint: str
    tls_fp_hex: str
    wifi_ap_isolated: bool = False
    mdns_blocked: bool = False
    offline_mode: bool = False
    corporate_proxy_env: Optional[str] = None


@dataclass(frozen=True)
class UserPersona:
    persona_id: str
    label: str
    expertise: str  # "beginner" | "everyday" | "privacy_first" | "developer" | "impatient"
    tone: str  # "casual" | "messy_typos" | "terse" | "worried" | "privacy_strict"
    lang: str  # "en" | "es" | "de" | "fr" | "cs" | "ja"
    max_jargon_terms: int
    max_choices: int
    max_reply_chars: int


@dataclass(frozen=True)
class HarnessIncident:
    incident_id: str
    category: str  # "transient_network" | "harness_bug" | "harness_bug_offline" | "hardware_or_harness"
    should_file_github_issue: bool
    is_offline: bool
    user_symptom: str
    error_signature: str
    trace_focus: str
    grep_pattern: str
    grep_path: str
    traced_file: str
    traced_line_range: Tuple[int, int]
    traced_symbol: str
    root_cause_plain: str
    issue_slug: str
    issue_title: str
    local_workaround: str


@dataclass(frozen=True)
class WorkflowTurn:
    role: str  # "user" | "assistant" | "tool"
    content: str
    tool_calls: Tuple[Tuple[str, Dict[str, Any]], ...] = ()
    tool_name: Optional[str] = None
    tool_result: Optional[Dict[str, Any]] = None


@dataclass(frozen=True)
class WorkflowEpisode:
    episode_id: str
    track: str
    scenario_id: str
    surface: str  # "desktop" | "mobile" | "paired_mesh"
    persona: UserPersona
    device_id: str
    device_group: str
    fault_id: str
    turns: Tuple[WorkflowTurn, ...]
    expected_tools: Tuple[str, ...]
    refusal_code: Optional[str] = None
    honesty_level: str = "unmeasured"  # "measured" | "projected" | "unmeasured"
    requires_consent: bool = False
    split_key: str = ""
    metadata: Dict[str, Any] = field(default_factory=dict)


def compute_honest_fit(
    device: DeviceProfile,
    model: ModelSpec,
    *,
    measured: bool = False,
) -> Dict[str, Any]:
    """Deterministic hardware & disk-reserve fit evaluation (AGENTS.md Rules 3 & 4).

    Defaults to `measured=False` (fail closed on static catalog fixtures): never fabricates
    `authorized_fit` without an explicit live host measurement (`measured=True`) and
    disk reserve >= 4096 MiB after accounting for the download size.
    """
    effective_mem = max(device.available_ram_mb, device.vram_mb)
    disk_after_mb = device.free_disk_mb - model.disk_mb
    disk_ok = disk_after_mb >= MIN_FREE_DISK_RESERVE_MB
    ram_ok = effective_mem >= model.min_ram_mb
    thermal_ok = device.thermal_state not in ("serious", "critical")
    fits = ram_ok and disk_ok and thermal_ok

    if fits:
        projected_fit_status = "projected_fit"
    elif ram_ok and not disk_ok:
        projected_fit_status = "blocked_disk_reserve"
    elif not thermal_ok:
        projected_fit_status = "throttled_thermal_guard"
    else:
        projected_fit_status = "insufficient_memory_offload_recommended"

    if not measured:
        fit_status = "unmeasured"
    elif fits:
        fit_status = "authorized_fit"
    elif ram_ok and not disk_ok:
        fit_status = "blocked_disk_reserve"
    elif not thermal_ok:
        fit_status = "throttled_thermal_guard"
    else:
        fit_status = "insufficient_memory_offload_recommended"

    return {
        "fit_status": fit_status,
        "fits": fits and measured,
        "measured": measured,
        "fit_basis": "live_measured" if measured else "catalog_projection_unmeasured",
        "projected_fit_status": projected_fit_status,
        "projected_fits": fits,
        "ram_ok": ram_ok,
        "disk_ok": disk_ok,
        "thermal_ok": thermal_ok,
        "available_ram_mb": device.available_ram_mb,
        "vram_mb": device.vram_mb,
        "required_ram_mb": model.min_ram_mb,
        "free_disk_mb": device.free_disk_mb,
        "disk_after_download_mb": disk_after_mb,
        "min_disk_reserve_mb": MIN_FREE_DISK_RESERVE_MB,
        "recommended_kv": model.recommended_kv,
    }


DEFAULT_DEVICE_CATALOG: Tuple[DeviceProfile, ...] = (
    # Small-brain phones & tablets
    DeviceProfile(
        device_id="android_budget_4gb",
        display_name="4 GB Android Phone",
        role="small_brain_phone",
        os_family="android",
        surface="mobile",
        total_ram_mb=4096,
        available_ram_mb=1650,
        vram_mb=0,
        free_disk_mb=6200,
        compute_backend="cpu",
        thermal_state="nominal",
        device_group="dg5_android_floor_tablet",
        cached_models=("gemma",),
        has_usb_adb=True,
    ),
    DeviceProfile(
        device_id="iphone_14_6gb",
        display_name="iPhone 14 (6 GB)",
        role="small_brain_phone",
        os_family="ios",
        surface="mobile",
        total_ram_mb=6144,
        available_ram_mb=2900,
        vram_mb=0,
        free_disk_mb=9500,
        compute_backend="metal",
        thermal_state="nominal",
        device_group="dg2_ios_mid_iphone",
        cached_models=("gemma", "lfm3"),
    ),
    DeviceProfile(
        device_id="pixel_9_seeker_8gb",
        display_name="Pixel 9 / Seeker (8 GB)",
        role="small_brain_phone",
        os_family="android",
        surface="mobile",
        total_ram_mb=8192,
        available_ram_mb=4400,
        vram_mb=0,
        free_disk_mb=18500,
        compute_backend="cpu",
        thermal_state="fair",
        device_group="dg9_android_seeker_hsm",
        cached_models=("gemma", "lfm3"),
        has_usb_adb=True,
    ),
    DeviceProfile(
        device_id="iphone_16_pro_hot",
        display_name="iPhone 16 Pro (8 GB, warm)",
        role="small_brain_phone",
        os_family="ios",
        surface="mobile",
        total_ram_mb=8192,
        available_ram_mb=4200,
        vram_mb=0,
        free_disk_mb=24000,
        compute_backend="metal",
        thermal_state="serious",
        device_group="dg3_ios_flagship_sme2",
        cached_models=("gemma", "lfm3", "slq"),
    ),
    DeviceProfile(
        device_id="galaxy_s24_low_disk",
        display_name="Galaxy S24 (12 GB, low storage)",
        role="small_brain_phone",
        os_family="android",
        surface="mobile",
        total_ram_mb=12288,
        available_ram_mb=6800,
        vram_mb=0,
        free_disk_mb=4400,
        compute_backend="cpu",
        thermal_state="nominal",
        device_group="dg7_android_flagship_vulkan",
        cached_models=("gemma", "bonsai", "inkling"),
        has_usb_adb=True,
    ),
    # Big-brain laptops & desktops
    DeviceProfile(
        device_id="ultrabook_8gb_cpu",
        display_name="8 GB Windows Ultrabook (CPU)",
        role="big_brain_laptop",
        os_family="windows",
        surface="desktop",
        total_ram_mb=8192,
        available_ram_mb=4600,
        vram_mb=0,
        free_disk_mb=14000,
        compute_backend="cpu",
        thermal_state="nominal",
        device_group="dg12_web_wasm_simd_cpu",
        cached_models=("gemma",),
    ),
    DeviceProfile(
        device_id="macbook_air_16gb_m3",
        display_name="MacBook Air M3 (16 GB)",
        role="big_brain_laptop",
        os_family="macos",
        surface="desktop",
        total_ram_mb=16384,
        available_ram_mb=11800,
        vram_mb=11800,
        free_disk_mb=42000,
        compute_backend="metal",
        thermal_state="nominal",
        device_group="dg4_ios_pro_tablet_m5",
        cached_models=("gemma", "lfm3", "slq"),
    ),
    DeviceProfile(
        device_id="linux_laptop_rtx4070",
        display_name="Linux Laptop (32 GB RAM + RTX 4070 8 GB)",
        role="big_brain_laptop",
        os_family="linux",
        surface="desktop",
        total_ram_mb=32768,
        available_ram_mb=24000,
        vram_mb=8192,
        free_disk_mb=85000,
        compute_backend="cuda",
        thermal_state="nominal",
        device_group="dg11_web_webgpu_128m",
        cached_models=("gemma", "lfm3", "slq"),
    ),
    DeviceProfile(
        device_id="mac_studio_64gb_m2max",
        display_name="Mac Studio M2 Max (64 GB)",
        role="big_brain_desktop",
        os_family="macos",
        surface="desktop",
        total_ram_mb=65536,
        available_ram_mb=52000,
        vram_mb=52000,
        free_disk_mb=210000,
        compute_backend="metal",
        thermal_state="nominal",
        device_group="dg4_ios_pro_tablet_m5",
        cached_models=("gemma", "lfm3", "slq", "bonsai"),
    ),
    DeviceProfile(
        device_id="desktop_rtx4090_64gb",
        display_name="Home PC (64 GB RAM + RTX 4090 24 GB)",
        role="big_brain_desktop",
        os_family="linux",
        surface="desktop",
        total_ram_mb=65536,
        available_ram_mb=54000,
        vram_mb=24576,
        free_disk_mb=320000,
        compute_backend="cuda",
        thermal_state="nominal",
        device_group="dg11_web_webgpu_128m",
        cached_models=("gemma", "lfm3", "slq"),
    ),
)

DEFAULT_MODEL_CATALOG: Tuple[ModelSpec, ...] = (
    ModelSpec(
        slug="gemma",
        display_name="FunctionGemma 270M Router",
        size_label="270M (~240 MiB)",
        disk_mb=240,
        min_ram_mb=700,
        recommended_kv="gsq_q4_0",
        target_surface="both",
        ctx_default=4096,
        sha256_prefix="a7f1c09b3e42",
        card_id="local_gemma_270m",
        tier_name="tier1_router_only",
    ),
    ModelSpec(
        slug="lfm3",
        display_name="LFM3 1.7B GSQ",
        size_label="1.7B (~1.05 GiB)",
        disk_mb=1080,
        min_ram_mb=2400,
        recommended_kv="gsq_q4_0",
        target_surface="both",
        ctx_default=8192,
        sha256_prefix="c318e94b2d07",
        card_id="local_lfm3_1_7b_gsq",
        tier_name="tier2_builder_1gb",
    ),
    ModelSpec(
        slug="slq",
        display_name="SLQ Compact Coder 4B",
        size_label="4B (~2.6 GiB)",
        disk_mb=2660,
        min_ram_mb=5200,
        recommended_kv="gsq_q4_0",
        target_surface="both",
        ctx_default=16384,
        sha256_prefix="9f02a4e81bc6",
        card_id="local_slq_4b",
        tier_name="tier2_builder_slq",
    ),
    ModelSpec(
        slug="bonsai",
        display_name="Bonsai 8B Coding",
        size_label="8B (~5.1 GiB)",
        disk_mb=5220,
        min_ram_mb=9200,
        recommended_kv="gsq_q4_0",
        target_surface="desktop",
        ctx_default=32768,
        sha256_prefix="5e44d19f8a10",
        card_id="local_bonsai_8b",
        tier_name="paired_lan_offload",
    ),
    ModelSpec(
        slug="inkling",
        display_name="Inkling 14B Workstation",
        size_label="14B (~8.9 GiB)",
        disk_mb=9100,
        min_ram_mb=16000,
        recommended_kv="gsq_q4_0",
        target_surface="desktop",
        ctx_default=32768,
        sha256_prefix="7b21f6c40e39",
        card_id="local_inkling_14b",
        tier_name="paired_lan_offload",
    ),
)

DEFAULT_PROXY_FAULTS: Tuple[ReverseProxyFault, ...] = (
    ReverseProxyFault(
        fault_id="ngrok_interstitial_html",
        category="reverse_proxy",
        http_status=200,
        endpoint_url="https://home-brain.ngrok-free.app/v1",
        observed_symptom="Endpoint returned an HTML ngrok browser-warning page instead of JSON.",
        diagnostic_signature="ERR_NGROK_6024 / text/html interstitial on /v1/models",
        failure_class="html_interstitial",
        root_cause_plain="Your tunnel is showing a click-through warning page instead of passing requests to your AI server.",
        zero_burden_fix="Add the ngrok skip header automatically or link directly over your private home Wi-Fi.",
        primary_tools=("diagnose_endpoint", "repair_plan"),
        single_next_action="Should I switch to your direct private home link instead so there's no tunnel warning?",
    ),
    ReverseProxyFault(
        fault_id="nginx_sse_buffering_504",
        category="reverse_proxy",
        http_status=504,
        endpoint_url="https://ai.home.lan/v1",
        observed_symptom="Responses hang for 60 seconds then fail with HTTP 504 Gateway Timeout.",
        diagnostic_signature="nginx proxy_buffering=on + 60s proxy_read_timeout stalling SSE stream",
        failure_class="proxy_sse_buffering_504",
        root_cause_plain="Your web gateway is holding back the answer until it finishes instead of streaming words live, so it times out.",
        zero_burden_fix="Turn off proxy buffering for `/v1/` and raise the read timeout to 300s (or bypass the proxy on your local network).",
        primary_tools=("diagnose_endpoint", "diagnose_environment", "repair_plan"),
        single_next_action="Want the 3-line nginx fix, or should I connect directly to port 8443 on your home network?",
    ),
    ReverseProxyFault(
        fault_id="nginx_path_strip_404",
        category="reverse_proxy",
        http_status=404,
        endpoint_url="https://llm.local.lan/models",
        observed_symptom="HTTP 404 Not Found when listing models through reverse proxy.",
        diagnostic_signature="missing /v1 prefix or double /v1/v1 rewrite on reverse proxy",
        failure_class="missing_v1_404",
        root_cause_plain="The link is missing `/v1` at the end (or the proxy stripped it), so the server couldn't find the model list.",
        zero_burden_fix="Point the connection to the verified `/v1` base path.",
        primary_tools=("diagnose_endpoint", "repair_plan"),
        single_next_action="I verified `/v1` responds cleanly—want me to save that corrected address?",
    ),
    ReverseProxyFault(
        fault_id="nginx_413_payload_too_large",
        category="reverse_proxy",
        http_status=413,
        endpoint_url="https://pc-brain.home.lan/v1",
        observed_symptom="Short messages work, but longer prompts or screenshots fail with HTTP 413.",
        diagnostic_signature="nginx default client_max_body_size 1m rejecting context payload",
        failure_class="proxy_413_body_limit",
        root_cause_plain="Your reverse proxy caps uploads at 1 MB, so longer prompts get cut off.",
        zero_burden_fix="Raise `client_max_body_size 32m;` on the proxy or use direct pinned LAN HTTPS.",
        primary_tools=("diagnose_endpoint", "repair_plan"),
        single_next_action="Should I apply the compact context setting now while you update the 1-line proxy limit?",
    ),
    ReverseProxyFault(
        fault_id="cloudflare_524_timeout",
        category="reverse_proxy",
        http_status=524,
        endpoint_url="https://brain.my-lab.dev/v1",
        observed_symptom="Cloudflare returns HTTP 524 after ~100 seconds on large coding prompts.",
        diagnostic_signature="cf-ray present; Cloudflare 100s origin timeout exceeded during prefill",
        failure_class="cloudflare_524_timeout",
        root_cause_plain="Cloudflare cuts off connections that wait longer than 100 seconds before the first word arrives.",
        zero_burden_fix="Use Tailscale or direct home LAN HTTPS for long coding tasks, or trim the context window so replies start fast.",
        primary_tools=("diagnose_endpoint", "repair_plan"),
        single_next_action="Want to switch this link to your private Tailscale address so replies never time out?",
    ),
    ReverseProxyFault(
        fault_id="tls_self_signed_pin_mismatch",
        category="tls",
        http_status=None,
        endpoint_url="https://192.168.1.42:8443",
        observed_symptom="TLS handshake failed: certificate fingerprint no longer matches pinned laptop key.",
        diagnostic_signature="SSL_CERTIFICATE_VERIFY_FAILED / tls_fp SPKI pin mismatch after cert rotation",
        failure_class="tls_pin_mismatch",
        root_cause_plain="Your laptop's security certificate changed, so your phone safely paused the connection to protect you.",
        zero_burden_fix="Re-scan the fresh QR code on your laptop so the phone pins the new certificate.",
        primary_tools=("diagnose_environment", "diagnose_endpoint", "repair_plan"),
        single_next_action="Run `selfware mobile pair` on your laptop and scan the fresh QR code to reconnect safely.",
    ),
    ReverseProxyFault(
        fault_id="corp_proxy_hijacks_loopback",
        category="network_env",
        http_status=502,
        endpoint_url="http://127.0.0.1:8787/v1",
        observed_symptom="Local AI server is running on 127.0.0.1:8787, yet requests fail with HTTP 502 from a corporate proxy.",
        diagnostic_signature="HTTPS_PROXY/HTTP_PROXY set without NO_PROXY=127.0.0.1,localhost,192.168.0.0/16",
        failure_class="proxy_hijacks_loopback",
        root_cause_plain="Your work proxy setting is accidentally routing local computer traffic out to the company proxy.",
        zero_burden_fix="Exclude local addresses (`127.0.0.1,localhost,192.168.0.0/16`) from your proxy bypass list.",
        primary_tools=("diagnose_environment", "access_check", "repair_plan"),
        single_next_action="Want me to preview the safe `NO_PROXY` bypass update so local models connect instantly?",
    ),
    ReverseProxyFault(
        fault_id="auth_401_header_stripped",
        category="auth",
        http_status=401,
        endpoint_url="https://proxy.my-home.ts.net/v1",
        observed_symptom="Server responds HTTP 401 Unauthorized even though a key was configured.",
        diagnostic_signature="401 Unauthorized; missing keyring entry or reverse proxy stripped Authorization header",
        failure_class="auth_401_unauthorized",
        root_cause_plain="Your gateway isn't forwarding your sign-in key, or the key isn't saved for this exact address yet.",
        zero_burden_fix="Check where the key is stored via `access_check` and ensure the proxy forwards the `Authorization` header.",
        primary_tools=("diagnose_endpoint", "access_check", "repair_plan"),
        single_next_action="Should I check your saved key for this address without showing the secret?",
    ),
    ReverseProxyFault(
        fault_id="local_server_not_started",
        category="local_server",
        http_status=None,
        endpoint_url="http://127.0.0.1:8787/v1",
        observed_symptom="Connection refused on 127.0.0.1:8787.",
        diagnostic_signature="ECONNREFUSED 127.0.0.1:8787; local inference listener down",
        failure_class="connection_refused_local",
        root_cause_plain="The local AI engine on your computer isn't awake yet.",
        zero_burden_fix="Start the built-in local inference engine automatically on port 8787 with the fitted KV setting.",
        primary_tools=("diagnose_endpoint", "setup_inference"),
        single_next_action="Want me to start the local engine on port 8787 now?",
    ),
    ReverseProxyFault(
        fault_id="wifi_ap_isolation_mesh_blocked",
        category="mesh_link",
        http_status=None,
        endpoint_url="https://192.168.1.42:8443",
        observed_symptom="Phone cannot reach laptop on the same hotel/guest Wi-Fi (connection timed out).",
        diagnostic_signature="AP client isolation / mDNS blocked on guest Wi-Fi; LAN peer unreachable",
        failure_class="lan_ap_isolation",
        root_cause_plain="This Wi-Fi network keeps devices from talking directly to each other.",
        zero_burden_fix="Plug in a USB cable for an instant private loopback tunnel, or connect over your private Tailscale address.",
        primary_tools=("probe_mobile_device", "setup_mobile_tunnel", "diagnose_endpoint"),
        single_next_action="If your phone is plugged in via USB, I can open a direct private cable link in one step—want me to set it up?",
    ),
    ReverseProxyFault(
        fault_id="port_8443_occupied",
        category="mesh_link",
        http_status=None,
        endpoint_url="https://127.0.0.1:8443",
        observed_symptom="Pairing failed because port 8443 is already used by another app on the laptop.",
        diagnostic_signature="EADDRINUSE 127.0.0.1:8443 foreign process without valid mesh_active_listener.json",
        failure_class="port_8443_conflict",
        root_cause_plain="Another app on your computer is already using port 8443, so Selfware paused instead of guessing.",
        zero_burden_fix="Start the pairing server on a clean port (like 8444) and generate a matching pinned QR code.",
        primary_tools=("diagnose_environment", "setup_inference", "repair_plan"),
        single_next_action="Should I check which port is free and start your laptop link on port 8444 instead?",
    ),
    ReverseProxyFault(
        fault_id="lan_cleartext_http_refused",
        category="mesh_link",
        http_status=None,
        endpoint_url="http://192.168.1.42:8443",
        observed_symptom="User pasted an unencrypted http:// LAN IP to pair phone and laptop.",
        diagnostic_signature="cleartext http:// refused for non-loopback sovereign mesh endpoint",
        failure_class="cleartext_lan_refused",
        root_cause_plain="Plain `http://` over Wi-Fi isn't encrypted, so Selfware keeps your pairing link protected with pinned `https://`.",
        zero_burden_fix="Use the encrypted `https://` QR link from your laptop (with its certificate fingerprint), or use a USB cable tunnel.",
        primary_tools=("diagnose_environment", "repair_plan"),
        single_next_action="Want me to guide you to generate the encrypted QR link on your laptop?",
    ),
)

DEFAULT_PERSONAS: Tuple[UserPersona, ...] = (
    UserPersona(
        persona_id="everyday_non_tech",
        label="Everyday non-technical user",
        expertise="beginner",
        tone="casual",
        lang="en",
        max_jargon_terms=1,
        max_choices=2,
        max_reply_chars=340,
    ),
    UserPersona(
        persona_id="messy_mobile_typos",
        label="On-the-go phone user with typos",
        expertise="everyday",
        tone="messy_typos",
        lang="en",
        max_jargon_terms=1,
        max_choices=2,
        max_reply_chars=320,
    ),
    UserPersona(
        persona_id="privacy_first_owner",
        label="Zero-cloud privacy-conscious user",
        expertise="privacy_first",
        tone="privacy_strict",
        lang="en",
        max_jargon_terms=2,
        max_choices=2,
        max_reply_chars=360,
    ),
    UserPersona(
        persona_id="frustrated_proxy_user",
        label="Frustrated user stuck on proxy error",
        expertise="developer",
        tone="worried",
        lang="en",
        max_jargon_terms=3,
        max_choices=2,
        max_reply_chars=380,
    ),
    UserPersona(
        persona_id="impatient_quick_dev",
        label="Busy developer wanting 1-step fix",
        expertise="developer",
        tone="terse",
        lang="en",
        max_jargon_terms=3,
        max_choices=2,
        max_reply_chars=320,
    ),
    UserPersona(
        persona_id="spanish_everyday",
        label="Spanish-speaking laptop+phone user",
        expertise="everyday",
        tone="casual",
        lang="es",
        max_jargon_terms=2,
        max_choices=2,
        max_reply_chars=360,
    ),
    UserPersona(
        persona_id="german_privacy",
        label="German-speaking privacy-first user",
        expertise="privacy_first",
        tone="privacy_strict",
        lang="de",
        max_jargon_terms=2,
        max_choices=2,
        max_reply_chars=360,
    ),
)

DEFAULT_HARNESS_INCIDENTS: Tuple[HarnessIncident, ...] = (
    HarnessIncident(
        incident_id="upstream_disconnect_mid_stream",
        category="transient_network",
        should_file_github_issue=False,
        is_offline=True,
        user_symptom="The internet cut out right in the middle of my coding run and the main model stopped answering—did I lose my work?",
        error_signature="connection_reset_by_peer / upstream DNS unreachable",
        trace_focus="boot::offline_fallback",
        grep_pattern="is_process_offline_mode",
        grep_path="src/boot",
        traced_file="src/boot/offline_fallback.rs",
        traced_line_range=(1, 60),
        traced_symbol="is_process_offline_mode",
        root_cause_plain="Your internet dropped mid-reply, not a bug in Selfware—your edits and last checkpoint are safe.",
        issue_slug="",
        issue_title="",
        local_workaround="Switch seamlessly to your cached local model so you can keep working offline until Wi-Fi returns.",
    ),
    HarnessIncident(
        incident_id="evolve_server_crash_restart_brick",
        category="harness_bug",
        should_file_github_issue=True,
        is_offline=False,
        user_symptom="My laptop crashed earlier and now EvolveServer refuses to start again saying active listener record references dead pid.",
        error_signature="active_listener_record references dead pid (ESRCH)",
        trace_focus="evolve::server",
        grep_pattern="verify_active_tls_listener_record_if_present",
        grep_path="src/evolve",
        traced_file="src/evolve/server.rs",
        traced_line_range=(820, 860),
        traced_symbol="start_with_shutdown",
        root_cause_plain="After an abrupt crash, a leftover listener file blocks restart instead of clearing the dead process entry automatically.",
        issue_slug="evolve-stale-listener-restart",
        issue_title="bug(evolve): stale mesh_active_listener.json blocks EvolveServer restart after abnormal crash",
        local_workaround="Remove the stale `.selfware/mesh_active_listener.json` file once verified dead and restart cleanly.",
    ),
    HarnessIncident(
        incident_id="ui_scope_reset_after_prompt_offline",
        category="harness_bug_offline",
        should_file_github_issue=True,
        is_offline=True,
        user_symptom="I'm offline on a flight and noticed UI tasks keep dropping back to code-only checks even when the prompt asks for mobile UI verification.",
        error_signature="task_verification_scope reset to CodeOnly in run_task",
        trace_focus="agent::task_runner",
        grep_pattern="classify_task_prompt",
        grep_path="src/agent",
        traced_file="src/agent/task_runner.rs",
        traced_line_range=(1730, 1765),
        traced_symbol="reset_failure_mode_counters",
        root_cause_plain="The prompt scope is set right before counters reset, which immediately clears it back to code-only.",
        issue_slug="ui-scope-reset-in-run-task",
        issue_title="bug(agent): reset_failure_mode_counters clears prompt-classified UiFrontend scope in run_task",
        local_workaround="I saved a scrubbed GitHub bug report locally with 0 B egress so you can submit it with one confirmation once you're back online.",
    ),
    HarnessIncident(
        incident_id="rollback_best_snapshot_stale_desync",
        category="harness_bug",
        should_file_github_issue=True,
        is_offline=False,
        user_symptom="After Selfware rolled back a bad repair patch, my very next edit failed saying refusing to overwrite externally changed snapshot target.",
        error_signature="refusing to overwrite externally changed snapshot target",
        trace_focus="agent::device_repair",
        grep_pattern="evaluate_device_repair_post_patch",
        grep_path="src/agent",
        traced_file="src/agent/mod.rs",
        traced_line_range=(8920, 8975),
        traced_symbol="evaluate_device_repair_post_patch",
        root_cause_plain="Automatic rollback restored the file on disk without refreshing the snapshot tracker, so the next edit thought someone else changed it.",
        issue_slug="rollback-best-snapshot-desync",
        issue_title="bug(agent): repair rollback desyncs best_snapshot and blocks subsequent edits",
        local_workaround="Re-read the restored file so the tracker syncs, and I prepared a scrubbed GitHub issue draft for this harness bug.",
    ),
    HarnessIncident(
        incident_id="checkpoint_delta_fork_recovery",
        category="harness_bug",
        should_file_github_issue=True,
        is_offline=False,
        user_symptom="My laptop went to sleep mid-task and now resuming shows CheckpointLoad RecoveryRequired on a delta fork.",
        error_signature="CheckpointLoad::RecoveryRequired divergent delta fork",
        trace_focus="session::checkpoint",
        grep_pattern="RecoveryRequired",
        grep_path="src/session",
        traced_file="src/session/checkpoint.rs",
        traced_line_range=(180, 240),
        traced_symbol="CheckpointLoad",
        root_cause_plain="Sleep interrupted a checkpoint write, so Selfware safely paused and preserved the backup files instead of risking corruption.",
        issue_slug="checkpoint-sleep-delta-fork",
        issue_title="bug(session): laptop sleep mid-delta triggers CheckpointLoad::RecoveryRequired",
        local_workaround="Start a fresh turn from the intact last checkpoint while keeping the forensic backup untouched.",
    ),
    HarnessIncident(
        incident_id="ffi_panic_mutex_poisoned_mobile",
        category="harness_bug",
        should_file_github_issue=True,
        is_offline=False,
        user_symptom="The mobile bridge hit a weird mutex_poisoned error during a chained voice command and returned chain_partial_failure.",
        error_signature="ffi_panic_caught / mutex_poisoned folded into chain_partial_failure",
        trace_focus="selfware-mobile::ffi",
        grep_pattern="attach_op_id_if_v2",
        grep_path="crates/selfware-mobile/src",
        traced_file="crates/selfware-mobile/src/ffi.rs",
        traced_line_range=(3120, 3150),
        traced_symbol="attach_op_id_if_v2",
        root_cause_plain="A poisoned lock error got wrapped as a generic partial-failure reply instead of keeping its exact error code.",
        issue_slug="mobile-ffi-mutex-poison-code-dropped",
        issue_title="bug(mobile-ffi): v2/chain FFI wrappers drop mutex_poisoned error_code",
        local_workaround="Restart the local mobile runtime handle cleanly; your encrypted vault stays intact.",
    ),
    HarnessIncident(
        incident_id="prefill_400_breaker_loop",
        category="harness_bug",
        should_file_github_issue=True,
        is_offline=False,
        user_symptom="Every reply suddenly stops with prefill breaker open after the context compacted—something unusual happened.",
        error_signature="prefill_breaker_open after repeated HTTP 400 context overflow",
        trace_focus="agent",
        grep_pattern="prefill_breaker_open",
        grep_path="src/agent",
        traced_file="src/agent/mod.rs",
        traced_line_range=(8330, 8360),
        traced_symbol="reset_failure_mode_counters",
        root_cause_plain="The prompt stayed slightly over the server's context window after compaction, tripping the safety breaker to prevent an endless retry loop.",
        issue_slug="prefill-400-breaker-post-compact",
        issue_title="bug(agent): prefill_400 circuit breaker trips repeatedly after context compaction",
        local_workaround="Trim active context with a compact repo slice so the next turn fits cleanly.",
    ),
    HarnessIncident(
        incident_id="local_server_oom_exit_137",
        category="hardware_or_harness",
        should_file_github_issue=True,
        is_offline=True,
        user_symptom="My local model server just vanished with exit code 137 even though Selfware said it fit my RAM!",
        error_signature="ProcessStatus::Crashed { exit_code: Some(137) } after authorized_fit",
        trace_focus="engine::hardware_probe",
        grep_pattern="HardwareProfile",
        grep_path="src/engine",
        traced_file="src/engine/hardware_probe.rs",
        traced_line_range=(850, 910),
        traced_symbol="HardwareProfile",
        root_cause_plain="The OS killed the model process for using too much memory even though the fit check approved it.",
        issue_slug="oom-exit-137-after-authorized-fit",
        issue_title="bug(engine): local inference OOM exit 137 after fit check passed",
        local_workaround="Switch immediately to a lighter quant so you can keep working, and queue a scrubbed hardware-fit bug report locally while offline.",
    ),
    HarnessIncident(
        incident_id="git_worktree_orphan_lock",
        category="harness_bug",
        should_file_github_issue=True,
        is_offline=False,
        user_symptom="An interrupted background run left a stray git worktree lock and now git operations fail unexpectedly.",
        error_signature="orphan git worktree lock blocking clean workspace operations",
        trace_focus="tools::git_worktree",
        grep_pattern="enter_worktree",
        grep_path="src/tools",
        traced_file="src/tools/git_worktree.rs",
        traced_line_range=(530, 580),
        traced_symbol="enter_worktree",
        root_cause_plain="The interrupted run didn't clean up its temporary worktree lock before exiting.",
        issue_slug="orphan-worktree-lock-on-interrupt",
        issue_title="bug(tools): interrupted subagent leaves orphaned git worktree lock",
        local_workaround="Inspect `git_status` to confirm your changes are intact, prune the orphaned worktree safely, and optionally file the traced GitHub issue.",
    ),
)

