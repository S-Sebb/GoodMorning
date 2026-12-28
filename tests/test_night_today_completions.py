"""Regression tests for night briefing Today section across all completion channels (#476, #478)."""

import json
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.request import Request, urlopen

from support import TEMP_ROOT, complete_profile, start_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.briefings import briefing_guides, briefing_job
from goodmorning.briefings.briefing_job import (
    act,
    next_step,
    quiet_evening,
)
from goodmorning.briefings.briefing_preflight import answer, initialize
from goodmorning.briefings.briefing_stream import load as load_checkpoint
from goodmorning.briefings.briefing_stream import paths as stream_paths
from goodmorning.calendar.calendar_store import CalendarStore
from goodmorning.records import letters, routing
from goodmorning.records.inbox_store import InboxStore
from goodmorning.records.inbox_store import initialize as init_v2
from goodmorning.records.task_store import TaskStore, occurrence_id
from goodmorning.web import schedule
from goodmorning.web.briefing_server import BrowserApp


class NightTodayCompletionChannelTests(unittest.TestCase):
    DAY = "2026-10-13"
    YESTERDAY = "2026-10-12"
    NOW_DT = datetime(2026, 10, 13, 18, 0, tzinfo=UTC)  # 19:00 Europe/London
    NOW = "2026-10-13T19:00:00+01:00"

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        complete_profile(self.root)
        (self.root / "profile.md").write_text(
            (self.root / "profile.md").read_text() + 'weekly_letter: "false"\n'
        )
        (self.root / "daily").mkdir()
        init_v2(self.root)
        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        cal.close()
        self.app = BrowserApp(self.root, now=lambda: self.NOW_DT)
        self._keys = iter(range(1000))

    def _key(self, prefix="k"):
        return f"{prefix}-{next(self._keys):06d}"

    def add_task(self, title, **fields):
        inbox = InboxStore(self.root, write=True)
        try:
            receipt = inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": title,
                    "task": {"title": title, **fields},
                },
                "ses_test",
                self._key("add"),
                self.NOW,
            )
            return receipt["id"], receipt["task_id"]
        finally:
            inbox.close()

    def add_habit(self, title, *, start=None, interval_days=1):
        return self.add_task(
            title,
            timezone="Europe/London",
            repeat={
                "interval_days": interval_days,
                "start": start or self.YESTERDAY,
                "anchor": "last_completion",
                "miss_policy": "chase",
            },
            habit=True,
        )

    def make_gn_job(self, job_id="a" * 32, *, session="ses_gn", language="en"):
        job = {
            "id": job_id,
            "date": self.DAY,
            "kind": "gn",
            "session": session,
            "state": "preflight",
            "created": self.NOW_DT.timestamp(),
            "language": language,
        }
        self.app.jobs[f"{self.DAY}.gn"] = job
        self.app.save_jobs()
        return job

    def test_all_completion_channels_flow_into_reported_day_feedback_cards_and_validate_sources(
        self,
    ):
        # 1) Secretary chat: task --update (one-off)
        _, chat_task_update = self.add_task("Reply to reviewer")
        # 2) Secretary chat: inbox --update (single-task todo)
        chat_inbox_entry, chat_inbox_task = self.add_task("Submit expense form")
        # 3) Secretary chat: task --report --actual (habit)
        _, chat_habit = self.add_habit("Stretch 10 minutes")
        # 4) Schedule Day: planned one-off today
        _, sched_day_task = self.add_task("Buy groceries", planned_date=self.DAY)
        # 5) Schedule Week: overdue one-off planned yesterday, ticked from yesterday's column
        _, sched_overdue_task = self.add_task(
            "Renew library book", planned_date=self.YESTERDAY
        )
        # 6) Schedule Day: custom habit ticked on today
        _, sched_habit = self.add_habit("Go gym")
        # 7) Android /api/schedule/tick: one-off + habit
        _, android_task = self.add_task("Water plants", planned_date=self.DAY)
        _, android_habit = self.add_habit("Evening walk")
        # 8) Evening check-in form: one remaining open task
        _, checkin_task = self.add_task("Pack lunchbox", planned_date=self.DAY)

        # Complete via Secretary chat (task --update, inbox --update, task --report)
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            store.mutate(
                chat_task_update,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("chat-upd"),
                self.NOW,
            )
            inbox.mutate(
                "update",
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("inbox-upd"),
                self.NOW,
                identifier=chat_inbox_entry,
                revision=1,
            )
            store.mutate(
                chat_habit,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("chat-hab"),
                self.NOW,
                day=self.DAY,
                actual=True,
            )
        finally:
            inbox.close()

        # Complete via Schedule Day & Week (including overdue one-off from YESTERDAY column)
        schedule.tick(
            self.app,
            {
                "id": sched_day_task,
                "date": self.DAY,
                "revision": 1,
                "done": True,
                "key": "sched_day_tick_00001",
            },
        )
        schedule.tick(
            self.app,
            {
                "id": sched_overdue_task,
                "date": self.YESTERDAY,
                "revision": 1,
                "done": True,
                "key": "sched_over_tick_0001",
            },
        )
        schedule.tick(
            self.app,
            {
                "id": sched_habit,
                "date": self.DAY,
                "revision": 1,
                "done": True,
                "key": "sched_hab_tick_00001",
            },
        )

        # Complete via Android /api/schedule/tick HTTP endpoint
        server = start_server(self.app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        origin = f"http://127.0.0.1:{server.server_port}"
        for tid, key in (
            (android_task, "android_task_tick_01"),
            (android_habit, "android_hab_tick_001"),
        ):
            req = Request(
                origin + "/api/schedule/tick",
                data=json.dumps(
                    {
                        "id": tid,
                        "date": self.DAY,
                        "revision": 1,
                        "done": True,
                        "key": key,
                    }
                ).encode(),
                headers={
                    "Origin": origin,
                    "X-Briefing-CSRF": self.app.csrf,
                    "Content-Type": "application/json",
                },
            )
            with urlopen(req, timeout=3) as resp:
                self.assertEqual(resp.status, 200)

        # Run evening preflight + check-in completing the 9th item
        job = self.make_gn_job("1" * 32)
        context = initialize(self.root, job)
        self.assertTrue(context["awaiting"])
        self.assertEqual(len(context["form"]["already_done"]), 8)
        self.assertEqual(
            set(context["form"]["already_done"]),
            {
                "Reply to reviewer",
                "Submit expense form",
                "Stretch 10 minutes",
                "Buy groceries",
                "Renew library book",
                "Go gym",
                "Water plants",
                "Evening walk",
            },
        )
        answered = answer(
            self.root,
            job,
            {
                "completed": [occurrence_id(checkin_task, self.DAY)],
                "details": "No other updates",
            },
        )
        expected_titles = {
            "Reply to reviewer",
            "Submit expense form",
            "Stretch 10 minutes",
            "Buy groceries",
            "Renew library book",
            "Go gym",
            "Water plants",
            "Evening walk",
            "Pack lunchbox",
        }
        self.assertEqual(set(answered["feedback"]["completed"]), expected_titles)
        self.assertEqual(len(answered["feedback"]["completed"]), 9)

        daily_md = (self.root / "daily" / f"{self.DAY}.md").read_text()
        self.assertIn("Completed: Pack lunchbox", daily_md)
        self.assertIn("Completed earlier today: Reply to reviewer", daily_md)
        self.assertIn("Completed earlier today: Go gym", daily_md)
        self.assertNotIn("No listed tasks were fully completed.", daily_md)

        # Verify reported_day has all 9 items with date == DAY and status == done
        inbox = InboxStore(self.root)
        try:
            reported = routing.reported_day(TaskStore(inbox), self.DAY)
        finally:
            inbox.close()
        self.assertEqual(len(reported), 9)
        self.assertEqual({r["title"] for r in reported}, expected_titles)
        self.assertTrue(
            all(r["date"] == self.DAY and r["status"] == "done" for r in reported)
        )

        # Run briefing_job prepare + publish Today (no truncation past 7!) + validate_sources
        job["state"] = "running"
        self.app.save_jobs()
        prep = act(self.root, job["id"], "ses_gn", "prepare")
        self.assertEqual(prep["next"]["action"], "publish")
        self.assertEqual(prep["next"]["section"][0], "today")
        self.assertEqual(set(prep["feedback"]["completed"]), expected_titles)
        self.assertFalse(quiet_evening(answered, prep["next"]["results"]))
        today_read = prep["next"]["results"][-1]["output"]
        self.assertEqual(today_read["total"], 9)
        self.assertIsNone(today_read["next_offset"])
        self.assertEqual(len(today_read["block"][1]), 9)

        # Publish Today with only the model's paragraph; with_today_cards inserts all 9 cards
        real_reads = briefing_job.run_reads

        def offline_weather(commands):
            out = []
            for cmd in commands:
                if cmd.split()[2] == "weather":
                    out.append(
                        {"command": cmd, "exit": 1, "output": {"error": "offline"}}
                    )
                else:
                    out.extend(real_reads([cmd]))
            return out

        with patch.object(briefing_job, "run_reads", side_effect=offline_weather):
            act(
                self.root,
                job["id"],
                "ses_gn",
                "publish",
                {
                    "position": 0,
                    "section": [
                        "today",
                        [["p", "Wrapped up all nine todos and habits today."]],
                        "",
                        "Today",
                    ],
                },
            )
        checkpoint = load_checkpoint(stream_paths(self.root, job["id"])[1])
        today_section = checkpoint["document"]["sections"][0]
        self.assertEqual(today_section[0], "today")
        cards_block = today_section[1][0]
        self.assertEqual(cards_block[0], "actions")
        self.assertEqual(len(cards_block[1]), 9)
        self.assertEqual({row[5] for row in cards_block[1]}, expected_titles)
        self.assertTrue(
            all(row[3] == self.DAY and row[4] == "done" for row in cards_block[1])
        )
        # validate_sources accepts all 9 cards (including habits and chat/overdue completions)
        routing.validate_sources(self.root, checkpoint["document"], self.DAY, "gn")

        # Verify EN and ZH Today guides mention earlier completions (Schedule, Android widget, chat)
        for lang, expected_phrases in (
            ("en", ("Schedule", "Android widget", "chat")),
            ("zh-CN", ("日程页", "Android 小组件", "聊天")),
        ):
            guide_text = briefing_guides.guide(
                {"date": self.DAY, "website_language": lang, "workflow": "gn"},
                {"action": "publish", "section": ["today", "Today"]},
                [],
                runtime=self.root,
                job=job["id"],
                session="ses_gn",
            )
            for phrase in expected_phrases:
                self.assertIn(phrase, guide_text)

    def test_all_items_already_ticked_earlier_and_no_form_edge_cases(self):
        # Subcase A: all planned todos and habits already ticked earlier -> details-only form
        _, t1 = self.add_task("Finish slides", planned_date=self.DAY)
        _, h1 = self.add_habit("Morning run")
        schedule.tick(
            self.app,
            {
                "id": t1,
                "date": self.DAY,
                "revision": 1,
                "done": True,
                "key": "all_done_task_000001",
            },
        )
        schedule.tick(
            self.app,
            {
                "id": h1,
                "date": self.DAY,
                "revision": 1,
                "done": True,
                "key": "all_done_habit_00001",
            },
        )
        job = self.make_gn_job("2" * 32)
        context = initialize(self.root, job)
        # No "completed" field since everything is already ticked
        self.assertEqual([f["key"] for f in context["form"]["fields"]], ["details"])
        self.assertEqual(
            set(context["form"]["already_done"]), {"Finish slides", "Morning run"}
        )
        self.assertEqual(
            context["form"]["fields"][0]["description"],
            "Everything planned for today is already ticked off. Add any extra notes or progress if you’d like.",
        )
        answered = answer(self.root, job, {"details": "No updates today"})
        self.assertEqual(
            set(answered["feedback"]["completed"]), {"Finish slides", "Morning run"}
        )
        daily_md = (self.root / "daily" / f"{self.DAY}.md").read_text()
        self.assertIn("Completed earlier today: Finish slides", daily_md)
        self.assertIn("Completed earlier today: Morning run", daily_md)
        self.assertNotIn("No listed tasks were fully completed.", daily_md)

        # Today is NOT skipped by quiet_evening()
        job["state"] = "running"
        self.app.save_jobs()
        prep = act(self.root, job["id"], "ses_gn", "prepare")
        self.assertEqual(prep["next"]["section"][0], "today")
        self.assertFalse(quiet_evening(answered, prep["next"]["results"]))
        self.assertEqual(len(prep["next"]["results"][-1]["output"]["block"][1]), 2)

        # Subcase B: initialize() with awaiting=False (e.g. regeneration after new completion)
        _, t2 = self.add_task("Extra chat completion")
        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                t2,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("extra-done"),
                self.NOW,
            )
        finally:
            inbox.close()
        regen_job = {
            "id": "3" * 32,
            "date": self.DAY,
            "kind": "gn",
            "session": "ses_gn2",
            "state": "running",
            "created": self.NOW_DT.timestamp(),
            "replacement": {"hash": "0" * 64},
        }
        regen_ctx = initialize(
            self.root,
            regen_job,
            previous={
                "feedback": {
                    "completed": [],
                    "details": "No updates today",
                    "saved": True,
                }
            },
        )
        self.assertFalse(regen_ctx["awaiting"])
        self.assertEqual(
            set(regen_ctx["feedback"]["completed"]),
            {"Finish slides", "Morning run", "Extra chat completion"},
        )

        # Subcase C: open task remains -> user picks "None of these today." while earlier items exist
        _, open_task = self.add_task("Still open task", planned_date=self.DAY)
        (self.root / "daily" / f"{self.DAY}.md").unlink(missing_ok=True)
        job_c = self.make_gn_job("4" * 32)
        ctx_c = initialize(self.root, job_c)
        self.assertIn("completed", {f["key"] for f in ctx_c["form"]["fields"]})
        ans_c = answer(
            self.root,
            job_c,
            {"completed": ["none"], "details": "No other updates"},
        )
        self.assertEqual(
            set(ans_c["feedback"]["completed"]),
            {"Finish slides", "Morning run", "Extra chat completion"},
        )
        daily_c = (self.root / "daily" / f"{self.DAY}.md").read_text()
        self.assertNotIn("No listed tasks were fully completed.", daily_c)
        self.assertIn("Completed earlier today: Finish slides", daily_c)

    def test_schedule_week_overdue_one_off_tick_untick_undo_and_no_duplicate_on_today(
        self,
    ):
        _, overdue_plain = self.add_task(
            "Pay electric bill", planned_date=self.YESTERDAY
        )
        _, overdue_partial = self.add_task("Write methods", planned_date=self.YESTERDAY)
        _, habit = self.add_habit("Stretch", start=self.YESTERDAY)

        # Give overdue_partial a partial report on YESTERDAY
        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                overdue_partial,
                1,
                {"status": "partial", "detail": "Halfway."},
                "ses_test",
                self._key("partial"),
                "2026-10-12T20:00:00+01:00",
                day=self.YESTERDAY,
            )
        finally:
            inbox.close()

        # Tick overdue one-off tasks done=True from YESTERDAY column in Schedule Week
        r_plain = schedule.tick(
            self.app,
            {
                "id": overdue_plain,
                "date": self.YESTERDAY,
                "revision": 1,
                "done": True,
                "key": "overdue_plain_tick_1",
            },
        )
        r_partial = schedule.tick(
            self.app,
            {
                "id": overdue_partial,
                "date": self.YESTERDAY,
                "revision": 2,
                "done": True,
                "key": "overdue_part_tick_01",
            },
        )
        # Tick recurring habit on YESTERDAY column -> keeps explicit backfill under YESTERDAY
        schedule.tick(
            self.app,
            {
                "id": habit,
                "date": self.YESTERDAY,
                "revision": 1,
                "done": True,
                "key": "habit_backfill_tick1",
            },
        )

        inbox = InboxStore(self.root)
        try:
            store = TaskStore(inbox)
            # reported_day(today) has both overdue one-offs with date == DAY, NOT habit
            rep_today = routing.reported_day(store, self.DAY)
            self.assertEqual(
                {(r["id"], r["date"], r["status"]) for r in rep_today},
                {
                    (overdue_plain, self.DAY, "done"),
                    (overdue_partial, self.DAY, "done"),
                },
            )
            # Habit backfill is under YESTERDAY
            rep_yest = routing.reported_day(store, self.YESTERDAY)
            self.assertIn(
                (habit, self.YESTERDAY, "done"),
                {(r["id"], r["date"], r["status"]) for r in rep_yest},
            )

            # Schedule Week: YESTERDAY shows both one-offs as done, TODAY does NOT duplicate them
            yest_rows = {
                r["id"]: r
                for r in routing.planned_day(store, self.YESTERDAY, flexible=False)
            }
            today_rows = {
                r["id"]: r for r in routing.planned_day(store, self.DAY, flexible=False)
            }
            self.assertEqual(yest_rows[overdue_plain]["status"], "done")
            self.assertEqual(yest_rows[overdue_partial]["status"], "done")
            self.assertNotIn(overdue_plain, today_rows)
            self.assertNotIn(overdue_partial, today_rows)
        finally:
            inbox.close()

        # Immediate Undo of overdue_partial restores exact prior state (partial on YESTERDAY, no DAY row)
        schedule.tick(
            self.app,
            {
                "id": overdue_partial,
                "date": self.YESTERDAY,
                "revision": r_partial["revision"],
                "done": False,
                "key": "overdue_part_undo_01",
            },
        )
        inbox = InboxStore(self.root)
        try:
            store = TaskStore(inbox)
            self.assertEqual(store.show(overdue_partial)["status"], "open")
            occ_yest = store.occurrence(store.show(overdue_partial), self.YESTERDAY)
            self.assertEqual(
                (occ_yest["status"], occ_yest["detail"]), ("partial", "Halfway.")
            )
            self.assertIsNone(
                inbox.db.execute(
                    "SELECT 1 FROM task_occurrences WHERE task_id=? AND date=?",
                    (overdue_partial, self.DAY),
                ).fetchone()
            )
        finally:
            inbox.close()

        # Non-undo untick of overdue_plain (bump revision with an unrelated edit first)
        inbox = InboxStore(self.root, write=True)
        try:
            mut = TaskStore(inbox).mutate(
                overdue_plain,
                r_plain["revision"],
                {"detail": "Auto-pay checked"},
                "ses_chat",
                self._key("bump"),
                self.NOW,
            )
        finally:
            inbox.close()
        schedule.tick(
            self.app,
            {
                "id": overdue_plain,
                "date": self.YESTERDAY,
                "revision": mut["revision"],
                "done": False,
                "key": "overdue_plain_untick",
            },
        )
        inbox = InboxStore(self.root)
        try:
            store = TaskStore(inbox)
            self.assertEqual(store.show(overdue_plain)["status"], "open")
            # Today's occurrence updated to 'open', filtered out of reported_day and not duplicated on today
            self.assertEqual(routing.reported_day(store, self.DAY), [])
            today_rows = {
                r["id"]: r for r in routing.planned_day(store, self.DAY, flexible=False)
            }
            yest_rows = {
                r["id"]: r
                for r in routing.planned_day(store, self.YESTERDAY, flexible=False)
            }
            self.assertEqual(yest_rows[overdue_plain]["status"], "open")
            self.assertNotIn(overdue_plain, today_rows)
        finally:
            inbox.close()

    def test_reported_day_filters_open_occurrences_and_with_today_cards_paginates_past_seven(
        self,
    ):
        # Create 3 tasks that get ticked then unticked (leaving 'open' rows in task_occurrences)
        for i in range(3):
            _, tid = self.add_task(f"Unticked {i}", planned_date=self.DAY)
            r = schedule.tick(
                self.app,
                {
                    "id": tid,
                    "date": self.DAY,
                    "revision": 1,
                    "done": True,
                    "key": f"untick_on_{i:010d}",
                },
            )
            # Non-undo untick via revision bump leaves an 'open' row in task_occurrences
            inbox = InboxStore(self.root, write=True)
            try:
                mut = TaskStore(inbox).mutate(
                    tid,
                    r["revision"],
                    {"detail": "Reopened"},
                    "ses_test",
                    self._key("bump-open"),
                    self.NOW,
                )
            finally:
                inbox.close()
            schedule.tick(
                self.app,
                {
                    "id": tid,
                    "date": self.DAY,
                    "revision": mut["revision"],
                    "done": False,
                    "key": f"untick_off_{i:09d}",
                },
            )

        # Complete 10 real items (7 one-offs + 3 habits) for DAY
        completed_titles = []
        for i in range(7):
            title = f"Completed todo {i}"
            completed_titles.append(title)
            _, tid = self.add_task(title, planned_date=self.DAY)
            schedule.tick(
                self.app,
                {
                    "id": tid,
                    "date": self.DAY,
                    "revision": 1,
                    "done": True,
                    "key": f"done_todo_{i:010d}",
                },
            )
        for i in range(3):
            title = f"Completed habit {i}"
            completed_titles.append(title)
            _, hid = self.add_habit(title)
            schedule.tick(
                self.app,
                {
                    "id": hid,
                    "date": self.DAY,
                    "revision": 1,
                    "done": True,
                    "key": f"done_habit_{i:09d}",
                },
            )

        # Verify 'open' rows exist in SQLite yet reported_day and today_total ignore them completely
        inbox = InboxStore(self.root)
        try:
            open_count = inbox.db.execute(
                "SELECT COUNT(*) FROM task_occurrences WHERE date=? AND status='open'",
                (self.DAY,),
            ).fetchone()[0]
            self.assertEqual(open_count, 3)
            reported = routing.reported_day(TaskStore(inbox), self.DAY)
            self.assertEqual(len(reported), 10)
            self.assertTrue(all(r["status"] == "done" for r in reported))
        finally:
            inbox.close()

        # Verify prepare(limit=7) doesn't waste slots on 'open' rows
        page1 = routing.prepare(self.root, self.DAY, "gn", offset=0, limit=7)
        self.assertEqual(page1["today_total"], 10)
        self.assertEqual(len(page1["blocks"]["today"][1]), 7)
        self.assertEqual(page1["today_next_offset"], 7)

        # Verify next_step passes --limit 200 for --section today
        job = self.make_gn_job("5" * 32)
        initialize(self.root, job)
        answer(self.root, job, {"completed": ["none"], "details": "No other updates"})
        job["state"] = "running"
        self.app.save_jobs()
        prep = act(self.root, job["id"], "ses_gn", "prepare")
        today_cmd = prep["next"]["results"][-1]["command"]
        self.assertIn("--section today", today_cmd)
        self.assertIn("--limit 200", today_cmd)
        self.assertEqual(len(prep["next"]["results"][-1]["output"]["block"][1]), 10)

        # Also force multi-page pagination inside with_today_cards (limit=4 per page)
        real_reads = briefing_job.run_reads
        paginated_calls = []

        def paged_reads(commands):
            out = []
            for cmd in commands:
                if cmd.split()[2] == "weather":
                    out.append(
                        {"command": cmd, "exit": 1, "output": {"error": "offline"}}
                    )
                    continue
                rewritten = cmd.replace("--limit 200", "--limit 4")
                paginated_calls.append(rewritten)
                out.extend(real_reads([rewritten]))
            return out

        with patch.object(briefing_job, "run_reads", side_effect=paged_reads):
            act(
                self.root,
                job["id"],
                "ses_gn",
                "publish",
                {
                    "position": 0,
                    "section": [
                        "today",
                        [["p", "All ten items finished."]],
                        "",
                        "Today",
                    ],
                },
            )
        today_calls = [c for c in paginated_calls if "--section today" in c]
        self.assertEqual(len(today_calls), 3)  # offsets 0, 4, 8
        checkpoint = load_checkpoint(stream_paths(self.root, job["id"])[1])
        cards = checkpoint["document"]["sections"][0][1][0][1]
        self.assertEqual(len(cards), 10)
        self.assertEqual({row[5] for row in cards}, set(completed_titles))
        routing.validate_sources(self.root, checkpoint["document"], self.DAY, "gn")

    def test_already_done_backfills_missing_occurrence_and_briefing_day_rollover_and_letters_fallback(
        self,
    ):
        # 1) Pre-fix one-off task closed without any task_occurrences row -> apply_complete_day backfills it
        _, legacy_tid = self.add_task("Pre-fix chat task", planned_date=self.DAY)
        job = self.make_gn_job("6" * 32)
        ctx = initialize(self.root, job)
        by_task = {t["task_id"]: t for t in ctx["feedback_tasks"]}

        # Simulate pre-fix raw DB update: status='done', revision=2, zero task_occurrences rows
        inbox = InboxStore(self.root, write=True)
        try:
            raw = json.loads(
                inbox.db.execute(
                    "SELECT data FROM tasks WHERE id=?", (legacy_tid,)
                ).fetchone()[0]
            )
            raw["status"] = "done"
            inbox.db.execute(
                "UPDATE tasks SET revision=2,data=? WHERE id=?",
                (json.dumps(raw), legacy_tid),
            )
            inbox.db.commit()
        finally:
            inbox.close()

        answer(
            self.root,
            job,
            {
                "completed": [by_task[legacy_tid]["id"]],
                "details": "No other updates",
            },
        )
        inbox = InboxStore(self.root)
        try:
            rep = routing.reported_day(TaskStore(inbox), self.DAY)
            self.assertEqual([r["id"] for r in rep], [legacy_tid])
            self.assertEqual(rep[0]["status"], "done")
        finally:
            inbox.close()

        # 2) Completion at 02:30 local time stamps previous briefing_day (04:00 rollover)
        _, late_tid = self.add_task("Late night task")
        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                late_tid,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("late"),
                "2026-10-14T02:30:00+01:00",
            )
            occ = inbox.db.execute(
                "SELECT date, status FROM task_occurrences WHERE task_id=?",
                (late_tid,),
            ).fetchone()
            self.assertEqual((occ["date"], occ["status"]), (self.DAY, "done"))
        finally:
            inbox.close()

        # 3) letters.finished() fallback still finds pre-fix rows that only have task_events
        _, hist_tid = self.add_task("Historical pre-fix task")
        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                hist_tid,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("hist"),
                self.NOW,
            )
            # Delete its occurrence row to simulate a historical pre-fix completion
            inbox.db.execute(
                "DELETE FROM task_occurrences WHERE task_id=?", (hist_tid,)
            )
            inbox.db.commit()
            fin = letters.finished(
                inbox, "Europe/London", "2026-10-12", "2026-10-18", "en"
            )
            all_titles = {title for _, items in fin for title, _ in items}
            self.assertIn("Historical pre-fix task", all_titles)
        finally:
            inbox.close()

    def test_reopening_or_cancelling_one_off_via_task_or_inbox_update_clears_done_occurrences(
        self,
    ):
        next_day = "2026-10-14"
        next_now = "2026-10-14T11:00:00+01:00"
        _, tid_a = self.add_task("Draft proposal", planned_date=self.DAY)
        _, tid_b = self.add_task("Cancel me later", planned_date=self.DAY)
        entry_c, tid_c = self.add_task("Book train ticket", planned_date=self.DAY)

        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            # Complete A on Oct 13 -> appears in reported_day(Oct 13)
            r1 = store.mutate(
                tid_a,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("a-done-13"),
                self.NOW,
            )
            self.assertEqual(
                [r["id"] for r in routing.reported_day(store, self.DAY)], [tid_a]
            )
            # Reopen A via task --update -> cleared from reported_day(Oct 13) and planned_day shows open
            r2 = store.mutate(
                tid_a,
                r1["revision"],
                {"status": "open"},
                "ses_chat",
                self._key("a-reopen"),
                self.NOW,
            )
            self.assertEqual(routing.reported_day(store, self.DAY), [])
            planned_a = {r["id"]: r for r in routing.planned_day(store, self.DAY)}
            self.assertEqual(planned_a[tid_a]["status"], "open")
            # Complete A again on Oct 14 -> stamped on Oct 14, Oct 13 stays empty
            store.mutate(
                tid_a,
                r2["revision"],
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("a-done-14"),
                next_now,
            )
            self.assertEqual(routing.reported_day(store, self.DAY), [])
            self.assertEqual(
                [r["id"] for r in routing.reported_day(store, next_day)], [tid_a]
            )

            # Complete B on Oct 13 -> cancel via task --update -> occurrence becomes 'cancelled'
            rb = store.mutate(
                tid_b,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("b-done"),
                self.NOW,
            )
            store.mutate(
                tid_b,
                rb["revision"],
                {"status": "cancelled"},
                "ses_chat",
                self._key("b-cancel"),
                self.NOW,
            )
            self.assertEqual(routing.reported_day(store, self.DAY), [])
            occ_b = inbox.db.execute(
                "SELECT status FROM task_occurrences WHERE task_id=?", (tid_b,)
            ).fetchone()
            self.assertEqual(occ_b["status"], "cancelled")

            # Complete C via inbox --update on Oct 13 -> reopen via inbox --update -> re-complete Oct 14
            rc1 = inbox.mutate(
                "update",
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("c-done-13"),
                self.NOW,
                identifier=entry_c,
                revision=1,
            )
            self.assertEqual(
                [r["id"] for r in routing.reported_day(store, self.DAY)], [tid_c]
            )
            rc2 = inbox.mutate(
                "update",
                {"status": "pending"},
                "ses_chat",
                self._key("c-reopen"),
                self.NOW,
                identifier=entry_c,
                revision=rc1["revision"],
            )
            self.assertEqual(store.show(tid_c)["status"], "open")
            self.assertEqual(routing.reported_day(store, self.DAY), [])
            inbox.mutate(
                "update",
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("c-done-14"),
                next_now,
                identifier=entry_c,
                revision=rc2["revision"],
            )
            self.assertEqual(routing.reported_day(store, self.DAY), [])
            self.assertEqual(
                {r["id"] for r in routing.reported_day(store, next_day)}, {tid_a, tid_c}
            )
        finally:
            inbox.close()

    def test_future_planned_one_off_completed_early_not_duplicated_in_schedule_week(
        self,
    ):
        future_day = "2026-10-15"
        _, tid = self.add_task("Prepare slides early", planned_date=future_day)
        inbox = InboxStore(self.root, write=True)
        try:
            store = TaskStore(inbox)
            store.mutate(
                tid,
                1,
                {"status": "done", "confirmed_completion": True},
                "ses_chat",
                self._key("early-done"),
                self.NOW,
            )
            # Shows once on planned_date (Oct 15) as done, NOT duplicated on Oct 13 in Schedule Week
            oct15 = {
                r["id"]: r
                for r in routing.planned_day(store, future_day, flexible=False)
            }
            oct13 = {
                r["id"]: r for r in routing.planned_day(store, self.DAY, flexible=False)
            }
            self.assertEqual(oct15[tid]["status"], "done")
            self.assertNotIn(tid, oct13)
            # Still appears in reported_day(Oct 13) for Today outcome cards
            rep = routing.reported_day(store, self.DAY)
            self.assertEqual(
                [(r["id"], r["date"], r["status"]) for r in rep],
                [(tid, self.DAY, "done")],
            )
        finally:
            inbox.close()

    def test_regeneration_after_synthetic_feedback_and_renamed_completed_task(self):
        from goodmorning.briefings import briefing_preflight

        _, tid = self.add_task("Buy milk", planned_date=self.DAY)
        schedule.tick(
            self.app,
            {
                "id": tid,
                "date": self.DAY,
                "revision": 1,
                "done": True,
                "key": "regen_tick_milk_0001",
            },
        )
        # Subcase A: answer() calls _completed_for_day() only once and records feedback_completed_ids
        job = self.make_gn_job("7" * 32)
        initialize(self.root, job)
        real_completed = briefing_preflight._completed_for_day
        calls = []

        def counted_completed(*args, **kwargs):
            calls.append(args)
            return real_completed(*args, **kwargs)

        with patch.object(
            briefing_preflight, "_completed_for_day", side_effect=counted_completed
        ):
            answered = answer(self.root, job, {"details": "No updates today"})
        self.assertEqual(len(calls), 1)
        self.assertEqual(answered["feedback"]["completed"], ["Buy milk"])
        self.assertEqual(answered["feedback_completed_ids"], [tid])

        # Subcase B: rename completed task -> regeneration reconciles by task_id without duplicating
        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                tid,
                2,
                {"title": "Buy oat milk"},
                "ses_chat",
                self._key("rename-milk"),
                self.NOW,
            )
        finally:
            inbox.close()
        regen_job = {
            "id": "8" * 32,
            "date": self.DAY,
            "kind": "gn",
            "session": "ses_gn_regen",
            "state": "running",
            "created": self.NOW_DT.timestamp(),
            "replacement": {"hash": "0" * 64},
        }
        regen_ctx = initialize(self.root, regen_job, previous=answered)
        self.assertFalse(regen_ctx["awaiting"])
        self.assertEqual(regen_ctx["feedback"]["completed"], ["Buy oat milk"])

        # Subcase C: synthetic feedback (no saved: True) still shows check-in form on regeneration after a new task is added
        synthetic_previous = {
            "feedback": {
                "completed": ["Buy oat milk"],
                "details": "No updates today",
            }
        }
        _, new_open = self.add_task("Call plumber", planned_date=self.DAY)
        regen_new_job = {
            "id": "9" * 32,
            "date": self.DAY,
            "kind": "gn",
            "session": "ses_gn_new",
            "state": "preflight",
            "created": self.NOW_DT.timestamp(),
            "replacement": {"hash": "1" * 64},
        }
        regen_new_ctx = initialize(
            self.root, regen_new_job, previous=synthetic_previous
        )
        self.assertTrue(regen_new_ctx["awaiting"])
        self.assertIsNotNone(regen_new_ctx["form"])
        labels = [
            opt["label"]
            for field in regen_new_ctx["form"]["fields"]
            if field["key"] == "completed"
            for opt in field["options"]
        ]
        self.assertIn("Call plumber", labels)

    def test_today_limit_200_scoped_to_today_and_chunks_over_200_cards(self):
        from goodmorning.briefings import briefing_document as native

        # Verify --limit 200 is scoped strictly to --section today (never tasks/schedule/attention)
        ctx = {
            "document_version": 2,
            "workflow": "gn",
            "date": self.DAY,
            "tomorrow": "2026-10-14",
            "timezone": "Europe/London",
            "city": "London, GB",
            "website_language": "en",
            "paths": {"cache": str(self.root / "cache")},
            "feedback": {"completed": [], "details": "Partial progress on report"},
        }
        for tag in ("today", "tasks", "schedule", "attention"):
            cp = {"plan": [[tag, tag.title()]], "outcomes": []}
            reads = next_step(self.root, "a" * 32, "ses_gn", ctx, cp)["read"]
            for cmd in reads:
                if "--section today" in cmd:
                    self.assertIn("--limit 200", cmd)
                else:
                    self.assertNotIn("--limit 200", cmd)

        # Verify with_today_cards chunks >200 outcome rows into valid <=200-row actions blocks
        fake_rows = [
            [
                f"task_{i:016x}",
                1,
                f"oc_{i:016x}",
                self.DAY,
                "done",
                f"Task {i}",
                "",
            ]
            for i in range(205)
        ]

        def fake_reads(commands):
            cmd = commands[0]
            if "--offset 200" in cmd:
                return [
                    {
                        "command": cmd,
                        "exit": 0,
                        "output": {
                            "block": ["actions", fake_rows[200:]],
                            "next_offset": None,
                        },
                    }
                ]
            return [
                {
                    "command": cmd,
                    "exit": 0,
                    "output": {
                        "block": ["actions", fake_rows[:200]],
                        "next_offset": 200,
                    },
                }
            ]

        cp = {"plan": [["today", "Today"]], "outcomes": []}
        with patch.object(briefing_job, "run_reads", side_effect=fake_reads):
            section = briefing_job.with_today_cards(
                self.root,
                "a" * 32,
                "ses_gn",
                ctx,
                cp,
                ["today", [["p", "Huge day."]], "", "Today"],
            )
        action_blocks = [b for b in section[1] if b[0] == "actions"]
        self.assertEqual([len(b[1]) for b in action_blocks], [200, 5])
        self.assertEqual(section[1][-1], ["p", "Huge day."])
        # Document validator accepts the chunked section cleanly
        native.validate(
            {
                "v": 2,
                "greeting": "Big day wrapped up",
                "opening": "Good evening.",
                "lang": "en",
                "sections": [section],
            }
        )

    def test_legacy_daily_markdown_keeps_pre_ticked_items_on_save_without_duplication(
        self,
    ):
        for mark_remaining_done in (False, True):
            with self.subTest(mark_remaining_done=mark_remaining_done):
                with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
                    root = Path(tmp)
                    complete_profile(root)
                    (root / "daily").mkdir()
                    daily_path = root / "daily" / f"{self.DAY}.md"
                    daily_path.write_text(
                        f"# {self.DAY}\n\n## must-do\n- [x] Morning stretch\n- [ ] Write summary\n",
                        encoding="utf-8",
                    )
                    job = {
                        "id": ("b" if mark_remaining_done else "c") * 32,
                        "date": self.DAY,
                        "kind": "gn",
                        "state": "preflight",
                        "created": self.NOW_DT.timestamp(),
                        "language": "en",
                    }
                    context = initialize(root, job)
                    self.assertNotIn("feedback_tasks", context)
                    self.assertEqual(
                        context["form"]["already_done"], ["Morning stretch"]
                    )
                    remaining = [
                        opt["value"]
                        for f in context["form"]["fields"]
                        if f["key"] == "completed"
                        for opt in f["options"]
                        if opt["value"] != "none"
                    ]
                    self.assertEqual(len(remaining), 1)
                    answered = answer(
                        root,
                        job,
                        {
                            "completed": remaining if mark_remaining_done else ["none"],
                            "details": "No other updates",
                        },
                    )
                    expected = (
                        ["Write summary", "Morning stretch"]
                        if mark_remaining_done
                        else ["Morning stretch"]
                    )
                    self.assertEqual(answered["feedback"]["completed"], expected)
                    daily_md = daily_path.read_text(encoding="utf-8")
                    self.assertEqual(
                        daily_md.count("Completed earlier today: Morning stretch"), 1
                    )
                    self.assertNotIn("No listed tasks were fully completed.", daily_md)
                    if mark_remaining_done:
                        self.assertEqual(daily_md.count("Completed: Write summary"), 1)


if __name__ == "__main__":
    unittest.main()
