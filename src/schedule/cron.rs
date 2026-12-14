//! Pure-Rust 5-field POSIX cron parser and deterministic UTC evaluator.

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike, Utc};

const MAX_SEARCH_YEARS_DAYS: i64 = 366 * 4 + 2;

/// Parsed 5-field POSIX cron expression evaluated in UTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpr {
    /// Trimmed, whitespace-collapsed expression as supplied by the caller.
    pub raw: String,
    /// Canonical expanded 5-field representation (macros and aliases expanded).
    pub canonical: String,
    minutes: [bool; 60],
    hours: [bool; 24],
    doms: [bool; 32],
    months: [bool; 13],
    dows: [bool; 7],
    dom_restricted: bool,
    dow_restricted: bool,
}

impl CronExpr {
    /// Parse a 5-field cron expression or standard `@` macro (`@hourly`, `@daily`,
    /// `@midnight`, `@weekly`, `@monthly`, `@yearly`, `@annually`).
    ///
    /// Rejects `@reboot`, unknown `@` macros, wrong field counts, invalid
    /// ranges/steps, and impossible calendar dates (e.g. `0 0 31 2 *`).
    pub fn parse(expr: &str) -> Result<Self, String> {
        let trimmed = expr.trim();
        if trimmed.is_empty() {
            return Err("Cron expression must not be empty".to_string());
        }
        if trimmed.chars().any(|c| c.is_control() || c == '\0') {
            return Err("Cron expression contains disallowed control characters".to_string());
        }

        let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        let expanded = if collapsed.starts_with('@') {
            let lower = collapsed.to_ascii_lowercase();
            match lower.as_str() {
                "@yearly" | "@annually" => "0 0 1 1 *".to_string(),
                "@monthly" => "0 0 1 * *".to_string(),
                "@weekly" => "0 0 * * 0".to_string(),
                "@daily" | "@midnight" => "0 0 * * *".to_string(),
                "@hourly" => "0 * * * *".to_string(),
                "@reboot" => {
                    return Err(
                        "`@reboot` cron macro is unsupported (OS boot persistence is blocked)"
                            .to_string(),
                    )
                }
                _ => return Err(format!("Unsupported cron macro `{collapsed}`")),
            }
        } else {
            collapsed.clone()
        };

        let fields: Vec<&str> = expanded.split(' ').collect();
        if fields.len() != 5 {
            return Err(format!(
                "Cron expression must have exactly 5 fields (minute hour dom month dow), got {}",
                fields.len()
            ));
        }

        let (min_bits, min_restricted) = parse_field("minute", fields[0], 0, 59, None, false)?;
        let (hour_bits, hour_restricted) = parse_field("hour", fields[1], 0, 23, None, false)?;
        let (dom_bits, dom_restricted) =
            parse_field("day-of-month", fields[2], 1, 31, None, false)?;
        let (month_bits, month_restricted) =
            parse_field("month", fields[3], 1, 12, Some(month_alias), false)?;
        let (dow_bits, dow_restricted) =
            parse_field("day-of-week", fields[4], 0, 7, Some(dow_alias), true)?;

        let mut minutes = [false; 60];
        minutes.copy_from_slice(&min_bits[..60]);
        let mut hours = [false; 24];
        hours.copy_from_slice(&hour_bits[..24]);
        let mut doms = [false; 32];
        doms.copy_from_slice(&dom_bits[..32]);
        let mut months = [false; 13];
        months.copy_from_slice(&month_bits[..13]);
        let mut dows = [false; 7];
        dows.copy_from_slice(&dow_bits[..7]);

        let canonical = format!(
            "{} {} {} {} {}",
            format_field(&minutes, 0, 59, min_restricted),
            format_field(&hours, 0, 23, hour_restricted),
            format_field(&doms, 1, 31, dom_restricted),
            format_field(&months, 1, 12, month_restricted),
            format_field(&dows, 0, 6, dow_restricted),
        );

        let parsed = Self {
            raw: collapsed,
            canonical,
            minutes,
            hours,
            doms,
            months,
            dows,
            dom_restricted,
            dow_restricted,
        };

        // Leap-year horizon check (2024-01-01 .. 2028-01-02 covers Feb 29).
        let anchor = Utc
            .with_ymd_and_hms(2023, 12, 31, 23, 59, 0)
            .single()
            .expect("valid anchor timestamp");
        if parsed.next_run_after(anchor).is_none() {
            return Err(format!(
                "Cron expression `{expr}` matches no valid calendar dates (impossible day/month combination)"
            ));
        }

        Ok(parsed)
    }

    /// Return `true` if `dt` (in UTC, truncated to minute precision) matches this schedule.
    pub fn matches(&self, dt: DateTime<Utc>) -> bool {
        let m = dt.minute() as usize;
        let h = dt.hour() as usize;
        let month = dt.month() as usize;
        if !self.minutes[m] || !self.hours[h] || !self.months[month] {
            return false;
        }
        self.matches_day(dt)
    }

    fn matches_day(&self, dt: DateTime<Utc>) -> bool {
        let dom = dt.day() as usize;
        let dow = dt.weekday().num_days_from_sunday() as usize;
        if self.dom_restricted && self.dow_restricted {
            self.doms[dom] || self.dows[dow]
        } else {
            self.doms[dom] && self.dows[dow]
        }
    }

    /// Return `true` if the schedule should fire at `now` (UTC minute granularity)
    /// given an optional `last_run_at` timestamp (preventing duplicate execution
    /// within the same minute).
    pub fn is_due(&self, now: DateTime<Utc>, last_run_at: Option<DateTime<Utc>>) -> bool {
        let now_min = truncate_to_minute(now);
        if !self.matches(now_min) {
            return false;
        }
        match last_run_at {
            Some(lr) => truncate_to_minute(lr) < now_min,
            None => true,
        }
    }

    /// Return the next matching UTC timestamp strictly after `after` (minute granularity).
    pub fn next_run_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.next_runs_after(after, 1).into_iter().next()
    }

    /// Return up to `count` upcoming UTC timestamps strictly after `after`.
    pub fn next_runs_after(&self, after: DateTime<Utc>, count: usize) -> Vec<DateTime<Utc>> {
        if count == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count);
        let mut cur = truncate_to_minute(after) + Duration::minutes(1);
        let limit = cur + Duration::days(MAX_SEARCH_YEARS_DAYS);

        while cur <= limit && out.len() < count {
            let month = cur.month() as usize;
            if !self.months[month] {
                cur = start_of_next_month(cur);
                continue;
            }
            if !self.matches_day(cur) {
                cur = start_of_next_day(cur);
                continue;
            }
            let hour = cur.hour() as usize;
            if !self.hours[hour] {
                cur = start_of_next_hour(cur);
                continue;
            }
            let minute = cur.minute() as usize;
            if !self.minutes[minute] {
                cur += Duration::minutes(1);
                continue;
            }
            out.push(cur);
            cur += Duration::minutes(1);
        }

        out
    }
}

/// Convenience wrapper for [`CronExpr::parse`].
pub fn parse_cron(expr: &str) -> Result<CronExpr, String> {
    CronExpr::parse(expr)
}

fn truncate_to_minute(dt: DateTime<Utc>) -> DateTime<Utc> {
    dt.with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .unwrap_or(dt)
}

fn start_of_next_hour(dt: DateTime<Utc>) -> DateTime<Utc> {
    truncate_to_minute(dt)
        .with_minute(0)
        .unwrap_or(dt)
        .checked_add_signed(Duration::hours(1))
        .unwrap_or(dt)
}

fn start_of_next_day(dt: DateTime<Utc>) -> DateTime<Utc> {
    let next_date = dt.date_naive() + Duration::days(1);
    Utc.from_utc_datetime(&next_date.and_hms_opt(0, 0, 0).expect("valid midnight"))
}

fn start_of_next_month(dt: DateTime<Utc>) -> DateTime<Utc> {
    let (year, month) = if dt.month() == 12 {
        (dt.year() + 1, 1)
    } else {
        (dt.year(), dt.month() + 1)
    };
    let next_date = NaiveDate::from_ymd_opt(year, month, 1).expect("valid first of month");
    Utc.from_utc_datetime(&next_date.and_hms_opt(0, 0, 0).expect("valid midnight"))
}

fn month_alias(tok: &str) -> Option<usize> {
    match tok.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn dow_alias(tok: &str) -> Option<usize> {
    match tok.to_ascii_lowercase().as_str() {
        "sun" => Some(0),
        "mon" => Some(1),
        "tue" => Some(2),
        "wed" => Some(3),
        "thu" => Some(4),
        "fri" => Some(5),
        "sat" => Some(6),
        _ => None,
    }
}

fn parse_value(
    field_name: &str,
    raw: &str,
    min: usize,
    max: usize,
    alias_fn: Option<fn(&str) -> Option<usize>>,
) -> Result<usize, String> {
    if raw.is_empty() {
        return Err(format!("Empty value in cron {field_name} field"));
    }
    if let Some(af) = alias_fn {
        if let Some(v) = af(raw) {
            return Ok(v);
        }
    }
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "Invalid token `{raw}` in cron {field_name} field (expected integer in {min}..={max})"
        ));
    }
    let val: usize = raw
        .parse()
        .map_err(|_| format!("Invalid integer `{raw}` in cron {field_name} field"))?;
    if val < min || val > max {
        return Err(format!(
            "Cron {field_name} value {val} out of range {min}..={max}"
        ));
    }
    Ok(val)
}

fn is_all_values_set(bits: &[bool], min: usize, eff_max: usize) -> bool {
    (min..=eff_max).all(|i| bits.get(i).copied().unwrap_or(false))
}

fn parse_field(
    field_name: &str,
    token: &str,
    min: usize,
    max: usize,
    alias_fn: Option<fn(&str) -> Option<usize>>,
    wrap_dow_7: bool,
) -> Result<(Vec<bool>, bool), String> {
    if token.is_empty() {
        return Err(format!("Empty cron {field_name} field"));
    }

    let bit_len = if wrap_dow_7 { 7 } else { max + 1 };
    let mut bits = vec![false; bit_len];

    for part in token.split(',') {
        if part.is_empty() {
            return Err(format!(
                "Empty list element in cron {field_name} field `{token}`"
            ));
        }

        let (base, step) = if let Some((l, r)) = part.split_once('/') {
            if r.contains('/') {
                return Err(format!(
                    "Invalid step syntax `{part}` in cron {field_name} field"
                ));
            }
            if r.is_empty() || !r.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!(
                    "Invalid step value `{r}` in cron {field_name} field"
                ));
            }
            let step_val: usize = r
                .parse()
                .map_err(|_| format!("Invalid step `{r}` in cron {field_name} field"))?;
            if step_val == 0 || step_val > max {
                return Err(format!(
                    "Cron {field_name} step {step_val} out of range 1..={max}"
                ));
            }
            (l, Some(step_val))
        } else {
            (part, None)
        };

        let (start, end) = if base == "*" {
            (min, max)
        } else if let Some((a_raw, b_raw)) = base.split_once('-') {
            if b_raw.contains('-') {
                return Err(format!(
                    "Invalid range syntax `{base}` in cron {field_name} field"
                ));
            }
            let a = parse_value(field_name, a_raw, min, max, alias_fn)?;
            let mut b = parse_value(field_name, b_raw, min, max, alias_fn)?;
            if wrap_dow_7 && a > 0 && b == 0 && b_raw.trim().eq_ignore_ascii_case("sun") {
                b = 7;
            }
            if a > b {
                return Err(format!(
                    "Inverted range `{a}-{b}` in cron {field_name} field"
                ));
            }
            (a, b)
        } else {
            let v = parse_value(field_name, base, min, max, alias_fn)?;
            if step.is_some() {
                (v, max)
            } else {
                (v, v)
            }
        };

        let step_n = step.unwrap_or(1);
        let mut cur = start;
        while cur <= end {
            let idx = if wrap_dow_7 && cur == 7 { 0 } else { cur };
            bits[idx] = true;
            cur += step_n;
        }
    }

    if !bits.iter().any(|&b| b) {
        return Err(format!(
            "Cron {field_name} field `{token}` selects no values"
        ));
    }

    let eff_max = if wrap_dow_7 { 6 } else { max };
    let restricted = !is_all_values_set(&bits, min, eff_max);

    Ok((bits, restricted))
}

fn format_field(bits: &[bool], min: usize, max: usize, restricted: bool) -> String {
    if !restricted {
        return "*".to_string();
    }
    let active: Vec<usize> = (min..=max).filter(|&i| bits[i]).collect();
    if active.len() == (max - min + 1) {
        return "*".to_string();
    }
    let mut parts = Vec::new();
    let mut i = 0;
    while i < active.len() {
        let start = active[i];
        let mut end = start;
        while i + 1 < active.len() && active[i + 1] == end + 1 {
            i += 1;
            end = active[i];
        }
        if end == start {
            parts.push(start.to_string());
        } else if end == start + 1 {
            parts.push(start.to_string());
            parts.push(end.to_string());
        } else {
            parts.push(format!("{start}-{end}"));
        }
        i += 1;
    }
    parts.join(",")
}
