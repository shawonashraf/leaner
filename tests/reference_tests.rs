//! Phase 6 tests: reference-based semantic alignment via `lake comparator`
//! and the caller-asserted human approval record.
//! Written before the implementation (strict TDD).
//!
//! Brief Phase 6 acceptance: a candidate that compiles but weakens the
//! reference statement must NOT be reported as semantically aligned.

use std::path::{Path, PathBuf};
use tempfile::TempDir;

use leaner::formalize::formalize_and_check;
use leaner::model::FakeModel;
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

fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(fixtures_dir().join("candidates").join(name)).unwrap()
}

fn make_request(project: &Path) -> Request {
    Request {
        schema_version: 1,
        project: project.to_path_buf(),
        specification: Some("Reversing a list twice returns the original list.".to_string()),
        criteria: Vec::new(),
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Trusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: leaner::request::Limits {
            timeout_seconds: 120,
            max_attempts: 2,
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
    serde_json::json!({ "source": source }).to_string()
}

// --- reference-based semantic alignment -----------------------------------

#[test]
fn matching_candidate_is_semantically_aligned_by_reference() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.reference_statement = Some(fixture_text("reference.lean"));
    let mut model = FakeModel::new(vec![envelope(&fixture_text("matching_solution.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Verified, "report: {report:?}");
    assert_eq!(
        report.semantic_alignment.as_deref(),
        Some("approved_by_reference")
    );
    assert_eq!(
        report.verified_scope.as_deref(),
        Some("reference_equivalence")
    );
    let rc = report
        .reference_check
        .as_ref()
        .expect("reference check record");
    assert_eq!(rc.judgement, "accepted");
    assert!(rc.sandboxed, "comparator must sandbox the solution build");
    assert!(rc
        .theorem_names
        .iter()
        .any(|t| t.contains("reverse_involution")));
    assert!(rc.permitted_axioms.iter().any(|a| a == "Classical.choice"));
    assert!(rc.challenge_sha256.starts_with("sha256:"));
    assert!(rc.solution_sha256.starts_with("sha256:"));
}

#[test]
fn weakened_candidate_is_not_semantically_aligned() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.reference_statement = Some(fixture_text("reference.lean"));
    // The weakened solution compiles fine; only the statement comparison
    // can catch the changed meaning.
    let mut model = FakeModel::new(vec![envelope(&fixture_text("weakened_solution.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
    assert_eq!(
        report.semantic_alignment.as_deref(),
        Some("rejected_by_reference"),
        "a weakened statement must be reported as rejected, never aligned"
    );
    let rc = report
        .reference_check
        .as_ref()
        .expect("reference check record");
    assert_eq!(rc.judgement, "failure");
    assert!(
        rc.failed_steps
            .iter()
            .any(|s| s.step == "compare_statements"),
        "the statement mismatch must be recorded: {:?}",
        rc.failed_steps
    );
}

#[test]
fn sorry_solution_fails_reference_check_axioms() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.reference_statement = Some(fixture_text("reference.lean"));
    // Same statement as the reference, "proved" via sorryAx directly. The
    // token "sorryAx" evades the word-boundary denylist, so the comparator's
    // own permitted-axiom check is what must reject it.
    let sorry_solution = "import TrustedProject.Basic\n\ntheorem reverse_involution : ∀ l : List Nat, l.reverse.reverse = l := by\n  intro l\n  exact sorryAx _ true\n";
    let mut model = FakeModel::new(vec![envelope(sorry_solution)]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
    let rc = report
        .reference_check
        .as_ref()
        .expect("reference check record");
    assert!(
        rc.failed_steps.iter().any(|s| s.step == "check_axioms"),
        "sorryAx must fail the permitted-axiom check: {:?}",
        rc.failed_steps
    );
}

#[test]
fn denylist_candidate_is_rejected_before_comparator_runs() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.reference_statement = Some(fixture_text("reference.lean"));
    let mut model = FakeModel::new(vec![envelope(&fixture_text("sorry.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
    assert!(
        report
            .subprocesses
            .iter()
            .all(|s| !s.args.iter().any(|a| a == "comparator")),
        "a denylist hit must be rejected before any comparator subprocess runs"
    );
}

#[test]
fn reference_without_theorems_is_ambiguous() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.reference_statement =
        Some("import TrustedProject.Basic\n\ndef helper := 1\n".to_string());
    let mut model = FakeModel::new(vec![envelope(&fixture_text("matching_solution.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Ambiguous, "report: {report:?}");
}

// --- human approval record -------------------------------------------------

#[test]
fn human_approval_token_upgrades_formal_pass_to_verified() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.human_approval = Some("reviewer=alice ticket=SEC-123".to_string());
    let mut model = FakeModel::new(vec![envelope(&fixture_text("valid.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Verified, "report: {report:?}");
    assert_eq!(
        report.semantic_alignment.as_deref(),
        Some("approved_by_human")
    );
    assert_eq!(
        report.human_approval.as_deref(),
        Some("reviewer=alice ticket=SEC-123"),
        "the caller-asserted approval record must be preserved"
    );
}

#[test]
fn human_approval_does_not_rescue_a_formal_failure() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.human_approval = Some("reviewer=alice".to_string());
    let mut model = FakeModel::new(vec![envelope(&fixture_text("unknown_ident.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::Failed,
        "approval must never override a formal failure: {report:?}"
    );
}

#[test]
fn formal_pass_without_any_approval_stays_formally_verified() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project);
    let mut model = FakeModel::new(vec![envelope(&fixture_text("valid.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "report: {report:?}"
    );
    assert_eq!(report.semantic_alignment.as_deref(), Some("not_checked"));
}

#[test]
fn reference_check_enforces_allowed_imports_before_comparator_runs() {
    use leaner::comparator::check_candidate_with_reference;
    use leaner::request::Limits;
    use leaner::runner::{CommandOutput, CommandSpec, Runner, RunnerError};

    struct PanicRunner;
    impl Runner for PanicRunner {
        fn run(&self, spec: &CommandSpec, _limits: &Limits) -> Result<CommandOutput, RunnerError> {
            panic!("subprocess must not run on disallowed import: {:?}", spec);
        }
    }

    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.reference_statement = Some(fixture_text("reference.lean"));
    request.allowed_imports = vec!["TrustedProject.Basic".to_string()];
    let disallowed_candidate =
        "import Secret.Module\n\ntheorem reverse_involution : True := by trivial\n";
    let report = check_candidate_with_reference(&request, disallowed_candidate, 1, &PanicRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
    let reason = report.reason.unwrap_or_default();
    assert!(
        reason.contains("Secret.Module"),
        "reason must name the disallowed import: {reason}"
    );
}
