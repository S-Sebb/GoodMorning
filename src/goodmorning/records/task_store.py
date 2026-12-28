"""Canonical actions and event drafts in the inbox transaction, never section tables."""

import contextlib
import datetime as dt
import hashlib
import json
import re
import sqlite3
import uuid
from calendar import monthrange
from pathlib import Path
from zoneinfo import ZoneInfo

SCHEMA = """
CREATE TABLE tasks (
    id TEXT PRIMARY KEY, source_entry_id TEXT NOT NULL REFERENCES entries(id),
    revision INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
    data TEXT NOT NULL);
CREATE INDEX task_sources ON tasks(source_entry_id);
CREATE TABLE task_occurrences (
    id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id),
    date TEXT NOT NULL, revision INTEGER NOT NULL, status TEXT NOT NULL,
    detail TEXT NOT NULL, UNIQUE(task_id,date));
CREATE INDEX IF NOT EXISTS task_occurrences_date_status ON task_occurrences(date,status);
CREATE TABLE task_events (
    seq INTEGER PRIMARY KEY, item_id TEXT NOT NULL, action TEXT NOT NULL,
    at TEXT NOT NULL, session TEXT NOT NULL, snapshot TEXT NOT NULL,
    request_key TEXT UNIQUE NOT NULL, fingerprint TEXT NOT NULL, receipt TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS task_events_action_seq ON task_events(action,seq);
CREATE INDEX IF NOT EXISTS task_events_item_action_seq ON task_events(item_id,action,seq);
CREATE TABLE event_drafts (
    id TEXT PRIMARY KEY, source_entry_id TEXT NOT NULL REFERENCES entries(id),
    revision INTEGER NOT NULL, data TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS event_drafts_sources ON event_drafts(source_entry_id);
"""
EXTRA_INDEXES = (
    (
        "task_occurrences_date_status",
        "CREATE INDEX IF NOT EXISTS task_occurrences_date_status ON task_occurrences(date,status)",
    ),
    (
        "task_events_action_seq",
        "CREATE INDEX IF NOT EXISTS task_events_action_seq ON task_events(action,seq)",
    ),
    (
        "task_events_item_action_seq",
        "CREATE INDEX IF NOT EXISTS task_events_item_action_seq ON task_events(item_id,action,seq)",
    ),
    (
        "event_drafts_sources",
        "CREATE INDEX IF NOT EXISTS event_drafts_sources ON event_drafts(source_entry_id)",
    ),
)
STATES = ("open", "partial", "blocked", "done", "cancelled")
FIELDS = {
    "title",
    "detail",
    "project",
    "optional",
    "priority",
    "status",
    "due_date",
    "due_at",
    "planned_date",
    "timezone",
    "repeat",
    "defer_until",
    "calendar_event_id",
    "when",
    "time_of_day",
    "follow_up",
    "work_kind",
    "due_soft",
    "kind",
    "trigger",
    "after",
    "notice",
    "extra",
    "display",
    "habit",
}
FLEXIBLE_FIELDS = {"anchor", "miss_policy", "weekly_cap", "nightly"}
TASK_ID_RE = r"(?:task|cu)_[0-9a-f]{16}"
DRAFT_FIELDS = {
    "title",
    "date",
    "timezone",
    "location",
    "detail",
    "confirmed_day",
    "state",
    "calendar_event_id",
    "event",
    "repeat",
    "notice",
    "extra",
    "display",
}
# Nudges, errands and reference notes are never completed: they surface or are retired.
# An errand is work the secretary itself does while writing the morning briefing.
UNCHECKED = ("nudge", "errand", "reference")
TIMING = (
    "planned_date",
    "due_date",
    "due_at",
    "repeat",
    "defer_until",
    "when",
    "time_of_day",
    "follow_up",
    "calendar_event_id",
    "after",
    "notice",
)
SERIES_LIMIT = 200
# A part of day sorts at its start: the hours the weather chart's morning, afternoon and evening use.
PARTS_OF_DAY = {"morning": 6 * 60, "afternoon": 12 * 60, "evening": 18 * 60}


def time_of_day(value):
    """A stored time of day if valid, else "" (untimed): "HH:MM" from 00:00 to 23:59 in ASCII digits,
    or a part of day. Readers use it too, so a bad or missing value never breaks a page or the widget."""
    import re

    if isinstance(value, str) and (
        value in PARTS_OF_DAY or re.fullmatch(r"(?:[01][0-9]|2[0-3]):[0-5][0-9]", value)
    ):
        return value
    return ""


def check_time_of_day(value):
    """When in the day the user does a to-do or habit: "HH:MM", a part of day, or "" for none.
    It only orders and labels the Today list; nothing is sent at that time."""
    if value != "" and not time_of_day(value):
        raise ValueError(
            'invalid_input: time_of_day is "HH:MM" (24-hour), "morning", "afternoon", "evening" or "" for none'
        )
    return value


def time_order(value):
    """Minutes from midnight for a time of day, a part of day at its start;
    None when untimed, missing (as in records saved before times existed) or invalid."""
    value = time_of_day(value)
    if not value:
        return None
    if value in PARTS_OF_DAY:
        return PARTS_OF_DAY[value]
    hours, minutes = value.split(":")
    return int(hours) * 60 + int(minutes)


def effective_repeat(task):
    """Repeat rule with read-side compatibility for retired follow_up='one-outstanding'."""
    rule = task.get("repeat")
    if not rule:
        return None
    if task.get("follow_up") == "one-outstanding" and not rule.get("miss_policy"):
        return {**rule, "miss_policy": "chase"}
    return rule


def is_flexible(rule):
    """True when a repeat rule re-anchors, chases misses, caps weekly count, or asks nightly on rest days."""
    if not isinstance(rule, dict):
        return False
    return (
        rule.get("anchor") == "last_completion"
        or rule.get("miss_policy") == "chase"
        or rule.get("weekly_cap") is not None
        or rule.get("nightly") == "always"
    )


def is_habit(task):
    """True for repeating actions marked as a habit, or flexible repeats unless habit is explicitly False."""
    if task.get("kind") in UNCHECKED or not task.get("repeat"):
        return False
    if "habit" in task:
        return bool(task["habit"])
    if task.get("follow_up") == "one-outstanding":
        return False
    return is_flexible(effective_repeat(task))


def _week_bounds(day):
    target = dt.date.fromisoformat(day)
    monday = target - dt.timedelta(days=target.weekday())
    return monday.isoformat(), (monday + dt.timedelta(days=6)).isoformat()


def _fixed_due_state(rule, day):
    """Return (day_is_due, latest_due_date_or_None) in O(1) modular arithmetic plus overrides."""
    start = dt.date.fromisoformat(rule["start"])
    stop_str = min(day, rule["until"]) if rule.get("until") else day
    target = dt.date.fromisoformat(stop_str)
    if target < start:
        return False, None
    excluded = set(rule.get("exclude", ()))
    included = [
        d
        for d in rule.get("include", ())
        if rule["start"] <= d <= stop_str and d not in excluded
    ]
    latest_included = max(included) if included else None
    day_included = day in included
    if "interval_days" in rule:
        step = rule["interval_days"]
        delta = (target - start).days
        day_on_rule = day == stop_str and delta % step == 0 and day not in excluded
        cursor = target - dt.timedelta(days=delta % step)
        while cursor >= start and cursor.isoformat() in excluded:
            cursor -= dt.timedelta(days=step)
        latest_rule = cursor.isoformat() if cursor >= start else None
    else:
        weekdays = set(rule["weekdays"])
        day_on_rule = (
            day == stop_str and target.weekday() in weekdays and day not in excluded
        )
        cursor = target
        latest_rule = None
        while cursor >= start:
            if cursor.weekday() in weekdays:
                iso = cursor.isoformat()
                if iso not in excluded:
                    latest_rule = iso
                    break
            cursor -= dt.timedelta(days=1)
    if latest_rule is None:
        latest = latest_included
    elif latest_included is None:
        latest = latest_rule
    else:
        latest = max(latest_rule, latest_included)
    return (day_on_rule or day_included), latest


def _fixed_due_dates(rule, day):
    start = dt.date.fromisoformat(rule["start"])
    stop_str = min(day, rule["until"]) if rule.get("until") else day
    target = dt.date.fromisoformat(stop_str)
    if target < start:
        return []
    excluded = set(rule.get("exclude", []))
    included = {d for d in rule.get("include", []) if rule["start"] <= d <= stop_str}
    if "interval_days" in rule:
        step = rule["interval_days"]
        dates = set(included)
        cursor = start
        while cursor <= target:
            dates.add(cursor.isoformat())
            cursor += dt.timedelta(days=step)
        return sorted(dates - excluded)
    dates = {
        d.isoformat()
        for d in (
            start + dt.timedelta(days=n) for n in range((target - start).days + 1)
        )
        if d.weekday() in rule["weekdays"]
    } | included
    return sorted(dates - excluded)


def _next_after_last(rule, last_done):
    base = dt.date.fromisoformat(last_done)
    excluded = set(rule.get("exclude", []))
    if "interval_days" in rule:
        cursor = base + dt.timedelta(days=rule["interval_days"])
        while cursor.isoformat() in excluded:
            cursor += dt.timedelta(days=rule["interval_days"])
        return cursor.isoformat()
    cursor = base + dt.timedelta(days=1)
    for _ in range(366):
        if cursor.weekday() in rule["weekdays"] and cursor.isoformat() not in excluded:
            return cursor.isoformat()
        cursor += dt.timedelta(days=1)
    return cursor.isoformat()


def category(task):
    """Code-owned category from explicit kind and timing fields; storage never trusts a label."""
    if task.get("kind") in UNCHECKED:
        return task["kind"]
    if task.get("repeat"):
        return "habit" if is_habit(task) else "routine"
    if task.get("planned_date"):
        return "day"
    if task.get("due_date") and not task.get("due_soft"):
        return "deadline"
    return "project" if task.get("project") else "anytime"


def chasing(task, day):
    """A one-off follow-up is due every day from its start until it is closed."""
    if task.get("follow_up") != "until-done" or task["status"] in ("done", "cancelled"):
        return False
    return day >= (
        task.get("planned_date") or task.get("defer_until") or task["created_at"][:10]
    )


def series_days(rule, first, last):
    """Weekday series of a recurring TBC appointment, bounded and exclusion-aware."""
    start = max(dt.date.fromisoformat(rule["start"]), dt.date.fromisoformat(first))
    stop = (
        dt.date.fromisoformat(min(last, rule["until"]))
        if rule.get("until")
        else dt.date.fromisoformat(last)
    )
    days = []
    while start <= stop and len(days) < SERIES_LIMIT:
        if start.weekday() in rule["weekdays"] and start.isoformat() not in rule.get(
            "exclude", []
        ):
            days.append(start.isoformat())
        start += dt.timedelta(days=1)
    return days


def check_notice(value, event=False):
    """Advance notice for a dated item: from how many days before its day the
    morning and the evening briefing show it, and whether it can be done early."""
    if value is None:
        return
    keys = {"morning", "evening"} | (set() if event else {"early"})
    if not isinstance(value, dict) or not value or set(value) - keys:
        raise ValueError(
            "invalid_input: notice is {morning?: days, evening?: days"
            + ("" if event else ", early?: boolean")
            + "}"
        )
    for key in ("morning", "evening"):
        if key in value and (type(value[key]) is not int or not 0 <= value[key] <= 60):
            raise ValueError(
                "invalid_input: notice days are integers 0..60 (morning 0 = on the day; evening 1 = the night before, 0 = never)"
            )
    if "early" in value and type(value["early"]) is not bool:
        raise ValueError("invalid_input: notice.early must be boolean")


def encode(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def date(value):
    if not isinstance(value, str) or dt.date.fromisoformat(value).isoformat() != value:
        raise ValueError("invalid_date: use YYYY-MM-DD")
    return value


def checked(value, maximum=5000, empty=True):
    from .inbox_store import check_text

    return check_text(value, maximum, "task field", empty)


def validate(data, *, draft=False):
    if not isinstance(data, dict) or set(data) - (DRAFT_FIELDS if draft else FIELDS):
        raise ValueError("invalid_input: unsupported task or event-draft fields")
    out = dict(data)
    for key in ("title", "detail", "project", "location", "calendar_event_id"):
        if key in out:
            checked(out[key], 600 if key == "title" else 5000, key != "title")
    if "extra" in out:
        checked(
            out["extra"], 2000
        )  # The secretary's own notes for next time; never shown as the item's text.
    if out.get("display") is not None:
        from .display import check

        out["display"] = check(out["display"], "draft" if draft else "task", out)
    elif "display" in out:
        out.pop("display")
    for key in ("date", "planned_date", "due_date", "defer_until"):
        if out.get(key):
            date(out[key])
        elif key in out and out[key] != "":
            raise ValueError("invalid_date: unset dates use an empty string")
    if out.get("timezone"):
        checked(out["timezone"], 160, False)
        ZoneInfo(out["timezone"])
    elif "timezone" in out and out["timezone"] != "":
        raise ValueError("invalid_input: unset timezone uses an empty string")
    for key in ("optional", "confirmed_day", "due_soft"):
        if key in out and type(out[key]) is not bool:
            raise ValueError("invalid_input: optional/confirmed_day must be boolean")
    if "habit" in out and type(out["habit"]) is not bool:
        raise ValueError("invalid_input: habit must be boolean")
    if draft:
        if out.get("state", "needs-details") not in (
            "tentative",
            "needs-details",
            "ready-for-confirmation",
            "converted",
            "withdrawn",
        ):
            raise ValueError("invalid_input: unknown event draft state")
        if out.get("confirmed_day") and not (out.get("date") and out.get("timezone")):
            raise ValueError(
                "invalid_input: confirmed appointment day needs date and timezone"
            )
        # Schedule shows only needs-details drafts as TBC; a tentative one would vanish.
        if out.get("confirmed_day") and out.get("state") == "tentative":
            raise ValueError(
                "invalid_input: a confirmed appointment day uses state needs-details; tentative means the day is not agreed"
            )
        if "event" in out:
            from goodmorning.calendar.calendar_store import normalize

            out["event"] = normalize(out["event"])
        if out.get("state") == "ready-for-confirmation" and not out.get("event"):
            raise ValueError(
                "invalid_input: ready draft needs explicit event endpoints"
            )
        if out.get("repeat"):
            rule = out["repeat"]
            if (
                not isinstance(rule, dict)
                or set(rule) - {"weekdays", "start", "until", "exclude"}
                or "weekdays" not in rule
                or not out.get("confirmed_day")
                or rule.get("start") != out.get("date")
            ):
                raise ValueError(
                    "invalid_input: an appointment series needs a confirmed first date, start equal to date, and weekdays"
                )
            validate({"repeat": rule, "timezone": out["timezone"]})
        elif "repeat" in out and out["repeat"] is not None:
            raise ValueError("invalid_input: unset recurrence uses null")
        check_notice(out.get("notice"), event=True)
        return out
    kind = out.get("kind", "")
    if kind not in ("", *UNCHECKED):
        raise ValueError(
            "invalid_input: kind must be empty (action), nudge, errand or reference"
        )
    if kind and out.get("status", "open") not in ("open", "cancelled"):
        raise ValueError(
            "invalid_input: nudges, errands and reference notes are open or cancelled, never completed"
        )
    if kind == "reference":
        if not out.get("trigger") or any(out.get(key) for key in TIMING):
            raise ValueError(
                "invalid_input: a reference note needs a trigger and no dates, repeats or conditions"
            )
    if "trigger" in out:
        checked(out["trigger"], 300, kind != "reference")
        if out["trigger"] and kind != "reference":
            raise ValueError("invalid_input: only reference notes have a trigger")
    if kind in ("nudge", "errand") and any(
        out.get(key) for key in ("due_date", "due_at", "due_soft", "follow_up", "after")
    ):
        raise ValueError(
            "invalid_input: a nudge or errand has no deadline, follow-up or dependency"
        )
    if out.get("after"):
        import re

        if (
            not isinstance(out["after"], str)
            or not re.fullmatch(TASK_ID_RE, out["after"])
            or out.get("planned_date")
            or out.get("repeat")
        ):
            raise ValueError(
                "invalid_input: after links an undated step to the task ID it waits for"
            )
    if out.get("status", "open") not in STATES or out.get("priority", "") not in (
        "",
        "high",
        "normal",
        "low",
    ):
        raise ValueError("invalid_input: unknown action status or explicit priority")
    if out.get("due_at"):
        checked(out["due_at"], 100, False)
        value = dt.datetime.fromisoformat(out["due_at"])
        if value.utcoffset() is None or not out.get("timezone"):
            raise ValueError(
                "invalid_input: deadline timestamp needs offset and timezone"
            )
        local = value.astimezone(ZoneInfo(out["timezone"])).date().isoformat()
        if out.get("due_date") and out["due_date"] != local:
            raise ValueError("invalid_input: deadline date disagrees with timestamp")
        out["due_date"] = local
    elif "due_at" in out and out["due_at"] != "":
        raise ValueError("invalid_input: unset deadline timestamp uses an empty string")
    if out.get("repeat"):
        rule = out["repeat"]
        modes = {"weekdays", "monthdays", "interval_days", "dates", "event_subject"}
        if (
            not isinstance(rule, dict)
            or set(rule)
            - (
                modes
                | {
                    "start",
                    "until",
                    "exclude",
                    "include",
                    "offset_days",
                    "every_months",
                }
                | FLEXIBLE_FIELDS
            )
            or "start" not in rule
            or len(set(rule) & modes) != 1
        ):
            raise ValueError(
                "invalid_input: recurrence needs start and exactly one of weekdays, monthdays, interval_days, dates or event_subject"
            )
        if set(rule) & FLEXIBLE_FIELDS:
            if "interval_days" not in rule and "weekdays" not in rule:
                raise ValueError(
                    "invalid_input: flexible repeat options (anchor, miss_policy, weekly_cap, nightly) apply only to interval_days or weekdays"
                )
            if "anchor" in rule and rule["anchor"] not in ("fixed", "last_completion"):
                raise ValueError(
                    "invalid_input: anchor must be fixed or last_completion"
                )
            if "miss_policy" in rule and rule["miss_policy"] not in ("fixed", "chase"):
                raise ValueError("invalid_input: miss_policy must be fixed or chase")
            if "weekly_cap" in rule:
                cap = rule["weekly_cap"]
                if cap is not None and (type(cap) is not int or not 1 <= cap <= 7):
                    raise ValueError("invalid_input: weekly_cap must be 1..7 or null")
            if "nightly" in rule and rule["nightly"] not in ("due_only", "always"):
                raise ValueError("invalid_input: nightly must be due_only or always")
        if "event_subject" in rule:
            checked(rule["event_subject"], 200, False)
            if (
                type(rule.get("offset_days", 0)) is not int
                or not -14 <= rule.get("offset_days", 0) <= 0
            ):
                raise ValueError(
                    "invalid_input: offset_days is an integer from -14 to 0 (days before the appointment)"
                )
        elif "offset_days" in rule:
            raise ValueError(
                "invalid_input: offset_days applies only to event_subject preparation"
            )
        if "weekdays" in rule:
            weekdays = rule["weekdays"]
            if (
                not isinstance(weekdays, list)
                or not 1 <= len(weekdays) <= 7
                or any(type(d) is not int or not 0 <= d <= 6 for d in weekdays)
                or len(set(weekdays)) != len(weekdays)
            ):
                raise ValueError(
                    "invalid_input: weekdays are distinct integers 0=Monday..6=Sunday"
                )
        if "monthdays" in rule:
            monthdays = rule["monthdays"]
            if (
                not isinstance(monthdays, list)
                or not 1 <= len(monthdays) <= 31
                or any(type(d) is not int or not 1 <= d <= 31 for d in monthdays)
                or len(set(monthdays)) != len(monthdays)
            ):
                raise ValueError("invalid_input: monthdays are distinct integers 1..31")
        if "every_months" in rule and (
            "monthdays" not in rule
            or type(rule["every_months"]) is not int
            or not 1 <= rule["every_months"] <= 24
        ):
            raise ValueError(
                "invalid_input: every_months is an integer 1..24 used with monthdays"
            )
        if "interval_days" in rule and (
            type(rule["interval_days"]) is not int
            or not 1 <= rule["interval_days"] <= 366
        ):
            raise ValueError("invalid_input: interval_days must be an integer 1..366")
        for field in ("dates", "exclude", "include"):
            if field in rule:
                values = rule[field]
                if (
                    not isinstance(values, list)
                    or not values
                    or len(values) > 1000
                    or any(not isinstance(v, str) for v in values)
                    or len(set(values)) != len(values)
                ):
                    raise ValueError(
                        "invalid_input: recurrence dates must be distinct date strings, at most 1000"
                    )
                for value in values:
                    date(value)
        date(rule["start"])
        if rule.get("until") and date(rule["until"]) < rule["start"]:
            raise ValueError("invalid_input: recurrence end precedes start")
        if not out.get("timezone") or out.get("planned_date"):
            raise ValueError(
                "invalid_input: recurrence needs timezone and no single planned_date"
            )
    elif "repeat" in out and out["repeat"] is not None:
        raise ValueError("invalid_input: unset recurrence uses null")
    if "time_of_day" in out:
        check_time_of_day(out["time_of_day"])
    if out.get("when"):
        rule = out["when"]
        import re

        if (
            not isinstance(rule, dict)
            or set(rule)
            - {
                "morning_before",
                "unless_experiment_plan",
                "unless_timed_plan",
                "planned_task_id",
                "custom_rule_id",
            }
            or not out.get("timezone")
        ):
            raise ValueError(
                "invalid_input: unsupported reminder condition or missing timezone"
            )
        if "custom_rule_id" in rule:
            if (
                not isinstance(rule["custom_rule_id"], str)
                or not re.fullmatch(TASK_ID_RE, rule["custom_rule_id"])
                or "planned_task_id" in rule
                or out.get("repeat")
                or out.get("planned_date")
            ):
                raise ValueError(
                    "invalid_input: linked planned-day reminder needs one task ID and no separate schedule"
                )
            rule = {k: v for k, v in rule.items() if k != "custom_rule_id"}
            rule["planned_task_id"] = out["when"]["custom_rule_id"]
            out["when"] = rule
        if "morning_before" in rule and (
            not isinstance(rule["morning_before"], str)
            or not re.fullmatch(r"(?:[01]\d|2[0-3]):[0-5]\d", rule["morning_before"])
        ):
            raise ValueError("invalid_input: morning_before must be HH:MM")
        for field in ("unless_experiment_plan", "unless_timed_plan"):
            if field in rule and type(rule[field]) is not bool:
                raise ValueError("invalid_input: plan suppression must be boolean")
        if "planned_task_id" in rule:
            if (
                not isinstance(rule["planned_task_id"], str)
                or not re.fullmatch(TASK_ID_RE, rule["planned_task_id"])
                or out.get("repeat")
                or out.get("planned_date")
            ):
                raise ValueError(
                    "invalid_input: linked planned-day reminder needs a task ID and no separate schedule"
                )
    elif "when" in out and out["when"] is not None:
        raise ValueError("invalid_input: unset condition uses null")
    if out.get("work_kind", "") not in ("", "experiment"):
        raise ValueError("invalid_input: work_kind must be empty or experiment")
    if out.get("follow_up", "") not in ("", "one-outstanding", "until-done"):
        raise ValueError("invalid_input: follow_up must be empty or until-done")
    if out.get("follow_up") == "one-outstanding":
        if not (out.get("repeat") or {}).get("interval_days"):
            raise ValueError(
                "invalid_input: one-outstanding follow-up requires an interval_days rule"
            )
        out["repeat"] = {**out["repeat"], "miss_policy": "chase"}
        out.pop("follow_up", None)
        out.setdefault("habit", False)
    if out.get("follow_up") == "until-done" and out.get("repeat"):
        raise ValueError(
            "invalid_input: until-done follows up a one-off action; a repeat has its own occurrences"
        )
    flexible = is_flexible(out.get("repeat"))
    if flexible and kind:
        raise ValueError(
            "invalid_input: flexible habit schedules apply only to actions, not nudges, errands or reference notes"
        )
    if flexible:
        # Omitting habit on a flexible repeat defaults to True; explicit False stays False (e.g. chasing chores).
        out.setdefault("habit", True)
    elif out.get("habit") is True:
        if kind or not out.get("repeat"):
            raise ValueError(
                "invalid_input: habit requires a repeating action (empty kind and repeat set)"
            )
    elif "habit" in out:
        out.pop("habit")
    if out.get("calendar_event_id"):
        import re

        if not re.fullmatch("[0-9a-f]{16}", out["calendar_event_id"]):
            raise ValueError("invalid_input: calendar link needs a saved event ID")
    check_notice(out.get("notice"))
    if out.get("notice") and (
        kind
        or not (out.get("planned_date") or out.get("repeat") or out.get("due_date"))
    ):
        raise ValueError(
            "invalid_input: notice applies to a dated action (planned_date, repeat or due_date)"
        )
    return out


def defaults(title, project=""):
    return {
        "title": title,
        "detail": "",
        "project": project,
        "optional": False,
        "priority": "",
        "status": "open",
        "due_date": "",
        "due_at": "",
        "planned_date": "",
        "timezone": "",
        "repeat": None,
        "defer_until": "",
        "calendar_event_id": "",
    }


def default_title(raw, limit=280):
    """Deterministic fallback title when the secretary supplies no revised summary.

    Collapses whitespace, strips trailing periods, capitalizes the first letter and
    truncates cleanly. Semantic rewrites (imperative verb, specific object, useful
    detail) remain the secretary's job per docs/tasks.md; this only stops
    the worst verbatim artifacts such as trailing periods and lowercase starts.
    """
    collapsed = " ".join((raw or "").split())
    if not collapsed:
        return collapsed
    text = collapsed[:limit].rstrip()
    text = text.rstrip(".").rstrip()
    if not text:
        return collapsed[:limit].rstrip()
    first = next((c for c in text if c.isalpha()), "")
    if first and first.islower():
        index = text.index(first)
        text = text[:index] + first.upper() + text[index + 1 :]
    return text


def occurrence_id(identifier, day):
    return "oc_" + hashlib.sha256((identifier + "\0" + day).encode()).hexdigest()[:16]


def planned_on(task, day, event_days=()):
    """A planned date, never an actual off-cadence report, qualifies a linked reminder.

    event_days holds the local dates of approved appointments for an event_subject
    rule; the caller reads them from the calendar."""
    if task["planned_date"] == day:
        return True
    rule = task["repeat"]
    if (
        not rule
        or day < rule["start"]
        or (rule.get("until") and day > rule["until"])
        or day in rule.get("exclude", [])
    ):
        return False
    target = dt.date.fromisoformat(day)
    if day in rule.get("include", []):
        return True
    if "weekdays" in rule:
        return target.weekday() in rule["weekdays"]
    if "monthdays" in rule:
        # A day the month lacks (31 in November) falls on that month's last day.
        # every_months counts from start's month: 2 from November is Nov, Jan, Mar...
        start = dt.date.fromisoformat(rule["start"])
        if ((target.year - start.year) * 12 + target.month - start.month) % rule.get(
            "every_months", 1
        ):
            return False
        last = monthrange(target.year, target.month)[1]
        return (
            target.day in rule["monthdays"]
            or target.day == last
            and any(d > last for d in rule["monthdays"])
        )
    if "interval_days" in rule:
        return (target - dt.date.fromisoformat(rule["start"])).days % rule[
            "interval_days"
        ] == 0
    if "event_subject" in rule:
        return (
            target - dt.timedelta(days=rule.get("offset_days", 0))
        ).isoformat() in event_days
    return day in rule["dates"]


def linked(db, data, identifier):
    """A dependency names another saved action; a step never waits for itself."""
    if data.get("after"):
        if (
            data["after"] == identifier
            or not db.execute(
                "SELECT 1 FROM tasks WHERE id=?", (data["after"],)
            ).fetchone()
        ):
            raise ValueError("invalid_input: after must name another saved task")


def capture(db, entry, payload, now):
    """Called inside InboxStore.mutate: raw input, action and receipt commit together."""
    if payload["kind"] == "todo":
        fields = payload.get("task", {})
        if fields.get("status", "open") != "open":
            raise ValueError("confirmation_required: capture cannot assert completion")
        summary = payload.get("summary") or default_title(payload["raw"])
        data = validate({**defaults(summary, payload.get("project", "")), **fields})
        identifier = "task_" + uuid.uuid4().hex[:16]
        linked(db, data, identifier)
        db.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?)",
            (identifier, entry, 1, now, now, encode(data)),
        )
        if not payload.get("also"):
            return {"task_id": identifier}
        siblings = [
            capture(
                db,
                entry,
                {
                    "kind": "todo",
                    "raw": payload["raw"],
                    "project": payload.get("project", ""),
                    "task": fields,
                },
                now,
            )["task_id"]
            for fields in payload["also"]
        ]
        return {"task_id": identifier, "task_ids": [identifier, *siblings]}
    if payload["kind"] == "event_proposal":
        if payload.get("draft", {}).get("state") in ("converted", "withdrawn"):
            raise ValueError("invalid_input: new event proposal cannot be closed")
        data = validate(
            {
                "title": payload.get("summary") or default_title(payload["raw"]),
                "date": "",
                "timezone": "",
                "location": "",
                "detail": "",
                "confirmed_day": False,
                "state": "needs-details",
                "calendar_event_id": "",
                **payload.get("draft", {}),
            },
            draft=True,
        )
        identifier = "draft_" + uuid.uuid4().hex[:16]
        db.execute(
            "INSERT INTO event_drafts VALUES (?,?,?,?)",
            (identifier, entry, 1, encode(data)),
        )
        return {"draft_id": identifier}
    return {}


class TaskStore:
    def __init__(self, inbox):
        self.inbox, self.db = inbox, inbox.db
        self._event_days = {}
        self._cache = None
        self._cache_depth = 0
        if inbox.version != 2:
            raise ValueError(
                "migration_required: use task --migrate --confirm after reviewing its dry run"
            )

    @contextlib.contextmanager
    def read_cache(self):
        """Re-entrant read-view cache: preload tasks & occurrences once per read view."""
        if self._cache_depth == 0:
            tasks_list = []
            tasks_by_id = {}
            for row in self.db.execute("SELECT * FROM tasks ORDER BY rowid"):
                item = dict(row)
                item.update(json.loads(item.pop("data")))
                item["category"] = category(item)
                tasks_list.append(item)
                tasks_by_id[item["id"]] = item
            occ_by_id = {}
            occ_by_task_date = {}
            occ_resolved_by_task = {}
            occ_by_date = {}
            for row in self.db.execute("SELECT * FROM task_occurrences ORDER BY rowid"):
                occ = {
                    "id": row["id"],
                    "task_id": row["task_id"],
                    "date": row["date"],
                    "revision": row["revision"],
                    "status": row["status"],
                    "detail": row["detail"],
                }
                occ_by_id[occ["id"]] = occ
                occ_by_task_date[(occ["task_id"], occ["date"])] = occ
                occ_by_date.setdefault(occ["date"], []).append(occ)
                if occ["status"] in ("done", "cancelled"):
                    occ_resolved_by_task.setdefault(occ["task_id"], []).append(
                        (occ["date"], occ["status"])
                    )
            for entries in occ_resolved_by_task.values():
                if len(entries) > 1:
                    entries.sort(key=lambda pair: pair[0])
            self._cache = {
                "tasks_list": tasks_list,
                "tasks_by_id": tasks_by_id,
                "occ_by_id": occ_by_id,
                "occ_by_task_date": occ_by_task_date,
                "occ_resolved_by_task": occ_resolved_by_task,
                "occ_by_date": occ_by_date,
                "reminder": {},
            }
        self._cache_depth += 1
        try:
            yield self._cache
        finally:
            self._cache_depth -= 1
            if self._cache_depth == 0:
                self._cache = None

    def occurrence_for(self, task_id, day):
        if self._cache is not None:
            occ = self._cache["occ_by_task_date"].get((task_id, day))
            return dict(occ) if occ is not None else None
        row = self.db.execute(
            "SELECT * FROM task_occurrences WHERE task_id=? AND date=?",
            (task_id, day),
        ).fetchone()
        return dict(row) if row is not None else None

    def event_days(self, task):
        """Local dates of approved appointments named by a preparation rule, read once per rule."""
        rule = task.get("repeat") or {}
        if "event_subject" not in rule:
            return ()
        key = (
            rule["event_subject"].casefold(),
            rule["start"],
            rule.get("until", ""),
            task["timezone"],
        )
        if key not in self._event_days:
            days = set()
            path = Path(self.inbox.directory) / "calendar.sqlite"
            if path.is_symlink():
                raise ValueError(
                    "unsafe_path: preparation links must use this runtime calendar"
                )
            if path.exists():
                from goodmorning.calendar.calendar_store import CalendarStore, endpoints

                zone = ZoneInfo(task["timezone"])
                first = dt.datetime.combine(
                    dt.date.fromisoformat(rule["start"]), dt.time(), zone
                )
                last = (
                    dt.datetime.combine(
                        dt.date.fromisoformat(rule["until"]), dt.time(), zone
                    )
                    + dt.timedelta(days=15)
                    if rule.get("until")
                    else first + dt.timedelta(days=740)
                )
                calendar = CalendarStore(str(path), readonly=True)
                try:
                    for event in calendar.query(first, last, limit=-1):
                        if (
                            event.get("status") != "cancelled"
                            and event["subject"].strip().casefold() == key[0].strip()
                        ):
                            days.add(
                                endpoints(event, zone)[0]
                                .astimezone(zone)
                                .date()
                                .isoformat()
                            )
                finally:
                    calendar.close()
            self._event_days[key] = days
        return self._event_days[key]

    def repeat_due(self, task, day):
        """Code-owned due decision for a repeating action (including flexible habits)."""
        date(day)
        if task["status"] in ("done", "cancelled"):
            return {
                "due": False,
                "reason": "closed",
                "weekly_count": 0,
                "last_done": None,
                "next_due": "",
            }
        rule = effective_repeat(task)
        if not rule or ("interval_days" not in rule and "weekdays" not in rule):
            due = planned_on(task, day, self.event_days(task))
            return {
                "due": due,
                "reason": "due" if due else "off_cadence",
                "weekly_count": 0,
                "last_done": None,
                "next_due": day if due else "",
            }
        if day < rule["start"]:
            return {
                "due": False,
                "reason": "before_start",
                "weekly_count": 0,
                "last_done": None,
                "next_due": rule["start"],
            }
        if rule.get("until") and day > rule["until"]:
            return {
                "due": False,
                "reason": "after_until",
                "weekly_count": 0,
                "last_done": None,
                "next_due": "",
            }
        if self._cache is not None:
            occ_rows = self._cache["occ_resolved_by_task"].get(task["id"], ())
        else:
            occ_rows = self.db.execute(
                "SELECT date, status FROM task_occurrences WHERE task_id=? AND status IN ('done', 'cancelled') ORDER BY date",
                (task["id"],),
            ).fetchall()
        done_dates_list = [row[0] for row in occ_rows if row[1] == "done"]
        done_dates = set(done_dates_list)
        cancelled_dates = {row[0] for row in occ_rows if row[1] == "cancelled"}
        resolved_dates = {d for d in (done_dates | cancelled_dates) if d <= day}
        week_start, week_end = _week_bounds(day)
        weekly_count = sum(week_start <= d <= week_end for d in done_dates_list)
        last_done = done_dates_list[-1] if done_dates_list else None
        last_resolved = max(resolved_dates) if resolved_dates else None
        cap = rule.get("weekly_cap")
        if cap is not None and weekly_count >= cap:
            return {
                "due": False,
                "reason": "weekly_cap_reached",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": "",
            }
        if day in rule.get("exclude", []):
            return {
                "due": False,
                "reason": "off_cadence",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": "",
            }
        if day in cancelled_dates:
            return {
                "due": False,
                "reason": "cancelled",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": "",
            }
        if day in rule.get("include", []):
            if day in done_dates:
                return {
                    "due": False,
                    "reason": "already_done",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": day,
                }
            return {
                "due": True,
                "reason": "due",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": day,
            }
        anchor = rule.get("anchor", "fixed")
        miss_policy = rule.get("miss_policy", "fixed")
        if anchor == "last_completion" and last_done:
            nxt = _next_after_last(rule, last_done)
            if last_resolved and last_resolved >= nxt and last_resolved != last_done:
                nxt = _next_after_last(rule, last_resolved)
            while nxt in cancelled_dates:
                nxt = _next_after_last(rule, nxt)
            if day < nxt:
                return {
                    "due": False,
                    "reason": "waiting_gap",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": nxt,
                }
            if day == nxt:
                return {
                    "due": True,
                    "reason": "due",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": nxt,
                }
            if miss_policy == "chase":
                return {
                    "due": True,
                    "reason": "chasing_missed",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": nxt,
                }
            day_due, latest_fixed = _fixed_due_state(rule, day)
            if day_due and day not in done_dates:
                return {
                    "due": True,
                    "reason": "due",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": day,
                }
            return {
                "due": False,
                "reason": "off_cadence",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": latest_fixed if latest_fixed else nxt,
            }
        day_due, latest_fixed = _fixed_due_state(rule, day)
        if day_due:
            if day in done_dates:
                return {
                    "due": False,
                    "reason": "already_done",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": day,
                }
            return {
                "due": True,
                "reason": "due",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": day,
            }
        if miss_policy == "chase" and latest_fixed:
            if not (last_resolved and last_resolved >= latest_fixed):
                return {
                    "due": True,
                    "reason": "chasing_missed",
                    "weekly_count": weekly_count,
                    "last_done": last_done,
                    "next_due": latest_fixed,
                }
        if day in done_dates:
            return {
                "due": False,
                "reason": "already_done",
                "weekly_count": weekly_count,
                "last_done": last_done,
                "next_due": latest_fixed if latest_fixed else rule["start"],
            }
        return {
            "due": False,
            "reason": "off_cadence",
            "weekly_count": weekly_count,
            "last_done": last_done,
            "next_due": latest_fixed if latest_fixed else rule["start"],
        }

    def show(self, identifier, draft=False):
        if not draft and self._cache is not None:
            item = self._cache["tasks_by_id"].get(identifier)
            if item is None:
                raise ValueError("not_found: task/event draft does not exist")
            return item
        row = self.db.execute(
            "SELECT * FROM " + ("event_drafts" if draft else "tasks") + " WHERE id=?",
            (identifier,),
        ).fetchone()
        if row is None:
            raise ValueError("not_found: task/event draft does not exist")
        item = dict(row)
        item.update(json.loads(item.pop("data")))
        if not draft:
            item["category"] = category(item)
        return item

    def all(self, draft=False):
        if not draft and self._cache is not None:
            yield from self._cache["tasks_list"]
            return
        table = "event_drafts" if draft else "tasks"
        for row in self.db.execute("SELECT * FROM " + table + " ORDER BY rowid"):
            item = dict(row)
            item.update(json.loads(item.pop("data")))
            if not draft:
                item["category"] = category(item)
            yield item

    def search(self, text, offset=0, limit=7):
        """Live tasks and event drafts whose current wording contains every word of TEXT, any case."""
        from .inbox_store import check_text

        terms = check_text(text, 280, "search", False).casefold().split()

        def strings(value):
            if isinstance(value, dict):
                for nested in value.values():
                    yield from strings(nested)
            elif isinstance(value, str):
                yield value

        matches = []
        for draft in (False, True):
            for item in self.all(draft):
                if (
                    item.get("state", "needs-details") in ("converted", "withdrawn")
                    if draft
                    else item.get("status", "open") in ("done", "cancelled")
                ):
                    continue
                wording = "\n".join(
                    [
                        *(
                            item.get(k, "")
                            for k in ("title", "detail", "trigger", "location")
                        ),
                        *strings(item.get("display")),
                    ]
                ).casefold()
                if all(term in wording for term in terms):
                    detail = item.get("detail", "")
                    matches.append(
                        {
                            "id": item["id"],
                            "draft": draft,
                            "revision": item["revision"],
                            "source_entry_id": item["source_entry_id"],
                            "title": item["title"],
                            "detail": detail
                            if len(detail) <= 240
                            else detail[:239] + "…",
                            "detail_chars": len(detail),
                            **(
                                {
                                    "state": item.get("state", "needs-details"),
                                    "date": item.get("date", ""),
                                }
                                if draft
                                else {
                                    "status": item.get("status", "open"),
                                    "category": item["category"],
                                }
                            ),
                        }
                    )
        end = offset + limit
        return {
            "items": matches[offset:end],
            "total": len(matches),
            "next_offset": end if end < len(matches) else None,
        }

    def occurrence(self, task, day):
        date(day)
        identifier = occurrence_id(task["id"], day)
        if self._cache is not None:
            row = self._cache["occ_by_id"].get(identifier)
        else:
            row = self.db.execute(
                "SELECT * FROM task_occurrences WHERE id=?", (identifier,)
            ).fetchone()
        if row:
            return dict(
                row
            )  # A confirmed report survives later rescheduling/recurrence edits.
        rule = effective_repeat(task)
        if is_flexible(rule):
            matches = self.repeat_due(task, day)["due"]
        else:
            matches = planned_on(task, day, self.event_days(task))
        when = task.get("when") or {}
        parent = when.get("planned_task_id") or when.get("custom_rule_id")
        if parent:
            try:
                source = self.show(parent)
            except ValueError:
                matches = False
            else:
                if is_flexible(effective_repeat(source)):
                    matches = self.repeat_due(source, day)["due"]
                else:
                    matches = source["status"] != "cancelled" and planned_on(
                        source, day, self.event_days(source)
                    )
        if not matches and task.get("kind") != "nudge" and chasing(task, day):
            matches = True
        if not matches:
            raise ValueError("unknown_occurrence: day is not agreed or recurring work")
        return {
            "id": identifier,
            "task_id": task["id"],
            "date": day,
            "revision": 0,
            "status": task["status"],
            "detail": "",
        }

    def adopt(self, identifier, expected, payload, session, key, now):
        checked(session, 200, False)
        checked(key, 240, False)
        if (
            not isinstance(payload, dict)
            or "tasks" not in payload
            or set(payload) - {"tasks", "replace"}
            or not isinstance(payload["tasks"], list)
            or not 1 <= len(payload["tasks"]) <= 50
        ):
            raise ValueError(
                "invalid_input: adoption needs tasks, an explicit list of 1..50 actions"
            )
        digest = hashlib.sha256(
            encode([identifier, expected, payload, session]).encode()
        ).hexdigest()
        with self.inbox.transaction():
            previous = self.db.execute(
                "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
                (key,),
            ).fetchone()
            if previous:
                if previous["fingerprint"] != digest:
                    raise ValueError("request_conflict: key belongs to different input")
                return {**json.loads(previous["receipt"]), "replayed": True}
            if self.db.execute(
                "SELECT 1 FROM events WHERE request_key=?", (key,)
            ).fetchone():
                raise ValueError("request_conflict: key belongs to capture")
            current = self.inbox.show(identifier)
            if current["revision"] != expected or current["kind"] not in (
                "idea",
                "project_update",
                "todo",
            ):
                raise ValueError(
                    "write_conflict: read the current idea/project report before adopting"
                )
            if current["needs_review"] or current["status"] != "pending":
                raise ValueError(
                    "unreviewed_details: reconcile input or reuse existing adopted tasks"
                )
            if current["questions"]:
                raise ValueError(
                    "unresolved_questions: reconcile saved questions before adopting actions"
                )
            replacements = payload.get("replace", [])
            if (
                not isinstance(replacements, list)
                or (current["kind"] == "todo" and not replacements)
                or (current["kind"] != "todo" and replacements)
            ):
                raise ValueError(
                    "scope_required: splitting a TODO needs exact replace task IDs/revisions"
                )
            seen = set()
            for target in replacements:
                if (
                    not isinstance(target, dict)
                    or set(target) != {"id", "revision"}
                    or target["id"] in seen
                ):
                    raise ValueError(
                        "invalid_input: replace needs distinct task IDs and revisions"
                    )
                original = self.show(target["id"])
                if (
                    original["source_entry_id"] != identifier
                    or original["revision"] != target["revision"]
                    or original["status"] in ("done", "cancelled")
                ):
                    raise ValueError(
                        "write_conflict: replacement scope changed or includes another/completed task"
                    )
                seen.add(target["id"])
            for fields in payload["tasks"]:
                validate(fields)
            for identifier_to_replace in seen:
                original = self.show(identifier_to_replace)
                fields = {k: v for k, v in original.items() if k in FIELDS}
                fields["status"] = "cancelled"  # Superseded, not completed or deleted.
                self.db.execute(
                    "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
                    (now, encode(fields), identifier_to_replace),
                )
            tasks = [
                capture(
                    self.db,
                    identifier,
                    {
                        "kind": "todo",
                        "raw": current["summary"],
                        "project": current["project"],
                        "task": fields,
                    },
                    now,
                )["task_id"]
                for fields in payload["tasks"]
            ]
            self.db.execute(
                "UPDATE entries SET status='confirmed',revision=revision+1 WHERE id=?",
                (identifier,),
            )
            result = {
                "saved": True,
                "id": identifier,
                "revision": expected + 1,
                "task_ids": tasks,
            }
            self.db.execute(
                "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
                (
                    identifier,
                    "adopt",
                    now,
                    session,
                    encode(payload),
                    key,
                    digest,
                    encode(result),
                ),
            )
            return result

    def rename_project(self, payload, session, key, now):
        """Give every to-do and capture with one project label the new name, then move the project's memory entry with them.

        A rename is not activity: `updated_at` stays, so tonight's tidy and the stale checks keep each to-do's dates. It never
        starts an entry, so a forgotten project stays forgotten."""
        from goodmorning.runtime_files import runtime_lock

        from .memory import WAIT, load, project_name, rename, renamed
        from .memory import key as same

        if not isinstance(payload, dict) or set(payload) != {"from", "to"}:
            raise ValueError(
                'invalid_input: supply {"from": the current project name, "to": the new name}'
            )
        old, new = project_name(payload["from"]), project_name(payload["to"])
        checked(session, 200, False)
        checked(key, 240, False)
        digest = hashlib.sha256(
            encode(["rename-project", payload, session]).encode()
        ).hexdigest()
        with runtime_lock(self.inbox.directory, "memory.lock", WAIT):
            with self.inbox.transaction(start_projects=False):
                previous = self.db.execute(
                    "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
                    (key,),
                ).fetchone()
                if previous:
                    if previous["fingerprint"] != digest:
                        raise ValueError(
                            "request_conflict: key belongs to different input"
                        )
                    return {**json.loads(previous["receipt"]), "replayed": True}
                if self.db.execute(
                    "SELECT 1 FROM events WHERE request_key=?", (key,)
                ).fetchone():
                    raise ValueError("request_conflict: key belongs to capture")
                renamed(
                    load(self.inbox.directory), old, new
                )  # project_exists before anything is renamed
                count = 0
                for identifier, raw in self.db.execute(
                    "SELECT id,data FROM tasks"
                ).fetchall():
                    task = json.loads(raw)
                    if (
                        task.get("project")
                        and same(task["project"]) == same(old)
                        and task["project"] != new
                    ):
                        self.db.execute(
                            "UPDATE tasks SET revision=revision+1,data=? WHERE id=?",
                            (encode({**task, "project": new}), identifier),
                        )
                        count += 1
                for identifier, project in self.db.execute(
                    "SELECT id,project FROM entries WHERE project!=''"
                ).fetchall():
                    if same(project) == same(old) and project != new:
                        self.db.execute(
                            "UPDATE entries SET project=?,revision=revision+1 WHERE id=?",
                            (new, identifier),
                        )
                result = {"saved": True, "project": new, "tasks": count}
                self.db.execute(
                    "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
                    (
                        "project",
                        "rename-project",
                        now,
                        session,
                        encode(payload),
                        key,
                        digest,
                        encode(result),
                    ),
                )
            rename(self.inbox.directory, old, new, locked=True)
        return result

    def convert(self, runtime, identifier, expected, payload, session, key, now):
        """Persist conversion intent, use stable calendar identity, then finalize the receipt."""
        from goodmorning.calendar.calendar_store import CalendarStore, normalize
        from goodmorning.runtime_files import calendar_path

        checked(session, 200, False)
        checked(key, 240, False)
        if not isinstance(payload, dict) or set(payload) != {"event"}:
            raise ValueError(
                "invalid_input: conversion needs an explicitly confirmed event"
            )
        event = normalize(payload["event"])
        path = calendar_path(runtime)
        if not path.is_file() or path.is_symlink():
            raise ValueError("setup_required: existing authorized calendar is required")
        digest = hashlib.sha256(
            encode([identifier, expected, payload, session]).encode()
        ).hexdigest()
        with self.inbox.transaction():
            previous = self.db.execute(
                "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
                (key,),
            ).fetchone()
            if previous:
                if previous["fingerprint"] != digest:
                    raise ValueError(
                        "request_conflict: key belongs to different conversion"
                    )
                receipt = json.loads(previous["receipt"])
                if receipt["saved"]:
                    return {**receipt, "replayed": True}
            else:
                if self.db.execute(
                    "SELECT 1 FROM events WHERE request_key=?", (key,)
                ).fetchone():
                    raise ValueError("request_conflict: key belongs to capture")
                draft = self.show(identifier, True)
                if draft["revision"] != expected or draft["state"] in (
                    "converted",
                    "withdrawn",
                ):
                    raise ValueError(
                        "write_conflict: draft changed; inspect its current state"
                    )
                if self.db.execute(
                    "SELECT 1 FROM task_events WHERE item_id=? AND action='convert-pending'",
                    (identifier,),
                ).fetchone():
                    raise ValueError(
                        "outcome_unknown: resume the original conversion key/input, not another operation"
                    )
                self.db.execute(
                    "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
                    (
                        identifier,
                        "convert-pending",
                        now,
                        session,
                        encode(payload),
                        key,
                        digest,
                        encode({"saved": False}),
                    ),
                )
        series = self.show(identifier, True).get("repeat")
        calendar = CalendarStore(str(path))
        try:
            if series:
                event_id = calendar.add_many(
                    self.series_events(identifier, series, event), session
                )[0]
            else:
                event_id = calendar.add(event, actor=session, external_id=identifier)
        finally:
            calendar.close()
        with self.inbox.transaction():
            draft = self.show(identifier, True)
            if draft["revision"] != expected:
                raise ValueError(
                    "outcome_unknown: calendar saved but draft changed; inspect before finalizing"
                )
            data = {k: v for k, v in draft.items() if k in DRAFT_FIELDS}
            data.update(state="converted", calendar_event_id=event_id)
            self.db.execute(
                "UPDATE event_drafts SET revision=revision+1,data=? WHERE id=?",
                (encode(data), identifier),
            )
            result = {
                "saved": True,
                "id": identifier,
                "revision": expected + 1,
                "calendar_event_id": event_id,
            }
            self.db.execute(
                "UPDATE task_events SET action='convert',receipt=? WHERE request_key=?",
                (encode(result), key),
            )
            return result

    def series_events(self, identifier, series, event):
        """The confirmed first class sets the wall-clock time for every remaining date."""
        if event["all_day"] or not series.get("until"):
            raise ValueError(
                "clarification_required: a weekly appointment series needs a confirmed time and end date before calendar conversion"
            )
        draft = self.show(identifier, True)
        zone = ZoneInfo(event.get("timezone") or draft["timezone"])
        start = dt.datetime.fromisoformat(event["start"]).astimezone(zone)
        length = dt.datetime.fromisoformat(event["end"]) - dt.datetime.fromisoformat(
            event["start"]
        )
        if start.date().isoformat() != draft["date"]:
            raise ValueError(
                "invalid_input: the confirmed time must be for the first class date"
            )
        items = []
        for day in series_days(series, draft["date"], series["until"]):
            begin = dt.datetime.combine(dt.date.fromisoformat(day), start.time(), zone)
            items.append(
                (
                    {
                        **event,
                        "start": begin.isoformat(),
                        "end": (begin + length).isoformat(),
                    },
                    identifier + "@" + day,
                )
            )
        return items

    def _already_done(self, selection, task, occ_row, day):
        """True when a newer revision only reflects this task already being marked done for `day`."""
        if task["revision"] <= selection["revision"]:
            return False
        if "text" in selection and task["title"] != selection["text"]:
            return False
        if "project" in selection and task["project"] != selection["project"]:
            return False
        if "category" in selection and task["category"] != selection["category"]:
            return False
        if task["repeat"]:
            return occ_row is not None and occ_row["status"] == "done"
        if task["status"] != "done":
            return False
        if occ_row is not None:
            return occ_row["status"] == "done"
        # One-off task closed without a day-specific occurrence (e.g. via chat):
        # accept only if it was not recorded as done on a different day.
        other_done = self.db.execute(
            "SELECT 1 FROM task_occurrences WHERE task_id=? AND date!=? AND status='done' LIMIT 1",
            (task["id"], day),
        ).fetchone()
        return other_done is None

    def _resolve_completion(self, selection, day, now):
        task = self.show(selection["task_id"])
        if task.get("kind") in UNCHECKED:
            raise ValueError(
                "invalid_input: nudges, errands and reference notes are never ticked off"
            )
        allow_actual = bool(
            selection.get("actual")
            or selection.get("rest_day")
            or selection.get("custom")
        )
        if allow_actual:
            date(day)
            reported = dt.datetime.fromisoformat(now)
            if task.get("timezone"):
                reported = reported.astimezone(ZoneInfo(task["timezone"]))
            if day > reported.date().isoformat():
                raise ValueError(
                    "invalid_date: future work cannot already be completed"
                )
        if task["status"] == "cancelled":
            raise ValueError("write_conflict: planned task changed; refresh feedback")
        occ_row = self.db.execute(
            "SELECT * FROM task_occurrences WHERE task_id=? AND date=?",
            (task["id"], day),
        ).fetchone()
        try:
            occ = self.occurrence(task, day)
        except ValueError:
            if not allow_actual:
                raise
            occ = {
                "id": occurrence_id(task["id"], day),
                "revision": 0,
                "status": task["status"],
            }
        selection_id = selection["id"]
        # Deploy-window compat: map pre-migration cuoc_<16hex>_<YYYYMMDD> IDs to the unified occurrence_id.
        legacy_match = (
            re.fullmatch(r"cuoc_([0-9a-f]{16})_([0-9]{8})", selection_id)
            if isinstance(selection_id, str)
            else None
        )
        if legacy_match:
            hex_id, ymd = legacy_match.groups()
            legacy_day = f"{ymd[:4]}-{ymd[4:6]}-{ymd[6:8]}"
            if task["id"] == f"cu_{hex_id}" and legacy_day == day:
                selection_id = occurrence_id(task["id"], day)
        if selection_id != occ["id"] or occ["status"] == "cancelled":
            raise ValueError(
                "unknown_occurrence: complete only exact planned occurrences"
            )
        if task["revision"] != selection["revision"]:
            if self._already_done(selection, task, occ_row, day):
                return task, occ, True
            raise ValueError("write_conflict: planned task changed; refresh feedback")
        return task, occ, False

    def plan_complete_day(self, selections, day, session, key, now, details):
        """Validate selected completions without mutating; call inside a write transaction for atomicity."""
        checked(session, 200, False)
        checked(key, 240, False)
        checked(details)
        digest = hashlib.sha256(
            encode([selections, day, session, details]).encode()
        ).hexdigest()
        previous = self.db.execute(
            "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
            (key,),
        ).fetchone()
        if previous:
            if previous["fingerprint"] != digest:
                raise ValueError("request_conflict: feedback input changed")
            return {
                "replayed": True,
                "receipt": {**json.loads(previous["receipt"]), "replayed": True},
            }
        resolved = [
            self._resolve_completion(selection, day, now) for selection in selections
        ]
        return {
            "replayed": False,
            "selections": selections,
            "resolved": resolved,
            "session": session,
            "key": key,
            "details": details,
            "digest": digest,
        }

    def _stamp_completion_occurrence(self, task_id, task_timezone, now):
        """Ensure a completed one-off task has a 'done' occurrence row for its completion briefing day."""
        from goodmorning.briefings.briefing_day import briefing_day
        from goodmorning.runtime_files import profile_fields

        if self.db.execute(
            "SELECT 1 FROM task_occurrences WHERE task_id=? AND status='done' LIMIT 1",
            (task_id,),
        ).fetchone():
            return
        zone = task_timezone or profile_fields(self.inbox.directory).get("timezone", "")
        completion_day = briefing_day(zone, dt.datetime.fromisoformat(now))
        occ_id = occurrence_id(task_id, completion_day)
        existing = self.db.execute(
            "SELECT revision FROM task_occurrences WHERE id=?", (occ_id,)
        ).fetchone()
        rev = (existing["revision"] if existing else 0) + 1
        self.db.execute(
            "INSERT INTO task_occurrences VALUES (?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET "
            "revision=excluded.revision,status=excluded.status,detail=excluded.detail",
            (occ_id, task_id, completion_day, rev, "done", ""),
        )

    def _clear_completion_occurrences(self, task_id, new_status="open"):
        """Clear 'done' occurrences when a one-off task is reopened or cancelled."""
        self.db.execute(
            "UPDATE task_occurrences SET revision=revision+1,status=?,detail='' "
            "WHERE task_id=? AND status='done'",
            (new_status, task_id),
        )

    def complete_one_off(self, task, now):
        """Mark a non-repeating task done inside an active transaction and stamp its completion day."""
        if task.get("repeat"):
            raise ValueError(
                "occurrence_required: use task --report for one recurring day"
            )
        data = {k: v for k, v in task.items() if k in FIELDS}
        if "time_of_day" in data:
            data["time_of_day"] = time_of_day(data["time_of_day"])
        data["status"] = "done"
        data = validate(data)
        self.db.execute(
            "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
            (now, encode(data), task["id"]),
        )
        if task["status"] != "done":
            self._stamp_completion_occurrence(task["id"], data.get("timezone", ""), now)

    def reopen_one_off(self, task, now):
        """Reopen a completed non-repeating task inside an active transaction and clear its 'done' occurrences."""
        data = {k: v for k, v in task.items() if k in FIELDS}
        if "time_of_day" in data:
            data["time_of_day"] = time_of_day(data["time_of_day"])
        data["status"] = "open"
        data = validate(data)
        self.db.execute(
            "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
            (now, encode(data), task["id"]),
        )
        self._clear_completion_occurrences(task["id"], "open")

    def apply_complete_day(self, plan, day, now):
        """Apply a plan produced by `plan_complete_day` inside the caller's write transaction."""
        if plan["replayed"]:
            return plan["receipt"]
        for task, occ, already_done in plan["resolved"]:
            if not already_done:
                self.done(task, occ, day, now)
            elif (
                not task["repeat"]
                and not self.db.execute(
                    "SELECT 1 FROM task_occurrences WHERE task_id=? AND status='done' LIMIT 1",
                    (task["id"],),
                ).fetchone()
            ):
                occ_id = occurrence_id(task["id"], day)
                existing = self.db.execute(
                    "SELECT revision FROM task_occurrences WHERE id=?", (occ_id,)
                ).fetchone()
                rev = (existing["revision"] if existing else 0) + 1
                self.db.execute(
                    "INSERT INTO task_occurrences VALUES (?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET "
                    "revision=excluded.revision,status=excluded.status,detail=excluded.detail",
                    (occ_id, task["id"], day, rev, "done", ""),
                )
        result = {"saved": True, "completed": [s["id"] for s in plan["selections"]]}
        self.db.execute(
            "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
            (
                "feedback:" + day,
                "feedback",
                now,
                plan["session"],
                encode({"selected": plan["selections"], "details": plan["details"]}),
                plan["key"],
                plan["digest"],
                encode(result),
            ),
        )
        return result

    def complete_day(
        self, selections, day, session, key, now, details, *, dry_run=False
    ):
        """One browser receipt: exact planned or explicitly selected actual-day completions."""
        if dry_run:
            plan = self.plan_complete_day(selections, day, session, key, now, details)
            if plan["replayed"]:
                return plan["receipt"]
            return {"saved": False, "completed": [s["id"] for s in selections]}
        with self.inbox.transaction():
            plan = self.plan_complete_day(selections, day, session, key, now, details)
            return self.apply_complete_day(plan, day, now)

    def offer_tidy(self, offered, day, session, now):
        """Record the items tonight's tidy-up shows: shown counts as asked, even if the check-in is never saved."""
        date(day)
        ids = [item["id"] for item in offered]
        digest = hashlib.sha256(encode([ids, day]).encode()).hexdigest()
        with self.inbox.transaction():
            self.db.execute(
                "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?) "
                "ON CONFLICT(request_key) DO NOTHING",
                (
                    "tidy:" + day,
                    "tidy-offer",
                    now,
                    session,
                    encode({"offered": ids}),
                    "tidy-offer:" + day,
                    digest,
                    encode({}),
                ),
            )

    def tidy_changed(self, offered, answers, key):
        """Answered items changed elsewhere since the tidy-up was shown: the newer change wins, so their answer is skipped."""
        return [
            item["id"]
            for item in offered
            if answers.get(item["id"]) in ("snooze", "done", "drop")
            and not self.db.execute(
                "SELECT 1 FROM task_events WHERE request_key=?",
                (key + ":" + item["id"],),
            ).fetchone()
            and self.show(item["id"])["revision"] != item["revision"]
        ]

    def tidy(self, offered, answers, day, session, key, now):
        """One evening tidy-up: apply each chosen answer, then record what was asked, even when every item was skipped.

        "keep" and "later" change nothing; the record alone keeps them out of later tidy-ups."""
        date(day)
        answers_map = {item["id"]: answers.get(item["id"], "") for item in offered}
        digest = hashlib.sha256(
            encode([answers_map, day, session]).encode()
        ).hexdigest()
        previous = self.db.execute(
            "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
            (key,),
        ).fetchone()
        if previous:
            if previous["fingerprint"] != digest:
                raise ValueError("request_conflict: tidy-up input changed")
            return {**json.loads(previous["receipt"]), "replayed": True}
        changed = []
        for item in offered:
            choice, item_key = answers_map[item["id"]], key + ":" + item["id"]
            if choice not in ("snooze", "drop", "done"):
                continue
            try:
                if choice == "snooze":
                    later = (
                        dt.date.fromisoformat(day) + dt.timedelta(days=7)
                    ).isoformat()
                    self.mutate(
                        item["id"],
                        item["revision"],
                        {"defer_until": later},
                        session,
                        item_key,
                        now,
                    )
                elif choice == "drop":
                    self.mutate(
                        item["id"],
                        item["revision"],
                        {"status": "cancelled"},
                        session,
                        item_key,
                        now,
                    )
                elif choice == "done":
                    self.mutate(
                        item["id"],
                        item["revision"],
                        {"status": "done", "confirmed_completion": True},
                        session,
                        item_key,
                        now,
                        day=day,
                        actual=True,
                    )
            except ValueError as error:
                if str(error).startswith("write_conflict: task/draft revision changed"):
                    changed.append(item["id"])
                    continue
                raise
        with self.inbox.transaction():
            previous = self.db.execute(
                "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
                (key,),
            ).fetchone()
            if previous:
                if previous["fingerprint"] != digest:
                    raise ValueError("request_conflict: tidy-up input changed")
                return {**json.loads(previous["receipt"]), "replayed": True}
            result = {"saved": True, "answers": answers_map, "changed": changed}
            self.db.execute(
                "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
                (
                    "tidy:" + day,
                    "tidy",
                    now,
                    session,
                    encode({"answers": answers_map}),
                    key,
                    digest,
                    encode(result),
                ),
            )
            return result

    def done(self, task, occ, day, now):
        """The check-in's Done: that day's occurrence, and a one-off task as a whole."""
        self.db.execute(
            "INSERT INTO task_occurrences VALUES (?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET "
            "revision=excluded.revision,status=excluded.status,detail=excluded.detail",
            (occ["id"], task["id"], day, occ["revision"] + 1, "done", ""),
        )
        data = {k: v for k, v in task.items() if k in FIELDS}
        if not task["repeat"]:
            data["status"] = "done"
        self.db.execute(
            "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
            (now, encode(data), task["id"]),
        )

    def tick(self, identifier, expected, day, done, session, key, now, *, today=None):
        """One Schedule tap. Done means the check-in's Done. When the task is unchanged since the
        previous tap, the opposite tap restores exactly what that tap replaced; otherwise not
        done reopens the day (and a one-off task)."""
        checked(session, 200, False)
        checked(key, 240, False)
        date(day)
        if today is not None:
            date(today)
        digest = hashlib.sha256(
            encode([identifier, expected, day, done, session]).encode()
        ).hexdigest()
        with self.inbox.transaction():
            previous = self.db.execute(
                "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
                (key,),
            ).fetchone()
            if previous:
                if previous["fingerprint"] != digest:
                    raise ValueError(
                        "request_conflict: request key belongs to different input"
                    )
                return {**json.loads(previous["receipt"]), "replayed": True}
            if self.db.execute(
                "SELECT 1 FROM events WHERE request_key=?", (key,)
            ).fetchone():
                raise ValueError("request_conflict: request key belongs to a capture")
            task = self.show(identifier)
            if task["revision"] != expected:
                raise ValueError("write_conflict: task changed; refresh the schedule")
            if task["category"] in UNCHECKED:
                raise ValueError(
                    "invalid_input: nudges, errands and reference notes are never ticked off"
                )
            if task["repeat"] and task["status"] in ("done", "cancelled"):
                raise ValueError(
                    "write_conflict: closed recurring task cannot be ticked"
                )
            if today is None and not task["repeat"]:
                from goodmorning.briefings.briefing_day import briefing_day
                from goodmorning.runtime_files import profile_fields

                zone = task.get("timezone") or profile_fields(self.inbox.directory).get(
                    "timezone", ""
                )
                today = briefing_day(zone, dt.datetime.fromisoformat(now))
            last = self.db.execute(
                "SELECT snapshot,receipt FROM task_events WHERE item_id=? AND action='tick' "
                "ORDER BY seq DESC LIMIT 1",
                (identifier,),
            ).fetchone()
            undo = (
                json.loads(last["snapshot"])
                if last and json.loads(last["receipt"])["revision"] == expected
                else None
            )
            if undo and (undo["done"] == done or task["repeat"] and undo["day"] != day):
                undo = None
            if is_habit(task) and done:
                reported = dt.datetime.fromisoformat(now)
                if task.get("timezone"):
                    reported = reported.astimezone(ZoneInfo(task["timezone"]))
                if day > reported.date().isoformat():
                    raise ValueError(
                        "invalid_date: future work cannot already be completed"
                    )
            try:
                occ = self.occurrence(task, day)
            except ValueError:
                if undo:
                    occ = {
                        "id": occurrence_id(identifier, day),
                        "task_id": identifier,
                        "date": day,
                        "revision": 0,
                        "status": "open" if done else "done",
                        "detail": "",
                    }
                elif is_habit(task) and done:
                    occ = {
                        "id": occurrence_id(identifier, day),
                        "task_id": identifier,
                        "date": day,
                        "revision": 0,
                        "status": "open",
                        "detail": "",
                    }
                else:
                    raise
            already = occ["status"] == "done" or (
                not task["repeat"] and task["status"] == "done"
            )
            if occ["status"] == "cancelled" or already == done:
                raise ValueError(
                    "write_conflict: the day already has that state; refresh the schedule"
                )
            if undo:
                target = undo["day"]
            elif not task["repeat"] and done and today and day < today:
                target = today
            else:
                target = day
            row = self.db.execute(
                "SELECT * FROM task_occurrences WHERE task_id=? AND date=?",
                (identifier, target),
            ).fetchone()
            if (
                not undo
                and not done
                and not task["repeat"]
                and (not row or row["status"] != "done")
            ):
                done_row = self.db.execute(
                    "SELECT * FROM task_occurrences WHERE task_id=? AND status='done' ORDER BY date DESC LIMIT 1",
                    (identifier,),
                ).fetchone()
                if done_row:
                    target = done_row["date"]
                    row = done_row
            before = {
                "day": target,
                "done": done,
                "status": task["status"],
                "occurrence": dict(row) if row else None,
            }
            data = {k: v for k, v in task.items() if k in FIELDS}
            if undo:
                saved = undo["occurrence"]
                if saved:
                    self.db.execute(
                        "INSERT INTO task_occurrences VALUES (?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET "
                        "revision=excluded.revision,status=excluded.status,detail=excluded.detail",
                        (
                            saved["id"],
                            identifier,
                            target,
                            (row["revision"] if row else 0) + 1,
                            saved["status"],
                            saved["detail"],
                        ),
                    )
                else:
                    self.db.execute(
                        "DELETE FROM task_occurrences WHERE task_id=? AND date=?",
                        (identifier, target),
                    )
                data["status"] = undo["status"]
                self.db.execute(
                    "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
                    (now, encode(data), identifier),
                )
            elif done:
                target_occ = (
                    dict(row)
                    if row
                    else {
                        "id": occurrence_id(identifier, target),
                        "task_id": identifier,
                        "date": target,
                        "revision": 0,
                        "status": task["status"],
                        "detail": "",
                    }
                )
                self.done(task, target_occ, target, now)
            else:
                if not task["repeat"]:
                    self.db.execute(
                        "UPDATE task_occurrences SET revision=revision+1,status='open',detail='' "
                        "WHERE task_id=? AND status='done'",
                        (identifier,),
                    )
                    if task["status"] == "done":
                        data["status"] = "open"
                elif row:
                    if is_flexible(effective_repeat(task)):
                        self.db.execute(
                            "DELETE FROM task_occurrences WHERE id=?",
                            (row["id"],),
                        )
                    else:
                        self.db.execute(
                            "UPDATE task_occurrences SET revision=revision+1,status='open',detail='' WHERE id=?",
                            (row["id"],),
                        )
                self.db.execute(
                    "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
                    (now, encode(data), identifier),
                )
            result = {
                "saved": True,
                "id": identifier,
                "revision": expected + 1,
                "occurrence_id": occurrence_id(identifier, target),
                "done": done,
            }
            self.db.execute(
                "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
                (
                    identifier,
                    "tick",
                    now,
                    session,
                    encode(before),
                    key,
                    digest,
                    encode(result),
                ),
            )
            return result

    def mutate(
        self,
        identifier,
        expected,
        payload,
        session,
        key,
        now,
        *,
        day=None,
        draft=False,
        actual=False,
    ):
        if not isinstance(payload, dict) or not payload:
            raise ValueError("invalid_input: nonempty update required")
        checked(session, 200, False)
        checked(key, 240, False)
        data = dict(payload)
        if isinstance(data.get("display"), dict):
            data["display"] = {
                k: v for k, v in data["display"].items() if k != "source"
            }  # New wording is fingerprinted afresh.
        confirmed = data.pop("confirmed_completion", False)
        if type(confirmed) is not bool:
            raise ValueError(
                "confirmation_required: confirmed_completion must be boolean"
            )
        if (
            type(actual) is not bool
            or actual
            and (not day or draft or data.get("status") != "done" or not confirmed)
        ):
            raise ValueError(
                "confirmation_required: an actual-date report requires confirmed completion and its actual day"
            )
        fingerprint = [identifier, expected, payload, session, day, draft]
        if actual:
            fingerprint.append(
                True
            )  # Keep existing non-actual retry fingerprints compatible.
        digest = hashlib.sha256(encode(fingerprint).encode()).hexdigest()
        with self.inbox.transaction():
            previous = self.db.execute(
                "SELECT fingerprint,receipt FROM task_events WHERE request_key=?",
                (key,),
            ).fetchone()
            if previous:
                if previous["fingerprint"] != digest:
                    raise ValueError(
                        "request_conflict: request key belongs to different input"
                    )
                return {**json.loads(previous["receipt"]), "replayed": True}
            if self.db.execute(
                "SELECT 1 FROM events WHERE request_key=?", (key,)
            ).fetchone():
                raise ValueError("request_conflict: request key belongs to a capture")
            current = self.show(identifier, draft)
            if (
                draft
                and self.db.execute(
                    "SELECT 1 FROM task_events WHERE item_id=? AND action='convert-pending'",
                    (identifier,),
                ).fetchone()
            ):
                raise ValueError(
                    "outcome_unknown: reconcile pending calendar conversion before editing this draft"
                )
            if expected != current["revision"]:
                raise ValueError(
                    "write_conflict: task/draft revision changed; reread and reconcile"
                )
            if data.get("status") == "done" and not confirmed:
                raise ValueError(
                    "confirmation_required: completion requires actual user confirmation"
                )
            if day:
                if current.get("kind") in UNCHECKED:
                    raise ValueError(
                        "invalid_input: nudges, errands and reference notes have no occurrence reports; cancel them instead"
                    )
                if current["status"] == "cancelled" or (
                    current.get("repeat") and current["status"] == "done"
                ):
                    raise ValueError(
                        "write_conflict: closed task cannot gain occurrence reports"
                    )
                if (
                    draft
                    or set(data) - {"status", "detail"}
                    or data.get("status") not in STATES
                ):
                    raise ValueError(
                        "invalid_input: occurrence report needs status and optional detail"
                    )
                if actual:
                    date(day)
                    reported = dt.datetime.fromisoformat(now)
                    if current.get("timezone"):
                        reported = reported.astimezone(ZoneInfo(current["timezone"]))
                    if day > reported.date().isoformat():
                        raise ValueError(
                            "invalid_date: future work cannot already be completed"
                        )
                try:
                    occ = self.occurrence(current, day)
                except ValueError:
                    if not actual:
                        raise
                    occ = {"id": occurrence_id(identifier, day), "revision": 0}
                checked(data.get("detail", ""))
                self.db.execute(
                    "INSERT INTO task_occurrences VALUES (?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET "
                    "revision=excluded.revision,status=excluded.status,detail=excluded.detail",
                    (
                        occ["id"],
                        identifier,
                        day,
                        occ["revision"] + 1,
                        data["status"],
                        data.get("detail", ""),
                    ),
                )
                # Daily effort is not automatically completion of a multi-day action.
                if actual and not current["repeat"]:
                    completed = {k: v for k, v in current.items() if k in FIELDS}
                    completed["status"] = "done"
                    self.db.execute(
                        "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
                        (now, encode(completed), identifier),
                    )
                else:
                    self.db.execute(
                        "UPDATE tasks SET revision=revision+1,updated_at=? WHERE id=?",
                        (now, identifier),
                    )
            else:
                if current.get("repeat") and data.get("status") == "done":
                    raise ValueError(
                        "occurrence_required: complete one recurring day, not the series"
                    )
                merged = {
                    k: v
                    for k, v in current.items()
                    if k in (DRAFT_FIELDS if draft else FIELDS)
                }
                if "time_of_day" in merged:
                    # An invalid stored time is dropped, not rechecked, so it never blocks an unrelated edit.
                    merged["time_of_day"] = time_of_day(merged["time_of_day"])
                merged.update(data)
                merged = validate(merged, draft=draft)
                if not draft:
                    linked(self.db, merged, identifier)
                if draft:
                    if data.get("state") == "converted" or "calendar_event_id" in data:
                        raise ValueError(
                            "confirmation_required: use --convert after exact event confirmation"
                        )
                    self.db.execute(
                        "UPDATE event_drafts SET revision=revision+1,data=? WHERE id=?",
                        (encode(merged), identifier),
                    )
                else:
                    self.db.execute(
                        "UPDATE tasks SET revision=revision+1,updated_at=?,data=? WHERE id=?",
                        (now, encode(merged), identifier),
                    )
                    if (
                        not merged.get("repeat")
                        and current["status"] != "done"
                        and merged["status"] == "done"
                    ):
                        self._stamp_completion_occurrence(
                            identifier, merged.get("timezone", ""), now
                        )
                    elif (
                        not merged.get("repeat")
                        and current["status"] == "done"
                        and merged["status"] != "done"
                    ):
                        self._clear_completion_occurrences(
                            identifier,
                            "cancelled" if merged["status"] == "cancelled" else "open",
                        )
            result = {"saved": True, "id": identifier, "revision": expected + 1}
            if day:
                result["occurrence_id"] = occurrence_id(identifier, day)
            self.db.execute(
                "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) "
                "VALUES (?,?,?,?,?,?,?,?)",
                (
                    identifier,
                    "report" if day else "update",
                    now,
                    session,
                    encode(
                        {
                            "item": self.show(identifier, draft),
                            "day": day,
                            "input": payload,
                            "actual": actual,
                        }
                    ),
                    key,
                    digest,
                    encode(result),
                ),
            )
            return result


def migrate(directory, confirm=False, *, reviewed_tasks=None, session=None, now=None):
    """Explicit schema upgrade with an SQLite backup. Legacy daily dates remain untrusted."""
    from goodmorning.runtime_files import runtime_lock

    from .inbox_store import NAME, InboxStore

    with runtime_lock(directory, ".inbox.lock"):
        inbox = InboxStore(directory)
        try:
            if reviewed_tasks is not None:
                checked(session, 200, False)
                if (
                    not isinstance(now, str)
                    or dt.datetime.fromisoformat(now).utcoffset() is None
                ):
                    raise ValueError(
                        "invalid_input: reviewed migration requires an offset-aware maintenance timestamp"
                    )
                if not isinstance(reviewed_tasks, dict):
                    raise ValueError(
                        "invalid_input: reviewed_tasks must map exact capture IDs to task lists"
                    )
                sources = {
                    r["id"]: dict(r) for r in inbox.db.execute("SELECT * FROM entries")
                }
                todos = {key for key, row in sources.items() if row["kind"] == "todo"}
                if (
                    not todos <= reviewed_tasks.keys()
                    or not reviewed_tasks.keys() <= sources.keys()
                ):
                    raise ValueError(
                        "scope_required: reviewed migration must account for every TODO and reference only existing captures"
                    )
                for key, fields in reviewed_tasks.items():
                    if not isinstance(fields, list) or len(fields) > 50:
                        raise ValueError(
                            "invalid_input: each reviewed source needs an explicit list of at most 50 tasks, empty for non-actions"
                        )
                    for task in fields:
                        validate(task)
                        validate(
                            {
                                **defaults(
                                    sources[key]["summary"], sources[key]["project"]
                                ),
                                **task,
                            }
                        )
            report = {
                "version": inbox.version,
                "target": 2,
                "dry_run": not confirm,
                "todo_captures": inbox.db.execute(
                    "SELECT COUNT(*) FROM entries WHERE kind='todo'"
                ).fetchone()[0],
                "legacy_daily": [
                    p.name for p in sorted(Path(directory, "daily").glob("*.md"))[:200]
                ],
                "legacy_daily_total": sum(
                    1 for p in Path(directory, "daily").glob("*.md")
                ),
                "next": "Legacy daily/project tasks need explicit identity/date reconciliation; no files are rewritten.",
            }
            if reviewed_tasks is not None:
                report["reviewed_sources"] = len(reviewed_tasks)
                report["reviewed_tasks"] = sum(map(len, reviewed_tasks.values()))
                if inbox.version != 1:
                    raise ValueError(
                        "migration_conflict: reviewed imports require an unmigrated v1 snapshot, not an existing task store"
                    )
            if not confirm or inbox.version == 2:
                return report
        finally:
            inbox.close()
        path = Path(directory) / NAME
        backup = Path(directory) / "inbox.v1.backup.sqlite"
        if backup.exists():
            raise ValueError(
                "backup_exists: preserve the existing backup and inspect before upgrading"
            )
        with contextlib.closing(sqlite3.connect(path)) as db, db:
            import os

            fd = os.open(backup, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
            os.close(fd)
            with contextlib.closing(sqlite3.connect(backup)) as target, target:
                db.backup(target)
            # Rebuild only the CHECK-constrained entry table; preserve IDs/audit bytes.
            db.execute("PRAGMA foreign_keys=OFF")
            old_sql = db.execute(
                "SELECT sql FROM sqlite_master WHERE name='entries'"
            ).fetchone()[0]
            new_sql = old_sql.replace(
                "CREATE TABLE entries", "CREATE TABLE upgraded_entries"
            ).replace("'project_update'", "'project_update','event_proposal'")
            db.executescript(
                "BEGIN IMMEDIATE;"
                + new_sql
                + ";INSERT INTO upgraded_entries SELECT * FROM entries;"
                "DROP TABLE entries;ALTER TABLE upgraded_entries RENAME TO entries;"
                "CREATE INDEX active_entries ON entries(status,seq);"
                "CREATE INDEX review_entries ON entries(needs_review,seq);"
                "CREATE INDEX project_entries ON entries(project,seq);"
                + SCHEMA
                + 'ALTER TABLE entries ADD COLUMN review_after TEXT NOT NULL DEFAULT "";'
            )
            for row in db.execute(
                "SELECT id,raw,summary,project,status,created_at,context,kind FROM entries"
            ).fetchall():
                if reviewed_tasks is not None:
                    for index, fields in enumerate(reviewed_tasks.get(row[0], [])):
                        data = validate({**defaults(row[2], row[3]), **fields})
                        seed = row[0] if index == 0 else row[0] + ":" + str(index)
                        identifier = (
                            "task_" + hashlib.sha256(seed.encode()).hexdigest()[:16]
                        )
                        db.execute(
                            "INSERT INTO tasks VALUES (?,?,?,?,?,?)",
                            (identifier, row[0], 1, row[5], now, encode(data)),
                        )
                    continue
                if row[7] != "todo":
                    continue
                data = defaults(row[2] or " ".join(row[1].split())[:280], row[3])
                data["detail"] = (
                    row[6]
                    if len(row[6]) <= 5000
                    else "Read the source entry for its full saved constraints: "
                    + row[0]
                )
                if row[4] == "done":
                    data["status"] = "done"
                validate(data)
                identifier = "task_" + hashlib.sha256(row[0].encode()).hexdigest()[:16]
                db.execute(
                    "INSERT INTO tasks VALUES (?,?,?,?,?,?)",
                    (identifier, row[0], 1, row[5], row[5], encode(data)),
                )
            if reviewed_tasks is not None:
                digest = hashlib.sha256(encode(reviewed_tasks).encode()).hexdigest()
                receipt = {
                    "saved": True,
                    "reviewed_tasks": report["reviewed_tasks"],
                    "source_records_preserved": True,
                }
                db.execute(
                    "INSERT INTO task_events(item_id,action,at,session,snapshot,request_key,fingerprint,receipt) VALUES (?,?,?,?,?,?,?,?)",
                    (
                        "migration:v1",
                        "reviewed-migration",
                        now,
                        session,
                        encode(reviewed_tasks),
                        "migration:" + digest,
                        digest,
                        encode(receipt),
                    ),
                )
            db.execute("PRAGMA user_version=2")
            db.commit()
        return {**report, "saved": True, "backup": backup.name}
