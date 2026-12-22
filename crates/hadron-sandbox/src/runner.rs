use hadron_core::{HadronError, LandlockStatus, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub exit_ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone)]
pub struct SandboxCommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub shared_target_dir: PathBuf,
    pub extra_readonly_paths: Vec<PathBuf>,
    pub proptest_cases: Option<u32>,
    pub timeout: Duration,
    pub enable_landlock: bool,
}

/// Probes whether the host Linux kernel supports Landlock filesystem enforcement.
pub fn detect_landlock_status(enable_landlock: bool) -> LandlockStatus {
    if !enable_landlock {
        return LandlockStatus::DisabledByConfig;
    }
    #[cfg(target_os = "linux")]
    {
        use landlock::{ABI, Access, AccessFs, Ruleset, RulesetAttr};
        let abi = ABI::V4;
        match Ruleset::default()
            .handle_access(AccessFs::from_all(abi))
            .and_then(|r| r.create())
        {
            Ok(_) => LandlockStatus::Enforced { abi_version: 4 },
            Err(e) => LandlockStatus::Unsupported {
                reason: e.to_string(),
            },
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        LandlockStatus::Unsupported {
            reason: "Landlock is only supported on Linux kernels >= 5.13".to_string(),
        }
    }
}

/// Executes a child command with sanitized environment (`env_clear`), process-group timeout SIGKILL,
/// and rootless Linux Landlock filesystem containment.
pub async fn run_sandboxed_command(spec: &SandboxCommandSpec) -> Result<CommandOutput> {
    let ephem_tmp = tempfile::Builder::new()
        .prefix("hadron-orbit-")
        .tempdir()
        .map_err(|e| HadronError::Sandbox(format!("failed creating orbit TMPDIR: {e}")))?;
    let tmp_path = ephem_tmp.path().to_path_buf();

    std::fs::create_dir_all(&spec.shared_target_dir)?;
    let abs_target_dir = std::fs::canonicalize(&spec.shared_target_dir)
        .unwrap_or_else(|_| spec.shared_target_dir.clone());
    let abs_cwd = std::fs::canonicalize(&spec.cwd).unwrap_or_else(|_| spec.cwd.clone());

    let path_env =
        std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_string());
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let cargo_home = std::env::var("CARGO_HOME")
        .ok()
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".cargo")));
    let rustup_home = std::env::var("RUSTUP_HOME")
        .ok()
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".rustup")));

    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&abs_cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Invariant D7: strip ALL parent environment variables (API keys, tokens, SSH sockets).
        .env_clear()
        .env("PATH", &path_env)
        .env("CARGO_TARGET_DIR", &abs_target_dir)
        .env("TMPDIR", &tmp_path)
        .env("CARGO_TERM_COLOR", "never");

    if let Some(ch) = &cargo_home {
        cmd.env("CARGO_HOME", ch);
    }
    if let Some(rh) = &rustup_home {
        cmd.env("RUSTUP_HOME", rh);
    }
    if let Some(cases) = spec.proptest_cases {
        cmd.env("PROPTEST_CASES", cases.to_string());
    }
    if let Ok(rustflags) = std::env::var("RUSTFLAGS") {
        cmd.env("RUSTFLAGS", rustflags);
    }

    #[cfg(unix)]
    {
        // Put child into its own process group so timeout kills the entire cargo/rustc/test tree.
        cmd.process_group(0);
    }

    #[cfg(target_os = "linux")]
    if spec.enable_landlock {
        let ro_paths = build_readonly_paths(rustup_home.as_deref(), &spec.extra_readonly_paths);
        let rw_paths =
            build_readwrite_paths(&abs_cwd, &abs_target_dir, &tmp_path, cargo_home.as_deref());

        // SAFETY: `apply_landlock_in_child` performs only Landlock fd/syscall setup before `exec`
        // without spawning threads or mutating shared process state.
        unsafe {
            cmd.pre_exec(move || apply_landlock_in_child(&ro_paths, &rw_paths));
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| HadronError::Sandbox(format!("failed spawning '{}': {e}", spec.program)))?;

    let mut stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| HadronError::Sandbox("missing child stdout pipe".to_string()))?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| HadronError::Sandbox("missing child stderr pipe".to_string()))?;

    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).into_owned()
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).into_owned()
    });

    let wait_res = tokio::time::timeout(spec.timeout, child.wait()).await;

    match wait_res {
        Ok(Ok(status)) => {
            let stdout = stdout_task.await.unwrap_or_default();
            let stderr = stderr_task.await.unwrap_or_default();
            Ok(CommandOutput {
                exit_ok: status.success(),
                exit_code: status.code(),
                timed_out: false,
                stdout,
                stderr,
            })
        }
        Ok(Err(e)) => Err(HadronError::Sandbox(format!(
            "error waiting for '{}': {e}",
            spec.program
        ))),
        Err(_) => {
            #[cfg(target_os = "linux")]
            if let Some(pid) = child.id() {
                use nix::sys::signal::{Signal, killpg};
                use nix::unistd::Pid;
                let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
            }
            let _ = child.kill().await;
            let stdout = stdout_task.await.unwrap_or_default();
            let stderr = stderr_task.await.unwrap_or_default();
            Ok(CommandOutput {
                exit_ok: false,
                exit_code: None,
                timed_out: true,
                stdout,
                stderr,
            })
        }
    }
}

#[cfg(target_os = "linux")]
fn build_readonly_paths(rustup_home: Option<&Path>, extra_ro: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths = vec![
        PathBuf::from("/usr"),
        PathBuf::from("/bin"),
        PathBuf::from("/sbin"),
        PathBuf::from("/lib"),
        PathBuf::from("/lib32"),
        PathBuf::from("/lib64"),
        PathBuf::from("/etc"),
        PathBuf::from("/proc"),
        PathBuf::from("/sys"),
    ];
    if let Some(rh) = rustup_home {
        paths.push(rh.to_path_buf());
    }
    paths.extend(extra_ro.iter().cloned());
    paths
}

#[cfg(target_os = "linux")]
fn build_readwrite_paths(
    cwd: &Path,
    shared_target_dir: &Path,
    tmp_dir: &Path,
    cargo_home: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths = vec![
        PathBuf::from("/dev"),
        cwd.to_path_buf(),
        shared_target_dir.to_path_buf(),
        tmp_dir.to_path_buf(),
    ];
    if let Some(ch) = cargo_home {
        paths.push(ch.to_path_buf());
    }
    paths
}

#[cfg(target_os = "linux")]
fn apply_landlock_in_child(ro_paths: &[PathBuf], rw_paths: &[PathBuf]) -> std::io::Result<()> {
    use landlock::{
        ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, path_beneath_rules,
    };

    let abi = ABI::V4;
    let ruleset = match Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .and_then(|r| r.create())
    {
        Ok(created) => created,
        // Graceful fallback when running inside container/kernel without Landlock enabled.
        Err(_) => return Ok(()),
    };

    let res = ruleset
        .add_rules(path_beneath_rules(ro_paths, AccessFs::from_read(abi)))
        .and_then(|r| r.add_rules(path_beneath_rules(rw_paths, AccessFs::from_all(abi))))
        .and_then(|r| r.restrict_self());

    match res {
        Ok(_) => Ok(()),
        Err(e) => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("landlock restrict_self failed: {e}"),
        )),
    }
}
