"""Exercise the gate itself without invoking Cargo or a running application."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "check-client-boundary.sh"
WEBVIEW = "kanto-desktop v0.1.0\ndioxus-desktop v0.7.10\nwry v0.53.5"
ANDROID_WEBVIEW = "kanto-mobile v0.1.0\ndioxus-desktop v0.7.10\nwry v0.53.5"
BLITZ = "dioxus-native v0.7.7\nblitz-dom v0.2.4"


class ClientBoundaryTest(unittest.TestCase):
    def check_graph(self, graph, exit_code=0, client="browser"):
        with tempfile.TemporaryDirectory(prefix="kanto-boundary-") as directory:
            cargo = Path(directory) / "cargo"
            cargo.write_text(
                '#!/bin/sh\nprintf "%s\\n" "$@" > "$TEST_CARGO_ARGS"\n'
                'printf "%s\\n" "$TEST_CARGO_GRAPH"\nexit "$TEST_CARGO_STATUS"\n'
            )
            cargo.chmod(0o700)
            arguments = Path(directory) / "arguments"
            result = subprocess.run(
                ["bash", str(SCRIPT), client],
                env={
                    **os.environ,
                    "PATH": directory + os.pathsep + os.environ["PATH"],
                    "TEST_CARGO_GRAPH": graph,
                    "TEST_CARGO_STATUS": str(exit_code),
                    "TEST_CARGO_ARGS": str(arguments),
                },
                capture_output=True,
                text=True,
                check=False,
            )
            result.cargo_args = arguments.read_text().splitlines() if arguments.exists() else []
            return result

    def test_accepts_browser_only_dependencies(self):
        result = self.check_graph("kanto-web v0.1.0\nkanto-client v0.1.0\nserde v1.0.228")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("is free of", result.stdout)

    def test_empty_or_unrelated_output_is_not_graph_evidence(self):
        for client in ("browser", "terminal"):
            for graph in ("", "serde v1.0.228", "kanto-client v0.1.0"):
                with self.subTest(client=client, graph=graph):
                    result = self.check_graph(graph, client=client)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("missing the selected package", result.stderr)
                    self.assertNotIn("is free of", result.stdout)
        for client, graph in (("linux", ANDROID_WEBVIEW), ("android", WEBVIEW)):
            with self.subTest(client=client):
                result = self.check_graph(graph, client=client)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("missing the selected package", result.stderr)

    def test_rejects_backend_dependencies(self):
        for crate in (
            "kanto-runtime", "kanto-daemon", "kanto-iroh-transport", "iroh", "iroh-tickets",
            "quinn-proto", "noq", "sqlx-core", "rusqlite", "libsqlite3-sys",
            "fastembed", "ort-sys", "qdrant-edge", "wasmi", "wasmi_core",
        ):
            with self.subTest(crate=crate):
                result = self.check_graph(f"kanto-web v0.1.0\n{crate} v1.0.0 (*)")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(crate, result.stderr)
                self.assertNotIn("is free of", result.stdout)

    def test_browser_rejects_native_renderers(self):
        for crate in ("dioxus-native", "dioxus-native-dom", "blitz-dom", "blitz-paint",
                      "blitz-shell", "wgpu", "wgpu-core", "wgpu-hal", "vello", "vello_cpu",
                      "winit", "dioxus-desktop", "wry", "webkit2gtk", "javascriptcore-rs",
                      "webview2-com"):
            with self.subTest(crate=crate):
                result = self.check_graph(f"kanto-web v0.1.0\n{crate} v1.0.0")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(crate, result.stderr)

    def test_cargo_failure_is_not_reported_as_success(self):
        for client in ("browser", "terminal", "linux", "android"):
            for partial_graph in ("", "serde v1.0.228"):
                with self.subTest(client=client, partial_graph=partial_graph):
                    result = self.check_graph(partial_graph, exit_code=42, client=client)
                    self.assertEqual(result.returncode, 42)
                    self.assertNotIn("is free of", result.stdout)

    def test_android_allows_webview_renderer_and_transport_without_host(self):
        result = self.check_graph(
            ANDROID_WEBVIEW + "\nkanto-client v0.1.0\nkanto-iroh-transport v0.1.0\niroh v1.1.0",
            client="android",
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_android_rejects_execution_and_storage(self):
        for crate in ("kanto-runtime", "kanto-daemon", "sqlx", "sqlx-core", "rusqlite", "libsqlite3-sys",
                      "fastembed", "ort", "qdrant-edge", "wasmi", "wasmi_core"):
            with self.subTest(crate=crate):
                result = self.check_graph(f"{crate} v1.0.0", client="android")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(crate, result.stderr)

    def test_webview_requires_one_renderer_and_no_backend(self):
        self.assertEqual(self.check_graph(WEBVIEW, client="linux").returncode, 0)
        self.assertEqual(self.check_graph(ANDROID_WEBVIEW, client="android").returncode, 0)
        for client, graph in (
            ("linux", "serde v1.0.229"),
            ("linux", BLITZ),
            ("linux", WEBVIEW + "\nblitz-dom v0.2.4"),
            ("linux", WEBVIEW + "\nkanto-runtime v0.1.0"),
            ("android", BLITZ),
            ("android", ANDROID_WEBVIEW + "\ndioxus-native v0.7.7"),
        ):
            with self.subTest(client=client, graph=graph):
                self.assertNotEqual(self.check_graph(graph, client=client).returncode, 0, graph)

    def test_webview_graph_requires_desktop_renderer(self):
        for client in ("linux", "android"):
            for graph in ("", "serde v1.0.228", "dioxus-desktop v0.7.10", "wry v0.53.5"):
                with self.subTest(client=client, graph=graph):
                    result = self.check_graph(graph, client=client)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("missing required renderer", result.stderr)

    def test_webview_graph_rejects_blitz(self):
        for client in ("linux", "android"):
            for crate in ("dioxus-native", "dioxus-native-dom", "blitz-dom", "blitz-paint",
                          "blitz-shell", "wgpu", "winit"):
                with self.subTest(client=client, crate=crate):
                    result = self.check_graph(WEBVIEW + f"\n{crate} v1.0.0", client=client)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(crate, result.stderr)

    def test_webview_graph_selects_real_renderer_feature_and_target(self):
        for client, package, target in (
            ("linux", "kanto-desktop", "x86_64-unknown-linux-gnu"),
            ("android", "kanto-mobile", "aarch64-linux-android"),
        ):
            with self.subTest(client=client):
                graph = WEBVIEW if client == "linux" else ANDROID_WEBVIEW
                result = self.check_graph(graph, client=client)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.cargo_args, [
                    "tree", "--locked", "--offline", "-p", package, "--target", target,
                    "--no-default-features", "--features", "webview",
                    "--edges", "normal,build", "--prefix", "none", "--format", "{p}",
                ])

    def test_terminal_is_a_client_without_renderer_or_host(self):
        good = self.check_graph("kanto-cli v0.1.0\nkanto-client v0.1.0", client="terminal")
        self.assertEqual(good.returncode, 0, good.stderr)
        self.assertNotIn("--features", good.cargo_args)
        for crate in ("kanto-runtime", "kanto-daemon", "sqlx", "ort", "iroh", "blitz-dom", "dioxus-native", "wgpu", "wry"):
            with self.subTest(crate=crate):
                self.assertNotEqual(self.check_graph(f"{crate} v1.0.0", client="terminal").returncode, 0)

    def test_unknown_client_fails(self):
        self.assertEqual(self.check_graph("", client="unknown").returncode, 2)


if __name__ == "__main__":
    unittest.main()
