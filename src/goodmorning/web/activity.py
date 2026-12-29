"""Minimal activity metadata, without transcripts, mutations or inferred completion."""

import html
import inspect
import json
import time

from goodmorning.briefings.briefing_job import context_path
from goodmorning.briefings.briefing_stream import bounded_json

from .briefing_chat import parked_forms

ACTIVITY_PATH = r"/api/activity/(chat|job)/([a-f0-9]{32})"
ACTIVITY_POLL_TIMEOUT = 3


def _supports_timeout(func):
    try:
        params = inspect.signature(func).parameters.values()
    except (TypeError, ValueError):
        return False
    return any(
        p.kind == inspect.Parameter.VAR_KEYWORD or p.name == "timeout" for p in params
    )


DESK_SVG = '<img class="activity-desk-icon" src="/icons/gen-activity-desk.png" alt="" width="48" height="48" decoding="async">'


def snapshot(app, kind, identifier):
    item = app.chats.get(identifier) if kind == "chat" else app.job(identifier)
    mode = item["mode"] if kind == "chat" else item["kind"]

    def summary(state):
        return {
            "mode": mode,
            "state": state,
            **({"date": item["date"]} if kind == "job" else {}),
        }

    if item["state"] in ("complete", "superseded", "stopped"):
        return summary("idle")
    if kind == "job":
        valid_dates = app.dates() if callable(getattr(app, "dates", None)) else None
        if valid_dates is not None and item.get("date") not in valid_dates:
            return summary("idle")
    if kind == "job" and not item.get("session"):
        today = app.today() if callable(getattr(app, "today", None)) else None
        if today is not None and item.get("date") != today:
            created = item.get("created")
            if (
                not isinstance(created, (int, float))
                or time.time() - float(created) > 14_400
            ):
                return summary("idle")
        path = context_path(app.runtime, identifier)
        context = bounded_json(path, 300_000) if path.exists() else {}
        state = (
            "idle"
            if context.get("cancelled")
            else "waiting"
            if context.get("awaiting")
            else "working"
        )
        return summary(state)
    if item["state"] == "uncertain":
        return summary("uncertain")
    if not item.get("session"):
        return summary("working")
    try:
        if _supports_timeout(app.chamber.pending):
            forms, permissions = app.chamber.pending(
                item["session"], timeout=ACTIVITY_POLL_TIMEOUT
            )
        else:
            forms, permissions = app.chamber.pending(item["session"])
        receipts = item.get("replied_inputs", [])
        forms = [
            form for form in forms if "form:" + form["id"] not in receipts
        ] + parked_forms(item.get("questions", []))
        permissions = [
            permission
            for permission in permissions
            if "permission:" + permission["id"] not in receipts
        ]
        if _supports_timeout(app.chamber.control):
            state = app.chamber.control(
                "session.status",
                sessionId=item["session"],
                timeout=ACTIVITY_POLL_TIMEOUT,
            )["sessionStatus"]["type"]
        else:
            state = app.chamber.control("session.status", sessionId=item["session"])[
                "sessionStatus"
            ]["type"]
        state = (
            "waiting"
            if forms or permissions
            else "working"
            if item["state"] == "starting" or state in ("busy", "retry")
            else "idle"
            if state == "idle"
            else "uncertain"
        )
    except Exception:
        state = "unavailable"
    return summary(state)


def panel(source, hosts):
    if 'id="account-activity"' in source:
        return source
    origins = html.escape(json.dumps(["https://" + host for host in hosts]), quote=True)
    markup = (
        '<aside id="account-activity" hidden aria-live="polite" aria-label="Ongoing activity" data-origins="'
        + origins
        + '">'
        '<div id="activity-window"><div class="activity-window-header"><strong id="activity-heading">Your secretary</strong>'
        '<button id="activity-minimize" type="button" aria-label="Minimize activity" title="Minimize activity">'
        '<svg viewBox="0 0 20 20" width="16" height="16" aria-hidden="true"><path d="M5 10h10" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>'
        '</button></div><div id="activity-items"></div></div>'
        '<button id="activity-restore" type="button" hidden aria-label="Expand ongoing activity" aria-expanded="false" aria-controls="activity-window">'
        '<span class="activity-chip-light" aria-hidden="true"></span><span id="activity-summary"></span><span aria-hidden="true">↗</span></button>'
        '<template id="activity-desk-art">' + DESK_SVG + "</template></aside>"
    )
    source = source.replace("</header>", "</header>" + markup, 1)
    return source.replace(
        "</head>",
        '<link rel="stylesheet" href="/activity.css"><script src="/activity.js" defer></script></head>',
    )
