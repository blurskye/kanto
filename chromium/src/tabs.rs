//! A profile owns one process; a tab owns a target and a flattened CDP session.
//! Tab numbers increase monotonically. No page operation ever falls back to a
//! different target if its caller's tab has closed.
use crate::{
    cdp::{Browser, Cdp},
    chooser::Chooser,
    favicon::Favicon,
    frames::Frames,
    input::Input,
    page,
    shields::Shields,
    Output,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

const MAX_TABS: usize = 8;

struct Tab {
    id: u32,
    target: String,
    session: String,
    url: String,
    title: String,
    loading: bool,
    icon: Option<Favicon>,
    muted: bool,
    audible: bool,
    opener: Option<u32>,
    history: Option<(bool, bool)>,
}

pub struct Tabs {
    pub browser: Browser,
    #[cfg(target_os = "linux")]
    pub store: crate::store::Broker,
    items: Vec<Tab>,
    next_id: u32,
    active: u32,
    viewport: (u32, u32, u32),
    pictures: bool,
    frames: Frames,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    native: Option<crate::native::Native>,
    shields: Shields,
    chooser: Chooser,
    input: Input,
    output: Output,
    screenshots: PathBuf,
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value[name]
        .as_str()
        .with_context(|| format!("Missing {name}."))
}

fn directory(request: &Value, name: &str) -> Result<PathBuf> {
    let path = PathBuf::from(field(request, name)?);
    ensure!(path.is_absolute() && path.is_dir(), "Invalid {name}.");
    Ok(path)
}

fn profile_path(request: &Value) -> Result<PathBuf> {
    let root = directory(request, "profile_root")?;
    let path = directory(request, "profile_dir")?;
    let relative = path
        .strip_prefix(&root)
        .context("Profile outside the browser root.")?;
    ensure!(
        relative.components().next().is_some(),
        "Expected a profile directory."
    );
    let mut current = root;
    for part in relative.components() {
        ensure!(
            matches!(part, std::path::Component::Normal(_)),
            "Invalid profile path."
        );
        current.push(part);
        ensure!(
            !std::fs::symlink_metadata(&current)?.is_symlink(),
            "Profile paths cannot contain links."
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = current.metadata()?;
        // SAFETY: geteuid has no preconditions and does not access user memory.
        ensure!(
            meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
            "The Chromium profile must be private to the runtime user."
        );
    }
    Ok(path)
}

fn address(request: &Value) -> Result<&str> {
    let raw = field(request, "url")?;
    if raw != "about:blank" {
        let url = url::Url::parse(raw)?;
        ensure!(
            matches!(url.scheme(), "http" | "https") && url.has_host(),
            "Expected an HTTP or HTTPS address."
        );
    }
    Ok(raw)
}

fn requested_id(request: &Value, active: u32) -> Result<u32> {
    match request.get("tab") {
        None | Some(Value::Null) => Ok(active),
        Some(value) => value
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .filter(|id| *id != 0)
            .context("That tab is not open."),
    }
}

impl Tabs {
    pub async fn start(request: &Value, output: Output) -> Result<Self> {
        let executable = PathBuf::from(
            std::env::var_os("KANTO_CHROMIUM_EXECUTABLE")
                .context("Kanto Chromium is not installed.")?,
        );
        ensure!(
            executable.is_absolute() && executable.is_file(),
            "Invalid Chromium executable."
        );
        let mut profile = OsString::from("--user-data-dir=");
        profile.push(profile_path(request)?);
        let downloads = directory(request, "downloads_dir")?;
        let screenshots = directory(request, "screenshots_dir")?;
        let mut args = vec![
            profile,
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            "--window-size=1280,800".into(),
            "--disable-session-crashed-bubble".into(),
        ];
        let wayland =
            cfg!(target_os = "linux") && std::env::var_os("KANTO_CHROMIUM_WAYLAND").is_some();
        if wayland {
            args.extend(["--ozone-platform=wayland".into(), "--kiosk".into()]);
        } else {
            args.push("--headless".into());
        }
        #[cfg(target_os = "linux")]
        let store =
            crate::store::Broker::launch(wayland && request["store_approval"] == true, &mut args)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let endpoint = request["video_socket"].as_str().and_then(|path| {
            crate::native::Endpoint::prepare(path, &mut args)
                .map_err(|e| eprintln!("Native display unavailable: {e:#}"))
                .ok()
        });
        args.push("about:blank".into());
        let browser = Browser::launch(&executable, &args).await?;
        let cdp = browser.cdp.clone();
        cdp.call(
            None,
            "Browser.setDownloadBehavior",
            json!({"behavior":"allowAndName",
            "downloadPath":downloads, "eventsEnabled":true}),
        )
        .await?;
        cdp.call(None, "Target.setDiscoverTargets", json!({"discover":true}))
            .await?;
        let mut tabs = Self {
            browser,
            #[cfg(target_os = "linux")]
            store,
            items: Vec::new(),
            next_id: 0,
            active: 0,
            viewport: (1280, 800, 1),
            pictures: false,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            native: None,
            frames: Frames::new(cdp.clone(), output.clone()),
            chooser: Chooser::new(request, output.clone())?,
            input: Input::default(),
            shields: Shields::new(cdp.clone(), request)?,
            output,
            screenshots,
        };
        let mut events = cdp.events();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let targets = cdp.call(None, "Target.getTargets", json!({})).await?;
                if let Some(info) = targets["targetInfos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|i| i["type"] == "page" && i["url"] == "about:blank")
                {
                    tabs.active = tabs.attach(info).await?;
                    return Ok::<_, anyhow::Error>(());
                }
                events.recv().await?;
            }
        })
        .await
        .context("Chromium did not open the profile page.")??;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let (Some(endpoint), Some(pid)) = (endpoint, tabs.browser.pid()) {
            let session = &tabs.get(tabs.active)?.session;
            tabs.native = endpoint
                .start(cdp, pid, session, tabs.viewport)
                .await
                .map_err(|e| eprintln!("Native display unavailable: {e:#}"))
                .ok();
        }
        Ok(tabs)
    }

    pub fn cdp(&self) -> &Cdp {
        &self.browser.cdp
    }

    fn get(&self, id: u32) -> Result<&Tab> {
        self.items
            .iter()
            .find(|tab| tab.id == id)
            .context("That tab is no longer open.")
    }

    pub fn session(&self, request: &Value) -> Result<&str> {
        Ok(&self.get(requested_id(request, self.active)?)?.session)
    }

    pub fn state(&self) -> Value {
        let tabs = self
            .items
            .iter()
            .map(|t| {
                json!({
                    "id":t.id,"url":t.url,"title":t.title,"active":t.id==self.active,
                    "icon":t.icon.as_ref().and_then(|icon| icon.for_page(&t.url)),
                    "opener":t.opener,"loading":t.loading, "muted":t.muted, "audible":t.audible,
                    "can_go_back":t.history.map(|h|h.0),"can_go_forward":t.history.map(|h|h.1)
                })
            })
            .collect::<Vec<_>>();
        let active = self.items.iter().find(|t| t.id == self.active);
        json!({"tabs":tabs, "url":active.map_or("about:blank",|t|&t.url),
               "title":active.map_or("",|t|&t.title), "viewport_width":self.viewport.0,
               "viewport_height":self.viewport.1})
    }

    async fn attach(&mut self, info: &Value) -> Result<u32> {
        let target = field(info, "targetId")?;
        if let Some(tab) = self.items.iter().find(|t| t.target == target) {
            return Ok(tab.id);
        }
        ensure!(
            self.items.len() < MAX_TABS,
            "This browser already has eight tabs."
        );
        let id = self
            .next_id
            .checked_add(1)
            .context("Tab identifiers exhausted.")?;
        let cdp = self.cdp().clone();
        let result = cdp
            .call(
                None,
                "Target.attachToTarget",
                json!({"targetId":target,"flatten":true}),
            )
            .await?;
        let session = field(&result, "sessionId")?;
        let url = info["url"].as_str().unwrap_or("about:blank");
        cdp.call(Some(session), "Page.enable", json!({})).await?;
        self.chooser.attach(&cdp, session).await?;
        set_viewport(&cdp, session, self.viewport).await?;
        self.shields.attach(session, url).await?;
        self.next_id = id;
        self.items.push(Tab {
            id,
            target: target.into(),
            session: session.into(),
            url: url.into(),
            title: info["title"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(512)
                .collect(),
            loading: false,
            icon: None,
            muted: false,
            audible: false,
            history: None,
            opener: self
                .items
                .iter()
                .find(|t| info["openerId"] == t.target)
                .map(|t| t.id),
        });
        Ok(id)
    }

    async fn frames(&mut self) -> Result<()> {
        let tab = self.get(self.active)?;
        let session = tab.session.clone();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(native) = &self.native {
            let (width, height, scale) = self.viewport;
            native.select(&session, width * scale, height * scale);
        }
        self.frames
            .update(
                &session,
                self.active,
                self.pictures,
                self.viewport.0,
                self.viewport.1,
            )
            .await
    }

    async fn open(&mut self, request: &Value) -> Result<u32> {
        ensure!(
            self.items.len() < MAX_TABS,
            "This browser already has eight tabs."
        );
        let background = request["background"] == true;
        let url = if request["url"].is_null() {
            "about:blank"
        } else {
            address(request)?
        };
        let cdp = self.cdp().clone();
        let created = cdp
            .call(
                None,
                "Target.createTarget",
                json!({"url":"about:blank","background":background}),
            )
            .await?;
        let target = field(&created, "targetId")?;
        let previous = self.active;
        let result = async {
            let id = self
                .attach(&json!({"targetId":target,"url":"about:blank"}))
                .await?;
            if url != "about:blank" {
                self.navigate(id, url, background).await?;
            }
            if !background {
                self.active = id;
                self.frames().await?;
            }
            Ok(id)
        }
        .await;
        if result.is_err() {
            self.active = previous;
            let _ = cdp
                .call(None, "Target.closeTarget", json!({"targetId":target}))
                .await;
            self.remove(target).await?;
        }
        result
    }

    async fn navigate(&mut self, id: u32, url: &str, background: bool) -> Result<()> {
        let tab = self.get(id)?;
        let cdp = self.cdp().clone();
        let mut events = cdp.events();
        let nav = cdp.call(Some(&tab.session), "Page.navigate", json!({"url":url}));
        tokio::pin!(nav);
        // Page.navigate may wait for headers. A start on this target's main frame
        // is enough for an explicit background load; the caller then waits for DOM.
        loop {
            tokio::select! {
                result=&mut nav=>{
                    let result=result?;
                    ensure!(result["errorText"].is_null(),"Chromium could not load the page.");
                    break
                }
                Ok(event)=events.recv(), if background=>{
                    if event["sessionId"]==tab.session && event["method"]=="Page.frameStartedNavigating"
                        && event["params"]["frameId"]==tab.target
                        && event["params"]["url"].as_str().is_some_and(|s|url::Url::parse(s).ok()==url::Url::parse(url).ok()) {break}
                }
            }
        }
        Ok(())
    }

    async fn remove(&mut self, target: &str) -> Result<()> {
        let Some(index) = self.items.iter().position(|t| t.target == target) else {
            return Ok(());
        };
        let tab = self.items.remove(index);
        #[cfg(target_os = "linux")]
        if tab.id == self.active {
            self.store.revoke();
        }
        self.shields.detach(&tab.session);
        self.chooser.detach(&tab.session).await?;
        if tab.id == self.active {
            if let Some(next) = self.items.get(index).or(self.items.last()) {
                self.active = next.id;
                self.cdp()
                    .call(
                        None,
                        "Target.activateTarget",
                        json!({"targetId":next.target}),
                    )
                    .await?;
                self.frames().await?;
            } else {
                self.active = 0;
            }
        }
        if let Ok(url) = url::Url::parse(&tab.url) {
            if matches!(url.scheme(), "http" | "https") {
                self.output
                    .send(json!({"event":"tab_closed","url":url.origin().ascii_serialization()}))
                    .await?;
            }
        }
        Ok(())
    }

    async fn history(&mut self, id: u32, forward: Option<bool>) -> Result<()> {
        let tab = self.get(id)?;
        let session = Some(tab.session.as_str());
        let history = self
            .cdp()
            .call(session, "Page.getNavigationHistory", json!({}))
            .await?;
        let index = history["currentIndex"]
            .as_u64()
            .context("Missing history index.")? as usize;
        let entries = history["entries"]
            .as_array()
            .context("Missing history entries.")?;
        if let Some(forward) = forward {
            let next = if forward {
                index + 1
            } else {
                index.checked_sub(1).context("No previous page.")?
            };
            let entry = entries.get(next).context("No next page.")?;
            self.cdp()
                .call(
                    session,
                    "Page.navigateToHistoryEntry",
                    json!({"entryId":entry["id"]}),
                )
                .await?;
        } else if let Some(tab) = self.items.iter_mut().find(|t| t.id == id) {
            tab.history = Some((index > 0, index + 1 < entries.len()));
        }
        Ok(())
    }

    pub async fn command(&mut self, request: &Value) -> Result<Value> {
        #[cfg(target_os = "linux")]
        if request["op"] == "store" {
            let active = self
                .items
                .iter()
                .find(|tab| tab.id == self.active)
                .map(|tab| crate::store::Page {
                    tab: tab.id,
                    target: &tab.target,
                    session: &tab.session,
                    url: &tab.url,
                });
            return self.store.command(request, active, &self.browser).await;
        }
        let id = requested_id(request, self.active)?;
        let tab = self.get(id)?;
        let session = tab.session.clone();
        let target = tab.target.clone();
        let cdp = self.cdp().clone();
        let mut extra = json!({});
        match field(request, "op")? {
            "input" => {
                ensure!(id == self.active, "Human input requires the selected tab.");
                return self.input.dispatch(&cdp, &session, request).await;
            }
            "choose_files" => self.chooser.choose(&cdp, request).await?,
            "tabs" => self.sync().await?,
            "new_tab" => extra["created_tab"] = json!(self.open(request).await?),
            "navigate" => {
                let background = request["background"] == true;
                self.navigate(id, address(request)?, background).await?;
                if !background {
                    self.sync().await?;
                }
            }
            "traverse_history" => self.history(id, Some(request["forward"] == true)).await?,
            "select_tab" => {
                cdp.call(None, "Target.activateTarget", json!({"targetId":target}))
                    .await?;
                self.active = id;
                self.frames().await?;
            }
            "mute_tab" => {
                let muted = request["muted"]
                    .as_bool()
                    .context("Expected a mute setting.")?;
                cdp.call(Some(&session), "Page.setAudioMuted", json!({"muted":muted}))
                    .await?;
                if let Some(tab) = self.items.iter_mut().find(|t| t.id == id) {
                    tab.muted = muted;
                }
            }
            "close_tab" => {
                if self.items.len() == 1 {
                    self.open(&json!({})).await?;
                } else if self.active == id {
                    // Select before destroying the old tab's Viz connection.
                    // Match remove(): prefer the tab to the right, then the left.
                    let index = self
                        .items
                        .iter()
                        .position(|t| t.id == id)
                        .context("Missing selected tab")?;
                    let next = self
                        .items
                        .get(index + 1)
                        .unwrap_or(&self.items[index.saturating_sub(1)]);
                    cdp.call(
                        None,
                        "Target.activateTarget",
                        json!({"targetId":next.target}),
                    )
                    .await?;
                    self.active = next.id;
                    self.frames().await?;
                }
                cdp.call(None, "Target.closeTarget", json!({"targetId":target}))
                    .await?;
                self.remove(&target).await?;
            }
            "live" => {
                self.pictures = request["active"] == true && request["pictures"] != false;
                self.frames().await?;
                extra["ready"] = json!(true);
            }
            "resize" => {
                let size = |name: &str, max: u32| {
                    request[name]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| (1..=max).contains(n))
                        .context("Invalid viewport size.")
                };
                let viewport = (
                    size("width", 2560)?,
                    size("height", 1600)?,
                    size("scale", 4)?,
                );
                ensure!(
                    viewport.0 >= 320 && viewport.1 >= 240,
                    "Viewport too small."
                );
                for tab in &self.items {
                    set_viewport(&cdp, &tab.session, viewport).await?;
                }
                self.viewport = viewport;
                self.frames().await?;
            }
            "screenshot" => {
                let path = Path::new(field(request, "path")?);
                ensure!(
                    path.parent() == Some(&self.screenshots)
                        && path.extension().is_some_and(|e| e == "png"),
                    "Invalid screenshot path."
                );
                let result = with_compositor(
                    &cdp,
                    &session,
                    id != self.active,
                    cdp.call(
                        Some(&session),
                        "Page.captureScreenshot",
                        json!({"format":"png","captureBeyondViewport":false}),
                    ),
                )
                .await?;
                let bytes = STANDARD.decode(field(&result, "data")?)?;
                ensure!(bytes.len() <= 16 * 1024 * 1024, "Screenshot too large.");
                let mut file = tokio::fs::File::create_new(path).await?;
                file.write_all(&bytes).await?;
                file.flush().await?;
                extra["bytes"] = json!(bytes.len());
            }
            "focus" => {
                if request["focused"] == true && id == self.active {
                    cdp.call(Some(&session), "Page.bringToFront", json!({}))
                        .await?;
                }
            }
            "download_cancel" => {
                cdp.call(
                    None,
                    "Browser.cancelDownload",
                    json!({"guid":field(request,"key")?}),
                )
                .await?;
            }
            "adblock" | "adblock_settings" => extra = self.shields.command(&session, request)?,
            "press" if request["key"] == "F5" => {
                cdp.call(Some(&session), "Page.reload", json!({})).await?;
            }
            "press" if request["key"] == "BrowserStop" => {
                cdp.call(Some(&session), "Page.stopLoading", json!({}))
                    .await?;
            }
            "press" if request["key"] == "Alt+ArrowLeft" || request["key"] == "Alt+ArrowRight" => {
                self.history(id, Some(request["key"] == "Alt+ArrowRight"))
                    .await?;
            }
            "snapshot" | "read" | "read_selection" | "click" | "click_at" | "fill" | "type"
            | "hover" | "select" | "press" | "wait_for" | "wheel" => {
                let action = page::execute(&cdp, &session, request);
                extra = if id != self.active
                    && matches!(
                        request["op"].as_str(),
                        Some("click" | "click_at" | "hover" | "wheel")
                    ) {
                    with_compositor(&cdp, &session, true, action).await?
                } else {
                    action.await?
                };
                // A navigation can commit while wait_for holds this event loop.
                // Report the current document, not the metadata preceding the wait.
                if request["op"] == "wait_for" {
                    self.sync().await?;
                }
            }
            _ => bail!("Unsupported Chromium operation."),
        }
        let mut state = self.state();
        if let Value::Object(fields) = extra {
            state.as_object_mut().unwrap().extend(fields);
        }
        Ok(state)
    }

    pub async fn sync(&mut self) -> Result<()> {
        let targets = self
            .cdp()
            .call(None, "Target.getTargets", json!({}))
            .await?;
        let infos = targets["targetInfos"]
            .as_array()
            .context("Missing browser targets.")?;
        let closed: Vec<_> = self
            .items
            .iter()
            .filter(|t| !infos.iter().any(|info| info["targetId"] == t.target))
            .map(|t| t.target.clone())
            .collect();
        for target in closed {
            self.remove(&target).await?;
        }
        for info in infos.iter().filter(|i| i["type"] == "page") {
            if let Some(tab) = self.items.iter_mut().find(|t| info["targetId"] == t.target) {
                tab.url = info["url"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(2048)
                    .collect();
                tab.title = info["title"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(512)
                    .collect();
            } else if self.items.len() < MAX_TABS {
                self.attach(info).await?;
            } else {
                self.cdp()
                    .call(
                        None,
                        "Target.closeTarget",
                        json!({"targetId":info["targetId"]}),
                    )
                    .await?;
            }
        }
        if self.active == 0 {
            self.active = self
                .items
                .first()
                .context("The last Chromium tab closed.")?
                .id;
            self.frames().await?;
        }
        Ok(())
    }

    pub async fn event(&mut self, packet: &Value) -> Result<()> {
        let params = &packet["params"];
        let method = packet["method"].as_str().unwrap_or_default();
        match method {
            "Page.fileChooserOpened"
            | "Page.frameStartedNavigating"
            | "Page.frameNavigated"
            | "Page.frameDetached" => {
                if let Some(tab) = self.items.iter().find(|t| packet["sessionId"] == t.session) {
                    self.chooser
                        .event(&self.browser.cdp, &tab.session, tab.id, packet)
                        .await?;
                }
                return Ok(());
            }
            "Page.faviconChanged" => {
                let Some(tab) = self
                    .items
                    .iter_mut()
                    .find(|t| packet["sessionId"] == t.session)
                else {
                    return Ok(());
                };
                let icon = Favicon::from_event(params);
                if tab.icon == icon {
                    return Ok(());
                }
                tab.icon = icon;
            }
            "Page.audioStateChanged" => {
                let Some(tab) = self
                    .items
                    .iter_mut()
                    .find(|t| packet["sessionId"] == t.session)
                else {
                    return Ok(());
                };
                tab.muted = params["muted"] == true;
                tab.audible = params["audible"] == true;
            }
            "Target.targetDestroyed" => self.remove(field(params, "targetId")?).await?,
            "Target.targetCreated" | "Target.targetInfoChanged"
                if params["targetInfo"]["type"] == "page" =>
            {
                // Read current metadata instead of applying a stale queued event.
                self.sync().await?;
            }
            "Page.frameStartedLoading" | "Page.frameStoppedLoading" => {
                let Some(tab) = self
                    .items
                    .iter_mut()
                    .find(|t| packet["sessionId"] == t.session && params["frameId"] == t.target)
                else {
                    return Ok(());
                };
                tab.loading = method == "Page.frameStartedLoading";
                if !tab.loading {
                    let id = tab.id;
                    let _ = self.history(id, None).await;
                }
            }
            "Browser.downloadWillBegin" => {
                self.output.send(json!({"event":"download_started","key":params["guid"],"name":params["suggestedFilename"]})).await?;
                return Ok(());
            }
            "Browser.downloadProgress" if params["state"] != "inProgress" => {
                let mut event = json!({"event":"download_finished","key":params["guid"]});
                if params["state"] == "completed" {
                    event["basename"] = params["guid"].clone();
                } else {
                    event["failure"] = json!("Download cancelled.");
                }
                self.output.send(event).await?;
                return Ok(());
            }
            _ => return Ok(()),
        }
        let mut state = self.state();
        state["event"] = json!("state");
        self.output.send(state).await?;
        Ok(())
    }
}

/// A hidden tab can have no surface for screenshots or input hit testing.
/// Bracket a single target operation, never the foreground viewer. The
/// browser also expires the hold if the command or controller disappears.
pub(crate) async fn with_compositor(
    cdp: &Cdp,
    session: &str,
    background: bool,
    operation: impl std::future::Future<Output = Result<Value>>,
) -> Result<Value> {
    let painting = |enabled| {
        cdp.call(
            Some(session),
            "Page.setBackgroundPainting",
            json!({"enabled":enabled}),
        )
    };
    let control = if background {
        match tokio::time::timeout(Duration::from_secs(1), painting(true))
            .await
            .context("Tab did not start painting.")?
        {
            Ok(_) => false,
            // Older control binaries lack the command. Request a tiny surface
            // and skip every image before encoding. Never retry an input.
            Err(error) if error.is::<crate::cdp::MethodNotFound>() => {
                cdp.call(
                    Some(session),
                    "Page.startScreencast",
                    json!({"maxWidth":64,"maxHeight":64,"everyNthFrame":i32::MAX,"maxFramesInFlight":1}),
                )
                .await?;
                true
            }
            Err(error) => return Err(error),
        }
    } else {
        false
    };
    let result = tokio::time::timeout(Duration::from_secs(4), operation).await;
    if background {
        let release = if control {
            cdp.call(Some(session), "Page.stopScreencast", json!({}))
        } else {
            painting(false)
        };
        tokio::time::timeout(Duration::from_secs(1), release)
            .await
            .context("Tab did not stop painting.")??;
    }
    result.context("Timed out waiting for the tab compositor.")?
}

async fn set_viewport(
    cdp: &Cdp,
    session: &str,
    (width, height, scale): (u32, u32, u32),
) -> Result<()> {
    cdp.call(
        Some(session),
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width":width,"height":height,"deviceScaleFactor":scale,"mobile":false
        }),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_or_out_of_range_tabs_never_select_the_foreground() {
        for value in [
            json!(0),
            json!(-1),
            json!("1"),
            json!(4294967297u64),
            json!(true),
        ] {
            assert!(requested_id(&json!({"tab":value}), 1).is_err());
        }
        assert_eq!(requested_id(&json!({}), 3).unwrap(), 3);
        assert_eq!(requested_id(&json!({"tab":2}), 3).unwrap(), 2);
    }
}
