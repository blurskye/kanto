//! A private, timer-paced null sink. No host sound devices or default modules are loaded.
use anyhow::{ensure, Context, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

pub(crate) struct Server {
    child: Child,
}

impl Server {
    pub(crate) async fn start(directory: &Path) -> Result<Self> {
        let executable = match super::packaged_root() {
            Some(root) => root.join("bin/pulseaudio"),
            None => super::find_executable("pulseaudio")
                .context("Browser sessions need PulseAudio on this runtime.")?,
        };
        let socket = directory.join("native");
        ensure!(
            socket.as_os_str().len() < 100
                && !directory.to_string_lossy().contains(char::is_whitespace),
            "The browser audio socket path is too long or contains spaces."
        );
        // ALSA fallback must not load the host configuration or hardware PCMs.
        std::fs::write(directory.join("alsa.conf"), "pcm.!default { type null }\n")?;
        std::fs::write(
            directory.join("daemon.conf"),
            "daemonize = no\nsystem-instance = no\nuse-pid-file = no\nexit-idle-time = -1\nfail = yes\n",
        )?;
        std::fs::write(
            directory.join("client.conf"),
            format!(
                "autospawn = no\ndefault-server = unix:{}\n",
                socket.display()
            ),
        )?;
        let child = Command::new(executable)
            .args([
                "--daemonize=no",
                "--system=no",
                "--use-pid-file=no",
                "--exit-idle-time=-1",
                "--fail=yes",
                "-n",
                "--load=module-null-sink sink_name=browser rate=48000 channels=2",
                &format!(
                    "--load=module-native-protocol-unix socket={} auth-anonymous=1",
                    socket.display()
                ),
            ])
            .env_clear()
            .env("HOME", directory)
            .env("XDG_RUNTIME_DIR", directory)
            .env("PULSE_RUNTIME_PATH", directory)
            .env("PULSE_STATE_PATH", directory)
            .env("PULSE_CONFIG_PATH", directory)
            .env("PULSE_CONFIG", directory.join("daemon.conf"))
            .env("PULSE_CLIENTCONFIG", directory.join("client.conf"))
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("The private browser audio server could not start.")?;
        // Child's kill_on_drop also covers cancellation and failed browser startup.
        let mut server = Self { child };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = server.child.try_wait()? {
                anyhow::bail!("The private browser audio server stopped with {status}.");
            }
            if socket.exists() {
                return Ok(server);
            }
            ensure!(
                tokio::time::Instant::now() < deadline,
                "The private browser audio server did not open its socket in time."
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub(crate) async fn stopped(&mut self) {
        let _ = self.child.wait().await;
    }

    pub(crate) async fn shutdown(&mut self) {
        let _ = self.child.kill().await;
    }
}
