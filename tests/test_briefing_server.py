"""Live viewer isolation, date boundaries and agent round-trips, without model calls."""

import json
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError

from support import (
    TEMP_ROOT,
    FakeChamber,
    HTTPFixture,
    ImmediateThread,
    complete_profile,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from test_briefing_web import GM

from goodmorning.briefings.briefing_day import briefing_day
from goodmorning.web.briefing_server import BrowserApp, Chamber, serve_live


class DayTests(unittest.TestCase):
    def test_before_and_at_four_in_multiple_timezones(self):
        for zone, instant, expected in [
            ("Europe/London", "2026-10-10T02:59:59+00:00", "2026-10-09"),
            ("Europe/London", "2026-10-10T03:00:00+00:00", "2026-10-10"),
            ("Asia/Shanghai", "2026-10-09T19:59:59+00:00", "2026-10-09"),
            ("Asia/Shanghai", "2026-10-09T20:00:00+00:00", "2026-10-10"),
        ]:
            self.assertEqual(
                briefing_day(zone, datetime.fromisoformat(instant)), expected
            )

    def test_dst_rollovers_use_wall_clock_hour(self):
        for day, utc_cutoff in [("2026-03-29", 3), ("2026-10-25", 4)]:
            self.assertEqual(
                briefing_day(
                    "Europe/London",
                    datetime.fromisoformat(f"{day}T{utc_cutoff:02}:00:00+00:00"),
                ),
                day,
            )
            self.assertNotEqual(
                briefing_day(
                    "Europe/London",
                    datetime.fromisoformat(f"{day}T{utc_cutoff - 1:02}:59:59+00:00"),
                ),
                day,
            )


class LiveTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        complete_profile(self.root)
        (self.root / "daily").mkdir()
        self.chamber = FakeChamber()
        self.app = BrowserApp(
            self.root, self.chamber, now=lambda: datetime(2026, 10, 10, 12, tzinfo=UTC)
        )

    def start(self):
        result = self.app.start("2026-10-10", "gm")
        self.assertTrue(self.chamber.sent.wait(2))
        # Dispatch completion is serialized by the app lock; no arbitrary sleep.
        with self.app.lock:
            self.app.jobs["2026-10-10.gm"]["state"] = "running"
        return result["job"]

    def answer(self, job):
        """Approves the permission and answers the saved question; the continued run keeps working."""
        self.app.reply(job, "permission", "per_fixture", {"decision": "once"})
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.reply(
                job, "form", "frm_test", {"answer": {"progress": ["unreported"]}}
            )
        self.chamber.busy = True

    def test_question_is_saved_and_its_answer_continues_the_original_edition(self):
        job = self.start()
        self.chamber.permissions = []
        self.assertEqual(self.app.status(job)["forms"][0]["id"], "frm_test")
        # The engine no longer holds the question, and a restart keeps the saved copy.
        self.assertEqual((self.chamber.forms, self.chamber.busy), ([], False))
        later = datetime(2026, 10, 12, 12, tzinfo=UTC)
        self.app = BrowserApp(self.root, self.chamber, now=lambda: later)
        current = self.app.status(job)
        self.assertEqual(
            (
                current["state"],
                current["forms"][0]["id"],
                current["reservation_required"],
            ),
            ("waiting", "frm_test", False),
        )
        with self.assertRaises(ValueError):
            self.app.reply(job, "form", "frm_test", {"answer": {"other": "x"}})
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.reply(
                job, "form", "frm_test", {"answer": {"progress": ["unreported"]}}
            )
            self.app.reply(job, "form", "frm_test", {"answer": {"progress": ["other"]}})
        prompts = [
            body["prompt"]
            for action, body in self.chamber.calls
            if action == "session.send"
        ]
        self.assertEqual(len(prompts), 2)
        self.assertTrue(
            prompts[-1].startswith(self.app.generation_prompt(self.app.job(job)))
        )
        self.assertTrue(
            prompts[-1].endswith(
                'User has answered your questions: "Reported progress"="unreported". '
                "You can now continue with the user's answers in mind."
            )
        )
        # Answered after its day has passed, the edition still finishes under its own date.
        self.assertEqual(
            (self.app.job(job)["state"], self.app.job(job)["date"]),
            ("running", "2026-10-10"),
        )

    def test_answer_that_cannot_continue_yet_waits_for_the_user_again(self):
        job = self.start()
        self.app.status(
            job
        )  # The question is closed, but the open permission keeps its run going.
        with (
            patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread),
            patch("goodmorning.web.briefing_server.time.sleep"),
        ):
            self.app.reply(
                job, "form", "frm_test", {"answer": {"progress": ["unreported"]}}
            )
        sends = lambda: sum(
            action == "session.send" for action, _ in self.chamber.calls
        )
        # Nothing was sent, so the job is not stranded as an uncertain dispatch.
        current = self.app.status(job)
        self.assertEqual(
            (
                sends(),
                self.app.job(job)["state"],
                current["state"],
                current["forms"][0]["id"],
            ),
            (1, "running", "waiting", "frm_test"),
        )
        self.app.reply(job, "permission", "per_fixture", {"decision": "once"})
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.reply(
                job, "form", "frm_test", {"answer": {"progress": ["unreported"]}}
            )
        self.assertEqual(
            (sends(), self.app.job(job)["state"], self.app.status(job)["forms"]),
            (2, "running", []),
        )

    def test_mobile_section_picker_is_inert_markup_and_does_not_change_records(self):
        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        before = {
            path: path.read_bytes() for path in self.root.rglob("*") if path.is_file()
        }
        page = self.app.page("2026-10-10", "gm", False).decode()
        self.assertIn('id="mobile-sections" type="button" hidden', page)
        self.assertIn(
            'id="mobile-section-dialog" aria-labelledby="mobile-section-heading"', page
        )
        # Phones jump with the picker; there is no Jump-to row (#372).
        self.assertNotIn("briefing-section-nav", page)
        self.assertIn('id="section-1"', page)
        self.assertEqual({path: path.read_bytes() for path in before}, before)

    def test_offline_copy_is_the_latest_saved_edition_without_tokens_or_controls(self):
        import os
        import re
        from unittest.mock import patch

        with self.assertRaises(ValueError):
            self.app.offline_page(
                "gm"
            )  # Nothing saved this week: devices drop their copy.
        older = self.root / "daily/2026-10-08.gm.json"
        older.write_text(GM)
        # Saved after midnight, before the account's day ends at 04:00: still that day's edition.
        os.utime(older, (0, datetime(2026, 10, 9, 0, 5, tzinfo=UTC).timestamp()))
        page = self.app.offline_page("gm").decode()
        self.assertIn('data-edition="gm"', page)
        self.assertIn('data-day="2026-10-08" data-zone="Europe/London"', page)
        self.assertIn(
            "01:05", page
        )  # The saved time in the account's timezone (London, BST).
        for line in (
            "offline-today",
            "offline-earlier",
            "unreachable-today",
            "unreachable-earlier",
        ):
            self.assertIn(f'class="{line}"', page)
        self.assertNotIn(self.app.csrf, page)
        for control in (
            "csrf",
            "<form",
            'id="sign-out"',
            'id="generate"',
            "quick-chat",
            "week-picker",
            "srcset=",
        ):
            self.assertNotIn(control, page)
        # Every file it names is a shared fingerprinted asset or a briefing link the device opens offline.
        for path in re.findall(r'(?:href|src)="(/[^"]*)"', page):
            self.assertTrue(path.startswith("/assets/") or path in ("/gm", "/gn"), path)
        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.assertIn('data-day="2026-10-10"', self.app.offline_page("gm").decode())
        # While a regenerated edition awaits its check, devices keep the copy they have.
        self.app.preflight = True
        self.app.jobs["2026-10-10.gm"] = {
            "id": "a" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "running",
        }
        with patch.object(self.app, "status", return_value={"state": "running"}):
            self.assertIsNone(self.app.offline_page("gm"))

    def test_new_conversation_action_follows_the_preserved_history(self):
        page = self.app.chat_page().decode()
        self.assertLess(
            page.index('id="conversation-history"'), page.index('id="new-conversation"')
        )

    def test_failed_preflight_returns_durable_stopped_receipt_without_dispatch(self):
        from unittest.mock import patch

        self.app.preflight = True
        with (
            patch(
                "goodmorning.briefings.briefing_preflight.initialize",
                side_effect=OSError("Synthetic private preparation failure"),
            ),
            patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            result = self.app.start("2026-10-10", "gm")
        self.assertIn("OSError", logs.output[0])
        self.assertNotIn("private", logs.output[0])
        self.assertEqual(self.app.status(result["job"])["state"], "stopped")
        self.assertIsNone(self.app.job(result["job"]).get("session"))
        self.assertEqual(self.chamber.calls, [])
        restored = BrowserApp(self.root, self.chamber, now=self.app.now, preflight=True)
        self.assertEqual(restored.start("2026-10-10", "gm"), result)
        self.assertEqual(restored.status(result["job"])["recovery_action"], "restart")

    def test_start_returns_before_preflight_and_reports_progress_meanwhile(self):
        import threading

        self.app.preflight = True
        release = threading.Event()

        def slow(runtime, job):
            release.wait(5)
            return {"awaiting": True, "form": {"id": "preflight_" + job["id"]}}

        with patch(
            "goodmorning.briefings.briefing_preflight.initialize", side_effect=slow
        ):
            job = self.app.start("2026-10-10", "gm")["job"]
            # The receipt came back while preflight still runs: progress, not a stopped or waiting job.
            status = self.app.status(job)
            self.assertEqual((status["state"], status["progress"]), ("starting", 5))
            with self.assertRaisesRegex(ValueError, "may still be running"):
                self.app.recover(job, {"id": "b" * 32})
            self.assertEqual(
                BrowserApp(
                    self.root, self.chamber, now=self.app.now, preflight=True
                ).job(job)["state"],
                "stopped",
            )
            release.set()
            for _ in range(100):
                if job not in self.app.preparing:
                    break
                threading.Event().wait(0.02)
        self.assertEqual(self.app.job(job)["state"], "preflight")
        self.assertEqual(self.chamber.calls, [])

    def test_status_during_a_failing_preflight_reads_one_snapshot(self):
        self.app.preflight = True
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            identifier = self.app.start("2026-10-10", "gm")["job"]
        live = self.app.jobs["2026-10-10.gm"]

        # A status poll that began before preflight failed must not read a stale job.
        def fail_preflight(*_):
            self.app.preparing.discard(identifier)
            live["state"] = "stopped"
            return self.root / "missing.json"

        with patch.object(self.app, "source", side_effect=fail_preflight):
            self.assertEqual(self.app.status(identifier)["state"], "starting")

    def test_a_reply_as_preflight_ends_dispatches_once(self):
        self.app.preflight = True
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            self.app.start("2026-10-10", "gm")
        live = self.app.jobs["2026-10-10.gm"]
        # A feedback reply right after the worker's save dispatches on its own.
        save = self.app.save_jobs

        def replied():
            live["state"] = "starting"
            save()

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.initialize",
                return_value={"awaiting": True},
            ),
            patch.object(self.app, "save_jobs", side_effect=replied),
            patch.object(self.app, "dispatch") as dispatch,
        ):
            self.app.prepare_and_dispatch(live)
        dispatch.assert_not_called()

    def test_an_unreadable_preflight_context_stops_only_its_job_at_restart(self):
        from goodmorning.briefings.briefing_job import context_path

        self.app.preflight = True
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            identifier = self.app.start("2026-10-10", "gm")["job"]
        target = context_path(self.root, identifier)
        target.write_text("{not json")
        restored = BrowserApp(self.root, self.chamber, now=self.app.now, preflight=True)
        self.assertEqual(restored.job(identifier)["state"], "stopped")
        self.assertEqual(target.read_text(), "{not json")

    def test_a_failed_registry_write_after_preflight_stops_without_dispatch(self):
        self.app.preflight = True
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            identifier = self.app.start("2026-10-10", "gm")["job"]
        with (
            patch(
                "goodmorning.briefings.briefing_preflight.initialize",
                return_value={"awaiting": False},
            ),
            patch.object(self.app, "save_jobs", side_effect=OSError("disk full")),
            patch.object(self.app, "dispatch") as dispatch,
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING"),
        ):
            self.app.prepare_and_dispatch(self.app.jobs["2026-10-10.gm"])
        dispatch.assert_not_called()
        status = self.app.status(identifier)
        self.assertEqual(
            (status["state"], status["recovery_action"]), ("stopped", "restart")
        )

    def test_restart_keeps_only_preflight_jobs_with_a_pending_question(self):
        from goodmorning.briefings.briefing_job import context_path

        self.app.preflight = True
        for kind, awaiting in (("gm", False), ("gn", True)):
            with patch("goodmorning.web.briefing_server.threading.Thread"):
                identifier = self.app.start("2026-10-10", kind)["job"]
            context_path(self.root, identifier).write_text(
                json.dumps({"awaiting": awaiting})
            )
        restored = BrowserApp(self.root, self.chamber, now=self.app.now, preflight=True)
        self.assertEqual(restored.jobs["2026-10-10.gm"]["state"], "stopped")
        self.assertEqual(restored.jobs["2026-10-10.gn"]["state"], "preflight")

    def test_failed_recovery_preflight_returns_stopped_receipt_and_never_replays(self):
        from unittest.mock import patch

        self.app.preflight = True
        with (
            patch(
                "goodmorning.briefings.briefing_preflight.initialize",
                side_effect=OSError("Synthetic failure"),
            ),
            patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING"),
        ):
            result = self.app.start("2026-10-10", "gm")
            recovered = self.app.recover(result["job"], {"id": "b" * 32})
        self.assertEqual(recovered, result)
        self.assertEqual(self.app.status(result["job"])["state"], "stopped")
        self.assertEqual(self.app.job(result["job"])["recovery_request"], "b" * 32)
        with patch("goodmorning.briefings.briefing_preflight.initialize") as initialize:
            self.assertEqual(self.app.recover(result["job"], {"id": "b" * 32}), result)
        initialize.assert_not_called()
        self.assertEqual(self.chamber.calls, [])

    def test_dispatch_sends_the_code_prepared_receipt_in_both_editions_and_languages(
        self,
    ):
        from goodmorning.web import language as ui

        self.app.preflight = True
        for kind, language, header in (
            ("gm", "en", "/gm\nBrowser job: "),
            ("gn", "zh-CN", "请准备我的晚间简报（/gn）。\n浏览器任务: "),
        ):
            token = ui.CURRENT.set(language)
            try:
                with patch(
                    "goodmorning.web.briefing_server.threading.Thread", ImmediateThread
                ):
                    job = self.app.start("2026-10-10", kind)["job"]
                    if kind == "gn":  # The evening first asks how today went.
                        form = self.app.status(job)["forms"][0]
                        self.app.reply(
                            job,
                            "form",
                            form["id"],
                            {"answer": {"details": "No updates today"}},
                        )
            finally:
                ui.CURRENT.reset(token)
            prompt = self.chamber.calls[-1][1]["prompt"]
            label = "准备回执: " if language == "zh-CN" else "Prepare receipt: "
            self.assertTrue(prompt.startswith(header + job))
            receipt = json.loads(prompt.split("\n" + label, 1)[1])
            # The model starts on init: the receipt is already bound to this job and its session.
            self.assertEqual(
                (receipt["job"], receipt["session"], receipt["next"]["action"]),
                (job, "ses_fixture", "init"),
            )
            self.assertEqual(
                (receipt["reply_context"]["language"], receipt["website_language"]),
                (language, language),
            )
            self.assertEqual(self.app.job(job)["state"], "running")

    def test_failed_prepare_stops_the_job_without_a_model_run(self):
        self.app.preflight = True
        with (
            patch(
                "goodmorning.briefings.briefing_job.act",
                side_effect=OSError("Synthetic private failure"),
            ),
            patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            job = self.app.start("2026-10-10", "gm")["job"]
        self.assertIn("briefing_prepare_failed (OSError)", logs.output[0])
        self.assertNotIn("private", logs.output[0])
        self.assertNotIn("session.send", [action for action, _ in self.chamber.calls])
        self.chamber.idle()
        status = self.app.status(job)
        self.assertEqual(
            (status["state"], status["recovery_action"]), ("stopped", "resume")
        )
        self.assertTrue(
            status["label"].startswith(
                "Preparation stopped before an edition was saved"
            )
        )

    def test_acknowledged_inputs_never_reappear_or_yield_before_engine_catches_up(self):
        from unittest.mock import patch

        job = self.start()
        self.chamber.forms = []
        with patch.object(self.chamber, "request", return_value={}) as reply:
            self.app.reply(job, "permission", "per_fixture", {"decision": "once"})
            self.app.reply(job, "permission", "per_fixture", {"decision": "once"})
        self.assertEqual(reply.call_count, 1)
        # The synthetic engine still lists its old inputs after acknowledging them.
        current = self.app.status(job)
        self.assertEqual(current["state"], "running")
        self.assertEqual(current["forms"], [])
        self.assertEqual(current["permissions"], [])
        self.assertNotIn("reservation_required", current)
        restored = BrowserApp(self.root, self.chamber, now=self.app.now)
        self.assertEqual(restored.status(job)["permissions"], [])

    def test_seven_days_and_missing_archive_do_not_generate(self):
        self.assertEqual(
            self.app.dates(), [f"2026-10-{i:02}" for i in range(10, 3, -1)]
        )
        page = self.app.page("2026-10-04", "gn", True).decode()
        self.assertIn('class="waiting-room"', page)
        self.assertNotIn('class="generation-desk"', page)
        self.assertNotIn('id="generate"', page)
        self.assertIn("&quot;pinned&quot;: true", page)
        with self.assertRaises(ValueError):
            self.app.start("2026-10-09", "gm")
        with self.assertRaises(ValueError):
            self.app.page("2026-10-03", "gm", True)
        self.assertEqual(self.chamber.calls, [])

    def test_widget_weather_rows_use_the_frame_headlines(self):
        from goodmorning.web.app_briefings import document

        frame = {
            "start": "2026-10-10T06:00",
            "past": 1,
            "hours": [[10 + h / 4, 80 if h >= 15 else 5, 30] for h in range(18)],
            "sun": [],
            "night": [],
            "snow": False,
            "links": {
                "forecast": "https://open-meteo.com/en/docs",
                "air": "https://open-meteo.com/en/docs/air-quality-api",
            },
        }
        data = {
            "greeting": "Morning",
            "opening": "Hi",
            "sections": [
                [
                    "weather",
                    [
                        [
                            "weather",
                            [
                                ["temperature", "12°C", "Mild."],
                                [
                                    "precipitation",
                                    "80% – Rain likely",
                                    "Umbrella after 21:00.",
                                ],
                            ],
                            frame,
                        ]
                    ],
                ]
            ],
        }
        rows = document(data, "2026-10-10")["sections"][0]["rows"]
        self.assertEqual(
            [(row["side"], row["text"]) for row in rows],
            [
                ("14°", "Today's high · low 10° · Mild."),
                (
                    "Dry until 21:00",
                    "Then rain likely · up to 80% · Umbrella after 21:00.",
                ),
            ],
        )

    def test_widget_briefings_are_plain_rows_and_follow_preparation(self):
        from goodmorning.web.app_briefings import summary

        self.assertEqual(
            summary(self.app),
            {
                "date": "2026-10-10",
                "editions": {"gm": {"state": "missing"}, "gn": {"state": "missing"}},
            },
        )
        self.start()
        self.assertEqual(
            summary(self.app)["editions"]["gm"], {"state": "waiting"}
        )  # The fixture's secretary asks first.
        (self.root / "daily/2026-10-10.gn.json").write_text(GM)
        before = {
            path: path.read_bytes() for path in self.root.rglob("*") if path.is_file()
        }
        evening = summary(self.app)["editions"]["gn"]
        self.assertEqual({path: path.read_bytes() for path in before}, before)
        self.assertEqual(
            (evening["state"], evening["greeting"], evening["closing"]),
            ("ready", "Good morning", "A warm closing."),
        )
        self.assertEqual(
            [section["type"] for section in evening["sections"]],
            ["weather", "news", "schedule", "must-do"],
        )
        rows = {section["type"]: section["rows"] for section in evening["sections"]}
        self.assertEqual(
            rows["weather"][0],
            {"style": "item", "side": "14°C", "title": "Temperature", "text": "Cool."},
        )
        self.assertEqual(
            rows["news"],
            [
                {"style": "heading", "side": "", "title": "World", "text": ""},
                {
                    "style": "story",
                    "side": "",
                    "title": "A complete story.",
                    "text": "A full summary.",
                    "source": "Source",
                },
            ],
        )
        self.assertEqual(
            rows["schedule"][0],
            {
                "style": "item",
                "side": "09:00–11:00",
                "title": "Teaching",
                "text": "Room A · Bring notes",
            },
        )
        self.assertEqual([row["side"] for row in rows["must-do"]], ["○", "✓"])
        self.assertTrue(evening["sections"][1]["title"].startswith("News — 2026-10-09"))

    def test_missing_today_has_generation_layout(self):
        page = self.app.page("2026-10-10", "gm", False).decode()
        self.assertIn('id="generate"', page)
        self.assertIn('class="generation-desk"', page)
        self.assertIn('id="agent-questions"', page)
        self.assertIn("generation-progress", page)

    def test_incomplete_setup_replaces_generation_without_model_or_record_changes(self):
        for profile in (
            "",
            "timezone: Europe/London\n",
            "city: London, GB\nnews_country: GB\n",
        ):
            (self.root / "profile.md").write_text(profile)
            before = set(self.root.rglob("*"))
            for kind in ("gm", "gn"):
                page = self.app.page("2026-10-10", kind, False).decode()
                self.assertIn('id="initialize"', page)
                self.assertIn('href="/chat?mode=initialize"', page)
                self.assertNotIn('id="generate"', page)
                with self.assertRaisesRegex(ValueError, "Initialize"):
                    self.app.start("2026-10-10", kind)
            self.assertEqual(before, set(self.root.rglob("*")))
            self.assertEqual(self.chamber.calls, [])

    def test_today_marker_is_unique_and_independent_of_archive_selection(self):
        for selected, kind in [("2026-10-10", "gm"), ("2026-10-07", "gn")]:
            week = self.app.week(selected, kind)
            self.assertEqual(week.count('class="today-marker"'), 1)
            self.assertIn(f'href="/{kind}"', week)
        self.assertIn('<span class="today-marker">Today</span>', week)
        self.assertIn('data-ui-date="2026-10-10">Sat, Oct 10', week)
        self.app.now = lambda: datetime(2026, 10, 11, 3, 0, tzinfo=UTC)
        self.assertIn(
            '<span class="today-marker">Today</span><span data-ui-date="2026-10-11">Sun, Oct 11</span>',
            self.app.week("2026-10-10", "gm"),
        )

    def test_rollover_changes_current_day_but_keeps_selected_archive(self):
        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.app.now = lambda: datetime(2026, 10, 11, 2, 59, 59, tzinfo=UTC)
        self.assertEqual(self.app.today(), "2026-10-10")
        self.app.now = lambda: datetime(2026, 10, 11, 3, 0, 0, tzinfo=UTC)
        self.assertEqual(self.app.today(), "2026-10-11")
        self.assertIn(
            'id="generate"', self.app.page(self.app.today(), "gm", False).decode()
        )
        self.assertIn("<article", self.app.page("2026-10-10", "gm", True).decode())

    def test_saved_archive_source_unchanged_and_assets_are_absolute(self):
        source = self.root / "daily/2026-10-10.gm.json"
        source.write_text(GM)
        page = self.app.page("2026-10-10", "gm", True).decode()
        self.assertEqual(source.read_text(), GM)
        self.assertIn('href="' + self.app.resources.urls["briefing.css"] + '"', page)
        self.assertIn('href="/d/2026-10-10/gn"', page)
        self.assertNotIn('class="briefing-tools"', page)
        self.assertRegex(page, r"<h1\b[^>]*>Good morning</h1>")

    def test_missing_past_day_points_to_its_schedule_day(self):
        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.app.now = lambda: datetime(2026, 10, 11, 12, tzinfo=UTC)
        page = self.app.page("2026-10-09", "gm", True).decode()
        self.assertIn('href="/schedule?view=day&amp;day=-2"', page)
        self.assertNotIn('id="generate"', page)
        self.assertRegex(
            page, r'<a href="/d/2026-10-09/gm" class="is-missing" aria-current="date">'
        )
        self.assertRegex(page, r'<a href="/d/2026-10-10/gm">')
        # Only the missing day is labelled; saved days carry no note.
        week = page.split('class="week-picker"', 1)[1].split("</nav>", 1)[0]
        self.assertEqual(week.count("<small>"), week.count('class="is-missing"'))
        self.assertNotIn("Saved", week)

    def test_duplicate_clicks_share_session_and_user_default(self):
        job = self.start()
        self.assertEqual(self.app.start("2026-10-10", "gm")["job"], job)
        self.assertEqual(
            sum(action == "session.create" for action, _ in self.chamber.calls), 1
        )
        self.assertNotIn("model", self.chamber.calls[0][1])
        self.assertNotIn("variant", self.chamber.calls[0][1])
        from goodmorning.web.models import DEFAULT, session_payload

        self.assertIn(
            ("/api/session/ses_fixture/model", {"model": session_payload(DEFAULT)}),
            self.chamber.calls,
        )
        self.assertEqual(
            (self.root / "browser-jobs/jobs.json").stat().st_mode & 0o777, 0o600
        )

    def test_unprepared_page_hides_sections_and_preview_returns_plan_chips(self):
        """Before section 1 is ready, the initial page renders no placeholder sections; preview returns real plan chips (#445)."""
        from goodmorning.briefings.briefing_stream import publish

        page = self.app.page("2026-10-10", "gm", False).decode()
        self.assertIn('class="plan-chips"', page)
        self.assertNotIn('class="briefing-section', page)
        self.assertNotIn('data-pending="true"', page)
        job = self.start()
        plan = [["weather", "Weather"], ["news", "Yesterday’s news"]]
        publish(
            self.root,
            job,
            {"v": 1, "greeting": "Morning.", "opening": "Opening.", "sections": []},
            plan,
        )
        first = self.app.preview(job, after=-1)
        self.assertIn("sections", first)
        self.assertIn("chips", first)
        self.assertIn('data-section="section-1"', first["chips"])
        self.assertIn('data-section="section-2"', first["chips"])
        self.assertEqual(first["resolved"], 0)
        self.assertEqual(first["changes"], [])
        later = self.app.preview(job, after=0)
        self.assertNotIn("sections", later)
        self.assertNotIn("chips", later)

    def test_question_and_permission_pause_progress_and_reply_to_owned_session(self):
        job = self.start()
        result = self.app.status(job)
        self.assertEqual(result["state"], "waiting")
        self.answer(job)
        self.assertEqual(self.app.status(job)["state"], "running")
        with self.assertRaises(ValueError):
            self.app.reply(job, "form", "frm_other", {"answer": {}})
        with self.assertRaises(ValueError):
            self.app.status("1" * 32)

    def test_permission_cannot_be_permanent_or_automatic(self):
        job = self.start()
        with self.assertRaises(ValueError):
            self.app.reply(job, "permission", "per_fixture", {"decision": "always"})
        self.assertEqual(len(self.chamber.permissions), 1)

    def test_progress_advances_only_with_published_sections(self):
        job = self.start()
        self.assertEqual(self.app.status(job)["progress"], 5)
        self.answer(job)
        current = self.app.status(job)
        self.assertEqual((current["state"], current["progress"]), ("running", 5))
        doc = json.loads(GM)
        doc.pop("closing", None)
        plan = [[section[0], "Planned"] for section in doc["sections"][:2]]
        doc["sections"] = doc["sections"][:1]
        (self.app.job_dir / (job + ".preview.json")).write_text(
            json.dumps({"plan": plan, "outcomes": ["ready"], "document": doc})
        )
        self.assertTrue(5 < self.app.status(job)["progress"] < 100)

    def test_recorded_steps_label_and_move_the_bar_within_a_section(self):
        job = self.start()
        self.chamber.forms, self.chamber.permissions = [], []
        import time

        while "running_at" not in self.app.jobs["2026-10-10.gm"]:
            time.sleep(0.01)  # Dispatch records its start last.
        with self.app.lock:
            self.app.jobs["2026-10-10.gm"]["running_at"] = time.time() - 75
        self.assertGreaterEqual(self.app.status(job)["elapsed"], 75)
        activity = self.app.job_dir / (job + ".activity.json")

        def step(**value):
            activity.write_text(json.dumps(value))
            return self.app.status(job)

        self.assertEqual(
            (step(step="opening")["label"], self.app.status(job)["progress"]),
            ("Writing your greeting", 12),
        )
        doc = json.loads(GM)
        doc.pop("closing", None)
        doc["sections"] = doc["sections"][:1]
        plan = [["weather", "Weather"], ["news", "News"], ["schedule", "Schedule"]]
        (self.app.job_dir / (job + ".preview.json")).write_text(
            json.dumps({"plan": plan, "outcomes": ["ready"], "document": doc})
        )
        first = step(step="collect", position=1, section="news", done=0, total=2)
        second = step(step="collect", position=1, section="news", done=1, total=2)
        writing = step(step="write", position=1, section="news", count=12)
        self.assertEqual(
            [first["label"], second["label"], writing["label"]],
            [
                "Collecting the news · 1 of 2",
                "Collecting the news · 2 of 2",
                "Choosing from 12 stories",
            ],
        )
        self.assertEqual(writing["step_label"], writing["label"])
        self.assertTrue(
            45
            < first["progress"]
            < second["progress"]
            < writing["progress"]
            < writing["progress_cap"]
            < 70
        )
        self.assertEqual(
            step(step="write", position=1, section="news", count=1)["label"],
            "Choosing from 1 story",
        )
        stale = step(step="write", position=0, section="weather", count=None)
        self.assertEqual(
            (stale["label"], stale.get("step_label")), ("Preparing News", None)
        )
        from support import selected

        from goodmorning.web import language as ui

        with selected(ui.CURRENT, "zh-CN"):
            self.assertEqual(
                step(step="write", position=1, section="news", count=12)["label"],
                "正在从 12 条新闻里挑选",
            )

    def test_ready_needs_idle_and_saved_snapshot_not_agent_claim(self):
        job = self.start()
        self.chamber.idle()
        self.assertEqual(self.app.status(job)["state"], "stopped")
        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.assertEqual(self.app.status(job)["state"], "ready")

    def test_persistent_job_restores_without_dispatch(self):
        job = self.start()
        app = BrowserApp(self.root, self.chamber, now=self.app.now)
        self.assertEqual(app.start("2026-10-10", "gm")["job"], job)
        self.assertEqual(
            sum(action == "session.create" for action, _ in self.chamber.calls), 1
        )

    def test_uncertain_dispatch_never_replays(self):
        def fail(*args, **kwargs):
            raise TimeoutError()

        self.chamber.control = fail
        record = {
            "id": "a" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.dispatch(record)
        self.assertEqual(record["state"], "uncertain")
        self.assertEqual(self.app.start("2026-10-10", "gm")["job"], record["id"])

    def test_chamber_rejects_remote_origins_and_credentials_in_url(self):
        for url in (
            "https://example.org",
            "http://localhost:3000",
            "http://127.0.0.1:3000/api",
            "http://user:secret@127.0.0.1:3000",
        ):
            with self.assertRaises(ValueError):
                Chamber(url, self.root)


class HTTPTests(HTTPFixture):
    def test_csrf_host_origin_and_arbitrary_proxy_requests_denied(self):
        for headers in (
            {"Origin": "https://evil.example"},
            {"Host": "evil.example"},
            {"X-Briefing-CSRF": "wrong"},
        ):
            with self.assertRaises(HTTPError) as error:
                self.request(
                    "/api/generate", {"date": self.date, "kind": "gm"}, headers
                )
            self.assertEqual(error.exception.code, 403)
            error.exception.close()
        with self.assertRaises(HTTPError) as error:
            self.request("/api/session/ses_other/form")
        self.assertEqual(error.exception.code, 404)
        error.exception.close()

    def test_http_generate_resume_and_real_form_reply_shape(self):
        job = self.request("/api/generate", {"date": self.date, "kind": "gm"})["job"]
        self.assertEqual(
            self.request("/api/generate", {"date": self.date, "kind": "gm"})["job"], job
        )
        self.assertEqual(self.request(f"/api/edition/{self.date}/gm")["job"], job)
        state = self.request("/api/jobs/" + job)
        self.assertEqual(state["forms"][0]["id"], "frm_test")
        self.request(
            f"/api/jobs/{job}/form/frm_test/reply",
            {"answer": {"progress": ["unreported"]}},
        )
        self.request(
            f"/api/jobs/{job}/permission/per_fixture/reply", {"decision": "reject"}
        )
        self.assertEqual(self.request("/api/jobs/" + job)["forms"], [])

    def test_query_validation_and_letters_return_to(self):
        from urllib.parse import urlencode
        from urllib.request import HTTPRedirectHandler, Request, build_opener

        # Missing or empty ids on /api/chat-uploads-check returns 400.
        for path in ("/api/chat-uploads-check", "/api/chat-uploads-check?ids="):
            with self.assertRaises(HTTPError) as error:
                self.request(path)
            self.assertEqual(error.exception.code, 400)
            error.exception.close()

        # Invalid integer query params return 400, not 404.
        fake_id = "a" * 32
        for path in (
            f"/api/chats/{fake_id}?limit=notanint",
            f"/api/jobs/{fake_id}/preview?after=notanint",
        ):
            with self.assertRaises(HTTPError) as error:
                self.request(path)
            self.assertEqual(error.exception.code, 400)
            error.exception.close()

        # Form POSTs to /api/language and /api/color-schemes preserve /letters and /letters/YYYY-MM-DD return_to.
        class NoRedirect(HTTPRedirectHandler):
            def redirect_request(self, req, fp, code, msg, headers, newurl):
                return None

        opener = build_opener(NoRedirect)
        origin = self.address
        for path, payload, target, expected in (
            (
                "/api/language",
                {"csrf": self.csrf, "language": "en", "return_to": "/letters"},
                "/letters",
                "/letters",
            ),
            (
                "/api/language",
                {
                    "csrf": self.csrf,
                    "language": "en",
                    "return_to": "/letters/2026-10-19",
                },
                "/letters/2026-10-19",
                "/letters/2026-10-19",
            ),
            (
                "/api/color-schemes",
                {
                    "csrf": self.csrf,
                    "day": "morning-sky",
                    "night": "starry",
                    "return_to": "/letters/2026-10-19",
                },
                "/letters/2026-10-19",
                "/letters/2026-10-19",
            ),
            (
                "/api/color-schemes",
                {
                    "csrf": self.csrf,
                    "day": "morning-sky",
                    "night": "starry",
                    "return_to": "/letters/evil",
                },
                "/letters/evil",
                "/",
            ),
        ):
            req = Request(
                origin + path,
                data=urlencode(payload).encode(),
                headers={
                    "Content-Type": "application/x-www-form-urlencoded",
                    "Origin": origin,
                },
            )
            with self.assertRaises(HTTPError) as resp:
                opener.open(req)
            self.assertEqual(resp.exception.code, 303, (path, target))
            self.assertEqual(resp.exception.headers["Location"], expected)
            resp.exception.close()

    def test_gateway_mode_form_post_skips_loopback_origin_and_csrf_check(self):
        from urllib.parse import urlencode
        from urllib.request import HTTPRedirectHandler, Request, build_opener

        from support import start_server

        gw_app = BrowserApp(self.root, FakeChamber())
        gw_server = start_server(
            gw_app,
            gateway_key="secret-gateway-key",
            public_origins=("https://gm.example.test",),
        )
        gw_port = gw_server.server_port
        self.addCleanup(gw_server.server_close)
        self.addCleanup(gw_server.shutdown)

        class NoRedirect(HTTPRedirectHandler):
            def redirect_request(self, req, fp, code, msg, headers, newurl):
                return None

        opener = build_opener(NoRedirect)
        req = Request(
            f"http://127.0.0.1:{gw_port}/api/language",
            data=urlencode(
                {
                    "csrf": "gateway-session-csrf",
                    "language": "en",
                    "return_to": "/letters",
                }
            ).encode(),
            headers={
                "Content-Type": "application/x-www-form-urlencoded",
                "Authorization": "Bearer secret-gateway-key",
                "X-GoodMorning-Origin": "https://gm.example.test",
            },
        )
        with self.assertRaises(HTTPError) as resp:
            opener.open(req)
        self.assertEqual(resp.exception.code, 303)
        self.assertEqual(resp.exception.headers["Location"], "/letters")
        resp.exception.close()

    def test_regenerate_and_recover_release_app_lock_during_slow_preflight_and_chamber_calls(
        self,
    ):
        import threading

        from goodmorning.briefings import briefing_preflight

        chamber = FakeChamber()
        app = BrowserApp(self.root, chamber, preflight=True)
        existing_id = "1" * 32
        app.jobs[self.date + ".gm"] = {
            "id": existing_id,
            "date": self.date,
            "kind": "gm",
            "state": "stopped",
            "session": "ses_existing",
            "language": "en",
            "model": "default",
            "created": 1.0,
        }
        app.save_jobs()

        entered = threading.Event()
        release = threading.Event()
        lock_available = []

        orig_control = chamber.control

        def slow_control(action, **params):
            if action == "session.status":
                entered.set()
                release.wait(timeout=5)
                return {"sessionStatus": {"type": "idle"}}
            return orig_control(action, **params)

        def check_lock():
            entered.wait(timeout=5)
            acquired = app.lock.acquire(blocking=False)
            if acquired:
                app.lock.release()
            lock_available.append(acquired)
            release.set()

        # 1. recover() with existing session must release app.lock across chamber.control.
        checker = threading.Thread(target=check_lock)
        checker.start()
        with (
            patch.object(chamber, "pending", return_value=([], [])),
            patch.object(chamber, "control", side_effect=slow_control),
            patch.object(app, "continue_session"),
        ):
            res = app.recover(existing_id, {"id": "2" * 32})
        checker.join(timeout=5)
        self.assertEqual(res, {"job": existing_id})
        self.assertEqual(lock_available, [True])

        # 2. regenerate() must release app.lock across initialize() preflight.
        app.jobs[self.date + ".gm"]["state"] = "stopped"
        app.jobs[self.date + ".gm"]["session"] = None
        app.save_jobs()
        entered.clear()
        release.clear()
        lock_available.clear()

        def slow_initialize(runtime, job, previous=None):
            entered.set()
            release.wait(timeout=5)
            return {"awaiting": True}

        checker = threading.Thread(target=check_lock)
        checker.start()
        with patch.object(
            briefing_preflight, "initialize", side_effect=slow_initialize
        ):
            regen = app.regenerate(
                {
                    "date": self.date,
                    "kind": "gm",
                    "id": "3" * 32,
                    "previous": existing_id,
                }
            )
        checker.join(timeout=5)
        self.assertIn("job", regen)
        self.assertEqual(lock_available, [True])

    def test_competing_recover_and_reply_prevent_double_dispatch(self):
        import threading

        from goodmorning.briefings import briefing_preflight

        chamber = FakeChamber()
        app = BrowserApp(self.root, chamber, preflight=True)
        existing_id = "4" * 32
        app.jobs[self.date + ".gm"] = {
            "id": existing_id,
            "date": self.date,
            "kind": "gm",
            "state": "stopped",
            "session": "ses_existing",
            "language": "en",
            "model": "default",
            "created": 1.0,
        }
        app.save_jobs()

        entered = threading.Event()
        release = threading.Event()
        dispatched = []

        def slow_control(action, **params):
            if action == "session.status":
                entered.set()
                release.wait(timeout=5)
                return {"sessionStatus": {"type": "idle"}}
            return chamber.control(action, **params)

        def fake_continue(live, previous, question=None):
            dispatched.append(live.get("recovery_request"))
            with app.lock:
                live["state"] = "running"
                app.save_jobs()

        second_error = []

        def competing_recover():
            entered.wait(timeout=5)
            try:
                app.recover(existing_id, {"id": "6" * 32})
            except ValueError as err:
                second_error.append(str(err))
            finally:
                release.set()

        # 1. Two competing recover() calls with different IDs must never double-dispatch.
        competitor = threading.Thread(target=competing_recover)
        competitor.start()
        with (
            patch.object(chamber, "pending", return_value=([], [])),
            patch.object(chamber, "control", side_effect=slow_control),
            patch.object(app, "continue_session", side_effect=fake_continue),
        ):
            res = app.recover(existing_id, {"id": "5" * 32})
        competitor.join(timeout=5)
        self.assertEqual(res, {"job": existing_id})
        self.assertEqual(len(second_error), 1)
        self.assertIn("may still be running", second_error[0])
        # Wait briefly for continue_session thread to record its single dispatch.
        deadline = threading.Event()
        for _ in range(50):
            if dispatched:
                break
            deadline.wait(0.02)
        self.assertEqual(dispatched, ["5" * 32])

        # 2. Competing reply() vs preflight recover() must refuse reply() while recover() holds transitioning/preparing.
        preflight_id = "7" * 32
        app.jobs[self.date + ".gm"] = {
            "id": preflight_id,
            "date": self.date,
            "kind": "gm",
            "state": "preflight",
            "session": None,
            "language": "en",
            "model": "default",
            "created": 1.0,
        }
        app.save_jobs()
        (app.job_dir / (preflight_id + ".context.json")).write_text(
            json.dumps({"awaiting": True, "form": {"id": "frm_pre"}}),
            encoding="utf-8",
        )
        entered.clear()
        release.clear()
        reply_error = []

        def slow_init(runtime, job, previous=None):
            entered.set()
            release.wait(timeout=5)
            return {"awaiting": True, "form": {"id": "frm_pre_2"}}

        def competing_reply():
            entered.wait(timeout=5)
            try:
                app.reply(preflight_id, "form", "frm_pre", {"answer": {}})
            except ValueError as err:
                reply_error.append(str(err))
            finally:
                release.set()

        r_thread = threading.Thread(target=competing_reply)
        r_thread.start()
        with patch.object(briefing_preflight, "initialize", side_effect=slow_init):
            app.recover(preflight_id, {"id": "8" * 32})
        r_thread.join(timeout=5)
        self.assertEqual(len(reply_error), 1)
        self.assertIn("feedback form changed", reply_error[0])
        self.assertEqual(app.jobs[self.date + ".gm"]["state"], "preflight")

    def test_park_bails_when_superseded_and_preserves_answered_on_close_false(self):
        app = BrowserApp(self.root, FakeChamber())
        key = self.date + ".gm"
        form = {"id": "frm_1", "fields": []}

        # 1. Superseded job is untouched by park().
        app.jobs[key] = {
            "id": "a" * 32,
            "date": self.date,
            "kind": "gm",
            "state": "superseded",
            "session": "ses_old",
        }
        app.park("a" * 32, "ses_old", [form])
        self.assertNotIn("questions", app.jobs[key])

        # 2. Replaced job (different active entry for date.kind) is untouched by park().
        old_job = {
            "id": "b" * 32,
            "date": self.date,
            "kind": "gm",
            "state": "running",
            "session": "ses_b",
        }
        new_job = {
            "id": "c" * 32,
            "date": self.date,
            "kind": "gm",
            "state": "running",
            "session": "ses_c",
        }
        app.jobs[key] = new_job
        app.jobs["archived"] = old_job
        app.park("b" * 32, "ses_b", [form])
        self.assertNotIn("questions", old_job)
        self.assertNotIn("questions", new_job)
        app.jobs.pop("archived")

        # 3. When close_question() returns False, preserve an entry that already has "answer".
        def close_after_answer(chamber, session, form_id):
            with app.lock:
                for q in app.jobs[key]["questions"]:
                    if q["id"] == "frm_answered":
                        q["answer"] = {"ok": "yes"}
            return False

        with patch(
            "goodmorning.web.briefing_server.close_question",
            side_effect=close_after_answer,
        ):
            app.park(
                "c" * 32,
                "ses_c",
                [
                    {"id": "frm_answered", "fields": []},
                    {"id": "frm_unanswered", "fields": []},
                ],
            )
        remaining_ids = [q["id"] for q in app.jobs[key]["questions"]]
        self.assertEqual(remaining_ids, ["frm_answered"])
        self.assertEqual(app.jobs[key]["questions"][0]["answer"], {"ok": "yes"})


if __name__ == "__main__":
    if "--serve-fixture" in sys.argv:
        root = Path(sys.argv[-1])
        from support import returning_viewer

        returning_viewer(root)

        class CompletingFixture(FakeChamber):
            def request(self, path, body=None, method=None):
                result = super().request(path, body, method)
                if not self.forms and not self.permissions:
                    (
                        root / "daily" / (briefing_day("Europe/London") + ".gm.json")
                    ).write_text(GM)
                    self.busy = False
                return result

        serve_live(BrowserApp(root, CompletingFixture()), 0)
    else:
        unittest.main()
