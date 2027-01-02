"""Live viewer isolation, date boundaries and agent round-trips, without model calls."""

import hashlib
import io
import json
import sys
import tempfile
import time
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.error import HTTPError

from support import (
    GM,
    TEMP_ROOT,
    FakeChamber,
    HTTPFixture,
    ImmediateThread,
    complete_profile,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))

from goodmorning.briefings.briefing_day import briefing_day
from goodmorning.web.briefing_chat import DELIVERY_GRACE
from goodmorning.web.briefing_server import (
    BrowserApp,
    Chamber,
    is_engine_unready_error,
    serve_live,
)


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

    def test_edition_json_is_read_only_and_does_not_change_records(self):
        from goodmorning.web import ui_json

        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        before = {
            path: path.read_bytes() for path in self.root.rglob("*") if path.is_file()
        }
        edition = ui_json.edition_json(self.app, "2026-10-10", "gm")
        self.assertEqual(edition["sections"][0]["id"], "section-1")
        self.assertEqual({path: path.read_bytes() for path in before}, before)

    def test_offline_copy_is_the_latest_saved_edition_without_tokens_or_controls(self):
        import os
        from unittest.mock import patch

        from goodmorning.web import ui_json

        with self.assertRaises(ValueError):
            ui_json.offline_json(
                self.app, "gm"
            )  # Nothing saved this week: devices drop their copy.
        older = self.root / "daily/2026-10-08.gm.json"
        older.write_text(GM)
        # Saved after midnight, before the account's day ends at 04:00: still that day's edition.
        os.utime(older, (0, datetime(2026, 10, 9, 0, 5, tzinfo=UTC).timestamp()))
        payload = ui_json.offline_json(self.app, "gm")
        self.assertEqual(payload["kind"], "gm")
        self.assertEqual(payload["date"], "2026-10-08")
        self.assertEqual(payload["timezone"], "Europe/London")
        self.assertEqual(
            payload["saved_time"], "01:05"
        )  # The saved time in the account's timezone (London, BST).
        serialized = json.dumps(payload)
        self.assertNotIn(self.app.csrf, serialized)
        self.assertNotIn("csrf", serialized)
        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.assertEqual(ui_json.offline_json(self.app, "gm")["date"], "2026-10-10")
        # While a regenerated edition awaits its check, devices keep the copy they have.
        self.app.preflight = True
        self.app.jobs["2026-10-10.gm"] = {
            "id": "a" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "running",
        }
        with patch.object(self.app, "status", return_value={"state": "running"}):
            self.assertIsNone(ui_json.offline_json(self.app, "gm"))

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
        from goodmorning.web import ui_json

        self.assertEqual(
            self.app.dates(), [f"2026-10-{i:02}" for i in range(10, 3, -1)]
        )
        edition = ui_json.edition_json(self.app, "2026-10-04", "gn")
        self.assertTrue(edition["missing"])
        self.assertFalse(edition["can_generate"])
        self.assertNotEqual(edition["date"], edition["today"])
        with self.assertRaises(ValueError):
            self.app.start("2026-10-09", "gm")
        with self.assertRaises(ValueError):
            ui_json.edition_json(self.app, "2026-10-03", "gm")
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

    def test_missing_today_has_generation_state(self):
        from goodmorning.web import ui_json

        edition = ui_json.edition_json(self.app, "2026-10-10", "gm")
        self.assertTrue(edition["missing"])
        self.assertEqual(edition["date"], edition["today"])
        self.assertTrue(edition["can_generate"])

    def test_incomplete_setup_replaces_generation_without_model_or_record_changes(self):
        from goodmorning.web import ui_json

        for profile in (
            "",
            "timezone: Europe/London\n",
            "city: London, GB\nnews_country: GB\n",
        ):
            (self.root / "profile.md").write_text(profile)
            before = set(self.root.rglob("*"))
            for kind in ("gm", "gn"):
                boot = ui_json.bootstrap_json(self.app, kind)
                self.assertFalse(boot["initialized"])
                self.assertEqual(boot["default_mode"], "initialize")
                with self.assertRaisesRegex(ValueError, "Initialize"):
                    self.app.start("2026-10-10", kind)
            self.assertEqual(before, set(self.root.rglob("*")))
            self.assertEqual(self.chamber.calls, [])

    def test_today_marker_is_unique_and_independent_of_archive_selection(self):
        from goodmorning.web import ui_json

        for selected, kind in [("2026-10-10", "gm"), ("2026-10-07", "gn")]:
            week = ui_json._week_days(self.app, selected, kind)
            self.assertEqual(sum(1 for d in week if d["is_today"]), 1)
            today_item = next(d for d in week if d["is_today"])
            self.assertEqual(today_item["href"], f"/{kind}")
            self.assertEqual(today_item["date"], "2026-10-10")
        self.app.now = lambda: datetime(2026, 10, 11, 3, 0, tzinfo=UTC)
        week = ui_json._week_days(self.app, "2026-10-10", "gm")
        today_item = next(d for d in week if d["is_today"])
        self.assertEqual(today_item["date"], "2026-10-11")

    def test_rollover_changes_current_day_but_keeps_selected_archive(self):
        from goodmorning.web import ui_json

        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.app.now = lambda: datetime(2026, 10, 11, 2, 59, 59, tzinfo=UTC)
        self.assertEqual(self.app.today(), "2026-10-10")
        self.app.now = lambda: datetime(2026, 10, 11, 3, 0, 0, tzinfo=UTC)
        self.assertEqual(self.app.today(), "2026-10-11")
        today_ed = ui_json.edition_json(self.app, self.app.today(), "gm")
        self.assertTrue(today_ed["missing"])
        self.assertTrue(today_ed["can_generate"])
        archive = ui_json.edition_json(self.app, "2026-10-10", "gm")
        self.assertFalse(archive["missing"])
        self.assertEqual(archive["greeting"], "Good morning")

    def test_saved_archive_source_unchanged(self):
        from goodmorning.web import ui_json

        source = self.root / "daily/2026-10-10.gm.json"
        source.write_text(GM)
        edition = ui_json.edition_json(self.app, "2026-10-10", "gm")
        self.assertEqual(source.read_text(), GM)
        self.assertEqual(edition["greeting"], "Good morning")

    def test_missing_past_day_shows_week_day_flags(self):
        from goodmorning.web import ui_json

        (self.root / "daily/2026-10-10.gm.json").write_text(GM)
        self.app.now = lambda: datetime(2026, 10, 11, 12, tzinfo=UTC)
        edition = ui_json.edition_json(self.app, "2026-10-09", "gm")
        self.assertTrue(edition["missing"])
        self.assertFalse(edition["can_generate"])
        by_date = {d["date"]: d for d in edition["week_days"]}
        self.assertFalse(by_date["2026-10-09"]["ready"])
        self.assertTrue(by_date["2026-10-09"]["selected"])
        self.assertTrue(by_date["2026-10-10"]["ready"])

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
        """Before section 1 is ready, preview returns real plan chips without completed sections (#445)."""
        from goodmorning.briefings.briefing_stream import publish
        from goodmorning.web import ui_json

        edition = ui_json.edition_json(self.app, "2026-10-10", "gm")
        self.assertTrue(edition["missing"])
        self.assertEqual(edition.get("sections", []), [])
        job = self.start()
        plan = [["weather", "Weather"], ["news", "Yesterday’s news"]]
        publish(
            self.root,
            job,
            {"v": 1, "greeting": "Morning.", "opening": "Opening.", "sections": []},
            plan,
        )
        first = ui_json.preview_json(self.app, job, after=-1)
        self.assertIn("sections", first)
        self.assertEqual(
            [item["id"] for item in first["plan"]], ["section-1", "section-2"]
        )
        self.assertEqual(first["resolved"], 0)
        self.assertEqual(first["changes"], [])
        later = ui_json.preview_json(self.app, job, after=0)
        self.assertNotIn("sections", later)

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
        def control(action, **kwargs):
            self.chamber.calls.append((action, kwargs))
            if action == "session.create":
                return {"sessionId": "ses_fixture"}
            if action == "session.send":
                raise TimeoutError("Synthetic private prompt text")
            return {"sessionStatus": {"type": "busy"}}

        self.chamber.control = control
        record = {
            "id": "a" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
        }
        self.app.jobs["2026-10-10.gm"] = record
        with self.assertLogs(
            "goodmorning.web.briefing_server", level="WARNING"
        ) as logs:
            self.app.dispatch(record)
        self.assertEqual(record["state"], "uncertain")
        self.assertEqual(record["session"], "ses_fixture")
        self.assertIn("uncertain_since", record)
        expected_prompt = self.app.generation_prompt(record).strip()
        self.assertEqual(
            record["prompt_hash"], hashlib.sha256(expected_prompt.encode()).hexdigest()
        )
        self.assertIn("session.send", logs.output[0])
        self.assertIn("TimeoutError", logs.output[0])
        self.assertNotIn("private", logs.output[0])
        self.assertEqual(self.app.start("2026-10-10", "gm")["job"], record["id"])
        self.assertEqual(
            sum(action == "session.send" for action, _ in self.chamber.calls), 1
        )

    def test_session_create_failures_stop_without_uncertain(self):
        self.app.preflight = True
        for error, expected_status in (
            (
                HTTPError(
                    "http://127.0.0.1/api/session",
                    503,
                    "Service Unavailable",
                    None,
                    io.BytesIO(b'{"code": "service_starting", "secret": "private"}'),
                ),
                "status=503",
            ),
            (TimeoutError("Synthetic private timeout"), None),
        ):
            with self.subTest(error=type(error).__name__):
                self.app.jobs.clear()
                self.chamber.calls.clear()

                def control(action, _error=error, **kwargs):
                    self.chamber.calls.append((action, kwargs))
                    if action == "session.create":
                        raise _error
                    raise AssertionError(action)

                self.chamber.control = control
                record = {
                    "id": "b" * 32,
                    "date": "2026-10-10",
                    "kind": "gm",
                    "state": "starting",
                }
                self.app.jobs["2026-10-10.gm"] = record
                with self.assertLogs(
                    "goodmorning.web.briefing_server", level="WARNING"
                ) as logs:
                    self.app.dispatch(record)
                self.assertEqual(record["state"], "stopped")
                self.assertIsNone(record.get("session"))
                self.assertIn("session.create", logs.output[0])
                self.assertIn(type(error).__name__, logs.output[0])
                if expected_status:
                    self.assertIn(expected_status, logs.output[0])
                if isinstance(error, HTTPError):
                    error.close()
                self.assertNotIn("private", logs.output[0])
                status = self.app.status(record["id"])
                self.assertEqual(status["state"], "stopped")
                self.assertEqual(status["recovery_action"], "restart")
                self.assertTrue(status["regeneratable"])

    def test_apply_to_session_failure_stops_and_allows_resume(self):
        self.app.preflight = True
        record = {
            "id": "c" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
        }
        self.app.jobs["2026-10-10.gm"] = record
        with (
            patch(
                "goodmorning.web.briefing_server.site_models.apply_to_session",
                side_effect=OSError("Synthetic private model failure"),
            ),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            self.app.dispatch(record)
        self.assertEqual(record["state"], "stopped")
        self.assertEqual(record["session"], "ses_fixture")
        self.assertIn("apply_to_session", logs.output[0])
        self.assertIn("OSError", logs.output[0])
        self.assertNotIn("private", logs.output[0])
        self.chamber.idle()
        status = self.app.status(record["id"])
        self.assertEqual(status["state"], "stopped")
        self.assertEqual(status["recovery_action"], "resume")
        self.assertTrue(status["regeneratable"])

    def test_session_send_engine_unready_stops_instead_of_uncertain(self):
        self.app.preflight = True
        error = HTTPError(
            "http://127.0.0.1/api/session/ses_fixture/prompt",
            503,
            "Service Unavailable",
            None,
            io.BytesIO(b'{"code": "service_starting"}'),
        )

        def control(action, **kwargs):
            self.chamber.calls.append((action, kwargs))
            if action == "session.create":
                return {"sessionId": "ses_fixture"}
            if action == "session.send":
                raise error
            return {"sessionStatus": {"type": "idle"}}

        self.chamber.control = control
        record = {
            "id": "d" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
        }
        self.app.jobs["2026-10-10.gm"] = record
        with (
            patch.object(
                self.app, "prepared_prompt", return_value="/gm\nPrepare receipt: {}"
            ),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            self.app.dispatch(record)
        self.assertEqual(record["state"], "stopped")
        self.assertNotIn("uncertain_since", record)
        self.assertIn("session.send", logs.output[0])
        self.assertIn("status=503", logs.output[0])
        self.chamber.idle()
        status = self.app.status(record["id"])
        self.assertEqual(status["state"], "stopped")
        self.assertEqual(status["recovery_action"], "resume")

    def test_is_engine_unready_error_handles_edge_cases(self):
        for code in ("service_starting", "service_stopping", "service_failed"):
            err = HTTPError(
                "http://127.0.0.1/x",
                503,
                "Service Unavailable",
                None,
                io.BytesIO(json.dumps({"code": code}).encode()),
            )
            self.assertTrue(is_engine_unready_error(err))
        # Already consumed / empty / non-JSON / wrong code / non-503 / non-HTTPError.
        consumed = HTTPError(
            "http://127.0.0.1/x",
            503,
            "Service Unavailable",
            None,
            io.BytesIO(b'{"code": "service_starting"}'),
        )
        consumed.read()
        for err in (
            consumed,
            HTTPError(
                "http://127.0.0.1/x",
                503,
                "Service Unavailable",
                None,
                io.BytesIO(b"not json"),
            ),
            HTTPError(
                "http://127.0.0.1/x",
                503,
                "Service Unavailable",
                None,
                io.BytesIO(b'{"code": "other"}'),
            ),
            HTTPError(
                "http://127.0.0.1/x",
                500,
                "Internal Error",
                None,
                io.BytesIO(b'{"code": "service_starting"}'),
            ),
            TimeoutError("timeout"),
        ):
            self.assertFalse(is_engine_unready_error(err))
            if isinstance(err, HTTPError):
                err.close()

    def test_restart_marks_starting_as_uncertain_with_timestamp(self):
        record = {
            "id": "e" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
            "session": "ses_fixture",
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        before = time.time()
        restored = BrowserApp(self.root, self.chamber, now=self.app.now)
        job = restored.job(record["id"])
        self.assertEqual(job["state"], "uncertain")
        self.assertGreaterEqual(job["uncertain_since"], before)

    def test_settle_uncertain_without_session_stops_immediately(self):
        self.app.preflight = True
        record = {
            "id": "f" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
            "uncertain_since": time.time(),
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        status = self.app.status(record["id"])
        self.assertEqual(status["state"], "stopped")
        self.assertEqual(status["recovery_action"], "restart")
        self.assertTrue(status["regeneratable"])
        self.assertNotIn("uncertain_since", self.app.job(record["id"]))

    def test_settle_uncertain_reconciles_delivered_prompt_to_running(self):
        prompt = "/gm\nBrowser job: " + ("1" * 32)
        record = {
            "id": "1" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
            "session": "ses_fixture",
            "prompt_hash": hashlib.sha256(prompt.strip().encode()).hexdigest(),
            "uncertain_since": time.time(),
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        self.chamber.forms = []
        self.chamber.permissions = []
        self.chamber.busy = True
        orig_request = self.chamber.request

        def request(path, body=None, method=None):
            if path.startswith("/api/session/ses_fixture/message"):
                return {"data": [{"type": "user", "text": prompt + "\n"}]}
            return orig_request(path, body, method)

        self.chamber.request = request
        status = self.app.status(record["id"])
        self.assertEqual(status["state"], "running")
        job = self.app.job(record["id"])
        self.assertEqual(job["state"], "running")
        self.assertNotIn("uncertain_since", job)
        self.assertIsNotNone(job.get("running_at"))
        self.assertEqual(
            sum(action == "session.send" for action, _ in self.chamber.calls), 0
        )

    def test_settle_uncertain_respects_grace_busy_and_idle(self):
        self.app.preflight = True
        prompt = "/gm\nBrowser job: " + ("2" * 32)
        record = {
            "id": "2" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
            "session": "ses_fixture",
            "prompt_hash": hashlib.sha256(prompt.strip().encode()).hexdigest(),
            "uncertain_since": time.time(),
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        orig_request = self.chamber.request

        def request(path, body=None, method=None):
            if path.startswith("/api/session/ses_fixture/message"):
                return {"data": []}
            return orig_request(path, body, method)

        self.chamber.request = request
        self.chamber.idle()

        # Idle, but still inside DELIVERY_GRACE -> stays uncertain.
        self.assertEqual(self.app.status(record["id"])["state"], "uncertain")

        # Past DELIVERY_GRACE, but session is busy -> stays uncertain.
        self.chamber.busy = True
        record["uncertain_since"] = time.time() - DELIVERY_GRACE - 1
        self.assertEqual(self.app.status(record["id"])["state"], "uncertain")

        # Past DELIVERY_GRACE and idle -> settles to stopped with resume recovery.
        self.chamber.idle()
        status = self.app.status(record["id"])
        self.assertEqual(status["state"], "stopped")
        self.assertEqual(status["recovery_action"], "resume")
        self.assertTrue(status["regeneratable"])
        self.assertNotIn("uncertain_since", self.app.job(record["id"]))

    def test_settle_uncertain_leaves_job_uncertain_when_engine_unreachable(self):
        record = {
            "id": "3" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
            "session": "ses_fixture",
            "prompt_hash": "0" * 64,
            "uncertain_since": time.time() - DELIVERY_GRACE - 10,
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()

        def fail_request(*args, **kwargs):
            raise OSError("Engine down")

        self.chamber.request = fail_request
        self.chamber.pending = fail_request
        self.assertEqual(self.app.status(record["id"])["state"], "uncertain")
        self.assertEqual(self.app.job(record["id"])["state"], "uncertain")

    def test_continue_session_logs_pre_send_and_handles_engine_unready(self):
        question = {
            "id": "frm_test",
            "form": self.chamber.forms[0],
            "parked": True,
            "answer": {"progress": ["unreported"]},
        }
        record = {
            "id": "4" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
            "session": "ses_fixture",
            "questions": [question],
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.chamber.idle()
        with (
            patch(
                "goodmorning.web.briefing_server.site_models.apply_to_session",
                side_effect=OSError("Synthetic private continue failure"),
            ),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            self.app.continue_session(record, "waiting", question)
        self.assertEqual(record["state"], "waiting")
        self.assertNotIn("answer", question)
        self.assertIn("continue.prepare", logs.output[0])
        self.assertNotIn("private", logs.output[0])

        question["answer"] = {"progress": ["unreported"]}
        record["state"] = "starting"
        error = HTTPError(
            "http://127.0.0.1/api/session/ses_fixture/prompt",
            503,
            "Service Unavailable",
            None,
            io.BytesIO(b'{"code": "service_stopping"}'),
        )

        def control(action, **kwargs):
            if action == "session.status":
                return {"sessionStatus": {"type": "idle"}}
            if action == "session.send":
                raise error
            raise AssertionError(action)

        self.chamber.control = control
        with self.assertLogs(
            "goodmorning.web.briefing_server", level="WARNING"
        ) as logs:
            self.app.continue_session(record, "waiting", question)
        self.assertEqual(record["state"], "waiting")
        self.assertNotIn("answer", question)
        self.assertIn("continue.send", logs.output[0])
        self.assertIn("status=503", logs.output[0])

    def test_settle_uncertain_reopens_parked_question_and_checks_stopped_label(self):
        self.app.preflight = True
        # Pre-session stopped job should display the stopped label, not "Opening your secretary's desk".
        no_session = {
            "id": "5" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
        }
        self.app.jobs["2026-10-10.gm"] = no_session
        self.app.save_jobs()
        status = self.app.status(no_session["id"])
        self.assertEqual(status["state"], "stopped")
        self.assertIn("Preparation stopped", status["label"])
        self.assertEqual(status["recovery_action"], "restart")

        # Undelivered continuation for a parked question reopens the question and requires prompt_needed copies.
        prompt_text = "/gm\nBrowser job: " + "6" * 32
        prompt_hash = hashlib.sha256(prompt_text.strip().encode()).hexdigest()
        question = {
            "id": "frm_reopen",
            "form": {**self.chamber.forms[0], "id": "frm_reopen"},
            "parked": True,
            "answer": {"progress": ["unreported"]},
        }
        record = {
            "id": "6" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
            "session": "ses_fixture",
            "prompt_hash": prompt_hash,
            "prompt_needed": 2,
            "uncertain_question": "frm_reopen",
            "uncertain_since": time.time() - DELIVERY_GRACE - 10,
            "questions": [question],
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        real_request = self.chamber.request

        def request(path, body=None, method=None):
            if path.startswith("/api/session/ses_fixture/message"):
                # Only 1 prior copy exists in the transcript, not the 2nd send.
                return {"data": [{"type": "user", "text": prompt_text}]}
            return real_request(path, body, method)

        self.chamber.request = request
        self.chamber.forms = []
        self.chamber.idle()
        status = self.app.status(record["id"])
        # Because the parked question was reopened (answer popped), status surfaces it as waiting again!
        self.assertEqual(status["state"], "waiting")
        self.assertEqual(status["forms"][0]["id"], "frm_reopen")
        self.assertNotIn("answer", self.app.job(record["id"])["questions"][0])
        self.assertNotIn("uncertain_question", self.app.job(record["id"]))
        self.assertEqual(self.app.job(record["id"])["state"], "running")
        from goodmorning.web import activity

        self.assertEqual(
            activity.snapshot(self.app, "job", record["id"])["state"], "waiting"
        )

    def test_stopped_job_stays_stopped_when_status_engine_probes_fail(self):
        self.app.preflight = True
        record = {
            "id": "7" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
            "language": "en",
            "model": "default",
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        with (
            patch(
                "goodmorning.web.briefing_server.site_models.apply_to_session",
                side_effect=OSError("Engine unavailable during model switch"),
            ),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING"),
        ):
            self.app.dispatch(record)
        self.assertEqual(record["state"], "stopped")
        self.assertIsNotNone(record.get("session"))

        def fail_probe(*args, **kwargs):
            raise AssertionError("status() must not probe the engine for a stopped job")

        self.chamber.pending = fail_probe
        self.chamber.control = fail_probe
        status = self.app.status(record["id"])
        self.assertEqual(status["state"], "stopped")
        self.assertIn("Preparation stopped", status["label"])
        self.assertEqual(status["recovery_action"], "resume")
        self.assertTrue(status["regeneratable"])

    def test_pre_send_save_jobs_failure_restores_definite_state_without_sending(self):
        # 1. dispatch(): OSError persisting prompt_hash stops cleanly without calling session.send.
        record = {
            "id": "a" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
            "language": "en",
        }
        self.app.jobs["2026-10-10.gm"] = record
        real_save = self.app.save_jobs
        calls = {"n": 0}

        def fail_second_save():
            calls["n"] += 1
            if calls["n"] >= 2:
                raise OSError("Disk full before send")
            real_save()

        with (
            patch.object(self.app, "save_jobs", side_effect=fail_second_save),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            self.app.dispatch(record)
        self.assertEqual(record["state"], "stopped")
        self.assertFalse(self.chamber.sent.is_set())
        self.assertIn("session.prepare_save", logs.output[0])

        # 2. continue_session(): OSError persisting prompt_hash restores previous state and reopens question.
        question = {
            "id": "frm_save",
            "form": {**self.chamber.forms[0], "id": "frm_save"},
            "parked": True,
            "answer": {"progress": ["unreported"]},
        }
        cont = {
            "id": "b" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "starting",
            "session": "ses_fixture",
            "questions": [question],
        }
        self.app.jobs["2026-10-10.gm"] = cont
        self.chamber.idle()
        with (
            patch.object(
                self.app, "save_jobs", side_effect=OSError("Disk full before continue")
            ),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            self.app.continue_session(cont, "running", question)
        self.assertEqual(cont["state"], "running")
        self.assertNotIn("answer", question)
        self.assertFalse(self.chamber.sent.is_set())
        self.assertIn("continue.prepare", logs.output[0])

    def test_restart_during_reply_continuation_reopens_parked_question(self):
        from goodmorning.web import activity

        self.app.preflight = True
        initial_prompt = "/gm\nBrowser job: " + "8" * 32
        initial_hash = hashlib.sha256(initial_prompt.strip().encode()).hexdigest()
        question_form = {**self.chamber.forms[0], "id": "frm_parked"}
        record = {
            "id": "8" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "running",
            "session": "ses_fixture",
            "delivered_hashes": [initial_hash],
            "questions": [{"id": "frm_parked", "form": question_form, "parked": True}],
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()
        self.chamber.forms = []

        # User submits answer, persisting starting + pending_send=False + uncertain_question,
        # then the viewer restarts BEFORE continue_session() prepares or sends anything.
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            self.app.reply(
                record["id"],
                "form",
                "frm_parked",
                {"answer": {"progress": ["unreported"]}},
            )
        saved = self.app.job(record["id"])
        self.assertEqual(saved["state"], "starting")
        self.assertIs(saved["pending_send"], False)
        self.assertEqual(saved["uncertain_question"], "frm_parked")

        # Simulate restart: BrowserApp.__init__ turns starting -> uncertain.
        restored = BrowserApp(self.root, self.chamber, now=self.app.now, preflight=True)
        self.assertEqual(restored.job(record["id"])["state"], "uncertain")

        # Even though the engine transcript contains the previous prompt, status() settles
        # via pending_send=False without mistaking the previous prompt for the new answer.
        real_request = self.chamber.request

        def request(path, body=None, method=None):
            if path.startswith("/api/session/ses_fixture/message"):
                return {"data": [{"type": "user", "text": initial_prompt}]}
            return real_request(path, body, method)

        self.chamber.request = request
        self.chamber.idle()
        status = restored.status(record["id"])
        self.assertEqual(status["state"], "waiting")
        self.assertEqual(status["forms"][0]["id"], "frm_parked")
        self.assertEqual(restored.job(record["id"])["state"], "running")
        self.assertNotIn("answer", restored.job(record["id"])["questions"][0])
        self.assertEqual(
            activity.snapshot(restored, "job", record["id"])["state"], "waiting"
        )

    def test_settle_uncertain_ignores_stale_attempt_nonce(self):
        record = {
            "id": "9" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "uncertain",
            "session": "ses_fixture",
            "prompt_hash": "a" * 64,
            "pending_send": True,
            "dispatch_nonce": "attempt_old",
            "uncertain_since": time.time() - DELIVERY_GRACE - 10,
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()

        def mutate_nonce(path, body=None, method=None):
            if path.startswith("/api/session/ses_fixture/message"):
                # A newer attempt replaced dispatch_nonce while this probe was in flight.
                record["dispatch_nonce"] = "attempt_new"
                return {"data": []}
            return {"data": {}}

        self.chamber.request = mutate_nonce
        self.chamber.idle()
        self.app.settle_uncertain(record["id"])
        self.assertEqual(record["state"], "uncertain")
        self.assertEqual(record["dispatch_nonce"], "attempt_new")

    def test_status_and_edition_json_include_job_id_for_recovery_and_regenerate(self):
        from goodmorning.web import ui_json

        self.app.preflight = True
        record = {
            "id": "e" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "stopped",
            "language": "en",
        }
        self.app.jobs["2026-10-10.gm"] = record
        self.app.save_jobs()

        status = self.app.status(record["id"])
        self.assertEqual(status["id"], record["id"])
        self.assertEqual(status["recovery_action"], "restart")
        self.assertTrue(status["regeneratable"])

        edition = ui_json.edition_json(self.app, "2026-10-10", "gm")
        self.assertEqual(edition["job"], record["id"])
        self.assertEqual(edition["status"]["id"], record["id"])
        self.assertEqual(edition["status"]["recovery_action"], "restart")

        # Superseded and ready/corrupted complete statuses also include id/date/kind.
        superseded = {
            "id": "f" * 32,
            "date": "2026-10-10",
            "kind": "gm",
            "state": "superseded",
        }
        self.app.jobs["2026-10-10.gm." + superseded["id"]] = superseded
        sup_status = self.app.status(superseded["id"])
        self.assertEqual(sup_status["id"], superseded["id"])
        self.assertEqual(sup_status["date"], "2026-10-10")
        self.assertEqual(sup_status["kind"], "gm")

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

    def test_query_validation_and_json_preference_posts(self):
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

        # JSON POSTs to /api/language and /api/color-schemes succeed; legacy form-encoded POSTs are rejected on the viewer.
        self.assertEqual(
            self.request("/api/language", {"language": "en"})["language"], "en"
        )
        self.assertEqual(
            self.request(
                "/api/color-schemes", {"day": "morning-sky", "night": "starry"}
            )["day"],
            "morning-sky",
        )
        from urllib.parse import urlencode
        from urllib.request import Request, urlopen

        req = Request(
            self.address + "/api/language",
            data=urlencode({"csrf": self.csrf, "language": "en"}).encode(),
            headers={
                "Content-Type": "application/x-www-form-urlencoded",
                "Origin": self.address,
                "X-Briefing-CSRF": self.csrf,
            },
        )
        with self.assertRaises(HTTPError) as resp:
            urlopen(req)
        self.assertEqual(resp.exception.code, 400)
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
