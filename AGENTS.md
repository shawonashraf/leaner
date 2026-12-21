# AGENTS.md

Guidance for coding agents working in this repository. The authoritative
product plan is [PLAN.md](PLAN.md); validated state and probe evidence live
in [docs/phase0-probes.md](docs/phase0-probes.md) and [README.md](README.md).

## What this project is

`leaner` — a small, auditable Rust CLI that verifies Lean 4 Lake projects
and model-proposed Lean candidates, emitting JSON reports with the exact
evidence behind every verdict. Non-negotiable rules (PLAN.md section 0):

1. **Lean is the judge.** Never report a proof as verified because a model
   says so; require Lean toolchain acceptance plus the axiom audit.
2. **Compilation is not semantic alignment.** Keep formal verification and
   natural-language conformance as separate report fields.
3. **Untrusted code is an execution boundary.** Never elaborate an
   untrusted project or candidate on the host. The default trust mode is
   `untrusted`; the `--inadvisably-no-sandbox` fallback is never passed.
4. **Never weaken a specification to obtain a proof** (no `sorry`, new
   axioms, extra hypotheses, or trivially-true replacements to go green).
5. **Strict TDD**: write the failing test, observe the failure, implement
   the smallest change, rerun. Do not write large implementations and add
   tests afterward.
6. **Make every gate observable**: command, exit status, test output,
   artifact.

## Commands

```text
cargo build
cargo test                    # full suite (124 tests); Lean integration
                              # tests skip cleanly if lake/bwrap missing
cargo test --test eval_tests -- --nocapture   # evaluation metrics
cargo clippy --all-targets    # must stay warning-free
cargo fmt
```

Toolchain pins: Rust stable, Lean `leanprover/lean4:v4.37.1` via elan,
`bwrap` for sandbox tests. `lake`/`lean` must be on `PATH` (elan shims in
`~/.elan/bin`).

## Repository layout

```text
PLAN.md          authoritative product plan (phases, contracts, policies)
README.md        user-facing overview, usage, trust model, limitations
AGENTS.md        this file
LICENSE          MIT
.github/workflows/ci.yml   fmt + clippy -D warnings + full test suite
.github/workflows/pages.yml  deploys site/ to GitHub Pages on changes
src/
  lib.rs         module wiring
  main.rs        CLI entry, exit codes, cache wrapper
  cli.rs         clap subcommands and flags
  request.rs     versioned request contract + validation (no execution)
  report.rs      report contract: statuses, scopes, provenance
  workspace.rs   project discovery as DATA only (never executes config);
                 canonicalizes root, skips symlinks
  runner.rs      subprocess runner: argv only, scrubbed env, process-group
                 timeout kill, output caps; behind a trait for fakes
  diagnostics.rs Lean JSON diagnostic parsing (raw lines preserved)
  audit.rs       denylist, declaration extraction, axiom report parsing,
                 axiom policy, audit-module construction
  check.rs       check-project orchestration (trusted)
  candidate.rs   candidate checking: host flow + sandboxed untrusted flow
  comparator.rs  reference-based semantic alignment via lake comparator
  sandbox.rs     untrusted check-project via lake check (bwrap)
  formalize.rs   bounded model repair loop + human-approval upgrade
  model.rs       ModelAdapter trait + scripted FakeModel
  cache.rs       deterministic result cache (PLAN 6.6)
  hash.rs        sha256 helpers
tests/           one file per area: request, cli, contract, diagnostics,
                 audit, runner, candidate, end_to_end, formalize, reference,
                 security, untrusted_candidate, cache, hardening (fuzz +
                 reproducibility), eval (dataset metrics), example
                 (pytorch_mlp end-to-end). Lean tests stage fixtures into
                 temp dirs and skip with a message when tools are unavailable
fixtures/        Lake projects and candidate files (malicious fixtures
                 must only ever run inside the validated sandbox);
                 fixtures/eval/dataset.json is the evaluation dataset
examples/        runnable examples (pytorch_mlp: static AST shape
                 extraction + Lean shape IR + candidate/reference flows)
docs/            probe evidence and example runs with real captured outputs
site/            static project website (plain HTML/CSS, no build step);
                 deployed to GitHub Pages by .github/workflows/pages.yml —
                 keep content in sync with README facts and figures
```

## Hard rules for changes

- **Test-first, always.** New behavior starts as a failing test.
- **Never run untrusted code on the host**, including in tests. Malicious
  fixtures only run through the bwrap-sandboxed paths; two-sided probe
  fixtures (secret/network) prove containment by behaving differently on
  host vs sandbox.
- **Never silently skip a check.** If a subprocess produces no parseable
  diagnostics, that is a bug to fix, not a pass. (Regression test:
  `relative_project_path_elaborates_modules_correctly`.)
- **Reports must stay honest**: separate `status`, `verified_scope`,
  `verification_level`, `semantic_alignment`; build-only never claims
  theorem-level verification; formal-only never claims semantic alignment.
- **Fixtures**: stage copies into temp dirs in tests; never build inside
  `fixtures/` (`.lake` is gitignored; `lake-manifest.json` files are
  committed and required by the sandboxed flows). Generate manifests for
  malicious fixtures from a clean twin so the malicious code never runs
  on the host during setup.
- **Paths**: `workspace::discover` canonicalizes the project root; keep it
  that way — relative roots previously caused silent elaboration skips.
- **Docs show real evidence.** Example runs in `docs/` must be captured
  from actual commands (command, exit code, report fields) — never invented
  or idealized output.
- **Eval metrics stay separate.** `fixtures/eval/dataset.json` tasks report
  compile/proof/semantic/end-to-end/false-accept rates individually
  (PLAN 9.5); never collapse them into one accuracy number.
- **Example extractors stay static.** `examples/pytorch_mlp/extract_shapes.py`
  parses the Python AST only and must never execute the model code;
  unsupported constructs exit nonzero rather than guessing.
- **Cache discipline.** Only deterministic runs are cached; model-driven
  runs are never cached, and any input change (project, manifest, toolchain,
  candidate, spec, policy) must invalidate the entry.
- **Commits**: descriptive message explaining the what/why and the
  observed gate (command, exit code, test counts), plus the trailer:

  ```text
  Generated by Mistral Vibe.
  Co-Authored-By: Mistral Vibe <vibe@mistral.ai>
  ```

- **Signing**: commits are SSH-signed via 1Password
  (`op-ssh-sign-wsl.exe`). If signing fails or hangs, stop and ask the
  user — do not silently commit unsigned.
