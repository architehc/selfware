"""Selfware Zero-Burden Workflow Synthetic Dataset Framework.

A composable, Python 3.9+ stdlib-only framework for generating schema-validated,
UX-burden-scored, leak-checked synthetic SFT + multi-turn Chat + DPO training
datasets covering:
  1. Effortless LLM model discovery, verified downloading, HTTP 206 resume & disk reserve
  2. Automatic hardware, memory, VRAM, KV-precision & thermal fit checking
  3. Zero-headache connection & reverse-proxy debugging (ngrok, nginx, Cloudflare,
     Caddy/Traefik TLS pins, corporate proxy/NO_PROXY, auth headers, port conflicts)
  4. Big-Brain (PC/Laptop) <-> Small-Brain (Phone) sovereign mesh linking (pinned
     LAN HTTPS QR, USB ADB reverse loopback tunnel, Tailscale .ts.net, air-gap honesty)
  5. Multi-turn progressive-disclosure recovery dialogues
  6. Safety, consent & anti-burden refusals plus proven-margin DPO preference pairs
"""

from __future__ import annotations

from .domain_models import (
    DEFAULT_DEVICE_CATALOG,
    DEFAULT_HARNESS_INCIDENTS,
    DEFAULT_MODEL_CATALOG,
    DEFAULT_PERSONAS,
    DEFAULT_PROXY_FAULTS,
    DeviceProfile,
    HarnessIncident,
    ModelSpec,
    NetworkTopology,
    ReverseProxyFault,
    UserPersona,
    WorkflowEpisode,
    WorkflowTurn,
    compute_honest_fit,
)
from .endpoint_verifier import (
    CANONICAL_25_SITUATIONS,
    ClientHarnessEndpointObserver,
    EndpointSituationSpec,
    LoopbackDeviceEndpointServer,
    SituationReceipt,
    export_situation_catalog_json,
    render_verification_markdown,
)
from .ontology import (
    EXTENSION_STATES,
    EXTENSION_TRANSITIONS,
    M_PLANE_STATES,
    W_PLANE_STATES,
    OntologyAnnotation,
    annotate_episode_ontology,
    build_unified_ontology,
    export_ontology_json,
    validate_ontology_graph,
)
from .pipeline import (
    FrameworkBuildConfig,
    WorkflowDatasetFramework,
    format_fg_call,
    format_fg_chain,
)
from .schemas import (
    CANONICAL_WORKFLOW_TOOLS,
    ToolSchemaRegistry,
    ToolValidationResult,
)
from .ux_burden_scorer import (
    ANTI_PATTERN_KINDS,
    UxBurdenScore,
    UxBurdenScorer,
)

SCHEMA_VERSION = "selfware-zero-burden-workflow-framework/1.0"

__all__ = [
    "ANTI_PATTERN_KINDS",
    "CANONICAL_25_SITUATIONS",
    "CANONICAL_WORKFLOW_TOOLS",
    "ClientHarnessEndpointObserver",
    "DEFAULT_DEVICE_CATALOG",
    "DEFAULT_HARNESS_INCIDENTS",
    "DEFAULT_MODEL_CATALOG",
    "DEFAULT_PERSONAS",
    "DEFAULT_PROXY_FAULTS",
    "DeviceProfile",
    "EXTENSION_STATES",
    "EXTENSION_TRANSITIONS",
    "EndpointSituationSpec",
    "FrameworkBuildConfig",
    "HarnessIncident",
    "LoopbackDeviceEndpointServer",
    "M_PLANE_STATES",
    "ModelSpec",
    "NetworkTopology",
    "OntologyAnnotation",
    "ReverseProxyFault",
    "SCHEMA_VERSION",
    "SituationReceipt",
    "ToolSchemaRegistry",
    "ToolValidationResult",
    "UserPersona",
    "UxBurdenScore",
    "UxBurdenScorer",
    "W_PLANE_STATES",
    "WorkflowDatasetFramework",
    "WorkflowEpisode",
    "WorkflowTurn",
    "annotate_episode_ontology",
    "build_unified_ontology",
    "compute_honest_fit",
    "export_ontology_json",
    "export_situation_catalog_json",
    "format_fg_call",
    "format_fg_chain",
    "render_verification_markdown",
    "validate_ontology_graph",
]
