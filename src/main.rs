//! Entry point. Exit codes are stable for automation:
//! 0 verified/formally_verified, 1 formal check failed, 2 invalid input,
//! 3 ambiguous/unsupported/unverified, 4 infrastructure error,
//! 5 required sandbox unavailable.

use std::process::ExitCode;

use clap::Parser;
use leaner::cache::{compute_key, should_cache, CacheStore};
use leaner::candidate::{check_candidate_untrusted, CandidateInput};
use leaner::check::check_project;
use leaner::cli::{Cli, Commands};
use leaner::formalize::{apply_human_approval, evaluate_attempt, formalize_and_check_with_code};
use leaner::model::{FakeModel, ModelAdapter, OpenAiAdapter, OpenAiConfig};
use leaner::report::{AttemptRecord, Report, Status};
use leaner::request::{self, Limits, Mode, Request, Trust};
use leaner::runner::ProcessRunner;

struct ModelOptions {
    model_name: String,
    model_script: Option<std::path::PathBuf>,
    llm_base_url: Option<String>,
    env_file: Option<std::path::PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let code = run(cli);
    ExitCode::from(code)
}

fn run(cli: Cli) -> u8 {
    let (request, json, candidate, model_opts) = match build_request(&cli) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("error: {err}");
            return 2;
        }
    };

    if let Err(err) = request.validate() {
        eprintln!("error: {err}");
        return 2;
    }

    let (report, code) = execute(&request, candidate, model_opts);
    emit(&report, json);
    code
}

/// Cache wrapper (PLAN.md 6.6): deterministic direct runs (check-project,
/// direct --candidate) are served from / stored in the result cache when
/// --cache-dir is set. Model-driven runs are never cached.
fn execute(
    request: &Request,
    candidate: Option<CandidateInput>,
    model_opts: Option<ModelOptions>,
) -> (Report, u8) {
    let candidate_source = candidate.as_ref().map(|c| c.source.as_str());
    let key = match &request.cache_dir {
        Some(_) => compute_key(request, candidate_source),
        None => None,
    };
    let store = request.cache_dir.as_deref().map(CacheStore::new);

    if let (Some(store), Some(key)) = (&store, &key) {
        if let Some(mut report) = store.get(key) {
            report.cache_status = Some("hit".to_string());
            report.limitations.push(
                "served from the deterministic result cache; every key input (project, manifest, toolchain, candidate, specification, policy) is unchanged".to_string(),
            );
            let code = report.status.exit_code();
            return (report, code as u8);
        }
    }

    let (report, code) = execute_uncached(request, candidate, model_opts);

    if let (Some(store), Some(key)) = (&store, &key) {
        // Never cache transient outcomes (infrastructure errors, timeouts,
        // or missing sandbox capabilities); a later run may succeed.
        if should_cache(report.status, code) {
            let mut stored = report.clone();
            stored.cache_status = None;
            store.put(key, &stored);
        }
    }
    (report, code)
}

fn build_model_adapter(
    request: &Request,
    opts: Option<&ModelOptions>,
) -> Result<Box<dyn ModelAdapter>, (Box<Report>, u8)> {
    let model_name = opts.map(|o| o.model_name.as_str()).unwrap_or("fake");
    match model_name {
        "fake" => {
            let Some(script) = opts.and_then(|o| o.model_script.as_ref()) else {
                return Err((
                    Box::new(Report::new(Status::Error)
                        .with_reason("model 'fake' requires --model-script <file.json> (or pass --model openai / --model <model-name>)")),
                    2,
                ));
            };
            match FakeModel::from_script_file(script) {
                Ok(m) => Ok(Box::new(m)),
                Err(e) => Err((
                    Box::new(Report::new(Status::Error).with_reason(e.to_string())),
                    2,
                )),
            }
        }
        other => {
            let config = OpenAiConfig::resolve(
                Some(other),
                opts.and_then(|o| o.llm_base_url.as_deref()),
                opts.and_then(|o| o.env_file.as_deref()),
                request.limits.timeout_seconds,
            )
            .map_err(|e| {
                (
                    Box::new(Report::new(Status::Error).with_reason(e.to_string())),
                    2,
                )
            })?;
            Ok(Box::new(OpenAiAdapter::new(config)))
        }
    }
}

fn execute_uncached(
    request: &Request,
    candidate: Option<CandidateInput>,
    model_opts: Option<ModelOptions>,
) -> (Report, u8) {
    match (request.mode, request.trust) {
        // Trusted mode is explicit caller approval to run project code on
        // the host. The runner still scrubs the environment and enforces
        // timeouts and output caps.
        (Mode::CheckProject, Trust::Trusted) => {
            let report = check_project(request, &ProcessRunner);
            let code = report.status.exit_code();
            (report, code as u8)
        }
        (Mode::FormalizeAndCheck, Trust::Trusted) => match candidate {
            Some(input) => {
                // Single direct attempt through the same per-attempt path
                // the model loop uses (reference check when configured).
                let source = input.source.clone();
                let mut report = evaluate_attempt(request, &source, input.attempt, &ProcessRunner);
                let result = match report.status {
                    Status::Verified => "verified",
                    Status::FormallyVerified => "formally_verified",
                    Status::Failed => "failed",
                    Status::Unverified => "unverified",
                    _ => "error",
                };
                report.attempts = vec![AttemptRecord {
                    attempt: input.attempt,
                    result: result.to_string(),
                    reason: report.reason.clone().unwrap_or_default(),
                    diagnostic_count: report.diagnostics.len(),
                }];
                let code = report.status.exit_code();
                (report, code as u8)
            }
            None => {
                let mut model = match build_model_adapter(request, model_opts.as_ref()) {
                    Ok(m) => m,
                    Err((r, code)) => return (*r, code),
                };
                formalize_and_check_with_code(request, model.as_mut(), &ProcessRunner)
            }
        },
        // Untrusted input never runs on the host.
        (Mode::CheckProject, Trust::Untrusted) | (Mode::CheckProject, Trust::Auto) => {
            leaner::sandbox::check_project_untrusted(request, &ProcessRunner)
        }
        (Mode::FormalizeAndCheck, Trust::Untrusted) | (Mode::FormalizeAndCheck, Trust::Auto) => {
            // The reference check via lake comparator assumes a trusted
            // project configuration, so it is not offered here.
            if request.reference_statement.is_some() {
                return (
                    Report::new(Status::Unsupported).with_reason(
                        "the reference check via lake comparator assumes a trusted project configuration; it is not offered for untrusted projects",
                    ),
                    Status::Unsupported.exit_code() as u8,
                );
            }
            match candidate {
                Some(input) => {
                    let (report, code) = check_candidate_untrusted(request, input, &ProcessRunner);
                    let report = apply_human_approval(request, report);
                    let code = if report.status.exit_code() != code as i32 && code != 5 {
                        report.status.exit_code() as u8
                    } else {
                        code
                    };
                    (report, code)
                }
                None => {
                    let mut model = match build_model_adapter(request, model_opts.as_ref()) {
                        Ok(m) => m,
                        Err((r, code)) => return (*r, code),
                    };
                    formalize_and_check_with_code(request, model.as_mut(), &ProcessRunner)
                }
            }
        }
    }
}

type BuiltRequest = (Request, bool, Option<CandidateInput>, Option<ModelOptions>);

fn build_request(cli: &Cli) -> Result<BuiltRequest, String> {
    match &cli.command {
        Commands::CheckProject {
            project,
            trust,
            cache_dir,
            json,
        } => Ok((
            Request {
                schema_version: request::SCHEMA_VERSION,
                project: project.clone(),
                specification: None,
                criteria: Vec::new(),
                mode: Mode::CheckProject,
                trust: (*trust).into(),
                allowed_imports: Vec::new(),
                forbidden_constructs: Vec::new(),
                limits: Default::default(),
                output_dir: None,
                reference_statement: None,
                human_approval: None,
                allowed_axioms: None,
                required_declarations: Vec::new(),
                cache_dir: cache_dir.clone(),
            },
            *json,
            None,
            None,
        )),
        Commands::FormalizeAndCheck {
            project,
            spec,
            criteria,
            model,
            llm_base_url,
            env_file,
            max_attempts,
            model_script,
            candidate,
            allowed_imports,
            required_declarations,
            reference,
            human_approval,
            trust,
            output_dir,
            cache_dir,
            json,
        } => {
            let specification = request::load_specification(spec)
                .map_err(|e| format!("cannot read spec file {}: {e}", spec.display()))?;
            let criteria = match criteria {
                Some(path) => request::load_criteria(path)
                    .map_err(|e| format!("cannot read criteria file {}: {e}", path.display()))?,
                None => Vec::new(),
            };
            let reference_statement =
                match reference {
                    Some(path) => Some(std::fs::read_to_string(path).map_err(|e| {
                        format!("cannot read reference file {}: {e}", path.display())
                    })?),
                    None => None,
                };
            let candidate_input = match candidate {
                Some(path) => {
                    let source = std::fs::read_to_string(path).map_err(|e| {
                        format!("cannot read candidate file {}: {e}", path.display())
                    })?;
                    Some(CandidateInput {
                        source,
                        name: path.to_string_lossy().into_owned(),
                        attempt: 1,
                    })
                }
                None => None,
            };
            let mut limits = Limits::default();
            if let Some(n) = max_attempts {
                limits.max_attempts = *n;
            }
            Ok((
                Request {
                    schema_version: request::SCHEMA_VERSION,
                    project: project.clone(),
                    specification: Some(specification),
                    criteria,
                    mode: Mode::FormalizeAndCheck,
                    trust: (*trust).into(),
                    allowed_imports: allowed_imports.clone(),
                    forbidden_constructs: Vec::new(),
                    limits,
                    output_dir: output_dir.clone(),
                    reference_statement,
                    human_approval: human_approval.clone(),
                    allowed_axioms: None,
                    required_declarations: required_declarations.clone(),
                    cache_dir: cache_dir.clone(),
                },
                *json,
                candidate_input,
                Some(ModelOptions {
                    model_name: model.clone(),
                    model_script: model_script.clone(),
                    llm_base_url: llm_base_url.clone(),
                    env_file: env_file.clone(),
                }),
            ))
        }
    }
}

fn emit(report: &Report, json: bool) {
    if json {
        // Exactly one JSON object on stdout; progress stays on stderr.
        println!("{}", report.to_json());
    } else {
        eprintln!("status: {:?}", report.status);
        if let Some(reason) = &report.reason {
            eprintln!("reason: {reason}");
        }
        for limitation in &report.limitations {
            eprintln!("limitation: {limitation}");
        }
    }
}
