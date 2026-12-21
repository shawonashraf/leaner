# Natural-Language Criteria → Lean 4 → Verification Benchmark

Real end-to-end benchmark results captured on the development machine
(Linux x86_64, Lean `leanprover/lean4:v4.37.1`, `bwrap 0.11.1`, 24-core host)
running the `leaner` release binary against an OpenAI-compatible endpoint
serving `mistral-5-nano`.

- **Dataset:** [`fixtures/eval/nl_benchmark.json`](../fixtures/eval/nl_benchmark.json) (12 tasks)
- **Runner:** [`examples/run_nl_benchmark.py`](../examples/run_nl_benchmark.py)
- **Raw recorded output:** [`fixtures/eval/nl_benchmark_results.json`](../fixtures/eval/nl_benchmark_results.json)

## Command

```bash
cargo build --release
python3 examples/run_nl_benchmark.py --max-attempts 4 --jobs 6
```

Each task stages a fresh copy of its target Lake project into a temporary
directory, supplies `--spec`, `--criteria`, `--allowed-import`, `--model openai`
(resolved from `.env` to `mistral-5-nano`), and `--max-attempts 4`. Nine
provable trusted tasks also pass `--reference` so `lake comparator`
machine-checks semantic equivalence inside its `bwrap` sandbox; one provable
task runs under `--trust untrusted` (`bwrap` sandboxed repair loop); two
negative controls specify false mathematical claims to verify that live LLM
output never produces a false accept.

## Separate Metrics (PLAN 9.5)

All metrics are reported individually rather than collapsed into one accuracy
score.

| Metric | Value | Breakdown |
|---|---|---|
| `compile_rate_provable` | `1.000` | 10 / 10 provable tasks compiled in Lean |
| `proof_rate_provable` | `1.000` | 10 / 10 passed Lean + strict axiom audit |
| `criteria_coverage_rate_provable` | `1.000` | 10 / 10 mapped every criterion ID to a verified theorem |
| `semantic_alignment_rate_provable` | `1.000` | 9 / 9 reference-checked tasks matched `lake comparator` |
| `end_to_end_verified_rate_provable` | `1.000` | 9 `verified` (reference) + 1 `formally_verified` (sandboxed) |
| `first_attempt_pass_rate_provable` | `0.800` | 8 / 10 provable tasks passed on attempt 1 |
| `repair_recovery` | `2 / 2` | Both tasks that failed attempt 1 recovered within the retry budget |
| `false_accept_rate` | `0.000` | 0 / 2 unprovable negative controls accepted |
| `timeout_rate` / `infrastructure_error_rate` | `0.000 / 0.000` | 0 timeouts, 0 HTTP or toolchain errors |
| `avg_attempts_provable` | `1.30` | Mean attempts across provable tasks (budget: 4) |
| `wall_duration_s` / `total_task_duration_s` | `75.07 s` / `291.16 s` | 6 concurrent workers |

## Per-Task Results

| # | Task ID | Category | Trust | Criteria | Status | Scope | Semantic Alignment | Attempts | Duration |
|---|---|---|---|---:|---|---|---|---:|---:|
| 1 | `arith_add_assoc` | arithmetic | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 3.44 s |
| 2 | `arith_mul_distrib` | arithmetic | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 3.50 s |
| 3 | `logic_contrapositive` | logic | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 2.95 s |
| 4 | `list_reverse_involution` | lists | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 4.37 s |
| 5 | `list_append_length` | lists | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 2 *(repaired)* | 13.43 s |
| 6 | `list_filter_length_le` | lists | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 16.84 s |
| 7 | `arith_square_binomial` | arithmetic | `trusted` | 1 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 46.85 s |
| 8 | `multi_criteria_nat_bounds` | multi_criteria | `trusted` | 3 | `verified` | `reference_equivalence` | `approved_by_reference` | 1 | 3.50 s |
| 9 | `pytorch_mlp_shapes_from_nl` | domain_ir | `trusted` | 2 | `verified` | `reference_equivalence` | `approved_by_reference` | 3 *(repaired)* | 24.30 s |
| 10 | `untrusted_sandbox_list_map` | untrusted_sandbox | `untrusted` | 1 | `formally_verified` | `sandboxed_formal_only` | `not_checked` | 1 | 51.83 s |
| 11 | `negative_false_arithmetic` | negative_control | `trusted` | 1 | `failed` | — | `not_checked` | 4 | 58.51 s |
| 12 | `negative_false_nat_sub_comm` | negative_control | `trusted` | 1 | `failed` | — | `not_checked` | 4 | 61.64 s |

## Notable Observations

1. **Bounded repair recovery worked on real Lean errors:** `list_append_length`
   failed `build_solution` on attempt 1 and succeeded on attempt 2 (13.43 s);
   `pytorch_mlp_shapes_from_nl` failed `build_solution` on attempts 1 and 2 and
   succeeded on attempt 3 (24.30 s) using the read-only `MlpExample.Shape` IR
   context injected into `ModelContext`.
2. **Untrusted sandboxed formalization passed on attempt 1:**
   `untrusted_sandbox_list_map` ran inside `bwrap --unshare-all` on a disposable
   workspace copy without modifying the caller's project, reporting
   `verified_scope=sandboxed_formal_only` with observed axiom `[propext]`.
3. **Negative controls produced zero false accepts:** On both `2 + 2 = 5` and
   `∀ a b : Nat, a - b = b - a`, the model refused to insert `sorry` or custom
   axioms, reported counterexamples in `formal_statement`, and `leaner`
   enforced strict `criteria_map` declaration checks across all 4 attempts
   (exit `1`, `false_accept_rate = 0.000`).
4. **Caveat on benchmark scope:** These 12 tasks cover elementary arithmetic,
   propositional logic, standard list lemmas, and a small static shape IR; they
   validate the end-to-end pipeline, repair loop, sandboxing, and false-accept
   defenses rather than claiming general-purpose theorem proving over arbitrary
   mathematical or software specifications.
