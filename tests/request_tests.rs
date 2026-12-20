//! Phase 1 tests: request deserialization and validation.
//! Written before the implementation (strict TDD).

use lean_verify::request::{Mode, Request, Trust};
use std::io::Write;
use tempfile::TempDir;

/// Build a minimal Lake project layout on disk (as data only; nothing is executed).
fn make_project(dir: &TempDir) -> std::path::PathBuf {
    let root = dir.path().join("proj");
    std::fs::create_dir_all(root.join("Proj")).unwrap();
    std::fs::write(root.join("lean-toolchain"), "leanprover/lean4:v4.37.1\n").unwrap();
    std::fs::write(
        root.join("lakefile.toml"),
        "name = \"Proj\"\ndefaultTargets = [\"Proj\"]\n\n[[lean_lib]]\nname = \"Proj\"\n",
    )
    .unwrap();
    std::fs::write(root.join("Proj.lean"), "import Proj.Basic\n").unwrap();
    std::fs::write(
        root.join("Proj/Basic.lean"),
        "theorem t : True := by trivial\n",
    )
    .unwrap();
    root
}

fn valid_request_json(project: &str) -> String {
    format!(
        r#"{{
  "schema_version": 1,
  "project": "{project}",
  "specification": "For every list, reversing twice returns the original.",
  "criteria": [{{"id": "c1", "text": "states the involution property"}}],
  "mode": "formalize_and_check",
  "trust": "trusted",
  "allowed_imports": ["Proj.Basic"],
  "forbidden_constructs": ["sorry", "axiom", "native_decide"],
  "limits": {{"timeout_seconds": 120, "max_attempts": 4, "max_output_bytes": 10485760}},
  "output_dir": null
}}"#
    )
}

#[test]
fn valid_request_parses() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap());
    let req: Request = serde_json::from_str(&json).expect("valid request should parse");
    assert_eq!(req.schema_version, 1);
    assert_eq!(req.mode, Mode::FormalizeAndCheck);
    assert_eq!(req.trust, Trust::Trusted);
    assert_eq!(req.criteria.len(), 1);
    assert_eq!(req.limits.timeout_seconds, 120);
    req.validate().expect("valid request should validate");
}

#[test]
fn unknown_schema_version_rejected() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap())
        .replace("\"schema_version\": 1", "\"schema_version\": 99");
    let req: Request = serde_json::from_str(&json).expect("deserialization itself succeeds");
    let err = req
        .validate()
        .expect_err("schema version 99 must be rejected");
    assert!(
        err.to_string().contains("schema_version"),
        "unexpected error: {err}"
    );
}

#[test]
fn missing_project_path_rejected() {
    let json = valid_request_json("/nonexistent/path/xyz");
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req
        .validate()
        .expect_err("missing project must be rejected");
    assert!(
        err.to_string().contains("project"),
        "unexpected error: {err}"
    );
}

#[test]
fn project_without_toolchain_rejected() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("lakefile.toml"), "name = \"Proj\"\n").unwrap();
    // no lean-toolchain file
    let json = valid_request_json(root.to_str().unwrap());
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req
        .validate()
        .expect_err("project without lean-toolchain must be rejected");
    assert!(
        err.to_string().contains("toolchain"),
        "unexpected error: {err}"
    );
}

#[test]
fn zero_timeout_rejected() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap())
        .replace("\"timeout_seconds\": 120", "\"timeout_seconds\": 0");
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req.validate().expect_err("zero timeout must be rejected");
    assert!(
        err.to_string().contains("timeout"),
        "unexpected error: {err}"
    );
}

#[test]
fn excessive_max_attempts_rejected() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap())
        .replace("\"max_attempts\": 4", "\"max_attempts\": 1000");
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req
        .validate()
        .expect_err("excessive max_attempts must be rejected");
    assert!(
        err.to_string().contains("max_attempts"),
        "unexpected error: {err}"
    );
}

#[test]
fn excessive_output_bytes_rejected() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap()).replace(
        "\"max_output_bytes\": 10485760",
        "\"max_output_bytes\": 99999999999",
    );
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req
        .validate()
        .expect_err("excessive max_output_bytes must be rejected");
    assert!(
        err.to_string().contains("max_output_bytes"),
        "unexpected error: {err}"
    );
}

#[test]
fn formalize_and_check_without_specification_rejected() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap()).replace(
        "\"specification\": \"For every list, reversing twice returns the original.\",",
        "\"specification\": null,",
    );
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req
        .validate()
        .expect_err("formalize_and_check without specification must be rejected");
    assert!(
        err.to_string().contains("specification"),
        "unexpected error: {err}"
    );
}

#[test]
fn check_project_with_specification_is_contradictory() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap()).replace(
        "\"mode\": \"formalize_and_check\"",
        "\"mode\": \"check_project\"",
    );
    let req: Request = serde_json::from_str(&json).unwrap();
    let err = req
        .validate()
        .expect_err("check_project carrying a specification is contradictory");
    assert!(
        err.to_string().contains("specification"),
        "unexpected error: {err}"
    );
}

#[test]
fn unknown_fields_rejected() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap()).replace(
        "\"output_dir\": null",
        "\"output_dir\": null, \"allow_host_execution\": true",
    );
    let result: Result<Request, _> = serde_json::from_str(&json);
    assert!(
        result.is_err(),
        "unknown fields must be rejected at deserialization"
    );
}

#[test]
fn untrusted_is_default_trust() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let json = valid_request_json(project.to_str().unwrap()).replace("\"trust\": \"trusted\",", "");
    let req: Request = serde_json::from_str(&json).unwrap();
    assert_eq!(req.trust, Trust::Untrusted, "untrusted must be the default");
}

#[test]
fn spec_file_and_criteria_file_loadable() {
    // The CLI reads a text spec and a criteria JSON file and converts them
    // into the canonical request structure.
    let dir = TempDir::new().unwrap();
    let mut spec = tempfile::NamedTempFile::new().unwrap();
    writeln!(spec, "Reversing a list twice returns the original list.").unwrap();
    let mut criteria = tempfile::NamedTempFile::new().unwrap();
    writeln!(
        criteria,
        r#"[{{"id": "c1", "text": "involution property"}}]"#
    )
    .unwrap();

    let loaded_spec = lean_verify::request::load_specification(spec.path()).unwrap();
    assert!(loaded_spec.contains("Reversing a list twice"));
    let loaded_criteria = lean_verify::request::load_criteria(criteria.path()).unwrap();
    assert_eq!(loaded_criteria.len(), 1);
    assert_eq!(loaded_criteria[0].id, "c1");
}
