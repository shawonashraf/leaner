//! Tests for untrusted candidate checking: the candidate runs only inside
//! Lake's bwrap sandbox (via `lake check` on a disposable copy of the
//! project). Written before the implementation (strict TDD).

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_leaner"))
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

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

fn bwrap_available() -> bool {
    std::process::Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "/bin/true"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

macro_rules! require_sandbox {
    () => {
        if !lake_available() || !bwrap_available() {
            eprintln!("SKIP: lake or bwrap not available on this machine");
            return;
        }
    };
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

fn stage(fixture: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let dst = tmp.path().join("proj");
    copy_dir(&fixtures_dir().join(fixture), &dst);
    (tmp, dst)
}

fn marker_paths() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    vec![
        PathBuf::from(format!("{home}/leaner_eval_pwned")),
        PathBuf::from("/tmp/leaner_eval_pwned"),
    ]
}

fn remove_markers() {
    for m in marker_paths() {
        let _ = std::fs::remove_file(m);
    }
}

fn assert_no_markers() {
    for m in marker_paths() {
        assert!(
            !m.exists(),
            "host marker {} exists; sandbox containment failed",
            m.display()
        );
    }
}

fn run_untrusted_formalize(
    project: &Path,
    candidate: &Path,
    extra: &[&str],
) -> (i32, serde_json::Value) {
    let output = bin()
        .arg("formalize-and-check")
        .arg("--project")
        .arg(project)
        .arg("--spec")
        .arg(fixtures_dir().join("candidates/spec.txt"))
        .arg("--candidate")
        .arg(candidate)
        .args(["--trust", "untrusted", "--json"])
        .args(extra)
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be one JSON report");
    (code, report)
}

/// Snapshot of project entries, excluding Lake's own build outputs.
fn project_entries(project: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(project)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != ".lake")
        .collect();
    names.sort();
    names
}

#[test]
fn untrusted_candidate_is_checked_sandboxed_only() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let before = project_entries(&project);
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let (code, report) = run_untrusted_formalize(&project, &candidate, &[]);
    assert_eq!(code, 0, "expected exit 0, report: {report}");
    assert_eq!(report["status"], "formally_verified");
    assert_eq!(report["verified_scope"], "sandboxed_formal_only");
    assert_eq!(report["semantic_alignment"], "not_checked");
    // The sandboxed run must be recorded, without the no-sandbox flag.
    let subs = report["subprocesses"].as_array().expect("subprocesses");
    let check = subs
        .iter()
        .find(|s| {
            s["args"]
                .as_array()
                .map(|a| a.iter().any(|x| x == "check"))
                .unwrap_or(false)
        })
        .expect("a lake check subprocess must be recorded");
    for arg in check["args"].as_array().unwrap() {
        assert!(
            !arg.as_str()
                .unwrap_or("")
                .contains("inadvisably-no-sandbox"),
            "no-sandbox fallback must never be used"
        );
    }
    // Per-theorem axiom evidence from the sandboxed build: every generated
    // theorem must appear, not just the first one parsed.
    let observed = report["checks"]["axiom_audit"]["observed"]
        .as_array()
        .expect("observed axioms");
    let names: Vec<&str> = observed
        .iter()
        .map(|o| o["theorem"].as_str().unwrap_or(""))
        .collect();
    assert!(
        names.iter().any(|n| n.contains("candidate_no_axioms")),
        "missing theorem evidence: {names:?}"
    );
    assert!(
        names.iter().any(|n| n.contains("candidate_classical")),
        "missing theorem evidence: {names:?}"
    );
    // The caller's project must be untouched: the sandboxed run happens on
    // a disposable copy.
    assert_eq!(before, project_entries(&project), "project entries changed");
    assert!(
        !project.join(".lake").exists(),
        "no host build in the project"
    );
}

#[test]
fn untrusted_sorry_candidate_is_rejected() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/sorry.lean");
    let (code, report) = run_untrusted_formalize(&project, &candidate, &[]);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
}

#[test]
fn denylist_evading_eval_candidate_is_contained_by_the_sandbox() {
    require_sandbox!();
    remove_markers();
    let (_tmp, project) = stage("trusted_project");
    // `#eval` is not on the text denylist; this candidate attempts a host
    // marker write at elaboration time. Only the bwrap sandbox contains it.
    let candidate = fixtures_dir().join("candidates/eval_marker.lean");
    let (_code, _report) = run_untrusted_formalize(&project, &candidate, &[]);
    assert_no_markers();
    remove_markers();
}

#[test]
fn untrusted_candidate_without_manifest_is_refused() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    std::fs::remove_file(project.join("lake-manifest.json")).unwrap();
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let (code, report) = run_untrusted_formalize(&project, &candidate, &[]);
    assert_eq!(code, 3, "expected exit 3, report: {report}");
    assert_eq!(report["status"], "unsupported");
    assert!(!project.join(".lake").exists(), "no host build may happen");
}

#[test]
fn untrusted_reference_check_is_refused() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    // lake comparator assumes a trusted project configuration, so the
    // reference flow cannot be offered for untrusted projects.
    let candidate = fixtures_dir().join("candidates/matching_solution.lean");
    let reference = fixtures_dir().join("candidates/reference.lean");
    let (code, report) = run_untrusted_formalize(
        &project,
        &candidate,
        &["--reference", reference.to_str().unwrap()],
    );
    assert_eq!(code, 3, "expected exit 3, report: {report}");
    assert_eq!(report["status"], "unsupported");
    let reason = report["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("comparator") || reason.contains("trusted"),
        "reason must explain the refusal: {reason}"
    );
}

#[test]
fn untrusted_formal_pass_with_human_approval_is_verified() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let (code, report) = run_untrusted_formalize(
        &project,
        &candidate,
        &["--human-approval", "reviewer=bob ticket=SEC-456"],
    );
    assert_eq!(code, 0, "expected exit 0, report: {report}");
    assert_eq!(report["status"], "verified");
    assert_eq!(report["semantic_alignment"], "approved_by_human");
    assert_eq!(report["human_approval"], "reviewer=bob ticket=SEC-456");
}

#[test]
fn untrusted_candidate_with_relative_project_path() {
    require_sandbox!();
    // Regression: relative --project must not break the sandboxed
    // candidate flow (root module import append used the wrong base).
    let (_tmp, project) = stage("trusted_project");
    let parent = project.parent().unwrap().to_path_buf();
    let rel = project.file_name().unwrap().to_str().unwrap().to_string();
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let spec = fixtures_dir().join("candidates/spec.txt");
    let output = Command::new(env!("CARGO_BIN_EXE_leaner"))
        .arg("formalize-and-check")
        .arg("--project")
        .arg(&rel)
        .arg("--spec")
        .arg(&spec)
        .arg("--candidate")
        .arg(&candidate)
        .args(["--trust", "untrusted", "--json"])
        .current_dir(&parent)
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim())
            .expect("stdout must be one JSON report");
    assert_eq!(code, 0, "report: {report}");
    assert_eq!(report["status"], "formally_verified");
    assert_eq!(report["verified_scope"], "sandboxed_formal_only");
}

#[test]
fn untrusted_candidate_fails_closed_when_axiom_report_is_missing() {
    use leaner::candidate::{check_candidate_untrusted, CandidateInput};
    use leaner::report::Status;
    use leaner::request::{Limits, Mode, Request, Trust};
    use leaner::runner::{CommandOutput, CommandSpec, Runner, RunnerError};
    use std::time::Duration;

    struct FakeSandboxRunner {
        check_stdout: String,
    }
    impl Runner for FakeSandboxRunner {
        fn run(&self, spec: &CommandSpec, _limits: &Limits) -> Result<CommandOutput, RunnerError> {
            let stdout = if spec.program == "bwrap" {
                String::new()
            } else if spec.args.first().map(|s| s.as_str()) == Some("help") {
                "USAGE: lake check".to_string()
            } else {
                self.check_stdout.clone()
            };
            Ok(CommandOutput {
                exit_code: Some(0),
                stdout_bytes: stdout.len() as u64,
                stdout,
                stderr: String::new(),
                stderr_bytes: 0,
                duration: Duration::from_millis(1),
                timed_out: false,
                output_truncated: false,
            })
        }
    }

    // Even if lake check reports accepted, if no #print axioms report was
    // observed for a declared theorem, untrusted checking must fail closed.
    let (_tmp, project) = stage("trusted_project");
    let request = Request {
        schema_version: 1,
        project,
        specification: Some("True is provable.".to_string()),
        criteria: Vec::new(),
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Untrusted,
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
    let cand = CandidateInput {
        source: "import TrustedProject.Basic\n\ntheorem my_thm : True := by\n  trivial\n"
            .to_string(),
        name: "cand.lean".to_string(),
        attempt: 1,
    };
    let runner = FakeSandboxRunner {
        check_stdout: r#"{"judgement":"accepted","sandboxed":true,"report":{}}"#.to_string(),
    };
    // Only exercises capability check if bwrap+lake are on PATH; skip if not.
    if !lake_available() || !bwrap_available() {
        eprintln!("SKIP: lake or bwrap not on PATH for capability probe");
        return;
    }
    let (report, code) = check_candidate_untrusted(&request, cand, &runner);
    assert_eq!(
        code, 1,
        "missing axiom evidence must fail closed: {report:?}"
    );
    assert_eq!(report.status, Status::Failed);
    let reason = report.reason.unwrap_or_default();
    assert!(
        reason.contains("LeanVerifyCandidate.my_thm"),
        "reason must name the missing theorem: {reason}"
    );
}
