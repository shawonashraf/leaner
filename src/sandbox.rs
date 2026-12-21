//! Untrusted-project support via Lake's own bwrap sandbox (`lake check`).
//!
//! Trust boundary: untrusted input is NEVER built or elaborated on the
//! host. `lake check` (Lean v4.37.1) builds the project inside a bubblewrap
//! sandbox — root read-only, home directories covered by tmpfs, environment
//! cleared, network unshared (`--unshare-all`), process group tied to the
//! parent — then replays the export through the Lean kernel outside the
//! sandbox and errors on non-standard axioms. The no-sandbox fallback flag
//! is never passed.
//!
//! Verified during probing (docs/phase0-probes.md): a malicious
//! `initialize` block that wrote a host marker under plain `lake build`
//! wrote nothing under `lake check`, and a malicious `lakefile.lean` was
//! never evaluated on the host.

use std::path::Path;

use crate::check::{infra_error, record_with_raw, DEFAULT_BUILD_TIMEOUT_SECONDS};
use crate::report::{ProjectInfo, Report, Status};
use crate::request::{Limits, Request};
use crate::runner::{CommandSpec, Runner};
use crate::workspace;

/// Capabilities required for untrusted mode.
pub struct Capabilities {
    pub bwrap: bool,
    pub lake_check: bool,
}

fn find_in_path(program: &str) -> bool {
    std::env::var("PATH")
        .map(|path| {
            path.split(':')
                .any(|dir| Path::new(dir).join(program).is_file())
        })
        .unwrap_or(false)
}

/// Probe that bwrap actually works (unprivileged user namespaces may be
/// disabled even when the binary exists). Runs a trivial sandboxed command.
fn bwrap_works(runner: &dyn Runner) -> bool {
    let spec = CommandSpec::new(
        "bwrap",
        &["--unshare-all", "--ro-bind", "/", "/", "/bin/true"],
        &std::env::temp_dir(),
    );
    let limits = Limits {
        timeout_seconds: 15,
        max_attempts: 1,
        max_output_bytes: 64 * 1024,
    };
    match runner.run(&spec, &limits) {
        Ok(out) => out.exit_code == Some(0),
        Err(_) => false,
    }
}

/// Detect sandbox capabilities. `lake help check` runs in a neutral
/// temporary directory and only prints help text; no project configuration
/// is evaluated.
pub fn detect_capabilities(runner: &dyn Runner) -> Capabilities {
    let bwrap = find_in_path("bwrap") && bwrap_works(runner);
    let lake_check = if find_in_path("lake") {
        let probe_dir = std::env::temp_dir();
        let spec = CommandSpec::new("lake", &["help", "check"], &probe_dir);
        let limits = Limits {
            timeout_seconds: 30,
            max_attempts: 1,
            max_output_bytes: 1024 * 1024,
        };
        match runner.run(&spec, &limits) {
            Ok(out) => {
                out.exit_code == Some(0)
                    && (out.stdout.contains("USAGE") || out.stderr.contains("USAGE"))
            }
            Err(_) => false,
        }
    } else {
        false
    };
    Capabilities { bwrap, lake_check }
}

/// Check an untrusted project inside Lake's bwrap sandbox. Returns the
/// report and the process exit code (5 when a required isolation capability
/// is missing, which is not expressible through the status alone).
pub fn check_project_untrusted(request: &Request, runner: &dyn Runner) -> (Report, u8) {
    // Prerequisite: dependency resolution must have happened in a separate
    // controlled setup step. Without a manifest, `lake check` would have to
    // resolve dependencies, which means evaluating project configuration.
    if !request.project.join("lake-manifest.json").is_file() {
        return (
            Report::new(Status::Unsupported).with_reason(
                "lake-manifest.json is required for sandboxed checking; dependency resolution must happen in a separate controlled setup step, not on the host",
            ),
            3,
        );
    }

    let capabilities = detect_capabilities(runner);
    if !capabilities.bwrap || !capabilities.lake_check {
        let missing = match (capabilities.bwrap, capabilities.lake_check) {
            (false, false) => "bwrap and the lake check command",
            (false, true) => "bwrap (bubblewrap)",
            (true, false) => "the lake check command on the pinned toolchain",
            (true, true) => unreachable!(),
        };
        return (
            Report::new(Status::Unsupported).with_reason(format!(
                "required isolation is unavailable: {missing} missing; refusing to run untrusted code on the host"
            )),
            5,
        );
    }

    let workspace = match workspace::discover(&request.project) {
        Ok(ws) => ws,
        Err(e) => return (infra_error(format!("workspace discovery failed: {e}")), 4),
    };
    let hash = match workspace::source_hash(&workspace) {
        Ok(h) => h,
        Err(e) => return (infra_error(format!("source hashing failed: {e}")), 4),
    };

    // The only untrusted execution path. Argument vector; the
    // --inadvisably-no-sandbox fallback is never passed.
    let spec = CommandSpec::new("lake", &["check"], &workspace.root);
    let limits = Limits {
        timeout_seconds: DEFAULT_BUILD_TIMEOUT_SECONDS,
        ..request.limits.clone()
    };
    let out = match runner.run(&spec, &limits) {
        Ok(o) => o,
        Err(e) => return (infra_error(format!("lake check could not run: {e}")), 4),
    };

    let mut report = Report::new(Status::Unverified);
    report.stamp_request_context(request);
    report.project = Some(ProjectInfo::from((&workspace, hash)));
    report.semantic_alignment = Some("not_checked".to_string());
    report.subprocesses.push(record_with_raw(&spec, &out));

    let combined = format!("{}\n{}", out.stdout, out.stderr);
    let sandbox_failed = combined.contains("bwrap") || combined.contains("sandbox");

    if out.timed_out {
        report.status = Status::Unverified;
        report.reason = Some("the sandboxed check timed out; the verdict is unknown".to_string());
    } else if out.exit_code == Some(0) {
        report.status = Status::Verified;
        report.verification_level = Some("formally_verified".to_string());
        report.verified_scope = Some("sandboxed_project_check".to_string());
    } else if sandbox_failed && !combined.contains("error: build failed") {
        // The sandbox itself could not be established; that is an
        // isolation failure, not a proof failure.
        report.status = Status::Unsupported;
        report.reason = Some(
            "the bwrap sandbox could not be established; refusing to fall back to host execution"
                .to_string(),
        );
        return (report, 5);
    } else {
        report.status = Status::Failed;
        report.reason = Some(
            "the sandboxed build or kernel replay failed; see raw subprocess output".to_string(),
        );
    }

    report.limitations.push(
        "sandboxed scope: the project was built inside Lake's bwrap sandbox and replayed through the Lean kernel with a standard-axiom check; no generated candidates were checked".to_string(),
    );
    report.limitations.push(
        "semantic alignment with any natural-language specification was not checked".to_string(),
    );
    report.limitations.push(
        "containment relies on the pinned toolchain's lake check sandbox (bwrap --unshare-all, cleared environment, read-only root); it was validated against marker-write fixtures on this machine".to_string(),
    );
    let code = report.status.exit_code() as u8;
    (report, code)
}
