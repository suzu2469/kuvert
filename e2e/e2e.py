#!/usr/bin/env python3
"""kuvert's end-to-end test: the headless runtime against a real, sandboxed Hermes, a fake Claude,
a fake Linear and a fake Slack. No real LLM or API is called.

Hermes runs exactly as in the conformance harness (conformance/hermes/run.py: its own HERMES_HOME
and HOME, `hermes --cli chat` in tmux, a scripted loopback model). Its outbound webhooks go to two
listeners: the conformance probe (to observe what Hermes did) and `kuvert-headless` (the system
under test), which answers through the gateway.

Checks (the brief's bar 2):
  1. an approval wait is ingested, a proposal is stored, accepting it (once) delivers exactly one
     reply and Hermes proceeds;
  2. a clarify question gets an answer delivered;
  3. a wait answered in the terminal is resolved and never answered by kuvert;
  4. a Linear notification becomes an item with a proposal, and Linear receives only queries;
  5. restarting on the same SQLite file restores the queue, with no duplicate items and no second
     reply;
  6. with the webhook port held by another program, reconcile and replies still reach Hermes, and
     the port is taken once it is free;
  7. Slack: a DM and a mention come in; a thread reply and a reaction are delivered once; a send
     that timed out but landed is found by the check and not resent; one that never landed is sent
     once more; a revoked token sets 再認証が必要; another user's token is refused on reconnect;
  8. a second kuvert on the same data directory exits with kuvert はもう起動しています, and the
     first keeps working.

Usage (CI): python3 e2e/e2e.py --hermes-checkout hermes-agent --out "$RUNNER_TEMP/e2e"
Writes OUT/summary.json and OUT/summary.md; exits 1 when a check fails.
"""
from __future__ import annotations

import argparse
import json
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
sys.path.insert(0, str(REPO / "conformance" / "hermes"))

import run as harness  # noqa: E402  (conformance/hermes/run.py)

EVENTS = ["on_session_prompt", "on_session_prompt_settled", "on_session_end", "post_llm_call",
          "api_request_error"]


class Kuvert:
    """One `kuvert-headless` process: JSON lines in, JSON lines out."""

    def __init__(self, binary: Path, env: dict, port: int, hermes: Path, log: Path):
        self.proc = subprocess.Popen(
            [str(binary), "--hermes", str(hermes), "--webhook-port", str(port)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(log, "a"), text=True, env=env)
        secrets = {"anthropic": "e2e-dummy-anthropic", "linear": "e2e-dummy-linear",
                   "hermes_webhook_secret": harness.WEBHOOK_SECRET_VALUE}
        self.proc.stdin.write(json.dumps(secrets) + "\n")
        self.proc.stdin.flush()
        ready = json.loads(self.proc.stdout.readline())
        if not ready.get("ok"):
            raise harness.Failed(f"kuvert-headless did not start: {ready}")

    def send(self, line: str) -> dict:
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()
        reply = json.loads(self.proc.stdout.readline())
        return reply

    def snapshot(self) -> dict:
        return self.send("snapshot")["result"]

    def wait(self, timeout: float, what: str, test):
        deadline = time.monotonic() + timeout
        snap = None
        while time.monotonic() < deadline:
            snap = self.snapshot()
            got = test(snap)
            if got:
                return got
            time.sleep(0.3)
        raise harness.Failed(f"kuvert: timed out waiting for {what}; last snapshot: {json.dumps(snap)[:3000]}")

    def quit(self):
        try:
            self.proc.stdin.write("quit\n")
            self.proc.stdin.flush()
            self.proc.wait(20)
        except Exception:
            self.proc.kill()


def item(snap: dict, item_id: str):
    return next((i for i in snap["queue"] if i["id"] == item_id), None)


def entry_for(snap: dict, item_id: str):
    return [e for e in snap["log"] if e["item"] == item_id]


class E2E(harness.Run):
    def __init__(self, args):
        super().__init__(args)
        self.kuvert_port = harness.free_port()
        self.kuvert_bin = Path(args.kuvert).resolve()
        self.data = self.out / "kuvert-data"
        self.fakes_dir = self.out / "fakes"
        self.kuvert = None

    def write_config(self, extra_gateway=""):
        super().write_config(extra_gateway)
        config = self.home / "config.yaml"
        text = config.read_text()
        hook = (f"    - name: kuvert-app\n      url: http://127.0.0.1:{self.kuvert_port}/hermes/events\n"
                f"      events: [{', '.join(EVENTS)}]\n      secret_env: KUVERT_HERMES_SECRET\n      timeout: 5\n")
        config.write_text(text.replace("hooks:\n  outbound:\n", "hooks:\n  outbound:\n" + hook, 1))

    def start_fakes(self):
        self.procs["fakes"] = subprocess.Popen(
            [sys.executable, str(HERE / "fakes.py"), "--out", str(self.fakes_dir),
             "--notifications", str(HERE / "linear-notifications.json")],
            stdout=open(self.out / "fakes.log", "w"), stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 10
        while not all((self.fakes_dir / f"{n}.port").exists() for n in ("claude", "linear", "slack")):
            if time.monotonic() > deadline:
                raise harness.Failed("fake servers did not start")
            time.sleep(0.1)

    def kuvert_env(self) -> dict:
        env = dict(self.env)
        env.update({
            "KUVERT_DATA_DIR": str(self.data),
            "KUVERT_CLAUDE_BASE_URL": f"http://127.0.0.1:{(self.fakes_dir / 'claude.port').read_text()}",
            "KUVERT_LINEAR_ENDPOINT": f"http://127.0.0.1:{(self.fakes_dir / 'linear.port').read_text()}/graphql",
            "KUVERT_SLACK_ENDPOINT": f"http://127.0.0.1:{(self.fakes_dir / 'slack.port').read_text()}/api",
            "KUVERT_SLACK_TIMEOUT_MS": "3000",
            "KUVERT_SLACK_CHECK_AFTER_MS": "2000",
        })
        return env

    def start_kuvert(self, wait_port=True):
        self.kuvert = Kuvert(self.kuvert_bin, self.kuvert_env(), self.kuvert_port, self.hermes, self.out / "kuvert.log")
        deadline = time.monotonic() + 30
        while wait_port and not harness.port_open(self.kuvert_port):
            if time.monotonic() > deadline:
                raise harness.Failed("kuvert's webhook receiver did not open")
            time.sleep(0.1)

    def teardown(self):
        if self.kuvert:
            self.kuvert.quit()
        super().teardown()


def linear_requests(run):
    path = run.fakes_dir / "linear-requests.jsonl"
    return [json.loads(l) for l in path.read_text().splitlines() if l.strip()] if path.exists() else []


def slack(run, verb: str, **body) -> dict:
    """The fake Slack's control endpoint (someone writes, the next call times out, a token dies)."""
    port = (run.fakes_dir / "slack.port").read_text()
    data = json.dumps(body).encode() if body else None
    req = urllib.request.Request(f"http://127.0.0.1:{port}/_control/{verb}", data=data,
                                 headers={"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.loads(r.read())


def slack_escape(text: str) -> str:
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def slack_scenario(run: E2E, s: harness.Scenario, k: Kuvert, grace: int):
    settled = lambda item_id: lambda sn: ((es := entry_for(sn, item_id))  # noqa: E731
                                          and es[0]["reflection"] not in ("not_reflected", "unconfirmed")
                                          and es[0])
    dm = slack(run, "post", channel="D0EXAMPLE1", user="U0EXAMPLE2", text="デプロイの件、確認お願いします")["ts"]
    mention = slack(run, "post", channel="C0EXAMPLE1", user="U0EXAMPLE3",
                    text="<@U0EXAMPLE1> レビューお願いします &amp; 急ぎ")["ts"]
    dm_id, m_id = f"sl-D0EXAMPLE1-{dm}", f"sl-C0EXAMPLE1-{mention}-{mention}"
    k.send("slack-token xoxp-e2e-me")
    sn = k.wait(60, "the DM and the mention as items", lambda sn: item(sn, dm_id) and item(sn, m_id) and sn)
    d, m = item(sn, dm_id), item(sn, m_id)
    s.check("7: the DM is one item named after the partner", d["slack"]["label"] == "mika"
            and [x["from"] for x in d["messages"]] == ["mika"], d)
    s.check("7: the mention is an item in its thread, its text made readable",
            m["slack"]["label"] == "#general" and m["slack"]["thread_ts"] == mention
            and m["messages"][0]["text"] == "@自分 レビューお願いします & 急ぎ", m)
    s.check("7: the token's owner is remembered", (sn["slack_account"] or {}).get("user") == "U0EXAMPLE1",
            sn["slack_account"])

    # A thread reply from the proposal, delivered once.
    k.wait(60, "the mention's proposal", lambda sn: (i := item(sn, m_id)) and i["proposal"] and i)
    k.send(f"accept {m_id}")
    k.send("confirm")
    e = k.wait(grace + 30, "the thread reply recorded", settled(m_id))
    st = slack(run, "state")
    mine = [x for x in st["messages"]["C0EXAMPLE1"] if x["user"] == "U0EXAMPLE1"]
    s.check("7: the thread reply is delivered (届いた)", e["reflection"] == "reflected", e)
    s.check("7: exactly one reply, in the mention's thread", len(mine) == 1 and mine[0].get("thread_ts") == mention, mine)

    # A reaction picked by hand, delivered once on the newest message.
    k.send(f"react {dm_id} eyes")
    r = k.send(f"choose {dm_id} react")
    k.send("confirm")
    e = k.wait(grace + 30, "the reaction recorded", settled(dm_id))
    st = slack(run, "state")
    target = next(x for x in st["messages"]["D0EXAMPLE1"] if x["ts"] == dm)
    s.check("7: the reaction is delivered (届いた)", r["ok"] and e["reflection"] == "reflected", [r, e])
    s.check("7: one 👀 by me on the DM message", target.get("reactions") == [
        {"name": "eyes", "users": ["U0EXAMPLE1"], "count": 1}], target)

    def reply_with_timeout(mode: str, text: str):
        ts = slack(run, "post", channel="D0EXAMPLE1", user="U0EXAMPLE2", text=f"次の件 {mode}")["ts"]
        item_id = f"sl-D0EXAMPLE1-{ts}"
        k.send("poll-slack")
        k.wait(30, f"the DM {mode}", lambda sn: item(sn, item_id))
        slack(run, "next", method="chat.postMessage", mode=mode)
        k.send(f"draft {item_id} {text}")
        k.send(f"choose {item_id} send_reply")
        k.send("confirm")
        e = k.wait(grace + 60, f"the reply after {mode}", settled(item_id))
        st = slack(run, "state")
        posts = [x for x in st["messages"]["D0EXAMPLE1"] if x["user"] == "U0EXAMPLE1" and x["text"] == slack_escape(text)]
        calls = [c for c in st["calls"] if c["method"] == "chat.postMessage" and c["args"].get("text") == text]
        return e, posts, calls

    e, posts, calls = reply_with_timeout("timeout_lands", "了解です <15 時> & 資料も")
    s.check("7: a send that timed out but landed is found by the check (届いた)", e["reflection"] == "reflected", e)
    s.check("7: ...and not sent again (one post, one call)", len(posts) == 1 and len(calls) == 1,
            {"posts": posts, "calls": len(calls)})
    e, posts, calls = reply_with_timeout("timeout_lost", "承知しました")
    s.check("7: a send that timed out and never landed is sent once more (届いた)", e["reflection"] == "reflected", e)
    s.check("7: ...exactly once (one post, two calls)", len(posts) == 1 and len(calls) == 2,
            {"posts": posts, "calls": len(calls)})

    # The token is revoked; another user's token is refused; my own new token reconnects.
    slack(run, "revoke", token="xoxp-e2e-me")
    k.send("poll-slack")
    sn = k.wait(30, "再認証が必要", lambda sn: sn["sources"]["Slack"] != "connected" and sn)
    s.check("7: a revoked token sets 再認証が必要 with the reason",
            sn["sources"]["Slack"] == {"needs_reauth": "token_revoked"}, sn["sources"]["Slack"])
    k.send("slack-token xoxp-e2e-other")
    k.send("reconnect slack")
    time.sleep(3)
    sn = k.snapshot()
    s.check("7: reconnecting with another user's token is refused",
            sn["sources"]["Slack"] != "connected" and sn["slack_account"]["user"] == "U0EXAMPLE1",
            {"source": sn["sources"]["Slack"], "account": sn["slack_account"]})
    k.send("slack-token xoxp-e2e-me-again")
    k.send("reconnect slack")
    sn = k.wait(30, "Slack reconnected", lambda sn: sn["sources"]["Slack"] == "connected" and sn)
    s.check("7: my own new token reconnects", sn["sources"]["Slack"] == "connected", sn["sources"])
    methods = sorted({c["method"] for c in slack(run, "state")["calls"]})
    allowed = {"auth.test", "conversations.list", "conversations.history", "conversations.replies",
               "users.info", "search.messages", "chat.postMessage", "reactions.add"}
    s.check("7: Slack got only reads, replies and reactions (never marked read)", set(methods) <= allowed, methods)


def scenarios(run: E2E, s: harness.Scenario):
    k = run.kuvert
    grace = 10 + 5  # the default grace period, and the runtime's one-second tick

    # 1. approval → proposal → accept (once) → one reply → Hermes proceeds
    target = run.target("approve")
    sid = run.ask_new("a", f"KUVERT_APPROVE:{target}")
    p = harness.opened(run, sid, "approval")["signal"]["prompt"]
    a_id = f"hm-{p['prompt_id']}"
    got = k.wait(60, "the approval with a proposal", lambda sn: (i := item(sn, a_id)) and i["proposal"] and i)
    s.check("1: the approval is ingested as a destructive item", got["destructive"], got)
    s.check("1: a proposal is stored (allow, with its rationale)",
            got["proposal"].get("kind") == "allow" and got["proposal"].get("rationale"), got["proposal"])
    r = k.send(f"accept {a_id}")
    sn = k.snapshot()
    s.check("1: accepting a destructive approval opens the confirm dialog", r["ok"] and sn["awaiting"]
            and sn["awaiting"]["item"] == a_id, sn["awaiting"])
    k.send("confirm")
    e = k.wait(grace + 30, "the approval's reply recorded",
               lambda sn: (es := entry_for(sn, a_id)) and es[0]["reflection"] != "not_reflected" and es[0])
    s.check("1: the reply is recorded as delivered (届いた)", e["reflection"] == "reflected", e)
    end = harness.turn_end(run, sid)
    s.check("1: Hermes proceeds: the turn ends completed", harness.dig(end, "signal", "outcome") == "completed", end["signal"])
    s.check("1: exactly one decision reached Hermes, choice once", harness.decisions(run, sid) == ["once"],
            harness.decisions(run, sid))
    s.check("1: the approved command ran (target removed)", not target.exists())

    # 2. clarify → answer delivered
    sid_c = run.ask_new("c", "KUVERT_CLARIFY")
    pc = harness.opened(run, sid_c, "clarify_batch")["signal"]["prompt"]
    c_id = f"hm-{pc['request_id']}"
    got = k.wait(60, "the clarify with a proposal", lambda sn: (i := item(sn, c_id)) and i["proposal"] and i)
    s.check("2: the clarify has a proposal (answer)", got["proposal"].get("kind") == "answer", got["proposal"])
    k.send(f"accept {c_id}")
    e = k.wait(grace + 30, "the clarify's reply recorded",
               lambda sn: (es := entry_for(sn, c_id)) and es[0]["reflection"] != "not_reflected" and es[0])
    s.check("2: the answer is recorded as delivered", e["reflection"] == "reflected", e)
    end = harness.turn_end(run, sid_c)
    s.check("2: Hermes proceeds after the answer", harness.dig(end, "signal", "outcome") == "completed", end["signal"])
    reqs = run.model_requests()
    s.check("2: the model received kuvert's answer (production)",
            "production" in json.dumps(harness.dig(reqs[-1], "body", "messages", -1)), None)

    # 3. a wait answered in the terminal is resolved and never answered by kuvert
    target_t = run.target("terminal")
    sid_t = run.ask_new("t", f"KUVERT_APPROVE:{target_t}")
    pt = harness.opened(run, sid_t, "approval")["signal"]["prompt"]
    t_id = f"hm-{pt['prompt_id']}"
    k.wait(60, "the terminal-side approval in kuvert", lambda sn: item(sn, t_id))
    run.tmux.keys("t", "Enter")
    harness.turn_end(run, sid_t)
    sn = k.wait(60, "the settle", lambda sn: t_id in sn["resolved"] and sn)
    s.check("3: the item left the queue as resolved (解消済み)",
            item(sn, t_id) is None and t_id in sn["dismissed"], {"resolved": sn["resolved"], "dismissed": sn["dismissed"]})
    r = k.send(f"accept {t_id}")
    s.check("3: kuvert can no longer act on it", not r["ok"], r)
    s.check("3: kuvert never answered it (no audit entry, one decision: the terminal's)",
            not entry_for(sn, t_id) and len(harness.decisions(run, sid_t)) == 1, harness.decisions(run, sid_t))

    # 4. Linear → item with a proposal; only queries
    ln = "ln-e2e-0001"
    got = k.wait(90, "the Linear item with a proposal", lambda sn: (i := item(sn, ln)) and i["proposal"] and i)
    s.check("4: the Linear notification is an item with a proposal and Linear でやること",
            got["proposal"].get("kind") == "mark_done" and got["proposal"].get("linear_todo"), got)
    sn = k.snapshot()
    s.check("4: a status change is not ingested (B7)", item(sn, "ln-e2e-0002") is None, [i["id"] for i in sn["queue"]])
    lr = linear_requests(run)
    s.check("4: Linear received only queries", lr and all(r["is_query"] for r in lr), lr[-3:])

    # 5. restart on the same SQLite file
    k.wait(30, "an empty outbox", lambda sn: sn["outbox"] == 0 and sn)
    before = k.snapshot()
    decisions_before = {x: harness.decisions(run, x) for x in (sid, sid_c, sid_t)}
    k.quit()
    run.start_kuvert()
    k = run.kuvert
    time.sleep(8)  # reconcile and a Linear poll run at start
    after = k.snapshot()
    ids_before = [i["id"] for i in before["queue"]]
    ids_after = [i["id"] for i in after["queue"]]
    s.check("5: the queue is restored", ids_after == ids_before, {"before": ids_before, "after": ids_after})
    s.check("5: no duplicate items", len(ids_after) == len(set(ids_after)), ids_after)
    s.check("5: the audit log is restored", [(e["item"], e["reflection"]) for e in after["log"]]
            == [(e["item"], e["reflection"]) for e in before["log"]], after["log"])
    time.sleep(grace)
    s.check("5: no second reply reached Hermes",
            {x: harness.decisions(run, x) for x in (sid, sid_c, sid_t)} == decisions_before, decisions_before)
    s.check("5: Linear still received only queries", all(r["is_query"] for r in linear_requests(run)), None)

    # 6. another program holds the webhook port (a second kuvert): intake stops, but reconcile and
    #    replies still reach Hermes through the gateway, and the port is taken once it is free
    k.quit()
    blocker = socket.socket()
    blocker.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    blocker.bind(("127.0.0.1", run.kuvert_port))
    blocker.listen()
    try:
        target_b = run.target("busy")
        sid_b = run.ask_new("b", f"KUVERT_APPROVE:{target_b}")
        pb = harness.opened(run, sid_b, "approval")["signal"]["prompt"]
        b_id = f"hm-{pb['prompt_id']}"
        run.start_kuvert(wait_port=False)
        k = run.kuvert
        sn = k.wait(30, "the busy port in the status", lambda sn: "port_busy" in sn["status"]["hermes"] and sn)
        s.check("6: the status says the port is busy", "port_busy" in sn["status"]["hermes"], sn["status"])
        got = k.wait(90, "the approval found by reconcile", lambda sn: (i := item(sn, b_id)) and i["proposal"] and i)
        s.check("6: with the port busy, reconcile still finds the approval", got["destructive"], got)
        k.send(f"accept {b_id}")
        k.send("confirm")
        e = k.wait(grace + 30, "the busy-port reply recorded",
                   lambda sn: (es := entry_for(sn, b_id)) and es[0]["reflection"] != "not_reflected" and es[0])
        s.check("6: with the port busy, the reply is delivered (届いた)", e["reflection"] == "reflected", e)
        harness.turn_end(run, sid_b)
        s.check("6: exactly one decision reached Hermes", harness.decisions(run, sid_b) == ["once"],
                harness.decisions(run, sid_b))
    finally:
        blocker.close()
    sn = k.wait(30, "the port taken again", lambda sn: "ready" in sn["status"]["hermes"] and sn)
    s.check("6: once the port is free, kuvert receives webhooks again",
            "ready" in sn["status"]["hermes"] and harness.port_open(run.kuvert_port), sn["status"])

    # 7. Slack (e2e/fake_slack.py)
    slack_scenario(run, s, k, grace)

    # 8. a second kuvert on the same data directory does not start; the first keeps working
    second = subprocess.run(
        [str(run.kuvert_bin), "--hermes", str(run.hermes), "--webhook-port", str(run.kuvert_port)],
        input="{}\n", capture_output=True, text=True, env=run.kuvert_env(), timeout=30)
    s.check("8: a second kuvert on the same data directory exits with kuvert はもう起動しています",
            second.returncode != 0 and "kuvert はもう起動しています" in second.stderr.splitlines(),
            {"code": second.returncode, "stderr": second.stderr[-500:]})
    ts = slack(run, "post", channel="D0EXAMPLE1", user="U0EXAMPLE2", text="もう 1 つの kuvert の後")["ts"]
    k.send("poll-slack")
    sn = k.wait(30, "a DM after the second kuvert", lambda sn: item(sn, f"sl-D0EXAMPLE1-{ts}") and sn)
    s.check("8: the first kuvert keeps working (a new DM comes in, the webhook port is open)",
            harness.port_open(run.kuvert_port) and "ready" in sn["status"]["hermes"], sn["status"])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--hermes-checkout")
    ap.add_argument("--hermes-bin", default="hermes")
    ap.add_argument("--hermes-python")
    ap.add_argument("--probe", default=str(REPO / "target" / "debug" / "kuvert-hermes-probe"))
    ap.add_argument("--kuvert", default=str(REPO / "target" / "debug" / "kuvert-headless"))
    ap.add_argument("--out")
    args = ap.parse_args()
    args.keep_home = False
    args.no_plugin = False
    run = E2E(args)
    s = harness.Scenario(run, "E2E", "kuvert-runtime against a sandboxed Hermes, fake Claude, fake Linear and fake Slack")
    error = None
    try:
        run.start_fakes()
        run.setup()
        run.start_kuvert()
        scenarios(run, s)
    except Exception as e:  # noqa: BLE001  (any failure is a failed run, recorded)
        error = f"{type(e).__name__}: {e}"
        s.check("the run finished", False, error)
    finally:
        try:
            if run.kuvert:
                (run.out / "kuvert-final.json").write_text(json.dumps(run.kuvert.snapshot(), indent=2, ensure_ascii=False))
        except Exception:  # noqa: BLE001
            pass
        run.teardown()
    result = s.to_json()
    ok = all(c["ok"] for c in result["checks"])
    (run.out / "summary.json").write_text(json.dumps({"ok": ok, "error": error, **result}, indent=2, ensure_ascii=False))
    lines = [f"# kuvert E2E: {'PASS' if ok else 'FAIL'}", ""]
    lines += [f"- [{'x' if c['ok'] else ' '}] {c['what']}" for c in result["checks"]]
    if error:
        lines += ["", f"error: {error}"]
    (run.out / "summary.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
