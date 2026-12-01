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

    def test_preview_shell_balances_columns_without_empty_cells(self):
        """Placeholder grids keep both columns equal in count across morning and evening plans (#439)."""
        from html.parser import HTMLParser

        from goodmorning.briefings.briefing_stream import DEFAULT_PLANS

        def parse_grid(markup):
            band, cols, after = [], [], []
            target = None

            class Parser(HTMLParser):
                def handle_starttag(self, tag, attrs):
                    nonlocal target
                    classes = dict(attrs).get("class", "").split()
                    if tag == "div":
                        if "glance-after" in classes:
                            target = after
                        elif "glance-band" in classes:
                            target = band
                        elif "glance-col" in classes:
                            cols.append([])
                            target = cols[-1]
                    elif (
                        tag == "section"
                        and "briefing-section" in classes
                        and target is not None
                    ):
                        target.append(classes[classes.index("briefing-section") + 1])

            Parser().feed(markup)
            return band, cols, after

        plan_of = lambda *tags: [[tag, native.TITLES[tag]] for tag in tags]
        cases = [
            ("gm", plan_of("weather")),
            ("gm", plan_of("tasks")),
            ("gm", plan_of("weather", "tasks")),
            ("gm", plan_of("schedule", "tasks")),
            ("gm", plan_of("weather", "tasks", "news")),
            ("gm", plan_of("weather", "schedule", "news")),
            ("gm", plan_of("schedule", "tasks", "news")),
            ("gm", plan_of("schedule", "tasks", "attention")),
            ("gm", plan_of("weather", "schedule", "tasks", "news")),
            ("gm", plan_of("weather", "schedule", "tasks", "attention")),
            ("gm", plan_of("schedule", "tasks", "attention", "news")),
            ("gm", DEFAULT_PLANS["gm"]),
            ("gn", DEFAULT_PLANS["gn"]),
            ("gn", plan_of("today", "schedule", "tasks", "attention", "anime")),
            (
                "gm",
                plan_of(
                    "celebration", "weather", "news", "schedule", "tasks", "attention"
                ),
            ),
            (
                "gm",
                plan_of("weather", "news", "schedule", "tasks", "attention", "letter"),
            ),
            (
                "gn",
                plan_of("today", "weather", "schedule", "tasks", "attention", "anime"),
            ),
            (
                "gn",
                plan_of(
                    "today",
                    "weather",
                    "schedule",
                    "tasks",
                    "attention",
                    "anime",
                    "games",
                ),
            ),
            (
                "gn",
                plan_of(
                    "today",
                    "weather",
                    "schedule",
                    "tasks",
                    "attention",
                    "anime",
                    "games",
                    "stocks",
                ),
            ),
            (
                "gn",
                plan_of(
                    "today",
                    "weather",
                    "schedule",
                    "tasks",
                    "attention",
                    "anime",
                    "games",
                    "stocks",
                    "letter",
                ),
            ),
        ]
        for kind, plan in cases:
            with self.subTest(kind=kind, tags=[tag for tag, _ in plan]):
                markup = web.preview_shell(plan, kind=kind)
                ids = re.findall(r'id="(section-\d+)"', markup)
                self.assertEqual(
                    sorted(ids),
                    sorted(f"section-{n}" for n in range(1, len(plan) + 1)),
                )
                band, cols, after = parse_grid(markup)
                placed = band + [tag for col in cols for tag in col] + after
                self.assertEqual(sorted(placed), sorted(tag for tag, _ in plan))
                if len(cols) == 2:
                    self.assertEqual(len(cols[0]), len(cols[1]), (band, cols, after))

        # Default morning and evening shells: Weather band on top, balanced 2x2 grid below.
        self.assertEqual(
            parse_grid(web.preview_shell(DEFAULT_PLANS["gm"], kind="gm")),
            (["weather"], [["tasks", "attention"], ["schedule", "news"]], []),
        )
        self.assertEqual(
            parse_grid(web.preview_shell(DEFAULT_PLANS["gn"], kind="gn")),
            (["weather"], [["today", "tasks"], ["schedule", "attention"]], []),
        )
        # No-news 4-section plan pulls Weather into the left column to form a 2x2 grid.
        self.assertEqual(
            parse_grid(
                web.preview_shell(
                    plan_of("weather", "schedule", "tasks", "attention"), kind="gm"
                )
            ),
            ([], [["weather", "tasks"], ["schedule", "attention"]], []),
        )
        # Celebration stays in the columns while News moves to the bottom band.
        self.assertEqual(
            parse_grid(
                web.preview_shell(
                    plan_of(
                        "celebration",
                        "weather",
                        "news",
                        "schedule",
                        "tasks",
                        "attention",
                    ),
                    kind="gm",
                )
            ),
            (
                ["weather"],
                [["tasks", "celebration"], ["schedule", "attention"]],
                ["news"],
            ),
        )


if __name__ == "__main__":
    unittest.main()
