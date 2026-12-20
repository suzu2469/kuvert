#!/usr/bin/env python3
"""Fake Claude, fake Linear and fake Slack servers for kuvert's end-to-end test and GUI check.

No real API is called. Both bind to 127.0.0.1 and log every request as JSONL.

Fake Claude (`POST /v1/messages`, `GET /v1/models`) answers kuvert's proposal request from the
offered actions in its JSON schema: allow for an approval, the last choice of every question for a
clarify, mark_done (with a comment draft and a state) for a Linear item, otherwise the first
action. The issue LUM-44, and any request containing `[fail]` (a correction, say), gets HTTP 500
(kuvert shows 作れなかった).

Fake Linear (`POST /graphql`) serves the notifications in a JSON file (the GraphQL node shape),
filtered by the `updatedAt > …` cursor, and records whether any request was not a query.

Fake Slack (`/api/<method>`, e2e/fake_slack.py) keeps fictional conversations the test writes to
through `/_control/…`, and records every call.

Usage: python e2e/fakes.py --out DIR [--notifications FILE]
Writes DIR/claude.port, DIR/linear.port and DIR/slack.port, and DIR/claude-requests.jsonl,
DIR/linear-requests.jsonl.
"""
from __future__ import annotations

import argparse
import json
import re
import threading
from datetime import datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import fake_slack

MODELS = [
    {"type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "created_at": "2026-11-20T00:00:00Z"},
    {"type": "model", "id": "claude-sonnet-5", "display_name": "Claude Sonnet 5", "created_at": "2026-09-01T00:00:00Z"},
    {"type": "model", "id": "claude-haiku-5", "display_name": "Claude Haiku 5", "created_at": "2026-08-01T00:00:00Z"},
]

LOCK = threading.Lock()


def log(path: Path, row: dict) -> None:
    with LOCK, path.open("a", encoding="utf-8") as f:
        f.write(json.dumps(row, ensure_ascii=False) + "\n")


def proposal_for(body: dict) -> dict | None:
    """kuvert's request → the JSON text Claude would put in its reply (None = fail)."""
    text = "".join(m.get("content", "") if isinstance(m.get("content"), str) else ""
                   for m in body.get("messages", []))
    if "[fail]" in text or "LUM-44" in text:
        return None
    schema = body.get("output_config", {}).get("format", {}).get("schema", {})
    offered = schema.get("properties", {}).get("action", {}).get("enum", [])
    linear = "source: Linear" in text
    if "allow" in offered:
        return {"action": "allow", "rationale": "承認を推奨。作業ディレクトリの中の削除で、頼んだ作業の続きです。"}
    if "answer" in offered:
        answers = []
        for line in text.splitlines():
            m = re.match(r"\s*(\d+)\. .*\(choices: (.*)\)$", line)
            if m:
                choices = [c.strip() for c in m.group(2).split("|")]
                answers.append({"question": int(m.group(1)), "choice": choices[-1]})
        return {"action": "answer", "answers": answers, "rationale": "回答を推奨。本番へ出す作業の続きです。"}
    if linear and "mark_done" in offered:
        return {"action": "mark_done", "rationale": "完了を推奨。修正は入っていて、確認を頼まれているだけです。",
                "linear_comment": "修正は入っています。旧形式のパレットでも確認しました。",
                "linear_state": "In Review"}
    if "send_instruction" in offered:
        return {"action": "send_instruction", "instruction": "テストを足して、もう一度実行してください。",
                "rationale": "次の指示を推奨。"}
    if "source: Slack" in text and "react" in offered and "[react]" in text:
        return {"action": "react", "reaction": "eyes", "rationale": "見ますを推奨。"}
    if "send_reply" in offered:
        return {"action": "send_reply", "reply": "確認しました。ありがとうございます。", "rationale": "返信を推奨。"}
    return {"action": offered[0] if offered else "mark_done", "rationale": "おすすめです。"}


class Claude(BaseHTTPRequestHandler):
    out: Path

    def log_message(self, *args):
        pass

    def reply(self, status: int, body: dict) -> None:
        data = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        log(self.out / "claude-requests.jsonl", {"method": "GET", "path": self.path})
        if self.path.startswith("/v1/models"):
            self.reply(200, {"data": MODELS, "has_more": False, "first_id": MODELS[0]["id"], "last_id": MODELS[-1]["id"]})
        else:
            self.reply(404, {"type": "error", "error": {"type": "not_found_error", "message": "no"}})

    def do_POST(self):
        length = int(self.headers.get("content-length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        log(self.out / "claude-requests.jsonl", {"method": "POST", "path": self.path, "body": body})
        answer = proposal_for(body)
        if answer is None:
            self.reply(500, {"type": "error", "error": {"type": "api_error", "message": "fake failure"}})
            return
        self.reply(200, {
            "id": "msg_fake", "type": "message", "role": "assistant", "model": body.get("model"),
            "content": [{"type": "text", "text": json.dumps(answer, ensure_ascii=False)}],
            "stop_reason": "end_turn", "stop_sequence": None,
            "usage": {"input_tokens": 10, "output_tokens": 10},
        })


def parse_time(s: str) -> datetime:
    return datetime.fromisoformat(s.replace("Z", "+00:00"))


class Linear(BaseHTTPRequestHandler):
    out: Path
    notifications: Path | None

    def log_message(self, *args):
        pass

    def do_POST(self):
        length = int(self.headers.get("content-length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        query = body.get("query", "")
        is_query = query.lstrip().startswith("query ") and "mutation" not in query
        log(self.out / "linear-requests.jsonl", {"operationName": body.get("operationName"),
                                                 "is_query": is_query, "variables": body.get("variables")})
        nodes = []
        if self.notifications and self.notifications.exists():
            nodes = json.loads(self.notifications.read_text(encoding="utf-8"))
        gt = (((body.get("variables") or {}).get("filter") or {}).get("updatedAt") or {}).get("gt")
        if gt:
            nodes = [n for n in nodes if parse_time(n["updatedAt"]) > parse_time(gt)]
        nodes.sort(key=lambda n: n["updatedAt"], reverse=True)
        data = json.dumps({"data": {"notifications": {"nodes": nodes,
                                                      "pageInfo": {"hasNextPage": False, "endCursor": None}}}}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def serve(handler, out: Path, name: str, port: int, **attrs) -> ThreadingHTTPServer:
    cls = type(handler.__name__, (handler,), {"out": out, **attrs})
    server = ThreadingHTTPServer(("127.0.0.1", port), cls)
    (out / f"{name}.port").write_text(str(server.server_address[1]))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--notifications")
    ap.add_argument("--claude-port", type=int, default=0)
    ap.add_argument("--linear-port", type=int, default=0)
    args = ap.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    serve(Claude, out, "claude", args.claude_port)
    serve(Linear, out, "linear", args.linear_port,
          notifications=Path(args.notifications) if args.notifications else None)
    slack = ThreadingHTTPServer(("127.0.0.1", 0), fake_slack.handler(fake_slack.State(out)))
    (out / "slack.port").write_text(str(slack.server_address[1]))
    threading.Thread(target=slack.serve_forever, daemon=True).start()
    threading.Event().wait()


if __name__ == "__main__":
    main()
