//! Phase 5 tests: the bounded formalization and repair loop with a fake
//! model adapter (probe F3). Written before the implementation (strict TDD).
//!
//! Only a candidate accepted by Lean AND the axiom audit may receive a
//! formal success status; retries are bounded by max_attempts.

use std::path::{Path, PathBuf};
use tempfile::TempDir;

use leaner::formalize::formalize_and_check;
use leaner::model::{FakeModel, ModelAdapter};
use leaner::report::Status;
use leaner::request::{Mode, Request, Trust};
use leaner::runner::ProcessRunner;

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

macro_rules! require_lake {
    () => {
        if !lake_available() {
            eprintln!("SKIP: lake toolchain not available on this machine");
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

fn make_request(project: &Path, max_attempts: u32) -> Request {
    Request {
        schema_version: 1,
        project: project.to_path_buf(),
        specification: Some("True is provable.".to_string()),
        criteria: Vec::new(),
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Trusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: leaner::request::Limits {
            timeout_seconds: 120,
            max_attempts,
            max_output_bytes: 10 * 1024 * 1024,
        },
        output_dir: None,
        reference_statement: None,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    }
}

fn envelope(source: &str) -> String {
    serde_json::json!({ "source": source, "formal_statement": "theorem t : True" }).to_string()
}

const VALID: &str = "import TrustedProject.Basic\n\ntheorem model_thm : True := by\n  trivial\n";
const UNKNOWN_IDENT: &str =
    "import TrustedProject.Basic\n\ntheorem model_thm : True := by\n  exact nonexistent_thing\n";
const SORRY: &str = "import TrustedProject.Basic\n\ntheorem model_thm : 1 + 1 = 2 := by\n  sorry\n";

#[test]
fn valid_first_candidate_passes_end_to_end() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project, 4);
    let mut model = FakeModel::new(vec![envelope(VALID)]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "report: {report:?}"
    );
    assert_eq!(report.verified_scope.as_deref(), Some("formal_only"));
    assert_eq!(report.semantic_alignment.as_deref(), Some("not_checked"));
    assert_eq!(report.attempts.len(), 1);
    assert_eq!(report.attempts[0].result, "formally_verified");
}

#[test]
fn diagnostics_drive_a_bounded_repair_attempt() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project, 4);
    // Attempt 1 is rejected by Lean; attempt 2 is valid.
    let mut model = FakeModel::new(vec![envelope(UNKNOWN_IDENT), envelope(VALID)]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "report: {report:?}"
    );
    assert_eq!(report.attempts.len(), 2, "both attempts must be preserved");
    assert_eq!(report.attempts[0].result, "failed");
    assert!(
        report.attempts[0].diagnostic_count > 0,
        "the rejection must carry diagnostics"
    );
    assert_eq!(report.attempts[1].result, "formally_verified");
    // The model must have been asked exactly twice.
    assert_eq!(model.calls(), 2);
}

#[test]
fn sorry_candidate_is_rejected_and_retried_within_budget() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project, 4);
    let mut model = FakeModel::new(vec![envelope(SORRY), envelope(VALID)]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "report: {report:?}"
    );
    assert_eq!(report.attempts[0].result, "failed");
    assert!(
        report.attempts[0].reason.contains("sorry"),
        "reason must name the violation: {}",
        report.attempts[0].reason
    );
}

#[test]
fn retry_limit_is_enforced() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project, 2);
    // Every candidate is invalid; the loop must stop at max_attempts.
    let mut model = FakeModel::new(vec![
        envelope(UNKNOWN_IDENT),
        envelope(UNKNOWN_IDENT),
        envelope(VALID), // must never be consumed
    ]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
    assert_eq!(report.attempts.len(), 2, "retry limit must be enforced");
    assert_eq!(
        model.calls(),
        2,
        "the model must not be called past the budget"
    );
}

#[test]
fn malformed_response_counts_as_failed_attempt() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project, 4);
    let mut model = FakeModel::new(vec!["this is not json at all".to_string(), envelope(VALID)]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "report: {report:?}"
    );
    assert_eq!(report.attempts[0].result, "malformed_response");
    assert_eq!(report.attempts[1].result, "formally_verified");
}

#[test]
fn exhausted_model_script_is_an_infrastructure_error_not_a_failed_proof() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project, 4);
    // Script runs out immediately: the model never produced a candidate.
    let mut model = FakeModel::new(vec![]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::Error,
        "a failed model call is not a failed proof: {report:?}"
    );
}

#[test]
fn fake_model_implements_the_adapter_trait() {
    // Compile-time check that FakeModel can be used behind the trait,
    // which is what a real HTTP provider will implement later.
    fn assert_adapter<T: ModelAdapter>(_: &T) {}
    let model = FakeModel::new(vec![]);
    assert_adapter(&model);
}

#[test]
fn cli_model_loop_with_script_file() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let mut script = tempfile::NamedTempFile::new().unwrap();
    use std::io::Write;
    let entries = serde_json::json!([
        serde_json::json!({ "source": UNKNOWN_IDENT }),
        serde_json::json!({ "source": VALID })
    ]);
    writeln!(script, "{entries}").unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_leaner"))
        .arg("formalize-and-check")
        .arg("--project")
        .arg(&project)
        .arg("--spec")
        .arg(fixtures_dir().join("candidates/spec.txt"))
        .arg("--model")
        .arg("fake")
        .arg("--model-script")
        .arg(script.path())
        .args(["--trust", "trusted", "--json"])
        .output()
        .expect("CLI must run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap();
    assert_eq!(report["status"], "formally_verified");
    assert_eq!(report["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(report["semantic_alignment"], "not_checked");
}
