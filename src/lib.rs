//! leaner: a small, auditable Lean 4 verification CLI.
//!
//! Lean is the judge; any model is only a proposer. This crate orchestrates
//! subprocesses, parses diagnostics, audits axioms, and emits JSON reports.
//! It never decides on its own that a proof is correct.

pub mod audit;
pub mod cache;
pub mod candidate;
pub mod check;
pub mod cli;
pub mod comparator;
pub mod diagnostics;
pub mod formalize;
pub mod hash;
pub mod model;
pub mod report;
pub mod request;
pub mod runner;
pub mod sandbox;
pub mod workspace;
