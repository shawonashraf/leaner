//! Phase 3 tests: generated-code denylist, declaration extraction, axiom
//! report parsing, axiom policy, and audit-module construction.
//! Written before the implementation (strict TDD).

use leaner::audit::{
    build_audit_module, check_axiom_policy, extract_declaration_names, parse_axiom_reports,
    scan_denylist, DEFAULT_ALLOWED_AXIOMS, DEFAULT_FORBIDDEN_CONSTRUCTS,
};
use leaner::diagnostics::{parse_json_diagnostics, Severity};

fn forbidden() -> Vec<String> {
    DEFAULT_FORBIDDEN_CONSTRUCTS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn allowed() -> Vec<String> {
    DEFAULT_ALLOWED_AXIOMS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

// --- denylist -----------------------------------------------------------

#[test]
fn denylist_detects_each_forbidden_token() {
    for construct in [
        "sorry",
        "admit",
        "axiom",
        "native_decide",
        "bv_decide",
        "run_tac",
        "initialize",
        "unsafe",
        "partial",
        "extern",
        "implemented_by",
    ] {
        let source = format!("theorem t : True := by\n  {construct}\n");
        let hits = scan_denylist(&source, &forbidden());
        assert!(
            hits.iter().any(|h| h.construct == construct),
            "denylist must detect '{construct}' in: {source}"
        );
    }
}

#[test]
fn denylist_detects_substring_constructs() {
    let hits = scan_denylist("theorem t : Nat := by decide +native", &forbidden());
    assert!(hits.iter().any(|h| h.construct == "decide +native"));
    let hits = scan_denylist(
        "set_option debug.skipKernelTC true in\ntheorem t : True := by trivial",
        &forbidden(),
    );
    assert!(hits.iter().any(|h| h.construct == "debug.skipKernelTC"));
}

#[test]
fn denylist_uses_word_boundaries() {
    // Identifiers that merely contain a forbidden word must not match.
    let source = "theorem hasSorryProp : True := by\n  trivial\n";
    assert!(scan_denylist(source, &forbidden()).is_empty());
    let source = "def sorryAxCount := 0\n";
    assert!(scan_denylist(source, &forbidden()).is_empty());
}

#[test]
fn denylist_allows_clean_source() {
    let source = "import TrustedProject.Basic\n\ntheorem ok : True := by\n  trivial\n";
    assert!(scan_denylist(source, &forbidden()).is_empty());
}

// --- declaration extraction ---------------------------------------------

#[test]
fn extracts_theorem_and_lemma_names() {
    let source = "import A.B\n\ntheorem first_thm : True := by\n  trivial\n\nlemma second_lemma (n : Nat) : n = n := by\n  rfl\n\ndef not_a_thm := 1\n";
    let names = extract_declaration_names(source);
    assert_eq!(
        names,
        vec!["first_thm".to_string(), "second_lemma".to_string()]
    );
}

#[test]
fn extraction_ignores_commented_out_declarations() {
    let source = "-- theorem fake : True := by trivial\ntheorem real : True := by trivial\n";
    let names = extract_declaration_names(source);
    assert_eq!(names, vec!["real".to_string()]);
}

// --- axiom report parsing -------------------------------------------------

fn info_diag(data: &str) -> leaner::diagnostics::Diagnostic {
    let line = format!(
        r#"{{"caption":"","data":{},"endPos":{{"column":0,"line":0}},"fileName":"/tmp/c.lean","isSilent":false,"keepFullRange":false,"kind":"[anonymous]","pos":{{"column":0,"line":0}},"severity":"information"}}"#,
        serde_json::to_string(data).unwrap()
    );
    let diags = parse_json_diagnostics(&line);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, Severity::Information);
    diags.into_iter().next().unwrap()
}

#[test]
fn parses_no_axioms_report() {
    let diags = vec![info_diag(
        "'LeanVerifyCandidate.t' does not depend on any axioms",
    )];
    let reports = parse_axiom_reports(&diags);
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].theorem, "LeanVerifyCandidate.t");
    assert!(reports[0].axioms.is_empty());
}

#[test]
fn parses_axiom_list_report() {
    let diags = vec![info_diag(
        "'LeanVerifyCandidate.t' depends on axioms: [propext, Classical.choice, Quot.sound]",
    )];
    let reports = parse_axiom_reports(&diags);
    assert_eq!(reports.len(), 1);
    assert_eq!(
        reports[0].axioms,
        vec![
            "propext".to_string(),
            "Classical.choice".to_string(),
            "Quot.sound".to_string()
        ]
    );
}

#[test]
fn parses_sorry_axiom_report() {
    let diags = vec![info_diag(
        "'LeanVerifyCandidate.t' depends on axioms: [sorryAx]",
    )];
    let reports = parse_axiom_reports(&diags);
    assert_eq!(reports[0].axioms, vec!["sorryAx".to_string()]);
}

#[test]
fn parses_axiom_report_for_primed_theorem_name() {
    let diags = vec![
        info_diag("'LeanVerifyCandidate.foo'' does not depend on any axioms"),
        info_diag("'LeanVerifyCandidate.bar'' depends on axioms: [propext]"),
    ];
    let reports = parse_axiom_reports(&diags);
    assert_eq!(reports.len(), 2, "primed names must parse: {reports:?}");
    assert_eq!(reports[0].theorem, "LeanVerifyCandidate.foo'");
    assert!(reports[0].axioms.is_empty());
    assert_eq!(reports[1].theorem, "LeanVerifyCandidate.bar'");
    assert_eq!(reports[1].axioms, vec!["propext".to_string()]);
}

#[test]
fn parses_info_axiom_line_with_trailing_json_or_log_text() {
    let raw = r#"{"stdout":"info: M.lean:1:0: 'LeanVerifyCandidate.t' depends on axioms: [propext, Classical.choice]\nBuilt OK"}}"#;
    let reports = leaner::audit::parse_info_axiom_lines(raw);
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].theorem, "LeanVerifyCandidate.t");
    assert_eq!(
        reports[0].axioms,
        vec!["propext".to_string(), "Classical.choice".to_string()]
    );
}

#[test]
fn ignores_non_axiom_information_messages() {
    let diags = vec![info_diag("some other information")];
    assert!(parse_axiom_reports(&diags).is_empty());
}

// --- axiom policy ----------------------------------------------------------

#[test]
fn policy_passes_for_allowed_axioms() {
    let diags = vec![
        info_diag("'T.a' does not depend on any axioms"),
        info_diag("'T.b' depends on axioms: [propext, Classical.choice, Quot.sound]"),
    ];
    let reports = parse_axiom_reports(&diags);
    assert!(check_axiom_policy(&reports, &allowed()).is_ok());
}

#[test]
fn policy_rejects_sorry_axiom() {
    let diags = vec![info_diag("'T.a' depends on axioms: [sorryAx]")];
    let reports = parse_axiom_reports(&diags);
    let err = check_axiom_policy(&reports, &allowed()).expect_err("sorryAx must fail strict mode");
    assert!(err.to_string().contains("sorryAx"), "unexpected: {err}");
}

#[test]
fn policy_rejects_custom_axioms() {
    let diags = vec![info_diag("'T.a' depends on axioms: [hiddenAxiom]")];
    let reports = parse_axiom_reports(&diags);
    let err = check_axiom_policy(&reports, &allowed()).expect_err("custom axioms must fail");
    assert!(err.to_string().contains("hiddenAxiom"), "unexpected: {err}");
}

#[test]
fn policy_rejects_native_evaluation_axioms() {
    let diags = vec![info_diag(
        "'T.a' depends on axioms: [T.a._native.native_decide.ax_1_1]",
    )];
    let reports = parse_axiom_reports(&diags);
    let err = check_axiom_policy(&reports, &allowed()).expect_err("native axioms must fail");
    assert!(
        err.to_string().contains("native") || err.to_string().contains("_native"),
        "unexpected: {err}"
    );
}

// --- audit module construction ---------------------------------------------

#[test]
fn audit_module_wraps_candidate_and_appends_axiom_commands() {
    let candidate = "import TrustedProject.Basic\n\ntheorem my_thm : True := by\n  trivial\n";
    let module = build_audit_module(candidate, &[]).expect("wrapper builds");
    // Imports stay at the top level, outside the runner-owned namespace.
    assert!(module.starts_with("import TrustedProject.Basic\n"));
    assert!(module.contains("namespace LeanVerifyCandidate"));
    assert!(module.contains("end LeanVerifyCandidate"));
    // The runner, not the model, owns the audit commands.
    assert!(
        module.contains("#print axioms LeanVerifyCandidate.my_thm"),
        "audit command missing in:\n{module}"
    );
}

#[test]
fn audit_module_rejects_candidate_without_declarations() {
    let candidate = "import TrustedProject.Basic\n\ndef helper := 1\n";
    assert!(build_audit_module(candidate, &[]).is_err());
}

#[test]
fn audit_module_enforces_allowed_imports_when_configured() {
    let candidate = "import Secret.Module\n\ntheorem my_thm : True := by\n  trivial\n";
    let allowed = vec!["TrustedProject.Basic".to_string()];
    assert!(
        build_audit_module(candidate, &allowed).is_err(),
        "imports outside the allowed set must be rejected"
    );
    let candidate = "import TrustedProject.Basic\n\ntheorem my_thm : True := by\n  trivial\n";
    assert!(build_audit_module(candidate, &allowed).is_ok());
}
