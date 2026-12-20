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
use crate::check::{build_project, infra_error, record};
use crate::diagnostics::{parse_json_diagnostics, Severity};
use crate::hash::sha256_hex;
use crate::report::{
    AxiomAudit, Checks, GeneratedInfo, ProjectInfo, Report, Status, TheoremAxioms,
};
use crate::request::Request;
use crate::runner::{CommandSpec, Runner};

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
    // The request contract gains an allowed_axioms field in a later phase;
    // strict mode always uses the default set for now.
    let _ = request;
    DEFAULT_ALLOWED_AXIOMS
        .iter()
        .map(|s| s.to_string())
        .collect()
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
    let file_name = format!("lean-verify-candidate-{attempt}-{short}.lean");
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
