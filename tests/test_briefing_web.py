"""Native browser editions preserve saved content without changing records."""

import contextlib
import hashlib
import io
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from support import TEMP_ROOT

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.briefings import briefing_document as native
from goodmorning.briefings import briefing_web as web

GM = native.encode(
    {
        "v": 1,
        "greeting": "Good morning",
        "opening": "Make room for today.",
        "sections": [
            [
                "weather",
                [
                    [
                        "weather",
                        [
                            ["temperature", "14°C", "Cool."],
                            ["precipitation", "0%", "No rain."],
                            ["air", "31", "Good air."],
                        ],
                    ]
                ],
            ],
            [
                "news",
                [
                    [
                        "news",
                        "World",
                        [
                            [
                                "A complete story.",
                                "A full summary.",
                                [["Source", "https://example.org/story?a=1&b=2"]],
                            ]
                        ],
                    ]
                ],
            ],
            [
                "schedule",
                [
                    [
                        "agenda",
                        [
                            [
                                "2026-10-10",
                                "09:00–11:00",
                                "Teaching",
                                "Room A",
                                "Bring notes",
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
                            ["open", "Ranking", "Due tomorrow."],
                            ["done", "Confirmed task.", "User confirmed."],
                        ],
                    ]
                ],
            ],
        ],
        "closing": "A warm closing.",
    }
)
GN = native.encode(
    {
        "v": 1,
        "greeting": "Good evening.",
        "opening": "Keep the evening clear.",
        "sections": [
            ["today", [["p", "Progress unreported."]]],
            ["tomorrow", [["p", "Sunday is clear."]]],
        ],
    }
)


class BrowserBriefingTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=TEMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.runtime = Path(self.temp.name)
        (self.runtime / "daily").mkdir()
        self.source = self.runtime / "daily/2026-10-10.gm.json"
        self.source.write_text(GM)

    def test_real_structure_and_source_unchanged(self):
        before = hashlib.sha256(self.source.read_bytes()).hexdigest()
        files = web.build(self.runtime, "2026-10-10")
        page = files["gm.html"].decode()
        self.assertLess(page.index('class="section-name">Weather'), page.index("14°C"))
        self.assertLess(page.index("14°C"), page.index('class="section-name">News'))
        self.assertIn('href="https://example.org/story?a=1&amp;b=2"', page)
        self.assertEqual(page.count('class="edition-unavailable"'), 1)
        self.assertNotIn('href="gn.html"', page)
        self.assertEqual(files["gm.json"], self.source.read_bytes())
        self.assertEqual(before, hashlib.sha256(self.source.read_bytes()).hexdigest())
        self.assertFalse((self.runtime / "browser").exists())

    def test_both_editions_and_evening_only(self):
        (self.runtime / "daily/2026-10-10.gn.json").write_text(GN)
        files = web.build(self.runtime, "2026-10-10")
        self.assertIn('href="gn.html"', files["gm.html"].decode())
        self.assertIn('data-edition="gn"', files["gn.html"].decode())
        self.source.unlink()
        files = web.build(self.runtime, "2026-10-10")
        self.assertNotIn("gm.html", files)
        self.assertEqual(files["index.html"], files["gn.html"])
        self.assertIn('class="edition-unavailable"', files["gn.html"].decode())
        self.assertNotIn('href="gm.html"', files["gn.html"].decode())

    def test_toolbar_artwork_tagline_and_font_are_self_contained(self):
        files = web.build(self.runtime, "2026-10-10")
        page = files["gm.html"].decode()
        for value in ('class="wordmark"', 'class="back-to-top"'):
            self.assertIn(value, page)
        self.assertLess(page.index('class="briefing-tools"'), page.index("<article"))
        self.assertLess(page.index('href="gm.json"'), page.index("<article"))
        self.assertIn("fonts/lora-italic.woff2", files)
        self.assertIn("fonts/OFL.txt", files)

    def test_refuses_invalid_missing_or_symlinked_inputs(self):
        for date in ("2026-10-9", "../../profile", "2026-02-30", "2026-10-11"):
            with self.subTest(date=date), self.assertRaises(ValueError):
                web.build(self.runtime, date)
        linked = self.runtime / "original.json"
        self.source.rename(linked)
        self.source.symlink_to(linked)
        with self.assertRaises(ValueError):
            web.build(self.runtime, "2026-10-10")

    def test_sections_carry_their_icon_and_name_without_a_jump_row(self):
        page = web.edition(json.loads(GM), "2026-10-10", "gm", {"gm": True})
        # The grid places them by column (#422), so only the set is fixed here.
        self.assertEqual(
            sorted(re.findall(r'id="(section-\d+)"', page)),
            ["section-1", "section-2", "section-3", "section-4"],
        )
        self.assertEqual(
            page.count('<span class="sec-icon icon-'),
            page.count('class="section-name"'),
        )
        self.assertNotIn("briefing-section-nav", page)

    def test_today_section_drops_a_day_heading_that_repeats_its_title(self):
        row = lambda day: [
            "id",
            "task",
            "2026-10-10",
            day,
            "done",
            "Synthetic task",
            "Done.",
        ]
        body = lambda days: web.section_body(
            ["today", [["actions", [row(day) for day in days]]]],
            {},
            {},
            "2026-10-10",
            "gn",
        )
        self.assertNotIn('class="agenda-day"', body(["2026-10-10"]))
        self.assertEqual(
            body(["2026-10-10", "2026-10-11"]).count('class="agenda-day"'), 2
        )

    def test_cli_fetches_previews_only_with_explicit_flag_and_never_exports(self):
        argv = ["web", "--secretary-dir", str(self.runtime), "--date", "2026-10-10"]
        with (
            patch.object(sys, "argv", argv),
            patch.object(web, "cache_previews") as fetch,
            contextlib.redirect_stderr(io.StringIO()),
            self.assertRaises(SystemExit),
        ):
            web.main()
        fetch.assert_not_called()
        output = io.StringIO()
        with (
            patch.object(sys, "argv", argv + ["--fetch-images"]),
            patch.object(web, "cache_previews") as fetch,
            contextlib.redirect_stdout(output),
        ):
            web.main()
        fetch.assert_called_once()
        self.assertFalse(json.loads(output.getvalue())["exported"])
        self.assertFalse((self.runtime / "browser").exists())

    def test_preview_shell_matches_finished_grid_placement(self):
        """Placeholder shells keep grid()'s deterministic Bento Band placement so sections stay in place when finished (#439, #455)."""
        from html.parser import HTMLParser

        from goodmorning.briefings.briefing_stream import DEFAULT_PLANS

        def parse_grid(markup):
            bands = []
            current_row = None
            target = None

            class Parser(HTMLParser):
                def handle_starttag(self, tag, attrs):
                    nonlocal current_row, target
                    classes = dict(attrs).get("class", "").split()
                    if tag == "div":
                        if "glance-band" in classes:
                            current_row = None
                            target = []
                            bands.append(("band", target))
                        elif "glance-strips" in classes:
                            current_row = None
                            target = []
                            bands.append(("strips", target))
                        elif "glance-row" in classes:
                            current_row = []
                            bands.append(("row", current_row))
                            target = None
                        elif "glance-col" in classes and current_row is not None:
                            target = []
                            current_row.append(target)
                    elif (
                        tag == "section"
                        and "briefing-section" in classes
                        and target is not None
                    ):
                        target.append(classes[classes.index("briefing-section") + 1])

            Parser().feed(markup)
            return bands

        self.assertEqual(
            parse_grid(web.preview_shell(DEFAULT_PLANS["gm"], kind="gm")),
            [
                ("band", ["weather"]),
                ("row", [["tasks"], ["schedule", "attention"]]),
                ("band", ["news"]),
            ],
        )
        self.assertEqual(
            parse_grid(web.preview_shell(DEFAULT_PLANS["gn"], kind="gn")),
            [
                ("band", ["weather"]),
                ("row", [["today", "schedule"], ["tasks", "attention"]]),
            ],
        )
        # Sparse morning (only tasks in Day Row) spans Tasks full-width; News and Stocks get their own full-width bands.
        sparse = web.grid(
            [
                (
                    "weather",
                    '<section class="briefing-section weather"></section>',
                    1,
                    "band",
                ),
                (
                    "schedule",
                    '<section class="briefing-section schedule"></section>',
                    1,
                    "strip",
                ),
                ("tasks", '<section class="briefing-section tasks"></section>', 1, ""),
                ("news", '<section class="briefing-section news"></section>', 1, ""),
            ],
            kind="gm",
        )
        self.assertEqual(
            parse_grid(sparse),
            [
                ("band", ["weather"]),
                ("strips", ["schedule"]),
                ("band", ["tasks"]),
                ("band", ["news"]),
            ],
        )
        # Extra secondary sections pair in stretched rows, with a trailing singleton spanning full width.
        extras = web.grid(
            [
                (
                    "weather",
                    '<section class="briefing-section weather"></section>',
                    1,
                    "band",
                ),
                ("tasks", '<section class="briefing-section tasks"></section>', 1, ""),
                (
                    "schedule",
                    '<section class="briefing-section schedule"></section>',
                    1,
                    "",
                ),
                ("news", '<section class="briefing-section news"></section>', 1, ""),
                ("anime", '<section class="briefing-section anime"></section>', 1, ""),
                ("games", '<section class="briefing-section games"></section>', 1, ""),
                (
                    "letter",
                    '<section class="briefing-section letter"></section>',
                    1,
                    "",
                ),
            ],
            kind="gm",
        )
        self.assertEqual(
            parse_grid(extras),
            [
                ("band", ["weather"]),
                ("row", [["tasks"], ["schedule"]]),
                ("band", ["news"]),
                ("row", [["anime"], ["games"]]),
                ("band", ["letter"]),
            ],
        )
        # Wildly mismatched optional secondary sections each get their own full-width band instead of stretching empty space.
        mismatched = web.grid(
            [
                (
                    "weather",
                    '<section class="briefing-section weather"></section>',
                    100,
                    "band",
                ),
                (
                    "anime",
                    '<section class="briefing-section anime"></section>',
                    240,
                    "",
                ),
                (
                    "games",
                    '<section class="briefing-section games"></section>',
                    420,
                    "",
                ),
            ],
            kind="gm",
        )
        self.assertEqual(
            parse_grid(mismatched),
            [
                ("band", ["weather"]),
                ("band", ["anime"]),
                ("band", ["games"]),
            ],
        )
        # When Tasks vastly outweighs a light Schedule + Reminders column, split into a compact Schedule | Reminders row
        # above a full-width Tasks band instead of stretching Reminders into an empty void.
        busy_tasks = web.grid(
            [
                (
                    "weather",
                    '<section class="briefing-section weather"></section>',
                    200,
                    "band",
                ),
                (
                    "schedule",
                    '<section class="briefing-section schedule"></section>',
                    260,
                    "",
                ),
                (
                    "attention",
                    '<section class="briefing-section attention"></section>',
                    220,
                    "strip",
                ),
                (
                    "tasks",
                    '<section class="briefing-section tasks"></section>',
                    960,
                    "",
                ),
            ],
            kind="gm",
        )
        self.assertEqual(
            parse_grid(busy_tasks),
            [
                ("band", ["weather"]),
                ("row", [["schedule"], ["attention"]]),
                ("band", ["tasks"]),
            ],
        )

    def test_preview_edition_hides_sections_until_first_ready(self):
        """Awaiting or starting briefings keep plan chips in the hero without rendering placeholder cards (#445)."""
        from goodmorning.briefings.briefing_stream import DEFAULT_PLANS

        doc = {
            "v": 1,
            "greeting": "Your briefing awaits.",
            "opening": "Would you like your secretary to put it together?",
            "sections": [],
        }
        for kind in ("gm", "gn"):
            page = web.edition(
                doc,
                "2026-10-10",
                kind,
                web.KINDS,
                preview_plan=DEFAULT_PLANS[kind],
                ui_intro=True,
            )
            self.assertIn('class="plan-chips"', page)
            self.assertEqual(
                page.count('data-section="section-'), len(DEFAULT_PLANS[kind])
            )
            self.assertNotIn("briefing-section", page)
            self.assertNotIn('data-pending="true"', page)
            self.assertRegex(page, r"<article\b[^>]*></article>")

    def test_evening_preview_labels_and_historical_titles_render_cleanly(self):
        from goodmorning.briefings.briefing_stream import DEFAULT_PLANS
        from goodmorning.web import app_briefings
        from goodmorning.web import language as ui

        doc = {
            "v": 1,
            "greeting": "Your briefing awaits.",
            "opening": "Would you like your secretary to put it together?",
            "sections": [],
        }
        for lang, gm_labels, gn_labels in (
            (
                "en",
                ("Schedule", "Tasks"),
                ("Weather tomorrow", "Schedule tomorrow", "Tasks tomorrow"),
            ),
            ("zh-CN", ("日程", "待办任务"), ("明日天气", "明日日程", "明日待办")),
        ):
            token = ui.CURRENT.set(lang)
            try:
                gm_page = web.edition(
                    doc,
                    "2026-10-10",
                    "gm",
                    web.KINDS,
                    preview_plan=DEFAULT_PLANS["gm"],
                    ui_intro=True,
                )
                gn_page = web.edition(
                    doc,
                    "2026-10-10",
                    "gn",
                    web.KINDS,
                    preview_plan=DEFAULT_PLANS["gn"],
                    ui_intro=True,
                )
                gn_shell = web.preview_shell(
                    DEFAULT_PLANS["gn"], ui_titles=True, kind="gn"
                )
                for label in gm_labels:
                    self.assertIn(label, gm_page)
                for label in gn_labels:
                    self.assertIn(label, gn_page)
                    self.assertIn(label, gn_shell)
            finally:
                ui.CURRENT.reset(token)

        # Already-saved evening editions with plain "Schedule" / "Tasks" (explicit or omitted) still render cleanly.
        legacy_gn = {
            "v": 2,
            "lang": "en",
            "greeting": "Quiet evening.",
            "opening": "Good evening.",
            "sections": [
                [
                    "schedule",
                    [["p", "No saved appointments tomorrow."]],
                    "",
                    "Schedule",
                ],
                ["tasks", [["p", "No tasks tomorrow."]]],
            ],
        }
        rendered = web.edition(legacy_gn, "2026-10-10", "gn", web.KINDS)
        self.assertIn('<span class="section-name">Schedule</span>', rendered)
        self.assertIn('<span class="section-name">Tasks</span>', rendered)
        widget = app_briefings.document(legacy_gn, "2026-10-10")
        self.assertEqual(
            [s["title"] for s in widget["sections"]], ["Schedule", "Tasks"]
        )

        legacy_gn_zh = {
            "v": 2,
            "lang": "zh-CN",
            "greeting": "今晚很平静。",
            "opening": "晚上好。",
            "sections": [
                ["schedule", [["p", "明天没有已保存的约定。"]], "", "日程"],
                ["tasks", [["p", "明天没有待办。"]]],
            ],
        }
        rendered_zh = web.edition(legacy_gn_zh, "2026-10-10", "gn", web.KINDS)
        self.assertIn('<span class="section-name">日程</span>', rendered_zh)
        self.assertIn('<span class="section-name">待办任务</span>', rendered_zh)
        widget_zh = app_briefings.document(legacy_gn_zh, "2026-10-10")
        self.assertEqual(
            [s["title"] for s in widget_zh["sections"]], ["日程", "待办任务"]
        )


if __name__ == "__main__":
    unittest.main()
