//! Deterministic result cache (PLAN.md 6.6, Phase 7).
//!
//! Only deterministic verification results are cached. The key covers every
//! input that can change the verdict: project source hash, dependency
//! manifest hash, toolchain identifier, candidate source hash, specification
//! hash, and a policy hash (mode, trust, imports, forbidden constructs,
//! allowed axioms, required declarations). Any change invalidates.
//!
//! Model-driven runs are never cached: model text is not a stable key unless
//! the model and generation parameters are recorded, which the MVP does not
//! do.

use std::path::{Path, PathBuf};

use crate::hash::sha256_hex;
use crate::report::{Report, Status, EXIT_SANDBOX_UNAVAILABLE};
use crate::request::Request;

pub struct CacheStore {
    dir: PathBuf,
}

impl CacheStore {
    pub fn new(dir: &Path) -> Self {
        CacheStore {
            dir: dir.to_path_buf(),
        }
    }

    /// Build a cache key from the key parts. Returns the hex digest (no
    /// prefix) for use as a file name.
    pub fn key(parts: &[&str]) -> String {
        let joined = parts.join("\n");
        let full = sha256_hex(joined.as_bytes());
        full["sha256:".len()..].to_string()
    }

    fn path_for(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    pub fn get(&self, key: &str) -> Option<Report> {
        let path = self.path_for(key);
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn put(&self, key: &str, report: &Report) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        if let Ok(text) = serde_json::to_string(report) {
            let _ = std::fs::write(self.path_for(key), text);
        }
    }
}

/// Policy hash: every request field that can change the verdict.
fn policy_hash(request: &Request) -> String {
    let policy = format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        request.mode,
        request.trust,
        request.allowed_imports,
        request.forbidden_constructs,
        request.allowed_axioms,
        request.required_declarations,
        request.reference_statement,
        request.human_approval,
        request.criteria,
    );
    sha256_hex(policy.as_bytes())
}

/// Only deterministic, non-transient verdicts should be written to the cache.
/// Infrastructure errors, timeouts (`Unverified`), and missing-sandbox runs
/// (exit 5) depend on transient host conditions and must never be cached.
pub fn should_cache(status: Status, exit_code: u8) -> bool {
    status != Status::Error
        && status != Status::Unverified
        && exit_code != EXIT_SANDBOX_UNAVAILABLE as u8
}

fn manifest_hash(request: &Request) -> String {
    match std::fs::read(request.project.join("lake-manifest.json")) {
        Ok(bytes) => sha256_hex(&bytes),
        Err(_) => "no-manifest".to_string(),
    }
}

/// Compute the cache key for a deterministic direct run (check-project or a
/// direct --candidate). Returns None when the inputs cannot be hashed (the
/// run proceeds uncached) or when the run is model-driven (never cached).
pub fn compute_key(request: &Request, candidate_source: Option<&str>) -> Option<String> {
    // Model-driven runs are not cached (no stable key).
    if request.mode == crate::request::Mode::FormalizeAndCheck && candidate_source.is_none() {
        return None;
    }
    let ws = crate::workspace::discover(&request.project).ok()?;
    let project_hash = crate::workspace::source_hash(&ws).ok()?;
    let candidate_hash = match candidate_source {
        Some(source) => sha256_hex(source.as_bytes()),
        None => "no-candidate".to_string(),
    };
    let spec_hash = match &request.specification {
        Some(spec) => sha256_hex(spec.as_bytes()),
        None => "no-spec".to_string(),
    };
    Some(CacheStore::key(&[
        &project_hash,
        &manifest_hash(request),
        &ws.toolchain,
        &policy_hash(request),
        &candidate_hash,
        &spec_hash,
    ]))
}
