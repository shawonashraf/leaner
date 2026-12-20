//! Model adapter interface. The model is only a proposer: it returns raw
//! response text, and the formalization loop parses the candidate envelope
//! as data. A malformed response is a failed attempt, not an infrastructure
//! error, and never evidence that a proof is correct.

use std::collections::VecDeque;
use std::path::Path;

use thiserror::Error;

use crate::request::Criterion;

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("model provider unavailable: {0}")]
    Unavailable(String),
    #[error("cannot read model script '{path}': {reason}")]
    ScriptRead { path: String, reason: String },
}

/// Everything the loop tells the model. Bounded by construction: the
/// caller caps criteria, imports, and feedback size before building this.
pub struct ModelContext<'a> {
    pub specification: &'a str,
    pub criteria: &'a [Criterion],
    pub allowed_imports: &'a [String],
    pub forbidden_constructs: &'a [String],
    /// Diagnostics and rejection reasons from earlier attempts, so the
    /// model does not repeat the same mistake.
    pub previous_diagnostics: &'a [String],
    pub attempt: u32,
}

pub trait ModelAdapter {
    /// Return the raw provider response text. Parsing the candidate
    /// envelope is the loop's job, so malformed responses are counted as
    /// failed attempts rather than infrastructure errors.
    fn propose(&mut self, context: &ModelContext) -> Result<String, ModelError>;
}

/// A deterministic scripted adapter for tests and demos. Each script entry
/// is one raw response; when the script is exhausted the adapter reports
/// itself unavailable, which the loop records as a model error.
pub struct FakeModel {
    script: VecDeque<String>,
    calls: u32,
}

impl FakeModel {
    pub fn new(script: Vec<String>) -> Self {
        FakeModel {
            script: script.into(),
            calls: 0,
        }
    }

    pub fn calls(&self) -> u32 {
        self.calls
    }

    /// Load a script from a JSON file containing an array. Each entry is
    /// serialized back to text and served as one raw model response, so
    /// entries can be envelope objects or deliberately malformed values.
    pub fn from_script_file(path: &Path) -> Result<Self, ModelError> {
        let text = std::fs::read_to_string(path).map_err(|e| ModelError::ScriptRead {
            path: path.to_string_lossy().into_owned(),
            reason: e.to_string(),
        })?;
        let values: Vec<serde_json::Value> =
            serde_json::from_str(&text).map_err(|e| ModelError::ScriptRead {
                path: path.to_string_lossy().into_owned(),
                reason: format!("script must be a JSON array: {e}"),
            })?;
        let script = values
            .iter()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .collect();
        Ok(FakeModel::new(script))
    }
}

impl ModelAdapter for FakeModel {
    fn propose(&mut self, _context: &ModelContext) -> Result<String, ModelError> {
        self.calls += 1;
        self.script
            .pop_front()
            .ok_or_else(|| ModelError::Unavailable("fake model script exhausted".to_string()))
    }
}
