"""Owned capture-driver cleanup, without starting a browser or daemon."""
import importlib.util
from pathlib import Path
import signal
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location(
    "capture_web", Path(__file__).resolve().parents[1] / "capture-web-screens.py")
capture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(capture)


class CaptureWebGroupsTest(unittest.TestCase):
    def test_mutating_scenes_cannot_hide_shared_sidebar_rows(self):
        shared = dict(view="sidebar", name="shared")
        seeded = dict(view="sidebar", name="seeded", rowStatus=True)
        notice = dict(view="chat", name="retry", notice="retry")
        self.assertEqual(capture.groups_for([shared, seeded, notice]), [[shared], [seeded], [notice]])

    def test_width_shards_cover_both_themes_without_overlap(self):
        full = {item["name"] for item in capture.selected_screens(None, True, None)}
        desktop, phone = ({item["name"] for item in capture.selected_screens(None, True, layout)}
                          for layout in ("desktop", "phone"))
        self.assertTrue(desktop and phone)
        self.assertFalse(desktop & phone)
        self.assertEqual(desktop | phone, full)

    def test_phone_run_notices_keep_legacy_light_names_without_duplicate_twins(self):
        names = ["p02-run-retry", "p02-run-retry-dark",
                 "p02-run-limit-menu", "p02-run-limit-menu-dark"]
        selected = capture.selected_screens(names, True, "phone")
        self.assertEqual({item["name"]: item.get("light", False) for item in selected},
                         {name: not name.endswith("-dark") for name in names})

    def test_interrupted_report_keeps_unfinished_screens(self):
        reports = [capture.interrupted([{"name": name}]) for name in ("one", "two", "three")]
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory) / "failures.txt"
            capture.write_report(report, reports)
            self.assertEqual(len(report.read_text().splitlines()), 3)
            reports[0] = ""
            reports[1] = "two: click failed\n"
            capture.write_report(report, reports)
            self.assertEqual(report.read_text(), "two: click failed\nthree: Couldn't finish the capture. Try again.\n")
            self.assertFalse(report.with_suffix(".tmp").exists())

    def test_a_hung_group_is_reported_and_discards_unverified_pngs(self):
        item = dict(view="chat", name="test", layout="phone")
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            png = output / "phone/test.png"
            png.parent.mkdir()
            png.touch()
            with patch.object(capture, "run_group", side_effect=subprocess.TimeoutExpired("driver", 1)):
                result, report = capture.capture_group([item], None, output, None, None, None)
            self.assertFalse(png.exists())
        self.assertEqual(result, 1)
        self.assertIn("test: Couldn't complete the capture group. Try again.", report)


class CaptureWebCleanupTest(unittest.TestCase):
    def test_driver_gets_time_to_close_its_browser(self):
        process = Mock(pid=123, **{"poll.return_value": None})
        with tempfile.TemporaryDirectory() as directory, patch.object(capture.os, "killpg") as kill:
            capture.stop_capture(process, Path(directory) / "browser.pid")
        process.terminate.assert_called_once_with()
        process.wait.assert_called_once_with(timeout=15)
        kill.assert_not_called()

    def test_hung_driver_and_detached_browser_groups_are_killed(self):
        process = Mock(pid=123, **{"poll.return_value": None})
        process.wait.side_effect = [subprocess.TimeoutExpired("capture", 15), 0]
        with tempfile.TemporaryDirectory() as directory, patch.object(capture.os, "killpg") as kill:
            pid = Path(directory) / "browser.pid"
            pid.write_text("456")
            capture.stop_capture(process, pid)
            self.assertFalse(pid.exists())
        self.assertEqual(kill.call_args_list, [unittest.mock.call(123, signal.SIGKILL),
                                               unittest.mock.call(456, signal.SIGKILL)])
