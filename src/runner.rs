//! Subprocess runner. Commands are always an executable plus an argument
//! vector — never a shell string. The child gets a scrubbed environment, its
//! own process group, a wall-clock timeout, and a cap on captured output.
//!
//! The runner is behind a trait so orchestration tests can use a fake; the
//! production implementation uses std::process::Command directly.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::request::Limits;

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error("failed to spawn '{program}': {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("failed while waiting on '{program}': {source}")]
    Wait {
        program: String,
        source: std::io::Error,
    },
}

/// An executable and its argument vector. There is deliberately no field
/// that could hold a shell command string.
#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

impl CommandSpec {
    pub fn new(program: &str, args: &[&str], cwd: &Path) -> Self {
        CommandSpec {
            program: program.to_string(),
            args: args.iter().map(|s| s.to_string()).collect(),
            cwd: cwd.to_path_buf(),
        }
    }
}

#[derive(Debug)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub duration: Duration,
    pub timed_out: bool,
    pub output_truncated: bool,
}

pub trait Runner {
    fn run(&self, spec: &CommandSpec, limits: &Limits) -> Result<CommandOutput, RunnerError>;
}

pub struct ProcessRunner;

/// Read a pipe into a bounded buffer, keeping the total byte count. The
/// pipe is always drained fully so the child never blocks on a full pipe,
/// but only the first `cap` bytes are retained.
fn read_capped(mut pipe: impl Read, cap: usize) -> std::io::Result<(Vec<u8>, u64, bool)> {
    let mut kept = Vec::new();
    let mut total: u64 = 0;
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                if kept.len() + n <= cap {
                    kept.extend_from_slice(&buf[..n]);
                } else {
                    let room = cap.saturating_sub(kept.len());
                    kept.extend_from_slice(&buf[..room]);
                    truncated = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok((kept, total, truncated))
}

#[cfg(unix)]
fn kill_process_group(child: &Child) {
    // The child was spawned with process_group(0), so its process group ID
    // equals its PID. Kill the whole group so grandchildren cannot survive.
    let pgid = child.id() as i32;
    // SAFETY: killpg with a valid pgid and SIGKILL; the child handle is
    // still owned by us and the group was created by us.
    unsafe {
        libc::killpg(pgid, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_process_group(child: &Child) {
    let _ = child.kill();
}

impl Runner for ProcessRunner {
    fn run(&self, spec: &CommandSpec, limits: &Limits) -> Result<CommandOutput, RunnerError> {
        let start = Instant::now();
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Scrub the environment: trusted mode still must not leak caller
        // secrets. PATH and HOME are re-added because elan needs them to
        // resolve the pinned toolchain; everything else is dropped.
        command.env_clear();
        if let Ok(path) = std::env::var("PATH") {
            command.env("PATH", path);
        }
        if let Ok(home) = std::env::var("HOME") {
            command.env("HOME", home);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let mut child = command.spawn().map_err(|source| RunnerError::Spawn {
            program: spec.program.clone(),
            source,
        })?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let cap = limits.max_output_bytes as usize;
        let stdout_handle = std::thread::spawn(move || match stdout_pipe {
            Some(pipe) => read_capped(pipe, cap),
            None => Ok((Vec::new(), 0, false)),
        });
        let stderr_handle = std::thread::spawn(move || match stderr_pipe {
            Some(pipe) => read_capped(pipe, cap),
            None => Ok((Vec::new(), 0, false)),
        });

        let timeout = Duration::from_secs(limits.timeout_seconds.max(1));
        let mut timed_out = false;
        let exit_code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        timed_out = true;
                        kill_process_group(&child);
                        // Reap the direct child after the group kill.
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(source) => {
                    let _ = child.kill();
                    return Err(RunnerError::Wait {
                        program: spec.program.clone(),
                        source,
                    });
                }
            }
        };

        let (stdout, stdout_bytes, out_trunc) = stdout_handle
            .join()
            .unwrap_or(Ok((Vec::new(), 0, false)))
            .unwrap_or((Vec::new(), 0, false));
        let (stderr, stderr_bytes, err_trunc) = stderr_handle
            .join()
            .unwrap_or(Ok((Vec::new(), 0, false)))
            .unwrap_or((Vec::new(), 0, false));

        Ok(CommandOutput {
            exit_code,
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            stdout_bytes,
            stderr_bytes,
            duration: start.elapsed(),
            timed_out,
            output_truncated: out_trunc || err_trunc,
        })
    }
}
