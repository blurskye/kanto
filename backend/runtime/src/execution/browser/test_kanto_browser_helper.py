"""One physical page is one tab in the browser helper, however many paths report it."""

import asyncio
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import AsyncMock, patch

import kanto_browser_helper as helper


class FakePage:
    url = "about:blank"

    def __init__(self, icon=""):
        self.closed = False
        self.icon = icon
        self.main_frame = object()
        self.handlers = {}

    async def evaluate(self, script):
        if script == helper.ICON_SCRIPT:
            return self.icon
        return [1100, 615]

    def on(self, event, handler):
        self.handlers.setdefault(event, []).append(handler)

    async def close(self):
        self.closed = True

    async def set_viewport_size(self, size):
        self.viewport = size

    async def title(self):
        return ""

    async def opener(self):
        return None

    async def bring_to_front(self):
        pass


class Output:
    def event(self, payload):
        pass


class ProfileTest(unittest.TestCase):
    def test_previous_session_is_not_restored_and_other_preferences_survive(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "Default" / "Preferences"
            path.parent.mkdir()
            path.write_text(json.dumps({"session": {"restore_on_startup": 1, "startup_urls": ["https://old.example/"]},
                                       "profile": {"exit_type": "Crashed", "exited_cleanly": False},
                                       "other": {"keep": True}}))
            helper.prepare_profile(directory)
            prefs = json.loads(path.read_text())
            self.assertEqual(prefs["session"], {"restore_on_startup": 5, "startup_urls": []})
            self.assertEqual(prefs["profile"], {"exit_type": "Normal", "exited_cleanly": True})
            self.assertEqual(prefs["translate"], {"enabled": False})
            self.assertEqual(prefs["other"], {"keep": True})

    def test_an_older_extension_script_is_not_kept(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory) / "Default" / "Service Worker" / "ScriptCache"
            cache.mkdir(parents=True)
            (cache / "old_0").write_text("old worker")
            cookies = Path(directory) / "Default" / "Cookies"
            cookies.write_text("kept")
            helper.prepare_profile(directory)
            self.assertFalse((Path(directory) / "Default" / "Service Worker").exists())
            self.assertEqual(cookies.read_text(), "kept")


class TabRegistrationTest(unittest.TestCase):
    def test_registering_one_page_twice_keeps_one_tab(self):
        browser = helper.Browser(Output())
        page = FakePage()
        first = browser.register(page)
        second = browser.register(page)
        self.assertIs(first, second)
        self.assertEqual(len(browser.tabs), 1)

    def test_a_registered_page_is_kept_even_at_the_tab_limit(self):
        browser = helper.Browser(Output())
        pages = [FakePage() for _ in range(helper.MAX_TABS)]
        for page in pages:
            browser.register(page)
        asyncio.run(browser.on_page(pages[0]))
        self.assertFalse(pages[0].closed)
        self.assertEqual(len(browser.tabs), helper.MAX_TABS)

    def test_a_new_page_past_the_tab_limit_is_closed(self):
        browser = helper.Browser(Output())
        for _ in range(helper.MAX_TABS):
            browser.register(FakePage())
        extra = FakePage()
        asyncio.run(browser.on_page(extra))
        self.assertTrue(extra.closed)
        self.assertEqual(len(browser.tabs), helper.MAX_TABS)


class BrowserOrderingTest(unittest.IsolatedAsyncioTestCase):
    async def test_new_tab_reply_names_its_own_page(self):
        browser = helper.Browser(helper.Output())
        old = browser.register(FakePage())
        old["cdp"] = Cdp()
        browser.active = old["id"]
        browser.context = AsyncMock()
        page = FakePage()
        browser.context.new_page.return_value = page
        browser.cdp = AsyncMock()
        result = await browser.new_tab({})
        created = browser.entry_for(page)["id"]
        self.assertNotEqual(result["created_tab"], old["id"])
        self.assertEqual(result["created_tab"], created)
        self.assertEqual(browser.active, created)

    async def test_closing_last_tab_does_not_create_a_blank_replacement(self):
        browser = helper.Browser(helper.Output())
        browser.context = AsyncMock()
        page = FakePage()
        browser.active = browser.register(page)["id"]
        result = await browser.close_tab({"tab": browser.active})
        self.assertEqual(result["tabs"], [])
        browser.context.new_page.assert_not_awaited()

    async def test_only_current_pages_popups_take_focus(self):
        for opener_id in (None, 1, 2):
            browser = helper.Browser(helper.Output())
            browser.context = object()
            first, second = browser.register(FakePage()), browser.register(FakePage())
            browser.active = first["id"]
            browser.cdp = AsyncMock()
            popup = FakePage()
            popup.opener = AsyncMock(return_value=browser.find(opener_id)["page"] if opener_id else None)
            await browser.on_page(popup)
            entry = browser.entry_for(popup)
            self.assertEqual(entry["opener"], opener_id)
            self.assertEqual(browser.active, entry["id"] if opener_id == first["id"] else first["id"])

    async def test_the_page_gives_up_its_field_while_the_viewer_lacks_the_keyboard(self):
        browser = helper.Browser(helper.Output())
        browser.context = object()
        field = SimpleNamespace(evaluate=AsyncMock(), dispose=AsyncMock())
        handle = SimpleNamespace(as_element=lambda: field, dispose=AsyncMock())

        class Page(FakePage):
            evaluate_handle = AsyncMock(return_value=handle)
            keyboard = SimpleNamespace(type=AsyncMock())

        page = Page()
        entry = browser.register(page)
        browser.active = entry["id"]
        await browser.focus({"focused": False})
        page.evaluate_handle.assert_awaited_with(helper.DROP_FOCUS_SCRIPT)
        # A field the page focuses as it loads gives up the keyboard too.
        await browser.on_load(entry)
        self.assertEqual(page.evaluate_handle.await_count, 2)
        field.evaluate.assert_not_awaited()
        await browser.focus({"focused": True})
        field.evaluate.assert_awaited_once_with(helper.RESTORE_FOCUS_SCRIPT)
        self.assertIsNone(entry["blurred"])
        # Typing while the viewer is elsewhere, such as an agent's, gets its field back.
        await browser.focus({"focused": False})
        await browser.type_text({"text": "hi"})
        self.assertEqual(field.evaluate.await_count, 2)
        page.keyboard.type.assert_awaited_once_with("hi")

    async def test_resize_records_the_display_size_without_overriding_pages(self):
        browser = helper.Browser(helper.Output())
        first = browser.register(FakePage())
        first["cdp"] = Cdp()
        browser.active = first["id"]
        state = await browser.resize({"width": 812, "height": 600, "scale": 2})
        self.assertEqual((browser.viewport, browser.device_scale_factor), ({"width": 812, "height": 600}, 2))
        self.assertEqual((state["viewport_width"], state["viewport_height"]), (812, 600))
        self.assertEqual(first["cdp"].events, [])

    async def test_resize_rejects_out_of_bounds_or_non_integer_sizes(self):
        browser = helper.Browser(helper.Output())
        for width, height, scale in [(319, 600, 1), (800, 239, 1), (2561, 600, 1), (800, 1601, 1),
                                     (True, 600, 1), (800.5, 600, 1), (800, 600, 0), (800, 600, 5),
                                     (800, 600, 1.5)]:
            with self.assertRaises(ValueError):
                await browser.resize({"width": width, "height": height, "scale": scale})
        self.assertEqual(browser.viewport, helper.VIEWPORT)

    async def test_the_live_picture_is_ready_once_the_page_fills_the_display(self):
        browser = helper.Browser(helper.Output())
        browser.context = object()
        browser.worker = AsyncMock()
        sizes = iter([[1280, 760, 1], [1280, 800, 1]])

        class Page(FakePage):
            async def evaluate(self, script):
                return next(sizes) if script == helper.READY_SCRIPT else []

        browser.active = browser.register(Page())["id"]
        browser.tabs[0]["target"] = "page-target"
        browser.worker.evaluate.side_effect = lambda script: (
            {"tabs": []} if "pages" in script else {"since": helper.FULLSCREEN_HINT_MS})
        with patch.object(helper.asyncio, "sleep", AsyncMock()):
            state = await browser.live({"active": True})
        self.assertTrue(state["ready"])
        self.assertTrue(browser.media_active)
        state = await browser.live({"active": False})
        self.assertFalse(state["ready"])
        self.assertFalse(browser.media_active)

    async def test_the_live_picture_waits_out_the_fullscreen_hint(self):
        browser = helper.Browser(helper.Output())
        browser.context = object()
        browser.worker = AsyncMock()
        browser.worker.evaluate.side_effect = lambda script: (
            {"tabs": []} if "pages" in script else {"since": 10})

        class Page(FakePage):
            async def evaluate(self, script):
                return [1280, 800, 1]

        browser.active = browser.register(Page())["id"]
        browser.tabs[0]["target"] = "page-target"
        clock = iter(range(0, 100))
        with patch.object(helper.asyncio, "sleep", AsyncMock()), \
                patch.object(helper.time, "monotonic", side_effect=lambda: next(clock)):
            state = await browser.live({"active": True})
        self.assertFalse(state["ready"])

    async def test_a_new_page_hides_the_live_picture_first(self):
        output = helper.Output()
        browser = helper.Browser(output)
        browser.context = object()
        browser.active = browser.register(FakePage())["id"]
        await browser.on_page(FakePage())
        self.assertEqual(output.queue.get_nowait(), {"event": "page_opened"})

    async def test_snapshot_notice_fits_runtime_limit(self):
        browser = helper.Browser(helper.Output())

        class Page(FakePage):
            url = "about:blank"

            async def aria_snapshot(self, **kwargs):
                return "日本語" * helper.SNAPSHOT_LIMIT

        browser.active = browser.register(Page())["id"]
        result = await browser.snapshot({})
        self.assertEqual(len(result["text"]), helper.SNAPSHOT_LIMIT)
        self.assertTrue(result["text"].endswith("\n[truncated]"))

    async def test_consecutive_dropped_frames_accumulate(self):
        output = helper.Output()
        browser = helper.Browser(output)
        for _ in range(helper.OUTPUT_QUEUE):
            output.event({"event": "frame"})
        on_frame = browser.frame_handler(1)
        frame = {"viewportWidth": 1, "viewportHeight": 1, "data": "eA=="}
        for _ in range(7):
            on_frame(frame)
        self.assertEqual(output.dropped, 7)
        output.queue.get_nowait()
        on_frame(frame)
        frames = []
        while not output.queue.empty():
            frames.append(output.queue.get_nowait())
        self.assertEqual(frames[-1]["dropped"], 7)
        self.assertEqual(output.dropped, 0)

    async def test_close_during_explicit_selection_keeps_selected_tab(self):
        browser = helper.Browser(helper.Output())
        browser.context = object()
        selecting = asyncio.Event()
        release = asyncio.Event()

        class Page(FakePage):
            async def title(self):
                return "tab"

            async def bring_to_front(self):
                if self is b["page"]:
                    selecting.set()
                    await release.wait()

        a, b, c = [browser.register(Page()) for _ in range(3)]
        for entry in (a, b, c):
            entry["cdp"] = Cdp()
        await browser.activate(a["id"])
        selection = asyncio.create_task(browser.activate(b["id"]))
        await selecting.wait()
        closing = asyncio.create_task(browser.on_closed(a))
        await asyncio.sleep(0)
        release.set()
        await asyncio.gather(selection, closing)
        self.assertEqual(browser.active, b["id"])
        self.assertIs(browser.active_page(), b["page"])
        self.assertNotIn(a, browser.tabs)

    async def test_old_title_read_cannot_publish_after_closed_state(self):
        output = helper.Output()
        browser = helper.Browser(output)
        browser.context = object()
        reading = asyncio.Event()
        release = asyncio.Event()

        class Page(FakePage):
            url = "about:blank"

            async def title(self):
                reading.set()
                await release.wait()
                return "old title"

        entry = browser.register(Page())
        announcing = asyncio.create_task(browser.announce())
        await reading.wait()
        closing = asyncio.create_task(browser.on_closed(entry))
        await asyncio.sleep(0)
        release.set()
        await asyncio.gather(announcing, closing)
        states = []
        while not output.queue.empty():
            states.append(output.queue.get_nowait())
        self.assertEqual(states[-1]["tabs"], [])

    async def test_state_waits_for_queue_space_instead_of_dropping(self):
        output = helper.Output()
        browser = helper.Browser(output)
        browser.context = object()
        for _ in range(helper.OUTPUT_QUEUE):
            output.event({"event": "frame"})
        announcing = asyncio.create_task(browser.announce())
        await asyncio.sleep(0)
        self.assertFalse(announcing.done())
        output.queue.get_nowait()
        await announcing
        states = []
        while not output.queue.empty():
            states.append(output.queue.get_nowait())
        self.assertEqual(states[-1], {"event": "state", "url": "about:blank", "title": "", "tabs": [], "viewport_width": 1280, "viewport_height": 800})
        self.assertEqual(output.dropped, 0)
class NavigationGuardTest(unittest.IsolatedAsyncioTestCase):
    async def test_only_non_navigable_main_frames_are_sent_to_blank(self):
        browser = helper.Browser(Output())
        page = FakePage()
        page.goto = AsyncMock()
        browser.register(page)
        tasks = []
        browser.schedule = lambda awaitable: tasks.append(asyncio.create_task(awaitable))
        for url in ("https://example.com/", "http://localhost/", "about:blank",
                    "data:text/html,hello", "blob:https://example.com/video",
                    "file:///etc/passwd", "chrome://settings/"):
            for main in (False, True):
                with self.subTest(url=url, main=main):
                    frame = SimpleNamespace(url=url)
                    page.main_frame = frame if main else object()
                    page.goto.reset_mock()
                    for handler in page.handlers["framenavigated"]:
                        handler(frame)
                    await asyncio.gather(*tasks)
                    tasks.clear()
                    if main and url.startswith(("file:", "chrome:")):
                        page.goto.assert_awaited_once_with("about:blank")
                    else:
                        page.goto.assert_not_awaited()


class Recording:
    def __init__(self):
        self.events = []
        self.dropped = 0

    def event(self, payload):
        self.events.append(payload)
        return True

    async def reply(self, payload):
        self.events.append(payload)


class FakeRequest:
    def __init__(self, frame, navigation=True):
        self.frame = frame
        self.navigation = navigation

    def is_navigation_request(self):
        return self.navigation


class NavigationWaitTest(unittest.IsolatedAsyncioTestCase):
    async def test_a_watched_navigation_returns_at_commit_and_an_agent_waits_for_the_document(self):
        browser = helper.Browser(Recording())
        page = FakePage()
        page.goto = AsyncMock()
        browser.active = browser.register(page)["id"]
        await browser.navigate({"url": "https://example.com/", "wait": "commit"})
        await browser.navigate({"url": "https://example.com/"})
        self.assertEqual([call.kwargs["wait_until"] for call in page.goto.await_args_list],
                         ["commit", "domcontentloaded"])


class LoadingTest(unittest.TestCase):
    def test_only_a_main_frame_navigation_marks_the_tab_loading(self):
        browser = helper.Browser(Recording())
        page = FakePage(icon="data:image/png;base64,AA==")
        entry = browser.register(page)

        async def navigate():
            browser.on_request(entry, FakeRequest(object()))
            self.assertFalse(entry["loading"], "a frame inside the page")
            browser.on_request(entry, FakeRequest(page.main_frame, navigation=False))
            self.assertFalse(entry["loading"], "a resource of the page")
            browser.on_request(entry, FakeRequest(page.main_frame))
            self.assertTrue(entry["loading"])
            await browser.on_load(entry)

        asyncio.run(navigate())
        self.assertFalse(entry["loading"])
        self.assertEqual(entry["icon"], "data:image/png;base64,AA==")

    def test_a_page_without_an_icon_link_or_a_web_address_has_no_icon(self):
        browser = helper.Browser(Recording())
        self.assertIsNone(asyncio.run(browser.page_icon(FakePage())))


class Cdp:
    def __init__(self):
        self.events = []
        self.picture = "AA=="

    async def send(self, method, params):
        self.events.append((method, params))
        if method == "Page.captureScreenshot":
            return {"data": self.picture}


class InputPage(FakePage):
    def __init__(self):
        super().__init__()
        self.moves = []

    def is_closed(self):
        return self.closed

    async def go_back(self, **options):
        self.moves.append(("go_back", options))

    async def reload(self, **options):
        self.moves.append(("reload", options))


class CdpInputTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.browser = helper.Browser(Recording())
        self.page = InputPage()
        self.cdp = Cdp()
        entry = self.browser.register(self.page)
        entry["cdp"] = self.cdp
        self.browser.active = entry["id"]

    async def send(self, **event):
        await self.browser.input({"viewer": "test", "event": event})

    async def test_move_and_wheel_do_not_wait_for_renderer_but_button_does(self):
        gate = asyncio.Event()
        finished = []
        original = self.cdp.send

        async def delayed(method, params):
            result = await original(method, params)
            if params.get("type") in ("mouseMoved", "mouseWheel"):
                await gate.wait()
            finished.append(params.get("type"))
            return result

        self.cdp.send = delayed
        await asyncio.wait_for(self.send(kind="move", x=.1, y=.2), 1)
        await asyncio.wait_for(self.send(kind="wheel", x=.3, y=.4, dx=1, dy=13), 1)
        self.assertEqual([p["type"] for m, p in self.cdp.events if m == "Input.dispatchMouseEvent"],
                         ["mouseMoved", "mouseWheel"])
        self.assertEqual(finished, [])
        button = asyncio.create_task(self.send(kind="button", x=.3, y=.4, button=0, down=True))
        await asyncio.sleep(0)
        self.assertFalse(button.done())
        gate.set()
        await button
        self.assertEqual(finished[-3:], ["mouseMoved", "mouseWheel", "mousePressed"])
        await self.send(kind="release")
        self.assertFalse(self.browser.pointer_tasks)

    async def test_key_and_release_wait_for_pending_pointer_dispatch(self):
        for kind in ("key", "release"):
            gate = asyncio.Event()
            original = self.cdp.send

            async def delayed(method, params):
                result = await original(method, params)
                if params.get("type") == "mouseWheel":
                    await gate.wait()
                return result

            self.cdp.send = delayed
            await self.send(kind="wheel", x=.5, y=.5, dx=0, dy=13)
            event = dict(kind="key", code="KeyA", key="a", down=True) if kind == "key" else dict(kind="release")
            barrier = asyncio.create_task(self.send(**event))
            await asyncio.sleep(0)
            self.assertFalse(barrier.done())
            gate.set()
            await barrier
            self.cdp.send = original
        self.assertEqual(self.browser.held, {})

    async def test_wheel_notches_glide_but_touchpad_deltas_go_at_once(self):
        await self.send(kind="wheel", x=.5, y=.5, dx=0, dy=100)
        await self.send(kind="wheel", x=.5, y=.5, dx=0, dy=100)
        await self.browser.held["test"]["glide"]["task"]
        steps = [p["deltaY"] for _, p in self.cdp.events if p.get("type") == "mouseWheel"]
        self.assertGreater(len(steps), 4)
        self.assertGreater(steps[0], steps[-1])
        self.assertAlmostEqual(sum(steps), 200)
        await self.send(kind="wheel", x=.5, y=.5, dx=0, dy=13)
        self.assertEqual(self.cdp.events[-1][1]["deltaY"], 13)
        await self.send(kind="release")

    async def test_pointer_fractions_are_css_pixels_not_device_pixels(self):
        self.browser.device_scale_factor = 2
        await self.send(kind="button", x=1, y=.5, button=2, down=True)
        self.assertEqual(self.cdp.events[-1], ("Input.dispatchMouseEvent", {
            "type": "mousePressed", "x": 1279, "y": 399.5, "button": "right",
            "buttons": 2, "modifiers": 0, "clickCount": 1}))
        await self.send(kind="release")
        self.assertEqual(self.cdp.events[-1], ("Input.dispatchMouseEvent", {
            "type": "mouseReleased", "x": 1279, "y": 399.5, "button": "right",
            "buttons": 0, "modifiers": 0, "clickCount": 1}))
        self.assertEqual(self.browser.held, {})

    async def test_side_buttons_press_release_and_cleanup_use_cdp(self):
        for number, button, mask in [(3, "back", 8), (4, "forward", 16)]:
            for release in (False, True):
                await self.send(kind="button", x=.5, y=.5, button=number, down=True)
                self.assertEqual(self.cdp.events[-1], ("Input.dispatchMouseEvent", {
                    "type": "mousePressed", "x": 639.5, "y": 399.5, "button": button,
                    "buttons": mask, "modifiers": 0, "clickCount": 1}))
                if release:
                    await self.send(kind="release")
                else:
                    await self.send(kind="button", x=.5, y=.5, button=number, down=False)
                self.assertEqual(self.cdp.events[-1], ("Input.dispatchMouseEvent", {
                    "type": "mouseReleased", "x": 639.5, "y": 399.5, "button": button,
                    "buttons": 0, "modifiers": 0, "clickCount": 1}))
                await self.send(kind="release")

    async def test_mouse_events_carry_held_modifiers_and_drag_buttons(self):
        for key, mask in [("Control", 2), ("Shift", 8), ("Alt", 1), ("Meta", 4)]:
            await self.send(kind="key", code=key + "Left", key=key, down=True)
            await self.send(kind="move", x=.5, y=.5)
            self.assertEqual(self.cdp.events[-1][1]["modifiers"], mask)
            await self.send(kind="button", x=.5, y=.5, button=0, down=True)
            self.assertEqual(self.cdp.events[-1][1]["modifiers"], mask)
            await self.send(kind="move", x=.6, y=.6)
            self.assertEqual(self.cdp.events[-1], ("Input.dispatchMouseEvent", {
                "type": "mouseMoved", "x": .6 * 1279, "y": .6 * 799,
                "button": "left", "buttons": 1, "modifiers": mask}))
            await self.send(kind="wheel", x=.6, y=.6, dx=12, dy=-40)
            self.assertEqual(self.cdp.events[-1], ("Input.dispatchMouseEvent", {
                "type": "mouseWheel", "x": .6 * 1279, "y": .6 * 799,
                "deltaX": 12, "deltaY": -40, "buttons": 1, "modifiers": mask}))
            await self.send(kind="button", x=.6, y=.6, button=0, down=False)
            self.assertEqual(self.cdp.events[-1][1]["modifiers"], mask)
            await self.send(kind="key", code=key + "Left", key=key, down=False)
            await self.send(kind="move", x=.5, y=.5)
            self.assertEqual(self.cdp.events[-1][1]["modifiers"], 0)
            await self.send(kind="release")

    async def test_modifier_combinations_and_both_sides_stay_held_until_key_up(self):
        for code, key in [("ControlLeft", "Control"), ("ControlRight", "Control"),
                          ("ShiftLeft", "Shift")]:
            await self.send(kind="key", code=code, key=key, down=True)
        await self.send(kind="key", code="ControlLeft", key="Control", down=False)
        await self.send(kind="button", x=.5, y=.5, button=0, down=True)
        self.assertEqual(self.cdp.events[-1][1]["modifiers"], 10)
        await self.send(kind="key", code="ControlRight", key="Control", down=False)
        await self.send(kind="release")
        mouse_up = [params for method, params in self.cdp.events
                    if method == "Input.dispatchMouseEvent"][-1]
        self.assertEqual((mouse_up["type"], mouse_up["modifiers"]), ("mouseReleased", 8))

    async def test_double_and_triple_click_counts_match_on_press_and_release(self):
        self.browser.device_scale_factor = 3
        with patch.object(helper.time, "monotonic", side_effect=[10, 10.5, 10.75]):
            for index in range(3):
                # Four CSS pixels (not device pixels) still continue the click sequence.
                await self.send(kind="button", x=(100 + index * 4) / 1279,
                                y=100 / 799, button=0, down=True)
                self.assertEqual(self.cdp.events[-1][1]["clickCount"], index + 1)
                if index == 2:
                    await self.send(kind="release")
                else:
                    await self.send(kind="button", x=(100 + index * 4) / 1279,
                                    y=100 / 799, button=0, down=False)
                self.assertEqual(self.cdp.events[-1][1]["clickCount"], index + 1)

    async def test_click_count_resets_after_timeout_distance_or_different_button(self):
        with patch.object(helper.time, "monotonic", side_effect=[10, 10.501, 10.6, 10.7, 10.8]):
            for x, y, button in [(100, 100, 0), (100, 100, 0), (103, 103, 0),
                                 (103, 103, 2), (103, 103, 0)]:
                await self.send(kind="button", x=x / 1279, y=y / 799, button=button, down=True)
                self.assertEqual(self.cdp.events[-1][1]["clickCount"], 1)
                await self.send(kind="button", x=x / 1279, y=y / 799, button=button, down=False)
                self.assertEqual(self.cdp.events[-1][1]["clickCount"], 1)

    async def test_international_text_and_shortcuts_use_dom_keys(self):
        await self.send(kind="key", code="Quote", key="é", down=True)
        event = self.cdp.events[-1][1]
        self.assertEqual((event["code"], event["key"], event["text"]), ("Quote", "é", "é"))
        await self.send(kind="key", code="ControlLeft", key="Control", down=True)
        await self.send(kind="key", code="KeyA", key="a", down=True)
        event = self.cdp.events[-1][1]
        self.assertEqual((event["modifiers"], event["text"], event["windowsVirtualKeyCode"]), (2, "", 65))
        await self.send(kind="release")
        self.assertEqual(self.cdp.events[-1][1]["type"], "keyUp")

    async def test_shortcuts_use_logical_keys_without_changing_physical_codes(self):
        await self.send(kind="key", code="ControlLeft", key="Control", down=True)
        for code, key, virtual in [("KeyQ", "a", 65), ("KeyA", "q", 81),
                                   ("Digit1", "2", 50), ("KeyZ", "Z", 90),
                                   ("KeyQ", "@", 0), ("F5", "F5", 116),
                                   ("ArrowLeft", "ArrowLeft", 37)]:
            for down in (True, False):
                with self.subTest(code=code, key=key, down=down):
                    await self.send(kind="key", code=code, key=key, down=down)
                    event = self.cdp.events[-1][1]
                    self.assertEqual((event["code"], event["key"], event["windowsVirtualKeyCode"],
                                      event["modifiers"], event["text"]), (code, key, virtual, 2, ""))

    async def test_back_and_reload_keys_move_the_page_instead_of_reaching_it(self):
        await self.send(kind="key", code="F5", key="F5", down=True)
        await self.send(kind="key", code="AltLeft", key="Alt", down=True)
        sent = len(self.cdp.events)
        await self.send(kind="key", code="ArrowLeft", key="ArrowLeft", down=True)
        await asyncio.sleep(0)
        self.assertEqual(len(self.cdp.events), sent)
        self.assertEqual(self.page.moves, [("reload", {"wait_until": "commit"}),
                                           ("go_back", {"wait_until": "commit"})])

    async def test_pressed_back_moves_the_page(self):
        self.page.keyboard = None
        await self.browser.press({"key": "Alt+ArrowLeft"})
        await asyncio.sleep(0)
        self.assertEqual(self.page.moves, [("go_back", {"wait_until": "commit"})])

    async def test_releasing_one_viewer_keeps_other_viewers_keys(self):
        await self.send(kind="key", code="KeyA", key="a", down=True)
        await self.browser.input({"viewer": "other", "event": {
            "kind": "key", "code": "KeyB", "key": "b", "down": True}})
        await self.send(kind="release")
        self.assertIn("other", self.browser.held)
        self.assertNotIn("test", self.browser.held)


class PicturesTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.output = helper.Output()
        self.browser = helper.Browser(self.output)
        self.cdp = Cdp()
        entry = self.browser.register(FakePage())
        entry["cdp"] = self.cdp
        self.browser.active = entry["id"]
        self.browser.device_scale_factor = 2

    async def picture(self):
        self.sleeps = []

        async def stop(delay):
            self.sleeps.append(delay)
            self.browser.context = None

        self.browser.context = object()
        with patch.object(helper.asyncio, "sleep", side_effect=stop):
            await self.browser.pictures()

    async def test_fallback_captures_without_resizing_and_reports_css_size(self):
        await self.picture()
        self.assertEqual(self.cdp.events, [("Page.captureScreenshot", {
            "format": "jpeg", "quality": helper.SCREENCAST_QUALITY})])
        frame = self.output.queue.get_nowait()
        self.assertEqual((frame["width"], frame["height"], frame["data"]), (1280, 800, "AA=="))

    async def test_fallback_drops_the_picture_if_the_display_resized(self):
        send = self.cdp.send

        async def resize_during_capture(method, params):
            picture = await send(method, params)
            self.browser.viewport = {"width": 598, "height": 762}
            return picture

        self.cdp.send = resize_during_capture
        await self.picture()
        self.assertTrue(self.output.queue.empty())

    async def test_oversized_picture_is_dropped_and_reported_in_next_frame(self):
        self.cdp.picture = "A" * (helper.MAX_FRAME_DATA + 4)
        await self.picture()
        self.assertEqual(len(self.cdp.events), 1)
        self.assertTrue(self.output.queue.empty())
        self.assertEqual(self.output.dropped, 1)
        self.cdp.picture = "A" * helper.MAX_FRAME_DATA
        await self.picture()
        frame = self.output.queue.get_nowait()
        self.assertEqual(frame["data"], self.cdp.picture)
        self.assertEqual(frame["dropped"], 1)
        self.assertEqual(self.output.dropped, 0)

    async def test_live_viewers_skip_pictures_and_poll_sound_once_a_second(self):
        self.browser.media_active = True
        self.browser.worker = AsyncMock()
        self.browser.tabs[0]["target"] = "page-target"
        self.browser.worker.evaluate.side_effect = [{"tabs": []}]
        await self.picture()
        self.assertEqual(self.browser.worker.evaluate.await_count, 1)
        self.browser.worker.evaluate.assert_any_await("() => self.kanto({op:'pages'})")
        self.assertEqual(self.sleeps, [1])
        self.assertEqual(self.cdp.events, [])
        self.assertTrue(self.output.queue.empty())


@unittest.skipUnless(os.environ.get("KANTO_BROWSER_TOOLCHAIN"), "requires the browser toolchain and an owned display")
class RestartTest(unittest.IsolatedAsyncioTestCase):
    async def test_a_restarted_browser_opens_one_blank_tab(self):
        toolchain = Path(os.environ["KANTO_BROWSER_TOOLCHAIN"])
        output = Recording()
        browser = helper.Browser(output)
        with tempfile.TemporaryDirectory(prefix="kanto-screenshot-") as temporary:
            root = Path(temporary)
            for name in ("profile", "downloads", "screenshots"):
                (root / name).mkdir()
            try:
                await browser.start({
                    "profile_dir": str(root / "profile"), "downloads_dir": str(root / "downloads"),
                    "screenshots_dir": str(root / "screenshots"),
                    "executable_path": str(toolchain / "bin/chromium"),
                    "extension_dir": str(toolchain / "share/kanto-browser/extension")})
                await browser.active_page().goto("data:text/html,<title>Old session</title>")
                await browser.new_tab({})
                await browser.close()
                browser = helper.Browser(output)
                await browser.start({
                    "profile_dir": str(root / "profile"), "downloads_dir": str(root / "downloads"),
                    "screenshots_dir": str(root / "screenshots"),
                    "executable_path": str(toolchain / "bin/chromium"),
                    "extension_dir": str(toolchain / "share/kanto-browser/extension")})
                state = await browser.state()
                self.assertEqual(len(state["tabs"]), 1)
                self.assertEqual(state["tabs"][0]["url"], "about:blank")
            finally:
                await browser.close()


if __name__ == "__main__":
    unittest.main()
