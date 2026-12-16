//! Smart Ambiguity Clarification & In-Place Micro-App Preference Patching.
//!
//! When a user creates a micro-app via voice or text (e.g., *"Become an encrypted expense log"*
//! or *"Track my running pace"*), the substrate never silently forces `$ USD` or clutters the
//! fullscreen canvas with configuration dropdowns. Instead:
//! - [`detect_ambiguity`] runs deterministically in `< 50 µs` with zero cloud egress and emits
//!   at most **one** compact [`ClarificationPrompt`] with `<= 4` quick-pick chips for the
//!   Floating Phi Orb pill.
//! - [`apply_clarification_choice`] atomically patches the bundle's units, descriptions, and
//!   [`crate::micro_app::AmbientCurveBackdrop`] metadata in-place while preserving existing encrypted vault records
//!   and honoring `layout_lock`.

use serde::{Deserialize, Serialize};

use crate::medical_templates::is_layout_locked_app_id;
use crate::micro_app::{MicroAppBundle, MicroAppError, UiNode};

/// Domain of a detected user-intent ambiguity on micro-app creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AmbiguityDomain {
    /// Monetary currency choice (`EUR`, `USD`, `Multi-Currency`, or `% Only`).
    Currency,
    /// Relative (`%`) vs absolute raw values for privacy-sensitive trackers.
    RelativeVsAbsolute,
    /// Observation period window (`24h`, `7d`, `30d`, `90d`).
    TimeWindow,
    /// Physical distance, weight, or pace unit (`km`, `mi`, `kg`, `lb`, `% Goal`).
    MeasurementUnit,
    /// Primary asset/ticker focus when creating a watchlist or portfolio tracker.
    AssetTicker,
}

impl AmbiguityDomain {
    /// Parse a wire snake_case domain identifier.
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "currency" => Some(Self::Currency),
            "relative_vs_absolute" => Some(Self::RelativeVsAbsolute),
            "time_window" => Some(Self::TimeWindow),
            "measurement_unit" => Some(Self::MeasurementUnit),
            "asset_ticker" => Some(Self::AssetTicker),
            _ => None,
        }
    }

    /// Canonical snake_case wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Currency => "currency",
            Self::RelativeVsAbsolute => "relative_vs_absolute",
            Self::TimeWindow => "time_window",
            Self::MeasurementUnit => "measurement_unit",
            Self::AssetTicker => "asset_ticker",
        }
    }
}

/// Currency & numeric representation preference chosen locally by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CurrencyMode {
    /// Single ISO-4217 currency code (e.g. `"EUR"`, `"USD"`, `"CHF"`, `"BAM"`, `"GBP"`).
    SingleCurrency {
        /// Uppercase ISO-4217 code.
        code: String,
    },
    /// Multi-currency ledger normalizing entries locally against a base currency.
    MultiCurrencyFx {
        /// Base ISO-4217 code for local rollups.
        base_currency: String,
        /// Tracked ISO-4217 currency codes.
        tracked: Vec<String>,
    },
    /// Pure percentage mode (`%`) hiding raw monetary values on screen for privacy.
    PercentageOnly,
    /// Custom unitless or domain-specific label (e.g., `"km"`, `"mi"`, `"points"`, `"kWh"`).
    Custom {
        /// Unit label applied to numeric inputs and metrics.
        unit: String,
    },
}

/// Single quick-pick option chip inside a [`ClarificationPrompt`] (max 4 chips per prompt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarificationOption {
    /// Stable choice identifier passed back to [`apply_clarification_choice`].
    pub id: String,
    /// Short chip label rendered inside the Floating Phi Orb pill.
    pub label: String,
    /// Resulting unit string applied to numeric widgets (e.g., `"EUR"`, `"USD"`, `"%"`, `"km"`).
    pub patch_unit: String,
    /// Structured preference representation persisted locally.
    pub preference: CurrencyMode,
    /// Whether this chip matches the device locale suggestion (hinted, never forced silently).
    pub is_locale_default: bool,
}

/// Compact single-question clarification surfaced inside the Floating Phi Orb pill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarificationPrompt {
    /// Stable prompt identifier (`clarify_<domain>_<app_id>`).
    pub prompt_id: String,
    /// Target Micro-App identifier.
    pub app_id: String,
    /// Ambiguity domain detected.
    pub domain: AmbiguityDomain,
    /// Concise single-line question for the Floating Phi Orb pill.
    pub question: String,
    /// Up to 4 quick-pick options.
    pub options: Vec<ClarificationOption>,
    /// Optional normalized ISO-4217 locale currency hint (e.g., `"EUR"` or `"USD"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale_hint: Option<String>,
    /// Always `true` so users can dismiss without blocking the micro-app.
    pub dismissible: bool,
}

/// Receipt returned after atomically patching a [`MicroAppBundle`] with a clarification choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarificationPatchReceipt {
    /// Patched Micro-App identifier.
    pub app_id: String,
    /// Domain applied.
    pub domain: AmbiguityDomain,
    /// Choice identifier applied.
    pub choice_id: String,
    /// Resulting unit label patched into widgets.
    pub applied_unit: String,
    /// Number of UI widget nodes updated in-place.
    pub updated_widgets: usize,
    /// New monotonically incremented bundle version.
    pub new_version: u64,
    /// Guaranteed zero cloud egress (`0`).
    pub egress_cloud_bytes: u64,
}

/// Normalize an optional device locale currency hint (e.g. `"eur"`, `"de_DE"`, `"en_US"`, `"BAM"`).
pub fn normalize_locale_currency(raw: Option<&str>) -> String {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "EUR".to_string();
    };
    let upper = val.to_ascii_uppercase();
    match upper.as_str() {
        "EUR" | "USD" | "GBP" | "CHF" | "BAM" | "JPY" | "CAD" | "AUD" => return upper,
        _ => {}
    }
    if upper.ends_with("_US") || upper.ends_with("-US") {
        "USD".to_string()
    } else if upper.ends_with("_GB") || upper.ends_with("-GB") || upper.ends_with("_UK") {
        "GBP".to_string()
    } else if upper.ends_with("_CH") || upper.ends_with("-CH") {
        "CHF".to_string()
    } else if upper.ends_with("_BA") || upper.ends_with("-BA") {
        "BAM".to_string()
    } else if upper.ends_with("_JP") || upper.ends_with("-JP") {
        "JPY".to_string()
    } else {
        "EUR".to_string()
    }
}

fn contains_any_word(lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| {
        if needle.contains(' ') {
            lower.contains(needle)
        } else {
            lower
                .split(|c: char| {
                    !c.is_alphanumeric() && c != '%' && c != '$' && c != '€' && c != '£'
                })
                .any(|tok| tok == *needle)
        }
    })
}

fn has_explicit_currency_or_percent(instruction: &str, lower: &str) -> bool {
    instruction.contains('$')
        || instruction.contains('€')
        || instruction.contains('£')
        || instruction.contains('¥')
        || contains_any_word(
            lower,
            &[
                "usd",
                "eur",
                "euro",
                "euros",
                "dollar",
                "dollars",
                "gbp",
                "pound",
                "pounds",
                "chf",
                "franc",
                "bam",
                "jpy",
                "yen",
                "cad",
                "aud",
                "btc",
                "sol",
                "usdc",
                "multi-currency",
                "multicurrency",
                "percent",
                "percentage",
                "%",
            ],
        )
}

fn has_explicit_measurement_unit(lower: &str) -> bool {
    contains_any_word(
        lower,
        &[
            "km",
            "kilometer",
            "kilometers",
            "mi",
            "mile",
            "miles",
            "kg",
            "kilogram",
            "lb",
            "lbs",
            "pound",
            "pounds",
            "ml",
            "oz",
            "liter",
            "liters",
            "celsius",
            "fahrenheit",
            "bpm",
        ],
    )
}

fn has_explicit_time_window(lower: &str) -> bool {
    contains_any_word(
        lower,
        &[
            "24h", "7d", "30d", "90d", "daily", "weekly", "monthly", "yearly", "today", "quarter",
            "annual", "minute", "minutes", "hour", "hours",
        ],
    )
}

/// Deterministically inspect a voice/text creation instruction in `< 50 µs` and return at most
/// one concise [`ClarificationPrompt`] (with `<= 4` quick-pick chips) when an important unit,
/// currency, or window was omitted.
///
/// Returns `None` when the instruction already specifies an explicit currency/unit, or when
/// no clarification is needed (e.g., Pomodoro focus timer or burnable journal).
pub fn detect_ambiguity(
    instruction: &str,
    app_id: &str,
    locale_currency: Option<&str>,
) -> Option<ClarificationPrompt> {
    let trimmed = instruction.trim();
    if trimmed.is_empty() || is_layout_locked_app_id(app_id) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let locale_code = normalize_locale_currency(locale_currency);

    // 1. Financial / expense / budget / portfolio / invoice apps without explicit currency.
    let is_financial = contains_any_word(
        &lower,
        &[
            "expense",
            "expenses",
            "budget",
            "spend",
            "spending",
            "receipt",
            "receipts",
            "portfolio",
            "net worth",
            "invoice",
            "salary",
            "tax",
            "savings",
            "cashflow",
            "bill",
            "bills",
            "money",
            "finance",
        ],
    );
    if is_financial && !has_explicit_currency_or_percent(trimmed, &lower) {
        let primary = if locale_code == "USD" {
            "USD"
        } else {
            locale_code.as_str()
        };
        let secondary = if primary == "USD" { "EUR" } else { "USD" };
        let options = vec![
            ClarificationOption {
                id: format!("currency_{}", primary.to_ascii_lowercase()),
                label: primary.to_string(),
                patch_unit: primary.to_string(),
                preference: CurrencyMode::SingleCurrency {
                    code: primary.to_string(),
                },
                is_locale_default: true,
            },
            ClarificationOption {
                id: format!("currency_{}", secondary.to_ascii_lowercase()),
                label: secondary.to_string(),
                patch_unit: secondary.to_string(),
                preference: CurrencyMode::SingleCurrency {
                    code: secondary.to_string(),
                },
                is_locale_default: false,
            },
            ClarificationOption {
                id: "currency_multi_fx".to_string(),
                label: "Multi-FX".to_string(),
                patch_unit: "MULTI-FX".to_string(),
                preference: CurrencyMode::MultiCurrencyFx {
                    base_currency: primary.to_string(),
                    tracked: vec![
                        primary.to_string(),
                        secondary.to_string(),
                        "CHF".to_string(),
                    ],
                },
                is_locale_default: false,
            },
            ClarificationOption {
                id: "currency_percent_only".to_string(),
                label: "% Only".to_string(),
                patch_unit: "%".to_string(),
                preference: CurrencyMode::PercentageOnly,
                is_locale_default: false,
            },
        ];
        return Some(ClarificationPrompt {
            prompt_id: format!("clarify_currency_{app_id}"),
            app_id: app_id.to_string(),
            domain: AmbiguityDomain::Currency,
            question: format!(
                "Track amounts in {primary}, {secondary}, Multi-FX, or private % mode?"
            ),
            options,
            locale_hint: Some(primary.to_string()),
            dismissible: true,
        });
    }

    // 2. Distance / pace / workout / weight trackers without explicit unit.
    let is_distance = contains_any_word(
        &lower,
        &[
            "running", "run", "pace", "cycling", "bike", "walk", "distance", "marathon",
        ],
    );
    if is_distance && !has_explicit_measurement_unit(&lower) {
        let metric_default = locale_code != "USD";
        return Some(ClarificationPrompt {
            prompt_id: format!("clarify_unit_{app_id}"),
            app_id: app_id.to_string(),
            domain: AmbiguityDomain::MeasurementUnit,
            question: "Track distance in km, miles, or % of goal?".to_string(),
            options: vec![
                ClarificationOption {
                    id: "unit_km".to_string(),
                    label: "km".to_string(),
                    patch_unit: "km".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "km".to_string(),
                    },
                    is_locale_default: metric_default,
                },
                ClarificationOption {
                    id: "unit_mi".to_string(),
                    label: "mi".to_string(),
                    patch_unit: "mi".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "mi".to_string(),
                    },
                    is_locale_default: !metric_default,
                },
                ClarificationOption {
                    id: "unit_percent_goal".to_string(),
                    label: "% Goal".to_string(),
                    patch_unit: "%".to_string(),
                    preference: CurrencyMode::PercentageOnly,
                    is_locale_default: false,
                },
            ],
            locale_hint: Some(if metric_default { "km" } else { "mi" }.to_string()),
            dismissible: true,
        });
    }

    let is_weight_or_gym = contains_any_word(
        &lower,
        &[
            "weight", "lift", "lifts", "gym", "workout", "squat", "bench", "deadlift",
        ],
    );
    if is_weight_or_gym && !has_explicit_measurement_unit(&lower) {
        let metric_default = locale_code != "USD";
        return Some(ClarificationPrompt {
            prompt_id: format!("clarify_unit_{app_id}"),
            app_id: app_id.to_string(),
            domain: AmbiguityDomain::MeasurementUnit,
            question: "Track weight in kg, lb, or % progress?".to_string(),
            options: vec![
                ClarificationOption {
                    id: "unit_kg".to_string(),
                    label: "kg".to_string(),
                    patch_unit: "kg".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "kg".to_string(),
                    },
                    is_locale_default: metric_default,
                },
                ClarificationOption {
                    id: "unit_lb".to_string(),
                    label: "lb".to_string(),
                    patch_unit: "lb".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "lb".to_string(),
                    },
                    is_locale_default: !metric_default,
                },
                ClarificationOption {
                    id: "unit_percent_goal".to_string(),
                    label: "% Progress".to_string(),
                    patch_unit: "%".to_string(),
                    preference: CurrencyMode::PercentageOnly,
                    is_locale_default: false,
                },
            ],
            locale_hint: Some(if metric_default { "kg" } else { "lb" }.to_string()),
            dismissible: true,
        });
    }

    // 3. Trend / watchlist / analytics tracker without explicit window.
    let is_windowed = contains_any_word(
        &lower,
        &[
            "watchlist",
            "analytics",
            "trend",
            "performance",
            "scorecard",
        ],
    );
    if is_windowed && !has_explicit_time_window(&lower) {
        return Some(ClarificationPrompt {
            prompt_id: format!("clarify_window_{app_id}"),
            app_id: app_id.to_string(),
            domain: AmbiguityDomain::TimeWindow,
            question: "Default curve window: 24h, 7d, 30d, or 90d?".to_string(),
            options: vec![
                ClarificationOption {
                    id: "window_24h".to_string(),
                    label: "24h".to_string(),
                    patch_unit: "24h".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "24h".to_string(),
                    },
                    is_locale_default: false,
                },
                ClarificationOption {
                    id: "window_7d".to_string(),
                    label: "7d".to_string(),
                    patch_unit: "7d".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "7d".to_string(),
                    },
                    is_locale_default: true,
                },
                ClarificationOption {
                    id: "window_30d".to_string(),
                    label: "30d".to_string(),
                    patch_unit: "30d".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "30d".to_string(),
                    },
                    is_locale_default: false,
                },
                ClarificationOption {
                    id: "window_90d".to_string(),
                    label: "90d".to_string(),
                    patch_unit: "90d".to_string(),
                    preference: CurrencyMode::Custom {
                        unit: "90d".to_string(),
                    },
                    is_locale_default: false,
                },
            ],
            locale_hint: Some("7d".to_string()),
            dismissible: true,
        });
    }

    None
}

fn resolve_patch_unit(domain: AmbiguityDomain, choice_id: &str) -> Option<String> {
    let norm = choice_id.trim().to_ascii_lowercase();
    match domain {
        AmbiguityDomain::Currency | AmbiguityDomain::RelativeVsAbsolute => match norm.as_str() {
            "currency_eur" | "eur" => Some("EUR".to_string()),
            "currency_usd" | "usd" => Some("USD".to_string()),
            "currency_gbp" | "gbp" => Some("GBP".to_string()),
            "currency_chf" | "chf" => Some("CHF".to_string()),
            "currency_bam" | "bam" => Some("BAM".to_string()),
            "currency_jpy" | "jpy" => Some("JPY".to_string()),
            "currency_cad" | "cad" => Some("CAD".to_string()),
            "currency_aud" | "aud" => Some("AUD".to_string()),
            "currency_multi_fx" | "multi_fx" | "multi" => Some("MULTI-FX".to_string()),
            "currency_percent_only" | "percent_only" | "percent" | "%" => Some("%".to_string()),
            _ => None,
        },
        AmbiguityDomain::MeasurementUnit => match norm.as_str() {
            "unit_km" | "km" => Some("km".to_string()),
            "unit_mi" | "mi" => Some("mi".to_string()),
            "unit_kg" | "kg" => Some("kg".to_string()),
            "unit_lb" | "lb" => Some("lb".to_string()),
            "unit_percent_goal" | "percent" | "%" => Some("%".to_string()),
            _ => None,
        },
        AmbiguityDomain::TimeWindow => match norm.as_str() {
            "window_24h" | "24h" => Some("24h".to_string()),
            "window_7d" | "7d" => Some("7d".to_string()),
            "window_30d" | "30d" => Some("30d".to_string()),
            "window_90d" | "90d" => Some("90d".to_string()),
            _ => None,
        },
        AmbiguityDomain::AssetTicker => {
            let clean: String = choice_id
                .trim()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '/')
                .take(12)
                .collect();
            if clean.is_empty() {
                None
            } else {
                Some(clean.to_ascii_uppercase())
            }
        }
    }
}

fn patch_ui_node_units(node: &mut UiNode, new_unit: &str, updated: &mut usize) {
    match node {
        UiNode::NumberInput { unit, .. } => {
            *unit = Some(new_unit.to_string());
            *updated += 1;
        }
        UiNode::ProgressBar { unit, .. } => {
            *unit = Some(new_unit.to_string());
            *updated += 1;
        }
        UiNode::Slider { unit, .. } => {
            *unit = Some(new_unit.to_string());
            *updated += 1;
        }
        UiNode::Metric { unit, .. } => {
            *unit = Some(new_unit.to_string());
            *updated += 1;
        }
        UiNode::VStack { children, .. }
        | UiNode::HStack { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Form { children, .. } => {
            for child in children {
                patch_ui_node_units(child, new_unit, updated);
            }
        }
        UiNode::TabGroup { tabs, .. } => {
            for tab in tabs {
                patch_ui_node_units(&mut tab.content, new_unit, updated);
            }
        }
        UiNode::List { item_template, .. } => {
            patch_ui_node_units(item_template, new_unit, updated);
        }
        UiNode::Text { .. }
        | UiNode::Markdown { .. }
        | UiNode::LineChart { .. }
        | UiNode::Table { .. }
        | UiNode::TextInput { .. }
        | UiNode::Toggle { .. }
        | UiNode::Button { .. }
        | UiNode::Timer { .. }
        | UiNode::VoicePromptButton { .. }
        | UiNode::BarChart { .. }
        | UiNode::Checklist { .. }
        | UiNode::SegmentedControl { .. }
        | UiNode::DatePicker { .. }
        | UiNode::SearchBar { .. }
        | UiNode::SuggestionChips { .. }
        | UiNode::KanbanBoard { .. }
        | UiNode::FlashcardDeck { .. } => {}
    }
}

/// Apply a user's quick-pick clarification choice atomically to an existing [`MicroAppBundle`].
///
/// Enforces `layout_lock` protection (frozen medical templates reject structural mutation),
/// preserves `bundle.id` and existing encrypted vault data, updates widget units and optional
/// `ambient_curve` window/subject metadata, and increments `bundle.version`.
pub fn apply_clarification_choice(
    bundle: &mut MicroAppBundle,
    domain: AmbiguityDomain,
    choice_id: &str,
) -> Result<ClarificationPatchReceipt, MicroAppError> {
    if is_layout_locked_app_id(&bundle.id) {
        return Err(MicroAppError::SecurityViolation {
            field: "id".to_string(),
            reason: format!(
                "layout_lock enforced: cannot patch locked medical micro-app '{}'",
                bundle.id
            ),
        });
    }

    let applied_unit =
        resolve_patch_unit(domain, choice_id).ok_or_else(|| MicroAppError::InvalidField {
            field: "choice_id".to_string(),
            reason: format!(
                "unsupported clarification choice '{}' for domain '{}'",
                choice_id,
                domain.as_str()
            ),
        })?;

    let mut updated_widgets = 0usize;
    match domain {
        AmbiguityDomain::TimeWindow => {
            if let Some(curve) = bundle.ambient_curve.as_mut() {
                curve.window_label = Some(applied_unit.clone());
                updated_widgets += 1;
            }
        }
        AmbiguityDomain::Currency
        | AmbiguityDomain::RelativeVsAbsolute
        | AmbiguityDomain::MeasurementUnit
        | AmbiguityDomain::AssetTicker => {
            patch_ui_node_units(&mut bundle.ui_tree, &applied_unit, &mut updated_widgets);
            if let Some(curve) = bundle.ambient_curve.as_mut() {
                curve.observed_subject = Some(format!("{} ({applied_unit})", bundle.title));
            }
        }
    }

    let tag = format!("[{applied_unit}]");
    if !bundle.description.contains(&tag) {
        let base = bundle
            .description
            .split(" [")
            .next()
            .unwrap_or(&bundle.description)
            .trim();
        bundle.description = format!("{base} {tag}");
    }
    bundle.version = bundle.version.saturating_add(1).max(1);

    Ok(ClarificationPatchReceipt {
        app_id: bundle.id.clone(),
        domain,
        choice_id: choice_id.trim().to_string(),
        applied_unit,
        updated_widgets,
        new_version: bundle.version,
        egress_cloud_bytes: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::micro_app::{
        validate_micro_app_bundle, AmbientCurveBackdrop, CurvePolarity, GuardrailCheck,
        GuardrailRule, SwlAction, SwlMobileWorkflow,
    };
    use crate::privacy::PrivacyMode;

    fn sample_expense_bundle() -> MicroAppBundle {
        MicroAppBundle {
            id: "private_expenses".to_string(),
            title: "Private Expense Log".to_string(),
            version: 1,
            description: "Zero-cloud personal spending ledger".to_string(),
            accent_hex: Some("#2563EB".to_string()),
            layout_template: None,
            ambient_curve: AmbientCurveBackdrop::from_series(
                &[42.0, 38.0, 51.0, 47.0, 62.0],
                Some("Spend".to_string()),
                Some("7d".to_string()),
            ),
            swl_workflow: SwlMobileWorkflow {
                name: "expense_flow".to_string(),
                triggers: vec![],
                actions: vec![SwlAction::AppendRecord {
                    id: "log_expense".to_string(),
                    collection: "expenses".to_string(),
                    fields: vec!["amount".to_string()],
                }],
                guardrails: vec![
                    GuardrailRule {
                        id: "g1".to_string(),
                        description: "Zero cloud".to_string(),
                        check: GuardrailCheck::ForbidNetworkEgress,
                    },
                    GuardrailRule {
                        id: "g2".to_string(),
                        description: "Local only".to_string(),
                        check: GuardrailCheck::RequireLocalStorageOnly,
                    },
                ],
            },
            ui_tree: UiNode::VStack {
                id: "root".to_string(),
                spacing: Some(12),
                children: vec![
                    UiNode::Metric {
                        id: "total_metric".to_string(),
                        label: "Total".to_string(),
                        value_key: "total".to_string(),
                        unit: None,
                        trend_key: None,
                    },
                    UiNode::NumberInput {
                        id: "amount_input".to_string(),
                        label: "Amount".to_string(),
                        field: "amount".to_string(),
                        placeholder: Some("0.00".to_string()),
                        min: Some(0.0),
                        max: None,
                        step: Some(0.5),
                        unit: None,
                    },
                ],
            },
            created_by_model: "offline-deterministic".to_string(),
            kv_precision: "RotatedQ4_0".to_string(),
        }
    }

    #[test]
    fn detect_currency_ambiguity_respects_locale_without_forcing_usd() {
        let prompt = detect_ambiguity(
            "Become an encrypted expense log",
            "private_expenses",
            Some("de_DE"),
        )
        .expect("expense log without currency must prompt");
        assert_eq!(prompt.domain, AmbiguityDomain::Currency);
        assert!(prompt.options.len() <= 4);
        assert_eq!(prompt.options[0].label, "EUR");
        assert!(prompt.options[0].is_locale_default);
        assert!(prompt.options.iter().any(|o| o.label == "% Only"));
        assert!(prompt.dismissible);
    }

    #[test]
    fn detect_currency_skips_when_currency_already_specified() {
        assert!(detect_ambiguity(
            "Become an encrypted expense log in EUR",
            "private_expenses",
            Some("en_US")
        )
        .is_none());
        assert!(detect_ambiguity(
            "Track $ budget for groceries",
            "private_expenses",
            Some("en_US")
        )
        .is_none());
        assert!(detect_ambiguity(
            "Become a Pomodoro focus timer",
            "pomodoro_timer",
            Some("en_US")
        )
        .is_none());
    }

    #[test]
    fn detect_measurement_unit_for_running_and_gym() {
        let run = detect_ambiguity("Track my running pace", "run_log", Some("en_US"))
            .expect("running without km/mi should clarify");
        assert_eq!(run.domain, AmbiguityDomain::MeasurementUnit);
        assert_eq!(run.locale_hint.as_deref(), Some("mi"));
        assert!(run
            .options
            .iter()
            .any(|o| o.id == "unit_mi" && o.is_locale_default));

        let gym = detect_ambiguity("Build a 5-lift gym tracker", "gym_log", Some("de_DE"))
            .expect("gym tracker without kg/lb should clarify");
        assert_eq!(gym.domain, AmbiguityDomain::MeasurementUnit);
        assert!(gym
            .options
            .iter()
            .any(|o| o.id == "unit_kg" && o.is_locale_default));

        assert!(
            detect_ambiguity("Track my 10 km running pace", "run_log", Some("en_US")).is_none()
        );
    }

    #[test]
    fn detect_time_window_for_watchlist_without_period() {
        let w = detect_ambiguity("Build a calm performance scorecard", "score", None)
            .expect("scorecard without window should prompt");
        assert_eq!(w.domain, AmbiguityDomain::TimeWindow);
        assert_eq!(w.options.len(), 4);
        assert!(detect_ambiguity("Build a 30d performance scorecard", "score", None).is_none());
    }

    #[test]
    fn apply_clarification_patches_units_and_keeps_bundle_valid() {
        let mut bundle = sample_expense_bundle();
        let receipt = apply_clarification_choice(
            &mut bundle,
            AmbiguityDomain::Currency,
            "currency_percent_only",
        )
        .expect("percent only patch should succeed");
        assert_eq!(receipt.applied_unit, "%");
        assert_eq!(receipt.new_version, 2);
        assert_eq!(receipt.updated_widgets, 2);
        assert_eq!(receipt.egress_cloud_bytes, 0);
        assert!(bundle.description.contains("[%]"));
        assert_eq!(
            bundle.ambient_curve.as_ref().map(|c| c.polarity),
            Some(CurvePolarity::Rising)
        );
        validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("patched bundle must remain schema-valid");
    }

    #[test]
    fn apply_clarification_blocks_layout_locked_medical_apps() {
        let mut locked = sample_expense_bundle();
        locked.id = "polypharmacy_slate".to_string();
        assert!(
            detect_ambiguity("Track medication expenses", "polypharmacy_slate", None).is_none()
        );
        let err =
            apply_clarification_choice(&mut locked, AmbiguityDomain::Currency, "currency_eur")
                .expect_err("layout-locked medical app must reject mutation");
        assert!(matches!(err, MicroAppError::SecurityViolation { .. }));
    }

    #[test]
    fn apply_clarification_rejects_unknown_choice() {
        let mut bundle = sample_expense_bundle();
        let err = apply_clarification_choice(
            &mut bundle,
            AmbiguityDomain::Currency,
            "javascript:alert(1)",
        )
        .expect_err("unknown choice must fail closed");
        assert!(matches!(err, MicroAppError::InvalidField { .. }));
    }

    #[test]
    fn ambient_curve_computes_all_four_polarities_and_validates_intensity_bounds() {
        let rising = AmbientCurveBackdrop::from_series(&[10.0, 14.0, 18.0, 25.0], None, None)
            .expect("rising");
        assert_eq!(rising.polarity, CurvePolarity::Rising);

        let drawdown = AmbientCurveBackdrop::from_series(&[100.0, 82.0, 70.0, 55.0], None, None)
            .expect("drawdown");
        assert_eq!(drawdown.polarity, CurvePolarity::Drawdown);

        let flat =
            AmbientCurveBackdrop::from_series(&[50.0, 50.0, 50.0, 50.0], None, None).expect("flat");
        assert_eq!(flat.polarity, CurvePolarity::Flat);

        let volatile = AmbientCurveBackdrop::from_series(
            &[50.0, 100.0, 10.0, 95.0, 20.0, 55.0],
            Some("Swings".to_string()),
            Some("24h".to_string()),
        )
        .expect("volatile");
        assert_eq!(volatile.polarity, CurvePolarity::Volatile);

        let mut bad = sample_expense_bundle();
        bad.ambient_curve = Some(AmbientCurveBackdrop {
            normalized_points: vec![0.1, 0.9],
            polarity: CurvePolarity::Rising,
            intensity: 0.75, // exceeds WCAG AAA ceiling 0.22
            observed_subject: None,
            window_label: None,
        });
        assert!(matches!(
            validate_micro_app_bundle(&bad, PrivacyMode::SovereignDeviceOnly),
            Err(MicroAppError::InvalidField { .. })
        ));
    }
}
