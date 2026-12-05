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
static RUST_FN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r##"(?m)^[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:(?:default|const|async|unsafe|safe|extern(?:\s+r?#?"[^"]*"#?)?)\s+)*fn\s+(\w+)\s*(<[^>]*>)?\s*\(([^)]*)\)(?:\s*->\s*([^\{;]+))?"##,
    )
    .expect("valid rust fn regex")
});
static RUST_STRUCT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)(?:struct|enum)\s+(\w+)")
        .expect("valid rust struct regex")
});
static RUST_TRAIT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*((?:pub(?:\s*\([^)]*\))?\s+)?)trait\s+(\w+)")
        .expect("valid rust trait regex")
});
static PY_IMPORT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:from\s+(\S+)\s+import\s+(.+)|import\s+(.+))$")
        .expect("valid python import regex")
});
static PY_CLASS_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*class\s+(\w+)(?:\(([^)]*)\))?:").expect("valid python class regex")
});
static PY_FN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*def\s+(\w+)\s*\(([^)]*)\)(?:\s*->\s*([^:]+))?:")
        .expect("valid python fn regex")
});
static TS_FN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*(?:export\s+)?(?:async\s+)?(?:function|const)\s+(\w+)\s*(?:=\s*)?(?:<[^>]*>)?\s*\(([^)]*)\)(?:\s*:\s*([^\{=]+))?",
    )
    .expect("valid ts fn regex")
});
static TS_TYPE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:export\s+)?(?:interface|type)\s+(\w+)").expect("valid ts type regex")
});

/// Extract a regex match captured from `masked` back out of `content` when the
/// byte range lands on valid UTF-8 char boundaries in `content`, falling back
/// to the masked match text (`m.as_str()`) otherwise so multi-byte UTF-8
/// characters replaced with ASCII spaces inside comments/strings can never panic.
fn safe_capture_slice<'a>(content: &'a str, m: regex::Match<'a>) -> &'a str {
    let start = m.start();
    let end = m.end();
    if start <= end
        && end <= content.len()
        && content.is_char_boundary(start)
        && content.is_char_boundary(end)
    {
        &content[start..end]
    } else {
        m.as_str()
    }
}

/// Parse Rust code using lexical masking + regex extraction
pub fn parse_rust(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut module_doc = None;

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

    // Extract function signatures
    for cap in RUST_FN_REGEX.captures_iter(&masked) {
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
        let line_end = find_rust_fn_body_end_line(&masked, start_byte);
        let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let name = cap
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let _generics = cap
            .get(3)
            .map(|m| safe_capture_slice(content, m).to_string())
            .unwrap_or_default();
        let params = cap
            .get(4)
            .map(|m| safe_capture_slice(content, m).to_string())
            .unwrap_or_default();
        let ret = cap
            .get(5)
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty());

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
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
        let line_end = find_brace_span_end_line(&masked, start_byte);
        let vis_str = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let name = cap
            .get(2)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let visibility = parse_visibility(vis_str);

        symbols.push(Symbol {
            name: name.clone(),
            kind: SymbolKind::Struct,
            visibility,
            signature: format!("struct {}", name),
            documentation: None,
            line_start,
            line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    // Extract traits
    for cap in RUST_TRAIT_REGEX.captures_iter(&masked) {
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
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

    // Sort symbols by name for consistent output
    symbols.sort_by(|a, b| a.name.cmp(&b.name));

    ParsedFile {
        language: Language::Rust,
        imports,
        symbols,
        module_doc,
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

/// Parse Python code
fn parse_python(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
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

    // Extract class definitions
    for cap in PY_CLASS_REGEX.captures_iter(&masked) {
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
        let line_end = find_python_block_end_line(&masked, line_start);
        let name = cap
            .get(1)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let parents = cap
            .get(2)
            .map(|m| safe_capture_slice(content, m).to_string());

        let signature = if let Some(parents) = parents {
            format!("class {}({})", name, parents)
        } else {
            format!("class {}:", name)
        };

        symbols.push(Symbol {
            name: name.clone(),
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

    // Extract function definitions
    for cap in PY_FN_REGEX.captures_iter(&masked) {
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
        let line_end = find_python_block_end_line(&masked, line_start);
        let name = cap
            .get(1)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let params = cap
            .get(2)
            .map(|m| safe_capture_slice(content, m).to_string())
            .unwrap_or_default();
        let ret = cap
            .get(3)
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty());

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

    ParsedFile {
        language: Language::Python,
        imports,
        symbols,
        module_doc: None,
    }
}

/// Parse TypeScript/JavaScript code
fn parse_typescript(content: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let masked = mask_code_preserving_layout(content, Language::TypeScript);

    // Extract functions
    for cap in TS_FN_REGEX.captures_iter(&masked) {
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
        let line_end = find_brace_span_end_line(&masked, start_byte);
        let name = cap
            .get(1)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let params = cap
            .get(2)
            .map(|m| safe_capture_slice(content, m).to_string())
            .unwrap_or_default();
        let ret = cap
            .get(3)
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty());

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
        let start_byte = cap.get(0).map(|m| m.start()).unwrap_or(0);
        let line_start = line_number_at(&masked, start_byte);
        let line_end = find_brace_span_end_line(&masked, start_byte);
        let name = cap
            .get(1)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();

        symbols.push(Symbol {
            name: name.clone(),
            kind: SymbolKind::TypeAlias,
            visibility: Visibility::Public,
            signature: format!("interface {}", name),
            documentation: None,
            line_start,
            line_end,
            children: Vec::new(),
            attributes: Vec::new(),
        });
    }

    ParsedFile {
        language: Language::TypeScript,
        imports: Vec::new(),
        symbols,
        module_doc: None,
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
