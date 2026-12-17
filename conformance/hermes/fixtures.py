#!/usr/bin/env python3
"""Copy recorded evidence from a conformance run into fixtures kuvert's tests read.

    python3 conformance/hermes/fixtures.py RUN_DIR conformance/hermes/fixtures/<hermes-version>

webhooks/<name>.json   one accepted webhook body per kind (what the receiver parses)
frames/<name>.json     one gateway exchange per method / outcome: the frame kuvert sent and the reply,
                       or a frame the gateway pushed (events, server requests)
Local paths are replaced: the run directory by "<run>", the Hermes checkout or executable the run
used by "<hermes>", and the home directory by "~". Nothing secret is recorded in the first place (the
webhook secret is a fixed test value and attach tickets never reach the frame log).
"""

import json
import re
import sys
from pathlib import Path

EVENTS = {"approval.request", "approval.settled", "message.complete", "session.info", "sessions.changed",
          "request.cancel", "clarify.request"}


REPLACEMENTS = []  # (local path, label), longest first


def redact_text(text):
    for path, label in REPLACEMENTS:
        text = text.replace(path, label)
    return text


def redact_cut(text):
    """Also replace a path a terminal or a summary cut short: any 5+ character prefix of a local path."""
    def one(m):
        for path, label in REPLACEMENTS:
            if path.startswith(m.group(0)):
                return label
        return m.group(0)
    return re.sub(r"/[^\s│`'\"]{4,}", one, redact_text(text))


def short_float(text):
    """Six decimals are plenty, and no fixture then holds a long digit run a secret scan flags."""
    return round(float(text), 6)


def redact(value):
    return json.loads(redact_text(json.dumps(value, ensure_ascii=False)), parse_float=short_float)


def webhook_name(row):
    d, s = row["delivery"], row["signal"]
    hook = d["hook_event_name"]
    extra = d.get("extra") or {}
    if hook == "on_session_prompt":
        return f"{hook}.{extra.get('kind', 'unknown')}"
    if hook == "on_session_prompt_settled":
        return f"{hook}.{extra.get('reason', 'unknown')}"
    if hook == "on_session_end":
        return f"{hook}.{s.get('outcome', 'unknown')}"
    if hook == "post_approval_response":
        return f"{hook}.{extra.get('choice', 'unknown')}"
    if hook == "on_session_open":
        return f"{hook}.{extra.get('reason', 'unknown')}"
    return hook


def main():
    run_dir, dest = Path(sys.argv[1]).resolve(), Path(sys.argv[2])
    paths = {str(run_dir): "<run>", str(Path.home()): "~"}
    recorded = json.loads((run_dir / "summary.json").read_text()).get("paths") or {}
    for key in ("hermes_checkout", "hermes_bin"):
        if recorded.get(key):
            paths[recorded[key]] = "<hermes>"
    REPLACEMENTS.extend(sorted(paths.items(), key=lambda kv: -len(kv[0])))
    (dest / "webhooks").mkdir(parents=True, exist_ok=True)
    (dest / "frames").mkdir(parents=True, exist_ok=True)

    seen = set()
    for line in (run_dir / "signals.jsonl").read_text().splitlines():
        row = json.loads(line)
        name = webhook_name(row)
        if name in seen:
            continue
        seen.add(name)
        body = {"delivery": redact(row["delivery"]), "kuvert_signal": redact(row["signal"])}
        (dest / "webhooks" / f"{name}.json").write_text(json.dumps(body, indent=2, ensure_ascii=False) + "\n")

    kept = set()
    for path in sorted((run_dir / "frames").glob("*.jsonl")):
        sent = {}
        for line in path.read_text().splitlines():
            rec = json.loads(line)
            frame = rec["frame"]
            fid = frame.get("id")
            if rec["dir"] == "out" and "method" in frame:
                sent[fid] = frame
                continue
            if rec["dir"] == "out":  # kuvert's reply to a server request
                name = "reply-to-server-request.error" if "error" in frame else "reply-to-server-request"
                exchange = {"sent": frame}
            elif frame.get("method") == "event":
                kind = frame["params"].get("type")
                if kind not in EVENTS:
                    continue
                name, exchange = f"event.{kind}", {"received": frame}
            elif isinstance(fid, str) and "method" in frame:
                name, exchange = f"server-request.{frame['method']}", {"received": frame}
            elif fid in sent:
                request = sent.pop(fid)
                outcome = "ok"
                if "error" in frame:
                    data = frame["error"].get("data") or {}
                    outcome = data.get("reason") or str(frame["error"].get("code"))
                elif isinstance(frame.get("result"), dict) and isinstance(frame["result"].get("status"), str):
                    outcome = frame["result"]["status"]
                elif request["method"] == "session.resume":
                    result = frame.get("result") or {}
                    if any(p.get("kind") == "approval" for p in result.get("prompts") or []):
                        outcome = "with-approval"
                    elif any(r.get("method") == "clarify" for r in result.get("open_requests") or []):
                        outcome = "with-clarify"
                name, exchange = f"{request['method']}.{outcome}", {"sent": request, "received": frame}
            else:
                continue
            name = re.sub(r"[^A-Za-z0-9_.-]", "_", name)
            if name in kept:
                continue
            kept.add(name)
            exchange["source"] = path.name
            (dest / "frames" / f"{name}.json").write_text(
                json.dumps(redact(exchange), indent=2, ensure_ascii=False) + "\n")
    (dest / "screens").mkdir(exist_ok=True)
    for path in sorted((run_dir / "screens").glob("*.txt")):
        text = redact_cut(path.read_text())
        (dest / "screens" / path.name).write_text("\n".join(l.rstrip() for l in text.splitlines()).strip("\n") + "\n")
    summary = redact_cut((run_dir / "summary.md").read_text())
    (dest / "summary.md").write_text(summary)
    print(f"{len(seen)} webhooks, {len(kept)} frames, screens and summary -> {dest}")


if __name__ == "__main__":
    main()
