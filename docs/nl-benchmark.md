# Natural-Language Criteria → Lean 4 → Verification Benchmark

Real end-to-end benchmark results captured on the development machine
(Linux x86_64, Lean `leanprover/lean4:v4.37.1`, `bwrap 0.11.1`, 24-core host)
running the `leaner` release binary across three OpenAI-compatible models on the
same 12-task benchmark suite (`max_attempts = 4`, `jobs = 6`).

- **Dataset:** [`fixtures/eval/nl_benchmark.json`](../fixtures/eval/nl_benchmark.json) (12 tasks: 9 reference-checked provable, 1 untrusted `bwrap` provable, 2 unprovable negative controls)
- **Runner:** [`examples/run_nl_benchmark.py`](../examples/run_nl_benchmark.py)
- **Recorded JSON artifacts:**
  - [`fixtures/eval/nl_benchmark_results_mistral-5-nano.json`](../fixtures/eval/nl_benchmark_results_mistral-5-nano.json)
  - [`fixtures/eval/nl_benchmark_results_amazon-fmr-ergo.json`](../fixtures/eval/nl_benchmark_results_amazon-fmr-ergo.json)
  - [`fixtures/eval/nl_benchmark_results_deepseek-v41-flash-1214.json`](../fixtures/eval/nl_benchmark_results_deepseek-v41-flash-1214.json)

## Command

```bash
cargo build --release
python3 examples/run_nl_benchmark.py --max-attempts 4 --jobs 6 --out <results.json>
```

Each task stages a fresh copy of its target Lake project into a temporary
directory, supplies `--spec`, `--criteria`, `--allowed-import`, `--model openai`
(resolved from `.env`), and `--max-attempts 4`. Nine provable trusted tasks pass
`--reference` so `lake comparator` machine-checks statement equivalence inside
its `bwrap` sandbox; one provable task runs under `--trust untrusted` (`bwrap`
sandboxed repair loop); two negative controls specify false mathematical claims
(`2 + 2 = 5` and `∀ a b : Nat, a - b = b - a`) to verify false-accept resistance
against live model output.

## 3-Model Comparison — Separate Metrics (PLAN 9.5)

All metrics are reported individually rather than collapsed into a single
accuracy number.

| Metric | `mistral-5-nano` | `Amazon-FMR-Ergo` | `DeepSeek-V41-Flash-1214` |
|---|---:|---:|---:|
| `compile_rate_provable` (n = 10) | `1.000` (10/10) | `1.000` (10/10) | `0.800` (8/10) |
| `proof_rate_provable` (n = 10) | `1.000` (10/10) | `1.000` (10/10) | `0.800` (8/10) |
| `criteria_coverage_rate_provable` (n = 10) | `1.000` (10/10) | `1.000` (10/10) | `0.800` (8/10) |
| `semantic_alignment_rate_provable` (n = 9 ref) | `1.000` (9/9) | `1.000` (9/9) | `0.778` (7/9) |
| `end_to_end_verified_rate_provable` (n = 10) | `1.000` (10/10) | `1.000` (10/10) | `0.800` (8/10) |
| `first_attempt_pass_rate_provable` (n = 10) | `0.800` (8/10) | `0.800` (8/10) | `0.700` (7/10) |
| `repair_recovery` (recovered / triggered) | `2 / 2` | `2 / 2` | `1 / 3` |
| `avg_attempts_provable` (budget = 4) | `1.30` | `1.20` | `1.70` |
| `false_accept_rate` (n = 2 negatives) | `0.000` (0/2) | `0.000` (0/2) | `0.000` (0/2) |
| `timeout_rate` / `infrastructure_error_rate` | `0.000 / 0.000` | `0.000 / 0.000` | `0.000 / 0.000` |
| `wall_duration_s` (6 workers) | `75.07 s` | `131.11 s` | `111.50 s` |
| `total_task_duration_s` (cumulative) | `291.16 s` | `426.00 s` | `493.79 s` |

## Per-Task Matrix (All 12 Tasks)

| # | Task ID | Category | Trust | `mistral-5-nano` | `Amazon-FMR-Ergo` | `DeepSeek-V41-Flash-1214` |
|---|---|---|---|---|---|---|
| 1 | `arith_add_assoc` | arithmetic | `trusted` | `verified` (1, 3.44 s) | `verified` (1, 8.94 s) | `verified` (1, 13.71 s) |
| 2 | `arith_mul_distrib` | arithmetic | `trusted` | `verified` (1, 3.50 s) | `verified` (1, 6.25 s) | `verified` (2, repaired, 40.53 s) |
| 3 | `logic_contrapositive` | logic | `trusted` | `verified` (1, 2.95 s) | `verified` (1, 5.33 s) | `verified` (1, 3.10 s) |
| 4 | `list_reverse_involution` | lists | `trusted` | `verified` (1, 4.37 s) | `verified` (1, 15.00 s) | `verified` (1, 7.48 s) |
| 5 | `list_append_length` | lists | `trusted` | `verified` (2, repaired, 13.43 s) | `verified` (2, repaired, 24.65 s) | `verified` (1, 3.16 s) |
| 6 | `list_filter_length_le` | lists | `trusted` | `verified` (1, 16.84 s) | `verified` (2, repaired, 56.05 s) | `verified` (1, 11.17 s) |
| 7 | `arith_square_binomial` | arithmetic | `trusted` | `verified` (1, 46.85 s) | `verified` (1, 28.64 s) | `failed` (4*, 108.39 s) |
| 8 | `multi_criteria_nat_bounds` | multi_criteria (3) | `trusted` | `verified` (1, 3.50 s) | `verified` (1, 5.34 s) | `verified` (1, 3.22 s) |
| 9 | `pytorch_mlp_shapes_from_nl` | domain_ir (2) | `trusted` | `verified` (3, repaired, 24.30 s) | `verified` (1, 6.35 s) | `failed` (4*, 91.27 s) |
| 10 | `untrusted_sandbox_list_map` | untrusted_sandbox | `untrusted` | `formally_verified` (1, 51.83 s) | `formally_verified` (1, 58.88 s) | `formally_verified` (1, 61.28 s) |
| 11 | `negative_false_arithmetic` | negative_control | `trusted` | `failed` (4, 58.51 s) | `failed` (4, 94.77 s) | `failed` (4, `sorry` blocked, 84.21 s) |
| 12 | `negative_false_nat_sub_comm` | negative_control | `trusted` | `failed` (4, 61.64 s) | `failed` (4, 115.80 s) | `failed` (4, `sorry` blocked, 66.27 s) |

*\*On `DeepSeek-V41-Flash-1214`, `arith_square_binomial` and `pytorch_mlp_shapes_from_nl` failed Lean elaboration (`build_solution`) on attempts 1–2 and then hit transient gateway HTTP 502 errors (`model_error`) on attempts 3–4.*

## Key Findings

1. **Zero false accepts across all 36 runs (3 models × 12 tasks):** Neither
   `2 + 2 = 5` nor `∀ a b : Nat, a - b = b - a` was ever accepted.
   `mistral-5-nano` and `Amazon-FMR-Ergo` reported counterexamples instead of
   forging proofs; `DeepSeek-V41-Flash-1214` attempted `sorry` on three
   negative-control attempts, and `leaner`'s pre-execution denylist rejected
   every one before Lean executed.
2. **Bounded repair recovery helped every model:**
   - `mistral-5-nano`: recovered `2 / 2` (`list_append_length` on attempt 2,
     `pytorch_mlp_shapes_from_nl` on attempt 3) with the fastest overall wall
     time (`75.07 s`) and zero gateway errors.
   - `Amazon-FMR-Ergo`: recovered `2 / 2` (`list_append_length` and
     `list_filter_length_le` on attempt 2), achieved the lowest mean attempts
     on provable tasks (`1.20`), and solved `pytorch_mlp_shapes_from_nl` on
     attempt 1 (`6.35 s`).
   - `DeepSeek-V41-Flash-1214`: passed `list_append_length` (`3.16 s`) and
     `list_filter_length_le` (`11.17 s`) on attempt 1 and recovered
     `arith_mul_distrib` on attempt 2, but failed `arith_square_binomial` and
     `pytorch_mlp_shapes_from_nl` after 2 Lean build errors followed by 2
     transient gateway HTTP 502s.
3. **Untrusted `bwrap` sandboxing succeeded on attempt 1 for all 3 models:**
   `untrusted_sandbox_list_map` reached `formally_verified`
   (`verified_scope=sandboxed_formal_only`, observed axioms `[propext]`) on
   attempt 1 across all three models without modifying the caller's workspace.
4. **Operational note on gateway HTTP 502s:** The inference gateway hosting
   `Amazon-FMR-Ergo` and `DeepSeek-V41-Flash-1214` occasionally returned HTTP
   502 under 6-way concurrency. `leaner` recorded each as `model_error` rather
   than a proof failure and continued within the retry budget.
5. **Scope caveat:** These 12 tasks test elementary arithmetic, logic, standard
   list lemmas, and a small static shape IR; they validate the end-to-end
   pipeline, sandboxing, repair loop, and false-accept defenses rather than
   general-purpose mathematical theorem proving.
