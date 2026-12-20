# lean-verify

A small, auditable Lean 4 verification CLI. It checks Lake projects and
model-proposed Lean candidates, and emits machine-readable JSON reports with
the exact evidence behind every verdict.

**Lean is the judge. Any model is only a proposer.** A proof is never
reported as verified because a model says so; it requires acceptance by the
Lean toolchain and the configured axiom audit. **Compilation is not semantic
alignment**: a candidate can compile and still be an unfaithful translation
of the natural-language request, so formal verification and natural-language
conformance are reported as separate results. Semantic alignment is **not
automatic** — see [Limitations](#limitations).

Implemented per `lean-verifier-coding-agent-brief.md`, in test-first phases
(Phase 0 probes → Phase 5). Probe evidence: `docs/phase0-probes.md`.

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
lean-verify check-project --project /path/to/project --trust trusted --json

# Untrusted project: sandboxed build + kernel replay via lake check (bwrap)
# Requires a pre-existing lake-manifest.json (dependency resolution must
# happen in a separate controlled setup step, never on the host).
lean-verify check-project --project /path/to/project --json

# Check one candidate file against a trusted project (denylist + Lean
# elaboration + runner-owned #print axioms audit)
lean-verify formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust trusted --json

# Bounded model repair loop with the scripted fake adapter
lean-verify formalize-and-check --project /path/to/project \
  --spec spec.txt --model fake --model-script responses.json \
  --trust trusted --json

# Semantic alignment against a trusted reference statement (lake comparator;
# the candidate's build runs inside its bwrap sandbox)
lean-verify formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate solution.lean --reference reference.lean \
  --trust trusted --json

# Caller-asserted human approval record (upgrades a formal pass to verified)
lean-verify formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean \
  --human-approval "reviewer=alice ticket=SEC-123" --trust trusted --json

# Untrusted candidate: checked only inside the bwrap sandbox, on a
# disposable copy of the project (the caller's project is never modified)
lean-verify formalize-and-check --project /path/to/project \
  --spec spec.txt --candidate candidate.lean --trust untrusted --json
```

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
  output capture.
- `auto`: same as `untrusted`; never falls back to host execution.

Validated against malicious fixtures (see `tests/security_tests.rs`): an
`initialize` block that wrote a host marker under plain `lake build` wrote
nothing under the sandboxed path, and a malicious `lakefile.lean` was never
evaluated on the host.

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

## Development

```text
cargo test        # 91 tests: unit, integration, end-to-end, security
cargo clippy --all-targets
cargo fmt
```

Tests are written before the implementation in each phase. Lean integration
tests stage fixtures into temporary directories and skip with a clear
message when `lake`/`bwrap` are unavailable — they never silently pass.
Fixtures live in `fixtures/` (trusted, failing, custom-axiom, malicious
projects and candidate files).
