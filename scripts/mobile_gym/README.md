# Mobile Contract Gym

Deterministic Pixel-oriented scenarios for FunctionGemma and LFM evaluation. The simulator validates tool schemas (`<= 8` active tools per request, substituting `visual_context_query` rather than appending a ninth tool), native confirmation, lock-screen boundaries, state transitions, grounded responses, repeated calls, and critical-alert protections. Stage 1 is purely deterministic evaluation — it does not execute real phone actions or train weights.

## Unit and simulator verification

Run from the repository root:

```bash
python3 -m unittest discover -s scripts/tests -p "test_mobile_gym_*.py" -v
python3 scripts/tests/test_windows_agent_improve_and_bounded_router.py -v
```

`runtime_verified` records model SHA-256 digest and compute backend identity across preflight and postflight checks. Scenario `passed` records 10-criteria task quality (`completed`, `partial`, `timeout`, or `failed`); runtime identity never masks a failed or unexecuted task.

## Loopback evaluation

Start the model in a separate terminal:

```bash
selfware engine serve /absolute/path/model.gguf --host 127.0.0.1 --port 8974 --ctx-size 32768 --kv gsq --device cpu --no-prefix-cache
```

Then run:

```bash
python3 scripts/mobile_gym/run_mobile_gym_eval.py \
  --endpoint-url http://127.0.0.1:8974 \
  --gguf /absolute/path/model.gguf \
  --model-id functiongemma-270m-it \
  --device cpu \
  --json-out mobile-gym-results/functiongemma.json \
  --md-out mobile-gym-results/functiongemma.md
```

Receipts are written atomically via `O_CREAT | O_EXCL | O_NOFOLLOW` temporary files and are append-only by default. Select a new output path for another run or explicitly pass `--allow-overwrite`. Because `--endpoint-url` is caller-supplied, receipts report `loopback_transport_verified: true` for the client HTTP leg while keeping `os_socket_counter_verified: false` and `zero_egress_verified: false`.
