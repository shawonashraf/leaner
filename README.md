# leaner

An auditable Rust command-line verifier for Lean 4 Lake projects and model-proposed candidates. Every verdict is emitted as a structured JSON report accompanied by the exact subprocess, diagnostic, and axiom evidence supporting it.

- **Website & interactive explorer:** <https://shawonashraf.github.io/leaner/>
- **License:** [MIT](LICENSE)

---

## Overview

Automated formal verification commonly fails in two ways:

1. **Delegated judgement:** a language model asserts that a proof is valid, and downstream tooling accepts that claim without independent verification.
2. **Collapsed verdicts:** distinct claims—that a project compiles, that its theorems are proved without unsound axioms, and that a formal statement matches an informal requirement—are merged into a single boolean.

`leaner` addresses both failure modes through three design invariants:

- **Lean is the judge; models only propose.** A proof is accepted only when the Lean toolchain elaborates it cleanly and the runner-controlled axiom audit passes. Language models are restricted to proposing candidate code.
- **Compilation is not semantic alignment.** A candidate may compile and pass kernel checks while proving a weaker or unrelated statement. Formal verification and natural-language conformance are therefore recorded in separate report fields, and semantic alignment is never inferred automatically.
- **Untrusted code is an execution boundary.** Lake build files, Lean macros, initializers, and generated candidates can execute arbitrary code during elaboration. All projects and candidates default to `untrusted` mode and are never elaborated on the host unless the caller explicitly selects `trusted` mode.

The implementation follows [`PLAN.md`](PLAN.md) across test-first phases (Phase 0 probes through Phase 7 hardening). Supporting documentation includes the Phase 0 toolchain and sandbox probes ([`docs/phase0-probes.md`](docs/phase0-probes.md)), ten captured CLI runs ([`docs/example-runs.md`](docs/example-runs.md)), a static PyTorch MLP shape-verification walkthrough ([`docs/pytorch-mlp-example.md`](docs/pytorch-mlp-example.md)), and repository agent guidelines ([`AGENTS.md`](AGENTS.md)).

---

## Prerequisites

- **Rust (stable)** with `cargo`
- **[elan](https://github.com/leanprover/elan)** managing the pinned Lean 4 toolchain (developed and tested with `leanprover/lean4:v4.37.1`, with `lake` and `lean` on `PATH`)
- **`bwrap` (bubblewrap)** on Linux x86_64 for `untrusted` mode and `lake comparator` sandboxing

---

## Usage

`leaner` provides two subcommands:

- `check-project` verifies an existing Lake project under an explicit trust mode and scope.
- `formalize-and-check` evaluates candidate Lean code—supplied via `--candidate` or proposed by a model adapter—using deterministic checks and reports formal and semantic verdicts separately.

When `--json` is passed, `leaner` writes exactly one JSON report object to `stdout` and sends progress messages to `stderr`. Generated candidate modules are written to a temporary directory or `--output-dir`, never inside the target project directory.

### Common Invocations

```bash
# 1. Untrusted project (default): sandboxed build + kernel replay via `lake check`
#    Requires a pre-existing `lake-manifest.json` and working `bwrap`.
leaner check-project --project /path/to/project --json

# 2. Trusted project: host `lake build` + per-module JSON diagnostics (`build_only` scope)
leaner check-project --project /path/to/project --trust trusted --json

# 3. Direct candidate check (trusted project): denylist + elaboration + runner-owned axiom audit
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust trusted --json

# 4. Untrusted candidate check: executed only inside `bwrap` on a disposable copy of the project
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust untrusted --json

# 5. Semantic alignment against a trusted reference (`lake comparator`; candidate build sandboxed)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate solution.lean --reference reference.lean \
  --trust trusted --json

# 6. Caller-asserted human approval (upgrades a formal pass to `verified`; never rescues a failure)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean \
  --human-approval "reviewer=alice ticket=SEC-123" --trust trusted --json

# 7. Bounded model repair loop with the scripted fake adapter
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
| `--criteria <file>` | `formalize-and-check` | Optional JSON file containing structured acceptance criteria (`[{"id": ..., "text": ...}]`). |
| `--candidate <file>` | `formalize-and-check` | Check a candidate `.lean` file directly instead of invoking a model adapter. |
| `--model <name>` | `formalize-and-check` | Model adapter name (default: `fake`). |
| `--model-script <file>` | `formalize-and-check` | JSON array of scripted responses for `--model fake`. |
| `--allowed-import <mod>` | `formalize-and-check` | Repeatable import whitelist. If omitted, imports are unrestricted; configure explicitly in strict deployments. |
| `--reference <file>` | `formalize-and-check` | Trusted reference statements (challenge) for semantic equivalence checking via `lake comparator` (`trusted` mode only). |
| `--human-approval <token>` | `formalize-and-check` | Caller-asserted human approval record (e.g. `"reviewer=alice ticket=SEC-123"`). |
| `--output-dir <dir>` | `formalize-and-check` | Directory for generated candidate audit modules (defaults to the system temporary directory). |

Run `leaner <subcommand> --help` for the complete CLI help text.

---

## Report Contract: Verdicts, Scopes, and Exit Codes

Every report separates `status`, `verified_scope`, `verification_level`, and `semantic_alignment` so downstream automation can inspect exactly what was checked.

### Statuses and Exit Codes

| Status | Meaning | Exit Code |
|---|---|---|
| `verified` | All requested checks passed under the declared scope | `0` |
| `formally_verified` | Lean accepted the declarations and the axiom audit passed; semantic alignment was not approved | `0` |
| `failed` | Build failed, Lean rejected the candidate, axiom audit failed, or reference comparison rejected the statement | `1` |
| *(invalid input)* | CLI argument error or request schema validation failure | `2` |
| `ambiguous` / `unsupported` / `unverified` | Request outside the supported subset, missing prerequisite (e.g. missing `lake-manifest.json`), or unknown verdict (e.g. timeout) | `3` |
| `error` | Infrastructure, model adapter, configuration, or I/O failure | `4` |
| *(sandbox unavailable)* | Required `bwrap` or `lake check` isolation is unavailable; named in the report | `5` |

### Scope and Alignment Taxonomy

- **`verified_scope`:** `build_only`, `formal_only`, `sandboxed_project_check`, `sandboxed_formal_only`, `reference_equivalence`, `human_approved`.
- **`semantic_alignment`:** `not_checked`, `approved_by_reference`, `rejected_by_reference`, `approved_by_human`.

A `build_only` pass never claims theorem-level verification, and a `formal_only` pass never claims natural-language conformance.

---

## Semantic Alignment

Two external mechanisms can upgrade a formal result to a semantic claim:

1. **Reference-based alignment (`--reference <file>`):** The caller supplies trusted reference theorem statements (the challenge). `lake comparator` verifies—with the candidate build running inside its `bwrap` sandbox—that every named candidate theorem proves the exact statement in the reference, uses only permitted axioms, and passes kernel checking. On acceptance, the report records `status: verified`, `verified_scope: reference_equivalence`, and `semantic_alignment: approved_by_reference`. A candidate that compiles but weakens the statement fails with `semantic_alignment: rejected_by_reference`. Two constraints apply: comparator equivalence proves agreement with the reference *as written*, not with informal intent, and this flow requires `--trust trusted` because `lake comparator` assumes a trusted project configuration.
2. **Human approval (`--human-approval <token>`):** Records a caller-asserted review decision (for example, `"reviewer=alice ticket=SEC-123"`) and upgrades `formally_verified` to `verified` (`verified_scope: human_approved`, `semantic_alignment: approved_by_human`). It never overrides a formal failure. `leaner` cannot validate the reviewer's judgement, and model-generated text must never be supplied as an approval token.

---

## Trust Model and Sandboxing

| Trust Mode | Project Execution | Candidate Execution | Prerequisites |
|---|---|---|---|
| `untrusted` *(default)* | Sandboxed via `lake check` (`bwrap`) | Sandboxed via `lake check` on a disposable copy | `lake-manifest.json` + working `bwrap` |
| `auto` | Identical to `untrusted` (never falls back to host) | Identical to `untrusted` | `lake-manifest.json` + working `bwrap` |
| `trusted` | Host (scrubbed env, process-group timeout, output caps) | Host without `--reference`; sandboxed via `lake comparator` with `--reference` | Explicit `--trust trusted` flag |

- **`untrusted` mode:** Project code is never built or elaborated on the host. `lake check` builds inside a `bwrap` sandbox (read-only root filesystem, tmpfs over home directories, cleared environment, `--unshare-all` network isolation, `--die-with-parent`) and replays the export through the Lean kernel under a standard-axiom check. The `--inadvisably-no-sandbox` flag is never passed. If `lake-manifest.json` or `bwrap` is unavailable, execution is refused (exit `3` or `5`).
- **`trusted` mode:** Explicitly authorizes host execution of project code. Subprocesses still run with a scrubbed environment (`PATH` and `HOME` only), isolated process groups, wall-clock timeouts that terminate the entire process group, and capped stdout/stderr capture.
- **Validated containment:** `tests/security_tests.rs` and `tests/untrusted_candidate_tests.rs` verify containment against malicious fixtures: an `initialize` block that writes a host marker under plain `lake build` writes nothing under `lake check`, a malicious `lakefile.lean` is never evaluated on the host, and two-sided probes confirm that secret reads and local network connections succeed on the host while failing inside the sandbox.

### Isolating the Host Machine with Docker (`sbx` or Plain Docker)

In `--trust trusted` mode, "host" means the machine executing `leaner`. To keep your workstation unaffected even during trusted runs, run `leaner` itself inside a disposable container or microVM.

**Option A: Docker `sbx` CLI (microVM-isolated sandbox)**

The commands below illustrate the workflow; verify exact flags against `sbx --help` and the [Docker Sandboxes CLI documentation](https://docs.docker.com/sandboxes-cli/):

```bash
# 1. Create an isolated sandbox around the project
sbx create --name leaner-sbx /path/to/project

# 2. Run leaner inside the sandbox (even --trust trusted remains contained)
sbx exec leaner-sbx leaner check-project \
  --project /path/to/project --trust trusted --json

# 3. Inspect sandboxes and remove when finished
sbx ls
```

**Option B: Plain Docker**

Using a disposable image containing Rust, elan, the pinned Lean toolchain, and `leaner`:

```bash
docker run --rm \
  --network none \
  --read-only \
  --tmpfs /tmp \
  --cap-drop ALL \
  --security-opt no-new-privileges \
  -v /path/to/project:/work/project:ro \
  -v leaner-out:/out \
  leaner-image \
  leaner formalize-and-check --project /work/project \
    --spec /work/project/spec.txt --candidate /work/candidate.lean \
    --trust trusted --output-dir /out --json
```

Mount the project read-only, direct reports and artifacts to a separate `--output-dir` volume, keep `--network none` (assuming dependencies are already resolved in `lake-manifest.json`), and never mount credentials, SSH keys, or the Docker socket. Where unprivileged user namespaces (`bwrap`) are unavailable inside a container, running `--trust trusted` inside a disposable container is safer than running directly on the host.

---

## Candidate Policy (Strict Mode)

Every candidate passes through static policy checks before Lean executes:

1. **Pre-execution denylist (15 constructs):** Rejects `sorry`, `admit`, `axiom`, `native_decide`, `decide +native`, `bv_decide`, `run_tac`, `initialize`, `unsafe`, `partial`, `extern`, `implemented_by`, `debug.skipKernelTC`, `trustEvalAsAxioms`, and `skipKernelTC`.
2. **Import allowlist:** When `--allowed-import` is configured, candidates importing any unlisted module are rejected prior to execution (applies to direct, untrusted, and reference-comparator flows).
3. **Runner-owned audit wrapping:** Candidate declarations are wrapped in the runner-owned `LeanVerifyCandidate` namespace, and `leaner` appends `#print axioms LeanVerifyCandidate.<name>` for every declared theorem or lemma. Models never control the audit commands.
4. **Axiom policy:** By default, only the three standard Lean axioms are permitted: `propext`, `Classical.choice`, and `Quot.sound`. Any occurrence of `sorryAx`, custom axioms, or native-evaluation axioms fails the check. Every declared theorem must produce an observed axiom report; missing reports fail closed in both trusted and untrusted modes.

---

## Result Caching

When `--cache-dir <dir>` is set, deterministic direct runs (`check-project` and `--candidate` runs) are keyed by a SHA-256 digest covering:

- Project source files (`lean-toolchain`, lakefile, and all discovered `.lean` modules)
- `lake-manifest.json`
- Toolchain identifier
- Full policy configuration (mode, trust, allowed imports, forbidden constructs, allowed axioms, required declarations, reference statement, human approval token, and criteria)
- Candidate source and specification text

Changing any input or policy field invalidates the cache entry. Model-driven runs and transient outcomes (`error`, timeouts/`unverified`, and sandbox-unavailable exit `5`) are never cached.

---

## Limitations

- **Trusted mode executes on the host:** Without `--reference`, a `--candidate` file runs on the host in `--trust trusted` mode. Use `--trust untrusted` or wrap `leaner` in a disposable container to protect the host.
- **Semantic alignment is never automatic:** Without `--reference` or `--human-approval`, `semantic_alignment` stays `not_checked` and the highest status for a candidate is `formally_verified` (`verified_scope: formal_only`).
- **The denylist is defense in depth, not a security boundary:** Imported modules and Lean macros can hide side effects that lexical scanning cannot detect. (Tests verify that a denylist-evading `#eval` file-write candidate is contained only by the `bwrap` sandbox.)
- **Untrusted mode scope:** Model-driven repair loops are not implemented in untrusted mode (pass `--candidate` instead), and `--reference` checks are refused in untrusted mode because `lake comparator` assumes a trusted project configuration.
- **Syntactic declaration extraction:** Theorem and lemma extraction is intentionally conservative and fails closed on ambiguous syntax.
- **Platform and toolchain target:** Developed and tested on Linux x86_64 with `leanprover/lean4:v4.37.1`; other platforms and Lean versions are untested.

---

## Evaluation Dataset

[`fixtures/eval/dataset.json`](fixtures/eval/dataset.json) pairs natural-language specifications with trusted reference statements, candidates, and expected formal and semantic labels. Running `cargo test --test eval_tests -- --nocapture` evaluates all 7 tasks through the real pipeline and reports the PLAN 9.5 metrics separately rather than collapsing them into a single accuracy score.

Observed on the pinned toolchain (`n = 7`):

| Metric | Value | Interpretation |
|---|---|---|
| `compile_rate` | `0.571` | Fraction of candidates accepted by Lean elaboration |
| `proof_rate` | `0.286` | Fraction passing formal verification (Lean + axiom audit) |
| `semantic_alignment_rate` | `0.500` | Fraction of reference-checked tasks matching the reference statement |
| `end_to_end_rate` | `0.143` | Fraction passing both formal verification and semantic alignment |
| `false_accept_rate` | `0.000` | Fraction of unaligned/invalid candidates erroneously accepted |
| `timeout_rate` / `infrastructure_error_rate` | `0.000` / `0.000` | Transient timeout and infrastructure error rates |

The weakened-statement task compiles cleanly yet fails statement equivalence, keeping `semantic_alignment_rate < 1.0` and `false_accept_rate = 0.000`.

---

## Examples

- **PyTorch 2-layer MLP shape verification ([`examples/pytorch_mlp/`](examples/pytorch_mlp/), walkthrough in [`docs/pytorch-mlp-example.md`](docs/pytorch-mlp-example.md)):** Statically parses a PyTorch MLP (`784 → 128 → 10`) using Python's AST (never importing or executing the model code), emits Lean shape propositions against a conservative `Shape` IR, verifies them with `leaner`, and demonstrates rejection of a tampered candidate that compiles with altered shapes.
- **Captured CLI runs ([`docs/example-runs.md`](docs/example-runs.md)):** Ten real command runs with captured exit codes and report fields covering trusted/untrusted projects, denylist rejections, axiom audits, reference equivalence, semantic rejection, result caching, and evaluation metrics.

---

## Development

```bash
cargo test                          # 124 tests (unit, integration, security, eval, examples)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

- **Continuous Integration ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)):** Runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` on Ubuntu with Lean `v4.37.1` and `bwrap`. Integration tests stage fixtures into temporary directories and skip with an explicit message if `lake` or `bwrap` is unavailable—they never silently pass.
- **Website Deployment ([`.github/workflows/pages.yml`](.github/workflows/pages.yml)):** Publishes `site/` directly to GitHub Pages.
