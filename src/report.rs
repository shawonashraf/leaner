//! Report contract: the machine-readable verdict. Statuses are kept separate
//! per the brief: formal verification and semantic alignment are never
//! collapsed into one ambiguous boolean.

use serde::Serialize;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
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
    pub semantic_alignment: Option<String>,
}

impl Report {
    pub fn new(status: Status) -> Self {
        Report {
            schema_version: SCHEMA_VERSION,
            status,
            verification_level: None,
            verified_scope: None,
            reason: None,
            semantic_alignment: None,
        }
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("report serialization cannot fail")
    }
}
