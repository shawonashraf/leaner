//! Strict generated-code policy and proof auditing.
//!
//! Two independent layers, per the brief:
//! 1. A denylist scan of the candidate source (defense in depth, applied
//!    before anything is executed).
//! 2. An axiom audit driven by `#print axioms` commands that the runner —
//!    never the model — appends to the candidate module. Unknown axioms are
//!    never accepted silently.

use serde::Serialize;
use thiserror::Error;

use crate::diagnostics::{Diagnostic, Severity};

/// Standard axioms allowed by default for newly generated proofs.
pub const DEFAULT_ALLOWED_AXIOMS: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];

/// Strict denylist for generated source. Single tokens are matched on word
/// boundaries; constructs containing a space or dot are matched as
/// substrings. The scan is fail-closed: a false positive rejects the
/// candidate, which is the safe direction.
pub const DEFAULT_FORBIDDEN_CONSTRUCTS: [&str; 15] = [
    "sorry",
    "admit",
    "axiom",
    "native_decide",
    "decide +native",
    "bv_decide",
    "run_tac",
    "initialize",
    "unsafe",
    "partial",
    "extern",
    "implemented_by",
    "debug.skipKernelTC",
    "trustEvalAsAxioms",
    "skipKernelTC",
];

/// Namespace owned by the runner. Candidate declarations are wrapped in it
/// so they cannot collide with project declarations, and the audit commands
/// reference the fully qualified names.
pub const CANDIDATE_NAMESPACE: &str = "LeanVerifyCandidate";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenylistHit {
    pub construct: String,
    pub line: usize,
}

/// Scan candidate source for forbidden constructs. Runs before any
/// subprocess so known-bad code is never executed.
pub fn scan_denylist(source: &str, forbidden: &[String]) -> Vec<DenylistHit> {
    let mut hits = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let tokens: Vec<&str> = line
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '\''))
            .filter(|t| !t.is_empty())
            .collect();
        for construct in forbidden {
            let is_substring_style = construct.contains(' ') || construct.contains('.');
            let matched = if is_substring_style {
                line.contains(construct.as_str())
            } else {
                tokens.contains(&construct.as_str())
            };
            if matched {
                hits.push(DenylistHit {
                    construct: construct.clone(),
                    line: index + 1,
                });
            }
        }
    }
    hits
}

/// Extract declared theorem/lemma names syntactically. Conservative and
/// fail-closed: anything ambiguous results in a rejected candidate later,
/// because every extracted name must produce an axiom report.
pub fn extract_declaration_names(source: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("--") {
            continue;
        }
        for keyword in ["theorem ", "lemma "] {
            if let Some(rest) = trimmed.strip_prefix(keyword) {
                let name: String = rest
                    .chars()
                    .take_while(|c| {
                        c.is_ascii_alphanumeric() || *c == '_' || *c == '\'' || *c == '.'
                    })
                    .collect();
                if !name.is_empty() {
                    names.push(name);
                }
                break;
            }
        }
    }
    names
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AxiomReport {
    pub theorem: String,
    pub axioms: Vec<String>,
}

/// Parse the core `#print axioms` message pattern out of any string that
/// contains it. Handles both Lean's JSON `data` field and the text form
/// printed during `lake check` builds:
///   'Name' does not depend on any axioms
///   'Name' depends on axioms: [propext, Classical.choice]
fn parse_axiom_message(text: &str) -> Option<AxiomReport> {
    let start = text.find('\'')?;
    let rest = &text[start + 1..];
    let no_axioms_marker = "' does not depend on any axioms";
    let list_marker = "' depends on axioms: [";
    if let Some(end) = rest.find(no_axioms_marker) {
        let name = &rest[..end];
        Some(AxiomReport {
            theorem: name.to_string(),
            axioms: Vec::new(),
        })
    } else if let Some(end) = rest.find(list_marker) {
        let name = &rest[..end];
        let after_bracket = &rest[end + list_marker.len()..];
        let list = match after_bracket.find(']') {
            Some(close) => &after_bracket[..close],
            None => after_bracket,
        };
        let axioms = list
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Some(AxiomReport {
            theorem: name.to_string(),
            axioms,
        })
    } else {
        None
    }
}

/// Parse `#print axioms` information messages out of Lean's JSON
/// diagnostics. Observed formats on Lean v4.37.1:
///   'Name' does not depend on any axioms
///   'Name' depends on axioms: [propext, Classical.choice]
pub fn parse_axiom_reports(diagnostics: &[Diagnostic]) -> Vec<AxiomReport> {
    diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Information)
        .filter_map(|d| parse_axiom_message(d.message.trim()))
        .collect()
}

/// Parse axiom reports from the text `info:` lines that `lake check`
/// surfaces during a sandboxed build, e.g.:
///   info: TrustedProject/LeanVerifyCandidate.lean:12:0: 'LeanVerifyCandidate.cand_thm' depends on axioms: [propext]
pub fn parse_info_axiom_lines(output: &str) -> Vec<AxiomReport> {
    output
        .lines()
        .filter(|line| {
            line.contains("depends on axioms") || line.contains("does not depend on any axioms")
        })
        .filter_map(parse_axiom_message)
        .collect()
}

#[derive(Debug, Error)]
#[error("axiom audit failed for '{theorem}': {reason}")]
pub struct AxiomViolation {
    pub theorem: String,
    pub axiom: String,
    pub reason: String,
}

/// Compare observed axioms against the allowed set. `sorryAx` means an
/// incomplete proof; native-evaluation axioms enlarge the trusted computing
/// base; anything outside the allowed set is rejected, never ignored.
pub fn check_axiom_policy(
    reports: &[AxiomReport],
    allowed: &[String],
) -> Result<(), AxiomViolation> {
    for report in reports {
        for axiom in &report.axioms {
            if allowed.iter().any(|a| a == axiom) {
                continue;
            }
            let reason = if axiom == "sorryAx" {
                "incomplete proof: sorryAx is forbidden".to_string()
            } else if axiom.contains("_native") || axiom.contains("native_decide") {
                "native evaluation axiom is forbidden in strict mode".to_string()
            } else {
                format!("axiom '{axiom}' is not in the allowed set")
            };
            return Err(AxiomViolation {
                theorem: report.theorem.clone(),
                axiom: axiom.clone(),
                reason,
            });
        }
    }
    Ok(())
}

/// Check that every required declaration name is declared by the candidate.
/// Returns the first missing name, so the reason can name it exactly.
pub fn first_missing_required_declaration(source: &str, required: &[String]) -> Option<String> {
    let declared = extract_declaration_names(source);
    required
        .iter()
        .find(|name| !declared.iter().any(|d| d == *name))
        .cloned()
}

#[derive(Debug, Error)]
pub enum CandidateError {
    #[error("candidate declares no theorem or lemma; there is nothing to audit")]
    NoDeclarations,
    #[error("candidate import '{0}' is not in the allowed imports set")]
    ImportNotAllowed(String),
}

/// Enforce `allowed_imports` on candidate source (when non-empty). Used by
/// both audit-module construction and the reference comparator flow.
pub fn check_allowed_imports(
    candidate_source: &str,
    allowed_imports: &[String],
) -> Result<(), CandidateError> {
    if allowed_imports.is_empty() {
        return Ok(());
    }
    for line in candidate_source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("import ") {
            let module = rest.trim();
            if !allowed_imports.iter().any(|a| a == module) {
                return Err(CandidateError::ImportNotAllowed(module.to_string()));
            }
        }
    }
    Ok(())
}

/// Build the module the runner actually sends to Lean: the candidate's
/// imports stay at the top level, its declarations are wrapped in the
/// runner-owned namespace, and the runner appends one `#print axioms`
/// command per declared theorem. The model never controls the audit
/// commands.
pub fn build_audit_module(
    candidate_source: &str,
    allowed_imports: &[String],
) -> Result<String, CandidateError> {
    check_allowed_imports(candidate_source, allowed_imports)?;
    let mut imports: Vec<String> = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    for line in candidate_source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("import ") {
            let module = rest.trim();
            imports.push(format!("import {module}"));
        } else {
            body.push(line);
        }
    }

    let names = extract_declaration_names(candidate_source);
    if names.is_empty() {
        return Err(CandidateError::NoDeclarations);
    }

    let mut out = String::new();
    for import in &imports {
        out.push_str(import);
        out.push('\n');
    }
    out.push_str(&format!("\nnamespace {CANDIDATE_NAMESPACE}\n\n"));
    for line in body {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&format!("\nend {CANDIDATE_NAMESPACE}\n\n"));
    for name in &names {
        out.push_str(&format!("#print axioms {CANDIDATE_NAMESPACE}.{name}\n"));
    }
    Ok(out)
}
