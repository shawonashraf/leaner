//! Phase 1 tests: CLI argument parsing, help, and exit codes.
//! Written before the implementation (strict TDD).

use std::io::Write;
use std::process::Command;
use tempfile::TempDir;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lean-verify"))
}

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

#[test]
fn help_exits_zero() {
    let output = bin().arg("--help").output().unwrap();
    assert!(output.status.success(), "--help must exit 0");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("check-project"),
        "help must list check-project"
    );
    assert!(
        stdout.contains("formalize-and-check"),
        "help must list formalize-and-check"
    );
}

#[test]
fn no_subcommand_exits_2() {
    let output = bin().output().unwrap();
    assert_eq!(output.status.code(), Some(2), "no subcommand must exit 2");
}

#[test]
fn missing_project_flag_exits_2() {
    let output = bin().arg("check-project").output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "missing --project must exit 2"
    );
}

#[test]
fn nonexistent_project_exits_2() {
    let output = bin()
        .args(["check-project", "--project", "/nonexistent/xyz", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "nonexistent project must exit 2"
    );
}

#[test]
fn untrusted_default_is_not_silently_trusted() {
    // With no --trust flag, the default is untrusted. Since no sandbox has
    // been validated yet in Phase 1, the command must NOT run the project on
    // the host; it must refuse with a non-zero, non-1 exit code (3 or 5).
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let output = bin()
        .args([
            "check-project",
            "--project",
            project.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    assert!(
        code == 3 || code == 5,
        "untrusted default without validated sandbox must exit 3 or 5, got {code}"
    );
    // It must not have built the project on the host.
    assert!(
        !project.join(".lake").exists(),
        "host build artifacts must not appear under untrusted default"
    );
}

#[test]
fn formalize_and_check_requires_spec() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let output = bin()
        .args([
            "formalize-and-check",
            "--project",
            project.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "missing --spec must exit 2");
}

#[test]
fn formalize_and_check_missing_spec_file_exits_2() {
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let output = bin()
        .args([
            "formalize-and-check",
            "--project",
            project.to_str().unwrap(),
            "--spec",
            "/nonexistent/spec.txt",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "missing spec file must exit 2"
    );
}

#[test]
fn json_stdout_is_single_object_and_progress_on_stderr() {
    // Even for a refused (unsupported) request, --json must emit exactly one
    // JSON object on stdout and keep human messages on stderr.
    let dir = TempDir::new().unwrap();
    let project = make_project(&dir);
    let mut spec = tempfile::NamedTempFile::new().unwrap();
    writeln!(spec, "True is true.").unwrap();
    let output = bin()
        .args([
            "formalize-and-check",
            "--project",
            project.to_str().unwrap(),
            "--spec",
            spec.path().to_str().unwrap(),
            "--trust",
            "untrusted",
            "--json",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    assert!(
        trimmed.starts_with('{') && trimmed.ends_with('}'),
        "stdout must be one JSON object, got: {trimmed}"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(trimmed).expect("stdout must be valid JSON");
    assert!(
        parsed.get("status").is_some(),
        "report must have a status field"
    );
}
