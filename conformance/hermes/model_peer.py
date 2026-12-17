"""Scripted OpenAI-compatible model for the Hermes conformance run.

Hermes talks to it as a `custom` provider. The reply depends on markers in the latest user
message, so every scenario produces the same wait every time, with no real LLM and no cost:

    KUVERT_APPROVE:<dir>   -> a `terminal` call `rm -r -- <dir>` (a dangerous command: approval)
    KUVERT_CLARIFY         -> a `clarify` call with one single-select question
    KUVERT_ERROR           -> HTTP 400 from the provider (the turn fails)
    KUVERT_SLOW            -> waits up to 60 s before answering (time to interrupt the turn)
    anything else          -> a plain reply "KUVERT_ACK <text>"

After a tool result the model ends the turn with "KUVERT_DONE <tool result excerpt>".

Usage: python model_peer.py PORT_FILE REQUEST_LOG
Writes the chosen port to PORT_FILE and appends every request body to REQUEST_LOG (JSONL).
"""
from __future__ import annotations

import json
import shlex
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODEL_ID = "kuvert-scripted"


def _text(content) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return " ".join(p.get("text", "") for p in content if isinstance(p, dict))
    return ""


def plan(messages: list[dict]) -> tuple[dict, str, int]:
    """(assistant message, finish_reason, http_status) for this conversation."""
    if messages and messages[-1].get("role") == "tool":
        excerpt = _text(messages[-1].get("content"))[:300]
        return {"role": "assistant", "content": f"KUVERT_DONE {excerpt}"}, "stop", 200
    last_user = next((_text(m.get("content")) for m in reversed(messages) if m.get("role") == "user"), "")
    if "KUVERT_ERROR" in last_user:
        return {"error": {"message": "kuvert scripted provider failure", "type": "invalid_request_error",
                          "code": "kuvert_scripted"}}, "", 400
    if "KUVERT_SLOW" in last_user:
        time.sleep(60)
    for word in last_user.split():
        if word.startswith("KUVERT_APPROVE:"):
            target = word.split(":", 1)[1]
            return _tool_call("terminal", {"command": "rm -r -- " + shlex.quote(target)}), "tool_calls", 200
    if "KUVERT_CLARIFY" in last_user:
        questions = [{"question": "Which deploy target should I use?", "choices": ["staging", "production"]}]
        return _tool_call("clarify", {"questions": questions}), "tool_calls", 200
    return {"role": "assistant", "content": f"KUVERT_ACK {last_user[:200]}"}, "stop", 200


def _tool_call(name: str, arguments: dict) -> dict:
    return {"role": "assistant", "content": None, "tool_calls": [{
        "id": f"call-{name}-{int(time.time() * 1000)}", "type": "function",
        "function": {"name": name, "arguments": json.dumps(arguments)}}]}


class Peer(BaseHTTPRequestHandler):
    log_lock = threading.Lock()

    def log_message(self, *args):
        pass

    def _json(self, status: int, body: dict) -> None:
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self._json(200, {"object": "list", "data": [{"id": MODEL_ID, "object": "model"}]})

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        with self.log_lock, open(self.server.request_log, "a") as log:
            log.write(json.dumps({"path": self.path, "at": time.time(), "body": request}) + "\n")
        messages = request.get("messages") or []
        message, finish, status = plan(messages)
        if status != 200:
            self._json(status, message)
            return
        base = {"id": "kuvert-scripted", "model": MODEL_ID, "created": int(time.time())}
        if not request.get("stream"):
            self._json(200, {**base, "object": "chat.completion",
                             "choices": [{"index": 0, "message": message, "finish_reason": finish}],
                             "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}})
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if message.get("tool_calls"):
            message["tool_calls"][0]["index"] = 0
        for delta, reason in [(message, None), ({}, finish)]:
            chunk = {**base, "object": "chat.completion.chunk",
                     "choices": [{"index": 0, "delta": delta, "finish_reason": reason}]}
            self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
            self.wfile.flush()
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()


def main() -> None:
    port_file, request_log = sys.argv[1], sys.argv[2]
    server = ThreadingHTTPServer(("127.0.0.1", 0), Peer)
    server.request_log = request_log
    with open(port_file, "w") as f:
        f.write(str(server.server_port))
    server.serve_forever()


if __name__ == "__main__":
    main()
