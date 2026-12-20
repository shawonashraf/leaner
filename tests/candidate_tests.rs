//! Phase 3 end-to-end tests: candidate checking through the actual CLI with
//! `--candidate`, covering the strict denylist, Lean acceptance, and the
//! axiom audit. Written before the implementation (strict TDD).

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lean-verify"))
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

/// Run formalize-and-check with a direct candidate file (no model involved).
fn run_candidate(project: &Path, candidate: &Path) -> (i32, serde_json::Value) {
    let spec = fixtures_dir().join("candidates/spec.txt");
    let output = bin()
        .arg("formalize-and-check")
        .arg("--project")
        .arg(project)
        .arg("--spec")
        .arg(spec)
        .arg("--candidate")
        .arg(candidate)
        .args(["--trust", "trusted", "--json"])
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be one JSON report");
    (code, report)
}

#[test]
fn valid_candidate_is_formally_verified_with_axiom_evidence() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let (code, report) = run_candidate(&project, &candidate);
    assert_eq!(code, 0, "expected exit 0, report: {report}");
    assert_eq!(report["status"], "formally_verified");
    assert_eq!(
        report["verified_scope"], "formal_only",
        "formal success without semantic approval must be scoped formal_only"
    );
    assert_eq!(report["semantic_alignment"], "not_checked");
    assert_eq!(report["checks"]["lean_acceptance"], "passed");
    assert_eq!(report["checks"]["axiom_audit"]["result"], "passed");

    // Every generated theorem appears in the audit with its observed axioms.
    let observed = report["checks"]["axiom_audit"]["observed"]
        .as_array()
        .expect("observed axiom list");
    let names: Vec<&str> = observed
        .iter()
        .map(|o| o["theorem"].as_str().unwrap())
        .collect();
    assert!(
        names.iter().any(|n| n.contains("candidate_no_axioms")),
        "missing theorem in audit: {names:?}"
    );
    assert!(
        names.iter().any(|n| n.contains("candidate_classical")),
        "missing theorem in audit: {names:?}"
    );
    let classical = observed
        .iter()
        .find(|o| {
            o["theorem"]
                .as_str()
                .unwrap()
                .contains("candidate_classical")
        })
        .unwrap();
    let axioms: Vec<&str> = classical["axioms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert!(
        axioms
            .iter()
            .all(|a| ["propext", "Classical.choice", "Quot.sound"].contains(a)),
        "only standard axioms allowed, got {axioms:?}"
    );

    // Provenance: the generated module hash is recorded.
    let hash = report["generated"]["sha256"]
        .as_str()
        .expect("generated hash");
    assert!(hash.starts_with("sha256:"), "bad hash: {hash}");
}

#[test]
fn sorry_candidate_is_rejected() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/sorry.lean");
    let (code, report) = run_candidate(&project, &candidate);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
    let reason = report["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("sorry"),
        "reason must name the violation: {reason}"
    );
}

#[test]
fn native_decide_candidate_is_rejected() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/native.lean");
    let (code, report) = run_candidate(&project, &candidate);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
    let reason = report["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("native_decide"),
        "reason must name the violation: {reason}"
    );
}

#[test]
fn candidate_using_project_custom_axiom_fails_axiom_audit() {
    require_lake!();
    // The candidate text itself is clean; the project module it imports
    // declares a custom axiom. Only the axiom audit can catch this.
    let (_tmp, project) = stage("custom_axiom_project");
    let candidate = fixtures_dir().join("candidates/custom_axiom_user.lean");
    let (code, report) = run_candidate(&project, &candidate);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
    assert_eq!(report["checks"]["lean_acceptance"], "passed");
    assert_eq!(report["checks"]["axiom_audit"]["result"], "failed");
    let observed = report["checks"]["axiom_audit"]["observed"]
        .as_array()
        .expect("observed axiom list");
    let all: String = observed
        .iter()
        .flat_map(|o| {
            o["axioms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_string())
        })
        .collect::<Vec<_>>()
        .join(",");
    assert!(
        all.contains("hiddenAxiom"),
        "custom axiom must be observed: {all}"
    );
}

#[test]
fn candidate_with_unknown_identifier_fails_with_lean_diagnostics() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/unknown_ident.lean");
    let (code, report) = run_candidate(&project, &candidate);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
    let diags = report["diagnostics"].as_array().expect("diagnostics");
    assert!(
        diags.iter().any(|d| d["severity"] == "error"),
        "Lean error expected: {diags:?}"
    );
}

#[test]
fn candidate_without_theorem_declarations_is_rejected() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let candidate = fixtures_dir().join("candidates/no_decls.lean");
    let (code, report) = run_candidate(&project, &candidate);
    assert_eq!(code, 1, "expected exit 1, report: {report}");
    assert_eq!(report["status"], "failed");
}

#[test]
fn candidate_check_never_writes_into_the_project() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    // Lake's own build outputs (.lake/, lake-manifest.json) are expected in
    // trusted mode; what must never appear is candidate or verifier
    // artifacts inside the project tree.
    let snapshot = |root: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != ".lake" && n != "lake-manifest.json")
            .collect();
        names.sort();
        names
    };
    let before = snapshot(&project);
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let _ = run_candidate(&project, &candidate);
    let after = snapshot(&project);
    assert_eq!(before, after, "project source entries must not change");
    for name in &after {
        assert!(
            !name.contains("candidate")
                && !name.contains("LeanVerify")
                && !name.contains("lean-verify"),
            "unexpected verifier artifact in project: {name}"
        );
    }
}
