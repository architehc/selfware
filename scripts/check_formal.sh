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
#        TaskFsm.lean              -> task_table.json (src/lifecycle)
#        ResourceFsm.lean          -> resource_table.json (src/lifecycle)
#        HarnessLoopBounds.lean    -> agent_state_table.json
#                                     (src/agent/loop_control.rs)
#        VerificationGateBounds.lean -> verification_gate_table.json
#                                     (Agent::check_completion_gate)
#        WorkflowBounds.lean       -> workflow_table.json
#                                     (src/orchestration/workflows/test_budget.rs)
#        SemanticCompressionBounds.lean     -> semantic_compression_table.json
#        UiLayoutAndContrastBounds.lean     -> ui_layout_contrast_table.json
#        DeviceCapabilityHonestyBounds.lean -> device_capability_honesty_table.json
#        BuilderSelfEvolutionBounds.lean    -> builder_self_evolution_table.json
#        MarkdownCanonicalContextBounds.lean -> markdown_canonical_context_table.json
#        PqWalletAndPercolatorSafetyBounds.lean -> pq_wallet_percolator_safety_table.json
#        HardwareSetupAndHumanPqAttestationBounds.lean -> hardware_setup_human_pq_table.json
#        HeartbeatAndPipelineSoundnessBounds.lean -> heartbeat_pipeline_soundness_table.json
#        ComponentCompositionLatticeBounds.lean -> component_composition_lattice_table.json
#        AutomationDataflowGraphBounds.lean -> automation_dataflow_graph_table.json
#        HardwareExperimentSandboxBounds.lean -> hardware_experiment_sandbox_table.json
#        QatHawqMoEResidencyBounds.lean -> qat_hawq_moe_residency_table.json
#        LoopedTransformerBounds.lean -> looped_transformer_bounds_table.json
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

# Models without an exported table: every theorem must re-prove.
for model in SafetyBounds.lean EvolutionBounds.lean; do
    echo "check_formal: lean formal/${model}"
    lean "${FORMAL}/${model}"
done

# Elaborate one model that ends in `#eval exportTable`, decode the printed
# table into JSON (one [state, event, next] row per line) and compare it with
# (or, with --write, write it to) the committed table.
check_model() {
    local model="$1" table="$2"
    echo "check_formal: lean formal/${model}"
    local raw generated
    raw="$(lean "${FORMAL}/${model}")"
    generated="$(mktemp)"
    # The #eval prints a Lean string literal (JSON-compatible escaping):
    # decode it to the JSON array it contains.
    printf '%s\n' "${raw}" | tail -n 1 | python3 -c '
import json, sys
rows = json.loads(json.loads(sys.stdin.read()))
assert all(len(r) == 3 for r in rows), "every row is [state, event, next]"
print("[\n" + ",\n".join("  " + json.dumps(r) for r in rows) + "\n]")
' > "${generated}"

    if [ "${WRITE}" -eq 1 ]; then
        cp "${generated}" "${table}"
        chmod 644 "${table}"
        rm -f "${generated}"
        echo "check_formal: wrote ${table} ($(grep -c '^  \[' "${table}") transitions)"
        return 0
    fi
    if ! diff -u "${table}" "${generated}"; then
        rm -f "${generated}"
        echo "check_formal: FAILED — ${table#"${REPO_ROOT}/"} differs from ${model}'s export." >&2
        echo "check_formal: if the model changed on purpose, rerun with --write and update the Rust side to match." >&2
        exit 1
    fi
    rm -f "${generated}"
    echo "check_formal: ${table#"${REPO_ROOT}/"} matches ($(grep -c '^  \[' "${table}") transitions)."
}

check_model TaskFsm.lean "${FORMAL}/task_table.json"
check_model ResourceFsm.lean "${FORMAL}/resource_table.json"
check_model HarnessLoopBounds.lean "${FORMAL}/agent_state_table.json"
check_model VerificationGateBounds.lean "${FORMAL}/verification_gate_table.json"
check_model HarnessAndTwinBounds.lean "${FORMAL}/harness_twin_table.json"
check_model SupervisionBounds.lean "${FORMAL}/supervision_table.json"
check_model PhiArenaAndTrustBounds.lean "${FORMAL}/phi_arena_trust_table.json"
check_model WorkflowBounds.lean "${FORMAL}/workflow_table.json"

# The review pipeline (formal/ReviewBounds.lean): one `#eval` prints the shard
# state machine, the coverage-gate decision table and the shard circuit
# breaker's first-trip table as one JSON object; each
# is compared with (or, with --write, written to) its committed table, which
# the Rust conformance tests (review_*_formal_test.rs) check the code against.
check_review_model() {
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
check_mobile_formal_model ClosedLoopPreferenceLearningBounds.lean "${FORMAL}/closed_loop_preference_learning_table.json" 4

if [ "${WRITE}" -eq 0 ]; then
    echo "check_formal: OK — all models check and every exported table matches."
fi
