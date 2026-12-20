# Phase 0 probe results

Recorded 2026-12-20 on the development machine (Arch Linux x86_64).
Toolchain installed via elan 4.5.0:

- Lean 4.37.1 (`leanprover/lean4:v4.37.1`, commit 6be762c4573d467cf3159beda61a8e74cc269a36)
- Lake 5.0.0-src+6be762c
- bwrap (bubblewrap) 0.11.1 at /usr/bin/bwrap — required by `lake check`'s sandbox
- Rust: cargo 1.100.1, rustc 1.100.1

## F1 — trusted project path: PASS

- Minimal Lake fixture (lakefile.toml + lean-toolchain + one module with
  `theorem trivial_true : True := by trivial`)
- `lake build` → exit 0, "Build completed successfully (7 jobs)"
- `lake env lean --json candidate.lean` → exit 0, one JSON diagnostic object
  per line on stdout
- `lake build` on a failing module → exit 1

## Diagnostic formats observed (`lean --json`, Lean v4.37.1)

One JSON object per line on stdout, fields: `caption`, `data`, `endPos`,
`fileName`, `isSilent`, `keepFullRange`, `kind`, `pos`, `severity`.

- axiom info: `{"severity":"information","data":"'candidate_rev' does not depend on any axioms",...}`
- axiom list: `{"severity":"information","data":"'sorry_thm' depends on axioms: [sorryAx]",...}`
- sorry warning: `{"severity":"warning","kind":"hasSorry","data":"declaration uses `sorry`",...}` — exit code still 0
- error: `{"severity":"error","data":"Tactic `assumption` failed\n\n⊢ False",...}` — exit code 1

Note: `lake build` invokes `lean --json` internally but re-renders messages
as text, so structured diagnostics are collected by running
`lake env lean --json <module>` per module after the build.

## Lake capabilities on v4.37.1

- `lake help check` EXISTS: builds in a bwrap sandbox, exports, replays
  through the kernel, errors on non-standard axioms. Requires
  `lake-manifest.json`. Has `--inadvisably-no-sandbox`, which must never be
  used for untrusted input.
- `lake help comparator` EXISTS: judges a solution file against a challenge
  file with a permitted-axiom list and kernel acceptance.

## Probe status

| ID | Probe | Status |
|----|-------|--------|
| F1 | trusted project + candidate build with parseable diagnostics | PASS (above) |
| F2 | sandbox blocks host marker write | PASS (Phase 4): a malicious `initialize` block wrote `~/lean_verify_pwned_marker` under plain host `lake build` (threat confirmed) but wrote nothing under `lake check` / `lean-verify check-project --trust untrusted`; a malicious `lakefile.lean` was never evaluated on the host; Lake's sandbox uses bwrap `--unshare-all` (no network), `--clearenv`, read-only `/` with tmpfs over home dirs, and `--die-with-parent` (verified in the pinned toolchain's `Lake/CLI/Check.lean`) |
| F3 | fake-adapter repair loop accepts only valid candidates | PASS (Phase 5): scripted invalid → `sorry` → valid candidates produced attempts [failed (Lean diagnostics), failed (denylist), formally_verified]; retry limit enforced; exhausted script reported as infrastructure error, not a failed proof |
| F4 | bidirectional equivalence vs trusted reference | PASS (Phase 6, via `lake comparator`): a matching solution is `approved_by_reference` (statement equality + permitted axioms + kernel acceptance, solution build sandboxed); a weakened solution that compiles is `rejected_by_reference` at the `compare_statements` step; a `sorryAx` proof evading the text denylist is rejected at `check_axioms`. Caveat (from the comparator docs): this establishes equivalence to the reference *as written down*, not that the reference captures the intended meaning |

## Product decisions (brief §11 defaults; user instructed to start implementing)

1. `check-project` reports an explicit scope (build-only in Phase 2);
   `formalize-and-check` covers generated properties.
2. Lean v4.37.1 pinned; Linux x86_64 only initially.
3. Trusted mode first; untrusted via the `lake check` bwrap sandbox only if
   the Phase 4 security tests pass, otherwise `unsupported`.
4. Fake model adapter in the MVP; a real HTTP provider is optional later.
5. No human approval in the MVP → `semantic_alignment` is reported
   `not_checked` and the best achievable status is `formally_verified`.
6. Generated code is kept in the output directory only, never written into
   the project.
7. External checkers are optional; `lake check` / `comparator` are detected
   on the pinned toolchain.
8. This is a general Lean verifier; the referenced PyTorch shape-verifier
   brief does not exist on this machine (`/opt/data` is absent).
