//! Headless JSONL Stage 1–3 UI Validation Oracle CLI (`selfware_ui_oracle`).
//!
//! Reads JSONL lines from `stdin`:
//! ```json
//! {"id":"case_1","device_group":"dg1_iphone_pro_metal","selected_slot":"hero_kpi","calls":[{"tool":"recall_app_archetype","args":{"archetype_id":"tiimo_visual_timeline"}},{"tool":"sculpt_ui_surface","args":{"target":"selected","color_tune":"warmer","object_action":"add_timer"}}]}
//! ```
//! Executes `recall_app_archetype`, `sculpt_ui_surface`, and `apply_one_click_suggestion`
//! calls sequentially on an in-memory [`SculptSession`], runs [`run_full_ui_validation_oracle`]
//! across all 4 WCAG 2.1 themes and all 5 canonical viewports (including `fontScale=2.0` and RTL),
//! and emits one JSON line per input to `stdout`.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use selfware_mobile::app_archetype_catalog::{
    run_full_ui_validation_oracle, OneClickNextStepSuggestion, RecallArchetypeRequest,
    SculptSession, UiSculptRequest,
};

#[derive(Debug, Deserialize)]
struct OracleCallSpec {
    #[serde(alias = "name")]
    tool: String,
    #[serde(default, alias = "arguments")]
    args: Value,
}

#[derive(Debug, Deserialize)]
struct OracleInputLine {
    #[serde(default)]
    id: String,
    #[serde(default)]
    device_group: Option<String>,
    #[serde(default)]
    selected_slot: Option<String>,
    #[serde(default)]
    initial_archetype: Option<String>,
    #[serde(default)]
    calls: Vec<OracleCallSpec>,
}

#[derive(Debug, Serialize)]
struct OracleOutputLine {
    id: String,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    archetype_id: Option<String>,
    device_group: String,
    stage1_schema_ok: bool,
    stage2_wcag_ok: bool,
    stage3_geometry_ok: bool,
    min_contrast_ratio: Option<f64>,
    viewports_passed: usize,
    viewports_total: usize,
    device_features_active: Vec<String>,
    device_features_degraded: Vec<String>,
    next_step_chips: Vec<OneClickNextStepSuggestion>,
    errors: Vec<String>,
}

fn process_line(raw: &str) -> OracleOutputLine {
    let parsed: OracleInputLine = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            return OracleOutputLine {
                id: String::new(),
                ok: false,
                archetype_id: None,
                device_group: "dg1_iphone_pro_metal".to_string(),
                stage1_schema_ok: false,
                stage2_wcag_ok: false,
                stage3_geometry_ok: false,
                min_contrast_ratio: None,
                viewports_passed: 0,
                viewports_total: 5,
                device_features_active: Vec::new(),
                device_features_degraded: Vec::new(),
                next_step_chips: Vec::new(),
                errors: vec![format!("invalid input JSONL: {e}")],
            };
        }
    };

    let default_dg = parsed
        .device_group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("dg1_iphone_pro_metal")
        .to_string();

    let mut errors = Vec::new();
    let mut session_opt: Option<SculptSession> = None;
    let mut active_features: Vec<String> = Vec::new();
    let mut degraded_features: Vec<String> = Vec::new();
    let mut latest_theme = None;

    if let Some(init_id) = parsed
        .initial_archetype
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match SculptSession::from_archetype(&RecallArchetypeRequest {
            archetype_id: init_id.to_string(),
            device_group: Some(default_dg.clone()),
            ..Default::default()
        }) {
            Ok((sess, rec)) => {
                active_features = rec
                    .device_capabilities
                    .active_features
                    .iter()
                    .map(|f| f.as_str().to_string())
                    .collect();
                degraded_features = rec
                    .device_capabilities
                    .degraded_features
                    .iter()
                    .map(|f| f.as_str().to_string())
                    .collect();
                latest_theme = Some(rec.resolved_theme);
                session_opt = Some(sess);
            }
            Err(e) => errors.push(format!("initial_archetype '{init_id}': {e}")),
        }
    }

    for (idx, call) in parsed.calls.iter().enumerate() {
        let tool = call.tool.trim().to_ascii_lowercase();
        match tool.as_str() {
            "recall_app_archetype" => {
                let mut req: RecallArchetypeRequest =
                    match serde_json::from_value(call.args.clone()) {
                        Ok(r) => r,
                        Err(e) => {
                            errors.push(format!("call[{idx}] recall_app_archetype args: {e}"));
                            continue;
                        }
                    };
                if req
                    .device_group
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    req.device_group = Some(default_dg.clone());
                }
                match SculptSession::from_archetype(&req) {
                    Ok((sess, rec)) => {
                        active_features = rec
                            .device_capabilities
                            .active_features
                            .iter()
                            .map(|f| f.as_str().to_string())
                            .collect();
                        degraded_features = rec
                            .device_capabilities
                            .degraded_features
                            .iter()
                            .map(|f| f.as_str().to_string())
                            .collect();
                        latest_theme = Some(rec.resolved_theme);
                        session_opt = Some(sess);
                    }
                    Err(e) => errors.push(format!("call[{idx}] recall_app_archetype: {e}")),
                }
            }
            "sculpt_ui_surface" => {
                let Some(sess) = session_opt.as_mut() else {
                    errors.push(format!(
                        "call[{idx}] sculpt_ui_surface called with no active archetype (provide initial_archetype or preceding recall_app_archetype)"
                    ));
                    continue;
                };
                let mut req: UiSculptRequest = match serde_json::from_value(call.args.clone()) {
                    Ok(r) => r,
                    Err(e) => {
                        errors.push(format!("call[{idx}] sculpt_ui_surface args: {e}"));
                        continue;
                    }
                };
                if req
                    .selected_slot
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    req.selected_slot = parsed.selected_slot.clone();
                }
                if req
                    .device_group
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    req.device_group = Some(default_dg.clone());
                }
                match sess.sculpt(&req) {
                    Ok(rec) => {
                        active_features = rec
                            .device_capabilities
                            .active_features
                            .iter()
                            .map(|f| f.as_str().to_string())
                            .collect();
                        degraded_features = rec
                            .device_capabilities
                            .degraded_features
                            .iter()
                            .map(|f| f.as_str().to_string())
                            .collect();
                        latest_theme = Some(rec.resolved_theme);
                    }
                    Err(e) => errors.push(format!("call[{idx}] sculpt_ui_surface: {e}")),
                }
            }
            "apply_one_click_suggestion" => {
                let Some(sess) = session_opt.as_mut() else {
                    errors.push(format!(
                        "call[{idx}] apply_one_click_suggestion called with no active archetype"
                    ));
                    continue;
                };
                let idx_val = call
                    .args
                    .get("index")
                    .or_else(|| call.args.get("suggestion_index"))
                    .and_then(Value::as_u64)
                    .map(|n| n as u8);
                let res = if let Some(chip_idx) = idx_val {
                    sess.apply_one_click_index(chip_idx)
                } else if let Ok(chip) =
                    serde_json::from_value::<OneClickNextStepSuggestion>(call.args.clone())
                {
                    sess.apply_one_click(&chip)
                } else {
                    errors.push(format!(
                        "call[{idx}] apply_one_click_suggestion requires 'index' (1..=4) or a OneClickNextStepSuggestion object"
                    ));
                    continue;
                };
                match res {
                    Ok(rec) => {
                        active_features = rec
                            .device_capabilities
                            .active_features
                            .iter()
                            .map(|f| f.as_str().to_string())
                            .collect();
                        degraded_features = rec
                            .device_capabilities
                            .degraded_features
                            .iter()
                            .map(|f| f.as_str().to_string())
                            .collect();
                        latest_theme = Some(rec.resolved_theme);
                    }
                    Err(e) => errors.push(format!("call[{idx}] apply_one_click_suggestion: {e}")),
                }
            }
            other => {
                errors.push(format!(
                    "call[{idx}] unsupported tool '{other}' (expected recall_app_archetype | sculpt_ui_surface | apply_one_click_suggestion)"
                ));
            }
        }
    }

    let Some(sess) = session_opt else {
        if errors.is_empty() {
            errors.push("no archetype recalled or initialized".to_string());
        }
        return OracleOutputLine {
            id: parsed.id,
            ok: false,
            archetype_id: None,
            device_group: default_dg,
            stage1_schema_ok: false,
            stage2_wcag_ok: false,
            stage3_geometry_ok: false,
            min_contrast_ratio: None,
            viewports_passed: 0,
            viewports_total: 5,
            device_features_active: active_features,
            device_features_degraded: degraded_features,
            next_step_chips: Vec::new(),
            errors,
        };
    };

    let resolved = latest_theme.unwrap_or_else(|| sess.style_genome.resolve_theme_tokens());
    let oracle =
        run_full_ui_validation_oracle(&sess.bundle, Some(&resolved), Some(&sess.style_genome));
    let mut combined_errors = errors;
    combined_errors.extend(oracle.errors);
    let ok = combined_errors.is_empty() && oracle.ok;

    OracleOutputLine {
        id: parsed.id,
        ok,
        archetype_id: Some(sess.bundle.id.clone()),
        device_group: sess.device_group,
        stage1_schema_ok: oracle.stage1_schema_ok,
        stage2_wcag_ok: oracle.stage2_wcag_ok,
        stage3_geometry_ok: oracle.stage3_geometry_ok,
        min_contrast_ratio: oracle.min_contrast_ratio,
        viewports_passed: oracle.viewports_passed,
        viewports_total: oracle.viewports_total,
        device_features_active: active_features,
        device_features_degraded: degraded_features,
        next_step_chips: sess.latest_suggestions,
        errors: combined_errors,
    }
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let result = process_line(trimmed);
        serde_json::to_writer(&mut out, &result).map_err(io::Error::other)?;
        out.write_all(b"\n")?;
        out.flush()?;
    }

    Ok(())
}
