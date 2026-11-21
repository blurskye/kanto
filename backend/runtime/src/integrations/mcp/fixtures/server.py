#!/usr/bin/env python3
"""Disposable MCP peer: real stdio, including late replies, crashes and hangs."""
import json
import os
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
# One line per process start, so tests can count starts and find the pid of a starting process.
with open(os.path.join(HERE, "starts.log"), "a") as starts:
    starts.write(f"{os.getpid()}\n")
lock = threading.Lock()
initialized = False
if "--exit" in sys.argv:
    sys.stderr.write("fixture startup failed\n")
    sys.exit(2)


def send(request, result):
    with lock:
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)


def answer(request):
    args = request["params"].get("arguments", {})
    action = args.get("action", "echo")
    if action == "crash":
        sys.stderr.write("x" * 70000 + "\nfixture crash " + os.environ.get("MCP_SECRET", "") + "\n")
        sys.stderr.flush()
        os._exit(3)
    if action == "hang":
        return
    if action == "stderr-flood":
        def flood():
            while True:
                os.write(2, b"diagnostic output\n" * 1024)
        threading.Thread(target=flood, daemon=True).start()
        time.sleep(0.05)
    if action == "slow":
        time.sleep(2)
    if action == "late":
        with open(os.path.join(HERE, "late-started"), "w"):
            pass
        while not os.path.exists(os.path.join(HERE, "release-late")):
            time.sleep(0.01)
    result = {"pid": os.getpid(), "cwd": os.getcwd(), "text": args.get("text", "stdio works"),
              "secret": os.environ.get("MCP_SECRET", ""), "argv": sys.argv[1:]}
    if action == "child":
        child = subprocess.Popen(["python3", "-c", "import time; time.sleep(300)"])
        result["child"] = child.pid
    send(request, {"content": [{"type": "text", "text": json.dumps(result, ensure_ascii=False)}], "isError": False})
    if action == "late":
        with open(os.path.join(HERE, "late-sent"), "w"):
            pass
    if action == "exit-after-response":
        os._exit(0)


for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    if "--ping" in sys.argv and method in ("initialize", "tools/call"):
        # Same numeric ID as the client request: the two directions are independent.
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "method": "ping"}), flush=True)
        response = json.loads(next(sys.stdin))
        assert response == {"jsonrpc": "2.0", "id": request["id"], "result": {}}
        print(json.dumps({"jsonrpc": "2.0", "id": "unsupported", "method": "fixture/unsupported"}), flush=True)
        response = json.loads(next(sys.stdin))
        assert response["id"] == "unsupported" and response["error"]["code"] == -32601
    if method == "initialize":
        # Tests create this file to keep a start in progress while another caller or a removal arrives.
        if os.path.exists(os.path.join(HERE, "slow-start")):
            time.sleep(1)
        if os.path.exists(os.path.join(HERE, "hold-initialize")):
            with open(os.path.join(HERE, "initialize-entered"), "w"):
                pass
            # The test disables the server while initialize is still unanswered.
            threading.Event().wait()
        send(request, {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}},
                       "serverInfo": {"name": "stdio-fixture", "version": "1"}})
    elif method == "notifications/initialized":
        initialized = True
    elif method == "tools/list":
        assert initialized
        schema = {"type": "object", "properties": {"text": {"type": "string"}, "action": {"type": "string"}}}
        if os.environ.get("MCP_SECRET"):
            schema["properties"][os.environ["MCP_SECRET"]] = {"type": "string"}
        tools = [{"name": "echo", "description": "Echo text and inspect this fixture process.", "inputSchema": schema}]
        # `--tools=N` makes the peer advertise N tools, for catalog-size tests.
        count = next((int(arg.split("=")[1]) for arg in sys.argv if arg.startswith("--tools=")), 1)
        tools += [{"name": f"tool_{i}", "description": f"Fixture tool number {i}. It echoes its input.", "inputSchema": schema} for i in range(1, count)]
        send(request, {"tools": tools})
    elif method == "tools/call":
        assert initialized
        action = request["params"].get("arguments", {}).get("action", "echo")
        with open(os.path.join(HERE, "calls.log"), "a") as calls:
            calls.write(action + "\n")
        if action == "pause":
            open(os.path.join(HERE, "paused"), "w").close()
            while not os.path.exists(os.path.join(HERE, "resume")):
                time.sleep(0.01)
        threading.Thread(target=answer, args=(request,), daemon=True).start()
