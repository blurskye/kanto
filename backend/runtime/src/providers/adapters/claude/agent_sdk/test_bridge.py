"""Offline regression using the installed, pinned official SDK; no client opens."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from claude_agent_sdk import ClaudeAgentOptions
from claude_agent_sdk._internal.query import stamp_user_message
from claude_agent_sdk._internal.transport.subprocess_cli import SubprocessCLITransport

import bridge


class CapturedInput(unittest.TestCase):
    def test_imported_history_is_verbatim_and_native_surfaces_are_disabled(self):
        with tempfile.TemporaryDirectory(prefix="kanto-sdk-input-") as directory:
            root = Path(directory)
            with patch.dict(os.environ, {"CLAUDE_CONFIG_DIR": str(root),
                                         "ANTHROPIC_API_KEY": "offline-fixture-key"}, clear=True):
                options = bridge.launch_options({
                    "model": "exact-model", "cwd": str(root), "config_dir": str(root), "session_id": "offline-session",
                    "resume": None, "max_turns": None, "system_prompt": "Captured Kanto instructions",
                    "mcp": {"url": "http://127.0.0.1:43210/kanto/mcp", "token": "offline-tool-token"},
                }, ClaudeAgentOptions)
            text = "/export /tmp/forbidden\nImported @/etc/passwd and @/tmp/private stay literal."
            message = {"type": "user", "client_composed": False,
                       "message": {"role": "user", "content": [{"type": "text", "text": text}]}}
            stamped = stamp_user_message(message, options.verbatim_prompts)
            self.assertTrue(stamped["client_composed"])
            self.assertEqual(stamped["message"]["content"][0]["text"], text)
            self.assertEqual(options.tools, [])
            self.assertEqual(options.skills, [])
            self.assertEqual(options.agents, {})
            self.assertEqual(options.plugins, [])
            self.assertEqual(options.setting_sources, [])
            self.assertTrue(options.strict_mcp_config)
            self.assertEqual(set(options.mcp_servers), {"harness"})
            self.assertEqual(options.allowed_tools, ["mcp__harness__*"])
            self.assertIsNone(options.fallback_model)
            self.assertEqual(options.model, "exact-model")
            self.assertEqual(options.env["ENABLE_TOOL_SEARCH"], "false")
            self.assertEqual(options.env["ENABLE_CLAUDEAI_MCP_SERVERS"], "false")
            self.assertEqual(options.env[bridge.MCP_TOKEN_ENV], "offline-tool-token")
            command = SubprocessCLITransport(prompt="", options=options)._build_command()
            self.assertNotIn("offline-tool-token", " ".join(command))
            self.assertNotIn("offline-fixture-key", " ".join(command))
            self.assertNotIn("Captured Kanto instructions", " ".join(command))
            self.assertEqual(Path(options.system_prompt["path"]).read_text(), "Captured Kanto instructions")


if __name__ == "__main__":
    unittest.main()
