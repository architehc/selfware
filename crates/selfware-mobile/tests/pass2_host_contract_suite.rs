//! Pass-2 Track A Host-Contract, Operation Journal, Single Tool Inventory & Security Hardening Regressions.

use std::ffi::{c_char, c_void, CStr, CString};
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

use selfware_mobile::ffi::{
    ffi_handles_mobile_tool, sw_mobile_assistant_turn_json, sw_mobile_build_or_edit_micro_app,
    sw_mobile_build_or_edit_micro_app_v2, sw_mobile_cancel_operation, sw_mobile_destroy,
    sw_mobile_dispatch_action, sw_mobile_free_string, sw_mobile_get_micro_app_json, sw_mobile_init,
    sw_mobile_inspect_workspace_zip_json, sw_mobile_list_micro_apps_json,
    sw_mobile_notify_lifecycle_urgent, sw_mobile_package_workspace_zip_json,
    sw_mobile_permission_guide_json, sw_mobile_privacy_ledger_json, sw_mobile_rollback_micro_app,
    sw_mobile_route_voice_intent, sw_mobile_smart_coach_turn_json, sw_mobile_smart_coach_undo_json,
    sw_mobile_vfs_retrieve_and_verify_json, sw_mobile_voice_command, sw_mobile_voice_command_v2,
    sw_mobile_voice_command_with_context, sw_mobile_workspace_commit, sw_mobile_workspace_create,
    sw_mobile_workspace_write_file,
};
use selfware_mobile::micro_app::{build_widget_action_payload, WidgetActionBuildRequest};
use selfware_mobile::privacy::PrivacyMode;
use selfware_mobile::tool_inventory::{
    all_20_mobile_tool_declarations, export_executable_tool_inventory_manifest_json,
    fg_v5_tool_allowlist, fg_v6_tool_allowlist, fg_v7_tool_allowlist,
    generate_gbnf_tool_call_rules_for_version, lookup_executable_tool, lookup_mobile_tool_spec,
    lookup_substrate_tool_spec, ToolGrammarVersion, ToolSurfaceTier, EXECUTABLE_TOOL_INVENTORY,
};
use selfware_mobile::vault::{EncryptedVault, VaultError};
use selfware_mobile::voice_router::{functiongemma_mobile_tools_json, MobileToolName};
use serde_json::{json, Value};

static SANDBOX_SEQ: AtomicU64 = AtomicU64::new(1);

struct Pass2Sandbox {
    dir: PathBuf,
}

impl Pass2Sandbox {
    fn new(label: &str) -> Self {
        let seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "selfware_pass2_track_a_{label}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create sandbox dir");
        Self { dir }
    }

    fn c_path(&self) -> CString {
        CString::new(self.dir.to_str().expect("utf8 path")).expect("cstring path")
    }
}

impl Drop for Pass2Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn take_json(ptr: *mut c_char) -> Value {
    assert!(!ptr.is_null(), "expected non-null FFI JSON CString");
    let raw = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .expect("valid UTF-8 FFI JSON")
        .to_string();
    unsafe { sw_mobile_free_string(ptr) };
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("invalid JSON '{raw}': {e}"))
}

#[test]
fn pass2_host_contract_pre_start_reserve_inspect_and_cancel_before_work() {
    let sb = Pass2Sandbox::new("reserve_inspect_cancel");
    let path_c = sb.c_path();
    let key = [0x61u8; 32];
    let handle = unsafe { sw_mobile_init(path_c.as_ptr(), key.as_ptr(), key.len(), 0) };
    assert!(!handle.is_null());

    // 1. Reserve a pre-start native `op_id` lock-free via `sw_mobile_smart_coach_turn_json`.
    let reserve_c =
        CString::new(r#"{"action":"reserve_operation","kind":"voice_command"}"#).unwrap();
    let reserved =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, reserve_c.as_ptr()) });
    assert_eq!(reserved["ok"], true, "{reserved}");
    assert_eq!(reserved["status"], "reserved");
    assert_eq!(reserved["kind"], "voice_command");
    let reserved_op_id = reserved["op_id"].as_u64().expect("op_id");
    let gen0 = reserved["op_generation"].as_u64().expect("op_generation");

    // 2. Inspect active operations lock-free and verify the reserved op is visible.
    let inspect_c = CString::new(r#"{"action":"inspect_operations"}"#).unwrap();
    let inspected =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, inspect_c.as_ptr()) });
    assert_eq!(inspected["ok"], true, "{inspected}");
    assert!(inspected["active_ops"]
        .as_array()
        .expect("active_ops array")
        .iter()
        .any(|item| item["op_id"] == json!(reserved_op_id) && item["cancelling"] == json!(false)));

    // 3. Cancel that exact pre-reserved `op_id` BEFORE `sw_mobile_voice_command_with_context` starts!
    let cancel_rc = unsafe { sw_mobile_cancel_operation(handle, reserved_op_id) };
    assert_eq!(
        cancel_rc, 0,
        "cancelling pre-reserved op_id must return 0 (OK), got {cancel_rc}"
    );

    let inspected_after =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, inspect_c.as_ptr()) });
    let gen1 = inspected_after["op_generation"].as_u64().unwrap();
    assert_eq!(
        gen1,
        gen0 + 1,
        "targeted cancel_specific_operation MUST bump authoritative op_generation"
    );
    assert!(inspected_after["active_ops"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["op_id"] == json!(reserved_op_id) && item["cancelling"] == json!(true)));

    // 4. Starting `sw_mobile_voice_command_with_context` with `reserved_op_id` adopts `op_id`,
    //    observes pre-cancellation before synthesis, and mutates zero vault state!
    let transcript_c = CString::new("Create a daily hydration glass tracker").unwrap();
    let ux_c = CString::new(
        json!({
            "reserved_op_id": reserved_op_id,
            "client_op_id": 707
        })
        .to_string(),
    )
    .unwrap();
    let pre_cancelled_out = take_json(unsafe {
        sw_mobile_voice_command_with_context(
            handle,
            transcript_c.as_ptr(),
            ptr::null(),
            ptr::null(),
            ux_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(pre_cancelled_out["ok"], false, "{pre_cancelled_out}");
    assert_eq!(pre_cancelled_out["cancelled"], true, "{pre_cancelled_out}");
    assert_eq!(pre_cancelled_out["op_id"], json!(reserved_op_id));
    assert_eq!(pre_cancelled_out["client_op_id"], json!(707));
    assert_eq!(pre_cancelled_out["vault_unmodified_verified"], true);
    assert_eq!(
        pre_cancelled_out["rollback_token"],
        json!(format!("rbk_op_{reserved_op_id}"))
    );

    let apps_after_cancel = take_json(unsafe { sw_mobile_list_micro_apps_json(handle) });
    assert_eq!(apps_after_cancel["apps"].as_array().unwrap().len(), 0);

    // 5. Reserve & adopt in `sw_mobile_build_or_edit_micro_app` (JSON-wrapped prompt) AND
    //    `sw_mobile_assistant_turn_json`, verifying unconditional `op_id` + `op_generation`.
    let res_build_c =
        CString::new(r#"{"action":"reserve_operation","kind":"build_or_edit_micro_app"}"#).unwrap();
    let res_build =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, res_build_c.as_ptr()) });
    let build_op_id = res_build["op_id"].as_u64().unwrap();
    let wrapped_prompt_c = CString::new(
        json!({
            "prompt": "Build a tea steep timer",
            "reserved_op_id": build_op_id,
            "client_op_id": 808
        })
        .to_string(),
    )
    .unwrap();
    let built = take_json(unsafe {
        sw_mobile_build_or_edit_micro_app(
            handle,
            wrapped_prompt_c.as_ptr(),
            ptr::null(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(built["ok"], true, "{built}");
    assert_eq!(built["op_id"], json!(build_op_id));
    assert_eq!(built["client_op_id"], json!(808));
    assert!(built["op_generation"].as_u64().is_some());
    assert_eq!(
        built["rollback_token"],
        json!(format!("rbk_op_{build_op_id}"))
    );

    let res_asst_c =
        CString::new(r#"{"action":"reserve_operation","kind":"assistant_turn"}"#).unwrap();
    let res_asst =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, res_asst_c.as_ptr()) });
    let asst_op_id = res_asst["op_id"].as_u64().unwrap();
    let asst_req_c = CString::new(
        json!({
            "user_message": "Summarize my installed micro-apps",
            "reserved_op_id": asst_op_id,
            "client_op_id": 909
        })
        .to_string(),
    )
    .unwrap();
    let asst_out = take_json(unsafe { sw_mobile_assistant_turn_json(handle, asst_req_c.as_ptr()) });
    assert_eq!(asst_out["op_id"], json!(asst_op_id), "{asst_out}");
    assert_eq!(asst_out["client_op_id"], json!(909));
    assert!(asst_out["op_generation"].as_u64().is_some());
    assert!(asst_out["coach_state"].is_object());

    unsafe { sw_mobile_destroy(handle) };
}

#[test]
fn pass2_host_contract_fenced_widget_action_rejected_after_cancel_and_rollback() {
    let sb = Pass2Sandbox::new("fenced_action_cancel_rollback");
    let path_c = sb.c_path();
    let key = [0x62u8; 32];
    let handle = unsafe { sw_mobile_init(path_c.as_ptr(), key.as_ptr(), key.len(), 0) };
    assert!(!handle.is_null());

    // 1. Create a Micro-App at `(version = 1, data_revision = R, op_generation = G)`.
    let create_c = CString::new("Build a simple water glass counter").unwrap();
    let created = take_json(unsafe {
        sw_mobile_build_or_edit_micro_app(
            handle,
            create_c.as_ptr(),
            ptr::null(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(created["ok"], true, "{created}");
    let app_id = created["bundle"]["id"].as_str().unwrap().to_string();
    let app_id_c = CString::new(app_id.as_str()).unwrap();
    assert_eq!(created["bundle"]["version"], json!(1));
    let fetched_initial =
        take_json(unsafe { sw_mobile_get_micro_app_json(handle, app_id_c.as_ptr()) });
    let data_rev_r = fetched_initial["data"]["revision"]
        .as_u64()
        .expect("data.revision");
    let op_gen_g = created["op_generation"].as_u64().expect("op_generation");
    let first_action_id = created["bundle"]["swl_workflow"]["actions"][0]["id"]
        .as_str()
        .unwrap_or("increment")
        .to_string();

    // 2. Construct a fenced widget action carrying `op_generation = G, client_op_id = 101`.
    let build_req: WidgetActionBuildRequest = serde_json::from_value(json!({
        "app_id": app_id,
        "expected_version": 1,
        "expected_data_revision": data_rev_r,
        "op_generation": op_gen_g,
        "client_op_id": 101,
        "action_id": first_action_id,
        "inputs": {}
    }))
    .unwrap();
    let built_action = build_widget_action_payload(&build_req).expect("build fenced widget action");
    assert_eq!(built_action.client_op_id, Some(101));

    // 3. Reserve & cancel an operation via `sw_mobile_cancel_operation(handle, op_id)` so
    //    `bundle.version == 1` and `data_revision == R` remain UNCHANGED, while `op_generation`
    //    advances to `G + 1`!
    let reserve_c =
        CString::new(r#"{"action":"reserve_operation","kind":"voice_command"}"#).unwrap();
    let reserved =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, reserve_c.as_ptr()) });
    let cancelled_op_id = reserved["op_id"].as_u64().unwrap();
    assert_eq!(
        unsafe { sw_mobile_cancel_operation(handle, cancelled_op_id) },
        0
    );

    let inspect_c = CString::new(r#"{"action":"inspect_operations"}"#).unwrap();
    let inspected =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, inspect_c.as_ptr()) });
    assert_eq!(inspected["op_generation"], json!(op_gen_g + 1));

    // 4. Dispatch that pre-cancel fenced action -> MUST be REJECTED with
    //    `"error_code": "action_completion_mismatch"` and ZERO vault mutation!
    let payload_c = CString::new(built_action.action_payload_json).unwrap();
    let disp_after_cancel = take_json(unsafe {
        sw_mobile_dispatch_action(handle, app_id_c.as_ptr(), payload_c.as_ptr())
    });
    assert_eq!(disp_after_cancel["ok"], false, "{disp_after_cancel}");
    assert_eq!(
        disp_after_cancel["error_code"],
        json!("action_completion_mismatch"),
        "{disp_after_cancel}"
    );
    assert_eq!(disp_after_cancel["client_op_id"], json!(101));
    assert!(disp_after_cancel["op_id"].as_u64().is_some());
    assert_eq!(disp_after_cancel["op_generation"], json!(op_gen_g + 1));

    let after_cancel_app =
        take_json(unsafe { sw_mobile_get_micro_app_json(handle, app_id_c.as_ptr()) });
    assert_eq!(after_cancel_app["bundle"]["version"], json!(1));
    assert_eq!(
        after_cancel_app["data"]["revision"],
        json!(data_rev_r),
        "rejected pre-cancel fenced action must produce zero vault mutation"
    );

    // 5. Upgrade app to v2, then rollback to v1 via `sw_mobile_rollback_micro_app`, and prove a
    //    pre-rollback fenced action for `(version = 1, data_revision = R, op_generation = before_rollback)`
    //    is ALSO rejected with `action_completion_mismatch` because rollback bumped `op_generation`!
    let edit_c = CString::new("Add a daily goal subtitle").unwrap();
    let edited = take_json(unsafe {
        sw_mobile_build_or_edit_micro_app(
            handle,
            edit_c.as_ptr(),
            app_id_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(edited["ok"], true, "{edited}");
    assert_eq!(edited["bundle"]["version"], json!(2));
    let gen_before_rollback = edited["op_generation"].as_u64().unwrap();

    let pre_rbk_req: WidgetActionBuildRequest = serde_json::from_value(json!({
        "app_id": app_id,
        "expected_version": 1,
        "expected_data_revision": data_rev_r,
        "op_generation": gen_before_rollback,
        "client_op_id": 202,
        "action_id": first_action_id,
        "inputs": {}
    }))
    .unwrap();
    let pre_rollback_v1_action = build_widget_action_payload(&pre_rbk_req).unwrap();

    let rolled_back =
        take_json(unsafe { sw_mobile_rollback_micro_app(handle, app_id_c.as_ptr(), 0) });
    assert_eq!(rolled_back["ok"], true, "{rolled_back}");
    assert_eq!(rolled_back["bundle"]["version"], json!(1));
    let gen_after_rollback = rolled_back["op_generation"].as_u64().unwrap();
    assert!(
        gen_after_rollback > gen_before_rollback,
        "rollback_micro_app MUST bump authoritative op_generation"
    );

    let pre_rbk_c = CString::new(pre_rollback_v1_action.action_payload_json).unwrap();
    let disp_after_rbk = take_json(unsafe {
        sw_mobile_dispatch_action(handle, app_id_c.as_ptr(), pre_rbk_c.as_ptr())
    });
    assert_eq!(disp_after_rbk["ok"], false, "{disp_after_rbk}");
    assert_eq!(
        disp_after_rbk["error_code"],
        json!("action_completion_mismatch")
    );
    assert_eq!(disp_after_rbk["client_op_id"], json!(202));

    let after_rbk_app =
        take_json(unsafe { sw_mobile_get_micro_app_json(handle, app_id_c.as_ptr()) });
    assert_eq!(after_rbk_app["data"]["revision"], json!(data_rev_r));

    unsafe { sw_mobile_destroy(handle) };
}

#[test]
fn pass2_host_contract_proposal_approval_execution_receipt_and_truthful_setup_tools() {
    let sb = Pass2Sandbox::new("proposal_approval_truthful_setup");
    let path_c = sb.c_path();
    let key = [0x63u8; 32];
    let handle = unsafe { sw_mobile_init(path_c.as_ptr(), key.as_ptr(), key.len(), 1) };
    assert!(!handle.is_null());

    // 1. Voice utterance attempting to self-confirm consent MUST NOT grant consent without host approval!
    let consent_cmd_c =
        CString::new("Request foreground consent for camera_optical and confirm yes").unwrap();
    let staged = take_json(unsafe {
        sw_mobile_voice_command(
            handle,
            consent_cmd_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(staged["ok"], true, "{staged}");
    assert_eq!(staged["status"], json!("authorization_pending"));
    assert_eq!(staged["granted"], json!(false));
    let prop_id = staged["proposal"]["proposal_id"]
        .as_str()
        .expect("proposal_id")
        .to_string();

    let ledger_before = take_json(unsafe { sw_mobile_privacy_ledger_json(handle) });
    assert_eq!(
        ledger_before["ledger"]["consent_grants"]
            .as_array()
            .map_or(0, Vec::len),
        0,
        "model/voice user_confirmed=true must produce zero unauthorized consent mutation: {ledger_before}"
    );

    // 2. Explicit host approval via `sw_mobile_smart_coach_turn_json` executes the proposal and grants consent.
    let approve_c = CString::new(
        json!({
            "action": "approve_proposal",
            "proposal_id": prop_id
        })
        .to_string(),
    )
    .unwrap();
    let approved =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, approve_c.as_ptr()) });
    assert_eq!(approved["ok"], true, "{approved}");
    assert_eq!(approved["status"], json!("executed"));
    assert_eq!(approved["granted"], json!(true));

    // 3. Truthful `PairLanNode`: SSRF metadata IP and plain HTTP or public hosts fail closed (`ok: false`),
    //    while valid RFC-1918 HTTPS stages `authorization_pending` with `requires_hardware_attested_handshake: true`
    //    and NEVER returns a fake `"paired_endpoint"`.
    let ssrf_pair_c = CString::new("Pair LAN node https://169.254.169.254:8443").unwrap();
    let ssrf_out = take_json(unsafe {
        sw_mobile_voice_command(
            handle,
            ssrf_pair_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(ssrf_out["ok"], false, "{ssrf_out}");

    let valid_pair_c = CString::new("Pair LAN node https://192.168.1.42:8443").unwrap();
    let pair_staged = take_json(unsafe {
        sw_mobile_voice_command(
            handle,
            valid_pair_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(pair_staged["ok"], true, "{pair_staged}");
    assert_eq!(pair_staged["status"], json!("authorization_pending"));
    assert_eq!(
        pair_staged["endpoint_candidate"],
        json!("https://192.168.1.42:8443")
    );
    assert_eq!(
        pair_staged["requires_hardware_attested_handshake"],
        json!(true)
    );
    assert!(
        pair_staged.get("paired_endpoint").is_none(),
        "voice PairLanNode must NEVER pretend pairing completed: {pair_staged}"
    );

    // 4. Truthful `DiagnoseEndpoint`: never fakes network reachability (`measured_live: false`, `status: "plan_ready"`).
    let diag_ep_c = CString::new("Diagnose endpoint https://192.168.1.42:8443").unwrap();
    let diag_ep = take_json(unsafe {
        sw_mobile_voice_command(
            handle,
            diag_ep_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(diag_ep["ok"], true, "{diag_ep}");
    assert_eq!(diag_ep["status"], json!("plan_ready"));
    assert_eq!(diag_ep["network_probed"], json!(false));

    unsafe { sw_mobile_destroy(handle) };
}

extern "C" fn abort_after_first_chunk_v2(_token: *const c_char, user_data: *mut c_void) -> i32 {
    let counter = unsafe { &*(user_data as *const AtomicU64) };
    let seen = counter.fetch_add(1, Ordering::SeqCst);
    if seen >= 1 {
        0
    } else {
        1
    }
}

#[test]
fn pass2_host_contract_durable_pre_mutation_journal_cancel_and_smart_coach_undo() {
    let sb = Pass2Sandbox::new("durable_journal_undo");
    let path_c = sb.c_path();
    let key = [0x64u8; 32];
    let handle = unsafe { sw_mobile_init(path_c.as_ptr(), key.as_ptr(), key.len(), 0) };
    assert!(!handle.is_null());

    // 1. Mid-stream v2 cancellation restores durable pre-mutation journal and reports
    //    `cancelled: true`, `vault_unmodified_verified: true`, and `rollback_token`.
    let chunk_counter = AtomicU64::new(0);
    let cancel_prompt_c = CString::new("Build a focus session timer").unwrap();
    let cancelled_build = take_json(unsafe {
        sw_mobile_build_or_edit_micro_app_v2(
            handle,
            cancel_prompt_c.as_ptr(),
            ptr::null(),
            ptr::null(),
            Some(abort_after_first_chunk_v2),
            (&chunk_counter as *const AtomicU64) as *mut c_void,
        )
    });
    assert_eq!(cancelled_build["ok"], false, "{cancelled_build}");
    assert_eq!(cancelled_build["cancelled"], true);
    assert_eq!(cancelled_build["vault_unmodified_verified"], true);
    assert!(cancelled_build["rollback_token"]
        .as_str()
        .is_some_and(|t| t.starts_with("rbk_op_")));
    assert_eq!(
        take_json(unsafe { sw_mobile_list_micro_apps_json(handle) })["apps"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // 2. Commit v1, then edit to v2 (capturing `rbk_op_<edit_op_id>`), and atomically undo v2 -> v1
    //    via `sw_mobile_smart_coach_undo_json(handle, rollback_token)`, verifying `op_generation` bumps!
    let create_out = take_json(unsafe {
        sw_mobile_voice_command_v2(
            handle,
            cancel_prompt_c.as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(create_out["ok"], true, "{create_out}");
    let app_id = create_out["bundle"]["id"].as_str().unwrap().to_string();
    let app_id_c = CString::new(app_id.as_str()).unwrap();
    let create_rbk = create_out["rollback_token"].as_str().unwrap().to_string();
    assert!(create_rbk.starts_with("rbk_op_"));

    let edit_cmd_c = CString::new("Edit the app to add a 25 minute Pomodoro preset").unwrap();
    let edited_out = take_json(unsafe {
        sw_mobile_voice_command(
            handle,
            edit_cmd_c.as_ptr(),
            app_id_c.as_ptr(),
            None,
            ptr::null_mut(),
        )
    });
    assert_eq!(edited_out["ok"], true, "{edited_out}");
    assert_eq!(edited_out["bundle"]["version"], json!(2));
    let edit_rbk = edited_out["rollback_token"].as_str().unwrap().to_string();
    let gen_before_undo = edited_out["op_generation"].as_u64().unwrap();

    let edit_rbk_c = CString::new(edit_rbk.as_str()).unwrap();
    let undo_edit =
        take_json(unsafe { sw_mobile_smart_coach_undo_json(handle, edit_rbk_c.as_ptr()) });
    assert_eq!(undo_edit["ok"], true, "{undo_edit}");
    assert_eq!(undo_edit["undone"], true);
    assert!(undo_edit["op_generation"].as_u64().unwrap() > gen_before_undo);

    let restored_v1 = take_json(unsafe { sw_mobile_get_micro_app_json(handle, app_id_c.as_ptr()) });
    assert_eq!(restored_v1["bundle"]["version"], json!(1));

    // Undoing `create_rbk` removes the newly created app completely (`existed_before == false`)!
    let create_rbk_c = CString::new(create_rbk.as_str()).unwrap();
    let undo_create =
        take_json(unsafe { sw_mobile_smart_coach_undo_json(handle, create_rbk_c.as_ptr()) });
    assert_eq!(undo_create["ok"], true, "{undo_create}");
    assert_eq!(
        take_json(unsafe { sw_mobile_list_micro_apps_json(handle) })["apps"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    unsafe { sw_mobile_destroy(handle) };
}

#[test]
fn pass2_host_contract_safe_coaching_persisted_coach_state_and_single_tool_inventory_parity() {
    let sb = Pass2Sandbox::new("coaching_and_inventory");
    let path_c = sb.c_path();
    let key = [0x65u8; 32];
    let handle = unsafe { sw_mobile_init(path_c.as_ptr(), key.as_ptr(), key.len(), 0) };
    assert!(!handle.is_null());

    // 1. Unknown, conversational, single-word non-app, gibberish, and explicit coaching inputs
    //    MUST route deterministically to safe clarification/coaching with ZERO app creation!
    for utterance in [
        "hello",
        "hmm",
        "xyzzy123",
        "what?",
        "tell me a joke",
        "help",
        "are you ready",
        "what happened",
        "cancel",
        "recover",
    ] {
        let u_c = CString::new(utterance).unwrap();
        let routed = take_json(unsafe { sw_mobile_route_voice_intent(handle, u_c.as_ptr()) });
        assert_eq!(
            routed["status"],
            json!("clarification_needed"),
            "route_voice_intent for '{utterance}' must return clarification_needed: {routed}"
        );
        assert_eq!(routed["confidence"], json!(0.25));
        assert_eq!(routed["confidence_basis"], json!("heuristic_uncalibrated"));

        let exec = take_json(unsafe {
            sw_mobile_voice_command(handle, u_c.as_ptr(), ptr::null(), None, ptr::null_mut())
        });
        assert_eq!(exec["ok"], true, "{utterance} -> {exec}");
        assert_eq!(exec["status"], json!("clarification_needed"), "{exec}");
        assert_eq!(exec["confidence"], json!(0.25));
        assert_eq!(exec["confidence_basis"], json!("heuristic_uncalibrated"));
        let next_actions = exec["next_actions"].as_array().expect("next_actions");
        assert!(
            !next_actions.is_empty() && next_actions.len() <= 4,
            "next_actions must contain 1..=4 dismissible items: {next_actions:?}"
        );
    }
    assert_eq!(
        take_json(unsafe { sw_mobile_list_micro_apps_json(handle) })["apps"]
            .as_array()
            .unwrap()
            .len(),
        0,
        "unknown/coaching utterances must create ZERO micro-apps"
    );

    // 2. Dismiss a `next_action`, destroy handle, re-initialize on the same vault, and verify
    //    `LegibleCoachState` persisted durably in `EncryptedVault`!
    let get_coach_c = CString::new(r#"{"action":"get_coach_state"}"#).unwrap();
    let coach0 =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, get_coach_c.as_ptr()) });
    let first_action_id = coach0["coach_state"]["next_actions"][0]["id"]
        .as_str()
        .expect("first next_action id")
        .to_string();

    let dismiss_c = CString::new(
        json!({
            "action": "dismiss_next_action",
            "action_id": first_action_id
        })
        .to_string(),
    )
    .unwrap();
    let dismissed =
        take_json(unsafe { sw_mobile_smart_coach_turn_json(handle, dismiss_c.as_ptr()) });
    assert_eq!(dismissed["ok"], true, "{dismissed}");
    assert_eq!(dismissed["dismissed"], true);
    unsafe { sw_mobile_destroy(handle) };

    let handle_reopened = unsafe { sw_mobile_init(path_c.as_ptr(), key.as_ptr(), key.len(), 0) };
    assert!(!handle_reopened.is_null());
    let coach_reloaded = take_json(unsafe {
        sw_mobile_smart_coach_turn_json(handle_reopened, get_coach_c.as_ptr())
    });
    assert!(coach_reloaded["coach_state"]["dismissed_action_ids"]
        .as_array()
        .unwrap()
        .contains(&json!(first_action_id)));
    assert!(!coach_reloaded["coach_state"]["next_actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["id"] == json!(first_action_id)));
    unsafe { sw_mobile_destroy(handle_reopened) };

    // 3. Single Executable Tool Inventory 1:1 parity across inventory, declarations, grammar, and FFI dispatch!
    assert_eq!(EXECUTABLE_TOOL_INVENTORY.len(), 60);
    for &m_tool in MobileToolName::ALL {
        let spec = lookup_mobile_tool_spec(m_tool);
        assert_eq!(spec.wire_name, m_tool.as_str());
        assert!(matches!(
            spec.tier,
            ToolSurfaceTier::Core8Mobile | ToolSurfaceTier::CrossDeviceShared12
        ));
        assert!(ffi_handles_mobile_tool(m_tool));
        assert!(lookup_executable_tool(m_tool.as_str()).is_some());
    }
    let substrate_count = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter_map(|entry| entry.substrate_tool)
        .inspect(|&s_tool| {
            let spec = lookup_substrate_tool_spec(s_tool);
            assert_eq!(spec.wire_name, s_tool.as_str());
            assert!(lookup_executable_tool(s_tool.as_str()).is_some());
        })
        .count();
    assert_eq!(substrate_count, 19);
    let extended_v5_v6_v7_count = EXECUTABLE_TOOL_INVENTORY
        .iter()
        .filter(|entry| entry.mobile_tool.is_none() && entry.substrate_tool.is_none())
        .count();
    assert_eq!(extended_v5_v6_v7_count, 21);
    assert_eq!(
        MobileToolName::ALL.len() + substrate_count + extended_v5_v6_v7_count,
        EXECUTABLE_TOOL_INVENTORY.len()
    );
    assert_eq!(
        json!(all_20_mobile_tool_declarations()),
        functiongemma_mobile_tools_json()
    );
    let v7_gbnf = generate_gbnf_tool_call_rules_for_version(ToolGrammarVersion::V7);
    for wire in fg_v7_tool_allowlist() {
        assert!(
            v7_gbnf.contains(wire),
            "v7 GBNF grammar missing inventory tool '{wire}'"
        );
    }
    assert!(fg_v6_tool_allowlist().len() >= fg_v5_tool_allowlist().len());
    let manifest = export_executable_tool_inventory_manifest_json();
    assert_eq!(manifest["total_tools"], json!(60));
}

#[test]
fn pass2_host_contract_init_diagnostics_stale_epoch_vfs_zip_and_lifecycle_bounds() {
    // 1. Typed `sw_mobile_init` diagnostics (`FFI-4`) retrievable pre-handle (`handle == NULL`)
    //    via `sw_mobile_permission_guide_json(NULL, "__last_init_error__")`.
    let diag_query_c = CString::new("__last_init_error__").unwrap();
    let empty_path_c = CString::new("").unwrap();
    let valid_key = [0x66u8; 32];
    assert!(unsafe { sw_mobile_init(empty_path_c.as_ptr(), valid_key.as_ptr(), 32, 0) }.is_null());
    let diag_path = take_json(unsafe {
        sw_mobile_permission_guide_json(ptr::null_mut(), diag_query_c.as_ptr())
    });
    assert_eq!(diag_path["ok"], true);
    assert_eq!(diag_path["error_code"], json!("invalid_path"));

    let sb = Pass2Sandbox::new("init_diag_and_vfs_zip");
    let path_c = sb.c_path();
    let weak_zero_key = [0u8; 32];
    assert!(unsafe { sw_mobile_init(path_c.as_ptr(), weak_zero_key.as_ptr(), 32, 0) }.is_null());
    let diag_weak = take_json(unsafe {
        sw_mobile_permission_guide_json(ptr::null_mut(), diag_query_c.as_ptr())
    });
    assert_eq!(diag_weak["error_code"], json!("weak_or_example_key"));

    // Valid init clears `__last_init_error__`.
    let handle = unsafe { sw_mobile_init(path_c.as_ptr(), valid_key.as_ptr(), 32, 0) };
    assert!(!handle.is_null());
    let diag_cleared = take_json(unsafe {
        sw_mobile_permission_guide_json(ptr::null_mut(), diag_query_c.as_ptr())
    });
    assert_eq!(diag_cleared["has_error"], json!(false));

    // `FFI-10`: `sw_mobile_notify_lifecycle_urgent` rejects out-of-range codes (> 3).
    assert!(!unsafe { sw_mobile_notify_lifecycle_urgent(handle, 4, 0) });
    assert!(!unsafe { sw_mobile_notify_lifecycle_urgent(handle, 0, 9) });
    assert!(unsafe { sw_mobile_notify_lifecycle_urgent(handle, 0, 1) });

    // `#21` VFS real `symlink_metadata` confinement check even when caller lies (`"is_symlink": false`),
    // and `#22` `sw_mobile_inspect_workspace_zip_json` `O_NOFOLLOW` + unpinned `pq_verified_manifest == false`.
    let ws_id_c = CString::new("p2_ws").unwrap();
    let ws_sum_c = CString::new("Pass-2 workspace").unwrap();
    assert_eq!(
        take_json(unsafe {
            sw_mobile_workspace_create(handle, ws_id_c.as_ptr(), ws_sum_c.as_ptr())
        })["ok"],
        true
    );
    let rel_c = CString::new("notes/readme.md").unwrap();
    let body_c = CString::new("# Hello Pass-2\n").unwrap();
    assert_eq!(
        take_json(unsafe {
            sw_mobile_workspace_write_file(
                handle,
                ws_id_c.as_ptr(),
                rel_c.as_ptr(),
                body_c.as_ptr(),
            )
        })["ok"],
        true
    );
    let msg_c = CString::new("initial commit").unwrap();
    assert_eq!(
        take_json(unsafe { sw_mobile_workspace_commit(handle, ws_id_c.as_ptr(), msg_c.as_ptr()) })
            ["ok"],
        true
    );

    let pkg_req_c = CString::new(
        json!({
            "workspace_id": "p2_ws",
            "sign_ml_dsa_65": true,
            "export_filename": "p2_ws.zip"
        })
        .to_string(),
    )
    .unwrap();
    let packaged =
        take_json(unsafe { sw_mobile_package_workspace_zip_json(handle, pkg_req_c.as_ptr()) });
    assert_eq!(packaged["ok"], true, "{packaged}");
    let zip_path = PathBuf::from(packaged["export_path"].as_str().unwrap());
    let zip_path_c = CString::new(zip_path.to_str().unwrap()).unwrap();
    let inspected_zip =
        take_json(unsafe { sw_mobile_inspect_workspace_zip_json(zip_path_c.as_ptr()) });
    assert_eq!(inspected_zip["ok"], true, "{inspected_zip}");
    assert_eq!(
        inspected_zip["inspection"]["pq_verified_manifest"],
        json!(false),
        "unpinned inspect_workspace_zip MUST NOT report pq_verified_manifest=true"
    );
    assert_eq!(
        inspected_zip["inspection"]["trust_state"],
        json!("self_signed_unpinned")
    );

    #[cfg(unix)]
    {
        let sym_zip = sb.dir.join("evil_link.zip");
        std::os::unix::fs::symlink(&zip_path, &sym_zip).expect("symlink zip");
        let sym_zip_c = CString::new(sym_zip.to_str().unwrap()).unwrap();
        let sym_zip_out =
            take_json(unsafe { sw_mobile_inspect_workspace_zip_json(sym_zip_c.as_ptr()) });
        assert_eq!(
            sym_zip_out["ok"], false,
            "O_NOFOLLOW must reject symlinked zip path: {sym_zip_out}"
        );
        let _ = fs::remove_file(&sym_zip);

        let docs_dir = sb.dir.join("docs");
        fs::create_dir_all(&docs_dir).unwrap();
        let sym_doc = docs_dir.join("sneaky.md");
        std::os::unix::fs::symlink(&zip_path, &sym_doc).expect("symlink vfs doc");
        let vfs_req_c = CString::new(
            json!({
                "op": "classify_viewer",
                "virtual_path": "/vault/docs/sneaky.md",
                "is_symlink": false
            })
            .to_string(),
        )
        .unwrap();
        let vfs_out = take_json(unsafe {
            sw_mobile_vfs_retrieve_and_verify_json(handle, vfs_req_c.as_ptr())
        });
        assert_eq!(vfs_out["ok"], true, "{vfs_out}");
        assert_eq!(vfs_out["physical_symlink_detected"], json!(true));
        assert_eq!(
            vfs_out["decision"]["viewer_action"]["action"],
            json!("hard_blocked"),
            "{vfs_out}"
        );
        assert_eq!(vfs_out["decision"]["tools_disabled"], json!(true));
        let _ = fs::remove_dir_all(&docs_dir);
    }

    // Persist privacy ledger so we can test wrong-key (`key_auth_failed`) and tampered-ledger (`corrupt_ledger`).
    let _ = take_json(unsafe {
        sw_mobile_voice_command(
            handle,
            CString::new("Check privacy ledger").unwrap().as_ptr(),
            ptr::null(),
            None,
            ptr::null_mut(),
        )
    });
    unsafe { sw_mobile_destroy(handle) };

    // Wrong 32-byte key on an initialized vault -> `key_auth_failed`!
    let wrong_key = [0x99u8; 32];
    assert!(unsafe { sw_mobile_init(path_c.as_ptr(), wrong_key.as_ptr(), 32, 0) }.is_null());
    let diag_wrong_key = take_json(unsafe {
        sw_mobile_permission_guide_json(ptr::null_mut(), diag_query_c.as_ptr())
    });
    assert_eq!(
        diag_wrong_key["error_code"],
        json!("key_auth_failed"),
        "{diag_wrong_key}"
    );

    // Authentic key with corrupted `privacy_ledger.enc` -> `corrupt_ledger`!
    fs::write(
        sb.dir.join("privacy_ledger.enc"),
        b"SWMV\x01corrupt_ledger_bytes_0123456789abcdef",
    )
    .unwrap();
    assert!(unsafe { sw_mobile_init(path_c.as_ptr(), valid_key.as_ptr(), 32, 0) }.is_null());
    let diag_corrupt_ledger = take_json(unsafe {
        sw_mobile_permission_guide_json(ptr::null_mut(), diag_query_c.as_ptr())
    });
    assert_eq!(
        diag_corrupt_ledger["error_code"],
        json!("corrupt_ledger"),
        "{diag_corrupt_ledger}"
    );

    // Corrupted `vault_manifest.enc` framing -> `corrupt_vault`!
    fs::write(sb.dir.join("vault_manifest.enc"), b"BAD_MAGIC_HEADER").unwrap();
    assert!(unsafe { sw_mobile_init(path_c.as_ptr(), valid_key.as_ptr(), 32, 0) }.is_null());
    let diag_corrupt_vault = take_json(unsafe {
        sw_mobile_permission_guide_json(ptr::null_mut(), diag_query_c.as_ptr())
    });
    assert_eq!(
        diag_corrupt_vault["error_code"],
        json!("corrupt_vault"),
        "{diag_corrupt_vault}"
    );

    // 2. Two-handle `EncryptedVault` key rotation refuses stale pre-rotation handle writes (`VaultError::StaleKeyEpoch`).
    let sb_rot = Pass2Sandbox::new("stale_epoch_e2e");
    let k1 = EncryptedVault::generate_device_key();
    let k2 = EncryptedVault::generate_device_key();
    let mut v1 = EncryptedVault::open_with_zeroizing_key(&sb_rot.dir, k1.clone()).unwrap();
    let v_stale = EncryptedVault::open_with_zeroizing_key(&sb_rot.dir, k1).unwrap();
    let app = selfware_mobile::synthesize_micro_app(
        "Build a workout timer",
        None,
        "deterministic-local-builder",
    );
    v1.save_bundle(&app, PrivacyMode::SovereignDeviceOnly)
        .unwrap();
    let rot = v1.rotate_vault_key(k2).unwrap();
    assert!(rot.rotated);
    let mut stale_app = app.clone();
    stale_app.version = 2;
    assert!(matches!(
        v_stale.save_bundle(&stale_app, PrivacyMode::SovereignDeviceOnly),
        Err(VaultError::StaleKeyEpoch {
            opened_epoch: 1,
            current_epoch: 2
        })
    ));
}
