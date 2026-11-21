//! Bounded, interleaved command output and one-second monitor batches.
use super::*;
use kanto_contracts::tools::project::JobNotify;
use std::{io::SeekFrom, path::PathBuf, time::Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
const KEEP: usize = 4 * 1024 * 1024;
const LIMIT: usize = 8 * 1024 * 1024;
const READ: usize = 64 * 1024;

#[cfg(test)]
mod tests;

pub(crate) struct Output {
    pub(super) database: Database,
    job: BackgroundJob,
    path: PathBuf,
    pub(super) lock: tokio::sync::Mutex<()>,
    lines: Mutex<Lines>,
    pub(super) changed: tokio::sync::Notify,
}
struct Lines {
    window: Instant,
    sent: usize,
    pending: Vec<String>,
    skipped: usize,
}
impl Output {
    pub(super) async fn create(
        database: Database,
        job: BackgroundJob,
        path: PathBuf,
    ) -> Result<Arc<Self>> {
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        options.open(&path).await?;
        Ok(Arc::new(Self {
            database,
            job,
            path,
            lock: Default::default(),
            changed: Default::default(),
            lines: Mutex::new(Lines {
                window: Instant::now(),
                sent: 0,
                pending: Vec::new(),
                skipped: 0,
            }),
        }))
    }
    pub(crate) async fn append(&self, bytes: &[u8]) -> Result<()> {
        let _lock = self.lock.lock().await;
        let mut file = tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.path)
            .await?;
        let size = file.seek(SeekFrom::End(0)).await?;
        file.write_all(bytes).await?;
        file.flush().await?;
        let size = size + bytes.len() as u64;
        if size > LIMIT as u64 {
            // Retain the old bytes until the new logical origin has been saved.
            // A transient database error must not pair a truncated log with its old cursor.
            let stored = queries::get(&self.database, self.job.chat_id, &self.job.id).await?;
            file.seek(SeekFrom::Start(0)).await?;
            let mut original = Vec::new();
            file.read_to_end(&mut original).await?;
            let rotated = async {
                file.seek(SeekFrom::Start(0)).await?;
                file.write_all(&original[original.len() - KEEP..]).await?;
                file.set_len(KEEP as u64).await?;
                file.flush().await?;
                queries::set_output_start(
                    &self.database,
                    &self.job.id,
                    stored.output_start + (size - KEEP as u64) as i64,
                )
                .await
            }
            .await;
            if let Err(error) = rotated {
                file.seek(SeekFrom::Start(0)).await?;
                file.write_all(&original).await?;
                file.set_len(size).await?;
                file.flush().await?;
                return Err(error);
            }
        }
        if self.job.notify == JobNotify::Lines {
            let mut lines = self
                .lines
                .lock()
                .map_err(|_| anyhow::anyhow!("Command monitor unavailable"))?;
            for line in String::from_utf8_lossy(bytes).lines() {
                if lines.sent + lines.pending.len() < 200 {
                    lines.pending.push(line.chars().take(1024).collect());
                } else {
                    lines.skipped += 1;
                }
            }
        }
        self.changed.notify_waiters();
        Ok(())
    }
    pub(super) async fn report_lines(&self, final_batch: bool) -> Result<()> {
        // Only the job owner reports. Appenders may add lines while publication waits,
        // but confirmed batches alone are removed from the front of the queue.
        loop {
            let batch: Vec<String> = self
                .lines
                .lock()
                .map_err(|_| anyhow::anyhow!("Command monitor unavailable"))?
                .pending
                .iter()
                .take(50)
                .cloned()
                .collect();
            if batch.is_empty() {
                break;
            }
            let message = format!(
                "Background command {} output:\n{}",
                self.job.id,
                batch.join("\n")
            );
            queries::publish(&self.database, &self.job.id, &message).await?;
            let mut lines = self
                .lines
                .lock()
                .map_err(|_| anyhow::anyhow!("Command monitor unavailable"))?;
            lines.pending.drain(..batch.len());
            lines.sent += batch.len();
        }
        let reset = {
            let lines = self
                .lines
                .lock()
                .map_err(|_| anyhow::anyhow!("Command monitor unavailable"))?;
            (final_batch || lines.window.elapsed() >= Duration::from_secs(60))
                .then_some(lines.skipped)
        };
        if let Some(skipped) = reset {
            if skipped > 0 {
                let message = format!(
                    "Background command {}: {} more lines; read them with command_output",
                    self.job.id, skipped
                );
                queries::publish(&self.database, &self.job.id, &message).await?;
            }
            let mut lines = self
                .lines
                .lock()
                .map_err(|_| anyhow::anyhow!("Command monitor unavailable"))?;
            lines.window = Instant::now();
            lines.sent = 0;
            lines.skipped -= skipped;
        }
        Ok(())
    }
    pub(super) async fn tail(&self) -> Result<String> {
        let _lock = self.lock.lock().await;
        tail_file(&self.path).await
    }
}
pub(super) async fn tail_file(path: &Path) -> Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let len = file.metadata().await?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(READ as u64)))
        .await?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).await?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<_> = text.lines().collect();
    Ok(lines[lines.len().saturating_sub(40)..].join("\n"))
}
pub(super) async fn read_file(
    stored: &queries::StoredJob,
    offset: Option<i64>,
) -> Result<(Vec<u8>, i64)> {
    let mut file = tokio::fs::File::open(&stored.output_path).await?;
    let len = file.metadata().await?.len() as i64;
    let end = stored.output_start + len;
    let requested = offset.unwrap_or(stored.output_start);
    let start = requested
        .max(stored.output_start)
        .max(end - READ as i64)
        .min(end);
    let skipped = start.saturating_sub(requested);
    file.seek(SeekFrom::Start((start - stored.output_start) as u64))
        .await?;
    let mut bytes = Vec::new();
    file.take(READ as u64).read_to_end(&mut bytes).await?;
    let complete = super::super::complete_utf8_len(&bytes);
    let end = end - (bytes.len() - complete) as i64;
    bytes.truncate(complete);
    if skipped > 0 {
        let mut shown =
            format!("[Skipped {skipped} bytes of command output before this tail.]\n").into_bytes();
        shown.extend(bytes);
        bytes = shown;
    }
    Ok((bytes, end))
}
