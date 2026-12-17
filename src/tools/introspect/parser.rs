//! Language Parsers for Code Introspection
//!
//! Provides regex- and lexical-scanner-based symbol extraction for Rust,
//! Python, and TypeScript/JavaScript across introspection depth levels.

use regex::Regex;
use std::path::Path;

use super::budget::Depth;

/// Supported programming languages
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Python,
    TypeScript,
    JavaScript,
    Go,
    Java,
    C,
    Cpp,
    Kotlin,
    Ruby,
    Php,
    Swift,
    Unknown,
}

impl Language {
    /// Detect language from file path and optional override
    pub fn detect(path: &Path, override_lang: Option<&str>) -> Self {
        if let Some(lang) = override_lang {
            if !lang.eq_ignore_ascii_case("auto") {
                return Self::parse(lang);
            }
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("rs") => Self::Rust,
            Some("py" | "pyw" | "pyi") => Self::Python,
            Some("ts" | "tsx" | "mts" | "cts") => Self::TypeScript,
            Some("js" | "jsx" | "mjs" | "cjs") => Self::JavaScript,
            Some("go") => Self::Go,
            Some("java") => Self::Java,
            Some("c") => Self::C,
            Some("cpp" | "cc" | "cxx" | "h" | "hpp" | "hh" | "hxx") => Self::Cpp,
            Some("kt" | "kts") => Self::Kotlin,
            Some("rb") => Self::Ruby,
            Some("php") => Self::Php,
            Some("swift") => Self::Swift,
            _ => Self::Unknown,
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "rust" | "rs" => Self::Rust,
            "python" | "py" | "pyw" | "pyi" => Self::Python,
            "typescript" | "ts" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "javascript" | "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "go" | "golang" => Self::Go,
            "java" => Self::Java,
            "c" => Self::C,
            "cpp" | "c++" | "cxx" => Self::Cpp,
            "kotlin" | "kt" | "kts" => Self::Kotlin,
            "ruby" | "rb" => Self::Ruby,
            "php" => Self::Php,
            "swift" => Self::Swift,
            _ => Self::Unknown,
        }
    }
}

/// A parsed code file with extracted symbols
#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub language: Language,
    pub imports: Vec<Import>,
    pub symbols: Vec<Symbol>,
    pub module_doc: Option<String>,
    /// True when one or more non-comment declarations failed lexical extraction.
    pub partial: bool,
}

/// An import statement
#[derive(Debug, Clone)]
pub struct Import {
    pub path: String,
    pub alias: Option<String>,
    pub is_glob: bool,
}

/// A code symbol (function, struct, trait, etc.)
#[derive(Debug, Clone)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub visibility: Visibility,
    pub signature: String,
    pub documentation: Option<String>,
    pub line_start: usize,
    pub line_end: Option<usize>,
    pub children: Vec<Symbol>,
    pub attributes: Vec<String>,
}

/// Type of code symbol
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Module,
    Const,
    Static,
    TypeAlias,
    Field,
    Method,
    Variant,
    Macro,
    Class,
    Property,
}

/// Visibility modifier
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Visibility {
    Public,
    PublicCrate,
    PublicSuper,
    Restricted(String),
    Private,
}

impl Visibility {
    /// Source prefix for this visibility (`"pub "`, `"pub(crate) "`, … or
    /// empty for private items).
    pub fn prefix(&self) -> &'static str {
        match self {
            Visibility::Public => "pub ",
            Visibility::PublicCrate => "pub(crate) ",
            Visibility::PublicSuper => "pub(super) ",
            Visibility::Restricted(_) => "pub(...) ",
            Visibility::Private => "",
        }
    }
}

impl Symbol {
    /// Render the symbol as a string for output
    pub fn render(&self) -> String {
        let mut result = String::new();

        // Documentation
        if let Some(doc) = &self.documentation {
            for line in doc.lines() {
                result.push_str(&format!("/// {}\n", line));
            }
        }

        // Attributes
        for attr in &self.attributes {
            result.push_str(&format!("{}\n", attr));
        }

        result.push_str(&format!("{}{}\n", self.visibility.prefix(), self.signature));

        result
    }

    /// Get brief representation (name + kind)
    pub fn brief(&self) -> String {
        format!("{:?}: {}", self.kind, self.name)
    }
}

/// Parse source code into structured representation
pub fn parse(content: &str, language: Language) -> ParsedFile {
    match language {
        Language::Rust => parse_rust(content),
        Language::Python => parse_python(content),
        Language::TypeScript | Language::JavaScript => parse_typescript(content, language),
        other => parse_generic(content, other),
    }
}

use std::sync::LazyLock;

static RUST_DOC_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*//!\s*(.+)$").expect("valid rust doc regex"));
static RUST_USE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*use\s+(.+);$").expect("valid rust use regex"));
static RUST_FN_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r##"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*fn\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)"##,
    )
    .expect("valid rust fn header regex")
});
static RUST_STRUCT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(struct|enum|(?:unsafe\s+)?union)\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust struct regex")
});
static RUST_TRAIT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:(?:unsafe|auto)\s+)*trait\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust trait regex")
});
static RUST_TYPE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:default\s+)?type\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust type regex")
});
static RUST_CONST_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:default\s+)?const\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust const regex")
});
static RUST_STATIC_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:(?:default|unsafe|safe)\s+)*static(\s+mut\b)?\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust static regex")
});
static RUST_MOD_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:unsafe\s+)?mod\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust mod regex")
});
static RUST_MACRO_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)macro_rules!\s+(r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust macro_rules regex")
});
static PY_IMPORT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:from\s+(\S+)\s+import\s+(.+)|import\s+(.+))$")
        .expect("valid python import regex")
});
static TS_FN_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:async\s+)?(function|const)\s+([A-Za-z_$][A-Za-z0-9_$]*)")
        .expect("valid ts fn header regex")
});
static TS_TYPE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*(?:export\s+)?(?:declare\s+)?(interface|type)\s+([A-Za-z_$][A-Za-z0-9_$]*)",
    )
    .expect("valid ts type regex")
});

/// Extract a byte range discovered on `masked` back out of `content` when the
/// byte range lands on valid UTF-8 char boundaries in `content`, falling back
/// to the masked slice otherwise so multi-byte UTF-8 characters replaced with
/// ASCII spaces inside comments/strings can never panic.
fn safe_slice_range<'a>(content: &'a str, masked: &'a str, start: usize, end: usize) -> &'a str {
    if start <= end
        && end <= content.len()
        && content.is_char_boundary(start)
        && content.is_char_boundary(end)
    {
        &content[start..end]
    } else {
        let m_end = end.min(masked.len());
        let m_start = start.min(m_end);
        &masked[m_start..m_end]
    }
}

fn is_ascii_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_ascii_ws(s: &str, mut idx: usize) -> usize {
    let bytes = s.as_bytes();
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn skip_horizontal_ws(s: &str, mut idx: usize) -> usize {
    let bytes = s.as_bytes();
    while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\t') {
        idx += 1;
    }
    idx
}

/// Scan balanced `<...>` in a comment/string-masked buffer starting at `open_idx`
/// (where `masked.as_bytes()[open_idx] == b'<'`), returning the byte offset
/// immediately after the matching `>`.
///
/// Ignores `->` and `=>` arrows and angle brackets nested inside `(...)`,
/// `[...]`, or const-generic `= { ... }` blocks, and rejects unclosed `<` before
/// an item body `{` or `;`.
pub(crate) fn scan_balanced_angle(masked: &str, open_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    if bytes.get(open_idx) != Some(&b'<') {
        return None;
    }
    let mut i = open_idx + 1;
    let mut angle_depth = 1usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut prev_non_ws = b'<';

    while i < bytes.len() {
        let b = bytes[i];
        if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
            if b == b'-' && bytes.get(i + 1) == Some(&b'>') {
                prev_non_ws = b'>';
                i += 2;
                continue;
            }
            if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
                prev_non_ws = b'>';
                i += 2;
                continue;
            }
            match b {
                b'<' => {
                    angle_depth += 1;
                    prev_non_ws = b'<';
                    i += 1;
                    continue;
                }
                b'>' => {
                    angle_depth -= 1;
                    if angle_depth == 0 {
                        return Some(i + 1);
                    }
                    prev_non_ws = b'>';
                    i += 1;
                    continue;
                }
                b';' => return None,
                b'{' if prev_non_ws != b'=' => return None,
                _ => {}
            }
        }

        match b {
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    return None;
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                if bracket_depth == 0 {
                    return None;
                }
                bracket_depth -= 1;
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            prev_non_ws = b;
        }
        i += 1;
    }
    None
}

/// Scan balanced `(...)` in a comment/string-masked buffer starting at `open_idx`
/// (where `masked.as_bytes()[open_idx] == b'('`), returning the byte offset
/// immediately after the matching `)`.
pub(crate) fn scan_balanced_parens(masked: &str, open_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    if bytes.get(open_idx) != Some(&b'(') {
        return None;
    }
    let mut i = open_idx + 1;
    let mut paren_depth = 1usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren_depth += 1,
            b')' => {
                paren_depth -= 1;
                if paren_depth == 0 {
                    return Some(i + 1);
                }
            }
            b'[' => bracket_depth += 1,
            b']' => {
                if bracket_depth == 0 {
                    return None;
                }
                bracket_depth -= 1;
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn starts_with_keyword_at(s: &str, idx: usize, kw: &str) -> bool {
    let bytes = s.as_bytes();
    if idx + kw.len() > bytes.len() || s.get(idx..idx + kw.len()) != Some(kw) {
        return false;
    }
    let prev_is_raw_prefix =
        bytes.get(idx.wrapping_sub(1)) == Some(&b'#') && idx >= 2 && bytes[idx - 2] == b'r';
    let prev_is_lifetime = idx > 0 && bytes[idx - 1] == b'\'';
    let prev_ok = idx == 0
        || !(is_ascii_ident_byte(bytes[idx - 1]) || prev_is_raw_prefix || prev_is_lifetime);
    let next_ok = idx + kw.len() == bytes.len() || !is_ascii_ident_byte(bytes[idx + kw.len()]);
    prev_ok && next_ok
}

/// A single-line top-level Rust clause produced after masking comments, strings,
/// attributes, macro bodies, and multi-line `(...)` / `[...]` groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RustMaskedClause<'a> {
    pub line_idx: usize,
    pub abs_offset: usize,
    pub text: &'a str,
}

/// Split a comment/string/attribute/macro-masked Rust buffer into top-level item
/// clauses while tracking `(` and `[` delimiter depth across lines.
pub(crate) fn split_rust_masked_clauses(masked: &str) -> (Vec<RustMaskedClause<'_>>, bool) {
    let bytes = masked.as_bytes();
    let mut clauses = Vec::new();
    let mut group_stack: Vec<u8> = Vec::new();
    let mut unbalanced_group = false;
    let mut line_start = 0usize;
    let mut line_idx = 0usize;

    while line_start < bytes.len() {
        let nl_pos = masked[line_start..]
            .find('\n')
            .map(|off| line_start + off)
            .unwrap_or(bytes.len());
        let line_end = if nl_pos > line_start && bytes[nl_pos - 1] == b'\r' {
            nl_pos - 1
        } else {
            nl_pos
        };
        let mut clause_start = group_stack.is_empty().then_some(line_start);

        for offset in line_start..line_end {
            let b = bytes[offset];
            let in_group = !group_stack.is_empty();
            match b {
                b'(' | b'[' => group_stack.push(b),
                b')' => {
                    if group_stack.last() == Some(&b'(') {
                        group_stack.pop();
                        if group_stack.is_empty() && clause_start.is_none() {
                            clause_start = Some(offset + 1);
                        }
                    } else {
                        unbalanced_group = true;
                    }
                }
                b']' => {
                    if group_stack.last() == Some(&b'[') {
                        group_stack.pop();
                        if group_stack.is_empty() && clause_start.is_none() {
                            clause_start = Some(offset + 1);
                        }
                    } else {
                        unbalanced_group = true;
                    }
                }
                b'{' | b';' if !in_group => {
                    if let Some(start) = clause_start {
                        let text = &masked[start..=offset];
                        if !text.trim().is_empty() {
                            clauses.push(RustMaskedClause {
                                line_idx,
                                abs_offset: start,
                                text,
                            });
                        }
                    }
                    clause_start = Some(offset + 1);
                }
                b'}' if !in_group => {
                    if let Some(start) = clause_start {
                        let text = &masked[start..offset];
                        if !text.trim().is_empty() {
                            clauses.push(RustMaskedClause {
                                line_idx,
                                abs_offset: start,
                                text,
                            });
                        }
                    }
                    clause_start = Some(offset + 1);
                }
                _ => {}
            }
        }

        if let Some(start) = clause_start {
            if start < line_end {
                let tail = &masked[start..line_end];
                if !tail.trim().is_empty() {
                    clauses.push(RustMaskedClause {
                        line_idx,
                        abs_offset: start,
                        text: tail,
                    });
                }
            }
        }
        if nl_pos >= bytes.len() {
            break;
        }
        line_start = nl_pos + 1;
        line_idx += 1;
    }

    if !group_stack.is_empty() {
        unbalanced_group = true;
    }
    (clauses, unbalanced_group)
}

pub(crate) fn is_existential_impl_position(before: &str) -> bool {
    let mut b = before.trim_end();
    if let Some(stripped) = b.strip_suffix("mut") {
        if stripped.ends_with(char::is_whitespace) || stripped.ends_with('&') {
            b = stripped.trim_end();
        }
    }
    if let Some(q_idx) = b.rfind('\'') {
        let after_q = &b[q_idx + 1..];
        if !after_q.is_empty()
            && after_q.bytes().all(is_ascii_ident_byte)
            && b[..q_idx].trim_end().ends_with('&')
        {
            b = b[..q_idx].trim_end();
        }
    }
    b.ends_with("->")
        || b.ends_with(':')
        || b.ends_with('=')
        || b.ends_with('&')
        || b.ends_with('+')
        || b.ends_with(',')
        || b.ends_with('<')
        || b.ends_with('(')
}

fn skip_rust_pub_visibility_at(masked: &str, idx: usize) -> Option<usize> {
    if !starts_with_keyword_at(masked, idx, "pub") {
        return None;
    }
    let bytes = masked.as_bytes();
    let mut cur = skip_ascii_ws(masked, idx + 3);
    if bytes.get(cur) == Some(&b'(') {
        let mut depth = 1usize;
        cur += 1;
        while cur < bytes.len() && depth > 0 {
            match bytes[cur] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            cur += 1;
        }
        if depth != 0 {
            return None;
        }
        cur = skip_ascii_ws(masked, cur);
    }
    Some(cur)
}

/// True when `masked[idx..]` begins a Rust item declaration at delimiter depth 0
/// (excluding struct/union `pub field: T` fields, fn-pointer types `fn(...)`,
/// `*const T`, `&raw const`, inline `const { ... }`, `'static`,
/// `static [move] |...|`, `unsafe { ... }`, and existential `-> impl Trait`).
pub(crate) fn is_depth_zero_rust_item_start(masked: &str, mut idx: usize) -> bool {
    let bytes = masked.as_bytes();
    let Some(&b) = bytes.get(idx) else {
        return false;
    };
    if !b.is_ascii_alphabetic() {
        return false;
    }
    if idx > 0 {
        let prev = bytes[idx - 1];
        if is_ascii_ident_byte(prev) || prev == b'\'' {
            return false;
        }
        if prev == b'#' && idx >= 2 && bytes[idx - 2] == b'r' {
            return false;
        }
    }
    let before = masked[..idx].trim_end();
    if before.ends_with('.') || before.ends_with("::") {
        return false;
    }

    let had_pub = if let Some(after_pub) = skip_rust_pub_visibility_at(masked, idx) {
        idx = after_pub;
        true
    } else {
        false
    };

    for kw in ["struct", "enum", "trait", "mod", "type"] {
        if starts_with_keyword_at(masked, idx, kw) {
            return true;
        }
    }
    if had_pub && starts_with_keyword_at(masked, idx, "macro") {
        return true;
    }
    if starts_with_keyword_at(masked, idx, "macro_rules") {
        let after = masked[idx + "macro_rules".len()..].trim_start();
        return after.is_empty() || after.starts_with('!');
    }
    if starts_with_keyword_at(masked, idx, "fn") {
        let after = skip_ascii_ws(masked, idx + 2);
        return bytes.get(after) != Some(&b'(');
    }
    if starts_with_keyword_at(masked, idx, "const") {
        if before.ends_with('*') {
            return false;
        }
        if let Some(before_raw) = before.strip_suffix("raw") {
            if before_raw.trim_end().ends_with('&') {
                return false;
            }
        }
        let after = skip_ascii_ws(masked, idx + 5);
        return bytes.get(after) != Some(&b'{');
    }
    if starts_with_keyword_at(masked, idx, "static") {
        let after = skip_ascii_ws(masked, idx + 6);
        return bytes.get(after) != Some(&b'|') && !starts_with_keyword_at(masked, after, "move");
    }
    if starts_with_keyword_at(masked, idx, "union") {
        let after = &masked[idx + 5..];
        if !after.starts_with(char::is_whitespace) {
            return false;
        }
        let after_ws = after.trim_start();
        let is_raw = after_ws.starts_with("r#");
        let Some(ident) = take_rust_ident_str(after_ws) else {
            return false;
        };
        if !is_raw && is_rust_strict_keyword(ident) {
            return false;
        }
        let ident_len = ident.len() + if is_raw { 2 } else { 0 };
        let rest = after_ws[ident_len..].trim_start();
        return rest.is_empty()
            || rest.starts_with('{')
            || rest.starts_with('<')
            || rest.starts_with(';')
            || starts_with_keyword_at(rest, 0, "where");
    }
    if starts_with_keyword_at(masked, idx, "impl") {
        if is_existential_impl_position(before) {
            return false;
        }
        let rest = &masked[idx + 4..];
        return rest.is_empty()
            || rest.starts_with(char::is_whitespace)
            || rest.starts_with('<')
            || rest.starts_with('{');
    }
    if starts_with_keyword_at(masked, idx, "unsafe") {
        let after = skip_ascii_ws(masked, idx + 6);
        if bytes.get(after) == Some(&b'{') {
            return false;
        }
        let after_quals = strip_rust_fn_qualifiers(&masked[idx..]);
        if let Some(after_fn) = after_quals.strip_prefix("fn") {
            if after_fn.trim_start().starts_with('(') {
                return false;
            }
        }
        if starts_with_keyword_at(masked, after, "extern") {
            let after_ext = masked[after + 6..].trim_start();
            return starts_with_keyword_at(after_ext, 0, "crate") || after_quals.starts_with("fn");
        }
        return [
            "fn", "trait", "impl", "static", "mod", "union", "async", "const", "auto",
        ]
        .iter()
        .any(|kw| starts_with_keyword_at(masked, after, kw));
    }
    if starts_with_keyword_at(masked, idx, "extern") {
        let after_quals = strip_rust_fn_qualifiers(&masked[idx..]);
        if let Some(after_fn) = after_quals.strip_prefix("fn") {
            if after_fn.trim_start().starts_with('(') {
                return false;
            }
        }
        let after_ext = masked[idx + 6..].trim_start();
        return starts_with_keyword_at(after_ext, 0, "crate") || after_quals.starts_with("fn");
    }
    if starts_with_keyword_at(masked, idx, "async") {
        let after = skip_ascii_ws(masked, idx + 5);
        return ["fn", "unsafe", "extern"]
            .iter()
            .any(|kw| starts_with_keyword_at(masked, after, kw));
    }
    if starts_with_keyword_at(masked, idx, "default") {
        let after = skip_ascii_ws(masked, idx + 7);
        return [
            "fn", "const", "type", "static", "impl", "unsafe", "async", "extern",
        ]
        .iter()
        .any(|kw| starts_with_keyword_at(masked, after, kw));
    }
    if starts_with_keyword_at(masked, idx, "auto") {
        let after = skip_ascii_ws(masked, idx + 4);
        return starts_with_keyword_at(masked, after, "trait");
    }
    if starts_with_keyword_at(masked, idx, "safe") {
        let after = skip_ascii_ws(masked, idx + 4);
        let after_quals = strip_rust_fn_qualifiers(&masked[idx..]);
        if let Some(after_fn) = after_quals.strip_prefix("fn") {
            if after_fn.trim_start().starts_with('(') {
                return false;
            }
        }
        return ["fn", "static", "extern"]
            .iter()
            .any(|kw| starts_with_keyword_at(masked, after, kw));
    }
    false
}

/// True when `clause[after_header_offset..]` still contains a depth-0 trailing
/// declaration (e.g. `pub type A = i32 pub fn b() {` missing `;` between items).
pub(crate) fn clause_has_trailing_unparsed_rust_decl(
    clause: &str,
    after_header_offset: usize,
) -> bool {
    let bytes = clause.as_bytes();
    let mut i = skip_ascii_ws(clause, after_header_offset.min(bytes.len()));
    if bytes.get(i) == Some(&b'<') {
        if let Some(after_gen) = scan_balanced_angle(clause, i) {
            i = skip_ascii_ws(clause, after_gen);
        }
    }
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        if brace_depth == 0
            && paren_depth == 0
            && bracket_depth == 0
            && is_depth_zero_rust_item_start(clause, i)
        {
            return true;
        }
        match bytes[i] {
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    false
}

/// Scan from `start_idx` for a balanced `;` terminating a `const`, `static`, or
/// `type` item, returning `None` if a new depth-0 item declaration starts first.
pub(crate) fn find_balanced_rust_semicolon_end(masked: &str, start_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut i = start_idx.min(bytes.len());
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        if brace_depth == 0 && paren_depth == 0 && bracket_depth == 0 {
            if bytes[i] == b';' {
                return Some(i);
            }
            if is_depth_zero_rust_item_start(masked, i) {
                return None;
            }
        }
        match bytes[i] {
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    return None;
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                if bracket_depth == 0 {
                    return None;
                }
                bracket_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn scan_rust_return_type(masked: &str, after_parens: usize) -> Option<String> {
    let mut cursor = skip_horizontal_ws(masked, after_parens);
    if masked.as_bytes().get(cursor) == Some(&b'\r') {
        cursor += 1;
    }
    if masked.as_bytes().get(cursor) == Some(&b'\n') {
        let next = skip_ascii_ws(masked, cursor + 1);
        if masked[next..].starts_with("->") {
            cursor = next;
        }
    }
    if !masked[cursor..].starts_with("->") {
        return None;
    }
    cursor += 2;
    let ret_start = skip_horizontal_ws(masked, cursor);
    let bytes = masked.as_bytes();
    let mut i = ret_start;
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 {
            if b == b'{' || b == b';' {
                break;
            }
            if starts_with_keyword_at(masked, i, "where") {
                break;
            }
            if b == b'\n' {
                if !masked[ret_start..i].trim().is_empty() {
                    break;
                }
                let next = skip_ascii_ws(masked, i + 1);
                if next >= bytes.len()
                    || [
                        "pub", "fn", "struct", "enum", "trait", "impl", "mod", "use", "const",
                        "static", "type", "unsafe", "async", "default", "extern",
                    ]
                    .iter()
                    .any(|kw| starts_with_keyword_at(masked, next, kw))
                    || bytes[next] == b'#'
                {
                    break;
                }
            }
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            continue;
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'<' if paren_depth == 0 && bracket_depth == 0 => angle_depth += 1,
            b'>' if paren_depth == 0 && bracket_depth == 0 && angle_depth > 0 => {
                angle_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }

    let trimmed = masked[ret_start..i].trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn scan_rust_fn_signature<'a>(
    content: &'a str,
    masked: &'a str,
    after_name: usize,
) -> Option<(&'a str, Option<String>)> {
    let mut cursor = skip_ascii_ws(masked, after_name);
    if masked.as_bytes().get(cursor) == Some(&b'<') {
        cursor = scan_balanced_angle(masked, cursor)?;
        cursor = skip_ascii_ws(masked, cursor);
    }
    if masked.as_bytes().get(cursor) != Some(&b'(') {
        return None;
    }
    let open_paren = cursor;
    let after_parens = scan_balanced_parens(masked, open_paren)?;
    let params = safe_slice_range(content, masked, open_paren + 1, after_parens - 1);
    let ret = scan_rust_return_type(masked, after_parens);
    Some((params, ret))
}

/// Strip optional Rust visibility (`pub`, `pub(crate)`, `pub(in ...)`), returning
/// `None` if `pub(` is opened without a matching `)`.
pub(crate) fn strip_rust_visibility(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    let Some(after_pub) = s.strip_prefix("pub") else {
        return Some(("", s));
    };
    if after_pub.is_empty() {
        return Some(("pub", ""));
    }
    let ws_trimmed = after_pub.trim_start_matches([' ', '\t']);
    if ws_trimmed.starts_with('(') {
        let open_idx = s.len() - ws_trimmed.len();
        let close_end = scan_balanced_parens(s, open_idx)?;
        return Some((&s[..close_end], s[close_end..].trim_start()));
    }
    if after_pub.starts_with(char::is_whitespace) {
        return Some(("pub", after_pub.trim_start()));
    }
    // Identifier starting with `pub` (e.g. `publish()`), not visibility.
    Some(("", s))
}

/// Strip any sequence of Rust function qualifiers (`default`, `const`, `async`,
/// `unsafe`, `safe`, `extern` + optional ABI string) from the front of `s`.
pub(crate) fn strip_rust_fn_qualifiers(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        let mut progressed = false;
        for kw in ["default", "const", "async", "unsafe", "safe"] {
            if let Some(rest) = s.strip_prefix(kw) {
                if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                    s = rest.trim_start();
                    progressed = true;
                    break;
                }
            }
        }
        if progressed {
            continue;
        }
        if let Some(after_ext) = s.strip_prefix("extern") {
            if after_ext.is_empty()
                || after_ext.starts_with(char::is_whitespace)
                || after_ext.starts_with('"')
            {
                let mut ext_rest = after_ext.trim_start();
                if let Some(after_q) = ext_rest.strip_prefix('"') {
                    if let Some(close) = after_q.find('"') {
                        ext_rest = after_q[close + 1..].trim_start();
                    } else {
                        break;
                    }
                } else if ext_rest.starts_with("r\"") || ext_rest.starts_with("r#") {
                    let hashes = ext_rest[1..].bytes().take_while(|&b| b == b'#').count();
                    let prefix_len = 1 + hashes;
                    if ext_rest.as_bytes().get(prefix_len) == Some(&b'"') {
                        let body = &ext_rest[prefix_len + 1..];
                        let needle = format!("\"{}", "#".repeat(hashes));
                        if let Some(close) = body.find(&needle) {
                            ext_rest = body[close + needle.len()..].trim_start();
                        } else {
                            break;
                        }
                    }
                }
                s = ext_rest;
                continue;
            }
        }
        break;
    }
    s
}

pub(crate) fn take_rust_ident_str(s: &str) -> Option<&str> {
    let s = s.trim_start();
    let s = s.strip_prefix("r#").unwrap_or(s);
    let first = s.chars().next()?;
    if !first.is_ascii_alphabetic() && first != '_' {
        return None;
    }
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(s.len());
    (!s[..end].is_empty()).then_some(&s[..end])
}

/// Strip leading balanced Rust attributes (`#[...]` / `#![...]`, including
/// optional whitespace `# [...]` / `# ! [...]` and multiple consecutive
/// attributes) from the front of a single comment/string-masked line.
///
/// Returns `Ok(remaining_trimmed)` when zero or more leading attributes were
/// cleanly stripped, or `Err(())` when an unclosed `#[` / `#![` attribute was
/// encountered on the line.
pub(crate) fn strip_leading_rust_attributes(mut s: &str) -> std::result::Result<&str, ()> {
    loop {
        s = s.trim_start();
        let Some(after_hash) = s.strip_prefix('#') else {
            return Ok(s);
        };
        let mut rest = after_hash.trim_start();
        if let Some(after_bang) = rest.strip_prefix('!') {
            rest = after_bang.trim_start();
        }
        if !rest.starts_with('[') {
            return Ok(s);
        }
        let bytes = rest.as_bytes();
        let mut idx = 1usize;
        let mut depth = 1usize;
        while idx < bytes.len() && depth > 0 {
            match bytes[idx] {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => {}
            }
            idx += 1;
        }
        if depth != 0 {
            return Err(());
        }
        s = &rest[idx..];
    }
}

/// Blank out balanced Rust outer/inner attributes (`#[...]` and `#![...]`,
/// plus an optional byte-0 `#!/...` shebang) in an already comment/string-masked
/// buffer while preserving every `'\n'` and 1:1 byte offsets.
///
/// Returns `(attribute_masked_buffer, has_unclosed_attribute)`.
pub(crate) fn mask_rust_attributes_preserving_layout(masked: &str) -> (String, bool) {
    let bytes = masked.as_bytes();
    let mut out = bytes.to_vec();
    let mut unclosed = false;
    let mut i = 0usize;

    // Blank a file-leading shebang `#!/...` when it is not an inner attribute `#![...]`.
    if bytes.starts_with(b"#!") {
        let after_bang = skip_ascii_ws(masked, 2);
        if bytes.get(after_bang) != Some(&b'[') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            blank_non_newlines(&mut out, 0..i);
        }
    }

    while i < bytes.len() {
        if bytes[i] == b'#' {
            let mut j = skip_ascii_ws(masked, i + 1);
            if bytes.get(j) == Some(&b'!') {
                j = skip_ascii_ws(masked, j + 1);
            }
            if bytes.get(j) == Some(&b'[') {
                let start = i;
                let mut k = j + 1;
                let mut depth = 1usize;
                while k < bytes.len() && depth > 0 {
                    match bytes[k] {
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        _ => {}
                    }
                    k += 1;
                }
                if depth == 0 {
                    blank_non_newlines(&mut out, start..k);
                    i = k;
                    continue;
                }
                unclosed = true;
                blank_non_newlines(&mut out, start..bytes.len());
                break;
            }
        }
        if let Some(ch) = masked[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }

    (
        String::from_utf8(out).expect("ASCII attribute masking preserves valid UTF-8"),
        unclosed,
    )
}

fn scan_balanced_rust_macro_delim(bytes: &[u8], open_idx: usize) -> std::result::Result<usize, ()> {
    let expected_first = match bytes.get(open_idx) {
        Some(b'{') => b'}',
        Some(b'(') => b')',
        Some(b'[') => b']',
        _ => return Err(()),
    };
    let mut stack = vec![expected_first];
    let mut k = open_idx + 1;
    while k < bytes.len() {
        match bytes[k] {
            b'{' => stack.push(b'}'),
            b'(' => stack.push(b')'),
            b'[' => stack.push(b']'),
            b'}' | b')' | b']' => {
                if stack.last() == Some(&bytes[k]) {
                    stack.pop();
                    if stack.is_empty() {
                        return Ok(k);
                    }
                } else {
                    return Err(());
                }
            }
            _ => {}
        }
        k += 1;
    }
    Err(())
}

fn take_rust_ident_at(s: &str, pos: usize) -> Option<(bool, &str, usize)> {
    let bytes = s.as_bytes();
    if pos >= bytes.len() {
        return None;
    }
    let (is_raw, start) = if bytes[pos] == b'r'
        && bytes.get(pos + 1) == Some(&b'#')
        && bytes
            .get(pos + 2)
            .copied()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
    {
        (true, pos + 2)
    } else if bytes[pos].is_ascii_alphabetic() || bytes[pos] == b'_' {
        (false, pos)
    } else {
        return None;
    };
    let mut end = start + 1;
    while end < bytes.len() && is_ascii_ident_byte(bytes[end]) {
        end += 1;
    }
    Some((is_raw, &s[start..end], end))
}

fn mask_delim_group_at(
    bytes: &[u8],
    delim_pos: usize,
    out: &mut [u8],
    unbalanced: &mut bool,
) -> Option<usize> {
    match scan_balanced_rust_macro_delim(bytes, delim_pos) {
        Ok(close_idx) => {
            blank_non_newlines(out, (delim_pos + 1)..close_idx);
            Some(close_idx + 1)
        }
        Err(()) => {
            *unbalanced = true;
            blank_non_newlines(out, (delim_pos + 1)..bytes.len());
            None
        }
    }
}

/// Blank out the interior token trees of Rust macro invocations (`path! { ... }`,
/// `path!(...)`, `path![...]`), `macro_rules! name { ... }`, and declarative
/// `macro name ... { ... }` bodies in an already comment/string/attribute-masked
/// buffer while preserving outer delimiters, every `'\n'`, and 1:1 byte offsets.
pub(crate) fn mask_rust_macro_bodies_preserving_layout(attr_masked: &str) -> (String, bool) {
    let bytes = attr_masked.as_bytes();
    let mut out = bytes.to_vec();
    let mut unbalanced = false;
    let mut i = 0usize;

    while i < bytes.len() {
        let prev_is_ident_or_quote =
            i > 0 && (is_ascii_ident_byte(bytes[i - 1]) || bytes[i - 1] == b'\'');
        if !prev_is_ident_or_quote {
            if let Some((is_raw, ident, ident_end)) = take_rust_ident_at(attr_masked, i) {
                let after_ident = skip_ascii_ws(attr_masked, ident_end);

                if !is_raw
                    && ident == "macro_rules"
                    && bytes.get(after_ident) == Some(&b'!')
                    && bytes.get(after_ident + 1) != Some(&b'=')
                {
                    let after_bang = skip_ascii_ws(attr_masked, after_ident + 1);
                    let delim_pos = if let Some((_, _, name_end)) =
                        take_rust_ident_at(attr_masked, after_bang)
                    {
                        skip_ascii_ws(attr_masked, name_end)
                    } else {
                        after_bang
                    };
                    if matches!(bytes.get(delim_pos), Some(b'{' | b'(' | b'[')) {
                        let Some(next_i) =
                            mask_delim_group_at(bytes, delim_pos, &mut out, &mut unbalanced)
                        else {
                            break;
                        };
                        i = next_i;
                        continue;
                    }
                    i = ident_end;
                    continue;
                }

                if (is_raw || (!is_rust_strict_keyword(ident) && ident != "macro"))
                    && bytes.get(after_ident) == Some(&b'!')
                    && bytes.get(after_ident + 1) != Some(&b'=')
                {
                    let delim_pos = skip_ascii_ws(attr_masked, after_ident + 1);
                    if matches!(bytes.get(delim_pos), Some(b'{' | b'(' | b'[')) {
                        let Some(next_i) =
                            mask_delim_group_at(bytes, delim_pos, &mut out, &mut unbalanced)
                        else {
                            break;
                        };
                        i = next_i;
                        continue;
                    }
                }

                if !is_raw && ident == "macro" {
                    let before = attr_masked[..i].trim_end();
                    if !before.ends_with('.') && !before.ends_with("::") {
                        if let Some((name_raw, name, name_end)) =
                            take_rust_ident_at(attr_masked, after_ident)
                        {
                            if name_raw || (!is_rust_strict_keyword(name) && name != "macro") {
                                let mut delim_pos = skip_ascii_ws(attr_masked, name_end);
                                if bytes.get(delim_pos) == Some(&b'(') {
                                    let Some(after_paren) = mask_delim_group_at(
                                        bytes,
                                        delim_pos,
                                        &mut out,
                                        &mut unbalanced,
                                    ) else {
                                        break;
                                    };
                                    delim_pos = skip_ascii_ws(attr_masked, after_paren);
                                }
                                if bytes.get(delim_pos) == Some(&b'{') {
                                    let Some(next_i) = mask_delim_group_at(
                                        bytes,
                                        delim_pos,
                                        &mut out,
                                        &mut unbalanced,
                                    ) else {
                                        break;
                                    };
                                    i = next_i;
                                    continue;
                                }
                            }
                        }
                    }
                }

                i = ident_end;
                continue;
            }
        }

        if let Some(ch) = attr_masked[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }

    (
        String::from_utf8(out).expect("ASCII macro masking preserves valid UTF-8"),
        unbalanced,
    )
}

/// Extract the function name from a Rust `fn` item line (with any leading
/// same-line attributes, visibility, and qualifier order). Returns `None` for
/// non-function lines and fn-pointer types.
pub(crate) fn extract_rust_fn_decl_name(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
    {
        return None;
    }
    let trimmed = strip_leading_rust_attributes(trimmed).ok()?;
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (_, after_vis) = strip_rust_visibility(trimmed)?;
    let after_quals = strip_rust_fn_qualifiers(after_vis);
    let after_fn = after_quals.strip_prefix("fn")?;
    if !after_fn.starts_with(char::is_whitespace) {
        return None;
    }
    take_rust_ident_str(after_fn).map(str::to_string)
}

/// True when a comment/string-masked Rust line begins a `fn` item declaration
/// whose name could not be extracted (e.g. malformed `pub(...)`, split `fn\n`,
/// unclosed leading `#[...`, or macro token `fn $ident`), excluding fn-pointer
/// types (`pub fn(i32)`).
pub(crate) fn line_has_unparsed_rust_fn(masked_line: &str) -> bool {
    let trimmed = masked_line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(trimmed) = strip_leading_rust_attributes(trimmed) else {
        return true;
    };
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('#') {
        return starts_with_fn_token_anywhere(trimmed);
    }
    if extract_rust_fn_decl_name(trimmed).is_some() {
        return false;
    }
    let Some((_, after_vis)) = strip_rust_visibility(trimmed) else {
        return starts_with_fn_token_anywhere(trimmed);
    };
    let after_quals = strip_rust_fn_qualifiers(after_vis);
    if after_quals == "fn" {
        return true;
    }
    if let Some(rest) = after_quals.strip_prefix("fn") {
        if rest.starts_with(char::is_whitespace) {
            let next = rest.trim_start();
            // Tuple-struct field or bare fn-pointer type `fn(...)` is not an item decl unless `{` follows.
            if next.starts_with('(') {
                return next.ends_with('{');
            }
            return true;
        }
    }
    false
}

fn starts_with_fn_token_anywhere(s: &str) -> bool {
    for (idx, _) in s.match_indices("fn") {
        if starts_with_keyword_at(s, idx, "fn") {
            return true;
        }
    }
    false
}

fn is_rust_strict_keyword(ident: &str) -> bool {
    matches!(
        ident,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
    )
}

fn line_has_any_rust_item_keyword(s: &str) -> bool {
    for kw in [
        "fn",
        "trait",
        "struct",
        "enum",
        "union",
        "impl",
        "type",
        "const",
        "static",
        "mod",
        "macro_rules",
    ] {
        for (idx, _) in s.match_indices(kw) {
            if starts_with_keyword_at(s, idx, kw) {
                return true;
            }
        }
    }
    false
}

fn line_has_unparsed_rust_item(masked_line: &str) -> bool {
    if line_has_unparsed_rust_fn(masked_line) {
        return true;
    }
    let trimmed = masked_line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(trimmed) = strip_leading_rust_attributes(trimmed) else {
        return true;
    };
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('#') {
        return line_has_any_rust_item_keyword(trimmed);
    }
    let Some((vis_str, mut rest)) = strip_rust_visibility(trimmed) else {
        return line_has_any_rust_item_keyword(trimmed);
    };
    let mut saw_qual = false;
    loop {
        let mut stripped = false;
        for kw in ["unsafe", "auto", "default", "safe", "async"] {
            if let Some(after) = rest.strip_prefix(kw) {
                if after.is_empty() || after.starts_with(char::is_whitespace) {
                    rest = after.trim_start();
                    stripped = true;
                    saw_qual = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    for kw in ["trait", "struct", "enum", "type", "mod"] {
        if starts_with_keyword_at(rest, 0, kw) {
            return true;
        }
    }
    if starts_with_keyword_at(rest, 0, "union") {
        let after = &rest["union".len()..];
        let after_trimmed = after.trim_start();
        let is_field_or_expr = after_trimmed.starts_with(':')
            || after_trimmed.starts_with('(')
            || after_trimmed.starts_with('=')
            || after_trimmed.starts_with('.')
            || after_trimmed.starts_with(',')
            || after_trimmed.starts_with(';');
        if !is_field_or_expr
            && (!vis_str.is_empty()
                || saw_qual
                || (after.starts_with(char::is_whitespace) && take_rust_ident_str(after).is_some()))
        {
            return true;
        }
    }
    if starts_with_keyword_at(rest, 0, "macro_rules")
        && (rest["macro_rules".len()..].trim_start().is_empty()
            || rest["macro_rules".len()..].trim_start().starts_with('!'))
    {
        return true;
    }
    if starts_with_keyword_at(rest, 0, "impl") || rest.starts_with("impl<") {
        return true;
    }
    if starts_with_keyword_at(rest, 0, "static") {
        let after = rest["static".len()..].trim_start();
        if !after.starts_with('|') && !starts_with_keyword_at(after, 0, "move") {
            return true;
        }
    }
    if starts_with_keyword_at(rest, 0, "const") {
        let after = rest["const".len()..].trim_start();
        // Bare `const { ... }` inside a function body is an inline const block expression.
        if !(vis_str.is_empty() && !saw_qual && after.starts_with('{')) {
            return true;
        }
    }
    false
}

/// Parse a Rust `impl` header from `masked[line_offset..]` (handling `unsafe` /
/// `default` qualifiers and arbitrarily nested `<...>` generics), returning
/// `(trait_name_if_trait_impl, target_type_name)`.
pub(crate) fn parse_rust_impl_targets(
    masked: &str,
    line_offset: usize,
) -> Option<(Option<String>, String)> {
    let slice = &masked[line_offset.min(masked.len())..];
    let first_line = slice.lines().next().unwrap_or("");
    let mut trimmed = first_line.trim_start();
    let leading_ws = first_line.len() - trimmed.len();
    let mut cursor = line_offset + leading_ws;

    loop {
        let mut stripped = false;
        for kw in ["default", "unsafe"] {
            if let Some(after) = trimmed.strip_prefix(kw) {
                if after.starts_with(char::is_whitespace) {
                    let ws = after.len() - after.trim_start().len();
                    cursor += kw.len() + ws;
                    trimmed = after.trim_start();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }

    let after_impl = trimmed.strip_prefix("impl")?;
    if !after_impl.is_empty()
        && !after_impl.starts_with(char::is_whitespace)
        && !after_impl.starts_with('<')
    {
        return None;
    }
    cursor += 4;
    cursor = skip_ascii_ws(masked, cursor);
    if masked.as_bytes().get(cursor) == Some(&b'<') {
        cursor = scan_balanced_angle(masked, cursor)?;
        cursor = skip_ascii_ws(masked, cursor);
    }

    // Scan impl header up to `{`, `;`, or top-level `where`.
    let bytes = masked.as_bytes();
    let header_start = cursor;
    let mut i = header_start;
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut for_split: Option<(usize, usize)> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 {
            if b == b'{' || b == b';' || starts_with_keyword_at(masked, i, "where") {
                break;
            }
            if for_split.is_none()
                && starts_with_keyword_at(masked, i, "for")
                && i > header_start
                && bytes[i - 1].is_ascii_whitespace()
                && bytes.get(i + 3).is_some_and(|c| c.is_ascii_whitespace())
            {
                for_split = Some((i, i + 3));
            }
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            continue;
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'<' if paren_depth == 0 && bracket_depth == 0 => angle_depth += 1,
            b'>' if paren_depth == 0 && bracket_depth == 0 && angle_depth > 0 => {
                angle_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    if angle_depth != 0 || paren_depth != 0 || bracket_depth != 0 {
        return None;
    }

    let header = masked[header_start..i].trim();
    if header.is_empty() {
        return None;
    }
    if let Some((for_start, for_end)) = for_split {
        let trait_str = masked[header_start..for_start]
            .trim()
            .trim_start_matches('!');
        let target_str = masked[for_end..i].trim();
        let trait_name = extract_last_type_ident(trait_str);
        let target_name = extract_last_type_ident(target_str)?;
        Some((trait_name, target_name))
    } else {
        let target_name = extract_last_type_ident(header)?;
        Some((None, target_name))
    }
}

fn extract_last_type_ident(type_expr: &str) -> Option<String> {
    let mut s = type_expr.trim();
    // Strip leading reference / pointer / lifetime / mutability tokens (`&'a mut Foo<T>`).
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix('&') {
            s = rest;
            continue;
        }
        if let Some(rest) = s.strip_prefix('*') {
            s = rest;
            continue;
        }
        if s.starts_with('\'') {
            let end = s[1..]
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .map(|idx| idx + 1)
                .unwrap_or(s.len());
            s = &s[end..];
            continue;
        }
        for kw in ["mut", "const", "dyn", "impl"] {
            if let Some(rest) = s.strip_prefix(kw) {
                if rest.starts_with(char::is_whitespace) {
                    s = rest;
                    break;
                }
            }
        }
        break;
    }
    let base = s.split('<').next().unwrap_or(s).trim();
    let seg = base.rsplit("::").next().unwrap_or(base).trim();
    take_rust_ident_str(seg).map(str::to_string)
}

fn find_rust_header_delimiter(masked: &str, start_offset: usize) -> Option<(usize, u8)> {
    let bytes = masked.as_bytes();
    let mut i = start_offset.min(bytes.len());
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 && (b == b'{' || b == b';') {
            return Some((i, b));
        }
        if (b == b'-' || b == b'=') && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            continue;
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'<' if paren_depth == 0 && bracket_depth == 0 => angle_depth += 1,
            b'>' if paren_depth == 0 && bracket_depth == 0 && angle_depth > 0 => {
                angle_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn line_starts_rust_impl_header(attr_masked_line: &str) -> bool {
    let mut rest = attr_masked_line.trim_start();
    loop {
        let mut stripped = false;
        for kw in ["default", "unsafe"] {
            if let Some(after) = rest.strip_prefix(kw) {
                if after.starts_with(char::is_whitespace) {
                    rest = after.trim_start();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    let Some(after_impl) = rest.strip_prefix("impl") else {
        return false;
    };
    after_impl.is_empty()
        || after_impl.starts_with(char::is_whitespace)
        || after_impl.starts_with('<')
        || after_impl.starts_with('{')
}

/// Parse Rust code using lexical masking + balanced delimiter scanning
pub fn parse_rust(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut module_doc = None;
    let mut partial = false;

    // Extract module-level doc comment
    for line in content.lines().take(20) {
        if let Some(cap) = RUST_DOC_REGEX.captures(line) {
            let doc = cap.get(1).map(|m| m.as_str().to_string());
            let doc_str = doc.unwrap_or_default();
            module_doc = Some(format!("{}{}\n", module_doc.unwrap_or_default(), doc_str));
        }
    }

    let masked = mask_code_preserving_layout(content, Language::Rust);
    let (attr_masked, has_unclosed_attr) = mask_rust_attributes_preserving_layout(&masked);
    let (attr_masked, has_unbalanced_macro) =
        mask_rust_macro_bodies_preserving_layout(&attr_masked);
    let (clauses, has_unbalanced_group) = split_rust_masked_clauses(&attr_masked);
    if has_unclosed_attr || has_unbalanced_macro || has_unbalanced_group {
        partial = true;
    }

    // Extract imports (use statements) from non-comment/non-string/non-macro code lines
    for (raw_line, attr_masked_line) in content.lines().zip(attr_masked.lines()) {
        let Some(cap) = RUST_USE_REGEX.captures(attr_masked_line) else {
            continue;
        };
        if let Some(m) = cap.get(1) {
            let path = safe_slice_range(raw_line, attr_masked_line, m.start(), m.end())
                .trim()
                .to_string();
            if !path.is_empty() {
                imports.push(Import {
                    path,
                    alias: None,
                    is_glob: false,
                });
            }
        }
    }

    let mut covered_until_byte = 0usize;

    for clause_entry in clauses {
        let line_no = clause_entry.line_idx + 1;
        let clause_abs_offset = clause_entry.abs_offset;
        let clause = clause_entry.text;
        let leading_ws = clause.len() - clause.trim_start().len();
        let token_abs_offset = clause_abs_offset + leading_ws;
        if token_abs_offset < covered_until_byte {
            continue;
        }
        let is_existential_impl = is_existential_impl_position(&attr_masked[..clause_abs_offset]);
        let slice_from_clause = &attr_masked[clause_abs_offset..];

        // 1. Functions (including multi-line `pub fn\nsplit_name()`)
        if let Some(cap) = RUST_FN_HEADER_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let is_raw = cap.get(2).is_some();
            let name = cap
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            let Some((params, ret)) = scan_rust_fn_signature(content, &attr_masked, abs_name_end)
            else {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            };
            if full_match.end() <= clause.len()
                && clause_has_trailing_unparsed_rust_decl(clause, full_match.end())
            {
                partial = true;
            }
            if let Some((delim_idx, _)) = find_rust_header_delimiter(&attr_masked, abs_name_end) {
                covered_until_byte = covered_until_byte.max(delim_idx + 1);
            } else {
                covered_until_byte = covered_until_byte.max(abs_name_end);
            }
            let line_start = line_number_at(&attr_masked, abs_start);
            let line_end = find_rust_fn_body_end_line(&attr_masked, abs_start);
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let visibility = parse_visibility(vis_str);
            let signature = if let Some(ret) = ret {
                format!("fn {}({}) -> {}", name, params, ret)
            } else {
                format!("fn {}({})", name, params)
            };
            symbols.push(Symbol {
                name,
                kind: SymbolKind::Function,
                visibility,
                signature,
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 2. Structs, enums, and unions (`pub union` / `unsafe union` / `union`)
        if let Some(cap) = RUST_STRUCT_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let kw = cap.get(2).map(|m| m.as_str().trim()).unwrap_or("struct");
            let is_union = kw.ends_with("union");
            let is_unsafe_union = is_union && kw.starts_with("unsafe");
            let is_raw = cap.get(3).is_some();
            let name = cap
                .get(4)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();

            let after_name = skip_ascii_ws(&attr_masked, abs_name_end);
            // Bare contextual `union` in a non-declaration expression (`union foo = 1;`)
            if is_union
                && !is_unsafe_union
                && vis_str.is_empty()
                && matches!(
                    attr_masked.as_bytes().get(after_name),
                    Some(b':' | b'(' | b'=' | b'.' | b',')
                )
            {
                if clause_has_trailing_unparsed_rust_decl(clause, 0) {
                    partial = true;
                }
                continue;
            }

            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }

            let mut cursor = after_name;
            if attr_masked.as_bytes().get(cursor) == Some(&b'<') {
                let Some(after_gen) = scan_balanced_angle(&attr_masked, cursor) else {
                    partial = true;
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                    continue;
                };
                cursor = skip_ascii_ws(&attr_masked, after_gen);
            }

            if full_match.end() <= clause.len()
                && clause_has_trailing_unparsed_rust_decl(clause, full_match.end())
            {
                partial = true;
            }

            if is_union {
                let valid_union_follow = attr_masked.as_bytes().get(cursor) == Some(&b'{')
                    || starts_with_keyword_at(&attr_masked, cursor, "where");
                let line_end = find_rust_fn_body_end_line(&attr_masked, abs_start);
                if !valid_union_follow || line_end.is_none() {
                    partial = true;
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                    continue;
                }
                if let Some((delim_idx, _)) = find_rust_header_delimiter(&attr_masked, cursor) {
                    covered_until_byte = covered_until_byte.max(delim_idx + 1);
                } else {
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                }
                let line_start = line_number_at(&attr_masked, abs_start);
                let visibility = parse_visibility(vis_str);
                symbols.push(Symbol {
                    name: name.clone(),
                    kind: SymbolKind::Struct,
                    visibility,
                    signature: format!("union {}", name),
                    documentation: None,
                    line_start,
                    line_end,
                    children: Vec::new(),
                    attributes: Vec::new(),
                });
                continue;
            }

            let valid_follow = if kw == "enum" {
                attr_masked.as_bytes().get(cursor) == Some(&b'{')
                    || starts_with_keyword_at(&attr_masked, cursor, "where")
            } else {
                matches!(attr_masked.as_bytes().get(cursor), Some(b'{' | b'(' | b';'))
                    || starts_with_keyword_at(&attr_masked, cursor, "where")
            };
            let line_end = if kw == "enum" {
                find_rust_fn_body_end_line(&attr_masked, abs_start)
            } else {
                find_brace_span_end_line(&attr_masked, abs_start)
            };
            if !valid_follow || line_end.is_none() {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            if let Some((delim_idx, _)) = find_rust_header_delimiter(&attr_masked, cursor) {
                covered_until_byte = covered_until_byte.max(delim_idx + 1);
            } else {
                covered_until_byte = covered_until_byte.max(abs_name_end);
            }
            let line_start = line_number_at(&attr_masked, abs_start);
            let visibility = parse_visibility(vis_str);
            let (kind, signature) = if kw == "enum" {
                (SymbolKind::Enum, format!("enum {}", name))
            } else {
                (SymbolKind::Struct, format!("struct {}", name))
            };
            symbols.push(Symbol {
                name,
                kind,
                visibility,
                signature,
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 3. Traits (`trait`, `unsafe trait`, `auto trait`)
        if let Some(cap) = RUST_TRAIT_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let is_raw = cap.get(2).is_some();
            let name = cap
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            let mut cursor = skip_ascii_ws(&attr_masked, abs_name_end);
            if attr_masked.as_bytes().get(cursor) == Some(&b'<') {
                let Some(after_gen) = scan_balanced_angle(&attr_masked, cursor) else {
                    partial = true;
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                    continue;
                };
                cursor = skip_ascii_ws(&attr_masked, after_gen);
            }
            if full_match.end() <= clause.len()
                && clause_has_trailing_unparsed_rust_decl(clause, full_match.end())
            {
                partial = true;
            }
            let valid_follow =
                matches!(attr_masked.as_bytes().get(cursor), Some(b'{' | b':' | b'='))
                    || starts_with_keyword_at(&attr_masked, cursor, "where");
            let line_end = find_brace_span_end_line(&attr_masked, abs_start);
            if !valid_follow || line_end.is_none() {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            if let Some((delim_idx, _)) = find_rust_header_delimiter(&attr_masked, cursor) {
                covered_until_byte = covered_until_byte.max(delim_idx + 1);
            } else {
                covered_until_byte = covered_until_byte.max(abs_name_end);
            }
            let line_start = line_number_at(&attr_masked, abs_start);
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let visibility = parse_visibility(vis_str);
            symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::Trait,
                visibility,
                signature: format!("trait {}", name),
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 4. Type aliases and associated types
        if let Some(cap) = RUST_TYPE_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let is_raw = cap.get(2).is_some();
            let name = cap
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            let mut cursor = skip_ascii_ws(&attr_masked, abs_name_end);
            if attr_masked.as_bytes().get(cursor) == Some(&b'<') {
                let Some(after_gen) = scan_balanced_angle(&attr_masked, cursor) else {
                    partial = true;
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                    continue;
                };
                cursor = skip_ascii_ws(&attr_masked, after_gen);
            }
            let next_b = attr_masked.as_bytes().get(cursor).copied();
            let valid_follow = matches!(next_b, Some(b'=' | b':' | b';'))
                || starts_with_keyword_at(&attr_masked, cursor, "where");
            let semi_idx = valid_follow
                .then(|| find_balanced_rust_semicolon_end(&attr_masked, cursor))
                .flatten();
            let Some(semi_idx) = semi_idx else {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            };
            covered_until_byte = covered_until_byte.max(semi_idx + 1);
            let line_start = line_number_at(&attr_masked, abs_start);
            let line_end = Some(line_number_at(&attr_masked, semi_idx));
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let visibility = parse_visibility(vis_str);
            symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::TypeAlias,
                visibility,
                signature: format!("type {}", name),
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 5. Constants (`const NAME: Type = ...;` / `const _: () = ...;`)
        if let Some(cap) = RUST_CONST_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let is_raw = cap.get(2).is_some();
            let name = cap
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let mut cursor = skip_ascii_ws(&attr_masked, abs_name_end);
            if !is_raw
                && matches!(name.as_str(), "safe" | "default")
                && ["fn", "async", "unsafe", "extern"]
                    .iter()
                    .any(|kw| starts_with_keyword_at(&attr_masked, cursor, kw))
            {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            if attr_masked.as_bytes().get(cursor) == Some(&b'<') {
                let Some(after_gen) = scan_balanced_angle(&attr_masked, cursor) else {
                    partial = true;
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                    continue;
                };
                cursor = skip_ascii_ws(&attr_masked, after_gen);
            }
            let semi_idx = (attr_masked.as_bytes().get(cursor) == Some(&b':'))
                .then(|| find_balanced_rust_semicolon_end(&attr_masked, cursor + 1))
                .flatten();
            let Some(semi_idx) = semi_idx else {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            };
            covered_until_byte = covered_until_byte.max(semi_idx + 1);
            let line_start = line_number_at(&attr_masked, abs_start);
            let line_end = Some(line_number_at(&attr_masked, semi_idx));
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let visibility = parse_visibility(vis_str);
            symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::Const,
                visibility,
                signature: format!("const {}", name),
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 6. Statics (`static [mut] NAME: Type = ...;`)
        if let Some(cap) = RUST_STATIC_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let is_mut = cap.get(2).is_some();
            let is_raw = cap.get(3).is_some();
            let name = cap
                .get(4)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let cursor = skip_ascii_ws(&attr_masked, abs_name_end);
            if vis_str.is_empty()
                && !is_mut
                && !is_raw
                && name == "move"
                && attr_masked.as_bytes().get(cursor) == Some(&b'|')
            {
                continue;
            }
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            let semi_idx = (attr_masked.as_bytes().get(cursor) == Some(&b':'))
                .then(|| find_balanced_rust_semicolon_end(&attr_masked, cursor + 1))
                .flatten();
            let Some(semi_idx) = semi_idx else {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            };
            covered_until_byte = covered_until_byte.max(semi_idx + 1);
            let line_start = line_number_at(&attr_masked, abs_start);
            let line_end = Some(line_number_at(&attr_masked, semi_idx));
            let visibility = parse_visibility(vis_str);
            let signature = if is_mut {
                format!("static mut {}", name)
            } else {
                format!("static {}", name)
            };
            symbols.push(Symbol {
                name,
                kind: SymbolKind::Static,
                visibility,
                signature,
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 7. Modules (`mod name;` and `mod name { ... }`)
        if let Some(cap) = RUST_MOD_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let is_raw = cap.get(2).is_some();
            let name = cap
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            let cursor = skip_ascii_ws(&attr_masked, abs_name_end);
            let line_end = match attr_masked.as_bytes().get(cursor).copied() {
                Some(b';') => {
                    covered_until_byte = covered_until_byte.max(cursor + 1);
                    Some(line_number_at(&attr_masked, cursor))
                }
                Some(b'{') => {
                    covered_until_byte = covered_until_byte.max(cursor + 1);
                    let end_ln = find_rust_fn_body_end_line(&attr_masked, abs_start);
                    if end_ln.is_none() {
                        partial = true;
                    }
                    end_ln
                }
                _ => {
                    partial = true;
                    covered_until_byte = covered_until_byte.max(abs_name_end);
                    continue;
                }
            };
            let line_start = line_number_at(&attr_masked, abs_start);
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let visibility = parse_visibility(vis_str);
            symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::Module,
                visibility,
                signature: format!("mod {}", name),
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 8. `macro_rules!` definitions
        if let Some(cap) = RUST_MACRO_REGEX.captures(slice_from_clause) {
            let full_match = cap.get(0).expect("group 0");
            let abs_start = clause_abs_offset + full_match.start();
            let abs_name_end = clause_abs_offset + full_match.end();
            let is_raw = cap.get(2).is_some();
            let name = cap
                .get(3)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            if !is_raw && is_rust_strict_keyword(&name) {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            }
            let Some(end_byte) = find_brace_span_end_byte_inner(&attr_masked, abs_start, true)
            else {
                partial = true;
                covered_until_byte = covered_until_byte.max(abs_name_end);
                continue;
            };
            covered_until_byte = covered_until_byte.max(end_byte + 1);
            let line_start = line_number_at(&attr_masked, abs_start);
            let line_end = Some(line_number_at(&attr_masked, end_byte));
            let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            let visibility = parse_visibility(vis_str);
            symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::Macro,
                visibility,
                signature: format!("macro_rules! {}", name),
                documentation: None,
                line_start,
                line_end,
                children: Vec::new(),
                attributes: Vec::new(),
            });
            continue;
        }

        // 9. `impl` blocks
        if !is_existential_impl && line_starts_rust_impl_header(clause) {
            let impl_kw_rel = clause.find("impl").map(|p| p + 4).unwrap_or(0);
            if clause_has_trailing_unparsed_rust_decl(clause, impl_kw_rel) {
                partial = true;
            }
            let delim = find_rust_header_delimiter(&attr_masked, clause_abs_offset);
            let open_brace_idx = match delim {
                Some((idx, b'{')) => Some(idx),
                _ => None,
            };
            match (
                open_brace_idx,
                open_brace_idx
                    .and_then(|_| parse_rust_impl_targets(&attr_masked, clause_abs_offset)),
            ) {
                (Some(brace_idx), Some((trait_opt, target_name))) => {
                    covered_until_byte = covered_until_byte.max(brace_idx + 1);
                    let line_end = find_rust_fn_body_end_line(&attr_masked, clause_abs_offset);
                    if line_end.is_none() {
                        partial = true;
                    }
                    let signature = match trait_opt {
                        Some(trait_name) => format!("impl {} for {}", trait_name, target_name),
                        None => format!("impl {}", target_name),
                    };
                    symbols.push(Symbol {
                        name: target_name,
                        kind: SymbolKind::Impl,
                        visibility: Visibility::Private,
                        signature,
                        documentation: None,
                        line_start: line_no,
                        line_end,
                        children: Vec::new(),
                        attributes: Vec::new(),
                    });
                }
                _ => {
                    partial = true;
                }
            }
            continue;
        }

        let fallback_scan = if is_existential_impl && clause.trim_start().starts_with("impl") {
            leading_ws + 4
        } else {
            0
        };
        if (!is_existential_impl && line_has_unparsed_rust_item(clause))
            || clause_has_trailing_unparsed_rust_decl(clause, fallback_scan)
        {
            partial = true;
        }
    }

    // Sort symbols by name for consistent output
    symbols.sort_by(|a, b| a.name.cmp(&b.name));

    ParsedFile {
        language: Language::Rust,
        imports,
        symbols,
        module_doc,
        partial,
    }
}

fn line_number_at(content: &str, byte_offset: usize) -> usize {
    1 + content[..byte_offset.min(content.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
}

fn blank_non_newlines(out: &mut [u8], range: std::ops::Range<usize>) {
    for b in &mut out[range] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

/// Replace comments, string literals, raw strings, char literals, and template
/// literals with ASCII spaces while preserving every `'\n'` and exact 1:1 byte
/// offsets with `content`.
///
/// Because non-ASCII code points outside strings/comments are copied verbatim
/// and every byte inside a masked region becomes `' '` or `'\n'`, the returned
/// string has the exact same byte length, line breaks, and code token byte
/// offsets as `content`.
pub(crate) fn mask_code_preserving_layout(content: &str, language: Language) -> String {
    match language {
        Language::Python => mask_python_preserving_layout(content),
        Language::Rust => mask_rust_preserving_layout(content),
        _ => mask_c_like_or_ts_preserving_layout(content),
    }
}

fn mask_python_preserving_layout(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'#' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }
        if (b == b'"' || b == b'\'')
            && i + 2 < bytes.len()
            && bytes[i + 1] == b
            && bytes[i + 2] == b
        {
            let quote = b;
            let start = i;
            i += 3;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if i + 2 < bytes.len()
                    && bytes[i] == quote
                    && bytes[i + 1] == quote
                    && bytes[i + 2] == quote
                {
                    i += 3;
                    break;
                }
                i += 1;
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'\n' {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }
        i += 1;
    }

    String::from_utf8(out).expect("ASCII masking preserves valid UTF-8")
}

fn mask_rust_preserving_layout(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];

        // Line comment `//...`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }

        // Nested block comment `/* ... */`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }

        // Raw string literals: `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`
        let at_ident_start =
            i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if at_ident_start {
            let raw_prefix_end = if b == b'r' {
                Some(i + 1)
            } else if (b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'r' {
                Some(i + 2)
            } else {
                None
            };

            if let Some(prefix_end) = raw_prefix_end {
                let mut hashes = 0usize;
                while prefix_end + hashes < bytes.len() && bytes[prefix_end + hashes] == b'#' {
                    hashes += 1;
                }
                if prefix_end + hashes < bytes.len() && bytes[prefix_end + hashes] == b'"' {
                    let start = i;
                    i = prefix_end + hashes + 1;
                    while i < bytes.len() {
                        if bytes[i] == b'"'
                            && i + 1 + hashes <= bytes.len()
                            && bytes[i + 1..i + 1 + hashes].iter().all(|&ch| ch == b'#')
                        {
                            i += 1 + hashes;
                            break;
                        }
                        i += 1;
                    }
                    blank_non_newlines(&mut out, start..i);
                    continue;
                }
                // Raw identifier `r#ident`: skip `r#` + identifier so `#` is not misread.
                if b == b'r' && hashes == 1 {
                    i = prefix_end + 1;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    continue;
                }
            }

            // Byte char literal `b'x'` / `b'\''`
            if b == b'b' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                if let Some(end) = scan_rust_char_literal(content, i + 1) {
                    blank_non_newlines(&mut out, i..end);
                    i = end;
                    continue;
                }
            }

            // Byte / C string literal `b"..."` or `c"..."`
            if (b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                let start = i;
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                blank_non_newlines(&mut out, start..i);
                continue;
            }
        }

        // Standard double-quoted string `"..."`
        if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }

        // Rust char literal `'x'` / `'\''` vs lifetime `'a` / `'static`
        if b == b'\'' {
            if let Some(end) = scan_rust_char_literal(content, i) {
                blank_non_newlines(&mut out, i..end);
                i = end;
                continue;
            }
            // Lifetime or loop label: advance past `'` and identifier chars.
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }

        // Advance whole ASCII identifier at once so embedded `r`/`b`/`c` never trigger prefixes.
        if b.is_ascii_alphanumeric() || b == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }

        if let Some(ch) = content[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }

    String::from_utf8(out).expect("ASCII masking preserves valid UTF-8")
}

/// If `content[quote_idx..]` (where `content.as_bytes()[quote_idx] == b'\''`) is
/// a Rust character literal (`'x'`, `'\''`, `'\x7f'`, `'\u{1F980}'`), return the
/// byte index immediately after its closing `'` — otherwise `None` (e.g. a Rust
/// lifetime `'a` or `'static`).
fn scan_rust_char_literal(content: &str, quote_idx: usize) -> Option<usize> {
    let bytes = content.as_bytes();
    if quote_idx + 1 >= bytes.len() {
        return None;
    }
    let next = bytes[quote_idx + 1];
    if next == b'\n' || next == b'\r' || next == b'\'' {
        return None;
    }
    if next == b'\\' {
        // Escaped char literal: scan past escape on the same line to closing `'`.
        let mut j = quote_idx + 2;
        if j >= bytes.len() || bytes[j] == b'\n' {
            return None;
        }
        let escaped = content[j..].chars().next()?;
        j += escaped.len_utf8();
        let max_end = (quote_idx + 16).min(bytes.len());
        while j < max_end && bytes[j] != b'\n' {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            j += 1;
        }
        return None;
    }

    // Single unescaped Unicode scalar followed immediately by `'`.
    let ch = content[quote_idx + 1..].chars().next()?;
    let after = quote_idx + 1 + ch.len_utf8();
    if after < bytes.len() && bytes[after] == b'\'' {
        Some(after + 1)
    } else {
        None
    }
}

fn mask_c_like_or_ts_preserving_layout(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0usize;
    // Stack of brace depths for nested `${ ... }` expressions inside `` `...` `` template literals.
    let mut template_expr_depths: Vec<usize> = Vec::new();
    let mut in_template_text = false;

    while i < bytes.len() {
        if in_template_text {
            let b = bytes[i];
            if b == b'\\' {
                let end = (i + 2).min(bytes.len());
                blank_non_newlines(&mut out, i..end);
                i = end;
                continue;
            }
            if b == b'`' {
                out[i] = b' ';
                i += 1;
                in_template_text = false;
                continue;
            }
            if b == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
                in_template_text = false;
                template_expr_depths.push(1);
                continue;
            }
            if b != b'\n' {
                out[i] = b' ';
            }
            i += 1;
            continue;
        }

        let b = bytes[i];

        // Line comment `//...`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }

        // Block comment `/* ... */`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i < bytes.len() {
                if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                i += 1;
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }

        // Single- or double-quoted string
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            blank_non_newlines(&mut out, start..i);
            continue;
        }

        // Template literal `` `...` ``
        if b == b'`' {
            out[i] = b' ';
            i += 1;
            in_template_text = true;
            continue;
        }

        // Track `${ ... }` expression braces inside template literals so
        // braces inside `${...}` do not leak out to surrounding code spans.
        if let Some(depth) = template_expr_depths.last_mut() {
            if b == b'{' {
                *depth += 1;
                out[i] = b' ';
                i += 1;
                continue;
            }
            if b == b'}' {
                *depth -= 1;
                out[i] = b' ';
                i += 1;
                if *depth == 0 {
                    template_expr_depths.pop();
                    in_template_text = true;
                }
                continue;
            }
            if b != b'\n' {
                out[i] = b' ';
            }
            i += 1;
            continue;
        }

        if let Some(ch) = content[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }

    String::from_utf8(out).expect("ASCII masking preserves valid UTF-8")
}

/// Find the 1-based ending line of a brace-delimited or `;`-terminated item
/// starting at `match_start` in an already comment/string-masked buffer.
fn find_brace_span_end_line(masked_content: &str, match_start: usize) -> Option<usize> {
    find_brace_span_end_byte_inner(masked_content, match_start, true)
        .map(|end_byte| line_number_at(masked_content, end_byte))
}

/// Find the 1-based ending line of a Rust function's `{ ... }` body.
/// Returns `None` for bodiless declarations (`fn foo();`) or unclosed braces.
fn find_rust_fn_body_end_line(masked_content: &str, match_start: usize) -> Option<usize> {
    find_brace_span_end_byte_inner(masked_content, match_start, false)
        .map(|end_byte| line_number_at(masked_content, end_byte))
}

fn find_brace_span_end_byte_inner(
    masked_content: &str,
    match_start: usize,
    allow_semicolon_without_body: bool,
) -> Option<usize> {
    let bytes = masked_content.as_bytes();
    let mut i = match_start.min(bytes.len());
    let mut brace_depth = 0usize;
    let mut paren_or_bracket_depth = 0usize;
    let mut saw_open = false;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' if !saw_open => {
                paren_or_bracket_depth += 1;
            }
            b')' | b']' if !saw_open => {
                paren_or_bracket_depth = paren_or_bracket_depth.saturating_sub(1);
            }
            b';' if !saw_open && paren_or_bracket_depth == 0 => {
                return allow_semicolon_without_body.then_some(i);
            }
            b'{' if saw_open || paren_or_bracket_depth == 0 => {
                saw_open = true;
                brace_depth += 1;
            }
            b'}' if saw_open => {
                brace_depth = brace_depth.saturating_sub(1);
                if brace_depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_python_block_end_line_from(
    content: &str,
    start_line: usize,
    header_end_line: usize,
) -> Option<usize> {
    let lines: Vec<&str> = content.lines().collect();
    let start_idx = start_line.checked_sub(1)?;
    let header_end_idx = header_end_line.max(start_line).checked_sub(1)?;
    let header = *lines.get(start_idx)?;
    let base_indent = header.len() - header.trim_start().len();
    let mut last_line = header_end_line.max(start_line);
    for (idx, line) in lines.iter().enumerate().skip(header_end_idx + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent <= base_indent {
            break;
        }
        last_line = idx + 1;
    }
    Some(last_line)
}

/// Parse visibility string
fn parse_visibility(s: &str) -> Visibility {
    if s.contains("pub(crate)") {
        Visibility::PublicCrate
    } else if s.contains("pub(super)") {
        Visibility::PublicSuper
    } else if s.starts_with("pub(") {
        Visibility::Restricted(s.to_string())
    } else if s.starts_with("pub") {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

fn scan_python_return_type(
    masked: &str,
    after_parens: usize,
) -> std::result::Result<(Option<String>, usize), ()> {
    let mut cursor = skip_ascii_ws(masked, after_parens);
    let bytes = masked.as_bytes();
    if bytes.get(cursor) == Some(&b':') {
        return Ok((None, cursor));
    }
    if !masked[cursor..].starts_with("->") {
        return Err(());
    }
    cursor += 2;
    let ret_start = skip_ascii_ws(masked, cursor);
    let mut i = ret_start;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
            if b == b':' {
                let trimmed = masked[ret_start..i].trim();
                return Ok(((!trimmed.is_empty()).then(|| trimmed.to_string()), i));
            }
            if b == b'\n' {
                return Err(());
            }
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    return Err(());
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                if bracket_depth == 0 {
                    return Err(());
                }
                bracket_depth -= 1;
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return Err(());
                }
                brace_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    Err(())
}

fn is_py_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_py_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn starts_with_py_keyword_at(s: &str, idx: usize, kw: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.get(idx..idx + kw.len()) != Some(kw.as_bytes()) {
        return false;
    }
    let prev_ok = idx == 0 || !is_py_ident_continue(bytes[idx - 1]);
    let next_ok = idx + kw.len() == bytes.len() || !is_py_ident_continue(bytes[idx + kw.len()]);
    prev_ok && next_ok
}

fn take_py_ident(s: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if !bytes.get(start).copied().is_some_and(is_py_ident_start) {
        return None;
    }
    let mut end = start + 1;
    while bytes.get(end).copied().is_some_and(is_py_ident_continue) {
        end += 1;
    }
    Some((&s[start..end], end))
}

fn scan_balanced_brackets(masked: &str, open_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    if bytes.get(open_idx) != Some(&b'[') {
        return None;
    }
    let mut i = open_idx + 1;
    let mut bracket_depth = 1usize;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'[' => bracket_depth += 1,
            b']' => {
                bracket_depth -= 1;
                if bracket_depth == 0 {
                    return Some(i + 1);
                }
            }
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    return None;
                }
                paren_depth -= 1;
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Scan a Python `@decorator` expression starting at `@` (`at_idx`), balancing
/// dotted attributes, subscript expressions (`[...]`), and call arguments (`(...)`).
fn scan_py_decorator(masked: &str, at_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    if bytes.get(at_idx) != Some(&b'@') {
        return None;
    }
    let mut idx = skip_horizontal_ws(masked, at_idx + 1);
    if bytes.get(idx) == Some(&b'(') {
        idx = scan_balanced_parens(masked, idx)?;
    } else if bytes.get(idx) == Some(&b'[') {
        idx = scan_balanced_brackets(masked, idx)?;
    } else {
        let (_, after_ident) = take_py_ident(masked, idx)?;
        idx = after_ident;
    }
    loop {
        let ws_idx = skip_horizontal_ws(masked, idx);
        match bytes.get(ws_idx).copied() {
            Some(b'.') => {
                let prop_start = skip_horizontal_ws(masked, ws_idx + 1);
                let (_, prop_end) = take_py_ident(masked, prop_start)?;
                idx = prop_end;
            }
            Some(b'(') => {
                idx = scan_balanced_parens(masked, ws_idx)?;
            }
            Some(b'[') => {
                idx = scan_balanced_brackets(masked, ws_idx)?;
            }
            _ => break,
        }
    }
    Some(idx)
}

fn line_after_offset(s: &str, offset: usize) -> usize {
    let clamped = offset.min(s.len());
    s[clamped..]
        .find('\n')
        .map(|off| clamped + off + 1)
        .unwrap_or(s.len())
}

fn update_py_open_depth_and_continuation(masked_line: &str, open_depth: &mut usize) -> bool {
    for &b in masked_line.as_bytes() {
        match b {
            b'(' | b'[' | b'{' => *open_depth = open_depth.saturating_add(1),
            b')' | b']' | b'}' => *open_depth = open_depth.saturating_sub(1),
            _ => {}
        }
    }
    masked_line.trim_end().ends_with('\\')
}

fn line_end_at(s: &str, offset: usize) -> usize {
    let clamped = offset.min(s.len());
    s[clamped..]
        .find('\n')
        .map(|off| clamped + off)
        .unwrap_or(s.len())
}

fn find_next_py_top_level_semicolon(masked: &str, from: usize, limit: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let end = limit.min(bytes.len());
    let mut i = from.min(end);
    let mut open_depth = 0usize;
    while i < end {
        match bytes[i] {
            b'(' | b'[' | b'{' => open_depth += 1,
            b')' | b']' | b'}' => open_depth = open_depth.saturating_sub(1),
            b';' if open_depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn slice_has_py_decl_keyword(masked_slice: &str) -> bool {
    for kw in ["def", "class"] {
        for (idx, _) in masked_slice.match_indices(kw) {
            if starts_with_py_keyword_at(masked_slice, idx, kw) {
                return true;
            }
        }
    }
    false
}

/// Parse Python code
fn parse_python(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut partial = false;
    let mut matched_lines = std::collections::HashSet::new();
    let masked = mask_code_preserving_layout(content, Language::Python);

    // Extract imports from non-comment / non-docstring lines
    for masked_line in masked.lines() {
        if let Some(cap) = PY_IMPORT_REGEX.captures(masked_line) {
            let path = cap
                .get(1)
                .or_else(|| cap.get(3))
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default();

            if !path.is_empty() {
                imports.push(Import {
                    path,
                    alias: None,
                    is_glob: false,
                });
            }
        }
    }

    let bytes = masked.as_bytes();
    let mut line_start_byte = 0usize;
    let mut pending_decorator = false;
    let mut stmt_open_depth = 0usize;
    let mut prev_backslash_cont = false;

    while line_start_byte < bytes.len() {
        let line_end_byte = line_end_at(&masked, line_start_byte);
        let next_line_byte = if line_end_byte < bytes.len() {
            line_end_byte + 1
        } else {
            bytes.len()
        };

        let raw_line = safe_slice_range(content, &masked, line_start_byte, line_end_byte);
        let raw_trimmed = raw_line.trim();
        if raw_trimmed.is_empty() || raw_trimmed.starts_with('#') {
            prev_backslash_cont = false;
            line_start_byte = next_line_byte;
            continue;
        }

        let mut clause_start = line_start_byte;
        if stmt_open_depth > 0 || prev_backslash_cont {
            let masked_line = &masked[line_start_byte..line_end_byte];
            let mut resumed_after_semi = None;
            if !prev_backslash_cont {
                for (rel_idx, &b) in masked_line.as_bytes().iter().enumerate() {
                    match b {
                        b'(' | b'[' | b'{' => stmt_open_depth = stmt_open_depth.saturating_add(1),
                        b')' | b']' | b'}' => stmt_open_depth = stmt_open_depth.saturating_sub(1),
                        b';' if stmt_open_depth == 0 => {
                            resumed_after_semi = Some(line_start_byte + rel_idx + 1);
                            break;
                        }
                        _ => {}
                    }
                }
                if resumed_after_semi.is_none() {
                    prev_backslash_cont = masked_line.trim_end().ends_with('\\');
                    line_start_byte = next_line_byte;
                    continue;
                }
            } else {
                prev_backslash_cont =
                    update_py_open_depth_and_continuation(masked_line, &mut stmt_open_depth);
                line_start_byte = next_line_byte;
                continue;
            }
            clause_start = resumed_after_semi.unwrap();
        }

        loop {
            let cur_line_end = line_end_at(&masked, clause_start);
            let decl_line = line_number_at(&masked, clause_start);
            let mut cursor = skip_horizontal_ws(&masked, clause_start);
            if cursor >= cur_line_end {
                line_start_byte = line_after_offset(&masked, cur_line_end);
                break;
            }

            let mut saw_same_line_decorator = false;
            let mut malformed_decorator = false;

            while bytes.get(cursor) == Some(&b'@') {
                saw_same_line_decorator = true;
                if let Some(after_dec) = scan_py_decorator(&masked, cursor) {
                    cursor = skip_horizontal_ws(&masked, after_dec);
                    if bytes.get(cursor) == Some(&b'\\') {
                        let after_slash = skip_horizontal_ws(&masked, cursor + 1);
                        if bytes.get(after_slash) == Some(&13u8)
                            && bytes.get(after_slash + 1) == Some(&b'\n')
                        {
                            cursor = skip_horizontal_ws(&masked, after_slash + 2);
                        } else if bytes.get(after_slash) == Some(&b'\n') {
                            cursor = skip_horizontal_ws(&masked, after_slash + 1);
                        }
                    }
                } else {
                    malformed_decorator = true;
                    break;
                }
            }

            let cursor_line_end = line_end_at(&masked, cursor);
            if malformed_decorator {
                partial = true;
                pending_decorator = false;
                matched_lines.insert(decl_line);
                if let Some(semi) =
                    find_next_py_top_level_semicolon(&masked, cursor, cursor_line_end)
                {
                    clause_start = semi + 1;
                    continue;
                }
                line_start_byte = line_after_offset(&masked, cursor);
                break;
            } else if saw_same_line_decorator
                && bytes.get(cursor).is_none_or(|&b| b == b'\n' || b == 13u8)
            {
                pending_decorator = true;
                let end_line = line_number_at(&masked, cursor.min(masked.len()));
                for ln in decl_line..=end_line {
                    matched_lines.insert(ln);
                }
                line_start_byte = line_after_offset(&masked, cursor);
                break;
            } else if starts_with_py_keyword_at(&masked, cursor, "class") {
                pending_decorator = false;
                let after_class = skip_horizontal_ws(&masked, cursor + 5);
                let mut extracted = false;
                let mut stop_offset = cursor + 5;

                if let Some((name, mut hdr_cursor)) = take_py_ident(&masked, after_class) {
                    let name = name.to_string();
                    hdr_cursor = skip_horizontal_ws(&masked, hdr_cursor);
                    let mut type_params_ok = true;
                    if bytes.get(hdr_cursor) == Some(&b'[') {
                        if let Some(after_brackets) = scan_balanced_brackets(&masked, hdr_cursor) {
                            hdr_cursor = skip_horizontal_ws(&masked, after_brackets);
                        } else {
                            type_params_ok = false;
                        }
                    }
                    if type_params_ok {
                        let parsed_parents = match bytes.get(hdr_cursor) {
                            Some(b':') => Some((None, hdr_cursor)),
                            Some(b'(') => {
                                if let Some(after_parens) =
                                    scan_balanced_parens(&masked, hdr_cursor)
                                {
                                    let colon_idx = skip_ascii_ws(&masked, after_parens);
                                    if bytes.get(colon_idx) == Some(&b':') {
                                        Some((
                                            Some(
                                                safe_slice_range(
                                                    content,
                                                    &masked,
                                                    hdr_cursor + 1,
                                                    after_parens - 1,
                                                )
                                                .to_string(),
                                            ),
                                            colon_idx,
                                        ))
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        };

                        if let Some((parents, colon_idx)) = parsed_parents {
                            extracted = true;
                            stop_offset = colon_idx;
                            let colon_line = line_number_at(&masked, colon_idx);
                            for ln in decl_line..=colon_line {
                                matched_lines.insert(ln);
                            }
                            let line_end =
                                find_python_block_end_line_from(&masked, decl_line, colon_line);
                            let signature = if let Some(parents) = parents {
                                format!("class {}({})", name, parents)
                            } else {
                                format!("class {}:", name)
                            };
                            symbols.push(Symbol {
                                name,
                                kind: SymbolKind::Class,
                                visibility: Visibility::Public,
                                signature,
                                documentation: None,
                                line_start: decl_line,
                                line_end,
                                children: Vec::new(),
                                attributes: Vec::new(),
                            });
                        }
                    }
                }

                if !extracted {
                    partial = true;
                    matched_lines.insert(decl_line);
                }
                let stop_line_end = line_end_at(&masked, stop_offset);
                let body_start = (stop_offset + usize::from(extracted)).min(stop_line_end);
                if let Some(semi) =
                    find_next_py_top_level_semicolon(&masked, body_start, stop_line_end)
                {
                    if slice_has_py_decl_keyword(&masked[body_start..semi]) {
                        partial = true;
                    }
                    clause_start = semi + 1;
                    continue;
                }
                if slice_has_py_decl_keyword(&masked[body_start..stop_line_end]) {
                    partial = true;
                }
                line_start_byte = line_after_offset(&masked, stop_offset);
                break;
            } else {
                let def_kw_opt = if starts_with_py_keyword_at(&masked, cursor, "def") {
                    Some(cursor)
                } else if starts_with_py_keyword_at(&masked, cursor, "async") {
                    let after_async = skip_horizontal_ws(&masked, cursor + 5);
                    starts_with_py_keyword_at(&masked, after_async, "def").then_some(after_async)
                } else {
                    None
                };

                if let Some(def_kw_idx) = def_kw_opt {
                    pending_decorator = false;
                    let after_def = skip_horizontal_ws(&masked, def_kw_idx + 3);
                    let mut extracted = false;
                    let mut stop_offset = def_kw_idx + 3;

                    if let Some((name, mut hdr_cursor)) = take_py_ident(&masked, after_def) {
                        let name = name.to_string();
                        hdr_cursor = skip_ascii_ws(&masked, hdr_cursor);
                        let mut type_params_ok = true;
                        if bytes.get(hdr_cursor) == Some(&b'[') {
                            if let Some(after_brackets) =
                                scan_balanced_brackets(&masked, hdr_cursor)
                            {
                                hdr_cursor = skip_ascii_ws(&masked, after_brackets);
                            } else {
                                type_params_ok = false;
                            }
                        }
                        if type_params_ok && bytes.get(hdr_cursor) == Some(&b'(') {
                            if let Some(after_parens) = scan_balanced_parens(&masked, hdr_cursor) {
                                if let Ok((ret, colon_idx)) =
                                    scan_python_return_type(&masked, after_parens)
                                {
                                    extracted = true;
                                    stop_offset = colon_idx;
                                    let colon_line = line_number_at(&masked, colon_idx);
                                    for ln in decl_line..=colon_line {
                                        matched_lines.insert(ln);
                                    }
                                    let params = safe_slice_range(
                                        content,
                                        &masked,
                                        hdr_cursor + 1,
                                        after_parens - 1,
                                    );
                                    let line_end = find_python_block_end_line_from(
                                        &masked, decl_line, colon_line,
                                    );
                                    let signature = if let Some(ret) = ret {
                                        format!("def {}({}) -> {}:", name, params, ret)
                                    } else {
                                        format!("def {}({}):", name, params)
                                    };
                                    symbols.push(Symbol {
                                        name,
                                        kind: SymbolKind::Function,
                                        visibility: Visibility::Public,
                                        signature,
                                        documentation: None,
                                        line_start: decl_line,
                                        line_end,
                                        children: Vec::new(),
                                        attributes: Vec::new(),
                                    });
                                }
                            }
                        }
                    }

                    if !extracted {
                        partial = true;
                        matched_lines.insert(decl_line);
                    }
                    let stop_line_end = line_end_at(&masked, stop_offset);
                    let body_start = (stop_offset + usize::from(extracted)).min(stop_line_end);
                    if let Some(semi) =
                        find_next_py_top_level_semicolon(&masked, body_start, stop_line_end)
                    {
                        if slice_has_py_decl_keyword(&masked[body_start..semi]) {
                            partial = true;
                        }
                        clause_start = semi + 1;
                        continue;
                    }
                    if slice_has_py_decl_keyword(&masked[body_start..stop_line_end]) {
                        partial = true;
                    }
                    line_start_byte = line_after_offset(&masked, stop_offset);
                    break;
                } else {
                    if saw_same_line_decorator || pending_decorator {
                        partial = true;
                        pending_decorator = false;
                        matched_lines.insert(decl_line);
                    }
                    if let Some(semi) =
                        find_next_py_top_level_semicolon(&masked, cursor, cursor_line_end)
                    {
                        if slice_has_py_decl_keyword(&masked[cursor..semi]) {
                            partial = true;
                        }
                        clause_start = semi + 1;
                        continue;
                    }
                    if slice_has_py_decl_keyword(&masked[cursor..cursor_line_end]) {
                        partial = true;
                    }
                    prev_backslash_cont = update_py_open_depth_and_continuation(
                        &masked[cursor..cursor_line_end],
                        &mut stmt_open_depth,
                    );
                    line_start_byte = line_after_offset(&masked, cursor_line_end);
                    break;
                }
            }
        }
    }

    if pending_decorator {
        partial = true;
    }

    for (idx, masked_line) in masked.lines().enumerate() {
        let line_no = idx + 1;
        if matched_lines.contains(&line_no) {
            continue;
        }
        let trimmed = masked_line.trim();
        let rest = trimmed
            .strip_prefix("async ")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        if rest == "def"
            || rest.starts_with("def ")
            || rest == "class"
            || rest.starts_with("class ")
        {
            partial = true;
        }
    }

    ParsedFile {
        language: Language::Python,
        imports,
        symbols,
        module_doc: None,
        partial,
    }
}

fn scan_ts_return_type(masked: &str, after_parens: usize, is_arrow_fn: bool) -> Option<String> {
    let cursor = skip_horizontal_ws(masked, after_parens);
    if masked.as_bytes().get(cursor) != Some(&b':') {
        return None;
    }
    let ret_start = skip_horizontal_ws(masked, cursor + 1);
    let bytes = masked.as_bytes();
    let mut i = ret_start;
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 {
            if b == b'{' || b == b';' || b == b'\n' {
                break;
            }
            if is_arrow_fn && b == b'=' && bytes.get(i + 1) == Some(&b'>') {
                break;
            }
        }
        if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            continue;
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'<' if paren_depth == 0 && bracket_depth == 0 => angle_depth += 1,
            b'>' if paren_depth == 0 && bracket_depth == 0 && angle_depth > 0 => {
                angle_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }

    let trimmed = masked[ret_start..i].trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn scan_ts_arrow_return_type(masked: &str, after_parens: usize) -> Option<Option<String>> {
    let cursor = skip_horizontal_ws(masked, after_parens);
    if masked.as_bytes().get(cursor) == Some(&b':') {
        let ret_start = skip_horizontal_ws(masked, cursor + 1);
        let bytes = masked.as_bytes();
        let mut i = ret_start;
        let mut angle_depth = 0usize;
        let mut paren_depth = 0usize;
        let mut bracket_depth = 0usize;
        let mut brace_depth = 0usize;

        while i < bytes.len() {
            let b = bytes[i];
            if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
                if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
                    let trimmed = masked[ret_start..i].trim();
                    return (!trimmed.is_empty()).then(|| Some(trimmed.to_string()));
                }
                if b == b';' || b == b'\n' {
                    return None;
                }
            }
            if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
                i += 2;
                continue;
            }
            match b {
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b'[' => bracket_depth += 1,
                b']' => bracket_depth = bracket_depth.saturating_sub(1),
                b'{' => brace_depth += 1,
                b'}' => brace_depth = brace_depth.saturating_sub(1),
                b'<' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                    angle_depth += 1;
                }
                b'>' if paren_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && angle_depth > 0 =>
                {
                    angle_depth -= 1;
                }
                _ => {}
            }
            i += 1;
        }
        None
    } else {
        let arrow = skip_ascii_ws(masked, after_parens);
        masked[arrow..].starts_with("=>").then_some(None)
    }
}

/// Parse TypeScript/JavaScript code
fn parse_typescript(content: &str, language: Language) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut partial = false;
    let mut matched_lines = std::collections::HashSet::new();
    let masked = mask_code_preserving_layout(content, language);

    // Extract functions with balanced `<>` and `()` scanning
    for cap in TS_FN_HEADER_REGEX.captures_iter(&masked) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let start_byte = full_match.start();
        let line_start = line_number_at(&masked, start_byte);
        let kw = cap.get(1).map(|m| m.as_str()).unwrap_or("function");
        let name = cap
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();

        let (params, ret) = if kw == "function" {
            matched_lines.insert(line_start);
            let mut cursor = skip_ascii_ws(&masked, full_match.end());
            if masked.as_bytes().get(cursor) == Some(&b'*') {
                cursor = skip_ascii_ws(&masked, cursor + 1);
            }
            if masked.as_bytes().get(cursor) == Some(&b'<') {
                let Some(after_gen) = scan_balanced_angle(&masked, cursor) else {
                    partial = true;
                    continue;
                };
                cursor = skip_ascii_ws(&masked, after_gen);
            }
            if masked.as_bytes().get(cursor) != Some(&b'(') {
                partial = true;
                continue;
            }
            let Some(after_parens) = scan_balanced_parens(&masked, cursor) else {
                partial = true;
                continue;
            };
            let params = safe_slice_range(content, &masked, cursor + 1, after_parens - 1);
            let ret = scan_ts_return_type(&masked, after_parens, false);
            (params, ret)
        } else {
            // `const enum ...` is handled by `scan_ts_enums_namespaces_and_bindings`.
            if name == "enum" {
                continue;
            }
            // `const name = ...`: only treat as arrow function when `=` leads to `<...>(...) =>` or `(...) =>`.
            let mut cursor = skip_ascii_ws(&masked, full_match.end());
            if masked.as_bytes().get(cursor) != Some(&b'=') {
                continue;
            }
            cursor = skip_ascii_ws(&masked, cursor + 1);
            if starts_with_keyword_at(&masked, cursor, "async") {
                cursor = skip_ascii_ws(&masked, cursor + 5);
            }
            if masked.as_bytes().get(cursor) == Some(&b'<') {
                let Some(after_gen) = scan_balanced_angle(&masked, cursor) else {
                    continue;
                };
                cursor = skip_ascii_ws(&masked, after_gen);
            }
            if masked.as_bytes().get(cursor) != Some(&b'(') {
                continue;
            }
            let Some(after_parens) = scan_balanced_parens(&masked, cursor) else {
                partial = true;
                matched_lines.insert(line_start);
                continue;
            };
            let Some(ret) = scan_ts_arrow_return_type(&masked, after_parens) else {
                continue;
            };
            matched_lines.insert(line_start);
            let params = safe_slice_range(content, &masked, cursor + 1, after_parens - 1);
            (params, ret)
        };

        let line_end = find_brace_span_end_line(&masked, start_byte);
        let signature = if let Some(ret) = ret {
            format!("function {}({}): {}", name, params, ret)
        } else {
            format!("function {}({})", name, params)
        };

        symbols.push(Symbol {
            name,
            kind: SymbolKind::Function,
            visibility: Visibility::Public,
            signature,
            documentation: None,
            line_start,
            line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    // Extract interfaces and types
    for cap in TS_TYPE_REGEX.captures_iter(&masked) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let start_byte = full_match.start();
        let line_start = line_number_at(&masked, start_byte);
        matched_lines.insert(line_start);

        let after_name = skip_ascii_ws(&masked, full_match.end());
        if masked.as_bytes().get(after_name) == Some(&b'<')
            && scan_balanced_angle(&masked, after_name).is_none()
        {
            partial = true;
        }

        let line_end = find_brace_span_end_line(&masked, start_byte);
        let kw = cap.get(1).map(|m| m.as_str()).unwrap_or("type");
        let name = cap
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let (kind, signature) = if kw == "interface" {
            (SymbolKind::Trait, format!("interface {}", name))
        } else {
            (SymbolKind::TypeAlias, format!("type {}", name))
        };

        symbols.push(Symbol {
            name,
            kind,
            visibility: Visibility::Public,
            signature,
            documentation: None,
            line_start,
            line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    // Extract classes (`class`, `export class`, `export default class`,
    // `abstract class`, `export abstract class`, `declare class`, plus leading
    // and post-`export` `@decorator` / `@decorator(...)` prefixes).
    scan_ts_classes(&masked, &mut symbols, &mut matched_lines, &mut partial);

    // Extract `enum` (`const enum`, `export enum`, `declare enum`),
    // `namespace` / ambient `declare module` / `declare global`, and
    // module-scope / exported value `const` / `let` / `var` declarations.
    let module_scope_lines = scan_ts_enums_namespaces_and_bindings(
        content,
        &masked,
        &mut symbols,
        &mut matched_lines,
        &mut partial,
    );

    for (idx, masked_line) in masked.lines().enumerate() {
        let line_no = idx + 1;
        if matched_lines.contains(&line_no) {
            continue;
        }
        let in_mod_scope = module_scope_lines.contains(&line_no);
        let mut rest = masked_line.trim();
        let mut saw_export = false;
        let mut saw_declare = false;
        let mut saw_export_default = false;
        loop {
            let mut progressed = false;
            for kw in ["export", "default", "declare", "abstract", "async"] {
                if starts_with_ts_keyword_at(rest, 0, kw) {
                    if kw == "export" {
                        saw_export = true;
                    } else if kw == "declare" {
                        saw_declare = true;
                    } else if kw == "default" && saw_export {
                        saw_export_default = true;
                    }
                    rest = rest[kw.len()..].trim_start();
                    progressed = true;
                    break;
                }
            }
            if !progressed && rest.starts_with('@') {
                if let Some(after_dec) = scan_ts_decorator(rest, 0) {
                    rest = rest[after_dec..].trim_start();
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        let is_const_enum = starts_with_ts_keyword_at(rest, 0, "const")
            && starts_with_ts_keyword_at(rest["const".len()..].trim_start(), 0, "enum");
        let is_unextracted_mod_binding = (in_mod_scope || saw_export || saw_declare)
            && (starts_with_ts_keyword_at(rest, 0, "namespace")
                || starts_with_ts_keyword_at(rest, 0, "const")
                || starts_with_ts_keyword_at(rest, 0, "let")
                || starts_with_ts_keyword_at(rest, 0, "var"));
        if starts_with_ts_keyword_at(rest, 0, "function")
            || starts_with_ts_keyword_at(rest, 0, "interface")
            || starts_with_ts_keyword_at(rest, 0, "class")
            || starts_with_ts_keyword_at(rest, 0, "enum")
            || starts_with_ts_keyword_at(rest, 0, "type")
            || is_const_enum
            || is_unextracted_mod_binding
            || (saw_export_default && !rest.is_empty())
            || (in_mod_scope
                && (rest.starts_with("module.exports") || rest.starts_with("exports.")))
        {
            partial = true;
        }
    }

    ParsedFile {
        language,
        imports: Vec::new(),
        symbols,
        module_doc: None,
        partial,
    }
}

fn is_ts_reserved_non_binding_ident(ident: &str) -> bool {
    matches!(
        ident,
        "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "new"
            | "null"
            | "return"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
    )
}

fn has_ts_code_token_in_range(content: &str, start: usize, end: usize) -> bool {
    let bytes = content.as_bytes();
    let limit = end.min(bytes.len());
    let mut i = start.min(limit);
    while i < limit {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < limit && bytes[i + 1] == b'/' {
            i += 2;
            while i < limit && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < limit && bytes[i + 1] == b'*' {
            i += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return false;
            }
            continue;
        }
        return b != b';' && b != b',';
    }
    false
}

fn scan_ts_type_annotation_end(masked: &str, after_colon: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut i = after_colon.min(bytes.len());
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if angle_depth == 0
            && paren_depth == 0
            && bracket_depth == 0
            && brace_depth == 0
            && ((b == b'=' && bytes.get(i + 1) != Some(&b'>'))
                || b == b';'
                || b == b','
                || b == b'\n')
        {
            return Some(i);
        }
        if b == b'=' && bytes.get(i + 1) == Some(&b'>') {
            i += 2;
            continue;
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    return None;
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                if bracket_depth == 0 {
                    return None;
                }
                bracket_depth -= 1;
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            b'<' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                angle_depth += 1;
            }
            b'>' if paren_depth == 0
                && bracket_depth == 0
                && brace_depth == 0
                && angle_depth > 0 =>
            {
                angle_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    (angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 && brace_depth == 0).then_some(i)
}

fn line_starts_new_ts_declaration(masked: &str, line_start: usize) -> bool {
    let cur = skip_horizontal_ws(masked, line_start);
    if masked.as_bytes().get(cur) == Some(&b'@') {
        return true;
    }
    [
        "export",
        "declare",
        "const",
        "let",
        "var",
        "function",
        "class",
        "interface",
        "type",
        "enum",
        "namespace",
        "import",
    ]
    .iter()
    .any(|kw| starts_with_ts_keyword_at(masked, cur, kw))
}

fn scan_ts_initializer_end(content: &str, masked: &str, after_eq: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut i = after_eq.min(bytes.len());
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
            if b == b';' || b == b',' {
                return has_ts_code_token_in_range(content, after_eq, i).then_some(i);
            }
            if b == b'\n' {
                if has_ts_code_token_in_range(content, after_eq, i) {
                    return Some(i);
                }
                if line_starts_new_ts_declaration(masked, i + 1) {
                    return None;
                }
            }
        }
        match b {
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    return None;
                }
                paren_depth -= 1;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                if bracket_depth == 0 {
                    return None;
                }
                bracket_depth -= 1;
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    (paren_depth == 0
        && bracket_depth == 0
        && brace_depth == 0
        && has_ts_code_token_in_range(content, after_eq, i))
    .then_some(i)
}

fn take_ts_dotted_ident(masked: &str, start: usize) -> Option<(String, usize)> {
    let (first, mut cursor) = take_ts_ident(masked, start)?;
    if is_ts_reserved_non_binding_ident(first) {
        return None;
    }
    let mut out = first.to_string();
    let bytes = masked.as_bytes();
    loop {
        let ws = skip_horizontal_ws(masked, cursor);
        if bytes.get(ws) != Some(&b'.') {
            break;
        }
        let seg_start = skip_horizontal_ws(masked, ws + 1);
        let (seg, seg_end) = take_ts_ident(masked, seg_start)?;
        out.push('.');
        out.push_str(seg);
        cursor = seg_end;
    }
    Some((out, cursor))
}

fn advance_ts_line_nesting(
    masked: &str,
    line_start: usize,
    line_end: usize,
    ns_brace_offsets: &std::collections::HashSet<usize>,
    brace_stack: &mut Vec<bool>,
    paren_depth: &mut usize,
    bracket_depth: &mut usize,
) {
    let bytes = masked.as_bytes();
    for (idx, &byte) in bytes
        .iter()
        .enumerate()
        .take(line_end.min(bytes.len()))
        .skip(line_start)
    {
        match byte {
            b'{' => brace_stack.push(ns_brace_offsets.contains(&idx)),
            b'}' => {
                let _ = brace_stack.pop();
            }
            b'(' => *paren_depth = paren_depth.saturating_add(1),
            b')' => *paren_depth = paren_depth.saturating_sub(1),
            b'[' => *bracket_depth = bracket_depth.saturating_add(1),
            b']' => *bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
    }
}

fn scan_ts_enums_namespaces_and_bindings(
    content: &str,
    masked: &str,
    symbols: &mut Vec<Symbol>,
    matched_lines: &mut std::collections::HashSet<usize>,
    partial: &mut bool,
) -> std::collections::HashSet<usize> {
    let bytes = masked.as_bytes();
    let mut module_scope_lines = std::collections::HashSet::new();
    let mut ns_brace_offsets = std::collections::HashSet::new();
    let mut brace_stack: Vec<bool> = Vec::new();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut line_start_byte = 0usize;
    let mut resume_after_byte = 0usize;

    while line_start_byte < bytes.len() {
        let line_end_byte = masked[line_start_byte..]
            .find('\n')
            .map(|off| line_start_byte + off)
            .unwrap_or(bytes.len());
        let line_no = line_number_at(masked, line_start_byte);
        let in_module_scope =
            paren_depth == 0 && bracket_depth == 0 && brace_stack.iter().all(|&is_ns| is_ns);
        if in_module_scope {
            module_scope_lines.insert(line_no);
        }

        if in_module_scope
            && line_start_byte >= resume_after_byte
            && !matched_lines.contains(&line_no)
        {
            let mut cursor = skip_horizontal_ws(masked, line_start_byte);
            let mut saw_declare = false;
            let mut is_const_enum = false;
            let mut malformed_decorator = false;

            loop {
                let mut progressed = false;
                for kw in ["export", "default", "declare"] {
                    if starts_with_ts_keyword_at(masked, cursor, kw) {
                        if kw == "declare" {
                            saw_declare = true;
                        }
                        cursor = skip_horizontal_ws(masked, cursor + kw.len());
                        progressed = true;
                        break;
                    }
                }
                if progressed {
                    continue;
                }
                if starts_with_ts_keyword_at(masked, cursor, "const") {
                    let after_const = skip_horizontal_ws(masked, cursor + 5);
                    if starts_with_ts_keyword_at(masked, after_const, "enum") {
                        is_const_enum = true;
                        cursor = after_const;
                        break;
                    }
                }
                if bytes.get(cursor) == Some(&b'@') {
                    if let Some(after_dec) = scan_ts_decorator(masked, cursor) {
                        cursor = skip_horizontal_ws(masked, after_dec);
                        continue;
                    } else {
                        malformed_decorator = true;
                        break;
                    }
                }
                break;
            }

            if malformed_decorator {
                *partial = true;
                matched_lines.insert(line_no);
            } else if starts_with_ts_keyword_at(masked, cursor, "enum") {
                let enum_kw_byte = cursor;
                matched_lines.insert(line_no);
                let after_enum = skip_horizontal_ws(masked, enum_kw_byte + 4);
                if let Some((name, name_end)) = take_ts_ident(masked, after_enum) {
                    let brace_idx = skip_ascii_ws(masked, name_end);
                    if !is_ts_reserved_non_binding_ident(name)
                        && bytes.get(brace_idx) == Some(&b'{')
                    {
                        let line_end = find_rust_fn_body_end_line(masked, enum_kw_byte);
                        if line_end.is_none() {
                            *partial = true;
                        }
                        let signature = if is_const_enum {
                            format!("const enum {}", name)
                        } else {
                            format!("enum {}", name)
                        };
                        symbols.push(Symbol {
                            name: name.to_string(),
                            kind: SymbolKind::Enum,
                            visibility: Visibility::Public,
                            signature,
                            documentation: None,
                            line_start: line_no,
                            line_end,
                            children: Vec::new(),
                            attributes: Vec::new(),
                        });
                        resume_after_byte = brace_idx;
                    } else {
                        *partial = true;
                    }
                } else {
                    *partial = true;
                }
            } else if starts_with_ts_keyword_at(masked, cursor, "namespace")
                || (saw_declare && starts_with_ts_keyword_at(masked, cursor, "global"))
                || (starts_with_ts_keyword_at(masked, cursor, "module")
                    && bytes.get(skip_horizontal_ws(masked, cursor + 6)) != Some(&b'.'))
            {
                let kw_byte = cursor;
                matched_lines.insert(line_no);
                let is_global = starts_with_ts_keyword_at(masked, cursor, "global");
                let is_module_kw = starts_with_ts_keyword_at(masked, cursor, "module");
                let after_kw = if is_global || is_module_kw {
                    skip_horizontal_ws(masked, cursor + 6)
                } else {
                    skip_horizontal_ws(masked, cursor + 9)
                };

                let parsed_ns = if is_global {
                    Some(("global".to_string(), after_kw))
                } else if let Some((dotted, end_idx)) = take_ts_dotted_ident(masked, after_kw) {
                    Some((dotted, end_idx))
                } else if is_module_kw && saw_declare {
                    // Ambient module with string literal (`declare module "pkg" { ... }` / `declare module "pkg";`)
                    let raw_rest = safe_slice_range(content, masked, after_kw, line_end_byte);
                    let raw_trim = raw_rest.trim_start();
                    let ws_advance = raw_rest.len() - raw_trim.len();
                    match raw_trim.as_bytes().first().copied() {
                        Some(q @ (b'"' | b'\'')) => {
                            raw_trim[1..].find(q as char).map(|close_rel| {
                                let mod_name = raw_trim[1..1 + close_rel].to_string();
                                let end_idx = after_kw + ws_advance + close_rel + 2;
                                (mod_name, end_idx)
                            })
                        }
                        _ => None,
                    }
                } else {
                    None
                };

                if let Some((ns_name, name_end)) = parsed_ns {
                    let delim_idx = skip_ascii_ws(masked, name_end);
                    if bytes.get(delim_idx) == Some(&b'{') {
                        ns_brace_offsets.insert(delim_idx);
                        let delim_line = line_number_at(masked, delim_idx);
                        for ln in line_no..=delim_line {
                            matched_lines.insert(ln);
                        }
                        let line_end = find_rust_fn_body_end_line(masked, kw_byte);
                        if line_end.is_none() {
                            *partial = true;
                        }
                        symbols.push(Symbol {
                            name: ns_name.clone(),
                            kind: SymbolKind::Module,
                            visibility: Visibility::Public,
                            signature: format!("namespace {}", ns_name),
                            documentation: None,
                            line_start: line_no,
                            line_end,
                            children: Vec::new(),
                            attributes: Vec::new(),
                        });
                    } else if saw_declare
                        && (bytes.get(delim_idx) == Some(&b';') || delim_idx >= line_end_byte)
                    {
                        symbols.push(Symbol {
                            name: ns_name.clone(),
                            kind: SymbolKind::Module,
                            visibility: Visibility::Public,
                            signature: format!("namespace {}", ns_name),
                            documentation: None,
                            line_start: line_no,
                            line_end: Some(line_no),
                            children: Vec::new(),
                            attributes: Vec::new(),
                        });
                    } else {
                        *partial = true;
                    }
                } else {
                    *partial = true;
                }
            } else {
                let binding_kw = ["const", "let", "var"]
                    .into_iter()
                    .find(|kw| starts_with_ts_keyword_at(masked, cursor, kw));
                if let Some(bkw) = binding_kw {
                    matched_lines.insert(line_no);
                    let mut decl_cursor = skip_horizontal_ws(masked, cursor + bkw.len());
                    let mut max_end_byte = line_end_byte;

                    loop {
                        let Some((name, name_end)) = take_ts_ident(masked, decl_cursor) else {
                            *partial = true;
                            break;
                        };
                        if is_ts_reserved_non_binding_ident(name) {
                            *partial = true;
                            break;
                        }
                        let decl_line_start = line_number_at(masked, decl_cursor);
                        let mut pos = skip_horizontal_ws(masked, name_end);
                        if bytes.get(pos) == Some(&b'!') {
                            pos = skip_horizontal_ws(masked, pos + 1);
                        }
                        let mut had_type_annotation = false;
                        if bytes.get(pos) == Some(&b':') {
                            let Some(type_end) = scan_ts_type_annotation_end(masked, pos + 1)
                            else {
                                *partial = true;
                                break;
                            };
                            if !has_ts_code_token_in_range(content, pos + 1, type_end) {
                                *partial = true;
                                break;
                            }
                            had_type_annotation = true;
                            pos = skip_horizontal_ws(masked, type_end);
                        }

                        if bytes.get(pos) == Some(&b'=') && bytes.get(pos + 1) != Some(&b'>') {
                            let Some(init_end) = scan_ts_initializer_end(content, masked, pos + 1)
                            else {
                                *partial = true;
                                break;
                            };
                            let end_line =
                                line_number_at(masked, init_end.saturating_sub(1).max(decl_cursor));
                            for ln in line_no..=end_line {
                                matched_lines.insert(ln);
                            }
                            max_end_byte = max_end_byte.max(init_end);
                            let kind = if bkw == "const" {
                                SymbolKind::Const
                            } else {
                                SymbolKind::Static
                            };
                            symbols.push(Symbol {
                                name: name.to_string(),
                                kind,
                                visibility: Visibility::Public,
                                signature: format!("{} {}", bkw, name),
                                documentation: None,
                                line_start: decl_line_start,
                                line_end: Some(end_line),
                                children: Vec::new(),
                                attributes: Vec::new(),
                            });
                            let after_init = skip_horizontal_ws(masked, init_end);
                            if bytes.get(after_init) == Some(&b',') {
                                decl_cursor = skip_ascii_ws(masked, after_init + 1);
                                continue;
                            }
                            break;
                        } else if bkw != "const" || (saw_declare && had_type_annotation) {
                            let next_tok = bytes.get(pos).copied();
                            let valid_end = pos >= line_end_byte
                                || matches!(next_tok, Some(b';' | b',' | b'\n' | b'\r'));
                            if !valid_end {
                                *partial = true;
                                break;
                            }
                            let end_line = line_number_at(masked, pos.min(bytes.len()));
                            for ln in line_no..=end_line {
                                matched_lines.insert(ln);
                            }
                            max_end_byte = max_end_byte.max(pos);
                            let kind = if bkw == "const" {
                                SymbolKind::Const
                            } else {
                                SymbolKind::Static
                            };
                            symbols.push(Symbol {
                                name: name.to_string(),
                                kind,
                                visibility: Visibility::Public,
                                signature: format!("{} {}", bkw, name),
                                documentation: None,
                                line_start: decl_line_start,
                                line_end: Some(end_line),
                                children: Vec::new(),
                                attributes: Vec::new(),
                            });
                            if next_tok == Some(b',') {
                                decl_cursor = skip_ascii_ws(masked, pos + 1);
                                continue;
                            }
                            break;
                        } else {
                            *partial = true;
                            break;
                        }
                    }

                    if max_end_byte > line_end_byte {
                        resume_after_byte = max_end_byte;
                    }
                }
            }
        }

        advance_ts_line_nesting(
            masked,
            line_start_byte,
            line_end_byte,
            &ns_brace_offsets,
            &mut brace_stack,
            &mut paren_depth,
            &mut bracket_depth,
        );

        if line_end_byte >= bytes.len() {
            break;
        }
        line_start_byte = line_end_byte + 1;
    }

    module_scope_lines
}

fn is_ts_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

fn is_ts_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

fn starts_with_ts_keyword_at(s: &str, idx: usize, kw: &str) -> bool {
    let bytes = s.as_bytes();
    if idx + kw.len() > bytes.len() || &s[idx..idx + kw.len()] != kw {
        return false;
    }
    let prev_ok = idx == 0 || !is_ts_ident_continue(bytes[idx - 1]);
    let next_ok = idx + kw.len() == bytes.len() || !is_ts_ident_continue(bytes[idx + kw.len()]);
    prev_ok && next_ok
}

fn take_ts_ident(s: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if !bytes.get(start).copied().is_some_and(is_ts_ident_start) {
        return None;
    }
    let mut end = start + 1;
    while bytes.get(end).copied().is_some_and(is_ts_ident_continue) {
        end += 1;
    }
    Some((&s[start..end], end))
}

/// Scan a TypeScript / Stage-3 JS `@decorator` expression starting at `@`
/// (`at_idx`), balancing optional member chains (`.prop`), generic type
/// arguments (`<...>`), and call arguments (`(...)`).
fn scan_ts_decorator(masked: &str, at_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    if bytes.get(at_idx) != Some(&b'@') {
        return None;
    }
    let mut idx = skip_ascii_ws(masked, at_idx + 1);
    if bytes.get(idx) == Some(&b'(') {
        idx = scan_balanced_parens(masked, idx)?;
    } else {
        let (_, after_ident) = take_ts_ident(masked, idx)?;
        idx = after_ident;
    }
    loop {
        let ws_idx = skip_horizontal_ws(masked, idx);
        match bytes.get(ws_idx).copied() {
            Some(b'.') => {
                let prop_start = skip_ascii_ws(masked, ws_idx + 1);
                let (_, prop_end) = take_ts_ident(masked, prop_start)?;
                idx = prop_end;
            }
            Some(b'<') => {
                idx = scan_balanced_angle(masked, ws_idx)?;
            }
            Some(b'(') => {
                idx = scan_balanced_parens(masked, ws_idx)?;
            }
            _ => break,
        }
    }
    Some(idx)
}

fn line_contains_ts_class_keyword(line: &str) -> bool {
    for (idx, _) in line.match_indices("class") {
        if starts_with_ts_keyword_at(line, idx, "class") {
            return true;
        }
    }
    false
}

fn scan_ts_classes(
    masked: &str,
    symbols: &mut Vec<Symbol>,
    matched_lines: &mut std::collections::HashSet<usize>,
    partial: &mut bool,
) {
    let bytes = masked.as_bytes();
    let mut line_start_byte = 0usize;
    let mut resume_after_byte = 0usize;

    while line_start_byte < bytes.len() {
        let line_end_byte = masked[line_start_byte..]
            .find('\n')
            .map(|off| line_start_byte + off)
            .unwrap_or(bytes.len());

        if line_start_byte >= resume_after_byte {
            let mut cursor = skip_horizontal_ws(masked, line_start_byte);
            let mut is_abstract = false;
            let mut saw_decorator = false;
            let mut malformed_decorator = false;

            loop {
                let mut matched_mod = false;
                for kw in ["export", "default", "declare", "abstract"] {
                    if starts_with_ts_keyword_at(masked, cursor, kw) {
                        if kw == "abstract" {
                            is_abstract = true;
                        }
                        cursor += kw.len();
                        cursor = if saw_decorator {
                            skip_ascii_ws(masked, cursor)
                        } else {
                            let h = skip_horizontal_ws(masked, cursor);
                            let next_non_ws = skip_ascii_ws(masked, h);
                            if bytes.get(next_non_ws) == Some(&b'@') {
                                next_non_ws
                            } else {
                                h
                            }
                        };
                        matched_mod = true;
                        break;
                    }
                }
                if matched_mod {
                    continue;
                }
                if bytes.get(cursor) == Some(&b'@') {
                    saw_decorator = true;
                    if let Some(after_dec) = scan_ts_decorator(masked, cursor) {
                        cursor = skip_ascii_ws(masked, after_dec);
                        continue;
                    } else {
                        malformed_decorator = true;
                        break;
                    }
                }
                break;
            }

            if malformed_decorator {
                if line_contains_ts_class_keyword(&masked[line_start_byte..line_end_byte]) {
                    *partial = true;
                    matched_lines.insert(line_number_at(masked, line_start_byte));
                }
            } else if starts_with_ts_keyword_at(masked, cursor, "class") {
                let class_kw_byte = cursor;
                let decl_line = line_number_at(masked, line_start_byte);
                let class_line = line_number_at(masked, class_kw_byte);
                let after_class = skip_horizontal_ws(masked, class_kw_byte + 5);

                if let Some((name, name_end)) = take_ts_ident(masked, after_class) {
                    if matches!(name, "extends" | "implements") {
                        // Anonymous `export default class extends Base {}` / `implements Foo {}`
                        *partial = true;
                        matched_lines.insert(decl_line);
                        matched_lines.insert(class_line);
                        resume_after_byte = name_end;
                    } else {
                        matched_lines.insert(decl_line);
                        matched_lines.insert(class_line);
                        let after_name = skip_ascii_ws(masked, name_end);
                        if bytes.get(after_name) == Some(&b'<')
                            && scan_balanced_angle(masked, after_name).is_none()
                        {
                            *partial = true;
                        }
                        let line_end = find_brace_span_end_line(masked, class_kw_byte);
                        let signature = if is_abstract {
                            format!("abstract class {}", name)
                        } else {
                            format!("class {}", name)
                        };
                        symbols.push(Symbol {
                            name: name.to_string(),
                            kind: SymbolKind::Class,
                            visibility: Visibility::Public,
                            signature,
                            documentation: None,
                            line_start: class_line,
                            line_end,
                            children: Vec::new(),
                            attributes: Vec::new(),
                        });
                        resume_after_byte = name_end;
                    }
                } else {
                    // Anonymous `export default class {}`
                    *partial = true;
                    matched_lines.insert(decl_line);
                    matched_lines.insert(class_line);
                    resume_after_byte = after_class;
                }
            }
        }

        if line_end_byte >= bytes.len() {
            break;
        }
        line_start_byte = line_end_byte + 1;
    }
}

/// Fallback parser for languages without a dedicated lexical symbol extractor.
///
/// Preserves the detected `language` and marks any non-empty file `partial: true`
/// so callers (`code_introspect`, `code_query`, `code_metrics`) never report an
/// empty symbol list as a complete outline of a source file.
fn parse_generic(content: &str, language: Language) -> ParsedFile {
    ParsedFile {
        language,
        imports: Vec::new(),
        symbols: Vec::new(),
        module_doc: None,
        partial: !content.trim().is_empty(),
    }
}

/// Extract symbols at a specific depth level
pub fn extract_at_depth(parsed: &ParsedFile, depth: &Depth) -> Vec<Symbol> {
    match depth {
        Depth::Overview => extract_overview(parsed),
        Depth::Signatures => extract_signatures(parsed),
        Depth::Full => extract_full(parsed),
        Depth::Dependencies => extract_dependencies(parsed),
    }
}

/// Extract overview (imports and module structure)
fn extract_overview(parsed: &ParsedFile) -> Vec<Symbol> {
    let mut result = Vec::new();

    // Add imports as pseudo-symbols
    for imp in &parsed.imports {
        result.push(Symbol {
            name: imp.path.clone(),
            kind: SymbolKind::Module,
            visibility: Visibility::Private,
            signature: format!("use {}", imp.path),
            documentation: None,
            line_start: 0,
            line_end: None,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    // Add symbol names only
    for sym in &parsed.symbols {
        result.push(Symbol {
            name: sym.name.clone(),
            kind: sym.kind.clone(),
            visibility: sym.visibility.clone(),
            signature: sym.brief(),
            documentation: None,
            line_start: sym.line_start,
            line_end: sym.line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    result
}

/// Extract signatures (public API)
fn extract_signatures(parsed: &ParsedFile) -> Vec<Symbol> {
    parsed
        .symbols
        .iter()
        .filter(|s| matches!(s.visibility, Visibility::Public | Visibility::PublicCrate))
        .cloned()
        .collect()
}

/// Extract full symbols (everything)
fn extract_full(parsed: &ParsedFile) -> Vec<Symbol> {
    parsed.symbols.clone()
}

/// Extract dependency information
fn extract_dependencies(parsed: &ParsedFile) -> Vec<Symbol> {
    // Return imports plus symbols that reference external types
    let mut result = Vec::new();

    for imp in &parsed.imports {
        result.push(Symbol {
            name: imp.path.clone(),
            kind: SymbolKind::Module,
            visibility: Visibility::Private,
            signature: format!("use {}", imp.path),
            documentation: None,
            line_start: 0,
            line_end: None,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    result
}

#[cfg(test)]
#[path = "../../../tests/unit/tools/introspect/parser/parser_test.rs"]
mod tests;

#[cfg(test)]
mod macro_masking_tests {
    use super::*;

    #[test]
    fn parse_rust_suppresses_macro_interior_items_and_flags_unclosed_macros() {
        let code = r#"
use real::TopUse;
pub struct RealBefore;

macro_rules! def_mac {
    () => {
        use invented::InMacroRules;
        pub struct FakeMrStruct;
        pub fn fake_mr_fn() {}
        impl FakeMrImpl {}
    };
}

quote! { struct NotReal; use invented::SingleLine; pub fn ghost() {} }
a::b::bar! {
    use invented::MultiLineBrace;
    pub struct FakeBraceStruct;
    impl FakeBraceImpl { pub fn fake_brace_method() {} }
}
baz![use invented::InBracketMacro; pub struct FakeBracketStruct;];
qux!(use invented::InParenMacro; pub fn fake_paren_fn() {});

impl RealBefore {
    pub fn real_method(&self) { pub struct NestedRealInFn; }
}
"#;
        let parsed = parse_rust(code);
        assert!(!parsed.partial, "{parsed:?}");
        let import_paths: Vec<&str> = parsed.imports.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(import_paths, vec!["real::TopUse"]);

        for expected in ["RealBefore", "def_mac", "real_method", "NestedRealInFn"] {
            assert!(
                parsed.symbols.iter().any(|s| s.name == expected),
                "missing {expected}"
            );
        }
        for forbidden in [
            "NotReal",
            "ghost",
            "FakeMrStruct",
            "fake_mr_fn",
            "FakeMrImpl",
            "FakeBraceStruct",
            "FakeBraceImpl",
            "fake_brace_method",
            "FakeBracketStruct",
            "fake_paren_fn",
        ] {
            assert!(
                parsed.symbols.iter().all(|s| s.name != forbidden),
                "leaked {forbidden}"
            );
        }

        let bad = parse_rust("use real::OkUse;\nquote! {\n    pub struct FakeUnclosed;\n");
        assert!(bad.partial);
        assert!(bad.symbols.iter().all(|s| s.name != "FakeUnclosed"));
    }
}
