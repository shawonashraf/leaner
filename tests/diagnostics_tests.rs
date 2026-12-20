//! Phase 2 tests: Lean JSON diagnostic parsing.
//! Samples captured from `lake env lean --json` on Lean v4.37.1 (see
//! docs/phase0-probes.md). Written before the implementation (strict TDD).

use lean_verify::diagnostics::{parse_json_diagnostics, Severity};

const AXIOM_INFO_LINE: &str = r#"{"caption":"","data":"'candidate_rev' does not depend on any axioms","endPos":{"column":6,"line":6},"fileName":"/tmp/candidate.lean","isSilent":false,"keepFullRange":false,"kind":"[anonymous]","pos":{"column":0,"line":6},"severity":"information"}"#;

const AXIOM_LIST_LINE: &str = r#"{"caption":"","data":"'sorry_thm' depends on axioms: [sorryAx]","endPos":{"column":6,"line":6},"fileName":"/tmp/sorry_cand.lean","isSilent":false,"keepFullRange":false,"kind":"[anonymous]","pos":{"column":0,"line":6},"severity":"information"}"#;

const SORRY_WARNING_LINE: &str = r#"{"caption":"","data":"declaration uses `sorry`","endPos":{"column":17,"line":3},"fileName":"/tmp/sorry_cand.lean","isSilent":false,"keepFullRange":false,"kind":"hasSorry","pos":{"column":8,"line":3},"severity":"warning"}"#;

const ERROR_LINE: &str = r#"{"caption":"","data":"Tactic `assumption` failed\n\n⊢ False","endPos":{"column":9,"line":4},"fileName":"/tmp/err_cand.lean","isSilent":false,"keepFullRange":false,"kind":"[anonymous]","pos":{"column":2,"line":4},"severity":"error"}"#;

#[test]
fn parses_information_severity() {
    let diags = parse_json_diagnostics(AXIOM_INFO_LINE);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, Severity::Information);
    assert!(diags[0].message.contains("does not depend on any axioms"));
}

#[test]
fn parses_warning_severity_and_kind() {
    let diags = parse_json_diagnostics(SORRY_WARNING_LINE);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(diags[0].kind, "hasSorry");
}

#[test]
fn parses_error_severity_with_multiline_message() {
    let diags = parse_json_diagnostics(ERROR_LINE);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, Severity::Error);
    assert!(diags[0].message.contains("Tactic `assumption` failed"));
    assert!(diags[0].message.contains("False"));
}

#[test]
fn parses_multiple_lines_and_skips_malformed() {
    let input =
        format!("{AXIOM_INFO_LINE}\nthis is not json\n{SORRY_WARNING_LINE}\n{ERROR_LINE}\n");
    let diags = parse_json_diagnostics(&input);
    assert_eq!(diags.len(), 3, "malformed lines must be skipped, not fatal");
    assert_eq!(diags[0].severity, Severity::Information);
    assert_eq!(diags[1].severity, Severity::Warning);
    assert_eq!(diags[2].severity, Severity::Error);
}

#[test]
fn raw_output_is_preserved_per_diagnostic() {
    let diags = parse_json_diagnostics(AXIOM_LIST_LINE);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].raw, AXIOM_LIST_LINE);
    assert!(diags[0].message.contains("[sorryAx]"));
}

#[test]
fn position_and_file_are_captured() {
    let diags = parse_json_diagnostics(ERROR_LINE);
    assert_eq!(diags[0].file.as_deref(), Some("/tmp/err_cand.lean"));
    assert_eq!(diags[0].line, Some(4));
    assert_eq!(diags[0].column, Some(2));
}

#[test]
fn sorry_warning_is_detected_as_sorry() {
    let diags = parse_json_diagnostics(SORRY_WARNING_LINE);
    assert!(
        diags[0].is_sorry_warning(),
        "hasSorry kind must be detected"
    );
}

#[test]
fn counts_by_severity() {
    let input = format!("{SORRY_WARNING_LINE}\n{ERROR_LINE}\n{ERROR_LINE}\n");
    let diags = parse_json_diagnostics(&input);
    assert_eq!(
        diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count(),
        2
    );
    assert_eq!(
        diags
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count(),
        1
    );
}

#[test]
fn empty_input_yields_no_diagnostics() {
    assert!(parse_json_diagnostics("").is_empty());
    assert!(parse_json_diagnostics("\n\n  \n").is_empty());
}
