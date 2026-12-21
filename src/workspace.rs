//! Project discovery. The workspace layout is read purely as data: no Lake
//! configuration is evaluated and no project code is executed here.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("cannot read '{path}': {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("lakefile.toml in '{0}' has no package name")]
    MissingPackageName(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LakefileKind {
    Toml,
    Lean,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleInfo {
    /// Dotted module name, e.g. "TrustedProject.Basic".
    pub name: String,
    /// Path relative to the project root.
    pub rel_path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct Workspace {
    pub root: PathBuf,
    pub name: String,
    /// Contents of lean-toolchain, e.g. "leanprover/lean4:v4.37.1".
    pub toolchain: String,
    pub lakefile: LakefileKind,
    pub modules: Vec<ModuleInfo>,
}

/// Upper bound on modules elaborated for diagnostics in one run.
pub const MAX_MODULES: usize = 100;

pub fn discover(root: &Path) -> Result<Workspace, WorkspaceError> {
    // Canonicalize so every derived path is absolute: subprocess cwds and
    // module paths are built from this root, and a relative root would be
    // re-interpreted against a different working directory (silently
    // skipping elaboration). Symlinks in the root itself are resolved here;
    // symlinks *inside* the tree are skipped during collection.
    let root = &std::fs::canonicalize(root).map_err(|source| WorkspaceError::Read {
        path: root.to_path_buf(),
        source,
    })?;
    let toolchain = std::fs::read_to_string(root.join("lean-toolchain"))
        .map_err(|source| WorkspaceError::Read {
            path: root.join("lean-toolchain"),
            source,
        })?
        .trim()
        .to_string();

    let (name, lakefile) = if root.join("lakefile.toml").is_file() {
        let text = std::fs::read_to_string(root.join("lakefile.toml")).map_err(|source| {
            WorkspaceError::Read {
                path: root.join("lakefile.toml"),
                source,
            }
        })?;
        let value: toml::Value =
            toml::from_str(&text).unwrap_or(toml::Value::Table(Default::default()));
        let name = value
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| WorkspaceError::MissingPackageName(root.to_path_buf()))?;
        (name, LakefileKind::Toml)
    } else {
        // A lakefile.lean cannot be inspected without executing it, so the
        // directory name is used as a label and the kind is recorded honestly.
        let name = root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unknown".to_string());
        (name, LakefileKind::Lean)
    };

    let mut modules = Vec::new();
    collect_modules(root, root, &mut modules)?;
    modules.sort_by(|a, b| a.name.cmp(&b.name));
    modules.truncate(MAX_MODULES);

    Ok(Workspace {
        root: root.to_path_buf(),
        name,
        toolchain,
        lakefile,
        modules,
    })
}

fn collect_modules(
    root: &Path,
    dir: &Path,
    out: &mut Vec<ModuleInfo>,
) -> Result<(), WorkspaceError> {
    let entries = std::fs::read_dir(dir).map_err(|source| WorkspaceError::Read {
        path: dir.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| WorkspaceError::Read {
            path: dir.to_path_buf(),
            source,
        })?;
        // Skip symlinks: no file outside the approved project root may be
        // read or elaborated through a link (PLAN.md 6.5).
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // Never descend into build outputs or hide files.
        if name == ".lake" || name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_modules(root, &path, out)?;
        } else if name.ends_with(".lean") && name != "lakefile.lean" {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let module_name = rel
                .with_extension("")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(".");
            out.push(ModuleInfo {
                name: module_name,
                rel_path: rel,
            });
        }
    }
    Ok(())
}

/// Copy a project tree into a disposable workspace, excluding `.lake`
/// build outputs. The caller's project is never modified.
pub fn copy_project_excluding_build(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_name() == ".lake" {
            continue;
        }
        // Skip symlinks so copying never pulls in files from outside the
        // approved root.
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
            continue;
        }
        let target = dst.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_project_excluding_build(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Determine the library root directory (the directory holding the
/// project's modules) from the discovered module layout. Projects whose
/// modules all live at the root have no directory root and return None.
pub fn lib_root_dir(workspace: &Workspace) -> Option<String> {
    workspace.modules.iter().find_map(|m| {
        let mut components = m.rel_path.components();
        let first = components
            .next()?
            .as_os_str()
            .to_string_lossy()
            .into_owned();
        if components.next().is_some() {
            Some(first)
        } else {
            None
        }
    })
}

/// Find the root module file (a `.lean` file at the project root that is
/// not the lakefile).
pub fn root_module_file(workspace: &Workspace) -> Option<PathBuf> {
    let entries = std::fs::read_dir(&workspace.root).ok()?;
    for entry in entries.flatten() {
        if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".lean") && name != "lakefile.lean" && entry.path().is_file() {
            return Some(entry.path());
        }
    }
    None
}

/// Content hash over the toolchain pin, lakefile, and every module source,
/// so a report can be tied to exact inputs. Format: "sha256:<hex>".
pub fn source_hash(workspace: &Workspace) -> Result<String, WorkspaceError> {
    let mut files: Vec<PathBuf> = vec![
        workspace.root.join("lean-toolchain"),
        workspace.root.join("lakefile.toml"),
        workspace.root.join("lakefile.lean"),
    ];
    files.retain(|p| p.is_file());
    for module in &workspace.modules {
        files.push(workspace.root.join(&module.rel_path));
    }
    files.sort();

    let mut hasher = Sha256::new();
    for file in files {
        let rel = file.strip_prefix(&workspace.root).unwrap_or(&file);
        hasher.update(rel.to_string_lossy().as_bytes());
        let contents = std::fs::read(&file).map_err(|source| WorkspaceError::Read {
            path: file.clone(),
            source,
        })?;
        hasher.update(&contents);
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

/// Read discovered `.lean` modules as data up to a hard byte budget so a
/// model adapter can see the target project's types and definitions without
/// executing any project code.
pub fn collect_context_snippets(workspace: &Workspace, max_bytes: usize) -> Vec<(String, String)> {
    let mut snippets = Vec::new();
    let mut used = 0usize;
    for module in &workspace.modules {
        if used >= max_bytes {
            break;
        }
        let path = workspace.root.join(&module.rel_path);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let remaining = max_bytes - used;
        let content = if text.len() <= remaining {
            text
        } else {
            let mut end = remaining;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}\n-- [truncated]", &text[..end])
        };
        used += content.len();
        snippets.push((module.name.clone(), content));
    }
    snippets
}
