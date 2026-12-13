"""Shared AgentFox helper client for standalone package tests."""
import json
import os
import queue
import subprocess
import threading
import time


def monotonic_us():
    return time.monotonic_ns() // 1000


def display_env(runtime):
    gpu = any(name.startswith("renderD") for name in os.listdir("/dev/dri")) if os.path.isdir("/dev/dri") else False
    return {
        "XDG_RUNTIME_DIR": str(runtime),
        "WLR_BACKENDS": "headless",
        "WLR_LIBINPUT_NO_DEVICES": "1",
        "WLR_RENDERER": "gles2" if gpu else "pixman",
    }


class Embed:
    """The JSON-lines helper protocol Kanto speaks to `agentfox embed`."""

    def __init__(self, command, env, log):
        self.process = subprocess.Popen(
            command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=log, cwd=env["HOME"],
        )
        self.next_id = 1
        # When the latest request was handed to the helper, CLOCK_MONOTONIC microseconds.
        self.sent_us = 0
        self.eof = False
        self.replies = {}
        self.events = queue.Queue()
        self.cond = threading.Condition()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            try:
                message = json.loads(line)
            except ValueError:
                continue
            if "event" in message:
                self.events.put(message)
                continue
            with self.cond:
                self.replies[message.get("id")] = message
                self.cond.notify_all()
        with self.cond:
            self.eof = True
            self.cond.notify_all()

    def call(self, op, timeout=60, **arguments):
        return self.receive(self.send(op, **arguments), timeout)

    def check_version(self):
        with self.cond:
            self.cond.wait_for(lambda: None in self.replies or self.eof, timeout=15)
            hello = self.replies.pop(None, {}).get("hello", {})
        if hello.get("version") != 2:
            raise RuntimeError("Packaged helper lacks version 2 targeted tab support")

    def send(self, op, **arguments):
        with self.cond:
            identifier = self.next_id
            self.next_id += 1
        request = {"id": identifier, "op": op, **arguments}
        self.process.stdin.write((json.dumps(request) + "\n").encode())
        self.process.stdin.flush()
        self.sent_us = monotonic_us()
        return identifier, op

    def receive(self, pending, timeout=60):
        identifier, op = pending
        deadline = time.monotonic() + timeout
        with self.cond:
            while identifier not in self.replies:
                left = deadline - time.monotonic()
                if left <= 0 or self.eof:
                    raise RuntimeError(f"{op}: no reply")
                self.cond.wait(left)
            reply = self.replies.pop(identifier)
        if not reply.get("ok"):
            failure = f"{op}: {reply.get('error')}"
            if detail := reply.get("detail"):
                failure += f" ({detail})"
            raise RuntimeError(failure)
        return reply.get("result") or {}

    def close(self):
        try:
            self.call("close", timeout=10)
        except Exception:
            pass
        try:
            self.process.stdin.close()
            self.process.wait(timeout=10)
        except Exception:
            self.process.kill()
            self.process.wait()
