//! Report contract: the machine-readable verdict. Statuses are kept separate
//! per the brief: formal verification and semantic alignment are never
//! collapsed into one ambiguous boolean. Every subprocess is recorded with
//! its argument vector, exit code, duration, and output sizes so a result
//! can be reproduced.

use serde::{Deserialize, Serialize};

use crate::diagnostics::Diagnostic;
use crate::workspace::Workspace;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// All requested checks passed under the declared policy and scope.
    Verified,
    /// Lean accepted the declarations and the axiom audit passed, but
    /// semantic alignment was not approved or not requested.
    FormallyVerified,
    /// Lean rejected a candidate, the build failed, or the axiom audit failed.
    Failed,
    /// The specification does not determine a unique formalization.
    Ambiguous,
    /// Outside the implemented subset, or required isolation is unavailable.
    Unsupported,
    /// Infrastructure, model, configuration, or I/O failure.
    Error,
    /// Verification was not completed. Never a synonym for success.
    Unverified,
}

impl Status {
    /// Stable exit code per the brief's table.
    pub fn exit_code(self) -> i32 {
        match self {
            Status::Verified | Status::FormallyVerified => 0,
            Status::Failed => 1,
            Status::Ambiguous | Status::Unsupported | Status::Unverified => 3,
            Status::Error => 4,
        }
    }
}

/// Exit code 5: required sandbox or isolation was unavailable.
pub const EXIT_SANDBOX_UNAVAILABLE: i32 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub root: String,
    pub name: String,
    pub toolchain: String,
    pub lakefile: String,
    pub source_hash: String,
    pub modules: Vec<String>,
}

impl From<(&Workspace, String)> for ProjectInfo {
    fn from((ws, hash): (&Workspace, String)) -> Self {
        ProjectInfo {
            root: ws.root.to_string_lossy().into_owned(),
            name: ws.name.clone(),
            toolchain: ws.toolchain.clone(),
            lakefile: format!("{:?}", ws.lakefile).to_lowercase(),
            source_hash: hash,
            modules: ws.modules.iter().map(|m| m.name.clone()).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubprocessRecord {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u128,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub timed_out: bool,
    pub output_truncated: bool,
    /// Raw output preserved when it is evidence in itself (e.g. the
    /// sandboxed `lake check` run); already-capped by the runner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_stdout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_stderr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TheoremAxioms {
    pub theorem: String,
    pub axioms: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxiomAudit {
    pub result: String,
    pub allowed: Vec<String>,
    pub observed: Vec<TheoremAxioms>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedInfo {
    pub path: String,
    pub sha256: String,
    pub attempt: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Checks {
    pub project_build: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lean_acceptance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axiom_audit: Option<AxiomAudit>,
    pub error_count: usize,
    pub warning_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub attempt: u32,
    pub result: String,
    pub reason: String,
    pub diagnostic_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailedStep {
    pub step: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceCheckReport {
    pub judgement: String,
    pub sandboxed: bool,
    pub theorem_names: Vec<String>,
    pub permitted_axioms: Vec<String>,
    pub failed_steps: Vec<FailedStep>,
    pub challenge_sha256: String,
    pub solution_sha256: String,
    pub config_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitsInfo {
    pub timeout_seconds: u64,
    pub max_attempts: u32,
    pub max_output_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CriterionCoverage {
    pub criterion_id: String,
    pub criterion_text: String,
    pub declaration: String,
    pub verified_by_lean: bool,
    #[serde(default)]
    pub axioms: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formal_statement: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria_coverage: Vec<CriterionCoverage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated: Option<GeneratedInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ProposalInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_alignment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_check: Option<ReferenceCheckReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_approval: Option<String>,
    /// Hash of the exact specification text, when one was supplied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub specification_hash: Option<String>,
    /// Echo of the request limits, so the report is self-describing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<LimitsInfo>,
    /// "hit" when the verdict was served from the deterministic result
    /// cache; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_status: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub subprocesses: Vec<SubprocessRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub attempts: Vec<AttemptRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub limitations: Vec<String>,
}

impl Report {
    pub fn new(status: Status) -> Self {
        Report {
            schema_version: SCHEMA_VERSION,
            status,
            verification_level: None,
            verified_scope: None,
            reason: None,
            project: None,
            generated: None,
            proposal: None,
            checks: None,
            semantic_alignment: None,
            reference_check: None,
            human_approval: None,
            specification_hash: None,
            limits: None,
            cache_status: None,
            diagnostics: Vec::new(),
            subprocesses: Vec::new(),
            attempts: Vec::new(),
            limitations: Vec::new(),
        }
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Stamp report provenance that comes from the request itself:
    /// the specification hash and the limits echo (PLAN.md section 4.2).
    pub fn stamp_request_context(&mut self, request: &crate::request::Request) {
        if let Some(spec) = &request.specification {
            self.specification_hash = Some(crate::hash::sha256_hex(spec.as_bytes()));
        }
        self.limits = Some(LimitsInfo {
            timeout_seconds: request.limits.timeout_seconds,
            max_attempts: request.limits.max_attempts,
            max_output_bytes: request.limits.max_output_bytes,
        });
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("report serialization cannot fail")
    }
}
