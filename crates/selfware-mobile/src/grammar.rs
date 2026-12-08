//! Pure-Rust Schema-Guided JSON & Enum Token-Mask Decoding + Safe Bundle Normalizer.
//!
//! Guarantees that on-device `LFM3-1.7B GSQ-RCO` generation stays strictly inside
//! valid `MicroAppBundle` JSON structure and closed Rust enum vocabularies without
//! adding any external dependencies:
//! - Forces root `{` opening (no markdown fences or leading prose).
//! - Tracks container depth, string escapes, UTF-8 continuations, numbers, literals,
//!   and forces EOG immediately once the root `{...}` object closes.
//! - Constrains `"type"` values inside `ui_tree` (25 `UiNode` variants),
//!   root `layout_template` (6 [`crate::layout::AppLayoutTemplate`] presets),
//!   `swl_workflow.actions` (10 `SwlAction` variants), `swl_workflow.triggers`
//!   (3 `SwlTrigger` variants), and `swl_workflow.guardrails[*].check`
//!   (6 `GuardrailCheck` variants), plus `SummaryOp`, `ExportFormat`, and `#RRGGBB`
//!   for `accent_hex`.
//! - Blocks control characters and forbidden App Store 2.5.2 / Air-Gap security
//!   tokens (`<script`, `javascript:`, `http://`, `https://`, shell injections,
//!   backticks) both within single tokens and across BPE token boundaries.
//! - Includes a fail-open guard so an exotic BPE merge state can never produce
//!   all-`-inf` / NaN logits.
//! - Provides [`normalize_lfm3_bundle_json`] for benign declarative defaults while
//!   **never** stripping, hiding, or weakening any security violation enforced by
//!   [`crate::micro_app::validate_micro_app_bundle`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::engine::GgufTokenizer;
use crate::micro_app::{validate_app_id, MicroAppBundle, MAX_APP_ID_LEN};
use crate::voice_router::MOBILE_KV_PRECISION;

/// GGUF `TOKEN_TYPE_CONTROL` discriminant matching `src/engine/gguf_loader.rs`.
const TOKEN_TYPE_CONTROL: i32 = 3;

/// All 25 allowed native 120 Hz [`crate::micro_app::UiNode`] enum discriminants.
pub const ALLOWED_UI_NODE_TYPES: &[&str; 25] = &[
    "VStack",
    "HStack",
    "Grid",
    "Card",
    "Text",
    "Markdown",
    "Metric",
    "LineChart",
    "List",
    "Table",
    "Form",
    "TextInput",
    "Toggle",
    "Button",
    "Timer",
    "VoicePromptButton",
    "TabGroup",
    "Slider",
    "ProgressBar",
    "BarChart",
    "Checklist",
    "NumberInput",
    "SegmentedControl",
    "DatePicker",
    "SearchBar",
];

/// All 10 allowed local-only [`crate::micro_app::SwlAction`] enum discriminants.
pub const ALLOWED_SWL_ACTION_TYPES: &[&str; 10] = &[
    "AppendRecord",
    "UpdateRecord",
    "DeleteRecord",
    "ToggleRecordField",
    "IncrementField",
    "SetStateValue",
    "ComputeSummary",
    "SpeakText",
    "ExportLocalFile",
    "InvokePeripheral",
];

/// All 3 allowed [`crate::micro_app::SwlTrigger`] enum discriminants.
pub const ALLOWED_SWL_TRIGGER_TYPES: &[&str; 3] = &["VoicePhrase", "ButtonTap", "DailyReminder"];

/// All 6 allowed [`crate::micro_app::GuardrailCheck`] enum discriminants.
pub const ALLOWED_GUARDRAIL_CHECK_TYPES: &[&str; 6] = &[
    "RequireNonEmptyField",
    "MaxFieldLength",
    "NumericRange",
    "ForbidNetworkEgress",
    "RequireLocalStorageOnly",
    "MaxRecordsPerCollection",
];

/// All 7 allowed string [`crate::micro_app::SummaryOp`] variants (object variant
/// `{"percent_of_goal":{"goal":N}}` is also permitted via `{`).
pub const ALLOWED_SUMMARY_OPS: &[&str; 7] =
    &["count", "sum", "average", "min", "max", "latest", "streak"];

/// All 3 allowed [`crate::micro_app::ExportFormat`] variants.
pub const ALLOWED_EXPORT_FORMATS: &[&str; 3] = &["json", "csv", "markdown"];

/// All 6 allowed [`crate::layout::AppLayoutTemplate`] wire values.
pub const ALLOWED_LAYOUT_TEMPLATES: &[&str; 6] = &[
    "dashboard_grid",
    "master_detail_split",
    "focus_stage",
    "tracker_log",
    "feed_journal",
    "hardware_console",
];

/// Case-insensitive forbidden security/code-fence substrings blocked during
/// constrained decoding (mirroring `micro_app::check_safe_text`).
const FORBIDDEN_SUBSTRINGS: &[&[u8]] = &[
    b"<script",
    b"</script",
    b"<iframe",
    b"javascript:",
    b"vbscript:",
    b"data:text/html",
    b"eval(",
    b"new function(",
    b"document.cookie",
    b"window.location",
    b"xmlhttprequest",
    b"fetch(",
    b"websocket",
    b"onclick=",
    b"onerror=",
    b"onload=",
    b"$(",
    b"/bin/sh",
    b"/bin/bash",
    b"cmd.exe",
    b"powershell",
    b"os.system(",
    b"subprocess",
    b"exec(",
    b"system(",
    b"curl ",
    b"wget ",
    b"rm -rf",
    b"http://",
    b"https://",
    b"ws://",
    b"wss://",
    b"ftp://",
    b"<think>",
    b"</think>",
];

/// Maximum JSON container nesting depth tracked by the pushdown automaton.
const MAX_JSON_DEPTH: usize = 48;

/// Length of the rolling ASCII-lowercased tail kept inside free JSON strings to
/// block cross-token security payloads.
const RECENT_TAIL_CAP: usize = 20;

/// Honest runtime telemetry recorded by [`MicroAppGrammarMask`] (`AGENTS.md` Rule 3).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrammarMaskStats {
    /// Total decode steps evaluated by the grammar mask.
    pub total_steps: usize,
    /// Steps where at least one forbidden token was actively masked to `-inf`.
    pub masked_steps: usize,
    /// Steps where a closed enum or `#RRGGBB` hex constraint was active.
    pub enum_constrained_steps: usize,
    /// Steps where the model's unconstrained argmax token was blocked and redirected.
    pub top1_overrides: usize,
    /// Steps where masking would have left zero finite logits and fail-open triggered.
    pub fail_open_steps: usize,
}

impl GrammarMaskStats {
    /// Accumulate another turn or attempt's measured counters into `self`.
    pub fn merge(&mut self, other: Self) {
        self.total_steps = self.total_steps.saturating_add(other.total_steps);
        self.masked_steps = self.masked_steps.saturating_add(other.masked_steps);
        self.enum_constrained_steps = self
            .enum_constrained_steps
            .saturating_add(other.enum_constrained_steps);
        self.top1_overrides = self.top1_overrides.saturating_add(other.top1_overrides);
        self.fail_open_steps = self.fail_open_steps.saturating_add(other.fail_open_steps);
    }
}

#[derive(Debug, Clone, Copy)]
struct TokenMeta {
    start: u32,
    len: u16,
    flags: u8,
}

const FLAG_EOG: u8 = 1 << 0;
const FLAG_FORBIDDEN: u8 = 1 << 1;
const FLAG_PLAIN_STR_SAFE: u8 = 1 << 2;

/// Precomputed vocabulary piece table built once per loaded LFM3 model (~20 ms)
/// and shared cheaply across generations via `Arc`.
#[derive(Debug)]
pub struct MicroAppGrammarVocab {
    bytes_arena: Vec<u8>,
    meta: Vec<TokenMeta>,
    eog_ids: Vec<u32>,
    tokens_by_first_byte: Box<[Vec<u32>; 256]>,
    plain_str_safe_bits: Vec<u64>,
    non_plain_tokens: Vec<u32>,
    structural_tokens: Vec<u32>,
}

impl MicroAppGrammarVocab {
    /// Precompute decoded UTF-8 byte pieces and first-byte index buckets for
    /// every token in `tokenizer`.
    pub fn from_tokenizer(tokenizer: &GgufTokenizer) -> Self {
        let vocab_size = tokenizer.vocab_size();
        let mut pieces: Vec<Vec<u8>> = Vec::with_capacity(vocab_size);
        let mut control_ids: Vec<u32> = Vec::new();
        let mut eog_ids: Vec<u32> = Vec::new();
        let mut scratch = Vec::with_capacity(32);

        for idx in 0..vocab_size {
            let tid = idx as u32;
            let is_eog = tokenizer.is_eog(tid);
            if is_eog {
                eog_ids.push(tid);
            }
            let ttype = tokenizer.token_types.get(idx).copied().unwrap_or(1);
            if !is_eog && ttype == TOKEN_TYPE_CONTROL {
                control_ids.push(tid);
            }
            scratch.clear();
            tokenizer.decode_token_bytes(tid, false, &mut scratch);
            pieces.push(scratch.clone());
        }

        Self::from_pieces(pieces, eog_ids, control_ids)
    }

    /// Construct a precomputed vocabulary table directly from decoded byte pieces
    /// (useful for deterministic unit tests without loading a full GGUF file).
    pub fn from_pieces(pieces: Vec<Vec<u8>>, eog_ids: Vec<u32>, control_ids: Vec<u32>) -> Self {
        let vocab_size = pieces.len();
        let eog_set: HashSet<u32> = eog_ids.iter().copied().collect();
        let ctrl_set: HashSet<u32> = control_ids.iter().copied().collect();

        let total_bytes: usize = pieces.iter().map(Vec::len).sum();
        let mut bytes_arena = Vec::with_capacity(total_bytes);
        let mut meta = Vec::with_capacity(vocab_size);
        let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); 256];
        let mut plain_str_safe_bits = vec![0u64; vocab_size.div_ceil(64)];
        let mut non_plain_tokens = Vec::with_capacity(vocab_size / 8);
        let mut structural_tokens = Vec::with_capacity(2048);
        let mut lower_buf = Vec::with_capacity(64);

        for (idx, piece) in pieces.iter().enumerate() {
            let tid = idx as u32;
            let start = bytes_arena.len() as u32;
            let len = piece.len().min(u16::MAX as usize) as u16;
            let slice = &piece[..len as usize];
            bytes_arena.extend_from_slice(slice);

            let is_eog = eog_set.contains(&tid);
            let is_ctrl = ctrl_set.contains(&tid);
            let mut flags = 0u8;
            if is_eog {
                flags |= FLAG_EOG;
            }

            let forbidden = if is_eog {
                false
            } else if is_ctrl || slice.is_empty() {
                true
            } else {
                piece_is_globally_forbidden(slice, &mut lower_buf)
            };

            if forbidden {
                flags |= FLAG_FORBIDDEN;
            } else if !is_eog && !slice.is_empty() {
                if piece_is_plain_string_safe(slice) {
                    flags |= FLAG_PLAIN_STR_SAFE;
                    plain_str_safe_bits[idx >> 6] |= 1u64 << (idx & 63);
                } else {
                    non_plain_tokens.push(tid);
                }
                if piece_can_start_structural(slice) {
                    structural_tokens.push(tid);
                }
                buckets[slice[0] as usize].push(tid);
            }

            meta.push(TokenMeta { start, len, flags });
        }

        let tokens_by_first_byte: Box<[Vec<u32>; 256]> = buckets
            .into_boxed_slice()
            .try_into()
            .expect("exactly 256 byte buckets");

        Self {
            bytes_arena,
            meta,
            eog_ids,
            tokens_by_first_byte,
            plain_str_safe_bits,
            non_plain_tokens,
            structural_tokens,
        }
    }

    /// Total vocabulary size covered by this precomputed table.
    #[inline]
    pub fn vocab_size(&self) -> usize {
        self.meta.len()
    }

    /// Recognized end-of-generation token IDs.
    #[inline]
    pub fn eog_ids(&self) -> &[u32] {
        &self.eog_ids
    }

    #[inline]
    fn token_bytes(&self, tid: u32) -> &[u8] {
        let m = self.meta[tid as usize];
        let start = m.start as usize;
        &self.bytes_arena[start..start + m.len as usize]
    }
}

fn piece_is_globally_forbidden(bytes: &[u8], lower_buf: &mut Vec<u8>) -> bool {
    for &b in bytes {
        if b == b'`' || b == 0x7F || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) {
            return true;
        }
    }
    lower_buf.clear();
    lower_buf.extend(bytes.iter().map(u8::to_ascii_lowercase));
    FORBIDDEN_SUBSTRINGS
        .iter()
        .any(|pat| contains_subslice(lower_buf, pat))
}

fn piece_is_plain_string_safe(bytes: &[u8]) -> bool {
    if bytes.is_empty() || std::str::from_utf8(bytes).is_err() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b >= 0x20 && b != 0x7F && b != b'"' && b != b'\\' && b != b'`')
}

/// Returns `true` if `bytes` could plausibly be accepted at a compact JSON
/// structural position (outside strings/numbers/literals). Pre-filtering with
/// this cuts structural candidate scanning from ~35,000 space-prefixed BPE
/// words down to ~1,000 tokens.
fn piece_can_start_structural(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let rest = if bytes[0] == b' ' {
        if bytes.len() == 1 {
            return true;
        }
        &bytes[1..]
    } else {
        bytes
    };
    match rest[0] {
        b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"' | b'-' | b'0'..=b'9' => true,
        b't' => literal_prefix_compatible(rest, b"true"),
        b'f' => literal_prefix_compatible(rest, b"false"),
        b'n' => literal_prefix_compatible(rest, b"null"),
        _ => false,
    }
}

fn literal_prefix_compatible(slice: &[u8], lit: &[u8]) -> bool {
    let n = slice.len().min(lit.len());
    if slice[..n] != lit[..n] {
        return false;
    }
    if slice.len() > lit.len() {
        matches!(slice[lit.len()], b' ' | b',' | b'}' | b']')
    } else {
        true
    }
}

#[inline]
fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnumKind {
    UiNode,
    SwlAction,
    SwlTrigger,
    GuardrailCheck,
    SummaryOp,
    ExportFormat,
    LayoutTemplate,
}

impl EnumKind {
    #[inline]
    fn variants(self) -> &'static [&'static str] {
        match self {
            Self::UiNode => ALLOWED_UI_NODE_TYPES,
            Self::SwlAction => ALLOWED_SWL_ACTION_TYPES,
            Self::SwlTrigger => ALLOWED_SWL_TRIGGER_TYPES,
            Self::GuardrailCheck => ALLOWED_GUARDRAIL_CHECK_TYPES,
            Self::SummaryOp => ALLOWED_SUMMARY_OPS,
            Self::ExportFormat => ALLOWED_EXPORT_FORMATS,
            Self::LayoutTemplate => ALLOWED_LAYOUT_TEMPLATES,
        }
    }

    #[inline]
    fn is_exact(self, candidate: &[u8]) -> bool {
        self.variants().iter().any(|v| v.as_bytes() == candidate)
    }

    #[inline]
    fn has_prefix(self, prefix: &[u8], next_byte: u8) -> bool {
        self.variants().iter().any(|v| {
            let vb = v.as_bytes();
            vb.len() > prefix.len()
                && &vb[..prefix.len()] == prefix
                && vb[prefix.len()] == next_byte
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StringConstraint {
    Free,
    Enum(EnumKind),
    HexColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SemanticContext {
    RootBundle,
    SwlWorkflow,
    TriggersArray,
    TriggerObj,
    ActionsArray,
    ActionObj,
    GuardrailsArray,
    GuardrailObj,
    GuardrailCheckObj,
    UiNodeObj,
    UiChildrenArray,
    UiTabsArray,
    UiTabItemObj,
    Generic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyTag {
    None,
    SwlWorkflow,
    UiTree,
    Triggers,
    Actions,
    Guardrails,
    Check,
    Children,
    ItemTemplate,
    Tabs,
    Content,
    Type,
    AccentHex,
    Operation,
    Format,
    LayoutTemplate,
}

impl KeyTag {
    fn from_bytes(bytes: &[u8]) -> Self {
        match bytes {
            b"swl_workflow" => Self::SwlWorkflow,
            b"ui_tree" => Self::UiTree,
            b"triggers" => Self::Triggers,
            b"actions" => Self::Actions,
            b"guardrails" => Self::Guardrails,
            b"check" => Self::Check,
            b"children" => Self::Children,
            b"item_template" => Self::ItemTemplate,
            b"tabs" => Self::Tabs,
            b"content" => Self::Content,
            b"type" => Self::Type,
            b"accent_hex" => Self::AccentHex,
            b"operation" => Self::Operation,
            b"format" => Self::Format,
            b"layout_template" => Self::LayoutTemplate,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjExpect {
    KeyOrClose,
    KeyOnly,
    Colon,
    Value,
    CommaOrClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArrExpect {
    ValueOrClose,
    ValueOnly,
    CommaOrClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerFrame {
    Object {
        ctx: SemanticContext,
        expect: ObjExpect,
        key: KeyTag,
    },
    Array {
        ctx: SemanticContext,
        expect: ArrExpect,
    },
}

impl ContainerFrame {
    const fn empty() -> Self {
        Self::Object {
            ctx: SemanticContext::Generic,
            expect: ObjExpect::KeyOrClose,
            key: KeyTag::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NumState {
    AfterMinus,
    AfterZero,
    InInt,
    AfterDot,
    InFrac,
    AfterExp,
    AfterExpSign,
    InExp,
}

/// Exact 10 top-level keys of [`crate::micro_app::MicroAppBundle`].
const ROOT_BUNDLE_KEYS: &[&str; 10] = &[
    "id",
    "title",
    "version",
    "description",
    "accent_hex",
    "swl_workflow",
    "ui_tree",
    "created_by_model",
    "kv_precision",
    "layout_template",
];

/// Exact 4 keys of [`crate::micro_app::SwlMobileWorkflow`].
const SWL_WORKFLOW_KEYS: &[&str; 4] = &["name", "triggers", "actions", "guardrails"];

const ROOT_KEY_SWL_WORKFLOW_BIT: u16 = 1 << 5;
const ROOT_KEY_UI_TREE_BIT: u16 = 1 << 6;
const ROOT_KEYS_REQUIRED_MASK: u16 = ROOT_KEY_SWL_WORKFLOW_BIT | ROOT_KEY_UI_TREE_BIT;
const ROOT_KEYS_ALL_MASK: u16 = (1 << 10) - 1;
const SWL_KEYS_ALL_MASK: u8 = (1 << 4) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyConstraint {
    Free,
    RootBundle,
    SwlWorkflow,
}

fn key_bit_for(constraint: KeyConstraint, candidate: &[u8]) -> Option<u16> {
    let list: &[&str] = match constraint {
        KeyConstraint::Free => return None,
        KeyConstraint::RootBundle => ROOT_BUNDLE_KEYS,
        KeyConstraint::SwlWorkflow => SWL_WORKFLOW_KEYS,
    };
    list.iter()
        .position(|k| k.as_bytes() == candidate)
        .map(|idx| 1u16 << idx)
}

fn key_constraint_has_exact(constraint: KeyConstraint, used_mask: u16, candidate: &[u8]) -> bool {
    key_bit_for(constraint, candidate).is_some_and(|bit| (used_mask & bit) == 0)
}

fn key_constraint_has_prefix(
    constraint: KeyConstraint,
    used_mask: u16,
    prefix: &[u8],
    next_byte: u8,
) -> bool {
    let list: &[&str] = match constraint {
        KeyConstraint::Free => return true,
        KeyConstraint::RootBundle => ROOT_BUNDLE_KEYS,
        KeyConstraint::SwlWorkflow => SWL_WORKFLOW_KEYS,
    };
    list.iter().enumerate().any(|(idx, k)| {
        if (used_mask & (1u16 << idx)) != 0 {
            return false;
        }
        let kb = k.as_bytes();
        kb.len() > prefix.len() && &kb[..prefix.len()] == prefix && kb[prefix.len()] == next_byte
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScalarState {
    None,
    InKey {
        constraint: KeyConstraint,
        buf: [u8; 20],
        len: u8,
        overflow: bool,
        escaped: bool,
        unicode_rem: u8,
    },
    InString {
        constraint: StringConstraint,
        buf: [u8; 28],
        len: u8,
        escaped: bool,
        unicode_rem: u8,
    },
    InNumber {
        state: NumState,
    },
    InLiteral {
        target: &'static [u8],
        pos: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    BeforeRoot,
    InContainer,
    RootClosed,
}

#[derive(Debug, Clone, Copy)]
struct JsonSchemaState {
    phase: Phase,
    stack: [ContainerFrame; MAX_JSON_DEPTH],
    depth: u8,
    root_keys_seen: u16,
    swl_keys_seen: u8,
    scalar: ScalarState,
    utf8_pending: u8,
    last_was_space: bool,
    recent_lower: [u8; RECENT_TAIL_CAP],
    recent_len: u8,
}

impl JsonSchemaState {
    const fn new() -> Self {
        Self {
            phase: Phase::BeforeRoot,
            stack: [ContainerFrame::empty(); MAX_JSON_DEPTH],
            depth: 0,
            root_keys_seen: 0,
            swl_keys_seen: 0,
            scalar: ScalarState::None,
            utf8_pending: 0,
            last_was_space: false,
            recent_lower: [0u8; RECENT_TAIL_CAP],
            recent_len: 0,
        }
    }

    #[inline]
    fn is_enum_or_hex_active(&self) -> bool {
        if matches!(
            self.scalar,
            ScalarState::InString {
                constraint: StringConstraint::Enum(_) | StringConstraint::HexColor,
                ..
            }
        ) {
            return true;
        }
        if self.phase == Phase::InContainer && self.scalar == ScalarState::None && self.depth > 0 {
            if let ContainerFrame::Object {
                ctx,
                expect: ObjExpect::Value,
                key,
            } = self.stack[self.depth as usize - 1]
            {
                return matches!(
                    (ctx, key),
                    (
                        SemanticContext::UiNodeObj
                            | SemanticContext::ActionObj
                            | SemanticContext::TriggerObj
                            | SemanticContext::GuardrailCheckObj,
                        KeyTag::Type
                    ) | (
                        SemanticContext::RootBundle | SemanticContext::UiNodeObj,
                        KeyTag::AccentHex
                    ) | (
                        SemanticContext::ActionObj,
                        KeyTag::Operation | KeyTag::Format
                    ) | (SemanticContext::RootBundle, KeyTag::LayoutTemplate)
                );
            }
        }
        false
    }

    #[inline]
    fn is_plain_key_ready(&self) -> bool {
        matches!(
            self.scalar,
            ScalarState::InKey {
                constraint: KeyConstraint::Free,
                escaped: false,
                unicode_rem: 0,
                ..
            }
        ) && self.utf8_pending == 0
    }

    #[inline]
    fn is_plain_free_string_ready(&self) -> bool {
        matches!(
            self.scalar,
            ScalarState::InString {
                constraint: StringConstraint::Free,
                escaped: false,
                unicode_rem: 0,
                ..
            }
        ) && self.utf8_pending == 0
    }

    #[inline]
    fn recent_slice(&self) -> &[u8] {
        &self.recent_lower[..self.recent_len as usize]
    }

    fn push_recent_lower(&mut self, b: u8) -> bool {
        let lb = b.to_ascii_lowercase();
        if (self.recent_len as usize) < RECENT_TAIL_CAP {
            self.recent_lower[self.recent_len as usize] = lb;
            self.recent_len += 1;
        } else {
            self.recent_lower.copy_within(1..RECENT_TAIL_CAP, 0);
            self.recent_lower[RECENT_TAIL_CAP - 1] = lb;
        }
        let tail = &self.recent_lower[..self.recent_len as usize];
        !FORBIDDEN_SUBSTRINGS
            .iter()
            .any(|pat| tail.len() >= pat.len() && &tail[tail.len() - pat.len()..] == *pat)
    }

    fn feed_bytes(&mut self, bytes: &[u8]) -> bool {
        for &b in bytes {
            if !self.feed_byte(b) {
                return false;
            }
        }
        true
    }

    fn feed_byte(&mut self, b: u8) -> bool {
        match self.phase {
            Phase::BeforeRoot => {
                if b == b'{' {
                    self.stack[0] = ContainerFrame::Object {
                        ctx: SemanticContext::RootBundle,
                        expect: ObjExpect::KeyOrClose,
                        key: KeyTag::None,
                    };
                    self.depth = 1;
                    self.phase = Phase::InContainer;
                    true
                } else {
                    false
                }
            }
            Phase::RootClosed => false,
            Phase::InContainer => self.feed_in_container(b),
        }
    }

    fn feed_in_container(&mut self, b: u8) -> bool {
        match self.scalar {
            ScalarState::InKey {
                constraint,
                mut buf,
                mut len,
                mut overflow,
                mut escaped,
                mut unicode_rem,
            } => {
                if constraint != KeyConstraint::Free {
                    let used_mask = match constraint {
                        KeyConstraint::RootBundle => self.root_keys_seen,
                        KeyConstraint::SwlWorkflow => u16::from(self.swl_keys_seen),
                        KeyConstraint::Free => 0,
                    };
                    if b == b'"' {
                        let key_slice = &buf[..len as usize];
                        if !key_constraint_has_exact(constraint, used_mask, key_slice) {
                            return false;
                        }
                        if let Some(bit) = key_bit_for(constraint, key_slice) {
                            match constraint {
                                KeyConstraint::RootBundle => self.root_keys_seen |= bit,
                                KeyConstraint::SwlWorkflow => self.swl_keys_seen |= bit as u8,
                                KeyConstraint::Free => {}
                            }
                        }
                        let key_tag = KeyTag::from_bytes(key_slice);
                        if self.depth == 0 {
                            return false;
                        }
                        if let ContainerFrame::Object { expect, key, .. } =
                            &mut self.stack[self.depth as usize - 1]
                        {
                            *key = key_tag;
                            *expect = ObjExpect::Colon;
                        } else {
                            return false;
                        }
                        self.scalar = ScalarState::None;
                        return true;
                    }
                    if (len as usize) >= buf.len()
                        || !key_constraint_has_prefix(
                            constraint,
                            used_mask,
                            &buf[..len as usize],
                            b,
                        )
                    {
                        return false;
                    }
                    buf[len as usize] = b;
                    len += 1;
                    self.scalar = ScalarState::InKey {
                        constraint,
                        buf,
                        len,
                        overflow: false,
                        escaped: false,
                        unicode_rem: 0,
                    };
                    return true;
                }
                if unicode_rem > 0 {
                    if !b.is_ascii_hexdigit() {
                        return false;
                    }
                    unicode_rem -= 1;
                    self.scalar = ScalarState::InKey {
                        constraint,
                        buf,
                        len,
                        overflow,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if escaped {
                    if !matches!(
                        b,
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' | b'u'
                    ) {
                        return false;
                    }
                    escaped = false;
                    overflow = true;
                    if b == b'u' {
                        unicode_rem = 4;
                    }
                    self.scalar = ScalarState::InKey {
                        constraint,
                        buf,
                        len,
                        overflow,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if self.utf8_pending > 0 {
                    if (b & 0xC0) != 0x80 {
                        return false;
                    }
                    self.utf8_pending -= 1;
                    overflow = true;
                    self.scalar = ScalarState::InKey {
                        constraint,
                        buf,
                        len,
                        overflow,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if b == b'"' {
                    let key_tag = if overflow {
                        KeyTag::None
                    } else {
                        KeyTag::from_bytes(&buf[..len as usize])
                    };
                    if self.depth == 0 {
                        return false;
                    }
                    if let ContainerFrame::Object { expect, key, .. } =
                        &mut self.stack[self.depth as usize - 1]
                    {
                        *key = key_tag;
                        *expect = ObjExpect::Colon;
                    } else {
                        return false;
                    }
                    self.scalar = ScalarState::None;
                    return true;
                }
                if b == b'\\' {
                    escaped = true;
                    self.scalar = ScalarState::InKey {
                        constraint,
                        buf,
                        len,
                        overflow,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if b < 0x20 || b == 0x7F || b == b'`' {
                    return false;
                }
                if b < 0x80 {
                    if !overflow && (len as usize) < buf.len() {
                        buf[len as usize] = b;
                        len += 1;
                    } else {
                        overflow = true;
                    }
                } else if let Some(cont) = utf8_lead_continuations(b) {
                    self.utf8_pending = cont;
                    overflow = true;
                } else {
                    return false;
                }
                self.scalar = ScalarState::InKey {
                    constraint,
                    buf,
                    len,
                    overflow,
                    escaped,
                    unicode_rem,
                };
                true
            }
            ScalarState::InString {
                constraint: StringConstraint::Enum(kind),
                mut buf,
                mut len,
                ..
            } => {
                if b == b'"' {
                    if !kind.is_exact(&buf[..len as usize]) {
                        return false;
                    }
                    self.scalar = ScalarState::None;
                    self.after_value();
                    return true;
                }
                if (len as usize) >= buf.len() || !kind.has_prefix(&buf[..len as usize], b) {
                    return false;
                }
                buf[len as usize] = b;
                len += 1;
                self.scalar = ScalarState::InString {
                    constraint: StringConstraint::Enum(kind),
                    buf,
                    len,
                    escaped: false,
                    unicode_rem: 0,
                };
                true
            }
            ScalarState::InString {
                constraint: StringConstraint::HexColor,
                mut buf,
                mut len,
                ..
            } => {
                if len == 0 {
                    if b != b'#' {
                        return false;
                    }
                    buf[0] = b'#';
                    len = 1;
                } else if len <= 6 {
                    if !b.is_ascii_hexdigit() {
                        return false;
                    }
                    buf[len as usize] = b;
                    len += 1;
                } else if len == 7 {
                    if b != b'"' {
                        return false;
                    }
                    self.scalar = ScalarState::None;
                    self.after_value();
                    return true;
                } else {
                    return false;
                }
                self.scalar = ScalarState::InString {
                    constraint: StringConstraint::HexColor,
                    buf,
                    len,
                    escaped: false,
                    unicode_rem: 0,
                };
                true
            }
            ScalarState::InString {
                constraint: StringConstraint::Free,
                buf,
                len,
                mut escaped,
                mut unicode_rem,
            } => {
                if unicode_rem > 0 {
                    if !b.is_ascii_hexdigit() {
                        return false;
                    }
                    unicode_rem -= 1;
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::Free,
                        buf,
                        len,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if escaped {
                    if !matches!(
                        b,
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' | b'u'
                    ) {
                        return false;
                    }
                    escaped = false;
                    if b == b'u' {
                        unicode_rem = 4;
                    }
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::Free,
                        buf,
                        len,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if self.utf8_pending > 0 {
                    if (b & 0xC0) != 0x80 {
                        return false;
                    }
                    self.utf8_pending -= 1;
                    return true;
                }
                if b == b'"' {
                    self.recent_len = 0;
                    self.scalar = ScalarState::None;
                    self.after_value();
                    return true;
                }
                if b == b'\\' {
                    escaped = true;
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::Free,
                        buf,
                        len,
                        escaped,
                        unicode_rem,
                    };
                    return true;
                }
                if b < 0x20 || b == 0x7F || b == b'`' {
                    return false;
                }
                if b >= 0x80 {
                    let Some(cont) = utf8_lead_continuations(b) else {
                        return false;
                    };
                    self.utf8_pending = cont;
                    self.recent_len = 0;
                    return true;
                }
                self.push_recent_lower(b)
            }
            ScalarState::InLiteral { target, mut pos } => {
                if (pos as usize) >= target.len() || b != target[pos as usize] {
                    return false;
                }
                pos += 1;
                if (pos as usize) == target.len() {
                    self.scalar = ScalarState::None;
                    self.after_value();
                } else {
                    self.scalar = ScalarState::InLiteral { target, pos };
                }
                true
            }
            ScalarState::InNumber { state } => match state {
                NumState::AfterMinus => {
                    if b == b'0' {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterZero,
                        };
                        true
                    } else if matches!(b, b'1'..=b'9') {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::InInt,
                        };
                        true
                    } else {
                        false
                    }
                }
                NumState::AfterZero => {
                    if b == b'.' {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterDot,
                        };
                        true
                    } else if matches!(b, b'e' | b'E') {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterExp,
                        };
                        true
                    } else {
                        self.scalar = ScalarState::None;
                        self.after_value();
                        self.feed_structural_byte(b)
                    }
                }
                NumState::InInt => {
                    if b.is_ascii_digit() {
                        true
                    } else if b == b'.' {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterDot,
                        };
                        true
                    } else if matches!(b, b'e' | b'E') {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterExp,
                        };
                        true
                    } else {
                        self.scalar = ScalarState::None;
                        self.after_value();
                        self.feed_structural_byte(b)
                    }
                }
                NumState::AfterDot => {
                    if b.is_ascii_digit() {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::InFrac,
                        };
                        true
                    } else {
                        false
                    }
                }
                NumState::InFrac => {
                    if b.is_ascii_digit() {
                        true
                    } else if matches!(b, b'e' | b'E') {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterExp,
                        };
                        true
                    } else {
                        self.scalar = ScalarState::None;
                        self.after_value();
                        self.feed_structural_byte(b)
                    }
                }
                NumState::AfterExp => {
                    if matches!(b, b'+' | b'-') {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::AfterExpSign,
                        };
                        true
                    } else if b.is_ascii_digit() {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::InExp,
                        };
                        true
                    } else {
                        false
                    }
                }
                NumState::AfterExpSign => {
                    if b.is_ascii_digit() {
                        self.scalar = ScalarState::InNumber {
                            state: NumState::InExp,
                        };
                        true
                    } else {
                        false
                    }
                }
                NumState::InExp => {
                    if b.is_ascii_digit() {
                        true
                    } else {
                        self.scalar = ScalarState::None;
                        self.after_value();
                        self.feed_structural_byte(b)
                    }
                }
            },
            ScalarState::None => self.feed_structural_byte(b),
        }
    }

    fn feed_structural_byte(&mut self, b: u8) -> bool {
        // Enforce compact single-line JSON outside strings (optional single space
        // after punctuation so `: ` / `, ` BPE merges stay fluent, zero multi-space
        // or newline indentation bloat).
        if b == b' ' {
            if self.last_was_space {
                return false;
            }
            self.last_was_space = true;
            return true;
        }
        self.last_was_space = false;
        if self.depth == 0 {
            return false;
        }
        let top = self.stack[self.depth as usize - 1];
        match top {
            ContainerFrame::Object { ctx, expect, key } => {
                let key_constraint = match ctx {
                    SemanticContext::RootBundle => KeyConstraint::RootBundle,
                    SemanticContext::SwlWorkflow => KeyConstraint::SwlWorkflow,
                    _ => KeyConstraint::Free,
                };
                match expect {
                    ObjExpect::KeyOrClose => match b {
                        b'"' => {
                            let has_more_keys = match key_constraint {
                                KeyConstraint::RootBundle => {
                                    self.root_keys_seen != ROOT_KEYS_ALL_MASK
                                }
                                KeyConstraint::SwlWorkflow => {
                                    self.swl_keys_seen != SWL_KEYS_ALL_MASK
                                }
                                KeyConstraint::Free => true,
                            };
                            if !has_more_keys {
                                return false;
                            }
                            self.scalar = ScalarState::InKey {
                                constraint: key_constraint,
                                buf: [0u8; 20],
                                len: 0,
                                overflow: false,
                                escaped: false,
                                unicode_rem: 0,
                            };
                            true
                        }
                        b'}' => self.pop_container(),
                        _ => false,
                    },
                    ObjExpect::KeyOnly => {
                        if b == b'"' {
                            self.scalar = ScalarState::InKey {
                                constraint: key_constraint,
                                buf: [0u8; 20],
                                len: 0,
                                overflow: false,
                                escaped: false,
                                unicode_rem: 0,
                            };
                            true
                        } else {
                            false
                        }
                    }
                    ObjExpect::Colon => {
                        if b == b':' {
                            self.stack[self.depth as usize - 1] = ContainerFrame::Object {
                                ctx,
                                expect: ObjExpect::Value,
                                key,
                            };
                            true
                        } else {
                            false
                        }
                    }
                    ObjExpect::Value => self.start_object_value(ctx, key, b),
                    ObjExpect::CommaOrClose => match b {
                        b',' => {
                            let has_more_keys = match key_constraint {
                                KeyConstraint::RootBundle => {
                                    self.root_keys_seen != ROOT_KEYS_ALL_MASK
                                }
                                KeyConstraint::SwlWorkflow => {
                                    self.swl_keys_seen != SWL_KEYS_ALL_MASK
                                }
                                KeyConstraint::Free => true,
                            };
                            if !has_more_keys {
                                return false;
                            }
                            self.stack[self.depth as usize - 1] = ContainerFrame::Object {
                                ctx,
                                expect: ObjExpect::KeyOnly,
                                key: KeyTag::None,
                            };
                            true
                        }
                        b'}' => self.pop_container(),
                        _ => false,
                    },
                }
            }
            ContainerFrame::Array { ctx, expect } => match expect {
                ArrExpect::ValueOrClose => {
                    if b == b']' {
                        self.pop_container()
                    } else {
                        self.start_array_value(ctx, b)
                    }
                }
                ArrExpect::ValueOnly => self.start_array_value(ctx, b),
                ArrExpect::CommaOrClose => match b {
                    b',' => {
                        self.stack[self.depth as usize - 1] = ContainerFrame::Array {
                            ctx,
                            expect: ArrExpect::ValueOnly,
                        };
                        true
                    }
                    b']' => self.pop_container(),
                    _ => false,
                },
            },
        }
    }

    fn start_object_value(&mut self, ctx: SemanticContext, key: KeyTag, b: u8) -> bool {
        // 1. Strict schema-constrained `"type"` enum fields.
        if key == KeyTag::Type {
            let enum_kind = match ctx {
                SemanticContext::UiNodeObj => Some(EnumKind::UiNode),
                SemanticContext::ActionObj => Some(EnumKind::SwlAction),
                SemanticContext::TriggerObj => Some(EnumKind::SwlTrigger),
                SemanticContext::GuardrailCheckObj => Some(EnumKind::GuardrailCheck),
                _ => None,
            };
            if let Some(kind) = enum_kind {
                if b == b'"' {
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::Enum(kind),
                        buf: [0u8; 28],
                        len: 0,
                        escaped: false,
                        unicode_rem: 0,
                    };
                    return true;
                }
                return false;
            }
        }

        // 2. Strict `#RRGGBB` hex color constraint (or `null`) on `accent_hex`.
        if key == KeyTag::AccentHex
            && matches!(
                ctx,
                SemanticContext::RootBundle | SemanticContext::UiNodeObj
            )
        {
            return match b {
                b'"' => {
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::HexColor,
                        buf: [0u8; 28],
                        len: 0,
                        escaped: false,
                        unicode_rem: 0,
                    };
                    true
                }
                b'n' => {
                    self.scalar = ScalarState::InLiteral {
                        target: b"null",
                        pos: 1,
                    };
                    true
                }
                _ => false,
            };
        }

        // 3. Constrained `ComputeSummary.operation` (string enum OR `{percent_of_goal: ...}`).
        if ctx == SemanticContext::ActionObj && key == KeyTag::Operation {
            return match b {
                b'"' => {
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::Enum(EnumKind::SummaryOp),
                        buf: [0u8; 28],
                        len: 0,
                        escaped: false,
                        unicode_rem: 0,
                    };
                    true
                }
                b'{' => self.push_container(ContainerFrame::Object {
                    ctx: SemanticContext::Generic,
                    expect: ObjExpect::KeyOrClose,
                    key: KeyTag::None,
                }),
                _ => false,
            };
        }

        // 4. Constrained `ExportLocalFile.format`.
        if ctx == SemanticContext::ActionObj && key == KeyTag::Format {
            if b == b'"' {
                self.scalar = ScalarState::InString {
                    constraint: StringConstraint::Enum(EnumKind::ExportFormat),
                    buf: [0u8; 28],
                    len: 0,
                    escaped: false,
                    unicode_rem: 0,
                };
                return true;
            }
            return false;
        }

        // 4b. Constrained `MicroAppBundle.layout_template` (enum string or null).
        if ctx == SemanticContext::RootBundle && key == KeyTag::LayoutTemplate {
            return match b {
                b'"' => {
                    self.scalar = ScalarState::InString {
                        constraint: StringConstraint::Enum(EnumKind::LayoutTemplate),
                        buf: [0u8; 28],
                        len: 0,
                        escaped: false,
                        unicode_rem: 0,
                    };
                    true
                }
                b'n' => {
                    self.scalar = ScalarState::InLiteral {
                        target: b"null",
                        pos: 1,
                    };
                    true
                }
                _ => false,
            };
        }

        // 5. General JSON value with semantic child-container context mapping.
        match b {
            b'{' => {
                let child_ctx = match (ctx, key) {
                    (SemanticContext::RootBundle, KeyTag::SwlWorkflow) => {
                        SemanticContext::SwlWorkflow
                    }
                    (SemanticContext::RootBundle, KeyTag::UiTree) => SemanticContext::UiNodeObj,
                    (SemanticContext::GuardrailObj, KeyTag::Check) => {
                        SemanticContext::GuardrailCheckObj
                    }
                    (SemanticContext::UiNodeObj, KeyTag::ItemTemplate) => {
                        SemanticContext::UiNodeObj
                    }
                    (SemanticContext::UiTabItemObj, KeyTag::Content) => SemanticContext::UiNodeObj,
                    _ => SemanticContext::Generic,
                };
                self.push_container(ContainerFrame::Object {
                    ctx: child_ctx,
                    expect: ObjExpect::KeyOrClose,
                    key: KeyTag::None,
                })
            }
            b'[' => {
                let child_ctx = match (ctx, key) {
                    (SemanticContext::SwlWorkflow, KeyTag::Triggers) => {
                        SemanticContext::TriggersArray
                    }
                    (SemanticContext::SwlWorkflow, KeyTag::Actions) => {
                        SemanticContext::ActionsArray
                    }
                    (SemanticContext::SwlWorkflow, KeyTag::Guardrails) => {
                        SemanticContext::GuardrailsArray
                    }
                    (SemanticContext::UiNodeObj, KeyTag::Children) => {
                        SemanticContext::UiChildrenArray
                    }
                    (SemanticContext::UiNodeObj, KeyTag::Tabs) => SemanticContext::UiTabsArray,
                    _ => SemanticContext::Generic,
                };
                self.push_container(ContainerFrame::Array {
                    ctx: child_ctx,
                    expect: ArrExpect::ValueOrClose,
                })
            }
            _ => self.start_general_scalar(b),
        }
    }

    fn start_array_value(&mut self, arr_ctx: SemanticContext, b: u8) -> bool {
        let obj_element_ctx = match arr_ctx {
            SemanticContext::TriggersArray => Some(SemanticContext::TriggerObj),
            SemanticContext::ActionsArray => Some(SemanticContext::ActionObj),
            SemanticContext::GuardrailsArray => Some(SemanticContext::GuardrailObj),
            SemanticContext::UiChildrenArray => Some(SemanticContext::UiNodeObj),
            SemanticContext::UiTabsArray => Some(SemanticContext::UiTabItemObj),
            _ => None,
        };
        if let Some(elem_ctx) = obj_element_ctx {
            if b == b'{' {
                return self.push_container(ContainerFrame::Object {
                    ctx: elem_ctx,
                    expect: ObjExpect::KeyOrClose,
                    key: KeyTag::None,
                });
            }
            return false;
        }
        match b {
            b'{' => self.push_container(ContainerFrame::Object {
                ctx: SemanticContext::Generic,
                expect: ObjExpect::KeyOrClose,
                key: KeyTag::None,
            }),
            b'[' => self.push_container(ContainerFrame::Array {
                ctx: SemanticContext::Generic,
                expect: ArrExpect::ValueOrClose,
            }),
            _ => self.start_general_scalar(b),
        }
    }

    fn start_general_scalar(&mut self, b: u8) -> bool {
        match b {
            b'"' => {
                self.recent_len = 0;
                self.scalar = ScalarState::InString {
                    constraint: StringConstraint::Free,
                    buf: [0u8; 28],
                    len: 0,
                    escaped: false,
                    unicode_rem: 0,
                };
                true
            }
            b'-' => {
                self.scalar = ScalarState::InNumber {
                    state: NumState::AfterMinus,
                };
                true
            }
            b'0' => {
                self.scalar = ScalarState::InNumber {
                    state: NumState::AfterZero,
                };
                true
            }
            b'1'..=b'9' => {
                self.scalar = ScalarState::InNumber {
                    state: NumState::InInt,
                };
                true
            }
            b't' => {
                self.scalar = ScalarState::InLiteral {
                    target: b"true",
                    pos: 1,
                };
                true
            }
            b'f' => {
                self.scalar = ScalarState::InLiteral {
                    target: b"false",
                    pos: 1,
                };
                true
            }
            b'n' => {
                self.scalar = ScalarState::InLiteral {
                    target: b"null",
                    pos: 1,
                };
                true
            }
            _ => false,
        }
    }

    fn push_container(&mut self, frame: ContainerFrame) -> bool {
        if (self.depth as usize) >= MAX_JSON_DEPTH {
            return false;
        }
        self.stack[self.depth as usize] = frame;
        self.depth += 1;
        true
    }

    fn pop_container(&mut self) -> bool {
        if self.depth == 0 {
            return false;
        }
        // Prevent premature closing of the root `MicroAppBundle` object (e.g., an
        // accidental extra `}` after `swl_workflow`) until both `swl_workflow` and
        // `ui_tree` have been emitted.
        if self.depth == 1
            && (self.root_keys_seen & ROOT_KEYS_REQUIRED_MASK) != ROOT_KEYS_REQUIRED_MASK
        {
            return false;
        }
        self.depth -= 1;
        if self.depth == 0 {
            self.phase = Phase::RootClosed;
        } else {
            self.after_value();
        }
        true
    }

    fn after_value(&mut self) {
        if self.depth == 0 {
            return;
        }
        let idx = self.depth as usize - 1;
        match &mut self.stack[idx] {
            ContainerFrame::Object { expect, key, .. } => {
                *expect = ObjExpect::CommaOrClose;
                *key = KeyTag::None;
            }
            ContainerFrame::Array { expect, .. } => {
                *expect = ArrExpect::CommaOrClose;
            }
        }
    }
}

#[inline]
const fn utf8_lead_continuations(b: u8) -> Option<u8> {
    match b {
        0xC2..=0xDF => Some(1),
        0xE0..=0xEF => Some(2),
        0xF0..=0xF4 => Some(3),
        _ => None,
    }
}

/// Real-time per-token logit constraint mask enforcing `MicroAppBundle` JSON
/// syntax, closed enum variants (`UiNode`, `SwlAction`, `SwlTrigger`,
/// `GuardrailCheck`, `SummaryOp`, `ExportFormat`), `#RRGGBB` hex colors,
/// root-object EOG termination, and security-pattern blocking.
pub struct MicroAppGrammarMask {
    vocab: Arc<MicroAppGrammarVocab>,
    state: JsonSchemaState,
    allowed_bits: Vec<u64>,
    desynced: bool,
    stats: GrammarMaskStats,
}

impl MicroAppGrammarMask {
    /// Create a fresh grammar mask backed by a cached [`MicroAppGrammarVocab`].
    pub fn new(vocab: Arc<MicroAppGrammarVocab>) -> Self {
        let words = vocab.vocab_size().div_ceil(64);
        Self {
            vocab,
            state: JsonSchemaState::new(),
            allowed_bits: vec![0u64; words],
            desynced: false,
            stats: GrammarMaskStats::default(),
        }
    }

    /// Build a standalone grammar mask directly from `tokenizer`.
    pub fn from_tokenizer(tokenizer: &GgufTokenizer) -> Self {
        Self::new(Arc::new(MicroAppGrammarVocab::from_tokenizer(tokenizer)))
    }

    /// Reset parser state and telemetry counters for a fresh generation.
    pub fn reset(&mut self) {
        self.state = JsonSchemaState::new();
        self.desynced = false;
        self.stats = GrammarMaskStats::default();
    }

    /// Returns `true` once the top-level JSON object `{...}` has cleanly closed.
    #[inline]
    pub fn is_root_closed(&self) -> bool {
        self.state.phase == Phase::RootClosed
    }

    /// Returns `true` if a fail-open step emitted bytes outside the grammar so
    /// subsequent steps stay safely unmasked.
    #[inline]
    pub fn is_desynced(&self) -> bool {
        self.desynced
    }

    /// Snapshot of measured grammar constraint statistics.
    #[inline]
    pub fn stats(&self) -> GrammarMaskStats {
        self.stats
    }

    /// Advance the JSON/schema parser state by a sampled token ID.
    pub fn advance_token(&mut self, token_id: u32) -> bool {
        if self.desynced {
            return false;
        }
        let idx = token_id as usize;
        if idx >= self.vocab.meta.len() {
            self.desynced = true;
            return false;
        }
        let m = self.vocab.meta[idx];
        if (m.flags & FLAG_EOG) != 0 {
            return true;
        }
        let bytes = self.vocab.token_bytes(token_id);
        let mut next = self.state;
        if next.feed_bytes(bytes) {
            self.state = next;
            true
        } else {
            self.desynced = true;
            false
        }
    }

    /// Advance the JSON/schema parser state directly by raw UTF-8 bytes.
    pub fn advance_bytes(&mut self, bytes: &[u8]) -> bool {
        if self.desynced {
            return false;
        }
        let mut next = self.state;
        if next.feed_bytes(bytes) {
            self.state = next;
            true
        } else {
            self.desynced = true;
            false
        }
    }

    /// Hook invoked directly from `NativeLfm3Engine::generate_streaming_with_prefix_reuse_and_logit_mask`:
    /// advances state with `last_sampled` (if `Some`), then masks `logits` in place.
    pub fn apply_logits(&mut self, logits: &mut [f32], last_sampled: Option<u32>) {
        if let Some(prev_tok) = last_sampled {
            let _ = self.advance_token(prev_tok);
        }
        self.mask_logits_for_current_state(logits);
    }

    /// Mask `logits` in place for the current parser state, setting forbidden
    /// token logits to `f32::NEG_INFINITY` with an automatic fail-open guard.
    pub fn mask_logits_for_current_state(&mut self, logits: &mut [f32]) {
        self.stats.total_steps += 1;
        if self.desynced || logits.is_empty() {
            return;
        }

        let vocab_len = logits.len().min(self.vocab.vocab_size());
        if vocab_len == 0 {
            return;
        }

        // Track unconstrained top-1 token for honest override telemetry.
        let mut top1_idx = 0usize;
        let mut top1_val = f32::NEG_INFINITY;
        for (i, &v) in logits[..vocab_len].iter().enumerate() {
            if v > top1_val {
                top1_val = v;
                top1_idx = i;
            }
        }
        if !top1_val.is_finite() {
            self.stats.fail_open_steps += 1;
            return;
        }

        // Fast path: root `{...}` closed -> force EOG immediately!
        if self.state.phase == Phase::RootClosed {
            let mut any_eog_finite = false;
            for &eog in &self.vocab.eog_ids {
                let idx = eog as usize;
                if idx < vocab_len && logits[idx].is_finite() {
                    any_eog_finite = true;
                    break;
                }
            }
            if !any_eog_finite {
                self.stats.fail_open_steps += 1;
                return;
            }
            let top1_is_eog = self.vocab.eog_ids.contains(&(top1_idx as u32));
            let saved: Vec<(usize, f32)> = self
                .vocab
                .eog_ids
                .iter()
                .filter_map(|&id| {
                    let idx = id as usize;
                    (idx < vocab_len).then_some((idx, logits[idx]))
                })
                .collect();
            logits.fill(f32::NEG_INFINITY);
            for (idx, val) in saved {
                logits[idx] = val;
            }
            self.stats.masked_steps += 1;
            if !top1_is_eog {
                self.stats.top1_overrides += 1;
            }
            return;
        }

        let enum_active = self.state.is_enum_or_hex_active();
        if enum_active {
            self.stats.enum_constrained_steps += 1;
        }

        let words_needed = vocab_len.div_ceil(64);
        if self.allowed_bits.len() < words_needed {
            self.allowed_bits.resize(words_needed, 0);
        }

        if self.state.phase == Phase::InContainer
            && (self.state.is_plain_key_ready() || self.state.is_plain_free_string_ready())
        {
            // Fast path A (O(1) bitset copy + ~3k non-plain tokens): inside an
            // unconstrained JSON string or object key with no pending escape/UTF-8.
            self.allowed_bits[..words_needed]
                .copy_from_slice(&self.vocab.plain_str_safe_bits[..words_needed]);

            // If inside a free string whose rolling tail ends with a proper prefix
            // of a forbidden security pattern, clear only the matching completion tokens.
            if self.state.is_plain_free_string_ready() {
                let tail = self.state.recent_slice();
                if !tail.is_empty() {
                    for &pat in FORBIDDEN_SUBSTRINGS {
                        let max_k = tail.len().min(pat.len().saturating_sub(1));
                        for k in 1..=max_k {
                            if tail[tail.len() - k..] == pat[..k] {
                                let rem = &pat[k..];
                                let b_lo = rem[0];
                                let b_hi = b_lo.to_ascii_uppercase();
                                for &bucket_b in &[b_lo, b_hi] {
                                    for &tid in &self.vocab.tokens_by_first_byte[bucket_b as usize]
                                    {
                                        let idx = tid as usize;
                                        if idx >= vocab_len
                                            || (self.allowed_bits[idx >> 6] & (1u64 << (idx & 63)))
                                                == 0
                                        {
                                            continue;
                                        }
                                        let tb = self.vocab.token_bytes(tid);
                                        if tb.len() >= rem.len()
                                            && tb[..rem.len()].eq_ignore_ascii_case(rem)
                                        {
                                            self.allowed_bits[idx >> 6] &= !(1u64 << (idx & 63));
                                        }
                                    }
                                    if b_lo == b_hi {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Simulate only tokens containing `"`, `\`, or partial UTF-8 bytes.
            for &tid in &self.vocab.non_plain_tokens {
                let idx = tid as usize;
                if idx >= vocab_len {
                    continue;
                }
                let mut sim = self.state;
                if sim.feed_bytes(self.vocab.token_bytes(tid)) {
                    self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        } else if self.state.phase == Phase::InContainer && self.state.scalar == ScalarState::None {
            // Fast path B (~1k prefiltered structural tokens instead of 35k space-prefixed words).
            self.allowed_bits[..words_needed].fill(0);
            let mut first_ok = [false; 256];
            for b in *b" {}[]:,\"-tfn0123456789" {
                let mut probe = self.state;
                first_ok[b as usize] = probe.feed_byte(b);
            }
            for &tid in &self.vocab.structural_tokens {
                let idx = tid as usize;
                if idx >= vocab_len {
                    continue;
                }
                let bytes = self.vocab.token_bytes(tid);
                if !first_ok[bytes[0] as usize] {
                    continue;
                }
                let mut sim = self.state;
                if sim.feed_bytes(bytes) {
                    self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        } else {
            // Fast path C (BeforeRoot, Enum, HexColor, InNumber, InLiteral, escape/UTF-8):
            // only 1..=22 byte buckets out of 256 are active.
            self.allowed_bits[..words_needed].fill(0);
            let mut first_ok = [false; 256];
            for (b, slot) in first_ok.iter_mut().enumerate() {
                let mut probe = self.state;
                *slot = probe.feed_byte(b as u8);
            }
            for (byte_idx, &ok) in first_ok.iter().enumerate() {
                if !ok {
                    continue;
                }
                for &tid in &self.vocab.tokens_by_first_byte[byte_idx] {
                    let idx = tid as usize;
                    if idx >= vocab_len {
                        continue;
                    }
                    let mut sim = self.state;
                    if sim.feed_bytes(self.vocab.token_bytes(tid)) {
                        self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                    }
                }
            }
        }

        // Verify at least one allowed token has a finite logit before mutating `logits`.
        let mut any_finite_allowed = false;
        'check_finite: for (w_idx, &word) in self.allowed_bits[..words_needed].iter().enumerate() {
            let mut rem = word;
            let base = w_idx << 6;
            while rem != 0 {
                let bit = rem.trailing_zeros() as usize;
                let idx = base + bit;
                if idx >= vocab_len {
                    break;
                }
                if logits[idx].is_finite() {
                    any_finite_allowed = true;
                    break 'check_finite;
                }
                rem &= rem - 1;
            }
        }

        // Safety fail-open guard: never leave zero finite logits!
        if !any_finite_allowed {
            self.stats.fail_open_steps += 1;
            return;
        }

        let top1_allowed = (self.allowed_bits[top1_idx >> 6] & (1u64 << (top1_idx & 63))) != 0;
        let mut masked_any = false;
        for (idx, logit) in logits[..vocab_len].iter_mut().enumerate() {
            if (self.allowed_bits[idx >> 6] & (1u64 << (idx & 63))) == 0 && logit.is_finite() {
                *logit = f32::NEG_INFINITY;
                masked_any = true;
            }
        }
        for logit in logits[vocab_len..].iter_mut() {
            if logit.is_finite() {
                *logit = f32::NEG_INFINITY;
                masked_any = true;
            }
        }
        if masked_any {
            self.stats.masked_steps += 1;
        }
        if !top1_allowed {
            self.stats.top1_overrides += 1;
        }
    }
}

// ============================================================================
// Safe Declarative Bundle Normalizer (NEVER weakens security guardrails!)
// ============================================================================

/// Normalize benign declarative defaults on parsed JSON emitted by `LFM3-1.7B`
/// prior to `serde_json::from_value::<MicroAppBundle>` + `validate_micro_app_bundle`.
///
/// Specifically:
/// - Preserves `existing.id` on edit or slug-normalizes benign non-empty `id`
///   values into `[a-z0-9_-]{1,48}` (never altering IDs containing path
///   separators, traversal `..`, or injection tokens).
/// - Defaults `version` (`existing.version + 1` or `1`), `created_by_model`,
///   and `kv_precision` (`RotatedQ4_0`) when omitted.
/// - Ensures mandatory Air-Gap guardrails (`ForbidNetworkEgress` and
///   `RequireLocalStorageOnly`) are present in `swl_workflow.guardrails`.
/// - Deduplicates accidentally repeated node/action/guardrail/tab IDs (`_2`, `_3`),
///   normalizes benign widget defaults (e.g., clamping `Slider.value` into
///   `[min, max]`, mapping `BarChart.series_key` -> `collection`), and synthesizes
///   missing benign local actions ONLY when an interactive widget/trigger
///   references a safe identifier (`[a-zA-Z0-9_-]{1,64}`) absent from `actions`.
/// - **NEVER** strips, rewrites, or softens `<script>`, `javascript:`, shell/exec
///   patterns, external URLs, or path-traversal payloads — security violations
///   remain untouched so [`crate::micro_app::validate_micro_app_bundle`] rejects them.
pub fn normalize_lfm3_bundle_json(
    raw: &Value,
    fallback_model_id: &str,
    existing: Option<&MicroAppBundle>,
) -> Value {
    let mut root = raw.clone();
    let Some(obj) = root.as_object_mut() else {
        return root;
    };

    // Hoist `ui_tree` / metadata cleanly if an unconstrained/fail-open model nested them
    // inside `swl_workflow` instead of at the top-level bundle root.
    if !obj.contains_key("ui_tree") {
        let hoisted_ui = obj
            .get_mut("swl_workflow")
            .and_then(Value::as_object_mut)
            .and_then(|wf| wf.remove("ui_tree"));
        if let Some(ui) = hoisted_ui {
            obj.insert("ui_tree".to_string(), ui);
        }
    }

    // 1. Normalize top-level metadata defaults without touching security payloads.
    let id_has_security =
        existing.is_none() && obj.get("id").is_some_and(value_has_security_or_traversal);
    let resolved_id = if let Some(prev) = existing {
        obj.insert("id".to_string(), Value::String(prev.id.clone()));
        prev.id.clone()
    } else if id_has_security {
        "personal_micro_app".to_string()
    } else {
        let cur_id = obj.get("id").and_then(Value::as_str).unwrap_or("");
        let next_id = if validate_app_id(cur_id).is_ok() {
            cur_id.to_string()
        } else if !cur_id.is_empty() && has_security_or_traversal_chars(cur_id) {
            // Preserve suspicious/traversal id verbatim so validate_micro_app_bundle rejects it!
            cur_id.to_string()
        } else if !cur_id.trim().is_empty() {
            slugify_benign(cur_id).unwrap_or_else(|| "personal_micro_app".to_string())
        } else {
            let title_str = obj.get("title").and_then(Value::as_str).unwrap_or("");
            if !title_str.trim().is_empty() && !has_security_or_traversal_chars(title_str) {
                slugify_benign(title_str).unwrap_or_else(|| "personal_micro_app".to_string())
            } else {
                "personal_micro_app".to_string()
            }
        };
        obj.insert("id".to_string(), Value::String(next_id.clone()));
        next_id
    };

    if existing.is_some()
        || !obj
            .get("version")
            .is_some_and(value_has_security_or_traversal)
    {
        let version = if let Some(prev) = existing {
            prev.version.saturating_add(1)
        } else {
            match obj.get("version").and_then(Value::as_u64) {
                Some(v) if v >= 1 => v,
                _ => 1,
            }
        };
        obj.insert("version".to_string(), Value::from(version));
    }

    if !obj
        .get("description")
        .is_some_and(value_has_security_or_traversal)
        && obj
            .get("description")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
    {
        let fallback_desc = obj
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Private on-device Micro-App")
            .to_string();
        obj.insert("description".to_string(), Value::String(fallback_desc));
    }

    if !obj
        .get("created_by_model")
        .is_some_and(value_has_security_or_traversal)
        && obj
            .get("created_by_model")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
    {
        obj.insert(
            "created_by_model".to_string(),
            Value::String(fallback_model_id.to_string()),
        );
    }

    if !obj
        .get("kv_precision")
        .is_some_and(value_has_security_or_traversal)
        && obj
            .get("kv_precision")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
    {
        obj.insert(
            "kv_precision".to_string(),
            Value::String(MOBILE_KV_PRECISION.to_string()),
        );
    }

    if let Some(Value::String(hex)) = obj.get("accent_hex") {
        if hex.trim().is_empty() {
            obj.remove("accent_hex");
        }
    }

    if let Some(tpl_val) = obj.get("layout_template").cloned() {
        if !value_has_security_or_traversal(&tpl_val) {
            match tpl_val {
                Value::Null => {
                    obj.remove("layout_template");
                }
                Value::String(ref s) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        obj.remove("layout_template");
                    } else if let Some(canon) = canonicalize_layout_template(trimmed) {
                        obj.insert(
                            "layout_template".to_string(),
                            Value::String(canon.to_string()),
                        );
                    } else {
                        obj.remove("layout_template");
                    }
                }
                _ => {
                    obj.remove("layout_template");
                }
            }
        }
    }

    // 2. Ensure `swl_workflow` object and normalize declared actions + Air-Gap guardrails.
    if !obj.get("swl_workflow").is_some_and(Value::is_object)
        && !obj
            .get("swl_workflow")
            .is_some_and(value_has_security_or_traversal)
    {
        obj.insert("swl_workflow".to_string(), json!({}));
    }

    let mut declared_action_ids: HashSet<String> = HashSet::new();
    let mut default_collection = "logs".to_string();
    let mut default_metric = "entry_count".to_string();
    let mut primary_append_action: Option<String> = None;

    if let Some(wf) = obj.get_mut("swl_workflow").and_then(Value::as_object_mut) {
        if !wf.get("name").is_some_and(value_has_security_or_traversal)
            && wf
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
        {
            wf.insert(
                "name".to_string(),
                Value::String(format!("{resolved_id}_workflow")),
            );
        }

        // Normalize actions array (deduplicate IDs, fill benign missing fields).
        if !wf.get("actions").is_some_and(Value::is_array)
            && !wf
                .get("actions")
                .is_some_and(value_has_security_or_traversal)
        {
            wf.insert("actions".to_string(), Value::Array(Vec::new()));
        }
        if let Some(actions) = wf.get_mut("actions").and_then(Value::as_array_mut) {
            for (idx, act) in actions.iter_mut().enumerate() {
                let Some(aobj) = act.as_object_mut() else {
                    continue;
                };
                if aobj.get("id").is_some_and(value_has_security_or_traversal) {
                    if let Some(raw_aid) = aobj.get("id").and_then(Value::as_str) {
                        declared_action_ids.insert(raw_aid.to_string());
                    }
                } else {
                    let raw_aid = aobj
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let final_aid = if raw_aid.trim().is_empty() {
                        unique_id(&format!("action_{}", idx + 1), &mut declared_action_ids)
                    } else {
                        unique_id(&raw_aid, &mut declared_action_ids)
                    };
                    aobj.insert("id".to_string(), Value::String(final_aid.clone()));
                }

                let final_aid = aobj
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let atype = aobj
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                normalize_action_fields(aobj, &atype);

                if atype == "AppendRecord" {
                    if primary_append_action.is_none() && !final_aid.is_empty() {
                        primary_append_action = Some(final_aid.clone());
                    }
                    if let Some(c) = aobj
                        .get("collection")
                        .and_then(Value::as_str)
                        .filter(|s| is_safe_identifier(s))
                    {
                        default_collection = c.to_string();
                    }
                } else if atype == "ComputeSummary" {
                    if let Some(m) = aobj
                        .get("target_metric")
                        .and_then(Value::as_str)
                        .filter(|s| is_safe_identifier(s))
                    {
                        default_metric = m.to_string();
                    }
                }
            }
        }

        // Ensure mandatory Air-Gap guardrails are present and guardrail IDs are unique.
        normalize_guardrails(wf);
    }

    // 3. Walk `ui_tree` to deduplicate node IDs, fix benign widget defaults, and collect
    //    referenced action IDs & button IDs.
    let mut seen_node_ids: HashSet<String> = HashSet::new();
    let mut button_ids: Vec<(String, String)> = Vec::new(); // (button_id, action_id)
    let mut referenced_actions: Vec<ActionRef> = Vec::new();
    let mut form_fields: HashMap<String, Vec<String>> = HashMap::new();
    let fallback_action_name = primary_append_action
        .clone()
        .unwrap_or_else(|| "append_entry".to_string());

    if let Some(ui_tree) = obj.get_mut("ui_tree") {
        let mut ctx = UiNormCtx {
            seen_node_ids: &mut seen_node_ids,
            button_ids: &mut button_ids,
            referenced_actions: &mut referenced_actions,
            form_fields: &mut form_fields,
            default_collection: &default_collection,
            default_metric: &default_metric,
            fallback_action_name: &fallback_action_name,
        };
        normalize_ui_node(ui_tree, None, &mut ctx);
    }

    // 4. Collect trigger action references and reconcile benign ButtonTap button_ids.
    if let Some(wf) = obj.get_mut("swl_workflow").and_then(Value::as_object_mut) {
        if !wf.get("triggers").is_some_and(Value::is_array)
            && !wf
                .get("triggers")
                .is_some_and(value_has_security_or_traversal)
        {
            wf.insert("triggers".to_string(), Value::Array(Vec::new()));
        }
        if let Some(triggers) = wf.get_mut("triggers").and_then(Value::as_array_mut) {
            let mut keep_indices = Vec::with_capacity(triggers.len());
            for (idx, trig) in triggers.iter_mut().enumerate() {
                let mut keep = true;
                if let Some(tobj) = trig.as_object_mut() {
                    let ttype = tobj
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(aid) = tobj
                        .get("action_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                    {
                        if !aid.trim().is_empty() {
                            referenced_actions.push(ActionRef {
                                id: aid,
                                kind: ActionRefKind::Generic,
                                collection: default_collection.clone(),
                                checked_field: None,
                            });
                        }
                    } else if !tobj
                        .get("action_id")
                        .is_some_and(value_has_security_or_traversal)
                        && matches!(
                            ttype.as_str(),
                            "VoicePhrase" | "ButtonTap" | "DailyReminder"
                        )
                    {
                        tobj.insert(
                            "action_id".to_string(),
                            Value::String(fallback_action_name.clone()),
                        );
                        referenced_actions.push(ActionRef {
                            id: fallback_action_name.clone(),
                            kind: ActionRefKind::Generic,
                            collection: default_collection.clone(),
                            checked_field: None,
                        });
                    }

                    if ttype == "ButtonTap" {
                        let bid_sec = tobj
                            .get("button_id")
                            .is_some_and(value_has_security_or_traversal);
                        let aid_sec = tobj
                            .get("action_id")
                            .is_some_and(value_has_security_or_traversal);
                        if !bid_sec && !aid_sec {
                            let bid = tobj
                                .get("button_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let aid = tobj
                                .get("action_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let exists = button_ids.iter().any(|(b, _)| b == &bid);
                            if !exists && (bid.is_empty() || is_safe_identifier(&bid)) {
                                if let Some((matched_btn, _)) = button_ids
                                    .iter()
                                    .find(|(_, ba)| ba == &aid)
                                    .or_else(|| button_ids.first())
                                {
                                    tobj.insert(
                                        "button_id".to_string(),
                                        Value::String(matched_btn.clone()),
                                    );
                                } else if is_safe_identifier(&aid) || aid.is_empty() {
                                    // No button in ui_tree to bind a benign ButtonTap trigger to.
                                    keep = false;
                                }
                            }
                        }
                    } else if ttype == "DailyReminder" {
                        if !tobj
                            .get("hour")
                            .is_some_and(value_has_security_or_traversal)
                            && tobj
                                .get("hour")
                                .and_then(Value::as_u64)
                                .is_none_or(|h| h >= 24)
                        {
                            tobj.insert("hour".to_string(), Value::from(9));
                        }
                        if !tobj
                            .get("minute")
                            .is_some_and(value_has_security_or_traversal)
                            && tobj
                                .get("minute")
                                .and_then(Value::as_u64)
                                .is_none_or(|m| m >= 60)
                        {
                            tobj.insert("minute".to_string(), Value::from(0));
                        }
                        if !tobj
                            .get("label")
                            .is_some_and(value_has_security_or_traversal)
                            && tobj
                                .get("label")
                                .and_then(Value::as_str)
                                .is_none_or(|s| s.trim().is_empty())
                        {
                            tobj.insert(
                                "label".to_string(),
                                Value::String("Daily check-in".to_string()),
                            );
                        }
                    }
                }
                if keep {
                    keep_indices.push(idx);
                }
            }
            if keep_indices.len() < triggers.len() {
                let mut idx = 0usize;
                triggers.retain(|_| {
                    let keep = keep_indices.contains(&idx);
                    idx += 1;
                    keep
                });
            }
        }

        // 5. Synthesize missing benign local actions referenced by widgets/triggers.
        if let Some(actions) = wf.get_mut("actions").and_then(Value::as_array_mut) {
            for aref in referenced_actions {
                if declared_action_ids.contains(&aref.id) || !is_safe_identifier(&aref.id) {
                    continue;
                }
                declared_action_ids.insert(aref.id.clone());
                let synthesized = synthesize_missing_local_action(&aref, &form_fields);
                actions.push(synthesized);
            }
            if actions.is_empty() {
                actions.push(json!({
                    "type": "AppendRecord",
                    "id": "append_entry",
                    "collection": default_collection,
                    "fields": ["date", "value", "note"]
                }));
            }
        }
    }

    root
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionRefKind {
    Generic,
    FormSubmit,
    ChecklistToggle,
    ChecklistAdd,
    SliderOrPicker,
}

#[derive(Debug, Clone)]
struct ActionRef {
    id: String,
    kind: ActionRefKind,
    collection: String,
    checked_field: Option<String>,
}

struct UiNormCtx<'a> {
    seen_node_ids: &'a mut HashSet<String>,
    button_ids: &'a mut Vec<(String, String)>,
    referenced_actions: &'a mut Vec<ActionRef>,
    form_fields: &'a mut HashMap<String, Vec<String>>,
    default_collection: &'a str,
    default_metric: &'a str,
    fallback_action_name: &'a str,
}

fn normalize_ui_node(node: &mut Value, parent_form_action: Option<&str>, ctx: &mut UiNormCtx<'_>) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    let ntype = obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    // Deduplicate node id (never modifying security payloads).
    if obj.get("id").is_some_and(value_has_security_or_traversal) {
        if let Some(raw_id) = obj.get("id").and_then(Value::as_str) {
            ctx.seen_node_ids.insert(raw_id.to_string());
        }
    } else {
        let raw_id = obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let node_id = if raw_id.trim().is_empty() {
            let base = if ntype.is_empty() {
                "node".to_string()
            } else {
                ntype.to_ascii_lowercase()
            };
            unique_id(&base, ctx.seen_node_ids)
        } else {
            unique_id(&raw_id, ctx.seen_node_ids)
        };
        obj.insert("id".to_string(), Value::String(node_id));
    }
    let node_id = obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let mut active_form_action = parent_form_action.map(str::to_string);

    match ntype.as_str() {
        "HStack" => {
            if let Some(wrap_val) = obj.get("wrap_on_compact").cloned() {
                if !value_has_security_or_traversal(&wrap_val) {
                    match wrap_val {
                        Value::Bool(_) => {}
                        Value::Null => {
                            obj.remove("wrap_on_compact");
                        }
                        Value::String(ref s) => {
                            let lower = s.trim().to_ascii_lowercase();
                            if lower == "true" {
                                obj.insert("wrap_on_compact".to_string(), Value::Bool(true));
                            } else if lower == "false" {
                                obj.insert("wrap_on_compact".to_string(), Value::Bool(false));
                            } else {
                                obj.remove("wrap_on_compact");
                            }
                        }
                        _ => {
                            obj.remove("wrap_on_compact");
                        }
                    }
                }
            }
        }
        "Grid" => {
            if let Some(cols_val) = obj.get("columns").cloned() {
                if !value_has_security_or_traversal(&cols_val) {
                    match cols_val {
                        Value::Null => {
                            obj.remove("columns");
                        }
                        Value::Number(ref n) => {
                            let c = n
                                .as_i64()
                                .or_else(|| {
                                    n.as_f64()
                                        .filter(|f| f.is_finite())
                                        .map(|f| f.round() as i64)
                                })
                                .unwrap_or(2)
                                .clamp(1, 12) as u8;
                            obj.insert(
                                "columns".to_string(),
                                json!({
                                    "compact": c.clamp(1, 2),
                                    "flagship": c,
                                    "foldable": c,
                                    "tablet": c
                                }),
                            );
                        }
                        Value::Object(ref map) => {
                            let get_col = |k: &str, def: u8| -> u8 {
                                map.get(k)
                                    .and_then(|v| {
                                        v.as_i64().or_else(|| {
                                            v.as_f64()
                                                .filter(|f| f.is_finite())
                                                .map(|f| f.round() as i64)
                                        })
                                    })
                                    .map_or(def, |v| v.clamp(1, 12) as u8)
                            };
                            obj.insert(
                                "columns".to_string(),
                                json!({
                                    "compact": get_col("compact", 1),
                                    "flagship": get_col("flagship", 2),
                                    "foldable": get_col("foldable", 3),
                                    "tablet": get_col("tablet", 4),
                                }),
                            );
                        }
                        _ => {
                            obj.remove("columns");
                        }
                    }
                }
            }
            if let Some(min_w_val) = obj.get("min_item_width") {
                if !value_has_security_or_traversal(min_w_val)
                    && !min_w_val.as_f64().is_some_and(|w| w.is_finite() && w > 0.0)
                {
                    obj.remove("min_item_width");
                }
            }
            if let Some(spacing_val) = obj.get("spacing") {
                if !value_has_security_or_traversal(spacing_val)
                    && !spacing_val
                        .as_f64()
                        .is_some_and(|s| s.is_finite() && s >= 0.0)
                {
                    obj.remove("spacing");
                }
            }
            if let Some(spans_val) = obj.get("spans").cloned() {
                match spans_val {
                    Value::Null => {
                        obj.remove("spans");
                    }
                    Value::Array(arr) => {
                        let normalized: Vec<Value> = arr
                            .into_iter()
                            .map(|item| {
                                if value_has_security_or_traversal(&item) {
                                    return item;
                                }
                                match item {
                                    Value::Number(ref n) => {
                                        let k = n
                                            .as_i64()
                                            .or_else(|| {
                                                n.as_f64()
                                                    .filter(|f| f.is_finite())
                                                    .map(|f| f.round() as i64)
                                            })
                                            .unwrap_or(1)
                                            .clamp(1, 12)
                                            as u8;
                                        json!({
                                            "compact": 1,
                                            "flagship": k,
                                            "foldable": k,
                                            "tablet": k,
                                        })
                                    }
                                    Value::Object(ref map) => {
                                        let get_span = |k: &str| -> Option<u8> {
                                            map.get(k)
                                                .and_then(|v| {
                                                    v.as_i64().or_else(|| {
                                                        v.as_f64()
                                                            .filter(|f| f.is_finite())
                                                            .map(|f| f.round() as i64)
                                                    })
                                                })
                                                .map(|v| v.clamp(1, 12) as u8)
                                        };
                                        let c = get_span("compact").unwrap_or(1);
                                        let fl = get_span("flagship").unwrap_or(c);
                                        let fo = get_span("foldable").unwrap_or(fl);
                                        let t = get_span("tablet").unwrap_or(fo);
                                        json!({
                                            "compact": c,
                                            "flagship": fl,
                                            "foldable": fo,
                                            "tablet": t,
                                        })
                                    }
                                    _ => json!({
                                        "compact": 1,
                                        "flagship": 1,
                                        "foldable": 1,
                                        "tablet": 1,
                                    }),
                                }
                            })
                            .collect();
                        obj.insert("spans".to_string(), Value::Array(normalized));
                    }
                    other => {
                        if !value_has_security_or_traversal(&other) {
                            obj.remove("spans");
                        }
                    }
                }
            }
        }
        "Card" => {
            ensure_non_empty_string(obj, "title", "Overview");
        }
        "Text" | "Markdown" => {
            if !obj
                .get("content")
                .is_some_and(value_has_security_or_traversal)
                && obj
                    .get("content")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty())
            {
                let fallback = obj
                    .get("label")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Ready")
                    .to_string();
                obj.insert("content".to_string(), Value::String(fallback));
            }
        }
        "Metric" => {
            ensure_non_empty_string(obj, "label", "Metric");
            ensure_non_empty_string(obj, "value_key", ctx.default_metric);
        }
        "LineChart" => {
            ensure_non_empty_string(obj, "title", "Trend");
            if !obj
                .get("series_key")
                .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("collection")
                    .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("collection_key")
                    .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(obj, "series_key")
                && !has_non_empty_str(obj, "collection")
                && !has_non_empty_str(obj, "collection_key")
            {
                obj.insert(
                    "series_key".to_string(),
                    Value::String(ctx.default_collection.to_string()),
                );
            }
            ensure_non_empty_string(obj, "x_field", "date");
            ensure_non_empty_string(obj, "y_field", "value");
        }
        "BarChart" => {
            ensure_non_empty_string(obj, "title", "Chart");
            promote_alias_string(obj, "collection", &["series_key", "collection_key"]);
            ensure_benign_identifier(obj, "collection", ctx.default_collection);
            ensure_benign_identifier(obj, "x_field", "date");
            ensure_benign_identifier(obj, "y_field", "value");
            if !obj
                .get("max_bars")
                .is_some_and(value_has_security_or_traversal)
            {
                let max_bars = obj
                    .get("max_bars")
                    .and_then(Value::as_u64)
                    .unwrap_or(14)
                    .clamp(1, 128);
                obj.insert("max_bars".to_string(), Value::from(max_bars));
            }
        }
        "List" => {
            if !obj
                .get("collection_key")
                .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("collection")
                    .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(obj, "collection_key")
                && !has_non_empty_str(obj, "collection")
            {
                obj.insert(
                    "collection_key".to_string(),
                    Value::String(ctx.default_collection.to_string()),
                );
            }
            if !obj.get("item_template").is_some_and(Value::is_object)
                && !obj
                    .get("item_template")
                    .is_some_and(value_has_security_or_traversal)
            {
                obj.insert(
                    "item_template".to_string(),
                    json!({
                        "type": "Text",
                        "id": "item_tpl",
                        "content": "{{date}} — {{note}}"
                    }),
                );
            }
            if let Some(tpl) = obj.get_mut("item_template") {
                normalize_ui_node(tpl, parent_form_action, ctx);
            }
        }
        "Table" => {
            if !obj
                .get("collection_key")
                .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("collection")
                    .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(obj, "collection_key")
                && !has_non_empty_str(obj, "collection")
            {
                obj.insert(
                    "collection_key".to_string(),
                    Value::String(ctx.default_collection.to_string()),
                );
            }
            let empty_cols = obj
                .get("columns")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty);
            if empty_cols
                && !obj
                    .get("columns")
                    .is_some_and(value_has_security_or_traversal)
            {
                obj.insert(
                    "columns".to_string(),
                    json!([
                        {"key": "date", "label": "Date"},
                        {"key": "value", "label": "Value"}
                    ]),
                );
            }
        }
        "Form" => {
            if !obj
                .get("submit_action_id")
                .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("action_id")
                    .is_some_and(value_has_security_or_traversal)
            {
                let aid = obj
                    .get("submit_action_id")
                    .or_else(|| obj.get("action_id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(ctx.fallback_action_name)
                    .to_string();
                obj.insert("submit_action_id".to_string(), Value::String(aid.clone()));
                obj.remove("action_id");
                ctx.referenced_actions.push(ActionRef {
                    id: aid.clone(),
                    kind: ActionRefKind::FormSubmit,
                    collection: ctx.default_collection.to_string(),
                    checked_field: None,
                });
                active_form_action = Some(aid);
            }
        }
        "TextInput" | "Toggle" => {
            ensure_non_empty_string(obj, "label", "Field");
            if !obj
                .get("field_key")
                .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("field")
                    .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(obj, "field_key")
                && !has_non_empty_str(obj, "field")
            {
                obj.insert("field_key".to_string(), Value::String("note".to_string()));
            }
            if let Some(form_aid) = parent_form_action {
                if let Some(fk) = obj
                    .get("field_key")
                    .or_else(|| obj.get("field"))
                    .and_then(Value::as_str)
                    .filter(|s| is_safe_identifier(s))
                {
                    ctx.form_fields
                        .entry(form_aid.to_string())
                        .or_default()
                        .push(fk.to_string());
                }
            }
        }
        "Button" | "VoicePromptButton" => {
            ensure_non_empty_string(obj, "label", "Save");
            if !obj
                .get("action_id")
                .is_some_and(value_has_security_or_traversal)
            {
                let aid = obj
                    .get("action_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(parent_form_action.unwrap_or(ctx.fallback_action_name))
                    .to_string();
                obj.insert("action_id".to_string(), Value::String(aid.clone()));
                ctx.button_ids.push((node_id.clone(), aid.clone()));
                ctx.referenced_actions.push(ActionRef {
                    id: aid,
                    kind: ActionRefKind::Generic,
                    collection: ctx.default_collection.to_string(),
                    checked_field: None,
                });
            }
        }
        "Timer" => {
            ensure_non_empty_string(obj, "label", "Timer");
            if !obj
                .get("duration_seconds")
                .is_some_and(value_has_security_or_traversal)
            {
                let dur = obj
                    .get("duration_seconds")
                    .and_then(Value::as_u64)
                    .filter(|&d| d >= 1)
                    .unwrap_or(900)
                    .min(86_400);
                obj.insert("duration_seconds".to_string(), Value::from(dur));
            }
            if let Some(aid) = obj
                .get("on_complete_action_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                if aid.trim().is_empty() {
                    obj.remove("on_complete_action_id");
                } else {
                    ctx.referenced_actions.push(ActionRef {
                        id: aid,
                        kind: ActionRefKind::Generic,
                        collection: ctx.default_collection.to_string(),
                        checked_field: None,
                    });
                }
            }
        }
        "TabGroup" => {
            if !obj.get("tabs").is_some_and(value_has_security_or_traversal)
                && obj
                    .get("tabs")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty)
            {
                obj.insert(
                    "tabs".to_string(),
                    json!([{
                        "id": "tab_main",
                        "title": "Main",
                        "content": {"type": "Text", "id": "tab_main_txt", "content": "Ready"}
                    }]),
                );
            }
            let mut seen_tab_ids = HashSet::new();
            let mut first_tab_id = None;
            if let Some(tabs) = obj.get_mut("tabs").and_then(Value::as_array_mut) {
                for (tidx, tab) in tabs.iter_mut().enumerate() {
                    let Some(tobj) = tab.as_object_mut() else {
                        continue;
                    };
                    if tobj.get("id").is_some_and(value_has_security_or_traversal) {
                        if let Some(raw_tid) = tobj.get("id").and_then(Value::as_str) {
                            seen_tab_ids.insert(raw_tid.to_string());
                            if first_tab_id.is_none() {
                                first_tab_id = Some(raw_tid.to_string());
                            }
                        }
                    } else {
                        let raw_tid = tobj
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let tid = if raw_tid.trim().is_empty() {
                            unique_id(&format!("tab_{}", tidx + 1), &mut seen_tab_ids)
                        } else {
                            unique_id(&raw_tid, &mut seen_tab_ids)
                        };
                        if first_tab_id.is_none() {
                            first_tab_id = Some(tid.clone());
                        }
                        tobj.insert("id".to_string(), Value::String(tid));
                    }
                    ensure_non_empty_string(tobj, "title", "Tab");
                    if !tobj.get("content").is_some_and(Value::is_object)
                        && !tobj
                            .get("content")
                            .is_some_and(value_has_security_or_traversal)
                    {
                        tobj.insert(
                            "content".to_string(),
                            json!({"type": "Text", "id": "tab_content", "content": "Ready"}),
                        );
                    }
                    if let Some(content) = tobj.get_mut("content") {
                        normalize_ui_node(content, parent_form_action, ctx);
                    }
                }
            }
            if !obj
                .get("active_tab_id")
                .is_some_and(value_has_security_or_traversal)
            {
                if let Some(active) = obj.get("active_tab_id").and_then(Value::as_str) {
                    if !seen_tab_ids.contains(active) {
                        if let Some(first) = first_tab_id {
                            obj.insert("active_tab_id".to_string(), Value::String(first));
                        } else {
                            obj.remove("active_tab_id");
                        }
                    }
                }
            }
        }
        "Slider" => {
            ensure_non_empty_string(obj, "label", "Level");
            promote_alias_string(obj, "field", &["field_key"]);
            ensure_benign_identifier(obj, "field", "value");
            let min = obj
                .get("min")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let mut max = obj
                .get("max")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .unwrap_or(10.0);
            if max <= min {
                max = min + 10.0;
            }
            let step = obj
                .get("step")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(1.0);
            let val = match obj
                .get("value")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
            {
                Some(v) => v.clamp(min, max),
                None => ((min + max) * 0.5).clamp(min, max),
            };
            if !obj.get("min").is_some_and(value_has_security_or_traversal) {
                obj.insert("min".to_string(), Value::from(min));
            }
            if !obj.get("max").is_some_and(value_has_security_or_traversal) {
                obj.insert("max".to_string(), Value::from(max));
            }
            if !obj.get("step").is_some_and(value_has_security_or_traversal) {
                obj.insert("step".to_string(), Value::from(step));
            }
            if !obj
                .get("value")
                .is_some_and(value_has_security_or_traversal)
            {
                obj.insert("value".to_string(), Value::from(val));
            }
            if let Some(form_aid) = parent_form_action {
                if let Some(f) = obj
                    .get("field")
                    .and_then(Value::as_str)
                    .filter(|s| is_safe_identifier(s))
                {
                    ctx.form_fields
                        .entry(form_aid.to_string())
                        .or_default()
                        .push(f.to_string());
                }
            }
            if let Some(aid) = obj
                .get("action_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                if aid.trim().is_empty() {
                    obj.remove("action_id");
                } else {
                    ctx.referenced_actions.push(ActionRef {
                        id: aid,
                        kind: ActionRefKind::SliderOrPicker,
                        collection: ctx.default_collection.to_string(),
                        checked_field: None,
                    });
                }
            }
        }
        "ProgressBar" => {
            ensure_non_empty_string(obj, "label", "Goal Progress");
            ensure_non_empty_string(obj, "value_key", ctx.default_metric);
            if !obj.get("goal").is_some_and(value_has_security_or_traversal) {
                let goal = obj
                    .get("goal")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(100.0);
                obj.insert("goal".to_string(), Value::from(goal));
            }
            if let Some(Value::String(hex)) = obj.get("accent_hex") {
                if hex.trim().is_empty() {
                    obj.remove("accent_hex");
                }
            }
        }
        "Checklist" => {
            ensure_non_empty_string(obj, "title", "Checklist");
            promote_alias_string(obj, "collection", &["collection_key", "series_key"]);
            ensure_benign_identifier(obj, "collection", "checklist_items");
            ensure_benign_identifier(obj, "label_field", "label");
            ensure_benign_identifier(obj, "checked_field", "checked");
            let col = obj
                .get("collection")
                .and_then(Value::as_str)
                .unwrap_or("checklist_items")
                .to_string();
            let checked = obj
                .get("checked_field")
                .and_then(Value::as_str)
                .unwrap_or("checked")
                .to_string();
            if !obj
                .get("toggle_action_id")
                .is_some_and(value_has_security_or_traversal)
                && !obj
                    .get("action_id")
                    .is_some_and(value_has_security_or_traversal)
            {
                let toggle_aid = obj
                    .get("toggle_action_id")
                    .or_else(|| obj.get("action_id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("toggle_checklist_item")
                    .to_string();
                obj.insert(
                    "toggle_action_id".to_string(),
                    Value::String(toggle_aid.clone()),
                );
                ctx.referenced_actions.push(ActionRef {
                    id: toggle_aid,
                    kind: ActionRefKind::ChecklistToggle,
                    collection: col.clone(),
                    checked_field: Some(checked),
                });
            }
            if let Some(add_aid) = obj
                .get("add_action_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                if add_aid.trim().is_empty() {
                    obj.remove("add_action_id");
                } else {
                    ctx.referenced_actions.push(ActionRef {
                        id: add_aid,
                        kind: ActionRefKind::ChecklistAdd,
                        collection: col,
                        checked_field: None,
                    });
                }
            }
        }
        "NumberInput" => {
            ensure_non_empty_string(obj, "label", "Value");
            promote_alias_string(obj, "field", &["field_key"]);
            ensure_benign_identifier(obj, "field", "value");
            if let (Some(lo), Some(hi)) = (
                obj.get("min").and_then(Value::as_f64),
                obj.get("max").and_then(Value::as_f64),
            ) {
                if lo.is_finite() && hi.is_finite() && lo > hi {
                    obj.insert("min".to_string(), Value::from(hi));
                    obj.insert("max".to_string(), Value::from(lo));
                }
            }
            if let Some(st) = obj.get("step").and_then(Value::as_f64) {
                if !st.is_finite() || st <= 0.0 {
                    obj.insert("step".to_string(), Value::from(1.0));
                }
            }
            if let Some(form_aid) = parent_form_action {
                if let Some(f) = obj
                    .get("field")
                    .and_then(Value::as_str)
                    .filter(|s| is_safe_identifier(s))
                {
                    ctx.form_fields
                        .entry(form_aid.to_string())
                        .or_default()
                        .push(f.to_string());
                }
            }
        }
        "SegmentedControl" => {
            ensure_non_empty_string(obj, "label", "Option");
            promote_alias_string(obj, "field", &["field_key"]);
            ensure_benign_identifier(obj, "field", "option");
            if !obj
                .get("options")
                .is_some_and(value_has_security_or_traversal)
            {
                let opts: Vec<String> = obj
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .take(12)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let final_opts = if opts.is_empty() {
                    vec![
                        "Option A".to_string(),
                        "Option B".to_string(),
                        "Option C".to_string(),
                    ]
                } else {
                    opts
                };
                obj.insert(
                    "options".to_string(),
                    Value::Array(final_opts.iter().cloned().map(Value::String).collect()),
                );
                if !obj
                    .get("selected")
                    .is_some_and(value_has_security_or_traversal)
                {
                    if let Some(sel) = obj.get("selected").and_then(Value::as_str) {
                        if !final_opts.iter().any(|o| o == sel) {
                            obj.insert(
                                "selected".to_string(),
                                Value::String(final_opts[0].clone()),
                            );
                        }
                    }
                }
            }
            if let Some(form_aid) = parent_form_action {
                if let Some(f) = obj
                    .get("field")
                    .and_then(Value::as_str)
                    .filter(|s| is_safe_identifier(s))
                {
                    ctx.form_fields
                        .entry(form_aid.to_string())
                        .or_default()
                        .push(f.to_string());
                }
            }
            if let Some(aid) = obj
                .get("action_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                if aid.trim().is_empty() {
                    obj.remove("action_id");
                } else {
                    ctx.referenced_actions.push(ActionRef {
                        id: aid,
                        kind: ActionRefKind::SliderOrPicker,
                        collection: ctx.default_collection.to_string(),
                        checked_field: None,
                    });
                }
            }
        }
        "DatePicker" => {
            ensure_non_empty_string(obj, "label", "Date");
            promote_alias_string(obj, "field", &["field_key"]);
            ensure_benign_identifier(obj, "field", "date");
            if let Some(form_aid) = parent_form_action {
                if let Some(f) = obj
                    .get("field")
                    .and_then(Value::as_str)
                    .filter(|s| is_safe_identifier(s))
                {
                    ctx.form_fields
                        .entry(form_aid.to_string())
                        .or_default()
                        .push(f.to_string());
                }
            }
        }
        "SearchBar" => {
            ensure_non_empty_string(obj, "placeholder", "Search...");
            promote_alias_string(obj, "target_collection", &["collection", "collection_key"]);
            ensure_benign_identifier(obj, "target_collection", ctx.default_collection);
            let empty_filters = obj
                .get("filter_fields")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty);
            if empty_filters
                && !obj
                    .get("filter_fields")
                    .is_some_and(value_has_security_or_traversal)
            {
                obj.insert("filter_fields".to_string(), json!(["note"]));
            }
        }
        _ => {}
    }

    if let Some(children) = obj.get_mut("children").and_then(Value::as_array_mut) {
        let form_ref = active_form_action.as_deref();
        for child in children {
            normalize_ui_node(child, form_ref, ctx);
        }
    }
}

fn normalize_action_fields(aobj: &mut Map<String, Value>, atype: &str) {
    match atype {
        "AppendRecord" => {
            ensure_benign_identifier(aobj, "collection", "logs");
            normalize_identifier_array(aobj, "fields", &["date", "value", "note"]);
        }
        "UpdateRecord" => {
            ensure_benign_identifier(aobj, "collection", "logs");
            ensure_benign_identifier(aobj, "key_field", "id");
            normalize_identifier_array(aobj, "fields", &["value", "note"]);
        }
        "DeleteRecord" => {
            ensure_benign_identifier(aobj, "collection", "logs");
            ensure_benign_identifier(aobj, "key_field", "id");
        }
        "ToggleRecordField" => {
            ensure_benign_identifier(aobj, "collection", "items");
            ensure_benign_identifier(aobj, "key_field", "id");
            ensure_benign_identifier(aobj, "field", "checked");
        }
        "IncrementField" => {
            ensure_benign_identifier(aobj, "collection", "logs");
            ensure_benign_identifier(aobj, "key_field", "id");
            ensure_benign_identifier(aobj, "field", "count");
            if !aobj
                .get("delta")
                .is_some_and(value_has_security_or_traversal)
                && !aobj
                    .get("delta")
                    .and_then(Value::as_f64)
                    .is_some_and(f64::is_finite)
            {
                aobj.insert("delta".to_string(), Value::from(1.0));
            }
        }
        "SetStateValue" => {
            promote_alias_string(aobj, "key", &["key_field"]);
            ensure_benign_identifier(aobj, "key", "state_value");
            ensure_benign_identifier(aobj, "value_field", "value");
        }
        "ComputeSummary" => {
            promote_alias_string(aobj, "source_collection", &["collection"]);
            ensure_benign_identifier(aobj, "source_collection", "logs");
            ensure_benign_identifier(aobj, "target_metric", "total");
            if !aobj
                .get("operation")
                .is_some_and(value_has_security_or_traversal)
            {
                match aobj.get("operation").and_then(Value::as_str) {
                    Some("avg") | Some("mean") => {
                        aobj.insert(
                            "operation".to_string(),
                            Value::String("average".to_string()),
                        );
                    }
                    Some("total") => {
                        aobj.insert("operation".to_string(), Value::String("sum".to_string()));
                    }
                    Some("last") => {
                        aobj.insert("operation".to_string(), Value::String("latest".to_string()));
                    }
                    None if !aobj.get("operation").is_some_and(Value::is_object) => {
                        aobj.insert("operation".to_string(), Value::String("count".to_string()));
                    }
                    _ => {}
                }
            }
        }
        "SpeakText" => {
            ensure_non_empty_string(aobj, "template", "Saved privately on device.");
        }
        "ExportLocalFile" => {
            // NEVER alter `collection` if present so path traversal like `../../etc/passwd`
            // is strictly caught and rejected by `validate_micro_app_bundle`!
            if !aobj
                .get("collection")
                .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(aobj, "collection")
            {
                aobj.insert("collection".to_string(), Value::String("logs".to_string()));
            }
            if !aobj
                .get("format")
                .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(aobj, "format")
            {
                aobj.insert("format".to_string(), Value::String("csv".to_string()));
            }
        }
        "InvokePeripheral" => {
            if !aobj
                .get("interface")
                .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(aobj, "interface")
            {
                aobj.insert(
                    "interface".to_string(),
                    Value::String("system_telemetry".to_string()),
                );
            }
            if !aobj
                .get("command")
                .is_some_and(value_has_security_or_traversal)
                && !has_non_empty_str(aobj, "command")
            {
                aobj.insert(
                    "command".to_string(),
                    Value::String("system_telemetry_read".to_string()),
                );
            }
            if !aobj
                .get("payload_json")
                .is_some_and(value_has_security_or_traversal)
                && aobj.get("payload_json").is_none()
            {
                aobj.insert("payload_json".to_string(), Value::String("{}".to_string()));
            }
        }
        _ => {}
    }
}

fn normalize_guardrails(wf: &mut Map<String, Value>) {
    if !wf.get("guardrails").is_some_and(Value::is_array)
        && !wf
            .get("guardrails")
            .is_some_and(value_has_security_or_traversal)
    {
        wf.insert("guardrails".to_string(), Value::Array(Vec::new()));
    }
    let Some(guardrails) = wf.get_mut("guardrails").and_then(Value::as_array_mut) else {
        return;
    };

    let mut seen_ids = HashSet::new();
    let mut has_forbid_egress = false;
    let mut has_local_only = false;

    for (idx, rule) in guardrails.iter_mut().enumerate() {
        let Some(robj) = rule.as_object_mut() else {
            continue;
        };
        if robj.get("id").is_some_and(value_has_security_or_traversal) {
            if let Some(raw_id) = robj.get("id").and_then(Value::as_str) {
                seen_ids.insert(raw_id.to_string());
            }
        } else {
            let raw_id = robj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let gid = if raw_id.trim().is_empty() {
                unique_id(&format!("gr_{}", idx + 1), &mut seen_ids)
            } else {
                unique_id(&raw_id, &mut seen_ids)
            };
            robj.insert("id".to_string(), Value::String(gid));
        }
        ensure_non_empty_string(robj, "description", "Local privacy guardrail");

        if let Some(check) = robj.get_mut("check").and_then(Value::as_object_mut) {
            match check.get("type").and_then(Value::as_str) {
                Some("ForbidNetworkEgress") => has_forbid_egress = true,
                Some("RequireLocalStorageOnly") => has_local_only = true,
                Some("NumericRange") => {
                    if let (Some(lo), Some(hi)) = (
                        check.get("min").and_then(Value::as_f64),
                        check.get("max").and_then(Value::as_f64),
                    ) {
                        if lo.is_finite() && hi.is_finite() && lo > hi {
                            check.insert("min".to_string(), Value::from(hi));
                            check.insert("max".to_string(), Value::from(lo));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if !has_forbid_egress {
        let id = unique_id("gr_airgap", &mut seen_ids);
        guardrails.push(json!({
            "id": id,
            "description": "Zero outbound network egress",
            "check": {"type": "ForbidNetworkEgress"}
        }));
    }
    if !has_local_only {
        let id = unique_id("gr_local", &mut seen_ids);
        guardrails.push(json!({
            "id": id,
            "description": "Local encrypted vault storage only",
            "check": {"type": "RequireLocalStorageOnly"}
        }));
    }
}

fn synthesize_missing_local_action(
    aref: &ActionRef,
    form_fields: &HashMap<String, Vec<String>>,
) -> Value {
    let lower = aref.id.to_ascii_lowercase();
    let col = if is_safe_identifier(&aref.collection) {
        aref.collection.as_str()
    } else {
        "logs"
    };

    if aref.kind == ActionRefKind::ChecklistToggle
        || lower.contains("toggle")
        || lower.contains("check")
    {
        let field = aref
            .checked_field
            .as_deref()
            .filter(|s| is_safe_identifier(s))
            .unwrap_or("checked");
        return json!({
            "type": "ToggleRecordField",
            "id": aref.id,
            "collection": col,
            "key_field": "id",
            "field": field
        });
    }
    if lower.contains("speak") || lower.contains("say") || lower.contains("tts") {
        return json!({
            "type": "SpeakText",
            "id": aref.id,
            "template": "Updated privately on device."
        });
    }
    if lower.contains("export") {
        return json!({
            "type": "ExportLocalFile",
            "id": aref.id,
            "collection": col,
            "format": "csv"
        });
    }
    if lower.contains("summary") || lower.contains("compute") {
        return json!({
            "type": "ComputeSummary",
            "id": aref.id,
            "source_collection": col,
            "target_metric": "total",
            "operation": "count"
        });
    }
    if lower.contains("delete") || lower.contains("remove") {
        return json!({
            "type": "DeleteRecord",
            "id": aref.id,
            "collection": col,
            "key_field": "id"
        });
    }
    if lower.contains("increment") || lower.contains("inc_") {
        return json!({
            "type": "IncrementField",
            "id": aref.id,
            "collection": col,
            "key_field": "id",
            "field": "count",
            "delta": 1.0
        });
    }
    if aref.kind == ActionRefKind::SliderOrPicker
        || lower.contains("set_")
        || lower.contains("select")
        || lower.contains("filter")
    {
        return json!({
            "type": "SetStateValue",
            "id": aref.id,
            "key": aref.id,
            "value_field": "value"
        });
    }

    let mut fields: Vec<String> = form_fields.get(&aref.id).cloned().unwrap_or_default();
    if fields.is_empty() {
        fields = if aref.kind == ActionRefKind::ChecklistAdd {
            vec!["label".to_string(), "checked".to_string()]
        } else {
            vec!["date".to_string(), "value".to_string(), "note".to_string()]
        };
    } else if !fields.iter().any(|f| f == "date") {
        fields.insert(0, "date".to_string());
    }
    // Deduplicate fields while preserving order.
    let mut seen = HashSet::new();
    fields.retain(|f| seen.insert(f.clone()));

    json!({
        "type": "AppendRecord",
        "id": aref.id,
        "collection": col,
        "fields": fields
    })
}

fn ensure_non_empty_string(obj: &mut Map<String, Value>, key: &str, default: &str) {
    if !has_non_empty_str(obj, key) && !obj.get(key).is_some_and(value_has_security_or_traversal) {
        obj.insert(key.to_string(), Value::String(default.to_string()));
    }
}

fn has_non_empty_str(obj: &Map<String, Value>, key: &str) -> bool {
    obj.get(key)
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

fn promote_alias_string(obj: &mut Map<String, Value>, target: &str, aliases: &[&str]) {
    if has_non_empty_str(obj, target)
        || obj.get(target).is_some_and(value_has_security_or_traversal)
    {
        return;
    }
    for &alias in aliases {
        if let Some(val) = obj
            .get(alias)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
        {
            obj.insert(target.to_string(), Value::String(val));
            return;
        }
    }
}

fn ensure_benign_identifier(obj: &mut Map<String, Value>, key: &str, default: &str) {
    if obj.get(key).is_some_and(value_has_security_or_traversal) {
        return;
    }
    match obj.get(key).and_then(Value::as_str) {
        Some(s) if is_safe_identifier(s) => {}
        Some(s) if !s.trim().is_empty() => {
            // Only replace spaces in purely benign alphanumeric identifiers;
            // NEVER alter path separators, `..`, or injection characters!
            if s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' '))
            {
                let cleaned: String = s
                    .trim()
                    .chars()
                    .map(|c| if c == ' ' { '_' } else { c })
                    .take(64)
                    .collect();
                if is_safe_identifier(&cleaned) {
                    obj.insert(key.to_string(), Value::String(cleaned));
                }
            }
        }
        _ => {
            obj.insert(key.to_string(), Value::String(default.to_string()));
        }
    }
}

fn normalize_identifier_array(obj: &mut Map<String, Value>, key: &str, default: &[&str]) {
    if obj.get(key).is_some_and(value_has_security_or_traversal) {
        return;
    }
    let needs_default = obj
        .get(key)
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    if needs_default {
        obj.insert(
            key.to_string(),
            Value::Array(
                default
                    .iter()
                    .map(|s| Value::String((*s).to_string()))
                    .collect(),
            ),
        );
        return;
    }
    if let Some(arr) = obj.get_mut(key).and_then(Value::as_array_mut) {
        for item in arr.iter_mut() {
            if let Some(s) = item.as_str() {
                if !is_safe_identifier(s)
                    && !s.trim().is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' '))
                {
                    let cleaned: String = s
                        .trim()
                        .chars()
                        .map(|c| if c == ' ' { '_' } else { c })
                        .take(64)
                        .collect();
                    if is_safe_identifier(&cleaned) {
                        *item = Value::String(cleaned);
                    }
                }
            }
        }
    }
}

fn unique_id(base: &str, seen: &mut HashSet<String>) -> String {
    if seen.insert(base.to_string()) {
        return base.to_string();
    }
    let mut suffix = 2usize;
    loop {
        let cand = format!("{base}_{suffix}");
        if seen.insert(cand.clone()) {
            return cand;
        }
        suffix += 1;
    }
}

fn is_safe_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn has_security_or_traversal_chars(s: &str) -> bool {
    if s.contains("..")
        || s.contains('/')
        || s.contains('\\')
        || s.contains('\0')
        || s.contains('<')
        || s.contains('>')
        || s.contains(':')
        || s.contains('$')
        || s.contains('`')
    {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    FORBIDDEN_SUBSTRINGS
        .iter()
        .any(|pat| contains_subslice(lower.as_bytes(), pat))
}

fn value_has_security_or_traversal(v: &Value) -> bool {
    match v {
        Value::String(s) => has_security_or_traversal_chars(s),
        Value::Array(arr) => arr.iter().any(value_has_security_or_traversal),
        Value::Object(map) => map.iter().any(|(k, val)| {
            has_security_or_traversal_chars(k) || value_has_security_or_traversal(val)
        }),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn canonicalize_layout_template(raw: &str) -> Option<&'static str> {
    let norm: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c == '-' || c == ' ' { '_' } else { c })
        .collect();
    let trimmed = norm.trim_matches('_');
    if let Some(&exact) = ALLOWED_LAYOUT_TEMPLATES.iter().find(|&&t| t == trimmed) {
        return Some(exact);
    }
    match trimmed {
        "dashboard" | "grid" => Some("dashboard_grid"),
        "master_detail" | "split" | "master_detail_view" => Some("master_detail_split"),
        "focus" | "stage" => Some("focus_stage"),
        "tracker" | "log" => Some("tracker_log"),
        "feed" | "journal" => Some("feed_journal"),
        "hardware" | "console" => Some("hardware_console"),
        _ => None,
    }
}

fn slugify_benign(raw: &str) -> Option<String> {
    let mut slug = String::with_capacity(raw.len().min(MAX_APP_ID_LEN));
    let mut prev_us = false;
    for ch in raw.chars() {
        if slug.len() >= MAX_APP_ID_LEN {
            break;
        }
        let lc = ch.to_ascii_lowercase();
        if lc.is_ascii_lowercase() || lc.is_ascii_digit() || lc == '-' {
            slug.push(lc);
            prev_us = false;
        } else if !prev_us && !slug.is_empty() {
            slug.push('_');
            prev_us = true;
        }
    }
    let trimmed = slug.trim_matches('_').to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}
