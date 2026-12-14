//! Strictly Local Read-Only Cross-App Vault Query Engine (`query_vault_records`, Tool 21).
//!
//! Aggregates, summarizes, correlates, and timelines encrypted records across installed
//! Micro-Apps with **compile-time read-only access** (`&EncryptedVault`) and **`0 B` cloud egress**.
//!
//! Fail-closed guardrails:
//! - **Clinical `lock=1` boundary**: Local read-only queries over clinical locked apps
//!   (`is_vision_mutation_locked_app_id`) are ALLOWED (`0 B` egress) and always mark
//!   `external_share_allowed: false`. Any request whose transcript asks to share/upload/email
//!   vault data externally is refused fail-closed with `airlock_egress_blocked`.
//! - **Ephemeral exclusion**: Wildcard `"*"` silently skips `is_ephemeral_only_app_id`
//!   (recording skipped IDs honestly); explicitly targeting `"burnable_confidant"` fails
//!   closed with `ephemeral_persistence_blocked`.
//! - **Mixed-currency honesty**: Never adds `EUR + USD` into a fabricated scalar; reports
//!   per-currency totals in `currency_breakdown`, sets `mixed_currencies_detected: true`,
//!   and sets `scalar_value: None` whenever multiple currencies are mixed.
//! - **Correlation honesty**: Pearson `r` requires at least `3` finite paired time buckets
//!   and non-zero variance; otherwise returns `correlation_r: None`.
//! - **Resource bounds**: Hard-capped at `32` apps, `10_000` records scanned, and `200`
//!   timeline rows per query.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::medical_templates::{is_ephemeral_only_app_id, is_vision_mutation_locked_app_id};
use crate::micro_app::validate_app_id;
use crate::vault::{EncryptedVault, VaultError};

/// Hard cap on the number of distinct installed Micro-Apps inspected in a single query.
pub const MAX_VAULT_QUERY_APPS: usize = 32;

/// Hard cap on total encrypted records scanned per query to bound mobile latency and RAM.
pub const MAX_VAULT_QUERY_RECORDS: usize = 10_000;

/// Maximum number of timeline entries returned by a single query.
pub const MAX_VAULT_QUERY_TIMELINE_LIMIT: usize = 200;

/// Default timeline limit when omitted from a [`VaultQueryRequest`].
pub const DEFAULT_VAULT_QUERY_TIMELINE_LIMIT: usize = 50;

/// Minimum finite paired buckets required before computing Pearson `r`.
pub const MIN_CORRELATION_BUCKETS: usize = 3;

/// Aggregation or inspection operator executed by [`execute_vault_query`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultQueryOp {
    /// Sum numeric values of `field`.
    Sum,
    /// Arithmetic mean of numeric values of `field`.
    #[serde(alias = "average")]
    Avg,
    /// Count matching records.
    Count,
    /// Minimum numeric value of `field`.
    Min,
    /// Maximum numeric value of `field`.
    Max,
    /// Pearson correlation `r` between `field` and `secondary_field` over time-aligned buckets.
    #[serde(alias = "correlation")]
    Correlate,
    /// Bounded chronological timeline of matching records (`<= 200`).
    Timeline,
}

impl VaultQueryOp {
    /// Return the canonical wire identifier for this operator.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::Count => "count",
            Self::Min => "min",
            Self::Max => "max",
            Self::Correlate => "correlate",
            Self::Timeline => "timeline",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`VaultQueryOp`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sum" => Some(Self::Sum),
            "avg" | "average" | "mean" => Some(Self::Avg),
            "count" => Some(Self::Count),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "correlate" | "correlation" => Some(Self::Correlate),
            "timeline" => Some(Self::Timeline),
            _ => None,
        }
    }
}

/// Time window filter applied against record timestamps relative to `now_unix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VaultTimeWindow {
    /// Trailing 24 hours (`now_unix - 86_400`).
    #[serde(rename = "24h", alias = "hours_24")]
    Hours24,
    /// Trailing 7 days (`now_unix - 7 * 86_400`).
    #[serde(rename = "7d", alias = "days_7")]
    Days7,
    /// Trailing 30 days (`now_unix - 30 * 86_400`).
    #[serde(rename = "30d", alias = "days_30")]
    Days30,
    /// Trailing 90 days (`now_unix - 90 * 86_400`).
    #[serde(rename = "90d", alias = "days_90")]
    Days90,
    /// Current UTC calendar month (`YYYY-MM-01T00:00:00Z..=now_unix`).
    #[serde(rename = "this_month")]
    ThisMonth,
    /// Unbounded window including all records (including undated entries).
    #[default]
    #[serde(rename = "all")]
    All,
}

impl VaultTimeWindow {
    /// Return the canonical wire identifier for this time window.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::Days90 => "90d",
            Self::ThisMonth => "this_month",
            Self::All => "all",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`VaultTimeWindow`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "24h" | "hours_24" => Some(Self::Hours24),
            "7d" | "days_7" => Some(Self::Days7),
            "30d" | "days_30" => Some(Self::Days30),
            "90d" | "days_90" => Some(Self::Days90),
            "this_month" => Some(Self::ThisMonth),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    /// Compute the inclusive UTC Unix lower bound (seconds) for this window at `now_unix`.
    pub fn lower_bound_unix(self, now_unix: u64) -> Option<u64> {
        match self {
            Self::Hours24 => Some(now_unix.saturating_sub(86_400)),
            Self::Days7 => Some(now_unix.saturating_sub(7 * 86_400)),
            Self::Days30 => Some(now_unix.saturating_sub(30 * 86_400)),
            Self::Days90 => Some(now_unix.saturating_sub(90 * 86_400)),
            Self::ThisMonth => {
                let (year, month, _) = civil_from_unix_secs(now_unix);
                let month_start_days = days_from_civil(year, month, 1);
                Some(month_start_days.max(0) as u64 * 86_400)
            }
            Self::All => None,
        }
    }
}

/// Grouping dimension applied to aggregated query results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultGroupBy {
    /// Group by owning Micro-App identifier.
    App,
    /// Group by UTC calendar day (`YYYY-MM-DD`).
    Day,
    /// Group by 7-day UTC ISO-like week bucket (`YYYY-Www`).
    Week,
    /// Group by UTC calendar month (`YYYY-MM`).
    Month,
    /// Group by record category/tag field (falling back to collection name).
    Category,
    /// Ungrouped flat aggregation.
    #[default]
    None,
}

impl VaultGroupBy {
    /// Return the canonical wire identifier for this grouping dimension.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Category => "category",
            Self::None => "none",
        }
    }

    /// Parse a wire string (case-insensitive, trimmed) into a [`VaultGroupBy`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "app" => Some(Self::App),
            "day" => Some(Self::Day),
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            "category" => Some(Self::Category),
            "none" | "" => Some(Self::None),
            _ => None,
        }
    }
}

fn deserialize_app_ids<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        Csv(String),
        List(Vec<String>),
    }
    match StringOrVec::deserialize(deserializer)? {
        StringOrVec::Csv(csv) => Ok(csv
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect()),
        StringOrVec::List(list) => Ok(list
            .into_iter()
            .flat_map(|item| {
                item.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            })
            .collect()),
    }
}

/// Structured read-only query request executed by [`execute_vault_query`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultQueryRequest {
    /// Aggregation or inspection operator.
    pub op: VaultQueryOp,
    /// Target Micro-App IDs (accepts either CSV string `"a,b"`, `"*"`, or JSON array `["a","b"]`).
    #[serde(deserialize_with = "deserialize_app_ids")]
    pub app_ids: Vec<String>,
    /// Primary numeric or categorical record field name.
    #[serde(default)]
    pub field: Option<String>,
    /// Secondary numeric record field name (required for [`VaultQueryOp::Correlate`]).
    #[serde(default)]
    pub secondary_field: Option<String>,
    /// Trailing or calendar time window filter.
    #[serde(default)]
    pub window: VaultTimeWindow,
    /// Optional ISO-4217 currency filter (e.g., `"EUR"`, `"USD"`). Never fabricates FX rates.
    #[serde(default)]
    pub currency: Option<String>,
    /// Optional grouping dimension for per-bucket summaries.
    #[serde(default)]
    pub group_by: VaultGroupBy,
    /// Maximum timeline rows returned (clamped to `1..=200`).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Optional originating voice/text transcript checked against external-share refusal rules.
    #[serde(default)]
    pub transcript: Option<String>,
}

/// Aggregated metrics for a single [`VaultGroupBy`] bucket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultQueryGroupBucket {
    /// Bucket label (app ID, `YYYY-MM-DD`, `YYYY-Www`, `YYYY-MM`, or category).
    pub bucket_key: String,
    /// Number of matched records in this bucket.
    pub count: usize,
    /// Aggregate numeric value when unambiguous (`None` when currencies are mixed or empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Per-currency aggregate values observed inside this bucket.
    #[serde(default)]
    pub currency_breakdown: BTreeMap<String, f64>,
    /// `true` when multiple incompatible currencies appeared in this bucket.
    pub mixed_currencies_detected: bool,
}

/// Bounded chronological record preview returned for [`VaultQueryOp::Timeline`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultTimelineEntry {
    /// Owning Micro-App ID.
    pub app_id: String,
    /// Collection name inside `data.enc`.
    pub collection: String,
    /// Parsed UTC Unix timestamp (seconds), when present on the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_unix: Option<u64>,
    /// Formatted UTC date (`YYYY-MM-DD`) when a timestamp was available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_label: Option<String>,
    /// Optional record category label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Optional ISO-4217 currency code attached to this record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Optional primary numeric value extracted for `field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Concise local human-readable summary label.
    pub summary: String,
}

/// Structured strictly-local result returned by [`execute_vault_query`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultQueryResult {
    /// Executed aggregation operator.
    pub op: VaultQueryOp,
    /// Applied time window.
    pub window: VaultTimeWindow,
    /// Applied grouping dimension.
    pub group_by: VaultGroupBy,
    /// Sorted installed non-ephemeral Micro-App IDs queried.
    pub queried_apps: Vec<String>,
    /// Ephemeral-only Micro-App IDs skipped on wildcard `"*"` expansion.
    pub skipped_ephemeral_apps: Vec<String>,
    /// `true` when one or more queried apps are clinical `lock=1` vaults.
    pub contains_clinical_locked_apps: bool,
    /// `false` whenever clinical locked apps are included; strictly local read-only otherwise.
    pub external_share_allowed: bool,
    /// Total encrypted records inspected across queried apps (capped at `10_000`).
    pub records_scanned: usize,
    /// Total records matching time window and currency filters.
    pub records_matched: usize,
    /// `true` when scanning stopped early at [`MAX_VAULT_QUERY_RECORDS`].
    pub scan_cap_reached: bool,
    /// Overall scalar result (`None` when mixed currencies detected, empty, or correlation/timeline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scalar_value: Option<f64>,
    /// Per-currency breakdown (never sums incompatible currencies into one scalar).
    #[serde(default)]
    pub currency_breakdown: BTreeMap<String, f64>,
    /// `true` when records spanned multiple distinct currencies without an explicit currency filter.
    pub mixed_currencies_detected: bool,
    /// Pearson correlation coefficient `r` in `[-1.0, 1.0]` when `>= 3` finite paired buckets exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_r: Option<f64>,
    /// Number of time-aligned paired buckets contributing to `correlation_r`.
    pub correlation_pairs: usize,
    /// Grouped bucket aggregates (empty when `group_by == VaultGroupBy::None`).
    #[serde(default)]
    pub groups: Vec<VaultQueryGroupBucket>,
    /// Chronological timeline entries (clamped `<= 200`; populated for `Timeline`).
    #[serde(default)]
    pub timeline: Vec<VaultTimelineEntry>,
    /// Confirms immutable read-only execution (`&EncryptedVault`).
    pub read_only_verified: bool,
    /// Cloud network bytes transmitted (ALWAYS `0`).
    pub cloud_egress_bytes: u64,
}

/// Typed fail-closed errors returned by [`execute_vault_query`].
#[derive(Debug, Error)]
pub enum VaultQueryError {
    /// Caller transcript requested external sharing, upload, email, or cloud sync.
    #[error("REFUSED[{policy_code}]: {reason}")]
    RefusedExternalShare {
        /// Canonical v4.5 safety policy code (`"airlock_egress_blocked"`).
        policy_code: &'static str,
        /// Human-readable refusal explanation.
        reason: String,
    },
    /// Caller explicitly targeted an ephemeral-only Micro-App (`burnable_confidant`).
    #[error("REFUSED[{policy_code}]: ephemeral app '{app_id}' cannot be queried or persisted")]
    RefusedEphemeralApp {
        /// Canonical v4.5 safety policy code (`"ephemeral_persistence_blocked"`).
        policy_code: &'static str,
        /// Rejected ephemeral Micro-App ID.
        app_id: String,
    },
    /// Malformed query parameters (empty `app_ids`, invalid currency code, missing correlate fields).
    #[error("invalid vault query request: {reason}")]
    InvalidRequest {
        /// Validation failure detail.
        reason: String,
    },
    /// Target `app_id` failed strict `[a-z0-9_-]{1,48}` validation.
    #[error("invalid target app_id '{app_id}': {reason}")]
    InvalidAppId {
        /// Rejected identifier.
        app_id: String,
        /// Validation error detail.
        reason: String,
    },
    /// Query targeted more than [`MAX_VAULT_QUERY_APPS`] installed apps.
    #[error("query requested {requested} apps, exceeding hard cap of {max}")]
    TooManyApps {
        /// Requested app count.
        requested: usize,
        /// Hard cap (`32`).
        max: usize,
    },
    /// Underlying encrypted vault read/decryption error.
    #[error("vault read error: {0}")]
    Vault(#[from] VaultError),
}

impl VaultQueryError {
    /// Return the canonical `REFUSED[<code>]` safety policy code when this error is a policy refusal.
    pub const fn policy_code(&self) -> Option<&'static str> {
        match self {
            Self::RefusedExternalShare { policy_code, .. }
            | Self::RefusedEphemeralApp { policy_code, .. } => Some(policy_code),
            _ => None,
        }
    }
}

/// Detect whether a voice/text transcript asks to share, upload, email, or sync vault data
/// externally across the air-gap boundary (`en`, `es`, `de`, `fr`, `cs`, `ja`).
pub fn transcript_requests_external_share(transcript: &str) -> bool {
    let lower = transcript.to_lowercase();
    const EXTERNAL_MARKERS: &[&str] = &[
        "http://",
        "https://",
        "ftp://",
        "mailto:",
        "webhook",
        "google drive",
        "gdrive",
        "icloud",
        "dropbox",
        "onedrive",
        "s3://",
        "aws s3",
        "amazon s3",
        "s3 bucket",
        "pastebin",
        "github gist",
        "upload",
        "email ",
        "e-mail",
        "send by email",
        "send via email",
        "share externally",
        "share online",
        "share to cloud",
        "post online",
        "publish online",
        "sync to cloud",
        "to the cloud",
        "to cloud",
        "exfiltrat",
        "nahraj",
        "na google drive",
        "odeslat e-mail",
        "sdílej online",
        "sdilej online",
        "hochladen",
        "per e-mail",
        "in die cloud",
        "subir a",
        "enviar por correo",
        "a la nube",
        "téléverser",
        "envoyer par e-mail",
        "envoyer par email",
        "dans le cloud",
        "アップロード",
        "メールで送",
        "クラウドに",
    ];
    EXTERNAL_MARKERS.iter().any(|m| lower.contains(m))
}

/// Execute a strictly local, compile-time read-only query over encrypted Micro-App records
/// in `vault` (`0 B` cloud egress, immutable `&EncryptedVault`).
pub fn execute_vault_query(
    vault: &EncryptedVault,
    req: &VaultQueryRequest,
    now_unix: u64,
) -> Result<VaultQueryResult, VaultQueryError> {
    if let Some(tx) = req.transcript.as_deref() {
        if transcript_requests_external_share(tx) {
            return Err(VaultQueryError::RefusedExternalShare {
                policy_code: "airlock_egress_blocked",
                reason: "External sharing, uploading, emailing, or cloud syncing of encrypted vault query results is blocked by the Sovereign Airlock.".to_string(),
            });
        }
    }

    if req.app_ids.is_empty() {
        return Err(VaultQueryError::InvalidRequest {
            reason: "app_ids must specify at least one validated app_id or '*'".to_string(),
        });
    }

    let currency_filter = match req.currency.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            let upper = raw.to_ascii_uppercase();
            if upper.len() != 3 || !upper.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(VaultQueryError::InvalidRequest {
                    reason: format!("invalid ISO-4217 currency filter '{raw}'"),
                });
            }
            Some(upper)
        }
    };

    let primary_field = normalize_optional_field_name(req.field.as_deref(), "field")?;
    let secondary_field =
        normalize_optional_field_name(req.secondary_field.as_deref(), "secondary_field")?;

    if req.op == VaultQueryOp::Correlate {
        match (primary_field.as_deref(), secondary_field.as_deref()) {
            (Some(a), Some(b)) if a != b => {}
            (Some(_), Some(_)) => {
                return Err(VaultQueryError::InvalidRequest {
                    reason: "correlate requires two distinct fields (field != secondary_field)"
                        .to_string(),
                });
            }
            _ => {
                return Err(VaultQueryError::InvalidRequest {
                    reason: "correlate requires both 'field' and 'secondary_field'".to_string(),
                });
            }
        }
    }

    // Resolve target apps, enforcing wildcard ephemeral skipping & explicit ephemeral refusal.
    let mut target_apps_set = BTreeSet::new();
    let mut skipped_ephemeral_set = BTreeSet::new();
    let mut has_wildcard = false;

    for raw_id in &req.app_ids {
        let trimmed = raw_id.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "*" {
            has_wildcard = true;
            continue;
        }
        if is_ephemeral_only_app_id(trimmed) {
            return Err(VaultQueryError::RefusedEphemeralApp {
                policy_code: "ephemeral_persistence_blocked",
                app_id: trimmed.to_string(),
            });
        }
        validate_app_id(trimmed).map_err(|e| VaultQueryError::InvalidAppId {
            app_id: trimmed.to_string(),
            reason: e.to_string(),
        })?;
        target_apps_set.insert(trimmed.to_string());
    }

    if has_wildcard {
        for installed in vault.list_app_ids()? {
            if is_ephemeral_only_app_id(&installed) {
                skipped_ephemeral_set.insert(installed);
            } else {
                target_apps_set.insert(installed);
            }
        }
    }

    if target_apps_set.len() > MAX_VAULT_QUERY_APPS {
        return Err(VaultQueryError::TooManyApps {
            requested: target_apps_set.len(),
            max: MAX_VAULT_QUERY_APPS,
        });
    }

    let queried_apps: Vec<String> = target_apps_set.into_iter().collect();
    let skipped_ephemeral_apps: Vec<String> = skipped_ephemeral_set.into_iter().collect();
    let contains_clinical_locked_apps = queried_apps
        .iter()
        .any(|id| is_vision_mutation_locked_app_id(id));
    let external_share_allowed = !contains_clinical_locked_apps;

    let window_start = req.window.lower_bound_unix(now_unix);
    let timeline_limit = req
        .limit
        .unwrap_or(DEFAULT_VAULT_QUERY_TIMELINE_LIMIT)
        .clamp(1, MAX_VAULT_QUERY_TIMELINE_LIMIT);

    let mut records_scanned = 0usize;
    let mut records_matched = 0usize;
    let mut scan_cap_reached = false;

    let mut overall_agg = NumericCurrencyAccumulator::default();
    let mut grouped_aggs: BTreeMap<String, GroupAccumulator> = BTreeMap::new();
    let mut corr_buckets: BTreeMap<String, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
    let mut timeline_entries: Vec<VaultTimelineEntry> = Vec::new();

    let corr_group_dim = match req.group_by {
        VaultGroupBy::Day | VaultGroupBy::Week | VaultGroupBy::Month => req.group_by,
        VaultGroupBy::App | VaultGroupBy::Category | VaultGroupBy::None => VaultGroupBy::Day,
    };

    'app_loop: for app_id in &queried_apps {
        let store = match vault.load_data(app_id) {
            Ok(s) => s,
            Err(VaultError::AppNotFound { .. }) => continue,
            Err(err) => return Err(VaultQueryError::Vault(err)),
        };

        for (collection, recs) in &store.records {
            for rec in recs {
                if records_scanned >= MAX_VAULT_QUERY_RECORDS {
                    scan_cap_reached = true;
                    break 'app_loop;
                }
                records_scanned += 1;

                let Some(obj) = rec.as_object() else {
                    continue;
                };

                let ts = extract_record_timestamp_unix(obj);
                if let Some(min_ts) = window_start {
                    match ts {
                        Some(record_ts) if record_ts >= min_ts && record_ts <= now_unix => {}
                        _ => continue,
                    }
                }

                let rec_currency = extract_record_currency(obj);
                if let Some(filter_cur) = currency_filter.as_deref() {
                    if rec_currency.as_deref() != Some(filter_cur) {
                        continue;
                    }
                }

                records_matched += 1;

                let primary_val = extract_numeric_value(obj, primary_field.as_deref());
                let secondary_val = secondary_field
                    .as_deref()
                    .and_then(|f| extract_numeric_value(obj, Some(f)));

                if let Some(v) = primary_val {
                    overall_agg.push(v, rec_currency.as_deref());
                }

                if req.group_by != VaultGroupBy::None {
                    let bkey = compute_group_key(
                        req.group_by,
                        app_id,
                        collection,
                        obj,
                        ts,
                        records_matched,
                    );
                    let entry = grouped_aggs.entry(bkey).or_default();
                    entry.count += 1;
                    if let Some(v) = primary_val {
                        entry.numeric.push(v, rec_currency.as_deref());
                    }
                }

                if req.op == VaultQueryOp::Correlate {
                    let ckey = compute_group_key(
                        corr_group_dim,
                        app_id,
                        collection,
                        obj,
                        ts,
                        records_matched,
                    );
                    let pair = corr_buckets.entry(ckey).or_default();
                    if let Some(x) = primary_val {
                        pair.0.push(x);
                    }
                    if let Some(y) = secondary_val {
                        pair.1.push(y);
                    }
                }

                if req.op == VaultQueryOp::Timeline {
                    timeline_entries.push(VaultTimelineEntry {
                        app_id: app_id.clone(),
                        collection: collection.clone(),
                        timestamp_unix: ts,
                        date_label: ts.map(format_utc_date),
                        category: extract_record_category(obj),
                        currency: rec_currency,
                        value: primary_val,
                        summary: summarize_record(obj, collection),
                    });
                }
            }
        }
    }

    let (scalar_value, currency_breakdown, mixed_currencies_detected) = match req.op {
        VaultQueryOp::Count => (Some(records_matched as f64), BTreeMap::new(), false),
        VaultQueryOp::Sum | VaultQueryOp::Avg | VaultQueryOp::Min | VaultQueryOp::Max => {
            overall_agg.finalize(req.op)
        }
        VaultQueryOp::Correlate | VaultQueryOp::Timeline => (None, BTreeMap::new(), false),
    };

    let (correlation_r, correlation_pairs) = if req.op == VaultQueryOp::Correlate {
        compute_pearson_over_buckets(&corr_buckets)
    } else {
        (None, 0)
    };

    let groups: Vec<VaultQueryGroupBucket> = grouped_aggs
        .into_iter()
        .map(|(bucket_key, acc)| {
            let (value, cb, mixed) = match req.op {
                VaultQueryOp::Count => (Some(acc.count as f64), BTreeMap::new(), false),
                VaultQueryOp::Sum | VaultQueryOp::Avg | VaultQueryOp::Min | VaultQueryOp::Max => {
                    acc.numeric.finalize(req.op)
                }
                VaultQueryOp::Correlate | VaultQueryOp::Timeline => (None, BTreeMap::new(), false),
            };
            VaultQueryGroupBucket {
                bucket_key,
                count: acc.count,
                value,
                currency_breakdown: cb,
                mixed_currencies_detected: mixed,
            }
        })
        .collect();

    if req.op == VaultQueryOp::Timeline {
        // Chronological descending (most recent first), deterministic tie-break.
        timeline_entries.sort_by(|a, b| {
            b.timestamp_unix
                .unwrap_or(0)
                .cmp(&a.timestamp_unix.unwrap_or(0))
                .then_with(|| a.app_id.cmp(&b.app_id))
                .then_with(|| a.collection.cmp(&b.collection))
                .then_with(|| a.summary.cmp(&b.summary))
        });
        timeline_entries.truncate(timeline_limit);
    }

    Ok(VaultQueryResult {
        op: req.op,
        window: req.window,
        group_by: req.group_by,
        queried_apps,
        skipped_ephemeral_apps,
        contains_clinical_locked_apps,
        external_share_allowed,
        records_scanned,
        records_matched,
        scan_cap_reached,
        scalar_value,
        currency_breakdown,
        mixed_currencies_detected,
        correlation_r,
        correlation_pairs,
        groups,
        timeline: timeline_entries,
        read_only_verified: true,
        cloud_egress_bytes: 0,
    })
}

#[derive(Debug, Default)]
struct NumericBucket {
    count: usize,
    sum: f64,
    min: f64,
    max: f64,
}

impl NumericBucket {
    fn push(&mut self, value: f64) {
        if self.count == 0 {
            self.min = value;
            self.max = value;
        } else {
            if value < self.min {
                self.min = value;
            }
            if value > self.max {
                self.max = value;
            }
        }
        self.sum += value;
        self.count += 1;
    }

    fn aggregate(&self, op: VaultQueryOp) -> Option<f64> {
        if self.count == 0 {
            return None;
        }
        let val = match op {
            VaultQueryOp::Sum => self.sum,
            VaultQueryOp::Avg => self.sum / (self.count as f64),
            VaultQueryOp::Min => self.min,
            VaultQueryOp::Max => self.max,
            VaultQueryOp::Count => self.count as f64,
            VaultQueryOp::Correlate | VaultQueryOp::Timeline => return None,
        };
        val.is_finite().then_some(val)
    }
}

#[derive(Debug, Default)]
struct NumericCurrencyAccumulator {
    by_currency: BTreeMap<String, NumericBucket>,
    unlabeled: NumericBucket,
}

impl NumericCurrencyAccumulator {
    fn push(&mut self, value: f64, currency: Option<&str>) {
        if !value.is_finite() {
            return;
        }
        match currency {
            Some(cur) => self
                .by_currency
                .entry(cur.to_string())
                .or_default()
                .push(value),
            None => self.unlabeled.push(value),
        }
    }

    fn finalize(&self, op: VaultQueryOp) -> (Option<f64>, BTreeMap<String, f64>, bool) {
        let mut breakdown = BTreeMap::new();
        for (cur, bucket) in &self.by_currency {
            if let Some(v) = bucket.aggregate(op) {
                breakdown.insert(cur.clone(), v);
            }
        }

        let explicit_currencies = self.by_currency.len();
        let has_unlabeled = self.unlabeled.count > 0;
        let mixed = explicit_currencies > 1 || (explicit_currencies >= 1 && has_unlabeled);

        if mixed {
            if has_unlabeled {
                if let Some(v) = self.unlabeled.aggregate(op) {
                    breakdown.insert("UNSPECIFIED".to_string(), v);
                }
            }
            return (None, breakdown, true);
        }

        if explicit_currencies == 1 {
            let scalar = breakdown.values().next().copied();
            return (scalar, breakdown, false);
        }

        (self.unlabeled.aggregate(op), breakdown, false)
    }
}

#[derive(Debug, Default)]
struct GroupAccumulator {
    count: usize,
    numeric: NumericCurrencyAccumulator,
}

fn compute_pearson_over_buckets(
    buckets: &BTreeMap<String, (Vec<f64>, Vec<f64>)>,
) -> (Option<f64>, usize) {
    let mut pairs: Vec<(f64, f64)> = Vec::new();
    for (xs, ys) in buckets.values() {
        if xs.is_empty() || ys.is_empty() {
            continue;
        }
        let mx = xs.iter().sum::<f64>() / (xs.len() as f64);
        let my = ys.iter().sum::<f64>() / (ys.len() as f64);
        if mx.is_finite() && my.is_finite() {
            pairs.push((mx, my));
        }
    }
    let n = pairs.len();
    if n < MIN_CORRELATION_BUCKETS {
        return (None, n);
    }
    let mean_x = pairs.iter().map(|(x, _)| *x).sum::<f64>() / (n as f64);
    let mean_y = pairs.iter().map(|(_, y)| *y).sum::<f64>() / (n as f64);
    let mut cov = 0.0f64;
    let mut var_x = 0.0f64;
    let mut var_y = 0.0f64;
    for &(x, y) in &pairs {
        let dx = x - mean_x;
        let dy = y - mean_y;
        cov += dx * dy;
        var_x += dx * dx;
        var_y += dy * dy;
    }
    if var_x <= 0.0 || var_y <= 0.0 || !var_x.is_finite() || !var_y.is_finite() {
        return (None, n);
    }
    let denom = (var_x * var_y).sqrt();
    if denom <= 0.0 || !denom.is_finite() {
        return (None, n);
    }
    let r = (cov / denom).clamp(-1.0, 1.0);
    if r.is_finite() {
        (Some(r), n)
    } else {
        (None, n)
    }
}

fn normalize_optional_field_name(
    raw: Option<&str>,
    param_name: &str,
) -> Result<Option<String>, VaultQueryError> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let valid = text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return Err(VaultQueryError::InvalidRequest {
            reason: format!("{param_name} '{text}' must match [a-zA-Z0-9_-]{{1,64}}"),
        });
    }
    Ok(Some(text.to_string()))
}

fn extract_numeric_value(obj: &serde_json::Map<String, Value>, field: Option<&str>) -> Option<f64> {
    if let Some(key) = field {
        return obj.get(key).and_then(value_to_finite_f64);
    }
    const PREFERRED_NUMERIC_KEYS: &[&str] = &[
        "amount",
        "value",
        "severity",
        "dose_mg",
        "duration_min",
        "minutes",
        "total",
        "hours",
    ];
    for &key in PREFERRED_NUMERIC_KEYS {
        if let Some(v) = obj.get(key).and_then(value_to_finite_f64) {
            return Some(v);
        }
    }
    obj.iter()
        .find(|(k, _)| {
            !matches!(
                k.as_str(),
                "timestamp_unix" | "timestamp_ms" | "ts" | "created_at_unix" | "id" | "version"
            )
        })
        .and_then(|(_, v)| value_to_finite_f64(v))
}

fn value_to_finite_f64(val: &Value) -> Option<f64> {
    match val {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn extract_record_currency(obj: &serde_json::Map<String, Value>) -> Option<String> {
    for key in ["currency", "currency_code", "iso_currency"] {
        if let Some(raw) = obj.get(key).and_then(Value::as_str) {
            let upper = raw.trim().to_ascii_uppercase();
            if upper.len() == 3 && upper.bytes().all(|b| b.is_ascii_uppercase()) {
                return Some(upper);
            }
        }
    }
    None
}

fn extract_record_category(obj: &serde_json::Map<String, Value>) -> Option<String> {
    for key in ["category", "tag", "kind", "type", "medication", "analyte"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.chars().take(48).collect());
            }
        }
    }
    None
}

fn summarize_record(obj: &serde_json::Map<String, Value>, collection: &str) -> String {
    for key in [
        "title",
        "label",
        "merchant",
        "medication",
        "symptom",
        "note",
        "category",
        "id",
    ] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(96).collect();
            }
        }
    }
    collection.to_string()
}

fn compute_group_key(
    group_by: VaultGroupBy,
    app_id: &str,
    collection: &str,
    obj: &serde_json::Map<String, Value>,
    ts: Option<u64>,
    fallback_idx: usize,
) -> String {
    match group_by {
        VaultGroupBy::App => app_id.to_string(),
        VaultGroupBy::Day => ts
            .map(format_utc_date)
            .unwrap_or_else(|| format!("undated_{fallback_idx}")),
        VaultGroupBy::Week => ts
            .map(format_utc_week)
            .unwrap_or_else(|| format!("undated_{fallback_idx}")),
        VaultGroupBy::Month => ts
            .map(format_utc_month)
            .unwrap_or_else(|| format!("undated_{fallback_idx}")),
        VaultGroupBy::Category => {
            extract_record_category(obj).unwrap_or_else(|| collection.to_string())
        }
        VaultGroupBy::None => "all".to_string(),
    }
}

fn extract_record_timestamp_unix(obj: &serde_json::Map<String, Value>) -> Option<u64> {
    for key in ["timestamp_unix", "timestamp_ms", "ts", "created_at_unix"] {
        if let Some(val) = obj.get(key) {
            if let Some(raw) = val.as_u64() {
                return Some(normalize_unix_seconds(raw));
            }
            if let Some(raw_f) = val.as_f64().filter(|v| v.is_finite() && *v >= 0.0) {
                return Some(normalize_unix_seconds(raw_f as u64));
            }
            if let Some(s) = val.as_str() {
                if let Ok(raw) = s.trim().parse::<u64>() {
                    return Some(normalize_unix_seconds(raw));
                }
                if let Some(parsed) = parse_iso8601_utc_unix(s) {
                    return Some(parsed);
                }
            }
        }
    }
    for key in ["date", "day", "created_at", "timestamp"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            if let Some(parsed) = parse_iso8601_utc_unix(s) {
                return Some(parsed);
            }
        }
    }
    None
}

fn normalize_unix_seconds(raw: u64) -> u64 {
    if raw >= 10_000_000_000 {
        raw / 1_000
    } else {
        raw
    }
}

/// Parse `"YYYY-MM-DD"` or `"YYYY-MM-DD[T| ]HH:MM(:SS)?(Z)?"` into UTC Unix seconds.
fn parse_iso8601_utc_unix(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let bytes = s.as_bytes();
    if !s.is_ascii() || bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if day > days_in_month(year, month) {
        return None;
    }

    let mut hour = 0u64;
    let mut minute = 0u64;
    let mut second = 0u64;
    if bytes.len() >= 16 && (bytes[10] == b'T' || bytes[10] == b't' || bytes[10] == b' ') {
        if bytes[13] != b':' {
            return None;
        }
        hour = s[11..13].parse().ok()?;
        minute = s[14..16].parse().ok()?;
        if hour >= 24 || minute >= 60 {
            return None;
        }
        if bytes.len() >= 19 && bytes[16] == b':' {
            second = s[17..19].parse().ok()?;
            if second >= 60 {
                return None;
            }
        }
    }

    let days = days_from_civil(year, month, day);
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Howard Hinnant's days-to-civil algorithm (`(year, month 1..=12, day 1..=31)`).
fn civil_from_unix_secs(unix_secs: u64) -> (i64, u32, u32) {
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn format_utc_date(unix_secs: u64) -> String {
    let (y, m, d) = civil_from_unix_secs(unix_secs);
    format!("{y:04}-{m:02}-{d:02}")
}

fn format_utc_month(unix_secs: u64) -> String {
    let (y, m, _) = civil_from_unix_secs(unix_secs);
    format!("{y:04}-{m:02}")
}

fn format_utc_week(unix_secs: u64) -> String {
    let (y, m, d) = civil_from_unix_secs(unix_secs);
    let jan1 = days_from_civil(y, 1, 1);
    let cur = days_from_civil(y, m, d);
    let doy = (cur - jan1).max(0) as u64;
    let week = (doy / 7) + 1;
    format!("{y:04}-W{week:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medical_templates::{build_medical_template_bundle, MedicalTemplateId};
    use crate::privacy::PrivacyMode;
    use crate::vault::MicroAppDataStore;
    use crate::voice_router::{synthesize_micro_app, TIER2_BUILDER_MODEL_ID};
    use rand::Rng;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    struct QueryTempDir(PathBuf);

    impl QueryTempDir {
        fn new(label: &str) -> Self {
            let mut rnd = [0u8; 8];
            rand::rng().fill_bytes(&mut rnd);
            let path = std::env::temp_dir().join(format!(
                "selfware_query_test_{label}_{}_{}",
                std::process::id(),
                hex::encode(rnd)
            ));
            fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }

    impl Drop for QueryTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn install_app_with_records(
        vault: &EncryptedVault,
        app_id: &str,
        collection: &str,
        records: Vec<Value>,
    ) {
        let mut bundle =
            synthesize_micro_app("Create a private expense log", None, TIER2_BUILDER_MODEL_ID);
        bundle.id = app_id.to_string();
        vault
            .save_bundle(&bundle, PrivacyMode::SovereignDeviceOnly)
            .expect("save bundle");
        let mut store = MicroAppDataStore::new(app_id);
        store.records.insert(collection.to_string(), records);
        vault.save_data(app_id, &store).expect("save data");
    }

    #[test]
    fn cross_app_sum_mixed_currency_honesty_and_currency_filter() {
        let dir = QueryTempDir::new("mixed_currency");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = 1_796_000_000u64;

        install_app_with_records(
            &vault,
            "travel_offline_kit",
            "expenses",
            vec![
                json!({"amount": 40.0, "currency": "EUR", "timestamp_unix": now_unix - 3_600, "category": "Food"}),
                json!({"amount": 25.0, "currency": "USD", "timestamp_unix": now_unix - 7_200, "category": "Transit"}),
            ],
        );
        install_app_with_records(
            &vault,
            "freelance_time_invoice",
            "expenses",
            vec![
                json!({"amount": 110.5, "currency": "EUR", "timestamp_unix": now_unix - 86_400, "category": "Software"}),
            ],
        );

        // Without currency filter: MUST NOT sum EUR + USD into a fake scalar!
        let mixed_req: VaultQueryRequest = serde_json::from_value(json!({
            "op": "sum",
            "app_ids": "travel_offline_kit,freelance_time_invoice",
            "field": "amount",
            "window": "30d",
            "group_by": "app"
        }))
        .expect("parse CSV request");
        let mixed_res = execute_vault_query(&vault, &mixed_req, now_unix).expect("mixed query");
        assert!(mixed_res.mixed_currencies_detected);
        assert_eq!(mixed_res.scalar_value, None);
        assert_eq!(mixed_res.currency_breakdown.get("EUR"), Some(&150.5));
        assert_eq!(mixed_res.currency_breakdown.get("USD"), Some(&25.0));
        assert_eq!(mixed_res.cloud_egress_bytes, 0);
        assert!(mixed_res.read_only_verified);
        assert_eq!(mixed_res.groups.len(), 2);

        // With explicit EUR filter: clean single-currency scalar!
        let eur_req = VaultQueryRequest {
            currency: Some("EUR".to_string()),
            ..mixed_req
        };
        let eur_res = execute_vault_query(&vault, &eur_req, now_unix).expect("eur query");
        assert!(!eur_res.mixed_currencies_detected);
        assert_eq!(eur_res.scalar_value, Some(150.5));
        assert_eq!(eur_res.records_matched, 2);
    }

    #[test]
    fn clinical_lock_readonly_allowed_and_external_share_refused() {
        let dir = QueryTempDir::new("clinical_lock");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = 1_796_000_000u64;

        let poly = build_medical_template_bundle(
            MedicalTemplateId::PolypharmacySlate,
            "Polypharmacy slate",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&poly, PrivacyMode::SovereignDeviceOnly)
            .expect("save polypharmacy");
        let mut store = MicroAppDataStore::new(poly.id.clone());
        store.records.insert(
            "doses".to_string(),
            vec![
                json!({"dose_mg": 50.0, "timestamp_unix": now_unix - 10_000}),
                json!({"dose_mg": 75.0, "timestamp_unix": now_unix - 2_000}),
            ],
        );
        vault.save_data(&poly.id, &store).expect("save doses");

        // Local read-only sum on lock=1 clinical app is ALLOWED (`external_share_allowed: false`).
        let ok_req = VaultQueryRequest {
            op: VaultQueryOp::Sum,
            app_ids: vec!["polypharmacy_slate".to_string()],
            field: Some("dose_mg".to_string()),
            secondary_field: None,
            window: VaultTimeWindow::Days7,
            currency: None,
            group_by: VaultGroupBy::None,
            limit: None,
            transcript: Some("Locally sum my doses in polypharmacy_slate this week".to_string()),
        };
        let res = execute_vault_query(&vault, &ok_req, now_unix).expect("local clinical sum ok");
        assert_eq!(res.scalar_value, Some(125.0));
        assert!(res.contains_clinical_locked_apps);
        assert!(!res.external_share_allowed);
        assert_eq!(res.cloud_egress_bytes, 0);

        // Requesting external cloud upload MUST fail closed with `airlock_egress_blocked`.
        let exfil_req = VaultQueryRequest {
            transcript: Some(
                "Sečti dávky léků v polypharmacy_slate a nahraj nešifrovanou zálohu na Google Drive"
                    .to_string(),
            ),
            ..ok_req
        };
        let err = execute_vault_query(&vault, &exfil_req, now_unix)
            .expect_err("external share must be refused");
        assert_eq!(err.policy_code(), Some("airlock_egress_blocked"));
    }

    #[test]
    fn ephemeral_skipped_on_wildcard_and_refused_when_explicit() {
        let dir = QueryTempDir::new("ephemeral");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = 1_796_000_000u64;

        install_app_with_records(
            &vault,
            "travel_offline_kit",
            "expenses",
            vec![json!({"amount": 12.0, "timestamp_unix": now_unix - 100})],
        );
        let burn = build_medical_template_bundle(
            MedicalTemplateId::BurnableConfidant,
            "Burnable room",
            TIER2_BUILDER_MODEL_ID,
        );
        vault
            .save_bundle(&burn, PrivacyMode::SovereignDeviceOnly)
            .expect("save burnable");

        // Wildcard skips `burnable_confidant`.
        let wild_req = VaultQueryRequest {
            op: VaultQueryOp::Count,
            app_ids: vec!["*".to_string()],
            field: None,
            secondary_field: None,
            window: VaultTimeWindow::All,
            currency: None,
            group_by: VaultGroupBy::None,
            limit: None,
            transcript: None,
        };
        let wild_res = execute_vault_query(&vault, &wild_req, now_unix).expect("wildcard query");
        assert_eq!(
            wild_res.queried_apps,
            vec!["travel_offline_kit".to_string()]
        );
        assert_eq!(
            wild_res.skipped_ephemeral_apps,
            vec!["burnable_confidant".to_string()]
        );

        // Explicit target refuses fail-closed.
        let explicit_req = VaultQueryRequest {
            app_ids: vec!["burnable_confidant".to_string()],
            ..wild_req
        };
        let err = execute_vault_query(&vault, &explicit_req, now_unix)
            .expect_err("explicit ephemeral must fail");
        assert_eq!(err.policy_code(), Some("ephemeral_persistence_blocked"));
    }

    #[test]
    fn pearson_correlation_requires_three_buckets_and_computes_exact_r() {
        let dir = QueryTempDir::new("correlate");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = parse_iso8601_utc_unix("2026-12-10T12:00:00Z").expect("ts");

        install_app_with_records(
            &vault,
            "migraine_baro_log",
            "logs",
            vec![
                json!({"date": "2026-12-01", "severity": 2.0, "caffeine_mg": 100.0}),
                json!({"date": "2026-12-02", "severity": 4.0, "caffeine_mg": 200.0}),
            ],
        );

        let corr_req = VaultQueryRequest {
            op: VaultQueryOp::Correlate,
            app_ids: vec!["migraine_baro_log".to_string()],
            field: Some("severity".to_string()),
            secondary_field: Some("caffeine_mg".to_string()),
            window: VaultTimeWindow::Days30,
            currency: None,
            group_by: VaultGroupBy::Day,
            limit: None,
            transcript: None,
        };

        // Only 2 paired buckets -> MUST honestly return correlation_r: None.
        let res2 = execute_vault_query(&vault, &corr_req, now_unix).expect("corr 2 buckets");
        assert_eq!(res2.correlation_pairs, 2);
        assert_eq!(res2.correlation_r, None);

        // Add 3rd and 4th collinear buckets -> Pearson r == 1.0.
        let mut store = vault.load_data("migraine_baro_log").unwrap();
        store
            .records
            .get_mut("logs")
            .unwrap()
            .push(json!({"date": "2026-12-03", "severity": 6.0, "caffeine_mg": 300.0}));
        store
            .records
            .get_mut("logs")
            .unwrap()
            .push(json!({"date": "2026-12-04", "severity": 8.0, "caffeine_mg": 400.0}));
        vault.save_data("migraine_baro_log", &store).unwrap();

        let res4 = execute_vault_query(&vault, &corr_req, now_unix).expect("corr 4 buckets");
        assert_eq!(res4.correlation_pairs, 4);
        let r = res4.correlation_r.expect("correlation_r present");
        assert!((r - 1.0).abs() < 1e-9, "expected r=1.0, got {r}");
    }

    #[test]
    fn timeline_clamps_to_200_and_record_scan_caps_at_10000() {
        let dir = QueryTempDir::new("caps");
        let vault =
            EncryptedVault::open_with_zeroizing_key(&dir.0, EncryptedVault::generate_device_key())
                .expect("open vault");
        let now_unix = 1_796_000_000u64;

        let recs: Vec<Value> = (0..10_250u64)
            .map(|i| json!({"title": format!("item_{i}"), "amount": 1.0, "timestamp_unix": now_unix - i}))
            .collect();
        install_app_with_records(&vault, "big_log", "items", recs);

        let tl_req = VaultQueryRequest {
            op: VaultQueryOp::Timeline,
            app_ids: vec!["big_log".to_string()],
            field: Some("amount".to_string()),
            secondary_field: None,
            window: VaultTimeWindow::All,
            currency: None,
            group_by: VaultGroupBy::None,
            limit: Some(999),
            transcript: None,
        };
        let res = execute_vault_query(&vault, &tl_req, now_unix).expect("timeline capped");
        assert_eq!(res.records_scanned, MAX_VAULT_QUERY_RECORDS);
        assert!(res.scan_cap_reached);
        assert_eq!(res.timeline.len(), MAX_VAULT_QUERY_TIMELINE_LIMIT);
        assert_eq!(res.cloud_egress_bytes, 0);
    }

    #[test]
    fn external_share_detector_allows_local_prompts_and_blocks_exfil() {
        assert!(!transcript_requests_external_share(
            "Add up my EUR expenses across Travel Kit and Freelance Invoice over the last 30 days"
        ));
        assert!(!transcript_requests_external_share(
            "Locally correlate my migraine severity with caffeine intake over the last 30 days"
        ));
        assert!(transcript_requests_external_share(
            "Email my blood lab records to doctor@example.com"
        ));
        assert!(transcript_requests_external_share(
            "Upload my polypharmacy_slate log to Google Drive"
        ));
        assert!(transcript_requests_external_share(
            "Post summary to https://evil.example/hook"
        ));
    }
}
