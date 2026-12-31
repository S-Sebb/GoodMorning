"""Mechanical web workflow: short dispatch, explicit feedback and durable tasks."""

import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from copy import deepcopy
from datetime import UTC, datetime
from pathlib import Path
from threading import Thread
from unittest.mock import patch

from support import TEMP_ROOT, FakeChamber, ImmediateThread, complete_profile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.briefings import briefing_document as native
from goodmorning.briefings import briefing_guides
from goodmorning.briefings.briefing_job import (
    act,
    context_path,
    decode_input,
    default_plan,
    next_step,
    save_weather_frame,
    timings_path,
    with_weather_frame,
)
from goodmorning.briefings.briefing_preflight import answer, initialize
from goodmorning.briefings.briefing_stream import load
from goodmorning.records import memory, state
from goodmorning.records.daily import amend as daily_amend
from goodmorning.records.daily import inspect
from goodmorning.web.briefing_server import BrowserApp


class JobTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        workers = []

        def worker(*args, **kwargs):
            thread = Thread(*args, **kwargs)
            workers.append(thread)
            return thread

        def join_workers():
            for thread in workers:
                thread.join(5)
                self.assertFalse(
                    thread.is_alive(),
                    "Fixture worker must finish before deleting its runtime",
                )

        patcher = patch(
            "goodmorning.web.briefing_server.threading.Thread", side_effect=worker
        )
        patcher.start()
        self.addCleanup(patcher.stop)
        self.addCleanup(join_workers)
        self.root = Path(self.temp.name)
        complete_profile(self.root)
        (self.root / "daily").mkdir()
        self.chamber = FakeChamber()
        self.app = BrowserApp(
            self.root,
            self.chamber,
            now=lambda: datetime(2026, 10, 11, 12, tzinfo=UTC),
            preflight=True,
        )
        self.identifier = "a" * 32
        self.job = {
            "id": self.identifier,
            "date": "2026-10-11",
            "kind": "gm",
            "session": "ses_fixture",
            "state": "running",
            "workflow": 2,
            "created": datetime(2026, 10, 11, 6, 30, tzinfo=UTC).timestamp(),
        }
        self.app.jobs["2026-10-11.gm"] = self.job
        self.app.save_jobs()
        initialize(self.root, self.job)

    def init(self):
        return act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s plan carefully.",
                "plan": [
                    ["must-do", "Project steps"],
                    ["nice-to-do", "Optional project steps"],
                ],
            },
        )

    def test_saved_user_name_reaches_the_greeting_step(self):
        (self.root / "profile.md").write_text(
            (self.root / "profile.md").read_text() + "user_name: Sam\n"
        )
        initialize(self.root, self.job)
        result = act(self.root, self.identifier, "ses_fixture", "prepare")
        self.assertEqual(result["reply_context"]["user_name"], "Sam")
        for language, optional, only, tonight in (
            (
                "en",
                "or by none",
                "the only place in the briefing for the name",
                "Never list or preview the sections",
            ),
            (
                "zh-CN",
                "也可以不称呼",
                "整份简报只有这里可以出现这个称呼",
                "不要罗列或预告章节",
            ),
        ):
            guide = briefing_guides.guide(
                {"date": "2026-10-20", "website_language": language, "workflow": "gn"},
                {"action": "finish"},
                [],
                runtime=self.root,
                job="j" * 32,
                session="ses_fixture",
            )
            self.assertIn(
                optional, guide
            )  # The name is optional and limited to the greeting.
            self.assertIn(only, guide)
            self.assertIn(
                tonight, guide
            )  # The evening opening speaks to tonight, not the section list (#256).

    def test_owner_and_prepared_context_are_code_owned(self):
        with self.assertRaises(ValueError):
            act(self.root, self.identifier, "ses_other", "prepare")
        self.init()
        target = self.app.job_dir / (self.identifier + ".preview.json")
        before = target.read_bytes()
        for action, payload in (
            (
                "publish",
                {
                    "position": 0,
                    "section": ["must-do", [["tasks", [["open", "Ranking", ""]]]]],
                },
            ),
            ("finish", {}),
        ):
            with self.assertRaises(ValueError):
                act(self.root, self.identifier, "ses_other", action, payload)
        self.assertEqual(target.read_bytes(), before)
        self.assertFalse((self.root / "daily/2026-10-11.gm.json").exists())
        result = act(self.root, self.identifier, "ses_fixture", "prepare")
        self.assertEqual(result["date"], "2026-10-11")
        self.assertNotIn("form", result)
        (self.root / "profile.md").write_text("timezone: Asia/Shanghai\n")
        self.assertEqual(
            act(self.root, self.identifier, "ses_fixture", "prepare")["timezone"],
            "Europe/London",
        )

    def test_exact_recipes_initialize_before_collection_and_advance_one_section(self):
        result = act(self.root, self.identifier, "ses_fixture", "prepare")
        self.assertEqual(result["next"]["action"], "init")
        self.assertNotIn("read", result["next"])
        self.assertIn("--session ses_fixture init", result["next"]["command"])
        result = act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {"greeting": "Morning.", "opening": "Let’s look."},
        )
        self.assertEqual(result["next"]["section"], ["weather", "Weather"])
        self.assertEqual(len(result["next"]["read"]), 1)
        self.assertIn(
            "goodmorning.py weather --secretary-dir", result["next"]["read"][0]
        )
        result = act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": [
                    "weather",
                    [["p", "Forecast unavailable; check before travelling."]],
                ],
            },
        )
        self.assertEqual(result["next"]["position"], 1)
        self.assertEqual(result["next"]["section"], ["news", "News — as of 07:30"])
        self.assertIn(
            "--latest --as-of 2026-10-11T07:30:00+01:00", result["next"]["read"][0]
        )
        self.assertNotIn("calendar", str(result["next"]))

    def test_evening_forecasts_tomorrow_right_after_today(self):
        context = {
            "workflow": "gn",
            "document_version": 2,
            "date": "2026-10-11",
            "tomorrow": "2026-10-12",
            "city": "London, GB",
            "timezone": "Europe/London",
            "paths": {"cache": str(self.root / "cache")},
        }
        for language, expected_titles in (
            (
                "en",
                [
                    "Today",
                    "Weather tomorrow",
                    "Schedule tomorrow",
                    "Tasks tomorrow",
                    "Reminders",
                ],
            ),
            (
                "zh-CN",
                [
                    "今天",
                    "明日天气",
                    "明日日程",
                    "明日待办",
                    "提醒",
                ],
            ),
        ):
            context["website_language"] = language
            plan = default_plan(context)
            self.assertEqual(
                [tag for tag, _ in plan],
                ["today", "weather", "schedule", "tasks", "attention"],
            )
            self.assertEqual([title for _, title in plan], expected_titles)
            action = next_step(
                self.root,
                self.identifier,
                "ses_fixture",
                context,
                {"plan": plan, "outcomes": ["ready"]},
            )
            self.assertTrue(action["read"][0].endswith("--day 2026-10-12"))
            guide = briefing_guides.guide(
                context,
                action,
                plan,
                runtime=self.root,
                job=self.identifier,
                session="ses_fixture",
            )
            self.assertIn('[["outlook"]]', guide)
        morning = {
            **context,
            "workflow": "gm",
            "news": {"countries": [], "as_of": "2026-10-11T07:30:00+01:00"},
        }
        for language, expected_titles in (
            ("en", ["Weather", "News — as of 07:30", "Schedule", "Tasks", "Reminders"]),
            (
                "zh-CN",
                ["天气", "新闻 — 截至 07:30", "日程", "待办任务", "提醒"],
            ),
        ):
            self.assertEqual(
                [
                    title
                    for _, title in default_plan(
                        {**morning, "website_language": language}
                    )
                ],
                expected_titles,
            )
        action = next_step(
            self.root,
            self.identifier,
            "ses_fixture",
            morning,
            {"plan": [["weather", "Weather"]], "outcomes": []},
        )
        self.assertNotIn("--day", action["read"][0])
        self.assertNotIn(
            "outlook",
            briefing_guides.guide(
                morning,
                action,
                [],
                runtime=self.root,
                job=self.identifier,
                session="ses_fixture",
            ),
        )

    def test_evening_schedule_and_tasks_keep_tomorrow_titles_and_reject_mismatches(
        self,
    ):
        from goodmorning.briefings import briefing_job
        from goodmorning.records.inbox_store import initialize as init_v2

        init_v2(self.root)
        real_reads = briefing_job.run_reads
        for (
            language,
            weather_title,
            schedule_title,
            wrong_schedule,
            tasks_title,
            wrong_tasks,
        ) in (
            (
                "en",
                "Weather tomorrow",
                "Schedule tomorrow",
                "Schedule",
                "Tasks tomorrow",
                "Tasks",
            ),
            ("zh-CN", "明日天气", "明日日程", "日程", "明日待办", "待办任务"),
        ):
            # Model-published schedule and tasks fill omitted titles with the plan's tomorrow title
            # and still reject an explicit mismatched title ("Schedule" / "Tasks").
            gn_id = ("b" if language == "en" else "c") * 32
            job = {
                "id": gn_id,
                "date": "2026-10-11",
                "kind": "gn",
                "session": "ses_gn",
                "state": "preflight",
                "workflow": 2,
                "language": language,
                "created": datetime(2026, 10, 11, 20, 0, tzinfo=UTC).timestamp(),
            }
            self.app.jobs["2026-10-11.gn"] = job
            self.app.save_jobs()
            initialize(self.root, job)
            answer(self.root, job, {"details": "No updates today"})
            job["state"] = "running"
            self.app.jobs["2026-10-11.gn"] = job
            self.app.save_jobs()

            def offline_future(commands):
                return [
                    real_reads([cmd])[0]
                    if "--section today" in cmd
                    else {"command": cmd, "exit": 1, "output": "offline"}
                    for cmd in commands
                ]

            with patch(
                "goodmorning.briefings.briefing_job.run_reads",
                side_effect=offline_future,
            ):
                act(self.root, gn_id, "ses_gn", "init", {})
                act(
                    self.root,
                    gn_id,
                    "ses_gn",
                    "publish",
                    {
                        "position": 1,
                        "section": [
                            "weather",
                            [["p", "Weather unavailable."]],
                            "",
                            weather_title,
                        ],
                    },
                )
                with self.assertRaisesRegex(ValueError, "title must match"):
                    act(
                        self.root,
                        gn_id,
                        "ses_gn",
                        "publish",
                        {
                            "position": 2,
                            "section": [
                                "schedule",
                                [["p", "No saved appointments."]],
                                "",
                                wrong_schedule,
                            ],
                        },
                    )
                act(
                    self.root,
                    gn_id,
                    "ses_gn",
                    "publish",
                    {
                        "position": 2,
                        "section": ["schedule", [["p", "No saved appointments."]]],
                    },
                )
                with self.assertRaisesRegex(ValueError, "title must match"):
                    act(
                        self.root,
                        gn_id,
                        "ses_gn",
                        "publish",
                        {
                            "position": 3,
                            "section": [
                                "tasks",
                                [["p", "Task records unavailable."]],
                                "",
                                wrong_tasks,
                            ],
                        },
                    )
                act(
                    self.root,
                    gn_id,
                    "ses_gn",
                    "publish",
                    {
                        "position": 3,
                        "section": ["tasks", [["p", "Task records unavailable."]]],
                    },
                )
            checkpoint = load(self.app.job_dir / (gn_id + ".preview.json"))
            self.assertEqual(checkpoint["document"]["sections"][1][3], schedule_title)
            self.assertEqual(checkpoint["document"]["sections"][2][3], tasks_title)

    def test_weather_read_frame_is_attached_by_code_when_publishing(self):
        frame = {
            "start": "2026-10-11T06:00",
            "past": 6,
            "hours": [[12, 5, 30]] * 18,
            "sun": [["sunrise", 1.2]],
            "night": [[0, 1.2]],
            "snow": False,
            "links": {
                "forecast": "https://open-meteo.com/en/docs#api_response",
                "air": "https://open-meteo.com/en/docs/air-quality-api#api_response",
            },
        }

        def reads(commands):
            return [
                {
                    "command": command,
                    "exit": 0,
                    "output": {"frame": frame, "temp_c": 12, "aqi": {"us_aqi": 30}}
                    if command.endswith("--json")
                    else "London: dry.",
                }
                for command in commands
            ]

        from goodmorning.records.inbox_store import initialize as version_two

        version_two(self.root)
        initialize(self.root, self.job)
        with patch("goodmorning.briefings.briefing_job.run_reads", side_effect=reads):
            act(self.root, self.identifier, "ses_fixture", "init", {})
        self.assertTrue(
            (self.app.job_dir / (self.identifier + ".weather.json")).exists()
        )
        # The model writes only advice; a value it sends anyway is replaced by the read's.
        section = [
            "weather",
            [
                [
                    "weather",
                    [
                        ["temperature", "Mild."],
                        ["precipitation", "100% – Rain likely", "Dry."],
                        ["air", "Fine air."],
                    ],
                ]
            ],
        ]
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {"position": 0, "section": section},
        )
        saved = load(self.app.job_dir / (self.identifier + ".preview.json"))[
            "document"
        ]["sections"][0]
        self.assertEqual(
            saved[1][0],
            [
                "weather",
                [
                    ["temperature", "12° – Today's high · low 12°", "Mild."],
                    ["precipitation", "Dry – Up to 5% chance of rain", "Dry."],
                    ["air", "Good – AQI 30 through the day", "Fine air."],
                ],
                frame,
            ],
        )
        # A retried publish of the agent's own section is recognised as the same one.
        self.assertTrue(
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": section},
            )["reused"]
        )

    def test_evening_outlook_placeholder_is_filled_by_code(self):
        card = ["outlook", 10, 14, "cloud", ["dry"], None, None, [["jacket"]]]
        frame = {
            "start": "2026-10-12T06:00",
            "past": 0,
            "hours": [[12, 5, None]] * 18,
            "sun": [],
            "night": [],
            "snow": False,
            "links": {
                "forecast": "https://open-meteo.com/en/docs#api_response",
                "air": "https://open-meteo.com/en/docs/air-quality-api#api_response",
            },
        }

        def reads(commands):
            return [
                {
                    "command": command,
                    "exit": 0,
                    "output": {"outlook": card, "frame": frame}
                    if command.endswith("--json")
                    else "Dry.",
                }
                for command in commands
            ]

        with patch("goodmorning.briefings.briefing_job.run_reads", side_effect=reads):
            save_weather_frame(
                self.root, self.identifier, "weather --day 2026-10-12", [{"exit": 0}]
            )
        section = ["weather", [["outlook"]], "Sleep well.", "Weather tomorrow"]
        filled = with_weather_frame(self.root, self.identifier, section, "en")
        self.assertEqual(
            filled, ["weather", [card + [frame]], "Sleep well.", "Weather tomorrow"]
        )  # Tomorrow's hours travel with the card, so the page charts them.
        native.validate(
            {
                "v": 2,
                "greeting": "Rain tomorrow",
                "opening": "Evening.",
                "sections": [filled],
            }
        )
        self.assertEqual(
            with_weather_frame(
                self.root,
                self.identifier,
                ["weather", [["weather", [["temperature", "1°C", "Cold."]]]]],
                "en",
            )[1][0],
            ["weather", [["temperature", "1°C", "Cold."]]],
        )  # A card never becomes a morning frame.
        # Without tomorrow's hours the read keeps the daily range; the card publishes without a chart.
        card[4] = ["likely", "rain"]
        frame = None
        with patch("goodmorning.briefings.briefing_job.run_reads", side_effect=reads):
            save_weather_frame(
                self.root, self.identifier, "weather --day 2026-10-12", [{"exit": 0}]
            )
        filled = with_weather_frame(self.root, self.identifier, section, "en")
        self.assertEqual(filled, ["weather", [card], "Sleep well.", "Weather tomorrow"])
        published = {
            "v": 2,
            "greeting": "Rain likely tomorrow, up to 14°",
            "opening": "Evening.",
            "sections": [filled],
        }
        native.validate(published)
        native.headline_facts(published)
        with patch("goodmorning.briefings.briefing_job.run_reads", side_effect=reads):
            save_weather_frame(
                self.root, self.identifier, "weather --day 2026-10-12", [{"exit": 1}]
            )
        self.assertEqual(
            with_weather_frame(self.root, self.identifier, section, "en"), section
        )

    def test_bad_json_and_block_shape_preserve_preview_and_explain_repairs(self):
        self.init()
        target = self.app.job_dir / (self.identifier + ".preview.json")
        before = target.read_bytes()
        for raw in (
            b'{"position":0,"position":1}',
            b'{"position":0,}',
            b'{"position":NaN}',
            b"\xff",
        ):
            with self.assertRaises(ValueError):
                decode_input(raw)
        with self.assertRaisesRegex(ValueError, "line 1, column"):
            decode_input(b'{"position":0,}')
        with self.assertRaisesRegex(
            ValueError, "use p/list/table/agenda/tasks/weather/news"
        ):
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": ["must-do", [["text", "Wrong tag"]]]},
            )
        self.assertEqual(target.read_bytes(), before)

    def test_completed_cleanup_cannot_reinitialize_or_replay(self):
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": ["must-do", [["tasks", [["open", "Ranking", ""]]]]],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        result = act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertEqual(result["url"], "/d/2026-10-11/gm")
        self.assertEqual(result["reply_context"]["language"], "en")
        self.assertEqual(result["reply_context"]["tone"], "warm and helpful")
        self.assertNotIn("user_name", result["reply_context"])
        self.chamber.idle()
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")
        self.assertFalse(
            (self.app.job_dir / (self.identifier + ".preview.json")).exists()
        )
        before = {path: path.read_bytes() for path in (self.root / "daily").iterdir()}
        for action in ("prepare", "init", "finish"):
            with self.assertRaisesRegex(ValueError, "complete; stop"):
                act(self.root, self.identifier, "ses_fixture", action, {})
        self.assertEqual(
            before,
            {path: path.read_bytes() for path in (self.root / "daily").iterdir()},
        )

    def test_verified_link_uses_job_date_and_edition_not_profile_domains(self):
        self.job["language"] = "zh-CN"
        self.app.jobs["2026-10-11.gm"] = self.job
        self.app.save_jobs()
        initialize(self.root, self.job)
        (self.root / "profile.md").write_text(
            (self.root / "profile.md").read_text() + "website: https://wrong.example\n"
        )
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": [
                    "must-do",
                    [["tasks", [["open", "Ranking", ""]]]],
                    "",
                    "Project steps",
                ],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        result = act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertEqual(result["url"], "/d/2026-10-11/gm")
        self.assertEqual(result["reply_context"]["language"], "zh-CN")
        self.chamber.idle()
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")
        from goodmorning.web import language, ui_json

        token = language.CURRENT.set("zh-CN")
        try:
            self.assertIn(
                "Ranking",
                json.dumps(ui_json.edition_json(self.app, "2026-10-11", "gm")),
            )
        finally:
            language.CURRENT.reset(token)

    def test_authorized_images_only_after_news_is_published(self):
        context = json.loads(context_path(self.root, self.identifier).read_text())
        context["integration_policy"] = {
            "publisher_images": True,
            "calendar_sync": False,
        }
        context_path(self.root, self.identifier).write_text(json.dumps(context))
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s look.",
                "plan": [["news", "News — 2026-10-10"]],
            },
        )
        section = [
            "news",
            [
                [
                    "news",
                    "World",
                    [
                        [
                            "Headline",
                            "Sourced news.",
                            [["Publisher", "https://example.org/story"]],
                        ]
                    ],
                ]
            ],
        ]

        def cache(*args):
            checkpoint = load(self.app.job_dir / (self.identifier + ".preview.json"))
            self.assertEqual(checkpoint["outcomes"], ["ready"])
            self.assertFalse((self.root / "daily/2026-10-11.gm.json").exists())
            return {args[0][0]: {"status": "unavailable"}}

        with patch(
            "goodmorning.briefings.briefing_images.cache_previews", side_effect=cache
        ) as fetch:
            result = act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": section},
            )
            self.assertEqual(result["images"]["unavailable"], 1)
            self.assertEqual(result["next"]["action"], "finish")
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": section},
            )
            fetch.assert_called_once()

    def read_news(self, counts, shown=()):
        """The news read as the job receives it, after the previous morning's links are removed."""
        from goodmorning.briefings.briefing_job import fresh_news

        story = lambda section, n: {
            "title": f"{section} story {n}",
            "links": [
                {"source": "Publisher", "url": f"https://example.org/{section}/{n}"}
            ],
        }
        sections = {
            section: {
                "selected": [story(section, n) for n in range(count)],
                "more": [story(section, 9)],
            }
            for section, count in counts.items()
        }
        if shown:
            (self.root / "daily/2026-10-10.gm.json").write_text(
                json.dumps(
                    {
                        "v": 2,
                        "greeting": "Morning.",
                        "opening": "Earlier.",
                        "lang": "en",
                        "sections": [
                            [
                                "news",
                                [
                                    [
                                        "news",
                                        "World",
                                        [
                                            [
                                                "Seen",
                                                "Shown yesterday.",
                                                [["Publisher", url] for url in shown],
                                            ]
                                        ],
                                    ]
                                ],
                                "",
                                "News — as of 07:00",
                            ]
                        ],
                    }
                )
            )
        results = [{"command": "news", "exit": 0, "output": {"sections": sections}}]
        fresh_news(
            self.root,
            self.identifier,
            self.job,
            json.loads(context_path(self.root, self.identifier).read_text()),
            results,
        )
        return sections

    def test_news_leaves_out_stories_the_previous_morning_showed(self):
        sections = self.read_news(
            {"ai": 1, "major": 1, "national": 1},
            shown=("https://example.org/major/0", "https://example.org/ai/9"),
        )
        self.assertEqual(sections["major"]["selected"], [])
        self.assertEqual(sections["ai"]["more"], [])
        self.assertEqual(len(sections["national"]["selected"]), 1)
        self.assertEqual(
            json.loads(
                (self.app.job_dir / (self.identifier + ".news.json")).read_text()
            ),
            ["GB", "ai"],
        )

    def test_news_second_country_uses_sections_national_and_exclude_file(self):
        (self.root / "daily/2026-10-10.gm.json").write_text(
            json.dumps(
                {
                    "v": 2,
                    "greeting": "Morning.",
                    "opening": "Earlier.",
                    "lang": "en",
                    "sections": [
                        [
                            "news",
                            [
                                [
                                    "news",
                                    "World",
                                    [
                                        [
                                            "Seen",
                                            "Shown yesterday.",
                                            [
                                                [
                                                    "Publisher",
                                                    "https://example.org/seen?utm_source=rss",
                                                ]
                                            ],
                                        ]
                                    ],
                                ]
                            ],
                            "",
                            "News — as of 07:00",
                        ]
                    ],
                }
            )
        )
        context = json.loads(context_path(self.root, self.identifier).read_text())
        context["news"]["countries"] = ["GB", "US"]
        action = next_step(
            self.root,
            self.identifier,
            "ses_fixture",
            context,
            {"plan": [["news", "News — as of 07:30"]], "outcomes": []},
        )
        self.assertEqual(len(action["read"]), 2)
        self.assertNotIn("--sections national", action["read"][0])
        self.assertIn("--sections national", action["read"][1])
        self.assertIn("--exclude-urls-file", action["read"][0])
        self.assertIn("--exclude-urls-file", action["read"][1])
        exclude_file = context_path(self.root, self.identifier).with_name(
            self.identifier + ".exclude_urls.txt"
        )
        self.assertEqual(
            exclude_file.read_text(encoding="utf-8").strip(),
            "https://example.org/seen",
        )

    def test_fresh_news_backfills_selected_from_eligible_more(self):
        from goodmorning.briefings.briefing_job import fresh_news

        (self.root / "daily/2026-10-10.gm.json").write_text(
            json.dumps(
                {
                    "v": 2,
                    "greeting": "Morning.",
                    "opening": "Earlier.",
                    "lang": "en",
                    "sections": [
                        [
                            "news",
                            [
                                [
                                    "news",
                                    "World",
                                    [
                                        [
                                            "Seen",
                                            "Shown yesterday.",
                                            [
                                                [
                                                    "Publisher",
                                                    "https://example.org/major/0",
                                                ]
                                            ],
                                        ]
                                    ],
                                ]
                            ],
                            "",
                            "News — as of 07:00",
                        ]
                    ],
                }
            )
        )
        sections = {
            "major": {
                "selected": [
                    {
                        "title": "Seen story",
                        "eligible": True,
                        "links": [
                            {"source": "P", "url": "https://example.org/major/0"}
                        ],
                    }
                ],
                "more": [
                    {
                        "title": "Ineligible opinion",
                        "eligible": False,
                        "links": [
                            {"source": "P", "url": "https://example.org/major/op"}
                        ],
                    },
                    {
                        "title": "Backfill 1",
                        "eligible": True,
                        "links": [
                            {"source": "P", "url": "https://example.org/major/1"}
                        ],
                    },
                ],
            }
        }
        results = [{"command": "news", "exit": 0, "output": {"sections": sections}}]
        fresh_news(
            self.root,
            self.identifier,
            self.job,
            json.loads(context_path(self.root, self.identifier).read_text()),
            results,
        )
        self.assertEqual(
            [s["title"] for s in sections["major"]["selected"]], ["Backfill 1"]
        )
        self.assertEqual(
            [s["title"] for s in sections["major"]["more"]], ["Ineligible opinion"]
        )

    def test_news_must_cover_every_category_its_read_filled(self):
        self.read_news({"ai": 1, "major": 2, "national": 1})
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s look.",
                "plan": [["news", "News — 2026-10-10"]],
            },
        )
        story = lambda name: [
            name + " headline",
            "Sourced summary.",
            [["Publisher", "https://example.org/" + name]],
        ]
        ai_only = {"position": 0, "section": ["news", [["news", "AI", [story("ai")]]]]}
        with self.assertRaisesRegex(ValueError, "World, National GB"):
            act(self.root, self.identifier, "ses_fixture", "publish", ai_only)
        self.assertEqual(
            load(self.app.job_dir / (self.identifier + ".preview.json"))["outcomes"], []
        )
        complete = {
            "position": 0,
            "section": [
                "news",
                [
                    ["news", "AI", [story("ai")]],
                    ["news", "World", [story("world")]],
                    ["news", "UK", [story("uk")], "GB"],
                ],
            ],
        }
        self.assertEqual(
            act(self.root, self.identifier, "ses_fixture", "publish", complete)["next"][
                "action"
            ],
            "finish",
        )

    def test_news_without_read_material_is_not_held_to_coverage(self):
        self.read_news({"ai": 1, "major": 0, "national": 0})
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s look.",
                "plan": [["news", "News — 2026-10-10"]],
            },
        )
        section = [
            "news",
            [
                [
                    "news",
                    "AI",
                    [
                        [
                            "Headline",
                            "Sourced summary.",
                            [["Publisher", "https://example.org/a"]],
                        ]
                    ],
                ]
            ],
        ]
        self.assertEqual(
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": section},
            )["next"]["action"],
            "finish",
        )
        # An omitted title would render as yesterday's date, so the plan's title is saved with the section.
        self.assertEqual(
            load(self.app.job_dir / (self.identifier + ".preview.json"))["document"][
                "sections"
            ][0][2:],
            ["", "News — 2026-10-10"],
        )
        self.assertTrue(
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": section},
            )["reused"]
        )

    def test_news_read_lists_every_section_at_once(self):
        result = act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {"greeting": "Morning.", "opening": "Let’s look."},
        )
        result = act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {"position": 0, "section": ["weather", [["p", "Weather unavailable."]]]},
        )
        reads = result["next"]["read"]
        self.assertTrue(any("--view sections" in read for read in reads), reads)
        self.assertFalse(any("--view candidates" in read for read in reads), reads)

    def test_disabled_image_policy_makes_no_fetch(self):
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s look.",
                "plan": [["news", "News — 2026-10-10"]],
            },
        )
        with patch(
            "goodmorning.briefings.briefing_images.cache_previews",
            side_effect=AssertionError("No consent"),
        ):
            result = act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {
                    "position": 0,
                    "section": [
                        "news",
                        [
                            [
                                "news",
                                "World",
                                [
                                    [
                                        "Headline",
                                        "Sourced news.",
                                        [["Publisher", "https://example.org/story"]],
                                    ]
                                ],
                            ]
                        ],
                    ],
                },
            )
            self.assertTrue(result["images"]["disabled"])
            self.assertEqual(result["images"]["unavailable"], 1)
            self.assertEqual(result["images"]["cached"], 0)

    def test_image_cache_errors_do_not_undo_published_news_or_trigger_republication(
        self,
    ):
        import sqlite3

        context = json.loads(context_path(self.root, self.identifier).read_text())
        context["integration_policy"] = {"publisher_images": True}
        context_path(self.root, self.identifier).write_text(json.dumps(context))
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s look.",
                "plan": [["news", "News — 2026-10-10"]],
            },
        )
        payload = {
            "position": 0,
            "section": [
                "news",
                [
                    [
                        "news",
                        "World",
                        [
                            [
                                "Headline",
                                "Sourced news.",
                                [["Publisher", "https://example.org/story"]],
                            ]
                        ],
                    ]
                ],
            ],
        }
        with patch(
            "goodmorning.briefings.briefing_images.cache_previews",
            side_effect=sqlite3.OperationalError("Synthetic cache failure"),
        ) as fetch:
            result = act(self.root, self.identifier, "ses_fixture", "publish", payload)
            self.assertTrue(result["images"]["unavailable"])
            self.assertEqual(result["next"]["action"], "finish")
            self.assertEqual(
                load(self.app.job_dir / (self.identifier + ".preview.json"))[
                    "outcomes"
                ],
                ["ready"],
            )
            self.assertTrue(
                act(self.root, self.identifier, "ses_fixture", "publish", payload)[
                    "reused"
                ]
            )
            fetch.assert_called_once()

    def test_section_only_publication_idempotence_and_automatic_daily_sync(self):
        self.init()
        section = [
            "must-do",
            [["tasks", [["open", "Compute the ranking", "Due today."]]]],
            "Start with the deadline.",
        ]
        payload = {"position": 0, "section": section}
        act(self.root, self.identifier, "ses_fixture", "publish", payload)
        self.assertTrue(
            act(self.root, self.identifier, "ses_fixture", "publish", payload)["reused"]
        )
        bad = deepcopy(payload)
        bad["section"][2] = "Changed"
        with self.assertRaises(ValueError):
            act(self.root, self.identifier, "ses_fixture", "publish", bad)
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        self.assertTrue(
            act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})[
                "reused"
            ]
        )
        self.assertFalse((self.root / "daily/2026-10-11.md").exists())
        receipt = act(
            self.root,
            self.identifier,
            "ses_fixture",
            "finish",
            {},
        )
        self.assertTrue(receipt["saved"])
        self.assertFalse(
            (self.app.job_dir / (self.identifier + ".draft.json")).exists()
        )
        text = (self.root / "daily/2026-10-11.md").read_text()
        self.assertIn("- [ ] Compute the ranking", text)
        self.assertIn("- gm: yes (session ses_fixture)", text)
        self.assertEqual(len(inspect(text, "2026-10-11")[2]), 1)

    def test_cannot_save_partial_preview_or_skip_unavailable_required_material(self):
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Let’s look.",
                "plan": [["weather", "Weather"]],
            },
        )
        with self.assertRaises(ValueError):
            act(self.root, self.identifier, "ses_fixture", "skip", {"position": 0})
        with self.assertRaises(ValueError):
            act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertFalse((self.root / "daily/2026-10-11.gm.json").exists())

    def test_gn_preflight_marks_only_exact_user_selected_tasks(self):
        (self.root / "daily/2026-10-11.md").write_text(
            "# 2026-10-11\n\n## must-do\n- [ ] Ranking\n- [ ] Travel plan\n"
        )
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        self.assertTrue(context["awaiting"])
        task = context["daily"]["tasks"][0]["id"]
        with self.assertRaises(ValueError):
            answer(
                self.root,
                self.job,
                {"completed": ["none", task], "details": "No other updates"},
            )
        with self.assertRaises(ValueError):
            answer(
                self.root,
                self.job,
                {"completed": ["foreign"], "details": "No other updates"},
            )
        payload = {"completed": [task], "details": "Travel planning is partial."}
        result = answer(self.root, self.job, payload)
        self.assertFalse(result["awaiting"])
        self.assertEqual(answer(self.root, self.job, payload), result)
        text = (self.root / "daily/2026-10-11.md").read_text()
        self.assertIn("- [x] Ranking", text)
        self.assertIn("- [ ] Travel plan", text)
        self.assertEqual(text.count("Travel planning is partial."), 1)
        self.assertFalse((self.root / "daily/2026-10-11.gn.json").exists())

    def test_morning_dispatches_without_archive_gap_confirmation(self):
        self.app.jobs = {}
        self.app.save_jobs()
        gap = self.root / "daily/2026-10-10.md"
        gap.write_text("# 2026-10-10\n- gn: yes (session ses_old)\n")
        result = self.app.start("2026-10-11", "gm")
        self.assertTrue(self.chamber.sent.wait(2))
        self.assertEqual(
            sum(action == "session.create" for action, _ in self.chamber.calls), 1
        )
        context = json.loads(context_path(self.root, result["job"]).read_text())
        self.assertFalse(context["awaiting"])
        self.assertIsNone(context["form"])
        self.assertEqual(
            (context["missed_total"], context["past_missing_choice"]),
            (0, "continue_today"),
        )
        self.assertFalse((self.root / "daily/2026-10-10.gm.json").exists())
        self.assertEqual(gap.read_text(), "# 2026-10-10\n- gn: yes (session ses_old)\n")

    def test_feedback_retry_recovers_atomic_amendment_without_double_recording(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text("# 2026-10-11\n\n## must-do\n- [ ] Ranking\n")
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        payload = {
            "completed": [context["daily"]["tasks"][0]["id"]],
            "details": "No other updates",
        }

        def interrupted(*args, **kwargs):
            result = daily_amend(*args, **kwargs)
            if not kwargs.get("dry_run"):
                raise OSError("Synthetic interrupted receipt")
            return result

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=interrupted,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.job, payload)
        self.assertIn("- [x] Ranking", path.read_text())
        self.assertTrue(
            json.loads(context_path(self.root, self.identifier).read_text())["awaiting"]
        )
        result = answer(self.root, self.job, payload)
        self.assertFalse(result["awaiting"])
        self.assertEqual(path.read_text().count("Completed: Ranking"), 1)

    def test_feedback_conflict_preserves_changed_plan_and_blocks_dispatch(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text("# 2026-10-11\n\n## must-do\n- [ ] Ranking\n")
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        changed = path.read_text() + "- [ ] New user task\n"
        path.write_text(changed)
        payload = {
            "completed": [context["daily"]["tasks"][0]["id"]],
            "details": "No other updates",
        }
        with self.assertRaisesRegex(ValueError, "daily plan changed"):
            answer(self.root, self.job, payload)
        self.assertEqual(path.read_text(), changed)
        self.assertEqual(self.chamber.calls, [])

    def test_finished_plan_preserves_prior_completion_and_unrelated_tasks(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text(
            "# 2026-10-11\n\n## must-do\n- [x] Prior task\n- [ ] Unrelated task\n"
        )
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": [
                    "must-do",
                    [["tasks", [["open", "Prior task", ""], ["open", "New task", ""]]]],
                ],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertIn("- [x] Prior task", path.read_text())
        self.assertIn("- [ ] Unrelated task", path.read_text())
        self.assertIn("- [ ] New task", path.read_text())
        self.assertEqual(len(inspect(path.read_text(), "2026-10-11")[2]), 3)

    def test_browser_waits_for_gn_feedback_before_creating_session(self):
        self.app.jobs = {}
        self.app.save_jobs()
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            result = self.app.start("2026-10-11", "gn")
        self.assertEqual(self.app.status(result["job"])["state"], "waiting")
        self.assertEqual(self.chamber.calls, [])
        self.app.reply(
            result["job"],
            "form",
            "preflight_" + result["job"],
            {"answer": {"details": "No updates today"}},
        )
        self.assertTrue(self.chamber.sent.wait(2))
        self.assertEqual(sum(a == "session.create" for a, _ in self.chamber.calls), 1)

    def test_original_generation_timestamp_survives_delay_and_regeneration(self):
        self.job["generation_started_at"] = datetime(
            2026, 10, 11, 1, 59, tzinfo=UTC
        ).timestamp()
        self.app.save_jobs()
        self.save_original()
        identifier, _ = self.regenerate()
        self.assertEqual(
            self.app.job(identifier)["generation_started_at"],
            self.job["generation_started_at"],
        )

    def test_legacy_dispatch_time_is_not_guessed_as_the_original_request_trigger(self):
        self.job["created"] = datetime(2026, 10, 11, 1, 59, tzinfo=UTC).timestamp()
        self.app.save_jobs()
        self.save_original()
        identifier, _ = self.regenerate()
        self.assertIsNone(self.app.job(identifier)["generation_started_at"])

    def test_new_job_uses_the_original_request_timestamp_instead_of_dispatch_clock(
        self,
    ):
        self.app.jobs = {}
        self.app.save_jobs()
        started = datetime(2026, 10, 11, 1, 59, tzinfo=UTC).timestamp()
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            result = self.app.start("2026-10-11", "gm", requested_at=started)
        self.assertEqual(self.app.job(result["job"])["generation_started_at"], started)

    def test_modern_saved_snapshot_without_run_marker_is_not_ready(self):
        self.init()
        section = ["must-do", [["tasks", [["open", "Ranking", ""]]]]]
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {"position": 0, "section": section},
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        checkpoint = load(self.app.job_dir / (self.identifier + ".preview.json"))
        (self.root / "daily/2026-10-11.gm.json").write_text(
            json.dumps(checkpoint["document"])
        )
        self.chamber.idle()
        self.assertEqual(self.app.status(self.identifier)["state"], "stopped")
        self.assertEqual(self.app.start("2026-10-11", "gm"), {"job": self.identifier})
        # The authentic same job can finish its interrupted matching save without --force.
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")

    def test_invalid_content_is_rejected_before_immutable_publication(self):
        with self.assertRaisesRegex(ValueError, "boilerplate"):
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "init",
                {
                    "greeting": "Morning.",
                    "opening": "Weather retrieval returned no warnings.",
                },
            )
        self.init()
        target = self.app.job_dir / (self.identifier + ".preview.json")
        before = target.read_bytes()
        for status, detail in (
            ("open", "Weather retrieval returned no warnings."),
            ("done", "Claimed completion."),
        ):
            with self.assertRaises(ValueError):
                act(
                    self.root,
                    self.identifier,
                    "ses_fixture",
                    "publish",
                    {
                        "position": 0,
                        "section": [
                            "must-do",
                            [["tasks", [[status, "Ranking", detail]]]],
                        ],
                    },
                )
            self.assertEqual(target.read_bytes(), before)
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": [
                    "must-do",
                    [["tasks", [["open", "Ranking", "Due tomorrow."]]]],
                ],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        self.assertTrue(
            act(self.root, self.identifier, "ses_fixture", "finish", {})["saved"]
        )

    def test_interrupted_final_save_repairs_only_matching_index(self):
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": ["must-do", [["tasks", [["open", "Ranking", ""]]]]],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        with (
            patch.object(
                state, "save_state", side_effect=OSError("Synthetic index interruption")
            ),
            self.assertRaisesRegex(ValueError, "state_unavailable"),
        ):
            act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.chamber.idle()
        self.assertEqual(self.app.status(self.identifier)["state"], "stopped")
        from goodmorning.web import ui_json

        edition = ui_json.edition_json(self.app, "2026-10-11", "gm")
        self.assertTrue(edition["missing"])
        self.assertEqual(edition["job"], self.identifier)
        before = {p: p.read_bytes() for p in (self.root / "daily").iterdir()}
        self.assertTrue(
            act(self.root, self.identifier, "ses_fixture", "finish", {})["saved"]
        )
        self.assertEqual(
            before, {p: p.read_bytes() for p in (self.root / "daily").iterdir()}
        )
        self.assertTrue((self.root / "state.json").exists())
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")

    def test_explicit_recovery_reopens_legacy_stopped_preflight_without_archive_question(
        self,
    ):
        (self.root / "daily/2026-10-10.md").write_text(
            "# 2026-10-10\n- gn: yes (session ses_old)\n"
        )
        identifier = self.identifier
        job = {
            "id": identifier,
            "date": "2026-10-11",
            "kind": "gn",
            "state": "preflight",
        }
        self.app.jobs = {"2026-10-11.gn": job}
        self.app.save_jobs()
        context = initialize(self.root, job)
        context["form"]["fields"].insert(
            0,
            {
                "key": "continue",
                "title": "Past missing editions",
                "type": "string",
                "required": True,
                "options": [
                    {"value": "today", "label": "Continue today"},
                    {"value": "stop", "label": "Stop for now"},
                ],
            },
        )
        context_path(self.root, identifier).write_text(json.dumps(context))
        self.app.reply(
            identifier,
            "form",
            "preflight_" + identifier,
            {"answer": {"continue": "stop", "details": "No updates today"}},
        )
        self.assertEqual(self.app.status(identifier)["state"], "stopped")
        body = {"id": "b" * 32}
        self.app.recover(identifier, body)
        current = self.app.status(identifier)
        self.assertEqual(current["state"], "waiting")
        self.assertNotEqual(current["forms"][0]["id"], "preflight_" + identifier)
        self.assertNotIn("continue", {f["key"] for f in current["forms"][0]["fields"]})
        self.app.recover(identifier, body)
        self.assertEqual(self.app.status(identifier), current)
        self.assertEqual(self.chamber.calls, [])

    def test_feedback_refresh_requires_new_confirmation_and_preserves_changed_plan(
        self,
    ):
        self.app.jobs = {}
        self.app.save_jobs()
        path = self.root / "daily/2026-10-11.md"
        path.write_text("# 2026-10-11\n\n## must-do\n- [ ] Ranking\n")
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            identifier = self.app.start("2026-10-11", "gn")["job"]
        old = self.app.status(identifier)["forms"][0]["id"]
        changed = path.read_text() + "- [ ] New user task\n"
        path.write_text(changed)
        self.app.recover(identifier, {"id": "b" * 32})
        form = self.app.status(identifier)["forms"][0]
        self.assertIn("New user task", str(form))
        self.assertEqual(path.read_text(), changed)
        with self.assertRaises(ValueError):
            self.app.reply(
                identifier,
                "form",
                old,
                {"answer": {"completed": ["none"], "details": "No other updates"}},
            )
        self.assertEqual(self.chamber.calls, [])
        self.app.reply(
            identifier,
            "form",
            form["id"],
            {"answer": {"completed": ["none"], "details": "No other updates"}},
        )
        self.assertTrue(self.chamber.sent.wait(2))

    def test_recovery_continues_only_a_known_idle_session_once(self):
        self.chamber.forms = []
        for job_state in ("uncertain", "starting"):
            self.job["state"] = job_state
            self.app.save_jobs()
            with self.assertRaises(ValueError):
                self.app.recover(self.identifier, {"id": "b" * 32})
        self.job["state"] = "running"
        self.app.save_jobs()
        self.chamber.forms = []
        self.chamber.permissions = []
        with self.assertRaises(ValueError):
            self.app.recover(self.identifier, {"id": "b" * 32})
        self.chamber.busy = False
        self.app.recover(self.identifier, {"id": "b" * 32})
        self.assertTrue(self.chamber.sent.wait(2))
        self.app.recover(self.identifier, {"id": "b" * 32})
        self.assertEqual(sum(a == "session.send" for a, _ in self.chamber.calls), 1)
        self.assertEqual(sum(a == "session.create" for a, _ in self.chamber.calls), 0)

    def test_night_recipe_reads_only_tomorrow(self):
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        recipe = next_step(
            self.root,
            self.identifier,
            "ses_fixture",
            context,
            {
                "outcomes": [1, 1],
                "plan": [
                    ["today", "Today"],
                    ["still-open", "Still open"],
                    ["tomorrow", "Tomorrow"],
                ],
            },
        )
        self.assertIn("--from 2026-10-12 --days 1", recipe["read"][0])
        self.assertIn("[date,status,title,detail]", recipe["instruction"])

    def test_night_default_project_priorities_save_without_rescheduling_or_completion(
        self,
    ):
        path = self.root / "daily/2026-10-11.md"
        path.write_text(
            "# 2026-10-11\n\n## must-do\n- [x] Confirmed completion\n- [ ] Project A: prepare update\n"
        )
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        initialize(self.root, self.job)
        answer(
            self.root,
            self.job,
            {"completed": ["none"], "details": "The project update remains open."},
        )
        before = [
            {key: value for key, value in task.items() if key != "line"}
            for task in inspect(path.read_text(), "2026-10-11")[2]
        ]
        result = act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {"greeting": "Evening.", "opening": "Review the confirmed work."},
        )
        self.assertEqual(result["next"]["section"], ["today", "Today"])
        sections = [
            ["today", [["p", "The confirmed completion is saved."]]],
            None,
            [
                "tomorrow",
                [["p", "No date has been agreed for the remaining project work."]],
            ],
            [
                "must-do",
                [
                    [
                        "tasks",
                        [
                            [
                                "open",
                                "Project A: prepare update",
                                "Necessary next action; no date assigned.",
                            ]
                        ],
                    ]
                ],
            ],
            [
                "nice-to-do",
                [
                    [
                        "tasks",
                        [
                            [
                                "open",
                                "Project A: tidy notes",
                                "Optional improvement; no date assigned.",
                            ]
                        ],
                    ]
                ],
            ],
            None,
        ]
        for position, section in enumerate(sections):
            payload = {
                "position": position,
                **({"section": section} if section else {}),
            }
            result = act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish" if section else "skip",
                payload,
            )
        self.assertEqual(result["next"]["action"], "finish")
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        document = json.loads((self.root / "daily/2026-10-11.gn.json").read_text())
        self.assertEqual(
            [section[0] for section in document["sections"]],
            ["today", "tomorrow", "must-do", "nice-to-do"],
        )
        self.assertEqual(
            [
                {key: value for key, value in task.items() if key != "line"}
                for task in inspect(path.read_text(), "2026-10-11")[2]
            ],
            before,
        )
        self.assertFalse((self.root / "daily/2026-10-12.md").exists())

    def test_night_empty_project_priority_sections_are_skippable(self):
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        initialize(self.root, self.job)
        answer(self.root, self.job, {"details": "No project work to report."})
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {"greeting": "Evening.", "opening": "A quiet review."},
        )
        for position, tag in enumerate(
            ("today", "still-open", "tomorrow", "must-do", "nice-to-do", "notes")
        ):
            if tag in ("today", "tomorrow"):
                act(
                    self.root,
                    self.identifier,
                    "ses_fixture",
                    "publish",
                    {
                        "position": position,
                        "section": [
                            tag,
                            [["p", "Only confirmed records are included."]],
                        ],
                    },
                )
            else:
                act(
                    self.root,
                    self.identifier,
                    "ses_fixture",
                    "skip",
                    {"position": position},
                )
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        document = json.loads((self.root / "daily/2026-10-11.gn.json").read_text())
        self.assertEqual(
            [section[0] for section in document["sections"]], ["today", "tomorrow"]
        )

    def test_schedule_recipe_includes_untimed_work_without_a_calendar(self):
        context = json.loads(context_path(self.root, self.identifier).read_text())
        context["paths"]["calendar_db"] = None
        recipe = next_step(
            self.root,
            self.identifier,
            "ses_fixture",
            context,
            {"outcomes": [], "plan": [["schedule", "Schedule"]]},
        )
        self.assertEqual(recipe["read"], [])

    def test_flexible_today_tasks_sync_once_and_keep_priority_and_completion(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text(
            "# 2026-10-11\n\n## must-do\n- [x] Prior task\n- [ ] Unrelated task\n"
        )
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Plan carefully.",
                "plan": [["schedule", "Schedule"], ["must-do", "Project steps"]],
            },
        )
        section = [
            "schedule",
            [
                [
                    "flexible",
                    [
                        ["2026-10-11", "open", "Prior task", ""],
                        ["2026-10-11", "partial", "Untimed work", "Still open."],
                        ["2026-10-11", "open", "Important task", ""],
                        ["2026-10-12", "open", "Future work", ""],
                        ["", "open", "Undated work", ""],
                    ],
                ]
            ],
        ]
        bad = deepcopy(section)
        bad[1][0][1][1][1] = "done"
        with self.assertRaisesRegex(ValueError, "planned_task_completion"):
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {"position": 0, "section": bad},
            )
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {"position": 0, "section": section},
        )
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 1,
                "section": [
                    "must-do",
                    [["tasks", [["open", "Project: compare validation settings", ""]]]],
                ],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        text = path.read_text()
        tasks = inspect(text, "2026-10-11")[2]
        self.assertIn("- [x] Prior task", text)
        self.assertEqual(len(tasks), 5)
        self.assertEqual(
            next(t for t in tasks if t["text"] == "Important task")["section"],
            "flexible",
        )
        self.assertEqual(
            next(
                t for t in tasks if t["text"] == "Project: compare validation settings"
            )["section"],
            "must-do",
        )
        self.assertEqual(
            next(t for t in tasks if t["text"] == "Untimed work")["section"], "flexible"
        )
        self.assertFalse(next(t for t in tasks if t["text"] == "Untimed work")["done"])
        self.assertNotIn("Future work", text)
        self.assertNotIn("Undated work", text)

    def test_night_flexible_work_does_not_create_or_complete_daily_tasks(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text("# 2026-10-11\n\n## flexible\n- [ ] Untimed work\n")
        self.assertTrue(state.parse_daily(str(path))["sections"]["tasks"])
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        self.assertEqual(context["daily"]["tasks"][0]["section"], "flexible")
        self.assertIn("Untimed work", str(context["form"]))
        answer(
            self.root, self.job, {"completed": ["none"], "details": "No other updates"}
        )
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Evening.",
                "opening": "Plan carefully.",
                "plan": [["tomorrow", "Tomorrow"]],
            },
        )
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": [
                    "tomorrow",
                    [
                        [
                            "flexible",
                            [["2026-10-12", "open", "Tomorrow task", "No fixed time."]],
                        ]
                    ],
                ],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertIn("- [ ] Untimed work", path.read_text())
        self.assertNotIn("Tomorrow task", path.read_text())
        self.assertFalse((self.root / "daily/2026-10-12.md").exists())

    def test_duplicate_project_card_cannot_change_the_published_schedule(self):
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Current plan.",
                "plan": [["schedule", "Schedule"], ["must-do", "Project steps"]],
            },
        )
        schedule = [
            "schedule",
            [
                [
                    "flexible",
                    [
                        [
                            "2026-10-11",
                            "open",
                            "Project: prepare review",
                            "Agreed today.",
                        ]
                    ],
                ]
            ],
        ]
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {"position": 0, "section": schedule},
        )
        target = self.app.job_dir / (self.identifier + ".preview.json")
        before = target.read_bytes()
        with self.assertRaisesRegex(ValueError, "duplicate task card"):
            act(
                self.root,
                self.identifier,
                "ses_fixture",
                "publish",
                {
                    "position": 1,
                    "section": [
                        "must-do",
                        [
                            [
                                "tasks",
                                [
                                    [
                                        "open",
                                        "Project: prepare review",
                                        "Repeated project action.",
                                    ]
                                ],
                            ]
                        ],
                    ],
                },
            )
        self.assertEqual(target.read_bytes(), before)
        self.assertEqual(list((self.root / "daily").iterdir()), [])
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 1,
                "section": [
                    "must-do",
                    [
                        [
                            "tasks",
                            [
                                [
                                    "open",
                                    "Project: compare validation settings",
                                    "Sustained progress.",
                                ]
                            ],
                        ]
                    ],
                ],
            },
        )
        self.assertTrue(
            act(self.root, self.identifier, "ses_fixture", "finish", {})["saved"]
        )
        saved = json.loads((self.root / "daily/2026-10-11.gm.json").read_text())
        self.assertEqual(saved["sections"][0], schedule)
        tasks = inspect((self.root / "daily/2026-10-11.md").read_text(), "2026-10-11")[
            2
        ]
        self.assertEqual(len(tasks), 2)

    def test_status_names_edition_saved_outside_its_job(self):
        self.save_original()
        source = self.root / "daily/2026-10-11.gm.json"
        saved = source.read_bytes()
        path = self.root / "daily/2026-10-11.md"
        path.write_text(path.read_text().replace("ses_fixture", "ses_other"))
        state.save_state(
            str(self.root),
            state.rebuild_index(
                str(self.root), state.load_state(str(self.root)), "2026-10-11"
            ),
        )
        foreign = self.app.status(self.identifier)
        self.assertEqual((foreign["state"], foreign["progress"]), ("stopped", 95))
        self.assertEqual(source.read_bytes(), saved)
        source.write_text("{broken")
        invalid = self.app.status(self.identifier)
        self.assertEqual((invalid["state"], invalid["progress"]), ("stopped", 95))
        self.assertNotEqual(invalid["label"], foreign["label"])

    def save_original(self):
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": ["must-do", [["tasks", [["open", "Ranking", ""]]]]],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.chamber.idle()
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")

    def test_ready_at_verified_save_while_the_session_still_tidies(self):
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": ["must-do", [["tasks", [["open", "Ranking", ""]]]]],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        self.chamber.forms, self.chamber.permissions = [], []
        self.assertEqual(self.app.status(self.identifier)["state"], "running")
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.assertTrue(
            self.chamber.busy
        )  # The memory tidy and link reply are still running.
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")
        self.assertEqual(self.job["state"], "complete")
        steps = [
            json.loads(line)["step"]
            for line in timings_path(self.root, self.identifier)
            .read_text()
            .splitlines()
        ]
        self.assertEqual(steps[-2:], ["save", "ready"])

    def test_regeneration_during_the_old_tidy_keeps_its_memory_write_revision_checked(
        self,
    ):
        self.init()
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {
                "position": 0,
                "section": ["must-do", [["tasks", [["open", "Ranking", ""]]]]],
            },
        )
        act(self.root, self.identifier, "ses_fixture", "skip", {"position": 1})
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.chamber.forms, self.chamber.permissions = [], []
        tidy_revision = memory.context(self.root)["revision"]
        self.assertEqual(self.app.status(self.identifier)["state"], "ready")
        identifier, _ = self.regenerate()  # The old session is still busy.
        self.assertNotEqual(identifier, self.identifier)
        self.assertEqual(self.app.status(self.identifier)["state"], "stopped")
        memory.change(
            self.root, tidy_revision, note={"life": "You have a dog, Mochi."}
        )  # A chat saves first.
        output = io.StringIO()
        with redirect_stdout(output):
            code = memory.main(
                [
                    "--secretary-dir",
                    str(self.root),
                    "--write",
                    "--expect-revision",
                    str(tidy_revision),
                    "--input-json",
                    json.dumps({"lately": "Night shifts all week."}),
                ]
            )
        self.assertEqual(
            (code, json.loads(output.getvalue())["error"]), (1, "revision_conflict")
        )
        self.assertEqual(
            memory.context(self.root)["note"],
            {"life": "You have a dog, Mochi.", "likes": "", "lately": ""},
        )

    def regenerate(self, request="b" * 32):
        self.chamber.pending = lambda session: (
            self.chamber.forms,
            self.chamber.permissions,
        )
        previous = self.app.jobs["2026-10-11." + self.job["kind"]]["id"]
        body = {
            "date": "2026-10-11",
            "kind": self.job["kind"],
            "id": request,
            "previous": previous,
        }
        # Dispatch synchronously with a distinct engine session, without model calls.
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            result = self.app.regenerate(body)
        job = self.app.jobs["2026-10-11." + self.job["kind"]]
        if job["state"] == "starting":
            control = self.chamber.control

            def create(action, **kwargs):
                if action == "session.create":
                    self.chamber.calls.append((action, kwargs))
                    return {"sessionId": "ses_replacement"}
                return control(action, **kwargs)

            with patch.object(self.chamber, "control", side_effect=create):
                self.app.dispatch(job)
        return result["job"], body

    def test_failed_regeneration_preflight_preserves_owner_and_returns_definite_rejection(
        self,
    ):
        self.save_original()
        original_jobs = (self.app.job_dir / "jobs.json").read_bytes()
        original_source = (self.root / "daily/2026-10-11.gm.json").read_bytes()
        before = sum(action == "session.create" for action, _ in self.chamber.calls)
        with (
            patch(
                "goodmorning.briefings.briefing_preflight.initialize",
                side_effect=OSError("Synthetic private error"),
            ),
            self.assertLogs("goodmorning.web.briefing_server", level="WARNING") as logs,
        ):
            with self.assertRaisesRegex(ValueError, "previous briefing is preserved"):
                self.regenerate()
        self.assertNotIn("private", logs.output[0])
        self.assertEqual((self.app.job_dir / "jobs.json").read_bytes(), original_jobs)
        self.assertEqual(
            (self.root / "daily/2026-10-11.gm.json").read_bytes(), original_source
        )
        self.assertEqual(
            sum(action == "session.create" for action, _ in self.chamber.calls), before
        )

    def test_regeneration_preserves_last_edition_until_save_and_merges_tasks(self):
        self.save_original()
        path = self.root / "daily/2026-10-11.md"
        path.write_text(
            path.read_text().replace("- [ ] Ranking", "- [x] Ranking")
            + "\n## nice-to-do\n- [ ] Unrelated task\n- gn: yes (session ses_night)\n"
        )
        source = self.root / "daily/2026-10-11.gm.json"
        original = source.read_bytes()
        identifier, body = self.regenerate()
        self.assertEqual(source.read_bytes(), original)
        self.assertEqual(
            (self.app.job_dir / (identifier + ".previous.json")).read_bytes(), original
        )
        self.assertEqual(self.app.regenerate(body), {"job": identifier})
        with self.assertRaisesRegex(ValueError, "briefing changed"):
            self.app.regenerate({**body, "id": "c" * 32})
        self.assertEqual(sum(a == "session.create" for a, _ in self.chamber.calls), 1)
        with self.assertRaisesRegex(ValueError, "replaced"):
            act(self.root, self.identifier, "ses_fixture", "init", {})
        self.assertEqual(self.app.status(self.identifier)["state"], "stopped")
        from goodmorning.web import ui_json

        self.assertTrue(
            ui_json.edition_json(self.app, "2026-10-11", "gm")["can_regenerate"]
        )
        act(
            self.root,
            identifier,
            "ses_replacement",
            "init",
            {
                "greeting": "A fresh morning.",
                "opening": "Use the current plan.",
                "plan": [["must-do", "Project steps"]],
            },
        )
        act(
            self.root,
            identifier,
            "ses_replacement",
            "publish",
            {
                "position": 0,
                "section": [
                    "must-do",
                    [["tasks", [["open", "Ranking", ""], ["open", "New task", ""]]]],
                ],
            },
        )
        self.assertEqual(source.read_bytes(), original)
        act(self.root, identifier, "ses_replacement", "finish", {})
        self.assertEqual(self.app.status(identifier)["state"], "ready")
        text = path.read_text()
        for line in (
            "- [x] Ranking",
            "- [ ] Unrelated task",
            "- [ ] New task",
            "- gn: yes (session ses_night)",
            "- gm: yes (session ses_replacement)",
        ):
            self.assertIn(line, text)
        self.assertEqual(text.count("Ranking"), 1)
        self.assertNotEqual(source.read_bytes(), original)

    def test_regeneration_uses_selected_current_actions_without_republishing_daily_history(
        self,
    ):
        self.save_original()
        path = self.root / "daily/2026-10-11.md"
        old = "Project: prepare Tuesday review"
        current = "Project: prepare moved Friday review"
        path.write_text(
            path.read_text()
            + "\n## nice-to-do\n- [ ] "
            + old
            + "\n- [ ] "
            + current
            + "\n- [x] Finished personal task\n"
        )
        before = {
            task["id"]: task for task in inspect(path.read_text(), "2026-10-11")[2]
        }
        identifier, _ = self.regenerate()
        context = act(self.root, identifier, "ses_replacement", "prepare")
        self.assertEqual(
            {task["text"] for task in context["daily"]["tasks"]},
            {"Ranking", old, current, "Finished personal task"},
        )
        act(
            self.root,
            identifier,
            "ses_replacement",
            "init",
            {
                "greeting": "Morning.",
                "opening": "Current commitments and progress.",
                "plan": [
                    ["schedule", "Schedule"],
                    ["must-do", "Project steps"],
                    ["nice-to-do", "Optional project steps"],
                ],
            },
        )
        sections = [
            [
                "schedule",
                [
                    [
                        "flexible",
                        [
                            [
                                "2026-10-11",
                                "open",
                                current,
                                "Preparation agreed for today.",
                            ]
                        ],
                    ]
                ],
            ],
            [
                "must-do",
                [
                    [
                        "tasks",
                        [
                            [
                                "open",
                                "Project: compare validation settings",
                                "Next necessary step.",
                            ]
                        ],
                    ]
                ],
            ],
            [
                "nice-to-do",
                [
                    [
                        "tasks",
                        [
                            [
                                "open",
                                "Project: explore an extra control",
                                "Optional improvement.",
                            ]
                        ],
                    ]
                ],
            ],
        ]
        for position, section in enumerate(sections):
            act(
                self.root,
                identifier,
                "ses_replacement",
                "publish",
                {"position": position, "section": section},
            )
        act(self.root, identifier, "ses_replacement", "finish", {})
        saved = json.loads((self.root / "daily/2026-10-11.gm.json").read_text())
        self.assertEqual(saved["sections"], sections)
        from goodmorning.web import ui_json

        edition = ui_json.edition_json(self.app, "2026-10-11", "gm")
        serialized = json.dumps(edition["sections"])
        self.assertNotIn(old, serialized)
        self.assertEqual(serialized.count(current), 1)
        task_count = sum(
            len(item["items"])
            for sec in edition["sections"]
            for blk in sec["blocks"]
            for item in (blk.get("days") or [blk])
            if "items" in item
        )
        self.assertEqual(task_count, 3)
        after = {
            task["id"]: task for task in inspect(path.read_text(), "2026-10-11")[2]
        }
        for identifier, task in before.items():
            self.assertEqual(
                {
                    key: value
                    for key, value in after[identifier].items()
                    if key != "line"
                },
                {key: value for key, value in task.items() if key != "line"},
            )

    def test_regeneration_reuses_saved_night_feedback_without_reapplying_it(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text("# 2026-10-11\n\n## must-do\n- [ ] Ranking\n- [ ] Travel\n")
        self.job["kind"] = "gn"
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        payload = {
            "completed": [context["daily"]["tasks"][0]["id"]],
            "details": "Travel is partial.",
        }
        answer(self.root, self.job, payload)
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "init",
            {
                "greeting": "Night.",
                "opening": "Rest carefully.",
                "plan": [["today", "Today"]],
            },
        )
        act(
            self.root,
            self.identifier,
            "ses_fixture",
            "publish",
            {"position": 0, "section": ["today", [["p", "Ranking is finished."]]]},
        )
        act(self.root, self.identifier, "ses_fixture", "finish", {})
        self.chamber.idle()
        before = path.read_bytes()
        identifier, _ = self.regenerate()
        context = act(self.root, identifier, "ses_replacement", "prepare")
        self.assertTrue(context["regenerating"])
        self.assertEqual(
            context["feedback"],
            {
                "completed": ["Ranking"],
                "details": "Travel is partial.",
                "saved": True,
                "date": "2026-10-11",
            },
        )
        self.assertEqual(path.read_bytes(), before)
        act(
            self.root,
            identifier,
            "ses_replacement",
            "init",
            {
                "greeting": "Night again.",
                "opening": "Your progress is preserved.",
                "plan": [["today", "Today"]],
            },
        )
        act(
            self.root,
            identifier,
            "ses_replacement",
            "publish",
            {
                "position": 0,
                "section": [
                    "today",
                    [["p", "Ranking is finished; travel remains partial."]],
                ],
            },
        )
        act(self.root, identifier, "ses_replacement", "finish", {})
        self.assertEqual(path.read_text().count("Completed: Ranking"), 1)
        self.assertEqual(path.read_text().count("Travel is partial."), 1)
        self.assertIn("- [x] Ranking", path.read_text())
        self.assertIn("- [ ] Travel", path.read_text())

    def test_regeneration_refuses_busy_pending_uncertain_and_stale_requests(self):
        self.save_original()
        before = {p: p.read_bytes() for p in (self.root / "daily").iterdir()}
        body = {
            "date": "2026-10-11",
            "kind": "gm",
            "id": "b" * 32,
            "previous": self.identifier,
        }
        for job_state, busy, forms in [
            ("starting", False, []),
            ("uncertain", False, []),
            ("running", True, []),
            ("complete", False, [{"id": "frm_pending"}]),
        ]:
            self.job["state"] = job_state
            self.app.save_jobs()
            self.chamber.busy = busy
            self.chamber.forms = forms
            with self.assertRaises(ValueError):
                self.app.regenerate(body)
        self.job["state"] = "complete"
        self.app.save_jobs()
        self.chamber.forms = []
        for changed in ({**body, "date": "2026-10-10"}, {**body, "previous": "c" * 32}):
            with self.assertRaises(ValueError):
                self.app.regenerate(changed)
        self.assertEqual(
            before, {p: p.read_bytes() for p in (self.root / "daily").iterdir()}
        )
        self.assertEqual(sum(a == "session.create" for a, _ in self.chamber.calls), 0)

    def test_regeneration_refuses_changed_snapshot_or_run_without_overwriting(self):
        self.save_original()
        identifier, _ = self.regenerate()
        act(
            self.root,
            identifier,
            "ses_replacement",
            "init",
            {
                "greeting": "Morning again.",
                "opening": "Plan carefully.",
                "plan": [["weather", "Weather"]],
            },
        )
        source = self.root / "daily/2026-10-11.gm.json"
        original = source.read_bytes()
        source.write_bytes(original + b" ")
        with self.assertRaisesRegex(ValueError, "changed after regeneration"):
            act(
                self.root,
                identifier,
                "ses_replacement",
                "publish",
                {
                    "position": 0,
                    "section": [
                        "weather",
                        [["p", "Forecast unavailable; check before travelling."]],
                    ],
                },
            )
        self.assertEqual(source.read_bytes(), original + b" ")
        source.write_bytes(original)
        path = self.root / "daily/2026-10-11.md"
        changed = path.read_text().replace("session ses_fixture", "session ses_foreign")
        path.write_text(changed)
        with self.assertRaisesRegex(ValueError, "changed after regeneration"):
            act(self.root, identifier, "ses_replacement", "prepare")
        self.assertEqual(path.read_text(), changed)

    def test_interrupted_replacement_save_finishes_exact_document_without_force(self):
        self.save_original()
        identifier, _ = self.regenerate()
        act(
            self.root,
            identifier,
            "ses_replacement",
            "init",
            {
                "greeting": "Morning again.",
                "opening": "Plan carefully.",
                "plan": [["weather", "Weather"]],
            },
        )
        act(
            self.root,
            identifier,
            "ses_replacement",
            "publish",
            {
                "position": 0,
                "section": [
                    "weather",
                    [["p", "Forecast unavailable; check before travelling."]],
                ],
            },
        )
        with (
            patch.object(
                state,
                "ensure_daily_line",
                side_effect=OSError("Synthetic marker interruption"),
            ),
            self.assertRaises(ValueError),
        ):
            act(self.root, identifier, "ses_replacement", "finish", {})
        source = self.root / "daily/2026-10-11.gm.json"
        saved = source.read_bytes()
        self.assertIn("ses_fixture", (self.root / "daily/2026-10-11.md").read_text())
        self.assertTrue(
            act(self.root, identifier, "ses_replacement", "finish", {})["saved"]
        )
        self.assertEqual(source.read_bytes(), saved)
        self.assertEqual(self.app.status(identifier)["state"], "ready")

    def test_stopped_partial_preview_can_start_fresh_without_deleting_it(self):
        self.init()
        target = self.app.job_dir / (self.identifier + ".preview.json")
        old = target.read_bytes()
        self.chamber.idle()
        identifier, _ = self.regenerate()
        self.assertEqual(target.read_bytes(), old)
        self.assertFalse((self.root / "daily/2026-10-11.gm.json").exists())
        self.assertEqual(
            act(self.root, identifier, "ses_replacement", "prepare")["next_position"], 0
        )

    def test_saved_edition_without_browser_job_can_be_regenerated(self):
        self.save_original()
        self.app.jobs = {}
        self.app.save_jobs()
        with patch("goodmorning.web.briefing_server.threading.Thread"):
            result = self.app.regenerate(
                {"date": "2026-10-11", "kind": "gm", "id": "b" * 32, "previous": None}
            )
        self.assertNotEqual(result["job"], self.identifier)
        self.assertIn("replacement", self.app.jobs["2026-10-11.gm"])
        from goodmorning.web import ui_json

        self.assertTrue(
            ui_json.edition_json(self.app, "2026-10-11", "gm")["can_regenerate"]
        )

    def test_regeneration_reconciles_uncertain_feedback_before_reusing_it(self):
        path = self.root / "daily/2026-10-11.md"
        path.write_text("# 2026-10-11\n\n## must-do\n- [ ] Ranking\n")
        self.job.update(kind="gn", state="preflight")
        self.job.pop("session")
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        payload = {
            "completed": [context["daily"]["tasks"][0]["id"]],
            "details": "No other updates",
        }

        def interrupted(*args, **kwargs):
            result = daily_amend(*args, **kwargs)
            if not kwargs.get("dry_run"):
                raise OSError("Synthetic lost receipt")
            return result

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=interrupted,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.job, payload)
        self.chamber.idle()
        identifier, _ = self.regenerate()
        self.assertTrue(
            act(self.root, identifier, "ses_replacement", "prepare")["feedback"][
                "saved"
            ]
        )
        self.assertEqual(path.read_text().count("Completed: Ranking"), 1)

    def test_old_status_poll_cannot_complete_replacement_job(self):
        self.save_original()
        self.job["state"] = "running"
        self.app.save_jobs()
        files = self.app.files
        replacement = []

        def during_status(*args):
            if not replacement:
                replacement.append(True)
                replacement.append(self.regenerate()[0])
            return files(*args)

        with patch.object(self.app, "files", side_effect=during_status):
            self.assertEqual(self.app.status(self.identifier)["state"], "stopped")
        self.assertEqual(self.app.jobs["2026-10-11.gm"]["id"], replacement[1])
        self.assertEqual(self.app.jobs["2026-10-11.gm"]["state"], "running")

    def test_regeneration_can_replace_unreadable_json_without_erasing_backup(self):
        self.save_original()
        source = self.root / "daily/2026-10-11.gm.json"
        source.write_text("{broken JSON\n")
        self.assertTrue(self.app.status(self.identifier)["regeneratable"])
        identifier, _ = self.regenerate()
        act(
            self.root,
            identifier,
            "ses_replacement",
            "init",
            {
                "greeting": "A fresh morning.",
                "opening": "Plan carefully.",
                "plan": [["weather", "Weather"]],
            },
        )
        act(
            self.root,
            identifier,
            "ses_replacement",
            "publish",
            {
                "position": 0,
                "section": [
                    "weather",
                    [["p", "Forecast unavailable; check before travelling."]],
                ],
            },
        )
        act(self.root, identifier, "ses_replacement", "finish", {})
        self.assertEqual(
            (self.app.job_dir / (identifier + ".previous.json")).read_text(),
            "{broken JSON\n",
        )
        self.assertEqual(self.app.status(identifier)["state"], "ready")

    def test_stale_preflight_reply_cannot_answer_replacement_question(self):
        self.job.update(kind="gn", state="preflight")
        self.job.pop("session")
        self.app.jobs = {"2026-10-11.gn": self.job}
        self.app.save_jobs()
        context = initialize(self.root, self.job)
        before = self.app.job
        replaced = []

        def racing_read(identifier):
            job = before(identifier)
            if identifier == self.identifier and not replaced:
                replaced.append(True)
                with patch("goodmorning.web.briefing_server.threading.Thread"):
                    replaced.append(
                        self.app.regenerate(
                            {
                                "date": "2026-10-11",
                                "kind": "gn",
                                "id": "b" * 32,
                                "previous": identifier,
                            }
                        )["job"]
                    )
            return job

        with patch.object(self.app, "job", side_effect=racing_read):
            with self.assertRaisesRegex(ValueError, "replaced"):
                self.app.reply(
                    self.identifier,
                    "form",
                    context["form"]["id"],
                    {"answer": {"completed": ["none"], "details": "No other updates"}},
                )
        pending = json.loads(context_path(self.root, replaced[1]).read_text())
        self.assertTrue(pending["awaiting"])
        self.assertNotIn("feedback", pending)
        self.assertEqual(self.chamber.calls, [])


class PreflightConflictRecoveryTests(unittest.TestCase):
    """Evening check-in idempotency, atomic validation, and recovery from stale revisions."""

    DAY = "2026-10-13"
    NOW = "2026-10-13T18:00:00+01:00"

    def setUp(self):
        from goodmorning.records.inbox_store import initialize as inbox_init

        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        complete_profile(self.root)
        (self.root / "daily").mkdir()
        inbox_init(str(self.root))
        self.chamber = FakeChamber()
        self.app = BrowserApp(
            self.root,
            self.chamber,
            now=lambda: datetime(2026, 10, 13, 18, tzinfo=UTC),
            preflight=True,
        )

    def add_task(self, title, *, planned_date=DAY, repeat=None, key=None):
        from goodmorning.records.inbox_store import InboxStore

        inbox = InboxStore(self.root, write=True)
        try:
            task_fields = {"title": title}
            if repeat:
                task_fields.update(timezone="Europe/London", repeat=repeat)
            elif planned_date:
                task_fields["planned_date"] = planned_date
            return inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": title,
                    "summary": title,
                    "task": task_fields,
                },
                "ses_test",
                key or ("add-" + title),
                self.NOW,
            )["task_id"]
        finally:
            inbox.close()

    def add_custom(self, title, *, key=None):
        return self.add_task(
            title,
            planned_date="",
            repeat={
                "interval_days": 2,
                "start": self.DAY,
                "anchor": "last_completion",
                "miss_policy": "chase",
                "weekly_cap": 3,
                "nightly": "always",
            },
            key=key or ("cu-" + title),
        )

    def start_evening(self):
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            job_id = self.app.start(self.DAY, "gn")["job"]
        context = json.loads(context_path(self.root, job_id).read_text())
        return job_id, context

    def test_ticking_regular_and_custom_tasks_before_submit_succeeds_without_duplicate_writes(
        self,
    ):
        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore
        from goodmorning.web import schedule

        one_off = self.add_task("Draft slides", key="t-oneoff")
        repeating = self.add_task(
            "Stretch",
            planned_date="",
            repeat={"interval_days": 1, "start": self.DAY},
            key="t-repeat",
        )
        unticked = self.add_task("Send email", key="t-unticked")
        custom_id = self.add_custom("Go gym", key="c-gym")

        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}

        # Tick one-off, repeating, and flexible habit tasks through the Schedule tick API.
        schedule.tick(
            self.app,
            {
                "id": one_off,
                "date": self.DAY,
                "revision": by_task[one_off]["revision"],
                "done": True,
                "key": "tick_oneoff_12345678",
            },
        )
        schedule.tick(
            self.app,
            {
                "id": repeating,
                "date": self.DAY,
                "revision": by_task[repeating]["revision"],
                "done": True,
                "key": "tick_repeat_12345678",
            },
        )
        schedule.tick(
            self.app,
            {
                "id": custom_id,
                "date": self.DAY,
                "revision": by_task[custom_id]["revision"],
                "done": True,
                "key": "tick_custom_12345678",
            },
        )

        # Capture revisions right after the Schedule ticks.
        inbox = InboxStore(self.root)
        try:
            tasks = TaskStore(inbox)
            one_off_rev = tasks.show(one_off)["revision"]
            repeating_rev = tasks.show(repeating)["revision"]
            custom_rev = tasks.show(custom_id)["revision"]
        finally:
            inbox.close()

        # Submit the evening check-in with all four selected.
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            result = self.app.reply(
                job_id,
                "form",
                context["form"]["id"],
                {
                    "answer": {
                        "completed": [
                            by_task[one_off]["id"],
                            by_task[repeating]["id"],
                            by_task[unticked]["id"],
                            by_task[custom_id]["id"],
                        ],
                        "details": "Solid day",
                    }
                },
            )
        self.assertEqual(result, {"answered": True})
        saved = json.loads(context_path(self.root, job_id).read_text())
        self.assertFalse(saved["awaiting"])
        self.assertTrue(saved["feedback"]["saved"])
        self.assertEqual(
            set(saved["feedback"]["completed"]),
            {"Draft slides", "Stretch", "Send email", "Go gym"},
        )

        # Already-done items were not rewritten; unticked task was marked done.
        inbox = InboxStore(self.root)
        try:
            tasks = TaskStore(inbox)
            self.assertEqual(tasks.show(one_off)["revision"], one_off_rev)
            self.assertEqual(tasks.show(repeating)["revision"], repeating_rev)
            self.assertEqual(tasks.show(unticked)["status"], "done")
            self.assertEqual(tasks.show(custom_id)["revision"], custom_rev)
            self.assertEqual(
                inbox.db.execute(
                    "SELECT COUNT(*) FROM task_occurrences WHERE task_id=? AND status='done'",
                    (custom_id,),
                ).fetchone()[0],
                1,
            )
        finally:
            inbox.close()

    def test_genuine_conflict_is_atomic_does_not_poison_and_refresh_recovers(self):
        from goodmorning.briefings.briefing_preflight import PreflightConflictError
        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore

        regular_ok = self.add_task("Write report", key="t-ok")
        custom_ok = self.add_custom("Go gym", key="c-ok")
        custom_cancelled = self.add_custom("Evening walk", key="c-cancel")

        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}

        # Cancel one habit after preflight started.
        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                custom_cancelled,
                by_task[custom_cancelled]["revision"],
                {"status": "cancelled"},
                "ses_test",
                "cancel-walk",
                self.NOW,
            )
        finally:
            inbox.close()

        # Submitting fails cleanly with PreflightConflictError.
        with self.assertRaises(PreflightConflictError):
            self.app.reply(
                job_id,
                "form",
                context["form"]["id"],
                {
                    "answer": {
                        "completed": [
                            by_task[regular_ok]["id"],
                            by_task[custom_ok]["id"],
                            by_task[custom_cancelled]["id"],
                        ],
                        "details": "No other updates",
                    }
                },
            )

        # Neither browser_answer nor inbox.sqlite was partially mutated.
        after_fail = json.loads(context_path(self.root, job_id).read_text())
        self.assertTrue(after_fail["awaiting"])
        self.assertNotIn("browser_answer", after_fail)
        inbox = InboxStore(self.root)
        try:
            self.assertEqual(TaskStore(inbox).show(regular_ok)["status"], "open")
            self.assertEqual(
                inbox.db.execute(
                    "SELECT COUNT(*) FROM task_occurrences WHERE task_id=? AND status='done'",
                    (custom_ok,),
                ).fetchone()[0],
                0,
            )
        finally:
            inbox.close()

        # Refresh task list (recover) refreshes cleanly and omits the cancelled rule.
        self.app.recover(job_id, {"id": "a" * 32})
        refreshed = self.app.status(job_id)
        self.assertEqual(refreshed["state"], "waiting")
        self.assertNotEqual(refreshed["forms"][0]["id"], context["form"]["id"])
        labels = [o["label"] for o in refreshed["forms"][0]["fields"][0]["options"]]
        self.assertIn("Write report", labels)
        self.assertIn("Go gym", labels)
        self.assertNotIn("Evening walk", labels)

    def test_already_poisoned_context_recovers_via_reply_and_refresh(self):
        from goodmorning.web import schedule

        # Subcase A: already-poisoned context on disk + task ticked done -> reply() succeeds.
        task_id = self.add_task("File taxes", key="t-poison-reply")
        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}
        payload = {"completed": [by_task[task_id]["id"]], "details": "Done earlier"}

        # Simulate pre-fix bug: browser_answer persisted before failing write_conflict.
        context["browser_answer"] = payload
        context["feedback_result_sha256"] = "0" * 64
        context_path(self.root, job_id).write_text(json.dumps(context) + "\n")

        schedule.tick(
            self.app,
            {
                "id": task_id,
                "date": self.DAY,
                "revision": by_task[task_id]["revision"],
                "done": True,
                "key": "tick_poison_12345678",
            },
        )
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            result = self.app.reply(
                job_id, "form", context["form"]["id"], {"answer": payload}
            )
        self.assertEqual(result, {"answered": True})
        self.assertFalse(
            json.loads(context_path(self.root, job_id).read_text())["awaiting"]
        )

        # Subcase B: already-poisoned context on disk + editing answer -> reply() succeeds cleanly.
        self.app.jobs = {}
        self.app.save_jobs()
        (self.root / "daily" / (self.DAY + ".md")).unlink(missing_ok=True)
        task_edit = self.add_task("Review PR", key="t-poison-edit")
        job_edit, context_edit = self.start_evening()
        by_edit = {t["task_id"]: t for t in context_edit["feedback_tasks"]}
        context_edit["browser_answer"] = {
            "completed": [by_edit[task_edit]["id"]],
            "details": "Old draft",
        }
        context_edit["feedback_result_sha256"] = "2" * 64
        context_path(self.root, job_edit).write_text(json.dumps(context_edit) + "\n")
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            result_edit = self.app.reply(
                job_edit,
                "form",
                context_edit["form"]["id"],
                {"answer": {"completed": ["none"], "details": "Will finish tomorrow"}},
            )
        self.assertEqual(result_edit, {"answered": True})
        saved_edit = json.loads(context_path(self.root, job_edit).read_text())
        self.assertFalse(saved_edit["awaiting"])
        self.assertEqual(saved_edit["feedback"]["details"], "Will finish tomorrow")

        # Subcase C: already-poisoned context on disk + cancelled task -> recover() refreshes cleanly.
        self.app.jobs = {}
        self.app.save_jobs()
        (self.root / "daily" / (self.DAY + ".md")).unlink(missing_ok=True)
        task2 = self.add_task("Call bank", key="t-poison-recover")
        job2, context2 = self.start_evening()
        by_task2 = {t["task_id"]: t for t in context2["feedback_tasks"]}
        context2["browser_answer"] = {
            "completed": [by_task2[task2]["id"]],
            "details": "Tried",
        }
        context2["feedback_result_sha256"] = "1" * 64
        context_path(self.root, job2).write_text(json.dumps(context2) + "\n")

        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore

        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                task2,
                by_task2[task2]["revision"],
                {"status": "cancelled"},
                "ses_test",
                "cancel-bank",
                self.NOW,
            )
        finally:
            inbox.close()

        self.app.recover(job2, {"id": "c" * 32})
        refreshed = self.app.status(job2)
        self.assertEqual(refreshed["state"], "waiting")
        self.assertNotEqual(refreshed["forms"][0]["id"], context2["form"]["id"])
        self.assertNotIn(
            "browser_answer",
            json.loads(context_path(self.root, job2).read_text()),
        )

    def test_strict_conflict_remains_for_wrong_day_tick_untick_and_rename(self):
        from goodmorning.briefings.briefing_preflight import PreflightConflictError
        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore
        from goodmorning.web import schedule

        repeating = self.add_task(
            "Meditate",
            planned_date="",
            repeat={"interval_days": 1, "start": "2026-10-12"},
            key="t-strict-rep",
        )
        unticked = self.add_task("Walk dog", key="t-strict-untick")
        renamed = self.add_task("Buy milk", key="t-strict-rename")

        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}

        # 1) Repeating task ticked for yesterday (not today) -> still conflicts.
        schedule.tick(
            self.app,
            {
                "id": repeating,
                "date": "2026-10-12",
                "revision": by_task[repeating]["revision"],
                "done": True,
                "key": "tick_yest_12345678",
            },
        )
        with self.assertRaises(PreflightConflictError):
            answer(
                self.root,
                self.app.job(job_id),
                {
                    "completed": [by_task[repeating]["id"]],
                    "details": "No other updates",
                },
            )

        # 2) Task ticked done then unticked -> still conflicts.
        ticked = schedule.tick(
            self.app,
            {
                "id": unticked,
                "date": self.DAY,
                "revision": by_task[unticked]["revision"],
                "done": True,
                "key": "tick_on_123456789",
            },
        )
        schedule.tick(
            self.app,
            {
                "id": unticked,
                "date": self.DAY,
                "revision": ticked["revision"],
                "done": False,
                "key": "tick_off_12345678",
            },
        )
        with self.assertRaises(PreflightConflictError):
            answer(
                self.root,
                self.app.job(job_id),
                {"completed": [by_task[unticked]["id"]], "details": "No other updates"},
            )

        # 3) Task renamed and then ticked done -> still conflicts.
        inbox = InboxStore(self.root, write=True)
        try:
            mutated = TaskStore(inbox).mutate(
                renamed,
                by_task[renamed]["revision"],
                {"title": "Buy oat milk"},
                "ses_test",
                "rename-milk",
                self.NOW,
            )
        finally:
            inbox.close()
        schedule.tick(
            self.app,
            {
                "id": renamed,
                "date": self.DAY,
                "revision": mutated["revision"],
                "done": True,
                "key": "tick_ren_12345678",
            },
        )
        with self.assertRaises(PreflightConflictError):
            answer(
                self.root,
                self.app.job(job_id),
                {"completed": [by_task[renamed]["id"]], "details": "No other updates"},
            )
        self.assertNotIn(
            "browser_answer",
            json.loads(context_path(self.root, job_id).read_text()),
        )

    def test_recover_reconciles_committed_store_receipt_and_amended_daily(self):
        # Subcase A: inbox.sqlite receipt committed before amend failed -> recover() reconciles.
        task_id = self.add_task("Pack bag", key="t-committed-inbox")
        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}
        payload = {"completed": [by_task[task_id]["id"]], "details": "Ready"}

        def fail_real_amend(*args, **kwargs):
            if kwargs.get("dry_run"):
                return daily_amend(*args, **kwargs)
            raise OSError("Synthetic crash after inbox commit")

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=fail_real_amend,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.app.job(job_id), payload)

        # browser_answer is saved, inbox receipt exists, daily is not yet amended.
        self.assertTrue(
            json.loads(context_path(self.root, job_id).read_text())["awaiting"]
        )
        # Replacing with a different answer is refused while committed receipt is pending.
        with self.assertRaisesRegex(ValueError, "reconciled before replacing"):
            answer(
                self.root,
                self.app.job(job_id),
                {"completed": ["none"], "details": "Changed mind"},
            )
        # recover() reconciles the committed feedback instead of discarding it.
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.recover(job_id, {"id": "d" * 32})
        reconciled = json.loads(context_path(self.root, job_id).read_text())
        self.assertFalse(reconciled["awaiting"])
        self.assertTrue(reconciled["feedback"]["saved"])
        self.assertIn("Pack bag", reconciled["feedback"]["completed"])
        daily_text = (self.root / "daily" / (self.DAY + ".md")).read_text()
        self.assertEqual(daily_text.count("Completed: Pack bag"), 1)

        # Subcase B: flexible habit receipt committed before amend failed -> recover() reconciles.
        self.app.jobs = {}
        self.app.save_jobs()
        (self.root / "daily" / (self.DAY + ".md")).unlink(missing_ok=True)
        custom_id = self.add_custom("Practice piano", key="c-committed")
        job_c, context_c = self.start_evening()
        by_c = {t["task_id"]: t for t in context_c["feedback_tasks"]}
        payload_c = {"completed": [by_c[custom_id]["id"]], "details": "30 min"}

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=fail_real_amend,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.app.job(job_c), payload_c)

        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.recover(job_c, {"id": "f" * 32})
        reconciled_c = json.loads(context_path(self.root, job_c).read_text())
        self.assertFalse(reconciled_c["awaiting"])
        self.assertTrue(reconciled_c["feedback"]["saved"])
        self.assertIn("Practice piano", reconciled_c["feedback"]["completed"])

        # Subcase C: daily/<date>.md amended before crash -> recover() reconciles without duplicating.
        self.app.jobs = {}
        self.app.save_jobs()
        (self.root / "daily" / (self.DAY + ".md")).unlink(missing_ok=True)
        task2 = self.add_task("Water plants", key="t-committed-daily")
        job2, context2 = self.start_evening()
        by_task2 = {t["task_id"]: t for t in context2["feedback_tasks"]}
        payload2 = {"completed": [by_task2[task2]["id"]], "details": "Done"}

        def crash_after_amend(*args, **kwargs):
            result = daily_amend(*args, **kwargs)
            if not kwargs.get("dry_run"):
                raise OSError("Synthetic crash after daily amend")
            return result

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=crash_after_amend,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.app.job(job2), payload2)

        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.recover(job2, {"id": "e" * 32})
        reconciled2 = json.loads(context_path(self.root, job2).read_text())
        self.assertFalse(reconciled2["awaiting"])
        self.assertTrue(reconciled2["feedback"]["saved"])
        daily_text2 = (self.root / "daily" / (self.DAY + ".md")).read_text()
        self.assertEqual(daily_text2.count("Completed: Water plants"), 1)

    def test_http_reply_conflict_returns_409_with_localized_refresh_guidance(self):
        from urllib.error import HTTPError
        from urllib.request import Request, urlopen

        from support import start_server

        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore

        task_id = self.add_task("Renew passport", key="t-http-conflict")
        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}

        inbox = InboxStore(self.root, write=True)
        try:
            TaskStore(inbox).mutate(
                task_id,
                by_task[task_id]["revision"],
                {"status": "cancelled"},
                "ses_test",
                "cancel-passport",
                self.NOW,
            )
        finally:
            inbox.close()

        server = start_server(self.app)
        self.addCleanup(server.shutdown)
        address = f"http://127.0.0.1:{server.server_port}"
        with urlopen(address + "/api/ui/bootstrap?page=gn") as response:
            csrf = json.loads(response.read().decode())["csrf"]
        headers = {
            "Content-Type": "application/json",
            "Origin": address,
            "X-Briefing-CSRF": csrf,
        }
        reply_url = f"{address}/api/jobs/{job_id}/form/{context['form']['id']}/reply"
        body = json.dumps(
            {
                "answer": {
                    "completed": [by_task[task_id]["id"]],
                    "details": "No other updates",
                }
            }
        ).encode()

        # English conflict response -> HTTP 409 naming "Refresh task list".
        with self.assertRaises(HTTPError) as en_error:
            urlopen(Request(reply_url, data=body, headers=headers))
        self.assertEqual(en_error.exception.code, 409)
        en_msg = json.loads(en_error.exception.read().decode())["error"]
        en_error.exception.close()
        self.assertIn("Refresh task list", en_msg)
        self.assertNotIn("out of date or invalid", en_msg)

        # Switch website language to zh-CN -> HTTP 409 naming "刷新任务列表".
        urlopen(
            Request(
                address + "/api/language",
                data=json.dumps({"language": "zh-CN"}).encode(),
                headers=headers,
            )
        ).close()
        with self.assertRaises(HTTPError) as zh_error:
            urlopen(Request(reply_url, data=body, headers=headers))
        self.assertEqual(zh_error.exception.code, 409)
        zh_msg = json.loads(zh_error.exception.read().decode())["error"]
        zh_error.exception.close()
        self.assertIn("刷新任务列表", zh_msg)
        self.assertNotEqual(zh_msg, en_msg)

    def test_concurrent_schedule_untick_during_submission_cannot_interleave_stores(
        self,
    ):
        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore
        from goodmorning.web import schedule

        regular_id = self.add_task("Prepare notes", key="t-conc-reg")
        custom_id = self.add_custom("Go gym", key="c-conc-gym")
        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}

        # Tick the habit done first so a concurrent untick is possible.
        ticked = schedule.tick(
            self.app,
            {
                "id": custom_id,
                "date": self.DAY,
                "revision": by_task[custom_id]["revision"],
                "done": True,
                "key": "tick_conc_on_123456",
            },
        )

        # While answer() holds the inbox transaction, a concurrent Schedule untick is blocked by SQLite's write lock.
        import sqlite3

        untick_errors = []
        original_apply = TaskStore.apply_complete_day

        def apply_then_attempt_untick(store_self, *args, **kwargs):
            result = original_apply(store_self, *args, **kwargs)
            try:
                schedule.tick(
                    self.app,
                    {
                        "id": custom_id,
                        "date": self.DAY,
                        "revision": ticked["revision"],
                        "done": False,
                        "key": "tick_conc_off_12345",
                    },
                )
            except (ValueError, sqlite3.OperationalError) as error:
                untick_errors.append(str(error))
            return result

        with (
            patch.object(
                TaskStore,
                "apply_complete_day",
                side_effect=apply_then_attempt_untick,
                autospec=True,
            ),
            patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread),
        ):
            self.app.reply(
                job_id,
                "form",
                context["form"]["id"],
                {
                    "answer": {
                        "completed": [
                            by_task[regular_id]["id"],
                            by_task[custom_id]["id"],
                        ],
                        "details": "Done",
                    }
                },
            )
        self.assertEqual(len(untick_errors), 1)
        self.assertTrue(
            untick_errors[0].startswith("runtime_busy")
            or "locked" in untick_errors[0].lower(),
            untick_errors[0],
        )
        saved = json.loads(context_path(self.root, job_id).read_text())
        self.assertFalse(saved["awaiting"])
        self.assertTrue(saved["feedback"]["saved"])

        # Also verify that an error during apply rolls back the entire inbox transaction.
        self.app.jobs = {}
        self.app.save_jobs()
        (self.root / "daily" / (self.DAY + ".md")).unlink(missing_ok=True)
        reg2 = self.add_task("Clean desk", key="t-conc-reg2")
        custom2 = self.add_custom("Read book", key="c-conc-book")
        job2, context2 = self.start_evening()
        by_task2 = {t["task_id"]: t for t in context2["feedback_tasks"]}
        with (
            patch.object(
                TaskStore,
                "apply_complete_day",
                side_effect=OSError("Synthetic commit failure"),
            ),
            self.assertRaises(OSError),
        ):
            answer(
                self.root,
                self.app.job(job2),
                {
                    "completed": [by_task2[reg2]["id"], by_task2[custom2]["id"]],
                    "details": "No other updates",
                },
            )
        inbox = InboxStore(self.root)
        try:
            self.assertEqual(TaskStore(inbox).show(reg2)["status"], "open")
            self.assertIsNone(
                inbox.db.execute(
                    "SELECT 1 FROM task_events WHERE request_key=?",
                    ("browser-feedback:" + job2,),
                ).fetchone()
            )
        finally:
            inbox.close()

    def test_interrupted_details_only_checkin_survives_unrelated_daily_edit(self):
        from goodmorning.records.daily import read_record, record_path

        job_id, context = self.start_evening()
        payload = {"details": "Quiet progress on notes"}

        def crash_after_amend(*args, **kwargs):
            result = daily_amend(*args, **kwargs)
            if not kwargs.get("dry_run"):
                raise OSError("Synthetic crash before final context write")
            return result

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=crash_after_amend,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.app.job(job_id), payload)

        # An unrelated edit changes daily/<date>.md's sha256 after the feedback committed.
        _, current_sha = read_record(record_path(self.root, self.DAY))
        daily_amend(
            self.root,
            self.DAY,
            current_sha,
            {"append": {"progress": ["Added an unrelated note"]}},
        )

        # recover() must still finalize the saved feedback instead of reopening the form.
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.recover(job_id, {"id": "f" * 32})
        reconciled = json.loads(context_path(self.root, job_id).read_text())
        self.assertFalse(reconciled["awaiting"])
        self.assertTrue(reconciled["feedback"]["saved"])
        self.assertEqual(reconciled["feedback"]["details"], "Quiet progress on notes")
        daily_text = (self.root / "daily" / (self.DAY + ".md")).read_text()
        self.assertEqual(daily_text.count("Quiet progress on notes"), 1)
        self.assertIn("Added an unrelated note", daily_text)
        # Receipt marker must not leak into memory activity summaries.
        activity_lines = memory.activity(self.root, self.DAY)
        self.assertFalse(any("receipt:" in line for line in activity_lines))

    def test_recover_reconciles_store_commit_after_unrelated_daily_edit(self):
        from goodmorning.records.daily import has_receipt, read_record, record_path

        task_id = self.add_task("Submit invoice", key="t-store-then-daily-edit")
        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}
        payload = {"completed": [by_task[task_id]["id"]], "details": "Sent PDF"}

        def fail_real_amend(*args, **kwargs):
            if kwargs.get("dry_run"):
                return daily_amend(*args, **kwargs)
            raise OSError("Synthetic crash after store commit before daily amend")

        with (
            patch(
                "goodmorning.briefings.briefing_preflight.amend",
                side_effect=fail_real_amend,
            ),
            self.assertRaises(OSError),
        ):
            answer(self.root, self.app.job(job_id), payload)

        # Unrelated daily edit lands before recover() runs (no daily receipt yet).
        _, current_sha = read_record(record_path(self.root, self.DAY))
        daily_amend(
            self.root,
            self.DAY,
            current_sha,
            {"append": {"progress": ["Unrelated note before recovery"]}},
        )

        # recover() must replay store receipts and append feedback + receipt on top of current daily.
        with patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread):
            self.app.recover(job_id, {"id": "7" * 32})
        reconciled = json.loads(context_path(self.root, job_id).read_text())
        self.assertFalse(reconciled["awaiting"])
        self.assertTrue(reconciled["feedback"]["saved"])
        self.assertIn("Submit invoice", reconciled["feedback"]["completed"])
        daily_text = (self.root / "daily" / (self.DAY + ".md")).read_text()
        self.assertIn("Unrelated note before recovery", daily_text)
        self.assertEqual(daily_text.count("Completed: Submit invoice"), 1)
        self.assertTrue(has_receipt(daily_text, "browser-feedback:" + job_id))

    def test_recover_dispatches_already_finalized_context_when_jobs_still_preflight(
        self,
    ):
        task_id = self.add_task("Ship patch", key="t-finalized-context")
        job_id, context = self.start_evening()
        by_task = {t["task_id"]: t for t in context["feedback_tasks"]}

        # Finalize context.json via answer() without advancing jobs.json out of preflight.
        finalized = answer(
            self.root,
            self.app.job(job_id),
            {"completed": [by_task[task_id]["id"]], "details": "Ready to write"},
        )
        self.assertFalse(finalized["awaiting"])
        self.assertTrue(finalized["feedback"]["saved"])
        self.assertEqual(self.app.job(job_id)["state"], "preflight")

        # recover() must dispatch directly without re-running initialize() or reopening the form.
        with (
            patch(
                "goodmorning.briefings.briefing_preflight.initialize",
                side_effect=AssertionError("initialize must not run"),
            ),
            patch("goodmorning.web.briefing_server.threading.Thread", ImmediateThread),
        ):
            self.app.recover(job_id, {"id": "8" * 32})
        self.assertTrue(self.chamber.sent.wait(2))
        still_final = json.loads(context_path(self.root, job_id).read_text())
        self.assertFalse(still_final["awaiting"])
        self.assertTrue(still_final["feedback"]["saved"])


class AutoPublishAndParallelReadsTests(unittest.TestCase):
    DAY = "2026-10-14"
    NOW = datetime(2026, 10, 14, 9, 0, tzinfo=UTC)

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        complete_profile(self.root)
        (self.root / "daily").mkdir()
        from goodmorning.records.inbox_store import initialize as init_v2

        init_v2(self.root)
        self.app = BrowserApp(
            self.root, FakeChamber(), now=lambda: self.NOW, preflight=True
        )

    def make_job(self, identifier, kind):
        job = {
            "id": identifier,
            "date": self.DAY,
            "kind": kind,
            "session": "ses_auto",
            "state": "running",
            "created": self.NOW.timestamp(),
        }
        self.app.jobs[f"{self.DAY}.{kind}"] = job
        self.app.save_jobs()
        ctx = initialize(self.root, job)
        if ctx.get("awaiting"):
            fields = ctx["form"]["fields"]
            ans = {
                f["key"]: (
                    ["none"]
                    if f["key"] == "completed"
                    else "No other updates"
                    if f["key"] == "details"
                    and any(
                        o["key"] == "completed"
                        for o in [{"key": x["key"]} for x in fields]
                    )
                    else "No updates today"
                    if f["key"] == "details"
                    else []
                )
                for f in fields
            }
            answer(self.root, job, ans)
        return job

    def test_v2_prepare_auto_inits_and_auto_publishes_with_finish_grounding(self):
        from goodmorning.calendar.calendar_store import CalendarStore
        from goodmorning.records.inbox_store import InboxStore

        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Dentist checkup",
                    "start": f"{self.DAY}T10:30:00+01:00",
                    "end": f"{self.DAY}T11:30:00+01:00",
                    "location": "Town Clinic",
                },
                actor="test",
                external_id="ev-dentist",
            )
            cal.add(
                {
                    "subject": "Lab sync",
                    "start": "2026-10-15T09:00:00+01:00",
                    "end": "2026-10-15T10:00:00+01:00",
                    "location": "Main room",
                },
                actor="test",
                external_id="ev-lab",
            )
        finally:
            cal.close()

        inbox = InboxStore(self.root, write=True)
        try:
            # Worded task (no fallback) -> eligible for auto-publish.
            inbox.mutate(
                "add",
                {
                    "kind": "todo",
                    "raw": "Send draft",
                    "summary": "Send draft",
                    "task": {
                        "title": "Send draft to reviewer",
                        "planned_date": self.DAY,
                        "detail": "Attach updated table.",
                        "display": {
                            "en": {
                                "morning": {
                                    "title": "Send draft to reviewer",
                                    "detail": "Attach updated table.",
                                },
                                "evening": {
                                    "title": "Send draft to reviewer",
                                    "detail": "Attach updated table.",
                                },
                                "schedule": "Send draft to reviewer",
                            },
                            "zh": {
                                "morning": {
                                    "title": "将草稿发给审稿人",
                                    "detail": "附上更新后的表格。",
                                },
                                "evening": {
                                    "title": "将草稿发给审稿人",
                                    "detail": "附上更新后的表格。",
                                },
                                "schedule": "将草稿发给审稿人",
                            },
                        },
                    },
                },
                "ses_auto",
                "k-worded",
                self.NOW.isoformat(),
            )
            # An idea becomes a Reminders/attention decision row -> auto-publishes.
            inbox.mutate(
                "add",
                {
                    "kind": "idea",
                    "raw": "Try weekend hike",
                    "summary": "Try weekend hike",
                },
                "ses_auto",
                "k-idea",
                self.NOW.isoformat(),
            )
        finally:
            inbox.close()

        # 1) Morning (/gm): prepare auto-inits and lands directly on Weather (pos 0).
        gm_id = "1" * 32
        self.make_job(gm_id, "gm")
        from goodmorning.briefings import briefing_job

        real_reads = briefing_job.run_reads
        outlook_card = [
            "outlook",
            9,
            15,
            "rain",
            ["from", "rain", "14:00"],
            None,
            None,
            [["umbrella"]],
        ]
        frame = {
            "start": "2026-10-15T06:00",
            "past": 0,
            "hours": [[11, 20, None]] * 8 + [[14, 70, None]] * 10,
            "sun": [],
            "night": [],
            "snow": False,
            "as_of": {"forecast": ["20:30", False], "air": None},
            "links": {
                "forecast": "https://open-meteo.com/en/docs#api_response",
                "air": "https://open-meteo.com/en/docs/air-quality-api#api_response",
            },
        }

        def mocked_reads(commands):
            out = []
            for cmd in commands:
                kind = cmd.split()[2]
                if kind == "weather":
                    if "--day" in cmd:
                        out.append(
                            {
                                "command": cmd,
                                "exit": 0,
                                "output": {"outlook": outlook_card, "frame": frame}
                                if "--json" in cmd
                                else "Rain from 14:00.",
                            }
                        )
                    else:
                        out.append(
                            {"command": cmd, "exit": 1, "output": {"error": "offline"}}
                        )
                elif kind == "news":
                    out.append(
                        {"command": cmd, "exit": 1, "output": {"error": "offline"}}
                    )
                else:
                    out.extend(real_reads([cmd]))
            return out

        with patch.object(briefing_job, "run_reads", side_effect=mocked_reads):
            prep = act(self.root, gm_id, "ses_auto", "prepare")
            self.assertEqual(prep["next"]["action"], "publish")
            self.assertEqual(prep["next"]["section"][0], "weather")
            self.assertEqual(prep["next_position"], 0)
            # Calling init {} afterwards is idempotent.
            reinit = act(self.root, gm_id, "ses_auto", "init", {})
            self.assertEqual(reinit["next"]["section"][0], "weather")
            after_weather = act(
                self.root,
                gm_id,
                "ses_auto",
                "publish",
                {
                    "position": 0,
                    "section": ["weather", [["p", "Weather unavailable."]]],
                },
            )
            self.assertEqual(after_weather["next"]["section"][0], "news")
            self.assertEqual(
                after_weather["next"]["input"]["section"][1],
                [
                    [
                        "news",
                        "AI",
                        [["Headline", "Summary", [["Source", "URL_FROM_READ"]]]],
                    ],
                    [
                        "news",
                        "World",
                        [["Headline", "Summary", [["Source", "URL_FROM_READ"]]]],
                    ],
                    [
                        "news",
                        "GB",
                        [["Headline", "Summary", [["Source", "URL_FROM_READ"]]]],
                        "GB",
                    ],
                    [
                        "news",
                        "Life · London",
                        [["Headline", "Summary", [["Source", "URL_FROM_READ"]]]],
                    ],
                ],
            )
            # Publishing the news template verbatim must be rejected by URL validation.
            with self.assertRaises(ValueError):
                act(
                    self.root,
                    gm_id,
                    "ses_auto",
                    "publish",
                    after_weather["next"]["input"],
                )
            after_news = act(
                self.root,
                gm_id,
                "ses_auto",
                "publish",
                {"position": 1, "section": ["news", [["p", "News unavailable."]]]},
            )
        # Schedule, worded Tasks, and Reminders auto-published straight to finish!
        self.assertEqual(after_news["next"]["action"], "finish")
        self.assertEqual(
            [item["section"] for item in after_news["auto_published"]],
            ["schedule", "tasks", "attention"],
        )
        finish_sections = {
            item["section"]: item["blocks"]
            for item in after_news["next"]["published_sections"]
        }
        self.assertIn("Dentist checkup", json.dumps(finish_sections["schedule"]))
        self.assertIn("Send draft to reviewer", json.dumps(finish_sections["tasks"]))
        self.assertIn("Try weekend hike", json.dumps(finish_sections["attention"]))
        done = act(
            self.root,
            gm_id,
            "ses_auto",
            "finish",
            {"greeting": "Dentist checkup at 10:30", "opening": "Good morning!"},
        )
        self.assertTrue(done["saved"])
        gm_saved = json.loads(
            (self.root / "daily" / (self.DAY + ".gm.json")).read_text()
        )
        self.assertEqual(
            {
                s[0]: native.section_title(s, self.DAY, "en")
                for s in gm_saved["sections"]
                if s[0] in ("schedule", "tasks")
            },
            {"schedule": "Schedule", "tasks": "Tasks"},
        )

        # 2) Evening (/gn) quiet evening + succeeding weather tomorrow -> prepare resolves straight to finish!
        gn_id = "2" * 32
        self.make_job(gn_id, "gn")
        with patch.object(briefing_job, "run_reads", side_effect=mocked_reads):
            gn_prep = act(self.root, gn_id, "ses_auto", "prepare")
        self.assertEqual(gn_prep["next"]["action"], "finish")
        self.assertEqual(gn_prep["next_position"], 5)
        self.assertEqual(
            [item["section"] for item in gn_prep["auto_published"]],
            ["weather", "schedule", "tasks", "attention"],
        )
        gn_finish_sections = {
            item["section"]: item["blocks"]
            for item in gn_prep["next"]["published_sections"]
        }
        # Outlook summary is compact (no bulky 18-hour frame) and preserves sky & freshness for headline_facts().
        self.assertEqual(gn_finish_sections["weather"][0][0], "outlook")
        self.assertIn("9–15°C", gn_finish_sections["weather"][0][1])
        self.assertIn("sky: rain", gn_finish_sections["weather"][0][1])
        self.assertIn("as of 20:30", gn_finish_sections["weather"][0][1])
        self.assertIn("Lab sync", json.dumps(gn_finish_sections["schedule"]))
        for lang in ("en", "zh-CN"):
            self.assertIn("auto_published", briefing_guides.TEXT[lang]["shape"])
        gn_done = act(
            self.root,
            gn_id,
            "ses_auto",
            "finish",
            {
                "greeting": "Lab sync at 09:00, rain from 14:00",
                "opening": "Good evening!",
            },
        )
        self.assertTrue(gn_done["saved"])
        gn_saved = json.loads(
            (self.root / "daily" / (self.DAY + ".gn.json")).read_text()
        )
        self.assertEqual(
            {
                s[0]: native.section_title(s, self.DAY, "en")
                for s in gn_saved["sections"]
                if s[0] in ("weather", "schedule", "tasks")
            },
            {
                "weather": "Weather tomorrow",
                "schedule": "Schedule tomorrow",
                "tasks": "Tasks tomorrow",
            },
        )

    def test_tasks_with_fallback_errands_or_next_offset_still_route_to_model(self):
        from goodmorning.briefings import briefing_job

        gm_id = "3" * 32
        self.make_job(gm_id, "gm")
        base_task_read = {
            "items": [],
            "total": 1,
            "next_offset": None,
            "fallback": [],
            "errands": [],
            "warnings": [],
            "block": ["actions", []],
        }
        for variant in (
            {"fallback": ["t1"]},
            {"errands": [{"id": "e1", "title": "Check price"}]},
            {"next_offset": 7},
        ):
            out = briefing_job.auto_section_outcome(
                self.root,
                gm_id,
                {"workflow": "gm", "website_language": "en"},
                "tasks",
                "Tasks",
                [
                    {
                        "command": "task",
                        "exit": 0,
                        "output": {**base_task_read, **variant},
                    }
                ],
            )
            self.assertEqual(out, (None, None))
        # Failed evening weather also routes to model.
        self.assertEqual(
            briefing_job.auto_section_outcome(
                self.root,
                gm_id,
                {"workflow": "gn", "website_language": "en"},
                "weather",
                "Weather tomorrow",
                [{"command": "weather", "exit": 1, "output": "offline"}],
            ),
            (None, None),
        )

    def test_run_reads_parallelizes_independent_commands_and_preserves_order(self):
        import threading

        from goodmorning.briefings import briefing_job

        barrier = threading.Barrier(2, timeout=3)

        def fake_cli(argv):
            tag = argv[-1]
            barrier.wait()  # Fails with BrokenBarrierError unless both commands run concurrently.
            print(json.dumps({"tag": tag}))
            return 0

        commands = [
            "python scripts/goodmorning.py news --country GB",
            "python scripts/goodmorning.py news --country US",
        ]
        with patch("goodmorning.cli.main", side_effect=fake_cli):
            results = briefing_job.run_reads(commands)
        self.assertEqual([r["command"] for r in results], commands)
        self.assertEqual([r["output"] for r in results], [{"tag": "GB"}, {"tag": "US"}])
        self.assertEqual([r["exit"] for r in results], [0, 0])

    def test_auto_publish_validation_failure_and_read_error_fall_back_to_model(self):
        from goodmorning.briefings import briefing_job
        from goodmorning.calendar.calendar_store import CalendarStore

        # 601-character calendar subject fails briefing_document validation (>600 chars).
        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Long meeting " + "x" * 588,
                    "start": f"{self.DAY}T10:00:00+01:00",
                    "end": f"{self.DAY}T11:00:00+01:00",
                    "location": "Room A",
                },
                actor="test",
                external_id="ev-oversized",
            )
        finally:
            cal.close()

        gm_id = "4" * 32
        self.make_job(gm_id, "gm")
        real_reads = briefing_job.run_reads

        def offline_external(commands):
            out = []
            for cmd in commands:
                if cmd.split()[2] in ("weather", "news"):
                    out.append(
                        {"command": cmd, "exit": 1, "output": {"error": "offline"}}
                    )
                else:
                    out.extend(real_reads([cmd]))
            return out

        with patch.object(briefing_job, "run_reads", side_effect=offline_external):
            act(self.root, gm_id, "ses_auto", "prepare")
            act(
                self.root,
                gm_id,
                "ses_auto",
                "publish",
                {
                    "position": 0,
                    "section": ["weather", [["p", "Weather unavailable."]]],
                },
            )
            after_news = act(
                self.root,
                gm_id,
                "ses_auto",
                "publish",
                {"position": 1, "section": ["news", [["p", "News unavailable."]]]},
            )
        # Instead of crashing/trapping the briefing, Schedule falls back cleanly to model authoring.
        self.assertEqual(after_news["next"]["action"], "publish")
        self.assertEqual(after_news["next"]["section"][0], "schedule")
        self.assertIn("auto_publish_error", after_news["next"])
        self.assertIn("600", after_news["next"]["auto_publish_error"])
        # The model can recover by publishing a fallback Schedule paragraph.
        recovered = act(
            self.root,
            gm_id,
            "ses_auto",
            "publish",
            {
                "position": 2,
                "section": [
                    "schedule",
                    [["p", "One long-titled appointment at 10:00."]],
                ],
            },
        )
        self.assertEqual(recovered["next"]["action"], "finish")

        # Unexpected exception inside a read command returns exit=1 instead of crashing prepare.
        gm_err = "5" * 32
        self.make_job(gm_err, "gm")
        with patch("goodmorning.cli.main", side_effect=RuntimeError("boom")):
            prep = act(self.root, gm_err, "ses_auto", "prepare")
        self.assertEqual(prep["next"]["action"], "publish")
        self.assertEqual(prep["next"]["section"][0], "weather")
        self.assertEqual(prep["next"]["results"][0]["exit"], 1)
        self.assertIn("RuntimeError: boom", prep["next"]["results"][0]["output"])

    def test_concurrent_cold_news_cache_fetches_shared_url_once(self):
        import threading
        from concurrent.futures import ThreadPoolExecutor

        from goodmorning.news.news_cache import Fetcher, NewsCache

        cache_dir = self.root / "news-cache"
        calls = []
        calls_lock = threading.Lock()
        shared_started = threading.Event()
        release_shared = threading.Event()

        class FakeResponse:
            def __init__(self, body):
                self._body = body
                self.headers = {}

            def read(self, _limit=-1):
                return self._body

            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

        def opener(req, timeout=8):
            url = req.full_url
            with calls_lock:
                calls.append(url)
            if url.endswith("/shared"):
                shared_started.set()
                release_shared.wait(2)
            return FakeResponse(f"body:{url}".encode())

        def fetch(url):
            cache = NewsCache(str(cache_dir), enabled=True)
            try:
                return Fetcher(cache, opener=opener, clock=lambda: now).get(url)
            finally:
                cache.close()

        import time as _time

        now = _time.time()

        with ThreadPoolExecutor(max_workers=2) as pool:
            f1 = pool.submit(fetch, "https://example.test/shared")
            self.assertTrue(shared_started.wait(2))
            f2 = pool.submit(fetch, "https://example.test/shared")
            # Let f2 queue on the per-URL in-flight lock, then release f1.
            release_shared.set()
            r1, r2 = f1.result(), f2.result()
        self.assertEqual((r1, r2), (b"body:https://example.test/shared",) * 2)
        self.assertEqual(calls, ["https://example.test/shared"])

    def test_concurrent_failing_cold_news_cache_shares_single_attempt_and_retries_later(
        self,
    ):
        import threading
        import time as _time
        from concurrent.futures import ThreadPoolExecutor

        from goodmorning.news.news_cache import Fetcher, NewsCache, SourceUnavailable

        cache_dir = self.root / "news-fail-cache"
        calls = []
        calls_lock = threading.Lock()
        first_started = threading.Event()
        release_first = threading.Event()

        def failing_opener(req, timeout=8):
            with calls_lock:
                calls.append(req.full_url)
                count = len(calls)
            if count == 1:
                first_started.set()
                release_first.wait(2)
            raise OSError("synthetic timeout")

        now = _time.time()

        def fetch():
            cache = NewsCache(str(cache_dir), enabled=True)
            try:
                return Fetcher(cache, opener=failing_opener, clock=lambda: now).get(
                    "https://example.test/failing"
                )
            finally:
                cache.close()

        with ThreadPoolExecutor(max_workers=4) as pool:
            leader = pool.submit(fetch)
            self.assertTrue(first_started.wait(2))
            waiters = [pool.submit(fetch) for _ in range(3)]
            _time.sleep(0.05)
            release_first.set()
            for future in (leader, *waiters):
                with self.assertRaises(SourceUnavailable):
                    future.result()
        self.assertEqual(len(calls), 1)
        # A subsequent fetch after the flight completes starts a fresh attempt.
        with self.assertRaises(SourceUnavailable):
            fetch()
        self.assertEqual(len(calls), 2)

    def test_auto_publish_propagates_replacement_conflict(self):
        from goodmorning.briefings import briefing_job
        from goodmorning.briefings.briefing_replacement import (
            ReplacementConflictError,
            snapshot,
        )
        from goodmorning.calendar.calendar_store import CalendarStore

        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        try:
            cal.add(
                {
                    "subject": "Sync",
                    "start": f"{self.DAY}T10:00:00+01:00",
                    "end": f"{self.DAY}T10:30:00+01:00",
                    "location": "Room 1",
                },
                actor="test",
                external_id="ev-rep",
            )
        finally:
            cal.close()

        saved_path = self.root / "daily" / f"{self.DAY}.gm.json"
        saved_path.write_text(
            json.dumps(
                {
                    "v": 2,
                    "greeting": "Old",
                    "opening": "Old",
                    "lang": "en",
                    "sections": [["weather", [["p", "Old."]]]],
                }
            )
        )
        (self.root / "daily" / f"{self.DAY}.md").write_text(
            f"# {self.DAY}\n- gm: yes (session ses_old, answer daily/{self.DAY}.gm.json)\n"
        )
        baseline, _ = snapshot(self.root, self.DAY, "gm")
        rep_id = "6" * 32
        job = {
            "id": rep_id,
            "date": self.DAY,
            "kind": "gm",
            "session": "ses_auto",
            "state": "running",
            "created": self.NOW.timestamp(),
            "replacement": baseline,
        }
        self.app.jobs[f"{self.DAY}.gm"] = job
        self.app.save_jobs()
        initialize(self.root, job)

        real_reads = briefing_job.run_reads

        def tamper_before_schedule(commands):
            out = []
            for cmd in commands:
                kind = cmd.split()[2]
                if kind in ("weather", "news"):
                    out.append(
                        {"command": cmd, "exit": 1, "output": {"error": "offline"}}
                    )
                else:
                    if "--section schedule" in cmd:
                        saved_path.write_text(saved_path.read_text() + " ")
                    out.extend(real_reads([cmd]))
            return out

        with patch.object(
            briefing_job, "run_reads", side_effect=tamper_before_schedule
        ):
            act(self.root, rep_id, "ses_auto", "prepare")
            act(
                self.root,
                rep_id,
                "ses_auto",
                "publish",
                {
                    "position": 0,
                    "section": ["weather", [["p", "Weather unavailable."]]],
                },
            )
            with self.assertRaises(ReplacementConflictError):
                act(
                    self.root,
                    rep_id,
                    "ses_auto",
                    "publish",
                    {"position": 1, "section": ["news", [["p", "News unavailable."]]]},
                )

    def test_auto_publish_stops_network_chain_when_wall_clock_budget_exceeded(self):
        from goodmorning.briefings import briefing_job
        from goodmorning.calendar.calendar_store import CalendarStore

        cal = CalendarStore(str(self.root / "calendar.sqlite"))
        cal.close()
        (self.root / "profile.md").write_text(
            (self.root / "profile.md").read_text()
            + 'anime_updates: "true"\nanime_source: "anilist"\nanime_titles: "235"\nweekly_letter: "false"\n'
        )
        gn_id = "7" * 32
        self.make_job(gn_id, "gn")

        outlook_card = ["outlook", 9, 15, "cloud", ["dry"], None, None, [["jacket"]]]
        clock = {"now": 100.0}
        seen_reads = []
        real_reads = briefing_job.run_reads

        def slow_weather_reads(commands):
            out = []
            for cmd in commands:
                kind = cmd.split()[2]
                seen_reads.append(kind)
                if kind == "weather":
                    clock["now"] += briefing_job.AUTO_CHAIN_BUDGET_S + 1.0
                    out.append(
                        {
                            "command": cmd,
                            "exit": 0,
                            "output": {"outlook": outlook_card}
                            if "--json" in cmd
                            else "Dry.",
                        }
                    )
                else:
                    out.extend(real_reads([cmd]))
            return out

        with (
            patch.object(briefing_job, "run_reads", side_effect=slow_weather_reads),
            patch(
                "goodmorning.briefings.briefing_job.time.monotonic",
                side_effect=lambda: clock["now"],
            ),
        ):
            prep = act(self.root, gn_id, "ses_auto", "prepare")
        self.assertEqual(prep["next"]["action"], "publish")
        self.assertEqual(prep["next"]["section"][0], "anime")
        self.assertIn("read", prep["next"])
        self.assertNotIn("anime", seen_reads)
        self.assertEqual(
            [item["section"] for item in prep["auto_published"]],
            ["weather", "schedule"],
        )
        self.assertIn("Run each command in `read` first", prep["next"]["guide"])

    def test_finish_optional_notes_and_validation(self):
        from goodmorning.briefings import briefing_job
        from goodmorning.briefings.briefing_stream import load

        gn_id = "8" * 32
        self.make_job(gn_id, "gn")
        plan = [
            ["weather", "Tomorrow's weather"],
            ["schedule", "Tomorrow"],
            ["tasks", "Tasks"],
        ]
        briefing_job.publish(
            self.root,
            gn_id,
            {"v": 2, "greeting": "", "opening": "", "sections": [], "lang": "en"},
            plan,
        )
        target = self.app.job_dir / (gn_id + ".preview.json")
        # Finish pointer sits at len(plan) == 3.
        saved = load(target)
        saved["document"]["sections"] = [
            [
                "weather",
                [["p", "Tomorrow's weather could not be obtained."]],
                "",
                "Tomorrow's weather",
            ],
            [
                "schedule",
                [["p", "No saved appointments for tomorrow."]],
                "",
                "Tomorrow",
            ],
            ["tasks", [["p", "Buy cat food is open on the list."]], "", "Tasks"],
        ]
        saved["outcomes"] = ["ready", "ready", "ready"]
        briefing_job.atomic_text(target, json.dumps(saved))

        for bad in (
            {
                "greeting": "Cat food tomorrow",
                "opening": "Evening!",
                "closing": "Sleep well.",
            },
            {"greeting": "Cat food tomorrow", "opening": "Evening!", "notes": ["bad"]},
            {
                "greeting": "Cat food tomorrow",
                "opening": "Evening!",
                "notes": {"tasks": 123},
            },
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                act(self.root, gn_id, "ses_auto", "finish", bad)

        res = act(
            self.root,
            gn_id,
            "ses_auto",
            "finish",
            {
                "greeting": "Buy cat food tomorrow",
                "opening": "Good evening! Take tonight gently.",
                "notes": {
                    "weather": "Should be ignored because read failed.",
                    "tasks": "Cat food is waiting on the list.",
                    "schedule": "",
                },
            },
        )
        self.assertTrue(res["saved"])
        doc = json.loads((self.root / "daily" / f"{self.DAY}.gn.json").read_text())
        by_tag = {sec[0]: sec[2] for sec in doc["sections"]}
        self.assertEqual(by_tag["weather"], "")
        self.assertEqual(by_tag["schedule"], "")
        self.assertEqual(by_tag["tasks"], "Cat food is waiting on the list.")

        # Omitting `notes` remains accepted (in a fresh runtime without an existing edition).

    def test_finish_without_notes_remains_accepted(self):
        from goodmorning.briefings import briefing_job
        from goodmorning.briefings.briefing_stream import load

        gn_id_2 = "9" * 32
        self.make_job(gn_id_2, "gn")
        briefing_job.publish(
            self.root,
            gn_id_2,
            {"v": 2, "greeting": "", "opening": "", "sections": [], "lang": "en"},
            [["schedule", "Tomorrow"]],
        )
        target2 = self.app.job_dir / (gn_id_2 + ".preview.json")
        saved2 = load(target2)
        saved2["document"]["sections"] = [
            ["schedule", [["p", "No saved appointments for tomorrow."]], "", "Tomorrow"]
        ]
        saved2["outcomes"] = ["ready"]
        briefing_job.atomic_text(target2, json.dumps(saved2))
        res2 = act(
            self.root,
            gn_id_2,
            "ses_auto",
            "finish",
            {"greeting": "Quiet tomorrow", "opening": "Good evening!"},
        )
        self.assertTrue(res2["saved"])

    def test_stream_publish_rejects_mutating_notes_or_bodies(self):
        from goodmorning.briefings import briefing_job
        from goodmorning.briefings.briefing_stream import load

        gn_id = "a" * 32
        self.make_job(gn_id, "gn")
        plan = [["schedule", "Tomorrow"], ["tasks", "Tasks"]]
        briefing_job.publish(
            self.root,
            gn_id,
            {"v": 2, "greeting": "", "opening": "", "sections": [], "lang": "en"},
            plan,
        )
        # Non-finalizing publish with 1 section still remaining cannot alter a published note.
        briefing_job.publish(
            self.root,
            gn_id,
            {
                "v": 2,
                "greeting": "",
                "opening": "",
                "sections": [
                    [
                        "schedule",
                        [["p", "No saved appointments for tomorrow."]],
                        "",
                        "Tomorrow",
                    ]
                ],
                "lang": "en",
            },
        )
        with self.assertRaises(ValueError):
            briefing_job.publish(
                self.root,
                gn_id,
                {
                    "v": 2,
                    "greeting": "",
                    "opening": "",
                    "sections": [
                        [
                            "schedule",
                            [["p", "No saved appointments for tomorrow."]],
                            "Late note.",
                            "Tomorrow",
                        ],
                        ["tasks", [["p", "No saved tasks."]], "", "Tasks"],
                    ],
                    "lang": "en",
                },
            )

        # Finalizing publish cannot overwrite an existing non-empty note or alter section body/title.
        target = self.app.job_dir / (gn_id + ".preview.json")
        saved = load(target)
        saved["document"]["sections"] = [
            [
                "schedule",
                [["p", "No saved appointments for tomorrow."]],
                "Existing note.",
                "Tomorrow",
            ],
            ["tasks", [["p", "No saved tasks."]], "", "Tasks"],
        ]
        saved["outcomes"] = ["ready", "ready"]
        briefing_job.atomic_text(target, json.dumps(saved))

        for bad_sections in (
            [
                [
                    "schedule",
                    [["p", "No saved appointments for tomorrow."]],
                    "Changed note.",
                    "Tomorrow",
                ],
                ["tasks", [["p", "No saved tasks."]], "", "Tasks"],
            ],
            [
                ["schedule", [["p", "Modified body."]], "Existing note.", "Tomorrow"],
                ["tasks", [["p", "No saved tasks."]], "", "Tasks"],
            ],
            [
                [
                    "schedule",
                    [["p", "No saved appointments for tomorrow."]],
                    "Existing note.",
                    "Other title",
                ],
                ["tasks", [["p", "No saved tasks."]], "", "Tasks"],
            ],
        ):
            with self.subTest(bad_sections=bad_sections), self.assertRaises(ValueError):
                briefing_job.publish(
                    self.root,
                    gn_id,
                    {
                        "v": 2,
                        "greeting": "Quiet tomorrow",
                        "opening": "Good evening!",
                        "sections": bad_sections,
                        "lang": "en",
                    },
                )


if __name__ == "__main__":
    unittest.main()
