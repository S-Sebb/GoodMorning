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

    def test_cancelled_occurrence_resolves_chasing_without_counting_as_done(self):
        # Fixed anchor + chase: cancelling Monday (2026-10-12) stops Tuesday from chasing it.
        fixed_id = self.add(
            repeat={
                "interval_days": 2,
                "start": "2026-10-12",
                "anchor": "fixed",
                "miss_policy": "chase",
            },
            key="cancel-fixed",
        )["task_id"]
        # Last-completion anchor + chase: done Mon (12), next due Wed (14); cancelling Wed stops Thu chasing.
        reanchor_id = self.add(
            repeat={
                "interval_days": 2,
                "start": "2026-10-12",
                "anchor": "last_completion",
                "miss_policy": "chase",
            },
            key="cancel-reanchor",
        )["task_id"]
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        store = TaskStore(inbox)

        store.mutate(
            fixed_id,
            1,
            {"status": "cancelled"},
            "ses_test",
            "cancel-mon",
            "2026-10-12T18:00:00+01:00",
            day="2026-10-12",
        )
        tue = store.repeat_due(store.show(fixed_id), "2026-10-13")
        self.assertEqual(
            (tue["due"], tue["reason"], tue["weekly_count"]), (False, "off_cadence", 0)
        )
        wed = store.repeat_due(store.show(fixed_id), "2026-10-14")
        self.assertEqual((wed["due"], wed["reason"]), (True, "due"))

        store.mutate(
            reanchor_id,
            1,
            DONE,
            "ses_test",
            "done-mon",
            "2026-10-12T18:00:00+01:00",
            day="2026-10-12",
            actual=True,
        )
        store.mutate(
            reanchor_id,
            2,
            {"status": "cancelled"},
            "ses_test",
            "cancel-wed",
            "2026-10-14T18:00:00+01:00",
            day="2026-10-14",
        )
        wed_r = store.repeat_due(store.show(reanchor_id), "2026-10-14")
        self.assertEqual((wed_r["due"], wed_r["reason"]), (False, "cancelled"))
        thu_r = store.repeat_due(store.show(reanchor_id), "2026-10-15")
        self.assertEqual(
            (thu_r["due"], thu_r["reason"], thu_r["weekly_count"]),
            (False, "waiting_gap", 1),
        )
        fri_r = store.repeat_due(store.show(reanchor_id), "2026-10-16")
        self.assertEqual((fri_r["due"], fri_r["reason"]), (True, "due"))

    def test_cancelling_future_occurrence_does_not_hide_todays_chase_or_due(self):
        # Fixed + chase: start Mon 12, miss Mon 12, cancel future Wed 14 -> Tue 13 must still chase Mon 12.
        fixed_id = self.add(
            repeat={
                "interval_days": 2,
                "start": "2026-10-12",
                "anchor": "fixed",
                "miss_policy": "chase",
            },
            key="future-cancel-fixed",
        )["task_id"]
        # Last-completion + chase: done Mon 12 -> due Wed 14; cancel future Fri 16 -> Wed 14 still due & Thu 15 still chases.
        reanchor_id = self.add(
            repeat={
                "interval_days": 2,
                "start": "2026-10-12",
                "anchor": "last_completion",
                "miss_policy": "chase",
            },
            key="future-cancel-reanchor",
        )["task_id"]
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        store = TaskStore(inbox)

        store.mutate(
            fixed_id,
            1,
            {"status": "cancelled"},
            "ses_test",
            "cancel-future-wed",
            "2026-10-13T09:00:00+01:00",
            day="2026-10-14",
        )
        tue_fixed = store.repeat_due(store.show(fixed_id), "2026-10-13")
        self.assertEqual(
            (tue_fixed["due"], tue_fixed["reason"]), (True, "chasing_missed")
        )

        store.mutate(
            reanchor_id,
            1,
            DONE,
            "ses_test",
            "done-mon-fc",
            "2026-10-12T18:00:00+01:00",
            day="2026-10-12",
            actual=True,
        )
        # Insert future cancelled occurrence on Fri 16 ahead of time.
        store.db.execute(
            "INSERT INTO task_occurrences(id,task_id,date,revision,status,detail) VALUES (?,?,?,?,?,?)",
            (
                "oc_0123456789abcdef",
                reanchor_id,
                "2026-10-16",
                1,
                "cancelled",
                "",
            ),
        )
        store.db.commit()
        wed_r = store.repeat_due(store.show(reanchor_id), "2026-10-14")
        self.assertEqual((wed_r["due"], wed_r["reason"]), (True, "due"))
        thu_r = store.repeat_due(store.show(reanchor_id), "2026-10-15")
        self.assertEqual((thu_r["due"], thu_r["reason"]), (True, "chasing_missed"))

    def test_include_dates_honored_during_last_completion_waiting_gap(self):
        task_id = self.add(
            repeat={
                "interval_days": 3,
                "start": "2026-10-12",
                "anchor": "last_completion",
                "miss_policy": "chase",
                "weekly_cap": 2,
                "include": ["2026-10-13", "2026-10-14"],
                "exclude": ["2026-10-14"],
            },
            key="inc-gap",
        )["task_id"]
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        store = TaskStore(inbox)
        store.mutate(
            task_id,
            1,
            DONE,
            "ses_test",
            "inc-done-12",
            "2026-10-12T20:00:00+01:00",
            day="2026-10-12",
            actual=True,
        )
        # 2026-10-13 is inside the 3-day gap after 10-12, but explicitly included -> due!
        self.assertEqual(
            store.repeat_due(store.show(task_id), "2026-10-13")["due"], True
        )
        # Exclusions still win over include.
        self.assertEqual(
            store.repeat_due(store.show(task_id), "2026-10-14")["due"], False
        )
        # Weekly cap still applies even to included dates once cap is hit.
        store.mutate(
            task_id,
            2,
            DONE,
            "ses_test",
            "inc-done-13",
            "2026-10-13T20:00:00+01:00",
            day="2026-10-13",
            actual=True,
        )
        self.assertEqual(
            store.repeat_due(store.show(task_id), "2026-10-13")["reason"],
            "weekly_cap_reached",
        )

    def test_habit_tick_allows_off_plan_non_future_days_and_rejects_future(self):
        task_id = self.add(
            repeat={
                "interval_days": 2,
                "start": "2026-10-12",
                "anchor": "last_completion",
                "miss_policy": "chase",
                "weekly_cap": 1,
            },
            key="offplan-tick",
        )["task_id"]
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        store = TaskStore(inbox)
        # Tick Mon 12th -> now weekly_cap=1 is reached and Tue 13th is also in waiting_gap.
        r1 = store.tick(
            task_id,
            1,
            "2026-10-12",
            True,
            "schedule",
            "tk-12",
            "2026-10-13T18:00:00+01:00",
        )
        self.assertTrue(r1["saved"])
        # Ticking off-plan Tue 13th (non-future) still succeeds (e.g. stale screen or extra workout).
        r2 = store.tick(
            task_id,
            r1["revision"],
            "2026-10-13",
            True,
            "schedule",
            "tk-13",
            "2026-10-13T18:05:00+01:00",
        )
        self.assertTrue(r2["saved"])
        # Immediate undo removes Tue 13th cleanly.
        r3 = store.tick(
            task_id,
            r2["revision"],
            "2026-10-13",
            False,
            "schedule",
            "tk-13-undo",
            "2026-10-13T18:06:00+01:00",
        )
        self.assertTrue(r3["saved"])
        # Future off-plan day is rejected.
        with self.assertRaisesRegex(ValueError, "future"):
            store.tick(
                task_id,
                r3["revision"],
                "2026-10-15",
                True,
                "schedule",
                "tk-future",
                "2026-10-13T18:07:00+01:00",
            )
        # Future SCHEDULED habit day (e.g. Oct 14 when now is Oct 13) is also rejected before occurrence().
        scheduled_future_id = self.add(
            repeat={
                "interval_days": 1,
                "start": "2026-10-13",
                "anchor": "fixed",
                "miss_policy": "fixed",
            },
            habit=True,
            key="scheduled-future-tick",
        )["task_id"]
        with self.assertRaisesRegex(ValueError, "future"):
            store.tick(
                scheduled_future_id,
                1,
                "2026-10-14",
                True,
                "schedule",
                "tk-sched-future",
                "2026-10-13T18:08:00+01:00",
            )

    def test_deploy_window_cuoc_checkin_selection_completes_migrated_cu_task(self):
        # Simulate a migrated cu_* habit row and an in-flight pre-migration check-in payload using cuoc_*.
        cu_id = "cu_" + "a" * 16
        inbox = InboxStore(self.root, write=True)
        self.addCleanup(inbox.close)
        inbox.db.execute(
            "INSERT INTO entries(id,revision,kind,status,project,created_at,updated_at,raw,summary,context,questions,needs_review,reviewed_event,review_after) "
            "VALUES ('ib_0123456789abcdef',1,'todo','confirmed','','2026-10-13T08:00:00+01:00','2026-10-13T08:00:00+01:00','Go gym','Go gym','','[]',0,0,'')"
        )
        inbox.db.execute(
            "INSERT INTO tasks(id,source_entry_id,revision,created_at,updated_at,data) VALUES (?,?,?,?,?,?)",
            (
                cu_id,
                "ib_0123456789abcdef",
                1,
                "2026-10-13T08:00:00+01:00",
                "2026-10-13T08:00:00+01:00",
                json.dumps(
                    {
                        "title": "Go gym",
                        "detail": "",
                        "project": "",
                        "optional": False,
                        "priority": "",
                        "status": "open",
                        "due_date": "",
                        "due_at": "",
                        "planned_date": "",
                        "timezone": "Europe/London",
                        "repeat": gym_repeat(),
                        "defer_until": "",
                        "calendar_event_id": "",
                        "habit": True,
                    }
                ),
            ),
        )
        inbox.db.commit()
        store = TaskStore(inbox)
        # Due day with legacy cuoc_ ID completes cleanly.
        res = store.complete_day(
            [
                {
                    "id": f"cuoc_{'a' * 16}_20261013",
                    "task_id": cu_id,
                    "revision": 1,
                    "custom": True,
                }
            ],
            "2026-10-13",
            "browser:legacy",
            "browser-feedback:legacy-1",
            "2026-10-13T21:00:00+01:00",
            "Done",
        )
        self.assertTrue(res["saved"])
        # Rest day with legacy cuoc_ ID (rest_day=True, no explicit actual flag) also completes cleanly.
        res2 = store.complete_day(
            [
                {
                    "id": f"cuoc_{'a' * 16}_20261014",
                    "task_id": cu_id,
                    "revision": 2,
                    "custom": True,
                    "rest_day": True,
                }
            ],
            "2026-10-14",
            "browser:legacy",
            "browser-feedback:legacy-2",
            "2026-10-14T21:00:00+01:00",
            "Extra session",
        )
        self.assertTrue(res2["saved"])
        # Mismatched date in cuoc_ is still rejected.
        with self.assertRaisesRegex(ValueError, "unknown_occurrence"):
            store.complete_day(
                [
                    {
                        "id": f"cuoc_{'a' * 16}_20261013",
                        "task_id": cu_id,
                        "revision": 3,
                        "custom": True,
                    }
                ],
                "2026-10-15",
                "browser:legacy",
                "browser-feedback:legacy-bad",
                "2026-10-15T21:00:00+01:00",
                "Bad",
            )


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
