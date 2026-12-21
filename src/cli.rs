//! CLI argument parsing. Human progress goes to stderr; when `--json` is
//! passed, exactly one JSON report object goes to stdout.

use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

use crate::request::Trust;

#[derive(Debug, Parser)]
#[command(
    name = "leaner",
    version,
    about = "Auditable Lean 4 verifier. Lean is the judge; models only propose candidates."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

// The formalize-and-check variant carries many options by nature; the size
// difference is inherent to the CLI surface, not a hot path.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Verify an existing Lake project under an explicit policy and scope.
    CheckProject {
        #[arg(long)]
        project: PathBuf,
        #[arg(long, value_enum, default_value_t = TrustArg::Untrusted)]
        trust: TrustArg,
        /// Directory for the deterministic result cache (PLAN.md 6.6).
        #[arg(long)]
        cache_dir: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Ask a model adapter for candidate Lean code, check it against the
    /// project, and report formal and semantic results separately.
    FormalizeAndCheck {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        criteria: Option<PathBuf>,
        /// Model adapter or model name: `fake` (scripted tests), `openai`
        /// (uses MODEL_NAME from env/.env), or an explicit model ID such as
        /// `mistral-5-nano` via an OpenAI-compatible endpoint.
        #[arg(long, default_value = "fake")]
        model: String,
        /// Base URL for an OpenAI-compatible chat-completions endpoint
        /// (overrides LLM_BASE_URL / OPENAI_BASE_URL).
        #[arg(long)]
        llm_base_url: Option<String>,
        /// Path to a `.env` file containing LLM_BASE_URL, MODEL_NAME, and
        /// LLM_API_KEY (defaults to `.env` in the current directory if present).
        #[arg(long)]
        env_file: Option<PathBuf>,
        /// Maximum bounded repair attempts (1..=10, default 4).
        #[arg(long)]
        max_attempts: Option<u32>,
        /// Script file for the fake model adapter: a JSON array whose
        /// entries are served as successive raw model responses.
        #[arg(long)]
        model_script: Option<PathBuf>,
        /// Check a candidate file directly instead of asking a model. The
        /// candidate is still untrusted input and goes through the same
        /// denylist, elaboration, and axiom audit.
        #[arg(long)]
        candidate: Option<PathBuf>,
        /// Imports the candidate may use. Repeatable; when omitted, imports
        /// are not restricted (configure this in strict deployments).
        #[arg(long = "allowed-import")]
        allowed_imports: Vec<String>,
        /// Declaration names the candidate must declare. Repeatable.
        #[arg(long = "required-decl")]
        required_declarations: Vec<String>,
        /// Trusted reference statements (challenge) for semantic alignment
        /// via lake comparator. The candidate is checked against these
        /// statements with its build sandboxed.
        #[arg(long)]
        reference: Option<PathBuf>,
        /// Caller-asserted human approval record (e.g. "reviewer=alice
        /// ticket=SEC-123"). Upgrades a formal pass to `verified`; never
        /// rescues a formal failure.
        #[arg(long)]
        human_approval: Option<String>,
        #[arg(long, value_enum, default_value_t = TrustArg::Untrusted)]
        trust: TrustArg,
        #[arg(long)]
        output_dir: Option<PathBuf>,
        /// Directory for the deterministic result cache (PLAN.md 6.6).
        #[arg(long)]
        cache_dir: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TrustArg {
    Trusted,
    Untrusted,
    Auto,
}

impl From<TrustArg> for Trust {
    fn from(value: TrustArg) -> Self {
        match value {
            TrustArg::Trusted => Trust::Trusted,
            TrustArg::Untrusted => Trust::Untrusted,
            TrustArg::Auto => Trust::Auto,
        }
    }
}
