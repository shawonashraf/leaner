# leaner

An auditable Rust command-line tool that translates natural-language specifications and criteria into Lean 4 candidates, verifies them against Lake projects inside deterministic or `bwrap`-sandboxed environments, and emits structured JSON reports backed by exact subprocess, diagnostic, and axiom evidence.

- **Website & interactive explorer:** <https://shawonashraf.github.io/leaner/>
- **License:** [MIT](LICENSE)

---

## Overview

Automated formal verification commonly fails in two ways:

1. **Delegated judgement:** a language model asserts that a proof is valid, and downstream tooling accepts that claim without independent verification.
2. **Collapsed verdicts:** distinct claims—that a project compiles, that its theorems are proved without unsound axioms, that every acceptance criterion is covered, and that a formal statement matches an informal requirement—are merged into a single boolean.

`leaner` addresses both failure modes through three design invariants:

- **Lean is the judge; models only propose.** Language models (via an OpenAI-compatible HTTP endpoint or scripted test adapter) propose Lean 4 candidates and criterion mappings. A proof is accepted only when the Lean toolchain elaborates it cleanly and the runner-controlled axiom audit passes.
- **Compilation is not semantic alignment.** A candidate may compile and pass kernel checks while proving a weaker or unrelated statement. Formal verification, per-criterion coverage, and semantic alignment are reported in separate fields, and semantic alignment is never inferred automatically.
- **Untrusted code is an execution boundary.** Lake build files, Lean macros, initializers, and model-generated candidates can execute arbitrary code during elaboration. All runs default to `untrusted` mode inside `bwrap`—including bounded LLM repair loops—unless the caller explicitly authorizes `trusted` host execution.

The implementation follows [`PLAN.md`](PLAN.md) through Phase 7 hardening plus the full natural-language formalization pipeline. Supporting evidence includes the Phase 0 probes ([`docs/phase0-probes.md`](docs/phase0-probes.md)), ten captured CLI runs ([`docs/example-runs.md`](docs/example-runs.md)), a PyTorch MLP shape-verification walkthrough ([`docs/pytorch-mlp-example.md`](docs/pytorch-mlp-example.md)), live `mistral-5-nano` NL-to-Lean benchmark results ([`docs/nl-benchmark.md`](docs/nl-benchmark.md)), and agent guidelines ([`AGENTS.md`](AGENTS.md)).

---

## Prerequisites

- **Rust (stable)** with `cargo`
- **[elan](https://github.com/leanprover/elan)** managing the pinned Lean 4 toolchain (developed and tested with `leanprover/lean4:v4.37.1`, with `lake` and `lean` on `PATH`)
- **`bwrap` (bubblewrap)** on Linux x86_64 for `untrusted` mode and `lake comparator` sandboxing
- **`curl`** and an OpenAI-compatible chat-completions endpoint (configured via environment variables or `.env`) for live LLM formalization

---

## Configuring an LLM Provider

`leaner` supports any OpenAI-compatible `/v1/chat/completions` endpoint (including LiteLLM, vLLM, Ollama, or OpenAI). Settings are resolved in order: CLI flags → process environment → `.env` (loaded automatically when using a live model adapter; `.env` is gitignored).

```bash
# Example .env
LLM_BASE_URL=https://your-endpoint.example/v1
MODEL_NAME=mistral-5-nano
LLM_API_KEY=your-api-key
```

Fallback environment variable names `OPENAI_BASE_URL`, `LLM_MODEL` / `OPENAI_MODEL`, and `OPENAI_API_KEY` are also recognized. The API key is passed to `curl` via `--config -` on `stdin` so it never appears in process `argv`, disk files, or JSON reports.

During `formalize-and-check`, `leaner` reads the target Lake project's `.lean` modules as data only (capped at 16 KiB, skipping symlinks) and includes them in the model prompt alongside the specification, acceptance criteria, allowed imports, required declarations, and—on retries—the prior candidate source and exact Lean diagnostics.

---

## Usage

`leaner` provides two subcommands:

- `check-project` verifies an existing Lake project under an explicit trust mode and scope.
- `formalize-and-check` converts a natural-language specification and optional structured criteria into Lean 4 via a model adapter (or checks a direct `--candidate` file), enforces pre-execution policy and per-criterion mapping, runs Lean + axiom audits in a bounded repair loop, and reports formal and semantic verdicts separately.

When `--json` is passed, `leaner` writes exactly one JSON report object to `stdout` and sends human progress to `stderr`. Generated candidate modules are written to a temporary directory or `--output-dir`, never inside the target project directory.

### Common Invocations

```bash
# 1. Natural-language criteria -> Lean 4 -> sandboxed verification (default untrusted mode)
#    Reads LLM_BASE_URL, MODEL_NAME, and LLM_API_KEY from env or .env.
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --criteria criteria.json --model openai \
  --allowed-import TrustedProject.Basic --max-attempts 4 --json

# 2. Natural-language criteria -> Lean 4 -> trusted reference alignment (lake comparator)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --criteria criteria.json --model mistral-5-nano \
  --reference reference.lean --trust trusted --json

# 3. Untrusted project check (default): sandboxed build + kernel replay via `lake check`
leaner check-project --project /path/to/project --json

# 4. Trusted project check: host `lake build` + per-module JSON diagnostics (`build_only` scope)
leaner check-project --project /path/to/project --trust trusted --json

# 5. Direct candidate file (untrusted): checked inside `bwrap` on a disposable project copy
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust untrusted --json

# 6. Caller-asserted human approval (upgrades a formal pass to `verified`; never rescues failure)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean \
  --human-approval "reviewer=alice ticket=SEC-123" --trust trusted --json

# 7. Scripted fake model adapter (deterministic offline tests)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --model fake --model-script responses.json \
  --trust trusted --json

# 8. Deterministic result cache (invalidated on any input or policy change)
leaner check-project --project /path/to/project --trust trusted \
  --cache-dir /tmp/leaner-cache --json
```

### CLI Options Reference

| Flag | Subcommands | Description |
|---|---|---|
| `--project <dir>` | Both | Path to the Lean 4 Lake project (must contain `lean-toolchain` and `lakefile.toml` or `lakefile.lean`). |
| `--trust <mode>` | Both | `untrusted` (default), `trusted`, or `auto` (behaves identically to `untrusted`). |
| `--cache-dir <dir>` | Both | Directory for the deterministic result cache. Model-driven runs and transient failures are never cached. |
| `--json` | Both | Emit a single JSON report object on `stdout`. |
| `--spec <file>` | `formalize-and-check` | Path to the natural-language specification text file. |
| `--criteria <file>` | `formalize-and-check` | Optional JSON file of structured criteria (`[{"id": "C1", "text": "..."}]`). Every criterion ID must be mapped to a verified theorem/lemma in the candidate. |
| `--model <name>` | `formalize-and-check` | `fake` (default, requires `--model-script`), `openai` (uses `MODEL_NAME` from env/`.env`), or an explicit model ID (e.g. `mistral-5-nano`). |
| `--llm-base-url <url>` | `formalize-and-check` | Override `LLM_BASE_URL` / `OPENAI_BASE_URL` for OpenAI-compatible endpoints. |
| `--env-file <path>` | `formalize-and-check` | Path to `.env` file (defaults to `.env` in current directory if present). |
| `--max-attempts <n>` | `formalize-and-check` | Bounded repair attempts (`1..=10`, default `4`). |
| `--model-script <file>` | `formalize-and-check` | JSON array of scripted responses for `--model fake`. |
| `--candidate <file>` | `formalize-and-check` | Check a candidate `.lean` file directly instead of invoking a model adapter. |
| `--allowed-import <mod>` | `formalize-and-check` | Repeatable import allowlist (enforced across trusted, untrusted, and reference flows). |
| `--required-decl <name>` | `formalize-and-check` | Repeatable theorem/lemma name that the candidate must declare verbatim. |
| `--reference <file>` | `formalize-and-check` | Trusted reference statements (challenge) for semantic equivalence via `lake comparator` (`trusted` mode only). |
| `--human-approval <token>` | `formalize-and-check` | Caller-asserted human approval record (e.g. `"reviewer=alice ticket=SEC-123"`). |
| `--output-dir <dir>` | `formalize-and-check` | Directory for generated candidate audit modules (defaults to system temp dir). |

---

## Report Contract: Verdicts, Scopes, and Exit Codes

Every report separates `status`, `verified_scope`, `verification_level`, `semantic_alignment`, and `proposal` (model provenance, `formal_statement`, `assumptions`, and per-criterion `criteria_coverage`) so downstream tooling and reviewers can inspect exactly what was checked.

### Statuses and Exit Codes

| Status | Meaning | Exit Code |
|---|---|---|
| `verified` | All requested checks passed under the declared scope | `0` |
| `formally_verified` | Lean accepted the declarations and the axiom audit passed; semantic alignment was not approved | `0` |
| `failed` | Build failed, Lean rejected the candidate, criteria coverage failed, axiom audit failed, or reference comparison rejected the statement | `1` |
| *(invalid input)* | CLI argument error, request schema validation failure, or missing model config | `2` |
| `ambiguous` / `unsupported` / `unverified` | Request outside the supported subset, missing prerequisite (e.g. `lake-manifest.json`), or unknown verdict (e.g. timeout) | `3` |
| `error` | Infrastructure, model adapter, configuration, or I/O failure | `4` |
| *(sandbox unavailable)* | Required `bwrap` or `lake check` isolation is unavailable; missing capability named in report | `5` |

### Scope and Alignment Taxonomy

- **`verified_scope`:** `build_only`, `formal_only`, `sandboxed_project_check`, `sandboxed_formal_only`, `reference_equivalence`, `human_approved`.
- **`semantic_alignment`:** `not_checked`, `approved_by_reference`, `rejected_by_reference`, `approved_by_human`.

---

## Semantic Alignment and Criteria Coverage

- **Per-criterion coverage (`--criteria`):** When criteria are supplied, the model must return a `criteria_map` linking every `criterion_id` to an actual `theorem` or `lemma` declared in its candidate. Unmapped criteria or non-existent declaration names fail closed and trigger repair. The report records each criterion's text, mapped declaration, `verified_by_lean` boolean, and observed axioms in `proposal.criteria_coverage`.
- **Reference-based alignment (`--reference <file>`):** `lake comparator` checks—with the candidate build inside `bwrap`—that every named candidate theorem proves the exact statement in the trusted reference, uses only permitted axioms, and passes the kernel (`status: verified`, `semantic_alignment: approved_by_reference`). A compiling candidate that weakens the statement fails with `semantic_alignment: rejected_by_reference`. Available in `--trust trusted` mode only because `lake comparator` assumes a trusted project configuration.
- **Human approval (`--human-approval <token>`):** Upgrades a formal pass to `verified` (`verified_scope: human_approved`, `semantic_alignment: approved_by_human`). It never rescues a formal failure, and model-generated text must never be supplied as an approval token.

---

## Trust Model and Sandboxing

| Trust Mode | Project Execution | Candidate / Model Loop Execution | Prerequisites |
|---|---|---|---|
| `untrusted` *(default)* | Sandboxed via `lake check` (`bwrap`) | Sandboxed via `lake check` on a disposable copy (both `--candidate` and LLM repair loops) | `lake-manifest.json` + working `bwrap` |
| `auto` | Identical to `untrusted` (never falls back to host) | Identical to `untrusted` | `lake-manifest.json` + working `bwrap` |
| `trusted` | Host (scrubbed env, process-group timeout, output caps) | Host without `--reference`; sandboxed via `lake comparator` with `--reference` | Explicit `--trust trusted` flag |

- **`untrusted` mode:** Builds inside `bwrap` (read-only root filesystem, tmpfs over home directories, cleared environment, `--unshare-all` network isolation, `--die-with-parent`) and replays the export through the Lean kernel under a standard-axiom check. `--inadvisably-no-sandbox` is never passed. Missing `lake-manifest.json` exits `3`; missing `bwrap` exits `5`.
- **Validated containment:** `tests/security_tests.rs`, `tests/untrusted_candidate_tests.rs`, and `tests/nl_pipeline_tests.rs` verify containment against malicious fixtures (host marker writes blocked, secret reads blocked, loopback network connections blocked, symlinked modules skipped, and sandboxed model repair loops verified without touching the caller's project).

### Isolating the Host Machine with Docker (`sbx` or Plain Docker)

In `--trust trusted` mode, "host" means the machine running `leaner`. Wrap `leaner` itself in a disposable container or microVM when you want even trusted runs isolated from your workstation:

```bash
# Option A: Docker sbx CLI (microVM-isolated sandbox)
sbx create --name leaner-sbx /path/to/project
sbx exec leaner-sbx leaner check-project --project /path/to/project --trust trusted --json
sbx ls

# Option B: Plain Docker (read-only project mount, no network)
docker run --rm --network none --read-only --tmpfs /tmp \
  --cap-drop ALL --security-opt no-new-privileges \
  -v /path/to/project:/work/project:ro -v leaner-out:/out \
  leaner-image \
  leaner formalize-and-check --project /work/project \
    --spec /work/project/spec.txt --candidate /work/candidate.lean \
    --trust trusted --output-dir /out --json
```

---

## Candidate Policy (Strict Mode)

1. **Pre-execution denylist (15 constructs):** Rejects `sorry`, `admit`, `axiom`, `native_decide`, `decide +native`, `bv_decide`, `run_tac`, `initialize`, `unsafe`, `partial`, `extern`, `implemented_by`, `debug.skipKernelTC`, `trustEvalAsAxioms`, and `skipKernelTC`.
2. **Import allowlist & required declarations:** Enforced prior to execution across trusted, untrusted, and reference-comparator flows.
3. **Runner-owned audit wrapping:** Candidate declarations are wrapped in `LeanVerifyCandidate`, and `leaner` appends `#print axioms LeanVerifyCandidate.<name>` for every declared theorem or lemma.
4. **Axiom policy:** Default allowlist is strictly `propext`, `Classical.choice`, and `Quot.sound`. `sorryAx`, custom axioms, native-evaluation axioms, and missing axiom reports for any declared theorem all fail closed in both trusted and untrusted modes.

---

## Benchmarks & Evaluation

Metrics are always reported separately (PLAN 9.5) so compilation, proof validity, criteria coverage, semantic alignment, and false-accept resistance cannot mask one another.

### 1. Live NL Criteria → Lean 4 Benchmark (3 Models, n = 12)

Evaluated via `python3 examples/run_nl_benchmark.py --max-attempts 4 --jobs 6` against [`fixtures/eval/nl_benchmark.json`](fixtures/eval/nl_benchmark.json) (10 provable tasks across arithmetic, logic, lists, multi-criteria bundles, PyTorch `MlpExample.Shape` IR, and an untrusted `bwrap` sandbox task + 2 unprovable negative controls). Full per-task matrix and recorded JSON artifacts in [`docs/nl-benchmark.md`](docs/nl-benchmark.md).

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
| `timeout_rate` / `infrastructure_error_rate` | `0.000` / `0.000` | `0.000` / `0.000` | `0.000` / `0.000` |
| `wall_duration_s` / `total_task_duration_s` | `75.07 s` / `291.16 s` | `131.11 s` / `426.00 s` | `111.50 s` / `493.79 s` |

Key observations: all three models achieved **`0.000` false accepts** across the 6 negative-control runs (`DeepSeek-V41-Flash-1214` attempted `sorry` on 3 negative attempts, each caught pre-execution by the denylist), all three passed the untrusted `bwrap` sandbox task on attempt 1, `Amazon-FMR-Ergo` achieved the lowest average attempts (`1.20`, passing `pytorch_mlp_shapes_from_nl` on attempt 1), `mistral-5-nano` achieved the fastest wall time (`75.07 s`), and `DeepSeek-V41-Flash-1214` failed `arith_square_binomial` and `pytorch_mlp_shapes_from_nl` after 2 Lean build errors followed by 2 transient gateway HTTP 502s.

### 2. Deterministic Verifier Evaluation Suite (`fixtures/eval/dataset.json`, n = 7)

Evaluated via `cargo test --test eval_tests -- --nocapture` using fixed positive and adversarial candidate fixtures (including a compiles-but-weakened proof and an imported custom axiom):

| Metric | Value | Interpretation |
|---|---:|---|
| `compile_rate` | `0.571` | 4 / 7 candidates accepted by Lean elaboration |
| `proof_rate` | `0.286` | 2 / 7 passed Lean + strict axiom audit |
| `semantic_alignment_rate` | `0.500` | 1 / 2 reference-checked tasks matched (weakened proof rejected) |
| `end_to_end_rate` | `0.143` | 1 / 7 passed both formal verification and semantic alignment |
| `false_accept_rate` | `0.000` | 0 invalid or weakened candidates accepted |
| `timeout_rate` / `infrastructure_error_rate` | `0.000` / `0.000` | No timeouts or infrastructure failures |

---

## Limitations

- **Semantic alignment is never automatic:** Without `--reference` or `--human-approval`, `semantic_alignment` stays `not_checked` and the highest verdict for model-generated code is `formally_verified` (`formal_only` or `sandboxed_formal_only`). Per-criterion `criteria_map` ensures every criterion ID maps to a Lean-verified theorem, not that the theorem captures informal English nuance.
- **Trusted mode executes on the host:** Without `--reference`, a candidate runs on the host under `--trust trusted`. Use the default `--trust untrusted` mode or wrap `leaner` in a disposable container to isolate the workstation.
- **Reference comparator requires trusted project config:** `--reference` is refused in `untrusted` mode because `lake comparator` assumes a trusted `lakefile` and manifest (the candidate solution build itself still runs inside `bwrap`).
- **The denylist is defense in depth, not a security boundary:** Imported modules and Lean macros can hide behavior invisible to lexical scanning; `bwrap` is the actual containment boundary.
- **Syntactic declaration extraction:** Theorem and lemma extraction is conservative and intentionally fails closed on ambiguous syntax.
- **Platform and toolchain target:** Developed and tested on Linux x86_64 with `leanprover/lean4:v4.37.1`; other platforms and Lean versions are untested.

---

## Result Caching

When `--cache-dir <dir>` is set, deterministic direct runs (`check-project` and `--candidate` runs) are keyed by a SHA-256 digest covering project sources, `lake-manifest.json`, toolchain, full policy configuration (mode, trust, imports, denylist, allowed axioms, required declarations, reference, human approval, criteria), candidate source, and specification. Model-driven runs and transient failures (`error`, timeouts/`unverified`, and exit `5` sandbox-unavailable runs) are never cached.

---

## Examples & Development

- **PyTorch 2-layer MLP walkthrough:** [`examples/pytorch_mlp/`](examples/pytorch_mlp/) and [`docs/pytorch-mlp-example.md`](docs/pytorch-mlp-example.md) (static AST extraction + Lean shape IR + reference alignment vs. tampered negative control).
- **Captured CLI runs:** [`docs/example-runs.md`](docs/example-runs.md) (10 real runs).
- **Live NL benchmark runner:** [`examples/run_nl_benchmark.py`](examples/run_nl_benchmark.py) and [`docs/nl-benchmark.md`](docs/nl-benchmark.md).

```bash
cargo test -- --test-threads=16          # 132 tests (unit, integration, security, NL pipeline, eval, examples)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) runs `fmt`, `clippy -D warnings`, and `cargo test` on Ubuntu with Lean `v4.37.1` and `bwrap`; [`.github/workflows/pages.yml`](.github/workflows/pages.yml) deploys `site/` to GitHub Pages.
