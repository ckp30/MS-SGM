# Acceptance Criterion #4 — Constant-Time Audit (Dudect)

**Goal:** Ensure CPU execution time distribution is uniform and uncorrelated with
secret bit values (no timing side-channel).

## Approach

Use the [dudect](https://github.com/oreparaz/dudect) methodology (Welch's t-test
on execution-time distributions for two input classes: fixed vs random secret).

## What to measure

Measure the *online* evaluation path end-to-end per block:

- `emp_stream_evaluate_block(...)` (C++ bridge, real EMP backend)
- The Rust orchestration around it (`MaliciousEngine::evaluate_block`)

Do **not** include network I/O jitter; measure on-loopback or measure the crypto
function only with inputs preloaded.

## Harness shape (C/C++)

1. Link the real bridge (`-DMS_SGM_USE_EMP=ON`) against EMP.
2. Build a dudect harness that:
   - prepares two classes of wire buffers: `class A = fixed secret bits`,
     `class B = random secret bits`.
   - runs `emp_stream_evaluate_block` repeatedly (dudect's `t` loop).
   - reports t-statistic; accept only `|t| < 5` (dudect default) over long runs.
3. Pin CPU frequency / disable turbo for stable measurements.

## Example command (to implement)

```bash
# build harness (to be added under tests/dudect/)
cmake -S tests/dudect -B build/dudect -DMS_SGM_USE_EMP=ON
cmake --build build/dudect -j
./build/dudect/ct_harness --iterations 1000000
```

## Pass criteria

- No persistent t-value above the dudect threshold for any measured path.
- Any branch on secret-derived values in hot paths is eliminated (use constant-time
  primitives from EMP / platform intrinsics).

## Notes

- The stub backend is NOT constant-time meaningful; run only against the real
  EMP-backed build.
- Also audit compiler output (`objdump`) for secret-dependent branches in the
  bridge's online path.
