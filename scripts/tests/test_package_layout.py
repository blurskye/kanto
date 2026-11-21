"""Checks the structural package-layout gate, not application behavior."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "check-package-layout.py"
spec = importlib.util.spec_from_file_location("package_layout", SCRIPT)
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


class PackageLayoutTest(unittest.TestCase):
    def test_current_workspace_layout_resolves(self):
        errors, counts = gate.check(gate.ROOT)
        self.assertEqual(errors, [])
        members = gate.load(gate.ROOT / "Cargo.toml")["workspace"]["members"]
        self.assertEqual(counts["manifests"], len(members))
        self.assertGreaterEqual(counts["build_scripts"], 2)
        self.assertGreaterEqual(counts["dioxus_configs"], 3)

    def test_missing_member_build_script_and_include_are_reported(self):
        with tempfile.TemporaryDirectory(prefix="kanto-layout-") as directory:
            root = Path(directory)
            (root / "Cargo.toml").write_text('[workspace]\nmembers = ["moved/pkg"]\n')
            pkg = root / "moved/pkg"
            (pkg / "src").mkdir(parents=True)
            (pkg / "Cargo.toml").write_text(
                '[package]\nname = "kanto-fixture"\nversion = "0.1.0"\nedition = "2021"\n'
                'build = "../../scripts/native-build.rs"\n')
            (pkg / "src/lib.rs").write_text('const CSS: &str = include_str!("assets/sheet.css");\n')
            errors, _ = gate.check(root)
            self.assertTrue(any("build script" in error for error in errors), errors)
            self.assertTrue(any("include input" in error for error in errors), errors)

    def test_stale_workspace_dependency_path_is_reported(self):
        with tempfile.TemporaryDirectory(prefix="kanto-layout-") as directory:
            root = Path(directory)
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers = ["frontends/client"]\n'
                '[workspace.dependencies]\nkanto-contracts = { path = "packages/contracts" }\n')
            client = root / "frontends/client"
            client.mkdir(parents=True)
            (client / "Cargo.toml").write_text('[package]\nname = "kanto-client"\nversion = "0.1.0"\n')
            errors, _ = gate.check(root)
            self.assertEqual(len(errors), 1, errors)
            self.assertIn("packages/contracts", errors[0])

    def test_removed_blitz_renderer_is_absent(self):
        root = gate.ROOT
        forbidden = ("dioxus-native", "dioxus-native-dom", "blitz-dom", "blitz-paint",
                     "blitz-shell", "kanto-ui/native-daemon", 'feature = "native"')
        for manifest in (root / "Cargo.toml", root / "frontends/graphical/desktop/Cargo.toml",
                         root / "frontends/graphical/mobile/Cargo.toml",
                         root / "frontends/graphical/shared/Cargo.toml"):
            text = manifest.read_text()
            for name in forbidden:
                self.assertNotIn(name, text, f"{manifest} reintroduces {name}")
        for directory in ("vendor/blitz-dom", "vendor/blitz-paint", "vendor/blitz-shell",
                          "vendor/dioxus-native-dom"):
            self.assertFalse((root / directory).exists(), f"{directory} must stay removed")
        for source in (root / "frontends/graphical/desktop/src/main.rs",
                       root / "frontends/graphical/mobile/src/main.rs"):
            text = source.read_text()
            self.assertNotIn("dioxus_native", text)
            self.assertNotIn("--renderer native", text)


if __name__ == "__main__":
    unittest.main()
