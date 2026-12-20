//! The bounded formalization and repair loop (brief section 5).
//!
//! Explicit state machine, no hidden retries: each attempt asks the model
//! for a candidate, validates the response envelope as data, runs the
//! deterministic checks, and feeds diagnostics back for a bounded repair.
//! Only Lean acceptance plus a passing axiom audit yields a formal success;
//! a failed model call is never recorded as a failed proof.

use serde::Deserialize;

use crate::candidate::{check_candidate, CandidateInput};
use crate::model::{ModelAdapter, ModelContext};
use crate::report::{AttemptRecord, Report, Status};
use crate::request::Request;
use crate::runner::Runner;

/// The response envelope the loop requires. `source` is mandatory; the
/// formal statement is kept separate from the proof body so a reviewer can
/// inspect the meaning without parsing tactics.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateEnvelope {
    source: String,
    #[serde(default)]
    #[allow(dead_code)]
    formal_statement: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    assumptions: Vec<String>,
}

/// Cap on diagnostic lines fed back to the model per attempt.
const MAX_FEEDBACK_DIAGNOSTICS: usize = 20;

pub fn formalize_and_check(
    request: &Request,
    model: &mut dyn ModelAdapter,
    runner: &dyn Runner,
) -> Report {
    let max_attempts = request.limits.max_attempts.max(1);
    let mut attempts: Vec<AttemptRecord> = Vec::new();
    let mut feedback: Vec<String> = Vec::new();
    let mut last_report: Option<Report> = None;
    let mut saw_failed = false;
    let mut saw_unverified = false;

    for attempt in 1..=max_attempts {
        let context = ModelContext {
            specification: request.specification.as_deref().unwrap_or(""),
            criteria: &request.criteria,
            allowed_imports: &request.allowed_imports,
            forbidden_constructs: &request.forbidden_constructs,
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

        let report = check_candidate(
            request,
            CandidateInput {
                source: envelope.source,
                name: format!("model-attempt-{attempt}"),
                attempt,
            },
            runner,
        );

        let diagnostic_count = report.diagnostics.len();
        let reason = report.reason.clone().unwrap_or_default();
        let result = match report.status {
            Status::FormallyVerified => "formally_verified",
            Status::Failed => {
                saw_failed = true;
                "failed"
            }
            Status::Unverified => {
                saw_unverified = true;
                "unverified"
            }
            _ => "error",
        };
        attempts.push(AttemptRecord {
            attempt,
            result: result.to_string(),
            reason: reason.clone(),
            diagnostic_count,
        });

        let succeeded = report.status == Status::FormallyVerified;
        last_report = Some(report);

        // Feed the rejection back so the next attempt can repair it.
        feedback.push(format!("attempt {attempt} rejected: {reason}"));
        if let Some(report) = &last_report {
            for diagnostic in report.diagnostics.iter().take(MAX_FEEDBACK_DIAGNOSTICS) {
                feedback.push(format!("{:?}: {}", diagnostic.severity, diagnostic.message));
            }
        }

        if succeeded {
            break;
        }
    }

    // Aggregate the attempt outcomes into the final verdict.
    let mut report = last_report.unwrap_or_else(|| {
        Report::new(Status::Error)
            .with_reason("the model never produced a checkable candidate within the retry budget")
    });
    report.attempts = attempts;

    if report.status != Status::FormallyVerified {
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
    }

    report.limitations.push(
        "semantic alignment with the natural-language specification was not checked; a formal verdict covers only the statement Lean actually checked".to_string(),
    );
    report
}
