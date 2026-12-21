//! Phase 7 cache tests (PLAN.md 6.6 and Phase 7 acceptance): deterministic
//! results are cached under a key covering project hash, toolchain,
//! candidate hash, and policy hash; any input change invalidates.
//! Written before the implementation (strict TDD).

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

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

fn cache_status(report: &serde_json::Value) -> &str {
    report["cache_status"].as_str().unwrap_or("none")
}

#[test]
fn repeated_check_project_run_serves_from_cache_with_identical_verdict() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let cache = TempDir::new().unwrap();
    let proj = project.to_str().unwrap().to_string();
    let cache_dir = cache.path().to_str().unwrap().to_string();
    let args = [
        "check-project",
        "--project",
        &proj,
        "--trust",
        "trusted",
        "--cache-dir",
        &cache_dir,
        "--json",
    ];

    let (code1, r1) = run_cli(&args);
    assert_eq!(code1, 0, "first run: {r1}");
    assert_ne!(
        cache_status(&r1),
        "hit",
        "first run must not be a cache hit"
    );

    let (code2, r2) = run_cli(&args);
    assert_eq!(code2, code1);
    assert_eq!(
        cache_status(&r2),
        "hit",
        "second identical run must hit the cache"
    );
    // The cached verdict is identical to the fresh one.
    assert_eq!(r1["status"], r2["status"]);
    assert_eq!(r1["verified_scope"], r2["verified_scope"]);
    assert_eq!(r1["project"]["source_hash"], r2["project"]["source_hash"]);
}

#[test]
fn changed_project_source_invalidates_the_cache() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let cache = TempDir::new().unwrap();
    let proj = project.to_str().unwrap().to_string();
    let cache_dir = cache.path().to_str().unwrap().to_string();
    let args = [
        "check-project",
        "--project",
        &proj,
        "--trust",
        "trusted",
        "--cache-dir",
        &cache_dir,
        "--json",
    ];

    let (_, r1) = run_cli(&args);
    assert_eq!(r1["status"], "verified");
    let (_, r2) = run_cli(&args);
    assert_eq!(cache_status(&r2), "hit");

    // Break the project: the cached pass must NOT be served.
    std::fs::write(
        project.join("TrustedProject").join("Basic.lean"),
        "theorem broken : False := by\n  trivial\n",
    )
    .unwrap();
    let (code3, r3) = run_cli(&args);
    assert_ne!(
        cache_status(&r3),
        "hit",
        "changed source must invalidate the cache"
    );
    assert_eq!(code3, 1, "the broken project must fail: {r3}");
    assert_eq!(r3["status"], "failed");
}

#[test]
fn changed_candidate_invalidates_the_cache() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let cache = TempDir::new().unwrap();
    let cand_dir = TempDir::new().unwrap();
    let candidate = cand_dir.path().join("cand.lean");
    std::fs::copy(fixtures_dir().join("candidates/valid.lean"), &candidate).unwrap();

    let proj = project.to_str().unwrap().to_string();
    let cache_dir = cache.path().to_str().unwrap().to_string();
    let cand = candidate.to_str().unwrap().to_string();
    let spec = fixtures_dir().join("candidates/spec.txt");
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
        "--cache-dir",
        &cache_dir,
        "--json",
    ];

    let (code1, r1) = run_cli(&args);
    assert_eq!(code1, 0, "first run: {r1}");
    let (_, r2) = run_cli(&args);
    assert_eq!(cache_status(&r2), "hit", "identical candidate must hit");

    // A different candidate must not reuse the cached verdict.
    std::fs::copy(
        fixtures_dir().join("candidates/unknown_ident.lean"),
        &candidate,
    )
    .unwrap();
    let (code3, r3) = run_cli(&args);
    assert_ne!(
        cache_status(&r3),
        "hit",
        "changed candidate must invalidate"
    );
    assert_eq!(code3, 1, "the broken candidate must fail: {r3}");
    assert_eq!(r3["status"], "failed");
}

#[test]
fn changed_policy_invalidates_the_cache() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let cache = TempDir::new().unwrap();
    let proj = project.to_str().unwrap().to_string();
    let cache_dir = cache.path().to_str().unwrap().to_string();
    let cand = fixtures_dir().join("candidates/valid.lean");
    let cand_str = cand.to_str().unwrap().to_string();
    let spec = fixtures_dir().join("candidates/spec.txt");
    let spec_str = spec.to_str().unwrap().to_string();

    // Policy A: the candidate's import is allowed.
    let args_a = [
        "formalize-and-check",
        "--project",
        &proj,
        "--spec",
        &spec_str,
        "--candidate",
        &cand_str,
        "--allowed-import",
        "TrustedProject.Basic",
        "--trust",
        "trusted",
        "--cache-dir",
        &cache_dir,
        "--json",
    ];
    let (code_a, r_a) = run_cli(&args_a);
    assert_eq!(code_a, 0, "policy A run: {r_a}");
    let (_, r_a2) = run_cli(&args_a);
    assert_eq!(cache_status(&r_a2), "hit");

    // Policy B: a different allowed-import set. The cached pass under
    // policy A must not be served; the candidate is now rejected.
    let args_b = [
        "formalize-and-check",
        "--project",
        &proj,
        "--spec",
        &spec_str,
        "--candidate",
        &cand_str,
        "--allowed-import",
        "Other.Module",
        "--trust",
        "trusted",
        "--cache-dir",
        &cache_dir,
        "--json",
    ];
    let (code_b, r_b) = run_cli(&args_b);
    assert_ne!(
        cache_status(&r_b),
        "hit",
        "changed policy must invalidate the cache"
    );
    assert_eq!(code_b, 1, "policy B must reject the candidate: {r_b}");
    assert_eq!(r_b["status"], "failed");
}

#[test]
fn runs_without_cache_dir_are_unaffected() {
    require_lake!();
    let (_tmp, project) = stage("trusted_project");
    let proj = project.to_str().unwrap().to_string();
    let args = [
        "check-project",
        "--project",
        &proj,
        "--trust",
        "trusted",
        "--json",
    ];
    let (code, report) = run_cli(&args);
    assert_eq!(code, 0);
    assert_eq!(
        cache_status(&report),
        "none",
        "no cache field without --cache-dir"
    );
}

#[test]
fn cache_key_changes_for_reference_human_approval_and_criteria() {
    use leaner::cache::compute_key;
    use leaner::request::{Criterion, Mode, Request, Trust};

    let (_tmp, project) = stage("trusted_project");
    let base = Request {
        schema_version: 1,
        project,
        specification: Some("True is provable.".to_string()),
        criteria: Vec::new(),
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Trusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: Default::default(),
        output_dir: None,
        reference_statement: None,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    };
    let cand = "theorem t : True := by trivial\n";
    let k_base = compute_key(&base, Some(cand)).expect("base key");

    let mut with_ref = base.clone();
    with_ref.reference_statement = Some("theorem t : True := by sorry\n".to_string());
    let k_ref = compute_key(&with_ref, Some(cand)).expect("ref key");
    assert_ne!(
        k_base, k_ref,
        "adding a reference statement must invalidate the cache key"
    );

    let mut with_approval = base.clone();
    with_approval.human_approval = Some("reviewer=alice ticket=SEC-1".to_string());
    let k_approval = compute_key(&with_approval, Some(cand)).expect("approval key");
    assert_ne!(
        k_base, k_approval,
        "adding a human approval record must invalidate the cache key"
    );

    let mut with_criteria = base.clone();
    with_criteria.criteria = vec![Criterion {
        id: "c1".to_string(),
        text: "No sorry".to_string(),
    }];
    let k_criteria = compute_key(&with_criteria, Some(cand)).expect("criteria key");
    assert_ne!(
        k_base, k_criteria,
        "changing criteria must invalidate the cache key"
    );
}

#[test]
fn transient_and_sandbox_unavailable_verdicts_are_not_cached() {
    use leaner::cache::should_cache;
    use leaner::report::{Status, EXIT_SANDBOX_UNAVAILABLE};

    assert!(should_cache(Status::Verified, 0));
    assert!(should_cache(Status::FormallyVerified, 0));
    assert!(should_cache(Status::Failed, 1));
    assert!(should_cache(Status::Unsupported, 3));
    assert!(!should_cache(Status::Error, 4));
    assert!(!should_cache(Status::Unverified, 3));
    assert!(!should_cache(
        Status::Unsupported,
        EXIT_SANDBOX_UNAVAILABLE as u8
    ));
}
