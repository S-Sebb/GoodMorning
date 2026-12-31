"""Account-local events, confirmed TBC appointments and planned task occurrences.

Everything is read-only except one action: ticking a to-do or habit done (or back) on today
or an earlier day, through the task store. Calendar events are never changed."""

import re
import sqlite3
from datetime import UTC, date, datetime, time, timedelta
from zoneinfo import ZoneInfo

from goodmorning.briefings.briefing_day import briefing_day
from goodmorning.calendar import public_holidays
from goodmorning.calendar.calendar_safety import safe_value
from goodmorning.calendar.calendar_store import CalendarStore, endpoints
from goodmorning.records.daily import inspect, read_record, record_path
from goodmorning.records.routing import converted_draft_ids
from goodmorning.runtime_files import profile_fields

from . import language as ui


def week_offset(query):
    if set(query) - {"week"} or len(query.get("week", ["0"])) != 1:
        raise ValueError("Invalid schedule week")
    value = query.get("week", ["0"])[0]
    if value not in ("-3", "-2", "-1", "0", "1", "2", "3"):
        raise ValueError("Schedule outside the seven-week window")
    return int(value)


DAY_RANGE = 21  # Day steps stay inside the seven-week window.


def schedule_query(query):
    """Return ('week', week offset) or ('day', days from today)."""
    if "view" not in query:
        return "week", week_offset(query)
    if (
        set(query) - {"view", "day"}
        or query["view"] != ["day"]
        or len(query.get("day", ["0"])) != 1
    ):
        raise ValueError("Invalid schedule view")
    value = query.get("day", ["0"])[0]
    if value not in {str(step) for step in range(-DAY_RANGE, DAY_RANGE + 1)}:
        raise ValueError("Schedule outside the seven-week window")
    return "day", int(value)


_UNSET = object()


def _saved_range(
    runtime, zone, now, range_start, num_days, *, today, holiday_countries=_UNSET
):
    tz = ZoneInfo(zone)
    local = now.astimezone(tz)
    range_end = range_start + timedelta(days=num_days)
    days = [
        {
            "date": (range_start + timedelta(days=i)).isoformat(),
            "events": [],
            "tasks": [],
            "plan_error": False,
        }
        for i in range(num_days)
    ]
    warnings = []
    converted = set()
    calendar_error = False
    calendar = runtime / "calendar.sqlite"
    try:
        if calendar.is_symlink():
            raise ValueError("Unsafe calendar")
        if calendar.exists():
            store = CalendarStore(str(calendar), readonly=True)
            try:
                store.con.execute("BEGIN")
                start = datetime.combine(range_start, time(), local.tzinfo)
                end = datetime.combine(range_end, time(), local.tzinfo)
                events = [
                    worded(event, "event")
                    for event in safe_value(
                        store.query(start, end, limit=-1, details=True)
                    )
                ]
                converted = converted_draft_ids(store)
                for event in events:
                    begins, ends = endpoints(event, local.tzinfo)
                    for day in days:
                        day_start = datetime.combine(
                            date.fromisoformat(day["date"]), time(), local.tzinfo
                        )
                        day_end = datetime.combine(
                            day_start.date() + timedelta(days=1), time(), local.tzinfo
                        )
                        if begins < day_end and ends > day_start:
                            day["events"].append(event)
            finally:
                store.close()
    except (ValueError, OSError, KeyError, sqlite3.Error):
        calendar_error = True
        warnings.append(
            "Calendar records could not be read. Other saved plans are still shown."
        )
    for day in days:
        try:
            text, _ = read_record(record_path(runtime, day["date"]))
            _, _, tasks = inspect(text, day["date"])
            seen = set()
            for task in safe_value(tasks):
                key = task["ref"] or " ".join(task["text"].split())
                if key not in seen:
                    day["tasks"].append(
                        {k: task[k] for k in ("id", "section", "text", "done")}
                    )
                    seen.add(key)
        except (ValueError, OSError, UnicodeError):
            day["plan_error"] = True
    if (runtime / "inbox.sqlite").exists():
        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.routing import (
            calendar_day_extras,
            confirmed_drafts,
            planned_day,
        )
        from goodmorning.records.task_store import TaskStore, time_of_day

        inbox = None
        try:
            inbox = InboxStore(runtime)
            if inbox.version == 2:
                store = TaskStore(inbox)
                inbox.db.execute("BEGIN")
                drafts = [
                    worded(draft, "draft")
                    for draft in safe_value(
                        confirmed_drafts(
                            store,
                            range_start.isoformat(),
                            range_end.isoformat(),
                            converted,
                        )
                    )
                ]
                rules = rhythms(store)
                for day in days:
                    day["plan_error"] = (
                        False  # Legacy history is not a canonical source failure.
                    )
                    rows = planned_day(
                        store, day["date"], flexible=False
                    ) + calendar_day_extras(store, day["date"], today.isoformat())
                    day["tasks"] = [
                        worded(
                            dict(
                                r,
                                id=r["occurrence_id"] or r["id"] + ":due",
                                task_id=r["id"],
                                text=r["title"],
                                done=r["status"] == "done",
                                section="nice-to-do" if r["optional"] else "flexible",
                                rhythm=rules.get(r["id"]),
                                # Invalid stored times read as untimed, for the page and sync alike.
                                time_of_day=time_of_day(r.get("time_of_day")),
                                # Deadline markers, future days and stopped habits stay read-only.
                                tickable=day["date"] <= today.isoformat()
                                and r.get("marker") != "due"
                                and not r.get("closed"),
                            ),
                            "task",
                        )
                        for r in safe_value(rows)
                    ]
                    day["events"].extend(
                        draft for draft in drafts if draft["date"] == day["date"]
                    )
        except (ValueError, OSError, sqlite3.Error, KeyError, TypeError):
            warnings.append(
                "Task records could not be read; no availability is inferred."
            )
            for day in days:
                day["plan_error"] = "tasks"
                day["tasks"] = []
        finally:
            if inbox:
                inbox.close()
    try:
        raw_holidays = (
            profile_fields(runtime).get("holiday_countries")
            if holiday_countries is _UNSET
            else holiday_countries
        )
        codes = public_holidays.regions(raw_holidays)
    except ValueError:
        codes = []
        warnings.append(
            "Your public holiday choice could not be read, so no holidays are shown."
        )
    listed = public_holidays.days(
        codes, days[0]["date"], range_end.isoformat(), ui.current()
    )
    for day in days:
        day["holidays"] = [
            {"kind": entry["kind"], "title": entry["title"]}
            for entry in public_holidays.shown(
                listed.get(day["date"], []), codes, ui.current()
            )
        ]
    unlisted = {}
    for code, year in public_holidays.unlisted(
        codes, days[0]["date"], days[-1]["date"]
    ):
        unlisted.setdefault(year, []).append(public_holidays.choice(code, ui.current()))
    return {
        "today": today.isoformat(),
        "timezone": zone,
        "days": days,
        "warnings": warnings,
        "calendar_error": calendar_error,
        "unlisted_holidays": [
            [year, ", ".join(names)] for year, names in sorted(unlisted.items())
        ],
    }


def saved_day(runtime, zone, now, offset, *, holiday_countries=_UNSET):
    if type(offset) is not int or not -DAY_RANGE <= offset <= DAY_RANGE:
        raise ValueError("Schedule outside the seven-week window")
    today = date.fromisoformat(briefing_day(zone, now))
    target = today + timedelta(days=offset)
    week = (
        target
        - timedelta(days=target.weekday())
        - (today - timedelta(days=today.weekday()))
    ).days // 7
    monday = today - timedelta(days=today.weekday()) + timedelta(weeks=week)
    data = _saved_range(
        runtime, zone, now, target, 1, today=today, holiday_countries=holiday_countries
    )
    return {
        **data,
        "start": monday.isoformat(),
        "offset": offset,
        "week": week,
    }


def saved_week(runtime, zone, now, offset, *, holiday_countries=_UNSET):
    if type(offset) is not int or not -3 <= offset <= 3:
        raise ValueError("Schedule outside the seven-week window")
    today = date.fromisoformat(briefing_day(zone, now))
    monday = today - timedelta(days=today.weekday()) + timedelta(weeks=offset)
    data = _saved_range(
        runtime, zone, now, monday, 7, today=today, holiday_countries=holiday_countries
    )
    return {
        **data,
        "start": monday.isoformat(),
        "offset": offset,
    }


def rhythms(store):
    """Each repeating task's rule, by ID, for its cadence label."""
    return {task["id"]: task["repeat"] for task in store.all() if task["repeat"]}


WEEKDAYS = {
    "en": [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ],
    "zh-CN": ["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
}


def cadence(rule):
    """Plain words for a repeat rule or habit policy, in the website language."""
    if not rule or "event_subject" in rule:
        return ""
    if rule.get("interval_days"):
        days = rule["interval_days"]
        return ui.text("Every day" if days == 1 else "Every {count} days", count=days)
    if "weekdays" in rule:
        days = sorted(rule["weekdays"])
        named = {
            (0, 1, 2, 3, 4, 5, 6): "Every day",
            (0, 1, 2, 3, 4): "Weekdays",
            (5, 6): "Weekends",
        }
        if tuple(days) in named:
            return ui.text(named[tuple(days)])
        names = WEEKDAYS[ui.current()]
        if len(days) == 1:
            listed = names[days[0]]
        elif ui.current() == "zh-CN":
            listed = "、".join(names[day] for day in days)
        else:
            listed = ", ".join(names[day][:3] for day in days)
        return ui.text("Every {days}", days=listed)
    if "monthdays" in rule:
        months = rule.get("every_months", 1)
        return ui.text(
            "Every month" if months == 1 else "Every {count} months", count=months
        )
    if rule.get("yearly"):
        return ui.text("Every year")
    return ui.text("On set dates")


def checklist_kind(task):
    """'routine' for repeats and habits, 'deadline' for markers that are never ticked, else 'todo'."""
    if task.get("marker") == "due":
        return "deadline"
    if task.get("category") == "habit" or (
        task.get("category") == "routine" and not task.get("prep_for")
    ):
        return "routine"
    return "todo"


def checklist_order(row):
    """Timed rows first, by time (a part of day counts as its start), then untimed rows;
    within each time, and among untimed rows, routines before other to-dos. A stable sort
    keeps the schedule's own order for the rest."""
    from goodmorning.records.task_store import time_order

    task, kind = row
    minutes = time_order(task.get("time_of_day"))
    return minutes is None, minutes or 0, kind != "routine"


def worded(item, kind):
    """The Schedule label and morning line the secretary saved for this item; saved fields when missing or stale."""
    from goodmorning.records.display import wording

    label = wording(item, kind, "schedule", ui.current())
    if not label:
        return item
    line = wording(item, kind, "morning", ui.current())["detail"]
    if kind == "task":
        return {**item, "text": label, "detail": line}
    if kind == "draft":
        return {**item, "title": label, "subject": label, "detail": line}
    return {**item, "subject": label, "notes": line}


def task_state(task):
    return task.get("status", "done" if task["done"] else "open")


def task_kind(task):
    """The icon that tells to-dos apart, and the tooltip that says what it means."""
    if task.get("category") == "habit":
        if task.get("marker") == "flexible":
            return "habit", "Flexible habit · moves with what you actually do"
        return "habit", "Habit"
    if task.get("prep_for"):
        return "prep", "Preparation for an event"
    if task.get("marker") == "due":
        return "deadline", "Deadline · no workday assigned"
    if task.get("project"):
        return "project", "Project step"
    if task.get("category") == "routine":
        return "routine", "Repeats"
    return "oneoff", "One-off to-do"


PART_LABELS = {
    "morning": "In the morning",
    "afternoon": "In the afternoon",
    "evening": "In the evening",
}


def compact(app):
    """Seven days from today for the Android widgets: plain fields, no markup."""
    profile = app.profile()
    zone = profile.get("timezone")
    if not zone:
        raise ValueError("Initialize your profile timezone first")
    now = app.now() if app.now else datetime.now(UTC)
    holidays = profile.get("holiday_countries")
    weeks = [
        saved_week(app.runtime, zone, now, offset, holiday_countries=holidays)
        for offset in (0, 1)
    ]
    today = weeks[0]["today"]
    days = [day for week in weeks for day in week["days"] if day["date"] >= today][:7]
    result = []
    for day in days:
        events = []
        for event in day["events"]:
            if event.get("draft"):
                events.append(
                    {
                        "subject": event["title"],
                        "time": "",
                        "end": "",
                        "all_day": False,
                        "tbc": True,
                        "location": event.get("location") or "",
                    }
                )
                continue
            tz = ZoneInfo(zone)
            begins, ends = (point.astimezone(tz) for point in endpoints(event, tz))
            timed = not event["all_day"]
            events.append(
                {
                    "subject": event["subject"],
                    "all_day": bool(event["all_day"]),
                    "tbc": False,
                    "time": begins.strftime("%H:%M")
                    if timed and begins.date().isoformat() == day["date"]
                    else "",
                    "end": ends.strftime("%H:%M")
                    if timed and ends.date().isoformat() == day["date"]
                    else "",
                    "location": event.get("location") or event.get("online") or "",
                }
            )
        result.append(
            {
                "date": day["date"],
                "events": events,
                "tasks": [
                    {
                        "text": task["text"],
                        "done": bool(task["done"]),
                        "tickable": bool(task.get("tickable")),
                        "kind": checklist_kind(task),
                        "cadence": cadence(task.get("rhythm")),
                        # "HH:MM", "morning", "afternoon" or "evening"; "" when untimed.
                        "time_of_day": task.get("time_of_day") or "",
                        "status": task.get(
                            "status", "done" if task["done"] else "open"
                        ),
                        "project": task.get("project") or "",
                        "optional": task["section"] == "nice-to-do",
                        # Future rows carry them too, so the Today widget can tick its cached next day
                        # once 04:00 passes; deadline markers and stopped habits never get them.
                        **(
                            {"id": task["task_id"], "revision": task["revision"]}
                            if "task_id" in task
                            and task.get("marker") != "due"
                            and not task.get("closed")
                            else {}
                        ),
                    }
                    for task in day["tasks"]
                ],
            }
        )
    return {
        "today": today,
        "timezone": zone,
        "days": result,
        "warnings": list(dict.fromkeys(weeks[0]["warnings"] + weeks[1]["warnings"])),
    }


def tick(app, body):
    """One tap on a Schedule to-do or habit, on today or an earlier day: done, or back again.

    The key is the caller's own random retry key; a retry with the same key and input
    returns the first receipt instead of saving twice."""
    if (
        not isinstance(body, dict)
        or set(body) != {"id", "date", "revision", "done", "key"}
        or not isinstance(body["id"], str)
        or not isinstance(body["date"], str)
        or type(body["revision"]) is not int
        or type(body["done"]) is not bool
        or not isinstance(body["key"], str)
        or not re.fullmatch(r"[A-Za-z0-9_-]{16,64}", body["key"])
    ):
        raise ValueError("Invalid schedule tap")
    zone = app.profile().get("timezone")
    if not zone:
        raise ValueError("Initialize your profile timezone first")
    now = (app.now() if app.now else datetime.now(UTC)).astimezone(ZoneInfo(zone))
    today = briefing_day(zone, now)
    day = body["date"]
    if date.fromisoformat(day).isoformat() != day or day > today:
        raise ValueError("invalid_date: only today and earlier days can be ticked")
    arguments = (
        body["id"],
        body["revision"],
        day,
        body["done"],
        "schedule",
        "schedule-tap:" + body["key"],
        now.isoformat(timespec="seconds"),
    )
    from goodmorning.records.inbox_store import InboxStore
    from goodmorning.records.task_store import TaskStore

    inbox = InboxStore(app.runtime, write=True)
    try:
        receipt = TaskStore(inbox).tick(*arguments, today=today)
    finally:
        inbox.close()
    return {
        "saved": True,
        "id": body["id"],
        "date": day,
        "done": body["done"],
        "revision": receipt["revision"],
    }


def upcoming(app, hours=3):
    """Timed calendar events that start within the next hours, for reminder notifications."""
    zone = app.profile().get("timezone")
    calendar = app.runtime / "calendar.sqlite"
    if not zone or calendar.is_symlink() or not calendar.exists():
        return {"events": []}
    now = app.now() if app.now else datetime.now(UTC)
    store = CalendarStore(str(calendar), readonly=True)
    try:
        events = safe_value(
            store.query(now, now + timedelta(hours=hours), limit=-1, details=True)
        )
    finally:
        store.close()
    result = []
    for event in events:
        if event.get("all_day") or event.get("draft"):
            continue
        begins = endpoints(event)[0]
        if begins > now:
            result.append(
                {
                    "key": event["id"] + "@" + begins.isoformat(),
                    "subject": event["subject"],
                    "starts": begins.timestamp(),
                    "time": begins.astimezone(ZoneInfo(zone)).strftime("%H:%M"),
                    "location": event.get("location") or event.get("online") or "",
                }
            )
    return {"events": result}
