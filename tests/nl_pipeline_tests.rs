//! TDD tests for the Natural Language Criteria -> Lean 4 -> Verification
//! pipeline: .env parsing, OpenAI-compatible model adapter, prompt context
//! construction, fenced JSON extraction, per-criterion coverage enforcement,
//! proposal provenance in reports, and untrusted sandboxed model repair.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

use leaner::formalize::formalize_and_check_with_code;
use leaner::model::{
    extract_json_object, parse_dotenv, FakeModel, HttpResponse, HttpTransport, ModelAdapter,
    ModelContext, ModelError, OpenAiAdapter, OpenAiConfig,
};
use leaner::report::Status;
use leaner::request::{Criterion, Limits, Mode, Request, Trust};
use leaner::runner::{CommandOutput, CommandSpec, Runner, RunnerError};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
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

// --- .env parsing ---------------------------------------------------------

#[test]
fn parse_dotenv_handles_quotes_comments_and_blank_lines() {
    let text = r#"
# comment line
LLM_BASE_URL="https://example.test/v1"
MODEL_NAME='mistral-5-nano'
LLM_API_KEY = sk-test-12345
export EXTRA_VAR=hello=world
"#;
    let map = parse_dotenv(text);
    assert_eq!(
        map.get("LLM_BASE_URL").map(String::as_str),
        Some("https://example.test/v1")
    );
    assert_eq!(
        map.get("MODEL_NAME").map(String::as_str),
        Some("mistral-5-nano")
    );
    assert_eq!(
        map.get("LLM_API_KEY").map(String::as_str),
        Some("sk-test-12345")
    );
    assert_eq!(
        map.get("EXTRA_VAR").map(String::as_str),
        Some("hello=world")
    );
}

// --- JSON envelope extraction from real LLM output ------------------------

#[test]
fn extract_json_object_strips_markdown_fences_and_preamble() {
    let fenced =
        "Here is the proof:\n```json\n{\"source\": \"theorem t : True := by trivial\"}\n```\n";
    let extracted = extract_json_object(fenced);
    let parsed: serde_json::Value = serde_json::from_str(&extracted).expect("valid JSON");
    assert_eq!(parsed["source"], "theorem t : True := by trivial");

    let plain = "{\"source\":\"theorem a : True := by trivial\"}";
    assert_eq!(extract_json_object(plain), plain);
}

// --- OpenAiAdapter unit tests (offline via mock HttpTransport) ------------

struct MockHttp {
    responses: Mutex<VecDeque<Result<HttpResponse, ModelError>>>,
    captured_bodies: Arc<Mutex<Vec<String>>>,
    captured_urls: Arc<Mutex<Vec<String>>>,
}

impl HttpTransport for MockHttp {
    fn post_json(
        &self,
        url: &str,
        _api_key: &str,
        body: &str,
        _timeout_seconds: u64,
    ) -> Result<HttpResponse, ModelError> {
        self.captured_urls.lock().unwrap().push(url.to_string());
        self.captured_bodies.lock().unwrap().push(body.to_string());
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(ModelError::Unavailable("no mock response".to_string())))
    }
}

#[test]
fn openai_adapter_builds_prompt_with_criteria_project_context_and_repair_feedback() {
    let captured_bodies = Arc::new(Mutex::new(Vec::new()));
    let captured_urls = Arc::new(Mutex::new(Vec::new()));
    let api_response = serde_json::json!({
        "choices": [{
            "message": {
                "content": "```json\n{\"source\": \"theorem c1 : True := by trivial\", \"formal_statement\": \"True\", \"criteria_map\": [{\"criterion_id\": \"C1\", \"declaration\": \"c1\"}]}\n```"
            }
        }]
    })
    .to_string();
    let http = MockHttp {
        responses: Mutex::new(VecDeque::from([Ok(HttpResponse {
            status: 200,
            body: api_response,
        })])),
        captured_bodies: captured_bodies.clone(),
        captured_urls: captured_urls.clone(),
    };
    let config = OpenAiConfig {
        base_url: "https://llm.local/v1/".to_string(),
        model: "mistral-5-nano".to_string(),
        api_key: "sk-secret".to_string(),
        timeout_seconds: 60,
    };
    let mut adapter = OpenAiAdapter::with_transport(config, Box::new(http));

    let criteria = vec![Criterion {
        id: "C1".to_string(),
        text: "True is provable.".to_string(),
    }];
    let modules = vec![(
        "TrustedProject.Basic".to_string(),
        "def helper : Nat := 42".to_string(),
    )];
    let prev_diags = vec!["attempt 1 rejected: unknown identifier".to_string()];
    let ctx = ModelContext {
        specification: "Prove True.",
        criteria: &criteria,
        allowed_imports: &["TrustedProject.Basic".to_string()],
        forbidden_constructs: &["sorry".to_string()],
        required_declarations: &["c1".to_string()],
        project_toolchain: "leanprover/lean4:v4.37.1",
        project_modules: &modules,
        previous_source: Some("theorem c1 : True := by exact bad"),
        previous_diagnostics: &prev_diags,
        attempt: 2,
    };

    let raw = adapter.propose(&ctx).expect("adapter succeeds");
    let env: serde_json::Value = serde_json::from_str(&raw).expect("extracted JSON");
    assert_eq!(env["source"], "theorem c1 : True := by trivial");

    let urls = captured_urls.lock().unwrap();
    assert_eq!(urls[0], "https://llm.local/v1/chat/completions");

    let bodies = captured_bodies.lock().unwrap();
    let req_json: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(req_json["model"], "mistral-5-nano");
    let user_msg = req_json["messages"][1]["content"].as_str().unwrap();
    assert!(user_msg.contains("C1"), "prompt must include criterion ID");
    assert!(
        user_msg.contains("def helper : Nat := 42"),
        "prompt must include project module context"
    );
    assert!(
        user_msg.contains("unknown identifier"),
        "prompt must include previous diagnostics"
    );
    assert!(
        user_msg.contains("exact bad"),
        "prompt must include previous source on retry"
    );
}

#[test]
fn openai_adapter_reports_http_errors_without_leaking_api_key() {
    let http = MockHttp {
        responses: Mutex::new(VecDeque::from([Ok(HttpResponse {
            status: 401,
            body: "unauthorized".to_string(),
        })])),
        captured_bodies: Arc::new(Mutex::new(Vec::new())),
        captured_urls: Arc::new(Mutex::new(Vec::new())),
    };
    let config = OpenAiConfig {
        base_url: "https://llm.local/v1".to_string(),
        model: "mistral-5-nano".to_string(),
        api_key: "sk-super-secret-key".to_string(),
        timeout_seconds: 30,
    };
    let mut adapter = OpenAiAdapter::with_transport(config, Box::new(http));
    let ctx = ModelContext {
        specification: "Prove True.",
        criteria: &[],
        allowed_imports: &[],
        forbidden_constructs: &[],
        required_declarations: &[],
        project_toolchain: "leanprover/lean4:v4.37.1",
        project_modules: &[],
        previous_source: None,
        previous_diagnostics: &[],
        attempt: 1,
    };
    let err = adapter.propose(&ctx).expect_err("401 must error");
    let msg = err.to_string();
    assert!(msg.contains("401"), "unexpected: {msg}");
    assert!(
        !msg.contains("sk-super-secret-key"),
        "error message must never leak api key"
    );
}

// --- Per-criterion coverage & proposal provenance -------------------------

struct MockLeanRunner;
impl Runner for MockLeanRunner {
    fn run(&self, spec: &CommandSpec, _limits: &Limits) -> Result<CommandOutput, RunnerError> {
        let stdout = if spec.args.first().map(|s| s.as_str()) == Some("build") {
            String::new()
        } else {
            // lake env lean --json <candidate>
            let line1 = serde_json::json!({
                "severity": "information",
                "kind": "[anonymous]",
                "data": "'LeanVerifyCandidate.thm_c1' does not depend on any axioms"
            });
            let line2 = serde_json::json!({
                "severity": "information",
                "kind": "[anonymous]",
                "data": "'LeanVerifyCandidate.thm_c2' depends on axioms: [propext]"
            });
            format!("{line1}\n{line2}\n")
        };
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout_bytes: stdout.len() as u64,
            stdout,
            stderr: String::new(),
            stderr_bytes: 0,
            duration: Duration::from_millis(1),
            timed_out: false,
            output_truncated: false,
        })
    }
}

#[test]
fn criteria_coverage_is_enforced_and_recorded_in_proposal_report() {
    let (_tmp, project) = stage("trusted_project");
    let request = Request {
        schema_version: 1,
        project,
        specification: Some("Prove two basic properties.".to_string()),
        criteria: vec![
            Criterion {
                id: "C1".to_string(),
                text: "True holds.".to_string(),
            },
            Criterion {
                id: "C2".to_string(),
                text: "1 + 1 = 2.".to_string(),
            },
        ],
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Trusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: Limits {
            timeout_seconds: 60,
            max_attempts: 3,
            max_output_bytes: 1024 * 1024,
        },
        output_dir: None,
        reference_statement: None,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    };

    // Attempt 1 omits C2 from criteria_map -> must be rejected and retried!
    let attempt1 = serde_json::json!({
        "source": "theorem thm_c1 : True := by trivial\n",
        "formal_statement": "True",
        "criteria_map": [
            { "criterion_id": "C1", "declaration": "thm_c1", "notes": "proves True" }
        ]
    })
    .to_string();

    // Attempt 2 maps both C1 and C2 to declared theorems -> must pass and record coverage!
    let attempt2 = serde_json::json!({
        "source": "theorem thm_c1 : True := by trivial\ntheorem thm_c2 : 1 + 1 = 2 := by rfl\n",
        "formal_statement": "True and 1 + 1 = 2",
        "assumptions": ["standard Lean kernel"],
        "criteria_map": [
            { "criterion_id": "C1", "declaration": "thm_c1", "notes": "proves True" },
            { "criterion_id": "C2", "declaration": "thm_c2", "notes": "proves 1 + 1 = 2" }
        ]
    })
    .to_string();

    let mut model = FakeModel::new(vec![attempt1, attempt2]);
    let (report, code) = formalize_and_check_with_code(&request, &mut model, &MockLeanRunner);
    assert_eq!(code, 0, "report: {report:?}");
    assert_eq!(report.status, Status::FormallyVerified);
    assert_eq!(report.attempts.len(), 2);
    assert!(
        report.attempts[0].reason.contains("C2"),
        "attempt 1 failure must name missing criterion C2: {:?}",
        report.attempts[0]
    );
    let proposal = report
        .proposal
        .expect("proposal provenance must be recorded");
    assert_eq!(
        proposal.formal_statement.as_deref(),
        Some("True and 1 + 1 = 2")
    );
    assert_eq!(proposal.assumptions, vec!["standard Lean kernel"]);
    assert_eq!(proposal.criteria_coverage.len(), 2);
    assert_eq!(proposal.criteria_coverage[0].criterion_id, "C1");
    assert_eq!(proposal.criteria_coverage[0].declaration, "thm_c1");
    assert!(proposal.criteria_coverage[0].verified_by_lean);
    assert_eq!(proposal.criteria_coverage[1].criterion_id, "C2");
    assert_eq!(proposal.criteria_coverage[1].declaration, "thm_c2");
    assert_eq!(proposal.criteria_coverage[1].axioms, vec!["propext"]);
}

// --- Untrusted sandboxed model-driven repair loop -------------------------

#[test]
fn untrusted_model_loop_rejects_missing_manifest_without_running_host() {
    let (_tmp, project) = stage("trusted_project");
    std::fs::remove_file(project.join("lake-manifest.json")).unwrap();
    let request = Request {
        schema_version: 1,
        project,
        specification: Some("True holds.".to_string()),
        criteria: Vec::new(),
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Untrusted,
        allowed_imports: Vec::new(),
        forbidden_constructs: Vec::new(),
        limits: Limits {
            timeout_seconds: 60,
            max_attempts: 2,
            max_output_bytes: 1024 * 1024,
        },
        output_dir: None,
        reference_statement: None,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    };
    let env = serde_json::json!({
        "source": "theorem ok : True := by trivial\n"
    })
    .to_string();
    let mut model = FakeModel::new(vec![env]);
    let (report, code) = formalize_and_check_with_code(&request, &mut model, &MockLeanRunner);
    assert_eq!(code, 3, "missing manifest must exit 3: {report:?}");
    assert_eq!(report.status, Status::Unsupported);
    // Stops immediately (terminal) after attempt 1 instead of looping wastefully.
    assert_eq!(report.attempts.len(), 1);
}

#[test]
fn untrusted_model_repair_loop_succeeds_sandboxed_with_criteria() {
    use leaner::runner::ProcessRunner;

    let path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let has_lake = [path.as_str(), &format!("{home}/.elan/bin")]
        .iter()
        .any(|p| {
            p.split(':')
                .any(|dir| Path::new(dir).join("lake").is_file())
        });
    let has_bwrap = std::process::Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "/bin/true"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !has_lake || !has_bwrap {
        eprintln!("SKIP: lake or bwrap unavailable");
        return;
    }

    let (_tmp, project) = stage("trusted_project");
    let request = Request {
        schema_version: 1,
        project: project.clone(),
        specification: Some("Prove basic arithmetic identity.".to_string()),
        criteria: vec![Criterion {
            id: "C1".to_string(),
            text: "1 + 1 = 2".to_string(),
        }],
        mode: Mode::FormalizeAndCheck,
        trust: Trust::Untrusted,
        allowed_imports: vec!["TrustedProject.Basic".to_string()],
        forbidden_constructs: Vec::new(),
        limits: Limits {
            timeout_seconds: 120,
            max_attempts: 3,
            max_output_bytes: 10 * 1024 * 1024,
        },
        output_dir: None,
        reference_statement: None,
        human_approval: None,
        allowed_axioms: None,
        required_declarations: Vec::new(),
        cache_dir: None,
    };

    // Attempt 1 fails denylist (sorry); attempt 2 succeeds inside bwrap!
    let bad = serde_json::json!({
        "source": "import TrustedProject.Basic\n\ntheorem add_one_one : 1 + 1 = 2 := by\n  sorry\n",
        "criteria_map": [{ "criterion_id": "C1", "declaration": "add_one_one" }]
    })
    .to_string();
    let good = serde_json::json!({
        "source": "import TrustedProject.Basic\n\ntheorem add_one_one : 1 + 1 = 2 := by\n  rfl\n",
        "formal_statement": "1 + 1 = 2",
        "criteria_map": [{ "criterion_id": "C1", "declaration": "add_one_one", "notes": "by rfl" }]
    })
    .to_string();

    let mut model = FakeModel::new(vec![bad, good]);
    let (report, code) = formalize_and_check_with_code(&request, &mut model, &ProcessRunner);
    assert_eq!(code, 0, "report: {report:?}");
    assert_eq!(report.status, Status::FormallyVerified);
    assert_eq!(
        report.verified_scope.as_deref(),
        Some("sandboxed_formal_only")
    );
    assert_eq!(report.attempts.len(), 2);
    assert!(!project.join(".lake").exists(), "caller project untouched");
    let proposal = report.proposal.expect("proposal recorded");
    assert_eq!(proposal.criteria_coverage.len(), 1);
    assert!(proposal.criteria_coverage[0].verified_by_lean);
}
