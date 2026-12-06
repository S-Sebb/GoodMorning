#!/usr/bin/env python3
"""Workflow preparation and save-first capture; no providers, jobs or hidden setup."""

import argparse
import datetime as dt
import json
import sqlite3
import sys
from pathlib import Path
from zoneinfo import ZoneInfo

from goodmorning.briefings.briefing_day import briefing_day
from goodmorning.briefings.briefing_document import source_path
from goodmorning.runtime_files import (
    cache_path,
    calendar_path,
    profile_fields,
    secretary_path,
)
from goodmorning.setup_check import profile_status

from .daily import show as daily_show
from .inbox_store import InboxStore, encode, stamp
from .state import load_state, missed_page, parse_daily, rebuild_index, today_str

PERSONAL = (
    "secretary_name",
    "user_name",
    "birthday",
    "secretary_language",
    "secretary_tone",
    "special_needs",
    "occupations",
    "expertise_fields",
    "work_days",
    "work_hours",
    "sleep_time",
    "industry",
    "knowledge_area",
    "project_scope",
)


def prepare(
    directory,
    kind,
    today=None,
    cache=None,
    *,
    task_limit=7,
    website_language=None,
    replacement=False,
    include_inbox=True,
):
    fields = profile_fields(directory)
    ready = profile_status(directory, fields, website_language)
    if website_language is not None:
        fields = {**fields, "secretary_language": ready["secretary_language"]}
    if not ready["profile_ready"]:
        return {
            "workflow": kind,
            **ready,
            "next": "resume secretary setup; do not initialize or fetch automatically",
        }
    local = dt.datetime.now(ZoneInfo(fields["timezone"]))
    date = (
        today_str(today, fields["timezone"])
        if today
        else briefing_day(fields["timezone"], local)
    )
    day = dt.date.fromisoformat(date)
    result = {
        "workflow": kind,
        "ready": True,
        "date": date,
        "timezone": fields["timezone"],
        "profile": {key: fields[key] for key in PERSONAL if fields.get(key)},
    }
    if not today and kind in ("secretary", "todo", "eureka") and local.date() != day:
        # Before 04:00 the user's day is still `date`; a plain "today" could mean either.
        result["after_midnight"] = local.date().isoformat()
    english = fields["secretary_language"].strip().casefold() == "english"
    if kind in ("gm", "gn"):
        result["title"] = (
            {"gm": "GoodMorning", "gn": "GoodNight"}[kind] + " " + date
            if english
            else None
        )
    elif kind == "secretary":
        result["title"] = None
    if kind in ("todo", "eureka"):
        result["profile"] = {
            key: fields[key]
            for key in (
                "secretary_name",
                "user_name",
                "secretary_language",
                "secretary_tone",
            )
            if fields.get(key)
        }
        return result
    result.update(
        yesterday=(day - dt.timedelta(days=1)).isoformat(),
        tomorrow=(day + dt.timedelta(days=1)).isoformat(),
    )
    if kind in ("gm", "gn"):
        # Stop on today's source before scanning history or unrelated stores.
        daily_path = Path(directory) / "daily" / (date + ".md")
        if daily_path.parent.is_symlink() or daily_path.is_symlink():
            raise ValueError("unsafe_path: daily records must not be symlinks")
        run = parse_daily(str(daily_path))[kind]
        if run["ran"] and not replacement:
            canonical = source_path(Path(directory), date, kind)
            pointer = run["answer_file"]
            valid = (
                canonical.is_file()
                and not canonical.is_symlink()
                and (
                    not pointer
                    or (Path(directory) / pointer).resolve() == canonical.resolve()
                )
            )
            return {
                "workflow": kind,
                "ready": True,
                "date": date,
                "duplicate": True,
                "original_session": run["session"],
                "answer_file": "daily/" + canonical.name if valid else None,
                "next": "stop; no fetch or rename",
            }
        # Missed-run history needs flags, not snapshot bodies or project/calendar scans.
        state = rebuild_index(
            str(directory),
            load_state(str(directory)),
            date,
            snapshot_stats=False,
            scan_context=False,
        )
        missed = missed_page(state, date, 1, 0)
        result.update(
            missed=missed["rows"],
            missed_total=missed["total"],
            warnings=state["warnings"],
        )
        result["daily"] = daily_show(
            directory, date, limit=task_limit, full_titles=task_limit > 7
        )
    if include_inbox and Path(directory, "inbox.sqlite").exists():
        store = InboxStore(directory)
        try:
            result["inbox"] = store.list()
            result["document_version"] = store.version
            if kind == "secretary" and store.version == 2:
                # Reference notes surface only when the user mentions their trigger.
                refs = [
                    {"id": r[0], "title": r[1], "trigger": r[2]}
                    for r in store.db.execute(
                        "SELECT id,json_extract(data,'$.title'),json_extract(data,'$.trigger') FROM tasks "
                        "WHERE json_extract(data,'$.kind')='reference' AND json_extract(data,'$.status')='open' ORDER BY rowid LIMIT 51"
                    )
                ]
                result["references"] = refs[:50]
                if len(refs) > 50:
                    result["references_truncated"] = True
        finally:
            store.close()
    cache = cache_path(cache)
    try:
        calendar = str(calendar_path(directory))
    except (ValueError, OSError, TypeError):
        calendar = None
        result["calendar_configuration"] = {
            "error": "invalid_or_unavailable",
            "next": "inspect calendar configuration; profile setup is still saved",
        }
    result["paths"] = {
        "runtime": str(directory),
        "profile": str(Path(directory) / "profile.md"),
        "cache": str(cache),
        "calendar_db": calendar,
    }
    if kind in ("gm", "gn"):
        result["city"] = fields["city"]
    if kind == "gm":
        result["news"] = {
            "countries": ready["countries"],
            "sources": fields.get("news_sources_path") or None,
        }
    if kind == "gn":
        result["calendar_source"] = fields.get("calendar_source", "")
        result["anime"] = {
            "enabled": fields.get("anime_updates", "").casefold() == "true"
        }
        result["games"] = {"enabled": fields.get("game_sales", "").casefold() == "true"}
        result["stocks"] = {
            "enabled": fields.get("stock_report", "").casefold() == "true"
        }
    if kind in ("gm", "gn"):
        from . import letters

        try:
            letters.catch_up(directory, date, website_language or "en")
        except (ValueError, OSError, KeyError, sqlite3.Error):
            pass  # Retried by the next briefing or Letters page visit; never blocks this briefing.
        result["weekly_letter"] = {
            "week": letters.due(directory, date, kind)
            if letters.enabled(directory)
            else None
        }
    if kind in ("gm", "gn"):
        from .celebrations import found

        result["celebrations"] = found(directory, date, kind)
        from goodmorning.web import language as ui

        from .routing import prepare as item_prepare

        token = ui.CURRENT.set(website_language) if website_language else None
        try:
            result["items"] = item_prepare(directory, date, kind)
        except (ValueError, OSError, sqlite3.Error) as error:
            result["items"] = {"error": "items_unavailable", "next": str(error)}
        finally:
            if token is not None:
                ui.CURRENT.reset(token)
    if kind in ("gm", "gn", "secretary"):
        try:
            from .custom_store import CustomStore

            custom = CustomStore(directory, write=False)
            try:
                rows = custom.briefing(date, "gm" if kind == "secretary" else kind)
                if kind == "secretary":
                    # Saved habits, so "on my training days" links to an existing plan instead of a new question.
                    open_habits = [
                        {"id": r["id"], "title": r["title"]}
                        for r in custom.all()
                        if r["status"] == "open"
                    ]
                    result["habits"] = open_habits[:50]
                    if len(open_habits) > 50:
                        result["habits_truncated"] = True
            finally:
                custom.close()
            result["custom"] = {"items": rows, "total": len(rows)}
        except (ValueError, OSError, sqlite3.Error):
            result["custom"] = {"items": [], "total": 0}
    if kind == "secretary":
        from .memory import context as memory

        try:
            result["memory"] = memory(directory)
        except (ValueError, OSError):
            result["memory"] = {
                "error": "memory_unavailable",
                "next": "write no memory in this conversation",
            }
    return result


ACTIVE_TASK_FIELDS = (
    "kind",
    "project",
    "planned_date",
    "due_date",
    "due_soft",
    "defer_until",
    "repeat",
    "time_of_day",
    "follow_up",
    "optional",
    "priority",
)
ACTIVE_TASK_LIMIT = 50
EVENT_DRAFT_LIMIT = 20
PENDING_IDEA_LIMIT = 30
CALENDAR_UPCOMING_DAYS = 10
CALENDAR_UPCOMING_LIMIT = 40
SECRETARY_CONTEXT_MAX_BYTES = 12000


def _compact_section(items, total, limit):
    shown = items[:limit]
    return {"items": shown, "total": total, "truncated": total > len(shown)}


def secretary_context(
    directory,
    today=None,
    cache=None,
    *,
    website_language=None,
    max_bytes=SECRETARY_CONTEXT_MAX_BYTES,
):
    """Server-side secretary prepare with a strictly bounded active working set."""
    prep = prepare(
        directory,
        "secretary",
        today=today,
        cache=cache,
        website_language=website_language,
        include_inbox=False,
    )
    if not prep.get("ready"):
        return prep

    active_tasks = _compact_section([], 0, ACTIVE_TASK_LIMIT)
    event_drafts = _compact_section([], 0, EVENT_DRAFT_LIMIT)
    pending_ideas = _compact_section([], 0, PENDING_IDEA_LIMIT)
    inbox_attention = None

    inbox_path = Path(directory) / "inbox.sqlite"
    if inbox_path.exists():
        try:
            store = InboxStore(directory)
            try:
                store.db.execute("BEGIN")
                try:
                    prep["document_version"] = store.version
                    if store.version == 2:
                        refs = [
                            {"id": r[0], "title": r[1], "trigger": r[2]}
                            for r in store.db.execute(
                                "SELECT id,json_extract(data,'$.title'),json_extract(data,'$.trigger') FROM tasks "
                                "WHERE json_extract(data,'$.kind')='reference' AND json_extract(data,'$.status')='open' ORDER BY rowid LIMIT 51"
                            )
                        ]
                        prep["references"] = refs[:50]
                        if len(refs) > 50:
                            prep["references_truncated"] = True
                        from .task_store import TaskStore

                        tasks = TaskStore(store)
                        open_tasks = []
                        for item in tasks.all():
                            if (
                                item.get("status") in ("done", "cancelled")
                                or item.get("kind") == "reference"
                            ):
                                continue
                            row = {
                                "id": item["id"],
                                "rev": item["revision"],
                                "title": item["title"],
                                "status": item["status"],
                            }
                            for key in ACTIVE_TASK_FIELDS:
                                val = item.get(key)
                                if val:
                                    row[key] = val
                            open_tasks.append(row)
                        active_tasks = _compact_section(
                            open_tasks, len(open_tasks), ACTIVE_TASK_LIMIT
                        )

                        open_drafts = []
                        for draft in tasks.all(draft=True):
                            if draft.get("state") in ("converted", "withdrawn"):
                                continue
                            row = {
                                "id": draft["id"],
                                "rev": draft["revision"],
                                "title": draft["title"],
                                "confirmed_day": bool(draft.get("confirmed_day")),
                            }
                            for key in ("date", "location", "state", "repeat"):
                                val = draft.get(key)
                                if val:
                                    row[key] = val
                            open_drafts.append(row)
                        event_drafts = _compact_section(
                            open_drafts, len(open_drafts), EVENT_DRAFT_LIMIT
                        )

                        attn_where = (
                            "kind!='idea' AND ("
                            "(kind IN ('project_update','event_proposal') AND "
                            + store.status_sql
                            + "='pending') OR needs_review=1)"
                        )
                        attn_total = store.db.execute(
                            "SELECT COUNT(*) FROM entries WHERE " + attn_where
                        ).fetchone()[0]
                        if attn_total:
                            attn_rows = []
                            for row in store.db.execute(
                                f"SELECT id,revision,kind,{store.status_sql} AS status,summary,project,needs_review "
                                f"FROM entries WHERE {attn_where} ORDER BY seq DESC LIMIT 20"
                            ):
                                entry = {
                                    "id": row["id"],
                                    "rev": row["revision"],
                                    "kind": row["kind"],
                                    "status": row["status"],
                                    "summary": row["summary"],
                                    "needs_review": bool(row["needs_review"]),
                                }
                                if row["project"]:
                                    entry["project"] = row["project"]
                                attn_rows.append(entry)
                            inbox_attention = _compact_section(
                                attn_rows, attn_total, 20
                            )
                    else:
                        # Legacy v1 store: to-dos live in entries, not the tasks table.
                        prep["inbox"] = store.list()
                        active_tasks = {
                            "error": "v1_store_use_inbox",
                            "next": "use inbox or run inbox --list --kind todo",
                        }
                        event_drafts = {"error": "v1_store_use_inbox"}

                    idea_where = "kind='idea' AND " + store.active_sql
                    idea_total = store.db.execute(
                        "SELECT COUNT(*) FROM entries WHERE " + idea_where
                    ).fetchone()[0]
                    idea_rows = []
                    for row in store.db.execute(
                        f"SELECT id,revision,{store.status_sql} AS status,summary,project,needs_review "
                        f"FROM entries WHERE {idea_where} ORDER BY seq DESC LIMIT ?",
                        (PENDING_IDEA_LIMIT,),
                    ):
                        entry = {
                            "id": row["id"],
                            "rev": row["revision"],
                            "summary": row["summary"],
                            "needs_review": bool(row["needs_review"]),
                        }
                        if row["status"] != "pending":
                            entry["status"] = row["status"]
                        if row["project"]:
                            entry["project"] = row["project"]
                        idea_rows.append(entry)
                    pending_ideas = _compact_section(
                        idea_rows, idea_total, PENDING_IDEA_LIMIT
                    )
                finally:
                    store.db.rollback()
            finally:
                store.close()
        except (ValueError, OSError, sqlite3.Error):
            active_tasks = {"error": "inbox_unavailable"}
            event_drafts = {"error": "inbox_unavailable"}
            pending_ideas = {"error": "inbox_unavailable"}

    prep["active_tasks"] = active_tasks
    prep["event_drafts"] = event_drafts
    prep["pending_ideas"] = pending_ideas
    if inbox_attention is not None:
        prep["inbox_attention"] = inbox_attention

    # Never honor process-wide CALENDAR_DB_PATH in chat context: always read this account's DB.
    cal_path = Path(directory) / "calendar.sqlite"
    if isinstance(prep.get("paths"), dict):
        prep["paths"]["calendar_db"] = None if cal_path.is_symlink() else str(cal_path)
    if cal_path.is_symlink():
        prep["calendar_upcoming"] = {"error": "calendar_unavailable"}
    elif cal_path.is_file():
        try:
            from goodmorning.calendar.calendar_store import CalendarStore

            tz = ZoneInfo(prep["timezone"])
            day = dt.date.fromisoformat(prep["date"])
            start = dt.datetime(day.year, day.month, day.day, 0, 0, tzinfo=tz)
            end = start + dt.timedelta(days=CALENDAR_UPCOMING_DAYS)
            cal = CalendarStore(str(cal_path), readonly=True)
            try:
                raw_events = cal.query(start, end, limit=200, details=False)
            finally:
                cal.close()
            cal_items = []
            for ev in raw_events:
                all_day = bool(ev.get("all_day"))
                ev_start = ev["start"]
                ev_end = ev["end"]
                if not all_day:
                    ev_start = (
                        dt.datetime.fromisoformat(ev_start).astimezone(tz).isoformat()
                    )
                    ev_end = (
                        dt.datetime.fromisoformat(ev_end).astimezone(tz).isoformat()
                    )
                row = {
                    "id": ev["id"],
                    "rev": ev["revision"],
                    "subject": ev["subject"],
                    "start": ev_start,
                    "end": ev_end,
                }
                if ev.get("location"):
                    row["location"] = ev["location"]
                if all_day:
                    row["all_day"] = True
                cal_items.append(row)
            prep["calendar_upcoming"] = _compact_section(
                cal_items, len(cal_items), CALENDAR_UPCOMING_LIMIT
            )
        except (ValueError, OSError, sqlite3.Error):
            prep["calendar_upcoming"] = {"error": "calendar_unavailable"}
    else:
        prep["calendar_upcoming"] = _compact_section([], 0, CALENDAR_UPCOMING_LIMIT)

    def _bytes(obj):
        return len(encode(obj).encode("utf-8"))

    def _shrink_profile(char_limit):
        profile = prep.get("profile")
        if not isinstance(profile, dict):
            return False
        changed = False
        for key, value in list(profile.items()):
            if isinstance(value, str) and len(value) > char_limit:
                profile[key] = value[:char_limit] + "…"
                changed = True
        if changed:
            prep["profile_truncated"] = True
        return changed

    def _omit_memory():
        mem = prep.get("memory")
        if isinstance(mem, dict) and not mem.get("omitted") and "error" not in mem:
            prep["memory"] = {
                "enabled": bool(mem.get("enabled", True)),
                "revision": mem.get("revision"),
                "omitted": True,
                "next": "run memory --show before reading or writing memory",
            }
            return True
        return False

    # Bound oversized profile fields early so a huge profile value cannot starve the working set.
    if (
        _bytes(prep) > max_bytes
        and isinstance(prep.get("profile"), dict)
        and _bytes(prep["profile"]) > max_bytes // 3
    ):
        _shrink_profile(200)

    # If a large memory note (e.g. ~4,000 CJK chars) alone consumes over half the cap,
    # replace it with an explicit on-demand marker before starving the active working set.
    if (
        _bytes(prep) > max_bytes
        and isinstance(prep.get("memory"), dict)
        and _bytes(prep["memory"]) > max_bytes // 2
    ):
        _omit_memory()

    # Trim verbose today-habit briefing rows before trimming primary working-set items.
    custom = prep.get("custom")
    if isinstance(custom, dict) and isinstance(custom.get("items"), list):
        while custom["items"] and _bytes(prep) > max_bytes:
            custom["items"].pop()
            custom["truncated"] = True

    trimmable = (
        "active_tasks",
        "calendar_upcoming",
        "pending_ideas",
        "event_drafts",
        "inbox_attention",
        "inbox",
    )
    while _bytes(prep) > max_bytes:
        candidates = [
            key
            for key in trimmable
            if isinstance(prep.get(key), dict) and prep[key].get("items")
        ]
        if not candidates:
            break
        widest = max(candidates, key=lambda key: _bytes(prep[key]["items"]))
        items = prep[widest]["items"]
        drop = max(1, len(items) // 4) if _bytes(prep) - max_bytes > 512 else 1
        del items[-drop:]
        prep[widest]["truncated"] = True

    if _bytes(prep) > max_bytes:
        _omit_memory()

    if _bytes(prep) > max_bytes:
        for key in ("references", "habits"):
            section = prep.get(key)
            if isinstance(section, list) and section:
                while section and _bytes(prep) > max_bytes:
                    section.pop()
                    prep[f"{key}_truncated"] = True

    # Final guard: shrink longest remaining profile string values until strictly within max_bytes.
    profile = prep.get("profile")
    while _bytes(prep) > max_bytes and isinstance(profile, dict):
        str_keys = [
            key
            for key, value in profile.items()
            if isinstance(value, str) and len(value) > 1
        ]
        if not str_keys:
            break
        longest = max(str_keys, key=lambda key: len(profile[key].encode("utf-8")))
        val = profile[longest]
        cut = max(1, len(val) // 2)
        profile[longest] = (val[:cut] + "…") if cut > 1 else "…"
        prep["profile_truncated"] = True

    return prep


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="JSON input fields and tested examples: docs/helper-inputs.md",
    )
    parser.add_argument("--secretary-dir")
    parser.add_argument("--cache-dir")
    parser.add_argument(
        "--website-language",
        choices=("en", "zh-CN"),
        help="Explicit browser request language; does not rewrite local preferences",
    )
    action = parser.add_mutually_exclusive_group(required=True)
    # Briefings prepare through their browser job; the command line serves chat work.
    action.add_argument("--prepare", choices=("secretary", "todo", "eureka"))
    action.add_argument("--capture", choices=("eureka", "todo"))
    parser.add_argument("--today")
    parser.add_argument("--session")
    parser.add_argument("--request-key")
    inputs = parser.add_mutually_exclusive_group()
    inputs.add_argument("--input-file")
    inputs.add_argument("--input-stdin", action="store_true")
    args = parser.parse_args(argv)
    try:
        directory = secretary_path(args.secretary_dir)
        kind = args.prepare or args.capture
        if args.capture and args.today:
            raise ValueError(
                "invalid_input: capture uses the actual local timestamp, not historical dates"
            )
        result = prepare(
            directory,
            kind,
            args.today,
            args.cache_dir,
            website_language=args.website_language,
        )
        if args.capture and result.get("ready"):
            if (
                not args.session
                or not args.request_key
                or not (args.input_file or args.input_stdin)
            ):
                raise ValueError(
                    "input_required: capture needs session, stable request key and JSON input"
                )
            if args.input_file:
                with open(args.input_file, encoding="utf-8") as stream:
                    text = stream.read(100001)
            else:
                text = sys.stdin.read(100001)
            if len(text) > 100000:
                raise ValueError("invalid_input: input exceeds 100000 characters")
            payload = json.loads(text)
            if not isinstance(payload, dict) or "kind" in payload:
                raise ValueError(
                    "invalid_input: supply raw and optional context/project/summary/questions; kind comes from the workflow"
                )
            payload["kind"] = "todo" if kind == "todo" else "idea"
            store = InboxStore(directory, write=True)
            try:
                receipt = store.mutate(
                    "add", payload, args.session, args.request_key, stamp(directory)
                )
            finally:
                store.close()
            summary = " ".join(payload["raw"].split()[:6])[:100]
            fields = result["profile"]
            english = (
                not fields.get("secretary_language")
                or fields["secretary_language"].casefold() == "english"
            )
            result = {
                **receipt,
                "profile": fields,
                "title": ("Todo " if kind == "todo" else "Eureka ") + summary
                if english
                else None,
                "title_summary": summary,
            }
        print(encode(result))
        return 0 if result.get("ready") or result.get("saved") else 1
    except (ValueError, KeyError, OSError, sqlite3.Error) as error:
        message = (
            f"invalid_input: malformed JSON ({error.msg}, line {error.lineno} column {error.colno}); nothing was saved"
            if isinstance(error, json.JSONDecodeError)
            else str(error)
            if isinstance(error, ValueError)
            else "workflow_unavailable: preserve runtime and inspect profile/input/storage"
        )
        print(encode({"error": message.split(":", 1)[0], "next": message}))
        return 1


if __name__ == "__main__":
    sys.exit(main())
