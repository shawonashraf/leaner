//! Orchestration for `check-project` in trusted mode: discover the workspace
//! as data, build with Lake, elaborate each module with JSON diagnostics,
//! and emit a report whose scope is explicitly build-only.
//!
//! Trust boundary: this module runs project code on the host and must only
//! be called when the caller explicitly selected trusted mode.

use crate::diagnostics::{parse_json_diagnostics, Severity};
use crate::report::{Checks, ProjectInfo, Report, Status, SubprocessRecord};
use crate::request::{Limits, Request};
use crate::runner::{CommandOutput, CommandSpec, Runner};
use crate::workspace::{self, Workspace};

/// Suggested initial project-build budget from the brief (600 s). Candidate
/// invocations use the request's own timeout instead.
pub const DEFAULT_BUILD_TIMEOUT_SECONDS: u64 = 600;

pub fn record(spec: &CommandSpec, out: &CommandOutput) -> SubprocessRecord {
    SubprocessRecord {
        program: spec.program.clone(),
        args: spec.args.clone(),
        cwd: spec.cwd.to_string_lossy().into_owned(),
        exit_code: out.exit_code,
        duration_ms: out.duration.as_millis(),
        stdout_bytes: out.stdout_bytes,
        stderr_bytes: out.stderr_bytes,
        timed_out: out.timed_out,
        output_truncated: out.output_truncated,
        raw_stdout: None,
        raw_stderr: None,
    }
}

/// Record a subprocess together with its raw output, for runs whose text
/// output is itself the evidence (e.g. the sandboxed `lake check`).
pub fn record_with_raw(spec: &CommandSpec, out: &CommandOutput) -> SubprocessRecord {
    let mut record = record(spec, out);
    record.raw_stdout = Some(out.stdout.clone());
    record.raw_stderr = Some(out.stderr.clone());
    record
}

pub fn infra_error(reason: impl Into<String>) -> Report {
    Report::new(Status::Error).with_reason(reason)
}

/// Shared first step for trusted-mode flows: discover the workspace as data
/// and build it with its own Lake environment. Infrastructure failures are
/// returned as an `Err` report; a failed build is a verdict, returned in the
/// `CommandOutput` for the caller to interpret.
pub fn build_project(
    request: &Request,
    runner: &dyn Runner,
) -> Result<(Workspace, String, CommandSpec, CommandOutput), Box<Report>> {
    let workspace = workspace::discover(&request.project)
        .map_err(|e| Box::new(infra_error(format!("workspace discovery failed: {e}"))))?;
    let hash = workspace::source_hash(&workspace)
        .map_err(|e| Box::new(infra_error(format!("source hashing failed: {e}"))))?;

    let build_limits = Limits {
        timeout_seconds: DEFAULT_BUILD_TIMEOUT_SECONDS,
        ..request.limits.clone()
    };
    let build_spec = CommandSpec::new("lake", &["build"], &workspace.root);
    let build_out = runner
        .run(&build_spec, &build_limits)
        .map_err(|e| Box::new(infra_error(format!("lake build could not run: {e}"))))?;
    Ok((workspace, hash, build_spec, build_out))
}

pub fn check_project(request: &Request, runner: &dyn Runner) -> Report {
    let (workspace, hash, build_spec, build_out) = match build_project(request, runner) {
        Ok(v) => v,
        Err(report) => return *report,
    };

    let mut report = Report::new(Status::Unverified);
    report.stamp_request_context(request);
    report.project = Some(ProjectInfo::from((&workspace, hash)));
    report.semantic_alignment = Some("not_checked".to_string());
    report.subprocesses.push(record(&build_spec, &build_out));
    let build_ok = !build_out.timed_out && build_out.exit_code == Some(0);

    // Elaborate every module with JSON diagnostics so warnings and errors
    // are structured evidence, not just an exit code. Modules whose imports
    // failed to build will report import errors; that is honest consecutive
    // evidence, and the raw output is preserved either way.
    let mut diagnostics = Vec::new();
    let mut any_timeout = build_out.timed_out;
    let mut any_elab_nonzero = false;
    for module in &workspace.modules {
        let abs = workspace.root.join(&module.rel_path);
        let spec = CommandSpec::new(
            "lake",
            &["env", "lean", "--json", &abs.to_string_lossy()],
            &workspace.root,
        );
        match runner.run(&spec, &request.limits) {
            Ok(out) => {
                any_timeout |= out.timed_out;
                if !out.timed_out && out.exit_code != Some(0) {
                    any_elab_nonzero = true;
                }
                diagnostics.extend(parse_json_diagnostics(&out.stdout));
                diagnostics.extend(parse_json_diagnostics(&out.stderr));
                report.subprocesses.push(record(&spec, &out));
            }
            Err(e) => return infra_error(format!("lean could not run on {}: {e}", module.name)),
        }
    }

    let error_count = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warning_count = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();

    report.checks = Some(Checks {
        project_build: if build_ok { "passed" } else { "failed" }.to_string(),
        lean_acceptance: Some(
            if error_count == 0 && !any_elab_nonzero && !any_timeout {
                "passed"
            } else {
                "failed"
            }
            .to_string(),
        ),
        axiom_audit: None,
        error_count,
        warning_count,
    });
    report.diagnostics = diagnostics;

    // Verdict. Positive evidence of failure wins; a timeout means the
    // verdict is unknown, which is not a failure and not a success.
    if !build_ok || error_count > 0 || any_elab_nonzero {
        report.status = Status::Failed;
        report.reason = Some(if !build_ok {
            "lake build failed".to_string()
        } else if error_count > 0 {
            "module elaboration reported errors".to_string()
        } else {
            "module elaboration exited non-zero without JSON error diagnostics".to_string()
        });
    } else if any_timeout {
        report.status = Status::Unverified;
        report.reason = Some("a subprocess timed out; the verdict is unknown".to_string());
    } else {
        report.status = Status::Verified;
        report.verification_level = Some("elaborated".to_string());
        report.verified_scope = Some("build_only".to_string());
    }

    // Scope honesty: a build-only result must never read as theorem-level
    // or semantic verification.
    report.limitations.push(
        "build-only scope: the project compiled, but no axiom audit and no theorem-level audit was performed".to_string(),
    );
    report.limitations.push(
        "semantic alignment with any natural-language specification was not checked".to_string(),
    );
    if warning_count > 0 {
        report.limitations.push(format!(
            "the project has {warning_count} pre-existing warning(s); a build-only pass does not certify warning-free code"
        ));
    }
    report
}
