"""Exercise the installed CLI and MCP surface in an isolated profile."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

signal.alarm(120)
binary = sys.argv[1]
fixture = str(Path(__file__).with_name("harness_fixture.py").resolve())


class Client:
    def __init__(self, env, *args):
        self.proc = subprocess.Popen([binary, *args], env=env, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, text=True)
        self.roots = []
        self.index = 0
        self.request("initialize", {"protocolVersion": "2025-11-25", "capabilities": {"roots": {}},
                                    "clientInfo": {"name": "fixture", "version": "1"}})
        self.send({"method": "notifications/initialized"})

    def send(self, frame):
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", **frame}) + "\n")
        self.proc.stdin.flush()

    def begin(self, method, params):
        self.index += 1
        self.send({"id": self.index, "method": method, "params": params})
        return self.index

    def receive(self):
        while True:
            frame = json.loads(self.proc.stdout.readline())
            if frame.get("method") == "roots/list":
                self.send({"id": frame["id"], "result": {"roots": self.roots}})
            elif "id" in frame:
                return frame

    def request(self, method, params):
        request = self.begin(method, params)
        frame = self.receive()
        assert frame["id"] == request, frame
        return frame["result"]

    def call(self, name, **args):
        result = self.request("tools/call", {"name": name, "arguments": args})
        return result.get("structuredContent", result)

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=5)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    project = root / "work tree"
    other = root / "another tree"
    alias = root / "alias"
    project.mkdir()
    other.mkdir()
    alias.symlink_to(project)
    env = dict(os.environ, HOME=tmp, CLAUDE_CONFIG_DIR=str(root / "config"),
               CHIMERA_STATE_DIR=str(root / "state"), CHIMERA_CODEX_BIN=fixture,
               CHIMERA_CLAUDE_BIN=fixture, CHIMERA_OPENCODE_BIN=fixture)
    env.pop("CHIMERA_PROJECT", None)
    text = "🌳世界e\u0301" * 1731
    bucket = root / "config/projects" / "".join(c if c.isascii() and c.isalnum() else "-" for c in str(alias))
    bucket.mkdir(parents=True)
    (bucket / "cl1.jsonl").write_text(json.dumps({"type": "user", "cwd": str(alias), "sessionId": "cl1",
                                                 "uuid": "m1", "message": {"content": text}}) + "\n")
    (bucket / "sessions-index.json").write_text(json.dumps({"originalPath": str(alias)}))
    c = Client(env)
    assert c.call("list_sessions", harness="claude")["isError"]
    c.roots = [{"uri": alias.as_uri()}, {"uri": other.as_uri()}]
    assert c.call("list_sessions", harness="claude")["isError"]
    c.roots = [{"uri": alias.as_uri()}]
    combined = c.call("list_sessions")
    assert {s["harness"] for s in combined["sessions"]} == {"claude", "codex", "opencode"}, combined
    archive = c.call("list_sessions", archived=True)
    assert {e["harness"] for e in archive["errors"]} == {"claude", "opencode"}
    first = c.call("list_sessions", harness="codex", limit=50, title="topic 57")
    assert not first["sessions"] and first["nextCursor"]
    last = c.call("list_sessions", harness="codex", limit=50, title="topic 57", cursor=first["nextCursor"])
    assert [s["id"] for s in last["sessions"]] == ["cod57"]
    for harness, session in [("claude", "cl1"), ("codex", "cod1"), ("opencode", "op1")]:
        args = dict(harness=harness, sessionId=session)
        chunks = []
        while True:
            row, = c.call("read_session", **args)["messages"]
            assert len(row["text"]) <= 3000 and row["messageRef"] == "m1"
            chunks.append(row["text"])
            if not row["truncated"]:
                break
            args.update(messageRef=row["messageRef"], offset=row["nextOffset"])
        assert "".join(chunks) == text
    c.roots = [{"uri": project.as_uri()}]
    assert c.call("list_sessions", harness="claude")["sessions"][0]["id"] == "cl1"
    c.roots = [{"uri": other.as_uri()}]
    assert c.call("list_sessions", harness="claude")["sessions"] == []
    assert c.call("read_session", harness="codex", sessionId="cod1")["isError"]
    c.close()

    (project / "opencode.json").write_text('{"mcp":{"servers":{"chimera":{"token":"private-value-for-redaction"}}}}')
    def doctor(settings):
        output = subprocess.check_output([binary, "doctor", "--json", "--project", project], env=settings)
        assert b"private-value-for-redaction" not in output
        return {row["harness"]: row for row in json.loads(output)["harnesses"]}
    rows = doctor(env)
    assert all(r["compatible"] for r in rows.values()), rows
    assert rows["codex"]["registered"] and rows["opencode"]["registered"] and not rows["claude"]["registered"]
    wrong = root / "wrong"
    wrong.write_text("#!/bin/sh\necho 1.0.0\n")
    wrong.chmod(0o700)
    rows = doctor(dict(env, CHIMERA_CLAUDE_BIN=str(root/"missing"), CHIMERA_OPENCODE_BIN=str(wrong)))
    assert not rows["claude"]["executableResponded"] and rows["opencode"]["compatible"] is False

    # A broken optional harness still yields explicitly partial discovery.
    c = Client(dict(env, CHIMERA_OPENCODE_BIN=str(root/"missing"), CHIMERA_PROJECT=str(other)),
               "--project", str(alias))
    partial = c.call("list_sessions")
    assert {e["harness"] for e in partial["errors"]} == {"opencode"}
    assert {s["harness"] for s in partial["sessions"]} == {"codex", "claude"}
    c.close()

    c = Client(env, "--project", str(project))
    def delegate(prompt):
        return c.call("delegate_task", harness="codex", prompt=prompt, timeoutSeconds=5)
    before = project / "delay-before-session"
    before.touch()
    result = delegate("before")
    assert result["status"] == "notStarted" and result["reason"] == "timedOut", result
    before.unlink()
    after = project / "delay-after-session"
    after.touch()
    result = delegate("after")
    assert result["status"] == "completionUnknown" and result["sessionId"] == "cod1", result
    after.unlink()
    assert delegate("after")["operationId"] == result["operationId"]
    assert delegate("success")["text"] == "done"
    after.touch()
    pending = c.begin("tools/call", {"name":"delegate_task","arguments":{"harness":"codex","prompt":"cancel"}})
    turns = project / "paid-turns"
    deadline = time.monotonic() + 5
    while len(turns.read_text().splitlines()) < 3 and time.monotonic() < deadline:
        time.sleep(0.02)
    assert delegate("busy")["reason"] == "busy"
    c.send({"method":"notifications/cancelled","params":{"requestId":pending,"reason":"fixture"}})
    c.close()
    c = Client(env, "--project", str(project))
    assert delegate("cancel")["sessionId"] == "cod1"
    assert delegate("success")["status"] == "completed"
    assert len(turns.read_text().splitlines()) == 3
    c.close()
