//! Entry point. Exit codes are stable for automation:
//! 0 verified/formally_verified, 1 formal check failed, 2 invalid input,
//! 3 ambiguous/unsupported/unverified, 4 infrastructure error,
//! 5 required sandbox unavailable.

use std::process::ExitCode;

use clap::Parser;
use lean_verify::candidate::{check_candidate, CandidateInput};
use lean_verify::check::check_project;
use lean_verify::cli::{Cli, Commands};
use lean_verify::report::{Report, Status, EXIT_SANDBOX_UNAVAILABLE};
use lean_verify::request::{self, Mode, Request, Trust};
use lean_verify::runner::ProcessRunner;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let code = run(cli);
    ExitCode::from(code)
}

fn run(cli: Cli) -> u8 {
    let (request, json, candidate) = match build_request(&cli) {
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

    let (report, code) = execute(&request, candidate);
    emit(&report, json);
    code
}

fn execute(request: &Request, candidate: Option<CandidateInput>) -> (Report, u8) {
    match (request.mode, request.trust) {
        // Trusted mode is explicit caller approval to run project code on
        // the host. The runner still scrubs the environment and enforces
        // timeouts and output caps.
        (Mode::CheckProject, Trust::Trusted) => {
            let report = check_project(request, &ProcessRunner);
            let code = report.status.exit_code();
            (report, code as u8)
        }
        (Mode::FormalizeAndCheck, Trust::Trusted) => {
            match candidate {
                Some(input) => {
                    let report = check_candidate(request, input, &ProcessRunner);
                    let code = report.status.exit_code();
                    (report, code as u8)
                }
                // The model pipeline arrives in a later phase; refuse honestly.
                None => (
                    Report::new(Status::Unsupported).with_reason(
                        "no model adapter is configured yet; pass --candidate to check a file directly",
                    ),
                    Status::Unsupported.exit_code() as u8,
                ),
            }
        }
        // Untrusted input is never run on the host. No sandbox has been
        // validated yet, so the only honest answer is a refusal.
        (_, Trust::Untrusted) | (_, Trust::Auto) => (
            Report::new(Status::Unsupported).with_reason(
                "no validated sandbox is available; refusing to run untrusted code on the host",
            ),
            EXIT_SANDBOX_UNAVAILABLE as u8,
        ),
    }
}

type BuiltRequest = (Request, bool, Option<CandidateInput>);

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
            },
            *json,
            None,
        )),
        Commands::FormalizeAndCheck {
            project,
            spec,
            criteria,
            model: _model,
            candidate,
            allowed_imports,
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
                },
                *json,
                candidate_input,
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
