//! Pure-Rust AST analyzer for parsing and partitioning Rust source files.
//!
//! Produces a language-agnostic [`AstNode`] tree (kind, byte range, line/column
//! coordinates, children) using an iterative byte/token lexer, bounded
//! container partitioning, and depth-guarded `syn` validation so deeply nested
//! inputs cannot overflow the call stack.

use std::ops::Range;

use anyhow::{Context, Result};
use syn::parse::Parser as SynParser;
use syn::punctuated::Punctuated;
use syn::{Meta, Token};

/// Upper bound on the syntax-tree depth of one item handed to `syn`. `syn`
/// is a recursive-descent parser with no depth limit of its own: a source
/// nested deeply enough — 190 parentheses around one expression on a debug
/// build, a 2 KB `use` path — overflows the stack of the thread parsing it
/// and aborts the process. Our iterative token scanner measures effective
/// nesting depth before `syn` is invoked. No real `mod`, `use` or attribute
/// comes anywhere near this.
pub(crate) const MAX_SYN_ITEM_DEPTH: usize = 32;

/// Upper bound on subtree nesting depth for whole-item (`fn`, `struct`,
/// `enum`, `trait`) parses handed to `syn`. Real functions and item
/// declarations stay well below 64 nesting levels, while `syn` stack
/// overflow requires ~190 levels even in unoptimized debug builds.
pub(crate) const MAX_SYN_BODY_DEPTH: usize = 64;

/// Upper bound on recursive AST container walks (`collect_cfg_test_ranges`,
/// `partition_container`). High enough to preserve 128 levels of
/// module/container nesting (`2 * 128 = 256` AST levels) for structural
/// summaries while preventing stack overflow on multi-thousand-deep
/// adversarial syntax trees.
const MAX_AST_WALK_DEPTH: usize = 512;

/// A language-agnostic node in a parsed syntax tree.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AstNode {
    /// Syntax node kind, e.g. `source_file`, `function_item`.
    pub kind: String,
    /// Byte offset where the node starts in the source.
    pub start_byte: usize,
    /// Byte offset where the node ends in the source.
    pub end_byte: usize,
    /// One-based source positions for direct editor navigation.
    pub start_line: usize,
    pub start_column: usize,
    pub end_line: usize,
    pub end_column: usize,
    /// Identifier attached to declarations when a `name` token is present.
    /// This is evidence extracted from source, not inferred.
    pub label: Option<String>,
    pub named: bool,
    pub has_error: bool,
    /// Child nodes, in source order.
    pub children: Vec<AstNode>,
}

/// Summary returned by the iterative lexical/nesting pre-scan used before
/// whole-file `syn::parse_file` calls.
pub(crate) struct LexScanSummary {
    pub max_syn_depth: usize,
    pub first_error_pos: Option<(usize, usize)>,
}

/// Scan `source` iteratively without recursion to measure maximum `syn`
/// recursion depth and locate any lexical or delimiter balance error.
pub(crate) fn scan_rust_syntax_safety(source: &str) -> LexScanSummary {
    let line_index = LineIndex::new(source);
    let lexed = lex_rust(source);
    let max_syn_depth = syn_recursion_depth(&lexed.tokens, source);
    let first_error_pos = lexed.first_error_byte.map(|b| line_index.line_col(b));
    LexScanSummary {
        max_syn_depth,
        first_error_pos,
    }
}

/// Parses Rust files into [`AstNode`] trees without C parser dependencies.
pub struct AstAnalyzer {
    _p: (),
}

impl AstAnalyzer {
    pub fn new() -> Self {
        Self { _p: () }
    }

    /// Read `path` and parse it into an [`AstNode`] tree rooted at the file.
    pub fn parse_file(&self, path: &str) -> Result<AstNode> {
        let content = super::graph::read_broad_discovery_utf8(std::path::Path::new(path))?;
        self.parse_source(&content)
            .with_context(|| format!("failed to parse {path}"))
    }

    /// Parse an in-memory editor buffer without writing it to disk first.
    pub fn parse_source(&self, content: &str) -> Result<AstNode> {
        let line_index = LineIndex::new(content);
        let lexed = lex_rust(content);
        let ctx = PartitionCtx {
            source: content,
            tokens: &lexed.tokens,
            line_index: &line_index,
            mode: ParseMode {
                validate_with_syn: true,
                recurse_containers: true,
            },
        };
        let (items, children_err) =
            ctx.partition_container(0..lexed.tokens.len(), ContainerKind::Module, 0);
        let children = items.into_iter().map(|p| p.ast).collect();
        let (end_line, end_column) = line_index.line_col(content.len());
        Ok(AstNode {
            kind: "source_file".to_string(),
            start_byte: 0,
            end_byte: content.len(),
            start_line: 1,
            start_column: 1,
            end_line,
            end_column,
            label: None,
            named: true,
            has_error: lexed.has_error || children_err,
            children,
        })
    }

    /// Return one-based, inclusive line ranges for items whose `cfg` predicate
    /// requires test compilation.
    ///
    /// Each range starts at the first attribute in the item's attached
    /// attribute group, so adjacent attributes and comments are kept with the
    /// item. Ranges are maximal and disjoint: once a test-only container is
    /// selected, separately attributed items inside it are not returned.
    /// A conjunction such as `cfg(all(test, feature = "slow"))` qualifies,
    /// while `cfg(any(test, feature = "slow"))` and `cfg_attr` do not because
    /// those items can exist outside a test build.
    pub fn cfg_test_ranges(&self, content: &str) -> Result<Vec<(usize, usize)>> {
        self.cfg_test_ranges_internal(content, true)
    }

    /// Test-only ranges that contain implementation bodies rather than only
    /// an external `mod name;` link to a separately stored test file.
    pub fn cfg_test_body_ranges(&self, content: &str) -> Result<Vec<(usize, usize)>> {
        self.cfg_test_ranges_internal(content, false)
    }

    fn cfg_test_ranges_internal(
        &self,
        content: &str,
        include_external_modules: bool,
    ) -> Result<Vec<(usize, usize)>> {
        let line_index = LineIndex::new(content);
        let lexed = lex_rust(content);
        let ctx = PartitionCtx {
            source: content,
            tokens: &lexed.tokens,
            line_index: &line_index,
            mode: ParseMode {
                validate_with_syn: false,
                recurse_containers: true,
            },
        };
        let (items, _) = ctx.partition_container(0..lexed.tokens.len(), ContainerKind::Module, 0);
        let root_children: Vec<AstNode> = items.into_iter().map(|p| p.ast).collect();
        let mut ranges = Vec::new();
        Self::collect_cfg_test_ranges(
            &root_children,
            content,
            &lexed.tokens,
            include_external_modules,
            &mut ranges,
            0,
        );
        Ok(ranges)
    }

    fn collect_cfg_test_ranges(
        children: &[AstNode],
        source: &str,
        tokens: &[LexToken],
        include_external_modules: bool,
        ranges: &mut Vec<(usize, usize)>,
        depth: usize,
    ) {
        if depth >= MAX_AST_WALK_DEPTH {
            return;
        }
        let mut index = 0;

        while index < children.len() {
            let child = &children[index];
            if child.kind != "attribute_item" {
                if !Self::is_comment_kind(&child.kind) {
                    Self::collect_cfg_test_ranges(
                        &child.children,
                        source,
                        tokens,
                        include_external_modules,
                        ranges,
                        depth + 1,
                    );
                }
                index += 1;
                continue;
            }

            let first_attribute = child;
            let mut has_test_only_cfg = false;
            let mut target_index = index;

            while target_index < children.len() {
                let candidate = &children[target_index];
                if candidate.kind == "attribute_item" {
                    has_test_only_cfg |= Self::is_test_only_cfg(candidate, source, tokens);
                    target_index += 1;
                } else if Self::is_comment_kind(&candidate.kind) {
                    target_index += 1;
                } else {
                    break;
                }
            }

            let Some(target) = children.get(target_index) else {
                break;
            };

            let external_module = target.kind == "mod_item"
                && source
                    .get(target.start_byte..target.end_byte)
                    .is_some_and(|text| text.trim_end().ends_with(';'));
            let invalid_target = matches!(
                target.kind.as_str(),
                "inner_attribute_item" | "empty_statement"
            ) || (target.kind == "expression_statement" && target.has_error);
            let valid_target = !invalid_target;
            if has_test_only_cfg && valid_target && (include_external_modules || !external_module) {
                let start_line = first_attribute.start_line;
                let end_line = if target.end_column == 1 && target.end_line > target.start_line {
                    target.end_line - 1
                } else {
                    target.end_line
                };
                ranges.push((start_line, end_line));
            } else {
                Self::collect_cfg_test_ranges(
                    &target.children,
                    source,
                    tokens,
                    include_external_modules,
                    ranges,
                    depth + 1,
                );
            }

            index = target_index + 1;
        }
    }

    /// The top-level items of `kind` (an AST node kind such as `mod_item` or
    /// `use_declaration`), each parsed with `syn` from its own text — outer
    /// attributes included — so that nothing else in the file reaches `syn`.
    /// Items deeper than [`MAX_SYN_ITEM_DEPTH`], items with a lexical/delimiter
    /// error, and items `syn` rejects are skipped.
    pub(crate) fn top_level_items<T: syn::parse::Parse>(
        &self,
        content: &str,
        kind: &str,
    ) -> Result<Vec<T>> {
        self.top_level_items_with_depth(content, &[kind], MAX_SYN_ITEM_DEPTH)
    }

    /// Same as [`Self::top_level_items`], accepting multiple AST node kinds and
    /// an explicit subtree depth bound.
    pub(crate) fn top_level_items_with_depth<T: syn::parse::Parse>(
        &self,
        content: &str,
        kinds: &[&str],
        max_depth: usize,
    ) -> Result<Vec<T>> {
        let line_index = LineIndex::new(content);
        let lexed = lex_rust(content);
        let ctx = PartitionCtx {
            source: content,
            tokens: &lexed.tokens,
            line_index: &line_index,
            mode: ParseMode {
                validate_with_syn: false,
                recurse_containers: false,
            },
        };
        let (partitioned, _) =
            ctx.partition_container(0..lexed.tokens.len(), ContainerKind::Module, 0);

        let mut items = Vec::new();
        // Outer attributes preceding the current item; `None` once one of
        // them could not be handed to `syn`, which skips the item as well.
        let mut attributes = Some(String::new());
        for entry in &partitioned {
            let child = &entry.ast;
            if child.kind == "shebang" || Self::is_comment_kind(&child.kind) {
                continue;
            }
            if child.kind == "attribute_item" {
                match (
                    attributes.as_mut(),
                    ctx.syn_safe_slice(entry, MAX_SYN_ITEM_DEPTH),
                ) {
                    (Some(attrs), Some(text)) => {
                        attrs.push_str(text);
                        attrs.push('\n');
                    }
                    _ => attributes = None,
                }
                continue;
            }
            if !kinds.contains(&child.kind.as_str()) {
                attributes = Some(String::new());
                continue;
            }
            let safe_pair = attributes
                .as_deref()
                .zip(ctx.syn_safe_slice(entry, max_depth));
            if let Some((attrs, text)) = safe_pair {
                if let Ok(item) = syn::parse_str::<T>(&format!("{attrs}{text}")) {
                    items.push(item);
                }
            }
            attributes = Some(String::new());
        }
        Ok(items)
    }

    fn is_test_only_cfg(attribute_item: &AstNode, source: &str, tokens: &[LexToken]) -> bool {
        if attribute_item.has_error {
            return false;
        }
        let Some(text) = source.get(attribute_item.start_byte..attribute_item.end_byte) else {
            return false;
        };
        let tok_slice = token_subslice_for_node(tokens, attribute_item);
        if tok_slice.iter().any(|t| t.has_error)
            || syn_recursion_depth(tok_slice, source) > MAX_SYN_ITEM_DEPTH
        {
            return false;
        }
        let Ok(attributes) = syn::Attribute::parse_outer.parse_str(text) else {
            return false;
        };
        cfg_attributes_require_test(&attributes)
    }

    fn is_comment_kind(kind: &str) -> bool {
        matches!(kind, "line_comment" | "block_comment")
    }
}

/// True only when at least one `cfg` attribute logically requires `test`.
/// Multiple `cfg` attributes are conjunctive, so one test-only predicate is
/// sufficient. Unsupported predicates stay in production context.
pub(crate) fn cfg_attributes_require_test(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        if !attribute.path().is_ident("cfg") {
            return false;
        }
        let Meta::List(list) = &attribute.meta else {
            return false;
        };
        let parser = Punctuated::<Meta, Token![,]>::parse_terminated;
        let Ok(predicates) = parser.parse2(list.tokens.clone()) else {
            return false;
        };
        predicates.len() == 1 && predicates.first().is_some_and(cfg_predicate_requires_test)
    })
}

fn cfg_predicate_requires_test(predicate: &Meta) -> bool {
    match predicate {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let parser = Punctuated::<Meta, Token![,]>::parse_terminated;
            let Ok(children) = parser.parse2(list.tokens.clone()) else {
                return false;
            };
            if list.path.is_ident("all") {
                children.iter().any(cfg_predicate_requires_test)
            } else {
                !children.is_empty() && children.iter().all(cfg_predicate_requires_test)
            }
        }
        Meta::List(_) | Meta::NameValue(_) => false,
    }
}

impl Default for AstAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Line-starts table for 1-based (line, column) lookup
// ---------------------------------------------------------------------------

struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    fn new(source: &str) -> Self {
        let mut starts = vec![0usize];
        for (idx, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(idx + 1);
            }
        }
        Self { starts }
    }

    fn line_col(&self, byte_offset: usize) -> (usize, usize) {
        let line_idx = match self.starts.binary_search(&byte_offset) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        let line_start = self.starts[line_idx];
        (line_idx + 1, byte_offset.saturating_sub(line_start) + 1)
    }

    fn make_node(
        &self,
        kind: &str,
        start_byte: usize,
        end_byte: usize,
        label: Option<String>,
        has_error: bool,
        children: Vec<AstNode>,
    ) -> AstNode {
        let (start_line, start_column) = self.line_col(start_byte);
        let (end_line, end_column) = self.line_col(end_byte);
        AstNode {
            kind: kind.to_string(),
            start_byte,
            end_byte,
            start_line,
            start_column,
            end_line,
            end_column,
            label,
            named: true,
            has_error,
            children,
        }
    }
}

// ---------------------------------------------------------------------------
// Iterative Rust byte/token lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LexTokenKind {
    Shebang,
    LineComment,
    BlockComment,
    Ident,
    RawIdent,
    Lifetime,
    Literal,
    OpenDelim(u8),
    CloseDelim(u8),
    Pound,
    Bang,
    Semi,
    Comma,
    ColonColon,
    ThinArrow,
    FatArrow,
    Eq,
    EqEq,
    Ne,
    AndAnd,
    OrOr,
    Lt,
    Gt,
    PrefixPunct,
    Punct,
    Invalid,
}

#[derive(Debug, Clone, Copy)]
struct LexToken {
    kind: LexTokenKind,
    start: usize,
    end: usize,
    matching_close: Option<usize>,
    has_error: bool,
}

impl LexToken {
    fn new(kind: LexTokenKind, start: usize, end: usize) -> Self {
        Self {
            kind,
            start,
            end,
            matching_close: None,
            has_error: false,
        }
    }

    fn with_err(kind: LexTokenKind, start: usize, end: usize, has_error: bool) -> Self {
        Self {
            kind,
            start,
            end,
            matching_close: None,
            has_error,
        }
    }
}

struct LexOutput {
    tokens: Vec<LexToken>,
    has_error: bool,
    first_error_byte: Option<usize>,
}

fn record_err_byte(slot: &mut Option<usize>, byte_pos: usize) {
    *slot = Some(slot.map_or(byte_pos, |cur| cur.min(byte_pos)));
}

fn lex_rust(source: &str) -> LexOutput {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut tokens: Vec<LexToken> = Vec::new();
    let mut delim_stack: Vec<(u8, usize, usize)> = Vec::new();
    let mut has_error = false;
    let mut first_error_byte: Option<usize> = None;
    let mut i = 0usize;

    if let Some(shebang_end) = detect_leading_shebang(source) {
        tokens.push(LexToken::new(LexTokenKind::Shebang, 0, shebang_end));
        i = shebang_end;
    }

    while i < len {
        let b = bytes[i];

        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if !b.is_ascii() {
            if let Some(ch) = char_at(source, i) {
                let w = ch.len_utf8();
                if ch.is_whitespace() || ch == '\u{FEFF}' {
                    i += w;
                    continue;
                }
                if is_ident_start(ch) {
                    let end = consume_ident(source, i + w);
                    tokens.push(LexToken::new(LexTokenKind::Ident, i, end));
                    i = end;
                    continue;
                }
                has_error = true;
                record_err_byte(&mut first_error_byte, i);
                tokens.push(LexToken::with_err(LexTokenKind::Invalid, i, i + w, true));
                i += w;
                continue;
            }
        }

        // Line comment `//...`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            tokens.push(LexToken::new(LexTokenKind::LineComment, start, i));
            continue;
        }

        // Nested block comment `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            let mut depth = 1usize;
            i += 2;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            let unclosed = depth > 0;
            if unclosed {
                has_error = true;
                record_err_byte(&mut first_error_byte, start);
            }
            tokens.push(LexToken::with_err(
                LexTokenKind::BlockComment,
                start,
                i,
                unclosed,
            ));
            continue;
        }

        // Byte / C string / byte-char / raw-byte-or-c string prefixes: `b...`, `c...`
        if let Some((end, err)) = try_lex_prefixed_literal(source, i) {
            if err {
                has_error = true;
                record_err_byte(&mut first_error_byte, i);
            }
            tokens.push(LexToken::with_err(LexTokenKind::Literal, i, end, err));
            i = end;
            continue;
        }

        // Raw string `r"..."` / `r#"..."#` or raw identifier `r#ident`
        if b == b'r' {
            if let Some((end, err)) = try_lex_raw_string(bytes, i + 1) {
                if err {
                    has_error = true;
                    record_err_byte(&mut first_error_byte, i);
                }
                tokens.push(LexToken::with_err(LexTokenKind::Literal, i, end, err));
                i = end;
                continue;
            }
            if let Some((end, forbidden)) = try_lex_raw_ident(source, i) {
                if forbidden {
                    has_error = true;
                    record_err_byte(&mut first_error_byte, i);
                }
                tokens.push(LexToken::with_err(
                    LexTokenKind::RawIdent,
                    i,
                    end,
                    forbidden,
                ));
                i = end;
                continue;
            }
        }

        // Standard string literal `"..."`
        if b == b'"' {
            let (end, err) = lex_quoted_string(bytes, i);
            if err {
                has_error = true;
                record_err_byte(&mut first_error_byte, i);
            }
            tokens.push(LexToken::with_err(LexTokenKind::Literal, i, end, err));
            i = end;
            continue;
        }

        // Character literal `'x'` / `'\n'` vs lifetime `'a` / `'r#ident`
        if b == b'\'' {
            let (kind, end, err) = lex_char_or_lifetime(source, i);
            if err {
                has_error = true;
                record_err_byte(&mut first_error_byte, i);
            }
            tokens.push(LexToken::with_err(kind, i, end, err));
            i = end;
            continue;
        }

        // Number literal
        if b.is_ascii_digit() {
            let end = lex_number(bytes, i);
            tokens.push(LexToken::new(LexTokenKind::Literal, i, end));
            i = end;
            continue;
        }

        // ASCII identifier or keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let end = consume_ident(source, i + 1);
            tokens.push(LexToken::new(LexTokenKind::Ident, i, end));
            i = end;
            continue;
        }

        // Opening delimiters `(`, `[`, `{`
        if matches!(b, b'(' | b'[' | b'{') {
            let expected = match b {
                b'(' => b')',
                b'[' => b']',
                _ => b'}',
            };
            let tok_idx = tokens.len();
            tokens.push(LexToken::new(LexTokenKind::OpenDelim(b), i, i + 1));
            delim_stack.push((expected, tok_idx, i));
            i += 1;
            continue;
        }

        // Closing delimiters `)`, `]`, `}`
        if matches!(b, b')' | b']' | b'}') {
            let tok_idx = tokens.len();
            let mut close_err = false;
            if delim_stack.last().is_some_and(|&(exp, _, _)| exp == b) {
                let (_, open_idx, _) = delim_stack.pop().expect("checked non-empty");
                tokens[open_idx].matching_close = Some(tok_idx);
            } else {
                has_error = true;
                record_err_byte(&mut first_error_byte, i);
                close_err = true;
                if delim_stack.len() >= 2 && delim_stack[delim_stack.len() - 2].0 == b {
                    let (_, unclosed_idx, unclosed_byte) = delim_stack.pop().expect("len >= 2");
                    tokens[unclosed_idx].has_error = true;
                    record_err_byte(&mut first_error_byte, unclosed_byte);
                    let (_, open_idx, _) = delim_stack.pop().expect("len >= 2");
                    tokens[open_idx].matching_close = Some(tok_idx);
                    close_err = false;
                }
            }
            tokens.push(LexToken::with_err(
                LexTokenKind::CloseDelim(b),
                i,
                i + 1,
                close_err,
            ));
            i += 1;
            continue;
        }

        // Multi-character punctuation
        if i + 1 < len {
            let two_char_kind = match (b, bytes[i + 1]) {
                (b':', b':') => Some(LexTokenKind::ColonColon),
                (b'-', b'>') => Some(LexTokenKind::ThinArrow),
                (b'=', b'>') => Some(LexTokenKind::FatArrow),
                (b'=', b'=') => Some(LexTokenKind::EqEq),
                (b'!', b'=') => Some(LexTokenKind::Ne),
                (b'&', b'&') => Some(LexTokenKind::AndAnd),
                (b'|', b'|') => Some(LexTokenKind::OrOr),
                _ => None,
            };
            if let Some(kind) = two_char_kind {
                tokens.push(LexToken::new(kind, i, i + 2));
                i += 2;
                continue;
            }
        }

        // Single-character punctuation or invalid ASCII bytes
        let (kind, tok_err) = match b {
            b'#' => (LexTokenKind::Pound, false),
            b'!' => (LexTokenKind::Bang, false),
            b';' => (LexTokenKind::Semi, false),
            b',' => (LexTokenKind::Comma, false),
            b'=' => (LexTokenKind::Eq, false),
            b'<' => (LexTokenKind::Lt, false),
            b'>' => (LexTokenKind::Gt, false),
            b'&' | b'*' | b'-' => (LexTokenKind::PrefixPunct, false),
            b'.' | b':' | b'+' | b'/' | b'%' | b'^' | b'|' | b'?' | b'@' | b'$' | b'~' => {
                (LexTokenKind::Punct, false)
            }
            _ => (LexTokenKind::Invalid, true),
        };
        if tok_err {
            has_error = true;
            record_err_byte(&mut first_error_byte, i);
        }
        tokens.push(LexToken::with_err(kind, i, i + 1, tok_err));
        i += 1;
    }

    if !delim_stack.is_empty() {
        has_error = true;
        for &(_, open_idx, open_byte) in &delim_stack {
            tokens[open_idx].has_error = true;
            record_err_byte(&mut first_error_byte, open_byte);
        }
    }

    LexOutput {
        tokens,
        has_error,
        first_error_byte,
    }
}

fn try_lex_prefixed_literal(source: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let b = bytes[start];
    if b != b'b' && b != b'c' {
        return None;
    }
    if start + 1 < len && bytes[start + 1] == b'"' {
        return Some(lex_quoted_string(bytes, start + 1));
    }
    if start + 1 < len && bytes[start + 1] == b'r' {
        if let Some(raw_res) = try_lex_raw_string(bytes, start + 2) {
            return Some(raw_res);
        }
    }
    if b == b'b' && start + 1 < len && bytes[start + 1] == b'\'' {
        return Some(lex_byte_char(source, start));
    }
    None
}

fn try_lex_raw_ident(source: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = source.as_bytes();
    if start + 2 >= bytes.len() || bytes[start + 1] != b'#' {
        return None;
    }
    let ch = char_at(source, start + 2).filter(|&c| is_ident_start(c))?;
    let end = consume_ident(source, start + 2 + ch.len_utf8());
    let raw_name = &source[start + 2..end];
    let forbidden = matches!(raw_name, "_" | "crate" | "self" | "super" | "Self");
    Some((end, forbidden))
}

fn detect_leading_shebang(source: &str) -> Option<usize> {
    if !source.starts_with("#!") {
        return None;
    }
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut p = 2usize;
    while p < len {
        let b = bytes[p];
        if b.is_ascii_whitespace() {
            p += 1;
            continue;
        }
        if b == b'/' && p + 1 < len && bytes[p + 1] == b'/' {
            p += 2;
            while p < len && bytes[p] != b'\n' {
                p += 1;
            }
            continue;
        }
        if b == b'/' && p + 1 < len && bytes[p + 1] == b'*' {
            let mut depth = 1usize;
            p += 2;
            while p < len && depth > 0 {
                if bytes[p] == b'/' && p + 1 < len && bytes[p + 1] == b'*' {
                    depth += 1;
                    p += 2;
                } else if bytes[p] == b'*' && p + 1 < len && bytes[p + 1] == b'/' {
                    depth -= 1;
                    p += 2;
                } else {
                    p += 1;
                }
            }
            continue;
        }
        if !b.is_ascii() {
            if let Some(ch) = char_at(source, p).filter(|c| c.is_whitespace()) {
                p += ch.len_utf8();
                continue;
            }
        }
        break;
    }
    if p < len && bytes[p] == b'[' {
        return None;
    }
    let line_end = source.find('\n').unwrap_or(len);
    Some(source[..line_end].trim_end_matches('\r').len())
}

fn utf8_char_width(first_byte: u8) -> usize {
    if first_byte < 0x80 {
        1
    } else if first_byte < 0xE0 {
        2
    } else if first_byte < 0xF0 {
        3
    } else {
        4
    }
}

fn lex_quoted_string(bytes: &[u8], quote_idx: usize) -> (usize, bool) {
    let len = bytes.len();
    let mut p = quote_idx + 1;
    while p < len {
        match bytes[p] {
            b'\\' => {
                if p + 1 >= len {
                    return (len, true);
                }
                let step = utf8_char_width(bytes[p + 1]).min(len - (p + 1));
                p += 1 + step;
            }
            b'"' => return (p + 1, false),
            _ => p += 1,
        }
    }
    (len, true)
}

fn try_lex_raw_string(bytes: &[u8], after_r: usize) -> Option<(usize, bool)> {
    let len = bytes.len();
    let mut p = after_r;
    let mut hashes = 0usize;
    while p < len && bytes[p] == b'#' {
        hashes += 1;
        p += 1;
    }
    if p >= len || bytes[p] != b'"' {
        return None;
    }
    let too_many_hashes = hashes >= 256;
    p += 1;
    while p < len {
        if bytes[p] == b'"'
            && p + 1 + hashes <= len
            && bytes[p + 1..p + 1 + hashes].iter().all(|&b| b == b'#')
        {
            return Some((p + 1 + hashes, too_many_hashes));
        }
        p += 1;
    }
    Some((len, true))
}

fn lex_byte_char(source: &str, start: usize) -> (usize, bool) {
    // `source[start..]` begins with `b'`.
    let rest = &source[start + 2..];
    if rest.starts_with('\\') {
        let mut iter = rest.char_indices();
        let _ = iter.next();
        let Some((_, escaped)) = iter.next() else {
            return (source.len(), true);
        };
        if escaped == '\n' || escaped == '\r' {
            return (start + 3, true);
        }
        for (rel, ch) in iter {
            if ch == '\'' {
                return (start + 2 + rel + 1, false);
            }
            if ch == '\n' || ch == '\r' {
                return (start + 2 + rel, true);
            }
        }
        return (source.len(), true);
    }

    let mut iter = rest.char_indices();
    if let (Some((_, first_ch)), Some((rel, '\''))) = (iter.next(), iter.next()) {
        if !matches!(first_ch, '\'' | '\n' | '\r') {
            return (start + 2 + rel + 1, !first_ch.is_ascii());
        }
    }

    let fallback_end = match rest.find(['\'', '\n', '\r']) {
        Some(rel) => {
            let stop = start + 2 + rel;
            if source.as_bytes()[stop] == b'\'' {
                stop + 1
            } else {
                stop
            }
        }
        None => source.len(),
    };
    (fallback_end.max(start + 2), true)
}

fn lex_char_or_lifetime(source: &str, start: usize) -> (LexTokenKind, usize, bool) {
    // `source[start..]` begins with `'`.
    let rest = &source[start + 1..];

    // 1. Escaped character literal: `'\n'`, `'\''`, `'\\'`, `'\x7f'`, `'\u{...}'`
    if rest.starts_with('\\') {
        let mut iter = rest.char_indices();
        let _ = iter.next();
        let Some((_, escaped)) = iter.next() else {
            return (LexTokenKind::Literal, source.len(), true);
        };
        if escaped == '\n' || escaped == '\r' {
            return (LexTokenKind::Literal, start + 2, true);
        }
        for (rel, ch) in iter {
            if ch == '\'' {
                return (LexTokenKind::Literal, start + 1 + rel + 1, false);
            }
            if ch == '\n' || ch == '\r' {
                return (LexTokenKind::Literal, start + 1 + rel, true);
            }
        }
        return (LexTokenKind::Literal, source.len(), true);
    }

    // 2. Single-character literal `'c'`
    let mut iter = rest.char_indices();
    if let (Some((_, first_ch)), Some((second_rel, '\''))) = (iter.next(), iter.next()) {
        if !matches!(first_ch, '\'' | '\\' | '\n' | '\r') {
            return (LexTokenKind::Literal, start + 1 + second_rel + 1, false);
        }
    }

    // 3. Raw lifetime `'r#ident`
    if rest.starts_with("r#") {
        if let Some(ch) = char_at(source, start + 3).filter(|&c| is_ident_start(c)) {
            let end = consume_ident(source, start + 3 + ch.len_utf8());
            if end < source.len() && source.as_bytes()[end] == b'\'' {
                return (LexTokenKind::Literal, end + 1, true);
            }
            let raw_name = &source[start + 3..end];
            let forbidden = matches!(raw_name, "_" | "crate" | "self" | "super" | "Self");
            return (LexTokenKind::Lifetime, end, forbidden);
        }
    }

    // 4. Standard lifetime `'a`, `'static`, `'_` (rejecting multi-char `'ab'`)
    if let Some(ch) = char_at(source, start + 1).filter(|&c| is_ident_start(c)) {
        let end = consume_ident(source, start + 1 + ch.len_utf8());
        if end < source.len() && source.as_bytes()[end] == b'\'' {
            return (LexTokenKind::Literal, end + 1, true);
        }
        return (LexTokenKind::Lifetime, end, false);
    }

    // 5. Malformed or unclosed character literal (e.g. `''`, `'123`, trailing `'`)
    if rest.starts_with('\'') {
        return (LexTokenKind::Literal, start + 2, true);
    }
    (LexTokenKind::Literal, start + 1, true)
}

fn lex_number(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let is_based = bytes[start] == b'0'
        && start + 1 < len
        && matches!(bytes[start + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O');
    let mut p = start + 1;
    while p < len {
        let b = bytes[p];
        if b.is_ascii_alphanumeric() || b == b'_' {
            if !is_based
                && matches!(b, b'e' | b'E')
                && p + 1 < len
                && matches!(bytes[p + 1], b'+' | b'-')
            {
                p += 2;
            } else {
                p += 1;
            }
        } else if b == b'.' && p + 1 < len && bytes[p + 1].is_ascii_digit() {
            p += 2;
        } else {
            break;
        }
    }
    p
}

fn char_at(source: &str, byte_idx: usize) -> Option<char> {
    source.get(byte_idx..)?.chars().next()
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic() || (!ch.is_ascii() && ch.is_alphabetic())
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_'
        || ch.is_ascii_alphanumeric()
        || (!ch.is_ascii()
            && (ch.is_alphanumeric()
                || matches!(ch, '\u{200C}' | '\u{200D}' | '\u{0300}'..='\u{036F}')))
}

fn consume_ident(source: &str, from: usize) -> usize {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut p = from;
    loop {
        while p < len && (bytes[p].is_ascii_alphanumeric() || bytes[p] == b'_') {
            p += 1;
        }
        if p < len && !bytes[p].is_ascii() {
            if let Some(ch) = char_at(source, p).filter(|&c| is_ident_continue(c)) {
                p += ch.len_utf8();
                continue;
            }
        }
        break;
    }
    p
}

fn token_subslice_for_node<'a>(tokens: &'a [LexToken], node: &AstNode) -> &'a [LexToken] {
    let lo = tokens.partition_point(|t| t.start < node.start_byte);
    let hi = tokens.partition_point(|t| t.end <= node.end_byte);
    if lo <= hi && hi <= tokens.len() {
        &tokens[lo..hi]
    } else {
        &[]
    }
}

// ---------------------------------------------------------------------------
// Iterative `syn` recursion-depth estimator
// ---------------------------------------------------------------------------

fn syn_recursion_depth(tokens: &[LexToken], source: &str) -> usize {
    let mut max_depth = 0usize;
    let mut delim_depth = 0usize;
    let mut saved_frames: Vec<(usize, usize, usize)> = Vec::new();
    let mut saved_angle_sum = 0usize;
    let mut angle_depth = 0usize;
    let mut path_chain = 0usize;
    let mut prefix_run = 0usize;
    let mut arrow_chain = 0usize;
    let mut assign_chain = 0usize;
    let mut else_if_stack: Vec<usize> = vec![0];
    let mut pending_brace_end: Option<usize> = None;
    let mut prev_else_at: Option<usize> = None;

    for (idx, tok) in tokens.iter().enumerate() {
        if matches!(
            tok.kind,
            LexTokenKind::Shebang | LexTokenKind::LineComment | LexTokenKind::BlockComment
        ) {
            continue;
        }

        if let Some(d) = pending_brace_end.take() {
            if is_kw_tok(tok, source, "else") {
                prev_else_at = Some(d);
            } else if let Some(slot) = else_if_stack.get_mut(d) {
                *slot = 0;
            }
        } else if let Some(d) = prev_else_at.take() {
            if is_kw_tok(tok, source, "if") {
                if d >= else_if_stack.len() {
                    else_if_stack.resize(d + 1, 0);
                }
                else_if_stack[d] += 1;
            } else if let Some(slot) = else_if_stack.get_mut(d) {
                *slot = 0;
            }
        }

        match tok.kind {
            LexTokenKind::OpenDelim(_) => {
                saved_frames.push((angle_depth, arrow_chain, assign_chain));
                saved_angle_sum += angle_depth;
                angle_depth = 0;
                arrow_chain = 0;
                assign_chain = 0;
                delim_depth += 1;
                if delim_depth >= else_if_stack.len() {
                    else_if_stack.resize(delim_depth + 1, 0);
                }
                else_if_stack[delim_depth] = 0;
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::CloseDelim(b) => {
                if b == b'}' {
                    if let Some(slot) = else_if_stack.get_mut(delim_depth) {
                        *slot = 0;
                    }
                }
                if let Some((prev_angle, prev_arrow, prev_assign)) = saved_frames.pop() {
                    saved_angle_sum = saved_angle_sum.saturating_sub(prev_angle);
                    angle_depth = prev_angle;
                    arrow_chain = prev_arrow;
                    assign_chain = prev_assign;
                } else {
                    angle_depth = 0;
                    arrow_chain = 0;
                    assign_chain = 0;
                }
                delim_depth = delim_depth.saturating_sub(1);
                if b == b'}' {
                    pending_brace_end = Some(delim_depth);
                }
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::ColonColon => {
                path_chain += 1;
                prefix_run = 0;
            }
            LexTokenKind::Ident => {
                let text = &source[tok.start..tok.end];
                if !matches!(text, "mut" | "const" | "raw") || prefix_run == 0 {
                    prefix_run = 0;
                }
                if matches!(
                    text,
                    "let" | "if" | "while" | "for" | "match" | "return" | "break" | "continue"
                ) {
                    angle_depth = 0;
                }
            }
            LexTokenKind::RawIdent => {
                prefix_run = 0;
            }
            LexTokenKind::Lt => {
                let is_le = tokens
                    .get(idx + 1)
                    .is_some_and(|nxt| nxt.start == tok.end && nxt.kind == LexTokenKind::Eq);
                if is_le {
                    angle_depth = 0;
                } else {
                    angle_depth += 1;
                }
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::Gt => {
                let is_ge = tokens
                    .get(idx + 1)
                    .is_some_and(|nxt| nxt.start == tok.end && nxt.kind == LexTokenKind::Eq);
                if is_ge {
                    angle_depth = 0;
                } else {
                    angle_depth = angle_depth.saturating_sub(1);
                }
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::Bang | LexTokenKind::PrefixPunct => {
                prefix_run += 1;
                path_chain = 0;
            }
            LexTokenKind::AndAnd => {
                angle_depth = 0;
                prefix_run += 2;
                path_chain = 0;
            }
            LexTokenKind::ThinArrow => {
                arrow_chain += 1;
                angle_depth = 0;
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::Eq => {
                assign_chain += 1;
                angle_depth = 0;
                arrow_chain = 0;
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::Semi => {
                angle_depth = 0;
                path_chain = 0;
                prefix_run = 0;
                arrow_chain = 0;
                assign_chain = 0;
                if let Some(slot) = else_if_stack.get_mut(delim_depth) {
                    *slot = 0;
                }
            }
            LexTokenKind::Comma => {
                path_chain = 0;
                prefix_run = 0;
                arrow_chain = 0;
                assign_chain = 0;
            }
            LexTokenKind::FatArrow => {
                angle_depth = 0;
                path_chain = 0;
                prefix_run = 0;
                arrow_chain = 0;
                assign_chain = 0;
            }
            LexTokenKind::EqEq | LexTokenKind::Ne | LexTokenKind::OrOr => {
                angle_depth = 0;
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::Literal
            | LexTokenKind::Lifetime
            | LexTokenKind::Pound
            | LexTokenKind::Punct
            | LexTokenKind::Invalid => {
                path_chain = 0;
                prefix_run = 0;
            }
            LexTokenKind::Shebang | LexTokenKind::LineComment | LexTokenKind::BlockComment => {}
        }

        let cur_else_if = else_if_stack.get(delim_depth).copied().unwrap_or(0);
        let depth = delim_depth
            + saved_angle_sum
            + angle_depth
            + path_chain
            + prefix_run
            + arrow_chain
            + assign_chain
            + cur_else_if;
        if depth > max_depth {
            max_depth = depth;
        }
    }

    max_depth
}

fn is_kw_tok(tok: &LexToken, source: &str, kw: &str) -> bool {
    tok.kind == LexTokenKind::Ident && &source[tok.start..tok.end] == kw
}

// ---------------------------------------------------------------------------
// Bounded container & item partitioner + `syn` leaf validator
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContainerKind {
    Module,
    Impl,
    Trait,
    ForeignMod,
}

#[derive(Clone, Copy)]
struct ParseMode {
    validate_with_syn: bool,
    recurse_containers: bool,
}

struct PartitionedItem {
    ast: AstNode,
    tok_range: Range<usize>,
    has_lex_error: bool,
}

impl PartitionedItem {
    fn new(ast: AstNode, tok_range: Range<usize>, has_lex_error: bool) -> Self {
        Self {
            ast,
            tok_range,
            has_lex_error,
        }
    }
}

fn item_step(
    node: AstNode,
    tok_range: Range<usize>,
    has_lex_error: bool,
) -> (PartitionedItem, usize) {
    let next_idx = tok_range.end;
    (
        PartitionedItem::new(node, tok_range, has_lex_error),
        next_idx,
    )
}

struct PartitionCtx<'a> {
    source: &'a str,
    tokens: &'a [LexToken],
    line_index: &'a LineIndex,
    mode: ParseMode,
}

impl<'a> PartitionCtx<'a> {
    fn syn_safe_slice(&self, entry: &PartitionedItem, max_depth: usize) -> Option<&'a str> {
        if entry.has_lex_error || entry.ast.has_error {
            return None;
        }
        let slice = self.tokens.get(entry.tok_range.clone())?;
        if syn_recursion_depth(slice, self.source) > max_depth {
            return None;
        }
        self.source.get(entry.ast.start_byte..entry.ast.end_byte)
    }

    fn trivia_item(&self, kind: &str, idx: usize) -> PartitionedItem {
        let tok = self.tokens[idx];
        let node =
            self.line_index
                .make_node(kind, tok.start, tok.end, None, tok.has_error, Vec::new());
        PartitionedItem::new(node, idx..idx + 1, tok.has_error)
    }

    fn invalidate_dangling_attr(
        &self,
        slot: &mut Option<usize>,
        items: &mut [PartitionedItem],
        any_error: &mut bool,
    ) {
        if let Some(prev) = slot.take() {
            if self.mode.validate_with_syn {
                items[prev].ast.has_error = true;
                *any_error = true;
            }
        }
    }

    fn partition_container(
        &self,
        tok_range: Range<usize>,
        container: ContainerKind,
        depth: usize,
    ) -> (Vec<PartitionedItem>, bool) {
        if depth >= MAX_AST_WALK_DEPTH {
            return (Vec::new(), false);
        }

        let mut items: Vec<PartitionedItem> = Vec::new();
        let mut any_error = false;
        let mut trailing_outer_attr: Option<usize> = None;
        let mut idx = tok_range.start;

        while idx < tok_range.end {
            let tok = self.tokens[idx];
            match tok.kind {
                LexTokenKind::Shebang => {
                    items.push(self.trivia_item("shebang", idx));
                    any_error |= tok.has_error;
                    idx += 1;
                    continue;
                }
                LexTokenKind::LineComment => {
                    items.push(self.trivia_item("line_comment", idx));
                    any_error |= tok.has_error;
                    idx += 1;
                    continue;
                }
                LexTokenKind::BlockComment => {
                    items.push(self.trivia_item("block_comment", idx));
                    any_error |= tok.has_error;
                    idx += 1;
                    continue;
                }
                LexTokenKind::Pound => {
                    let (part, next_idx, is_outer) = self.scan_attribute_item(
                        idx,
                        tok_range.end,
                        &mut trailing_outer_attr,
                        &mut items,
                        &mut any_error,
                    );
                    any_error |= part.ast.has_error;
                    items.push(part);
                    if is_outer {
                        trailing_outer_attr = Some(items.len() - 1);
                    }
                    idx = next_idx;
                    continue;
                }
                LexTokenKind::Semi => {
                    self.invalidate_dangling_attr(
                        &mut trailing_outer_attr,
                        &mut items,
                        &mut any_error,
                    );
                    items.push(self.trivia_item("empty_statement", idx));
                    idx += 1;
                    continue;
                }
                _ => {}
            }

            trailing_outer_attr = None;
            let (part, next_idx) = self.scan_and_build_item(idx, tok_range.end, container, depth);
            any_error |= part.ast.has_error;
            items.push(part);
            idx = next_idx.max(idx + 1);
        }

        self.invalidate_dangling_attr(&mut trailing_outer_attr, &mut items, &mut any_error);
        (items, any_error)
    }

    fn scan_attribute_item(
        &self,
        idx: usize,
        limit_idx: usize,
        trailing_outer_attr: &mut Option<usize>,
        items: &mut [PartitionedItem],
        any_error: &mut bool,
    ) -> (PartitionedItem, usize, bool) {
        let tok = self.tokens[idx];
        let n1 = next_non_trivia(self.tokens, idx + 1, limit_idx);

        // Outer attribute `#[...]`
        if n1 < limit_idx && self.tokens[n1].kind == LexTokenKind::OpenDelim(b'[') {
            let Some(close_idx) = self.tokens[n1].matching_close.filter(|&c| c < limit_idx) else {
                let end_byte = range_end_byte(self.tokens, idx, limit_idx);
                let node = self.line_index.make_node(
                    "attribute_item",
                    tok.start,
                    end_byte,
                    None,
                    true,
                    Vec::new(),
                );
                return (
                    PartitionedItem::new(node, idx..limit_idx, true),
                    limit_idx,
                    false,
                );
            };
            let end_byte = self.tokens[close_idx].end;
            let lex_err = slice_has_lex_error(self.tokens, idx, close_idx + 1);
            let mut attr_err = lex_err;
            if !attr_err && self.mode.validate_with_syn {
                let attr_slice = &self.tokens[idx..close_idx + 1];
                let text = &self.source[tok.start..end_byte];
                if syn_recursion_depth(attr_slice, self.source) > MAX_SYN_BODY_DEPTH * 2
                    || syn::Attribute::parse_outer.parse_str(text).is_err()
                {
                    attr_err = true;
                }
            }
            let node = self.line_index.make_node(
                "attribute_item",
                tok.start,
                end_byte,
                None,
                attr_err,
                Vec::new(),
            );
            return (
                PartitionedItem::new(node, idx..close_idx + 1, lex_err),
                close_idx + 1,
                true,
            );
        }

        // Inner attribute `#![...]`
        if n1 < limit_idx && self.tokens[n1].kind == LexTokenKind::Bang {
            let n2 = next_non_trivia(self.tokens, n1 + 1, limit_idx);
            if n2 < limit_idx && self.tokens[n2].kind == LexTokenKind::OpenDelim(b'[') {
                self.invalidate_dangling_attr(trailing_outer_attr, items, any_error);
                let Some(close_idx) = self.tokens[n2].matching_close.filter(|&c| c < limit_idx)
                else {
                    let end_byte = range_end_byte(self.tokens, idx, limit_idx);
                    let node = self.line_index.make_node(
                        "inner_attribute_item",
                        tok.start,
                        end_byte,
                        None,
                        true,
                        Vec::new(),
                    );
                    return (
                        PartitionedItem::new(node, idx..limit_idx, true),
                        limit_idx,
                        false,
                    );
                };
                let end_byte = self.tokens[close_idx].end;
                let lex_err = slice_has_lex_error(self.tokens, idx, close_idx + 1);
                let mut attr_err = lex_err;
                if !attr_err && self.mode.validate_with_syn {
                    let attr_slice = &self.tokens[idx..close_idx + 1];
                    let text = &self.source[tok.start..end_byte];
                    if syn_recursion_depth(attr_slice, self.source) > MAX_SYN_BODY_DEPTH * 2
                        || syn::Attribute::parse_inner.parse_str(text).is_err()
                    {
                        attr_err = true;
                    }
                }
                let node = self.line_index.make_node(
                    "inner_attribute_item",
                    tok.start,
                    end_byte,
                    None,
                    attr_err,
                    Vec::new(),
                );
                return (
                    PartitionedItem::new(node, idx..close_idx + 1, lex_err),
                    close_idx + 1,
                    false,
                );
            }
        }

        // Malformed `#` construct.
        let (next_idx, _) = scan_to_semi(self.tokens, idx + 1, limit_idx);
        let next_idx = next_idx.max(idx + 1);
        let end_byte = range_end_byte(self.tokens, idx, next_idx);
        let node = self.line_index.make_node(
            "attribute_item",
            tok.start,
            end_byte,
            None,
            true,
            Vec::new(),
        );
        (
            PartitionedItem::new(node, idx..next_idx, true),
            next_idx,
            false,
        )
    }

    fn scan_and_build_item(
        &self,
        start_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
        depth: usize,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;

        // Stray closing delimiter at item start.
        if matches!(self.tokens[start_idx].kind, LexTokenKind::CloseDelim(_)) {
            let node = self.line_index.make_node(
                "expression_statement",
                start_byte,
                self.tokens[start_idx].end,
                None,
                true,
                Vec::new(),
            );
            return (
                PartitionedItem::new(node, start_idx..start_idx + 1, true),
                start_idx + 1,
            );
        }

        // 1. Advance past optional visibility (`pub` / `pub(...)`) and item modifiers.
        let mut cur = self.skip_visibility(start_idx, limit_idx);
        let mut extern_foreign_brace: Option<usize> = None;
        let mut is_extern_crate = false;

        while let Some(kw) = kw_at(self.source, self.tokens, cur, limit_idx) {
            let nxt = next_non_trivia(self.tokens, cur + 1, limit_idx);
            let nxt_kw = kw_at(self.source, self.tokens, nxt, limit_idx);
            match kw {
                "default"
                    if matches!(
                        nxt_kw,
                        Some("fn" | "const" | "async" | "unsafe" | "extern" | "type" | "impl")
                    ) =>
                {
                    cur = nxt;
                }
                "const" if matches!(nxt_kw, Some("fn" | "async" | "unsafe" | "extern")) => {
                    cur = nxt;
                }
                "async" if matches!(nxt_kw, Some("fn" | "unsafe" | "extern")) => {
                    cur = nxt;
                }
                "unsafe"
                    if matches!(
                        nxt_kw,
                        Some("fn" | "async" | "extern" | "trait" | "impl" | "auto")
                    ) =>
                {
                    cur = nxt;
                }
                "safe" if matches!(nxt_kw, Some("fn" | "static" | "extern")) => {
                    cur = nxt;
                }
                "auto" if nxt_kw == Some("trait") => {
                    cur = nxt;
                }
                "extern" => {
                    if nxt_kw == Some("crate") {
                        is_extern_crate = true;
                        cur = nxt;
                        break;
                    }
                    let has_abi = is_string_literal_at(self.source, self.tokens, nxt, limit_idx);
                    let after_abi = if has_abi {
                        next_non_trivia(self.tokens, nxt + 1, limit_idx)
                    } else {
                        nxt
                    };
                    if kw_at(self.source, self.tokens, after_abi, limit_idx) == Some("fn") {
                        cur = after_abi;
                        break;
                    }
                    if after_abi < limit_idx
                        && self.tokens[after_abi].kind == LexTokenKind::OpenDelim(b'{')
                    {
                        extern_foreign_brace = Some(after_abi);
                    }
                    break;
                }
                _ => break,
            }
        }

        // 2. Dispatch on classified declaration kind.
        if is_extern_crate {
            let name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
            let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
            return self.finish_semi_leaf(
                "extern_crate_declaration",
                label,
                start_idx,
                cur + 1,
                limit_idx,
                container,
            );
        }

        if let Some(brace_idx) = extern_foreign_brace {
            return self.finish_container_item(
                "foreign_mod_item",
                None,
                start_idx,
                brace_idx,
                limit_idx,
                ContainerKind::ForeignMod,
                container,
                depth,
            );
        }

        match kw_at(self.source, self.tokens, cur, limit_idx) {
            Some("fn") => return self.scan_fn_item(start_idx, cur, limit_idx, container),
            Some("mod") => return self.scan_mod_item(start_idx, cur, limit_idx, container, depth),
            Some("impl") => {
                return self.scan_impl_item(start_idx, cur, limit_idx, container, depth)
            }
            Some("trait") => {
                return self.scan_trait_item(start_idx, cur, limit_idx, container, depth);
            }
            Some("struct") => {
                let name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
                let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
                let scan_from = if label.is_some() {
                    name_idx + 1
                } else {
                    cur + 1
                };
                return self.finish_type_decl_leaf(
                    "struct_item",
                    label,
                    start_idx,
                    scan_from,
                    limit_idx,
                    true,
                    container,
                );
            }
            Some("enum") => {
                let name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
                let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
                let scan_from = if label.is_some() {
                    name_idx + 1
                } else {
                    cur + 1
                };
                return self.finish_type_decl_leaf(
                    "enum_item",
                    label,
                    start_idx,
                    scan_from,
                    limit_idx,
                    false,
                    container,
                );
            }
            Some("union") => {
                let name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
                if let Some(label) = ident_label_at(self.source, self.tokens, name_idx, limit_idx) {
                    return self.finish_type_decl_leaf(
                        "union_item",
                        Some(label),
                        start_idx,
                        name_idx + 1,
                        limit_idx,
                        false,
                        container,
                    );
                }
            }
            Some("type") => return self.scan_type_item(start_idx, cur, limit_idx, container),
            Some("const") => {
                let name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
                let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
                return self.finish_semi_leaf(
                    "const_item",
                    label,
                    start_idx,
                    cur + 1,
                    limit_idx,
                    container,
                );
            }
            Some("static") => {
                let mut name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
                if kw_at(self.source, self.tokens, name_idx, limit_idx) == Some("mut") {
                    name_idx = next_non_trivia(self.tokens, name_idx + 1, limit_idx);
                }
                let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
                return self.finish_semi_leaf(
                    "static_item",
                    label,
                    start_idx,
                    cur + 1,
                    limit_idx,
                    container,
                );
            }
            Some("use") => {
                return self.finish_semi_leaf(
                    "use_declaration",
                    None,
                    start_idx,
                    cur + 1,
                    limit_idx,
                    container,
                );
            }
            Some("let") => {
                return self.finish_semi_leaf(
                    "let_declaration",
                    None,
                    start_idx,
                    cur + 1,
                    limit_idx,
                    container,
                );
            }
            Some("macro_rules") if cur == start_idx => {
                if let Some(res) = self.try_scan_macro_rules(start_idx, limit_idx, container) {
                    return res;
                }
            }
            Some("macro") => {
                let name_idx = next_non_trivia(self.tokens, cur + 1, limit_idx);
                if let Some(label) = ident_label_at(self.source, self.tokens, name_idx, limit_idx) {
                    return self.finish_type_decl_leaf(
                        "macro_definition",
                        Some(label),
                        start_idx,
                        name_idx + 1,
                        limit_idx,
                        false,
                        container,
                    );
                }
            }
            _ => {}
        }

        // Macro invocation: `[::] ident (:: ident)* ! ( '(' | '[' | '{' )`
        if cur == start_idx {
            if let Some(res) = self.try_scan_macro_invocation(start_idx, limit_idx, container) {
                return res;
            }
        }

        // Fallback: expression statement or unrecognized syntax construct.
        self.finish_semi_leaf(
            "expression_statement",
            None,
            start_idx,
            start_idx,
            limit_idx,
            container,
        )
    }

    fn skip_visibility(&self, start_idx: usize, limit_idx: usize) -> usize {
        if kw_at(self.source, self.tokens, start_idx, limit_idx) != Some("pub") {
            return start_idx;
        }
        let after_pub = next_non_trivia(self.tokens, start_idx + 1, limit_idx);
        if after_pub >= limit_idx || self.tokens[after_pub].kind != LexTokenKind::OpenDelim(b'(') {
            return after_pub;
        }
        match self.tokens[after_pub]
            .matching_close
            .filter(|&c| c < limit_idx)
        {
            Some(close_idx) => next_non_trivia(self.tokens, close_idx + 1, limit_idx),
            None => after_pub,
        }
    }

    fn scan_fn_item(
        &self,
        start_idx: usize,
        fn_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        let name_idx = next_non_trivia(self.tokens, fn_idx + 1, limit_idx);
        let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
        let scan_from = if label.is_some() {
            name_idx + 1
        } else {
            fn_idx + 1
        };
        match scan_header_to_brace_or_semi(self.tokens, scan_from, limit_idx, true) {
            HeaderEnd::Brace(open_idx, close_idx) => {
                let end_idx = close_idx + 1;
                let end_byte = self.tokens[close_idx].end;
                let block_node = self.line_index.make_node(
                    "block",
                    self.tokens[open_idx].start,
                    end_byte,
                    None,
                    false,
                    Vec::new(),
                );
                let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
                let item_err =
                    self.leaf_has_error(lex_err, start_idx..end_idx, container, "function_item");
                let node = self.line_index.make_node(
                    "function_item",
                    start_byte,
                    end_byte,
                    label,
                    item_err,
                    vec![block_node],
                );
                item_step(node, start_idx..end_idx, lex_err)
            }
            HeaderEnd::Semi(semi_idx) => {
                let end_idx = semi_idx + 1;
                let end_byte = self.tokens[semi_idx].end;
                let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
                let item_err = self.leaf_has_error(
                    lex_err,
                    start_idx..end_idx,
                    container,
                    "function_signature_item",
                );
                let node = self.line_index.make_node(
                    "function_signature_item",
                    start_byte,
                    end_byte,
                    label,
                    item_err,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, lex_err)
            }
            HeaderEnd::UnclosedBrace(open_idx) => {
                let end_byte = range_end_byte(self.tokens, start_idx, limit_idx);
                let block_node = self.line_index.make_node(
                    "block",
                    self.tokens[open_idx].start,
                    end_byte,
                    None,
                    true,
                    Vec::new(),
                );
                let node = self.line_index.make_node(
                    "function_item",
                    start_byte,
                    end_byte,
                    label,
                    true,
                    vec![block_node],
                );
                item_step(node, start_idx..limit_idx, true)
            }
            HeaderEnd::Missing(end_idx) => {
                let end_idx = end_idx.max(start_idx + 1);
                let end_byte = range_end_byte(self.tokens, start_idx, end_idx);
                let node = self.line_index.make_node(
                    "function_item",
                    start_byte,
                    end_byte,
                    label,
                    true,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, true)
            }
        }
    }

    fn scan_mod_item(
        &self,
        start_idx: usize,
        mod_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
        depth: usize,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        let name_idx = next_non_trivia(self.tokens, mod_idx + 1, limit_idx);
        let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
        let after_name = if label.is_some() {
            next_non_trivia(self.tokens, name_idx + 1, limit_idx)
        } else {
            name_idx
        };

        if after_name < limit_idx && self.tokens[after_name].kind == LexTokenKind::Semi {
            let end_idx = after_name + 1;
            let end_byte = self.tokens[after_name].end;
            let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
            let item_err = self.leaf_has_error(lex_err, start_idx..end_idx, container, "mod_item");
            let node = self.line_index.make_node(
                "mod_item",
                start_byte,
                end_byte,
                label,
                item_err,
                Vec::new(),
            );
            return item_step(node, start_idx..end_idx, lex_err);
        }

        if after_name < limit_idx && self.tokens[after_name].kind == LexTokenKind::OpenDelim(b'{') {
            return self.finish_container_item(
                "mod_item",
                label,
                start_idx,
                after_name,
                limit_idx,
                ContainerKind::Module,
                container,
                depth,
            );
        }

        let (next_idx, _) = scan_to_semi(self.tokens, mod_idx + 1, limit_idx);
        let next_idx = next_idx.max(start_idx + 1);
        let end_byte = range_end_byte(self.tokens, start_idx, next_idx);
        let node =
            self.line_index
                .make_node("mod_item", start_byte, end_byte, label, true, Vec::new());
        item_step(node, start_idx..next_idx, true)
    }

    fn scan_impl_item(
        &self,
        start_idx: usize,
        impl_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
        depth: usize,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        match scan_header_to_brace_or_semi(self.tokens, impl_idx + 1, limit_idx, false) {
            HeaderEnd::Brace(open_idx, _) | HeaderEnd::UnclosedBrace(open_idx) => self
                .finish_container_item(
                    "impl_item",
                    None,
                    start_idx,
                    open_idx,
                    limit_idx,
                    ContainerKind::Impl,
                    container,
                    depth,
                ),
            HeaderEnd::Semi(semi_idx) => {
                let end_idx = semi_idx + 1;
                let end_byte = self.tokens[semi_idx].end;
                let node = self.line_index.make_node(
                    "impl_item",
                    start_byte,
                    end_byte,
                    None,
                    true,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, true)
            }
            HeaderEnd::Missing(end_idx) => {
                let end_idx = end_idx.max(start_idx + 1);
                let end_byte = range_end_byte(self.tokens, start_idx, end_idx);
                let node = self.line_index.make_node(
                    "impl_item",
                    start_byte,
                    end_byte,
                    None,
                    true,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, true)
            }
        }
    }

    fn scan_trait_item(
        &self,
        start_idx: usize,
        trait_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
        depth: usize,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        let name_idx = next_non_trivia(self.tokens, trait_idx + 1, limit_idx);
        let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
        let scan_from = if label.is_some() {
            name_idx + 1
        } else {
            trait_idx + 1
        };
        match scan_header_to_brace_or_semi(self.tokens, scan_from, limit_idx, true) {
            HeaderEnd::Brace(open_idx, _) | HeaderEnd::UnclosedBrace(open_idx) => self
                .finish_container_item(
                    "trait_item",
                    label,
                    start_idx,
                    open_idx,
                    limit_idx,
                    ContainerKind::Trait,
                    container,
                    depth,
                ),
            HeaderEnd::Semi(semi_idx) => {
                let end_idx = semi_idx + 1;
                let end_byte = self.tokens[semi_idx].end;
                let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
                let item_err =
                    self.leaf_has_error(lex_err, start_idx..end_idx, container, "trait_item");
                let node = self.line_index.make_node(
                    "trait_item",
                    start_byte,
                    end_byte,
                    label,
                    item_err,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, lex_err)
            }
            HeaderEnd::Missing(end_idx) => {
                let end_idx = end_idx.max(start_idx + 1);
                let end_byte = range_end_byte(self.tokens, start_idx, end_idx);
                let node = self.line_index.make_node(
                    "trait_item",
                    start_byte,
                    end_byte,
                    label,
                    true,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, true)
            }
        }
    }

    fn scan_type_item(
        &self,
        start_idx: usize,
        type_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        let name_idx = next_non_trivia(self.tokens, type_idx + 1, limit_idx);
        let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx);
        let (end_idx, scan_err) = scan_to_semi(self.tokens, type_idx + 1, limit_idx);
        let end_idx = end_idx.max(start_idx + 1);
        let kind = if matches!(container, ContainerKind::Trait | ContainerKind::Impl)
            && !has_top_level_eq(self.tokens, type_idx + 1, end_idx)
        {
            "associated_type"
        } else {
            "type_item"
        };
        let end_byte = range_end_byte(self.tokens, start_idx, end_idx);
        let lex_err = scan_err || slice_has_lex_error(self.tokens, start_idx, end_idx);
        let item_err = self.leaf_has_error(lex_err, start_idx..end_idx, container, kind);
        let node =
            self.line_index
                .make_node(kind, start_byte, end_byte, label, item_err, Vec::new());
        item_step(node, start_idx..end_idx, lex_err)
    }

    fn try_scan_macro_rules(
        &self,
        start_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
    ) -> Option<(PartitionedItem, usize)> {
        let bang_idx = next_non_trivia(self.tokens, start_idx + 1, limit_idx);
        if bang_idx >= limit_idx || self.tokens[bang_idx].kind != LexTokenKind::Bang {
            return None;
        }
        let name_idx = next_non_trivia(self.tokens, bang_idx + 1, limit_idx);
        let label = ident_label_at(self.source, self.tokens, name_idx, limit_idx)?;
        let delim_idx = next_non_trivia(self.tokens, name_idx + 1, limit_idx);
        let LexTokenKind::OpenDelim(d) = *self.tokens.get(delim_idx).map(|t| &t.kind)? else {
            return None;
        };
        let close_idx = self.tokens[delim_idx]
            .matching_close
            .filter(|&c| c < limit_idx)?;
        let mut end_idx = close_idx + 1;
        if d != b'{' {
            let after = next_non_trivia(self.tokens, end_idx, limit_idx);
            if after < limit_idx && self.tokens[after].kind == LexTokenKind::Semi {
                end_idx = after + 1;
            }
        }
        let start_byte = self.tokens[start_idx].start;
        let end_byte = self.tokens[end_idx - 1].end;
        let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
        let item_err =
            self.leaf_has_error(lex_err, start_idx..end_idx, container, "macro_definition");
        let node = self.line_index.make_node(
            "macro_definition",
            start_byte,
            end_byte,
            Some(label),
            item_err,
            Vec::new(),
        );
        Some(item_step(node, start_idx..end_idx, lex_err))
    }

    fn try_scan_macro_invocation(
        &self,
        start_idx: usize,
        limit_idx: usize,
        container: ContainerKind,
    ) -> Option<(PartitionedItem, usize)> {
        let (delim_idx, delim_byte) =
            try_scan_macro_invocation_delim(self.tokens, start_idx, limit_idx)?;
        let start_byte = self.tokens[start_idx].start;
        let Some(close_idx) = self.tokens[delim_idx]
            .matching_close
            .filter(|&c| c < limit_idx)
        else {
            let end_byte = range_end_byte(self.tokens, start_idx, limit_idx);
            let node = self.line_index.make_node(
                "macro_invocation",
                start_byte,
                end_byte,
                None,
                true,
                Vec::new(),
            );
            return Some(item_step(node, start_idx..limit_idx, true));
        };
        let mut end_idx = close_idx + 1;
        if delim_byte != b'{' {
            let after = next_non_trivia(self.tokens, end_idx, limit_idx);
            if after < limit_idx && self.tokens[after].kind == LexTokenKind::Semi {
                end_idx = after + 1;
            }
        }
        let end_byte = self.tokens[end_idx - 1].end;
        let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
        let item_err =
            self.leaf_has_error(lex_err, start_idx..end_idx, container, "macro_invocation");
        let node = self.line_index.make_node(
            "macro_invocation",
            start_byte,
            end_byte,
            None,
            item_err,
            Vec::new(),
        );
        Some(item_step(node, start_idx..end_idx, lex_err))
    }

    fn finish_semi_leaf(
        &self,
        kind: &str,
        label: Option<String>,
        start_idx: usize,
        scan_from: usize,
        limit_idx: usize,
        container: ContainerKind,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        let (end_idx, scan_err) = scan_to_semi(self.tokens, scan_from, limit_idx);
        let end_idx = end_idx.max(start_idx + 1);
        let end_byte = range_end_byte(self.tokens, start_idx, end_idx);
        let lex_err = scan_err || slice_has_lex_error(self.tokens, start_idx, end_idx);
        let item_err = self.leaf_has_error(lex_err, start_idx..end_idx, container, kind);
        let node =
            self.line_index
                .make_node(kind, start_byte, end_byte, label, item_err, Vec::new());
        item_step(node, start_idx..end_idx, lex_err)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_type_decl_leaf(
        &self,
        kind: &str,
        label: Option<String>,
        start_idx: usize,
        scan_from: usize,
        limit_idx: usize,
        allow_semi: bool,
        container: ContainerKind,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        match scan_header_to_brace_or_semi(self.tokens, scan_from, limit_idx, allow_semi) {
            HeaderEnd::Brace(_, last_idx) | HeaderEnd::Semi(last_idx) => {
                let end_idx = last_idx + 1;
                let end_byte = self.tokens[last_idx].end;
                let lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
                let item_err = self.leaf_has_error(lex_err, start_idx..end_idx, container, kind);
                let node = self.line_index.make_node(
                    kind,
                    start_byte,
                    end_byte,
                    label,
                    item_err,
                    Vec::new(),
                );
                item_step(node, start_idx..end_idx, lex_err)
            }
            HeaderEnd::UnclosedBrace(_) => {
                let end_byte = range_end_byte(self.tokens, start_idx, limit_idx);
                let node =
                    self.line_index
                        .make_node(kind, start_byte, end_byte, label, true, Vec::new());
                item_step(node, start_idx..limit_idx, true)
            }
            HeaderEnd::Missing(end_idx) => {
                let end_idx = end_idx.max(start_idx + 1);
                let end_byte = range_end_byte(self.tokens, start_idx, end_idx);
                let node =
                    self.line_index
                        .make_node(kind, start_byte, end_byte, label, true, Vec::new());
                item_step(node, start_idx..end_idx, true)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_container_item(
        &self,
        kind: &str,
        label: Option<String>,
        start_idx: usize,
        open_brace_idx: usize,
        limit_idx: usize,
        inner_container: ContainerKind,
        outer_container: ContainerKind,
        depth: usize,
    ) -> (PartitionedItem, usize) {
        let start_byte = self.tokens[start_idx].start;
        let brace_start_byte = self.tokens[open_brace_idx].start;
        let header_lex_err = slice_has_lex_error(self.tokens, start_idx, open_brace_idx);
        let header_syn_err = self.mode.validate_with_syn
            && (header_lex_err
                || outer_container != ContainerKind::Module
                || !validate_container_header_with_syn(
                    self.source,
                    &self.tokens[start_idx..open_brace_idx],
                    start_byte,
                    brace_start_byte,
                ));

        let Some(close_idx) = self.tokens[open_brace_idx]
            .matching_close
            .filter(|&c| c < limit_idx)
        else {
            let end_byte = range_end_byte(self.tokens, start_idx, limit_idx);
            let children = if self.mode.recurse_containers && depth + 1 < MAX_AST_WALK_DEPTH {
                let (inner_items, _) = self.partition_container(
                    (open_brace_idx + 1)..limit_idx,
                    inner_container,
                    depth + 2,
                );
                let inner_children = inner_items.into_iter().map(|p| p.ast).collect();
                vec![self.line_index.make_node(
                    "declaration_list",
                    brace_start_byte,
                    end_byte,
                    None,
                    true,
                    inner_children,
                )]
            } else {
                Vec::new()
            };
            let node = self
                .line_index
                .make_node(kind, start_byte, end_byte, label, true, children);
            return item_step(node, start_idx..limit_idx, true);
        };

        let end_idx = close_idx + 1;
        let end_byte = self.tokens[close_idx].end;
        let full_lex_err = slice_has_lex_error(self.tokens, start_idx, end_idx);
        let decl_list = if self.mode.recurse_containers && depth + 1 < MAX_AST_WALK_DEPTH {
            let (inner_items, inner_err) = self.partition_container(
                (open_brace_idx + 1)..close_idx,
                inner_container,
                depth + 2,
            );
            let inner_children = inner_items.into_iter().map(|p| p.ast).collect();
            self.line_index.make_node(
                "declaration_list",
                brace_start_byte,
                end_byte,
                None,
                inner_err,
                inner_children,
            )
        } else {
            self.line_index.make_node(
                "declaration_list",
                brace_start_byte,
                end_byte,
                None,
                false,
                Vec::new(),
            )
        };
        let has_error = header_lex_err || header_syn_err || decl_list.has_error;
        let node = self.line_index.make_node(
            kind,
            start_byte,
            end_byte,
            label,
            has_error,
            vec![decl_list],
        );
        item_step(node, start_idx..end_idx, full_lex_err)
    }

    fn leaf_has_error(
        &self,
        lex_err: bool,
        tok_range: Range<usize>,
        container: ContainerKind,
        kind: &str,
    ) -> bool {
        if lex_err {
            return true;
        }
        if !self.mode.validate_with_syn {
            return false;
        }
        let start_byte = self.tokens[tok_range.start].start;
        let end_byte = range_end_byte(self.tokens, tok_range.start, tok_range.end);
        !validate_leaf_with_syn(
            self.source,
            &self.tokens[tok_range],
            start_byte,
            end_byte,
            container,
            kind,
        )
    }
}

fn next_non_trivia(tokens: &[LexToken], mut idx: usize, limit: usize) -> usize {
    while idx < limit {
        if !matches!(
            tokens[idx].kind,
            LexTokenKind::Shebang | LexTokenKind::LineComment | LexTokenKind::BlockComment
        ) {
            break;
        }
        idx += 1;
    }
    idx
}

fn slice_has_lex_error(tokens: &[LexToken], start: usize, end: usize) -> bool {
    tokens[start..end].iter().any(|tok| {
        tok.has_error
            || (matches!(tok.kind, LexTokenKind::OpenDelim(_))
                && tok.matching_close.is_none_or(|c| c >= end))
    })
}

fn range_end_byte(tokens: &[LexToken], start: usize, end: usize) -> usize {
    if end > start {
        tokens[end - 1].end
    } else {
        tokens[start].end
    }
}

fn is_ident_at(tokens: &[LexToken], idx: usize, limit: usize) -> bool {
    idx < limit
        && matches!(
            tokens[idx].kind,
            LexTokenKind::Ident | LexTokenKind::RawIdent
        )
}

fn ident_label_at(source: &str, tokens: &[LexToken], idx: usize, limit: usize) -> Option<String> {
    if is_ident_at(tokens, idx, limit) {
        Some(source[tokens[idx].start..tokens[idx].end].to_string())
    } else {
        None
    }
}

fn kw_at<'a>(source: &'a str, tokens: &[LexToken], idx: usize, limit: usize) -> Option<&'a str> {
    if idx < limit && tokens[idx].kind == LexTokenKind::Ident {
        Some(&source[tokens[idx].start..tokens[idx].end])
    } else {
        None
    }
}

fn is_string_literal_at(source: &str, tokens: &[LexToken], idx: usize, limit: usize) -> bool {
    if idx >= limit || tokens[idx].kind != LexTokenKind::Literal {
        return false;
    }
    let text = &source[tokens[idx].start..tokens[idx].end];
    text.starts_with('"') || text.starts_with("r\"") || text.starts_with("r#")
}

fn try_scan_macro_invocation_delim(
    tokens: &[LexToken],
    start_idx: usize,
    limit_idx: usize,
) -> Option<(usize, u8)> {
    let mut p = start_idx;
    if p < limit_idx && tokens[p].kind == LexTokenKind::ColonColon {
        p = next_non_trivia(tokens, p + 1, limit_idx);
    }
    if !is_ident_at(tokens, p, limit_idx) {
        return None;
    }
    p = next_non_trivia(tokens, p + 1, limit_idx);
    while p < limit_idx && tokens[p].kind == LexTokenKind::ColonColon {
        p = next_non_trivia(tokens, p + 1, limit_idx);
        if !is_ident_at(tokens, p, limit_idx) {
            return None;
        }
        p = next_non_trivia(tokens, p + 1, limit_idx);
    }
    if p >= limit_idx || tokens[p].kind != LexTokenKind::Bang {
        return None;
    }
    let delim_idx = next_non_trivia(tokens, p + 1, limit_idx);
    match tokens.get(delim_idx).map(|t| t.kind) {
        Some(LexTokenKind::OpenDelim(d)) => Some((delim_idx, d)),
        _ => None,
    }
}

fn has_top_level_eq(tokens: &[LexToken], from_idx: usize, limit_idx: usize) -> bool {
    let mut i = from_idx;
    let mut angle_depth = 0usize;
    while i < limit_idx {
        match tokens[i].kind {
            LexTokenKind::Lt => {
                angle_depth += 1;
                i += 1;
            }
            LexTokenKind::Gt => {
                angle_depth = angle_depth.saturating_sub(1);
                i += 1;
            }
            LexTokenKind::Eq if angle_depth == 0 => return true,
            LexTokenKind::Semi if angle_depth == 0 => return false,
            LexTokenKind::OpenDelim(_) => match tokens[i].matching_close {
                Some(close) if close < limit_idx => i = close + 1,
                _ => return false,
            },
            _ => i += 1,
        }
    }
    false
}

enum HeaderEnd {
    Brace(usize, usize),
    UnclosedBrace(usize),
    Semi(usize),
    Missing(usize),
}

fn scan_header_to_brace_or_semi(
    tokens: &[LexToken],
    from_idx: usize,
    limit_idx: usize,
    allow_semi: bool,
) -> HeaderEnd {
    let mut i = from_idx;
    let mut angle_depth = 0usize;
    while i < limit_idx {
        match tokens[i].kind {
            LexTokenKind::Lt => {
                angle_depth += 1;
                i += 1;
            }
            LexTokenKind::Gt => {
                angle_depth = angle_depth.saturating_sub(1);
                i += 1;
            }
            LexTokenKind::Semi if angle_depth == 0 && allow_semi => {
                return HeaderEnd::Semi(i);
            }
            LexTokenKind::Semi if angle_depth == 0 => {
                return HeaderEnd::Missing(i + 1);
            }
            LexTokenKind::OpenDelim(b'{') if angle_depth == 0 => {
                return match tokens[i].matching_close {
                    Some(close_idx) if close_idx < limit_idx => HeaderEnd::Brace(i, close_idx),
                    _ => HeaderEnd::UnclosedBrace(i),
                };
            }
            LexTokenKind::OpenDelim(_) => match tokens[i].matching_close {
                Some(close_idx) if close_idx < limit_idx => {
                    i = close_idx + 1;
                }
                _ => return HeaderEnd::Missing(limit_idx),
            },
            LexTokenKind::CloseDelim(_) => {
                return HeaderEnd::Missing(i + 1);
            }
            _ => i += 1,
        }
    }
    HeaderEnd::Missing(limit_idx)
}

fn scan_to_semi(tokens: &[LexToken], from_idx: usize, limit_idx: usize) -> (usize, bool) {
    let mut i = from_idx;
    while i < limit_idx {
        match tokens[i].kind {
            LexTokenKind::Semi => return (i + 1, false),
            LexTokenKind::OpenDelim(_) => match tokens[i].matching_close {
                Some(close_idx) if close_idx < limit_idx => i = close_idx + 1,
                _ => return (limit_idx, true),
            },
            LexTokenKind::CloseDelim(_) => return (i + 1, true),
            _ => i += 1,
        }
    }
    (limit_idx, true)
}

fn validate_container_header_with_syn(
    source: &str,
    header_tokens: &[LexToken],
    start_byte: usize,
    brace_start_byte: usize,
) -> bool {
    if syn_recursion_depth(header_tokens, source) > MAX_SYN_BODY_DEPTH * 2 {
        return false;
    }
    let Some(header_text) = source.get(start_byte..brace_start_byte) else {
        return false;
    };
    let synthetic = format!("{header_text} {{}}");
    syn::parse_str::<syn::Item>(&synthetic).is_ok()
        || syn::parse_file(&synthetic).is_ok_and(|f| f.items.len() == 1)
}

fn validate_leaf_with_syn(
    source: &str,
    item_tokens: &[LexToken],
    start_byte: usize,
    end_byte: usize,
    container: ContainerKind,
    kind: &str,
) -> bool {
    if syn_recursion_depth(item_tokens, source) > MAX_SYN_BODY_DEPTH * 2 {
        return false;
    }
    let Some(text) = source.get(start_byte..end_byte) else {
        return false;
    };
    if kind == "macro_definition" {
        return syn::parse_str::<syn::Item>(text).is_ok()
            || syn::parse_file(text).is_ok_and(|f| f.items.len() == 1);
    }
    match container {
        ContainerKind::Module => {
            if kind == "let_declaration" {
                return syn::parse_str::<syn::Stmt>(text).is_ok();
            }
            syn::parse_str::<syn::Item>(text).is_ok()
                || syn::parse_file(text).is_ok_and(|f| f.items.len() == 1)
        }
        ContainerKind::Impl => {
            syn::parse_str::<syn::ImplItem>(text).is_ok()
                || syn::parse_file(&format!("impl __SwCheck {{ {text} }}")).is_ok()
        }
        ContainerKind::Trait => {
            syn::parse_str::<syn::TraitItem>(text).is_ok()
                || syn::parse_file(&format!("trait __SwCheck {{ {text} }}")).is_ok()
        }
        ContainerKind::ForeignMod => {
            syn::parse_str::<syn::ForeignItem>(text).is_ok()
                || syn::parse_file(&format!("extern \"C\" {{ {text} }}")).is_ok()
        }
    }
}
