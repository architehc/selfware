#!/bin/bash
# SWE-bench Evaluation with Selfware
# Comprehensive evaluation script with isolation support

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
RESULTS_DIR="${PROJECT_ROOT}/swebench_eval/$(date +%Y%m%d_%H%M%S)"

# Default configuration
DATASET="lite"
CONCURRENCY=8
TIMEOUT=900
RESUME=false
CHECKPOINT=""
QUICK=false
KEEP_ENV=false
SWEBENCH_DATA_DIR="${SWEBENCH_DATA_DIR:-${PROJECT_ROOT}/data/swebench}"
SWEBENCH_QUICK_FILE="${SWEBENCH_QUICK_FILE:-${PROJECT_ROOT}/bench_results/swebench_lite_20.json}"
EVAL_TASKS_EVALUATED=0
EVAL_TASKS_PASSED=0
EVAL_COMPLETED_OK=0
MONITOR_PID=""

# Endpoint under test: SELFWARE_ENDPOINT (same variable selfware itself reads),
# defaulting to the historical local vLLM. Pattern follows
# scripts/localhost_vllm_soak.sh.
ENDPOINT="${SELFWARE_ENDPOINT:-http://localhost:8000/v1}"
ENDPOINT="${ENDPOINT%/}"

# Probe the OpenAI-compatible <endpoint>/models (vLLM, SGLang, llama.cpp,
# llm.selfware.design), sending SELFWARE_API_KEY as a bearer token when set.
# Falls back to a bare vLLM's root /health.
probe_endpoint() {
    local auth=()
    if [[ -n "${SELFWARE_API_KEY:-}" ]]; then
        auth=(-H "Authorization: Bearer ${SELFWARE_API_KEY}")
    fi
    if curl -fsS --max-time 20 ${auth[@]+"${auth[@]}"} "${ENDPOINT}/models" >/dev/null 2>&1; then
        return 0
    fi
    curl -fsS --max-time 20 "${ENDPOINT%/v1}/health" >/dev/null 2>&1
}

# Colors
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
CYAN='\033[0;36m'
MAGENTA='\033[0;35m'
NC='\033[0m'

# Logging functions
_emit_log() {
    if [[ -d "$RESULTS_DIR" ]]; then
        echo -e "$1" | tee -a "$RESULTS_DIR/eval.log"
    else
        echo -e "$1"
    fi
}
log() { _emit_log "${BLUE}[$(date +%H:%M:%S)]${NC} $1"; }
log_ok() { _emit_log "${GREEN}[$(date +%H:%M:%S)] ✓${NC} $1"; }
log_warn() { _emit_log "${YELLOW}[$(date +%H:%M:%S)] ⚠${NC} $1"; }
log_error() { _emit_log "${RED}[$(date +%H:%M:%S)] ✗${NC} $1"; }

# Print usage
usage() {
    cat << EOF
SWE-bench Evaluation for Selfware

Usage: $0 [OPTIONS]

Options:
    -d, --dataset DATASET       Dataset to use: lite, full, verified, quick (default: lite)
    -c, --concurrency N         Number of concurrent tasks (default: 8)
    -t, --timeout SECONDS       Timeout per task in seconds (default: 900)
    -r, --resume                Resume from checkpoint
    -k, --checkpoint PATH       Checkpoint file path
    -q, --quick                 Run quick evaluation (20 tasks)
    --keep-env                  Keep task environments after run
    -o, --output DIR            Output directory
    -h, --help                  Show this help message

Environment:
    SELFWARE_ENDPOINT           Model endpoint to probe (default: http://localhost:8000/v1)
    SELFWARE_API_KEY            Bearer token sent with the /models probe, if set

Examples:
    # Quick evaluation (20 tasks, ~30 min)
    $0 --quick

    # Full SWE-bench Lite (300 tasks, ~4-6 hours)
    $0 --dataset lite --concurrency 8

    # Resume interrupted evaluation
    $0 --dataset lite --resume --checkpoint swebench_eval/checkpoint.json

EOF
}

# Parse arguments
parse_args() {
    while [[ $# -gt 0 ]]; do
        case $1 in
            -d|--dataset)
                DATASET="$2"
                shift 2
                ;;
            -c|--concurrency)
                CONCURRENCY="$2"
                shift 2
                ;;
            -t|--timeout)
                TIMEOUT="$2"
                shift 2
                ;;
            -r|--resume)
                RESUME=true
                shift
                ;;
            -k|--checkpoint)
                CHECKPOINT="$2"
                shift 2
                ;;
            -q|--quick)
                QUICK=true
                shift
                ;;
            --keep-env)
                KEEP_ENV=true
                shift
                ;;
            -o|--output)
                RESULTS_DIR="$2"
                shift 2
                ;;
            -h|--help)
                usage
                exit 0
                ;;
            *)
                log_error "Unknown option: $1"
                usage
                exit 1
                ;;
        esac
    done
}

resolve_dataset_file() {
    case "$DATASET" in
        lite|full|verified|quick) ;;
        *)
            log_error "Unsupported dataset '$DATASET' (expected: lite, full, verified, quick)"
            exit 1
            ;;
    esac
    if [[ "$QUICK" == true ]]; then
        printf '%s\n' "$SWEBENCH_QUICK_FILE"
    else
        printf '%s\n' "${SWEBENCH_DATA_DIR}/${DATASET}.json"
    fi
}

verify_dataset_file() {
    local dataset_file="$1"
    if [[ ! -f "$dataset_file" || -L "$dataset_file" ]]; then
        log_error "Dataset file missing or invalid: $dataset_file"
        return 1
    fi
    local task_count
    if ! task_count="$(python3 - "$dataset_file" <<'PY'
import json, sys

path = sys.argv[1]
try:
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
except Exception as exc:
    print(f"invalid JSON in {path}: {exc}", file=sys.stderr)
    sys.exit(1)

if isinstance(data, list):
    tasks = data
elif isinstance(data, dict) and isinstance(data.get("tasks"), list):
    tasks = data["tasks"]
elif isinstance(data, dict) and isinstance(data.get("instances"), list):
    tasks = data["instances"]
else:
    print(f"unexpected dataset structure in {path}", file=sys.stderr)
    sys.exit(1)

valid_tasks = [t for t in tasks if isinstance(t, dict)]
if len(tasks) == 0 or len(valid_tasks) != len(tasks):
    print(f"dataset {path} contains {len(valid_tasks)} valid task(s) (must be > 0)", file=sys.stderr)
    sys.exit(1)

print(len(valid_tasks))
PY
    )"; then
        log_error "Dataset validation failed for $dataset_file (must be valid JSON with > 0 tasks)"
        return 1
    fi
    if [[ -z "$task_count" || ! "$task_count" =~ ^[0-9]+$ || "$task_count" -le 0 ]]; then
        log_error "Dataset contains zero tasks: $dataset_file"
        return 1
    fi
    printf '%s\n' "$task_count"
}

# Check prerequisites
check_prerequisites() {
    log "Checking prerequisites..."

    # Check the model endpoint
    if ! probe_endpoint; then
        log_warn "Model endpoint not accessible: ${ENDPOINT} (set SELFWARE_ENDPOINT / SELFWARE_API_KEY)"
        log "Evaluation may fail if endpoint is not available"
    else
        log_ok "Model endpoint is accessible: ${ENDPOINT}"
    fi

    # Check for dataset
    local dataset_file
    dataset_file="$(resolve_dataset_file)"

    if [[ ! -f "$dataset_file" ]]; then
        log_warn "Dataset not found: $dataset_file"
        log "Attempting to download dataset '${DATASET}'..."
        download_dataset "$dataset_file"
    fi

    local dataset_tasks
    if ! dataset_tasks="$(verify_dataset_file "$dataset_file")"; then
        exit 1
    fi
    log_ok "Dataset verified: $dataset_file (${dataset_tasks} task(s))"

    # Check container runtime (Docker or Podman)
    # shellcheck source=container_runtime.sh
    source "${SCRIPT_DIR}/container_runtime.sh"
    CONTAINER_RUNTIME="$(detect_container_runtime)" || {
        log_error "No responsive Docker or Podman runtime found."
        exit 1
    }

    log_ok "Prerequisites check complete"
}

# Download SWE-bench dataset
download_dataset() {
    local target_file="${1:-$(resolve_dataset_file)}"
    local target_dir
    target_dir="$(dirname "$target_file")"
    mkdir -p "$target_dir"

    local dataset_url="${SWEBENCH_DATASET_URL:-}"
    if [[ -z "$dataset_url" ]]; then
        case "$DATASET" in
            lite|quick)
                dataset_url="https://raw.githubusercontent.com/princeton-nlp/SWE-bench/main/swebench/assets/swe-bench_lite.json"
                ;;
            full)
                dataset_url="https://raw.githubusercontent.com/princeton-nlp/SWE-bench/main/swebench/assets/swe-bench.json"
                ;;
            verified)
                dataset_url="https://raw.githubusercontent.com/princeton-nlp/SWE-bench/main/swebench/assets/swe-bench_verified.json"
                ;;
            *)
                log_error "No download URL configured for dataset '$DATASET'"
                exit 1
                ;;
        esac
    fi

    log "Downloading SWE-bench dataset '${DATASET}' from ${dataset_url}..."
    local tmp_file="${target_file}.tmp.$$"
    rm -f "$tmp_file"

    if ! curl -fsSL -o "$tmp_file" "$dataset_url"; then
        rm -f "$tmp_file"
        log_error "Failed to download dataset '${DATASET}' from ${dataset_url}"
        exit 1
    fi

    if ! verify_dataset_file "$tmp_file" >/dev/null; then
        rm -f "$tmp_file"
        log_error "Downloaded dataset '${DATASET}' is empty or invalid JSON"
        exit 1
    fi

    mv "$tmp_file" "$target_file"
}

# Setup results directory
setup_results() {
    mkdir -p "$RESULTS_DIR"
    mkdir -p "$RESULTS_DIR/tasks"
    mkdir -p "$RESULTS_DIR/checkpoints"

    log "Results directory: $RESULTS_DIR"

    # Save configuration
    cat > "$RESULTS_DIR/config.json" << EOF
{
    "dataset": "$DATASET",
    "concurrency": $CONCURRENCY,
    "timeout": $TIMEOUT,
    "resume": $RESUME,
    "quick": $QUICK,
    "timestamp": "$(date -Iseconds)",
    "hostname": "$(hostname)"
}
EOF
}

# Check GPU utilization and adjust concurrency
adaptive_concurrency() {
    if ! command -v nvidia-smi &> /dev/null; then
        log_warn "nvidia-smi not found, using default concurrency"
        return
    fi

    local gpu_util
    gpu_util=$(nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits | head -1)

    if [[ -n "$gpu_util" ]]; then
        log "Current GPU utilization: ${gpu_util}%"

        if [[ "$gpu_util" -gt 85 ]]; then
            local old_concurrency=$CONCURRENCY
            CONCURRENCY=$((CONCURRENCY / 2))
            log_warn "GPU busy, reducing concurrency: $old_concurrency -> $CONCURRENCY"
        elif [[ "$gpu_util" -lt 30 ]]; then
            log "GPU available, using full concurrency: $CONCURRENCY"
        fi
    fi
}

# Run evaluation using Rust binary
run_rust_evaluation() {
    log "Starting SWE-bench evaluation..."
    log "  Dataset: $DATASET"
    log "  Concurrency: $CONCURRENCY"
    log "  Timeout: ${TIMEOUT}s"
    log "  Resume: $RESUME"

    cd "$PROJECT_ROOT"

    local eval_bin="${SWEBENCH_EVAL_BIN:-./target/release/examples/swebench_eval}"
    if [[ ! -x "$eval_bin" ]]; then
        log "Building swebench_eval example..."
        cargo build --release --example swebench_eval --features bench-harness
    fi

    # Run evaluation
    local args=(
        --dataset "$DATASET"
        --concurrency "$CONCURRENCY"
        --timeout "$TIMEOUT"
        --output "$RESULTS_DIR"
    )

    if [[ "$RESUME" == true && -n "$CHECKPOINT" ]]; then
        args+=(--resume --checkpoint "$CHECKPOINT")
    fi

    if [[ "$QUICK" == true ]]; then
        args+=(--quick)
    fi

    if [[ "$KEEP_ENV" == true ]]; then
        args+=(--keep-env)
    fi

    "$eval_bin" "${args[@]}" 2>&1 | tee -a "$RESULTS_DIR/eval.log"
}

# Run evaluation using shell script (fallback)
run_shell_evaluation() {
    log "Running shell-based evaluation..."

    # This would implement the evaluation in shell
    # For now, delegate to existing swebench-eval.sh
    if [[ -f "${PROJECT_ROOT}/swebench-eval.sh" ]]; then
        cd "$PROJECT_ROOT"
        SELFWARE_CONCURRENCY="$CONCURRENCY" \
        SELFWARE_TIMEOUT="$TIMEOUT" \
        SELFWARE_OUTPUT="$RESULTS_DIR" \
        ./swebench-eval.sh
    else
        log_error "Shell evaluation not available"
        exit 1
    fi
}

# Generate final report
generate_report() {
    log "Generating evaluation report..."

    local report_file="$RESULTS_DIR/REPORT.md"
    local report_counts
    local evaluated_count
    local passed_count

    if ! report_counts="$(python3 - "$RESULTS_DIR" "$DATASET" "$CONCURRENCY" "$TIMEOUT" <<'PY'
import datetime, glob, json, os, sys

results_dir, dataset, concurrency, timeout = sys.argv[1:5]
report_md = os.path.join(results_dir, "REPORT.md")

def _as_pass_bool(val) -> bool:
    if isinstance(val, bool):
        return val
    if isinstance(val, int):
        return val == 1
    return False

def row_passed(row: dict) -> bool:
    if "resolved" in row and row["resolved"] is not None:
        return _as_pass_bool(row["resolved"])
    for key in ("success", "passed"):
        if key in row and row[key] is not None:
            return _as_pass_bool(row[key])
    return False

payload = None
source_path = None
for cand_name in ("report.json", "results.json"):
    cand_path = os.path.join(results_dir, cand_name)
    if os.path.isfile(cand_path):
        with open(cand_path, encoding="utf-8") as f:
            payload = json.load(f)
        source_path = cand_path
        break

task_rows = []

if payload is not None:
    if isinstance(payload, dict):
        raw_results = payload.get("results")
        if not isinstance(raw_results, list):
            print(
                f"invalid evaluation output in {source_path}: missing required 'results' list (summary-only objects are rejected)",
                file=sys.stderr,
            )
            sys.exit(1)
        if any(not isinstance(r, dict) for r in raw_results):
            print(
                f"invalid evaluation output in {source_path}: every entry in 'results' must be an object",
                file=sys.stderr,
            )
            sys.exit(1)
        task_rows = list(raw_results)
    elif isinstance(payload, list):
        if any(not isinstance(r, dict) for r in payload):
            print(
                f"invalid evaluation output in {source_path}: every list entry must be a task object",
                file=sys.stderr,
            )
            sys.exit(1)
        task_rows = list(payload)
    else:
        print(f"invalid evaluation output in {source_path}: expected object with 'results' list", file=sys.stderr)
        sys.exit(1)
else:
    tasks_dir = os.path.join(results_dir, "tasks")
    if os.path.isdir(tasks_dir):
        for tf in sorted(glob.glob(os.path.join(tasks_dir, "*.json"))):
            with open(tf, encoding="utf-8") as f:
                tr = json.load(f)
            if not isinstance(tr, dict):
                print(f"invalid task result file {tf}: expected JSON object", file=sys.stderr)
                sys.exit(1)
            task_rows.append(tr)
        if task_rows:
            source_path = tasks_dir

total_tasks = len(task_rows)
passed_tasks = sum(1 for r in task_rows if row_passed(r))

if total_tasks <= 0:
    if os.path.exists(report_md) and os.path.getsize(report_md) == 0:
        os.unlink(report_md)
    print("0 tasks evaluated; missing or empty evaluation 'results' rows", file=sys.stderr)
    sys.exit(1)

rate_pct = (passed_tasks / total_tasks * 100.0) if total_tasks > 0 else 0.0
measured_rate = passed_tasks / total_tasks
now_str = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
lines = [
    "# SWE-bench Evaluation Report",
    "",
    f"- **Generated (UTC):** `{now_str}`",
    f"- **Dataset:** `{dataset}`",
    f"- **Concurrency:** `{concurrency}`",
    f"- **Timeout:** `{timeout}s`",
    f"- **Source Results:** `{source_path}`",
    f"- **Tasks Evaluated:** `{total_tasks}`",
    f"- **Tasks Passed / Resolved:** `{passed_tasks} / {total_tasks}` (`{rate_pct:.1f}%`)",
    f"- **Measured Resolution Rate:** `{measured_rate:.4f}`",
    "",
    "## Task Results",
    "",
    "| Task ID | Status |",
    "| :--- | :--- |",
]
for row in task_rows[:300]:
    tid = str(row.get("task_id") or row.get("instance_id") or row.get("id") or "unknown")
    ok = row_passed(row)
    lines.append(f"| `{tid}` | {'PASS' if ok else 'FAIL'} |")
lines.append("")
with open(report_md, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))

print(f"{total_tasks} {passed_tasks}")
PY
    )"; then
        log_error "Refusing to generate REPORT.md: missing 'results' list or zero tasks evaluated in $RESULTS_DIR"
        return 1
    fi

    read -r evaluated_count passed_count <<< "$report_counts"

    if [[ -z "${evaluated_count:-}" || ! "$evaluated_count" =~ ^[0-9]+$ || "$evaluated_count" -le 0 || \
          -z "${passed_count:-}" || ! "$passed_count" =~ ^[0-9]+$ || ! -s "$report_file" ]]; then
        log_error "Report generation failed: missing REPORT.md or zero tasks evaluated"
        return 1
    fi

    EVAL_TASKS_EVALUATED="$evaluated_count"
    EVAL_TASKS_PASSED="$passed_count"

    # Create summary
    cat > "$RESULTS_DIR/SUMMARY.txt" << EOF
SWE-bench Evaluation Summary
============================

Date: $(date)
Dataset: $DATASET
Tasks Evaluated: $EVAL_TASKS_EVALUATED
Tasks Passed: $EVAL_TASKS_PASSED / $EVAL_TASKS_EVALUATED
Concurrency: $CONCURRENCY
Timeout: ${TIMEOUT}s

Results Directory: $RESULTS_DIR

Files:
  - REPORT.md       : Detailed Markdown report
  - report.json     : Machine-readable results
  - eval.log        : Full execution log
  - config.json     : Run configuration

To view results:
  cat $RESULTS_DIR/REPORT.md

To compare with baseline:
  ./scripts/swebench_compare.sh baseline.json $RESULTS_DIR/report.json
EOF

    if [[ "$EVAL_TASKS_PASSED" -le 0 ]]; then
        EVAL_COMPLETED_OK=0
        log_error "Report generated: $report_file (${EVAL_TASKS_PASSED} / ${EVAL_TASKS_EVALUATED} tasks passed — 0 tasks resolved)"
        return 1
    fi

    EVAL_COMPLETED_OK=1
    log_ok "Report generated: $report_file (${EVAL_TASKS_PASSED} / ${EVAL_TASKS_EVALUATED} tasks passed)"
}

# Monitor GPU during evaluation
monitor_resources() {
    local log_file="$RESULTS_DIR/resource_usage.log"
    
    while true; do
        if command -v nvidia-smi &> /dev/null; then
            echo "=== $(date) ===" >> "$log_file"
            nvidia-smi --query-gpu=timestamp,utilization.gpu,utilization.memory,memory.used \
                      --format=csv >> "$log_file" 2>/dev/null || true
        fi
        sleep 60
    done
}

# Cleanup on exit
cleanup() {
    local exit_code=$?
    set +e

    log "Cleaning up..."

    # Kill monitoring process and its child sleep started by this invocation
    if [[ -n "${MONITOR_PID:-}" ]]; then
        pkill -P "$MONITOR_PID" 2>/dev/null || true
        kill "$MONITOR_PID" 2>/dev/null || true
        wait "$MONITOR_PID" 2>/dev/null || true
    fi

    # Remove container instances
    if [[ -n "${CONTAINER_RUNTIME:-}" ]]; then
        "$CONTAINER_RUNTIME" ps -q --filter "name=swebench-eval-" | xargs -r "$CONTAINER_RUNTIME" rm -f 2>/dev/null || true
    fi

    if [[ $exit_code -eq 0 && "${EVAL_COMPLETED_OK:-0}" -eq 1 && -s "$RESULTS_DIR/REPORT.md" && "${EVAL_TASKS_EVALUATED:-0}" -gt 0 && "${EVAL_TASKS_PASSED:-0}" -gt 0 ]]; then
        log_ok "Evaluation completed successfully (${EVAL_TASKS_PASSED} / ${EVAL_TASKS_EVALUATED} tasks passed)"
        log "Results: $RESULTS_DIR"
    else
        if [[ $exit_code -eq 0 ]]; then
            exit_code=1
        fi
        if [[ "${EVAL_TASKS_EVALUATED:-0}" -gt 0 ]]; then
            log_error "Evaluation failed with exit code $exit_code (${EVAL_TASKS_PASSED:-0} / ${EVAL_TASKS_EVALUATED} tasks passed)"
        else
            log_error "Evaluation failed with exit code $exit_code"
        fi
        log "Logs: $RESULTS_DIR/eval.log"
    fi
    exit "$exit_code"
}

# Main execution
main() {
    parse_args "$@"

    # Setup trap for cleanup
    trap 'exit 130' INT
    trap 'exit 143' TERM
    trap cleanup EXIT

    # Create results directory
    setup_results

    # Print banner
    cat << EOF | tee -a "$RESULTS_DIR/eval.log"
╔══════════════════════════════════════════════════════════════════╗
║                 SWE-bench Evaluation - Selfware                  ║
╠══════════════════════════════════════════════════════════════════╣
║  Dataset:      ${DATASET}                                               ║
║  Concurrency:  ${CONCURRENCY}                                               ║
║  Timeout:      ${TIMEOUT}s                                            ║
║  Resume:       ${RESUME}                                             ║
╚══════════════════════════════════════════════════════════════════╝

EOF

    # Check prerequisites
    check_prerequisites

    # Re-verify requested dataset exists and has > 0 tasks right before running evaluation
    local active_dataset_file
    active_dataset_file="$(resolve_dataset_file)"
    verify_dataset_file "$active_dataset_file" >/dev/null

    # Adjust concurrency based on GPU load
    adaptive_concurrency

    # Start resource monitoring in background without holding stdout/stderr pipes open
    monitor_resources >/dev/null 2>&1 </dev/null &
    MONITOR_PID=$!

    # Run evaluation
    if [[ -n "${SWEBENCH_EVAL_BIN:-}" && -x "${SWEBENCH_EVAL_BIN}" ]] || cargo --version &> /dev/null; then
        run_rust_evaluation
    else
        run_shell_evaluation
    fi

    # Generate report (fails non-zero if results are missing or 0 tasks evaluated)
    generate_report

    if [[ "${EVAL_COMPLETED_OK:-0}" -ne 1 || ! -s "$RESULTS_DIR/REPORT.md" || "${EVAL_TASKS_EVALUATED:-0}" -le 0 || "${EVAL_TASKS_PASSED:-0}" -le 0 ]]; then
        log_error "Refusing completion banner: REPORT.md missing or zero tasks passed (${EVAL_TASKS_PASSED:-0} / ${EVAL_TASKS_EVALUATED:-0})"
        exit 1
    fi

    # Print summary
    cat << EOF

${CYAN}╔══════════════════════════════════════════════════════════════════╗${NC}
${CYAN}║               SWE-bench Evaluation Complete                      ║${NC}
${CYAN}╚══════════════════════════════════════════════════════════════════╝${NC}

Tasks Passed: ${GREEN}${EVAL_TASKS_PASSED} / ${EVAL_TASKS_EVALUATED}${NC}
Results: ${GREEN}$RESULTS_DIR${NC}

View report:
  ${YELLOW}cat $RESULTS_DIR/REPORT.md${NC}

View summary:
  ${YELLOW}cat $RESULTS_DIR/SUMMARY.txt${NC}

EOF
}

# Run main
main "$@"
