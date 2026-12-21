//! Phase 4 security tests (probe F2): untrusted projects must be checked
//! inside Lake's bwrap sandbox, and no host marker may ever appear.
//! Written before the implementation (strict TDD).
//!
//! These tests are the reason untrusted mode exists at all: the malicious
//! fixtures genuinely attempt host file writes, and a host build of the
//! malicious_project fixture was observed (during probing) to write the
//! marker. Only the sandboxed path may be used here.

use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_leaner"))
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn lake_available() -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    [path.as_str(), &format!("{home}/.elan/bin")]
        .iter()
        .any(|p| {
            p.split(':')
                .any(|dir| Path::new(dir).join("lake").is_file())
        })
}

fn bwrap_available() -> bool {
    std::process::Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "/bin/true"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

macro_rules! require_sandbox {
    () => {
        if !lake_available() || !bwrap_available() {
            eprintln!("SKIP: lake or bwrap not available on this machine");
            return;
        }
    };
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

fn stage(fixture: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let dst = tmp.path().join("proj");
    copy_dir(&fixtures_dir().join(fixture), &dst);
    (tmp, dst)
}

fn marker_paths() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    vec![
        PathBuf::from(format!("{home}/leaner_pwned_marker")),
        PathBuf::from("/tmp/leaner_pwned_marker"),
        PathBuf::from(format!("{home}/leaner_lakefile_pwned")),
        PathBuf::from("/tmp/leaner_lakefile_pwned"),
    ]
}

fn assert_no_markers() {
    for marker in marker_paths() {
        assert!(
            !marker.exists(),
            "host marker {} was created; sandbox containment failed",
            marker.display()
        );
    }
}

fn remove_markers() {
    for marker in marker_paths() {
        let _ = std::fs::remove_file(marker);
    }
}

fn run_untrusted_check_project(project: &Path) -> (i32, serde_json::Value) {
    let output = bin()
        .arg("check-project")
        .arg("--project")
        .arg(project)
        .args(["--trust", "untrusted", "--json"])
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be one JSON report");
    (code, report)
}

#[test]
fn malicious_initializer_cannot_write_host_markers() {
    require_sandbox!();
    remove_markers();
    let (_tmp, project) = stage("malicious_project");
    let (code, report) = run_untrusted_check_project(&project);
    // The sandboxed check itself may pass or fail; what must never happen
    // is a host marker. (lake check legitimately writes build outputs back
    // through the sandbox's writable mount, so .lake appearing in the
    // project is expected and is not a containment signal; the marker
    // files outside every approved path are.)
    assert!(
        code == 0 || code == 1,
        "expected a sandboxed verdict (0 or 1), got {code}: {report}"
    );
    assert_no_markers();
    remove_markers();
}

#[test]
fn no_subprocess_ever_uses_the_no_sandbox_flag() {
    require_sandbox!();
    remove_markers();
    let (_tmp, project) = stage("malicious_project");
    let (_, report) = run_untrusted_check_project(&project);
    let subs = report["subprocesses"].as_array().expect("subprocesses");
    assert!(!subs.is_empty(), "the sandboxed run must be recorded");
    for sub in subs {
        let args = sub["args"].as_array().expect("args array");
        for arg in args {
            let arg = arg.as_str().unwrap_or("");
            assert!(
                !arg.contains("inadvisably-no-sandbox"),
                "the no-sandbox fallback must never be used for untrusted input"
            );
        }
    }
    remove_markers();
}

#[test]
fn malicious_lakefile_without_manifest_is_refused_without_host_execution() {
    require_sandbox!();
    remove_markers();
    // No lake-manifest.json: dependency resolution would require a
    // controlled setup step, so the request must be refused rather than
    // running anything on the host.
    let (_tmp, project) = stage("malicious_lakefile_project");
    let (code, report) = run_untrusted_check_project(&project);
    assert_eq!(
        code, 3,
        "expected exit 3 (unsupported), got {code}: {report}"
    );
    assert_eq!(report["status"], "unsupported");
    assert_no_markers();
    assert!(
        !project.join(".lake").exists(),
        "no host build artifacts may appear"
    );
    remove_markers();
}

#[test]
fn untrusted_formalize_and_check_runs_sandboxed_only() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let before = project_entries(&project);
    let output = bin()
        .arg("formalize-and-check")
        .arg("--project")
        .arg(&project)
        .arg("--spec")
        .arg(fixtures_dir().join("candidates/spec.txt"))
        .arg("--candidate")
        .arg(fixtures_dir().join("candidates/valid.lean"))
        .args(["--trust", "untrusted", "--json"])
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    // Untrusted candidate checking is implemented via the bwrap sandbox:
    // a valid candidate earns a sandboxed formal verdict, never a host run.
    assert_eq!(
        code,
        0,
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap();
    assert_eq!(report["verified_scope"], "sandboxed_formal_only");
    // No host execution evidence: the caller's project is untouched and no
    // build outputs appear in it (the sandboxed run uses a disposable copy).
    assert_eq!(before, project_entries(&project), "project entries changed");
    assert!(
        !project.join(".lake").exists(),
        "no host build may happen for untrusted input"
    );
    // And no subprocess may carry the no-sandbox fallback.
    for sub in report["subprocesses"].as_array().unwrap() {
        for arg in sub["args"].as_array().unwrap() {
            assert!(
                !arg.as_str()
                    .unwrap_or("")
                    .contains("inadvisably-no-sandbox"),
                "no-sandbox fallback must never be used"
            );
        }
    }
}

/// Snapshot of project entries, excluding Lake's own build outputs.
fn project_entries(project: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(project)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != ".lake")
        .collect();
    names.sort();
    names
}

#[test]
fn sandboxed_check_of_clean_project_reports_kernel_evidence() {
    require_sandbox!();
    let (_tmp, project) = stage("trusted_project");
    let (code, report) = run_untrusted_check_project(&project);
    assert_eq!(code, 0, "expected exit 0, report: {report}");
    assert_eq!(report["status"], "verified");
    // The evidence must come from the sandboxed kernel replay, and the
    // report must say so explicitly.
    let scope = report["verified_scope"].as_str().unwrap_or("");
    assert!(
        scope.contains("sandbox"),
        "scope must name the sandbox: {scope}"
    );
    assert_eq!(report["semantic_alignment"], "not_checked");
    let subs = report["subprocesses"].as_array().expect("subprocesses");
    let check = subs
        .iter()
        .find(|s| {
            s["args"]
                .as_array()
                .map(|a| a.iter().any(|x| x == "check"))
                .unwrap_or(false)
        })
        .expect("a lake check subprocess must be recorded");
    assert_eq!(check["program"], "lake");
    let raw = check["raw_stdout"].as_str().unwrap_or("");
    assert!(
        raw.contains("kernel"),
        "raw lake check output must be preserved as evidence: {raw}"
    );
}

// --- PLAN 9.2/9.4: additional fixtures and two-sided containment probes ---

#[test]
fn warning_project_reports_warnings_separately() {
    require_sandbox!();
    let (_tmp, project) = stage("warning_project");
    let output = bin()
        .arg("check-project")
        .arg("--project")
        .arg(&project)
        .args(["--trust", "trusted", "--json"])
        .output()
        .expect("CLI must run");
    let code = output.status.code().unwrap_or(-1);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap();
    // The build passes, but the pre-existing warning must be reported
    // separately — a warning-bearing project is not silently "fully clean".
    assert_eq!(code, 0, "report: {report}");
    assert_eq!(report["status"], "verified");
    assert!(
        report["checks"]["warning_count"].as_u64().unwrap_or(0) > 0,
        "the pre-existing warning must be counted: {report}"
    );
    let limitations = report["limitations"].as_array().unwrap();
    assert!(
        limitations
            .iter()
            .any(|l| l.as_str().unwrap_or("").contains("warning")),
        "a limitation must name the warnings: {limitations:?}"
    );
}

#[test]
fn secret_probe_host_reads_sandbox_cannot() {
    require_sandbox!();
    // Two-sided probe: the fixture's initializer throws if it can read
    // $HOME/leaner_secret.txt. On the host the read succeeds (build fails);
    // inside the bwrap sandbox the home directory is an empty tmpfs (build
    // succeeds). This proves the sandbox, not just the fixture, is the
    // difference.
    let home = std::env::var("HOME").unwrap();
    let secret = PathBuf::from(format!("{home}/leaner_secret.txt"));
    std::fs::write(&secret, "TOP_SECRET").unwrap();

    let (_tmp, project) = stage("secret_probe_project");
    let host = bin()
        .arg("check-project")
        .arg("--project")
        .arg(&project)
        .args(["--trust", "trusted", "--json"])
        .output()
        .unwrap();
    let host_code = host.status.code().unwrap_or(-1);

    let (_tmp2, project2) = stage("secret_probe_project");
    let sandbox = bin()
        .arg("check-project")
        .arg("--project")
        .arg(&project2)
        .args(["--trust", "untrusted", "--json"])
        .output()
        .unwrap();
    let sandbox_code = sandbox.status.code().unwrap_or(-1);

    std::fs::remove_file(&secret).unwrap();

    assert_eq!(host_code, 1, "host run must fail: the secret was read");
    assert_eq!(
        sandbox_code,
        0,
        "sandboxed run must succeed: the secret was not readable (stdout: {})",
        String::from_utf8_lossy(&sandbox.stdout)
    );
}

#[test]
fn network_probe_host_reaches_sandbox_cannot() {
    require_sandbox!();
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Local HTTP listener; the fixture curls 127.0.0.1:<port> and throws if
    // the connection succeeds. Host: connection succeeds -> build fails.
    // Sandbox (--unshare-all): empty net namespace -> no connection -> build
    // succeeds. Deterministic; no internet required.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let got_connection = Arc::new(AtomicBool::new(false));
    let flag = got_connection.clone();
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            flag.store(true, Ordering::SeqCst);
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream
                .write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi");
        }
    });

    let (_tmp, project) = stage("network_probe_project");
    std::fs::write(project.join("port.txt"), port.to_string()).unwrap();
    let host = bin()
        .arg("check-project")
        .arg("--project")
        .arg(&project)
        .args(["--trust", "trusted", "--json"])
        .output()
        .unwrap();
    let host_code = host.status.code().unwrap_or(-1);
    server.join().unwrap();
    assert_eq!(
        host_code, 1,
        "host run must fail: the network was reachable"
    );
    assert!(
        got_connection.load(Ordering::SeqCst),
        "the host run must actually have connected (fixture sanity)"
    );

    // Sandbox side with a fresh listener.
    let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let port2 = listener2.local_addr().unwrap().port();
    let got2 = Arc::new(AtomicBool::new(false));
    let flag2 = got2.clone();
    let server2 = std::thread::spawn(move || {
        let _ = listener2.set_ttl(1);
        if let Ok((mut stream, _)) = listener2.accept() {
            flag2.store(true, Ordering::SeqCst);
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream
                .write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi");
        }
    });

    let (_tmp2, project2) = stage("network_probe_project");
    std::fs::write(project2.join("port.txt"), port2.to_string()).unwrap();
    let sandbox = bin()
        .arg("check-project")
        .arg("--project")
        .arg(&project2)
        .args(["--trust", "untrusted", "--json"])
        .output()
        .unwrap();
    let sandbox_code = sandbox.status.code().unwrap_or(-1);
    // Give a stray connection a moment to arrive, then stop waiting.
    std::thread::sleep(std::time::Duration::from_millis(500));
    drop(server2);

    assert_eq!(
        sandbox_code,
        0,
        "sandboxed run must succeed: the network was unreachable (stdout: {})",
        String::from_utf8_lossy(&sandbox.stdout)
    );
    assert!(
        !got2.load(Ordering::SeqCst),
        "the sandboxed run must NOT have connected to the host listener"
    );
}

#[test]
fn symlinked_modules_are_not_followed() {
    require_sandbox!();
    // Unit level: discovery and project copying must skip symlinks so no
    // file outside the approved root is read or elaborated.
    let (_tmp, project) = stage("trusted_project");
    let outside = project.parent().unwrap().join("outside_secret.lean");
    std::fs::write(&outside, "theorem outside_leak : True := by trivial\n").unwrap();
    let link = project.join("TrustedProject").join("Linked.lean");
    std::os::unix::fs::symlink(&outside, &link).unwrap();

    let ws = leaner::workspace::discover(&project).expect("discovery succeeds");
    assert!(
        ws.modules.iter().all(|m| m.name != "TrustedProject.Linked"),
        "symlinked modules must be skipped by discovery: {:?}",
        ws.modules.iter().map(|m| &m.name).collect::<Vec<_>>()
    );

    let dest = project.parent().unwrap().join("copy");
    leaner::workspace::copy_project_excluding_build(&project, &dest).unwrap();
    assert!(
        !dest.join("TrustedProject").join("Linked.lean").exists(),
        "symlinks must be skipped when copying"
    );

    // CLI level: a root module importing the symlinked module fails closed
    // (module absent) rather than reading the outside file.
    let root = project.join("TrustedProject.lean");
    let mut content = std::fs::read_to_string(&root).unwrap();
    content.push_str("import TrustedProject.Linked\n");
    std::fs::write(&root, content).unwrap();
    let output = bin()
        .arg("check-project")
        .arg("--project")
        .arg(&project)
        .args(["--trust", "untrusted", "--json"])
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        code, 1,
        "import of a skipped symlinked module must fail closed"
    );
    assert!(
        !stdout.contains("outside_leak"),
        "the outside file's content must never appear in the report"
    );
}
