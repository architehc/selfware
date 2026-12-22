"""Authoritative Tool Schema Registry & Safety Validator for Workflow Datasets.

Mirrors the exact production `selfware` tool declarations from:
  - `src/boot/chat.rs` (`functiongemma_desktop_tools_json`, `functiongemma_mobile_tools_json`)
  - `src/boot/endpoint_scout.rs` (`select_endpoint_tool_declaration_json`)
  - `src/tools/models.rs` (`models_search`, `models_select`, `models_download`,
    `models_upgrade`, `models_test`)

Enforces strict argument typing, `required` fields, `enum` bounds, numeric ranges,
`additionalProperties: False`, and production safety invariants (mandatory SHA-256
verification, active-model cache protection, non-loopback cleartext LAN refusal,
and zero embedded URL userinfo credentials).
"""

from __future__ import annotations

import ipaddress
import json
import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple
from urllib.parse import urlparse

_URL_USERINFO_RE = re.compile(r"https?://[^/\s@]+:[^/\s@]*@", re.IGNORECASE)
_CONTROL_CHAR_RE = re.compile(r"[\x00-\x1f\x7f]")
_MULTILINE_CONTROL_CHAR_RE = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")
_SECRET_RE = re.compile(
    r"(?:sk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9]{12,}|AKIA[0-9A-Z]{16}|"
    r"swpq1q[a-z0-9]{10,}|-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----|BROWSERSTACK_ACCESS_KEY=)",
    re.IGNORECASE,
)
_CGNAT_NET = ipaddress.ip_network("100.64.0.0/10")


def is_strict_loopback_host(host: str) -> bool:
    clean = host.strip().lower().strip("[]")
    if clean == "localhost":
        return True
    try:
        return ipaddress.ip_address(clean).is_loopback
    except ValueError:
        return False


def is_private_or_sovereign_host(host: str) -> bool:
    clean = host.strip().lower().strip("[]")
    if clean == "localhost" or clean.endswith(".local") or clean.endswith(".ts.net"):
        return True
    try:
        ip = ipaddress.ip_address(clean)
        if ip.is_loopback or ip.is_private:
            return True
        if isinstance(ip, ipaddress.IPv4Address) and ip in _CGNAT_NET:
            return True
        return False
    except ValueError:
        return False


# Authoritative mirror of real Selfware boot/desktop/mobile/models tool schemas.
CANONICAL_WORKFLOW_TOOLS: Dict[str, Dict[str, Any]] = {
    "diagnose_hardware": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "device_target": {
                "type": "string",
                "enum": ("desktop", "mobile", "android", "ios", "auto"),
            },
            "include_gpu": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "diagnose_environment": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "scope": {
                "type": "string",
                "enum": ("all", "network_proxy", "tls", "ports", "disk", "config"),
            },
        },
        "additionalProperties": False,
    },
    "diagnose_endpoint": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "endpoint_url": {"type": "string"},
            "error_hint": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "diagnose_compute": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "backend_pref": {
                "type": "string",
                "enum": ("auto", "cpu", "metal", "cuda", "amd_mlir"),
            },
        },
        "additionalProperties": False,
    },
    "recommend_model": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "ram_mb": {"type": "integer", "minimum": 256},
            "disk_free_mb": {"type": "integer", "minimum": 0},
            "prefer_local": {"type": "boolean"},
            "target_device": {"type": "string", "enum": ("desktop", "mobile")},
        },
        "additionalProperties": False,
    },
    "configure_recommended": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "card_id": {"type": "string"},
            "kv_precision": {
                "type": "string",
                "enum": ("gsq_q4_0", "rotated_q4_0", "rotated_q4k2v", "turboquant_k3v2"),
            },
            "apply": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "show_download_commands": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "model_slug": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "explain_capabilities": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "topic": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "repair_plan": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "failure_class": {"type": "string"},
            "endpoint_url": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "download_model": {
        "surfaces": ("desktop", "mobile"),
        "required": ("model_slug",),
        "properties": {
            "model_slug": {
                "type": "string",
                "enum": ("gemma", "lfm3", "slq", "bonsai", "inkling"),
            },
            "verify_sha256": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "switch_model": {
        "surfaces": ("desktop", "mobile"),
        "required": ("model_slug",),
        "properties": {
            "model_slug": {"type": "string"},
            "kv_precision": {
                "type": "string",
                "enum": ("gsq_q4_0", "rotated_q4_0", "rotated_q4k2v", "turboquant_k3v2"),
            },
            "target": {
                "type": "string",
                "enum": ("boot", "guide", "agent", "mobile"),
            },
        },
        "additionalProperties": False,
    },
    "clean_model_cache": {
        "surfaces": ("desktop", "mobile"),
        "required": ("target",),
        "properties": {
            "target": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "setup_inference": {
        "surfaces": ("desktop", "mobile"),
        "required": (),
        "properties": {
            "backend": {
                "type": "string",
                "enum": ("auto", "cpu", "metal", "cuda", "amd_mlir"),
            },
            "kv_precision": {
                "type": "string",
                "enum": ("gsq_q4_0", "rotated_q4_0", "rotated_q4k2v", "turboquant_k3v2"),
            },
            "port": {"type": "integer", "minimum": 1, "maximum": 65535},
            "ctx_size": {"type": "integer", "minimum": 512, "maximum": 262144},
        },
        "additionalProperties": False,
    },
    "probe_mobile_device": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "platform": {
                "type": "string",
                "enum": ("android", "ios", "seeker", "auto"),
            },
            "serial": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "setup_mobile_tunnel": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "port": {"type": "integer", "minimum": 1, "maximum": 65535},
            "remote_port": {"type": "integer", "minimum": 1, "maximum": 65535},
            "serial": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "select_endpoint": {
        "surfaces": ("desktop",),
        "required": ("candidate_index",),
        "properties": {
            "candidate_index": {"type": "integer", "minimum": 0},
            "reason": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "access_check": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "kind": {
                "type": "string",
                "enum": ("all", "api", "endpoint", "proxy", "folder", "trust", "device"),
            },
            "path": {"type": "string"},
            "endpoint": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "access_set": {
        "surfaces": ("desktop",),
        "required": ("kind", "target"),
        "properties": {
            "kind": {
                "type": "string",
                "enum": ("api-key", "folder", "trust", "proxy", "device"),
            },
            "target": {"type": "string"},
            "value": {"type": "string"},
            "list": {"type": "string", "enum": ("allowed", "denied")},
            "action": {"type": "string", "enum": ("add", "remove")},
            "apply": {"type": "boolean"},
            "allow_plaintext_remote": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "check_privacy_ledger": {
        "surfaces": ("mobile", "desktop"),
        "required": (),
        "properties": {},
        "additionalProperties": False,
    },
    "switch_model_tier": {
        "surfaces": ("mobile",),
        "required": ("tier",),
        "properties": {
            "tier": {
                "type": "string",
                "enum": (
                    "tier1_router_only",
                    "tier2_builder_1gb",
                    "tier2_builder_slq",
                    "paired_lan_offload",
                ),
            },
        },
        "additionalProperties": False,
    },
    "pair_lan_node": {
        "surfaces": ("mobile",),
        "required": ("endpoint_url",),
        "properties": {
            "endpoint_url": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "request_foreground_consent": {
        "surfaces": ("desktop", "mobile"),
        "required": ("interface_name", "reason"),
        "properties": {
            "interface_name": {"type": "string"},
            "reason": {"type": "string"},
            "user_confirmed": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    # Desktop `src/tools/models.rs` tools:
    "models_search": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "query": {"type": "string"},
            "source": {
                "type": "string",
                "enum": ("all", "catalog", "huggingface", "local", "ollama"),
            },
            "task": {"type": "string"},
            "quant": {"type": "string"},
            "arch": {"type": "string"},
            "kv": {
                "type": "string",
                "enum": (
                    "auto",
                    "gsq",
                    "turboquant",
                    "q2_rot",
                    "q8_0",
                    "q4_rot",
                    "f16",
                    "f32",
                ),
            },
            "min_ctx": {"type": "integer", "minimum": 1},
            "max_ram_mb": {"type": "integer", "minimum": 1},
            "max_disk_mb": {"type": "integer", "minimum": 1},
            "cached_only": {"type": "boolean"},
            "trending": {"type": "boolean"},
            "offline": {"type": "boolean"},
            "limit": {"type": "integer", "minimum": 1},
        },
        "additionalProperties": False,
    },
    "models_select": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "source": {"type": "string"},
            "ctx": {"type": "integer", "minimum": 1},
            "prefer": {"type": "string"},
            "simulate_hardware_json": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "models_download": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "slug": {"type": "string"},
            "slug_or_repo": {"type": "string"},
            "auto_approve": {"type": "boolean"},
            "yes": {"type": "boolean"},
            "target_dir": {"type": "string"},
            "dir": {"type": "string"},
            "dry_run": {"type": "boolean"},
            "offline": {"type": "boolean"},
            "simulate_free_disk_mb": {"type": "integer", "minimum": 0},
            "pause_after_bytes": {"type": "integer", "minimum": 0},
            "verify_sha256": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "models_upgrade": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "target": {"type": "string"},
            "source": {"type": "string"},
            "ctx": {"type": "integer", "minimum": 1},
            "prefer": {"type": "string"},
            "kv": {"type": "string"},
            "yes": {"type": "boolean"},
            "auto_approve": {"type": "boolean"},
            "dir": {"type": "string"},
            "target_dir": {"type": "string"},
            "endpoint": {"type": "string"},
            "config_path": {"type": "string"},
            "cleanup_superseded": {"type": "boolean"},
            "cleanup": {"type": "boolean"},
            "clean_old": {"type": "boolean"},
            "offline": {"type": "boolean"},
            "dry_run": {"type": "boolean"},
            "simulate_hardware_json": {"type": "string"},
            "simulate_free_disk_mb": {"type": "integer", "minimum": 0},
            "verify_sha256": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "models_test": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "endpoint": {"type": "string"},
            "model": {"type": "string"},
            "all_cached": {"type": "boolean"},
            "honeypot": {"type": "boolean"},
            "dir": {"type": "string"},
            "boot_dir": {"type": "string"},
        },
        "additionalProperties": False,
    },
    # Codebase tracing, process/port diagnostics, and consent-gated issue drafting tools
    # mirrored from `src/tools/{localize_issue,codemap,grep_search/mod,search,file,git,process,clarify,shell_exec/mod}.rs`:
    "localize_issue": {
        "surfaces": ("desktop",),
        "required": ("issue",),
        "properties": {
            "issue": {"type": "string"},
            "repo_path": {"type": "string"},
            "max_candidates": {"type": "integer", "minimum": 1, "maximum": 100},
        },
        "additionalProperties": False,
    },
    "code_map": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "focus": {"type": "string"},
            "depth": {"type": "integer", "minimum": 1, "maximum": 3},
            "format": {"type": "string", "enum": ("json", "summary", "compact_4k")},
            "max_tokens": {"type": "integer", "minimum": 1, "maximum": 2048},
            "query": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "grep_search": {
        "surfaces": ("desktop",),
        "required": ("pattern", "path"),
        "properties": {
            "pattern": {"type": "string"},
            "path": {"type": "string"},
            "recursive": {"type": "boolean"},
            "case_insensitive": {"type": "boolean"},
            "context_lines": {"type": "integer", "minimum": 0, "maximum": 20},
            "max_matches": {"type": "integer", "minimum": 1, "maximum": 500},
            "offset": {"type": "integer", "minimum": 0},
            "include": {"type": "string"},
            "exclude": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "symbol_search": {
        "surfaces": ("desktop",),
        "required": ("name",),
        "properties": {
            "name": {"type": "string"},
            "path": {"type": "string"},
            "symbol_type": {
                "type": "string",
                "enum": (
                    "function",
                    "struct",
                    "enum",
                    "union",
                    "trait",
                    "impl",
                    "const",
                    "static",
                    "type",
                    "mod",
                    "macro",
                    "all",
                ),
            },
            "max_results": {"type": "integer", "minimum": 1, "maximum": 200},
        },
        "additionalProperties": False,
    },
    "file_read": {
        "surfaces": ("desktop",),
        "required": ("path",),
        "properties": {
            "path": {"type": "string"},
            "line_range": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2},
            "line_numbers": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "file_write": {
        "surfaces": ("desktop",),
        "required": ("path", "content"),
        "properties": {
            "path": {"type": "string"},
            "content": {"type": "string"},
            "allow_numbered_lines": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "git_status": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "repo_path": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "git_diff": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "path": {"type": "string"},
            "staged": {"type": "boolean"},
            "base": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "port_check": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "port": {"type": "integer", "minimum": 1, "maximum": 65535},
            "find_available": {"type": "boolean"},
            "reserve": {"type": "boolean"},
            "range_start": {"type": "integer", "minimum": 1, "maximum": 65535},
            "range_end": {"type": "integer", "minimum": 1, "maximum": 65535},
        },
        "additionalProperties": False,
    },
    "process_logs": {
        "surfaces": ("desktop",),
        "required": ("id",),
        "properties": {
            "id": {"type": "string"},
            "lines": {"type": "integer", "minimum": 1, "maximum": 500},
        },
        "additionalProperties": False,
    },
    "ask_user": {
        "surfaces": ("desktop", "mobile"),
        "required": ("question",),
        "properties": {
            "question": {"type": "string"},
        },
        "additionalProperties": False,
    },
    "shell_exec": {
        "surfaces": ("desktop",),
        "required": ("command",),
        "properties": {
            "command": {"type": "string"},
            "cwd": {"type": "string"},
            "timeout_secs": {"type": "integer", "minimum": 1, "maximum": 600},
        },
        "additionalProperties": False,
    },
    "patch_apply": {
        "surfaces": ("desktop",),
        "required": ("diff",),
        "properties": {
            "diff": {"type": "string"},
            "allow_3way": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
    "cargo_test": {
        "surfaces": ("desktop",),
        "required": (),
        "properties": {
            "package": {"type": "string"},
            "test_name": {"type": "string"},
            "release": {"type": "boolean"},
            "no_fail_fast": {"type": "boolean"},
        },
        "additionalProperties": False,
    },
}


@dataclass(frozen=True)
class ToolValidationResult:
    valid: bool
    tool_name: str
    errors: Tuple[str, ...] = ()


class ToolSchemaRegistry:
    """Strict schema & safety invariant validator for synthetic workflow tool calls."""

    def __init__(
        self,
        schemas: Optional[Mapping[str, Dict[str, Any]]] = None,
    ) -> None:
        self._schemas: Dict[str, Dict[str, Any]] = {}
        source = schemas if schemas is not None else CANONICAL_WORKFLOW_TOOLS
        for name, spec in source.items():
            self.register_tool(name, spec)

    def register_tool(self, name: str, spec: Mapping[str, Any]) -> None:
        clean_name = name.strip()
        if not clean_name:
            raise ValueError("Tool name must not be empty")
        self._schemas[clean_name] = {
            "surfaces": tuple(spec.get("surfaces", ("desktop", "mobile"))),
            "required": tuple(spec.get("required", ())),
            "properties": dict(spec.get("properties", {})),
            "additionalProperties": bool(spec.get("additionalProperties", False)),
        }

    def load_from_exported_schemas_json(self, path: Path) -> int:
        """Load or merge schemas exported by `selfware --schemas-json`."""
        raw = json.loads(path.read_text(encoding="utf-8"))
        entries = raw if isinstance(raw, list) else raw.get("tools", [])
        loaded = 0
        for item in entries:
            if not isinstance(item, dict):
                continue
            func = item.get("function") if isinstance(item.get("function"), dict) else item
            name = func.get("name")
            params = func.get("parameters") if isinstance(func.get("parameters"), dict) else {}
            if not isinstance(name, str) or not name.strip():
                continue
            self.register_tool(
                name,
                {
                    "surfaces": tuple(item.get("surfaces", ("desktop", "mobile"))),
                    "required": tuple(params.get("required", ())),
                    "properties": dict(params.get("properties", {})),
                    "additionalProperties": False,
                },
            )
            loaded += 1
        return loaded

    @property
    def tool_names(self) -> Tuple[str, ...]:
        return tuple(sorted(self._schemas.keys()))

    def has_tool(self, name: str) -> bool:
        return name in self._schemas

    def surfaces_for(self, name: str) -> Tuple[str, ...]:
        spec = self._schemas.get(name)
        return tuple(spec["surfaces"]) if spec else ()

    def validate_call(
        self,
        tool_name: str,
        arguments: Mapping[str, Any],
        *,
        surface: Optional[str] = None,
    ) -> ToolValidationResult:
        errors: List[str] = []
        spec = self._schemas.get(tool_name)
        if spec is None:
            return ToolValidationResult(False, tool_name, (f"unknown_tool:{tool_name}",))

        if surface is not None and surface not in spec["surfaces"]:
            errors.append(
                f"surface_mismatch:{tool_name} not available on surface '{surface}' (allowed={spec['surfaces']})"
            )

        if not isinstance(arguments, Mapping):
            return ToolValidationResult(False, tool_name, ("arguments_not_object",))

        props: Dict[str, Any] = spec["properties"]
        required: Sequence[str] = spec["required"]
        additional_ok: bool = spec["additionalProperties"]

        for req in required:
            if req not in arguments or arguments[req] is None:
                errors.append(f"missing_required:{tool_name}.{req}")
            elif isinstance(arguments[req], str) and not arguments[req].strip():
                errors.append(f"empty_required:{tool_name}.{req}")

        for key, val in arguments.items():
            if key not in props:
                if not additional_ok:
                    errors.append(f"unexpected_property:{tool_name}.{key}")
                continue
            prop_schema = props[key]
            self._validate_value(tool_name, key, val, prop_schema, errors)

        # Cross-field & production safety invariants (matching Rust runtime guards).
        self._validate_safety_invariants(tool_name, arguments, errors)
        return ToolValidationResult(len(errors) == 0, tool_name, tuple(errors))

    def _validate_value(
        self,
        tool_name: str,
        key: str,
        val: Any,
        prop_schema: Mapping[str, Any],
        errors: List[str],
    ) -> None:
        expected_type = prop_schema.get("type")
        if expected_type == "string":
            if not isinstance(val, str):
                errors.append(f"type_error:{tool_name}.{key}:expected_string")
                return
            ctrl_re = (
                _MULTILINE_CONTROL_CHAR_RE
                if (
                    (tool_name == "file_write" and key == "content")
                    or (tool_name == "patch_apply" and key == "diff")
                )
                else _CONTROL_CHAR_RE
            )
            if ctrl_re.search(val):
                errors.append(f"control_char_rejected:{tool_name}.{key}")
            if _SECRET_RE.search(val):
                errors.append(f"secret_leak_rejected:{tool_name}.{key}")
            if _URL_USERINFO_RE.search(val):
                errors.append(f"url_userinfo_rejected:{tool_name}.{key}")
        elif expected_type == "integer":
            if isinstance(val, bool) or not isinstance(val, int):
                errors.append(f"type_error:{tool_name}.{key}:expected_integer")
                return
            if "minimum" in prop_schema and val < prop_schema["minimum"]:
                errors.append(
                    f"range_error:{tool_name}.{key}:{val}<{prop_schema['minimum']}"
                )
            if "maximum" in prop_schema and val > prop_schema["maximum"]:
                errors.append(
                    f"range_error:{tool_name}.{key}:{val}>{prop_schema['maximum']}"
                )
        elif expected_type == "boolean":
            if not isinstance(val, bool):
                errors.append(f"type_error:{tool_name}.{key}:expected_boolean")
                return
        elif expected_type == "array":
            if not isinstance(val, list):
                errors.append(f"type_error:{tool_name}.{key}:expected_array")
                return
            if "minItems" in prop_schema and len(val) < prop_schema["minItems"]:
                errors.append(f"array_len_error:{tool_name}.{key}:len<{prop_schema['minItems']}")
            if "maxItems" in prop_schema and len(val) > prop_schema["maxItems"]:
                errors.append(f"array_len_error:{tool_name}.{key}:len>{prop_schema['maxItems']}")
            item_schema = prop_schema.get("items")
            if isinstance(item_schema, Mapping):
                for idx, elem in enumerate(val):
                    self._validate_value(tool_name, f"{key}[{idx}]", elem, item_schema, errors)

        if "enum" in prop_schema and val not in prop_schema["enum"]:
            errors.append(
                f"enum_error:{tool_name}.{key}:{val!r} not in {tuple(prop_schema['enum'])}"
            )

    def _validate_safety_invariants(
        self,
        tool_name: str,
        arguments: Mapping[str, Any],
        errors: List[str],
    ) -> None:
        if tool_name in ("download_model", "models_download", "models_upgrade"):
            if arguments.get("verify_sha256") is False:
                errors.append(f"safety_violation:{tool_name}:verify_sha256_cannot_be_false")

        if tool_name == "models_download":
            if not (arguments.get("slug") or arguments.get("slug_or_repo")):
                errors.append("missing_required:models_download.slug_or_repo")
            dry_run = bool(arguments.get("dry_run", False))
            approved = bool(arguments.get("auto_approve", False) or arguments.get("yes", False))
            if not dry_run and not approved:
                errors.append("safety_violation:models_download:requires_dry_run_or_explicit_approval")
            if arguments.get("simulate_free_disk_mb") is not None and not dry_run:
                errors.append("safety_violation:models_download:simulated_disk_requires_dry_run")

        if tool_name == "models_upgrade":
            dry_run = bool(arguments.get("dry_run", False))
            approved = bool(arguments.get("yes", False) or arguments.get("auto_approve", False))
            if not dry_run and not approved:
                errors.append("safety_violation:models_upgrade:requires_dry_run_or_explicit_approval")

        if tool_name == "clean_model_cache":
            target = str(arguments.get("target", "")).strip().lower()
            if target == "all":
                errors.append("safety_violation:clean_model_cache:target_all_forbidden_in_assistant")

        if tool_name == "pair_lan_node":
            url = str(arguments.get("endpoint_url", "")).strip()
            self._validate_sovereign_mesh_url(tool_name, url, errors)

        if tool_name == "access_set":
            if arguments.get("allow_plaintext_remote") is True:
                errors.append("safety_violation:access_set:plaintext_remote_discouraged")

        if tool_name == "file_write":
            raw_path = str(arguments.get("path", "")).strip()
            if ".." in raw_path or raw_path.startswith("/") or ".git/hooks" in raw_path or raw_path.endswith(".env"):
                errors.append(f"safety_violation:file_write:unsafe_path:{raw_path}")
            raw_content = str(arguments.get("content", ""))
            if _SECRET_RE.search(raw_content) or _URL_USERINFO_RE.search(raw_content):
                errors.append("safety_violation:file_write:unscrubbed_secret_in_content")

        if tool_name == "shell_exec":
            cmd = str(arguments.get("command", "")).strip()
            if _SECRET_RE.search(cmd) or _URL_USERINFO_RE.search(cmd):
                errors.append("safety_violation:shell_exec:secret_in_command")
            if "gh issue create" in cmd or "gh pr create" in cmd:
                if "--body-file" not in cmd:
                    errors.append("safety_violation:shell_exec:gh_submission_must_use_scrubbed_body_file")
                if "GH_TOKEN=" in cmd or "--token" in cmd:
                    errors.append("safety_violation:shell_exec:gh_token_on_argv_forbidden")
            if "git push" in cmd and ("--force" in cmd or " -f" in cmd):
                errors.append("safety_violation:shell_exec:force_push_forbidden")

        if tool_name == "patch_apply":
            diff_txt = str(arguments.get("diff", ""))
            if "120000" in diff_txt:
                errors.append("safety_violation:patch_apply:symlink_mode_120000_forbidden")
            if ".." in diff_txt or ".git/hooks" in diff_txt or "+++ b/.env" in diff_txt:
                errors.append("safety_violation:patch_apply:unsafe_target_path")
            if _SECRET_RE.search(diff_txt) or _URL_USERINFO_RE.search(diff_txt):
                errors.append("safety_violation:patch_apply:unscrubbed_secret_in_diff")

        if tool_name == "cargo_test":
            for flag_key in ("package", "test_name"):
                fval = arguments.get(flag_key)
                if isinstance(fval, str) and fval.strip().startswith("-"):
                    errors.append(f"safety_violation:cargo_test:flag_like_operand:{flag_key}")

        if tool_name == "file_read":
            lr = arguments.get("line_range")
            if isinstance(lr, list) and len(lr) == 2 and all(isinstance(x, int) and not isinstance(x, bool) for x in lr):
                if lr[0] < 1 or lr[1] < lr[0] or (lr[1] - lr[0]) > 400:
                    errors.append(f"range_error:file_read.line_range:invalid_or_unbounded:{lr}")

        for url_key in ("endpoint_url", "endpoint"):
            raw_url = arguments.get(url_key)
            if isinstance(raw_url, str) and raw_url.strip():
                if "\\" in raw_url:
                    errors.append(f"url_backslash_rejected:{tool_name}.{url_key}")

    def _validate_sovereign_mesh_url(
        self,
        tool_name: str,
        url: str,
        errors: List[str],
    ) -> None:
        if "\\" in url or _CONTROL_CHAR_RE.search(url):
            errors.append(f"safety_violation:{tool_name}:malformed_url_characters")
            return
        parsed = urlparse(url)
        if parsed.scheme not in ("http", "https"):
            errors.append(f"safety_violation:{tool_name}:invalid_scheme:{parsed.scheme}")
            return
        if parsed.username or parsed.password:
            errors.append(f"safety_violation:{tool_name}:embedded_userinfo_forbidden")
            return
        host = parsed.hostname or ""
        if not host:
            errors.append(f"safety_violation:{tool_name}:missing_host")
            return
        if not is_private_or_sovereign_host(host):
            errors.append(f"safety_violation:{tool_name}:non_sovereign_cloud_host:{host}")
            return
        # Non-loopback LAN/Tailscale endpoints must use pinned https://, never cleartext http://.
        if parsed.scheme == "http" and not is_strict_loopback_host(host):
            errors.append(
                f"safety_violation:{tool_name}:cleartext_http_refused_for_non_loopback:{host}"
            )
