"""clash status plugin for Hermes Agent.

Installed by clash into <hermes home>/plugins/clash-status/; Hermes loads it
once it is listed in plugins.enabled (`hermes plugins enable clash-status`).
The Hermes counterpart of status-hook.sh: it writes the same status files.
Contract: clash's docs/hooks.md ("Hermes sessions").

Hooks run in Hermes's gateway process, not in the session's own, so nothing
clash put in the session's environment is visible here: the session is named
by the title clash gave it (`clash:<clash id>`), read from Hermes's own store.
"""

import json
import os
import sqlite3
import time

DATA_DIR = "{DATA_DIR}"
TITLE_PREFIX = "clash:"

# Hermes id -> the id clash lists the conversation under (None: not a
# terminal session, so not clash's business). A root's title and source do
# not change, so the answer is stable.
_ids = {}


def _home():
    try:
        from hermes_constants import get_hermes_home

        return str(get_hermes_home())
    except Exception:
        return os.environ.get("HERMES_HOME") or os.path.expanduser("~/.hermes")


def _row_id(session_id):
    """Walk compression continuations back to the conversation's root."""
    if session_id in _ids:
        return _ids[session_id]
    db = os.path.join(_home(), "state.db")
    try:
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True, timeout=0.5)
    except Exception:
        return None
    try:
        # Hermes rewrites a `cli` row's source to `local` and keeps the surface
        # in created_source, a column older stores lack (hermes::rows_sql).
        cols = {r[1] for r in conn.execute("PRAGMA table_info(sessions)")}
        created = "s.created_source" if "created_source" in cols else "NULL"
        sid = session_id
        for _ in range(256):
            row = conn.execute(
                f"SELECT s.title, s.source, {created}, s.parent_session_id, p.end_reason "
                "FROM sessions s LEFT JOIN sessions p ON p.id = s.parent_session_id "
                "WHERE s.id = ?",
                (sid,),
            ).fetchone()
            if row is None:
                return None
            title, source, created_source, parent, parent_end = row
            if source == "local" and created_source == "cli":
                source = "cli"
            if parent and parent_end == "compression":
                sid = parent
                continue
            if title and title.startswith(TITLE_PREFIX) and len(title) > len(TITLE_PREFIX):
                result = title[len(TITLE_PREFIX):]
            elif source == "cli":
                result = sid
            else:
                result = None
            _ids[session_id] = result
            return result
    except Exception:
        return None
    finally:
        conn.close()
    return None


def _write(folder, session_id, content):
    """Write DATA_DIR/<folder>/<row id>; remove it when `content` is None."""
    row_id = _row_id(session_id) if session_id else None
    if not row_id or "/" in row_id:
        return
    path = os.path.join(DATA_DIR, folder, row_id)
    tmp = f"{path}.tmp.{os.getpid()}"
    try:
        if content is None:
            if os.path.exists(path):
                os.remove(path)
            return
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(tmp, "w") as f:
            json.dump({**content, "session_id": row_id}, f)
        os.replace(tmp, path)
    except Exception:
        # Best effort: a missed write costs a stale row, never the session.
        pass


def _on(status):
    def callback(session_id="", **_kwargs):
        _write("status", session_id, {"status": status})

    return callback


def _on_refused(session_id="", error=None, status_code=None, provider="",
                retryable=None, retry_count=None, max_retries=None, **_kwargs):
    """Note the request a turn stopped on; clash tells a usage limit from
    another error. One Hermes sends again is not the end of the turn."""
    if retryable and (retry_count or 0) + 1 < (max_retries or 1):
        return
    _write("limits", session_id, {
        "at": int(time.time() * 1000),
        "status_code": status_code,
        "provider": provider or "",
        "message": str((error or {}).get("message") or "")[:2000],
    })


def _on_answered(session_id="", **_kwargs):
    _write("limits", session_id, None)


def register(ctx):
    ctx.register_hook("on_session_open", _on("waiting"))
    ctx.register_hook("pre_llm_call", _on("thinking"))
    # Fires at the end of every turn (one run per message), not of the session.
    ctx.register_hook("on_session_end", _on("waiting"))
    ctx.register_hook("pre_approval_request", _on("prompting"))
    ctx.register_hook("post_approval_response", _on("thinking"))
    # A clarify/sudo/secret prompt blocks on the human like an approval does.
    ctx.register_hook("on_human_input_request", _on("prompting"))
    ctx.register_hook("on_human_input_resolved", _on("thinking"))
    ctx.register_hook("on_session_finalize", _on("idle"))
    ctx.register_hook("api_request_error", _on_refused)
    ctx.register_hook("post_api_request", _on_answered)
