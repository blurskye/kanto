//! A shell may only pass its fixed startup gate after its systemd scope and
//! cgroup-v2 limits are observed. No fallback to a bare child/process group.
use super::super::command::{home_and_path, settle_scope, supervisor, system_tool, SAFE_PATH};
use anyhow::{ensure, Context, Result};
use kanto_contracts::projects::terminal::TerminalSize;
use portable_pty::{CommandBuilder, PtySize};
use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, BorrowedFd},
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct Pty {
    pub master: Box<dyn portable_pty::MasterPty + Send>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: Box<dyn portable_pty::Child + Send + Sync>,
    pub unit: String,
    pub systemctl: PathBuf,
    pub cleanup: bool,
    // The inherited cwd descriptor is retained even after a directory rename.
    pub _directory: File,
}
pub(super) fn size(value: TerminalSize) -> PtySize {
    PtySize {
        rows: value.rows,
        cols: value.cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}
impl Pty {
    pub fn spawn(
        directory: File,
        dimensions: TerminalSize,
        shell: Option<kanto_contracts::configuration::EditorCommand>,
    ) -> Result<Self> {
        let shell = shell.unwrap_or(kanto_contracts::configuration::EditorCommand {
            executable: "/bin/sh".into(),
            arguments: vec!["-i".into()],
        });
        ensure!(shell.valid(), "Saved shell executable/argv is invalid");
        ensure!(
            rustix::process::getuid().as_raw() != 0
                && rustix::process::getuid() == rustix::process::geteuid(),
            "Terminal requires non-root, non-setuid runtime"
        );
        ensure!(
            directory.metadata()?.is_dir(),
            "Terminal directory unavailable"
        );
        let systemd_run = system_tool("systemd-run")?;
        let systemctl = system_tool("systemctl")?;
        let unit = format!("kanto-terminal-{:032x}.scope", rand::random::<u128>());
        let pair = portable_pty::native_pty_system().openpty(size(dimensions))?;
        let fd = pair
            .master
            .as_raw_fd()
            .context("Linux PTY descriptor unavailable")?;
        // SAFETY: borrowed only for these fcntl calls; master retains ownership.
        let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
        let flags = rustix::fs::fcntl_getfl(borrowed)?;
        rustix::fs::fcntl_setfl(borrowed, flags | rustix::fs::OFlags::NONBLOCK)?;
        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let mut command = CommandBuilder::new(systemd_run);
        command.env_clear();
        let uid = rustix::process::getuid().as_raw();
        // Share command lookup and the owner's writable home, never credential variables.
        let (home, path) = home_and_path();
        command.env("PATH", path);
        command.env("HOME", home);
        command.env("SHELL", &shell.executable);
        command.env("TERM", "xterm-256color");
        command.env("LANG", "C.UTF-8");
        command.env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"));
        command.env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path=/run/user/{uid}/bus"),
        );
        command.umask(Some(0o077));
        command.cwd(format!("/proc/self/fd/{}", directory.as_raw_fd()));
        command.args([
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--expand-environment=no",
        ]);
        command.arg(format!("--unit={unit}"));
        command.args([
            "--property=MemoryMax=2147483648",
            "--property=MemorySwapMax=0",
            "--property=TasksMax=128",
            "--property=CPUQuota=200%",
            "--property=TimeoutStopSec=1",
            "--property=RuntimeMaxSec=86405",
            "--",
            "/bin/sh",
            "-c",
            "unset XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS; kill -STOP $$; exec \"$@\"",
            "kanto-terminal-gate",
        ]);
        // Saved values are positional argv, never interpolated into gate code.
        command.arg(shell.executable);
        command.args(shell.arguments);
        let child = pair.slave.spawn_command(command)?;
        drop(pair.slave);
        Ok(Self {
            master: pair.master,
            reader,
            writer,
            child,
            unit,
            systemctl,
            cleanup: false,
            _directory: directory,
        })
    }
    pub async fn gate_ready(systemctl: PathBuf, unit: String) -> Result<bool> {
        // Does NOT release the gate. Caller rechecks authority after this await.
        let output = tokio::time::timeout(
            Duration::from_secs(1),
            supervisor(&systemctl)
                .args([
                    "--user",
                    "show",
                    "--property=ActiveState",
                    "--property=ControlGroup",
                    "--property=MemoryMax",
                    "--property=MemorySwapMax",
                    "--property=TasksMax",
                    &unit,
                ])
                .output(),
        )
        .await??;
        ensure!(
            output.status.success() && output.stdout.len() <= 8192,
            "Scope status unavailable"
        );
        let text = std::str::from_utf8(&output.stdout)?;
        if !text.lines().any(|v| v == "ActiveState=active") {
            return Ok(false);
        }
        for property in ["MemoryMax=2147483648", "MemorySwapMax=0", "TasksMax=128"] {
            ensure!(
                text.lines().any(|v| v == property),
                "Scope resource enforcement unavailable"
            );
        }
        let group = text
            .lines()
            .find_map(|s| s.strip_prefix("ControlGroup="))
            .context("Scope cgroup unavailable")?;
        ensure!(
            group.starts_with('/') && !group.contains("..") && !group.is_empty(),
            "Invalid scope cgroup"
        );
        let root = Path::new("/sys/fs/cgroup").join(group.trim_start_matches('/'));
        ensure!(
            root.join("cgroup.events").is_file(),
            "cgroup-v2 supervision required"
        );
        let processes = std::fs::read_to_string(root.join("cgroup.procs"))?;
        ensure!(processes.len() <= 8192, "Scope process list exceeded bound");
        for pid in processes.lines() {
            let pid: u32 = pid.parse()?;
            let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
            if status.lines().any(|line| line.starts_with("State:\tT")) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub async fn release_gate(systemctl: PathBuf, unit: String) -> Result<()> {
        let output = tokio::time::timeout(
            Duration::from_secs(1),
            supervisor(&systemctl)
                .args(["--user", "kill", "--kill-whom=all", "--signal=CONT", &unit])
                .status(),
        )
        .await??;
        ensure!(output.success(), "Shell gate could not be released");
        Ok(())
    }
    pub async fn settle(&mut self) -> bool {
        let empty = settle_scope(&self.systemctl, &self.unit).await;
        if empty && matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let reaped = matches!(self.child.try_wait(), Ok(Some(_)));
        self.cleanup = empty && reaped;
        self.cleanup
    }
}
impl Drop for Pty {
    fn drop(&mut self) {
        if self.cleanup {
            return;
        }
        // Forced lifecycle abort cannot strand a stopped gate or running shell.
        // Best-effort, bounded physical stop; it NEVER sets cleanup_confirmed.
        // Normal explicit-close/shutdown path awaits authoritative settle above.
        let uid = rustix::process::getuid().as_raw();
        if let Ok(mut cleanup) = std::process::Command::new(&self.systemctl)
            .env_clear()
            .env("PATH", SAFE_PATH)
            .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path=/run/user/{uid}/bus"),
            )
            .args([
                "--user",
                "kill",
                "--kill-whom=all",
                "--signal=KILL",
                &self.unit,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let deadline = std::time::Instant::now() + Duration::from_secs(1);
            while matches!(cleanup.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = cleanup.kill();
            let _ = cleanup.wait();
        }
        let _ = self.child.kill();
        // Child::kill only signals/HUPs on portable-pty; do not claim a join.
        let _ = self.child.try_wait();
    }
}
