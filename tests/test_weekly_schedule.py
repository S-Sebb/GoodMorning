"""Weekly schedule uses synthetic, account-local records and never dispatches work."""

import json
import os
import re
import sqlite3
import sys
import tempfile
import threading
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from support import TEMP_ROOT, start_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.calendar.calendar_store import CalendarStore
from goodmorning.records.inbox_store import InboxStore, initialize
from goodmorning.records.task_store import TaskStore
from goodmorning.web import language as ui
from goodmorning.web.briefing_server import BrowserApp
from goodmorning.web.schedule import (
    cadence,
    compact,
    day_checklist,
    day_event,
    day_schedule,
    saved_week,
    schedule_query,
    snapshot,
    tick,
    upcoming,
    week_offset,
    week_range,
)

NOW = datetime(2026, 10, 13, 12, tzinfo=UTC)


def make_runtime(root):
    (root / "profile.md").write_text(
        "timezone: Europe/London\nsecretary_language: English\ncity: London, GB\nnews_country: GB\n"
    )
    (root / "daily").mkdir()
    (root / "daily/2026-10-12.md").write_text(
        "# 2026-10-12\n\n## flexible\n- [x] Review the outline\n"
    )
    (root / "daily/2026-10-13.md").write_text(
        "# 2026-10-13\n\n## must-do\n- [ ] Atlas: draft the methods\n\n## flexible\n- [ ] Pick up a parcel\n"
    )
    (root / "daily/2026-10-15.md").write_text(
        "# 2026-10-15\n\n## nice-to-do\n- [ ] Atlas: try the new figure layout\n"
    )
    store = CalendarStore(str(root / "calendar.sqlite"))
    try:
        meeting = {
            "subject": "Team check-in",
            "start": "2026-10-13T09:30:00+01:00",
            "end": "2026-10-13T10:00:00+01:00",
            "location": "Studio 2",
            "notes": "Bring the outline.",
        }
        store.add(meeting)
        store.add(
            {
                "subject": "Quiet working block",
                "start": "2026-10-14T10:00:00+01:00",
                "end": "2026-10-14T11:30:00+01:00",
            }
        )
        store.add(
            {
                "subject": "Design review",
                "start": "2026-10-16T14:00:00+01:00",
                "end": "2026-10-16T15:00:00+01:00",
                "location": "Library",
            }
        )
        store.add(
            {
                "subject": "A day away",
                "start": "2026-10-17",
                "end": "2026-10-18",
                "all_day": True,
                "timezone": "Europe/London",
            }
        )
        store.import_events(
            "work",
            [
                {
                    "external_id": "imported-1",
                    **meeting,
                    "subject": "Imported invitation",
                    "start": "2026-10-20T09:30:00+01:00",
                    "end": "2026-10-20T10:00:00+01:00",
                }
            ],
        )
    finally:
        store.close()
    return BrowserApp(root, now=lambda: NOW)


def canonical_records(root):
    initialize(root)
    inbox = InboxStore(root, write=True)
    tasks = TaskStore(inbox)
    receipts = {}
    try:
        for key, fields in {
            "outline": {"title": "Review the outline", "planned_date": "2026-10-12"},
            "methods": {
                "title": "Draft the methods",
                "project": "Atlas",
                "planned_date": "2026-10-13",
                "due_date": "2026-10-16",
                "detail": "Compare the two baselines.",
            },
            "parcel": {"title": "Pick up a parcel", "planned_date": "2026-10-13"},
            "layout": {
                "title": "Try the new figure layout",
                "project": "Atlas",
                "optional": True,
                "planned_date": "2026-10-15",
            },
            "blocked": {
                "title": "Request the dataset",
                "project": "Atlas",
                "planned_date": "2026-10-13",
            },
            "towels": {
                "title": "Wash towels",
                "timezone": "Europe/London",
                "repeat": {"weekdays": [5], "start": "2026-10-13"},
            },
            "deadline": {
                "title": "Deadline only, not a workday",
                "due_date": "2026-10-16",
            },
        }.items():
            receipts[key] = inbox.mutate(
                "add",
                {"kind": "todo", "raw": fields["title"], "task": fields},
                "ses_synthetic",
                key,
                NOW.isoformat(),
            )
        tasks.mutate(
            receipts["outline"]["task_id"],
            1,
            {"status": "done", "confirmed_completion": True},
            "ses_synthetic",
            "done",
            NOW.isoformat(),
        )
        tasks.mutate(
            receipts["methods"]["task_id"],
            1,
            {"status": "partial", "detail": "First baseline compared."},
            "ses_synthetic",
            "partial",
            NOW.isoformat(),
            day="2026-10-13",
        )
        tasks.mutate(
            receipts["blocked"]["task_id"],
            1,
            {"status": "blocked", "detail": "Awaiting lab approval."},
            "ses_synthetic",
            "blocked-report",
            NOW.isoformat(),
            day="2026-10-13",
        )
        receipts["dentist"] = inbox.mutate(
            "add",
            {
                "kind": "event_proposal",
                "raw": "Dentist Thursday, time unknown",
                "draft": {
                    "title": "Dentist",
                    "date": "2026-10-15",
                    "timezone": "Europe/London",
                    "confirmed_day": True,
                    "location": "Town Clinic",
                    "detail": "Bring the referral.",
                },
            },
            "ses_synthetic",
            "dentist",
            NOW.isoformat(),
        )
        return receipts
    finally:
        inbox.close()


class ScheduleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.app = make_runtime(self.root)
        self.token = ui.CURRENT.set("en")
        self.addCleanup(ui.CURRENT.reset, self.token)

    def data(self, offset=0):
        return saved_week(self.root, "Europe/London", self.app.now(), offset)

    def test_week_range_names_the_month_and_only_a_second_year(self):
        weeks = [
            ("2026-11-02", "2026-11-08"),
            ("2026-10-26", "2026-11-01"),
            ("2026-12-28", "2027-01-03"),
        ]
        expected = {
            "en": ["Nov 2–8", "Oct 26–Nov 1", "Dec 28, 2026–Jan 3, 2027"],
            "zh-CN": ["11月2日–8日", "10月26日–11月1日", "2026年12月28日–2027年1月3日"],
        }
        for lang, labels in expected.items():
            ui.CURRENT.set(lang)
            self.assertEqual(
                [re.sub("<[^>]+>", "", week_range(*week)) for week in weeks], labels
            )

    def test_widgets_get_seven_plain_days_from_today(self):
        app = BrowserApp(
            self.root, now=lambda: datetime(2026, 10, 16, 12, tzinfo=UTC)
        )  # Friday
        data = compact(app)
        self.assertEqual(
            [day["date"] for day in data["days"]],
            ["2026-10-%d" % day for day in range(16, 23)],  # noqa: UP031
        )
        friday, saturday = data["days"][0], data["days"][1]
        self.assertEqual(
            friday["events"],
            [
                {
                    "subject": "Design review",
                    "all_day": False,
                    "tbc": False,
                    "time": "14:00",
                    "end": "15:00",
                    "location": "Library",
                }
            ],
        )
        self.assertEqual(
            (
                saturday["events"][0]["subject"],
                saturday["events"][0]["all_day"],
                saturday["events"][0]["time"],
            ),
            ("A day away", True, ""),
        )
        self.assertEqual(
            data["days"][4]["events"][0]["subject"], "Imported invitation"
        )  # Next week's Tuesday.
        self.assertNotIn("<", json.dumps(data))

    def test_reminders_list_only_timed_events_that_have_not_started(self):
        def events(hour, minute=0):
            app = BrowserApp(
                self.root, now=lambda: datetime(2026, 10, 13, hour, minute, tzinfo=UTC)
            )
            return upcoming(app)["events"]

        (meeting,) = events(7)
        self.assertEqual(
            {key: meeting[key] for key in ("subject", "time", "location")},
            {"subject": "Team check-in", "time": "09:30", "location": "Studio 2"},
        )
        self.assertEqual(
            meeting["starts"], datetime(2026, 10, 13, 8, 30, tzinfo=UTC).timestamp()
        )
        self.assertEqual(events(8, 45), [])  # Already started.
        self.assertEqual(
            events(16), []
        )  # The all-day event on Saturday is never a reminder.

    def test_canonical_week_shows_tbc_attributes_reports_and_only_agreed_workdays(self):
        canonical_records(self.root)
        days = {day["date"]: day for day in self.data()["days"]}
        tasks = {task["text"]: task for day in days.values() for task in day["tasks"]}
        self.assertEqual(
            [(e["subject"], e.get("draft")) for e in days["2026-10-15"]["events"]],
            [("Dentist", True)],
        )
        fields = ("status", "project", "due_date", "report_detail")
        self.assertEqual(
            [
                tasks[name][k]
                for name in ("Draft the methods", "Request the dataset")
                for k in fields
            ],
            [
                "partial",
                "Atlas",
                "2026-10-16",
                "First baseline compared.",
                "blocked",
                "Atlas",
                "",
                "Awaiting lab approval.",
            ],
        )
        deadline = tasks["Deadline only, not a workday"]
        self.assertEqual(
            (deadline["date"], deadline["marker"], deadline["occurrence_id"]),
            ("2026-10-16", "due", ""),
        )
        self.assertEqual(
            [r["text"] for r in days["2026-10-17"]["tasks"]], ["Wash towels"]
        )
        self.assertFalse(any(r.get("draft") for r in days["2026-10-17"]["events"]))
        for language in ("en", "zh-CN"):
            ui.CURRENT.set(language)
            markup = snapshot(self.app, 0)["view"]
            self.assertIn(ui.text("Appointment time not yet confirmed"), markup)
            self.assertIn("Awaiting lab approval.", markup)
            # Each to-do's icon names its kind; its note moves into the row's tooltip.
            for title, kind in (
                ("Draft the methods", "project"),
                ("Wash towels", "routine"),
                ("Deadline only, not a workday", "deadline"),
                ("Pick up a parcel", "oneoff"),
            ):
                self.assertRegex(
                    markup,
                    "task-icon is-"
                    + kind
                    + '"[^>]*></span><span class="task-title" data-content>'
                    + title
                    + "<",
                )
            self.assertIn(
                'title="Compare the two baselines. · First baseline compared."', markup
            )
            # The project is a tag; its "Project:" prefix is read out but not shown.
            self.assertIn(
                '<small class="task-project"><span class="visually-hidden">'
                + ui.ui("Project:")
                + " </span><span data-content>Atlas</span></small>",
                markup,
            )
            # Headings only over lists with something in them; a day with nothing says so once.
            for day, section in zip(
                days.values(), markup.split('<section id="day-')[1:]
            ):
                self.assertEqual(
                    section.count(ui.ui("Events")), bool(day["events"]), day["date"]
                )
                self.assertEqual(
                    section.count(ui.ui("To-dos")), bool(day["tasks"]), day["date"]
                )
                self.assertEqual(
                    ui.ui("Nothing saved") in section,
                    not day["events"] and not day["tasks"],
                    day["date"],
                )
        self.assertTrue(
            any(not day["events"] and not day["tasks"] for day in days.values())
        )
        self.assertTrue(
            any(not day["events"] and day["tasks"] for day in days.values())
        )

    def test_canonical_reads_ignore_legacy_failures_and_do_not_mutate_records(self):
        canonical_records(self.root)
        (self.root / "daily/2026-10-13.md").write_text("## flexible\n## flexible\n")
        before = {p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        first = snapshot(self.app, 0)
        self.assertIn("Draft the methods", first["view"])
        self.assertFalse(any(day["plan_error"] for day in self.data()["days"]))
        self.assertEqual({p: p.read_bytes() for p in before}, before)
        # Canonical state, not legacy checkboxes, drives refresh.
        inbox = InboxStore(self.root, write=True)
        try:
            parcel = next(
                t for t in TaskStore(inbox).all() if t["title"] == "Pick up a parcel"
            )
            TaskStore(inbox).mutate(
                parcel["id"],
                parcel["revision"],
                {"status": "done", "confirmed_completion": True},
                "ses_synthetic",
                "parcel-done",
                NOW.isoformat(),
            )
        finally:
            inbox.close()
        self.assertNotEqual(first["revision"], snapshot(self.app, 0)["revision"])

    def test_tbc_conversion_and_pending_proposals_do_not_duplicate_or_reserve_days(
        self,
    ):
        receipts = canonical_records(self.root)
        inbox = InboxStore(self.root, write=True)
        try:
            inbox.mutate(
                "add",
                {
                    "kind": "event_proposal",
                    "raw": "Maybe meet Sam",
                    "draft": {
                        "title": "Tentative Sam",
                        "date": "2026-10-15",
                        "timezone": "Europe/London",
                        "state": "tentative",
                    },
                },
                "ses_synthetic",
                "sam",
                NOW.isoformat(),
            )
            self.assertNotIn("Tentative Sam", snapshot(self.app, 0)["view"])
            draft = receipts["dentist"]["draft_id"]
            event = {
                "subject": "Dentist",
                "start": "2026-10-15T14:00:00+01:00",
                "end": "2026-10-15T15:00:00+01:00",
            }
            calendar = CalendarStore(str(self.root / "calendar.sqlite"))
            calendar.add(
                event, external_id=draft
            )  # Interrupted conversion after calendar commit.
            calendar.close()
            self.assertEqual(
                sum(
                    e["subject"] == "Dentist"
                    for day in self.data()["days"]
                    for e in day["events"]
                ),
                1,
            )
            TaskStore(inbox).convert(
                self.root,
                draft,
                1,
                {"event": event},
                "ses_synthetic",
                "convert",
                NOW.isoformat(),
            )
            self.assertEqual(
                sum(
                    e["subject"] == "Dentist"
                    for day in self.data()["days"]
                    for e in day["events"]
                ),
                1,
            )
        finally:
            inbox.close()

    def test_task_store_failure_is_not_reported_as_a_calendar_outage(self):
        canonical_records(self.root)

        def malformed():
            inbox = InboxStore(self.root, write=True)
            try:
                inbox.db.execute(
                    "UPDATE tasks SET data=? WHERE id=(SELECT id FROM tasks LIMIT 1)",
                    ('{"title":"Incomplete record"}',),
                )
            finally:
                inbox.close()

        for corrupt in (
            malformed,
            lambda: (self.root / "inbox.sqlite").write_bytes(b"not a task database"),
        ):
            corrupt()
            markup = snapshot(self.app, 0)["view"]
            self.assertIn("Team check-in", markup)
            self.assertIn(ui.text("Task records unavailable"), markup)
            self.assertFalse(self.data().get("calendar_error"))
            self.assertNotIn("Atlas: draft the methods", markup)

    def test_interrupted_conversion_moved_to_another_week_hides_the_old_tbc_card(self):
        receipts = canonical_records(self.root)
        store = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            store.add(
                {
                    "subject": "Dentist",
                    "start": "2026-10-22T14:00:00+01:00",
                    "end": "2026-10-22T15:00:00+01:00",
                },
                external_id=receipts["dentist"]["draft_id"],
            )
        finally:
            store.close()
        self.assertNotIn("Dentist", snapshot(self.app, 0)["view"])
        self.assertIn("Dentist", snapshot(self.app, 1)["view"])

    def test_current_day_changes_at_04_00_like_briefings(self):
        self.app.now = lambda: datetime(
            2026, 10, 11, 23, 30, tzinfo=UTC
        )  # Monday 00:30 in London
        data = self.data()
        self.assertEqual((data["today"], data["start"]), ("2026-10-11", "2026-10-05"))
        self.assertEqual(data["today"], self.app.today())
        self.assertEqual(compact(self.app)["today"], "2026-10-11")
        self.assertIn("Sunday, October 11", snapshot(self.app, 0, "day")["view"])
        self.app.now = lambda: datetime(2026, 10, 12, 3, tzinfo=UTC)
        data = self.data()
        self.assertEqual((data["today"], data["start"]), ("2026-10-12", "2026-10-12"))
        self.assertEqual(len(data["days"]), 7)
        self.assertEqual(data["days"][-1]["date"], "2026-10-18")

    def test_before_04_00_the_calendar_day_still_shows_live_event_states(self):
        store = CalendarStore(str(self.root / "calendar.sqlite"))
        store.add(
            {
                "subject": "Late call",
                "start": "2026-10-14T00:15:00+01:00",
                "end": "2026-10-14T01:00:00+01:00",
            }
        )
        store.close()
        self.app.now = lambda: datetime(
            2026, 10, 13, 23, 30, tzinfo=UTC
        )  # Wednesday 00:30 in London
        tuesday, wednesday = (
            snapshot(self.app, 0, "day")["view"],
            snapshot(self.app, 1, "day")["view"],
        )
        self.assertIn("Tuesday, October 13", tuesday)
        self.assertIn("day-event is-past", tuesday)
        self.assertIn("day-event is-now", wednesday)

    def test_week_window_and_strict_query_validation(self):
        self.assertEqual(self.data(-3)["start"], "2026-09-21")
        self.assertEqual(self.data(3)["start"], "2026-11-02")
        for query in (
            {"week": ["4"]},
            {"week": ["-4"]},
            {"week": ["1", "2"]},
            {"week": [""]},
            {"week": ["1.0"]},
            {"runtime": ["/other"]},
            {"week": ["+1"]},
        ):
            with self.subTest(query=query), self.assertRaises(ValueError):
                week_offset(query)
        for invalid in (-4, 4, True):
            with self.assertRaises(ValueError):
                self.data(invalid)
        self.assertEqual(week_offset({}), 0)
        self.assertEqual(week_offset({"week": ["-3"]}), -3)
        self.assertNotIn('id="week-previous"', snapshot(self.app, -3)["view"])
        self.assertNotIn('id="week-next"', snapshot(self.app, 3)["view"])

    def test_view_query_validation(self):
        self.assertEqual(schedule_query({}), ("week", 0))
        self.assertEqual(schedule_query({"week": ["2"]}), ("week", 2))
        self.assertEqual(schedule_query({"view": ["day"]}), ("day", 0))
        self.assertEqual(
            schedule_query({"view": ["day"], "day": ["-21"]}), ("day", -21)
        )
        for query in (
            {"view": ["week"]},
            {"view": ["day"], "day": ["22"]},
            {"view": ["day"], "day": ["+1"]},
            {"view": ["day"], "day": ["01"]},
            {"view": ["day"], "week": ["1"]},
            {"view": ["day", "day"]},
            {"day": ["1"]},
        ):
            with self.subTest(query=query), self.assertRaises(ValueError):
                schedule_query(query)

    def test_day_view_shows_one_day_with_live_event_states(self):
        canonical_records(self.root)
        store = CalendarStore(str(self.root / "calendar.sqlite"))
        store.add(
            {
                "subject": "Lunch with Mia",
                "start": "2026-10-13T12:30:00+01:00",
                "end": "2026-10-13T13:30:00+01:00",
            }
        )
        store.add(
            {
                "subject": "Design sync",
                "start": "2026-10-13T15:00:00+01:00",
                "end": "2026-10-13T16:00:00+01:00",
            }
        )
        store.close()
        today = snapshot(self.app, 0, "day")
        markup = today["view"]
        self.assertEqual(today["mode"], "day")
        self.assertIn("Tuesday, October 13", markup)
        self.assertIn("Draft the methods", markup)
        self.assertNotIn("Quiet working block", markup)
        self.assertNotIn("Dentist", markup)
        self.assertEqual(markup.count('<li class="day-event'), 3)
        self.assertLess(markup.index("Team check-in"), markup.index("Lunch with Mia"))
        self.assertIn("day-event is-past", markup)
        self.assertIn("day-event is-now", markup)
        self.assertRegex(markup, r"Design sync</span><span class=\"day-tag is-next\">")
        # The now line sits between the ended check-in and the lunch happening now.
        self.assertLess(markup.index("Team check-in"), markup.index('class="day-now"'))
        self.assertLess(markup.index('class="day-now"'), markup.index("Lunch with Mia"))
        self.assertIn("Earlier today · 1", markup)
        # The deadline marker is a chip in the Schedule, not a row to tick.
        self.assertNotIn("Deadline only", markup)
        # Events are never tickable and never count; rows are ticked whole.
        self.assertIn("0 of 3 done", markup)
        self.assertEqual(markup.count('class="tl-row task-tick"'), 3)
        # Each Day row is a checkbox named by its title alone; its state carries done or not.
        self.assertRegex(
            markup,
            r'<button class="tl-row task-tick" role="checkbox" aria-checked="false" '
            r'aria-label="Pick up a parcel" id="tick-2026-10-13-task_\w+" type="button" disabled',
        )
        self.assertNotIn(
            'aria-label="Mark “Pick up a parcel” done"',
            markup.split('id="day-todos"')[1],
        )
        self.assertIn('href="/schedule?week=0"', markup)
        # The view changes only when an event's state does, not every minute.
        self.app.now = lambda: datetime(2026, 10, 13, 12, 1, tzinfo=UTC)
        self.assertEqual(snapshot(self.app, 0, "day")["revision"], today["revision"])
        self.app.now = lambda: datetime(2026, 10, 13, 12, 31, tzinfo=UTC)
        self.assertNotEqual(snapshot(self.app, 0, "day")["revision"], today["revision"])
        self.app.now = lambda: NOW
        later = snapshot(self.app, 2, "day")["view"]
        self.assertIn("Dentist", later)
        self.assertIn("In 2 days", later)
        self.assertNotIn("is-past", later)
        # Future days show their rows read-only, with no progress.
        self.assertIn("You can tick these on the day.", later)
        self.assertIn("tl-item is-optional is-ro", later)
        self.assertNotIn("task-tick", later)
        self.assertNotIn("tl-bar", later)
        self.assertIn('id="day-next"', snapshot(self.app, 20, "day")["view"])
        self.assertNotIn('id="day-next"', snapshot(self.app, 21, "day")["view"])
        self.assertIn('href="/schedule?week=3"', snapshot(self.app, 21, "day")["view"])
        self.assertNotIn('id="day-previous"', snapshot(self.app, -21, "day")["view"])
        ui.CURRENT.set("zh-CN")
        translated = snapshot(self.app, 0, "day")["view"]
        self.assertIn("10月13日星期二", translated)
        self.assertIn("进行中", translated)
        self.assertIn("10月13日周二", translated)
        self.assertIn("现在 · 13:00", translated)

    def test_all_done_mentions_routines_only_with_one_and_counts_only_tickable_rows(
        self,
    ):
        def row(text, done=True, **extra):
            return {
                "text": text,
                "done": done,
                "section": "flexible",
                "tickable": True,
                "task_id": "task_" + text,
                "revision": 1,
                **extra,
            }

        def checklist(*tasks):
            return day_checklist(
                {"today": "2026-10-13"},
                {"date": "2026-10-13", "plan_error": False, "tasks": list(tasks)},
            )

        self.assertNotIn("Routines come back", checklist(row("parcel")))
        self.assertIn(
            "Routines come back on their next day.",
            checklist(row("parcel"), row("stretch", category="routine")),
        )
        # A read-only row from a legacy plan can't be ticked today, so it is not part of the count.
        markup = checklist(row("parcel"), row("legacy", done=False, tickable=False))
        self.assertIn("All done for today", markup)
        self.assertIn('aria-valuemax="1"', markup)

    def test_cadence_names_weekly_and_every_few_days_in_both_languages(self):
        for language, rule, label in (
            ("en", {"interval_days": 1}, "Every day"),
            ("en", {"interval_days": 3}, "Every 3 days"),
            ("en", {"weekdays": [1]}, "Every Tuesday"),
            ("en", {"weekdays": [0, 2, 4]}, "Every Mon, Wed, Fri"),
            ("en", {"weekdays": [0, 1, 2, 3, 4]}, "Weekdays"),
            ("zh-CN", {"interval_days": 3}, "每 3 天"),
            ("zh-CN", {"weekdays": [1]}, "每周二"),
            ("zh-CN", {"weekdays": [0, 2, 4]}, "每周一、周三、周五"),
        ):
            with self.subTest(language=language, rule=rule):
                ui.CURRENT.set(language)
                self.assertEqual(cadence(rule), label)
        ui.CURRENT.set("en")

    def test_ended_cards_sit_above_the_now_line_in_instant_order(self):
        def rows(day, spans, now):
            events = sorted(
                (
                    day_event(
                        {
                            "all_day": False,
                            "subject": title,
                            "source": "custom",
                            "start": start,
                            "end": end,
                        },
                        day,
                        "Europe/London",
                        now,
                    )
                    for title, start, end in spans
                ),
                key=lambda item: item["sort"],
            )
            markup = day_schedule(
                {"timezone": "Europe/London"},
                {"tasks": [], "holidays": []},
                events,
                now,
            )
            order = [
                markup.index(mark)
                for mark in (
                    "data-content>Quick call",
                    "day-now",
                    "data-content>Long review",
                )
            ]
            self.assertEqual(order, sorted(order))
            return {item["title"]: item["state"] for item in events}, markup

        # At 13:00 a 12:00-14:00 review is live; the 12:15 call that ended goes above the line.
        states, markup = rows(
            "2026-10-13",
            [
                (
                    "Long review",
                    "2026-10-13T12:00:00+01:00",
                    "2026-10-13T14:00:00+01:00",
                ),
                (
                    "Quick call",
                    "2026-10-13T12:15:00+01:00",
                    "2026-10-13T12:30:00+01:00",
                ),
            ],
            NOW,
        )
        self.assertEqual(states, {"Long review": "now", "Quick call": "past"})
        self.assertIn("Overlaps Quick call", markup)
        # London repeats 01:00 on 25 October: the first 01:30 has ended by the second 01:20.
        states, markup = rows(
            "2026-10-25",
            [
                (
                    "Quick call",
                    "2026-10-25T01:30:00+01:00",
                    "2026-10-25T01:45:00+01:00",
                ),
                (
                    "Long review",
                    "2026-10-25T01:10:00+00:00",
                    "2026-10-25T01:50:00+00:00",
                ),
            ],
            datetime(2026, 10, 25, 1, 20, tzinfo=UTC),
        )
        self.assertEqual(states, {"Long review": "now", "Quick call": "past"})
        self.assertNotIn("Overlaps", markup)

    def test_day_view_keeps_source_failures_visible(self):
        (self.root / "calendar.sqlite").write_text("not SQLite")
        markup = snapshot(self.app, 0, "day")["view"]
        self.assertIn("Calendar records could not be read", markup)
        self.assertIn("Calendar unavailable", markup)
        self.assertIn("Atlas: draft the methods", markup)

    def test_imports_show_at_once_and_source_cancellations_remove_them(self):
        store = CalendarStore(str(self.root / "calendar.sqlite"))
        self.addCleanup(store.close)
        self.assertIn("Imported invitation", snapshot(self.app, 1)["view"])
        store.import_events(
            "work", [{"external_id": "imported-1", "status": "cancelled"}]
        )
        self.assertNotIn("Imported invitation", snapshot(self.app, 1)["view"])

    def test_overnight_exclusive_end_all_day_and_dst(self):
        store = CalendarStore(str(self.root / "calendar.sqlite"))
        store.add(
            {
                "subject": "Overnight",
                "start": "2026-10-12T23:30:00+01:00",
                "end": "2026-10-13T01:00:00+01:00",
            }
        )
        store.add(
            {
                "subject": "Ends at midnight",
                "start": "2026-10-14T23:00:00+01:00",
                "end": "2026-10-15T00:00:00+01:00",
            }
        )
        store.add(
            {
                "subject": "DST all day",
                "start": "2026-10-25",
                "end": "2026-10-26",
                "all_day": True,
                "timezone": "Europe/London",
            }
        )
        store.close()
        data = self.data()
        subjects = [
            [event["subject"] for event in day["events"]] for day in data["days"]
        ]
        self.assertIn("Overnight", subjects[0])
        self.assertIn("Overnight", subjects[1])
        self.assertIn("Ends at midnight", subjects[2])
        self.assertNotIn("Ends at midnight", subjects[3])
        self.assertIn("A day away", subjects[5])
        self.assertNotIn("A day away", subjects[6])
        self.assertIn(
            "DST all day",
            [event["subject"] for event in self.data(1)["days"][6]["events"]],
        )
        self.assertIn("Continues", snapshot(self.app, 0)["view"])

    def test_read_only_live_tasks_no_inbox_inference_or_rollover(self):
        (self.root / "ideas.md").write_text("Make this idea happen today")
        (self.root / "daily/2026-10-11.md").write_text(
            "## flexible\n- [ ] Old unfinished task\n"
        )
        before = {
            path: path.read_bytes() for path in self.root.rglob("*") if path.is_file()
        }
        with patch.dict(os.environ, {"CALENDAR_DB_PATH": "/not-this-account.sqlite"}):
            first = snapshot(self.app, 0)
            markup = (
                self.app.chat_page().decode()
                + self.app.page("2026-10-13", "gm", False).decode()
            )
        self.assertIn('href="/schedule"', markup)
        self.assertNotIn("Old unfinished task", first["view"])
        self.assertNotIn("Make this idea happen", first["view"])
        self.assertIn("Review the outline", first["view"])
        self.assertIn("is-done", first["view"])
        self.assertEqual({path: path.read_bytes() for path in before}, before)
        # SQLite may create WAL lock companions while reading a live WAL database.
        added = {
            path.name
            for path in self.root.rglob("*")
            if path.is_file() and path not in before
        }
        self.assertLessEqual(added, {"calendar.sqlite-wal", "calendar.sqlite-shm"})
        daily = self.root / "daily/2026-10-13.md"
        daily.write_text(daily.read_text().replace("[ ] Pick up", "[x] Pick up"))
        self.assertNotEqual(first["revision"], snapshot(self.app, 0)["revision"])

    def test_missing_and_corrupt_sources_keep_other_plans_no_initialization(self):
        (self.root / "calendar.sqlite").unlink()
        result = snapshot(self.app, 0)
        self.assertIn("Atlas: draft", result["view"])
        self.assertFalse((self.root / "calendar.sqlite").exists())
        (self.root / "calendar.sqlite").write_text("not SQLite")
        broken = snapshot(self.app, 0)["view"]
        self.assertIn("Calendar records could not be read", broken)
        # An unreadable calendar is never shown as an empty day.
        self.assertEqual(broken.count(">Calendar unavailable<"), 7)
        self.assertNotIn("Nothing saved", broken)
        (self.root / "daily/2026-10-14.md").write_text("## flexible\n## flexible\n")
        self.assertTrue(self.data()["days"][2]["plan_error"])
        self.assertIn("Atlas: draft", snapshot(self.app, 0)["view"])

    def test_html_escaping_redaction_and_language_preserve_user_text(self):
        (self.root / "daily/2026-10-13.md").write_text(
            "## flexible\n- [ ] <img src=x onerror=alert(1)> Passcode: fictional-secret\n"
        )
        markup = snapshot(self.app, 0)["view"]
        self.assertNotIn("<img src=x", markup)
        self.assertIn("&lt;img", markup)
        self.assertNotIn("fictional-secret", markup)
        ui.CURRENT.set("zh-CN")
        markup = snapshot(self.app, 0)["view"]
        self.assertIn("日程", markup)
        self.assertIn("Team check-in", markup)
        self.assertIn('data-ui-aria-label="Previous week"', markup)

    def test_calendar_does_not_stop_at_default_query_limit_and_converts_offsets(self):
        store = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            for index in range(101):
                store.add(
                    {
                        "subject": f"Appointment {index}",
                        "start": "2026-10-12T23:30:00Z",
                        "end": "2026-10-13T01:00:00Z",
                    }
                )
        finally:
            store.close()
        data = self.data()
        self.assertEqual(len(data["days"][0]["events"]), 0)
        self.assertEqual(len(data["days"][1]["events"]), 102)
        self.assertIn("00:30", snapshot(self.app, 0)["view"])
        self.assertIn("Appointment 100", snapshot(self.app, 0)["view"])

    def test_details_menu_keeps_metadata_and_checked_time_not_revision(self):
        from goodmorning.web.schedule import page

        markup = page(self.app, 0).decode()
        self.assertIn('id="schedule-info"', markup)
        self.assertIn("Europe/London", markup)
        self.assertIn(ui.text("Checked at {time}", time="13:00"), markup)
        self.assertEqual(markup.count('class="schedule-calendar"'), 7)
        self.assertEqual(markup.count('class="schedule-work"'), 7)
        before = snapshot(self.app, 0)
        self.app.now = lambda: datetime(2026, 10, 13, 12, 1, tzinfo=UTC)
        after = snapshot(self.app, 0)
        self.assertEqual(before["revision"], after["revision"])
        self.assertNotEqual(before["checked"], after["checked"])

    def test_symlinks_cannot_select_other_calendar_or_daily_records(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as temporary:
            outside = Path(temporary)
            other = make_runtime(outside)
            (outside / "daily/2026-10-13.md").write_text(
                "## flexible\n- [ ] Private other-account task\n"
            )
            store = CalendarStore(str(outside / "calendar.sqlite"))
            store.add(
                {
                    "subject": "Private other-account event",
                    "start": "2026-10-13T10:00:00Z",
                    "end": "2026-10-13T11:00:00Z",
                }
            )
            store.close()
            (self.root / "calendar.sqlite").unlink()
            (self.root / "calendar.sqlite").symlink_to(outside / "calendar.sqlite")
            (self.root / "daily/2026-10-13.md").unlink()
            (self.root / "daily/2026-10-13.md").symlink_to(
                outside / "daily/2026-10-13.md"
            )
            result = snapshot(self.app, 0)
            self.assertNotIn("Private other-account", result["view"])
            self.assertIn("Calendar records could not be read", result["view"])
            self.assertIn("Daily plan unavailable", result["view"])
            self.assertIn("Private other-account", snapshot(other, 0)["view"])

    def test_http_route_security_assets_setup_and_no_mutation(self):
        server = start_server(self.app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        origin = f"http://127.0.0.1:{server.server_port}"

        def get(path, headers=None, data=None):
            try:
                response = urlopen(
                    Request(origin + path, headers=headers or {}, data=data), timeout=3
                )
            except HTTPError as error:
                response = error
            with response:
                return response.status, dict(response.headers), response.read()

        status, headers, body = get("/schedule?week=3")
        self.assertEqual(status, 200)
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertIn(b'aria-current="page"', body)
        # The to-do icons are data: URIs in the stylesheet, allowed as behind the gateway.
        self.assertRegex(
            headers["Content-Security-Policy"], r"img-src 'self'( blob:)? data:;"
        )
        status, _, body = get("/api/schedule?week=0")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body)["today"], "2026-10-13")
        self.assertEqual(get("/api/schedule?week=4")[0], 404)
        self.assertEqual(get("/api/schedule?runtime=other")[0], 404)
        status, _, body = get("/api/schedule?view=day&day=-1")
        self.assertEqual((status, json.loads(body)["mode"]), (200, "day"))
        self.assertEqual(get("/api/schedule?view=day&day=22")[0], 404)
        self.assertIn(b"/schedule-mode.js", get("/schedule?view=day")[2])
        self.assertEqual(get("/api/schedule", {"Origin": "https://other.test"})[0], 403)
        self.assertEqual(
            get(
                "/api/schedule",
                {
                    "Origin": origin,
                    "X-Briefing-CSRF": self.app.csrf,
                    "Content-Type": "application/json",
                },
                b"{}",
            )[0],
            404,
        )
        for name in ("schedule.js", "schedule-mode.js", "schedule.css"):
            self.assertEqual(get(self.app.resources.urls[name])[0], 200)
        (self.root / "profile.md").write_text("")
        self.assertIn(b"Initialize my secretary", get("/schedule")[2])


class TimeOfDayTests(unittest.TestCase):
    """#395: an optional time of day on to-dos and habits orders and labels the Today list."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.app = make_runtime(self.root)
        canonical_records(self.root)  # Records saved without any time, as before #395.
        self.token = ui.CURRENT.set("en")
        self.addCleanup(ui.CURRENT.reset, self.token)

    def add(self, key, **fields):
        inbox = InboxStore(self.root, write=True)
        try:
            return inbox.mutate(
                "add",
                {"kind": "todo", "raw": fields["title"], "task": fields},
                "ses_synthetic",
                key,
                NOW.isoformat(),
            )
        finally:
            inbox.close()

    def habit(self, **fields):
        return self.add(
            "walk-" + str(fields),
            title="Walk the dog",
            timezone="Europe/London",
            repeat={"interval_days": 1, "start": "2026-10-01"},
            habit=True,
            **fields,
        )

    def test_rejects_anything_but_a_clock_time_or_part_of_day(self):
        for value in (
            "8am",
            "8:00",
            "24:00",
            "noon",
            "night",
            "bad",
            "0\U0001d7e0:00",
            800,
            [],
            {},
            [8],
            {"hour": 8},
        ):
            with (
                self.subTest(value=value),
                self.assertRaisesRegex(ValueError, "time_of_day"),
            ):
                self.add("bad-" + str(value), title="Stretch", time_of_day=value)
            with (
                self.subTest(habit=value),
                self.assertRaisesRegex(ValueError, "time_of_day"),
            ):
                self.habit(time_of_day=value)

    def test_timed_rows_come_first_in_time_order_and_old_records_stay_untimed(self):
        daily = {
            "timezone": "Europe/London",
            "repeat": {"interval_days": 1, "start": "2026-10-01"},
        }
        self.add("stretch", title="Stretch", time_of_day="08:00", **daily)
        self.add("vitamins", title="Take vitamins", **daily)
        self.add(
            "bank",
            title="Call the bank",
            planned_date="2026-10-13",
            time_of_day="afternoon",
        )
        self.add(
            "lunch", title="Book lunch", planned_date="2026-10-13", time_of_day="12:00"
        )
        self.habit(time_of_day="evening")
        day = saved_week(self.root, "Europe/London", NOW, 0)["days"][1]
        markup = day_checklist({"today": "2026-10-13"}, day)
        titles = re.findall(r'class="task-title" data-content>([^<]+)<', markup)
        # 08:00, then noon: an exact 12:00 and "afternoon" (12:00) keep the schedule's order, routines first;
        # "evening" at 18:00; then untimed routines, then untimed to-dos, each in the schedule's order.
        self.assertEqual(
            titles,
            [
                "Stretch",
                "Call the bank",
                "Book lunch",
                "Walk the dog",
                "Take vitamins",
                "Draft the methods",
                "Pick up a parcel",
                "Request the dataset",
            ],
        )
        self.assertIn('<span class="tl-time">08:00</span>', markup)
        self.assertIn('data-ui-text="In the evening"', markup)
        ui.CURRENT.set("zh-CN")
        self.assertIn(">下午</bdi>", day_checklist({"today": "2026-10-13"}, day))
        ui.CURRENT.set("en")
        rows = {task["text"]: task for task in compact(self.app)["days"][0]["tasks"]}
        self.assertEqual(
            {
                title: rows[title]["time_of_day"]
                for title in (
                    "Stretch",
                    "Call the bank",
                    "Walk the dog",
                    "Pick up a parcel",
                )
            },
            {
                "Stretch": "08:00",
                "Call the bank": "afternoon",
                "Walk the dog": "evening",
                "Pick up a parcel": "",
            },
        )

    def test_an_invalid_stored_time_reads_as_untimed_on_the_page_and_in_sync(self):
        """A value no write accepts (an older bug, a hand edit) never breaks the list or reaches the widget."""
        receipt = self.add("stretch", title="Stretch", planned_date="2026-10-13")
        rule = self.habit()
        # Empty [] and {} read as missing already; non-empty ones reach the validator.
        for bad in (
            "bad",
            "24:00",
            "0\U0001d7e0:00",
            [],
            {},
            ["08:00"],
            [8],
            {"hour": 8},
        ):
            with self.subTest(value=bad):
                inbox = InboxStore(self.root, write=True)
                try:
                    for target_id in (receipt["task_id"], rule["task_id"]):
                        inbox.db.execute(
                            "UPDATE tasks SET data=json_set(data,'$.time_of_day',json(?)) WHERE id=?",
                            (json.dumps(bad), target_id),
                        )
                    inbox.db.commit()
                finally:
                    inbox.close()
                day = saved_week(self.root, "Europe/London", NOW, 0)["days"][1]
                self.assertNotIn("tl-time", day_checklist({"today": "2026-10-13"}, day))
                rows = {t["text"]: t for t in compact(self.app)["days"][0]["tasks"]}
                self.assertEqual(
                    (
                        rows["Stretch"]["time_of_day"],
                        rows["Walk the dog"]["time_of_day"],
                    ),
                    ("", ""),
                )

    def test_an_invalid_stored_time_does_not_block_other_edits(self):
        """A rename keeps working; the bad inherited time is dropped, and only a time the caller sends is checked."""
        receipt = self.add("bank", title="Call the bank", planned_date="2026-10-13")
        rule = self.habit()
        inbox = InboxStore(self.root, write=True)
        try:
            for target_id in (receipt["task_id"], rule["task_id"]):
                inbox.db.execute(
                    "UPDATE tasks SET data=json_set(data,'$.time_of_day','bad') WHERE id=?",
                    (target_id,),
                )
            inbox.db.commit()
            store = TaskStore(inbox)
            store.mutate(
                receipt["task_id"],
                1,
                {"title": "Ring the bank"},
                "ses_synthetic",
                "rename",
                NOW.isoformat(),
            )
            renamed = store.show(receipt["task_id"])
            self.assertEqual(
                (renamed["title"], renamed["time_of_day"]), ("Ring the bank", "")
            )
            store.mutate(
                rule["task_id"],
                1,
                {"title": "Walk Mochi"},
                "ses_synthetic",
                "rename-habit",
                NOW.isoformat(),
            )
            renamed_habit = store.show(rule["task_id"])
            self.assertEqual(
                (renamed_habit["title"], renamed_habit["time_of_day"]),
                ("Walk Mochi", ""),
            )
            with self.assertRaisesRegex(ValueError, "time_of_day"):
                store.mutate(
                    rule["task_id"],
                    2,
                    {"time_of_day": "bad"},
                    "ses_synthetic",
                    "bad",
                    NOW.isoformat(),
                )
        finally:
            inbox.close()

    def test_moving_and_clearing_a_to_do_time(self):
        receipt = self.add("bank", title="Call the bank", planned_date="2026-10-13")
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            store.mutate(
                receipt["task_id"],
                1,
                {"time_of_day": "afternoon"},
                "ses_synthetic",
                "move",
                NOW.isoformat(),
            )
            self.assertEqual(store.show(receipt["task_id"])["time_of_day"], "afternoon")
            store.mutate(
                receipt["task_id"],
                2,
                {"time_of_day": ""},
                "ses_synthetic",
                "clear",
                NOW.isoformat(),
            )
            self.assertEqual(store.show(receipt["task_id"])["time_of_day"], "")
        finally:
            inbox.close()
        rows = {t["text"]: t for t in compact(self.app)["days"][0]["tasks"]}
        self.assertEqual(rows["Call the bank"]["time_of_day"], "")

    def test_moving_and_clearing_a_habit_time_keeps_its_rule(self):
        receipt = self.habit()
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            self.assertNotIn("time_of_day", store.show(receipt["task_id"]))
            store.mutate(
                receipt["task_id"],
                1,
                {"time_of_day": "evening"},
                "ses_synthetic",
                "move",
                NOW.isoformat(),
            )
            moved = store.show(receipt["task_id"])
            self.assertEqual(
                (moved["time_of_day"], moved["repeat"]["interval_days"]), ("evening", 1)
            )
            store.mutate(
                receipt["task_id"],
                2,
                {"time_of_day": ""},
                "ses_synthetic",
                "clear",
                NOW.isoformat(),
            )
            self.assertEqual(store.show(receipt["task_id"])["time_of_day"], "")
        finally:
            inbox.close()


class TapToTickTests(unittest.TestCase):
    """A Schedule tap is the check-in's Done, and the opposite tap restores exactly what it replaced."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.app = make_runtime(self.root)
        canonical_records(self.root)
        self.keys = iter(range(10_000))

    def rows(self, app=None):
        now = (app or self.app).now()
        return {
            (task["text"], day["date"]): task
            for offset in (-1, 0, 1)
            for day in saved_week(self.root, "Europe/London", now, offset)["days"]
            for task in day["tasks"]
        }

    def tap(self, name, day, done, revision=None, app=None, key=None):
        row = self.rows(app)[name, day]
        return tick(
            app or self.app,
            {
                "id": row["task_id"],
                "date": day,
                "revision": row["revision"] if revision is None else revision,
                "done": done,
                "key": key or "tap-key-%012d" % next(self.keys),  # noqa: UP031
            },
        )

    def stored(self, name):
        inbox = InboxStore(self.root)
        try:
            store = TaskStore(inbox)
            task = next(t for t in store.all() if t["title"] == name)
            return task["status"], [
                dict(r)
                for r in inbox.db.execute(
                    "SELECT date,status,detail FROM task_occurrences WHERE task_id=?",
                    (task["id"],),
                )
            ]
        finally:
            inbox.close()

    def test_one_off_task_finishes_and_undo_restores_partial_with_its_note(self):
        before = self.stored("Draft the methods")
        receipt = self.tap("Draft the methods", "2026-10-13", True)
        self.assertEqual(
            self.stored("Draft the methods"),
            ("done", [{"date": "2026-10-13", "status": "done", "detail": ""}]),
        )
        self.assertEqual(
            self.rows()["Draft the methods", "2026-10-13"]["status"], "done"
        )
        tick(
            self.app,
            {
                "id": receipt["id"],
                "date": "2026-10-13",
                "revision": receipt["revision"],
                "done": False,
                "key": "undo-key-0000000001",
            },
        )
        self.assertEqual(self.stored("Draft the methods"), before)
        row = self.rows()["Draft the methods", "2026-10-13"]
        self.assertEqual(
            (row["status"], row["report_detail"]),
            ("partial", "First baseline compared."),
        )
        # Ticking again later reverses the undo just as exactly.
        self.tap("Draft the methods", "2026-10-13", True)
        self.tap("Draft the methods", "2026-10-13", False)
        self.assertEqual(self.stored("Draft the methods"), before)

    def test_recurring_task_ticks_only_that_day_and_done_elsewhere_reopens(self):
        saturday = BrowserApp(
            self.root, now=lambda: datetime(2026, 10, 24, 12, tzinfo=UTC)
        )
        self.tap("Wash towels", "2026-10-17", True, app=saturday)
        status, occurrences = self.stored("Wash towels")
        self.assertEqual(
            (status, occurrences),
            ("open", [{"date": "2026-10-17", "status": "done", "detail": ""}]),
        )
        self.assertFalse(self.rows(saturday)["Wash towels", "2026-10-24"]["done"])
        # Completed by the secretary, not by a tap: not done simply reopens it.
        self.assertEqual(self.stored("Review the outline")[0], "done")
        self.tap("Review the outline", "2026-10-12", False)
        self.assertEqual(
            self.stored("Review the outline"),
            ("open", [{"date": "2026-10-13", "status": "open", "detail": ""}]),
        )

    def test_future_days_deadline_markers_stale_pages_and_retries(self):
        rows = self.rows()
        self.assertTrue(rows["Pick up a parcel", "2026-10-13"]["tickable"])
        self.assertFalse(rows["Try the new figure layout", "2026-10-15"]["tickable"])
        self.assertFalse(rows["Deadline only, not a workday", "2026-10-16"]["tickable"])
        with self.assertRaisesRegex(ValueError, "invalid_date"):
            self.tap("Try the new figure layout", "2026-10-15", True)
        # Before 04:00 local time the page still shows the previous day as today.
        night = BrowserApp(self.root, now=lambda: datetime(2026, 10, 15, 1, tzinfo=UTC))
        self.assertFalse(
            self.rows(night)["Try the new figure layout", "2026-10-15"]["tickable"]
        )
        with self.assertRaisesRegex(ValueError, "invalid_date"):
            self.tap("Try the new figure layout", "2026-10-15", True, app=night)
        today = BrowserApp(
            self.root, now=lambda: datetime(2026, 10, 16, 12, tzinfo=UTC)
        )
        with self.assertRaisesRegex(ValueError, "unknown_occurrence"):
            self.tap("Deadline only, not a workday", "2026-10-16", True, app=today)
        first = self.tap(
            "Pick up a parcel", "2026-10-13", True, key="retry-key-00000001"
        )
        self.assertEqual(
            self.tap(
                "Pick up a parcel",
                "2026-10-13",
                True,
                revision=1,
                key="retry-key-00000001",
            ),
            first,
        )
        with self.assertRaisesRegex(ValueError, "write_conflict"):
            self.tap("Pick up a parcel", "2026-10-13", False, revision=1)
        for bad in ({"done": "yes"}, {"revision": "2"}, {"key": "short"}, {"extra": 1}):
            row = self.rows()["Pick up a parcel", "2026-10-13"]
            with self.assertRaises(ValueError):
                tick(
                    self.app,
                    {
                        "id": row["task_id"],
                        "date": "2026-10-13",
                        "revision": row["revision"],
                        "done": False,
                        "key": "valid-key-00000001",
                        **bad,
                    },
                )

    def test_a_tap_waits_for_another_write_instead_of_failing(self):
        # Another writer holds the inbox briefly; the tap waits its turn and saves.
        other = sqlite3.connect(
            self.root / "inbox.sqlite", isolation_level=None, check_same_thread=False
        )
        self.addCleanup(other.close)
        other.execute("BEGIN IMMEDIATE")
        threading.Timer(0.3, other.rollback).start()
        self.tap("Pick up a parcel", "2026-10-13", True)
        self.assertEqual(self.stored("Pick up a parcel")[0], "done")

    def test_habit_tick_stays_visible_today_and_undo_restores_its_detail(self):
        inbox = InboxStore(self.root, write=True)
        try:
            habit_id = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Go gym",
                    "task": {
                        "title": "Go gym",
                        "detail": "",
                        "timezone": "Europe/London",
                        "repeat": {
                            "interval_days": 2,
                            "start": "2026-10-12",
                            "anchor": "last_completion",
                            "miss_policy": "chase",
                        },
                    },
                },
                "ses_synthetic",
                "gym",
                NOW.isoformat(),
            )["task_id"]
            TaskStore(inbox).mutate(
                habit_id,
                1,
                {"status": "done", "confirmed_completion": True, "detail": "Legs day."},
                "ses_synthetic",
                "gym-12",
                NOW.isoformat(),
                day="2026-10-12",
                actual=True,
            )
        finally:
            inbox.close()
        self.assertTrue(self.rows()["Go gym", "2026-10-12"]["tickable"])
        self.assertNotIn(
            ("Go gym", "2026-10-13"), self.rows()
        )  # Two-day gap after Monday.
        receipt = self.tap("Go gym", "2026-10-12", False)
        self.assertNotIn(("Go gym", "2026-10-12"), self.rows())
        tick(
            self.app,
            {
                "id": receipt["id"],
                "date": "2026-10-12",
                "revision": receipt["revision"],
                "done": True,
                "key": "undo-key-0000000002",
            },
        )
        inbox = InboxStore(self.root)
        try:
            self.assertEqual(
                [
                    (r["date"], r["detail"])
                    for r in inbox.db.execute(
                        "SELECT date, detail FROM task_occurrences WHERE task_id=? AND status='done' ORDER BY date",
                        (habit_id,),
                    )
                ],
                [("2026-10-12", "Legs day.")],
            )
        finally:
            inbox.close()
        wednesday = BrowserApp(
            self.root, now=lambda: datetime(2026, 10, 14, 12, tzinfo=UTC)
        )
        self.tap("Go gym", "2026-10-14", True, app=wednesday)
        row = self.rows(wednesday)["Go gym", "2026-10-14"]
        self.assertEqual((row["status"], row["tickable"]), ("done", True))

    def test_page_offers_disabled_tap_targets_and_widget_rows_carry_tick_fields(self):
        markup = snapshot(self.app, 0)["view"]
        self.assertRegex(
            markup,
            r'<button class="task-state task-tick" id="tick-2026-10-13-task_\w+" type="button" disabled '
            r'data-tick-id="task_\w+" data-tick-date="2026-10-13" data-tick-revision="\d+" data-tick-done="false" '
            r'aria-label="Mark “Pick up a parcel” done"',
        )
        self.assertIn('aria-label="Mark “Review the outline” not done"', markup)
        self.assertNotIn('data-tick-date="2026-10-15"', markup)
        days = compact(self.app)["days"]
        methods = next(t for t in days[0]["tasks"] if t["text"] == "Draft the methods")
        self.assertEqual(
            {k: v for k, v in methods.items() if k not in ("id", "revision")},
            {
                "text": "Draft the methods",
                "done": False,
                "tickable": True,
                "kind": "todo",
                "cadence": "",
                "status": "partial",
                "project": "Atlas",
                "optional": False,
                "time_of_day": "",
            },
        )
        # Future rows carry their tick fields for the widget's cached next day; markers never do.
        layout = days[2]["tasks"][0]
        self.assertEqual(
            (layout["text"], layout["tickable"], layout["optional"], "id" in layout),
            ("Try the new figure layout", False, True, True),
        )
        marker = next(
            t for t in days[3]["tasks"] if t["text"].startswith("Deadline only")
        )
        self.assertEqual((marker["kind"], "id" in marker), ("deadline", False))

    def test_routine_comes_back_unticked_at_04_00_from_the_synced_next_day(self):
        inbox = InboxStore(self.root, write=True)
        try:
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Take the pill",
                    "task": {
                        "title": "Take the pill",
                        "timezone": "Europe/London",
                        "repeat": {"interval_days": 1, "start": "2026-10-12"},
                    },
                },
                "ses_synthetic",
                "pill",
                NOW.isoformat(),
            )
        finally:
            inbox.close()
        # 03:30 on Wednesday in London: Tuesday is still today.
        night = BrowserApp(
            self.root, now=lambda: datetime(2026, 10, 14, 2, 30, tzinfo=UTC)
        )
        self.tap("Take the pill", "2026-10-13", True, app=night)
        synced = compact(night)
        tuesday, wednesday = synced["days"][0], synced["days"][1]
        pill = next(t for t in wednesday["tasks"] if t["text"] == "Take the pill")
        self.assertEqual(synced["today"], "2026-10-13")
        self.assertTrue(
            next(t for t in tuesday["tasks"] if t["text"] == "Take the pill")["done"]
        )
        self.assertEqual(
            (pill["done"], pill["tickable"], pill["kind"], pill["cadence"]),
            (False, False, "routine", "Every day"),
        )
        self.assertIn(
            "You can tick these on the day.", snapshot(night, 1, "day")["view"]
        )
        tap = {
            "id": pill["id"],
            "date": "2026-10-14",
            "revision": pill["revision"],
            "done": True,
        }
        with self.assertRaisesRegex(ValueError, "invalid_date"):
            tick(night, {**tap, "key": "night-key-00000001"})
        # 04:00: Wednesday is today, the pill is back unticked, and the cached row ticks as it is.
        morning = BrowserApp(
            self.root, now=lambda: datetime(2026, 10, 14, 3, tzinfo=UTC)
        )
        self.assertEqual(compact(morning)["today"], "2026-10-14")
        self.assertTrue(self.rows(morning)["Take the pill", "2026-10-14"]["tickable"])
        self.assertIn("0 of 1 done", snapshot(morning, 0, "day")["view"])
        self.assertTrue(tick(morning, {**tap, "key": "dawn-key-000000001"})["saved"])
        self.assertTrue(self.rows(morning)["Take the pill", "2026-10-13"]["done"])

    def test_http_tap_needs_csrf_and_reports_conflicts(self):
        server = start_server(self.app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        origin = f"http://127.0.0.1:{server.server_port}"
        row = self.rows()["Pick up a parcel", "2026-10-13"]

        def post(body, csrf=self.app.csrf):
            try:
                response = urlopen(
                    Request(
                        origin + "/api/schedule/tick",
                        data=json.dumps(body).encode(),
                        headers={
                            "Origin": origin,
                            "X-Briefing-CSRF": csrf,
                            "Content-Type": "application/json",
                        },
                    ),
                    timeout=3,
                )
            except HTTPError as error:
                response = error
            with response:
                return response.status, json.loads(response.read())

        body = {
            "id": row["task_id"],
            "date": "2026-10-13",
            "revision": row["revision"],
            "done": True,
            "key": "http-key-000000001",
        }
        self.assertEqual(post(body, "wrong")[0], 403)
        self.assertEqual(self.stored("Pick up a parcel")[0], "open")
        status, result = post(body)
        self.assertEqual(
            (status, result["done"], result["revision"]),
            (200, True, row["revision"] + 1),
        )
        status, result = post({**body, "done": False, "key": "http-key-000000002"})
        self.assertEqual(status, 409)
        self.assertIn("changed since the page loaded", result["error"])
        self.assertEqual(
            post({**body, "date": "2026-10-15", "key": "http-key-000000003"})[0], 400
        )

    def test_saved_day_queries_single_day_range_not_full_week(self):
        from goodmorning.calendar.calendar_store import CalendarStore
        from goodmorning.web.schedule import saved_day

        CalendarStore(str(self.root / "calendar.sqlite")).close()
        queried = []
        orig_query = CalendarStore.query

        def spy_query(store_self, start, end, *args, **kwargs):
            queried.append((start, end))
            return orig_query(store_self, start, end, *args, **kwargs)

        with patch.object(CalendarStore, "query", autospec=True, side_effect=spy_query):
            result = saved_day(self.root, "Europe/London", self.app.now(), 0)
        self.assertEqual(len(result["days"]), 1)
        self.assertEqual(len(queried), 1)
        start, end = queried[0]
        self.assertEqual((end.date() - start.date()).days, 1)
        self.assertEqual(start.date().isoformat(), result["days"][0]["date"])


if __name__ == "__main__":
    unittest.main()
