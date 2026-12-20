//! Entry point. Exit codes are stable for automation:
//! 0 verified/formally_verified, 1 formal check failed, 2 invalid input,
//! 3 ambiguous/unsupported/unverified, 4 infrastructure error,
//! 5 required sandbox unavailable.

use std::process::ExitCode;

use clap::Parser;
use leaner::candidate::{check_candidate_untrusted, CandidateInput};
use leaner::check::check_project;
use leaner::cli::{Cli, Commands};
use leaner::formalize::{apply_human_approval, evaluate_attempt, formalize_and_check};
use leaner::report::{AttemptRecord, Report, Status};
use leaner::request::{self, Mode, Request, Trust};
use leaner::runner::ProcessRunner;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let code = run(cli);
    ExitCode::from(code)
}

fn run(cli: Cli) -> u8 {
    let (request, json, candidate, model_name, model_script) = match build_request(&cli) {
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

    let (report, code) = execute(&request, candidate, model_name, model_script);
    emit(&report, json);
    code
}

fn execute(
    request: &Request,
    candidate: Option<CandidateInput>,
    cli_model: Option<String>,
    cli_model_script: Option<std::path::PathBuf>,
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
                // Model-driven formalization loop. Only the fake adapter
                // exists in the MVP; a real HTTP provider would implement
                // the same ModelAdapter trait.
                let model_name = cli_model.as_deref().unwrap_or("fake");
                let mut model: Box<dyn leaner::model::ModelAdapter> = match model_name {
                    "fake" => {
                        let Some(script) = &cli_model_script else {
                            return (
                                Report::new(Status::Error).with_reason(
                                    "model 'fake' requires --model-script <file.json>",
                                ),
                                2,
                            );
                        };
                        match leaner::model::FakeModel::from_script_file(script) {
                            Ok(m) => Box::new(m),
                            Err(e) => {
                                return (Report::new(Status::Error).with_reason(e.to_string()), 2)
                            }
                        }
                    }
                    other => {
                        return (
                            Report::new(Status::Error)
                                .with_reason(format!("unknown model adapter '{other}'")),
                            2,
                        )
                    }
                };
                let report = formalize_and_check(request, model.as_mut(), &ProcessRunner);
                let code = report.status.exit_code();
                (report, code as u8)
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
                    let (report, code) =
                        check_candidate_untrusted(request, input, &ProcessRunner);
                    let report = apply_human_approval(request, report);
                    let code = if report.status.exit_code() != code as i32 {
                        report.status.exit_code() as u8
                    } else {
                        code
                    };
                    (report, code)
                }
                None => (
                    Report::new(Status::Unsupported).with_reason(
                        "untrusted model-driven formalization is not implemented; pass --candidate to check a file sandboxed",
                    ),
                    Status::Unsupported.exit_code() as u8,
                ),
            }
        }
    }
}

type BuiltRequest = (
    Request,
    bool,
    Option<CandidateInput>,
    Option<String>,
    Option<std::path::PathBuf>,
);

fn build_request(cli: &Cli) -> Result<BuiltRequest, String> {
    match &cli.command {
        Commands::CheckProject {
            project,
            trust,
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
            },
            *json,
            None,
            None,
            None,
        )),
        Commands::FormalizeAndCheck {
            project,
            spec,
            criteria,
            model,
            model_script,
            candidate,
            allowed_imports,
            reference,
            human_approval,
            trust,
            output_dir,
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
                    limits: Default::default(),
                    output_dir: output_dir.clone(),
                    reference_statement,
                    human_approval: human_approval.clone(),
                    allowed_axioms: None,
                    required_declarations: Vec::new(),
                },
                *json,
                candidate_input,
                Some(model.clone()),
                model_script.clone(),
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
