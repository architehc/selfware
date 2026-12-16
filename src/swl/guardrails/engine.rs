//! Guardrail Engine
//!
//! Core engine for evaluating guardrail conditions and enforcing policies.

use super::types::*;
use crate::errors::{SafetyError, SelfwareError};
use crate::observability::telemetry;
use regex::Regex;
use std::collections::HashMap;
use tracing::debug;

#[derive(Debug, Clone)]
enum InternalEval {
    Pass,
    Fail(String),
    /// Referenced variable/field was not set in `GuardrailContext`.
    /// Never flips to `Pass` under `!` negation; converts to `EvaluationResult::Fail`
    /// at the outer boundary so unset contexts fail closed.
    Unset(String),
    Error(String),
}

impl InternalEval {
    fn into_evaluation_result(self) -> EvaluationResult {
        match self {
            InternalEval::Pass => EvaluationResult::Pass,
            InternalEval::Fail(reason) | InternalEval::Unset(reason) => {
                EvaluationResult::Fail { reason }
            }
            InternalEval::Error(message) => EvaluationResult::Error { message },
        }
    }
}

#[derive(Debug, Clone)]
enum OperandVal {
    Value(serde_json::Value),
    Unset(String),
    Error(String),
}

/// Engine for evaluating guardrail conditions
pub struct GuardrailEngine {
    /// Enable detailed logging
    verbose: bool,
}

impl Default for GuardrailEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GuardrailEngine {
    /// Create a new guardrail engine
    pub fn new() -> Self {
        Self { verbose: false }
    }

    /// Create a verbose engine with detailed logging
    pub fn new_verbose() -> Self {
        Self { verbose: true }
    }

    /// Evaluate a single condition against a context
    pub fn evaluate_condition(
        &self,
        condition: &Condition,
        context: &GuardrailContext,
    ) -> EvaluationResult {
        if self.verbose {
            debug!("Evaluating guardrail condition: {:?}", condition);
        }
        match condition {
            Condition::Inline(expr) => self.evaluate_inline_expression(expr, context),
            Condition::Code { language, content } => {
                self.evaluate_code_condition(language, content, context)
            }
            Condition::Composite {
                operator,
                conditions,
            } => self.evaluate_composite_condition(*operator, conditions, context),
        }
    }

    /// Evaluate an inline expression (simple pattern matching)
    pub fn evaluate_inline_expression(
        &self,
        expr: &str,
        context: &GuardrailContext,
    ) -> EvaluationResult {
        let unset_vars = HashMap::new();
        self.evaluate_inline_internal(expr, context, &unset_vars)
            .into_evaluation_result()
    }

    fn evaluate_inline_internal(
        &self,
        expr: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        let mut expr = expr.trim().trim_end_matches(';').trim();

        // Strip outer balanced parentheses
        while expr.starts_with('(') && expr.ends_with(')') && Self::has_outer_parens(expr) {
            expr = expr[1..expr.len() - 1].trim();
        }

        // Handle if / else expression blocks
        if expr.starts_with("if ") || expr.starts_with("if(") {
            if let Some(res) = self.evaluate_if_else_internal(expr, context, unset_vars) {
                return res;
            }
        }

        // Handle closure combinators: .map_or, .map_or_else, .map, .and_then, .is_some_and, .filter
        if let Some(op_val) = self.try_evaluate_combinator(expr, context, unset_vars) {
            return match op_val {
                OperandVal::Value(val) => {
                    if Self::is_truthy(&val) {
                        InternalEval::Pass
                    } else {
                        InternalEval::Fail(format!("'{expr}' evaluated to false"))
                    }
                }
                OperandVal::Unset(reason) => InternalEval::Unset(reason),
                OperandVal::Error(msg) => InternalEval::Error(msg),
            };
        }

        // Top-level logical OR (`||`) has lowest precedence
        if let Some(parts) = Self::split_top_level_logical(expr, "||") {
            let mut fail_reasons = Vec::new();
            let mut first_unset: Option<String> = None;
            for part in parts {
                match self.evaluate_inline_internal(part, context, unset_vars) {
                    InternalEval::Pass => return InternalEval::Pass,
                    InternalEval::Fail(reason) => fail_reasons.push(reason),
                    InternalEval::Unset(reason) => {
                        if first_unset.is_none() {
                            first_unset = Some(reason.clone());
                        }
                        fail_reasons.push(reason);
                    }
                    error @ InternalEval::Error(_) => return error,
                }
            }
            if let Some(unset_reason) = first_unset {
                return InternalEval::Unset(unset_reason);
            }
            return InternalEval::Fail(format!(
                "All OR conditions failed: {}",
                fail_reasons.join("; ")
            ));
        }

        // Top-level logical AND (`&&`)
        if let Some(parts) = Self::split_top_level_logical(expr, "&&") {
            for part in parts {
                match self.evaluate_inline_internal(part, context, unset_vars) {
                    InternalEval::Pass => continue,
                    fail @ InternalEval::Fail(_) => return fail,
                    unset @ InternalEval::Unset(_) => return unset,
                    error @ InternalEval::Error(_) => return error,
                }
            }
            return InternalEval::Pass;
        }

        // Top-level equality (`==` or `!=`) outside quotes and parentheses
        if let Some((left, op, right)) = Self::split_top_level_equality(expr) {
            return self.evaluate_equality_internal(left, op, right, context, unset_vars);
        }

        // Handle negation — never flip an unset variable into Pass!
        if let Some(stripped) = expr.strip_prefix('!') {
            let inner = stripped.trim();
            match self.evaluate_inline_internal(inner, context, unset_vars) {
                InternalEval::Pass => {
                    InternalEval::Fail(format!("Negated condition '{inner}' was true"))
                }
                InternalEval::Fail(_) => InternalEval::Pass,
                unset @ InternalEval::Unset(_) => unset,
                error @ InternalEval::Error(_) => error,
            }
        }
        // Handle contains check: "output.contains('pattern')"
        else if let Some((source, pattern)) = Self::extract_string_method_call(expr, ".contains")
        {
            self.evaluate_contains_internal(source, pattern, context, unset_vars)
        }
        // Handle starts_with check: "output.starts_with('prefix')"
        else if let Some((source, pattern)) =
            Self::extract_string_method_call(expr, ".starts_with")
        {
            self.evaluate_starts_with_internal(source, pattern, context, unset_vars)
        }
        // Handle regex match: "output.matches('regex')"
        else if let Some((source, pattern)) = Self::extract_string_method_call(expr, ".matches") {
            self.evaluate_matches_internal(source, pattern, context, unset_vars)
        }
        // Handle comparison: "value > 10"
        else if let Some((left, op, right)) = Self::split_top_level_comparison(expr) {
            self.evaluate_comparison_internal(left, op, right, context, unset_vars)
        }
        // Handle simple boolean: "true" or "false"
        else if expr == "true" {
            InternalEval::Pass
        } else if expr == "false" {
            InternalEval::Fail("Condition is false".to_string())
        }
        // Handle variable existence check
        else if expr.starts_with("exists:") {
            let var_path = expr.strip_prefix("exists:").unwrap_or("").trim();
            match self.evaluate_exists(var_path, context) {
                EvaluationResult::Pass => InternalEval::Pass,
                EvaluationResult::Fail { reason } => InternalEval::Fail(reason),
                EvaluationResult::Error { message } => InternalEval::Error(message),
            }
        }
        // Unknown expression format - try as truthy check
        else {
            if let Some(reason) = Self::lookup_unset_var(expr, unset_vars) {
                return InternalEval::Unset(reason);
            }
            match self.resolve_value(expr, context) {
                Some(val) => {
                    if Self::is_truthy(&val) {
                        InternalEval::Pass
                    } else {
                        InternalEval::Fail(format!("'{expr}' evaluated to falsy value: {val}"))
                    }
                }
                None if self.is_unresolved_variable_path(expr, context) => {
                    InternalEval::Unset(format!("Variable '{expr}' is not set"))
                }
                None => InternalEval::Error(format!("Could not resolve expression: '{expr}'")),
            }
        }
    }

    fn lookup_unset_var(path: &str, unset_vars: &HashMap<String, String>) -> Option<String> {
        let trimmed = path.trim().trim_start_matches('&').trim();
        let root = trimmed.split(['.', '(']).next().unwrap_or(trimmed).trim();
        unset_vars.get(root).cloned()
    }

    fn is_unresolved_variable_path(&self, s: &str, context: &GuardrailContext) -> bool {
        if !Self::looks_like_identifier_or_path(s) {
            return false;
        }
        let trimmed = s.trim().trim_start_matches('&').trim();
        let Some(paren_idx) = trimmed.find('(') else {
            return true;
        };
        let head = trimmed[..paren_idx].trim();
        let Some((receiver, _method)) = head.rsplit_once('.') else {
            // Bare unknown function call `foo(...)` is an Error, not an Unset variable.
            return false;
        };
        let receiver = receiver.trim();
        // If receiver is already set and non-null, `.unknown_method(...)` is an Error!
        !matches!(self.resolve_value(receiver, context), Some(v) if !v.is_null())
    }

    fn looks_like_identifier_or_path(s: &str) -> bool {
        let s = s.trim().trim_start_matches('&').trim();
        if s.is_empty() {
            return false;
        }
        let mut chars = s.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_alphabetic() || first == '_') {
            return false;
        }
        let mut paren_depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        for c in chars {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' && (in_single || in_double) {
                escaped = true;
                continue;
            }
            if in_single {
                if c == '\'' {
                    in_single = false;
                }
                continue;
            }
            if in_double {
                if c == '"' {
                    in_double = false;
                }
                continue;
            }
            match c {
                '\'' if paren_depth > 0 => in_single = true,
                '"' if paren_depth > 0 => in_double = true,
                '(' => paren_depth += 1,
                ')' => {
                    paren_depth -= 1;
                    if paren_depth < 0 {
                        return false;
                    }
                }
                _ if paren_depth > 0 => {}
                _ if c.is_alphanumeric() || c == '_' || c == '.' => {}
                _ => return false,
            }
        }
        paren_depth == 0 && !in_single && !in_double
    }

    fn find_matching_open_paren_for_end(s: &str) -> Option<usize> {
        if !s.ends_with(')') {
            return None;
        }
        let mut stack = Vec::new();
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let last_idx = s.len() - 1;
        for (i, c) in s.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' && (in_single || in_double) {
                escaped = true;
                continue;
            }
            match c {
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                '(' if !in_single && !in_double => stack.push(i),
                ')' if !in_single && !in_double => {
                    let open = stack.pop()?;
                    if i == last_idx {
                        return Some(open);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Unescape standard string literal escapes (`\\`, `\"`, `\'`, `\n`, `\r`, `\t`)
    /// while preserving regex metacharacter escapes (e.g. `\s`, `\d`, `\b`) written
    /// with a single backslash in inline single-quoted expressions.
    fn unescape_string_arg(raw: &str) -> String {
        let trimmed = raw.trim_matches('\'').trim_matches('"');
        let mut out = String::with_capacity(trimmed.len());
        let mut chars = trimmed.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('\'') => out.push('\''),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Extract `(receiver, pattern)` from `<receiver><method>('pattern')` or `"pattern"`.
    fn extract_string_method_call<'a>(expr: &'a str, method: &str) -> Option<(&'a str, &'a str)> {
        let open_idx = Self::find_matching_open_paren_for_end(expr)?;
        let receiver = expr[..open_idx].strip_suffix(method)?.trim();
        if receiver.is_empty() || !Self::looks_like_identifier_or_path(receiver) {
            return None;
        }
        let arg = expr[open_idx + 1..expr.len() - 1].trim();
        let quote = arg.chars().next()?;
        if (quote != '\'' && quote != '"') || arg.len() < 2 || !arg.ends_with(quote) {
            return None;
        }
        // Ensure no unescaped closing quote appears before the end of the argument.
        let inner = &arg[1..arg.len() - 1];
        let mut escaped = false;
        for c in inner.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' {
                escaped = true;
                continue;
            }
            if c == quote {
                return None;
            }
        }
        Some((receiver, inner))
    }

    /// Split `expr` on a top-level numeric comparison (`>=`, `<=`, `>`, `<`) outside quotes/parens/braces.
    fn split_top_level_comparison(expr: &str) -> Option<(&str, &str, &str)> {
        let mut depth = 0i32;
        let mut brace_depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let bytes = expr.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if b == b'\\' && (in_single || in_double) {
                escaped = true;
                i += 1;
                continue;
            }
            match b {
                b'\'' if !in_double => in_single = !in_single,
                b'"' if !in_single => in_double = !in_double,
                b'(' if !in_single && !in_double => depth += 1,
                b')' if !in_single && !in_double => depth -= 1,
                b'{' if !in_single && !in_double => brace_depth += 1,
                b'}' if !in_single && !in_double => brace_depth -= 1,
                _ => {}
            }
            if !in_single && !in_double && depth == 0 && brace_depth == 0 {
                if i + 2 <= bytes.len() {
                    let two = &bytes[i..i + 2];
                    if two == b">=" || two == b"<=" {
                        let op = if two == b">=" { ">=" } else { "<=" };
                        let left = expr[..i].trim();
                        let right = expr[i + 2..].trim();
                        if !left.is_empty() && !right.is_empty() {
                            return Some((left, op, right));
                        }
                    }
                    if two == b"=>" || two == b"->" || two == b"<<" || two == b">>" {
                        i += 2;
                        continue;
                    }
                }
                if b == b'>' || b == b'<' {
                    let prev_is_arrow = i > 0 && matches!(bytes[i - 1], b'-' | b'=');
                    if !prev_is_arrow {
                        let op = if b == b'>' { ">" } else { "<" };
                        let left = expr[..i].trim();
                        let right = expr[i + 1..].trim();
                        if !left.is_empty() && !right.is_empty() {
                            return Some((left, op, right));
                        }
                    }
                }
            }
            i += 1;
        }
        None
    }

    /// Check if `expr` is wrapped in a single pair of outer parentheses.
    fn has_outer_parens(expr: &str) -> bool {
        let mut depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let chars: Vec<char> = expr.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' && (in_single || in_double) {
                escaped = true;
                continue;
            }
            match c {
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                '(' if !in_single && !in_double => depth += 1,
                ')' if !in_single && !in_double => {
                    depth -= 1;
                    if depth == 0 && i + 1 < chars.len() {
                        return false;
                    }
                }
                _ => {}
            }
        }
        depth == 0
    }

    /// Split `expr` on a top-level binary logical operator (`&&` or `||`),
    /// ignoring occurrences inside quotes, parentheses, or braces.
    fn split_top_level_logical<'a>(expr: &'a str, op: &str) -> Option<Vec<&'a str>> {
        let mut parts = Vec::new();
        let mut depth = 0i32;
        let mut brace_depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let mut last_idx = 0;
        let bytes = expr.as_bytes();
        let op_bytes = op.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if b == b'\\' && (in_single || in_double) {
                escaped = true;
                i += 1;
                continue;
            }
            match b {
                b'\'' if !in_double => in_single = !in_single,
                b'"' if !in_single => in_double = !in_double,
                b'(' if !in_single && !in_double => depth += 1,
                b')' if !in_single && !in_double => depth -= 1,
                b'{' if !in_single && !in_double => brace_depth += 1,
                b'}' if !in_single && !in_double => brace_depth -= 1,
                _ => {}
            }
            if !in_single
                && !in_double
                && depth == 0
                && brace_depth == 0
                && i + op_bytes.len() <= bytes.len()
                && &bytes[i..i + op_bytes.len()] == op_bytes
            {
                parts.push(expr[last_idx..i].trim());
                i += op_bytes.len();
                last_idx = i;
                continue;
            }
            i += 1;
        }
        if parts.is_empty() {
            None
        } else {
            parts.push(expr[last_idx..].trim());
            Some(parts)
        }
    }

    /// Split `expr` on a top-level `==` or `!=` operator outside quotes/parens/braces.
    fn split_top_level_equality(expr: &str) -> Option<(&str, &str, &str)> {
        let mut depth = 0i32;
        let mut brace_depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let bytes = expr.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if b == b'\\' && (in_single || in_double) {
                escaped = true;
                i += 1;
                continue;
            }
            match b {
                b'\'' if !in_double => in_single = !in_single,
                b'"' if !in_single => in_double = !in_double,
                b'(' if !in_single && !in_double => depth += 1,
                b')' if !in_single && !in_double => depth -= 1,
                b'{' if !in_single && !in_double => brace_depth += 1,
                b'}' if !in_single && !in_double => brace_depth -= 1,
                _ => {}
            }
            if !in_single && !in_double && depth == 0 && brace_depth == 0 && i + 2 <= bytes.len() {
                let slice = &bytes[i..i + 2];
                if slice == b"==" || slice == b"!=" {
                    let op = if slice == b"==" { "==" } else { "!=" };
                    let left = expr[..i].trim();
                    let right = expr[i + 2..].trim();
                    if !left.is_empty() && !right.is_empty() {
                        return Some((left, op, right));
                    }
                }
            }
            i += 1;
        }
        None
    }

    /// Evaluate starts_with check (fail closed when source is unset)
    fn evaluate_starts_with_internal(
        &self,
        source: &str,
        pattern: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        if let Some(reason) = Self::lookup_unset_var(source, unset_vars) {
            return InternalEval::Unset(reason);
        }
        let source_value = match self.resolve_value(source, context) {
            Some(v) if !v.is_null() => v,
            _ if Self::looks_like_identifier_or_path(source) => {
                return InternalEval::Unset(format!("Variable '{source}' is not set"));
            }
            None => return InternalEval::Error(format!("Could not resolve source: '{source}'")),
            Some(_) => return InternalEval::Unset(format!("Variable '{source}' is null")),
        };

        let source_string = source_value.to_string();
        let source_str = source_value.as_str().unwrap_or(&source_string);
        let pattern_str = Self::unescape_string_arg(pattern);

        if source_str.starts_with(&pattern_str) {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!("'{source}' does not start with '{pattern}'"))
        }
    }

    /// Evaluate a code block condition
    pub fn evaluate_code_condition(
        &self,
        language: &str,
        content: &str,
        context: &GuardrailContext,
    ) -> EvaluationResult {
        match language.to_lowercase().as_str() {
            "rust" | "rs" => self.evaluate_rust_code(content, context),
            "json" => self.evaluate_json_logic(content, context),
            "regex" | "regexp" => self.evaluate_regex_pattern(content, context),
            _ => EvaluationResult::Error {
                message: format!("Unsupported condition language: '{language}'"),
            },
        }
    }

    /// Evaluate composite conditions with AND/OR logic
    fn evaluate_composite_condition(
        &self,
        operator: LogicalOperator,
        conditions: &[Condition],
        context: &GuardrailContext,
    ) -> EvaluationResult {
        if conditions.is_empty() {
            return EvaluationResult::Pass; // Empty composite passes
        }

        let mut fail_reasons = Vec::new();

        match operator {
            LogicalOperator::And => {
                // All conditions must pass
                for cond in conditions {
                    match self.evaluate_condition(cond, context) {
                        EvaluationResult::Pass => continue,
                        fail @ EvaluationResult::Fail { .. } => return fail,
                        error @ EvaluationResult::Error { .. } => return error,
                    }
                }
                EvaluationResult::Pass
            }
            LogicalOperator::Or => {
                // At least one condition must pass
                for cond in conditions {
                    match self.evaluate_condition(cond, context) {
                        EvaluationResult::Pass => return EvaluationResult::Pass,
                        EvaluationResult::Fail { reason } => fail_reasons.push(reason),
                        error @ EvaluationResult::Error { .. } => return error,
                    }
                }
                EvaluationResult::Fail {
                    reason: format!("All OR conditions failed: {}", fail_reasons.join("; ")),
                }
            }
        }
    }

    /// Evaluate contains check (fail closed when source is unset)
    fn evaluate_contains_internal(
        &self,
        source: &str,
        pattern: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        if let Some(reason) = Self::lookup_unset_var(source, unset_vars) {
            return InternalEval::Unset(reason);
        }
        let source_value = match self.resolve_value(source, context) {
            Some(v) if !v.is_null() => v,
            _ if Self::looks_like_identifier_or_path(source) => {
                return InternalEval::Unset(format!("Variable '{source}' is not set"));
            }
            None => return InternalEval::Error(format!("Could not resolve source: '{source}'")),
            Some(_) => return InternalEval::Unset(format!("Variable '{source}' is null")),
        };

        let source_string = source_value.to_string();
        let source_str = source_value.as_str().unwrap_or(&source_string);
        let pattern_str = Self::unescape_string_arg(pattern);

        if source_str.contains(&pattern_str) {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!("'{source}' does not contain '{pattern}'"))
        }
    }

    /// Evaluate regex matches (fail closed when source is unset)
    fn evaluate_matches_internal(
        &self,
        source: &str,
        pattern: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        if let Some(reason) = Self::lookup_unset_var(source, unset_vars) {
            return InternalEval::Unset(reason);
        }
        let source_value = match self.resolve_value(source, context) {
            Some(v) if !v.is_null() => v,
            _ if Self::looks_like_identifier_or_path(source) => {
                return InternalEval::Unset(format!("Variable '{source}' is not set"));
            }
            None => return InternalEval::Error(format!("Could not resolve source: '{source}'")),
            Some(_) => return InternalEval::Unset(format!("Variable '{source}' is null")),
        };

        let source_string = source_value.to_string();
        let source_str = source_value.as_str().unwrap_or(&source_string);
        let pattern = Self::unescape_string_arg(pattern);

        match Regex::new(&pattern) {
            Ok(regex) => {
                if regex.is_match(source_str) {
                    InternalEval::Pass
                } else {
                    InternalEval::Fail(format!("'{source}' does not match pattern '{pattern}'"))
                }
            }
            Err(e) => InternalEval::Error(format!("Invalid regex pattern '{pattern}': {e}")),
        }
    }

    /// Evaluate numeric comparison (fail closed when an operand is unset)
    fn evaluate_comparison_internal(
        &self,
        left: &str,
        op: &str,
        right: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        if let Some(reason) = Self::lookup_unset_var(left, unset_vars) {
            return InternalEval::Unset(reason);
        }
        let left_val = match self.resolve_value(left, context) {
            Some(v) if !v.is_null() => v,
            _ if Self::looks_like_identifier_or_path(left) => {
                return InternalEval::Unset(format!("Variable '{left}' is not set"));
            }
            None => {
                return InternalEval::Error(format!("Could not resolve left operand: '{left}'"))
            }
            Some(_) => return InternalEval::Unset(format!("Variable '{left}' is null")),
        };

        let left_num = match left_val.as_f64() {
            Some(n) => n,
            None => return InternalEval::Error(format!("Left operand '{left}' is not a number")),
        };

        let right_num: f64 = match right.trim().parse() {
            Ok(n) => n,
            Err(_) => {
                if let Some(reason) = Self::lookup_unset_var(right, unset_vars) {
                    return InternalEval::Unset(reason);
                }
                match self.resolve_value(right, context) {
                    Some(v) if !v.is_null() => match v.as_f64() {
                        Some(n) => n,
                        None => {
                            return InternalEval::Error(format!(
                                "Right operand '{right}' is not a number"
                            ))
                        }
                    },
                    _ if Self::looks_like_identifier_or_path(right) => {
                        return InternalEval::Unset(format!("Variable '{right}' is not set"));
                    }
                    _ => {
                        return InternalEval::Error(format!(
                            "Could not resolve right operand: '{right}'"
                        ))
                    }
                }
            }
        };

        let result = match op {
            ">" => left_num > right_num,
            ">=" => left_num >= right_num,
            "<" => left_num < right_num,
            "<=" => left_num <= right_num,
            _ => return InternalEval::Error(format!("Unknown comparison operator: '{op}'")),
        };

        if result {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!("{left_num} {op} {right_num} is false"))
        }
    }

    /// Parse a single quoted string literal (`'...'` or `"..."`), rejecting
    /// compound expressions that merely start and end with quotes (e.g. `"a" == "b"`).
    fn parse_quoted_literal(raw: &str) -> Option<String> {
        let raw = raw.trim();
        let quote = raw.chars().next()?;
        if (quote != '\'' && quote != '"') || raw.len() < 2 || !raw.ends_with(quote) {
            return None;
        }
        let inner = &raw[1..raw.len() - 1];
        let mut escaped = false;
        for c in inner.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' {
                escaped = true;
                continue;
            }
            if c == quote {
                return None;
            }
        }
        if escaped {
            return None;
        }
        Some(Self::unescape_string_arg(raw))
    }

    fn resolve_operand_checked(
        &self,
        operand: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> OperandVal {
        let mut operand = operand.trim();
        while operand.starts_with('(') && operand.ends_with(')') && Self::has_outer_parens(operand)
        {
            operand = operand[1..operand.len() - 1].trim();
        }
        if operand.is_empty() {
            return OperandVal::Error("Empty operand expression".to_string());
        }
        if let Some(s) = Self::parse_quoted_literal(operand) {
            return OperandVal::Value(serde_json::Value::String(s));
        }
        if operand == "true" {
            return OperandVal::Value(serde_json::Value::Bool(true));
        }
        if operand == "false" {
            return OperandVal::Value(serde_json::Value::Bool(false));
        }
        if operand == "null" || operand == "None" {
            return OperandVal::Value(serde_json::Value::Null);
        }
        if let Ok(n) = operand.parse::<i64>() {
            return OperandVal::Value(serde_json::Value::Number(n.into()));
        }
        if let Ok(n) = operand.parse::<f64>() {
            if let Some(num) = serde_json::Number::from_f64(n) {
                return OperandVal::Value(serde_json::Value::Number(num));
            }
        }
        if let Some(val) = self.try_evaluate_combinator(operand, context, unset_vars) {
            return val;
        }
        if Self::looks_like_identifier_or_path(operand) {
            if let Some(reason) = Self::lookup_unset_var(operand, unset_vars) {
                return OperandVal::Unset(reason);
            }
        }
        if let Some(v) = self.resolve_value(operand, context) {
            return OperandVal::Value(v);
        }
        if (operand.starts_with('(') && operand.ends_with(')') && Self::has_outer_parens(operand))
            || operand.contains("==")
            || operand.contains("!=")
            || operand.contains("&&")
            || operand.contains("||")
            || operand.contains('>')
            || operand.contains('<')
            || operand.contains(".contains(")
            || operand.contains(".starts_with(")
            || operand.contains(".matches(")
            || operand.contains(".map_or(")
            || operand.contains(".map_or_else(")
            || operand.contains(".map(")
            || operand.contains(".and_then(")
            || operand.contains(".is_some_and(")
            || operand.contains(".filter(")
            || operand.starts_with('!')
        {
            match self.evaluate_inline_internal(operand, context, unset_vars) {
                InternalEval::Pass => return OperandVal::Value(serde_json::Value::Bool(true)),
                InternalEval::Fail(_) => return OperandVal::Value(serde_json::Value::Bool(false)),
                InternalEval::Unset(reason) => return OperandVal::Unset(reason),
                InternalEval::Error(msg) => return OperandVal::Error(msg),
            }
        }
        if Self::looks_like_identifier_or_path(operand) {
            if self.is_unresolved_variable_path(operand, context) {
                return OperandVal::Unset(format!("Variable '{operand}' is not set"));
            }
            return OperandVal::Error(format!("Unsupported call expression: '{operand}'"));
        }
        OperandVal::Error(format!(
            "Unsupported or malformed operand expression: '{operand}'"
        ))
    }

    /// Evaluate equality check (fail closed when an operand is unset, unless explicitly compared with null)
    fn evaluate_equality_internal(
        &self,
        left: &str,
        op: &str,
        right: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        let left_op = self.resolve_operand_checked(left, context, unset_vars);
        let right_op = self.resolve_operand_checked(right, context, unset_vars);

        let (left_val, right_val) = match (left_op, right_op) {
            (OperandVal::Error(e), _) | (_, OperandVal::Error(e)) => {
                return InternalEval::Error(e);
            }
            (OperandVal::Unset(_), OperandVal::Value(serde_json::Value::Null))
            | (OperandVal::Value(serde_json::Value::Null), OperandVal::Unset(_)) => {
                (serde_json::Value::Null, serde_json::Value::Null)
            }
            (OperandVal::Unset(reason), _) | (_, OperandVal::Unset(reason)) => {
                return InternalEval::Unset(reason);
            }
            (OperandVal::Value(l), OperandVal::Value(r)) => (l, r),
        };

        let equal = left_val == right_val;
        let result = match op {
            "==" => equal,
            "!=" => !equal,
            _ => return InternalEval::Error(format!("Unknown equality operator: '{op}'")),
        };

        if result {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!(
                "'{left}' ({left_val}) {op} '{right}' ({right_val}) is false"
            ))
        }
    }

    /// Evaluate variable existence
    fn evaluate_exists(&self, var_path: &str, context: &GuardrailContext) -> EvaluationResult {
        match self.resolve_value(var_path, context) {
            Some(_) => EvaluationResult::Pass,
            None => EvaluationResult::Fail {
                reason: format!("Variable '{var_path}' does not exist"),
            },
        }
    }

    /// Strip `//` line comments outside of string literals.
    fn strip_rust_comments(code: &str) -> String {
        let mut out = String::with_capacity(code.len());
        for line in code.lines() {
            let mut in_single = false;
            let mut in_double = false;
            let mut escaped = false;
            let bytes = line.as_bytes();
            let mut cut = line.len();
            let mut i = 0;
            while i < bytes.len() {
                let b = bytes[i];
                if escaped {
                    escaped = false;
                    i += 1;
                    continue;
                }
                if b == b'\\' && (in_single || in_double) {
                    escaped = true;
                    i += 1;
                    continue;
                }
                match b {
                    b'\'' if !in_double => in_single = !in_single,
                    b'"' if !in_single => in_double = !in_double,
                    b'/' if !in_single
                        && !in_double
                        && i + 1 < bytes.len()
                        && bytes[i + 1] == b'/' =>
                    {
                        cut = i;
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            let trimmed = line[..cut].trim_end();
            if !trimmed.trim().is_empty() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(trimmed);
            }
        }
        out
    }

    /// Split Rust code into top-level statements by `;` (outside quotes, parens, and braces).
    fn split_rust_statements(code: &str) -> Vec<&str> {
        let mut stmts = Vec::new();
        let mut paren_depth = 0i32;
        let mut brace_depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let mut last_idx = 0;
        let bytes = code.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            if b == b'\\' && (in_single || in_double) {
                escaped = true;
                continue;
            }
            match b {
                b'\'' if !in_double => in_single = !in_single,
                b'"' if !in_single => in_double = !in_double,
                b'(' if !in_single && !in_double => paren_depth += 1,
                b')' if !in_single && !in_double => paren_depth -= 1,
                b'{' if !in_single && !in_double => brace_depth += 1,
                b'}' if !in_single && !in_double => brace_depth -= 1,
                b';' if !in_single && !in_double && paren_depth == 0 && brace_depth == 0 => {
                    let s = code[last_idx..i].trim();
                    if !s.is_empty() {
                        stmts.push(s);
                    }
                    last_idx = i + 1;
                }
                _ => {}
            }
        }
        let tail = code[last_idx..].trim();
        if !tail.is_empty() {
            stmts.push(tail);
        }
        stmts
    }

    /// Evaluate a closure body (`|param| body`), preserving exact scalar/structured
    /// values when `body` is a literal or context path and propagating
    /// `InternalEval::Error` immediately instead of falling back to a raw string.
    fn evaluate_closure_body(
        &self,
        body: &str,
        local_ctx: &GuardrailContext,
        local_unset: &HashMap<String, String>,
    ) -> OperandVal {
        let mut body = body.trim();
        while body.starts_with('(') && body.ends_with(')') && Self::has_outer_parens(body) {
            body = body[1..body.len() - 1].trim();
        }
        if body.starts_with('{')
            && body.ends_with('}')
            && Self::find_matching_brace(body, 0) == Some(body.len() - 1)
        {
            let block_inner = body[1..body.len() - 1].trim();
            return match self.evaluate_rust_code_internal(block_inner, local_ctx, local_unset) {
                InternalEval::Pass => OperandVal::Value(serde_json::Value::Bool(true)),
                InternalEval::Fail(_) => OperandVal::Value(serde_json::Value::Bool(false)),
                InternalEval::Unset(reason) => OperandVal::Unset(reason),
                InternalEval::Error(msg) => OperandVal::Error(msg),
            };
        }
        if let Some(s) = Self::parse_quoted_literal(body) {
            return OperandVal::Value(serde_json::Value::String(s));
        }
        if body == "true" {
            return OperandVal::Value(serde_json::Value::Bool(true));
        }
        if body == "false" {
            return OperandVal::Value(serde_json::Value::Bool(false));
        }
        if body == "null" || body == "None" {
            return OperandVal::Value(serde_json::Value::Null);
        }
        if let Ok(n) = body.parse::<i64>() {
            return OperandVal::Value(serde_json::Value::Number(n.into()));
        }
        if let Ok(n) = body.parse::<f64>() {
            if let Some(num) = serde_json::Number::from_f64(n) {
                return OperandVal::Value(serde_json::Value::Number(num));
            }
        }
        if let Some(val) = self.try_evaluate_combinator(body, local_ctx, local_unset) {
            return val;
        }
        if Self::looks_like_identifier_or_path(body) {
            if let Some(reason) = Self::lookup_unset_var(body, local_unset) {
                return OperandVal::Unset(reason);
            }
        }
        if let Some(val) = self.resolve_value(body, local_ctx) {
            return OperandVal::Value(val);
        }
        match self.evaluate_inline_internal(body, local_ctx, local_unset) {
            InternalEval::Pass => OperandVal::Value(serde_json::Value::Bool(true)),
            InternalEval::Fail(_) => OperandVal::Value(serde_json::Value::Bool(false)),
            InternalEval::Unset(reason) => OperandVal::Unset(reason),
            InternalEval::Error(msg) => OperandVal::Error(msg),
        }
    }

    fn parse_unary_closure(closure_str: &str) -> Option<(&str, &str)> {
        let closure_str = closure_str.trim();
        if !closure_str.starts_with('|') || closure_str.starts_with("||") {
            return None;
        }
        let end_pipe = closure_str[1..].find('|')? + 1;
        let param = closure_str[1..end_pipe].trim();
        if param.is_empty() {
            return None;
        }
        let body = closure_str[end_pipe + 1..].trim();
        if body.is_empty() {
            return None;
        }
        Some((param, body))
    }

    /// Evaluate `.map_or`, `.map_or_else`, `.map`, `.and_then`, `.is_some_and`,
    /// or `.filter` closure combinators, failing closed on unset/null receivers
    /// and propagating closure body errors without falling back to raw strings.
    fn try_evaluate_combinator(
        &self,
        expr: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> Option<OperandVal> {
        #[derive(Clone, Copy)]
        enum CombinatorKind {
            MapOr,
            Map,
            AndThen,
            IsSomeAnd,
            Filter,
        }

        let expr = expr.trim();
        let open_idx = Self::find_matching_open_paren_for_end(expr)?;
        let prefix = expr[..open_idx].trim();
        let inner = expr[open_idx + 1..expr.len() - 1].trim();

        let (receiver, kind, closure_str) = if let Some(rec) = prefix
            .strip_suffix(".map_or")
            .or_else(|| prefix.strip_suffix(".map_or_else"))
        {
            // Find top-level comma separating default and closure
            let mut depth = 0i32;
            let mut brace_depth = 0i32;
            let mut in_single = false;
            let mut in_double = false;
            let mut escaped = false;
            let mut comma_idx = None;
            for (i, c) in inner.char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if c == '\\' && (in_single || in_double) {
                    escaped = true;
                    continue;
                }
                match c {
                    '\'' if !in_double => in_single = !in_single,
                    '"' if !in_single => in_double = !in_double,
                    '(' if !in_single && !in_double => depth += 1,
                    ')' if !in_single && !in_double => depth -= 1,
                    '{' if !in_single && !in_double => brace_depth += 1,
                    '}' if !in_single && !in_double => brace_depth -= 1,
                    ',' if !in_single && !in_double && depth == 0 && brace_depth == 0 => {
                        comma_idx = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let comma_idx = comma_idx?;
            if inner[..comma_idx].trim().is_empty() {
                return None;
            }
            (
                rec.trim(),
                CombinatorKind::MapOr,
                inner[comma_idx + 1..].trim(),
            )
        } else if let Some(rec) = prefix.strip_suffix(".is_some_and") {
            (rec.trim(), CombinatorKind::IsSomeAnd, inner)
        } else if let Some(rec) = prefix.strip_suffix(".and_then") {
            (rec.trim(), CombinatorKind::AndThen, inner)
        } else if let Some(rec) = prefix.strip_suffix(".filter") {
            (rec.trim(), CombinatorKind::Filter, inner)
        } else if let Some(rec) = prefix.strip_suffix(".map") {
            (rec.trim(), CombinatorKind::Map, inner)
        } else {
            return None;
        };

        if receiver.is_empty() || !Self::looks_like_identifier_or_path(receiver) {
            return None;
        }
        let (param, body) = Self::parse_unary_closure(closure_str)?;

        if let Some(reason) = Self::lookup_unset_var(receiver, unset_vars) {
            return Some(OperandVal::Unset(reason));
        }

        match self.resolve_value(receiver, context) {
            Some(val) if !val.is_null() => {
                let mut local_ctx = context.clone();
                local_ctx.state.insert(param.to_string(), val.clone());
                let mut local_unset = unset_vars.clone();
                local_unset.remove(param);
                let evaluated = self.evaluate_closure_body(body, &local_ctx, &local_unset);
                Some(match (kind, evaluated) {
                    (_, err @ OperandVal::Error(_)) => err,
                    (_, unset @ OperandVal::Unset(_)) => unset,
                    (CombinatorKind::IsSomeAnd, OperandVal::Value(v)) => {
                        OperandVal::Value(serde_json::Value::Bool(Self::is_truthy(&v)))
                    }
                    (CombinatorKind::Filter, OperandVal::Value(v)) => {
                        if Self::is_truthy(&v) {
                            OperandVal::Value(val)
                        } else {
                            OperandVal::Unset(format!(
                                "Filtered variable '{receiver}' did not satisfy predicate"
                            ))
                        }
                    }
                    (
                        CombinatorKind::MapOr | CombinatorKind::Map | CombinatorKind::AndThen,
                        val_op,
                    ) => val_op,
                })
            }
            Some(_) => Some(OperandVal::Unset(format!("Variable '{receiver}' is null"))),
            None => Some(OperandVal::Unset(format!(
                "Variable '{receiver}' is not set"
            ))),
        }
    }

    /// Evaluate `if <cond> { <then_expr> } else { <else_expr> }`.
    /// A missing `else` branch defaults to `"false"` so one-armed `if` guards fail closed.
    fn evaluate_if_else_internal(
        &self,
        expr: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> Option<InternalEval> {
        let expr = expr.trim();
        let rest = expr.strip_prefix("if")?.trim_start();

        // Find first `{` outside quotes and parens
        let mut paren_depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let mut open_brace = None;
        for (i, c) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' && (in_single || in_double) {
                escaped = true;
                continue;
            }
            match c {
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                '(' if !in_single && !in_double => paren_depth += 1,
                ')' if !in_single && !in_double => paren_depth -= 1,
                '{' if !in_single && !in_double && paren_depth == 0 => {
                    open_brace = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let open_brace = open_brace?;
        let cond_str = rest[..open_brace].trim();
        let close_brace = Self::find_matching_brace(rest, open_brace)?;
        let then_str = rest[open_brace + 1..close_brace].trim();
        let after_then = rest[close_brace + 1..].trim();

        let else_str = if after_then.is_empty() {
            "false"
        } else {
            let after_else = after_then.strip_prefix("else")?.trim();
            if after_else.starts_with('{') {
                let else_close = Self::find_matching_brace(after_else, 0)?;
                after_else[1..else_close].trim()
            } else if after_else.starts_with("if ") || after_else.starts_with("if(") {
                after_else
            } else {
                return None;
            }
        };

        match self.evaluate_inline_internal(cond_str, context, unset_vars) {
            InternalEval::Pass => {
                Some(self.evaluate_rust_code_internal(then_str, context, unset_vars))
            }
            InternalEval::Fail(_) => {
                Some(self.evaluate_rust_code_internal(else_str, context, unset_vars))
            }
            unset @ InternalEval::Unset(_) => Some(unset),
            err @ InternalEval::Error(_) => Some(err),
        }
    }

    fn find_matching_brace(s: &str, open_idx: usize) -> Option<usize> {
        let mut depth = 0i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        for (i, c) in s[open_idx..].char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' && (in_single || in_double) {
                escaped = true;
                continue;
            }
            match c {
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                '{' if !in_single && !in_double => depth += 1,
                '}' if !in_single && !in_double => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(open_idx + i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Evaluate the RHS of a `let <ident> = <rhs>` statement.
    fn evaluate_let_rhs_internal(
        &self,
        rhs: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> OperandVal {
        let rhs = rhs.trim();
        if let Some(val) = self.try_evaluate_combinator(rhs, context, unset_vars) {
            return val;
        }
        if let Some(s) = Self::parse_quoted_literal(rhs) {
            return OperandVal::Value(serde_json::Value::String(s));
        }
        if rhs == "true" {
            return OperandVal::Value(serde_json::Value::Bool(true));
        }
        if rhs == "false" {
            return OperandVal::Value(serde_json::Value::Bool(false));
        }
        if rhs == "null" || rhs == "None" {
            return OperandVal::Value(serde_json::Value::Null);
        }
        if let Ok(n) = rhs.parse::<i64>() {
            return OperandVal::Value(serde_json::Value::Number(n.into()));
        }
        if let Ok(n) = rhs.parse::<f64>() {
            if let Some(num) = serde_json::Number::from_f64(n) {
                return OperandVal::Value(serde_json::Value::Number(num));
            }
        }
        // Check for top-level `+` string concatenation
        if let Some(parts) = Self::split_top_level_logical(rhs, "+") {
            let mut combined = String::new();
            for part in parts {
                let part = part.trim().trim_start_matches('&').trim();
                if let Some(s) = Self::parse_quoted_literal(part) {
                    combined.push_str(&s);
                } else if let Some(reason) = Self::lookup_unset_var(part, unset_vars) {
                    return OperandVal::Unset(reason);
                } else if let Some(v) = self.resolve_value(part, context) {
                    if let Some(s) = v.as_str() {
                        combined.push_str(s);
                    } else if v.is_null() {
                        return OperandVal::Unset(format!("Variable '{part}' is null"));
                    } else {
                        return OperandVal::Error(format!(
                            "Non-string operand '{part}' in `+` expression"
                        ));
                    }
                } else if self.is_unresolved_variable_path(part, context) {
                    return OperandVal::Unset(format!("Variable '{part}' is not set"));
                } else {
                    return OperandVal::Error(format!(
                        "Could not resolve operand '{part}' in `+` expression"
                    ));
                }
            }
            return OperandVal::Value(serde_json::Value::String(combined));
        }
        if Self::looks_like_identifier_or_path(rhs) {
            if let Some(reason) = Self::lookup_unset_var(rhs, unset_vars) {
                return OperandVal::Unset(reason);
            }
        }
        if let Some(val) = self.resolve_value(rhs, context) {
            return OperandVal::Value(val);
        }
        match self.evaluate_inline_internal(rhs, context, unset_vars) {
            InternalEval::Pass => OperandVal::Value(serde_json::Value::Bool(true)),
            InternalEval::Fail(_) => OperandVal::Value(serde_json::Value::Bool(false)),
            InternalEval::Unset(reason) => OperandVal::Unset(reason),
            InternalEval::Error(msg) => OperandVal::Error(msg),
        }
    }

    /// Evaluate Rust-like pseudocode
    fn evaluate_rust_code(&self, code: &str, context: &GuardrailContext) -> EvaluationResult {
        let unset_vars = HashMap::new();
        self.evaluate_rust_code_internal(code, context, &unset_vars)
            .into_evaluation_result()
    }

    fn evaluate_rust_code_internal(
        &self,
        code: &str,
        context: &GuardrailContext,
        unset_vars: &HashMap<String, String>,
    ) -> InternalEval {
        let cleaned = Self::strip_rust_comments(code);
        if cleaned.trim().is_empty() {
            return InternalEval::Error("Empty Rust code block".to_string());
        }

        let mut local_ctx = context.clone();
        let mut local_unset = unset_vars.clone();
        let statements = Self::split_rust_statements(&cleaned);
        let mut evaluated_assertion = false;
        let mut last_let_unset: Option<String> = None;

        for stmt in statements {
            let stmt = stmt.trim();
            if stmt.is_empty() {
                continue;
            }
            if let Some(rest) = stmt.strip_prefix("let ") {
                let rest = rest.trim_start();
                let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
                if let Some(eq_idx) = rest.find('=') {
                    let lhs = rest[..eq_idx].trim();
                    let ident = lhs.split(':').next().unwrap_or(lhs).trim();
                    let rhs = rest[eq_idx + 1..].trim();
                    match self.evaluate_let_rhs_internal(rhs, &local_ctx, &local_unset) {
                        OperandVal::Value(val) => {
                            local_unset.remove(ident);
                            local_ctx.state.insert(ident.to_string(), val);
                        }
                        OperandVal::Unset(reason) => {
                            last_let_unset = Some(reason.clone());
                            local_ctx.state.remove(ident);
                            local_unset.insert(ident.to_string(), reason);
                        }
                        OperandVal::Error(msg) => return InternalEval::Error(msg),
                    }
                } else {
                    return InternalEval::Unset(format!(
                        "Unbound `let` statement '{stmt}' in guardrail block"
                    ));
                }
                continue;
            }
            if stmt.starts_with("if ") || stmt.starts_with("if(") {
                if let Some(result) = self.evaluate_if_else_internal(stmt, &local_ctx, &local_unset)
                {
                    evaluated_assertion = true;
                    if !matches!(result, InternalEval::Pass) {
                        return result;
                    }
                    continue;
                }
            }
            evaluated_assertion = true;
            let result = self.evaluate_inline_internal(stmt, &local_ctx, &local_unset);
            if !matches!(result, InternalEval::Pass) {
                return result;
            }
        }

        if !evaluated_assertion {
            if let Some(reason) = last_let_unset {
                return InternalEval::Unset(reason);
            }
            return InternalEval::Unset(
                "Rust guardrail block ended with only `let` bindings and no boolean expression"
                    .to_string(),
            );
        }

        InternalEval::Pass
    }

    /// Evaluate JSON logic
    ///
    /// Supports a subset of JSON Logic operators:
    /// - Comparison: "==", "!=", ">", "<", ">=", "<="
    /// - Logic: "and", "or", "!" (not)
    /// - Existence: "exists" (check if value exists in context)
    /// - Regex: "match" (regex pattern matching)
    /// - Context access: "var" (access context variables)
    pub fn evaluate_json_logic(&self, logic: &str, context: &GuardrailContext) -> EvaluationResult {
        // Try to parse as JSON
        let json_value: serde_json::Value = match serde_json::from_str(logic.trim()) {
            Ok(v) => v,
            Err(_) => {
                // Not valid JSON - try to evaluate as inline expression
                return self.evaluate_inline_expression(logic, context);
            }
        };

        self.evaluate_json_value_internal(&json_value, context)
            .into_evaluation_result()
    }

    /// Recursively evaluate a JSON value as JSON Logic (preserving typed `InternalEval::Unset`)
    fn evaluate_json_value_internal(
        &self,
        value: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        match value {
            serde_json::Value::Object(map) => {
                if map.is_empty() {
                    return InternalEval::Pass;
                }
                // JSON Logic operators are single-key objects
                if let Some((op, args)) = map.iter().next() {
                    return self.evaluate_json_operator(op, args, context);
                }
                InternalEval::Pass
            }
            serde_json::Value::Bool(b) => {
                if *b {
                    InternalEval::Pass
                } else {
                    InternalEval::Fail("Boolean condition is false".to_string())
                }
            }
            serde_json::Value::String(s) => {
                // Treat as inline expression (preserves InternalEval::Unset directly)
                self.evaluate_inline_internal(s, context, &HashMap::new())
            }
            _ => InternalEval::Error(format!("Unsupported JSON Logic value: {:?}", value)),
        }
    }

    /// Evaluate a JSON Logic operator
    fn evaluate_json_operator(
        &self,
        op: &str,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        match op {
            // Comparison operators
            "==" | "===" => self.evaluate_json_comparison(args, context, |a, b| a == b, "=="),
            "!=" | "!==" => self.evaluate_json_comparison(args, context, |a, b| a != b, "!="),
            ">" => self.evaluate_json_numeric_comparison(args, context, |a, b| a > b, ">"),
            ">=" => self.evaluate_json_numeric_comparison(args, context, |a, b| a >= b, ">="),
            "<" => self.evaluate_json_numeric_comparison(args, context, |a, b| a < b, "<"),
            "<=" => self.evaluate_json_numeric_comparison(args, context, |a, b| a <= b, "<="),

            // Logic operators
            "and" | "&&" => self.evaluate_json_and(args, context),
            "or" | "||" => self.evaluate_json_or(args, context),
            "!" | "not" => self.evaluate_json_not(args, context),

            // String operators
            "contains" => self.evaluate_json_contains(args, context),
            "match" => self.evaluate_json_match(args, context),

            // Existence check
            "exists" => self.evaluate_json_exists(args, context),
            "var" => self.evaluate_json_var(args, context),

            // Unknown operator
            _ => InternalEval::Error(format!("Unknown JSON Logic operator: '{}'", op)),
        }
    }

    /// Evaluate JSON Logic comparison (== and !=), failing closed when either operand is unset
    fn evaluate_json_comparison(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
        compare: fn(&serde_json::Value, &serde_json::Value) -> bool,
        op_name: &str,
    ) -> InternalEval {
        let arr = match args.as_array() {
            Some(a) if a.len() >= 2 => a,
            _ => {
                return InternalEval::Error(format!("'{}' requires 2 arguments", op_name));
            }
        };

        if let Some(unset_reason) = self.check_json_source_set(&arr[0], context) {
            return InternalEval::Unset(unset_reason);
        }
        if let Some(unset_reason) = self.check_json_source_set(&arr[1], context) {
            return InternalEval::Unset(unset_reason);
        }

        let left = match self.resolve_json_operand(&arr[0], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };
        let right = match self.resolve_json_operand(&arr[1], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };

        if compare(&left, &right) {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!("{} {} {} is false", left, op_name, right))
        }
    }

    /// Evaluate JSON Logic numeric comparison (>, >=, <, <=), failing closed when either operand is unset
    fn evaluate_json_numeric_comparison(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
        compare: fn(f64, f64) -> bool,
        op_name: &str,
    ) -> InternalEval {
        let arr = match args.as_array() {
            Some(a) if a.len() >= 2 => a,
            _ => {
                return InternalEval::Error(format!("'{}' requires 2 numeric arguments", op_name));
            }
        };

        if let Some(unset_reason) = self.check_json_source_set(&arr[0], context) {
            return InternalEval::Unset(unset_reason);
        }
        if let Some(unset_reason) = self.check_json_source_set(&arr[1], context) {
            return InternalEval::Unset(unset_reason);
        }

        let left_val = match self.resolve_json_operand(&arr[0], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };
        let right_val = match self.resolve_json_operand(&arr[1], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };

        let left_num = match left_val.as_f64() {
            Some(n) => n,
            None => {
                return InternalEval::Error(format!("Left operand '{}' is not a number", left_val));
            }
        };

        let right_num = match right_val.as_f64() {
            Some(n) => n,
            None => {
                return InternalEval::Error(format!(
                    "Right operand '{}' is not a number",
                    right_val
                ));
            }
        };

        if compare(left_num, right_num) {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!("{} {} {} is false", left_num, op_name, right_num))
        }
    }

    /// Evaluate JSON Logic AND (propagating `InternalEval::Unset` without erasing its variant)
    fn evaluate_json_and(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let arr = match args.as_array() {
            Some(a) => a,
            None => {
                // Single argument
                return self.evaluate_json_value_internal(args, context);
            }
        };

        for (i, arg) in arr.iter().enumerate() {
            match self.evaluate_json_value_internal(arg, context) {
                InternalEval::Pass => continue,
                InternalEval::Fail(reason) => {
                    return InternalEval::Fail(format!("AND condition {} failed: {}", i, reason));
                }
                unset @ InternalEval::Unset(_) => return unset,
                error @ InternalEval::Error(_) => return error,
            }
        }
        InternalEval::Pass
    }

    /// Evaluate JSON Logic OR (preserving `InternalEval::Unset` when all branches fail)
    fn evaluate_json_or(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let arr = match args.as_array() {
            Some(a) => a,
            None => {
                return self.evaluate_json_value_internal(args, context);
            }
        };

        let mut fail_reasons = Vec::new();
        let mut first_unset: Option<String> = None;
        for arg in arr.iter() {
            match self.evaluate_json_value_internal(arg, context) {
                InternalEval::Pass => return InternalEval::Pass,
                InternalEval::Fail(reason) => fail_reasons.push(reason),
                InternalEval::Unset(reason) => {
                    if first_unset.is_none() {
                        first_unset = Some(reason.clone());
                    }
                    fail_reasons.push(reason);
                }
                error @ InternalEval::Error(_) => return error,
            }
        }
        if let Some(unset_reason) = first_unset {
            return InternalEval::Unset(unset_reason);
        }
        InternalEval::Fail(format!(
            "All OR conditions failed: {}",
            fail_reasons.join("; ")
        ))
    }

    /// Evaluate JSON Logic NOT (never flips ANY unset-variable failure into Pass)
    fn evaluate_json_not(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let target = match args.as_array() {
            Some(arr) if arr.len() == 1 => &arr[0],
            _ => args,
        };
        match self.evaluate_json_value_internal(target, context) {
            InternalEval::Pass => InternalEval::Fail("NOT condition: inner was true".to_string()),
            InternalEval::Fail(_) => InternalEval::Pass,
            unset @ InternalEval::Unset(_) => unset,
            error @ InternalEval::Error(_) => error,
        }
    }

    fn is_known_json_context_var(s: &str) -> bool {
        let trimmed = s.trim();
        if !Self::looks_like_identifier_or_path(trimmed) {
            return false;
        }
        let root = trimmed
            .trim_start_matches('&')
            .split(['.', '('])
            .next()
            .unwrap_or(trimmed);
        matches!(
            root,
            "agent_output"
                | "output"
                | "tool_input"
                | "tool_output"
                | "agent_name"
                | "current_agent"
                | "tool_name"
                | "current_tool"
                | "workflow_name"
        ) || trimmed.starts_with("state.")
            || trimmed.starts_with("agent_outputs.")
            || trimmed.starts_with("workflow_inputs.")
            || trimmed.starts_with("args.")
    }

    fn extract_json_var_path(val: &serde_json::Value) -> Option<&str> {
        match val {
            serde_json::Value::String(s) => Some(s.as_str()),
            serde_json::Value::Array(arr) => arr.first().and_then(|v| v.as_str()),
            _ => None,
        }
    }

    fn check_json_source_set(
        &self,
        raw: &serde_json::Value,
        context: &GuardrailContext,
    ) -> Option<String> {
        match raw {
            serde_json::Value::Object(map) if map.contains_key("var") => {
                let Some(var_path) = map.get("var").and_then(Self::extract_json_var_path) else {
                    return Some("Variable reference is missing path".to_string());
                };
                self.resolve_value(var_path, context)
                    .or_else(|| context.state.get(var_path).cloned())
                    .is_none_or(|v| v.is_null())
                    .then(|| format!("Variable '{var_path}' is not set"))
            }
            serde_json::Value::String(s) if Self::is_known_json_context_var(s) => self
                .resolve_value(s, context)
                .or_else(|| context.state.get(s).cloned())
                .is_none_or(|v| v.is_null())
                .then(|| format!("Variable '{s}' is not set")),
            _ => None,
        }
    }

    /// Evaluate JSON Logic contains (checking both operands for unset variables)
    fn evaluate_json_contains(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let arr = match args.as_array() {
            Some(a) if a.len() >= 2 => a,
            _ => {
                return InternalEval::Error(
                    "'contains' requires [source, pattern] arguments".to_string(),
                );
            }
        };

        if let Some(unset_reason) = self.check_json_source_set(&arr[0], context) {
            return InternalEval::Unset(unset_reason);
        }
        if let Some(unset_reason) = self.check_json_source_set(&arr[1], context) {
            return InternalEval::Unset(unset_reason);
        }

        let source = match self.resolve_json_operand(&arr[0], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };
        let pattern = match self.resolve_json_operand(&arr[1], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };

        let source_owned = source.to_string();
        let pattern_owned = pattern.to_string();
        let source_str = source.as_str().unwrap_or(&source_owned);
        let pattern_str = pattern.as_str().unwrap_or(&pattern_owned);

        if source_str.contains(pattern_str) {
            InternalEval::Pass
        } else {
            InternalEval::Fail(format!(
                "'{}' does not contain '{}'",
                source_str, pattern_str
            ))
        }
    }

    /// Evaluate JSON Logic regex match (checking both operands for unset variables)
    fn evaluate_json_match(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let arr = match args.as_array() {
            Some(a) if a.len() >= 2 => a,
            _ => {
                return InternalEval::Error(
                    "'match' requires [source, pattern] arguments".to_string(),
                );
            }
        };

        if let Some(unset_reason) = self.check_json_source_set(&arr[0], context) {
            return InternalEval::Unset(unset_reason);
        }
        if let Some(unset_reason) = self.check_json_source_set(&arr[1], context) {
            return InternalEval::Unset(unset_reason);
        }

        let source = match self.resolve_json_operand(&arr[0], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };
        let pattern = match self.resolve_json_operand(&arr[1], context) {
            OperandVal::Value(v) => v,
            OperandVal::Unset(reason) => return InternalEval::Unset(reason),
            OperandVal::Error(msg) => return InternalEval::Error(msg),
        };

        let source_owned = source.to_string();
        let pattern_owned = pattern.to_string();
        let source_str = source.as_str().unwrap_or(&source_owned);
        let pattern_str = pattern.as_str().unwrap_or(&pattern_owned);

        match Regex::new(pattern_str) {
            Ok(regex) => {
                if regex.is_match(source_str) {
                    InternalEval::Pass
                } else {
                    InternalEval::Fail(format!(
                        "'{}' does not match pattern '{}'",
                        source_str, pattern_str
                    ))
                }
            }
            Err(e) => {
                InternalEval::Error(format!("Invalid regex pattern '{}': {}", pattern_str, e))
            }
        }
    }

    /// Evaluate JSON Logic exists
    fn evaluate_json_exists(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let var_path = match args {
            serde_json::Value::String(s) => s.as_str(),
            _ => {
                return InternalEval::Error("'exists' requires a variable path string".to_string());
            }
        };

        match self
            .resolve_value(var_path, context)
            .or_else(|| context.state.get(var_path).cloned())
        {
            Some(v) if !v.is_null() => InternalEval::Pass,
            _ => InternalEval::Fail(format!("Variable '{}' does not exist", var_path)),
        }
    }

    /// Evaluate JSON Logic var (resolve value from context; unset fails closed)
    fn evaluate_json_var(
        &self,
        args: &serde_json::Value,
        context: &GuardrailContext,
    ) -> InternalEval {
        let Some(var_path) = Self::extract_json_var_path(args) else {
            return InternalEval::Error("'var' requires a variable path string".to_string());
        };

        // Try standard resolution, then fallback to state lookup
        let value = self
            .resolve_value(var_path, context)
            .or_else(|| context.state.get(var_path).cloned());

        match value {
            Some(val) if !val.is_null() => {
                if Self::is_truthy(&val) {
                    InternalEval::Pass
                } else {
                    InternalEval::Fail(format!("Variable '{}' is falsy", var_path))
                }
            }
            _ => InternalEval::Unset(format!("Variable '{}' is not set", var_path)),
        }
    }

    /// Resolve a JSON operand (either literal or context reference), never substituting
    /// `Null` or a bare context variable name when a referenced variable is unset.
    fn resolve_json_operand(
        &self,
        value: &serde_json::Value,
        context: &GuardrailContext,
    ) -> OperandVal {
        match value {
            serde_json::Value::Object(map) if map.contains_key("var") => {
                let Some(var_path) = map.get("var").and_then(Self::extract_json_var_path) else {
                    return OperandVal::Error("'var' requires a variable path string".to_string());
                };
                match self
                    .resolve_value(var_path, context)
                    .or_else(|| context.state.get(var_path).cloned())
                {
                    Some(v) if !v.is_null() => OperandVal::Value(v),
                    _ => OperandVal::Unset(format!("Variable '{var_path}' is not set")),
                }
            }
            serde_json::Value::Object(map) if map.len() == 1 => {
                // Nested JSON Logic operator — propagate Unset and Error!
                match self.evaluate_json_value_internal(value, context) {
                    InternalEval::Pass => OperandVal::Value(serde_json::Value::Bool(true)),
                    InternalEval::Fail(_) => OperandVal::Value(serde_json::Value::Bool(false)),
                    InternalEval::Unset(reason) => OperandVal::Unset(reason),
                    InternalEval::Error(message) => OperandVal::Error(message),
                }
            }
            serde_json::Value::String(s) => {
                match self
                    .resolve_value(s, context)
                    .or_else(|| context.state.get(s).cloned())
                {
                    Some(v) if !v.is_null() => OperandVal::Value(v),
                    _ if Self::is_known_json_context_var(s) => {
                        OperandVal::Unset(format!("Variable '{s}' is not set"))
                    }
                    _ => OperandVal::Value(serde_json::Value::String(s.clone())),
                }
            }
            _ => OperandVal::Value(value.clone()),
        }
    }

    /// Evaluate regex pattern directly (fail closed if neither agent_output nor tool_output is set)
    fn evaluate_regex_pattern(
        &self,
        pattern: &str,
        context: &GuardrailContext,
    ) -> EvaluationResult {
        let Some(source) = context
            .agent_output
            .as_deref()
            .or(context.tool_output.as_deref())
        else {
            return EvaluationResult::Fail {
                reason: "Neither agent_output nor tool_output is set".to_string(),
            };
        };

        match Regex::new(pattern.trim()) {
            Ok(regex) => {
                if regex.is_match(source) {
                    EvaluationResult::Pass
                } else {
                    EvaluationResult::Fail {
                        reason: format!("Pattern '{pattern}' did not match"),
                    }
                }
            }
            Err(e) => EvaluationResult::Error {
                message: format!("Invalid regex pattern: {e}"),
            },
        }
    }

    /// Resolve a value from the context using dot notation (e.g., "state.count")
    fn resolve_value(&self, path: &str, context: &GuardrailContext) -> Option<serde_json::Value> {
        enum Transform<'a> {
            Len,
            ToLowercase,
            Clone,
            Unwrap,
            UnwrapOrDefault,
            UnwrapOr,
            IsSome,
            IsNone,
            IsEmpty,
            ContainsKey(&'a str),
            Get(&'a str),
        }

        let mut path = path.trim().trim_start_matches('&').trim();
        let mut transforms: Vec<Transform<'_>> = Vec::new();
        loop {
            if let Some(stripped) = path.strip_suffix(".len()") {
                transforms.push(Transform::Len);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".to_lowercase()") {
                transforms.push(Transform::ToLowercase);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".clone()") {
                transforms.push(Transform::Clone);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".unwrap()") {
                transforms.push(Transform::Unwrap);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".unwrap_or_default()") {
                transforms.push(Transform::UnwrapOrDefault);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".is_some()") {
                transforms.push(Transform::IsSome);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".is_none()") {
                transforms.push(Transform::IsNone);
                path = stripped.trim();
            } else if let Some(stripped) = path.strip_suffix(".is_empty()") {
                transforms.push(Transform::IsEmpty);
                path = stripped.trim();
            } else if let Some(open_idx) = Self::find_matching_open_paren_for_end(path) {
                let prefix = &path[..open_idx];
                let arg = path[open_idx + 1..path.len() - 1].trim();
                if let Some(base) = prefix
                    .strip_suffix(".unwrap_or")
                    .or_else(|| prefix.strip_suffix(".unwrap_or_else"))
                {
                    transforms.push(Transform::UnwrapOr);
                    path = base.trim();
                    continue;
                }
                if let Some(base) = prefix.strip_suffix(".contains_key") {
                    transforms.push(Transform::ContainsKey(arg));
                    path = base.trim();
                    continue;
                }
                if let Some(base) = prefix.strip_suffix(".get") {
                    transforms.push(Transform::Get(arg));
                    path = base.trim();
                    continue;
                }
                break;
            } else {
                break;
            }
        }
        transforms.reverse();

        let mut current = self.resolve_base_value(path, context);
        if matches!(&current, Some(serde_json::Value::Null)) {
            current = None;
        }

        for transform in transforms {
            match transform {
                Transform::Clone => {}
                // Fail closed on unset guardrail variables: never substitute defaults via
                // `.unwrap_or(...)` or `.unwrap_or_default()` that could satisfy a safety check.
                Transform::Unwrap | Transform::UnwrapOrDefault | Transform::UnwrapOr => {
                    current.as_ref()?;
                }
                Transform::IsSome => {
                    // Fail closed when receiver is unset/null instead of returning false/true.
                    current.as_ref()?;
                    current = Some(serde_json::Value::Bool(true));
                }
                Transform::IsNone => {
                    // Fail closed when receiver is unset/null so `.is_none()` never passes an unset field.
                    current.as_ref()?;
                    current = Some(serde_json::Value::Bool(false));
                }
                Transform::IsEmpty => {
                    let is_empty = match &current {
                        None | Some(serde_json::Value::Null) => return None,
                        Some(serde_json::Value::String(s)) => s.is_empty(),
                        Some(serde_json::Value::Array(a)) => a.is_empty(),
                        Some(serde_json::Value::Object(o)) => o.is_empty(),
                        _ => false,
                    };
                    current = Some(serde_json::Value::Bool(is_empty));
                }
                Transform::ContainsKey(key_raw) => {
                    let key = key_raw.trim_matches('\'').trim_matches('"');
                    let has_key = match &current {
                        Some(serde_json::Value::Object(o)) => o.contains_key(key),
                        None | Some(serde_json::Value::Null) => return None,
                        _ => false,
                    };
                    current = Some(serde_json::Value::Bool(has_key));
                }
                Transform::Get(key_raw) => {
                    let key = key_raw.trim_matches('\'').trim_matches('"');
                    current = match current {
                        Some(serde_json::Value::Object(mut o)) => o.remove(key),
                        _ => None,
                    };
                    if matches!(&current, Some(serde_json::Value::Null)) {
                        current = None;
                    }
                }
                Transform::Len => {
                    let len = match &current {
                        Some(serde_json::Value::String(s)) => s.len(),
                        Some(serde_json::Value::Array(a)) => a.len(),
                        Some(serde_json::Value::Object(o)) => o.len(),
                        None | Some(serde_json::Value::Null) => return None,
                        _ => return None,
                    };
                    current = Some(serde_json::Value::Number((len as u64).into()));
                }
                Transform::ToLowercase => {
                    let s = match &current {
                        Some(serde_json::Value::String(s)) => s.to_lowercase(),
                        Some(serde_json::Value::Null) | None => return None,
                        Some(other) => other.to_string().to_lowercase(),
                    };
                    current = Some(serde_json::Value::String(s));
                }
            }
        }

        current
    }

    fn resolve_base_value(
        &self,
        path: &str,
        context: &GuardrailContext,
    ) -> Option<serde_json::Value> {
        let path = path.trim();
        let (had_args_prefix, stripped_path) = if let Some(rest) = path.strip_prefix("args.") {
            (true, rest.trim())
        } else {
            (false, path)
        };

        let parts: Vec<&str> = stripped_path.split('.').collect();
        if parts.is_empty() || parts[0].is_empty() {
            return None;
        }

        let (root, consumed) = match parts[0] {
            "state" => {
                if parts.len() == 1 {
                    let map: serde_json::Map<String, serde_json::Value> = context
                        .state
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    (Some(serde_json::Value::Object(map)), 1)
                } else {
                    (context.state.get(parts[1]).cloned(), 2)
                }
            }
            "agent_outputs" => {
                if parts.len() == 1 {
                    let mut map: serde_json::Map<String, serde_json::Value> = context
                        .agent_outputs
                        .iter()
                        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
                        .collect();
                    for (k, v) in &context.state {
                        map.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    (Some(serde_json::Value::Object(map)), 1)
                } else {
                    let val = context
                        .agent_outputs
                        .get(parts[1])
                        .map(|s| serde_json::Value::String(s.clone()))
                        .or_else(|| context.state.get(parts[1]).cloned());
                    (val, 2)
                }
            }
            "workflow_inputs" => {
                if parts.len() == 1 {
                    let map: serde_json::Map<String, serde_json::Value> = context
                        .workflow_inputs
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    (Some(serde_json::Value::Object(map)), 1)
                } else {
                    (context.workflow_inputs.get(parts[1]).cloned(), 2)
                }
            }
            "agent_output" | "output" => (
                context.agent_output.clone().map(serde_json::Value::String),
                1,
            ),
            "tool_input" => (context.tool_input.clone().map(serde_json::Value::String), 1),
            "tool_output" => (
                context.tool_output.clone().map(serde_json::Value::String),
                1,
            ),
            "agent_name" | "current_agent" => (
                context
                    .current_agent
                    .clone()
                    .map(serde_json::Value::String)
                    .or_else(|| context.state.get("agent_name").cloned()),
                1,
            ),
            "tool_name" | "current_tool" => (
                context
                    .current_tool
                    .clone()
                    .map(serde_json::Value::String)
                    .or_else(|| context.state.get("tool_name").cloned()),
                1,
            ),
            "workflow_name" => (context.state.get("workflow_name").cloned(), 1),
            "git_branch" => (
                context
                    .git_branch
                    .clone()
                    .map(serde_json::Value::String)
                    .or_else(|| context.state.get("git_branch").cloned())
                    .or_else(|| {
                        Some(serde_json::Value::String(
                            super::types::resolve_current_git_branch(),
                        ))
                    }),
                1,
            ),
            "args" if had_args_prefix => {
                // `args.args` / `args.args.<field>` accesses ONLY tool-call input JSON (never workflow state).
                if parts.len() == 1 {
                    let obj = context.tool_input.as_deref().and_then(|s| {
                        serde_json::from_str::<serde_json::Value>(s)
                            .ok()
                            .filter(|v| v.is_object())
                    });
                    (obj, 1)
                } else {
                    let key = parts[1];
                    let from_tool_input = context
                        .tool_input
                        .as_deref()
                        .and_then(|s| {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
                                v.get(key).cloned()
                            } else if key == "command" {
                                Some(serde_json::Value::String(s.to_string()))
                            } else {
                                None
                            }
                        })
                        .filter(|v| !v.is_null());
                    (from_tool_input, 2)
                }
            }
            ident => {
                let val = context
                    .state
                    .get(ident)
                    .cloned()
                    .or_else(|| {
                        context
                            .agent_outputs
                            .get(ident)
                            .map(|s| serde_json::Value::String(s.clone()))
                    })
                    .or_else(|| context.workflow_inputs.get(ident).cloned());
                (val, 1)
            }
        };

        let mut current = root?;
        for part in &parts[consumed..] {
            current = current.get(part)?.clone();
        }
        Some(current)
    }

    /// Check if a JSON value is truthy
    fn is_truthy(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Bool(b) => *b,
            serde_json::Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
            serde_json::Value::String(s) => !s.is_empty(),
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Object(o) => !o.is_empty(),
            serde_json::Value::Null => false,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/guardrails/engine/engine_test.rs"]
mod tests;
