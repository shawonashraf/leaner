//! End-to-end test of the PyTorch 2-layer MLP example
//! (docs/pytorch-mlp-example.md): static shape extraction -> formal
//! verification -> reference-based semantic alignment. Keeps the documented
//! example honest in CI. Skips cleanly when python3, lake, or a working
//! bwrap is unavailable.

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn repo_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn example_dir() -> PathBuf {
    repo_dir().join("examples/pytorch_mlp")
}

fn tool_available(program: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .any(|dir| Path::new(dir).join(program).is_file())
}

fn lake_available() -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    tool_available("lake")
        || [path.as_str(), &format!("{home}/.elan/bin")]
            .iter()
            .any(|p| {
                p.split(':')
                    .any(|dir| Path::new(dir).join("lake").is_file())
            })
}

fn bwrap_available() -> bool {
    Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "/bin/true"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == ".lake" {
            continue;
        }
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn run_leaner(args: &[&str]) -> (i32, serde_json::Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_leaner"))
        .args(args)
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim())
            .expect("stdout must be one JSON report");
    (code, report)
}

#[test]
fn pytorch_mlp_example_end_to_end() {
    if !tool_available("python3") || !lake_available() || !bwrap_available() {
        eprintln!("SKIP: python3, lake, or a working bwrap unavailable");
        return;
    }

    // Stage the example into a temp dir so the repo stays clean.
    let tmp = TempDir::new().unwrap();
    let work = tmp.path().join("mlp");
    copy_dir(&example_dir(), &work);

    // Step 1: static extraction (never executes the Python workload).
    let extract = Command::new("python3")
        .arg(work.join("extract_shapes.py"))
        .arg("--out-dir")
        .arg(&work)
        .current_dir(&work)
        .output()
        .expect("extractor must run");
    assert!(
        extract.status.success(),
        "extractor failed: {}",
        String::from_utf8_lossy(&extract.stderr)
    );
    let model: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(work.join("shape_model.json")).unwrap())
            .unwrap();
    assert_eq!(model["input_width"], 784);
    assert_eq!(model["output_width"], 10);
    assert_eq!(model["layers"].as_array().unwrap().len(), 2);

    let project = work.join("project");
    let proj = project.to_str().unwrap().to_string();
    let spec = work.join("spec.txt");
    let spec_str = spec.to_str().unwrap().to_string();
    let candidate = work.join("candidate.lean");
    let cand_str = candidate.to_str().unwrap().to_string();
    let reference = work.join("reference.lean");
    let ref_str = reference.to_str().unwrap().to_string();

    // Step 2: formal verification of the generated shape propositions.
    let (code, report) = run_leaner(&[
        "formalize-and-check",
        "--project",
        &proj,
        "--spec",
        &spec_str,
        "--candidate",
        &cand_str,
        "--trust",
        "trusted",
        "--json",
    ]);
    assert_eq!(code, 0, "formal flow: {report}");
    assert_eq!(report["status"], "formally_verified");
    assert_eq!(report["verified_scope"], "formal_only");
    assert_eq!(report["semantic_alignment"], "not_checked");
    let observed = report["checks"]["axiom_audit"]["observed"]
        .as_array()
        .expect("axiom evidence");
    assert_eq!(
        observed.len(),
        4,
        "all four generated theorems must be audited: {observed:?}"
    );
    for o in observed {
        for axiom in o["axioms"].as_array().unwrap() {
            let a = axiom.as_str().unwrap();
            assert!(
                ["propext", "Classical.choice", "Quot.sound"].contains(&a),
                "only standard axioms allowed, got {a}"
            );
        }
    }

    // Step 3: semantic alignment against the trusted reference.
    let (code2, report2) = run_leaner(&[
        "formalize-and-check",
        "--project",
        &proj,
        "--spec",
        &spec_str,
        "--candidate",
        &cand_str,
        "--reference",
        &ref_str,
        "--trust",
        "trusted",
        "--json",
    ]);
    assert_eq!(code2, 0, "reference flow: {report2}");
    assert_eq!(report2["status"], "verified");
    assert_eq!(report2["semantic_alignment"], "approved_by_reference");
    assert_eq!(report2["reference_check"]["sandboxed"], true);

    // Step 4: negative control — a tampered (compiles-but-different)
    // candidate must be rejected at the statement comparison.
    let tampered = work.join("tampered.lean");
    let src = std::fs::read_to_string(&candidate).unwrap();
    let old = "theorem mlp_end_to_end (B : Nat) : mlpShape [(784, 128), (128, 10)] [B, 784] = some [B, 10] := by\n  rfl";
    let new = "theorem mlp_end_to_end (B : Nat) : linearShape 784 128 [B, 784] = some [B, 128] := by\n  rfl";
    assert!(
        src.contains(old),
        "generated candidate changed; update test"
    );
    std::fs::write(&tampered, src.replace(old, new)).unwrap();
    let tam_str = tampered.to_str().unwrap().to_string();
    let (code3, report3) = run_leaner(&[
        "formalize-and-check",
        "--project",
        &proj,
        "--spec",
        &spec_str,
        "--candidate",
        &tam_str,
        "--reference",
        &ref_str,
        "--trust",
        "trusted",
        "--json",
    ]);
    assert_eq!(code3, 1, "tampered candidate must be rejected: {report3}");
    assert_eq!(report3["status"], "failed");
    assert_eq!(report3["semantic_alignment"], "rejected_by_reference");
    // The formal layer passed; only the meaning was rejected.
    assert_eq!(report3["checks"]["lean_acceptance"], "passed");
    assert_eq!(report3["verification_level"], "formally_verified");
}

#[test]
fn extractor_refuses_unsupported_workloads() {
    if !tool_available("python3") {
        eprintln!("SKIP: python3 unavailable");
        return;
    }
    let tmp = TempDir::new().unwrap();
    let conv = tmp.path().join("conv.py");
    std::fs::write(
        &conv,
        "import torch.nn as nn\n\
         class ConvNet(nn.Module):\n\
         \x20   def __init__(self):\n\
         \x20       super().__init__()\n\
         \x20       self.conv = nn.Conv2d(1, 32, 3)\n\
         \x20   def forward(self, x):\n\
         \x20       return self.conv(x)\n",
    )
    .unwrap();
    let out = tmp.path().join("out");
    let result = Command::new("python3")
        .arg(example_dir().join("extract_shapes.py"))
        .arg("--mlp")
        .arg(&conv)
        .arg("--out-dir")
        .arg(&out)
        .output()
        .expect("extractor must run");
    assert_eq!(
        result.status.code(),
        Some(3),
        "unsupported workloads must be refused with exit 3: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        !out.exists(),
        "no artifacts may be generated for unsupported workloads"
    );
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("unsupported"),
        "reason must be stated: {stderr}"
    );
}

#[test]
fn extractor_rejects_boolean_dimensions_and_missing_flag_value() {
    if !tool_available("python3") {
        eprintln!("SKIP: python3 unavailable");
        return;
    }
    let tmp = TempDir::new().unwrap();
    let bad = tmp.path().join("bool_dims.py");
    std::fs::write(
        &bad,
        "import torch.nn as nn\n\
         class BadMLP(nn.Module):\n\
         \x20   def __init__(self):\n\
         \x20       super().__init__()\n\
         \x20       self.layer1 = nn.Linear(True, 10)\n\
         \x20   def forward(self, x):\n\
         \x20       return self.layer1(x)\n",
    )
    .unwrap();
    let out = tmp.path().join("out");
    let result = Command::new("python3")
        .arg(example_dir().join("extract_shapes.py"))
        .arg("--mlp")
        .arg(&bad)
        .arg("--out-dir")
        .arg(&out)
        .output()
        .expect("extractor must run");
    assert_eq!(
        result.status.code(),
        Some(3),
        "boolean dimensions must be refused with exit 3: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!out.exists(), "no artifacts may be generated");

    // Missing value after --mlp must exit 3 cleanly (no Python traceback).
    let missing_val = Command::new("python3")
        .arg(example_dir().join("extract_shapes.py"))
        .arg("--mlp")
        .output()
        .expect("extractor must run");
    assert_eq!(missing_val.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&missing_val.stderr);
    assert!(
        !stderr.contains("Traceback"),
        "missing flag value should report a clean error, not a traceback: {stderr}"
    );
}
