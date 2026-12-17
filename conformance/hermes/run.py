#!/usr/bin/env python3
"""Run kuvert's Hermes integration against a real Hermes and record what happens.

    python3 conformance/hermes/run.py --hermes-checkout ~/src/hermes-agent
    python3 conformance/hermes/run.py --hermes-bin "$(command -v hermes)"

Hermes runs as a person runs it: `hermes --cli chat` in a terminal (tmux here), with its own HERMES_HOME
and HOME under the run directory, so nothing of the person's own Hermes is read or changed. The model is
model_peer.py on 127.0.0.1, so no request reaches a real LLM. kuvert's side is the Rust probe
(crates/kuvert-hermes): its webhook receiver, and its gateway client for every answer.

Each scenario writes its evidence under the run directory: the webhooks kuvert accepted
(signals.jsonl), every gateway frame kuvert sent and received (frames/), the terminal screen
(screens/), the model requests (model-requests.jsonl), and summary.json / summary.md with each check.
Exit status is 0 when every check passed. Observations are recorded but never fail the run.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import shlex
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import time
import traceback
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
WEBHOOK_SECRET_VALUE = "kuvert-conformance-secret"
TARGET_FILE = "keep.txt"

SCENARIOS = []


def scenario(key, title):
    def wrap(fn):
        SCENARIOS.append((key, title, fn))
        return fn
    return wrap


# ---------------------------------------------------------------------------------------------- helpers

def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def port_open(port):
    with socket.socket() as s:
        s.settimeout(0.5)
        return s.connect_ex(("127.0.0.1", port)) == 0


def parse_time(text):
    """RFC 3339 with up to nanoseconds, on any Python 3.9+."""
    m = re.match(r"(.*T\d\d:\d\d:\d\d)(?:\.(\d+))?(Z|[+-]\d\d:\d\d)$", text)
    if not m:
        return None
    base, frac, zone = m.groups()
    frac = (frac or "0")[:6].ljust(6, "0")
    zone = "+00:00" if zone == "Z" else zone
    return dt.datetime.fromisoformat(f"{base}.{frac}{zone}").timestamp()


def find_key(obj, key):
    """First value under `key` anywhere in a JSON value."""
    if isinstance(obj, dict):
        if key in obj:
            return obj[key]
        for v in obj.values():
            found = find_key(v, key)
            if found is not None:
                return found
    elif isinstance(obj, list):
        for v in obj:
            found = find_key(v, key)
            if found is not None:
                return found
    return None


def dig(obj, *path):
    for p in path:
        if isinstance(obj, dict):
            obj = obj.get(p)
        elif isinstance(obj, list) and isinstance(p, int) and -len(obj) <= p < len(obj):
            obj = obj[p]
        else:
            return None
    return obj


class Failed(Exception):
    pass


# ---------------------------------------------------------------------------------------------- signals

class Signals:
    """What kuvert's webhook receiver accepted, as the listener appends it."""

    def __init__(self, path):
        self.path = path
        self.rows = []
        self._pos = 0

    def poll(self):
        if not self.path.exists():
            return self.rows
        with open(self.path, "rb") as f:
            f.seek(self._pos)
            data = f.read()
        end = data.rfind(b"\n") + 1
        for line in data[:end].splitlines():
            if line.strip():
                self.rows.append(json.loads(line))
        self._pos += end
        return self.rows

    def where(self, hook=None, sid=None, signal=None, since=0, **match):
        self.poll()
        out = []
        for row in self.rows[since:]:
            d, s = row["delivery"], row["signal"]
            if hook and d.get("hook_event_name") != hook:
                continue
            if sid and d.get("session_id") != sid:
                continue
            if signal and s.get("signal") != signal:
                continue
            if any(find_key(row, k) != v for k, v in match.items()):
                continue
            out.append(row)
        return out

    def wait(self, timeout, what, **query):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            rows = self.where(**query)
            if rows:
                return rows[0]
            time.sleep(0.2)
        raise Failed(f"timed out after {timeout}s waiting for {what}")


# ---------------------------------------------------------------------------------------------- result

class Scenario:
    def __init__(self, run, key, title):
        self.run, self.key, self.title = run, key, title
        self.checks, self.observations, self.evidence = [], [], {}
        self.error = None

    def check(self, what, ok, detail=None):
        self.checks.append({"what": what, "ok": bool(ok), "detail": detail})
        mark = "PASS" if ok else "FAIL"
        print(f"    [{mark}] {what}", flush=True)
        return ok

    def observe(self, what, value):
        self.observations.append({"what": what, "value": value})
        shown = json.dumps(value, ensure_ascii=False, default=str)
        print(f"    [OBS ] {what}: {shown[:200]}", flush=True)
        return value

    def keep(self, name, value):
        self.evidence[name] = value
        return value

    def screen(self, cli, name):
        text = self.run.tmux.capture(cli)
        path = self.run.out / "screens" / f"{self.key}-{name}.txt"
        path.write_text(text)
        return text

    def to_json(self):
        return {"key": self.key, "title": self.title, "checks": self.checks,
                "observations": self.observations, "evidence": self.evidence, "error": self.error,
                "passed": self.error is None and all(c["ok"] for c in self.checks)}


# ---------------------------------------------------------------------------------------------- tmux

class Tmux:
    def __init__(self, socket_name, env):
        self.base = ["tmux", "-L", socket_name]
        self.env = env

    def _run(self, *args, check=True):
        return subprocess.run([*self.base, *args], env=self.env, capture_output=True, text=True, check=check)

    def start(self, name, command, cwd):
        self._run("new-session", "-d", "-s", name, "-x", "200", "-y", "50", "-c", str(cwd), command)

    def type(self, name, text):
        self._run("send-keys", "-t", name, "-l", text)
        time.sleep(0.3)
        self._run("send-keys", "-t", name, "Enter")

    def keys(self, name, *keys):
        self._run("send-keys", "-t", name, *keys)

    def capture(self, name):
        return self._run("capture-pane", "-p", "-t", name, "-S", "-200", check=False).stdout

    def wait_for(self, name, pattern, timeout):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if re.search(pattern, self.capture(name)):
                return True
            time.sleep(0.3)
        return False

    def kill(self, name):
        self._run("kill-session", "-t", name, check=False)

    def kill_server(self):
        self._run("kill-server", check=False)


# ---------------------------------------------------------------------------------------------- run

class Run:
    def __init__(self, args):
        self.args = args
        stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
        self.out = Path(args.out or HERE / "runs" / stamp).resolve()
        for sub in ("frames", "screens", "hermes-home", "user", "bin", "caller", "targets"):
            (self.out / sub).mkdir(parents=True, exist_ok=True)
        self.home = self.out / "hermes-home"
        self.probe_bin = Path(args.probe).resolve()
        self.sig = Signals(self.out / "signals.jsonl")
        self.known_sessions = set()
        self.seq = 0
        self.calls = []
        self.procs = {}
        self.env = dict(os.environ)
        self.env.update({"HERMES_HOME": str(self.home), "KUVERT_HERMES_SECRET": WEBHOOK_SECRET_VALUE,
                         "NO_COLOR": "1", "TERM": "xterm-256color"})
        if not args.keep_home:
            self.env["HOME"] = str(self.out / "user")
        self.hermes, self.hermes_python = self._hermes_wrappers()
        self.tmux = Tmux(f"kuvert-conformance-{os.getpid()}", self.env)
        self.model_port = None
        self.listen_port = free_port()
        self.attach = None

    # -- hermes executables

    def _hermes_wrappers(self):
        bin_dir = self.out / "bin"
        hermes = bin_dir / "hermes"
        python = bin_dir / "hermes-python"
        if self.args.hermes_checkout:
            checkout = Path(self.args.hermes_checkout).resolve()
            dump = subprocess.run([str(checkout / "scripts" / "run-in-hermes-env"), "env", "-0"],
                                  capture_output=True, check=True, cwd=checkout).stdout.decode()
            pairs = dict(item.split("=", 1) for item in dump.split("\0") if "=" in item)
            keep = {k: v for k, v in pairs.items() if os.environ.get(k) != v
                    and k not in ("HOME", "HERMES_HOME", "PWD", "OLDPWD", "SHLVL", "_")}
            exports = "".join(f"export {k}={shlex.quote(v)}\n" for k, v in sorted(keep.items()))
            (bin_dir / "hermes-env.sh").write_text(exports)
            env_sh = shlex.quote(str(bin_dir / "hermes-env.sh"))
            hermes.write_text(f"#!/bin/bash\n. {env_sh}\nexec python -m hermes_cli.main \"$@\"\n")
            python.write_text(f"#!/bin/bash\n. {env_sh}\nexec python \"$@\"\n")
            self.checkout = checkout
        else:
            target = Path(shutil.which(self.args.hermes_bin) or self.args.hermes_bin).resolve()
            hermes.write_text(f"#!/bin/bash\nexec {shlex.quote(str(target))} \"$@\"\n")
            interp = self.args.hermes_python or self._shebang_python(target)
            if interp:
                python.write_text(f"#!/bin/bash\nexec {shlex.quote(interp)} \"$@\"\n")
            self.checkout = None
        for p in (hermes, python):
            if p.exists():
                p.chmod(0o755)
        return hermes, (python if python.exists() else None)

    @staticmethod
    def _shebang_python(path):
        try:
            first = path.read_bytes()[:256].split(b"\n", 1)[0].decode()
        except OSError:
            return None
        if first.startswith("#!") and "python" in first:
            return first[2:].strip().split()[0]
        return None

    def hermes_cmd(self, *args, timeout=60):
        p = subprocess.run([str(self.hermes), *args], env=self.env, capture_output=True, text=True,
                           timeout=timeout, cwd=self.out / "caller")
        return {"argv": ["hermes", *args], "code": p.returncode, "stdout": p.stdout[-4000:], "stderr": p.stderr[-4000:]}

    def stop_gateway(self):
        """Stop the run's own gateway even with turns in flight (older Hermes has no --yes)."""
        out = self.hermes_cmd("gateway", "stop", "--yes", timeout=90)
        if out["code"] != 0 and "--yes" in out["stderr"]:
            out = self.hermes_cmd("gateway", "stop", timeout=90)
        return out

    # -- setup

    def write_config(self, extra_gateway=""):
        hooks = ["on_session_prompt", "on_session_prompt_settled", "on_human_input_request",
                 "on_human_input_resolved", "pre_approval_request", "post_approval_response",
                 "on_session_start", "on_session_open", "on_session_end", "on_session_finalize",
                 "post_llm_call", "agent_loop_stopped", "api_request_error"]
        plugins = "plugins:\n  enabled: [kuvert-outbox]\n" if not self.args.no_plugin else ""
        (self.home / "config.yaml").write_text(f"""\
gateway:
  multiplex_profiles: false
{extra_gateway}approvals:
  mode: manual
  timeout: 600
model:
  provider: custom
  default: kuvert-scripted
  base_url: http://127.0.0.1:{self.model_port}/v1
auxiliary:
  title_generation:
    enabled: false
telemetry:
  shared_metrics:
    enabled: false
    send: false
    offer_version: 2
onboarding:
  seen:
    tool_progress_prompt: true
{plugins}hooks:
  outbound:
    - name: kuvert
      url: http://127.0.0.1:{self.listen_port}/hermes/events
      events: [{", ".join(hooks)}]
      secret_env: KUVERT_HERMES_SECRET
      timeout: 5
""")

    def setup(self):
        print(f"run directory: {self.out}", flush=True)
        port_file = self.out / "model.port"
        self.procs["model"] = subprocess.Popen(
            [sys.executable, str(HERE / "model_peer.py"), str(port_file), str(self.out / "model-requests.jsonl")],
            stdout=open(self.out / "model.log", "w"), stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 10
        while not (port_file.exists() and port_file.read_text().strip()):
            if time.monotonic() > deadline:
                raise Failed("model peer did not start")
            time.sleep(0.1)
        self.model_port = int(port_file.read_text())
        (self.home / ".env").write_text(
            f"KUVERT_HERMES_SECRET={WEBHOOK_SECRET_VALUE}\nOPENAI_API_KEY=loopback-only\n"
            f"OPENAI_BASE_URL=http://127.0.0.1:{self.model_port}/v1\n")
        if not self.args.no_plugin:
            dest = self.home / "plugins" / "kuvert-outbox"
            shutil.copytree(HERE / "plugin" / "kuvert-outbox", dest, dirs_exist_ok=True)
        self.write_config()
        self.start_listener()
        self.version = self.hermes_cmd("--version")
        print(f"hermes --version: {self.version['stdout'].strip()[:200]}", flush=True)
        self.attach = self.probe("attach", "--start", tag="setup-attach-start", timeout=120)
        if not self.attach.get("ok"):
            raise Failed(f"gateway did not start: {self.attach}")
        print(f"gateway: {dig(self.attach, 'result', 'url')}", flush=True)

    def start_listener(self):
        self.procs["listener"] = subprocess.Popen(
            [str(self.probe_bin), "listen", "--bind", f"127.0.0.1:{self.listen_port}",
             "--secret-env", "KUVERT_HERMES_SECRET", "--out", str(self.sig.path)],
            env=self.env, stdout=subprocess.DEVNULL, stderr=open(self.out / "listener.log", "a"))
        deadline = time.monotonic() + 10
        while not port_open(self.listen_port):
            if time.monotonic() > deadline:
                raise Failed("listener did not start")
            time.sleep(0.1)

    def stop_listener(self):
        p = self.procs.pop("listener", None)
        if p:
            p.terminate()
            p.wait(10)

    def teardown(self):
        self.tmux.kill_server()
        if self.attach:
            self.gateway_stop = self.stop_gateway()
        for p in self.procs.values():
            p.terminate()
        for p in self.procs.values():
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()

    # -- kuvert probe

    def frames_path(self, tag):
        self.seq += 1
        return self.out / "frames" / f"{self.seq:03d}-{tag}.jsonl"

    def probe_argv(self, frames, *args):
        return [str(self.probe_bin), "--hermes", str(self.hermes), "--frames", str(frames), *args]

    def probe(self, *args, tag, timeout=60):
        frames = self.frames_path(tag)
        t0 = time.monotonic()
        p = subprocess.run(self.probe_argv(frames, *args), env=self.env, capture_output=True, text=True,
                           timeout=timeout, cwd=self.out / "caller")
        elapsed = time.monotonic() - t0
        lines = [l for l in p.stdout.splitlines() if l.strip()]
        try:
            result = json.loads(lines[-1])
        except (IndexError, json.JSONDecodeError):
            result = {"ok": False, "error": "probe printed no JSON", "stderr": p.stderr[-2000:], "code": p.returncode}
        self.calls.append({"tag": tag, "args": list(args), "elapsed_s": round(elapsed, 3),
                           "frames": frames.name, "result": result})
        return result

    def probe_bg(self, *args, tag):
        frames = self.frames_path(tag)
        proc = subprocess.Popen(self.probe_argv(frames, *args), env=self.env, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True, cwd=self.out / "caller")
        return proc, frames

    @staticmethod
    def finish_bg(proc, timeout=120):
        out, err = proc.communicate(timeout=timeout)
        lines = [l for l in out.splitlines() if l.strip()]
        try:
            return json.loads(lines[-1])
        except (IndexError, json.JSONDecodeError):
            return {"ok": False, "error": "probe printed no JSON", "stderr": err[-2000:]}

    @staticmethod
    def wait_frame(frames, needle, timeout=30):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if frames.exists() and needle in frames.read_text():
                return True
            time.sleep(0.05)
        return False

    def approve(self, sid, prompt_id, generation, choice, tag):
        return self.probe("approve", "--session", sid, "--prompt-id", prompt_id, "--generation", str(generation),
                          "--choice", choice, tag=tag)

    # -- terminal

    def start_cli(self, name):
        cmd = " ".join(shlex.quote(x) for x in [
            "env", f"HERMES_HOME={self.env['HERMES_HOME']}", f"HOME={self.env['HOME']}", str(self.hermes), "--cli", "chat"])
        self.tmux.start(name, cmd, self.out / "caller")
        if not self.tmux.wait_for(name, r"kuvert-scripted", 90):
            (self.out / "screens" / f"{name}-startup.txt").write_text(self.tmux.capture(name))
            raise Failed(f"terminal Hermes {name} did not come up")

    def new_session(self, since, timeout=60):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for row in self.sig.where(since=since):
                sid = row["delivery"].get("session_id")
                if sid and sid not in self.known_sessions:
                    self.known_sessions.add(sid)
                    return sid
            time.sleep(0.2)
        raise Failed("no webhook named a new session")

    def ask_new(self, name, text):
        """Start a terminal Hermes, type `text`, and return the session id its webhooks name."""
        self.start_cli(name)
        since = len(self.sig.poll())
        self.tmux.type(name, text)
        return self.new_session(since)

    def target(self, name):
        path = self.out / "targets" / name
        path.mkdir(parents=True, exist_ok=True)
        (path / TARGET_FILE).write_text("kuvert conformance target\n")
        return path

    def model_requests(self):
        path = self.out / "model-requests.jsonl"
        if not path.exists():
            return []
        return [json.loads(l) for l in path.read_text().splitlines() if l.strip()]

    def requests_ending_with(self, text):
        """Model requests whose last message is the user's `text` (one per turn that text started)."""
        hits = []
        for req in self.model_requests():
            msgs = dig(req, "body", "messages") or []
            if msgs and msgs[-1].get("role") == "user" and text in json.dumps(msgs[-1].get("content"), ensure_ascii=False):
                hits.append(req)
        return hits

    def dropped_webhooks(self):
        """Events the gateway log says it gave up delivering, in order."""
        log = self.home / "logs" / "agent.log"
        if not log.exists():
            return []
        return re.findall(r"outbound webhook delivery failed after \d+ attempt\(s\) \(event=([a-z_]+) ", log.read_text(errors="replace"))

    def active_status(self, sid, tag):
        res = self.probe("raw", "--method", "session.active_list", "--params", "{}", tag=tag)
        for s in dig(res, "result", "sessions") or []:
            if s.get("id") == sid:
                return s.get("status")
        return None


# ---------------------------------------------------------------------------------------------- scenarios

def opened(run, sid, kind, timeout=60):
    row = run.sig.wait(timeout, f"a {kind} prompt for {sid[:20]}", signal="prompt_opened", sid=sid)
    if dig(row, "signal", "prompt", "type") != kind:
        raise Failed(f"expected a {kind} prompt, got {row['signal']}")
    return row


def turn_end(run, sid, n=1, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        rows = run.sig.where(signal="turn_ended", sid=sid)
        if len(rows) >= n:
            return rows[n - 1]
        time.sleep(0.2)
    raise Failed(f"no turn_ended #{n} for {sid[:20]}")


def decisions(run, sid):
    return [find_key(r["delivery"], "choice") for r in run.sig.where(hook="post_approval_response", sid=sid)]


@scenario("A", "Approval answered from kuvert (allow once)")
def scn_approve(run, s):
    target = run.target("a")
    sid = run.ask_new("a", f"KUVERT_APPROVE:{target}")
    row = opened(run, sid, "approval")
    p = row["signal"]["prompt"]
    s.keep("webhook_on_session_prompt", row["delivery"])
    s.check("要検証3: the on_session_prompt webhook carries prompt_id, execution_generation and the command",
            p.get("prompt_id") and isinstance(p.get("execution_generation"), int) and str(target) in p.get("command", ""), p)
    s.observe("choices offered", p.get("choices"))
    rec = run.probe("reconcile", tag="a-reconcile")
    same = [w for w in dig(rec, "result", "waits") or [] if dig(w, "prompt", "prompt_id") == p["prompt_id"]]
    s.check("要検証4: reconcile (session.active_list → session.resume) lists the same approval", len(same) == 1, rec)
    s.screen("a", "1-pending")
    ans = run.approve(sid, p["prompt_id"], p["execution_generation"], "once", tag="a-approve")
    s.keep("approve_reply", ans)
    s.check("approval.respond once answers resolved", dig(ans, "result", "answer", "status") == "resolved", ans)
    end = turn_end(run, sid)
    s.check("the turn ends completed", dig(end, "signal", "outcome") == "completed", end["signal"])
    s.check("the approved command ran (target directory removed)", not target.exists())
    settled = run.sig.where(signal="prompt_settled", sid=sid, prompt_id=p["prompt_id"])
    s.check("on_session_prompt_settled names the prompt", len(settled) == 1, [r["signal"] for r in settled])
    s.check("exactly one decision, choice once", decisions(run, sid) == ["once"], decisions(run, sid))
    time.sleep(2)
    screen = s.screen("a", "2-after-kuvert-answer")
    s.observe("terminal still shows the approval dialog after kuvert answered (classic CLI)",
              bool(re.search(r"Dangerous|Allow once|approve", screen, re.I)))
    run.tmux.type("a", "typed after kuvert answered")
    time.sleep(4)
    s.observe("text typed in the terminal after kuvert answered reaches the model",
              len(run.requests_ending_with("typed after kuvert answered")) > 0)
    screen = s.screen("a", "3-after-typing")
    s.check("keys typed into the stale dialog add no second decision", decisions(run, sid) == ["once"], decisions(run, sid))
    s.observe("terminal shows the final reply once a key was pressed", "KUVERT_DONE" in screen)
    tr = run.probe("transcript", "--session", sid, "--limit", "6", tag="a-transcript")
    s.keep("transcript", tr)
    s.check("session.transcript (order latest) holds the final reply", "KUVERT_DONE" in json.dumps(tr), tr.get("error"))
    llm = run.sig.where(hook="post_llm_call", sid=sid)
    reply = find_key(llm[-1]["delivery"], "assistant_response") if llm else None
    s.observe("post_llm_call carries the final reply", reply)
    run.tmux.kill("a")


@scenario("B", "Deny, and the fences around approval.respond")
def scn_deny(run, s):
    target = run.target("b")
    sid = run.ask_new("b", f"KUVERT_APPROVE:{target}")
    p = opened(run, sid, "approval")["signal"]["prompt"]
    pid, gen = p["prompt_id"], p["execution_generation"]
    stale = run.approve(sid, pid, gen + 1, "once", tag="b-stale-generation")
    s.keep("stale_generation", stale)
    s.check("a newer execution_generation is refused (stale_generation)",
            not stale.get("ok") and "stale" in json.dumps(stale), stale)
    old = run.approve(sid, pid, max(gen - 1, 0), "once", tag="b-old-generation")
    s.keep("old_generation", old)
    s.check("an older execution_generation is refused", not old.get("ok"), old)
    unknown = run.approve(sid, "kuvert-no-such-prompt", gen, "once", tag="b-unknown-prompt")
    s.keep("unknown_prompt", unknown)
    s.check("an unknown prompt_id is refused", not unknown.get("ok") or dig(unknown, "result", "answer", "status") != "resolved", unknown)
    bogus = run.approve(sid, pid, gen, "kuvert-bogus", tag="b-bogus-choice")
    s.keep("bogus_choice", bogus)
    s.check("a choice outside the offered set is refused", not bogus.get("ok"), bogus)
    s.check("nothing ran while the answers were refused", (target / TARGET_FILE).exists())
    deny = run.approve(sid, pid, gen, "deny", tag="b-deny")
    s.check("deny answers resolved", dig(deny, "result", "answer", "status") == "resolved", deny)
    again = run.approve(sid, pid, gen, "once", tag="b-after-deny")
    s.keep("answer_after_settle", again)
    s.check("a second answer does not resolve again", dig(again, "result", "answer", "status") != "resolved", again)
    end = turn_end(run, sid)
    s.observe("turn outcome after deny", end["signal"])
    s.check("the denied command did not run (target still there)", (target / TARGET_FILE).exists())
    s.check("exactly one decision, choice deny", decisions(run, sid) == ["deny"], decisions(run, sid))
    s.screen("b", "1-after-deny")
    run.tmux.kill("b")


@scenario("C", "Terminal and kuvert answer the same approval at once")
def scn_race(run, s):
    target = run.target("c")
    sid = run.ask_new("c", f"KUVERT_APPROVE:{target}")
    p = opened(run, sid, "approval")["signal"]["prompt"]
    proc, frames = run.probe_bg("approve", "--session", sid, "--prompt-id", p["prompt_id"], "--generation",
                                str(p["execution_generation"]), "--choice", "deny", tag="c-kuvert-deny")
    run.wait_frame(frames, '"subscription_id"')  # resumed: kuvert's answer is the next frame
    run.tmux.keys("c", "Enter")
    kuvert = run.finish_bg(proc)
    s.keep("kuvert_reply", kuvert)
    end = turn_end(run, sid)
    made = decisions(run, sid)
    s.check("exactly one decision was applied", len(made) == 1, made)
    winner = made[0] if made else None
    status = dig(kuvert, "result", "answer", "status")
    s.observe("winner", {"decision": winner, "kuvert_status": status or kuvert.get("error")})
    if winner == "deny":
        consistent = status == "resolved" and (target / TARGET_FILE).exists()
    else:
        consistent = status != "resolved" and not target.exists()
    s.check("kuvert's reply and the filesystem agree with the decision that won", consistent,
            {"winner": winner, "kuvert": status, "target_exists": target.exists()})
    s.observe("turn outcome", end["signal"])
    s.screen("c", "1-after-race")
    run.tmux.kill("c")


@scenario("D", "Clarify answered from kuvert")
def scn_clarify(run, s):
    sid = run.ask_new("d", "KUVERT_CLARIFY")
    row = opened(run, sid, "clarify_batch")
    p = row["signal"]["prompt"]
    s.keep("webhook_on_session_prompt", row["delivery"])
    q = (p.get("questions") or [{}])[0]
    bare = [re.sub(r"\s*\(Recommended\)$", "", c) for c in q.get("choices") or []]
    s.check("the clarify webhook carries request_id (srq-…), the question and its choices",
            p.get("request_id", "").startswith("srq-") and q.get("question") and bare == ["staging", "production"], p)
    s.observe("choices as offered (Hermes marks the first one)", q.get("choices"))
    rec = run.probe("reconcile", tag="d-reconcile")
    same = [w for w in dig(rec, "result", "waits") or [] if dig(w, "prompt", "request_id") == p["request_id"]]
    s.check("要検証4: reconcile lists the open clarify (from open_requests)", len(same) == 1, rec)
    s.screen("d", "1-pending")
    ans = run.probe("clarify-lock", "--session", sid, "--request-id", p["request_id"], "--qid", q["qid"],
                    "--answer", "production", tag="d-clarify-lock")
    s.keep("clarify_lock_reply", ans)
    s.check("clarify.lock answers ok with nothing remaining",
            dig(ans, "result", "answer", "status") == "ok" and dig(ans, "result", "answer", "remaining") == [], ans)
    end = turn_end(run, sid)
    s.check("the turn ends completed", dig(end, "signal", "outcome") == "completed", end["signal"])
    settled = run.sig.where(signal="prompt_settled", sid=sid, prompt_id=p["request_id"])
    s.check("on_session_prompt_settled names the clarify", len(settled) == 1, [r["signal"] for r in settled])
    s.observe("settled reason", [r["signal"].get("reason") for r in settled])
    reqs = run.model_requests()
    s.check("the model received kuvert's answer as the tool result", "production" in json.dumps(dig(reqs[-1], "body", "messages", -1)), None)
    time.sleep(1.5)
    screen = s.screen("d", "2-after-kuvert-answer")
    s.observe("terminal shows the reply without any key press", "KUVERT_DONE" in screen)
    again = run.probe("clarify-lock", "--session", sid, "--request-id", p["request_id"], "--qid", q["qid"],
                      "--answer", "staging", tag="d-clarify-lock-again")
    s.keep("clarify_lock_again", again)
    s.check("a second answer is not taken", dig(again, "result", "answer", "status") != "ok", again)
    run.tmux.kill("d")


@scenario("E", "Completion, then the next instruction sent from kuvert")
def scn_next(run, s):
    sid = run.ask_new("e", "hello from the terminal")
    end = turn_end(run, sid)
    s.check("a finished turn arrives as on_session_end completed", dig(end, "signal", "outcome") == "completed", end["signal"])
    llm = run.sig.where(hook="post_llm_call", sid=sid)
    s.check("post_llm_call carries the reply text", llm and "KUVERT_ACK" in str(find_key(llm[-1]["delivery"], "assistant_response")), None)
    s.keep("webhook_on_session_end", end["delivery"])
    text = "KUVERT_NEXT from kuvert"
    input_id = f"kuvert-{uuid.uuid4().hex[:12]}"
    first = run.probe("submit", "--session", sid, "--input-id", input_id, "--text", text, tag="e-submit")
    second = run.probe("submit", "--session", sid, "--input-id", input_id, "--text", text, tag="e-submit-again")
    s.keep("submit_replies", [first, second])
    a1, a2 = dig(first, "result", "answer", "admission_id"), dig(second, "result", "answer", "admission_id")
    s.check("prompt.submit is idempotent by input_id (same admission_id)", a1 and a1 == a2, [first, second])
    turn_end(run, sid, n=2)
    time.sleep(2)
    s.check("the instruction reached the model once", len(run.requests_ending_with(text)) == 1,
            len(run.requests_ending_with(text)))
    screen = s.screen("e", "1-after-submit")
    s.observe("terminal shows kuvert's instruction and its reply", text in screen and f"KUVERT_ACK {text}" in screen)
    run.tmux.kill("e")


@scenario("F", "Turn interrupted in the terminal")
def scn_interrupt(run, s):
    sid = run.ask_new("f", "KUVERT_SLOW")
    deadline = time.monotonic() + 30
    while not run.requests_ending_with("KUVERT_SLOW") and time.monotonic() < deadline:
        time.sleep(0.2)
    time.sleep(1)
    run.tmux.keys("f", "C-c")
    end = turn_end(run, sid)
    s.keep("webhook_on_session_end", end["delivery"])
    s.check("on_session_end says interrupted", dig(end, "signal", "outcome") == "interrupted", end["signal"])
    s.observe("exit reason", dig(end, "signal", "exit_reason"))
    s.screen("f", "1-after-interrupt")
    run.tmux.kill("f")


@scenario("G", "Provider error during a turn")
def scn_error(run, s):
    sid = run.ask_new("g", "hello g")
    turn_end(run, sid)
    hold, frames = run.probe_bg("hold", "--session", sid, "--secs", "20", tag="g-hold")
    run.wait_frame(frames, '"subscription_id"')
    since = len(run.sig.poll())
    run.tmux.type("g", "KUVERT_ERROR")
    err = run.sig.wait(60, "api_request_error", signal="api_error", sid=sid, since=since)
    s.keep("webhook_api_request_error", err["delivery"])
    s.check("api_request_error arrives with the status code", dig(err, "signal", "status_code") == 400, err["signal"])
    time.sleep(10)
    after = run.sig.where(sid=sid, since=since)
    hooks = [r["delivery"]["hook_event_name"] for r in after]
    s.observe("webhooks for the failed turn", hooks)
    s.check("no on_session_end follows the error (kuvert must not wait for one)",
            "on_session_end" not in hooks, hooks)
    held = run.finish_bg(hold)
    events = dig(held, "result", "events") or []
    s.observe("gateway events seen while joined", events)
    complete = None
    for line in frames.read_text().splitlines():
        rec = json.loads(line)
        if dig(rec, "frame", "params", "type") == "message.complete":
            complete = dig(rec, "frame", "params", "payload")
    s.keep("message_complete_payload", complete)
    s.check("a joined connection sees message.complete for the failed turn", complete is not None, None)
    s.observe("active_list status after the error", run.active_status(sid, "g-active"))
    s.screen("g", "1-after-error")
    run.tmux.kill("g")


@scenario("H", "kuvert offline when the approval opens; found again by reconcile")
def scn_offline(run, s):
    target = run.target("h")
    run.stop_listener()
    since = len(run.sig.poll())
    outbox = run.home / "plugins" / "kuvert-outbox" / "outbox.jsonl"
    outbox_before = len(outbox.read_text().splitlines()) if outbox.exists() else 0
    drops_before = len(run.dropped_webhooks())
    run.start_cli("h")
    run.tmux.type("h", f"KUVERT_APPROVE:{target}")
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline and "on_session_prompt" not in run.dropped_webhooks()[drops_before:]:
        time.sleep(0.5)
    dropped = run.dropped_webhooks()[drops_before:]
    s.keep("dropped_while_down", dropped)
    s.check("Hermes gives up on on_session_prompt while kuvert's receiver is down (gateway log)",
            "on_session_prompt" in dropped, dropped)
    run.start_listener()
    rec = run.probe("reconcile", tag="h-reconcile")
    found = [w for w in dig(rec, "result", "waits") or [] if str(target) in (dig(w, "prompt", "command") or "")]
    s.keep("reconciled_wait", found)
    if not s.check("reconcile finds the approval the webhook never delivered", len(found) == 1, rec):
        return
    sid, p = found[0]["session_id"], found[0]["prompt"]
    run.known_sessions.add(sid)
    time.sleep(5)
    late = run.sig.where(sid=sid, since=since)
    s.check("the dropped webhook is not delivered later",
            not any(dig(r, "signal", "prompt", "prompt_id") == p["prompt_id"] for r in late),
            [r["delivery"]["hook_event_name"] for r in late])
    if not run.args.no_plugin:
        rows = [json.loads(l) for l in outbox.read_text().splitlines()[outbox_before:]] if outbox.exists() else []
        hit = [r for r in rows if r["hook_event_name"] == "on_session_prompt" and find_key(r, "prompt_id") == p["prompt_id"]]
        s.keep("outbox_row", hit[0] if hit else None)
        s.check("the kuvert-outbox plugin kept the prompt while kuvert was down", len(hit) == 1, len(rows))
    ans = run.approve(sid, p["prompt_id"], p["execution_generation"], "once", tag="h-approve")
    s.check("answering the reconciled approval resolves it", dig(ans, "result", "answer", "status") == "resolved", ans)
    end = turn_end(run, sid)
    s.check("the turn's end arrives once kuvert is back", dig(end, "signal", "outcome") == "completed", end["signal"])
    s.check("the approved command ran", not target.exists())
    run.tmux.kill("h")


def hold_during_clarify(run, s, key, extra):
    sid = run.ask_new(key, f"hello {key}")
    turn_end(run, sid)
    hold, frames = run.probe_bg("hold", "--session", sid, "--secs", "15", *extra, tag=f"{key}-hold")
    run.wait_frame(frames, '"subscription_id"')
    since = len(run.sig.poll())
    run.tmux.type(key, "KUVERT_CLARIFY")
    p = run.sig.wait(60, "clarify", signal="prompt_opened", sid=sid, since=since)["signal"]["prompt"]
    time.sleep(2)
    s.screen(key, "1-while-held")
    held = run.finish_bg(hold)
    s.keep("hold_result", held)
    s.observe("client.capabilities reply", dig(held, "result", "capabilities"))
    srq = [r for r in dig(held, "result", "server_requests") or [] if r.get("id") == p["request_id"]]
    s.observe("kuvert's connection received the clarify as a server request", bool(srq))
    time.sleep(2)
    settled = run.sig.where(signal="prompt_settled", sid=sid, prompt_id=p["request_id"])
    s.observe("clarify settled without anyone answering", [r["signal"] for r in settled])
    screen = s.screen(key, "2-after-hold")
    rec = run.probe("reconcile", tag=f"{key}-reconcile")
    still_open = any(dig(w, "prompt", "request_id") == p["request_id"] for w in dig(rec, "result", "waits") or [])
    s.observe("clarify still open after kuvert's connection closed", still_open)
    ends = run.sig.where(signal="turn_ended", sid=sid)
    if len(ends) < 2:
        run.tmux.keys(key, "Enter")
        try:
            turn_end(run, sid, n=2, timeout=30)
        except Failed:
            pass
    final = run.sig.where(signal="prompt_settled", sid=sid, prompt_id=p["request_id"])
    s.observe("how the clarify settled in the end", [r["signal"] for r in final])
    screen = s.screen(key, "3-end")
    reqs = run.requests_ending_with("KUVERT_CLARIFY")
    s.observe("tool result the model received", dig(run.model_requests()[-1], "body", "messages", -1, "content"))
    run.tmux.kill(key)
    return still_open, settled, srq


@scenario("I", "kuvert joined without client.capabilities while a clarify opens")
def scn_hold_plain(run, s):
    still_open, settled, srq = hold_during_clarify(run, s, "i", [])
    s.check("a joined connection without client.capabilities does not take the clarify from the terminal",
            still_open and not settled, {"still_open": still_open, "settled": [r["signal"] for r in settled]})


@scenario("J", "kuvert joined with client.capabilities {server_requests:true}, never answering")
def scn_hold_caps(run, s):
    still_open, settled, srq = hold_during_clarify(run, s, "j", ["--caps"])
    s.check("a silent connection that declared server_requests does not take the clarify from the terminal",
            still_open and not settled, {"still_open": still_open, "settled": [r["signal"] for r in settled]})


@scenario("K", "kuvert declares server_requests and answers the clarify with -32601")
def scn_hold_refuse(run, s):
    still_open, settled, srq = hold_during_clarify(run, s, "k", ["--caps", "--refuse-requests"])
    s.observe("verdict", "an error reply from kuvert settles the terminal's clarify" if settled else
              "an error reply from kuvert leaves the terminal's clarify open")


@scenario("M", "Detection from the gateway alone (no webhooks)")
def scn_gateway_only(run, s):
    hold, frames = run.probe_bg("hold", "--secs", "45", tag="m-hold-unjoined")
    time.sleep(2)
    target = run.target("m")
    sid = run.ask_new("m", f"KUVERT_APPROVE:{target}")
    t_hook = time.time()
    p = opened(run, sid, "approval")["signal"]["prompt"]
    t_hook = parse_time(run.sig.where(signal="prompt_opened", sid=sid)[0]["received_at"])
    polls = []
    for i in range(6):
        polls.append({"at": time.time(), "status": run.active_status(sid, f"m-active-approval-{i}")})
        if polls[-1]["status"] == "waiting":
            break
    s.keep("active_list_polls_approval", polls)
    s.check("session.active_list shows the session as waiting during an approval",
            any(x["status"] == "waiting" for x in polls), polls)
    run.approve(sid, p["prompt_id"], p["execution_generation"], "deny", tag="m-deny")
    turn_end(run, sid)
    run.tmux.keys("m", "Enter")  # the classic CLI keeps the answered dialog until a key (scenario A)
    time.sleep(2)
    since = len(run.sig.poll())
    run.tmux.type("m", "KUVERT_CLARIFY")
    time.sleep(3)
    s.screen("m", "1-clarify")
    c = run.sig.wait(60, "clarify", signal="prompt_opened", sid=sid, since=since)["signal"]["prompt"]
    polls = [{"at": time.time(), "status": run.active_status(sid, f"m-active-clarify-{i}")} for i in range(2)]
    s.keep("active_list_polls_clarify", polls)
    s.observe("session.active_list status during a clarify", [x["status"] for x in polls])
    q = c["questions"][0]
    run.probe("clarify-lock", "--session", sid, "--request-id", c["request_id"], "--qid", q["qid"],
              "--answer", q["choices"][0], tag="m-clarify-lock")
    turn_end(run, sid, n=2)
    tool_result = json.dumps(dig(run.model_requests()[-1], "body", "messages", -1, "content"), ensure_ascii=False)
    s.check(f"answering with the offered label {q['choices'][0]!r} reaches the model as the bare choice",
            '\\"user_response\\": \\"staging\\"' in tool_result, tool_result[:300])
    held = run.finish_bg(hold)
    events = dig(held, "result", "events") or []
    s.observe("events an unjoined connection received", sorted(set(events)))
    changed = []
    for line in frames.read_text().splitlines():
        rec = json.loads(line)
        if dig(rec, "frame", "params", "type") == "sessions.changed":
            changed.append(dig(rec, "frame", "params", "payload"))
    s.keep("sessions_changed_payloads", changed[:6])
    s.observe("sessions.changed payloads name the session or its status",
              any(sid in json.dumps(x) or "waiting" in json.dumps(x) for x in changed))
    s.observe("server requests an unjoined connection received", dig(held, "result", "server_requests"))
    run.tmux.kill("m")


@scenario("L", "Gateway stopped and started while an approval waits")
def scn_restart(run, s):
    target = run.target("l")
    sid = run.ask_new("l", f"KUVERT_APPROVE:{target}")
    p = opened(run, sid, "approval")["signal"]["prompt"]
    since = len(run.sig.poll())
    polite = s.keep("gateway_stop", run.hermes_cmd("gateway", "stop", timeout=90))
    s.observe("hermes gateway stop while an approval waits", {"code": polite["code"], "stdout": polite["stdout"][:200]})
    forced = s.keep("gateway_stop_yes", run.stop_gateway())
    s.observe("hermes gateway stop --yes", {"code": forced["code"], "stdout": forced["stdout"][:200]})
    time.sleep(3)
    s.screen("l", "1-after-stop")
    s.observe("webhooks after the stop", [r["delivery"]["hook_event_name"] for r in run.sig.where(sid=sid, since=since)])
    started = run.probe("attach", "--start", tag="l-attach-start", timeout=120)
    s.check("attach --start brings a gateway back", started.get("ok"), started)
    s.observe("new gateway instance", dig(started, "result", "endpoint", "instance_id") != dig(run.attach, "result", "endpoint", "instance_id"))
    time.sleep(5)
    s.screen("l", "2-after-start")
    rec = run.probe("reconcile", tag="l-reconcile")
    again = [w for w in dig(rec, "result", "waits") or [] if w.get("session_id") == sid]
    s.keep("reconcile_after_restart", rec)
    s.observe("the approval after the restart", again)
    old = run.approve(sid, p["prompt_id"], p["execution_generation"], "once", tag="l-approve-old")
    s.keep("answer_with_pre_restart_ids", old)
    status = dig(old, "result", "answer", "status")
    s.observe("answering with the pre-restart prompt_id/generation", status or old.get("message") or old.get("error"))
    time.sleep(3)
    s.check("an answer either resolves the live prompt or runs nothing",
            status == "resolved" or (target / TARGET_FILE).exists(), {"status": status, "target_exists": target.exists()})
    s.observe("target directory after the restart and the answer", "removed" if not target.exists() else "kept")
    s.observe("webhooks for the session from the stop on",
              [(r["delivery"]["hook_event_name"], r["signal"].get("outcome") or r["signal"].get("reason"))
               for r in run.sig.where(sid=sid, since=since)])
    s.screen("l", "3-end")
    run.attach = started
    run.tmux.kill("l")


@scenario("O", "Idle exit of a gateway started by attach --start")
def scn_idle(run, s):
    run.tmux.kill_server()
    s.keep("gateway_stop", run.stop_gateway())
    run.write_config(extra_gateway="  unmanaged_idle_exit_seconds: 15\n")
    started = run.probe("attach", "--start", tag="o-attach-start", timeout=120)
    port = int(re.search(r":(\d+)/", dig(started, "result", "url")).group(1))
    t0 = time.monotonic()
    while port_open(port) and time.monotonic() - t0 < 90:
        time.sleep(1)
    alone = round(time.monotonic() - t0)
    s.observe("seconds until an unattended gateway exited (idle setting 15)", alone if not port_open(port) else None)
    started = run.probe("attach", "--start", tag="o-attach-start-2", timeout=120)
    port = int(re.search(r":(\d+)/", dig(started, "result", "url")).group(1))
    hold, _ = run.probe_bg("hold", "--secs", "40", tag="o-hold")
    time.sleep(32)
    alive = port_open(port)
    s.check("a held connection keeps the gateway alive past its idle limit", alive, None)
    run.finish_bg(hold)
    t0 = time.monotonic()
    while port_open(port) and time.monotonic() - t0 < 90:
        time.sleep(1)
    s.observe("seconds until it exited after kuvert let go", round(time.monotonic() - t0) if not port_open(port) else None)
    run.write_config()
    run.attach = run.probe("attach", "--start", tag="o-attach-restore", timeout=120)


@scenario("P", "Cost of connecting per answer")
def scn_latency(run, s):
    attach = []
    for i in range(5):
        t0 = time.monotonic()
        run.probe("attach", tag=f"p-attach-{i}")
        attach.append(time.monotonic() - t0)
    describe = []
    rtts = []
    for i in range(5):
        t0 = time.monotonic()
        run.probe("raw", "--method", "runtime.describe", "--params", "{}", tag=f"p-describe-{i}")
        describe.append(time.monotonic() - t0)
    for path in sorted((run.out / "frames").glob("*.jsonl")):
        sent = {}
        for line in path.read_text().splitlines():
            rec = json.loads(line)
            fid = dig(rec, "frame", "id")
            if fid is None or isinstance(fid, str):
                continue
            at = parse_time(rec.get("at", ""))
            if rec.get("dir") == "out":
                sent[fid] = at
            elif fid in sent and at and sent[fid]:
                rtts.append(at - sent[fid])
    ms = lambda xs: {"median_ms": round(statistics.median(xs) * 1000), "max_ms": round(max(xs) * 1000)} if xs else None
    s.observe("hermes gateway attach --json, whole process", ms(attach))
    s.observe("attach + connect + one call (runtime.describe), whole probe", ms(describe))
    s.observe("request round trip on an open connection (all recorded frames)", ms(rtts))


@scenario("Q", "kuvert's frames against tui_gateway/contracts")
def scn_contracts(run, s):
    if not run.hermes_python:
        s.observe("skipped", "no Python with Hermes importable (pass --hermes-python)")
        return
    code = r"""
import json, sys
from pydantic import ValidationError
from tui_gateway.contracts import METHODS, CANONICAL_METHODS, SERVER_REQUESTS
report = {}
for path in sys.argv[1:]:
    for line in open(path):
        rec = json.loads(line)
        if rec.get("dir") != "out":
            continue
        frame = rec["frame"]
        if "method" not in frame:
            entry = report.setdefault("(reply to a server request)", {"frames": 0, "valid": 0, "problems": []})
            entry["frames"] += 1
            continue
        name = frame["method"]
        contract = CANONICAL_METHODS.get(name) or METHODS.get(name)
        entry = report.setdefault(name, {"frames": 0, "valid": 0, "problems": [],
                                          "table": "canonical" if name in CANONICAL_METHODS else "methods" if name in METHODS else None})
        entry["frames"] += 1
        if contract is None:
            entry["problems"].append("no contract")
            continue
        try:
            contract.params.model_validate(frame.get("params") or {})
            entry["valid"] += 1
        except ValidationError as exc:
            entry["problems"].append({"file": path.rsplit("/", 1)[-1], "errors": json.loads(exc.json(include_url=False))})
print(json.dumps(report))
"""
    files = [str(p) for p in sorted((run.out / "frames").glob("*.jsonl"))]
    p = subprocess.run([str(run.hermes_python), "-c", code, *files], env=run.env, capture_output=True, text=True,
                       cwd=run.out / "caller")
    if p.returncode != 0:
        raise Failed(f"contract check failed to run: {p.stderr[-1500:]}")
    report = json.loads(p.stdout.strip().splitlines()[-1])
    s.keep("contract_report", report)
    for name, entry in sorted(report.items()):
        if name.startswith("("):
            s.observe(name, entry["frames"])
            continue
        s.check(f"{name}: {entry['valid']}/{entry['frames']} frames valid ({entry.get('table')})",
                entry["valid"] == entry["frames"], entry["problems"][:3])


# ---------------------------------------------------------------------------------------------- main

def write_summary(run, results):
    head = {}
    if run.checkout:
        p = subprocess.run(["git", "-C", str(run.checkout), "log", "-1", "--format=%H %cs %s"], capture_output=True, text=True)
        d = subprocess.run(["git", "-C", str(run.checkout), "describe", "--tags", "--always"], capture_output=True, text=True)
        head = {"commit": p.stdout.strip(), "describe": d.stdout.strip()}
    summary = {
        "hermes": {"version": run.version.get("stdout", "").strip(), "checkout": head,
                   "endpoint": dig(run.attach, "result", "endpoint")},
        "scenarios": [r.to_json() for r in results],
        "probe_calls": run.calls,
        "paths": {"run": str(run.out), "hermes_checkout": str(run.checkout) if run.checkout else None,
                  "hermes_bin": None if run.checkout else str(Path(shutil.which(run.args.hermes_bin) or run.args.hermes_bin).resolve())},
    }
    (run.out / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False, default=str))
    lines = [f"# Hermes conformance run", "",
             f"- Hermes: `{(summary['hermes']['version'].splitlines() or [''])[0]}`",
             f"- Checkout: `{head.get('describe', '-')}` {head.get('commit', '')}",
             f"- Gateway code_sha: `{dig(summary, 'hermes', 'endpoint', 'code_sha')}`", ""]
    for r in results:
        j = r.to_json()
        lines.append(f"## {r.key}. {r.title} — {'PASS' if j['passed'] else 'FAIL'}")
        lines.append("")
        if r.error:
            lines.append(f"- ERROR: {r.error}")
        for c in r.checks:
            lines.append(f"- [{'x' if c['ok'] else ' '}] {c['what']}")
        for o in r.observations:
            lines.append(f"- observed: {o['what']}: `{json.dumps(o['value'], ensure_ascii=False, default=str)[:300]}`")
        lines.append("")
    (run.out / "summary.md").write_text("\n".join(lines))
    return summary


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--hermes-checkout", help="a hermes-agent git checkout (run through its scripts/run-in-hermes-env)")
    src.add_argument("--hermes-bin", help="an installed hermes executable")
    ap.add_argument("--hermes-python", help="a Python that can import tui_gateway (for the contract check)")
    ap.add_argument("--probe", default=str(REPO / "target" / "debug" / "kuvert-hermes-probe"))
    ap.add_argument("--out", help="run directory (default: conformance/hermes/runs/<time>)")
    ap.add_argument("--only", help="comma-separated scenario keys, e.g. A,B,Q")
    ap.add_argument("--no-plugin", action="store_true", help="do not install the kuvert-outbox plugin")
    ap.add_argument("--keep-home", action="store_true", help="keep HOME (only HERMES_HOME is isolated)")
    ap.add_argument("--keep-running", action="store_true", help="leave the gateway and terminals up afterwards")
    args = ap.parse_args()
    if not Path(args.probe).exists():
        sys.exit(f"probe not built: {args.probe} (cargo build -p kuvert-hermes --features probe)")
    for tool in ("tmux",):
        if not shutil.which(tool):
            sys.exit(f"{tool} is required")
    run = Run(args)
    only = set(args.only.split(",")) if args.only else None
    results = []
    try:
        run.setup()
        for key, title, fn in SCENARIOS:
            if only and key not in only:
                continue
            print(f"\n== {key}. {title}", flush=True)
            s = Scenario(run, key, title)
            try:
                fn(run, s)
            except Exception as exc:  # a scenario failing must not stop the others
                s.error = f"{type(exc).__name__}: {exc}"
                print(f"    [ERR ] {s.error}", flush=True)
                (run.out / f"error-{key}.txt").write_text(traceback.format_exc())
            results.append(s)
    finally:
        if not args.keep_running:
            run.teardown()
        if getattr(run, "version", None) is not None:
            write_summary(run, results)
    failed = [r.key for r in results if not r.to_json()["passed"]]
    print(f"\nsummary: {run.out / 'summary.md'}")
    print("all checks passed" if not failed else f"failed: {', '.join(failed)}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
