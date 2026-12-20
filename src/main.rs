//! Entry point. Exit codes are stable for automation:
//! 0 verified/formally_verified, 1 formal check failed, 2 invalid input,
//! 3 ambiguous/unsupported/unverified, 4 infrastructure error,
//! 5 required sandbox unavailable.

use std::process::ExitCode;

use clap::Parser;
use lean_verify::cli::{Cli, Commands};
use lean_verify::report::{Report, Status, EXIT_SANDBOX_UNAVAILABLE};
use lean_verify::request::{self, Mode, Request, Trust};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => ExitCode::from(code as u8),
        Err(code) => ExitCode::from(code as u8),
    }
}

fn run(cli: Cli) -> Result<u8, u8> {
    let (request, json) = build_request(&cli).map_err(|err| {
        eprintln!("error: {err}");
        2u8
    })?;

    if let Err(err) = request.validate() {
        eprintln!("error: {err}");
        return Err(2);
    }

    // Phase 1 delivers CLI and request validation only. No project code is
    // executed yet; every valid request is refused with an honest status
    // until the runner (Phase 2) and sandbox (Phase 4) exist.
    let report = match request.trust {
        Trust::Trusted => Report::new(Status::Unsupported)
            .with_reason("trusted runner is not yet implemented; no project code was executed"),
        Trust::Untrusted | Trust::Auto => Report::new(Status::Unsupported).with_reason(
            "no validated sandbox is available; refusing to run untrusted code on the host",
        ),
    };
    let code = if matches!(request.trust, Trust::Trusted) {
        report.status.exit_code()
    } else {
        EXIT_SANDBOX_UNAVAILABLE
    };

    emit(&report, json);
    Ok(code as u8)
}

fn build_request(cli: &Cli) -> Result<(Request, bool), String> {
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
        )),
        Commands::FormalizeAndCheck {
            project,
            spec,
            criteria,
            model: _model,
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
            Ok((
                Request {
                    schema_version: request::SCHEMA_VERSION,
                    project: project.clone(),
                    specification: Some(specification),
                    criteria,
                    mode: Mode::FormalizeAndCheck,
                    trust: (*trust).into(),
                    allowed_imports: Vec::new(),
                    forbidden_constructs: Vec::new(),
                    limits: Default::default(),
                    output_dir: output_dir.clone(),
                },
                *json,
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
    }
}
