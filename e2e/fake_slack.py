"""Fake Slack Web API for kuvert's end-to-end test (imported by e2e/fakes.py).

Serves `/api/<method>` the way Slack documents it for a user token: `auth.test`,
`conversations.list`, `conversations.history`, `conversations.replies`, `users.info`,
`search.messages`, `chat.postMessage` and `reactions.add`. Everything is fictional (Example Co,
`U0EXAMPLE1` is the token's user). Text is stored as Slack stores it (`&`, `<`, `>` escaped).

The test drives it through `/_control/<verb>` (JSON body): `post` (someone writes), `next` (the
next call of a method times out after posting, or without posting), `revoke` (a token stops
working). `GET /_control/state` returns the messages, the reactions and every call.
"""
from __future__ import annotations

import json
import threading
import time
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from urllib.parse import parse_qs, urlparse

TEAM = {"team_id": "T0EXAMPLE1", "team": "Example Co", "url": "https://example-co.slack.com/"}
USERS = {
    "U0EXAMPLE1": {"name": "me", "display": "自分"},
    "U0EXAMPLE2": {"name": "mika", "display": "mika"},
    "U0EXAMPLE3": {"name": "taro", "display": "taro"},
}
TOKENS = {"xoxp-e2e-me": "U0EXAMPLE1", "xoxp-e2e-me-again": "U0EXAMPLE1", "xoxp-e2e-other": "U0EXAMPLE3"}
CHANNELS = {
    "D0EXAMPLE1": {"id": "D0EXAMPLE1", "is_im": True, "user": "U0EXAMPLE2"},
    "C0EXAMPLE1": {"id": "C0EXAMPLE1", "name": "general", "is_channel": True, "is_member": True},
}
# What kuvert may call. Anything else (conversations.mark, chat.delete, …) is a failed check.
ALLOWED = {"auth.test", "conversations.list", "conversations.history", "conversations.replies",
           "users.info", "search.messages", "chat.postMessage", "reactions.add", "chat.getPermalink"}


def escape(text: str) -> str:
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


class State:
    def __init__(self, out: Path):
        self.out = out
        self.lock = threading.Lock()
        self.messages: dict[str, list[dict]] = {c: [] for c in CHANNELS}
        self.revoked: set[str] = set()
        self.next: dict[str, str] = {}
        self.calls: list[dict] = []
        self.seq = 0

    def ts(self) -> str:
        self.seq += 1
        return f"{int(time.time())}.{self.seq:06d}"

    def add(self, channel: str, user: str, text: str, thread_ts: str | None) -> dict:
        m = {"type": "message", "user": user, "text": text, "ts": self.ts()}
        if thread_ts:
            m["thread_ts"] = thread_ts
            parent = next((x for x in self.messages[channel] if x["ts"] == thread_ts), None)
            if parent is not None:
                parent["thread_ts"] = thread_ts
                parent["reply_count"] = parent.get("reply_count", 0) + 1
                parent["latest_reply"] = m["ts"]
        self.messages[channel].append(m)
        return m


def handler(state: State):
    class Slack(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def reply(self, status: int, body: dict) -> None:
            data = json.dumps(body, ensure_ascii=False).encode()
            try:
                self.send_response(status)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            except OSError:
                pass  # the client gave up (a timeout)

        def args(self) -> dict:
            url = urlparse(self.path)
            args = {k: v[0] for k, v in parse_qs(url.query).items()}
            length = int(self.headers.get("content-length") or 0)
            body = self.rfile.read(length).decode() if length else ""
            if self.headers.get("content-type", "").startswith("application/json"):
                args.update(json.loads(body or "{}"))
            else:
                args.update({k: v[0] for k, v in parse_qs(body).items()})
            return args

        def do_GET(self):
            self.route()

        def do_POST(self):
            self.route()

        def route(self):
            url = urlparse(self.path)
            args = self.args()
            if url.path.startswith("/_control/"):
                return self.control(url.path.removeprefix("/_control/"), args)
            if not url.path.startswith("/api/"):
                return self.reply(404, {"ok": False})  # not the Web API (a port probe)
            method = url.path.removeprefix("/api/")
            token = (self.headers.get("authorization") or "").removeprefix("Bearer ")
            with state.lock:
                state.calls.append({"method": method, "args": args, "at": time.time()})
            if token in state.revoked or token not in TOKENS:
                return self.reply(200, {"ok": False, "error": "token_revoked" if token in state.revoked
                                        else "invalid_auth"})
            me = TOKENS[token]
            fn = getattr(self, "m_" + method.replace(".", "_"), None)
            if fn is None:
                return self.reply(200, {"ok": False, "error": "unknown_method"})
            fn(me, args)

        # ---- control

        def control(self, verb: str, args: dict):
            with state.lock:
                if verb == "post":
                    # As Slack stores it: the test writes mentions as `<@U…>` and escapes `&<>` itself.
                    m = state.add(args["channel"], args["user"], args["text"], args.get("thread_ts"))
                    return self.reply(200, {"ok": True, "ts": m["ts"]})
                if verb == "next":
                    state.next[args["method"]] = args["mode"]
                    return self.reply(200, {"ok": True})
                if verb == "revoke":
                    state.revoked.add(args["token"])
                    return self.reply(200, {"ok": True})
                if verb == "state":
                    return self.reply(200, {"messages": state.messages, "calls": state.calls})
            self.reply(404, {"ok": False})

        # ---- methods

        def m_auth_test(self, me, args):
            self.reply(200, {"ok": True, "user": USERS[me]["name"], "user_id": me, **TEAM})

        def m_users_info(self, me, args):
            u = USERS.get(args.get("user", ""))
            if u is None:
                return self.reply(200, {"ok": False, "error": "user_not_found"})
            self.reply(200, {"ok": True, "user": {
                "id": args["user"], "name": u["name"], "real_name": u["display"], "is_bot": False,
                "profile": {"real_name": u["display"], "display_name": u["display"]}}})

        def m_conversations_list(self, me, args):
            types = args.get("types", "").split(",")
            out = [c for c in CHANNELS.values()
                   if ("im" in types and c.get("is_im")) or ("public_channel" in types and c.get("is_channel"))]
            self.reply(200, {"ok": True, "channels": out, "response_metadata": {"next_cursor": ""}})

        def m_conversations_history(self, me, args):
            channel = args.get("channel")
            if channel not in CHANNELS:
                return self.reply(200, {"ok": False, "error": "channel_not_found"})
            oldest = float(args.get("oldest") or 0)
            with state.lock:
                top = [m for m in state.messages[channel]
                       if float(m["ts"]) > oldest and m.get("thread_ts", m["ts"]) == m["ts"]]
            top.sort(key=lambda m: float(m["ts"]), reverse=True)
            self.reply(200, {"ok": True, "messages": top, "has_more": False,
                             "response_metadata": {"next_cursor": ""}})

        def m_conversations_replies(self, me, args):
            channel, parent = args.get("channel"), args.get("ts")
            if channel not in CHANNELS:
                return self.reply(200, {"ok": False, "error": "channel_not_found"})
            oldest = float(args.get("oldest") or 0)
            with state.lock:
                thread = [m for m in state.messages[channel]
                          if m["ts"] == parent or m.get("thread_ts") == parent]
            if not any(m["ts"] == parent for m in thread):
                return self.reply(200, {"ok": False, "error": "thread_not_found"})
            thread.sort(key=lambda m: float(m["ts"]))
            out = [thread[0]] + [m for m in thread[1:] if float(m["ts"]) > oldest]
            self.reply(200, {"ok": True, "messages": out, "has_more": False,
                             "response_metadata": {"next_cursor": ""}})

        def m_search_messages(self, me, args):
            query = args.get("query", "")
            mine_threads = query.startswith("from:")
            matches = []
            with state.lock:
                for cid, msgs in state.messages.items():
                    c = CHANNELS[cid]
                    for m in msgs:
                        if mine_threads:
                            hit = m["user"] == me and "thread_ts" in m
                        else:
                            hit = f"<@{me}>" in m["text"] or "to:me" in query and c.get("is_im")
                        if not hit:
                            continue
                        link = f"{TEAM['url']}archives/{cid}/p{m['ts'].replace('.', '')}"
                        if m.get("thread_ts") and m["thread_ts"] != m["ts"]:
                            link += f"?thread_ts={m['thread_ts']}&cid={cid}"
                        matches.append({"channel": {"id": cid, "name": c.get("name", c.get("user", "")),
                                                    "is_channel": bool(c.get("is_channel")),
                                                    "is_im": bool(c.get("is_im")), "is_mpim": False,
                                                    "is_group": False, "is_private": False},
                                        "user": m["user"], "ts": m["ts"], "text": m["text"],
                                        "permalink": link})
            matches.sort(key=lambda m: float(m["ts"]), reverse=True)
            self.reply(200, {"ok": True, "query": query, "messages": {
                "total": len(matches), "matches": matches,
                "paging": {"count": 100, "total": len(matches), "page": 1, "pages": 1 if matches else 0}}})

        def m_chat_postMessage(self, me, args):
            channel = args.get("channel")
            if channel not in CHANNELS:
                return self.reply(200, {"ok": False, "error": "channel_not_found"})
            with state.lock:
                mode = state.next.pop("chat.postMessage", "ok")
                if mode != "timeout_lost":
                    m = state.add(channel, me, escape(args.get("text", "")), args.get("thread_ts"))
            if mode.startswith("timeout"):
                time.sleep(float(args.get("_sleep", 0)) or 6)
                return self.reply(200, {"ok": True, "channel": channel, "ts": "late"})
            self.reply(200, {"ok": True, "channel": channel, "ts": m["ts"], "message": m})

        def m_reactions_add(self, me, args):
            channel, ts, name = args.get("channel"), args.get("timestamp"), args.get("name")
            with state.lock:
                m = next((x for x in state.messages.get(channel, []) if x["ts"] == ts), None)
                if m is None:
                    return self.reply(200, {"ok": False, "error": "message_not_found"})
                r = next((x for x in m.setdefault("reactions", []) if x["name"] == name), None)
                if r and me in r["users"]:
                    return self.reply(200, {"ok": False, "error": "already_reacted"})
                if r is None:
                    r = {"name": name, "users": [], "count": 0}
                    m["reactions"].append(r)
                r["users"].append(me)
                r["count"] += 1
            self.reply(200, {"ok": True})

    return Slack
