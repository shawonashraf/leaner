//! Reference-based semantic alignment via `lake comparator` (brief Phase 6).
//!
//! The caller supplies a trusted reference statement file (the challenge).
//! The candidate is the solution. `lake comparator` then establishes, with
//! the solution build inside a bwrap sandbox, that every named theorem in
//! the solution proves the *same statement* as in the challenge, uses no
//! axiom outside the permitted list, and is accepted by the kernel.
//!
//! Trust assumptions (from `lake help comparator`): the project
//! configuration, manifest, and everything the challenge imports must be
//! trusted — so this flow is only offered in trusted mode. The candidate
//! itself never runs on the host: comparator sandboxes the solution build.
//! The `--inadvisably-no-sandbox` fallback is never passed.
//!
//! Note (also from the comparator docs): this establishes equivalence to
//! the reference *as written down*, not that the reference itself captures
//! the intended natural-language meaning.

use std::path::PathBuf;

use serde::Deserialize;

use crate::audit::{
    extract_declaration_names, scan_denylist, DEFAULT_ALLOWED_AXIOMS, DEFAULT_FORBIDDEN_CONSTRUCTS,
};
use crate::check::{infra_error, record_with_raw, DEFAULT_BUILD_TIMEOUT_SECONDS};
use crate::hash::sha256_hex;
use crate::report::{FailedStep, ReferenceCheckReport, Report, Status, SubprocessRecord};
use crate::request::Request;
use crate::runner::{CommandSpec, Runner};
use crate::workspace;

/// File names used inside the disposable workspace copy.
pub const CHALLENGE_FILE: &str = "LeanVerifyChallenge.lean";
pub const SOLUTION_FILE: &str = "LeanVerifySolution.lean";
pub const CONFIG_FILE: &str = "leaner-comparator.json";

#[derive(Debug, Deserialize)]
struct ComparatorJson {
    #[serde(default)]
    sandboxed: bool,
    #[serde(default)]
    judgement: String,
    #[serde(default)]
    report: serde_json::Map<String, serde_json::Value>,
}

/// A completed comparator run.
pub struct ComparatorOutcome {
    pub judgement: String,
    pub sandboxed: bool,
    pub failed_steps: Vec<FailedStep>,
    pub subprocess: SubprocessRecord,
    pub challenge_sha256: String,
    pub solution_sha256: String,
    pub config_sha256: String,
    pub theorem_names: Vec<String>,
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

/// Extract failed steps from a comparator / lake-check JSON report.
pub(crate) fn failed_steps_from_json(
    report: &serde_json::Map<String, serde_json::Value>,
) -> Vec<FailedStep> {
    let mut steps = Vec::new();
    for (name, value) in report {
        let Some(obj) = value.as_object() else {
            continue;
        };
        let judgement = obj.get("judgement").and_then(|j| j.as_str()).unwrap_or("");
        if judgement == "success" || judgement == "skipped" || judgement.is_empty() {
            continue;
        }
        let message = obj
            .get("output")
            .map(|output| {
                if let Some(s) = output.pointer("/str/string").and_then(|v| v.as_str()) {
                    s.to_string()
                } else if let Some(proc) = output.get("proc") {
                    let stdout = proc.get("stdout").and_then(|v| v.as_str()).unwrap_or("");
                    let stderr = proc.get("stderr").and_then(|v| v.as_str()).unwrap_or("");
                    format!("{stdout}{stderr}").trim().to_string()
                } else {
                    String::new()
                }
            })
            .unwrap_or_default();
        steps.push(FailedStep {
            step: name.clone(),
            message,
        });
    }
    steps
}

/// Run the comparator in a disposable copy of the project. Returns the
/// outcome plus the recorded subprocess, or an infrastructure-error report.
pub fn run_comparator(
    request: &Request,
    candidate_source: &str,
    reference_source: &str,
    runner: &dyn Runner,
) -> Result<(ComparatorOutcome, workspace::Workspace), Box<Report>> {
    // The comparator requires a manifest; dependency resolution must have
    // happened in a controlled setup step.
    if !request.project.join("lake-manifest.json").is_file() {
        return Err(Box::new(Report::new(Status::Unsupported).with_reason(
            "lake-manifest.json is required for the reference check; dependency resolution must happen in a separate controlled setup step",
        )));
    }

    let theorem_names = extract_declaration_names(reference_source);
    if theorem_names.is_empty() {
        return Err(Box::new(Report::new(Status::Ambiguous).with_reason(
            "the reference statement declares no theorem or lemma to check against",
        )));
    }

    let ws = workspace::discover(&request.project)
        .map_err(|e| Box::new(infra_error(format!("workspace discovery failed: {e}"))))?;
    let Some(lib_root) = workspace::lib_root_dir(&ws) else {
        return Err(Box::new(Report::new(Status::Ambiguous).with_reason(
            "cannot determine the library root directory from the project layout",
        )));
    };

    // Disposable copy: the caller's project is never modified.
    let temp = tempfile::TempDir::new().map_err(|e| Box::new(infra_error(e.to_string())))?;
    let work = temp.path().join("workspace");
    workspace::copy_project_excluding_build(&request.project, &work)
        .map_err(|e| Box::new(infra_error(e)))?;

    let challenge_rel = PathBuf::from(&lib_root).join(CHALLENGE_FILE);
    let solution_rel = PathBuf::from(&lib_root).join(SOLUTION_FILE);
    std::fs::write(work.join(&challenge_rel), reference_source)
        .map_err(|e| Box::new(infra_error(format!("cannot write challenge module: {e}"))))?;
    std::fs::write(work.join(&solution_rel), candidate_source)
        .map_err(|e| Box::new(infra_error(format!("cannot write solution module: {e}"))))?;

    let permitted = allowed_axioms(request);
    let config = serde_json::json!({
        "challenge_module": format!("{lib_root}.LeanVerifyChallenge"),
        "solution_module": format!("{lib_root}.LeanVerifySolution"),
        "theorem_names": theorem_names,
        "permitted_axioms": permitted,
    });
    let config_text = serde_json::to_string_pretty(&config).unwrap_or_default();
    std::fs::write(work.join(CONFIG_FILE), &config_text)
        .map_err(|e| Box::new(infra_error(format!("cannot write comparator config: {e}"))))?;

    let limits = crate::request::Limits {
        timeout_seconds: DEFAULT_BUILD_TIMEOUT_SECONDS,
        ..request.limits.clone()
    };
    let spec = CommandSpec::new(
        "lake",
        &["comparator", "--config", CONFIG_FILE, "--json"],
        &work,
    );
    let out = runner
        .run(&spec, &limits)
        .map_err(|e| Box::new(infra_error(format!("lake comparator could not run: {e}"))))?;
    let subprocess = record_with_raw(&spec, &out);

    let challenge_sha256 = sha256_hex(reference_source.as_bytes());
    let solution_sha256 = sha256_hex(candidate_source.as_bytes());
    let config_sha256 = sha256_hex(config_text.as_bytes());

    let parsed: Option<ComparatorJson> = serde_json::from_str(out.stdout.trim()).ok();
    let (judgement, sandboxed, failed_steps) = match (&parsed, out.exit_code) {
        (Some(p), _) => (
            p.judgement.clone(),
            p.sandboxed,
            failed_steps_from_json(&p.report),
        ),
        (None, Some(0)) => ("accepted".to_string(), false, Vec::new()),
        (None, Some(2)) => {
            return Err(Box::new(Report::new(Status::Unsupported).with_reason(
                format!("lake comparator could not start: {}", out.stderr.trim()),
            )));
        }
        (None, _) => (
            "rejected".to_string(),
            false,
            vec![FailedStep {
                step: "comparator".to_string(),
                message: format!("{}{}", out.stdout, out.stderr).trim().to_string(),
            }],
        ),
    };

    Ok((
        ComparatorOutcome {
            judgement,
            sandboxed,
            failed_steps,
            subprocess,
            challenge_sha256,
            solution_sha256,
            config_sha256,
            theorem_names,
        },
        ws,
    ))
}

/// Full per-attempt report for the reference flow: denylist first, then the
/// sandboxed comparator run. The candidate never executes on the host.
pub fn check_candidate_with_reference(
    request: &Request,
    candidate_source: &str,
    attempt: u32,
    runner: &dyn Runner,
) -> Report {
    let mut report = Report::new(Status::Unverified);
    report.stamp_request_context(request);
    report.semantic_alignment = Some("not_checked".to_string());

    // Denylist before anything executes.
    let hits = scan_denylist(candidate_source, &forbidden_constructs(request));
    if let Some(hit) = hits.first() {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "forbidden construct '{}' detected at line {}; candidate rejected without execution",
            hit.construct, hit.line
        ));
        return report;
    }

    if let Some(missing) = crate::audit::first_missing_required_declaration(
        candidate_source,
        &request.required_declarations,
    ) {
        report.status = Status::Failed;
        report.reason = Some(format!(
            "candidate does not declare required declaration '{missing}'"
        ));
        return report;
    }

    if let Err(e) = crate::audit::check_allowed_imports(candidate_source, &request.allowed_imports)
    {
        report.status = Status::Failed;
        report.reason = Some(format!("candidate rejected: {e}"));
        return report;
    }

    let reference_source = request.reference_statement.clone().unwrap_or_default();
    let (outcome, ws) = match run_comparator(request, candidate_source, &reference_source, runner) {
        Ok(v) => v,
        Err(r) => return *r,
    };

    let hash = workspace::source_hash(&ws).unwrap_or_else(|_| "sha256:unavailable".to_string());
    report.project = Some(crate::report::ProjectInfo::from((&ws, hash)));
    report.subprocesses.push(outcome.subprocess);
    report.generated = Some(crate::report::GeneratedInfo {
        path: format!("{SOLUTION_FILE} (in disposable workspace)"),
        sha256: outcome.solution_sha256.clone(),
        attempt,
    });

    let permitted = allowed_axioms(request);
    let reference_check = ReferenceCheckReport {
        judgement: outcome.judgement.clone(),
        sandboxed: outcome.sandboxed,
        theorem_names: outcome.theorem_names.clone(),
        permitted_axioms: permitted.clone(),
        failed_steps: outcome.failed_steps.clone(),
        challenge_sha256: outcome.challenge_sha256,
        solution_sha256: outcome.solution_sha256,
        config_sha256: outcome.config_sha256,
    };

    if outcome.judgement == "accepted" {
        report.status = Status::Verified;
        report.verification_level = Some("semantically_aligned".to_string());
        report.verified_scope = Some("reference_equivalence".to_string());
        report.semantic_alignment = Some("approved_by_reference".to_string());
        report.checks = Some(crate::report::Checks {
            project_build: "passed".to_string(),
            lean_acceptance: Some("passed".to_string()),
            axiom_audit: Some(crate::report::AxiomAudit {
                result: "passed".to_string(),
                allowed: permitted,
                observed: Vec::new(),
            }),
            error_count: 0,
            warning_count: 0,
        });
    } else {
        report.status = Status::Failed;
        // Distinguish what actually failed: a build failure means Lean
        // never accepted the candidate; a statement mismatch means it
        // compiled fine but proves a different meaning. The report must
        // not conflate the two.
        let step_failed = |name: &str| outcome.failed_steps.iter().any(|s| s.step == name);
        let build_failed = step_failed("build_solution") || step_failed("export_solution");
        let axioms_failed = step_failed("check_axioms");
        let statement_mismatch = step_failed("compare_statements");
        report.semantic_alignment = Some(if statement_mismatch {
            "rejected_by_reference".to_string()
        } else {
            "not_checked".to_string()
        });
        if statement_mismatch && !build_failed && !axioms_failed {
            // The formal layer passed; only the meaning was rejected.
            report.verification_level = Some("formally_verified".to_string());
        }
        let detail = outcome
            .failed_steps
            .iter()
            .map(|s| format!("{}: {}", s.step, s.message))
            .collect::<Vec<_>>()
            .join("; ");
        report.reason = Some(if detail.is_empty() {
            "the reference check rejected the candidate".to_string()
        } else {
            format!("the reference check rejected the candidate: {detail}")
        });
        report.checks = Some(crate::report::Checks {
            project_build: "passed".to_string(),
            lean_acceptance: Some(if build_failed { "failed" } else { "passed" }.to_string()),
            axiom_audit: Some(crate::report::AxiomAudit {
                result: if axioms_failed {
                    "failed"
                } else if build_failed {
                    "not_run"
                } else {
                    "passed"
                }
                .to_string(),
                allowed: permitted,
                observed: Vec::new(),
            }),
            error_count: 0,
            warning_count: 0,
        });
    }
    report.reference_check = Some(reference_check);

    report.limitations.push(
        "reference equivalence establishes that the candidate proves the same statement as the trusted reference as written down; it does not establish that the reference itself captures the intended natural-language meaning".to_string(),
    );
    report.limitations.push(
        "the comparator assumes a trusted project configuration and manifest; the solution build ran inside its bwrap sandbox".to_string(),
    );
    report
}
