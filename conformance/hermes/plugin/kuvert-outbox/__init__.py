"""kuvert-outbox: the detection prototype that does not need kuvert to be running.

Each hook firing becomes one JSON line in ``outbox.jsonl`` next to this file, written and fsynced
before the hook returns. kuvert reads the file from its last offset when it starts and while it runs.
The plugin never answers anything and never blocks the agent beyond the append.
"""

import json
import os
import threading
import time
import uuid
from pathlib import Path

OUTBOX = Path(__file__).with_name("outbox.jsonl")
HOOKS = ("on_session_prompt", "on_session_prompt_settled", "on_session_end", "post_llm_call", "api_request_error")
_lock = threading.Lock()


def _append(hook_name, kwargs):
    row = {"hook_event_name": hook_name, "outbox_id": uuid.uuid4().hex, "at": time.time(), "kwargs": kwargs}
    line = json.dumps(row, default=str, ensure_ascii=False) + "\n"
    with _lock:
        fd = os.open(OUTBOX, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
        try:
            os.write(fd, line.encode())
            os.fsync(fd)
        finally:
            os.close(fd)


def _hook(hook_name):
    def callback(**kwargs):
        _append(hook_name, kwargs)
    return callback


def register(ctx):
    for name in HOOKS:
        ctx.register_hook(name, _hook(name))
