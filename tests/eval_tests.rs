//! Evaluation dataset run (PLAN.md Phase 6 acceptance and 9.5 metrics).
//! Runs every dataset task through the real pipeline and reports compile
//! rate, proof rate, semantic alignment rate, end-to-end rate, false
//! accept rate, timeout rate, and infrastructure error rate SEPARATELY —
//! never a single "accuracy" number.

use std::path::{Path, PathBuf};
use tempfile::TempDir;

use leaner::formalize::formalize_and_check;
use leaner::model::FakeModel;
use leaner::report::Status;
use leaner::request::{Mode, Request, Trust};
use leaner::runner::ProcessRunner;

#[derive(serde::Deserialize)]
struct Dataset {
    tasks: Vec<Task>,
}

#[derive(serde::Deserialize)]
struct Task {
    id: String,
    project: String,
    #[allow(dead_code)]
    spec: String,
    reference: Option<String>,
    candidate: String,
    expect: Expect,
}

#[derive(serde::Deserialize)]
struct Expect {
    compile: bool,
    formal: bool,
    semantic: String,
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

fn make_request(project: &Path, spec: &str, reference: Option<String>) -> Request {
    Request {
        schema_version: 1,
        project: project.to_path_buf(),
        specification: Some(spec.to_string()),
        criteria: Vec::new(),
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Trusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: leaner::request::Limits {
            timeout_seconds: 120,
            max_attempts: 1,
            max_output_bytes: 10 * 1024 * 1024,
        },
        output_dir: None,
        reference_statement: reference,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    }
}

#[test]
fn evaluation_dataset_metrics() {
    if !lake_available() || !bwrap_available() {
        eprintln!("SKIP: lake or a working bwrap not available on this machine");
        return;
    }

    let dataset_text = std::fs::read_to_string(fixtures_dir().join("eval/dataset.json")).unwrap();
    let dataset: Dataset = serde_json::from_str(&dataset_text).unwrap();
    assert!(!dataset.tasks.is_empty(), "dataset must not be empty");

    let total = dataset.tasks.len() as f64;
    let mut compiled = 0usize;
    let mut proved = 0usize;
    let mut with_reference = 0usize;
    let mut semantically_aligned = 0usize;
    let mut end_to_end = 0usize;
    let mut negative = 0usize;
    let mut false_accepts = 0usize;
    let mut timeouts = 0usize;
    let mut infra_errors = 0usize;

    for task in &dataset.tasks {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("proj");
        copy_dir(&fixtures_dir().join(&task.project), &project);

        let reference = task
            .reference
            .as_ref()
            .map(|rel| std::fs::read_to_string(fixtures_dir().join(rel)).unwrap());
        if reference.is_some() {
            with_reference += 1;
        }
        let candidate_source =
            std::fs::read_to_string(fixtures_dir().join(&task.candidate)).unwrap();

        let request = make_request(&project, &task.spec, reference);
        let envelope = serde_json::json!({ "source": candidate_source }).to_string();
        let mut model = FakeModel::new(vec![envelope]);
        let report = formalize_and_check(&request, &mut model, &ProcessRunner);

        // --- actual labels ---
        let compile_passed = report
            .checks
            .as_ref()
            .and_then(|c| c.lean_acceptance.as_deref())
            == Some("passed");
        let formal_passed = matches!(report.status, Status::FormallyVerified | Status::Verified);
        let semantic = report
            .semantic_alignment
            .as_deref()
            .unwrap_or("not_checked");

        if compile_passed {
            compiled += 1;
        }
        if formal_passed {
            proved += 1;
        }
        if semantic == "approved_by_reference" || semantic == "approved_by_human" {
            semantically_aligned += 1;
        }
        if report.status == Status::Verified {
            end_to_end += 1;
        }
        if report.status == Status::Unverified {
            timeouts += 1;
        }
        if report.status == Status::Error {
            infra_errors += 1;
        }

        // --- expected labels (dataset correctness + false-accept guard) ---
        let is_negative = !task.expect.formal || task.expect.semantic != "approved_by_reference";
        if is_negative {
            negative += 1;
        }
        let mut task_false_accept = false;
        if compile_passed != task.expect.compile {
            eprintln!(
                "task {}: compile label mismatch (expected {}, got {})",
                task.id, task.expect.compile, compile_passed
            );
            task_false_accept = true;
        }
        if formal_passed != task.expect.formal {
            eprintln!(
                "task {}: formal label mismatch (expected {}, got {}; status {:?})",
                task.id, task.expect.formal, formal_passed, report.status
            );
            task_false_accept = true;
        }
        if semantic != task.expect.semantic {
            eprintln!(
                "task {}: semantic label mismatch (expected {}, got {})",
                task.id, task.expect.semantic, semantic
            );
            task_false_accept = true;
        }
        // A negative task that was accepted anyway is a false accept.
        if is_negative && formal_passed && task.expect.semantic == "approved_by_reference" {
            task_false_accept = true;
        }
        if is_negative
            && semantic == "approved_by_reference"
            && task.expect.semantic != "approved_by_reference"
        {
            task_false_accept = true;
        }
        if task_false_accept {
            false_accepts += 1;
        }

        eprintln!(
            "task {}: compile={} formal={} semantic={} status={:?}",
            task.id, compile_passed, formal_passed, semantic, report.status
        );
    }

    // --- metrics, reported separately (PLAN 9.5) ---
    let compile_rate = compiled as f64 / total;
    let proof_rate = proved as f64 / total;
    let semantic_alignment_rate = if with_reference > 0 {
        semantically_aligned as f64 / with_reference as f64
    } else {
        0.0
    };
    let end_to_end_rate = end_to_end as f64 / total;
    let false_accept_rate = if negative > 0 {
        false_accepts as f64 / negative as f64
    } else {
        0.0
    };
    let timeout_rate = timeouts as f64 / total;
    let infrastructure_error_rate = infra_errors as f64 / total;

    eprintln!("=== evaluation metrics (n={}) ===", total as usize);
    eprintln!("compile_rate:              {:.3}", compile_rate);
    eprintln!("proof_rate:                {:.3}", proof_rate);
    eprintln!("semantic_alignment_rate:   {:.3}", semantic_alignment_rate);
    eprintln!("end_to_end_rate:           {:.3}", end_to_end_rate);
    eprintln!("false_accept_rate:         {:.3}", false_accept_rate);
    eprintln!("timeout_rate:              {:.3}", timeout_rate);
    eprintln!(
        "infrastructure_error_rate: {:.3}",
        infrastructure_error_rate
    );

    // Phase 6 acceptance: a candidate that compiles but weakens the
    // reference must not be reported as semantically aligned, and negative
    // fixtures drive the false accept rate toward zero.
    assert_eq!(
        false_accepts, 0,
        "negative fixtures must not be accepted (false_accept_rate must be 0)"
    );
    assert_eq!(timeouts, 0, "no task should time out in this dataset");
    assert_eq!(infra_errors, 0, "no task should hit infrastructure errors");
    assert!(
        compile_rate > 0.0 && proof_rate > 0.0,
        "dataset must exercise passes"
    );
    assert!(
        semantic_alignment_rate < 1.0,
        "the weakened-statement task must keep semantic alignment below 1"
    );
}
