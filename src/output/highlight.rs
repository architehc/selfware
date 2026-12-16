//! Syntax highlighting for fenced code blocks in text-mode and TUI answers.
//!
//! Pure-Rust, zero-dependency stateful line highlighter using a Base16-Ocean
//! RGB palette. Keeps cross-line lexical state (multi-line strings, raw
//! strings, block comments, HTML/Markdown comments, Ruby `=begin`/`=end`
//! blocks) directly inside [`CodeHighlighter`] / [`SpanHighlighter`], which
//! are `Send + Sync` with no background worker thread or regex engine.
//!
//! Only used for styled output (TTY + colour allowed) in text mode, and for
//! code blocks in the TUI Markdown renderer. Colours in text mode are 24-bit
//! when `COLORTERM` advertises truecolor, otherwise mapped to the xterm
//! 256-colour palette via [`ansi256`]. Tokens in the default foreground are
//! left uncoloured in text mode so they follow the terminal's own foreground.

const RESET: &str = "\x1b[0m";

/// An `(r, g, b)` colour tuple in the Base16-Ocean syntax palette.
pub(crate) type Rgb = (u8, u8, u8);

const COLOR_KEYWORD: Rgb = (180, 142, 173); // purple
const COLOR_STRING: Rgb = (163, 190, 140); // green
const COLOR_COMMENT: Rgb = (101, 115, 126); // muted grey
const COLOR_LITERAL: Rgb = (208, 135, 112); // orange (numbers, booleans, null/None)
const COLOR_TYPE: Rgb = (235, 203, 139); // gold (types, PascalCase, selectors)
const COLOR_SPECIAL: Rgb = (143, 161, 179); // blue (macros, attributes, keys, headings)

/// Language tags recognised by [`CodeHighlighter::for_language`].
#[allow(dead_code)]
pub(crate) const SUPPORTED_LANGUAGES: &[&str] = &[
    "rust",
    "rs",
    "python",
    "py",
    "python3",
    "py3",
    "js",
    "javascript",
    "ts",
    "typescript",
    "tsx",
    "jsx",
    "mjs",
    "cjs",
    "node",
    "json",
    "sh",
    "bash",
    "zsh",
    "shell",
    "console",
    "shellscript",
    "c",
    "cpp",
    "cc",
    "cxx",
    "h",
    "hpp",
    "go",
    "java",
    "yaml",
    "yml",
    "html",
    "xml",
    "css",
    "sql",
    "md",
    "markdown",
    "ruby",
    "rb",
    "kotlin",
    "kt",
    "swift",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    Python,
    JsTs,
    Json,
    Shell,
    CCpp,
    Go,
    Java,
    Yaml,
    HtmlXml,
    Css,
    Sql,
    Markdown,
    Ruby,
    Kotlin,
    Swift,
}

impl Language {
    fn from_tag(lang: &str) -> Option<Self> {
        let lower = lang.trim().to_ascii_lowercase();
        match lower.as_str() {
            "rust" | "rs" => Some(Self::Rust),
            "python" | "py" | "python3" | "py3" => Some(Self::Python),
            "js" | "javascript" | "ts" | "typescript" | "tsx" | "jsx" | "mjs" | "cjs" | "node" => {
                Some(Self::JsTs)
            }
            "json" => Some(Self::Json),
            "sh" | "bash" | "zsh" | "shell" | "console" | "shellscript" => Some(Self::Shell),
            "c" | "cpp" | "c++" | "cc" | "cxx" | "h" | "hpp" => Some(Self::CCpp),
            "go" | "golang" => Some(Self::Go),
            "java" => Some(Self::Java),
            "yaml" | "yml" => Some(Self::Yaml),
            "html" | "htm" | "xml" => Some(Self::HtmlXml),
            "css" => Some(Self::Css),
            "sql" => Some(Self::Sql),
            "md" | "markdown" => Some(Self::Markdown),
            "ruby" | "rb" => Some(Self::Ruby),
            "kotlin" | "kt" => Some(Self::Kotlin),
            "swift" => Some(Self::Swift),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockState {
    Normal,
    /// Inside `/* ... */`. `nested` is enabled for Rust, Kotlin, and Swift.
    BlockComment {
        depth: u16,
        nested: bool,
    },
    /// Inside `<!-- ... -->` (HTML, XML, Markdown).
    HtmlComment,
    /// Inside Ruby `=begin` ... `=end`.
    RubyPodComment,
    /// Inside `""" ... """`.
    TripleDoubleString {
        escapes: bool,
    },
    /// Inside `''' ... '''`.
    TripleSingleString,
    /// Inside `` ` ... ` `` (JS/TS template literal or Go raw string).
    BacktickString {
        escapes: bool,
    },
    /// Inside Rust raw string `r#"..."#` with `hashes` `#` delimiters.
    RustRawString {
        hashes: u8,
    },
    /// Inside an HTML/XML `<tag ...>` across lines.
    HtmlTag,
}

/// The language tag of a fence opening line: "```rust" → "rust",
/// "~~~ py title=x" → "py", "```{.python}" → "python"; `None` without one.
pub(crate) fn fence_language(fence_line: &str) -> Option<&str> {
    let rest = fence_line
        .trim_start()
        .trim_start_matches(['`', '~'])
        .trim_start();
    let token = rest
        .split(|c: char| c.is_whitespace() || c == ',' || c == '}')
        .next()?
        .trim_start_matches('{')
        .trim_start_matches('.');
    (!token.is_empty()).then_some(token)
}

/// Whether the terminal advertises 24-bit colour.
pub(crate) fn truecolor_from(colorterm: Option<&str>) -> bool {
    colorterm.is_some_and(|v| {
        let v = v.to_ascii_lowercase();
        v.contains("truecolor") || v.contains("24bit")
    })
}

/// Nearest xterm 256-colour index for an RGB colour (6×6×6 cube or the
/// grey ramp, whichever is closer).
pub(crate) fn ansi256(r: u8, g: u8, b: u8) -> u8 {
    fn cube(v: u8) -> u8 {
        if v < 48 {
            0
        } else if v < 115 {
            1
        } else {
            (v - 35) / 40
        }
    }
    const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let (cr, cg, cb) = (cube(r), cube(g), cube(b));
    let cube_rgb = (
        LEVELS[cr as usize],
        LEVELS[cg as usize],
        LEVELS[cb as usize],
    );
    let avg = (r as i32 + g as i32 + b as i32) / 3;
    let grey_idx = if avg > 238 { 23 } else { (avg - 3).max(0) / 10 };
    let grey = 8 + grey_idx * 10;
    let dist = |(x, y, z): (i32, i32, i32)| {
        (x - r as i32).pow(2) + (y - g as i32).pow(2) + (z - b as i32).pow(2)
    };
    if dist((grey, grey, grey)) < dist(cube_rgb) {
        (232 + grey_idx) as u8
    } else {
        16 + 36 * cr + 6 * cg + cb
    }
}

fn fg_code((r, g, b): Rgb, truecolor: bool) -> String {
    if truecolor {
        format!("\x1b[38;2;{r};{g};{b}m")
    } else {
        format!("\x1b[38;5;{}m", ansi256(r, g, b))
    }
}

/// Stateful RGB span highlighter for one fenced code block.
#[derive(Debug, Clone)]
pub(crate) struct SpanHighlighter {
    lang: Language,
    state: BlockState,
}

impl SpanHighlighter {
    /// Construct a span highlighter for `lang`, or `None` when `lang` is not
    /// among the supported grammars.
    pub(crate) fn for_language(lang: &str) -> Option<Self> {
        Some(Self {
            lang: Language::from_tag(lang)?,
            state: BlockState::Normal,
        })
    }

    /// Highlight one line (without trailing newline) into contiguous
    /// `(Option<Rgb>, &str)` slices whose concatenation equals `line`.
    pub(crate) fn line<'a>(&mut self, line: &'a str) -> Vec<(Option<Rgb>, &'a str)> {
        let mut builder = SpanBuilder::new();
        match self.lang {
            Language::HtmlXml => self.scan_html_xml(line, &mut builder),
            Language::Markdown => self.scan_markdown(line, &mut builder),
            Language::Yaml => self.scan_yaml(line, &mut builder),
            Language::Css => self.scan_css(line, &mut builder),
            Language::Json => self.scan_json(line, &mut builder),
            _ => self.scan_code(line, &mut builder),
        }
        builder.into_slices(line)
    }
}

/// Highlight all lines of `code` for `lang` into RGB-annotated spans.
///
/// When `lang` has no supported grammar, each line is returned as a single
/// uncoloured `(None, line)` span so callers can apply their default code
/// foreground.
#[allow(dead_code)]
pub(crate) fn highlight_code_lines_rgb(lang: &str, code: &str) -> Vec<Vec<(Option<Rgb>, String)>> {
    let resolved = fence_language(lang).unwrap_or(lang);
    let mut hl = SpanHighlighter::for_language(resolved);
    code.lines()
        .map(|line| match hl.as_mut() {
            Some(h) => h
                .line(line)
                .into_iter()
                .map(|(rgb, text)| (rgb, text.to_string()))
                .collect(),
            None => {
                if line.is_empty() {
                    Vec::new()
                } else {
                    vec![(None, line.to_string())]
                }
            }
        })
        .collect()
}

/// Highlighter for one fenced block, fed line by line as the block streams.
#[derive(Debug, Clone)]
pub(crate) struct CodeHighlighter {
    spans: SpanHighlighter,
    truecolor: bool,
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<CodeHighlighter>;
};

impl CodeHighlighter {
    /// A highlighter for the fence language `lang`; `None` when no grammar
    /// matches (the caller keeps the plain code colour).
    pub(crate) fn for_language(lang: &str, truecolor: bool) -> Option<Self> {
        Some(Self {
            spans: SpanHighlighter::for_language(lang)?,
            truecolor,
        })
    }

    /// [`Self::for_language`] with the colour depth of this terminal.
    pub(crate) fn for_terminal(lang: &str) -> Option<Self> {
        Self::for_language(
            lang,
            truecolor_from(std::env::var("COLORTERM").ok().as_deref()),
        )
    }

    /// Highlight the next line of the block (without its newline). The
    /// visible text is unchanged; only SGR colour codes are added.
    pub(crate) fn line(&mut self, line: &str) -> String {
        let pieces = self.spans.line(line);
        paint_ansi(&pieces, self.truecolor)
    }
}

/// SGR-colour the highlighted pieces of one line. Pieces in the default
/// foreground (`None`) or containing only whitespace stay uncoloured.
fn paint_ansi(spans: &[(Option<Rgb>, &str)], truecolor: bool) -> String {
    let mut out = String::new();
    let mut active: Option<Rgb> = None;
    for &(rgb, text) in spans {
        if text.is_empty() {
            continue;
        }
        let target = rgb.filter(|_| !text.trim().is_empty());
        match target {
            None => {
                if active.is_some() {
                    out.push_str(RESET);
                    active = None;
                }
                out.push_str(text);
            }
            Some(color) => {
                if active != Some(color) {
                    out.push_str(&fg_code(color, truecolor));
                    active = Some(color);
                }
                out.push_str(text);
            }
        }
    }
    if active.is_some() {
        out.push_str(RESET);
    }
    out
}

// ============================================================================
// Contiguous Span Builder & UTF-8 Cursor Helpers
// ============================================================================

struct SpanBuilder {
    ranges: Vec<(Option<Rgb>, usize, usize)>,
}

impl SpanBuilder {
    fn new() -> Self {
        Self { ranges: Vec::new() }
    }

    fn push(&mut self, color: Option<Rgb>, start: usize, end: usize) {
        if start >= end {
            return;
        }
        if let Some(last) = self.ranges.last_mut() {
            if last.0 == color && last.2 == start {
                last.2 = end;
                return;
            }
        }
        self.ranges.push((color, start, end));
    }

    fn into_slices(self, line: &str) -> Vec<(Option<Rgb>, &str)> {
        self.ranges
            .into_iter()
            .map(|(c, s, e)| (c, &line[s..e]))
            .collect()
    }
}

#[inline]
fn next_char_len(s: &str, pos: usize) -> usize {
    s[pos..].chars().next().map_or(1, char::len_utf8)
}

#[inline]
fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

#[inline]
fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn scan_ident(line: &str, start: usize) -> usize {
    let mut end = start;
    for (rel, ch) in line[start..].char_indices() {
        if rel == 0 {
            if !is_ident_start(ch) {
                return start;
            }
        } else if !is_ident_continue(ch) {
            return start + rel;
        }
        end = start + rel + ch.len_utf8();
    }
    end
}

/// Scan a single-line quoted string starting after the opening quote `quote`.
/// Returns the byte index past the closing quote (or `line.len()` if unclosed).
fn scan_quoted_single_line(line: &str, after_open: usize, quote: u8, escapes: bool) -> usize {
    let bytes = line.as_bytes();
    let mut i = after_open;
    while i < bytes.len() {
        if escapes && bytes[i] == b'\\' {
            i += 1;
            if i < bytes.len() {
                i += next_char_len(line, i);
            }
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += next_char_len(line, i);
    }
    line.len()
}

/// Scan a numeric literal starting at `start` (where `bytes[start]` is an
/// ASCII digit). Handles `0x`/`0b`/`0o`, `_` separators, decimals (`3.14`,
/// without consuming `0..10` or `0.method()`), exponents (`1e-5`), and common
/// type suffixes (`u64`, `usize`, `f32`, `n`, `L`, `j`).
fn scan_number(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = start;

    if bytes[i] == b'0' && i + 1 < len {
        match bytes[i + 1] {
            b'x' | b'X' => {
                i += 2;
                while i < len && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                    i += 1;
                }
                return scan_number_suffix(line, i);
            }
            b'b' | b'B' => {
                i += 2;
                while i < len && matches!(bytes[i], b'0' | b'1' | b'_') {
                    i += 1;
                }
                return scan_number_suffix(line, i);
            }
            b'o' | b'O' => {
                i += 2;
                while i < len && (matches!(bytes[i], b'0'..=b'7') || bytes[i] == b'_') {
                    i += 1;
                }
                return scan_number_suffix(line, i);
            }
            _ => {}
        }
    }

    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }

    // Fractional part only when `.` is followed by an ASCII digit (preserves `0..200` and `x.len()`).
    if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }

    // Scientific exponent (`e`/`E` followed by optional `+`/`-` and digits).
    if i < len && matches!(bytes[i], b'e' | b'E') {
        let mut exp = i + 1;
        if exp < len && matches!(bytes[exp], b'+' | b'-') {
            exp += 1;
        }
        if exp < len && bytes[exp].is_ascii_digit() {
            i = exp + 1;
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
        }
    }

    scan_number_suffix(line, i)
}

fn scan_number_suffix(line: &str, pos: usize) -> usize {
    if pos >= line.len() {
        return pos;
    }
    let ch = line[pos..].chars().next().unwrap_or(' ');
    if is_ident_start(ch) {
        let end = scan_ident(line, pos);
        let suffix = &line[pos..end];
        if matches!(
            suffix,
            "u8" | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "f32"
                | "f64"
                | "u"
                | "U"
                | "l"
                | "L"
                | "ul"
                | "UL"
                | "ll"
                | "LL"
                | "ull"
                | "ULL"
                | "f"
                | "F"
                | "d"
                | "D"
                | "n"
                | "j"
                | "J"
        ) {
            return end;
        }
    }
    pos
}

fn is_pascal_case(ident: &str) -> bool {
    let mut chars = ident.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && ident.chars().any(|c| c.is_ascii_lowercase())
}

fn is_screaming_const(ident: &str) -> bool {
    ident.len() >= 2
        && ident.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        && ident
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

// ============================================================================
// Cross-line Continuation Scanner
// ============================================================================

impl SpanHighlighter {
    /// Advance through an active multi-line state starting at `pos`.
    fn scan_active_state(&mut self, line: &str, pos: usize) -> (Option<Rgb>, usize) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        match self.state {
            BlockState::Normal | BlockState::HtmlTag => (None, pos),
            BlockState::BlockComment { mut depth, nested } => {
                let mut i = pos;
                while i < len {
                    if nested && i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth = depth.saturating_add(1);
                        i += 2;
                        continue;
                    }
                    if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth = depth.saturating_sub(1);
                        i += 2;
                        if depth == 0 {
                            self.state = BlockState::Normal;
                            return (Some(COLOR_COMMENT), i);
                        }
                        continue;
                    }
                    i += next_char_len(line, i);
                }
                self.state = BlockState::BlockComment { depth, nested };
                (Some(COLOR_COMMENT), len)
            }
            BlockState::HtmlComment => {
                if let Some(rel) = line[pos..].find("-->") {
                    self.state = BlockState::Normal;
                    (Some(COLOR_COMMENT), pos + rel + 3)
                } else {
                    (Some(COLOR_COMMENT), len)
                }
            }
            BlockState::RubyPodComment => {
                if pos == 0
                    && (line == "=end" || line.starts_with("=end ") || line.starts_with("=end\t"))
                {
                    self.state = BlockState::Normal;
                }
                (Some(COLOR_COMMENT), len)
            }
            BlockState::TripleDoubleString { escapes } => {
                let mut i = pos;
                while i < len {
                    if escapes && bytes[i] == b'\\' {
                        i += 1;
                        if i < len {
                            i += next_char_len(line, i);
                        }
                        continue;
                    }
                    if line[i..].starts_with("\"\"\"") {
                        self.state = BlockState::Normal;
                        return (Some(COLOR_STRING), i + 3);
                    }
                    i += next_char_len(line, i);
                }
                (Some(COLOR_STRING), len)
            }
            BlockState::TripleSingleString => {
                let mut i = pos;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 1;
                        if i < len {
                            i += next_char_len(line, i);
                        }
                        continue;
                    }
                    if line[i..].starts_with("'''") {
                        self.state = BlockState::Normal;
                        return (Some(COLOR_STRING), i + 3);
                    }
                    i += next_char_len(line, i);
                }
                (Some(COLOR_STRING), len)
            }
            BlockState::BacktickString { escapes } => {
                let mut i = pos;
                while i < len {
                    if escapes && bytes[i] == b'\\' {
                        i += 1;
                        if i < len {
                            i += next_char_len(line, i);
                        }
                        continue;
                    }
                    if bytes[i] == b'`' {
                        self.state = BlockState::Normal;
                        return (Some(COLOR_STRING), i + 1);
                    }
                    i += next_char_len(line, i);
                }
                (Some(COLOR_STRING), len)
            }
            BlockState::RustRawString { hashes } => {
                let needed = hashes as usize;
                let mut i = pos;
                while i < len {
                    if bytes[i] == b'"'
                        && i + 1 + needed <= len
                        && bytes[i + 1..i + 1 + needed].iter().all(|&b| b == b'#')
                    {
                        self.state = BlockState::Normal;
                        return (Some(COLOR_STRING), i + 1 + needed);
                    }
                    i += next_char_len(line, i);
                }
                (Some(COLOR_STRING), len)
            }
        }
    }

    // ========================================================================
    // General Programming Language Scanner
    // ========================================================================

    fn scan_code(&mut self, line: &str, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut pos = 0;
        let mut prev_non_ws: Option<u8> = None;

        // Ruby `=begin` multi-line comment starts at column 0.
        if self.state == BlockState::Normal
            && self.lang == Language::Ruby
            && (line == "=begin" || line.starts_with("=begin ") || line.starts_with("=begin\t"))
        {
            self.state = BlockState::RubyPodComment;
            out.push(Some(COLOR_COMMENT), 0, len);
            return;
        }

        while pos < len {
            if self.state != BlockState::Normal {
                let (color, end) = self.scan_active_state(line, pos);
                out.push(color, pos, end);
                pos = end;
                continue;
            }

            let b = bytes[pos];

            // Whitespace
            if b.is_ascii_whitespace() {
                let start = pos;
                while pos < len && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                out.push(None, start, pos);
                continue;
            }

            // Line comments & block comments
            if b == b'/' && pos + 1 < len {
                if bytes[pos + 1] == b'/'
                    && matches!(
                        self.lang,
                        Language::Rust
                            | Language::JsTs
                            | Language::CCpp
                            | Language::Go
                            | Language::Java
                            | Language::Kotlin
                            | Language::Swift
                    )
                {
                    out.push(Some(COLOR_COMMENT), pos, len);
                    return;
                }
                if bytes[pos + 1] == b'*'
                    && matches!(
                        self.lang,
                        Language::Rust
                            | Language::JsTs
                            | Language::CCpp
                            | Language::Go
                            | Language::Java
                            | Language::Kotlin
                            | Language::Swift
                            | Language::Sql
                    )
                {
                    let nested = matches!(
                        self.lang,
                        Language::Rust | Language::Kotlin | Language::Swift
                    );
                    self.state = BlockState::BlockComment { depth: 1, nested };
                    out.push(Some(COLOR_COMMENT), pos, pos + 2);
                    pos += 2;
                    continue;
                }
            }

            // SQL `--` line comment
            if self.lang == Language::Sql && b == b'-' && bytes.get(pos + 1) == Some(&b'-') {
                out.push(Some(COLOR_COMMENT), pos, len);
                return;
            }

            // `#` comments, Rust attributes, C/C++ preprocessor directives
            if b == b'#' {
                match self.lang {
                    Language::Python | Language::Ruby => {
                        out.push(Some(COLOR_COMMENT), pos, len);
                        return;
                    }
                    Language::Shell => {
                        let at_boundary = pos == 0
                            || bytes[pos - 1].is_ascii_whitespace()
                            || matches!(bytes[pos - 1], b';' | b'|' | b'&' | b'(' | b')');
                        if at_boundary {
                            out.push(Some(COLOR_COMMENT), pos, len);
                            return;
                        }
                    }
                    Language::Rust => {
                        if pos == 0 && line.starts_with("#!/") {
                            out.push(Some(COLOR_COMMENT), pos, len);
                            return;
                        }
                        if line[pos..].starts_with("#[") || line[pos..].starts_with("#![") {
                            let end = scan_balanced_brackets(line, pos);
                            out.push(Some(COLOR_SPECIAL), pos, end);
                            prev_non_ws = Some(b']');
                            pos = end;
                            continue;
                        }
                    }
                    Language::CCpp if prev_non_ws.is_none() => {
                        let mut end = pos + 1;
                        while end < len && bytes[end].is_ascii_whitespace() {
                            end += 1;
                        }
                        let dir_end = scan_ident(line, end);
                        if dir_end > end {
                            out.push(Some(COLOR_SPECIAL), pos, dir_end);
                            let directive = &line[end..dir_end];
                            pos = dir_end;
                            if directive == "include" {
                                while pos < len && bytes[pos].is_ascii_whitespace() {
                                    out.push(None, pos, pos + 1);
                                    pos += 1;
                                }
                                if pos < len && bytes[pos] == b'<' {
                                    if let Some(rel) = line[pos..].find('>') {
                                        let inc_end = pos + rel + 1;
                                        out.push(Some(COLOR_STRING), pos, inc_end);
                                        pos = inc_end;
                                    }
                                }
                            }
                            prev_non_ws = Some(b'#');
                            continue;
                        }
                    }
                    _ => {}
                }
            }

            // Decorators / annotations (`@ident` in Python, JS/TS, Java, Kotlin, Swift; `@ivar` in Ruby)
            if b == b'@'
                && matches!(
                    self.lang,
                    Language::Python
                        | Language::JsTs
                        | Language::Java
                        | Language::Kotlin
                        | Language::Swift
                        | Language::Ruby
                )
            {
                let mut p = pos + 1;
                if self.lang == Language::Ruby && bytes.get(p) == Some(&b'@') {
                    p += 1;
                }
                let end = scan_ident(line, p);
                if end > p {
                    out.push(Some(COLOR_SPECIAL), pos, end);
                    prev_non_ws = Some(b'@');
                    pos = end;
                    continue;
                }
            }

            // Shell / Ruby `$var`, `${var}`
            if b == b'$' && matches!(self.lang, Language::Shell | Language::Ruby) {
                if bytes.get(pos + 1) == Some(&b'{') {
                    if let Some(rel) = line[pos + 2..].find('}') {
                        let end = pos + 2 + rel + 1;
                        out.push(Some(COLOR_SPECIAL), pos, end);
                        prev_non_ws = Some(b'}');
                        pos = end;
                        continue;
                    }
                }
                let end = scan_ident(line, pos + 1);
                if end > pos + 1 {
                    out.push(Some(COLOR_SPECIAL), pos, end);
                    prev_non_ws = Some(b'$');
                    pos = end;
                    continue;
                } else if pos + 1 < len
                    && matches!(
                        bytes[pos + 1],
                        b'0'..=b'9' | b'@' | b'*' | b'?' | b'$' | b'!' | b'#' | b'-'
                    )
                {
                    out.push(Some(COLOR_SPECIAL), pos, pos + 2);
                    prev_non_ws = Some(b'$');
                    pos += 2;
                    continue;
                }
            }

            // Ruby `:symbol`
            if self.lang == Language::Ruby
                && b == b':'
                && bytes.get(pos + 1) != Some(&b':')
                && pos + 1 < len
            {
                let end = scan_ident(line, pos + 1);
                if end > pos + 1 {
                    out.push(Some(COLOR_SPECIAL), pos, end);
                    prev_non_ws = Some(b':');
                    pos = end;
                    continue;
                }
            }

            // Triple-quoted strings (`"""..."""` and `'''...'''`)
            if line[pos..].starts_with("\"\"\"")
                && matches!(
                    self.lang,
                    Language::Python | Language::Java | Language::Kotlin | Language::Swift
                )
            {
                let escapes = self.lang != Language::Kotlin;
                self.state = BlockState::TripleDoubleString { escapes };
                out.push(Some(COLOR_STRING), pos, pos + 3);
                pos += 3;
                continue;
            }
            if self.lang == Language::Python && line[pos..].starts_with("'''") {
                self.state = BlockState::TripleSingleString;
                out.push(Some(COLOR_STRING), pos, pos + 3);
                pos += 3;
                continue;
            }

            // Backtick strings (JS/TS template literals, Go raw strings, SQL quoted idents)
            if b == b'`' {
                match self.lang {
                    Language::JsTs => {
                        self.state = BlockState::BacktickString { escapes: true };
                        out.push(Some(COLOR_STRING), pos, pos + 1);
                        pos += 1;
                        continue;
                    }
                    Language::Go => {
                        self.state = BlockState::BacktickString { escapes: false };
                        out.push(Some(COLOR_STRING), pos, pos + 1);
                        pos += 1;
                        continue;
                    }
                    Language::Sql => {
                        let end = scan_quoted_single_line(line, pos + 1, b'`', false);
                        out.push(Some(COLOR_SPECIAL), pos, end);
                        prev_non_ws = Some(b'`');
                        pos = end;
                        continue;
                    }
                    _ => {}
                }
            }

            // Double-quoted strings
            if b == b'"' {
                let color = if self.lang == Language::Sql {
                    COLOR_SPECIAL
                } else {
                    COLOR_STRING
                };
                let end = scan_quoted_single_line(line, pos + 1, b'"', true);
                out.push(Some(color), pos, end);
                prev_non_ws = Some(b'"');
                pos = end;
                continue;
            }

            // Single-quoted strings / character literals / Rust lifetimes
            if b == b'\'' {
                match self.lang {
                    Language::Rust => {
                        let (color, end) = scan_rust_char_or_lifetime(line, pos);
                        out.push(color, pos, end);
                        prev_non_ws = Some(b'\'');
                        pos = end;
                        continue;
                    }
                    Language::Shell => {
                        let end = scan_quoted_single_line(line, pos + 1, b'\'', false);
                        out.push(Some(COLOR_STRING), pos, end);
                        prev_non_ws = Some(b'\'');
                        pos = end;
                        continue;
                    }
                    Language::Sql => {
                        let end = scan_sql_single_quoted(line, pos + 1);
                        out.push(Some(COLOR_STRING), pos, end);
                        prev_non_ws = Some(b'\'');
                        pos = end;
                        continue;
                    }
                    _ => {
                        let end = scan_quoted_single_line(line, pos + 1, b'\'', true);
                        out.push(Some(COLOR_STRING), pos, end);
                        prev_non_ws = Some(b'\'');
                        pos = end;
                        continue;
                    }
                }
            }

            // Rust string prefixes (`r#"..."#`, `br#"..."#`, `cr#"..."#`, `b"..."`, `c"..."`, `b'x'`) & raw idents (`r#type`)
            if self.lang == Language::Rust {
                if let Some((open_end, hashes)) = try_rust_raw_string_open(line, pos) {
                    self.state = BlockState::RustRawString { hashes };
                    out.push(Some(COLOR_STRING), pos, open_end);
                    pos = open_end;
                    continue;
                }
                if matches!(b, b'b' | b'c') && bytes.get(pos + 1) == Some(&b'"') {
                    let end = scan_quoted_single_line(line, pos + 2, b'"', true);
                    out.push(Some(COLOR_STRING), pos, end);
                    prev_non_ws = Some(b'"');
                    pos = end;
                    continue;
                }
                if b == b'b' && bytes.get(pos + 1) == Some(&b'\'') {
                    let (color, end) = scan_rust_char_or_lifetime(line, pos + 1);
                    if color == Some(COLOR_STRING) {
                        out.push(Some(COLOR_STRING), pos, end);
                        prev_non_ws = Some(b'\'');
                        pos = end;
                        continue;
                    }
                }
                if line[pos..].starts_with("r#") {
                    let end = scan_ident(line, pos + 2);
                    if end > pos + 2 {
                        out.push(None, pos, end);
                        prev_non_ws = Some(bytes[end - 1]);
                        pos = end;
                        continue;
                    }
                }
            }

            // Python string prefixes (`f"..."`, `r"""..."""`, `fr'...'`, `b"..."`)
            if self.lang == Language::Python {
                if let Some(plen) = try_python_string_prefix(line, pos) {
                    let qpos = pos + plen;
                    if line[qpos..].starts_with("\"\"\"") {
                        self.state = BlockState::TripleDoubleString { escapes: true };
                        out.push(Some(COLOR_STRING), pos, qpos + 3);
                        pos = qpos + 3;
                        continue;
                    }
                    if line[qpos..].starts_with("'''") {
                        self.state = BlockState::TripleSingleString;
                        out.push(Some(COLOR_STRING), pos, qpos + 3);
                        pos = qpos + 3;
                        continue;
                    }
                    let q = bytes[qpos];
                    let end = scan_quoted_single_line(line, qpos + 1, q, true);
                    out.push(Some(COLOR_STRING), pos, end);
                    prev_non_ws = Some(q);
                    pos = end;
                    continue;
                }
            }

            // Numeric literals
            if b.is_ascii_digit() {
                let end = scan_number(line, pos);
                out.push(Some(COLOR_LITERAL), pos, end);
                prev_non_ws = Some(bytes[end - 1]);
                pos = end;
                continue;
            }

            // Identifiers, keywords, types, literals, and Rust macros
            let ch = line[pos..].chars().next().unwrap_or(' ');
            if is_ident_start(ch) {
                let mut end = scan_ident(line, pos);
                // Ruby method suffixes `?` / `!` on identifiers (e.g. `defined?`, `empty?`)
                if self.lang == Language::Ruby
                    && end < len
                    && matches!(bytes[end], b'?' | b'!')
                    && bytes.get(end + 1) != Some(&b'=')
                {
                    end += 1;
                }
                let ident = &line[pos..end];

                // Rust macro call `foo!(...)` / `vec![...]`
                if self.lang == Language::Rust
                    && end < len
                    && bytes[end] == b'!'
                    && bytes.get(end + 1) != Some(&b'=')
                {
                    out.push(Some(COLOR_SPECIAL), pos, end + 1);
                    prev_non_ws = Some(b'!');
                    pos = end + 1;
                    continue;
                }

                let after_dot = prev_non_ws == Some(b'.');
                let color = classify_identifier(self.lang, ident, after_dot);
                out.push(color, pos, end);
                prev_non_ws = Some(bytes[end - 1]);
                pos = end;
                continue;
            }

            // Punctuation / operators
            let step = ch.len_utf8();
            out.push(None, pos, pos + step);
            if b < 0x80 {
                prev_non_ws = Some(b);
            }
            pos += step;
        }
    }

    // ========================================================================
    // JSON Scanner
    // ========================================================================

    fn scan_json(&mut self, line: &str, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut pos = 0;

        while pos < len {
            if self.state != BlockState::Normal {
                let (color, end) = self.scan_active_state(line, pos);
                out.push(color, pos, end);
                pos = end;
                continue;
            }
            let b = bytes[pos];
            if b.is_ascii_whitespace() {
                let start = pos;
                while pos < len && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                out.push(None, start, pos);
                continue;
            }
            if b == b'/' && pos + 1 < len {
                if bytes[pos + 1] == b'/' {
                    out.push(Some(COLOR_COMMENT), pos, len);
                    return;
                }
                if bytes[pos + 1] == b'*' {
                    self.state = BlockState::BlockComment {
                        depth: 1,
                        nested: false,
                    };
                    out.push(Some(COLOR_COMMENT), pos, pos + 2);
                    pos += 2;
                    continue;
                }
            }
            if b == b'"' {
                let end = scan_quoted_single_line(line, pos + 1, b'"', true);
                let mut look = end;
                while look < len && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                let is_key = bytes.get(look) == Some(&b':');
                let color = if is_key { COLOR_SPECIAL } else { COLOR_STRING };
                out.push(Some(color), pos, end);
                pos = end;
                continue;
            }
            if b == b'-' && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit) {
                let end = scan_number(line, pos + 1);
                out.push(Some(COLOR_LITERAL), pos, end);
                pos = end;
                continue;
            }
            if b.is_ascii_digit() {
                let end = scan_number(line, pos);
                out.push(Some(COLOR_LITERAL), pos, end);
                pos = end;
                continue;
            }
            let ch = line[pos..].chars().next().unwrap_or(' ');
            if is_ident_start(ch) {
                let end = scan_ident(line, pos);
                let color = match &line[pos..end] {
                    "true" | "false" | "null" => Some(COLOR_LITERAL),
                    _ => None,
                };
                out.push(color, pos, end);
                pos = end;
                continue;
            }
            let step = ch.len_utf8();
            out.push(None, pos, pos + step);
            pos += step;
        }
    }

    // ========================================================================
    // YAML Scanner
    // ========================================================================

    fn scan_yaml(&mut self, line: &str, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            out.push(Some(COLOR_KEYWORD), 0, len);
            return;
        }

        let mut pos = 0;
        // Leading indentation and optional `- ` sequence prefix
        while pos < len && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos > 0 {
            out.push(None, 0, pos);
        }
        if pos < len
            && bytes[pos] == b'-'
            && (pos + 1 == len || bytes[pos + 1].is_ascii_whitespace())
        {
            out.push(Some(COLOR_KEYWORD), pos, pos + 1);
            pos += 1;
            let ws = pos;
            while pos < len && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            out.push(None, ws, pos);
        }

        // Check for `key:` mapping key at the start of the entry
        if pos < len && bytes[pos] != b'#' && bytes[pos] != b'"' && bytes[pos] != b'\'' {
            if let Some(colon_rel) = find_yaml_key_colon(&line[pos..]) {
                let key_end = pos + colon_rel;
                out.push(Some(COLOR_SPECIAL), pos, key_end);
                out.push(None, key_end, key_end + 1);
                pos = key_end + 1;
            }
        }

        while pos < len {
            let b = bytes[pos];
            if b.is_ascii_whitespace() {
                let start = pos;
                while pos < len && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                out.push(None, start, pos);
                continue;
            }
            if b == b'#' && (pos == 0 || bytes[pos - 1].is_ascii_whitespace()) {
                out.push(Some(COLOR_COMMENT), pos, len);
                return;
            }
            if b == b'"' {
                let end = scan_quoted_single_line(line, pos + 1, b'"', true);
                let mut look = end;
                while look < len && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                let color = if bytes.get(look) == Some(&b':') {
                    COLOR_SPECIAL
                } else {
                    COLOR_STRING
                };
                out.push(Some(color), pos, end);
                pos = end;
                continue;
            }
            if b == b'\'' {
                let end = scan_quoted_single_line(line, pos + 1, b'\'', false);
                out.push(Some(COLOR_STRING), pos, end);
                pos = end;
                continue;
            }
            if matches!(b, b'&' | b'*' | b'!') {
                let end = scan_ident(line, pos + 1);
                if end > pos + 1 {
                    out.push(Some(COLOR_TYPE), pos, end);
                    pos = end;
                    continue;
                }
            }
            if (b == b'-' && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit))
                || b.is_ascii_digit()
            {
                let num_start = if b == b'-' { pos + 1 } else { pos };
                let end = scan_number(line, num_start);
                if end == len || bytes[end].is_ascii_whitespace() || bytes[end] == b'#' {
                    out.push(Some(COLOR_LITERAL), pos, end);
                    pos = end;
                    continue;
                }
            }
            let ch = line[pos..].chars().next().unwrap_or(' ');
            if is_ident_start(ch) || ch == '~' {
                let end = if ch == '~' {
                    pos + 1
                } else {
                    scan_ident(line, pos)
                };
                let token = &line[pos..end];
                let standalone =
                    end == len || bytes[end].is_ascii_whitespace() || bytes[end] == b'#';
                let color = if standalone
                    && matches!(
                        token,
                        "true"
                            | "false"
                            | "True"
                            | "False"
                            | "TRUE"
                            | "FALSE"
                            | "null"
                            | "Null"
                            | "NULL"
                            | "yes"
                            | "no"
                            | "on"
                            | "off"
                            | "~"
                    ) {
                    Some(COLOR_LITERAL)
                } else {
                    None
                };
                out.push(color, pos, end);
                pos = end;
                continue;
            }
            let step = ch.len_utf8();
            out.push(None, pos, pos + step);
            pos += step;
        }
    }

    // ========================================================================
    // HTML / XML Scanner
    // ========================================================================

    fn scan_html_xml(&mut self, line: &str, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut pos = 0;

        while pos < len {
            if self.state == BlockState::HtmlComment {
                let (color, end) = self.scan_active_state(line, pos);
                out.push(color, pos, end);
                pos = end;
                continue;
            }

            if self.state == BlockState::HtmlTag {
                let b = bytes[pos];
                if b.is_ascii_whitespace() {
                    let start = pos;
                    while pos < len && bytes[pos].is_ascii_whitespace() {
                        pos += 1;
                    }
                    out.push(None, start, pos);
                    continue;
                }
                if line[pos..].starts_with("/>") || line[pos..].starts_with("?>") {
                    self.state = BlockState::Normal;
                    out.push(None, pos, pos + 2);
                    pos += 2;
                    continue;
                }
                if b == b'>' {
                    self.state = BlockState::Normal;
                    out.push(None, pos, pos + 1);
                    pos += 1;
                    continue;
                }
                if b == b'"' || b == b'\'' {
                    let end = scan_quoted_single_line(line, pos + 1, b, true);
                    out.push(Some(COLOR_STRING), pos, end);
                    pos = end;
                    continue;
                }
                let attr_start = pos;
                while pos < len
                    && !bytes[pos].is_ascii_whitespace()
                    && !matches!(bytes[pos], b'=' | b'>' | b'/' | b'?' | b'"' | b'\'')
                {
                    pos += next_char_len(line, pos);
                }
                if pos > attr_start {
                    out.push(Some(COLOR_SPECIAL), attr_start, pos);
                    continue;
                }
                let step = next_char_len(line, pos);
                out.push(None, pos, pos + step);
                pos += step;
                continue;
            }

            // Normal text outside tags
            if line[pos..].starts_with("<!--") {
                self.state = BlockState::HtmlComment;
                out.push(Some(COLOR_COMMENT), pos, pos + 4);
                pos += 4;
                continue;
            }
            if bytes[pos] == b'<' && pos + 1 < len {
                let next = bytes[pos + 1];
                if next == b'/' || next == b'?' || next == b'!' || next.is_ascii_alphabetic() {
                    let mut p = pos + 1;
                    if matches!(next, b'/' | b'?' | b'!') {
                        p += 1;
                    }
                    out.push(None, pos, p);
                    let name_start = p;
                    while p < len
                        && (bytes[p].is_ascii_alphanumeric()
                            || matches!(bytes[p], b'-' | b'_' | b':' | b'.'))
                    {
                        p += 1;
                    }
                    out.push(Some(COLOR_KEYWORD), name_start, p);
                    self.state = BlockState::HtmlTag;
                    pos = p;
                    continue;
                }
            }
            if bytes[pos] == b'&' {
                if let Some(rel) = line[pos + 1..].find(';') {
                    if rel > 0
                        && rel <= 16
                        && line[pos + 1..pos + 1 + rel]
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'#')
                    {
                        let end = pos + 1 + rel + 1;
                        out.push(Some(COLOR_LITERAL), pos, end);
                        pos = end;
                        continue;
                    }
                }
            }
            let step = next_char_len(line, pos);
            out.push(None, pos, pos + step);
            pos += step;
        }
    }

    // ========================================================================
    // CSS Scanner
    // ========================================================================

    fn scan_css(&mut self, line: &str, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut pos = 0;

        while pos < len {
            if self.state != BlockState::Normal {
                let (color, end) = self.scan_active_state(line, pos);
                out.push(color, pos, end);
                pos = end;
                continue;
            }
            let b = bytes[pos];
            if b.is_ascii_whitespace() {
                let start = pos;
                while pos < len && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                out.push(None, start, pos);
                continue;
            }
            if b == b'/' && bytes.get(pos + 1) == Some(&b'*') {
                self.state = BlockState::BlockComment {
                    depth: 1,
                    nested: false,
                };
                out.push(Some(COLOR_COMMENT), pos, pos + 2);
                pos += 2;
                continue;
            }
            if b == b'"' || b == b'\'' {
                let end = scan_quoted_single_line(line, pos + 1, b, true);
                out.push(Some(COLOR_STRING), pos, end);
                pos = end;
                continue;
            }
            if b == b'@' || (b == b'!' && line[pos + 1..].starts_with("important")) {
                let mut end = pos + 1;
                while end < len && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-') {
                    end += 1;
                }
                out.push(Some(COLOR_KEYWORD), pos, end);
                pos = end;
                continue;
            }
            if b == b'#' {
                let mut end = pos + 1;
                while end < len
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_'))
                {
                    end += 1;
                }
                let hex_len = end - (pos + 1);
                let is_hex = matches!(hex_len, 3 | 4 | 6 | 8)
                    && bytes[pos + 1..end].iter().all(u8::is_ascii_hexdigit);
                let color = if is_hex { COLOR_LITERAL } else { COLOR_TYPE };
                out.push(Some(color), pos, end);
                pos = end;
                continue;
            }
            if b.is_ascii_digit() {
                let mut end = scan_number(line, pos);
                while end < len && (bytes[end].is_ascii_alphabetic() || bytes[end] == b'%') {
                    end += 1;
                }
                out.push(Some(COLOR_LITERAL), pos, end);
                pos = end;
                continue;
            }
            if b == b'.'
                && bytes
                    .get(pos + 1)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'-' || *c == b'_')
            {
                let mut end = pos + 1;
                while end < len
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_'))
                {
                    end += 1;
                }
                out.push(Some(COLOR_TYPE), pos, end);
                pos = end;
                continue;
            }
            if b.is_ascii_alphabetic() || b == b'-' {
                let mut end = pos;
                while end < len
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_'))
                {
                    end += 1;
                }
                if end > pos {
                    let mut look = end;
                    while look < len && bytes[look].is_ascii_whitespace() {
                        look += 1;
                    }
                    let color = if bytes.get(look) == Some(&b':')
                        && line.contains(':')
                        && !line.trim_end().ends_with('{')
                    {
                        Some(COLOR_SPECIAL)
                    } else {
                        None
                    };
                    out.push(color, pos, end);
                    pos = end;
                    continue;
                }
            }
            let step = next_char_len(line, pos);
            out.push(None, pos, pos + step);
            pos += step;
        }
    }

    // ========================================================================
    // Markdown Scanner
    // ========================================================================

    fn scan_markdown(&mut self, line: &str, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        if len == 0 {
            return;
        }

        if self.state == BlockState::HtmlComment {
            let (color, end) = self.scan_active_state(line, 0);
            out.push(color, 0, end);
            if end < len {
                self.scan_markdown_inline(line, end, out);
            }
            return;
        }

        let trimmed = line.trim_start();
        let indent = len - trimmed.len();
        if indent > 0 {
            out.push(None, 0, indent);
        }

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            out.push(Some(COLOR_COMMENT), indent, len);
            return;
        }

        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            out.push(Some(COLOR_KEYWORD), indent, indent + hashes);
            out.push(Some(COLOR_TYPE), indent + hashes, len);
            return;
        }

        if trimmed.starts_with('>') {
            out.push(Some(COLOR_COMMENT), indent, indent + 1);
            self.scan_markdown_inline(line, indent + 1, out);
            return;
        }

        for bullet in ["- ", "* ", "+ "] {
            if trimmed.starts_with(bullet) {
                out.push(Some(COLOR_KEYWORD), indent, indent + 1);
                out.push(None, indent + 1, indent + 2);
                self.scan_markdown_inline(line, indent + 2, out);
                return;
            }
        }

        let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=9).contains(&digits)
            && (trimmed[digits..].starts_with(". ") || trimmed[digits..].starts_with(") "))
        {
            out.push(Some(COLOR_KEYWORD), indent, indent + digits + 1);
            out.push(None, indent + digits + 1, indent + digits + 2);
            self.scan_markdown_inline(line, indent + digits + 2, out);
            return;
        }

        let _ = bytes;
        self.scan_markdown_inline(line, indent, out);
    }

    fn scan_markdown_inline(&mut self, line: &str, start: usize, out: &mut SpanBuilder) {
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut pos = start;

        while pos < len {
            if self.state == BlockState::HtmlComment {
                let (color, end) = self.scan_active_state(line, pos);
                out.push(color, pos, end);
                pos = end;
                continue;
            }
            if line[pos..].starts_with("<!--") {
                self.state = BlockState::HtmlComment;
                out.push(Some(COLOR_COMMENT), pos, pos + 4);
                pos += 4;
                continue;
            }
            if bytes[pos] == b'`' {
                let ticks = line[pos..].bytes().take_while(|&b| b == b'`').count();
                let delim = &line[pos..pos + ticks];
                if let Some(rel) = line[pos + ticks..].find(delim) {
                    let end = pos + ticks + rel + ticks;
                    out.push(Some(COLOR_STRING), pos, end);
                    pos = end;
                    continue;
                }
            }
            if line[pos..].starts_with("**") {
                if let Some(rel) = line[pos + 2..].find("**") {
                    let end = pos + 2 + rel + 2;
                    out.push(Some(COLOR_LITERAL), pos, end);
                    pos = end;
                    continue;
                }
            }
            if bytes[pos] == b'[' {
                if let Some(close_bracket) = line[pos + 1..].find(']') {
                    let after_bracket = pos + 1 + close_bracket + 1;
                    if bytes.get(after_bracket) == Some(&b'(') {
                        if let Some(close_paren) = line[after_bracket + 1..].find(')') {
                            let end = after_bracket + 1 + close_paren + 1;
                            out.push(Some(COLOR_SPECIAL), pos, after_bracket);
                            out.push(Some(COLOR_STRING), after_bracket, end);
                            pos = end;
                            continue;
                        }
                    }
                }
            }
            let step = next_char_len(line, pos);
            out.push(None, pos, pos + step);
            pos += step;
        }
    }
}

// ============================================================================
// Language-specific Helpers & Keyword Tables
// ============================================================================

fn scan_balanced_brackets(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i = scan_quoted_single_line(line, i + 1, b'"', true);
                continue;
            }
            b'[' => depth += 1,
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += next_char_len(line, i);
    }
    bytes.len()
}

/// Detect `r"..."`, `r#"..."#`, `br"..."`, `br#"..."#`, `cr"..."`, `cr#"..."#`.
/// Returns `(byte_offset_after_opening_quote, hash_count)`.
fn try_rust_raw_string_open(line: &str, pos: usize) -> Option<(usize, u8)> {
    let bytes = line.as_bytes();
    let prefix_len = if bytes[pos] == b'r' {
        1
    } else if matches!(bytes[pos], b'b' | b'c') && bytes.get(pos + 1) == Some(&b'r') {
        2
    } else {
        return None;
    };
    let mut hashes = 0usize;
    while pos + prefix_len + hashes < bytes.len() && bytes[pos + prefix_len + hashes] == b'#' {
        hashes += 1;
        if hashes > 32 {
            return None;
        }
    }
    if bytes.get(pos + prefix_len + hashes) == Some(&b'"') {
        Some((pos + prefix_len + hashes + 1, hashes as u8))
    } else {
        None
    }
}

/// Distinguish Rust character literals (`'a'`, `'\n'`, `'\u{1F980}'`) from
/// lifetime parameters (`'a`, `'static`, `'_`).
fn scan_rust_char_or_lifetime(line: &str, pos: usize) -> (Option<Rgb>, usize) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    if pos + 1 >= len {
        return (None, len);
    }
    if bytes[pos + 1] == b'\\' {
        let mut i = pos + 2;
        while i < len && i - pos <= 16 {
            if bytes[i] == b'\'' && i > pos + 2 {
                return (Some(COLOR_STRING), i + 1);
            }
            i += next_char_len(line, i);
        }
        return (None, pos + 1);
    }
    let ch = line[pos + 1..].chars().next().unwrap_or('\'');
    let after_ch = pos + 1 + ch.len_utf8();
    if ch != '\'' && bytes.get(after_ch) == Some(&b'\'') {
        return (Some(COLOR_STRING), after_ch + 1);
    }
    if is_ident_start(ch) {
        let end = scan_ident(line, pos + 1);
        return (Some(COLOR_SPECIAL), end);
    }
    (None, pos + 1)
}

/// Check for Python 1- or 2-character string prefixes (`r`, `u`, `f`, `b`,
/// `rf`, `fr`, `rb`, `br`, case-insensitive) followed immediately by `"` or `'`.
fn try_python_string_prefix(line: &str, pos: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    if pos + 2 < bytes.len() && matches!(bytes[pos + 2], b'"' | b'\'') {
        let p0 = bytes[pos].to_ascii_lowercase();
        let p1 = bytes[pos + 1].to_ascii_lowercase();
        if matches!(
            (p0, p1),
            (b'r', b'f') | (b'f', b'r') | (b'r', b'b') | (b'b', b'r')
        ) {
            return Some(2);
        }
    }
    if pos + 1 < bytes.len()
        && matches!(bytes[pos + 1], b'"' | b'\'')
        && matches!(bytes[pos].to_ascii_lowercase(), b'r' | b'u' | b'f' | b'b')
    {
        return Some(1);
    }
    None
}

fn scan_sql_single_quoted(line: &str, after_open: usize) -> usize {
    let bytes = line.as_bytes();
    let mut i = after_open;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
            if i < bytes.len() {
                i += next_char_len(line, i);
            }
            continue;
        }
        if bytes[i] == b'\'' {
            if bytes.get(i + 1) == Some(&b'\'') {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += next_char_len(line, i);
    }
    bytes.len()
}

fn find_yaml_key_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            return None;
        }
        if bytes[i] == b':' && (i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace()) {
            return (i > 0).then_some(i);
        }
    }
    None
}

fn classify_identifier(lang: Language, ident: &str, after_dot: bool) -> Option<Rgb> {
    if lang == Language::Sql {
        let lower = ident.to_ascii_lowercase();
        return match lower.as_str() {
            "true" | "false" | "null" => Some(COLOR_LITERAL),
            w if SQL_KEYWORDS.contains(&w) => Some(COLOR_KEYWORD),
            w if SQL_TYPES.contains(&w) => Some(COLOR_TYPE),
            _ => None,
        };
    }

    // `.await` in Rust is a postfix keyword; other `.field` / `.method` accesses are plain identifiers.
    if after_dot {
        if lang == Language::Rust && ident == "await" {
            return Some(COLOR_KEYWORD);
        }
        return None;
    }

    let is_lit = match lang {
        Language::Rust => matches!(ident, "true" | "false" | "None"),
        Language::Python => matches!(ident, "True" | "False" | "None"),
        Language::JsTs => matches!(
            ident,
            "true" | "false" | "null" | "undefined" | "NaN" | "Infinity"
        ),
        Language::CCpp => matches!(ident, "true" | "false" | "nullptr" | "NULL"),
        Language::Go => matches!(ident, "true" | "false" | "nil" | "iota"),
        Language::Java | Language::Kotlin => matches!(ident, "true" | "false" | "null"),
        Language::Swift | Language::Ruby => matches!(ident, "true" | "false" | "nil"),
        Language::Shell => matches!(ident, "true" | "false"),
        _ => false,
    };
    if is_lit {
        return Some(COLOR_LITERAL);
    }

    let keywords: &[&str] = match lang {
        Language::Rust => RUST_KEYWORDS,
        Language::Python => PYTHON_KEYWORDS,
        Language::JsTs => JSTS_KEYWORDS,
        Language::Shell => SHELL_KEYWORDS,
        Language::CCpp => CCPP_KEYWORDS,
        Language::Go => GO_KEYWORDS,
        Language::Java => JAVA_KEYWORDS,
        Language::Kotlin => KOTLIN_KEYWORDS,
        Language::Swift => SWIFT_KEYWORDS,
        Language::Ruby => RUBY_KEYWORDS,
        _ => &[],
    };
    if keywords.contains(&ident) {
        return Some(COLOR_KEYWORD);
    }

    let builtin_types: &[&str] = match lang {
        Language::Rust => RUST_TYPES,
        Language::Python => PYTHON_TYPES,
        Language::JsTs => JSTS_TYPES,
        Language::CCpp => CCPP_TYPES,
        Language::Go => GO_TYPES,
        Language::Java => JAVA_TYPES,
        Language::Swift => SWIFT_TYPES,
        _ => &[],
    };
    if builtin_types.contains(&ident) || is_pascal_case(ident) {
        return Some(COLOR_TYPE);
    }

    if is_screaming_const(ident) {
        return Some(COLOR_LITERAL);
    }

    None
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "type", "unsafe", "use", "where",
    "while", "yield",
];

const RUST_TYPES: &[&str] = &[
    "Self", "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32",
    "i64", "i128", "isize", "f32", "f64", "Ok", "Err", "Some",
];

const PYTHON_KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def", "del",
    "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with",
    "yield",
];

const PYTHON_TYPES: &[&str] = &[
    "bool",
    "bytes",
    "complex",
    "dict",
    "float",
    "frozenset",
    "int",
    "list",
    "object",
    "set",
    "str",
    "tuple",
    "type",
];

const JSTS_KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "declare",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "implements",
    "import",
    "in",
    "infer",
    "instanceof",
    "interface",
    "is",
    "keyof",
    "let",
    "module",
    "namespace",
    "new",
    "of",
    "package",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "satisfies",
    "set",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "try",
    "type",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

const JSTS_TYPES: &[&str] = &[
    "any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown",
];

const SHELL_KEYWORDS: &[&str] = &[
    "case", "declare", "do", "done", "elif", "else", "esac", "exit", "export", "fi", "for",
    "function", "if", "in", "local", "readonly", "return", "select", "set", "shift", "source",
    "then", "time", "typeset", "unset", "until", "while",
];

const CCPP_KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "auto",
    "break",
    "case",
    "catch",
    "class",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "co_await",
    "co_return",
    "co_yield",
    "decltype",
    "default",
    "delete",
    "do",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "final",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "using",
    "virtual",
    "volatile",
    "while",
];

const CCPP_TYPES: &[&str] = &[
    "bool",
    "char",
    "char8_t",
    "char16_t",
    "char32_t",
    "double",
    "float",
    "int",
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "intptr_t",
    "long",
    "ptrdiff_t",
    "short",
    "signed",
    "size_t",
    "ssize_t",
    "string",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uintptr_t",
    "unsigned",
    "vector",
    "void",
    "wchar_t",
];

const GO_KEYWORDS: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "type",
    "var",
];

const GO_TYPES: &[&str] = &[
    "any",
    "bool",
    "byte",
    "comparable",
    "complex64",
    "complex128",
    "error",
    "float32",
    "float64",
    "int",
    "int8",
    "int16",
    "int32",
    "int64",
    "rune",
    "string",
    "uint",
    "uint8",
    "uint16",
    "uint32",
    "uint64",
    "uintptr",
];

const JAVA_KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "interface",
    "native",
    "new",
    "package",
    "permits",
    "private",
    "protected",
    "public",
    "record",
    "return",
    "sealed",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "var",
    "volatile",
    "while",
    "yield",
];

const JAVA_TYPES: &[&str] = &[
    "boolean", "byte", "char", "double", "float", "int", "long", "short", "void",
];

const KOTLIN_KEYWORDS: &[&str] = &[
    "as",
    "break",
    "by",
    "catch",
    "class",
    "companion",
    "const",
    "constructor",
    "continue",
    "crossinline",
    "data",
    "do",
    "else",
    "enum",
    "expect",
    "external",
    "final",
    "finally",
    "for",
    "fun",
    "get",
    "if",
    "import",
    "in",
    "infix",
    "init",
    "inline",
    "inner",
    "interface",
    "internal",
    "is",
    "lateinit",
    "noinline",
    "object",
    "open",
    "operator",
    "out",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "reified",
    "return",
    "sealed",
    "set",
    "super",
    "suspend",
    "tailrec",
    "this",
    "throw",
    "try",
    "typealias",
    "val",
    "var",
    "vararg",
    "when",
    "where",
    "while",
];

const SWIFT_KEYWORDS: &[&str] = &[
    "actor",
    "as",
    "associatedtype",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "convenience",
    "default",
    "defer",
    "deinit",
    "do",
    "else",
    "enum",
    "extension",
    "fallthrough",
    "fileprivate",
    "final",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "indirect",
    "infix",
    "init",
    "inout",
    "internal",
    "is",
    "lazy",
    "let",
    "mutating",
    "nonmutating",
    "open",
    "operator",
    "optional",
    "override",
    "postfix",
    "precedencegroup",
    "prefix",
    "private",
    "protocol",
    "public",
    "repeat",
    "required",
    "rethrows",
    "return",
    "self",
    "some",
    "static",
    "struct",
    "subscript",
    "super",
    "switch",
    "throw",
    "throws",
    "try",
    "typealias",
    "unowned",
    "var",
    "weak",
    "where",
    "while",
];

const SWIFT_TYPES: &[&str] = &["Any", "AnyObject", "Self", "Void"];

const RUBY_KEYWORDS: &[&str] = &[
    "alias",
    "and",
    "attr_accessor",
    "attr_reader",
    "attr_writer",
    "begin",
    "break",
    "case",
    "class",
    "def",
    "defined?",
    "do",
    "else",
    "elsif",
    "end",
    "ensure",
    "extend",
    "for",
    "if",
    "in",
    "include",
    "module",
    "next",
    "not",
    "or",
    "private",
    "protected",
    "public",
    "redo",
    "require",
    "require_relative",
    "rescue",
    "retry",
    "return",
    "self",
    "super",
    "then",
    "undef",
    "unless",
    "until",
    "when",
    "while",
    "yield",
];

const SQL_KEYWORDS: &[&str] = &[
    "all",
    "alter",
    "analyze",
    "and",
    "as",
    "asc",
    "begin",
    "between",
    "by",
    "cascade",
    "case",
    "check",
    "commit",
    "constraint",
    "create",
    "cross",
    "database",
    "default",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "exists",
    "explain",
    "foreign",
    "from",
    "full",
    "grant",
    "group",
    "having",
    "ilike",
    "in",
    "index",
    "inner",
    "insert",
    "into",
    "is",
    "join",
    "key",
    "left",
    "like",
    "limit",
    "not",
    "offset",
    "on",
    "or",
    "order",
    "outer",
    "primary",
    "references",
    "recursive",
    "restrict",
    "returning",
    "revoke",
    "right",
    "rollback",
    "schema",
    "select",
    "set",
    "table",
    "then",
    "transaction",
    "truncate",
    "union",
    "unique",
    "update",
    "values",
    "view",
    "when",
    "where",
    "with",
];

const SQL_TYPES: &[&str] = &[
    "bigint",
    "bigserial",
    "blob",
    "bool",
    "boolean",
    "bytea",
    "char",
    "date",
    "decimal",
    "double",
    "float",
    "int",
    "integer",
    "json",
    "jsonb",
    "numeric",
    "precision",
    "real",
    "serial",
    "smallint",
    "text",
    "time",
    "timestamp",
    "timestamptz",
    "uuid",
    "varchar",
];

#[cfg(test)]
#[path = "../../tests/unit/output/highlight_test.rs"]
mod tests;
