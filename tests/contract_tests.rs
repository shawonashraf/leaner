//! Contract completion tests (PLAN.md sections 4.1/4.2): report provenance
//! (specification hash, limits echo) and the optional request fields
//! (allowed axioms, required declarations).
//! Written before the implementation (strict TDD).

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

fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(fixtures_dir().join("candidates").join(name)).unwrap()
}

fn make_request(project: &Path) -> Request {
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

#[test]
fn report_carries_specification_hash_and_limits() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let request = make_request(&project);
    let mut model = FakeModel::new(vec![envelope(&fixture_text("valid.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    let hash = report
        .specification_hash
        .as_deref()
        .expect("specification hash must be recorded");
    assert!(hash.starts_with("sha256:"), "bad hash: {hash}");
    // The hash must be of the exact specification text.
    let expected = leaner::hash::sha256_hex(b"True is provable.");
    assert_eq!(
        hash, expected,
        "specification hash must cover the exact text"
    );
    let limits = report.limits.as_ref().expect("limits must be echoed");
    assert_eq!(limits.timeout_seconds, 120);
    assert_eq!(limits.max_attempts, 2);
    assert_eq!(limits.max_output_bytes, 10 * 1024 * 1024);
}

#[test]
fn custom_allowed_axioms_are_honored() {
    require_lake!();
    let (_tmp, project) = stage("custom_axiom_project");
    let mut request = make_request(&project);
    // The caller explicitly permits the project's custom axiom.
    request.allowed_axioms = Some(vec![
        "propext".to_string(),
        "Classical.choice".to_string(),
        "Quot.sound".to_string(),
        "hiddenAxiom".to_string(),
    ]);
    let mut model = FakeModel::new(vec![envelope(&fixture_text("custom_axiom_user.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "an explicitly permitted axiom must pass: {report:?}"
    );
    let audit = report
        .checks
        .as_ref()
        .unwrap()
        .axiom_audit
        .as_ref()
        .unwrap();
    assert!(audit.allowed.iter().any(|a| a == "hiddenAxiom"));
}

#[test]
fn default_policy_still_rejects_custom_axioms() {
    require_lake!();
    let (_tmp, project) = stage("custom_axiom_project");
    let request = make_request(&project);
    let mut model = FakeModel::new(vec![envelope(&fixture_text("custom_axiom_user.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
}

#[test]
fn empty_allowed_axioms_list_is_rejected_at_validation() {
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.allowed_axioms = Some(Vec::new());
    let err = request
        .validate()
        .expect_err("empty allowed_axioms must be invalid");
    assert!(
        err.to_string().contains("allowed_axioms"),
        "unexpected: {err}"
    );
}

#[test]
fn missing_required_declaration_fails_the_candidate() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.required_declarations = vec!["reverse_involution".to_string()];
    // valid.lean declares candidate_no_axioms / candidate_classical only.
    let mut model = FakeModel::new(vec![envelope(&fixture_text("valid.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(report.status, Status::Failed, "report: {report:?}");
    let reason = report.reason.unwrap_or_default();
    assert!(
        reason.contains("reverse_involution"),
        "reason must name the missing declaration: {reason}"
    );
}

#[test]
fn present_required_declaration_passes() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let mut request = make_request(&project);
    request.required_declarations = vec!["candidate_no_axioms".to_string()];
    let mut model = FakeModel::new(vec![envelope(&fixture_text("valid.lean"))]);
    let report = formalize_and_check(&request, &mut model, &ProcessRunner);
    assert_eq!(
        report.status,
        Status::FormallyVerified,
        "report: {report:?}"
    );
}

#[test]
fn new_request_fields_deserialize_with_defaults() {
    // Older request JSON without the new fields must still parse.
    let json = r#"{
        "schema_version": 1,
        "project": "/tmp/x",
        "mode": "check_project",
        "trust": "untrusted"
    }"#;
    let req: Request = serde_json::from_str(json).expect("old request JSON must parse");
    assert!(req.allowed_axioms.is_none());
    assert!(req.required_declarations.is_empty());
}
