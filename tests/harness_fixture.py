#!/usr/bin/env python3
"""Offline fixtures for the native protocols used by Chimera."""
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys
import time
from urllib.parse import parse_qs, urlsplit

args = sys.argv[1:]
cwd = os.getcwd()
recorded = str(Path(cwd).parent / "alias")
text = "🌳世界e\u0301" * 1731


def send(frame):
    print(json.dumps(frame), flush=True)


if args == ["--version"]:
    print("2.1.3 private-value-for-redaction")
elif args == ["--help"]:
    print("--restricted")
elif args[:2] == ["app-server", "generate-json-schema"]:
    (Path(args[-1]) / "ClientRequest.json").write_text('{"const":"thread/items/list"}')
elif args == ["mcp", "list", "--json"]:
    send([{"name": "chimera", "token": "private-value-for-redaction"}])
elif args[0] == "serve":
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            url = urlsplit(self.path)
            paths = {
                "/api/info": {"version": "2.1.3"},
                "/api/session": {"data": [{"id": "op1", "location": {"directory": recorded},
                                           "title": "OpenCode fixture", "time": {"updated": 8000000}}]},
                "/api/session/op1": {"data": {"location": {"directory": recorded}}},
                "/api/session/op1/message": {"data": [{"id": "m1", "type": "user", "text": text}]},
            }
            if url.path == "/api/session":
                assert Path(parse_qs(url.query)["directory"][0]).resolve() == Path(cwd)
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps(paths[url.path]).encode())
    HTTPServer(("127.0.0.1", int(args[-1])), Handler).serve_forever()
elif args[0] == "app-server":
    for line in sys.stdin:
        frame = json.loads(line)
        method = frame["method"]
        if "id" not in frame:
            continue
        params = frame["params"]
        if method == "thread/list":
            assert Path(params["cwd"]).resolve() == Path(cwd)
            start = int(params.get("cursor") or 0)
            end = min(start + params["limit"], 58)
            result = {"data": [{"id": f"cod{i}", "cwd": recorded, "updatedAt": 5000 - i,
                                "name": f"topic {i}"} for i in range(start, end)],
                      "nextCursor": str(end) if end < 58 else None}
            if params["cwd"] != recorded:
                result = {"data": [], "nextCursor": None}
        elif method == "thread/read":
            result = {"thread": {"cwd": recorded}}
        elif method == "thread/items/list":
            result = {"data": [{"item": {"id": "m1", "type": "agentMessage", "text": text}}]}
        elif method == "thread/start":
            if Path("delay-before-session").exists():
                time.sleep(20)
            result = {"thread": {"id": "cod1", "cwd": cwd}, "approvalPolicy": "never",
                      "sandbox": {"type": "readOnly", "networkAccess": False}}
        elif method == "turn/start":
            with open("paid-turns", "a") as file:
                file.write("turn\n")
            if Path("delay-after-session").exists():
                time.sleep(20)
            time.sleep(0.1)
            result = {"turn": {"id": "t1"}}
            for event, extra in [("item/completed", {"item": {"type": "agentMessage","text": "done"}}),
                                 ("turn/completed", {"turn": {"id": "t1","status": "completed"}})]:
                send({"method": event, "params": {"threadId": "cod1", "turnId": "t1", **extra}})
        else:
            result = {}
        send({"id": frame["id"], "result": result})
