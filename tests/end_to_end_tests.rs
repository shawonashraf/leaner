//! Phase 2 end-to-end tests: run the actual CLI against Lake fixtures and
//! inspect the JSON report, exit codes, and subprocess evidence.
//! Written before the implementation (strict TDD).
//!
//! Fixtures are copied to a temporary directory before each run so the
//! repository never accumulates `.lake` build outputs.

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_leaner"))
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// Lake must be reachable for these integration tests. They are skipped with
/// a clear message when the toolchain is unavailable, and never silently
/// treated as passed.
fn lake_available() -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    [path.as_str(), &format!("{home}/.elan/bin")]
        .iter()
        .any(|p| {
            p.split(':')
                .any(|dir| Path::new(dir).join("lake").is_file())
        })
}

macro_rules! require_lake {
    () => {
        if !lake_available() {
            eprintln!("SKIP: lake toolchain not available on this machine");
            return;
        }
    };
}

/// Copy a fixture into a fresh temp dir (excluding any `.lake` outputs) and
/// return the temp dir guard together with the staged project path.
fn stage(fixture: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let dst = tmp.path().join("proj");
    copy_dir(&fixtures_dir().join(fixture), &dst);
    (tmp, dst)
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == ".lake" {
            continue;
        }
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn run_check_project(project: &Path, extra_args: &[&str]) -> (i32, serde_json::Value) {
    let output = bin()
        .arg("check-project")
        .arg("--project")
        .arg(project)
        .args(extra_args)
        .arg("--json")
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be one JSON report");
    (code, report)
}

#[test]
fn trusted_valid_project_builds_and_reports_verified_build_only_scope() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let (code, report) = run_check_project(&project, &["--trust", "trusted"]);
    assert_eq!(code, 0, "expected exit 0, report: {report}");
    assert_eq!(report["status"], "verified");
    assert_eq!(
        report["verified_scope"], "build_only",
        "a build-only request must not claim theorem-level verification"
    );
    assert_eq!(report["checks"]["project_build"], "passed");
    assert_eq!(
        report["semantic_alignment"], "not_checked",
        "semantic alignment must be reported as not checked"
    );
}

#[test]
fn trusted_failing_project_reports_failed_with_diagnostics() {
    require_lake!();
    let (_tmp, project) = stage("failing_project");
    let (code, report) = run_check_project(&project, &["--trust", "trusted"]);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
    assert_eq!(report["checks"]["project_build"], "failed");
    let diags = report["diagnostics"].as_array().expect("diagnostics array");
    assert!(
        diags.iter().any(|d| d["severity"] == "error"),
        "the Lean error must appear in diagnostics: {diags:?}"
    );
}

#[test]
fn report_contains_subprocess_evidence() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let (_, report) = run_check_project(&project, &["--trust", "trusted"]);
    let subs = report["subprocesses"]
        .as_array()
        .expect("subprocesses array");
    assert!(!subs.is_empty(), "report must record each subprocess");
    let build = subs
        .iter()
        .find(|s| {
            s["args"]
                .as_array()
                .map(|a| a.iter().any(|x| x == "build"))
                .unwrap_or(false)
        })
        .expect("a lake build subprocess must be recorded");
    assert_eq!(build["program"], "lake");
    assert!(build["exit_code"].is_number(), "exit code must be recorded");
    assert!(
        build["duration_ms"].is_number(),
        "duration must be recorded"
    );
    // Argument vector, not a shell string.
    assert!(build["args"].is_array(), "args must be an array");
}

#[test]
fn report_contains_project_provenance() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let (_, report) = run_check_project(&project, &["--trust", "trusted"]);
    assert_eq!(report["project"]["toolchain"], "leanprover/lean4:v4.37.1");
    let hash = report["project"]["source_hash"]
        .as_str()
        .expect("source hash");
    assert!(
        hash.starts_with("sha256:"),
        "hash must be sha256-prefixed: {hash}"
    );
}

#[test]
fn untrusted_default_never_runs_a_host_build() {
    require_lake!();
    // With a manifest and a validated bwrap sandbox, the untrusted default
    // produces a *sandboxed* verdict — the scope field must prove the
    // sandboxed path was taken, not a host build.
    let (_tmp, project) = stage("trusted_project");
    let (code, report) = run_check_project(&project, &[]);
    if code == 0 {
        let scope = report["verified_scope"].as_str().unwrap_or("");
        assert!(
            scope.contains("sandbox"),
            "an untrusted pass must come from the sandboxed path, got scope: {scope}"
        );
    } else {
        assert!(
            code == 1 || code == 3 || code == 5,
            "unexpected exit {code}: {report}"
        );
    }

    // Without the manifest prerequisite, the request is refused outright
    // rather than resolving dependencies on the host.
    let (tmp2, project2) = stage("trusted_project");
    std::fs::remove_file(project2.join("lake-manifest.json")).unwrap();
    let (code2, report2) = run_check_project(&project2, &[]);
    let _ = tmp2;
    assert_eq!(
        code2, 3,
        "manifest-less untrusted project must be refused: {report2}"
    );
    assert_eq!(report2["status"], "unsupported");
    assert!(
        !project2.join(".lake").exists(),
        "no build may happen for a refused untrusted request"
    );
}

#[test]
fn check_project_fails_closed_when_module_elaboration_exits_nonzero_without_json() {
    use leaner::check::check_project;
    use leaner::report::Status;
    use leaner::request::{Limits, Mode, Request, Trust};
    use leaner::runner::{CommandOutput, CommandSpec, Runner, RunnerError};
    use std::time::Duration;

    struct SilentFailureRunner;
    impl Runner for SilentFailureRunner {
        fn run(&self, spec: &CommandSpec, _limits: &Limits) -> Result<CommandOutput, RunnerError> {
            let is_build = spec.args.first().map(|s| s.as_str()) == Some("build");
            Ok(CommandOutput {
                exit_code: Some(if is_build { 0 } else { 1 }),
                stdout: String::new(),
                stderr: if is_build {
                    String::new()
                } else {
                    "fatal: lean exited without JSON diagnostics".to_string()
                },
                stdout_bytes: 0,
                stderr_bytes: 0,
                duration: Duration::from_millis(1),
                timed_out: false,
                output_truncated: false,
            })
        }
    }

    let (_tmp, project) = stage("trusted_project");
    let request = Request {
        schema_version: 1,
        project,
        specification: None,
        criteria: Vec::new(),
        mode: Mode::CheckProject,
        trust: Trust::Trusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: Limits::default(),
        output_dir: None,
        reference_statement: None,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    };
    let report = check_project(&request, &SilentFailureRunner);
    assert_eq!(
        report.status,
        Status::Failed,
        "non-zero lean elaboration exit without JSON must fail closed: {report:?}"
    );
    assert_eq!(
        report
            .checks
            .as_ref()
            .and_then(|c| c.lean_acceptance.as_deref()),
        Some("failed")
    );
}
