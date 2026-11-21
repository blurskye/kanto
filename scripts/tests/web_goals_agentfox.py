"""Goal acceptance on the private startup harness's authenticated real browser."""
import json
import sqlite3
import time


def exercise(run, evaluate, wait, click, bidi, request, origin, out):
    def submit(text):
        run("fill", "textarea", text)
        wait("()=>!!document.querySelector('button[aria-label=\"Apply goal command\"]:not(:disabled)')")
        run("press", "Enter")

    def visible(value):
        wait("()=>document.querySelector('[aria-label=\"Chat goal\"] details p')?.textContent===" + json.dumps(value))

    def load_recent():
        run("click", ".kanto-sidebar button:has(>span.block)")
        wait("()=>!!document.querySelector('textarea')")

    def saved(chat):
        reply = request("/api/conversations/goal", {"chat_id": chat})
        assert reply["status"] == 200, reply
        return json.loads(reply["text"])

    def hold_save():
        return bidi("network.addIntercept", {"phases": ["beforeRequestSent"], "urlPatterns": [{"type": "string", "pattern": origin + "/api/conversations/goal/save"}]})["intercept"]

    def blocked():
        for _ in range(30):
            records = run("network", "list", "--filter-url", "/api/conversations/goal/save", "--limit", "512")["records"]
            pending = [r["request"] for r in records if r["isBlocked"]]
            if pending:
                return pending[-1]
            time.sleep(.1)
        raise AssertionError("real goal request did not reach the intercept")

    def release(intercept, request_id):
        bidi("network.removeIntercept", {"intercept": intercept})
        bidi("network.continueRequest", {"request": request_id})

    submit("/goal First durable goal — 界")
    visible("First durable goal — 界")
    run("click", '[aria-label="Chat goal"] summary')
    run("screenshot", str(out / "goal-created.png"))
    paths = list((out / "data").rglob("*.sqlite3"))
    assert len(paths) == 1, paths
    database = paths[0].resolve()
    assert database.is_relative_to(out.resolve())
    with sqlite3.connect(database) as db:
        chat, revision, value = db.execute("select chat_id,revision,value from chat_goals").fetchone()
        assert revision == 1 and value == "First durable goal — 界"
    submit("/goal Second durable goal")
    visible("Second durable goal")
    assert saved(chat)["revision"] == 2
    run("open", origin, "--observe", "network,console,errors")
    wait("()=>!!document.querySelector('textarea')&&!!document.querySelector('#kanto-appearance-policy')&&!document.querySelector('#kanto-appearance-policy').textContent.includes('prefers-color-scheme')")
    load_recent()
    visible("Second durable goal")
    submit("/goal")
    visible("Second durable goal")

    # Another authenticated client updates the observed revision. The real form
    # then sends its older revision and must expose the registered HTTP 409.
    reply = request("/api/conversations/goal/save", {"chat_id": chat, "expected_revision": 2, "value": "Other client goal"})
    assert reply["status"] == 200, reply
    submit("/goal Conflicting goal")
    wait("()=>document.querySelector('[aria-label=\"Chat goal\"] [role=alert]')?.textContent.includes('resource changed')")
    visible("Second durable goal")
    submit("/goal")
    visible("Other client goal")

    # This fixture's SQLite constraint forces real backend persistence failure;
    # no fake fetch success/error and no production fault-injection branch.
    with sqlite3.connect(database) as db:
        db.execute("create trigger fixture_goal_failure before update on chat_goals begin select raise(abort,'owned fixture denied'); end")
    try:
        submit("/goal Rejected write")
        wait("()=>document.querySelector('[aria-label=\"Chat goal\"] [role=alert]')?.textContent.includes('503')")
        visible("Other client goal")
        assert saved(chat)["value"] == "Other client goal"
    finally:
        with sqlite3.connect(database) as db:
            db.execute("drop trigger fixture_goal_failure")

    # A layout switch really remounts the goal reader while its command remains
    # pending; the request must survive and inference must remain gated.
    intercept = hold_save()
    submit("/goal Layout survived")
    pending = blocked()
    run("set", "viewport", "600", "800")
    wait("()=>!!document.querySelector('.mobile-shell')")
    assert evaluate("!!document.querySelector('button[aria-label=\"Wait for goal command\"]:disabled')")
    release(intercept, pending)
    visible("Layout survived")
    run("click", '[aria-label="Chat goal"] summary')
    run("screenshot", str(out / "goal-compact.png"))
    run("set", "viewport", "1200", "800")
    wait("()=>!!document.querySelector('.kanto-sidebar')")

    # A late successful mutation belongs to its source, never the new empty chat.
    intercept = hold_save()
    submit("/goal Settled on original chat")
    pending = blocked()
    run("click", ".kanto-sidebar nav button:first-child")
    release(intercept, pending)
    deadline = time.monotonic() + 15
    while saved(chat).get("value") != "Settled on original chat":
        assert time.monotonic() < deadline, "the late goal save never reached its original chat"
        time.sleep(0.2)
    assert evaluate("!document.querySelector('[aria-label=\"Chat goal\"] details')")
    load_recent()
    visible("Settled on original chat")
    with sqlite3.connect(database) as db:
        db.execute("create trigger fixture_goal_failure before update on chat_goals begin select raise(abort,'owned fixture denied'); end")
    try:
        intercept = hold_save()
        submit("/goal Late rejected write")
        pending = blocked()
        run("click", ".kanto-sidebar nav button:first-child")
        release(intercept, pending)
        for _ in range(30):
            records = run("network", "list", "--filter-url", "/api/conversations/goal/save", "--limit", "512")["records"]
            if any(r["request"] == pending and r.get("response", {}).get("status") == 503 for r in records):
                break
            time.sleep(.1)
        else:
            raise AssertionError("late real persistence failure was not observed")
        assert evaluate("!document.querySelector('[aria-label=\"Chat goal\"] [role=alert]')")
        assert saved(chat)["value"] == "Settled on original chat"
    finally:
        with sqlite3.connect(database) as db:
            db.execute("drop trigger fixture_goal_failure")
    load_recent()
    visible("Settled on original chat")
    submit("/goal --clear")
    wait("()=>document.querySelector('[aria-label=\"Chat goal\"] [role=status]')?.textContent.includes('No explicit goal')")
    assert saved(chat)["value"] is None
    run("screenshot", str(out / "goal-cleared.png"))
    run("open", origin, "--observe", "network,console,errors")
    wait("()=>!!document.querySelector('textarea')&&!!document.querySelector('#kanto-appearance-policy')&&!document.querySelector('#kanto-appearance-policy').textContent.includes('prefers-color-scheme')")
    load_recent()
    submit("/goal")
    wait("()=>document.querySelector('[aria-label=\"Chat goal\"] [role=status]')?.textContent.includes('No explicit goal')")
    with sqlite3.connect(database) as db:
        assert db.execute("select count(*) from agent_runs").fetchone()[0] == 0, "goal commands must not infer"
        evidence = {"goal": db.execute("select chat_id,revision,value from chat_goals").fetchall(), "runs": 0}
    (out / "goal-evidence.json").write_text(json.dumps(evidence, indent=2))
    run("screenshot", str(out / "goal-reloaded.png"))
    run("click", ".kanto-sidebar nav button:first-child")
    print("PASS: real authenticated browser goal create/read/set/clear/reload, conflict/recovery, failed persistence, pending-layout remount and stale success/error; zero inference runs.")
