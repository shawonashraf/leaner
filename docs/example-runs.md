# Example runs

Real commands and results captured on the development machine
(Linux x86_64, Lean `leanprover/lean4:v4.37.1`, bwrap 0.11.1) with the
`leaner` binary built from `main`. Fixture projects were copied to a
scratch directory first; several runs intentionally use **relative**
`--project` paths. Full JSON reports are reproduced in trimmed form.

See also: [the PyTorch 2-layer MLP example](pytorch-mlp-example.md) and
[probe evidence](phase0-probes.md).

## 1. Trusted project, valid — build-only scope

```text
$ leaner check-project --project proj_ok --trust trusted --json
exit 0
```

```text
status=verified | verified_scope=build_only | verification_level=elaborated
  | semantic_alignment=not_checked
checks: project_build=passed, lean_acceptance=passed, error_count=0, warning_count=0
```

The scope is explicitly `build_only`: the project compiled, but no axiom
audit or theorem-level claim is made.

## 2. Trusted project, failing — diagnostics captured

```text
$ leaner check-project --project proj_bad --trust trusted --json
exit 1
```

```text
status=failed | semantic_alignment=not_checked
checks: project_build=failed, lean_acceptance=failed, error_count=2, warning_count=0
reason: lake build failed
```

`error_count=2`: the tactic error in `FailingProject/Basic.lean` plus the
consequent import error in the root module — both preserved as JSON
diagnostics with raw lines.

## 3. Untrusted project — sandboxed via `lake check` (bwrap)

```text
$ leaner check-project --project proj_ok --json     # untrusted is the default
exit 0
```

```text
status=verified | verified_scope=sandboxed_project_check
  | verification_level=formally_verified | semantic_alignment=not_checked
```

The build ran inside bwrap (`--unshare-all`, cleared environment, read-only
root) and the export was replayed through the Lean kernel with a
standard-axiom check. Requires `lake-manifest.json` and a working bwrap;
otherwise the request is refused (exit 3 or 5) with the missing capability
named.

## 4. Candidate, valid — formal verification with axiom evidence

```text
$ leaner formalize-and-check --project proj_ok --spec spec.txt \
    --candidate fixtures/candidates/valid.lean --trust trusted --json
exit 0
```

```text
status=formally_verified | verified_scope=formal_only
  | verification_level=formally_verified | semantic_alignment=not_checked
checks: project_build=passed, lean_acceptance=passed, error_count=0
axiom_audit: passed
  LeanVerifyCandidate.candidate_no_axioms  -> []
  LeanVerifyCandidate.candidate_classical  -> [propext, Classical.choice, Quot.sound]
```

Every generated theorem appears in the audit with its observed axioms;
only the three standard axioms are allowed.

## 5. Candidate with `sorry` — rejected without execution

```text
$ leaner formalize-and-check --project proj_ok --spec spec.txt \
    --candidate fixtures/candidates/sorry.lean --trust trusted --json
exit 1
```

```text
status=failed
checks: project_build=not_run, lean_acceptance=not_run
reason: forbidden construct 'sorry' detected at line 4; candidate rejected without execution
```

The denylist runs before anything executes. `native_decide`, custom
`axiom` declarations, `run_tac`, `unsafe`, and kernel-trust options are
rejected the same way; `sorryAx`, custom axioms, and native-evaluation
axioms are additionally rejected by the axiom audit.

## 6. PyTorch MLP vs trusted reference — semantically aligned

```text
$ leaner formalize-and-check --project examples/pytorch_mlp/project \
    --spec examples/pytorch_mlp/spec.txt \
    --candidate examples/pytorch_mlp/candidate.lean \
    --reference examples/pytorch_mlp/reference.lean --trust trusted --json
exit 0
```

```text
status=verified | verified_scope=reference_equivalence
  | verification_level=semantically_aligned | semantic_alignment=approved_by_reference
comparator: accepted | sandboxed: true
theorems: [layer1_shape, layer2_shape, mlp_end_to_end, incompatible_input_rejected]
```

Full walkthrough: [pytorch-mlp-example.md](pytorch-mlp-example.md).

## 7. PyTorch MLP, tampered statement — compiles, meaning rejected

The candidate's `mlp_end_to_end` theorem was replaced with a **true but
different** statement (layer-1 shape only). It compiles and passes the
axiom audit — and is still rejected, because it proves a different meaning
than the reference:

```text
$ leaner formalize-and-check --project examples/pytorch_mlp/project \
    --spec examples/pytorch_mlp/spec.txt --candidate /tmp/mlp_tampered.lean \
    --reference examples/pytorch_mlp/reference.lean --trust trusted --json
exit 1
```

```text
status=failed | verification_level=formally_verified
  | semantic_alignment=rejected_by_reference
checks: project_build=passed, lean_acceptance=passed   # the formal layer passed!
reason: the reference check rejected the candidate: compare_statements:
  Challenge and solution theorem statement do not match: 'mlp_end_to_end'
```

This is the "compilation is not semantic alignment" principle made
observable: `verification_level=formally_verified` records that the formal
layer passed, while the top-level verdict is `failed` because the meaning
was rejected.

## 8. Untrusted candidate — sandboxed only

```text
$ leaner formalize-and-check --project proj_ok --spec spec.txt \
    --candidate fixtures/candidates/valid.lean --trust untrusted --json
exit 0
```

```text
status=formally_verified | verified_scope=sandboxed_formal_only
  | semantic_alignment=not_checked
```

The candidate ran only inside the bwrap sandbox on a disposable copy of
the project; the caller's project directory is untouched (asserted by
test). A denylist-evading `#eval` marker-write candidate is contained the
same way (verified by test).

## 9. Deterministic result cache

```text
$ leaner check-project --project proj_ok --trust trusted --cache-dir cache --json
exit 0                                    # first run: computed, stored
$ leaner check-project --project proj_ok --trust trusted --cache-dir cache --json
exit 0                                    # second run: cache_status=hit
```

```text
run 1: status=verified | verified_scope=build_only | (no cache_status)
run 2: status=verified | verified_scope=build_only | cache_status=hit
```

The key covers project source hash, manifest hash, toolchain, policy hash,
candidate hash, and specification hash — changing any input invalidates
(tested). Model-driven runs are never cached.

## 10. Evaluation metrics (PLAN 9.5)

```text
$ cargo test --test eval_tests -- --nocapture
```

```text
=== evaluation metrics (n=7) ===
compile_rate:              0.571
proof_rate:                0.286
semantic_alignment_rate:   0.500
end_to_end_rate:           0.143
false_accept_rate:         0.000
timeout_rate:              0.000
infrastructure_error_rate: 0.000
```

Reported separately, never as a single accuracy number. The dataset
includes a compiles-but-weakened task that keeps semantic alignment below
1 and drives the false accept rate to zero.
