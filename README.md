# leaner

A small, auditable command-line instrument for the verification of Lean 4
projects and model-proposed candidates (package and binary: `leaner`).
Project website: <https://shawonashraf.github.io/leaner/>.

## Overview

leaner occupies a deliberately narrow position between two failure modes that
recurs in automated verification. The first is the *delegation of judgement*:
a language model asserts that a proof is correct, and the assertion is
accepted on the model's authority. The second is the *conflation of distinct
claims*: that a program compiles, that its theorems are actually proved, and
that a formalization faithfully captures an informal requirement are three
different propositions, and any report that collapses them into a single
boolean is worse than no report at all.

Against both failure modes, the program adheres to three principles.

**Lean is the judge; any model is only a proposer.** A proof is never
reported as verified because a model says so. Verification requires acceptance
by the Lean toolchain together with the configured axiom audit; the model's
contribution is confined to proposing candidate code.

**Compilation is not semantic alignment.** A candidate can compile and still
be an unfaithful translation of the natural-language request. Formal
verification and natural-language conformance are therefore reported as
separate results, and semantic alignment is never claimed automatically — see
[Limitations](#limitations).

**Untrusted code is an execution boundary.** Lake configuration, Lean macros,
initializers, and generated candidates can all execute code during
elaboration. The program therefore treats every project and every candidate
as untrusted unless the caller explicitly establishes otherwise, and never
elaborates untrusted code on the host machine.

The program is implemented according to [`PLAN.md`](PLAN.md), in test-first
phases (Phase 0 probes → Phase 7). The evidence base accompanying the
implementation comprises the Phase 0 probe record
([`docs/phase0-probes.md`](docs/phase0-probes.md)), ten real example runs
with captured output ([`docs/example-runs.md`](docs/example-runs.md)), and a
worked PyTorch workload ([`docs/pytorch-mlp-example.md`](docs/pytorch-mlp-example.md)).
Guidance for coding agents working in the repository lives in
[`AGENTS.md`](AGENTS.md). The project is released under the
[MIT License](LICENSE).

## Prerequisites

The program requires a Rust stable toolchain with cargo;
[elan](https://github.com/leanprover/elan) managing the project's pinned Lean
toolchain (developed and tested against `leanprover/lean4:v4.37.1`, with
`lake` and `lean` on `PATH`); and, for untrusted mode, `bwrap` (bubblewrap),
which the sandbox employed by `lake check` requires.

## Usage

leaner exposes two operations. `check-project` examines an existing Lake
project under an explicit policy and scope. `formalize-and-check` additionally
solicits candidate Lean code — from a file, or from a model adapter — and
subjects it to the same deterministic checks, reporting formal and semantic
results separately. The following invocations illustrate the principal
configurations.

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

Three further flags complete the interface. `--criteria <file>` supplies a
JSON criteria list, which is included in the model prompt and recorded in the
request. `--allowed-import <module>` is repeatable and restricts the imports a
candidate may use; when omitted, imports are unrestricted, so strict
deployments should configure it explicitly. `--output-dir <dir>` selects the
artifact destination. The full flag list is available via
`leaner <subcommand> --help`.

When `--json` is passed, exactly one JSON report object is emitted on stdout,
and human progress is directed to stderr so that the two streams cannot
interfere. Generated candidates are written to a temporary directory (or to
`--output-dir`), never into the project itself.

## Statuses and exit codes

The report contract refuses to collapse heterogeneous claims into one
boolean. Every report carries a `status`, a `verified_scope`, and an
independent `semantic_alignment` field, so that a reader can always
reconstruct precisely what was and was not established.

| Status | Meaning | Exit |
|---|---|---|
| `verified` | All requested checks passed under the declared scope | 0 |
| `formally_verified` | Lean accepted the declarations and the axiom audit passed; semantic alignment not approved | 0 |
| `failed` | Lean rejected a candidate, the build failed, or the axiom audit failed | 1 |
| `ambiguous` / `unsupported` / `unverified` | Request outside the implemented subset, missing prerequisite, or verdict unknown (e.g. timeout) | 3 |
| `error` | Infrastructure, model, configuration, or I/O failure | 4 |
| (sandbox unavailable) | Required isolation missing; named in the report | 5 |
| (invalid input) | CLI or request schema validation failure | 2 |

The `verified_scope` field takes one of six values — `build_only`,
`formal_only`, `sandboxed_project_check`, `sandboxed_formal_only`,
`reference_equivalence`, `human_approved` — and the `semantic_alignment`
field one of four: `not_checked`, `approved_by_reference`,
`rejected_by_reference`, `approved_by_human`. The disciplinary force of this
separation is straightforward: a build-only pass never claims theorem-level
verification, and a formal pass never claims natural-language conformance.

## Semantic alignment (Phase 6)

Two mechanisms exist by which a formal result may be elevated to a semantic
claim, and both are deliberately external to the program's own judgement.

The first is **reference-based alignment**. The `--reference <file>` flag
supplies trusted reference statements — the challenge — and `lake comparator`
establishes that every named candidate theorem proves the *same statement* as
the reference, uses no axiom outside the permitted list, and is accepted by
the kernel, with the candidate's build executed inside its bwrap sandbox. On
acceptance the report records `verified` with
`semantic_alignment: approved_by_reference`; a candidate that compiles but
weakens the statement is recorded as `rejected_by_reference` (this behaviour
is verified by test). Two caveats deserve emphasis. The comparator proves
equivalence to the reference *as written down*, not that the reference
captures the intended meaning; and because the comparator assumes a trusted
project configuration, this flow is available in trusted mode only.

The second is **human approval**. The `--human-approval <token>` flag records
a caller-asserted approval (for example, "reviewer=alice ticket=SEC-123")
and upgrades a formal pass to `verified`. It never rescues a formal failure.
The program cannot verify the reviewer's judgement; the record is evidence of
a human decision made outside the program, and a model-generated token must
never be accepted as one.

## Trust modes

The trust model distinguishes three modes, distinguished by what the caller
is willing to assert about the code under examination.

In `untrusted` mode — the default — project code is never built or
elaborated on the host. `check-project` runs `lake check`, which builds
inside a bwrap sandbox (read-only root, tmpfs over home directories, cleared
environment, `--unshare-all` network isolation, `--die-with-parent`) and then
replays the export through the Lean kernel under a standard-axiom check. The
`--inadvisably-no-sandbox` fallback is never passed. The mode requires a
`lake-manifest.json` and bwrap; when either is missing the request is refused
with the missing capability named (exit 3 or 5).

In `trusted` mode the caller explicitly approves host execution of project
code. Subprocesses nevertheless receive a scrubbed environment (PATH/HOME
only), their own process group, wall-clock timeouts that kill the whole
group, and capped output capture. The precise locus of execution deserves
careful statement: the project always runs on the host in this mode, and a
`--candidate` file also runs on the host *unless* `--reference` is given —
with `--reference`, the candidate is checked by `lake comparator`, whose
solution build runs inside its bwrap sandbox, so the candidate never touches
the host. "Host" here means whatever machine `leaner` itself runs on; see
[Keeping the host unaffected](#keeping-the-host-unaffected-recommended-docker-sbx-sandbox)
for running the whole tool inside a Docker sandbox.

In `auto` mode the behaviour is identical to `untrusted`; the mode never
falls back to host execution when sandboxing is unavailable.

These claims are not merely asserted. They are validated against malicious
fixtures (see `tests/security_tests.rs`): an `initialize` block that wrote a
host marker under plain `lake build` wrote nothing under the sandboxed path,
and a malicious `lakefile.lean` was never evaluated on the host.

## Keeping the host unaffected (recommended: Docker `sbx` sandbox)

The trust modes above describe where code runs *relative to the machine
`leaner` runs on*. In `trusted` mode that machine's project files, home
directory, and network are reachable by the project and (without
`--reference`) by the candidate. Should the real host need to remain
unaffected even for trusted-mode runs, the remedy is to run `leaner` itself
inside a Docker sandbox; "host" execution then occurs inside the container
rather than on one's machine.

The recommended instrument is Docker's [`sbx` CLI](https://docs.docker.com/sandboxes-cli/),
which provides microVM-isolated sandboxes for coding agents. The command
shapes below are illustrative; consult `sbx --help` and the linked
documentation for the conventions of one's version.

```text
# 1. Create a sandbox around the project (host files stay outside)
sbx create --name leaner-sbx /path/to/project

# 2. Run the verifier inside the sandbox; even --trust trusted is contained
sbx exec leaner-sbx leaner check-project \
  --project /path/to/project --trust trusted --json

# 3. Inspect results, then remove the sandbox
sbx ls
```

An equivalent configuration can be expressed in plain Docker (the flags
follow standard Docker semantics; the image must contain Rust, elan, the
pinned Lean toolchain, and `leaner`):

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

Three observations govern the use of either configuration. The project
should be mounted read-only, with a separate writable volume for output,
passed via `--output-dir` so that reports land there. `--network none`
implements the plan's no-network-during-verification policy, which in turn
presupposes that dependency resolution has already occurred (the
`lake-manifest.json` prerequisite). And the built-in untrusted mode requires
`bwrap` *inside* the container (unprivileged user namespaces); where that is
unavailable, running `--trust trusted` inside a disposable container is
preferable to running untrusted mode on the real host. In all cases the
container should be treated as disposable: no credentials, no SSH keys, no
Docker socket mount.

## Candidate policy (strict mode)

Generated code is held to a strict policy before anything executes. A
denylist rejects `sorry`, `admit`, `axiom`, `native_decide`,
`decide +native`, `bv_decide`, `run_tac`, `initialize`, `unsafe`, `partial`,
`extern`, `implemented_by`, `debug.skipKernelTC`, and `trustEvalAsAxioms`.
Candidate declarations are wrapped in the runner-owned
`LeanVerifyCandidate` namespace, and the runner appends `#print axioms` for
every declared theorem; the model never controls the audit commands. The
axiom policy admits only `propext`, `Classical.choice`, and `Quot.sound`:
`sorryAx`, custom axioms, and native-evaluation axioms all fail, and a
missing axiom report for a declared theorem constitutes a failure rather
than a silent pass.

## Limitations

Several limitations bound what the program's reports can honestly claim, and
they are stated here so that no reader must infer them.

**Trusted mode executes on the host machine.** Without `--reference`, a
`--candidate` file runs on the host (the caller asserts it is trusted); with
`--reference` the candidate is sandboxed by `lake comparator`. To keep the
real host unaffected regardless, run `leaner` itself in a Docker sandbox —
see [Keeping the host unaffected](#keeping-the-host-unaffected-recommended-docker-sbx-sandbox).

**Semantic alignment is not automatic.** Without `--reference` or
`--human-approval`, `semantic_alignment` is `not_checked` and the best
achievable status for a generated candidate is `formally_verified` with
`verified_scope: formal_only`. Reference equivalence covers the statement as
written down; human approval is caller-asserted.

The denylist is defense in depth, not a security boundary; imported code and
macros can hide behavior a text scan does not reveal (a `#eval` marker-write
candidate that evades the denylist is contained only by the sandbox —
verified by test). Untrusted model-driven formalization (a repair loop
inside the sandbox) is not implemented; untrusted mode accepts `--candidate`
files only, and untrusted reference checks are refused because
`lake comparator` assumes a trusted project configuration. Declaration
extraction is syntactic and conservative, so ambiguous candidates fail
closed. Finally, the program targets Linux x86_64 with Lean v4.37.1 only;
other toolchains are untested.

## Evaluation dataset (PLAN Phase 6 / 9.5)

The file `fixtures/eval/dataset.json` pairs natural-language specifications
with trusted reference statements, candidates, and expected formal and
semantic labels. Running `cargo test --test eval_tests -- --nocapture`
executes every task through the real pipeline and prints the PLAN 9.5
metrics *separately*, on the conviction that a single accuracy number would
hide precisely the distinctions this project exists to preserve. Observed on
the pinned toolchain:

| Metric | Value |
|---|---|
| compile_rate | 0.571 |
| proof_rate | 0.286 |
| semantic_alignment_rate | 0.500 |
| end_to_end_rate | 0.143 |
| false_accept_rate | 0.000 |
| timeout_rate / infrastructure_error_rate | 0.000 / 0.000 |

The weakened-statement task keeps semantic alignment below 1 and drives the
false accept rate to zero, in accordance with the Phase 6 acceptance
criterion.

## Examples

Two bodies of example material accompany the program. The first,
[`examples/pytorch_mlp/`](examples/pytorch_mlp/), concerns a PyTorch two-layer
MLP (784 → 128 → 10) whose shape propositions are extracted statically — AST
parsing only, the Python never executed — and verified by Lean; it includes a
negative control demonstrating that a candidate which compiles but states
different shapes is rejected. The walkthrough appears in
[docs/pytorch-mlp-example.md](docs/pytorch-mlp-example.md). The second,
[`docs/example-runs.md`](docs/example-runs.md), records ten real command runs
with captured exit codes and report fields, spanning trusted and untrusted
projects, candidate policy rejections, reference alignment, semantic
rejection, cache hits, and the evaluation metrics.

## Development

```text
cargo test        # 117 tests: unit, integration, end-to-end, security, eval, examples
cargo clippy --all-targets
cargo fmt
```

The continuous integration configuration (`.github/workflows/ci.yml`) runs
fmt, clippy with `-D warnings`, and the full suite on Ubuntu with the pinned
Lean v4.37.1 toolchain and bubblewrap; sandbox-dependent tests skip cleanly
when a working bwrap is unavailable. A second workflow
(`.github/workflows/pages.yml`) publishes the project website from `site/`
to GitHub Pages.

Tests are written before the implementation in each phase. Lean integration
tests stage fixtures into temporary directories and skip with a clear
message when `lake`/`bwrap` are unavailable — they never silently pass.
Fixtures live in `fixtures/` (trusted, failing, custom-axiom, malicious
projects and candidate files).
