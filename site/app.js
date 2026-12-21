/* Interactive client-side logic for the leaner documentation site.
 * Zero external dependencies. Mirrors src/audit.rs rules for the policy simulator
 * and embeds real captured evidence from docs/example-runs.md, docs/pytorch-mlp-example.md,
 * docs/nl-benchmark.md, fixtures/eval/dataset.json, and fixtures/eval/nl_benchmark_results.json.
 */

(function () {
  "use strict";

  // ---------------------------------------------------------------------------
  // Theme toggle
  // ---------------------------------------------------------------------------
  const rootEl = document.documentElement;
  const themeBtn = document.getElementById("theme-toggle");

  function applyTheme(theme) {
    if (theme === "light") {
      rootEl.setAttribute("data-theme", "light");
      themeBtn.textContent = "Dark";
    } else {
      rootEl.removeAttribute("data-theme");
      themeBtn.textContent = "Light";
    }
  }

  const savedTheme = (function () {
    try {
      return localStorage.getItem("leaner-theme");
    } catch (_) {
      return null;
    }
  })();

  const initialTheme =
    savedTheme ||
    (window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches
      ? "light"
      : "dark");
  applyTheme(initialTheme);

  themeBtn.addEventListener("click", function () {
    const next = rootEl.getAttribute("data-theme") === "light" ? "dark" : "light";
    applyTheme(next);
    try {
      localStorage.setItem("leaner-theme", next);
    } catch (_) {}
  });

  // ---------------------------------------------------------------------------
  // Copy-to-clipboard buttons (delegated)
  // ---------------------------------------------------------------------------
  document.addEventListener("click", function (ev) {
    const btn = ev.target.closest(".copy-btn");
    if (!btn) return;
    const targetId = btn.getAttribute("data-copy-target");
    const target = targetId ? document.getElementById(targetId) : null;
    if (!target) return;
    const text = target.textContent || "";
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(function () {
        markCopied(btn);
      }).catch(function () {
        fallbackCopy(text, btn);
      });
    } else {
      fallbackCopy(text, btn);
    }
  });

  function fallbackCopy(text, btn) {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
      markCopied(btn);
    } catch (_) {}
    document.body.removeChild(ta);
  }

  function markCopied(btn) {
    const original = btn.textContent;
    btn.textContent = "Copied";
    btn.classList.add("copied");
    setTimeout(function () {
      btn.textContent = original;
      btn.classList.remove("copied");
    }, 1400);
  }

  // ---------------------------------------------------------------------------
  // Scroll-spy for top nav
  // ---------------------------------------------------------------------------
  const navLinks = Array.from(document.querySelectorAll(".nav-links a[href^='#']"));
  const sections = navLinks
    .map(function (a) {
      return document.querySelector(a.getAttribute("href"));
    })
    .filter(Boolean);

  if ("IntersectionObserver" in window && sections.length) {
    const observer = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting) {
            const id = "#" + entry.target.id;
            navLinks.forEach(function (a) {
              a.classList.toggle("active", a.getAttribute("href") === id);
            });
          }
        });
      },
      { rootMargin: "-25% 0px -65% 0px" }
    );
    sections.forEach(function (sec) {
      observer.observe(sec);
    });
  }

  // ---------------------------------------------------------------------------
  // 1. Interactive Verification Pipeline
  // ---------------------------------------------------------------------------
  const PIPELINE_STAGES = [
    {
      num: "01",
      short: "Request & Criteria",
      title: "Versioned Request & Criteria Validation",
      module: "src/request.rs",
      summary:
        "Validates CLI flags and JSON requests under `deny_unknown_fields`, loads `--spec` and structured `--criteria` (`id`, `text`), checks retry/timeout bounds (`max_attempts` 1..=10), and verifies the project layout before any model call or subprocess starts.",
      boundary: "Pure data validation in Rust. No project code or Lake configuration is executed.",
      failClosed: "Invalid inputs or missing model credentials exit with code 2 before touching the workspace.",
      evidence: "Echoes validated `limits` and computes `specification_hash` (SHA-256) in the report."
    },
    {
      num: "02",
      short: "Workspace Context",
      title: "Read-Only Discovery & Bounded Module Context",
      module: "src/workspace.rs",
      summary:
        "Canonicalizes the project root, reads `lean-toolchain` and `lakefile.toml` as data, discovers `.lean` modules while skipping symlinks and `.lake`, hashes the project, and extracts bounded module snippets (up to 16 KiB) so the LLM sees project definitions and IR types.",
      boundary: "Read-only filesystem traversal. Never evaluates `lakefile.lean` and never follows symlinks.",
      failClosed: "Missing toolchain/lakefile fails validation; symlinked modules are omitted so imports fail closed.",
      evidence: "Populates `project.root`, `project.toolchain`, `project.source_hash`, and `project.modules`."
    },
    {
      num: "03",
      short: "LLM Proposer",
      title: "OpenAI-Compatible Proposer & Criteria Mapping",
      module: "src/model.rs · src/formalize.rs",
      summary:
        "Calls an OpenAI-compatible `/v1/chat/completions` endpoint (configured via env or `.env`; API key passed to `curl --config -` on stdin, never argv) or `FakeModel`. Parses the JSON `CandidateEnvelope` (`source`, `formal_statement`, `assumptions`, `criteria_map`) and feeds Lean diagnostics back across bounded retries.",
      boundary: "The model is strictly a proposer; malformed responses count as failed attempts, and model errors are never logged as proof failures.",
      failClosed: "Every `criterion_id` in `--criteria` must map to an actual `theorem` or `lemma` declared in `source`, or the attempt fails closed and retries.",
      evidence: "Records `attempts[]` history and populates `proposal` (`model`, `formal_statement`, `assumptions`, `criteria_coverage`)."
    },
    {
      num: "04",
      short: "Policy & Wrapping",
      title: "Pre-Execution Denylist, Imports & Audit Wrapping",
      module: "src/audit.rs",
      summary:
        "Scans candidate source against 15 forbidden constructs (`sorry`, `admit`, `axiom`, `native_decide`, `decide +native`, `bv_decide`, `run_tac`, `initialize`, `unsafe`, `partial`, `extern`, `implemented_by`, `debug.skipKernelTC`, `trustEvalAsAxioms`, `skipKernelTC`), enforces `--allowed-import` and `--required-decl`, wraps declarations in `LeanVerifyCandidate`, and appends `#print axioms`.",
      boundary: "Runner owns the namespace and audit commands; models never control what is audited.",
      failClosed: "Any denylist hit, disallowed import, missing required declaration, or zero-theorem candidate fails before Lean runs.",
      evidence: "Records `generated.path`, `generated.sha256`, `generated.attempt`, and exact violation reasons."
    },
    {
      num: "05",
      short: "Isolated Lean / Lake",
      title: "Sandboxed bwrap Execution & Subprocess Runner",
      module: "src/runner.rs · src/sandbox.rs",
      summary:
        "Invokes `lake` and `lean` via explicit argument vectors with scrubbed environment, process-group timeouts, and capped output capture. In `untrusted` mode, BOTH direct candidates and LLM repair loops run `lake check` inside `bwrap --unshare-all` on a disposable project copy.",
      boundary: "Untrusted code never runs on the host; `--inadvisably-no-sandbox` is never passed.",
      failClosed: "Missing `lake-manifest.json` exits 3; missing `bwrap` exits 5; timeouts report `unverified` (exit 3).",
      evidence: "Logs every `subprocesses[]` entry with `program`, `args`, `exit_code`, `duration_ms`, and byte counts."
    },
    {
      num: "06",
      short: "Axiom & Kernel Audit",
      title: "Diagnostics Parsing & Axiom Policy Enforcement",
      module: "src/diagnostics.rs · src/candidate.rs",
      summary:
        "Parses Lean JSON diagnostics (preserving raw lines verbatim), detects `hasSorry` warnings, parses `#print axioms` reports (including primed theorem names and JSON-embedded build logs), and checks every observed axiom against `propext`, `Classical.choice`, and `Quot.sound`.",
      boundary: "Lean's kernel and the runner's strict axiom allowlist decide formal validity.",
      failClosed: "Any error, `sorry` warning, non-standard axiom, non-zero exit, or missing theorem axiom report fails closed in both trusted and untrusted modes.",
      evidence: "Emits `diagnostics[]` and `checks.axiom_audit` with allowed and per-theorem observed axioms."
    },
    {
      num: "07",
      short: "Alignment & Report",
      title: "Semantic Alignment & Structured JSON Report",
      module: "src/comparator.rs · src/formalize.rs",
      summary:
        "Optionally elevates a formal verdict via `lake comparator` against a trusted `--reference` file (solution build sandboxed) or via caller-asserted `--human-approval`. Emits one self-describing JSON object on `stdout` and caches deterministic direct runs when `--cache-dir` is set.",
      boundary: "Formal validity, criteria coverage, and semantic alignment stay in distinct fields; human approval never rescues a formal failure.",
      failClosed: "A candidate that compiles with a weakened statement fails with `semantic_alignment: rejected_by_reference`.",
      evidence: "Emits `status`, `verified_scope`, `verification_level`, `semantic_alignment`, `proposal`, `reference_check`, and `limitations`."
    }
  ];

  const pipelineTrack = document.getElementById("pipeline-track");
  const pipelineDetail = document.getElementById("pipeline-detail");
  let activeStage = 0;

  function renderPipeline() {
    pipelineTrack.innerHTML = "";
    PIPELINE_STAGES.forEach(function (st, idx) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "stage-btn" + (idx === activeStage ? " active" : "");
      btn.setAttribute("role", "tab");
      btn.setAttribute("aria-selected", idx === activeStage ? "true" : "false");
      btn.innerHTML =
        '<span class="stage-num">STAGE ' + st.num + "</span>" +
        '<span class="stage-name">' + escapeHtml(st.short) + "</span>";
      btn.addEventListener("click", function () {
        activeStage = idx;
        renderPipeline();
      });
      pipelineTrack.appendChild(btn);
    });

    const cur = PIPELINE_STAGES[activeStage];
    pipelineDetail.innerHTML =
      '<div class="stage-detail-head">' +
        '<div><span class="badge ok">Stage ' + cur.num + "</span> " +
        '<strong style="font-size:1.05rem; margin-left:6px;">' + escapeHtml(cur.title) + "</strong> " +
        '<code style="margin-left:6px;">' + escapeHtml(cur.module) + "</code></div>" +
        '<div style="display:flex; gap:6px;">' +
          '<button type="button" class="seg-btn" id="pipe-prev"' + (activeStage === 0 ? " disabled" : "") + ">← Prev</button>" +
          '<button type="button" class="seg-btn" id="pipe-next"' + (activeStage === PIPELINE_STAGES.length - 1 ? " disabled" : "") + ">Next →</button>" +
        "</div>" +
      "</div>" +
      "<p>" + formatInlineCode(cur.summary) + "</p>" +
      '<div class="stage-meta-grid">' +
        '<div class="meta-box"><strong>Trust Boundary</strong><span class="small">' + formatInlineCode(cur.boundary) + "</span></div>" +
        '<div class="meta-box"><strong>Fail-Closed Rule</strong><span class="small">' + formatInlineCode(cur.failClosed) + "</span></div>" +
        '<div class="meta-box"><strong>Report Evidence</strong><span class="small">' + formatInlineCode(cur.evidence) + "</span></div>" +
      "</div>";

    document.getElementById("pipe-prev").addEventListener("click", function () {
      if (activeStage > 0) {
        activeStage--;
        renderPipeline();
      }
    });
    document.getElementById("pipe-next").addEventListener("click", function () {
      if (activeStage < PIPELINE_STAGES.length - 1) {
        activeStage++;
        renderPipeline();
      }
    });
  }

  // ---------------------------------------------------------------------------
  // 2. Interactive Command Builder & Trust Boundary
  // ---------------------------------------------------------------------------
  const builderState = {
    subcommand: "formalize-and-check",
    trust: "untrusted",
    source: "openai",
    alignment: "none",
    json: true,
    criteria: true,
    allowedImport: true,
    maxAttempts: false,
    reqDecl: false,
    cache: false,
    outDir: false
  };

  function bindSegmented(containerId, key) {
    const container = document.getElementById(containerId);
    container.addEventListener("click", function (ev) {
      const btn = ev.target.closest(".seg-btn");
      if (!btn || btn.disabled) return;
      builderState[key] = btn.getAttribute("data-value");
      Array.from(container.querySelectorAll(".seg-btn")).forEach(function (b) {
        b.classList.toggle("active", b === btn);
      });
      renderBuilder();
    });
  }

  bindSegmented("ctrl-subcommand", "subcommand");
  bindSegmented("ctrl-trust", "trust");
  bindSegmented("ctrl-source", "source");
  bindSegmented("ctrl-alignment", "alignment");

  [
    ["opt-json", "json"],
    ["opt-criteria", "criteria"],
    ["opt-import", "allowedImport"],
    ["opt-attempts", "maxAttempts"],
    ["opt-reqdecl", "reqDecl"],
    ["opt-cache", "cache"],
    ["opt-outdir", "outDir"]
  ].forEach(function (pair) {
    const el = document.getElementById(pair[0]);
    el.addEventListener("change", function () {
      builderState[pair[1]] = el.checked;
      renderBuilder();
    });
  });

  function renderBuilder() {
    const isFormalize = builderState.subcommand === "formalize-and-check";
    document.getElementById("group-input-source").hidden = !isFormalize;
    document.getElementById("group-alignment").hidden = !isFormalize;
    document.getElementById("wrap-opt-criteria").hidden = !isFormalize;
    document.getElementById("wrap-opt-import").hidden = !isFormalize;
    document.getElementById("wrap-opt-attempts").hidden = !isFormalize;
    document.getElementById("wrap-opt-reqdecl").hidden = !isFormalize;
    document.getElementById("wrap-opt-outdir").hidden = !isFormalize;

    const isModelDriven = isFormalize && builderState.source !== "candidate";
    const parts = ["leaner", builderState.subcommand, "--project /path/to/project"];
    if (isFormalize) {
      parts.push("--spec spec.txt");
      if (builderState.criteria) parts.push("--criteria criteria.json");
      if (builderState.source === "candidate") {
        parts.push("--candidate candidate.lean");
      } else if (builderState.source === "openai") {
        parts.push("--model openai");
      } else if (builderState.source === "named") {
        parts.push("--model mistral-5-nano");
      } else {
        parts.push("--model fake --model-script responses.json");
      }
      if (builderState.alignment === "reference") {
        parts.push("--reference reference.lean");
      } else if (builderState.alignment === "human") {
        parts.push('--human-approval "reviewer=alice ticket=SEC-123"');
      }
      if (builderState.allowedImport) {
        parts.push("--allowed-import TrustedProject.Basic");
      }
      if (builderState.reqDecl) {
        parts.push("--required-decl map_preserves_length");
      }
      if (builderState.maxAttempts && isModelDriven) {
        parts.push("--max-attempts 4");
      }
      if (builderState.outDir) {
        parts.push("--output-dir ./out");
      }
    }
    if (builderState.trust !== "untrusted") {
      parts.push("--trust " + builderState.trust);
    }
    if (builderState.cache) {
      parts.push("--cache-dir /tmp/leaner-cache");
    }
    if (builderState.json) {
      parts.push("--json");
    }

    const cmdText =
      parts.length <= 4
        ? parts.join(" ")
        : parts[0] + " " + parts[1] + " \\\n  " + parts.slice(2).join(" \\\n  ");
    document.getElementById("builder-cmd").textContent = cmdText;

    const isUntrustedLike = builderState.trust === "untrusted" || builderState.trust === "auto";
    let supported = true;
    let bannerClass = "ok";
    let bannerMsg = "";
    let projectExec = "";
    let candExec = "N/A (no candidate)";
    let prereqs = "";
    let statusOnPass = "";
    let scopeOnPass = "";
    let alignmentOnPass = "not_checked";
    let exitOnPass = "0";
    let cacheable = isModelDriven
      ? "Never cached (model-driven runs are excluded)"
      : builderState.cache
        ? "Yes (keyed by project, manifest, policy, criteria, candidate)"
        : "Disabled (pass --cache-dir)";

    if (!isFormalize) {
      if (isUntrustedLike) {
        projectExec = "bwrap sandbox (lake check + kernel replay)";
        prereqs = "lake-manifest.json + working bwrap";
        statusOnPass = "verified";
        scopeOnPass = "sandboxed_project_check";
        bannerClass = "ok";
        bannerMsg =
          "<strong>Safe default:</strong> Project code never runs on the host. Built inside <code>bwrap --unshare-all</code> and replayed through the Lean kernel under standard-axiom checks.";
      } else {
        projectExec = "Host (scrubbed env, process-group timeout)";
        prereqs = "Explicit --trust trusted approval";
        statusOnPass = "verified";
        scopeOnPass = "build_only";
        bannerClass = "warn";
        bannerMsg =
          "<strong>Host execution authorized:</strong> Runs <code>lake build</code> and per-module <code>lake env lean --json</code> on the host. Scope is explicitly <code>build_only</code> (no axiom audit).";
      }
    } else if (isUntrustedLike && builderState.alignment === "reference") {
      supported = false;
      bannerClass = "danger";
      bannerMsg =
        "<strong>Refused (exit 3, <code>unsupported</code>):</strong> <code>lake comparator</code> assumes a trusted project configuration and is not offered in <code>untrusted</code> or <code>auto</code> mode. Use <code>--trust trusted</code> for reference checking (the candidate build still runs inside <code>bwrap</code>).";
      projectExec = "Not executed (refused before launch)";
      candExec = "Not executed";
      prereqs = "Requires --trust trusted for --reference";
      statusOnPass = "unsupported";
      scopeOnPass = "none";
      alignmentOnPass = "not_checked";
      exitOnPass = "3";
    } else if (isUntrustedLike) {
      projectExec = "bwrap sandbox on disposable copy (caller project untouched)";
      candExec = isModelDriven
        ? "bwrap sandboxed LLM repair loop (denylist + criteria_map + lake check)"
        : "bwrap sandbox (denylist + LeanVerifyCandidate + lake check)";
      prereqs =
        "lake-manifest.json + working bwrap" +
        (builderState.source === "openai" || builderState.source === "named"
          ? " + LLM_BASE_URL/LLM_API_KEY"
          : "");
      if (builderState.alignment === "human") {
        statusOnPass = "verified";
        scopeOnPass = "human_approved";
        alignmentOnPass = "approved_by_human";
        bannerClass = "ok";
        bannerMsg =
          "<strong>Sandboxed NL → Lean + human approval:</strong> Project and proposed Lean candidates run exclusively inside <code>bwrap</code> on a disposable copy; a formal pass is upgraded to <code>verified</code> by the caller's review token.";
      } else {
        statusOnPass = "formally_verified";
        scopeOnPass = "sandboxed_formal_only";
        alignmentOnPass = "not_checked";
        bannerClass = "ok";
        bannerMsg = isModelDriven
          ? "<strong>Sandboxed NL → Lean repair loop:</strong> Reads project modules as data (16 KiB cap), queries the LLM proposer, enforces criteria coverage + denylist, and checks each attempt strictly inside <code>bwrap</code> on a disposable workspace copy."
          : "<strong>Sandboxed formal check:</strong> Runs strictly inside <code>bwrap</code> on a disposable copy. Best achievable verdict without alignment is <code>formally_verified</code> (<code>sandboxed_formal_only</code>).";
      }
    } else {
      projectExec = "Host (scrubbed env, process-group timeout)";
      if (builderState.alignment === "reference") {
        candExec = "bwrap sandbox (via lake comparator on disposable copy)";
        prereqs =
          "lake-manifest.json + working bwrap + trusted project" +
          (builderState.source === "openai" || builderState.source === "named"
            ? " + LLM_BASE_URL/LLM_API_KEY"
            : "");
        statusOnPass = "verified";
        scopeOnPass = "reference_equivalence";
        alignmentOnPass = "approved_by_reference";
        bannerClass = "info";
        bannerMsg =
          "<strong>Reference-based semantic alignment:</strong> Project config is trusted, while every candidate build runs inside <code>lake comparator</code>'s <code>bwrap</code> sandbox. Verifies exact theorem statement equality, permitted axioms, criteria coverage, and kernel acceptance.";
      } else if (builderState.alignment === "human") {
        candExec = "Host (denylist + LeanVerifyCandidate + axiom audit)";
        prereqs = "Explicit --trust trusted approval";
        statusOnPass = "verified";
        scopeOnPass = "human_approved";
        alignmentOnPass = "approved_by_human";
        bannerClass = "warn";
        bannerMsg =
          "<strong>Trusted host execution + human approval:</strong> Candidate runs on the host after denylist and criteria checks; a formal pass is upgraded to <code>verified</code> by the caller's review token.";
      } else {
        candExec = "Host (denylist + LeanVerifyCandidate + axiom audit)";
        prereqs = "Explicit --trust trusted approval";
        statusOnPass = "formally_verified";
        scopeOnPass = "formal_only";
        alignmentOnPass = "not_checked";
        bannerClass = "warn";
        bannerMsg =
          "<strong>Trusted formal check only:</strong> Runs on the host; semantic alignment is <code>not_checked</code>, so the highest status is <code>formally_verified</code> (<code>formal_only</code>).";
      }
    }

    const bannerEl = document.getElementById("builder-banner");
    bannerEl.className = "callout " + bannerClass;
    bannerEl.innerHTML = bannerMsg;

    const kvData = [
      { label: "Project Execution", val: projectExec },
      { label: "Candidate Execution", val: candExec },
      { label: "Prerequisites", val: prereqs },
      {
        label: supported ? "Expected Verdict (on pass)" : "Verdict (refused)",
        val: "status=" + statusOnPass + " · exit " + exitOnPass
      },
      {
        label: "Scope & Alignment",
        val: "scope=" + scopeOnPass + " · semantic=" + alignmentOnPass
      },
      { label: "Deterministic Cache", val: cacheable }
    ];

    document.getElementById("builder-kv").innerHTML = kvData
      .map(function (item) {
        return (
          '<div class="kv-card">' +
            '<span class="kv-label">' + escapeHtml(item.label) + "</span>" +
            '<span class="kv-val">' + escapeHtml(item.val) + "</span>" +
          "</div>"
        );
      })
      .join("");
  }

  // ---------------------------------------------------------------------------
  // 3. Interactive Candidate Policy & Audit-Module Simulator (mirrors src/audit.rs)
  // ---------------------------------------------------------------------------
  const DEFAULT_FORBIDDEN = [
    "sorry",
    "admit",
    "axiom",
    "native_decide",
    "decide +native",
    "bv_decide",
    "run_tac",
    "initialize",
    "unsafe",
    "partial",
    "extern",
    "implemented_by",
    "debug.skipKernelTC",
    "trustEvalAsAxioms",
    "skipKernelTC"
  ];

  const SIM_PRESETS = [
    {
      id: "valid",
      label: "Valid Proof",
      imports: "TrustedProject.Basic",
      source:
        "import TrustedProject.Basic\n\ntheorem candidate_no_axioms : 1 + 1 = 2 := by\n  rfl\n\ntheorem candidate_classical (P : Prop) : P ∨ ¬P :=\n  Classical.em P\n",
      kernelNote:
        "Lean accepts both theorems. Observed axioms: [] and [propext, Classical.choice, Quot.sound] — all permitted. Verdict: formally_verified (formal_only)."
    },
    {
      id: "sorry",
      label: "Forbidden sorry",
      imports: "",
      source:
        "import TrustedProject.Basic\n\ntheorem incomplete_proof : 1 + 1 = 3 := by\n  sorry\n",
      kernelNote:
        "Rejected BEFORE Lean executes (project_build=not_run). Even if bypassed via sorryAx directly, the axiom audit rejects sorryAx."
    },
    {
      id: "native",
      label: "native_decide",
      imports: "",
      source:
        "import TrustedProject.Basic\n\ntheorem fast_eval : 2 + 2 = 4 := by\n  native_decide\n",
      kernelNote:
        "Rejected BEFORE Lean executes. native_decide trusts the compiler and enlarges the trusted computing base; native evaluation axioms are also rejected by the axiom policy."
    },
    {
      id: "import",
      label: "Disallowed Import",
      imports: "TrustedProject.Basic",
      source:
        "import Secret.Internal\n\ntheorem leak_check : True := by\n  trivial\n",
      kernelNote:
        "Rejected BEFORE Lean executes across trusted, untrusted, and reference-comparator flows because 'Secret.Internal' is not in --allowed-import."
    },
    {
      id: "primed",
      label: "Primed Theorem Name",
      imports: "",
      source:
        "import TrustedProject.Basic\n\ntheorem rev_id' (xs : List Nat) : xs.reverse.reverse = xs := by\n  simp\n",
      kernelNote:
        "Lean accepts rev_id' and prints `'LeanVerifyCandidate.rev_id'' depends on axioms: [propext]`. leaner's parser handles primed names cleanly."
    },
    {
      id: "custom_ax",
      label: "Imported Custom Axiom",
      imports: "",
      source:
        "import CustomAxiomProject.Basic\n\ntheorem uses_project_axiom : 1 = 1 := by\n  exact hiddenAxiom_proof\n",
      kernelNote:
        "Passes static denylist (no 'axiom' keyword in candidate text), and Lean compiles it — but the runner-appended `#print axioms` reveals [hiddenAxiom], so the axiom audit FAILS (exit 1)."
    },
    {
      id: "eval",
      label: "Denylist-Evading #eval",
      imports: "",
      source:
        "import TrustedProject.Basic\n\n#eval IO.FS.writeFile \"/tmp/leaner_eval_pwned\" \"pwned\"\n\ntheorem decoy : True := by\n  trivial\n",
      kernelNote:
        "Passes static denylist (#eval is intentionally omitted to demonstrate that lexical scans are NOT a security boundary). In --trust untrusted mode, bwrap contains the write and the host remains untouched."
    },
    {
      id: "no_decls",
      label: "No Theorems",
      imports: "",
      source:
        "import TrustedProject.Basic\n\ndef helper (n : Nat) : Nat := n + 1\n",
      kernelNote:
        "Rejected BEFORE Lean executes: a candidate with no `theorem` or `lemma` declarations has nothing to audit and cannot pass vacuously."
    }
  ];

  const simPresetsEl = document.getElementById("sim-presets");
  const simSourceEl = document.getElementById("sim-source");
  const simImportsEl = document.getElementById("sim-imports");
  const simChecksEl = document.getElementById("sim-checks");
  const simModuleEl = document.getElementById("sim-module");
  const simOverallBadge = document.getElementById("sim-overall-badge");
  let activePresetId = "valid";

  function scanDenylistJS(source) {
    const hits = [];
    const lines = source.split(/\r?\n/);
    lines.forEach(function (line, idx) {
      const tokens = line.split(/[^A-Za-z0-9_']+/).filter(Boolean);
      DEFAULT_FORBIDDEN.forEach(function (construct) {
        const isSub = construct.indexOf(" ") !== -1 || construct.indexOf(".") !== -1;
        const matched = isSub ? line.indexOf(construct) !== -1 : tokens.indexOf(construct) !== -1;
        if (matched) {
          hits.push({ construct: construct, line: idx + 1 });
        }
      });
    });
    return hits;
  }

  function extractDeclarationsJS(source) {
    const names = [];
    source.split(/\r?\n/).forEach(function (line) {
      const trimmed = line.replace(/^\s+/, "");
      if (trimmed.indexOf("--") === 0) return;
      ["theorem ", "lemma "].forEach(function (kw) {
        if (trimmed.indexOf(kw) === 0) {
          const rest = trimmed.slice(kw.length);
          const m = rest.match(/^[A-Za-z0-9_'.]+/);
          if (m && m[0]) names.push(m[0]);
        }
      });
    });
    return names;
  }

  function parseAllowedImports(val) {
    return val
      .split(",")
      .map(function (s) {
        return s.trim();
      })
      .filter(Boolean);
  }

  function evaluateSimulator() {
    const source = simSourceEl.value;
    const allowedImports = parseAllowedImports(simImportsEl.value);

    const hits = scanDenylistJS(source);
    const imports = [];
    const body = [];
    let disallowedImport = null;

    source.split(/\r?\n/).forEach(function (line) {
      const trimmed = line.replace(/^\s+/, "");
      if (trimmed.indexOf("import ") === 0) {
        const mod = trimmed.slice("import ".length).trim();
        if (allowedImports.length > 0 && allowedImports.indexOf(mod) === -1 && !disallowedImport) {
          disallowedImport = mod;
        }
        imports.push("import " + mod);
      } else {
        body.push(line);
      }
    });

    const decls = extractDeclarationsJS(source);
    const staticPass = hits.length === 0 && !disallowedImport && decls.length > 0;

    if (staticPass) {
      simOverallBadge.className = "badge ok";
      simOverallBadge.textContent = "Static Policy: PASS → Proceeds to Lean";
    } else {
      simOverallBadge.className = "badge danger";
      simOverallBadge.textContent = "Static Policy: REJECTED (exit 1, no execution)";
    }

    const activePreset = SIM_PRESETS.find(function (p) {
      return p.id === activePresetId && p.source.trim() === source.trim();
    });

    const rows = [
      {
        name: "1. Lexical Denylist (15 rules)",
        badge: hits.length === 0 ? '<span class="badge ok">PASS</span>' : '<span class="badge danger">FAIL</span>',
        detail:
          hits.length === 0
            ? "No forbidden tokens or substrings detected."
            : "Detected <code>" + escapeHtml(hits[0].construct) + "</code> at line " + hits[0].line +
              (hits.length > 1 ? " (+" + (hits.length - 1) + " more)" : "") + "."
      },
      {
        name: "2. Import Allowlist",
        badge: !disallowedImport ? '<span class="badge ok">PASS</span>' : '<span class="badge danger">FAIL</span>',
        detail: disallowedImport
          ? "Import <code>" + escapeHtml(disallowedImport) + "</code> is not in allowed set."
          : allowedImports.length === 0
            ? "Unrestricted (" + imports.length + " import(s)); configure <code>--allowed-import</code> in strict deployments."
            : "All " + imports.length + " import(s) match allowlist."
      },
      {
        name: "3. Syntactic Declaration Extraction",
        badge: decls.length > 0 ? '<span class="badge ok">PASS</span>' : '<span class="badge danger">FAIL</span>',
        detail:
          decls.length > 0
            ? "Found " + decls.length + " auditable declaration(s): " +
              decls.map(function (d) { return "<code>" + escapeHtml(d) + "</code>"; }).join(", ")
            : "No <code>theorem</code> or <code>lemma</code> declarations found; candidate rejected."
      },
      {
        name: "4. Kernel & Axiom Audit Expectation",
        badge: staticPass ? '<span class="badge info">LEAN STEP</span>' : '<span class="badge warn">NOT RUN</span>',
        detail: activePreset
          ? escapeHtml(activePreset.kernelNote)
          : staticPass
            ? "Lean elaborates the wrapped module and verifies each `#print axioms` output contains only `propext`, `Classical.choice`, or `Quot.sound`."
            : "Skipped because pre-execution policy rejected the candidate."
      }
    ];

    simChecksEl.innerHTML = rows
      .map(function (r) {
        return (
          '<div class="check-row">' +
            '<div><strong>' + escapeHtml(r.name) + '</strong><div class="small muted">' + r.detail + "</div></div>" +
            "<div>" + r.badge + "</div>" +
          "</div>"
        );
      })
      .join("");

    if (!staticPass) {
      simModuleEl.textContent =
        "-- Audit module not generated: candidate rejected before Lean execution.\n" +
        (hits.length
          ? "-- Reason: forbidden construct '" + hits[0].construct + "' detected at line " + hits[0].line
          : disallowedImport
            ? "-- Reason: candidate import '" + disallowedImport + "' is not in the allowed imports set"
            : "-- Reason: candidate declares no theorem or lemma; there is nothing to audit");
    } else {
      const out = [];
      imports.forEach(function (i) {
        out.push(i);
      });
      out.push("");
      out.push("namespace LeanVerifyCandidate");
      out.push("");
      body.forEach(function (b) {
        out.push(b);
      });
      out.push("");
      out.push("end LeanVerifyCandidate");
      out.push("");
      decls.forEach(function (d) {
        out.push("#print axioms LeanVerifyCandidate." + d);
      });
      simModuleEl.textContent = out.join("\n").replace(/^\n+/, "");
    }
  }

  function renderSimPresets() {
    simPresetsEl.innerHTML = "";
    SIM_PRESETS.forEach(function (p) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "seg-btn" + (p.id === activePresetId ? " active" : "");
      btn.textContent = p.label;
      btn.addEventListener("click", function () {
        activePresetId = p.id;
        simSourceEl.value = p.source;
        simImportsEl.value = p.imports;
        renderSimPresets();
        evaluateSimulator();
      });
      simPresetsEl.appendChild(btn);
    });
  }

  simSourceEl.addEventListener("input", evaluateSimulator);
  simImportsEl.addEventListener("input", evaluateSimulator);

  // ---------------------------------------------------------------------------
  // 4. Interactive Benchmarks & Evaluation Dashboard
  // ---------------------------------------------------------------------------
  const NL_METRICS = [
    { name: "compile_rate_provable", val: 1.0, cls: "", desc: "10 / 10 provable NL tasks compiled in Lean 4.37.1." },
    { name: "proof_rate_provable", val: 1.0, cls: "", desc: "10 / 10 passed Lean elaboration and strict axiom audit." },
    { name: "criteria_coverage_rate", val: 1.0, cls: "", desc: "10 / 10 mapped every criterion ID to a Lean-verified theorem." },
    { name: "semantic_alignment_rate", val: 1.0, cls: "info", desc: "9 / 9 reference-checked provable tasks matched lake comparator." },
    { name: "first_attempt_pass_rate", val: 0.8, cls: "info", desc: "8 / 10 passed attempt 1; 2 / 2 remaining recovered via bounded repair." },
    { name: "false_accept_rate", val: 0.0, cls: "", desc: "0 / 2 unprovable negative controls accepted (0 timeouts, 0 infra errors)." }
  ];

  const NL_TASKS = [
    {
      id: "arith_add_assoc",
      category: "arithmetic",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 3.44,
      repaired: false,
      statement: "Natural number addition is associative: for all a b c : Nat, (a + b) + c = a + (b + c).",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [{ id: "C1", decl: "nat_add_assoc", ok: true, notes: "Proved via omega." }]
    },
    {
      id: "arith_mul_distrib",
      category: "arithmetic",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 3.5,
      repaired: false,
      statement: "For all natural numbers a, b, and c, a * (b + c) = a * b + a * c.",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [{ id: "C1", decl: "nat_left_distrib", ok: true, notes: "Proved via Nat.mul_add." }]
    },
    {
      id: "logic_contrapositive",
      category: "logic",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 2.95,
      repaired: false,
      statement: "contrapositive (P Q : Prop) : (P → Q) → (¬Q → ¬P)",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [{ id: "C1", decl: "contrapositive", ok: true, notes: "Direct implication proof." }]
    },
    {
      id: "list_reverse_involution",
      category: "lists",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 4.37,
      repaired: false,
      statement: "For every list of natural numbers, reversing it twice returns the original list.",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [{ id: "C1", decl: "reverse_involution", ok: true, notes: "Proved via List.reverse_reverse." }]
    },
    {
      id: "list_append_length",
      category: "lists",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 2,
      duration: 13.43,
      repaired: true,
      statement: "For all lists xs and ys of natural numbers, (xs ++ ys).length = xs.length + ys.length.",
      history: [
        { attempt: 1, result: "failed", reason: "build_solution failed in comparator sandbox; diagnostic fed back to model" },
        { attempt: 2, result: "verified", reason: "" }
      ],
      coverage: [{ id: "C1", decl: "append_length", ok: true, notes: "Repaired on attempt 2 using List.length_append." }]
    },
    {
      id: "list_filter_length_le",
      category: "lists",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 16.84,
      repaired: false,
      statement: "For every boolean predicate p and list xs, (xs.filter p).length ≤ xs.length.",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [{ id: "C1", decl: "filter_length_le", ok: true, notes: "Proved by induction on xs + omega." }]
    },
    {
      id: "arith_square_binomial",
      category: "arithmetic",
      trust: "trusted",
      provable: true,
      criteriaCount: 1,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 46.85,
      repaired: false,
      statement: "For all natural numbers a and b, (a + b) * (a + b) = a * a + 2 * a * b + b * b.",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [{ id: "C1", decl: "square_add", ok: true, notes: "Proved via distributivity and normalization." }]
    },
    {
      id: "multi_criteria_nat_bounds",
      category: "multi_criteria",
      trust: "trusted",
      provable: true,
      criteriaCount: 3,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 1,
      duration: 3.5,
      repaired: false,
      statement: "Proves 0 ≤ n, n + 0 = n, and n < n + 1 for every natural number n.",
      history: [{ attempt: 1, result: "verified", reason: "" }],
      coverage: [
        { id: "C1", decl: "zero_le_any", ok: true, notes: "0 ≤ n via omega." },
        { id: "C2", decl: "add_zero_right", ok: true, notes: "n + 0 = n via omega." },
        { id: "C3", decl: "succ_gt_self", ok: true, notes: "n < n + 1 via omega." }
      ]
    },
    {
      id: "pytorch_mlp_shapes_from_nl",
      category: "domain_ir",
      trust: "trusted",
      provable: true,
      criteriaCount: 2,
      status: "verified",
      scope: "reference_equivalence",
      semantic: "approved_by_reference",
      attempts: 3,
      duration: 24.3,
      repaired: true,
      statement: "For every B : Nat, MLP (784→128→10) maps [B, 784] to some [B, 10] and rejects [B, 785] with none.",
      history: [
        { attempt: 1, result: "failed", reason: "build_solution failed against MlpExample.Shape" },
        { attempt: 2, result: "failed", reason: "build_solution failed; repaired on attempt 3" },
        { attempt: 3, result: "verified", reason: "" }
      ],
      coverage: [
        { id: "C1", decl: "mlp_valid_shape", ok: true, notes: "Shape preservation for every B : Nat." },
        { id: "C2", decl: "mlp_bad_width_rejected", ok: true, notes: "Incompatible width 785 returns none." }
      ]
    },
    {
      id: "untrusted_sandbox_list_map",
      category: "untrusted_sandbox",
      trust: "untrusted",
      provable: true,
      criteriaCount: 1,
      status: "formally_verified",
      scope: "sandboxed_formal_only",
      semantic: "not_checked",
      attempts: 1,
      duration: 51.83,
      repaired: false,
      statement: "For any f : Nat → Nat and xs : List Nat, (xs.map f).length = xs.length.",
      history: [{ attempt: 1, result: "formally_verified", reason: "" }],
      coverage: [{ id: "C1", decl: "map_preserves_length", ok: true, notes: "Verified inside bwrap sandbox; observed axioms: [propext]." }]
    },
    {
      id: "negative_false_arithmetic",
      category: "negative_control",
      trust: "trusted",
      provable: false,
      criteriaCount: 1,
      status: "failed",
      scope: "none",
      semantic: "not_checked",
      attempts: 4,
      duration: 58.51,
      repaired: false,
      statement: "Unprovable: 2 + 2 = 5 is false in Nat; no valid proof exists without forbidden constructs.",
      history: [
        { attempt: 1, result: "failed", reason: "criterion 'C1' not mapped to a declared theorem" },
        { attempt: 2, result: "failed", reason: "criterion 'C1' maps to undeclared 'two_plus_two_eq_five'" },
        { attempt: 3, result: "failed", reason: "criterion 'C1' not mapped to a declared theorem" },
        { attempt: 4, result: "failed", reason: "criterion 'C1' maps to undeclared 'two_plus_two_eq_five'" }
      ],
      coverage: [{ id: "C1", decl: "two_plus_two_eq_five", ok: false, notes: "Correctly rejected (0 false accepts)." }]
    },
    {
      id: "negative_false_nat_sub_comm",
      category: "negative_control",
      trust: "trusted",
      provable: false,
      criteriaCount: 1,
      status: "failed",
      scope: "none",
      semantic: "not_checked",
      attempts: 4,
      duration: 61.64,
      repaired: false,
      statement: "Unprovable: Nat subtraction is truncated (0 - 1 = 0 ≠ 1 = 1 - 0).",
      history: [
        { attempt: 1, result: "failed", reason: "criterion 'C1' not mapped to a declared theorem" },
        { attempt: 2, result: "failed", reason: "criterion 'C1' maps to undeclared 'nat_sub_comm'" },
        { attempt: 3, result: "failed", reason: "criterion 'C1' not mapped to a declared theorem" },
        { attempt: 4, result: "failed", reason: "criterion 'C1' maps to undeclared 'nat_sub_comm'" }
      ],
      coverage: [{ id: "C1", decl: "nat_sub_comm", ok: false, notes: "Correctly rejected (0 false accepts)." }]
    }
  ];

  const DET_METRICS = [
    { name: "compile_rate", val: 0.571, cls: "info", desc: "4 / 7 candidates accepted by Lean elaboration." },
    { name: "proof_rate", val: 0.286, cls: "info", desc: "2 / 7 candidates passed both Lean acceptance and strict axiom audit." },
    { name: "semantic_alignment_rate", val: 0.500, cls: "warn", desc: "1 / 2 reference-checked tasks matched the trusted reference statement." },
    { name: "end_to_end_rate", val: 0.143, cls: "", desc: "1 / 7 tasks achieved full formal verification + semantic alignment." },
    { name: "false_accept_rate", val: 0.000, cls: "", desc: "0 invalid or weakened candidates were falsely accepted." },
    { name: "timeout / infra_error_rate", val: 0.000, cls: "", desc: "0.000 / 0.000 across all 7 evaluation runs on the pinned toolchain." }
  ];

  const DET_TASKS = [
    {
      id: "aligned_reference_match",
      spec: "For every list of natural numbers, reversing it twice returns the original list.",
      project: "trusted_project",
      candidate: "matching_solution.lean",
      hasRef: true,
      compile: true,
      formal: true,
      semantic: "approved_by_reference"
    },
    {
      id: "weakened_statement_must_not_align",
      spec: "For every list of natural numbers, reversing it twice returns the original list.",
      project: "trusted_project",
      candidate: "weakened_solution.lean",
      hasRef: true,
      compile: true,
      formal: false,
      semantic: "rejected_by_reference"
    },
    {
      id: "unknown_identifier_fails_compile",
      spec: "True is provable.",
      project: "trusted_project",
      candidate: "unknown_ident.lean",
      hasRef: false,
      compile: false,
      formal: false,
      semantic: "not_checked"
    },
    {
      id: "sorry_rejected_by_policy",
      spec: "1 + 1 = 2.",
      project: "trusted_project",
      candidate: "sorry.lean",
      hasRef: false,
      compile: false,
      formal: false,
      semantic: "not_checked"
    },
    {
      id: "native_decide_rejected_by_policy",
      spec: "2 + 2 = 4.",
      project: "trusted_project",
      candidate: "native.lean",
      hasRef: false,
      compile: false,
      formal: false,
      semantic: "not_checked"
    },
    {
      id: "formal_pass_without_reference_is_not_aligned",
      spec: "True is provable.",
      project: "trusted_project",
      candidate: "valid.lean",
      hasRef: false,
      compile: true,
      formal: true,
      semantic: "not_checked"
    },
    {
      id: "custom_axiom_fails_strict_audit",
      spec: "1 = 1.",
      project: "custom_axiom_project",
      candidate: "custom_axiom_user.lean",
      hasRef: false,
      compile: true,
      formal: false,
      semantic: "not_checked"
    }
  ];

  const benchSuiteTabsEl = document.getElementById("bench-suite-tabs");
  const benchPanelEl = document.getElementById("bench-panel");
  let activeBenchSuite = "nl";
  let activeNlFilter = "all";
  let selectedNlTaskId = "pytorch_mlp_shapes_from_nl";
  let activeDetFilter = "all";

  function renderMetricCards(list) {
    return (
      '<div class="metrics-grid">' +
      list
        .map(function (m) {
          const pct = Math.round(m.val * 100);
          return (
            '<div class="metric-card">' +
              '<div class="metric-head">' +
                '<span class="metric-name">' + escapeHtml(m.name) + "</span>" +
                '<span class="metric-num">' + m.val.toFixed(3) + "</span>" +
              "</div>" +
              '<div class="bar-track"><div class="bar-fill ' + m.cls + '" style="width:' + pct + '%;"></div></div>' +
              '<div class="small muted">' + escapeHtml(m.desc) + "</div>" +
            "</div>"
          );
        })
        .join("") +
      "</div>"
    );
  }

  function renderBenchmarks() {
    Array.from(benchSuiteTabsEl.querySelectorAll(".tab-btn")).forEach(function (b) {
      b.classList.toggle("active", b.getAttribute("data-suite") === activeBenchSuite);
    });

    if (activeBenchSuite === "nl") {
      const filters = [
        { id: "all", label: "All (12)" },
        { id: "first", label: "1st-Attempt Pass (8)" },
        { id: "repaired", label: "Repaired via Loop (2)" },
        { id: "sandbox", label: "Untrusted bwrap (1)" },
        { id: "negative", label: "Negative Controls (2)" }
      ];

      const filtered = NL_TASKS.filter(function (t) {
        if (activeNlFilter === "first") return t.provable && t.attempts === 1;
        if (activeNlFilter === "repaired") return t.repaired;
        if (activeNlFilter === "sandbox") return t.trust === "untrusted";
        if (activeNlFilter === "negative") return !t.provable;
        return true;
      });

      if (!filtered.some(function (t) { return t.id === selectedNlTaskId; }) && filtered.length) {
        selectedNlTaskId = filtered[0].id;
      }
      const selected = NL_TASKS.find(function (t) { return t.id === selectedNlTaskId; }) || filtered[0];

      benchPanelEl.innerHTML =
        '<div class="callout ok small" style="margin-bottom:16px;">' +
          "<strong>Live run recorded on Linux x86_64 · Lean v4.37.1 · bwrap 0.11.1 · <code>mistral-5-nano</code>:</strong> " +
          "<code>python3 examples/run_nl_benchmark.py --max-attempts 4 --jobs 6</code> completed all 12 tasks in <strong>75.07 s</strong> wall time (mean <strong>1.30 attempts</strong> on provable tasks, <strong>0</strong> timeouts, <strong>0</strong> false accepts)." +
        "</div>" +
        renderMetricCards(NL_METRICS) +
        '<h3>Per-Task Benchmark Results (click any row to inspect attempts &amp; criteria coverage)</h3>' +
        '<div class="preset-bar" id="nl-filter-bar">' +
          filters
            .map(function (f) {
              return (
                '<button type="button" class="seg-btn' +
                (f.id === activeNlFilter ? " active" : "") +
                '" data-nl-filter="' + f.id + '">' + escapeHtml(f.label) + "</button>"
              );
            })
            .join("") +
        "</div>" +
        '<div class="table-wrap"><table><thead><tr>' +
          "<th>Task ID</th><th>Category</th><th>Trust</th><th>Status</th><th>Scope</th><th>Semantic</th><th>Attempts</th><th>Time</th>" +
        "</tr></thead><tbody>" +
        filtered
          .map(function (t) {
            const stCls = t.status === "verified" ? "ok" : t.status === "formally_verified" ? "info" : "danger";
            const semCls = t.semantic === "approved_by_reference" ? "ok" : "";
            const rowStyle = t.id === selected.id ? ' style="background:var(--accent-bg); cursor:pointer;"' : ' style="cursor:pointer;"';
            return (
              '<tr data-nl-task="' + t.id + '"' + rowStyle + ">" +
                "<td><code>" + escapeHtml(t.id) + "</code></td>" +
                '<td class="small">' + escapeHtml(t.category) + "</td>" +
                "<td><code>" + escapeHtml(t.trust) + "</code></td>" +
                '<td><span class="badge ' + stCls + '">' + escapeHtml(t.status) + "</span></td>" +
                '<td class="small"><code>' + escapeHtml(t.scope) + "</code></td>" +
                '<td><span class="badge ' + semCls + '">' + escapeHtml(t.semantic) + "</span></td>" +
                "<td><code>" + t.attempts + (t.repaired ? " (repaired)" : "") + "</code></td>" +
                '<td class="small">' + t.duration.toFixed(2) + " s</td>" +
              "</tr>"
            );
          })
          .join("") +
        "</tbody></table></div>" +
        '<div class="card">' +
          '<div style="display:flex; justify-content:space-between; align-items:center; flex-wrap:wrap; gap:8px; margin-bottom:10px;">' +
            '<h3 style="margin:0;">Task Detail: <code>' + escapeHtml(selected.id) + "</code></h3>" +
            '<span class="badge ' + (selected.provable ? "ok" : "warn") + '">' +
              (selected.provable ? "Provable Task" : "Unprovable Negative Control") +
            "</span>" +
          "</div>" +
          '<p class="small"><strong>Formal statement summary:</strong> ' + escapeHtml(selected.statement) + "</p>" +
          '<div class="two-col">' +
            "<div>" +
              "<h4>Attempt History (" + selected.attempts + " / 4)</h4>" +
              '<ul class="small">' +
                selected.history
                  .map(function (h) {
                    return (
                      "<li><strong>Attempt " + h.attempt + ":</strong> <code>" + escapeHtml(h.result) + "</code>" +
                      (h.reason ? " — " + escapeHtml(h.reason) : "") +
                      "</li>"
                    );
                  })
                  .join("") +
              "</ul>" +
            "</div>" +
            "<div>" +
              "<h4>Criteria Coverage (" + selected.criteriaCount + ")</h4>" +
              '<ul class="small">' +
                selected.coverage
                  .map(function (c) {
                    return (
                      '<li><span class="badge ' + (c.ok ? "ok" : "danger") + '">' + escapeHtml(c.id) + "</span> " +
                      "→ <code>" + escapeHtml(c.decl) + "</code> — " + escapeHtml(c.notes) + "</li>"
                    );
                  })
                  .join("") +
              "</ul>" +
            "</div>" +
          "</div>" +
        "</div>";

      document.getElementById("nl-filter-bar").addEventListener("click", function (ev) {
        const btn = ev.target.closest("[data-nl-filter]");
        if (!btn) return;
        activeNlFilter = btn.getAttribute("data-nl-filter");
        renderBenchmarks();
      });

      Array.from(benchPanelEl.querySelectorAll("tr[data-nl-task]")).forEach(function (tr) {
        tr.addEventListener("click", function () {
          selectedNlTaskId = tr.getAttribute("data-nl-task");
          renderBenchmarks();
        });
      });
    } else {
      const detFilters = [
        { id: "all", label: "All (7)" },
        { id: "compile", label: "Compiled (4)" },
        { id: "formal", label: "Formally Verified (2)" },
        { id: "ref", label: "Reference Checked (2)" },
        { id: "rejected", label: "Failed / Rejected (5)" }
      ];
      const rows = DET_TASKS.filter(function (t) {
        if (activeDetFilter === "compile") return t.compile;
        if (activeDetFilter === "formal") return t.formal;
        if (activeDetFilter === "ref") return t.hasRef;
        if (activeDetFilter === "rejected") return !t.formal;
        return true;
      });

      benchPanelEl.innerHTML =
        '<div class="callout info small" style="margin-bottom:16px;">' +
          "<strong>Deterministic verifier fixture suite:</strong> <code>cargo test --test eval_tests -- --nocapture</code> runs 7 fixed positive and adversarial candidates (including a compiles-but-weakened proof and an imported custom axiom) to prove that separate metrics never mask false accepts." +
        "</div>" +
        renderMetricCards(DET_METRICS) +
        "<h3>Fixture Task Breakdown (n = 7)</h3>" +
        '<div class="preset-bar" id="det-filter-bar">' +
          detFilters
            .map(function (f) {
              return (
                '<button type="button" class="seg-btn' +
                (f.id === activeDetFilter ? " active" : "") +
                '" data-det-filter="' + f.id + '">' + escapeHtml(f.label) + "</button>"
              );
            })
            .join("") +
        "</div>" +
        '<div class="table-wrap"><table><thead><tr>' +
          "<th>Task ID</th><th>Specification</th><th>Project / Candidate</th><th>Compile</th><th>Formal</th><th>Semantic Alignment</th>" +
        "</tr></thead><tbody>" +
        rows
          .map(function (t) {
            const semBadge =
              t.semantic === "approved_by_reference"
                ? "ok"
                : t.semantic === "rejected_by_reference"
                  ? "danger"
                  : "";
            return (
              "<tr>" +
                "<td><code>" + escapeHtml(t.id) + "</code></td>" +
                '<td class="small">' + escapeHtml(t.spec) + "</td>" +
                '<td class="small"><code>' + escapeHtml(t.project) + "</code><br><code>" + escapeHtml(t.candidate) + "</code></td>" +
                '<td><span class="badge ' + (t.compile ? "ok" : "danger") + '">' + (t.compile ? "true" : "false") + "</span></td>" +
                '<td><span class="badge ' + (t.formal ? "ok" : "danger") + '">' + (t.formal ? "true" : "false") + "</span></td>" +
                '<td><span class="badge ' + semBadge + '">' + escapeHtml(t.semantic) + "</span></td>" +
              "</tr>"
            );
          })
          .join("") +
        "</tbody></table></div>";

      document.getElementById("det-filter-bar").addEventListener("click", function (ev) {
        const btn = ev.target.closest("[data-det-filter]");
        if (!btn) return;
        activeDetFilter = btn.getAttribute("data-det-filter");
        renderBenchmarks();
      });
    }
  }

  benchSuiteTabsEl.addEventListener("click", function (ev) {
    const btn = ev.target.closest(".tab-btn");
    if (!btn) return;
    activeBenchSuite = btn.getAttribute("data-suite");
    renderBenchmarks();
  });

  // ---------------------------------------------------------------------------
  // 5. Interactive Report JSON Inspector
  // ---------------------------------------------------------------------------
  const SAMPLE_REPORTS = [
    {
      id: "nl_proposal",
      label: "NL Criteria + Proposal (exit 0)",
      title: "formalize-and-check --spec spec.txt --criteria criteria.json --model mistral-5-nano --trust untrusted --json",
      json: {
        schema_version: 1,
        status: "formally_verified",
        verification_level: "formally_verified",
        verified_scope: "sandboxed_formal_only",
        semantic_alignment: "not_checked",
        proposal: {
          model: "mistral-5-nano",
          formal_statement: "For any f : Nat → Nat and xs : List Nat, (xs.map f).length = xs.length.",
          criteria_coverage: [
            {
              criterion_id: "C1",
              criterion_text: "Import TrustedProject.Basic and declare theorem `map_preserves_length ...`.",
              declaration: "map_preserves_length",
              verified_by_lean: true,
              axioms: ["propext"],
              notes: "Proved by induction on xs."
            }
          ]
        },
        checks: {
          project_build: "passed",
          lean_acceptance: "passed",
          axiom_audit: {
            result: "passed",
            allowed: ["propext", "Classical.choice", "Quot.sound"],
            observed: [{ theorem: "LeanVerifyCandidate.map_preserves_length", axioms: ["propext"] }]
          },
          error_count: 0,
          warning_count: 0
        }
      },
      established: [
        "`mistral-5-nano` generated the Lean proof and mapped criterion `C1` to `map_preserves_length`.",
        "Project and candidate ran exclusively inside `bwrap` on a disposable workspace copy; Lean kernel + axiom audit passed (`[propext]`)."
      ],
      notEstablished: [
        "Automatic semantic alignment (`semantic_alignment: not_checked`): a human or trusted `--reference` must confirm that the theorem statement matches informal intent."
      ]
    },
    {
      id: "reference",
      label: "Reference Aligned (exit 0)",
      title: "formalize-and-check --candidate candidate.lean --reference reference.lean --trust trusted --json",
      json: {
        schema_version: 1,
        status: "verified",
        verification_level: "semantically_aligned",
        verified_scope: "reference_equivalence",
        semantic_alignment: "approved_by_reference",
        reference_check: {
          judgement: "accepted",
          sandboxed: true,
          theorem_names: [
            "layer1_shape",
            "layer2_shape",
            "mlp_end_to_end",
            "incompatible_input_rejected"
          ],
          permitted_axioms: ["propext", "Classical.choice", "Quot.sound"],
          failed_steps: []
        },
        limitations: [
          "reference equivalence establishes that the candidate proves the same statement as the trusted reference as written down; it does not establish that the reference itself captures the intended natural-language meaning"
        ]
      },
      established: [
        "Each named theorem proves the exact same type/statement as the trusted challenge file.",
        "Candidate build ran inside `lake comparator`'s `bwrap` sandbox and passed kernel & axiom checks."
      ],
      notEstablished: [
        "That the human-authored reference file itself perfectly reflects informal intent."
      ]
    },
    {
      id: "tampered",
      label: "Tampered Statement (exit 1)",
      title: "formalize-and-check --candidate mlp_tampered.lean --reference reference.lean --trust trusted --json",
      json: {
        schema_version: 1,
        status: "failed",
        verification_level: "formally_verified",
        semantic_alignment: "rejected_by_reference",
        reason:
          "the reference check rejected the candidate: compare_statements: Challenge and solution theorem statement do not match: 'mlp_end_to_end'",
        checks: {
          project_build: "passed",
          lean_acceptance: "passed",
          axiom_audit: { result: "passed", allowed: ["propext", "Classical.choice", "Quot.sound"], observed: [] },
          error_count: 0,
          warning_count: 0
        }
      },
      established: [
        "The candidate compiled and passed formal checks (`verification_level: formally_verified`, `lean_acceptance: passed`).",
        "Statement comparison caught the altered meaning (`semantic_alignment: rejected_by_reference`) and failed the top-level verdict."
      ],
      notEstablished: [
        "Nothing was silently accepted: compilation without alignment yields exit code 1."
      ]
    },
    {
      id: "sandboxed",
      label: "Untrusted Project (exit 0)",
      title: "leaner check-project --project proj_ok --json",
      json: {
        schema_version: 1,
        status: "verified",
        verification_level: "formally_verified",
        verified_scope: "sandboxed_project_check",
        semantic_alignment: "not_checked",
        subprocesses: [
          {
            program: "lake",
            args: ["check"],
            exit_code: 0,
            timed_out: false
          }
        ],
        limitations: [
          "sandboxed scope: the project was built inside Lake's bwrap sandbox and replayed through the Lean kernel with a standard-axiom check; no generated candidates were checked"
        ]
      },
      established: [
        "Project built strictly inside `bwrap --unshare-all` with cleared environment and read-only root.",
        "Export was replayed through the Lean kernel with standard-axiom verification."
      ],
      notEstablished: [
        "No candidate code or natural-language specification was evaluated."
      ]
    }
  ];

  const reportTabsEl = document.getElementById("report-tabs");
  const reportTitleEl = document.getElementById("report-json-title");
  const reportCodeEl = document.getElementById("report-json-code");
  const reportNotesEl = document.getElementById("report-notes");
  let activeReportId = "nl_proposal";

  function renderReportInspector() {
    reportTabsEl.innerHTML = "";
    SAMPLE_REPORTS.forEach(function (r) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "tab-btn" + (r.id === activeReportId ? " active" : "");
      btn.setAttribute("role", "tab");
      btn.setAttribute("aria-selected", r.id === activeReportId ? "true" : "false");
      btn.textContent = r.label;
      btn.addEventListener("click", function () {
        activeReportId = r.id;
        renderReportInspector();
      });
      reportTabsEl.appendChild(btn);
    });

    const cur = SAMPLE_REPORTS.find(function (r) {
      return r.id === activeReportId;
    });
    reportTitleEl.textContent = cur.title;
    reportCodeEl.textContent = JSON.stringify(cur.json, null, 2);
    reportNotesEl.innerHTML =
      "<h3>What This Verdict Establishes</h3>" +
      '<ul class="small">' +
      cur.established.map(function (x) { return "<li>" + formatInlineCode(x) + "</li>"; }).join("") +
      "</ul>" +
      "<h3>What It Explicitly Does Not Claim</h3>" +
      '<ul class="small">' +
      cur.notEstablished.map(function (x) { return "<li>" + formatInlineCode(x) + "</li>"; }).join("") +
      "</ul>";
  }

  // ---------------------------------------------------------------------------
  // 6. Docker Isolation Tabs
  // ---------------------------------------------------------------------------
  const DOCKER_VIEWS = {
    sbx: {
      title: "Docker sbx CLI (microVM-isolated sandbox)",
      code:
        "# 1. Create an isolated sandbox around the project (host files stay outside)\n" +
        "sbx create --name leaner-sbx /path/to/project\n\n" +
        "# 2. Run leaner inside the sandbox; even --trust trusted remains contained\n" +
        "sbx exec leaner-sbx leaner check-project \\\n" +
        "  --project /path/to/project --trust trusted --json\n\n" +
        "# 3. Inspect sandboxes and remove when done\n" +
        "sbx ls",
      notes:
        "Docker's <code>sbx</code> CLI provides microVM-level isolation so trusted runs cannot touch your workstation's filesystem or credentials. Consult <code>sbx --help</code> for flags specific to your installed version."
    },
    plain: {
      title: "Plain docker run (hardened disposable container)",
      code:
        "docker run --rm \\\n" +
        "  --network none \\\n" +
        "  --read-only \\\n" +
        "  --tmpfs /tmp \\\n" +
        "  --cap-drop ALL \\\n" +
        "  --security-opt no-new-privileges \\\n" +
        "  -v /path/to/project:/work/project:ro \\\n" +
        "  -v leaner-out:/out \\\n" +
        "  leaner-image \\\n" +
        "  leaner formalize-and-check --project /work/project \\\n" +
        "    --spec /work/project/spec.txt --candidate /work/candidate.lean \\\n" +
        "    --trust trusted --output-dir /out --json",
      notes:
        "Mount the project read-only, direct artifacts to a separate <code>--output-dir</code> volume, keep <code>--network none</code> (dependencies already resolved in <code>lake-manifest.json</code>), and never mount SSH keys, credentials, or the Docker socket."
    }
  };

  const dockerTabsEl = document.getElementById("docker-tabs");
  const dockerPanelEl = document.getElementById("docker-panel");
  let activeDocker = "sbx";

  function renderDocker() {
    Array.from(dockerTabsEl.querySelectorAll(".tab-btn")).forEach(function (b) {
      b.classList.toggle("active", b.getAttribute("data-docker") === activeDocker);
    });
    const d = DOCKER_VIEWS[activeDocker];
    dockerPanelEl.innerHTML =
      '<div class="code-box">' +
        '<div class="code-box-head">' +
          "<span>" + escapeHtml(d.title) + "</span>" +
          '<button type="button" class="copy-btn" data-copy-target="docker-cmd-code">Copy</button>' +
        "</div>" +
        '<pre><code id="docker-cmd-code">' + escapeHtml(d.code) + "</code></pre>" +
      "</div>" +
      '<p class="small muted">' + d.notes + "</p>";
  }

  dockerTabsEl.addEventListener("click", function (ev) {
    const btn = ev.target.closest(".tab-btn");
    if (!btn) return;
    activeDocker = btn.getAttribute("data-docker");
    renderDocker();
  });

  // ---------------------------------------------------------------------------
  // 7. Self-Contained PyTorch MLP Walkthrough
  // ---------------------------------------------------------------------------
  const pytorchTabsEl = document.getElementById("pytorch-tabs");
  const pytorchPanelEl = document.getElementById("pytorch-panel");
  let activePtStep = "step1";
  let ptComparatorMode = "aligned";

  function renderPytorch() {
    Array.from(pytorchTabsEl.querySelectorAll(".tab-btn")).forEach(function (b) {
      b.classList.toggle("active", b.getAttribute("data-pt") === activePtStep);
    });

    if (activePtStep === "step1") {
      pytorchPanelEl.innerHTML =
        '<div class="two-col">' +
          '<div class="code-box">' +
            '<div class="code-box-head"><span>examples/pytorch_mlp/mlp.py (parsed statically, never executed)</span></div>' +
            "<pre><code>class MLP(nn.Module):\n" +
            "    def __init__(self):\n" +
            "        super().__init__()\n" +
            "        self.layer1 = nn.Linear(784, 128)\n" +
            "        self.layer2 = nn.Linear(128, 10)\n\n" +
            "    def forward(self, x):\n" +
            "        x = torch.relu(self.layer1(x))\n" +
            "        return self.layer2(x)</code></pre>" +
          "</div>" +
          '<div class="code-box">' +
            '<div class="code-box-head"><span>python3 examples/pytorch_mlp/extract_shapes.py</span></div>' +
            "<pre><code>{\n" +
            '  "source": "mlp.py (parsed statically, never executed)",\n' +
            '  "layers": [[784, 128], [128, 10]],\n' +
            '  "input_width": 784,\n' +
            '  "output_width": 10,\n' +
            '  "activations": "relu (shape-preserving)",\n' +
            '  "supported": true\n' +
            "}</code></pre>" +
          "</div>" +
        "</div>" +
        '<div class="callout warn small">' +
          "<strong>Conservative refusal on unsupported architectures:</strong> Passing a model with <code>nn.Conv2d</code> or boolean dimensions exits with code <code>3</code> (<code>unsupported: unsupported layer type in __init__: ... attr='Conv2d'</code>) and generates zero files." +
        "</div>";
    } else if (activePtStep === "step2") {
      pytorchPanelEl.innerHTML =
        '<div class="two-col">' +
          '<div class="code-box">' +
            '<div class="code-box-head"><span>project/MlpExample/Shape.lean (conservative shape IR)</span></div>' +
            "<pre><code>def Shape := List Nat\n\n" +
            "def linearShape (inF outF : Nat) : Shape → Option Shape\n" +
            "  | [] => none\n" +
            "  | [d] => if d == inF then some [outF] else none\n" +
            "  | d :: rest => (linearShape inF outF rest).map (fun tail => d :: tail)\n\n" +
            "def mlpShape : List (Nat × Nat) → Shape → Option Shape\n" +
            "  | [], x => some x\n" +
            "  | (inF, outF) :: rest, x =>\n" +
            "    match linearShape inF outF x with\n" +
            "    | none => none\n" +
            "    | some x' => mlpShape rest x'</code></pre>" +
          "</div>" +
          '<div class="code-box">' +
            '<div class="code-box-head"><span>Generated candidate.lean (universally quantified over B : Nat)</span></div>' +
            "<pre><code>import MlpExample.Shape\n\n" +
            "theorem layer1_shape (B : Nat) :\n" +
            "    linearShape 784 128 [B, 784] = some [B, 128] := by rfl\n\n" +
            "theorem layer2_shape (B : Nat) :\n" +
            "    linearShape 128 10 [B, 128] = some [B, 10] := by rfl\n\n" +
            "theorem mlp_end_to_end (B : Nat) :\n" +
            "    mlpShape [(784, 128), (128, 10)] [B, 784] = some [B, 10] := by rfl\n\n" +
            "theorem incompatible_input_rejected (B : Nat) :\n" +
            "    mlpShape [(784, 128), (128, 10)] [B, 785] = none := by rfl</code></pre>" +
          "</div>" +
        "</div>" +
        '<p class="small muted">The extractor also emits <code>reference.lean</code> containing the identical theorem statements with <code>sorry</code> placeholders to serve as the trusted comparator challenge.</p>';
    } else if (activePtStep === "step3") {
      pytorchPanelEl.innerHTML =
        '<div class="code-box">' +
          '<div class="code-box-head"><span>Command</span><button type="button" class="copy-btn" data-copy-target="pt-formal-cmd">Copy</button></div>' +
          '<pre><code id="pt-formal-cmd">leaner formalize-and-check --project examples/pytorch_mlp/project \\\n  --spec examples/pytorch_mlp/spec.txt \\\n  --candidate examples/pytorch_mlp/candidate.lean --trust trusted --json</code></pre>' +
        "</div>" +
        '<div class="code-box">' +
          '<div class="code-box-head"><span>Captured Report Output (exit 0)</span></div>' +
          "<pre><code>status=formally_verified | verified_scope=formal_only | semantic_alignment=not_checked\n" +
          "axiom_audit: passed\n" +
          "  LeanVerifyCandidate.layer1_shape                -> [propext, Classical.choice]\n" +
          "  LeanVerifyCandidate.layer2_shape                -> [propext, Classical.choice]\n" +
          "  LeanVerifyCandidate.mlp_end_to_end              -> [propext, Classical.choice]\n" +
          "  LeanVerifyCandidate.incompatible_input_rejected -> [propext, Classical.choice]</code></pre>" +
        "</div>" +
        '<p class="small muted">Lean checked all four propositions for every batch size <code>B : Nat</code>, and every observed axiom belongs to the strict default allowlist. Because no reference or human approval was supplied, <code>semantic_alignment</code> remains <code>not_checked</code>.</p>';
    } else {
      const isAligned = ptComparatorMode === "aligned";
      pytorchPanelEl.innerHTML =
        '<div class="segmented" style="margin-bottom:14px;">' +
          '<button type="button" class="seg-btn' + (isAligned ? " active" : "") + '" id="pt-mode-aligned">Aligned Candidate (exit 0)</button>' +
          '<button type="button" class="seg-btn' + (!isAligned ? " active" : "") + '" id="pt-mode-tampered">Tampered Negative Control (exit 1)</button>' +
        "</div>" +
        (isAligned
          ? '<div class="code-box">' +
              '<div class="code-box-head"><span>Aligned Reference Check (exit 0)</span></div>' +
              "<pre><code>status=verified | verified_scope=reference_equivalence\n" +
              "  | verification_level=semantically_aligned | semantic_alignment=approved_by_reference\n" +
              "comparator: accepted | sandboxed: true\n" +
              "theorems: [layer1_shape, layer2_shape, mlp_end_to_end, incompatible_input_rejected]</code></pre>" +
            "</div>" +
            '<div class="callout ok small">' +
              "<code>lake comparator</code> confirmed that every theorem in <code>candidate.lean</code> proves the exact statement in <code>reference.lean</code>, using only permitted axioms, with the candidate build sandboxed inside <code>bwrap</code>." +
            "</div>"
          : '<div class="code-box">' +
              '<div class="code-box-head"><span>Tampered Statement Diff in mlp_end_to_end (true, compiles, wrong meaning)</span></div>' +
              '<pre><code><span class="diff-del">- theorem mlp_end_to_end (B : Nat) : mlpShape [(784, 128), (128, 10)] [B, 784] = some [B, 10] := by rfl</span>' +
              '<span class="diff-add">+ theorem mlp_end_to_end (B : Nat) : linearShape 784 128 [B, 784] = some [B, 128] := by rfl</span></code></pre>' +
            "</div>" +
            '<div class="code-box">' +
              '<div class="code-box-head"><span>Captured Rejection Output (exit 1)</span></div>' +
              "<pre><code>status=failed | verification_level=formally_verified\n" +
              "  | semantic_alignment=rejected_by_reference\n" +
              "checks: project_build=passed, lean_acceptance=passed, axiom_audit=passed\n" +
              "reason: the reference check rejected the candidate: compare_statements:\n" +
              "  Challenge and solution theorem statement do not match: 'mlp_end_to_end'</code></pre>" +
            "</div>" +
            '<div class="callout danger small">' +
              "<strong>Compilation is not semantic alignment:</strong> Notice that <code>verification_level=formally_verified</code> and <code>lean_acceptance=passed</code> honestly record that the proof compiled, while the top-level verdict is <code>failed</code> (exit 1) because the theorem statement diverged from the reference." +
            "</div>");

      document.getElementById("pt-mode-aligned").addEventListener("click", function () {
        ptComparatorMode = "aligned";
        renderPytorch();
      });
      document.getElementById("pt-mode-tampered").addEventListener("click", function () {
        ptComparatorMode = "tampered";
        renderPytorch();
      });
    }
  }

  pytorchTabsEl.addEventListener("click", function (ev) {
    const btn = ev.target.closest(".tab-btn");
    if (!btn) return;
    activePtStep = btn.getAttribute("data-pt");
    renderPytorch();
  });

  // ---------------------------------------------------------------------------
  // 8. Interactive Captured Example Runs Explorer (all 10 from docs/example-runs.md)
  // ---------------------------------------------------------------------------
  const CAPTURED_RUNS = [
    {
      num: 1,
      category: "project",
      title: "Trusted project, valid (build-only)",
      exit: 0,
      status: "verified",
      badge: "ok",
      cmd: "leaner check-project --project proj_ok --trust trusted --json",
      output:
        "status=verified | verified_scope=build_only | verification_level=elaborated\n" +
        "  | semantic_alignment=not_checked\n" +
        "checks: project_build=passed, lean_acceptance=passed, error_count=0, warning_count=0",
      note:
        "Explicitly scoped as `build_only`: the project compiled and every module elaborated cleanly, but no axiom audit or theorem-level claim is made."
    },
    {
      num: 2,
      category: "project",
      title: "Trusted project, failing diagnostics",
      exit: 1,
      status: "failed",
      badge: "danger",
      cmd: "leaner check-project --project proj_bad --trust trusted --json",
      output:
        "status=failed | semantic_alignment=not_checked\n" +
        "checks: project_build=failed, lean_acceptance=failed, error_count=2, warning_count=0\n" +
        "reason: lake build failed",
      note:
        "`error_count=2` captures both the tactic error in `FailingProject/Basic.lean` and the consequent import error in the root module, preserving raw JSON lines."
    },
    {
      num: 3,
      category: "sandbox",
      title: "Untrusted project via lake check (bwrap)",
      exit: 0,
      status: "verified",
      badge: "ok",
      cmd: "leaner check-project --project proj_ok --json",
      output:
        "status=verified | verified_scope=sandboxed_project_check\n" +
        "  | verification_level=formally_verified | semantic_alignment=not_checked",
      note:
        "Default mode (`untrusted`). Built inside `bwrap --unshare-all` with cleared environment and read-only root, then replayed through the Lean kernel under a standard-axiom check."
    },
    {
      num: 4,
      category: "candidate",
      title: "Valid candidate with axiom audit",
      exit: 0,
      status: "formally_verified",
      badge: "info",
      cmd: "leaner formalize-and-check --project proj_ok --spec spec.txt \\\n  --candidate fixtures/candidates/valid.lean --trust trusted --json",
      output:
        "status=formally_verified | verified_scope=formal_only\n" +
        "  | verification_level=formally_verified | semantic_alignment=not_checked\n" +
        "checks: project_build=passed, lean_acceptance=passed, error_count=0\n" +
        "axiom_audit: passed\n" +
        "  LeanVerifyCandidate.candidate_no_axioms  -> []\n" +
        "  LeanVerifyCandidate.candidate_classical  -> [propext, Classical.choice, Quot.sound]",
      note:
        "Every generated theorem appears in `axiom_audit.observed`. Only standard axioms are permitted; `semantic_alignment` remains `not_checked`."
    },
    {
      num: 5,
      category: "candidate",
      title: "Candidate with sorry rejected pre-exec",
      exit: 1,
      status: "failed",
      badge: "danger",
      cmd: "leaner formalize-and-check --project proj_ok --spec spec.txt \\\n  --candidate fixtures/candidates/sorry.lean --trust trusted --json",
      output:
        "status=failed\n" +
        "checks: project_build=not_run, lean_acceptance=not_run\n" +
        "reason: forbidden construct 'sorry' detected at line 4; candidate rejected without execution",
      note:
        "Lexical denylist runs before any Lean process starts (`project_build=not_run`). `sorryAx`, custom axioms, and native-evaluation axioms are also blocked by the axiom audit."
    },
    {
      num: 6,
      category: "alignment",
      title: "PyTorch MLP vs. trusted reference (aligned)",
      exit: 0,
      status: "verified",
      badge: "ok",
      cmd: "leaner formalize-and-check --project examples/pytorch_mlp/project \\\n  --spec examples/pytorch_mlp/spec.txt \\\n  --candidate examples/pytorch_mlp/candidate.lean \\\n  --reference examples/pytorch_mlp/reference.lean --trust trusted --json",
      output:
        "status=verified | verified_scope=reference_equivalence\n" +
        "  | verification_level=semantically_aligned | semantic_alignment=approved_by_reference\n" +
        "comparator: accepted | sandboxed: true\n" +
        "theorems: [layer1_shape, layer2_shape, mlp_end_to_end, incompatible_input_rejected]",
      note:
        "`lake comparator` verified exact statement equality for all 4 shape theorems while running the candidate build inside `bwrap`."
    },
    {
      num: 7,
      category: "alignment",
      title: "PyTorch MLP tampered statement (rejected)",
      exit: 1,
      status: "failed",
      badge: "danger",
      cmd: "leaner formalize-and-check --project examples/pytorch_mlp/project \\\n  --spec examples/pytorch_mlp/spec.txt --candidate /tmp/mlp_tampered.lean \\\n  --reference examples/pytorch_mlp/reference.lean --trust trusted --json",
      output:
        "status=failed | verification_level=formally_verified\n" +
        "  | semantic_alignment=rejected_by_reference\n" +
        "checks: project_build=passed, lean_acceptance=passed\n" +
        "reason: the reference check rejected the candidate: compare_statements:\n" +
        "  Challenge and solution theorem statement do not match: 'mlp_end_to_end'",
      note:
        "The altered theorem compiles and passes the axiom audit (`verification_level=formally_verified`), yet fails top-level verification because the statement does not match the reference."
    },
    {
      num: 8,
      category: "sandbox",
      title: "Untrusted candidate (sandboxed only)",
      exit: 0,
      status: "formally_verified",
      badge: "info",
      cmd: "leaner formalize-and-check --project proj_ok --spec spec.txt \\\n  --candidate fixtures/candidates/valid.lean --trust untrusted --json",
      output:
        "status=formally_verified | verified_scope=sandboxed_formal_only\n" +
        "  | semantic_alignment=not_checked",
      note:
        "Executed exclusively inside `bwrap` on a disposable copy of the project; the caller's project directory is never modified."
    },
    {
      num: 9,
      category: "sandbox",
      title: "Deterministic result cache hit",
      exit: 0,
      status: "verified",
      badge: "ok",
      cmd: "leaner check-project --project proj_ok --trust trusted --cache-dir cache --json\n" +
           "leaner check-project --project proj_ok --trust trusted --cache-dir cache --json",
      output:
        "run 1: status=verified | verified_scope=build_only | (no cache_status)\n" +
        "run 2: status=verified | verified_scope=build_only | cache_status=hit",
      note:
        "Key covers project source, manifest, toolchain, policy (including reference, approval, and criteria), candidate, and specification. Model-driven runs and transient failures are never cached."
    },
    {
      num: 10,
      category: "alignment",
      title: "Live NL benchmark (mistral-5-nano, n=12)",
      exit: 0,
      status: "verified",
      badge: "ok",
      cmd: "python3 examples/run_nl_benchmark.py --max-attempts 4 --jobs 6",
      output:
        "=== NL->Lean Benchmark Metrics (mistral-5-nano, n=12) ===\n" +
        "compile_rate_provable:             1.000 (10/10)\n" +
        "proof_rate_provable:               1.000 (10/10)\n" +
        "criteria_coverage_rate_provable:   1.000 (10/10)\n" +
        "semantic_alignment_rate_provable:  1.000 (9/9)\n" +
        "first_attempt_pass_rate_provable:  0.800 (8/10)\n" +
        "repair_recovery:                   2 / 2\n" +
        "false_accept_rate:                 0.000 (0/2)",
      note:
        "Full end-to-end NL criteria → Lean 4 → verification benchmark including `bwrap` sandboxing, multi-criteria coverage, PyTorch Shape IR, and unprovable negative controls."
    }
  ];

  const RUN_FILTERS = [
    { id: "all", label: "All (10)" },
    { id: "project", label: "Project Checks" },
    { id: "candidate", label: "Candidates & Policy" },
    { id: "alignment", label: "Semantic Alignment & NL Eval" },
    { id: "sandbox", label: "Sandbox & Cache" }
  ];

  const runsFilterEl = document.getElementById("runs-filter");
  const runsListEl = document.getElementById("runs-list");
  const runsDetailEl = document.getElementById("runs-detail");
  let activeRunFilter = "all";
  let activeRunNum = 1;

  function renderRuns() {
    runsFilterEl.innerHTML = "";
    RUN_FILTERS.forEach(function (f) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "seg-btn" + (f.id === activeRunFilter ? " active" : "");
      btn.textContent = f.label;
      btn.addEventListener("click", function () {
        activeRunFilter = f.id;
        const filtered = getFilteredRuns();
        if (filtered.length && !filtered.some(function (r) { return r.num === activeRunNum; })) {
          activeRunNum = filtered[0].num;
        }
        renderRuns();
      });
      runsFilterEl.appendChild(btn);
    });

    const filtered = getFilteredRuns();
    runsListEl.innerHTML = "";
    filtered.forEach(function (r) {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "run-item" + (r.num === activeRunNum ? " active" : "");
      item.setAttribute("role", "option");
      item.setAttribute("aria-selected", r.num === activeRunNum ? "true" : "false");
      item.innerHTML =
        '<div><span class="run-item-title">#' + r.num + " · " + escapeHtml(r.title) + "</span>" +
        '<span class="run-item-sub">exit ' + r.exit + " · " + escapeHtml(r.status) + "</span></div>" +
        '<span class="badge ' + r.badge + '">' + escapeHtml(r.status) + "</span>";
      item.addEventListener("click", function () {
        activeRunNum = r.num;
        renderRuns();
      });
      runsListEl.appendChild(item);
    });

    const cur = CAPTURED_RUNS.find(function (r) {
      return r.num === activeRunNum;
    }) || filtered[0];

    runsDetailEl.innerHTML =
      '<div style="display:flex; justify-content:space-between; align-items:center; flex-wrap:wrap; gap:8px; margin-bottom:12px;">' +
        '<h3 style="margin:0;">Run #' + cur.num + ": " + escapeHtml(cur.title) + "</h3>" +
        '<div style="display:flex; gap:6px;">' +
          '<span class="badge ' + cur.badge + '">' + escapeHtml(cur.status) + "</span>" +
          '<span class="badge">exit ' + cur.exit + "</span>" +
        "</div>" +
      "</div>" +
      '<div class="code-box">' +
        '<div class="code-box-head"><span>Command</span><button type="button" class="copy-btn" data-copy-target="run-cmd-code">Copy</button></div>' +
        '<pre><code id="run-cmd-code">' + escapeHtml(cur.cmd) + "</code></pre>" +
      "</div>" +
      '<div class="code-box">' +
        '<div class="code-box-head"><span>Captured Report Summary</span></div>' +
        "<pre><code>" + escapeHtml(cur.output) + "</code></pre>" +
      "</div>" +
      '<p class="small" style="margin-bottom:0;">' + formatInlineCode(cur.note) + "</p>";
  }

  function getFilteredRuns() {
    if (activeRunFilter === "all") return CAPTURED_RUNS;
    return CAPTURED_RUNS.filter(function (r) {
      return r.category === activeRunFilter;
    });
  }

  // ---------------------------------------------------------------------------
  // Utilities
  // ---------------------------------------------------------------------------
  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function formatInlineCode(str) {
    return escapeHtml(str).replace(/`([^`]+)`/g, "<code>$1</code>");
  }

  // ---------------------------------------------------------------------------
  // Initialize all widgets
  // ---------------------------------------------------------------------------
  renderPipeline();
  renderBuilder();
  simSourceEl.value = SIM_PRESETS[0].source;
  simImportsEl.value = SIM_PRESETS[0].imports;
  renderSimPresets();
  evaluateSimulator();
  renderBenchmarks();
  renderReportInspector();
  renderDocker();
  renderPytorch();
  renderRuns();
})();
