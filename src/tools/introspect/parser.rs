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
    Unknown,
}

impl Language {
    /// Detect language from file path and optional override
    pub fn detect(path: &Path, override_lang: Option<&str>) -> Self {
        if let Some(lang) = override_lang {
            return Self::parse(lang);
        }

        match path.extension().and_then(|e| e.to_str()) {
            Some("rs") => Self::Rust,
            Some("py") => Self::Python,
            Some("ts") => Self::TypeScript,
            Some("js") => Self::JavaScript,
            Some("go") => Self::Go,
            Some("java") => Self::Java,
            Some("c") => Self::C,
            Some("cpp" | "cc" | "cxx") => Self::Cpp,
            Some("h" | "hpp") => Self::Cpp,
            _ => Self::Unknown,
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "rust" | "rs" => Self::Rust,
            "python" | "py" => Self::Python,
            "typescript" | "ts" => Self::TypeScript,
            "javascript" | "js" => Self::JavaScript,
            "go" | "golang" => Self::Go,
            "java" => Self::Java,
            "c" => Self::C,
            "cpp" | "c++" | "cxx" => Self::Cpp,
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
        Language::TypeScript | Language::JavaScript => parse_typescript(content),
        _ => parse_generic(content),
    }
}

use std::sync::LazyLock;

static RUST_DOC_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*//!\s*(.+)$").expect("valid rust doc regex"));
static RUST_USE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*use\s+(.+);$").expect("valid rust use regex"));
static RUST_FN_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r##"(?m)^[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#*"[^"]*"#*)?)\s+)*fn\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)"##,
    )
    .expect("valid rust fn header regex")
});
static RUST_STRUCT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(struct|enum)\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust struct regex")
});
static RUST_TRAIT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:(?:unsafe|auto)\s+)*trait\s+(?:r#)?([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid rust trait regex")
});
static PY_IMPORT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:from\s+(\S+)\s+import\s+(.+)|import\s+(.+))$")
        .expect("valid python import regex")
});
static PY_CLASS_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*class\s+([A-Za-z_][A-Za-z0-9_]*)").expect("valid python class regex")
});
static PY_FN_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:async\s+)?def\s+([A-Za-z_][A-Za-z0-9_]*)")
        .expect("valid python fn regex")
});
static TS_FN_HEADER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:export\s+)?(?:default\s+)?(?:async\s+)?(function|const)\s+([A-Za-z_$][A-Za-z0-9_$]*)")
        .expect("valid ts fn header regex")
});
static TS_TYPE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:export\s+)?(interface|type)\s+([A-Za-z_$][A-Za-z0-9_$]*)")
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
    if idx + kw.len() > bytes.len() || &s[idx..idx + kw.len()] != kw {
        return false;
    }
    let prev_ok = idx == 0 || !is_ascii_ident_byte(bytes[idx - 1]);
    let next_ok = idx + kw.len() == bytes.len() || !is_ascii_ident_byte(bytes[idx + kw.len()]);
    prev_ok && next_ok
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

/// Extract the function name from a Rust `fn` item line (with any visibility and
/// qualifier order). Returns `None` for non-function lines and fn-pointer types.
pub(crate) fn extract_rust_fn_decl_name(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
    {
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
/// or macro token `fn $ident`), excluding fn-pointer types (`pub fn(i32)`).
pub(crate) fn line_has_unparsed_rust_fn(masked_line: &str) -> bool {
    let trimmed = masked_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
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

fn line_has_unparsed_rust_item(masked_line: &str) -> bool {
    if line_has_unparsed_rust_fn(masked_line) {
        return true;
    }
    let trimmed = masked_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    let Some((_, mut rest)) = strip_rust_visibility(trimmed) else {
        return ["trait", "struct", "enum"]
            .iter()
            .any(|kw| trimmed.split_whitespace().any(|tok| tok == *kw));
    };
    loop {
        let mut stripped = false;
        for kw in ["unsafe", "auto", "default"] {
            if let Some(after) = rest.strip_prefix(kw) {
                if after.is_empty() || after.starts_with(char::is_whitespace) {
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
    for kw in ["trait", "struct", "enum"] {
        if rest == kw {
            return true;
        }
        if let Some(after) = rest.strip_prefix(kw) {
            if after.starts_with(char::is_whitespace) && take_rust_ident_str(after).is_none() {
                return true;
            }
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
    if !after_impl.starts_with(char::is_whitespace) && !after_impl.starts_with('<') {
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

/// Parse Rust code using lexical masking + balanced delimiter scanning
pub fn parse_rust(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut module_doc = None;
    let mut partial = false;
    let mut matched_lines = std::collections::HashSet::new();

    // Extract module-level doc comment
    for line in content.lines().take(20) {
        if let Some(cap) = RUST_DOC_REGEX.captures(line) {
            let doc = cap.get(1).map(|m| m.as_str().to_string());
            let doc_str = doc.unwrap_or_default();
            module_doc = Some(format!("{}{}\n", module_doc.unwrap_or_default(), doc_str));
        }
    }

    let masked = mask_code_preserving_layout(content, Language::Rust);

    // Extract imports (use statements) from non-comment/non-string code lines
    for (raw_line, masked_line) in content.lines().zip(masked.lines()) {
        if !RUST_USE_REGEX.is_match(masked_line) {
            continue;
        }
        if let Some(path) = RUST_USE_REGEX
            .captures(raw_line)
            .and_then(|cap| cap.get(1))
            .map(|m| m.as_str().to_string())
        {
            imports.push(Import {
                path,
                alias: None,
                is_glob: false,
            });
        }
    }

    // Extract function signatures with balanced `<>` and `()` scanning
    for cap in RUST_FN_HEADER_REGEX.captures_iter(&masked) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let start_byte = full_match.start();
        let line_start = line_number_at(&masked, start_byte);
        matched_lines.insert(line_start);

        let Some((params, ret)) = scan_rust_fn_signature(content, &masked, full_match.end()) else {
            partial = true;
            continue;
        };
        let line_end = find_rust_fn_body_end_line(&masked, start_byte);
        let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let name = cap
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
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
    }

    // Extract structs and enums
    for cap in RUST_STRUCT_REGEX.captures_iter(&masked) {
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
        let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let kw = cap.get(2).map(|m| m.as_str()).unwrap_or("struct");
        let name = cap
            .get(3)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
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
    }

    // Extract traits (including `unsafe trait` and `auto trait`)
    for cap in RUST_TRAIT_REGEX.captures_iter(&masked) {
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
        let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let name = cap
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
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
    }

    for (idx, masked_line) in masked.lines().enumerate() {
        let line_no = idx + 1;
        if !matched_lines.contains(&line_no) && line_has_unparsed_rust_item(masked_line) {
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
    find_brace_span_end_line_inner(masked_content, match_start, true)
}

/// Find the 1-based ending line of a Rust function's `{ ... }` body.
/// Returns `None` for bodiless declarations (`fn foo();`) or unclosed braces.
fn find_rust_fn_body_end_line(masked_content: &str, match_start: usize) -> Option<usize> {
    find_brace_span_end_line_inner(masked_content, match_start, false)
}

fn find_brace_span_end_line_inner(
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
                return allow_semicolon_without_body.then(|| line_number_at(masked_content, i));
            }
            b'{' => {
                saw_open = true;
                brace_depth += 1;
            }
            b'}' if saw_open => {
                brace_depth = brace_depth.saturating_sub(1);
                if brace_depth == 0 {
                    return Some(line_number_at(masked_content, i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_python_block_end_line(content: &str, start_line: usize) -> Option<usize> {
    let lines: Vec<&str> = content.lines().collect();
    let start_idx = start_line.checked_sub(1)?;
    let header = *lines.get(start_idx)?;
    let base_indent = header.len() - header.trim_start().len();
    let mut last_line = start_line;
    for (idx, line) in lines.iter().enumerate().skip(start_idx + 1) {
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
) -> std::result::Result<Option<String>, ()> {
    let mut cursor = skip_ascii_ws(masked, after_parens);
    let bytes = masked.as_bytes();
    if bytes.get(cursor) == Some(&b':') {
        return Ok(None);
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
                return Ok((!trimmed.is_empty()).then(|| trimmed.to_string()));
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

    // Extract class definitions with balanced `(...)` scanning
    for cap in PY_CLASS_HEADER_REGEX.captures_iter(&masked) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let start_byte = full_match.start();
        let line_start = line_number_at(&masked, start_byte);
        matched_lines.insert(line_start);

        let name = cap
            .get(1)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let cursor = skip_horizontal_ws(&masked, full_match.end());
        let parents = match masked.as_bytes().get(cursor) {
            Some(b':') => None,
            Some(b'(') => {
                let Some(after_parens) = scan_balanced_parens(&masked, cursor) else {
                    partial = true;
                    continue;
                };
                let colon_idx = skip_ascii_ws(&masked, after_parens);
                if masked.as_bytes().get(colon_idx) != Some(&b':') {
                    partial = true;
                    continue;
                }
                Some(safe_slice_range(content, &masked, cursor + 1, after_parens - 1).to_string())
            }
            _ => {
                partial = true;
                continue;
            }
        };

        let line_end = find_python_block_end_line(&masked, line_start);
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
            line_start,
            line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    // Extract function definitions with balanced `(...)` scanning
    for cap in PY_FN_HEADER_REGEX.captures_iter(&masked) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let start_byte = full_match.start();
        let line_start = line_number_at(&masked, start_byte);
        matched_lines.insert(line_start);

        let name = cap
            .get(1)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let cursor = skip_ascii_ws(&masked, full_match.end());
        if masked.as_bytes().get(cursor) != Some(&b'(') {
            partial = true;
            continue;
        }
        let Some(after_parens) = scan_balanced_parens(&masked, cursor) else {
            partial = true;
            continue;
        };
        let Ok(ret) = scan_python_return_type(&masked, after_parens) else {
            partial = true;
            continue;
        };
        let params = safe_slice_range(content, &masked, cursor + 1, after_parens - 1);
        let line_end = find_python_block_end_line(&masked, line_start);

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
            line_start,
            line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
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

/// Parse TypeScript/JavaScript code
fn parse_typescript(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut partial = false;
    let mut matched_lines = std::collections::HashSet::new();
    let masked = mask_code_preserving_layout(content, Language::TypeScript);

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
                continue;
            };
            matched_lines.insert(line_start);
            let params = safe_slice_range(content, &masked, cursor + 1, after_parens - 1);
            let ret = scan_ts_return_type(&masked, after_parens, true);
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

    for (idx, masked_line) in masked.lines().enumerate() {
        let line_no = idx + 1;
        if matched_lines.contains(&line_no) {
            continue;
        }
        let mut rest = masked_line.trim();
        for prefix in ["export ", "default ", "async "] {
            if let Some(after) = rest.strip_prefix(prefix) {
                rest = after.trim_start();
            }
        }
        if rest == "function"
            || rest.starts_with("function ")
            || rest == "interface"
            || rest.starts_with("interface ")
        {
            partial = true;
        }
    }

    ParsedFile {
        language: Language::TypeScript,
        imports: Vec::new(),
        symbols,
        module_doc: None,
        partial,
    }
}

/// Generic fallback parser
fn parse_generic(_content: &str) -> ParsedFile {
    // Simple line-based extraction for unknown languages
    let symbols = Vec::new();

    ParsedFile {
        language: Language::Unknown,
        imports: Vec::new(),
        symbols,
        module_doc: None,
        partial: false,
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
