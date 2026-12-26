//! Secrets redaction to prevent sensitive data from leaking to logs/checkpoints

use regex::{Regex, RegexBuilder};
use std::borrow::Cow;
use std::sync::OnceLock;

/// Placeholder for redacted content
const REDACTED: &str = "[REDACTED]";

/// Maximum compiled regex size to mitigate ReDoS (catastrophic backtracking).
const REGEX_SIZE_LIMIT: usize = 1 << 20; // 1 MB

/// Common secret patterns to redact
static SECRET_PATTERNS: OnceLock<Vec<SecretPattern>> = OnceLock::new();

struct SecretPattern {
    name: &'static str,
    regex: Regex,
}

/// Try to compile a regex with a size limit to prevent ReDoS.
/// Returns `None` (and logs a warning) if the pattern fails to compile.
fn compile_pattern(name: &'static str, pattern: &str) -> Option<SecretPattern> {
    match RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .build()
    {
        Ok(regex) => Some(SecretPattern { name, regex }),
        Err(e) => {
            // Log at module level; tracing may not be initialised during OnceLock
            // init, so also use eprintln as a fallback visible in tests.
            eprintln!(
                "[redact] WARNING: secret pattern '{}' failed to compile (skipping): {}",
                name, e
            );
            None
        }
    }
}

fn get_patterns() -> &'static Vec<SecretPattern> {
    SECRET_PATTERNS.get_or_init(|| {
        let candidates: Vec<Option<SecretPattern>> = vec![
            // API Keys (generic; quoted values admit JSON escapes `\n`, `\r`, `\t`, `\"`)
            compile_pattern(
                "api_key",
                r#"(?i)(?:\\[nrt]|["']?\b)([a-z0-9_.-]*(?:api[_-]?key|apikey))\b["']?\s*[=:]\s*(?:"((?:\\.|[^"\\\r\n]){8,})"|'((?:\\.|[^'\\\r\n]){8,})'|([a-zA-Z0-9_\-]{20,}))"#,
            ),
            // Bearer tokens (not preceded by `-` as in `--bearer <val>`, which is handled by CLI span redaction)
            compile_pattern(
                "bearer_token",
                r#"(?i)(?:^|[\s:="',(\[]|\\[nrt])(bearer\s+)([a-zA-Z0-9_\-\.]{20,})"#,
            ),
            // AWS credentials
            compile_pattern("aws_access_key", r#"(?i)(AKIA[A-Z0-9]{16})"#),
            compile_pattern(
                "aws_secret_key",
                r#"(?i)(aws[_-]?secret[_-]?access[_-]?key)\s*[=:]\s*(?:"([a-zA-Z0-9/+=]{40})"|'([a-zA-Z0-9/+=]{40})'|([a-zA-Z0-9/+=]{40}))"#,
            ),
            // GitHub classic tokens (ghp_, gho_, ghu_, ghs_, ghr_) — widened to
            // match the scanner's shape (review finding #4: the scanner
            // recognized gho_/ghu_/ghs_/ghr_ that the redactor missed)
            compile_pattern("github_token", r#"(gh[pousr]_[a-zA-Z0-9_]{16,})"#),
            // GitHub fine-grained personal access tokens (github_pat_)
            compile_pattern("github_fine_grained_token", r#"(github_pat_[a-zA-Z0-9_]{22,})"#),
            // GitLab tokens (glpat-)
            compile_pattern("gitlab_token", r#"(glpat-[a-zA-Z0-9_\-]{20,})"#),
            // OpenAI/Anthropic API keys
            compile_pattern("openai_key", r#"(?:^|\\[nrt]|[^A-Za-z0-9])(sk-[a-zA-Z0-9_-]{20,})"#),
            // Telemetry/log shapes: sk-, key-, token- prefixed secrets (any
            // length ≥8 — the observability layer's log-redaction shapes)
            compile_pattern("prefixed_secret", r#"(?i)(sk-|key-|token-)[A-Za-z0-9_\-]{8,}"#),
            // Bearer tokens in Authorization headers (not CLI `--bearer`)
            compile_pattern(
                "bearer_token",
                r#"(?i)(?:^|[\s:="',(\[]|\\[nrt])bearer\s+[A-Za-z0-9_\-\.]{8,}"#,
            ),
            // Google API keys
            compile_pattern("google_api_key", r#"(AIza[a-zA-Z0-9_\-]{35})"#),
            // Stripe API keys (secret, restricted, and publishable)
            compile_pattern("stripe_key", r#"(sk_live_[a-zA-Z0-9]{24,}|rk_live_[a-zA-Z0-9]{24,}|pk_live_[a-zA-Z0-9]{24,})"#),
            // Slack tokens (xoxb-, xoxp-, xoxs-, xoxa-, xoxr-)
            compile_pattern("slack_token", r#"(xox[bpsar]-[a-zA-Z0-9\-]+)"#),
            // Slack webhook URLs — anyone holding one can post (scanner had
            // this; the redactor missed it — review finding #4)
            compile_pattern("slack_webhook", r#"(hooks\.slack\.com/services/T[A-Z0-9]+/B[A-Z0-9]+/[A-Za-z0-9]+)"#),
            // Azure storage account keys (scanner had this; redactor missed it)
            compile_pattern("azure_account_key", r#"(AccountKey=[A-Za-z0-9+/=]{20,})"#),
            // Twilio Account SIDs (AC + 32 hex; scanner had this too)
            compile_pattern("twilio_sid", r#"(AC[0-9a-f]{32})"#),
            // Generic secret/password/passphrase patterns (`S-2` + `P1 #3` + `N1`:
            // admits `[` and `]` plus JSON escapes `\n`/`\r`/`\t`/`\"` inside quoted values
            // while `redact_secrets_with_context` skips already-redacted markers;
            // leading `\b` prevents matching English words ending in `pass` like `bypass`/`compass`).
            compile_pattern(
                "password",
                r#"(?i)(?:\\[nrt]|["']?\b)((?:[a-z0-9_.-]*(?:password|passwd|passphrase)|(?:[a-z0-9_.-]*[_.-])?(?:pwd|secret)|(?:[a-z0-9_.-]*[_.-])?pass(?:_(?:word|wd|phrase|key|token|secret|auth|cred[a-z0-9_]*|hash|str|val|value|prod|production|dev|staging|stage|stg|qa|uat|local|live|test|primary|secondary|backup|admin|root|user|db|api|[0-9]+))?|(?-i:[A-Za-z0-9]*[a-z0-9](?:Password|Passwd|Pwd|Passphrase|Secret|Pass(?:word|wd|phrase|Token|Key|Secret|Auth|Cred[a-zA-Z0-9]*|Prod|Dev|Test)?))))\b["']?\s*[=:]\s*(?:"((?:\\.|[^"\\\r\n]){6,})"|'((?:\\.|[^'\\\r\n]){6,})'|([^\s"'\[\\:=](?:[^\s"'\[\\]|\\[^nrt"'\s]){5,}))"#,
            ),
            // Private keys
            compile_pattern("private_key", r#"-----BEGIN\s+(?:[A-Z0-9]+\s+)?PRIVATE\s+KEY-----[\s\S]*?(?:-----END\s+(?:[A-Z0-9]+\s+)?PRIVATE\s+KEY-----|\z)"#),
            // Database connection strings — mongodb+srv and valkey included to
            // match the scanner's shape (review finding #4: a mongodb+srv://
            // URL with credentials sailed through output redaction)
            compile_pattern("db_connection", r#"(?i)(mongodb(\+srv)?|postgres|postgresql|mysql|redis|valkey)://[^\s"'<>]+"#),
            // JWT tokens - full three-part tokens
            compile_pattern("jwt", r#"eyJ[a-zA-Z0-9_-]*\.eyJ[a-zA-Z0-9_-]*\.[a-zA-Z0-9_-]*"#),
            // JWT-like base64 tokens (eyJ prefix is base64 for {"): catch partial/header-only
            compile_pattern("jwt_partial", r#"eyJ[a-zA-Z0-9_/+\-]{30,}"#),
            // Generic tokens/passwords/passphrases in env vars or JSON/config fields (`S-2` + `P1 #3` + `N1`)
            compile_pattern(
                "env_token",
                r#"(?i)(?:\\[nrt]|["']?\b)((?:(?:[A-Z0-9_.-]*[_.-])?(?:TOKEN|SECRET|KEY|PASSWORD|PASSWD|PWD|PASSPHRASE|CREDENTIAL|CREDENTIALS)[A-Z0-9_]*|(?:[A-Z0-9_.-]*[_.-])?PASS(?:_(?:WORD|WD|PHRASE|KEY|TOKEN|SECRET|AUTH|CRED[A-Z0-9_]*|HASH|STR|VAL|VALUE|PROD|PRODUCTION|DEV|STAGING|STAGE|STG|QA|UAT|LOCAL|LIVE|TEST|PRIMARY|SECONDARY|BACKUP|ADMIN|ROOT|USER|DB|API|[0-9]+))?|(?-i:[a-z0-9]+(?:Token|Secret|Key|Password|Passwd|Passphrase)[A-Za-z0-9_]*|[a-z0-9]+Pass(?:word|wd|phrase|Token|Key|Secret|Auth|Cred[a-zA-Z0-9]*|Prod|Dev|Test)?)))\b["']?\s*[=:]\s*(?:"((?:\\.|[^"\\\r\n]){8,})"|'((?:\\.|[^'\\\r\n]){8,})'|([^\s"'\[\\:=](?:[^\s"'\[\\]|\\[^nrt"'\s]){15,}))"#,
            ),
            // Generic high-entropy base64-encoded strings that look like API keys
            compile_pattern(
                "base64_secret",
                r#"(?i)(?:\\[nrt]|\b)((?:[a-z0-9_.-]*[_.-])?(?:key|token|secret|password|passwd|pwd|passphrase|credential|auth)|(?:[a-z0-9_.-]*[_.-])?pass(?:_(?:word|wd|phrase|key|token|secret|auth|cred[a-z0-9_]*|hash|str|val|value|prod|production|dev|staging|stage|stg|qa|uat|local|live|test|primary|secondary|backup|admin|root|user|db|api|[0-9]+))?|(?-i:[a-z0-9]+(?:Key|Token|Secret|Password|Passwd|Pwd|Passphrase|Credential|Auth|Pass(?:word|wd|phrase|Token|Key|Secret|Auth|Cred[a-zA-Z0-9]*|Prod|Dev|Test)?)))\b["']?\s*[=:]\s*(?:"([A-Za-z0-9+/=_\-]{40,})"|'([A-Za-z0-9+/=_\-]{40,})'|([A-Za-z0-9+/=_\-]{40,}))"#,
            ),
        ];
        let mut patterns: Vec<SecretPattern> = candidates.into_iter().flatten().collect();
        // Detection is the canonical minimum coverage. Keep the broader log
        // patterns above, and automatically inherit every built-in detector so
        // newly recognized vendor formats cannot silently miss redaction.
        for pattern in super::scanner::SecretScanner::default_patterns() {
            if pattern.name == "Password in Code" {
                if let Some(escaped_pw) = compile_pattern(
                    "detected_secret",
                    r#"(?i)[a-z0-9_.-]*(password|passwd|pwd|_pass)['"]?\s*[:=]\s*(?:"(?:\\.|[^"\\\r\n]){8,}"|'(?:\\.|[^'\\\r\n]){8,}')"#,
                ) {
                    patterns.push(escaped_pw);
                    continue;
                }
            }
            let name = match pattern.name.as_str() {
                // Quoted literal detectors are safe for source too: unlike
                // broad keyword heuristics they do not match function calls.
                "Bearer Token" => "bearer_token",
                "Base64 Secret" => "base64_secret",
                _ => "detected_secret",
            };
            if let Some(regex) = pattern.compiled {
                patterns.push(SecretPattern { name, regex });
            }
        }
        patterns
    })
}

/// What kind of content is being redacted. Rust
/// source gets the conservative carve-out (glm capstone: the generic
/// keyword patterns mangle ordinary code — `let secret = compute()` — so
/// the model reads redacted source and has to reconstruct it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedactionContext {
    /// Unknown or mixed content — the full pattern set applies.
    Generic,
    /// Rust source (the trust gate's `rust_source`
    /// classification, `safety/source_context.rs:classification_for`).
    /// Log path: broad keyword heuristics are OFF. Model path: a bare
    /// `key = value` token is code and stays; QUOTED secret literals
    /// (`let password = "hunter2secret";`), key formats, PEM bodies,
    /// connection-string passwords and every scanner detector still redact.
    RustSource,
}

/// Pattern names exempted in [`RedactionContext::RustSource`] — the generic
/// keyword patterns that fire on ordinary Rust (`api_key = some_fn()`,
/// `let secret = compute()`, keyword-named consts). Everything else —
/// PEM blocks, AWS/GitHub/GitLab/Google/Stripe/Slack/OpenAI key formats,
/// sk-/key-/token- prefixes, JWTs, DB connection strings — still redacts
/// everywhere, first-party source included.
const RUST_SOURCE_EXEMPT: &[&str] = &[
    "api_key",
    "bearer_token",
    "password",
    "env_token",
    "base64_secret",
];

/// Whether `val` (inner value of a matched key/value credential) is already a
/// redaction marker (`[REDACTED]`, `[REDACTED:<kind>]`, `[REDACTED_...]`, or
/// `<pattern_name>=[REDACTED]`), preserving strict idempotency when `[` is
/// admitted inside quoted secret values (`P1 #3`).
pub(crate) fn is_already_redacted_marker_value(val: &str) -> bool {
    let t = val.trim().trim_matches(['"', '\'']);
    if t.starts_with("[REDACTED") && t.ends_with(']') {
        let inner = &t[1..t.len() - 1];
        if !inner.contains(['[', ']']) {
            return true;
        }
    }
    if let Some(prefix) = t.strip_suffix("=[REDACTED]") {
        if !prefix.is_empty()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return true;
        }
    }
    false
}

/// Whether `<param_name><after_param>` immediately following `Bearer ` is an
/// RFC 6750 / RFC 7235 `WWW-Authenticate` challenge parameter (`realm="api"`,
/// `error="invalid_token"`, `scope="read"`, `realm=api`) rather than an opaque
/// or base64-padded bearer credential.
pub(crate) fn is_bearer_challenge_param(param_name: &str, after_param: &str) -> bool {
    if param_name.is_empty()
        || !param_name
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'-')
        || param_name.eq_ignore_ascii_case("key")
        || is_sensitive_key(param_name)
    {
        return false;
    }
    let Some(rhs) = after_param.strip_prefix('=') else {
        return false;
    };
    // Base64 padding is `=` or `==` at the end of a token; a challenge
    // auth-param (`realm="selfware-api"`, `error="invalid_token"`, `realm=api`)
    // has a quoted string or parameter value immediately after `=`.
    rhs.chars()
        .next()
        .is_some_and(|c| c != '=' && !c.is_whitespace() && !matches!(c, ',' | ';' | ')' | ']'))
}

/// Redact secrets from a string with a content-classification carve-out.
pub fn redact_secrets_with_context(input: &str, context: RedactionContext) -> Cow<'_, str> {
    let mut result = Cow::Borrowed(input);

    for pattern in get_patterns() {
        if context == RedactionContext::RustSource && RUST_SOURCE_EXEMPT.contains(&pattern.name) {
            continue;
        }
        if pattern.regex.is_match(&result) {
            let replacement = format!("{}={}", pattern.name, REDACTED);
            let mut changed = false;
            let replaced = pattern
                .regex
                .replace_all(&result, |caps: &regex::Captures<'_>| {
                    let m0 = caps.get(0).expect("group 0");
                    let full = m0.as_str();
                    // Preserve a leading 2-byte JSON whitespace escape (`\n`, `\r`, `\t`)
                    // when it served as the pre-key boundary in serialized JSON text.
                    let leading_escape = if full.starts_with("\\n")
                        || full.starts_with("\\r")
                        || full.starts_with("\\t")
                    {
                        &full[..2]
                    } else {
                        ""
                    };
                    let stripped_full = &full[leading_escape.len()..];
                    if pattern.name == "bearer_token" {
                        let bearer_rel = stripped_full
                            .as_bytes()
                            .iter()
                            .position(|b| matches!(b, b'b' | b'B'))
                            .unwrap_or(0);
                        let bearer_abs = m0.start() + leading_escape.len() + bearer_rel;
                        // Skip CLI flags ending in `-bearer` / `_bearer` (`--bearer <val>`,
                        // `--oauth2-bearer <val>`), which are redacted at value-span granularity
                        // by `redact_log_credential_spans`.
                        if bearer_abs > 0
                            && matches!(result.as_bytes()[bearer_abs - 1], b'-' | b'_')
                        {
                            return full.to_string();
                        }
                        let after_scheme = stripped_full
                            .get(bearer_rel + "bearer".len()..)
                            .unwrap_or("")
                            .trim_start();
                        let after_match = &result[m0.end()..];
                        if is_bearer_challenge_param(after_scheme, after_match)
                            || (after_match.starts_with("=[REDACTED]")
                                && is_already_redacted_marker_value(&format!(
                                    "{after_scheme}=[REDACTED]"
                                )))
                        {
                            return full.to_string();
                        }
                    }
                    // Extract the value portion for key-value patterns (or inspect the última capture group)
                    // so already-redacted `[REDACTED...]` / `<kind>=[REDACTED]` markers are never re-matched.
                    let val_candidate = caps
                        .get(2)
                        .or_else(|| caps.get(3))
                        .or_else(|| caps.get(4))
                        .map(|m| m.as_str())
                        .or_else(|| {
                            stripped_full
                                .split_once(['=', ':'])
                                .map(|(_, rhs)| rhs.trim().trim_matches(['"', '\'']))
                        })
                        .unwrap_or(stripped_full);
                    if is_already_redacted_marker_value(stripped_full)
                        || is_already_redacted_marker_value(val_candidate)
                        || (!stripped_full.contains("://")
                            && is_benign_compound_secret_assignment(stripped_full))
                    {
                        full.to_string()
                    } else {
                        changed = true;
                        if leading_escape.is_empty() {
                            replacement.clone()
                        } else {
                            format!("{leading_escape}{replacement}")
                        }
                    }
                })
                .into_owned();
            if changed {
                result = Cow::Owned(replaced);
            }
        }
    }

    // Also redact any-scheme URL userinfo passwords (`https://user:pass@host`,
    // `ftp://...`, etc.), CLI basic-auth flags (`-u`, `-U`, `--user`,
    // `--proxy-user`, `--auth`, `http -a`), and sibling CLI/HTTP credential
    // shapes (`--oauth2-bearer`, `Authorization: Basic ...`, spaced
    // `--*password`, `mysql -p`, `sshpass -p`, `docker login -p`).
    if let Some(updated) = redact_log_credential_spans(&result) {
        result = Cow::Owned(updated);
    }

    if result.contains("truncated") && result.lines().any(is_shared_truncation_marker_line) {
        if let Some(updated) = redact_split_secrets_across_markers_for_log(&result) {
            result = Cow::Owned(updated);
        }
    }

    result
}

/// Redact secrets from a string
///
/// Log/telemetry redaction: broad keyword heuristics, whole-match
/// replacement. NEVER use this on text a model reads as file or command
/// content — it rewrites ordinary code (`tokens = text.split(SEP)` became
/// `env_token=[REDACTED]`). Model-facing content goes through
/// [`redact_for_model`].
pub fn redact_secrets(input: &str) -> Cow<'_, str> {
    redact_secrets_with_context(input, RedactionContext::Generic)
}

/// Shared split-argv array redaction for [`redact_json`], [`redact_json_for_model`],
/// and JSON-shaped [`redact_for_model`] inputs. Catches flag+credential pairs split
/// across adjacent array elements (`["-u", "admin:secret"]`, `["--oauth2-bearer", "tok"]`,
/// `["--password", "secret"]`, `["--passwd", ...]`, `["--http_password", ...]`,
/// `["http", "-a", "user:pass"]`, `["sshpass", "-p", "secret"]`,
/// `["docker", "login", "-p", "secret"]`), case-insensitively on long flags.
/// Returns the number of array elements redacted.
fn redact_json_argv_array(arr: &mut [serde_json::Value], for_model: bool) -> usize {
    let mut redacted_count = 0usize;
    let is_already_redacted =
        |s: &str| s.contains(REDACTED) || s.contains(MODEL_REDACTION_MARKER_PREFIX);
    let is_env_template = |s: &str| s.starts_with('$') || s.contains("{{") || s.contains("${");
    let is_port_or_url = |user: &str, pass: &str| {
        pass.starts_with("//")
            || (user.is_empty() && pass.len() <= 5 && pass.bytes().all(|b| b.is_ascii_digit()))
    };
    fn elem_basename(s: &str) -> &str {
        s.rsplit(['/', '\\']).next().unwrap_or(s)
    }

    // Track preceding command/subcommand context in a single O(n) forward pass
    // instead of rescanning `arr[..idx]` on every element.
    let mut has_httpie = false;
    let mut has_sshpass = false;
    let mut has_container = false;
    let mut has_login = false;

    for idx in 0..arr.len().saturating_sub(1) {
        let Some(flag) = arr[idx].as_str() else {
            continue;
        };

        // Precompute context updates from `arr[idx]` before any mutable borrow of
        // `arr[idx + 1]`, and apply them after processing `idx` (matching `arr[..idx]`).
        let base = elem_basename(flag);
        let mark_httpie = base.eq_ignore_ascii_case("http")
            || base.eq_ignore_ascii_case("https")
            || base.eq_ignore_ascii_case("httpie");
        let mark_sshpass = base.eq_ignore_ascii_case("sshpass");
        let mark_container = base.eq_ignore_ascii_case("docker")
            || base.eq_ignore_ascii_case("podman")
            || base.eq_ignore_ascii_case("nerdctl")
            || base.eq_ignore_ascii_case("helm")
            || base.eq_ignore_ascii_case("skopeo")
            || base.eq_ignore_ascii_case("crane");
        let mark_login = flag.eq_ignore_ascii_case("login");

        if flag.starts_with(['-', '_']) {
            let flag_norm = (flag.len() > 2).then(|| flag.to_ascii_lowercase().replace('_', "-"));
            let flag_norm_str = flag_norm.as_deref().unwrap_or("");

            let is_basic_auth_flag = matches!(flag, "-u" | "-U")
                || matches!(flag_norm_str, "--user" | "--proxy-user" | "--auth")
                || (flag == "-a" && has_httpie);

            if is_basic_auth_flag {
                if let Some(next_val) = arr[idx + 1].as_str() {
                    if !next_val.trim_start().starts_with('-') {
                        if let Some((user, pass)) = next_val.split_once(':') {
                            if !(pass.is_empty()
                                || is_uid_gid_pair(user, pass)
                                || is_port_or_url(user, pass)
                                || is_already_redacted(pass)
                                || (for_model && is_env_template(pass)))
                            {
                                let repl = if for_model {
                                    marker("password")
                                } else {
                                    REDACTED.to_string()
                                };
                                arr[idx + 1] = serde_json::Value::String(format!("{user}:{repl}"));
                                redacted_count += 1;
                            }
                        }
                    }
                }
            } else {
                let is_container_login_ctx = has_container && has_login;
                let long_flag_name = flag
                    .strip_prefix("--")
                    .filter(|s| !s.is_empty() && !s.contains(['=', ':']));
                let secret_kind: Option<&'static str> =
                    if flag_norm_str == "--oauth2-bearer" || flag_norm_str == "--bearer" {
                        Some("bearer_token")
                    } else if (flag == "-p" && (has_sshpass || is_container_login_ctx))
                        || matches!(
                            flag_norm_str,
                            "--password"
                                | "--passwd"
                                | "--passphrase"
                                | "--pass"
                                | "--http-password"
                                | "--http-passwd"
                                | "--proxy-password"
                                | "--proxy-passwd"
                                | "--ftp-password"
                                | "--ftp-passwd"
                                | "--ssh-passphrase"
                                | "--pgp-passphrase"
                                | "--db-pass"
                                | "--redis-pass"
                                | "--smtp-pass"
                        )
                    {
                        Some("password")
                    } else {
                        long_flag_name.and_then(cli_secret_flag_kind)
                    };

                if let Some(kind) = secret_kind {
                    if let Some(next_val) = arr[idx + 1].as_str() {
                        if !(next_val.is_empty()
                            || next_val.trim_start().starts_with('-')
                            || is_already_redacted(next_val)
                            || (for_model && is_env_template(next_val)))
                        {
                            let repl = if for_model {
                                marker(kind)
                            } else {
                                REDACTED.to_string()
                            };
                            arr[idx + 1] = serde_json::Value::String(repl);
                            redacted_count += 1;
                        }
                    }
                }
            }
        }

        has_httpie |= mark_httpie;
        has_sshpass |= mark_sshpass;
        has_container |= mark_container;
        has_login |= mark_login;
    }
    redacted_count
}

/// Scope tracking whether JSON traversal is visiting runtime values or a JSON Schema
/// definition subtree (`tools[].function.parameters`, `tools[].parameters`,
/// `inputSchema`, `outputSchema`, `response_format.json_schema.schema`, `$defs`,
/// `definitions`, or a heuristically recognized JSON Schema descriptor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonRedactionScope {
    /// Runtime JSON payloads (messages, tool_calls arguments, config, env/headers maps).
    RuntimeValue,
    /// JSON Schema definition subtrees where structural keywords and property names
    /// describe types rather than holding runtime secret maps.
    JsonSchema,
}

/// Returns `true` when `val` is a valid JSON Schema `"type"` value: one of the seven
/// JSON Schema primitive types or a non-empty array thereof (`["string", "null"]`).
pub fn is_valid_json_schema_type_value(val: &serde_json::Value) -> bool {
    let is_prim = |s: &str| {
        matches!(
            s,
            "object" | "string" | "integer" | "number" | "boolean" | "array" | "null"
        )
    };
    match val {
        serde_json::Value::String(s) => is_prim(s.as_str()),
        serde_json::Value::Array(arr) => {
            !arr.is_empty() && arr.iter().all(|v| v.as_str().is_some_and(is_prim))
        }
        _ => false,
    }
}

/// Returns `true` if `key` is a recognized JSON Schema keyword (Draft-04 through 2020-12,
/// OpenAPI schema extensions, or `x-*` vendor annotations).
pub fn is_known_json_schema_keyword(key: &str) -> bool {
    key.starts_with("x-")
        || matches!(
            key,
            "type"
                | "properties"
                | "patternProperties"
                | "additionalProperties"
                | "unevaluatedProperties"
                | "items"
                | "prefixItems"
                | "additionalItems"
                | "unevaluatedItems"
                | "contains"
                | "minContains"
                | "maxContains"
                | "required"
                | "dependentRequired"
                | "dependentSchemas"
                | "dependencies"
                | "propertyNames"
                | "enum"
                | "const"
                | "description"
                | "title"
                | "default"
                | "examples"
                | "example"
                | "oneOf"
                | "anyOf"
                | "allOf"
                | "not"
                | "if"
                | "then"
                | "else"
                | "format"
                | "pattern"
                | "$defs"
                | "definitions"
                | "$schema"
                | "$id"
                | "$ref"
                | "$dynamicRef"
                | "$dynamicAnchor"
                | "$anchor"
                | "$vocabulary"
                | "$comment"
                | "minimum"
                | "maximum"
                | "exclusiveMinimum"
                | "exclusiveMaximum"
                | "multipleOf"
                | "minItems"
                | "maxItems"
                | "uniqueItems"
                | "minLength"
                | "maxLength"
                | "minProperties"
                | "maxProperties"
                | "contentMediaType"
                | "contentEncoding"
                | "contentSchema"
                | "nullable"
                | "readOnly"
                | "writeOnly"
                | "deprecated"
                | "strict"
                | "discriminator"
                | "xml"
                | "externalDocs"
        )
}

/// Returns `true` for JSON Schema structural/constraint keywords whose values define
/// schema grammar/types and must NEVER be redacted.
pub fn is_json_schema_structural_unchanged_keyword(key: &str) -> bool {
    matches!(
        key,
        "type"
            | "required"
            | "dependentRequired"
            | "enum"
            | "format"
            | "pattern"
            | "$schema"
            | "$id"
            | "$ref"
            | "$dynamicRef"
            | "$dynamicAnchor"
            | "$anchor"
            | "$vocabulary"
            | "minimum"
            | "maximum"
            | "exclusiveMinimum"
            | "exclusiveMaximum"
            | "multipleOf"
            | "minItems"
            | "maxItems"
            | "uniqueItems"
            | "minLength"
            | "maxLength"
            | "minProperties"
            | "maxProperties"
            | "minContains"
            | "maxContains"
            | "nullable"
            | "readOnly"
            | "writeOnly"
            | "deprecated"
            | "strict"
            | "contentMediaType"
            | "contentEncoding"
    )
}

/// Returns `true` for JSON Schema keywords whose object values map arbitrary user-chosen
/// property/definition names (`env`, `headers`, `api_key`, `token`, `password`, `access_set`, …)
/// to child JSON Schema descriptors.
pub fn is_json_schema_map_of_subschemas_keyword(key: &str) -> bool {
    matches!(
        key,
        "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas"
    )
}

/// Returns `true` for JSON Schema keywords whose values are single child schemas
/// (Object/Bool) or arrays of child schemas.
pub fn is_json_schema_subschema_keyword(key: &str) -> bool {
    matches!(
        key,
        "additionalProperties"
            | "unevaluatedProperties"
            | "items"
            | "prefixItems"
            | "additionalItems"
            | "unevaluatedItems"
            | "contains"
            | "propertyNames"
            | "not"
            | "if"
            | "then"
            | "else"
            | "oneOf"
            | "anyOf"
            | "allOf"
            | "contentSchema"
    )
}

/// Heuristic recognizer for a JSON Schema descriptor object (`{"type": "object", "properties": ...}`,
/// `{"type": "object", "additionalProperties": {"type": "string"}}`, `{"$ref": "#/$defs/..."}`, etc.).
///
/// Requires all keys in `map` to be recognized JSON Schema keywords so runtime objects
/// holding user fields (`{"type": "string", "api_key": "sk-..."}`) cannot masquerade as schemas.
pub fn is_json_schema_descriptor(map: &serde_json::Map<String, serde_json::Value>) -> bool {
    if map.is_empty() || !map.keys().all(|k| is_known_json_schema_keyword(k)) {
        return false;
    }

    if let Some(type_val) = map.get("type") {
        if !is_valid_json_schema_type_value(type_val) {
            return false;
        }
        return map.iter().any(|(k, v)| match k.as_str() {
            "type" => false,
            "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas" => {
                v.is_object()
            }
            "additionalProperties"
            | "unevaluatedProperties"
            | "not"
            | "if"
            | "then"
            | "else"
            | "propertyNames"
            | "contains" => v.is_boolean() || v.is_object(),
            "items" | "additionalItems" | "unevaluatedItems" => {
                v.is_boolean() || v.is_object() || v.is_array()
            }
            "required" => v
                .as_array()
                .is_some_and(|arr| arr.iter().all(serde_json::Value::is_string)),
            "enum" | "examples" | "oneOf" | "anyOf" | "allOf" | "prefixItems" => v.is_array(),
            "description" | "title" | "format" | "pattern" | "$schema" | "$id" | "$ref"
            | "$comment" | "contentMediaType" | "contentEncoding" => v.is_string(),
            "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" | "multipleOf"
            | "minItems" | "maxItems" | "minLength" | "maxLength" | "minProperties"
            | "maxProperties" | "minContains" | "maxContains" => v.is_number(),
            "nullable" | "readOnly" | "writeOnly" | "deprecated" | "strict" | "uniqueItems" => {
                v.is_boolean()
            }
            "default" | "const" | "example" => true,
            _ => false,
        });
    }

    if map.get("$schema").is_some_and(serde_json::Value::is_string) {
        return true;
    }
    if map
        .get("$ref")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|s| s.starts_with('#') || s.contains("://") || s.ends_with(".json"))
    {
        return true;
    }
    for comb in ["oneOf", "anyOf", "allOf"] {
        if map
            .get(comb)
            .and_then(serde_json::Value::as_array)
            .is_some_and(|arr| {
                !arr.is_empty()
                    && arr.iter().all(|el| {
                        el.as_object().is_some_and(|m| {
                            !m.is_empty() && m.keys().all(|k| is_known_json_schema_keyword(k))
                        })
                    })
            })
        {
            return true;
        }
    }
    map.get("properties")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|props| {
            !props.is_empty()
                && props.values().all(|sub| {
                    sub.is_boolean()
                        || sub.as_object().is_some_and(|m| {
                            !m.is_empty() && m.keys().all(|k| is_known_json_schema_keyword(k))
                        })
                })
        })
}

/// Returns `true` when `val` is a non-empty object mapping definition names to JSON Schema objects
/// (used for `$defs` and `definitions` encountered at the root of a payload).
pub fn is_map_of_json_schemas(val: &serde_json::Value) -> bool {
    val.as_object().is_some_and(|m| {
        !m.is_empty()
            && m.values().all(|sub| {
                sub.is_boolean()
                    || sub.as_object().is_some_and(|sm| {
                        !sm.is_empty()
                            && sm.keys().all(|sk| is_known_json_schema_keyword(sk))
                            && (sm.get("type").is_some_and(is_valid_json_schema_type_value)
                                || is_json_schema_descriptor(sm))
                    })
            })
    })
}

/// Returns `true` when traversing child `(key, val)` inside `RuntimeValue` object `parent_map`
/// transitions into `JsonRedactionScope::JsonSchema`.
pub fn child_enters_json_schema_scope(
    parent_map: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    val: &serde_json::Value,
) -> bool {
    let Some(val_obj) = val.as_object() else {
        return false;
    };
    if matches!(
        key,
        "inputSchema" | "outputSchema" | "input_schema" | "output_schema"
    ) {
        return true;
    }
    if key == "parameters"
        && (parent_map.contains_key("name")
            || parent_map.contains_key("description")
            || parent_map.get("type").and_then(serde_json::Value::as_str) == Some("function"))
    {
        return true;
    }
    if key == "schema"
        && (parent_map.contains_key("name")
            || parent_map.contains_key("strict")
            || parent_map.get("type").and_then(serde_json::Value::as_str) == Some("json_schema"))
    {
        return true;
    }
    is_json_schema_descriptor(val_obj)
}

/// Parity predicate with `scripts/windows_agent_improve/contract.py::schema_types_are_replayable`:
/// returns `false` whenever any `"type"` value in a JSON Schema tree was corrupted by redaction
/// (`"<redacted>"`, `"[REDACTED]"`, or any string containing `REDACT` case-insensitively).
pub fn schema_types_are_replayable(node: &serde_json::Value) -> bool {
    let is_redacted_type_str =
        |s: &str| s == "<redacted>" || s == REDACTED || s.to_ascii_uppercase().contains("REDACT");
    match node {
        serde_json::Value::Object(map) => {
            if let Some(t) = map.get("type") {
                match t {
                    serde_json::Value::String(s) if is_redacted_type_str(s) => return false,
                    serde_json::Value::Array(arr)
                        if arr
                            .iter()
                            .any(|el| el.as_str().is_some_and(is_redacted_type_str)) =>
                    {
                        return false;
                    }
                    _ => {}
                }
            }
            map.values().all(schema_types_are_replayable)
        }
        serde_json::Value::Array(items) => items.iter().all(schema_types_are_replayable),
        _ => true,
    }
}

pub(crate) fn is_non_secret_standard_env_var(raw_name: &str) -> bool {
    matches!(
        raw_name.trim().to_ascii_uppercase().as_str(),
        "PATH"
            | "HOME"
            | "USER"
            | "SHELL"
            | "TERM"
            | "LANG"
            | "LC_ALL"
            | "RUST_LOG"
            | "RUST_BACKTRACE"
            | "CARGO_HOME"
            | "CARGO_TARGET_DIR"
            | "RUSTUP_HOME"
            | "NODE_ENV"
            | "NODE_PATH"
            | "PYTHONPATH"
            | "TMPDIR"
    )
}

pub(crate) fn is_non_secret_standard_header(raw_name: &str) -> bool {
    let norm: String = raw_name
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\''))
        .chars()
        .map(|c| {
            if c == '-' || c == '.' {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    matches!(
        norm.as_str(),
        "content_type"
            | "content_length"
            | "content_encoding"
            | "accept"
            | "accept_encoding"
            | "accept_language"
            | "user_agent"
            | "cache_control"
            | "connection"
            | "host"
            | "origin"
            | "referer"
    )
}

/// Scrub split CLI argv credential pairs in place for log/session-log JSON arrays.
pub(crate) fn redact_json_argv_for_logs(arr: &mut [serde_json::Value]) {
    redact_json_argv_array(arr, false);
}

/// Redact secrets from a JSON value with explicit [`JsonRedactionScope`] awareness.
pub fn redact_json_with_scope(value: &mut serde_json::Value, scope: JsonRedactionScope) {
    let effective_scope = match (scope, value.as_object()) {
        (JsonRedactionScope::RuntimeValue, Some(obj)) if is_json_schema_descriptor(obj) => {
            JsonRedactionScope::JsonSchema
        }
        _ => scope,
    };

    match effective_scope {
        JsonRedactionScope::JsonSchema => match value {
            serde_json::Value::String(s) => {
                let redacted = redact_secrets(s);
                if redacted != *s {
                    *s = redacted.into_owned();
                }
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    redact_json_with_scope(item, JsonRedactionScope::JsonSchema);
                }
            }
            serde_json::Value::Object(obj) => {
                for (key, val) in obj.iter_mut() {
                    if is_json_schema_structural_unchanged_keyword(key) {
                        continue;
                    } else if is_json_schema_map_of_subschemas_keyword(key) {
                        if let serde_json::Value::Object(sub_map) = val {
                            for (_, sub_schema) in sub_map.iter_mut() {
                                redact_json_with_scope(sub_schema, JsonRedactionScope::JsonSchema);
                            }
                        } else {
                            redact_json_with_scope(val, JsonRedactionScope::JsonSchema);
                        }
                    } else if key == "dependencies" {
                        if let serde_json::Value::Object(dep_map) = val {
                            for (_, dep_val) in dep_map.iter_mut() {
                                if dep_val.is_object() {
                                    redact_json_with_scope(dep_val, JsonRedactionScope::JsonSchema);
                                }
                            }
                        }
                    } else {
                        redact_json_with_scope(val, JsonRedactionScope::JsonSchema);
                    }
                }
            }
            _ => {}
        },
        JsonRedactionScope::RuntimeValue => match value {
            serde_json::Value::String(s) => {
                let redacted = redact_secrets(s);
                if redacted != *s {
                    *s = redacted.into_owned();
                }
            }
            serde_json::Value::Array(arr) => {
                redact_json_argv_array(arr, false);
                for item in arr {
                    redact_json_with_scope(item, JsonRedactionScope::RuntimeValue);
                }
            }
            serde_json::Value::Object(obj) => {
                let parent_snapshot = obj.clone();
                let parent_is_access_set_fn = obj
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case("access_set"));

                for (key, val) in obj.iter_mut() {
                    if child_enters_json_schema_scope(&parent_snapshot, key, val) {
                        redact_json_with_scope(val, JsonRedactionScope::JsonSchema);
                        continue;
                    }
                    if matches!(key.as_str(), "$defs" | "definitions")
                        && is_map_of_json_schemas(val)
                    {
                        if let serde_json::Value::Object(defs_map) = val {
                            for (_, sub_schema) in defs_map.iter_mut() {
                                redact_json_with_scope(sub_schema, JsonRedactionScope::JsonSchema);
                            }
                        }
                        continue;
                    }
                    if key == "arguments" {
                        match val {
                            serde_json::Value::String(s) => {
                                let trimmed = s.trim_start();
                                if (trimmed.starts_with('{') || trimmed.starts_with('['))
                                    && serde_json::from_str::<serde_json::Value>(s).is_ok()
                                {
                                    if let Ok(mut parsed) =
                                        serde_json::from_str::<serde_json::Value>(s)
                                    {
                                        let before = parsed.clone();
                                        if parent_is_access_set_fn {
                                            if let Some(v_field) = parsed
                                                .as_object_mut()
                                                .and_then(|m| m.get_mut("value"))
                                            {
                                                if !v_field.is_null() {
                                                    *v_field = serde_json::Value::String(
                                                        REDACTED.to_string(),
                                                    );
                                                }
                                            }
                                        }
                                        redact_json_with_scope(
                                            &mut parsed,
                                            JsonRedactionScope::RuntimeValue,
                                        );
                                        if parsed != before {
                                            if let Ok(encoded) = serde_json::to_string(&parsed) {
                                                *s = encoded;
                                            }
                                        }
                                        continue;
                                    }
                                }
                                let redacted = redact_secrets(s);
                                if redacted != *s {
                                    *s = redacted.into_owned();
                                }
                            }
                            serde_json::Value::Object(_) => {
                                if parent_is_access_set_fn {
                                    if let Some(v_field) =
                                        val.as_object_mut().and_then(|m| m.get_mut("value"))
                                    {
                                        if !v_field.is_null() {
                                            *v_field =
                                                serde_json::Value::String(REDACTED.to_string());
                                        }
                                    }
                                }
                                redact_json_with_scope(val, JsonRedactionScope::RuntimeValue);
                            }
                            other => {
                                redact_json_with_scope(other, JsonRedactionScope::RuntimeValue);
                            }
                        }
                        continue;
                    }
                    if key.eq_ignore_ascii_case("env") || key.eq_ignore_ascii_case("environment") {
                        if let serde_json::Value::Object(env_map) = val {
                            for (ek, ev) in env_map.iter_mut() {
                                if ev.is_null() {
                                    continue;
                                } else if is_non_secret_standard_env_var(ek) {
                                    redact_json_with_scope(ev, JsonRedactionScope::RuntimeValue);
                                } else if ev.is_string() {
                                    *ev = serde_json::Value::String(REDACTED.to_string());
                                } else {
                                    redact_json_with_scope(ev, JsonRedactionScope::RuntimeValue);
                                }
                            }
                            continue;
                        }
                    }
                    if key.eq_ignore_ascii_case("headers") {
                        if let serde_json::Value::Object(hdr_map) = val {
                            for (hk, hv) in hdr_map.iter_mut() {
                                if hv.is_null() {
                                    continue;
                                } else if is_non_secret_standard_header(hk) {
                                    redact_json_with_scope(hv, JsonRedactionScope::RuntimeValue);
                                } else if hv.is_string() {
                                    *hv = serde_json::Value::String(REDACTED.to_string());
                                } else {
                                    redact_json_with_scope(hv, JsonRedactionScope::RuntimeValue);
                                }
                            }
                            continue;
                        }
                    }
                    if key.eq_ignore_ascii_case("access_set") {
                        if let serde_json::Value::Object(inner) = val {
                            for (ik, iv) in inner.iter_mut() {
                                if ik.eq_ignore_ascii_case("value") && !iv.is_null() {
                                    *iv = serde_json::Value::String(REDACTED.to_string());
                                } else {
                                    redact_json_with_scope(iv, JsonRedactionScope::RuntimeValue);
                                }
                            }
                            continue;
                        }
                    }
                    if is_sensitive_key(key) && val.is_string() {
                        *val = serde_json::Value::String(REDACTED.to_string());
                    } else {
                        redact_json_with_scope(val, JsonRedactionScope::RuntimeValue);
                    }
                }
            }
            _ => {}
        },
    }
}

/// Redact secrets from a JSON value (recursively), preserving JSON Schema subtrees.
pub fn redact_json(value: &mut serde_json::Value) {
    redact_json_with_scope(value, JsonRedactionScope::RuntimeValue);
}

/// Redact a JSON document whose strings a model will read again, with explicit
/// [`JsonRedactionScope`] awareness so JSON Schema definitions stay intact while
/// runtime tool calls, env/headers maps, and sensitive fields are redacted.
pub fn redact_json_for_model_with_scope(value: &mut serde_json::Value, scope: JsonRedactionScope) {
    let effective_scope = match (scope, value.as_object()) {
        (JsonRedactionScope::RuntimeValue, Some(obj)) if is_json_schema_descriptor(obj) => {
            JsonRedactionScope::JsonSchema
        }
        _ => scope,
    };

    match effective_scope {
        JsonRedactionScope::JsonSchema => match value {
            serde_json::Value::String(s) => {
                let redaction = redact_for_model(s, RedactionContext::Generic);
                if redaction.redacted > 0 {
                    *s = redaction.content;
                }
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    redact_json_for_model_with_scope(item, JsonRedactionScope::JsonSchema);
                }
            }
            serde_json::Value::Object(obj) => {
                for (key, val) in obj.iter_mut() {
                    if is_json_schema_structural_unchanged_keyword(key) {
                        continue;
                    } else if is_json_schema_map_of_subschemas_keyword(key) {
                        if let serde_json::Value::Object(sub_map) = val {
                            for (_, sub_schema) in sub_map.iter_mut() {
                                redact_json_for_model_with_scope(
                                    sub_schema,
                                    JsonRedactionScope::JsonSchema,
                                );
                            }
                        } else {
                            redact_json_for_model_with_scope(val, JsonRedactionScope::JsonSchema);
                        }
                    } else if key == "dependencies" {
                        if let serde_json::Value::Object(dep_map) = val {
                            for (_, dep_val) in dep_map.iter_mut() {
                                if dep_val.is_object() {
                                    redact_json_for_model_with_scope(
                                        dep_val,
                                        JsonRedactionScope::JsonSchema,
                                    );
                                }
                            }
                        }
                    } else {
                        redact_json_for_model_with_scope(val, JsonRedactionScope::JsonSchema);
                    }
                }
            }
            _ => {}
        },
        JsonRedactionScope::RuntimeValue => match value {
            serde_json::Value::String(s) => {
                let redaction = redact_for_model(s, RedactionContext::Generic);
                if redaction.redacted > 0 {
                    *s = redaction.content;
                }
            }
            serde_json::Value::Array(arr) => {
                redact_json_argv_array(arr, true);
                for item in arr {
                    redact_json_for_model_with_scope(item, JsonRedactionScope::RuntimeValue);
                }
            }
            serde_json::Value::Object(obj) => {
                let parent_snapshot = obj.clone();
                let parent_is_access_set_fn = obj
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case("access_set"));

                for (key, val) in obj.iter_mut() {
                    if child_enters_json_schema_scope(&parent_snapshot, key, val) {
                        redact_json_for_model_with_scope(val, JsonRedactionScope::JsonSchema);
                        continue;
                    }
                    if matches!(key.as_str(), "$defs" | "definitions")
                        && is_map_of_json_schemas(val)
                    {
                        if let serde_json::Value::Object(defs_map) = val {
                            for (_, sub_schema) in defs_map.iter_mut() {
                                redact_json_for_model_with_scope(
                                    sub_schema,
                                    JsonRedactionScope::JsonSchema,
                                );
                            }
                        }
                        continue;
                    }
                    if key == "arguments" {
                        match val {
                            serde_json::Value::String(s) => {
                                let trimmed = s.trim_start();
                                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                                    if let Ok(mut parsed) =
                                        serde_json::from_str::<serde_json::Value>(s)
                                    {
                                        let before = parsed.clone();
                                        if parent_is_access_set_fn {
                                            if let Some(v_field) = parsed
                                                .as_object_mut()
                                                .and_then(|m| m.get_mut("value"))
                                            {
                                                if v_field.is_string() {
                                                    *v_field = serde_json::Value::String(
                                                        REDACTED.to_string(),
                                                    );
                                                }
                                            }
                                        }
                                        redact_json_for_model_with_scope(
                                            &mut parsed,
                                            JsonRedactionScope::RuntimeValue,
                                        );
                                        if parsed != before {
                                            if let Ok(encoded) = serde_json::to_string(&parsed) {
                                                *s = encoded;
                                            }
                                        }
                                        continue;
                                    }
                                }
                                let redaction = redact_for_model(s, RedactionContext::Generic);
                                if redaction.redacted > 0 {
                                    *s = redaction.content;
                                }
                            }
                            serde_json::Value::Object(_) => {
                                if parent_is_access_set_fn {
                                    if let Some(v_field) =
                                        val.as_object_mut().and_then(|m| m.get_mut("value"))
                                    {
                                        if v_field.is_string() {
                                            *v_field =
                                                serde_json::Value::String(REDACTED.to_string());
                                        }
                                    }
                                }
                                redact_json_for_model_with_scope(
                                    val,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            }
                            other => {
                                redact_json_for_model_with_scope(
                                    other,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            }
                        }
                        continue;
                    }
                    if key.eq_ignore_ascii_case("env") || key.eq_ignore_ascii_case("environment") {
                        if let serde_json::Value::Object(env_map) = val {
                            for (ek, ev) in env_map.iter_mut() {
                                if ev.is_null() {
                                    continue;
                                } else if is_non_secret_standard_env_var(ek) {
                                    redact_json_for_model_with_scope(
                                        ev,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                } else if ev.is_string() {
                                    *ev = serde_json::Value::String(REDACTED.to_string());
                                } else {
                                    redact_json_for_model_with_scope(
                                        ev,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                }
                            }
                            continue;
                        }
                    }
                    if key.eq_ignore_ascii_case("headers") {
                        if let serde_json::Value::Object(hdr_map) = val {
                            for (hk, hv) in hdr_map.iter_mut() {
                                if hv.is_null() {
                                    continue;
                                } else if is_non_secret_standard_header(hk) {
                                    redact_json_for_model_with_scope(
                                        hv,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                } else if hv.is_string() {
                                    *hv = serde_json::Value::String(REDACTED.to_string());
                                } else {
                                    redact_json_for_model_with_scope(
                                        hv,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                }
                            }
                            continue;
                        }
                    }
                    if key.eq_ignore_ascii_case("access_set") {
                        if let serde_json::Value::Object(inner) = val {
                            for (ik, iv) in inner.iter_mut() {
                                if ik.eq_ignore_ascii_case("value") && iv.is_string() {
                                    *iv = serde_json::Value::String(REDACTED.to_string());
                                } else {
                                    redact_json_for_model_with_scope(
                                        iv,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                }
                            }
                            continue;
                        }
                    }
                    if is_sensitive_key(key) && val.is_string() {
                        *val = serde_json::Value::String(REDACTED.to_string());
                    } else {
                        redact_json_for_model_with_scope(val, JsonRedactionScope::RuntimeValue);
                    }
                }
            }
            _ => {}
        },
    }
}

/// Redact a JSON document whose strings a model will read again — a
/// checkpoint's messages and tool results are restored into the model's
/// context on resume. String leaves go through [`redact_for_model`] (secret
/// values only, lines intact, inline markers); values under a sensitive key
/// name are replaced whole, as in [`redact_json`], while JSON Schema subtrees
/// are preserved intact.
pub fn redact_json_for_model(value: &mut serde_json::Value) {
    redact_json_for_model_with_scope(value, JsonRedactionScope::RuntimeValue);
}

/// Split `key` ONLY on explicit non-alphanumeric delimiters (`_`, `-`, `.`, `:`, `/`)
/// without splitting camelCase transitions, so mixed-case single words like
/// `"PaSsWoRd"` normalize to `["password"]` alongside [`key_words`] (`"ApiKey"` -> `["api", "key"]`).
fn delimiter_key_words(key: &str) -> Vec<String> {
    key.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|seg| !seg.is_empty())
        .map(|seg| seg.to_ascii_lowercase())
        .collect()
}

/// Shared segment-boundary secret-key classifier for JSON fields, query params,
/// and CLI flags (`A-P2-19`, shared by `safety::redact` and `api::usage`).
///
/// Matches secret terms ONLY on word-segment boundaries (`_`, `-`, `.`, `:`, or
/// camelCase) so benign keys such as `"author"`, `"tokenizer"`, `"session_id"`,
/// `"max_tokens"`, `"prompt_tokens"`, `"keyboard"`, `"sort_key"`, `"primary_key"`,
/// `"bypass"`, and `"render_pass"` are never classified as secrets.
pub(crate) fn classify_sensitive_key_kind(key: &str, allow_bare_key: bool) -> Option<&'static str> {
    let trimmed = key
        .trim()
        .trim_start_matches('-')
        .trim_matches(|c: char| matches!(c, '"' | '\''));
    if trimmed.is_empty() {
        return None;
    }

    let classify_segments = |words: &[String]| -> Option<&'static str> {
        let last = words.last()?.as_str();
        if words
            .iter()
            .any(|w| matches!(w.as_str(), "bypass" | "compass" | "surpass" | "multipass"))
            || is_token_count_metric_words(words)
        {
            return None;
        }
        // Metric, counter, boolean-enablement, and identifier suffixes describe
        // non-secret metadata (`session_id`, `token_count`, `max_tokens`, `auth_enabled`).
        if matches!(
            last,
            "id" | "ids"
                | "count"
                | "counts"
                | "total"
                | "max"
                | "min"
                | "limit"
                | "budget"
                | "len"
                | "length"
                | "size"
                | "enabled"
                | "enable"
                | "disabled"
                | "required"
                | "timeout"
                | "ttl"
                | "expiry"
                | "expires"
                | "expiration"
                | "usage"
                | "used"
                | "version"
                | "type"
                | "types"
                | "kind"
                | "mode"
                | "format"
        ) {
            return None;
        }

        if allow_bare_key && words.len() == 1 && words[0] == "key" {
            return Some("api_key");
        }

        let last_idx = words.len() - 1;
        let mut kind = None;
        for (idx, word) in words.iter().enumerate() {
            let prev = idx.checked_sub(1).map(|p| words[p].as_str());
            let next = words.get(idx + 1).map(String::as_str);
            let found = match word.as_str() {
                w if w.ends_with("password")
                    || w.ends_with("passwd")
                    || w.ends_with("passphrase")
                    || w.ends_with("passwords") =>
                {
                    Some("password")
                }
                "pwd" if prev != Some("old") => Some("password"),
                "pass"
                    if !matches!(prev, Some("render"))
                        && (idx == last_idx
                            || !matches!(
                                last,
                                "rate"
                                    | "rates"
                                    | "through"
                                    | "thru"
                                    | "by"
                                    | "over"
                                    | "under"
                                    | "test"
                                    | "tests"
                                    | "case"
                                    | "cases"
                                    | "status"
                                    | "result"
                                    | "results"
                                    | "count"
                                    | "check"
                            )) =>
                {
                    Some("password")
                }
                "secret" | "secrets" | "clientsecret" | "appsecret" | "pairingsecret" => {
                    Some("secret")
                }
                "token" | "authtoken" | "accesstoken" | "refreshtoken" | "apitoken" | "idtoken"
                | "hftoken" => Some("token"),
                w if w.ends_with("apikey")
                    || matches!(
                        w,
                        "accesskey"
                            | "secretkey"
                            | "privatekey"
                            | "sessionkey"
                            | "signingkey"
                            | "masterkey"
                            | "encryptionkey"
                            | "hmackey"
                    ) =>
                {
                    Some("api_key")
                }
                "key" if prev.is_some_and(|p| SECRET_KEY_QUALIFIERS.contains(&p)) => {
                    Some("api_key")
                }
                "private" if matches!(next, Some("key" | "keys" | "pem" | "seed")) => {
                    Some("private_key")
                }
                "seed"
                    if prev.is_some_and(|p| {
                        matches!(p, "ed25519" | "secret" | "private" | "signing" | "mnemonic")
                    }) =>
                {
                    Some("secret")
                }
                "credential" | "credentials" | "creds" => Some("credential"),
                "auth" | "authorization" | "proxyauthorization" => Some("auth"),
                "bearer" | "oauth2bearer" | "jwt" => Some("token"),
                "sig" | "signature" => Some("signature"),
                "cookie" | "cookies" | "setcookie" => Some("cookie"),
                "session"
                    if words.len() == 1
                        || prev == Some("selfware")
                        || matches!(
                            next,
                            Some("token" | "key" | "secret" | "cookie" | "cookies")
                        ) =>
                {
                    Some("cookie")
                }
                _ => None,
            };
            if found.is_some() {
                kind = found;
            }
        }
        kind
    };

    let camel_words = key_words(trimmed);
    if let Some(kind) = classify_segments(&camel_words) {
        return Some(kind);
    }
    let delim_words = delimiter_key_words(trimmed);
    if delim_words != camel_words {
        return classify_segments(&delim_words);
    }
    None
}

fn cli_secret_flag_kind(flag_without_dashes: &str) -> Option<&'static str> {
    let words = key_words(flag_without_dashes);
    let last = words.last()?.as_str();
    if KEY_METADATA_WORDS.contains(&last) {
        return None;
    }
    classify_sensitive_key_kind(flag_without_dashes, false)
}

/// Check if a JSON key name suggests sensitive credential material (`A-P2-19`).
pub(crate) fn is_sensitive_key(key: &str) -> bool {
    classify_sensitive_key_kind(key, false).is_some()
}

/// Redact file paths that might contain sensitive info
pub fn redact_path(path: &str) -> Cow<'_, str> {
    let sensitive_files = [
        ".env",
        "credentials",
        "secrets",
        ".netrc",
        ".npmrc",
        "id_rsa",
        "id_ed25519",
    ];

    for sensitive in &sensitive_files {
        if path.contains(sensitive) {
            return Cow::Owned(format!("[SENSITIVE_PATH:{}]", sensitive));
        }
    }

    Cow::Borrowed(path)
}

// ── Model-facing redaction ────────────────────────────────────────────────
//
// What a model reads as file or command content must be the content, byte for
// byte, except for a REAL secret value. The log redactor above is built for
// the opposite trade-off (over-redaction is harmless in a log line) and, run
// on serialized tool results, it rewrote ordinary code the model then
// "repaired" in edits (0.9.4 live finding: `tokens = text.split(SEP)` arrived
// as `env_token=[REDACTED]` with the newline swallowed, because `\n` inside a
// JSON string is two non-space characters the value class consumed).
//
// This redactor:
// - replaces only the secret VALUE span, never the key or the rest of the line;
// - works on real text (JSON results are redacted per string leaf), so a line
//   terminator is never part of a match and the line count is preserved;
// - matches known credential formats, every built-in scanner detector
//   (`SecretScanner::default_patterns`, inherited below), PEM/PGP/PuTTY
//   private-key bodies, credentials in any `scheme://user:pass@host` URL, and
//   literals assigned to secret-named keys — never an expression or a code
//   identifier (`api_key = get_key()`, `password_field = form["password"]`);
// - finds `KEY=value` pairs ANYWHERE on a line (0.9.5 review): after a grep
//   `path:line:` prefix, a diff marker, a `jq -R` quote, several pairs on one
//   command line, a `--flag=`; a bare value ends at whitespace;
// - marks every replacement inline as `[REDACTED:<kind>]`, so the line itself
//   says it was redacted and must not be "repaired" into the file.

/// Prefix of every model-facing redaction marker (`[REDACTED:<kind>]`).
/// Edit tools refuse to write a marker into a file that does not already carry it.
pub const MODEL_REDACTION_MARKER_PREFIX: &str = "[REDACTED:";

/// How a matched value is judged before it is redacted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueCheck {
    /// The format alone is proof (vendor prefixes, JWTs).
    Always,
    /// The secret must contain a digit (keeps prose/code identifiers that
    /// happen to share a prefix, e.g. `sk-learn-...`, out).
    Digit,
    /// Opaque credential after a scheme word (`Bearer …`): see [`token_like`].
    TokenLike,
    /// `Basic <b64>`: decodes to `user:password`.
    BasicCredential,
    /// Any literal that is not a template/placeholder or UI prose.
    Literal,
    /// A literal that is also not a code identifier/expression.
    NotCode,
}

struct FormatPattern {
    kind: &'static str,
    regex: Regex,
    check: ValueCheck,
}

/// A secret span on one line: byte range and marker kind.
type Span = (usize, usize, &'static str);

static MODEL_FORMAT_PATTERNS: OnceLock<Vec<FormatPattern>> = OnceLock::new();
static INHERITED_PATTERNS: OnceLock<Vec<FormatPattern>> = OnceLock::new();
static MODEL_PEM_BEGIN: OnceLock<Option<Regex>> = OnceLock::new();
static MODEL_PEM_END: OnceLock<Option<Regex>> = OnceLock::new();
static MODEL_ARMOR_BEGIN: OnceLock<Option<Regex>> = OnceLock::new();
static GREP_PREFIX: OnceLock<Option<Regex>> = OnceLock::new();
static ENV_CHAIN: OnceLock<Option<Regex>> = OnceLock::new();
static CLI_FLAG_TAIL: OnceLock<Option<Regex>> = OnceLock::new();
static NEXT_PAIR: OnceLock<Option<Regex>> = OnceLock::new();
static TYPE_ANNOTATION: OnceLock<Option<Regex>> = OnceLock::new();
static PUTTY_PRIVATE_LINES: OnceLock<Option<Regex>> = OnceLock::new();
static BOUND_CALL: OnceLock<Option<Regex>> = OnceLock::new();
static BOUND_ELEMENT: OnceLock<Option<Regex>> = OnceLock::new();
static BOUND_PAIR: OnceLock<Option<Regex>> = OnceLock::new();
static BOUND_WORD: OnceLock<Option<Regex>> = OnceLock::new();
static BOUND_FLAG: OnceLock<Option<Regex>> = OnceLock::new();
static PENDING_NAME: OnceLock<Option<Regex>> = OnceLock::new();
static PENDING_VALUE: OnceLock<Option<Regex>> = OnceLock::new();
static CLI_BASIC_AUTH_SPACED: OnceLock<Option<Regex>> = OnceLock::new();
static CLI_BASIC_AUTH_GLUED: OnceLock<Option<Regex>> = OnceLock::new();
static HTTPIE_BASIC_AUTH_SHORT: OnceLock<Option<Regex>> = OnceLock::new();
static LOG_CLI_SECRET_PATTERNS: OnceLock<Vec<(Regex, Option<ValueCheck>)>> = OnceLock::new();

fn build(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .build()
        .ok()
}

fn cached(cell: &'static OnceLock<Option<Regex>>, pattern: &str) -> Option<&'static Regex> {
    cell.get_or_init(|| build(pattern)).as_ref()
}

/// Credential formats. The secret span is the first capture group that
/// participated in the match.
fn model_format_patterns() -> &'static Vec<FormatPattern> {
    use ValueCheck::*;
    MODEL_FORMAT_PATTERNS.get_or_init(|| {
        let specs: &[(&str, &str, ValueCheck)] = &[
            (
                "openai_key",
                r"(?:^|[^A-Za-z0-9_-])(sk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,})",
                Digit,
            ),
            ("github_token", r"\b(gh[pousr]_[A-Za-z0-9_]{16,})", Always),
            ("github_token", r"\b(github_pat_[A-Za-z0-9_]{22,})", Always),
            ("gitlab_token", r"\b(glpat-[A-Za-z0-9_\-]{20,})", Always),
            ("npm_token", r"\b(npm_[A-Za-z0-9]{30,})", Always),
            ("pypi_token", r"\b(pypi-AgE[A-Za-z0-9_\-]{20,})", Always),
            ("huggingface_token", r"\b(hf_[A-Za-z0-9]{30,})", Always),
            ("aws_access_key", r"\b((?:AKIA|ASIA)[0-9A-Z]{16})\b", Always),
            (
                "aws_secret_key",
                r#"(?i)aws.{0,24}?['"]([0-9a-zA-Z/+]{40})['"]"#,
                Digit,
            ),
            ("google_api_key", r"\b(AIza[A-Za-z0-9_\-]{35})", Always),
            (
                "stripe_key",
                r"\b((?:sk|rk|pk)_(?:live|test)_[A-Za-z0-9]{16,})",
                Always,
            ),
            ("webhook_secret", r"\b(whsec_[A-Za-z0-9+/=]{20,})", Always),
            (
                "slack_token",
                r"\b(xox[abcdeprs](?:\.xox[abcdeprs])?-[0-9A-Za-z\-]{10,})",
                Digit,
            ),
            ("slack_token", r"\b(xapp-[0-9]+-[0-9A-Za-z\-]{10,})", Always),
            (
                "slack_webhook",
                r"hooks\.slack\.com/services/(T[A-Z0-9]+/B[A-Z0-9]+/[A-Za-z0-9]+)",
                Always,
            ),
            ("azure_account_key", r"AccountKey=([A-Za-z0-9+/=]{20,})", Always),
            // Azure SAS: the `sig=` of a SAS URL or `SharedAccessSignature=`
            // connection string (a base64 HMAC, 44+ chars). A key-driven
            // span cannot cover it — `sig` is not a secret-named key, and an
            // unquoted `SAS_TOKEN=?sv=…&sig=…` value ends at the first `&`.
            ("azure_sas", r"(?i)\bsig=([A-Za-z0-9%+/=]{40,})", Always),
            (
                "aws_signature",
                r"(?i)\bX-Amz-Signature=([0-9a-f]{64})",
                Always,
            ),
            (
                "digitalocean_token",
                r"\b(do[opr]_v1_[0-9a-f]{64})\b",
                Always,
            ),
            (
                "google_client_secret",
                r"\b(GOCSPX-[A-Za-z0-9_\-]{28,})",
                Always,
            ),
            ("twilio_sid", r"\b(AC[0-9a-f]{32})\b", Always),
            (
                "jwt",
                r"\b(eyJ[A-Za-z0-9_-]*\.eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*)",
                Always,
            ),
            ("jwt", r"\b(eyJ[A-Za-z0-9_/+\-]{30,})", Always),
            (
                "bearer_token",
                r"(?i)\bbearer[ \t]+([A-Za-z0-9_\-\.=+/~]{8,})",
                TokenLike,
            ),
            (
                "basic_auth",
                r"(?i)\bbasic[ \t]+([A-Za-z0-9+/]{8,}={0,2})",
                BasicCredential,
            ),
            (
                "authorization",
                r#"(?i)\b(?:proxy-)?authorization["']?[ \t]*[:=][ \t]*["']?(?:(?:basic|token|digest|negotiate|ntlm|apikey|sso-key)[ \t]+)?([A-Za-z0-9_\-\.=+/~]{8,})"#,
                TokenLike,
            ),
            // PuTTY key files: the MAC over the private blob.
            (
                "private_key",
                r"\bPrivate-(?:MAC|Hash):[ \t]*([0-9A-Fa-f]{16,})",
                Always,
            ),
            // `mysql -pSECRET` (the password glued to -p).
            (
                "password",
                r#"(?:^|[\s;&|(])(?:mysql|mysqldump|mysqladmin|mysqlimport|mysqlshow|mysqlcheck|mariadb)\b[^|;&\r\n]*?[ \t]-p(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"-][^\s'"]*))"#,
                Literal,
            ),
            // `aws configure set aws_secret_access_key SECRET`.
            (
                "aws_secret_key",
                r"(?i)\baws[ \t]+configure[ \t]+set[ \t]+(?:[\w.-]+\.)?(?:aws_secret_access_key|aws_session_token)[ \t]+([^\s'\x22]+)",
                Literal,
            ),
            // `curl --oauth2-bearer TOKEN`.
            (
                "bearer_token",
                r#"(?i)(?:^|[\s;&|(])--oauth2[-_]bearer(?:[ \t]+|=)(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"`]+))"#,
                Literal,
            ),
            // `sshpass -p SECRET`.
            (
                "password",
                r#"(?:^|[\s;&|(])sshpass[ \t]+-p[ \t]*(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"-][^\s'"]*))"#,
                Literal,
            ),
            // `docker login -u user -p SECRET registry` (and its relatives).
            (
                "password",
                r#"(?:^|[\s;&|(])(?:docker|podman|nerdctl|helm|skopeo|crane)\b[^|;&\r\n]*?\blogin\b[^|;&\r\n]*?[ \t]-p[ \t]*(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"-][^\s'"]*))"#,
                Literal,
            ),
            // SQL: `WITH PASSWORD '…'`, `IDENTIFIED BY '…'`.
            (
                "password",
                r#"(?i)\b(?:with(?:[ \t]+(?:encrypted|unencrypted))?[ \t]+password|identified[ \t]+(?:with[ \t]+[\w.]+[ \t]+)?by)[ \t]+(?:'([^'\r\n]+)'|"([^"\r\n]+)")"#,
                Literal,
            ),
            // .netrc: `machine HOST login USER password SECRET`.
            (
                "password",
                r#"\b(?:machine[ \t]+\S+|default)[ \t]+login[ \t]+\S+[ \t]+password[ \t]+([^\s'"`]+)"#,
                Literal,
            ),
        ];
        specs
            .iter()
            .filter_map(|(kind, pattern, check)| {
                build(pattern).map(|regex| FormatPattern {
                    kind,
                    regex,
                    check: *check,
                })
            })
            .collect()
    })
}

/// Every built-in scanner detector, applied on the model path too, so a
/// newly recognized format cannot be detected-but-delivered. The value span
/// is extracted from each match ([`inherited_value_span`]); PEM headers are
/// left to [`redact_key_blocks_in_line`], which redacts the body instead.
fn inherited_patterns() -> &'static Vec<FormatPattern> {
    use ValueCheck::*;
    INHERITED_PATTERNS.get_or_init(|| {
        super::scanner::SecretScanner::default_patterns()
            .into_iter()
            .filter_map(|pattern| {
                let (kind, check): (&'static str, ValueCheck) = match pattern.name.as_str() {
                    "Private Key" => return None,
                    "AWS Access Key" => ("aws_access_key", Always),
                    "AWS Secret Key" => ("aws_secret_key", Literal),
                    "GitHub Token" | "GitHub Fine-Grained Token" => ("github_token", Always),
                    "GitLab Token" => ("gitlab_token", Always),
                    "npm Token" => ("npm_token", Always),
                    "Generic API Key" => ("api_key", Literal),
                    "Google API Key" => ("google_api_key", Always),
                    "Stripe Key" => ("stripe_key", Always),
                    "Password in Code" => {
                        return Regex::new(
                            r#"(?i)[a-z0-9_.-]*(password|passwd|pwd|_pass)['"]?\s*[:=]\s*(?:"(?:\\.|[^"\\\r\n]){8,}"|'(?:\\.|[^'\\\r\n]){8,}')"#,
                        )
                        .ok()
                        .map(|regex| FormatPattern {
                            kind: "password",
                            regex,
                            check: Literal,
                        });
                    }
                    "Bearer Token" => ("bearer_token", TokenLike),
                    "JWT Token" | "JWT Partial" => ("jwt", Always),
                    "Database URL" => ("connection_password", Literal),
                    // Real Slack tokens carry digits; `xoxb-your-token` is docs.
                    "Slack Token" => ("slack_token", Digit),
                    "Slack Webhook" => ("slack_webhook", Always),
                    "Azure Account Key" => ("azure_account_key", Always),
                    "Azure SAS Signature" => ("azure_sas", Always),
                    "AWS Presigned URL Signature" => ("aws_signature", Always),
                    "DigitalOcean Token" => ("digitalocean_token", Always),
                    "Google OAuth Client Secret" => ("google_client_secret", Always),
                    "Twilio SID" => ("twilio_sid", Always),
                    "Base64 Secret" => ("secret", NotCode),
                    other => {
                        // A detector added later: redact it under its own
                        // name (leaked once, at init).
                        let kind = other.to_ascii_lowercase().replace([' ', '-'], "_");
                        (&*Box::leak(kind.into_boxed_str()), Literal)
                    }
                };
                pattern
                    .compiled
                    .map(|regex| FormatPattern { kind, regex, check })
            })
            .collect()
    })
}

/// The secret value inside a scanner match: a quoted literal at the end of
/// the match (`password = "…"`), else what follows the last `:`/`=`/space
/// (`auth=…`, `Bearer …`, `user:…@`), else the whole match (a bare token).
fn inherited_value_span(m: regex::Match<'_>) -> Option<(usize, usize)> {
    let s = m.as_str();
    if !s.contains("://") && is_benign_compound_secret_assignment(s) {
        return None;
    }
    let base = m.start();
    if let Some(q) = s.chars().next_back().filter(|c| matches!(c, '"' | '\'')) {
        let inner_end = s.len() - 1;
        let prefix = &s[..inner_end];
        let mut last_unescaped_open = None;
        let mut chars = prefix.char_indices();
        while let Some((idx, ch)) = chars.next() {
            if ch == '\\' {
                let _ = chars.next();
                continue;
            }
            if ch == q {
                last_unescaped_open = Some(idx);
            }
        }
        let open = last_unescaped_open?;
        return (open + 1 < inner_end).then_some((base + open + 1, base + inner_end));
    }
    let body = s.strip_suffix('@').unwrap_or(s);
    let mut start = body
        .rfind(|c: char| c.is_whitespace() || c == ':' || c == '=')
        .map_or(0, |i| {
            i + body[i..].chars().next().map_or(1, char::len_utf8)
        });
    if body[start..].starts_with(['"', '\'']) {
        start += 1;
    }
    (start < body.len()).then_some((base + start, base + body.len()))
}

fn pem_begin() -> Option<&'static Regex> {
    cached(
        &MODEL_PEM_BEGIN,
        r"-----BEGIN(?:[ A-Z0-9_-]*?(?:PRIVATE KEY|SECRET KEY|AGE[- ]SECRET[- ]KEY))(?: BLOCK)?-----",
    )
}

fn pem_end() -> Option<&'static Regex> {
    cached(
        &MODEL_PEM_END,
        r"-----END(?:[ A-Z0-9_-]*?(?:PRIVATE KEY|SECRET KEY|AGE[- ]SECRET[- ]KEY))(?: BLOCK)?-----",
    )
}

/// The BEGIN line of any armored block (PEM, PGP, AGE, the four-dash RFC 4716
/// public key), private-key ones included; `pem_begin` is the subset whose
/// body is secret. Matched on `armor_text`, which may have taken one
/// leading dash for a diff marker.
fn armor_begin() -> Option<&'static Regex> {
    cached(&MODEL_ARMOR_BEGIN, r"^-{3,5} ?BEGIN [A-Z0-9 _-]+?-{4,5}")
}

/// Where a line's own text starts: after a `file_read` line-number prefix
/// (`   42\t`) and a grep/rg `path:line:` / `path:line:col:` match prefix or
/// `path-line-` context prefix.
fn logical_start(line: &str) -> usize {
    let n = crate::tools::line_numbers::numbered_prefix_len(line).unwrap_or(0);
    match cached(&GREP_PREFIX, r"^(?:[^\s:=]+:\d+:(?:\d+:)?|[^\s:=]+?-\d+-)")
        .and_then(|re| re.find(&line[n..]))
    {
        Some(m) => n + m.end(),
        None => n,
    }
}

/// Split an identifier into lowercase words (`_ - .` and camelCase).
fn key_words(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in key.chars() {
        if matches!(ch, '_' | '-' | '.' | ':') {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Last words that make a secret-named key describe something ABOUT the
/// secret (`password_field`, `token_count`, `api_key_env`, `auth_url`)
/// rather than hold it.
const KEY_METADATA_WORDS: &[&str] = &[
    "field",
    "fields",
    "label",
    "placeholder",
    "hint",
    "prompt",
    "message",
    "msg",
    "error",
    "err",
    "errors",
    "name",
    "names",
    "path",
    "paths",
    "file",
    "filename",
    "files",
    "dir",
    "directory",
    "url",
    "uri",
    "urls",
    "endpoint",
    "host",
    "type",
    "types",
    "kind",
    "count",
    "len",
    "length",
    "size",
    "env",
    "var",
    "vars",
    "stdin",
    "header",
    "headers",
    "param",
    "params",
    "policy",
    "regex",
    "re",
    "pattern",
    "min",
    "max",
    "limit",
    "budget",
    "required",
    "enabled",
    "enable",
    "disabled",
    "expiry",
    "expires",
    "expiration",
    "exp",
    "ttl",
    "timeout",
    "lifetime",
    "format",
    "fmt",
    "mode",
    "strength",
    "id",
    "ids",
    "index",
    "idx",
    "col",
    "column",
    "prefix",
    "suffix",
    "algorithm",
    "algo",
    "alg",
    "sock",
    "socket",
    "helper",
    "cmd",
    "command",
    "provider",
    "source",
    "method",
    "methods",
    "backend",
    "flag",
    "flags",
    "option",
    "options",
    "opts",
    "validator",
    "validation",
    "valid",
    "changed",
    "updated",
    "created",
    "at",
    "time",
    "date",
    "version",
    "usage",
    "used",
    "scope",
    "scopes",
    "issuer",
    "audience",
    "user",
    "username",
    "login",
    "ref",
    "arn",
    "location",
    "help",
    "description",
    "desc",
    "title",
    "text",
    "link",
    "button",
    "btn",
    "input",
    "form",
    "class",
    "style",
    "icon",
    "rule",
    "rules",
    "check",
    "schema",
    "store",
    "manager",
    "service",
    "script",
];

/// Words that follow an api/secret-ish qualifier to name a key (`api_key`,
/// `client-key-data`, `SECRET_KEY_BASE`, `HMAC_KEY`); `sort_key`,
/// `primary_key`, `public_key` name nothing secret.
const SECRET_KEY_QUALIFIERS: &[&str] = &[
    "api",
    "secret",
    "access",
    "private",
    "signing",
    "sign",
    "encryption",
    "enc",
    "master",
    "client",
    "app",
    "license",
    "service",
    "hmac",
    "session",
    "auth",
    "account",
    "shared",
    "deploy",
    "ssh",
    "gpg",
    "pgp",
    "crypto",
    "cipher",
    "storage",
    "admin",
    "root",
    "webhook",
    "jwt",
    "aes",
    "rsa",
    "subscription",
    "consumer",
    "decryption",
    "server",
    "mac",
    "x",
];

/// The secret kind a key NAMES: a secret word anywhere in it (`HMAC_KEY`,
/// `SECRET_KEY_BASE`, `API_KEY_PROD`, `_authToken`, `client-key-data`),
/// unless its last word says it describes the secret (`password_field`,
/// `token_count`). `tokens`, `sort_key`, `PWD`/`OLDPWD` name nothing secret.
pub(crate) fn is_benign_compound_secret_assignment(matched: &str) -> bool {
    let stripped =
        if matched.starts_with("\\n") || matched.starts_with("\\r") || matched.starts_with("\\t") {
            &matched[2..]
        } else {
            matched
        };
    let Some((lhs, _)) = stripped.split_once(['=', ':']) else {
        return false;
    };
    let key = lhs.trim().trim_matches(['"', '\'']);
    if key.is_empty() {
        return false;
    }
    let words = key_words(key);
    let Some(last) = words.last().map(String::as_str) else {
        return false;
    };
    if words
        .iter()
        .any(|w| matches!(w.as_str(), "bypass" | "compass" | "surpass" | "multipass"))
    {
        return true;
    }
    if KEY_METADATA_WORDS.contains(&last) || is_token_count_metric_words(&words) {
        return true;
    }
    if !key.eq_ignore_ascii_case("key") && !is_sensitive_key(key) {
        return true;
    }
    words
        .windows(2)
        .any(|pair| pair[0] == "render" && pair[1] == "pass")
        || (words.len() == 2 && words[0] == "old" && words[1] == "pwd")
}

fn secret_key_kind(key: &str) -> Option<&'static str> {
    let words = key_words(key);
    let last = words.last()?.as_str();
    if KEY_METADATA_WORDS.contains(&last)
        || words
            .iter()
            .any(|w| matches!(w.as_str(), "bypass" | "compass" | "surpass" | "multipass"))
    {
        return None;
    }
    let last_idx = words.len() - 1;
    let mut kind = None;
    for (idx, word) in words.iter().enumerate() {
        let prev = idx.checked_sub(1).map(|p| words[p].as_str());
        let found = match word.as_str() {
            w if w.ends_with("password")
                || w.ends_with("passwd")
                || w.ends_with("passphrase")
                || w.ends_with("passwords") =>
            {
                Some("password")
            }
            "pwd" if prev.is_some_and(|p| p != "old") => Some("password"),
            "pass"
                if !matches!(prev, Some("render"))
                    && (idx == last_idx
                        || !matches!(
                            last,
                            "rate"
                                | "rates"
                                | "through"
                                | "thru"
                                | "by"
                                | "over"
                                | "under"
                                | "test"
                                | "tests"
                                | "case"
                                | "cases"
                                | "status"
                                | "result"
                                | "results"
                        )) =>
            {
                Some("password")
            }
            "secret" | "clientsecret" => Some("secret"),
            "token" | "authtoken" | "accesstoken" | "refreshtoken" | "apitoken" | "idtoken" => {
                Some("token")
            }
            w if w.ends_with("apikey")
                || matches!(
                    w,
                    "accesskey"
                        | "secretkey"
                        | "privatekey"
                        | "sessionkey"
                        | "signingkey"
                        | "masterkey"
                        | "hmac"
                ) =>
            {
                Some("api_key")
            }
            "credential" | "credentials" | "creds" => Some("credential"),
            "auth" | "authorization" => Some("auth"),
            "bearer" | "jwt" => Some("token"),
            "cookie" => Some("cookie"),
            "key" if prev.is_some_and(|p| SECRET_KEY_QUALIFIERS.contains(&p)) => Some("api_key"),
            _ => None,
        };
        if found.is_some() {
            kind = found;
        }
    }
    kind
}

/// A chain of words (`access_token`, `text.split`, `phi.state.v1`,
/// `base64_secret`): each segment letters with at most three trailing
/// digits, and at most one segment carrying digits — a name, not a secret.
fn is_word_chain(value: &str) -> bool {
    if !value.contains(['_', '-', '.']) {
        return false;
    }
    let mut with_digits = 0;
    value.split(['_', '-', '.']).all(|w| {
        let letters = w.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = w.len() - letters.len();
        if digits > 0 {
            with_digits += 1;
        }
        !w.is_empty() && letters.chars().all(|c| c.is_ascii_alphabetic()) && digits <= 3
    }) && with_digits <= 1
}

/// A template, placeholder, masked or elided value — never a real secret.
fn is_placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let first = value.chars().next().unwrap_or(' ');
    let is_percent_var_template = value.len() >= 3
        && value.starts_with('%')
        && value.ends_with('%')
        && value[1..value.len() - 1]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    value.starts_with(['$', '{', '<'])
        || is_percent_var_template
        || value.contains("{{")
        || value.contains("${")
        || value.contains("$(")
        || value.contains("****")
        || value.contains("...")
        || value.contains('…')
        || lower.contains("xxxx")
        || value.contains(REDACTED)
        || value.contains(MODEL_REDACTION_MARKER_PREFIX)
        || value.chars().all(|c| c == first)
        // Documentation stand-ins (`scheme://user:pass@host`).
        || matches!(
            lower.as_str(),
            "pass" | "password" | "passwd" | "pwd" | "secret" | "changeme" | "token"
        )
}

/// UI text, not a passphrase (`"Enter your password"`).
fn is_prose(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "enter ",
        "your ",
        "please",
        "invalid",
        "must ",
        " is ",
        "the ",
        " not ",
        "incorrect",
        "wrong",
        "required",
        "%s",
        "%d",
        "{",
    ]
    .iter()
    .any(|w| lower.contains(w))
        || value.ends_with([':', '?', '.', '!'])
}

/// A filesystem path (`~/.ssh/id_rsa.pub`, `/run/secrets/db`).
fn is_path_like(value: &str) -> bool {
    if value.starts_with("~/") || value.starts_with("./") || value.starts_with("../") {
        return true;
    }
    value.starts_with('/')
        && !value.contains(['+', '='])
        && value.matches('/').count() >= 2
        && value[1..].split('/').all(|seg| {
            seg.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
        })
}

/// Is `value` code — an identifier, a dotted/`::` chain of identifiers, a
/// number or a keyword (`get_key`, `config.api_key`, `API_KEY`,
/// `next_token2`, `sha256_hex`, `None`) — rather than a literal secret? Each
/// word of an identifier is letters with at most three trailing digits, and
/// at most one word carries digits (`Zq8Xw3Lm9…` is random, not a name).
fn is_code_identifier(value: &str) -> bool {
    if value.parse::<f64>().is_ok() {
        return true;
    }
    let ident = |seg: &str| {
        let starts_ok = seg
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        if !starts_ok || !seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
        let mut words_with_digits = 0;
        key_words(seg).iter().all(|w| {
            let letters = w.trim_end_matches(|c: char| c.is_ascii_digit());
            let digits = w.len() - letters.len();
            if digits > 0 {
                words_with_digits += 1;
            }
            letters.chars().all(|c| c.is_ascii_lowercase()) && digits <= 3
        }) && words_with_digits <= 1
    };
    value.split("::").all(|part| part.split('.').all(ident))
}

/// An opaque credential after a scheme word: long, or with a digit, mixed
/// case or base64 symbols — not prose (`Bearer authentication`) or an
/// identifier chain (`Bearer token_value`).
fn token_like(value: &str) -> bool {
    let len = value.chars().count();
    if len < 8 || is_placeholder(value) || is_word_chain(value) {
        return false;
    }
    let has_upper = value.chars().any(|c| c.is_ascii_uppercase());
    let has_lower = value.chars().any(|c| c.is_ascii_lowercase());
    value.chars().any(|c| c.is_ascii_digit())
        || len >= 20
        || (len >= 12 && has_upper && has_lower)
        || value.contains(['+', '/', '=', '~'])
}

/// `Basic <b64>` whose payload is `user:password` (prose like `Basic
/// search/replace` does not decode to that; `Authorization: Basic …` is
/// redacted by the authorization pattern regardless).
fn basic_credential(value: &str) -> bool {
    use base64::Engine as _;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(value)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(value));
    decoded
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|s| s.contains(':'))
}

fn accepts(check: ValueCheck, value: &str) -> bool {
    if value.is_empty() || value.contains(MODEL_REDACTION_MARKER_PREFIX) {
        return false;
    }
    let literal =
        || !(is_placeholder(value) || (value.contains(char::is_whitespace) && is_prose(value)));
    match check {
        ValueCheck::Always => true,
        ValueCheck::Digit => value.chars().any(|c| c.is_ascii_digit()),
        ValueCheck::TokenLike => token_like(value),
        ValueCheck::BasicCredential => basic_credential(value),
        ValueCheck::Literal => literal(),
        ValueCheck::NotCode => literal() && !is_code_identifier(value) && !is_word_chain(value),
    }
}

fn has_json_escape_or_ctrl_ws(value: &str) -> bool {
    if value.contains(['\n', '\r', '\t']) {
        return true;
    }
    let bytes = value.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\\' {
            if matches!(bytes[i + 1], b'n' | b'r' | b't' | b'"' | b'\'') {
                return true;
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

fn strip_json_escapes_and_ctrl_ws(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if matches!(ch, '\n' | '\r' | '\t') {
            continue;
        }
        if ch == '\\' {
            if let Some(next) = chars.next() {
                if !matches!(next, 'n' | 'r' | 't' | '"' | '\'') {
                    out.push('\\');
                    out.push(next);
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

/// Whether a literal assigned to a secret-named key looks like a real secret
/// value rather than a name, placeholder, template, path or UI text.
/// `quoted`: a string literal, where a secret-named passphrase may contain
/// spaces or JSON escapes (`\n`, `\r`, `\t`, `\"`).
fn looks_like_secret_value(value: &str, kind: &str, quoted: bool) -> bool {
    // No upper bound: a single token of any length under a secret-named key
    // is a secret (the base64 of an RSA-4096 PEM is ~4.3k characters on one
    // kubeconfig `client-key-data:` line).
    let len = value.chars().count();
    if len < 8 || is_placeholder(value) || is_path_like(value) || value.contains("://") {
        return false;
    }
    let password_kind = kind == "password";
    let has_esc = quoted && has_json_escape_or_ctrl_ws(value);
    if has_esc {
        if is_prose(value) {
            return false;
        }
        let cleaned = strip_json_escapes_and_ctrl_ws(value);
        let cleaned_len = cleaned.chars().count();
        if cleaned_len < 6 || is_placeholder(&cleaned) || is_path_like(&cleaned) {
            return false;
        }
        if !cleaned.chars().any(char::is_whitespace) {
            if is_word_chain(&cleaned) {
                return false;
            }
            return cleaned.chars().any(|c| c.is_ascii_digit())
                || password_kind
                || kind == "secret"
                || cleaned_len >= 12;
        }
        return len <= 256;
    }
    if value.chars().any(char::is_whitespace) {
        return quoted
            && (password_kind || kind == "secret")
            && len <= 256
            && !value.contains(['\t', '\n', '\r'])
            && !is_prose(value);
    }
    // Word chains are identifiers, keys, dotted paths: `access_token`,
    // `text.split`, `refresh-token-expired`.
    if is_word_chain(value) {
        return false;
    }
    if value.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    password_kind || len >= 16
}

fn marker(kind: &str) -> String {
    format!("{MODEL_REDACTION_MARKER_PREFIX}{kind}]")
}

/// The redaction outcome for model-facing content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRedaction {
    /// The content with each secret value replaced by `[REDACTED:<kind>]`.
    pub content: String,
    /// Number of secret values replaced.
    pub redacted: usize,
}

/// Whether the rest of a BEGIN line carries key material (an escaped
/// `\nMIIE…` in a JSON string) rather than code punctuation (`";`).
fn carries_key_material(segment: &str) -> bool {
    let mut run = 0;
    segment.chars().any(|c| {
        run = if c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=') {
            run + 1
        } else {
            0
        };
        run >= 8
    })
}

/// A line's own text, trimmed, without a leading `+`/`-` diff marker: a
/// key body shown by `git_diff` is `+MIIE…`, or `-    MIIE…` inside a YAML
/// block scalar.
fn armor_text(line: &str) -> &str {
    let text = line[logical_start(line)..].trim();
    text.strip_prefix(['+', '-']).map_or(text, str::trim_start)
}

/// A line that can belong to an armored key body: base64-ish without
/// spaces, an RFC 1421 / OpenPGP armor header (`Proc-Type: …`, `Version: …`),
/// or blank.
fn is_key_body_line(line: &str) -> bool {
    let text = line[logical_start(line)..].trim();
    let body = armor_text(line);
    text.is_empty()
        || (!body.is_empty()
            && body
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-')))
        || body.split_once(": ").is_some_and(|(k, _)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "proc-type" | "dek-info" | "version" | "comment" | "hash" | "charset" | "messageid"
            )
        })
}

/// Whether `text` begins mid-stream inside a private-key block whose closing
/// `-----END … PRIVATE KEY-----` line is present in `text` (such as `tail`
/// output or a `line_range` slice reaching the end of a key). Requires every
/// line before the `END` line to be a valid key-body line and at least one to
/// carry key material, with no preceding `BEGIN` line of any kind.
fn starts_inside_terminated_pem_block(text: &str) -> bool {
    let mut trimmed = text;
    loop {
        let stripped = trimmed.trim_start_matches(['\r', '\n']);
        let first_line = stripped.lines().next().unwrap_or("");
        if !first_line.is_empty() && is_stream_truncation_marker_line(first_line) {
            let after_first = &stripped[first_line.len()..];
            trimmed = after_first.trim_start_matches(['\r', '\n']);
        } else {
            break;
        }
    }
    let Some(end) = pem_end().and_then(|re| re.find(trimmed)) else {
        return false;
    };
    let before = &trimmed[..end.start()];
    if pem_begin().is_some_and(|re| re.is_match(before))
        || armor_begin().is_some_and(|re| before.lines().any(|l| re.is_match(armor_text(l))))
    {
        return false;
    }
    let mut saw_key_material = false;
    for line in before.lines() {
        if !is_key_body_line(line) {
            return false;
        }
        if carries_key_material(armor_text(line)) {
            saw_key_material = true;
        }
    }
    saw_key_material
}

/// State for an unclosed quoted (`"..."` / `'...'`) or bracketed (`[...]`) sensitive
/// key/flag value split across a shared truncation marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnclosedSecretState {
    /// Active unclosed quote (`"` or `'`) inside the sensitive value, if any.
    pub quote: Option<char>,
    /// Enclosing unclosed bracket depth (`[` ... `]`) for a bracketed sensitive value.
    pub bracket_depth: usize,
    /// Model-facing redaction kind (`"password"`, `"secret"`, `"token"`, `"api_key"`, etc.).
    pub kind: &'static str,
}

/// Multi-line state carried from line to line — and from one JSON leaf to
/// the next under the same key, since grep matches split a PEM block (or a
/// `name:` / `value:` pair) into one leaf per line.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct KeyBlockState {
    /// Inside a PEM/PGP body (BEGIN seen, END not yet).
    in_pem: bool,
    /// PuTTY `Private-Lines` still to redact.
    putty_remaining: usize,
    /// Kind and column of the secret-named `name:` / `variable "…" {` line
    /// whose `value:` / `default =` line, at that column or deeper, has not
    /// come yet ([`binding_spans`]).
    pending_name: Option<(&'static str, usize)>,
    /// Multi-line sensitive array `[` currently open on preceding lines (`kind`, `depth`).
    pending_array: Option<(&'static str, usize)>,
    /// Unclosed quoted or bracketed sensitive KV value carried across a truncation marker.
    unclosed_secret: Option<UnclosedSecretState>,
    /// Unclosed URL userinfo (`scheme://user:secret`) carried across a truncation marker.
    unclosed_url_userinfo: bool,
}

/// Redact private-key blocks on one line while tracking `state` from the
/// start of a file (used by `file_read` `line_range` and `grep_search`).
pub(crate) fn redact_file_key_blocks_in_line(line: &str, state: &mut KeyBlockState) -> String {
    let mut count = 0usize;
    redact_key_blocks_in_line(line, state, &mut count)
}

/// Redact private-key material on one line: PEM/PGP bodies (BEGIN/END kept;
/// a body inside one JSON string becomes one marker) and PuTTY private
/// lines, one marker per body line. Without an END (truncated output) a
/// body runs while lines look like key material, so code after a BEGIN
/// string literal stays readable.
/// `text` is exactly one `[REDACTED:<kind>]` marker (surrounding
/// whitespace aside).
fn is_marker_only(text: &str) -> bool {
    let t = text.trim();
    t.strip_prefix(MODEL_REDACTION_MARKER_PREFIX)
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|kind| !kind.is_empty() && !kind.contains(['[', ']']))
}

fn redact_key_blocks_in_line(line: &str, state: &mut KeyBlockState, count: &mut usize) -> String {
    let (Some(begin), Some(end)) = (pem_begin(), pem_end()) else {
        return line.to_string();
    };
    let prefix = logical_start(line);
    let whole_line = |count: &mut usize| {
        // Blank, or already a marker (a second pass): nothing to redact.
        if line[prefix..].trim().is_empty() || is_marker_only(&line[prefix..]) {
            line.to_string()
        } else {
            *count += 1;
            format!("{}{}", &line[..prefix], marker("private_key"))
        }
    };
    if state.putty_remaining > 0 {
        state.putty_remaining -= 1;
        return whole_line(count);
    }
    if let Some(n) = putty_private_lines(line) {
        state.putty_remaining = n;
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    if state.in_pem {
        match end.find(rest) {
            Some(e) => {
                let body = &rest[..e.start()];
                let keep = prefix.min(body.len());
                out.push_str(&body[..keep]);
                // Blank, a lone diff marker, or already a marker: not a body.
                if armor_text(&body[keep..]).is_empty() || is_marker_only(&body[keep..]) {
                    out.push_str(&body[keep..]);
                } else {
                    out.push_str(&marker("private_key"));
                    *count += 1;
                }
                out.push_str(e.as_str());
                rest = &rest[e.end()..];
                state.in_pem = false;
            }
            None if is_key_body_line(line) => return whole_line(count),
            // Truncated body: this line is not key material.
            None => state.in_pem = false,
        }
    }
    while let Some(b) = begin.find(rest) {
        out.push_str(&rest[..b.end()]);
        let after = &rest[b.end()..];
        let (body, closing) = match end.find(after) {
            Some(e) => (&after[..e.start()], Some(e)),
            None => (after, None),
        };
        if carries_key_material(body) && !is_marker_only(body) {
            out.push_str(&marker("private_key"));
            *count += 1;
        } else {
            out.push_str(body);
        }
        match closing {
            Some(e) => {
                out.push_str(e.as_str());
                rest = &after[e.end()..];
            }
            None => {
                state.in_pem = true;
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// A quoted literal starting at `v` (optionally `r`/`b`/`u`/`br` prefixed,
/// or a Rust raw `r#"…"#`): the inner byte range. `f`-strings are
/// expressions and are not literals.
fn quoted_literal(line: &str, v: usize) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut p = v;
    while p < bytes.len()
        && p - v < 2
        && matches!(bytes[p], b'r' | b'b' | b'u' | b'R' | b'B' | b'U')
    {
        p += 1;
    }
    let raw = bytes[v..p].iter().any(|b| matches!(b, b'r' | b'R'));
    let mut hashes = 0;
    if raw {
        while p < bytes.len() && bytes[p] == b'#' {
            hashes += 1;
            p += 1;
        }
    }
    let q = *bytes.get(p)?;
    if !matches!(q, b'"' | b'\'' | b'`') || (p > v && q == b'`') {
        return None;
    }
    let start = p + 1;
    let mut i = start;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\\' && !raw {
            i += 2;
            continue;
        }
        if c == q && bytes[i + 1..].iter().take(hashes).all(|b| *b == b'#') {
            return (bytes.len() >= i + 1 + hashes).then_some((start, i));
        }
        i += 1;
    }
    None
}

/// A bare value starting at `v`: up to whitespace or a quote, or a `;`/`&`/`,`
/// that starts the next `key=` pair (`?token=…&x=1`, ADO `Password=…;Encrypt=…`),
/// minus trailing punctuation.
fn bare_value(line: &str, v: usize) -> (usize, usize) {
    let bytes = line.as_bytes();
    let next_pair = cached(&NEXT_PAIR, r"^[ \t]*[A-Za-z_][A-Za-z0-9_. \-]{0,40}?=");
    let mut e = v;
    while e < bytes.len() {
        let c = bytes[e];
        if c.is_ascii_whitespace() || matches!(c, b'"' | b'\'' | b'`') {
            break;
        }
        if matches!(c, b';' | b'&' | b',')
            && next_pair.is_some_and(|re| re.is_match(&line[e + 1..]))
        {
            break;
        }
        e += 1;
    }
    while e > v && matches!(bytes[e - 1], b';' | b',' | b')' | b']' | b'}' | b':' | b'.') {
        e -= 1;
    }
    (v, e)
}

/// Whether the text before a key makes `key=value` DATA (a `.env`/shell/
/// config line, a CLI flag, a diff/grep line, a `jq -R` string) rather than
/// a statement in code, for identifier-shaped values.
fn lead_is_data(line: &str, logical: usize, key_start: usize, op: &str) -> bool {
    let base = if logical <= key_start {
        logical
    } else {
        crate::tools::line_numbers::numbered_prefix_len(line)
            .unwrap_or(0)
            .min(key_start)
    };
    let lead = &line[base..key_start];
    // `--password=…`, `-password …`: a CLI flag.
    if lead == "-" || lead.ends_with("--") || lead.ends_with(" -") {
        return true;
    }
    let mut t = lead;
    // One diff marker (`+`, `-`, ` `, `<`, `>`).
    if let Some(first) = t
        .chars()
        .next()
        .filter(|c| matches!(c, '+' | '-' | ' ' | '<' | '>'))
    {
        t = &t[1..];
        if matches!(first, '<' | '>') {
            t = t.strip_prefix(' ').unwrap_or(t);
        }
    }
    t = t.strip_prefix(['"', '\'']).unwrap_or(t);
    if op == ":" {
        t = t.trim_start();
        t = t.strip_prefix("- ").unwrap_or(t).trim_start();
    } else if t.starts_with([' ', '\t']) {
        // Indented `key = value` is a statement in code.
        return false;
    }
    let t = t.trim_end();
    t.is_empty()
        || matches!(
            t,
            "export" | "set" | "setenv" | "env" | "declare -x" | "typeset -x" | "ENV" | "ARG"
                | "local" | "readonly" | "$" | "#" | "//" | ";" | "--"
        )
        || cached(
            &ENV_CHAIN,
            r"^(?:(?:export|env|set|declare\s+-x)\s+)?[A-Za-z_][A-Za-z0-9_]*=\S*(?:\s+[A-Za-z_][A-Za-z0-9_]*=\S*)*$",
        )
        .is_some_and(|re| re.is_match(t))
        || cached(&CLI_FLAG_TAIL, r"(?:^|\s)--?[A-Za-z][A-Za-z0-9_-]*$")
            .is_some_and(|re| re.is_match(t))
}

/// The secret value of `key <op> value` for a secret-named key at
/// `key_start..key_end`, if there is one.
fn assignment_value(
    line: &str,
    logical: usize,
    key_start: usize,
    key_end: usize,
    kind: &'static str,
    context: RedactionContext,
) -> Option<Span> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut p = key_end;
    let key_closed_by_quote = p < len && matches!(bytes[p], b'"' | b'\'');
    if key_closed_by_quote {
        p += 1;
    }
    let ws_start = p;
    while p < len && matches!(bytes[p], b' ' | b'\t') {
        p += 1;
    }
    let spaced_before = p > ws_start;
    let rest = &line[p..];
    let (mut op, op_len) = if rest.starts_with(":=") {
        (":=", 2)
    } else if rest.starts_with("=>") {
        ("=>", 2)
    } else if rest.starts_with('=') {
        ("=", 1)
    } else if rest.starts_with(':') {
        (":", 1)
    } else {
        return None;
    };
    let after_op = p + op_len;
    let tail = &line[after_op..];
    if (op == "=" && tail.starts_with(['=', '~'])) || (op == ":" && tail.starts_with([':', '/'])) {
        return None; // `==`, `=~`, `Type::path`, `scheme://`
    }
    let mut v = after_op;
    while v < len && matches!(bytes[v], b' ' | b'\t') {
        v += 1;
    }
    let mut spaced_after = v > after_op;
    // `NAME: Type = value` (Rust/TS/Python annotations).
    if op == ":" {
        if let Some(m) = cached(
            &TYPE_ANNOTATION,
            r#"^[A-Za-z_&'\[(<][^=;"'`]{0,80}?[ \t]=[ \t]*"#,
        )
        .and_then(|re| re.find(&line[v..]))
        {
            if !line[v + m.end()..].starts_with('=') {
                v += m.end();
                op = "=";
                spaced_after = true;
            }
        }
    }
    if v >= len {
        return None;
    }
    if let Some((inner_start, inner_end)) = quoted_literal(line, v) {
        let inner = &line[inner_start..inner_end];
        return looks_like_secret_value(inner, kind, true).then_some((
            inner_start,
            inner_end,
            kind,
        ));
    }
    // Code files: only quoted literals are data; a bare token is code.
    if context == RedactionContext::RustSource {
        return None;
    }
    let (bs, be) = bare_value(line, v);
    let value = &line[bs..be];
    if value.is_empty() || value.contains(['(', ')', '[', ']', '{', '}', '<', '>', '\\']) {
        return None; // an expression, call, index, generic type or escape sequence
    }
    let compact = op == "=" && !spaced_before && !spaced_after;
    if !compact && op != ":" {
        // A spaced bare statement must end at the value: `token = tok2 + 1`
        // is an expression.
        let rest = line[be..].trim_start_matches([';', ',', ' ', '\t']);
        let ends = rest.is_empty()
            || rest.starts_with('#')
            || rest.starts_with("//")
            || rest.starts_with("\\n")
            || rest.starts_with("\\r");
        if !ends {
            return None;
        }
    }
    if is_code_identifier(value) {
        let before_key = line[..key_start].chars().next_back();
        let header_in_string = matches!(before_key, Some('"' | '\'')) && !key_closed_by_quote;
        if !(header_in_string || lead_is_data(line, logical, key_start, op)) {
            return None;
        }
    }
    looks_like_secret_value(value, kind, false).then_some((bs, be, kind))
}

/// Every `key <op> value` with a secret-named key on the line, wherever it
/// starts (overlapping candidates are merged by the caller).
fn assignment_spans(line: &str, context: RedactionContext, spans: &mut Vec<Span>) {
    let bytes = line.as_bytes();
    let logical = logical_start(line);
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for i in 0..bytes.len() {
        let b = bytes[i];
        if !(b.is_ascii_alphabetic() || b == b'_') || (i > 0 && word(bytes[i - 1])) {
            continue;
        }
        let mut j = i;
        while j < bytes.len() && j - i < 128 && (word(bytes[j]) || matches!(bytes[j], b'.' | b'-'))
        {
            j += 1;
        }
        while j > i && matches!(bytes[j - 1], b'.' | b'-') {
            j -= 1;
        }
        // Cheap pre-check: an operator must follow the key.
        let after = line[j..]
            .trim_start_matches(['"', '\''])
            .trim_start_matches([' ', '\t']);
        if !after.starts_with([':', '=']) {
            continue;
        }
        let Some(kind) = secret_key_kind(&line[i..j]) else {
            continue;
        };
        if let Some(span) = assignment_value(line, logical, i, j, kind, context) {
            spans.push(span);
        }
    }
}

/// The value `m` bound to a secret-named key of `kind` by something other
/// than an operator, if it looks like a real secret. A quoted literal is
/// judged as one (in code files too, as in [`assignment_value`]); a bare
/// token is data here, so it is code only in a Rust file.
fn bound_span(
    text: &str,
    m: regex::Match<'_>,
    kind: &'static str,
    context: RedactionContext,
) -> Option<Span> {
    if span_is_already_redacted(text, m.start(), m.end()) {
        return None;
    }
    let quoted = m.start() > 0 && matches!(text.as_bytes()[m.start() - 1], b'"' | b'\'');
    if !quoted && context == RedactionContext::RustSource {
        return None;
    }
    looks_like_secret_value(m.as_str(), kind, quoted).then_some((m.start(), m.end(), kind))
}

/// Secret values bound to a secret-named key by something other than
/// `key <op> value`: the first argument of a call or an index
/// (`define('DB_PASSWORD', '…')`, `setdefault("API_TOKEN", "…")`,
/// `environ["DB_PASSWORD"] = "…"`), an XML element (`<password>…</password>`),
/// a name/value pair on one line (`{"name": "DB_PASSWORD", "value": "…"}`,
/// `<add key="ApiKey" value="…" />`), a word pair (Dockerfile `ENV API_KEY …`,
/// `setenv API_KEY …`) or a spaced CLI flag (`--password …`). A name/value
/// pair spread over lines (`- name: DB_PASSWORD` / `value: …`, `variable
/// "db_password" {` / `default = "…"`, a diff marker allowed) binds through
/// `state.pending_name`, which the next blank, closing, list-item or less
/// indented line drops.
fn binding_spans(
    line: &str,
    context: RedactionContext,
    state: &mut KeyBlockState,
    spans: &mut Vec<Span>,
) {
    let logical = logical_start(line);
    let text = &line[logical..];
    let shift = |span: Span| (span.0 + logical, span.1 + logical, span.2);
    // The key is the first group that participated, the value the next one.
    let keyed = [
        (
            &BOUND_CALL,
            r#"(?:\([ \t]*["']([A-Za-z_][A-Za-z0-9_.\-]*)["'][ \t]*,|\[[ \t]*["']([A-Za-z_][A-Za-z0-9_.\-]*)["'][ \t]*\][ \t]*=)[ \t]*(?:'((?:\\.|[^'\\\r\n])*)'|"((?:\\.|[^"\\\r\n])*)")"#,
        ),
        (
            &BOUND_ELEMENT,
            r"<([A-Za-z_][A-Za-z0-9_.\-]*)>[ \t]*([^<>\s]+)[ \t]*</",
        ),
        (
            &BOUND_PAIR,
            r#"(?i)\b(?:name|key)["']?[ \t]*[:=][ \t]*["']?([A-Za-z_][A-Za-z0-9_.\-]*)["']?[ \t]*,?[ \t]*["']?value["']?[ \t]*[:=][ \t]*(?:'((?:\\.|[^'\\\r\n])*)'|"((?:\\.|[^"\\\r\n])*)"|([^\s'",;)}\]\-][^\s'",;)}\]]*))"#,
        ),
        (
            &BOUND_WORD,
            r#"^[ \t]*(?:ENV|setenv)[ \t]+([A-Za-z_][A-Za-z0-9_.\-]*)[ \t]+(?:'((?:\\.|[^'\\\r\n])*)'|"((?:\\.|[^"\\\r\n])*)"|([^\s'"\-][^\s'"]*))"#,
        ),
        (
            &BOUND_FLAG,
            r#"(?:^|[ \t])--?([A-Za-z_][A-Za-z0-9_.\-]*)[ \t]+(?:'((?:\\.|[^'\\\r\n])*)'|"((?:\\.|[^"\\\r\n])*)"|([^\s'",;)}\]\-][^\s'",;)}\]]*))"#,
        ),
    ];
    for (cell, pattern) in keyed {
        let Some(re) = cached(cell, pattern) else {
            continue;
        };
        for caps in re.captures_iter(text) {
            let mut groups = caps.iter().skip(1).flatten();
            let Some(kind) = groups.next().and_then(|m| secret_key_kind(m.as_str())) else {
                continue;
            };
            let value = groups
                .next()
                .and_then(|m| bound_span(text, m, kind, context));
            spans.extend(value.map(shift));
        }
    }
    // Column of the key, past a diff marker and a list dash.
    let column = text.len() - text.trim_start_matches(['+', '-', ' ', '\t']).len();
    if let Some(caps) = cached(
        &PENDING_NAME,
        r#"(?i)^[+\-]?[ \t]*(?:(?:-[ \t]+)?["']?name["']?[ \t]*[:=][ \t]*["']?([A-Za-z_][A-Za-z0-9_.\-]*)["']?[ \t]*,?|variable[ \t]+"([A-Za-z_][A-Za-z0-9_.\-]*)"[ \t]*\{)[ \t]*(?:#.*)?$"#,
    )
    .and_then(|re| re.captures(text))
    {
        let key = caps.iter().skip(1).flatten().next();
        let kind = key.and_then(|m| secret_key_kind(m.as_str()));
        state.pending_name = kind.map(|kind| (kind, column));
    } else if let Some(caps) = cached(
        &PENDING_VALUE,
        r#"(?i)^[+\-]?[ \t]*["']?(?:value|default)["']?[ \t]*[:=][ \t]*(?:'((?:\\.|[^'\\\r\n])*)'|"((?:\\.|[^"\\\r\n])*)"|([^\s'",;)}\]\-][^\s'",;)}\]]*))"#,
    )
    .and_then(|re| re.captures(text))
    {
        if let Some((kind, _)) = state.pending_name.take().filter(|(_, c)| column >= *c) {
            let value = caps.iter().skip(1).flatten().next();
            spans.extend(
                value
                    .and_then(|m| bound_span(text, m, kind, context))
                    .map(shift),
            );
        }
    } else if text.trim().is_empty()
        || text.trim_start().starts_with(['}', ']', '-'])
        || state.pending_name.is_some_and(|(_, c)| column < c)
    {
        state.pending_name = None;
    }
}

/// Whether `user:pass` looks like a numeric Unix `UID:GID` pair (`1000:1000`,
/// `0:0`) as passed to `docker run -u 1000:1000` rather than a credential.
fn is_uid_gid_pair(user: &str, pass: &str) -> bool {
    !user.is_empty()
        && !pass.is_empty()
        && user.len() <= 5
        && pass.len() <= 5
        && user.bytes().all(|b| b.is_ascii_digit())
        && pass.bytes().all(|b| b.is_ascii_digit())
}

/// `scheme://user:PASSWORD@host` in any scheme. The userinfo runs to the
/// LAST `@` before whitespace/quotes, so a password containing `/` or `@`
/// is redacted whole.
fn collect_url_userinfo_spans(line: &str, allow_placeholders: bool, spans: &mut Vec<Span>) {
    let mut from = 0;
    while let Some(rel) = line[from..].find("://") {
        let sep = from + rel;
        from = sep + 3;
        if !line[..sep]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            continue;
        }
        let rest_start = sep + 3;
        let rest_end = line[rest_start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .map_or(line.len(), |i| rest_start + i);
        let rest = &line[rest_start..rest_end];
        let Some(at) = rest.rfind('@') else { continue };
        let userinfo = &rest[..at];
        let Some(colon) = userinfo.find(':') else {
            continue;
        };
        if userinfo[..colon].starts_with('[') || userinfo[..colon].contains(['/', '?', '#']) {
            continue;
        }
        let password = &userinfo[colon + 1..];
        let host_ok = rest[at + 1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '[');
        let port_like = {
            let digits = password.len()
                - password
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .len();
            (1..=5).contains(&digits) && password[digits..].starts_with(['/', '?', '#'])
        };
        if password.is_empty()
            || !host_ok
            || port_like
            || password.contains(REDACTED)
            || password.contains(MODEL_REDACTION_MARKER_PREFIX)
        {
            continue;
        }
        if !allow_placeholders && !accepts(ValueCheck::Literal, password) {
            continue;
        }
        let start = rest_start + colon + 1;
        spans.push((start, start + password.len(), "connection_password"));
    }
}

fn url_userinfo_spans(line: &str, spans: &mut Vec<Span>) {
    collect_url_userinfo_spans(line, false, spans);
}

/// CLI basic-auth flags carrying `user:password`: `-u`, `-U`, `--user`,
/// `--proxy-user`, `--auth` (spaced, `=`, quoted, or glued `-uuser:pass` /
/// `-Uuser:pass`), plus HTTPie `http -a user:pass`. Supports email usernames
/// (`alice@example.com:secret`) and empty usernames (`:sk_live_secret`, guarded
/// against `:port` and URLs). Matches every occurrence on the line so combined
/// `-U proxy:pw -u user:pw` redacts both credentials.
fn collect_cli_basic_auth_spans(line: &str, allow_placeholders: bool, spans: &mut Vec<Span>) {
    let patterns = [
        (
            &CLI_BASIC_AUTH_SPACED,
            r#"(?:^|[\s;&|(,\[]['"]?|\\[nrt])(?:-[uU]|(?i:--(?:proxy[-_])?user|--auth))(?:[ \t]+|=)(?:'([^\s:'"]*):([^'\r\n]+)'|"([^\s:'"]*):([^"\r\n]+)"|([^\s:'"/\\]*):([^\s'"`]+))"#,
        ),
        (
            &CLI_BASIC_AUTH_GLUED,
            r#"(?:^|[\s;&|(,\[]['"]?|\\[nrt])-[uU](?:'([^\s:'"]*):([^'\r\n]+)'|"([^\s:'"]*):([^"\r\n]+)"|([A-Za-z0-9._@+-]*):([^\s'"`]+))"#,
        ),
        (
            &HTTPIE_BASIC_AUTH_SHORT,
            r#"(?:^|[\s;&|(]|\\[nrt])https?\b[^|;&\r\n]*?[ \t]-a(?:[ \t]+|=)(?:'([^\s:'"]*):([^'\r\n]+)'|"([^\s:'"]*):([^"\r\n]+)"|([^\s:'"/\\]*):([^\s'"`]+))"#,
        ),
    ];
    for (cell, pat) in patterns {
        let Some(re) = cached(cell, pat) else {
            continue;
        };
        for caps in re.captures_iter(line) {
            let pair = [(1, 2), (3, 4), (5, 6)]
                .into_iter()
                .find_map(|(u, p)| Some((caps.get(u)?, caps.get(p)?)));
            let Some((user_m, pass_m)) = pair else {
                continue;
            };
            let user = user_m.as_str();
            let pass = pass_m.as_str();
            let is_port_or_url = pass.starts_with("//")
                || (user.is_empty() && pass.len() <= 5 && pass.bytes().all(|b| b.is_ascii_digit()));
            if pass.is_empty()
                || is_uid_gid_pair(user, pass)
                || is_port_or_url
                || span_is_already_redacted(line, pass_m.start(), pass_m.end())
            {
                continue;
            }
            if !allow_placeholders && !accepts(ValueCheck::Literal, pass) {
                continue;
            }
            spans.push((pass_m.start(), pass_m.end(), "password"));
        }
    }
}

fn log_cli_secret_patterns() -> &'static Vec<(Regex, Option<ValueCheck>)> {
    LOG_CLI_SECRET_PATTERNS.get_or_init(|| {
        let specs: &[(&str, Option<ValueCheck>)] = &[
            // `curl --oauth2-bearer TOKEN` / `--oauth2-bearer=TOKEN`.
            (
                r#"(?i)(?:^|[\s;&|(]|\\[nrt])--oauth2[-_]bearer(?:[ \t]+|=)(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"`]+))"#,
                None,
            ),
            // Spaced/equals CLI password/passphrase flags (`wget --http-password ...`,
            // `--http_password ...`, `--proxy-password ...`, `--ftp-password ...`,
            // `--password ...`, `--passwd ...`, `--passphrase ...`, `--pass ...`,
            // `--db-pass ...`, `--ssh-passphrase ...`).
            (
                r#"(?i)(?:^|[\s;&|(]|\\[nrt])--(?:[a-z0-9_-]*[-_])?(?:password|passwd|passphrase|pass)(?:[ \t]+|=)(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"`-][^\s'"`]*))"#,
                None,
            ),
            // `mysql -pSECRET` (glued to -p, including quoted passphrases with spaces).
            (
                r#"(?:^|[\s;&|(]|\\[nrt])(?:mysql|mysqldump|mysqladmin|mysqlimport|mysqlshow|mysqlcheck|mariadb)\b[^|;&\r\n]*?[ \t]-p(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"-][^\s'"]*))"#,
                None,
            ),
            // `sshpass -p SECRET` (including quoted passphrases with spaces).
            (
                r#"(?:^|[\s;&|(]|\\[nrt])sshpass[ \t]+-p[ \t]*(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"-][^\s'"]*))"#,
                None,
            ),
            // `docker login -u user -p SECRET registry` (and relatives, including spaces).
            (
                r#"(?:^|[\s;&|(]|\\[nrt])(?:docker|podman|nerdctl|helm|skopeo|crane)\b[^|;&\r\n]*?\blogin\b[^|;&\r\n]*?[ \t]-p[ \t]*(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"-][^\s'"]*))"#,
                None,
            ),
            // `Basic <base64>` (verified to decode to `user:pass`).
            (
                r"(?i)(?:\\[nrt]|\b)basic[ \t]+([A-Za-z0-9+/]{8,}={0,2})",
                Some(ValueCheck::BasicCredential),
            ),
            // `Authorization:` / `Proxy-Authorization:` header credential values.
            (
                r#"(?i)(?:\\[nrt]|\b)(?:proxy-)?authorization["']?[ \t]*[:=][ \t]*["']?(?:(?:basic|token|digest|negotiate|ntlm|apikey|sso-key)[ \t]+)?([A-Za-z0-9_\-\.=+/~]{8,})"#,
                Some(ValueCheck::TokenLike),
            ),
        ];
        specs
            .iter()
            .filter_map(|(pat, check)| build(pat).map(|re| (re, *check)))
            .collect()
    })
}

/// Whether the candidate value span `text[start..end]` is already redacted
/// (including when an unquoted regex value class stopped right before the
/// closing `]` of `[REDACTED]`, `[REDACTED:<kind>]`, `[REDACTED_...]`, or
/// `<pattern_name>=[REDACTED]`).
fn span_is_already_redacted(text: &str, start: usize, end: usize) -> bool {
    let val = &text[start..end];
    if val.contains(REDACTED)
        || val.contains(MODEL_REDACTION_MARKER_PREFIX)
        || is_already_redacted_marker_value(val)
    {
        return true;
    }
    let tail = &text[start..];
    if starts_with_closed_redaction_marker(tail).is_some() {
        return true;
    }
    text.as_bytes().get(end) == Some(&b']') && is_already_redacted_marker_value(&text[start..=end])
}

/// Collect O(N) linear-time CLI secret flag value spans (`--token <val>`,
/// `--api-key <val>`, `--apikey <val>`, `--secret <val>`, `--client-secret <val>`,
/// `--access-token <val>`, `--auth-token <val>`, `--refresh-token <val>`,
/// `--bearer <val>`, `--password <val>`, `--passwd <val>`, etc.) using the shared
/// segment-boundary secret-key classifier (`A-P2-9`). Unquoted values beginning
/// with `-` (e.g. `--token --help` or `--token --api-key VAL`) are skipped cleanly.
fn collect_log_cli_secret_flag_spans(text: &str, spans: &mut Vec<Span>) {
    static LOG_LONG_FLAG_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = LOG_LONG_FLAG_RE
        .get_or_init(|| {
            build(
                r#"(?:^|[\s;&|(,\[]['"]?|\\[nrt])--([A-Za-z0-9][A-Za-z0-9_.-]*)(?:[ \t]+|=)(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([^\s'"`-][^\s'"`,;)}\]]*))"#,
            )
        })
        .as_ref()
    else {
        return;
    };

    for caps in re.captures_iter(text) {
        let Some(flag_m) = caps.get(1) else {
            continue;
        };
        let Some(kind) = cli_secret_flag_kind(flag_m.as_str()) else {
            continue;
        };
        let Some(val_m) = caps.get(2).or_else(|| caps.get(3)).or_else(|| caps.get(4)) else {
            continue;
        };
        let val = val_m.as_str();
        if val.is_empty() || span_is_already_redacted(text, val_m.start(), val_m.end()) {
            continue;
        }
        spans.push((val_m.start(), val_m.end(), kind));
    }
}

/// Apply span-level credential redaction for logs and JSONL audit records
/// (any-scheme URL userinfo, CLI basic-auth flags, and sibling CLI/header
/// credential flags). Replaces only the secret span with `[REDACTED]` and
/// skips already-redacted markers so repeated passes are strictly idempotent.
fn redact_log_credential_spans(text: &str) -> Option<String> {
    let mut spans: Vec<Span> = Vec::new();
    collect_url_userinfo_spans(text, true, &mut spans);
    collect_cli_basic_auth_spans(text, true, &mut spans);
    collect_log_cli_secret_flag_spans(text, &mut spans);
    for (re, check) in log_cli_secret_patterns() {
        for caps in re.captures_iter(text) {
            let Some(m) = caps.iter().skip(1).flatten().next() else {
                continue;
            };
            let val = m.as_str();
            if val.is_empty() || span_is_already_redacted(text, m.start(), m.end()) {
                continue;
            }
            if let Some(vc) = check {
                if !accepts(*vc, val) {
                    continue;
                }
            }
            spans.push((m.start(), m.end(), "credential"));
        }
    }
    if spans.is_empty() {
        return None;
    }
    spans.sort_by_key(|s| (s.0, std::cmp::Reverse(s.1)));
    let mut merged: Vec<Span> = Vec::new();
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.0 < last.1 => last.1 = last.1.max(span.1),
            _ => merged.push(span),
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for (start, end, _) in merged {
        out.push_str(&text[pos..start]);
        out.push_str(REDACTED);
        pos = end;
    }
    out.push_str(&text[pos..]);
    Some(out)
}

/// `spans` minus every `[REDACTED:<kind>]` marker already on the line: a
/// marker is never a secret, and re-redacting part of one (the Database URL
/// detector read `connection_password]` in
/// `postgres://app:[REDACTED:connection_password]@db` as the password) made
/// a second pass change the text. The parts of a span outside every marker
/// are kept — nothing that was redacted before is delivered now.
fn outside_markers(line: &str, spans: Vec<Span>) -> Vec<Span> {
    let mut markers: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    while let Some(rel) = line[from..].find(MODEL_REDACTION_MARKER_PREFIX) {
        let start = from + rel;
        let body = start + MODEL_REDACTION_MARKER_PREFIX.len();
        let end = line[body..].find(']').map_or(line.len(), |i| body + i + 1);
        markers.push((start, end));
        from = end;
    }
    if markers.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    for (mut start, end, kind) in spans {
        for &(ms, me) in &markers {
            if me <= start || ms >= end {
                continue;
            }
            if ms > start {
                out.push((start, ms, kind));
            }
            start = start.max(me);
        }
        if start < end {
            out.push((start, end, kind));
        }
    }
    out
}

/// Redact one line (no terminator inside).
fn redact_line(
    line: &str,
    context: RedactionContext,
    state: &mut KeyBlockState,
    count: &mut usize,
) -> String {
    // Collect secret spans (order = marker-kind priority), then splice.
    let mut spans: Vec<Span> = Vec::new();
    for pattern in model_format_patterns() {
        for caps in pattern.regex.captures_iter(line) {
            let Some(m) = caps.iter().skip(1).flatten().next() else {
                continue;
            };
            if pattern.kind == "bearer_token" {
                if let Some(eq_rel) = m.as_str().find('=') {
                    if is_bearer_challenge_param(&m.as_str()[..eq_rel], &line[m.start() + eq_rel..])
                    {
                        continue;
                    }
                } else if is_bearer_challenge_param(m.as_str(), &line[m.end()..]) {
                    continue;
                }
            }
            if accepts(pattern.check, m.as_str()) {
                spans.push((m.start(), m.end(), pattern.kind));
            }
        }
    }
    url_userinfo_spans(line, &mut spans);
    collect_cli_basic_auth_spans(line, false, &mut spans);
    for pattern in inherited_patterns() {
        for m in pattern.regex.find_iter(line) {
            let Some((s, e)) = inherited_value_span(m) else {
                continue;
            };
            if pattern.kind == "bearer_token" && is_bearer_challenge_param(&line[s..e], &line[e..])
            {
                continue;
            }
            if accepts(pattern.check, &line[s..e]) {
                spans.push((s, e, pattern.kind));
            }
        }
    }
    assignment_spans(line, context, &mut spans);
    binding_spans(line, context, state, &mut spans);
    if spans.is_empty() {
        return line.to_string();
    }
    let mut spans = outside_markers(line, spans);
    if spans.is_empty() {
        return line.to_string();
    }
    // Merge overlaps (keep the earliest start, widest end).
    spans.sort_by_key(|s| (s.0, std::cmp::Reverse(s.1)));
    let mut merged: Vec<Span> = Vec::new();
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.0 < last.1 => last.1 = last.1.max(span.1),
            _ => merged.push(span),
        }
    }
    let mut out = String::with_capacity(line.len());
    let mut pos = 0;
    for (start, end, kind) in merged {
        out.push_str(&line[pos..start]);
        out.push_str(&marker(kind));
        *count += 1;
        pos = end;
    }
    out.push_str(&line[pos..]);
    out
}

/// `Private-Lines: N` in a PuTTY key file: the next N lines are the key.
fn putty_private_lines(line: &str) -> Option<usize> {
    let re = cached(
        &PUTTY_PRIVATE_LINES,
        r"^Private-Lines:[ \t]*(\d{1,5})[ \t]*$",
    )?;
    re.captures(&line[logical_start(line)..])
        .and_then(|c| c[1].parse().ok())
}

/// Shared predicate recognizing every tool/stream/HTTP truncation marker line (`P1-3`).
pub(crate) fn is_shared_truncation_marker_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("... [output truncated")
        || trimmed.starts_with("... [stderr truncated")
        || trimmed.starts_with("... [response body truncated")
        || trimmed.starts_with("... [truncated")
        || trimmed.starts_with("... [stream capture truncated")
        || trimmed.starts_with("[truncated at ")
        || trimmed.starts_with("[truncated, ")
        || trimmed.starts_with("[output truncated")
        || trimmed.starts_with("[stderr truncated")
        || trimmed.starts_with("[response body truncated")
        || trimmed.starts_with("[stream capture truncated")
}

#[inline]
pub(crate) fn is_stream_truncation_marker_line(line: &str) -> bool {
    is_shared_truncation_marker_line(line)
}

fn find_inline_truncation_marker(line: &str) -> Option<usize> {
    if is_shared_truncation_marker_line(line) {
        return None;
    }
    for pat in [
        "... [response body truncated",
        "... [output truncated",
        "... [stderr truncated",
        "... [stream capture truncated",
        "... [truncated, ",
        "... [truncated at ",
        "[response body truncated at ",
        "[output truncated at ",
        "[stream capture truncated at ",
    ] {
        if let Some(idx) = line.find(pat) {
            if idx > 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn next_nonblank_line_is_truncation_marker(remaining: &str) -> bool {
    for line in remaining.lines() {
        if line.trim().is_empty() {
            continue;
        }
        return is_shared_truncation_marker_line(line);
    }
    false
}

fn find_unescaped_quote(s: &str, quote: char) -> Option<usize> {
    let mut chars = s.char_indices();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            let _ = chars.next();
            continue;
        }
        if ch == quote {
            return Some(idx);
        }
    }
    None
}

fn is_token_count_metric_words(words: &[String]) -> bool {
    const METRIC_WORDS: &[&str] = &[
        "estimated",
        "before",
        "after",
        "memory",
        "context",
        "max",
        "min",
        "prompt",
        "completion",
        "total",
        "input",
        "output",
        "cached",
        "reasoning",
        "num",
        "n",
        "budget",
        "target",
        "remaining",
        "used",
        "count",
        "limit",
        "threshold",
        "window",
        "message",
        "messages",
    ];
    words.len() >= 2
        && words.iter().any(|w| w == "token" || w == "tokens")
        && words
            .iter()
            .all(|w| w == "token" || w == "tokens" || METRIC_WORDS.contains(&w.as_str()))
}

/// Whether an object field key names a genuinely sensitive credential subtree
/// (`password`, `passwd`, `passphrase`, `secret`, `api_key`, `apikey`, `access_token`,
/// `refresh_token`, `auth_token`, `token`, `bearer`, `private_key`, `client_secret`,
/// `credentials`, `authorization`, `pass`, `*_pass`, etc.) WITHOUT over-matching benign
/// diagnostic/telemetry keys (`token_count`, `prompt_tokens`, `completion_tokens`,
/// `total_tokens`, `max_tokens`, `token_budget`, `session_id`, `bypass`, `compass`).
pub(crate) fn is_sensitive_subtree_key(key: &str) -> bool {
    let words = key_words(key);
    let Some(last) = words.last().map(String::as_str) else {
        return false;
    };
    if KEY_METADATA_WORDS.contains(&last)
        || matches!(last, "threshold" | "window" | "duration" | "status")
        || is_token_count_metric_words(&words)
    {
        return false;
    }
    unclosed_secret_key_kind(key).is_some()
}

fn unclosed_secret_key_kind(key: &str) -> Option<&'static str> {
    if let Some(kind) = secret_key_kind(key) {
        return Some(kind);
    }
    let words = key_words(key);
    let last = words.last()?.as_str();
    if KEY_METADATA_WORDS.contains(&last)
        || is_token_count_metric_words(&words)
        || words
            .iter()
            .any(|w| matches!(w.as_str(), "bypass" | "compass" | "surpass" | "multipass"))
    {
        return None;
    }
    let mut kind = None;
    for (idx, word) in words.iter().enumerate() {
        let prev = idx.checked_sub(1).map(|p| words[p].as_str());
        let found = match word.as_str() {
            "passphrases" => Some("password"),
            "pwd" if !(words.len() == 2 && words[0] == "old" && words[1] == "pwd") => {
                Some("password")
            }
            "secrets" | "clientsecrets" => Some("secret"),
            "tokens" | "authtokens" | "accesstokens" | "refreshtokens" | "apitokens"
            | "idtokens" => Some("token"),
            "apikeys" | "accesskeys" | "privatekeys" | "secretkeys" => Some("api_key"),
            "keys" if prev.is_some_and(|p| SECRET_KEY_QUALIFIERS.contains(&p)) => Some("api_key"),
            "cookies" => Some("cookie"),
            "oauth2" if words.get(idx + 1).is_some_and(|w| w == "bearer") => Some("bearer_token"),
            _ => None,
        };
        if found.is_some() {
            kind = found;
        }
    }
    kind
}

fn repl_trunc_marker(kind: &str, for_model: bool) -> String {
    if for_model {
        marker(kind)
    } else {
        REDACTED.to_string()
    }
}

fn is_already_redacted_fragment(fragment: &str) -> bool {
    let t = fragment.trim();
    !t.is_empty() && (t == REDACTED || is_marker_only(t) || is_already_redacted_marker_value(t))
}

fn starts_with_closed_redaction_marker(s: &str) -> Option<usize> {
    if s.starts_with(REDACTED) {
        return Some(REDACTED.len());
    }
    if let Some(rest) = s.strip_prefix(MODEL_REDACTION_MARKER_PREFIX) {
        if let Some(close) = rest.find(']') {
            let inner = &rest[..close];
            if !inner.is_empty() && !inner.contains(['[', ']']) {
                return Some(MODEL_REDACTION_MARKER_PREFIX.len() + close + 1);
            }
        }
    }
    None
}

/// Update `pending_array` tracking on ordinary lines so multi-line JSON/TOML arrays
/// under a sensitive key (`"secrets": [\n  "head_cut`) know their enclosing array state
/// if cut before a truncation marker.
fn update_pending_sensitive_array_state(
    line: &str,
    pending_array: &mut Option<(&'static str, usize)>,
) {
    if let Some((kind, mut depth)) = *pending_array {
        let mut cur_quote: Option<char> = None;
        let mut chars = line.chars();
        while let Some(ch) = chars.next() {
            if let Some(q) = cur_quote {
                if ch == '\\' {
                    let _ = chars.next();
                } else if ch == q {
                    cur_quote = None;
                }
            } else if matches!(ch, '"' | '\'') {
                cur_quote = Some(ch);
            } else if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    *pending_array = None;
                    return;
                }
            }
        }
        *pending_array = (cur_quote.is_none() && depth > 0).then_some((kind, depth));
        return;
    }

    // Check if this line ends with `<sensitive_key> <op> [` (opening a multi-line array).
    let trimmed_end = line.trim_end();
    if !trimmed_end.ends_with('[') {
        return;
    }
    let before_bracket = trimmed_end[..trimmed_end.len() - 1].trim_end();
    let Some(before_op) = before_bracket
        .strip_suffix(":=")
        .or_else(|| before_bracket.strip_suffix("=>"))
        .or_else(|| before_bracket.strip_suffix('='))
        .or_else(|| before_bracket.strip_suffix(':'))
    else {
        return;
    };
    let key_part = before_op.trim_end().trim_end_matches(['"', '\'']);
    let key_start = key_part
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
        .map_or(0, |idx| {
            idx + key_part[idx..].chars().next().map_or(1, char::len_utf8)
        });
    let key = &key_part[key_start..];
    if let Some(kind) = unclosed_secret_key_kind(key) {
        *pending_array = Some((kind, 1));
    }
}

/// Scrub trailing unclosed URL userinfo (`scheme://user:secret_cut_before_at`) at a truncation
/// boundary, preserving benign `scheme://host:port` and IPv6 host literals.
/// Returns `(updated_line, saw_unclosed_url_userinfo, changed)`.
fn scrub_unclosed_url_userinfo_at_cut(line: &str, for_model: bool) -> (String, bool, bool) {
    let token_floor = line
        .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
        .map_or(0, |idx| {
            idx + line[idx..].chars().next().map_or(1, char::len_utf8)
        });
    let tail = &line[token_floor..];
    let Some(rel_sep) = tail.rfind("://") else {
        return (line.to_string(), false, false);
    };
    let scheme_part = &tail[..rel_sep];
    if scheme_part.is_empty()
        || !scheme_part
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return (line.to_string(), false, false);
    }
    let after_sep = &tail[rel_sep + 3..];
    let first_delim = after_sep.find(['/', '?', '#']);
    let auth_prefix = &after_sep[..first_delim.unwrap_or(after_sep.len())];
    if auth_prefix.starts_with('[') || !auth_prefix.contains(':') {
        return (line.to_string(), false, false);
    }
    let colon_idx = auth_prefix.find(':').unwrap_or(0);
    if auth_prefix[colon_idx + 1..].starts_with(':') {
        return (line.to_string(), false, false);
    }
    let at_closed = after_sep[colon_idx + 1..].rfind('@').is_some_and(|rel_at| {
        let after_at = &after_sep[colon_idx + 1 + rel_at + 1..];
        after_at
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '[')
    });
    if at_closed {
        return (line.to_string(), false, false);
    }
    if after_sep.contains(MODEL_REDACTION_MARKER_PREFIX) || after_sep.contains(REDACTED) {
        // Already scrubbed on an earlier pass; still signal unclosed URL userinfo across marker
        // so post-marker tail idempotency sees the split URL without incrementing count.
        return (line.to_string(), true, false);
    }
    let is_host_port = !auth_prefix.contains('@')
        && (first_delim.is_some() || !after_sep.contains('@'))
        && auth_prefix.split_once(':').is_some_and(|(h, p)| {
            let valid_port = !p.is_empty()
                && p.len() <= 5
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|port| port > 0);
            let plausible_host = !h.is_empty()
                && (first_delim.is_some()
                    || h.contains('.')
                    || h.eq_ignore_ascii_case("localhost"));
            valid_port && plausible_host
        });
    if is_host_port {
        return (line.to_string(), false, false);
    }
    let replace_from = token_floor + rel_sep + 3 + colon_idx + 1;
    let mut updated = String::with_capacity(replace_from + 32);
    updated.push_str(&line[..replace_from]);
    updated.push_str(&repl_trunc_marker("connection_password", for_model));
    (updated, true, true)
}

/// Inspect a bracketed sensitive value starting at `v` (`line.as_bytes()[v] == b'['`).
/// If unclosed at EOL, scrubs all elements/unclosed tail inside `[` and returns
/// `(updated_line, UnclosedSecretState, changed)`. If closed, returns `Err(end_byte_offset)`.
fn try_scrub_unclosed_bracket_value(
    line: &str,
    v: usize,
    kind: &'static str,
    for_model: bool,
) -> Result<(String, UnclosedSecretState, bool), usize> {
    if let Some(marker_len) = starts_with_closed_redaction_marker(&line[v..]) {
        return Err(v + marker_len);
    }
    let sub = &line[v + 1..];
    let mut depth = 1usize;
    let mut cur_quote: Option<(char, usize)> = None;
    let mut closed_quotes: Vec<(usize, usize)> = Vec::new();
    let mut prev_non_ws = '[';
    let mut chars = sub.char_indices();
    while let Some((rel_idx, ch)) = chars.next() {
        let abs_idx = v + 1 + rel_idx;
        if let Some((q, q_open)) = cur_quote {
            if ch == '\\' {
                let _ = chars.next();
                continue;
            }
            if ch == q {
                closed_quotes.push((q_open + 1, abs_idx));
                cur_quote = None;
                prev_non_ws = q;
            }
            continue;
        }
        if matches!(ch, '"' | '\'') {
            cur_quote = Some((ch, abs_idx));
            continue;
        }
        if ch == '[' {
            if starts_with_closed_redaction_marker(&line[abs_idx..]).is_some()
                || matches!(prev_non_ws, '[' | ',')
            {
                depth += 1;
            }
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                return Err(abs_idx + 1);
            }
        }
        if !ch.is_whitespace() {
            prev_non_ws = ch;
        }
    }

    // Unclosed bracket at EOL!
    let repl = repl_trunc_marker(kind, for_model);
    if let Some((q, q_open)) = cur_quote {
        let mut out = String::with_capacity(line.len() + 32);
        let mut pos = 0usize;
        let mut changed = false;
        for (qs, qe) in closed_quotes {
            out.push_str(&line[pos..qs]);
            let inner = &line[qs..qe];
            if inner.is_empty() || is_already_redacted_fragment(inner) {
                out.push_str(inner);
            } else {
                out.push_str(&repl);
                changed = true;
            }
            pos = qe;
        }
        let unclosed_inner_start = q_open + 1;
        out.push_str(&line[pos..unclosed_inner_start]);
        let unclosed_inner = &line[unclosed_inner_start..];
        if is_already_redacted_fragment(unclosed_inner) {
            out.push_str(unclosed_inner);
        } else {
            out.push_str(&repl);
            changed = true;
        }
        Ok((
            out,
            UnclosedSecretState {
                quote: Some(q),
                bracket_depth: depth,
                kind,
            },
            changed,
        ))
    } else {
        let inner = &line[v + 1..];
        if inner.trim().is_empty() || is_already_redacted_fragment(inner) {
            Ok((
                line.to_string(),
                UnclosedSecretState {
                    quote: None,
                    bracket_depth: depth,
                    kind,
                },
                false,
            ))
        } else {
            let mut out = String::with_capacity(v + 1 + repl.len());
            out.push_str(&line[..v + 1]);
            out.push_str(&repl);
            Ok((
                out,
                UnclosedSecretState {
                    quote: None,
                    bracket_depth: depth,
                    kind,
                },
                true,
            ))
        }
    }
}

/// Scrub an unclosed sensitive KV/flag/array value at a truncation cut boundary
/// (immediately before a shared truncation marker line, or at EOF when `allow_bare_at_eof` is true).
fn scrub_unclosed_kv_at_cut(
    line: &str,
    pending_array: Option<(&'static str, usize)>,
    allow_bare_at_eof: bool,
    for_model: bool,
) -> (String, Option<UnclosedSecretState>, usize) {
    // 1. If already inside a multi-line sensitive array (`"secrets": [\n  "head_cut`),
    //    check if this pre-marker line leaves the array or an element quote unclosed.
    if let Some((arr_kind, mut depth)) = pending_array {
        let mut cur_quote: Option<(char, usize)> = None;
        let mut chars = line.char_indices();
        while let Some((idx, ch)) = chars.next() {
            if let Some((q, _)) = cur_quote {
                if ch == '\\' {
                    let _ = chars.next();
                    continue;
                }
                if ch == q {
                    cur_quote = None;
                }
                continue;
            }
            if matches!(ch, '"' | '\'') {
                cur_quote = Some((ch, idx));
            } else if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
        }
        if depth > 0 {
            if let Some((q, q_open)) = cur_quote {
                let inner_start = q_open + 1;
                let inner = &line[inner_start..];
                let state = UnclosedSecretState {
                    quote: Some(q),
                    bracket_depth: depth,
                    kind: arr_kind,
                };
                if is_already_redacted_fragment(inner) {
                    return (line.to_string(), Some(state), 0);
                }
                let repl = repl_trunc_marker(arr_kind, for_model);
                let mut out = String::with_capacity(inner_start + repl.len());
                out.push_str(&line[..inner_start]);
                out.push_str(&repl);
                return (out, Some(state), 1);
            }
            return (
                line.to_string(),
                Some(UnclosedSecretState {
                    quote: None,
                    bracket_depth: depth,
                    kind: arr_kind,
                }),
                0,
            );
        }
    }

    let bytes = line.as_bytes();
    let len = bytes.len();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut outer_unclosed_quote: Option<char> = None;
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];

        // Handle quoted segments: either a quoted key (`"api_key": ...`), a closed quoted value
        // (skip past it so contents never false-match as keys), or an unclosed outer quote
        // (`curl -H "Authorization: Bearer head_tok` / `sh -c "DB_PASS=head_secret`).
        if matches!(b, b'"' | b'\'') {
            let q = b as char;
            if let Some(rel_close) = find_unescaped_quote(&line[i + 1..], q) {
                let close_idx = i + 1 + rel_close;
                let mut p = close_idx + 1;
                while p < len && matches!(bytes[p], b' ' | b'\t') {
                    p += 1;
                }
                let looks_like_key_op = p < len
                    && (line[p..].starts_with(":=")
                        || line[p..].starts_with("=>")
                        || (bytes[p] == b'=' && !line[p + 1..].starts_with(['=', '~']))
                        || (bytes[p] == b':' && !line[p + 1..].starts_with([':', '/'])));
                if !looks_like_key_op {
                    i = close_idx + 1;
                    continue;
                }
                // Quoted key: step inside at `i + 1` so the identifier scanner inspects it.
                i += 1;
                continue;
            }
            outer_unclosed_quote = Some(q);
            i += 1;
            continue;
        }

        // CLI basic-auth flags (`-u "admin:head_secret`, `--user 'admin:head_secret`).
        if b == b'-' && (i == 0 || !is_word(bytes[i - 1])) {
            let flag_start = i;
            let mut f_end = i;
            while f_end < len && (is_word(bytes[f_end]) || bytes[f_end] == b'-') {
                f_end += 1;
            }
            let raw_flag = &line[flag_start..f_end];
            let flag_norm = raw_flag.to_ascii_lowercase().replace('_', "-");
            let is_basic_flag = matches!(raw_flag, "-u" | "-U")
                || matches!(flag_norm.as_str(), "--user" | "--proxy-user" | "--auth");
            if is_basic_flag {
                let mut v = f_end;
                if v < len && bytes[v] == b'=' {
                    v += 1;
                } else {
                    while v < len && matches!(bytes[v], b' ' | b'\t') {
                        v += 1;
                    }
                }
                if v < len && matches!(bytes[v], b'"' | b'\'') {
                    let q = bytes[v] as char;
                    if find_unescaped_quote(&line[v + 1..], q).is_none() {
                        if let Some(rel_colon) = line[v + 1..].find(':') {
                            let pass_start = v + 1 + rel_colon + 1;
                            let pass_inner = &line[pass_start..];
                            let state = UnclosedSecretState {
                                quote: Some(q),
                                bracket_depth: 0,
                                kind: "password",
                            };
                            if is_already_redacted_fragment(pass_inner) {
                                return (line.to_string(), Some(state), 0);
                            }
                            let repl = repl_trunc_marker("password", for_model);
                            let mut out = String::with_capacity(pass_start + repl.len());
                            out.push_str(&line[..pass_start]);
                            out.push_str(&repl);
                            return (out, Some(state), 1);
                        }
                    }
                }
            }

            // Spaced CLI sensitive flags (`--password "head...`, `--oauth2-bearer 'head...`, `--db-pass ...`).
            if raw_flag.starts_with("--")
                && raw_flag.len() > 2
                && f_end < len
                && matches!(bytes[f_end], b' ' | b'\t')
            {
                let flag_key = &raw_flag[2..];
                if let Some(kind) = unclosed_secret_key_kind(flag_key) {
                    let mut v = f_end;
                    while v < len && matches!(bytes[v], b' ' | b'\t') {
                        v += 1;
                    }
                    if v < len {
                        if matches!(bytes[v], b'"' | b'\'') {
                            let q = bytes[v] as char;
                            if let Some(rel_close) = find_unescaped_quote(&line[v + 1..], q) {
                                i = v + 1 + rel_close + 1;
                                continue;
                            }
                            let inner_start = v + 1;
                            let inner = &line[inner_start..];
                            let state = UnclosedSecretState {
                                quote: Some(q),
                                bracket_depth: 0,
                                kind,
                            };
                            if is_already_redacted_fragment(inner) {
                                return (line.to_string(), Some(state), 0);
                            }
                            let repl = repl_trunc_marker(kind, for_model);
                            let mut out = String::with_capacity(inner_start + repl.len());
                            out.push_str(&line[..inner_start]);
                            out.push_str(&repl);
                            return (out, Some(state), 1);
                        } else if allow_bare_at_eof && bytes[v] != b'-' {
                            let rest = &line[v..];
                            if !rest.contains(char::is_whitespace) && !is_placeholder(rest) {
                                if is_already_redacted_fragment(rest) {
                                    return (line.to_string(), None, 0);
                                }
                                let repl = repl_trunc_marker(kind, for_model);
                                let mut out = String::with_capacity(v + repl.len());
                                out.push_str(&line[..v]);
                                out.push_str(&repl);
                                return (out, None, 1);
                            }
                        }
                    }
                }
            }
        }

        // Key-operator assignment (`key = ...`, `"key": ...`, `Authorization: Bearer ...`).
        if !(b.is_ascii_alphabetic() || b == b'_') || (i > 0 && is_word(bytes[i - 1])) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < len && j - i < 128 && (is_word(bytes[j]) || matches!(bytes[j], b'.' | b'-')) {
            j += 1;
        }
        while j > i && matches!(bytes[j - 1], b'.' | b'-') {
            j -= 1;
        }
        let key = &line[i..j];
        let mut p = j;
        if p < len && matches!(bytes[p], b'"' | b'\'') && outer_unclosed_quote.is_none() {
            p += 1;
        }
        while p < len && matches!(bytes[p], b' ' | b'\t') {
            p += 1;
        }
        let op_len = if line[p..].starts_with(":=") || line[p..].starts_with("=>") {
            2
        } else if (p < len && bytes[p] == b'=' && !line[p + 1..].starts_with(['=', '~']))
            || (p < len && bytes[p] == b':' && !line[p + 1..].starts_with([':', '/']))
        {
            1
        } else {
            i = j.max(i + 1);
            continue;
        };
        let mut v = p + op_len;
        while v < len && matches!(bytes[v], b' ' | b'\t') {
            v += 1;
        }
        let Some(kind) = unclosed_secret_key_kind(key) else {
            i = v.max(i + 1);
            continue;
        };
        if v >= len {
            if let Some(oq) = outer_unclosed_quote {
                return (
                    line.to_string(),
                    Some(UnclosedSecretState {
                        quote: Some(oq),
                        bracket_depth: 0,
                        kind,
                    }),
                    0,
                );
            }
            break;
        }

        // Optional Python/Rust prefix (`b"..."`, `r"..."`).
        let mut q_pos = v;
        if q_pos + 1 < len
            && matches!(bytes[q_pos], b'r' | b'b' | b'u' | b'R' | b'B' | b'U')
            && matches!(bytes[q_pos + 1], b'"' | b'\'')
        {
            q_pos += 1;
        }

        if matches!(bytes[q_pos], b'"' | b'\'') {
            let q = bytes[q_pos] as char;
            if let Some(rel_close) = find_unescaped_quote(&line[q_pos + 1..], q) {
                i = q_pos + 1 + rel_close + 1;
                continue;
            }
            let inner_start = q_pos + 1;
            let inner = &line[inner_start..];
            let state = UnclosedSecretState {
                quote: Some(q),
                bracket_depth: 0,
                kind,
            };
            if is_already_redacted_fragment(inner) {
                return (line.to_string(), Some(state), 0);
            }
            let repl = repl_trunc_marker(kind, for_model);
            let mut out = String::with_capacity(inner_start + repl.len());
            out.push_str(&line[..inner_start]);
            out.push_str(&repl);
            return (out, Some(state), 1);
        }

        if bytes[v] == b'[' {
            match try_scrub_unclosed_bracket_value(line, v, kind, for_model) {
                Ok((updated, state, changed)) => {
                    return (updated, Some(state), usize::from(changed));
                }
                Err(after_bracket) => {
                    i = after_bracket.max(i + 1);
                    continue;
                }
            }
        }

        // Unquoted sensitive value (either inside an unclosed outer quote like
        // `-H "Authorization: Bearer head_tok` / `sh -c "DB_PASS=head_secret`,
        // or bare at a byte-truncated EOF).
        if outer_unclosed_quote.is_some() || allow_bare_at_eof {
            let mut val_start = v;
            let rest_from_v = &line[v..];
            // Skip auth scheme word (`Authorization: Bearer <tok>`).
            for scheme in ["bearer ", "basic ", "token ", "apikey ", "digest "] {
                if rest_from_v.len() > scheme.len()
                    && rest_from_v.as_bytes()[..scheme.len()]
                        .eq_ignore_ascii_case(scheme.as_bytes())
                {
                    val_start = v + scheme.len();
                    while val_start < len && matches!(bytes[val_start], b' ' | b'\t') {
                        val_start += 1;
                    }
                    break;
                }
            }
            let val_tail = &line[val_start..];
            if !val_tail.is_empty()
                && !val_tail.contains(|c: char| {
                    c.is_whitespace() || matches!(c, ';' | '&' | '|' | '"' | '\'')
                })
            {
                let next_state = outer_unclosed_quote.map(|oq| UnclosedSecretState {
                    quote: Some(oq),
                    bracket_depth: 0,
                    kind,
                });
                if is_already_redacted_fragment(val_tail) {
                    return (line.to_string(), next_state, 0);
                }
                if !is_placeholder(val_tail) {
                    let repl = repl_trunc_marker(kind, for_model);
                    let mut out = String::with_capacity(val_start + repl.len());
                    out.push_str(&line[..val_start]);
                    out.push_str(&repl);
                    return (out, next_state, 1);
                }
            }
        }

        i = v.max(i + 1);
    }

    (line.to_string(), None, 0)
}

/// Consume post-truncation-marker tail characters belonging to an active unclosed
/// quote/bracket (`state.unclosed_secret`) or unclosed URL userinfo (`state.unclosed_url_userinfo`).
/// Returns `(prefix_already_finalized, remaining_suffix_to_redact_normally)`.
fn consume_unclosed_post_marker_prefix<'a>(
    line: &'a str,
    state: &mut KeyBlockState,
    for_model: bool,
    count: &mut usize,
) -> Option<(String, &'a str)> {
    if state.unclosed_url_userinfo {
        state.unclosed_url_userinfo = false;
        let tok_end = line
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .unwrap_or(line.len());
        let first_tok = &line[..tok_end];
        if let Some(at_idx) = first_tok.rfind('@') {
            let after_at = &first_tok[at_idx + 1..];
            let host_ok = after_at
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '[');
            if host_ok {
                let leaked = &first_tok[..at_idx];
                let mut prefix = String::with_capacity(at_idx + 32);
                if is_already_redacted_fragment(leaked) {
                    prefix.push_str(leaked);
                } else {
                    prefix.push_str(&repl_trunc_marker("connection_password", for_model));
                    *count += 1;
                }
                prefix.push('@');
                return Some((prefix, &line[at_idx + 1..]));
            }
        }
    }

    let mut unclosed = state.unclosed_secret?;
    let repl = repl_trunc_marker(unclosed.kind, for_model);

    // Pure unclosed quote (`"` or `'`), not inside an enclosing `[...]` sensitive array.
    if unclosed.bracket_depth == 0 {
        let q = unclosed.quote?;
        if let Some(close_idx) = find_unescaped_quote(line, q) {
            state.unclosed_secret = None;
            let leaked = &line[..close_idx];
            let mut prefix = String::with_capacity(close_idx + repl.len() + 2);
            if is_already_redacted_fragment(leaked) {
                prefix.push_str(leaked);
            } else {
                prefix.push_str(&repl);
                *count += 1;
            }
            prefix.push(q);
            return Some((prefix, &line[close_idx + q.len_utf8()..]));
        }
        // Multi-line quoted value continues onto the next line.
        if line.is_empty() || is_already_redacted_fragment(line) {
            return Some((line.to_string(), ""));
        }
        *count += 1;
        return Some((repl, ""));
    }

    // Enclosing bracketed sensitive value (`unclosed.bracket_depth > 0`), optionally mid-quote.
    let mut depth = unclosed.bracket_depth;
    let mut cur_quote = unclosed.quote;
    let mut prev_non_ws = '[';
    let mut chars = line.char_indices();
    while let Some((idx, ch)) = chars.next() {
        if let Some(q) = cur_quote {
            if ch == '\\' {
                let _ = chars.next();
                continue;
            }
            if ch == q {
                cur_quote = None;
                prev_non_ws = q;
            }
            continue;
        }
        if matches!(ch, '"' | '\'') {
            cur_quote = Some(ch);
            continue;
        }
        if ch == '[' {
            if starts_with_closed_redaction_marker(&line[idx..]).is_some()
                || matches!(prev_non_ws, '[' | ',')
            {
                depth += 1;
            }
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                state.unclosed_secret = None;
                state.pending_array = None;
                let leaked = &line[..idx];
                let had_open_quote = unclosed.quote;
                let mut prefix = String::with_capacity(idx + repl.len() + 4);
                if leaked.trim().is_empty() {
                    prefix.push_str(leaked);
                } else if let Some(q) = had_open_quote {
                    let expected_already = format!("{repl}{q}");
                    if leaked.trim() == expected_already
                        || (leaked.ends_with(q)
                            && is_already_redacted_fragment(&leaked[..leaked.len() - q.len_utf8()]))
                    {
                        prefix.push_str(leaked);
                    } else {
                        prefix.push_str(&repl);
                        prefix.push(q);
                        *count += 1;
                    }
                } else if is_already_redacted_fragment(leaked) {
                    prefix.push_str(leaked);
                } else {
                    prefix.push_str(&repl);
                    *count += 1;
                }
                prefix.push(']');
                return Some((prefix, &line[idx + 1..]));
            }
        }
        if !ch.is_whitespace() {
            prev_non_ws = ch;
        }
    }

    // Still inside the bracketed value at EOL.
    unclosed.quote = cur_quote;
    unclosed.bracket_depth = depth;
    state.unclosed_secret = Some(unclosed);
    if line.trim().is_empty()
        || is_already_redacted_fragment(line.trim().trim_end_matches([',', '"', '\'']))
    {
        return Some((line.to_string(), ""));
    }
    let mut scrubbed_line = repl;
    if unclosed.quote.is_none() {
        let trimmed = line.trim_end();
        if let Some(q) = trimmed
            .strip_suffix(',')
            .unwrap_or(trimmed)
            .chars()
            .next_back()
            .filter(|c| matches!(c, '"' | '\''))
        {
            scrubbed_line.push(q);
        }
    }
    *count += 1;
    Some((scrubbed_line, ""))
}

fn scrub_partial_pem_begin_at_cut(line: &str, for_model: bool) -> Option<String> {
    static TRUNC_PARTIAL_PEM_BEGIN_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let partial_pem = cached(
        &TRUNC_PARTIAL_PEM_BEGIN_RE,
        r"-----BEGIN [A-Za-z0-9 _-]{0,64}\z",
    )?;
    if partial_pem.is_match(line) && !pem_begin().is_some_and(|re| re.is_match(line)) {
        let repl = repl_trunc_marker("private_key", for_model);
        Some(partial_pem.replace(line, repl.as_str()).into_owned())
    } else {
        None
    }
}

/// Log-redactor companion pass that scrubs unclosed quoted/bracketed KV secrets
/// and unclosed URL userinfo split across shared truncation markers.
fn redact_split_secrets_across_markers_for_log(text: &str) -> Option<String> {
    let mut state = KeyBlockState::default();
    let mut count = 0usize;
    let mut out = String::with_capacity(text.len());
    let mut byte_offset = 0usize;

    for segment in text.split_inclusive('\n') {
        byte_offset += segment.len();
        let (body, term) = match segment.strip_suffix("\r\n") {
            Some(b) => (b, "\r\n"),
            None => match segment.strip_suffix('\n') {
                Some(b) => (b, "\n"),
                None => (segment, ""),
            },
        };
        let remaining = &text[byte_offset..];

        if is_shared_truncation_marker_line(body) {
            out.push_str(body);
            out.push_str(term);
            continue;
        }

        if let Some(inline_idx) = find_inline_truncation_marker(body) {
            let pre = &body[..inline_idx];
            let inline_marker = &body[inline_idx..];
            let mut working = pre.to_string();
            if let Some((prefix, rem)) =
                consume_unclosed_post_marker_prefix(&working, &mut state, false, &mut count)
            {
                working = format!("{prefix}{rem}");
            }
            let (url_scrubbed, saw_url, url_changed) =
                scrub_unclosed_url_userinfo_at_cut(&working, false);
            if saw_url {
                working = url_scrubbed;
                state.unclosed_url_userinfo = true;
                if url_changed {
                    count += 1;
                }
            }
            let (kv_scrubbed, kv_state, kv_added) =
                scrub_unclosed_kv_at_cut(&working, state.pending_array, false, false);
            if kv_state.is_some() || kv_added > 0 {
                working = kv_scrubbed;
                state.unclosed_secret = kv_state;
                count += kv_added;
            }
            out.push_str(&working);
            out.push_str(inline_marker);
            out.push_str(term);
            continue;
        }

        let before_marker = next_nonblank_line_is_truncation_marker(remaining);
        if body.trim().is_empty() && before_marker {
            out.push_str(body);
            out.push_str(term);
            continue;
        }

        let mut working = if let Some((prefix, rem)) =
            consume_unclosed_post_marker_prefix(body, &mut state, false, &mut count)
        {
            let rem_redacted = if rem.is_empty() {
                String::new()
            } else {
                redact_secrets(rem).into_owned()
            };
            if rem_redacted != rem {
                count += 1;
            }
            format!("{prefix}{rem_redacted}")
        } else {
            body.to_string()
        };

        if before_marker {
            let (url_scrubbed, saw_url, url_changed) =
                scrub_unclosed_url_userinfo_at_cut(&working, false);
            if saw_url {
                working = url_scrubbed;
                state.unclosed_url_userinfo = true;
                if url_changed {
                    count += 1;
                }
            }
            let (kv_scrubbed, kv_state, kv_added) =
                scrub_unclosed_kv_at_cut(&working, state.pending_array, false, false);
            if kv_state.is_some() || kv_added > 0 {
                working = kv_scrubbed;
                state.unclosed_secret = kv_state;
                count += kv_added;
            }
            state.pending_array = None;
        } else {
            update_pending_sensitive_array_state(&working, &mut state.pending_array);
        }

        out.push_str(&working);
        out.push_str(term);
    }

    (count > 0).then_some(out)
}

/// Redact multi-line PEM/PGP/AGE/PuTTY private key blocks statefully across an ordered
/// [`crate::process_manager::LogLine`] slice (per stream) BEFORE per-line preview redaction
/// wipes the `-----BEGIN ...-----` header line (`Track 3 P1-2`).
pub(crate) fn redact_multiline_pem_log_lines(lines: &mut [crate::process_manager::LogLine]) {
    static AGE_SECRET_LINE_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let age_re = AGE_SECRET_LINE_RE.get_or_init(|| {
        Regex::new(r"(?i)\bAGE-SECRET-KEY-1[QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7L]{20,}")
            .expect("valid age secret key regex")
    });

    for stream_kind in [
        crate::process_manager::LogStream::Stdout,
        crate::process_manager::LogStream::Stderr,
    ] {
        let idxs: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| (l.stream == stream_kind).then_some(i))
            .collect();
        if idxs.is_empty() {
            continue;
        }
        let joined = idxs
            .iter()
            .map(|&i| lines[i].content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut state = KeyBlockState::default();
        if starts_inside_terminated_pem_block(&joined) {
            state.in_pem = true;
        }
        for (pos, &idx) in idxs.iter().enumerate() {
            let line_str = lines[idx].content.clone();
            let mut count = 0usize;
            let mut scrubbed = redact_key_blocks_in_line(&line_str, &mut state, &mut count);
            if age_re.is_match(&scrubbed) {
                scrubbed = age_re
                    .replace_all(&scrubbed, marker("private_key").as_str())
                    .into_owned();
                count += 1;
            }
            if count > 0 {
                lines[idx].content = scrubbed;
            }
            if is_stream_truncation_marker_line(&line_str) {
                state.in_pem = false;
                if pos + 1 < idxs.len() {
                    let rem = idxs[pos + 1..]
                        .iter()
                        .map(|&i| lines[i].content.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if starts_inside_terminated_pem_block(&rem) {
                        state.in_pem = true;
                    }
                }
            }
        }
    }
}

/// Redact a captured subprocess/PTY stream before page slicing or head/tail truncation (`Track 3 P1-3`).
///
/// Runs full model-facing secret & PEM redaction first, and when `was_byte_truncated_at_end` is
/// `true` (stream cut at a capture byte cap), also scrubs unclosed trailing quoted/bracketed secrets,
/// unclosed URL userinfo authorities, and partial `-----BEGIN` headers at the cut boundary.
pub(crate) fn redact_stream_before_truncation(
    text: &str,
    was_byte_truncated_at_end: bool,
) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = redact_for_model(text, RedactionContext::Generic).content;
    if !was_byte_truncated_at_end {
        return out;
    }

    let line_start = out.rfind('\n').map_or(0, |idx| idx + 1);
    let mut last_line = out[line_start..].to_string();
    let mut changed = false;

    if let Some(pem_scrubbed) = scrub_partial_pem_begin_at_cut(&last_line, true) {
        last_line = pem_scrubbed;
        changed = true;
    }

    let (url_scrubbed, _saw_url, url_changed) =
        scrub_unclosed_url_userinfo_at_cut(&last_line, true);
    if url_changed {
        last_line = url_scrubbed;
        changed = true;
    }

    let (kv_scrubbed, _kv_state, kv_added) = scrub_unclosed_kv_at_cut(&last_line, None, true, true);
    if kv_added > 0 {
        last_line = kv_scrubbed;
        changed = true;
    }

    if changed {
        out.truncate(line_start);
        out.push_str(&last_line);
    }

    out
}

/// Statefully redact an extraordinarily large captured byte stream line-by-line
/// while retaining only `head_cap` bytes at the beginning and a rolling `tail_cap`
/// byte window at the end, carrying `KeyBlockState` across every line so zero
/// PEM/binding state is lost across the middle gap (`P1 #1`).
pub(crate) fn redact_large_stream_head_tail<F>(
    bytes: &[u8],
    was_byte_truncated_at_end: bool,
    head_cap: usize,
    tail_cap: usize,
    strip_fn: F,
) -> (String, String)
where
    F: Fn(&str) -> String,
{
    let mut state = KeyBlockState::default();
    let mut head = String::with_capacity(head_cap.min(65_536));
    let mut tail_lines: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut tail_bytes = 0usize;
    let mut in_tail = false;

    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let next_nl = bytes[cursor..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |rel| cursor + rel + 1);
        let raw_seg = String::from_utf8_lossy(&bytes[cursor..next_nl]);
        let seg = strip_fn(&raw_seg);
        let is_last = next_nl >= bytes.len();
        cursor = next_nl;

        let (body, term) = match seg.strip_suffix("\r\n") {
            Some(b) => (b, "\r\n"),
            None => match seg.strip_suffix('\n') {
                Some(b) => (b, "\n"),
                None => (seg.as_str(), ""),
            },
        };
        let mut count = 0usize;
        let keyed = redact_key_blocks_in_line(body, &mut state, &mut count);
        let mut redacted_line =
            redact_line(&keyed, RedactionContext::Generic, &mut state, &mut count);
        if is_last && was_byte_truncated_at_end {
            redacted_line = redact_stream_before_truncation(&redacted_line, true);
        }
        redacted_line.push_str(term);

        if !in_tail && head.len() + redacted_line.len() <= head_cap {
            head.push_str(&redacted_line);
        } else if !in_tail && head.is_empty() {
            let take = redacted_line.floor_char_boundary(head_cap.min(redacted_line.len()));
            head.push_str(&redacted_line[..take]);
            in_tail = true;
            let rem = &redacted_line[take..];
            if !rem.is_empty() && tail_cap > 0 {
                let keep_from = rem.ceil_char_boundary(rem.len().saturating_sub(tail_cap));
                let slice = rem[keep_from..].to_string();
                tail_bytes = slice.len();
                tail_lines.push_back(slice);
            }
        } else {
            in_tail = true;
            if tail_cap > 0 {
                if redacted_line.len() >= tail_cap {
                    tail_lines.clear();
                    let keep_from = redacted_line
                        .ceil_char_boundary(redacted_line.len().saturating_sub(tail_cap));
                    let slice = redacted_line[keep_from..].to_string();
                    tail_bytes = slice.len();
                    tail_lines.push_back(slice);
                } else {
                    tail_bytes += redacted_line.len();
                    tail_lines.push_back(redacted_line);
                    while tail_bytes > tail_cap && tail_lines.len() > 1 {
                        if let Some(front) = tail_lines.pop_front() {
                            tail_bytes = tail_bytes.saturating_sub(front.len());
                        }
                    }
                }
            }
        }
    }

    let mut tail = String::with_capacity(tail_bytes);
    for seg in tail_lines {
        tail.push_str(&seg);
    }
    let tail_checked =
        redact_stream_before_truncation(tail.trim_matches(['\r', '\n']), was_byte_truncated_at_end);
    (head, tail_checked)
}

/// Redact a plain text for a model, line by line: private-key blocks, then
/// secret values, plus stateful unclosed quoted/bracketed KV & URL-userinfo
/// redaction across shared truncation markers (`P1-3`). Every line terminator is preserved.
fn redact_text_for_model(
    text: &str,
    context: RedactionContext,
    state: &mut KeyBlockState,
    count: &mut usize,
) -> String {
    if !state.in_pem && starts_inside_terminated_pem_block(text) {
        state.in_pem = true;
    }
    let mut out = String::with_capacity(text.len());
    let mut byte_offset = 0usize;
    for segment in text.split_inclusive('\n') {
        byte_offset += segment.len();
        let remaining = &text[byte_offset..];
        let (body, term) = match segment.strip_suffix("\r\n") {
            Some(b) => (b, "\r\n"),
            None => match segment.strip_suffix('\n') {
                Some(b) => (b, "\n"),
                None => (segment, ""),
            },
        };
        let nul_free;
        let matched = if body.contains('\0') {
            nul_free = body.replace('\0', "");
            nul_free.as_str()
        } else {
            body
        };

        if is_shared_truncation_marker_line(matched) {
            out.push_str(body);
            out.push_str(term);
            state.in_pem = false;
            state.pending_array = None;
            if starts_inside_terminated_pem_block(remaining) {
                state.in_pem = true;
            }
            continue;
        }

        if let Some(inline_idx) = find_inline_truncation_marker(matched) {
            let before = *count;
            let pre_raw = &matched[..inline_idx];
            let inline_marker = &matched[inline_idx..];
            let mut working = if let Some((prefix, rem)) =
                consume_unclosed_post_marker_prefix(pre_raw, state, true, count)
            {
                let keyed = redact_key_blocks_in_line(rem, state, count);
                let red_rem = redact_line(&keyed, context, state, count);
                format!("{prefix}{red_rem}")
            } else {
                let keyed = redact_key_blocks_in_line(pre_raw, state, count);
                redact_line(&keyed, context, state, count)
            };
            if let Some(pem_scrubbed) = scrub_partial_pem_begin_at_cut(&working, true) {
                working = pem_scrubbed;
                *count += 1;
            }
            let (url_scrubbed, saw_url, url_changed) =
                scrub_unclosed_url_userinfo_at_cut(&working, true);
            if saw_url {
                working = url_scrubbed;
                state.unclosed_url_userinfo = true;
                if url_changed {
                    *count += 1;
                }
            }
            let (kv_scrubbed, kv_state, kv_added) =
                scrub_unclosed_kv_at_cut(&working, state.pending_array, false, true);
            if kv_state.is_some() || kv_added > 0 {
                working = kv_scrubbed;
                state.unclosed_secret = kv_state;
                *count += kv_added;
            }
            state.in_pem = false;
            state.pending_array = None;
            if starts_inside_terminated_pem_block(remaining) {
                state.in_pem = true;
            }
            if *count == before {
                out.push_str(body);
            } else {
                out.push_str(&working);
                out.push_str(inline_marker);
            }
            out.push_str(term);
            continue;
        }

        let before_marker = next_nonblank_line_is_truncation_marker(remaining);
        if matched.trim().is_empty() && before_marker {
            out.push_str(body);
            out.push_str(term);
            continue;
        }

        let before = *count;
        let mut redacted = if let Some((prefix, rem)) =
            consume_unclosed_post_marker_prefix(matched, state, true, count)
        {
            if rem.is_empty() {
                prefix
            } else {
                let keyed = redact_key_blocks_in_line(rem, state, count);
                let red_rem = redact_line(&keyed, context, state, count);
                format!("{prefix}{red_rem}")
            }
        } else {
            let keyed = redact_key_blocks_in_line(matched, state, count);
            redact_line(&keyed, context, state, count)
        };

        if before_marker {
            if let Some(pem_scrubbed) = scrub_partial_pem_begin_at_cut(&redacted, true) {
                redacted = pem_scrubbed;
                *count += 1;
            }
            let (url_scrubbed, saw_url, url_changed) =
                scrub_unclosed_url_userinfo_at_cut(&redacted, true);
            if saw_url {
                redacted = url_scrubbed;
                state.unclosed_url_userinfo = true;
                if url_changed {
                    *count += 1;
                }
            }
            let (kv_scrubbed, kv_state, kv_added) =
                scrub_unclosed_kv_at_cut(&redacted, state.pending_array, false, true);
            if kv_state.is_some() || kv_added > 0 {
                redacted = kv_scrubbed;
                state.unclosed_secret = kv_state;
                *count += kv_added;
            }
            state.pending_array = None;
        } else {
            update_pending_sensitive_array_state(&redacted, &mut state.pending_array);
        }

        out.push_str(if *count == before { body } else { &redacted });
        out.push_str(term);
    }
    out
}

fn redact_json_leaves_for_model(
    value: &mut serde_json::Value,
    parent_key: Option<&str>,
    scope: JsonRedactionScope,
    context: RedactionContext,
    states: &mut std::collections::HashMap<String, KeyBlockState>,
    count: &mut usize,
) {
    let effective_scope = match (scope, value.as_object()) {
        (JsonRedactionScope::RuntimeValue, Some(obj)) if is_json_schema_descriptor(obj) => {
            JsonRedactionScope::JsonSchema
        }
        _ => scope,
    };

    if effective_scope == JsonRedactionScope::JsonSchema {
        match value {
            serde_json::Value::String(s) => {
                let state = states.entry("__json_schema__".to_string()).or_default();
                let before = *count;
                let redacted = redact_text_for_model(s, context, state, count);
                if *count != before {
                    *s = redacted;
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    redact_json_leaves_for_model(
                        item,
                        None,
                        JsonRedactionScope::JsonSchema,
                        context,
                        states,
                        count,
                    );
                }
            }
            serde_json::Value::Object(map) => {
                for (key, item) in map.iter_mut() {
                    if is_json_schema_structural_unchanged_keyword(key) {
                        continue;
                    } else if is_json_schema_map_of_subschemas_keyword(key) {
                        if let serde_json::Value::Object(sub_map) = item {
                            for (_, sub_schema) in sub_map.iter_mut() {
                                redact_json_leaves_for_model(
                                    sub_schema,
                                    None,
                                    JsonRedactionScope::JsonSchema,
                                    context,
                                    states,
                                    count,
                                );
                            }
                        } else {
                            redact_json_leaves_for_model(
                                item,
                                None,
                                JsonRedactionScope::JsonSchema,
                                context,
                                states,
                                count,
                            );
                        }
                    } else if key == "dependencies" {
                        if let serde_json::Value::Object(dep_map) = item {
                            for (_, dep_val) in dep_map.iter_mut() {
                                if dep_val.is_object() {
                                    redact_json_leaves_for_model(
                                        dep_val,
                                        None,
                                        JsonRedactionScope::JsonSchema,
                                        context,
                                        states,
                                        count,
                                    );
                                }
                            }
                        }
                    } else {
                        redact_json_leaves_for_model(
                            item,
                            None,
                            JsonRedactionScope::JsonSchema,
                            context,
                            states,
                            count,
                        );
                    }
                }
            }
            _ => {}
        }
        return;
    }

    match value {
        serde_json::Value::String(s) => {
            // A whole leaf under a secret-named field (`"access_token": "…"`,
            // including JSON-decoded `\n`/`\r`/`\t` under `api_key`, `token`, `secret`, `password`, etc.
            // unless `s` is a structured PEM/PuTTY block or multi-line key-value map).
            if let Some(kind) = parent_key.and_then(secret_key_kind) {
                let non_empty_lines: Vec<&str> =
                    s.lines().filter(|l| !l.trim().is_empty()).collect();
                let is_structured_multiline = s.contains('\n')
                    && (pem_begin().is_some_and(|re| re.is_match(s))
                        || pem_end().is_some_and(|re| re.is_match(s))
                        || s.contains("Private-Lines:")
                        || (non_empty_lines.len() >= 2
                            && non_empty_lines
                                .iter()
                                .all(|l| l.contains('=') || l.contains(':'))));
                if !is_structured_multiline && looks_like_secret_value(s, kind, true) {
                    *s = marker(kind);
                    *count += 1;
                    return;
                }
            }
            let state = states
                .entry(parent_key.unwrap_or_default().to_string())
                .or_default();
            let before = *count;
            let redacted = redact_text_for_model(s, context, state, count);
            if *count != before {
                *s = redacted;
            }
        }
        serde_json::Value::Array(items) => {
            *count += redact_json_argv_array(items, true);
            for item in items {
                redact_json_leaves_for_model(
                    item,
                    parent_key,
                    JsonRedactionScope::RuntimeValue,
                    context,
                    states,
                    count,
                );
            }
        }
        serde_json::Value::Object(map) => {
            // In a grep match object (`context_before` / `content` / `context_after`),
            // visit the lines in file order and share one KeyBlockState so a BEGIN
            // line in `context_before` or `content` redacts following body lines.
            let is_grep_match = map.contains_key("content")
                && (map.contains_key("context_before") || map.contains_key("context_after"));
            if is_grep_match {
                for key in ["context_before", "content", "context_after"] {
                    if let Some(item) = map.get_mut(key) {
                        redact_json_leaves_for_model(
                            item,
                            Some("content"),
                            JsonRedactionScope::RuntimeValue,
                            context,
                            states,
                            count,
                        );
                    }
                }
                let parent_snapshot = map.clone();
                for (key, item) in map.iter_mut() {
                    if !matches!(key.as_str(), "context_before" | "content" | "context_after") {
                        let next_scope =
                            if child_enters_json_schema_scope(&parent_snapshot, key, item) {
                                JsonRedactionScope::JsonSchema
                            } else {
                                JsonRedactionScope::RuntimeValue
                            };
                        let next_parent = if next_scope == JsonRedactionScope::JsonSchema {
                            None
                        } else {
                            Some(key.as_str())
                        };
                        redact_json_leaves_for_model(
                            item,
                            next_parent,
                            next_scope,
                            context,
                            states,
                            count,
                        );
                    }
                }
            } else {
                let parent_snapshot = map.clone();
                for (key, item) in map.iter_mut() {
                    if child_enters_json_schema_scope(&parent_snapshot, key, item) {
                        redact_json_leaves_for_model(
                            item,
                            None,
                            JsonRedactionScope::JsonSchema,
                            context,
                            states,
                            count,
                        );
                    } else if matches!(key.as_str(), "$defs" | "definitions")
                        && is_map_of_json_schemas(item)
                    {
                        if let serde_json::Value::Object(defs_map) = item {
                            for (_, sub_schema) in defs_map.iter_mut() {
                                redact_json_leaves_for_model(
                                    sub_schema,
                                    None,
                                    JsonRedactionScope::JsonSchema,
                                    context,
                                    states,
                                    count,
                                );
                            }
                        }
                    } else {
                        redact_json_leaves_for_model(
                            item,
                            Some(key.as_str()),
                            JsonRedactionScope::RuntimeValue,
                            context,
                            states,
                            count,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}

/// Redact secret VALUES from content a model will read (tool results, file
/// excerpts, recovery context). Everything that is not a secret value is
/// delivered byte for byte; each replacement is an inline
/// `[REDACTED:<kind>]` marker on the line it came from, and no line
/// terminator is ever consumed.
///
/// A JSON object/array result is redacted per string leaf (so its `\n`
/// escapes are real line breaks while matching) and re-serialized only when
/// something was actually redacted.
pub fn redact_for_model(input: &str, context: RedactionContext) -> ModelRedaction {
    let mut count = 0usize;
    let trimmed = input.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(input) {
            let mut states = std::collections::HashMap::new();
            redact_json_leaves_for_model(
                &mut value,
                None,
                JsonRedactionScope::RuntimeValue,
                context,
                &mut states,
                &mut count,
            );
            if count == 0 {
                return ModelRedaction {
                    content: input.to_string(),
                    redacted: 0,
                };
            }
            let pretty = trimmed.starts_with("{\n") || trimmed.starts_with("[\n");
            let content = if pretty {
                serde_json::to_string_pretty(&value)
            } else {
                serde_json::to_string(&value)
            }
            .unwrap_or_else(|_| input.to_string());
            return ModelRedaction {
                content,
                redacted: count,
            };
        }
    }
    let content = redact_text_for_model(input, context, &mut KeyBlockState::default(), &mut count);
    if count == 0 {
        return ModelRedaction {
            content: input.to_string(),
            redacted: 0,
        };
    }
    ModelRedaction {
        content,
        redacted: count,
    }
}

/// Every `[REDACTED:<kind>]` marker kind the model-facing redactor can emit
/// (edit tools refuse to write these into a file that lacks them).
pub fn model_redaction_kinds() -> Vec<&'static str> {
    let mut kinds: Vec<&'static str> = model_format_patterns()
        .iter()
        .chain(inherited_patterns().iter())
        .map(|p| p.kind)
        .chain([
            "private_key",
            "connection_password",
            "password",
            "secret",
            "token",
            "api_key",
            "credential",
            "auth",
            "cookie",
        ])
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

/// One-line note naming a model-facing redaction, so the model knows the
/// markers are not file text and must never be written back.
pub fn model_redaction_note(redacted: usize) -> String {
    format!(
        "[redaction: {redacted} secret value(s) in this output were replaced with \
         [REDACTED:<kind>] markers on their own lines; every other byte is the real content. \
         The file still holds the real values — never write a marker into a file.]"
    )
}

/// A wrapper for logging that auto-redacts (test helper)
#[cfg(test)]
pub fn safe_log(message: &str) -> String {
    redact_secrets(message).into_owned()
}

#[cfg(test)]
#[path = "../../tests/unit/safety/redact/redact_test.rs"]
pub(crate) mod tests;

#[cfg(test)]
mod p0_g_redact_hardening_tests {
    use super::*;

    #[test]
    fn percent_encoded_secrets_are_redacted_while_exact_var_templates_stay_intact() {
        // `%40SuperSecretPassword123` starts with `%`, NOT an exact `%VAR_NAME%` template -> MUST redact!
        let url_pct = "https://admin:%40SuperSecretPassword123@db.internal:5432/prod";
        let red_model = redact_for_model(url_pct, RedactionContext::Generic).content;
        assert!(
            !red_model.contains("%40SuperSecretPassword123")
                && !red_model.contains("SuperSecretPassword123"),
            "percent-encoded URL password leaked in redact_for_model: {red_model}"
        );
        let red_log = redact_secrets(url_pct);
        assert!(
            !red_log.contains("%40SuperSecretPassword123"),
            "percent-encoded URL password leaked in redact_secrets: {red_log}"
        );

        let kv_pct = "DB_PASSWORD=\"%40SuperSecretPass99!\"";
        let red_kv = redact_for_model(kv_pct, RedactionContext::Generic).content;
        assert!(
            !red_kv.contains("%40SuperSecretPass99!"),
            "percent-encoded env password leaked: {red_kv}"
        );

        // Exact `%VAR_NAME%` Windows/batch template remains recognized as a placeholder.
        assert!(is_placeholder("%DB_PASSWORD%"));
        assert!(!is_placeholder("%40SuperSecretPassword123"));
        assert!(!is_placeholder("%40SuperSecret%21%"));
        let tmpl = "DB_PASSWORD=%DB_PASSWORD%";
        assert_eq!(
            redact_for_model(tmpl, RedactionContext::Generic).content,
            tmpl
        );
    }

    #[test]
    fn url_userinfo_handles_ipv6_host_port_email_queries_and_numeric_passwords() {
        // 1. Numeric password `https://admin:12345@example.com` MUST redact `12345`!
        let num_pw = "connect https://admin:12345@example.com/v1";
        let red_num_model = redact_for_model(num_pw, RedactionContext::Generic).content;
        assert!(
            red_num_model.contains("https://admin:[REDACTED:connection_password]@example.com/v1"),
            "numeric URL password must be redacted: {red_num_model}"
        );
        let red_num_log = redact_secrets(num_pw);
        assert!(
            red_num_log.contains("https://admin:[REDACTED]@example.com/v1"),
            "numeric URL password must be redacted in logs: {red_num_log}"
        );

        // 2. `https://example.com:8080?email=a@b.com` and `#anchor@b` MUST NOT be corrupted!
        for benign in [
            "https://example.com:8080?email=a@b.com",
            "https://example.com:8080#section@b.com",
            "https://example.com:8080/users/alice@b.com",
            "http://[::1]:8080/api?email=alice@example.com",
            "http://[2001:db8::1]:3000?contact=ops@example.org",
        ] {
            assert_eq!(
                redact_for_model(benign, RedactionContext::Generic).content,
                benign,
                "benign URL corrupted in redact_for_model: {benign}"
            );
            assert_eq!(
                redact_secrets(benign).as_ref(),
                benign,
                "benign URL corrupted in redact_secrets: {benign}"
            );
        }
    }

    #[test]
    fn post_truncation_marker_pem_tail_and_pre_truncation_stream_secrets_are_redacted() {
        // Post-truncation tail after `... [output truncated at ...]` and `... [stderr truncated at ...]`
        // starts mid-PEM block (`-----BEGIN` dropped in omitted middle) and terminates with `-----END`.
        for marker_line in [
            "... [output truncated at 32768 bytes] ...",
            "... [stderr truncated at 500 lines] ...",
        ] {
            let text = format!(
                "build step 1 ok\n{marker_line}\nMIIEpAIBAAKCAQEASecretTailPemBodyLine123456==\n7ocJSuperSecretKeyMaterialSecondLine987654==\n-----END RSA PRIVATE KEY-----\ndone\n"
            );
            let redacted = redact_for_model(&text, RedactionContext::Generic).content;
            assert!(redacted.contains("build step 1 ok"), "{redacted}");
            assert!(redacted.contains(marker_line), "{redacted}");
            assert!(
                !redacted.contains("SecretTailPemBodyLine123456")
                    && !redacted.contains("SuperSecretKeyMaterialSecondLine987654"),
                "post-truncation PEM tail leaked after `{marker_line}`:\n{redacted}"
            );
        }

        // Pre-truncation stream helper scrubs unclosed trailing quoted & URL secrets cut at byte cap.
        let cut_quote = "normal log\nAPI_SECRET=\"CutMidSecret99";
        let scrubbed_q = redact_stream_before_truncation(cut_quote, true);
        assert!(
            !scrubbed_q.contains("CutMidSecret99"),
            "unclosed cut quoted secret leaked: {scrubbed_q}"
        );

        let cut_url = "connecting to https://deploy_bot:CutMidUrlPass123";
        let scrubbed_u = redact_stream_before_truncation(cut_url, true);
        assert!(
            !scrubbed_u.contains("CutMidUrlPass123"),
            "unclosed cut URL password leaked: {scrubbed_u}"
        );

        // Benign host:port (with or without path/query/fragment) cut at EOF stays intact (`P2 #10`).
        for benign_hp in [
            "listening on http://127.0.0.1:3000",
            "listening on http://127.0.0.1:3000/health",
            "endpoint https://example.com:443?x=1",
            "endpoint https://example.com:8443/v1/status#ready",
            "endpoint https://example.com:8080?email=ops@example.com",
        ] {
            assert_eq!(
                redact_stream_before_truncation(benign_hp, true),
                benign_hp,
                "benign host:port URL must not be mangled at byte cap: {benign_hp}"
            );
        }

        // Actual URL userinfo passwords (closed numeric and unclosed with `/`) STILL redact (`P2 #10`).
        let closed_num_url = "http://admin:12345@127.0.0.1:3000/health";
        let red_closed_num = redact_stream_before_truncation(closed_num_url, true);
        assert_eq!(
            red_closed_num,
            "http://admin:[REDACTED:connection_password]@127.0.0.1:3000/health"
        );
        let unclosed_slash_url = "http://admin:secretpass/more";
        let red_unclosed_slash = redact_stream_before_truncation(unclosed_slash_url, true);
        assert!(
            !red_unclosed_slash.contains("secretpass")
                && red_unclosed_slash.contains("[REDACTED:connection_password]"),
            "unclosed URL userinfo containing `/` leaked: {red_unclosed_slash}"
        );
    }

    #[test]
    fn p1_3_bracketed_quoted_secrets_redact_and_remain_idempotent() {
        let json_bracketed = r#"{"api_secret":"ABCDEFGH[IJKLMNOPQRSTUVWX"}"#;
        let model_p1 = redact_for_model(json_bracketed, RedactionContext::Generic);
        assert!(
            !model_p1.content.contains("ABCDEFGH[IJKLMNOPQRSTUVWX"),
            "redact_for_model leaked bracketed secret: {}",
            model_p1.content
        );
        assert!(model_p1.redacted > 0);
        let model_p2 = redact_for_model(&model_p1.content, RedactionContext::Generic);
        assert_eq!(model_p2.content, model_p1.content);
        assert_eq!(
            model_p2.redacted, 0,
            "redact_for_model must stay idempotent"
        );

        let log_p1 = redact_secrets(json_bracketed);
        assert!(
            !log_p1.contains("ABCDEFGH[IJKLMNOPQRSTUVWX"),
            "redact_secrets leaked bracketed secret: {log_p1}"
        );
        let log_p2 = redact_secrets(&log_p1);
        assert_eq!(log_p2, log_p1, "redact_secrets must stay idempotent");

        // Unclosed bracketed secret cut at stream byte cap.
        let unclosed_bracket = r#"payload={"api_secret":"ABCDEFGH[IJKLMNOPQRSTUVWX"#;
        let stream_p1 = redact_stream_before_truncation(unclosed_bracket, true);
        assert!(
            !stream_p1.contains("ABCDEFGH[IJKLMNOPQRSTUVWX"),
            "redact_stream_before_truncation leaked unclosed bracketed secret: {stream_p1}"
        );
        let stream_p2 = redact_stream_before_truncation(&stream_p1, true);
        assert_eq!(stream_p2, stream_p1);
    }

    #[test]
    fn p1_4_all_shared_truncation_markers_resync_split_pem_tails() {
        let padded = format!(
            "-----BEGIN RSA PRIVATE KEY-----\n{}\n9XyZTailLeakedPemBodySecret333333333333333333333333333333333==\n-----END RSA PRIVATE KEY-----\n",
            "MIIEpAIBAAKCAQEAPaddingPemLine000000000000000000000000000000==\n".repeat(40)
        );
        let trunc_meta =
            crate::tools::truncate_output_meta(&padded, 240, padded.len() as u64, false);
        assert!(
            trunc_meta.text.contains("... [truncated, "),
            "{}",
            trunc_meta.text
        );
        let scrubbed_meta = redact_for_model(&trunc_meta.text, RedactionContext::Generic);
        assert!(
            !scrubbed_meta
                .content
                .contains("TailLeakedPemBodySecret3333")
                && !scrubbed_meta.content.contains("PaddingPemLine0000"),
            "truncate_output_meta + redact_for_model leaked split PEM tail:\n{}",
            scrubbed_meta.content
        );
        // Idempotency check
        let scrubbed_again = redact_for_model(&scrubbed_meta.content, RedactionContext::Generic);
        assert_eq!(scrubbed_again.content, scrubbed_meta.content);
        assert_eq!(scrubbed_again.redacted, 0);

        for marker_line in [
            "... [truncated, 4096 total chars] ...",
            "... [truncated, 3000 omitted of 4096 chars (4096 total bytes)] ...",
            "... [stream capture truncated at 16384 bytes, 65536 total bytes] ...",
            "... [stream capture truncated, 65536 total bytes] ...",
            "... [response body truncated at 50000 bytes] ...",
            "[truncated at 8192 bytes]",
            "[output truncated at 4096 chars]",
            "[stream capture truncated at 16384 bytes]",
        ] {
            // Both mid-text marker AND start-of-text marker must redact the headless PEM tail!
            for prefix in ["header ok\n", "", "\n"] {
                let sample = format!(
                    "{prefix}{marker_line}\n9XyZTailLeakedPemBodySecret333333333333333333333333333333333==\n-----END RSA PRIVATE KEY-----\nafter\n"
                );
                let red = redact_for_model(&sample, RedactionContext::Generic);
                assert!(
                    !red.content.contains("TailLeakedPemBodySecret3333"),
                    "PEM tail leaked after `{marker_line}` (prefix={prefix:?}):\n{}",
                    red.content
                );
                assert!(red.content.contains(marker_line));
            }
        }
    }

    #[test]
    fn p1_3_split_quoted_bracketed_and_url_userinfo_secrets_across_all_truncation_markers() {
        let markers = [
            "... [truncated, 5000 omitted of 5200 chars (5200 total bytes)] ...",
            "... [output truncated at 32768 bytes] ...",
            "... [stderr truncated at 500 lines] ...",
            "... [response body truncated at 50000 bytes] ...",
            "... [stream capture truncated at 16384 bytes] ...",
            "[truncated at 4096 bytes]",
            "[output truncated, 2000 chars omitted]",
            "[stream capture truncated, 65536 total bytes]",
        ];

        for marker_line in markers {
            // 1. Double-quoted KV value with escaped quote & bracket split across head + marker + tail.
            let split_dq = format!(
                "step=init\npassword=\"HeadSecretPart123\\[\\\"Esc\n{marker_line}\nTailSecretPart456\\\"End\"\nnext_line=ok\n"
            );
            let red_dq = redact_for_model(&split_dq, RedactionContext::Generic);
            assert!(
                !red_dq.content.contains("HeadSecretPart123")
                    && !red_dq.content.contains("TailSecretPart456")
                    && !red_dq.content.contains("End\""),
                "double-quoted split secret leaked across `{marker_line}`:\n{}",
                red_dq.content
            );
            assert!(red_dq.content.contains("step=init\n"));
            assert!(red_dq.content.contains(marker_line));
            assert!(red_dq.content.contains("\nnext_line=ok\n"));
            let red_dq_2 = redact_for_model(&red_dq.content, RedactionContext::Generic);
            assert_eq!(red_dq_2.content, red_dq.content);
            assert_eq!(red_dq_2.redacted, 0);

            let log_dq = redact_secrets(&split_dq);
            assert!(
                !log_dq.contains("HeadSecretPart123") && !log_dq.contains("TailSecretPart456"),
                "redact_secrets leaked split quoted secret across `{marker_line}`:\n{log_dq}"
            );
            assert_eq!(redact_secrets(&log_dq), log_dq);

            // 2. Single-quoted KV value spanning multiple post-marker lines before closing `'`.
            let split_sq = format!(
                "client_secret='SingleHeadSecret789\n{marker_line}\nMiddleTailLineSecret111\nFinalTailSecret222' trailing=keep\n"
            );
            let red_sq = redact_for_model(&split_sq, RedactionContext::Generic);
            assert!(
                !red_sq.content.contains("SingleHeadSecret789")
                    && !red_sq.content.contains("MiddleTailLineSecret111")
                    && !red_sq.content.contains("FinalTailSecret222"),
                "single-quoted multi-line tail leaked across `{marker_line}`:\n{}",
                red_sq.content
            );
            assert!(red_sq.content.contains(" trailing=keep\n"));
            let red_sq_2 = redact_for_model(&red_sq.content, RedactionContext::Generic);
            assert_eq!(red_sq_2.content, red_sq.content);
            assert_eq!(red_sq_2.redacted, 0);

            // 3. Bracketed sensitive KV & array values split across head + marker + tail.
            let split_bracket = format!(
                "api_key=[BracketHeadSecretAAA\n{marker_line}\nBracketTailSecretBBB]\nafter_bracket=1\n"
            );
            let red_br = redact_for_model(&split_bracket, RedactionContext::Generic);
            assert!(
                !red_br.content.contains("BracketHeadSecretAAA")
                    && !red_br.content.contains("BracketTailSecretBBB"),
                "bracketed split secret leaked across `{marker_line}`:\n{}",
                red_br.content
            );
            assert!(red_br.content.contains("]\nafter_bracket=1\n"));
            let red_br_2 = redact_for_model(&red_br.content, RedactionContext::Generic);
            assert_eq!(red_br_2.content, red_br.content);
            assert_eq!(red_br_2.redacted, 0);

            let split_json_arr = format!(
                "{{\"secrets\":[\"FirstSecret12345\",\"ArrHeadSecretCCC\n{marker_line}\nArrTailSecretDDD\",\"ThirdSecret67890\"],\"ok\":true}}\n"
            );
            let red_arr = redact_for_model(&split_json_arr, RedactionContext::Generic);
            assert!(
                !red_arr.content.contains("FirstSecret12345")
                    && !red_arr.content.contains("ArrHeadSecretCCC")
                    && !red_arr.content.contains("ArrTailSecretDDD")
                    && !red_arr.content.contains("ThirdSecret67890"),
                "JSON array split secret leaked across `{marker_line}`:\n{}",
                red_arr.content
            );
            assert!(red_arr.content.contains("\"ok\":true"));
            let red_arr_2 = redact_for_model(&red_arr.content, RedactionContext::Generic);
            assert_eq!(red_arr_2.content, red_arr.content);
            assert_eq!(red_arr_2.redacted, 0);

            // 4. Unclosed URL userinfo (including numeric password) split across head + marker + tail.
            let split_url = format!(
                "connecting https://admin:123456\n{marker_line}\n7890@db.internal:5432/prod\ndone=true\n"
            );
            let red_url = redact_for_model(&split_url, RedactionContext::Generic);
            assert!(
                !red_url.content.contains(":123456") && !red_url.content.contains("7890@"),
                "split URL userinfo leaked across `{marker_line}`:\n{}",
                red_url.content
            );
            assert!(red_url.content.contains("@db.internal:5432/prod"));
            assert!(red_url.content.contains("\ndone=true\n"));
            let red_url_2 = redact_for_model(&red_url.content, RedactionContext::Generic);
            assert_eq!(red_url_2.content, red_url.content);
            assert_eq!(red_url_2.redacted, 0);
        }

        // End-to-end check with real `truncate_output_meta` and `truncate_chars_head_tail` helpers!
        let long_secret_line = format!(
            "before=ok\nAPI_TOKEN=\"HeadToken98765_{}_TailToken54321\"\nafter=ok\n",
            "X".repeat(600)
        );
        let t_meta = crate::tools::truncate_output_meta(
            &long_secret_line,
            120,
            long_secret_line.len() as u64,
            false,
        );
        let red_t_meta = redact_for_model(&t_meta.text, RedactionContext::Generic);
        assert!(
            !red_t_meta.content.contains("HeadToken98765")
                && !red_t_meta.content.contains("TailToken54321")
                && !red_t_meta.content.contains("XXXX"),
            "truncate_output_meta split secret leaked:\n{}",
            red_t_meta.content
        );

        let t_ht = crate::tools::truncate_chars_head_tail(
            &long_secret_line,
            120,
            long_secret_line.len() as u64,
            false,
        );
        let red_t_ht = redact_for_model(&t_ht.text, RedactionContext::Generic);
        assert!(
            !red_t_ht.content.contains("HeadToken98765")
                && !red_t_ht.content.contains("TailToken54321")
                && !red_t_ht.content.contains("XXXX"),
            "truncate_chars_head_tail split secret leaked:\n{}",
            red_t_ht.content
        );

        // Unclosed numeric URL userinfo at stream byte cap (`http://admin:12345` and `http://admin:123456`).
        for cut_num_url in ["http://admin:12345", "https://admin:123456"] {
            let scrubbed = redact_stream_before_truncation(cut_num_url, true);
            assert!(
                !scrubbed.contains("12345"),
                "unclosed numeric URL userinfo leaked at cap for `{cut_num_url}`: {scrubbed}"
            );
            assert_eq!(redact_stream_before_truncation(&scrubbed, true), scrubbed);
        }
    }

    #[test]
    fn pass_word_boundary_rejects_bypass_and_compass_while_redacting_pass_variants() {
        for benign in [
            "bypass = \"enabled\"",
            "bypass = \"enabled_mode_long_12345\"",
            "compass = \"north\"",
            "compass = \"north_by_northwest_123\"",
            "surpass = \"threshold_exceeded_123\"",
            "multipass = \"ubuntu_vm_instance_01\"",
            "render_pass = \"opaque_shadow_geometry\"",
            "pass_count = \"1234567890\"",
            "auth_bypass = \"disabled_for_prod\"",
            "{\"bypass\": \"enabled\", \"compass\": \"north\"}",
        ] {
            assert_eq!(
                redact_secrets(benign).as_ref(),
                benign,
                "redact_secrets over-matched benign `pass` suffix word in `{benign}`"
            );
            let model = redact_for_model(benign, RedactionContext::Generic);
            assert_eq!(
                model.content, benign,
                "redact_for_model over-matched benign `pass` suffix word in `{benign}`"
            );
            assert_eq!(model.redacted, 0);
            assert_eq!(
                redact_stream_before_truncation(benign.trim_end_matches('"'), true),
                benign.trim_end_matches('"'),
                "redact_stream_before_truncation over-matched benign unclosed `{benign}`"
            );
        }

        for (sensitive, leaked) in [
            ("pass = \"supersecret123\"", "supersecret123"),
            ("db_pass = \"supersecret123\"", "supersecret123"),
            ("DB_PASS=\"supersecret123\"", "supersecret123"),
            ("user_pass = \"supersecret123\"", "supersecret123"),
            ("userPass = \"supersecret123\"", "supersecret123"),
            ("PASS_TOKEN = \"supersecret123\"", "supersecret123"),
            ("{\"pass\": \"supersecret123\"}", "supersecret123"),
            ("passphrase=\"supersecret123\"", "supersecret123"),
            ("pass_prod=\"supersecret123\"", "supersecret123"),
        ] {
            let log_red = redact_secrets(sensitive);
            assert!(
                !log_red.contains(leaked),
                "redact_secrets missed `{sensitive}` -> {log_red}"
            );
            let model_red = redact_for_model(sensitive, RedactionContext::Generic);
            assert!(
                !model_red.content.contains(leaked),
                "redact_for_model missed `{sensitive}` -> {}",
                model_red.content
            );
        }
    }

    #[test]
    fn n1_quoted_secrets_with_json_newline_and_cr_escapes_redact_across_all_sensitive_keys() {
        for (sample, secret_part_a, secret_part_b) in [
            (
                r#"api_key="sk-secret-12345\ntrailing""#,
                "sk-secret-12345",
                "trailing",
            ),
            (
                r#"{"api_key": "sk-secret-12345\ntrailing"}"#,
                "sk-secret-12345",
                "trailing",
            ),
            (
                r#"secret="SuperSecretVal99\r\nSecondLine\"Quoted\"""#,
                "SuperSecretVal99",
                "SecondLine",
            ),
            (
                r#"{"secret": "SuperSecretVal99\r\nSecondLine\tTabbed"}"#,
                "SuperSecretVal99",
                "SecondLine",
            ),
            (
                r#"token="eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.Sig99\r\n""#,
                "eyJhbGciOiJIUzI1NiJ9",
                "Sig99",
            ),
            (
                r#"{"token": "CustomBearerTok12345\r\nExtraLine"}"#,
                "CustomBearerTok12345",
                "ExtraLine",
            ),
        ] {
            let log_red = redact_secrets(sample);
            assert!(
                !log_red.contains(secret_part_a) && !log_red.contains(secret_part_b),
                "redact_secrets leaked JSON-escaped secret in `{sample}` -> {log_red}"
            );
            assert_eq!(redact_secrets(&log_red), log_red);

            let model_red = redact_for_model(sample, RedactionContext::Generic);
            assert!(
                !model_red.content.contains(secret_part_a)
                    && !model_red.content.contains(secret_part_b),
                "redact_for_model leaked JSON-escaped secret in `{sample}` -> {}",
                model_red.content
            );
            let model_red2 = redact_for_model(&model_red.content, RedactionContext::Generic);
            assert_eq!(model_red2.content, model_red.content);
            assert_eq!(model_red2.redacted, 0);
        }
    }

    #[test]
    fn s2_pass_and_passphrase_vocabulary_unified_across_log_and_model_redactors() {
        for (sample, secret) in [
            ("DB_PASS=Sup3rDbPass99!", "Sup3rDbPass99!"),
            ("REDIS_PASS=\"RedisSecret[Pass123\"", "RedisSecret[Pass123"),
            ("SMTP_PASS='SmtpSecretPass456'", "SmtpSecretPass456"),
            ("PASS=BarePassSecret789!", "BarePassSecret789!"),
            (
                "SSH_PASSPHRASE=MySshKeyPassphrase99",
                "MySshKeyPassphrase99",
            ),
            (
                "PGP_PASSPHRASE=\"correct horse battery staple\"",
                "correct horse battery staple",
            ),
            ("passphrase: yamlPassphraseValue99", "yamlPassphraseValue99"),
        ] {
            let log_red = redact_secrets(sample);
            assert!(
                !log_red.contains(secret),
                "redact_secrets missed `{sample}` -> {log_red}"
            );
            assert_eq!(redact_secrets(&log_red), log_red);

            let model_red = redact_for_model(sample, RedactionContext::Generic);
            assert!(
                !model_red.content.contains(secret),
                "redact_for_model missed `{sample}` -> {}",
                model_red.content
            );
            let model_red2 = redact_for_model(&model_red.content, RedactionContext::Generic);
            assert_eq!(model_red2.content, model_red.content);
            assert_eq!(model_red2.redacted, 0);
        }
    }

    #[test]
    fn a_p2_9_and_a_p2_19_log_redactor_spaced_cli_flags_and_json_key_boundary_parity() {
        // 1. A-P2-9: Every spaced CLI secret flag is redacted in `redact_secrets` (and idempotent),
        //    matching `redact_for_model` while skipping flag-shaped next tokens like `--token --help`
        //    and benign flags like `--max-tokens 4096` / `--tokenizer llama3`.
        let cli_cases = [
            ("cli --token tok_val_918273 --verbose", "tok_val_918273"),
            ("cli --api-key ak_val_827364", "ak_val_827364"),
            ("cli --apikey ak2_val_736455", "ak2_val_736455"),
            ("cli --secret sec_val_645342", "sec_val_645342"),
            ("cli --client-secret csec_val_534231", "csec_val_534231"),
            ("cli --access-token atok_val_423120", "atok_val_423120"),
            ("cli --auth-token authtok_val_312019", "authtok_val_312019"),
            ("cli --refresh-token rtok_val_201908", "rtok_val_201908"),
            ("cli --bearer br_val_190807", "br_val_190807"),
            ("cli --password pw_val_080706", "pw_val_080706"),
            ("cli --passwd pwd_val_979695", "pwd_val_979695"),
        ];
        for (cmd, secret) in cli_cases {
            let log_red = redact_secrets(cmd);
            assert!(
                !log_red.contains(secret),
                "redact_secrets leaked spaced CLI secret `{secret}` in `{cmd}` -> {log_red}"
            );
            assert!(log_red.contains(REDACTED), "{log_red}");
            assert_eq!(
                redact_secrets(&log_red),
                log_red,
                "redact_secrets must stay idempotent on `{cmd}`"
            );
        }

        // Flag-shaped next tokens (`--token --help`, `--token --api-key real_sec_99`) and benign flags:
        let help_cmd =
            "selfware --token --help --max-tokens 4096 --tokenizer gemma3 --author alice";
        assert_eq!(redact_secrets(help_cmd).as_ref(), help_cmd);

        let chained_flags = "selfware --token --api-key chained_secret_val_77";
        let chained_red = redact_secrets(chained_flags);
        assert!(
            chained_red.contains("--token --api-key [REDACTED]"),
            "{chained_red}"
        );
        assert!(!chained_red.contains("chained_secret_val_77"));

        // 2. A-P2-19: Benign JSON keys (`author`, `tokenizer`, `session_id`, `max_tokens`,
        //    `prompt_tokens`, `keyboard`) and booleans (`true`/`false`) are NEVER wiped!
        for benign_key in [
            "author",
            "tokenizer",
            "session_id",
            "max_tokens",
            "prompt_tokens",
            "keyboard",
            "sort_key",
            "primary_key",
            "is_private",
        ] {
            assert!(
                !is_sensitive_key(benign_key),
                "benign key `{benign_key}` must not be classified as sensitive"
            );
        }

        let mut payload = serde_json::json!({
            "author": "Ada Lovelace",
            "tokenizer": "cl100k_base_tokenizer_v2",
            "session_id": "sess_0123456789abcdef0123456789",
            "max_tokens": 8192,
            "prompt_tokens": 2048,
            "keyboard": "us_qwerty_mechanical_layout",
            "authenticated": true,
            "render_pass": false,
            "auth": false,
            "api_key": "live_api_secret_value_12345",
            "args": ["--client-secret", "argv_csec_999", "--access-token", "argv_atok_888", "--token", "--help"]
        });
        let mut model_payload = payload.clone();
        redact_json(&mut payload);
        redact_json_for_model(&mut model_payload);

        for doc in [&payload, &model_payload] {
            assert_eq!(doc["author"], "Ada Lovelace");
            assert_eq!(doc["tokenizer"], "cl100k_base_tokenizer_v2");
            assert_eq!(doc["session_id"], "sess_0123456789abcdef0123456789");
            assert_eq!(doc["max_tokens"], 8192);
            assert_eq!(doc["prompt_tokens"], 2048);
            assert_eq!(doc["keyboard"], "us_qwerty_mechanical_layout");
            assert_eq!(doc["authenticated"], serde_json::Value::Bool(true));
            assert_eq!(doc["render_pass"], serde_json::Value::Bool(false));
            assert_eq!(doc["auth"], serde_json::Value::Bool(false));
            assert_eq!(doc["api_key"], "[REDACTED]");
            assert_eq!(doc["args"][4], "--token");
            assert_eq!(doc["args"][5], "--help");
            let dumped = doc.to_string();
            assert!(!dumped.contains("argv_csec_999"));
            assert!(!dumped.contains("argv_atok_888"));
        }
    }

    #[test]
    fn p1_6_schema_preserving_redaction_keeps_real_openai_tool_schemas_byte_identical_across_all_redactors(
    ) {
        use crate::tools::access::AccessSetTool;
        use crate::tools::http::HttpRequest;
        use crate::tools::process::ProcessStart;
        use crate::tools::shell_exec::ShellExec;
        use crate::tools::Tool;

        let access_tool = AccessSetTool::new();
        let real_tools: [&dyn Tool; 4] = [&ShellExec, &HttpRequest, &ProcessStart, &access_tool];
        let tools_json = serde_json::Value::Array(
            real_tools
                .iter()
                .map(|tool| {
                    serde_json::json!({
                        "type": "function",
                        "function": {
                            "name": tool.name(),
                            "description": tool.description(),
                            "parameters": tool.schema()
                        }
                    })
                })
                .collect(),
        );

        let aws_secret = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
        let bearer_secret = "sk-live-SchemaPreservingBearerSecret9876543210";
        let top_api_key = "sk-proj-TopLevelApiKeySecretValue1234567890";
        let custom_env_secret = "CustomRuntimeEnvSecretVal_112233";
        let custom_hdr_secret = "CustomRuntimeHeaderSecretVal_445566";
        let access_val_secret = "AccessSetKeyringSecretVal_778899";

        let request = serde_json::json!({
            "model": "qwen3.5-27b",
            "api_key": top_api_key,
            "tools": tools_json,
            "response_format": {
                "type": "json_schema",
                "json_schema": {
                    "name": "deploy_audit",
                    "strict": true,
                    "schema": {
                        "type": "object",
                        "properties": {
                            "env": {
                                "type": "object",
                                "additionalProperties": {"type": "string"}
                            },
                            "headers": {
                                "type": "object",
                                "additionalProperties": {"type": "string"}
                            },
                            "api_key": {
                                "type": "string",
                                "description": "Identifier of configured key slot"
                            },
                            "token": {
                                "type": ["string", "null"],
                                "minLength": 1,
                                "maxLength": 128
                            }
                        },
                        "required": ["env", "headers"],
                        "additionalProperties": false,
                        "$defs": {
                            "SecretHeaderMap": {
                                "type": "object",
                                "additionalProperties": {"type": "string"}
                            }
                        }
                    }
                }
            },
            "mcp_tools": [
                {
                    "name": "mcp_http",
                    "inputSchema": HttpRequest.schema(),
                    "outputSchema": {
                        "type": "object",
                        "properties": {
                            "headers": {
                                "type": "object",
                                "additionalProperties": {"type": "string"}
                            },
                            "secret": {"type": "boolean"}
                        }
                    }
                }
            ],
            "messages": [
                {
                    "role": "user",
                    "content": format!(
                        "Deploy with AWS_SECRET_ACCESS_KEY={aws_secret} and Authorization: Bearer {bearer_secret}"
                    )
                },
                {
                    "role": "assistant",
                    "content": serde_json::Value::Null,
                    "tool_calls": [
                        {
                            "id": "call_shell_1",
                            "type": "function",
                            "function": {
                                "name": "shell_exec",
                                "arguments": serde_json::json!({
                                    "command": "./deploy.sh",
                                    "env": {
                                        "PATH": "/usr/local/bin:/usr/bin",
                                        "AWS_SECRET_ACCESS_KEY": aws_secret,
                                        "DEPLOY_APP_CRED": custom_env_secret
                                    }
                                }).to_string()
                            }
                        },
                        {
                            "id": "call_http_2",
                            "type": "function",
                            "function": {
                                "name": "http_request",
                                "arguments": serde_json::json!({
                                    "url": "https://api.example.invalid/v1/deploy",
                                    "headers": {
                                        "Content-Type": "application/json",
                                        "Authorization": format!("Bearer {bearer_secret}"),
                                        "X-Tenant-Custom": custom_hdr_secret
                                    }
                                }).to_string()
                            }
                        },
                        {
                            "id": "call_access_3",
                            "type": "function",
                            "function": {
                                "name": "access_set",
                                "arguments": {
                                    "kind": "api-key",
                                    "target": "openai",
                                    "value": access_val_secret
                                }
                            }
                        }
                    ]
                }
            ],
            "extra_body": {
                "env": {
                    "AWS_SECRET_ACCESS_KEY": aws_secret,
                    "EXTRA_CUSTOM_ENV": custom_env_secret
                },
                "headers": {
                    "Authorization": format!("Bearer {bearer_secret}"),
                    "X-Extra-Custom": custom_hdr_secret
                }
            }
        });

        let expected_tools_bytes = serde_json::to_string(&request["tools"]).unwrap();
        let expected_response_format_bytes =
            serde_json::to_string(&request["response_format"]).unwrap();
        let expected_mcp_tools_bytes = serde_json::to_string(&request["mcp_tools"]).unwrap();

        let mut via_turn_artifacts = request.clone();
        crate::agent::turn_artifacts::sanitize_request_body(&mut via_turn_artifacts);

        let via_usage = crate::api::usage::redact_json_value_secrets(&request);

        let mut via_redact_json = request.clone();
        redact_json(&mut via_redact_json);

        let mut via_redact_json_for_model = request.clone();
        redact_json_for_model(&mut via_redact_json_for_model);

        for (label, doc) in [
            ("turn_artifacts::sanitize_request_body", &via_turn_artifacts),
            ("api::usage::redact_json_value_secrets", &via_usage),
            ("safety::redact::redact_json", &via_redact_json),
            (
                "safety::redact::redact_json_for_model",
                &via_redact_json_for_model,
            ),
        ] {
            let shell_env = &doc["tools"][0]["function"]["parameters"]["properties"]["env"];
            assert_eq!(
                shell_env["type"], "object",
                "{label} corrupted shell_exec.env.type"
            );
            assert_eq!(
                shell_env["additionalProperties"]["type"], "string",
                "{label} corrupted shell_exec.env.additionalProperties.type"
            );

            let http_headers = &doc["tools"][1]["function"]["parameters"]["properties"]["headers"];
            assert_eq!(
                http_headers["type"], "object",
                "{label} corrupted http_request.headers.type"
            );
            assert_eq!(
                http_headers["additionalProperties"]["type"], "string",
                "{label} corrupted http_request.headers.additionalProperties.type"
            );

            assert!(
                schema_types_are_replayable(&doc["tools"]),
                "{label} emitted non-replayable redacted schema type in tools"
            );
            assert!(
                schema_types_are_replayable(&doc["response_format"]),
                "{label} emitted non-replayable redacted schema type in response_format"
            );
            assert!(
                schema_types_are_replayable(&doc["mcp_tools"]),
                "{label} emitted non-replayable redacted schema type in mcp_tools"
            );

            assert_eq!(
                serde_json::to_string(&doc["tools"]).unwrap(),
                expected_tools_bytes,
                "{label} modified tools JSON schema bytes"
            );
            assert_eq!(
                serde_json::to_string(&doc["response_format"]).unwrap(),
                expected_response_format_bytes,
                "{label} modified response_format JSON schema bytes"
            );
            assert_eq!(
                serde_json::to_string(&doc["mcp_tools"]).unwrap(),
                expected_mcp_tools_bytes,
                "{label} modified mcp_tools JSON schema bytes"
            );

            let dumped = serde_json::to_string(doc).unwrap();
            for secret in [
                aws_secret,
                bearer_secret,
                top_api_key,
                custom_env_secret,
                custom_hdr_secret,
                access_val_secret,
            ] {
                assert!(
                    !dumped.contains(secret),
                    "{label} leaked runtime secret `{secret}` in: {dumped}"
                );
            }
        }

        // Also verify schema description/default inline secrets still get scrubbed without touching types.
        let mut schema_with_leaked_default = serde_json::json!({
            "type": "object",
            "properties": {
                "api_key": {
                    "type": "string",
                    "description": format!("Example leaked key {top_api_key}"),
                    "default": bearer_secret
                }
            },
            "required": ["api_key"]
        });
        let mut s_turn = schema_with_leaked_default.clone();
        crate::agent::turn_artifacts::sanitize_request_body(&mut s_turn);
        let s_usage = crate::api::usage::redact_json_value_secrets(&schema_with_leaked_default);
        let mut s_model = schema_with_leaked_default.clone();
        redact_json_for_model(&mut s_model);
        redact_json(&mut schema_with_leaked_default);

        for (label, s_doc) in [
            ("turn_artifacts", &s_turn),
            ("api::usage", &s_usage),
            ("redact_json", &schema_with_leaked_default),
            ("redact_json_for_model", &s_model),
        ] {
            assert_eq!(s_doc["type"], "object", "{label}");
            assert_eq!(s_doc["properties"]["api_key"]["type"], "string", "{label}");
            assert_eq!(s_doc["required"], serde_json::json!(["api_key"]), "{label}");
            assert!(schema_types_are_replayable(s_doc), "{label}");
            let s_str = s_doc.to_string();
            assert!(
                !s_str.contains(top_api_key),
                "{label} leaked description secret"
            );
            assert!(
                !s_str.contains(bearer_secret),
                "{label} leaked default secret"
            );
        }

        // Verify negative control on `schema_types_are_replayable`.
        assert!(!schema_types_are_replayable(&serde_json::json!({
            "type": "object",
            "properties": {"env": {"type": "<redacted>"}}
        })));
        assert!(!schema_types_are_replayable(&serde_json::json!({
            "type": "object",
            "properties": {"env": {"type": "[REDACTED]"}}
        })));
    }
}
