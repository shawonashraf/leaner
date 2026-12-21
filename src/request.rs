//! Request contract: versioned JSON input, validated before any subprocess
//! or model call. Nothing in this module executes project code; the project
//! layout is read purely as data.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const SCHEMA_VERSION: u32 = 1;

/// Hard bounds for caller-supplied limits. Suggested starting points from the
/// brief: 120 s per candidate invocation, 4 attempts, 10 MiB captured output.
pub const MAX_TIMEOUT_SECONDS: u64 = 3_600;
pub const MAX_ATTEMPTS: u32 = 10;
pub const MAX_OUTPUT_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum RequestError {
    #[error("unsupported schema_version {0}; expected {SCHEMA_VERSION}")]
    UnsupportedSchemaVersion(u32),
    #[error("project path '{0}' does not exist or is not a directory")]
    ProjectMissing(PathBuf),
    #[error("project '{0}' has no lean-toolchain file; the toolchain must be pinned")]
    MissingToolchain(PathBuf),
    #[error("project '{0}' has no lakefile.lean or lakefile.toml")]
    MissingLakefile(PathBuf),
    #[error("invalid limit: timeout_seconds must be between 1 and {MAX_TIMEOUT_SECONDS}, got {0}")]
    InvalidTimeout(u64),
    #[error("invalid limit: max_attempts must be between 1 and {MAX_ATTEMPTS}, got {0}")]
    InvalidMaxAttempts(u32),
    #[error("invalid limit: max_output_bytes must be between 1 and {MAX_OUTPUT_BYTES}, got {0}")]
    InvalidMaxOutputBytes(u64),
    #[error("mode formalize_and_check requires a non-empty specification")]
    MissingSpecification,
    #[error("mode check_project must not carry a specification; use formalize_and_check instead")]
    ContradictorySpecification,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid criteria file: {0}")]
    InvalidCriteria(String),
    #[error(
        "allowed_axioms must be non-empty when provided; omit the field for the strict default set"
    )]
    EmptyAllowedAxioms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    CheckProject,
    FormalizeAndCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    Trusted,
    /// Safe default: never run project or candidate code on the host.
    #[default]
    Untrusted,
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Criterion {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: u64,
}

const fn default_timeout() -> u64 {
    120
}
const fn default_max_attempts() -> u32 {
    4
}
const fn default_max_output_bytes() -> u64 {
    10 * 1024 * 1024
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            timeout_seconds: default_timeout(),
            max_attempts: default_max_attempts(),
            max_output_bytes: default_max_output_bytes(),
        }
    }
}

/// Canonical versioned request. Unknown fields are rejected so that a
/// typo like `"allow_host_execution": true` can never silently weaken policy.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub project: PathBuf,
    #[serde(default)]
    pub specification: Option<String>,
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    pub mode: Mode,
    #[serde(default)]
    pub trust: Trust,
    #[serde(default)]
    pub allowed_imports: Vec<String>,
    #[serde(default)]
    pub forbidden_constructs: Vec<String>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub output_dir: Option<PathBuf>,
    /// Trusted reference formal statements (challenge) for semantic
    /// alignment checking via `lake comparator`. Supplied by the caller,
    /// never by the model.
    #[serde(default)]
    pub reference_statement: Option<String>,
    /// Caller-asserted human approval record (e.g. "reviewer=alice
    /// ticket=SEC-123"). It is evidence of a human decision outside this
    /// program; a model-generated token must never be accepted here.
    #[serde(default)]
    pub human_approval: Option<String>,
    /// Optional caller-configured axiom policy. When absent, the strict
    /// default set (propext, Classical.choice, Quot.sound) applies. An
    /// explicitly empty list is rejected at validation: it would make every
    /// proof fail, which is a configuration error, not a policy.
    #[serde(default)]
    pub allowed_axioms: Option<Vec<String>>,
    /// Declaration names the candidate must declare. Missing names fail the
    /// candidate with the name recorded in the reason.
    #[serde(default)]
    pub required_declarations: Vec<String>,
    /// Optional directory for the deterministic result cache (PLAN.md 6.6).
    /// Without it, nothing is cached.
    #[serde(default)]
    pub cache_dir: Option<PathBuf>,
}

impl Request {
    /// Validate every field before any model call or subprocess starts.
    pub fn validate(&self) -> Result<(), RequestError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(RequestError::UnsupportedSchemaVersion(self.schema_version));
        }
        validate_project_layout(&self.project)?;
        if !(1..=MAX_TIMEOUT_SECONDS).contains(&self.limits.timeout_seconds) {
            return Err(RequestError::InvalidTimeout(self.limits.timeout_seconds));
        }
        if !(1..=MAX_ATTEMPTS).contains(&self.limits.max_attempts) {
            return Err(RequestError::InvalidMaxAttempts(self.limits.max_attempts));
        }
        if !(1..=MAX_OUTPUT_BYTES).contains(&self.limits.max_output_bytes) {
            return Err(RequestError::InvalidMaxOutputBytes(
                self.limits.max_output_bytes,
            ));
        }
        if let Some(axioms) = &self.allowed_axioms {
            if axioms.is_empty() {
                return Err(RequestError::EmptyAllowedAxioms);
            }
        }
        match self.mode {
            Mode::FormalizeAndCheck => match &self.specification {
                Some(spec) if !spec.trim().is_empty() => {}
                _ => return Err(RequestError::MissingSpecification),
            },
            Mode::CheckProject => {
                if self.specification.is_some() {
                    return Err(RequestError::ContradictorySpecification);
                }
            }
        }
        Ok(())
    }
}

/// Read the project layout as data only. No Lake configuration is evaluated.
pub fn validate_project_layout(project: &Path) -> Result<(), RequestError> {
    if !project.is_dir() {
        return Err(RequestError::ProjectMissing(project.to_path_buf()));
    }
    if !project.join("lean-toolchain").is_file() {
        return Err(RequestError::MissingToolchain(project.to_path_buf()));
    }
    if !project.join("lakefile.lean").is_file() && !project.join("lakefile.toml").is_file() {
        return Err(RequestError::MissingLakefile(project.to_path_buf()));
    }
    Ok(())
}

/// Load a natural-language specification from a text file.
pub fn load_specification(path: &Path) -> Result<String, RequestError> {
    Ok(std::fs::read_to_string(path)?)
}

/// Load criteria from a JSON file containing an array of criterion objects.
pub fn load_criteria(path: &Path) -> Result<Vec<Criterion>, RequestError> {
    let text = std::fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(|e| RequestError::InvalidCriteria(e.to_string()))
}
