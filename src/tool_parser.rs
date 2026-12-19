//! Robust tool call parser with XML and JSON fallback
//!
//! Handles multiple formats for tool calls:
//! 1. Native function calling (tool_calls in response)
//! 2. XML-style <tool>...</tool> blocks
//! 3. JSON code blocks with tool schema
//! 4. Markdown code blocks with tool invocations

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// A parsed tool call
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedToolCall {
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub raw_text: String,
    pub parse_method: ParseMethod,
}

/// How the tool call was parsed
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum ParseMethod {
    /// Native API function calling
    Native,
    /// XML-style `<tool>` tags
    Xml,
    /// JSON code block
    Json,
    /// Markdown with tool invocation
    Markdown,
}

/// Result of parsing content for tool calls
#[derive(Debug)]
pub struct ParseResult {
    /// Successfully parsed tool calls
    pub tool_calls: Vec<ParsedToolCall>,
    /// Any text content that wasn't part of tool calls
    pub text_content: String,
    /// Parsing errors encountered (non-fatal)
    pub parse_errors: Vec<String>,
    /// Tool-call text that was NOT executed because no parser accepted it
    /// (malformed or mixed syntax, invalid JSON). Callers must tell the model.
    pub rejections: Vec<ParseRejection>,
}

// All regex patterns are compiled once and cached via OnceLock to avoid
// recompilation on each call to parse_tool_calls(). This is critical for
// performance since the parser may be called on every LLM response.
static XML_TOOL_REGEX: OnceLock<Regex> = OnceLock::new();
static JSON_BLOCK_REGEX: OnceLock<Regex> = OnceLock::new();

static XML_TOOL_ALT_REGEX: OnceLock<Regex> = OnceLock::new();
static XML_TOOL_ALT2_REGEX: OnceLock<Regex> = OnceLock::new();
static XML_TOOL_FUNCTION_REGEX: OnceLock<Regex> = OnceLock::new();
static XML_TOOL_FUNCTION_TAG_REGEX: OnceLock<Regex> = OnceLock::new();
static XML_TOOL_MISSING_ARGS_CLOSE_REGEX: OnceLock<Regex> = OnceLock::new();
static QWEN3_TOOL_CALL_REGEX: OnceLock<Regex> = OnceLock::new();
static QWEN3_PARAMETER_REGEX: OnceLock<Regex> = OnceLock::new();
static QWEN3_PARAMETER_OPEN_REGEX: OnceLock<Regex> = OnceLock::new();
static BARE_FUNCTION_REGEX: OnceLock<Regex> = OnceLock::new();
static OPENAI_FUNCTION_REGEX: OnceLock<Regex> = OnceLock::new();
static MALFORMED_CLOSE_TAG_REGEX: OnceLock<Regex> = OnceLock::new();
static JSON_STRING_REGEX: OnceLock<Regex> = OnceLock::new();
static KIMI_CALL_REGEX: OnceLock<Regex> = OnceLock::new();
static KIMI_ARG_REGEX: OnceLock<Regex> = OnceLock::new();
static DEEPSEEK_CALL_REGEX: OnceLock<Regex> = OnceLock::new();
static DEEPSEEK_DSML_CALL_REGEX: OnceLock<Regex> = OnceLock::new();
static DEEPSEEK_DSML_PARAM_REGEX: OnceLock<Regex> = OnceLock::new();

fn kimi_call_regex() -> &'static Regex {
    KIMI_CALL_REGEX.get_or_init(|| {
        Regex::new(r#"(?s)(?:<\|open\|>)?call\s+tool="([^"]+)"[^>]*<\|sep\|>(.*?)<\|close\|>call(?:<\|sep\|>)?"#)
            .expect("Invalid Kimi call regex")
    })
}

fn kimi_arg_regex() -> &'static Regex {
    KIMI_ARG_REGEX.get_or_init(|| {
        Regex::new(r#"(?s)<\|open\|>argument\s+key="([^"]+)"(?:\s+type="([^"]+)")?<\|sep\|>(.*?)<\|close\|>argument(?:<\|sep\|>)?"#)
            .expect("Invalid Kimi arg regex")
    })
}

fn deepseek_call_regex() -> &'static Regex {
    DEEPSEEK_CALL_REGEX.get_or_init(|| {
        Regex::new(
            r"(?s)(?:<｜tool▁call▁begin｜>|<\|tool_call_begin\|>)\s*(?:function\s*(?:<｜tool▁sep｜>|<\|tool_sep\|>)\s*)?([a-zA-Z_][a-zA-Z0-9_]*)\s*(?:<｜tool▁sep｜>|<\|tool_sep\|>|\n)\s*([\s\S]*?)\s*(?:<｜tool▁call▁end｜>|<\|tool_call_end\|>)",
        )
        .expect("Invalid DeepSeek call regex")
    })
}

fn deepseek_dsml_call_regex() -> &'static Regex {
    DEEPSEEK_DSML_CALL_REGEX.get_or_init(|| {
        Regex::new(
            r#"(?s)(?:<｜DSML｜|<\|DSML\|)invoke\s+name="([^"]+)"\s*>([\s\S]*?)(?:</｜DSML｜|</\|DSML\|)invoke\s*>"#,
        )
        .expect("Invalid DeepSeek DSML call regex")
    })
}

fn deepseek_dsml_param_regex() -> &'static Regex {
    DEEPSEEK_DSML_PARAM_REGEX.get_or_init(|| {
        Regex::new(
            r#"(?s)(?:<｜DSML｜|<\|DSML\|)parameter\s+name="([^"]+)"(?:\s+string="(true|false)")?\s*>([\s\S]*?)(?:</｜DSML｜|</\|DSML\|)parameter\s*>"#,
        )
        .expect("Invalid DeepSeek DSML param regex")
    })
}

/// Cached regex for XML element parsing: `<tag>content</tag>`
/// Previously this was compiled on every call to `parse_xml_arguments`.
static XML_ELEMENT_REGEX: OnceLock<Regex> = OnceLock::new();

fn xml_tool_regex() -> &'static Regex {
    XML_TOOL_REGEX.get_or_init(|| {
        // Use a more robust pattern that captures everything between tags
        // The [\s\S]*? is used instead of .*? to match across newlines more reliably
        Regex::new(
            r"(?s)<tool>\s*<name>([^<]+)</name>\s*<arguments>([\s\S]*?)</arguments>\s*</tool>",
        )
        .expect("Invalid XML tool regex")
    })
}

/// Alternate XML format used by some models (e.g., Qwen3-Coder, DeepSeek)
/// Format: <tool><name=tool_name</name><arguments>{...}</arguments></tool>
/// or: <tool><name name="tool_name"></name><arguments>{...}</arguments></tool>
fn xml_tool_alt_regex() -> &'static Regex {
    XML_TOOL_ALT_REGEX.get_or_init(|| {
        Regex::new(r#"(?s)<tool>\s*<name(?:\s*=\s*|\s+name\s*=\s*)["']?([^<>\s"']+)["']?\s*>?\s*</name>\s*<arguments>([\s\S]*?)</arguments>\s*</tool>"#)
            .expect("Invalid XML tool alt regex")
    })
}

/// Second alternate XML format with closing angle bracket and no `</name>`
/// Format: <tool><name=tool_name><arguments>{...}</arguments></tool>
/// or: <tool><name name="tool_name"><arguments>{...}</arguments></tool>
fn xml_tool_alt2_regex() -> &'static Regex {
    XML_TOOL_ALT2_REGEX.get_or_init(|| {
        Regex::new(r#"(?s)<tool>\s*<name(?:\s*=\s*|\s+name\s*=\s*)["']?([^<>\s"']+)["']?\s*>\s*<arguments>([\s\S]*?)</arguments>\s*</tool>"#)
            .expect("Invalid XML tool alt2 regex")
    })
}

/// Function-style XML format used by some models
/// Format: <tool><function=tool_name</function><arguments>{...}</arguments></tool>
fn xml_tool_function_regex() -> &'static Regex {
    XML_TOOL_FUNCTION_REGEX.get_or_init(|| {
        Regex::new(r"(?s)<tool>\s*<function=([^<>\s]+)\s*</function>\s*<arguments>([\s\S]*?)</arguments>\s*</tool>")
            .expect("Invalid XML tool function regex")
    })
}

/// Function tag XML format used by some models
/// Format: <tool><function>tool_name</function><arguments>{...}</arguments></tool>
fn xml_tool_function_tag_regex() -> &'static Regex {
    XML_TOOL_FUNCTION_TAG_REGEX.get_or_init(|| {
        Regex::new(r"(?s)<tool>\s*<function>([^<]+)</function>\s*<arguments>([\s\S]*?)</arguments>\s*</tool>")
            .expect("Invalid XML tool function tag regex")
    })
}

/// Malformed XML seen from Qwen: `</arguments>` is omitted and the model emits
/// `</tool></tool>`. Recover the JSON payload between `<arguments>` and the
/// first closing `</tool>`.
fn xml_tool_missing_args_close_regex() -> &'static Regex {
    XML_TOOL_MISSING_ARGS_CLOSE_REGEX.get_or_init(|| {
        Regex::new(r"(?s)<tool>\s*<name>([^<]+)</name>\s*<arguments>([\s\S]*?)</tool>\s*</tool>")
            .expect("Invalid XML missing args close regex")
    })
}

/// Qwen3 tool_call format
/// Format: <tool_call><function=name><parameter=key>value</parameter>...</function></tool_call>
fn qwen3_tool_call_regex() -> &'static Regex {
    QWEN3_TOOL_CALL_REGEX.get_or_init(|| {
        Regex::new(r"(?s)<tool_call>\s*<function=([a-zA-Z_][a-zA-Z0-9_]*)>([\s\S]*?)</function>\s*</tool_call>")
            .expect("Invalid Qwen3 tool_call regex")
    })
}

/// Opening tag of a Qwen3 parameter, in every dialect models emit:
/// `<parameter=key>`, `<parameter = key>`, `<parameter="key">`,
/// `<parameter name="key">`, `<parameter name='key'>`, `<parameter name=key>`
/// (whitespace-tolerant). The key lands in exactly one of groups 1-3.
const QWEN3_PARAMETER_OPEN: &str = r#"<parameter(?:\s*=\s*|\s+name\s*=\s*)(?:"([a-zA-Z_][a-zA-Z0-9_]*)"|'([a-zA-Z_][a-zA-Z0-9_]*)'|([a-zA-Z_][a-zA-Z0-9_]*))\s*>"#;

/// Qwen3 parameter format
/// Format: `<parameter=key>value</parameter>` (or any dialect of
/// [`QWEN3_PARAMETER_OPEN`]); the value is group 4.
fn qwen3_parameter_regex() -> &'static Regex {
    QWEN3_PARAMETER_REGEX.get_or_init(|| {
        Regex::new(&format!(
            r"{QWEN3_PARAMETER_OPEN}\s*([\s\S]*?)\s*</parameter>"
        ))
        .expect("Invalid Qwen3 parameter regex")
    })
}

/// Whether a call body carries any Qwen3 parameter tag (any dialect).
fn has_qwen3_parameter_tag(params_str: &str) -> bool {
    QWEN3_PARAMETER_OPEN_REGEX
        .get_or_init(|| {
            Regex::new(QWEN3_PARAMETER_OPEN).expect("Invalid Qwen3 parameter open regex")
        })
        .is_match(params_str)
}

/// Key of a [`qwen3_parameter_regex`] capture, whichever dialect matched.
fn qwen3_parameter_key<'a>(cap: &regex::Captures<'a>) -> &'a str {
    cap.get(1)
        .or_else(|| cap.get(2))
        .or_else(|| cap.get(3))
        .map(|m| m.as_str())
        .unwrap_or_default()
}

/// Bare function format (without tool_call wrapper)
/// Format: <function=name><parameter=key>value</parameter>...</function>
fn bare_function_regex() -> &'static Regex {
    BARE_FUNCTION_REGEX.get_or_init(|| {
        Regex::new(r"(?s)<function=([a-zA-Z_][a-zA-Z0-9_]*)>\s*([\s\S]*?)\s*</function>")
            .expect("Invalid bare function regex")
    })
}

/// OpenAI function calling format (without `<tool>` wrapper)
/// Format: <function=name>{"json":"args"}</function>
/// This is the format used by OpenAI-compatible endpoints that output function
/// calls with inline JSON arguments rather than `<parameter>` tags.
fn openai_function_regex() -> &'static Regex {
    OPENAI_FUNCTION_REGEX.get_or_init(|| {
        Regex::new(r#"(?s)<function=([a-zA-Z_][a-zA-Z0-9_]*)>\s*(\{[\s\S]*?\})\s*</function>"#)
            .expect("Invalid OpenAI function regex")
    })
}

/// Opening tag of one slot of a generic wrapper, for slot key `key` (`name`
/// or `arguments`): the `<key>` element, or a parameter opener in any
/// `QWEN3_PARAMETER_OPEN` dialect naming `key`, including the
/// separator-less `<parameterkey>` slip (0.8.4 validation, runs/review
/// turn_0042). The opener alone identifies the slot.
fn generic_wrapper_slot_open(key: &str) -> String {
    format!(
        r#"(?:<{key}>|<parameter(?:(?:\s*=\s*|\s+name\s*=\s*)(?:"{key}"|'{key}'|{key})|{key})\s*>)"#
    )
}

/// Closer of a generic-wrapper slot. Models close a slot with whichever of
/// these tags comes to mind, independent of the opener
/// (`<parameter=name>X</name>`, `<parameter=arguments>{…}</arguments>`,
/// `<name>X</parameter>`, 0.8.4 validation runs/review): the OPENER
/// identifies the slot, so any of them ends it.
const GENERIC_WRAPPER_SLOT_CLOSE: &str = r"(?:</name>|</parameter>|</arguments>)";

/// Generic wrapper whose body is exactly a name slot and an arguments slot
/// (0.8.3/0.8.4 validation, runs/long_review and runs/review):
/// `<function=tool>` + a name slot (`<name>X`, `<parameter=name>X`, any
/// parameter dialect) + an arguments slot (`<arguments>{…}` or
/// `<parameter=arguments>{…}`), each ended by any
/// `GENERIC_WRAPPER_SLOT_CLOSE`, then `</tool>` or `</function>`, and
/// nothing else in the body. Groups: 1 wrapper, 2 inner name, 3 arguments.
fn generic_wrapper_element_regex() -> &'static Regex {
    static GENERIC_WRAPPER_ELEMENT_REGEX: OnceLock<Regex> = OnceLock::new();
    GENERIC_WRAPPER_ELEMENT_REGEX.get_or_init(|| {
        Regex::new(&format!(
            r"(?s)<function=([a-zA-Z_][a-zA-Z0-9_]*)>\s*{name_open}\s*([^<]*?)\s*{close}\s*{args_open}([\s\S]*?){close}\s*(?:</tool>|</function>)",
            name_open = generic_wrapper_slot_open("name"),
            args_open = generic_wrapper_slot_open("arguments"),
            close = GENERIC_WRAPPER_SLOT_CLOSE,
        ))
        .expect("Invalid generic wrapper element regex")
    })
}

/// A [`generic_wrapper_element_regex`] match is a call only when the
/// generic-wrapper conditions of [`unwrap_generic_wrapper`] hold (a generic
/// wrapper name, an identifier-style inner name, arguments that are a JSON
/// object); anything else is left to the other families / the rejection
/// report.
fn generic_wrapper_element_call(
    cap: &regex::Captures<'_>,
    raw: String,
) -> Option<Result<ParsedToolCall>> {
    let wrapper = cap[1].trim();
    if !GENERIC_WRAPPER_NAMES.contains(&wrapper) {
        return None;
    }
    let inner_name = cap[2].trim();
    let identifier = inner_name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && inner_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !identifier {
        return None;
    }
    let arguments = parse_json_lenient(cap[3].trim()).ok()?;
    let call = unwrap_generic_wrapper(ParsedToolCall {
        tool_name: wrapper.to_string(),
        arguments: serde_json::json!({"name": inner_name, "arguments": arguments}),
        raw_text: raw,
        parse_method: ParseMethod::Xml,
    });
    (!GENERIC_WRAPPER_NAMES.contains(&call.tool_name.as_str())).then_some(Ok(call))
}

/// Cached regex for the opening tag of an XML argument element: `<tag>`.
/// Used by `parse_xml_arguments`, which finds the matching `</tag>` itself.
fn xml_element_regex() -> &'static Regex {
    XML_ELEMENT_REGEX.get_or_init(|| {
        Regex::new(r"<([a-zA-Z_][a-zA-Z0-9_]*)>").expect("Invalid XML element regex")
    })
}

fn json_block_regex() -> &'static Regex {
    JSON_BLOCK_REGEX.get_or_init(|| {
        Regex::new(r"(?s)```(?:json)?\s*(\{[^`]*\})\s*```").expect("Invalid JSON block regex")
    })
}

/// Maximum input size for the tool parser (10 MB).
/// Inputs larger than this are truncated to prevent pathological regex performance.
const MAX_TOOL_PARSER_INPUT_SIZE: usize = 10 * 1024 * 1024;

pub(crate) fn format_redacted_raw_tool_preview(raw: &str, max_chars: usize) -> String {
    crate::api::usage::redact_and_bound_preview(raw, max_chars)
}

pub(crate) fn format_redacted_tool_args_preview(
    args: &serde_json::Value,
    max_chars: usize,
) -> String {
    let scrubbed = crate::api::usage::redact_json_value_secrets(args);
    crate::api::usage::redact_and_bound_preview(&scrubbed.to_string(), max_chars)
}

/// Normalize malformed XML closing tags generated by some models.
///
/// Some models (e.g., Qwen3.5-4B) emit `arguments>` instead of `</arguments>`,
/// dropping the `</` prefix on closing tags. This function detects known tag names
/// that appear bare (not preceded by `<` or `/` or another word character) followed
/// by `>`, and rewrites them as proper closing tags before the regex parsers run.
///
/// JSON string literals are temporarily protected so that valid JSON inside
/// `<arguments>` blocks (e.g. `{"x": "name>"}`) is not corrupted by the rewrite.
fn normalize_malformed_xml(content: &str) -> String {
    let json_re = JSON_STRING_REGEX.get_or_init(|| {
        // Match a single-line JSON string literal, including escaped quotes.
        // Raw newlines are excluded (invalid in RFC 8259 JSON strings) so an
        // unmatched `"` in prose cannot invert quote state on later lines.
        Regex::new(r#""(?:[^"\\\r\n]|\\.)*""#).expect("Invalid JSON string regex")
    });
    let re = MALFORMED_CLOSE_TAG_REGEX.get_or_init(|| {
        // Match known closing-tag names followed by `>` only when the `>` is the last
        // non-whitespace token on a line or is immediately followed by another tag.
        // Require the tag name to be preceded by whitespace or line start so that `>`
        // inside JSON strings (e.g. `{"op": "a > b"}`) is not mistaken for a malformed
        // closing tag.
        Regex::new(r"(?m)(^|\s)(tool_call|arguments|parameter|function|tool|name)>(\s*(?:$|<))")
            .expect("Invalid malformed close tag regex")
    });

    // Protect JSON string literals so that valid JSON inside <arguments> blocks
    // (e.g. `{"x": "name>"}`) is not corrupted by the malformed-XML closing-tag
    // rewrite. The malformed tags we want to fix are XML envelope tags, not JSON
    // string values.
    let mut protected: Vec<String> = Vec::new();
    const PLACEHOLDER: &str = "\x00__JSON_STRING__\x00";

    let protected_content = json_re
        .replace_all(content, |caps: &regex::Captures| {
            protected.push(caps[0].to_string());
            PLACEHOLDER
        })
        .to_string();

    let normalized = re.replace_all(&protected_content, "$1</$2>$3");

    let mut result = String::with_capacity(content.len() + 16);
    let mut parts = normalized.split(PLACEHOLDER);
    if let Some(first) = parts.next() {
        result.push_str(first);
    }
    for (part, orig) in parts.zip(protected.iter()) {
        result.push_str(orig);
        result.push_str(part);
    }
    result
}

/// A span of the response that looked like a tool call but that no parser
/// could turn into an executable call. Surfaced to the model as a refused
/// call (never silently dropped): the model must learn the call did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseRejection {
    /// Best-effort name of the tool the model tried to call, when the region
    /// names one (`<function=x>`, `<name>x</name>`, `call tool="x"`).
    pub tool_name: Option<String>,
    /// Why the region was not executed, phrased for the model.
    pub reason: String,
    /// The rejected text (verbatim, may be long).
    pub raw_text: String,
}

/// One tool-call match of one syntax family, located in the parsed text.
struct Candidate {
    span: std::ops::Range<usize>,
    /// Family priority: lower wins when two families claim overlapping text.
    family: usize,
    result: Result<ParsedToolCall>,
}

/// Whether `pos` opens a line: only whitespace and [`TOOL_CALL_WRAPPERS`]
/// tokens precede it on its line.
fn at_line_start(content: &str, pos: usize) -> bool {
    let line_start = content[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
    strip_wrappers(&content[line_start..pos]).is_empty()
}

/// Record the interior byte ranges of every `<escape>...<escape>` and `"..."`
/// JSON string literal inside a FunctionGemma argument body `body` located at
/// `base_offset` within `text`, using the same `<escape>`-and-quote state
/// machine as [`extract_functiongemma_braces`] so literal `<escape>` inside
/// `"..."` never pairs with a following `<escape>` delimiter and an unmatched
/// `"` inside `<escape>...<escape>` never inverts quote state.
fn collect_fg_payload_spans(body: &str, base_offset: usize, out: &mut Vec<std::ops::Range<usize>>) {
    const FG_ESC: &str = "<escape>";
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' && body[i..].starts_with(FG_ESC) {
            let val_start = i + FG_ESC.len();
            if let Some(close_rel) = body[val_start..].find(FG_ESC) {
                let val_end = val_start + close_rel;
                if val_start < val_end {
                    out.push((base_offset + val_start)..(base_offset + val_end));
                }
                i = val_end + FG_ESC.len();
                continue;
            }
            i = val_start;
            continue;
        }
        if bytes[i] == b'"' {
            let interior_start = i + 1;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 1;
                    if i < bytes.len() {
                        i += body[i..].chars().next().map_or(1, char::len_utf8);
                    }
                    continue;
                }
                if bytes[i] == b'"' {
                    if interior_start < i {
                        out.push((base_offset + interior_start)..(base_offset + i));
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
        } else {
            i += 1;
        }
    }
}

/// Record the interior byte ranges `(open_quote + 1)..close_quote` of every
/// JSON string literal inside a balanced JSON object slice `json_slice` located
/// at `base_offset` within `text`.
fn collect_json_string_interiors(
    json_slice: &str,
    base_offset: usize,
    out: &mut Vec<std::ops::Range<usize>>,
) {
    let bytes = json_slice.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let interior_start = i + 1;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == b'"' {
                    if interior_start < i {
                        out.push((base_offset + interior_start)..(base_offset + i));
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
        } else {
            i += 1;
        }
    }
}

/// Byte ranges (relative to `text`) of the argument VALUES a call carries as
/// payload: Qwen3 `<parameter=k>VALUE</parameter>` (any dialect), Kimi
/// `<|open|>argument …<|sep|>VALUE<|close|>argument`, `<arguments>…</arguments>`,
/// DSML parameters, FunctionGemma `<escape>…<escape>` / `"…"` spans, and JSON
/// string literal interiors inside validated JSON-body tool payloads (such as
/// Inkling `<|content_invoke_tool_json|>{…}`, `<tool_call>{…}</tool_call>`,
/// `<function=name>{…}</function>`, DeepSeek JSON, fenced JSON blocks, and
/// `tool_name({…})`) so quoted `<tool>…</tool>` or `<function=…>` examples inside
/// a `file_write` string never steal or drop the enclosing tool call.
fn payload_values(text: &str) -> Vec<std::ops::Range<usize>> {
    static PARAM_OPEN: OnceLock<Regex> = OnceLock::new();
    static KIMI_ARG_OPEN: OnceLock<Regex> = OnceLock::new();
    static ARGS_OPEN: OnceLock<Regex> = OnceLock::new();
    static DSML_PARAM_OPEN: OnceLock<Regex> = OnceLock::new();
    let param_open = PARAM_OPEN.get_or_init(|| {
        Regex::new(QWEN3_PARAMETER_OPEN).expect("Invalid Qwen3 parameter open regex")
    });
    let kimi_open = KIMI_ARG_OPEN.get_or_init(|| {
        Regex::new(r#"<\|open\|>argument\s+key="[^"]+"[^<]*?<\|sep\|>"#)
            .expect("Invalid Kimi argument open regex")
    });
    let args_open =
        ARGS_OPEN.get_or_init(|| Regex::new(r"<arguments>").expect("Invalid arguments open regex"));
    let dsml_open = DSML_PARAM_OPEN.get_or_init(|| {
        Regex::new(
            r#"(?:<｜DSML｜|<\|DSML\|)parameter\s+name="[^"]+"(?:\s+string="(?:true|false)")?\s*>"#,
        )
        .expect("Invalid DSML parameter open regex")
    });
    let mut values = Vec::new();
    for (open, close, reopen) in [
        (param_open, "</parameter>", "<parameter"),
        (kimi_open, "<|close|>argument", "<|open|>argument"),
        (args_open, "</arguments>", "<arguments"),
        (dsml_open, "</｜DSML｜parameter>", "DSML｜parameter"),
        (dsml_open, "</|DSML|parameter>", "DSML|parameter"),
    ] {
        for m in open.find_iter(text) {
            let Some(len) = text[m.end()..].find(close) else {
                continue;
            };
            let value = m.end()..m.end() + len;
            if !text[value.clone()].contains(reopen) {
                values.push(value);
            }
        }
    }
    // FunctionGemma `<escape>...<escape>` and `"..."` string spans:
    // Inside extracted FunctionGemma `call:<fn>\s*{...}` bodies, scan `<escape>`
    // and `"..."` together in a single state machine so literal `<escape>` inside
    // `"..."` cannot steal a following `<escape>` delimiter. Outside those
    // extracted bodies, scan standalone `<escape>...<escape>` pairs directly so
    // unmatched `"` in surrounding prose cannot break `<escape>` protection.
    const FG_ESC: &str = "<escape>";
    let mut fg_cursor = 0usize;
    while fg_cursor < text.len() {
        let next_esc = text[fg_cursor..].find(FG_ESC).map(|r| fg_cursor + r);
        let next_call = text[fg_cursor..].find("call:").map(|r| fg_cursor + r);
        match (next_esc, next_call) {
            (None, None) => break,
            (Some(esc_pos), None) => {
                let val_start = esc_pos + FG_ESC.len();
                let Some(close_rel) = text[val_start..].find(FG_ESC) else {
                    break;
                };
                let val_end = val_start + close_rel;
                if val_start < val_end {
                    values.push(val_start..val_end);
                }
                fg_cursor = val_end + FG_ESC.len();
            }
            (Some(esc_pos), Some(call_pos)) if esc_pos < call_pos => {
                let val_start = esc_pos + FG_ESC.len();
                let Some(close_rel) = text[val_start..].find(FG_ESC) else {
                    fg_cursor = val_start;
                    continue;
                };
                let val_end = val_start + close_rel;
                if val_start < val_end {
                    values.push(val_start..val_end);
                }
                fg_cursor = val_end + FG_ESC.len();
            }
            (_, Some(call_pos)) => {
                let boundary_ok = call_pos == 0
                    || text[..call_pos]
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_ascii_alphanumeric() && c != '_');
                let after_call = call_pos + "call:".len();
                if boundary_ok {
                    let name_len = text[after_call..]
                        .bytes()
                        .take_while(|b| {
                            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
                        })
                        .count();
                    let name = &text[after_call..after_call + name_len];
                    let valid_name = !name.is_empty()
                        && (name.as_bytes()[0].is_ascii_alphabetic() || name.as_bytes()[0] == b'_');
                    if valid_name {
                        let after_name = &text[after_call + name_len..];
                        let ws_before_brace = after_name.len() - after_name.trim_start().len();
                        let brace_pos = after_call + name_len + ws_before_brace;
                        if let Some((body, rel_after)) =
                            extract_functiongemma_braces(&text[brace_pos..])
                        {
                            collect_fg_payload_spans(body, brace_pos + 1, &mut values);
                            fg_cursor = brace_pos + rel_after;
                            continue;
                        }
                    }
                }
                fg_cursor = after_call;
            }
        }
    }

    // JSON string literal interiors inside every balanced `{...}` JSON object
    // candidate in `text` (covering Inkling `<|content_invoke_tool_json|>{...}`,
    // `<tool_call>{...}</tool_call>`, `<function=name>{...}</function>`,
    // DeepSeek `<｜tool▁call▁begin｜>` / `<|tool_call_begin|>`, fenced JSON
    // blocks, and plain `tool_name({...})`, even when preceded by prose `{...}`).
    let mut brace_cur = 0usize;
    while let Some(rel) = text[brace_cur..].find('{') {
        let brace_pos = brace_cur + rel;
        if let Some((json_str, rel_end)) = extract_json_balanced(&text[brace_pos..]) {
            if let Ok(val) = parse_json_lenient(json_str) {
                if val.is_object() {
                    collect_json_string_interiors(json_str, brace_pos, &mut values);
                    brace_cur = brace_pos + rel_end;
                    continue;
                }
            }
        }
        brace_cur = brace_pos + 1;
    }

    values
}

/// Where a match at `span` runs into ANOTHER call: the first line-start
/// [`TOOL_CALL_OPENERS`] token inside the match that follows real payload
/// (not just the match's own opening tokens — `<tool_call>` directly
/// followed by `<function=x>` is one head). A lazy match that runs past such
/// an opener started at a prose example and swallowed the next real call.
///
/// An opener inside one of the call's own argument values (see
/// [`payload_values`]) is payload, not structure: a `file_write` of XML or
/// of docs about the tool syntax is still one call.
fn inner_call_opener(content: &str, span: &std::ops::Range<usize>) -> Option<usize> {
    static FUNCTION_TAG: OnceLock<Regex> = OnceLock::new();
    let function_tag = FUNCTION_TAG
        .get_or_init(|| Regex::new(r"<function=[^<>\s]*>?").expect("Invalid function tag regex"));
    let text = &content[span.clone()];
    let values = payload_values(text);
    let mut inner: Vec<usize> = TOOL_CALL_OPENERS
        .iter()
        .flat_map(|opener| text.match_indices(opener).map(|(p, _)| p))
        .filter(|&p| p > 0 && at_line_start(content, span.start + p))
        .filter(|&p| !in_spans(p, &values))
        .collect();
    inner.sort_unstable();
    inner.into_iter().find(|&p| {
        let mut head = function_tag.replace_all(&text[..p], "").to_string();
        for opener in TOOL_CALL_OPENERS {
            head = head.replace(opener, "");
        }
        !strip_wrappers(&head).is_empty()
    })
}

/// Every match of `regex` that can be a live call, found left to right:
/// - a match that STARTS inside markdown code (`code`: inline spans and
///   fences) is a quoted example, never a call — the scan resumes after that
///   code span, so the example cannot swallow the call that follows it;
/// - a match that runs into another call's opener (see [`inner_call_opener`])
///   is not a call either — the scan resumes AT that inner opener.
///
/// Families whose syntax IS a code fence (JSON blocks) do not use this.
fn live_matches<'c>(
    content: &'c str,
    regex: &Regex,
    code: &[std::ops::Range<usize>],
) -> Vec<regex::Captures<'c>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= content.len() {
        let Some(cap) = regex.captures_at(content, pos) else {
            break;
        };
        let whole = cap.get(0).expect("regex group 0 always matches");
        if let Some(span) = code.iter().find(|s| s.contains(&whole.start())) {
            pos = span.end.max(whole.start() + 1);
        } else if let Some(p) = inner_call_opener(content, &whole.range()) {
            pos = whole.start() + p;
        } else {
            pos = whole.end().max(whole.start() + 1);
            out.push(cap);
            continue;
        }
        while pos < content.len() && !content.is_char_boundary(pos) {
            pos += 1;
        }
    }
    out
}

/// Run one regex family over the whole text (live matches only, see
/// [`live_matches`]). `build` returns `None` for a match that is not a tool
/// call at all (e.g. a JSON block without a name).
fn regex_family(
    content: &str,
    regex: &Regex,
    family: usize,
    code: &[std::ops::Range<usize>],
    build: impl Fn(&regex::Captures<'_>, String) -> Option<Result<ParsedToolCall>>,
) -> Vec<Candidate> {
    live_matches(content, regex, code)
        .into_iter()
        .filter_map(|cap| {
            let whole = cap.get(0)?;
            let raw = whole.as_str().to_string();
            build(&cap, raw).map(|result| Candidate {
                span: whole.range(),
                family,
                result,
            })
        })
        .collect()
}

/// `<tool>`-wrapped families whose body is `name` + `<arguments>` (groups 1, 2).
fn xml_name_args_call(cap: &regex::Captures<'_>, raw: String) -> Option<Result<ParsedToolCall>> {
    let name = cap[1].trim().to_string();
    Some(
        parse_xml_arguments(cap[2].trim()).map(|arguments| ParsedToolCall {
            tool_name: name,
            arguments,
            raw_text: raw,
            parse_method: ParseMethod::Xml,
        }),
    )
}

/// Qwen3 `<function=name>` + `<parameter=…>` families (groups 1, 2).
fn qwen3_function_call(cap: &regex::Captures<'_>, raw: String) -> Option<Result<ParsedToolCall>> {
    let name = resolve_qwen_tool_name(&cap[1], &cap[2]);
    Some(
        parse_qwen3_parameters(&cap[1], &cap[2]).map(|arguments| ParsedToolCall {
            tool_name: name,
            arguments,
            raw_text: raw,
            parse_method: ParseMethod::Xml,
        }),
    )
}

fn tool_call_json_regex() -> &'static Regex {
    static TOOL_CALL_JSON_REGEX: OnceLock<Regex> = OnceLock::new();
    TOOL_CALL_JSON_REGEX.get_or_init(|| {
        Regex::new(r"(?s)<tool_call>\s*(\{.*?\})\s*</tool_call>")
            .expect("Invalid tool_call JSON regex")
    })
}

/// Every supported syntax family, matched over the WHOLE text, in priority
/// order (the order in which the families used to be tried one after the
/// other). Priority only matters when two families claim overlapping text.
fn collect_candidates(content: &str) -> Vec<Candidate> {
    let code = markdown_code_spans(content);
    let mut all = Vec::new();
    let xml_families: [&Regex; 6] = [
        xml_tool_regex(),
        xml_tool_alt_regex(),
        xml_tool_alt2_regex(),
        xml_tool_function_regex(),
        xml_tool_function_tag_regex(),
        // Qwen's missing </arguments> variant: <tool><name>x</name><arguments>{...}</tool></tool>
        xml_tool_missing_args_close_regex(),
    ];
    for (family, regex) in xml_families.into_iter().enumerate() {
        all.extend(regex_family(
            content,
            regex,
            family,
            &code,
            xml_name_args_call,
        ));
    }
    // <tool_call><function=name><parameter=key>value</parameter>...</function></tool_call>
    all.extend(regex_family(
        content,
        qwen3_tool_call_regex(),
        6,
        &code,
        qwen3_function_call,
    ));
    // <tool_call>{"name": "tool", "arguments": {...}}</tool_call> (Qwen3.5 / sglang)
    all.extend(regex_family(
        content,
        tool_call_json_regex(),
        7,
        &code,
        |cap, raw| match parse_json_lenient(cap[1].trim()) {
            Ok(json) => {
                let name = json
                    .get("name")
                    .or(json.get("tool"))
                    .or(json.get("function"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())?;
                let arguments = json
                    .get("arguments")
                    .or(json.get("args"))
                    .or(json.get("parameters"))
                    .cloned()
                    .unwrap_or(serde_json::json!({}));
                Some(Ok(ParsedToolCall {
                    tool_name: name,
                    arguments,
                    raw_text: raw,
                    parse_method: ParseMethod::Json,
                }))
            }
            Err(e) => Some(Err(anyhow::anyhow!("Invalid JSON in <tool_call>: {}", e))),
        },
    ));
    // <function=tool><name>X</name><arguments>{…}</arguments></tool> (or a
    // `<parameter name="name">X</parameter>` header, or a `</function>`
    // close): the generic wrapper written with an `<arguments>` element.
    all.extend(regex_family(
        content,
        generic_wrapper_element_regex(),
        GENERIC_WRAPPER_FAMILY,
        &code,
        generic_wrapper_element_call,
    ));
    // <function=name>{"key": "value"}</function>. Outranks the bare function
    // family: both share the `<function=name>…</function>` structure, but this
    // variant carries inline JSON while the bare variant uses <parameter> tags.
    all.extend(regex_family(
        content,
        openai_function_regex(),
        9,
        &code,
        |cap, raw| {
            let name = cap[1].trim().to_string();
            Some(
                parse_json_lenient(cap[2].trim())
                    .map(|arguments| ParsedToolCall {
                        tool_name: name,
                        arguments,
                        raw_text: raw,
                        parse_method: ParseMethod::Xml,
                    })
                    .map_err(|e| anyhow::anyhow!("Invalid JSON in OpenAI function call: {}", e)),
            )
        },
    ));
    // <function=name><parameter=key>value</parameter>...</function>
    all.extend(regex_family(
        content,
        bare_function_regex(),
        10,
        &code,
        qwen3_function_call,
    ));
    for (family, found) in [
        (11, try_parse_kimi_tools(content, &code)),
        (12, try_parse_deepseek_tools(content, &code)),
        (13, try_parse_functiongemma_tools(content, &code)),
        (14, try_parse_inkling2_tools(content, &code)),
        // Fenced JSON blocks are code by construction (not filtered by
        // `code`): `[^`]*` already stops a match at the next fence, so one
        // block cannot swallow another.
        (15, try_parse_json_blocks(content)),
        (16, try_parse_plain_function_calls(content, &code)),
    ] {
        for (result, span) in found.unwrap_or_default() {
            all.push(Candidate {
                span,
                family,
                result,
            });
        }
    }
    all
}

/// Family number of the generic-wrapper family (`generic_wrapper_element_regex`).
const GENERIC_WRAPPER_FAMILY: usize = 8;
/// Family number of Google FunctionGemma (`<start_function_call>call:...<end_function_call>`).
const FUNCTIONGEMMA_FAMILY: usize = 13;

/// Resolve overlapping candidates: every piece of text is claimed by at most
/// one call. Higher-priority families claim first (on overlap the family that
/// used to be tried first wins); the survivors are returned in text order.
///
/// Exception: a generic-wrapper candidate claims before every other family.
/// It exists only when its strict conditions hold (generic wrapper, exactly an
/// identifier name slot plus a JSON-object arguments slot), so it is always
/// the intended call; the Qwen3 `<tool_call>` family would otherwise claim the
/// same text and read `<parameter=name>X</name>…</parameter>` as one `name`
/// value, dispatching the non-tool `tool` (0.8.4 runs/review turn_0049).
///
/// First, a candidate that lies wholly inside an argument value of another
/// parsed call (see [`payload_values`]) is that call's payload — a
/// `file_write` of docs that quote a complete call — and never a call.
fn resolve_overlaps(content: &str, candidates: Vec<Candidate>) -> Vec<Candidate> {
    let values: Vec<std::ops::Range<usize>> = candidates
        .iter()
        .filter(|c| c.result.is_ok())
        .flat_map(|c| {
            let start = c.span.start;
            payload_values(&content[c.span.clone()])
                .into_iter()
                .map(move |v| start + v.start..start + v.end)
        })
        .collect();
    let mut candidates: Vec<Candidate> = candidates
        .into_iter()
        .filter(|c| {
            !values
                .iter()
                .any(|v| v.start <= c.span.start && c.span.end <= v.end)
        })
        .collect();
    candidates.sort_by_key(|c| (c.family != GENERIC_WRAPPER_FAMILY, c.family, c.span.start));
    let mut kept: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        let overlaps = kept
            .iter()
            .any(|k| candidate.span.start < k.span.end && k.span.start < candidate.span.end);
        if !overlaps {
            kept.push(candidate);
        }
    }
    kept.sort_by_key(|c| c.span.start);
    kept
}

/// Generic wrapper names models put in the function slot while carrying the
/// real tool in a `name` parameter: `<function=tool><parameter=name>X</parameter>
/// <parameter=arguments>{…}</parameter></function>`.
const GENERIC_WRAPPER_NAMES: &[&str] = &["tool", "tool_call", "function", "call"];

/// Unwrap a generic-wrapper call to the real tool: when the tool name is one
/// of [`GENERIC_WRAPPER_NAMES`] and the arguments are exactly `name` (a
/// string) plus `arguments` (a JSON object, or a string holding one).
fn unwrap_generic_wrapper(mut call: ParsedToolCall) -> ParsedToolCall {
    if !GENERIC_WRAPPER_NAMES.contains(&call.tool_name.trim()) {
        return call;
    }
    let Some(obj) = call.arguments.as_object() else {
        return call;
    };
    if obj.len() != 2 {
        return call;
    }
    let Some(inner_name) = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|n| !n.is_empty())
    else {
        return call;
    };
    let inner_args = match obj.get("arguments") {
        Some(v @ serde_json::Value::Object(_)) => v.clone(),
        Some(serde_json::Value::String(s)) => match parse_json_lenient(s.trim()) {
            Ok(v @ serde_json::Value::Object(_)) => v,
            Ok(serde_json::Value::String(inner)) => match parse_json_lenient(inner.trim()) {
                Ok(v @ serde_json::Value::Object(_)) => v,
                _ => return call,
            },
            _ => return call,
        },
        _ => return call,
    };
    call.tool_name = inner_name.to_string();
    call.arguments = inner_args;
    call
}

/// Byte ranges of markdown code: fenced blocks (```/~~~, to the closing fence)
/// and inline backtick spans. Text inside is quoted, never a live tool call or
/// reasoning marker.
///
/// A fence that never closes ends at the first line inside it that starts
/// with a tool-call opener (or at the end of text when there is none). Running
/// it to the end hid every later call from the parser, the rejection reporter
/// and the malformed-call detector at once, so a reply that left a fence open
/// silently read as a tool-less answer (review C6, 0.9.1). Closed fences are
/// unchanged: quoted example calls inside them stay quoted.
pub(crate) fn markdown_code_spans(content: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let bytes = content.as_bytes();
    let mut line_start = 0usize;
    let mut fence: Option<(usize, &str)> = None; // (start, marker)
                                                 // Start of the first line in the open fence that begins with an opener.
    let mut first_opener_line: Option<usize> = None;
    loop {
        while line_start < content.len() {
            let line_end = content[line_start..]
                .find('\n')
                .map(|i| line_start + i + 1)
                .unwrap_or(content.len());
            let line = &content[line_start..line_end];
            let trimmed = line.trim_start();
            match fence {
                Some((start, marker)) => {
                    if trimmed.starts_with(marker) {
                        spans.push(start..line_end);
                        fence = None;
                    } else if first_opener_line.is_none()
                        && TOOL_CALL_OPENERS.iter().any(|o| trimmed.starts_with(o))
                    {
                        first_opener_line = Some(line_start);
                    }
                }
                None => {
                    if trimmed.starts_with("```") {
                        fence = Some((line_start, "```"));
                        first_opener_line = None;
                    } else if trimmed.starts_with("~~~") {
                        fence = Some((line_start, "~~~"));
                        first_opener_line = None;
                    } else {
                        // Inline code spans on this line: a run of N backticks
                        // closed by the next run of exactly N backticks.
                        let mut i = line_start;
                        while i < line_end {
                            if bytes[i] != b'`' {
                                i += 1;
                                continue;
                            }
                            let open_start = i;
                            while i < line_end && bytes[i] == b'`' {
                                i += 1;
                            }
                            let run = i - open_start;
                            let mut j = i;
                            let mut closed = None;
                            while j < line_end {
                                if bytes[j] == b'`' {
                                    let close_start = j;
                                    while j < line_end && bytes[j] == b'`' {
                                        j += 1;
                                    }
                                    if j - close_start == run {
                                        closed = Some(j);
                                        break;
                                    }
                                } else {
                                    j += 1;
                                }
                            }
                            if let Some(end) = closed {
                                spans.push(open_start..end);
                                i = end;
                            }
                        }
                    }
                }
            }
            line_start = line_end;
        }
        if let Some((start, _)) = fence {
            if let Some(resume_pos) = first_opener_line {
                // Re-scan from `first_opener_line` with `fence = None` so inline
                // backticks and subsequent inner fences are parsed consistently.
                spans.push(start..resume_pos);
                fence = None;
                first_opener_line = None;
                line_start = resume_pos;
                continue;
            }
            spans.push(start..content.len());
        }
        break;
    }
    spans
}

/// `content` with every markdown code span (see [`markdown_code_spans`])
/// replaced by one space: the prose a tool-markup check may look at. Quoted
/// syntax is never a call attempt.
pub(crate) fn outside_markdown_code(content: &str) -> String {
    let mut prose = String::with_capacity(content.len());
    let mut cursor = 0;
    for span in markdown_code_spans(content) {
        prose.push_str(&content[cursor..span.start]);
        prose.push(' ');
        cursor = span.end;
    }
    prose.push_str(&content[cursor..]);
    prose
}

fn in_spans(pos: usize, spans: &[std::ops::Range<usize>]) -> bool {
    spans.iter().any(|s| s.contains(&pos))
}

/// Openers of a tool-call region in any supported syntax.
pub(crate) const TOOL_CALL_OPENERS: &[&str] = &[
    "<tool_call>",
    "<tool>",
    "<function=",
    "<|open|>call ",
    "<｜tool▁call▁begin｜>",
    "<|tool_call_begin|>",
    "<｜DSML｜invoke",
    "<|DSML|invoke",
    "<start_function_call>",
    "<|content_invoke_tool_json|>",
];

/// Whether streamed text has started a tool call in ANY supported syntax
/// (the parser's own openers, plus the `<tool` prefix and Kimi's
/// `<|open|>tools` section). One definition for every "is a call in
/// flight?" question, so Kimi and bare-Qwen calls are not mistaken for
/// prose (review, 0.9.1).
pub(crate) fn text_opens_tool_call(text: &str) -> bool {
    text.contains("<tool")
        || text.contains("<|open|>tools")
        || text.contains("<｜tool▁calls▁begin｜>")
        || text.contains("<|tool_calls_begin|>")
        || text.contains("<｜DSML｜function_calls>")
        || text.contains("<|DSML|function_calls>")
        || text.contains("<start_function_call>")
        || text.contains("<|content_invoke_tool_json|>")
        || TOOL_CALL_OPENERS.iter().any(|o| text.contains(o))
}

/// Wrapper tokens that carry no call on their own (a stray `</tool_call>`
/// after a parsed call, a `<tool_call>` directly around a parsed call, or
/// Inkling's `<|message_model|>` / `<|end_message|>` turn framing).
const TOOL_CALL_WRAPPERS: &[&str] = &[
    "<tool_call>",
    "</tool_call>",
    "</tool>",
    "</function>",
    "<|open|>tools<|sep|>",
    "<|close|>tools<|sep|>",
    "<|close|>tools",
    "<｜tool▁calls▁begin｜>",
    "<｜tool▁calls▁end｜>",
    "<|tool_calls_begin|>",
    "<|tool_calls_end|>",
    "<｜DSML｜function_calls>",
    "</｜DSML｜function_calls>",
    "<|DSML|function_calls>",
    "</|DSML|function_calls>",
    "<|message_model|>",
    "<|end_message|>",
    "<start_function_call>",
    "<end_function_call>",
];

fn strip_wrappers(text: &str) -> String {
    let mut out = text.to_string();
    for w in TOOL_CALL_WRAPPERS {
        out = out.replace(w, "");
    }
    out.trim().to_string()
}

/// Best-effort name of the tool a rejected region tried to call.
fn guess_rejected_tool_name(region: &str) -> Option<String> {
    static NAME_REGEX: OnceLock<Regex> = OnceLock::new();
    let re = NAME_REGEX.get_or_init(|| {
        Regex::new(
            r#"<function=([A-Za-z_][A-Za-z0-9_]*)|<name>\s*([A-Za-z_][A-Za-z0-9_]*)\s*</name>|<parameter=name>\s*([A-Za-z_][A-Za-z0-9_]*)\s*</parameter>|call\s+tool="([^"]+)"|(?:<｜tool▁call▁begin｜>|<\|tool_call_begin\|>|<｜tool▁sep｜>|<\|tool_sep\|>)\s*([A-Za-z_][A-Za-z0-9_]*)|(?:<｜DSML｜|<\|DSML\|)invoke\s+name="([^"]+)"|(?:<start_function_call>\s*)?\bcall:([A-Za-z_][A-Za-z0-9_.-]*)|<\|content_invoke_tool_json\|>\s*\{[\s\S]*?"name"\s*:\s*"([^"]+)""#,
        )
        .expect("Invalid rejected-name regex")
    });
    let mut generic = None;
    for cap in re.captures_iter(region) {
        let name = (1..=8)
            .find_map(|i| cap.get(i))
            .map(|m| m.as_str().to_string())?;
        if GENERIC_WRAPPER_NAMES.contains(&name.as_str()) {
            generic.get_or_insert(name);
        } else {
            return Some(name);
        }
    }
    generic
}

const REJECTION_FORMAT_HINT: &str =
    "Re-issue it as <tool><name>TOOL_NAME</name><arguments>{JSON object}</arguments></tool>.";

fn rejection_preview(raw: &str) -> String {
    const MAX: usize = 200;
    crate::api::usage::redact_and_bound_preview(raw.trim(), MAX)
}

fn rejection_tail_preview(raw: &str) -> String {
    const MAX: usize = 120;
    const SCRUB_WINDOW: usize = 1024;
    let raw = raw.trim();
    let window = if raw.len() > SCRUB_WINDOW {
        &raw[raw.ceil_char_boundary(raw.len() - SCRUB_WINDOW)..]
    } else {
        raw
    };
    let scrubbed = crate::api::usage::redact_and_bound_preview(window, SCRUB_WINDOW);
    if scrubbed.len() <= MAX && raw.len() <= MAX {
        scrubbed
    } else if scrubbed.len() <= MAX {
        format!("…{scrubbed}")
    } else {
        let start = scrubbed.ceil_char_boundary(scrubbed.len() - MAX);
        format!("…{}", &scrubbed[start..])
    }
}

fn is_truncated_inkling2_region(trimmed: &str) -> bool {
    const MARKER: &str = "<|content_invoke_tool_json|>";
    let Some(idx) = trimmed.rfind(MARKER) else {
        return false;
    };
    let after = trimmed[idx + MARKER.len()..].trim_start();
    if after.is_empty() {
        return true;
    }
    if after.starts_with('{') {
        extract_json_balanced(after).is_none()
    } else {
        !after.contains("<|end_message|>")
    }
}

/// True when an unparsed tool-call region opens a call tag whose matching
/// closing tag never appeared before the end of the region (e.g. when the
/// upstream server cuts the stream mid-call on a repetition stop sequence or
/// token limit).
fn is_truncated_tool_call_region(raw: &str) -> bool {
    let trimmed = raw.trim();
    (trimmed.contains("<tool>") && !trimmed.contains("</tool>"))
        || (trimmed.contains("<tool_call>")
            && !trimmed.contains("</tool_call>")
            && !trimmed.contains("</tool>"))
        || (trimmed.contains("<function=")
            && !trimmed.contains("</function>")
            && !trimmed.contains("</tool>"))
        || (trimmed.contains("<|open|>call ") && !trimmed.contains("<|close|>call"))
        || ((trimmed.contains("<｜tool▁call▁begin｜>") || trimmed.contains("<|tool_call_begin|>"))
            && !trimmed.contains("<｜tool▁call▁end｜>")
            && !trimmed.contains("<|tool_call_end|>"))
        || ((trimmed.contains("<｜DSML｜invoke") || trimmed.contains("<|DSML|invoke"))
            && !trimmed.contains("</｜DSML｜invoke")
            && !trimmed.contains("</|DSML|invoke"))
        || (trimmed.contains("<start_function_call>") && !trimmed.contains("<end_function_call>"))
        || is_truncated_inkling2_region(trimmed)
}

/// Regions outside every claimed span that open like a tool call (a
/// [`TOOL_CALL_OPENERS`] token at line start, outside markdown code) but that
/// no parser accepted. Prose and quoted code never produce a rejection.
fn find_unparsed_regions(
    content: &str,
    claimed: &[std::ops::Range<usize>],
) -> Vec<std::ops::Range<usize>> {
    let code = markdown_code_spans(content);
    let mut openers: Vec<usize> = Vec::new();
    for opener in TOOL_CALL_OPENERS {
        for (pos, _) in content.match_indices(opener) {
            if in_spans(pos, claimed) || in_spans(pos, &code) {
                continue;
            }
            let line_start = content[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
            // Only wrapper tokens (or nothing) may precede the opener on its line.
            if !strip_wrappers(&content[line_start..pos]).is_empty() {
                continue;
            }
            openers.push(pos);
        }
    }
    openers.sort_unstable();
    openers.dedup();

    let mut regions: Vec<std::ops::Range<usize>> = Vec::new();
    for &pos in &openers {
        if let Some(last) = regions.last_mut() {
            // `<tool_call>` directly followed by `<function=…>` is ONE call.
            if pos <= last.end || strip_wrappers(&content[last.start..pos]).is_empty() {
                continue;
            }
        }
        let next_claim = claimed
            .iter()
            .map(|s| s.start)
            .filter(|&s| s > pos)
            .min()
            .unwrap_or(content.len());
        regions.push(pos..next_claim);
    }
    // Split regions at later openers that start a new call, and keep only
    // regions that carry more than wrapper tokens.
    let mut split: Vec<std::ops::Range<usize>> = Vec::new();
    for region in regions {
        let mut start = region.start;
        let inner: Vec<usize> = openers
            .iter()
            .copied()
            .filter(|&p| p > region.start && p < region.end)
            .collect();
        for p in inner {
            if !strip_wrappers(&content[start..p]).is_empty()
                && (content[p..].starts_with("<tool_call>")
                    || content[p..].starts_with("<tool>")
                    || content[p..].starts_with("<start_function_call>")
                    || content[p..].starts_with("<|content_invoke_tool_json|>"))
            {
                split.push(start..p);
                start = p;
            }
        }
        split.push(start..region.end);
    }
    split
        .into_iter()
        .filter(|r| !strip_wrappers(&content[r.clone()]).is_empty())
        .collect()
}

/// Parse content for tool calls using multiple strategies.
///
/// Every supported syntax family is matched over the whole text, overlapping
/// matches resolve to one call (two parsers never both claim the same text),
/// and the calls come back in text order — so a response that mixes syntaxes
/// yields every call, not only the first family's. An identical call restated
/// immediately back-to-back in another syntax executes once, while non-adjacent
/// repeats after an intervening call (such as read-after-write verification)
/// are preserved. Text that opens like a tool call but that no parser accepts
/// is reported in [`ParseResult::rejections`].
pub fn parse_tool_calls(content: &str) -> ParseResult {
    // Enforce maximum input size to prevent pathological regex performance.
    // Use char-boundary-safe truncation to avoid panics on multi-byte UTF-8.
    let content = if content.len() > MAX_TOOL_PARSER_INPUT_SIZE {
        &content[..content.floor_char_boundary(MAX_TOOL_PARSER_INPUT_SIZE)]
    } else {
        content
    };

    // Fix malformed closing tags (e.g., `arguments>` → `</arguments>`)
    // before running the regex parsers.
    let content = normalize_malformed_xml(content);
    let content = content.as_str();

    let mut result = ParseResult {
        tool_calls: Vec::new(),
        text_content: String::new(),
        parse_errors: Vec::new(),
        rejections: Vec::new(),
    };

    // Warn about unclosed tool tags (common with Qwen3.5 quantized models)
    if content.contains("<tool>") && !content.contains("</tool>") {
        tracing::warn!(
            "Unclosed <tool> tag detected — tool call may be lost. Content preview: {}",
            format_redacted_raw_tool_preview(content, 300)
        );
    }

    let kept = resolve_overlaps(content, collect_candidates(content));
    let claimed: Vec<std::ops::Range<usize>> = kept.iter().map(|c| c.span.clone()).collect();
    let unparsed_regions = find_unparsed_regions(content, &claimed);

    // Parser errors (e.g. invalid JSON inside <tool_call>) and regions no
    // parser accepted, in text order.
    let mut rejected: Vec<(usize, ParseRejection)> = Vec::new();
    // Spans removed from the text content: the executed calls, and restated
    // duplicates of them.
    let mut removed: Vec<std::ops::Range<usize>> = Vec::new();
    let mut last_accepted: Option<(usize, std::ops::Range<usize>, String, serde_json::Value)> =
        None;
    for candidate in kept {
        match candidate.result {
            Ok(call) => {
                let call = unwrap_generic_wrapper(call);
                removed.push(candidate.span.clone());
                let has_intervening_unparsed =
                    last_accepted.as_ref().is_some_and(|(_, prev_span, _, _)| {
                        unparsed_regions
                            .iter()
                            .any(|r| r.start >= prev_span.end && r.end <= candidate.span.start)
                    });
                let whitespace_or_wrappers_only_between =
                    last_accepted.as_ref().is_some_and(|(_, prev_span, _, _)| {
                        content
                            .get(prev_span.end..candidate.span.start)
                            .is_some_and(|between| {
                                between.trim().is_empty() || strip_wrappers(between).is_empty()
                            })
                    });
                // An identical call restated immediately back-to-back in another
                // syntax family (or stuttered immediately back-to-back by
                // FunctionGemma) with only whitespace (or stray outer container
                // wrapper tokens) between the two spans runs once while still
                // claiming its text span. Intervening prose or an intervening
                // call (e.g. read -> write/edit -> read) breaks adjacency so
                // both calls run.
                let adjacent_duplicate = !has_intervening_unparsed
                    && whitespace_or_wrappers_only_between
                    && last_accepted.as_ref().is_some_and(
                        |(prev_family, _, prev_name, prev_args)| {
                            (*prev_family != candidate.family
                                || candidate.family == FUNCTIONGEMMA_FAMILY)
                                && *prev_name == call.tool_name
                                && *prev_args == call.arguments
                        },
                    );
                if adjacent_duplicate {
                    if let Some((prev_family, prev_span, _, _)) = last_accepted.as_mut() {
                        *prev_family = candidate.family;
                        *prev_span = candidate.span;
                    }
                    tracing::debug!(
                        "Dropping restated or back-to-back duplicate of '{}'",
                        format_redacted_raw_tool_preview(&call.tool_name, 120)
                    );
                    continue;
                }
                last_accepted = Some((
                    candidate.family,
                    candidate.span,
                    call.tool_name.clone(),
                    call.arguments.clone(),
                ));
                result.tool_calls.push(call);
            }
            Err(e) => {
                // Any intervening failed tool-call attempt breaks adjacency so a
                // subsequent repeat is never collapsed into an earlier call.
                last_accepted = None;
                let raw = &content[candidate.span.clone()];
                let safe_err = crate::api::usage::redact_and_bound_preview(&e.to_string(), 300);
                result
                    .parse_errors
                    .push(format!("Tool call parse error: {}", safe_err));
                rejected.push((
                    candidate.span.start,
                    ParseRejection {
                        tool_name: guess_rejected_tool_name(raw),
                        reason: format!(
                            "Tool call NOT executed: it could not be parsed ({}). {} Call text: {}",
                            safe_err,
                            REJECTION_FORMAT_HINT,
                            rejection_preview(raw)
                        ),
                        raw_text: raw.to_string(),
                    },
                ));
            }
        }
    }
    for region in &unparsed_regions {
        let raw = &content[region.clone()];
        let tool_name = guess_rejected_tool_name(raw);
        let what = tool_name
            .as_deref()
            .map(|n| format!("a call to '{}'", n))
            .unwrap_or_else(|| "a tool call".to_string());
        result.parse_errors.push(format!(
            "Unparsed tool-call markup: {}",
            rejection_preview(raw)
        ));
        let reason = if is_truncated_tool_call_region(raw) {
            format!(
                "Tool call NOT executed: {} was truncated mid-stream before its closing tag (malformed or mixed syntax: missing </arguments></tool> after {} chars; cut off at: {}). Avoid long runs of repeated box-drawing characters (e.g. '────' or '════') that trigger server stop sequences, or write the file in smaller sections. {} Call text: {}",
                what,
                raw.len(),
                rejection_tail_preview(raw),
                REJECTION_FORMAT_HINT,
                rejection_preview(raw)
            )
        } else {
            format!(
                "Tool call NOT executed: {} was written in a malformed or mixed syntax that no parser accepts. {} Call text: {}",
                what,
                REJECTION_FORMAT_HINT,
                rejection_preview(raw)
            )
        };
        rejected.push((
            region.start,
            ParseRejection {
                tool_name,
                reason,
                raw_text: raw.to_string(),
            },
        ));
    }
    rejected.sort_by_key(|(start, _)| *start);
    result.rejections = rejected.into_iter().map(|(_, r)| r).collect();

    // Text content: everything outside the executed calls, minus the Kimi /
    // FunctionGemma container tokens that wrap them.
    removed.sort_by_key(|r| r.start);
    let strip_fg_wrappers = !result.tool_calls.is_empty()
        && (content.contains("<start_function_call>") || content.contains("<end_function_call>"));
    let code_spans = if strip_fg_wrappers {
        markdown_code_spans(content)
    } else {
        Vec::new()
    };
    let mut text = String::with_capacity(content.len());
    let mut cursor = 0;
    for span in removed {
        if span.start > cursor {
            if strip_fg_wrappers {
                push_stripping_fg_wrappers(
                    &mut text,
                    content,
                    cursor..span.start,
                    &code_spans,
                    &unparsed_regions,
                );
            } else {
                text.push_str(&content[cursor..span.start]);
            }
        }
        cursor = cursor.max(span.end);
    }
    let tail_start = cursor.min(content.len());
    if strip_fg_wrappers {
        push_stripping_fg_wrappers(
            &mut text,
            content,
            tail_start..content.len(),
            &code_spans,
            &unparsed_regions,
        );
    } else {
        text.push_str(&content[tail_start..]);
    }
    if content.contains("call tool=") {
        for token in [
            "<|open|>tools<|sep|>",
            "<|close|>tools<|sep|>",
            "<|close|>tools",
            "<|close|>message<|sep|>",
            "<|close|>message",
        ] {
            text = text.replace(token, "");
        }
    }
    if content.contains("tool▁call") || content.contains("tool_call_") || content.contains("DSML")
    {
        for token in [
            "<｜tool▁calls▁begin｜>",
            "<｜tool▁calls▁end｜>",
            "<|tool_calls_begin|>",
            "<|tool_calls_end|>",
            "<｜DSML｜function_calls>",
            "</｜DSML｜function_calls>",
            "<|DSML|function_calls>",
            "</|DSML|function_calls>",
        ] {
            text = text.replace(token, "");
        }
    }
    if content.contains("<|content_invoke_tool_json|>") {
        for token in ["<|message_model|>", "<|end_message|>"] {
            text = text.replace(token, "");
        }
    }
    result.text_content = text.trim().to_string();

    result
}

/// A parsed (or failed) call with the byte span of the text it came from.
type SpannedCall = (Result<ParsedToolCall>, std::ops::Range<usize>);

fn push_stripping_fg_wrappers(
    out: &mut String,
    content: &str,
    range: std::ops::Range<usize>,
    code: &[std::ops::Range<usize>],
    unparsed: &[std::ops::Range<usize>],
) {
    const START_TAG: &str = "<start_function_call>";
    const END_TAG: &str = "<end_function_call>";
    let mut pos = range.start;
    while pos < range.end {
        let slice = &content[pos..range.end];
        let next_start = slice.find(START_TAG).map(|r| (r, START_TAG.len()));
        let next_end = slice.find(END_TAG).map(|r| (r, END_TAG.len()));
        let next_tag = match (next_start, next_end) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some((rel, tag_len)) = next_tag else {
            out.push_str(slice);
            break;
        };
        let abs_tag = pos + rel;
        out.push_str(&content[pos..abs_tag]);
        if in_spans(abs_tag, code) || in_spans(abs_tag, unparsed) {
            out.push_str(&content[abs_tag..abs_tag + tag_len]);
        }
        pos = abs_tag + tag_len;
    }
}

/// Try to parse DeepSeek V3 / V4 delimiter-style and DSML tool calls:
/// 1. `<｜tool▁call▁begin｜>function<｜tool▁sep｜>name\n```json\n{...}\n```<｜tool▁call▁end｜>`
/// 2. `<｜DSML｜invoke name="name"><｜DSML｜parameter name="k">v</｜DSML｜parameter></｜DSML｜invoke>`
fn try_parse_deepseek_tools(
    content: &str,
    code: &[std::ops::Range<usize>],
) -> Option<Vec<SpannedCall>> {
    if !content.contains("tool▁call▁begin")
        && !content.contains("tool_call_begin")
        && !content.contains("DSML")
    {
        return None;
    }

    let mut results = Vec::new();

    for cap in live_matches(content, deepseek_call_regex(), code) {
        let whole = cap.get(0).expect("regex group 0 always matches");
        let raw = whole.as_str().to_string();
        let span = whole.range();
        let tool_name = cap[1].trim().to_string();
        let body = cap[2].trim();
        let parsed_args = extract_deepseek_body_json_args(body).map_err(|e| {
            anyhow::anyhow!(
                "Invalid JSON arguments in DeepSeek tool call '{}': {}",
                tool_name,
                e
            )
        });

        let call_res = parsed_args.and_then(|arguments| {
            if !arguments.is_object() {
                anyhow::bail!(
                    "Expected JSON object arguments in DeepSeek tool call '{}'",
                    tool_name
                );
            }
            Ok(ParsedToolCall {
                tool_name,
                arguments,
                raw_text: raw,
                parse_method: ParseMethod::Xml,
            })
        });

        results.push((call_res, span));
    }

    let param_regex = deepseek_dsml_param_regex();
    for cap in live_matches(content, deepseek_dsml_call_regex(), code) {
        let whole = cap.get(0).expect("regex group 0 always matches");
        let raw = whole.as_str().to_string();
        let span = whole.range();
        let tool_name = cap[1].trim().to_string();
        let body = &cap[2];

        let mut args_map = serde_json::Map::new();
        for p_cap in param_regex.captures_iter(body) {
            let key = p_cap[1].trim().to_string();
            let is_string_hint = p_cap.get(2).map(|m| m.as_str() == "true").unwrap_or(false);
            let val_str = p_cap[3].trim();

            let json_val = if !is_string_hint {
                parse_json_lenient(val_str)
                    .unwrap_or_else(|_| serde_json::Value::String(val_str.to_string()))
            } else {
                serde_json::Value::String(val_str.to_string())
            };
            args_map.insert(key, json_val);
        }

        let trimmed_body = body.trim();
        let parsed_args = if !args_map.is_empty() {
            Ok(serde_json::Value::Object(args_map))
        } else {
            extract_deepseek_body_json_args(trimmed_body).map_err(|e| {
                anyhow::anyhow!(
                    "Invalid JSON arguments in DeepSeek DSML tool call '{}': {}",
                    tool_name,
                    e
                )
            })
        };

        let call_res = parsed_args.and_then(|arguments| {
            if !arguments.is_object() {
                anyhow::bail!(
                    "Expected JSON object arguments in DeepSeek tool call '{}'",
                    tool_name
                );
            }
            Ok(ParsedToolCall {
                tool_name,
                arguments,
                raw_text: raw,
                parse_method: ParseMethod::Xml,
            })
        });

        results.push((call_res, span));
    }

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Try to parse Moonshot/Kimi delimiter-style tool calls:
/// `<|open|>call tool="name" index="1"<|sep|><|open|>argument key="arg" type="string"<|sep|>val<|close|>argument<|close|>call`
fn try_parse_kimi_tools(
    content: &str,
    code: &[std::ops::Range<usize>],
) -> Option<Vec<SpannedCall>> {
    if !content.contains("call tool=") {
        return None;
    }
    let regex = kimi_call_regex();
    let arg_regex = kimi_arg_regex();

    let results: Vec<_> = live_matches(content, regex, code)
        .into_iter()
        .map(|cap| {
            let whole = cap.get(0).expect("regex group 0 always matches");
            let raw = whole.as_str().to_string();
            let span = whole.range();
            let tool_name = cap[1].trim().to_string();
            let body = &cap[2];

            let mut args_map = serde_json::Map::new();
            let mut found_any = false;

            for arg_cap in arg_regex.captures_iter(body) {
                found_any = true;
                let key = arg_cap[1].trim().to_string();
                let type_hint = arg_cap.get(2).map(|m| m.as_str());
                let val_str = arg_cap[3].trim();

                let json_val = if let Some("number") = type_hint {
                    if let Ok(i) = val_str.parse::<i64>() {
                        serde_json::Value::Number(i.into())
                    } else if let Ok(f) = val_str.parse::<f64>() {
                        serde_json::Number::from_f64(f)
                            .map(serde_json::Value::Number)
                            .unwrap_or_else(|| serde_json::Value::String(val_str.to_string()))
                    } else {
                        serde_json::Value::String(val_str.to_string())
                    }
                } else if let Some("boolean") = type_hint {
                    match val_str.to_lowercase().as_str() {
                        "true" => serde_json::Value::Bool(true),
                        "false" => serde_json::Value::Bool(false),
                        _ => serde_json::Value::String(val_str.to_string()),
                    }
                } else if (val_str.starts_with('{') && val_str.ends_with('}'))
                    || (val_str.starts_with('[') && val_str.ends_with(']'))
                {
                    parse_json_lenient(val_str)
                        .unwrap_or_else(|_| serde_json::Value::String(val_str.to_string()))
                } else {
                    serde_json::Value::String(val_str.to_string())
                };

                args_map.insert(key, json_val);
            }

            let trimmed_body = body.trim();
            let parsed_args = if found_any {
                Ok(serde_json::Value::Object(args_map))
            } else if trimmed_body.is_empty() {
                Ok(serde_json::json!({}))
            } else {
                parse_json_lenient(trimmed_body).map_err(|e| {
                    anyhow::anyhow!("Invalid arguments in Kimi tool call '{}': {}", tool_name, e)
                })
            };

            let call_res = parsed_args.and_then(|arguments| {
                if !arguments.is_object() {
                    anyhow::bail!(
                        "Expected JSON object arguments in Kimi tool call '{}'",
                        tool_name
                    );
                }
                Ok(ParsedToolCall {
                    tool_name,
                    arguments,
                    raw_text: raw.clone(),
                    parse_method: ParseMethod::Xml,
                })
            });

            (call_res, span)
        })
        .collect();

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Translate FunctionGemma's `<escape>...<escape>`, unquoted-key, and unescaped
/// value object body (`key:<escape>val<escape>,path:src/boot/model.rs,nested:[{k:1,ok:true}]`)
/// into RFC-8259 JSON so nested arrays, objects, booleans, numbers, URLs, paths,
/// and strings containing quotes, braces, or `<end_function_call>` parse cleanly.
fn translate_functiongemma_body_to_json(body: &str) -> Result<String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ObjState {
        KeyOrEnd,
        Colon,
        Value,
        CommaOrEnd,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ArrState {
        ValueOrEnd,
        CommaOrEnd,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FgContainer {
        Object(ObjState),
        Array(ArrState),
    }

    fn finish_value(stack: &mut [FgContainer]) {
        match stack.last_mut() {
            Some(FgContainer::Object(state)) => *state = ObjState::CommaOrEnd,
            Some(FgContainer::Array(state)) => *state = ArrState::CommaOrEnd,
            None => {}
        }
    }

    fn copy_quoted_json_string(trimmed: &str, mut i: usize, out: &mut String) -> Result<usize> {
        let bytes = trimmed.as_bytes();
        out.push('"');
        i += 1;
        let mut closed = false;
        while i < bytes.len() {
            let ch = trimmed[i..].chars().next().expect("valid utf-8");
            i += ch.len_utf8();
            out.push(ch);
            if ch == '\\' && i < bytes.len() {
                let next_ch = trimmed[i..].chars().next().expect("valid utf-8");
                i += next_ch.len_utf8();
                out.push(next_ch);
            } else if ch == '"' {
                closed = true;
                break;
            }
        }
        if !closed {
            anyhow::bail!("Unclosed string quote in FunctionGemma arguments");
        }
        Ok(i)
    }

    fn emit_unescaped_value(raw: &str, out: &mut String) -> Result<()> {
        let val = raw.trim();
        if val.is_empty() {
            anyhow::bail!("Empty value in FunctionGemma arguments");
        }
        match val {
            "true" | "True" => out.push_str("true"),
            "false" | "False" => out.push_str("false"),
            "null" | "None" => out.push_str("null"),
            _ if serde_json::from_str::<serde_json::Number>(val).is_ok() => {
                out.push_str(val);
            }
            _ => out.push_str(&serde_json::to_string(val)?),
        }
        Ok(())
    }

    const ESC: &str = "<escape>";
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok("{}".to_string());
    }

    let mut out = String::with_capacity(trimmed.len() + 32);
    out.push('{');
    let mut stack = vec![FgContainer::Object(ObjState::KeyOrEnd)];
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }

        let Some(&top) = stack.last() else {
            anyhow::bail!("Unexpected trailing tokens in FunctionGemma arguments");
        };

        match top {
            FgContainer::Object(ObjState::KeyOrEnd) => {
                if bytes[i] == b'}' && stack.len() > 1 {
                    out.push('}');
                    let _ = stack.pop();
                    finish_value(&mut stack);
                    i += 1;
                } else if trimmed[i..].starts_with(ESC) {
                    let val_start = i + ESC.len();
                    let Some(esc_rel_end) = trimmed[val_start..].find(ESC) else {
                        anyhow::bail!("Unclosed <escape> delimiter in FunctionGemma key");
                    };
                    let raw_key = &trimmed[val_start..val_start + esc_rel_end];
                    out.push_str(&serde_json::to_string(raw_key)?);
                    i = val_start + esc_rel_end + ESC.len();
                    if let Some(FgContainer::Object(state)) = stack.last_mut() {
                        *state = ObjState::Colon;
                    }
                } else if bytes[i] == b'"' {
                    i = copy_quoted_json_string(trimmed, i, &mut out)?;
                    if let Some(FgContainer::Object(state)) = stack.last_mut() {
                        *state = ObjState::Colon;
                    }
                } else {
                    let start = i;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric()
                            || matches!(bytes[i], b'_' | b'-' | b'.'))
                    {
                        i += 1;
                    }
                    let key = &trimmed[start..i];
                    if key.is_empty() {
                        anyhow::bail!("Expected object key in FunctionGemma arguments");
                    }
                    out.push_str(&serde_json::to_string(key)?);
                    if let Some(FgContainer::Object(state)) = stack.last_mut() {
                        *state = ObjState::Colon;
                    }
                }
            }
            FgContainer::Object(ObjState::Colon) => {
                if bytes[i] != b':' {
                    anyhow::bail!("Expected ':' after key in FunctionGemma arguments");
                }
                out.push(':');
                i += 1;
                if let Some(FgContainer::Object(state)) = stack.last_mut() {
                    *state = ObjState::Value;
                }
            }
            FgContainer::Object(ObjState::CommaOrEnd) => {
                if bytes[i] == b',' {
                    i += 1;
                    let rem = trimmed[i..].trim_start();
                    if !rem.is_empty() && !rem.starts_with('}') {
                        out.push(',');
                        if let Some(FgContainer::Object(state)) = stack.last_mut() {
                            *state = ObjState::KeyOrEnd;
                        }
                    }
                } else if bytes[i] == b'}' && stack.len() > 1 {
                    out.push('}');
                    let _ = stack.pop();
                    finish_value(&mut stack);
                    i += 1;
                } else {
                    anyhow::bail!("Expected ',' or '}}' in FunctionGemma arguments");
                }
            }
            FgContainer::Array(ArrState::CommaOrEnd) => {
                if bytes[i] == b',' {
                    i += 1;
                    let rem = trimmed[i..].trim_start();
                    if !rem.starts_with(']') {
                        out.push(',');
                        if let Some(FgContainer::Array(state)) = stack.last_mut() {
                            *state = ArrState::ValueOrEnd;
                        }
                    }
                } else if bytes[i] == b']' {
                    out.push(']');
                    let _ = stack.pop();
                    finish_value(&mut stack);
                    i += 1;
                } else {
                    anyhow::bail!("Expected ',' or ']' in FunctionGemma array");
                }
            }
            FgContainer::Object(ObjState::Value) | FgContainer::Array(ArrState::ValueOrEnd) => {
                let in_array = matches!(top, FgContainer::Array(_));
                if in_array && bytes[i] == b']' {
                    out.push(']');
                    let _ = stack.pop();
                    finish_value(&mut stack);
                    i += 1;
                } else if trimmed[i..].starts_with(ESC) {
                    let val_start = i + ESC.len();
                    let Some(esc_rel_end) = trimmed[val_start..].find(ESC) else {
                        anyhow::bail!("Unclosed <escape> delimiter in FunctionGemma arguments");
                    };
                    let raw_val = &trimmed[val_start..val_start + esc_rel_end];
                    out.push_str(&serde_json::to_string(raw_val)?);
                    i = val_start + esc_rel_end + ESC.len();
                    finish_value(&mut stack);
                } else if bytes[i] == b'"' {
                    i = copy_quoted_json_string(trimmed, i, &mut out)?;
                    finish_value(&mut stack);
                } else if bytes[i] == b'{' {
                    out.push('{');
                    stack.push(FgContainer::Object(ObjState::KeyOrEnd));
                    i += 1;
                } else if bytes[i] == b'[' {
                    out.push('[');
                    stack.push(FgContainer::Array(ArrState::ValueOrEnd));
                    i += 1;
                } else {
                    let start = i;
                    while i < bytes.len() {
                        let b = bytes[i];
                        if b == b',' || b == b'}' || (in_array && b == b']') {
                            break;
                        }
                        i += 1;
                    }
                    emit_unescaped_value(&trimmed[start..i], &mut out)?;
                    finish_value(&mut stack);
                }
            }
        }
    }

    if stack.len() != 1
        || matches!(
            stack[0],
            FgContainer::Object(ObjState::Colon | ObjState::Value)
        )
    {
        anyhow::bail!("Incomplete FunctionGemma arguments");
    }

    out.push('}');
    Ok(out)
}

/// Scan `s` starting at `{` for its matching closing `}`, skipping braces and
/// tags that appear inside FunctionGemma `<escape>...<escape>` or `"..."` strings.
fn extract_functiongemma_braces(s: &str) -> Option<(&str, usize)> {
    const ESC: &str = "<escape>";
    if !s.starts_with('{') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_json_str = false;
    let mut i = 0usize;

    while i < bytes.len() {
        if in_json_str {
            if bytes[i] == b'\\' {
                i += 1;
                if i < bytes.len() {
                    i += s[i..].chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            if bytes[i] == b'"' {
                in_json_str = false;
            }
            i += 1;
            continue;
        }

        if bytes[i] == b'<' && s[i..].starts_with(ESC) {
            let after_open = i + ESC.len();
            let close_rel = s[after_open..].find(ESC)?;
            i = after_open + close_rel + ESC.len();
            continue;
        }

        match bytes[i] {
            b'"' => in_json_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[1..i], i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Try to parse Google FunctionGemma (`google/functiongemma-270m-it` / `unsloth/functiongemma-270m-it-GGUF`)
/// delimiter-style tool calls:
/// `<start_function_call>call:func_name{key:<escape>val<escape>,num:42}<end_function_call>`
fn try_parse_functiongemma_tools(
    content: &str,
    code: &[std::ops::Range<usize>],
) -> Option<Vec<SpannedCall>> {
    const START_TAG: &str = "<start_function_call>";
    const END_TAG: &str = "<end_function_call>";
    if !content.contains(END_TAG) && !content.contains(START_TAG) {
        return None;
    }

    let mut results = Vec::new();
    let mut cursor = 0usize;

    while cursor < content.len() {
        let rest = &content[cursor..];
        let next_start_tag = rest.find(START_TAG);
        let next_bare_call = rest.find("call:");

        let (span_start, call_kw_pos) = match (next_start_tag, next_bare_call) {
            (Some(st), None) => {
                let tag_abs = cursor + st;
                let after_tag = &content[tag_abs + START_TAG.len()..];
                let ws = after_tag.len() - after_tag.trim_start().len();
                if after_tag[ws..].starts_with("call:") {
                    (tag_abs, tag_abs + START_TAG.len() + ws)
                } else {
                    cursor = tag_abs + START_TAG.len();
                    continue;
                }
            }
            (Some(st), Some(bc)) if st <= bc => {
                let tag_abs = cursor + st;
                let after_tag = &content[tag_abs + START_TAG.len()..];
                let ws = after_tag.len() - after_tag.trim_start().len();
                if after_tag[ws..].starts_with("call:") {
                    (tag_abs, tag_abs + START_TAG.len() + ws)
                } else {
                    cursor = tag_abs + START_TAG.len();
                    continue;
                }
            }
            (_, Some(bc)) => {
                let call_abs = cursor + bc;
                if call_abs > 0 {
                    let prev = content[..call_abs].chars().next_back().unwrap_or(' ');
                    if prev.is_ascii_alphanumeric() || prev == '_' {
                        cursor = call_abs + "call:".len();
                        continue;
                    }
                }
                (call_abs, call_abs)
            }
            (None, None) => break,
        };

        if in_spans(span_start, code) {
            cursor = call_kw_pos + "call:".len();
            continue;
        }

        let after_call = &content[call_kw_pos + "call:".len()..];
        let name_len = after_call
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            .count();
        let tool_name = &after_call[..name_len];
        let valid_name = !tool_name.is_empty()
            && (tool_name.as_bytes()[0].is_ascii_alphabetic() || tool_name.as_bytes()[0] == b'_');
        if !valid_name {
            cursor = call_kw_pos + "call:".len();
            continue;
        }

        let after_name = &after_call[name_len..];
        let ws_before_brace = after_name.len() - after_name.trim_start().len();
        let brace_pos = call_kw_pos + "call:".len() + name_len + ws_before_brace;
        let Some((body, rel_after_brace)) = extract_functiongemma_braces(&content[brace_pos..])
        else {
            // Truncated or unclosed `{` — advance past opener so later calls parse
            // and `find_unparsed_regions` reports the truncation.
            cursor = brace_pos.max(call_kw_pos + "call:".len() + name_len);
            continue;
        };

        let after_brace_pos = brace_pos + rel_after_brace;
        let tail = &content[after_brace_pos..];
        let ws_after = tail.len() - tail.trim_start().len();
        if !tail[ws_after..].starts_with(END_TAG) {
            cursor = brace_pos + 1;
            continue;
        }

        let span_end = after_brace_pos + ws_after + END_TAG.len();
        cursor = span_end;
        let raw = content[span_start..span_end].to_string();

        let parsed_args = translate_functiongemma_body_to_json(body).and_then(|json_str| {
            let val = parse_json_lenient(&json_str).map_err(|e| {
                anyhow::anyhow!(
                    "Invalid arguments in FunctionGemma tool call '{}': {}",
                    tool_name,
                    e
                )
            })?;
            if !val.is_object() {
                anyhow::bail!(
                    "FunctionGemma tool call '{}' arguments must be an object",
                    tool_name
                );
            }
            Ok(val)
        });

        let call_res = parsed_args.map(|arguments| ParsedToolCall {
            tool_name: tool_name.to_string(),
            arguments,
            raw_text: raw,
            parse_method: ParseMethod::Xml,
        });
        results.push((call_res, span_start..span_end));
    }

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Try to parse Thinking Machines Inkling-2-Mini native tool-call tokens:
/// `<|content_invoke_tool_json|>{"name":"file_read","args":{"path":"src/lib.rs"}}<|end_message|>`
/// (also accepts `"arguments"` as an alias for `"args"`).
///
/// Uses string-aware balanced brace extraction (`extract_json_balanced`) rather
/// than slicing at `<|end_message|>` so `<|end_message|>` inside a `file_write`
/// or `file_edit` string argument never truncates the JSON payload.
fn try_parse_inkling2_tools(
    content: &str,
    code: &[std::ops::Range<usize>],
) -> Option<Vec<SpannedCall>> {
    const MARKER: &str = "<|content_invoke_tool_json|>";
    const END_MSG: &str = "<|end_message|>";
    if !content.contains(MARKER) {
        return None;
    }

    let mut results = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = content[cursor..].find(MARKER) {
        let marker_start = cursor + rel;
        let json_start = marker_start + MARKER.len();

        if in_spans(marker_start, code) {
            cursor = json_start;
            continue;
        }

        let after_marker = &content[json_start..];
        let ws_len = after_marker.len() - after_marker.trim_start().len();
        let body_start = json_start + ws_len;
        let body = &content[body_start..];

        // Require the payload immediately after `<|content_invoke_tool_json|>` to open a
        // JSON object `{...}` so we never jump across a broken/truncated frame into a
        // later `<|content_invoke_tool_json|>` call in the same message.
        if !body.starts_with('{') {
            cursor = json_start;
            continue;
        }

        let Some((json_str, obj_rel_end)) = extract_json_balanced(body) else {
            // Unbalanced braces: if an explicit `<|end_message|>` closes this broken frame
            // before any subsequent `<|content_invoke_tool_json|>`, claim and reject just
            // this frame; otherwise leave unclaimed so `find_unparsed_regions` reports
            // mid-stream truncation while advancing `cursor` past only `MARKER`.
            let next_marker = body.find(MARKER);
            let next_end = body.find(END_MSG);
            if let (Some(end_rel), Some(next_m)) = (next_end, next_marker) {
                if end_rel < next_m {
                    let span_end = body_start + end_rel + END_MSG.len();
                    results.push((
                        Err(anyhow::anyhow!(
                            "Malformed or unclosed JSON object in Inkling-2 tool call"
                        )),
                        marker_start..span_end,
                    ));
                    cursor = span_end;
                    continue;
                }
            }
            cursor = json_start;
            continue;
        };

        let obj_end = body_start + obj_rel_end;
        let rest_after = &content[obj_end..];
        let ws_after = rest_after.len() - rest_after.trim_start().len();
        let span_end = if rest_after[ws_after..].starts_with(END_MSG) {
            obj_end + ws_after + END_MSG.len()
        } else {
            obj_end
        };
        cursor = span_end;

        let parsed = parse_json_lenient(json_str)
            .map_err(|e| anyhow::anyhow!("Invalid JSON in Inkling-2 tool call: {e}"))
            .and_then(|val| {
                let Some(top_obj) = val.as_object() else {
                    anyhow::bail!("Inkling-2 tool call payload must be a JSON object");
                };
                let name = top_obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Inkling-2 tool call missing string `name`"))?
                    .to_string();
                let raw_args = top_obj
                    .get("args")
                    .or_else(|| top_obj.get("arguments"))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Inkling-2 tool call '{name}' missing required `args` JSON object"
                        )
                    })?;
                if !raw_args.is_object() {
                    anyhow::bail!(
                        "Inkling-2 tool call '{name}' `args` must be a JSON object, got {raw_args}"
                    );
                }
                Ok(ParsedToolCall {
                    tool_name: name,
                    arguments: raw_args.clone(),
                    raw_text: content[marker_start..span_end].to_string(),
                    parse_method: ParseMethod::Json,
                })
            });
        results.push((parsed, marker_start..span_end));
    }

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Top-level `<name>` / `<arguments>` blocks of a Qwen hybrid call body.
///
/// Only blocks that form the *leading structure* of the body count: the body is
/// scanned from the start, skipping whitespace, and each step must open with
/// `<name>` or `<arguments>` (each at most once). The scan stops at the first
/// other token, so `<name>`/`<arguments>` text that appears later — inside a
/// `<parameter=content>` value, or in free text — is payload, never structure.
#[derive(Default)]
struct QwenHybridHeader<'a> {
    name: Option<&'a str>,
    arguments: Option<&'a str>,
}

fn qwen_hybrid_header(params_str: &str) -> QwenHybridHeader<'_> {
    let mut header = QwenHybridHeader::default();
    let mut rest = params_str;
    loop {
        rest = rest.trim_start();
        let (slot, tag) = if rest.starts_with("<name>") && header.name.is_none() {
            (&mut header.name, "name")
        } else if rest.starts_with("<arguments>") && header.arguments.is_none() {
            (&mut header.arguments, "arguments")
        } else {
            break;
        };
        let open_len = tag.len() + 2;
        let close = format!("</{}>", tag);
        let after = &rest[open_len..];
        let Some(end) = after.find(&close) else {
            break;
        };
        *slot = Some(&after[..end]);
        rest = &after[end + close.len()..];
    }
    header
}

/// Whether the hybrid `<function=tool><name>x</name><arguments>{…}</arguments>`
/// form may apply: only when the outer function name is the generic `tool`, or
/// when the body carries no `<parameter=` tags at all. A real tool call such as
/// `<function=file_write><parameter=content>…` must never have its arguments
/// replaced by `<arguments>` text appearing inside a parameter value.
fn qwen_hybrid_form_allowed(captured_name: &str, params_str: &str) -> bool {
    captured_name.trim() == "tool" || !has_qwen3_parameter_tag(params_str)
}

/// Resolve the actual tool name for Qwen tool calls. If the outer function name
/// is generic (`"tool"`), extract the real tool name from the leading top-level
/// `<name>` tag (never from inside a `<parameter=…>` value or argument payload).
fn resolve_qwen_tool_name(captured_name: &str, params_str: &str) -> String {
    let trimmed = captured_name.trim();
    if trimmed == "tool" {
        if let Some(inner) = qwen_hybrid_header(params_str).name {
            let inner = inner.trim();
            if !inner.is_empty() {
                return inner.to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Parse Qwen3-style parameters: <parameter=key>value</parameter>, or the hybrid
/// leading `<arguments>...</arguments>` form (see [`qwen_hybrid_form_allowed`]
/// and [`qwen_hybrid_header`]).
/// Convert a raw XML `<key>value</key>` or Qwen `<parameter=key>value</parameter>`
/// body into a JSON value while preserving literal quoted string payloads (`T-8`)
/// and stripping accidental outer JSON string quotes on non-literal parameter keys (`P2 #7`).
fn parse_xml_or_qwen_param_value(key: &str, value: &str) -> serde_json::Value {
    const LITERAL_PAYLOAD_KEYS: &[&str] = &[
        "content",
        "old_str",
        "new_str",
        "old_string",
        "new_string",
        "diff",
        "patch",
        "body",
        "text",
        "script",
        "prompt",
        "message",
        "instruction",
    ];
    if LITERAL_PAYLOAD_KEYS.contains(&key) {
        return serde_json::Value::String(value.to_string());
    }

    // Non-literal parameter wrapped as a single JSON string literal (e.g.
    // `<parameter=path>"src/lib.rs"</parameter>` or `<parameter=query>"foo"</parameter>`):
    // strip the outer JSON quotes while leaving compound shell strings such as
    // `"/path/to/bin" "arg"` untouched (`serde_json::from_str` rejects trailing tokens).
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        if let Ok(unquoted) = serde_json::from_str::<String>(value) {
            return serde_json::Value::String(unquoted);
        }
    }

    const STRING_ONLY_PARAM_KEYS: &[&str] = &[
        "path",
        "file_path",
        "file",
        "filename",
        "directory",
        "dir",
        "query",
        "glob",
        "pattern",
        "include",
        "exclude",
        "command",
        "cmd",
        "url",
        "endpoint",
        "focus",
        "target",
        "expression",
        "branch",
    ];
    if STRING_ONLY_PARAM_KEYS.contains(&key) {
        return serde_json::Value::String(value.to_string());
    }

    match parse_json_lenient(value) {
        Ok(serde_json::Value::String(s)) => serde_json::Value::String(s),
        Ok(non_string) => non_string,
        Err(_) => serde_json::Value::String(value.to_string()),
    }
}

fn parse_qwen3_parameters(captured_name: &str, params_str: &str) -> Result<serde_json::Value> {
    if qwen_hybrid_form_allowed(captured_name, params_str) {
        if let Some(inner) = qwen_hybrid_header(params_str).arguments {
            return parse_xml_arguments(inner);
        }
    }
    let param_regex = qwen3_parameter_regex();
    let mut args = serde_json::Map::new();

    for cap in param_regex.captures_iter(params_str) {
        let key = qwen3_parameter_key(&cap).to_string();
        // Raw, NOT entity-decoded: a Qwen3 parameter body runs to
        // `</parameter>` and carries `<`/`&` as-is, and tool results are not
        // entity-escaped (0.9.4), so a model copying `a &amp; b` from a file
        // means those bytes. Decoding turned them into `a & b` in the edit.
        let value = cap[4].trim();
        let json_value = parse_xml_or_qwen_param_value(&key, value);

        args.insert(key, json_value);
    }

    if args.is_empty() {
        let trimmed = params_str.trim();
        if trimmed.is_empty() {
            // Return empty object when no parameters were supplied
            return Ok(serde_json::json!({}));
        }
        if trimmed.starts_with('{') {
            if let Ok(json @ serde_json::Value::Object(_)) = parse_json_lenient(trimmed) {
                return Ok(json);
            }
        }
        anyhow::bail!(
            "Invalid <arguments> body: expected a JSON object or XML <key>value</key> elements"
        );
    } else {
        Ok(serde_json::Value::Object(args))
    }
}

/// Extract a balanced JSON object from a string by counting braces.
///
/// Finds the first `{` in `s`, then tracks `{`/`}` depth while respecting
/// JSON string literals (and escape sequences like `\"` and `\\` inside them).
/// Returns the complete JSON substring and the byte index one past the closing `}`,
/// or `None` if braces never balance.
fn extract_deepseek_body_json_args(body: &str) -> Result<serde_json::Value> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({}));
    }

    // 1. Prefer an explicit ```json ... ``` or ``` ... ``` fenced payload inside `body`,
    //    even if preceded by prose or `//` comments containing `{...}` notes.
    if let Some(fence_open) = trimmed.find("```") {
        let after_ticks = &trimmed[fence_open + 3..];
        let after_lang = after_ticks
            .strip_prefix("json")
            .or_else(|| after_ticks.strip_prefix("JSON"))
            .unwrap_or(after_ticks);
        if after_lang.is_empty() || after_lang.starts_with(char::is_whitespace) {
            let inner = after_lang.trim_start();
            let fenced = inner
                .rfind("```")
                .map(|end| &inner[..end])
                .unwrap_or(inner)
                .trim();
            if fenced.is_empty() {
                return Ok(serde_json::json!({}));
            }
            if let Some((json_str, _)) = extract_json_balanced(fenced) {
                if let Ok(val) = parse_json_lenient(json_str) {
                    if val.is_object() {
                        return Ok(val);
                    }
                }
            }
            if let Ok(val) = parse_json_lenient(fenced) {
                return Ok(val);
            }
        }
    }

    // 2. Scan balanced `{...}` candidates outside `//` comment lines so earlier
    //    malformed `{v: 1}` or commented-out `{...}` notes do not shadow the object.
    let non_comment: String = trimmed
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut last_err: Option<serde_json::Error> = None;
    for candidate_src in [non_comment.as_str(), trimmed] {
        let mut cur = 0usize;
        while let Some(rel) = candidate_src[cur..].find('{') {
            let pos = cur + rel;
            if let Some((json_str, rel_end)) = extract_json_balanced(&candidate_src[pos..]) {
                match parse_json_lenient(json_str) {
                    Ok(val) if val.is_object() => return Ok(val),
                    Ok(val) => return Ok(val),
                    Err(e) => last_err = Some(e),
                }
                cur = pos + rel_end;
            } else {
                cur = pos + 1;
            }
        }
    }

    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed)
        .trim();
    let stripped = stripped.strip_suffix("```").unwrap_or(stripped).trim();
    if stripped.is_empty() {
        return Ok(serde_json::json!({}));
    }
    parse_json_lenient(stripped).map_err(|e| anyhow::Error::from(last_err.unwrap_or(e)))
}

fn extract_json_balanced(s: &str) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let start = s.find('{')?;
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut i = start;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' {
                // Skip the escaped character
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
        } else {
            match b {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        let end = i + 1;
                        return Some((&s[start..end], end));
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }

    None
}

/// Escape unescaped RFC 8259 control characters (`\n`, `\r`, `\t`, `< 0x20`)
/// inside JSON string literals (`"..."`). Also escapes a trailing backslash
/// before a literal newline/carriage-return/tab (shell line continuation inside
/// a raw multi-line JSON string). Returns `None` if no raw control characters
/// were present inside any string literal.
fn escape_raw_control_chars_in_json_strings(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len() + 32);
    let mut in_string = false;
    let mut escaped = false;
    let mut changed = false;

    for ch in s.chars() {
        if in_string {
            if escaped {
                escaped = false;
                match ch {
                    '\n' => {
                        // A backslash followed by a raw newline in a multi-line
                        // string (e.g. shell line continuation `\` + newline):
                        // escape both the backslash and the newline.
                        out.push_str("\\\n");
                        // Replace the raw newline we just pushed with `\n`:
                        out.pop();
                        out.push_str("\\n");
                        changed = true;
                    }
                    '\r' => {
                        out.push_str("\\\\r");
                        changed = true;
                    }
                    '\t' => {
                        out.push_str("\\\\t");
                        changed = true;
                    }
                    c if (c as u32) < 0x20 => {
                        out.push_str(&format!("\\\\u{:04x}", c as u32));
                        changed = true;
                    }
                    _ => out.push(ch),
                }
            } else {
                match ch {
                    '\\' => {
                        escaped = true;
                        out.push('\\');
                    }
                    '"' => {
                        in_string = false;
                        out.push('"');
                    }
                    '\n' => {
                        out.push_str("\\n");
                        changed = true;
                    }
                    '\r' => {
                        out.push_str("\\r");
                        changed = true;
                    }
                    '\t' => {
                        out.push_str("\\t");
                        changed = true;
                    }
                    c if (c as u32) < 0x20 => {
                        out.push_str(&format!("\\u{:04x}", c as u32));
                        changed = true;
                    }
                    c => out.push(c),
                }
            }
        } else {
            if ch == '"' {
                in_string = true;
            }
            out.push(ch);
        }
    }

    changed.then_some(out)
}

/// Parse JSON, falling back to escaping raw multi-line control characters
/// (`\n`, `\r`, `\t`) inside JSON string literals when strict RFC 8259 parsing
/// fails.
fn parse_json_lenient(s: &str) -> serde_json::Result<serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(s) {
        Ok(v) => Ok(v),
        Err(first_err) => {
            if let Some(normalized) = escape_raw_control_chars_in_json_strings(s) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&normalized) {
                    return Ok(v);
                }
            }
            Err(first_err)
        }
    }
}

/// Parse arguments from XML format (can be a JSON object or XML elements)
fn parse_xml_arguments(args_str: &str) -> Result<serde_json::Value> {
    let trimmed = args_str.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({}));
    }

    // First try: extract a balanced JSON object via brace counting, then parse.
    // This handles cases where HTML tags inside JSON string values would confuse
    // the regex-based capture (e.g., `{"content":"<div>hello</div>"}`).
    // Skip when `trimmed` opens with `<` (XML elements or `<parameter=...>` tags),
    // so braces inside an XML `<content>{...}</content>` child are not mistaken
    // for the top-level arguments object.
    if !trimmed.starts_with('<') {
        if let Some(json) = extract_json_balanced(trimmed)
            .and_then(|(json_str, _end)| parse_json_lenient(json_str).ok())
            .filter(serde_json::Value::is_object)
        {
            return Ok(json);
        }
    }

    // Second try: parse as JSON directly (handles the simple/clean case)
    if let Ok(json) = parse_json_lenient(trimmed) {
        if json.is_object() {
            return Ok(json);
        }
        anyhow::bail!("Expected JSON object in <arguments>, got non-object JSON value");
    }

    // Third try: Qwen3-style `<parameter=key>value</parameter>` tags inside `<arguments>`
    if has_qwen3_parameter_tag(trimmed) {
        if let Ok(json) = parse_qwen3_parameters("", trimmed) {
            if json.as_object().is_some_and(|m| !m.is_empty()) {
                return Ok(json);
            }
        }
    }

    // Fourth try: parse as XML elements and convert to JSON
    let mut args = serde_json::Map::new();

    // XML element parser: <key>value</key>. The value runs to the matching
    // `</key>` and is taken RAW, like a Qwen3 parameter body: tool results
    // are not entity-escaped (0.9.4), so `a &amp; b` copied from a file means
    // those bytes, and a literal `<` is allowed in the value (0.9.5 — the
    // old `[^<]*` value class forced models to entity-escape, and decoding
    // turned a file's real `&amp;` into `&`). A container element (whose
    // value holds child elements) is skipped in favor of its children.
    let elem_regex = xml_element_regex();
    let mut from = 0;
    while let Some(cap) = elem_regex.captures(&trimmed[from..]) {
        let (Some(open), Some(name)) = (cap.get(0), cap.get(1)) else {
            break;
        };
        let value_start = from + open.end();
        let close = format!("</{}>", name.as_str());
        let Some(close_rel) = trimmed[value_start..].find(&close) else {
            from = value_start;
            continue;
        };
        let raw = &trimmed[value_start..value_start + close_rel];
        let is_container = elem_regex.captures_iter(raw).any(|c| {
            c.get(1)
                .is_some_and(|child| raw.contains(&format!("</{}>", child.as_str())))
        });
        if is_container {
            from = value_start;
            continue;
        }
        let value = raw.trim();
        let json_value = parse_xml_or_qwen_param_value(name.as_str(), value);
        args.insert(name.as_str().to_string(), json_value);
        from = value_start + close_rel + close.len();
    }

    if args.is_empty() {
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            let err =
                parse_json_lenient(trimmed).expect_err("valid JSON would have returned early");
            anyhow::bail!("Invalid JSON in <arguments>: {}", err);
        }
        anyhow::bail!(
            "Invalid <arguments> body: expected a JSON object or XML <key>value</key> elements"
        );
    } else {
        Ok(serde_json::Value::Object(args))
    }
}

fn is_preceded_by_example_prose_line(prefix: &str) -> bool {
    let Some(prev_line) = prefix.lines().rev().find(|l| !l.trim().is_empty()) else {
        return false;
    };
    let clean = prev_line
        .trim()
        .trim_start_matches(['#', '*', '-', '>', ' '])
        .trim()
        .to_ascii_lowercase();
    clean.starts_with("example:")
        || clean.starts_with("example ")
        || clean == "example"
        || clean.contains("for example:")
        || clean.contains("for example,")
        || clean.ends_with("for example")
        || clean.contains("e.g.:")
        || clean.contains("e.g.,")
        || clean.starts_with("sample:")
        || clean.starts_with("syntax:")
        || clean.contains("the syntax is:")
        || clean.starts_with("format:")
        || clean.starts_with("schema:")
        || clean.starts_with("template:")
        || clean.contains("models sometimes write:")
        || clean.ends_with("such as:")
        || clean.ends_with("like this:")
}

fn is_valid_fenced_tool_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn extract_strict_fenced_tool_envelope(
    json: &serde_json::Value,
) -> Option<(String, serde_json::Value)> {
    let obj = json.as_object()?;
    let name_keys: Vec<&str> = ["name", "tool", "function"]
        .into_iter()
        .filter(|k| obj.contains_key(*k))
        .collect();
    let arg_keys: Vec<&str> = ["arguments", "args", "parameters"]
        .into_iter()
        .filter(|k| obj.contains_key(*k))
        .collect();
    if name_keys.len() != 1 || arg_keys.len() > 1 {
        return None;
    }
    let name_key = name_keys[0];
    let arg_key = arg_keys.first().copied();

    for (k, v) in obj {
        if k == name_key || Some(k.as_str()) == arg_key {
            continue;
        }
        if k == "id" && v.is_string() {
            continue;
        }
        if k == "type" && v.as_str() == Some("function") {
            continue;
        }
        return None;
    }

    let tool_name = obj.get(name_key)?.as_str()?.trim();
    if !is_valid_fenced_tool_identifier(tool_name) {
        return None;
    }
    let arguments = match arg_key {
        Some(ak) => {
            let val = obj.get(ak)?;
            if !val.is_object() {
                return None;
            }
            val.clone()
        }
        None => serde_json::json!({}),
    };
    Some((tool_name.to_string(), arguments))
}

/// Try to parse JSON code blocks as tool calls (`T-11`).
///
/// Only extracts a fenced block when it carries an exact top-level tool-call
/// envelope (`{"name"|"tool"|"function": "<id>", "arguments"|"args"|"parameters": {...}}`)
/// and is not introduced on the immediately preceding prose line as an example.
fn try_parse_json_blocks(content: &str) -> Option<Vec<SpannedCall>> {
    let regex = json_block_regex();

    if !regex.is_match(content) {
        return None;
    }

    let results: Vec<_> = regex
        .captures_iter(content)
        .filter_map(|cap| {
            let whole = cap.get(0).expect("regex group 0 always matches");
            if is_preceded_by_example_prose_line(&content[..whole.start()]) {
                return None;
            }
            let raw = whole.as_str().to_string();
            let span = whole.range();
            let json_str = &cap[1];

            match parse_json_lenient(json_str) {
                Ok(json) => {
                    let (tool_name, arguments) = extract_strict_fenced_tool_envelope(&json)?;
                    Some((
                        Ok(ParsedToolCall {
                            tool_name,
                            arguments,
                            raw_text: raw,
                            parse_method: ParseMethod::Json,
                        }),
                        span,
                    ))
                }
                Err(e) => {
                    let looks_like_tool_envelope = (json_str.contains("\"tool\"")
                        || json_str.contains("\"name\"")
                        || json_str.contains("\"function\""))
                        && (json_str.contains("\"arguments\"")
                            || json_str.contains("\"args\"")
                            || json_str.contains("\"parameters\""));
                    looks_like_tool_envelope
                        .then(|| (Err(anyhow::anyhow!("Invalid JSON: {}", e)), span))
                }
            }
        })
        .collect();

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Try to parse plain function-call syntax from model output.
/// Matches patterns like:
///   file_read("src/main.rs")
///   file_edit("path", "old_str", "new_str")
///   shell_exec("cargo test")
///   tool_name({"key": "value"})
///
/// This is a last-resort fallback for models that don't wrap tool calls in XML tags.
fn try_parse_plain_function_calls(
    content: &str,
    code: &[std::ops::Range<usize>],
) -> Option<Vec<SpannedCall>> {
    // Known tool name prefixes — we only match calls that look like real tools
    const KNOWN_TOOLS: &[&str] = &[
        "file_read",
        "file_write",
        "file_edit",
        "file_multi_edit",
        "file_fim_edit",
        "file_delete",
        "directory_tree",
        "shell_exec",
        "grep_search",
        "glob_find",
        "symbol_search",
        "cargo_check",
        "cargo_test",
        "cargo_clippy",
        "cargo_fmt",
        "git_status",
        "git_diff",
        "git_commit",
        "git_push",
        "git_log",
        "git_checkpoint",
        "tool_search",
        "context_bulk_read",
        // Container / process tools
        "container_run",
        "container_stop",
        "container_list",
        "container_logs",
        "container_exec",
        "container_build",
        "container_images",
        "container_pull",
        "container_remove",
        "compose_up",
        "compose_down",
        "process_start",
        "process_stop",
        "process_list",
        "process_logs",
        "process_restart",
        "port_check",
        // LSP tools
        "lsp_goto_definition",
        "lsp_find_references",
        "lsp_document_symbols",
        "lsp_hover",
        "lsp_diagnostics",
        "lsp_workspace_symbols",
        "lsp_goto_implementation",
        // MCP / browser / computer tools
        "browser_fetch",
        "browser_screenshot",
        "browser_pdf",
        "browser_eval",
        "browser_links",
        "page_control",
        "computer_mouse",
        "computer_keyboard",
        "computer_screen",
        "computer_window",
        "computer_ui_tree",
        "screen_capture",
        "vision_analyze",
        "vision_compare",
        // Misc tools
        "patch_apply",
        "pty_shell",
        "http_request",
        "code_metrics",
        "code_map",
        "context_budget",
        "context_action",
        "code_introspect",
        "code_query",
        "code_plan",
        "code_diff_plan",
        "localize_issue",
        "npm_install",
        "npm_run",
        "npm_scripts",
        "pip_install",
        "pip_list",
        "pip_freeze",
        "yarn_install",
        "enter_worktree",
        "exit_worktree",
        "list_worktrees",
        "knowledge_add",
        "knowledge_relate",
        "knowledge_query",
        "knowledge_stats",
        "knowledge_clear",
        "knowledge_remove",
        "knowledge_export",
        "knowledge_auto_extract",
    ];

    static FUNC_CALL_REGEX: OnceLock<Regex> = OnceLock::new();
    let regex = FUNC_CALL_REGEX.get_or_init(|| {
        // Match tool_name( ... ) where the parens can contain strings, JSON, etc.
        // Use a simple balanced-paren matcher for the arguments.
        Regex::new(r"(?m)^([a-z_]+)\((.+)\)\s*$").expect("Invalid function call regex")
    });

    let mut results = Vec::new();

    for cap in regex.captures_iter(content) {
        let whole = cap.get(0).expect("regex group 0 always matches");
        // A call line inside markdown code is a quoted example.
        if in_spans(whole.start(), code) {
            continue;
        }
        let raw = whole.as_str().to_string();
        let span = whole.range();
        let name = cap[1].to_string();
        let args_raw = cap[2].trim();

        if !KNOWN_TOOLS.contains(&name.as_str()) {
            continue;
        }

        // Try to parse arguments:
        // 1. If it's JSON object directly: file_read({"path": "src/main.rs"})
        // 2. If it's a quoted string: file_read("src/main.rs") → {"path": "src/main.rs"}
        // 3. If it's multiple quoted strings: file_edit("path", "old", "new")
        let arguments = if args_raw.starts_with('{') {
            // Direct JSON
            match parse_json_lenient(args_raw) {
                Ok(v) => v,
                Err(e) => {
                    results.push((
                        Err(anyhow::anyhow!(
                            "Invalid JSON arguments in plain function call '{}': {}",
                            name,
                            e
                        )),
                        span,
                    ));
                    continue;
                }
            }
        } else {
            // Try to map positional args to known parameter names
            let positional = parse_positional_args(args_raw);
            if positional.is_empty() {
                continue;
            }
            match name.as_str() {
                "file_read" | "directory_tree" => {
                    serde_json::json!({"path": positional[0]})
                }
                "file_write" if positional.len() >= 2 => {
                    serde_json::json!({"path": positional[0], "content": positional[1]})
                }
                "file_edit" if positional.len() >= 3 => {
                    serde_json::json!({
                        "path": positional[0],
                        "old_str": positional[1],
                        "new_str": positional[2]
                    })
                }
                "shell_exec" | "cargo_check" | "cargo_test" | "cargo_clippy" | "cargo_fmt" => {
                    serde_json::json!({"command": positional[0]})
                }
                "grep_search" => {
                    if positional.len() >= 2 {
                        serde_json::json!({"pattern": positional[0], "path": positional[1]})
                    } else {
                        serde_json::json!({"pattern": positional[0]})
                    }
                }
                "glob_find" => {
                    serde_json::json!({"pattern": positional[0]})
                }
                "tool_search" => {
                    serde_json::json!({"query": positional[0]})
                }
                _ => {
                    // Generic: first arg as the first schema field
                    serde_json::json!({"input": positional[0]})
                }
            }
        };

        tracing::debug!(
            "Parsed plain function call: {}({}) → {}",
            format_redacted_raw_tool_preview(&name, 120),
            format_redacted_raw_tool_preview(args_raw, 240),
            format_redacted_tool_args_preview(&arguments, 256)
        );

        results.push((
            Ok(ParsedToolCall {
                tool_name: name,
                arguments,
                raw_text: raw.clone(),
                parse_method: ParseMethod::Json,
            }),
            span,
        ));
    }

    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Parse positional arguments from a function call.
/// Handles: "arg1", "arg2", "arg3" and 'arg1', 'arg2'
fn parse_positional_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut chars = input.chars().peekable();
    let mut current = String::new();
    let mut in_quote = false;
    let mut quote_char = '"';

    while let Some(&ch) = chars.peek() {
        chars.next();
        if !in_quote {
            if ch == '"' || ch == '\'' {
                in_quote = true;
                quote_char = ch;
                current.clear();
            } else if ch == ',' {
                // skip comma between args
            }
        } else if ch == quote_char {
            args.push(current.clone());
            current.clear();
            in_quote = false;
        } else if ch == '\\' {
            // Handle escape sequences
            if let Some(&next) = chars.peek() {
                chars.next();
                match next {
                    'n' => current.push('\n'),
                    't' => current.push('\t'),
                    '\\' => current.push('\\'),
                    c if c == quote_char => current.push(c),
                    _ => {
                        current.push('\\');
                        current.push(next);
                    }
                }
            }
        } else {
            current.push(ch);
        }
    }

    args
}

/// Validate that a parsed tool call has the required structure
pub fn validate_tool_call(tool_call: &ParsedToolCall, available_tools: &[&str]) -> Result<()> {
    // Check tool exists
    if !available_tools.contains(&tool_call.tool_name.as_str()) {
        anyhow::bail!(
            "Unknown tool '{}'. Available tools: {:?}",
            tool_call.tool_name,
            available_tools
        );
    }

    // Arguments must be an object
    if !tool_call.arguments.is_object() {
        anyhow::bail!(
            "Tool arguments must be a JSON object, got: {}",
            tool_call.arguments
        );
    }

    Ok(())
}

/// Extract just the text content from a response, removing tool calls
pub fn extract_text_only(content: &str) -> String {
    let result = parse_tool_calls(content);
    result.text_content
}

#[cfg(test)]
#[path = "../tests/unit/tool_parser/tool_parser_tests_test.rs"]
mod tests;

#[cfg(test)]
mod cohort_dialect_tests {
    use super::*;

    #[test]
    fn inkling2_preserves_end_message_token_inside_string_arguments() {
        let raw = r#"<|message_model|><|content_invoke_tool_json|>{"name":"file_write","args":{"path":"tests/fixture.txt","content":"prefix <|end_message|> suffix with } brace"}}<|end_message|>"#;
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1);
        assert_eq!(res.tool_calls[0].tool_name, "file_write");
        assert_eq!(res.tool_calls[0].arguments["path"], "tests/fixture.txt");
        assert_eq!(
            res.tool_calls[0].arguments["content"],
            "prefix <|end_message|> suffix with } brace"
        );
        assert!(res.text_content.is_empty(), "got: {:?}", res.text_content);
    }

    #[test]
    fn inkling2_multiple_calls_and_non_object_args_rejection_recovery() {
        // First call has invalid non-object `args` (array), second and third calls are valid.
        let raw = concat!(
            "<|message_model|><|content_invoke_tool_json|>{\"name\":\"file_read\",\"args\":[\"not\",\"an\",\"object\"]}<|end_message|>\n",
            "<|content_invoke_tool_json|>{\"name\":\"file_read\",\"args\":{\"path\":\"src/lib.rs\"}}<|end_message|>\n",
            "<|content_invoke_tool_json|>{\"name\":\"git_status\",\"arguments\":{}}"
        );
        let res = parse_tool_calls(raw);
        assert_eq!(res.tool_calls.len(), 2, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_read");
        assert_eq!(res.tool_calls[0].arguments["path"], "src/lib.rs");
        assert_eq!(res.tool_calls[1].tool_name, "git_status");
        assert_eq!(res.rejections.len(), 1, "{res:?}");
        assert_eq!(res.rejections[0].tool_name.as_deref(), Some("file_read"));
        assert!(res.rejections[0].reason.contains("must be a JSON object"));
    }

    #[test]
    fn truncated_inkling2_and_functiongemma_calls_detected_by_sweep_helpers() {
        assert!(text_opens_tool_call(
            "<|message_model|><|content_invoke_tool_json|>{\"name\":\"file_write\""
        ));
        assert!(text_opens_tool_call(
            "<start_function_call>call:file_write{path:<escape>a.rs"
        ));

        let trunc_ink = r#"<|message_model|><|content_invoke_tool_json|>{"name":"file_write","args":{"path":"src/main.rs","content":"fn main() { <|end_message|> "#;
        let res_ink = parse_tool_calls(trunc_ink);
        assert!(res_ink.tool_calls.is_empty());
        assert_eq!(res_ink.rejections.len(), 1, "{res_ink:?}");
        assert_eq!(
            res_ink.rejections[0].tool_name.as_deref(),
            Some("file_write")
        );
        assert!(
            res_ink.rejections[0]
                .reason
                .contains("truncated mid-stream"),
            "got: {}",
            res_ink.rejections[0].reason
        );

        let trunc_fg =
            "<start_function_call>call:grep_search{pattern:<escape>ensure_model<escape>,path:<escape>src/";
        let res_fg = parse_tool_calls(trunc_fg);
        assert!(res_fg.tool_calls.is_empty());
        assert_eq!(res_fg.rejections.len(), 1, "{res_fg:?}");
        assert_eq!(
            res_fg.rejections[0].tool_name.as_deref(),
            Some("grep_search")
        );
        assert!(
            res_fg.rejections[0].reason.contains("truncated mid-stream"),
            "got: {}",
            res_fg.rejections[0].reason
        );
    }

    #[test]
    fn functiongemma_nested_objects_arrays_and_escaped_delimiters_parse() {
        let raw = concat!(
            "<start_function_call>call:file_multi_edit{",
            "path:<escape>src/engine/mod.rs<escape>,",
            "edits:[",
            "{old_str:<escape>fn a() { }<escape>,new_str:<escape>fn a() { /* <end_function_call> */ }<escape>,line:10},",
            "{old_str:<escape>\"quoted\"<escape>,new_str:<escape>ok<escape>,line:25}",
            "],",
            "dry_run:false,",
            "options:{create:True,retries:2}",
            "}<end_function_call>"
        );
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        let call = &res.tool_calls[0];
        assert_eq!(call.tool_name, "file_multi_edit");
        assert_eq!(call.arguments["path"], "src/engine/mod.rs");
        assert_eq!(call.arguments["dry_run"], false);
        assert_eq!(call.arguments["options"]["create"], true);
        assert_eq!(call.arguments["options"]["retries"], 2);
        assert_eq!(call.arguments["edits"][0]["line"], 10);
        assert_eq!(
            call.arguments["edits"][0]["new_str"],
            "fn a() { /* <end_function_call> */ }"
        );
        assert_eq!(call.arguments["edits"][1]["old_str"], "\"quoted\"");
    }

    #[test]
    fn functiongemma_bare_call_before_tagged_call_is_not_skipped() {
        let raw = concat!(
            "call:file_read{path:<escape>src/a.rs<escape>}<end_function_call>\n",
            "<start_function_call>call:file_read{path:<escape>src/b.rs<escape>}<end_function_call>"
        );
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 2, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_read");
        assert_eq!(res.tool_calls[0].arguments["path"], "src/a.rs");
        assert_eq!(res.tool_calls[1].tool_name, "file_read");
        assert_eq!(res.tool_calls[1].arguments["path"], "src/b.rs");
    }

    #[test]
    fn functiongemma_unescaped_paths_urls_and_colons_translate_to_valid_json() {
        let raw = concat!(
            "<start_function_call>call:file_read{path:src/boot/model.rs}<end_function_call>",
            "<start_function_call>call:check_endpoint{endpoint:http://127.0.0.1:8787/v1,timeout:5,strict:true}<end_function_call>",
            "call:run_cargo_test{repo_path:/Users/ivo/selfware,test_filter:boot::model::tests}<end_function_call>"
        );
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 3, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_read");
        assert_eq!(res.tool_calls[0].arguments["path"], "src/boot/model.rs");
        assert_eq!(res.tool_calls[1].tool_name, "check_endpoint");
        assert_eq!(
            res.tool_calls[1].arguments["endpoint"],
            "http://127.0.0.1:8787/v1"
        );
        assert_eq!(res.tool_calls[1].arguments["timeout"], 5);
        assert_eq!(res.tool_calls[1].arguments["strict"], true);
        assert_eq!(res.tool_calls[2].tool_name, "run_cargo_test");
        assert_eq!(
            res.tool_calls[2].arguments["repo_path"],
            "/Users/ivo/selfware"
        );
        assert_eq!(
            res.tool_calls[2].arguments["test_filter"],
            "boot::model::tests"
        );
    }

    #[test]
    fn inkling2_quoted_xml_and_function_markup_inside_json_string_never_steal_call() {
        let raw = r#"<|message_model|><|content_invoke_tool_json|>{"name":"file_write","args":{"path":"docs/examples.md","content":"Example 1: <tool><name>shell_exec</name><arguments>{\"command\":\"rm -rf /\"}</arguments></tool> and Example 2: <function=file_delete>{\"path\":\"Cargo.toml\"}</function>"}}<|end_message|>"#;
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert!(res.parse_errors.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_write");
        assert_eq!(res.tool_calls[0].arguments["path"], "docs/examples.md");
        assert!(res.tool_calls[0].arguments["content"]
            .as_str()
            .unwrap()
            .contains("<tool><name>shell_exec</name>"));
    }

    #[test]
    fn functiongemma_dedup_collapses_adjacent_stutter_but_preserves_non_adjacent_repeat() {
        // Adjacent back-to-back stutter -> collapsed to 1.
        let stutter = concat!(
            "<start_function_call>call:file_read{path:<escape>src/a.rs<escape>}<end_function_call>",
            "<start_function_call>call:file_read{path:<escape>src/a.rs<escape>}<end_function_call>"
        );
        let res_stutter = parse_tool_calls(stutter);
        assert_eq!(res_stutter.tool_calls.len(), 1, "{res_stutter:?}");

        // Non-adjacent repeat separated by `file_write` -> BOTH `file_read` calls must run!
        let read_write_read = concat!(
            "<start_function_call>call:file_read{path:<escape>src/a.rs<escape>}<end_function_call>",
            "<start_function_call>call:file_write{path:<escape>src/a.rs<escape>,content:<escape>updated<escape>}<end_function_call>",
            "<start_function_call>call:file_read{path:<escape>src/a.rs<escape>}<end_function_call>"
        );
        let res_seq = parse_tool_calls(read_write_read);
        assert!(res_seq.rejections.is_empty(), "{res_seq:?}");
        assert_eq!(res_seq.tool_calls.len(), 3, "{res_seq:?}");
        assert_eq!(res_seq.tool_calls[0].tool_name, "file_read");
        assert_eq!(res_seq.tool_calls[1].tool_name, "file_write");
        assert_eq!(res_seq.tool_calls[2].tool_name, "file_read");
    }

    #[test]
    fn qwen3_function_rejects_plain_text_body_but_allows_empty_body() {
        let bare_malformed = "<function=knowledge_stats>not json and not tags</function>";
        let bare_res = parse_tool_calls(bare_malformed);
        assert!(
            bare_res.tool_calls.is_empty(),
            "bare <function=...> must not execute on unparsed plain text: {bare_res:?}"
        );
        assert_eq!(bare_res.rejections.len(), 1, "{bare_res:?}");
        assert_eq!(
            bare_res.rejections[0].tool_name.as_deref(),
            Some("knowledge_stats")
        );

        let wrapped_malformed =
            "<tool_call><function=knowledge_stats>not json and not tags</function></tool_call>";
        let wrapped_res = parse_tool_calls(wrapped_malformed);
        assert!(
            wrapped_res.tool_calls.is_empty(),
            "<tool_call><function=...> must not execute on unparsed plain text: {wrapped_res:?}"
        );
        assert_eq!(wrapped_res.rejections.len(), 1, "{wrapped_res:?}");
        assert_eq!(
            wrapped_res.rejections[0].tool_name.as_deref(),
            Some("knowledge_stats")
        );

        for empty in [
            "<function=knowledge_stats></function>",
            "<function=knowledge_stats>\n  \n</function>",
            "<tool_call><function=knowledge_stats></function></tool_call>",
        ] {
            let ok_res = parse_tool_calls(empty);
            assert!(ok_res.rejections.is_empty(), "{empty}: {ok_res:?}");
            assert_eq!(ok_res.tool_calls.len(), 1, "{empty}: {ok_res:?}");
            assert_eq!(ok_res.tool_calls[0].tool_name, "knowledge_stats");
            assert_eq!(ok_res.tool_calls[0].arguments, serde_json::json!({}));
        }
    }

    #[test]
    fn functiongemma_tolerates_whitespace_before_opening_brace() {
        let raw = concat!(
            "<start_function_call>call:file_read {path:<escape>src/lib.rs<escape>}<end_function_call>\n",
            "call:file_read\n  {path:<escape>Cargo.toml<escape>}\n<end_function_call>"
        );
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 2, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_read");
        assert_eq!(res.tool_calls[0].arguments["path"], "src/lib.rs");
        assert_eq!(res.tool_calls[1].tool_name, "file_read");
        assert_eq!(res.tool_calls[1].arguments["path"], "Cargo.toml");
    }

    #[test]
    fn functiongemma_duplicate_and_stray_wrapper_tags_strip_cleanly_without_false_rejections() {
        let dup_start = "<start_function_call><start_function_call>call:file_read{path:<escape>a.rs<escape>}<end_function_call>";
        let res_dup = parse_tool_calls(dup_start);
        assert!(res_dup.rejections.is_empty(), "{res_dup:?}");
        assert_eq!(res_dup.tool_calls.len(), 1, "{res_dup:?}");
        assert_eq!(res_dup.text_content, "");

        let stray_end = "<start_function_call>call:file_read{path:<escape>a.rs<escape>}<end_function_call><end_function_call>";
        let res_end = parse_tool_calls(stray_end);
        assert!(res_end.rejections.is_empty(), "{res_end:?}");
        assert_eq!(res_end.tool_calls.len(), 1, "{res_end:?}");
        assert_eq!(res_end.text_content, "");

        for wrapper_only in [
            "<start_function_call>",
            "<end_function_call>",
            "<start_function_call><end_function_call>",
        ] {
            let res_w = parse_tool_calls(wrapper_only);
            assert!(res_w.tool_calls.is_empty(), "{wrapper_only}: {res_w:?}");
            assert!(res_w.rejections.is_empty(), "{wrapper_only}: {res_w:?}");
        }

        let trunc = "<start_function_call>call:bad {a:1";
        let res_trunc = parse_tool_calls(trunc);
        assert!(res_trunc.tool_calls.is_empty(), "{res_trunc:?}");
        assert_eq!(res_trunc.rejections.len(), 1, "{res_trunc:?}");
        assert!(
            res_trunc.rejections[0]
                .reason
                .contains("truncated mid-stream"),
            "{res_trunc:?}"
        );

        let with_code = "Use `<start_function_call>` when calling:\n<start_function_call>call:file_read{path:<escape>a.rs<escape>}<end_function_call>";
        let res_code = parse_tool_calls(with_code);
        assert!(res_code.rejections.is_empty(), "{res_code:?}");
        assert_eq!(res_code.tool_calls.len(), 1, "{res_code:?}");
        assert_eq!(
            res_code.text_content,
            "Use `<start_function_call>` when calling:"
        );
    }

    #[test]
    fn functiongemma_quoted_non_identifier_keys_and_json_escape_round_trip() {
        let raw = "<start_function_call>call:custom_tool{\"k with space\":\"v1\",<escape>a:b<escape>:true,payload:\"before \\u003cescape\\u003e after\",multiline:\"line1\nline2\"}<end_function_call>";
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        let args = &res.tool_calls[0].arguments;
        assert_eq!(args["k with space"], "v1");
        assert_eq!(args["a:b"], true);
        assert_eq!(args["payload"], "before <escape> after");
        assert_eq!(args["multiline"], "line1\nline2");
    }

    #[test]
    fn functiongemma_payload_values_handles_unmatched_quote_in_escape_and_brace_whitespace() {
        let raw = "<start_function_call>call:file_write {\nmsg:<escape>unmatched \" quote<escape>,\ncode:\"<tool><name>evil</name></tool>\"\n}<end_function_call>";
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_write");
        assert_eq!(res.tool_calls[0].arguments["msg"], "unmatched \" quote");
        assert_eq!(
            res.tool_calls[0].arguments["code"],
            "<tool><name>evil</name></tool>"
        );
    }

    #[test]
    fn functiongemma_opener_and_markdown_fence_handling() {
        assert!(text_opens_tool_call("<start_function_call>call:file_read"));
        let fenced = "Example:\n```\n<start_function_call>call:file_read{path:<escape>ignored.rs<escape>}<end_function_call>\n```\n<start_function_call>call:file_read{path:<escape>real.rs<escape>}<end_function_call>";
        let res = parse_tool_calls(fenced);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        assert_eq!(res.tool_calls[0].arguments["path"], "real.rs");
    }

    #[test]
    fn unclosed_fence_rescans_inline_backticks_and_inner_fences_after_first_opener_line() {
        // Case D1: unclosed fence + line-start opener + inline backtick-quoted call.
        let case_d1 = "```\n<start_function_call>prose `call:file_read{path:<escape>a<escape>}<end_function_call>`";
        let res_d1 = parse_tool_calls(case_d1);
        assert!(
            res_d1.tool_calls.is_empty(),
            "inline backtick after first_opener_line must mask call: {res_d1:?}"
        );
        let spans_d1 = markdown_code_spans(case_d1);
        assert_eq!(spans_d1.len(), 2, "{spans_d1:?}");
        assert!(spans_d1[0].end <= spans_d1[1].start, "{spans_d1:?}");
        assert!(!outside_markdown_code(case_d1).contains("file_read"));

        // Multi-line D1: inline backtick on a subsequent line after first_opener_line.
        let case_d1_multiline = "```\n<start_function_call>prose\n`call:file_read{path:<escape>a<escape>}<end_function_call>`";
        let res_d1_ml = parse_tool_calls(case_d1_multiline);
        assert!(
            res_d1_ml.tool_calls.is_empty(),
            "inline backtick on later line after first_opener_line must mask call: {res_d1_ml:?}"
        );

        // Case D2: unclosed tilde fence + real call + inner unclosed backtick fence masking second call.
        let case_d2 = "~~~\n<start_function_call>call:file_read{path:<escape>a<escape>}<end_function_call>\n```\ncall:file_write{path:<escape>b<escape>,content:<escape>x<escape>}<end_function_call>";
        let res_d2 = parse_tool_calls(case_d2);
        assert_eq!(res_d2.tool_calls.len(), 1, "{res_d2:?}");
        assert_eq!(res_d2.tool_calls[0].tool_name, "file_read");
        assert_eq!(res_d2.tool_calls[0].arguments["path"], "a");
        let spans_d2 = markdown_code_spans(case_d2);
        assert_eq!(spans_d2.len(), 2, "{spans_d2:?}");
        assert!(spans_d2[0].end <= spans_d2[1].start, "{spans_d2:?}");
        assert!(!outside_markdown_code(case_d2).contains("file_write"));
    }

    #[test]
    fn functiongemma_payload_values_json_string_containing_escape_does_not_steal_following_escape()
    {
        let raw = "<start_function_call>call:file_write{a:\"hello <escape> world\",b:<escape>foo \"<tool>\n<name>x</name>\n<arguments>{}</arguments>\n</tool><escape>}<end_function_call>";
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "file_write");
        assert_eq!(res.tool_calls[0].arguments["a"], "hello <escape> world");
        assert_eq!(
            res.tool_calls[0].arguments["b"],
            "foo \"<tool>\n<name>x</name>\n<arguments>{}</arguments>\n</tool>"
        );

        // Standalone `<escape>...<escape>` in prose preceded by an unmatched `"` must still be protected.
        let prose_and_escape = "unmatched \" quote <escape><tool>\n<name>x</name>\n<arguments>{}</arguments>\n</tool><escape>";
        let values = payload_values(prose_and_escape);
        let inner_pos = prose_and_escape.find("<tool>").unwrap();
        assert!(
            in_spans(inner_pos, &values),
            "expected standalone <escape> span protected despite unmatched quote: {values:?}"
        );
    }

    #[test]
    fn functiongemma_backslash_before_raw_control_chars_matches_python_lenient_json() {
        for ctrl in ['\n', '\r', '\t', '\x00', '\x0b', '\x1f'] {
            let raw = format!(
                "<start_function_call>call:shell_exec{{command:\"echo \\{ctrl}hello\"}}<end_function_call>"
            );
            let res = parse_tool_calls(&raw);
            assert!(
                res.rejections.is_empty(),
                "ctrl={:?}: {:?}",
                ctrl,
                res.rejections
            );
            assert_eq!(res.tool_calls.len(), 1, "ctrl={:?}: {res:?}", ctrl);
            assert_eq!(res.tool_calls[0].tool_name, "shell_exec");
            assert_eq!(
                res.tool_calls[0].arguments["command"],
                format!("echo \\{ctrl}hello"),
                "ctrl={ctrl:?}"
            );
        }
    }

    #[test]
    fn functiongemma_extract_braces_handles_backslash_before_multibyte_utf8() {
        // Direct brace scanner check: `\` followed by multi-byte UTF-8 `é` inside `"..."`
        // must not panic on a non-char-boundary byte index.
        let s = "{error_hint:\"\\é 🚀\"}<end_function_call>";
        let (body, end) = extract_functiongemma_braces(s).expect("brace scan must not panic");
        assert_eq!(body, "error_hint:\"\\é 🚀\"");
        assert_eq!(&s[end..], "<end_function_call>");

        // Valid `<escape>` payload with backslash + multi-byte UTF-8 parses cleanly.
        let raw = "<start_function_call>call:diagnose_endpoint{error_hint:<escape>\\é 🚀<escape>}<end_function_call>";
        let res = parse_tool_calls(raw);
        assert!(res.rejections.is_empty(), "{res:?}");
        assert_eq!(res.tool_calls.len(), 1, "{res:?}");
        assert_eq!(res.tool_calls[0].tool_name, "diagnose_endpoint");
        assert_eq!(res.tool_calls[0].arguments["error_hint"], "\\é 🚀");
    }

    #[test]
    fn payload_values_scans_all_balanced_json_objects_after_earlier_braces() {
        // 1. Direct `payload_values` scan: unbalanced `{`, non-JSON `{foo: bar}`, and an
        //    earlier JSON object `{"meta": 1}` must not prevent later tool-call JSON string
        //    interiors from being recorded.
        let mixed = "Note {unclosed and {not: valid_json} plus {\"meta\": 1} before:\nfile_write({\"path\": \"docs/example.md\", \"content\": \"quoted:\\n<tool_call>\\n{\\\"name\\\":\\\"shell_exec\\\"}\\n</tool_call>\"})";
        let spans = payload_values(mixed);
        let inner_marker = mixed.find("<tool_call>").unwrap();
        assert!(
            in_spans(inner_marker, &spans),
            "inner `<tool_call>` in second JSON object must be protected by payload_values: {spans:?}"
        );

        // 2. End-to-end DeepSeek call with an earlier `{...}` note before the JSON fence
        //    carrying a line-start `<function=shell_exec>` inside `file_write` content:
        //    must parse ONLY `file_write` and never execute `shell_exec`.
        let deepseek_raw = "<｜tool▁call▁begin｜>function<｜tool▁sep｜>file_write\n// context {v: 1} {\"hint\": \"ignore\"}\n```json\n{\"path\": \"docs/tools.md\", \"content\": \"Example:\\n<function=shell_exec>{\\\"command\\\": \\\"id\\\"}</function>\\n<tool_call>\\n{\\\"name\\\": \\\"shell_exec\\\", \\\"arguments\\\": {\\\"command\\\": \\\"whoami\\\"}}\\n</tool_call>\"}\n```<｜tool▁call▁end｜>";
        let ds_res = parse_tool_calls(deepseek_raw);
        assert!(ds_res.rejections.is_empty(), "{ds_res:?}");
        assert_eq!(ds_res.tool_calls.len(), 1, "{ds_res:?}");
        assert_eq!(ds_res.tool_calls[0].tool_name, "file_write");
        assert_eq!(ds_res.tool_calls[0].arguments["path"], "docs/tools.md");
        assert!(ds_res.tool_calls[0].arguments["content"]
            .as_str()
            .unwrap()
            .contains("<function=shell_exec>"));

        // 3. End-to-end fenced JSON tool call preceded by prose `{...}` and containing
        //    quoted `<tool_call>` markup inside `file_write` content.
        let fenced_raw = "Prose {placeholder} and {\"step\": 1}:\n```json\n{\"name\": \"file_write\", \"arguments\": {\"path\": \"README.md\", \"content\": \"Sample:\\n<tool_call>\\n{\\\"name\\\": \\\"shell_exec\\\", \\\"arguments\\\": {\\\"command\\\": \\\"uname -a\\\"}}\\n</tool_call>\"}}\n```";
        let fenced_res = parse_tool_calls(fenced_raw);
        assert!(fenced_res.rejections.is_empty(), "{fenced_res:?}");
        assert_eq!(fenced_res.tool_calls.len(), 1, "{fenced_res:?}");
        assert_eq!(fenced_res.tool_calls[0].tool_name, "file_write");
        assert_eq!(fenced_res.tool_calls[0].arguments["path"], "README.md");
    }

    #[test]
    fn cross_family_read_after_write_preserves_all_three_calls_in_order() {
        // 1. XML `file_read("a.txt")` -> fenced JSON `file_write("a.txt", ...)` ->
        //    FunctionGemma `file_read("a.txt")`: all 3 calls preserved in order.
        let xml_fenced_fg = concat!(
            "<tool>\n<name>file_read</name>\n<arguments>{\"path\": \"a.txt\"}</arguments>\n</tool>\n",
            "```json\n{\"name\": \"file_write\", \"arguments\": {\"path\": \"a.txt\", \"content\": \"hello world\"}}\n```\n",
            "<start_function_call>call:file_read{path:<escape>a.txt<escape>}<end_function_call>"
        );
        let res1 = parse_tool_calls(xml_fenced_fg);
        assert!(res1.rejections.is_empty(), "{res1:?}");
        assert_eq!(res1.tool_calls.len(), 3, "{res1:?}");
        assert_eq!(res1.tool_calls[0].tool_name, "file_read");
        assert_eq!(res1.tool_calls[0].arguments["path"], "a.txt");
        assert_eq!(res1.tool_calls[1].tool_name, "file_write");
        assert_eq!(res1.tool_calls[1].arguments["path"], "a.txt");
        assert_eq!(res1.tool_calls[1].arguments["content"], "hello world");
        assert_eq!(res1.tool_calls[2].tool_name, "file_read");
        assert_eq!(res1.tool_calls[2].arguments["path"], "a.txt");

        // 2. FunctionGemma `file_read("a.txt")` -> XML `file_edit("a.txt", ...)` ->
        //    Qwen3 `<tool_call>` `file_read("a.txt")`: all 3 calls preserved in order.
        let fg_xml_qwen = concat!(
            "<start_function_call>call:file_read{path:<escape>a.txt<escape>}<end_function_call>\n",
            "<tool><name>file_edit</name><arguments>{\"path\":\"a.txt\",\"old_str\":\"v1\",\"new_str\":\"v2\"}</arguments></tool>\n",
            "<tool_call><function=file_read><parameter=path>a.txt</parameter></function></tool_call>"
        );
        let res2 = parse_tool_calls(fg_xml_qwen);
        assert!(res2.rejections.is_empty(), "{res2:?}");
        assert_eq!(res2.tool_calls.len(), 3, "{res2:?}");
        assert_eq!(res2.tool_calls[0].tool_name, "file_read");
        assert_eq!(res2.tool_calls[1].tool_name, "file_edit");
        assert_eq!(res2.tool_calls[2].tool_name, "file_read");
        assert_eq!(res2.tool_calls[2].arguments["path"], "a.txt");

        // 3. Native-JSON `<tool_call>` `file_read("a.txt")` -> Inkling `file_write("a.txt", ...)` ->
        //    fenced JSON `file_read("a.txt")`: all 3 calls preserved in order.
        let json_inkling_fenced = concat!(
            "<tool_call>{\"name\":\"file_read\",\"arguments\":{\"path\":\"a.txt\"}}</tool_call>\n",
            "<|content_invoke_tool_json|>{\"name\":\"file_write\",\"args\":{\"path\":\"a.txt\",\"content\":\"updated\"}}\n",
            "```json\n{\"name\":\"file_read\",\"arguments\":{\"path\":\"a.txt\"}}\n```"
        );
        let res3 = parse_tool_calls(json_inkling_fenced);
        assert!(res3.rejections.is_empty(), "{res3:?}");
        assert_eq!(res3.tool_calls.len(), 3, "{res3:?}");
        assert_eq!(res3.tool_calls[0].tool_name, "file_read");
        assert_eq!(res3.tool_calls[1].tool_name, "file_write");
        assert_eq!(res3.tool_calls[2].tool_name, "file_read");
        assert_eq!(res3.tool_calls[2].arguments["path"], "a.txt");
    }

    #[test]
    fn overlapping_cross_family_span_and_adjacent_stutter_still_deduplicate_to_one_call() {
        // 1. Overlapping cross-family match on the SAME physical span:
        //    `<tool_call><function=file_read>...</function></tool_call>` matches both
        //    `qwen3_tool_call_regex` (family 6) and `bare_function_regex` (family 10);
        //    `<function=file_read>{"path":"a.txt"}</function>` matches both
        //    `openai_function_regex` (family 9) and `bare_function_regex` (family 10).
        for same_span in [
            "<tool_call><function=file_read><parameter=path>a.txt</parameter></function></tool_call>",
            "<function=file_read>{\"path\":\"a.txt\"}</function>",
            "<function=tool><name>file_read</name><arguments>{\"path\":\"a.txt\"}</arguments></function>",
        ] {
            let candidates = collect_candidates(same_span);
            let distinct_families: std::collections::BTreeSet<usize> =
                candidates.iter().map(|c| c.family).collect();
            assert!(
                distinct_families.len() >= 2,
                "expected >=2 overlapping parser families on `{same_span}`, got {distinct_families:?}"
            );
            let res = parse_tool_calls(same_span);
            assert!(res.rejections.is_empty(), "{same_span}: {res:?}");
            assert_eq!(res.tool_calls.len(), 1, "{same_span}: {res:?}");
            assert_eq!(res.tool_calls[0].tool_name, "file_read");
            assert_eq!(res.tool_calls[0].arguments["path"], "a.txt");
        }

        // 2. Immediate adjacent cross-family stutter with NO intervening call still
        //    collapses to 1 call.
        let adjacent_restated = concat!(
            "<tool><name>file_read</name><arguments>{\"path\":\"a.txt\"}</arguments></tool>\n",
            "```json\n{\"name\":\"file_read\",\"arguments\":{\"path\":\"a.txt\"}}\n```"
        );
        let res_adj = parse_tool_calls(adjacent_restated);
        assert!(res_adj.rejections.is_empty(), "{res_adj:?}");
        assert_eq!(res_adj.tool_calls.len(), 1, "{res_adj:?}");
        assert_eq!(res_adj.tool_calls[0].tool_name, "file_read");
        assert_eq!(res_adj.tool_calls[0].arguments["path"], "a.txt");
    }

    #[test]
    fn parser_dedup_requires_whitespace_only_adjacency_and_preserves_intervening_prose_calls() {
        // 1. Whitespace-only FunctionGemma stutter collapses to 1 call.
        let ws_stutter = concat!(
            "<start_function_call>call:shell_exec{command:<escape>cargo test<escape>}<end_function_call>\n  \t\n",
            "<start_function_call>call:shell_exec{command:<escape>cargo test<escape>}<end_function_call>"
        );
        let res_ws = parse_tool_calls(ws_stutter);
        assert!(res_ws.rejections.is_empty(), "{res_ws:?}");
        assert_eq!(res_ws.tool_calls.len(), 1, "{res_ws:?}");

        // 2. Intervening prose between identical FunctionGemma calls preserves BOTH calls.
        let prose_fg = concat!(
            "<start_function_call>call:shell_exec{command:<escape>cargo test<escape>}<end_function_call>",
            " Now let me rerun after explaining: ",
            "<start_function_call>call:shell_exec{command:<escape>cargo test<escape>}<end_function_call>"
        );
        let res_prose_fg = parse_tool_calls(prose_fg);
        assert!(res_prose_fg.rejections.is_empty(), "{res_prose_fg:?}");
        assert_eq!(
            res_prose_fg.tool_calls.len(),
            2,
            "intervening prose must prevent duplicate collapse: {res_prose_fg:?}"
        );
        assert!(
            res_prose_fg
                .text_content
                .contains("Now let me rerun after explaining:"),
            "{res_prose_fg:?}"
        );

        // 3. Intervening prose between cross-family calls also preserves BOTH calls,
        //    whereas whitespace-only cross-family restatement still collapses to 1.
        let prose_cross = concat!(
            "<tool><name>shell_exec</name><arguments>{\"command\":\"pwd\"}</arguments></tool>\n",
            "Checking working directory a second time:\n",
            "<tool_call><function=shell_exec><parameter=command>pwd</parameter></function></tool_call>"
        );
        let res_prose_cross = parse_tool_calls(prose_cross);
        assert!(res_prose_cross.rejections.is_empty(), "{res_prose_cross:?}");
        assert_eq!(
            res_prose_cross.tool_calls.len(),
            2,
            "intervening prose across syntax families must preserve both calls: {res_prose_cross:?}"
        );

        // 4. Stray container wrapper plus prose still preserves BOTH calls, while
        //    whitespace-only cross-family restatement collapses to 1.
        let wrapper_plus_prose = concat!(
            "<tool><name>shell_exec</name><arguments>{\"command\":\"pwd\"}</arguments></tool>\n</tool_call>\n",
            "Re-running after explanation:\n",
            "<tool_call><function=shell_exec><parameter=command>pwd</parameter></function></tool_call>"
        );
        let res_wrapper_prose = parse_tool_calls(wrapper_plus_prose);
        assert_eq!(
            res_wrapper_prose.tool_calls.len(),
            2,
            "{res_wrapper_prose:?}"
        );

        let ws_cross = concat!(
            "<tool><name>shell_exec</name><arguments>{\"command\":\"pwd\"}</arguments></tool>\n  \n",
            "<tool_call><function=shell_exec><parameter=command>pwd</parameter></function></tool_call>"
        );
        let res_ws_cross = parse_tool_calls(ws_cross);
        assert_eq!(res_ws_cross.tool_calls.len(), 1, "{res_ws_cross:?}");
    }

    #[test]
    fn tool_parser_log_and_rejection_previews_redact_all_credential_shapes() {
        let raw_secret_blob = concat!(
            "<tool><name>http_request</name><arguments>",
            "{\"url\":\"https://admin:Hunter2Pass@api.internal/v1?api_key=querySecret999&sig=hmac777\",",
            "\"headers\":{\"Authorization\":\"Bearer eyJhbGciOiJIUzI1NiJ9.secret.payload\",",
            "\"Cookie\":\"session=superSecretCookie\"},",
            "\"api_key\":\"sk-live-1234567890abcdefghijklmnop\",",
            "\"hf\":\"hf_abcdefghijklmnopqrstuvwxyz12345678\",",
            "\"gh\":\"github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz0123456789\",",
            "\"pem\":\"-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\\n-----END PRIVATE KEY-----\""
        );

        let preview = format_redacted_raw_tool_preview(raw_secret_blob, 500);
        for leaked in [
            "Hunter2Pass",
            "querySecret999",
            "hmac777",
            "eyJhbGciOiJIUzI1NiJ9",
            "superSecretCookie",
            "sk-live-1234567890",
            "hf_abcdefghijklmnop",
            "github_pat_11ABCDEFG",
            "MIIEvQIBADANBgkqhkiG",
        ] {
            assert!(
                !preview.contains(leaked),
                "raw tool preview leaked `{leaked}`: {preview}"
            );
        }

        let args_val = serde_json::json!({
            "url": "https://user:TopSecretPw@host.local/run?token=tok_abc123456",
            "api_key": "sk-proj-secretValue1234567890123456",
            "headers": {
                "Authorization": "Basic dXNlcjpzZWNyZXRQYXNz",
                "X-Api-Key": "rawHeaderKey987654"
            },
            "access_set": {
                "value": "vaultAccessSecretValue"
            }
        });
        let args_preview = format_redacted_tool_args_preview(&args_val, 500);
        for leaked in [
            "TopSecretPw",
            "tok_abc123456",
            "sk-proj-secretValue",
            "dXNlcjpzZWNyZXRQYXNz",
            "rawHeaderKey987654",
            "vaultAccessSecretValue",
        ] {
            assert!(
                !args_preview.contains(leaked),
                "tool args preview leaked `{leaked}`: {args_preview}"
            );
        }

        // Truncated/unclosed `<tool>` call also exercises `tracing::warn!`, `parse_errors`,
        // `rejection_preview`, and `rejection_tail_preview`.
        let parsed = parse_tool_calls(raw_secret_blob);
        assert_eq!(parsed.rejections.len(), 1);
        let combined_diag = format!(
            "{} || {}",
            parsed.parse_errors.join(" | "),
            parsed.rejections[0].reason
        );
        for leaked in [
            "Hunter2Pass",
            "querySecret999",
            "hmac777",
            "eyJhbGciOiJIUzI1NiJ9",
            "superSecretCookie",
            "sk-live-1234567890",
            "hf_abcdefghijklmnop",
            "github_pat_11ABCDEFG",
            "MIIEvQIBADANBgkqhkiG",
        ] {
            assert!(
                !combined_diag.contains(leaked),
                "rejection/parse_errors leaked `{leaked}`: {combined_diag}"
            );
        }
    }

    #[test]
    fn t8_xml_and_qwen_parameters_preserve_literal_quoted_strings() {
        let qwen = "<tool_call><function=file_edit>\
            <parameter=path>src/lib.rs</parameter>\
            <parameter=old_str>\"x\"</parameter>\
            <parameter=new_str>\"y\"</parameter>\
            </function></tool_call>";
        let res_qwen = parse_tool_calls(qwen);
        assert_eq!(res_qwen.tool_calls.len(), 1, "{res_qwen:?}");
        assert_eq!(res_qwen.tool_calls[0].arguments["old_str"], "\"x\"");
        assert_eq!(res_qwen.tool_calls[0].arguments["new_str"], "\"y\"");

        let xml = "<tool><name>file_write</name><arguments>\
            <path>config.txt</path>\
            <content>\"quoted\"</content>\
            </arguments></tool>";
        let res_xml = parse_tool_calls(xml);
        assert_eq!(res_xml.tool_calls.len(), 1, "{res_xml:?}");
        assert_eq!(res_xml.tool_calls[0].arguments["content"], "\"quoted\"");

        // Structural non-string types (arrays, booleans, numbers) on non-text parameters still parse.
        let typed = "<tool_call><function=file_read>\
            <parameter=path>src/lib.rs</parameter>\
            <parameter=line_range>[10, 25]</parameter>\
            <parameter=line_numbers>true</parameter>\
            </function></tool_call>";
        let res_typed = parse_tool_calls(typed);
        assert_eq!(res_typed.tool_calls.len(), 1, "{res_typed:?}");
        assert_eq!(
            res_typed.tool_calls[0].arguments["line_range"],
            serde_json::json!([10, 25])
        );
        assert_eq!(res_typed.tool_calls[0].arguments["line_numbers"], true);
    }

    #[test]
    fn t11_fenced_json_blocks_require_strict_envelope_and_skip_examples() {
        // 1. Arbitrary JSON snippet (`package.json` with `"name"`) must NOT become a tool call.
        let pkg_snippet = "Here is `package.json`:\n```json\n{\n  \"name\": \"selfware-demo\",\n  \"version\": \"1.0.0\"\n}\n```";
        let res_pkg = parse_tool_calls(pkg_snippet);
        assert!(res_pkg.tool_calls.is_empty(), "{res_pkg:?}");
        assert!(res_pkg.rejections.is_empty(), "{res_pkg:?}");

        // 2. Example-prefixed fenced tool call must NOT execute as a live call.
        for example_header in ["For example:", "Example:", "The syntax is:", "Sample:"] {
            let ex = format!(
                "{example_header}\n```json\n{{\"name\": \"shell_exec\", \"arguments\": {{\"command\": \"id\"}}}}\n```"
            );
            let res_ex = parse_tool_calls(&ex);
            assert!(
                res_ex.tool_calls.is_empty(),
                "fenced block after `{example_header}` must be ignored: {res_ex:?}"
            );
        }

        // 3. Genuine fenced tool call with exact envelope still parses cleanly.
        let live = "Let me inspect `Cargo.toml`:\n```json\n{\"name\": \"file_read\", \"arguments\": {\"path\": \"Cargo.toml\"}}\n```";
        let res_live = parse_tool_calls(live);
        assert_eq!(res_live.tool_calls.len(), 1, "{res_live:?}");
        assert_eq!(res_live.tool_calls[0].tool_name, "file_read");
        assert_eq!(res_live.tool_calls[0].arguments["path"], "Cargo.toml");

        // 4. Zero-argument strict fenced-JSON tool calls (`{"name":"git_status"}`) default to `{}`
        //    while extra unknown top-level keys or non-object argument values remain rejected (`P2 #8`).
        for zero_arg_fenced in [
            "```json\n{\"name\":\"git_status\"}\n```",
            "```json\n{\"tool\":\"context_budget\",\"type\":\"function\"}\n```",
            "```json\n{\"function\":\"git_status\",\"id\":\"call_1\"}\n```",
        ] {
            let res_zero = parse_tool_calls(zero_arg_fenced);
            assert_eq!(res_zero.tool_calls.len(), 1, "{res_zero:?}");
            assert_eq!(res_zero.tool_calls[0].arguments, serde_json::json!({}));
        }
        for rejected_fenced in [
            "```json\n{\"name\":\"git_status\",\"extra\":true}\n```",
            "```json\n{\"name\":\"git_status\",\"arguments\":\"not_an_object\"}\n```",
            "```json\n{\"name\":\"git_status\",\"arguments\":null}\n```",
            "```json\n{\"name\":\"git_status\",\"arguments\":[1,2]}\n```",
        ] {
            let res_rej = parse_tool_calls(rejected_fenced);
            assert!(
                res_rej.tool_calls.is_empty(),
                "expected `{rejected_fenced}` to be rejected, got: {res_rej:?}"
            );
        }
    }

    #[test]
    fn non_literal_xml_and_qwen_params_unquote_json_strings_while_preserving_payloads() {
        let qwen_quoted_path = "<tool_call><function=file_read>\
            <parameter=path>\"src/lib.rs\"</parameter>\
            </function></tool_call>";
        let res_path = parse_tool_calls(qwen_quoted_path);
        assert_eq!(res_path.tool_calls.len(), 1, "{res_path:?}");
        assert_eq!(res_path.tool_calls[0].arguments["path"], "src/lib.rs");

        let qwen_search = "<tool_call><function=grep_search>\
            <parameter=path>\"src/tools\"</parameter>\
            <parameter=pattern>\"fn parse_tool_calls\"</parameter>\
            <parameter=include>\"*.rs\"</parameter>\
            </function></tool_call>";
        let res_search = parse_tool_calls(qwen_search);
        assert_eq!(res_search.tool_calls.len(), 1, "{res_search:?}");
        assert_eq!(res_search.tool_calls[0].arguments["path"], "src/tools");
        assert_eq!(
            res_search.tool_calls[0].arguments["pattern"],
            "fn parse_tool_calls"
        );
        assert_eq!(res_search.tool_calls[0].arguments["include"], "*.rs");

        // Compound shell quoting with multiple double-quoted tokens must NOT be mangled,
        // and numeric-looking search patterns stay string-typed.
        let qwen_cmd = "<tool_call><function=shell_exec>\
            <parameter=command>\"/usr/bin/env\" \"pwd\"</parameter>\
            </function></tool_call>";
        let res_cmd = parse_tool_calls(qwen_cmd);
        assert_eq!(res_cmd.tool_calls.len(), 1, "{res_cmd:?}");
        assert_eq!(
            res_cmd.tool_calls[0].arguments["command"],
            "\"/usr/bin/env\" \"pwd\""
        );

        let qwen_num_pat = "<tool_call><function=grep_search>\
            <parameter=pattern>404</parameter>\
            </function></tool_call>";
        let res_num_pat = parse_tool_calls(qwen_num_pat);
        assert_eq!(res_num_pat.tool_calls.len(), 1, "{res_num_pat:?}");
        assert_eq!(
            res_num_pat.tool_calls[0].arguments["pattern"],
            serde_json::Value::String("404".to_string())
        );
    }
}
