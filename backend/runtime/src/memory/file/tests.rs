use super::*;

/// A fresh folder under the system temp directory, holding one memory file.
fn scratch(name: &str) -> (PathBuf, PathBuf) {
    let root =
        std::env::temp_dir().join(format!("kanto-memory-file-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let file = root.join("memory").join("user-1").join(FILE_NAME);
    (root, file)
}

#[test]
fn edits_recheck_authority_after_waiting_for_the_lock() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let (root, file) = scratch("revoked-writer");
    save(&file, "original", || Ok(())).unwrap();
    for operation in ["save", "update", "forget", "replace"] {
        let held = edit_lock();
        let live = Arc::new(AtomicBool::new(true));
        let authority = live.clone();
        let path = file.clone();
        let (entered, waiting) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            entered.send(()).unwrap();
            let check = || {
                anyhow::ensure!(authority.load(Ordering::Acquire), "revoked");
                Ok(())
            };
            match operation {
                "save" => save(&path, "new", check),
                "update" => update(&path, "original", "new", check),
                "forget" => forget(&path, "original", check),
                _ => replace_if_unchanged(&path, "- original\n", "new", check),
            }
        });
        waiting.recv().unwrap();
        live.store(false, Ordering::Release);
        drop(held);
        assert!(worker.join().unwrap().is_err());
        assert_eq!(read(&file).unwrap(), "- original\n");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_creates_the_file_and_appends_bullet_lines() {
    let (root, file) = scratch("save");
    assert_eq!(read(&file).unwrap(), "");
    save(&file, "Prefers tabs over spaces", || Ok(())).unwrap();
    save(&file, "- Lives in Oslo\n", || Ok(())).unwrap();
    assert_eq!(
        read(&file).unwrap(),
        "- Prefers tabs over spaces\n- Lives in Oslo\n"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn growing_edits_respect_the_editor_limit_but_oversized_files_can_shrink() {
    let (root, file) = scratch("size-limit");
    let boundary = format!("{}\n- unique\n", "x".repeat(MAX_FILE_BYTES - 10));
    assert_eq!(boundary.len(), MAX_FILE_BYTES);
    replace_if_unchanged(&file, "", &boundary, || Ok(())).unwrap();
    assert!(save(&file, "overflow", || Ok(())).is_err());
    assert!(update(&file, "unique", "longer unique", || Ok(())).is_err());
    assert_eq!(read(&file).unwrap(), boundary);

    let oversized = format!("{boundary}- extra\n");
    std::fs::write(&file, &oversized).unwrap();
    update(&file, "unique", "short", || Ok(())).unwrap();
    assert_eq!(
        read(&file).unwrap(),
        oversized.replacen("unique", "short", 1)
    );
    let before = read(&file).unwrap();
    let shorter = before.replacen(&"x".repeat(10), "x", 1);
    replace_if_unchanged(&file, &before, &shorter, || Ok(())).unwrap();
    forget(&file, "extra", || Ok(())).unwrap();
    assert!(read(&file).unwrap().len() < MAX_FILE_BYTES);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_rejects_empty_and_multi_line_text() {
    let (root, file) = scratch("save-invalid");
    assert!(save(&file, "   ", || Ok(())).is_err());
    assert!(save(&file, "one\ntwo", || Ok(())).is_err());
    assert!(save(&file, "tab\there\0", || Ok(())).is_err());
    assert!(!file.exists(), "a rejected save must not create the file");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn update_replaces_the_one_exact_occurrence() {
    let (root, file) = scratch("update");
    save(&file, "Lives in Oslo", || Ok(())).unwrap();
    save(&file, "Works on Kanto", || Ok(())).unwrap();
    update(&file, "Oslo", "Bergen", || Ok(())).unwrap();
    assert_eq!(
        read(&file).unwrap(),
        "- Lives in Bergen\n- Works on Kanto\n"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn update_fails_without_writing_when_text_is_missing_or_repeated() {
    let (root, file) = scratch("update-refused");
    save(&file, "Drinks tea", || Ok(())).unwrap();
    save(&file, "Brews tea at four", || Ok(())).unwrap();
    let before = read(&file).unwrap();
    let missing = update(&file, "coffee", "espresso", || Ok(()))
        .unwrap_err()
        .to_string();
    assert!(missing.contains("No memory line contains that exact text"));
    let repeated = update(&file, "tea", "coffee", || Ok(()))
        .unwrap_err()
        .to_string();
    assert!(repeated.contains("appears 2 times"));
    assert_eq!(read(&file).unwrap(), before);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn forget_removes_the_one_line_that_contains_the_text() {
    let (root, file) = scratch("forget");
    save(&file, "Owns a bicycle", || Ok(())).unwrap();
    save(&file, "Prefers dark mode", || Ok(())).unwrap();
    forget(&file, "bicycle", || Ok(())).unwrap();
    assert_eq!(read(&file).unwrap(), "- Prefers dark mode\n");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn forget_fails_without_writing_when_no_line_or_several_lines_match() {
    let (root, file) = scratch("forget-refused");
    save(&file, "Drinks tea", || Ok(())).unwrap();
    save(&file, "Brews tea at four", || Ok(())).unwrap();
    let before = read(&file).unwrap();
    let missing = forget(&file, "coffee", || Ok(())).unwrap_err().to_string();
    assert!(missing.contains("No memory line contains that exact text"));
    let ambiguous = forget(&file, "tea", || Ok(())).unwrap_err().to_string();
    assert!(ambiguous.contains("appears 2 times"));
    assert_eq!(read(&file).unwrap(), before);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn prompt_body_gives_the_whole_file_when_it_fits_and_cuts_whole_lines_otherwise() {
    assert_eq!(prompt_body("   \n", 1_000), None);
    assert_eq!(
        prompt_body("- a\n- b\n", 1_000).as_deref(),
        Some("- a\n- b\n")
    );
    let long = (1..=40)
        .map(|index| format!("- fact number {index}\n"))
        .collect::<String>();
    let room = 300;
    let body = prompt_body(&long, room).unwrap();
    assert!(
        body.ends_with(OVER_BUDGET_NOTICE),
        "the notice closes an over-budget prompt"
    );
    assert!(body.contains("tighten") || body.contains("Tighten"));
    let kept = body.strip_suffix(OVER_BUDGET_NOTICE).unwrap();
    assert!(kept.ends_with('\n'), "only whole lines are kept");
    assert!(kept.len() + OVER_BUDGET_NOTICE.len() <= room);
    assert!(long.starts_with(kept));
}

#[test]
fn prompt_read_is_bounded_and_keeps_utf8_and_truncation_notice() {
    let (root, file) = scratch("bounded-read");
    save(&file, "日本語", || Ok(())).unwrap();
    std::fs::write(&file, "日本語".repeat(MAX_FILE_BYTES)).unwrap();
    let room = 301;
    let text = read_for_prompt(&file, room).unwrap();
    assert!(text.len() <= room + 4);
    assert!(text.len() > room);
    assert!(prompt_body(&text, room)
        .unwrap()
        .ends_with(OVER_BUDGET_NOTICE));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn prompt_body_cut_respects_utf8_boundaries() {
    let text = "- 日本語のメモ\n".repeat(20);
    // Seven prefix bytes would split 本 (bytes 5..8).
    let room = OVER_BUDGET_NOTICE.len() + 7;
    let body = prompt_body(&text, room).unwrap();
    assert_eq!(body, format!("- 日{OVER_BUDGET_NOTICE}"));
    assert_eq!(body.len(), room - 2);
    assert!(body.len() <= room);
}

#[test]
fn path_is_one_folder_per_user_and_rejects_traversal() {
    let data = Path::new("/data/kanto");
    assert_eq!(
        path(data, "3f2c-user_1").unwrap(),
        data.join("memory").join("3f2c-user_1").join(FILE_NAME)
    );
    assert!(path(data, "../other").is_err());
    assert!(path(data, "a/b").is_err());
    assert!(path(data, "").is_err());
}

#[test]
fn replace_if_unchanged_refuses_a_stale_editor_buffer() {
    let (root, file) = scratch("replace");
    save(&file, "Drinks tea", || Ok(())).unwrap();
    let loaded = read(&file).unwrap();
    save(&file, "Owns a bicycle", || Ok(())).unwrap();
    let stale = replace_if_unchanged(&file, &loaded, "- Edited\n", || Ok(()))
        .unwrap_err()
        .to_string();
    assert!(stale.contains("changed since it was loaded"));
    let current = read(&file).unwrap();
    replace_if_unchanged(&file, &current, "- Edited\n", || Ok(())).unwrap();
    assert_eq!(read(&file).unwrap(), "- Edited\n");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn writes_leave_only_the_memory_file_in_its_folder() {
    let (root, file) = scratch("atomic");
    save(&file, "Drinks tea", || Ok(())).unwrap();
    update(&file, "tea", "coffee", || Ok(())).unwrap();
    forget(&file, "coffee", || Ok(())).unwrap();
    let names = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, vec![FILE_NAME.to_owned()]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn prompt_body_keeps_the_start_of_an_overlong_first_line() {
    let line = "x".repeat(500);
    let body = prompt_body(&line, 300).unwrap();
    let kept = body
        .strip_suffix(OVER_BUDGET_NOTICE)
        .expect("the notice closes an over-budget prompt");
    assert!(
        !kept.is_empty(),
        "the start of the line still reaches the prompt"
    );
    assert!(line.starts_with(kept));
    assert!(kept.len() + OVER_BUDGET_NOTICE.len() <= 300);
}

#[test]
fn forget_refuses_text_that_repeats_within_one_line() {
    let (root, file) = scratch("forget-repeat");
    save(&file, "Drinks tea and tea", || Ok(())).unwrap();
    let before = read(&file).unwrap();
    let refused = forget(&file, "tea", || Ok(())).unwrap_err().to_string();
    assert!(refused.contains("appears 2 times"));
    assert_eq!(read(&file).unwrap(), before);
    let _ = std::fs::remove_dir_all(root);
}
