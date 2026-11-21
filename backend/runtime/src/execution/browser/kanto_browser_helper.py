#!/usr/bin/env python3
"""JSON-lines protocol for one managed Chromium browser session.

Kanto's runtime starts this process as `python -I` and talks to it over stdin and
stdout. Each request is an object with an `id` and an `op`; each reply repeats the
`id` with `ok` and either `result` or `error`. Events (`event` set, no `id`) carry
fallback pictures and tab state. Chromium runs headful and fullscreen on a private
display, which the runtime records while someone watches live; the built-in extension
keeps the one window fullscreen. Playwright and CDP handle agent operations and live
input. Closing stdin closes the browser.
"""
import asyncio
import base64
import json
import os
from pathlib import Path
import secrets
import shutil
import sys
import threading
import time
from urllib.parse import urlsplit

VIEWPORT = {"width": 1280, "height": 800}
MIN_VIEWPORT = {"width": 320, "height": 240}
MAX_VIEWPORT = {"width": 2560, "height": 1600}
SCREENCAST_QUALITY = 60
MAX_FRAME_DATA = 2 * 1024 * 1024
MAX_TABS = 8
ACTION_TIMEOUT_MS = 10_000
NAVIGATION_TIMEOUT_MS = 30_000
SNAPSHOT_LIMIT = 32 * 1024
OUTPUT_QUEUE = 128
ERROR_LIMIT = 400
MAX_CHOSEN_FILES = 16
ICON_SCRIPT = "document.querySelector('link[rel~=\"icon\"]')?.href ?? ''"
# Icons are sent inline with the tab list, so large ones are skipped.
ICON_BYTES = 32 * 1024
MOUSE_BUTTONS = {"left": 1, "middle": 4, "right": 2, "back": 8, "forward": 16}
# Keys the browser window acts on. Pressed in the page they do nothing, so the page is
# moved as the window would move it.
WINDOW_KEYS = {"Alt+ArrowLeft": "go_back", "Alt+ArrowRight": "go_forward", "F5": "reload"}
# The browser window always has the keyboard, so a page whose viewer lost it gives up its
# focused field instead, and gets that field back when the viewer has the keyboard again.
DROP_FOCUS_SCRIPT = """() => {
  const field = document.activeElement;
  if (!field || field === document.body || field === document.documentElement) return null;
  field.blur();
  return field;
}"""
RESTORE_FOCUS_SCRIPT = """field => {
  const now = document.activeElement;
  if (field.isConnected && (!now || now === document.body)) field.focus({ preventScroll: true });
}"""
# Chromium shows an exit hint over the page for this long after entering fullscreen.
FULLSCREEN_HINT_MS = 4500
# How long the live picture waits for the page before the runtime asks again.
READY_SECONDS = 3
READY_SCRIPT = ("() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame("
                "() => done([innerWidth, innerHeight, devicePixelRatio]))))")


def navigable(url):
    """Web pages (including authorized local development), page resources and blank tabs.

    This is a scheme check, not a network sandbox. File and internal browser schemes
    must not expose the runtime filesystem through page navigation.
    """
    if url == "about:blank":
        return True
    parts = urlsplit(url)
    if parts.scheme in ("data", "blob"):
        return True
    if parts.scheme not in ("http", "https") or not parts.hostname:
        return False
    return True


class Output:
    """Replies wait for queue space. Frames never wait: a full queue drops them and
    the next delivered frame reports how many were dropped."""

    def __init__(self):
        self.queue = asyncio.Queue(maxsize=OUTPUT_QUEUE)
        self.dropped = 0

    def event(self, payload):
        try:
            self.queue.put_nowait(payload)
            return True
        except asyncio.QueueFull:
            self.dropped += 1
            return False

    async def reply(self, payload):
        await self.queue.put(payload)


PROTOCOL_FD = None


def write_stdout(line):
    data = line.encode("utf-8")
    while data:
        written = os.write(PROTOCOL_FD, data)
        data = data[written:]


async def write_lines(output):
    loop = asyncio.get_running_loop()
    while True:
        payload = await output.queue.get()
        line = json.dumps(payload, separators=(",", ":")) + "\n"
        await loop.run_in_executor(None, write_stdout, line)
        output.queue.task_done()


def read_stdin(loop, inbox):
    for line in sys.stdin:
        loop.call_soon_threadsafe(inbox.put_nowait, line)
    loop.call_soon_threadsafe(inbox.put_nowait, None)


def prepare_profile(profile_dir):
    # Keep cookies and sign-ins, but never reopen pages from a previous process.
    path = Path(profile_dir) / "Default" / "Preferences"
    # Chromium keeps running a cached copy of the window extension's script while its
    # version is unchanged, so an older Kanto's script would answer instead of this one.
    shutil.rmtree(path.parent / "Service Worker", ignore_errors=True)
    path.parent.mkdir(parents=True, exist_ok=True)
    prefs = json.loads(path.read_text()) if path.exists() else {}
    prefs.setdefault("session", {}).update(restore_on_startup=5, startup_urls=[])
    prefs.setdefault("profile", {}).update(exit_type="Normal", exited_cleanly=True)
    # The translate bubble is browser UI; it would draw over the streamed page.
    prefs.setdefault("translate", {}).update(enabled=False)
    path.write_text(json.dumps(prefs))


async def page_title(page):
    try:
        return await page.title()
    except Exception:
        return ""


async def quietly(awaitable):
    try:
        await awaitable
    except Exception:
        pass


class Browser:
    def __init__(self, output):
        self.output = output
        self.playwright = None
        self.context = None
        self.worker = None
        self.media_active = False
        self.tabs = []
        self.next_tab = 1
        self.active = None
        self.screenshots = None
        self.downloads_dir = None
        self.downloads = {}
        self.chooser = None
        self.lock = asyncio.Lock()
        self.picture_task = None
        self.viewport = dict(VIEWPORT)
        self.device_scale_factor = 1
        self.held = {}
        self.pointer_tasks = set()
        self.pointer_error = None
        self.window_tasks = set()
        # Whether the person's viewer has the keyboard; see `focus`.
        self.focused = True
        # Icon data URLs by icon address, so each site's icon is fetched once.
        self.icons = {}

    def schedule(self, awaitable):
        asyncio.ensure_future(awaitable)

    def find(self, tab_id):
        for entry in self.tabs:
            if entry["id"] == tab_id:
                return entry
        raise ValueError("That tab is not open.")

    def active_page(self):
        if self.active is None:
            raise RuntimeError("The browser has not started.")
        return self.find(self.active)["page"]

    def entry_for(self, page):
        for entry in self.tabs:
            if entry["page"] is page:
                return entry
        return None

    def register(self, page):
        # One page is one tab, however many paths report it: the context's page event and
        # the helper's own tab operations both do.
        existing = self.entry_for(page)
        if existing is not None:
            return existing
        entry = {"id": self.next_tab, "page": page, "loading": False, "icon": None, "blurred": None}
        self.next_tab += 1
        self.tabs.append(entry)
        page.on("request", lambda request: self.on_request(entry, request))
        page.on("requestfailed", lambda request: self.on_request_failed(entry, request))
        page.on("load", lambda *_: self.schedule(self.on_load(entry)))
        # Subframe navigations do not change the page address; only the main frame does.
        page.on(
            "framenavigated",
            lambda frame: self.schedule(self.announce()) if frame is page.main_frame else None,
        )
        page.on(
            "framenavigated",
            lambda frame: self.schedule(page.goto("about:blank"))
            if frame is page.main_frame and not navigable(frame.url) else None,
        )
        page.on("close", lambda *_: self.schedule(self.on_closed(entry)))
        # Downloads and file choosers are reported to the runtime, which keeps their records.
        page.on("download", lambda download: self.on_download(download))
        page.on("filechooser", lambda chooser: self.schedule(self.offer_chooser(entry, chooser)))
        # A new page in a tab ends that tab's open chooser.
        page.on(
            "framenavigated",
            lambda frame: self.schedule(self.revoke_chooser(entry["id"])) if frame is page.main_frame else None,
        )
        return entry

    def on_request(self, entry, request):
        page = entry["page"]
        if request.is_navigation_request() and request.frame is page.main_frame:
            entry["loading"] = True
            self.schedule(self.announce())

    def on_request_failed(self, entry, request):
        page = entry["page"]
        if request.is_navigation_request() and request.frame is page.main_frame:
            entry["loading"] = False
            self.schedule(self.announce())

    async def on_load(self, entry):
        entry["loading"] = False
        # A page that focuses a field as it loads would show a caret nobody can type into.
        if not self.focused and entry["id"] == self.active:
            await self.drop_focus(entry)
        await self.announce()
        icon = await self.page_icon(entry["page"])
        if icon != entry["icon"]:
            entry["icon"] = icon
            await self.announce()

    async def page_icon(self, page):
        """The page's icon as a data URL: its icon link, else the site's /favicon.ico."""
        try:
            href = await asyncio.wait_for(page.evaluate(ICON_SCRIPT), ACTION_TIMEOUT_MS / 1000)
        except Exception:
            href = ""
        if not href:
            parts = urlsplit(page.url)
            if parts.scheme not in ("http", "https") or not parts.netloc:
                return None
            href = f"{parts.scheme}://{parts.netloc}/favicon.ico"
        if href.startswith("data:image/"):
            return href if len(href) <= ICON_BYTES * 2 else None
        if href in self.icons:
            return self.icons[href]
        icon = None
        parts = urlsplit(href)
        if parts.scheme in ("http", "https") and parts.hostname and self.context is not None:
            try:
                # The context's request client sends the profile's cookies, like the page would.
                response = await self.context.request.get(
                    href, timeout=ACTION_TIMEOUT_MS, max_redirects=3
                )
                kind = response.headers.get("content-type", "").split(";")[0].strip()
                body = await response.body() if response.ok else b""
                if body and len(body) <= ICON_BYTES:
                    if not kind.startswith("image/"):
                        # Many sites serve /favicon.ico without an image type.
                        kind = "image/x-icon" if href.endswith(".ico") else ""
                    if kind:
                        icon = f"data:{kind};base64,{base64.b64encode(body).decode('ascii')}"
                await response.dispose()
            except Exception:
                icon = None
        self.icons[href] = icon
        return icon

    def frame_handler(self, tab_id):
        def on_frame(frame):
            if len(frame["data"]) > MAX_FRAME_DATA:
                self.output.dropped += 1
                return
            payload = {
                "event": "frame",
                "tab": tab_id,
                "width": int(frame["viewportWidth"]),
                "height": int(frame["viewportHeight"]),
                "data": frame["data"],
            }
            if self.output.dropped:
                payload["dropped"] = self.output.dropped
            if self.output.event(payload):
                self.output.dropped = 0

        return on_frame

    async def pictures(self):
        # The picture-stream fallback is deliberately low-rate and has no sound.
        while self.context is not None:
            try:
                if self.media_active:
                    await asyncio.sleep(1)
                    await self.update_audio()
                    continue
                tab = self.active
                viewport = dict(self.viewport)
                scale = self.device_scale_factor
                # A clipped screenshot temporarily resizes Chromium's renderer, then
                # restores the old size. That can undo a concurrent display resize.
                picture = await asyncio.wait_for(self.find(tab)["cdp"].send("Page.captureScreenshot", {
                    "format": "jpeg", "quality": SCREENCAST_QUALITY,
                }), 2)
                if (tab == self.active and not self.media_active and
                        viewport == self.viewport and scale == self.device_scale_factor):
                    self.frame_handler(tab)({"data": picture["data"], "viewportWidth": viewport["width"],
                                             "viewportHeight": viewport["height"]})
            except Exception:
                pass
            await asyncio.sleep(0.1)

    async def activate(self, tab_id):
        async with self.lock:
            await self._activate(tab_id)

    async def _activate(self, tab_id):
        entry = self.find(tab_id)
        if self.active != tab_id:
            for viewer in list(self.held):
                await self.release_input(viewer)
        await self.cdp(entry)
        await entry["page"].bring_to_front()
        self.active = tab_id
        if not self.focused:
            await self.drop_focus(entry)

    async def focus(self, request):
        """Follows the viewer's keyboard focus, as a page loses its caret with its window."""
        self.focused = request["focused"] is True
        entry = self.find(self.active)
        if self.focused:
            await self.restore_focus(entry)
        else:
            await self.drop_focus(entry)
        return await self.state()

    async def drop_focus(self, entry):
        try:
            handle = await entry["page"].evaluate_handle(DROP_FOCUS_SCRIPT)
        except Exception:
            return
        field = handle.as_element()
        if field is None:
            # Nothing had focus, so the field kept from before stays the one to restore.
            await handle.dispose()
            return
        old, entry["blurred"] = entry["blurred"], field
        if old is not None:
            await quietly(old.dispose())

    async def restore_focus(self, entry):
        field, entry["blurred"] = entry["blurred"], None
        if field is not None:
            # A field from a page that has since moved on is gone with it.
            await quietly(field.evaluate(RESTORE_FOCUS_SCRIPT))
            await quietly(field.dispose())

    async def keyboard_page(self):
        """The active page with its field focused again, for typing that arrives while the
        viewer is elsewhere, such as an agent's."""
        if not self.focused:
            await self.restore_focus(self.find(self.active))
        return self.active_page()

    async def on_page(self, page):
        if self.entry_for(page) is not None:
            return
        # Its window shows until it joins the fullscreen one, so the runtime hides the picture.
        self.output.event({"event": "page_opened"})
        if len(self.tabs) >= MAX_TABS:
            await page.close()
            return
        async with self.lock:
            # The page event and new_tab may both report this page.
            if self.entry_for(page) is not None:
                return
            if len(self.tabs) >= MAX_TABS:
                await page.close()
                return
            entry = self.register(page)
            opener = self.entry_for(await page.opener())
            entry["opener"] = opener["id"] if opener else None
            # Agent pages are background tabs. Only a popup from the current page focuses.
            if opener and opener["id"] == self.active:
                await self._activate(entry["id"])
            elif self.active is not None:
                await self.find(self.active)["page"].bring_to_front()
            await self._announce()

    async def on_closed(self, entry):
        async with self.lock:
            if self.context is None or entry not in self.tabs:
                return
            await self.revoke_chooser(entry["id"])
            self.tabs.remove(entry)
            if self.active == entry["id"]:
                self.active = None
                if self.tabs:
                    await self._activate(self.tabs[-1]["id"])
            await self._announce()

    async def state(self):
        async with self.lock:
            return await self._state()

    async def _history(self, entry):
        try:
            cdp = await self.cdp(entry)
            history = await asyncio.wait_for(cdp.send("Page.getNavigationHistory"), 0.25)
            index = history["currentIndex"]
            entries = history["entries"]
            if type(index) is not int or not 0 <= index < len(entries):
                return {}
            return {
                "can_go_back": index > 0,
                "can_go_forward": index + 1 < len(entries),
            }
        except Exception:
            # A tab can close while its state is being read. Leave history unknown.
            return {}

    async def _state(self):
        tabs = []
        for entry in self.tabs:
            page = entry["page"]
            active = entry["id"] == self.active
            history = await self._history(entry) if active else {}
            tabs.append(
                {
                    "id": entry["id"],
                    "url": page.url,
                    "title": await page_title(page),
                    "active": active,
                    **history,
                    "opener": entry.get("opener"),
                    "icon": entry["icon"],
                    "loading": entry["loading"],
                    "audible": entry.get("audible", False),
                    "muted": entry.get("muted", False),
                }
            )
        active = self.find(self.active)["page"] if self.active is not None else None
        return {
            "url": active.url if active is not None else "about:blank",
            "title": await page_title(active) if active is not None else "",
            "tabs": tabs,
            "viewport_width": self.viewport["width"],
            "viewport_height": self.viewport["height"],
        }

    async def announce(self):
        async with self.lock:
            await self._announce()

    async def _announce(self):
        if self.context is None:
            return
        # State is reliable and ordered; only pictures may be dropped.
        await self.output.reply({"event": "state", **(await self._state())})

    async def close(self):
        for task in self.pointer_tasks:
            task.cancel()
        await asyncio.gather(*self.pointer_tasks, return_exceptions=True)
        if self.picture_task is not None:
            self.picture_task.cancel()
            self.picture_task = None
        if self.context is not None:
            context, self.context = self.context, None
            try:
                await context.close()
            except Exception:
                pass
        if self.playwright is not None:
            try:
                await self.playwright.stop()
            except Exception:
                pass
            self.playwright = None

    async def start(self, request):
        if self.context is not None:
            raise RuntimeError("The browser has already started.")
        from playwright.async_api import async_playwright

        # Never search a host browser cache or download a browser at runtime.
        executable = request["executable_path"]
        if not os.path.isfile(executable):
            raise RuntimeError("The packaged Chromium build is not installed.")
        self.screenshots = request["screenshots_dir"]
        self.downloads_dir = request["downloads_dir"]
        prepare_profile(request["profile_dir"])
        self.playwright = await async_playwright().start()
        try:
            self.context = await self.playwright.chromium.launch_persistent_context(
                user_data_dir=request["profile_dir"],
                executable_path=executable,
                headless=False,
                no_viewport=True,
                # Sites such as YouTube stop playback for automated browsers.
                ignore_default_args=["--disable-extensions", "--enable-automation"],
                args=[f"--disable-extensions-except={request['extension_dir']}",
                      f"--load-extension={request['extension_dir']}",
                      "--allowlisted-extension-id=hjcchopnhphimhdbodhnckldimnngadp",
                      "--disable-features=WebRtcHideLocalIpsWithMdns",
                      "--disable-blink-features=AutomationControlled",
                      # Always the owned cage display, never the user's desktop.
                      "--ozone-platform=wayland",
                      "--disable-smooth-scrolling",
                      "--enable-features=VaapiVideoEncoder,VaapiVideoDecoder,AcceleratedVideoEncoder,AcceleratedVideoDecodeLinuxGL,VaapiIgnoreDriverChecks",
                      "--ignore-gpu-blocklist",
                      "--autoplay-policy=no-user-gesture-required",
                      "--no-first-run", "--no-default-browser-check",
                      "--disable-session-crashed-bubble"],
                accept_downloads=True,
                downloads_path=self.downloads_dir,
            )
            self.worker = (self.context.service_workers[0] if self.context.service_workers
                           else await self.context.wait_for_event("serviceworker"))
            # Even an old profile with saved session files starts with just one blank page.
            pages = list(self.context.pages)
            page = await self.context.new_page()
            for old in pages:
                await old.close()
            await self.cdp(self.register(page))
            self.context.on("page", lambda page: self.schedule(self.on_page(page)))
            await self.activate(self.tabs[0]["id"])
            self.picture_task = asyncio.create_task(self.pictures())
        except BaseException:
            await self.close()
            raise
        return await self.state()

    def on_download(self, download):
        key = secrets.token_hex(16)
        self.downloads[key] = download
        self.schedule(self.track_download(key, download))

    async def track_download(self, key, download):
        # Download events are never dropped: the runtime records each one or refuses it.
        try:
            await self.output.reply(
                {"event": "download_started", "key": key, "name": download.suggested_filename}
            )
            failure = await download.failure()
            if failure:
                payload = {"event": "download_finished", "key": key, "failure": bounded(failure)}
            else:
                path = await download.path()
                payload = {"event": "download_finished", "key": key, "basename": os.path.basename(path)}
        except Exception as error:
            payload = {
                "event": "download_finished",
                "key": key,
                "failure": bounded(error) or type(error).__name__,
            }
        finally:
            self.downloads.pop(key, None)
        await self.output.reply(payload)

    async def cancel_download(self, request):
        download = self.downloads.get(request["key"])
        if download is None:
            raise ValueError("That download is no longer running.")
        await download.cancel()
        return {}

    async def offer_chooser(self, entry, chooser):
        # One chooser is open at a time; a newer one replaces the older.
        await self.revoke_chooser()
        key = secrets.token_hex(16)
        self.chooser = {"key": key, "chooser": chooser, "tab": entry["id"]}
        await self.output.reply(
            {
                "event": "file_chooser",
                "key": key,
                "tab": entry["id"],
                "multiple": bool(chooser.is_multiple()),
            }
        )

    async def revoke_chooser(self, tab=None):
        pending = self.chooser
        if pending is None or (tab is not None and pending["tab"] != tab):
            return
        self.chooser = None
        await self.output.reply({"event": "file_chooser_closed", "key": pending["key"]})

    async def choose_files(self, request):
        pending = self.chooser
        if pending is None or pending["key"] != request.get("key"):
            raise ValueError("That file chooser is no longer open.")
        paths = request.get("paths")
        root = request.get("root")
        if not isinstance(paths, list) or not 1 <= len(paths) <= MAX_CHOSEN_FILES:
            raise ValueError("Choose between one and sixteen staged files.")
        if not isinstance(root, str):
            raise ValueError("Only staged files can be chosen.")
        if not pending["chooser"].is_multiple() and len(paths) != 1:
            raise ValueError("This file chooser takes one file.")
        root = os.path.abspath(root)
        for path in paths:
            if not isinstance(path, str):
                raise ValueError("Only staged files can be chosen.")
            staged = os.path.abspath(path)
            # Only the runtime's staging layout (root/<n>/<name>) reaches the page.
            if (
                os.path.dirname(os.path.dirname(staged)) != root
                or os.path.islink(staged)
                or not os.path.isfile(staged)
            ):
                raise ValueError("Only staged files can be chosen.")
        await pending["chooser"].set_files(paths)
        if self.chooser is pending:
            self.chooser = None
            await self.output.reply({"event": "file_chooser_closed", "key": pending["key"]})
        return await self.state()

    async def navigate(self, request):
        url = request["url"]
        if not navigable(url):
            raise ValueError("This address cannot be opened in the browser.")
        wait = "commit" if request.get("wait") == "commit" else "domcontentloaded"
        await self.active_page().goto(url, wait_until=wait, timeout=NAVIGATION_TIMEOUT_MS)
        return await self.state()

    async def tab_state(self, request):
        return await self.state()

    async def snapshot(self, request):
        text = await self.active_page().aria_snapshot(timeout=ACTION_TIMEOUT_MS)
        if len(text) > SNAPSHOT_LIMIT:
            notice = "\n[truncated]"
            text = text[:SNAPSHOT_LIMIT - len(notice)] + notice
        return {"text": text, **(await self.state())}

    async def screenshot(self, request):
        path = request["path"]
        if os.path.dirname(os.path.abspath(path)) != os.path.abspath(self.screenshots):
            raise ValueError("Screenshots are saved only in the run's screenshot directory.")
        picture = await asyncio.wait_for(self.find(self.active)["cdp"].send("Page.captureScreenshot", {
            "format": "png", "clip": {"x": 0, "y": 0, **self.viewport, "scale": 1},
        }), NAVIGATION_TIMEOUT_MS / 1000)
        with open(path, "wb") as screenshot:
            screenshot.write(base64.b64decode(picture["data"]))
        return {"bytes": os.path.getsize(path), **(await self.state())}

    async def click(self, request):
        await self.active_page().locator(request["selector"]).first.click(timeout=ACTION_TIMEOUT_MS)
        return await self.state()

    async def fill(self, request):
        await self.active_page().locator(request["selector"]).first.fill(
            request["text"], timeout=ACTION_TIMEOUT_MS
        )
        return await self.state()

    async def click_at(self, request):
        await self.active_page().mouse.click(float(request["x"]), float(request["y"]))
        return await self.state()

    async def type_text(self, request):
        await (await self.keyboard_page()).keyboard.type(request["text"])
        return await self.state()

    async def press(self, request):
        page = await self.keyboard_page()
        if not self.window_key(page, request["key"]):
            await page.keyboard.press(request["key"])
        return await self.state()

    async def read_selection(self, request):
        async with self.lock:
            if request["tab"] != self.active:
                raise ValueError("That tab is no longer open on screen.")
            # Only the document's highlighted text, not a form field value.
            # The fixed expression never includes caller-supplied script.
            page = self.active_page()
            text = await asyncio.wait_for(
                page.evaluate("() => window.getSelection()?.toString().slice(0, 4096) ?? ''"),
                ACTION_TIMEOUT_MS / 1000,
            )
            text = text.strip().encode("utf-8")[:4096].decode("utf-8", errors="ignore")
            return {"selection": text}

    async def traverse_history(self, request):
        async with self.lock:
            tab = request["tab"]
            if tab != self.active:
                raise ValueError("That tab is no longer open on screen.")
            entry = self.find(tab)
            cdp = await self.cdp(entry)
            history = await asyncio.wait_for(cdp.send("Page.getNavigationHistory"), 0.25)
            entries = history["entries"]
            index = history["currentIndex"]
            target = index + (1 if request["forward"] else -1)
            if not 0 <= index < len(entries) or not 0 <= target < len(entries):
                return await self._state()
            destination = entries[target]
            if not navigable(destination["url"]):
                raise ValueError("That page cannot be opened.")
            await cdp.send("Page.navigateToHistoryEntry", {"entryId": destination["id"]})
            return await self._state()

    def window_key(self, page, key):
        """Back, forward or reload, without waiting for the page, as a browser window does."""
        action = WINDOW_KEYS.get(key)
        if action is None:
            return False
        task = asyncio.create_task(getattr(page, action)(wait_until="commit"))
        self.window_tasks.add(task)
        task.add_done_callback(self.window_done)
        return True

    def window_done(self, task):
        self.window_tasks.discard(task)
        if not task.cancelled() and task.exception() is not None:
            print("Browser navigation failed: " + bounded(task.exception()), file=sys.stderr)

    async def wheel(self, request):
        await self.active_page().mouse.wheel(float(request["dx"]), float(request["dy"]))
        return await self.state()

    async def cdp(self, entry):
        if "cdp" not in entry:
            entry["cdp"] = await self.context.new_cdp_session(entry["page"])
        return entry["cdp"]

    async def resize(self, request):
        """The runtime has already set the display to this size in CSS pixels at `scale`;
        the fullscreen page follows it."""
        viewport = {key: request.get(key) for key in ("width", "height")}
        for key, value in viewport.items():
            if type(value) is not int or not MIN_VIEWPORT[key] <= value <= MAX_VIEWPORT[key]:
                raise ValueError("That browser size is not supported.")
        scale = request.get("scale")
        if type(scale) is not int or not 1 <= scale <= 4:
            raise ValueError("Invalid browser scale.")
        async with self.lock:
            self.viewport = viewport
            self.device_scale_factor = scale
            return await self._state()

    async def live(self, request):
        """Turns the live picture on or off. When on, answers once the active page fills the
        fullscreen window at the display's size and has painted, so the runtime can show it."""
        async with self.lock:
            self.media_active = bool(request.get("active"))
            if self.media_active:
                await self.update_audio(announce=False)
            ready = self.media_active and await self.wait_ready()
            return {"ready": ready, **(await self._state())}

    async def wait_ready(self):
        expected = [self.viewport["width"], self.viewport["height"], self.device_scale_factor]
        deadline = time.monotonic() + READY_SECONDS
        while True:
            try:
                window = await self.worker.evaluate("() => self.kanto({op:'fullscreen'})")
                page = self.active_page()
                await page.bring_to_front()
                seen = await asyncio.wait_for(page.evaluate(READY_SCRIPT), 1)
                if seen == expected and window["since"] >= FULLSCREEN_HINT_MS:
                    # Two more display frames, so the recorded buffer is the new one too.
                    await asyncio.sleep(0.034)
                    return True
            except Exception:
                pass
            if time.monotonic() >= deadline:
                return False
            await asyncio.sleep(0.015)

    async def pointer_barrier(self):
        if self.pointer_tasks:
            await asyncio.gather(*self.pointer_tasks, return_exceptions=True)
        if self.pointer_error is not None:
            error, self.pointer_error = self.pointer_error, None
            raise error

    def pointer_done(self, task):
        self.pointer_tasks.discard(task)
        if not task.cancelled() and task.exception() is not None:
            self.pointer_error = task.exception()
            print("Browser pointer input failed: " + bounded(task.exception()), file=sys.stderr)

    async def release_input(self, viewer):
        await self.pointer_barrier()
        held = self.held.pop(viewer, None)
        if held is not None and "glide" in held:
            held["glide"]["task"].cancel()
        if held is None or held["page"].is_closed():
            return
        for button, count in list(held["buttons"].items()):
            del held["buttons"][button]
            await held["cdp"].send("Input.dispatchMouseEvent", {
                "type": "mouseReleased", "x": held["position"][0], "y": held["position"][1],
                "button": button, "buttons": sum(MOUSE_BUTTONS[b] for b in held["buttons"]),
                "modifiers": held["modifiers"], "clickCount": count})
        for code, key in held["keys"].items():
            await held["cdp"].send("Input.dispatchKeyEvent", {"type": "keyUp", "code": code, "key": key})

    async def input(self, request):
        viewer = request.get("viewer", "probe")
        event = request["event"]
        if event["kind"] == "release":
            await self.release_input(viewer)
            return {}
        page = self.active_page()
        held = self.held.get(viewer)
        if held is not None and held["page"] is not page:
            await self.release_input(viewer)
            held = None
        if held is None:
            held = {"page": page, "cdp": await self.cdp(self.find(self.active)),
                    "keys": {}, "buttons": {}, "modifiers": 0, "position": (0, 0), "last_click": None}
            self.held[viewer] = held
        kind = event["kind"]
        if kind in ("move", "button", "wheel"):
            x, y = float(event["x"]), float(event["y"])
            if not (0 <= x <= 1 and 0 <= y <= 1):
                raise ValueError("Pointer is outside the page.")
            x, y = x * (self.viewport["width"] - 1), y * (self.viewport["height"] - 1)
            held["position"] = (x, y)
            params = {"type": "mouseMoved", "x": x, "y": y, "modifiers": held["modifiers"]}
            if kind == "button":
                button = tuple(MOUSE_BUTTONS)[int(event["button"])]
                if event["down"]:
                    now = time.monotonic()
                    last = held["last_click"]
                    count = 1
                    if (last is not None and last[0] == button and now - last[3] <= 0.5
                            and (x - last[1]) ** 2 + (y - last[2]) ** 2 <= 16):
                        count = last[4] + 1
                    held["last_click"] = (button, x, y, now, count)
                    held["buttons"][button] = count
                else:
                    count = held["buttons"].pop(button, 1)
                params.update(type="mousePressed" if event["down"] else "mouseReleased",
                              button=button, clickCount=count)
            elif kind == "wheel":
                dx, dy = float(event["dx"]), float(event["dy"])
                # CDP wheels scroll instantly, so glide mouse-wheel notches like a browser does.
                # Small touchpad deltas already arrive as a smooth stream.
                if max(abs(dx), abs(dy)) >= 50:
                    glide = held.setdefault("glide", {"left": [0.0, 0.0], "task": None})
                    glide["left"][0] += dx
                    glide["left"][1] += dy
                    if glide["task"] is None or glide["task"].done():
                        glide["task"] = asyncio.create_task(self.glide(held))
                    return {}
                params.update(type="mouseWheel", deltaX=dx, deltaY=dy)
            elif held["buttons"]:
                params["button"] = next(reversed(held["buttons"]))
            params["buttons"] = sum(MOUSE_BUTTONS[b] for b in held["buttons"])
            if kind == "button":
                await self.pointer_barrier()
                await held["cdp"].send("Input.dispatchMouseEvent", params)
            else:
                # Start sends in input order on this CDP connection, but do not
                # wait for the renderer's wheel/move acknowledgements.
                task = asyncio.create_task(held["cdp"].send("Input.dispatchMouseEvent", params))
                self.pointer_tasks.add(task)
                task.add_done_callback(self.pointer_done)
                await asyncio.sleep(0)
        elif kind == "key":
            await self.pointer_barrier()
            code, key, down = event["code"], event["key"], event["down"]
            repeat = code in held["keys"]
            if down:
                held["keys"][code] = key
            else:
                held["keys"].pop(code, None)
            keys = held["keys"]
            modifiers = sum(value for prefix, value in (("Alt", 1), ("Control", 2), ("Meta", 4), ("Shift", 8))
                            if any(k.startswith(prefix) for k in keys))
            held["modifiers"] = modifiers
            combo = {0: key, 1: "Alt+" + key}.get(modifiers)
            if down and not repeat and combo and self.window_key(held["page"], combo):
                return {}
            text = key if len(key) == 1 and (not modifiers & 6 or "AltGraph" in keys.values()) else ""
            if key == "Enter" and not modifiers & 7:
                text = "\r"
            virtual = {"Backspace": 8, "Tab": 9, "Enter": 13, "Shift": 16, "Control": 17,
                       "Alt": 18, "Pause": 19, "CapsLock": 20, "Escape": 27, " ": 32,
                       "PageUp": 33, "PageDown": 34, "End": 35, "Home": 36, "ArrowLeft": 37,
                       "ArrowUp": 38, "ArrowRight": 39, "ArrowDown": 40, "Insert": 45, "Delete": 46,
                       "Meta": 91}.get(key, 0)
            if len(key) == 1:
                upper = key.upper()
                if len(upper) == 1 and upper.isalnum():
                    virtual = ord(upper)
            elif code.startswith("Key") and len(code) == 4:
                virtual = ord(code[-1])
            elif code.startswith("Digit") and len(code) == 6:
                virtual = ord(code[-1])
            elif code.startswith("F") and code[1:].isdigit() and 1 <= int(code[1:]) <= 24:
                virtual = 111 + int(code[1:])
            await held["cdp"].send("Input.dispatchKeyEvent", {
                "type": ("keyDown" if text else "rawKeyDown") if down else "keyUp",
                "code": code, "key": key, "text": text if down else "", "modifiers": modifiers,
                "windowsVirtualKeyCode": virtual, "autoRepeat": down and repeat})
        else:
            raise ValueError("Unknown input event.")
        return {}

    async def glide(self, held):
        """Send the pending wheel distance as an ease-out over about 100 ms."""
        left = held["glide"]["left"]
        while abs(left[0]) >= .5 or abs(left[1]) >= .5:
            step = [value if abs(value) < 4 else value * .4 for value in left]
            left[0] -= step[0]
            left[1] -= step[1]
            x, y = held["position"]
            task = asyncio.create_task(held["cdp"].send("Input.dispatchMouseEvent", {
                "type": "mouseWheel", "x": x, "y": y, "deltaX": step[0], "deltaY": step[1],
                "modifiers": held["modifiers"],
                "buttons": sum(MOUSE_BUTTONS[b] for b in held["buttons"])}))
            self.pointer_tasks.add(task)
            task.add_done_callback(self.pointer_done)
            await asyncio.sleep(1 / 60)

    async def update_audio(self, announce=True):
        result = await self.worker.evaluate("() => self.kanto({op:'pages'})")
        changed = False
        for entry in list(self.tabs):
            if "target" not in entry:
                if "cdp" not in entry:
                    entry["cdp"] = await self.context.new_cdp_session(entry["page"])
                info = await entry["cdp"].send("Target.getTargetInfo")
                entry["target"] = info["targetInfo"]["targetId"]
            remote = next((tab for tab in result["tabs"] if tab.get("target") == entry["target"]), None)
            if remote is None:
                continue
            entry["chrome_tab"] = remote["id"]
            for field in ("audible", "muted"):
                changed |= entry.get(field, False) != remote[field]
                entry[field] = remote[field]
        if changed and announce:
            await self.announce()

    async def mute_tab(self, request):
        await self.update_audio()
        entry = self.find(int(request["tab"]))
        await self.worker.evaluate("message => self.kanto(message)",
                                   {"op": "mute", "tab": entry["chrome_tab"], "muted": request["muted"]})
        await self.update_audio()
        return await self.state()

    async def select_tab(self, request):
        await self.activate(int(request["tab"]))
        return await self.state()

    async def new_tab(self, request):
        if len(self.tabs) >= MAX_TABS:
            raise ValueError("This browser already has the maximum number of tabs.")
        url = request.get("url") or "about:blank"
        if not navigable(url):
            raise ValueError("This address cannot be opened in the browser.")
        page = await self.context.new_page()
        async with self.lock:
            entry = self.register(page)
            await self._activate(entry["id"])
        if url != "about:blank":
            await page.goto(url, wait_until="domcontentloaded", timeout=NAVIGATION_TIMEOUT_MS)
        return {**(await self.state()), "created_tab": entry["id"]}

    async def close_tab(self, request):
        entry = self.find(int(request["tab"]))
        await entry["page"].close()
        if entry in self.tabs:
            await self.on_closed(entry)
        return await self.state()


OPERATIONS = {
    "input": "input",
    "live": "live",
    "navigate": "navigate",
    "traverse_history": "traverse_history",
    "read_selection": "read_selection",
    "tabs": "tab_state",
    "snapshot": "snapshot",
    "screenshot": "screenshot",
    "click": "click",
    "fill": "fill",
    "click_at": "click_at",
    "type": "type_text",
    "press": "press",
    "wheel": "wheel",
    "select_tab": "select_tab",
    "mute_tab": "mute_tab",
    "focus": "focus",
    "new_tab": "new_tab",
    "close_tab": "close_tab",
    "resize": "resize",
    "download_cancel": "cancel_download",
    "choose_files": "choose_files",
}


async def dispatch(browser, request):
    operation = request.get("op")
    if operation == "start":
        return await browser.start(request)
    if browser.context is None:
        raise RuntimeError("The browser has not started.")
    method = OPERATIONS.get(operation)
    if method is None:
        raise ValueError("Unknown browser operation.")
    return await getattr(browser, method)(request)


def bounded(message):
    return str(message)[:ERROR_LIMIT]


async def main():
    global PROTOCOL_FD
    # Library output must never reach the protocol: it goes to stderr instead.
    PROTOCOL_FD = os.dup(1)
    os.dup2(2, 1)
    loop = asyncio.get_running_loop()
    output = Output()
    writer = asyncio.ensure_future(write_lines(output))
    inbox = asyncio.Queue()
    threading.Thread(target=read_stdin, args=(loop, inbox), daemon=True).start()
    browser = Browser(output)
    operations = asyncio.Lock()
    inputs = asyncio.Lock()
    tasks = set()

    async def answer(request):
        try:
            if request.get("op") == "input":
                async with inputs:
                    result = await dispatch(browser, request)
            else:
                async with operations:
                    result = await dispatch(browser, request)
            if "id" in request:
                await output.reply({"id": request["id"], "ok": True, "result": result})
        except Exception as error:
            if "id" in request:
                await output.reply({"id": request["id"], "ok": False,
                                    "error": bounded(error) or type(error).__name__})
            else:
                print("Browser input failed: " + bounded(error), file=sys.stderr)

    try:
        while True:
            line = await inbox.get()
            if line is None:
                break
            try:
                request = json.loads(line)
            except ValueError:
                continue
            if not isinstance(request, dict):
                continue
            request_id = request.get("id")
            if request.get("op") == "close":
                await browser.close()
                await output.reply({"id": request_id, "ok": True, "result": {}})
                break
            task = asyncio.create_task(answer(request))
            tasks.add(task)
            task.add_done_callback(tasks.discard)
    finally:
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        await browser.close()
        await output.queue.join()
        writer.cancel()


if __name__ == "__main__":
    asyncio.run(main())
