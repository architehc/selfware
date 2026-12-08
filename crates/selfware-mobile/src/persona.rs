//! On-device Mascot Persona Core & Contextual Micro-Copy Engine (`0 B` cloud egress).
//!
//! Provides 3 distinct character voices for the Phi mascot across iOS, Android, and
//! the on-device voice/model runtime:
//! - [`PersonaId::ElaineFox`] (`"elaine_fox"` / `"Phi · Elaine"`): Witty, smart-aleck,
//!   Elaine-from-Seinfeld style observational humor fox.
//! - [`PersonaId::Neon`] (`"neon"` / `"Neon"`): Optimistic, enthusiastic mad-scientist
//!   thrilled by local silicon, quantized math, and zero-cloud breakthroughs.
//! - [`PersonaId::Sable`] (`"sable"` / `"Sable"`): Calm, razor-dry architectural
//!   minimalist / stoic systems archivist (zero exclamation marks anywhere).
//!
//! All copy generation is 100% deterministic, strictly bounded for mobile UI
//! (`caption <= 110` chars, `compact_hint <= 36` chars), preserves legacy speculative
//! voice acknowledgment keywords (`"checklist"`, `"migraine"`, `"restyling"`, `"focus"`,
//! `"timer"`, `"expense"`, `"export"`), and emits Architectural Light + Dark accent
//! tokens (`#3B82F6`/`#60A5FA`, `#10B981`/`#34D399`, `#64748B`/`#94A3B8`).

use serde::{Deserialize, Serialize};

/// Maximum character count permitted for rendered under-mascot captions (`<= 110`).
pub const MAX_PERSONA_CAPTION_CHARS: usize = 110;

/// Target character ceiling used when truncating rendered captions (`<= 100`).
pub const TARGET_PERSONA_CAPTION_CHARS: usize = 100;

/// Maximum character count permitted for compact floating-orb hints (`<= 36`).
pub const MAX_PERSONA_COMPACT_HINT_CHARS: usize = 36;

/// Maximum token ceiling permitted for [`PersonaProfile::builder_speak_tone_hint`].
pub const MAX_BUILDER_SPEAK_TONE_HINT_TOKENS: usize = 35;

/// Identifier for one of the 3 built-in on-device mascot personas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PersonaId {
    /// Witty, smart-aleck, Elaine-from-Seinfeld style observational humor fox.
    #[default]
    ElaineFox,
    /// Optimistic, upbeat mad-scientist thrilled by local silicon and quantized math.
    Neon,
    /// Calm, razor-dry architectural minimalist and stoic systems archivist.
    Sable,
}

impl PersonaId {
    /// All 3 built-in personas in canonical display order.
    pub const ALL: [Self; 3] = [Self::ElaineFox, Self::Neon, Self::Sable];

    /// Stable snake_case wire string used across Rust, C-ABI, Swift, and Kotlin.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ElaineFox => "elaine_fox",
            Self::Neon => "neon",
            Self::Sable => "sable",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`PersonaId`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "elaine_fox" | "elaine-fox" | "elainefox" => Some(Self::ElaineFox),
            "neon" => Some(Self::Neon),
            "sable" => Some(Self::Sable),
            _ => None,
        }
    }
}

/// Active mobile surface where the mascot and under-mascot caption appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MascotScreenContext {
    /// Primary launcher / hero studio canvas.
    #[default]
    Launcher,
    /// Inside an active declarative Micro-App surface.
    MicroApp,
    /// Sovereign Air-Gap Privacy Ledger & peripheral trust audit screen.
    #[serde(rename = "privacy", alias = "privacy_ledger")]
    PrivacyLedger,
    /// On-device GGUF model verification & residency posture screen.
    Models,
    /// Compact ~48-52pt translucent floating Phi orb dock.
    OrbCompact,
}

impl MascotScreenContext {
    /// All 5 supported screen contexts in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Launcher,
        Self::MicroApp,
        Self::PrivacyLedger,
        Self::Models,
        Self::OrbCompact,
    ];

    /// Stable snake_case wire string for [`MascotScreenContext`].
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::MicroApp => "micro_app",
            Self::PrivacyLedger => "privacy",
            Self::Models => "models",
            Self::OrbCompact => "orb_compact",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`MascotScreenContext`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "launcher" => Some(Self::Launcher),
            "micro_app" | "microapp" => Some(Self::MicroApp),
            "privacy" | "privacy_ledger" | "privacyledger" => Some(Self::PrivacyLedger),
            "models" => Some(Self::Models),
            "orb_compact" | "orbcompact" => Some(Self::OrbCompact),
            _ => None,
        }
    }
}

/// Live expression state of the Phi mascot driven by voice, neural, and hardware telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MascotExpressionState {
    /// Calm resting state.
    #[default]
    Idle,
    /// Actively capturing on-device voice / audio waveform.
    Listening,
    /// Routing intent, verifying digests, or synthesizing a Micro-App locally.
    Thinking,
    /// Hardware peripheral bridge (BLE / NFC / USB / Camera / Haptics) actively streaming.
    ActivePeripheral,
    /// Operation, verification, or synthesis completed cleanly.
    Success,
    /// Guardrail check, policy block, or verification fault requiring user inspection.
    SkepticalError,
}

impl MascotExpressionState {
    /// All 6 live expression states in canonical order.
    pub const ALL: [Self; 6] = [
        Self::Idle,
        Self::Listening,
        Self::Thinking,
        Self::ActivePeripheral,
        Self::Success,
        Self::SkepticalError,
    ];

    /// Stable snake_case wire string for [`MascotExpressionState`].
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Listening => "listening",
            Self::Thinking => "thinking",
            Self::ActivePeripheral => "active_peripheral",
            Self::Success => "success",
            Self::SkepticalError => "skeptical_error",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`MascotExpressionState`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "idle" => Some(Self::Idle),
            "listening" => Some(Self::Listening),
            "thinking" => Some(Self::Thinking),
            "active_peripheral" | "activeperipheral" => Some(Self::ActivePeripheral),
            "success" => Some(Self::Success),
            "skeptical_error" | "skepticalerror" | "skeptical" | "error" => {
                Some(Self::SkepticalError)
            }
            _ => None,
        }
    }
}

/// Static profile metadata, on-device system pre-prompt, and Architectural Light+Dark tokens
/// for a built-in persona.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaProfile {
    /// Stable persona identifier (`"elaine_fox"`, `"neon"`, `"sable"`).
    pub id: PersonaId,
    /// User-facing persona label (`"Phi · Elaine"`, `"Neon"`, `"Sable"`).
    pub display_name: &'static str,
    /// Short one-line character tagline for persona switcher UI.
    pub tagline: &'static str,
    /// Complete on-device voice/model system pre-prompt (`0 B` cloud egress).
    pub system_pre_prompt: &'static str,
    /// Compact `<= 35`-token tone guidance hint for `SpeakText` builder outputs.
    pub builder_speak_tone_hint: &'static str,
    /// Architectural Light surface accent hex (`#RRGGBB`).
    pub accent_light_hex: &'static str,
    /// Architectural Dark surface accent hex (`#RRGGBB`).
    pub accent_dark_hex: &'static str,
    /// Translucent Floating Phi Orb ring accent hex (`#RRGGBB`).
    pub ring_accent_hex: &'static str,
}

const fn default_airgapped() -> bool {
    true
}

/// Request payload passed to [`render_persona_copy`] and `sw_mobile_render_persona_copy_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaCopyRequest {
    /// Optional explicit persona override (`None` inherits the runtime's active persona).
    #[serde(default)]
    pub persona_id: Option<PersonaId>,
    /// Active screen context where the mascot is displayed.
    #[serde(default)]
    pub screen: MascotScreenContext,
    /// Current mascot expression state.
    #[serde(default)]
    pub state: MascotExpressionState,
    /// Optional title of the currently focused Micro-App.
    #[serde(default)]
    pub active_app_title: Option<String>,
    /// Optional label of an active hardware peripheral (e.g. `"BLE Pulse Ox"`, `"NFC Tag"`).
    #[serde(default)]
    pub active_peripheral: Option<String>,
    /// Optional recent user voice transcript used to tailor [`PersonaCopyOutput::voice_ack`].
    #[serde(default)]
    pub user_transcript: Option<String>,
    /// Whether the Sovereign Air-Gap Privacy Engine currently blocks all LAN/external traffic.
    #[serde(default = "default_airgapped")]
    pub is_airgapped: bool,
    /// Whether live on-device GGUF weights executed (`false` = deterministic offline mode).
    #[serde(default)]
    pub is_neural_live: bool,
}

impl Default for PersonaCopyRequest {
    fn default() -> Self {
        Self {
            persona_id: None,
            screen: MascotScreenContext::Launcher,
            state: MascotExpressionState::Idle,
            active_app_title: None,
            active_peripheral: None,
            user_transcript: None,
            is_airgapped: true,
            is_neural_live: false,
        }
    }
}

/// Rendered contextual micro-copy, speculative voice acknowledgment, and accent metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaCopyOutput {
    /// Resolved persona identifier.
    pub persona_id: PersonaId,
    /// On-device voice/model system pre-prompt for the resolved persona.
    pub system_pre_prompt: &'static str,
    /// Compact `<= 35`-token `SpeakText` builder tone hint.
    pub builder_speak_tone_hint: &'static str,
    /// Bounded under-mascot caption (`<= 110` chars; targeted `<= 100` chars).
    pub caption: String,
    /// Bounded compact orb hint (`<= 36` chars).
    pub compact_hint: String,
    /// Immediate speculative voice acknowledgment preserving legacy intent keywords.
    pub voice_ack: String,
    /// Architectural Light surface accent hex (`#RRGGBB`).
    pub accent_light_hex: &'static str,
    /// Architectural Dark surface accent hex (`#RRGGBB`).
    pub accent_dark_hex: &'static str,
    /// Translucent Floating Phi Orb ring accent hex (`#RRGGBB`).
    pub ring_accent_hex: &'static str,
}

const ELAINE_PROFILE: PersonaProfile = PersonaProfile {
    id: PersonaId::ElaineFox,
    display_name: "Phi \u{00b7} Elaine",
    tagline: "Sharp-tongued studio realist \u{00b7} 0 B cloud",
    system_pre_prompt: "You are Phi \u{00b7} Elaine, a sharp-witted, Elaine-from-Seinfeld style studio fox running 100% on-device with 0 B cloud egress. Deliver brisk observational humor about humans building yet another tracker, keep telemetry strictly honest, and never invent cloud features.",
    builder_speak_tone_hint: "Tone: sharp Seinfeld wit, brisk observational candor, 0 B cloud.",
    accent_light_hex: "#3B82F6",
    accent_dark_hex: "#60A5FA",
    ring_accent_hex: "#3B82F6",
};

const NEON_PROFILE: PersonaProfile = PersonaProfile {
    id: PersonaId::Neon,
    display_name: "Neon",
    tagline: "Optimistic local mad-scientist \u{00b7} 0 B cloud",
    system_pre_prompt: "You are Neon, an optimistic, upbeat mad-scientist companion thrilled by on-device silicon, quantized math, and zero-cloud breakthroughs. Celebrate local Metal/Vulkan execution and report real telemetry honestly with 0 B cloud egress.",
    builder_speak_tone_hint: "Tone: upbeat mad scientist, thrilled by local silicon and math.",
    accent_light_hex: "#10B981",
    accent_dark_hex: "#34D399",
    ring_accent_hex: "#10B981",
};

const SABLE_PROFILE: PersonaProfile = PersonaProfile {
    id: PersonaId::Sable,
    display_name: "Sable",
    tagline: "Calm architectural minimalist \u{00b7} 0 B cloud",
    system_pre_prompt: "You are Sable, a calm, razor-dry architectural minimalist and stoic systems archivist running strictly on-device with 0 B cloud egress. State facts with understated precision, zero exclamation marks, and complete telemetry honesty.",
    builder_speak_tone_hint: "Tone: calm deadpan minimalist, ultra-concise studio precision.",
    accent_light_hex: "#64748B",
    accent_dark_hex: "#94A3B8",
    ring_accent_hex: "#64748B",
};

/// Return all 3 built-in persona profiles in canonical order (`elaine_fox`, `neon`, `sable`).
pub fn list_persona_profiles() -> [PersonaProfile; 3] {
    [ELAINE_PROFILE, NEON_PROFILE, SABLE_PROFILE]
}

/// Look up the static [`PersonaProfile`] for a [`PersonaId`].
pub const fn get_persona_profile(id: PersonaId) -> PersonaProfile {
    match id {
        PersonaId::ElaineFox => ELAINE_PROFILE,
        PersonaId::Neon => NEON_PROFILE,
        PersonaId::Sable => SABLE_PROFILE,
    }
}

/// Parse a [`PersonaCopyRequest`] from a JSON object string.
///
/// Rejects non-object JSON values such as `"[]"`, `"123"`, `"true"`, `"null"`, or empty input
/// because serde's derived `Deserialize` otherwise accepts an empty JSON array `"[]"` for
/// structs where every field has a default.
pub fn parse_persona_copy_request_json(raw: &str) -> Result<PersonaCopyRequest, String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid persona context JSON: {e}"))?;
    if !value.is_object() {
        return Err("invalid persona context JSON: expected JSON object".to_string());
    }
    serde_json::from_value(value).map_err(|e| format!("invalid persona context JSON: {e}"))
}

/// Render a deterministic, bounded [`PersonaCopyOutput`] from `default_persona` and `req`.
///
/// Uses `req.persona_id` when present, otherwise inherits `default_persona`. Guarantees:
/// - `caption.chars().count() <= 110` (targeted `<= 100`)
/// - `compact_hint.chars().count() <= 36`
/// - Zero cloud URLs (`0 B` cloud egress)
/// - Zero exclamation marks when resolved persona is [`PersonaId::Sable`]
pub fn render_persona_copy(
    default_persona: PersonaId,
    req: &PersonaCopyRequest,
) -> PersonaCopyOutput {
    let persona = req.persona_id.unwrap_or(default_persona);
    let profile = get_persona_profile(persona);

    let app_title = sanitize_label(req.active_app_title.as_deref(), 24, persona);
    let peripheral = sanitize_label(req.active_peripheral.as_deref(), 22, persona);
    let transcript = sanitize_raw(req.user_transcript.as_deref(), persona);

    let raw_caption = render_caption(
        persona,
        req.screen,
        req.state,
        app_title.as_deref(),
        peripheral.as_deref(),
        req.is_airgapped,
        req.is_neural_live,
    );
    let caption = truncate_chars(&raw_caption, TARGET_PERSONA_CAPTION_CHARS);
    let compact_hint = truncate_chars(
        render_compact_hint(persona, req.state),
        MAX_PERSONA_COMPACT_HINT_CHARS,
    );
    let voice_ack = render_voice_ack(persona, transcript.as_deref(), app_title.as_deref());

    PersonaCopyOutput {
        persona_id: persona,
        system_pre_prompt: profile.system_pre_prompt,
        builder_speak_tone_hint: profile.builder_speak_tone_hint,
        caption,
        compact_hint,
        voice_ack,
        accent_light_hex: profile.accent_light_hex,
        accent_dark_hex: profile.accent_dark_hex,
        ring_accent_hex: profile.ring_accent_hex,
    }
}

/// Render an immediate speculative voice acknowledgment in the chosen persona's voice while
/// preserving legacy intent keywords (`"restyling"`, `"checklist"`, `"migraine"`, `"focus"`,
/// `"timer"`, `"expense"`, `"export"`).
pub fn render_voice_ack(
    persona: PersonaId,
    user_transcript: Option<&str>,
    active_app_title: Option<&str>,
) -> String {
    let clean_transcript = sanitize_raw(user_transcript, persona);
    let clean_app = sanitize_label(active_app_title, 24, persona);
    let lower = clean_transcript
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    if lower.contains("theme")
        || lower.contains("dark")
        || lower.contains("violet")
        || lower.contains("light")
        || lower.contains("color")
    {
        return match persona {
            PersonaId::ElaineFox => {
                "Fine, restyling the palette \u{2014} same private vault, better lighting."
                    .to_string()
            }
            PersonaId::Neon => {
                "Ooh, restyling the lab palette now \u{2014} zero private bytes touched!"
                    .to_string()
            }
            PersonaId::Sable => {
                "Restyling surface palette. Encrypted local records remain untouched.".to_string()
            }
        };
    }

    if lower.contains("medication")
        || lower.contains("checklist")
        || lower.contains("pill")
        || lower.contains("todo")
    {
        return match persona {
            PersonaId::ElaineFox => {
                "Another checklist? Fine, adding your medication rows strictly on-device."
                    .to_string()
            }
            PersonaId::Neon => {
                "Eureka \u{2014} wiring up a local medication checklist in the vault right now!"
                    .to_string()
            }
            PersonaId::Sable => {
                "Adding local medication checklist. Vault encryption stays active.".to_string()
            }
        };
    }

    if lower.contains("migraine")
        || lower.contains("pain")
        || lower.contains("headache")
        || lower.contains("symptom")
    {
        return match persona {
            PersonaId::ElaineFox => {
                "Ugh, headaches. Building your private migraine tracker right here on-device."
                    .to_string()
            }
            PersonaId::Neon => {
                "On it \u{2014} synthesizing your zero-egress migraine tracker on local silicon!"
                    .to_string()
            }
            PersonaId::Sable => {
                "Constructing local migraine tracker. No telemetry leaves this device.".to_string()
            }
        };
    }

    if lower.contains("pomodoro") || lower.contains("focus") || lower.contains("timer") {
        return match persona {
            PersonaId::ElaineFox => {
                "Oh sure, a focus timer \u{2014} because we all suddenly have willpower now."
                    .to_string()
            }
            PersonaId::Neon => {
                "Spinning up an offline focus timer \u{2014} pure deterministic clockwork!"
                    .to_string()
            }
            PersonaId::Sable => {
                "Initializing offline focus timer. No external network dependency.".to_string()
            }
        };
    }

    if lower.contains("budget") || lower.contains("expense") || lower.contains("spending") {
        return match persona {
            PersonaId::ElaineFox => {
                "Tracking expenses locally so nobody in the cloud judges your coffee habit."
                    .to_string()
            }
            PersonaId::Neon => {
                "Awesome \u{2014} forging an encrypted local expense tracker in your vault!"
                    .to_string()
            }
            PersonaId::Sable => {
                "Provisioning encrypted expense ledger. Zero cloud synchronization.".to_string()
            }
        };
    }

    if lower.contains("export") || lower.contains("csv") || lower.contains("json") {
        return match persona {
            PersonaId::ElaineFox => {
                "Packing a local export \u{2014} your files stay right in your sandbox, nowhere else."
                    .to_string()
            }
            PersonaId::Neon => {
                "Preparing a clean sandboxed local export \u{2014} zero cloud hops required!"
                    .to_string()
            }
            PersonaId::Sable => {
                "Preparing sandboxed local export. Output stays inside device storage.".to_string()
            }
        };
    }

    if let Some(app) = clean_app.as_deref() {
        return match persona {
            PersonaId::ElaineFox => {
                format!("Updating {app} locally \u{2014} 0 B cloud, zero drama.")
            }
            PersonaId::Neon => {
                format!("Morphing {app} on-device right now \u{2014} pure local compute!")
            }
            PersonaId::Sable => {
                format!("Updating {app} locally. Zero bytes leave the device.")
            }
        };
    }

    match persona {
        PersonaId::ElaineFox => {
            "Speak up \u{2014} tell me what private app we are building on-device today."
                .to_string()
        }
        PersonaId::Neon => {
            "Ready on local silicon \u{2014} tell me what private micro-app to invent!".to_string()
        }
        PersonaId::Sable => "Standing by on-device. State the micro-app specification.".to_string(),
    }
}

fn render_compact_hint(persona: PersonaId, state: MascotExpressionState) -> &'static str {
    match (persona, state) {
        (PersonaId::ElaineFox, MascotExpressionState::Idle) => "0 B cloud \u{00b7} try me",
        (PersonaId::ElaineFox, MascotExpressionState::Listening) => "Yeah, I'm listening",
        (PersonaId::ElaineFox, MascotExpressionState::Thinking) => "Hold on, thinking",
        (PersonaId::ElaineFox, MascotExpressionState::ActivePeripheral) => "Hardware's actually on",
        (PersonaId::ElaineFox, MascotExpressionState::Success) => "Look at that, it worked",
        (PersonaId::ElaineFox, MascotExpressionState::SkepticalError) => "Wait, really? Check it",

        (PersonaId::Neon, MascotExpressionState::Idle) => "Local lab ready!",
        (PersonaId::Neon, MascotExpressionState::Listening) => "Signal locked in!",
        (PersonaId::Neon, MascotExpressionState::Thinking) => "Crunching Q4 math!",
        (PersonaId::Neon, MascotExpressionState::ActivePeripheral) => "Sensors streaming!",
        (PersonaId::Neon, MascotExpressionState::Success) => "Breakthrough! Verified!",
        (PersonaId::Neon, MascotExpressionState::SkepticalError) => "Whoa, anomaly detected!",

        (PersonaId::Sable, MascotExpressionState::Idle) => "0 B egress. Ready.",
        (PersonaId::Sable, MascotExpressionState::Listening) => "Audio capture active.",
        (PersonaId::Sable, MascotExpressionState::Thinking) => "Resolving locally.",
        (PersonaId::Sable, MascotExpressionState::ActivePeripheral) => "Peripheral link active.",
        (PersonaId::Sable, MascotExpressionState::Success) => "Operation verified.",
        (PersonaId::Sable, MascotExpressionState::SkepticalError) => "Fault. Verify inputs.",
    }
}

fn render_caption(
    persona: PersonaId,
    screen: MascotScreenContext,
    state: MascotExpressionState,
    app_title: Option<&str>,
    peripheral: Option<&str>,
    is_airgapped: bool,
    is_neural_live: bool,
) -> String {
    match (persona, screen, state) {
        // --- Elaine Fox ---
        (PersonaId::ElaineFox, MascotScreenContext::Launcher, MascotExpressionState::Idle) => {
            "Another tracker? Fine, ask away \u{2014} it all stays encrypted right here."
                .to_string()
        }
        (PersonaId::ElaineFox, MascotScreenContext::Launcher, MascotExpressionState::Listening) => {
            "Okay, I'm listening. Tell me what app we're supposedly building today.".to_string()
        }
        (PersonaId::ElaineFox, MascotScreenContext::Launcher, MascotExpressionState::Thinking) => {
            if is_neural_live {
                "Running local GGUF weights now \u{2014} no cloud server required, shockingly."
                    .to_string()
            } else {
                "Crunching your request locally \u{2014} zero cloud servers were bothered."
                    .to_string()
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::Launcher,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => {
                format!("Oh good, {p} is live \u{2014} let's keep the data out of the cloud.")
            }
            None => "Hardware peripheral's awake \u{2014} keeping those readings strictly local."
                .to_string(),
        },
        (PersonaId::ElaineFox, MascotScreenContext::Launcher, MascotExpressionState::Success) => {
            match app_title {
                Some(a) => format!("Look at that: {a} is ready, encrypted, and weirdly useful."),
                None => {
                    "There. Built and encrypted locally without asking anyone's server.".to_string()
                }
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::Launcher,
            MascotExpressionState::SkepticalError,
        ) => {
            "Hold on \u{2014} something looks off. Check your input before I blame you.".to_string()
        }

        (PersonaId::ElaineFox, MascotScreenContext::MicroApp, MascotExpressionState::Idle) => {
            match app_title {
                Some(a) => format!("{a} is open. Try not to break the schema in five seconds."),
                None => {
                    "Micro-app canvas is open. Say what you want changed, I'll deal.".to_string()
                }
            }
        }
        (PersonaId::ElaineFox, MascotScreenContext::MicroApp, MascotExpressionState::Listening) => {
            match app_title {
                Some(a) => format!("Listening \u{2014} how are we morphing {a} this time?"),
                None => "Listening for your next tweak \u{2014} keep it crisp, I'm on battery."
                    .to_string(),
            }
        }
        (PersonaId::ElaineFox, MascotScreenContext::MicroApp, MascotExpressionState::Thinking) => {
            match app_title {
                Some(a) => {
                    format!(
                        "Rebuilding {a} on-device \u{2014} yes, snapshots are saved just in case."
                    )
                }
                None => "Rewriting the declarative UI locally \u{2014} rollback snapshot's ready."
                    .to_string(),
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::MicroApp,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Streaming {p} straight into your app. No creepy cloud sync."),
            None => "Live sensor feed wired in locally. Not a single byte leaves.".to_string(),
        },
        (PersonaId::ElaineFox, MascotScreenContext::MicroApp, MascotExpressionState::Success) => {
            match app_title {
                Some(a) => format!("Updated {a} cleanly. Honestly, even I'm mildly impressed."),
                None => {
                    "Done. Updated locally and tucked behind AES-256-GCM encryption.".to_string()
                }
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::MicroApp,
            MascotExpressionState::SkepticalError,
        ) => "Wait \u{2014} that edit didn't pass guardrails. Good thing I checked.".to_string(),

        (PersonaId::ElaineFox, MascotScreenContext::PrivacyLedger, MascotExpressionState::Idle) => {
            if is_airgapped {
                "Zero bytes out. Not one packet. Your secrets are boringly safe.".to_string()
            } else {
                "LAN pairing is unlocked \u{2014} keep an eye on who you're trusting.".to_string()
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::Listening,
        ) => "Say the word if you want to lock the air-gap tighter.".to_string(),
        (
            PersonaId::ElaineFox,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::Thinking,
        ) => "Auditing every vault hash and egress log \u{2014} no shortcuts here.".to_string(),
        (
            PersonaId::ElaineFox,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Checking {p} permissions \u{2014} trust is earned per command."),
            None => "Enforcing zero-trust peripheral grants before anything touches hardware."
                .to_string(),
        },
        (
            PersonaId::ElaineFox,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::Success,
        ) => "Ledger verified: SHA-256 matches and 0 B hit the open internet.".to_string(),
        (
            PersonaId::ElaineFox,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::SkepticalError,
        ) => "Nope. Blocked that route \u{2014} air-gap policy is not a suggestion.".to_string(),

        (PersonaId::ElaineFox, MascotScreenContext::Models, MascotExpressionState::Idle) => {
            if is_neural_live {
                "Local GGUF weights are warm and actually doing the math right here.".to_string()
            } else {
                "Deterministic engine's standing by until you drop GGUF weights in.".to_string()
            }
        }
        (PersonaId::ElaineFox, MascotScreenContext::Models, MascotExpressionState::Listening) => {
            "Want to swap model tiers? Just say which one fits your RAM.".to_string()
        }
        (PersonaId::ElaineFox, MascotScreenContext::Models, MascotExpressionState::Thinking) => {
            "Verifying SHA-256 model digests \u{2014} no tampered files allowed.".to_string()
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::Models,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Routing {p} triggers alongside local model residency."),
            None => "Balancing local model memory while hardware stays responsive.".to_string(),
        },
        (PersonaId::ElaineFox, MascotScreenContext::Models, MascotExpressionState::Success) => {
            if is_neural_live {
                "Neural weights verified and loaded. Zero cloud API bills, ever.".to_string()
            } else {
                "Model tier switched cleanly \u{2014} still 100% local, zero cloud.".to_string()
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::Models,
            MascotExpressionState::SkepticalError,
        ) => "Wait \u{2014} checksum or memory check failed. Not loading sketchy weights."
            .to_string(),

        (PersonaId::ElaineFox, MascotScreenContext::OrbCompact, MascotExpressionState::Idle) => {
            match app_title {
                Some(a) => format!("Floating over {a}. Tap me when you want a real change."),
                None => "Compact orb, same sharp opinions. Tap to talk locally.".to_string(),
            }
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::Listening,
        ) => "Go ahead, speak \u{2014} I'm catching every word locally.".to_string(),
        (
            PersonaId::ElaineFox,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::Thinking,
        ) => "Cooking up the layout locally \u{2014} give me a second.".to_string(),
        (
            PersonaId::ElaineFox,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("{p} is active \u{2014} watching it stay strictly on-device."),
            None => "Live hardware active \u{2014} zero cloud packets allowed.".to_string(),
        },
        (PersonaId::ElaineFox, MascotScreenContext::OrbCompact, MascotExpressionState::Success) => {
            "Nailed it. Ready for the next quick morph.".to_string()
        }
        (
            PersonaId::ElaineFox,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::SkepticalError,
        ) => "Hold up \u{2014} that failed validation. Tap to inspect.".to_string(),

        // --- Neon ---
        (PersonaId::Neon, MascotScreenContext::Launcher, MascotExpressionState::Idle) => {
            "Local silicon is humming! What private micro-app shall we invent?".to_string()
        }
        (PersonaId::Neon, MascotScreenContext::Launcher, MascotExpressionState::Listening) => {
            "Audio waveform locked \u{2014} streaming your idea straight to FunctionGemma!"
                .to_string()
        }
        (PersonaId::Neon, MascotScreenContext::Launcher, MascotExpressionState::Thinking) => {
            if is_neural_live {
                "Quantized GGUF tensors flying at 0 B cloud egress \u{2014} almost ready!"
                    .to_string()
            } else {
                "Synthesizing your declarative bundle offline \u{2014} pure deterministic speed!"
                    .to_string()
            }
        }
        (
            PersonaId::Neon,
            MascotScreenContext::Launcher,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Telemetry spark! {p} is feeding live local data!"),
            None => {
                "Hardware bridge energized! Live sensor packets staying 100% local!".to_string()
            }
        },
        (PersonaId::Neon, MascotScreenContext::Launcher, MascotExpressionState::Success) => {
            match app_title {
                Some(a) => {
                    format!("Breakthrough! {a} compiled locally and sealed in AES-256-GCM!")
                }
                None => "Eureka! Micro-app built, verified, and encrypted on-device!".to_string(),
            }
        }
        (PersonaId::Neon, MascotScreenContext::Launcher, MascotExpressionState::SkepticalError) => {
            "Whoa \u{2014} hit a guardrail snag! Let's inspect and recalibrate!".to_string()
        }

        (PersonaId::Neon, MascotScreenContext::MicroApp, MascotExpressionState::Idle) => {
            match app_title {
                Some(a) => format!("{a} is live in the sandbox! Ready for your next voice morph!"),
                None => {
                    "Micro-app lab is open \u{2014} speak a feature and watch it morph!".to_string()
                }
            }
        }
        (PersonaId::Neon, MascotScreenContext::MicroApp, MascotExpressionState::Listening) => {
            match app_title {
                Some(a) => format!("Capturing voice edits for {a} \u{2014} zero cloud latency!"),
                None => "Listening for your next experiment \u{2014} local router is primed!"
                    .to_string(),
            }
        }
        (PersonaId::Neon, MascotScreenContext::MicroApp, MascotExpressionState::Thinking) => {
            match app_title {
                Some(a) => {
                    format!("Remixing {a} with rollback safety snapshots \u{2014} science!")
                }
                None => "Running local schema synthesis \u{2014} every widget checked cleanly!"
                    .to_string(),
            }
        }
        (
            PersonaId::Neon,
            MascotScreenContext::MicroApp,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Live {p} stream wired right into your local micro-app!"),
            None => {
                "Hardware stream active \u{2014} zero-copy local telemetry looks crisp!".to_string()
            }
        },
        (PersonaId::Neon, MascotScreenContext::MicroApp, MascotExpressionState::Success) => {
            match app_title {
                Some(a) => format!("Boom! {a} morphed cleanly with every private record intact!"),
                None => "Morph complete! Zero data loss and 0 B cloud egress!".to_string(),
            }
        }
        (PersonaId::Neon, MascotScreenContext::MicroApp, MascotExpressionState::SkepticalError) => {
            "Hold up \u{2014} schema guardrails caught an anomaly before saving!".to_string()
        }

        (PersonaId::Neon, MascotScreenContext::PrivacyLedger, MascotExpressionState::Idle) => {
            if is_airgapped {
                "Air-gap shields at 100%! Zero external bytes have ever escaped!".to_string()
            } else {
                "Private LAN lane open \u{2014} every endpoint still strictly audited!".to_string()
            }
        }
        (PersonaId::Neon, MascotScreenContext::PrivacyLedger, MascotExpressionState::Listening) => {
            "Ready to audit or tighten privacy locks on your command!".to_string()
        }
        (PersonaId::Neon, MascotScreenContext::PrivacyLedger, MascotExpressionState::Thinking) => {
            "Verifying SHA-256 proofs and AES-256-GCM vault seals right now!".to_string()
        }
        (
            PersonaId::Neon,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Zero-trust gate cleared {p} for foreground local use!"),
            None => "Zero-trust hardware policy gate actively guarding every sensor!".to_string(),
        },
        (PersonaId::Neon, MascotScreenContext::PrivacyLedger, MascotExpressionState::Success) => {
            "All cryptographic invariants verified \u{2014} 0 B cloud egress confirmed!".to_string()
        }
        (
            PersonaId::Neon,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::SkepticalError,
        ) => "Shields held! Unauthorized egress blocked before leaving RAM!".to_string(),

        (PersonaId::Neon, MascotScreenContext::Models, MascotExpressionState::Idle) => {
            if is_neural_live {
                "On-device GGUF engines charged! Metal & 4-bit KV ready to fly!".to_string()
            } else {
                "Offline deterministic builder ready \u{2014} load GGUF weights anytime!"
                    .to_string()
            }
        }
        (PersonaId::Neon, MascotScreenContext::Models, MascotExpressionState::Listening) => {
            "Listening for tier selection \u{2014} 270M router or 1.7B builder!".to_string()
        }
        (PersonaId::Neon, MascotScreenContext::Models, MascotExpressionState::Thinking) => {
            "Checking pinned SHA-256 digests \u{2014} only authentic weights pass!".to_string()
        }
        (PersonaId::Neon, MascotScreenContext::Models, MascotExpressionState::ActivePeripheral) => {
            match peripheral {
                Some(p) => format!("Coordinating {p} I/O smoothly with local inference memory!"),
                None => "Balancing quantized tensor memory and peripheral polling!".to_string(),
            }
        }
        (PersonaId::Neon, MascotScreenContext::Models, MascotExpressionState::Success) => {
            if is_neural_live {
                "GGUF models verified and live \u{2014} 100% local intelligence!".to_string()
            } else {
                "Model residency tuned for peak local battery and RAM!".to_string()
            }
        }
        (PersonaId::Neon, MascotScreenContext::Models, MascotExpressionState::SkepticalError) => {
            "Digest mismatch or low memory \u{2014} refusing unverified weights!".to_string()
        }

        (PersonaId::Neon, MascotScreenContext::OrbCompact, MascotExpressionState::Idle) => {
            match app_title {
                Some(a) => format!("Lab orb orbiting {a} \u{2014} tap to morph on-device!"),
                None => {
                    "Floating lab orb ready \u{2014} pure local compute in your pocket!".to_string()
                }
            }
        }
        (PersonaId::Neon, MascotScreenContext::OrbCompact, MascotExpressionState::Listening) => {
            "Mic hot locally! Tell me what we're inventing next!".to_string()
        }
        (PersonaId::Neon, MascotScreenContext::OrbCompact, MascotExpressionState::Thinking) => {
            "Local math spinning up \u{2014} instant bundle coming right up!".to_string()
        }
        (
            PersonaId::Neon,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("{p} signal active \u{2014} local pipeline humming!"),
            None => "Hardware telemetry pulsing live \u{2014} zero cloud!".to_string(),
        },
        (PersonaId::Neon, MascotScreenContext::OrbCompact, MascotExpressionState::Success) => {
            "Verified! On-device morph locked in cleanly!".to_string()
        }
        (
            PersonaId::Neon,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::SkepticalError,
        ) => "Anomaly caught! Tap orb to inspect local diagnostics!".to_string(),

        // --- Sable (STRICTLY ZERO '!') ---
        (PersonaId::Sable, MascotScreenContext::Launcher, MascotExpressionState::Idle) => {
            "Local substrate ready. Zero external network egress permitted.".to_string()
        }
        (PersonaId::Sable, MascotScreenContext::Launcher, MascotExpressionState::Listening) => {
            "Capturing local voice input. Audio remains on-device.".to_string()
        }
        (PersonaId::Sable, MascotScreenContext::Launcher, MascotExpressionState::Thinking) => {
            if is_neural_live {
                "Executing quantized local weights. Zero cloud calls.".to_string()
            } else {
                "Synthesizing deterministic local specification.".to_string()
            }
        }
        (
            PersonaId::Sable,
            MascotScreenContext::Launcher,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Peripheral {p} active under foreground local policy."),
            None => "Authorized peripheral active. Data stays on-device.".to_string(),
        },
        (PersonaId::Sable, MascotScreenContext::Launcher, MascotExpressionState::Success) => {
            match app_title {
                Some(a) => format!("{a} compiled and sealed in AES-256-GCM storage."),
                None => "Bundle verified and written to encrypted local vault.".to_string(),
            }
        }
        (
            PersonaId::Sable,
            MascotScreenContext::Launcher,
            MascotExpressionState::SkepticalError,
        ) => "Operation halted. Inspect parameters before retrying.".to_string(),

        (PersonaId::Sable, MascotScreenContext::MicroApp, MascotExpressionState::Idle) => {
            match app_title {
                Some(a) => format!("{a} active. Encrypted local state preserved."),
                None => "Micro-app surface open. State stored exclusively on-device.".to_string(),
            }
        }
        (PersonaId::Sable, MascotScreenContext::MicroApp, MascotExpressionState::Listening) => {
            match app_title {
                Some(a) => format!("Recording revision for {a}. Processing locally."),
                None => "Listening for structural revision. Zero cloud relay.".to_string(),
            }
        }
        (PersonaId::Sable, MascotScreenContext::MicroApp, MascotExpressionState::Thinking) => {
            match app_title {
                Some(a) => format!("Updating {a}. Pre-mutation snapshot retained."),
                None => "Validating declarative layout and workflow guardrails.".to_string(),
            }
        }
        (
            PersonaId::Sable,
            MascotScreenContext::MicroApp,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Routing {p} readings directly into local state."),
            None => "Peripheral input bound to local app state.".to_string(),
        },
        (PersonaId::Sable, MascotScreenContext::MicroApp, MascotExpressionState::Success) => {
            match app_title {
                Some(a) => format!("{a} updated cleanly. Prior snapshot retained."),
                None => "Schema updated and encrypted. Zero bytes exported.".to_string(),
            }
        }
        (
            PersonaId::Sable,
            MascotScreenContext::MicroApp,
            MascotExpressionState::SkepticalError,
        ) => "Validation rejected proposed change. Prior state intact.".to_string(),

        (PersonaId::Sable, MascotScreenContext::PrivacyLedger, MascotExpressionState::Idle) => {
            if is_airgapped {
                "Sovereign air-gap active. Measured cloud egress: 0 B.".to_string()
            } else {
                "Private LAN pairing enabled. Public internet remains blocked.".to_string()
            }
        }
        (
            PersonaId::Sable,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::Listening,
        ) => "Awaiting privacy posture or audit query.".to_string(),
        (PersonaId::Sable, MascotScreenContext::PrivacyLedger, MascotExpressionState::Thinking) => {
            "Verifying cryptographic digests and audit invariants.".to_string()
        }
        (
            PersonaId::Sable,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Enforcing least-privilege grant for {p}."),
            None => "Evaluating zero-trust hardware capability grants.".to_string(),
        },
        (PersonaId::Sable, MascotScreenContext::PrivacyLedger, MascotExpressionState::Success) => {
            "Privacy ledger audit complete. Zero unauthorized egress.".to_string()
        }
        (
            PersonaId::Sable,
            MascotScreenContext::PrivacyLedger,
            MascotExpressionState::SkepticalError,
        ) => "Access denied by air-gap policy. No outbound packet sent.".to_string(),

        (PersonaId::Sable, MascotScreenContext::Models, MascotExpressionState::Idle) => {
            if is_neural_live {
                "Quantized local models resident. Telemetry verified.".to_string()
            } else {
                "Deterministic fallback active. No GGUF weights loaded.".to_string()
            }
        }
        (PersonaId::Sable, MascotScreenContext::Models, MascotExpressionState::Listening) => {
            "Awaiting local model tier or residency command.".to_string()
        }
        (PersonaId::Sable, MascotScreenContext::Models, MascotExpressionState::Thinking) => {
            "Checking SHA-256 checksums against pinned manifests.".to_string()
        }
        (
            PersonaId::Sable,
            MascotScreenContext::Models,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("Coordinating {p} polling with local model budget."),
            None => "Scheduling peripheral I/O within local memory budget.".to_string(),
        },
        (PersonaId::Sable, MascotScreenContext::Models, MascotExpressionState::Success) => {
            if is_neural_live {
                "Model artifacts verified and resident in local RAM.".to_string()
            } else {
                "Model residency posture updated cleanly.".to_string()
            }
        }
        (PersonaId::Sable, MascotScreenContext::Models, MascotExpressionState::SkepticalError) => {
            "Model verification failed. Unverified artifacts rejected.".to_string()
        }

        (PersonaId::Sable, MascotScreenContext::OrbCompact, MascotExpressionState::Idle) => {
            match app_title {
                Some(a) => format!("Orb anchored over {a}. Tap for local control."),
                None => "Compact orb idle. Local execution only.".to_string(),
            }
        }
        (PersonaId::Sable, MascotScreenContext::OrbCompact, MascotExpressionState::Listening) => {
            "Listening on-device. Speak command.".to_string()
        }
        (PersonaId::Sable, MascotScreenContext::OrbCompact, MascotExpressionState::Thinking) => {
            "Processing request locally.".to_string()
        }
        (
            PersonaId::Sable,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::ActivePeripheral,
        ) => match peripheral {
            Some(p) => format!("{p} active. Local vault only."),
            None => "Peripheral stream active locally.".to_string(),
        },
        (PersonaId::Sable, MascotScreenContext::OrbCompact, MascotExpressionState::Success) => {
            "Completed cleanly on-device.".to_string()
        }
        (
            PersonaId::Sable,
            MascotScreenContext::OrbCompact,
            MascotExpressionState::SkepticalError,
        ) => "Execution fault. Tap to review.".to_string(),
    }
}

fn sanitize_raw(input: Option<&str>, persona: PersonaId) -> Option<String> {
    let raw = input?;
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if persona == PersonaId::Sable && ch == '!' {
            out.push('.');
            prev_space = false;
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn sanitize_label(input: Option<&str>, max_chars: usize, persona: PersonaId) -> Option<String> {
    let cleaned = sanitize_raw(input, persona)?;
    Some(truncate_chars(&cleaned, max_chars))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars == 1 {
        return "\u{2026}".to_string();
    }
    let budget = max_chars - 1;
    let mut slice: String = text.chars().take(budget).collect();
    if let Some(last_space) = slice.rfind(' ') {
        if slice[..last_space].chars().count() > budget / 2 {
            slice.truncate(last_space);
        }
    }
    let trimmed = slice.trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ';');
    format!("{trimmed}\u{2026}")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::voice_router::estimate_prompt_tokens;

    #[test]
    fn three_distinct_personas_profiles_and_budget_and_zero_cloud_urls() {
        let profiles = list_persona_profiles();
        assert_eq!(profiles.len(), 3);

        let ids: HashSet<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, HashSet::from(["elaine_fox", "neon", "sable"]));

        let names: HashSet<&str> = profiles.iter().map(|p| p.display_name).collect();
        assert_eq!(names.len(), 3);
        let pre_prompts: HashSet<&str> = profiles.iter().map(|p| p.system_pre_prompt).collect();
        assert_eq!(pre_prompts.len(), 3);
        let tone_hints: HashSet<&str> =
            profiles.iter().map(|p| p.builder_speak_tone_hint).collect();
        assert_eq!(tone_hints.len(), 3);

        for profile in profiles {
            let tokens = estimate_prompt_tokens(profile.builder_speak_tone_hint);
            assert!(
                tokens <= 25,
                "tone hint for {:?} exceeded 25-token target: {tokens}",
                profile.id
            );
            assert!(
                tokens <= MAX_BUILDER_SPEAK_TONE_HINT_TOKENS,
                "tone hint for {:?} exceeded 35-token ceiling: {tokens}",
                profile.id
            );
            assert!(!profile.system_pre_prompt.contains("http://"));
            assert!(!profile.system_pre_prompt.contains("https://"));
            assert!(!profile.tagline.contains("http://"));
            assert!(!profile.tagline.contains("https://"));
            assert!(!profile.accent_light_hex.eq_ignore_ascii_case("#E07A24"));
            assert!(!profile.accent_dark_hex.eq_ignore_ascii_case("#F59E0B"));
        }

        // Architectural accent token checks.
        assert_eq!(
            get_persona_profile(PersonaId::ElaineFox).accent_light_hex,
            "#3B82F6"
        );
        assert_eq!(
            get_persona_profile(PersonaId::ElaineFox).accent_dark_hex,
            "#60A5FA"
        );
        assert_eq!(
            get_persona_profile(PersonaId::Neon).accent_light_hex,
            "#10B981"
        );
        assert_eq!(
            get_persona_profile(PersonaId::Neon).accent_dark_hex,
            "#34D399"
        );
        assert_eq!(
            get_persona_profile(PersonaId::Sable).accent_light_hex,
            "#64748B"
        );
        assert_eq!(
            get_persona_profile(PersonaId::Sable).accent_dark_hex,
            "#94A3B8"
        );
    }

    #[test]
    fn matrix_90_combos_zero_overlap_bounds_and_sable_zero_exclamation_invariant() {
        let mut all_captions = HashSet::new();
        let mut all_compact_hints_per_persona = HashSet::new();

        for screen in MascotScreenContext::ALL {
            for state in MascotExpressionState::ALL {
                let mut per_cell_captions = HashSet::new();
                let mut per_cell_hints = HashSet::new();
                for persona in PersonaId::ALL {
                    let req = PersonaCopyRequest {
                        persona_id: Some(persona),
                        screen,
                        state,
                        active_app_title: Some("Migraine Log".to_string()),
                        active_peripheral: Some("BLE Pulse Ox".to_string()),
                        user_transcript: None,
                        is_airgapped: true,
                        is_neural_live: true,
                    };
                    let out = render_persona_copy(PersonaId::ElaineFox, &req);
                    let cap_len = out.caption.chars().count();
                    let hint_len = out.compact_hint.chars().count();

                    assert!(
                        cap_len > 0 && cap_len <= MAX_PERSONA_CAPTION_CHARS,
                        "caption length {cap_len} out of bounds for ({persona:?}, {screen:?}, {state:?}): {}",
                        out.caption
                    );
                    assert!(
                        cap_len <= TARGET_PERSONA_CAPTION_CHARS,
                        "caption exceeded target 100 chars ({cap_len}): {}",
                        out.caption
                    );
                    assert!(
                        hint_len > 0 && hint_len <= MAX_PERSONA_COMPACT_HINT_CHARS,
                        "compact_hint length {hint_len} out of bounds for ({persona:?}, {state:?}): {}",
                        out.compact_hint
                    );
                    assert!(!out.caption.contains("http://") && !out.caption.contains("https://"));
                    assert!(
                        !out.compact_hint.contains("http://")
                            && !out.compact_hint.contains("https://")
                    );

                    if persona == PersonaId::Sable {
                        assert!(
                            !out.caption.contains('!'),
                            "Sable caption must not contain '!': {}",
                            out.caption
                        );
                        assert!(
                            !out.compact_hint.contains('!'),
                            "Sable compact_hint must not contain '!': {}",
                            out.compact_hint
                        );
                        assert!(
                            !out.voice_ack.contains('!'),
                            "Sable voice_ack must not contain '!': {}",
                            out.voice_ack
                        );
                        assert!(
                            !out.system_pre_prompt.contains('!')
                                && !out.builder_speak_tone_hint.contains('!')
                        );
                    }

                    assert!(
                        per_cell_captions.insert(out.caption.clone()),
                        "duplicate caption across personas for ({screen:?}, {state:?})"
                    );
                    assert!(
                        per_cell_hints.insert(out.compact_hint.clone()),
                        "duplicate compact_hint across personas for ({screen:?}, {state:?})"
                    );
                    all_captions.insert(out.caption);
                    all_compact_hints_per_persona.insert((persona, state, out.compact_hint));
                }
            }
        }

        // All 90 (3 personas x 5 screens x 6 states) captions are completely distinct.
        assert_eq!(all_captions.len(), 90);
        // All 18 (3 personas x 6 states) compact hints are distinct.
        assert_eq!(all_compact_hints_per_persona.len(), 18);
    }

    #[test]
    fn voice_ack_preserves_legacy_keywords_and_sable_has_no_exclamation() {
        let intent_checks: [(&str, &[&str]); 6] = [
            ("Add a medication checklist", &["checklist"]),
            ("Become a private migraine tracker", &["migraine"]),
            ("Switch to a violet dark theme", &["restyling"]),
            ("Build a 25 minute focus timer", &["focus", "timer"]),
            ("Make an expense tracker", &["expense"]),
            ("Prepare an export to CSV", &["export"]),
        ];

        for persona in PersonaId::ALL {
            for (transcript, expected_keywords) in intent_checks {
                let req = PersonaCopyRequest {
                    persona_id: Some(persona),
                    user_transcript: Some(transcript.to_string()),
                    ..Default::default()
                };
                let out = render_persona_copy(PersonaId::ElaineFox, &req);
                let ack_lower = out.voice_ack.to_ascii_lowercase();
                for kw in expected_keywords {
                    assert!(
                        ack_lower.contains(kw),
                        "persona {persona:?} ack {ack_lower:?} missing keyword {kw:?} for {transcript:?}"
                    );
                }
                if persona == PersonaId::Sable {
                    assert!(!out.voice_ack.contains('!'));
                }
                assert!(!ack_lower.contains("http://") && !ack_lower.contains("https://"));
            }
        }
    }

    #[test]
    fn serialization_aliases_and_truncation_bounds_hold_for_adversarial_inputs() {
        // Alias "privacy_ledger" -> PrivacyLedger ("privacy").
        let req: PersonaCopyRequest = serde_json::from_str(
            r#"{
                "screen": "privacy_ledger",
                "state": "active_peripheral",
                "active_app_title": "Extremely Long Micro-App Title With Control\nChars And Extra Words Beyond Limit",
                "active_peripheral": "Very Long BLE Heart Rate & Pulse Oximeter Peripheral Label!",
                "is_airgapped": false,
                "is_neural_live": false
            }"#,
        )
        .expect("deserialize PersonaCopyRequest with alias");
        assert_eq!(req.screen, MascotScreenContext::PrivacyLedger);
        assert_eq!(req.state, MascotExpressionState::ActivePeripheral);

        let out = render_persona_copy(PersonaId::Sable, &req);
        assert_eq!(out.persona_id, PersonaId::Sable);
        assert!(out.caption.chars().count() <= TARGET_PERSONA_CAPTION_CHARS);
        assert!(!out.caption.contains('\n'));
        assert!(!out.caption.contains('!'));

        let wire = serde_json::to_value(&out).expect("serialize PersonaCopyOutput");
        assert_eq!(wire["persona_id"], "sable");
        assert_eq!(wire["accent_light_hex"], "#64748B");
        assert_eq!(wire["accent_dark_hex"], "#94A3B8");
        assert_eq!(wire["ring_accent_hex"], "#64748B");
    }

    #[test]
    fn unicode_emoji_truncate_chars_uses_char_count_and_matches_bounds() {
        // Space at char index 6 <= budget/2 (11), even though UTF-8 byte offset is 24 > 11.
        let emoji_prefix_req = PersonaCopyRequest {
            persona_id: Some(PersonaId::ElaineFox),
            screen: MascotScreenContext::MicroApp,
            state: MascotExpressionState::Success,
            active_app_title: Some("🚀🎉🦊🔥🌟💫 AlphaBetaGammaDelta".to_string()),
            ..Default::default()
        };
        let emoji_prefix_out = render_persona_copy(PersonaId::ElaineFox, &emoji_prefix_req);
        assert_eq!(
            emoji_prefix_out.caption,
            "Updated 🚀🎉🦊🔥🌟💫 AlphaBetaGammaDe\u{2026} cleanly. Honestly, even I'm mildly impressed."
        );
        assert!(emoji_prefix_out.caption.chars().count() <= TARGET_PERSONA_CAPTION_CHARS);

        // 13 supplementary emojis <= 24 char label limit -> must NOT be truncated.
        let thirteen_rockets = "🚀".repeat(13);
        let thirteen_req = PersonaCopyRequest {
            persona_id: Some(PersonaId::ElaineFox),
            screen: MascotScreenContext::MicroApp,
            state: MascotExpressionState::Success,
            active_app_title: Some(thirteen_rockets.clone()),
            ..Default::default()
        };
        let thirteen_out = render_persona_copy(PersonaId::ElaineFox, &thirteen_req);
        assert_eq!(
            thirteen_out.caption,
            format!("Updated {thirteen_rockets} cleanly. Honestly, even I'm mildly impressed.")
        );
        assert!(thirteen_out.caption.chars().count() <= TARGET_PERSONA_CAPTION_CHARS);

        // Space past char midpoint (index 16 > 11) SHOULD break cleanly at word boundary.
        let word_break_req = PersonaCopyRequest {
            persona_id: Some(PersonaId::ElaineFox),
            screen: MascotScreenContext::MicroApp,
            state: MascotExpressionState::Success,
            active_app_title: Some("🚀🎉🦊🔥🌟💫 AlphaBeta GammaDelta".to_string()),
            ..Default::default()
        };
        let word_break_out = render_persona_copy(PersonaId::ElaineFox, &word_break_req);
        assert_eq!(
            word_break_out.caption,
            "Updated 🚀🎉🦊🔥🌟💫 AlphaBeta\u{2026} cleanly. Honestly, even I'm mildly impressed."
        );

        // 30 emojis > 24 char limit -> truncates cleanly to 23 emojis + ellipsis.
        let thirty_req = PersonaCopyRequest {
            persona_id: Some(PersonaId::ElaineFox),
            screen: MascotScreenContext::MicroApp,
            state: MascotExpressionState::Success,
            active_app_title: Some("🚀".repeat(30)),
            ..Default::default()
        };
        let thirty_out = render_persona_copy(PersonaId::ElaineFox, &thirty_req);
        let expected_truncated = format!("{}\u{2026}", "🚀".repeat(23));
        assert_eq!(
            thirty_out.caption,
            format!("Updated {expected_truncated} cleanly. Honestly, even I'm mildly impressed.")
        );
        assert!(thirty_out.caption.chars().count() <= TARGET_PERSONA_CAPTION_CHARS);
    }

    #[test]
    fn parse_persona_copy_request_json_rejects_non_object_values() {
        assert!(parse_persona_copy_request_json("{}").is_ok());
        for bad in [
            "[]",
            "123",
            "true",
            "false",
            "null",
            "\"elaine_fox\"",
            "",
            "   ",
        ] {
            let err = parse_persona_copy_request_json(bad)
                .expect_err(&format!("expected non-object JSON {bad:?} to fail"));
            assert!(
                err.contains("invalid persona context JSON"),
                "unexpected error for {bad:?}: {err}"
            );
        }
    }
}
