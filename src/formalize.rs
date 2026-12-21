//! The bounded formalization and repair loop (brief section 5) and the
//! semantic-alignment upgrades (brief Phase 6).
//!
//! Explicit state machine, no hidden retries: each attempt asks the model
//! for a candidate, validates the response envelope as data (including
//! per-criterion coverage when criteria are supplied), runs the
//! deterministic checks (sandboxed in `untrusted`/`auto` mode, host or
//! sandboxed-comparator in `trusted` mode), and feeds diagnostics back for
//! bounded repair. Only Lean acceptance plus a passing axiom audit yields a
//! formal success; a failed model call is never recorded as a failed proof.

use serde::Deserialize;

use crate::audit::{extract_declaration_names, CANDIDATE_NAMESPACE};
use crate::candidate::{check_candidate, check_candidate_untrusted, CandidateInput};
use crate::comparator::check_candidate_with_reference;
use crate::model::{ModelAdapter, ModelContext};
use crate::report::{AttemptRecord, CriterionCoverage, ProposalInfo, Report, Status};
use crate::request::{Request, Trust};
use crate::runner::Runner;
use crate::workspace;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CriteriaMapping {
    criterion_id: String,
    declaration: String,
    #[serde(default)]
    notes: String,
}

/// The response envelope the loop requires. `source` is mandatory; the
/// formal statement, assumptions, and criteria mapping are recorded in
/// `report.proposal` so a reviewer can inspect meaning without reading
/// tactics.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateEnvelope {
    source: String,
    #[serde(default)]
    formal_statement: Option<String>,
    #[serde(default)]
    assumptions: Vec<String>,
    #[serde(default)]
    criteria_map: Vec<CriteriaMapping>,
}

/// Cap on diagnostic lines fed back to the model per attempt.
const MAX_FEEDBACK_DIAGNOSTICS: usize = 20;

/// Cap on total project module source bytes included in model context.
const MAX_PROJECT_CONTEXT_BYTES: usize = 16 * 1024;

/// Upgrade a formal pass to `verified` when the caller supplies a human
/// approval record. Never rescues a formal failure, and never applies when
/// a reference check already decided the semantic question.
pub fn apply_human_approval(request: &Request, mut report: Report) -> Report {
    if let Some(token) = &request.human_approval {
        if report.status == Status::FormallyVerified {
            report.status = Status::Verified;
            report.verification_level = Some("semantically_aligned".to_string());
            report.verified_scope = Some("human_approved".to_string());
            report.semantic_alignment = Some("approved_by_human".to_string());
            report.human_approval = Some(token.clone());
            report.limitations.push(
                "semantic alignment rests on a caller-asserted human approval record; this program cannot verify the reviewer's judgement".to_string(),
            );
        }
    }
    report
}

/// Evaluate one candidate attempt through the appropriate deterministic
/// path and return both the report and its exact process exit code (e.g.
/// exit 5 when a required sandbox is unavailable).
pub fn evaluate_attempt_with_code(
    request: &Request,
    source: &str,
    attempt: u32,
    runner: &dyn Runner,
) -> (Report, u8) {
    match request.trust {
        Trust::Untrusted | Trust::Auto => {
            if request.reference_statement.is_some() {
                let r = Report::new(Status::Unsupported).with_reason(
                    "the reference check via lake comparator assumes a trusted project configuration; it is not offered for untrusted projects",
                );
                let code = r.status.exit_code() as u8;
                return (r, code);
            }
            let (report, code) = check_candidate_untrusted(
                request,
                CandidateInput {
                    source: source.to_string(),
                    name: format!("model-attempt-{attempt}"),
                    attempt,
                },
                runner,
            );
            let report = apply_human_approval(request, report);
            let final_code = if report.status.exit_code() != code as i32 && code != 5 {
                report.status.exit_code() as u8
            } else {
                code
            };
            (report, final_code)
        }
        Trust::Trusted => {
            let report = if request.reference_statement.is_some() {
                check_candidate_with_reference(request, source, attempt, runner)
            } else {
                check_candidate(
                    request,
                    CandidateInput {
                        source: source.to_string(),
                        name: format!("model-attempt-{attempt}"),
                        attempt,
                    },
                    runner,
                )
            };
            let report = apply_human_approval(request, report);
            let code = report.status.exit_code() as u8;
            (report, code)
        }
    }
}

/// Evaluate one candidate attempt (convenience wrapper returning only the
/// `Report`).
pub fn evaluate_attempt(
    request: &Request,
    source: &str,
    attempt: u32,
    runner: &dyn Runner,
) -> Report {
    evaluate_attempt_with_code(request, source, attempt, runner).0
}

/// Validate that every requested criterion ID is mapped in `criteria_map` to
/// a theorem/lemma actually declared in `source`.
fn validate_criteria_coverage(
    request: &Request,
    envelope: &CandidateEnvelope,
) -> Result<(), String> {
    if request.criteria.is_empty() {
        return Ok(());
    }
    let declared = extract_declaration_names(&envelope.source);
    for criterion in &request.criteria {
        let Some(mapping) = envelope
            .criteria_map
            .iter()
            .find(|m| m.criterion_id == criterion.id)
        else {
            return Err(format!(
                "criterion '{}' is not mapped in criteria_map; map every criterion_id to a declared theorem/lemma",
                criterion.id
            ));
        };
        let decl = mapping
            .declaration
            .strip_prefix(&format!("{CANDIDATE_NAMESPACE}."))
            .unwrap_or(&mapping.declaration);
        if decl.trim().is_empty() || !declared.iter().any(|d| d == decl) {
            return Err(format!(
                "criterion '{}' maps to '{}', which is not a declared theorem or lemma in the candidate",
                criterion.id, mapping.declaration
            ));
        }
    }
    Ok(())
}

/// Build the `ProposalInfo` provenance block attached to the report from the
/// winning (or final) candidate envelope and observed axiom audit.
fn build_proposal_info(
    model_name: &str,
    request: &Request,
    envelope: &CandidateEnvelope,
    report: &Report,
) -> ProposalInfo {
    let formal_passed = matches!(report.status, Status::Verified | Status::FormallyVerified);
    let observed = report
        .checks
        .as_ref()
        .and_then(|c| c.axiom_audit.as_ref())
        .map(|a| a.observed.as_slice())
        .unwrap_or(&[]);

    let criteria_coverage = request
        .criteria
        .iter()
        .map(|criterion| {
            let mapping = envelope
                .criteria_map
                .iter()
                .find(|m| m.criterion_id == criterion.id);
            let declaration = mapping.map(|m| m.declaration.clone()).unwrap_or_default();
            let short = declaration
                .strip_prefix(&format!("{CANDIDATE_NAMESPACE}."))
                .unwrap_or(&declaration);
            let qualified = format!("{CANDIDATE_NAMESPACE}.{short}");
            let axioms = observed
                .iter()
                .find(|o| o.theorem == qualified || o.theorem == short)
                .map(|o| o.axioms.clone())
                .unwrap_or_default();
            CriterionCoverage {
                criterion_id: criterion.id.clone(),
                criterion_text: criterion.text.clone(),
                declaration,
                verified_by_lean: formal_passed && mapping.is_some(),
                axioms,
                notes: mapping.map(|m| m.notes.clone()).unwrap_or_default(),
            }
        })
        .collect();

    ProposalInfo {
        model: Some(model_name.to_string()),
        formal_statement: envelope.formal_statement.clone(),
        assumptions: envelope.assumptions.clone(),
        criteria_coverage,
    }
}

/// Run the bounded formalization and repair loop, returning both the report
/// and the exact process exit code (preserving exit 5 for missing sandbox).
pub fn formalize_and_check_with_code(
    request: &Request,
    model: &mut dyn ModelAdapter,
    runner: &dyn Runner,
) -> (Report, u8) {
    let max_attempts = request.limits.max_attempts.max(1);
    let mut attempts: Vec<AttemptRecord> = Vec::new();
    let mut feedback: Vec<String> = Vec::new();
    let mut previous_source: Option<String> = None;
    let mut last_report: Option<Report> = None;
    let mut last_code: Option<u8> = None;
    let mut saw_failed = false;
    let mut saw_unverified = false;
    // A prerequisite or infrastructure verdict stops the loop immediately.
    let mut terminal: Option<(Status, u8)> = None;

    // Read workspace metadata & bounded module snippets as DATA only so the
    // model knows the project's types and imports without executing anything.
    let (project_toolchain, project_modules) = match workspace::discover(&request.project) {
        Ok(ws) => {
            let snippets = workspace::collect_context_snippets(&ws, MAX_PROJECT_CONTEXT_BYTES);
            (ws.toolchain, snippets)
        }
        Err(_) => ("unknown".to_string(), Vec::new()),
    };

    // Derive required declarations from request + reference statement so the
    // model knows the exact theorem names the comparator expects.
    let mut required_decls = request.required_declarations.clone();
    if let Some(ref_src) = &request.reference_statement {
        for name in extract_declaration_names(ref_src) {
            if !required_decls.iter().any(|d| d == &name) {
                required_decls.push(name);
            }
        }
    }

    let model_name = model.model_name().to_string();

    for attempt in 1..=max_attempts {
        let context = ModelContext {
            specification: request.specification.as_deref().unwrap_or(""),
            criteria: &request.criteria,
            allowed_imports: &request.allowed_imports,
            forbidden_constructs: &request.forbidden_constructs,
            required_declarations: &required_decls,
            project_toolchain: &project_toolchain,
            project_modules: &project_modules,
            previous_source: previous_source.as_deref(),
            previous_diagnostics: &feedback,
            attempt,
        };

        let raw = match model.propose(&context) {
            Ok(raw) => raw,
            Err(e) => {
                // A failed model call is not a failed proof.
                attempts.push(AttemptRecord {
                    attempt,
                    result: "model_error".to_string(),
                    reason: e.to_string(),
                    diagnostic_count: 0,
                });
                feedback.push(format!("attempt {attempt}: model error: {e}"));
                continue;
            }
        };

        let envelope = match serde_json::from_str::<CandidateEnvelope>(&raw) {
            Ok(e) if !e.source.trim().is_empty() => e,
            Ok(_) => {
                attempts.push(AttemptRecord {
                    attempt,
                    result: "malformed_response".to_string(),
                    reason: "candidate envelope has an empty source field".to_string(),
                    diagnostic_count: 0,
                });
                feedback.push(format!(
                    "attempt {attempt}: empty source; return JSON with a non-empty 'source' field"
                ));
                continue;
            }
            Err(e) => {
                attempts.push(AttemptRecord {
                    attempt,
                    result: "malformed_response".to_string(),
                    reason: format!("cannot parse candidate envelope: {e}"),
                    diagnostic_count: 0,
                });
                feedback.push(format!(
                    "attempt {attempt}: malformed response; return JSON with a 'source' field"
                ));
                continue;
            }
        };

        previous_source = Some(envelope.source.clone());

        // Enforce per-criterion coverage before running Lean so unmapped
        // criteria are caught immediately and fed back for repair.
        if let Err(reason) = validate_criteria_coverage(request, &envelope) {
            saw_failed = true;
            attempts.push(AttemptRecord {
                attempt,
                result: "failed".to_string(),
                reason: reason.clone(),
                diagnostic_count: 0,
            });
            feedback.push(format!("attempt {attempt} rejected: {reason}"));
            let mut r = Report::new(Status::Failed).with_reason(reason);
            r.semantic_alignment = Some("not_checked".to_string());
            r.proposal = Some(build_proposal_info(&model_name, request, &envelope, &r));
            last_report = Some(r);
            last_code = Some(1);
            continue;
        }

        let (mut report, code) =
            evaluate_attempt_with_code(request, &envelope.source, attempt, runner);
        report.proposal = Some(build_proposal_info(
            &model_name,
            request,
            &envelope,
            &report,
        ));

        let diagnostic_count = report.diagnostics.len();
        let reason = report.reason.clone().unwrap_or_default();
        let result = match report.status {
            Status::Verified => "verified",
            Status::FormallyVerified => "formally_verified",
            Status::Failed => {
                saw_failed = true;
                "failed"
            }
            Status::Unverified => {
                saw_unverified = true;
                "unverified"
            }
            other => {
                terminal = Some((other, code));
                "error"
            }
        };
        attempts.push(AttemptRecord {
            attempt,
            result: result.to_string(),
            reason: reason.clone(),
            diagnostic_count,
        });

        let succeeded = matches!(report.status, Status::Verified | Status::FormallyVerified);
        let is_terminal = terminal.is_some();
        last_report = Some(report);
        last_code = Some(code);

        // Feed the rejection back so the next attempt can repair it.
        feedback.push(format!("attempt {attempt} rejected: {reason}"));
        if let Some(report) = &last_report {
            for diagnostic in report.diagnostics.iter().take(MAX_FEEDBACK_DIAGNOSTICS) {
                let loc = match (diagnostic.line, diagnostic.column) {
                    (Some(l), Some(c)) => format!(" (line {l}, col {c})"),
                    _ => String::new(),
                };
                feedback.push(format!(
                    "{:?}{}: {}",
                    diagnostic.severity, loc, diagnostic.message
                ));
            }
        }

        if succeeded || is_terminal {
            break;
        }
    }

    // Aggregate the attempt outcomes into the final verdict.
    let mut report = last_report.unwrap_or_else(|| {
        Report::new(Status::Error)
            .with_reason("the model never produced a checkable candidate within the retry budget")
    });
    report.attempts = attempts;

    let final_code = if let Some((status, code)) = terminal {
        report.status = status;
        code
    } else if report.status != Status::Verified && report.status != Status::FormallyVerified {
        report.status = if saw_failed {
            Status::Failed
        } else if saw_unverified {
            Status::Unverified
        } else {
            // Every attempt failed on the model side; that is an
            // infrastructure failure, not a failed proof.
            Status::Error
        };
        if report.reason.is_none() {
            report.reason = Some(format!(
                "no candidate passed within {} attempt(s)",
                max_attempts
            ));
        }
        report.status.exit_code() as u8
    } else {
        last_code.unwrap_or_else(|| report.status.exit_code() as u8)
    };

    report.stamp_request_context(request);
    report.limitations.push(
        "semantic alignment with the natural-language specification was not checked unless a reference check or human approval record says otherwise; a formal verdict covers only the statement Lean actually checked".to_string(),
    );
    (report, final_code)
}

pub fn formalize_and_check(
    request: &Request,
    model: &mut dyn ModelAdapter,
    runner: &dyn Runner,
) -> Report {
    formalize_and_check_with_code(request, model, runner).0
}
