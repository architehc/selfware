# Security Policy

## Supported Versions

| Version | Supported          |
| ------- | ------------------ |
| 0.9.x   | :white_check_mark: |
| < 0.9   | :x:                |

## Security Features

Selfware includes several security mechanisms:

### Path Validation
- All file operations are validated against allowed paths
- Symlink traversal attacks are detected
- System paths (`/etc`, `/usr`, etc.) are protected by default

### Command Filtering
- Dangerous shell commands are blocked (e.g., `rm -rf /`, `mkfs`)
- Command injection patterns are detected
- Protected branch restrictions for git operations

### Safe Defaults
- YOLO mode is disabled by default
- Force push to main/master requires explicit configuration
- Sensitive paths (`.env`, `.ssh`, `.aws`) are denied by default

## Reporting a Vulnerability

If you discover a security vulnerability, please report it responsibly:

1. **DO NOT** open a public issue
2. Email security concerns to the maintainers (see repository contact)
3. Include:
   - Description of the vulnerability
   - Steps to reproduce
   - Potential impact
   - Suggested fix (if any)

### Response Timeline

- **Acknowledgment**: Within 48 hours
- **Initial Assessment**: Within 1 week
- **Fix Timeline**: Depends on severity
  - Critical: 24-72 hours
  - High: 1-2 weeks
  - Medium: 2-4 weeks
  - Low: Next release cycle

## Security Best Practices

When using Selfware:

1. **Run with least privilege** - Don't run as root
2. **Use specific allowed paths** - Avoid `./**` in production
3. **Review before enabling YOLO** - Understand what auto-approval means
4. **Keep updated** - Security fixes are released promptly
5. **Audit tool calls** - Review what the agent is doing

### Example Secure Configuration

```toml
[safety]
# Restrict to specific directories
allowed_paths = [
    "./src/**",
    "./tests/**",
    "./docs/**",
]

# Explicit denials
denied_paths = [
    "**/.env",
    "**/.env.*",
    "**/secrets/**",
    "**/.ssh/**",
    "**/.aws/**",
]

# Protect important branches
protected_branches = ["main", "master", "production"]

# Require confirmation for destructive operations
require_confirmation = ["git push", "rm"]
```

### Audit Logging
- Every tool call is logged to JSONL files in `~/.selfware/audit/`
- Safety blocks are logged with the blocked tool and reason
- Session start/end events are tracked
- Logs include args hash (not raw args) for privacy

### Permission Grants
- Pre-authorized tool permissions with time-based expiry
- Pattern matching on tool names and resource paths
- Configurable in TOML under `[safety] permissions`
- Expired grants are automatically cleaned up

### Computer Control Safety
- Rate limited to 10 actions/second
- Dangerous key combos blocked (Ctrl+Alt+Delete, Cmd+Q, Alt+F4)
- First use per session requires explicit confirmation

## Known Limitations

1. **Shell command validation** uses regex-based pattern matching with obfuscation detection — while significantly more robust than simple string matching, extremely sophisticated obfuscation may still bypass it
2. **TOCTOU** (Time-of-Check-Time-of-Use) race conditions are mitigated by symlink chain validation and `O_NOFOLLOW` but cannot be completely eliminated in all code paths
3. **LLM output sanitization** is best-effort — malicious prompts may produce unexpected tool calls
4. **The agent runs with the same filesystem permissions as the user** — it cannot access files the user cannot access, but it CAN access all files the user can
5. **YOLO mode disables confirmation prompts** — use only in trusted, isolated environments
6. **LLM-generated code is not guaranteed to be secure** — always review generated code before deploying to production
7. **FIM (Fill-in-the-Middle) editing** constructs prompts from file content — adversarial file content could potentially influence the edit instruction

## Security Architecture & Enhancements (v0.9.x)

### Filesystem & Repository Trust Isolation
- `O_NOFOLLOW` descriptor-verified reads, hard-link (`nlink == 1`) broad-discovery guards, and symlink chain validation (capped at 40 hops)
- Private-discovery state isolation blocking automatic traversal of `.git`, `.selfware`, `.claude`, `.codex`, `.agents`, `.qwen`, and `.superpowers`
- Explicit checkout trust gating (`selfware trust`): untrusted repository-local `selfware.toml` files cannot override `[safety]` path lists, `[hooks]`, `[mcp]`, `[yolo]`, or redirect prompts/keys to remote endpoints
- Git config hardening (`apply_shell_git_env`) disabling repository-supplied `fsmonitor`, `core.hooksPath`, `filter`, and `diff` programs unless explicitly trusted

### Shell, Network, SSRF & Offline Zero-Egress Controls
- Pipeline-aware shell command validation with obfuscation, base64-execution, reverse-shell, command-substitution, and argument-injection detection
- Connection-time DNS pinning (`PinnedDnsResolver` / `resolve_to_addrs`) and `redirect::Policy::none()` across HTTP tools and model upgrade/behavior canaries to block DNS rebinding to `169.254.169.254`, `fd00:ec2::254`, loopback, or RFC1918 addresses
- Process-wide `--offline` (`SELFWARE_OFFLINE=1`) zero-egress latch blocking all non-loopback LLM, Hugging Face, and OTLP connections before DNS lookup or socket connect

### Taint Airlock, MCP Boundaries & Supply-Chain Integrity
- Capability-dropping `SessionTaintState` airlock and model-facing secret redaction (`redact_for_model`, `redact_and_bound_preview`) across tool outputs, MCP diagnostics, and process logs
- Default `RiskLevel::High` + write-gate (`SELFWARE_MCP_ALLOW_DESTRUCTIVE=1`) on MCP servers, with control/ANSI stripping and strict length/depth bounds on discovered MCP tool and resource schemas
- Mandatory pre-swap 64-hex SHA-256 verification on GGUF/runtime downloads, 8-axis + sandboxed honeypot model behavior auditing (`selfware models test --honeypot`), and Sigstore `cosign` v2+ keyless OIDC + `SHA256SUMS` verification in `scripts/install.sh` and `scripts/install.ps1`

## Security Updates

Security updates are announced via:
- GitHub Security Advisories
- Release notes
- Changelog

Enable Dependabot in your fork to receive automatic security updates.
