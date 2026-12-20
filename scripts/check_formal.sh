#!/usr/bin/env bash
# Re-check the formal lifecycle models and their exported transition tables.
#
#   0. No model may contain a proof escape hatch: `sorry`, `admit`,
#      `axiom`, `native_decide` or `unsafe` fail the check (a comment
#      mentioning one is fine — only code is scanned).
#   1. Every formal/*.lean model must elaborate with no errors (every
#      theorem is re-proved).
#   2. The tables the models print (`#eval exportTable`) are decoded into
#      JSON and compared with the committed formal/*_table.json, which the
#      Rust conformance tests check the code against:
#        TaskFsm.lean                       -> task_table.json (src/lifecycle)
#        ResourceFsm.lean                   -> resource_table.json (src/lifecycle)
#        HarnessLoopBounds.lean             -> agent_state_table.json (src/agent/loop_control.rs)
#        VerificationGateBounds.lean        -> verification_gate_table.json (Agent::check_completion_gate)
#        HarnessAndTwinBounds.lean          -> harness_twin_table.json (src/phi/policy_tests.rs)
#        SupervisionBounds.lean             -> supervision_table.json (src/supervision)
#        PhiArenaAndTrustBounds.lean        -> phi_arena_trust_table.json (src/phi/policy_tests.rs)
#        WorkflowBounds.lean                -> workflow_table.json (src/orchestration/workflows/test_budget.rs)
#        TaintOfflineTrustPolicyBounds.lean -> taint_offline_trust_policy_table.json (tests/unit/formal_top4_test.rs)
#        EvidenceHonestyLatticeBounds.lean  -> evidence_honesty_lattice_table.json (tests/unit/formal_top4_test.rs)
#        ApprovalTranscriptLifecycleBounds.lean -> approval_transcript_lifecycle_table.json (crates/selfware-mobile/tests/formal_top4_mobile.rs)
#        VaultKeyEpochCrashRecoveryBounds.lean  -> vault_key_epoch_crash_recovery_table.json (crates/selfware-mobile/tests/formal_top4_mobile.rs)
#        FunctionGemmaRuntimeBounds.lean    -> functiongemma_runtime_table.json (crates/selfware-mobile/tests/formal_functiongemma_runtime.rs)
#        CliVerdictSemanticsBounds.lean     -> cli_verdict_table.json (tests/unit/errors/errors_test.rs)
#        FunctionGemmaGrammarMaskBounds.lean -> function_gemma_mask_table.json (tests/unit/formal_top4_test.rs & crates/selfware-mobile/tests/formal_grammar_mask_conformance.rs)
#        SubstrateHonestyBounds.lean        -> substrate_honesty_table.json (crates/selfware-mobile/tests/formal_substrate_honesty_conformance.rs)
#        VerificationCreditGateBounds.lean  -> verification_credit_gate_table.json (tests/unit/formal_top4_test.rs)
#        ReviewBounds.lean                  -> review_{shard,gate,breaker}_table.json (src/agent/review_*)
#        Mobile formal models (26 specs)    -> formal/*_table.json (crates/selfware-mobile)
#        Standalone theorem specs (5 specs) -> SafetyBounds, EvolutionBounds, BudgetSemanticsBounds,
#                                              MeshApprovalTranscriptBounds, VaultKeyEpochBounds
#
# Usage: scripts/check_formal.sh [--write]
#   --write   regenerate the committed tables instead of comparing.
#
# Needs Lean 4 (core only, no Mathlib) and python3. When `lean` is not on
# PATH the check is skipped with exit 0 and a clear message: the Rust
# conformance test still pins the committed table. With
# CHECK_FORMAL_REQUIRE_LEAN=1 (the CI `formal` job) a missing `lean` is a
# failure instead, so the job can never go green without checking anything.

set -euo pipefail

THIS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${THIS_DIR}/.." && pwd)"
FORMAL="${REPO_ROOT}/formal"

WRITE=0
case "${1:-}" in
    --write) WRITE=1 ;;
    "") ;;
    *) echo "usage: $0 [--write]" >&2; exit 2 ;;
esac

if ! command -v python3 >/dev/null 2>&1; then
    echo "check_formal: python3 is required to scan formal models and decode exported tables." >&2
    exit 1
fi

# Proof escape hatches, in code only: strip `--` line comments and `/- … -/`
# block comments first. Runs unconditionally even when `lean` is not installed.
escapes="$(python3 - "${FORMAL}" <<'PY'
import pathlib, re, sys
bad = []
for path in sorted(pathlib.Path(sys.argv[1]).glob("*.lean")):
    code = re.sub(r"/-.*?-/", "", path.read_text(), flags=re.S)
    code = re.sub(r"--[^\n]*", "", code)
    for word in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
        if re.search(r"\b" + word + r"\b", code):
            bad.append(f"{path.name}: {word}")
print("\n".join(bad))
PY
)"
if [ -n "${escapes}" ]; then
    echo "check_formal: FAILED — proof escape hatch(es) in formal/:" >&2
    echo "${escapes}" >&2
    exit 1
fi
echo "check_formal: no sorry/admit/axiom/native_decide/unsafe in formal/*.lean"

if ! command -v lean >/dev/null 2>&1; then
    if [ "${CHECK_FORMAL_REQUIRE_LEAN:-0}" = "1" ]; then
        echo "check_formal: FAILED — 'lean' is not on PATH and CHECK_FORMAL_REQUIRE_LEAN=1." >&2
        exit 1
    fi
    echo "check_formal: SKIPPED — 'lean' is not on PATH (install Lean 4, e.g. via elan)."
    echo "check_formal: the committed formal/*_table.json files are still enforced by the Rust conformance test."
    exit 0
fi

echo "check_formal: $(lean --version)"

CHECKED_MODELS=()
# Models without an exported table: every theorem must re-prove.
for model in SafetyBounds.lean EvolutionBounds.lean BudgetSemanticsBounds.lean MeshApprovalTranscriptBounds.lean VaultKeyEpochBounds.lean; do
    CHECKED_MODELS+=("${model}")
    echo "check_formal: lean formal/${model}"
    lean "${FORMAL}/${model}"
done

# Elaborate one model that ends in `#eval exportTable`, decode the printed
# table into JSON (list rows such as `[state, event, next]` or structured
# object rows) and compare its parsed JSON rows with (or, with --write, write
# them to) the committed table.
check_model() {
    local model="$1" table="$2"
    CHECKED_MODELS+=("${model}")
    echo "check_formal: lean formal/${model}"
    local raw generated row_count
    raw="$(lean "${FORMAL}/${model}")"
    generated="$(mktemp)"
    # The #eval prints a Lean string literal (JSON-compatible escaping):
    # decode it to the JSON array it contains, preserving compact formatting
    # for object-row tables or existing compact tables.
    printf '%s\n' "${raw}" | tail -n 1 | python3 -c '
import json, pathlib, sys
table_path = pathlib.Path(sys.argv[1])
rows = json.loads(json.loads(sys.stdin.read()))
assert isinstance(rows, list) and len(rows) > 0, "exported table must be a non-empty JSON list"
first = rows[0]
if isinstance(first, list):
    assert all(isinstance(r, list) and len(r) == 3 for r in rows), "every list row must be [col0, col1, col2]"
elif isinstance(first, dict):
    keys = list(first.keys())
    assert len(keys) >= 2 and all(isinstance(r, dict) and list(r.keys()) == keys for r in rows), "every object row must share the same >=2 keys"
else:
    raise AssertionError(f"unsupported row type: {type(first)}")

use_compact = isinstance(first, dict)
if table_path.is_file():
    existing_text = table_path.read_text()
    if "\", \"" not in existing_text and "\": " not in existing_text:
        use_compact = True
seps = (",", ":") if use_compact else (", ", ": ")
print("[\n" + ",\n".join("  " + json.dumps(r, separators=seps) for r in rows) + "\n]")
' "${table}" > "${generated}"

    row_count="$(python3 -c 'import json,sys; print(len(json.load(open(sys.argv[1]))))' "${generated}")"
    if [ "${WRITE}" -eq 1 ]; then
        cp "${generated}" "${table}"
        chmod 644 "${table}"
        rm -f "${generated}"
        echo "check_formal: wrote ${table} (${row_count} transitions)"
        return 0
    fi
    if ! python3 - "${table}" "${generated}" <<'PY'
import json, pathlib, sys
committed = json.loads(pathlib.Path(sys.argv[1]).read_text())
generated = json.loads(pathlib.Path(sys.argv[2]).read_text())
sys.exit(0 if committed == generated else 1)
PY
    then
        diff -u "${table}" "${generated}" || true
        rm -f "${generated}"
        echo "check_formal: FAILED — ${table#"${REPO_ROOT}/"} differs from ${model}'s export." >&2
        echo "check_formal: if the model changed on purpose, rerun with --write and update the Rust side to match." >&2
        exit 1
    fi
    rm -f "${generated}"
    echo "check_formal: ${table#"${REPO_ROOT}/"} matches (${row_count} transitions)."
}

check_model TaskFsm.lean "${FORMAL}/task_table.json"
check_model ResourceFsm.lean "${FORMAL}/resource_table.json"
check_model HarnessLoopBounds.lean "${FORMAL}/agent_state_table.json"
check_model VerificationGateBounds.lean "${FORMAL}/verification_gate_table.json"
check_model HarnessAndTwinBounds.lean "${FORMAL}/harness_twin_table.json"
check_model SupervisionBounds.lean "${FORMAL}/supervision_table.json"
check_model PhiArenaAndTrustBounds.lean "${FORMAL}/phi_arena_trust_table.json"
check_model WorkflowBounds.lean "${FORMAL}/workflow_table.json"
check_model TaintOfflineTrustPolicyBounds.lean "${FORMAL}/taint_offline_trust_policy_table.json"
check_model EvidenceHonestyLatticeBounds.lean "${FORMAL}/evidence_honesty_lattice_table.json"
check_model ApprovalTranscriptLifecycleBounds.lean "${FORMAL}/approval_transcript_lifecycle_table.json"
check_model VaultKeyEpochCrashRecoveryBounds.lean "${FORMAL}/vault_key_epoch_crash_recovery_table.json"
check_model FunctionGemmaRuntimeBounds.lean "${FORMAL}/functiongemma_runtime_table.json"
check_model CliVerdictSemanticsBounds.lean "${FORMAL}/cli_verdict_table.json"
check_model FunctionGemmaGrammarMaskBounds.lean "${FORMAL}/function_gemma_mask_table.json"
check_model SubstrateHonestyBounds.lean "${FORMAL}/substrate_honesty_table.json"
check_model VerificationCreditGateBounds.lean "${FORMAL}/verification_credit_gate_table.json"

# The review pipeline (formal/ReviewBounds.lean): one `#eval` prints the shard
# state machine, the coverage-gate decision table and the shard circuit
# breaker's first-trip table as one JSON object; each
# is compared with (or, with --write, written to) its committed table, which
# the Rust conformance tests (review_*_formal_test.rs) check the code against.
check_review_model() {
    CHECKED_MODELS+=("ReviewBounds.lean")
    echo "check_formal: lean formal/ReviewBounds.lean"
    local raw out
    raw="$(lean "${FORMAL}/ReviewBounds.lean")"
    out="$(mktemp -d)"
    printf '%s\n' "${raw}" | tail -n 1 | python3 -c '
import json, sys
tables = json.loads(json.loads(sys.stdin.read()))
widths = {"shard": 3, "gate": 12, "breaker": 4}
assert sorted(tables) == sorted(widths), sorted(tables)
for name, width in widths.items():
    rows = tables[name]
    assert rows and all(len(r) == width for r in rows), name
    with open(sys.argv[1] + "/review_" + name + "_table.json", "w") as f:
        f.write("[\n" + ",\n".join("  " + json.dumps(r) for r in rows) + "\n]\n")
' "${out}"
    local name
    for name in shard gate breaker; do
        local table="${FORMAL}/review_${name}_table.json"
        if [ "${WRITE}" -eq 1 ]; then
            cp "${out}/review_${name}_table.json" "${table}"
            chmod 644 "${table}"
            echo "check_formal: wrote ${table} ($(grep -c '^  \[' "${table}") rows)"
        elif ! diff -u "${table}" "${out}/review_${name}_table.json"; then
            rm -rf "${out}"
            echo "check_formal: FAILED — ${table#"${REPO_ROOT}/"} differs from ReviewBounds.lean's export." >&2
            echo "check_formal: if the model changed on purpose, rerun with --write and update src/agent/review_* to match." >&2
            exit 1
        else
            echo "check_formal: ${table#"${REPO_ROOT}/"} matches ($(grep -c '^  \[' "${table}") rows)."
        fi
    done
    rm -rf "${out}"
}
check_review_model

# Mobile semantic compression, fixed-point UI layout/contrast, device capability
# honesty + Private Singularity Bubble, and 4-Gear builder self-evolution models.
check_mobile_formal_model() {
    local model="$1" table="$2" width="$3"
    CHECKED_MODELS+=("${model}")
    echo "check_formal: lean formal/${model}"
    local raw generated
    raw="$(lean "${FORMAL}/${model}")"
    generated="$(mktemp)"
    printf '%s\n' "${raw}" | tail -n 1 | python3 -c '
import json, sys
width = int(sys.argv[1])
rows = json.loads(json.loads(sys.stdin.read()))
assert rows and all(len(r) == width for r in rows), f"every row must have width {width}"
print("[\n" + ",\n".join("  " + json.dumps(r) for r in rows) + "\n]")
' "${width}" > "${generated}"

    if [ "${WRITE}" -eq 1 ]; then
        cp "${generated}" "${table}"
        chmod 644 "${table}"
        rm -f "${generated}"
        echo "check_formal: wrote ${table} ($(grep -c '^  \[' "${table}") rows)"
        return 0
    fi
    if ! diff -u "${table}" "${generated}"; then
        rm -f "${generated}"
        echo "check_formal: FAILED — ${table#"${REPO_ROOT}/"} differs from ${model}'s export." >&2
        echo "check_formal: if the model changed on purpose, rerun with --write and update crates/selfware-mobile to match." >&2
        exit 1
    fi
    rm -f "${generated}"
    echo "check_formal: ${table#"${REPO_ROOT}/"} matches ($(grep -c '^  \[' "${table}") rows)."
}

check_mobile_formal_model SemanticCompressionBounds.lean "${FORMAL}/semantic_compression_table.json" 4
check_mobile_formal_model UiLayoutAndContrastBounds.lean "${FORMAL}/ui_layout_contrast_table.json" 6
check_mobile_formal_model DeviceCapabilityHonestyBounds.lean "${FORMAL}/device_capability_honesty_table.json" 5
check_mobile_formal_model BuilderSelfEvolutionBounds.lean "${FORMAL}/builder_self_evolution_table.json" 4
check_mobile_formal_model MarkdownCanonicalContextBounds.lean "${FORMAL}/markdown_canonical_context_table.json" 4
check_mobile_formal_model PqWalletAndPercolatorSafetyBounds.lean "${FORMAL}/pq_wallet_percolator_safety_table.json" 4
check_mobile_formal_model HardwareSetupAndHumanPqAttestationBounds.lean "${FORMAL}/hardware_setup_human_pq_table.json" 4
check_mobile_formal_model HeartbeatAndPipelineSoundnessBounds.lean "${FORMAL}/heartbeat_pipeline_soundness_table.json" 4
check_mobile_formal_model ComponentCompositionLatticeBounds.lean "${FORMAL}/component_composition_lattice_table.json" 4
check_mobile_formal_model AutomationDataflowGraphBounds.lean "${FORMAL}/automation_dataflow_graph_table.json" 4
check_mobile_formal_model HardwareExperimentSandboxBounds.lean "${FORMAL}/hardware_experiment_sandbox_table.json" 4
check_mobile_formal_model QatHawqMoEResidencyBounds.lean "${FORMAL}/qat_hawq_moe_residency_table.json" 4
check_mobile_formal_model LoopedTransformerBounds.lean "${FORMAL}/looped_transformer_bounds_table.json" 4
check_mobile_formal_model FaultyModelContainment.lean "${FORMAL}/faulty_model_containment_table.json" 4
check_mobile_formal_model DeviceGymRewardSoundness.lean "${FORMAL}/device_gym_reward_soundness_table.json" 4
check_mobile_formal_model DatasetEnrichmentSoundness.lean "${FORMAL}/dataset_enrichment_soundness_table.json" 4
check_mobile_formal_model SingularityProgressionBounds.lean "${FORMAL}/singularity_progression_bounds_table.json" 4
check_mobile_formal_model PqPublicProofSoundness.lean "${FORMAL}/pq_public_proof_soundness_table.json" 4
check_mobile_formal_model InvisibleForcesSensorSafetyBounds.lean "${FORMAL}/invisible_forces_sensor_safety_table.json" 4
check_mobile_formal_model FrontierMicroAppAndModelSlotBounds.lean "${FORMAL}/frontier_micro_app_model_slot_table.json" 4
check_mobile_formal_model FrontierWave5ShieldAndOutageBounds.lean "${FORMAL}/frontier_wave5_shield_outage_table.json" 4
check_mobile_formal_model EndpointAndLocalStackEnablementBounds.lean "${FORMAL}/endpoint_local_stack_enablement_table.json" 4
check_mobile_formal_model MultiModelCoResidencyAndSoupBounds.lean "${FORMAL}/multi_model_coresidency_soup_table.json" 4
check_mobile_formal_model PhiPolicyMetaAgentSimplexBounds.lean "${FORMAL}/phi_policy_meta_agent_simplex_table.json" 4
check_mobile_formal_model SovereignLanMeshAndCrdtBounds.lean "${FORMAL}/sovereign_lan_mesh_crdt_table.json" 4
check_mobile_formal_model MobileSubstrateP0P1SafetyInvariants.lean "${FORMAL}/mobile_substrate_p0p1_safety_table.json" 4

# Ensure every `formal/*.lean` file in the repository was checked above so no
# newly added model can silently go unwired in CI.
unwired="$(python3 - "${FORMAL}" "${CHECKED_MODELS[@]}" <<'PY'
import pathlib, sys
formal_dir = pathlib.Path(sys.argv[1])
checked = set(sys.argv[2:])
missing = sorted(p.name for p in formal_dir.glob("*.lean") if p.name not in checked)
print("\n".join(missing))
PY
)"
if [ -n "${unwired}" ]; then
    echo "check_formal: FAILED — unwired formal/*.lean model(s):" >&2
    echo "${unwired}" >&2
    exit 1
fi

if [ "${WRITE}" -eq 0 ]; then
    echo "check_formal: OK — all ${#CHECKED_MODELS[@]} models check and every exported table matches."
fi
