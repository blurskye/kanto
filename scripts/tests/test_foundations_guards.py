"""Foundation wiring and nonzero-result guard tests; no Rust binaries are run."""
import importlib.util
from pathlib import Path
import shlex
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("test_results", SCRIPTS / "check-test-results.py")
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


class TestResultsTest(unittest.TestCase):
    def test_executed_tests_are_counted_across_suites(self):
        self.assertEqual(gate.check('test result: ok. 2 passed; 0 failed; 1 ignored;\n'
                                    'test result: ok. 0 passed; 0 failed; 0 ignored;\n'), 2)

    def test_stale_filter_empty_ignored_and_failed_logs_fail_closed(self):
        for log in (
            '', 'running 0 tests\n',
            'test result: ok. 0 passed; 0 failed; 0 ignored; 7 filtered out;',
            'test result: ok. 0 passed; 0 failed; 7 ignored; 0 filtered out;',
            'test result: FAILED. 2 passed; 1 failed; 0 ignored;',
            'test result: ok. 1 passed; 0 failed;\ntest result: FAILED. 0 passed; 1 failed;',
        ):
            with self.subTest(log=log), self.assertRaises(ValueError):
                gate.check(log)


class FoundationsWiringTest(unittest.TestCase):
    def setUp(self):
        self.source = (SCRIPTS / "check-foundations.sh").read_text()

    def test_all_boundary_modes_and_source_owners_are_wired(self):
        for guard in ("check-package-layout.py", "check-db-boundary.py", "check-frontend-boundaries.py", "check-rust-ui.py"):
            self.assertIn(f'python3 -B scripts/{guard}', self.source)
        for mode in ("browser", "terminal", "linux", "android"):
            self.assertIn(f'bash scripts/check-client-boundary.sh {mode}', self.source)

    def test_delivery_combinations_have_independent_target_checks(self):
        checks = [shlex.split(line) for line in self.source.splitlines() if line.startswith("cargo check ")]
        for command in checks:
            self.assertEqual(command.count("-p"), 1, "Combined packages hide feature isolation")
            for flag in ("--locked", "--offline", "--no-default-features"):
                self.assertIn(flag, command)
        expected = {
            ("kanto-web", "wasm32-unknown-unknown", "web"),
            ("kanto-web", "x86_64-unknown-linux-gnu", "server"),
            ("kanto-desktop", "x86_64-unknown-linux-gnu", "webview"),
            ("kanto-mobile", "aarch64-linux-android", "webview"),
            ("kanto-cli", "x86_64-unknown-linux-gnu", ""),
            ("kanto-api", "x86_64-unknown-linux-gnu", "server"),
            ("kanto-api", "x86_64-unknown-linux-gnu", "iroh"),
        }
        actual = set()
        for command in checks:
            value = lambda flag: command[command.index(flag) + 1] if flag in command else ""
            actual.add((value("-p"), value("--target"), value("--features")))
        self.assertLessEqual(expected, actual)

    def test_filtered_tests_require_executed_results_and_enable_ingress_fixtures(self):
        self.assertEqual(self.source.count("cargo test "), 1)
        self.assertIn('python3 -B scripts/check-test-results.py "$log"', self.source)
        self.assertIn('run_tests -p kanto-api --features server,native-client --lib "$scenario"', self.source)
        self.assertIn('grep -q "${package} is a"', self.source)


if __name__ == "__main__":
    unittest.main()
