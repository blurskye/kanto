use super::*;
use crate::storage::db::test_support;

async fn fixture() -> (test_support::Fixture, Arc<Output>) {
    let fixture = test_support::Fixture::sqlite().await;
    test_support::seed_user(&fixture.database, "owner").await;
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &fixture.database,
        "run",
        1,
        "{}",
    )
    .await
    .unwrap();
    let job = BackgroundJob {
        id: "job-output-test".into(),
        chat_id: 1,
        started_by_run_id: "run".into(),
        command: "test".into(),
        cwd: ".".into(),
        notify: JobNotify::Lines,
        status: "running".into(),
        exit_code: None,
        started_at: 1,
        ended_at: None,
    };
    let path = fixture.root.join("output.log");
    let output = Output::create(fixture.database.clone(), job.clone(), path.clone())
        .await
        .unwrap();
    queries::insert(&fixture.database, &job, path.to_str().unwrap(), "owner")
        .await
        .unwrap();
    (fixture, output)
}

#[tokio::test]
async fn unread_tail_and_rotation_gaps_are_explicit() {
    let (fixture, output) = fixture().await;
    output.append(&vec![b'x'; READ * 2]).await.unwrap();
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    let (bytes, end) = read_file(&stored, None).await.unwrap();
    assert!(bytes.starts_with(format!("[Skipped {READ} bytes").as_bytes()));
    assert_eq!(end, (READ * 2) as i64);
    output.append(&vec![b'y'; LIMIT]).await.unwrap();
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    let (bytes, _) = read_file(&stored, None).await.unwrap();
    assert!(bytes.starts_with(b"[Skipped "));
    assert!(stored.output_start > 0);
}

#[tokio::test]
async fn newline_heavy_capture_preserves_bytes_and_monitor_limits() {
    let (fixture, output) = fixture().await;
    let bytes = b"x\n".repeat(100_000);
    let mut pending = Vec::new();
    let captured = tokio::time::timeout(
        Duration::from_secs(10),
        super::super::super::capture_job_pipe(Some(bytes.as_slice()), &output, &mut pending),
    )
    .await
    .unwrap();
    assert!(captured.is_ok());
    assert!(pending.is_empty());
    assert_eq!(tokio::fs::read(&output.path).await.unwrap(), bytes);
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    let (first, end) = read_file(&stored, Some(0)).await.unwrap();
    assert_eq!(read_file(&stored, Some(0)).await.unwrap(), (first, end));
    assert!(read_file(&stored, Some(end)).await.unwrap().0.is_empty());
    let lines = output.lines.lock().unwrap();
    assert_eq!(lines.pending.len(), 200);
    assert_eq!(lines.skipped, 99_800);
}

#[tokio::test]
async fn failed_publication_retains_pending_lines_for_retry() {
    let (fixture, output) = fixture().await;
    output.append(b"one\ntwo\n").await.unwrap();
    sqlx::query("create trigger fail_report before insert on root_reports begin select raise(abort, 'temporary failure'); end")
        .execute(fixture.database.sqlite_pool().unwrap()).await.unwrap();
    assert!(output.report_lines(false).await.is_err());
    assert_eq!(output.lines.lock().unwrap().pending, ["one", "two"]);
    assert_eq!(output.lines.lock().unwrap().sent, 0);
    sqlx::query("drop trigger fail_report")
        .execute(fixture.database.sqlite_pool().unwrap())
        .await
        .unwrap();
    output.report_lines(false).await.unwrap();
    output.report_lines(false).await.unwrap();
    assert!(output.lines.lock().unwrap().pending.is_empty());
    let count: i64 = sqlx::query_scalar("select count(*) from root_reports where job_id=$1")
        .bind(&output.job.id)
        .fetch_one(fixture.database.sqlite_pool().unwrap())
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn failed_rotation_keeps_new_output_readable() {
    let (fixture, output) = fixture().await;
    output.append(&vec![b'x'; LIMIT]).await.unwrap();
    sqlx::query("create trigger fail_rotation before update of output_start on background_jobs begin select raise(abort, 'temporary failure'); end")
        .execute(fixture.database.sqlite_pool().unwrap()).await.unwrap();
    assert!(output.append(b"new output\n").await.is_err());
    sqlx::query("drop trigger fail_rotation")
        .execute(fixture.database.sqlite_pool().unwrap())
        .await
        .unwrap();
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    let (bytes, end) = read_file(&stored, Some(LIMIT as i64)).await.unwrap();
    assert_eq!(bytes, b"new output\n");
    assert_eq!(end, LIMIT as i64 + 11);
    output.append(b"more\n").await.unwrap();
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    let (bytes, _) = read_file(&stored, Some(LIMIT as i64)).await.unwrap();
    assert_eq!(bytes, b"new output\nmore\n");
}

#[tokio::test]
async fn split_unicode_waits_for_completion_in_reads_and_capture() {
    use tokio::io::AsyncWriteExt;
    let (fixture, output) = fixture().await;
    // A read during a partial UTF-8 write must not consume the leading byte.
    output.append(b"a\xe7").await.unwrap();
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    let (bytes, end) = read_file(&stored, None).await.unwrap();
    assert_eq!(bytes, b"a");
    // A discarded result can be read again with the same cursor.
    assert_eq!(read_file(&stored, None).await.unwrap().0, b"a");
    output.append(b"\x95\x8c\n").await.unwrap();
    let stored = queries::get(&fixture.database, 1, &output.job.id)
        .await
        .unwrap();
    assert_eq!(
        read_file(&stored, Some(end)).await.unwrap().0,
        "界\n".as_bytes()
    );

    output.lines.lock().unwrap().pending.clear();
    let (mut writer, reader) = tokio::io::duplex(16384);
    let captured = output.clone();
    let capture = tokio::spawn(async move {
        super::super::super::capture_job_pipe(Some(reader), &captured, &mut Vec::new())
            .await
            .is_ok()
    });
    let mut first = vec![b'x'; 8191];
    first.push(0xe7);
    writer.write_all(&first).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while std::fs::metadata(&output.path).unwrap().len() < 8196 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    // A different stream may publish between chunks without splitting the character.
    output.append(b"stderr\n").await.unwrap();
    writer.write_all(b"\x95\x8c\n").await.unwrap();
    drop(writer);
    assert!(capture.await.unwrap());
    let bytes = std::fs::read(&output.path).unwrap();
    assert!(std::str::from_utf8(&bytes)
        .unwrap()
        .ends_with("stderr\n界\n"));
    let lines = output.lines.lock().unwrap();
    assert!(lines.pending.iter().any(|line| line == "界"));
    assert!(lines.pending.iter().all(|line| !line.contains('\u{fffd}')));
}
