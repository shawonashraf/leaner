//! Candidate checking: the deterministic half of `formalize-and-check`.
//!
//! A candidate — from a model or a human — is untrusted input. In trusted
//! mode the caller has approved host execution; the pipeline still applies
//! the strict denylist before anything runs, wraps the declarations in a
//! runner-owned namespace, appends the audit commands itself, and requires
//! both Lean acceptance and a passing axiom audit for a formal verdict.
//!
//! Semantic alignment is a separate question and is never decided here.

use std::path::PathBuf;

use crate::audit::{
    build_audit_module, check_axiom_policy, parse_axiom_reports, scan_denylist, AxiomReport,
    CANDIDATE_NAMESPACE, DEFAULT_ALLOWED_AXIOMS, DEFAULT_FORBIDDEN_CONSTRUCTS,
};
use crate::check::{build_project, infra_error, record, record_with_raw};
use crate::diagnostics::{parse_json_diagnostics, Severity};
use crate::hash::sha256_hex;
use crate::report::{
    AxiomAudit, Checks, GeneratedInfo, ProjectInfo, Report, Status, TheoremAxioms,
};
use crate::request::{Limits, Request};
use crate::runner::{CommandSpec, Runner};
use crate::workspace;

pub struct CandidateInput {
    /// The candidate source, exactly as proposed.
    pub source: String,
    /// Label for provenance, e.g. the file name or "model-attempt-2".
    pub name: String,
    pub attempt: u32,
}

fn forbidden_constructs(request: &Request) -> Vec<String> {
    if request.forbidden_constructs.is_empty() {
        DEFAULT_FORBIDDEN_CONSTRUCTS
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        request.forbidden_constructs.clone()
    }
}

fn allowed_axioms(request: &Request) -> Vec<String> {
    match &request.allowed_axioms {
        Some(axioms) => axioms.clone(),
        None => DEFAULT_ALLOWED_AXIOMS
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}

/// Fail the candidate when a required declaration is missing, naming it.
fn check_required_declarations(request: &Request, source: &str, report: &mut Report) -> bool {
    if let Some(missing) =
        crate::audit::first_missing_required_declaration(source, &request.required_declarations)
    {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "candidate does not declare required declaration '{missing}'"
        ));
        true
    } else {
        false
    }
}

/// Write the audit module to a unique file outside the project tree and
/// return its path and content hash.
fn write_candidate_file(
    request: &Request,
    module_source: &str,
    attempt: u32,
) -> Result<(PathBuf, String), Box<Report>> {
    let hash = sha256_hex(module_source.as_bytes());
    let short = &hash["sha256:".len().."sha256:".len() + 12];
    let file_name = format!("leaner-candidate-{attempt}-{short}.lean");
    let path = match &request.output_dir {
        Some(dir) => {
            if let Err(e) = std::fs::create_dir_all(dir) {
                return Err(Box::new(infra_error(format!(
                    "cannot create output dir: {e}"
                ))));
            }
            dir.join(file_name)
        }
        None => std::env::temp_dir().join(file_name),
    };
    if let Err(e) = std::fs::write(&path, module_source) {
        return Err(Box::new(infra_error(format!(
            "cannot write candidate file: {e}"
        ))));
    }
    Ok((path, hash))
}

pub fn check_candidate(
    request: &Request,
    candidate: CandidateInput,
    runner: &dyn Runner,
) -> Report {
    let mut report = Report::new(Status::Unverified);
    report.stamp_request_context(request);
    report.semantic_alignment = Some("not_checked".to_string());

    // Layer 1: denylist scan before anything is executed. Known-bad code is
    // rejected without running, which is both safer and faster.
    let hits = scan_denylist(&candidate.source, &forbidden_constructs(request));
    if let Some(hit) = hits.first() {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "forbidden construct '{}' detected at line {}; candidate rejected without execution",
            hit.construct, hit.line
        ));
        report.checks = Some(Checks {
            project_build: "not_run".to_string(),
            lean_acceptance: Some("not_run".to_string()),
            axiom_audit: Some(AxiomAudit {
                result: "not_run".to_string(),
                allowed: allowed_axioms(request),
                observed: Vec::new(),
            }),
            error_count: 0,
            warning_count: 0,
        });
        report.limitations.push(
            "semantic alignment with the natural-language specification was not checked"
                .to_string(),
        );
        return report;
    }

    if check_required_declarations(request, &candidate.source, &mut report) {
        return report;
    }

    // Layer 2: build the project so the candidate can be elaborated against
    // its environment.
    let (workspace, hash, build_spec, build_out) = match build_project(request, runner) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    report.project = Some(ProjectInfo::from((&workspace, hash)));
    report.subprocesses.push(record(&build_spec, &build_out));
    let build_ok = !build_out.timed_out && build_out.exit_code == Some(0);
    if !build_ok {
        report.status = Status::Failed;
        report.reason = Some("lake build failed; candidate was not elaborated".to_string());
        report.checks = Some(Checks {
            project_build: "failed".to_string(),
            lean_acceptance: Some("not_run".to_string()),
            axiom_audit: Some(AxiomAudit {
                result: "not_run".to_string(),
                allowed: allowed_axioms(request),
                observed: Vec::new(),
            }),
            error_count: 0,
            warning_count: 0,
        });
        return report;
    }

    // Layer 3: wrap the candidate in the runner-owned namespace and append
    // the runner-owned audit commands.
    let module_source = match build_audit_module(&candidate.source, &request.allowed_imports) {
        Ok(m) => m,
        Err(e) => {
            report.status = Status::Failed;
            report.reason = Some(format!("candidate rejected: {e}"));
            report.checks = Some(Checks {
                project_build: "passed".to_string(),
                lean_acceptance: Some("not_run".to_string()),
                axiom_audit: Some(AxiomAudit {
                    result: "not_run".to_string(),
                    allowed: allowed_axioms(request),
                    observed: Vec::new(),
                }),
                error_count: 0,
                warning_count: 0,
            });
            return report;
        }
    };
    let (path, module_hash) = match write_candidate_file(request, &module_source, candidate.attempt)
    {
        Ok(v) => v,
        Err(r) => return *r,
    };
    report.generated = Some(GeneratedInfo {
        path: path.to_string_lossy().into_owned(),
        sha256: module_hash,
        attempt: candidate.attempt,
    });

    // Layer 4: elaborate with Lean, JSON diagnostics enabled.
    let spec = CommandSpec::new(
        "lake",
        &["env", "lean", "--json", &path.to_string_lossy()],
        &workspace.root,
    );
    let out = match runner.run(&spec, &request.limits) {
        Ok(o) => o,
        Err(e) => return infra_error(format!("lean could not run on candidate: {e}")),
    };
    report.subprocesses.push(record(&spec, &out));
    let mut diagnostics = parse_json_diagnostics(&out.stdout);
    diagnostics.extend(parse_json_diagnostics(&out.stderr));
    let error_count = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warning_count = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    let sorry_warnings = diagnostics.iter().filter(|d| d.is_sorry_warning()).count();
    report.diagnostics = diagnostics;

    // Layer 5: axiom audit. Every declared theorem must produce a report;
    // a missing report is a failure, never a silent pass.
    let expected_names = crate::audit::extract_declaration_names(&candidate.source);
    let reports = parse_axiom_reports(&report.diagnostics);
    let mut observed: Vec<TheoremAxioms> = Vec::new();
    let mut missing = Vec::new();
    for name in &expected_names {
        let full = format!("{CANDIDATE_NAMESPACE}.{name}");
        match reports.iter().find(|r: &&AxiomReport| r.theorem == full) {
            Some(r) => observed.push(TheoremAxioms {
                theorem: r.theorem.clone(),
                axioms: r.axioms.clone(),
            }),
            None => missing.push(full),
        }
    }

    let lean_ok = error_count == 0 && sorry_warnings == 0 && !out.timed_out && missing.is_empty();
    let policy_result = if lean_ok {
        let refs: Vec<AxiomReport> = observed
            .iter()
            .map(|o| AxiomReport {
                theorem: o.theorem.clone(),
                axioms: o.axioms.clone(),
            })
            .collect();
        check_axiom_policy(&refs, &allowed_axioms(request))
    } else {
        Ok(())
    };

    let audit_result = if !lean_ok {
        "not_run"
    } else if policy_result.is_ok() {
        "passed"
    } else {
        "failed"
    };
    report.checks = Some(Checks {
        project_build: "passed".to_string(),
        lean_acceptance: Some(
            if error_count == 0 && !out.timed_out {
                "passed"
            } else {
                "failed"
            }
            .to_string(),
        ),
        axiom_audit: Some(AxiomAudit {
            result: audit_result.to_string(),
            allowed: allowed_axioms(request),
            observed,
        }),
        error_count,
        warning_count,
    });

    // Verdict: formal success requires Lean acceptance AND the axiom audit.
    // Semantic alignment is explicitly out of scope for this verdict.
    if out.timed_out {
        report.status = Status::Unverified;
        report.reason = Some("candidate elaboration timed out; the verdict is unknown".to_string());
    } else if error_count > 0 {
        report.status = Status::Failed;
        report.reason = Some("Lean rejected the candidate".to_string());
    } else if sorry_warnings > 0 {
        report.status = Status::Failed;
        report.reason = Some(
            "candidate contains a `sorry` warning; incomplete proofs fail strict mode".to_string(),
        );
    } else if !missing.is_empty() {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "axiom report missing for: {}; refusing to accept silently",
            missing.join(", ")
        ));
    } else if let Err(violation) = policy_result {
        report.status = Status::Failed;
        report.reason = Some(violation.to_string());
    } else {
        report.status = Status::FormallyVerified;
        report.verification_level = Some("formally_verified".to_string());
        report.verified_scope = Some("formal_only".to_string());
    }

    report.limitations.push(
        "formal_only scope: Lean acceptance and the axiom audit passed, but semantic alignment with the natural-language specification was not checked".to_string(),
    );
    report.limitations.push(
        "the denylist is defense in depth, not a security boundary; imported code and macros can hide behavior a text scan does not reveal".to_string(),
    );
    report
}

/// Untrusted candidate checking: the candidate runs only inside Lake's
/// bwrap sandbox. The project is copied to a disposable workspace (the
/// caller's project is never modified), the candidate module is added
/// there, and `lake check` builds everything — project configuration
/// included — inside the sandbox, then replays the export through the
/// kernel with a standard-axiom check.
///
/// Returns the report and the process exit code (5 when a required
/// isolation capability is missing).
pub fn check_candidate_untrusted(
    request: &Request,
    candidate: CandidateInput,
    runner: &dyn Runner,
) -> (Report, u8) {
    use crate::audit::parse_info_axiom_lines;
    use crate::comparator::failed_steps_from_json;
    use crate::sandbox::detect_capabilities;

    let mut report = Report::new(Status::Unverified);
    report.stamp_request_context(request);
    report.semantic_alignment = Some("not_checked".to_string());

    if !request.project.join("lake-manifest.json").is_file() {
        return (
            Report::new(Status::Unsupported).with_reason(
                "lake-manifest.json is required for sandboxed candidate checking; dependency resolution must happen in a separate controlled setup step",
            ),
            3,
        );
    }

    let capabilities = detect_capabilities(runner);
    if !capabilities.bwrap || !capabilities.lake_check {
        return (
            Report::new(Status::Unsupported).with_reason(
                "required isolation is unavailable (bwrap or lake check missing); refusing to run untrusted code on the host",
            ),
            5,
        );
    }

    // Denylist before anything executes (defense in depth; the sandbox is
    // the real boundary).
    let hits = scan_denylist(&candidate.source, &forbidden_constructs(request));
    if let Some(hit) = hits.first() {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "forbidden construct '{}' detected at line {}; candidate rejected without execution",
            hit.construct, hit.line
        ));
        return (report, 1);
    }

    if check_required_declarations(request, &candidate.source, &mut report) {
        return (report, 1);
    }

    let module_source = match build_audit_module(&candidate.source, &request.allowed_imports) {
        Ok(m) => m,
        Err(e) => {
            report.status = Status::Failed;
            report.reason = Some(format!("candidate rejected: {e}"));
            return (report, 1);
        }
    };

    let ws = match workspace::discover(&request.project) {
        Ok(ws) => ws,
        Err(e) => return (infra_error(format!("workspace discovery failed: {e}")), 4),
    };
    let Some(lib_root) = workspace::lib_root_dir(&ws) else {
        return (
            Report::new(Status::Ambiguous)
                .with_reason("cannot determine the library root directory from the project layout"),
            3,
        );
    };
    let Some(root_module) = workspace::root_module_file(&ws) else {
        return (
            Report::new(Status::Ambiguous)
                .with_reason("no root module file found at the project root"),
            3,
        );
    };

    // Disposable copy; the caller's project is never modified.
    let temp = match tempfile::TempDir::new() {
        Ok(t) => t,
        Err(e) => return (infra_error(e.to_string()), 4),
    };
    let work = temp.path().join("workspace");
    if let Err(e) = workspace::copy_project_excluding_build(&request.project, &work) {
        return (infra_error(format!("cannot copy project: {e}")), 4);
    }

    let module_rel = std::path::PathBuf::from(&lib_root).join("LeanVerifyCandidate.lean");
    if let Err(e) = std::fs::write(work.join(&module_rel), &module_source) {
        return (
            infra_error(format!("cannot write candidate module: {e}")),
            4,
        );
    }
    // Make the candidate module reachable from the root module so the
    // sandboxed build elaborates it.
    // Strip against the canonicalized workspace root, not the (possibly
    // relative) request path, so relative --project values work.
    let root_rel = root_module
        .strip_prefix(&ws.root)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|_| std::path::PathBuf::from("Root.lean"));
    let import_line = format!("\nimport {lib_root}.LeanVerifyCandidate\n");
    let root_path = work.join(&root_rel);
    match std::fs::read_to_string(&root_path) {
        Ok(existing) => {
            if let Err(e) = std::fs::write(&root_path, format!("{existing}{import_line}")) {
                return (infra_error(format!("cannot update root module: {e}")), 4);
            }
        }
        Err(e) => return (infra_error(format!("cannot read root module: {e}")), 4),
    }

    let hash = workspace::source_hash(&ws).unwrap_or_else(|_| "sha256:unavailable".to_string());
    report.project = Some(ProjectInfo::from((&ws, hash)));
    report.generated = Some(GeneratedInfo {
        path: format!("{lib_root}/LeanVerifyCandidate.lean (in disposable workspace)"),
        sha256: sha256_hex(module_source.as_bytes()),
        attempt: candidate.attempt,
    });

    let limits = Limits {
        timeout_seconds: crate::check::DEFAULT_BUILD_TIMEOUT_SECONDS,
        ..request.limits.clone()
    };
    let spec = CommandSpec::new("lake", &["check", "--json"], &work);
    let out = match runner.run(&spec, &limits) {
        Ok(o) => o,
        Err(e) => return (infra_error(format!("lake check could not run: {e}")), 4),
    };
    report.subprocesses.push(record_with_raw(&spec, &out));

    // With --json, the build log (which carries the `#print axioms` info
    // lines) is embedded as escaped strings inside the JSON report. Collect
    // every string in the parsed report — JSON parsing unescapes them — plus
    // the raw streams, and parse axiom evidence from all of it.
    fn collect_strings(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(items) => {
                for item in items {
                    collect_strings(item, out);
                }
            }
            serde_json::Value::Object(map) => {
                for value in map.values() {
                    collect_strings(value, out);
                }
            }
            _ => {}
        }
    }

    let parsed: Option<serde_json::Value> = serde_json::from_str(out.stdout.trim()).ok();
    let mut texts = Vec::new();
    if let Some(parsed) = &parsed {
        collect_strings(parsed, &mut texts);
    }
    texts.push(out.stdout.clone());
    texts.push(out.stderr.clone());
    let combined = texts.join("\n");
    let judgement = parsed
        .as_ref()
        .and_then(|v| v.get("judgement"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let sandboxed = parsed
        .as_ref()
        .and_then(|v| v.get("sandboxed"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // Per-theorem axiom evidence from the sandboxed build's info lines.
    // Match every declared theorem explicitly so missing reports fail closed
    // and duplicate stream occurrences are deduplicated.
    let expected_names = crate::audit::extract_declaration_names(&candidate.source);
    let axiom_reports = parse_info_axiom_lines(&combined);
    let mut observed: Vec<TheoremAxioms> = Vec::new();
    let mut matched_reports: Vec<AxiomReport> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for name in &expected_names {
        let full = format!("{CANDIDATE_NAMESPACE}.{name}");
        match axiom_reports.iter().find(|r| r.theorem == full) {
            Some(r) => {
                observed.push(TheoremAxioms {
                    theorem: r.theorem.clone(),
                    axioms: r.axioms.clone(),
                });
                matched_reports.push(r.clone());
            }
            None => missing.push(full),
        }
    }
    let policy = check_axiom_policy(&matched_reports, &allowed_axioms(request));

    let failed_steps = parsed
        .as_ref()
        .and_then(|v| v.get("report"))
        .and_then(|v| v.as_object())
        .map(failed_steps_from_json)
        .unwrap_or_default();

    if out.timed_out {
        report.status = Status::Unverified;
        report.reason = Some("the sandboxed check timed out; the verdict is unknown".to_string());
    } else if judgement == "accepted" && missing.is_empty() && policy.is_ok() {
        report.status = Status::FormallyVerified;
        report.verification_level = Some("formally_verified".to_string());
        report.verified_scope = Some("sandboxed_formal_only".to_string());
        report.checks = Some(Checks {
            project_build: "passed".to_string(),
            lean_acceptance: Some("passed".to_string()),
            axiom_audit: Some(AxiomAudit {
                result: "passed".to_string(),
                allowed: allowed_axioms(request),
                observed,
            }),
            error_count: 0,
            warning_count: 0,
        });
    } else if judgement == "accepted" && !missing.is_empty() {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "axiom report missing for: {}; refusing to accept silently",
            missing.join(", ")
        ));
        report.checks = Some(Checks {
            project_build: "passed".to_string(),
            lean_acceptance: Some("passed".to_string()),
            axiom_audit: Some(AxiomAudit {
                result: "failed".to_string(),
                allowed: allowed_axioms(request),
                observed,
            }),
            error_count: 0,
            warning_count: 0,
        });
    } else if judgement == "accepted" {
        // lake check accepted but our stricter per-theorem policy did not.
        report.status = Status::Failed;
        report.reason = Some(policy.unwrap_err().to_string());
        report.checks = Some(Checks {
            project_build: "passed".to_string(),
            lean_acceptance: Some("passed".to_string()),
            axiom_audit: Some(AxiomAudit {
                result: "failed".to_string(),
                allowed: allowed_axioms(request),
                observed,
            }),
            error_count: 0,
            warning_count: 0,
        });
    } else if out.exit_code == Some(2) || (!sandboxed && judgement.is_empty()) {
        return (
            Report::new(Status::Unsupported).with_reason(format!(
                "the bwrap sandbox could not be established; refusing to fall back to host execution: {}",
                out.stderr.trim()
            )),
            5,
        );
    } else {
        report.status = Status::Failed;
        let detail = failed_steps
            .iter()
            .map(|s| format!("{}: {}", s.step, s.message))
            .collect::<Vec<_>>()
            .join("; ");
        report.reason = Some(if detail.is_empty() {
            "the sandboxed build or kernel replay failed".to_string()
        } else {
            format!("the sandboxed check failed: {detail}")
        });
        report.checks = Some(Checks {
            project_build: "failed".to_string(),
            lean_acceptance: Some("failed".to_string()),
            axiom_audit: Some(AxiomAudit {
                result: "not_run".to_string(),
                allowed: allowed_axioms(request),
                observed,
            }),
            error_count: 0,
            warning_count: 0,
        });
    }

    report.limitations.push(
        "sandboxed formal scope: the project and candidate were built inside Lake's bwrap sandbox and replayed through the kernel; semantic alignment was not checked".to_string(),
    );
    report.limitations.push(
        "containment relies on the pinned toolchain's lake check sandbox (bwrap --unshare-all, cleared environment, read-only root)".to_string(),
    );
    let code = report.status.exit_code() as u8;
    (report, code)
}
