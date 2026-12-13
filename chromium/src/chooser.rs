//! The page supplies the input node. Only the runtime can answer a chooser,
//! with private copies of the authorized attachments.
use crate::cdp::Cdp;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::{
    collections::HashMap,
    fs,
    hash::{BuildHasher, RandomState},
    path::{Component, Path, PathBuf},
};
use tokio::sync::mpsc::Sender;

// shared/contracts/src/browser.rs
const MAX_CHOSEN_FILES: usize = 16;
const INVALID_FILE: &str = "Only staged files can be chosen.";

pub struct Chooser {
    output: Sender<Value>,
    run: PathBuf,
    pending: Option<Pending>,
    serial: u64,
    uploads: HashMap<String, Vec<Upload>>,
}

struct Pending {
    key: String,
    session: String,
    frame: String,
    node: i32,
    multiple: bool,
}

impl Chooser {
    pub fn new(start: &Value, output: Sender<Value>) -> Result<Self> {
        // sessions::start_in creates screenshots and choose under the same run.
        // The answer's `root` alone is never authority to read a directory.
        let screenshots = Path::new(
            start["screenshots_dir"]
                .as_str()
                .context("Missing screenshots directory.")?,
        );
        ensure!(
            screenshots.is_absolute()
                && !screenshots
                    .components()
                    .any(|part| part == Component::ParentDir)
                && screenshots.symlink_metadata()?.is_dir(),
            "Invalid screenshots directory."
        );
        let run = screenshots.parent().context("Missing session directory.")?;
        ensure!(
            run.symlink_metadata()?.is_dir(),
            "Invalid session directory."
        );
        Ok(Self {
            output,
            run: run.to_owned(),
            pending: None,
            serial: 0,
            uploads: HashMap::new(),
        })
    }

    pub async fn attach(&self, cdp: &Cdp, session: &str) -> Result<()> {
        // Specifying an interception mode suppresses backendNodeId.
        cdp.call(
            Some(session),
            "Page.setInterceptFileChooserDialog",
            json!({"enabled": true}),
        )
        .await?;
        Ok(())
    }

    pub async fn event(
        &mut self,
        _cdp: &Cdp,
        session: &str,
        tab: u32,
        packet: &Value,
    ) -> Result<()> {
        if packet["sessionId"] != session {
            return Ok(());
        }
        let params = &packet["params"];
        match packet["method"].as_str() {
            Some("Page.fileChooserOpened") => self.open(session, tab, params).await?,
            Some("Page.frameNavigated" | "Page.frameDetached" | "Page.frameStartedNavigating") => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|open| open.invalidated_by(session, params))
                {
                    self.close().await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn open(&mut self, session: &str, tab: u32, params: &Value) -> Result<()> {
        self.close().await?;
        // A non-input picker has no node that DOM.setFileInputFiles can answer.
        let Some(node) = params["backendNodeId"]
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .filter(|id| *id > 0)
        else {
            return Ok(());
        };
        let Some(frame) = params["frameId"].as_str().filter(|id| !id.is_empty()) else {
            return Ok(());
        };
        let multiple = match params["mode"].as_str() {
            Some("selectSingle") => false,
            Some("selectMultiple") => true,
            _ => return Ok(()),
        };
        self.serial = self
            .serial
            .checked_add(1)
            .context("Chooser identifiers exhausted.")?;
        let nonce = RandomState::new().hash_one((session, self.serial));
        let key = format!("{nonce:016x}{:016x}", self.serial);
        self.output
            .send(json!({
                "event": "file_chooser", "key": key, "tab": tab, "multiple": multiple
            }))
            .await?;
        self.pending = Some(Pending {
            key,
            session: session.into(),
            frame: frame.into(),
            node,
            multiple,
        });
        Ok(())
    }

    async fn close(&mut self) -> Result<()> {
        if let Some(open) = self.pending.take() {
            self.output
                .send(json!({"event": "file_chooser_closed", "key": open.key}))
                .await?;
        }
        Ok(())
    }

    pub async fn detach(&mut self, session: &str) -> Result<()> {
        self.uploads.remove(session);
        if self
            .pending
            .as_ref()
            .is_some_and(|open| open.session == session)
        {
            self.close().await?;
        }
        Ok(())
    }

    fn answer(&self, request: &Value) -> Result<&Pending> {
        let open = self
            .pending
            .as_ref()
            .filter(|open| request["key"] == open.key)
            .context("That file chooser is no longer open.")?;
        let paths = request["paths"].as_array().context(INVALID_FILE)?;
        ensure!(
            (1..=MAX_CHOSEN_FILES).contains(&paths.len()),
            "Choose between one and sixteen files."
        );
        ensure!(
            open.multiple || paths.len() == 1,
            "This file chooser takes one file."
        );
        Ok(open)
    }

    pub async fn choose(&mut self, cdp: &Cdp, request: &Value) -> Result<()> {
        let open = self.answer(request)?;
        let run = self.run.clone();
        let request = request.clone();
        let (upload, files) = tokio::task::spawn_blocking(move || Upload::prepare(&run, &request))
            .await?
            .context(INVALID_FILE)?;
        let result = cdp
            .call(
                Some(&open.session),
                "DOM.setFileInputFiles",
                json!({"backendNodeId": open.node, "files": files}),
            )
            .await;
        if result.is_ok() {
            let session = open.session.clone();
            self.uploads.entry(session).or_default().push(upload);
        }
        // Once dispatched, even a lost response must not permit replay.
        self.close().await?;
        result.context("Chromium could not set the selected files.")?;
        Ok(())
    }
}

impl Pending {
    fn invalidated_by(&self, session: &str, params: &Value) -> bool {
        let frame = &params["frame"];
        self.session == session
            && (params["frameId"] == self.frame
                || frame["id"] == self.frame
                || (frame.is_object() && frame["parentId"].is_null()))
    }
}

// Chromium can first read a File when a form is submitted, long after the daemon
// has removed its staging directory. Keep only the chosen inodes until tab close.
// The runtime also removes the whole run directory on helper shutdown.
struct Upload(PathBuf);

impl Drop for Upload {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Upload {
    fn prepare(run: &Path, request: &Value) -> Result<(Self, Vec<PathBuf>)> {
        let choose = run.join("choose");
        let root = Path::new(request["root"].as_str().context(INVALID_FILE)?);
        let id = root
            .file_name()
            .and_then(|id| id.to_str())
            .context(INVALID_FILE)?;
        ensure!(
            id.len() == 32
                && id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                && root.as_os_str() == choose.join(id).as_os_str(),
            INVALID_FILE
        );
        let session = run.symlink_metadata()?;
        ensure!(session.is_dir(), INVALID_FILE);
        #[cfg(unix)]
        ensure!(session.mode() & 0o077 == 0, INVALID_FILE);
        for dir in [choose.as_path(), root] {
            ensure!(dir.symlink_metadata()?.is_dir(), INVALID_FILE);
        }

        let dest = run.join(format!("upload-{id}"));
        private_directory(&dest)?;
        let upload = Self(dest);
        let mut files = Vec::new();
        for (index, path) in request["paths"]
            .as_array()
            .context(INVALID_FILE)?
            .iter()
            .enumerate()
        {
            let path = Path::new(path.as_str().context(INVALID_FILE)?);
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .context(INVALID_FILE)?;
            let slot = index.to_string();
            let dir = root.join(&slot);
            ensure!(
                !name.contains('\\')
                    && !name.chars().any(char::is_control)
                    && path.as_os_str() == dir.join(name).as_os_str()
                    && dir.symlink_metadata()?.is_dir(),
                INVALID_FILE
            );
            let source = path.symlink_metadata()?;
            ensure!(source.is_file(), INVALID_FILE);
            #[cfg(unix)]
            ensure!(
                source.nlink() == 1 && source.uid() == session.uid(),
                INVALID_FILE
            );
            let parent = upload.0.join(slot);
            private_directory(&parent)?;
            let file = parent.join(name);
            fs::hard_link(path, &file)?;
            let linked = file.symlink_metadata()?;
            ensure!(linked.is_file(), INVALID_FILE);
            #[cfg(unix)]
            ensure!(
                source.dev() == linked.dev() && source.ino() == linked.ino() && linked.nlink() == 2,
                INVALID_FILE
            );
            files.push(file);
        }
        Ok((upload, files))
    }
}

fn private_directory(path: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    fn fixture() -> (Upload, Chooser, mpsc::Receiver<Value>) {
        let nonce = RandomState::new().hash_one(std::process::id());
        let run = std::env::temp_dir().join(format!("chromium-chooser-{nonce:x}"));
        private_directory(&run).unwrap();
        let scratch = Upload(run);
        let screenshots = scratch.0.join("screenshots");
        private_directory(&screenshots).unwrap();
        let (tx, rx) = mpsc::channel(8);
        let chooser = Chooser::new(&json!({"screenshots_dir": screenshots}), tx).unwrap();
        (scratch, chooser, rx)
    }

    #[tokio::test]
    async fn replacement_revokes_the_old_key_and_detach_is_session_scoped() {
        let (_scratch, mut chooser, mut events) = fixture();
        let mut params = json!({"frameId":"child","backendNodeId":17,"mode":"selectSingle"});
        chooser.open("first", 2, &params).await.unwrap();
        let first = events.try_recv().unwrap();
        let key = &first["key"];
        assert!((1..=64).contains(&key.as_str().unwrap().len()));
        assert_eq!(
            first,
            json!({"event":"file_chooser","key":key,"tab":2,"multiple":false})
        );
        assert!(chooser
            .answer(&json!({"key":key,"paths":["a","b"]}))
            .is_err());

        params["mode"] = json!("selectMultiple");
        chooser.open("second", 3, &params).await.unwrap();
        assert_eq!(
            events.try_recv().unwrap(),
            json!({"event":"file_chooser_closed","key":key})
        );
        let next = events.try_recv().unwrap();
        assert_ne!(next["key"], *key);
        assert_eq!(next["tab"], 3);
        assert_eq!(next["multiple"], true);
        chooser.detach("first").await.unwrap();
        assert!(events.try_recv().is_err());
        assert!(chooser.answer(&json!({"key":key,"paths":["a"]})).is_err());
        let key = &next["key"];
        for count in [0, 17] {
            assert!(chooser
                .answer(&json!({"key":key,"paths":vec!["a"; count]}))
                .is_err());
        }
        let request =
            json!({"key":key,"paths":vec!["a";16],"backendNodeId":99,"sessionId":"first"});
        let open = chooser.answer(&request).unwrap();
        assert_eq!((open.session.as_str(), open.node), ("second", 17));
        assert!(!open.invalidated_by("first", &json!({"frameId":"child"})));
        assert!(!open.invalidated_by("second", &json!({"frame":{"id":"other","parentId":"main"}})));
        assert!(open.invalidated_by("second", &json!({"frameId":"child"})));
        assert!(open.invalidated_by("second", &json!({"frame":{"id":"main"}})));
        chooser.detach("second").await.unwrap();
        assert_eq!(
            events.try_recv().unwrap(),
            json!({"event":"file_chooser_closed","key":key})
        );
        assert!(chooser.answer(&request).is_err());
    }

    #[tokio::test]
    async fn unsupported_pickers_do_not_offer_an_unanswerable_choice() {
        let (_scratch, mut chooser, mut events) = fixture();
        for params in [
            json!({"frameId":"f","mode":"selectSingle"}),
            json!({"frameId":"f","mode":"selectSingle","backendNodeId":0}),
            json!({"frameId":"f","mode":"unknown","backendNodeId":10}),
        ] {
            chooser.open("session", 1, &params).await.unwrap();
        }
        assert!(events.try_recv().is_err());
        assert!(chooser.pending.is_none());
    }

    fn stage(run: &Path) -> PathBuf {
        let root = run.join("choose").join("ab".repeat(16));
        for index in ["0", "1"] {
            let dir = root.join(index);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("same.txt"), index).unwrap();
        }
        root
    }

    #[tokio::test]
    async fn duplicate_names_survive_runtime_cleanup_until_their_tab_closes() {
        let (scratch, mut chooser, _events) = fixture();
        let root = stage(&scratch.0);
        let request =
            json!({"root":root, "paths":[root.join("0/same.txt"), root.join("1/same.txt")]});
        let (upload, files) = Upload::prepare(&scratch.0, &request).unwrap();
        chooser.uploads.insert("owner".into(), vec![upload]);
        fs::remove_dir_all(root).unwrap();
        chooser.detach("other").await.unwrap();
        for (index, file) in files.iter().enumerate() {
            assert_eq!(file.file_name().unwrap(), "same.txt");
            assert_eq!(fs::read_to_string(file).unwrap(), index.to_string());
        }
        chooser.detach("owner").await.unwrap();
        assert!(files.iter().all(|file| !file.exists()));
    }

    #[test]
    fn rejects_foreign_roots_wrong_slots_traversal_and_partial_selections() {
        let (scratch, _chooser, _events) = fixture();
        let root = stage(&scratch.0);
        let foreign = stage(&scratch.0.join("foreign"));
        let first = root.join("0/same.txt");
        for request in [
            json!({"root":foreign,"paths":[foreign.join("0/same.txt")]}),
            json!({"root":root,"paths":[foreign.join("0/same.txt")]}),
            json!({"root":root,"paths":[root.join("1/same.txt")]}),
            json!({"root":root,"paths":[root.join("0/../1/same.txt")]}),
            json!({"root":root,"paths":[first,root.join("1/missing")]}),
        ] {
            assert!(Upload::prepare(&scratch.0, &request).is_err());
        }
        // Failed preparation must drop even the first link and its directory.
        assert!(Upload::prepare(&scratch.0, &json!({"root":root,"paths":[first]})).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_links_in_staging_and_at_the_leaf() {
        use std::os::unix::fs::symlink;
        let (scratch, _chooser, _events) = fixture();
        let root = stage(&scratch.0);
        let file = root.join("0/same.txt");
        let other = root.join("1/same.txt");
        let request = json!({"root":root,"paths":[file]});
        fs::remove_file(&file).unwrap();
        symlink(&other, &file).unwrap();
        assert!(Upload::prepare(&scratch.0, &request).is_err());
        fs::remove_file(&file).unwrap();
        fs::hard_link(&other, &file).unwrap();
        assert!(Upload::prepare(&scratch.0, &request).is_err());
        fs::remove_dir_all(root.join("0")).unwrap();
        symlink(root.join("1"), root.join("0")).unwrap();
        assert!(Upload::prepare(&scratch.0, &request).is_err());
    }
}
