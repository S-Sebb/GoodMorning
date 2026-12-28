"""Browser-owned decisions and exact user feedback, before any model dispatch."""

import datetime as dt
import json
from pathlib import Path
from zoneinfo import ZoneInfo

from goodmorning.records.daily import (
    amend,
    has_receipt,
    one_line,
    read_record,
    record_path,
)
from goodmorning.records.workflow import prepare
from goodmorning.runtime_files import atomic_text, runtime_lock
from goodmorning.web import language as ui

from .briefing_job import context_path
from .briefing_stream import bounded_json


def write(path, value):
    atomic_text(
        path, json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n"
    )


class PreflightConflictError(ValueError):
    """The underlying tasks or daily plan changed incompatibly during check-in."""


def _is_store_conflict(error):
    return str(error).startswith(
        ("write_conflict", "not_found", "unknown_occurrence", "setup_required")
    )


def _completed_for_day(runtime, day, *, store=None):
    """All (task_id, title) pairs recorded as 'done' for `day` in the task store."""
    from goodmorning.records.routing import reported_day

    if store is not None:
        return [
            (row["id"], row["title"])
            for row in reported_day(store, day)
            if row["status"] == "done"
        ]
    if not (Path(runtime) / "inbox.sqlite").exists():
        return []
    from goodmorning.records.inbox_store import InboxStore
    from goodmorning.records.task_store import TaskStore

    inbox = InboxStore(runtime)
    try:
        if inbox.version != 2:
            return []
        task_store = TaskStore(inbox)
        return [
            (row["id"], row["title"])
            for row in reported_day(task_store, day)
            if row["status"] == "done"
        ]
    finally:
        inbox.close()


def _legacy_done_pairs(context, *, exclude_ids=()):
    """Checked tasks from a legacy daily Markdown record when no SQLite task store exists."""
    if "feedback_tasks" in context:
        return []
    excluded = set(exclude_ids)
    return [
        ("", task["text"])
        for task in (context.get("daily") or {}).get("tasks") or ()
        if task.get("done") and task.get("id") not in excluded
    ]


def has_committed_feedback(
    runtime, job, context, *, daily_text=None, daily_sha=None, inbox=None
):
    """True when a prior answer() attempt already amended daily/<date>.md or wrote a store receipt."""
    runtime = Path(runtime)
    job_id = job["id"]
    if daily_text is None or daily_sha is None:
        daily_text, daily_sha = read_record(record_path(runtime, job["date"]))
    if has_receipt(daily_text, "browser-feedback:" + job_id):
        return True
    expected = (context.get("daily") or {}).get("sha256")
    result_sha = context.get("feedback_result_sha256")
    if result_sha and expected and result_sha != expected and daily_sha == result_sha:
        return True
    if inbox is not None or (runtime / "inbox.sqlite").exists():
        owned_inbox = inbox is None
        if owned_inbox:
            from goodmorning.records.inbox_store import InboxStore

            inbox = InboxStore(runtime)
        try:
            if inbox.version == 2:
                tidy_prefix = "browser-tidy:" + job_id + ":"
                row = inbox.db.execute(
                    "SELECT 1 FROM task_events WHERE request_key IN (?, ?) OR substr(request_key, 1, ?) = ? LIMIT 1",
                    (
                        "browser-feedback:" + job_id,
                        "browser-tidy:" + job_id,
                        len(tidy_prefix),
                        tidy_prefix,
                    ),
                ).fetchone()
                if row is not None:
                    return True
        finally:
            if owned_inbox:
                inbox.close()
    return False


def initialize(runtime, job, previous=None):
    selected = job.get("language", ui.current())
    from goodmorning.calendar.calendar_ics import refresh

    feed = refresh(runtime, job["date"], job["kind"])
    context = prepare(
        runtime,
        job["kind"],
        job["date"],
        Path(runtime) / "cache",
        task_limit=200,
        website_language=selected,
        replacement="replacement" in job,
    )
    context["website_language"] = selected
    if "news" in context:
        # One cutoff per job, so its title and every country's read agree; a regeneration is a new job and collects afresh.
        context["news"]["as_of"] = dt.datetime.fromtimestamp(
            job["created"], ZoneInfo(context["timezone"])
        ).isoformat(timespec="seconds")
    if feed is not None:
        context["calendar_feed"] = feed
    policy_path = Path(runtime) / "browser-policy.json"
    policy = bounded_json(policy_path, 2000) if policy_path.exists() else {}
    if (
        not isinstance(policy, dict)
        or set(policy)
        - {
            "live_project_access",
            "calendar_sync",
            "publisher_images",
            "news_acknowledgement",
        }
        or any(type(v) is not bool for v in policy.values())
    ):
        raise ValueError("Invalid browser integration policy")
    # Older accounts may still store the retired project-access switch; it grants nothing now.
    policy.pop("live_project_access", None)
    context["integration_policy"] = policy
    if not context.get("ready") or context.get("duplicate"):
        raise ValueError("Configured profile and a new edition are required")
    if (
        context.get("document_version") != 2
        and context["daily"].get("next_offset") is not None
    ):
        raise ValueError(
            "Daily list exceeds the browser feedback limit; review it before generation"
        )
    morning_doc = None
    morning_loaded = False
    shared_inbox = None
    shared_store = None
    reported_pairs = []
    try:
        if (Path(runtime) / "inbox.sqlite").exists():
            from goodmorning.records.inbox_store import InboxStore
            from goodmorning.records.routing import (
                feedback_day,
                planned_day,
                stale_tasks,
            )
            from goodmorning.records.task_store import (
                UNCHECKED,
                TaskStore,
                effective_repeat,
                occurrence_id,
            )

            try:
                shared_inbox = InboxStore(runtime, write=(job["kind"] == "gn"))
            except ValueError as error:
                if str(error).startswith("migration_required:"):
                    raise ValueError(
                        "migration_required: review and explicitly upgrade task storage before a new edition"
                    ) from None
                raise
            if shared_inbox.version == 1:
                raise ValueError(
                    "migration_required: review and explicitly upgrade task storage before a new edition"
                )
            if shared_inbox.version == 2:
                shared_store = TaskStore(shared_inbox)
                with shared_store.read_cache():
                    if job["kind"] == "gn":
                        morning_path = (
                            Path(runtime) / "daily" / (job["date"] + ".gm.json")
                        )
                        if morning_path.exists():
                            from goodmorning.briefings.briefing_document import (
                                validate as _validate,
                            )

                            morning_doc = _validate(bounded_json(morning_path, 150_000))
                        morning_loaded = True
                        rows = feedback_day(
                            shared_store, job["date"], morning_doc=morning_doc
                        )
                    else:
                        rows = planned_day(shared_store, job["date"])
                    if len(rows) > 200:
                        raise ValueError(
                            "Review tasks exceed the feedback limit; review before generation"
                        )
                    context["feedback_tasks"] = [
                        {
                            "id": r["occurrence_id"],
                            "task_id": r["id"],
                            "revision": r["revision"],
                            "text": r["title"],
                            "project": r["project"],
                            "done": r["status"] == "done",
                            "category": r["category"],
                            **({"actual": True} if r.get("actual") else {}),
                            **({"due_now": r["due_date"]} if r.get("due_now") else {}),
                        }
                        for r in rows
                    ]
                    if job["kind"] == "gn":
                        seen_tasks = {r["id"] for r in rows}
                        for task in shared_store.all():
                            if (
                                task["id"] in seen_tasks
                                or task["status"] != "open"
                                or task["category"] in UNCHECKED
                            ):
                                continue
                            rule = effective_repeat(task)
                            if not rule or rule.get("nightly") != "always":
                                continue
                            decision = shared_store.repeat_due(task, job["date"])
                            if (
                                decision["due"]
                                or decision["last_done"] == job["date"]
                                or decision["reason"]
                                in ("closed", "before_start", "after_until")
                            ):
                                continue
                            if shared_store.occurrence_for(task["id"], job["date"]):
                                continue
                            # An off-day row is only an optional "did it anyway" tick, never a due question.
                            context["feedback_tasks"].append(
                                {
                                    "id": occurrence_id(task["id"], job["date"]),
                                    "task_id": task["id"],
                                    "revision": task["revision"],
                                    "text": task["title"],
                                    "project": task["project"],
                                    "done": False,
                                    "category": task["category"],
                                    "actual": True,
                                    "rest_day": True,
                                    "weekly_count": decision["weekly_count"],
                                    "weekly_cap": rule.get("weekly_cap"),
                                    "next_due": decision["next_due"],
                                }
                            )
                        context["tidy"] = stale_tasks(shared_store, job["date"])
                        reported_pairs = _completed_for_day(
                            runtime, job["date"], store=shared_store
                        )
        elif job["kind"] == "gn":
            reported_pairs = _completed_for_day(runtime, job["date"])
        fields = []
        if "replacement" in job:
            context["regenerating"] = True
        # Browser generation is today-only. Archive gaps never require a blocking decision.
        context.update(missed=[], missed_total=0, past_missing_choice="continue_today")
        if previous and previous.get("feedback", {}).get("saved") is True:
            context["feedback"] = dict(previous["feedback"])
        already_done = [
            title
            for _, title in (
                reported_pairs
                if reported_pairs or "feedback_tasks" in context
                else _legacy_done_pairs(context)
            )
        ]
        if job["kind"] == "gn" and not context.get("feedback"):
            # A stale task is asked about once, in the tidy-up, whose "I already did it" also completes it.
            tidied = {t["id"] for t in context.get("tidy", [])}
            open_tasks = [
                t
                for t in context.get("feedback_tasks", context["daily"]["tasks"])
                if not t["done"] and t.get("task_id") not in tidied
            ]
            # Split night checks: due-today vs future early wins. Today holds planned
            # occurrences for the date plus overdue morning work; future holds
            # undated background and upcoming dated work. Labels are display-only
            # and never persisted in task records (size guard).
            morning_date_lists = {}
            if not morning_loaded:
                try:
                    from goodmorning.briefings.briefing_document import (
                        validate as _validate,
                    )

                    _morning = Path(runtime) / "daily" / (job["date"] + ".gm.json")
                    if _morning.exists():
                        morning_doc = _validate(bounded_json(_morning, 150_000))
                except Exception:
                    morning_doc = None
            if morning_doc is not None:
                for _section in morning_doc["sections"]:
                    if _section[0] != "tasks":
                        continue
                    for _block in _section[1]:
                        if _block[0] != "actions":
                            continue
                        for _row in _block[1]:
                            # [id, revision, occurrence_id, date, status, title, detail]
                            if len(_row) >= 4:
                                morning_date_lists.setdefault(_row[0], set()).add(
                                    _row[3] or ""
                                )
            for _tid, _dates in list(morning_date_lists.items()):
                _dates.discard("")
                morning_date_lists[_tid] = sorted(_dates)

            def _orig_dates(_task_id):
                return morning_date_lists.get(_task_id, [])

            today_tasks = []
            longterm_tasks = []
            for _t in open_tasks:
                if _t.get("rest_day"):
                    _t["_section"] = "future"
                    longterm_tasks.append(_t)
                    continue
                if not _t.get("actual") or _t.get("due_now"):
                    # Planned work and hard deadlines that have arrived are tonight's checks.
                    _t["_section"] = "today"
                    today_tasks.append(_t)
                    continue
                _dates = _orig_dates(_t["task_id"])
                _dated = [d for d in _dates if d]
                if _dated and min(_dated) < job["date"]:
                    # Overdue still-open work belongs with today, not future.
                    _t["_section"] = "today"
                    today_tasks.append(_t)
                else:
                    _t["_section"] = "future"
                    longterm_tasks.append(_t)
            _token = ui.CURRENT.set(selected)
            try:
                from goodmorning.web.language import day_text as _day_text

                # Dates travel as option descriptions so the check-in never parses titles.
                _notes = {}
                for _t in today_tasks:
                    if _t.get("due_now"):
                        _notes[_t["id"]] = ui.text(
                            "Due: {date}", date=_day_text(_t["due_now"]), lang=selected
                        )
                    elif _t.get("actual"):
                        # Overdue: show original workday, not today.
                        _dates = [d for d in _orig_dates(_t["task_id"]) if d]
                        if _dates:
                            _notes[_t["id"]] = _day_text(min(_dates))
                for _t in longterm_tasks:
                    if _t.get("rest_day"):
                        _cap, _count = _t["weekly_cap"], _t["weekly_count"]
                        _parts = [ui.text("Rest day", lang=selected)]
                        if _cap:
                            _parts.append(
                                ui.text(
                                    "{count} of {cap} this week",
                                    count=_count,
                                    cap=_cap,
                                    lang=selected,
                                )
                            )
                        elif _count:
                            _parts.append(
                                ui.text(
                                    "{count} this week", count=_count, lang=selected
                                )
                            )
                        if _t["next_due"] > job["date"]:
                            _parts.append(
                                ui.text(
                                    "Next: {date}",
                                    date=_day_text(_t["next_due"]),
                                    lang=selected,
                                )
                            )
                        _notes[_t["id"]] = " · ".join(_parts)
                        continue
                    _dates = [d for d in _orig_dates(_t["task_id"]) if d]
                    if _dates:
                        _notes[_t["id"]] = ", ".join(_day_text(d) for d in _dates)
            finally:
                ui.CURRENT.reset(_token)
            # Keep project order stable, with unassigned work after every named project.
            today_tasks.sort(key=lambda t: not bool(t.get("project")))
            longterm_tasks.sort(
                key=lambda t: (not t.get("rest_day"), not bool(t.get("project")))
            )
            # Drop display-only helpers before persisting task records (size guard).
            for _t in today_tasks + longterm_tasks:
                _t.pop("_label", None)
            if today_tasks or longterm_tasks:
                if today_tasks:
                    fields.append(
                        {
                            "key": "completed",
                            "title": "What did you finish today?",
                            "type": "multiselect",
                            "required": True,
                            "minItems": 1,
                            "description": "Tick anything you fully finished. If something is still in progress, leave it unticked—you can tell me about it below.",
                            "options": [
                                {"value": "none", "label": "None of these today."}
                            ]
                            + [
                                {
                                    "value": t["id"],
                                    "label": t["text"],
                                    "group": t.get("project")
                                    or ui.text("Other tasks", lang=selected),
                                    **(
                                        {"description": _notes[t["id"]]}
                                        if t["id"] in _notes
                                        else {}
                                    ),
                                }
                                for t in today_tasks
                            ],
                        }
                    )
                if longterm_tasks:
                    fields.append(
                        {
                            "key": "completed_longterm",
                            "title": "Future tasks (optional)",
                            "type": "multiselect",
                            "required": False,
                            "description": "Only tick if fully done early.",
                            "options": [
                                {
                                    "value": t["id"],
                                    "label": t["text"],
                                    "group": ui.text("Rest days", lang=selected)
                                    if t.get("rest_day")
                                    else t.get("project")
                                    or ui.text("Other tasks", lang=selected),
                                    **({"rest": True} if t.get("rest_day") else {}),
                                    **(
                                        {"description": _notes[t["id"]]}
                                        if t["id"] in _notes
                                        else {}
                                    ),
                                }
                                for t in longterm_tasks
                            ],
                        }
                    )
                fields.extend(tidy_fields(context, job["date"], selected))
                fields.append(
                    {
                        "key": "details",
                        "title": "Anything else you’d like to share?",
                        "type": "string",
                        "required": True,
                        "custom": True,
                        "customFirst": True,
                        "placeholder": "Share any progress or updates…",
                        "options": [
                            {
                                "value": "No other updates",
                                "label": "Nothing else to add.",
                            }
                        ],
                        "description": "Partial progress, something that got in the way, a change of plan, or extra work you got done.",
                    }
                )
            else:
                fields.extend(tidy_fields(context, job["date"], selected))
                fields.append(
                    {
                        "key": "details",
                        "title": "How did today go?",
                        "type": "string",
                        "required": True,
                        "custom": True,
                        "customFirst": True,
                        "placeholder": "Share any progress or updates…",
                        "options": [
                            {
                                "value": "No updates today",
                                "label": "Nothing extra to add today.",
                            }
                        ],
                        "description": (
                            "Everything planned for today is already ticked off. Add any extra notes or progress if you’d like."
                            if already_done
                            else "There aren’t any saved tasks to tick off for this review. You can still share what you worked on or any progress you made."
                        ),
                    }
                )
        context["awaiting"] = bool(fields)
        if job["kind"] == "gn" and not context["awaiting"]:
            if context.get("feedback"):
                existing_titles = list(context["feedback"].get("completed") or [])
                existing_ids = list(
                    (previous or {}).get("feedback_completed_ids") or []
                )
                if reported_pairs:
                    if len(existing_ids) == len(existing_titles) and any(existing_ids):
                        reported_by_id = dict(reported_pairs)
                        merged_pairs = []
                        seen_ids = set()
                        untagged_counts = {}
                        for tid, old_title in zip(existing_ids, existing_titles):
                            if tid:
                                merged_pairs.append(
                                    (tid, reported_by_id.get(tid, old_title))
                                )
                                seen_ids.add(tid)
                            else:
                                merged_pairs.append(("", old_title))
                                untagged_counts[old_title] = (
                                    untagged_counts.get(old_title, 0) + 1
                                )
                        for tid, live_title in reported_pairs:
                            if tid in seen_ids:
                                continue
                            if untagged_counts.get(live_title, 0) > 0:
                                untagged_counts[live_title] -= 1
                                continue
                            merged_pairs.append((tid, live_title))
                            seen_ids.add(tid)
                        context["feedback"]["completed"] = [
                            title for _, title in merged_pairs
                        ]
                        context["feedback_completed_ids"] = [
                            tid for tid, _ in merged_pairs
                        ]
                    else:
                        merged_titles = list(existing_titles)
                        merged_ids = [""] * len(existing_titles)
                        unmatched_counts = {}
                        for title in existing_titles:
                            unmatched_counts[title] = unmatched_counts.get(title, 0) + 1
                        for tid, live_title in reported_pairs:
                            if unmatched_counts.get(live_title, 0) > 0:
                                unmatched_counts[live_title] -= 1
                            else:
                                merged_titles.append(live_title)
                                merged_ids.append(tid)
                        context["feedback"]["completed"] = merged_titles
                        context["feedback_completed_ids"] = merged_ids
                elif existing_ids:
                    context["feedback_completed_ids"] = existing_ids
            elif reported_pairs:
                # No `saved: True`: this is synthetic read-through from earlier completions,
                # so a regeneration after adding a new open task still shows the check-in form.
                context["feedback"] = {
                    "completed": [title for _, title in reported_pairs],
                    "details": "No updates today",
                }
                context["feedback_completed_ids"] = [tid for tid, _ in reported_pairs]
        if any(field.get("tidy") for field in fields):
            from goodmorning.records.inbox_store import stamp

            now = stamp(runtime, timezone=context.get("timezone"))
            if shared_store is not None:
                shared_store.offer_tidy(
                    context["tidy"], job["date"], "browser:" + job["id"], now
                )
            else:
                from goodmorning.records.inbox_store import InboxStore
                from goodmorning.records.task_store import TaskStore

                inbox = InboxStore(runtime, write=True)
                try:
                    TaskStore(inbox).offer_tidy(
                        context["tidy"], job["date"], "browser:" + job["id"], now
                    )
                finally:
                    inbox.close()
    finally:
        if shared_inbox is not None:
            shared_inbox.close()
    for field in fields:
        if field.get("tidy"):
            continue  # Already worded; its title is the task's own.
        for key in ("title", "description", "placeholder"):
            if key in field:
                field[key] = ui.text(field[key], lang=selected)
        for option in field.get("options", []):
            if option["value"] in (
                "today",
                "stop",
                "none",
                "No other updates",
                "No updates today",
            ):
                option["label"] = ui.text(option["label"], lang=selected)
    revision = (
        "_" + str(job["preflight_revision"]) if job.get("preflight_revision") else ""
    )
    context["form"] = (
        {
            "id": "preflight_" + job["id"] + revision,
            "title": ui.text(
                "Let’s look back on today"
                if job["kind"] == "gn"
                else "Before your briefing",
                lang=selected,
            ),
            "fields": fields,
            **(
                {
                    "checkin": True,
                    **({"already_done": already_done} if already_done else {}),
                }
                if job["kind"] == "gn"
                else {}
            ),
        }
        if fields
        else None
    )
    write(context_path(runtime, job["id"]), context)
    return context


TIDY_NOTES = {
    "still-open": "Planned for {date}",
    "deadline": "Was due {date}",
    "other": "Open since {date}",
}


def tidy_fields(context, day, lang):
    """One optional choice per stale task; leaving it unanswered changes nothing."""
    from goodmorning.records.routing import TIDY_REST

    token = ui.CURRENT.set(lang)
    try:
        later = lambda days: ui.day_text(
            (dt.date.fromisoformat(day) + dt.timedelta(days=days)).isoformat(),
            reference=day,
        )
        choices = [
            (
                "snooze",
                "Not this week",
                ui.text("Hidden from your morning list until {date}.", date=later(7)),
            ),
            ("done", "It’s done", ui.text("Recorded as done today.")),
            (
                "drop",
                "No longer needed",
                ui.text("Removed from your list, but kept in your history."),
            ),
            (
                "keep",
                "Keep it, stop asking",
                ui.text("It stays on your list as it is. I won’t ask about it again."),
            ),
            (
                "later",
                "Not sure yet",
                ui.text(
                    "Nothing changes. I won’t ask again before {date}.",
                    date=later(TIDY_REST),
                ),
            ),
        ]
        return [
            {
                "key": "tidy_" + item["id"],
                "title": item["title"],
                "type": "string",
                "required": False,
                "tidy": True,
                "description": ui.text(
                    TIDY_NOTES[item["group"]],
                    date=ui.day_text(item["date"], reference=day),
                ),
                "options": [
                    {"value": value, "label": ui.text(label), "description": hint}
                    for value, label, hint in choices
                ],
            }
            for item in context.get("tidy", [])
        ]
    finally:
        ui.CURRENT.reset(token)


def answer(runtime, job, value):
    target = context_path(runtime, job["id"])
    context = bounded_json(target, 300_000)
    form_keys = {f["key"] for f in (context.get("form") or {}).get("fields", [])}
    # The optional future-tasks check may be omitted; treat it as empty.
    if (
        isinstance(value, dict)
        and "completed_longterm" in form_keys
        and "completed_longterm" not in value
    ):
        value = {**value, "completed_longterm": []}
    tidy_keys = {"tidy_" + item["id"] for item in context.get("tidy", [])} & form_keys
    if isinstance(value, dict):
        value = {
            **{key: "" for key in tidy_keys},
            **value,
        }  # Unanswered tidy-up items stay as they are.
        if any(
            value[key] not in ("", "snooze", "done", "drop", "keep", "later")
            for key in tidy_keys
        ):
            raise ValueError("Choose one of the tidy-up answers or leave it blank.")
    if not context.get("awaiting"):
        if context.get("browser_answer") == value:
            return context
        raise ValueError("This browser decision is no longer pending")
    keys = form_keys
    if not isinstance(value, dict) or set(value) != keys:
        raise ValueError("Answer exactly the pending browser fields")
    if "continue" in keys and value["continue"] not in ("today", "stop"):
        raise ValueError("Invalid missed-edition choice")
    if value.get("continue") == "stop":
        context.update(awaiting=False, cancelled=True, browser_answer=value)
        write(target, context)
        return context
    if job["kind"] == "gn" and "details" in keys:
        details = value["details"]
        known = {
            t["id"]: t
            for t in context.get("feedback_tasks", context["daily"]["tasks"])
            if not t["done"]
        }

        def _is_future(_t):
            if "_section" in _t:
                return (
                    _t["_section"] == "future"
                )  # Includes flexible habits only on their rest days.
            return bool(_t.get("actual"))

        def _is_today(_t):
            if "_section" in _t:
                return _t["_section"] == "today"
            return not _t.get("actual")

        known_today = {tid for tid, t in known.items() if _is_today(t)}
        known_longterm = {tid for tid, t in known.items() if _is_future(t)}
        # Today check is required when present; future tasks are optional.
        # Older single-list answers may mix both sets in `completed`; split them.
        if "completed" in keys:
            chosen = value.get("completed", ["none"])
            if (
                not isinstance(chosen, list)
                or not chosen
                or any(not isinstance(x, str) for x in chosen)
                or len(set(chosen)) != len(chosen)
            ):
                raise ValueError(
                    "Select completed tasks or choose “None of these today.”"
                )
            if "none" in chosen and chosen != ["none"]:
                raise ValueError(
                    "Choose listed tasks or “None of these today.”, not both"
                )
            _mixed_long = [x for x in chosen if x in known_longterm]
            _chosen_today = [
                x for x in chosen if x != "none" and x not in known_longterm
            ]
            if set(_chosen_today) - known_today - {"none"}:
                raise ValueError(
                    "Choose listed tasks or “None of these today.”, not both"
                )
            chosen = _chosen_today if "none" not in chosen else chosen
            if _mixed_long:
                # Fold legacy mixed selections into the optional future list.
                chosen_long_legacy = _mixed_long
            else:
                chosen_long_legacy = []
        else:
            chosen = []
            chosen_long_legacy = []
        if "completed_longterm" in keys:
            chosen_long = value.get("completed_longterm", [])
            if (
                not isinstance(chosen_long, list)
                or any(not isinstance(x, str) for x in chosen_long)
                or len(set(chosen_long)) != len(chosen_long)
            ):
                raise ValueError("Select future tasks or leave them unticked.")
            chosen_long = chosen_long + chosen_long_legacy
            if len(set(chosen_long)) != len(chosen_long):
                raise ValueError("Choose listed future tasks only, once each.")
            if set(chosen_long) - known_longterm or set(chosen_long) & set(
                chosen if chosen != ["none"] else []
            ):
                raise ValueError("Choose listed future tasks only, once each.")
        else:
            chosen_long = chosen_long_legacy
        if not isinstance(details, str) or len(details) > 1800:
            raise ValueError("Progress details exceed their limit")
        if not details.strip():
            raise ValueError("Give actual details or choose the no-updates option")
        details = one_line(details)
        progress = []
        # Only forms prepared before project progress notes were removed still ask them.
        for field in context["form"]["fields"]:
            if field["key"].startswith("progress_"):
                note = value[field["key"]]
                if not isinstance(note, str) or len(note) > 600:
                    raise ValueError("Progress details exceed their limit")
                if note.strip():
                    progress.append(
                        "Progress on " + field["project"] + ": " + one_line(note)
                    )
        today_complete = [] if chosen == ["none"] else chosen
        complete = today_complete + chosen_long
        offered = [
            item for item in context.get("tidy", []) if "tidy_" + item["id"] in keys
        ]
        tidy = {item["id"]: value["tidy_" + item["id"]] for item in offered}
        hidden = (dt.date.fromisoformat(job["date"]) + dt.timedelta(days=7)).isoformat()
        previous = context.get("browser_answer")

        def _build_feedback(changed_ids, reported_pairs):
            changed_set = set(changed_ids)
            applied = {
                item["id"]: "" if item["id"] in changed_set else tidy[item["id"]]
                for item in offered
            }
            f_pairs = [
                (known[x].get("task_id"), known[x]["text"]) for x in complete
            ] + [
                (item["id"], item["title"])
                for item in offered
                if applied[item["id"]] == "done"
            ]
            f_titles = [title for _, title in f_pairs]
            f_ids = {tid for tid, _ in f_pairs if tid}
            earlier = (
                [(tid, title) for tid, title in reported_pairs if tid not in f_ids]
                if reported_pairs or "feedback_tasks" in context
                else _legacy_done_pairs(context, exclude_ids=complete)
            )
            lines = ["Completed: " + title for title in f_titles] + [
                "Completed earlier today: " + title for _, title in earlier
            ]
            if not lines and ("completed" in keys or "completed_longterm" in keys):
                lines = ["No listed tasks were fully completed."]
            lines.extend(progress)
            lines.extend(
                (
                    "Hidden from the morning list until " + hidden + ": "
                    if applied[item["id"]] == "snooze"
                    else "Let go (cancelled): "
                )
                + item["title"]
                for item in offered
                if applied[item["id"]] in ("snooze", "drop")
            )
            lines.extend(
                "Changed since this check-in started, so left as is: " + item["title"]
                for item in offered
                if item["id"] in changed_set
            )
            lines.append("Other updates: " + details)
            amend_payload = {
                "complete": [] if "feedback_tasks" in context else complete,
                "confirmed_completion": True,
                "append": {"feedback": lines},
            }
            return f_pairs, earlier, amend_payload

        with runtime_lock(runtime, ".state.lock"):
            daily_text, current = read_record(record_path(runtime, job["date"]))
            expected = context["daily"]["sha256"]
            daily_receipt = "browser-feedback:" + job["id"]
            shared_inbox = None
            task_store = None
            try:
                if (Path(runtime) / "inbox.sqlite").exists():
                    from goodmorning.records.inbox_store import InboxStore
                    from goodmorning.records.task_store import TaskStore

                    shared_inbox = InboxStore(
                        runtime, write=("feedback_tasks" in context)
                    )
                    if shared_inbox.version == 2:
                        task_store = TaskStore(shared_inbox)
                if previous is not None and previous != value:
                    if has_committed_feedback(
                        runtime,
                        job,
                        context,
                        daily_text=daily_text,
                        daily_sha=current,
                        inbox=shared_inbox,
                    ):
                        raise ValueError(
                            "A pending feedback save must be reconciled before replacing its input"
                        )
                already_amended = previous == value and (
                    current == context.get("feedback_result_sha256")
                    or has_receipt(daily_text, daily_receipt)
                )
                reconcile_store_commit = (
                    not already_amended
                    and current != expected
                    and previous == value
                    and "feedback_tasks" in context
                    and has_committed_feedback(
                        runtime,
                        job,
                        context,
                        daily_text=daily_text,
                        daily_sha=current,
                        inbox=shared_inbox,
                    )
                )
                if already_amended:
                    reported_pairs = _completed_for_day(
                        runtime, job["date"], store=task_store
                    )
                    changed = []
                    if offered and task_store is not None:
                        prior_tidy = task_store.db.execute(
                            "SELECT receipt FROM task_events WHERE request_key=?",
                            ("browser-tidy:" + job["id"],),
                        ).fetchone()
                        if prior_tidy is not None:
                            changed = list(
                                json.loads(prior_tidy["receipt"]).get("changed") or []
                            )
                        else:
                            try:
                                changed = task_store.tidy_changed(
                                    offered, tidy, "browser-tidy:" + job["id"]
                                )
                            except ValueError as error:
                                if _is_store_conflict(error):
                                    raise PreflightConflictError(str(error)) from None
                                raise
                    finished_pairs, earlier_completed, _ = _build_feedback(
                        changed, reported_pairs
                    )
                    receipt = {
                        "sha256": current
                    }  # Previous atomic amendment committed before its receipt.
                elif current == expected or reconcile_store_commit:
                    reported_pairs = _completed_for_day(
                        runtime, job["date"], store=task_store
                    )
                    initial_changed = []
                    if offered and task_store is not None:
                        try:
                            initial_changed = task_store.tidy_changed(
                                offered, tidy, "browser-tidy:" + job["id"]
                            )
                        except ValueError as error:
                            if _is_store_conflict(error):
                                raise PreflightConflictError(str(error)) from None
                            raise
                    finished_pairs, earlier_completed, amendment = _build_feedback(
                        initial_changed, reported_pairs
                    )
                    base_sha = current
                    receipt = amend(
                        runtime,
                        job["date"],
                        base_sha,
                        amendment,
                        locked=True,
                        dry_run=True,
                        receipt=daily_receipt,
                    )
                    if "feedback_tasks" in context:
                        from goodmorning.records.inbox_store import stamp

                        now = stamp(runtime, timezone=context.get("timezone"))
                        task_choices = [known[x] for x in complete]
                        if task_choices:
                            with shared_inbox.transaction():
                                try:
                                    task_plan = task_store.plan_complete_day(
                                        task_choices,
                                        job["date"],
                                        "browser:" + job["id"],
                                        "browser-feedback:" + job["id"],
                                        now,
                                        details,
                                    )
                                except ValueError as error:
                                    if _is_store_conflict(error):
                                        raise PreflightConflictError(
                                            str(error)
                                        ) from None
                                    raise
                                # Store the exact explicit input right before applying validated writes, making interrupted retries recoverable.
                                context.update(
                                    browser_answer=value,
                                    feedback_result_sha256=receipt["sha256"],
                                )
                                write(target, context)
                                # Preflight precedes agent-session creation. Audit the browser job itself.
                                task_store.apply_complete_day(
                                    task_plan, job["date"], now
                                )
                        else:
                            context.update(
                                browser_answer=value,
                                feedback_result_sha256=receipt["sha256"],
                            )
                            write(target, context)
                        if offered:
                            try:
                                tidy_result = task_store.tidy(
                                    offered,
                                    tidy,
                                    job["date"],
                                    "browser:" + job["id"],
                                    "browser-tidy:" + job["id"],
                                    now,
                                )
                            except ValueError as error:
                                if _is_store_conflict(error):
                                    raise PreflightConflictError(str(error)) from None
                                raise
                            changed = list(tidy_result.get("changed") or [])
                            finished_pairs, earlier_completed, amendment = (
                                _build_feedback(changed, reported_pairs)
                            )
                            if set(changed) != set(initial_changed):
                                receipt = amend(
                                    runtime,
                                    job["date"],
                                    base_sha,
                                    amendment,
                                    locked=True,
                                    dry_run=True,
                                    receipt=daily_receipt,
                                )
                                context["feedback_result_sha256"] = receipt["sha256"]
                                write(target, context)
                    else:
                        context.update(
                            browser_answer=value,
                            feedback_result_sha256=receipt["sha256"],
                        )
                        write(target, context)
                    receipt = amend(
                        runtime,
                        job["date"],
                        base_sha,
                        amendment,
                        locked=True,
                        receipt=daily_receipt,
                    )
                else:
                    raise PreflightConflictError(
                        "The daily plan changed; reconcile feedback before continuing"
                    )
            finally:
                if shared_inbox is not None:
                    shared_inbox.close()
        all_completed_pairs = [
            (tid or "", title) for tid, title in finished_pairs
        ] + earlier_completed
        context["feedback"] = {
            "completed": [title for _, title in all_completed_pairs],
            "details": details,
            "saved": True,
            **({"progress": progress} if progress else {}),
        }
        context["feedback_completed_ids"] = [tid for tid, _ in all_completed_pairs]
        context["daily"]["sha256"] = receipt["sha256"]
        for task in context.get("feedback_tasks", context["daily"]["tasks"]):
            if task["id"] in complete:
                task["done"] = True
    context.update(awaiting=False, browser_answer=value)
    # The choice is resolved in code; do not invite another missed-run question.
    context["missed"] = []
    context["missed_total"] = 0
    context["past_missing_choice"] = "continue_today"
    write(target, context)
    return context
