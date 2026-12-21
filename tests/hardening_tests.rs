//! Phase 7 hardening tests (PLAN.md section 8): parser fuzz robustness and
//! reproducibility. Written before the implementation (strict TDD).

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

use leaner::audit::{
    build_audit_module, extract_declaration_names, parse_axiom_reports, parse_info_axiom_lines,
    scan_denylist, DEFAULT_FORBIDDEN_CONSTRUCTS,
};
use leaner::diagnostics::parse_json_diagnostics;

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

/// Deterministic xorshift PRNG so fuzz inputs are reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next() & 0xff) as u8).collect()
    }
}

fn garbage_inputs() -> Vec<String> {
    let mut rng = Rng(0x5EED);
    let mut inputs = vec![
        String::new(),
        "\n\n\n".to_string(),
        "not json at all".to_string(),
        "{".to_string(),
        "}}}}".to_string(),
        "{\"severity\":\"error\"}".to_string(),
        "{\"severity\":null,\"data\":[1,2,3]}".to_string(),
        "{\"severity\":\"error\",\"data\":\"'x' depends on axioms: [\"}".to_string(),
        "'name' depends on axioms: []".to_string(),
        "'name' depends on axioms: [a, b".to_string(),
        "'' depends on axioms: [sorryAx]".to_string(),
        "info: f.lean:1:0: 't' does not depend on any axioms".to_string(),
        "theorem".to_string(),
        "theorem ".to_string(),
        "lemma '' : True := by trivial".to_string(),
        "import ".to_string(),
        "import a.b\ntheorem t : True := by\n  sorry".to_string(),
        "9".to_string(),
        "".repeat(10000),
        "{\"a\":".to_string() + &"[".repeat(10000),
    ];
    for _ in 0..200 {
        let n = (rng.next() % 256) as usize;
        let bytes = rng.bytes(n);
        inputs.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    inputs
}

#[test]
fn diagnostics_parser_never_panics_on_garbage() {
    for input in garbage_inputs() {
        let _ = parse_json_diagnostics(&input);
    }
}

#[test]
fn axiom_parsers_never_panic_on_garbage() {
    for input in garbage_inputs() {
        let diags = parse_json_diagnostics(&input);
        let _ = parse_axiom_reports(&diags);
        let _ = parse_info_axiom_lines(&input);
    }
}

#[test]
fn denylist_and_extraction_never_panic_on_garbage() {
    let forbidden: Vec<String> = DEFAULT_FORBIDDEN_CONSTRUCTS
        .iter()
        .map(|s| s.to_string())
        .collect();
    for input in garbage_inputs() {
        let _ = scan_denylist(&input, &forbidden);
        let _ = extract_declaration_names(&input);
        let _ = build_audit_module(&input, &[]);
    }
}

#[test]
fn deeply_nested_json_does_not_panic_or_hang() {
    let nested = "{\"a\":".to_string() + &"[".repeat(100_000) + &"]".repeat(100_000) + "}";
    let _ = parse_json_diagnostics(&nested);
}

// --- reproducibility (PLAN Phase 7 acceptance) ----------------------------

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

fn run_cli(args: &[&str]) -> (i32, serde_json::Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_leaner"))
        .args(args)
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim())
            .expect("stdout must be one JSON report");
    (code, report)
}

#[test]
fn identical_inputs_produce_identical_verdicts() {
    if !lake_available() {
        eprintln!("SKIP: lake toolchain not available");
        return;
    }
    let (_tmp, project) = stage("trusted_project");
    let proj = project.to_str().unwrap().to_string();

    let (code1, r1) = run_cli(&[
        "check-project",
        "--project",
        &proj,
        "--trust",
        "trusted",
        "--json",
    ]);
    let (code2, r2) = run_cli(&[
        "check-project",
        "--project",
        &proj,
        "--trust",
        "trusted",
        "--json",
    ]);
    assert_eq!(code1, code2, "exit codes must be reproducible");
    for field in ["status", "verified_scope", "semantic_alignment"] {
        assert_eq!(r1[field], r2[field], "field {field} must be reproducible");
    }
    assert_eq!(
        r1["project"]["source_hash"], r2["project"]["source_hash"],
        "source hash must be reproducible"
    );
    assert_eq!(
        r1["checks"]["error_count"], r2["checks"]["error_count"],
        "diagnostic counts must be reproducible"
    );

    // Candidate checks are reproducible too, including the generated hash.
    let candidate = fixtures_dir().join("candidates/valid.lean");
    let spec = fixtures_dir().join("candidates/spec.txt");
    let cand = candidate.to_str().unwrap().to_string();
    let spec_str = spec.to_str().unwrap().to_string();
    let args = [
        "formalize-and-check",
        "--project",
        &proj,
        "--spec",
        &spec_str,
        "--candidate",
        &cand,
        "--trust",
        "trusted",
        "--json",
    ];
    let (c1, c1r) = run_cli(&args);
    let (c2, c2r) = run_cli(&args);
    assert_eq!(c1, c2);
    assert_eq!(c1r["status"], c2r["status"]);
    assert_eq!(c1r["generated"]["sha256"], c2r["generated"]["sha256"]);
}

#[test]
fn relative_project_path_elaborates_modules_correctly() {
    if !lake_available() {
        eprintln!("SKIP: lake toolchain not available");
        return;
    }
    // Regression test: a relative --project path must not silently skip
    // module elaboration (root.join(rel) was interpreted against the
    // subprocess cwd, double-prefixing the path).
    let (_tmp, project) = stage("trusted_project");
    let parent = project.parent().unwrap().to_path_buf();
    let rel = project.file_name().unwrap().to_str().unwrap().to_string();

    let run_relative = |proj_rel: &str| -> (i32, serde_json::Value) {
        let output = Command::new(env!("CARGO_BIN_EXE_leaner"))
            .arg("check-project")
            .arg("--project")
            .arg(proj_rel)
            .args(["--trust", "trusted", "--json"])
            .current_dir(&parent)
            .output()
            .expect("CLI must run");
        let code = output.status.code().unwrap_or(-1);
        let report: serde_json::Value =
            serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim())
                .expect("stdout must be one JSON report");
        (code, report)
    };

    // Valid project via relative path: every module subprocess must have
    // actually run lean successfully (exit 0), not failed with
    // file-not-found while the report still claims success.
    let (code, report) = run_relative(&rel);
    assert_eq!(code, 0, "report: {report}");
    assert_eq!(report["status"], "verified");
    let root = report["project"]["root"].as_str().unwrap_or("");
    assert!(
        root.starts_with('/'),
        "project root must be absolute: {root}"
    );
    let subs = report["subprocesses"].as_array().unwrap();
    let module_runs: Vec<_> = subs
        .iter()
        .filter(|s| s["args"].as_array().map(|a| a.len() >= 4).unwrap_or(false))
        .collect();
    assert!(
        !module_runs.is_empty(),
        "module elaboration must be recorded"
    );
    for s in &module_runs {
        assert_eq!(
            s["exit_code"].as_i64(),
            Some(0),
            "module elaboration must succeed with a relative project path: {s}"
        );
    }

    // Failing project via relative path: diagnostics must be captured.
    let (_tmp2, bad) = stage("failing_project");
    let bad_parent = bad.parent().unwrap().to_path_buf();
    let bad_rel = bad.file_name().unwrap().to_str().unwrap().to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_leaner"))
        .arg("check-project")
        .arg("--project")
        .arg(&bad_rel)
        .args(["--trust", "trusted", "--json"])
        .current_dir(&bad_parent)
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap();
    assert_eq!(code, 1, "report: {report}");
    assert!(
        report["checks"]["error_count"].as_u64().unwrap_or(0) > 0,
        "Lean errors must be captured with a relative project path: {report}"
    );
    assert_eq!(report["checks"]["lean_acceptance"], "failed");
}
