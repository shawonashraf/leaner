# leaner

A small, auditable Lean 4 verification CLI (package and binary: `leaner`). It checks Lake projects and
model-proposed Lean candidates, and emits machine-readable JSON reports with
the exact evidence behind every verdict.

**Lean is the judge. Any model is only a proposer.** A proof is never
reported as verified because a model says so; it requires acceptance by the
Lean toolchain and the configured axiom audit. **Compilation is not semantic
alignment**: a candidate can compile and still be an unfaithful translation
of the natural-language request, so formal verification and natural-language
conformance are reported as separate results. Semantic alignment is **not
automatic** — see [Limitations](#limitations).

Implemented per [`PLAN.md`](PLAN.md), in test-first phases
(Phase 0 probes → Phase 7). Project website (GitHub Pages):
<https://shawonashraf.github.io/leaner/>. Probe evidence: [`docs/phase0-probes.md`](docs/phase0-probes.md);
real example runs: [`docs/example-runs.md`](docs/example-runs.md);
PyTorch MLP workload: [`docs/pytorch-mlp-example.md`](docs/pytorch-mlp-example.md).
Agent guidance: [`AGENTS.md`](AGENTS.md). License: [MIT](LICENSE).

## Prerequisites

- Rust (stable) and cargo
- [elan](https://github.com/leanprover/elan) with the project's pinned
  toolchain (developed and tested against `leanprover/lean4:v4.37.1`);
  `lake` and `lean` must be on `PATH`
- `bwrap` (bubblewrap) for untrusted mode — required by `lake check`'s
  sandbox

## Usage

```text
# Trusted project: build + per-module JSON diagnostics (build-only scope)
leaner check-project --project /path/to/project --trust trusted --json

# Untrusted project: sandboxed build + kernel replay via lake check (bwrap)
# Requires a pre-existing lake-manifest.json (dependency resolution must
# happen in a separate controlled setup step, never on the host).
leaner check-project --project /path/to/project --json

# Check one candidate file against a trusted project (denylist + Lean
# elaboration + runner-owned #print axioms audit)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust trusted --json

# Bounded model repair loop with the scripted fake adapter
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --model fake --model-script responses.json \
  --trust trusted --json

# Semantic alignment against a trusted reference statement (lake comparator;
# the candidate's build runs inside its bwrap sandbox)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate solution.lean --reference reference.lean \
  --trust trusted --json

# Caller-asserted human approval record (upgrades a formal pass to verified)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean \
  --human-approval "reviewer=alice ticket=SEC-123" --trust trusted --json

# Untrusted candidate: checked only inside the bwrap sandbox, on a
# disposable copy of the project (the caller's project is never modified)
leaner formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust untrusted --json

# Deterministic result cache (PLAN 6.6): repeated identical runs are
# served from cache; any input change (project, manifest, toolchain,
# candidate, spec, policy) invalidates. Model-driven runs are never cached.
leaner check-project --project /path/to/project --trust trusted \
  --cache-dir /tmp/leaner-cache --json
```

Additional `formalize-and-check` flags: `--criteria <file>` (JSON criteria
list, included in the model prompt and recorded in the request), repeatable `--allowed-import <module>`
(restricts candidate imports; unrestricted when omitted — configure this in
strict deployments), and `--output-dir <dir>` (artifact destination).
Run `leaner <subcommand> --help` for the full flag list.

`--json` emits exactly one JSON report object on stdout; human progress goes
to stderr. Generated candidates are written to a temporary directory (or
`--output-dir`), never into the project.

## Statuses and exit codes

| Status | Meaning | Exit |
|---|---|---|
| `verified` | All requested checks passed under the declared scope | 0 |
| `formally_verified` | Lean accepted the declarations and the axiom audit passed; semantic alignment not approved | 0 |
| `failed` | Lean rejected a candidate, the build failed, or the axiom audit failed | 1 |
| `ambiguous` / `unsupported` / `unverified` | Request outside the implemented subset, missing prerequisite, or verdict unknown (e.g. timeout) | 3 |
| `error` | Infrastructure, model, configuration, or I/O failure | 4 |
| (sandbox unavailable) | Required isolation missing; named in the report | 5 |
| (invalid input) | CLI or request schema validation failure | 2 |

Every report carries a `verified_scope` (`build_only`, `formal_only`,
`sandboxed_project_check`, `sandboxed_formal_only`, `reference_equivalence`,
`human_approved`) and `semantic_alignment` (`not_checked`,
`approved_by_reference`, `rejected_by_reference`, `approved_by_human`).
A build-only pass never claims theorem-level verification, and a formal pass
never claims natural-language conformance.

## Semantic alignment (Phase 6)

- **Reference-based**: `--reference <file>` supplies trusted reference
  statements (the challenge). `lake comparator` establishes that every named
  candidate theorem proves the *same statement* as the reference, uses no
  axiom outside the permitted list, and is accepted by the kernel — with the
  candidate's build inside its bwrap sandbox. Accepted → `verified` with
  `semantic_alignment: approved_by_reference`. A candidate that compiles but
  weakens the statement is `rejected_by_reference` (verified by test).
  Caveat, from the comparator docs: this proves equivalence to the reference
  *as written down*, not that the reference captures the intended meaning.
  The comparator assumes a trusted project configuration, so this flow is
  trusted-mode only.
- **Human approval**: `--human-approval <token>` records a caller-asserted
  approval (e.g. "reviewer=alice ticket=SEC-123") and upgrades a formal pass
  to `verified`. It never rescues a formal failure, and the program cannot
  verify the reviewer's judgement — the record is evidence of a human
  decision outside the program. A model-generated token must never be
  accepted.

## Trust modes

- `untrusted` (default): project code is never built or elaborated on the
  host. `check-project` runs `lake check`, which builds inside a bwrap
  sandbox (read-only root, tmpfs over home directories, cleared
  environment, `--unshare-all` network isolation, `--die-with-parent`) and
  replays the export through the Lean kernel with a standard-axiom check.
  The `--inadvisably-no-sandbox` fallback is never passed. Requires
  `lake-manifest.json` and bwrap; otherwise the request is refused with the
  missing capability named (exit 3 or 5).
- `trusted`: explicit caller approval to run project code on the host.
  Subprocesses still get a scrubbed environment (PATH/HOME only), their own
  process group, wall-clock timeouts that kill the whole group, and capped
  output capture. **Where code runs in this mode:** the project always runs
  on the host; a `--candidate` file also runs on the host *unless*
  `--reference` is given — with `--reference`, the candidate is checked by
  `lake comparator`, whose solution build runs inside its bwrap sandbox, so
  the candidate never touches the host. "Host" here means whatever machine
  `leaner` itself runs on — see
  [Keeping the host unaffected](#keeping-the-host-unaffected-recommended-docker-sbx-sandbox)
  for running the whole tool inside a Docker sandbox.
- `auto`: same as `untrusted`; never falls back to host execution.

Validated against malicious fixtures (see `tests/security_tests.rs`): an
`initialize` block that wrote a host marker under plain `lake build` wrote
nothing under the sandboxed path, and a malicious `lakefile.lean` was never
evaluated on the host.

## Keeping the host unaffected (recommended: Docker `sbx` sandbox)

The trust modes above describe where code runs *relative to the machine
`leaner` runs on*. In `trusted` mode that machine's project files,
home directory, and network are reachable by the project and (without
`--reference`) by the candidate. If you want the real host to remain
unaffected even for trusted-mode runs, run `leaner` itself inside a
Docker sandbox — then "host" execution happens inside the container, not on
your machine.

Recommended workflow with Docker's [`sbx` CLI](https://docs.docker.com/sandboxes-cli/)
(microVM-isolated sandboxes for coding agents; command shapes below are
illustrative — check `sbx --help` and the linked docs for your version):

```text
# 1. Create a sandbox around the project (host files stay outside)
sbx create --name leaner-sbx /path/to/project

# 2. Run the verifier inside the sandbox; even --trust trusted is contained
sbx exec leaner-sbx leaner check-project \
  --project /path/to/project --trust trusted --json

# 3. Inspect results, then remove the sandbox
sbx ls
```

Equivalent plain-Docker shape (flags verified against standard Docker
semantics; build an image containing Rust, elan, the pinned Lean toolchain,
and `leaner`):

```text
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

Notes:

- Mount the project read-only and give the container its own writable
  output volume; pass `--output-dir` so reports land there.
- `--network none` matches the brief's no-network-during-verification
  policy; dependency resolution must happen beforehand (the
  `lake-manifest.json` prerequisite).
- The built-in untrusted mode needs `bwrap` *inside* the container
  (unprivileged user namespaces); if that is unavailable, prefer running
  `--trust trusted` inside the disposable container over running untrusted
  mode on the real host.
- Treat the container as disposable: no credentials, no SSH keys, no Docker
  socket mount.

## Candidate policy (strict mode)

- Denylist applied before anything executes: `sorry`, `admit`, `axiom`,
  `native_decide`, `decide +native`, `bv_decide`, `run_tac`, `initialize`,
  `unsafe`, `partial`, `extern`, `implemented_by`, `debug.skipKernelTC`,
  `trustEvalAsAxioms`.
- Candidate declarations are wrapped in the runner-owned
  `LeanVerifyCandidate` namespace; the runner appends `#print axioms` for
  every declared theorem — the model never controls the audit commands.
- Axiom policy: only `propext`, `Classical.choice`, `Quot.sound` allowed.
  `sorryAx`, custom axioms, and native-evaluation axioms fail. A missing
  axiom report for a declared theorem is a failure, never a silent pass.

## Limitations

- **Trusted mode executes on the host machine.** Without `--reference`, a
  `--candidate` file runs on the host (the caller asserts it is trusted);
  with `--reference` the candidate is sandboxed by `lake comparator`.
  To keep the real host unaffected regardless, run `leaner` itself in
  a Docker sandbox — see
  [Keeping the host unaffected](#keeping-the-host-unaffected-recommended-docker-sbx-sandbox).
- **Semantic alignment is not automatic.** Without `--reference` or
  `--human-approval`, `semantic_alignment` is `not_checked` and the best
  achievable status for a generated candidate is `formally_verified` with
  `verified_scope: formal_only`. Reference equivalence covers the statement
  as written down; human approval is caller-asserted.
- The denylist is defense in depth, not a security boundary; imported code
  and macros can hide behavior a text scan does not reveal (a `#eval`
  marker-write candidate that evades the denylist is contained only by the
  sandbox — verified by test).
- Untrusted model-driven formalization (repair loop inside the sandbox) is
  not implemented; untrusted mode accepts `--candidate` files only.
- Untrusted reference checks are refused: `lake comparator` assumes a
  trusted project configuration.
- Declaration extraction is syntactic and conservative; ambiguous
  candidates fail closed.
- Linux x86_64, Lean v4.37.1 only; other toolchains are untested.

## Evaluation dataset (PLAN Phase 6 / 9.5)

`fixtures/eval/dataset.json` pairs natural-language specs with trusted
reference statements, candidates, and expected formal/semantic labels.
`cargo test --test eval_tests -- --nocapture` runs every task through the
real pipeline and prints the PLAN 9.5 metrics **separately** (never a
single accuracy number). Observed on the pinned toolchain:

| Metric | Value |
|---|---|
| compile_rate | 0.571 |
| proof_rate | 0.286 |
| semantic_alignment_rate | 0.500 |
| end_to_end_rate | 0.143 |
| false_accept_rate | 0.000 |
| timeout_rate / infrastructure_error_rate | 0.000 / 0.000 |

The weakened-statement task keeps semantic alignment below 1 and drives
the false accept rate to zero, per the Phase 6 acceptance criterion.

## Examples

- [`examples/pytorch_mlp/`](examples/pytorch_mlp/) — a PyTorch 2-layer MLP
  (784 → 128 → 10) whose shape propositions are extracted statically
  (AST only, never executed) and verified by Lean; includes a negative
  control showing a compiles-but-different candidate is rejected.
  Walkthrough: [docs/pytorch-mlp-example.md](docs/pytorch-mlp-example.md).
- [`docs/example-runs.md`](docs/example-runs.md) — ten real command runs
  with captured exit codes and report fields (trusted/untrusted projects,
  candidate policy rejections, reference alignment, semantic rejection,
  cache hits, evaluation metrics).

## Development

```text
cargo test        # 117 tests: unit, integration, end-to-end, security, eval, examples
cargo clippy --all-targets
cargo fmt
```

CI (`.github/workflows/ci.yml`) runs fmt, clippy `-D warnings`, and the
full suite on Ubuntu with the pinned Lean v4.37.1 toolchain and
bubblewrap; sandbox-dependent tests skip cleanly when a working bwrap is
unavailable.

Tests are written before the implementation in each phase. Lean integration
tests stage fixtures into temporary directories and skip with a clear
message when `lake`/`bwrap` are unavailable — they never silently pass.
Fixtures live in `fixtures/` (trusted, failing, custom-axiom, malicious
projects and candidate files).
