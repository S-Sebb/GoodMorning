"""Flexible habits in TaskStore (unified into inbox.sqlite) and the custom.py compatibility adapter."""

import contextlib
import io
import json
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT, FakeChamber

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "src"))

from goodmorning.records import custom as custom_cli
from goodmorning.records.inbox_store import InboxStore
from goodmorning.records.inbox_store import initialize as inbox_init
from goodmorning.records.task_store import TaskStore, is_flexible, is_habit

PROFILE = "city: London, GB\ntimezone: Europe/London\nnews_country: GB\nsecretary_language: English\n"
DONE = {"status": "done", "confirmed_completion": True}


def mkruntime(test):
    temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
    test.addCleanup(temp.cleanup)
    root = Path(temp.name)
    (root / "profile.md").write_text(PROFILE)
    inbox_init(str(root))
    return root


def gym_repeat(**over):
    base = {
        "interval_days": 2,
        "start": "2026-10-13",
        "anchor": "last_completion",
        "miss_policy": "chase",
        "weekly_cap": 3,
        "nightly": "always",
    }
    base.update(over)
    return base


class FlexibleHabitTests(unittest.TestCase):
    def setUp(self):
        self.root = mkruntime(self)

    def add(self, repeat=None, key="k1", title="Go gym", **extra):
        inbox = InboxStore(self.root, write=True)
        try:
            return inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": title,
                    "task": {
                        "title": title,
                        "detail": "stay fit",
                        "timezone": "Europe/London",
                        "repeat": repeat if repeat is not None else gym_repeat(),
                        **extra,
                    },
                },
                "ses_test",
                key,
                "2026-10-13T10:00:00+01:00",
            )
        finally:
            inbox.close()

    def test_invalid_flexible_repeat_writes_nothing(self):
        inbox = InboxStore(self.root, write=True)
        try:
            for bad_repeat in (
                {"start": "2026-10-13", "anchor": "last_completion"},
                {"monthdays": [1], "start": "2026-10-13", "miss_policy": "chase"},
                {"interval_days": 2, "start": "2026-10-13", "weekly_cap": 9},
                {"interval_days": 2, "start": "2026-10-13", "anchor": "bogus"},
                {"interval_days": 2, "start": "2026-10-13", "nightly": "sometimes"},
            ):
                with self.assertRaisesRegex(ValueError, "invalid_input"):
                    inbox.mutate(
                        "add",
                        {
                            "kind": "todo",
                            "raw": "Bad habit",
                            "task": {
                                "title": "Bad habit",
                                "timezone": "Europe/London",
                                "repeat": bad_repeat,
                            },
                        },
                        "ses_test",
                        "bad-" + str(bad_repeat),
                        "2026-10-13T10:00:00+01:00",
                    )
            self.assertEqual(list(TaskStore(inbox).all()), [])
        finally:
            inbox.close()

    def test_flexible_repeat_auto_marks_habit_and_replays(self):
        receipt = self.add()
        inbox = InboxStore(self.root, write=False)
        try:
            shown = TaskStore(inbox).show(receipt["task_id"])
            self.assertEqual(shown["revision"], 1)
            self.assertEqual(shown["repeat"]["interval_days"], 2)
            self.assertTrue(shown["habit"])
            self.assertTrue(is_habit(shown))
            self.assertTrue(is_flexible(shown["repeat"]))
            self.assertEqual(shown["category"], "habit")
        finally:
            inbox.close()
        replay = self.add()
        self.assertTrue(replay["replayed"])
        self.assertEqual(replay["task_id"], receipt["task_id"])
        self.assertFalse((self.root / "custom.sqlite").exists())

    def test_due_chase_and_reanchor(self):
        task_id = self.add()["task_id"]
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            task = store.show(task_id)
            self.assertTrue(store.repeat_due(task, "2026-10-13")["due"])
            missed = store.repeat_due(task, "2026-10-14")
            self.assertTrue(missed["due"])
            self.assertEqual(missed["reason"], "chasing_missed")
            # Complete on 13th -> next is 15th.
            store.mutate(
                task_id,
                1,
                DONE,
                "ses_test",
                "done13",
                "2026-10-13T20:00:00+01:00",
                day="2026-10-13",
                actual=True,
            )
            task = store.show(task_id)
            self.assertEqual(
                store.repeat_due(task, "2026-10-14")["reason"], "waiting_gap"
            )
            self.assertTrue(store.repeat_due(task, "2026-10-15")["due"])
        finally:
            inbox.close()

    def test_weekly_cap_stops(self):
        repeat = gym_repeat(anchor="fixed", miss_policy="fixed", weekly_cap=2)
        task_id = self.add(repeat=repeat, key="cap1")["task_id"]
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            # Mon 2026-10-12 and Tue 2026-10-13 are same Mon-Sun week.
            store.mutate(
                task_id,
                1,
                DONE,
                "ses_test",
                "c1",
                "2026-10-12T20:00:00+01:00",
                day="2026-10-12",
                actual=True,
            )
            store.mutate(
                task_id,
                2,
                DONE,
                "ses_test",
                "c2",
                "2026-10-13T20:00:00+01:00",
                day="2026-10-13",
                actual=True,
            )
            decision = store.repeat_due(store.show(task_id), "2026-10-14")
            self.assertFalse(decision["due"])
            self.assertEqual(decision["reason"], "weekly_cap_reached")
            self.assertEqual(decision["weekly_count"], 2)
        finally:
            inbox.close()

    def test_future_completion_refused_and_closed_reports_rejected(self):
        task_id = self.add(key="w1")["task_id"]
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        store = TaskStore(inbox)
        now = "2026-10-13T20:00:00+01:00"
        with self.assertRaisesRegex(ValueError, "future"):
            store.mutate(
                task_id, 1, DONE, "ses_test", "fut", now, day="2026-10-14", actual=True
            )
        store.mutate(task_id, 1, {"detail": "evenings"}, "ses_test", "u1", now)
        for call, error in [
            (
                lambda: store.mutate(
                    task_id,
                    1,
                    DONE,
                    "ses_test",
                    "stale",
                    now,
                    day="2026-10-13",
                    actual=True,
                ),
                "write_conflict",
            ),
            (
                lambda: store.mutate(
                    task_id, 2, {"detail": "nights"}, "ses_test", "u1", now
                ),
                "request_conflict",
            ),
            (
                lambda: store.mutate(
                    task_id,
                    2,
                    {"status": "done"},
                    "ses_test",
                    "r1",
                    now,
                    day="2026-10-13",
                ),
                "confirmation_required",
            ),
        ]:
            with self.assertRaisesRegex(ValueError, error):
                call()
        store.mutate(
            task_id, 2, {"status": "cancelled"}, "ses_test", "close-cancel", now
        )
        with self.assertRaisesRegex(ValueError, "closed task"):
            store.mutate(
                task_id,
                3,
                DONE,
                "ses_test",
                "r-cancel",
                now,
                day="2026-10-13",
                actual=True,
            )

    def test_due_decisions_cover_each_reason(self):
        weekdays = {
            "weekdays": [0, 2],
            "start": "2026-10-12",
            "anchor": "fixed",
            "miss_policy": "fixed",
            "weekly_cap": None,
            "nightly": "due_only",
        }
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        store = TaskStore(inbox)
        for n, (over, done, day, expected) in enumerate(
            [
                (weekdays, [], "2026-10-14", (True, "due", "2026-10-14")),
                (weekdays, [], "2026-10-13", (False, "off_cadence", "2026-10-12")),
                (
                    {"anchor": "fixed"},
                    [],
                    "2026-10-14",
                    (True, "chasing_missed", "2026-10-13"),
                ),
                (
                    {"anchor": "fixed"},
                    ["2026-10-13"],
                    "2026-10-13",
                    (False, "already_done", "2026-10-13"),
                ),
                (
                    {"miss_policy": "fixed"},
                    ["2026-10-13"],
                    "2026-10-16",
                    (False, "off_cadence", "2026-10-15"),
                ),
                (
                    {"miss_policy": "fixed"},
                    ["2026-10-13"],
                    "2026-10-17",
                    (True, "due", "2026-10-17"),
                ),
                ({}, [], "2026-10-12", (False, "before_start", "2026-10-13")),
                (None, [], "2026-10-13", (False, "closed", "")),
            ]
        ):
            with self.subTest(over=over, day=day):
                repeat = gym_repeat(**over or {})
                if "weekdays" in repeat:
                    del repeat["interval_days"]
                task_id = self.add(repeat=repeat, key=f"due-{n}")["task_id"]
                revision = 1
                for d in done:
                    revision = store.mutate(
                        task_id,
                        revision,
                        DONE,
                        "ses_test",
                        f"done-{n}-{d}",
                        d + "T20:00:00+01:00",
                        day=d,
                        actual=True,
                    )["revision"]
                if over is None:
                    store.mutate(
                        task_id,
                        revision,
                        {"status": "cancelled"},
                        "ses_test",
                        f"close-{n}",
                        "2026-10-13T20:00:00+01:00",
                    )
                decision = store.repeat_due(store.show(task_id), day)
                self.assertEqual(
                    (decision["due"], decision["reason"], decision["next_due"]),
                    expected,
                )

    def test_habit_receipts_appear_in_chat_actions_and_secretary_context(self):
        from goodmorning.records.workflow import secretary_context
        from goodmorning.web.chat_actions import read_changes

        task_id = self.add(key="hl1", title="Go gym")["task_id"]
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            store.mutate(
                task_id,
                1,
                {"detail": "mornings"},
                "ses_test",
                "hl-edit",
                "2026-10-13T11:00:00+01:00",
            )
            store.mutate(
                task_id,
                2,
                DONE,
                "ses_test",
                "hl-done",
                "2026-10-13T20:00:00+01:00",
                day="2026-10-13",
                actual=True,
            )
        finally:
            inbox.close()
        ctx = secretary_context(self.root, today="2026-10-14")
        self.assertNotIn("custom", ctx)
        self.assertNotIn("habits", ctx)
        self.assertEqual(
            [(t["id"], t.get("habit")) for t in ctx["active_tasks"]["items"]],
            [(task_id, True)],
        )
        changes, unavailable = read_changes(self.root, "ses_test")
        self.assertFalse(unavailable)
        tasks = [c for c in changes if c["action"]["target"] == "task"]
        self.assertEqual(
            [c["action"]["operation"] for c in tasks],
            ["added", "updated", "completed"],
        )
        self.assertTrue(all(c["text"] == "Go gym" for c in tasks))

    def test_custom_cli_compatibility_adapter_delegates_to_task_store_without_custom_sqlite(
        self,
    ):
        def run_cli(args, payload=None):
            stdin = (
                io.StringIO(json.dumps(payload))
                if payload is not None
                else io.StringIO("")
            )
            with (
                patch("sys.stdin", stdin),
                contextlib.redirect_stdout(io.StringIO()) as out,
            ):
                code = custom_cli.main(["--secretary-dir", str(self.root), *args])
            return code, json.loads(out.getvalue())

        code, added = run_cli(
            [
                "--add",
                "--session",
                "ses_compat",
                "--request-key",
                "ck1",
                "--input-stdin",
            ],
            {
                "title": "Stretch daily",
                "timezone": "Europe/London",
                "policy": {
                    "base": "interval_days",
                    "interval_days": 2,
                    "start": "2026-10-13",
                    "anchor": "last_completion",
                    "miss_policy": "chase",
                    "weekly_cap": 3,
                    "nightly": "always",
                },
            },
        )
        self.assertEqual((code, added["saved"], added["revision"]), (0, True, 1))
        self.assertFalse((self.root / "custom.sqlite").exists())

        code, shown = run_cli(["--show", added["id"]])
        self.assertEqual(
            (code, shown["habit"], shown["repeat"]["interval_days"]), (0, True, 2)
        )

        code, updated = run_cli(
            [
                "--update",
                added["id"],
                "--expect-revision",
                "1",
                "--session",
                "ses_compat",
                "--request-key",
                "ck2",
                "--input-stdin",
            ],
            {"time_of_day": "evening"},
        )
        self.assertEqual((code, updated["saved"], updated["revision"]), (0, True, 2))

        code, reported = run_cli(
            [
                "--report",
                added["id"],
                "--date",
                "2026-10-13",
                "--expect-revision",
                "2",
                "--session",
                "ses_compat",
                "--request-key",
                "ck3",
                "--input-stdin",
            ],
            DONE,
        )
        self.assertEqual((code, reported["saved"], reported["revision"]), (0, True, 3))

        code, brief = run_cli(["--briefing", "gn", "--date", "2026-10-14"])
        self.assertEqual((code, brief["total"]), (0, 1))
        self.assertEqual(brief["items"][0]["reason"], "waiting_gap")
        self.assertFalse((self.root / "custom.sqlite").exists())


class CustomPreflightTests(unittest.TestCase):
    """Focused evening check: flexible habit due and rest-day rows work through unified TaskStore."""

    def setUp(self):
        from goodmorning.web.briefing_server import BrowserApp

        self.root = mkruntime(self)
        (self.root / "daily").mkdir()
        inbox = InboxStore(self.root, write=True)
        try:
            receipt = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Go gym",
                    "task": {
                        "title": "Go gym",
                        "detail": "stay fit",
                        "timezone": "Europe/London",
                        "repeat": gym_repeat(),
                    },
                },
                "ses_test",
                "pre1",
                "2026-10-13T10:00:00+01:00",
            )
            self.task_id = receipt["task_id"]
        finally:
            inbox.close()
        self.chamber = FakeChamber()
        self.app = BrowserApp(
            self.root,
            self.chamber,
            now=lambda: datetime(2026, 10, 13, 12, tzinfo=UTC),
            preflight=True,
        )
        self.job = {
            "id": "b" * 32,
            "date": "2026-10-13",
            "kind": "gn",
            "session": "ses_test",
            "state": "running",
            "workflow": 2,
        }
        self.app.jobs["2026-10-13.gn"] = self.job
        self.app.save_jobs()

    def test_habit_appears_in_evening_check_and_completes_once(self):
        from goodmorning.briefings.briefing_preflight import answer, initialize

        context = initialize(self.root, self.job)
        choices = [
            t for t in context.get("feedback_tasks", []) if t["task_id"] == self.task_id
        ]
        self.assertEqual(len(choices), 1)
        self.assertIn(
            choices[0]["id"],
            [o["value"] for o in context["form"]["fields"][0]["options"]],
        )
        result = answer(
            self.root,
            self.job,
            {"completed": [choices[0]["id"]], "details": "No other updates"},
        )
        self.assertTrue(result["feedback"]["saved"])
        self.assertIn("Go gym", result["feedback"]["completed"])
        inbox = InboxStore(self.root, write=False)
        try:
            store = TaskStore(inbox)
            task = store.show(self.task_id)
            decision = store.repeat_due(task, "2026-10-14")
            self.assertEqual(decision["reason"], "waiting_gap")
            self.assertEqual(decision["weekly_count"], 1)
        finally:
            inbox.close()
        # Same input replays instead of double-recording.
        again = answer(
            self.root,
            self.job,
            {"completed": [choices[0]["id"]], "details": "No other updates"},
        )
        self.assertTrue(again["feedback"]["saved"])
        inbox = InboxStore(self.root, write=False)
        try:
            store = TaskStore(inbox)
            replayed = store.show(self.task_id)
            self.assertEqual(replayed["revision"], task["revision"])
            self.assertEqual(
                store.repeat_due(replayed, "2026-10-14")["weekly_count"], 1
            )
        finally:
            inbox.close()

    def report_gym(self, day):
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            store.mutate(
                self.task_id,
                store.show(self.task_id)["revision"],
                DONE,
                "ses_test",
                "gym-" + day,
                day + "T20:00:00+01:00",
                day=day,
                actual=True,
            )
        finally:
            inbox.close()

    def evening(self, day, mark="e"):
        job = {**self.job, "id": day.replace("-", "") + mark * 24, "date": day}
        self.app.jobs[day + ".gn"] = job
        self.app.save_jobs()
        return job

    def test_rest_day_is_an_optional_tick_and_records_only_when_ticked(self):
        from goodmorning.briefings.briefing_preflight import answer, initialize

        self.report_gym("2026-10-13")
        for ticked in (False, True):
            with self.subTest(ticked=ticked):
                job = self.evening("2026-10-14", "f" if ticked else "e")
                context = initialize(self.root, job)
                fields = {field["key"]: field for field in context["form"]["fields"]}
                self.assertNotIn("completed", fields)
                [option] = fields["completed_longterm"]["options"]
                self.assertEqual((option["label"], option["rest"]), ("Go gym", True))
                self.assertIn("Oct 15", option["description"])  # The next visit's date.
                result = answer(
                    self.root,
                    job,
                    {
                        "completed_longterm": [option["value"]] if ticked else [],
                        "details": "No other updates",
                    },
                )
                self.assertEqual("Go gym" in result["feedback"]["completed"], ticked)
                inbox = InboxStore(self.root, write=False)
                try:
                    days = [
                        row[0]
                        for row in inbox.db.execute(
                            "SELECT date FROM task_occurrences WHERE task_id=? AND status='done' ORDER BY date",
                            (self.task_id,),
                        )
                    ]
                finally:
                    inbox.close()
                self.assertEqual(
                    days, ["2026-10-13", "2026-10-14"] if ticked else ["2026-10-13"]
                )

    def test_schedule_already_done_today_is_not_asked_again(self):
        from goodmorning.briefings.briefing_preflight import initialize

        self.report_gym("2026-10-13")
        context = initialize(self.root, self.job)
        self.assertFalse(
            any(
                not task["done"] and task["task_id"] == self.task_id
                for task in context.get("feedback_tasks", [])
            )
        )
        self.assertNotIn(
            "completed_longterm", {field["key"] for field in context["form"]["fields"]}
        )


if __name__ == "__main__":
    unittest.main()
