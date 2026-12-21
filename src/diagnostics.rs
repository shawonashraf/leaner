//! Parsing of Lean's JSON diagnostics (`lean --json` emits one JSON object
//! per line on stdout). Raw lines are preserved alongside the normalized
//! fields so a report never loses the original evidence.
//!
//! Empirical format on Lean v4.37.1 (see docs/phase0-probes.md):
//!   {"severity":"error"|"warning"|"information", "kind":..., "data":...,
//!    "fileName":..., "pos":{"line":N,"column":M}, ...}

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Information,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub kind: String,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u64>,
    pub column: Option<u64>,
    /// The original JSON line, preserved verbatim.
    pub raw: String,
}

impl Diagnostic {
    /// `sorry` warnings must fail generated-code policy even when the
    /// process exit code is zero.
    pub fn is_sorry_warning(&self) -> bool {
        self.severity == Severity::Warning
            && (self.kind == "hasSorry"
                || self.message.contains("`sorry`")
                || self.message.contains("sorry"))
    }
}

#[derive(Debug, Deserialize)]
struct LeanMessage {
    severity: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    data: String,
    #[serde(rename = "fileName")]
    file_name: Option<String>,
    pos: Option<Pos>,
}

#[derive(Debug, Deserialize)]
struct Pos {
    line: u64,
    column: u64,
}

/// Parse every JSON line; malformed or non-JSON lines are skipped (they
/// remain available in the raw subprocess output recorded in the report).
pub fn parse_json_diagnostics(output: &str) -> Vec<Diagnostic> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let msg: LeanMessage = serde_json::from_str(trimmed).ok()?;
            let severity = match msg.severity.as_str() {
                "error" => Severity::Error,
                "warning" => Severity::Warning,
                _ => Severity::Information,
            };
            Some(Diagnostic {
                severity,
                kind: msg.kind,
                message: msg.data,
                file: msg.file_name,
                line: msg.pos.as_ref().map(|p| p.line),
                column: msg.pos.as_ref().map(|p| p.column),
                raw: trimmed.to_string(),
            })
        })
        .collect()
}
