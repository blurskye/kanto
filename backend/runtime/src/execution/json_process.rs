//! One supervised JSON-lines child process. It gets its own process group, a fixed
//! inherited environment and JSON lines in both directions. Reader tasks drain
//! stdout and stderr, and an input task performs the writes, so the owner never
//! waits on a pipe the engine may stop reading. An interrupt or an exit is seen
//! while the engine is still busy.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::VecDeque,
    os::unix::process::CommandExt,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command},
    sync::mpsc,
    task::JoinHandle,
};

/// Bounds one engine frame in memory. Large tool output still reaches the codec;
/// this only stops an unterminated line from exhausting the daemon.
const FRAME_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn validate_frame(frame: &Value) -> Result<()> {
    ensure!(
        serde_json::to_vec(frame)?.len() < FRAME_LIMIT,
        "Engine frame exceeds its bound; nothing was sent."
    );
    Ok(())
}
const DIAGNOSTIC_LINE_LIMIT: usize = 4096;
/// Diagnostic lines kept for a failed run's message.
pub(crate) const DIAGNOSTIC_TAIL: usize = 40;
const FRAME_QUEUE: usize = 64;

pub(crate) struct Process {
    child: Child,
    group: Option<rustix::process::Pid>,
    /// Frames waiting for the input task. Dropping the sender ends the input.
    input: Option<mpsc::UnboundedSender<Vec<u8>>>,
    frames: mpsc::Receiver<Result<Value>>,
    /// Stdout reader, stderr reader and input writer.
    tasks: [JoinHandle<()>; 3],
    diagnostics: Arc<Mutex<VecDeque<String>>>,
}

impl Process {
    /// Starts the engine in its own process group with exactly `environment`.
    pub(crate) fn start(
        executable: &Path,
        arguments: &[String],
        cwd: &Path,
        environment: &[(&str, String)],
    ) -> Result<Self> {
        let mut command = Command::new(executable);
        command
            .args(arguments)
            .current_dir(cwd)
            .env_clear()
            .envs(
                environment
                    .iter()
                    .map(|(name, value)| (*name, value.as_str())),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command.as_std_mut().process_group(0);
        let mut child = command.spawn().context("The engine could not start.")?;
        let group = child
            .id()
            .and_then(|id| rustix::process::Pid::from_raw(id as i32))
            .context("The engine process id is unavailable.")?;
        let input = child.stdin.take().context("Engine input is unavailable.")?;
        let output = child
            .stdout
            .take()
            .context("Engine output is unavailable.")?;
        let error = child
            .stderr
            .take()
            .context("Engine diagnostics are unavailable.")?;
        let (sender, frames) = mpsc::channel(FRAME_QUEUE);
        let (queue, queued) = mpsc::unbounded_channel();
        let diagnostics = Arc::new(Mutex::new(VecDeque::with_capacity(DIAGNOSTIC_TAIL)));
        let tasks = [
            tokio::spawn(read_frames(output, sender)),
            tokio::spawn(read_diagnostics(error, diagnostics.clone())),
            tokio::spawn(write_frames(input, queued)),
        ];
        Ok(Self {
            child,
            group: Some(group),
            input: Some(queue),
            frames,
            tasks,
            diagnostics,
        })
    }

    /// Queues one JSON frame for the engine's input. The write happens on the
    /// input task, so an engine that stops reading cannot hold up its owner: Stop
    /// and the kill deadline are still observed. A frame lost to a broken input
    /// leaves its outcome unknown, so the caller must not replay it.
    pub(crate) async fn send(&mut self, frame: &Value) -> Result<()> {
        let input = self.input.as_ref().context("Engine input is closed.")?;
        validate_frame(frame)?;
        let mut bytes = serde_json::to_vec(frame).context("Engine frame could not be encoded.")?;
        bytes.push(b'\n');
        input
            .send(bytes)
            .map_err(|_| anyhow::anyhow!("Engine input is closed; outcome unknown."))
    }

    /// The next engine frame, or `None` once the engine closed its output.
    pub(crate) async fn next_frame(&mut self) -> Option<Result<Value>> {
        self.frames.recv().await
    }

    /// Ends the engine's input once queued frames are written. An engine that
    /// reads until EOF exits then.
    pub(crate) fn close_input(&mut self) {
        self.input.take();
    }

    /// Closes the input, gives the engine `grace` to exit, then kills its
    /// process group. The group also holds tool processes the engine left
    /// running, so a leader that already exited is still cleaned up.
    pub(crate) async fn shutdown(&mut self, grace: Duration) {
        self.close_input();
        if tokio::time::timeout(grace, self.child.wait())
            .await
            .is_err()
        {
            self.kill_group();
            let _ = self.child.wait().await;
        }
        self.kill_group();
        // Readers must finish through next_frame(), including a frame currently
        // waiting for channel capacity. Killing the child closes their pipes.
        self.tasks[2].abort();
    }

    /// The last diagnostic lines, for a failed run's message.
    pub(crate) fn diagnostic_tail(&self) -> String {
        self.diagnostics
            .lock()
            .map(|lines| lines.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    fn kill_group(&mut self) {
        if let Some(group) = self.group.take() {
            // ESRCH means the group already ended; there is nothing left to kill.
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
    }

    fn stop_tasks(&self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // An owner that is dropped on cancellation or shutdown must not leave
        // its tool processes running.
        self.kill_group();
        let _ = self.child.start_kill();
        self.stop_tasks();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_preserves_frames_waiting_for_channel_capacity() {
        let root = std::env::temp_dir().join(format!("kanto-frames-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let mut process = Process::start(Path::new("/bin/sh"), &["-c".into(),
            "i=0; while [ $i -lt 128 ]; do printf '{\"index\":%s}\\n' \"$i\"; i=$((i+1)); done; : > ready; read line".into()], &root, &[]).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !root.join("ready").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        process.shutdown(Duration::ZERO).await;
        let mut count = 0;
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(frame) = process.next_frame().await {
                assert_eq!(frame.unwrap()["index"], count);
                count += 1;
            }
        })
        .await
        .unwrap();
        assert_eq!(count, 128);
        drop(process);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Writes queued frames in order. Dropping the owner's queue ends the input,
/// which lets an engine that reads until EOF exit. A failed write ends the task,
/// and later sends then fail.
async fn write_frames(mut input: ChildStdin, mut queued: mpsc::UnboundedReceiver<Vec<u8>>) {
    while let Some(bytes) = queued.recv().await {
        if input.write_all(&bytes).await.is_err() || input.flush().await.is_err() {
            return;
        }
    }
}

/// Forwards complete JSON lines. A malformed or oversized frame is reported once
/// and ends the stream; a clean end of output just closes the channel.
async fn read_frames(output: ChildStdout, sender: mpsc::Sender<Result<Value>>) {
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        let frame = match read_line(&mut reader, &mut line, FRAME_LIMIT).await {
            Ok(false) => return,
            Ok(true) => serde_json::from_slice::<Value>(&line)
                .context("Engine output is not a JSON frame; outcome unknown."),
            Err(error) => Err(error),
        };
        line.clear();
        let failed = frame.is_err();
        if sender.send(frame).await.is_err() || failed {
            return;
        }
    }
}

/// Appends one newline-terminated line to `line`, without the newline. Returns
/// false at a clean end of stream; an unterminated tail is a truncated frame.
async fn read_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    line: &mut Vec<u8>,
    limit: usize,
) -> Result<bool> {
    loop {
        let available = reader
            .fill_buf()
            .await
            .context("Engine output read failed; outcome unknown.")?;
        if available.is_empty() {
            ensure!(
                line.is_empty(),
                "Engine output ended inside a frame; outcome unknown."
            );
            return Ok(false);
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let content = newline.unwrap_or(available.len());
        ensure!(
            line.len() + content <= limit,
            "Engine output frame exceeds its bound; outcome unknown."
        );
        line.extend_from_slice(&available[..content]);
        let consumed = newline.map_or(available.len(), |at| at + 1);
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(true);
        }
    }
}

/// Keeps the last lines of stderr. Each line is truncated, never buffered
/// without bound.
async fn read_diagnostics(error: ChildStderr, tail: Arc<Mutex<VecDeque<String>>>) {
    let mut reader = BufReader::new(error);
    let mut line = Vec::new();
    loop {
        line.clear();
        match read_truncated_line(&mut reader, &mut line).await {
            Ok(true) => {}
            Ok(false) | Err(_) => return,
        }
        if let Ok(mut lines) = tail.lock() {
            if lines.len() == DIAGNOSTIC_TAIL {
                lines.pop_front();
            }
            lines.push_back(String::from_utf8_lossy(&line).into_owned());
        }
    }
}

/// Reads one line, keeping at most `DIAGNOSTIC_LINE_LIMIT` bytes of it. Returns
/// false at the end of the stream.
async fn read_truncated_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    line: &mut Vec<u8>,
) -> std::io::Result<bool> {
    let mut read_any = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(read_any);
        }
        read_any = true;
        let newline = available.iter().position(|byte| *byte == b'\n');
        let content = newline.unwrap_or(available.len());
        let room = DIAGNOSTIC_LINE_LIMIT.saturating_sub(line.len());
        line.extend_from_slice(&available[..content.min(room)]);
        let consumed = newline.map_or(available.len(), |at| at + 1);
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(true);
        }
    }
}
