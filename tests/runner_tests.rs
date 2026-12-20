//! Phase 2 tests: subprocess runner — argument vectors, timeouts with
//! process-group cleanup, output caps, and a scrubbed environment.
//! Written before the implementation (strict TDD).

use std::time::Duration;
use tempfile::TempDir;

use lean_verify::request::Limits;
use lean_verify::runner::{CommandSpec, ProcessRunner, Runner};

fn limits(timeout_seconds: u64, max_output_bytes: u64) -> Limits {
    Limits {
        timeout_seconds,
        max_attempts: 4,
        max_output_bytes,
    }
}

#[test]
fn command_spec_is_an_argument_vector_not_a_shell_string() {
    let spec = CommandSpec::new("lake", &["build"], std::path::Path::new("/tmp/proj"));
    assert_eq!(spec.program, "lake");
    assert_eq!(spec.args, vec!["build".to_string()]);
    // There is exactly one program and a separate argument list; no shell
    // string exists anywhere in the type.
    let serialized = format!("{:?}", spec);
    assert!(!serialized.contains("sh -c"), "no shell invocation allowed");
}

#[test]
fn successful_command_captures_output_and_exit_code() {
    let dir = TempDir::new().unwrap();
    let spec = CommandSpec::new(
        "/bin/sh",
        &["-c", "echo hello; echo err >&2; exit 3"],
        dir.path(),
    );
    let out = ProcessRunner
        .run(&spec, &limits(30, 1024 * 1024))
        .expect("run should succeed");
    assert_eq!(out.exit_code, Some(3));
    assert!(out.stdout.contains("hello"));
    assert!(out.stderr.contains("err"));
    assert!(!out.timed_out);
    assert!(out.duration > Duration::ZERO);
}

#[test]
fn timeout_kills_the_whole_process_group() {
    // The child spawns a grandchild that would write a marker file after 2s.
    // With a 1s timeout, the entire process group must be dead before the
    // marker can appear.
    let dir = TempDir::new().unwrap();
    let marker = dir.path().join("marker");
    let script = format!("sleep 2; touch {}", marker.display());
    let spec = CommandSpec::new("/bin/sh", &["-c", &format!("{script} & wait")], dir.path());
    let start = std::time::Instant::now();
    let out = ProcessRunner
        .run(&spec, &limits(1, 1024 * 1024))
        .expect("run should return even on timeout");
    assert!(out.timed_out, "timeout must be reported");
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "must not wait for the child"
    );
    std::thread::sleep(Duration::from_secs(3));
    assert!(
        !marker.exists(),
        "grandchild survived the timeout; process group was not killed"
    );
}

#[test]
fn output_is_capped_at_max_output_bytes() {
    let dir = TempDir::new().unwrap();
    let spec = CommandSpec::new(
        "/bin/sh",
        &["-c", "head -c 200000 /dev/zero | tr '\\0' 'a'"],
        dir.path(),
    );
    let out = ProcessRunner
        .run(&spec, &limits(30, 1024))
        .expect("run should succeed");
    assert!(out.output_truncated, "cap must be reported");
    assert!(
        out.stdout.len() <= 1024 + 64,
        "stdout must be capped, got {} bytes",
        out.stdout.len()
    );
}

#[test]
fn environment_is_scrubbed_of_caller_secrets() {
    // Trusted mode still must not leak unrelated caller environment values.
    std::env::set_var("LEAN_VERIFY_TEST_SECRET", "s3cr3t-value");
    let dir = TempDir::new().unwrap();
    let spec = CommandSpec::new(
        "/bin/sh",
        &["-c", "echo \"secret=[$LEAN_VERIFY_TEST_SECRET]\""],
        dir.path(),
    );
    let out = ProcessRunner
        .run(&spec, &limits(30, 1024 * 1024))
        .expect("run should succeed");
    assert!(
        !out.stdout.contains("s3cr3t-value"),
        "caller secret leaked into child environment: {}",
        out.stdout
    );
    std::env::remove_var("LEAN_VERIFY_TEST_SECRET");
}

#[test]
fn nonexistent_program_is_an_infrastructure_error() {
    let dir = TempDir::new().unwrap();
    let spec = CommandSpec::new("/nonexistent/binary", &[], dir.path());
    let result = ProcessRunner.run(&spec, &limits(30, 1024));
    assert!(
        result.is_err(),
        "spawn failure must be an error, not a verdict"
    );
}
