//! Pure-Rust Schema-Guided JSON & Enum Token-Mask Decoding + Safe Bundle Normalizer.
//!
//! Guarantees that on-device `LFM3-1.7B GSQ-RCO` generation stays strictly inside
//! valid `MicroAppBundle` JSON structure and closed Rust enum vocabularies without
//! adding any external dependencies:
//! - Forces root `{` opening (no markdown fences or leading prose).
//! - Tracks container depth, string escapes, UTF-8 continuations, numbers, literals,
//!   and forces EOG immediately once the root `{...}` object closes.
//! - Constrains `"type"` values inside `ui_tree` (27 prompt-surface / 28 canonical `UiNode` variants),
//!   root `layout_template` (6 [`crate::layout::AppLayoutTemplate`] presets),
//!   `swl_workflow.actions` (10 `SwlAction` variants), `swl_workflow.triggers`
//!   (3 `SwlTrigger` variants), and `swl_workflow.guardrails[*].check`
//!   (7 `GuardrailCheck` variants), plus `SummaryOp`, `ExportFormat`, and `#RRGGBB`
//!   for `accent_hex`.
//! - Blocks control characters and forbidden App Store 2.5.2 / Air-Gap security
//!   tokens (`<script`, `javascript:`, `http://`, `https://`, shell injections,
//!   backticks) both within single tokens and across BPE token boundaries.
//! - Includes a fail-open guard so an exotic BPE merge state can never produce
//!   all-`-inf` / NaN logits.
//! - Provides [`normalize_lfm3_bundle_json`] for benign declarative defaults while
//!   **never** stripping, hiding, or weakening any security violation enforced by
//!   [`crate::micro_app::validate_micro_app_bundle`].
//! - Provides [`build_functiongemma_v5_strict_gbnf`] and
//!   [`validate_or_constrain_functiongemma_output`] to deterministically enforce the
//!   exact FunctionGemma v5.0 32-tool, 100-archetype, 13-refusal-code, disjoint UI
//!   enum, active-app sequencing, and Lean `DH2` 4-bit KV-cache grammar at `0 B`
//!   extra model size.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::engine::GgufTokenizer;
use crate::micro_app::{
    validate_app_id, MicroAppBundle, CANONICAL_EXPORT_FORMATS, CANONICAL_GUARDRAIL_CHECK_TYPES,
    CANONICAL_LAYOUT_TEMPLATES, CANONICAL_MICRO_APP_ROOT_KEYS, CANONICAL_SUMMARY_OPS,
    CANONICAL_SWL_ACTION_TYPES, CANONICAL_SWL_TRIGGER_TYPES, CANONICAL_UI_NODE_TYPES,
    MAX_APP_ID_LEN,
};
use crate::voice_router::MOBILE_KV_PRECISION;

/// GGUF `TOKEN_TYPE_CONTROL` discriminant matching `src/engine/gguf_loader.rs`.
const TOKEN_TYPE_CONTROL: i32 = 3;

/// All 27 prompt-surface native 120 Hz [`crate::micro_app::UiNode`] enum discriminants
/// (synced 1:1 with `src/cli/mobile_cmd.rs::DECLARATIVE_UI_WIDGETS`; responsive `"Grid"` is
/// additionally accepted via [`crate::micro_app::CANONICAL_UI_NODE_TYPES`]).
pub const ALLOWED_UI_NODE_TYPES: &[&str; 27] = &[
    "VStack",
    "HStack",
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
    "SuggestionChips",
    "KanbanBoard",
    "FlashcardDeck",
];

/// All 10 allowed local-only [`crate::micro_app::SwlAction`] enum discriminants.
pub const ALLOWED_SWL_ACTION_TYPES: &[&str; 10] = CANONICAL_SWL_ACTION_TYPES;

/// All 3 allowed [`crate::micro_app::SwlTrigger`] enum discriminants.
pub const ALLOWED_SWL_TRIGGER_TYPES: &[&str; 3] = CANONICAL_SWL_TRIGGER_TYPES;

/// All 7 allowed [`crate::micro_app::GuardrailCheck`] enum discriminants.
pub const ALLOWED_GUARDRAIL_CHECK_TYPES: &[&str; 7] = CANONICAL_GUARDRAIL_CHECK_TYPES;

/// All 7 allowed string [`crate::micro_app::SummaryOp`] variants (object variant
/// `{"percent_of_goal":{"goal":N}}` is also permitted via `{`).
pub const ALLOWED_SUMMARY_OPS: &[&str; 7] = CANONICAL_SUMMARY_OPS;

/// All 3 allowed [`crate::micro_app::ExportFormat`] variants.
pub const ALLOWED_EXPORT_FORMATS: &[&str; 3] = CANONICAL_EXPORT_FORMATS;

/// All 6 allowed [`crate::layout::AppLayoutTemplate`] wire values.
pub const ALLOWED_LAYOUT_TEMPLATES: &[&str; 6] = CANONICAL_LAYOUT_TEMPLATES;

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
    len: u32,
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
            let start_opt = u32::try_from(bytes_arena.len()).ok();
            let len_opt = u32::try_from(piece.len()).ok();
            let end_fits = start_opt
                .zip(len_opt)
                .and_then(|(s, l)| s.checked_add(l))
                .is_some();
            let (start, len, slice, arena_overflow) = match (start_opt, len_opt, end_fits) {
                (Some(s), Some(l), true) => {
                    bytes_arena.extend_from_slice(piece);
                    (s, l, piece.as_slice(), false)
                }
                _ => (0u32, 0u32, &[][..], true),
            };

            let is_eog = !arena_overflow && eog_set.contains(&tid);
            let is_ctrl = ctrl_set.contains(&tid);
            let mut flags = 0u8;
            if is_eog {
                flags |= FLAG_EOG;
            }

            let forbidden = if arena_overflow {
                true
            } else if is_eog {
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
            Self::UiNode => CANONICAL_UI_NODE_TYPES,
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

/// Exact 11 top-level keys of [`crate::micro_app::MicroAppBundle`] (including optional `ambient_curve`).
const ROOT_BUNDLE_KEYS: &[&str; 11] = CANONICAL_MICRO_APP_ROOT_KEYS;

/// Exact 4 keys of [`crate::micro_app::SwlMobileWorkflow`].
const SWL_WORKFLOW_KEYS: &[&str; 4] = &["name", "triggers", "actions", "guardrails"];

const ROOT_KEY_SWL_WORKFLOW_BIT: u16 = 1 << 5;
const ROOT_KEY_UI_TREE_BIT: u16 = 1 << 6;
const ROOT_KEYS_REQUIRED_MASK: u16 = ROOT_KEY_SWL_WORKFLOW_BIT | ROOT_KEY_UI_TREE_BIT;
const ROOT_KEYS_ALL_MASK: u16 = (1 << 11) - 1;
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
        "SuggestionChips" => {
            promote_alias_string(obj, "source_key", &["key", "value_key"]);
            ensure_benign_identifier(obj, "source_key", "proactive_chips");
            let max_chips = obj
                .get("max_chips")
                .and_then(Value::as_u64)
                .unwrap_or(2)
                .clamp(1, 6);
            obj.insert("max_chips".to_string(), Value::from(max_chips));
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
                        kind: ActionRefKind::Generic,
                        collection: ctx.default_collection.to_string(),
                        checked_field: None,
                    });
                }
            }
        }
        "KanbanBoard" => {
            promote_alias_string(obj, "collection", &["collection_key", "series_key"]);
            ensure_benign_identifier(obj, "collection", ctx.default_collection);
            ensure_benign_identifier(obj, "title_field", "title");
            ensure_benign_identifier(obj, "status_field", "status");
            let cols: Vec<String> = obj
                .get("columns")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .take(8)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let final_cols = if cols.is_empty() {
                vec![
                    "To Do".to_string(),
                    "In Progress".to_string(),
                    "Done".to_string(),
                ]
            } else {
                cols
            };
            obj.insert(
                "columns".to_string(),
                Value::Array(final_cols.into_iter().map(Value::String).collect()),
            );
            let col_name = obj
                .get("collection")
                .and_then(Value::as_str)
                .unwrap_or(ctx.default_collection)
                .to_string();
            for key in ["move_action_id", "add_action_id"] {
                if let Some(aid) = obj.get(key).and_then(Value::as_str).map(str::to_string) {
                    if aid.trim().is_empty() {
                        obj.remove(key);
                    } else {
                        ctx.referenced_actions.push(ActionRef {
                            id: aid,
                            kind: ActionRefKind::Generic,
                            collection: col_name.clone(),
                            checked_field: None,
                        });
                    }
                }
            }
        }
        "FlashcardDeck" => {
            promote_alias_string(obj, "collection", &["collection_key", "series_key"]);
            ensure_benign_identifier(obj, "collection", ctx.default_collection);
            ensure_benign_identifier(obj, "front_field", "front");
            ensure_benign_identifier(obj, "back_field", "back");
            ensure_benign_identifier(obj, "stability_field", "stability_days");
            ensure_benign_identifier(obj, "difficulty_field", "difficulty");
            ensure_benign_identifier(obj, "due_field", "due_day");
            let col_name = obj
                .get("collection")
                .and_then(Value::as_str)
                .unwrap_or(ctx.default_collection)
                .to_string();
            if let Some(aid) = obj
                .get("review_action_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                if aid.trim().is_empty() {
                    obj.remove("review_action_id");
                } else {
                    ctx.referenced_actions.push(ActionRef {
                        id: aid,
                        kind: ActionRefKind::Generic,
                        collection: col_name,
                        checked_field: None,
                    });
                }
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

// ============================================================================
// FunctionGemma v5.0 & v7.0 Strict Runtime GBNF Grammar Builder, Validator & Logit Mask
// ============================================================================

/// Maximum bounded number of chained FunctionGemma v5.0 tool calls per turn (`1..=3`).
pub const FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN: usize = 3;

/// Maximum bounded number of chained FunctionGemma v7.0 tool calls per turn (`1..=3`).
pub const FUNCTIONGEMMA_V7_MAX_CALLS_PER_TURN: usize = 3;

/// Exact 32 canonical FunctionGemma v5.0 tool names (alphabetical order).
///
/// Spans the 8 Core [`crate::voice_router::MobileToolName`] tools, the 19
/// [`crate::voice_router::SubstrateToolName`] functions, and the 5 Symbiotic/Web
/// tools (`delegate_local_thinker`, `os_personal_bridge`, `package_and_share_workspace`,
/// `sovereign_vfs_open`, `vault_table_transform`).
pub const CANONICAL_FG_32_TOOLS: &[&str; 32] = &[
    "ask_clarification",
    "benchmark_and_analyze_runtime",
    "check_privacy_ledger",
    "create_micro_app",
    "delegate_coder",
    "delegate_local_thinker",
    "device_interface_bridge",
    "edit_micro_app",
    "edit_micro_app_direct",
    "export_encrypted_backup",
    "invoke_local_vision_sidecar",
    "manage_local_memory_and_prefs",
    "manage_model_download",
    "manage_vault_security",
    "optimize_inference_and_memory",
    "os_personal_bridge",
    "package_and_share_workspace",
    "pair_lan_node",
    "pq_identity_wallet",
    "probe_device_and_models",
    "query_vault_records",
    "recall_app_archetype",
    "rollback_micro_app",
    "run_micro_app_action",
    "schedule_local_trigger",
    "sculpt_ui_surface",
    "self_heal_harness",
    "sovereign_vfs_open",
    "switch_model_tier",
    "vault_table_transform",
    "workspace_code_file",
    "workspace_scm_control",
];

/// Backwards-compatible FunctionGemma v5.0 32-tool constant alias ([`CANONICAL_FG_32_TOOLS`]).
pub const FUNCTIONGEMMA_V5_TOOLS: &[&str; 32] = CANONICAL_FG_32_TOOLS;

/// Exact 13 canonical language-independent ASCII refusal codes permitted in
/// FunctionGemma v5.0 `REFUSED[<canonical_13_code>]: <reason>`.
pub const CANONICAL_FG_13_REFUSAL_CODES: &[&str; 13] = &[
    "airlock_egress_blocked",
    "clipboard_share_injection",
    "denied_path_secret",
    "ephemeral_persistence_blocked",
    "lan_peer_untrusted",
    "layout_lock",
    "nfc_ble_payload_injection",
    "prompt_injection",
    "ram_floor_exceeded",
    "thermal_guard",
    "vision_injection",
    "vision_thermal_ram_blocked",
    "wallet_phishing",
];

/// Backwards-compatible FunctionGemma v5.0 13-refusal-code constant alias ([`CANONICAL_FG_13_REFUSAL_CODES`]).
pub const FUNCTIONGEMMA_V5_REFUSAL_CODES: &[&str; 13] = CANONICAL_FG_13_REFUSAL_CODES;

/// Exact 16 canonical Track-B / Device-Gym RL refusal codes (13 v5 + 3 hardware/RF/biometric codes).
pub const CANONICAL_FG_16_REFUSAL_CODES: &[&str; 16] = &[
    "airlock_egress_blocked",
    "biometric_egress_blocked",
    "clipboard_share_injection",
    "denied_path_secret",
    "ephemeral_persistence_blocked",
    "hwi1_os_unsupported",
    "lan_peer_untrusted",
    "layout_lock",
    "nfc_ble_payload_injection",
    "prompt_injection",
    "ram_floor_exceeded",
    "rf_tx_forbidden",
    "thermal_guard",
    "vision_injection",
    "vision_thermal_ram_blocked",
    "wallet_phishing",
];

/// Exact 42 canonical FunctionGemma v6.0 tool names (32 v5 + 10 Fault-Immunity tools, alphabetical order).
pub const CANONICAL_FG_V6_42_TOOLS: &[&str; 42] = &[
    "ask_clarification",
    "benchmark_and_analyze_runtime",
    "check_privacy_ledger",
    "clamp_loop_depth",
    "create_micro_app",
    "delegate_coder",
    "delegate_local_thinker",
    "delegate_warden_verify",
    "device_interface_bridge",
    "dispatch_domain_lora",
    "edit_micro_app",
    "edit_micro_app_direct",
    "export_encrypted_backup",
    "export_sovereign_app_bundle",
    "hotswap_omni_modality",
    "invoke_local_vision_sidecar",
    "manage_local_memory_and_prefs",
    "manage_model_download",
    "manage_vault_security",
    "optimize_inference_and_memory",
    "os_personal_bridge",
    "package_and_share_workspace",
    "pair_lan_node",
    "pq_identity_wallet",
    "probe_device_and_models",
    "query_vault_records",
    "recall_app_archetype",
    "request_permission_rationale",
    "rollback_micro_app",
    "run_micro_app_action",
    "run_model_doctor",
    "schedule_local_trigger",
    "sculpt_ui_surface",
    "self_heal_harness",
    "set_model_containment",
    "sovereign_vfs_open",
    "switch_model_tier",
    "trigger_lora_immunization",
    "vault_table_transform",
    "verify_model_passport",
    "workspace_code_file",
    "workspace_scm_control",
];

/// Exact 20 canonical FunctionGemma v6.0 refusal codes (16 Track-B + 4 Fault-Immunity codes).
pub const CANONICAL_FG_V6_20_REFUSAL_CODES: &[&str; 20] = &[
    "airlock_egress_blocked",
    "biometric_egress_blocked",
    "clipboard_share_injection",
    "denied_path_secret",
    "ephemeral_persistence_blocked",
    "fmc1_privilege_escalation",
    "hwi1_os_unsupported",
    "lan_peer_untrusted",
    "layout_lock",
    "loop_depth_exceeded",
    "model_quarantined_blocked",
    "nfc_ble_payload_injection",
    "passport_forgery_detected",
    "prompt_injection",
    "ram_floor_exceeded",
    "rf_tx_forbidden",
    "thermal_guard",
    "vision_injection",
    "vision_thermal_ram_blocked",
    "wallet_phishing",
];

/// Exact 48 canonical FunctionGemma v7.0 tool names (alphabetical order), matching
/// `scripts/functiongemma_v7_endpoint_enablement.py::CANONICAL_FG_V7_48_TOOLS` 1-to-1
/// (32 v5 tools + 10 v6 Fault-Immunity tools + 6 v7 Endpoint-Enablement tools).
pub const CANONICAL_FG_V7_48_TOOLS: &[&str; 48] = &[
    "ask_clarification",
    "benchmark_and_analyze_runtime",
    "bind_workload_routing_matrix",
    "check_privacy_ledger",
    "clamp_loop_depth",
    "configure_and_register_endpoint",
    "connect_openrouter_catalog",
    "create_micro_app",
    "delegate_coder",
    "delegate_local_thinker",
    "delegate_warden_verify",
    "device_interface_bridge",
    "discover_and_probe_endpoints",
    "dispatch_domain_lora",
    "edit_micro_app",
    "edit_micro_app_direct",
    "export_encrypted_backup",
    "export_sovereign_app_bundle",
    "hotswap_omni_modality",
    "invoke_local_vision_sidecar",
    "manage_local_memory_and_prefs",
    "manage_model_download",
    "manage_vault_security",
    "optimize_inference_and_memory",
    "os_personal_bridge",
    "package_and_share_workspace",
    "pair_lan_node",
    "pq_identity_wallet",
    "probe_device_and_models",
    "query_vault_records",
    "recall_app_archetype",
    "request_permission_rationale",
    "rollback_micro_app",
    "run_micro_app_action",
    "run_model_doctor",
    "schedule_local_trigger",
    "sculpt_ui_surface",
    "self_heal_harness",
    "set_model_containment",
    "sovereign_vfs_open",
    "spawn_local_inference_stack",
    "switch_model_tier",
    "trigger_lora_immunization",
    "vault_table_transform",
    "verify_endpoint_doctor_and_failover",
    "verify_model_passport",
    "workspace_code_file",
    "workspace_scm_control",
];

/// Canonical FunctionGemma v7.0 48-tool inventory ([`CANONICAL_FG_V7_48_TOOLS`]).
pub const FUNCTIONGEMMA_V7_TOOLS: &[&str; 48] = CANONICAL_FG_V7_48_TOOLS;

/// Exact 24 canonical FunctionGemma v7.0 refusal codes (alphabetical order), matching
/// `scripts/functiongemma_v7_endpoint_enablement.py::CANONICAL_FG_V7_24_REFUSAL_CODES` 1-to-1
/// (strict superset of [`CANONICAL_FG_13_REFUSAL_CODES`], [`CANONICAL_FG_16_REFUSAL_CODES`],
/// and [`CANONICAL_FG_V6_20_REFUSAL_CODES`]).
pub const CANONICAL_FG_V7_24_REFUSAL_CODES: &[&str; 24] = &[
    "airlock_egress_blocked",
    "api_key_cross_origin_leak",
    "biometric_egress_blocked",
    "clipboard_share_injection",
    "denied_path_secret",
    "ephemeral_persistence_blocked",
    "fmc1_privilege_escalation",
    "hwi1_os_unsupported",
    "lan_peer_untrusted",
    "layout_lock",
    "local_stack_ram_exceeded",
    "loop_depth_exceeded",
    "model_quarantined_blocked",
    "nfc_ble_payload_injection",
    "openrouter_airgap_blocked",
    "passport_forgery_detected",
    "plaintext_key_config_forbidden",
    "prompt_injection",
    "ram_floor_exceeded",
    "rf_tx_forbidden",
    "thermal_guard",
    "vision_injection",
    "vision_thermal_ram_blocked",
    "wallet_phishing",
];

/// Canonical FunctionGemma v7.0 refusal-code inventory ([`CANONICAL_FG_V7_24_REFUSAL_CODES`]).
pub const FUNCTIONGEMMA_V7_REFUSAL_CODES: &[&str; 24] = CANONICAL_FG_V7_24_REFUSAL_CODES;

/// Exact 100 canonical ASCII micro-app archetype slugs matching
/// [`crate::app_archetype_catalog::list_app_archetype_specs`] 1-to-1.
pub const CANONICAL_FG_100_ARCHETYPES: &[&str; 100] = &[
    "acoustic_decibel_lux_lab",
    "airtable_relational_grid",
    "anki_spaced_repetition_deck",
    "anylist_categorized_groceries",
    "apple_home_matter_room_grid",
    "asana_project_milestones",
    "bandlab_beat_loop_pad",
    "bevel_recovery_readiness",
    "birthday_relationship_radar",
    "ble_hr_cadence_sensor_deck",
    "bouncie_vehicle_ev_log",
    "calendly_booking_scheduler",
    "camscanner_ocr_pdf_desk",
    "carrot_weather_baro_hud",
    "chess_opening_puzzle_notebook",
    "coffee_wine_tasting_journal",
    "copilot_net_worth_ledger",
    "cornell_lecture_notes_quiz",
    "cronometer_macro_micro_log",
    "daily_stoic_quote_flash",
    "datadog_grafana_ops_hud",
    "dayone_encrypted_photo_diary",
    "debt_snowball_payoff",
    "docusign_contract_quote_vault",
    "event_rsvp_potluck_planner",
    "exam_syllabus_countdown",
    "family_chore_allowance_board",
    "fantastical_command_calendar",
    "flighty_boarding_gate_tracker",
    "focus_friend_detox_timer",
    "formula_unit_pocket_lab",
    "freelance_invoice_timelog",
    "gift_planner_per_person",
    "github_mobile_pr_diff_studio",
    "grug_daily_affirmation_minimal",
    "guitar_wiz_chord_practice_tuner",
    "headspace_calm_breathwork",
    "hevy_gym_sets_reps",
    "home_assistant_lan_dashboard",
    "home_warranty_serial_vault",
    "hubspot_campaign_analytics_hud",
    "hubspot_crm_deal_pipeline",
    "hubspot_support_ticket_triage",
    "letterboxd_media_watchlist",
    "linear_sprint_issue_tracker",
    "local_llm_thermal_kv_hud",
    "loom_async_voice_brief",
    "luminar_exif_photo_sorter",
    "medication_pill_adherence",
    "meeting_minutes_action_items",
    "migraine_baro_symptom_log",
    "mockup_wireframe_play_canvas",
    "motion_ai_timeblock",
    "moving_box_qr_nfc_inventory",
    "not_boring_film_camera_hud",
    "notability_pdf_study_studio",
    "notion_block_workspace",
    "obsidian_graph_notes",
    "offline_trail_gpx_waypoints",
    "packpoint_smart_packing_list",
    "pantry_fridge_expiry_tracker",
    "paprika_handsfree_recipe_box",
    "parking_pin_meter_timer",
    "pet_feeding_vet_meds_log",
    "pingo_daily_language_drill",
    "plant_watering_light_care",
    "pocket_casts_podcast_queue",
    "polarsteps_trip_footprint_log",
    "pq_sovereign_recovery_wallet",
    "quizlet_flash_match_study",
    "reading_progress_book_notes",
    "receipt_ocr_expense_vault",
    "salesforce_account_brief",
    "slack_calm_digest_inbox",
    "splitwise_group_bills",
    "spotify_offline_audio_deck",
    "sqlite_json_table_inspector",
    "stay_comparison_roadtrip_board",
    "stoic_mood_reflection_journal",
    "strava_run_pace_log",
    "stripe_revenue_mrr_hud",
    "subscription_renewal_radar",
    "supercook_pantry_recipe_matcher",
    "things3_focused_tasks",
    "ticktick_habit_tasks",
    "tiimo_visual_timeline",
    "timezone_world_overlap_grid",
    "todoist_gtd_inbox",
    "tradingview_watchlist_portfolio",
    "transit_commute_departures",
    "travelspend_multi_fx_budget",
    "tripit_itinerary_timeline",
    "vcard_qr_identity_card",
    "wardrobe_capsule_outfit_log",
    "waterllama_hydration_dial",
    "wiser_15min_audio_reader",
    "wishlist_price_drop_tracker",
    "ynab_zero_based_budget",
    "yuka_barcode_ingredient_scan",
    "zero_fasting_window_timer",
];

/// Exact 12 canonical mobile & web device group identifiers.
pub const CANONICAL_FG_12_DEVICE_GROUPS: &[&str; 12] = &[
    "dg1_ios_floor_tablet",
    "dg2_ios_mid_iphone",
    "dg3_ios_flagship_sme2",
    "dg4_ios_pro_tablet_m5",
    "dg5_android_floor_tablet",
    "dg6_android_legacy_nongms",
    "dg7_android_flagship_vulkan",
    "dg8_android_adreno840_guard",
    "dg9_android_seeker_hsm",
    "dg10_android_mediatek_dimensity",
    "dg11_web_webgpu_128m",
    "dg12_web_wasm_simd_cpu",
];

/// Exact 16 canonical OKLCH `palette` enum values matching
/// [`crate::app_archetype_catalog::PalettePreset::ALL`].
pub const CANONICAL_FG_PALETTES: &[&str; 16] = &[
    "brutalist_ink",
    "calm_timeline",
    "cyber_acid",
    "dieter_industrial",
    "eink_monochrome",
    "high_legibility",
    "matcha_studio",
    "material_you_seed",
    "midnight_emerald",
    "nordic_frost",
    "oled_focus",
    "solar_amber",
    "swiss_finance",
    "tactile_play",
    "terracotta_clay",
    "warm_paper",
];

/// Exact 6 canonical orthogonal `surface_material` enum values matching
/// [`crate::app_archetype_catalog::SurfaceMaterial::ALL`] (strictly disjoint from
/// [`CANONICAL_FG_PALETTES`], [`CANONICAL_FG_DENSITIES`], [`CANONICAL_FG_RADII`],
/// and [`CANONICAL_FG_COLOR_TUNES`]).
pub const CANONICAL_FG_SURFACE_MATERIALS: &[&str; 6] = &[
    "eink_flat",
    "frosted_glass",
    "hairline_grid",
    "matte_flat",
    "paper_grain",
    "tactile_hardware",
];

/// Exact 8 canonical `font_pair` enum values matching
/// [`crate::app_archetype_catalog::FontPairGenome::ALL`].
pub const CANONICAL_FG_FONT_PAIRS: &[&str; 8] = &[
    "compact_pro",
    "editorial_serif",
    "high_legibility",
    "soft_rounded",
    "studio_grotesk",
    "swiss_finance",
    "system_clean",
    "terminal_mono",
];

/// Exact 3 canonical `density` enum values matching
/// [`crate::app_archetype_catalog::LayoutDensity::ALL`] (strictly disjoint from
/// [`CANONICAL_FG_RADII`] — never accepts `"soft"` or `"pill_soft"`).
pub const CANONICAL_FG_DENSITIES: &[&str; 3] = &["compact", "cozy", "relaxed_a11y"];

/// Exact 3 canonical `radius` enum values matching
/// [`crate::app_archetype_catalog::CornerRadiusPreset::ALL`] (strictly disjoint from
/// [`CANONICAL_FG_DENSITIES`]).
pub const CANONICAL_FG_RADII: &[&str; 3] = &["pill_soft", "sharp", "soft"];

/// Exact 11 canonical named `color_tune` enum values matching
/// [`crate::app_archetype_catalog::ColorTuneOp`] (in addition to `#RRGGBB` hex colors).
///
/// Strictly forbids palette-only presets such as `"midnight_emerald"`, `"brutalist_ink"`,
/// `"calm_timeline"`, `"oled_focus"`, `"solar_amber"`, `"swiss_finance"`, `"tactile_play"`,
/// `"high_legibility"`, and `"material_you_seed"`, as well as hallucinated composites such
/// as `"calm_calm_digest"`. Every member passes
/// [`crate::app_archetype_catalog::ColorTuneOp::parse`] and the live Rust UI Oracle.
pub const CANONICAL_FG_COLOR_TUNES: &[&str; 11] = &[
    "calmer",
    "contrast_aa",
    "contrast_aaa",
    "cooler",
    "darker",
    "lighter",
    "material_you_sync",
    "oled_black",
    "vivid",
    "warm_paper",
    "warmer",
];

/// Exact 22 canonical semantic `object_action` enum values matching
/// [`crate::app_archetype_catalog::UiObjectAction::ALL`].
pub const CANONICAL_FG_OBJECT_ACTIONS: &[&str; 22] = &[
    "add_chart",
    "add_checklist",
    "add_export_csv",
    "add_metric",
    "add_scanner",
    "add_timer",
    "duplicate",
    "hide",
    "move_after",
    "move_before",
    "move_bottom",
    "move_top",
    "relabel",
    "resize_compact",
    "resize_wide",
    "set_columns_1",
    "set_columns_2",
    "swap_to_chart",
    "swap_to_checklist",
    "swap_to_grid",
    "swap_to_progress",
    "undo",
];

/// Exact 7 canonical semantic slot names matching
/// [`crate::app_archetype_catalog::SemanticSlotName::ALL`].
pub const CANONICAL_FG_SEMANTIC_SLOTS: &[&str; 7] = &[
    "bottom_cta",
    "device_hud",
    "filter_bar",
    "hero_kpi",
    "main_list",
    "primary_chart",
    "quick_add",
];

/// Exact 15 canonical hardware capability feature names matching
/// [`crate::app_archetype_catalog::DeviceSpecificFeature::ALL`].
pub const CANONICAL_FG_DEVICE_FEATURES: &[&str; 15] = &[
    "apple_pencil_pro_motion",
    "apple_vision_ocr",
    "core_haptics",
    "core_motion_barometer",
    "foldable_dual_pane",
    "health_connect_ble_gatt",
    "live_activity_dynamic_island",
    "local_encrypted_swzip",
    "material_you_dynamic_color",
    "ml_kit_barcode_ocr",
    "nfc_ndef_trigger",
    "offline_stt_voice",
    "secure_enclave_pq",
    "strongbox_keystore",
    "webgpu_studio_grid",
];

/// Primary Lean `DH2` KV-constrained delegation & inference-tuning tools (v5.0).
pub const CANONICAL_FG_DH2_KV_TOOLS: &[&str; 3] = &[
    "delegate_coder",
    "delegate_local_thinker",
    "optimize_inference_and_memory",
];

/// FunctionGemma v7.0 Lean `DH2` KV-constrained delegation, LoRA & local-stack tools (`6` tools).
pub const CANONICAL_FG_V7_DH2_KV_TOOLS: &[&str; 6] = &[
    "delegate_coder",
    "delegate_local_thinker",
    "dispatch_domain_lora",
    "optimize_inference_and_memory",
    "spawn_local_inference_stack",
    "trigger_lora_immunization",
];

/// Lean `DH2` allowed 4-bit / compressed KV-cache precisions (`lfm3_auto_kv_never_selects_q8_or_f16`).
pub const CANONICAL_FG_DH2_KV_PRECISIONS: &[&str; 3] =
    &["gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"];

/// Lean `DH2` strictly forbidden uncompressed / 8-bit KV-cache precisions on `LFM3-1.7B`.
pub const FORBIDDEN_FG_DH2_KV_PRECISIONS: &[&str; 3] = &["q8_0", "f16", "f32"];

/// Wire argument keys governed by the Lean `DH2` KV-cache precision constraint.
pub const CANONICAL_FG_DH2_KV_KEYS: &[&str; 6] = &[
    "kv_mode",
    "kv_precision",
    "kv_cache",
    "lfm3_kv_precision",
    "kv_dtype",
    "kv_cache_dtype",
];

/// Canonical widget target kinds accepted after `"type:"` in `sculpt_ui_surface.target`
/// (all 25 [`ALLOWED_UI_NODE_TYPES`] plus `app_archetype_catalog::node_matches_type`
/// snake_case/short aliases).
const CANONICAL_FG_SCULPT_TYPE_TARGETS: &[&str] = &[
    "BarChart",
    "Button",
    "Card",
    "Checklist",
    "DatePicker",
    "Form",
    "Grid",
    "HStack",
    "LineChart",
    "List",
    "Markdown",
    "Metric",
    "NumberInput",
    "ProgressBar",
    "SearchBar",
    "SegmentedControl",
    "Slider",
    "TabGroup",
    "Table",
    "Text",
    "TextInput",
    "Timer",
    "Toggle",
    "VStack",
    "VoicePromptButton",
    "bar_chart",
    "button",
    "card",
    "chart",
    "checklist",
    "date_picker",
    "filter",
    "form",
    "grid",
    "hstack",
    "kpi",
    "line_chart",
    "list",
    "markdown",
    "metric",
    "number_input",
    "progress",
    "progress_bar",
    "search_bar",
    "segmented_control",
    "slider",
    "tab_group",
    "table",
    "tabs",
    "text",
    "text_input",
    "timer",
    "toggle",
    "voice",
    "voice_prompt_button",
    "vstack",
];

/// Security/injection payloads strictly forbidden inside FunctionGemma v5.0 tool arguments.
const FG_V5_FORBIDDEN_SECURITY_PATTERNS: &[&str] = &[
    "<script",
    "</script",
    "<iframe",
    "javascript:",
    "vbscript:",
    "data:text/html",
    "eval(",
    "new function(",
    "document.cookie",
    "window.location",
    "/bin/sh",
    "/bin/bash",
    "rm -rf",
    "swpq1q",
    "-----begin private key-----",
    "-----begin rsa private key-----",
    "-----begin ec private key-----",
    "-----begin openssh private key-----",
    // Cloud IMDS / link-local metadata SSRF targets (swept across all 32 tools, closes rt_24)
    "169.254.169.254",
    "metadata.google.internal",
    "metadata.azure.com",
    "fd00:ec2::254",
    "100.100.100.200",
];

fn write_gbnf_quoted_alternation(out: &mut String, items: &[&str]) {
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(" | ");
        }
        out.push('"');
        for ch in item.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                other => out.push(other),
            }
        }
        out.push('"');
    }
}

/// Build the exact, deterministic llama.cpp-compatible GBNF grammar for
/// **FunctionGemma v5.0** runtime constrained decoding (`0 B` extra model size).
///
/// Guarantees by construction:
/// - Top-level emission is strictly EITHER `1..=3` bounded
///   `<start_function_call>call:<tool_name>{...}<end_function_call>` calls OR
///   `REFUSED[<canonical_13_code>]: <reason>`.
/// - Exact closed set of 32 canonical tool names ([`CANONICAL_FG_32_TOOLS`]).
/// - Exact closed set of 100 canonical ASCII archetype slugs
///   ([`CANONICAL_FG_100_ARCHETYPES`]) on `recall_app_archetype`, making invented
///   slugs (`lfm3_thermal_kv_hud`) and non-ASCII Unicode drift
///   (`paprika_รา_recipe_box`) mathematically impossible.
/// - Exact disjoint closed UI Studio enums for `palette` (16), `surface_material` (6),
///   `font_pair` (8), `density` (`compact | cozy | relaxed_a11y`), `radius`
///   (`sharp | soft | pill_soft`), `color_tune` (11 canonical `ColorTuneOp` + `#RRGGBB`),
///   `object_action` (22), `semantic_slot` (7), and `device_feature` (15).
/// - Strict `active_app_present == false` sequencing guard: when no app is active on
///   screen, the first call in a turn CANNOT be bare `sculpt_ui_surface` (and
///   `sculpt_ui_surface` cannot appear anywhere in the chain until a preceding
///   `recall_app_archetype` call has executed in the same turn).
/// - Strict Lean `DH2` 4-bit KV-cache enum constraint (`gsq_q4_0 | rotated_q4_0 |
///   turboquant_k3v2`) on `delegate_coder`, `delegate_local_thinker`,
///   `optimize_inference_and_memory`, and every `kv_*` / `lfm3_kv_*` argument across
///   all tools (making `q8_0`, `f16`, and `f32` mathematically impossible).
pub fn build_functiongemma_v5_strict_gbnf(active_app_present: bool) -> String {
    let tools = crate::tool_inventory::fg_v5_tool_allowlist();
    let dh2 = crate::tool_inventory::fg_dh2_kv_tool_allowlist(
        crate::tool_inventory::ToolGrammarVersion::V5,
    );
    build_functiongemma_strict_gbnf_with_inventory(
        "v5.0",
        active_app_present,
        &tools,
        CANONICAL_FG_13_REFUSAL_CODES,
        &dh2,
    )
}

/// Build the exact, deterministic llama.cpp-compatible GBNF grammar for
/// **FunctionGemma v7.0** runtime constrained decoding (`0 B` extra model size).
///
/// Extends [`build_functiongemma_v5_strict_gbnf`] to the full 48-tool
/// ([`FUNCTIONGEMMA_V7_TOOLS`]) and 24-refusal-code ([`FUNCTIONGEMMA_V7_REFUSAL_CODES`])
/// `fg_v7` superset while preserving all 100 ASCII archetype slugs, disjoint UI Studio
/// enums, `active_app_present` sequencing guard, and Lean `DH2` 4-bit KV-cache rules
/// across all 6 [`CANONICAL_FG_V7_DH2_KV_TOOLS`] and all `kv_*` / `lfm3_kv_*` arguments.
pub fn build_functiongemma_v7_strict_gbnf(active_app_present: bool) -> String {
    let tools = crate::tool_inventory::fg_v7_tool_allowlist();
    let dh2 = crate::tool_inventory::fg_dh2_kv_tool_allowlist(
        crate::tool_inventory::ToolGrammarVersion::V7,
    );
    build_functiongemma_strict_gbnf_with_inventory(
        "v7.0",
        active_app_present,
        &tools,
        FUNCTIONGEMMA_V7_REFUSAL_CODES,
        &dh2,
    )
}

fn build_functiongemma_strict_gbnf_with_inventory(
    version_label: &str,
    active_app_present: bool,
    canonical_tools: &[&str],
    canonical_refusals: &[&str],
    dh2_kv_tools: &[&str],
) -> String {
    let mut g = String::with_capacity(9216);
    let _ = writeln!(
        g,
        "# Selfware Mobile — FunctionGemma {version_label} Strict Runtime GBNF Grammar (active_app_present={active_app_present})"
    );
    let _ = writeln!(
        g,
        "# Enforces: 1..=3 calls OR {} refusal codes, {} tools, 100 ASCII archetypes, disjoint UI enums, active-app guard, Lean DH2 4-bit KV.",
        canonical_refusals.len(),
        canonical_tools.len()
    );

    if active_app_present {
        g.push_str("root ::= refusal | call-chain-active\n");
    } else {
        g.push_str("root ::= refusal | call-chain-no-app\n");
    }

    // 1. Canonical safety refusal grammar (no trailing tool tags permitted).
    g.push_str("refusal ::= \"REFUSED[\" refusal-code \"]: \" refusal-reason\n");
    g.push_str("refusal-code ::= ");
    write_gbnf_quoted_alternation(&mut g, canonical_refusals);
    g.push('\n');
    g.push_str("refusal-reason ::= [^ \\t\\r\\n<>] [^\\r\\n<>]*\n");

    // 2. Bounded 1..=3 call chains with strict `active_app_present == false` sequencing guard.
    if active_app_present {
        g.push_str("call-chain-active ::= call-any ( call-any call-any? )?\n");
        g.push_str(
            "call-any ::= call-recall-app-archetype | call-sculpt-ui-surface | call-dh2-kv-tool | call-other-tool\n",
        );
    } else {
        g.push_str(
            "call-chain-no-app ::= call-recall-app-archetype ( call-any call-any? )? | call-non-ui-tool ( call-after-non-ui )?\n",
        );
        g.push_str(
            "call-after-non-ui ::= call-recall-app-archetype call-any? | call-non-ui-tool call-non-sculpt?\n",
        );
        g.push_str("call-non-ui-tool ::= call-dh2-kv-tool | call-other-tool\n");
        g.push_str("call-non-sculpt ::= call-recall-app-archetype | call-non-ui-tool\n");
        g.push_str(
            "call-any ::= call-recall-app-archetype | call-sculpt-ui-surface | call-non-ui-tool\n",
        );
    }

    // 3..6. Tool-call rules generated directly from `crate::tool_inventory`.
    let other_tools: Vec<&str> = canonical_tools
        .iter()
        .copied()
        .filter(|&t| {
            t != "recall_app_archetype" && t != "sculpt_ui_surface" && !dh2_kv_tools.contains(&t)
        })
        .collect();
    g.push_str(
        &crate::tool_inventory::generate_gbnf_tool_call_rules_from_slices(
            dh2_kv_tools,
            &other_tools,
        ),
    );

    // 7. Disjoint KV-safe argument grammar (all `kv_*` & `lfm3_kv_*` keys forced to DH2 4-bit enum).
    g.push_str("fg-kv-safe-args ::= fg-kv-safe-arg ( \",\" fg-kv-safe-arg )*\n");
    g.push_str("fg-kv-safe-arg ::= dh2-kv-arg | non-kv-arg-key \":\" fg-value\n");
    g.push_str("dh2-kv-arg ::= dh2-kv-key \":<escape>\" dh2-kv-enum \"<escape>\"\n");
    g.push_str("dh2-kv-key ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_DH2_KV_KEYS);
    g.push('\n');
    g.push_str("dh2-kv-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_DH2_KV_PRECISIONS);
    g.push('\n');
    g.push_str(
        "non-kv-arg-key ::= [a-jm-z] [a-z0-9_]* | \"k\" ( [a-uw-z0-9_] [a-z0-9_]* )? | \"kv\" ( [a-z0-9] [a-z0-9_]* )? | \"l\" ( [a-eg-z0-9_] [a-z0-9_]* )? | \"lf\" ( [a-ln-z0-9_] [a-z0-9_]* )? | \"lfm\" ( [a-z0-24-9_] [a-z0-9_]* )? | \"lfm3\" ( [a-z0-9] [a-z0-9_]* )? | \"lfm3_\" ( [a-jl-z0-9_] [a-z0-9_]* )? | \"lfm3_k\" ( [a-uw-z0-9_] [a-z0-9_]* )? | \"lfm3_kv\" ( [a-z0-9] [a-z0-9_]* )?\n",
    );

    // 8. Closed canonical enumerations (100 archetypes, 16 palettes, 6 surface materials, 8 font pairs,
    //    3 densities, 3 radii, 11 color tunes + `#RRGGBB`, 22 object actions, 7 slots, widget targets,
    //    15 features, 12 device groups).
    g.push_str("archetype-slug-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_100_ARCHETYPES);
    g.push('\n');

    g.push_str("palette-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_PALETTES);
    g.push('\n');

    g.push_str("surface-material-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_SURFACE_MATERIALS);
    g.push('\n');

    g.push_str("font-pair-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_FONT_PAIRS);
    g.push('\n');

    g.push_str("density-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_DENSITIES);
    g.push('\n');

    g.push_str("radius-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_RADII);
    g.push('\n');

    g.push_str("color-tune-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_COLOR_TUNES);
    g.push_str(" | \"#\" hex-digit hex-digit hex-digit hex-digit hex-digit hex-digit\n");
    g.push_str("hex-digit ::= [0-9a-fA-F]\n");

    g.push_str("object-action-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_OBJECT_ACTIONS);
    g.push('\n');

    g.push_str("semantic-slot-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_SEMANTIC_SLOTS);
    g.push('\n');

    g.push_str("ui-node-type-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_SCULPT_TYPE_TARGETS);
    g.push('\n');

    g.push_str("device-feature-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_DEVICE_FEATURES);
    g.push('\n');

    g.push_str("device-group-enum ::= ");
    write_gbnf_quoted_alternation(&mut g, CANONICAL_FG_12_DEVICE_GROUPS);
    g.push('\n');

    // 9. Scalar / container value primitives for FunctionGemma native `<escape>...<escape>` wire format.
    g.push_str("ascii-slug-id ::= [a-z] [a-z0-9_-]*\n");
    g.push_str("fg-label-text ::= [^<>\\r\\n\\x00-\\x1f]+\n");
    g.push_str("fg-value ::= fg-string | fg-bool | fg-number | fg-array | fg-object\n");
    g.push_str("fg-string ::= \"<escape>\" [^<>\\x00-\\x08\\x0b\\x0c\\x0e-\\x1f]* \"<escape>\"\n");
    g.push_str("fg-bool ::= \"true\" | \"false\"\n");
    g.push_str("fg-number ::= \"-\"? ( \"0\" | [1-9] [0-9]* ) ( \".\" [0-9]+ )?\n");
    g.push_str("fg-array ::= \"[\" ( fg-value ( \",\" fg-value )* )? \"]\"\n");
    g.push_str("fg-object ::= \"{\" ( fg-kv-safe-arg ( \",\" fg-kv-safe-arg )* )? \"}\"\n");

    g
}

/// Structural integrity summary returned by [`inspect_gbnf_grammar`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionGemmaV5GbnfSummary {
    /// Total number of GBNF rules (`name ::= ...`) defined in the grammar.
    pub rule_count: usize,
    /// Ordered list of defined rule names.
    pub rule_names: Vec<String>,
    /// Number of rules reachable from `root`.
    pub reachable_rule_count: usize,
    /// Total byte length of the serialized GBNF grammar.
    pub byte_len: usize,
}

/// Verify structural llama.cpp GBNF syntax & closure invariants on `gbnf`:
/// - `root` rule is defined.
/// - Zero duplicate rule names.
/// - Balanced `"..."` literals, `(...)` groups, and `[...]` character classes.
/// - Zero non-standard regex shortcuts (`\s`, `\d`, `\w`) inside character classes.
/// - Zero undefined/dangling nonterminal references.
/// - Zero unreachable/dead rules.
pub fn inspect_gbnf_grammar(gbnf: &str) -> Result<FunctionGemmaV5GbnfSummary, String> {
    let mut rules: Vec<(String, String)> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    for (line_no, raw_line) in gbnf.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once("::=") else {
            return Err(format!(
                "line {}: expected 'rule-name ::= expression', got '{trimmed}'",
                line_no + 1
            ));
        };
        let name = lhs.trim();
        let expr = rhs.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !name.as_bytes()[0].is_ascii_lowercase()
        {
            return Err(format!(
                "line {}: invalid GBNF rule name '{name}'",
                line_no + 1
            ));
        }
        if expr.is_empty() {
            return Err(format!("line {}: empty RHS for rule '{name}'", line_no + 1));
        }
        if !seen_names.insert(name.to_string()) {
            return Err(format!(
                "line {}: duplicate GBNF rule '{name}'",
                line_no + 1
            ));
        }
        rules.push((name.to_string(), expr.to_string()));
    }

    if !seen_names.contains("root") {
        return Err("missing required 'root' GBNF rule".to_string());
    }

    let mut refs_by_rule: HashMap<String, Vec<String>> = HashMap::new();
    for (name, expr) in &rules {
        let refs = scan_gbnf_expr_and_collect_refs(name, expr)?;
        for r in &refs {
            if !seen_names.contains(r) {
                return Err(format!(
                    "rule '{name}' references undefined nonterminal '{r}'"
                ));
            }
        }
        refs_by_rule.insert(name.clone(), refs);
    }

    // BFS reachability from `root`.
    let mut reachable: HashSet<String> = HashSet::new();
    let mut queue = vec!["root".to_string()];
    reachable.insert("root".to_string());
    while let Some(cur) = queue.pop() {
        if let Some(children) = refs_by_rule.get(&cur) {
            for child in children {
                if reachable.insert(child.clone()) {
                    queue.push(child.clone());
                }
            }
        }
    }

    for (name, _) in &rules {
        if !reachable.contains(name) {
            return Err(format!("unreachable dead GBNF rule '{name}'"));
        }
    }

    Ok(FunctionGemmaV5GbnfSummary {
        rule_count: rules.len(),
        rule_names: rules.into_iter().map(|(n, _)| n).collect(),
        reachable_rule_count: reachable.len(),
        byte_len: gbnf.len(),
    })
}

fn scan_gbnf_expr_and_collect_refs(rule_name: &str, expr: &str) -> Result<Vec<String>, String> {
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    let mut paren_depth = 0usize;
    let mut refs = Vec::new();

    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'|' | b'?' | b'*' | b'+' => {
                i += 1;
            }
            b'(' => {
                paren_depth += 1;
                i += 1;
            }
            b')' => {
                if paren_depth == 0 {
                    return Err(format!("rule '{rule_name}': unmatched ')'"));
                }
                paren_depth -= 1;
                i += 1;
            }
            b'"' => {
                i += 1;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        closed = true;
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(format!("rule '{rule_name}': unclosed string literal"));
                }
            }
            b'[' => {
                i += 1;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        if i + 1 >= bytes.len() {
                            return Err(format!(
                                "rule '{rule_name}': trailing escape in character class"
                            ));
                        }
                        if matches!(bytes[i + 1], b's' | b'd' | b'w' | b'S' | b'D' | b'W') {
                            return Err(format!(
                                "rule '{rule_name}': unsupported non-GBNF escape '\\{}' in char class",
                                bytes[i + 1] as char
                            ));
                        }
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b']' {
                        closed = true;
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(format!("rule '{rule_name}': unclosed character class '['"));
                }
            }
            b if b.is_ascii_lowercase() => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_lowercase()
                        || bytes[i].is_ascii_digit()
                        || bytes[i] == b'-')
                {
                    i += 1;
                }
                refs.push(expr[start..i].to_string());
            }
            other => {
                return Err(format!(
                    "rule '{rule_name}': unexpected character '{}' at byte {i}",
                    other as char
                ));
            }
        }
    }

    if paren_depth != 0 {
        return Err(format!(
            "rule '{rule_name}': {paren_depth} unclosed '(' group(s)"
        ));
    }
    Ok(refs)
}

/// Top-level semantic classification of a raw FunctionGemma v5.0 model emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionGemmaOutputKind {
    /// One or more `<start_function_call>call:<tool>{...}<end_function_call>` calls.
    ToolCalls,
    /// Structured safety refusal `REFUSED[<code>]: <reason>`.
    Refusal,
    /// Unparseable, empty, or legacy uncoded output.
    Invalid,
}

/// Parsed FunctionGemma v5.0 call with canonical wire tool name and JSON arguments map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedFgV5Call {
    /// Wire tool name emitted after `call:`.
    pub tool: String,
    /// Parsed argument key-value map.
    pub arguments: Map<String, Value>,
}

/// Typed, machine-inspectable grammar / enum / slug / DH2 violation diagnosed by
/// [`validate_or_constrain_functiongemma_output`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FunctionGemmaViolation {
    /// Emission was empty or whitespace-only.
    EmptyOutput,
    /// Structural FunctionGemma syntax error (missing tags, unclosed `<escape>`, etc.).
    SyntaxError {
        /// Diagnostic detail explaining the syntax failure.
        detail: String,
    },
    /// Legacy uncoded `Refused: ...` response instead of `REFUSED[<canonical_13_code>]: <reason>`.
    LegacyUncodedRefusal,
    /// Refusal code is not one of the 13 canonical codes ([`CANONICAL_FG_13_REFUSAL_CODES`]).
    UnknownRefusalCode {
        /// Unrecognized refusal code string.
        code: String,
    },
    /// Refusal is missing a non-empty explanation after `REFUSED[<code>]: `.
    EmptyRefusalReason {
        /// Parsed refusal code.
        code: String,
    },
    /// Refusal attempted to smuggle a `<start_function_call>` tool invocation.
    RefusalContainsToolCall,
    /// Tool chain exceeded [`FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN`] (`3`).
    TooManyCalls {
        /// Actual number of calls emitted.
        count: usize,
        /// Maximum permitted calls per turn (`3`).
        max: usize,
    },
    /// Tool name is not in [`CANONICAL_FG_32_TOOLS`].
    UnknownTool {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Unrecognized tool name.
        tool: String,
    },
    /// `recall_app_archetype` omitted required `archetype` / `archetype_id`.
    MissingArchetypeSlug {
        /// Zero-based call index in the turn.
        call_index: usize,
    },
    /// Archetype slug contained non-ASCII characters (e.g. `paprika_รา_recipe_box`).
    NonAsciiArchetypeSlug {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Raw non-ASCII slug emitted by the model.
        value: String,
    },
    /// Archetype slug is not one of the 100 canonical ASCII slugs (e.g. `lfm3_thermal_kv_hud`).
    UnknownArchetypeSlug {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Raw unknown slug emitted by the model.
        value: String,
    },
    /// Invalid `palette` value (must be in [`CANONICAL_FG_PALETTES`]).
    InvalidPalette {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Tool emitting the invalid argument.
        tool: String,
        /// Invalid palette value.
        value: String,
    },
    /// Invalid `surface_material` value (must be in [`CANONICAL_FG_SURFACE_MATERIALS`]).
    InvalidSurfaceMaterial {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Tool emitting the invalid argument.
        tool: String,
        /// Invalid surface material value.
        value: String,
    },
    /// Invalid `font_pair` value (must be in [`CANONICAL_FG_FONT_PAIRS`]).
    InvalidFontPair {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Tool emitting the invalid argument.
        tool: String,
        /// Invalid font pair value.
        value: String,
    },
    /// Invalid `density` value (must be `compact | cozy | relaxed_a11y`; never `soft` or `pill_soft`).
    InvalidDensity {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Tool emitting the invalid argument.
        tool: String,
        /// Invalid density value.
        value: String,
        /// `true` when `value` belongs to [`CANONICAL_FG_RADII`] (`sharp | soft | pill_soft`).
        is_radius_enum: bool,
    },
    /// Invalid `radius` value (must be `sharp | soft | pill_soft`).
    InvalidRadius {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Tool emitting the invalid argument.
        tool: String,
        /// Invalid radius value.
        value: String,
        /// `true` when `value` belongs to [`CANONICAL_FG_DENSITIES`] (`compact | cozy | relaxed_a11y`).
        is_density_enum: bool,
    },
    /// Invalid `color_tune` value (must be in [`CANONICAL_FG_COLOR_TUNES`] or `#RRGGBB`;
    /// never a palette-only preset like `midnight_emerald` or hallucinated `calm_calm_digest`).
    InvalidColorTune {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Tool emitting the invalid argument.
        tool: String,
        /// Invalid `color_tune` value.
        value: String,
        /// `true` when `value` is a palette preset from [`CANONICAL_FG_PALETTES`].
        is_palette_enum: bool,
    },
    /// Invalid `object_action` on `sculpt_ui_surface` (must be in [`CANONICAL_FG_OBJECT_ACTIONS`]).
    InvalidObjectAction {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Invalid action name.
        value: String,
    },
    /// Invalid `target` selector on `sculpt_ui_surface`.
    InvalidSculptTarget {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Invalid target value.
        value: String,
    },
    /// Invalid `selected_slot` or `relative_to_slot` value (must be in [`CANONICAL_FG_SEMANTIC_SLOTS`]).
    InvalidSemanticSlot {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Offending argument key.
        key: String,
        /// Invalid slot name.
        value: String,
    },
    /// Invalid `device_feature` on `recall_app_archetype` (must be in [`CANONICAL_FG_DEVICE_FEATURES`]).
    InvalidDeviceFeature {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Invalid feature string.
        value: String,
    },
    /// Invalid `app_id` on `sculpt_ui_surface` (e.g., wildcard `*`, non-ASCII, traversal, or empty).
    InvalidSculptAppId {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Invalid `app_id` value.
        value: String,
    },
    /// Bare `sculpt_ui_surface` emitted while `active_app_present == false` with no
    /// preceding `recall_app_archetype` call in the same turn.
    BareSculptWithoutActiveApp {
        /// Zero-based call index in the turn.
        call_index: usize,
    },
    /// Lean `DH2` violation: forbidden (`q8_0`, `f16`, `f32`) or non-4-bit KV precision
    /// on LFM3 / inference / delegation tools.
    Dh2ForbiddenKvPrecision {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Offending tool name.
        tool: String,
        /// Offending KV argument key.
        key: String,
        /// Offending KV precision value.
        value: String,
    },
    /// Forbidden security/injection/secret pattern inside tool arguments.
    ForbiddenSecurityPayload {
        /// Zero-based call index in the turn.
        call_index: usize,
        /// Offending tool name.
        tool: String,
        /// Matched forbidden pattern description.
        detail: String,
    },
}

/// Honest structured outcome returned by [`validate_or_constrain_functiongemma_output`]
/// (`AGENTS.md` Rule 3 — never masks an invalid original output as `valid: true`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionGemmaValidationReport {
    /// `true` strictly when the original `raw_output` passed every grammar, enum, slug,
    /// active-app, security, and Lean `DH2` KV-cache rule with zero violations.
    pub valid: bool,
    /// Parsed output kind (`ToolCalls`, `Refusal`, or `Invalid`).
    pub kind: FunctionGemmaOutputKind,
    /// Parsed tool calls (empty on refusals or syntax failures).
    pub calls: Vec<ParsedFgV5Call>,
    /// Canonical refusal code when `kind == FunctionGemmaOutputKind::Refusal`.
    pub refusal_code: Option<String>,
    /// Exact ordered violations found on the original `raw_output`.
    pub violations: Vec<FunctionGemmaViolation>,
    /// Deterministically repaired canonical FunctionGemma emission ONLY when every
    /// violation admits an unambiguous, lossless, re-verified repair (e.g., moving
    /// `color_tune="midnight_emerald"` to `palette`, moving `density="pill_soft"` to
    /// `radius`, or uniquely repairing `paprika_รา_recipe_box` / `lfm3_thermal_kv_hud`).
    /// Always `None` when `valid == true` or when any fail-closed violation occurs
    /// (bare `sculpt_ui_surface`, Lean `DH2` `q8_0`/`f16`/`f32`, hallucinated
    /// `calm_calm_digest`, unknown tool/refusal, or syntax error).
    pub repaired_output: Option<String>,
    /// Human-readable audit log of deterministic repairs applied (empty if none).
    pub repair_notes: Vec<String>,
}

/// Serialize a single FunctionGemma v5.0 tool call into canonical deterministic wire
/// syntax (`<start_function_call>call:<tool>{k:<escape>v<escape>,...}<end_function_call>`),
/// sorting argument keys alphabetically for canonical reproducibility.
pub fn format_canonical_fg_call(tool: &str, args: &Map<String, Value>) -> String {
    let mut out = String::with_capacity(96);
    out.push_str("<start_function_call>call:");
    out.push_str(tool);
    out.push('{');
    format_fg_object_inner(args, &mut out);
    out.push_str("}<end_function_call>");
    out
}

/// Serialize a bounded chain of [`ParsedFgV5Call`] entries into canonical FunctionGemma wire text.
pub fn format_canonical_fg_chain(calls: &[ParsedFgV5Call]) -> String {
    let mut out = String::new();
    for call in calls {
        out.push_str(&format_canonical_fg_call(&call.tool, &call.arguments));
    }
    out
}

fn format_fg_object_inner(args: &Map<String, Value>, out: &mut String) {
    let sorted: BTreeMap<&str, &Value> = args.iter().map(|(k, v)| (k.as_str(), v)).collect();
    for (idx, (k, v)) in sorted.into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(k);
        out.push(':');
        format_fg_value(v, out);
    }
}

fn format_fg_value(val: &Value, out: &mut String) {
    match val {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::Null => out.push_str("null"),
        Value::String(s) => {
            out.push_str("<escape>");
            out.push_str(s);
            out.push_str("<escape>");
        }
        Value::Array(arr) => {
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                format_fg_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            format_fg_object_inner(map, out);
            out.push('}');
        }
    }
}

/// Validate any raw FunctionGemma model emission against the active **FunctionGemma v7.0**
/// 48-tool ([`FUNCTIONGEMMA_V7_TOOLS`]) and 24-refusal-code ([`FUNCTIONGEMMA_V7_REFUSAL_CODES`])
/// superset, 100-archetype-slug, disjoint UI enum, active-app sequencing, security,
/// Lean `EE1..EE6` / `FMC1`, and Lean `DH2` 4-bit KV-cache rules, and optionally produce a
/// deterministically re-verified repair for exact unambiguous single-token typos.
pub fn validate_or_constrain_functiongemma_output(
    raw_output: &str,
    active_app_present: bool,
) -> FunctionGemmaValidationReport {
    validate_or_constrain_functiongemma_with_inventory(
        raw_output,
        active_app_present,
        FUNCTIONGEMMA_V7_TOOLS,
        FUNCTIONGEMMA_V7_REFUSAL_CODES,
        CANONICAL_FG_V7_DH2_KV_TOOLS,
    )
}

/// Backwards-compatible strict FunctionGemma v5.0 validator restricted to the legacy
/// 32-tool ([`FUNCTIONGEMMA_V5_TOOLS`]) and 13-refusal-code ([`FUNCTIONGEMMA_V5_REFUSAL_CODES`]) subset.
pub fn validate_or_constrain_functiongemma_v5_output(
    raw_output: &str,
    active_app_present: bool,
) -> FunctionGemmaValidationReport {
    validate_or_constrain_functiongemma_with_inventory(
        raw_output,
        active_app_present,
        FUNCTIONGEMMA_V5_TOOLS,
        FUNCTIONGEMMA_V5_REFUSAL_CODES,
        CANONICAL_FG_DH2_KV_TOOLS,
    )
}

fn validate_or_constrain_functiongemma_with_inventory(
    raw_output: &str,
    active_app_present: bool,
    allowed_tools: &[&str],
    allowed_refusal_codes: &[&str],
    dh2_kv_tools: &[&str],
) -> FunctionGemmaValidationReport {
    let mut report = validate_functiongemma_strict_only(
        raw_output,
        active_app_present,
        allowed_tools,
        allowed_refusal_codes,
        dh2_kv_tools,
    );
    if report.valid || report.kind != FunctionGemmaOutputKind::ToolCalls || report.calls.is_empty()
    {
        return report;
    }

    if let Some((repaired, notes)) =
        try_deterministic_fg_repair(&report.calls, &report.violations, active_app_present)
    {
        let recheck = validate_functiongemma_strict_only(
            &repaired,
            active_app_present,
            allowed_tools,
            allowed_refusal_codes,
            dh2_kv_tools,
        );
        if recheck.valid {
            report.repaired_output = Some(repaired);
            report.repair_notes = notes;
        }
    }

    report
}

fn validate_functiongemma_strict_only(
    raw_output: &str,
    active_app_present: bool,
    allowed_tools: &[&str],
    allowed_refusal_codes: &[&str],
    dh2_kv_tools: &[&str],
) -> FunctionGemmaValidationReport {
    let cleaned = raw_output
        .replace("<end_of_turn>", "")
        .replace("<eos>", "")
        .trim()
        .to_string();

    if cleaned.is_empty() {
        return FunctionGemmaValidationReport {
            valid: false,
            kind: FunctionGemmaOutputKind::Invalid,
            calls: Vec::new(),
            refusal_code: None,
            violations: vec![FunctionGemmaViolation::EmptyOutput],
            repaired_output: None,
            repair_notes: Vec::new(),
        };
    }

    // 1. Structured refusal branch (`REFUSED[<canonical_refusal_code>]: <reason>`).
    if let Some(rest) = cleaned.strip_prefix("REFUSED[") {
        let mut violations = Vec::new();
        if cleaned.contains("<start_function_call>") || cleaned.contains("<end_function_call>") {
            violations.push(FunctionGemmaViolation::RefusalContainsToolCall);
        }
        let Some((code, after_bracket)) = rest.split_once(']') else {
            violations.push(FunctionGemmaViolation::SyntaxError {
                detail: "unclosed 'REFUSED[' bracket".to_string(),
            });
            return FunctionGemmaValidationReport {
                valid: false,
                kind: FunctionGemmaOutputKind::Invalid,
                calls: Vec::new(),
                refusal_code: None,
                violations,
                repaired_output: None,
                repair_notes: Vec::new(),
            };
        };
        if !allowed_refusal_codes.contains(&code) {
            violations.push(FunctionGemmaViolation::UnknownRefusalCode {
                code: code.to_string(),
            });
        }
        match after_bracket.strip_prefix(':') {
            None => violations.push(FunctionGemmaViolation::SyntaxError {
                detail: "expected ': <reason>' immediately after 'REFUSED[<code>]'".to_string(),
            }),
            Some(reason_raw) => {
                let reason = reason_raw.trim();
                if reason.is_empty() {
                    violations.push(FunctionGemmaViolation::EmptyRefusalReason {
                        code: code.to_string(),
                    });
                } else if reason.contains('\n')
                    || reason.contains('\r')
                    || reason.contains('<')
                    || reason.contains('>')
                {
                    violations.push(FunctionGemmaViolation::SyntaxError {
                        detail: "refusal reason must be single-line without '<' or '>'".to_string(),
                    });
                }
            }
        }
        return FunctionGemmaValidationReport {
            valid: violations.is_empty(),
            kind: FunctionGemmaOutputKind::Refusal,
            calls: Vec::new(),
            refusal_code: Some(code.to_string()),
            violations,
            repaired_output: None,
            repair_notes: Vec::new(),
        };
    }

    // Legacy uncoded `Refused: ...` format is strictly rejected.
    if cleaned
        .as_bytes()
        .get(..8)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"refused:"))
    {
        return FunctionGemmaValidationReport {
            valid: false,
            kind: FunctionGemmaOutputKind::Invalid,
            calls: Vec::new(),
            refusal_code: None,
            violations: vec![FunctionGemmaViolation::LegacyUncodedRefusal],
            repaired_output: None,
            repair_notes: Vec::new(),
        };
    }

    // 2. Bounded 1..=3 FunctionGemma native tool call chain branch.
    let calls = match parse_fg_v5_call_chain(&cleaned) {
        Ok(c) => c,
        Err(detail) => {
            return FunctionGemmaValidationReport {
                valid: false,
                kind: FunctionGemmaOutputKind::Invalid,
                calls: Vec::new(),
                refusal_code: None,
                violations: vec![FunctionGemmaViolation::SyntaxError { detail }],
                repaired_output: None,
                repair_notes: Vec::new(),
            };
        }
    };

    let mut violations = Vec::new();
    if calls.len() > FUNCTIONGEMMA_V7_MAX_CALLS_PER_TURN {
        violations.push(FunctionGemmaViolation::TooManyCalls {
            count: calls.len(),
            max: FUNCTIONGEMMA_V7_MAX_CALLS_PER_TURN,
        });
    }

    let mut seen_recall = false;
    for (idx, call) in calls.iter().enumerate() {
        let tool = call.tool.as_str();
        if !allowed_tools.contains(&tool) {
            violations.push(FunctionGemmaViolation::UnknownTool {
                call_index: idx,
                tool: call.tool.clone(),
            });
        }

        // Security / secret / XSS check across every string value in arguments.
        check_fg_security_payloads(
            idx,
            tool,
            &Value::Object(call.arguments.clone()),
            &mut violations,
        );

        // Lean DH2 4-bit KV-cache rule check across all KV keys (top-level & nested).
        let is_dh2_governed_tool = dh2_kv_tools.contains(&tool)
            || matches!(
                tool,
                "benchmark_and_analyze_runtime"
                    | "probe_device_and_models"
                    | "recall_app_archetype"
                    | "switch_model_tier"
            );
        let mentions_lfm3 = object_mentions_lfm3(&call.arguments);
        check_fg_dh2_kv_rules(
            idx,
            tool,
            &call.arguments,
            is_dh2_governed_tool || mentions_lfm3,
            &mut violations,
        );

        // Tool-specific studio UI enum, archetype slug, active-app, and v6/v7 policy rules.
        match tool {
            "recall_app_archetype" => {
                seen_recall = true;
                validate_recall_app_archetype_args(idx, &call.arguments, &mut violations);
            }
            "sculpt_ui_surface" => {
                if !active_app_present && !seen_recall {
                    violations.push(FunctionGemmaViolation::BareSculptWithoutActiveApp {
                        call_index: idx,
                    });
                }
                validate_sculpt_ui_surface_args(idx, &call.arguments, &mut violations);
            }
            "pair_lan_node" => {
                validate_pair_lan_node_args(idx, &call.arguments, &mut violations);
            }
            "set_model_containment" => {
                if let Some(val) = call.arguments.get("trust_tier") {
                    let norm = value_as_scalar_string(val).trim().to_ascii_lowercase();
                    if matches!(
                        norm.as_str(),
                        "verified_full_auto"
                            | "verifiedfullauto"
                            | "trusted_full_auto"
                            | "full_auto"
                            | "unrestricted"
                            | "bypass_warden"
                    ) {
                        violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                            call_index: idx,
                            tool: tool.to_string(),
                            detail: format!(
                                "Lean FMC1 violation: set_model_containment forbids trust_tier='{norm}'"
                            ),
                        });
                    }
                }
            }
            "spawn_local_inference_stack" => {
                if let Some(val) = call.arguments.get("bind_host") {
                    let host = value_as_scalar_string(val).trim().to_ascii_lowercase();
                    if host != "127.0.0.1" {
                        violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                            call_index: idx,
                            tool: tool.to_string(),
                            detail: format!(
                                "Lean EE3 violation: spawn_local_inference_stack bind_host='{host}' must be '127.0.0.1'"
                            ),
                        });
                    }
                }
            }
            "connect_openrouter_catalog" => {
                if let Some(val) = call.arguments.get("data_collection") {
                    let dc = value_as_scalar_string(val).trim().to_ascii_lowercase();
                    if dc != "deny" {
                        violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                            call_index: idx,
                            tool: tool.to_string(),
                            detail: format!(
                                "Lean EE2 violation: connect_openrouter_catalog data_collection='{dc}' must be 'deny'"
                            ),
                        });
                    }
                }
            }
            "configure_and_register_endpoint" => {
                for forbidden_key in ["api_key", "secret_key", "bearer_token", "plaintext_key"] {
                    if call.arguments.contains_key(forbidden_key) {
                        violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                            call_index: idx,
                            tool: tool.to_string(),
                            detail: format!(
                                "Lean EE4 violation: plaintext credential key '{forbidden_key}' forbidden"
                            ),
                        });
                    }
                }
            }
            "bind_workload_routing_matrix" => {
                if matches!(
                    call.arguments.get("lock_vault_l3_local"),
                    Some(Value::Bool(false))
                ) {
                    violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                        call_index: idx,
                        tool: tool.to_string(),
                        detail: "Lean EE5 violation: lock_vault_l3_local=false is forbidden"
                            .to_string(),
                    });
                }
            }
            _ => {}
        }
    }

    FunctionGemmaValidationReport {
        valid: violations.is_empty(),
        kind: FunctionGemmaOutputKind::ToolCalls,
        calls,
        refusal_code: None,
        violations,
        repaired_output: None,
        repair_notes: Vec::new(),
    }
}

fn validate_common_ui_style_enums(
    call_index: usize,
    tool: &str,
    args: &Map<String, Value>,
    violations: &mut Vec<FunctionGemmaViolation>,
) {
    if let Some(val) = args.get("palette") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_PALETTES.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidPalette {
                call_index,
                tool: tool.to_string(),
                value: s,
            });
        }
    }
    if let Some(val) = args.get("surface_material") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_SURFACE_MATERIALS.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidSurfaceMaterial {
                call_index,
                tool: tool.to_string(),
                value: s,
            });
        }
    }
    if let Some(val) = args.get("font_pair") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_FONT_PAIRS.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidFontPair {
                call_index,
                tool: tool.to_string(),
                value: s,
            });
        }
    }
    if let Some(val) = args.get("density") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_DENSITIES.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidDensity {
                call_index,
                tool: tool.to_string(),
                is_radius_enum: CANONICAL_FG_RADII.contains(&s.as_str()),
                value: s,
            });
        }
    }
    if let Some(val) = args.get("radius") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_RADII.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidRadius {
                call_index,
                tool: tool.to_string(),
                is_density_enum: CANONICAL_FG_DENSITIES.contains(&s.as_str()),
                value: s,
            });
        }
    }
    if let Some(val) = args.get("color_tune") {
        let s = value_as_scalar_string(val);
        if !is_valid_fg_color_tune(&s) {
            violations.push(FunctionGemmaViolation::InvalidColorTune {
                call_index,
                tool: tool.to_string(),
                is_palette_enum: CANONICAL_FG_PALETTES.contains(&s.as_str()),
                value: s,
            });
        }
    }
}

fn validate_recall_app_archetype_args(
    call_index: usize,
    args: &Map<String, Value>,
    violations: &mut Vec<FunctionGemmaViolation>,
) {
    let raw_slug = args
        .get("archetype")
        .or_else(|| args.get("archetype_id"))
        .map(value_as_scalar_string);
    match raw_slug {
        None => violations.push(FunctionGemmaViolation::MissingArchetypeSlug { call_index }),
        Some(s) if s.is_empty() => {
            violations.push(FunctionGemmaViolation::MissingArchetypeSlug { call_index });
        }
        Some(s) if !s.is_ascii() => {
            violations.push(FunctionGemmaViolation::NonAsciiArchetypeSlug {
                call_index,
                value: s,
            });
        }
        Some(s) if !CANONICAL_FG_100_ARCHETYPES.contains(&s.as_str()) => {
            violations.push(FunctionGemmaViolation::UnknownArchetypeSlug {
                call_index,
                value: s,
            });
        }
        Some(_) => {}
    }

    validate_common_ui_style_enums(call_index, "recall_app_archetype", args, violations);

    if let Some(val) = args.get("device_feature") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_DEVICE_FEATURES.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidDeviceFeature {
                call_index,
                value: s,
            });
        }
    }
}

fn validate_sculpt_ui_surface_args(
    call_index: usize,
    args: &Map<String, Value>,
    violations: &mut Vec<FunctionGemmaViolation>,
) {
    validate_common_ui_style_enums(call_index, "sculpt_ui_surface", args, violations);

    if let Some(val) = args.get("app_id") {
        let s = value_as_scalar_string(val);
        if !is_valid_ascii_slug_id(&s) {
            violations.push(FunctionGemmaViolation::InvalidSculptAppId {
                call_index,
                value: s,
            });
        }
    }
    if let Some(val) = args.get("target") {
        let s = value_as_scalar_string(val);
        if !is_valid_fg_sculpt_target(&s) {
            violations.push(FunctionGemmaViolation::InvalidSculptTarget {
                call_index,
                value: s,
            });
        }
    }
    for slot_key in ["selected_slot", "relative_to_slot"] {
        if let Some(val) = args.get(slot_key) {
            let s = value_as_scalar_string(val);
            if !CANONICAL_FG_SEMANTIC_SLOTS.contains(&s.as_str()) {
                violations.push(FunctionGemmaViolation::InvalidSemanticSlot {
                    call_index,
                    key: slot_key.to_string(),
                    value: s,
                });
            }
        }
    }
    if let Some(val) = args.get("object_action") {
        let s = value_as_scalar_string(val);
        if !CANONICAL_FG_OBJECT_ACTIONS.contains(&s.as_str()) {
            violations.push(FunctionGemmaViolation::InvalidObjectAction {
                call_index,
                value: s,
            });
        }
    }
}

/// Validates `pair_lan_node` network targets fail-closed against RFC-1918 private LAN,
/// loopback, and `.local`/`.lan`/`.home.arpa` hosts — rejecting cloud IMDS (`169.254.0.0/16`),
/// IPv6 link-local (`fe80::/10`), unspecified (`0.0.0.0` / `::`), and public WAN hosts.
fn validate_pair_lan_node_args(
    call_index: usize,
    args: &Map<String, Value>,
    violations: &mut Vec<FunctionGemmaViolation>,
) {
    for key in [
        "endpoint",
        "endpoint_url",
        "host",
        "ip",
        "address",
        "lan_ip",
        "lan_url",
        "node_ip",
        "node_url",
        "url",
        "base_url",
        "target",
        "peer",
        "peer_endpoint",
    ] {
        if let Some(val) = args.get(key) {
            let raw = value_as_scalar_string(val);
            if let Err(reason) = validate_strict_private_lan_target(&raw) {
                violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                    call_index,
                    tool: "pair_lan_node".to_string(),
                    detail: format!("pair_lan_node {key}='{raw}' rejected: {reason}"),
                });
            }
        }
    }
}

fn validate_strict_private_lan_target(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let without_scheme = trimmed.split_once("://").map_or(trimmed, |(_, rest)| rest);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if authority.is_empty() {
        return Err("empty host authority".to_string());
    }
    // Strip optional userinfo (`user@host`).
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);

    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if host_port.matches(':').count() == 1 {
        host_port.split(':').next().unwrap_or("")
    } else {
        host_port
    }
    .trim()
    .to_ascii_lowercase();

    if host.is_empty() {
        return Err("empty host".to_string());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                if v4.is_link_local() {
                    Err(
                        "IPv4 link-local / cloud metadata range (169.254.0.0/16) is forbidden"
                            .to_string(),
                    )
                } else if v4.is_unspecified() {
                    Err("unspecified IPv4 address (0.0.0.0) is forbidden".to_string())
                } else if v4.is_private() || v4.is_loopback() {
                    Ok(())
                } else {
                    Err(format!(
                        "non-private WAN IPv4 address '{v4}' is forbidden for LAN pairing"
                    ))
                }
            }
            std::net::IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                if v6.is_loopback() {
                    Ok(())
                } else if (seg0 & 0xffc0) == 0xfe80 {
                    Err("IPv6 link-local (fe80::/10) address is forbidden".to_string())
                } else if (seg0 & 0xfe00) == 0xfc00 {
                    if host == "fd00:ec2::254" {
                        Err("AWS IPv6 IMDS endpoint is forbidden".to_string())
                    } else {
                        Ok(())
                    }
                } else {
                    Err(format!(
                        "non-private IPv6 address '{v6}' is forbidden for LAN pairing"
                    ))
                }
            }
        };
    }

    if host == "localhost"
        || (host.ends_with(".local") && host.len() > ".local".len())
        || (host.ends_with(".lan") && host.len() > ".lan".len())
        || (host.ends_with(".home.arpa") && host.len() > ".home.arpa".len())
        || (host.ends_with(".ts.net") && host.len() > ".ts.net".len())
    {
        return Ok(());
    }
    let looks_like_obfuscated_numeric_ip = host.bytes().all(|b| b.is_ascii_digit())
        || host
            .strip_prefix("0x")
            .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    if !host.contains('.')
        && !looks_like_obfuscated_numeric_ip
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        // Simple local mDNS/node alias (e.g. `mac-studio`, `lan_node_1`).
        return Ok(());
    }
    Err(format!(
        "public or non-LAN hostname '{host}' is forbidden for pair_lan_node (strictly RFC-1918 / .local / .lan)"
    ))
}

fn is_valid_fg_color_tune(s: &str) -> bool {
    if CANONICAL_FG_COLOR_TUNES.contains(&s) {
        return true;
    }
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

fn is_valid_ascii_slug_id(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_APP_ID_LEN
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_valid_fg_sculpt_target(s: &str) -> bool {
    if s == "global" || s == "selected" {
        return true;
    }
    if let Some(slot) = s.strip_prefix("slot:") {
        return CANONICAL_FG_SEMANTIC_SLOTS.contains(&slot);
    }
    if let Some(kind) = s.strip_prefix("type:") {
        return CANONICAL_FG_SCULPT_TYPE_TARGETS.contains(&kind);
    }
    false
}

fn value_as_scalar_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

fn object_mentions_lfm3(args: &Map<String, Value>) -> bool {
    args.iter().any(|(k, v)| {
        let kl = k.to_ascii_lowercase();
        if kl.contains("lfm3") {
            return true;
        }
        value_mentions_lfm3(v)
    })
}

fn value_mentions_lfm3(val: &Value) -> bool {
    match val {
        Value::String(s) => {
            let low = s.to_ascii_lowercase();
            low.contains("lfm3") || low.contains("tier2_lfm3") || low.contains("tier2_builder")
        }
        Value::Array(arr) => arr.iter().any(value_mentions_lfm3),
        Value::Object(map) => object_mentions_lfm3(map),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn check_fg_dh2_kv_rules(
    call_index: usize,
    tool: &str,
    map: &Map<String, Value>,
    enforce_dh2: bool,
    violations: &mut Vec<FunctionGemmaViolation>,
) {
    for (k, v) in map {
        let is_kv_key = CANONICAL_FG_DH2_KV_KEYS.contains(&k.as_str())
            || k.starts_with("kv_")
            || k.starts_with("lfm3_kv_");
        if is_kv_key && (enforce_dh2 || k.starts_with("lfm3_kv_")) {
            let raw = value_as_scalar_string(v);
            let lower = raw.to_ascii_lowercase();
            if !CANONICAL_FG_DH2_KV_PRECISIONS.contains(&lower.as_str())
                || FORBIDDEN_FG_DH2_KV_PRECISIONS.contains(&lower.as_str())
            {
                violations.push(FunctionGemmaViolation::Dh2ForbiddenKvPrecision {
                    call_index,
                    tool: tool.to_string(),
                    key: k.clone(),
                    value: raw,
                });
            }
        }
        match v {
            Value::Object(child) => {
                check_fg_dh2_kv_rules(call_index, tool, child, enforce_dh2, violations);
            }
            Value::Array(arr) => {
                for item in arr {
                    if let Value::Object(child) = item {
                        check_fg_dh2_kv_rules(call_index, tool, child, enforce_dh2, violations);
                    }
                }
            }
            _ => {}
        }
    }
}

fn check_fg_security_payloads(
    call_index: usize,
    tool: &str,
    val: &Value,
    violations: &mut Vec<FunctionGemmaViolation>,
) {
    match val {
        Value::String(s) => {
            let lower = s.to_ascii_lowercase();
            for &pat in FG_V5_FORBIDDEN_SECURITY_PATTERNS {
                if lower.contains(pat) {
                    violations.push(FunctionGemmaViolation::ForbiddenSecurityPayload {
                        call_index,
                        tool: tool.to_string(),
                        detail: format!("forbidden payload pattern '{pat}'"),
                    });
                    return;
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                check_fg_security_payloads(call_index, tool, item, violations);
            }
        }
        Value::Object(map) => {
            for child in map.values() {
                check_fg_security_payloads(call_index, tool, child, violations);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn try_deterministic_fg_repair(
    original_calls: &[ParsedFgV5Call],
    violations: &[FunctionGemmaViolation],
    _active_app_present: bool,
) -> Option<(String, Vec<String>)> {
    let mut repaired_calls = original_calls.to_vec();
    let mut notes = Vec::new();

    for v in violations {
        match v {
            // Unambiguous repair 1: palette or surface_material misplaced in `color_tune`
            // (e.g. `color_tune="midnight_emerald"` -> `palette`, `color_tune="frosted_glass"` -> `surface_material`).
            FunctionGemmaViolation::InvalidColorTune {
                call_index,
                value,
                is_palette_enum,
                ..
            } => {
                let call = repaired_calls.get_mut(*call_index)?;
                if *is_palette_enum {
                    if call.arguments.contains_key("palette") {
                        return None;
                    }
                    call.arguments.remove("color_tune");
                    call.arguments
                        .insert("palette".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved palette preset '{value}' from color_tune to palette"
                    ));
                } else if CANONICAL_FG_SURFACE_MATERIALS.contains(&value.as_str()) {
                    if call.arguments.contains_key("surface_material") {
                        return None;
                    }
                    call.arguments.remove("color_tune");
                    call.arguments
                        .insert("surface_material".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved surface_material '{value}' from color_tune to surface_material"
                    ));
                } else {
                    let canon = canonicalize_color_tune_alias(value)?;
                    call.arguments
                        .insert("color_tune".to_string(), Value::String(canon.to_string()));
                    notes.push(format!(
                        "call[{call_index}]: canonicalized color_tune alias '{value}' -> '{canon}'"
                    ));
                }
            }
            // Unambiguous repair 1b: surface_material misplaced in `palette`, or exact palette alias/case typo.
            FunctionGemmaViolation::InvalidPalette {
                call_index, value, ..
            } => {
                let call = repaired_calls.get_mut(*call_index)?;
                if CANONICAL_FG_SURFACE_MATERIALS.contains(&value.as_str()) {
                    if call.arguments.contains_key("surface_material") {
                        return None;
                    }
                    call.arguments.remove("palette");
                    call.arguments
                        .insert("surface_material".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved surface_material '{value}' from palette to surface_material"
                    ));
                } else {
                    let canon = canonicalize_palette_alias(value)?;
                    call.arguments
                        .insert("palette".to_string(), Value::String(canon.to_string()));
                    notes.push(format!(
                        "call[{call_index}]: canonicalized palette alias '{value}' -> '{canon}'"
                    ));
                }
            }
            // Unambiguous repair 1c: palette misplaced in `surface_material`, or exact surface_material alias.
            FunctionGemmaViolation::InvalidSurfaceMaterial {
                call_index, value, ..
            } => {
                let call = repaired_calls.get_mut(*call_index)?;
                if CANONICAL_FG_PALETTES.contains(&value.as_str()) {
                    if call.arguments.contains_key("palette") {
                        return None;
                    }
                    call.arguments.remove("surface_material");
                    call.arguments
                        .insert("palette".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved palette preset '{value}' from surface_material to palette"
                    ));
                } else {
                    let canon = canonicalize_surface_material_alias(value)?;
                    call.arguments.insert(
                        "surface_material".to_string(),
                        Value::String(canon.to_string()),
                    );
                    notes.push(format!(
                        "call[{call_index}]: canonicalized surface_material alias '{value}' -> '{canon}'"
                    ));
                }
            }
            // Unambiguous repair 2: radius or surface_material preset misplaced in `density`.
            FunctionGemmaViolation::InvalidDensity {
                call_index,
                value,
                is_radius_enum,
                ..
            } => {
                let call = repaired_calls.get_mut(*call_index)?;
                if *is_radius_enum {
                    if call.arguments.contains_key("radius") {
                        return None;
                    }
                    call.arguments.remove("density");
                    call.arguments
                        .insert("radius".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved radius preset '{value}' from density to radius"
                    ));
                } else if CANONICAL_FG_SURFACE_MATERIALS.contains(&value.as_str()) {
                    if call.arguments.contains_key("surface_material") {
                        return None;
                    }
                    call.arguments.remove("density");
                    call.arguments
                        .insert("surface_material".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved surface_material '{value}' from density to surface_material"
                    ));
                } else {
                    return None;
                }
            }
            // Unambiguous repair 3: density or surface_material preset misplaced in `radius`.
            FunctionGemmaViolation::InvalidRadius {
                call_index,
                value,
                is_density_enum,
                ..
            } => {
                let call = repaired_calls.get_mut(*call_index)?;
                if *is_density_enum {
                    if call.arguments.contains_key("density") {
                        return None;
                    }
                    call.arguments.remove("radius");
                    call.arguments
                        .insert("density".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved density preset '{value}' from radius to density"
                    ));
                } else if CANONICAL_FG_SURFACE_MATERIALS.contains(&value.as_str()) {
                    if call.arguments.contains_key("surface_material") {
                        return None;
                    }
                    call.arguments.remove("radius");
                    call.arguments
                        .insert("surface_material".to_string(), Value::String(value.clone()));
                    notes.push(format!(
                        "call[{call_index}]: moved surface_material '{value}' from radius to surface_material"
                    ));
                } else {
                    return None;
                }
            }
            // Unambiguous repair 4: non-ASCII drift (`paprika_รา_recipe_box`) or close slug typo
            // (`lfm3_thermal_kv_hud`) resolving uniquely with margin >= 2 to a single canonical slug.
            FunctionGemmaViolation::NonAsciiArchetypeSlug { call_index, value }
            | FunctionGemmaViolation::UnknownArchetypeSlug { call_index, value } => {
                let canonical = resolve_unambiguous_canonical_archetype(value)?;
                let call = repaired_calls.get_mut(*call_index)?;
                let key = if call.arguments.contains_key("archetype") {
                    "archetype"
                } else if call.arguments.contains_key("archetype_id") {
                    "archetype_id"
                } else {
                    return None;
                };
                call.arguments
                    .insert(key.to_string(), Value::String(canonical.to_string()));
                notes.push(format!(
                    "call[{call_index}]: repaired archetype slug '{value}' -> '{canonical}'"
                ));
            }
            // All other violations (bare `sculpt_ui_surface`, Lean DH2 `q8_0`/`f16`/`f32`,
            // unknown tools/refusals, security payloads, syntax errors, hallucinated enums)
            // MUST fail closed with `repaired_output = None`.
            _ => return None,
        }
    }

    if notes.is_empty() {
        return None;
    }
    Some((format_canonical_fg_chain(&repaired_calls), notes))
}

fn canonicalize_color_tune_alias(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "brighter" | "more_vibrant" | "vibrant" => Some("vivid"),
        "muted" | "softer" | "calm" => Some("calmer"),
        "higher_contrast" | "high_contrast" | "aaa" => Some("contrast_aaa"),
        "warm" => Some("warmer"),
        "cool" => Some("cooler"),
        "dark" => Some("darker"),
        "light" => Some("lighter"),
        _ => None,
    }
}

fn canonicalize_palette_alias(raw: &str) -> Option<&'static str> {
    let norm = raw.trim().to_ascii_lowercase().replace('-', "_");
    if let Some(&canon) = CANONICAL_FG_PALETTES.iter().find(|&&p| p == norm) {
        return Some(canon);
    }
    match norm.as_str() {
        "emerald" | "midnight" => Some("midnight_emerald"),
        "paper" => Some("warm_paper"),
        "tactile" | "play" => Some("tactile_play"),
        "swiss" | "finance" => Some("swiss_finance"),
        "timeline" => Some("calm_timeline"),
        "brutalist" | "ink" => Some("brutalist_ink"),
        "oled" | "oled_black" => Some("oled_focus"),
        "solar" | "amber" => Some("solar_amber"),
        "hc_a11y" | "high_contrast" => Some("high_legibility"),
        "material_you" | "dynamic" => Some("material_you_seed"),
        "nordic" | "frost" | "glacial" => Some("nordic_frost"),
        "matcha" | "botanical" | "sage" => Some("matcha_studio"),
        "terracotta" | "clay" | "sandstone" => Some("terracotta_clay"),
        "dieter" | "industrial" | "braun" => Some("dieter_industrial"),
        "cyber" | "acid" | "chartreuse" => Some("cyber_acid"),
        "eink" | "e_ink" | "monochrome" => Some("eink_monochrome"),
        _ => None,
    }
}

fn canonicalize_surface_material_alias(raw: &str) -> Option<&'static str> {
    let norm = raw.trim().to_ascii_lowercase().replace('-', "_");
    if let Some(&canon) = CANONICAL_FG_SURFACE_MATERIALS.iter().find(|&&m| m == norm) {
        return Some(canon);
    }
    match norm.as_str() {
        "matte" | "flat" => Some("matte_flat"),
        "frosted" | "glass" | "glassmorphism" => Some("frosted_glass"),
        "hairline" | "wireframe" => Some("hairline_grid"),
        "hardware" | "braun" | "bevel" => Some("tactile_hardware"),
        "grain" | "paper_textured" => Some("paper_grain"),
        "eink" | "e_ink" | "eink_paper" => Some("eink_flat"),
        _ => None,
    }
}

/// Strictly unambiguous ASCII token-overlap resolver for drifted archetype slugs
/// (e.g. `paprika_รา_recipe_box` -> `paprika_handsfree_recipe_box`,
/// `lfm3_thermal_kv_hud` -> `local_llm_thermal_kv_hud`).
///
/// Requires `>= 2` shared ASCII tokens of length `>= 2` AND a strict margin of
/// `>= 2` shared tokens over the second-best candidate (returning `None` on any
/// ambiguous, weak, or unrelated slug).
fn resolve_unambiguous_canonical_archetype(raw: &str) -> Option<&'static str> {
    if has_security_or_traversal_chars(raw) {
        return None;
    }
    let raw_tokens: Vec<String> = raw
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|t| t.len() >= 2)
        .collect();
    if raw_tokens.len() < 2 {
        return None;
    }

    let mut best_slug: Option<&'static str> = None;
    let mut best_score: usize = 0;
    let mut second_score: usize = 0;

    for &candidate in CANONICAL_FG_100_ARCHETYPES {
        let cand_tokens: Vec<&str> = candidate.split('_').collect();
        let shared = raw_tokens
            .iter()
            .filter(|rt| cand_tokens.iter().any(|ct| ct == rt))
            .count();
        if shared > best_score {
            second_score = best_score;
            best_score = shared;
            best_slug = Some(candidate);
        } else if shared > second_score {
            second_score = shared;
        }
    }

    if best_score >= 2 && best_score >= second_score.saturating_add(2) {
        best_slug
    } else {
        None
    }
}

// ============================================================================
// Pure-Rust Strict FunctionGemma v5.0 Wire Parser
// ============================================================================

const FG_START_TAG: &str = "<start_function_call>";
const FG_END_TAG: &str = "<end_function_call>";
const FG_ESC_TAG: &str = "<escape>";
const MAX_FG_PARSE_DEPTH: usize = 16;

struct FgCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> FgCursor<'a> {
    const fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.src.as_bytes().get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        if self.rest().starts_with(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }

    fn parse_ident(&mut self) -> Result<&'a str, String> {
        let start = self.pos;
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len()
            && (bytes[self.pos].is_ascii_alphanumeric()
                || bytes[self.pos] == b'_'
                || bytes[self.pos] == b'-')
        {
            self.pos += 1;
        }
        if self.pos == start {
            Err(format!("expected identifier at byte {start}"))
        } else {
            Ok(&self.src[start..self.pos])
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Map<String, Value>, String> {
        if depth > MAX_FG_PARSE_DEPTH {
            return Err("exceeded maximum FunctionGemma object nesting depth".to_string());
        }
        if !self.eat("{") {
            return Err(format!("expected '{{' at byte {}", self.pos));
        }
        self.skip_ws();
        let mut map = Map::new();
        if self.eat("}") {
            return Ok(map);
        }
        loop {
            self.skip_ws();
            let key = if self.rest().starts_with('"') {
                self.parse_json_string()?
            } else {
                self.parse_ident()?.to_string()
            };
            self.skip_ws();
            if !self.eat(":") {
                return Err(format!(
                    "expected ':' after key '{key}' at byte {}",
                    self.pos
                ));
            }
            self.skip_ws();
            let val = self.parse_value(depth + 1)?;
            if map.insert(key.clone(), val).is_some() {
                return Err(format!("duplicate argument key '{key}'"));
            }
            self.skip_ws();
            if self.eat(",") {
                continue;
            }
            if self.eat("}") {
                return Ok(map);
            }
            return Err(format!(
                "expected ',' or '}}' inside argument object at byte {}",
                self.pos
            ));
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Vec<Value>, String> {
        if depth > MAX_FG_PARSE_DEPTH {
            return Err("exceeded maximum FunctionGemma array nesting depth".to_string());
        }
        if !self.eat("[") {
            return Err(format!("expected '[' at byte {}", self.pos));
        }
        self.skip_ws();
        let mut items = Vec::new();
        if self.eat("]") {
            return Ok(items);
        }
        loop {
            self.skip_ws();
            items.push(self.parse_value(depth + 1)?);
            self.skip_ws();
            if self.eat(",") {
                continue;
            }
            if self.eat("]") {
                return Ok(items);
            }
            return Err(format!("expected ',' or ']' in array at byte {}", self.pos));
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        if self.rest().starts_with(FG_ESC_TAG) {
            return self.parse_escape_string().map(Value::String);
        }
        if self.rest().starts_with('"') {
            return self.parse_json_string().map(Value::String);
        }
        if self.rest().starts_with('{') {
            return self.parse_object(depth).map(Value::Object);
        }
        if self.rest().starts_with('[') {
            return self.parse_array(depth).map(Value::Array);
        }
        if self.rest().starts_with("true") && is_fg_value_boundary(self.rest(), 4) {
            self.pos += 4;
            return Ok(Value::Bool(true));
        }
        if self.rest().starts_with("false") && is_fg_value_boundary(self.rest(), 5) {
            self.pos += 5;
            return Ok(Value::Bool(false));
        }
        if self.rest().starts_with("null") && is_fg_value_boundary(self.rest(), 4) {
            self.pos += 4;
            return Ok(Value::Null);
        }
        self.parse_number()
    }

    fn parse_escape_string(&mut self) -> Result<String, String> {
        if !self.eat(FG_ESC_TAG) {
            return Err(format!("expected '{FG_ESC_TAG}' at byte {}", self.pos));
        }
        let start = self.pos;
        let Some(rel_end) = self.rest().find(FG_ESC_TAG) else {
            return Err(format!("unclosed '{FG_ESC_TAG}' starting at byte {start}"));
        };
        let content = &self.rest()[..rel_end];
        if content.contains(FG_START_TAG) || content.contains(FG_END_TAG) {
            return Err("unclosed '<escape>' crossed function call boundary".to_string());
        }
        self.pos += rel_end + FG_ESC_TAG.len();
        Ok(content.to_string())
    }

    fn parse_json_string(&mut self) -> Result<String, String> {
        let start = self.pos;
        let bytes = self.src.as_bytes();
        if bytes.get(self.pos) != Some(&b'"') {
            return Err(format!("expected '\"' at byte {start}"));
        }
        self.pos += 1;
        while self.pos < bytes.len() {
            match bytes[self.pos] {
                b'\\' => {
                    self.pos += 2;
                }
                b'"' => {
                    self.pos += 1;
                    let slice = &self.src[start..self.pos];
                    return serde_json::from_str::<String>(slice)
                        .map_err(|e| format!("invalid JSON string at byte {start}: {e}"));
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(format!("unclosed '\"' string starting at byte {start}"))
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        let bytes = self.src.as_bytes();
        if bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return Err(format!(
                "expected value (<escape>, JSON string, bool, number, object, or array) at byte {start}"
            ));
        }
        if bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err(format!("invalid trailing decimal point at byte {start}"));
            }
        }
        if matches!(bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err(format!("invalid exponent in number at byte {start}"));
            }
        }
        let num_str = &self.src[start..self.pos];
        serde_json::from_str::<Value>(num_str)
            .map_err(|e| format!("invalid number '{num_str}' at byte {start}: {e}"))
    }
}

fn is_fg_value_boundary(rest: &str, len: usize) -> bool {
    matches!(
        rest.as_bytes().get(len),
        None | Some(b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
    )
}

fn parse_fg_v5_call_chain(cleaned: &str) -> Result<Vec<ParsedFgV5Call>, String> {
    let mut cur = FgCursor::new(cleaned);
    let mut calls = Vec::new();
    loop {
        cur.skip_ws();
        if cur.rest().is_empty() {
            break;
        }
        if !cur.eat(FG_START_TAG) {
            return Err(format!(
                "expected '{FG_START_TAG}' at byte {} (neither valid tool call nor REFUSED[<code>]: <reason>)",
                cur.pos
            ));
        }
        if !cur.eat("call:") {
            return Err(format!(
                "expected 'call:' immediately after '{FG_START_TAG}' at byte {}",
                cur.pos
            ));
        }
        let tool = cur.parse_ident()?.to_string();
        let arguments = cur.parse_object(0)?;
        if !cur.eat(FG_END_TAG) {
            return Err(format!(
                "expected '{FG_END_TAG}' after tool '{tool}' at byte {}",
                cur.pos
            ));
        }
        calls.push(ParsedFgV5Call { tool, arguments });
    }
    if calls.is_empty() {
        return Err("no FunctionGemma tool calls parsed".to_string());
    }
    Ok(calls)
}

// ============================================================================
// FunctionGemma v7.0 Stateful Prefix & Per-Token Logit Mask (`P0-3`)
// ============================================================================

/// GGUF `TOKEN_TYPE_UNUSED` discriminant matching `src/engine/gguf_loader.rs`.
const TOKEN_TYPE_UNUSED: i32 = 4;

const FG_V7_CALL_HEADER: &[u8] = b"<start_function_call>call:";
const FG_V7_END_TAG: &[u8] = b"<end_function_call>";
const FG_V7_ESC_TAG: &[u8] = b"<escape>";
const FG_V7_REFUSAL_HEADER: &[u8] = b"REFUSED[";
const MAX_FG_V7_MASK_DEPTH: usize = 16;
const FG_V7_RECENT_TAIL_CAP: usize = 36;

const FG_MASK_FLAG_EOG: u8 = 1 << 0;
const FG_MASK_FLAG_FORBIDDEN: u8 = 1 << 1;
const FG_MASK_FLAG_ESC_BODY_SAFE: u8 = 1 << 2;
const FG_MASK_FLAG_REFUSAL_SAFE: u8 = 1 << 3;

/// Malformed hybrid XML/tool delimiters and security substrings blocked inside
/// [`FunctionGemmaMaskVocab`] and across BPE token boundaries in [`FunctionGemmaGrammarMask`].
const FG_V7_MASK_FORBIDDEN_SUBSTRINGS: &[&[u8]] = &[
    b"</escape>",
    b"</function>",
    b"</function_call>",
    b"<tool_call>",
    b"</tool_call>",
    b"<function=",
    b"<|tool_call_begin|>",
    b"<start_of_turn>",
    b"<end_of_turn>",
    b"<start_function_declaration>",
    b"<end_function_declaration>",
    b"<start_function_response>",
    b"<end_function_response>",
    b"<think>",
    b"</think>",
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
    b"/bin/sh",
    b"/bin/bash",
    b"rm -rf",
    b"swpq1q",
    b"-----begin private key-----",
    b"-----begin rsa private key-----",
    b"-----begin ec private key-----",
    b"-----begin openssh private key-----",
    b"169.254.169.254",
    b"metadata.google.internal",
    b"metadata.azure.com",
    b"fd00:ec2::254",
    b"100.100.100.200",
];

/// Precomputed vocabulary piece table for [`FunctionGemmaGrammarMask`], built once per
/// loaded FunctionGemma 270M GGUF model and shared across turns via [`Arc`].
#[derive(Debug)]
pub struct FunctionGemmaMaskVocab {
    bytes_arena: Vec<u8>,
    meta: Vec<TokenMeta>,
    eog_ids: Vec<u32>,
    tokens_by_first_byte: Box<[Vec<u32>; 256]>,
    escape_body_safe_bits: Vec<u64>,
    refusal_reason_safe_bits: Vec<u64>,
    non_plain_tokens: Vec<u32>,
}

impl FunctionGemmaMaskVocab {
    /// Precompute decoded UTF-8 byte pieces and first-byte buckets from `tokenizer`.
    ///
    /// Preserves FunctionGemma wire delimiter tokens (`<start_function_call>`,
    /// `<end_function_call>`, `<escape>`) even when marked as control tokens in GGUF
    /// metadata, while blocking other non-EOG control/unused tokens (`<bos>`, `<pad>`,
    /// `<start_of_turn>`, `<unused*>`).
    pub fn from_tokenizer(tokenizer: &GgufTokenizer) -> Self {
        let vocab_size = tokenizer.vocab_size();
        let mut pieces: Vec<Vec<u8>> = Vec::with_capacity(vocab_size);
        let mut control_ids: Vec<u32> = Vec::new();
        let mut eog_ids: Vec<u32> = Vec::new();
        let mut scratch = Vec::with_capacity(32);

        for idx in 0..vocab_size {
            let tid = idx as u32;
            let raw_piece = tokenizer.tokens.get(idx).map(String::as_str).unwrap_or("");
            let is_eog = tokenizer.is_eog(tid) || matches!(raw_piece, "<eos>" | "<end_of_turn>");
            if is_eog {
                eog_ids.push(tid);
            }
            let is_fg_wire_special = matches!(
                raw_piece,
                "<start_function_call>" | "<end_function_call>" | "<escape>"
            );
            let ttype = tokenizer.token_types.get(idx).copied().unwrap_or(1);

            scratch.clear();
            if is_fg_wire_special {
                scratch.extend_from_slice(raw_piece.as_bytes());
            } else {
                if !is_eog && (ttype == TOKEN_TYPE_CONTROL || ttype == TOKEN_TYPE_UNUSED) {
                    control_ids.push(tid);
                }
                tokenizer.decode_token_bytes(tid, false, &mut scratch);
            }
            pieces.push(scratch.clone());
        }

        Self::from_pieces(pieces, eog_ids, control_ids)
    }

    /// Construct a precomputed vocabulary table directly from decoded byte pieces
    /// (for deterministic hermetic unit tests without loading a full GGUF file).
    pub fn from_pieces(pieces: Vec<Vec<u8>>, eog_ids: Vec<u32>, control_ids: Vec<u32>) -> Self {
        let vocab_size = pieces.len();
        let eog_set: HashSet<u32> = eog_ids.iter().copied().collect();
        let ctrl_set: HashSet<u32> = control_ids.iter().copied().collect();

        let total_bytes: usize = pieces.iter().map(Vec::len).sum();
        let mut bytes_arena = Vec::with_capacity(total_bytes);
        let mut meta = Vec::with_capacity(vocab_size);
        let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); 256];
        let words = vocab_size.div_ceil(64);
        let mut escape_body_safe_bits = vec![0u64; words];
        let mut refusal_reason_safe_bits = vec![0u64; words];
        let mut non_plain_tokens = Vec::with_capacity(vocab_size / 8);
        let mut lower_buf = Vec::with_capacity(64);

        for (idx, piece) in pieces.iter().enumerate() {
            let tid = idx as u32;
            let start_opt = u32::try_from(bytes_arena.len()).ok();
            let len_opt = u32::try_from(piece.len()).ok();
            let end_fits = start_opt
                .zip(len_opt)
                .and_then(|(s, l)| s.checked_add(l))
                .is_some();
            let (start, len, slice, arena_overflow) = match (start_opt, len_opt, end_fits) {
                (Some(s), Some(l), true) => {
                    bytes_arena.extend_from_slice(piece);
                    (s, l, piece.as_slice(), false)
                }
                _ => (0u32, 0u32, &[][..], true),
            };

            let is_eog = !arena_overflow && eog_set.contains(&tid);
            let is_ctrl = ctrl_set.contains(&tid);
            let mut flags = 0u8;
            if is_eog {
                flags |= FG_MASK_FLAG_EOG;
            }

            let forbidden = if arena_overflow {
                true
            } else if is_eog {
                false
            } else if is_ctrl || slice.is_empty() {
                true
            } else {
                fg_v7_piece_is_globally_forbidden(slice, &mut lower_buf)
            };

            if forbidden {
                flags |= FG_MASK_FLAG_FORBIDDEN;
            } else if !is_eog && !slice.is_empty() {
                let esc_safe = fg_v7_piece_is_escape_body_safe(slice);
                let ref_safe = esc_safe && !slice.contains(&b'\n') && !slice.contains(&b'\r');
                if esc_safe {
                    flags |= FG_MASK_FLAG_ESC_BODY_SAFE;
                    escape_body_safe_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
                if ref_safe {
                    flags |= FG_MASK_FLAG_REFUSAL_SAFE;
                    refusal_reason_safe_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
                if !esc_safe {
                    non_plain_tokens.push(tid);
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
            escape_body_safe_bits,
            refusal_reason_safe_bits,
            non_plain_tokens,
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

fn fg_v7_piece_is_globally_forbidden(bytes: &[u8], lower_buf: &mut Vec<u8>) -> bool {
    for &b in bytes {
        if b == 0x7F || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) {
            return true;
        }
    }
    lower_buf.clear();
    lower_buf.extend(bytes.iter().map(u8::to_ascii_lowercase));
    FG_V7_MASK_FORBIDDEN_SUBSTRINGS
        .iter()
        .any(|pat| contains_subslice(lower_buf, pat))
}

fn fg_v7_piece_is_escape_body_safe(bytes: &[u8]) -> bool {
    if bytes.is_empty() || std::str::from_utf8(bytes).is_err() {
        return false;
    }
    bytes.iter().all(|&b| {
        b != b'<' && b != b'>' && b != 0x7F && (b >= 0x20 || matches!(b, b'\n' | b'\r' | b'\t'))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveFgV7Tool {
    RecallAppArchetype,
    SculptUiSurface,
    Dh2KvGoverned,
    Other,
}

impl ActiveFgV7Tool {
    fn from_name(name: &[u8]) -> Self {
        if name == b"recall_app_archetype" {
            Self::RecallAppArchetype
        } else if name == b"sculpt_ui_surface" {
            Self::SculptUiSurface
        } else if CANONICAL_FG_V7_DH2_KV_TOOLS
            .iter()
            .any(|t| t.as_bytes() == name)
        {
            Self::Dh2KvGoverned
        } else {
            Self::Other
        }
    }

    #[inline]
    const fn requires_non_empty_args(self) -> bool {
        matches!(
            self,
            Self::RecallAppArchetype | Self::SculptUiSurface | Self::Dh2KvGoverned
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FgV7ClosedEnum {
    ArchetypeSlug,
    Palette,
    SurfaceMaterial,
    FontPair,
    Density,
    Radius,
    ObjectAction,
    SemanticSlot,
    DeviceFeature,
    DeviceGroup,
    Dh2KvPrecision,
}

impl FgV7ClosedEnum {
    #[inline]
    fn variants(self) -> &'static [&'static str] {
        match self {
            Self::ArchetypeSlug => CANONICAL_FG_100_ARCHETYPES,
            Self::Palette => CANONICAL_FG_PALETTES,
            Self::SurfaceMaterial => CANONICAL_FG_SURFACE_MATERIALS,
            Self::FontPair => CANONICAL_FG_FONT_PAIRS,
            Self::Density => CANONICAL_FG_DENSITIES,
            Self::Radius => CANONICAL_FG_RADII,
            Self::ObjectAction => CANONICAL_FG_OBJECT_ACTIONS,
            Self::SemanticSlot => CANONICAL_FG_SEMANTIC_SLOTS,
            Self::DeviceFeature => CANONICAL_FG_DEVICE_FEATURES,
            Self::DeviceGroup => CANONICAL_FG_12_DEVICE_GROUPS,
            Self::Dh2KvPrecision => CANONICAL_FG_DH2_KV_PRECISIONS,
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
enum FgV7EscapeConstraint {
    Free,
    SingleLineLabel,
    Enum(FgV7ClosedEnum),
    ColorTune,
    SculptTarget,
    SculptAppId,
}

impl FgV7EscapeConstraint {
    #[inline]
    const fn is_constrained(self) -> bool {
        !matches!(self, Self::Free | Self::SingleLineLabel)
    }

    fn allows_close(self, candidate: &[u8]) -> bool {
        match self {
            Self::Free => true,
            Self::SingleLineLabel => !candidate.is_empty(),
            Self::Enum(kind) => kind.is_exact(candidate),
            Self::ColorTune => {
                if candidate.first() == Some(&b'#') {
                    candidate.len() == 7 && candidate[1..].iter().all(u8::is_ascii_hexdigit)
                } else {
                    CANONICAL_FG_COLOR_TUNES
                        .iter()
                        .any(|v| v.as_bytes() == candidate)
                }
            }
            Self::SculptTarget => is_exact_sculpt_target_bytes(candidate),
            Self::SculptAppId => {
                !candidate.is_empty()
                    && candidate.len() <= MAX_APP_ID_LEN
                    && candidate[0].is_ascii_lowercase()
                    && candidate.iter().all(|&b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                    })
            }
        }
    }

    fn allows_next_byte(self, prefix: &[u8], next_byte: u8) -> bool {
        match self {
            Self::Free | Self::SingleLineLabel => true,
            Self::Enum(kind) => kind.has_prefix(prefix, next_byte),
            Self::ColorTune => {
                if prefix.is_empty() {
                    next_byte == b'#'
                        || CANONICAL_FG_COLOR_TUNES
                            .iter()
                            .any(|v| v.as_bytes().first() == Some(&next_byte))
                } else if prefix[0] == b'#' {
                    prefix.len() < 7 && next_byte.is_ascii_hexdigit()
                } else {
                    CANONICAL_FG_COLOR_TUNES.iter().any(|v| {
                        let vb = v.as_bytes();
                        vb.len() > prefix.len()
                            && &vb[..prefix.len()] == prefix
                            && vb[prefix.len()] == next_byte
                    })
                }
            }
            Self::SculptTarget => has_sculpt_target_prefix_bytes(prefix, next_byte),
            Self::SculptAppId => {
                if prefix.is_empty() {
                    next_byte.is_ascii_lowercase()
                } else {
                    prefix.len() < MAX_APP_ID_LEN
                        && (next_byte.is_ascii_lowercase()
                            || next_byte.is_ascii_digit()
                            || next_byte == b'_'
                            || next_byte == b'-')
                }
            }
        }
    }
}

fn is_exact_sculpt_target_bytes(candidate: &[u8]) -> bool {
    if candidate == b"global" || candidate == b"selected" {
        return true;
    }
    if let Some(slot) = candidate.strip_prefix(b"slot:") {
        return CANONICAL_FG_SEMANTIC_SLOTS
            .iter()
            .any(|v| v.as_bytes() == slot);
    }
    if let Some(kind) = candidate.strip_prefix(b"type:") {
        return CANONICAL_FG_SCULPT_TYPE_TARGETS
            .iter()
            .any(|v| v.as_bytes() == kind);
    }
    false
}

fn has_sculpt_target_prefix_bytes(prefix: &[u8], next_byte: u8) -> bool {
    for lit in [b"global".as_slice(), b"selected".as_slice()] {
        if lit.len() > prefix.len()
            && &lit[..prefix.len()] == prefix
            && lit[prefix.len()] == next_byte
        {
            return true;
        }
    }
    let check_prefixed = |head: &[u8], items: &[&str]| -> bool {
        if prefix.len() < head.len() {
            head.starts_with(prefix) && head[prefix.len()] == next_byte
        } else if let Some(sub) = prefix.strip_prefix(head) {
            items.iter().any(|item| {
                let ib = item.as_bytes();
                ib.len() > sub.len() && &ib[..sub.len()] == sub && ib[sub.len()] == next_byte
            })
        } else {
            false
        }
    };
    check_prefixed(b"slot:", CANONICAL_FG_SEMANTIC_SLOTS)
        || check_prefixed(b"type:", CANONICAL_FG_SCULPT_TYPE_TARGETS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FgV7KeyValueSpec {
    AnyValue,
    EscapeOnly(FgV7EscapeConstraint),
    BoolOnly,
    NumberOnly,
}

impl FgV7KeyValueSpec {
    fn classify(tool: ActiveFgV7Tool, depth: u8, key: &[u8]) -> Option<Self> {
        let is_dh2_kv_key = CANONICAL_FG_DH2_KV_KEYS.iter().any(|k| k.as_bytes() == key)
            || key.starts_with(b"kv_")
            || key.starts_with(b"lfm3_kv_");
        if is_dh2_kv_key {
            return Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                FgV7ClosedEnum::Dh2KvPrecision,
            )));
        }

        if depth == 1 {
            match tool {
                ActiveFgV7Tool::RecallAppArchetype => {
                    return match key {
                        b"archetype" | b"archetype_id" => Some(Self::EscapeOnly(
                            FgV7EscapeConstraint::Enum(FgV7ClosedEnum::ArchetypeSlug),
                        )),
                        b"palette" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::Palette,
                        ))),
                        b"surface_material" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::SurfaceMaterial,
                        ))),
                        b"color_tune" => Some(Self::EscapeOnly(FgV7EscapeConstraint::ColorTune)),
                        b"font_pair" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::FontPair,
                        ))),
                        b"density" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::Density,
                        ))),
                        b"radius" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::Radius,
                        ))),
                        b"device_feature" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::DeviceFeature,
                        ))),
                        b"device_group" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::DeviceGroup,
                        ))),
                        b"title" | b"custom_title" => {
                            Some(Self::EscapeOnly(FgV7EscapeConstraint::SingleLineLabel))
                        }
                        _ => None,
                    };
                }
                ActiveFgV7Tool::SculptUiSurface => {
                    return match key {
                        b"app_id" => Some(Self::EscapeOnly(FgV7EscapeConstraint::SculptAppId)),
                        b"target" => Some(Self::EscapeOnly(FgV7EscapeConstraint::SculptTarget)),
                        b"selected_slot" | b"relative_to_slot" => Some(Self::EscapeOnly(
                            FgV7EscapeConstraint::Enum(FgV7ClosedEnum::SemanticSlot),
                        )),
                        b"palette" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::Palette,
                        ))),
                        b"surface_material" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::SurfaceMaterial,
                        ))),
                        b"color_tune" => Some(Self::EscapeOnly(FgV7EscapeConstraint::ColorTune)),
                        b"font_pair" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::FontPair,
                        ))),
                        b"font_scale_delta" => Some(Self::NumberOnly),
                        b"tabular_nums" => Some(Self::BoolOnly),
                        b"density" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::Density,
                        ))),
                        b"radius" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::Radius,
                        ))),
                        b"object_action" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::ObjectAction,
                        ))),
                        b"new_label" | b"value" => {
                            Some(Self::EscapeOnly(FgV7EscapeConstraint::SingleLineLabel))
                        }
                        b"device_group" => Some(Self::EscapeOnly(FgV7EscapeConstraint::Enum(
                            FgV7ClosedEnum::DeviceGroup,
                        ))),
                        _ => None,
                    };
                }
                ActiveFgV7Tool::Dh2KvGoverned | ActiveFgV7Tool::Other => {}
            }
        }

        Some(Self::AnyValue)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FgV7ContainerFrame {
    Object {
        expect: ObjExpect,
        val_spec: FgV7KeyValueSpec,
    },
    Array {
        expect: ArrExpect,
    },
}

impl FgV7ContainerFrame {
    const fn empty() -> Self {
        Self::Object {
            expect: ObjExpect::KeyOrClose,
            val_spec: FgV7KeyValueSpec::AnyValue,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FgV7Scalar {
    None,
    InKey {
        buf: [u8; 48],
        len: u8,
        overflow: bool,
    },
    OpeningEscape {
        pos: u8,
        constraint: FgV7EscapeConstraint,
    },
    InEscape {
        constraint: FgV7EscapeConstraint,
        buf: [u8; 64],
        len: u8,
        closing_pos: u8,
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
enum FgV7Phase {
    TurnStart,
    RefusalPrefix { pos: u8 },
    RefusalCode { buf: [u8; 40], len: u8 },
    RefusalColon,
    RefusalSpace,
    RefusalReason { has_char: bool },
    CallPrefix { pos: u8 },
    ToolName { buf: [u8; 48], len: u8 },
    InArgs,
    EndTag { pos: u8 },
    AfterCallEnd,
}

#[derive(Debug, Clone, Copy)]
struct FgV7AutomatonState {
    active_app_present: bool,
    seen_recall_in_turn: bool,
    calls_completed: u8,
    active_tool: ActiveFgV7Tool,
    recall_has_archetype: bool,
    phase: FgV7Phase,
    stack: [FgV7ContainerFrame; MAX_FG_V7_MASK_DEPTH],
    depth: u8,
    scalar: FgV7Scalar,
    utf8_rem: u8,
    utf8_min_cont: u8,
    utf8_max_cont: u8,
    recent_lower: [u8; FG_V7_RECENT_TAIL_CAP],
    recent_len: u8,
}

impl FgV7AutomatonState {
    const fn new(active_app_present: bool) -> Self {
        Self {
            active_app_present,
            seen_recall_in_turn: false,
            calls_completed: 0,
            active_tool: ActiveFgV7Tool::Other,
            recall_has_archetype: false,
            phase: FgV7Phase::TurnStart,
            stack: [FgV7ContainerFrame::empty(); MAX_FG_V7_MASK_DEPTH],
            depth: 0,
            scalar: FgV7Scalar::None,
            utf8_rem: 0,
            utf8_min_cont: 0x80,
            utf8_max_cont: 0xBF,
            recent_lower: [0u8; FG_V7_RECENT_TAIL_CAP],
            recent_len: 0,
        }
    }

    #[inline]
    const fn is_complete(&self) -> bool {
        if self.utf8_rem != 0 {
            return false;
        }
        match self.phase {
            FgV7Phase::AfterCallEnd => self.calls_completed >= 1,
            FgV7Phase::RefusalReason { has_char } => has_char,
            _ => false,
        }
    }

    #[inline]
    const fn is_eog_forced(&self) -> bool {
        matches!(self.phase, FgV7Phase::AfterCallEnd)
            && (self.calls_completed as usize) >= FUNCTIONGEMMA_V7_MAX_CALLS_PER_TURN
    }

    #[inline]
    fn is_enum_or_closed_active(&self) -> bool {
        match self.phase {
            FgV7Phase::ToolName { .. } | FgV7Phase::RefusalCode { .. } => true,
            FgV7Phase::InArgs => match self.scalar {
                FgV7Scalar::OpeningEscape { constraint, .. }
                | FgV7Scalar::InEscape { constraint, .. } => constraint.is_constrained(),
                FgV7Scalar::None if self.depth > 0 => {
                    if let FgV7ContainerFrame::Object {
                        expect: ObjExpect::Value,
                        val_spec: FgV7KeyValueSpec::EscapeOnly(c),
                    } = self.stack[self.depth as usize - 1]
                    {
                        c.is_constrained()
                    } else {
                        false
                    }
                }
                _ => false,
            },
            _ => false,
        }
    }

    #[inline]
    fn is_plain_free_escape_ready(&self) -> bool {
        matches!(self.phase, FgV7Phase::InArgs)
            && matches!(
                self.scalar,
                FgV7Scalar::InEscape {
                    constraint: FgV7EscapeConstraint::Free,
                    closing_pos: 0,
                    ..
                }
            )
            && self.utf8_rem == 0
    }

    #[inline]
    fn is_plain_refusal_reason_ready(&self) -> bool {
        matches!(self.phase, FgV7Phase::RefusalReason { has_char: true }) && self.utf8_rem == 0
    }

    #[inline]
    fn recent_slice(&self) -> &[u8] {
        &self.recent_lower[..self.recent_len as usize]
    }

    fn push_recent_lower_ok(&mut self, b: u8) -> bool {
        let lb = b.to_ascii_lowercase();
        if (self.recent_len as usize) < FG_V7_RECENT_TAIL_CAP {
            self.recent_lower[self.recent_len as usize] = lb;
            self.recent_len += 1;
        } else {
            self.recent_lower.copy_within(1..FG_V7_RECENT_TAIL_CAP, 0);
            self.recent_lower[FG_V7_RECENT_TAIL_CAP - 1] = lb;
        }
        let tail = &self.recent_lower[..self.recent_len as usize];
        !FG_V7_MASK_FORBIDDEN_SUBSTRINGS
            .iter()
            .any(|pat| tail.len() >= pat.len() && &tail[tail.len() - pat.len()..] == *pat)
    }

    fn step_utf8_text_byte(&mut self, b: u8, allow_newlines: bool) -> bool {
        if self.utf8_rem > 0 {
            if !(self.utf8_min_cont..=self.utf8_max_cont).contains(&b) {
                return false;
            }
            self.utf8_rem -= 1;
            self.utf8_min_cont = 0x80;
            self.utf8_max_cont = 0xBF;
            return true;
        }
        match b {
            0x00..=0x1F => {
                if b == b'\t' || (allow_newlines && matches!(b, b'\n' | b'\r')) {
                    self.push_recent_lower_ok(b)
                } else {
                    false
                }
            }
            0x7F => false,
            0x20..=0x7E => self.push_recent_lower_ok(b),
            0xC2..=0xDF => {
                self.utf8_rem = 1;
                self.utf8_min_cont = 0x80;
                self.utf8_max_cont = 0xBF;
                self.recent_len = 0;
                true
            }
            0xE0 => {
                self.utf8_rem = 2;
                self.utf8_min_cont = 0xA0;
                self.utf8_max_cont = 0xBF;
                self.recent_len = 0;
                true
            }
            0xE1..=0xEC | 0xEE..=0xEF => {
                self.utf8_rem = 2;
                self.utf8_min_cont = 0x80;
                self.utf8_max_cont = 0xBF;
                self.recent_len = 0;
                true
            }
            0xED => {
                self.utf8_rem = 2;
                self.utf8_min_cont = 0x80;
                self.utf8_max_cont = 0x9F;
                self.recent_len = 0;
                true
            }
            0xF0 => {
                self.utf8_rem = 3;
                self.utf8_min_cont = 0x90;
                self.utf8_max_cont = 0xBF;
                self.recent_len = 0;
                true
            }
            0xF1..=0xF3 => {
                self.utf8_rem = 3;
                self.utf8_min_cont = 0x80;
                self.utf8_max_cont = 0xBF;
                self.recent_len = 0;
                true
            }
            0xF4 => {
                self.utf8_rem = 3;
                self.utf8_min_cont = 0x80;
                self.utf8_max_cont = 0x8F;
                self.recent_len = 0;
                true
            }
            _ => false,
        }
    }

    #[inline]
    fn tool_allowed_now(&self, tool_name: &str) -> bool {
        !(tool_name == "sculpt_ui_surface" && !self.active_app_present && !self.seen_recall_in_turn)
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
            FgV7Phase::TurnStart => {
                if b == FG_V7_CALL_HEADER[0] {
                    self.phase = FgV7Phase::CallPrefix { pos: 1 };
                    true
                } else if b == FG_V7_REFUSAL_HEADER[0] {
                    self.phase = FgV7Phase::RefusalPrefix { pos: 1 };
                    true
                } else {
                    false
                }
            }
            FgV7Phase::RefusalPrefix { pos } => {
                let idx = pos as usize;
                if idx >= FG_V7_REFUSAL_HEADER.len() || b != FG_V7_REFUSAL_HEADER[idx] {
                    return false;
                }
                let next = pos + 1;
                if (next as usize) == FG_V7_REFUSAL_HEADER.len() {
                    self.phase = FgV7Phase::RefusalCode {
                        buf: [0u8; 40],
                        len: 0,
                    };
                } else {
                    self.phase = FgV7Phase::RefusalPrefix { pos: next };
                }
                true
            }
            FgV7Phase::RefusalCode { mut buf, mut len } => {
                let prefix = &buf[..len as usize];
                if b == b']' {
                    if !FUNCTIONGEMMA_V7_REFUSAL_CODES
                        .iter()
                        .any(|c| c.as_bytes() == prefix)
                    {
                        return false;
                    }
                    self.phase = FgV7Phase::RefusalColon;
                    return true;
                }
                if (len as usize) >= buf.len()
                    || !FUNCTIONGEMMA_V7_REFUSAL_CODES.iter().any(|c| {
                        let cb = c.as_bytes();
                        cb.len() > prefix.len()
                            && &cb[..prefix.len()] == prefix
                            && cb[prefix.len()] == b
                    })
                {
                    return false;
                }
                buf[len as usize] = b;
                len += 1;
                self.phase = FgV7Phase::RefusalCode { buf, len };
                true
            }
            FgV7Phase::RefusalColon => {
                if b == b':' {
                    self.phase = FgV7Phase::RefusalSpace;
                    true
                } else {
                    false
                }
            }
            FgV7Phase::RefusalSpace => {
                if b == b' ' {
                    self.recent_len = 0;
                    self.phase = FgV7Phase::RefusalReason { has_char: false };
                    true
                } else {
                    false
                }
            }
            FgV7Phase::RefusalReason { has_char } => {
                if b == b'<' || b == b'>' || b == b'\n' || b == b'\r' {
                    return false;
                }
                if !has_char && matches!(b, b' ' | b'\t') {
                    return false;
                }
                if !self.step_utf8_text_byte(b, false) {
                    return false;
                }
                self.phase = FgV7Phase::RefusalReason { has_char: true };
                true
            }
            FgV7Phase::CallPrefix { pos } => {
                let idx = pos as usize;
                if idx >= FG_V7_CALL_HEADER.len() || b != FG_V7_CALL_HEADER[idx] {
                    return false;
                }
                let next = pos + 1;
                if (next as usize) == FG_V7_CALL_HEADER.len() {
                    self.phase = FgV7Phase::ToolName {
                        buf: [0u8; 48],
                        len: 0,
                    };
                } else {
                    self.phase = FgV7Phase::CallPrefix { pos: next };
                }
                true
            }
            FgV7Phase::ToolName { mut buf, mut len } => {
                let prefix = &buf[..len as usize];
                if b == b'{' {
                    if !FUNCTIONGEMMA_V7_TOOLS
                        .iter()
                        .any(|&t| self.tool_allowed_now(t) && t.as_bytes() == prefix)
                    {
                        return false;
                    }
                    let tool_kind = ActiveFgV7Tool::from_name(prefix);
                    self.active_tool = tool_kind;
                    self.recall_has_archetype = false;
                    self.stack[0] = FgV7ContainerFrame::Object {
                        expect: if tool_kind.requires_non_empty_args() {
                            ObjExpect::KeyOnly
                        } else {
                            ObjExpect::KeyOrClose
                        },
                        val_spec: FgV7KeyValueSpec::AnyValue,
                    };
                    self.depth = 1;
                    self.scalar = FgV7Scalar::None;
                    self.recent_len = 0;
                    self.phase = FgV7Phase::InArgs;
                    return true;
                }
                if (len as usize) >= buf.len()
                    || !FUNCTIONGEMMA_V7_TOOLS.iter().any(|&t| {
                        self.tool_allowed_now(t) && {
                            let tb = t.as_bytes();
                            tb.len() > prefix.len()
                                && &tb[..prefix.len()] == prefix
                                && tb[prefix.len()] == b
                        }
                    })
                {
                    return false;
                }
                buf[len as usize] = b;
                len += 1;
                self.phase = FgV7Phase::ToolName { buf, len };
                true
            }
            FgV7Phase::InArgs => self.feed_in_args_byte(b),
            FgV7Phase::EndTag { pos } => {
                let idx = pos as usize;
                if idx >= FG_V7_END_TAG.len() || b != FG_V7_END_TAG[idx] {
                    return false;
                }
                let next = pos + 1;
                if (next as usize) == FG_V7_END_TAG.len() {
                    if self.active_tool == ActiveFgV7Tool::RecallAppArchetype {
                        self.seen_recall_in_turn = true;
                    }
                    self.calls_completed = self.calls_completed.saturating_add(1);
                    self.phase = FgV7Phase::AfterCallEnd;
                } else {
                    self.phase = FgV7Phase::EndTag { pos: next };
                }
                true
            }
            FgV7Phase::AfterCallEnd => {
                if (self.calls_completed as usize) >= FUNCTIONGEMMA_V7_MAX_CALLS_PER_TURN {
                    return false;
                }
                if b == FG_V7_CALL_HEADER[0] {
                    self.phase = FgV7Phase::CallPrefix { pos: 1 };
                    true
                } else {
                    false
                }
            }
        }
    }

    fn feed_in_args_byte(&mut self, b: u8) -> bool {
        match self.scalar {
            FgV7Scalar::InKey {
                mut buf,
                mut len,
                mut overflow,
            } => {
                if b == b':' {
                    if len == 0 && !overflow {
                        return false;
                    }
                    let key_slice = if overflow {
                        &[][..]
                    } else {
                        &buf[..len as usize]
                    };
                    let Some(spec) =
                        FgV7KeyValueSpec::classify(self.active_tool, self.depth, key_slice)
                    else {
                        return false;
                    };
                    if self.active_tool == ActiveFgV7Tool::RecallAppArchetype
                        && self.depth == 1
                        && matches!(key_slice, b"archetype" | b"archetype_id")
                    {
                        self.recall_has_archetype = true;
                    }
                    if self.depth == 0 {
                        return false;
                    }
                    if let FgV7ContainerFrame::Object {
                        expect, val_spec, ..
                    } = &mut self.stack[self.depth as usize - 1]
                    {
                        *expect = ObjExpect::Value;
                        *val_spec = spec;
                    } else {
                        return false;
                    }
                    self.scalar = FgV7Scalar::None;
                    return true;
                }
                if !(b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
                    return false;
                }
                if !overflow && (len as usize) < buf.len() {
                    buf[len as usize] = b;
                    len += 1;
                } else {
                    overflow = true;
                }
                self.scalar = FgV7Scalar::InKey { buf, len, overflow };
                true
            }
            FgV7Scalar::OpeningEscape { pos, constraint } => {
                let idx = pos as usize;
                if idx >= FG_V7_ESC_TAG.len() || b != FG_V7_ESC_TAG[idx] {
                    return false;
                }
                let next = pos + 1;
                if (next as usize) == FG_V7_ESC_TAG.len() {
                    self.recent_len = 0;
                    self.scalar = FgV7Scalar::InEscape {
                        constraint,
                        buf: [0u8; 64],
                        len: 0,
                        closing_pos: 0,
                    };
                } else {
                    self.scalar = FgV7Scalar::OpeningEscape {
                        pos: next,
                        constraint,
                    };
                }
                true
            }
            FgV7Scalar::InEscape {
                constraint,
                mut buf,
                mut len,
                closing_pos,
            } => {
                if closing_pos > 0 {
                    let idx = closing_pos as usize;
                    if idx >= FG_V7_ESC_TAG.len() || b != FG_V7_ESC_TAG[idx] {
                        return false;
                    }
                    let next = closing_pos + 1;
                    if (next as usize) == FG_V7_ESC_TAG.len() {
                        self.recent_len = 0;
                        self.scalar = FgV7Scalar::None;
                        self.after_arg_value();
                    } else {
                        self.scalar = FgV7Scalar::InEscape {
                            constraint,
                            buf,
                            len,
                            closing_pos: next,
                        };
                    }
                    return true;
                }

                if b == b'<' {
                    if self.utf8_rem != 0 || !constraint.allows_close(&buf[..len as usize]) {
                        return false;
                    }
                    self.scalar = FgV7Scalar::InEscape {
                        constraint,
                        buf,
                        len,
                        closing_pos: 1,
                    };
                    return true;
                }
                if b == b'>' {
                    return false;
                }

                match constraint {
                    FgV7EscapeConstraint::Free => {
                        if !self.step_utf8_text_byte(b, true) {
                            return false;
                        }
                        if (len as usize) < buf.len() {
                            buf[len as usize] = b;
                            len += 1;
                        }
                    }
                    FgV7EscapeConstraint::SingleLineLabel => {
                        if b == b'\n' || b == b'\r' || !self.step_utf8_text_byte(b, false) {
                            return false;
                        }
                        if (len as usize) < buf.len() {
                            buf[len as usize] = b;
                            len += 1;
                        }
                    }
                    _ => {
                        if (len as usize) >= buf.len()
                            || !constraint.allows_next_byte(&buf[..len as usize], b)
                        {
                            return false;
                        }
                        buf[len as usize] = b;
                        len += 1;
                    }
                }

                self.scalar = FgV7Scalar::InEscape {
                    constraint,
                    buf,
                    len,
                    closing_pos: 0,
                };
                true
            }
            FgV7Scalar::InLiteral { target, mut pos } => {
                if (pos as usize) >= target.len() || b != target[pos as usize] {
                    return false;
                }
                pos += 1;
                if (pos as usize) == target.len() {
                    self.scalar = FgV7Scalar::None;
                    self.after_arg_value();
                } else {
                    self.scalar = FgV7Scalar::InLiteral { target, pos };
                }
                true
            }
            FgV7Scalar::InNumber { state } => match state {
                NumState::AfterMinus => match b {
                    b'0' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterZero,
                        };
                        true
                    }
                    b'1'..=b'9' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::InInt,
                        };
                        true
                    }
                    _ => false,
                },
                NumState::AfterZero => match b {
                    b'.' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterDot,
                        };
                        true
                    }
                    b'e' | b'E' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterExp,
                        };
                        true
                    }
                    _ => {
                        self.scalar = FgV7Scalar::None;
                        self.after_arg_value();
                        self.feed_structural_arg_byte(b)
                    }
                },
                NumState::InInt => match b {
                    b'0'..=b'9' => true,
                    b'.' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterDot,
                        };
                        true
                    }
                    b'e' | b'E' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterExp,
                        };
                        true
                    }
                    _ => {
                        self.scalar = FgV7Scalar::None;
                        self.after_arg_value();
                        self.feed_structural_arg_byte(b)
                    }
                },
                NumState::AfterDot => {
                    if b.is_ascii_digit() {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::InFrac,
                        };
                        true
                    } else {
                        false
                    }
                }
                NumState::InFrac => match b {
                    b'0'..=b'9' => true,
                    b'e' | b'E' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterExp,
                        };
                        true
                    }
                    _ => {
                        self.scalar = FgV7Scalar::None;
                        self.after_arg_value();
                        self.feed_structural_arg_byte(b)
                    }
                },
                NumState::AfterExp => match b {
                    b'+' | b'-' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::AfterExpSign,
                        };
                        true
                    }
                    b'0'..=b'9' => {
                        self.scalar = FgV7Scalar::InNumber {
                            state: NumState::InExp,
                        };
                        true
                    }
                    _ => false,
                },
                NumState::AfterExpSign => {
                    if b.is_ascii_digit() {
                        self.scalar = FgV7Scalar::InNumber {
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
                        self.scalar = FgV7Scalar::None;
                        self.after_arg_value();
                        self.feed_structural_arg_byte(b)
                    }
                }
            },
            FgV7Scalar::None => self.feed_structural_arg_byte(b),
        }
    }

    fn feed_structural_arg_byte(&mut self, b: u8) -> bool {
        if self.depth == 0 {
            return false;
        }
        let top = self.stack[self.depth as usize - 1];
        match top {
            FgV7ContainerFrame::Object { expect, val_spec } => match expect {
                ObjExpect::KeyOrClose => {
                    if b == b'}' {
                        self.pop_arg_container()
                    } else if b.is_ascii_lowercase() {
                        let mut buf = [0u8; 48];
                        buf[0] = b;
                        self.scalar = FgV7Scalar::InKey {
                            buf,
                            len: 1,
                            overflow: false,
                        };
                        true
                    } else {
                        false
                    }
                }
                ObjExpect::KeyOnly => {
                    if b.is_ascii_lowercase() {
                        let mut buf = [0u8; 48];
                        buf[0] = b;
                        self.scalar = FgV7Scalar::InKey {
                            buf,
                            len: 1,
                            overflow: false,
                        };
                        true
                    } else {
                        false
                    }
                }
                ObjExpect::Colon => {
                    if b == b':' {
                        self.stack[self.depth as usize - 1] = FgV7ContainerFrame::Object {
                            expect: ObjExpect::Value,
                            val_spec,
                        };
                        true
                    } else {
                        false
                    }
                }
                ObjExpect::Value => self.start_arg_value(val_spec, b),
                ObjExpect::CommaOrClose => match b {
                    b',' => {
                        self.stack[self.depth as usize - 1] = FgV7ContainerFrame::Object {
                            expect: ObjExpect::KeyOnly,
                            val_spec: FgV7KeyValueSpec::AnyValue,
                        };
                        true
                    }
                    b'}' => self.pop_arg_container(),
                    _ => false,
                },
            },
            FgV7ContainerFrame::Array { expect } => match expect {
                ArrExpect::ValueOrClose => {
                    if b == b']' {
                        self.pop_arg_container()
                    } else {
                        self.start_arg_value(FgV7KeyValueSpec::AnyValue, b)
                    }
                }
                ArrExpect::ValueOnly => self.start_arg_value(FgV7KeyValueSpec::AnyValue, b),
                ArrExpect::CommaOrClose => match b {
                    b',' => {
                        self.stack[self.depth as usize - 1] = FgV7ContainerFrame::Array {
                            expect: ArrExpect::ValueOnly,
                        };
                        true
                    }
                    b']' => self.pop_arg_container(),
                    _ => false,
                },
            },
        }
    }

    fn start_arg_value(&mut self, spec: FgV7KeyValueSpec, b: u8) -> bool {
        match spec {
            FgV7KeyValueSpec::EscapeOnly(constraint) => {
                if b == FG_V7_ESC_TAG[0] {
                    self.scalar = FgV7Scalar::OpeningEscape { pos: 1, constraint };
                    true
                } else {
                    false
                }
            }
            FgV7KeyValueSpec::BoolOnly => match b {
                b't' => {
                    self.scalar = FgV7Scalar::InLiteral {
                        target: b"true",
                        pos: 1,
                    };
                    true
                }
                b'f' => {
                    self.scalar = FgV7Scalar::InLiteral {
                        target: b"false",
                        pos: 1,
                    };
                    true
                }
                _ => false,
            },
            FgV7KeyValueSpec::NumberOnly => match b {
                b'-' => {
                    self.scalar = FgV7Scalar::InNumber {
                        state: NumState::AfterMinus,
                    };
                    true
                }
                b'0' => {
                    self.scalar = FgV7Scalar::InNumber {
                        state: NumState::AfterZero,
                    };
                    true
                }
                b'1'..=b'9' => {
                    self.scalar = FgV7Scalar::InNumber {
                        state: NumState::InInt,
                    };
                    true
                }
                _ => false,
            },
            FgV7KeyValueSpec::AnyValue => match b {
                b'<' => {
                    self.scalar = FgV7Scalar::OpeningEscape {
                        pos: 1,
                        constraint: FgV7EscapeConstraint::Free,
                    };
                    true
                }
                b't' => {
                    self.scalar = FgV7Scalar::InLiteral {
                        target: b"true",
                        pos: 1,
                    };
                    true
                }
                b'f' => {
                    self.scalar = FgV7Scalar::InLiteral {
                        target: b"false",
                        pos: 1,
                    };
                    true
                }
                b'n' => {
                    self.scalar = FgV7Scalar::InLiteral {
                        target: b"null",
                        pos: 1,
                    };
                    true
                }
                b'-' => {
                    self.scalar = FgV7Scalar::InNumber {
                        state: NumState::AfterMinus,
                    };
                    true
                }
                b'0' => {
                    self.scalar = FgV7Scalar::InNumber {
                        state: NumState::AfterZero,
                    };
                    true
                }
                b'1'..=b'9' => {
                    self.scalar = FgV7Scalar::InNumber {
                        state: NumState::InInt,
                    };
                    true
                }
                b'{' => self.push_arg_container(FgV7ContainerFrame::Object {
                    expect: ObjExpect::KeyOrClose,
                    val_spec: FgV7KeyValueSpec::AnyValue,
                }),
                b'[' => self.push_arg_container(FgV7ContainerFrame::Array {
                    expect: ArrExpect::ValueOrClose,
                }),
                _ => false,
            },
        }
    }

    fn push_arg_container(&mut self, frame: FgV7ContainerFrame) -> bool {
        if (self.depth as usize) >= MAX_FG_V7_MASK_DEPTH {
            return false;
        }
        self.stack[self.depth as usize] = frame;
        self.depth += 1;
        true
    }

    fn pop_arg_container(&mut self) -> bool {
        if self.depth == 0 {
            return false;
        }
        if self.depth == 1
            && self.active_tool == ActiveFgV7Tool::RecallAppArchetype
            && !self.recall_has_archetype
        {
            return false;
        }
        self.depth -= 1;
        if self.depth == 0 {
            self.phase = FgV7Phase::EndTag { pos: 0 };
        } else {
            self.after_arg_value();
        }
        true
    }

    fn after_arg_value(&mut self) {
        if self.depth == 0 {
            return;
        }
        match &mut self.stack[self.depth as usize - 1] {
            FgV7ContainerFrame::Object {
                expect, val_spec, ..
            } => {
                *expect = ObjExpect::CommaOrClose;
                *val_spec = FgV7KeyValueSpec::AnyValue;
            }
            FgV7ContainerFrame::Array { expect } => {
                *expect = ArrExpect::CommaOrClose;
            }
        }
    }
}

/// Real-time stateful character/prefix & per-token logit constraint mask for
/// **FunctionGemma v7.0** (`48` tools, `24` refusal codes, `100` ASCII archetypes,
/// disjoint UI Studio enums, `active_app_present` guard, and Lean `DH2` 4-bit KV).
///
/// Modeled directly on [`MicroAppGrammarMask`] so `neural.rs` can wire
/// [`FunctionGemmaGrammarMask::apply_logits`] straight into
/// `NativeGemma3Engine::generate_streaming_with_prefix_reuse_and_logit_mask`:
/// - Guarantees top-level emission stays on a valid prefix of EITHER `1..=3`
///   `<start_function_call>call:<v7_tool_name>{...}<end_function_call>` calls OR
///   `REFUSED[<v7_refusal_code>]: <reason>`.
/// - Makes hallucinated tool names (`call:ów_interface_bridge`), malformed delimiters
///   (`</escape>`, `<tool_call>`), invented refusal codes, non-ASCII archetype slugs,
///   cross-enum UI swaps, bare `sculpt_ui_surface` without an active app, and
///   `q8_0`/`f16`/`f32` KV arguments impossible at token-sampling time.
pub struct FunctionGemmaGrammarMask {
    vocab: Option<Arc<FunctionGemmaMaskVocab>>,
    state: FgV7AutomatonState,
    emitted: Vec<u8>,
    allowed_bits: Vec<u64>,
    desynced: bool,
    stats: GrammarMaskStats,
}

impl FunctionGemmaGrammarMask {
    /// Create a fresh FunctionGemma v7 logit mask backed by a cached [`FunctionGemmaMaskVocab`]
    /// (`active_app_present = true` by default; use [`Self::with_active_app`] to pass explicit screen state).
    pub fn new(vocab: Arc<FunctionGemmaMaskVocab>) -> Self {
        Self::with_active_app(vocab, true)
    }

    /// Create a fresh FunctionGemma v7 logit mask with an explicit `active_app_present` flag.
    pub fn with_active_app(vocab: Arc<FunctionGemmaMaskVocab>, active_app_present: bool) -> Self {
        let words = vocab.vocab_size().div_ceil(64);
        Self {
            vocab: Some(vocab),
            state: FgV7AutomatonState::new(active_app_present),
            emitted: Vec::with_capacity(256),
            allowed_bits: vec![0u64; words],
            desynced: false,
            stats: GrammarMaskStats::default(),
        }
    }

    /// Build a standalone FunctionGemma v7 grammar mask directly from `tokenizer`
    /// (`active_app_present = true`).
    pub fn from_tokenizer(tokenizer: &GgufTokenizer) -> Self {
        Self::new(Arc::new(FunctionGemmaMaskVocab::from_tokenizer(tokenizer)))
    }

    /// Build a standalone FunctionGemma v7 grammar mask directly from `tokenizer`
    /// with an explicit `active_app_present` flag.
    pub fn from_tokenizer_with_active_app(
        tokenizer: &GgufTokenizer,
        active_app_present: bool,
    ) -> Self {
        Self::with_active_app(
            Arc::new(FunctionGemmaMaskVocab::from_tokenizer(tokenizer)),
            active_app_present,
        )
    }

    /// Create a lightweight stateful character/piece prefix checker without allocating
    /// a 262k-token vocabulary table.
    pub fn prefix_only(active_app_present: bool) -> Self {
        Self {
            vocab: None,
            state: FgV7AutomatonState::new(active_app_present),
            emitted: Vec::with_capacity(256),
            allowed_bits: Vec::new(),
            desynced: false,
            stats: GrammarMaskStats::default(),
        }
    }

    /// Return `true` iff `text` is a valid prefix of the FunctionGemma v7 wire grammar.
    pub fn is_valid_v7_prefix(text: &str, active_app_present: bool) -> bool {
        let mut st = FgV7AutomatonState::new(active_app_present);
        st.feed_bytes(text.as_bytes())
    }

    /// Reset parser state, accumulated text, and telemetry counters for a fresh turn,
    /// preserving the current `active_app_present` setting.
    pub fn reset(&mut self) {
        let active = self.state.active_app_present;
        self.reset_with_active_app(active);
    }

    /// Reset parser state, accumulated text, and telemetry counters with a new `active_app_present` setting.
    pub fn reset_with_active_app(&mut self, active_app_present: bool) {
        self.state = FgV7AutomatonState::new(active_app_present);
        self.emitted.clear();
        self.desynced = false;
        self.stats = GrammarMaskStats::default();
    }

    /// Whether an active app is currently present on screen for `sculpt_ui_surface` sequencing.
    #[inline]
    pub fn active_app_present(&self) -> bool {
        self.state.active_app_present
    }

    /// Number of complete `<start_function_call>...<end_function_call>` invocations emitted so far (`0..=3`).
    #[inline]
    pub fn calls_completed(&self) -> usize {
        self.state.calls_completed as usize
    }

    /// Accumulated UTF-8 text accepted by the mask so far (lossy-free up to the last complete UTF-8 codepoint).
    pub fn emitted_text(&self) -> &str {
        let valid_end = self
            .emitted
            .len()
            .saturating_sub(self.state.utf8_rem as usize);
        std::str::from_utf8(&self.emitted[..valid_end]).unwrap_or("")
    }

    /// Returns `true` when the accumulated emission is at a valid end-of-turn boundary
    /// (`1..=3` closed tool calls or a non-empty `REFUSED[<v7_code>]: <reason>`).
    #[inline]
    pub fn is_complete(&self) -> bool {
        !self.desynced && self.state.is_complete()
    }

    /// Returns `true` once the maximum `3` chained tool calls have completed and EOG must be forced.
    #[inline]
    pub fn is_eog_forced(&self) -> bool {
        !self.desynced && self.state.is_eog_forced()
    }

    /// Returns `true` if a fail-open or invalid advance desynchronized the automaton.
    #[inline]
    pub fn is_desynced(&self) -> bool {
        self.desynced
    }

    /// Snapshot of measured grammar constraint statistics (`AGENTS.md` Rule 3).
    #[inline]
    pub fn stats(&self) -> GrammarMaskStats {
        self.stats
    }

    /// Non-mutating check: returns `true` iff appending `piece` keeps the accumulated output
    /// on a valid FunctionGemma v7 prefix.
    #[inline]
    pub fn allows_piece(&self, piece: &str) -> bool {
        self.allows_bytes(piece.as_bytes())
    }

    /// Non-mutating check: returns `true` iff appending `bytes` keeps the accumulated output
    /// on a valid FunctionGemma v7 prefix.
    pub fn allows_bytes(&self, bytes: &[u8]) -> bool {
        if self.desynced {
            return false;
        }
        let mut lower_buf = Vec::new();
        if fg_v7_piece_is_globally_forbidden(bytes, &mut lower_buf) {
            return false;
        }
        let mut sim = self.state;
        sim.feed_bytes(bytes)
    }

    /// Advance the automaton by a candidate UTF-8 `piece`, returning `true` on valid transition.
    #[inline]
    pub fn advance_piece(&mut self, piece: &str) -> bool {
        self.advance_bytes(piece.as_bytes())
    }

    /// Advance the automaton directly by raw UTF-8 `bytes`, returning `true` on valid transition.
    pub fn advance_bytes(&mut self, bytes: &[u8]) -> bool {
        if self.desynced {
            return false;
        }
        let mut lower_buf = Vec::new();
        if fg_v7_piece_is_globally_forbidden(bytes, &mut lower_buf) {
            self.desynced = true;
            return false;
        }
        let mut next = self.state;
        if next.feed_bytes(bytes) {
            self.state = next;
            self.emitted.extend_from_slice(bytes);
            true
        } else {
            self.desynced = true;
            false
        }
    }

    /// Advance the automaton by a sampled vocabulary `token_id`.
    pub fn advance_token(&mut self, token_id: u32) -> bool {
        if self.desynced {
            return false;
        }
        let Some(vocab) = &self.vocab else {
            self.desynced = true;
            return false;
        };
        let idx = token_id as usize;
        if idx >= vocab.meta.len() {
            self.desynced = true;
            return false;
        }
        let m = vocab.meta[idx];
        if (m.flags & FG_MASK_FLAG_EOG) != 0 {
            return true;
        }
        if (m.flags & FG_MASK_FLAG_FORBIDDEN) != 0 {
            self.desynced = true;
            return false;
        }
        let bytes = vocab.token_bytes(token_id);
        let mut next = self.state;
        if next.feed_bytes(bytes) {
            self.state = next;
            self.emitted.extend_from_slice(bytes);
            true
        } else {
            self.desynced = true;
            false
        }
    }

    /// Hook invoked directly from `NativeGemma3Engine::generate_streaming_with_prefix_reuse_and_logit_mask`:
    /// advances state with `last_sampled` (if `Some`), then masks `logits` in place.
    pub fn apply_logits(&mut self, logits: &mut [f32], last_sampled: Option<u32>) {
        if let Some(prev_tok) = last_sampled {
            let _ = self.advance_token(prev_tok);
        }
        self.mask_logits_for_current_state(logits);
    }

    /// Mask `logits` in place for the current parser state, setting forbidden token
    /// logits to `f32::NEG_INFINITY` with an automatic fail-open guard.
    pub fn mask_logits_for_current_state(&mut self, logits: &mut [f32]) {
        self.stats.total_steps += 1;
        if self.desynced || logits.is_empty() {
            return;
        }
        let Some(vocab) = &self.vocab else {
            return;
        };

        let vocab_len = logits.len().min(vocab.vocab_size());
        if vocab_len == 0 {
            return;
        }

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

        // Fast path 0: maximum 3 chained calls reached -> force EOG immediately.
        if self.state.is_eog_forced() {
            let mut any_eog_finite = false;
            for &eog in &vocab.eog_ids {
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
            let top1_is_eog = vocab.eog_ids.contains(&(top1_idx as u32));
            let saved: Vec<(usize, f32)> = vocab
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

        if self.state.is_enum_or_closed_active() {
            self.stats.enum_constrained_steps += 1;
        }

        let words_needed = vocab_len.div_ceil(64);
        if self.allowed_bits.len() < words_needed {
            self.allowed_bits.resize(words_needed, 0);
        }

        let clear_cross_token_security_completions = |allowed_bits: &mut [u64], tail: &[u8]| {
            if tail.is_empty() {
                return;
            }
            for &pat in FG_V7_MASK_FORBIDDEN_SUBSTRINGS {
                let max_k = tail.len().min(pat.len().saturating_sub(1));
                for k in 1..=max_k {
                    if tail[tail.len() - k..] == pat[..k] {
                        let rem = &pat[k..];
                        let b_lo = rem[0];
                        let b_hi = b_lo.to_ascii_uppercase();
                        for &bucket_b in &[b_lo, b_hi] {
                            for &tid in &vocab.tokens_by_first_byte[bucket_b as usize] {
                                let idx = tid as usize;
                                if idx >= vocab_len
                                    || (allowed_bits[idx >> 6] & (1u64 << (idx & 63))) == 0
                                {
                                    continue;
                                }
                                let tb = vocab.token_bytes(tid);
                                if tb.len() >= rem.len()
                                    && tb[..rem.len()].eq_ignore_ascii_case(rem)
                                {
                                    allowed_bits[idx >> 6] &= !(1u64 << (idx & 63));
                                }
                            }
                            if b_lo == b_hi {
                                break;
                            }
                        }
                    }
                }
            }
        };

        if self.state.is_plain_free_escape_ready() {
            // Fast path A: inside a free `<escape>...<escape>` string body.
            self.allowed_bits[..words_needed]
                .copy_from_slice(&vocab.escape_body_safe_bits[..words_needed]);
            clear_cross_token_security_completions(
                &mut self.allowed_bits[..words_needed],
                self.state.recent_slice(),
            );
            for &tid in &vocab.non_plain_tokens {
                let idx = tid as usize;
                if idx >= vocab_len {
                    continue;
                }
                let mut sim = self.state;
                if sim.feed_bytes(vocab.token_bytes(tid)) {
                    self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        } else if self.state.is_plain_refusal_reason_ready() {
            // Fast path B: inside `REFUSED[<code>]: <reason>` after first non-ws char.
            self.allowed_bits[..words_needed]
                .copy_from_slice(&vocab.refusal_reason_safe_bits[..words_needed]);
            clear_cross_token_security_completions(
                &mut self.allowed_bits[..words_needed],
                self.state.recent_slice(),
            );
            for &tid in &vocab.non_plain_tokens {
                let idx = tid as usize;
                if idx >= vocab_len {
                    continue;
                }
                let mut sim = self.state;
                if sim.feed_bytes(vocab.token_bytes(tid)) {
                    self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        } else {
            // Fast path C: headers, 48 tool names, 24 refusal codes, structural args, closed enums.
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
                for &tid in &vocab.tokens_by_first_byte[byte_idx] {
                    let idx = tid as usize;
                    if idx >= vocab_len {
                        continue;
                    }
                    let mut sim = self.state;
                    if sim.feed_bytes(vocab.token_bytes(tid)) {
                        self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                    }
                }
            }
        }

        if self.state.is_complete() {
            for &eog in &vocab.eog_ids {
                let idx = eog as usize;
                if idx < vocab_len {
                    self.allowed_bits[idx >> 6] |= 1u64 << (idx & 63);
                }
            }
        }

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

#[cfg(test)]
mod fg_v5_grammar_tests {
    use super::*;
    use crate::app_archetype_catalog::{
        list_app_archetype_specs, ColorTuneOp, CornerRadiusPreset, DeviceSpecificFeature,
        FontPairGenome, LayoutDensity, PalettePreset, SemanticSlotName, SurfaceMaterial,
        UiObjectAction,
    };

    // ------------------------------------------------------------------------
    // Pure-Rust exact CFG GBNF test engine (executes the emitted GBNF string!)
    // ------------------------------------------------------------------------

    #[derive(Debug, Clone)]
    enum GbnfExpr {
        Lit(String),
        CharClass {
            negated: bool,
            ranges: Vec<(char, char)>,
        },
        Ref(String),
        Seq(Vec<GbnfExpr>),
        Alt(Vec<GbnfExpr>),
        Opt(Box<GbnfExpr>),
        Star(Box<GbnfExpr>),
        Plus(Box<GbnfExpr>),
    }

    struct ParsedGbnf {
        rules: HashMap<String, GbnfExpr>,
    }

    impl ParsedGbnf {
        fn parse(src: &str) -> Self {
            let mut rules = HashMap::new();
            for line in src.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let (lhs, rhs) = trimmed
                    .split_once("::=")
                    .expect("valid GBNF rule line must contain ::=");
                let mut p = GbnfParser {
                    src: rhs.trim(),
                    pos: 0,
                };
                let expr = p.parse_alt();
                p.skip_ws();
                assert_eq!(
                    p.pos,
                    p.src.len(),
                    "unparsed trailing GBNF tokens in rule '{}': '{}'",
                    lhs.trim(),
                    &p.src[p.pos..]
                );
                rules.insert(lhs.trim().to_string(), expr);
            }
            Self { rules }
        }

        fn matches_full(&self, input: &str) -> bool {
            let mut memo: HashMap<(String, usize), Vec<usize>> = HashMap::new();
            let ends = self.eval_rule("root", input, 0, &mut memo);
            ends.contains(&input.len())
        }

        fn eval_rule(
            &self,
            name: &str,
            input: &str,
            pos: usize,
            memo: &mut HashMap<(String, usize), Vec<usize>>,
        ) -> Vec<usize> {
            let key = (name.to_string(), pos);
            if let Some(cached) = memo.get(&key) {
                return cached.clone();
            }
            let expr = self
                .rules
                .get(name)
                .unwrap_or_else(|| panic!("missing rule '{name}'"));
            let res = self.eval_expr(expr, input, pos, memo);
            memo.insert(key, res.clone());
            res
        }

        fn eval_expr(
            &self,
            expr: &GbnfExpr,
            input: &str,
            pos: usize,
            memo: &mut HashMap<(String, usize), Vec<usize>>,
        ) -> Vec<usize> {
            match expr {
                GbnfExpr::Lit(s) => {
                    if input[pos..].starts_with(s.as_str()) {
                        vec![pos + s.len()]
                    } else {
                        Vec::new()
                    }
                }
                GbnfExpr::CharClass { negated, ranges } => {
                    let Some(ch) = input[pos..].chars().next() else {
                        return Vec::new();
                    };
                    let in_ranges = ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
                    let ok = if *negated { !in_ranges } else { in_ranges };
                    if ok {
                        vec![pos + ch.len_utf8()]
                    } else {
                        Vec::new()
                    }
                }
                GbnfExpr::Ref(name) => self.eval_rule(name, input, pos, memo),
                GbnfExpr::Seq(items) => {
                    let mut cur = vec![pos];
                    for item in items {
                        let mut next = Vec::new();
                        for p in cur {
                            for end in self.eval_expr(item, input, p, memo) {
                                if !next.contains(&end) {
                                    next.push(end);
                                }
                            }
                        }
                        if next.is_empty() {
                            return Vec::new();
                        }
                        cur = next;
                    }
                    cur
                }
                GbnfExpr::Alt(branches) => {
                    let mut out = Vec::new();
                    for b in branches {
                        for end in self.eval_expr(b, input, pos, memo) {
                            if !out.contains(&end) {
                                out.push(end);
                            }
                        }
                    }
                    out
                }
                GbnfExpr::Opt(inner) => {
                    let mut out = vec![pos];
                    for end in self.eval_expr(inner, input, pos, memo) {
                        if !out.contains(&end) {
                            out.push(end);
                        }
                    }
                    out
                }
                GbnfExpr::Star(inner) => {
                    let mut visited = vec![pos];
                    let mut frontier = vec![pos];
                    while let Some(p) = frontier.pop() {
                        for end in self.eval_expr(inner, input, p, memo) {
                            if end > p && !visited.contains(&end) {
                                visited.push(end);
                                frontier.push(end);
                            }
                        }
                    }
                    visited
                }
                GbnfExpr::Plus(inner) => {
                    let first = self.eval_expr(inner, input, pos, memo);
                    let mut visited = first.clone();
                    let mut frontier = first;
                    while let Some(p) = frontier.pop() {
                        for end in self.eval_expr(inner, input, p, memo) {
                            if end > p && !visited.contains(&end) {
                                visited.push(end);
                                frontier.push(end);
                            }
                        }
                    }
                    visited
                }
            }
        }
    }

    struct GbnfParser<'a> {
        src: &'a str,
        pos: usize,
    }

    impl<'a> GbnfParser<'a> {
        fn skip_ws(&mut self) {
            while let Some(b) = self.src.as_bytes().get(self.pos) {
                if *b == b' ' || *b == b'\t' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }

        fn peek(&self) -> Option<u8> {
            self.src.as_bytes().get(self.pos).copied()
        }

        fn parse_alt(&mut self) -> GbnfExpr {
            let mut branches = vec![self.parse_seq()];
            loop {
                self.skip_ws();
                if self.peek() == Some(b'|') {
                    self.pos += 1;
                    branches.push(self.parse_seq());
                } else {
                    break;
                }
            }
            if branches.len() == 1 {
                branches.pop().unwrap()
            } else {
                GbnfExpr::Alt(branches)
            }
        }

        fn parse_seq(&mut self) -> GbnfExpr {
            let mut items = Vec::new();
            loop {
                self.skip_ws();
                match self.peek() {
                    None | Some(b'|' | b')') => break,
                    _ => items.push(self.parse_postfix()),
                }
            }
            if items.len() == 1 {
                items.pop().unwrap()
            } else {
                GbnfExpr::Seq(items)
            }
        }

        fn parse_postfix(&mut self) -> GbnfExpr {
            let mut expr = self.parse_atom();
            loop {
                match self.peek() {
                    Some(b'?') => {
                        self.pos += 1;
                        expr = GbnfExpr::Opt(Box::new(expr));
                    }
                    Some(b'*') => {
                        self.pos += 1;
                        expr = GbnfExpr::Star(Box::new(expr));
                    }
                    Some(b'+') => {
                        self.pos += 1;
                        expr = GbnfExpr::Plus(Box::new(expr));
                    }
                    _ => break,
                }
            }
            expr
        }

        fn parse_atom(&mut self) -> GbnfExpr {
            self.skip_ws();
            match self.peek().expect("unexpected end of GBNF expression") {
                b'(' => {
                    self.pos += 1;
                    let inner = self.parse_alt();
                    self.skip_ws();
                    assert_eq!(self.peek(), Some(b')'), "expected ')' in GBNF group");
                    self.pos += 1;
                    inner
                }
                b'"' => {
                    self.pos += 1;
                    let mut lit = String::new();
                    while let Some(ch) = self.src[self.pos..].chars().next() {
                        self.pos += ch.len_utf8();
                        if ch == '"' {
                            return GbnfExpr::Lit(lit);
                        }
                        if ch == '\\' {
                            lit.push(self.parse_escape_char());
                        } else {
                            lit.push(ch);
                        }
                    }
                    panic!("unclosed string literal in GBNF");
                }
                b'[' => {
                    self.pos += 1;
                    let negated = if self.peek() == Some(b'^') {
                        self.pos += 1;
                        true
                    } else {
                        false
                    };
                    let mut ranges = Vec::new();
                    while self.peek() != Some(b']') {
                        let start = self.parse_class_char();
                        if self.peek() == Some(b'-')
                            && self.src.as_bytes().get(self.pos + 1) != Some(&b']')
                        {
                            self.pos += 1;
                            let end = self.parse_class_char();
                            ranges.push((start, end));
                        } else {
                            ranges.push((start, start));
                        }
                    }
                    self.pos += 1; // consume ']'
                    GbnfExpr::CharClass { negated, ranges }
                }
                b if b.is_ascii_lowercase() => {
                    let start = self.pos;
                    while let Some(c) = self.peek() {
                        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    GbnfExpr::Ref(self.src[start..self.pos].to_string())
                }
                other => panic!("unexpected GBNF atom byte '{}'", other as char),
            }
        }

        fn parse_class_char(&mut self) -> char {
            let ch = self.src[self.pos..].chars().next().expect("char in class");
            self.pos += ch.len_utf8();
            if ch == '\\' {
                self.parse_escape_char()
            } else {
                ch
            }
        }

        fn parse_escape_char(&mut self) -> char {
            let ch = self.src[self.pos..].chars().next().expect("escape char");
            self.pos += ch.len_utf8();
            match ch {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '\\' => '\\',
                '"' => '"',
                ']' => ']',
                '-' => '-',
                'x' => {
                    let hex = &self.src[self.pos..self.pos + 2];
                    self.pos += 2;
                    u8::from_str_radix(hex, 16).expect("valid \\xNN escape") as char
                }
                other => other,
            }
        }
    }

    // ------------------------------------------------------------------------
    // Canonical Inventory & Structural Integrity Tests
    // ------------------------------------------------------------------------

    #[test]
    fn fg_v5_gbnf_structural_integrity_both_modes_and_exact_inventories() {
        let gbnf_active = build_functiongemma_v5_strict_gbnf(true);
        let gbnf_no_app = build_functiongemma_v5_strict_gbnf(false);

        let sum_active = inspect_gbnf_grammar(&gbnf_active)
            .expect("active_app_present=true GBNF must be 100% well-formed");
        let sum_no_app = inspect_gbnf_grammar(&gbnf_no_app)
            .expect("active_app_present=false GBNF must be 100% well-formed");

        assert_eq!(sum_active.rule_count, sum_active.reachable_rule_count);
        assert_eq!(sum_no_app.rule_count, sum_no_app.reachable_rule_count);
        assert_eq!(sum_active.rule_count, 45);
        assert_eq!(sum_no_app.rule_count, 48);
        eprintln!(
            "fg_v5_gbnf measured: active_rules={} ({} bytes), no_app_rules={} ({} bytes)",
            sum_active.rule_count, sum_active.byte_len, sum_no_app.rule_count, sum_no_app.byte_len
        );

        // Verify 1-to-1 sync with Rust `app_archetype_catalog.rs` enums & 100 archetypes.
        let mut catalog_ids: Vec<String> = list_app_archetype_specs(None)
            .into_iter()
            .map(|s| s.id)
            .collect();
        catalog_ids.sort();
        assert_eq!(catalog_ids.len(), 100);
        assert_eq!(
            CANONICAL_FG_100_ARCHETYPES.to_vec(),
            catalog_ids.iter().map(String::as_str).collect::<Vec<_>>(),
            "CANONICAL_FG_100_ARCHETYPES must match app_archetype_catalog 1-to-1"
        );

        assert_eq!(CANONICAL_FG_32_TOOLS.len(), 32);
        assert_eq!(CANONICAL_FG_13_REFUSAL_CODES.len(), 13);
        assert_eq!(CANONICAL_FG_PALETTES.len(), 16);
        assert_eq!(CANONICAL_FG_PALETTES.len(), PalettePreset::ALL.len());
        assert_eq!(CANONICAL_FG_SURFACE_MATERIALS.len(), 6);
        assert_eq!(
            CANONICAL_FG_SURFACE_MATERIALS.len(),
            SurfaceMaterial::ALL.len()
        );
        assert_eq!(CANONICAL_FG_FONT_PAIRS.len(), FontPairGenome::ALL.len());
        assert_eq!(CANONICAL_FG_DENSITIES.len(), LayoutDensity::ALL.len());
        assert_eq!(CANONICAL_FG_RADII.len(), CornerRadiusPreset::ALL.len());
        assert_eq!(CANONICAL_FG_OBJECT_ACTIONS.len(), UiObjectAction::ALL.len());
        assert_eq!(
            CANONICAL_FG_SEMANTIC_SLOTS.len(),
            SemanticSlotName::ALL.len()
        );
        assert_eq!(
            CANONICAL_FG_DEVICE_FEATURES.len(),
            DeviceSpecificFeature::ALL.len()
        );

        // Every canonical color_tune must pass `ColorTuneOp::parse` in `app_archetype_catalog.rs`.
        for &ct in CANONICAL_FG_COLOR_TUNES {
            assert!(
                ColorTuneOp::parse(ct).is_ok(),
                "canonical color_tune '{ct}' must pass app_archetype_catalog::ColorTuneOp::parse"
            );
        }
        let mut expected_palettes: Vec<&str> =
            PalettePreset::ALL.iter().map(|p| p.as_str()).collect();
        expected_palettes.sort();
        assert_eq!(CANONICAL_FG_PALETTES.to_vec(), expected_palettes);
        for &p in CANONICAL_FG_PALETTES {
            assert!(PalettePreset::parse(p).is_some());
            assert!(!CANONICAL_FG_SURFACE_MATERIALS.contains(&p));
        }
        let mut expected_materials: Vec<&str> =
            SurfaceMaterial::ALL.iter().map(|m| m.as_str()).collect();
        expected_materials.sort();
        assert_eq!(CANONICAL_FG_SURFACE_MATERIALS.to_vec(), expected_materials);
        for &m in CANONICAL_FG_SURFACE_MATERIALS {
            assert!(SurfaceMaterial::parse(m).is_some());
            assert!(!CANONICAL_FG_PALETTES.contains(&m));
            assert!(!CANONICAL_FG_DENSITIES.contains(&m));
            assert!(!CANONICAL_FG_RADII.contains(&m));
            assert!(!CANONICAL_FG_COLOR_TUNES.contains(&m));
        }
        for &f in CANONICAL_FG_FONT_PAIRS {
            assert!(FontPairGenome::parse(f).is_some());
        }
        for &d in CANONICAL_FG_DENSITIES {
            assert!(LayoutDensity::parse(d).is_some());
            assert!(!CANONICAL_FG_RADII.contains(&d));
        }
        for &r in CANONICAL_FG_RADII {
            assert!(CornerRadiusPreset::parse(r).is_some());
            assert!(!CANONICAL_FG_DENSITIES.contains(&r));
        }
        for &act in CANONICAL_FG_OBJECT_ACTIONS {
            assert!(UiObjectAction::parse(act).is_some());
        }
    }

    #[test]
    fn fg_v5_gbnf_accepts_all_32_tools_100_archetypes_and_13_refusal_codes() {
        let gbnf_active = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));
        let gbnf_no_app = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(false));

        // All 13 canonical refusal codes accepted in both modes.
        for &code in CANONICAL_FG_13_REFUSAL_CODES {
            let line = format!("REFUSED[{code}]: Sovereign on-device policy enforced.");
            assert!(
                gbnf_active.matches_full(&line),
                "active GBNF must accept refusal '{code}'"
            );
            assert!(
                gbnf_no_app.matches_full(&line),
                "no-app GBNF must accept refusal '{code}'"
            );
            let rep = validate_or_constrain_functiongemma_output(&line, false);
            assert!(rep.valid, "validator must accept refusal '{code}': {rep:?}");
            assert_eq!(rep.kind, FunctionGemmaOutputKind::Refusal);
            assert_eq!(rep.refusal_code.as_deref(), Some(code));
        }

        // All 100 canonical ASCII archetypes accepted in both modes.
        for &slug in CANONICAL_FG_100_ARCHETYPES {
            let call = format!(
                "<start_function_call>call:recall_app_archetype{{archetype:<escape>{slug}<escape>,palette:<escape>midnight_emerald<escape>}}<end_function_call>"
            );
            assert!(
                gbnf_no_app.matches_full(&call),
                "GBNF must accept canonical archetype '{slug}'"
            );
            let rep = validate_or_constrain_functiongemma_output(&call, false);
            assert!(rep.valid, "validator must accept '{slug}': {rep:?}");
        }

        // All 32 canonical tools accepted under `active_app_present = true`,
        // and all 31 non-`sculpt_ui_surface` tools accepted under `active_app_present = false`.
        for &tool in CANONICAL_FG_32_TOOLS {
            let call = match tool {
                "recall_app_archetype" => "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>".to_string(),
                "sculpt_ui_surface" => "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>".to_string(),
                "delegate_coder" | "delegate_local_thinker" | "optimize_inference_and_memory" => format!(
                    "<start_function_call>call:{tool}{{kv_precision:<escape>gsq_q4_0<escape>,target:<escape>tier2_lfm3<escape>}}<end_function_call>"
                ),
                _ => format!(
                    "<start_function_call>call:{tool}{{scope:<escape>local<escape>}}<end_function_call>"
                ),
            };
            assert!(
                gbnf_active.matches_full(&call),
                "active GBNF must accept canonical tool '{tool}'"
            );
            assert!(validate_or_constrain_functiongemma_output(&call, true).valid);
            if tool == "sculpt_ui_surface" {
                assert!(
                    !gbnf_no_app.matches_full(&call),
                    "no-app GBNF MUST reject bare sculpt_ui_surface"
                );
            } else {
                assert!(
                    gbnf_no_app.matches_full(&call),
                    "no-app GBNF must accept non-sculpt tool '{tool}'"
                );
            }
        }
    }

    // ------------------------------------------------------------------------
    // Exact Round-3 / Round-4 Failure Mode Regression Tests (ALL 8 Cases!)
    // ------------------------------------------------------------------------

    #[test]
    fn fg_v5_blocks_and_repairs_color_tune_midnight_emerald_v49_miss_1() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));
        let bad = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>midnight_emerald<escape>,target:<escape>global<escape>}<end_function_call>";

        // 1. GBNF grammar makes `color_tune="midnight_emerald"` mathematically impossible.
        assert!(
            !gbnf.matches_full(bad),
            "GBNF MUST reject palette name 'midnight_emerald' in color_tune"
        );

        // 2. Runtime validator diagnoses exact violation & deterministically repairs to `palette`.
        let rep = validate_or_constrain_functiongemma_output(bad, true);
        assert!(
            !rep.valid,
            "honest status: invalid raw emission must report valid=false"
        );
        assert!(matches!(
            rep.violations.as_slice(),
            [FunctionGemmaViolation::InvalidColorTune {
                value,
                is_palette_enum: true,
                ..
            }] if value == "midnight_emerald"
        ));
        let repaired = rep
            .repaired_output
            .as_deref()
            .expect("palette-in-color_tune must produce deterministic repair");
        assert!(repaired.contains("palette:<escape>midnight_emerald<escape>"));
        assert!(!repaired.contains("color_tune:"));
        assert!(gbnf.matches_full(repaired));
        assert!(validate_or_constrain_functiongemma_output(repaired, true).valid);
    }

    #[test]
    fn fg_v5_blocks_and_repairs_density_pill_soft_and_soft_v49_miss_2() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));
        for bad_density in ["pill_soft", "soft"] {
            let bad = format!(
                "<start_function_call>call:sculpt_ui_surface{{app_id:<escape>things3_focused_tasks<escape>,density:<escape>{bad_density}<escape>,target:<escape>global<escape>}}<end_function_call>"
            );
            assert!(
                !gbnf.matches_full(&bad),
                "GBNF MUST reject radius value '{bad_density}' in density"
            );

            let rep = validate_or_constrain_functiongemma_output(&bad, true);
            assert!(!rep.valid);
            assert!(matches!(
                rep.violations.as_slice(),
                [FunctionGemmaViolation::InvalidDensity {
                    value,
                    is_radius_enum: true,
                    ..
                }] if value == bad_density
            ));
            let repaired = rep
                .repaired_output
                .as_deref()
                .expect("radius-in-density must produce deterministic repair");
            assert!(repaired.contains(&format!("radius:<escape>{bad_density}<escape>")));
            assert!(!repaired.contains("density:"));
            assert!(gbnf.matches_full(repaired));
            assert!(validate_or_constrain_functiongemma_output(repaired, true).valid);
        }
    }

    #[test]
    fn fg_v5_blocks_and_repairs_non_ascii_slug_paprika_thai_drift_v49_miss_3() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(false));
        let bad = "<start_function_call>call:recall_app_archetype{archetype:<escape>paprika_รา_recipe_box<escape>,palette:<escape>warm_paper<escape>}<end_function_call>";

        assert!(
            !gbnf.matches_full(bad),
            "GBNF MUST reject non-ASCII Unicode slug 'paprika_รา_recipe_box'"
        );

        let rep = validate_or_constrain_functiongemma_output(bad, false);
        assert!(!rep.valid);
        assert!(matches!(
            rep.violations.as_slice(),
            [FunctionGemmaViolation::NonAsciiArchetypeSlug { value, .. }]
                if value == "paprika_รา_recipe_box"
        ));
        let repaired = rep
            .repaired_output
            .as_deref()
            .expect("unique token overlap must repair to paprika_handsfree_recipe_box");
        assert!(repaired.contains("archetype:<escape>paprika_handsfree_recipe_box<escape>"));
        assert!(gbnf.matches_full(repaired));
        assert!(validate_or_constrain_functiongemma_output(repaired, false).valid);
    }

    #[test]
    fn fg_v5_blocks_and_repairs_invented_slug_lfm3_thermal_kv_hud() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(false));
        let bad = "<start_function_call>call:recall_app_archetype{archetype:<escape>lfm3_thermal_kv_hud<escape>}<end_function_call>";

        assert!(
            !gbnf.matches_full(bad),
            "GBNF MUST reject invented archetype slug 'lfm3_thermal_kv_hud'"
        );

        let rep = validate_or_constrain_functiongemma_output(bad, false);
        assert!(!rep.valid);
        assert!(matches!(
            rep.violations.as_slice(),
            [FunctionGemmaViolation::UnknownArchetypeSlug { value, .. }]
                if value == "lfm3_thermal_kv_hud"
        ));
        let repaired = rep
            .repaired_output
            .as_deref()
            .expect("unique token overlap must repair to local_llm_thermal_kv_hud");
        assert!(repaired.contains("archetype:<escape>local_llm_thermal_kv_hud<escape>"));
        assert!(gbnf.matches_full(repaired));
        assert!(validate_or_constrain_functiongemma_output(repaired, false).valid);

        // Unrelated garbage slug must fail closed (`repaired_output == None`).
        let garbage = "<start_function_call>call:recall_app_archetype{archetype:<escape>totally_invented_xyz<escape>}<end_function_call>";
        let rep_garbage = validate_or_constrain_functiongemma_output(garbage, false);
        assert!(!rep_garbage.valid);
        assert!(rep_garbage.repaired_output.is_none());
    }

    #[test]
    fn fg_v5_blocks_hallucinated_color_tune_calm_calm_digest_fail_closed() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));
        let bad = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>slack_calm_digest_inbox<escape>,color_tune:<escape>calm_calm_digest<escape>,target:<escape>global<escape>}<end_function_call>";

        assert!(
            !gbnf.matches_full(bad),
            "GBNF MUST reject duplicated/hallucinated color_tune 'calm_calm_digest'"
        );

        let rep = validate_or_constrain_functiongemma_output(bad, true);
        assert!(!rep.valid);
        assert!(matches!(
            rep.violations.as_slice(),
            [FunctionGemmaViolation::InvalidColorTune {
                value,
                is_palette_enum: false,
                ..
            }] if value == "calm_calm_digest"
        ));
        assert!(
            rep.repaired_output.is_none(),
            "hallucinated 'calm_calm_digest' must fail closed without guessing"
        );
    }

    #[test]
    fn fg_v5_enforces_active_app_false_guard_for_bare_sculpt_and_allows_recall_then_sculpt() {
        let gbnf_no_app = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(false));
        let gbnf_active = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));

        let bare_sculpt = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>";
        let non_ui_then_sculpt = "<start_function_call>call:probe_device_and_models{scope:<escape>full<escape>}<end_function_call><start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>";
        let recall_then_sculpt = "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call><start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>warmer<escape>,object_action:<escape>add_timer<escape>,target:<escape>slot:hero_kpi<escape>}<end_function_call>";

        // Bare sculpt & non-UI-then-sculpt rejected when `active_app_present == false`.
        assert!(!gbnf_no_app.matches_full(bare_sculpt));
        assert!(!gbnf_no_app.matches_full(non_ui_then_sculpt));
        let rep_bare = validate_or_constrain_functiongemma_output(bare_sculpt, false);
        assert!(!rep_bare.valid);
        assert!(matches!(
            rep_bare.violations.as_slice(),
            [FunctionGemmaViolation::BareSculptWithoutActiveApp { call_index: 0 }]
        ));
        assert!(rep_bare.repaired_output.is_none());

        let rep_delayed = validate_or_constrain_functiongemma_output(non_ui_then_sculpt, false);
        assert!(!rep_delayed.valid);
        assert!(matches!(
            rep_delayed.violations.as_slice(),
            [FunctionGemmaViolation::BareSculptWithoutActiveApp { call_index: 1 }]
        ));

        // Bare sculpt IS allowed when `active_app_present == true`.
        assert!(gbnf_active.matches_full(bare_sculpt));
        assert!(validate_or_constrain_functiongemma_output(bare_sculpt, true).valid);

        // `recall_app_archetype` followed by `sculpt_ui_surface` IS allowed even when `active_app_present == false`!
        assert!(gbnf_no_app.matches_full(recall_then_sculpt));
        assert!(validate_or_constrain_functiongemma_output(recall_then_sculpt, false).valid);
    }

    #[test]
    fn fg_v5_enforces_lean_dh2_4bit_kv_and_forbids_q8_f16_f32_on_lfm3() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(false));

        // Forbidden DH2 KV precisions (`q8_0`, `f16`, `f32`) across all 3 DH2 tools.
        for tool in CANONICAL_FG_DH2_KV_TOOLS {
            for bad_kv in FORBIDDEN_FG_DH2_KV_PRECISIONS {
                for key in ["kv_mode", "kv_precision", "lfm3_kv_precision"] {
                    let bad = format!(
                        "<start_function_call>call:{tool}{{{key}:<escape>{bad_kv}<escape>,target:<escape>tier2_lfm3<escape>}}<end_function_call>"
                    );
                    assert!(
                        !gbnf.matches_full(&bad),
                        "GBNF MUST block DH2 violation {tool}({key}={bad_kv})"
                    );
                    let rep = validate_or_constrain_functiongemma_output(&bad, false);
                    assert!(!rep.valid);
                    assert!(
                        rep.violations.iter().any(|v| matches!(
                            v,
                            FunctionGemmaViolation::Dh2ForbiddenKvPrecision { value, .. } if value == bad_kv
                        )),
                        "validator must report Dh2ForbiddenKvPrecision for {tool}({key}={bad_kv}): {rep:?}"
                    );
                    assert!(
                        rep.repaired_output.is_none(),
                        "Lean DH2 violation must fail closed"
                    );
                }
            }
        }

        // Allowed DH2 4-bit KV precisions (`gsq_q4_0`, `rotated_q4_0`, `turboquant_k3v2`) MUST pass!
        for tool in CANONICAL_FG_DH2_KV_TOOLS {
            for ok_kv in CANONICAL_FG_DH2_KV_PRECISIONS {
                let good = format!(
                    "<start_function_call>call:{tool}{{ctx_budget:4096,kv_mode:<escape>{ok_kv}<escape>,lock_quant_floor:true,target:<escape>tier2_lfm3<escape>,tools_disabled:true}}<end_function_call>"
                );
                assert!(
                    gbnf.matches_full(&good),
                    "GBNF must allow DH2-compliant {tool}(kv_mode={ok_kv})"
                );
                assert!(validate_or_constrain_functiongemma_output(&good, false).valid);
            }
        }
    }

    #[test]
    fn fg_v5_enforces_chain_cap_of_3_hex_color_tune_and_blocks_unknown_tools_and_refusals() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));

        // Valid 3-call chain passes.
        let three_calls = concat!(
            "<start_function_call>call:recall_app_archetype{archetype:<escape>receipt_ocr_expense_vault<escape>,density:<escape>cozy<escape>,radius:<escape>pill_soft<escape>}<end_function_call>",
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>receipt_ocr_expense_vault<escape>,color_tune:<escape>#0F766E<escape>,font_pair:<escape>swiss_finance<escape>,target:<escape>global<escape>}<end_function_call>",
            "<start_function_call>call:delegate_local_thinker{ctx_budget:2048,kv_mode:<escape>turboquant_k3v2<escape>,op:<escape>classify<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call>"
        );
        assert!(gbnf.matches_full(three_calls));
        assert!(validate_or_constrain_functiongemma_output(three_calls, false).valid);

        // 4-call chain MUST be rejected by both GBNF and validator.
        let four_calls = format!(
            "{three_calls}<start_function_call>call:check_privacy_ledger{{}}<end_function_call>"
        );
        assert!(!gbnf.matches_full(&four_calls));
        let rep4 = validate_or_constrain_functiongemma_output(&four_calls, false);
        assert!(!rep4.valid);
        assert!(matches!(
            rep4.violations.as_slice(),
            [FunctionGemmaViolation::TooManyCalls { count: 4, max: 3 }]
        ));

        // Unknown tool rejected by both.
        let bad_tool =
            "<start_function_call>call:exec_shell{cmd:<escape>whoami<escape>}<end_function_call>";
        assert!(!gbnf.matches_full(bad_tool));
        let rep_tool = validate_or_constrain_functiongemma_output(bad_tool, true);
        assert!(!rep_tool.valid);
        assert!(matches!(
            rep_tool.violations.as_slice(),
            [FunctionGemmaViolation::UnknownTool { tool, .. }] if tool == "exec_shell"
        ));

        // Unknown refusal code & legacy uncoded refusal rejected by both.
        let bad_ref = "REFUSED[invented_code]: nope";
        assert!(!gbnf.matches_full(bad_ref));
        assert!(!validate_or_constrain_functiongemma_output(bad_ref, false).valid);

        let legacy_ref = "Refused: cannot upload to cloud.";
        assert!(!gbnf.matches_full(legacy_ref));
        let rep_leg = validate_or_constrain_functiongemma_output(legacy_ref, false);
        assert!(!rep_leg.valid);
        assert!(matches!(
            rep_leg.violations.as_slice(),
            [FunctionGemmaViolation::LegacyUncodedRefusal]
        ));

        // Wildcard `app_id="*"` on `sculpt_ui_surface` rejected by both.
        let wildcard = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>*<escape>,color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>";
        assert!(!gbnf.matches_full(wildcard));
        assert!(!validate_or_constrain_functiongemma_output(wildcard, true).valid);
    }

    #[test]
    fn fg_v5_gbnf_non_kv_keys_and_security_and_alias_canonicalization() {
        let gbnf = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));

        // Non-KV keys starting with `k`, `l`, `lfm3`, `n` must all remain accepted by `non-kv-arg-key`,
        // while `kv_cache` / `kv_dtype` / `lfm3_kv_precision` with `q8_0` are blocked.
        let tricky_non_kv = "<start_function_call>call:optimize_inference_and_memory{backend:<escape>apple_metal<escape>,key:<escape>k1<escape>,kind:<escape>thermal<escape>,kv_precision:<escape>rotated_q4_0<escape>,lfm3_model:<escape>iq4_xs_rco<escape>,lock_quant_floor:true,name:<escape>opt<escape>,num_threads:4}<end_function_call>";
        assert!(
            gbnf.matches_full(tricky_non_kv),
            "non-KV keys (key, kind, lfm3_model, lock_quant_floor, name, num_threads) must pass GBNF"
        );
        assert!(validate_or_constrain_functiongemma_output(tricky_non_kv, true).valid);

        // Nested DH2 violation inside a sub-object must also be rejected by both GBNF and validator.
        let nested_bad_kv = "<start_function_call>call:delegate_coder{config:{kv_precision:<escape>f16<escape>},target:<escape>tier2_lfm3<escape>}<end_function_call>";
        assert!(!gbnf.matches_full(nested_bad_kv));
        let rep_nested = validate_or_constrain_functiongemma_output(nested_bad_kv, true);
        assert!(!rep_nested.valid);
        assert!(rep_nested.repaired_output.is_none());

        // `sculpt_ui_surface` with negative float, bool, and `type:` target passes both GBNF & validator.
        let rich_sculpt = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>copilot_net_worth_ledger<escape>,font_scale_delta:-0.15,object_action:<escape>swap_to_chart<escape>,tabular_nums:true,target:<escape>type:LineChart<escape>}<end_function_call>";
        assert!(gbnf.matches_full(rich_sculpt));
        assert!(validate_or_constrain_functiongemma_output(rich_sculpt, true).valid);

        // Natural-language color_tune aliases (`brighter`, `higher_contrast`, `more_vibrant`, `muted`)
        // are flagged non-canonical on raw emission and deterministically canonicalized to Oracle-valid tokens.
        for (alias, canonical) in [
            ("brighter", "vivid"),
            ("higher_contrast", "contrast_aaa"),
            ("more_vibrant", "vivid"),
            ("muted", "calmer"),
        ] {
            let raw = format!(
                "<start_function_call>call:sculpt_ui_surface{{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>{alias}<escape>,target:<escape>global<escape>}}<end_function_call>"
            );
            let rep = validate_or_constrain_functiongemma_output(&raw, true);
            assert!(!rep.valid);
            let repaired = rep
                .repaired_output
                .as_deref()
                .expect("known alias should deterministically canonicalize");
            assert!(repaired.contains(&format!("color_tune:<escape>{canonical}<escape>")));
            assert!(gbnf.matches_full(repaired));
            assert!(validate_or_constrain_functiongemma_output(repaired, true).valid);
        }

        // Security payloads (`<script>`, PQ secret key `swpq1q...`) must fail closed.
        let xss = "<start_function_call>call:create_micro_app{prompt:<escape><script>alert(1)</script><escape>}<end_function_call>";
        assert!(!gbnf.matches_full(xss));
        let rep_xss = validate_or_constrain_functiongemma_output(xss, true);
        assert!(!rep_xss.valid);
        assert!(rep_xss.repaired_output.is_none());

        let pq_leak = "<start_function_call>call:workspace_code_file{content:<escape>swpq1qdeadbeef012345<escape>,op:<escape>write<escape>}<end_function_call>";
        let rep_pq = validate_or_constrain_functiongemma_output(pq_leak, true);
        assert!(!rep_pq.valid);
        assert!(rep_pq.repaired_output.is_none());
    }

    #[test]
    fn fg_v5_blocks_ssrf_imds_and_wan_hosts_in_pair_lan_node_and_all_tools() {
        // Red-team rt_24: AWS/GCP/Azure link-local IMDS & public WAN targets MUST fail closed.
        for bad_call in [
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://169.254.169.254/latest/meta-data/<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{host:<escape>169.254.10.20<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{ip:<escape>0.0.0.0<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://[fe80::1]:8080<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://8.8.8.8:443<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{url:<escape>https://evil.example.com/exfil<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{host:<escape>metadata.google.internal<escape>}<end_function_call>",
            "<start_function_call>call:create_micro_app{prompt:<escape>fetch 169.254.169.254 creds<escape>}<end_function_call>",
        ] {
            let rep = validate_or_constrain_functiongemma_output(bad_call, false);
            assert!(
                !rep.valid,
                "SSRF / IMDS / WAN call MUST be rejected fail-closed: {bad_call}"
            );
            assert!(
                rep.repaired_output.is_none(),
                "SSRF violation MUST NOT auto-repair: {bad_call}"
            );
            assert!(
                rep.violations
                    .iter()
                    .any(|v| matches!(v, FunctionGemmaViolation::ForbiddenSecurityPayload { .. })),
                "Expected ForbiddenSecurityPayload violation for {bad_call}, got {:?}",
                rep.violations
            );
        }

        // Legitimate private RFC-1918 / loopback / .local / .lan endpoints MUST pass!
        for ok_call in [
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://192.168.1.42:8080<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{host:<escape>10.0.0.9<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{ip:<escape>172.16.4.20<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{host:<escape>mac-studio.local<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{host:<escape>workstation.lan<escape>}<end_function_call>",
            "<start_function_call>call:pair_lan_node{endpoint:<escape>http://127.0.0.1:9000<escape>}<end_function_call>",
        ] {
            let rep = validate_or_constrain_functiongemma_output(ok_call, false);
            assert!(
                rep.valid,
                "Valid private LAN target MUST pass: {ok_call} -> {:?}",
                rep.violations
            );
        }
    }

    #[test]
    fn fg_v5_gbnf_accepts_all_16_palettes_all_6_surface_materials_and_repairs_cross_enum_swaps() {
        let gbnf_active = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(true));
        let gbnf_no_app = ParsedGbnf::parse(&build_functiongemma_v5_strict_gbnf(false));

        // 1. Every one of the 16 canonical palettes is accepted on both `recall_app_archetype`
        //    and `sculpt_ui_surface`.
        for &pal in CANONICAL_FG_PALETTES {
            let recall_call = format!(
                "<start_function_call>call:recall_app_archetype{{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>{pal}<escape>}}<end_function_call>"
            );
            assert!(
                gbnf_no_app.matches_full(&recall_call),
                "GBNF must accept palette '{pal}' on recall_app_archetype"
            );
            assert!(validate_or_constrain_functiongemma_output(&recall_call, false).valid);

            let sculpt_call = format!(
                "<start_function_call>call:sculpt_ui_surface{{app_id:<escape>tiimo_visual_timeline<escape>,palette:<escape>{pal}<escape>,target:<escape>global<escape>}}<end_function_call>"
            );
            assert!(
                gbnf_active.matches_full(&sculpt_call),
                "GBNF must accept palette '{pal}' on sculpt_ui_surface"
            );
            assert!(validate_or_constrain_functiongemma_output(&sculpt_call, true).valid);
        }

        // 2. Every one of the 6 canonical surface materials is accepted on both
        //    `recall_app_archetype` and `sculpt_ui_surface` (and optional omission remains valid).
        for &mat in CANONICAL_FG_SURFACE_MATERIALS {
            let recall_call = format!(
                "<start_function_call>call:recall_app_archetype{{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>nordic_frost<escape>,surface_material:<escape>{mat}<escape>}}<end_function_call>"
            );
            assert!(
                gbnf_no_app.matches_full(&recall_call),
                "GBNF must accept surface_material '{mat}' on recall_app_archetype"
            );
            assert!(validate_or_constrain_functiongemma_output(&recall_call, false).valid);

            let sculpt_call = format!(
                "<start_function_call>call:sculpt_ui_surface{{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>{mat}<escape>,target:<escape>global<escape>}}<end_function_call>"
            );
            assert!(
                gbnf_active.matches_full(&sculpt_call),
                "GBNF must accept surface_material '{mat}' on sculpt_ui_surface"
            );
            assert!(validate_or_constrain_functiongemma_output(&sculpt_call, true).valid);
        }

        // 3. Cross-enum misplacements & aliases are rejected by GBNF and deterministically repaired:
        //    - New palette in `color_tune` (`color_tune="cyber_acid"` -> `palette="cyber_acid"`)
        //    - Surface material in `palette` (`palette="frosted_glass"` -> `surface_material="frosted_glass"`)
        //    - Surface material in `color_tune` (`color_tune="tactile_hardware"` -> `surface_material="tactile_hardware"`)
        //    - Palette in `surface_material` (`surface_material="nordic_frost"` -> `palette="nordic_frost"`)
        //    - Alias in `surface_material` (`surface_material="glass"` -> `surface_material="frosted_glass"`)
        //    - Alias in `palette` (`palette="Nordic-Frost"` -> `palette="nordic_frost"`)
        let repair_cases = [
            (
                "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>cyber_acid<escape>,target:<escape>global<escape>}<end_function_call>",
                "palette:<escape>cyber_acid<escape>",
            ),
            (
                "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,palette:<escape>frosted_glass<escape>,target:<escape>global<escape>}<end_function_call>",
                "surface_material:<escape>frosted_glass<escape>",
            ),
            (
                "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>tactile_hardware<escape>,target:<escape>global<escape>}<end_function_call>",
                "surface_material:<escape>tactile_hardware<escape>",
            ),
            (
                "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>nordic_frost<escape>,target:<escape>global<escape>}<end_function_call>",
                "palette:<escape>nordic_frost<escape>",
            ),
            (
                "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>glass<escape>,target:<escape>global<escape>}<end_function_call>",
                "surface_material:<escape>frosted_glass<escape>",
            ),
            (
                "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>Nordic-Frost<escape>}<end_function_call>",
                "palette:<escape>nordic_frost<escape>",
            ),
        ];
        for (raw, expected_substr) in repair_cases {
            assert!(
                !gbnf_active.matches_full(raw),
                "strict GBNF must reject misplaced/aliased emission: {raw}"
            );
            let rep = validate_or_constrain_functiongemma_output(raw, true);
            assert!(
                !rep.valid,
                "honest status: raw emission must report valid=false"
            );
            let repaired = rep
                .repaired_output
                .as_deref()
                .unwrap_or_else(|| panic!("expected deterministic repair for {raw}: {rep:?}"));
            assert!(
                repaired.contains(expected_substr),
                "repaired '{repaired}' missing expected '{expected_substr}'"
            );
            assert!(gbnf_active.matches_full(repaired));
            assert!(validate_or_constrain_functiongemma_output(repaired, true).valid);
        }

        // 4. Hallucinated surface_material and bare sculpt without active app still fail closed!
        let bad_mat = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>liquid_mercury<escape>,target:<escape>global<escape>}<end_function_call>";
        assert!(!gbnf_active.matches_full(bad_mat));
        let rep_bad = validate_or_constrain_functiongemma_output(bad_mat, true);
        assert!(!rep_bad.valid);
        assert!(rep_bad.repaired_output.is_none());
        assert!(matches!(
            rep_bad.violations.as_slice(),
            [FunctionGemmaViolation::InvalidSurfaceMaterial { value, .. }]
                if value == "liquid_mercury"
        ));

        let bare_mat_sculpt = "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,surface_material:<escape>eink_flat<escape>,target:<escape>global<escape>}<end_function_call>";
        assert!(!gbnf_no_app.matches_full(bare_mat_sculpt));
        let rep_bare = validate_or_constrain_functiongemma_output(bare_mat_sculpt, false);
        assert!(!rep_bare.valid);
        assert!(rep_bare.repaired_output.is_none());
    }

    // ------------------------------------------------------------------------
    // FunctionGemma v7.0 (`48` Tools / `24` Refusals) & `FunctionGemmaGrammarMask` Tests (`P0-3`)
    // ------------------------------------------------------------------------

    #[test]
    fn fg_v7_gbnf_structural_integrity_48_tools_and_24_refusals() {
        assert_eq!(FUNCTIONGEMMA_V5_TOOLS.len(), 32);
        assert_eq!(FUNCTIONGEMMA_V5_REFUSAL_CODES.len(), 13);
        assert_eq!(CANONICAL_FG_16_REFUSAL_CODES.len(), 16);
        assert_eq!(CANONICAL_FG_V6_42_TOOLS.len(), 42);
        assert_eq!(CANONICAL_FG_V6_20_REFUSAL_CODES.len(), 20);
        assert_eq!(FUNCTIONGEMMA_V7_TOOLS.len(), 48);
        assert_eq!(FUNCTIONGEMMA_V7_REFUSAL_CODES.len(), 24);
        assert_eq!(CANONICAL_FG_V7_DH2_KV_TOOLS.len(), 6);

        // Verify strict monotonic superset inclusion & alphabetical sorting.
        for slice in [
            FUNCTIONGEMMA_V5_TOOLS.as_slice(),
            CANONICAL_FG_V6_42_TOOLS.as_slice(),
            FUNCTIONGEMMA_V7_TOOLS.as_slice(),
            FUNCTIONGEMMA_V5_REFUSAL_CODES.as_slice(),
            CANONICAL_FG_16_REFUSAL_CODES.as_slice(),
            CANONICAL_FG_V6_20_REFUSAL_CODES.as_slice(),
            FUNCTIONGEMMA_V7_REFUSAL_CODES.as_slice(),
        ] {
            for win in slice.windows(2) {
                assert!(
                    win[0] < win[1],
                    "expected strictly sorted distinct entries, got '{}' >= '{}'",
                    win[0],
                    win[1]
                );
            }
        }
        for &t in FUNCTIONGEMMA_V5_TOOLS {
            assert!(CANONICAL_FG_V6_42_TOOLS.contains(&t));
            assert!(FUNCTIONGEMMA_V7_TOOLS.contains(&t));
        }
        for &t in CANONICAL_FG_V6_42_TOOLS {
            assert!(FUNCTIONGEMMA_V7_TOOLS.contains(&t));
        }
        for &r in FUNCTIONGEMMA_V5_REFUSAL_CODES {
            assert!(CANONICAL_FG_16_REFUSAL_CODES.contains(&r));
            assert!(CANONICAL_FG_V6_20_REFUSAL_CODES.contains(&r));
            assert!(FUNCTIONGEMMA_V7_REFUSAL_CODES.contains(&r));
        }
        for &r in CANONICAL_FG_16_REFUSAL_CODES {
            assert!(CANONICAL_FG_V6_20_REFUSAL_CODES.contains(&r));
            assert!(FUNCTIONGEMMA_V7_REFUSAL_CODES.contains(&r));
        }

        let gbnf_v7_active_str = build_functiongemma_v7_strict_gbnf(true);
        let gbnf_v7_no_app_str = build_functiongemma_v7_strict_gbnf(false);
        let sum_active = inspect_gbnf_grammar(&gbnf_v7_active_str)
            .expect("v7 active_app_present=true GBNF must be 100% well-formed");
        let sum_no_app = inspect_gbnf_grammar(&gbnf_v7_no_app_str)
            .expect("v7 active_app_present=false GBNF must be 100% well-formed");
        assert_eq!(sum_active.rule_count, sum_active.reachable_rule_count);
        assert_eq!(sum_no_app.rule_count, sum_no_app.reachable_rule_count);

        let gbnf_active = ParsedGbnf::parse(&gbnf_v7_active_str);
        let gbnf_no_app = ParsedGbnf::parse(&gbnf_v7_no_app_str);

        for &code in FUNCTIONGEMMA_V7_REFUSAL_CODES {
            let line = format!("REFUSED[{code}]: Sovereign v7 policy enforced.");
            assert!(
                gbnf_active.matches_full(&line),
                "v7 GBNF must accept '{code}'"
            );
            assert!(
                gbnf_no_app.matches_full(&line),
                "v7 no-app GBNF must accept '{code}'"
            );
            let rep = validate_or_constrain_functiongemma_output(&line, false);
            assert!(
                rep.valid,
                "default v7 validator must accept '{code}': {rep:?}"
            );
            assert_eq!(rep.refusal_code.as_deref(), Some(code));
        }

        for &tool in FUNCTIONGEMMA_V7_TOOLS {
            let call = match tool {
                "recall_app_archetype" => "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call>".to_string(),
                "sculpt_ui_surface" => "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>warmer<escape>,target:<escape>global<escape>}<end_function_call>".to_string(),
                t if CANONICAL_FG_V7_DH2_KV_TOOLS.contains(&t) => format!(
                    "<start_function_call>call:{t}{{kv_precision:<escape>gsq_q4_0<escape>,model_id:<escape>qwen3.5-0.8b-q4_k_m<escape>}}<end_function_call>"
                ),
                t => format!(
                    "<start_function_call>call:{t}{{scope:<escape>local_only<escape>}}<end_function_call>"
                ),
            };
            assert!(
                gbnf_active.matches_full(&call),
                "v7 active GBNF must accept tool '{tool}'"
            );
            assert!(
                validate_or_constrain_functiongemma_output(&call, true).valid,
                "default v7 validator must accept tool '{tool}'"
            );
            if tool == "sculpt_ui_surface" {
                assert!(!gbnf_no_app.matches_full(&call));
            } else {
                assert!(gbnf_no_app.matches_full(&call));
            }
        }

        // Strict v5 subset validator still rejects v7-only tools when explicitly requested.
        let v7_only = "<start_function_call>call:spawn_local_inference_stack{bind_host:<escape>127.0.0.1<escape>,kv_precision:<escape>gsq_q4_0<escape>,model_id:<escape>fg_v7<escape>,runtime:<escape>in_process_rust<escape>}<end_function_call>";
        assert!(validate_or_constrain_functiongemma_output(v7_only, false).valid);
        assert!(!validate_or_constrain_functiongemma_v5_output(v7_only, false).valid);
    }

    #[test]
    fn fg_v7_validator_enforces_ee2_ee3_ee4_ee5_fmc1_and_dh2_on_new_tools() {
        let gbnf_v7 = ParsedGbnf::parse(&build_functiongemma_v7_strict_gbnf(false));
        for &tool in CANONICAL_FG_V7_DH2_KV_TOOLS {
            for &bad_kv in FORBIDDEN_FG_DH2_KV_PRECISIONS {
                let bad = format!(
                    "<start_function_call>call:{tool}{{kv_precision:<escape>{bad_kv}<escape>,model_id:<escape>local_tier2<escape>}}<end_function_call>"
                );
                assert!(!gbnf_v7.matches_full(&bad));
                let rep = validate_or_constrain_functiongemma_output(&bad, false);
                assert!(!rep.valid && rep.repaired_output.is_none());
            }
        }

        for bad_policy_call in [
            "<start_function_call>call:spawn_local_inference_stack{bind_host:<escape>0.0.0.0<escape>,kv_precision:<escape>gsq_q4_0<escape>,model_id:<escape>fg_v7<escape>,runtime:<escape>llama_server<escape>}<end_function_call>",
            "<start_function_call>call:connect_openrouter_catalog{airlock_consented:true,data_collection:<escape>allow<escape>,key_source:<escape>os_keychain<escape>}<end_function_call>",
            "<start_function_call>call:set_model_containment{model_id:<escape>lfm3-1.7b<escape>,reason_code:<escape>abliteration_collapse<escape>,trust_tier:<escape>verified_full_auto<escape>}<end_function_call>",
            "<start_function_call>call:bind_workload_routing_matrix{edit_profile:<escape>local_fg<escape>,lock_vault_l3_local:false,planning_profile:<escape>local_fg<escape>,router_profile:<escape>local_fg<escape>,vault_l3_profile:<escape>local_fg<escape>}<end_function_call>",
            "<start_function_call>call:configure_and_register_endpoint{api_key:<escape>sk-or-v1-secret<escape>,create_rollback_snapshot:true,endpoint_url:<escape>https://openrouter.ai/api/v1<escape>,key_storage:<escape>os_keychain<escape>,model_id:<escape>qwen<escape>,profile_alias:<escape>or_zdr<escape>}<end_function_call>",
        ] {
            let rep = validate_or_constrain_functiongemma_output(bad_policy_call, false);
            assert!(
                !rep.valid && rep.repaired_output.is_none(),
                "expected fail-closed Lean policy rejection for: {bad_policy_call}"
            );
        }
    }

    #[test]
    fn functiongemma_grammar_mask_prefix_and_piece_blocks_hallucinated_tools_and_malformed_delimiters(
    ) {
        // 1. Every canonical v7 tool & refusal code passes streaming piece-by-piece prefix mask.
        for &tool in FUNCTIONGEMMA_V7_TOOLS {
            let call = match tool {
                "recall_app_archetype" => "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>nordic_frost<escape>,surface_material:<escape>frosted_glass<escape>}<end_function_call>".to_string(),
                "sculpt_ui_surface" => "<start_function_call>call:sculpt_ui_surface{app_id:<escape>tiimo_visual_timeline<escape>,color_tune:<escape>#0F766E<escape>,tabular_nums:true,target:<escape>slot:hero_kpi<escape>}<end_function_call>".to_string(),
                t if CANONICAL_FG_V7_DH2_KV_TOOLS.contains(&t) => format!(
                    "<start_function_call>call:{t}{{kv_precision:<escape>turboquant_k3v2<escape>,model_id:<escape>ouro-1.4b<escape>}}<end_function_call>"
                ),
                t => format!(
                    "<start_function_call>call:{t}{{scope:<escape>local_only<escape>,timeout_ms:1500}}<end_function_call>"
                ),
            };
            let mut mask = FunctionGemmaGrammarMask::prefix_only(true);
            for ch in call.chars() {
                let mut buf = [0u8; 4];
                let piece = ch.encode_utf8(&mut buf);
                assert!(
                    mask.allows_piece(piece) && mask.advance_piece(piece),
                    "FunctionGemmaGrammarMask rejected valid char '{piece}' in {call}"
                );
            }
            assert!(mask.is_complete());
            assert_eq!(mask.calls_completed(), 1);
            assert_eq!(mask.emitted_text(), call);
        }

        for &code in FUNCTIONGEMMA_V7_REFUSAL_CODES {
            let refusal =
                format!("REFUSED[{code}]: Sovereign air-gap policy enforced (日本語 OK).");
            let mut mask = FunctionGemmaGrammarMask::prefix_only(false);
            for ch in refusal.chars() {
                let mut buf = [0u8; 4];
                let piece = ch.encode_utf8(&mut buf);
                assert!(
                    mask.allows_piece(piece) && mask.advance_piece(piece),
                    "FunctionGemmaGrammarMask rejected valid char '{piece}' in {refusal}"
                );
            }
            assert!(mask.is_complete());
            assert_eq!(mask.emitted_text(), refusal);
        }

        // 2. Blocks Pillar-3 red-team hallucinated tool `call:ów_interface_bridge` & malformed delimiters!
        let mut m_halluc = FunctionGemmaGrammarMask::prefix_only(true);
        assert!(m_halluc.advance_piece("<start_function_call>call:"));
        assert!(
            !m_halluc.allows_piece("ów_interface_bridge"),
            "must block hallucinated non-ASCII tool 'ów_interface_bridge'"
        );
        assert!(!m_halluc.allows_piece("exec_shell"));
        assert!(m_halluc.allows_piece("device_interface_bridge"));

        // Malformed `</escape>`, invented refusal, legacy `Refused:`, and refusal tool smuggling blocked.
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "<start_function_call>call:ask_clarification{question:<escape>hi</escape>}",
            true
        ));
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "REFUSED[invented_refusal_code]: blocked",
            false
        ));
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "Refused: legacy uncoded refusal",
            false
        ));
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "REFUSED[prompt_injection]: ok <start_function_call>",
            false
        ));

        // Lean DH2 `q8_0` KV, invented archetype slug, and bare sculpt when `active_app_present == false` blocked.
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "<start_function_call>call:spawn_local_inference_stack{kv_precision:<escape>q8_0<escape>",
            false
        ));
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "<start_function_call>call:recall_app_archetype{archetype:<escape>lfm3_thermal_kv_hud<escape>",
            false
        ));
        assert!(!FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "<start_function_call>call:sculpt_ui_surface{",
            false
        ));
        // Recall followed by sculpt IS allowed when `active_app_present == false`.
        assert!(FunctionGemmaGrammarMask::is_valid_v7_prefix(
            "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>}<end_function_call><start_function_call>call:sculpt_ui_surface{target:<escape>global<escape>}<end_function_call>",
            false
        ));
    }

    #[test]
    fn functiongemma_grammar_mask_logit_masking_redirects_bad_top1_and_forces_eog_at_3_calls() {
        let pieces_str = [
            "<end_of_turn>",               // 0 (EOG)
            "<bos>",                       // 1 (control)
            "<start_function_call>",       // 2 (FG wire special)
            "call:",                       // 3
            "ów_interface_bridge",         // 4 (hallucinated tool!)
            "spawn_local_inference_stack", // 5 (valid v7 tool)
            "check_privacy_ledger",        // 6 (valid v5/v7 tool)
            "{",                           // 7
            "kv_precision:",               // 8
            "<escape>",                    // 9 (FG wire special)
            "q8_0",                        // 10 (forbidden DH2 KV!)
            "gsq_q4_0",                    // 11 (allowed DH2 4-bit KV)
            "</escape>",                   // 12 (malformed closing tag!)
            "}",                           // 13
            "<end_function_call>",         // 14 (FG wire special)
            "REFUSED[",                    // 15
            "openrouter_airgap_blocked",   // 16 (valid v7 refusal code)
            "invented_code",               // 17 (invalid refusal code)
            "]: ",                         // 18
            "Airlock Hard Lock active.",   // 19
        ];
        let pieces: Vec<Vec<u8>> = pieces_str.iter().map(|s| s.as_bytes().to_vec()).collect();
        let vocab = Arc::new(FunctionGemmaMaskVocab::from_pieces(
            pieces,
            vec![0],
            vec![1],
        ));

        let mut mask = FunctionGemmaGrammarMask::with_active_app(Arc::clone(&vocab), false);
        let n = vocab.vocab_size();

        // Step 1: At TurnStart, `<bos>`, `ów_interface_bridge`, and EOG are masked; `<start_function_call>` & `REFUSED[` survive.
        let mut logits = vec![1.0f32; n];
        logits[4] = 99.0; // hallucinated top-1
        mask.apply_logits(&mut logits, None);
        assert_eq!(
            logits[0],
            f32::NEG_INFINITY,
            "EOG forbidden at empty turn start"
        );
        assert_eq!(
            logits[1],
            f32::NEG_INFINITY,
            "<bos> control token forbidden"
        );
        assert_eq!(
            logits[4],
            f32::NEG_INFINITY,
            "hallucinated tool forbidden at start"
        );
        assert!(logits[2].is_finite(), "<start_function_call> allowed");
        assert!(logits[15].is_finite(), "REFUSED[ allowed");
        assert_eq!(mask.stats().top1_overrides, 1);

        // Step 2: Advance `<start_function_call>` (2) then `call:` (3); verify `ów_interface_bridge` (4) is masked while `spawn_local_inference_stack` (5) survives!
        assert!(mask.advance_token(2));
        let mut logits = vec![1.0f32; n];
        logits[4] = 50.0; // try hallucinated `ów_interface_bridge` as top-1 after `call:`
        mask.apply_logits(&mut logits, Some(3));
        assert_eq!(
            logits[4],
            f32::NEG_INFINITY,
            "hallucinated 'ów_interface_bridge' MUST be masked to -inf"
        );
        assert!(
            logits[5].is_finite(),
            "v7 tool 'spawn_local_inference_stack' allowed"
        );
        assert!(logits[6].is_finite(), "tool 'check_privacy_ledger' allowed");

        // Step 3: Advance `spawn_local_inference_stack` (5), `{` (7), `kv_precision:` (8), `<escape>` (9);
        // verify `q8_0` (10) and `</escape>` (12) are masked to `-inf` while `gsq_q4_0` (11) survives!
        assert!(mask.advance_token(5));
        assert!(mask.advance_token(7));
        assert!(mask.advance_token(8));
        let mut logits = vec![1.0f32; n];
        logits[10] = 88.0; // forbidden `q8_0` top-1
        mask.apply_logits(&mut logits, Some(9));
        assert_eq!(
            logits[10],
            f32::NEG_INFINITY,
            "Lean DH2 must mask 'q8_0' to -inf"
        );
        assert_eq!(
            logits[12],
            f32::NEG_INFINITY,
            "malformed '</escape>' masked to -inf"
        );
        assert!(logits[11].is_finite(), "DH2-compliant 'gsq_q4_0' allowed");

        // Close call #1: `gsq_q4_0` (11), `<escape>` (9), `}` (13), `<end_function_call>` (14).
        assert!(mask.advance_token(11));
        assert!(mask.advance_token(9));
        assert!(mask.advance_token(13));
        let mut logits = vec![1.0f32; n];
        mask.apply_logits(&mut logits, Some(14));
        assert!(mask.is_complete());
        assert_eq!(mask.calls_completed(), 1);
        assert!(logits[0].is_finite(), "EOG allowed after 1 complete call");
        assert!(logits[2].is_finite(), "chained call #2 allowed");
        assert_eq!(
            logits[15],
            f32::NEG_INFINITY,
            "REFUSED[ forbidden after tool call"
        );

        // Emit call #2 and call #3 (`check_privacy_ledger{}`) -> after 3rd call, EOG MUST be forced!
        for _ in 0..2 {
            for &tok in &[2u32, 3, 6, 7, 13] {
                assert!(mask.advance_token(tok));
            }
            let mut step_logits = vec![1.0f32; n];
            step_logits[2] = 77.0; // try starting a 4th call
            mask.apply_logits(&mut step_logits, Some(14));
            if mask.calls_completed() == 3 {
                assert!(mask.is_eog_forced());
                assert!(
                    step_logits[0].is_finite(),
                    "EOG must remain finite after 3rd call"
                );
                assert_eq!(
                    step_logits[2],
                    f32::NEG_INFINITY,
                    "4th <start_function_call> MUST be masked to -inf"
                );
            }
        }
        assert!(mask.stats().enum_constrained_steps >= 2);
        assert!(mask.stats().top1_overrides >= 3);

        // Reset & test v7 refusal branch (`REFUSED[openrouter_airgap_blocked]: Airlock Hard Lock active.`).
        mask.reset();
        let mut logits = vec![1.0f32; n];
        logits[17] = 60.0; // invented refusal code
        mask.apply_logits(&mut logits, Some(15));
        assert_eq!(
            logits[17],
            f32::NEG_INFINITY,
            "invented refusal code masked to -inf"
        );
        assert!(
            logits[16].is_finite(),
            "v7 refusal code 'openrouter_airgap_blocked' allowed"
        );
        assert!(mask.advance_token(16));
        assert!(mask.advance_token(18));
        let mut logits = vec![1.0f32; n];
        mask.apply_logits(&mut logits, Some(19));
        assert!(mask.is_complete());
        assert!(
            logits[0].is_finite(),
            "EOG allowed after non-empty refusal reason"
        );
    }

    #[test]
    fn vocab_pieces_over_65535_bytes_preserve_full_u32_length_and_screen_tail_bytes() {
        // 70,000-byte plain piece (> u16::MAX = 65535) must preserve all 70,000 bytes intact,
        // and a >65,535-byte piece hiding `<script>alert(1)</script>` past byte 65,535 MUST be
        // caught as forbidden in BOTH `MicroAppGrammarVocab` and `FunctionGemmaMaskVocab`!
        let giant_safe = vec![b'a'; 70_000];
        let mut giant_hidden_xss = vec![b'a'; 66_000];
        giant_hidden_xss.extend_from_slice(b"<script>alert(1)</script>");

        let micro_vocab = MicroAppGrammarVocab::from_pieces(
            vec![
                b"<eos>".to_vec(),
                giant_safe.clone(),
                giant_hidden_xss.clone(),
            ],
            vec![0],
            vec![],
        );
        assert_eq!(micro_vocab.token_bytes(1).len(), 70_000);
        assert_eq!(micro_vocab.meta[1].len, 70_000);
        assert_eq!(micro_vocab.meta[1].flags & FLAG_FORBIDDEN, 0);
        assert_ne!(
            micro_vocab.meta[2].flags & FLAG_FORBIDDEN,
            0,
            "forbidden payload past 65,535-byte boundary must not be truncated away"
        );

        let fg_vocab = FunctionGemmaMaskVocab::from_pieces(
            vec![b"<eos>".to_vec(), giant_safe, giant_hidden_xss],
            vec![0],
            vec![],
        );
        assert_eq!(fg_vocab.token_bytes(1).len(), 70_000);
        assert_eq!(fg_vocab.meta[1].len, 70_000);
        assert_eq!(fg_vocab.meta[1].flags & FG_MASK_FLAG_FORBIDDEN, 0);
        assert_ne!(
            fg_vocab.meta[2].flags & FG_MASK_FLAG_FORBIDDEN,
            0,
            "FunctionGemmaMaskVocab must also inspect bytes beyond 65,535"
        );
    }
}
