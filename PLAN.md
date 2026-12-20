> **Status note:** this is the original implementation brief, kept as the plan of
> record. The project was renamed from `lean-verify` to `leaner` (package, binary,
> and crate); command examples below use the old name. Phases 0-6 are implemented;
> see README.md and docs/phase0-probes.md for the validated state.

# Lean verifier: coding-agent implementation brief

## 0. Role and non-negotiable rules

You are implementing a small, auditable Rust command-line program called `lean-verify`. It will accept natural-language instructions and criteria, propose Lean 4 code, and check a Lean project. Build the deterministic verification machinery before building a sophisticated model pipeline.

Follow these rules without exception:

1. **Lean is the judge. The model is only a proposer.** Never report a proof as verified because a model says it is correct. Require acceptance by the Lean toolchain and the configured proof audit.
2. **Compilation is not semantic alignment.** A theorem can compile and still be a weak, wrong, or unfaithful translation of the natural-language requirement. Keep formal verification and natural-language conformance as separate results.
3. **Untrusted code is an execution boundary.** Lake configuration, Lean macros, initializers, imported modules, and generated candidates can all run code. Never elaborate an untrusted project or candidate directly on the host.
4. **Do not weaken a specification to obtain a proof.** Do not insert `sorry`, `admit`, a new axiom, an extra hypothesis, or a trivially true replacement merely to make the pipeline green.
5. **Use strict test-driven development.** Write a failing test, observe the expected failure, implement the smallest change, and rerun the test. Do not write a large implementation and add tests afterward.
6. **Make every gate observable.** A phase is complete only when you can show the command, exit status, test output, and artifact that prove it. Do not mark an untested architecture as validated.
7. **Prefer simple, readable modules.** Use one building block per module, explicit data types, and useful inline explanations. Avoid a large framework of abstractions before the end-to-end slice works.
8. **Preserve project-specific verification boundaries.** If this request is a generalization of the existing PyTorch shape verifier, keep `/opt/data/pytorch_lean_lsp_coding_agent_instructions.md` as the project-specific source of truth. Rust parses Python and builds a conservative shape model; Lean checks generated shape propositions, not arbitrary Python. Unsupported, unknown, or failed cases must never be labeled `Verified`. That earlier brief remains authoritative for the shape IR, operation library, batching, LoRA checks, and LSP behavior.

The research environment used to prepare this brief did not provide `lean`, `lake`, `rustc`, or `cargo`. No end-to-end Lean or Rust execution was performed. Treat the architecture below as a research-backed recommendation, not as a validated implementation.

## 1. Product definition

### 1.1 Objective

Implement a Rust CLI with two related operations:

```text
lean-verify check-project --project /path/to/project --json
lean-verify formalize-and-check \
  --project /path/to/project \
  --spec /path/to/spec.txt \
  --criteria /path/to/criteria.json \
  --json
```

`check-project` verifies the existing project under an explicit policy. `formalize-and-check` asks a model adapter for candidate Lean code, checks that code against the project, and reports both formal and semantic results.

Make `check-project` explicit about its scope. A build-only request may report only that the project compiled. A proof-audit request must also name the target modules or theorem names to audit. Do not label a build-only result as verification of every theorem or of natural-language conformance.

The first useful end-to-end slice is deliberately small:

1. Discover a Lake project and its pinned toolchain without executing project code on the host.
2. Build a trusted project and parse Lean diagnostics.
3. Generate one candidate module in a temporary location.
4. Compile the candidate against the project.
5. Audit the axioms used by every generated theorem.
6. Emit a machine-readable report with the exact evidence and limitations.

### 1.2 Supported MVP subset

Support only the following initially:

- Lean 4 projects managed by Lake, with either `lakefile.lean` or `lakefile.toml` and a `lean-toolchain` file.
- Projects whose modules can be built with the project's own Lake environment.
- Trusted-project mode, explicitly selected by the caller.
- Untrusted-project mode only after a real sandbox integration passes the security tests in this brief.
- Candidate declarations for a narrow, explicit subset of Lean, such as simple decidable propositions, arithmetic properties, list properties, and theorems about existing project definitions.
- Batch verification through `lake`, `lean`, and JSON diagnostics. An LSP adapter is a later optimization.
- A strict axiom policy. By default, allow only `propext`, `Classical.choice`, and `Quot.sound` for newly generated proofs.
- A model adapter interface with a fake adapter for tests. A real HTTP provider is optional and must be configured separately.

### 1.3 Explicit non-goals

Do not claim or implement the following in the MVP:

- Automatic, guaranteed translation of arbitrary natural language into a faithful formal specification.
- General verification of arbitrary software behavior, bug finding, or test completeness.
- Replacement of the Lean kernel with a Rust or Lean reimplementation.
- Direct Rust FFI into Lean as the default execution strategy.
- Silent modification of project source files.
- Unbounded proof search, unbounded model retries, or unbounded subprocesses.
- Network access or dependency fetching during an untrusted build.
- A claim that a compiling formalization is equivalent to the original natural language.
- Support for every Lean version, plugin, tactic, or third-party library without a compatibility test.

### 1.4 Define what “verified” means

Use separate verification levels in the report. Do not collapse them into one ambiguous boolean.

| Level | Meaning | Required evidence |
|---|---|---|
| `parsed` | The candidate is syntactically readable by Lean. | Lean parser acceptance. This is not proof verification. |
| `elaborated` | The candidate and its statements typecheck in the project environment. | Successful Lean elaboration with no disallowed diagnostics. |
| `formally_verified` | Lean accepted the declarations and the axiom audit passed. | Lean acceptance plus the observed axiom set and policy result. |
| `project_verified` | The project builds and all requested generated properties pass. | Project build result plus formal verification of every requested property. |
| `semantically_aligned` | A trusted human or a trusted reference formalization approved the meaning. | Human approval, or machine-checked equivalence to a trusted reference statement. |
| `behaviorally_tested` | Selected examples or executions produced expected results. | A separate test report. This does not imply general correctness. |

A top-level status of `verified` is allowed only when every check required by the request passed, including semantic alignment when that was requested. If only Lean and the axiom audit passed, use `formally_verified` and set `verified_scope` to `formal_only`. If semantic alignment was not checked, the report must say so explicitly and must not use an unqualified claim that the natural-language requirement was verified.

Use these top-level statuses:

- `verified`: all requested checks passed under the declared policy and scope.
- `formally_verified`: Lean accepted the declarations and the axiom audit passed, but semantic alignment was not approved or was not requested.
- `failed`: Lean rejected a candidate, the project build failed, or the axiom audit failed.
- `ambiguous`: the specification does not determine a unique formalization, or required information is missing.
- `unsupported`: the request is outside the implemented subset, or the required isolation is unavailable.
- `error`: an infrastructure, model, configuration, or I/O failure prevented a verdict.
- `unverified`: verification was not completed. Do not use this as a synonym for success.

## 2. Research findings

### 2.1 Lean and Lake provide the verification foundation

Lake is the standard Lean build tool and package manager. A typical workspace contains a Lake configuration file, a `lean-toolchain` file, Lean source modules, and Lake build outputs.[1] Elan selects and installs toolchains, including the toolchain named by a project's `lean-toolchain` file.[2]

Lean elaboration transforms user-facing syntax into core terms, and the trusted kernel checks those terms. Command elaboration can also perform IO, so importing or building source is not a passive parsing operation.[3] This is the reason that a Rust wrapper around `lake build` is not, by itself, a security boundary.

The Lean command-line implementation exposes JSON-formatted messages and options for memory and allocation limits.[10] The language server exposes incremental diagnostics and has a watchdog and per-file worker design.[9] Use the command-line interface for the first batch implementation. Add LSP only if profiling shows a need for persistent elaboration or interactive repair.

### 2.2 Proof auditing is part of verification

Lean can report the axioms on which a declaration directly or indirectly depends through `#print axioms`. The standard axioms are `propext`, `Classical.choice`, and `Quot.sound`. A `sorryAx` result indicates an incomplete proof, while native evaluation introduces additional axioms and a larger trusted computing base.[4][5]

The tactic reference confirms that `native_decide` and `decide +native` use native evaluation and assert results through axioms. It also documents `run_tac` as a way to execute tactic code.[6] For a strict verifier, reject native evaluation and metaprogramming in generated code rather than trying to infer safety from the final exit status.

`lean4checker` can replay declarations stored in `.olean` files through the kernel, but the official documentation warns that maliciously crafted `.olean` files and malicious imported code can compromise the checking process.[4] Use it only as an additional check inside a sound trust boundary, not as a substitute for sandboxing.

Recent Lean source contains `lake check` and `lake comparator` workflows. Their documented purpose is to build untrusted code in a sandbox, export the result, and check it outside the sandbox with permitted-axiom rules.[7][8] Treat these as capabilities to detect on the pinned toolchain, not as commands that exist on every Lean version. Read `lake help check` and `lake help comparator` during the first implementation phase and write an adapter for the actual interface.

### 2.3 Rust integration options have different costs

Lean's documented C ABI is intended for interoperability but is explicitly unstable and limited in the kinds of values it can transfer.[11] The reverse FFI example shows that a Lake library can be called from a foreign language, but that is a native integration problem, not a reason to make FFI the first design.[12]

The `lean-rs` project demonstrates a more ambitious Rust integration with toolchain discovery, Lake queries, elaboration, kernel checks, and supervised worker processes. It also documents a restricted toolchain compatibility window.[13] This is useful evidence that in-process Rust integration is possible, but it is not a reason to adopt a new native ABI dependency for the MVP.

There are also external checkers. `nanoda_lib` is a Rust external type checker with configurable permitted axioms,[14] and `lean4lean` is an external kernel checker written mostly in Lean. The latter explicitly says that it is derived from the C++ kernel and is not fully independent.[15] Keep external checkers as optional cross-checks. Do not replace Lean elaboration with one of them in the first version.

### 2.4 Autoformalization needs a separate semantic evaluation

Research on statement autoformalization treats type checking as a useful filter, but also emphasizes semantic evaluation and human-annotated references.[17][18] A model can produce a well-typed statement that changes the meaning of the input. The miniF2F analysis similarly separates autoformalization failure, prover failure, and misalignment between informal and formal statements.[19]

The Lean formalization leaderboard uses a comparator for solution verification and explicitly does not measure readability or reusable code style.[16] This supports a design with deterministic formal checks and a separate semantic approval step.

The recommended consequence is straightforward: generate candidates, filter them with Lean, and require a trusted reference or human review before claiming natural-language conformance. Do not use an LLM judge as the final proof of semantic correctness.

### 2.5 Highest-risk feasibility probes

Run these probes before expanding the implementation. Their status in this handoff is explicitly unmeasured because the research environment lacked the required toolchains.

| ID | Given / when / then probe | Required result | Status |
|---|---|---|---|
| F1 | Given a pinned Lean toolchain, when a minimal trusted project and one candidate module are built, then Lean returns parseable diagnostics and the expected verdict. | A reproducible trusted-project path. | Not run; toolchain unavailable. |
| F2 | Given an untrusted fixture that attempts a host marker write, when the sandbox workflow runs, then no host marker appears and no host elaboration occurs. | A validated isolation boundary. | Not run; toolchain and sandbox unavailable. |
| F3 | Given a fake model adapter and valid, invalid, and `sorry` candidates, when the repair loop runs, then only the valid candidate can receive a formal success status. | A bounded, evidence-based generation loop. | Not run; Rust toolchain unavailable. |
| F4 | Given a natural-language statement and a trusted reference Lean statement, when bidirectional equivalence proofs are checked, then semantic alignment can be reported separately from compilation. | A semantic evaluation path with explicit trust assumptions. | Not run; toolchain unavailable. |

Do not mark F1 through F4 as passed based on documentation alone. Record the actual command, output, exit code, and artifact for each probe.

## 3. Recommended architecture

### 3.1 High-level data flow

```text
Natural-language specification + criteria
                    |
                    v
          Rust CLI and request validation
                    |
                    +------------------> Model adapter
                    |                         |
                    |                         v
                    |                  Candidate Lean module
                    |                         |
                    v                         v
          Workspace and policy planner <-------+
                    |
                    v
          Isolated Lean runner
       trusted: Lake build and Lean CLI
       untrusted: Lake sandbox or external worker
                    |
                    v
       Diagnostics parser + axiom auditor
                    |
                    v
          JSON report and artifacts
```

The model adapter is optional for `check-project`. It is required only for `formalize-and-check`. The runner and auditor are always required.

### 3.2 Component responsibilities

| Component | Responsibility | Must not do |
|---|---|---|
| `cli` | Parse arguments, select a subcommand, and print a stable JSON report. | Hide errors or silently change trust mode. |
| `request` | Validate the specification, criteria, limits, paths, and policy with Serde types. | Execute project configuration or trust model-generated JSON. |
| `workspace` | Discover the project root, toolchain, Lake configuration names, module layout, and dependency manifest as data. | Run `lakefile.lean` on the host for an untrusted project. |
| `model` | Build prompts, call a provider behind a trait, and return candidate source plus metadata. | Modify project files or decide that a proof is correct. |
| `runner` | Construct argument vectors, set a clean environment, enforce timeouts, capture output, and terminate process groups. | Invoke a shell with interpolated input or run untrusted code on the host. |
| `diagnostics` | Parse Lean JSON messages, normalize severity and source locations, and preserve raw output. | Treat warning-free output or exit code zero as sufficient proof. |
| `audit` | Generate or consume axiom reports, compare them with the allowed set, and audit every generated theorem. | Ignore transitive dependencies or accept unknown axioms silently. |
| `sandbox` | Select Lake's supported sandbox or an external isolated worker and verify that isolation is active. | Offer a silent no-sandbox fallback for untrusted input. |
| `report` | Serialize statuses, diagnostics, attempts, hashes, commands, durations, and limitations. | Expose API keys, tokens, or other secrets. |

Keep the runner behind a small trait so tests can use a fake runner. The production runner should use `std::process::Command` with an argument array for the MVP. Do not introduce an async runtime until there is a measured need.

### 3.3 Trust modes

Implement three explicit modes:

- `trusted`: the caller has approved host execution of the project and its dependencies. This mode must still enforce resource limits and must not expose secrets unnecessarily.
- `untrusted`: the default. Do not run `lake`, `lean`, a Lake configuration, or a candidate on the host. Use Lake's supported sandbox or a separately validated container or virtual-machine worker.
- `auto`: discover capabilities, but never fall back to host execution when sandboxing is unavailable. Return `unsupported` with the missing capability.

Both the project and the generated candidate are untrusted unless the caller explicitly establishes otherwise. A model-generated candidate is not made safe by being short or by appearing in a temporary directory.

### 3.4 Why subprocesses first

Use subprocesses for the MVP because they provide a clear process boundary, make timeouts and cleanup possible, and avoid coupling the Rust crate to a particular Lean C ABI. Lean remains responsible for elaboration and kernel checking. Rust is responsible for orchestration, isolation, diagnostics, policy, and reporting.

Revisit FFI only after the subprocess design has a measured bottleneck and a pinned toolchain has a tested native integration. A persistent LSP client is another possible later optimization, but it adds protocol and worker lifecycle complexity. The server documentation shows that imported modules require compiled artifacts and that diagnostics can arrive incrementally.[9]

## 4. Request and report contracts

### 4.1 Input JSON

Use a versioned JSON request as the canonical input for automation. The CLI may also read a text specification and a criteria file, but it should convert them into this structure before processing.

```json
{
  "schema_version": 1,
  "project": "/work/example",
  "specification": "For every list of natural numbers, reversing it twice returns the original list.",
  "criteria": [
    {
      "id": "reverse_involution",
      "text": "The generated theorem must state the involution property for the project's reverse function."
    }
  ],
  "mode": "formalize_and_check",
  "trust": "trusted",
  "allowed_imports": ["Example.Basic"],
  "forbidden_constructs": ["sorry", "axiom", "native_decide", "run_tac"],
  "limits": {
    "timeout_seconds": 120,
    "max_attempts": 4,
    "max_output_bytes": 10485760
  },
  "output_dir": "/tmp/lean-verify-result"
}
```

Validate all fields before starting a model call or subprocess. Reject unknown schema versions, negative limits, excessive limits, paths outside an allowed root, and contradictory trust settings. The example uses trusted mode only to illustrate the schema; untrusted is the safer default for real callers.

Include optional fields for a reference formal statement, allowed axioms, required declarations, and a human approval token. Do not accept a model-generated approval token as proof of human approval.

### 4.2 Output JSON

Emit one JSON object on stdout when `--json` is requested. Keep human progress messages on stderr so they cannot corrupt the JSON stream.

```json
{
  "schema_version": 1,
  "status": "formally_verified",
  "verification_level": "formally_verified",
  "verified_scope": "formal_only",
  "project": {
    "root": "/work/example",
    "toolchain": "pinned-by-project",
    "source_hash": "sha256:..."
  },
  "specification_hash": "sha256:...",
  "generated": {
    "path": "/tmp/lean-verify-result/candidate.lean",
    "sha256": "sha256:...",
    "attempt": 2
  },
  "checks": {
    "project_build": "passed",
    "lean_acceptance": "passed",
    "axiom_audit": {
      "result": "passed",
      "allowed": ["propext", "Classical.choice", "Quot.sound"],
      "observed": ["propext"]
    }
  },
  "semantic_alignment": "not_checked",
  "diagnostics": [],
  "attempts": [
    {
      "attempt": 1,
      "result": "failed",
      "reason": "unknown identifier",
      "diagnostic_count": 1
    }
  ],
  "limits": {
    "timeout_seconds": 120,
    "max_attempts": 4
  }
}
```

The report must include enough information to reproduce the result:

- The exact project, specification, criteria, policy, and generated source hashes.
- The Lean and Lake versions or toolchain identifiers actually used.
- The argument vectors, working directories, exit codes, durations, and output sizes for each subprocess.
- Every candidate attempt and the reason it was rejected.
- The observed axioms for every generated theorem, not only a summary count.
- The semantic alignment result and the reason it is pending, approved, or rejected.
- A clear statement of any check that was skipped.

Do not put secrets in the report. Redact environment values and provider credentials before logging.

### 4.3 Exit codes

Use stable exit codes for automation:

| Code | Meaning |
|---|---|
| 0 | `verified` for the full requested scope, or `formally_verified` when the request explicitly asks for formal-only verification. Inspect the status field. |
| 1 | A formal check failed. |
| 2 | Invalid command-line input or request schema. |
| 3 | Ambiguous or unsupported request, or semantic approval is pending when full conformance was requested. |
| 4 | Infrastructure, model, or I/O error. |
| 5 | Required sandbox or isolation was unavailable. |

A failed model call is not a failed proof. A timeout is not a failed proof. An unavailable sandbox is not permission to run on the host.

## 5. Formalization and repair loop

Implement the following loop as a state machine with explicit states. Do not hide retries inside a model provider.

### Step 1: Validate and classify the request

Check the schema, trust mode, resource limits, allowed imports, forbidden constructs, and output directory. If the natural-language specification is too vague to identify a formal target, return `ambiguous` with a list of missing decisions. Examples of missing decisions include the type of a function, the meaning of “fast”, the intended quantifiers, and whether an edge case is included.

### Step 2: Discover project context without executing it

Read the project layout and configuration as data. Record the toolchain, Lake configuration format, dependency manifest, and relevant module names. For a trusted project, you may ask Lake for its environment. For an untrusted project, perform any configuration elaboration inside the sandbox.

Build a bounded context for the model. Include only relevant declarations, imports, and signatures. Cap context size and do not dump an entire repository into the prompt by default.

### Step 3: Construct a constrained prompt

The prompt must contain:

- The original specification and each criterion.
- The exact project context and allowed imports.
- The required declaration names and types, when known.
- The forbidden constructs and axiom policy.
- The required output format.
- An instruction to return source code, not a claim of correctness.
- An instruction to identify assumptions and unresolved ambiguities.

Require the model to produce a complete candidate module and a separate `formal_statement` field containing the exact declaration signature or a stable reference to it. Keep the statement separate from the proof body so a reviewer can inspect the meaning without parsing a tactic proof.

The prompt must also make clear that the runner owns the module namespace and the audit harness. The model may propose declarations, but it must not choose or suppress the `#print axioms` commands.

### Step 4: Validate the candidate envelope

Parse the model response as data. Require a source field and optional metadata fields. If the response is malformed, count it as a failed attempt and ask for a corrected response within the retry budget. Never execute arbitrary text from the response.

Write the candidate to a unique temporary file. Do not overwrite a project file. Record its hash and the model metadata needed for reproducibility. Wrap the proposed declarations in a runner-owned namespace and append the audit commands in the runner. Never accept a model-supplied axiom report as evidence.

### Step 5: Run deterministic checks

For a trusted project, the normal sequence is:

1. Build the required project targets with Lake.
2. Run Lean on the candidate in the project's Lake environment with JSON diagnostics enabled.
3. Parse errors and warnings according to policy.
4. Generate `#print axioms` checks for every generated theorem and helper theorem.
5. Compare the observed axioms with the allowed set.
6. Optionally run `lean4checker` or Lake's external checker workflow when the pinned toolchain supports it and the trust boundary is valid.

For an untrusted project, use only the validated sandbox workflow. Do not substitute the trusted sequence.

### Step 6: Repair with diagnostics

If Lean rejects the candidate, send the candidate, diagnostics, and original criteria back to the model for a bounded repair attempt. Include the previous failure reason so the model does not repeat the same mistake. Preserve every attempt in the report.

Stop after `max_attempts`, after a timeout, or when the candidate violates a hard policy. Never respond to a proof failure by adding `sorry` or a new axiom.

### Step 7: Select a candidate conservatively

If several candidates pass, prefer the one with the fewest added assumptions, the smallest semantic change, and the clearest mapping to the criteria. Do not use majority vote as a correctness proof. If the candidates disagree about meaning and no reference is available, return `ambiguous` for semantic review even if one or more compile.

### Step 8: Separate formal and semantic verdicts

A candidate that passes Lean and the axiom audit receives a formal verdict and, when semantic approval is still pending, a top-level status of `formally_verified` with `verified_scope` set to `formal_only`. Natural-language conformance remains `not_checked` unless one of these conditions holds:

- A human reviewer approved the formal statement against the specification.
- A trusted reference formal statement was supplied and machine-checked equivalence proofs passed in both directions.
- A more specific, validated semantic checker was configured and its result is reported with its own limitations.

For reference-based equivalence, require both `Candidate → Reference` and `Reference → Candidate`. Audit those proofs with the same axiom policy. This establishes equivalence to the reference, not automatic truth of the reference itself.

### Step 9: Emit artifacts and stop

Write the candidate, diagnostics, axiom report, and JSON result to the output directory. Return a nonzero exit code for every non-`verified` result. Do not leave a background process running after the command exits.

## 6. Verification policies

### 6.1 Build and diagnostic policy

- Require the project build to pass when the request asks to verify the project.
- Treat Lean errors as failures.
- Treat `sorry` warnings in generated code as failures even if the process exits successfully.
- Report pre-existing project warnings separately. Do not silently redefine a project that already has warnings as fully clean.
- Parse JSON diagnostics where supported, but retain raw stdout and stderr for debugging.
- Do not rely on a single exit code. Use diagnostics and the axiom audit as independent evidence.[4][10]
- Do not use `#eval` as a proof of a theorem. The language server and compiler can differ in evaluation behavior, and `#eval` can execute code.[20]

### 6.2 Generated-code policy

Start with a denylist for generated source and make it configurable for later, less strict modes. The initial strict policy should reject:

- `sorry` and `admit`.
- New `axiom` declarations.
- `native_decide`, `decide +native`, and `bv_decide`.
- `run_tac`, `initialize`, and other metaprogramming constructs in generated code.
- `unsafe`, `partial`, `extern`, and `implemented_by` in generated code.
- Direct IO or process execution in generated code.
- Options that disable kernel checking or trust native evaluation, including the corresponding `debug.skipKernelTC` and `trustEvalAsAxioms` settings when present in the pinned toolchain.
- Unbounded resource options that disable useful limits.

Validate the exact syntax and option names against the pinned Lean version. The denylist is defense in depth, not a security boundary. Imported code and macros can hide behavior that a text scan does not reveal.

### 6.3 Axiom policy

For strict generated proofs, use this default allowed set:

```text
propext
Classical.choice
Quot.sound
```

Audit every generated theorem and every generated helper theorem. `#print axioms` reports transitive dependencies, so a safe top-level theorem can still depend on an unsafe helper.[4][5]

Reject `sorryAx`, custom axioms, and native-evaluation axioms in strict mode. If an existing project already uses custom axioms, record a baseline and require an explicit policy decision. Do not silently inherit them into a new verified result.

A result of “no axioms” is acceptable, but it is not required. The three standard axioms are allowed by the default policy. Native evaluation is not allowed merely because it is faster.[5][6]

### 6.4 Semantic policy

Track these properties separately for each criterion:

- Whether the formal statement introduces extra hypotheses.
- Whether it omits hypotheses or conditions from the specification.
- Whether it changes quantifiers, domains, or edge cases.
- Whether it weakens or strengthens the requested property.
- Whether it uses the intended project definitions.
- Whether the meaning was approved by a human or a trusted reference.

A candidate with a changed meaning must not receive an unqualified `verified` result for the natural-language request. It may receive a formal verdict for the statement that Lean actually checked.

### 6.5 Security policy

For untrusted input, enforce all of the following:

- No host elaboration of project configuration, project modules, dependencies, or generated candidates.
- No network access during the build or proof check. Dependency resolution, if required, must be a separate controlled setup step.
- Read-only source mounts and a disposable writable directory for build outputs.
- An unprivileged user, no unnecessary capabilities, and no access to the caller's home directory or credentials.
- CPU, memory, process-count, output-size, and wall-clock limits.
- Process-group cleanup so child processes cannot survive the verification command.
- No shell command strings. Pass an executable and an argument vector.
- No symlink or path traversal outside the approved project and output roots.
- No secrets in the environment of the isolated worker.

Prefer Lake's supported sandbox when the pinned toolchain provides it.[7][8] If it is unavailable, use a separately tested container or virtual-machine worker. Never use an `--inadvisably-no-sandbox` style fallback for untrusted input.

The model provider call occurs outside the isolated Lean worker. Give it least privilege and do not send credentials or unrelated project files to it.

### 6.6 Resource and cache policy

Suggested starting limits, to be tuned after profiling rather than treated as measured requirements:

- Four model repair attempts per request.
- 120 seconds per candidate Lean invocation.
- 600 seconds for an initial project build.
- 10 MiB maximum captured output per subprocess.
- A bounded model context and a bounded number of candidates.
- One verification attempt at a time initially, with a configurable concurrency limit later.

Lean exposes memory and allocation-related command-line controls,[10] but operating-system limits and process supervision are still required. A Lean option alone does not contain all child processes or all resource use.

Cache only deterministic verification results. Include the project source hash, dependency manifest hash, toolchain identifier, candidate source hash, and policy hash in the cache key. Do not reuse a `verified` result after any of those inputs changes. Model-generated text is not a stable cache key unless the request also records the model and generation parameters.

## 7. Suggested repository layout

Use a small Cargo project with explicit modules:

```text
Cargo.toml
src/
  main.rs
  cli.rs
  request.rs
  workspace.rs
  model.rs
  runner.rs
  diagnostics.rs
  audit.rs
  sandbox.rs
  report.rs
tests/
  request_tests.rs
  diagnostics_tests.rs
  audit_tests.rs
  runner_tests.rs
  end_to_end_tests.rs
  security_tests.rs
fixtures/
  trusted_project/
  failing_project/
  sorry_project/
  custom_axiom_project/
  native_project/
  malicious_project/
```

Reasonable initial dependencies are `clap` for arguments, `serde` and `serde_json` for contracts, `thiserror` for errors, `tempfile` for temporary artifacts, and `sha2` for content hashes. Add an HTTP client only when a real model provider is required. Add platform-specific process or sandbox crates only when the corresponding security tests require them.

Keep provider credentials in environment variables or a secret manager outside the repository. Do not commit credentials, `.lake` build products, or large generated artifacts. Add a `.gitignore` for those files.

## 8. Implementation phases and stop gates

### Phase 0: Pin and probe the toolchain

1. Choose one Lean toolchain and one Rust stable toolchain for the first CI job.
2. Install them in CI using the project's normal toolchain manager.
3. Run and record `lean --version`, `lake --version`, `lean --help`, `lake help check`, and `lake help comparator` where available.
4. Build a minimal trusted Lake fixture and run a candidate through `lake build` and `lake env lean --json`.
5. Probe the sandbox workflow with a fixture that attempts to write a marker file outside the project.

**Stop gate:** if the Lean toolchain cannot be installed or the basic build cannot be reproduced, stop before implementing the runner. If untrusted support is required and no sandbox can be validated, return `unsupported` for that mode rather than weakening isolation.

### Phase 1: CLI and request validation

Write tests first for:

- Valid request parsing.
- Unknown schema versions.
- Missing project paths.
- Invalid limits.
- Contradictory trust settings.
- CLI help and JSON output.

Then implement the smallest CLI and request types needed to pass those tests.

**Acceptance:** `cargo test` passes, invalid input exits with code 2, and no project code is executed during parsing.

### Phase 2: Trusted project runner

Write an integration test with a valid fixture and an invalid fixture. Observe both tests fail before implementing the runner. Then implement project discovery, subprocess execution, output capture, and diagnostic parsing.

**Acceptance:**

- The valid fixture produces a passing build result.
- The invalid fixture produces a formal failure.
- Timeout tests terminate the child process.
- Commands are argument vectors, not shell strings.
- Raw diagnostics are preserved in the report.

### Phase 3: Axiom audit and strict report

Add fixtures for a complete proof, a proof with `sorry`, a custom axiom, and native evaluation. Write failing tests for each forbidden case before implementing the audit.

**Acceptance:**

- A complete proof using only allowed axioms can pass.
- `sorryAx`, custom axioms, and native axioms fail strict mode.
- Every generated theorem appears in the audit.
- The report contains the observed axiom set and the policy result.

### Phase 4: Untrusted project support

Implement this phase only with a real isolation boundary. Test malicious Lake configuration and malicious Lean initializers. The test must prove that a marker file outside the sandbox is not created and that no host process elaborates the fixture.

**Stop gate:** if the sandbox cannot be validated, keep untrusted mode explicitly unsupported. Do not proceed to a model pipeline that assumes untrusted projects work.

### Phase 5: Model adapter and formalization loop

Use a fake model adapter in tests. Return one valid candidate, one candidate with an unknown identifier, and one candidate with `sorry`. Test the complete request-to-report path without a real API.

**Acceptance:**

- The valid candidate passes end to end in trusted mode.
- Diagnostics drive a bounded repair attempt.
- The `sorry` candidate is rejected.
- The retry limit is enforced.
- The report distinguishes formal verification from semantic alignment.

A real provider smoke test is optional and requires credentials supplied outside the repository.

### Phase 6: Semantic alignment and evaluation

Add a reference formal statement to selected fixtures. Implement optional bidirectional equivalence checks and a human review record. Build a small evaluation dataset with natural-language statements, trusted reference Lean statements, criteria, and expected formal and semantic labels.

**Acceptance:** a candidate that compiles but weakens the reference statement is not reported as semantically aligned. Report compile rate, proof rate, semantic alignment rate, and end-to-end rate separately.

### Phase 7: Hardening and performance

Add cache invalidation tests, parser fuzz tests, concurrency limits, reproducibility tests, and CI checks. Profile before adding LSP, FFI, or an external checker.

**Acceptance:** repeated runs with identical inputs produce identical verdicts, changed inputs invalidate cached results, and no test leaves a child process running.

## 9. Test plan

### 9.1 Unit tests

Test each pure component independently:

- Request deserialization and validation.
- Path and symlink validation.
- Argument-vector construction.
- JSON diagnostic parsing, including malformed lines and warning severities.
- Axiom list parsing and policy comparison.
- Report serialization and redaction.
- Cache key construction and invalidation.
- Retry state transitions.

Use real temporary files for filesystem behavior. Use a fake runner only when testing orchestration, not when claiming that Lean integration works.

### 9.2 Lean integration fixtures

Create small Lake fixtures for:

1. A valid theorem such as `True` proved by `trivial`.
2. An invalid theorem such as `False` proved by `trivial`.
3. A theorem with `sorry`.
4. A theorem depending on a custom axiom.
5. A theorem using `native_decide`.
6. A project with a pre-existing warning.
7. A project with a malicious `initialize` block that writes a marker file.
8. A project with a malicious `lakefile.lean` that attempts the same marker write.
9. A missing toolchain or malformed Lake configuration.
10. A candidate that exceeds a test timeout.

Do not run the malicious fixtures on the host except inside the validated sandbox test harness.

### 9.3 End-to-end tests

Run the actual CLI against the fixtures and inspect the JSON report:

```text
cargo run -- check-project --project fixtures/trusted_project --json
cargo run -- check-project --project fixtures/failing_project --json
cargo run -- formalize-and-check --project fixtures/trusted_project --spec fixtures/spec.txt --model fake --json
```

Check the exit code, status, diagnostics, generated source hash, axiom audit, and semantic alignment field. Do not accept a test that only checks that the command ran.

### 9.4 Security tests

The security suite must verify:

- A malicious project cannot write a host marker file.
- A malicious project cannot read a host secret file.
- The isolated environment does not contain caller credentials.
- Network access is disabled during the build and check.
- A symlink cannot escape the approved roots.
- A timeout kills the whole process group.
- No-sandbox mode is never selected silently for untrusted input.

If a test cannot be run on the current platform, mark it as not run and return `unsupported` for the affected mode.

### 9.5 Evaluation metrics

For a benchmark dataset, report at least:

- `compile_rate`: candidates accepted by Lean divided by candidates attempted.
- `proof_rate`: complete proofs passing the axiom policy divided by formalizable tasks.
- `semantic_alignment_rate`: approved faithful formalizations divided by evaluated tasks.
- `end_to_end_rate`: tasks with both formal and semantic approval divided by all tasks.
- `false_accept_rate`: incorrect or unfaithful candidates accepted by the strict pipeline. Negative fixtures should drive this toward zero.
- `timeout_rate` and `infrastructure_error_rate`.

Do not report a single “accuracy” number that hides these distinctions. Keep a validation split for prompt and policy tuning and a separate test split for final evaluation.

## 10. Definition of done

The MVP is done only when all of the following are true:

- The Rust project builds, formats, lints, and passes its test suite.
- A trusted valid project and a trusted invalid project produce the expected statuses and exit codes.
- A generated candidate with `sorry`, a custom axiom, or native evaluation is rejected in strict mode.
- The JSON report contains the required provenance, diagnostics, attempts, and axiom evidence.
- The fake-model formalization loop completes with bounded retries.
- Untrusted mode either passes the sandbox security tests or is explicitly reported as unsupported.
- No untrusted project code is elaborated on the host.
- The documentation states that natural-language semantic alignment is not automatic.
- No background processes or unbounded resource use remain after a run.

Stop and ask for a decision instead of expanding scope when any of these conditions occurs:

- The required Lean toolchain is unavailable.
- Untrusted support is requested but no isolation mechanism can be validated.
- The specification does not determine a formal target.
- No trusted reference or human reviewer is available for a semantic claim.
- A model cannot produce a candidate within the retry and resource budget.

## 11. Decisions to confirm before implementation

The recommended defaults above are sufficient to start, but confirm these product decisions:

1. Does “verify a project's code” mean a successful build, existing proofs, generated properties, or natural-language conformance?
2. Which Lean toolchain and operating systems must be supported initially?
3. Are target projects trusted, untrusted, or both?
4. Which model provider, if any, will generate candidates?
5. Is human approval required before a formalization is accepted?
6. Should generated code be written back into the project, or kept only in result artifacts?
7. Is an external checker such as `lean4checker`, `lake check`, or `comparator` mandatory?
8. Is this a general Lean verifier, or a generalization of the existing PyTorch shape verifier? If it is the latter, preserve the project-specific shape-model boundary and the earlier brief's operation, batching, LoRA, and LSP requirements.

Do not silently resolve these decisions in a way that weakens the trust or semantic guarantees.

## Sources

[1] https://lean-lang.org/doc/reference/latest/Build-Tools-and-Distribution/Lake · Lean Language Reference: Lake
[2] https://lean-lang.org/doc/reference/latest/Build-Tools-and-Distribution/Managing-Toolchains-with-Elan · Lean Language Reference: Managing Toolchains with Elan
[3] https://lean-lang.org/doc/reference/latest/Elaboration-and-Compilation · Lean Language Reference: Elaboration and Compilation
[4] https://lean-lang.org/doc/reference/latest/ValidatingProofs · Lean Language Reference: Validating a Lean Proof
[5] https://lean-lang.org/doc/reference/latest/Axioms · Lean Language Reference: Axioms
[6] https://lean-lang.org/doc/reference/latest/Tactic-Proofs/Tactic-Reference · Lean Language Reference: Tactic Reference
[7] https://raw.githubusercontent.com/leanprover/lean4/master/src/lake/Lake/CLI/Help.lean · Lean 4 source: Lake CLI help
[8] https://raw.githubusercontent.com/leanprover/lean4/master/src/lake/Lake/CLI/Check.lean · Lean 4 source: Lake check implementation
[9] https://github.com/leanprover/lean4/blob/master/src/Lean/Server/README.md · Lean 4 source: Language server design
[10] https://raw.githubusercontent.com/leanprover/lean4/master/src/Lean/Shell.lean · Lean 4 source: Lean command-line shell
[11] https://lean-lang.org/doc/reference/latest/Run-Time-Code/Foreign-Function-Interface · Lean Language Reference: Foreign Function Interface
[12] https://github.com/leanprover/lean4/blob/master/tests/lake/examples/reverse-ffi/README.md · Lean 4 source: Reverse FFI example
[13] https://github.com/jcreinhold/lean-rs · lean-rs: Rust bindings for Lean 4
[14] https://github.com/ammkrn/nanoda_lib · nanoda_lib: external Lean type checker in Rust
[15] https://github.com/digama0/lean4lean · lean4lean: external Lean kernel checker
[16] https://lean-lang.org/eval · Lean AI formalization leaderboard
[17] https://aclanthology.org/2025.emnlp-main.907 · Reliable Evaluation and Benchmarks for Statement Autoformalization
[18] https://arxiv.org/html/2406.07222v1 · Improving Autoformalization using Type Checking
[19] https://papers.neurips.cc/paper_files/paper/2025/file/72dad95a24fae750f8ab1cb3dab5e58d-Paper-Conference.pdf · miniF2F-Lean Revisited
[20] https://lean-lang.org/doc/reference/latest/Interacting-with-Lean · Lean Language Reference: Interacting with Lean
