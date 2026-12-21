//! Model adapter interface and providers (`FakeModel` for deterministic
//! tests, `OpenAiAdapter` for OpenAI-compatible HTTP chat-completions
//! endpoints).
//!
//! The model is only a proposer: it returns raw response text, and the
//! formalization loop parses the candidate envelope as data. A malformed
//! response is a failed attempt, not an infrastructure error, and never
//! evidence that a proof is correct.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use thiserror::Error;

use crate::audit::DEFAULT_FORBIDDEN_CONSTRUCTS;
use crate::request::Criterion;

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("model provider unavailable: {0}")]
    Unavailable(String),
    #[error("cannot read model script '{path}': {reason}")]
    ScriptRead { path: String, reason: String },
    #[error("model configuration error: {0}")]
    Config(String),
    #[error("model HTTP error (status {status}): {detail}")]
    Http { status: u16, detail: String },
}

/// Everything the formalization loop provides to the model. Bounded by
/// construction: the caller caps criteria, project snippets, and feedback.
pub struct ModelContext<'a> {
    pub specification: &'a str,
    pub criteria: &'a [Criterion],
    pub allowed_imports: &'a [String],
    pub forbidden_constructs: &'a [String],
    pub required_declarations: &'a [String],
    pub project_toolchain: &'a str,
    /// Bounded `(module_name, source)` snippets from the target workspace.
    pub project_modules: &'a [(String, String)],
    /// The candidate source submitted on the previous attempt, if any.
    pub previous_source: Option<&'a str>,
    /// Diagnostics and rejection reasons from earlier attempts, so the
    /// model does not repeat the same mistake.
    pub previous_diagnostics: &'a [String],
    pub attempt: u32,
}

pub trait ModelAdapter {
    /// Human-readable name of this adapter/model for report provenance.
    fn model_name(&self) -> &str {
        "unknown"
    }

    /// Return the raw provider response text (expected to be a JSON
    /// `CandidateEnvelope`). Parsing and validation are the loop's job.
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
    fn model_name(&self) -> &str {
        "fake"
    }

    fn propose(&mut self, _context: &ModelContext) -> Result<String, ModelError> {
        self.calls += 1;
        self.script
            .pop_front()
            .ok_or_else(|| ModelError::Unavailable("fake model script exhausted".to_string()))
    }
}

// ---------------------------------------------------------------------------
// .env loading & OpenAI-compatible HTTP adapter
// ---------------------------------------------------------------------------

/// Parse a `.env` file into key/value pairs (comments, blank lines,
/// optional `export ` prefix, and matching single/double quotes supported).
pub fn parse_dotenv(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim).unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        let mut val = v.trim();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = &val[1..val.len() - 1];
        }
        map.insert(key.to_string(), val.to_string());
    }
    map
}

/// Read an optional `.env` file if present; returns an empty map when missing.
pub fn load_dotenv_file(path: &Path) -> HashMap<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_dotenv(&text),
        Err(_) => HashMap::new(),
    }
}

/// Extract a JSON object from raw LLM content that may wrap JSON inside
/// markdown fences (```` ```json ... ``` ````) or brief preamble/postamble.
pub fn extract_json_object(raw: &str) -> String {
    let trimmed = raw.trim();
    if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
        return trimmed.to_string();
    }
    // Try fenced blocks first (```json ... ``` or ``` ... ```).
    if let Some(start_fence) = trimmed.find("```") {
        let after_ticks = &trimmed[start_fence + 3..];
        let after_lang = match after_ticks.find('\n') {
            Some(nl) => &after_ticks[nl + 1..],
            None => after_ticks,
        };
        if let Some(end_fence) = after_lang.rfind("```") {
            let inner = after_lang[..end_fence].trim();
            if serde_json::from_str::<serde_json::Value>(inner).is_ok() {
                return inner.to_string();
            }
        }
    }
    // Fallback: slice from first '{' to last '}' if valid JSON.
    if let (Some(first), Some(last)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if first < last {
            let slice = &trimmed[first..=last];
            if serde_json::from_str::<serde_json::Value>(slice).is_ok() {
                return slice.to_string();
            }
        }
    }
    trimmed.to_string()
}

#[derive(Debug, Clone)]
pub struct OpenAiConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub timeout_seconds: u64,
}

impl OpenAiConfig {
    /// Resolve configuration from explicit CLI overrides, process environment,
    /// and `.env` (process environment takes precedence over `.env`).
    pub fn resolve(
        model_override: Option<&str>,
        base_url_override: Option<&str>,
        env_file: Option<&Path>,
        timeout_seconds: u64,
    ) -> Result<Self, ModelError> {
        let dotenv_path = env_file.unwrap_or_else(|| Path::new(".env"));
        let dotenv = load_dotenv_file(dotenv_path);

        let get_var = |names: &[&str]| -> Option<String> {
            for name in names {
                if let Ok(v) = std::env::var(name) {
                    if !v.trim().is_empty() {
                        return Some(v);
                    }
                }
            }
            for name in names {
                if let Some(v) = dotenv.get(*name) {
                    if !v.trim().is_empty() {
                        return Some(v.clone());
                    }
                }
            }
            None
        };

        let base_url = base_url_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| get_var(&["LLM_BASE_URL", "OPENAI_BASE_URL"]))
            .ok_or_else(|| {
                ModelError::Config(
                    "missing LLM base URL: set LLM_BASE_URL / OPENAI_BASE_URL (or .env) or pass --llm-base-url"
                        .to_string(),
                )
            })?;

        let model = model_override
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "openai" && *s != "llm")
            .map(str::to_string)
            .or_else(|| get_var(&["MODEL_NAME", "LLM_MODEL", "OPENAI_MODEL"]))
            .ok_or_else(|| {
                ModelError::Config(
                    "missing model name: set MODEL_NAME / OPENAI_MODEL (or .env) or pass --model <name>"
                        .to_string(),
                )
            })?;

        let api_key = get_var(&["LLM_API_KEY", "OPENAI_API_KEY"]).unwrap_or_default();

        Ok(OpenAiConfig {
            base_url,
            model,
            api_key,
            timeout_seconds: timeout_seconds.max(10),
        })
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub trait HttpTransport {
    fn post_json(
        &self,
        url: &str,
        api_key: &str,
        body: &str,
        timeout_seconds: u64,
    ) -> Result<HttpResponse, ModelError>;
}

/// Production HTTP transport backed by `curl`. Passes the Bearer token via
/// `--config -` on stdin so the API key never appears in process argv or on
/// disk.
pub struct CurlTransport;

impl HttpTransport for CurlTransport {
    fn post_json(
        &self,
        url: &str,
        api_key: &str,
        body: &str,
        timeout_seconds: u64,
    ) -> Result<HttpResponse, ModelError> {
        let mut body_file = tempfile::NamedTempFile::new().map_err(|e| {
            ModelError::Unavailable(format!("cannot create request temp file: {e}"))
        })?;
        body_file
            .write_all(body.as_bytes())
            .map_err(|e| ModelError::Unavailable(format!("cannot write request body: {e}")))?;
        let body_arg = format!("@{}", body_file.path().display());
        let timeout_arg = timeout_seconds.to_string();

        let mut cmd = Command::new("curl");
        cmd.args([
            "-sS",
            "--max-time",
            &timeout_arg,
            "-w",
            "\n%{http_code}",
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "--config",
            "-",
            "--data-binary",
            &body_arg,
            url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| ModelError::Unavailable(format!("failed to invoke curl: {e}")))?;

        if let Some(mut stdin) = child.stdin.take() {
            if !api_key.is_empty() {
                let sanitized = api_key.replace(['\r', '\n', '"', '\\'], "");
                let _ = writeln!(stdin, "header = \"Authorization: Bearer {sanitized}\"");
            }
        }

        let output = child
            .wait_with_output()
            .map_err(|e| ModelError::Unavailable(format!("curl failed while waiting: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(ModelError::Unavailable(format!("curl error: {stderr}")));
        }

        let raw = String::from_utf8_lossy(&output.stdout);
        let (resp_body, code_str) = match raw.rsplit_once('\n') {
            Some((b, c)) => (b, c.trim()),
            None => ("", raw.trim()),
        };
        let status: u16 = code_str.parse().unwrap_or(0);
        Ok(HttpResponse {
            status,
            body: resp_body.to_string(),
        })
    }
}

/// OpenAI-compatible chat-completions model adapter.
pub struct OpenAiAdapter {
    config: OpenAiConfig,
    transport: Box<dyn HttpTransport>,
}

impl OpenAiAdapter {
    pub fn new(config: OpenAiConfig) -> Self {
        OpenAiAdapter {
            config,
            transport: Box::new(CurlTransport),
        }
    }

    pub fn with_transport(config: OpenAiConfig, transport: Box<dyn HttpTransport>) -> Self {
        OpenAiAdapter { config, transport }
    }

    fn endpoint(&self) -> String {
        let base = self.config.base_url.trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }

    fn system_prompt() -> String {
        let forbidden = DEFAULT_FORBIDDEN_CONSTRUCTS.join(", ");
        format!(
            "You are a Lean 4 formalization proposer. Your output will be compiled and audited by Lean 4 and a strict axiom checker.\n\
             Rules:\n\
             1. Return ONLY a single valid JSON object (no markdown fences, no commentary outside JSON) with these fields:\n\
                - \"source\": string (required) — complete Lean 4 candidate file containing necessary imports and theorem/lemma proofs.\n\
                - \"formal_statement\": string (optional) — concise summary of the formalized theorem statement(s).\n\
                - \"assumptions\": array of strings (optional) — explicit assumptions or standard axioms used.\n\
                - \"criteria_map\": array of {{\"criterion_id\": string, \"declaration\": string, \"notes\": string}} — required whenever criteria are given; EVERY criterion_id must map to an exact theorem/lemma name declared in \"source\".\n\
             2. NEVER use any forbidden construct: {forbidden}.\n\
             3. Allowed axioms are strictly: propext, Classical.choice, Quot.sound.\n\
             4. Declare top-level `theorem` or `lemma` items (do NOT wrap in `namespace LeanVerifyCandidate`; the verifier wraps your module automatically).\n\
             5. Do not weaken or alter the specification just to make a proof compile. Keep all `import` lines at the very top of \"source\"."
        )
    }

    fn build_user_prompt(context: &ModelContext) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Target Lean toolchain: {}\nAttempt: {}\n\n",
            context.project_toolchain, context.attempt
        ));
        out.push_str("## Natural-language specification\n");
        out.push_str(context.specification.trim());
        out.push_str("\n\n");

        if !context.criteria.is_empty() {
            out.push_str("## Acceptance criteria (EVERY criterion_id must be mapped in criteria_map to a declared theorem/lemma)\n");
            for c in context.criteria {
                out.push_str(&format!("- [{}] {}\n", c.id, c.text));
            }
            out.push('\n');
        }

        if !context.required_declarations.is_empty() {
            out.push_str(
                "## Required declaration names (must appear verbatim as theorem/lemma names)\n",
            );
            for decl in context.required_declarations {
                out.push_str(&format!("- {decl}\n"));
            }
            out.push('\n');
        }

        if !context.allowed_imports.is_empty() {
            out.push_str("## Allowed imports (ONLY these modules may be imported)\n");
            for imp in context.allowed_imports {
                out.push_str(&format!("- {imp}\n"));
            }
            out.push('\n');
        }

        if !context.forbidden_constructs.is_empty() {
            out.push_str("## Additional forbidden constructs\n");
            out.push_str(&context.forbidden_constructs.join(", "));
            out.push_str("\n\n");
        }

        if !context.project_modules.is_empty() {
            out.push_str("## Target project modules (read-only context)\n");
            for (name, src) in context.project_modules {
                out.push_str(&format!(
                    "### Module `{name}`\n```lean\n{}\n```\n\n",
                    src.trim()
                ));
            }
        }

        if let Some(prev_src) = context.previous_source {
            out.push_str(
                "## Previous attempt candidate (failed — fix the errors below)\n```lean\n",
            );
            let cap = 4096usize;
            if prev_src.len() <= cap {
                out.push_str(prev_src.trim());
            } else {
                let mut end = cap;
                while end > 0 && !prev_src.is_char_boundary(end) {
                    end -= 1;
                }
                out.push_str(&prev_src[..end]);
                out.push_str("\n-- [truncated]");
            }
            out.push_str("\n```\n\n");
        }

        if !context.previous_diagnostics.is_empty() {
            out.push_str("## Diagnostics and rejection reasons from previous attempts\n");
            for d in context.previous_diagnostics {
                out.push_str("- ");
                out.push_str(d);
                out.push('\n');
            }
            out.push('\n');
        }

        out.push_str(
            "Respond with a single JSON object matching the schema described in the system prompt.",
        );
        out
    }
}

impl ModelAdapter for OpenAiAdapter {
    fn model_name(&self) -> &str {
        &self.config.model
    }

    fn propose(&mut self, context: &ModelContext) -> Result<String, ModelError> {
        let payload = serde_json::json!({
            "model": self.config.model,
            "messages": [
                { "role": "system", "content": Self::system_prompt() },
                { "role": "user", "content": Self::build_user_prompt(context) }
            ]
        });
        let body = serde_json::to_string(&payload)
            .map_err(|e| ModelError::Unavailable(format!("cannot serialize request: {e}")))?;

        let response = self.transport.post_json(
            &self.endpoint(),
            &self.config.api_key,
            &body,
            self.config.timeout_seconds,
        )?;

        if !(200..300).contains(&response.status) {
            let mut detail = response.body.trim().to_string();
            if detail.len() > 400 {
                let mut end = 400;
                while end > 0 && !detail.is_char_boundary(end) {
                    end -= 1;
                }
                detail.truncate(end);
            }
            return Err(ModelError::Http {
                status: response.status,
                detail,
            });
        }

        let parsed: serde_json::Value = serde_json::from_str(&response.body).map_err(|e| {
            ModelError::Unavailable(format!("provider returned non-JSON response: {e}"))
        })?;
        let content = parsed
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ModelError::Unavailable(
                    "provider response missing choices[0].message.content".to_string(),
                )
            })?;

        Ok(extract_json_object(content))
    }
}
