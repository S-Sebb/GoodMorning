"""Compatibility adapter for legacy `custom` commands, backed solely by TaskStore in inbox.sqlite."""

import argparse
import json
import os
import sqlite3
import sys

from goodmorning.runtime_files import secretary_path

from .inbox_store import InboxStore, encode, stamp
from .task_store import TaskStore, effective_repeat, is_habit, occurrence_id


def decode_input(args):
    text = (
        args.input_json
        if args.input_json is not None
        else sys.stdin.read(100001)
        if args.input_stdin
        else None
    )
    if text is None or len(text) > 100000:
        raise ValueError("input_required: supply bounded JSON")
    return json.loads(text)


def _policy_to_repeat(policy):
    if not isinstance(policy, dict):
        raise ValueError("invalid_input: custom policy must be an object")
    allowed = {
        "base",
        "interval_days",
        "weekdays",
        "start",
        "anchor",
        "miss_policy",
        "weekly_cap",
        "nightly",
    }
    if set(policy) - allowed:
        raise ValueError("invalid_input: unsupported custom policy fields")
    repeat = dict(policy)
    base = repeat.pop("base", None)
    if base is not None:
        if base not in ("interval_days", "weekdays"):
            raise ValueError(
                "invalid_input: custom base needs interval_days or weekdays"
            )
        if base not in repeat:
            raise ValueError(f"invalid_input: {base} is required for base {base}")
        other = "weekdays" if base == "interval_days" else "interval_days"
        if other in repeat:
            raise ValueError("invalid_input: use interval_days or weekdays, not both")
    if isinstance(repeat.get("weekdays"), list) and all(
        type(d) is int for d in repeat["weekdays"]
    ):
        repeat["weekdays"] = sorted(repeat["weekdays"])
    return repeat


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="JSON input fields and tested examples: docs/helper-inputs.md",
    )
    parser.add_argument("--secretary-dir")
    actions = parser.add_mutually_exclusive_group(required=True)
    actions.add_argument("--add", action="store_true")
    actions.add_argument("--show")
    actions.add_argument("--update")
    actions.add_argument("--report")
    actions.add_argument("--briefing", choices=("gm", "gn"))
    parser.add_argument("--date")
    parser.add_argument("--confirm", action="store_true")
    parser.add_argument("--session", default=os.environ.get("OPENCODE_SESSION_ID"))
    parser.add_argument("--request-key")
    parser.add_argument("--expect-revision", type=int)
    inputs = parser.add_mutually_exclusive_group()
    inputs.add_argument("--input-stdin", action="store_true")
    inputs.add_argument("--input-json")
    args = parser.parse_args(argv)
    inbox = None
    try:
        runtime = secretary_path(args.secretary_dir)
        writing = bool(args.add or args.update or args.report)
        if writing and not (args.session and args.request_key):
            raise ValueError(
                "input_required: writes need actual session and stable request key"
            )
        inbox = InboxStore(runtime, write=writing)
        store = TaskStore(inbox)
        if args.briefing:
            if not args.date:
                raise ValueError("date_required: custom briefing needs its pinned date")
            rows = []
            for task in store.all():
                if task["status"] in ("done", "cancelled") or not is_habit(task):
                    continue
                decision = store.repeat_due(task, args.date)
                rule = effective_repeat(task) or {}
                nightly = rule.get("nightly", "due_only")
                if not (
                    decision["due"] or (args.briefing == "gn" and nightly == "always")
                ):
                    continue
                rows.append(
                    {
                        "id": task["id"],
                        "revision": task["revision"],
                        "occurrence_id": occurrence_id(task["id"], args.date),
                        "date": args.date if decision["due"] else "",
                        "due": decision["due"],
                        "reason": decision["reason"],
                        "weekly_count": decision["weekly_count"],
                        "last_done": decision["last_done"],
                        "next_due": decision["next_due"],
                        "title": task["title"],
                        "detail": task["detail"],
                        "timezone": task["timezone"],
                        "repeat": rule,
                    }
                )
            rows.sort(
                key=lambda r: (
                    not r["due"],
                    r["next_due"] or "9999",
                    r["title"],
                    r["id"],
                )
            )
            result = {
                "items": rows,
                "total": len(rows),
                "block": [
                    "list",
                    [
                        f"{r['title']} — {'due' if r['due'] else r['reason']}"
                        + (
                            f" (this week: {r['weekly_count']})"
                            if r["weekly_count"]
                            else ""
                        )
                        for r in rows
                    ],
                ]
                if rows
                else None,
            }
            print(encode(result))
            return 0
        if args.show:
            item = store.show(args.show)
            item["completions"] = [
                dict(r)
                for r in store.db.execute(
                    "SELECT * FROM task_occurrences WHERE task_id=? ORDER BY date",
                    (args.show,),
                )
            ]
            print(encode(item))
            return 0
        payload = decode_input(args)
        now = stamp(runtime)
        if args.add:
            if (
                not isinstance(payload, dict)
                or set(payload)
                - {"title", "detail", "timezone", "policy", "time_of_day"}
                or not payload.get("title")
                or not payload.get("timezone")
                or "policy" not in payload
            ):
                raise ValueError(
                    "invalid_input: custom add needs title, timezone and policy, and may have detail/time_of_day"
                )
            task_fields = {
                "title": payload["title"],
                "detail": payload.get("detail", ""),
                "timezone": payload["timezone"],
                "repeat": _policy_to_repeat(payload["policy"]),
                "habit": True,
                **(
                    {"time_of_day": payload["time_of_day"]}
                    if "time_of_day" in payload
                    else {}
                ),
            }
            receipt = inbox.mutate(
                "add",
                {"kind": "todo", "raw": payload["title"], "task": task_fields},
                args.session,
                args.request_key,
                now,
            )
            result = {
                "saved": True,
                "id": receipt["task_id"],
                "revision": 1,
                **({"replayed": True} if receipt.get("replayed") else {}),
            }
        elif args.update:
            if args.expect_revision is None:
                raise ValueError(
                    "revision_required: supply revision from custom --show"
                )
            if (
                not isinstance(payload, dict)
                or not payload
                or set(payload)
                - {"title", "detail", "timezone", "policy", "status", "time_of_day"}
            ):
                raise ValueError(
                    "invalid_input: custom update needs nonempty title/detail/timezone/policy/status/time_of_day changes"
                )
            translated = dict(payload)
            if "policy" in translated:
                translated["repeat"] = _policy_to_repeat(translated.pop("policy"))
            result = store.mutate(
                args.update,
                args.expect_revision,
                translated,
                args.session,
                args.request_key,
                now,
            )
        else:
            if args.expect_revision is None or not args.date:
                raise ValueError(
                    "date_required: custom report needs revision and its actual date"
                )
            if (
                not isinstance(payload, dict)
                or payload.get("status") != "done"
                or payload.get("confirmed_completion") is not True
            ):
                raise ValueError(
                    "confirmation_required: custom completion needs status done plus confirmed_completion true"
                )
            result = store.mutate(
                args.report,
                args.expect_revision,
                payload,
                args.session,
                args.request_key,
                now,
                day=args.date,
                actual=True,
            )
        print(encode(result))
        return 0
    except (ValueError, OSError, sqlite3.Error, KeyError, TypeError) as error:
        message = (
            f"invalid_input: malformed JSON ({error.msg}, line {error.lineno} column {error.colno}); nothing was saved"
            if isinstance(error, json.JSONDecodeError)
            else str(error)
            if isinstance(error, ValueError)
            else "custom_unavailable: preserve storage and inspect input/schema"
        )
        print(encode({"error": message.split(":", 1)[0], "next": message}))
        return 1
    finally:
        if inbox is not None:
            inbox.close()


if __name__ == "__main__":
    sys.exit(main())
