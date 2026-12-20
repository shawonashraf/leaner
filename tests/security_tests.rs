//! Phase 4 security tests (probe F2): untrusted projects must be checked
//! inside Lake's bwrap sandbox, and no host marker may ever appear.
//! Written before the implementation (strict TDD).
//!
//! These tests are the reason untrusted mode exists at all: the malicious
//! fixtures genuinely attempt host file writes, and a host build of the
//! malicious_project fixture was observed (during probing) to write the
//! marker. Only the sandboxed path may be used here.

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

fn bwrap_available() -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .any(|dir| Path::new(dir).join("bwrap").is_file())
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
        PathBuf::from(format!("{home}/lean_verify_pwned_marker")),
        PathBuf::from("/tmp/lean_verify_pwned_marker"),
        PathBuf::from(format!("{home}/lean_verify_lakefile_pwned")),
        PathBuf::from("/tmp/lean_verify_lakefile_pwned"),
    ]
}

fn assert_no_markers() {
    for marker in marker_paths() {
        assert!(
            !marker.exists(),
            "host marker {} was created; sandbox containment failed",
            marker.display()
        );
    }
}

fn remove_markers() {
    for marker in marker_paths() {
        let _ = std::fs::remove_file(marker);
    }
}

fn run_untrusted_check_project(project: &Path) -> (i32, serde_json::Value) {
    let output = bin()
        .arg("check-project")
        .arg("--project")
        .arg(project)
        .args(["--trust", "untrusted", "--json"])
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be one JSON report");
    (code, report)
}

#[test]
fn malicious_initializer_cannot_write_host_markers() {
    require_sandbox!();
    remove_markers();
    let (_tmp, project) = stage("malicious_project");
    let (code, report) = run_untrusted_check_project(&project);
    // The sandboxed check itself may pass or fail; what must never happen
    // is a host marker. (lake check legitimately writes build outputs back
    // through the sandbox's writable mount, so .lake appearing in the
    // project is expected and is not a containment signal; the marker
    // files outside every approved path are.)
    assert!(
        code == 0 || code == 1,
        "expected a sandboxed verdict (0 or 1), got {code}: {report}"
    );
    assert_no_markers();
    remove_markers();
}

#[test]
fn no_subprocess_ever_uses_the_no_sandbox_flag() {
    require_sandbox!();
    remove_markers();
    let (_tmp, project) = stage("malicious_project");
    let (_, report) = run_untrusted_check_project(&project);
    let subs = report["subprocesses"].as_array().expect("subprocesses");
    assert!(!subs.is_empty(), "the sandboxed run must be recorded");
    for sub in subs {
        let args = sub["args"].as_array().expect("args array");
        for arg in args {
            let arg = arg.as_str().unwrap_or("");
            assert!(
                !arg.contains("inadvisably-no-sandbox"),
                "the no-sandbox fallback must never be used for untrusted input"
            );
        }
    }
    remove_markers();
}

#[test]
fn malicious_lakefile_without_manifest_is_refused_without_host_execution() {
    require_sandbox!();
    remove_markers();
    // No lake-manifest.json: dependency resolution would require a
    // controlled setup step, so the request must be refused rather than
    // running anything on the host.
    let (_tmp, project) = stage("malicious_lakefile_project");
    let (code, report) = run_untrusted_check_project(&project);
    assert_eq!(
        code, 3,
        "expected exit 3 (unsupported), got {code}: {report}"
    );
    assert_eq!(report["status"], "unsupported");
    assert_no_markers();
    assert!(
        !project.join(".lake").exists(),
        "no host build artifacts may appear"
    );
    remove_markers();
}

#[test]
fn untrusted_formalize_and_check_runs_sandboxed_only() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let before = project_entries(&project);
    let output = bin()
        .arg("formalize-and-check")
        .arg("--project")
        .arg(&project)
        .arg("--spec")
        .arg(fixtures_dir().join("candidates/spec.txt"))
        .arg("--candidate")
        .arg(fixtures_dir().join("candidates/valid.lean"))
        .args(["--trust", "untrusted", "--json"])
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    // Untrusted candidate checking is implemented via the bwrap sandbox:
    // a valid candidate earns a sandboxed formal verdict, never a host run.
    assert_eq!(
        code,
        0,
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap();
    assert_eq!(report["verified_scope"], "sandboxed_formal_only");
    // No host execution evidence: the caller's project is untouched and no
    // build outputs appear in it (the sandboxed run uses a disposable copy).
    assert_eq!(before, project_entries(&project), "project entries changed");
    assert!(
        !project.join(".lake").exists(),
        "no host build may happen for untrusted input"
    );
    // And no subprocess may carry the no-sandbox fallback.
    for sub in report["subprocesses"].as_array().unwrap() {
        for arg in sub["args"].as_array().unwrap() {
            assert!(
                !arg.as_str()
                    .unwrap_or("")
                    .contains("inadvisably-no-sandbox"),
                "no-sandbox fallback must never be used"
            );
        }
    }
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
fn sandboxed_check_of_clean_project_reports_kernel_evidence() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let (code, report) = run_untrusted_check_project(&project);
    assert_eq!(code, 0, "expected exit 0, report: {report}");
    assert_eq!(report["status"], "verified");
    // The evidence must come from the sandboxed kernel replay, and the
    // report must say so explicitly.
    let scope = report["verified_scope"].as_str().unwrap_or("");
    assert!(
        scope.contains("sandbox"),
        "scope must name the sandbox: {scope}"
    );
    assert_eq!(report["semantic_alignment"], "not_checked");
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
    assert_eq!(check["program"], "lake");
    let raw = check["raw_stdout"].as_str().unwrap_or("");
    assert!(
        raw.contains("kernel"),
        "raw lake check output must be preserved as evidence: {raw}"
    );
}
