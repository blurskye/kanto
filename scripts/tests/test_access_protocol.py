"""Regression probes for the source guard; no application/build/network use."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "check-access-protocol.py"
spec = importlib.util.spec_from_file_location("access_protocol", SCRIPT)
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


class AccessProtocolGuardTest(unittest.TestCase):
    def fixture(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        paths = {
            "shared/contracts/src/daemon.rs", "shared/contracts/src/runs.rs",
            "frontends/client/src/local.rs", "backend/api/src/application_rpc.rs",
            "scripts/package-daemon.sh", "scripts/check-linux-package.py",
            "scripts/install-user-daemon.py", "frontends/cli/src/app.rs", "frontends/cli/src/tui.rs",
        }
        for _, api, _, client in gate.ROUTES.values():
            paths.update((api, client))
        for path in paths:
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text((gate.ROOT / path).read_text())
        return root

    def mutate(self, path, before, after):
        root = self.fixture()
        target = root / path
        text = target.read_text()
        self.assertIn(before, text)
        target.write_text(text.replace(before, after))
        return gate.check_sources(root)

    def test_current_exact_routes_and_versions_hold(self):
        self.assertEqual(gate.check_sources(self.fixture()), [])

    def test_old_server_path_or_client_fallback_is_refused(self):
        for _, (route, api, _, client) in gate.ROUTES.items():
            legacy = route.replace("/api/v2/", "/api/")
            with self.subTest(route=route):
                self.assertTrue(self.mutate(api, route, legacy))
                self.assertTrue(self.mutate(client, "let handle:" if "tasks" in client else "let chat_id =", f'let forbidden_legacy = "{legacy}";\n' + ("let handle:" if "tasks" in client else "let chat_id =")))

    def test_scope_omission_cannot_be_defaulted_or_optional(self):
        field = "pub access_scope: access::AccessScope,"
        self.assertTrue(self.mutate("shared/contracts/src/runs.rs", field, "#[serde(default)]\n    " + field))
        self.assertTrue(self.mutate("shared/contracts/src/runs.rs", field, "pub access_scope: Option<access::AccessScope>,"))

    def test_exact_attach_and_package_version_cannot_drift(self):
        self.assertTrue(self.mutate("frontends/client/src/local.rs", "ready.api_version == API_VERSION", "ready.api_version <= API_VERSION"))
        self.assertTrue(self.mutate("shared/contracts/src/daemon.rs", "API_VERSION: u32 = 2", "API_VERSION: u32 = 1"))
        self.assertTrue(self.mutate("scripts/package-daemon.sh", "'api_version':2", "'api_version':1"))

    def test_a_second_legacy_registration_is_refused(self):
        root = self.fixture()
        (root / "backend/api/src/legacy.rs").write_text('#[post("/api/agent/run/start")]\npub async fn legacy() {}\n')
        self.assertTrue(gate.check_sources(root))


if __name__ == "__main__":
    unittest.main()
